use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, ParsedCommand, Plugin, PluginContext};
use serde_json::{Map, Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

const PROMPT_QUOTE: &str = "引用一条要处理的消息，再发「加精」或「取消加精」。";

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

fn cfg_list(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn sender_name(event: &EventEnvelope) -> String {
    for pointer in ["/member/nick", "/member/user/name", "/user/name"] {
        if let Some(name) = event.payload.pointer(pointer).and_then(Value::as_str) {
            if !name.trim().is_empty() {
                return name.to_string();
            }
        }
    }
    String::new()
}

fn can_operate(cfg: &Value, event: &EventEnvelope) -> bool {
    let admins = cfg_list(cfg, "admins");
    admins.is_empty() || admins.iter().any(|id| id == &event.user_id)
}

fn target_message_id(event: &EventEnvelope, args: &str) -> Option<String> {
    if let Some(id) = event.reply_to.clone().filter(|value| !value.is_empty()) {
        return Some(id);
    }
    let trimmed = args.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return None;
    }
    Some(trimmed.to_string())
}

async fn load_essences(ctx: &PluginContext) -> Map<String, Value> {
    match ctx.kv_get("essences").await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    }
}

async fn save_essences(ctx: &PluginContext, map: &Map<String, Value>) -> Result<(), ProtoError> {
    ctx.kv_set("essences", Value::Object(map.clone())).await
}

async fn add_essence(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    group_id: &str,
    message_id: &str,
) -> String {
    let mut map = load_essences(ctx).await;
    let mut entries = map
        .get(group_id)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if entries
        .iter()
        .any(|entry| entry.get("message_id").and_then(Value::as_str) == Some(message_id))
    {
        return "这条消息已经是精华了。".to_string();
    }
    entries.push(json!({
        "message_id": message_id,
        "operator_id": event.user_id,
        "operator_name": sender_name(event),
        "added_at": now_secs(),
    }));
    let limit = cfg_u64(cfg, "max_items_per_group", 100).clamp(1, 500) as usize;
    if entries.len() > limit {
        let drop_count = entries.len() - limit;
        entries.drain(0..drop_count);
    }
    map.insert(group_id.to_string(), Value::Array(entries));
    if let Err(error) = save_essences(ctx, &map).await {
        return format!("保存精华失败：{error}");
    }
    ctx.log(
        "info",
        &format!(
            "essence added group={group_id} message={message_id} by={}",
            event.user_id
        ),
    );
    "已设为精华。".to_string()
}

async fn remove_essence(
    ctx: &PluginContext,
    event: &EventEnvelope,
    group_id: &str,
    message_id: &str,
) -> String {
    let mut map = load_essences(ctx).await;
    let Some(entries) = map.get(group_id).and_then(Value::as_array).cloned() else {
        return "这条消息不在精华记录里。".to_string();
    };
    let before = entries.len();
    let kept: Vec<Value> = entries
        .into_iter()
        .filter(|entry| entry.get("message_id").and_then(Value::as_str) != Some(message_id))
        .collect();
    if kept.len() == before {
        return "这条消息不在精华记录里。".to_string();
    }
    if kept.is_empty() {
        map.remove(group_id);
    } else {
        map.insert(group_id.to_string(), Value::Array(kept));
    }
    if let Err(error) = save_essences(ctx, &map).await {
        return format!("保存精华失败：{error}");
    }
    ctx.log(
        "info",
        &format!(
            "essence removed group={group_id} message={message_id} by={}",
            event.user_id
        ),
    );
    "已移出精华。".to_string()
}

async fn list_essences(ctx: &PluginContext, group_id: &str) -> String {
    let map = load_essences(ctx).await;
    let entries = map
        .get(group_id)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if entries.is_empty() {
        return "本群还没有精华消息。".to_string();
    }
    let mut lines = vec![format!("本群精华消息（{} 条）：", entries.len())];
    for (index, entry) in entries.iter().enumerate() {
        let message_id = entry
            .get("message_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let operator = entry
            .get("operator_name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .or_else(|| entry.get("operator_id").and_then(Value::as_str))
            .unwrap_or("");
        let added_at = entry.get("added_at").and_then(Value::as_i64).unwrap_or(0);
        lines.push(format!(
            "{}. {message_id} · 操作人 {operator} · {added_at}",
            index + 1
        ));
    }
    lines.join("\n")
}

async fn run_command(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    cmd: &ParsedCommand,
) -> String {
    let Some(group_id) = event.group_id.clone().filter(|group| !group.is_empty()) else {
        return "加精是群里的动作：在群里引用一条消息再发「加精」。".to_string();
    };
    match cmd.name.as_str() {
        "加精" => {
            if !can_operate(cfg, event) {
                return "加精要群主或管理员来按。".to_string();
            }
            let Some(message_id) = target_message_id(event, &cmd.args) else {
                return PROMPT_QUOTE.to_string();
            };
            add_essence(ctx, cfg, event, &group_id, &message_id).await
        }
        "取消加精" => {
            if !can_operate(cfg, event) {
                return "加精要群主或管理员来按。".to_string();
            }
            let Some(message_id) = target_message_id(event, &cmd.args) else {
                return "引用一条要移出精华的消息，再发「取消加精」。".to_string();
            };
            remove_essence(ctx, event, &group_id, &message_id).await
        }
        "精华" => list_essences(ctx, &group_id).await,
        _ => "用法：加精 / 取消加精 / 精华".to_string(),
    }
}

struct Essence;

#[async_trait::async_trait]
impl Plugin for Essence {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("essence manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if !matches!(cmd.name.as_str(), "加精" | "取消加精" | "精华") {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        let reply = run_command(ctx, &cfg, &event, cmd).await;
        if let Err(error) = ctx.send_text(&reply).await {
            ctx.log("error", &format!("essence send failed: {error}"));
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
    ) -> Result<Value, ProtoError> {
        if panel != "essence_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let map = load_essences(ctx).await;
        let mut groups = Vec::new();
        let mut total = 0usize;
        for (group_id, value) in &map {
            let entries = value.as_array().cloned().unwrap_or_default();
            total += entries.len();
            groups.push(json!({
                "group_id": group_id,
                "count": entries.len(),
                "entries": entries,
            }));
        }
        Ok(json!({
            "panel": "essence_console",
            "enabled": cfg_bool(&cfg, "enabled", true),
            "admins": cfg_list(&cfg, "admins"),
            "total": total,
            "groups": groups,
            "summary": format!("{} 个群共 {} 条精华", map.len(), total),
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "essence_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        if action == "clear_all" {
            ctx.kv_del("essences").await?;
            ctx.log("info", "essence cleared all entries via panel");
            return Ok(json!({ "ok": true, "cleared": "essences" }));
        }
        Err(ProtoError::new(
            "unknown_action",
            format!("unknown action {action}"),
        ))
    }
}

fn main() {
    acumen_sdk::run(Essence);
}
