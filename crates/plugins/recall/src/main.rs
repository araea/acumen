use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Map, Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const RETENTION_SECS: i64 = 30 * 60;
const MAX_PENDING: usize = 512;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn enabled(cfg: &Value) -> bool {
    cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true)
}

fn follow(cfg: &Value) -> bool {
    enabled(cfg)
        && cfg
            .get("follow_recall")
            .and_then(Value::as_bool)
            .unwrap_or(true)
}

fn pending_key(login: &str, channel: &str, trigger: &str) -> String {
    format!("{login}|{channel}|{trigger}")
}

async fn load_pending(ctx: &PluginContext) -> Map<String, Value> {
    match ctx.kv_get("pending").await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    }
}

fn prune(map: &mut Map<String, Value>, now: i64) {
    map.retain(|_, v| {
        let at = v.get("at").and_then(Value::as_i64).unwrap_or(0);
        now - at < RETENTION_SECS
    });
    while map.len() > MAX_PENDING {
        let oldest = map
            .iter()
            .min_by_key(|(_, v)| v.get("at").and_then(Value::as_i64).unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

fn entry_ids(value: &Value) -> Vec<String> {
    value
        .get("ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

async fn recall_ids(ctx: &PluginContext, ids: &[String], label: &str) {
    for id in ids {
        if let Err(error) = ctx.recall_message(id).await {
            ctx.log("warn", &format!("recall {label} {id} failed: {error}"));
        }
    }
}

async fn on_sent(ctx: &PluginContext, data: &Value) -> String {
    let cfg = ctx.config();
    if !follow(&cfg) {
        return "disabled".into();
    }
    if data.get("sender_feature").and_then(Value::as_str) == Some("recall") {
        return "skip-self".into();
    }
    let trigger = data
        .get("trigger_message_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let ids: Vec<String> = data
        .get("message_ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if trigger.is_empty() || ids.is_empty() {
        return "skip-empty".into();
    }
    let login = data.get("login_id").and_then(Value::as_str).unwrap_or("");
    let channel = data.get("channel_id").and_then(Value::as_str).unwrap_or("");
    if channel.is_empty() {
        return "skip-channel".into();
    }
    let key = pending_key(login, channel, trigger);
    let now = now_secs();
    let mut map = load_pending(ctx).await;
    prune(&mut map, now);
    let mut current = map.get(&key).map(entry_ids).unwrap_or_default();
    for id in ids {
        if !current.contains(&id) {
            current.push(id);
        }
    }
    map.insert(key, json!({"at": now, "ids": current}));
    if let Err(error) = ctx.kv_set("pending", Value::Object(map)).await {
        ctx.log("error", &format!("save pending failed: {error}"));
    }
    "recorded".into()
}

async fn on_recalled(ctx: &PluginContext, event: &EventEnvelope) -> bool {
    let cfg = ctx.config();
    if !follow(&cfg) || event.message_id.is_empty() || event.user_id == event.self_id {
        return false;
    }
    let key = pending_key(&event.login_id, &event.channel_id, &event.message_id);
    let now = now_secs();
    let mut map = load_pending(ctx).await;
    prune(&mut map, now);
    let Some(entry) = map.remove(&key) else {
        // 清理过期的，避免每次撤回都留下陈旧条目。
        let _ = ctx.kv_set("pending", Value::Object(map)).await;
        return false;
    };
    let _ = ctx.kv_set("pending", Value::Object(map)).await;
    let ids = entry_ids(&entry);
    recall_ids(ctx, &ids, "reply").await;
    ctx.log(
        "info",
        &format!(
            "follow-recall {} replies for {}",
            ids.len(),
            event.message_id
        ),
    );
    true
}

struct Recall;

#[async_trait::async_trait]
impl Plugin for Recall {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("recall manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        match event.topic.as_str() {
            "message.created" => {
                let cfg = ctx.config();
                if !enabled(&cfg) {
                    return EventResult::default();
                }
                let Some(cmd) = event.command.as_ref() else {
                    return EventResult::default();
                };
                if cmd.name != "撤回" {
                    return EventResult::default();
                }
                let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty()) else {
                    let _ = ctx
                        .send_text("请先引用要撤回的消息，再发送撤回指令。")
                        .await;
                    return EventResult {
                        action: EventAction::Consume,
                        rewrite_text: None,
                    };
                };
                if let Err(error) = ctx.recall_message(reply_id).await {
                    ctx.log("warn", &format!("recall quoted {reply_id} failed: {error}"));
                    let _ = ctx
                        .send_text(
                            "未能撤回引用消息。请检查机器人权限、消息归属和平台撤回时限后重试。",
                        )
                        .await;
                    return EventResult {
                        action: EventAction::Consume,
                        rewrite_text: None,
                    };
                }
                if !event.message_id.is_empty() {
                    if let Err(error) = ctx.recall_message(&event.message_id).await {
                        ctx.log(
                            "warn",
                            &format!(
                                "recall command message {} failed: {error}",
                                event.message_id
                            ),
                        );
                    }
                }
                EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                }
            }
            "message.recalled" => {
                on_recalled(ctx, &event).await;
                EventResult::default()
            }
            _ => EventResult::default(),
        }
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        if event == "message.sent" {
            let outcome = on_sent(ctx, &data).await;
            if outcome == "recorded" {
                ctx.log(
                    "info",
                    &format!(
                        "pending reply recorded for {}",
                        data.get("trigger_message_id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                    ),
                );
            }
        }
    }

    async fn on_panel_view(
        &self,
        _ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Ok(json!({"panel": panel}))
    }
}

fn main() {
    acumen_sdk::run(Recall);
}
