use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;

static RECENT: Mutex<VecDeque<Value>> = Mutex::new(VecDeque::new());

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn value_id(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn payload_str(payload: &Value, pointers: &[&str]) -> String {
    for pointer in pointers {
        if let Some(value) = payload.pointer(pointer) {
            let text = value_id(value);
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    String::new()
}

fn attr_value(tag: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let start = tag.find(&needle)? + needle.len();
    let rest = tag[start..].trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' {
        return None;
    }
    let body = &rest[1..];
    let end = body.find(quote)?;
    Some(body[..end].to_string())
}

fn parse_at_tags(content: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find("<at") {
        let after = &rest[start + 3..];
        let Some(end) = after.find('>') else {
            break;
        };
        let tag = &after[..end];
        let id = attr_value(tag, "id")
            .or_else(|| attr_value(tag, "qq"))
            .unwrap_or_default();
        if !id.is_empty() && !id.eq_ignore_ascii_case("all") {
            let name = attr_value(tag, "name").unwrap_or_default();
            out.push((name, id));
        }
        rest = &after[end + 1..];
    }
    out
}

fn mention_list(event: &EventEnvelope) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(segments) = event.segments.as_array() {
        for segment in segments {
            if segment.get("type").and_then(Value::as_str) != Some("at") {
                continue;
            }
            let data = segment.get("data").unwrap_or(&Value::Null);
            let id = data
                .get("id")
                .or_else(|| data.get("qq"))
                .map(value_id)
                .unwrap_or_default();
            if id.is_empty() || id.eq_ignore_ascii_case("all") {
                continue;
            }
            let name = data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !out.iter().any(|(_, seen)| seen == &id) {
                out.push((name, id));
            }
        }
    }
    if out.is_empty() {
        if let Some(content) = event
            .payload
            .pointer("/message/content")
            .and_then(Value::as_str)
        {
            for (name, id) in parse_at_tags(content) {
                if !out.iter().any(|(_, seen)| seen == &id) {
                    out.push((name, id));
                }
            }
        }
    }
    out
}

fn id_lines(items: &[(String, String)]) -> String {
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    for (name, id) in items {
        if id.trim().is_empty() {
            continue;
        }
        let line = if name.is_empty() {
            format!("ID：{id}")
        } else {
            format!("{name}（{id}）")
        };
        if seen.insert(line.clone()) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

fn record_lookup(event: &EventEnvelope) {
    let group = event.group_id.clone().filter(|g| !g.is_empty());
    let channel = event.channel_id.clone();
    let id = if !channel.is_empty() {
        channel.clone()
    } else if let Some(group) = group.clone() {
        group
    } else {
        event.user_id.clone()
    };
    let channel_name = payload_str(&event.payload, &["/channel/name"]);
    let group_name = payload_str(&event.payload, &["/guild/name"]);
    let sender_name = payload_str(
        &event.payload,
        &["/member/nick", "/member/user/name", "/user/name"],
    );
    let name = if !channel_name.is_empty() {
        channel_name
    } else if !group_name.is_empty() {
        group_name
    } else {
        sender_name
    };
    if let Ok(mut list) = RECENT.lock() {
        list.retain(|value| {
            value.get("platform").and_then(Value::as_str) != Some(event.platform.as_str())
                || value.get("account").and_then(Value::as_str) != Some(event.self_id.as_str())
                || value.get("id").and_then(Value::as_str) != Some(id.as_str())
        });
        list.push_front(json!({
            "platform": event.platform,
            "account": event.self_id,
            "name": name,
            "id": id,
            "channel": channel,
            "group": group,
            "user": event.user_id,
            "kind": if group_available(event) { "group" } else { "user" },
        }));
        list.truncate(20);
    }
}

fn group_available(event: &EventEnvelope) -> bool {
    event
        .group_id
        .as_deref()
        .is_some_and(|group| !group.is_empty())
}

fn build_reply(event: &EventEnvelope) -> String {
    let in_group = group_available(event);
    let channel_name = payload_str(&event.payload, &["/channel/name"]);
    let group_name = payload_str(&event.payload, &["/guild/name"]);
    let sender_name = payload_str(
        &event.payload,
        &["/member/nick", "/member/user/name", "/user/name"],
    );
    let mut items: Vec<(String, String)> = Vec::new();
    items.push(("频道 ID".to_string(), event.channel_id.clone()));
    if in_group {
        if let Some(group_id) = event.group_id.as_ref().filter(|g| !g.is_empty()) {
            let title = if group_name.is_empty() {
                "群组".to_string()
            } else {
                format!("群组 {group_name}")
            };
            items.push((title, group_id.clone()));
        }
        if !channel_name.is_empty() && channel_name != event.group_id.clone().unwrap_or_default() {
            items.push(("子频道".to_string(), channel_name));
        }
    } else {
        let user = if event.user_id.is_empty() {
            event.channel_id.clone()
        } else {
            event.user_id.clone()
        };
        items.push(("用户 ID".to_string(), user));
    }
    let sender = if sender_name.is_empty() {
        "发送人".to_string()
    } else {
        format!("发送人 {sender_name}")
    };
    items.push((sender, event.user_id.clone()));
    items.push(("消息 ID".to_string(), event.message_id.clone()));
    items.push(("登录账号".to_string(), event.self_id.clone()));
    if let Some(reply_to) = event.reply_to.as_ref().filter(|id| !id.is_empty()) {
        items.push(("被引用".to_string(), reply_to.clone()));
    }
    for (name, id) in mention_list(event) {
        let label = if name.is_empty() {
            "被 @".to_string()
        } else {
            format!("被 @{name}")
        };
        items.push((label, id));
    }
    let platform = if event.platform.is_empty() {
        "unknown"
    } else {
        &event.platform
    };
    let adapter = if event.adapter.is_empty() {
        "unknown"
    } else {
        &event.adapter
    };
    format!(
        "{platform} · {adapter} · {}\n{}",
        if in_group { "群聊" } else { "私聊" },
        id_lines(&items)
    )
}

struct ChannelInfo;

#[async_trait::async_trait]
impl Plugin for ChannelInfo {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("channel_info manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if cmd.name != "频道ID" && cmd.name != "排序ID" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        record_lookup(&event);
        let reply = build_reply(&event);
        match ctx.send_text(&reply).await {
            Ok(receipt) => ctx.log(
                "info",
                &format!("channel_info sent {}", receipt.message_ids.join(",")),
            ),
            Err(error) => ctx.log("error", &format!("channel_info send failed: {error}")),
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, acumen_proto::ProtoError> {
        if panel != "channel_info_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let recent: Vec<Value> = RECENT
            .lock()
            .map(|list| list.iter().cloned().collect())
            .unwrap_or_default();
        Ok(json!({
            "panel": "channel_info_console",
            "enabled": cfg_bool(&cfg, "enabled", true),
            "commands": ["频道ID", "排序ID"],
            "recent": recent,
            "recent_count": recent.len(),
            "summary": format!("最近查询 {} 条", recent.len()),
        }))
    }

    async fn on_panel_action(
        &self,
        _ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, acumen_proto::ProtoError> {
        if panel != "channel_info_console" {
            return Err(acumen_proto::ProtoError::new("not_found", "unknown panel"));
        }
        if action == "clear_recent" {
            let cleared = RECENT
                .lock()
                .map(|mut list| {
                    let count = list.len();
                    list.clear();
                    count
                })
                .unwrap_or(0);
            return Ok(json!({ "ok": true, "cleared": cleared }));
        }
        Err(acumen_proto::ProtoError::new(
            "unknown_action",
            format!("unknown action {action}"),
        ))
    }
}

fn main() {
    acumen_sdk::run(ChannelInfo);
}
