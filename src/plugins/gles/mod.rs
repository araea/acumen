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
    /// 打印份数（1–5）：合并时每份纸单的页连续排几遍。
    /// 2 时打印包是左后、左后、右后、右后，现场按部位分好直接订。
    print_copies: i64,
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
            print_copies: 1,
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
    // 待生成、待发送的打印包：包名 → 任务。同一批纸单只生成一次，
    // 多个接收人拿到同一份内容时复用同一个文件。
    #[serde(default)]
    packs: BTreeMap<String, PackJob>,
}

/// 一个打印包的任务。`items` 在文本推送成功时固定下来，之后只等每份纸单
/// 落盘；纸单永远取不到时，超过 `deadline` 就用已经落盘的那些生成，
/// 不会让整包无限等下去。
#[derive(Clone, Default, Deserialize, Serialize)]
struct PackJob {
    name: String,
    /// 这一批最早一张单的出单时间（Unix 秒）。App 用它作为 cv81 记录的下界。
    created: i64,
    /// 入队时的打印份数；0 表示旧版任务，生成时按当前配置补上。
    #[serde(default)]
    copies: u32,
    #[serde(default)]
    items: Vec<PackItem>,
    /// 已经合并出的页数；0 表示还没生成。
    #[serde(default)]
    pages: u32,
    /// 已经生成的文件大小与 mtime（毫秒），重启后据此复用，不必再合并一遍。
    #[serde(default)]
    size: u64,
    #[serde(default)]
    mtime_ms: i64,
    /// 是否已经生成文件。
    #[serde(default)]
    built: bool,
    /// 是否还要发到微信。生成时读配置，发送失败一直退避重试。
    #[serde(default)]
    send: bool,
    #[serde(default)]
    next: i64,
    #[serde(default)]
    tries: u32,
    /// 等纸单落盘的最晚时刻；过了就用已落盘的部分生成（少于两份则放弃）。
    #[serde(default)]
    deadline: i64,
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
        let mut next = BTreeMap::new();
        for route in &routes {
            let key = route.key();
            let mut state = registry
                .routes
                .remove(&key)
                .or_else(|| {
                    let target = route.target.clone();
                    let found = registry
                        .routes
                        .iter()
                        .find(|(_, state)| state.target == target)
                        .map(|(key, _)| key.clone())?;
                    registry.routes.remove(&found)
                })
                .unwrap_or_else(|| Delivery::fresh(&route.target, &c.site_url));
            if state.paused && route.enabled {
                state.since = now();
            }
            state.paused = !route.enabled;
            state.shift = route.shift;
            state.target = route.target.clone();
            state.site = c.site_url.clone();
            next.insert(key, state);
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
    /// `cv81`（数据库核对）或 `manual`（用户手动标记）。
    source: String,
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
/// 等这一批纸单全部落盘的最长时间。纸单正常几秒到几分钟；超过就用已经
/// 落盘的部分生成，不让一份永远渲染不出来的单拖住整包。
const PACK_WAIT: i64 = 15 * 60;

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

async fn tick(ctx: &Context, c: &Config) -> Result<()> {
    // 纸单是后台任务：取件慢、微信拒收都不能挡住下一条新单的文本。
    let mut routes = c.all_routes();
    ensure_state(c, &routes).await?;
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
        // 文字已经出去（或回执不明确但按已发处理）才排打印包。纸单本身由
        // watch_pdfs 排队，打印包在这里只记「这一批有哪些纸单」，等它们落盘。
        if c.pdf_attachments
            && c.print_pack
            && matches!(outcome, wechat::Sent::Accepted | wechat::Sent::Uncertain)
        {
            update_if(&key, |s| {
                let changed = enqueue_packs(s, &events, c.print_pack_push, copies(c), t);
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
                || (c.print_pack && s.packs.values().any(|p| p.next <= t))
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
        if c.print_pack {
            match drain_packs(c, route).await {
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

/// 把这一批新单记成一个打印包任务。只有两份以上才值得合并：一份纸单
/// 本来就是一个文件，再包一层只会多一条重复的文件消息。
///
/// `copies` 是打印份数，会写进任务与文件名：改成 2 份就是另一个包，
/// 不会被旧包的文件名与出纸记录混在一起。
fn enqueue_packs(state: &mut Delivery, events: &[Event], push: bool, copies: u32, t: i64) -> bool {
    let mut items: Vec<PackItem> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    for event in events {
        for paper in event_papers(event) {
            if !used.insert(paper.pdf.id.clone()) {
                continue;
            }
            items.push(PackItem {
                id: paper.pdf.id,
                name: paper.name,
                path: paper.rel,
                kind: event.kind.clone(),
                supplier: event.meta.supplier.clone(),
                suppliers: event.meta.suppliers.clone(),
                part: event.meta.part.clone(),
                seq: event.meta.seq,
                board: event.meta.board.clone(),
                outbound: if paper.pdf.outbound.trim().is_empty() {
                    event.meta.outbound.clone()
                } else {
                    paper.pdf.outbound.clone()
                },
                direction: event.meta.direction.clone(),
                summary: paper.summary,
                created: event.created,
                event: event.key.clone(),
                digest: event.digest.clone(),
                mtime: 0,
                size: 0,
            });
        }
    }
    if items.len() < 2 {
        return false;
    }
    let created = events
        .iter()
        .map(|event| event.created)
        .filter(|created| *created > 0)
        .min()
        .unwrap_or(t);
    let name = pack_name(created, &items, copies);
    // 旧任务已经发完会从表里删掉；这里只保留最近一周的，防止卡死的任务一直攒着。
    let before = state.packs.len();
    state.packs.retain(|_, job| job.created >= t - PDF_KEEP);
    let mut changed = state.packs.len() != before;
    if let Some(job) = state.packs.get_mut(&name) {
        // 同一任务再次入队时保留已经量好的 mtime/size；否则会把已生成包的清单
        // 覆盖成 0，App 会把整包误判成「源文件已更新」。
        let mut items = items;
        for item in &mut items {
            if let Some(old) = job.items.iter().find(|old| old.id == item.id) {
                item.mtime = old.mtime;
                item.size = old.size;
            }
        }
        if job.items != items {
            job.items = items;
            changed = true;
        }
        if job.send != push {
            job.send = push;
            changed = true;
        }
        if job.copies != copies {
            job.copies = copies;
            changed = true;
        }
        return changed;
    }
    state.packs.insert(
        name.clone(),
        PackJob {
            name,
            created,
            copies,
            items,
            send: push,
            deadline: t + PACK_WAIT,
            ..Default::default()
        },
    );
    true
}

/// 打印包文件名：出单时刻 + 份数 + 内容指纹。同一内容重推时名字不变，
/// 内容变了（指纹不同）就是另一个包，不会被旧出纸记录误认成已打印。
fn pack_name(created: i64, items: &[PackItem], copies: u32) -> String {
    let stamp = chrono::DateTime::from_timestamp(created, 0)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch"))
        .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).expect("东八区"))
        .format("%Y%m%d-%H%M")
        .to_string();
    let mut key = format!("copies:{copies}\n");
    for item in items {
        key.push_str(&item.name);
        key.push('|');
        key.push_str(&item.digest);
        key.push('|');
        key.push_str(&item.id);
        key.push('\n');
    }
    let hash = format!("{:x}", md5::compute(key.as_bytes()));
    // 份数写进名字：现场看文件名就知道一包里每份排了几份。
    let copies = if copies > 1 {
        format!("×{copies}")
    } else {
        String::new()
    };
    format!(
        "知微打印包-{stamp}-{}份{copies}-{}.pdf",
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
    write_paper_file(&target, &bytes).await?;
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

/// 把这一批已经落盘的纸单合成一份打印包，写到共享目录并更新只读索引。
///
/// 纸单文件本身仍然各留一份：微信里能单独找、App 里能单独补打；打印包只是
/// 给「一次出很多张」准备的快捷方式。合成失败不删除任何原版纸单。
async fn drain_packs(c: &Config, route: &Subscription) -> Result<usize> {
    if !c.print_pack {
        return Ok(0);
    }
    let key = route.key();
    let due: Vec<String> = peek(&key, |s| {
        let t = now();
        let mut due: Vec<(i64, String)> = s
            .packs
            .iter()
            .filter(|(_, job)| job.next <= t)
            .map(|(name, job)| (job.created, name.clone()))
            .collect();
        due.sort();
        due.truncate(1);
        due.into_iter().map(|(_, name)| name).collect()
    })
    .await?;
    let mut done = 0;
    for name in due {
        let Some(job) = peek(&key, |s| s.packs.get(&name).cloned()).await? else {
            continue;
        };
        let file = pack_dir().join(&job.name);
        let mut job = job;
        if !job.built || !pack_file_ok(&file).await {
            match build_pack(&key, &mut job, copies(c)).await {
                Ok(PackBuild::Built) => {}
                Ok(PackBuild::Waiting) => {
                    // 正在等还没落盘的纸单，下一轮再看。
                    done += 1;
                    continue;
                }
                Ok(PackBuild::Abandoned) => {
                    // 可用纸单不足两份，任务已经在 build_pack 里收掉。
                    done += 1;
                    continue;
                }
                Err(error) => {
                    let tries = job.tries.saturating_add(1);
                    let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
                    crate::warn!(
                        target: "Plugin/GLES",
                        "{} 打印包生成失败（第 {tries} 次）：{error}",
                        route.label()
                    );
                    if tries >= 6 {
                        update(&key, |s| {
                            s.packs.remove(&name);
                        })
                        .await?;
                    } else {
                        update(&key, |s| {
                            if let Some(job) = s.packs.get_mut(&name) {
                                job.tries = tries;
                                job.next = now() + delay;
                            }
                        })
                        .await?;
                    }
                    done += 1;
                    continue;
                }
            }
        }
        // 合并期间状态可能被新一轮收账改写；任务已经不在了就别再写索引或发送。
        if !peek(&key, |s| s.packs.contains_key(&name)).await? {
            done += 1;
            continue;
        }
        // 索引是 App 认出「这个包里有哪几份、各自是哪一版」的唯一凭据。
        // 写不进去就先不发送，等下一轮重试；包文件留着，App 仍可手工打开。
        let entry = paper_index::PackEntry {
            path: format!("打印包/{}", job.name),
            created: job.created,
            pages: job.pages,
            copies: job.copies.max(1),
            items: job
                .items
                .iter()
                .map(|item| paper_index::PackItemEntry {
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
        if let Err(error) = paper_index::remember_pack(&paper_root(), &job.name, entry).await {
            let tries = job.tries.saturating_add(1);
            let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
            crate::warn!(
                target: "Plugin/GLES",
                "{} 打印包索引写入失败（第 {tries} 次）：{error}",
                route.label()
            );
            update(&key, |s| {
                if let Some(job) = s.packs.get_mut(&name) {
                    job.tries = tries;
                    job.next = now() + delay;
                }
            })
            .await?;
            done += 1;
            continue;
        }
        if !route.shift.active(now()) {
            break;
        }
        if job.send
            && c.print_pack_push
            && job
                .items
                .iter()
                .all(|item| route.shift.active(item.created))
        {
            let bytes = match tokio::fs::read(&file).await {
                Ok(bytes) => bytes,
                Err(error) => {
                    let tries = job.tries.saturating_add(1);
                    let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
                    crate::warn!(
                        target: "Plugin/GLES",
                        "{} 打印包读不回来（第 {tries} 次）：{error}",
                        route.label()
                    );
                    update(&key, |s| {
                        if let Some(job) = s.packs.get_mut(&name) {
                            job.tries = tries;
                            job.next = now() + delay;
                        }
                    })
                    .await?;
                    done += 1;
                    continue;
                }
            };
            let sender = match wechat::Route::resolve(&route.target) {
                Ok(sender) => sender,
                Err(error) => {
                    let tries = job.tries.saturating_add(1);
                    let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
                    crate::warn!(
                        target: "Plugin/GLES",
                        "{} 打印包 {error}，{delay} 秒后再试",
                        route.label()
                    );
                    update(&key, |s| {
                        if let Some(job) = s.packs.get_mut(&name) {
                            job.tries = tries;
                            job.next = now() + delay;
                        }
                    })
                    .await?;
                    done += 1;
                    continue;
                }
            };
            if let Err(error) = sender.send_file(bytes, &job.name).await {
                let tries = job.tries.saturating_add(1);
                let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
                crate::warn!(
                    target: "Plugin/GLES",
                    "{} 打印包未发出（{error}），{delay} 秒后再试",
                    route.label()
                );
                update(&key, |s| {
                    if let Some(job) = s.packs.get_mut(&name) {
                        job.tries = tries;
                        job.next = now() + delay;
                    }
                })
                .await?;
                done += 1;
                continue;
            }
        }
        // 发完（或配置只留给 App）就从队列里移除；包文件和索引继续留着。
        update(&key, |s| {
            s.packs.remove(&name);
        })
        .await?;
        done += 1;
    }
    Ok(done)
}

enum PackBuild {
    Built,
    Waiting,
    Abandoned,
}

/// 生成一份打印包。`Waiting` 表示还在等纸单落盘，`Abandoned` 表示可用纸单
/// 不足两份、任务已收掉，调用方都不该继续写索引或发送。
async fn build_pack(key: &str, job: &mut PackJob, copies: u32) -> Result<PackBuild> {
    let t = now();
    // 旧任务没记份数（升级前入队），按当前配置补上；已建好的包不会进这里。
    let copies = if job.copies == 0 { copies } else { job.copies };
    job.copies = copies;
    let mut ready: Vec<(PackItem, Vec<u8>, i64, u64)> = Vec::new();
    let mut missing = 0usize;
    let mut total_bytes = 0u64;
    for item in &job.items {
        let Some((stored, bytes)) = resolve_pack_item(key, item).await? else {
            missing += 1;
            continue;
        };
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        ensure!(
            total_bytes <= 64 * 1024 * 1024,
            "这一批纸单总量太大，无法合并"
        );
        ready.push((item.clone(), bytes, stored.0, stored.1));
    }
    if ready.len() < 2 {
        if missing > 0 && t < job.deadline {
            update(key, |s| {
                if let Some(job) = s.packs.get_mut(&job.name) {
                    job.next = now() + 15;
                }
            })
            .await?;
            return Ok(PackBuild::Waiting);
        }
        update(key, |s| {
            s.packs.remove(&job.name);
        })
        .await?;
        crate::warn!(
            target: "Plugin/GLES",
            "打印包 {} 只有 {} 份纸单可用，放弃合并",
            job.name,
            ready.len()
        );
        return Ok(PackBuild::Abandoned);
    }
    // 等到截止时刻再用已落盘的部分；没到截止就多等一会儿，包里尽量齐全。
    if missing > 0 && t < job.deadline {
        update(key, |s| {
            if let Some(job) = s.packs.get_mut(&job.name) {
                job.next = now() + 15;
            }
        })
        .await?;
        return Ok(PackBuild::Waiting);
    }
    let ready_meta: Vec<(PackItem, i64, u64)> = ready
        .iter()
        .map(|(item, _, mtime, size)| (item.clone(), *mtime, *size))
        .collect();
    let ready_count = ready_meta.len();
    if missing > 0 {
        // 截止后只把真正进了包的那些写进清单；没等到的纸单仍留在原版队列，
        // 不让 App 对着一个包里根本没有的成员做核对。
        let included: HashSet<&str> = ready_meta
            .iter()
            .map(|(item, _, _)| item.id.as_str())
            .collect();
        job.items.retain(|item| included.contains(item.id.as_str()));
        crate::warn!(
            target: "Plugin/GLES",
            "打印包 {} 有 {missing} 份纸单在截止前没落盘，先合已到的 {ready_count} 份",
            job.name
        );
    }
    let inputs: Vec<Vec<u8>> = ready.into_iter().map(|(_, bytes, _, _)| bytes).collect();
    let merged = tokio::task::spawn_blocking(move || merge::merge(inputs, copies))
        .await
        .map_err(|error| anyhow!("打印包合并被中断：{error}"))??;
    let file = pack_dir().join(&job.name);
    let pages = merged.pages;
    write_pack_file(file.clone(), merged.bytes).await?;
    let metadata = tokio::fs::metadata(&file)
        .await
        .map_err(|error| anyhow!("打印包落盘后读不到：{error}"))?;
    let mtime_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_else(now_ms);
    for (item, mtime, size) in &ready_meta {
        if let Some(target) = job.items.iter_mut().find(|target| target.id == item.id) {
            target.mtime = *mtime;
            target.size = *size;
        }
    }
    job.pages = pages as u32;
    job.size = metadata.len();
    job.mtime_ms = mtime_ms;
    job.built = true;
    job.next = 0;
    let snapshot = job.clone();
    update(key, |s| {
        if let Some(target) = s.packs.get_mut(&snapshot.name) {
            *target = snapshot.clone();
        }
    })
    .await?;
    crate::info!(
        target: "Plugin/GLES",
        "打印包已生成：{}（{} 份 · 每份 {} 份 · {} 页 · {} KB）",
        job.name,
        ready_count,
        copies,
        pages,
        metadata.len() / 1024
    );
    Ok(PackBuild::Built)
}

/// 找一份打印包成员对应的磁盘文件。返回 `(mtime_ms, size)` 与内容。
async fn resolve_pack_item(key: &str, item: &PackItem) -> Result<Option<((i64, u64), Vec<u8>)>> {
    let rel = if item.path.is_empty() {
        return Ok(None);
    } else {
        item.path.clone()
    };
    let path = paper_root().join(&rel);
    // 账本里有这一版、且磁盘完整：直接用。
    let stored = peek(key, |s| s.files.get(&item.name).cloned()).await?;
    if let Some(stored) = stored {
        let same = stored.id.is_empty() || stored.id == item.id;
        let digest_ok =
            item.digest.is_empty() || stored.digest.is_empty() || stored.digest == item.digest;
        if same && digest_ok && pdf_is_complete(&path).await {
            return read_pack_member(&path).await;
        }
        // 同名文件已经被新版本覆盖：不要拿新内容冒充旧包。
        return Ok(None);
    }
    // 账本没有时看队列：同一指纹的文件可能已经先落盘、只是微信还没接受。
    // 这种情况不必等微信恢复，包可以先合出来；指纹变了才继续等新版本。
    if let Some(pending) = peek(key, |s| s.pdfs.get(&item.id).cloned()).await? {
        let same_digest =
            item.digest.is_empty() || pending.digest.is_empty() || pending.digest == item.digest;
        if !same_digest || !pdf_is_complete(&path).await {
            return Ok(None);
        }
    }
    // 升级/账本重建后仍可从磁盘恢复。
    if pdf_is_complete(&path).await {
        return read_pack_member(&path).await;
    }
    Ok(None)
}

/// 读一份包成员，并用读完后的 stat 校验大小；文件在读写之间被原子替换时
/// 宁可下一轮重试，也不把新内容配上旧 mtime 写进清单。
async fn read_pack_member(path: &Path) -> Result<Option<((i64, u64), Vec<u8>)>> {
    let Ok(bytes) = tokio::fs::read(path).await else {
        return Ok(None);
    };
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return Ok(None);
    };
    if metadata.len() != bytes.len() as u64 || !bytes.starts_with(b"%PDF-") {
        return Ok(None);
    }
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_else(now_ms);
    Ok(Some(((mtime, metadata.len()), bytes)))
}

async fn write_pack_file(path: PathBuf, bytes: Vec<u8>) -> Result<()> {
    ensure!(bytes.starts_with(b"%PDF-"), "打印包不是 PDF");
    ensure!(
        bytes.len() >= 1024 && bytes.windows(5).any(|window| window == b"%%EOF"),
        "打印包不完整"
    );
    tokio::task::spawn_blocking(move || crate::storage::write_atomic_public(&path, &bytes))
        .await
        .map_err(|error| anyhow!("打印包写盘被中断：{error}"))?
        .map_err(|error| anyhow!("打印包写盘失败（{}）：{error}", pack_dir().display()))?;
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
    let url = base(&c.site_url)?.join(&format!("api/pdf/{id}"))?;
    let response = HTTP
        .as_ref()
        .map_err(|_| anyhow!("HTTPS 客户端未就绪"))?
        .post(url)
        .bearer_auth(&c.access_token)
        .header(reqwest::header::CONTENT_LENGTH, "0")
        .body(Vec::new())
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| anyhow!("站点连接失败：{e}"))?;
    let status = response.status();
    ensure!(status.is_success(), "站点 HTTP {}", status.as_u16());
    let bytes = response
        .bytes()
        .await
        .map_err(|e| anyhow!("PDF 读取失败：{e}"))?;
    ensure!(bytes.starts_with(b"%PDF-"), "站点返回的不是 PDF");
    ensure!(
        bytes.len() >= 128 && bytes.windows(5).any(|window| window == b"%%EOF"),
        "站点返回的 PDF 不完整"
    );
    Ok(bytes.to_vec())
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
            if mark.mtime != item.mtime || mark.size != item.size || mark.printed_at <= 0 {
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
const CLEAN_EVERY: i64 = 6 * 3600;

async fn maybe_cleanup(c: &Config) {
    // 即使关闭了自动清理，也把当前保留天数写进索引，手机 App 才能提示真实策略。
    if let Err(error) = paper_index::remember_keep_days(&paper_root(), c.pdf_keep_days).await {
        crate::warn!(target: "Plugin/GLES", "写纸单保留天数失败：{error}");
    }
    if c.pdf_keep_days <= 0 {
        return;
    }
    let t = now();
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
        let mut is_status = status.is_some();
        let mut summary_arg = summary.as_ref().map(|cmd| extract_text_arg(&cmd.args));
        // 中文输入法常把 `!排序统计` 打成 `！排序统计`；配置里的前缀只认半角时，
        // 指令会一声不响地掉进流水线。这里补一条同形的全角前缀，只认整词。
        if summary_arg.is_none() && !is_status {
            if let Some(arg) = loose_command(&ctx, "排序统计") {
                summary_arg = Some(arg);
            } else if loose_command(&ctx, "排序状态").is_some() {
                is_status = true;
            }
        }
        if summary_arg.is_none() && !is_status && claim.is_none() {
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
        Delivery, Event, Handoff, Inbox, Meta, PDF_KEEP, Pdf, Seen, Status, StoredPdf,
        Subscription, awaiting_summary, card, enqueue_packs, loose_arg, new_order_summary,
        order_type, paper_name, paper_rel_path, paper_summary, sequence_chunks, should_push,
        status_text, watch_pdfs,
    };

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

    #[test]
    fn a_pushed_batch_becomes_one_print_pack() {
        let event = Event {
            key: "id:batch".into(),
            created: 1796894843,
            kind: "board".into(),
            ready: true,
            digest: "d1".into(),
            rev: 2,
            sequences: vec!["第 12 序｜美辰 · 雾灯".into()],
            pdfs: vec![
                Pdf {
                    id: "1".into(),
                    name: "美辰-雾灯-第12序-看板RLN1-出库单PDO1.pdf".into(),
                    outbound: "PDO1".into(),
                },
                Pdf {
                    id: "2".into(),
                    name: "物产-看板件配送单-6608-RLN2.pdf".into(),
                    outbound: "PDO2".into(),
                },
            ],
            meta: Meta {
                suppliers: vec!["美辰".into(), "物产".into()],
                part: "雾灯".into(),
                seq: Some(12),
                board: "RLN1".into(),
                outbound: "PDO1".into(),
                ..Default::default()
            },
        };
        let mut state = Delivery::default();
        assert!(enqueue_packs(&mut state, std::slice::from_ref(&event), true, 2, 1000));
        let job = state.packs.values().next().expect("打印包任务");
        assert_eq!(job.items.len(), 2);
        assert!(job.name.starts_with("知微打印包-"));
        assert!(job.name.contains("×2"), "份数要写进文件名：{}", job.name);
        assert!(job.name.ends_with(".pdf"));
        assert!(job.send);
        assert_eq!(job.created, 1796894843);
        assert_eq!(job.copies, 2);
        // 同一批事实再进来时只更新已有任务，不会生成第二个包；已经量好的
        // mtime/size 不能被新入队时的 0 覆盖。
        {
            let job = state.packs.values_mut().next().unwrap();
            job.items[0].mtime = 111;
            job.items[0].size = 222;
        }
        assert!(!enqueue_packs(&mut state, &[event], true, 2, 1001));
        assert_eq!(state.packs.len(), 1);
        let job = state.packs.values().next().unwrap();
        assert_eq!(job.items[0].mtime, 111);
        assert_eq!(job.items[0].size, 222);
        // 单份纸单不值得再包一层。
        let single = Event {
            key: "id:one".into(),
            created: 1796894900,
            kind: "board".into(),
            ready: true,
            digest: "d2".into(),
            rev: 2,
            sequences: Vec::new(),
            pdfs: vec![Pdf {
                id: "3".into(),
                name: "美辰-雾灯-第1序-看板RLN3-出库单PDO3.pdf".into(),
                outbound: "PDO3".into(),
            }],
            meta: Meta::default(),
        };
        assert!(!enqueue_packs(&mut state, &[single], true, 2, 1002));
        assert_eq!(state.packs.len(), 1);
    }

    #[test]
    fn a_copies_change_is_another_pack() {
        let event = Event {
            key: "id:copies".into(),
            created: 1796894843,
            kind: "board".into(),
            ready: true,
            digest: "d3".into(),
            rev: 2,
            sequences: vec!["第 1 序｜美辰 · 雾灯".into()],
            pdfs: vec![
                Pdf {
                    id: "1".into(),
                    name: "美辰-雾灯-第1序-看板RLN1-出库单PDO1.pdf".into(),
                    outbound: "PDO1".into(),
                },
                Pdf {
                    id: "2".into(),
                    name: "美辰-雾灯-第2序-看板RLN2-出库单PDO2.pdf".into(),
                    outbound: "PDO2".into(),
                },
            ],
            meta: Meta::default(),
        };
        let mut state = Delivery::default();
        assert!(enqueue_packs(
            &mut state,
            std::slice::from_ref(&event),
            true,
            1,
            1000
        ));
        // 份数改成 2 是另一个包：页数变了，出纸记录不能沿用旧包名。
        assert!(enqueue_packs(
            &mut state,
            std::slice::from_ref(&event),
            true,
            2,
            1001
        ));
        assert_eq!(state.packs.len(), 2);
        assert_eq!(
            state.packs.values().filter(|job| job.copies == 2).count(),
            1,
            "只多出 2 份那一个包"
        );
        assert!(state.packs.keys().any(|name| name.contains("×2")));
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
