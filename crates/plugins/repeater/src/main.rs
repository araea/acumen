use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Fired {
    sig: String,
    at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ChannelState {
    sig: String,
    count: u32,
    last_user: String,
    last_ts: i64,
    last_sent: i64,
    decided: bool,
    repeated: bool,
    generation: u64,
    fired: Vec<Fired>,
}

const CHAIN_TIMEOUT_SECS: i64 = 300;

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn cfg_i64(cfg: &Value, key: &str, default: i64) -> i64 {
    cfg.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn cfg_f64(cfg: &Value, key: &str, default: f64) -> f64 {
    cfg.get(key).and_then(Value::as_f64).unwrap_or(default)
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn hash_u64(seed: &str) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

fn roll(seed: &str) -> f64 {
    ((hash_u64(seed) >> 11) as f64) / ((1u64 << 53) as f64)
}

fn media_id(src: &str) -> String {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("internal:") || trimmed.starts_with("file:") {
        return trimmed.to_string();
    }
    trimmed
        .split(['?', '#'])
        .next()
        .unwrap_or(trimmed)
        .to_string()
}

fn pick_field(data: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(v) = data.get(*key) {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => String::new(),
            };
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    String::new()
}

fn normalized_kind(kind: &str) -> &str {
    match kind {
        "emoji" => "face",
        "img" => "image",
        other => other,
    }
}

fn media_key(kind: &str, data: &Value) -> String {
    match normalized_kind(kind) {
        "image" => {
            let stable = pick_field(data, &["file", "md5", "file_unique", "file_id"]);
            if !stable.is_empty() {
                return format!("img:{stable}");
            }
            let url = pick_field(data, &["url", "src", "file"]);
            let id = media_id(&url);
            if id.is_empty() {
                String::new()
            } else {
                format!("img:{}", id)
            }
        }
        "face" => {
            let id = pick_field(data, &["id", "name"]);
            if id.is_empty() {
                String::new()
            } else {
                format!("face:{id}")
            }
        }
        "mface" => {
            let emoji = pick_field(data, &["emoji_id", "emoji-id", "emojiId", "id"]);
            if !emoji.is_empty() {
                let pkg = pick_field(
                    data,
                    &[
                        "emoji_package_id",
                        "emoji-package-id",
                        "emojiPackageId",
                        "package_id",
                    ],
                );
                return format!("mface:{pkg}:{emoji}");
            }
            // 缺少 emoji_id 的旧记录无法作为商城表情发送：退化为文字 summary 仍可安全复读。
            let summary = pick_field(data, &["summary", "face_name", "faceName"]);
            if summary.is_empty() {
                String::new()
            } else {
                format!("mfacetext:{summary}")
            }
        }
        _ => String::new(),
    }
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fingerprint(event: &EventEnvelope, allow_media: bool) -> Option<String> {
    if event.reply_to.is_some() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut saw_media = false;
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data");
            match normalized_kind(kind) {
                "text" => {
                    if let Some(text) = data.and_then(|d| d.get("text")).and_then(Value::as_str) {
                        let cleaned = collapse(text);
                        if !cleaned.is_empty() {
                            parts.push(format!("t:{cleaned}"));
                        }
                    }
                }
                "at" | "quote" | "forward" | "file" | "audio" | "video" | "json" | "button"
                | "poke" => return None,
                "image" | "face" | "mface" => {
                    if !allow_media {
                        return None;
                    }
                    saw_media = true;
                    let data = data.cloned().unwrap_or(Value::Null);
                    let key = media_key(kind, &data);
                    if key.is_empty() {
                        return None;
                    }
                    parts.push(key);
                }
                _ => return None,
            }
        }
    }
    let _ = saw_media;
    if parts.is_empty() {
        let cleaned = collapse(&event.text);
        if cleaned.is_empty() {
            return None;
        }
        parts.push(format!("t:{cleaned}"));
    }
    Some(parts.join("|"))
}

fn timer_id(event_id: &str) -> String {
    // 宿主 schedule_once 限制 timer id <= 80 字节；事件 ID 含登录/会话纪元可能超长，
    // 固定取 64 位哈希，既稳定去重又保证延迟复读真正走定时器而不是退回即时发送。
    format!("repeat:{:016x}", hash_u64(event_id))
}

fn delay_ms(cfg: &Value, seed: &str) -> u64 {
    let delay = cfg.get("delay").cloned().unwrap_or(Value::Null);
    let mode = delay.get("mode").and_then(Value::as_str).unwrap_or("off");
    let clamp = |v: u64| v.min(30_000);
    match mode {
        "fixed" => clamp(delay.get("fixed_ms").and_then(Value::as_u64).unwrap_or(800)),
        "random" => {
            let a = clamp(delay.get("min_ms").and_then(Value::as_u64).unwrap_or(250));
            let b = clamp(delay.get("max_ms").and_then(Value::as_u64).unwrap_or(1200));
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            if lo == hi {
                lo
            } else {
                lo + hash_u64(seed) % (hi - lo + 1)
            }
        }
        _ => 0,
    }
}

fn target_params(event: &EventEnvelope, params: &mut Map<String, Value>) {
    if !event.channel_id.is_empty() {
        params.insert("channel_id".into(), json!(event.channel_id));
    }
    if let Some(gid) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        params.insert("group_id".into(), json!(gid));
    } else if let Some(uid) = event
        .channel_id
        .strip_prefix("private:")
        .filter(|s| !s.is_empty())
    {
        params.insert("user_id".into(), json!(uid));
    }
}

struct Repeater;

#[async_trait::async_trait]
impl Plugin for Repeater {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("repeater manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let _ = ctx;
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic == "timer.fired" {
            return handle_timer(ctx, &event).await;
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        let channel = event
            .group_id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| event.channel_id.clone());
        if channel.is_empty() {
            return EventResult::default();
        }
        let key = format!("state:{}:{}", event.login_id, channel);
        let prefixes: Vec<String> = ctx
            .instance_info()
            .get("prefixes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_else(|| vec!["/".into()]);
        let trimmed = event.text.trim_start();
        let is_command = event.command.is_some()
            || prefixes
                .iter()
                .any(|p| !p.is_empty() && trimmed.starts_with(p.as_str()));
        let max_chars = cfg_i64(&cfg, "max_chars", 200);
        let max_delay = cfg_i64(&cfg, "max_delay_ms", 3000);
        if max_delay > 0 && event.received_at > 0 && now_ms() - event.received_at as i64 > max_delay
        {
            return EventResult::default();
        }
        let allow_media = cfg_bool(&cfg, "allow_media", true);
        let fp = fingerprint(&event, allow_media);
        let blocked = fp.is_none()
            || (cfg_bool(&cfg, "ignore_commands", true) && is_command)
            || (max_chars > 0 && event.text.chars().count() as i64 > max_chars);
        if blocked {
            let _ = ctx.kv_del(&key).await;
            return EventResult::default();
        }
        let sig = fp.unwrap_or_default();
        let mut state: ChannelState = ctx
            .kv_get(&key)
            .await
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let now = now_secs();
        if state.last_ts > 0 && now - state.last_ts > CHAIN_TIMEOUT_SECS {
            state = ChannelState::default();
        }
        let remember = cfg_i64(&cfg, "remember_hours", 24);
        if remember > 0 {
            let cutoff = now - remember * 3600;
            state.fired.retain(|f| f.at >= cutoff);
        } else if state.fired.len() > 128 {
            let drop_n = state.fired.len() - 128;
            state.fired.drain(0..drop_n);
        }
        let already = state.fired.iter().any(|f| f.sig == sig);
        let allow_same = cfg_bool(&cfg, "allow_same_user", false);
        let mut counted = false;
        if state.sig == sig {
            if allow_same || state.last_user != event.user_id {
                state.count = state.count.saturating_add(1);
                counted = true;
            }
        } else {
            state.generation = state.generation.wrapping_add(1);
            if state.generation == 0 {
                state.generation = 1;
            }
            state.sig = sig.clone();
            state.count = 1;
            state.decided = already;
            state.repeated = already;
            counted = true;
        }
        state.last_user = event.user_id.clone();
        state.last_ts = now;
        let threshold = cfg_i64(&cfg, "min_times", 2).max(2) as u32;
        let should_decide = counted && state.count >= threshold && !state.decided && !already;
        if should_decide {
            state.decided = true;
            let guard_gen = state.generation;
            let _ = ctx
                .kv_set(&key, serde_json::to_value(&state).unwrap_or(Value::Null))
                .await;
            let cooldown = cfg_i64(&cfg, "cooldown_seconds", 15);
            let cooldown_ok = cooldown <= 0 || now - state.last_sent >= cooldown;
            if cooldown_ok {
                let seed = format!("{}:{}:{}", event.event_id, sig, state.count);
                let r = roll(&seed);
                let interrupt_p = cfg_f64(&cfg, "interrupt_probability", 0.0).clamp(0.0, 1.0);
                let interrupt = interrupt_p > 0.0 && r < interrupt_p;
                let follow = !interrupt
                    && roll(&format!("follow:{seed}"))
                        < cfg_f64(&cfg, "probability", 0.7).clamp(0.0, 1.0);
                if interrupt || follow {
                    let action = if interrupt {
                        let texts: Vec<String> = cfg
                            .get("interrupt_texts")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        if texts.is_empty() {
                            Value::Null
                        } else {
                            let line = texts[(hash_u64(&seed) as usize) % texts.len()].clone();
                            json!({"kind": "interrupt", "line": line})
                        }
                    } else {
                        json!({"kind": "repeat"})
                    };
                    if !action.is_null() {
                        let wait = delay_ms(&cfg, &seed);
                        if wait > 0 {
                            let event_value = serde_json::to_value(&event).unwrap_or(Value::Null);
                            let payload = json!({"action": action, "sig": sig, "generation": guard_gen, "event": event_value});
                            let timer = timer_id(&event.event_id);
                            if let Err(error) = ctx.schedule_once(&timer, wait, payload).await {
                                ctx.log(
                                    "warn",
                                    &format!("schedule delayed repeat failed: {error}"),
                                );
                            } else {
                                return EventResult {
                                    action: EventAction::Continue,
                                    rewrite_text: None,
                                };
                            }
                        }
                        return execute_repeat(ctx, &key, &sig, guard_gen, &action, &event).await;
                    }
                }
            }
        }
        let _ = ctx
            .kv_set(&key, serde_json::to_value(&state).unwrap_or(Value::Null))
            .await;
        EventResult {
            action: EventAction::Continue,
            rewrite_text: None,
        }
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        if event == "event_consumed" {
            let login = data.get("login_id").and_then(Value::as_str).unwrap_or("");
            let channel = data
                .get("group_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| data.get("channel_id").and_then(Value::as_str))
                .unwrap_or("");
            if !channel.is_empty() {
                let _ = ctx.kv_del(&format!("state:{login}:{channel}")).await;
            }
        }
    }
}

async fn execute_repeat(
    ctx: &PluginContext,
    key: &str,
    sig: &str,
    guard_gen: u64,
    action: &Value,
    original: &EventEnvelope,
) -> EventResult {
    let latest: Option<ChannelState> = ctx
        .kv_get(key)
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok());
    let current = latest
        .as_ref()
        .is_some_and(|s| s.generation == guard_gen && s.sig == sig && !s.repeated);
    if !current {
        ctx.log(
            "info",
            "pending repeat canceled: chain changed or interrupted",
        );
        return EventResult {
            action: EventAction::Continue,
            rewrite_text: None,
        };
    }
    let interrupt = action.get("kind").and_then(Value::as_str) == Some("interrupt");
    let op_id = format!(
        "repeat:{:016x}",
        hash_u64(&format!("{}|{}|{}", original.event_id, sig, guard_gen))
    );
    let sent = if interrupt {
        let line = action
            .get("line")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if line.is_empty() {
            false
        } else {
            match send_text_explicit(ctx, original, &line, &op_id).await {
                Ok(_) => true,
                Err(error) => {
                    ctx.log("error", &format!("interrupt send failed: {error}"));
                    false
                }
            }
        }
    } else {
        match send_repeat(ctx, original, &op_id).await {
            Ok(receipt) => {
                ctx.log(
                    "info",
                    &format!(
                        "repeated via {}",
                        if receipt.message_ids.is_empty() {
                            "queued".to_string()
                        } else {
                            receipt.message_ids.join(",")
                        }
                    ),
                );
                true
            }
            Err(error) => {
                ctx.log("error", &format!("repeat send failed: {error}"));
                false
            }
        }
    };
    let mut latest = ctx
        .kv_get(key)
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value::<ChannelState>(v).ok())
        .unwrap_or_default();
    // 尝试即刷新冷却，失败时也不会在下一条同队形消息上刷屏重试。
    latest.last_sent = now_secs();
    if sent {
        if latest.generation == guard_gen && latest.sig == sig {
            latest.repeated = true;
            latest.decided = true;
        }
        if !interrupt && !latest.fired.iter().any(|f| f.sig == sig) {
            latest.fired.push(Fired {
                sig: sig.to_string(),
                at: latest.last_sent,
            });
        }
    }
    let _ = ctx
        .kv_set(key, serde_json::to_value(&latest).unwrap_or(Value::Null))
        .await;
    EventResult {
        action: EventAction::Continue,
        rewrite_text: None,
    }
}

async fn handle_timer(ctx: &PluginContext, event: &EventEnvelope) -> EventResult {
    let payload = &event.payload;
    let Some(action) = payload.get("action").cloned().filter(|v| v.is_object()) else {
        return EventResult::default();
    };
    let sig = payload
        .get("sig")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let guard_gen = payload
        .get("generation")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let original_value = payload.get("event").cloned().unwrap_or(Value::Null);
    let original: EventEnvelope = match serde_json::from_value(original_value) {
        Ok(v) => v,
        Err(_) => return EventResult::default(),
    };
    let channel = original
        .group_id
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| original.channel_id.clone());
    if channel.is_empty() {
        return EventResult::default();
    }
    let key = format!("state:{}:{}", original.login_id, channel);
    execute_repeat(ctx, &key, &sig, guard_gen, &action, &original).await
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn build_params(event: &EventEnvelope, op_id: &str) -> Map<String, Value> {
    let mut params = Map::new();
    target_params(event, &mut params);
    params.insert("op_id".into(), json!(op_id));
    params.insert("strict_http_failure".into(), json!(true));
    params
}

async fn send_text_explicit(
    ctx: &PluginContext,
    event: &EventEnvelope,
    text: &str,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let mut params = build_params(event, op_id);
    params.insert("text".into(), json!(text));
    ctx.call_timeout("send_message", Value::Object(params), 45_000)
        .await
}

async fn send_repeat(
    ctx: &PluginContext,
    event: &EventEnvelope,
    op_id: &str,
) -> Result<acumen_sdk::Receipt, ProtoError> {
    let mut xml = String::new();
    let mut plain = String::new();
    let mut special = false;
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data").cloned().unwrap_or(Value::Null);
            match normalized_kind(kind) {
                "text" => {
                    if let Some(text) = data.get("text").and_then(Value::as_str) {
                        plain.push_str(text);
                        xml.push_str(&xml_escape(text));
                    }
                }
                "image" => {
                    let src = pick_field(&data, &["file", "src", "url"]);
                    if src.is_empty() {
                        continue;
                    }
                    special = true;
                    let mut attrs = format!("src=\"{}\"", xml_escape(&src));
                    let name = pick_field(&data, &["name", "title", "filename"]);
                    if !name.is_empty() {
                        attrs.push_str(&format!(" name=\"{}\"", xml_escape(&name)));
                    }
                    let summary = pick_field(&data, &["summary"]);
                    if !summary.is_empty() {
                        attrs.push_str(&format!(" summary=\"{}\"", xml_escape(&summary)));
                    }
                    let sub_type = pick_field(&data, &["sub_type", "sub-type", "subType"]);
                    if !sub_type.is_empty() && sub_type != "0" {
                        attrs.push_str(&format!(" sub-type=\"{}\"", xml_escape(&sub_type)));
                    }
                    xml.push_str(&format!("<img {attrs}/>"));
                }
                "face" => {
                    let id = pick_field(&data, &["id", "name"]);
                    if id.is_empty() {
                        continue;
                    }
                    special = true;
                    xml.push_str(&format!("<face id=\"{}\"/>", xml_escape(&id)));
                }
                "mface" => {
                    let emoji = pick_field(&data, &["emoji_id", "emoji-id", "emojiId", "id"]);
                    let summary = pick_field(&data, &["summary", "face_name", "faceName"]);
                    if emoji.is_empty() {
                        // 旧版残缺 mface：降级为可见文字，绝不发送空 emoji_id 的坏元素。
                        if !summary.is_empty() {
                            plain.push_str(&summary);
                            xml.push_str(&xml_escape(&summary));
                        }
                        continue;
                    }
                    special = true;
                    let pkg = pick_field(
                        &data,
                        &[
                            "emoji_package_id",
                            "emoji-package-id",
                            "emojiPackageId",
                            "package_id",
                        ],
                    );
                    let key = pick_field(&data, &["key"]);
                    let mut attrs = format!("emoji_id=\"{}\"", xml_escape(&emoji));
                    if !pkg.is_empty() {
                        attrs.push_str(&format!(" emoji_package_id=\"{}\"", xml_escape(&pkg)));
                    }
                    if !key.is_empty() {
                        attrs.push_str(&format!(" key=\"{}\"", xml_escape(&key)));
                    }
                    if !summary.is_empty() {
                        attrs.push_str(&format!(" summary=\"{}\"", xml_escape(&summary)));
                    }
                    xml.push_str(&format!("<mface {attrs}/>"));
                }
                _ => {}
            }
        }
    }
    if !special {
        let text = if !plain.trim().is_empty() {
            plain
        } else {
            event.text.clone()
        };
        if text.trim().is_empty() {
            return Err(ProtoError::new("empty", "nothing repeatable in message"));
        }
        let value = send_text_explicit(ctx, event, &text, op_id).await?;
        return serde_json::from_value(value)
            .map_err(|e| ProtoError::new("bad_result", e.to_string()));
    }
    if xml.is_empty() {
        return Err(ProtoError::new("empty", "nothing repeatable in message"));
    }
    let mut params = build_params(event, op_id);
    params.insert("text".into(), json!(""));
    params.insert("content".into(), json!(xml));
    let value = ctx
        .call_timeout("send_message", Value::Object(params), 45_000)
        .await?;
    serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_id_is_short_stable_and_unique() {
        let long_event = "wechat:wxid_8zxjsghrk8vz41:1798584398933:message-created:41846:90eaada8cea98d348f27ad718f6c99f7:1798584398";
        let id = timer_id(long_event);
        assert!(id.len() <= 80, "timer id too long: {}", id.len());
        assert!(id.starts_with("repeat:"));
        assert_eq!(id, timer_id(long_event));
        assert_ne!(id, timer_id("other-event"));
    }

    #[test]
    fn media_key_prefers_stable_identifiers() {
        let data = json!({"src": "http://wxapp.tc.qq.com/a?x=1&y=2"});
        assert_eq!(media_key("image", &data), "img:http://wxapp.tc.qq.com/a");
        let stable = json!({"file": "abc", "src": "http://x/y"});
        assert_eq!(media_key("image", &stable), "img:abc");
        let mface = json!({"emoji_id": "e1", "emoji_package_id": "p1"});
        assert_eq!(media_key("mface", &mface), "mface:p1:e1");
    }
}

fn main() {
    acumen_sdk::run(Repeater);
}
