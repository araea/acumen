use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64).unwrap_or(0)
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
    if trimmed.is_empty() { return String::new(); }
    if trimmed.starts_with("internal:") || trimmed.starts_with("file:") { return trimmed.to_string(); }
    trimmed.split(['?', '#']).next().unwrap_or(trimmed).to_string()
}

fn pick_field(data: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(v) = data.get(*key) {
            let text = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if !text.trim().is_empty() { return text; }
        }
    }
    String::new()
}

fn media_key(kind: &str, data: &Value) -> String {
    match kind {
        "image" => {
            let stable = pick_field(data, &["file", "md5", "file_unique", "file_id"]);
            if !stable.is_empty() { return format!("img:{stable}"); }
            let url = pick_field(data, &["url", "src", "file"]);
            let id = media_id(&url);
            if id.is_empty() { String::new() } else { format!("img:{}", id) }
        }
        "face" => {
            let id = pick_field(data, &["id"]);
            if id.is_empty() { String::new() } else { format!("face:{id}") }
        }
        "mface" => {
            let id = pick_field(data, &["emoji_id", "summary", "key", "id"]);
            if id.is_empty() { String::new() } else { format!("mface:{id}") }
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
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data");
            match kind {
                "text" => {
                    if let Some(text) = data.and_then(|d| d.get("text")).and_then(Value::as_str) {
                        let cleaned = collapse(text);
                        if !cleaned.is_empty() {
                            parts.push(format!("t:{cleaned}"));
                        }
                    }
                }
                "at" | "quote" | "forward" | "file" | "audio" | "video" | "json" => return None,
                "image" | "face" | "mface" => {
                    if !allow_media { return None; }
                    let data = data.cloned().unwrap_or(Value::Null);
                    let key = media_key(kind, &data);
                    if key.is_empty() { return None; }
                    parts.push(key);
                }
                _ => return None,
            }
        }
    }
    if parts.is_empty() {
        let cleaned = collapse(&event.text);
        if cleaned.is_empty() {
            return None;
        }
        parts.push(format!("t:{cleaned}"));
    }
    Some(parts.join("|"))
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
            if lo == hi { lo } else { lo + hash_u64(seed) % (hi - lo + 1) }
        }
        _ => 0,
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
        let channel = event.group_id.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| event.channel_id.clone());
        if channel.is_empty() {
            return EventResult::default();
        }
        let key = format!("state:{}:{}", event.login_id, channel);
        let prefixes: Vec<String> = ctx.instance_info().get("prefixes").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_else(|| vec!["/".into()]);
        let trimmed = event.text.trim_start();
        let is_command = event.command.is_some() || prefixes.iter().any(|p| !p.is_empty() && trimmed.starts_with(p.as_str()));
        let max_chars = cfg_i64(&cfg, "max_chars", 200);
        let max_delay = cfg_i64(&cfg, "max_delay_ms", 3000);
        if max_delay > 0 && event.received_at > 0 && now_ms() - event.received_at as i64 > max_delay {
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
        let mut state: ChannelState = ctx.kv_get(&key).await.ok().flatten()
            .and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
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
            if state.generation == 0 { state.generation = 1; }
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
            let _ = ctx.kv_set(&key, serde_json::to_value(&state).unwrap_or(Value::Null)).await;
            let cooldown = cfg_i64(&cfg, "cooldown_seconds", 15);
            let cooldown_ok = cooldown <= 0 || now - state.last_sent >= cooldown;
            if cooldown_ok {
                let seed = format!("{}:{}:{}", event.event_id, sig, state.count);
                let r = roll(&seed);
                let interrupt_p = cfg_f64(&cfg, "interrupt_probability", 0.0).clamp(0.0, 1.0);
                let interrupt = interrupt_p > 0.0 && r < interrupt_p;
                let follow = !interrupt && roll(&format!("follow:{seed}")) < cfg_f64(&cfg, "probability", 0.7).clamp(0.0, 1.0);
                if interrupt || follow {
                    let action = if interrupt {
                        let texts: Vec<String> = cfg.get("interrupt_texts").and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                        if texts.is_empty() { Value::Null } else {
                            let line = texts[(hash_u64(&seed) as usize) % texts.len()].clone();
                            serde_json::json!({"kind": "interrupt", "line": line})
                        }
                    } else {
                        serde_json::json!({"kind": "repeat"})
                    };
                    if !action.is_null() {
                        let wait = delay_ms(&cfg, &seed);
                        let event_value = serde_json::to_value(&event).unwrap_or(Value::Null);
                        let payload = serde_json::json!({"action": action, "sig": sig, "generation": guard_gen, "event": event_value});
                        if wait > 0 {
                            let timer_id = format!("repeat:{}", event.event_id);
                            if let Err(error) = ctx.schedule_once(&timer_id, wait, payload).await {
                                ctx.log("warn", &format!("schedule delayed repeat failed: {error}"));
                            } else {
                                return EventResult { action: EventAction::Continue, rewrite_text: None };
                            }
                        }
                        return finish_repeat(ctx, &key, &sig, guard_gen, action, wait == 0, &event).await;
                    }
                }
            }
        }
        let _ = ctx.kv_set(&key, serde_json::to_value(&state).unwrap_or(Value::Null)).await;
        EventResult { action: EventAction::Continue, rewrite_text: None }
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        if event == "event_consumed" {
            let login = data.get("login_id").and_then(Value::as_str).unwrap_or("");
            let channel = data.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty())
                .or_else(|| data.get("channel_id").and_then(Value::as_str))
                .unwrap_or("");
            if !channel.is_empty() {
                let _ = ctx.kv_del(&format!("state:{login}:{channel}")).await;
            }
        }
    }
}

async fn finish_repeat(
    ctx: &PluginContext, key: &str, sig: &str, guard_gen: u64, action: Value, inline_event: bool, event: &EventEnvelope,
) -> EventResult {
    let latest: Option<ChannelState> = ctx.kv_get(key).await.ok().flatten()
        .and_then(|v| serde_json::from_value(v).ok());
    let current = latest.as_ref().is_some_and(|s| s.generation == guard_gen && s.sig == sig && !s.repeated);
    if !current {
        ctx.log("info", "pending repeat canceled: chain changed or interrupted");
        return EventResult { action: EventAction::Continue, rewrite_text: None };
    }
    let interrupt = action.get("kind").and_then(Value::as_str) == Some("interrupt");
    let line = action.get("line").and_then(Value::as_str).unwrap_or("").to_string();
    let sent = if interrupt {
        if line.is_empty() { false } else { ctx.send_text(&line).await.is_ok() }
    } else if inline_event {
        match send_repeat(ctx, event).await {
            Ok(receipt) => { ctx.log("info", &format!("repeated via {}", receipt.message_ids.join(","))); true }
            Err(error) => { ctx.log("error", &format!("repeat send failed: {error}")); false }
        }
    } else {
        let Some(original) = action.get("event_check").and_then(Value::as_str) else { return EventResult { action: EventAction::Continue, rewrite_text: None }; };
        let _ = original;
        false
    };
    if sent {
        let mut latest = ctx.kv_get(key).await.ok().flatten()
            .and_then(|v| serde_json::from_value::<ChannelState>(v).ok())
            .unwrap_or_default();
        latest.last_sent = now_secs();
        if latest.generation == guard_gen && latest.sig == sig {
            latest.repeated = true;
            latest.decided = true;
        }
        if !interrupt && !latest.fired.iter().any(|f| f.sig == sig) {
            latest.fired.push(Fired { sig: sig.to_string(), at: latest.last_sent });
        }
        let _ = ctx.kv_set(key, serde_json::to_value(&latest).unwrap_or(Value::Null)).await;
    }
    EventResult { action: EventAction::Continue, rewrite_text: None }
}

async fn handle_timer(ctx: &PluginContext, event: &EventEnvelope) -> EventResult {
    let payload = &event.payload;
    let Some(action) = payload.get("action").cloned().filter(|v| v.is_object()) else { return EventResult::default(); };
    let sig = payload.get("sig").and_then(Value::as_str).unwrap_or("").to_string();
    let guard_gen = payload.get("generation").and_then(Value::as_u64).unwrap_or(0);
    let original_value = payload.get("event").cloned().unwrap_or(Value::Null);
    let original: EventEnvelope = match serde_json::from_value(original_value) { Ok(v) => v, Err(_) => return EventResult::default() };
    let channel = original.group_id.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| original.channel_id.clone());
    if channel.is_empty() { return EventResult::default(); }
    let key = format!("state:{}:{}", original.login_id, channel);
    let interrupt = action.get("kind").and_then(Value::as_str) == Some("interrupt");
    let latest: Option<ChannelState> = ctx.kv_get(&key).await.ok().flatten()
        .and_then(|v| serde_json::from_value(v).ok());
    let current = latest.as_ref().is_some_and(|s| s.generation == guard_gen && s.sig == sig && !s.repeated);
    if !current {
        ctx.log("info", "delayed repeat canceled before fire");
        return EventResult { action: EventAction::Continue, rewrite_text: None };
    }
    let sent = if interrupt {
        let line = action.get("line").and_then(Value::as_str).unwrap_or("").to_string();
        if line.is_empty() { false } else { ctx.send_text(&line).await.is_ok() }
    } else {
        match send_repeat(ctx, &original).await {
            Ok(receipt) => { ctx.log("info", &format!("repeated via {}", receipt.message_ids.join(","))); true }
            Err(error) => { ctx.log("error", &format!("delayed repeat send failed: {error}")); false }
        }
    };
    if sent {
        let mut latest = ctx.kv_get(&key).await.ok().flatten()
            .and_then(|v| serde_json::from_value::<ChannelState>(v).ok())
            .unwrap_or_default();
        latest.last_sent = now_secs();
        if latest.generation == guard_gen && latest.sig == sig {
            latest.repeated = true;
            latest.decided = true;
        }
        if !interrupt && !latest.fired.iter().any(|f| f.sig == sig) {
            latest.fired.push(Fired { sig: sig.clone(), at: latest.last_sent });
        }
        let _ = ctx.kv_set(&key, serde_json::to_value(&latest).unwrap_or(Value::Null)).await;
    }
    EventResult { action: EventAction::Continue, rewrite_text: None }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

async fn send_repeat(ctx: &PluginContext, event: &EventEnvelope) -> Result<acumen_sdk::Receipt, ProtoError> {
    let mut xml = String::new();
    let mut plain = String::new();
    let mut special = false;
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data").cloned().unwrap_or(Value::Null);
            match kind {
                "text" => {
                    if let Some(text) = data.get("text").and_then(Value::as_str) {
                        plain.push_str(text);
                        xml.push_str(&xml_escape(text));
                    }
                }
                "image" => {
                    let src = pick_field(&data, &["file", "src", "url"]);
                    if !src.is_empty() {
                        special = true;
                        xml.push_str(&format!("<img src=\"{}\"/>", xml_escape(&src)));
                    }
                }
                "face" => {
                    let id = pick_field(&data, &["id"]);
                    if !id.is_empty() {
                        special = true;
                        xml.push_str(&format!("<face id=\"{}\"/>", xml_escape(&id)));
                    }
                }
                "mface" => {
                    let emoji = pick_field(&data, &["emoji_id", "id"]);
                    let summary = pick_field(&data, &["summary", "key", "id"]);
                    if !emoji.is_empty() || !summary.is_empty() {
                        special = true;
                        xml.push_str(&format!("<mface emoji_id=\"{}\" summary=\"{}\"/>", xml_escape(&emoji), xml_escape(&summary)));
                    }
                }
                _ => {}
            }
        }
    }
    if !special {
        let text = if !plain.trim().is_empty() { plain } else { event.text.clone() };
        return ctx.send_text(&text).await;
    }
    if xml.is_empty() {
        return Err(ProtoError::new("empty", "nothing repeatable in message"));
    }
    let value = ctx.call("send_message", serde_json::json!({"text": "", "content": xml})).await?;
    serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
}

fn main() {
    acumen_sdk::run(Repeater);
}
