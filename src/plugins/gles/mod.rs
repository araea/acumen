//! 微信消息面。只读远天站点的消息投影；这里不访问 WMS，也不重算序号或统计。
mod card;
pub(crate) mod directory;
mod merge;
mod panel;
mod paper_index;
mod pdf;
mod report;
mod wechat;

use crate::{
    adapters::satori::{LockedWriter, readable_chunks, send_text_pages},
    command::{extract_text_arg, match_command},
    event::Context,
    plugins::{PluginConfig, PluginError, get_config_or_default},
};
use anyhow::{Result, anyhow, ensure};
use chrono::Timelike;
use futures_util::future::BoxFuture;
pub use panel::{
    Preview as PanelPreview, Save as PanelSave, Trial as PanelTrial, health as panel_health,
    overview as panel_overview, preview as panel_preview, save as panel_save,
    test_send as panel_test,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        LazyLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Mutex,
};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    enabled: bool,
    /// 旧版单目标。`subscriptions` 为空时自动当成一条不过滤的订阅。
    target: String,
    /// 定向推送：一条一组目标，按供应商、部位与类型分别收窄。
    ///
    /// 空数组不写进配置文件：TOML 里 `subscriptions = []` 与
    /// `[[gles.subscriptions]]` 不能共存，自动补默认值会把用户后来加的表顶掉。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    subscriptions: Vec<Group>,
    site_url: String,
    access_token: String,
    /// 新单提醒总开关。
    reminders_enabled: bool,
    /// 交班摘要总开关：07:00 发夜班、19:00 发白班，只在站点采过边界后发。
    shift_report_enabled: bool,
    /// 周期报告总开关：在下面的 `period_times` 各发一张**已结束**周期统计图。
    period_report_enabled: bool,
    /// 周期报告时刻（北京时间 `HH:MM`）。只有 07:00–12:00 的槽位有效：
    /// 生产日 07:00 换日，19:06 的“周期”还没结束，和白班交班重复，会被跳过。
    /// 默认错开 07:00 夜班交班 6 分钟；留空数组表示不发周期报告。
    period_times: Vec<String>,
    /// 同一订阅两次报告之间至少隔几分钟。交班与周期挨得太近时让后一条等一等。
    report_gap_minutes: i64,
    /// 新单送到微信后，同时把站点按 WMS 模板渲染的纸单 PDF 一并发出。
    /// 文本、微信文件与手机打印 App 共用下载目录里的同一份 PDF。
    pdf_attachments: bool,
    /// 下载目录里的纸单保留几天。只清理 App 已核对出纸的；0 表示不自动清理。
    pdf_keep_days: i64,
    /// 同一批新单的纸单全部落盘后，再合成一份「打印包」放到
    /// `Download/知微纸单/打印包/`。手机 App 里点一次「开始打印」就能整批出纸。
    print_pack: bool,
    /// 打印包生成后，同时把这份合并 PDF 也发到微信。
    /// 关掉就只留给手机 App，不在群里多一条文件消息。
    print_pack_push: bool,
    /// 全部原单之后，按出库单顺序附黑白 A4 速查。每张排序单只附一份。
    print_sort_guides: bool,
    /// 打印份数（1–5）：合并时每份排序单的页连续排几遍。
    /// 2 时打印包是左后、左后、右后、右后，现场按部位分好直接订。
    /// 看板件配送单是随货配送标签，无论这里填几，打印包里永远只排 1 份。
    print_copies: i64,
    /// 合打印包前先等几秒，把先后到达的同一批新单归拢成一份（0 = 立即合并，最多 600 秒）。
    print_pack_delay: i64,
    /// 新单送到微信后，同时向运行知微的手机发一条短通知。
    phone_notifications: bool,
    /// 新单推送形式：`image`（默认，失败自动退回文字）、`text` 或 `both`。
    push_format: String,
    /// 交班与周期报告形式：`image`（默认）、`text` 或 `both`。
    report_format: String,
    /// 「排序统计」指令排成一张卡片图；出图失败或关闭时发分页文字。
    summary_image: bool,
    /// 卡片图的明暗：`auto` 跟随北京时间（07–18 浅色），也可固定 light / dark。
    summary_theme: String,
    /// 卡片图的出图倍率（1–4）。默认 2.5：群聊缩略图清晰，文件也不至于太大。
    summary_scale: f64,
    /// 指令作用范围：`any`（任意微信会话，默认）或 `routes`（只在配置的推送会话）。
    command_scope: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            target: String::new(),
            subscriptions: Vec::new(),
            site_url: "https://120.26.241.127/yuantian/".into(),
            access_token: String::new(),
            reminders_enabled: true,
            shift_report_enabled: true,
            period_report_enabled: true,
            period_times: vec!["07:06".into()],
            report_gap_minutes: 3,
            pdf_attachments: true,
            pdf_keep_days: 14,
            print_pack: true,
            print_pack_push: true,
            print_sort_guides: true,
            print_copies: 1,
            print_pack_delay: 15,
            phone_notifications: false,
            push_format: "image".into(),
            report_format: "image".into(),
            summary_image: true,
            summary_theme: "auto".into(),
            summary_scale: 2.5,
            command_scope: "any".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Recipient {
    target: String,
    #[serde(default)]
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
    /// 单独覆盖「自动合并打印包」：`None` 跟随本组，`Some(false)` 不合并也不推送。
    /// 只影响合并包，原版纸单仍由全局 `pdf_attachments` 决定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    print_pack: Option<bool>,
}

/// 存储时每组只有一份规则。投递时按人展开，回执、补发与去重始终独立。
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Group {
    #[serde(default)]
    recipients: Vec<Recipient>,
    #[serde(flatten)]
    rule: Subscription,
}

impl Group {
    fn normalize(&mut self) {
        self.rule.normalize();
        if self.recipients.is_empty() && !self.rule.target.is_empty() {
            self.recipients.push(Recipient {
                target: std::mem::take(&mut self.rule.target),
                name: std::mem::take(&mut self.rule.name),
                enabled: true,
                print_pack: None,
            });
        }
        for member in &mut self.recipients {
            member.target = member.target.trim().to_owned();
            member.name = member.name.trim().to_owned();
        }
    }

    fn routes(&self) -> impl Iterator<Item = Subscription> {
        self.recipients.iter().map(|member| Subscription {
            target: member.target.clone(),
            name: member.name.clone(),
            enabled: self.rule.enabled && member.enabled,
            // 成员没写就跟随本组；写了就按个人覆盖，哪怕本组默认关闭也能单独开启。
            print_pack: member.print_pack.unwrap_or(self.rule.print_pack),
            ..self.rule.clone()
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Shift {
    #[default]
    All,
    Day,
    Night,
}

impl Shift {
    // 北京时间 07:00 是 UTC 前一天 23:00。窗口序号跨午夜不变。
    fn window(at: i64) -> i64 {
        (at.saturating_add(3600)).div_euclid(43200)
    }

    fn active(self, at: i64) -> bool {
        match self {
            Self::All => true,
            Self::Day => Self::window(at).rem_euclid(2) == 0,
            Self::Night => Self::window(at).rem_euclid(2) == 1,
        }
    }

    fn accepts(self, created: i64, at: i64) -> bool {
        self == Self::All || (self.active(at) && Self::window(created) == Self::window(at))
    }
}

/// 供应商、部位、类型都满足才推；留空表示不限。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subscription {
    /// 微信会话 ID：好友 `wxid_xxx` 或群 `xxx@chatroom`。
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    shift: Shift,
    /// 备注名，只用于日志与命令提示。
    pub name: String,
    /// 供应商白名单，如 `["物产", "乔路铭"]`；空数组不限。
    pub suppliers: Vec<String>,
    /// 部位白名单，如 `["雾灯", "前轮眉前段"]`；空数组不限。
    pub parts: Vec<String>,
    /// 类型白名单：`board`（排序单）/ `delivery`（配送单）；空数组不限。
    /// 也认「排序单」「配送单」「sorting」「delivery」这些写法。
    pub kinds: Vec<String>,
    /// 这条订阅是否生效。
    pub enabled: bool,
    /// 是否随新单推送到这条会话。
    pub reminders: bool,
    /// 是否在 07:00 / 19:00 发交班摘要。
    pub shift_report: bool,
    /// 是否在配置的周期时刻发完整周期统计。
    pub period_report: bool,
    /// 这条订阅的推送形式：`image` / `text` / `both`；
    /// 留空跟随全局 `push_format` 与 `report_format`。
    pub format: String,
    /// 这条订阅的卡片主题：`auto` / `light` / `dark`；留空跟随全局。
    pub theme: String,
    /// 这一组是否自动合并并推送打印包。关掉后不为本组合并 PDF，也不推送打印包；
    /// 原版纸单与手动「排序打印」不受影响。成员可用自己的 `print_pack` 覆盖。
    pub print_pack: bool,
}

impl Default for Subscription {
    fn default() -> Self {
        Self {
            target: String::new(),
            shift: Shift::All,
            name: String::new(),
            suppliers: Vec::new(),
            parts: Vec::new(),
            kinds: Vec::new(),
            enabled: true,
            reminders: true,
            shift_report: true,
            period_report: true,
            format: String::new(),
            theme: String::new(),
            print_pack: true,
        }
    }
}

impl Subscription {
    fn normalize(&mut self) {
        self.target = self.target.trim().to_string();
        self.name = self.name.trim().to_string();
        self.suppliers = clean_list(&self.suppliers);
        self.parts = clean_list(&self.parts);
        self.kinds = clean_list(&self.kinds);
        self.format = normalize_format(&self.format);
        self.theme = normalize_theme(&self.theme);
    }

    /// 这条订阅的推送形式；订阅没写就跟随全局。
    fn format_for(&self, global: &str) -> report::Format {
        let own = self.format.trim();
        report::Format::parse(if own.is_empty() { global } else { own })
    }

    /// 每个接收人单独记账。班次切换沿用已发送记录。
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.target,
            self.suppliers.join(","),
            self.parts.join(","),
            self.kinds.join(",")
        )
    }

    fn label(&self) -> String {
        if self.name.is_empty() {
            self.target.clone()
        } else {
            self.name.clone()
        }
    }

    /// 这一条订阅要不要这个事件。
    ///
    /// 站点升级前的事件没有结构化字段（供应商/部位/类型都为空）：这时不按这些
    /// 条件收窄，宁可多推一条，也不让老站点上的单凭空消失。
    fn matches(&self, kind: &str, meta: &Meta) -> bool {
        if !kind.is_empty()
            && !self.kinds.is_empty()
            && !self.kinds.iter().any(|want| kind_matches(want, kind))
        {
            return false;
        }
        let unknown_supplier = meta.supplier.trim().is_empty() && meta.suppliers.is_empty();
        if !unknown_supplier && !self.suppliers.is_empty() {
            let names: &[String] = if meta.suppliers.is_empty() {
                std::slice::from_ref(&meta.supplier)
            } else {
                &meta.suppliers
            };
            if !names
                .iter()
                .any(|name| self.suppliers.iter().any(|want| same(name, want)))
            {
                return false;
            }
        }
        !(!meta.part.trim().is_empty()
            && !self.parts.is_empty()
            && !self.parts.iter().any(|want| part_matches(want, &meta.part)))
    }

    fn summary_kind(&self) -> Option<&'static str> {
        let wants = |kind| self.kinds.iter().any(|k| kind_matches(k, kind));
        match (wants("board"), wants("delivery")) {
            (true, false) => Some("board"),
            (false, true) => Some("delivery"),
            _ => None,
        }
    }

    /// 供 `/api/summary` 使用的查询参数；空筛选不发参数，站点按全量统计。
    fn summary_query(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if !self.suppliers.is_empty() {
            out.push(("supplier", self.suppliers.join(",")));
        }
        if !self.parts.is_empty() {
            out.push(("part", self.parts.join(",")));
        }
        if let Some(kind) = self.summary_kind() {
            out.push(("kind", kind.to_owned()));
        }
        out
    }

    fn summary_scope(&self) -> String {
        let kind = match self.summary_kind() {
            Some("board") => "排序单",
            Some("delivery") => "配送单",
            _ => "",
        };
        [
            self.suppliers.join("、"),
            self.parts.join("、"),
            kind.into(),
        ]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

fn clean_list(values: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let value = value.trim();
        if !value.is_empty() && !out.iter().any(|seen| seen == value) {
            out.push(value.to_string());
        }
    }
    out
}

/// 推送形式归一。写错的值回落到 `image`，不让一个手滑把推送关掉。
fn normalize_format(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "" => String::new(),
        "text" | "文字" | "文本" => "text".into(),
        "both" | "image+text" | "图文" | "都发" => "both".into(),
        _ => "image".into(),
    }
}

fn normalize_theme(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "" => String::new(),
        "light" | "day" | "白天" | "日间" => "light".into(),
        "dark" | "night" | "夜晚" | "夜间" => "dark".into(),
        _ => "auto".into(),
    }
}

/// `HH:MM` 或 `HH:MM:SS`。返回当天的秒数。
fn parse_clock(value: &str) -> Option<u32> {
    let mut parts = value.trim().split(':');
    let hour: u32 = parts.next()?.parse().ok()?;
    let minute: u32 = parts.next()?.parse().ok()?;
    let second: u32 = parts.next().map_or(Some(0), |part| part.parse().ok())?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(hour * 3600 + minute * 60 + second)
}

/// 供应商名按整词比：`物产` 不会误命中 `物产二部`。
fn same(left: &str, right: &str) -> bool {
    left.trim() == right.trim()
}

/// 部位名允许双向包含：配置 `前轮眉` 也能命中站点的 `前轮眉前段`，
/// 但 `雾灯` 不会命中 `雾灯支架` 之外的无关部位。空配置不调用这里。
fn part_matches(want: &str, part: &str) -> bool {
    let want = want.trim();
    let part = part.trim();
    !want.is_empty()
        && !part.is_empty()
        && (part == want || part.contains(want) || want.contains(part))
}

/// 类型写法归一：站点给 `board` / `delivery`，人可能写中文。
fn kind_matches(want: &str, kind: &str) -> bool {
    let norm = |value: &str| match value.trim().to_ascii_lowercase().as_str() {
        "board" | "sort" | "sorting" | "排序" | "排序单" | "新单" => "board",
        "delivery" | "deliveries" | "配送" | "配送单" | "发货" => "delivery",
        _ => "",
    };
    let want = norm(want);
    !want.is_empty() && want == norm(kind)
}
impl Config {
    fn groups(&self) -> Vec<Group> {
        let mut groups = self.subscriptions.clone();
        if groups.is_empty() && !self.target.trim().is_empty() {
            let mut single = Group::default();
            single.rule.target = self.target.clone();
            groups.push(single);
        }
        for group in &mut groups {
            group.normalize();
        }
        groups
    }

    fn all_routes(&self) -> Vec<Subscription> {
        self.groups().iter().flat_map(Group::routes).collect()
    }

    /// 生效的订阅：轮询、推送与指令只看这一份。
    fn routes(&self) -> Vec<Subscription> {
        self.all_routes()
            .into_iter()
            .filter(|route| route.enabled)
            .collect()
    }

    /// 指令所在的会话对应哪条订阅；不在名单里返回 `None`。
    fn route_for(&self, session: &str) -> Option<Subscription> {
        self.routes()
            .into_iter()
            .find(|route| route.target == session)
    }

    fn commands_anywhere(&self) -> bool {
        !matches!(self.command_scope.trim(), "routes" | "targets" | "only")
    }
}

fn valid_target(target: &str) -> bool {
    !target.is_empty()
        && target.len() <= 128
        && target
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"@-_.".contains(&b))
}

impl PluginConfig for Config {
    const NAME: &'static str = "gles";
    fn check(&self) -> Result<(), String> {
        let mut seen = HashSet::new();
        for group in self.groups() {
            if !group.rule.target.is_empty() {
                return Err("请将目标统一填入接收人列表".into());
            }
            for recipient in group.recipients {
                if !directory::target_ok(&recipient.target) {
                    return Err(format!(
                        "不能推送到「{}」，请填微信好友或群 ID",
                        recipient.target
                    ));
                }
                if !seen.insert(recipient.target.clone()) {
                    return Err(format!(
                        "微信会话「{}」已在另一条推送中，请勿重复添加",
                        recipient.target
                    ));
                }
            }
            let route = group.rule;
            for kind in &route.kinds {
                if !kind_matches(kind, "board") && !kind_matches(kind, "delivery") {
                    return Err(format!(
                        "未知的推送类型「{kind}」：可用 board（排序单）或 delivery（配送单）"
                    ));
                }
            }
        }
        if self.subscriptions.is_empty() && !self.target.is_empty() && !valid_target(&self.target) {
            return Err("微信会话 ID 无效".into());
        }
        if !(0..=3650).contains(&self.pdf_keep_days) {
            return Err("纸单保留天数须在 0 到 3650 之间（0 = 不自动清理）".into());
        }
        if !(1..=i64::from(merge::MAX_COPIES)).contains(&self.print_copies) {
            return Err(format!(
                "打印份数须在 1 到 {} 之间",
                merge::MAX_COPIES
            ));
        }
        if !(0..=600).contains(&self.print_pack_delay) {
            return Err("打印包归拢等待须在 0 到 600 秒之间".into());
        }
        // `print_pack` 依赖 `pdf_attachments`：没有纸单就没有包。这里不做硬报错，
        // 关掉纸单时打印包自然不产生，避免一个开关把整份配置卡成不可用。
        if !(0..=60).contains(&self.report_gap_minutes) {
            return Err("两次报告之间的间隔须在 0 到 60 分钟之间".into());
        }
        if !(1.0..=4.0).contains(&self.summary_scale) {
            return Err("卡片倍率须在 1 到 4 之间".into());
        }
        if self.period_times.len() > 8 {
            return Err("周期报告时刻最多 8 个".into());
        }
        for time in &self.period_times {
            if parse_clock(time).is_none() {
                return Err(format!("周期报告时刻「{time}」不是有效的 HH:MM"));
            }
        }
        for (path, value) in [
            ("push_format", &self.push_format),
            ("report_format", &self.report_format),
        ] {
            if !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "" | "image" | "text" | "both" | "图文"
            ) {
                return Err(format!("{path} 只能是 image、text 或 both"));
            }
        }
        base(&self.site_url)
            .map_err(|_| "站点须为 HTTPS 地址，不含账号、查询串或片段".to_owned())?;
        Ok(())
    }

    /// 早期版本会把空的 `subscriptions = []` 写进配置；它与
    /// `[[gles.subscriptions]]` 是同一个键，留着会让用户加不了订阅表。
    fn migrate(table: &mut toml::Table) -> bool {
        let empty = matches!(
            table.get("subscriptions"),
            Some(toml::Value::Array(items)) if items.is_empty()
        );
        if empty {
            table.remove("subscriptions");
        }
        empty
    }
}
fn base(s: &str) -> Result<reqwest::Url> {
    let u = reqwest::Url::parse(&format!("{}/", s.trim_end_matches('/')))?;
    ensure!(
        u.scheme() == "https"
            && u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none(),
        "站点地址无效"
    );
    Ok(u)
}
static HTTP: LazyLock<Result<reqwest::Client, reqwest::Error>> = LazyLock::new(|| {
    crate::http::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()
});
async fn read<T: DeserializeOwned>(c: &Config, path: &str, params: &[(&str, &str)]) -> Result<T> {
    ensure!(!c.access_token.is_empty(), "尚未配置只读令牌");
    let mut url = base(&c.site_url)?.join(path)?;
    if !params.is_empty() {
        url.query_pairs_mut().extend_pairs(params);
    }
    let r = HTTP
        .as_ref()
        .map_err(|_| anyhow!("HTTPS 客户端未就绪"))?
        .get(url)
        .bearer_auth(&c.access_token)
        .send()
        .await
        .map_err(|_| anyhow!("排序站点连接失败"))?;
    ensure!(
        r.status().is_success(),
        "排序站点 HTTP {}",
        r.status().as_u16()
    );
    r.json().await.map_err(|_| anyhow!("排序站点响应不可读"))
}

/// 取收件箱，带 ETag 条件请求。304 时返回空事件集合并标记 `not_modified`，
/// 调用方据此跳过批次选择，但仍可继续补发纸单。
async fn read_inbox(c: &Config, routes: &[Subscription], force: bool) -> Result<Inbox> {
    ensure!(!c.access_token.is_empty(), "尚未配置只读令牌");
    // 只有「文字 + 纸单」时才向站点要短版：文字只说单，地址交给 PDF。
    // 出图时要完整正文，否则新单卡只剩一句概况，图上没有逐件地址。
    let brief = if c.pdf_attachments && routes.iter().all(|r| !r.format_for(&c.push_format).image())
    {
        "1"
    } else {
        "0"
    };
    let tag_key = format!("{}|{brief}", c.site_url);
    let tag = if force {
        String::new()
    } else {
        INBOX_TAGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&tag_key)
            .cloned()
            .unwrap_or_default()
    };
    let mut url = base(&c.site_url)?.join("api/inbox")?;
    url.query_pairs_mut().append_pair("brief", brief);
    let mut request = HTTP
        .as_ref()
        .map_err(|_| anyhow!("HTTPS 客户端未就绪"))?
        .get(url)
        .bearer_auth(&c.access_token);
    if !tag.is_empty() {
        request = request.header(reqwest::header::IF_NONE_MATCH, tag);
    }
    let response = request
        .send()
        .await
        .map_err(|_| anyhow!("排序站点连接失败"))?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(Inbox {
            not_modified: true,
            ..Default::default()
        });
    }
    ensure!(
        response.status().is_success(),
        "排序站点 HTTP {}",
        response.status().as_u16()
    );
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let inbox = response
        .json()
        .await
        .map_err(|_| anyhow!("排序站点响应不可读"))?;
    if let Some(etag) = etag {
        INBOX_TAGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(tag_key, etag);
    }
    Ok(inbox)
}

#[derive(Clone, Deserialize)]
struct Pdf {
    id: String,
    /// 站点按现场习惯给好的文件名：`美辰-雾灯-第12序-看板RLN…-出库单PDO….pdf`。
    /// 老站点没有这一项时留空，由 [`paper_stem`] 用结构化字段拼出来。
    #[serde(default)]
    name: String,
    #[serde(default)]
    outbound: String,
}
#[derive(Clone, Deserialize)]
struct Event {
    key: String,
    created: i64,
    /// `board`（排序单）或 `delivery`（看板件配送单）。
    #[serde(default)]
    kind: String,
    /// 站点 2.12 起事件里只有能直接发的（明细齐、料车地址确定）；留着这一位
    /// 是为了对老站点也安全——它会把还没齐的板一起送过来。
    #[serde(default = "yes")]
    ready: bool,
    /// 内容指纹。同一张看板只有事实变了才再推一次；站点 2.12 之前为空。
    #[serde(default)]
    digest: String,
    /// 站点正文格式版本。只改排版、不改事实时递增；机器人换指纹但不重推旧单。
    #[serde(default)]
    rev: i64,
    #[serde(default)]
    sequences: Vec<String>,
    /// 可渲染的出库单：站点按 WMS 模板现渲染纸单，与打印状态无关。
    #[serde(default)]
    pdfs: Vec<Pdf>,
    /// 定向推送用的结构化字段。站点 3.3 起提供；旧站点缺省为空，
    /// 这时不按供应商/部位收窄，宁可多推也不漏推。
    #[serde(flatten)]
    meta: Meta,
}

/// 一条事件的结构化身份：供应商、部位、序、看板与出库单。
///
/// 站点把正文渲染好，机器人只按这些字段挑收件人，不去解析中文正文——
/// 正文的排版会变，字段不会。
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Meta {
    supplier: String,
    suppliers: Vec<String>,
    part: String,
    seq: Option<i64>,
    board: String,
    outbound: String,
    direction: String,
    /// VIN 后六位起止车号。站点 3.12 起随事件下发；旧站点留空。
    vin_start: String,
    vin_end: String,
    vin_missing: i64,
    /// 多段车号（补板 / 跨批次共板）；单段时为空。
    vin_segments: Vec<Vec<String>>,
}

const fn yes() -> bool {
    true
}

/// 明细还没到齐的看板。只有键与一句标题：没有料车地址的单排不了序，
/// 群里不发，最多在手机通知栏先响一声。
#[derive(Deserialize)]
struct Pending {
    key: String,
    created: i64,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    label: String,
    #[serde(flatten)]
    meta: Meta,
}
#[derive(Deserialize)]
struct Handoff {
    boundary: i64,
    /// 仅全量交班可用，未知时必须取统计确认，不能直接推送兜底文字。
    #[serde(default)]
    has_orders: Option<bool>,
    text: String,
    #[serde(default)]
    view: String,
    /// 这一份交班讲的是不是上一生产日（07:00 的夜班交班）。
    #[serde(default)]
    previous: bool,
}

impl Handoff {
    /// 站点给了口径就照用；老站点没有 `view` 时按边界推断：
    /// 07:00 的 handoff 正文是上一完整周期，用「上周期」取同一份数据；
    /// 19:00 是当天白班。
    fn request(&self) -> (&str, bool) {
        let view = self.view.trim();
        if !view.is_empty() {
            return (view, self.previous);
        }
        let at = chrono::DateTime::from_timestamp(self.boundary, 0)
            .map(|at| at.with_timezone(&crate::clock::beijing()));
        if at.is_some_and(|at| at.hour() == 7 && at.minute() == 0) {
            ("上周期", false)
        } else {
            ("白班", false)
        }
    }
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Inbox {
    events: Vec<Event>,
    pending: Vec<Pending>,
    handoff: Option<Handoff>,
    /// 304：这一轮没有正文要处理。
    #[serde(skip)]
    not_modified: bool,
}
#[derive(Deserialize)]
struct Summary {
    /// 分页文字：出图失败时的兜底，也是「全文」那条取的内容。
    text: String,
    /// 卡片图的排版数据；站点未升级时为 `None`，那时的文字本来就短。
    #[serde(default)]
    card: Option<card::Card>,
    #[serde(default)]
    incomplete: bool,
    /// 站点确认这次统计来自上一生产日。老站点没有这一位，按 false 处理。
    #[serde(default)]
    previous: bool,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Delivery {
    target: String,
    site: String,
    since: i64,
    paused: bool,
    shift: Shift,
    // 最近处理完的交班边界，含确认无单的班次。发送间隔只看 last_report_at。
    handoff: i64,
    sent_at: Option<i64>,
    latency: Option<i64>,
    // 事件键 → 已推过的那一版正文。先写意向，再发消息；不明确的回执不重发。
    #[serde(default, deserialize_with = "seen_events")]
    seen: BTreeMap<String, Seen>,
    // 明细还没到齐的看板：事件键 → 第一次见到的时刻。只用于手机通知，不投递。
    waiting: BTreeMap<String, i64>,
    // 已经推过文本、还要等纸单出现的单：事件键 → 出单时间。
    // 纸单可能晚于文本几十秒甚至更久，只要文本推了就算数，纸单后到也照发。
    want: BTreeMap<String, i64>,
    // 待发的纸单：出库单 id → 文件名、出单时间、下次可试时刻与已试次数。
    // 文本先落地，纸单慢慢补；失败只退避、不丢弃。
    pdfs: BTreeMap<String, PendingPdf>,
    // 已发出的纸单，避免收件箱还在窗口内时重复排入。
    pdf_done: BTreeMap<String, i64>,
    // 下载目录里已经落盘的纸单：文件名 → 路径、指纹与发出时刻。
    // 同一张单重推时按指纹判断要不要覆盖；没有指纹变化就不重写、不重发。
    files: BTreeMap<String, StoredPdf>,
    // 1.120.0 之前的附件开关：升级上来时用它决定要不要补一次最近一天的纸单。
    #[serde(default, rename = "pdf_on")]
    legacy_pdf_on: Option<bool>,
    // 升级后的一次性补账做过没有。
    seeded: bool,
    // 上一次投递被明确拒收：下一轮必须绕过收件箱 ETag 重新取一遍正文。
    #[serde(default)]
    retry: bool,
    // 交班 / 周期报告发过没有：槽键（`shift:<边界>`、`period:<日期>:<时刻>`）→ 状态。
    // 和 `seen` 一样先记意向再发，重启不会把同一张报告再推一遍。
    #[serde(default)]
    reports: BTreeMap<String, ReportMark>,
    // 上一次报告真正发出去的时刻。交班与周期挨得太近时，后一条等一等。
    #[serde(default)]
    last_report_at: i64,
    // 收件箱里见过的供应商与部位。控制台的筛选建议从这里来，不猜。
    #[serde(default)]
    observed_suppliers: Vec<String>,
    #[serde(default)]
    observed_parts: Vec<String>,
    // 当前这条订阅的「待出库合并包」：新单到达后先防抖，再把尚未合包的
    // 待出库纸单合成一份增量包。旧包保留，不再把上一批已打印未出库的单拉回新包。
    #[serde(default)]
    pending_pack: PendingPack,
    // 已经合进过打印包的纸单：出库单 id → 合包时的版本。自动增量包只合
    // 尚未合过（或文件已更新）的纸单，已打印但尚未出库的上一批不会被再次拉回。
    // 保留一周；手动「排序打印」可随时取回任一范围。
    #[serde(default)]
    packed_items: BTreeMap<String, PackedMark>,
    // 1.150 及更早的旧账本：只记配送单 id。启动时迁移进 packed_items。
    #[serde(default, skip_serializing)]
    packed_deliveries: BTreeMap<String, i64>,
}

/// 一张纸单上次被合进打印包时的版本。`mtime/size` 与磁盘或索引对得上才算
/// 同一版；文件重新渲染后自动视为新版本，允许再次进入增量包。
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
struct PackedMark {
    #[serde(default)]
    at: i64,
    /// 合包时的规范文件名；改名/换出库单视为新版本。
    #[serde(default)]
    name: String,
    /// 合包时 PDF 字节的 md5（旧索引可能为空）。
    #[serde(default)]
    digest: String,
    #[serde(default)]
    mtime: i64,
    #[serde(default)]
    size: u64,
}

/// 自动维护的「待出库增量包」。
///
/// 新单到达后先等 `print_pack_delay` 秒归拢，再把尚未合包的待出库纸单合成
/// 一份增量包。`wave` 在每次新单到达时递增，避免建包期间新到的单被当成已消费；
/// `name` 已生成但 `sent` 还没追上的包视为未发送，重试时重新按未合包清单合成。
#[derive(Clone, Default, Deserialize, Serialize)]
struct PendingPack {
    /// 当前已生成的包名；空表示还没有合并包。
    #[serde(default)]
    name: String,
    /// 已经成功发到微信（或已落盘交付给 App）的包名；与 `name` 不同时说明新包还没发出去。
    #[serde(default)]
    sent: String,
    /// 是否有新单等待同步（防抖计时中）。
    #[serde(default)]
    dirty: bool,
    /// 防抖后最早可同步时刻。
    #[serde(default)]
    due: i64,
    /// 失败后的下一次重试时刻。
    #[serde(default)]
    next: i64,
    #[serde(default)]
    tries: u32,
    /// 新单到达计数器：建包期间又有新单时，不会误把新窗口当成已消费。
    #[serde(default)]
    wave: u64,
}

impl PendingPack {
    /// 清空本订阅的自动打印包状态，返回是否真的改过。
    fn clear(&mut self) -> bool {
        let changed = !self.name.is_empty()
            || !self.sent.is_empty()
            || self.dirty
            || self.due != 0
            || self.next != 0
            || self.tries != 0
            || self.wave != 0;
        *self = Self::default();
        changed
    }

    /// 新单到达：重置防抖窗口。错过的退避也清零，下一轮按新内容再试。
    fn schedule(&mut self, t: i64, delay: i64) -> bool {
        let due = t.saturating_add(delay.max(0));
        let changed = !self.dirty || self.due != due || self.next != 0 || self.tries != 0;
        self.dirty = true;
        self.due = due;
        self.next = 0;
        self.tries = 0;
        self.wave = self.wave.wrapping_add(1);
        changed
    }

    /// 一次同步结束（零单/单份不值得合包）：消费掉当前窗口，保留最近已发包名。
    /// 期间若又有新单到达（`wave` 变了），新的防抖窗口不能被抹掉。
    fn settle_wave(&mut self, wave: u64) -> bool {
        if self.wave != wave {
            return false;
        }
        self.settle_cleared()
    }

    fn settle_cleared(&mut self) -> bool {
        let changed = self.dirty
            || self.due != 0
            || self.next != 0
            || self.tries != 0
            || (!self.name.is_empty() && self.name != self.sent);
        self.dirty = false;
        self.due = 0;
        self.next = 0;
        self.tries = 0;
        self.name = self.sent.clone();
        changed
    }

    fn needs_send(&self) -> bool {
        !self.name.is_empty() && self.name != self.sent
    }

    fn due_now(&self, t: i64) -> bool {
        if !self.dirty && !self.needs_send() {
            return false;
        }
        t >= self.next && (!self.dirty || t >= self.due)
    }
}

/// 打印包里的一份源纸单。事实来自事件，mtime/size 在真正落盘后补齐。
#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
struct PackItem {
    /// 出库单 id。
    #[serde(default)]
    id: String,
    name: String,
    path: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    supplier: String,
    #[serde(default)]
    suppliers: Vec<String>,
    #[serde(default)]
    part: String,
    #[serde(default)]
    seq: Option<i64>,
    #[serde(default)]
    board: String,
    #[serde(default)]
    outbound: String,
    #[serde(default)]
    direction: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    created: i64,
    #[serde(default)]
    event: String,
    #[serde(default)]
    digest: String,
    /// 文件 mtime（毫秒）与大小；生成后填好，App 用它判断源文件有没有更新。
    #[serde(default)]
    mtime: i64,
    #[serde(default)]
    size: u64,
}

/// 一张报告的发件记录。`sent_at > 0` 表示已经发过（回执不明确也算），
/// `next` 是失败后的下一次尝试时刻。
#[derive(Clone, Default, Deserialize, Serialize)]
struct ReportMark {
    #[serde(default)]
    sent_at: i64,
    #[serde(default)]
    skipped_at: i64,
    #[serde(default)]
    next: i64,
    #[serde(default)]
    tries: u32,
}

impl ReportMark {
    fn completed_at(&self) -> i64 {
        self.sent_at.max(self.skipped_at)
    }
}

impl Delivery {
    fn finish_period(&mut self, key: String, at: i64, skipped: bool) {
        let mark = self.reports.entry(key).or_default();
        mark.next = 0;
        if skipped {
            mark.skipped_at = at;
        } else {
            mark.sent_at = at;
            self.last_report_at = at;
        }
        self.reports
            .retain(|_, m| m.completed_at().max(m.next) >= at - 30 * 86400);
    }

    fn fresh(target: &str, site: &str) -> Self {
        Self {
            target: target.to_string(),
            site: site.to_string(),
            since: now(),
            seeded: true,
            ..Default::default()
        }
    }
}

/// 所有订阅的投递状态。旧版是单个 `Delivery`，这里就地升级：按目标找到第一条
/// 订阅并把状态接过去，升级后不会把 24 小时内的单重发一遍。
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Registry {
    site: String,
    routes: BTreeMap<String, Delivery>,
}

impl Registry {
    fn path() -> Result<PathBuf> {
        Ok(crate::storage::data_path("gles")?.join("wechat.json"))
    }

    async fn load(c: &Config) -> Result<Self> {
        let mut old: Option<Delivery> = None;
        let mut registry = match tokio::fs::read(Self::path()?).await {
            Ok(raw) => {
                let value: serde_json::Value = serde_json::from_slice(&raw)?;
                if value.get("routes").is_some() {
                    serde_json::from_value::<Self>(value)?
                } else {
                    old = Some(serde_json::from_value::<Delivery>(value)?);
                    Self::default()
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        if registry.site != c.site_url {
            registry = Self {
                site: c.site_url.clone(),
                ..Default::default()
            };
        }
        registry.site = c.site_url.clone();
        let routes = c.all_routes();
        // 旧状态按目标接到第一条同名订阅上；新版本按完整筛选键找，找不到再按目标找。
        if let Some(legacy) = old.take()
            && let Some(route) = routes.iter().find(|r| r.target == legacy.target)
        {
            let mut legacy = legacy;
            legacy.target = route.target.clone();
            legacy.site = c.site_url.clone();
            registry.routes.insert(route.key(), legacy);
        }
        let mut existing_packs = paper_index::packs(&paper_root()).await.unwrap_or_default();
        // 清单里还留着、磁盘上却已经没有文件的包不算数，免得把条目当成「已合包」
        // 永远挡住后续增量包。索引文件本身很小，这里只在加载状态时核对一次。
        let mut gone = Vec::new();
        for name in existing_packs.keys() {
            if !tokio::fs::metadata(pack_dir().join(name))
                .await
                .is_ok_and(|meta| meta.is_file())
            {
                gone.push(name.clone());
            }
        }
        for name in gone {
            existing_packs.remove(&name);
        }
        let mut next = BTreeMap::new();
        for route in &routes {
            let key = route.key();
            let existing = registry.routes.remove(&key).or_else(|| {
                let target = route.target.clone();
                let found = registry
                    .routes
                    .iter()
                    .find(|(_, state)| state.target == target)
                    .map(|(key, _)| key.clone())?;
                registry.routes.remove(&found)
            });
            let existed = existing.is_some();
            let mut state =
                existing.unwrap_or_else(|| Delivery::fresh(&route.target, &c.site_url));
            if state.paused && route.enabled {
                state.since = now();
            }
            state.paused = !route.enabled;
            state.shift = route.shift;
            state.target = route.target.clone();
            state.site = c.site_url.clone();
            // 1.150 及更早只记配送单 id：接进统一的已合包账本。
            if !state.packed_deliveries.is_empty() {
                let legacy = std::mem::take(&mut state.packed_deliveries);
                for (id, at) in legacy {
                    state
                        .packed_items
                        .entry(id)
                        .or_insert(PackedMark { at, ..Default::default() });
                }
            }
            // 已合包账本只认真实存在的打印包成员：已有订阅每次加载都按磁盘上的
            // 包清单重建，自动清掉历史上「单份被误记成已合包」和已清理旧包留下
            // 的条目；全新订阅仍从空账本开始，不因别的会话打过包就跳过自己的第一批。
            // 旧版只记配送单 id 的占位项（无版本信息）照旧保留到最后保留期。
            if existed {
                state.packed_items = packed_marks_from_packs(&state, route, &existing_packs);
            } else {
                state.packed_items.clear();
            }
            state
                .packed_items
                .retain(|_, mark| mark.at >= now() - PDF_KEEP);
            // 进程重启或配置重载后补看一眼待出库：机器人在停机期间攒下的新单
            // （或上次同步被中断留下的未合包单）也能自动合成一包，不必等下一单。
            // 已有同内容包会直接复用且不会重复发；全新订阅不主动发历史包。
            if existed
                && route.enabled
                && c.print_pack
                && route.print_pack
                && c.pdf_attachments
                && !state.pending_pack.dirty
                && !state.pending_pack.needs_send()
            {
                state.pending_pack.schedule(now(), c.print_pack_delay.max(0));
            }
            next.insert(key, state);
        }
        // 进程重启/配置重载时清掉旧的退避剩余时间：先前失败可能来自站点半成品或
        // 短暂 429，升级或重启后应立刻再试，不要继续等几小时后才补发纸单/打印包。
        let t = now();
        for state in registry.routes.values_mut() {
            for pending in state.pdfs.values_mut() {
                pending.next = pending.next.min(t);
                pending.tries = 0;
            }
            if state.pending_pack.dirty || state.pending_pack.needs_send() {
                state.pending_pack.next = state.pending_pack.next.min(t);
                state.pending_pack.tries = 0;
            }
        }
        registry.routes = next;
        registry.save().await?;
        Ok(registry)
    }

    async fn save(&self) -> Result<()> {
        crate::storage::write_atomic_private_async(Self::path()?, serde_json::to_vec(self)?)
            .await?;
        Ok(())
    }
}

/// 一个事件推过的那一版。
///
/// `digest` 是站点给的内容指纹：同一张看板补了料车地址、加了物料之后指纹会变，
/// 那时才再推一次；改排版、改分隔符或出库单号不该把这一张再念一遍。
#[derive(Clone, Default, Deserialize, Serialize)]
struct Seen {
    created: i64,
    /// 站点 2.12 之前不带指纹，留空表示「这一键推过了，没有指纹可比」。
    digest: String,
    /// 推这一版时站点的正文格式版本。换排版时静默接管新指纹，不重发。
    #[serde(default)]
    rev: i64,
}

/// 老状态里 `seen` 是 `[创建时间, 是否送达]` 的数组。升级上来时按「已推过」认，
/// 免得刚升级就把 24 小时内的单整个重发一遍。
fn seen_events<'de, D>(de: D) -> Result<BTreeMap<String, Seen>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Any {
        Seen(Seen),
        Legacy((i64, bool)),
    }
    let raw = BTreeMap::<String, Any>::deserialize(de)?;
    Ok(raw
        .into_iter()
        .map(|(key, value)| {
            let seen = match value {
                Any::Seen(seen) => seen,
                Any::Legacy((created, _)) => Seen {
                    created,
                    digest: String::new(),
                    rev: 0,
                },
            };
            (key, seen)
        })
        .collect())
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct PendingPdf {
    /// 规范文件名（不含月份目录）。
    name: String,
    /// `board` / `delivery`。配送单要转 A4 竖版。
    #[serde(default)]
    kind: String,
    /// 相对 `知微纸单` 的路径，例如 `2026-12/美辰-雾灯-第12序-看板….pdf`。
    #[serde(default)]
    path: String,
    /// 站点正文指纹。同一 id 的指纹变了才覆盖文件并重发。
    #[serde(default)]
    digest: String,
    /// 这条队列只补本地文件、不再发微信。升级时把最近一小时已发过的单补回目录，
    /// 避免「微信发过、手机里却没有纸单」的空窗。
    #[serde(default = "yes")]
    send: bool,
    created: i64,
    next: i64,
    tries: u32,
    // 下面这些是给磁盘索引与 App 认单用的结构化事实。老队列没有它们，留空即可；
    // 下一轮收件箱还在时 watch_pdfs 会补上。
    #[serde(default)]
    supplier: String,
    #[serde(default)]
    suppliers: Vec<String>,
    #[serde(default)]
    part: String,
    #[serde(default)]
    seq: Option<i64>,
    #[serde(default)]
    board: String,
    #[serde(default)]
    outbound: String,
    #[serde(default)]
    direction: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    event: String,
}

/// 已经落到下载目录的纸单。只有成功发出微信后才写入；
/// 失败时文件留着，下一轮直接复用，不重新向站点渲染。
#[derive(Clone, Default, Deserialize, Serialize)]
struct StoredPdf {
    path: String,
    /// 出库单 id。打印包按 id 找回自己那一份，不靠文件名猜。
    #[serde(default)]
    id: String,
    created: i64,
    /// 文件 mtime（毫秒）。App 用它判断「同一单有没有重新渲染」。
    mtime_ms: i64,
    size: u64,
    digest: String,
    sent_at: i64,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// 下载目录：Termux 的存储授权一般把外置存储挂在 `/storage/emulated/0`。
/// 测试或非常规设备可以用 `ACUMEN_DOWNLOAD_DIR` 换一个根，生产默认不读它。
fn download_root() -> PathBuf {
    std::env::var_os("ACUMEN_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("EXTERNAL_STORAGE").map(|value| PathBuf::from(value).join("Download"))
        })
        .unwrap_or_else(|| PathBuf::from("/storage/emulated/0/Download"))
}

/// 手机打印 App 扫描的唯一目录。纸单、打印状态都在这下面。
fn paper_root() -> PathBuf {
    download_root().join("知微纸单")
}

/// App 与知微共用的打印状态。App 写、知微只读；不是 PDF 副本。
const PRINT_STATE_FILE: &str = ".zhimei-print-state.json";

#[derive(Default, Deserialize)]
#[serde(default)]
struct PrintState {
    version: i64,
    files: BTreeMap<String, PrintMark>,
    /// App 正在预览的打印包。键是包文件名；清理时先放过。
    #[serde(default)]
    packs: BTreeMap<String, PrintMark>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PrintMark {
    /// 文件 mtime（毫秒）。与磁盘上的值对不上就当作还没打印。
    mtime: i64,
    size: u64,
    /// 出纸确认时刻（毫秒）；0 表示未打印。
    printed_at: i64,
    /// 打印预览正在用这一份，知微清理时先放过；毫秒。
    pinned_until: i64,
    /// 用户手动标成「未打印」时，即使旧记录里还有 printed_at 也按未打印算。
    #[serde(default)]
    manual_unprinted: bool,
    /// `cv81`（数据库核对）或 `manual`（用户手动标记）。
    source: String,
    /// App 3.7 起写入的文件内容 SHA-256（Base64）；时间对不上时按内容判同一版。
    #[serde(default)]
    sha256: String,
}

/// 北京时间的一天 / 一个月。文件名用事件出单时间，不用「现在」：
/// 同一单重推时文件名必须完全不变，才能原子覆盖。
fn beijing_day(created: i64) -> (String, String) {
    let at = chrono::DateTime::from_timestamp(created, 0)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch"))
        .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).expect("东八区"));
    (
        at.format("%Y-%m").to_string(),
        at.format("%Y%m%d").to_string(),
    )
}

/// 单号里可能出现 `PDO1 / PDO2`、空格与路径分隔符。只保留文件名安全字符，
/// 避免一个单号把纸单写到别的目录，也避免 App 解析时被分隔符干扰。
///
/// 中文、数字与 `-_.` 原样保留；空白、引号、控制字符折成一个 `-`。
fn file_component(value: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in value.trim().chars() {
        let safe = ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.');
        if safe {
            if dash && !out.ends_with('-') {
                out.push('-');
            }
            out.push(ch);
            dash = false;
        } else if !out.is_empty() {
            dash = true;
        }
    }
    let out = out.trim_matches(['-', '.', '_']).to_string();
    if out.is_empty() {
        "未知单".into()
    } else {
        fit_stem(&out)
    }
}

/// 文件名按 UTF-8 字节留余量：FUSE/ext4 单个名字 255 B，另给临时文件与扩展名留位。
/// 超长时保头保尾——头是供应商与部位，尾是看板与出库单，中间才是可牺牲的描述。
fn fit_stem(stem: &str) -> String {
    const MAX: usize = 180;
    if stem.len() <= MAX {
        return stem.to_string();
    }
    let head_budget = MAX * 2 / 3;
    let tail_budget = MAX - head_budget - 1;
    let head_end = floor_char_boundary(stem, head_budget);
    let mut tail_start = stem.len() - tail_budget;
    while tail_start < stem.len() && !stem.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let head = stem[..head_end].trim_matches(['-', '.', '_']);
    let tail = stem[tail_start..].trim_matches(['-', '.', '_']);
    format!("{head}-{tail}")
}

/// 小于等于 `limit` 的最大字符边界；不会切坏中文。
fn floor_char_boundary(text: &str, limit: usize) -> usize {
    let mut index = limit.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// 相对 `知微纸单` 的路径：`YYYY-MM/<规范文件名>.pdf`。
///
/// 文件名优先用站点给的名字：网页导出、微信附件、打印记录与 App 看到的是同一份
/// 身份（供应商、部位、第几序、看板、出库单）。老站点没有名字时按同一套字段
/// 在本地拼出来；`ordinal` 只在同一事件里多份纸单撞名时用来区分。
fn paper_rel_path(
    kind: &str,
    pdf: &Pdf,
    meta: &Meta,
    created: i64,
    ordinal: Option<usize>,
) -> String {
    let (month, _) = beijing_day(created);
    let mut stem = paper_stem(kind, pdf, meta);
    if let Some(ordinal) = ordinal {
        stem.push('-');
        stem.push_str(&ordinal.to_string());
    }
    format!("{month}/{}.pdf", fit_stem(&stem))
}

/// 规范文件名的主体。站点给了 `name` 就用它，没有才用结构化字段拼。
fn paper_stem(kind: &str, pdf: &Pdf, meta: &Meta) -> String {
    let site = pdf.name.trim();
    let site = site
        .get(..site.len().saturating_sub(4))
        .filter(|_| {
            site.get(site.len().saturating_sub(4)..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".pdf"))
        })
        .filter(|stem| !stem.trim().is_empty());
    match site {
        Some(stem) => file_component(stem),
        None => file_component(&compose_stem(kind, pdf, meta)),
    }
}

/// 老站点没有现成文件名时的本地命名规则，与站点保持一致。
fn compose_stem(kind: &str, pdf: &Pdf, meta: &Meta) -> String {
    let supplier = meta
        .suppliers
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| meta.supplier.trim());
    let outbound = [pdf.outbound.trim(), meta.outbound.trim()]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    let board = meta.board.trim();
    let mut bits: Vec<String> = Vec::new();
    if !supplier.is_empty() {
        bits.push(supplier.to_string());
    }
    if kind_matches("delivery", kind) {
        bits.push("看板件配送单".into());
        if !meta.part.trim().is_empty() {
            bits.push(meta.part.trim().to_string());
        }
        if !board.is_empty() {
            bits.push(format!("看板{board}"));
        }
        if !outbound.is_empty() && outbound != board {
            bits.push(outbound.to_string());
        }
    } else {
        if !meta.part.trim().is_empty() {
            bits.push(meta.part.trim().to_string());
        }
        if let Some(seq) = meta.seq {
            bits.push(format!("第{seq}序"));
        }
        if !board.is_empty() {
            bits.push(format!("看板{board}"));
        }
        if !outbound.is_empty() {
            bits.push(format!("出库单{outbound}"));
        }
    }
    if bits.is_empty() {
        bits.push(format!("纸单{}", pdf.id));
    }
    bits.join("-")
}

/// 纸单的一句话摘要，只从站点已经渲染好的正文里取，不自己算数量：
/// 排序单取「N 种零件 · … · 库位 …」那行，配送单取物料行。
fn paper_summary(kind: &str, sequences: &[String]) -> String {
    let Some(text) = sequences.first() else {
        return String::new();
    };
    let tail = text.split("\n\n").nth(1).unwrap_or("");
    let delivery = kind_matches("delivery", kind);
    let mut lines: Vec<&str> = Vec::new();
    for line in tail.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if delivery {
            // 物料、批次与「原库位 → 目标库位」都是现场认货要用的；正文里
            // 这些行各自独立，取前三行已经够一眼认出。
            if line.starts_with("物料 ")
                || line.starts_with("合计")
                || line.starts_with("批次")
                || line.starts_with("原库位")
                || line.contains("库位 ")
            {
                lines.push(line);
            }
        } else if line.contains("种零件") || line.contains("种物料") {
            lines.push(line);
        }
        if lines.len() >= 3 {
            break;
        }
    }
    let joined = lines.join(" · ");
    if joined.chars().count() <= 120 {
        joined
    } else {
        joined.chars().take(119).collect::<String>() + "…"
    }
}

/// 从相对路径取文件名；路径里没有分隔符时原样返回。
fn paper_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

async fn pdf_is_complete(path: &Path) -> bool {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return false;
    };
    if !metadata.is_file() || metadata.len() < 1024 {
        return false;
    }
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return false;
    };
    let mut head = [0u8; 5];
    if file.read_exact(&mut head).await.is_err() || &head != b"%PDF-" {
        return false;
    }
    let tail_len = metadata.len().min(4096) as usize;
    if file
        .seek(std::io::SeekFrom::End(-(tail_len as i64)))
        .await
        .is_err()
    {
        return false;
    }
    let mut tail = vec![0u8; tail_len];
    if file.read_exact(&mut tail).await.is_err() {
        return false;
    }
    tail.windows(5).any(|window| window == b"%%EOF")
}

/// 把 PDF 写到唯一路径：同目录临时文件、fsync、rename 覆盖。
/// 先写后改名，扫描的 App 永远读不到写了一半的文件。
async fn write_paper_file(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.starts_with(b"%PDF-"), "站点返回的不是 PDF");
    ensure!(
        bytes.len() >= 1024 && bytes.windows(5).any(|window| window == b"%%EOF"),
        "站点返回的 PDF 不完整"
    );
    let path = path.to_path_buf();
    let bytes = bytes.to_vec();
    tokio::task::spawn_blocking(move || crate::storage::write_atomic_public(&path, &bytes))
        .await
        .map_err(|error| anyhow!("纸单写盘被中断：{error}"))?
        .map_err(|error| anyhow!("纸单写盘失败（{}）：{error}", paper_root().display()))?;
    Ok(())
}

/// 只有字节真的变化才覆盖落盘；同一份 PDF 重取时保持原 mtime，
/// 已打印状态和 App 的版本判断不会被无意义的重写打断。
async fn write_paper_file_if_changed(path: &Path, bytes: &[u8]) -> Result<bool> {
    if let Ok(existing) = tokio::fs::read(path).await
        && existing == bytes
    {
        return Ok(false);
    }
    write_paper_file(path, bytes).await?;
    Ok(true)
}

/// 读 App 写的打印状态。文件不存在、正在被替换或格式不认识时返回 `None`，
/// 清理逻辑据此**不删**任何东西——宁可多留，不误删未打印的纸单。
async fn read_print_state() -> Option<PrintState> {
    let path = paper_root().join(PRINT_STATE_FILE);
    let raw = tokio::fs::read(path).await.ok()?;
    let state: PrintState = serde_json::from_slice(&raw).ok()?;
    (state.version == 1).then_some(state)
}

/// 只留最近一周的「已发 / 待发现」记录：站点保留 62 个生产日，一周足够把
/// 断网、重启、微信拒收这些坑填平；更老的纸单早就在队列里等着补了。
const PDF_KEEP: i64 = 7 * 86400;
/// 一轮补几份。站点串行渲染，一份几百毫秒到几秒，慢一点也别把新单文本堵住。
const PDF_BATCH: usize = 4;
/// 失败后的等待：先密后疏，最后六小时一次，永远不放弃。
const PDF_BACKOFF: [i64; 8] = [30, 60, 180, 600, 1200, 3600, 21600, 21600];

/// 投递状态只有这一份：文本与纸单两条路径都要改它，网络请求一律放在锁外。
static STATE: Mutex<Option<Registry>> = Mutex::const_new(None);
/// 同一时刻只跑一个补发任务，免得同一份纸单被两次取件。
static DRAINING: AtomicBool = AtomicBool::new(false);
/// 收件箱的条件请求验证器：按「站点 + 是否短版」记住。重启后多取一次正文，
/// 不影响正确性；它只省掉每 10 秒重复取 24 小时事件的带宽与服务端渲染。
static INBOX_TAGS: LazyLock<std::sync::Mutex<BTreeMap<String, String>>> =
    LazyLock::new(Default::default);

async fn ensure_state(c: &Config, routes: &[Subscription]) -> Result<()> {
    // 手动修改 TOML 不经过 ctl，同样拒绝重复接收人，不能按列取并集。
    let mut seen = HashSet::with_capacity(routes.len());
    for route in routes {
        ensure!(directory::target_ok(&route.target), "微信会话 ID 无效");
        ensure!(seen.insert(&route.target), "同一微信会话不能重复加入推送组");
    }
    let mut state = STATE.lock().await;
    let stale = state.as_ref().is_none_or(|registry| {
        registry.site != c.site_url
            || registry.routes.len() != routes.len()
            || routes.iter().any(|r| {
                registry
                    .routes
                    .get(&r.key())
                    .is_none_or(|s| s.paused == r.enabled || s.shift != r.shift)
            })
    });
    if stale {
        *state = Some(Registry::load(c).await?);
        INBOX_TAGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
    Ok(())
}

/// 改一条订阅的状态并落盘；闭包里不做 IO，调用方拿到结果再去发消息。
async fn update<T>(key: &str, f: impl FnOnce(&mut Delivery) -> T) -> Result<T> {
    let mut state = STATE.lock().await;
    let registry = state.as_mut().ok_or_else(|| anyhow!("GLES 状态未就绪"))?;
    let out = {
        let route = registry
            .routes
            .get_mut(key)
            .ok_or_else(|| anyhow!("GLES 订阅状态缺失"))?;
        f(route)
    };
    registry.save().await?;
    Ok(out)
}

/// 改一次状态，但只有闭包报告「真的变了」才落盘。轮询每 10 秒都会经过
/// 纸单观察，没有新单时不该把账本重写一遍。
async fn update_if<T>(key: &str, f: impl FnOnce(&mut Delivery) -> (T, bool)) -> Result<T> {
    let mut state = STATE.lock().await;
    let registry = state.as_mut().ok_or_else(|| anyhow!("GLES 状态未就绪"))?;
    let (out, changed) = {
        let route = registry
            .routes
            .get_mut(key)
            .ok_or_else(|| anyhow!("GLES 订阅状态缺失"))?;
        f(route)
    };
    if changed {
        registry.save().await?;
    }
    Ok(out)
}

async fn peek<T>(key: &str, f: impl FnOnce(&Delivery) -> T) -> Result<T> {
    let state = STATE.lock().await;
    state
        .as_ref()
        .and_then(|registry| registry.routes.get(key))
        .map(f)
        .ok_or_else(|| anyhow!("GLES 订阅状态缺失"))
}

/// 自动合并并推送打印包的总开关与订阅开关同时开启才生效。
fn route_pack_enabled(c: &Config, route: &Subscription) -> bool {
    c.print_pack && route.print_pack
}

async fn tick(ctx: &Context, c: &Config) -> Result<()> {
    // 纸单是后台任务：取件慢、微信拒收都不能挡住下一条新单的文本。
    let mut routes = c.all_routes();
    ensure_state(c, &routes).await?;
    // 停用或明确不推打印包的订阅不再保留待合并包：取消尚未开始的防抖/补发，
    // 避免配置改完后旧任务仍然触发合并或推送。
    for route in routes
        .iter()
        .filter(|route| !route.enabled || !route.print_pack)
    {
        let key = route.key();
        update_if(&key, |s| {
            let changed = s.pending_pack.clear();
            ((), changed)
        })
        .await?;
    }
    routes.retain(|route| route.enabled);
    if routes.is_empty() {
        return Ok(());
    }
    let out = tick_inner(ctx, c, &routes).await;
    if (c.pdf_attachments || c.print_pack)
        && has_due_work(c, &routes).await
        && get_config_or_default::<Config>(ctx) == *c
    {
        kick_drain(c, routes);
    }
    out
}

async fn tick_inner(ctx: &Context, c: &Config, routes: &[Subscription]) -> Result<()> {
    // 目录清理与收件箱无关；先做，免得站点不可达时纸单永远攒着。
    maybe_cleanup(c).await;
    let keys: Vec<String> = routes.iter().map(Subscription::key).collect();
    // 有订阅上一轮被明确拒收：这一轮必须绕过 ETag 重新取正文，
    // 否则 304 会让那条消息永远等不到重试。
    let mut force = false;
    for key in &keys {
        force |= peek(key, |s| s.retry).await.unwrap_or(false);
    }
    let inbox = read_inbox(c, routes, force).await?;
    if get_config_or_default::<Config>(ctx) != *c {
        return Ok(());
    }
    if force && !inbox.not_modified {
        for key in &keys {
            update_if(key, |s| ((), std::mem::take(&mut s.retry))).await?;
        }
    }
    let t = now();
    let mut fresh = Vec::new();
    let mut notified = HashSet::new();
    let mut awaiting = Vec::new();
    let mut errors = Vec::new();
    let mut image_cache = None;
    let mut handoff_cache = None;
    let mut period_cache = None;
    for (route, key) in routes.iter().zip(keys) {
        // 交班摘要：有筛选的订阅现取一份收窄后的统计，不再把全量数字发给每个群。
        // 站点在边界后会把 handoff 留 30 分钟，机器人晚起、重启或一次失败都能补上；
        // 首次绑定仍以 `since` 挡住更早的历史，不把中午刚绑的号拉回早上的交班。
        if c.shift_report_enabled
            && route.shift_report
            && let Some(h) = &inbox.handoff
            && h.has_orders != Some(false)
            && route.shift.active(h.boundary.saturating_sub(1))
            && h.boundary > peek(&key, |s| s.since).await?
            && peek(&key, |s| s.handoff).await? != h.boundary
            && (0..1800).contains(&(t - h.boundary))
        {
            let gap = c.report_gap_minutes.max(0) * 60;
            let last = peek(&key, |s| s.last_report_at).await?;
            if last > 0 && t - last < gap {
                // 周期报告刚发过：交班等够间隔再发，别让两张图前后脚挤在群里。
                // 收件箱下一轮可能是 304，先记一个 retry 让下一轮强制取回 handoff。
                update_if(&key, |s| {
                    let changed = !s.retry;
                    s.retry = true;
                    ((), changed)
                })
                .await?;
            } else {
                let (view, previous) = h.request();
                let fallback = (h.has_orders == Some(true)).then_some(h.text.as_str());
                let outcome =
                    report::deliver(c, route, view, previous, fallback, &mut handoff_cache).await;
                match &outcome {
                    report::Outcome::Empty => {
                        update(&key, |s| s.handoff = h.boundary).await?;
                    }
                    report::Outcome::Accepted | report::Outcome::Uncertain(_) => {
                        // 回执不明确也记下发过：再把同一张图重发一遍比漏一条更糟。
                        update(&key, |s| {
                            s.handoff = h.boundary;
                            s.last_report_at = t;
                        })
                        .await?;
                        if let report::Outcome::Uncertain(message) = &outcome {
                            errors.push(message.clone());
                        }
                    }
                    report::Outcome::Retry(message) => {
                        // 让下一轮绕过 ETag 重新取一次收件箱，否则 304 会让这条报告等不到重试。
                        update(&key, |s| s.retry = true).await?;
                        errors.push(message.clone());
                    }
                }
            }
        }
        // 周期报告：只发已结束的周期（07:00–12:00 的槽位），取上一生产日。
        // 同一槽只发一次，失败在一分钟内重试，超过 30 分钟就作废；
        // 同一订阅两条报告之间至少隔 `report_gap_minutes`。19:xx 的周期槽会被跳过。
        if c.period_report_enabled && route.period_report && route.shift == Shift::All {
            let gap = c.report_gap_minutes.max(0) * 60;
            for (slot_key, _) in report::due_period_slots(&c.period_times, t) {
                let mark = peek(&key, |s| s.reports.get(&slot_key).cloned()).await?;
                if mark
                    .as_ref()
                    .is_some_and(|mark| mark.completed_at() > 0 || mark.next > t)
                {
                    continue;
                }
                let last = peek(&key, |s| s.last_report_at).await?;
                if last > 0 && t - last < gap {
                    continue;
                }
                let outcome =
                    report::deliver(c, route, "周期", true, None, &mut period_cache).await;
                match &outcome {
                    report::Outcome::Empty
                    | report::Outcome::Accepted
                    | report::Outcome::Uncertain(_) => {
                        let skipped = outcome == report::Outcome::Empty;
                        update(&key, |s| s.finish_period(slot_key, t, skipped)).await?;
                        if let report::Outcome::Uncertain(message) = &outcome {
                            errors.push(message.clone());
                        }
                    }
                    report::Outcome::Retry(message) => {
                        update(&key, |s| {
                            let tries = mark.as_ref().map_or(0, |mark| mark.tries) + 1;
                            s.reports.insert(
                                slot_key.clone(),
                                ReportMark {
                                    next: t + 60,
                                    tries,
                                    ..Default::default()
                                },
                            );
                        })
                        .await?;
                        errors.push(message.clone());
                    }
                }
                // 一轮只发一条报告；同一个人不该在同一分钟收到两张图。
                break;
            }
        }
        let t = now();
        if !c.reminders_enabled || !route.reminders || !route.shift.active(t) || inbox.not_modified
        {
            continue;
        }
        // 从 1.119.0 升上来时，旧逻辑可能已经把纸单丢了（24 小时过期、4xx 直接放弃）。
        // 一次性把最近一天推送过的单重新记进待发现账本：已经发过的会被 pdf_done 挡掉，
        // 不会重复；真丢了的这一轮就补回来。之后再开关附件都不追发历史。
        if c.pdf_attachments && !peek(&key, |s| s.seeded).await? {
            update(&key, |s| {
                s.seeded = true;
                if s.legacy_pdf_on.take().unwrap_or(false) {
                    for (key, seen) in &s.seen {
                        s.want.entry(key.clone()).or_insert(seen.created);
                    }
                }
            })
            .await?;
        }
        // 明细还没到齐的看板：站点先报个信，群里一个字都不发。
        // 没有料车地址的单排不了序，发出去只是刷屏，还得在明细到齐后再补一条完整版；
        // 现在只在手机通知栏提前响一声，整单等地址到齐再发这一次。
        let has_new_pending = !inbox.pending.is_empty()
            && peek(&key, |s| {
                inbox.pending.iter().any(|p| {
                    p.created >= s.since
                        && route.shift.accepts(p.created, t)
                        && !s.waiting.contains_key(&p.key)
                        && route.matches(&p.kind, &p.meta)
                })
            })
            .await?;
        if has_new_pending {
            let labels = update(&key, |s| {
                let mut labels = Vec::new();
                for p in &inbox.pending {
                    if p.created < s.since
                        || !route.shift.accepts(p.created, t)
                        || !route.matches(&p.kind, &p.meta)
                    {
                        continue;
                    }
                    s.waiting.entry(p.key.clone()).or_insert_with(|| {
                        labels.push(p.label.clone());
                        t
                    });
                }
                labels
            })
            .await?;
            awaiting.extend(labels);
        }
        // 选中这一批：先写意向再发消息，并把纸单计入「待发现」。
        let (parts, batch, oldest, events) = update_if(&key, |s| {
            let seen_before = s.seen.len();
            let waiting_before = s.waiting.len();
            let mut observed = false;
            for e in &inbox.events {
                observed |=
                    remember_meta(&mut s.observed_suppliers, &mut s.observed_parts, &e.meta);
            }
            for p in &inbox.pending {
                observed |=
                    remember_meta(&mut s.observed_suppliers, &mut s.observed_parts, &p.meta);
            }
            s.seen.retain(|_, seen| seen.created >= t - 86400);
            s.waiting.retain(|_, at| *at >= t - 86400);
            let mut parts = Vec::new();
            let mut before = Vec::new();
            let mut events = Vec::new();
            let mut oldest = t;
            let mut touched = false;
            for e in &inbox.events {
                if e.created < s.since.max(t - 86400)
                    || !e.ready
                    || !route.shift.accepts(e.created, t)
                {
                    continue;
                }
                if !route.matches(&e.kind, &e.meta) {
                    continue;
                }
                let sheet = &e.sequences;
                if sheet.iter().all(|s| s.trim().is_empty()) {
                    continue;
                }
                let prev = s.seen.get(&e.key).cloned();
                // 站点换了正文排版：接管新指纹，但这一条不重推。之后的补地址、
                // 加物料仍会因同版本指纹变化而推送，不会把旧单念一遍。
                if prev.as_ref().is_some_and(|seen| seen.rev != e.rev) {
                    s.seen.insert(
                        e.key.clone(),
                        Seen {
                            created: e.created,
                            digest: e.digest.clone(),
                            rev: e.rev,
                        },
                    );
                    touched = true;
                    continue;
                }
                if !should_push(prev.as_ref(), &e.digest, e.rev) {
                    continue;
                }
                if prev.is_none() {
                    oldest = oldest.min(e.created);
                }
                parts.extend(sheet.iter().cloned());
                before.push((e.key.clone(), prev, e.created));
                events.push(e.clone());
                s.seen.insert(
                    e.key.clone(),
                    Seen {
                        created: e.created,
                        digest: e.digest.clone(),
                        rev: e.rev,
                    },
                );
                // 文本推给谁，纸单就跟到谁：先记下这笔账，纸单晚到也算数。
                if c.pdf_attachments {
                    s.want.insert(e.key.clone(), e.created);
                }
                if before.len() >= 8 {
                    // 下一轮需继续消费正文，即使站点 ETag 没有变化。
                    s.retry = true;
                    break;
                }
            }
            // 没有新单、也没有过期记录时不落盘：轮询每 10 秒都会走到这里，
            // 空的账本重写一遍既费闪存，也让纸单队列的写入互相排队。
            let changed = !parts.is_empty()
                || touched
                || observed
                || s.seen.len() != seen_before
                || s.waiting.len() != waiting_before;
            ((parts, before, oldest, events), changed)
        })
        .await?;
        // 收件箱每轮都会带上可渲染的出库单：每轮都补看一眼，漏掉的以后补发。
        if c.pdf_attachments {
            update_if(&key, |s| ((), watch_pdfs(s, &inbox.events, t))).await?;
        }
        // 序号只在自然日、供应商、部位内有意义。只用事件键去重，不比较序号。
        if parts.is_empty() {
            continue;
        }
        let sender = match wechat::Route::resolve(&route.target) {
            Ok(sender) => sender,
            Err(error) => {
                // `seen` 是发送前先写的意向。连发送器都没准备好时把它退回，
                // 下一轮才会重新选这一批；否则这批单会被当成已推而永远不再发。
                update(&key, |s| {
                    s.retry = true;
                    for (k, prev, _) in &batch {
                        if let Some(seen) = prev {
                            s.seen.insert(k.clone(), seen.clone());
                        } else {
                            s.seen.remove(k);
                            s.want.remove(k);
                        }
                    }
                })
                .await?;
                errors.push(format!("{} {error}", route.label()));
                continue;
            }
        };
        let outcome = send_order_batch(c, route, &sender, &events, &parts, &mut image_cache).await;
        match outcome {
            wechat::Sent::Accepted => {
                if batch.iter().any(|(_, p, _)| p.is_none()) {
                    update(&key, |s| {
                        s.sent_at = Some(now());
                        s.latency = Some((now() - oldest).max(0));
                    })
                    .await?;
                    if c.phone_notifications {
                        for event in &events {
                            if notified.insert(event.key.clone()) {
                                fresh.extend(event.sequences.iter().cloned());
                            }
                        }
                    }
                }
            }
            // 发之前已经把这一版记进 seen 了：回执不明确时什么都不用改，下一轮自然不重发。
            wechat::Sent::Uncertain => {
                errors.push(format!("{} 本批回执不明确，不再重发", route.label()));
            }
            wechat::Sent::Retry => {
                update(&key, |s| {
                    s.retry = true;
                    for (k, prev, _) in &batch {
                        if let Some(seen) = prev {
                            s.seen.insert(k.clone(), seen.clone());
                        } else {
                            s.seen.remove(k);
                            s.want.remove(k);
                        }
                    }
                })
                .await?;
                errors.push(format!("{} 微信未接受消息，稍后重试", route.label()));
            }
        }
        // 文字已经出去（或回执不明确但按已发处理）才安排合并打印包。
        // 不在这里按事件分批合包：只打一个防抖标记，等新单归拢后由后台按
        // 站点「当前待出库」清单合并，先到 4 张、后到 2 张也会进同一份 PDF。
        if c.pdf_attachments
            && route_pack_enabled(c, route)
            && matches!(outcome, wechat::Sent::Accepted | wechat::Sent::Uncertain)
        {
            update_if(&key, |s| {
                let changed = s.pending_pack.schedule(t, c.print_pack_delay);
                ((), changed)
            })
            .await?;
        }
    }
    // 消息确实推出去了才响：要重试的等下一批真发出去再说，免得同一批响两遍。
    if c.phone_notifications && !fresh.is_empty() {
        let text = new_order_summary(&fresh);
        if let Err(error) =
            crate::plugins::phone::notify("acumen-gles-orders", "知微 · 有单子了", &text).await
        {
            crate::warn!(target: "Plugin/GLES", "新单手机通知失败：{error}");
        }
    }
    // 待齐看板只响一次：多条订阅收到的是同一条单，通知栏不该叠成一串。
    if c.phone_notifications && !awaiting.is_empty() {
        let unique: Vec<String> = awaiting
            .into_iter()
            .filter(|label| !label.trim().is_empty())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let text = awaiting_summary(&unique);
        if !text.is_empty()
            && let Err(error) =
                crate::plugins::phone::notify("acumen-gles-orders", "知微 · 有单子了", &text).await
        {
            crate::warn!(target: "Plugin/GLES", "新单手机通知失败：{error}");
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(errors.join("；")))
    }
}

/// 记下收件箱里见过的供应商与部位，供控制台做筛选建议。最多各留 30 个，
/// 不为一个候选列表把状态文件越写越大。
fn remember_meta(suppliers: &mut Vec<String>, parts: &mut Vec<String>, meta: &Meta) -> bool {
    let mut changed = false;
    let names: &[String] = if meta.suppliers.is_empty() {
        if meta.supplier.trim().is_empty() {
            &[]
        } else {
            std::slice::from_ref(&meta.supplier)
        }
    } else {
        &meta.suppliers
    };
    for name in names {
        let name = name.trim();
        if !name.is_empty() && !suppliers.iter().any(|seen| seen == name) && suppliers.len() < 30 {
            suppliers.push(name.to_string());
            changed = true;
        }
    }
    let part = meta.part.trim();
    if !part.is_empty() && !parts.iter().any(|seen| seen == part) && parts.len() < 30 {
        parts.push(part.to_string());
        changed = true;
    }
    changed
}

fn order_view(e: &Event) -> card::OrderView {
    let supplier = if e.meta.suppliers.is_empty() {
        e.meta.supplier.clone()
    } else {
        e.meta.suppliers.join("、")
    };
    card::OrderView {
        kind: e.kind.clone(),
        seq: e.meta.seq,
        supplier,
        part: e.meta.part.clone(),
        board: e.meta.board.clone(),
        outbound: e.meta.outbound.clone(),
        direction: e.meta.direction.clone(),
        vin_start: e.meta.vin_start.clone(),
        vin_end: e.meta.vin_end.clone(),
        vin_missing: e.meta.vin_missing,
        vin_segments: e.meta.vin_segments.clone(),
        created: e.created,
        sequences: e.sequences.clone(),
        pdf_count: e.pdfs.len(),
    }
}

/// 新单一批发出去：默认一张长图，失败自动退回合并转发文字。
///
/// 图已经确认送达时不再补文字；只有「图明确没发出去」才走文字兜底。回执不明确
/// （例如微信超时但实现端可能已经收了）按不重发处理，避免群里出现两份。
// 只保留同一轮的上一张图，覆盖同组连续投递。收件箱、倍率固定，顺序和主题必须完全相同。
struct BatchImage {
    events: Vec<(String, String)>,
    theme: card::Theme,
    bytes: axum::body::Bytes,
}

async fn send_order_batch(
    c: &Config,
    route: &Subscription,
    sender: &wechat::Route,
    events: &[Event],
    parts: &[String],
    cache: &mut Option<BatchImage>,
) -> wechat::Sent {
    let format = route.format_for(&c.push_format);
    let mut image_result: Option<wechat::Sent> = None;
    if format.image() && !events.is_empty() {
        let theme = card::resolve_theme(if route.theme.is_empty() {
            &c.summary_theme
        } else {
            &route.theme
        });
        let keys: Vec<_> = events
            .iter()
            .map(|e| (e.key.clone(), e.digest.clone()))
            .collect();
        let capture = async {
            if let Some(image) = cache.as_ref()
                && image.theme == theme
                && image.events == keys
            {
                return Ok(image.bytes.clone());
            }
            let orders: Vec<_> = events.iter().map(order_view).collect();
            let page = card::new_orders_html(&orders, theme);
            let bytes = axum::body::Bytes::from(card::capture(&page, c.summary_scale).await?);
            *cache = Some(BatchImage {
                events: keys,
                theme,
                bytes: bytes.clone(),
            });
            Ok::<_, anyhow::Error>(bytes)
        };
        let stamp = events
            .first()
            .and_then(|e| chrono::DateTime::from_timestamp(e.created, 0))
            .map(|at| {
                at.with_timezone(&crate::clock::beijing())
                    .format("%m%d-%H%M")
                    .to_string()
            })
            .unwrap_or_else(|| crate::clock::beijing_now().format("%m%d-%H%M").to_string());
        match tokio::time::timeout(Duration::from_secs(35), capture).await {
            Ok(Ok(image)) => {
                if !route.shift.active(now()) {
                    return wechat::Sent::Retry;
                }
                let sent = sender.send_image(image, &format!("新单-{stamp}.jpg")).await;
                match sent {
                    wechat::Sent::Accepted => {
                        if !format.text() {
                            return wechat::Sent::Accepted;
                        }
                        image_result = Some(wechat::Sent::Accepted);
                    }
                    wechat::Sent::Uncertain => return wechat::Sent::Uncertain,
                    wechat::Sent::Retry => {
                        crate::warn!(target: "Plugin/GLES", "{} 新单图未被接受，改发文字", route.label());
                        image_result = Some(wechat::Sent::Retry);
                    }
                }
            }
            Ok(Err(error)) => {
                crate::warn!(target: "Plugin/GLES", "{} 新单出图失败，改发文字：{error}", route.label());
            }
            Err(_) => {
                crate::warn!(target: "Plugin/GLES", "{} 新单出图超时，改发文字", route.label());
            }
        }
    }
    let image_accepted = image_result == Some(wechat::Sent::Accepted);
    if !route.shift.active(now()) {
        return if image_accepted {
            wechat::Sent::Accepted
        } else {
            wechat::Sent::Retry
        };
    }
    let mut messages = Vec::new();
    for chunk in sequence_chunks(parts, 2800) {
        if chunk.len() > 2800 {
            // 单个序段本身就很长：再按字节切一次，别让一条超长文本把整批拒掉。
            messages.extend(readable_chunks(&chunk, 2800));
        } else {
            messages.push(chunk);
        }
    }
    match sender.send(&messages).await {
        wechat::Sent::Accepted => wechat::Sent::Accepted,
        wechat::Sent::Uncertain if image_accepted => {
            crate::warn!(target: "Plugin/GLES", "{} 新单文字回执不明确，但图片已送达", route.label());
            wechat::Sent::Accepted
        }
        wechat::Sent::Retry if image_accepted => {
            crate::warn!(target: "Plugin/GLES", "{} 新单文字未被接受，但图片已送达", route.label());
            wechat::Sent::Accepted
        }
        other => other,
    }
}

/// 叫醒后台补发。补发自己会排队重试，这里只保证同时只有一个在跑。
fn kick_drain(c: &Config, routes: Vec<Subscription>) {
    if (!c.pdf_attachments && !c.print_pack) || DRAINING.swap(true, Ordering::SeqCst) {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            DRAINING.store(false, Ordering::SeqCst);
        }
    }
    let c = c.clone();
    tokio::spawn(async move {
        let done = {
            let _reset = Reset;
            match drain_all(&c, &routes).await {
                Ok(done) => done,
                Err(error) => {
                    crate::warn!(target: "Plugin/GLES", "纸单补发中断：{error}");
                    0
                }
            }
        };
        // 一批发完还有积压就接着发，不必等下一轮定时；没进展就停，
        // 免得站点或微信一直失败时空转。
        let more = done > 0 && has_due_work(&c, &routes).await;
        if more {
            kick_drain(&c, routes);
        }
    });
}

async fn has_due_work(c: &Config, routes: &[Subscription]) -> bool {
    for route in routes {
        if !route.shift.active(now()) {
            continue;
        }
        let key = route.key();
        let due = peek(&key, |s| {
            let t = now();
            s.pdfs.values().any(|p| p.next <= t)
                || (route_pack_enabled(c, route) && s.pending_pack.due_now(t))
        })
        .await
        .unwrap_or(false);
        if due {
            return true;
        }
    }
    false
}

/// 所有订阅的纸单一起补发；同一份 PDF 在内存里复用，两条订阅不会再各取一次。
async fn drain_all(c: &Config, routes: &[Subscription]) -> Result<usize> {
    let mut done = 0;
    for route in routes {
        if !route.shift.active(now()) {
            continue;
        }
        match drain_pdfs(c, route).await {
            Ok(n) => done += n,
            Err(error) => crate::warn!(
                target: "Plugin/GLES",
                "{} 纸单补发中断：{error}",
                route.label()
            ),
        }
        if route_pack_enabled(c, route) {
            match drain_pending_pack(c, route).await {
                Ok(n) => done += n,
                Err(error) => crate::warn!(
                    target: "Plugin/GLES",
                    "{} 打印包处理中断：{error}",
                    route.label()
                ),
            }
        }
    }
    Ok(done)
}

/// 一个事件里的每份纸单，以及它落盘时的规范文件名、路径与一句话摘要。
/// 纸单队列与打印包都从这里取，保证两边认定的是同一份文件。
struct EventPaper {
    pdf: Pdf,
    name: String,
    rel: String,
    summary: String,
}

fn event_papers(e: &Event) -> Vec<EventPaper> {
    let summary = paper_summary(&e.kind, &e.sequences);
    // 同一事件里多份纸单撞名时才加序号；站点给的名字本身已经带供应商与
    // 出库单，正常不会撞。序号只影响这一个事件，不改变重推时的稳定路径。
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(e.pdfs.len());
    for pdf in &e.pdfs {
        let mut ordinal = None;
        let mut rel = paper_rel_path(&e.kind, pdf, &e.meta, e.created, ordinal);
        let mut name = paper_name(&rel).to_string();
        while used.contains(&name) {
            ordinal = Some(ordinal.map_or(2, |value| value + 1));
            rel = paper_rel_path(&e.kind, pdf, &e.meta, e.created, ordinal);
            name = paper_name(&rel).to_string();
        }
        used.insert(name.clone());
        out.push(EventPaper {
            pdf: pdf.clone(),
            name,
            rel,
            summary: summary.clone(),
        });
    }
    out
}

/// 站点 `api/report?format=workbench&wb=2` 的只读投影。打印包以「当前生产日
/// 待出库」为唯一口径，不再跟着收件箱事件分批走，避免 4 张、2 张各合一次。
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct WorkReport {
    orders: Vec<WorkOrder>,
    deliveries: Vec<WorkDelivery>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct WorkOrder {
    head: WorkHead,
    pdf_sources: Vec<WorkSource>,
    #[serde(default)]
    part: String,
    #[serde(default)]
    direction: String,
    #[serde(default)]
    supplier_seqs: BTreeMap<String, i64>,
    #[serde(default)]
    rows: Vec<WorkRow>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct WorkHead {
    #[serde(default)]
    id: String,
    #[serde(default)]
    board: String,
    #[serde(default)]
    outbound: String,
    #[serde(default)]
    created: i64,
    #[serde(default)]
    status: String,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    success: bool,
    #[serde(default)]
    picked: i64,
    #[serde(default)]
    shipped: bool,
    #[serde(default)]
    suppliers: Vec<String>,
    #[serde(default)]
    pdf_supplier: String,
    #[serde(default)]
    part: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct WorkSource {
    #[serde(default)]
    id: String,
    #[serde(default)]
    outbound: String,
    #[serde(default)]
    board: String,
    #[serde(default)]
    supplier: String,
    #[serde(default)]
    name: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct WorkDelivery {
    head: WorkHead,
    pdf_sources: Vec<WorkSource>,
    #[serde(default)]
    part: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct WorkRow {
    #[serde(default)]
    location: String,
    #[serde(default)]
    addresses: Vec<String>,
    #[serde(default)]
    units: Vec<WorkUnit>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct WorkUnit {
    #[serde(default)]
    unit: String,
    #[serde(default)]
    qty: f64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WorkEnvelope {
    report: WorkReport,
}

/// 合包与手动指令都要看此刻真实的待出库清单：直接取一次工作台快照，
/// 不走 ETag 条件缓存。只有新单到达或有人发指令时才会走到这里，一次
/// 百来 KB 的站点缓存响应很便宜，却避免了拿到旧清单漏合新单的风险。
async fn read_workbench(c: &Config) -> Result<WorkReport> {
    ensure!(!c.access_token.is_empty(), "尚未配置只读令牌");
    let mut url = base(&c.site_url)?.join("api/report")?;
    url.query_pairs_mut()
        .append_pair("format", "workbench")
        .append_pair("wb", "2");
    let response = HTTP
        .as_ref()
        .map_err(|_| anyhow!("HTTPS 客户端未就绪"))?
        .get(url)
        .bearer_auth(&c.access_token)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| anyhow!("排序站点连接失败"))?;
    ensure!(
        response.status().is_success(),
        "排序站点 HTTP {}",
        response.status().as_u16()
    );
    let envelope: WorkEnvelope = response
        .json()
        .await
        .map_err(|_| anyhow!("排序站点响应不可读"))?;
    Ok(envelope.report)
}

/// 尚未出库的看板都算待出库：包括已开始拣配但未完成的（`picking`）以及
/// 站点状态码暂时缺失 / 处于中间态的（`状态待补`）。站点把这两类留给人手动
/// 勾选，是因为可能还要补料或核状态；机器人没有第二次勾选的机会，漏掉它就会
/// 让这张单永远进不了增量包。只把明确的完成态（done / success / shipped /
/// 状态 2、3）排除，与站点 `done_head` 的完成口径一致。
fn work_order_pending(head: &WorkHead) -> bool {
    let status = head.status.trim();
    !(head.done || head.success || head.shipped || matches!(status, "2" | "3"))
}

/// 站点用数字代表供应商，打印包文件名与 App 认单都写中文名。
fn supplier_name(code: &str) -> String {
    match code.trim() {
        "574452" => "物产".into(),
        "280088" => "乔路铭".into(),
        "576075" => "美辰".into(),
        other => other.to_string(),
    }
}

fn work_suppliers(head: &WorkHead, sources: &[WorkSource]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in &head.suppliers {
        let name = name.trim();
        if !name.is_empty() && !out.iter().any(|seen| seen == name) {
            out.push(name.to_string());
        }
    }
    if out.is_empty() {
        for source in sources {
            let name = supplier_name(&source.supplier);
            if !name.is_empty() && !out.iter().any(|seen| seen == &name) {
                out.push(name);
            }
        }
    }
    if out.is_empty() {
        let name = supplier_name(&head.pdf_supplier);
        if !name.is_empty() {
            out.push(name);
        }
    }
    out
}

fn source_supplier_name(source: &WorkSource, fallback: &[String]) -> String {
    let name = supplier_name(&source.supplier);
    if !name.is_empty() {
        return name;
    }
    fallback.first().cloned().unwrap_or_default()
}

/// 打印包清单里的一份纸单是否属于这条订阅（升级时按现有包补已合包账本）。
fn pack_entry_matches_route(route: &Subscription, item: &paper_index::PackItemEntry) -> bool {
    let meta = Meta {
        supplier: item.supplier.clone(),
        suppliers: item.suppliers.clone(),
        part: item.part.clone(),
        seq: item.seq,
        board: item.board.clone(),
        outbound: item.outbound.clone(),
        direction: item.direction.clone(),
        ..Default::default()
    };
    route.matches(&item.kind, &meta)
}

fn work_summary(order: &WorkOrder) -> String {
    if order.rows.is_empty() {
        return String::new();
    }
    let mut addresses = HashSet::new();
    let mut locations: Vec<String> = Vec::new();
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    for row in &order.rows {
        for address in &row.addresses {
            let address = address.trim();
            if !address.is_empty() {
                addresses.insert(address.to_string());
            }
        }
        let location = row.location.trim();
        if !location.is_empty() && !locations.iter().any(|seen| seen == location) {
            locations.push(location.to_string());
        }
        for unit in &row.units {
            let name = unit.unit.trim();
            if !name.is_empty() && unit.qty > 0.0 {
                *totals.entry(name.to_string()).or_default() += unit.qty;
            }
        }
    }
    let qty = totals
        .iter()
        .map(|(unit, qty)| {
            if (qty.fract()).abs() < f64::EPSILON {
                format!("{qty:.0} {unit}")
            } else {
                format!("{qty:.1} {unit}")
            }
        })
        .collect::<Vec<_>>()
        .join(" + ");
    let mut bits = vec![format!("{} 种零件", order.rows.len())];
    if !qty.is_empty() {
        bits.push(qty);
    }
    bits.push(format!("{} 个地址", addresses.len()));
    if locations.len() == 1 {
        bits.push(format!("库位 {}", locations[0]));
    }
    bits.join(" · ")
}

/// 判断一份纸单是否已经由手机 App 核对出纸（当前版本、非手动未打印）。
///
/// 文件还在时按 mtime/size 核对当前版本；文件已被 App 或知微清理掉时，
/// 只要共享状态仍是已打印且索引里没有更新的版本，就算作已打印。否则清理后
/// 下一轮合并待出库单会把同一份 PDF 从站点重新拉回来，重新变成「未打印」。
async fn paper_is_printed(
    root: &Path,
    state: Option<&PrintState>,
    name: &str,
    rel: &str,
    indexed: Option<&paper_index::Entry>,
) -> bool {
    let Some(mark) = state.and_then(|state| state.files.get(name)) else {
        return false;
    };
    if mark.printed_at <= 0 || mark.manual_unprinted {
        return false;
    }
    let path = root.join(rel);
    if let Ok(metadata) = tokio::fs::metadata(&path).await
        && metadata.is_file()
    {
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        if mark.mtime == mtime && mark.size == metadata.len() {
            return true;
        }
        // 文件时间被重写但 App 已确认过同一内容指纹：仍算已打印，不把同一份单拉回包。
        if !mark.sha256.is_empty()
            && let Ok(bytes) = tokio::fs::read(&path).await
        {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            use sha2::{Digest, Sha256};
            return STANDARD.encode(Sha256::digest(&bytes)) == mark.sha256;
        }
        return false;
    }
    // 文件不在了：索引若还记着另一版，说明这一版并没有被确认，不能当成已打印。
    !matches!(
        indexed,
        Some(entry)
            if (entry.mtime > 0 && entry.mtime != mark.mtime)
                || (entry.size > 0 && entry.size != mark.size)
    )
}

/// 打印包选单范围。自动增量包只用 `Unpacked`；手动「排序打印」可按场景选其余范围。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectMode {
    /// 待出库、App 尚未核对打印的。
    Unprinted,
    /// 待出库全部，含已打印。
    All,
    /// 待出库、尚未合进过打印包（或纸单已更新）的新单；自动增量包使用。
    Unpacked,
    /// 已打印但还没出库的（丢单/补打）。
    Printed,
}

/// 从站点当前工作台投影出待出库纸单，附上「已经由 App 核对打印」与
/// 「已经合进过打印包」两项事实；后续按场景过滤，不重复扫文件。
struct PlannedItem {
    item: PackItem,
    printed: bool,
    packed: bool,
}

async fn plan_pending_states(
    c: &Config,
    route: &Subscription,
    apply_shift: bool,
    t: i64,
) -> Result<Vec<PlannedItem>> {
    let report = read_workbench(c).await?;
    let root = paper_root();
    let print_state = read_print_state().await;
    let index = paper_index::entries(&root).await.unwrap_or_default();
    let packed = peek(&route.key(), |s| s.packed_items.clone())
        .await
        .unwrap_or_default();
    let plan = PlanContext {
        t,
        apply_shift,
        print_state: print_state.as_ref(),
        index: &index,
        root: &root,
        packed: &packed,
    };
    collect_pending_items(&report, route, &plan).await
}

fn filter_planned(states: Vec<PlannedItem>, mode: SelectMode) -> Vec<PackItem> {
    states
        .into_iter()
        .filter(|state| match mode {
            SelectMode::All => true,
            SelectMode::Unprinted => !state.printed,
            SelectMode::Unpacked => !state.printed && !state.packed,
            SelectMode::Printed => state.printed,
        })
        .map(|state| state.item)
        .collect()
}

/// 从站点当前工作台投影出「待出库」纸单，按事件一致的规范文件名落到
/// `Download/知微纸单/YYYY-MM/`。只做筛选与命名，不在这里下载/合并。
async fn plan_pending_items(
    c: &Config,
    route: &Subscription,
    mode: SelectMode,
    apply_shift: bool,
    t: i64,
) -> Result<Vec<PackItem>> {
    let states = plan_pending_states(c, route, apply_shift, t).await?;
    Ok(filter_planned(states, mode))
}

struct PlanContext<'a> {
    t: i64,
    apply_shift: bool,
    print_state: Option<&'a PrintState>,
    index: &'a BTreeMap<String, paper_index::Entry>,
    root: &'a Path,
    /// 已经合进过打印包的纸单 id → 版本。
    packed: &'a BTreeMap<String, PackedMark>,
}

/// 磁盘文件当前版本（mtime 毫秒、字节数）；文件已被清理时退回索引里记的版本。
async fn paper_version(
    root: &Path,
    rel: &str,
    entry: Option<&paper_index::Entry>,
) -> Option<(i64, u64)> {
    if let Ok(metadata) = tokio::fs::metadata(root.join(rel)).await
        && metadata.is_file()
    {
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        return Some((mtime, metadata.len()));
    }
    entry
        .filter(|entry| entry.mtime > 0 && entry.size > 0)
        .map(|entry| (entry.mtime, entry.size))
}

/// 这份纸单是否已经在某个打印包里合过同一版。
///
/// 1.150 及更早的旧账只记 id（`name` 为空），按已合过算；新账按文件名 +
/// mtime/size 比对，纸单重新渲染后自动算新版本，可以再次进入增量包。
fn packed_mark_covers(mark: &PackedMark, item: &PackItem, version: Option<(i64, u64)>) -> bool {
    if mark.name.is_empty() && mark.mtime == 0 {
        return true;
    }
    if !mark.name.is_empty() && mark.name != item.name {
        return false;
    }
    if mark.mtime > 0 && mark.size > 0 {
        return match version {
            Some((mtime, size)) => mtime == mark.mtime && size == mark.size,
            // 文件已清理且索引里没有更新版本：仍算同一版，不把旧单拉回。
            None => true,
        };
    }
    if !mark.digest.is_empty() && !item.digest.is_empty() {
        return mark.digest == item.digest;
    }
    true
}

async fn collect_pending_items(
    report: &WorkReport,
    route: &Subscription,
    plan: &PlanContext<'_>,
) -> Result<Vec<PlannedItem>> {
    let PlanContext {
        t,
        apply_shift,
        print_state,
        index,
        root,
        packed,
    } = *plan;
    let mut items = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    // 只用于诊断日志：这一轮工作台里有多少单、为什么没进候选。
    let mut seen_orders = 0usize;
    let mut pending_orders = 0usize;
    let mut seen_deliveries = 0usize;
    let mut pending_deliveries = 0usize;
    let mut filtered = 0usize;
    let mut shift_skipped = 0usize;
    for order in &report.orders {
        seen_orders += 1;
        if !work_order_pending(&order.head) {
            continue;
        }
        pending_orders += 1;
        let suppliers = work_suppliers(&order.head, &order.pdf_sources);
        let part = if order.part.trim().is_empty() {
            order.head.part.trim().to_string()
        } else {
            order.part.trim().to_string()
        };
        let created = if order.head.created > 0 {
            order.head.created
        } else {
            t
        };
        let meta = Meta {
            supplier: suppliers.first().cloned().unwrap_or_default(),
            suppliers: suppliers.clone(),
            part: part.clone(),
            seq: order.supplier_seqs.values().min().copied(),
            board: order.head.board.clone(),
            outbound: order.head.outbound.clone(),
            direction: order.direction.clone(),
            ..Default::default()
        };
        if !route.matches("board", &meta) {
            filtered += 1;
            continue;
        }
        if apply_shift && !route.shift.accepts(created, t) {
            shift_skipped += 1;
            continue;
        }
        for source in &order.pdf_sources {
            if source.id.trim().is_empty() || !used.insert(source.id.clone()) {
                continue;
            }
            let supplier = source_supplier_name(source, &suppliers);
            let seq = order
                .supplier_seqs
                .get(&supplier)
                .copied()
                .or(meta.seq);
            let board = if source.board.trim().is_empty() {
                order.head.board.clone()
            } else {
                source.board.clone()
            };
            let outbound = if source.outbound.trim().is_empty() {
                order.head.outbound.clone()
            } else {
                source.outbound.clone()
            };
            let source_meta = Meta {
                supplier: supplier.clone(),
                suppliers: suppliers.clone(),
                part: part.clone(),
                seq,
                board: board.clone(),
                outbound: outbound.clone(),
                direction: order.direction.clone(),
                ..Default::default()
            };
            let pdf = Pdf {
                id: source.id.clone(),
                name: source.name.clone(),
                outbound: outbound.clone(),
            };
            let rel = paper_rel_path("board", &pdf, &source_meta, created, None);
            let name = paper_name(&rel).to_string();
            let entry = index.get(&name);
            let item = PackItem {
                id: source.id.clone(),
                name,
                path: rel,
                kind: "board".into(),
                supplier,
                suppliers: suppliers.clone(),
                part: part.clone(),
                seq,
                board,
                outbound,
                direction: order.direction.clone(),
                summary: entry
                    .map(|entry| entry.summary.clone())
                    .filter(|summary| !summary.trim().is_empty())
                    .unwrap_or_else(|| work_summary(order)),
                created,
                event: entry
                    .map(|entry| entry.event.clone())
                    .filter(|event| !event.trim().is_empty())
                    .unwrap_or_else(|| format!("board:{}", order.head.board)),
                digest: entry.map(|entry| entry.digest.clone()).unwrap_or_default(),
                mtime: 0,
                size: 0,
            };
            let printed = paper_is_printed(root, print_state, &item.name, &item.path, entry).await;
            let version = paper_version(root, &item.path, entry).await;
            let packed = packed
                .get(&item.id)
                .is_some_and(|mark| packed_mark_covers(mark, &item, version));
            items.push(PlannedItem {
                item,
                printed,
                packed,
            });
        }
    }
    for delivery in &report.deliveries {
        seen_deliveries += 1;
        if delivery.head.shipped {
            continue;
        }
        pending_deliveries += 1;
        let suppliers = work_suppliers(&delivery.head, &delivery.pdf_sources);
        let part = if delivery.part.trim().is_empty() {
            delivery.head.part.trim().to_string()
        } else {
            delivery.part.trim().to_string()
        };
        let created = if delivery.head.created > 0 {
            delivery.head.created
        } else {
            t
        };
        let meta = Meta {
            supplier: suppliers.first().cloned().unwrap_or_default(),
            suppliers: suppliers.clone(),
            part: part.clone(),
            board: delivery.head.board.clone(),
            outbound: delivery.head.outbound.clone(),
            ..Default::default()
        };
        if !route.matches("delivery", &meta) {
            filtered += 1;
            continue;
        }
        if apply_shift && !route.shift.accepts(created, t) {
            shift_skipped += 1;
            continue;
        }
        for source in &delivery.pdf_sources {
            if source.id.trim().is_empty() || !used.insert(source.id.clone()) {
                continue;
            }
            let supplier = source_supplier_name(source, &suppliers);
            let board = if source.board.trim().is_empty() {
                delivery.head.board.clone()
            } else {
                source.board.clone()
            };
            let outbound = if source.outbound.trim().is_empty() {
                delivery.head.outbound.clone()
            } else {
                source.outbound.clone()
            };
            let source_meta = Meta {
                supplier: supplier.clone(),
                suppliers: suppliers.clone(),
                part: part.clone(),
                board: board.clone(),
                outbound: outbound.clone(),
                ..Default::default()
            };
            let pdf = Pdf {
                id: source.id.clone(),
                name: source.name.clone(),
                outbound: outbound.clone(),
            };
            let rel = paper_rel_path("delivery", &pdf, &source_meta, created, None);
            let name = paper_name(&rel).to_string();
            let entry = index.get(&name);
            let item = PackItem {
                id: source.id.clone(),
                name,
                path: rel,
                kind: "delivery".into(),
                supplier,
                suppliers: suppliers.clone(),
                part: part.clone(),
                seq: None,
                board,
                outbound,
                direction: String::new(),
                summary: entry.map(|entry| entry.summary.clone()).unwrap_or_default(),
                created,
                event: entry
                    .map(|entry| entry.event.clone())
                    .filter(|event| !event.trim().is_empty())
                    .unwrap_or_else(|| format!("delivery:{}", delivery.head.id)),
                digest: entry.map(|entry| entry.digest.clone()).unwrap_or_default(),
                mtime: 0,
                size: 0,
            };
            let printed = paper_is_printed(root, print_state, &item.name, &item.path, entry).await;
            let version = paper_version(root, &item.path, entry).await;
            let packed = packed
                .get(&item.id)
                .is_some_and(|mark| packed_mark_covers(mark, &item, version));
            items.push(PlannedItem {
                item,
                printed,
                packed,
            });
        }
    }
    crate::debug!(
        target: "Plugin/GLES",
        "待出库投影（{}）：排序单 {pending_orders}/{seen_orders} 待出库，配送单 {pending_deliveries}/{seen_deliveries} 待发货；筛选排除 {filtered}，班次排除 {shift_skipped}，候选 {} 份",
        route.label(),
        items.len()
    );
    if items.is_empty() && seen_orders > 0 {
        let sample = report
            .orders
            .iter()
            .take(3)
            .map(|order| {
                let head = &order.head;
                format!(
                    "{}[status={} done={} success={} picked={} shipped={} created={}]",
                    if head.board.is_empty() { &head.id } else { &head.board },
                    head.status.trim(),
                    head.done,
                    head.success,
                    head.picked,
                    head.shipped,
                    head.created
                )
            })
            .collect::<Vec<_>>()
            .join("；");
        crate::debug!(
            target: "Plugin/GLES",
            "待出库投影为空，工作台前几单：{sample}"
        );
    }
    items.sort_by(|left, right| {
        let a = &left.item;
        let b = &right.item;
        a.created
            .cmp(&b.created)
            .then_with(|| a.supplier.cmp(&b.supplier))
            .then_with(|| a.part.cmp(&b.part))
            .then_with(|| a.seq.cmp(&b.seq))
            .then_with(|| a.board.cmp(&b.board))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(items)
}

/// 确保这些纸单都已落盘，返回成功读取的 PDF 字节、更新后的条目与失败项。
/// `tolerant` 时只有看板件配送单允许跳过：站点暂时渲染不出来时先合其余纸单，
/// 不让一张滞留配送单卡住整包排序单；失败项由调用方安排稍后重试。
async fn load_pack_sources_split(
    c: &Config,
    root: &Path,
    items: &[PackItem],
    tolerant: bool,
) -> Result<(Vec<Vec<u8>>, Vec<PackItem>, Vec<(String, String)>)> {
    let mut blobs = Vec::with_capacity(items.len());
    let mut loaded = Vec::with_capacity(items.len());
    let mut failed = Vec::new();
    let mut facts = Vec::with_capacity(items.len());
    let mut total = 0u64;
    for source in items {
        let mut item = source.clone();
        let path = root.join(&item.path);
        let fetched = async {
            let bytes = if pdf_is_complete(&path).await {
                tokio::fs::read(&path)
                    .await
                    .map_err(|error| anyhow!("纸单读不回来（{}）：{error}", path.display()))?
            } else {
                let mut bytes = fetch_pdf(c, &item.id).await?;
                if kind_matches("delivery", &item.kind) {
                    match pdf::a4_portrait(&bytes) {
                        Ok(a4) => bytes = a4,
                        Err(error) => {
                            crate::warn!(
                                target: "Plugin/GLES",
                                "看板件配送单转 A4 失败，先发原版（打印时可能需要手动缩放）：{error}"
                            );
                        }
                    }
                }
                write_paper_file_if_changed(&path, &bytes).await?;
                bytes
            };
            total = total.saturating_add(bytes.len() as u64);
            ensure!(total <= 64 * 1024 * 1024, "这一批纸单总量太大，无法合并");
            let metadata = tokio::fs::metadata(&path)
                .await
                .map_err(|error| anyhow!("纸单落盘后读不到：{error}"))?;
            ensure!(
                metadata.len() == bytes.len() as u64,
                "纸单在读取时发生变化，请稍后重试"
            );
            let mtime_ms = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_millis() as i64)
                .unwrap_or_else(now_ms);
            Ok::<_, anyhow::Error>((bytes, metadata.len(), mtime_ms))
        }
        .await;
        let (bytes, size, mtime_ms) = match fetched {
            Ok(value) => value,
            Err(error) if tolerant && kind_matches("delivery", &item.kind) => {
                crate::warn!(
                    target: "Plugin/GLES",
                    "看板件配送单 PDF 暂不可用（{error}），先合其余纸单，稍后自动重试"
                );
                failed.push((item.name.clone(), error.to_string()));
                continue;
            }
            Err(error) => return Err(error),
        };
        item.mtime = mtime_ms;
        item.size = size;
        item.digest = format!("{:x}", md5::compute(&bytes));
        facts.push((
            item.name.clone(),
            paper_index::Entry {
                id: item.id.clone(),
                path: item.path.clone(),
                kind: item.kind.clone(),
                supplier: item.supplier.clone(),
                suppliers: item.suppliers.clone(),
                part: item.part.clone(),
                seq: item.seq,
                board: item.board.clone(),
                outbound: item.outbound.clone(),
                direction: item.direction.clone(),
                created: item.created,
                summary: item.summary.clone(),
                digest: item.digest.clone(),
                event: item.event.clone(),
                mtime: item.mtime,
                size: item.size,
                at: now(),
            },
        ));
        loaded.push(item);
        blobs.push(bytes);
    }
    if !facts.is_empty()
        && let Err(error) = paper_index::remember_many(root, facts).await
    {
        crate::warn!(target: "Plugin/GLES", "纸单索引未更新：{error}");
    }
    Ok((blobs, loaded, failed))
}

/// 严格取齐一批纸单；供手动「排序打印」与单份发送使用，失败时直接报错。
async fn load_pack_sources(
    c: &Config,
    root: &Path,
    items: &mut [PackItem],
) -> Result<Vec<Vec<u8>>> {
    let (blobs, loaded, _) = load_pack_sources_split(c, root, items, false).await?;
    for (dst, src) in items.iter_mut().zip(loaded) {
        *dst = src;
    }
    Ok(blobs)
}

/// 一张纸单是不是看板件配送单。
///
/// 配送单是随货标签，不按人手一份的节奏重复；除了 `kind`，还认文件名里的
/// 「看板件配送单」与旧版 `配送单-` 前缀，旧台账没有填 kind 也不会漏判。
fn is_delivery_item(item: &PackItem) -> bool {
    kind_matches("delivery", &item.kind)
        || item.name.contains("看板件配送单")
        || item.name.starts_with("配送单-")
        || item.path.contains("看板件配送单")
}

/// 这一份纸单在打印包里实际排几份：配送单永远 1 份，排序单按配置。
fn item_copies(item: &PackItem, copies: u32) -> u32 {
    if is_delivery_item(item) { 1 } else { copies }
}

/// 打印包里的份数说明：配送单固定 1 份，只有排序单按配置重复。
fn copies_text(copies: u32, items: &[PackItem]) -> String {
    let delivery = items.iter().filter(|item| is_delivery_item(item)).count();
    let boards = items.len().saturating_sub(delivery);
    if copies <= 1 {
        "每份 1 份".into()
    } else if boards == 0 {
        "配送单固定 1 份".into()
    } else if delivery > 0 {
        format!("排序单每份 {copies} 份，配送单固定 1 份")
    } else {
        format!("每份 {copies} 份")
    }
}

/// 打印包文件名：出单时刻 + 份数 + 内容指纹。同一内容重推时名字不变，
/// 内容变了（指纹不同）就是另一个包，不会被旧出纸记录误认成已打印。
fn pack_name(created: i64, items: &[PackItem], copies: u32, guides: &[Vec<u8>]) -> String {
    let stamp = chrono::DateTime::from_timestamp(created, 0)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch"))
        .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).expect("东八区"))
        .format("%Y%m%d-%H%M")
        .to_string();
    // 指纹按每份纸单实际排的份数算：配送单固定 1 份，排序单跟随配置；
    // 改了配置份数或某份单的类型，就会生成另一个包名。
    let mut key = String::new();
    for item in items {
        key.push_str(&item.name);
        key.push('|');
        key.push_str(&item.digest);
        key.push('|');
        key.push_str(&item.id);
        key.push('|');
        key.push_str(if is_delivery_item(item) { "delivery" } else { "board" });
        key.push('|');
        key.push_str(&item_copies(item, copies).to_string());
        key.push('\n');
    }
    for guide in guides {
        key.push_str(&format!("guide:{:x}\n", md5::compute(guide)));
    }
    let hash = format!("{:x}", md5::compute(key.as_bytes()));
    // 只有真的存在会重复排版的排序单时才在文件名里标 ×N；
    // 全是配送单时实际每份只出 1 张，写 ×N 会让现场误认。
    let tag = if copies > 1 && items.iter().any(|item| !is_delivery_item(item)) {
        format!("×{copies}")
    } else {
        String::new()
    };
    let suffix = if guides.is_empty() { "" } else { "-含速查" };
    format!(
        "知微打印包-{stamp}-{}份{tag}{suffix}-{}.pdf",
        items.len(),
        &hash[..8.min(hash.len())]
    )
}

/// 配置里的打印份数，限制在合并器接受的范围内；旧配置缺这一项时是 1。
fn copies(c: &Config) -> u32 {
    u32::try_from(c.print_copies)
        .ok()
        .filter(|copies| (1..=merge::MAX_COPIES).contains(copies))
        .unwrap_or(1)
}

/// 收件箱会持续带上可渲染的出库单。只给「文本已经推给微信」的单排队：
/// 纸单晚到也好、站点收件箱窗口只剩一天也好，队列里的 id 会一直留到发出去为止。
/// 已经发过的、已经排进来的都不重复；同一 id 的指纹变了才覆盖同一份文件。
fn watch_pdfs(state: &mut Delivery, events: &[Event], t: i64) -> bool {
    let mut changed = false;
    let before_done = state.pdf_done.len();
    state.pdf_done.retain(|_, at| *at >= t - PDF_KEEP);
    changed |= state.pdf_done.len() != before_done;
    let before_want = state.want.len();
    state.want.retain(|_, created| *created >= t - PDF_KEEP);
    changed |= state.want.len() != before_want;
    let before_packed = state.packed_items.len();
    state
        .packed_items
        .retain(|_, mark| mark.at >= t - PDF_KEEP);
    changed |= state.packed_items.len() != before_packed;
    // `files` 只服务最近一个月的事件：更老的纸单仍在目录里，由 App 的打印状态
    // 与清理逻辑负责，不必把台账越攒越大。
    let before_files = state.files.len();
    state.files.retain(|_, file| file.created >= t - 30 * 86400);
    changed |= state.files.len() != before_files;
    for e in events {
        if !state.want.contains_key(&e.key) {
            continue;
        }
        for EventPaper {
            pdf,
            name,
            rel,
            summary,
        } in event_papers(e)
        {
            let candidate = pending_for(e, &pdf, name, rel, summary);
            let stored = state.files.get(&candidate.name).cloned();
            let done = state.pdf_done.contains_key(&pdf.id);
            let current = stored.as_ref().is_some_and(|file| {
                file.sent_at > 0 && (e.digest.is_empty() || file.digest == e.digest)
            });
            if current {
                // 旧版只记了 pdf_done、没有 files：新版本看到同一指纹不重发。
                // 这里只补上已发记录，不动微信、不动文件。
                if !done {
                    state.pdf_done.insert(pdf.id.clone(), t);
                    changed = true;
                }
                continue;
            }
            // 升级前已经发过、又没有落盘记录的旧单：不再补一遍微信，但把最近一小时
            // 的单补回本地，手机上至少能看到这一小时的新单。更老的交班单不翻出来。
            if done && stored.is_none() {
                if e.created < t - 3600 {
                    continue;
                }
                // 旧版本已经用旧文件名落过这一单（刚升级、收件箱还在）：别再复制
                // 一份新名字，否则 App 会把同一张纸单列两次。等这单重新渲染时，
                // 自然走到新名字。
                if legacy_copies(state, e) >= e.pdfs.len() {
                    continue;
                }
                if let Some(pending) = state.pdfs.get_mut(&pdf.id) {
                    let (_, meta_changed) = refresh_pending(pending, candidate);
                    changed |= meta_changed;
                    continue;
                }
                state.pdfs.insert(
                    pdf.id.clone(),
                    PendingPdf {
                        send: false,
                        ..candidate
                    },
                );
                changed = true;
                continue;
            }
            if let Some(pending) = state.pdfs.get_mut(&pdf.id) {
                let (identity_changed, meta_changed) = refresh_pending(pending, candidate);
                if identity_changed {
                    pending.send = true;
                    // 内容变了就尽快重取/重写；失败次数与退避重新开始。
                    pending.next = 0;
                    pending.tries = 0;
                }
                changed |= identity_changed || meta_changed;
                continue;
            }
            state.pdfs.insert(pdf.id.clone(), candidate);
            changed = true;
        }
    }
    changed
}

/// 同一事件在旧文件名下已经落过几份。升级时收件箱仍在 24 小时窗口里，
/// 用它避免把已经发过的单再用新名字复制一份。
fn legacy_copies(state: &Delivery, e: &Event) -> usize {
    let board = e.meta.board.trim();
    if board.is_empty() {
        return 0;
    }
    state
        .files
        .values()
        .filter(|file| {
            file.created == e.created
                && file.sent_at > 0
                && (file.path.contains(&format!("看板{board}"))
                    || file.path.contains(&format!("-{board}-"))
                    || file.path.contains(&format!("{board}.pdf")))
        })
        .count()
}

/// 一张纸单在队列里的完整身份：文件名、路径、指纹与给 App 认单的结构化事实。
fn pending_for(e: &Event, pdf: &Pdf, name: String, rel: String, summary: String) -> PendingPdf {
    PendingPdf {
        name,
        kind: e.kind.clone(),
        path: rel,
        digest: e.digest.clone(),
        send: true,
        created: e.created,
        next: 0,
        tries: 0,
        supplier: e.meta.supplier.clone(),
        suppliers: e.meta.suppliers.clone(),
        part: e.meta.part.clone(),
        seq: e.meta.seq,
        board: e.meta.board.clone(),
        outbound: if pdf.outbound.trim().is_empty() {
            e.meta.outbound.clone()
        } else {
            pdf.outbound.clone()
        },
        direction: e.meta.direction.clone(),
        summary,
        event: e.key.clone(),
    }
}

/// 把收件箱里的最新事实合并进已在队列里的纸单。
///
/// 返回 `(内容变了, 只是备注变了)`：
/// - 内容变（名字、路径、指纹、出单时间）才重取、重发；
/// - 只多了供应商/序/摘要这类认得单的字段时只更新索引，不动微信与退避。
fn refresh_pending(pending: &mut PendingPdf, candidate: PendingPdf) -> (bool, bool) {
    let identity_changed = pending.name != candidate.name
        || pending.path != candidate.path
        || pending.kind != candidate.kind
        || pending.digest != candidate.digest
        || pending.created != candidate.created;
    let meta_changed = pending.supplier != candidate.supplier
        || pending.suppliers != candidate.suppliers
        || pending.part != candidate.part
        || pending.seq != candidate.seq
        || pending.board != candidate.board
        || pending.outbound != candidate.outbound
        || pending.direction != candidate.direction
        || pending.summary != candidate.summary
        || pending.event != candidate.event;
    if identity_changed || meta_changed {
        pending.name = candidate.name;
        pending.path = candidate.path;
        pending.kind = candidate.kind;
        pending.digest = candidate.digest;
        pending.created = candidate.created;
        pending.supplier = candidate.supplier;
        pending.suppliers = candidate.suppliers;
        pending.part = candidate.part;
        pending.seq = candidate.seq;
        pending.board = candidate.board;
        pending.outbound = candidate.outbound;
        pending.direction = candidate.direction;
        pending.summary = candidate.summary;
        pending.event = candidate.event;
    }
    (identity_changed, meta_changed)
}

/// 下载目录里的唯一文件。存在且完整、账本里也没有更新的指纹就复用；
/// 否则按 id 向站点取一次、原子覆盖同一路径。绝不另存第二份。
async fn ensure_paper_file(
    c: &Config,
    id: &str,
    pending: &PendingPdf,
    existing: Option<&StoredPdf>,
) -> Result<StoredPdf> {
    let rel = if pending.path.is_empty() {
        paper_rel_path(
            &pending.kind,
            &Pdf {
                id: id.to_string(),
                name: String::new(),
                outbound: pending.outbound.clone(),
            },
            &Meta {
                supplier: pending.supplier.clone(),
                suppliers: pending.suppliers.clone(),
                part: pending.part.clone(),
                seq: pending.seq,
                board: pending.board.clone(),
                outbound: pending.outbound.clone(),
                direction: pending.direction.clone(),
                ..Default::default()
            },
            pending.created,
            None,
        )
    } else {
        pending.path.clone()
    };
    let target = paper_root().join(&rel);
    let stale = existing.is_some_and(|file| {
        !pending.digest.is_empty() && !file.digest.is_empty() && file.digest != pending.digest
    });
    if !stale && pdf_is_complete(&target).await {
        return stored_pdf(&target, &rel, id, pending).await;
    }
    let mut bytes = fetch_pdf(c, id).await?;
    let delivery = pending.kind.eq_ignore_ascii_case("delivery")
        || pending.kind == "配送单"
        || pending.name.starts_with("配送单-");
    if delivery {
        match pdf::a4_portrait(&bytes) {
            Ok(a4) => bytes = a4,
            Err(error) => {
                crate::warn!(
                    target: "Plugin/GLES",
                    "看板件配送单转 A4 失败，先发原版（打印时可能需要手动缩放）：{error}"
                );
            }
        }
    }
    write_paper_file_if_changed(&target, &bytes).await?;
    stored_pdf(&target, &rel, id, pending).await
}

async fn stored_pdf(path: &Path, rel: &str, id: &str, pending: &PendingPdf) -> Result<StoredPdf> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|error| anyhow!("纸单落盘后读不到：{error}"))?;
    let mtime_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_else(now_ms);
    Ok(StoredPdf {
        path: rel.to_string(),
        id: id.to_string(),
        created: pending.created,
        mtime_ms,
        size: metadata.len(),
        digest: pending.digest.clone(),
        sent_at: 0,
    })
}

/// 补发还没发出去的纸单。站点点一次 WMS 模板渲染要几百毫秒到几秒，所以慢慢来：
/// 一轮最多几份，按出单先后发；失败只退避重试，**永远不丢单**。
/// 返回这一轮处理了几份，调用方用它在有积压时接着跑。
async fn drain_pdfs(c: &Config, route: &Subscription) -> Result<usize> {
    let key = route.key();
    let due = peek(&key, |s| {
        let t = now();
        let mut due: Vec<(i64, String)> = s
            .pdfs
            .iter()
            .filter(|(_, p)| p.next <= t)
            .map(|(id, p)| (p.created, id.clone()))
            .collect();
        due.sort();
        due.truncate(PDF_BATCH);
        due.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    })
    .await?;
    if due.is_empty() {
        return Ok(0);
    }
    let mut done = 0;
    for id in due {
        let Some(pending) = peek(&key, |s| s.pdfs.get(&id).cloned()).await? else {
            continue;
        };
        if !route.shift.active(now()) {
            break;
        }
        let sender = if pending.send && route.shift.active(pending.created) {
            Some(wechat::Route::resolve(&route.target)?)
        } else {
            None
        };
        let existing = peek(&key, |s| s.files.get(&pending.name).cloned()).await?;
        let stored = match ensure_paper_file(c, &id, &pending, existing.as_ref()).await {
            Ok(stored) => stored,
            Err(error) => {
                note_pdf_failure(
                    &key,
                    &id,
                    pending.tries,
                    route,
                    &format!("暂不可用（{error}）"),
                )
                .await?;
                done += 1;
                continue;
            }
        };
        let path = paper_root().join(&stored.path);
        // 文件已经原子落盘，就把认单事实写给 App。索引写失败只降级显示，
        // 不影响接下来的微信发送与打印。
        let fact = paper_index::Entry {
            id: id.clone(),
            path: stored.path.clone(),
            kind: pending.kind.clone(),
            supplier: pending.supplier.clone(),
            suppliers: pending.suppliers.clone(),
            part: pending.part.clone(),
            seq: pending.seq,
            board: pending.board.clone(),
            outbound: pending.outbound.clone(),
            direction: pending.direction.clone(),
            created: pending.created,
            summary: pending.summary.clone(),
            digest: pending.digest.clone(),
            event: pending.event.clone(),
            mtime: stored.mtime_ms,
            size: stored.size,
            at: now(),
        };
        if let Err(error) = paper_index::remember(&paper_root(), &pending.name, fact).await {
            crate::warn!(target: "Plugin/GLES", "纸单索引未更新：{error}");
        }
        if !route.shift.active(now()) {
            break;
        }
        let bytes = if sender.is_some() {
            match tokio::fs::read(&path).await {
                Ok(bytes) => Some(bytes),
                Err(error) => {
                    note_pdf_failure(
                        &key,
                        &id,
                        pending.tries,
                        route,
                        &format!("文件读不回来（{error}）"),
                    )
                    .await?;
                    done += 1;
                    continue;
                }
            }
        } else {
            None
        };
        let t = now();
        let outcome = match bytes {
            Some(bytes) => sender
                .as_ref()
                .ok_or_else(|| anyhow!("微信发送器缺失"))?
                .send_file(bytes, &pending.name)
                .await
                .map_err(|error| format!("未发出（{error}）")),
            None => Ok(()),
        };
        match outcome {
            Ok(()) => {
                update(&key, |s| {
                    s.pdfs.remove(&id);
                    s.pdf_done.insert(id, t);
                    s.files.insert(
                        pending.name.clone(),
                        StoredPdf {
                            sent_at: t,
                            ..stored.clone()
                        },
                    );
                })
                .await?;
            }
            Err(message) => {
                note_pdf_failure(&key, &id, pending.tries, route, &message).await?;
            }
        }
        done += 1;
    }
    Ok(done)
}

/// 打印包目录：`Download/知微纸单/打印包/`。与月份目录分开，App 单独一个入口。
fn pack_dir() -> PathBuf {
    paper_root().join("打印包")
}

async fn pack_file_ok(path: &Path) -> bool {
    pdf_is_complete(path).await
}

/// 同一时刻只让一个流程合并/替换打印包：自动同步与手动指令可能同时到达。
static PACKING: Mutex<()> = Mutex::const_new(());

struct BuiltPack {
    name: String,
    pages: u32,
    guide_count: usize,
    created: i64,
    items: Vec<PackItem>,
    size: u64,
    fresh: bool,
    /// 本次因暂时不可用而跳过的配送单数量；>0 时下一分钟自动重试补齐。
    skipped: usize,
}

/// 已存在的同内容包只有在文件完整、清单也认得出页数时才复用，否则重算一遍。
async fn existing_pack_pages(root: &Path, name: &str) -> Option<u32> {
    let file = root.join("打印包").join(name);
    if !pack_file_ok(&file).await {
        return None;
    }
    paper_index::packs(root)
        .await
        .ok()
        .and_then(|packs| packs.get(name).map(|pack| pack.pages))
        .filter(|pages| *pages > 0)
}

/// 新包落盘后收掉被它完整覆盖的旧包：只有旧包的全部成员（同版本）都在新包里、
/// 份数设置一致、旧包未打印也未被 App 预览固定时才删。自动增量包彼此不重叠，
/// 不会误删上一批；手动「全部」或补齐拆单时，旧包才不会在 App 里和新包并存。
async fn retire_superseded(root: &Path, state: Option<&PrintState>, keep: &str) -> usize {
    let manifests = match paper_index::packs(root).await {
        Ok(manifests) => manifests,
        Err(error) => {
            crate::warn!(target: "Plugin/GLES", "旧打印包核对失败，本轮不清理：{error}");
            return 0;
        }
    };
    let Some(new_pack) = manifests.get(keep) else {
        return 0;
    };
    let mut retired = 0usize;
    for (old, pack) in &manifests {
        if old == keep || pack.items.is_empty() || pack.copies != new_pack.copies {
            continue;
        }
        let covered = pack.items.iter().all(|old_item| {
            old_item.mtime > 0
                && old_item.size > 0
                && new_pack.items.iter().any(|new_item| {
                    new_item.name == old_item.name
                        && new_item.mtime == old_item.mtime
                        && new_item.size == old_item.size
                })
        });
        if !covered {
            continue;
        }
        if let Some(mark) = state.and_then(|state| state.packs.get(old))
            && (mark.printed_at > 0 || mark.pinned_until > now_ms())
        {
            continue;
        }
        let path = root.join("打印包").join(old);
        let mut removed = false;
        if path.is_file() {
            match tokio::fs::remove_file(&path).await {
                Ok(()) => removed = true,
                Err(error) => {
                    crate::warn!(target: "Plugin/GLES", "被覆盖的旧打印包 {old} 删除失败：{error}");
                }
            }
        }
        if let Err(error) = paper_index::forget_pack(root, old).await {
            crate::warn!(target: "Plugin/GLES", "旧打印包索引 {old} 删除失败：{error}");
        }
        if removed {
            retired += 1;
            crate::info!(target: "Plugin/GLES", "旧打印包已被更完整的新包替换：{old}");
        }
    }
    retired
}

fn guide_ids(items: &[PackItem]) -> Vec<&str> {
    items.iter().filter(|it| !is_delivery_item(it)).map(|it| it.id.as_str()).collect()
}

/// 自动与手动合包必须采用相同的顺序、份数和速查选项。失败交给原有重试流程。
async fn build_pack(
    c: &Config,
    root: &Path,
    items: &[PackItem],
    blobs: Vec<Vec<u8>>,
    t: i64,
    print_state: Option<&PrintState>,
) -> Result<BuiltPack> {
    let mut guides = Vec::new();
    if c.print_sort_guides {
        let ids = guide_ids(items);
        for batch in ids.chunks(64) {
            ensure!(
                batch.iter().all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())),
                "排序单编号无效"
            );
            match fetch_document(c, &format!("api/sort-guide/{}", batch.join(",")), true).await {
                Ok(bytes) => guides.push(bytes),
                Err(error) => {
                    // 老站点没有速查接口、或某张单在站点侧暂时排不出来：原纸单
                    // 仍然可以打印，不能因为包尾的速查把整包卡死。鉴权与网络抖动
                    // 继续走原有重试；只对明确的请求错误降级为「不带速查」。
                    let fallback = error
                        .downcast_ref::<SiteHttpError>()
                        .is_some_and(|failure| {
                            matches!(
                                failure.status,
                                400 | 404 | 405 | 409 | 410 | 422 | 501
                            )
                        });
                    if fallback {
                        crate::warn!(
                            target: "Plugin/GLES",
                            "排序速查暂不可用（{error}），本包先只合并原纸单"
                        );
                        guides.clear();
                        break;
                    }
                    return Err(anyhow!(
                        "排序速查未取齐（{error}），可关闭速查后重试"
                    ));
                }
            }
        }
    }
    ensure_pack_file(root, items, blobs, guides, copies(c), t, print_state).await
}

/// 合并并写出打印包，或复用内容相同的现成包；返回包名、页数与清单事实。
async fn ensure_pack_file(
    root: &Path,
    items: &[PackItem],
    blobs: Vec<Vec<u8>>,
    guides: Vec<Vec<u8>>,
    copies: u32,
    t: i64,
    print_state: Option<&PrintState>,
) -> Result<BuiltPack> {
    ensure!(items.len() >= 2, "至少需要两份纸单才值得合并");
    ensure!(blobs.len() == items.len(), "纸单数据与打印包清单不一致");
    let created = items
        .iter()
        .map(|item| item.created)
        .filter(|created| *created > 0)
        .min()
        .unwrap_or(t);
    let name = pack_name(created, items, copies, &guides);
    let guide_count = if guides.is_empty() { 0 } else { guide_ids(items).len() };
    let file = root.join("打印包").join(&name);
    let mut pages = existing_pack_pages(root, &name).await;
    let fresh = pages.is_none();
    if let Some(pages) = pages {
        crate::debug!(target: "Plugin/GLES", "复用现成打印包：{name}（{pages} 页）");
    } else {
        // 看板件配送单在打印包里永远只排 1 份；排序单按配置的打印份数重复。
        let inputs: Vec<(Vec<u8>, u32)> = items
            .iter()
            .zip(blobs)
            .map(|(item, bytes)| (bytes, item_copies(item, copies)))
            .chain(guides.into_iter().map(|bytes| (bytes, 1)))
            .collect();
        let merged = tokio::task::spawn_blocking(move || merge::merge_with_copies(inputs))
            .await
            .map_err(|error| anyhow!("打印包合并被中断：{error}"))??;
        pages = Some(merged.pages as u32);
        write_pack_file(file.clone(), merged.bytes).await?;
    }
    let pages = pages.unwrap_or(0);
    let metadata = tokio::fs::metadata(&file)
        .await
        .map_err(|error| anyhow!("打印包落盘后读不到：{error}"))?;
    let entry = paper_index::PackEntry {
        path: format!("打印包/{name}"),
        created,
        pages,
        copies,
        guide_count,
        items: items
            .iter()
            .map(|item| paper_index::PackItemEntry {
                id: item.id.clone(),
                name: item.name.clone(),
                path: item.path.clone(),
                kind: item.kind.clone(),
                supplier: item.supplier.clone(),
                suppliers: item.suppliers.clone(),
                part: item.part.clone(),
                seq: item.seq,
                board: item.board.clone(),
                outbound: item.outbound.clone(),
                direction: item.direction.clone(),
                summary: item.summary.clone(),
                created: item.created,
                event: item.event.clone(),
                digest: item.digest.clone(),
                mtime: item.mtime,
                size: item.size,
            })
            .collect(),
        at: now(),
    };
    paper_index::remember_pack(root, &name, entry).await?;
    retire_superseded(root, print_state, &name).await;
    Ok(BuiltPack {
        name,
        guide_count,
        pages,
        created,
        items: items.to_vec(),
        size: metadata.len(),
        fresh,
        skipped: 0,
    })
}

enum PackOutcome {
    /// 不足两份，不合并。单份不记进已合包账本：原版纸单照常单独发，后面的
    /// 新单仍可与它合进同一包（直到它被打印或真正合进包）。
    Cleared,
    Built(BuiltPack),
}

/// 自动与手动共用的核心：按场景挑选待出库纸单，必要时合并并更新索引。
async fn sync_pending_pack(
    c: &Config,
    route: &Subscription,
    mode: SelectMode,
    apply_shift: bool,
    t: i64,
) -> Result<PackOutcome> {
    let items = plan_pending_items(c, route, mode, apply_shift, t).await?;
    let root = paper_root();
    if items.len() < 2 {
        crate::debug!(
            target: "Plugin/GLES",
            "{} 自动合包等待更多新单：可合 {} 份（至少两份才合并）",
            route.label(),
            items.len()
        );
        return Ok(PackOutcome::Cleared);
    }
    let (blobs, loaded, failed) = load_pack_sources_split(c, &root, &items, true).await?;
    if loaded.len() < 2
        && let Some((name, error)) = failed.first()
    {
        return Err(anyhow!("可合纸单不足两份，{name} 暂不可用（{error}）"));
    }
    let print_state = read_print_state().await;
    let mut pack = build_pack(
        c,
        &root,
        &loaded,
        blobs,
        t,
        print_state.as_ref(),
    )
    .await?;
    pack.skipped = failed.len();
    if pack.skipped > 0 {
        crate::info!(
            target: "Plugin/GLES",
            "{} 打印包先生成 {} 份，另有 {} 张配送单暂不可用，稍后自动补齐",
            route.label(),
            pack.items.len(),
            pack.skipped
        );
    }
    Ok(PackOutcome::Built(pack))
}

/// 把已经成功交付（发到微信或落到 App）的纸单版本记进本订阅的已合包账本。
fn mark_items_packed(state: &mut Delivery, items: &[PackItem], at: i64) -> bool {
    let before = state.packed_items.len();
    state
        .packed_items
        .retain(|_, mark| mark.at >= at - PDF_KEEP);
    let mut changed = state.packed_items.len() != before;
    for item in items {
        let id = item.id.trim();
        if id.is_empty() {
            continue;
        }
        let mark = PackedMark {
            at,
            name: item.name.clone(),
            digest: item.digest.clone(),
            mtime: item.mtime,
            size: item.size,
        };
        if state.packed_items.get(id) != Some(&mark) {
            state.packed_items.insert(id.to_string(), mark);
            changed = true;
        }
    }
    changed
}

/// 从磁盘上真实存在的打印包清单重建「已合包」账本。
///
/// 账本只记录真正合进包的纸单：单份原版纸单不进账本，后续新单仍可与它合成
/// 同一包；已经不在任何包清单里的旧条目（历史单份误记、被清理的旧包）在
/// 加载时自动清掉。正在等待补发的包不算已合包，重启后照旧重试。
fn packed_marks_from_packs(
    state: &Delivery,
    route: &Subscription,
    packs: &BTreeMap<String, paper_index::PackEntry>,
) -> BTreeMap<String, PackedMark> {
    let unsent = state
        .pending_pack
        .needs_send()
        .then(|| state.pending_pack.name.clone());
    let mut marks: BTreeMap<String, PackedMark> = BTreeMap::new();
    for (name, pack) in packs {
        if unsent.as_deref() == Some(name.as_str()) {
            continue;
        }
        for item in &pack.items {
            if item.id.trim().is_empty() || !pack_entry_matches_route(route, item) {
                continue;
            }
            let mark = PackedMark {
                at: pack.at,
                name: item.name.clone(),
                digest: item.digest.clone(),
                mtime: item.mtime,
                size: item.size,
            };
            match marks.get(&item.id) {
                Some(old) if old.at >= mark.at => {}
                _ => {
                    marks.insert(item.id.clone(), mark);
                }
            }
        }
    }
    // 1.150 的旧账本只记了配送单 id，没有版本信息；保留到七天自然过期。
    for (id, mark) in &state.packed_items {
        if mark.name.is_empty() && mark.mtime == 0 && mark.size == 0 {
            marks.entry(id.clone()).or_insert_with(|| mark.clone());
        }
    }
    marks
}

/// 包内某张配送单暂不可用或发送失败后，过一会儿再按未合包清单补一包。
fn schedule_pack_retry(pack: &mut PendingPack, t: i64, delay: i64) -> bool {
    let due = t.saturating_add(delay.max(0));
    // 已经有一个更早的等待窗口就保留它，不把补单往后推。
    if pack.dirty && pack.due > 0 && pack.due <= due {
        let changed = pack.next != 0 || pack.tries != 0;
        pack.next = 0;
        pack.tries = 0;
        return changed;
    }
    let changed = !pack.dirty || pack.due != due || pack.next != 0 || pack.tries != 0;
    pack.dirty = true;
    pack.due = due;
    pack.next = 0;
    pack.tries = 0;
    pack.wave = pack.wave.wrapping_add(1);
    changed
}

async fn send_pack_to_route(route: &Subscription, pack: &BuiltPack) -> Result<()> {
    let file = pack_dir().join(&pack.name);
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|error| anyhow!("打印包读不回来：{error}"))?;
    let sender = wechat::Route::resolve(&route.target)?;
    sender.send_file(bytes, &pack.name).await
}

/// 自动维护的「待出库增量包」：有防抖到期、发送待补或重试到期时同步一次。
/// 只合尚未合包的纸单；上一批已打印未出库的单不会因为还在待出库就被再次拉回。
async fn drain_pending_pack(c: &Config, route: &Subscription) -> Result<usize> {
    if !route_pack_enabled(c, route) {
        return Ok(0);
    }
    let key = route.key();
    let pending = peek(&key, |s| s.pending_pack.clone()).await?;
    if !pending.due_now(now()) {
        return Ok(0);
    }
    let _guard = PACKING.lock().await;
    let t = now();
    let pending = peek(&key, |s| s.pending_pack.clone()).await?;
    if !pending.due_now(t) {
        return Ok(0);
    }
    match sync_pending_pack(c, route, SelectMode::Unpacked, true, t).await {
        Ok(PackOutcome::Cleared) => {
            update_if(&key, |s| {
                let changed = s.pending_pack.settle_wave(pending.wave);
                ((), changed)
            })
            .await?;
            Ok(1)
        }
        Ok(PackOutcome::Built(pack)) => {
            let name = pack.name.clone();
            // 合并期间又来了一波新单：这一包先不发，等新窗口到点把它们一起合进去，
            // 免得同一分钟内先发一份旧包、再补一份新包。把这份没发出去的中间包
            // 连同清单一起收掉，后续重建时不会有孤儿包留在 App 列表里。
            if peek(&key, |s| s.pending_pack.wave).await? != pending.wave {
                let path = pack_dir().join(&name);
                if let Err(error) = tokio::fs::remove_file(&path).await {
                    crate::warn!(
                        target: "Plugin/GLES",
                        "收掉未发送的中间打印包 {name} 失败：{error}"
                    );
                }
                if let Err(error) = paper_index::forget_pack(&paper_root(), &name).await {
                    crate::warn!(
                        target: "Plugin/GLES",
                        "收掉未发送的中间打印包索引 {name} 失败：{error}"
                    );
                }
                return Ok(1);
            }
            let push = c.print_pack_push;
            if !push {
                update_if(&key, |s| {
                    let wave_matches = s.pending_pack.wave == pending.wave;
                    let mut changed = {
                        let p = &mut s.pending_pack;
                        let changed = p.name != name
                            || p.sent != name
                            || p.due != 0
                            || p.next != 0
                            || p.tries != 0;
                        p.name = name.clone();
                        p.sent = name.clone();
                        p.next = 0;
                        p.tries = 0;
                        if wave_matches {
                            p.dirty = false;
                            p.due = 0;
                        }
                        changed
                    };
                    changed |= mark_items_packed(s, &pack.items, t);
                    if pack.skipped > 0 {
                        changed |= schedule_pack_retry(&mut s.pending_pack, t, 60);
                    }
                    ((), changed)
                })
                .await?;
            } else {
                update_if(&key, |s| {
                    let p = &mut s.pending_pack;
                    let wave_matches = p.wave == pending.wave;
                    let changed = p.name != name
                        || p.due != 0
                        || p.next != 0
                        || p.tries != 0;
                    p.name = name.clone();
                    p.next = 0;
                    p.tries = 0;
                    if wave_matches {
                        p.dirty = false;
                        p.due = 0;
                    }
                    ((), changed)
                })
                .await?;
                if pending.sent != name {
                    match send_pack_to_route(route, &pack).await {
                        Ok(()) => {
                            update_if(&key, |s| {
                                let mut changed = mark_items_packed(s, &pack.items, t);
                                let p = &mut s.pending_pack;
                                changed |= p.name != name || p.sent != name;
                                p.name = name.clone();
                                p.sent = name.clone();
                                p.next = 0;
                                p.tries = 0;
                                if pack.skipped > 0 {
                                    changed |= schedule_pack_retry(p, t, 60);
                                }
                                ((), changed)
                            })
                            .await?;
                        }
                        Err(error) => {
                            let tries = pending.tries.saturating_add(1);
                            let delay = PDF_BACKOFF
                                [(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
                            crate::warn!(
                                target: "Plugin/GLES",
                                "{} 打印包未发出（{error}），{delay} 秒后再试",
                                route.label()
                            );
                            update_if(&key, |s| {
                                let p = &mut s.pending_pack;
                                // 发送期间又来了一波新单：保留新窗口自己的退避与倒计时。
                                if p.wave != pending.wave {
                                    return ((), false);
                                }
                                let changed = p.name != name || p.next != 0 || p.tries != tries;
                                p.name = name.clone();
                                p.tries = tries;
                                p.next = t + delay;
                                // 没有新一波在等时，下一轮按未发送包重试；有新一波时
                                // 保留它的窗口，到点一起重新按未合包清单合成。
                                if !p.dirty {
                                    p.due = 0;
                                }
                                ((), changed)
                            })
                            .await?;
                            return Ok(1);
                        }
                    }
                } else {
                    update_if(&key, |s| {
                        let mut changed = mark_items_packed(s, &pack.items, t);
                        let p = &mut s.pending_pack;
                        changed |= p.sent != name || p.next != 0 || p.tries != 0;
                        p.sent = name.clone();
                        p.next = 0;
                        p.tries = 0;
                        if pack.skipped > 0 {
                            changed |= schedule_pack_retry(p, t, 60);
                        }
                        ((), changed)
                    })
                    .await?;
                }
            }
            crate::info!(
                target: "Plugin/GLES",
                "{} 打印包已就绪：{}（{} 份 · {} · {} 页 · {} KB · {}）",
                route.label(),
                pack.name,
                pack.items.len(),
                copies_text(copies(c), &pack.items),
                pack.pages,
                pack.size / 1024,
                if pack.fresh { "新合并" } else { "复用" }
            );
            let _ = pack.created;
            Ok(1)
        }
        Err(error) => {
            let tries = pending.tries.saturating_add(1);
            let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
            crate::warn!(
                target: "Plugin/GLES",
                "{} 打印包同步失败（第 {tries} 次）：{error}，{delay} 秒后再试",
                route.label()
            );
            update_if(&key, |s| {
                let p = &mut s.pending_pack;
                if p.wave != pending.wave {
                    return ((), false);
                }
                let changed = p.tries != tries || p.next != t + delay || !p.dirty || (p.due != 0 && p.due <= t);
                p.dirty = true;
                if p.due <= t {
                    p.due = 0;
                }
                p.tries = tries;
                p.next = t + delay;
                ((), changed)
            })
            .await?;
            Ok(1)
        }
    }
}

async fn write_pack_file(path: PathBuf, bytes: Vec<u8>) -> Result<()> {
    ensure!(bytes.starts_with(b"%PDF-"), "打印包不是 PDF");
    ensure!(
        bytes.len() >= 1024 && bytes.windows(5).any(|window| window == b"%%EOF"),
        "打印包不完整"
    );
    let parent = path
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_else(|| pack_dir().display().to_string());
    tokio::task::spawn_blocking(move || crate::storage::write_atomic_public(&path, &bytes))
        .await
        .map_err(|error| anyhow!("打印包写盘被中断：{error}"))?
        .map_err(|error| anyhow!("打印包写盘失败（{parent}）：{error}"))?;
    Ok(())
}

async fn note_pdf_failure(
    key: &str,
    id: &str,
    tries: u32,
    route: &Subscription,
    message: &str,
) -> Result<()> {
    let tries = tries.saturating_add(1);
    let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
    crate::warn!(
        target: "Plugin/GLES",
        "{} 纸单 PDF {message}，{delay} 秒后再试",
        route.label()
    );
    update(key, |s| {
        if let Some(p) = s.pdfs.get_mut(id) {
            p.tries = tries;
            p.next = now() + delay;
        }
    })
    .await?;
    Ok(())
}

/// 站点只做 WMS 的读侧：机器人拿同一份只读令牌按出库单 id 换渲染好的原版纸单。
/// 站点保留 62 个生产日，所以隔天、隔周来补都能取到。
///
/// 不再在内存里留一份缓存：下载目录里的文件就是唯一副本，多个订阅、重启、
/// 微信拒收后的重试都复用它。内存里多一份既占资源，也容易和磁盘上的版本走散。
async fn fetch_pdf(c: &Config, id: &str) -> Result<Vec<u8>> {
    ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "出库单编号无效"
    );
    fetch_document(c, &format!("api/pdf/{id}"), false).await
}

/// 站点返回的非 2xx 错误，携带 HTTP 状态码，供调用方区分「接口不支持 /
/// 数据不齐」与「鉴权 / 网络抖动」。
#[derive(Debug)]
struct SiteHttpError {
    status: u16,
    detail: String,
}

impl std::fmt::Display for SiteHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "站点 HTTP {}", self.status)?;
        if !self.detail.is_empty() {
            write!(f, "：{}", self.detail)?;
        }
        Ok(())
    }
}

impl std::error::Error for SiteHttpError {}

async fn fetch_document(c: &Config, path: &str, guide: bool) -> Result<Vec<u8>> {
    let url = base(&c.site_url)?.join(path)?;
    for attempt in 0..2 {
        let client = HTTP.as_ref().map_err(|_| anyhow!("HTTPS 客户端未就绪"))?;
        let request = if guide {
            client.get(url.clone()).header("X-Requested-With", "XMLHttpRequest")
        } else {
            client.post(url.clone()).header(reqwest::header::CONTENT_LENGTH, "0").body(Vec::new())
        };
        let response = request.bearer_auth(&c.access_token)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| anyhow!("站点连接失败：{e}"))?;
        let status = response.status();
        if status.is_success() {
            let bytes = response
                .bytes()
                .await
                .map_err(|e| anyhow!("PDF 读取失败：{e}"))?;
            ensure!(bytes.starts_with(b"%PDF-"), "站点返回的不是 PDF");
            ensure!(
                bytes.len() >= 128 && bytes.windows(5).any(|window| window == b"%%EOF"),
                "站点返回的 PDF 不完整"
            );
            return Ok(bytes.to_vec());
        }
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(1)
            .clamp(1, 5);
        let body = response.text().await.unwrap_or_default();
        let detail = body.trim().chars().take(120).collect::<String>();
        if attempt == 0 && matches!(status.as_u16(), 429 | 502 | 503 | 504) {
            // 渲染槽短暂忙或网关抖动：等一小会儿重试一次，不让整包直接退回长退避。
            tokio::time::sleep(Duration::from_secs(retry_after)).await;
            continue;
        }
        return Err(anyhow::Error::new(SiteHttpError {
            status: status.as_u16(),
            detail,
        }));
    }
    Err(anyhow!("站点 PDF 暂时不可用"))
}

/// 只删「文件时间超过保留天数 + App 已核对出纸 + 不在打印预览中」的 PDF。
/// 状态文件缺失、格式不认识或 mtime/size 对不上一律保留：宁可多占空间，不误删。
async fn cleanup_paper_files(c: &Config) -> Result<usize> {
    if c.pdf_keep_days <= 0 {
        return Ok(0);
    }
    let Some(state) = read_print_state().await else {
        return Ok(0);
    };
    let root = paper_root();
    let Ok(mut months) = tokio::fs::read_dir(&root).await else {
        return Ok(0);
    };
    let now = now_ms();
    let oldest = now.saturating_sub(c.pdf_keep_days.saturating_mul(86_400_000));
    let grace = now.saturating_sub(3_600_000);
    let mut deleted = 0usize;
    let mut dirs = Vec::new();
    while let Some(entry) = months.next_entry().await? {
        let path = entry.path();
        let Ok(metadata) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if metadata.is_dir() {
            // 打印包已经由 cleanup_pack_files 单独处理，不再当月份目录扫。
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy() == "打印包")
            {
                continue;
            }
            dirs.push(path);
        } else if metadata.is_file() && path.extension().is_some_and(|ext| ext == "pdf") {
            deleted += maybe_delete_paper(&path, &state, oldest, grace).await;
        }
    }
    // 打印包与月份目录分开清理：只有包里每一份都已核对出纸、且文件超过保留
    // 天数才删。App 正在预览的包由状态文件里的 pinned_until 挡住。
    deleted += cleanup_pack_files(&root, &state, oldest, grace).await;
    for dir in dirs {
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(metadata) = tokio::fs::symlink_metadata(&path).await else {
                continue;
            };
            if metadata.is_file() && name.contains(".tmp-") {
                if let Ok(modified) = metadata.modified()
                    && modified
                        .duration_since(std::time::UNIX_EPOCH)
                        .is_ok_and(|time| (time.as_millis() as i64) < now - 86_400_000)
                {
                    let _ = tokio::fs::remove_file(&path).await;
                }
                continue;
            }
            if metadata.is_file() && path.extension().is_some_and(|ext| ext == "pdf") {
                deleted += maybe_delete_paper(&path, &state, oldest, grace).await;
            }
        }
        // 空月份目录顺手收掉；根目录本身不在这里。
        if dir_is_empty(&dir).await {
            let _ = tokio::fs::remove_dir(&dir).await;
        }
    }
    if deleted > 0 {
        crate::info!(target: "Plugin/GLES", "清理已打印纸单 {deleted} 份（保留 {} 天）", c.pdf_keep_days);
    }
    // 删过的文件不该继续留在 App 的认单索引里；索引失败只记日志。
    if let Err(error) = paper_index::prune(&root).await {
        crate::warn!(target: "Plugin/GLES", "纸单索引清理失败：{error}");
    }
    Ok(deleted)
}

/// 清理打印包。包内每一份纸单都已在共享状态里核对出纸、且包文件超过保留
/// 天数才删；任一成员未打印、状态对不上或被 App 预览 pin 住都保留。
async fn cleanup_pack_files(root: &Path, state: &PrintState, oldest: i64, grace: i64) -> usize {
    let dir = pack_dir();
    let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
        return 0;
    };
    let manifests = match paper_index::packs(root).await {
        Ok(manifests) => manifests,
        Err(error) => {
            crate::warn!(target: "Plugin/GLES", "打印包清单读不出来，本轮不清理打印包：{error}");
            return 0;
        }
    };
    let mut deleted = 0usize;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(metadata) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if name.contains(".tmp-") {
            if let Ok(modified) = metadata.modified()
                && modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|time| (time.as_millis() as i64) < now_ms() - 86_400_000)
            {
                let _ = tokio::fs::remove_file(&path).await;
            }
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "pdf") {
            continue;
        }
        if state
            .packs
            .get(&name)
            .is_some_and(|mark| mark.pinned_until > now_ms())
        {
            continue;
        }
        let Some(pack) = manifests.get(&name) else {
            // 没有清单的包无法核对包里是哪几份；按同一套保留天数收掉，
            // 不因为「没有清单」就提前删掉可能还要打印的文件。
            if let Ok(modified) = metadata.modified()
                && modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|time| (time.as_millis() as i64) < oldest)
            {
                let _ = tokio::fs::remove_file(&path).await;
                deleted += 1;
            }
            continue;
        };
        if pack.items.len() < 2 {
            continue;
        }
        let mut all_printed = true;
        let mut printed_at = 0i64;
        let mut checked = 0usize;
        for item in &pack.items {
            // 包生成时就没等到的成员（mtime=0）不参与清理判断；它们本来就不在包里。
            if item.mtime <= 0 || item.size == 0 {
                continue;
            }
            checked += 1;
            let Some(mark) = state.files.get(&item.name) else {
                all_printed = false;
                break;
            };
            if mark.mtime != item.mtime
                || mark.size != item.size
                || mark.printed_at <= 0
                || mark.manual_unprinted
            {
                all_printed = false;
                break;
            }
            printed_at = printed_at.max(mark.printed_at);
        }
        if checked == 0 || !all_printed || printed_at > grace {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        let Ok(mtime) = modified.duration_since(std::time::UNIX_EPOCH) else {
            continue;
        };
        if (mtime.as_millis() as i64) > oldest {
            continue;
        }
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {
                deleted += 1;
                if let Err(error) = paper_index::forget_pack(root, &name).await {
                    crate::warn!(target: "Plugin/GLES", "删除打印包索引 {name} 失败：{error}");
                }
            }
            Err(error) => {
                crate::warn!(target: "Plugin/GLES", "删除打印包 {name} 失败：{error}");
            }
        }
    }
    deleted
}

async fn dir_is_empty(dir: &Path) -> bool {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return false;
    };
    matches!(entries.next_entry().await, Ok(None))
}

async fn maybe_delete_paper(path: &Path, state: &PrintState, oldest: i64, grace: i64) -> usize {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return 0;
    };
    let Ok(modified) = metadata.modified() else {
        return 0;
    };
    let Ok(mtime_ms) = modified.duration_since(std::time::UNIX_EPOCH) else {
        return 0;
    };
    let mtime_ms = mtime_ms.as_millis() as i64;
    if mtime_ms > oldest {
        return 0;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let Some(mark) = state.files.get(name) else {
        return 0;
    };
    if mark.mtime != mtime_ms
        || mark.size != metadata.len()
        || mark.printed_at <= 0
        || mark.manual_unprinted
        || mark.printed_at > grace
        || mark.pinned_until > now_ms()
    {
        return 0;
    }
    match tokio::fs::remove_file(path).await {
        Ok(()) => 1,
        Err(error) => {
            crate::warn!(target: "Plugin/GLES", "删除已打印纸单 {name} 失败：{error}");
            0
        }
    }
}

/// 每 6 小时最多扫一次目录；放在轮询里，进程没起来时不做任何后台工作。
static LAST_CLEAN: AtomicI64 = AtomicI64::new(0);
/// 上次尝试写进索引的保留天数与时刻：轮询每 10 秒都会走到这里，不能每次都读一遍索引。
static LAST_KEEP_DAYS: AtomicI64 = AtomicI64::new(i64::MIN);
static LAST_KEEP_ATTEMPT: AtomicI64 = AtomicI64::new(0);
const CLEAN_EVERY: i64 = 6 * 3600;

async fn maybe_cleanup(c: &Config) {
    let t = now();
    let days = c.pdf_keep_days;
    // 即使关闭了自动清理，也把当前保留天数写进索引，手机 App 才能提示真实策略。
    // 配置变更立即写；平时最多 6 小时核一次，顺带给外部删除/损坏一次自愈机会。
    let changed = LAST_KEEP_DAYS.load(Ordering::Relaxed) != days;
    if changed || t - LAST_KEEP_ATTEMPT.load(Ordering::Relaxed) >= CLEAN_EVERY {
        LAST_KEEP_ATTEMPT.store(t, Ordering::Relaxed);
        if let Err(error) = paper_index::remember_keep_days(&paper_root(), days).await {
            crate::warn!(target: "Plugin/GLES", "写纸单保留天数失败：{error}");
        }
        LAST_KEEP_DAYS.store(days, Ordering::Relaxed);
    }
    if days <= 0 {
        return;
    }
    let last = LAST_CLEAN.load(Ordering::Relaxed);
    if t - last < CLEAN_EVERY
        || LAST_CLEAN
            .compare_exchange(last, t, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    if let Err(error) = cleanup_paper_files(c).await {
        crate::warn!(target: "Plugin/GLES", "清理纸单目录失败：{error}");
    }
}

/// 明细还没到齐时的通知：一句、不带单号。群里不发这条，
/// 它只是让主人在手机上知道「有单了，地址还在路上」。
fn awaiting_summary(labels: &[String]) -> String {
    match labels {
        [] => String::new(),
        [one] => format!("{one} · 明细待齐，地址到齐后整单推送"),
        [first, ..] => format!(
            "{first} 等 {} 张 · 明细待齐，地址到齐后整单推送",
            labels.len()
        ),
    }
}

/// 这一版要不要推。
///
/// - 没见过的键：推（新看板、新配送单）。
/// - 见过的键、指纹不同：推（同一张看板补了料车地址、加了物料）。
/// - 指纹相同：不推——别的看板又出单了，不该把这一张再念一遍。
/// - 老站点不给指纹：按「推过了」处理，绝不因为升了个版本就把 24 小时内的单重发一遍。
/// - 正文格式版本不同：不推，调用方会静默接管新指纹（只改排版，不改事实）。
fn should_push(prev: Option<&Seen>, digest: &str, rev: i64) -> bool {
    match prev {
        Some(seen) if seen.rev != rev => false,
        Some(seen) if seen.digest.is_empty() => false,
        Some(seen) => seen.digest != digest,
        None => true,
    }
}

/// 通知栏只放一句：几条单、哪一种类型。类型再多也只报第一种，
/// 免得在窄屏上被省略号吃掉；同一条通知按 id 覆盖，不会越堆越多。
fn new_order_summary(blocks: &[String]) -> String {
    let mut seen = HashSet::new();
    let mut types = Vec::new();
    let mut orders = 0;
    for block in blocks {
        if !seen.insert(block.as_str()) {
            continue;
        }
        orders += 1;
        if let Some(kind) = order_type(block)
            && !types.contains(&kind)
        {
            types.push(kind);
        }
    }
    match types.split_first() {
        Some((first, [])) => format!("{first} · {orders} 单"),
        Some((first, rest)) => format!("{first} 等 {} 类 · {orders} 单", rest.len() + 1),
        None => format!("{orders} 单已推送到微信"),
    }
}

/// 序段首行是「第 N 序｜供应商 · 部位」，取前两截当单子的类型。
/// 看板件配送单独成段，首行是「看板件配送单｜物产 · 需发货」。
fn order_type(block: &str) -> Option<String> {
    let head = block.lines().next()?.trim();
    if let Some(rest) = head.strip_prefix("看板件配送单｜") {
        let supplier = rest.split('·').next()?.trim();
        return Some(if supplier.is_empty() {
            "看板件配送单".into()
        } else {
            format!("{supplier} · 配送单")
        });
    }
    let body = head.strip_prefix('第')?;
    let body = body.split_once('｜').map_or(body, |(_, rest)| rest);
    let mut kind = body.split('·').map(str::trim).filter(|s| !s.is_empty());
    let supplier = kind.next()?;
    Some(match kind.next() {
        Some(part) => format!("{supplier} · {part}"),
        None => supplier.to_string(),
    })
}
/// 按 UTF-8 字节预算分片。微信实现端限制的是字节，不是字符；中文按字符算
/// 会在 2800 字时超过 4000 字节，整批被拒。
fn sequence_chunks(parts: &[String], limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let blocks: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|p| !p.trim().is_empty() && seen.insert(*p))
        .collect();
    let mut chunks = Vec::new();
    let mut current = String::new();
    for block in &blocks {
        let size = current.len();
        if !current.is_empty() && size + 2 + block.len() > limit {
            chunks.push(current);
            current = String::new();
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(block);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    if chunks.len() > 1 {
        let n = chunks.len();
        let sorting = blocks.iter().filter(|b| b.starts_with('第')).count();
        let deliveries = blocks
            .iter()
            .filter(|b| b.starts_with("看板件配送单"))
            .count();
        let tail = if deliveries == 0 {
            format!("共 {sorting} 序")
        } else if sorting == 0 {
            format!("共 {deliveries} 张配送单")
        } else {
            format!(
                "共 {} 段（{} 序 · {} 张配送单）",
                blocks.len(),
                sorting,
                deliveries
            )
        };
        chunks[0] = format!("第 1/{n} 条\n{}", chunks[0]);
        if let Some(last) = chunks.last_mut() {
            last.push('\n');
            last.push_str(&tail);
        }
    }
    chunks
}
static STARTED: AtomicBool = AtomicBool::new(false);
static ISSUE: Mutex<String> = Mutex::const_new(String::new());
pub fn on_init(ctx: Context) -> BoxFuture<'static, Result<(), PluginError>> {
    Box::pin(async move {
        if !STARTED.swap(true, Ordering::SeqCst) {
            ctx.scheduler
                .clone()
                .add_interval(Duration::from_secs(10), move || {
                    let ctx = ctx.clone();
                    async move {
                        let Ok(mut last) = ISSUE.try_lock() else {
                            return;
                        };
                        let c = get_config_or_default::<Config>(&ctx);
                        if !c.enabled
                            || (c.subscriptions.is_empty() && c.target.is_empty())
                            || c.access_token.is_empty()
                            || !(c.reminders_enabled
                                || c.shift_report_enabled
                                || c.period_report_enabled)
                        {
                            return;
                        }
                        match tick(&ctx, &c).await {
                            Ok(()) => last.clear(),
                            Err(e) => {
                                let text = e.to_string();
                                if text != *last {
                                    crate::warn!(target:"Plugin/GLES","{text}");
                                    *last = text;
                                }
                            }
                        }
                    }
                });
        }
        Ok(())
    })
}
pub fn handle(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        // 认领 是配置推送目标用的，不落在订阅筛选的范围内：
        // 新群还没进订阅表时，恰恰最需要它。
        let claim = claim_command(&ctx);
        let summary = match_command(&ctx, "排序统计");
        let status = match_command(&ctx, "排序状态");
        let print_arg = print_command(&ctx);
        let mut is_status = status.is_some();
        let is_print = print_arg.is_some();
        let mut summary_arg = summary.as_ref().map(|cmd| extract_text_arg(&cmd.args));
        // 中文输入法常把 `!排序统计` 打成 `！排序统计`；配置里的前缀只认半角时，
        // 指令会一声不响地掉进流水线。这里补一条同形的全角前缀，只认整词。
        if summary_arg.is_none() && !is_status && !is_print {
            if let Some(arg) = loose_command(&ctx, "排序统计") {
                summary_arg = Some(arg);
            } else if loose_command(&ctx, "排序状态").is_some() {
                is_status = true;
            }
        }
        if summary_arg.is_none() && !is_status && !is_print && claim.is_none() {
            return Ok(Some(ctx));
        }
        let Some(msg) = ctx.as_message() else {
            return Ok(Some(ctx));
        };
        let c = get_config_or_default::<Config>(&ctx);
        if !c.enabled || ctx.bot.platform != "wechat" {
            return Ok(Some(ctx));
        }
        let session = msg.group_id().unwrap_or(msg.user_id());

        if let Some(code) = claim {
            let name = msg
                .group_name()
                .or_else(|| msg.sender_nickname())
                .unwrap_or("");
            let who = msg.sender_nickname().unwrap_or("");
            let text = if code.trim().is_empty() {
                let prefix = ctx
                    .config
                    .read()
                    .unwrap()
                    .command_prefix
                    .first()
                    .cloned()
                    .unwrap_or_default();
                format!(
                    "用法：先在本机控制台「推给谁 · 找接收人 · 微信认领」生成一枚六位码，\n再在要推送的群里发：{prefix}排序绑定 ABC123"
                )
            } else {
                match directory::redeem(&code, session, name, who).await {
                    Ok(claim) => directory::claim_text(&claim),
                    Err(error) => error,
                }
            };
            send_text_pages(&ctx, writer, msg.group_id(), Some(msg.user_id()), &text).await?;
            return Ok(None);
        }
        let route = c.route_for(session);
        if route.is_none() && !c.commands_anywhere() {
            crate::debug!(
                target: "Plugin/GLES",
                "指令来自未订阅会话 {session}，command_scope 只允许推送会话"
            );
            return Ok(Some(ctx));
        }
        let route = route.unwrap_or_else(|| Subscription {
            target: session.to_string(),
            ..Default::default()
        });

        if is_print {
            let arg = print_arg.unwrap_or_default();
            if let Err(error) = run_print_command(
                &ctx,
                &c,
                &route,
                &arg,
                writer,
                msg.group_id(),
                Some(msg.user_id()),
            )
            .await
            {
                crate::warn!(target: "Plugin/GLES", "排序打印指令失败：{error}");
            }
            return Ok(None);
        }

        if is_status {
            let text = match read::<Status>(&c, "api/status", &[]).await {
                Ok(status) => status_text(&status),
                Err(error) => {
                    format!("排序站点状态读取失败（{error}）。请核对站点地址与只读令牌。")
                }
            };
            send_text_pages(&ctx, writer, msg.group_id(), Some(msg.user_id()), &text).await?;
            return Ok(None);
        }

        let arg = summary_arg.unwrap_or_default();
        // 参数：班次 + 可选的「全文」。默认出卡片图——统计是一片可选的数据，
        // 排成图才扫得快；要看完整文字（例如复制零件号）就加「全文」。
        let mut view = "本班";
        let mut as_text = false;
        let mut unknown = false;
        for token in arg.split_whitespace() {
            match token {
                "本班" | "白班" | "夜班" | "周期" | "上周期" => view = token,
                "全文" | "文字" | "text" => as_text = true,
                _ => unknown = true,
            }
        }
        if unknown {
            let mut tip = "用法：排序统计 [本班 / 白班 / 夜班 / 周期 / 上周期] [全文]".to_string();
            if !route.summary_scope().is_empty() {
                tip.push_str(&format!("\n本会话筛选：{}", route.summary_scope()));
            }
            send_text_pages(&ctx, writer, msg.group_id(), Some(msg.user_id()), &tip).await?;
            return Ok(None);
        }
        let query = route.summary_query();
        let mut params: Vec<(&str, &str)> = vec![("view", view)];
        params.extend(query.iter().map(|(key, value)| (*key, value.as_str())));
        let summary = match read::<Summary>(&c, "api/summary", &params).await {
            Ok(summary) => summary,
            Err(error) => {
                let text = format!(
                    "排序站点暂不可用（{error}）。请核对站点地址、只读令牌与采集状态；发「排序状态」可看站点自检。"
                );
                send_text_pages(&ctx, writer, msg.group_id(), Some(msg.user_id()), &text).await?;
                return Ok(None);
            }
        };
        if !as_text
            && c.summary_image
            && let Some(card) = summary.card.as_ref()
        {
            let page = card::html(card, card::resolve_theme(&c.summary_theme));
            // 指令是有人正在等回复：出图超过 20 秒就直接发文字版，
            // 不让一次 Chromium 卡顿把「有没有响应」拖到几十秒。
            match tokio::time::timeout(
                Duration::from_secs(20),
                card::capture(&page, c.summary_scale),
            )
            .await
            {
                Ok(Ok(image)) => {
                    let suffix = if route.summary_scope().is_empty() {
                        String::new()
                    } else {
                        format!("-{}", route.summary_scope().replace([' ', '·'], "-"))
                    };
                    let name = format!(
                        "排序统计-{}-{}{suffix}.jpg",
                        if card.date.is_empty() {
                            "今日"
                        } else {
                            &card.date
                        },
                        if card.label.is_empty() {
                            view
                        } else {
                            &card.label
                        },
                    );
                    match wechat::Route::resolve(&route.target) {
                        Ok(sender) => match sender.send_image(image, &name).await {
                            wechat::Sent::Accepted | wechat::Sent::Uncertain => return Ok(None),
                            wechat::Sent::Retry => {
                                crate::warn!(target:"Plugin/GLES","排序统计卡片未被接受，改发文字");
                            }
                        },
                        // 微信没连上：文字也发不出去，但仍走同一条路，让提示语统一在这里给。
                        Err(error) => {
                            crate::warn!(target:"Plugin/GLES","排序统计卡片发不出去（{error}），改发文字");
                        }
                    }
                }
                Ok(Err(error)) => {
                    crate::warn!(target:"Plugin/GLES","排序统计出图失败，改发文字：{error}");
                }
                Err(_) => {
                    crate::warn!(target:"Plugin/GLES","排序统计出图超时，改发文字");
                }
            }
        }
        let text = if summary.text.trim().is_empty() {
            "排序统计这次没有返回内容。发「排序状态」看采集与入口是否正常。".to_string()
        } else {
            summary.text
        };
        send_text_pages(&ctx, writer, msg.group_id(), Some(msg.user_id()), &text).await?;
        Ok(None)
    })
}

/// 合并打印指令：`排序打印`（别名 `排序合并` / `排序打包`）。
fn print_command(ctx: &Context) -> Option<String> {
    for name in ["排序打印", "排序合并", "排序打包"] {
        if let Some(cmd) = match_command(ctx, name) {
            return Some(extract_text_arg(&cmd.args));
        }
        if let Some(arg) = loose_command(ctx, name) {
            return Some(arg);
        }
    }
    None
}

/// 手动「排序打印」的范围。自动增量包只走 `SelectMode::Unpacked`，其余场景由
/// 用户明确指定，避免把上一批已打印但尚未出库的单悄悄再合一遍。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrintScope {
    Unprinted,
    New,
    All,
    Printed,
    Last,
    Status,
}

impl PrintScope {
    fn label(self) -> &'static str {
        match self {
            Self::Unprinted => "未打印",
            Self::New => "新单",
            Self::All => "全部",
            Self::Printed => "补打",
            Self::Last => "上次",
            Self::Status => "状态",
        }
    }

    fn mode(self) -> SelectMode {
        match self {
            Self::Unprinted | Self::Last | Self::Status => SelectMode::Unprinted,
            Self::New => SelectMode::Unpacked,
            Self::All => SelectMode::All,
            Self::Printed => SelectMode::Printed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PrintQuery {
    scope: PrintScope,
    /// `Some("board")` / `Some("delivery")`；`None` 表示全部类型。
    kind: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
enum PrintArg {
    Query(PrintQuery),
    Help,
    Error(String),
}

fn parse_print_arg(arg: &str) -> PrintArg {
    let mut scope: Option<PrintScope> = None;
    let mut kind: Option<&'static str> = None;
    let mut unknown: Vec<String> = Vec::new();
    for raw in arg.split_whitespace() {
        let token = raw.trim_matches(|ch| matches!(ch, ',' | '，' | '。' | ';' | '；'));
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let next_scope = match lower.as_str() {
            "未打印" | "待打印" | "未打" | "unprinted" | "pending" => {
                Some(PrintScope::Unprinted)
            }
            "新" | "新单" | "未打包" | "未合并" | "增量" | "new" | "unpacked" => {
                Some(PrintScope::New)
            }
            "全部" | "所有" | "含已打印" | "包括已打印" | "all" => Some(PrintScope::All),
            "补打" | "重打" | "已打印" | "已打" | "printed" | "reprint" => {
                Some(PrintScope::Printed)
            }
            "上次" | "上一包" | "最近" | "最近一包" | "last" => Some(PrintScope::Last),
            "状态" | "概览" | "概况" | "清单" | "status" | "list" => Some(PrintScope::Status),
            _ => None,
        };
        if let Some(next) = next_scope {
            if let Some(prev) = scope
                && prev != next
            {
                return PrintArg::Error(format!(
                    "范围「{}」和「{}」只能选一个。",
                    prev.label(),
                    next.label()
                ));
            }
            scope = Some(next);
            continue;
        }
        if matches!(lower.as_str(), "帮助" | "用法" | "help" | "?" | "？") {
            return PrintArg::Help;
        }
        let next_kind = match lower.as_str() {
            "排序" | "排序单" | "板" | "board" | "boards" => Some("board"),
            "配送" | "配送单" | "发货" | "delivery" | "deliveries" => Some("delivery"),
            _ => None,
        };
        if let Some(next) = next_kind {
            if let Some(prev) = kind
                && prev != next
            {
                return PrintArg::Error("类型只能选「排序单」或「配送单」其中一种。".into());
            }
            kind = Some(next);
            continue;
        }
        unknown.push(token.to_string());
    }
    if !unknown.is_empty() {
        return PrintArg::Error(format!("不认识「{}」。", unknown.join("、")));
    }
    let scope = scope.unwrap_or(PrintScope::New);
    if kind.is_some() && matches!(scope, PrintScope::Last | PrintScope::Status) {
        return PrintArg::Error(format!("「{}」不需要再指定类型。", scope.label()));
    }
    PrintArg::Query(PrintQuery { scope, kind })
}

fn print_help_text(prefix: &str, route: &Subscription) -> String {
    let mut text = format!(
        "用法：{prefix}排序打印 [范围] [类型]\n\
范围：\n\
  新      尚未合入过打印包的待出库单（默认；自动打印包也只合这一范围）\n\
  未打印  待出库里 App 还没确认打印的（含已合包待补，不含已打印）\n\
  全部    所有待出库单，含已打印\n\
  补打    已打印但还没出库的单，用于丢单重打\n\
  上次    重发最近一份打印包，不重新合并\n\
  状态    只看待出库分布，不出包\n\
类型：排序单 / 配送单（可省略，默认全部）\n\
例子：{prefix}排序打印 未打印 排序单 · {prefix}排序打印 全部 · {prefix}排序打印 上次"
    );
    if !route.summary_scope().is_empty() {
        text.push_str(&format!("\n本会话筛选：{}", route.summary_scope()));
    }
    text
}

/// 最近一份与当前会话相关的打印包：优先本订阅刚生成的包，否则取清单里
/// 最新且包含本订阅纸单的包；文件必须真的还在磁盘上。
async fn latest_pack_for_route(
    route: &Subscription,
    preferred: &str,
) -> Option<(String, paper_index::PackEntry)> {
    let packs = paper_index::packs(&paper_root()).await.ok()?;
    if !preferred.is_empty()
        && let Some(pack) = packs.get(preferred)
        && pack_dir().join(preferred).is_file()
    {
        return Some((preferred.to_string(), pack.clone()));
    }
    let mut best: Option<(i64, i64, String)> = None;
    for (name, pack) in &packs {
        if !pack.items.iter().any(|item| pack_entry_matches_route(route, item)) {
            continue;
        }
        if !pack_dir().join(name).is_file() {
            continue;
        }
        let key = (pack.at, pack.created, name.clone());
        if best.as_ref().is_none_or(|old| key > *old) {
            best = Some(key);
        }
    }
    best.and_then(|(_, _, name)| packs.get(&name).cloned().map(|pack| (name, pack)))
}

async fn print_status_text(c: &Config, route: &Subscription, t: i64) -> Result<String> {
    let states = plan_pending_states(c, route, false, t).await?;
    let boards = states
        .iter()
        .filter(|state| !is_delivery_item(&state.item))
        .count();
    let deliveries = states.len().saturating_sub(boards);
    let unprinted = states.iter().filter(|state| !state.printed).count();
    let fresh = states
        .iter()
        .filter(|state| !state.printed && !state.packed)
        .count();
    let printed = states.iter().filter(|state| state.printed).count();
    let packed_unprinted = unprinted.saturating_sub(fresh);
    let preferred = peek(&route.key(), |s| s.pending_pack.name.clone())
        .await
        .unwrap_or_default();
    let latest = latest_pack_for_route(route, &preferred).await;
    let mut lines = vec![
        format!(
            "待出库 {} 份：排序单 {} · 配送单 {}",
            states.len(),
            boards,
            deliveries
        ),
        format!(
            "未打印 {}（未合包 {} · 已合包 {}）· 已打印待出库 {}",
            unprinted, fresh, packed_unprinted, printed
        ),
    ];
    match latest {
        Some((name, pack)) => lines.push(format!(
            "最近打印包：{name}（{} 份 · {} 页 · {} KB）",
            pack.items.len(),
            pack.pages,
            tokio::fs::metadata(pack_dir().join(&name))
                .await
                .map(|meta| meta.len() / 1024)
                .unwrap_or(0)
        )),
        None => lines.push("最近打印包：还没有".into()),
    }
    if !route.summary_scope().is_empty() {
        lines.push(format!("本会话筛选：{}", route.summary_scope()));
    }
    lines.push("范围：新（默认）· 未打印 · 全部 · 补打 · 上次 · 状态；可加 排序单 / 配送单".into());
    Ok(lines.join("\n"))
}

fn empty_scope_text(
    scope: PrintScope,
    kind: Option<&'static str>,
    packed_unprinted: usize,
    printed: usize,
) -> String {
    let what = match kind {
        Some("board") => "排序单",
        Some("delivery") => "配送单",
        _ => "纸单",
    };
    match scope {
        PrintScope::Unprinted => format!(
            "当前没有待出库且未打印的{what}。可发「排序打印 状态」看分布；已打印的可发「排序打印 全部」。"
        ),
        // 默认「新」最常被当成「把眼下待出库的都拿来」：没有未合包新单时
        // 直接说清楚有多少单已合过包 / 已打印，并给出下一步该发哪条指令。
        PrintScope::New if packed_unprinted > 0 => format!(
            "当前没有尚未合包的待出库{what}；另有 {packed_unprinted} 份待出库且未打印的{what}已在之前的打印包里。
可发「排序打印 未打印」重新合并，或「排序打印 上次」重发最近一包。"
        ),
        PrintScope::New if printed > 0 => format!(
            "当前没有尚未合包的待出库{what}；{printed} 份待出库{what}已打印。
要补打可发「排序打印 补打」或「排序打印 全部」。"
        ),
        PrintScope::New => format!(
            "没有尚未合入打印包的待出库{what}。已有打印包可用「排序打印 上次」重发。"
        ),
        PrintScope::All => format!("当前没有待出库{what}。"),
        PrintScope::Printed => format!(
            "当前没有「已打印但还没出库」的待出库{what}。"
        ),
        PrintScope::Last | PrintScope::Status => "当前没有可用的打印包。".into(),
    }
}

/// 指令入口：按范围把站点当前生产日的待出库纸单合成打印包并发送到当前会话。
/// 默认「未打印」；「新」只合尚未合包的增量单，「全部」含已打印，「补打」只取
/// 已打印但尚未出库的，「上次」重发最近一份包，「状态」不出包只看分布。
async fn run_print_command(
    ctx: &Context,
    c: &Config,
    route: &Subscription,
    arg: &str,
    writer: LockedWriter,
    group: Option<&str>,
    user: Option<&str>,
) -> Result<(), PluginError> {
    let prefix = ctx
        .config
        .read()
        .unwrap()
        .command_prefix
        .first()
        .cloned()
        .unwrap_or_default();
    let query = match parse_print_arg(arg) {
        PrintArg::Query(query) => query,
        PrintArg::Help => {
            let text = print_help_text(&prefix, route);
            send_text_pages(ctx, writer, group, user, &text).await?;
            return Ok(());
        }
        PrintArg::Error(message) => {
            let text = format!("{message}\n\n{}", print_help_text(&prefix, route));
            send_text_pages(ctx, writer, group, user, &text).await?;
            return Ok(());
        }
    };
    let t = now();
    let key = route.key();
    if query.scope == PrintScope::Status {
        match print_status_text(c, route, t).await {
            Ok(text) => send_text_pages(ctx, writer, group, user, &text).await?,
            Err(error) => {
                let text = format!(
                    "待出库清单读取失败（{error}）。请核对站点地址、只读令牌与采集状态；发「排序状态」可看自检。"
                );
                send_text_pages(ctx, writer, group, user, &text).await?;
            }
        }
        return Ok(());
    }
    if query.scope == PrintScope::Last {
        let preferred = peek(&key, |s| s.pending_pack.name.clone())
            .await
            .unwrap_or_default();
        let Some((name, pack)) = latest_pack_for_route(route, &preferred).await else {
            let text = "还没有可重发的打印包。可发「排序打印」按当前未打印待出库单新合并一份。";
            send_text_pages(ctx, writer, group, user, text).await?;
            return Ok(());
        };
        let file = pack_dir().join(&name);
        let bytes = match tokio::fs::read(&file).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let text = format!("最近打印包读取失败（{error}），请重新合并一份。");
                send_text_pages(ctx, writer, group, user, &text).await?;
                return Ok(());
            }
        };
        let result = match wechat::Route::resolve(&route.target) {
            Ok(sender) => sender.send_file(bytes, &name).await,
            Err(error) => Err(error),
        };
        let text = match result {
            Ok(()) => format!(
                "已重发最近的打印包：{name}（{} 份 · {} 页）。没有重新合并，内容与上次一致。",
                pack.items.len(),
                pack.pages
            ),
            Err(error) => format!("最近打印包未能发送（{error}）。
文件：{name}"),
        };
        send_text_pages(ctx, writer, group, user, &text).await?;
        return Ok(());
    }
    let _guard = PACKING.lock().await;
    let states = match plan_pending_states(c, route, false, t).await {
        Ok(states) => states,
        Err(error) => {
            let text = format!(
                "待出库清单读取失败（{error}）。请核对站点地址、只读令牌与采集状态；发「排序状态」可看自检。"
            );
            send_text_pages(ctx, writer, group, user, &text).await?;
            return Ok(());
        }
    };
    let kind_ok = |item: &PackItem| match query.kind {
        Some("delivery") => is_delivery_item(item),
        Some("board") => !is_delivery_item(item),
        _ => true,
    };
    let packed_unprinted = states
        .iter()
        .filter(|state| !state.printed && state.packed && kind_ok(&state.item))
        .count();
    let printed = states
        .iter()
        .filter(|state| state.printed && kind_ok(&state.item))
        .count();
    let mut items = filter_planned(states, query.scope.mode());
    if let Some(kind) = query.kind {
        items.retain(|item| {
            if kind == "delivery" {
                is_delivery_item(item)
            } else {
                !is_delivery_item(item)
            }
        });
    }
    if items.is_empty() {
        let text = empty_scope_text(query.scope, query.kind, packed_unprinted, printed);
        send_text_pages(ctx, writer, group, user, &text).await?;
        return Ok(());
    }
    let root = paper_root();
    if items.len() == 1 {
        if let Err(error) = load_pack_sources(c, &root, &mut items).await {
            let text = format!("纸单还没准备好（{error}），稍后再试。");
            send_text_pages(ctx, writer, group, user, &text).await?;
            return Ok(());
        }
        let item = &items[0];
        let file = root.join(&item.path);
        let bytes = match tokio::fs::read(&file).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let text = format!("纸单读取失败（{error}），稍后再试。");
                send_text_pages(ctx, writer, group, user, &text).await?;
                return Ok(());
            }
        };
        let result = match wechat::Route::resolve(&route.target) {
            Ok(sender) => sender.send_file(bytes, &item.name).await,
            Err(error) => Err(error),
        };
        let text = match result {
            Ok(()) => format!(
                "已按「{}」发送 1 份原纸单（单份不合并）：\n{}",
                query.scope.label(),
                item.name
            ),
            Err(error) => format!(
                "原纸单发送失败（{error}），文件仍在手机 App：\n{}",
                item.name
            ),
        };
        // 单份原纸单没有合进包，不记入已合包账本；后面再来新单时仍可以和它合成一包。
        send_text_pages(ctx, writer, group, user, &text).await?;
        return Ok(());
    }
    let blobs = match load_pack_sources(c, &root, &mut items).await {
        Ok(blobs) => blobs,
        Err(error) => {
            let text = format!("纸单还没准备好（{error}），稍后再试。");
            send_text_pages(ctx, writer, group, user, &text).await?;
            return Ok(());
        }
    };
    let print_state = read_print_state().await;
    let pack = match build_pack(
        c,
        &root,
        &items,
        blobs,
        t,
        print_state.as_ref(),
    )
    .await
    {
        Ok(pack) => pack,
        Err(error) => {
            let text = format!("合并打印包失败（{error}）。原版纸单不受影响，可稍后重试。");
            send_text_pages(ctx, writer, group, user, &text).await?;
            return Ok(());
        }
    };
    let file = root.join("打印包").join(&pack.name);
    let bytes = match tokio::fs::read(&file).await {
        Ok(bytes) => bytes,
        Err(error) => {
            let text = format!("打印包写入后读取失败（{error}），稍后再试。");
            send_text_pages(ctx, writer, group, user, &text).await?;
            return Ok(());
        }
    };
    let send_result = match wechat::Route::resolve(&route.target) {
        Ok(sender) => sender.send_file(bytes, &pack.name).await,
        Err(error) => Err(error),
    };
    let sent = send_result.is_ok();
    let mut summary = pack_command_text(&pack, copies(c), query.scope.label());
    if let Err(error) = &send_result {
        summary = format!(
            "打印包已生成在手机 App，但微信发送失败（{error}）。可发「排序打印 上次」重发。\n文件：{}",
            pack.name
        );
    }
    let _ = update_if(&key, |s| {
        let mut changed = mark_items_packed(s, &pack.items, t);
        let p = &mut s.pending_pack;
        if p.name != pack.name {
            p.name = pack.name.clone();
            changed = true;
        }
        if sent && p.sent != pack.name {
            p.sent = pack.name.clone();
            changed = true;
        }
        ((), changed)
    })
    .await;
    send_text_pages(ctx, writer, group, user, &summary).await?;
    Ok(())
}

fn pack_command_text(pack: &BuiltPack, copies: u32, scope_label: &str) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for item in &pack.items {
        let label = if item.part.trim().is_empty() {
            item.kind.as_str()
        } else {
            item.part.as_str()
        };
        *counts.entry(label).or_default() += 1;
    }
    let parts = counts
        .iter()
        .map(|(part, count)| format!("{part} {count} 份"))
        .collect::<Vec<_>>()
        .join("、");
    let guide_note = if pack.guide_count > 0 {
        format!("\n包尾附 {} 份黑白 A4 排序速查，每单一份。", pack.guide_count)
    } else {
        String::new()
    };
    format!(
        "已按「{}」合并 {} 份待出库纸单（{} 页 · {} · {} KB）。\n包含：{}{guide_note}\n已发到本会话，点开只按一次「开始打印」。",
        scope_label,
        pack.items.len(),
        pack.pages,
        copies_text(copies, &pack.items),
        pack.size / 1024,
        parts
    )
}

/// 认领指令：`排序绑定` / `排序认领`，参数是控制台生成的六位码。
fn claim_command(ctx: &Context) -> Option<String> {
    for name in ["排序绑定", "排序认领"] {
        if let Some(cmd) = match_command(ctx, name) {
            return Some(extract_text_arg(&cmd.args));
        }
        if let Some(arg) = loose_command(ctx, name) {
            return Some(arg);
        }
    }
    None
}

/// 只认整词的全角/半角前缀兜底。`spoken_bodies` 会越过引用回复自带的
/// 「@昵称 」显示名；指令名后面必须是结尾或空白，避免把「排序统计表」当指令。
fn loose_command(ctx: &Context, name: &str) -> Option<String> {
    loose_arg(ctx.as_message()?.text(), name)
}

fn loose_arg(text: &str, name: &str) -> Option<String> {
    for body in crate::command::spoken_bodies(text) {
        let body = body.trim();
        let Some(rest) = body.strip_prefix('！').or_else(|| body.strip_prefix('!')) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix(name) else {
            continue;
        };
        if rest.is_empty() || rest.starts_with(char::is_whitespace) {
            return Some(rest.trim().to_string());
        }
    }
    None
}

/// 站点自检：采集是否还在跑、数据确认到几时、这次数据从哪条线来、接力是否在线。
/// 只读 `/api/status`，不拖单据；站点不可达时也给出可读的失败原因。
#[derive(Default, Deserialize)]
#[serde(default)]
struct Status {
    alive: bool,
    through: Option<i64>,
    lag: Option<i64>,
    status: String,
    source: String,
    relay: Option<Relay>,
    origin: Option<Origin>,
    mirror: Option<Mirror>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Relay {
    active: bool,
    at: Option<i64>,
    age: Option<i64>,
    source: String,
    origin: String,
    device: String,
    through: Option<i64>,
    window: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Origin {
    profile: String,
    active: String,
    origins: Vec<OriginLine>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct OriginLine {
    name: String,
    down: bool,
    retry_in: i64,
    errors: i64,
    last_ok: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Mirror {
    pending: i64,
    sent: i64,
    failed: i64,
}

fn clock(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|value| {
            value
                .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).expect("东八区"))
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn age_text(seconds: i64) -> String {
    if seconds < 90 {
        format!("{seconds} 秒前")
    } else if seconds < 5400 {
        format!("{} 分钟前", seconds / 60)
    } else if seconds < 172800 {
        format!("{} 小时前", seconds / 3600)
    } else {
        format!("{} 天前", seconds / 86400)
    }
}

fn source_text(source: &str) -> String {
    match source {
        "" => "未知".into(),
        "gateway" | "relay" => "网关".into(),
        "intranet" => "仓库内网".into(),
        value if value.starts_with("push:") => {
            format!("现场接力（{}）", &value[5..])
        }
        value => value.to_string(),
    }
}

fn origin_text(origin: &Origin) -> String {
    if origin.origins.is_empty() {
        return "未配置采集入口".into();
    }
    origin
        .origins
        .iter()
        .map(|line| {
            if line.down {
                format!(
                    "{} 待机（重试 {} 秒，错误 {} 次）",
                    line.name, line.retry_in, line.errors
                )
            } else if line.last_ok > 0 {
                format!("{} 正常（上次 {}）", line.name, clock(line.last_ok))
            } else {
                format!("{} 正常", line.name)
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn status_text(s: &Status) -> String {
    let mut lines = vec![if s.alive {
        "排序台｜采集在线".to_string()
    } else {
        "排序台｜采集待机".to_string()
    }];
    if let Some(through) = s.through.filter(|t| *t > 0) {
        let lag = s.lag.unwrap_or(0).max(0);
        lines.push(format!(
            "数据确认 {}（滞后 {}）",
            clock(through),
            age_text(lag)
        ));
    } else {
        lines.push("数据确认：尚未成功采集".into());
    }
    lines.push(format!("来源 {}", source_text(&s.source)));
    if let Some(relay) = &s.relay {
        if relay.active {
            let who = if relay.device.is_empty() {
                relay.source.clone()
            } else {
                relay.device.clone()
            };
            lines.push(format!(
                "现场接力 在线 · {} · 心跳 {}",
                if who.is_empty() { "未知设备" } else { &who },
                age_text(relay.age.unwrap_or(0).max(0))
            ));
        } else if relay.at.unwrap_or(0) > 0 {
            lines.push(format!(
                "现场接力 离线 · 最后心跳 {}（窗口 {} 秒）",
                clock(relay.at.unwrap_or(0)),
                relay.window.max(0)
            ));
        } else {
            lines.push("现场接力 未启用".into());
        }
    }
    if let Some(origin) = &s.origin {
        lines.push(format!("入口 {}", origin_text(origin)));
    }
    if let Some(mirror) = &s.mirror {
        lines.push(format!(
            "发件箱 待发 {} · 已发 {} · 失败 {}",
            mirror.pending, mirror.sent, mirror.failed
        ));
    }
    if !s.status.is_empty() && s.status != "正常" {
        lines.push(format!("提示 {}", s.status));
    }
    lines.push("命令：排序统计 [本班/白班/夜班/周期/上周期] [全文]".into());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{
        Delivery, Event, Handoff, Inbox, Meta, PDF_KEEP, PackItem, PackedMark, PendingPack, Pdf,
        PrintArg, PrintQuery, PrintScope, Seen, SelectMode, Status, StoredPdf, Subscription,
        awaiting_summary, card, collect_pending_items, copies_text, ensure_pack_file,
        filter_planned, item_copies, load_pack_sources, load_pack_sources_split, loose_arg,
        mark_items_packed, new_order_summary, order_type, pack_command_text, pack_name,
        packed_marks_from_packs,
        paper_name, paper_rel_path, paper_summary, parse_print_arg, retire_superseded,
        sequence_chunks, should_push, status_text, watch_pdfs, work_order_pending, work_summary,
    };

    async fn select_pending_items(
        report: &super::WorkReport,
        route: &Subscription,
        plan: &super::PlanContext<'_>,
        mode: SelectMode,
    ) -> Vec<PackItem> {
        let states = collect_pending_items(report, route, plan).await.unwrap();
        filter_planned(states, mode)
    }

    fn seen(created: i64, digest: &str) -> Seen {
        Seen {
            created,
            digest: digest.into(),
            rev: 2,
        }
    }

    #[test]
    fn report_scope_and_empty_period_do_not_hide_real_deliveries() {
        let mut route = Subscription {
            kinds: vec!["配送单".into()],
            ..Default::default()
        };
        assert_eq!(route.summary_query(), vec![("kind", "delivery".to_owned())]);
        route.kinds.push("board".into());
        assert!(route.summary_query().is_empty());
        let mut state = Delivery::default();
        state.finish_period("empty".into(), 100, true);
        assert_eq!(state.reports["empty"].completed_at(), 100);
        assert_eq!(state.reports["empty"].sent_at, 0);
        assert_eq!(state.last_report_at, 0);
        state.finish_period("real".into(), 101, false);
        assert_eq!(state.last_report_at, 101);
        for json in [
            r#"{"docs":1}"#,
            r#"{"docs":0,"deliveries":{"total":1,"waiting":0}}"#,
        ] {
            assert!(
                serde_json::from_str::<card::Card>(json)
                    .unwrap()
                    .has_orders()
            );
        }
    }

    #[test]
    fn handoff_uses_site_view_and_falls_back_for_old_sites() {
        use chrono::TimeZone;
        let at = crate::clock::beijing()
            .with_ymd_and_hms(2026, 12, 11, 7, 0, 0)
            .single()
            .unwrap()
            .timestamp();
        // 3.12 站点：07:00 明说夜班、上一生产日。
        let fresh = Handoff {
            boundary: at,
            text: String::new(),
            has_orders: None,
            view: "夜班".into(),
            previous: true,
        };
        assert_eq!(fresh.request(), ("夜班", true));
        // 老站点没有 view：07:00 的 handoff 正文是上一完整周期，用上周期取同一份。
        let old = Handoff {
            boundary: at,
            text: String::new(),
            has_orders: None,
            view: String::new(),
            previous: false,
        };
        assert_eq!(old.request(), ("上周期", false));
        // 19:00 的 handoff 是当天白班。
        let evening = Handoff {
            boundary: at + 12 * 3600,
            text: String::new(),
            has_orders: None,
            view: String::new(),
            previous: false,
        };
        assert_eq!(evening.request(), ("白班", false));
    }

    #[test]
    fn empty_subscriptions_do_not_block_array_of_tables() {
        // 默认配置不应写 `subscriptions = []`，否则用户后来加的
        // `[[gles.subscriptions]]` 会在 TOML 解析时报重复键。
        let default = crate::plugins::build_config(super::Config::default());
        assert!(default.get("subscriptions").is_none());
        let mut table = toml::Table::new();
        table.insert("subscriptions".into(), toml::Value::Array(Vec::new()));
        assert!(<super::Config as crate::plugins::PluginConfig>::migrate(
            &mut table
        ));
        assert!(!table.contains_key("subscriptions"));
    }

    #[test]
    fn full_width_prefix_and_mention_tails_still_reach_the_command() {
        assert_eq!(loose_arg("！排序统计", "排序统计").as_deref(), Some(""));
        assert_eq!(
            loose_arg("！排序统计 白班 全文", "排序统计").as_deref(),
            Some("白班 全文")
        );
        // 微信把 @ 当普通文字：引用回复自带的「@昵称 」要能越过。
        assert_eq!(
            loose_arg("@夜班班长 !排序状态", "排序状态").as_deref(),
            Some("")
        );
        // 整词才认，不能把「排序统计表」当指令。
        assert_eq!(loose_arg("！排序统计表", "排序统计"), None);
        assert_eq!(loose_arg("排序统计", "排序统计"), None);
        // 合并打印指令同样认全角前缀与整词参数。
        assert_eq!(loose_arg("！排序打印", "排序打印").as_deref(), Some(""));
        assert_eq!(
            loose_arg("！排序合并 全部", "排序合并").as_deref(),
            Some("全部")
        );
        assert_eq!(loose_arg("！排序打印表", "排序打印"), None);
    }

    #[test]
    fn subscriptions_filter_by_supplier_part_and_kind() {
        let mut route = Subscription {
            target: "wxid_a".into(),
            suppliers: vec!["美辰".into()],
            parts: vec!["雾灯".into()],
            kinds: vec!["排序单".into()],
            ..Default::default()
        };
        let meta = Meta {
            supplier: "美辰".into(),
            suppliers: vec!["美辰".into()],
            part: "雾灯".into(),
            ..Default::default()
        };
        assert!(route.matches("board", &meta));
        assert!(!route.matches("delivery", &meta));
        // 共板时另一家供应商也在 suppliers 里，按并集命中。
        let shared = Meta {
            supplier: "物产".into(),
            suppliers: vec!["物产".into(), "美辰".into()],
            part: "雾灯".into(),
            ..Default::default()
        };
        assert!(route.matches("board", &shared));
        assert!(!route.matches(
            "board",
            &Meta {
                part: "前轮眉前段".into(),
                ..shared.clone()
            }
        ));
        // 部位允许双向包含：配置「雾灯」命中「雾灯支架」；空筛选不限。
        assert!(route.matches(
            "board",
            &Meta {
                part: "左雾灯".into(),
                ..meta.clone()
            }
        ));
        route.suppliers.clear();
        route.parts.clear();
        route.kinds.clear();
        assert!(route.matches("delivery", &Meta::default()));
        // 筛选变了就是新状态键，旧筛选下没推过的单不会倒灌。
        route.suppliers = vec!["美辰".into()];
        let key = route.key();
        route.suppliers = vec!["物产".into()];
        assert_ne!(key, route.key());
        assert_eq!(route.summary_scope(), "物产");
    }

    #[test]
    fn print_pack_can_be_disabled_per_group_and_per_member() {
        use super::{Config, PluginConfig};
        let mut c: Config = toml::from_str(
            r#"
            [[subscriptions]]
            name = "混合组"
            recipients = [
                {target="wxid_on", name="默认"},
                {target="wxid_off", name="只看单", print_pack=false},
                {target="wxid_force", name="要包", print_pack=true},
            ]
            print_pack = true
            [[subscriptions]]
            name = "只看单组"
            print_pack = false
            recipients = [
                {target="wxid_follow", name="跟随"},
                {target="wxid_yes", name="例外", print_pack=true},
            ]
            "#,
        )
        .unwrap();
        c.check().unwrap();
        let routes = c.all_routes();
        let find = |target: &str| {
            routes
                .iter()
                .find(|route| route.target == target)
                .unwrap_or_else(|| panic!("缺少 {target}"))
        };
        // 缺省跟随本组：第一组默认开启，第二组默认关闭。
        assert!(find("wxid_on").print_pack);
        assert!(!find("wxid_off").print_pack);
        assert!(find("wxid_force").print_pack);
        assert!(!find("wxid_follow").print_pack);
        // 成员可以覆盖本组默认值，哪怕本组默认关闭。
        assert!(find("wxid_yes").print_pack);
        assert!(super::route_pack_enabled(&c, find("wxid_on")));
        assert!(!super::route_pack_enabled(&c, find("wxid_off")));
        // 全局总开关关闭时所有订阅都不合并打印包。
        c.print_pack = false;
        assert!(!super::route_pack_enabled(&c, find("wxid_on")));
        assert!(!super::route_pack_enabled(&c, find("wxid_yes")));
        c.print_pack = true;
        // TOML 往返保留组设置与成员覆盖，未写的成员不会多出字段。
        let restored: Config = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        assert_eq!(
            restored
                .all_routes()
                .iter()
                .map(|route| (route.target.as_str(), route.print_pack))
                .collect::<Vec<_>>(),
            routes
                .iter()
                .map(|route| (route.target.as_str(), route.print_pack))
                .collect::<Vec<_>>()
        );
        let group = serialized_group(&c);
        assert_eq!(group["print_pack"], true);
        assert!(group["recipients"][0].get("print_pack").is_none());
        assert_eq!(group["recipients"][1]["print_pack"], false);
    }

    fn serialized_group(c: &super::Config) -> serde_json::Value {
        serde_json::to_value(&c.groups()[0]).unwrap()
    }

    #[test]
    fn print_command_parses_scopes_types_and_rejects_conflicts() {
        assert_eq!(
            parse_print_arg(""),
            PrintArg::Query(PrintQuery {
                scope: PrintScope::New,
                kind: None,
            })
        );
        assert_eq!(
            parse_print_arg("新 配送单"),
            PrintArg::Query(PrintQuery {
                scope: PrintScope::New,
                kind: Some("delivery"),
            })
        );
        assert_eq!(
            parse_print_arg("全部 排序"),
            PrintArg::Query(PrintQuery {
                scope: PrintScope::All,
                kind: Some("board"),
            })
        );
        assert_eq!(
            parse_print_arg("未打印"),
            PrintArg::Query(PrintQuery {
                scope: PrintScope::Unprinted,
                kind: None,
            })
        );
        assert_eq!(
            parse_print_arg("补打"),
            PrintArg::Query(PrintQuery {
                scope: PrintScope::Printed,
                kind: None,
            })
        );
        assert_eq!(
            parse_print_arg("last"),
            PrintArg::Query(PrintQuery {
                scope: PrintScope::Last,
                kind: None,
            })
        );
        assert_eq!(
            parse_print_arg("状态"),
            PrintArg::Query(PrintQuery {
                scope: PrintScope::Status,
                kind: None,
            })
        );
        assert_eq!(parse_print_arg("帮助"), PrintArg::Help);
        assert!(matches!(parse_print_arg("未打印 全部"), PrintArg::Error(_)));
        assert!(matches!(parse_print_arg("排序 配送"), PrintArg::Error(_)));
        assert!(matches!(parse_print_arg("上次 排序"), PrintArg::Error(_)));
        assert!(matches!(parse_print_arg("瞎写"), PrintArg::Error(_)));
    }

    #[test]
    fn pending_pack_wave_is_not_consumed_by_a_newer_arrival() {
        let mut pack = PendingPack::default();
        assert!(pack.schedule(100, 15));
        assert_eq!(pack.wave, 1);
        assert!(pack.schedule(110, 15));
        assert_eq!(pack.wave, 2);
        assert!(pack.due_now(125));
        pack.name = "P2.pdf".into();
        pack.sent = "P1.pdf".into();
        pack.dirty = false;
        pack.due = 0;
        // 已经发给微信的包落后于当前包时仍需重试；清空未发送包名后不再追。
        assert!(pack.needs_send());
        assert!(pack.settle_cleared());
        assert_eq!(pack.name, "P1.pdf");
        assert!(!pack.needs_send());
        assert!(!pack.due_now(999));
    }

    #[test]
    fn settle_wave_does_not_drop_a_newer_window() {
        let mut pack = PendingPack::default();
        pack.schedule(100, 15);
        let first_wave = pack.wave;
        pack.schedule(105, 15);
        assert_ne!(pack.wave, first_wave);
        assert!(!pack.settle_wave(first_wave), "新一波不能被旧同步清掉");
        assert!(pack.dirty);
        assert!(pack.due_now(120));
        assert!(pack.settle_wave(pack.wave));
        assert!(!pack.dirty);
    }

    #[test]
    fn packed_ledger_rebuilds_from_live_packs_and_drops_bogus_marks() {
        use super::paper_index;
        use std::collections::BTreeMap;
        let mut state = Delivery::default();
        state.packed_items.insert(
            "101".into(),
            PackedMark {
                at: 100,
                name: "旧名字".into(),
                mtime: 1,
                ..Default::default()
            },
        );
        state.packed_items.insert(
            "102".into(),
            PackedMark {
                at: 100,
                name: "已被误记的单份".into(),
                mtime: 1,
                ..Default::default()
            },
        );
        state.packed_items.insert(
            "legacy".into(),
            PackedMark { at: 90, ..Default::default() },
        );
        state.pending_pack.name = "unsent.pdf".into();
        state.pending_pack.sent = "sent.pdf".into();
        let item = |id: &str, mtime: i64| paper_index::PackItemEntry {
            id: id.into(),
            name: format!("物产-门下装饰板-第1序-看板{id}-出库单PDO{id}.pdf"),
            kind: "board".into(),
            supplier: "物产".into(),
            suppliers: vec!["物产".into()],
            part: "门下装饰板".into(),
            board: format!("RLN{id}"),
            outbound: format!("PDO{id}"),
            mtime,
            size: 1234,
            ..Default::default()
        };
        let mut packs = BTreeMap::new();
        let mut sent = paper_index::PackEntry::default();
        sent.at = 200;
        sent.items = vec![item("101", 777)];
        packs.insert("sent.pdf".into(), sent);
        let mut unsent = paper_index::PackEntry::default();
        unsent.at = 210;
        unsent.items = vec![item("103", 888)];
        packs.insert("unsent.pdf".into(), unsent);
        let route = Subscription::default();
        let marks = packed_marks_from_packs(&state, &route, &packs);
        assert_eq!(marks["101"].mtime, 777, "以磁盘上的包清单为准");
        assert_eq!(marks["101"].at, 200);
        assert!(marks.contains_key("legacy"), "旧账本的配送单占位项保留");
        assert!(!marks.contains_key("102"), "单份误记的旧条目被清掉");
        assert!(!marks.contains_key("103"), "尚未补发的包不算已合包");
    }

    #[test]
    fn pending_pack_clear_is_idempotent() {
        let mut pack = PendingPack {
            name: "pack.pdf".into(),
            sent: "old.pdf".into(),
            dirty: true,
            due: 1,
            next: 2,
            tries: 3,
            wave: 4,
        };
        assert!(pack.clear());
        assert_eq!(pack.name, "");
        assert_eq!(pack.sent, "");
        assert!(!pack.dirty && pack.due == 0 && pack.next == 0 && pack.tries == 0);
        assert!(!pack.clear());
    }

    #[test]
    fn group_round_trip_and_shift_boundaries() {
        use super::{
            Config, PluginConfig,
            Shift::{Day, Night},
        };
        let mut c: Config = toml::from_str(
            r#"
            [[subscriptions]]
            recipients = [{target="wxid_a"}, {target="123@chatroom",enabled=false}]
            shift = "night"
            parts = ["雾灯"]
        "#,
        )
        .unwrap();
        c.check().unwrap();
        let restored: Config = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
        let routes = restored.all_routes();
        assert_eq!(restored.routes().len(), 1);
        assert_ne!(routes[0].key(), routes[1].key());
        assert_eq!(routes[1].parts, ["雾灯"]);
        assert_eq!(routes[0].shift, Night);
        c.subscriptions.push(c.subscriptions[0].clone());
        assert!(c.check().is_err());
        let morning = 23 * 3600;
        let evening = morning + 43200;
        assert!(Night.active(morning - 1) && Day.active(morning));
        assert!(Day.active(evening - 1) && Night.active(evening));
        assert!(Night.accepts(evening, evening + 6 * 3600));
        assert!(!Day.accepts(morning - 1, morning));
        assert!(!Night.accepts(evening, evening + 86400));
    }

    #[test]
    fn disabled_subscriptions_stay_visible_to_the_console() {
        let config = super::Config {
            subscriptions: vec![super::Group {
                rule: Subscription {
                    target: "wxid_off".into(),
                    enabled: false,
                    ..Default::default()
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(
            config.all_routes().len(),
            1,
            "停用的接收人仍可在面板里看到并重新打开"
        );
        assert!(config.routes().is_empty(), "轮询不该碰停用的订阅");
    }

    #[test]
    fn status_text_names_the_source_and_the_relay() {
        let status = Status {
            alive: true,
            through: Some(1_796_800_000),
            lag: Some(7_200),
            source: "push:phone".into(),
            relay: Some(super::Relay {
                active: true,
                at: Some(1_796_800_000),
                age: Some(20),
                source: "phone".into(),
                device: "Pixel".into(),
                window: 75,
                ..Default::default()
            }),
            origin: Some(super::Origin {
                origins: vec![super::OriginLine {
                    name: "relay".into(),
                    down: true,
                    retry_in: 45,
                    errors: 3,
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let text = status_text(&status);
        assert!(text.contains("采集在线"));
        assert!(text.contains("现场接力（phone）"));
        assert!(text.contains("现场接力 在线 · Pixel"));
        assert!(text.contains("relay 待机（重试 45 秒"));
    }

    #[test]
    fn phone_summary_keeps_one_type_and_the_order_count() {
        let blocks = [
            "第 1 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9493J16｜1 个需求位".to_string(),
            "第 2 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9494J16｜1 个需求位".to_string(),
            "第 1 序｜物产 · 前轮眉前段 · 自然日 12-07 · 2 种物料\n\n1234｜1 个需求位".to_string(),
        ];
        assert_eq!(order_type(&blocks[0]).as_deref(), Some("美辰 · 雾灯"));
        assert_eq!(new_order_summary(&blocks), "美辰 · 雾灯 等 2 类 · 3 单");
        assert_eq!(new_order_summary(&blocks[..1]), "美辰 · 雾灯 · 1 单");
        assert_eq!(
            new_order_summary(&["没有段头的文本".to_string()]),
            "1 单已推送到微信"
        );
        let delivery = "看板件配送单｜物产 · 需发货\n配送编号 RLN1-001".to_string();
        assert_eq!(order_type(&delivery).as_deref(), Some("物产 · 配送单"));
        assert_eq!(new_order_summary(&[delivery]), "物产 · 配送单 · 1 单");
    }

    #[test]
    fn batches_keep_each_supplier_and_ignore_duplicate_combinations() {
        let fog = "第 12 序｜美辰 · 雾灯".to_string();
        let fender = "第 1 序｜物产 · 前轮眉前段".to_string();
        let trim = "第 1 序｜乔路铭 · 门下装饰板".to_string();
        let chunks = sequence_chunks(
            &[fog.clone(), fender.clone(), fender.clone(), trim.clone()],
            2800,
        );
        assert_eq!(chunks, [format!("{fog}\n\n{fender}\n\n{trim}")]);
    }

    #[test]
    fn inbox_reads_pending_and_tolerates_an_old_site() {
        // 站点 2.12：明细没齐的看板只在 pending 里，没有正文。
        let inbox: Inbox = serde_json::from_str(
            r#"{"events":[],"pending":[{"key":"id:h1","created":1796733177,
                "kind":"board","label":"第 1 序｜美辰 · 雾灯","waited":5}],"handoff":null}"#,
        )
        .expect("收件箱可解析");
        assert!(inbox.events.is_empty(), "待齐的看板不该进事件");
        assert_eq!(inbox.pending[0].label, "第 1 序｜美辰 · 雾灯");

        // 站点 2.11 及以前：没有 digest、没有 pending，事件里带 ready。
        let inbox: Inbox = serde_json::from_str(
            r#"{"events":[{"key":"id:a","created":100,"ready":true,
                "sequences":["第 1 序｜美辰 · 雾灯"],"pdfs":[]}],"handoff":null}"#,
        )
        .expect("老站点的收件箱也能读");
        assert!(inbox.pending.is_empty());
        assert!(inbox.events[0].digest.is_empty());
        assert_eq!(inbox.events[0].rev, 0, "老站点没有正文格式版本");
        assert!(inbox.events[0].ready);

        // 站点 3.5：正文格式版本与结构化事实指纹一起下发。
        let inbox: Inbox = serde_json::from_str(
            r#"{"events":[{"key":"id:b","created":100,"kind":"board","ready":true,
                "rev":2,"digest":"abc","sequences":["第 1 序｜美辰 · 雾灯"],"pdfs":[]}],
                "handoff":null}"#,
        )
        .expect("新站点的收件箱也能读");
        assert_eq!(inbox.events[0].rev, 2);
        assert_eq!(inbox.events[0].digest, "abc");
    }

    #[test]
    fn only_a_changed_body_or_a_new_board_is_pushed_again() {
        assert!(should_push(None, "a", 2), "没见过的键要推");
        assert!(
            !should_push(Some(&seen(900, "a")), "a", 2),
            "内容没变就不再推"
        );
        assert!(should_push(Some(&seen(900, "a")), "b", 2), "内容变了要再推");
        assert!(
            !should_push(Some(&seen(900, "a")), "b", 3),
            "只换了正文格式时不重推旧单"
        );
        assert!(
            !should_push(Some(&seen(900, "")), "b", 2),
            "老站点不给指纹时按推过处理，升级不重发"
        );
    }

    #[test]
    fn awaiting_orders_speak_once_without_a_sheet() {
        assert_eq!(awaiting_summary(&[]), "");
        assert_eq!(
            awaiting_summary(&["第 3 序｜美辰 · 雾灯".into()]),
            "第 3 序｜美辰 · 雾灯 · 明细待齐，地址到齐后整单推送"
        );
        assert!(
            awaiting_summary(&["第 3 序｜美辰 · 雾灯".into(), "第 4 序｜美辰 · 雾灯".into()])
                .starts_with("第 3 序｜美辰 · 雾灯 等 2 张 · 明细待齐")
        );
    }

    #[test]
    fn legacy_delivery_state_still_loads() {
        // 1.122 及以前是 [创建时间, 明细是否送达] 的数组。
        let state: Delivery = serde_json::from_str(
            r#"{"target":"t","site":"s","since":100,"seen":{"id:a":[900,true]},
                "want":{"id:a":900},"pdfs":{},"pdf_done":{},"seeded":true}"#,
        )
        .expect("老状态要能读进来");
        assert_eq!(state.seen["id:a"].created, 900);
        assert!(state.seen["id:a"].digest.is_empty());
        assert_eq!(state.seen["id:a"].rev, 0, "老状态没有格式版本");
        assert!(state.waiting.is_empty());
    }

    fn board_meta() -> Meta {
        Meta {
            supplier: "美辰".into(),
            suppliers: vec!["美辰".into()],
            part: "雾灯".into(),
            seq: Some(12),
            board: "RLN261210662376".into(),
            outbound: "PDO1261210009573".into(),
            ..Default::default()
        }
    }

    #[test]
    fn paper_names_use_the_site_canonical_name() {
        // 站点已经按现场习惯给好名字：供应商、部位、第几序、看板、出库单全在。
        let pdf = Pdf {
            id: "18437373".into(),
            name: "美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573.pdf".into(),
            outbound: "PDO1261210009573".into(),
        };
        // 2026-12-10 17:27:23 +08:00。
        assert_eq!(
            paper_rel_path("board", &pdf, &board_meta(), 1796894843, None),
            "2026-12/美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573.pdf"
        );
        // 同一事件里撞名时才加序号，正常的单份没有尾巴。
        assert_eq!(
            paper_rel_path("board", &pdf, &board_meta(), 1796894843, Some(2)),
            "2026-12/美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573-2.pdf"
        );
        // 老站点没有 name：用同一套字段在本地拼，不退化成只有看板号。
        let legacy = Pdf {
            name: String::new(),
            ..pdf
        };
        assert_eq!(
            paper_rel_path("board", &legacy, &board_meta(), 1796894843, None),
            "2026-12/美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573.pdf"
        );
        // 配送单：站点名直接沿用；没有名字时至少保留供应商、看板与出库单。
        let delivery = Pdf {
            id: "18400001".into(),
            name: "物产-看板件配送单-6608181454BD7-RLN261208607188.pdf".into(),
            outbound: "PDO1261208000000".into(),
        };
        let meta = Meta {
            supplier: "物产".into(),
            suppliers: vec!["物产".into()],
            part: "6608181454BD7".into(),
            board: "RLN261208607188".into(),
            ..Default::default()
        };
        assert_eq!(
            paper_rel_path("delivery", &delivery, &meta, 1796812000, None),
            "2026-12/物产-看板件配送单-6608181454BD7-RLN261208607188.pdf"
        );
        assert_eq!(
            paper_rel_path(
                "delivery",
                &Pdf {
                    name: String::new(),
                    ..delivery
                },
                &meta,
                1796812000,
                None
            ),
            "2026-12/物产-看板件配送单-6608181454BD7-看板RLN261208607188-PDO1261208000000.pdf"
        );
    }

    #[test]
    fn paper_names_stay_within_the_filesystem_budget_and_keep_the_tail() {
        // 单号里出现斜杠、空白与引号时不能写出子目录，也不能让名字超长。
        let pdf = Pdf {
            id: "7".into(),
            name: String::new(),
            outbound: "PDO1 / PDO2 \"x\"".into(),
        };
        let long = Meta {
            supplier: "某供应商".into(),
            suppliers: vec!["某供应商".into()],
            part: "很长很长的部位名称".repeat(12),
            seq: Some(3),
            board: "RLN261210000001".into(),
            ..Default::default()
        };
        let rel = paper_rel_path("board", &pdf, &long, 1796894843, None);
        let name = paper_name(&rel);
        assert!(!name.contains('/') && !name.contains('\\') && !name.contains('"'));
        assert!(
            name.len() <= 184,
            "文件名 {} B 超出预算：{name}",
            name.len()
        );
        assert!(name.ends_with("出库单PDO1-PDO2-x.pdf"), "保尾失败：{name}");
    }

    #[test]
    fn paper_summary_only_takes_the_site_rendered_fact_line() {
        let brief = vec!["第 12 序｜美辰 · 雾灯\n看板 RLN1 · 12-10 17:27 出单\n\n8 种零件 · 48 EA · 48 个地址 · 库位 1P06\n地址与明细见随附纸单".to_string()];
        assert_eq!(
            paper_summary("board", &brief),
            "8 种零件 · 48 EA · 48 个地址 · 库位 1P06"
        );
        let delivery = vec!["看板件配送单｜物产 · 需发货\n配送编号 D1 · 看板 RLN1\n\n物料 6608181454BD7｜574452\n物料 6608181454SE9｜2\n批次 260727 · 原库位 Y01-01-01 → 目标库位 FR12\n\n出单 12-08".to_string()];
        assert_eq!(
            paper_summary("delivery", &delivery),
            "物料 6608181454BD7｜574452 · 物料 6608181454SE9｜2 · 批次 260727 · 原库位 Y01-01-01 → 目标库位 FR12"
        );
        assert_eq!(paper_summary("board", &[]), "");
    }

    #[test]
    fn pending_pdfs_only_follow_pushed_orders_and_never_drop() {
        let pdf = |id: &str| Pdf {
            id: id.into(),
            name: String::new(),
            outbound: String::new(),
        };
        let event = |key: &str, created: i64, ready: bool, pdfs: Vec<Pdf>| Event {
            key: key.into(),
            created,
            kind: "board".into(),
            ready,
            digest: String::new(),
            rev: 2,
            sequences: Vec::new(),
            pdfs,
            meta: Meta::default(),
        };
        let events = [
            event("a", 1000, true, vec![pdf("1")]),
            event("b", 900, true, vec![pdf("2")]),
            event("c", 1100, false, vec![pdf("3")]),
        ];
        let mut state = Delivery::default();
        state.want.insert("a".into(), 1000);
        state.want.insert("c".into(), 1100);
        watch_pdfs(&mut state, &events, 1200);
        assert!(state.pdfs.contains_key("1"));
        assert!(!state.pdfs.contains_key("2"), "没推过文本的单不排纸单");
        assert!(state.pdfs.contains_key("3"), "明细还没就绪也照样排队");

        state.pdf_done.insert("1".into(), 1200);
        state.pdfs.remove("1");
        watch_pdfs(&mut state, &events, 1210);
        let backfill = state.pdfs.get("1").expect("最近一小时内已发过的单补回本地");
        assert!(!backfill.send, "补文件不能重发微信");
        assert_eq!(backfill.name, "纸单1.pdf");
        let before = state.pdfs.len();
        watch_pdfs(&mut state, &events, 1211);
        assert_eq!(state.pdfs.len(), before, "补文件不重复排队");
        // 一小时以前已发过的旧单不再翻出来。
        state.pdfs.remove("1");
        watch_pdfs(&mut state, &events, 1000 + 3601);
        assert!(!state.pdfs.contains_key("1"));
        assert!(state.pdfs.contains_key("3"));

        // 一周之后不再等新纸单出现，但已经排进队列的不受影响。
        state.want.clear();
        state.want.insert("a".into(), 1000);
        watch_pdfs(&mut state, &events, 1000 + PDF_KEEP + 1);
        assert!(state.want.is_empty());
        assert!(state.pdfs.contains_key("3"));
    }

    #[test]
    fn upgrade_does_not_copy_a_legacy_file_twice() {
        let event = Event {
            key: "a".into(),
            created: 1000,
            kind: "board".into(),
            ready: true,
            digest: "d".into(),
            rev: 2,
            sequences: Vec::new(),
            pdfs: vec![Pdf {
                id: "1".into(),
                name: String::new(),
                outbound: String::new(),
            }],
            meta: Meta {
                board: "RLN261210000001".into(),
                ..Default::default()
            },
        };
        let mut state = Delivery::default();
        state.want.insert("a".into(), 1000);
        state.files.insert(
            "出库单-RLN261210000001-20261210.pdf".into(),
            StoredPdf {
                path: "2026-12/出库单-RLN261210000001-20261210.pdf".into(),
                created: 1000,
                sent_at: 999,
                ..Default::default()
            },
        );
        state.pdf_done.insert("1".into(), 999);
        watch_pdfs(&mut state, &[event], 1200);
        assert!(
            state.pdfs.is_empty(),
            "旧名字已经落过这一单，不再用新名字复制一份给 App"
        );
    }

    #[test]
    fn metadata_only_updates_do_not_restart_a_pending_send() {
        let pdf = || Pdf {
            id: "1".into(),
            name: String::new(),
            outbound: String::new(),
        };
        let event = |summary: &str| Event {
            key: "a".into(),
            created: 1000,
            kind: "board".into(),
            ready: true,
            digest: "d".into(),
            rev: 2,
            sequences: vec![format!(
                "第 1 序｜美辰 · 雾灯\n看板 RLN1 · 出单\n\n{summary}"
            )],
            pdfs: vec![pdf()],
            meta: Meta::default(),
        };
        let mut state = Delivery::default();
        state.want.insert("a".into(), 1000);
        watch_pdfs(&mut state, &[event("4 种零件 · 48 EA")], 1200);
        let pending = state.pdfs.get_mut("1").unwrap();
        pending.next = 999;
        pending.tries = 3;
        // 只补了摘要：更新给 App 看的字段，但不重发、不重置退避。
        watch_pdfs(&mut state, &[event("5 种零件 · 48 EA")], 1201);
        let pending = state.pdfs.get("1").unwrap();
        assert_eq!(pending.summary, "5 种零件 · 48 EA");
        assert_eq!(pending.next, 999);
        assert_eq!(pending.tries, 3);
        assert!(pending.send);
    }

    fn sample_pdf(label: &str) -> Vec<u8> {
        use lopdf::{Document, Object, Stream, dictionary};
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = format!(
            "BT /F1 12 Tf 40 780 Td ({label}) Tj ET\n% {}\n",
            "x".repeat(1800)
        );
        let content_id = doc.add_object(Stream::new(lopdf::Dictionary::new(), content.into_bytes()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => content_id,
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    fn temp_paper_root(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("acumen-gles-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("2026-12")).unwrap();
        std::fs::create_dir_all(root.join("打印包")).unwrap();
        root
    }

    fn item(id: &str, name: &str, path: &str, created: i64) -> PackItem {
        PackItem {
            id: id.into(),
            name: name.into(),
            path: path.into(),
            kind: "board".into(),
            supplier: "物产".into(),
            suppliers: vec!["物产".into()],
            part: "门下装饰板".into(),
            seq: Some(1),
            board: format!("RLN{id}"),
            outbound: format!("PDO{id}"),
            summary: "1 种零件 · 2 EA".into(),
            created,
            event: format!("board:{id}"),
            ..Default::default()
        }
    }

    #[test]
    fn pending_pack_waits_for_quiet_and_retries_with_backoff() {
        let mut pack = PendingPack::default();
        assert!(!pack.due_now(100), "没有新单也不在发送就不动");
        assert!(pack.schedule(100, 15));
        assert!(!pack.due_now(114));
        assert!(pack.due_now(115));
        // 又把新单推近：防抖窗口重新计时，先到的 4 张和后到的 2 张才能落到一包。
        assert!(pack.schedule(110, 15));
        assert!(!pack.due_now(124));
        assert!(pack.due_now(125));
        // 建好后还没发出去：即使没有新单也要继续发。
        pack.name = "pack.pdf".into();
        pack.dirty = false;
        pack.due = 0;
        pack.next = 200;
        assert!(!pack.due_now(199));
        assert!(pack.due_now(200));
        pack.sent = "pack.pdf".into();
        assert!(!pack.due_now(200), "发过之后不再重复发");
    }

    #[tokio::test]
    async fn workbench_only_keeps_pending_orders() {
        let head = |status: &str, done: bool, success: bool, picked: i64, shipped: bool| {
            super::WorkHead {
                status: status.into(),
                done,
                success,
                picked,
                shipped,
                ..Default::default()
            }
        };
        assert!(work_order_pending(&head("0", false, false, 0, false)));
        assert!(!work_order_pending(&head("0", true, false, 0, false)));
        assert!(!work_order_pending(&head("0", false, true, 0, false)));
        assert!(!work_order_pending(&head("2", false, false, 0, false)));
        assert!(!work_order_pending(&head("3", false, false, 2, false)));
        // 拣配中、状态码中间态/缺失都还没出库：漏掉会让单在防抖窗口里凭空消失。
        assert!(work_order_pending(&head("0", false, false, 1, false)));
        assert!(work_order_pending(&head("", false, false, 1, false)));
        assert!(work_order_pending(&head("", false, false, 0, false)));
        assert!(work_order_pending(&head("1", false, false, 0, false)));
        assert!(!work_order_pending(&head("0", false, false, 0, true)));

        let report: super::WorkReport = serde_json::from_str(
            r#"{
              "orders": [
                {"head":{"id":"1","board":"RLN1","outbound":"PDO1","created":1797304044,
                         "status":"0","done":false,"success":false,"picked":0,
                         "suppliers":["物产"],"pdf_supplier":"574452"},
                 "part":"门下装饰板","direction":"左前","supplier_seqs":{"物产":1},
                 "pdf_sources":[{"id":"101","outbound":"PDO1","board":"RLN1",
                                 "supplier":"574452","kind":"SOO",
                                 "name":"物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf"}],
                 "rows":[{"location":"1P04","addresses":["1","2"],
                          "units":[{"unit":"EA","qty":2.0}]}]},
                {"head":{"id":"2","board":"RLN2","outbound":"PDO2","created":1797304045,
                         "status":"0","done":true,"suppliers":["物产"]},
                 "part":"门下装饰板",
                 "pdf_sources":[{"id":"102","name":"done.pdf"}]}
              ],
              "deliveries": [
                {"head":{"id":"3","board":"RLN3","outbound":"PDO3","created":1797304050,
                         "shipped":false,"suppliers":["物产"]},
                 "part":"左翼子板盖板",
                 "pdf_sources":[{"id":"103","outbound":"PDO3","board":"RLN3",
                                 "supplier":"574452","name":"物产-看板件配送单-盖板-RLN3.pdf"}]},
                {"head":{"id":"4","board":"RLN4","outbound":"PDO4","created":1797304051,
                         "shipped":true,"suppliers":["物产"]},
                 "pdf_sources":[{"id":"104","name":"shipped.pdf"}]}
              ]
            }"#,
        )
        .unwrap();
        let root = temp_paper_root("workbench");
        let route = Subscription::default();
        let index = std::collections::BTreeMap::new();
        let packed = std::collections::BTreeMap::new();
        let plan = super::PlanContext {
            t: 1797305000,
            apply_shift: false,
            print_state: None,
            index: &index,
            root: &root,
            packed: &packed,
        };
        let items = select_pending_items(&report, &route, &plan, SelectMode::Unprinted).await;
        assert_eq!(items.len(), 2, "两张待出库 + 一张未发货配送单");
        assert_eq!(items[0].id, "101");
        assert_eq!(items[0].path, "2026-12/物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf");
        assert_eq!(items[0].seq, Some(1));
        assert!(items[0].summary.contains("1 种零件"));
        assert!(items[0].summary.contains("库位 1P04"));
        assert_eq!(items[1].kind, "delivery");
        assert_eq!(items[1].id, "103");

        // 路由筛选生效：只收雾灯时这些物产单不进来。
        let fog = Subscription {
            parts: vec!["雾灯".into()],
            ..Default::default()
        };
        let filtered = select_pending_items(&report, &fog, &plan, SelectMode::Unprinted).await;
        assert!(filtered.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn workbench_delivery_notes_are_packed_once_while_unshipped() {
        let report: super::WorkReport = serde_json::from_str(
            r#"{
              "orders": [{
                "head":{"id":"1","board":"RLN1","outbound":"PDO1","created":1797304044,
                        "status":"0","suppliers":["物产"]},
                "part":"门下装饰板","supplier_seqs":{"物产":1},
                "pdf_sources":[{"id":"101","outbound":"PDO1","board":"RLN1",
                                "supplier":"574452","name":"物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf"}]
              }],
              "deliveries": [{
                "head":{"id":"3","board":"RLN3","outbound":"PDO3","created":1797304050,
                        "shipped":false,"suppliers":["物产"]},
                "part":"左翼子板盖板",
                "pdf_sources":[{"id":"103","outbound":"PDO3","board":"RLN3",
                                "supplier":"574452","name":"物产-看板件配送单-盖板-RLN3.pdf"}]
              }]
            }"#,
        )
        .unwrap();
        let root = temp_paper_root("delivery-once");
        let route = Subscription::default();
        let index = std::collections::BTreeMap::new();
        let packed: std::collections::BTreeMap<String, PackedMark> = [(
            "103".to_string(),
            PackedMark {
                at: 1797304100,
                ..Default::default()
            },
        )]
        .into_iter()
        .collect();
        let plan = super::PlanContext {
            t: 1797305000,
            apply_shift: false,
            print_state: None,
            index: &index,
            root: &root,
            packed: &packed,
        };
        let items = select_pending_items(&report, &route, &plan, SelectMode::Unpacked).await;
        assert_eq!(items.len(), 1, "配送单合过一次后仍挂在待发货也不再进自动增量包");
        assert_eq!(items[0].id, "101");

        // 手动标回未打印是明确要重打：自动增量包不再反复拉回，但手动「未打印」
        // 可以把已合过包的配送单取回。
        let name = "物产-看板件配送单-盖板-RLN3.pdf";
        let manual = super::PrintState {
            version: 1,
            files: [(
                name.to_string(),
                super::PrintMark {
                    manual_unprinted: true,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let retry_plan = super::PlanContext {
            print_state: Some(&manual),
            ..plan
        };
        let items = select_pending_items(&report, &route, &retry_plan, SelectMode::Unprinted).await;
        assert_eq!(items.len(), 2, "手动撤销打印后可手动取回配送单");

        // 「排序打印 全部」是明确的全量重合并，不受已合过一次限制。
        let items = select_pending_items(&report, &route, &retry_plan, SelectMode::All).await;
        assert_eq!(items.len(), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn workbench_selection_skips_printed_papers_unless_all_requested() {
        let report: super::WorkReport = serde_json::from_str(
            r#"{
              "orders": [{
                "head":{"id":"1","board":"RLN1","outbound":"PDO1","created":1797304044,
                        "status":"0","suppliers":["物产"]},
                "part":"门下装饰板","supplier_seqs":{"物产":1},
                "pdf_sources":[{"id":"101","outbound":"PDO1","board":"RLN1",
                                "supplier":"574452",
                                "name":"物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf"}]
              }]
            }"#,
        )
        .unwrap();
        let root = temp_paper_root("printed");
        let name = "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let rel = "2026-12/物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let path = root.join(rel);
        std::fs::write(&path, sample_pdf("one")).unwrap();
        let metadata = std::fs::metadata(&path).unwrap();
        let mtime = metadata
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let state = super::PrintState {
            version: 1,
            files: [(
                name.to_string(),
                super::PrintMark {
                    mtime,
                    size: metadata.len(),
                    printed_at: 123,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let route = Subscription::default();
        let index = std::collections::BTreeMap::new();
        let packed = std::collections::BTreeMap::new();
        let skipped_plan = super::PlanContext {
            t: 1797305000,
            apply_shift: false,
            print_state: Some(&state),
            index: &index,
            root: &root,
            packed: &packed,
        };
        let skipped = select_pending_items(&report, &route, &skipped_plan, SelectMode::Unprinted).await;
        assert!(skipped.is_empty(), "App 已核对出纸的单默认不再进合并包");
        let all = select_pending_items(&report, &route, &skipped_plan, SelectMode::All).await;
        assert_eq!(all.len(), 1, "加「全部」仍能强制重合并");
        let printed = select_pending_items(&report, &route, &skipped_plan, SelectMode::Printed).await;
        assert_eq!(printed.len(), 1, "补打只取已打印但尚未出库的单");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn workbench_selection_keeps_cleaned_printed_tombstones() {
        let report: super::WorkReport = serde_json::from_str(
            r#"{
              "orders": [{
                "head":{"id":"1","board":"RLN1","outbound":"PDO1","created":1797304044,
                        "status":"0","suppliers":["物产"]},
                "part":"门下装饰板","supplier_seqs":{"物产":1},
                "pdf_sources":[{"id":"101","outbound":"PDO1","board":"RLN1",
                                "supplier":"574452",
                                "name":"物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf"}]
              }]
            }"#,
        )
        .unwrap();
        let root = temp_paper_root("tombstone");
        let name = "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let rel = "2026-12/物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let state = super::PrintState {
            version: 1,
            files: [(
                name.to_string(),
                super::PrintMark {
                    mtime: 111,
                    size: 222,
                    printed_at: 123,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let route = Subscription::default();
        let index = std::collections::BTreeMap::new();
        let packed = std::collections::BTreeMap::new();
        let plan = super::PlanContext {
            t: 1797305000,
            apply_shift: false,
            print_state: Some(&state),
            index: &index,
            root: &root,
            packed: &packed,
        };
        // 文件已清理但共享状态留着已打印记录：不再重新拉回这份纸单。
        let cleaned = select_pending_items(&report, &route, &plan, SelectMode::Unprinted).await;
        assert!(cleaned.is_empty(), "清理后的已打印纸单不能被重新合并");

        // 同一路径后来重新落了一版（mtime/size 变了）：不能沿用旧已打印状态。
        std::fs::create_dir_all(root.join("2026-12")).unwrap();
        std::fs::write(root.join(rel), sample_pdf("fresh")).unwrap();
        let changed = select_pending_items(&report, &route, &plan, SelectMode::Unprinted).await;
        assert_eq!(changed.len(), 1, "重新渲染后的新版本仍要进合并包");

        // 手动标回未打印同样要重新进包。
        std::fs::remove_file(root.join(rel)).unwrap();
        let manual = super::PrintState {
            version: 1,
            files: [(
                name.to_string(),
                super::PrintMark {
                    mtime: 111,
                    size: 222,
                    printed_at: 123,
                    manual_unprinted: true,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let manual_plan = super::PlanContext {
            print_state: Some(&manual),
            ..plan
        };
        let restored = select_pending_items(&report, &route, &manual_plan, SelectMode::Unprinted).await;
        assert_eq!(restored.len(), 1, "手动撤销打印后应再次进包");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn incremental_auto_pack_skips_batches_already_packed_until_version_changes() {
        let report: super::WorkReport = serde_json::from_str(
            r#"{
              "orders": [
                {"head":{"id":"1","board":"RLN1","outbound":"PDO1","created":1797304044,
                         "status":"0","suppliers":["物产"]},
                 "part":"门下装饰板","supplier_seqs":{"物产":1},
                 "pdf_sources":[{"id":"101","outbound":"PDO1","board":"RLN1",
                                 "supplier":"574452","name":"物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf"}]},
                {"head":{"id":"2","board":"RLN2","outbound":"PDO2","created":1797304045,
                         "status":"0","suppliers":["物产"]},
                 "part":"后轮眉前段","supplier_seqs":{"物产":2},
                 "pdf_sources":[{"id":"102","outbound":"PDO2","board":"RLN2",
                                 "supplier":"574452","name":"物产-后轮眉前段-第2序-看板RLN2-出库单PDO2.pdf"}]},
                {"head":{"id":"3","board":"RLN3","outbound":"PDO3","created":1797304046,
                         "status":"0","suppliers":["物产"]},
                 "part":"后轮眉后段","supplier_seqs":{"物产":3},
                 "pdf_sources":[{"id":"103","outbound":"PDO3","board":"RLN3",
                                 "supplier":"574452","name":"物产-后轮眉后段-第3序-看板RLN3-出库单PDO3.pdf"}]}
              ]
            }"#,
        )
        .unwrap();
        let root = temp_paper_root("incremental");
        let names = [
            "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf",
            "物产-后轮眉前段-第2序-看板RLN2-出库单PDO2.pdf",
            "物产-后轮眉后段-第3序-看板RLN3-出库单PDO3.pdf",
        ];
        for (name, label) in names.into_iter().zip(["one", "two", "three"]) {
            std::fs::write(root.join("2026-12").join(name), sample_pdf(label)).unwrap();
        }
        let route = Subscription::default();
        let index = std::collections::BTreeMap::new();
        let packed = std::collections::BTreeMap::new();
        let plan = super::PlanContext {
            t: 1797305000,
            apply_shift: false,
            print_state: None,
            index: &index,
            root: &root,
            packed: &packed,
        };
        let all = select_pending_items(&report, &route, &plan, SelectMode::Unpacked).await;
        assert_eq!(all.len(), 3);

        // 模拟第一批已合包：只把前两张的版本记进已合包账本，模拟「已打印但还没出库」。
        let mut state = Delivery::default();
        let mut first_batch = all[..2].to_vec();
        let config = super::Config::default();
        load_pack_sources(&config, &root, &mut first_batch).await.unwrap();
        assert!(mark_items_packed(&mut state, &first_batch, 1797305000));
        let plan = super::PlanContext {
            packed: &state.packed_items,
            ..plan
        };
        let next = select_pending_items(&report, &route, &plan, SelectMode::Unpacked).await;
        assert_eq!(next.len(), 1, "上一批已合包且未出库的排序单不再进入新增量包");
        assert_eq!(next[0].id, "103");
        let unprinted = select_pending_items(&report, &route, &plan, SelectMode::Unprinted).await;
        assert_eq!(unprinted.len(), 3, "手动「未打印」仍可取回已合包未打印的");
        let printed = select_pending_items(&report, &route, &plan, SelectMode::Printed).await;
        assert!(printed.is_empty(), "没有 App 出纸记录时补打范围为空");

        // 同一张单重新渲染（文件版本变了）就算新版本，可以再次进入增量包。
        let changed_path = root.join("2026-12").join(first_batch[0].name.as_str());
        std::fs::write(&changed_path, sample_pdf("changed-version")).unwrap();
        let next = select_pending_items(&report, &route, &plan, SelectMode::Unpacked).await;
        assert_eq!(next.len(), 2, "更新后的纸单重新进入增量包，未变的旧单仍跳过");
        assert!(next.iter().any(|item| item.id == "101"));
        assert!(next.iter().any(|item| item.id == "103"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn unavailable_delivery_does_not_block_boards_in_auto_pack() {
        let root = temp_paper_root("tolerant");
        let board = item(
            "101",
            "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf",
            "2026-12/物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf",
            1797304044,
        );
        std::fs::write(root.join(&board.path), sample_pdf("board")).unwrap();
        let mut delivery = item(
            "103",
            "物产-看板件配送单-盖板-RLN3.pdf",
            "2026-12/物产-看板件配送单-盖板-RLN3.pdf",
            1797304050,
        );
        delivery.kind = "delivery".into();
        let config = super::Config {
            site_url: "http://127.0.0.1:9/".into(),
            access_token: "token".into(),
            ..Default::default()
        };
        let (blobs, loaded, failed) =
            load_pack_sources_split(&config, &root, &[board.clone(), delivery.clone()], true)
                .await
                .unwrap();
        assert_eq!(blobs.len(), 1, "排序单照常合入");
        assert_eq!(loaded[0].id, "101");
        assert_eq!(failed.len(), 1, "配送单单独记失败");
        assert!(failed[0].0.contains("看板件配送单"));
        assert!(
            load_pack_sources_split(&config, &root, &[board, delivery], false)
                .await
                .is_err(),
            "手动合并保持严格，缺文件直接报错"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn ensure_pack_reuses_same_content_and_retires_only_covered_packs() {
        let root = temp_paper_root("build");
        for (name, label) in [
            ("物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf", "one"),
            ("物产-后轮眉前段-第1序-看板RLN2-出库单PDO2.pdf", "two"),
            ("物产-后轮眉后段-第1序-看板RLN3-出库单PDO3.pdf", "three"),
            ("美辰-雾灯-第1序-看板RLN4-出库单PDO4.pdf", "four"),
        ] {
            std::fs::write(root.join("2026-12").join(name), sample_pdf(label)).unwrap();
        }
        let mut items = vec![
            item(
                "101",
                "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf",
                "2026-12/物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf",
                1797304044,
            ),
            item(
                "102",
                "物产-后轮眉前段-第1序-看板RLN2-出库单PDO2.pdf",
                "2026-12/物产-后轮眉前段-第1序-看板RLN2-出库单PDO2.pdf",
                1797304045,
            ),
        ];
        let config = super::Config::default();
        let blobs = load_pack_sources(&config, &root, &mut items).await.unwrap();
        assert_eq!(blobs.len(), 2);
        assert!(items.iter().all(|item| item.size > 1024 && !item.digest.is_empty()));
        let first = ensure_pack_file(&root, &items, blobs.clone(), vec![], 2, 1797305000, None)
            .await
            .unwrap();
        assert!(first.fresh);
        assert_eq!(first.pages, 4, "两份各 1 页 × 2 份");
        assert!(first.name.contains("2份×2"), "{}", first.name);
        let first_file = root.join("打印包").join(&first.name);
        assert!(first_file.is_file());
        let manifests = super::paper_index::packs(&root).await.unwrap();
        let manifest = manifests.get(&first.name).expect("包清单");
        assert_eq!(manifest.pages, 4);
        assert_eq!(manifest.items.len(), 2);
        assert_eq!(manifest.items[0].id, "101");
        assert_eq!(manifest.items[0].mtime, items[0].mtime);
        // 同一批内容再同步一次：复用现成文件，不重新合并，名字不变。
        let again = ensure_pack_file(&root, &items, blobs, vec![], 2, 1797305100, None)
            .await
            .unwrap();
        assert!(!again.fresh);
        assert_eq!(again.name, first.name);
        assert_eq!(again.pages, 4);

        // 更完整的新包（新包覆盖旧包全部成员）会收掉旧包，不在 App 里并存。
        let mut three = items.clone();
        let third = item(
            "103",
            "物产-后轮眉后段-第1序-看板RLN3-出库单PDO3.pdf",
            "2026-12/物产-后轮眉后段-第1序-看板RLN3-出库单PDO3.pdf",
            1797304046,
        );
        three.push(third.clone());
        let blobs = load_pack_sources(&config, &root, &mut three).await.unwrap();
        let superset = ensure_pack_file(&root, &three, blobs, vec![], 2, 1797305200, None)
            .await
            .unwrap();
        assert_ne!(superset.name, first.name);
        assert!(!first_file.exists(), "被新包覆盖的旧包应删除");
        assert!(root.join("打印包").join(&superset.name).is_file());
        let manifests = super::paper_index::packs(&root).await.unwrap();
        assert!(!manifests.contains_key(&first.name));
        assert!(manifests.contains_key(&superset.name));

        // 与旧包不重叠的增量包不会删掉旧包。
        let mut other = vec![
            item(
                "104",
                "美辰-雾灯-第1序-看板RLN4-出库单PDO4.pdf",
                "2026-12/美辰-雾灯-第1序-看板RLN4-出库单PDO4.pdf",
                1797304047,
            ),
            PackItem {
                id: "105".into(),
                name: "美辰-雾灯-第2序-看板RLN5-出库单PDO5.pdf".into(),
                path: "2026-12/美辰-雾灯-第2序-看板RLN5-出库单PDO5.pdf".into(),
                kind: "board".into(),
                supplier: "美辰".into(),
                suppliers: vec!["美辰".into()],
                part: "雾灯".into(),
                seq: Some(2),
                board: "RLN5".into(),
                outbound: "PDO5".into(),
                created: 1797304048,
                ..Default::default()
            },
        ];
        std::fs::write(root.join("2026-12").join(&other[0].name), sample_pdf("five")).unwrap();
        std::fs::write(root.join("2026-12").join(&other[1].name), sample_pdf("six")).unwrap();
        let blobs = load_pack_sources(&config, &root, &mut other).await.unwrap();
        let incremental = ensure_pack_file(&root, &other, blobs, vec![], 2, 1797305300, None)
            .await
            .unwrap();
        assert!(root.join("打印包").join(&superset.name).is_file(), "增量包不删无关旧包");
        assert!(root.join("打印包").join(&incremental.name).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn delivery_items_stay_single_copy_in_multi_copy_packs() {
        let root = temp_paper_root("delivery-copies");
        let board_name = "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let delivery_name = "物产-看板件配送单-6608181454BD7-RLN261208607188.pdf";
        std::fs::write(root.join("2026-12").join(board_name), sample_pdf("board")).unwrap();
        std::fs::write(root.join("2026-12").join(delivery_name), sample_pdf("delivery")).unwrap();
        let mut items = vec![
            item(
                "101",
                board_name,
                &format!("2026-12/{board_name}"),
                1797304044,
            ),
            PackItem {
                id: "202".into(),
                name: delivery_name.into(),
                path: format!("2026-12/{delivery_name}"),
                kind: "delivery".into(),
                supplier: "物产".into(),
                suppliers: vec!["物产".into()],
                part: "右后".into(),
                board: "RLN261208607188".into(),
                outbound: "PDO2".into(),
                created: 1797304045,
                ..Default::default()
            },
        ];
        let config = super::Config::default();
        let blobs = load_pack_sources(&config, &root, &mut items).await.unwrap();
        let pack = ensure_pack_file(&root, &items, blobs.clone(), vec![], 3, 1797305000, None)
            .await
            .unwrap();
        // 排序单 1 页 × 3 份，配送单 1 页 × 1 份：共 4 页。
        assert_eq!(pack.pages, 4, "配送单不跟着排序单重复");
        assert!(pack.name.contains("2份×3"), "{}", pack.name);
        let text = pack_command_text(&pack, 3, "未打印");
        assert!(text.contains("排序单每份 3 份，配送单固定 1 份"), "{text}");
        assert!(text.contains("按「未打印」合并"), "{text}");
        let manifests = super::paper_index::packs(&root).await.unwrap();
        assert_eq!(manifests[&pack.name].pages, 4);
        assert!(config.print_sort_guides);
        assert_eq!(super::guide_ids(&items), vec!["101"]);
        let guided = ensure_pack_file(&root, &items, blobs, vec![sample_pdf("guide")],
                                      3, 1797305000, None).await.unwrap();
        assert_eq!(guided.pages, 5);
        assert_ne!(pack.name, guided.name);
        assert_eq!(guided.items.len(), 2);
        assert_eq!(guided.guide_count, 1);
        assert!(pack_command_text(&guided, 3, "未打印").contains("包尾附 1 份"));
        assert_eq!(super::paper_index::packs(&root).await.unwrap()[&guided.name].guide_count, 1);
        // 全是配送单时：即使配置 3 份，包里仍每份一张，包名也不写 ×3。
        let only_delivery = vec![items[1].clone(), PackItem {
            id: "203".into(),
            name: "物产-看板件配送单-6608181454SE9-RLN261208607189.pdf".into(),
            path: "2026-12/物产-看板件配送单-6608181454SE9-RLN261208607189.pdf".into(),
            kind: "delivery".into(),
            created: 1797304046,
            ..Default::default()
        }];
        let name = pack_name(1797304045, &only_delivery, 3, &[]);
        assert!(!name.contains('×'), "{name}");
        assert!(super::guide_ids(&only_delivery).is_empty());
        assert_eq!(copies_text(3, &only_delivery), "配送单固定 1 份");
        assert_eq!(item_copies(&items[0], 3), 3);
        assert_eq!(item_copies(&items[1], 3), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn retire_superseded_keeps_pinned_or_printed_history() {
        let root = temp_paper_root("retire");
        let a = "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let b = "物产-后轮眉前段-第1序-看板RLN2-出库单PDO2.pdf";
        let c = "物产-后轮眉后段-第1序-看板RLN3-出库单PDO3.pdf";
        for (name, label) in [(a, "a"), (b, "b"), (c, "c")] {
            std::fs::write(root.join("2026-12").join(name), sample_pdf(label)).unwrap();
        }
        let mut ab = vec![
            item("101", a, &format!("2026-12/{a}"), 1797304044),
            item("102", b, &format!("2026-12/{b}"), 1797304045),
        ];
        let config = super::Config::default();
        let blobs = load_pack_sources(&config, &root, &mut ab).await.unwrap();
        let old = ensure_pack_file(&root, &ab, blobs, vec![], 1, 1797305000, None)
            .await
            .unwrap();
        let old_file = root.join("打印包").join(&old.name);
        let mut abc = ab.clone();
        abc.push(item("103", c, &format!("2026-12/{c}"), 1797304046));
        let blobs = load_pack_sources(&config, &root, &mut abc).await.unwrap();
        let now = super::now_ms();
        let pinned = super::PrintState {
            packs: [(
                old.name.clone(),
                super::PrintMark {
                    pinned_until: now + 60_000,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let new_pack = ensure_pack_file(&root, &abc, blobs.clone(), vec![], 1, 1797305100, Some(&pinned))
            .await
            .unwrap();
        assert!(old_file.is_file(), "App 正在预览的旧包不删");
        let printed = super::PrintState {
            packs: [(
                old.name.clone(),
                super::PrintMark {
                    printed_at: 123,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        assert_eq!(retire_superseded(&root, Some(&printed), &new_pack.name).await, 0);
        assert!(old_file.is_file(), "已打印的旧包保留作历史");
        assert_eq!(retire_superseded(&root, None, &new_pack.name).await, 1);
        assert!(!old_file.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn work_summary_reads_workbench_rows() {
        let order: super::WorkOrder = serde_json::from_str(
            r#"{"rows":[
                {"location":"1P04","addresses":["1","2"],"units":[{"unit":"EA","qty":2}]},
                {"location":"1P04","addresses":["3"],"units":[{"unit":"EA","qty":1.5}]}
              ]}"#,
        )
        .unwrap();
        assert_eq!(work_summary(&order), "2 种零件 · 3.5 EA · 3 个地址 · 库位 1P04");
    }

    #[test]
    fn delivery_chunks_count_delivery_notes() {
        let parts = vec![
            "看板件配送单｜物产 · 需发货\n配送编号 A".to_string(),
            "看板件配送单｜物产 · 需发货\n配送编号 B".to_string(),
        ];
        let chunks = sequence_chunks(&parts, 30);
        assert!(chunks.len() > 1);
        assert!(chunks.last().unwrap().ends_with("共 2 张配送单"));
    }

    #[tokio::test]
    async fn identical_pdf_write_keeps_mtime() {
        let root = temp_paper_root("same-write");
        let path = root.join("2026-12/same.pdf");
        let bytes = sample_pdf("same");
        assert!(super::write_paper_file_if_changed(&path, &bytes).await.unwrap());
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert!(!super::write_paper_file_if_changed(&path, &bytes).await.unwrap());
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);
        let changed = sample_pdf("changed");
        assert!(super::write_paper_file_if_changed(&path, &changed).await.unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), changed);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn printed_state_matches_same_content_when_mtime_changes() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        use sha2::{Digest, Sha256};
        let report: super::WorkReport = serde_json::from_str(
            r#"{
              "orders": [{
                "head":{"id":"1","board":"RLN1","outbound":"PDO1","created":1797304044,
                        "status":"0","suppliers":["物产"]},
                "part":"门下装饰板","supplier_seqs":{"物产":1},
                "pdf_sources":[{"id":"101","outbound":"PDO1","board":"RLN1",
                                "supplier":"574452",
                                "name":"物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf"}]
              }]
            }"#,
        )
        .unwrap();
        let root = temp_paper_root("sha-printed");
        let name = "物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let rel = "2026-12/物产-门下装饰板-第1序-看板RLN1-出库单PDO1.pdf";
        let path = root.join(rel);
        let bytes = sample_pdf("same");
        std::fs::write(&path, &bytes).unwrap();
        let old_time = std::fs::metadata(&path).unwrap().modified().unwrap();
        let sha = STANDARD.encode(Sha256::digest(&bytes));
        // 同一内容被重写：mtime 变化，状态仍记旧时间，但内容指纹一致。
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old_time + std::time::Duration::from_secs(60))
            .unwrap();
        let state = super::PrintState {
            version: 1,
            files: [(
                name.to_string(),
                super::PrintMark {
                    mtime: old_time
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as i64,
                    size: bytes.len() as u64,
                    printed_at: 123,
                    sha256: sha,
                    ..Default::default()
                },
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let route = Subscription::default();
        let index = std::collections::BTreeMap::new();
        let packed = std::collections::BTreeMap::new();
        let plan = super::PlanContext {
            t: 1797305000,
            apply_shift: false,
            print_state: Some(&state),
            index: &index,
            root: &root,
            packed: &packed,
        };
        let skipped = select_pending_items(&report, &route, &plan, SelectMode::Unprinted).await;
        assert!(skipped.is_empty(), "同一内容只改时间仍算已打印");
        std::fs::write(&path, sample_pdf("fresh")).unwrap();
        let changed = select_pending_items(&report, &route, &plan, SelectMode::Unprinted).await;
        assert_eq!(changed.len(), 1, "内容变了仍按新版本进包");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sequence_chunks_keep_whole_sequences_and_mark_ends() {
        let parts = vec![
            "第 1 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9493J16 右前雾灯装饰罩总成｜1 个需求位\n1. 1P06 · B-1 · 14 EA · 第 1 序".to_string(),
            "第 2 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9494J16 左前雾灯装饰罩总成｜1 个需求位\n1. 1P06 · B-2 · 14 EA · 第 2 序".to_string(),
            "第 3 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9493K34 右前雾灯装饰罩总成｜1 个需求位\n1. 1P06 · B-3 · 9 EA · 第 3 序".to_string(),
        ];
        let chunks = sequence_chunks(&parts, 60);
        assert!(chunks.len() > 1);
        assert!(chunks[0].starts_with("第 1/"));
        assert!(chunks.last().unwrap().ends_with("共 3 序"));
        for p in &parts {
            assert!(chunks.iter().any(|c| c.contains(p.as_str())));
        }
    }
}
