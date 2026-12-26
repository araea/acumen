use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static RECENT_MESSAGES: Mutex<VecDeque<(String, Vec<String>)>> = Mutex::new(VecDeque::new());

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn attr_value(tag: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=");
    let start = tag.find(&needle)? + needle.len();
    let rest = tag[start..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let body = &rest[1..];
    let end = body.find('"')?;
    Some(body[..end].to_string())
}

fn extract_image_urls(segments: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(items) = segments.as_array() {
        for segment in items {
            if segment.get("type").and_then(Value::as_str) != Some("image") {
                continue;
            }
            let data = segment.get("data").unwrap_or(&Value::Null);
            for key in ["src", "url", "file"] {
                if let Some(text) = data.get(key).and_then(Value::as_str) {
                    let url = text.trim();
                    if !url.is_empty() {
                        if !out.iter().any(|seen| seen == url) {
                            out.push(url.to_string());
                        }
                        break;
                    }
                }
            }
        }
    }
    out
}

fn extract_image_urls_from_content(content: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag_name in ["<img", "<image"] {
        let mut rest = content;
        while let Some(start) = rest.find(tag_name) {
            let after = &rest[start + tag_name.len()..];
            let Some(end) = after.find('>') else {
                break;
            };
            let tag = &after[..end];
            if let Some(text) = attr_value(tag, "src").or_else(|| attr_value(tag, "url")) {
                let url = text.trim();
                if !url.is_empty() && !out.iter().any(|seen| seen == url) {
                    out.push(url.to_string());
                }
            }
            rest = &after[end + 1..];
        }
    }
    out
}

fn memory_record(message_id: &str, urls: &[String]) {
    if message_id.is_empty() {
        return;
    }
    if let Ok(mut list) = RECENT_MESSAGES.lock() {
        list.retain(|(id, _)| id != message_id);
        list.push_back((message_id.to_string(), urls.to_vec()));
        while list.len() > 500 {
            list.pop_front();
        }
    }
}

fn memory_lookup(message_id: &str) -> Option<Vec<String>> {
    RECENT_MESSAGES.lock().ok().and_then(|list| {
        list.iter()
            .find(|(id, _)| id == message_id)
            .map(|(_, urls)| urls.clone())
    })
}

fn memory_clear() {
    if let Ok(mut list) = RECENT_MESSAGES.lock() {
        list.clear();
    }
}

async fn load_object(ctx: &PluginContext, key: &str) -> Map<String, Value> {
    match ctx.kv_get(key).await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    }
}

async fn load_array(ctx: &PluginContext, key: &str) -> Vec<Value> {
    match ctx.kv_get(key).await {
        Ok(Some(Value::Array(items))) => items,
        _ => Vec::new(),
    }
}

async fn record_image_message(
    ctx: &PluginContext,
    event: &EventEnvelope,
    urls: &[String],
    limit: usize,
) {
    if event.message_id.is_empty() || urls.is_empty() {
        return;
    }
    let mut cache = load_object(ctx, "image_cache").await;
    cache.insert(
        event.message_id.clone(),
        json!({
            "urls": urls,
            "user_id": event.user_id,
            "ts": now_secs(),
        }),
    );
    if cache.len() > limit {
        let mut entries: Vec<(String, i64)> = cache
            .iter()
            .map(|(key, value)| {
                let ts = value.get("ts").and_then(Value::as_i64).unwrap_or(0);
                (key.clone(), ts)
            })
            .collect();
        entries.sort_by_key(|(_, ts)| *ts);
        let remove_count = cache.len().saturating_sub(limit);
        for (key, _) in entries.into_iter().take(remove_count) {
            cache.remove(&key);
        }
    }
    if let Err(error) = ctx.kv_set("image_cache", Value::Object(cache)).await {
        ctx.log("warn", &format!("sticker cache save failed: {error}"));
    }
}

async fn lookup_cached_image(ctx: &PluginContext, message_id: &str) -> Option<Vec<String>> {
    let cache = load_object(ctx, "image_cache").await;
    let entry = cache.get(message_id)?;
    let urls: Vec<String> = entry
        .get("urls")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if urls.is_empty() { None } else { Some(urls) }
}

async fn save_recent(ctx: &PluginContext, event: &EventEnvelope, reply_id: &str, urls: &[String]) {
    let mut saved = load_array(ctx, "saved_recent").await;
    saved.insert(
        0,
        json!({
            "source_message_id": reply_id,
            "urls": urls,
            "user_id": event.user_id,
            "group_id": event.group_id,
            "saved_at": now_secs(),
        }),
    );
    saved.truncate(50);
    if let Err(error) = ctx.kv_set("saved_recent", Value::Array(saved)).await {
        ctx.log("warn", &format!("sticker saved record failed: {error}"));
    }
}

async fn send_text_reply(ctx: &PluginContext, event: &EventEnvelope, text: &str) {
    let mut params = json!({ "text": text });
    if !event.message_id.is_empty() {
        params["reply_to"] = json!(event.message_id);
    }
    if let Err(error) = ctx.call("send_message", params).await {
        ctx.log("error", &format!("sticker reply failed: {error}"));
        let _ = ctx.send_text(text).await;
    }
}

async fn send_images_reply(ctx: &PluginContext, event: &EventEnvelope, urls: &[String]) {
    let mut content = String::new();
    if !event.message_id.is_empty() {
        content.push_str(&format!(
            "<quote id=\"{}\"/>",
            xml_escape(&event.message_id)
        ));
    }
    content.push_str("✅ 图片提取成功：\n");
    for url in urls {
        content.push_str(&format!("<img src=\"{}\"/>", xml_escape(url)));
    }
    let mut params = json!({ "text": "", "content": content });
    if !event.message_id.is_empty() {
        params["reply_to"] = json!(event.message_id);
    }
    if let Err(error) = ctx.call("send_message", params).await {
        ctx.log("error", &format!("sticker image send failed: {error}"));
    }
}

async fn handle_extract(ctx: &PluginContext, event: &EventEnvelope) {
    let Some(reply_id) = event.reply_to.clone().filter(|id| !id.is_empty()) else {
        send_text_reply(
            ctx,
            event,
            "❌ 请引用你要保存的表情或图片，然后重发这条指令",
        )
        .await;
        return;
    };
    let lookup = match memory_lookup(&reply_id) {
        Some(urls) => Some(urls),
        None => lookup_cached_image(ctx, &reply_id).await,
    };
    let Some(urls) = lookup else {
        send_text_reply(ctx, event, "❌ 获取原消息失败，消息可能已过期").await;
        return;
    };
    if urls.is_empty() {
        send_text_reply(
            ctx,
            event,
            "❌ 检测不到图片或表情\n商城表情这类特殊格式暂时读不出来",
        )
        .await;
        return;
    }
    send_images_reply(ctx, event, &urls).await;
    save_recent(ctx, event, &reply_id, &urls).await;
    ctx.log(
        "info",
        &format!("sticker extracted message={reply_id} images={}", urls.len()),
    );
}

struct Sticker;

#[async_trait::async_trait]
impl Plugin for Sticker {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("sticker manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        let mut urls = extract_image_urls(&event.segments);
        if urls.is_empty() {
            if let Some(content) = event
                .payload
                .pointer("/message/content")
                .and_then(Value::as_str)
            {
                urls = extract_image_urls_from_content(content);
            }
        }
        if !event.message_id.is_empty() {
            memory_record(&event.message_id, &urls);
            if !urls.is_empty() {
                let limit = cfg_u64(&cfg, "cache_limit", 100).clamp(10, 200) as usize;
                record_image_message(ctx, &event, &urls, limit).await;
            }
        }
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if cmd.name != "收" && cmd.name != "表情转图片" {
            return EventResult::default();
        }
        handle_extract(ctx, &event).await;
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
    ) -> Result<Value, ProtoError> {
        if panel != "sticker_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let cache = load_object(ctx, "image_cache").await;
        let saved = load_array(ctx, "saved_recent").await;
        let mut cached: Vec<Value> = cache
            .iter()
            .map(|(message_id, value)| {
                json!({
                    "message_id": message_id,
                    "urls": value.get("urls").cloned().unwrap_or(json!([])),
                    "user_id": value.get("user_id").cloned().unwrap_or(Value::Null),
                    "ts": value.get("ts").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        cached.sort_by(|left, right| {
            let a = left.get("ts").and_then(Value::as_i64).unwrap_or(0);
            let b = right.get("ts").and_then(Value::as_i64).unwrap_or(0);
            b.cmp(&a)
        });
        cached.truncate(20);
        Ok(json!({
            "panel": "sticker_console",
            "enabled": cfg_bool(&cfg, "enabled", true),
            "cache_limit": cfg_u64(&cfg, "cache_limit", 100),
            "cache_count": cache.len(),
            "cached": cached,
            "saved_count": saved.len(),
            "saved": saved,
            "summary": format!("缓存 {} 条图片消息，最近提取 {} 条", cache.len(), saved.len()),
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "sticker_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        if action == "clear_cache" {
            memory_clear();
            ctx.kv_del("image_cache").await?;
            ctx.kv_del("saved_recent").await?;
            ctx.log("info", "sticker cleared cache via panel");
            return Ok(json!({ "ok": true, "cleared": ["image_cache", "saved_recent"] }));
        }
        Err(ProtoError::new(
            "unknown_action",
            format!("unknown action {action}"),
        ))
    }
}

fn main() {
    acumen_sdk::run(Sticker);
}
