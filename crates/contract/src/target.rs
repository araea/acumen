//! 会话目标：显式平台 + 类型 + peer；所有目标解析集中在这里，不再按 ID 形状猜平台。

use crate::platform::PlatformCatalog;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Group,
    Private,
}

impl ConversationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ConversationKind::Group => "group",
            ConversationKind::Private => "private",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "group" | "guild" | "群" => Some(ConversationKind::Group),
            "private" | "user" | "dm" | "私聊" => Some(ConversationKind::Private),
            _ => None,
        }
    }
}

pub fn strip_private_prefix(raw: &str) -> &str {
    let mut s = raw.trim();
    loop {
        let next = s
            .strip_prefix("private:")
            .or_else(|| s.strip_prefix("user:"))
            .map(str::trim);
        match next {
            Some(rest) if !rest.is_empty() => s = rest,
            _ => break,
        }
    }
    s
}

pub fn strip_group_prefix(raw: &str) -> &str {
    let mut s = raw.trim();
    loop {
        let next = s.strip_prefix("group:").map(str::trim);
        match next {
            Some(rest) if !rest.is_empty() => s = rest,
            _ => break,
        }
    }
    s
}

/// 规范会话引用（不包含线网前缀）；线网 channel_id 由平台描述生成。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConversationRef {
    pub platform: String,
    pub kind: ConversationKind,
    pub peer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_id: Option<String>,
}

impl ConversationRef {
    pub fn new(platform: &str, kind: ConversationKind, peer: &str) -> Result<Self, String> {
        let platform = platform.trim().to_ascii_lowercase();
        if platform.is_empty()
            || platform.len() > 64
            || !platform
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("invalid target platform: {platform:?}"));
        }
        let peer = match kind {
            ConversationKind::Group => strip_group_prefix(peer),
            ConversationKind::Private => strip_private_prefix(peer),
        }
        .to_string();
        if peer.is_empty()
            || peer.len() > 256
            || peer.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(format!("invalid target peer: {peer:?}"));
        }
        Ok(Self {
            platform,
            kind,
            peer,
            login_id: None,
        })
    }

    pub fn identity(&self) -> String {
        conversation_identity(
            self.kind == ConversationKind::Group,
            &self.platform,
            &self.peer,
        )
    }

    pub fn wire_channel(&self, catalog: &PlatformCatalog) -> String {
        match catalog.profile(&self.platform) {
            Some(profile) => profile.wire_channel(self.kind, &self.peer),
            None => match self.kind {
                ConversationKind::Group => self.peer.clone(),
                ConversationKind::Private => format!("private:{}", self.peer),
            },
        }
    }
}

impl fmt::Display for ConversationRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.platform, self.kind.as_str(), self.peer)?;
        if let Some(login) = &self.login_id {
            write!(f, "|{login}")?;
        }
        Ok(())
    }
}

/// 原始目标描述，解析后得到规范会话引用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSpec {
    pub conversation: ConversationRef,
    pub login_id: Option<String>,
}

/// 统一范围键：`platform:group:peer` / `platform:private:peer`。
pub fn conversation_identity(kind_group: bool, platform: &str, peer: &str) -> String {
    let plat = platform.trim().to_ascii_lowercase();
    let plat = if plat.is_empty() { "default" } else { &plat };
    if kind_group {
        format!("{plat}:group:{}", strip_group_prefix(peer))
    } else {
        format!("{plat}:private:{}", strip_private_prefix(peer))
    }
}

fn parse_kind_word(raw: &str) -> Option<ConversationKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "group" | "guild" | "群" => Some(ConversationKind::Group),
        "user" | "private" | "dm" | "私聊" => Some(ConversationKind::Private),
        _ => None,
    }
}

/// 解析显式目标：
/// - `platform:kind:peer[|login_id]`
/// - `kind:peer[|login_id]`（使用默认平台）
/// - `platform:peer[|login_id]`（使用默认类型）
/// - `peer[|login_id]`（使用默认平台与类型）
///
/// 平台别名通过目录归一；不对 `wxid_`/`@chatroom` 等形状做隐式平台推断。
pub fn parse_target_spec(
    raw: &str,
    default_platform: &str,
    default_kind: ConversationKind,
    catalog: &PlatformCatalog,
) -> Result<TargetSpec, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("目标为空".into());
    }
    let (body, login_id) = match raw.rsplit_once('|') {
        Some((head, tail)) if !head.trim().is_empty() && !tail.trim().is_empty() => {
            (head.trim(), Some(tail.trim().to_string()))
        }
        Some((_, tail)) if tail.trim().is_empty() && raw.ends_with('|') => {
            (raw.trim_end_matches('|').trim(), None)
        }
        _ => (raw, None),
    };
    let default_platform_raw = default_platform.trim();
    let default_platform = if default_platform_raw.is_empty() {
        None
    } else {
        Some(catalog.canonical_or_lower(default_platform_raw))
    };
    let require_default = || {
        default_platform
            .clone()
            .ok_or_else(|| "目标缺少平台且没有可用的默认平台".to_string())
    };
    let parts: Vec<&str> = body.splitn(3, ':').collect();
    let (platform_raw, kind, peer): (String, ConversationKind, String) = match parts.as_slice() {
        [p, k, peer] if parse_kind_word(k).is_some() => {
            let kind = parse_kind_word(k).unwrap_or(default_kind);
            let peer = match kind {
                ConversationKind::Group => strip_group_prefix(peer),
                ConversationKind::Private => strip_private_prefix(peer),
            };
            (p.to_string(), kind, peer.to_string())
        }
        [k, peer] if parse_kind_word(k).is_some() => {
            let kind = parse_kind_word(k).unwrap_or(default_kind);
            let peer = match kind {
                ConversationKind::Group => strip_group_prefix(peer),
                ConversationKind::Private => strip_private_prefix(peer),
            };
            (require_default()?, kind, peer.to_string())
        }
        [p, peer] if catalog.canonical(p).is_some() => {
            let kind = default_kind;
            let peer = match kind {
                ConversationKind::Group => strip_group_prefix(peer),
                ConversationKind::Private => strip_private_prefix(peer),
            };
            (p.to_string(), kind, peer.to_string())
        }
        [peer] => {
            let kind = default_kind;
            let peer = match kind {
                ConversationKind::Group => strip_group_prefix(peer),
                ConversationKind::Private => strip_private_prefix(peer),
            };
            (require_default()?, kind, peer.to_string())
        }
        _ => return Err(format!("目标格式无效：{raw}")),
    };
    let platform = catalog.canonical_or_lower(&platform_raw);
    let mut conversation = ConversationRef::new(&platform, kind, &peer)?;
    conversation.login_id = login_id.clone();
    Ok(TargetSpec {
        conversation,
        login_id,
    })
}

/// 范围条目匹配：支持 `平台:类型:ID`、`类型:ID` 与裸 ID；平台别名经目录归一。
/// 平台为空时只比较类型与 ID；裸 ID 不限平台（历史配置）。
pub fn scope_entry_matches(
    entry: &str,
    platform: &str,
    is_group: bool,
    ids: &[&str],
    catalog: &PlatformCatalog,
) -> bool {
    let raw = entry.trim();
    if raw.is_empty() {
        return false;
    }
    let body = raw.split_once('|').map(|(b, _)| b).unwrap_or(raw).trim();
    let parts: Vec<&str> = body.splitn(3, ':').collect();
    let (entry_platform, entry_kind, channel) = match parts.as_slice() {
        [p, k, c] if parse_kind_word(k).is_some() => {
            (Some((*p).to_string()), parse_kind_word(k), *c)
        }
        [k, c] if parse_kind_word(k).is_some() => (None, parse_kind_word(k), *c),
        _ => (None, None, body),
    };
    if let Some(kind) = entry_kind {
        if (kind == ConversationKind::Group) != is_group {
            return false;
        }
    }
    if let (Some(entry_platform), false) = (entry_platform.as_deref(), platform.trim().is_empty()) {
        let want = catalog.canonical_or_lower(platform);
        let got = catalog.canonical_or_lower(entry_platform);
        if got != want {
            return false;
        }
    }
    let ch = match entry_kind {
        Some(ConversationKind::Group) => strip_group_prefix(channel),
        Some(ConversationKind::Private) => strip_private_prefix(channel),
        None => channel.trim(),
    };
    let ch_group = if is_group {
        strip_group_prefix(ch).to_string()
    } else {
        ch.to_string()
    };
    ids.iter().any(|id| {
        let bare = if is_group {
            strip_group_prefix(id)
        } else {
            strip_private_prefix(id)
        };
        let other = if is_group {
            strip_group_prefix(ch)
        } else {
            strip_private_prefix(ch)
        };
        bare == ch || bare == ch_group || bare == other
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::PlatformProfile;

    fn catalog() -> PlatformCatalog {
        let mut c = PlatformCatalog::new();
        for login in [
            serde_json::json!({"platform":"red","adapter":"satori-qq","platform_profile":{"aliases":["qq","red"],"private_prefix":"private:","group_prefix":"","self_chat":"self_id"}}),
            serde_json::json!({"platform":"wechat","adapter":"satori-wx","platform_profile":{"aliases":["wx","wechat"],"private_prefix":"","group_prefix":"","self_chat":"filehelper"}}),
        ] {
            c.register(PlatformProfile::from_login(&login).unwrap());
        }
        c
    }

    #[test]
    fn parses_explicit_and_defaulted_targets() {
        let c = catalog();
        let t = parse_target_spec("qq:group:123", "wechat", ConversationKind::Private, &c).unwrap();
        assert_eq!(t.conversation.platform, "red");
        assert_eq!(t.conversation.kind, ConversationKind::Group);
        assert_eq!(t.conversation.peer, "123");
        assert_eq!(t.conversation.wire_channel(&c), "123");

        let t = parse_target_spec(
            "wechat:private:wxid_x|wechat:w1",
            "red",
            ConversationKind::Group,
            &c,
        )
        .unwrap();
        assert_eq!(t.login_id.as_deref(), Some("wechat:w1"));
        assert_eq!(t.conversation.wire_channel(&c), "wxid_x");
        assert_eq!(t.conversation.identity(), "wechat:private:wxid_x");

        let t = parse_target_spec("private:123", "red", ConversationKind::Group, &c).unwrap();
        assert_eq!(t.conversation.platform, "red");
        assert_eq!(t.conversation.kind, ConversationKind::Private);
        assert_eq!(t.conversation.wire_channel(&c), "private:123");
    }

    #[test]
    fn does_not_guess_platform_from_id_shape() {
        let c = catalog();
        let t = parse_target_spec("wxid_abc", "red", ConversationKind::Group, &c).unwrap();
        assert_eq!(t.conversation.platform, "red");
        assert_eq!(t.conversation.kind, ConversationKind::Group);
        assert_eq!(t.conversation.peer, "wxid_abc");
    }

    #[test]
    fn scope_matching_uses_catalog_aliases() {
        let c = catalog();
        assert!(scope_entry_matches(
            "qq:group:123",
            "red",
            true,
            &["123"],
            &c
        ));
        assert!(!scope_entry_matches(
            "wechat:group:123",
            "red",
            true,
            &["123"],
            &c
        ));
        assert!(scope_entry_matches(
            "wx:private:wxid_a",
            "wechat",
            false,
            &["wxid_a"],
            &c
        ));
        assert!(!scope_entry_matches(
            "wechat:private:wxid_a",
            "wechat",
            true,
            &["wxid_a"],
            &c
        ));
        assert!(scope_entry_matches("123", "wechat", true, &["123"], &c));
    }
}
