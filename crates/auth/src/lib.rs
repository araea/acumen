//! 权限、授权与范围。
//!
//! 统一 grant 生命周期、manifest 权限校验、目标解析与范围匹配。这里不读取连接表：
//! 调用方把平台描述目录与 grant 传入，避免出现跨账号隐式兜底。

use acumen_contract::{
    ConversationKind, PlatformCatalog, PlatformProfile, TargetSpec, conversation_identity,
    parse_target_spec, scope_entry_matches, strip_group_prefix, strip_private_prefix,
};
use acumen_proto::ProtoError;
use acumen_sdk::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    pub feature: String,
    pub package_id: String,
    pub worker_id: u64,
    pub generation: u64,
    pub login_id: String,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub actor: Actor,
    pub event_id: String,
    pub topic: String,
    pub trigger_message_id: String,
    pub allowed_targets: Vec<String>,
    pub created_at: u64,
    pub job_id: Option<String>,
    pub deadline_at_ms: u64,
    /// 事件所属适配器会话纪元；授权绑定到具体会话，跨 epoch 不继承。
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub session_epoch: u32,
}

impl Grant {
    pub fn is_group_context(&self) -> bool {
        self.group_id.as_deref().is_some_and(|g| !g.is_empty())
    }
}

/// 授权存储：同步短锁，绝不在持锁期间跨 await。
pub struct GrantStore {
    grants: RwLock<HashMap<String, Grant>>,
    next_seq: std::sync::atomic::AtomicU64,
}

impl GrantStore {
    pub fn new() -> Self {
        Self {
            grants: RwLock::new(HashMap::new()),
            next_seq: std::sync::atomic::AtomicU64::new(1),
        }
    }

    pub fn issue(&self, grant: Grant, token: String) -> String {
        self.grants
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(token.clone(), grant);
        token
    }

    pub fn next_token(&self, bytes: usize) -> String {
        let seq = self
            .next_seq
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("{seq:x}{}", crate_random_hex(bytes))
    }

    pub fn get(&self, token: &str) -> Option<Grant> {
        self.grants
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(token)
            .cloned()
    }

    pub fn revoke(&self, token: &str) {
        self.grants
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(token);
    }

    pub fn revoke_all(&self) {
        self.grants
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub fn len(&self) -> usize {
        self.grants.read().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn crate_random_hex(bytes: usize) -> String {
    // 本 crate 不依赖 ring；授权令牌只要求难以预测，调用方可用自己随机源覆盖。
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut state = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e3779b97f4a7c15);
    let mut out = String::with_capacity(bytes * 2);
    for _ in 0..bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push_str(&format!("{:02x}", (state & 0xff) as u8));
    }
    out
}

pub fn require_perm(manifest_permissions: &[String], perm: &str) -> Result<(), ProtoError> {
    if manifest_permissions.iter().any(|p| p == perm) {
        Ok(())
    } else {
        Err(ProtoError::new(
            "permission_denied",
            format!("package did not declare permission {perm}"),
        ))
    }
}

pub fn check_permission(manifest_permissions: &[String], perm: &str) -> bool {
    manifest_permissions.iter().any(|p| p == perm)
}

#[derive(Debug, Clone)]
pub struct Target {
    pub channel: String,
    pub group_id: Option<String>,
    pub user_id: Option<String>,
    pub cross: bool,
    pub platform: String,
    pub login_id: String,
    pub kind: ConversationKind,
    pub peer: String,
}

impl Target {
    pub fn is_group(&self) -> bool {
        self.kind == ConversationKind::Group
    }
}

pub struct ResolveContext<'a> {
    pub manifest_permissions: &'a [String],
    pub grant: &'a Grant,
    pub catalog: &'a PlatformCatalog,
}

fn allowed_identity(
    raw: &str,
    default_platform: &str,
    default_group: bool,
    catalog: &PlatformCatalog,
) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let body = s.split_once('|').map(|(b, _)| b).unwrap_or(s).trim();
    let parts: Vec<&str> = body.splitn(3, ':').collect();
    if let [p, k, ch] = parts.as_slice() {
        if let Some(kind) = ConversationKind::parse(k) {
            let kg = kind == ConversationKind::Group;
            let peer = if kg {
                strip_group_prefix(ch)
            } else {
                strip_private_prefix(ch)
            };
            return Some(conversation_identity(
                kg,
                &catalog.canonical_or_lower(p),
                peer,
            ));
        }
    }
    if let [p, ch] = parts.as_slice() {
        if ConversationKind::parse(p).is_none() && catalog.canonical(p).is_some() {
            let is_group = !ch.starts_with("private:") && !ch.starts_with("user:") && default_group;
            return Some(conversation_identity(
                is_group,
                &catalog.canonical_or_lower(p),
                ch,
            ));
        }
    }
    if let Some(rest) = body.strip_prefix("group:") {
        return Some(conversation_identity(true, default_platform, rest));
    }
    if let Some(rest) = body.strip_prefix("user:") {
        return Some(conversation_identity(false, default_platform, rest));
    }
    if body.starts_with("private:") {
        return Some(conversation_identity(
            false,
            default_platform,
            strip_private_prefix(body),
        ));
    }
    Some(conversation_identity(default_group, default_platform, body))
}

fn target_allowed(
    grant: &Grant,
    kind: ConversationKind,
    peer: &str,
    wire_channel: &str,
    platform: &str,
    catalog: &PlatformCatalog,
) -> bool {
    let want = conversation_identity(kind == ConversationKind::Group, platform, peer);
    let peer_alt = if kind == ConversationKind::Group {
        format!("group:{peer}")
    } else {
        format!("private:{peer}")
    };
    grant.allowed_targets.iter().any(|t| {
        t == wire_channel
            || t == peer
            || t == &peer_alt
            || allowed_identity(t, &grant.platform, kind == ConversationKind::Group, catalog)
                .as_deref()
                == Some(want.as_str())
            || allowed_identity(t, platform, kind == ConversationKind::Group, catalog).as_deref()
                == Some(want.as_str())
    })
}

/// 解析并校验发送目标。平台必须由参数显式指定、来自绑定 login_id，或继承授权上下文；
/// 绝不在多个账号/平台间隐式回退。
pub fn resolve_target(ctx: &ResolveContext<'_>, params: &Value) -> Result<Target, ProtoError> {
    let grant = ctx.grant;
    let catalog = ctx.catalog;
    let original_target = params.get("target").filter(|v| !v.is_null()).cloned();
    let target_string = original_target
        .as_ref()
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut flat = params.clone();
    if let Some(tv) = original_target.as_ref() {
        if let Some(map) = flat.as_object_mut() {
            if let Some(ts) = tv.as_str() {
                map.entry("channel_id".to_string())
                    .or_insert_with(|| json!(ts));
            } else if let Some(tobj) = tv.as_object() {
                for (k, v) in tobj {
                    if v.is_null() {
                        continue;
                    }
                    let key = match k.as_str() {
                        "kind" => "target_type",
                        other => other,
                    };
                    map.entry(key.to_string()).or_insert_with(|| v.clone());
                }
            }
        }
    }
    let params = &flat;
    let req_channel = params
        .get("channel_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_group = params
        .get("group_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_user = params
        .get("user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_type = params
        .get("target_type")
        .or_else(|| params.get("type"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .and_then(ConversationKind::parse);
    if req_group.is_some() && req_user.is_some() {
        return Err(ProtoError::new(
            "bad_params",
            "group_id and user_id cannot be combined",
        ));
    }
    if let Some(kind) = req_type {
        if kind == ConversationKind::Group && req_user.is_some() {
            return Err(ProtoError::new(
                "bad_params",
                "target_type=group conflicts with user_id",
            ));
        }
        if kind == ConversationKind::Private && req_group.is_some() {
            return Err(ProtoError::new(
                "bad_params",
                "target_type=private conflicts with group_id",
            ));
        }
        if kind == ConversationKind::Group
            && req_channel
                .as_deref()
                .is_some_and(|c| c.starts_with("private:"))
        {
            return Err(ProtoError::new(
                "bad_params",
                "target_type=group conflicts with private: channel_id",
            ));
        }
    }
    let grant_platform = catalog.canonical_or_lower(&grant.platform);
    let mut target_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let default_kind = if req_group.is_some() {
        ConversationKind::Group
    } else if req_user.is_some() {
        ConversationKind::Private
    } else if let Some(kind) = req_type {
        kind
    } else if grant.is_group_context() {
        ConversationKind::Group
    } else {
        ConversationKind::Private
    };
    let hint_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            target_login
                .as_deref()
                .and_then(|l| l.split_once(':').map(|(p, _)| p.to_string()))
        })
        .unwrap_or_else(|| grant_platform.clone());
    // 统一目标解析：target 字符串（插件 Route、控制台、CLI）和显式 platform:kind:peer 的 channel_id
    // 都由契约解析器处理；禁止在后续分支中按形状猜平台/类型。
    let explicit_spec = if let Some(raw) = target_string.as_deref() {
        Some(
            parse_target_spec(raw, &hint_platform, default_kind, catalog)
                .map_err(|e| ProtoError::new("bad_params", e))?,
        )
    } else if let Some(ch) = req_channel.as_deref() {
        let looks_explicit = ch
            .splitn(3, ':')
            .nth(1)
            .is_some_and(|k| ConversationKind::parse(k).is_some());
        if looks_explicit {
            Some(
                parse_target_spec(ch, &hint_platform, default_kind, catalog)
                    .map_err(|e| ProtoError::new("bad_params", e))?,
            )
        } else {
            None
        }
    } else {
        None
    };
    if let Some(spec) = &explicit_spec {
        if target_login.is_none() {
            target_login = spec.login_id.clone();
        }
    }
    if let Some(login) = target_login.as_deref() {
        if !grant.login_id.is_empty() && login != grant.login_id {
            // 明确显式跨账号发送：只有在授权 allowed_targets 命中时才允许，且仍需调用方解析连接。
            if !grant.allowed_targets.iter().any(|t| t == login) {
                return Err(ProtoError::new(
                    "cross_account_denied",
                    "login_id differs from grant account and is not in allowed_targets",
                ));
            }
        }
    }
    let platform_raw = if let Some(spec) = &explicit_spec {
        spec.conversation.platform.clone()
    } else {
        params
            .get("platform")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                target_login
                    .as_deref()
                    .and_then(|l| l.split_once(':').map(|(p, _)| p.to_string()))
            })
            .unwrap_or_else(|| grant.platform.clone())
    };
    let platform = catalog.canonical_or_lower(&platform_raw);
    let profile = catalog
        .profile(&platform)
        .or_else(|| catalog.profile_by_adapter(&grant.adapter));
    let (kind, mut peer) = if let Some(spec) = &explicit_spec {
        (spec.conversation.kind, spec.conversation.peer.clone())
    } else {
        let kind = if req_group.is_some() {
            ConversationKind::Group
        } else if req_user.is_some() {
            ConversationKind::Private
        } else if let Some(k) = req_type {
            k
        } else if let Some(ch) = req_channel.as_deref() {
            if ch.starts_with("private:") || ch.starts_with("user:") {
                ConversationKind::Private
            } else if let Some(p) = profile.as_ref().filter(|p| !p.private_prefix.is_empty()) {
                if ch.starts_with(&p.private_prefix) {
                    ConversationKind::Private
                } else if ch == grant.channel_id || grant.group_id.as_deref() == Some(ch) {
                    if grant.is_group_context() {
                        ConversationKind::Group
                    } else {
                        ConversationKind::Private
                    }
                } else {
                    ConversationKind::Group
                }
            } else if ch == grant.channel_id || grant.group_id.as_deref() == Some(ch) {
                if grant.is_group_context() {
                    ConversationKind::Group
                } else {
                    ConversationKind::Private
                }
            } else {
                ConversationKind::Group
            }
        } else if grant.is_group_context() {
            ConversationKind::Group
        } else {
            ConversationKind::Private
        };
        let raw_peer = match kind {
            ConversationKind::Group => req_group
                .clone()
                .or_else(|| req_channel.clone())
                .unwrap_or_else(|| grant.group_id.clone().unwrap_or_default()),
            ConversationKind::Private => req_user
                .clone()
                .or_else(|| {
                    req_channel
                        .clone()
                        .filter(|c| !c.ends_with("@chatroom") || c.starts_with("private:"))
                })
                .or_else(|| {
                    if !grant.is_group_context() && grant.group_id.is_none() {
                        Some(grant.channel_id.clone())
                    } else {
                        None
                    }
                })
                .unwrap_or_default(),
        };
        let peer = match kind {
            ConversationKind::Group => strip_group_prefix(&raw_peer).to_string(),
            ConversationKind::Private => strip_private_prefix(&raw_peer).to_string(),
        };
        (kind, peer)
    };
    // 给自己发私聊时由平台描述决定落点（QQ 是自己号，微信是 filehelper）。
    if kind == ConversationKind::Private && peer == grant.self_id {
        if let Some(profile) = profile.as_ref() {
            peer = profile.self_chat_peer(&grant.self_id);
        }
    }
    if peer.is_empty() {
        return Err(ProtoError::new("bad_params", "target channel is empty"));
    }
    if let Some(profile) = profile.as_ref() {
        if profile.rejects_peer(&peer) {
            return Err(ProtoError::new(
                "platform_mismatch",
                format!(
                    "target peer {peer} does not belong to platform {} according to adapter profile",
                    profile.platform
                ),
            ));
        }
    }
    // 显式目标校验：用统一解析器再校验一次显式 platform/kind/peer 形态。
    let spec: TargetSpec = TargetSpec {
        conversation: acumen_contract::ConversationRef::new(&platform, kind, &peer)
            .map_err(|e| ProtoError::new("bad_params", e))?,
        login_id: target_login.clone(),
    };
    let wire_channel = match profile.as_ref() {
        Some(profile) => profile.wire_channel(kind, &spec.conversation.peer),
        None => spec.conversation.wire_channel(catalog),
    };
    let group_id = if kind == ConversationKind::Group {
        Some(spec.conversation.peer.clone())
    } else {
        None
    };
    let user_id = if kind == ConversationKind::Private {
        Some(spec.conversation.peer.clone())
    } else {
        None
    };

    // cross 判定使用规范身份，避免 private:123 与 123 被误判。
    let grant_is_group = grant.is_group_context()
        || (grant.channel_id.ends_with("@chatroom") && grant.topic != "init");
    let grant_peer: Option<String> = if grant.is_group_context() {
        grant
            .group_id
            .as_deref()
            .map(|g| strip_group_prefix(g).to_string())
    } else if !grant.channel_id.is_empty() && grant.topic != "init" {
        Some(strip_private_prefix(&grant.channel_id).to_string())
    } else {
        None
    };
    let same_platform = platform == grant_platform;
    let same_account = target_login.as_deref().is_none_or(|l| l == grant.login_id);
    let cross = if !same_platform || !same_account {
        true
    } else {
        match grant_peer {
            Some(gp) => {
                !(grant_is_group == (kind == ConversationKind::Group)
                    && gp == spec.conversation.peer
                    || (wire_channel == grant.channel_id
                        && grant_is_group == (kind == ConversationKind::Group)))
            }
            None => wire_channel != grant.channel_id,
        }
    };
    if cross {
        let allowed = target_allowed(
            grant,
            kind,
            &spec.conversation.peer,
            &wire_channel,
            &platform,
            catalog,
        ) || ctx.manifest_permissions.iter().any(|p| p == "broadcast");
        if !allowed {
            let code = if platform != grant_platform {
                "cross_platform_denied"
            } else {
                "cross_channel_denied"
            };
            return Err(ProtoError::new(
                code,
                "target channel is outside this invocation grant",
            ));
        }
    }
    Ok(Target {
        channel: wire_channel,
        group_id,
        user_id,
        cross,
        platform: platform.clone(),
        login_id: target_login.unwrap_or_else(|| {
            if platform == grant_platform {
                grant.login_id.clone()
            } else {
                String::new()
            }
        }),
        kind,
        peer: spec.conversation.peer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> PlatformCatalog {
        let mut c = PlatformCatalog::new();
        for login in [
            serde_json::json!({"platform":"red","adapter":"satori-qq","platform_profile":{"aliases":["qq","red"],"private_prefix":"private:","group_prefix":"","avatar_template":"https://q.qlogo.cn/headimg_dl?dst_uin={id}&spec=640","self_chat":"self_id","peer_reject_prefixes":["wxid_","gh_"],"peer_reject_suffixes":["@chatroom"]}}),
            serde_json::json!({"platform":"wechat","adapter":"satori-wx","platform_profile":{"aliases":["wx","wechat"],"private_prefix":"","group_prefix":"","avatar_template":null,"self_chat":"filehelper"}}),
        ] {
            c.register(PlatformProfile::from_login(&login).unwrap());
        }
        c
    }

    fn grant() -> Grant {
        Grant {
            feature: "echo".into(),
            package_id: "echo".into(),
            worker_id: 1,
            generation: 1,
            login_id: "red:100".into(),
            platform: "red".into(),
            adapter: "satori-qq".into(),
            self_id: "100".into(),
            channel_id: "g1".into(),
            group_id: Some("g1".into()),
            actor: Actor {
                user_id: "u1".into(),
                login_id: "red:100".into(),
                platform: "red".into(),
                channel_id: "g1".into(),
                group_id: Some("g1".into()),
                on_behalf_of: None,
                call_chain: vec![],
            },
            event_id: "e1".into(),
            topic: "message.created".into(),
            trigger_message_id: "m1".into(),
            allowed_targets: vec!["wechat:private:wxid_a".into()],
            created_at: 1,
            job_id: None,
            deadline_at_ms: 0,
            session_id: "s1".into(),
            session_epoch: 1,
        }
    }

    #[test]
    fn target_within_grant_and_explicit_cross_platform() {
        let catalog = catalog();
        let g = grant();
        let perms = vec!["send_message".to_string(), "broadcast".to_string()];
        let ctx = ResolveContext {
            manifest_permissions: &perms,
            grant: &g,
            catalog: &catalog,
        };
        let t = resolve_target(&ctx, &json!({"text": "hi", "channel_id": "g1"})).unwrap();
        assert_eq!(t.channel, "g1");
        assert!(!t.cross);
        let cross = resolve_target(
            &ctx,
            &json!({"channel_id": "wxid_a", "target_type": "private", "platform": "wx"}),
        )
        .unwrap();
        assert_eq!(cross.channel, "wxid_a");
        assert_eq!(cross.platform, "wechat");
        assert!(cross.cross);
    }

    #[test]
    fn missing_platform_and_wrong_account_are_rejected() {
        let catalog = catalog();
        let g = grant();
        let perms = vec!["send_message".to_string()];
        let ctx = ResolveContext {
            manifest_permissions: &perms,
            grant: &g,
            catalog: &catalog,
        };
        let err =
            resolve_target(&ctx, &json!({"channel_id": "g1", "platform": "wechat"})).unwrap_err();
        assert_eq!(err.code, "cross_platform_denied");
        let err =
            resolve_target(&ctx, &json!({"channel_id": "g1", "login_id": "red:200"})).unwrap_err();
        assert_eq!(err.code, "cross_account_denied");
    }

    #[test]
    fn self_private_target_uses_platform_profile() {
        let catalog = catalog();
        let mut g = grant();
        g.platform = "wechat".into();
        g.adapter = "satori-wx".into();
        g.login_id = "wechat:wxid_bot".into();
        g.self_id = "wxid_bot".into();
        g.channel_id = "room@chatroom".into();
        g.group_id = Some("room@chatroom".into());
        g.allowed_targets = vec!["wechat:private:filehelper".into()];
        let perms = vec!["send_message".to_string()];
        let ctx = ResolveContext {
            manifest_permissions: &perms,
            grant: &g,
            catalog: &catalog,
        };
        let t = resolve_target(
            &ctx,
            &json!({"target_type": "private", "user_id": "wxid_bot", "channel_id": "filehelper"}),
        )
        .unwrap();
        assert_eq!(t.channel, "filehelper");
        assert_eq!(t.user_id.as_deref(), Some("filehelper"));
    }

    #[test]
    fn scope_matching_uses_contract() {
        let catalog = catalog();
        assert!(acumen_contract::scope_entry_matches(
            "qq:group:1",
            "red",
            true,
            &["1"],
            &catalog
        ));
    }
}
