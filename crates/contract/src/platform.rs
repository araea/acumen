//! 平台描述由适配器在 READY 中声明，宿主只消费描述、不按平台字符串猜测线网格式。
//!
//! 线网私聊前缀、平台别名、头像地址模板与“给自己发私聊”的落点都属于平台描述，
//! 插件层不再内置任何平台专有知识。

use crate::identity::normalize_platform_token;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

fn default_private_prefix() -> String {
    "private:".into()
}
fn default_self_chat() -> String {
    "self_id".into()
}

/// 适配器声明的平台资料。`platform` 是规范平台 ID，`aliases` 用于配置兼容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformProfile {
    pub platform: String,
    pub adapter: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default = "default_private_prefix")]
    pub private_prefix: String,
    #[serde(default)]
    pub group_prefix: String,
    #[serde(default)]
    pub avatar_template: Option<String>,
    /// 给自己发私聊时的落点：`self_id` 或字面 peer（如 `filehelper`）。
    #[serde(default = "default_self_chat")]
    pub self_chat: String,
    /// 适配器声明的明显不属于本平台的会话 ID 前后缀（用于尽早拒绝跨平台误投，不靠平台名猜测）。
    #[serde(default)]
    pub peer_reject_prefixes: Vec<String>,
    #[serde(default)]
    pub peer_reject_suffixes: Vec<String>,
    /// 适配器声明的官方/系统账号 ID 前缀（如 openim、gh_）；宿主转成通用事件标记，插件不猜形状。
    #[serde(default)]
    pub official_prefixes: Vec<String>,
    /// 适配器声明的官方/系统账号数字号段前缀。
    #[serde(default)]
    pub official_numeric_prefixes: Vec<String>,
}

impl PlatformProfile {
    pub fn new(
        platform: &str,
        adapter: &str,
        aliases: &[&str],
        private_prefix: &str,
        group_prefix: &str,
        avatar_template: Option<&str>,
        self_chat: &str,
    ) -> Result<Self, String> {
        let platform = normalize_platform_token(platform)?;
        let adapter = adapter.trim();
        if adapter.is_empty() {
            return Err("platform profile adapter is required".into());
        }
        Ok(Self {
            platform,
            adapter: adapter.to_string(),
            aliases: aliases
                .iter()
                .map(|a| normalize_platform_token(a))
                .collect::<Result<Vec<_>, _>>()?,
            private_prefix: private_prefix.to_string(),
            group_prefix: group_prefix.to_string(),
            avatar_template: avatar_template.map(str::to_string),
            self_chat: if self_chat.trim().is_empty() {
                default_self_chat()
            } else {
                self_chat.trim().to_string()
            },
            peer_reject_prefixes: Vec::new(),
            peer_reject_suffixes: Vec::new(),
            official_prefixes: Vec::new(),
            official_numeric_prefixes: Vec::new(),
        })
    }

    /// 从 READY/LOGIN 对象读取适配器声明的 `platform_profile`。
    pub fn from_login(login: &Value) -> Option<Self> {
        let raw = login
            .get("platform_profile")
            .or_else(|| login.pointer("/capabilities/platform_profile"))?;
        let platform = raw
            .get("platform")
            .and_then(Value::as_str)
            .or_else(|| login.get("platform").and_then(Value::as_str))?;
        let adapter = raw
            .get("adapter")
            .and_then(Value::as_str)
            .or_else(|| login.get("adapter").and_then(Value::as_str))?;
        let strings = |key: &str| -> Vec<String> {
            raw.get(key)
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let platform = normalize_platform_token(platform).ok()?;
        let aliases = strings("aliases")
            .into_iter()
            .filter_map(|a| normalize_platform_token(&a).ok())
            .collect::<Vec<_>>();
        Some(Self {
            platform,
            adapter: adapter.trim().to_string(),
            aliases,
            private_prefix: raw
                .get("private_prefix")
                .and_then(Value::as_str)
                .unwrap_or("private:")
                .to_string(),
            group_prefix: raw
                .get("group_prefix")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            avatar_template: raw
                .get("avatar_template")
                .and_then(Value::as_str)
                .map(str::to_string),
            self_chat: raw
                .get("self_chat")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("self_id")
                .to_string(),
            peer_reject_prefixes: strings("peer_reject_prefixes"),
            peer_reject_suffixes: strings("peer_reject_suffixes"),
            official_prefixes: strings("official_prefixes"),
            official_numeric_prefixes: strings("official_numeric_prefixes"),
        })
    }

    pub fn wire_channel(&self, kind: crate::target::ConversationKind, peer: &str) -> String {
        let peer = peer.trim();
        match kind {
            crate::target::ConversationKind::Group => {
                format!("{}{}", self.group_prefix, peer)
            }
            crate::target::ConversationKind::Private => {
                format!("{}{}", self.private_prefix, peer)
            }
        }
    }

    pub fn bare_peer(&self, kind: crate::target::ConversationKind, channel: &str) -> String {
        let raw = channel.trim();
        let prefixes: Vec<&str> = match kind {
            crate::target::ConversationKind::Group => {
                vec!["group:", self.group_prefix.as_str()]
            }
            crate::target::ConversationKind::Private => {
                vec!["private:", "user:", self.private_prefix.as_str()]
            }
        };
        let mut s = raw;
        loop {
            let mut stripped = false;
            for prefix in &prefixes {
                if !prefix.is_empty() {
                    if let Some(rest) = s.strip_prefix(prefix) {
                        s = rest.trim();
                        stripped = true;
                        break;
                    }
                }
            }
            if !stripped {
                break;
            }
        }
        s.to_string()
    }

    pub fn self_chat_peer(&self, self_id: &str) -> String {
        if self.self_chat == "self_id" {
            self_id.to_string()
        } else if let Some(prefix) = self.self_chat.strip_prefix("template:") {
            prefix.replace("{self_id}", self_id)
        } else {
            self.self_chat.clone()
        }
    }

    pub fn rejects_peer(&self, peer: &str) -> bool {
        let peer = peer.trim();
        self.peer_reject_prefixes
            .iter()
            .any(|p| !p.is_empty() && peer.starts_with(p))
            || self
                .peer_reject_suffixes
                .iter()
                .any(|s| !s.is_empty() && peer.ends_with(s))
    }

    /// 账号是否命中适配器声明的官方/系统账号形态。
    pub fn is_official(&self, user_id: &str) -> bool {
        let id = user_id.trim();
        if id.is_empty() {
            return false;
        }
        let lower = id.to_ascii_lowercase();
        self.official_prefixes.iter().any(|p| {
            let p = p.trim();
            !p.is_empty() && lower.starts_with(&p.to_ascii_lowercase())
        }) || self.official_numeric_prefixes.iter().any(|p| {
            let p = p.trim();
            !p.is_empty()
                && id.len() >= p.len()
                && id.bytes().all(|b| b.is_ascii_digit())
                && id.starts_with(p)
        })
    }

    pub fn avatar_url(&self, user_id: &str, known: Option<&str>) -> Option<String> {
        if let Some(url) = known.filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
            return Some(url.to_string());
        }
        let template = self.avatar_template.as_deref()?;
        if user_id.trim().is_empty() {
            return None;
        }
        if let Some(url) = template.strip_prefix("template:") {
            return Some(url.replace("{id}", user_id.trim()));
        }
        Some(template.replace("{id}", user_id.trim()))
    }
}

impl Default for PlatformProfile {
    fn default() -> Self {
        Self::new("", "", &[], "private:", "", None, "self_id").unwrap_or(Self {
            platform: String::new(),
            adapter: String::new(),
            aliases: Vec::new(),
            private_prefix: "private:".into(),
            group_prefix: String::new(),
            avatar_template: None,
            self_chat: default_self_chat(),
            peer_reject_prefixes: Vec::new(),
            peer_reject_suffixes: Vec::new(),
            official_prefixes: Vec::new(),
            official_numeric_prefixes: Vec::new(),
        })
    }
}

/// 平台资料目录：按规范平台或别名索引，由适配器 READY 注册并可持久化到配置。
#[derive(Debug, Clone, Default)]
pub struct PlatformCatalog {
    profiles: HashMap<String, PlatformProfile>,
}

impl PlatformCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, profile: PlatformProfile) {
        if profile.platform.is_empty() {
            return;
        }
        self.profiles
            .insert(profile.platform.clone(), profile.clone());
        for alias in &profile.aliases {
            self.profiles.insert(alias.clone(), profile.clone());
        }
    }

    pub fn canonical(&self, raw: &str) -> Option<String> {
        let key = raw.trim().to_ascii_lowercase();
        self.profiles.get(&key).map(|p| p.platform.clone())
    }

    pub fn profile(&self, raw: &str) -> Option<PlatformProfile> {
        let key = raw.trim().to_ascii_lowercase();
        self.profiles.get(&key).cloned()
    }

    pub fn profile_by_adapter(&self, adapter: &str) -> Option<PlatformProfile> {
        let adapter = adapter.trim().to_ascii_lowercase();
        if adapter.is_empty() {
            return None;
        }
        let mut found: Vec<&PlatformProfile> = self
            .profiles
            .values()
            .filter(|p| p.adapter.to_ascii_lowercase() == adapter)
            .collect();
        found.sort_by(|a, b| a.platform.cmp(&b.platform));
        found.first().cloned().cloned()
    }

    pub fn profiles(&self) -> Vec<PlatformProfile> {
        let mut seen = HashMap::new();
        for profile in self.profiles.values() {
            seen.entry(profile.platform.clone())
                .or_insert_with(|| profile.clone());
        }
        let mut list: Vec<_> = seen.into_values().collect();
        list.sort_by(|a, b| a.platform.cmp(&b.platform));
        list
    }

    pub fn canonical_or_lower(&self, raw: &str) -> String {
        self.canonical(raw)
            .unwrap_or_else(|| raw.trim().to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::ConversationKind;
    use serde_json::json;

    fn catalog() -> PlatformCatalog {
        let mut c = PlatformCatalog::new();
        let qq = json!({
            "platform": "red", "adapter": "satori-qq",
            "platform_profile": {
                "aliases": ["qq", "red"],
                "private_prefix": "private:", "group_prefix": "",
                "avatar_template": "https://q.qlogo.cn/headimg_dl?dst_uin={id}&spec=640",
                "self_chat": "self_id",
                "peer_reject_prefixes": ["wxid_", "gh_"], "peer_reject_suffixes": ["@chatroom"]
            }
        });
        let wx = json!({
            "platform": "wechat", "adapter": "satori-wx",
            "platform_profile": {
                "aliases": ["wx", "wechat"],
                "private_prefix": "", "group_prefix": "", "avatar_template": null, "self_chat": "filehelper"
            }
        });
        c.register(PlatformProfile::from_login(&qq).unwrap());
        c.register(PlatformProfile::from_login(&wx).unwrap());
        c
    }

    #[test]
    fn profile_controls_wire_format_and_self_chat() {
        let catalog = catalog();
        let qq = catalog.profile("qq").unwrap();
        assert_eq!(qq.platform, "red");
        assert_eq!(
            qq.wire_channel(ConversationKind::Private, "123"),
            "private:123"
        );
        assert_eq!(qq.self_chat_peer("123"), "123");
        let wx = catalog.profile("wx").unwrap();
        assert_eq!(wx.platform, "wechat");
        assert_eq!(
            wx.wire_channel(ConversationKind::Private, "wxid_a"),
            "wxid_a"
        );
        assert_eq!(wx.self_chat_peer("wxid_bot"), "filehelper");
    }

    #[test]
    fn profile_parses_from_ready_login() {
        let login = json!({
            "platform": "wechat", "adapter": "satori-wx",
            "platform_profile": {
                "aliases": ["wx", "wechat"],
                "private_prefix": "",
                "group_prefix": "",
                "self_chat": "filehelper",
                "avatar_template": "https://example/{id}.png"
            }
        });
        let profile = PlatformProfile::from_login(&login).unwrap();
        assert_eq!(profile.platform, "wechat");
        assert_eq!(profile.private_prefix, "");
        assert_eq!(profile.self_chat_peer("me"), "filehelper");
        assert_eq!(
            profile.avatar_url("me", None).as_deref(),
            Some("https://example/me.png")
        );
    }

    #[test]
    fn aliases_resolve_to_canonical_platform() {
        let catalog = catalog();
        assert_eq!(catalog.canonical("qq").as_deref(), Some("red"));
        assert_eq!(catalog.canonical("RED").as_deref(), Some("red"));
        assert_eq!(catalog.canonical("wx").as_deref(), Some("wechat"));
        assert_eq!(
            catalog.profile_by_adapter("satori-wx").unwrap().platform,
            "wechat"
        );
    }
}
