use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{json, Map, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const SETTING_KEYS: [&str; 4] = ["enabled", "targets", "exclude_users", "include_media"];

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn list_strings(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else { return Vec::new(); };
    if let Some(text) = value.as_str() {
        let text = text.trim();
        return if text.is_empty() { Vec::new() } else { vec![text.to_string()] };
    }
    let Some(items) = value.as_array() else { return Vec::new(); };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let text = item
            .as_str()
            .or_else(|| item.get("target").and_then(Value::as_str))
            .or_else(|| item.get("id").and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        if !text.is_empty() && !out.iter().any(|seen| seen == text) {
            out.push(text.to_string());
        }
    }
    out
}

fn cfg_targets(cfg: &Value) -> Vec<String> {
    list_strings(cfg.get("targets"))
}

fn cfg_exclude(cfg: &Value) -> Vec<String> {
    list_strings(cfg.get("exclude_users"))
}

fn value_id(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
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

fn hash_hex(seed: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

fn clip_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

fn parse_target(raw: &str) -> (String, Option<String>) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("group:") {
        let id = rest.trim();
        return (id.to_string(), Some(id.to_string()));
    }
    if let Some(rest) = raw.strip_prefix("user:") {
        let id = rest.trim();
        return (id.to_string(), None);
    }
    if raw.ends_with("@chatroom") {
        return (raw.to_string(), Some(raw.to_string()));
    }
    (raw.to_string(), None)
}

async fn effective_config(ctx: &PluginContext) -> Value {
    let mut cfg = ctx.config();
    if !cfg.is_object() {
        cfg = json!({});
    }
    if let Ok(Some(Value::Object(settings))) = ctx.kv_get("settings").await {
        if let Some(obj) = cfg.as_object_mut() {
            for key in SETTING_KEYS {
                if let Some(value) = settings.get(key) {
                    obj.insert(key.to_string(), value.clone());
                }
            }
        }
    }
    cfg
}

async fn update_settings(ctx: &PluginContext, updates: &[(&str, Value)]) -> Result<(), ProtoError> {
    let mut obj = match ctx.kv_get("settings").await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    };
    for (key, value) in updates {
        obj.insert((*key).to_string(), value.clone());
    }
    ctx.kv_set("settings", Value::Object(obj)).await
}

async fn send_to_target(
    ctx: &PluginContext,
    raw: &str,
    text: &str,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let (channel, group) = parse_target(raw);
    let mut params = Map::new();
    params.insert("text".into(), json!(clip_text(text, 19_000)));
    params.insert("channel_id".into(), json!(channel));
    if let Some(group) = group {
        params.insert("group_id".into(), json!(group));
    } else {
        params.insert("user_id".into(), json!(channel));
    }
    params.insert("op_id".into(), json!(op_id));
    ctx.call_timeout("send_message", Value::Object(params), 25_000).await
}

async fn send_reply(
    ctx: &PluginContext,
    event: &EventEnvelope,
    text: &str,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let channel = if !event.channel_id.is_empty() {
        event.channel_id.clone()
    } else if let Some(group) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        group.to_string()
    } else {
        event.user_id.clone()
    };
    let mut params = Map::new();
    params.insert("text".into(), json!(clip_text(text, 19_000)));
    params.insert("channel_id".into(), json!(channel));
    if let Some(group) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        params.insert("group_id".into(), json!(group));
    } else {
        let user = if !event.user_id.is_empty() { &event.user_id } else { &channel };
        params.insert("user_id".into(), json!(user));
    }
    params.insert("op_id".into(), json!(op_id));
    ctx.call_timeout("send_message", Value::Object(params), 25_000).await
}

fn decode_entities(input: &str) -> String {
    input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn parse_message_content(content: &str) -> (String, Vec<String>) {
    if !content.contains('<') {
        return (decode_entities(content.trim()), Vec::new());
    }
    let mut text = String::new();
    let mut media: Vec<String> = Vec::new();
    let mut rest = content;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('>') else {
            text.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let tag = &after[..end];
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/' || c == ';')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match name.as_str() {
            "img" | "image" => media.push("[图片]".to_string()),
            "video" => media.push("[视频]".to_string()),
            "audio" | "record" => media.push("[语音]".to_string()),
            "file" => media.push("[文件]".to_string()),
            "face" => media.push("[表情]".to_string()),
            _ => {}
        }
        rest = &after[end + 1..];
    }
    text.push_str(rest);
    (decode_entities(text.trim()), media)
}

#[derive(Default)]
struct Original {
    sender: String,
    text: String,
    media: Vec<String>,
}

fn extract_sender(payload: &Value, fallback: &str) -> String {
    let sender = payload_str(
        payload,
        &[
            "/message/user/id",
            "/message/author/id",
            "/message/sender/id",
            "/message/member/user/id",
            "/message/user_id",
            "/message/author_id",
            "/sender/id",
            "/author/id",
            "/user/id",
        ],
    );
    if !sender.is_empty() {
        sender
    } else {
        fallback.to_string()
    }
}

fn direct_original(event: &EventEnvelope) -> Option<Original> {
    let mut content = String::new();
    for pointer in ["/message/content", "/message/text", "/content", "/text"] {
        if let Some(value) = event.payload.pointer(pointer) {
            if let Some(s) = value.as_str() {
                if !s.trim().is_empty() {
                    content = s.to_string();
                    break;
                }
            }
        }
    }
    if content.is_empty() {
        return None;
    }
    let (text, media) = parse_message_content(&content);
    Some(Original {
        sender: extract_sender(&event.payload, &event.user_id),
        text,
        media,
    })
}

fn segment_label(segment: &Value) -> Option<String> {
    let kind = segment.get("type").and_then(Value::as_str)?;
    match kind {
        "image" => Some("[图片]".to_string()),
        "video" => Some("[视频]".to_string()),
        "audio" | "voice" => Some("[语音]".to_string()),
        "file" => Some("[文件]".to_string()),
        "face" => Some("[表情]".to_string()),
        _ => None,
    }
}

async fn history_original(ctx: &PluginContext, recalled_id: &str) -> Option<Original> {
    let response = match ctx.history_query(json!({"limit": 200})).await {
        Ok(value) => value,
        Err(error) => {
            ctx.log("warn", &format!("anti_recall history_query failed: {error}"));
            return None;
        }
    };
    let messages = response.get("messages").and_then(Value::as_array)?;
    for message in messages.iter().rev() {
        let id = message
            .get("message_id")
            .or_else(|| message.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if id != recalled_id {
            continue;
        }
        let sender = message
            .get("user_id")
            .or_else(|| message.get("sender_id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let text = message
            .get("text")
            .or_else(|| message.get("content"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let media = message
            .get("segments")
            .and_then(Value::as_array)
            .map(|segments| segments.iter().filter_map(segment_label).collect())
            .unwrap_or_default();
        return Some(Original { sender, text, media });
    }
    None
}

async fn load_recent(ctx: &PluginContext) -> Vec<Value> {
    match ctx.kv_get("stats").await {
        Ok(Some(Value::Array(items))) => items,
        _ => Vec::new(),
    }
}

async fn save_recent(ctx: &PluginContext, record: Value) {
    let mut items = load_recent(ctx).await;
    items.insert(0, record);
    items.truncate(50);
    if let Err(error) = ctx.kv_set("stats", Value::Array(items)).await {
        ctx.log("warn", &format!("anti_recall save stats failed: {error}"));
    }
}

fn build_forward_text(original: &Original, include_media: bool) -> String {
    let sender = if original.sender.trim().is_empty() {
        "未知".to_string()
    } else {
        original.sender.trim().to_string()
    };
    let mut lines: Vec<String> = vec![
        "防撤回记录".to_string(),
        format!("发送者：{sender}"),
        "原文：".to_string(),
    ];
    let text = original.text.trim();
    if !text.is_empty() {
        lines.push(text.to_string());
    }
    if include_media {
        for item in &original.media {
            lines.push(item.clone());
        }
    }
    if lines.len() == 3 {
        lines.push("（无文字内容）".to_string());
    }
    lines.join("\n")
}

async fn handle_recalled(ctx: &PluginContext, event: &EventEnvelope, cfg: &Value) {
    if !cfg_bool(cfg, "enabled", true) {
        return;
    }
    let targets = cfg_targets(cfg);
    if targets.is_empty() {
        ctx.log("info", "anti_recall skipped: no targets configured");
        return;
    }
    let recalled_id = if !event.message_id.is_empty() {
        event.message_id.clone()
    } else {
        payload_str(&event.payload, &["/message/id", "/message_id"])
    };
    if recalled_id.is_empty() {
        ctx.log("warn", "anti_recall skipped: missing recalled message id");
        return;
    }
    let include_media = cfg_bool(cfg, "include_media", true);
    let original = if let Some(original) = direct_original(event) {
        original
    } else {
        match history_original(ctx, &recalled_id).await {
            Some(original) => original,
            None => {
                ctx.log("info", &format!("anti_recall original not found for {recalled_id}"));
                return;
            }
        }
    };
    let exclude = cfg_exclude(cfg);
    let sender = if original.sender.trim().is_empty() {
        event.user_id.clone()
    } else {
        original.sender.trim().to_string()
    };
    if !sender.is_empty() && exclude.iter().any(|user| user == &sender) {
        ctx.log("info", &format!("anti_recall skipped excluded user {sender}"));
        return;
    }
    let text = build_forward_text(&original, include_media);
    let mut sent: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for target in &targets {
        let seed = format!("{target}|{recalled_id}|{}", event.event_id);
        let op_id = format!("anti_recall:{}", hash_hex(&seed));
        match send_to_target(ctx, target, &text, &op_id).await {
            Ok(_) => sent.push(target.clone()),
            Err(error) => {
                let message = format!("{target}: {error}");
                ctx.log("warn", &format!("anti_recall send failed: {message}"));
                errors.push(message);
            }
        }
    }
    let record = json!({
        "timestamp": now_secs(),
        "message_id": recalled_id,
        "sender": sender,
        "text": original.text,
        "media": original.media,
        "targets": targets,
        "sent": sent,
        "errors": errors,
        "group_id": event.group_id,
    });
    save_recent(ctx, record).await;
}

async fn status_text(ctx: &PluginContext) -> String {
    let cfg = effective_config(ctx).await;
    let enabled = cfg_bool(&cfg, "enabled", true);
    let targets = cfg_targets(&cfg);
    let exclude = cfg_exclude(&cfg);
    let include_media = cfg_bool(&cfg, "include_media", true);
    let recent = load_recent(ctx).await.len();
    let targets_text = if targets.is_empty() { "（未配置）".to_string() } else { targets.join("、") };
    let exclude_text = if exclude.is_empty() { "（无）".to_string() } else { exclude.join("、") };
    format!(
        "防撤回：{}\n目标：{}\n排除用户：{}\n包含媒体：{}\n最近转发记录：{} 条\n用法：防撤回 [开启|关闭|目标 添加/删除 <target>|状态]",
        if enabled { "开启" } else { "关闭" },
        targets_text,
        exclude_text,
        if include_media { "是" } else { "否" },
        recent
    )
}

async fn add_target(ctx: &PluginContext, raw: &str) -> String {
    let target = raw.trim();
    if target.is_empty() {
        return "empty target".to_string();
    }
    let cfg = effective_config(ctx).await;
    let mut targets = cfg_targets(&cfg);

    if targets.iter().any(|existing| existing == target) {
        return format!("target exists: {target}");
    }
    targets.push(target.to_string());
    match update_settings(ctx, &[("targets", json!(targets))]).await {
        Ok(_) => format!("target added: {target}"),
        Err(error) => format!("add target failed: {error}"),
    }
}

async fn remove_target(ctx: &PluginContext, raw: &str) -> String {
    let target = raw.trim();
    if target.is_empty() {
        return "empty target".to_string();
    }
    let cfg = effective_config(ctx).await;
    let targets = cfg_targets(&cfg);
    if !targets.iter().any(|existing| existing == target) {
        return format!("target missing: {target}");
    }

    let next: Vec<String> = targets
        .into_iter()
        .filter(|existing| existing != target)
        .collect();
    match update_settings(ctx, &[("targets", json!(next))]).await {
        Ok(_) => format!("target removed: {target}"),
        Err(error) => format!("remove target failed: {error}"),
    }
}

async fn run_command(ctx: &PluginContext, args: &str) -> String {
    let tokens: Vec<&str> = args.split_whitespace().collect();
    if tokens.is_empty() || matches!(tokens[0], "状态" | "status") {
        return status_text(ctx).await;
    }
    match tokens[0] {
        "开启" | "enable" | "on" => {
            match update_settings(ctx, &[("enabled", json!(true))]).await {
                Ok(_) => "防撤回已开启".to_string(),
                Err(error) => format!("开启失败: {error}"),
            }
        }

        "关闭" | "disable" | "off" => {
            match update_settings(ctx, &[("enabled", json!(false))]).await {
                Ok(_) => "防撤回已关闭".to_string(),
                Err(error) => format!("关闭失败: {error}"),
            }
        }
        "目标" | "target" => {
            if tokens.len() < 3 {
                return "用法: 防撤回 目标 添加/删除 <target>".to_string();
            }
            match tokens[1] {
                "添加" | "add" => add_target(ctx, tokens[2]).await,
                "删除" | "remove" | "del" => remove_target(ctx, tokens[2]).await,

                _ => "用法: 防撤回 目标 添加/删除 <target>".to_string(),
            }
        }
        _ => format!("用法: 防撤回 [开启|关闭|目标 添加/删除 <target>|状态]\n{}", status_text(ctx).await),
    }
}

fn param_target(params: &Value) -> String {
    if let Some(text) = params.as_str() {
        return text.trim().to_string();
    }
    for key in ["target", "value", "id", "raw"] {
        if let Some(text) = params.get(key).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return text.trim().to_string();
            }
        }
    }
    String::new()
}

struct AntiRecall;

#[async_trait::async_trait]
impl Plugin for AntiRecall {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("anti_recall manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        match event.topic.as_str() {
            "message.recalled" => {
                let cfg = effective_config(ctx).await;
                handle_recalled(ctx, &event, &cfg).await;
                EventResult::default()
            }
            "message.created" => {
                let Some(command) = event.command.as_ref() else {
                    return EventResult::default();
                };

                if command.name != "防撤回" {
                    return EventResult::default();
                }
                let reply = run_command(ctx, &command.args).await;
                let seed = if !event.message_id.is_empty() {
                    event.message_id.clone()
                } else {
                    event.event_id.clone()
                };
                let op_id = format!("anti_recall:cmd:{}", hash_hex(&seed));
                if let Err(error) = send_reply(ctx, &event, &reply, &op_id).await {
                    ctx.log("error", &format!("anti_recall reply failed: {error}"));
                }
                EventResult { action: EventAction::Consume, rewrite_text: None }
            }

            _ => EventResult::default(),
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "anti_recall_console" {
            return Ok(json!({}));
        }
        let cfg = effective_config(ctx).await;
        let targets = cfg_targets(&cfg);
        let exclude_users = cfg_exclude(&cfg);
        let enabled = cfg_bool(&cfg, "enabled", true);
        let include_media = cfg_bool(&cfg, "include_media", true);

        let recent = load_recent(ctx).await;
        let recent_count = recent.len();
        Ok(json!({
            "panel": "anti_recall_console",
            "enabled": enabled,
            "targets": targets,
            "exclude_users": exclude_users,
            "include_media": include_media,
            "recent": recent,
            "stats": recent,
            "recent_count": recent_count,
            "config": cfg,
        }))
    }

    async fn on_panel_action(

        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "anti_recall_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        match action {
            "toggle_enabled" | "toggle" => {
                let cfg = effective_config(ctx).await;
                let next = !cfg_bool(&cfg, "enabled", true);
                update_settings(ctx, &[("enabled", json!(next))]).await?;
                Ok(json!({"ok": true, "enabled": next}))
            }

            "enable" => {
                update_settings(ctx, &[("enabled", json!(true))]).await?;
                Ok(json!({"ok": true, "enabled": true}))
            }
            "disable" => {
                update_settings(ctx, &[("enabled", json!(false))]).await?;
                Ok(json!({"ok": true, "enabled": false}))
            }
            "add_target" => {
                let target = param_target(&params);
                if target.is_empty() {
                    return Ok(json!({"ok": false, "error": "missing target"}));
                }

                let message = add_target(ctx, &target).await;
                Ok(json!({"ok": true, "message": message}))
            }
            "remove_target" => {
                let target = param_target(&params);
                if target.is_empty() {
                    return Ok(json!({"ok": false, "error": "missing target"}));
                }
                let message = remove_target(ctx, &target).await;
                Ok(json!({"ok": true, "message": message}))
            }

            "clear_recent" => {
                ctx.kv_del("stats").await?;
                Ok(json!({"ok": true, "cleared": true}))
            }
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }
}

fn main() {
    acumen_sdk::run(AntiRecall);
}

