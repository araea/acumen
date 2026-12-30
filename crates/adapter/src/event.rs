//! 适配器事件归一：把线上的 Satori 事件转换为宿主统一事件模型。
//!
//! 事件身份（platform/adapter/self_id/login_id/session）由连接身份校验后注入，
//! 不接受事件自报的跨账号身份；平台专用扩展字段在进入插件层前剥离。

use crate::content::parse_content;
use acumen_bus::BusEvent;
use acumen_contract::PlatformProfile;
use acumen_contract::identity::{AccountIdentity, SessionStamp};
use acumen_sdk::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InboundEvent {
    pub topic: String,
    pub event_id: String,
    pub platform: String,
    pub adapter: String,
    pub login_id: String,
    pub self_id: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub user_id: String,
    pub message_id: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub segments: Value,
    pub raw: Value,
    pub timestamp: i64,
    pub received_at: u64,
    pub is_self: bool,
    #[serde(default)]
    pub manual_self: bool,
    pub actor: Option<Actor>,
    pub call_chain: Vec<String>,
    #[serde(default)]
    pub skip_features: Vec<String>,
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

impl InboundEvent {
    pub fn is_group(&self) -> bool {
        self.group_id.as_deref().is_some_and(|g| !g.is_empty())
    }
    pub fn has_link(&self) -> bool {
        acumen_video_links::text_has_link(&self.text)
            || self.segments.as_array().is_some_and(|items| {
                items.iter().any(|seg| {
                    let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
                    matches!(kind, "link" | "url")
                        || acumen_video_links::is_card_segment_type(kind)
                        || (kind == "forward"
                            && seg
                                .pointer("/data/id")
                                .and_then(Value::as_str)
                                .is_some_and(|id| !id.is_empty()))
                })
            })
    }
    pub fn scope_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        if let Some(group) = &self.group_id {
            ids.push(group.clone());
        }
        if !self.channel_id.is_empty() && !ids.contains(&self.channel_id) {
            ids.push(self.channel_id.clone());
        }
        if !self.is_group() && !self.user_id.is_empty() {
            ids.push(self.user_id.clone());
        }
        ids
    }
}

impl BusEvent for InboundEvent {
    fn login_id(&self) -> &str {
        &self.login_id
    }
    fn channel_id(&self) -> &str {
        &self.channel_id
    }
    fn session_id(&self) -> &str {
        &self.session_id
    }
    fn session_epoch(&self) -> u32 {
        self.session_epoch
    }
    fn sequence(&self) -> u64 {
        self.sequence
    }
    fn event_id(&self) -> &str {
        &self.event_id
    }
    fn mark_late(&mut self) {
        self.late_session = true;
    }
}

fn id_val(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn sanitize_raw(body: &Value) -> Value {
    let mut raw = body.clone();
    if let Some(obj) = raw.as_object_mut() {
        // 平台内核扩展只留在适配器内部；插件只读取标准事件字段。
        obj.remove("platform_extension");
        obj.remove("platform_raw");
        obj.remove("native_extension");
        obj.retain(|key, _| !key.starts_with("satori_"));
    }
    raw
}

/// 归一一条事件。`identity` 是事件所属登录（已由连接表校验）；`fallback` 是连接会话兜底。
pub fn normalize_event(
    body: &Value,
    identity: &AccountIdentity,
    fallback: &SessionStamp,
    profile: Option<&PlatformProfile>,
) -> Result<InboundEvent, String> {
    let event_type = body
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let guild = body.get("guild").cloned().unwrap_or(Value::Null);
    let channel = body.get("channel").cloned().unwrap_or(Value::Null);
    let user = body.get("user").cloned().unwrap_or(Value::Null);
    let member = body.get("member").cloned().unwrap_or(Value::Null);
    let guild_id = id_val(guild.get("id").unwrap_or(&Value::Null));
    let mut channel_id = id_val(channel.get("id").unwrap_or(&Value::Null));
    let ch_type = channel.get("type").and_then(Value::as_i64);
    let prefix_private = profile
        .map(|p| !p.private_prefix.is_empty() && channel_id.starts_with(&p.private_prefix))
        .unwrap_or(false);
    let explicit_private = channel_id.starts_with("private:")
        || channel_id.starts_with("user:")
        || ch_type == Some(1)
        || prefix_private;
    let has_parent = channel
        .get("parent_id")
        .is_some_and(|v| !v.is_null() && id_val(v) != channel_id);
    let is_group_hint = ch_type == Some(0)
        || has_parent
        || (!guild_id.is_empty() && !explicit_private && ch_type != Some(1));
    let group_id = if explicit_private {
        None
    } else if !guild_id.is_empty() {
        Some(guild_id)
    } else if is_group_hint {
        Some(channel_id.clone())
    } else {
        None
    };
    if channel_id.is_empty() {
        channel_id = group_id.clone().unwrap_or_default();
    }
    let mut user_id = id_val(body.get("actual_user_id").unwrap_or(&Value::Null));
    if user_id.is_empty() {
        user_id = id_val(
            user.get("id")
                .or_else(|| member.pointer("/user/id"))
                .unwrap_or(&Value::Null),
        );
    }
    let platform = identity.platform.clone();
    let self_id = identity.self_id.clone();
    let login_id = identity.login_id.clone();
    let session = SessionStamp::from_section(body).unwrap_or_else(|| {
        SessionStamp::new(
            fallback.session_id.clone(),
            fallback.session_epoch,
            fallback.sequence,
        )
    });
    let mut parsed_reply: Option<String> = None;
    let (topic, message_id, text, segments) = if event_type == "message-created" {
        let message = body.get("message").cloned().unwrap_or(Value::Null);
        let content = message.get("content").and_then(Value::as_str).unwrap_or("");
        let (text, segments, reply) = parse_content(content);
        parsed_reply = reply;
        let mid = id_val(message.get("id").unwrap_or(&Value::Null));
        ("message.created".to_string(), mid, text, segments)
    } else {
        let topic = match event_type {
            "message-deleted" => "message.recalled".to_string(),
            "guild-member-added" => "notice.group_increase".to_string(),
            "guild-member-removed" => "notice.group_decrease".to_string(),
            "guild-member-updated"
                if body
                    .get("event_subtype")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s == "mute")
                    || body
                        .get("_type")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.ends_with("/mute")) =>
            {
                "notice.group_ban".to_string()
            }
            "guild-added" => "notice.group_added".to_string(),
            "guild-removed" => "notice.group_removed".to_string(),
            "friend-added" => "notice.friend_added".to_string(),
            "friend-removed" => "notice.friend_removed".to_string(),
            "guild-request" => "request.group".to_string(),
            "guild-member-request" => "request.group".to_string(),
            "friend-request" => "request.friend".to_string(),
            other => format!("event.{}", other.replace('-', ".")),
        };
        let mid = id_val(body.pointer("/message/id").unwrap_or(&Value::Null));
        (topic, mid, String::new(), Value::Null)
    };
    let raw_ts = body
        .get("timestamp")
        .and_then(Value::as_i64)
        .or_else(|| body.get("timestamp_ms").and_then(Value::as_i64))
        .unwrap_or(0);
    let timestamp = if raw_ts > 1_000_000_000_000 {
        raw_ts / 1000
    } else {
        raw_ts
    };
    let sn = body
        .get("sequence")
        .and_then(Value::as_u64)
        .or_else(|| body.get("sn").and_then(Value::as_u64))
        .unwrap_or(session.sequence);
    // 事件 ID 必须带会话纪元作用域：重连后序号重置不能撞上旧会话的 ID。
    let event_id = format!(
        "{login_id}:{sn}:{event_type}:{message_id}:{}:{}",
        session.session_id, session.session_epoch
    );
    let manual_self = body
        .get("manual_self")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_self = event_type == "message-created" && user_id == self_id && !manual_self;
    let echo_of = body
        .get("idempotency_key")
        .or_else(|| body.get("echo_of"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let user_official = body
        .get("user_official")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || profile.map(|p| p.is_official(&user_id)).unwrap_or(false);
    Ok(InboundEvent {
        topic,
        event_id,
        platform,
        adapter: identity.adapter.clone(),
        login_id,
        self_id,
        channel_id,
        group_id,
        user_id,
        message_id,
        text,
        reply_to: parsed_reply,
        segments,
        raw: sanitize_raw(body),
        timestamp,
        received_at: crate::now_ms(),
        is_self,
        manual_self,
        actor: None,
        call_chain: Vec::new(),
        skip_features: Vec::new(),
        session_id: session.session_id,
        session_epoch: session.session_epoch,
        sequence: sn,
        echo_of,
        late_session: false,
        user_official,
    })
}

/// 从标准消息段/文本生成回声匹配用的媒体指纹，避免插件/宿主各自猜测平台文本格式。
pub fn echo_media_fingerprint(segments: &Value, text: &str) -> String {
    if !text.trim().is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    if let Some(items) = segments.as_array() {
        for seg in items {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data").cloned().unwrap_or(Value::Null);
            let summary = data
                .get("summary")
                .and_then(Value::as_str)
                .or_else(|| data.get("name").and_then(Value::as_str))
                .unwrap_or("");
            let src = data
                .get("src")
                .or_else(|| data.get("file"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if matches!(
                kind,
                "image" | "mface" | "video" | "audio" | "file" | "face"
            ) {
                parts.push(json!({"type": kind, "summary": summary, "src": src}));
            }
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        Value::Array(parts).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use acumen_contract::SessionEpoch;

    fn id() -> AccountIdentity {
        AccountIdentity::new(
            "red",
            "satori-qq",
            "100",
            SessionEpoch {
                id: "s1".into(),
                epoch: 3,
            },
        )
        .unwrap()
    }

    #[test]
    fn event_identity_comes_from_connection_and_platform_ext_stripped() {
        let body = json!({
            "type": "message-created", "sn": 9,
            "login": {"platform": "wechat", "user": {"id": "other"}},
            "user": {"id": "u1"}, "channel": {"id": "private:u1", "type": 1},
            "message": {"id": "m1", "content": "hi <satori-qq:json data=\"{}\"/>"},
            "manual_self": true,
            "session": {"id": "s1", "epoch": 3}, "sequence": 9
        });
        let ev = normalize_event(&body, &id(), &SessionStamp::new("s1", 3, 9), None).unwrap();
        assert_eq!(ev.login_id, "red:100");
        assert_eq!(ev.platform, "red");
        assert_eq!(ev.adapter, "satori-qq");
        assert_eq!(ev.channel_id, "private:u1");
        assert_eq!(ev.group_id, None);
        assert!(ev.manual_self);
        assert!(!ev.is_self);
        assert!(ev.raw.get("satori_qq").is_none());
        assert!(ev.raw.get("platform_extension").is_none());
        assert_eq!(ev.session_epoch, 3);
        assert_eq!(ev.sequence, 9);
    }

    #[test]
    fn self_message_is_echo_unless_manual() {
        let body = json!({
            "type": "message-created", "sn": 10,
            "user": {"id": "100"}, "channel": {"id": "g1", "type": 0},
            "guild": {"id": "g1"},
            "message": {"id": "m2", "content": "echo"}
        });
        let ev = normalize_event(&body, &id(), &SessionStamp::new("s1", 3, 10), None).unwrap();
        assert!(ev.is_self);
        assert!(!ev.manual_self);
        let mut manual = body.clone();
        manual["manual_self"] = json!(true);
        let ev = normalize_event(&manual, &id(), &SessionStamp::new("s1", 3, 11), None).unwrap();
        assert!(ev.manual_self);
        assert!(!ev.is_self);
    }

    #[test]
    fn official_bot_flag_survives_satori_event_normalization() {
        let body = json!({
            "type": "message-created", "sn": 12,
            "user": {"id": "4011390340"}, "channel": {"id": "g1", "type": 0},
            "guild": {"id": "g1"}, "user_official": true,
            "message": {"id": "m-official", "content": "![x](https://qqbot.ugcimg.cn/1/a)"}
        });
        let ev = normalize_event(&body, &id(), &SessionStamp::new("s1", 3, 12), None).unwrap();
        assert!(ev.user_official);
        let mut profile = PlatformProfile::default();
        profile.platform = "red".into();
        profile.adapter = "satori-qq".into();
        profile.official_prefixes = vec!["openim".into()];
        profile.official_numeric_prefixes = vec!["3889".into()];
        let mut legacy = body.clone();
        legacy.as_object_mut().unwrap().remove("user_official");
        legacy["user"]["id"] = json!("3889001246");
        let ev = normalize_event(
            &legacy,
            &id(),
            &SessionStamp::new("s1", 3, 13),
            Some(&profile),
        )
        .unwrap();
        assert!(ev.user_official);
    }

    #[test]
    fn media_fingerprint_extracts_non_text_elements() {
        let segments =
            json!([{"type":"image","data":{"src":"internal:x/1/a.png","summary":"[图片]"}}]);
        let fp = echo_media_fingerprint(&segments, "");
        assert!(fp.contains("internal:x/1/a.png"));
        assert!(echo_media_fingerprint(&segments, "caption").is_empty());
    }
}
