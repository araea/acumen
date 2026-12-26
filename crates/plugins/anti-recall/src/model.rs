use acumen_sdk::Target;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Cfg {
    pub enabled: bool,
    pub target_raw: Vec<String>,
    pub targets_raw: Vec<String>,
    pub private: bool,
    pub operator_recalls: bool,
    pub self_recalls: bool,
    pub forward_records: bool,
    pub ignore_users: Vec<String>,
    pub retention_minutes: i64,
    pub include_media: bool,
}

/// 全角数字转半角、去引号与常见标签前缀，归一化群号/QQ号便于比对。
pub fn normalize_id(raw: &str) -> String {
    let mut s: String = raw
        .trim()
        .trim_matches(|c: char| {
            c == '"'
                || c == '\''
                || c == '“'
                || c == '”'
                || c == '['
                || c == ']'
                || c == '【'
                || c == '】'
        })
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            _ => c,
        })
        .collect();
    for prefix in ["群号：", "群号:", "QQ号：", "QQ号:", "qq:", "group:"] {
        if s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix) {
            s = s[prefix.len()..].trim().to_string();
        }
    }
    s.trim().to_string()
}

/// 一条配置里可能用逗号、空格、顿号写了多个 ID，拆成干净的条目（保留带 : 或 | 的显式 Target 写法）。
pub fn split_entries(raw: &str) -> Vec<String> {
    let normalized = raw
        .replace('，', ",")
        .replace('、', ",")
        .replace('；', ",")
        .replace(';', ",")
        .replace('\n', ",");
    normalized
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.contains(':') {
                s.trim_matches('"').to_string()
            } else {
                normalize_id(s)
            }
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn cfg_bool(v: &Value, key: &str, default: bool) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn raw_list(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else {
        return Vec::new();
    };
    if let Some(s) = v.as_str() {
        return split_entries(s);
    }
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let s = item
            .as_str()
            .or_else(|| item.get("target").and_then(Value::as_str))
            .or_else(|| item.get("id").and_then(Value::as_str))
            .unwrap_or("");
        for entry in split_entries(s) {
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
    }
    out
}

pub fn is_wechat_platform(platform: &str) -> bool {
    platform.eq_ignore_ascii_case("wechat") || platform.eq_ignore_ascii_case("wx")
}

impl Cfg {
    pub fn from_value(v: &Value) -> Self {
        let mut ignore = raw_list(v.get("ignore_users"));
        for id in raw_list(v.get("exclude_users")) {
            let norm = normalize_id(&id);
            if !ignore.iter().any(|x| normalize_id(x) == norm) {
                ignore.push(if id.contains(':') { id } else { norm });
            }
        }
        let retention = v
            .get("retention_minutes")
            .and_then(Value::as_i64)
            .unwrap_or(120)
            .clamp(1, 1440);
        Self {
            enabled: cfg_bool(v, "enabled", true),
            target_raw: raw_list(v.get("target")),
            targets_raw: raw_list(v.get("targets")),
            private: cfg_bool(v, "private", true),
            operator_recalls: cfg_bool(v, "operator_recalls", true),
            self_recalls: cfg_bool(v, "self_recalls", false),
            forward_records: cfg_bool(v, "forward_records", true),
            ignore_users: ignore,
            retention_minutes: retention,
            include_media: cfg_bool(v, "include_media", true),
        }
    }

    pub fn ignores(&self, id: &str) -> bool {
        let want = normalize_id(id);
        !want.is_empty() && self.ignore_users.iter().any(|x| normalize_id(x) == want)
    }

    /// 解析接收去处：合并 target（V1 写法，字符串或数组）与 targets，去重；
    /// 一条都没写时按 V1 默认去号主自己的私聊（QQ 是与自己的会话，微信用文件传输助手保证可达）。
    pub fn destinations(
        &self,
        source_platform: &str,
        self_id: &str,
        source_login_id: &str,
    ) -> Vec<Target> {
        let default_plat = if source_platform.trim().is_empty() {
            "red"
        } else {
            source_platform.trim()
        };
        let mut out: Vec<Target> = Vec::new();
        for entry in self.target_raw.iter().chain(self.targets_raw.iter()) {
            let e = entry.trim();
            if e.is_empty() {
                continue;
            }
            let parsed = if (e.starts_with("wxid_") || e.starts_with("gh_")) && !e.contains(':') {
                Target::new("wechat", "private", e)
            } else if e.ends_with("@chatroom") && !e.contains(':') {
                Target::new("wechat", "group", e)
            } else {
                Target::parse(e, default_plat, "group")
            };
            if let Ok(mut t) = parsed {
                if t.login_id.is_empty()
                    && t.platform.eq_ignore_ascii_case(default_plat)
                    && !source_login_id.is_empty()
                {
                    t.login_id = source_login_id.to_string();
                }
                if !out.iter().any(|x| x.key() == t.key()) {
                    out.push(t);
                }
            }
        }
        if out.is_empty() && !self_id.is_empty() {
            let plat = if is_wechat_platform(default_plat) {
                "wechat"
            } else {
                default_plat
            };
            let peer = if is_wechat_platform(plat) {
                "filehelper".to_string()
            } else {
                normalize_id(self_id)
            };
            if let Ok(mut t) = Target::private(plat, &peer) {
                if !is_wechat_platform(plat) && !source_login_id.is_empty() {
                    t.login_id = source_login_id.to_string();
                }
                out.push(t);
            }
        }
        out
    }

    /// 目标群或目标私聊本身不作为监控来源，杜绝转存内容再次触发防撤回循环。
    pub fn is_destination_conversation(
        &self,
        platform: &str,
        group: Option<&str>,
        channel_id: &str,
    ) -> bool {
        let bare_ch = strip_private(channel_id);
        for entry in self.target_raw.iter().chain(self.targets_raw.iter()) {
            let e = entry.trim();
            if e.is_empty() {
                continue;
            }
            let t = Target::parse(e, platform, "group").ok();
            if let Some(g) = group {
                let eg = normalize_id(e.strip_prefix("group:").unwrap_or(e));
                if e.starts_with("group:")
                    || (!e.contains("private:") && !e.starts_with("user:") && eg == normalize_id(g))
                {
                    if normalize_id(g) == normalize_id(&eg) {
                        return true;
                    }
                }
                if let Some(t) = &t {
                    if t.kind == "group" && normalize_id(&t.channel_id) == normalize_id(g) {
                        return true;
                    }
                }
            } else if let Some(t) = &t {
                if t.kind == "private" && normalize_id(&t.channel_id) == normalize_id(bare_ch) {
                    return true;
                }
            }
        }
        false
    }
}

pub fn strip_private(id: &str) -> &str {
    let mut s = id.trim();
    while let Some(rest) = s.strip_prefix("private:") {
        s = rest.trim();
    }
    s
}

pub fn value_id(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Kept {
    pub self_id: String,
    pub login_id: String,
    pub platform: String,
    pub message_id: String,
    pub channel_id: String,
    pub group: Option<String>,
    pub group_name: String,
    pub user_id: String,
    pub name: String,
    pub at: i64,
    pub text: String,
    pub segments: Vec<Value>,
    pub manual_self: bool,
}

impl Kept {
    pub fn forward_id(&self) -> Option<String> {
        for seg in &self.segments {
            if seg.get("type").and_then(Value::as_str) == Some("forward") {
                for key in ["id", "res_id", "resId"] {
                    if let Some(v) = seg.pointer(&format!("/data/{key}")) {
                        let s = value_id(v);
                        if !s.is_empty() {
                            return Some(s);
                        }
                    }
                }
            }
        }
        None
    }

    pub fn reply_id(&self) -> Option<String> {
        for seg in &self.segments {
            if matches!(
                seg.get("type").and_then(Value::as_str),
                Some("reply" | "quote")
            ) {
                let id = seg.pointer("/data/id").map(value_id).unwrap_or_default();
                if !id.is_empty() {
                    return Some(id);
                }
            }
        }
        None
    }
}

pub struct CacheEntry {
    pub kept: Kept,
    pub forward: tokio::sync::OnceCell<Option<ForwardData>>,
    pub quote: tokio::sync::OnceCell<Option<QuoteData>>,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct FwdNode {
    pub user_id: String,
    pub name: String,
    pub time: i64,
    pub text: String,
    pub segments: Vec<Value>,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct ForwardData {
    pub nodes: Vec<FwdNode>,
    pub truncated: bool,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct QuoteData {
    pub user_id: String,
    pub name: String,
    pub text: String,
    pub segments: Vec<Value>,
}
