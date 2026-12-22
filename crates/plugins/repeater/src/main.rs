use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Fired {
    text: String,
    at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct ChannelState {
    text: String,
    count: u32,
    last_user: String,
    last_ts: i64,
    last_sent: i64,
    fired: Vec<Fired>,
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64).unwrap_or(0)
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

fn roll(seed: &str) -> f64 {
    let mut h: u64 = 1469598103934665603;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    ((h >> 11) as f64) / ((1u64 << 53) as f64)
}

struct Repeater;

#[async_trait::async_trait]
impl Plugin for Repeater {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("repeater manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        let Some(channel) = event.group_id.clone().or_else(|| Some(event.channel_id.clone())) else {
            return EventResult::default();
        };
        if channel.is_empty() {
            return EventResult::default();
        }
        let key = format!("state:{channel}");
        let text = event.text.trim().to_string();
        let ignore_commands = cfg_bool(&cfg, "ignore_commands", true);
        let prefixes: Vec<String> = ctx.instance_info().get("prefixes").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_else(|| vec!["/".into()]);
        let is_command = prefixes.iter().any(|p| !p.is_empty() && text.starts_with(p.as_str()));
        let max_chars = cfg_i64(&cfg, "max_chars", 200);
        if text.is_empty() || (ignore_commands && is_command) || (max_chars > 0 && text.chars().count() as i64 > max_chars) {
            let _ = ctx.kv_del(&key).await;
            return EventResult::default();
        }
        let current: ChannelState = ctx.kv_get(&key).await.ok().flatten()
            .and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        let mut state = current;
        let now = now_secs();
        let remember = cfg_i64(&cfg, "remember_hours", 24);
        if remember > 0 {
            let cutoff = now - remember * 3600;
            state.fired.retain(|f| f.at >= cutoff);
        } else if state.fired.len() > 128 {
            let drop_n = state.fired.len() - 128;
            state.fired.drain(0..drop_n);
        }
        let allow_same = cfg_bool(&cfg, "allow_same_user", false);
        let mut counted = false;
        if state.text == text {
            if allow_same || state.last_user != event.user_id {
                state.count = state.count.saturating_add(1);
                counted = true;
            }
        } else {
            state.text = text.clone();
            state.count = 1;
            counted = true;
        }
        state.last_user = event.user_id.clone();
        state.last_ts = now;
        let min_times = cfg_i64(&cfg, "min_times", 2).max(2) as u32;
        let already = state.fired.iter().any(|f| f.text == text);
        if counted && state.count == min_times && !already {
            state.fired.push(Fired { text: text.clone(), at: now });
            let cooldown = cfg_i64(&cfg, "cooldown_seconds", 15);
            let cooldown_ok = cooldown <= 0 || now - state.last_sent >= cooldown;
            if cooldown_ok {
                let seed = format!("{}:{}:{}", event.event_id, text, state.count);
                let r = roll(&seed);
                let interrupt_p = cfg_f64(&cfg, "interrupt_probability", 0.0).clamp(0.0, 1.0);
                if interrupt_p > 0.0 && r < interrupt_p {
                    let texts: Vec<String> = cfg.get("interrupt_texts").and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                    if !texts.is_empty() {
                        let line = &texts[((r * 1000.0) as usize) % texts.len()];
                        if ctx.send_text(line).await.is_ok() {
                            state.last_sent = now;
                        }
                    }
                } else if roll(&format!("follow:{seed}")) < cfg_f64(&cfg, "probability", 0.7).clamp(0.0, 1.0) {
                    match ctx.send_text(&text).await {
                        Ok(receipt) => {
                            state.last_sent = now;
                            ctx.log("info", &format!("repeated text via {}", receipt.message_ids.join(",")));
                        }
                        Err(error) => ctx.log("error", &format!("repeat send failed: {error}")),
                    }
                }
            }
        }
        let _ = ctx.kv_set(&key, serde_json::to_value(&state).unwrap_or(Value::Null)).await;
        EventResult::default()
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        if event == "event_consumed" {
            let channel = data.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty())
                .or_else(|| data.get("channel_id").and_then(Value::as_str))
                .unwrap_or("");
            if !channel.is_empty() {
                let _ = ctx.kv_del(&format!("state:{channel}")).await;
            }
        }
    }
}

fn main() {
    acumen_sdk::run(Repeater);
}
