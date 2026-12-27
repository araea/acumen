use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subscriptions: Vec<Group>,
    pub site_url: String,
    /// 远天排序台机器人只读令牌（Bearer）。站点 /api/inbox、/api/pdf 与架位速查都要求鉴权。
    pub access_token: String,
    pub reminders_enabled: bool,
    pub shift_report_enabled: bool,
    pub period_report_enabled: bool,
    pub period_times: Vec<String>,
    pub report_gap_minutes: i64,
    pub pdf_attachments: bool,
    pub pdf_keep_days: i64,
    pub print_pack: bool,
    pub print_pack_push: bool,
    pub print_copies: i64,
    /// 单页排序单自动两份：排序单 PDF 只有 1 页时自动补到至少 2 份。
    pub print_single_page_two: bool,
    pub print_pack_delay: i64,
    pub phone_notifications: bool,
    pub push_format: String,
    pub report_format: String,
    pub summary_image: bool,
    pub summary_theme: String,
    pub summary_scale: f64,
    pub command_scope: String,
    /// 收件箱轮询间隔（秒）。
    pub poll_seconds: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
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
            print_single_page_two: true,
            print_pack_delay: 15,
            phone_notifications: false,
            push_format: "image".into(),
            report_format: "image".into(),
            summary_image: true,
            summary_theme: "auto".into(),
            summary_scale: 2.5,
            command_scope: "any".into(),
            poll_seconds: 10,
        }
    }
}

impl Config {
    pub fn from_value(value: &Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_else(|error| {
            eprintln!("[gles] config parse failed, using defaults: {error}");
            Self::default()
        })
    }

    pub fn groups(&self) -> Vec<Group> {
        let mut groups = self.subscriptions.clone();
        for group in &mut groups {
            group.normalize();
        }
        groups
    }

    pub fn all_routes(&self) -> Vec<Subscription> {
        self.groups().iter().flat_map(Group::routes).collect()
    }

    pub fn routes(&self) -> Vec<Subscription> {
        self.all_routes()
            .into_iter()
            .filter(|route| route.enabled)
            .collect()
    }

    pub fn platform_hint(&self) -> Option<String> {
        self.all_targets().iter().find_map(|target| {
            acumen_sdk::Target::parse(target.trim(), "", "group")
                .ok()
                .map(|parsed| parsed.platform)
        })
    }

    pub fn all_targets(&self) -> Vec<String> {
        let mut out = Vec::new();
        for route in self.routes() {
            if !route.target.is_empty() && !out.iter().any(|t| t == &route.target) {
                out.push(route.target);
            }
        }
        out
    }

    pub fn commands_anywhere(&self) -> bool {
        !matches!(self.command_scope.trim(), "routes" | "targets" | "only")
    }

    pub fn token(&self) -> &str {
        self.access_token.trim()
    }

    pub fn has_token(&self) -> bool {
        !self.token().is_empty()
    }

    pub fn copies(&self) -> u32 {
        u32::try_from(self.print_copies)
            .ok()
            .filter(|copies| (1..=crate::merge_pdf::MAX_COPIES).contains(copies))
            .unwrap_or(1)
    }

    pub fn check(&self) -> Result<(), String> {
        let mut seen = HashSet::new();
        for group in self.groups() {
            if !group.rule.target.is_empty() {
                return Err("订阅组不再支持组级 target，请把目标写到每位接收人".into());
            }
            if group.recipients.is_empty() {
                return Err("每组至少选择一个接收人".into());
            }
            for recipient in group.recipients {
                if !crate::directory::target_ok(&recipient.target) {
                    return Err(format!(
                        "不能推送到「{}」，请填写显式目标，例如 wechat:group:… 或 wechat:private:…",
                        recipient.target
                    ));
                }
                if !seen.insert(recipient.target.clone()) {
                    return Err(format!(
                        "会话「{}」已在另一条推送中，请勿重复添加",
                        recipient.target
                    ));
                }
            }
            let route = group.rule;
            for kind in &route.kinds {
                if !matches!(kind.as_str(), "board" | "delivery") {
                    return Err(format!(
                        "未知的推送类型「{kind}」：可用 board（排序单）或 delivery（配送单）"
                    ));
                }
            }
        }
        if !(0..=3650).contains(&self.pdf_keep_days) {
            return Err("纸单保留天数须在 0 到 3650 之间（0 = 不自动清理）".into());
        }
        if !(1..=i64::from(crate::merge_pdf::MAX_COPIES)).contains(&self.print_copies) {
            return Err(format!(
                "打印份数须在 1 到 {} 之间",
                crate::merge_pdf::MAX_COPIES
            ));
        }
        if !(0..=600).contains(&self.print_pack_delay) {
            return Err("打印包归拢等待须在 0 到 600 秒之间".into());
        }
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
            if !matches!(value.trim(), "" | "image" | "text" | "both") {
                return Err(format!("{path} 只能是 image、text 或 both"));
            }
        }
        if !matches!(self.summary_theme.trim(), "auto" | "light" | "dark") {
            return Err("summary_theme 只能是 auto、light 或 dark".into());
        }
        base_url(&self.site_url)
            .map_err(|_| "站点须为 HTTPS 地址，不含账号、查询串或片段".to_owned())?;
        if !self.token().is_empty()
            && self
                .token()
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || !ch.is_ascii())
        {
            return Err("只读令牌格式无效：应为站点 api_token 原文，不含空格或换行".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Recipient {
    pub target: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub print_pack: Option<bool>,
}

fn yes() -> bool {
    true
}

impl Default for Recipient {
    fn default() -> Self {
        Self {
            target: String::new(),
            name: String::new(),
            enabled: true,
            print_pack: None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Group {
    #[serde(default)]
    pub recipients: Vec<Recipient>,
    #[serde(flatten)]
    pub rule: Subscription,
}

impl Group {
    pub fn normalize(&mut self) {
        self.rule.normalize();
        for member in &mut self.recipients {
            member.target = member.target.trim().to_owned();
            member.name = member.name.trim().to_owned();
        }
    }

    pub fn routes(&self) -> impl Iterator<Item = Subscription> + '_ {
        self.recipients.iter().map(|member| Subscription {
            target: member.target.clone(),
            name: member.name.clone(),
            enabled: self.rule.enabled && member.enabled,
            print_pack: member.print_pack.unwrap_or(self.rule.print_pack),
            ..self.rule.clone()
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Shift {
    #[default]
    All,
    Day,
    Night,
}

impl Shift {
    pub fn window(at: i64) -> i64 {
        (at.saturating_add(3600)).div_euclid(43200)
    }

    pub fn active(self, at: i64) -> bool {
        match self {
            Self::All => true,
            Self::Day => Self::window(at).rem_euclid(2) == 0,
            Self::Night => Self::window(at).rem_euclid(2) == 1,
        }
    }

    pub fn accepts(self, created: i64, at: i64) -> bool {
        self == Self::All || (self.active(at) && Self::window(created) == Self::window(at))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subscription {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub shift: Shift,
    pub name: String,
    pub suppliers: Vec<String>,
    pub parts: Vec<String>,
    pub kinds: Vec<String>,
    pub enabled: bool,
    pub reminders: bool,
    pub shift_report: bool,
    pub period_report: bool,
    pub format: String,
    pub theme: String,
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
    pub fn normalize(&mut self) {
        self.target = self.target.trim().to_string();
        self.name = self.name.trim().to_string();
        self.suppliers = clean_list(&self.suppliers);
        self.parts = clean_list(&self.parts);
        self.kinds = clean_list(&self.kinds);
        self.format = normalize_format(&self.format);
        self.theme = normalize_theme(&self.theme);
    }

    pub fn format_for(&self, global: &str) -> crate::report::Format {
        let own = self.format.trim();
        crate::report::Format::parse(if own.is_empty() { global } else { own })
    }

    pub fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.target,
            self.suppliers.join(","),
            self.parts.join(","),
            self.kinds.join(",")
        )
    }

    pub fn label(&self) -> String {
        if self.name.is_empty() {
            self.target.clone()
        } else {
            self.name.clone()
        }
    }

    pub fn matches(&self, kind: &str, meta: &Meta) -> bool {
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

    pub fn summary_kind(&self) -> Option<&'static str> {
        let wants = |kind| self.kinds.iter().any(|k| kind_matches(k, kind));
        match (wants("board"), wants("delivery")) {
            (true, false) => Some("board"),
            (false, true) => Some("delivery"),
            _ => None,
        }
    }

    pub fn summary_query(&self) -> Vec<(&'static str, String)> {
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

    pub fn summary_scope(&self) -> String {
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

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub supplier: String,
    pub suppliers: Vec<String>,
    pub part: String,
    pub seq: Option<i64>,
    pub board: String,
    pub outbound: String,
    pub direction: String,
    pub vin_start: String,
    pub vin_end: String,
    pub vin_missing: i64,
    pub vin_segments: Vec<Vec<String>>,
}

pub fn clean_list(values: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let value = value.trim();
        if !value.is_empty() && !out.iter().any(|seen| seen == value) {
            out.push(value.to_string());
        }
    }
    out
}

pub fn normalize_format(value: &str) -> String {
    match value.trim() {
        "" => String::new(),
        "text" => "text".into(),
        "both" => "both".into(),
        _ => "image".into(),
    }
}

pub fn normalize_theme(value: &str) -> String {
    match value.trim() {
        "" => String::new(),
        "light" => "light".into(),
        "dark" => "dark".into(),
        _ => "auto".into(),
    }
}

pub fn parse_clock(value: &str) -> Option<u32> {
    let mut parts = value.trim().split(':');
    let hour: u32 = parts.next()?.parse().ok()?;
    let minute: u32 = parts.next()?.parse().ok()?;
    let second: u32 = parts.next().map_or(Some(0), |part| part.parse().ok())?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some(hour * 3600 + minute * 60 + second)
}

pub fn same(left: &str, right: &str) -> bool {
    left.trim() == right.trim()
}

pub fn part_matches(want: &str, part: &str) -> bool {
    let want = want.trim();
    let part = part.trim();
    !want.is_empty()
        && !part.is_empty()
        && (part == want || part.contains(want) || want.contains(part))
}

pub fn kind_matches(want: &str, kind: &str) -> bool {
    let norm = |value: &str| match value.trim().to_ascii_lowercase().as_str() {
        "board" => "board",
        "delivery" => "delivery",
        _ => "",
    };
    let want = norm(want);
    !want.is_empty() && want == norm(kind)
}

pub fn base_url(raw: &str) -> anyhow::Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let allow_http = std::env::var("ACUMEN_ALLOW_PRIVATE_HTTP").ok().as_deref() == Some("1");
    let scheme = if trimmed.starts_with("https://") {
        "https://"
    } else if allow_http && trimmed.starts_with("http://") {
        "http://"
    } else {
        anyhow::bail!("站点地址无效");
    };
    anyhow::ensure!(!trimmed.contains([' ', '?', '#', '@']), "站点地址无效");
    let rest = &trimmed[scheme.len()..];
    anyhow::ensure!(!rest.is_empty() && !rest.starts_with('/'), "站点地址无效");
    Ok(format!("{trimmed}/"))
}

pub fn site_join(cfg: &Config, path: &str) -> anyhow::Result<String> {
    let base = base_url(&cfg.site_url)?;
    Ok(format!("{}{}", base, path.trim_start_matches('/')))
}

pub fn uri_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_validate() {
        let c = Config::default();
        assert!(c.enabled && c.reminders_enabled && c.period_report_enabled);
        assert_eq!(c.period_times, ["07:06"]);
        assert_eq!(c.report_gap_minutes, 3);
        assert_eq!(c.print_copies, 1);
        assert!(c.print_single_page_two);
        assert_eq!(c.print_pack_delay, 15);
        assert_eq!(c.summary_scale, 2.5);
        assert!(c.push_format == "image" && c.report_format == "image");
        assert!(c.check().is_ok());
        assert!(c.access_token.is_empty() && !c.has_token());
    }

    #[test]
    fn token_validation_accepts_site_secret_and_rejects_whitespace() {
        let mut c = Config {
            access_token: "  DqeJRh5t7TdsQK3VoxYhNeYVWOdhVrFcIS-LHloSinU  ".into(),
            ..Default::default()
        };
        assert!(c.check().is_ok());
        assert_eq!(c.token(), "DqeJRh5t7TdsQK3VoxYhNeYVWOdhVrFcIS-LHloSinU");
        assert!(c.has_token());
        c.access_token = "bad token".into();
        assert!(c.check().unwrap_err().contains("只读令牌"));
        c.access_token = "bad
token"
            .into();
        assert!(c.check().is_err());
        c.access_token = "中文令牌".into();
        assert!(c.check().is_err());
    }

    #[test]
    fn groups_expand_recipients_and_member_overrides() {
        let c: Config = serde_json::from_value(serde_json::json!({
            "subscriptions": [
                {"name":"混合组","recipients":[
                    {"target":"wechat:private:wxid_on","name":"默认"},
                    {"target":"wechat:private:wxid_off","name":"只看单","print_pack":false},
                    {"target":"wechat:private:wxid_force","name":"要包","print_pack":true}
                ],"print_pack":true},
                {"name":"只看单组","print_pack":false,"recipients":[
                    {"target":"wechat:private:wxid_follow","name":"跟随"},
                    {"target":"wechat:private:wxid_yes","name":"例外","print_pack":true}
                ]}
            ]
        }))
        .unwrap();
        c.check().unwrap();
        let routes = c.all_routes();
        let find = |t: &str| routes.iter().find(|r| r.target == t).unwrap();
        assert!(find("wechat:private:wxid_on").print_pack);
        assert!(!find("wechat:private:wxid_off").print_pack);
        assert!(find("wechat:private:wxid_force").print_pack);
        assert!(!find("wechat:private:wxid_follow").print_pack);
        assert!(find("wechat:private:wxid_yes").print_pack);
        assert_eq!(
            find("wechat:private:wxid_on").key(),
            "wechat:private:wxid_on|||"
        );
        // 重复接收人拒绝
        let mut bad = c.clone();
        bad.subscriptions[1].recipients.push(Recipient {
            target: "wechat:private:wxid_on".into(),
            enabled: true,
            ..Default::default()
        });
        assert!(bad.check().is_err());
        let mut unsupported = c.clone();
        unsupported.subscriptions[0].rule.kinds = vec!["排序单".into()];
        assert!(unsupported.check().is_err());
    }

    #[test]
    fn filters_and_modes() {
        let route = Subscription {
            suppliers: vec!["美辰".into()],
            parts: vec!["雾灯".into()],
            kinds: vec!["board".into()],
            ..Default::default()
        };
        let meta = Meta {
            supplier: "美辰".into(),
            suppliers: vec!["美辰".into()],
            part: "左雾灯".into(),
            ..Default::default()
        };
        assert!(route.matches("board", &meta));
        assert!(!route.matches("delivery", &meta));
        assert!(route.matches(
            "board",
            &Meta {
                supplier: "物产".into(),
                suppliers: vec!["物产".into(), "美辰".into()],
                part: "雾灯".into(),
                ..Default::default()
            }
        ));
        assert!(!route.matches(
            "board",
            &Meta {
                supplier: "美辰".into(),
                suppliers: vec!["美辰".into()],
                part: "前轮眉前段".into(),
                ..Default::default()
            }
        ));
        let mut summary = Subscription {
            kinds: vec!["delivery".into()],
            ..Default::default()
        };
        assert_eq!(
            summary.summary_query(),
            vec![("kind", "delivery".to_owned())]
        );
        summary.kinds.push("board".into());
        assert!(summary.summary_query().is_empty());
        assert_eq!(
            RouteFormatLike::parse(&route.clone().format_for("image")),
            "image"
        );
    }

    struct RouteFormatLike;
    impl RouteFormatLike {
        fn parse(f: &crate::report::Format) -> &'static str {
            match f {
                crate::report::Format::Image => "image",
                crate::report::Format::Text => "text",
                crate::report::Format::Both => "both",
            }
        }
    }

    #[test]
    fn shift_windows() {
        let morning = 23 * 3600; // UTC 前一天 23:00 = 北京 07:00
        let evening = morning + 43200;
        assert!(Shift::Night.active(morning - 1) && Shift::Day.active(morning));
        assert!(Shift::Day.active(evening - 1) && Shift::Night.active(evening));
        assert!(Shift::Night.accepts(evening, evening + 6 * 3600));
        assert!(!Shift::Day.accepts(morning - 1, morning));
        assert!(!Shift::Night.accepts(evening, evening + 86400));
    }

    #[test]
    fn clock_and_kind_parsing() {
        assert_eq!(parse_clock("07:06"), Some(7 * 3600 + 6 * 60));
        assert_eq!(parse_clock("19:06:30"), Some(19 * 3600 + 6 * 60 + 30));
        assert_eq!(parse_clock("25:00"), None);
        assert_eq!(parse_clock("7:60"), None);
        assert!(kind_matches("board", "board"));
        assert!(kind_matches("delivery", "delivery"));
        assert!(!kind_matches("排序单", "board"));
        assert_eq!(normalize_format("both"), "both");
        assert_eq!(normalize_format("图文"), "image");
        assert_eq!(normalize_theme("dark"), "dark");
        assert_eq!(normalize_theme("夜晚"), "auto");
    }
}
