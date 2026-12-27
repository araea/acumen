use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Actor {
    pub user_id: String,
    pub login_id: String,
    pub platform: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub on_behalf_of: Option<String>,
    pub call_chain: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ParsedCommand {
    pub name: String,
    pub args: String,
    pub used: String,
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EventEnvelope {
    pub event_id: String,
    pub token: String,
    pub topic: String,
    pub plugin_id: String,
    pub feature: String,
    pub hook: String,
    pub generation: u64,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub login_id: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub user_id: String,
    pub message_id: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub segments: Value,
    pub payload: Value,
    pub command: Option<ParsedCommand>,
    pub actor: Option<Actor>,
    pub timestamp: i64,
    pub received_at: u64,
    pub invoked_at: u64,
    #[serde(default)]
    pub manual_self: bool,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub session_epoch: u32,
    #[serde(default)]
    pub sequence: u64,
    #[serde(default)]
    pub echo_of: Option<String>,
    #[serde(default)]
    pub late_session: bool,
    #[serde(default)]
    pub user_official: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EventAction {
    #[default]
    Continue,
    Consume,
    Stop,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EventResult {
    pub action: EventAction,
    pub rewrite_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct JobEnvelope {
    pub id: String,
    pub job_id: String,
    pub plugin_id: String,
    pub feature: String,
    pub generation: u64,
    pub kind: String,
    pub payload: Value,
    pub status: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub priority: i64,
    pub deadline_at: u64,
    pub created_at: u64,
    pub started_at: u64,
    pub login_id: String,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub user_id: String,
    pub actor: Option<Actor>,
    pub call_chain: Vec<String>,
    pub event_id: String,
    pub topic: String,
    pub trigger_message_id: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Receipt {
    pub receipt_id: String,
    pub op_id: String,
    pub status: String,
    pub channel_id: String,
    pub login_id: String,
    pub platform: String,
    pub message_ids: Vec<String>,
    pub detail: String,
}

/// Opaque delivery route issued by the host. Plugins can retain and pass this handle, but cannot
/// inspect platform names, wire IDs, adapter URLs, or retry state. Handles are scoped to the
/// worker generation and expire when the host revokes grants.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct TargetRef {
    #[serde(rename = "ref")]
    pub handle: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl TargetRef {
    pub fn is_valid(&self) -> bool {
        self.handle.starts_with("r1_")
            && self.handle.len() <= 128
            && matches!(self.kind.as_str(), "group" | "private")
    }
}

/// 显式发送目标：平台 + 群/私聊类型 + 平台内会话 ID，可附带绑定的登录/适配器。
/// 字符串写法：平台:group:ID、平台:private:ID，或兼容旧写法 group:ID / user:ID
/// （用调用方给的默认平台）；在末尾加 |login_id 可绑定具体登录账号。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Target {
    pub platform: String,
    pub login_id: String,
    /// group 或 private
    pub kind: String,
    pub channel_id: String,
}

impl Target {
    pub fn new(platform: &str, kind: &str, channel_id: &str) -> Result<Self, String> {
        let platform = platform.trim().to_ascii_lowercase();
        if platform.is_empty()
            || platform.len() > 64
            || !platform
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("目标平台无效：{platform}"));
        }
        let kind = normalize_kind(kind)?;
        let mut channel_id = channel_id.trim().to_string();
        loop {
            let prefixes: &[&str] = if kind == "group" {
                &["group:"]
            } else {
                &["private:", "user:"]
            };
            let mut stripped = false;
            for prefix in prefixes {
                if let Some(rest) = channel_id.strip_prefix(prefix) {
                    let rest = rest.trim();
                    if !rest.is_empty() {
                        channel_id = rest.to_string();
                        stripped = true;
                        break;
                    }
                }
            }
            if !stripped {
                break;
            }
        }
        validate_channel(&channel_id)?;
        Ok(Self {
            platform,
            login_id: String::new(),
            kind,
            channel_id,
        })
    }

    pub fn group(platform: &str, channel_id: &str) -> Result<Self, String> {
        Self::new(platform, "group", channel_id)
    }

    pub fn private(platform: &str, channel_id: &str) -> Result<Self, String> {
        Self::new(platform, "private", channel_id)
    }

    pub fn with_login(mut self, login_id: &str) -> Self {
        self.login_id = login_id.trim().to_string();
        self
    }

    pub fn parse(raw: &str, default_platform: &str, default_kind: &str) -> Result<Self, String> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err("目标为空".into());
        }
        let (body, login_id) = match raw.rsplit_once('|') {
            Some((head, tail)) if !head.trim().is_empty() && !tail.trim().is_empty() => {
                (head.trim(), tail.trim())
            }
            Some((_, tail)) if tail.trim().is_empty() => (raw.trim_end_matches('|').trim(), ""),
            _ => (raw, ""),
        };
        let parts: Vec<&str> = body.splitn(3, ':').collect();
        let (platform, kind, channel) = match parts.as_slice() {
            [platform, kind, channel] => (
                (*platform).to_string(),
                normalize_kind(kind)?,
                (*channel).to_string(),
            ),
            [kind, channel]
                if matches!(
                    kind.to_ascii_lowercase().as_str(),
                    "group" | "user" | "private"
                ) =>
            {
                (
                    default_platform.to_string(),
                    normalize_kind(kind)?,
                    (*channel).to_string(),
                )
            }
            [channel] => (
                default_platform.to_string(),
                normalize_kind(default_kind)?,
                (*channel).to_string(),
            ),
            _ => return Err(format!("目标格式无效：{raw}")),
        };
        let mut target = Self::new(&platform, &kind, &channel)?;
        if !login_id.is_empty() {
            target.login_id = login_id.to_string();
        }
        Ok(target)
    }

    pub fn from_value(
        value: &Value,
        default_platform: &str,
        default_kind: &str,
    ) -> Result<Self, String> {
        if let Some(raw) = value.as_str() {
            return Self::parse(raw, default_platform, default_kind);
        }
        let Some(obj) = value.as_object() else {
            return Err("目标必须是字符串或对象".into());
        };
        let platform = obj
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or(default_platform);
        let kind = obj
            .get("kind")
            .or_else(|| obj.get("type"))
            .or_else(|| obj.get("target_type"))
            .and_then(Value::as_str)
            .unwrap_or(default_kind);
        let group = obj
            .get("group_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let user = obj
            .get("user_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let channel = obj
            .get("channel_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                obj.get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .or(group)
            .or(user)
            .ok_or_else(|| "目标缺少 channel_id".to_string())?;
        let mut target = Self::new(platform, kind, channel)?;
        if let Some(login) = obj
            .get("login_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            target.login_id = login.trim().to_string();
        }
        Ok(target)
    }

    /// 规范化键：平台:类型:会话[|登录]，用于配置去重、KV 与定时任务哈希。
    pub fn key(&self) -> String {
        let base = format!("{}:{}:{}", self.platform, self.kind, self.channel_id);
        if self.login_id.is_empty() {
            base
        } else {
            format!("{base}|{}", self.login_id)
        }
    }

    /// 旧配置兼容别名（group:ID / user:ID）。
    pub fn legacy_key(&self) -> String {
        match self.kind.as_str() {
            "group" => format!("group:{}", self.channel_id),
            _ => format!("user:{}", self.channel_id),
        }
    }

    pub fn params(&self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::new();
        map.insert("channel_id".into(), Value::String(self.channel_id.clone()));
        map.insert("target_type".into(), Value::String(self.kind.clone()));
        map.insert("platform".into(), Value::String(self.platform.clone()));
        if self.kind == "group" {
            map.insert("group_id".into(), Value::String(self.channel_id.clone()));
        } else {
            map.insert("user_id".into(), Value::String(self.channel_id.clone()));
        }
        if !self.login_id.is_empty() {
            map.insert("login_id".into(), Value::String(self.login_id.clone()));
        }
        map
    }

    /// 日志用脱敏写法：平台与类型保留，会话 ID 只留首尾。
    pub fn masked(&self) -> String {
        let chars: Vec<char> = self.channel_id.chars().collect();
        let shown = if chars.len() <= 6 {
            format!("{}***", chars.first().copied().unwrap_or('*'))
        } else {
            let head: String = chars.iter().take(3).collect();
            let tail: String = chars.iter().skip(chars.len() - 2).collect();
            format!("{head}***{tail}")
        };
        let base = format!("{}:{}:{}", self.platform, self.kind, shown);
        if self.login_id.is_empty() {
            base
        } else {
            format!("{base}|{}", self.login_id)
        }
    }
}

fn normalize_kind(raw: &str) -> Result<String, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "group" | "群" => Ok("group".into()),
        "private" | "user" | "私聊" => Ok("private".into()),
        other => Err(format!("目标类型无效：{other}")),
    }
}

fn validate_channel(channel: &str) -> Result<(), String> {
    if channel.is_empty()
        || channel.len() > 256
        || channel.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("目标会话 ID 无效".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Target, TargetRef};

    #[test]
    fn target_ref_is_opaque_and_bounded() {
        let target = TargetRef {
            handle: "r1_deadbeef".into(),
            kind: "group".into(),
            label: Some("group".into()),
        };
        let encoded = serde_json::to_value(&target).unwrap();
        assert!(encoded.get("ref").is_some());
        assert!(encoded.get("platform").is_none());
        assert!(target.is_valid());
        assert!(
            !TargetRef {
                handle: "qq:group:1".into(),
                ..target
            }
            .is_valid()
        );
    }

    #[test]
    fn target_parses_explicit_and_legacy_forms() {
        let t = Target::parse("red:group:175131947", "red", "group").unwrap();
        assert_eq!(
            (t.platform.as_str(), t.kind.as_str(), t.channel_id.as_str()),
            ("red", "group", "175131947")
        );
        assert_eq!(t.key(), "red:group:175131947");

        let t = Target::parse("wechat:private:wxid_ud8fwsjl4kf322", "red", "group").unwrap();
        assert_eq!(
            (t.platform.as_str(), t.kind.as_str()),
            ("wechat", "private")
        );
        assert_eq!(
            t.params().get("user_id").and_then(|v| v.as_str()),
            Some("wxid_ud8fwsjl4kf322")
        );

        let legacy = Target::parse("group:175131947", "red", "group").unwrap();
        assert_eq!(legacy.key(), "red:group:175131947");
        let user = Target::parse("user:wxid_abc", "wechat", "group").unwrap();
        assert_eq!(user.key(), "wechat:private:wxid_abc");
        let bare = Target::parse("175131947", "red", "group").unwrap();
        assert_eq!(bare.key(), "red:group:175131947");

        let bound = Target::parse("red:group:175131947|red:3373167460", "red", "group").unwrap();
        assert_eq!(bound.login_id, "red:3373167460");
        assert_eq!(
            bound.params().get("login_id").and_then(|v| v.as_str()),
            Some("red:3373167460")
        );
        assert!(!bound.masked().contains("175131947"));

        assert!(Target::parse("group:", "red", "group").is_err());
        assert!(Target::parse("bad platform:group:x", "red", "group").is_err());
        assert!(Target::parse("red:channel:x", "red", "group").is_err());
    }

    #[test]
    fn target_from_object_reads_explicit_fields() {
        let value = serde_json::json!({"platform":"wechat","type":"private","channel_id":"wxid_x","login_id":"wechat:w1"});
        let t = Target::from_value(&value, "red", "group").unwrap();
        assert_eq!(t.key(), "wechat:private:wxid_x|wechat:w1");
    }
}
