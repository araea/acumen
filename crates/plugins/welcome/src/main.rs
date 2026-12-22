use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{json, Map, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const SETTING_KEYS: [&str; 6] = [
    "welcome_text",
    "farewell_text",
    "verify_enabled",
    "verify_question",
    "verify_answer",
    "verify_timeout_seconds",
];

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn cfg_str(cfg: &Value, key: &str, default: &str) -> String {
    cfg.get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_string()
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key)
        .and_then(Value::as_u64)
        .or_else(|| {
            cfg.get(key)
                .and_then(Value::as_i64)
                .filter(|n| *n >= 0)
                .map(|n| n as u64)
        })
        .unwrap_or(default)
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
        if let Some(s) = payload.pointer(pointer).and_then(Value::as_str) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    String::new()
}

fn render(template: &str, user_id: &str, name: &str, group_id: &str) -> String {
    let display = if name.trim().is_empty() { user_id } else { name };
    let at = if user_id.is_empty() {
        String::new()
    } else {
        format!("@{user_id}")
    };
    template
        .replace("{user_id}", user_id)
        .replace("{user}", user_id)
        .replace("{name}", display)
        .replace("{group_id}", group_id)
        .replace("{group}", group_id)
        .replace("{at}", &at)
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

async fn load_waiters(ctx: &PluginContext) -> Map<String, Value> {
    match ctx.kv_get("verify_waiters").await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    }
}
fn user_id_of(event: &EventEnvelope) -> String {
    if !event.user_id.is_empty() {
        return event.user_id.clone();
    }
    for pointer in ["/member/user/id", "/user/id", "/satori_qq/actual_user_id"] {
        if let Some(value) = event.payload.pointer(pointer) {
            let id = value_id(value);
            if !id.is_empty() {
                return id;
            }
        }
    }
    String::new()
}

fn user_name_of(event: &EventEnvelope) -> String {
    payload_str(
        &event.payload,
        &["/member/user/name", "/member/nick", "/user/name"],
    )
}

fn group_id_of(event: &EventEnvelope) -> String {
    if let Some(group) = &event.group_id {
        if !group.is_empty() {
            return group.clone();
        }
    }
    for pointer in ["/guild/id", "/channel/id"] {
        if let Some(value) = event.payload.pointer(pointer) {
            let id = value_id(value);
            if !id.is_empty() {
                return id;
            }
        }
    }
    String::new()
}
async fn handle_join(ctx: &PluginContext, event: &EventEnvelope) {
    let cfg = effective_config(ctx).await;
    let user_id = user_id_of(event);
    let name = user_name_of(event);
    let group_id = group_id_of(event);
    let welcome = render(
        &cfg_str(&cfg, "welcome_text", ""),
        &user_id,
        &name,
        &group_id,
    );
    if !welcome.trim().is_empty() {
        if let Err(error) = ctx.send_text(&welcome).await {
            ctx.log("error", &format!("welcome send failed: {error}"));
        }
    }
    let verify_enabled = cfg_bool(&cfg, "verify_enabled", false);
    let answer = cfg_str(&cfg, "verify_answer", "");
    let question = cfg_str(&cfg, "verify_question", "");
    if !verify_enabled || answer.trim().is_empty() || group_id.is_empty() || user_id.is_empty() {
        return;
    }
    if !question.trim().is_empty() {
        let text = render(&question, &user_id, &name, &group_id);
        if let Err(error) = ctx.send_text(&text).await {
            ctx.log("error", &format!("verify question send failed: {error}"));
        }
    }
    let timeout_seconds = cfg_u64(&cfg, "verify_timeout_seconds", 60).clamp(5, 300);
    let params = json!({
        "group_id": group_id,
        "user_id": user_id,
        "timeout_ms": timeout_seconds * 1000,
        "topics": ["message.created"],
    });
    match ctx.matcher_submit(params).await {
        Ok(value) => {
            if let Some(wait_id) = value.get("wait_id").and_then(Value::as_str) {
                let mut waiters = load_waiters(ctx).await;
                waiters.insert(
                    wait_id.to_string(),
                    json!({
                        "wait_id": wait_id,
                        "user_id": user_id,
                        "group_id": group_id,
                        "channel_id": event.channel_id,
                        "answer": answer,
                        "question": question,
                        "timeout_seconds": timeout_seconds,
                        "created_at": now_ms(),
                    }),
                );
                if let Err(error) = ctx.kv_set("verify_waiters", Value::Object(waiters)).await {
                    ctx.log("warn", &format!("save verify_waiters failed: {error}"));
                }
                ctx.log("info", &format!("verify waiting {wait_id} for {user_id}"));
            }
        }
        Err(error) => ctx.log("warn", &format!("matcher_submit failed: {error}")),
    }
}

async fn handle_leave(ctx: &PluginContext, event: &EventEnvelope) {
    let cfg = effective_config(ctx).await;
    let user_id = user_id_of(event);
    let name = user_name_of(event);
    let group_id = group_id_of(event);
    let farewell = render(
        &cfg_str(&cfg, "farewell_text", ""),
        &user_id,
        &name,
        &group_id,
    );
    if !farewell.trim().is_empty() {
        if let Err(error) = ctx.send_text(&farewell).await {
            ctx.log("error", &format!("farewell send failed: {error}"));
        }
    }
}
async fn summary_text(ctx: &PluginContext) -> String {
    let cfg = effective_config(ctx).await;
    let enabled = cfg_bool(&cfg, "verify_enabled", false);
    let verify = if enabled {
        format!(
            "开启（问题：{}；答案：{}；超时 {} 秒）",
            cfg_str(&cfg, "verify_question", ""),
            cfg_str(&cfg, "verify_answer", ""),
            cfg_u64(&cfg, "verify_timeout_seconds", 60)
        )
    } else {
        "关闭".to_string()
    };
    format!(
        "欢迎语：{}\n送别语：{}\n入群验证：{}",
        cfg_str(&cfg, "welcome_text", ""),
        cfg_str(&cfg, "farewell_text", ""),
        verify
    )
}

async fn preview_text(ctx: &PluginContext, event: &EventEnvelope) -> String {
    let cfg = effective_config(ctx).await;
    let user_id = user_id_of(event);
    let name = user_name_of(event);
    let group_id = group_id_of(event);
    let text = render(
        &cfg_str(&cfg, "welcome_text", ""),
        &user_id,
        &name,
        &group_id,
    );
    if text.trim().is_empty() {
        "尚未设置欢迎语".to_string()
    } else {
        text
    }
}

async fn run_command(ctx: &PluginContext, event: &EventEnvelope, args: &str) -> String {
    if args.is_empty() || args == "列表" {
        return summary_text(ctx).await;
    }
    if args == "预览" {
        return preview_text(ctx, event).await;
    }
    if let Some(rest) = args.strip_prefix("设置欢迎语") {
        let text = rest.trim();
        if text.is_empty() {
            return "用法：欢迎 设置欢迎语 <内容>".to_string();
        }
        return match update_settings(ctx, &[("welcome_text", json!(text))]).await {
            Ok(()) => "已更新欢迎语".to_string(),
            Err(error) => format!("保存失败：{error}"),
        };
    }
    if args == "关闭验证" {
        return match update_settings(ctx, &[("verify_enabled", json!(false))]).await {
            Ok(()) => "已关闭入群验证".to_string(),
            Err(error) => format!("保存失败：{error}"),
        };
    }
    if let Some(rest) = args.strip_prefix("设置验证") {
        let rest = rest.trim();
        let pair = rest
            .split_once('|')
            .or_else(|| rest.split_once('｜'));
        let Some((question, answer)) = pair else {
            return "用法：欢迎 设置验证 <问题>|<答案>".to_string();
        };
        let question = question.trim();
        let answer = answer.trim();
        if question.is_empty() || answer.is_empty() {
            return "用法：欢迎 设置验证 <问题>|<答案>".to_string();
        }
        return match update_settings(
            ctx,
            &[
                ("verify_question", json!(question)),
                ("verify_answer", json!(answer)),
                ("verify_enabled", json!(true)),
            ],
        )
        .await
        {
            Ok(()) => format!("已开启入群验证：{question}（答案：{answer}）"),
            Err(error) => format!("保存失败：{error}"),
        };
    }
    "用法：欢迎 [预览|设置欢迎语 <内容>|设置验证 <问题>|<答案>|关闭验证]".to_string()
}
async fn handle_matched(ctx: &PluginContext, data: Value) {
    let wait_id = data
        .get("wait_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(wait_id) = wait_id else {
        ctx.log("warn", "matcher.matched without wait_id");
        return;
    };
    let event = data.get("event").cloned().unwrap_or(Value::Null);
    let text = event
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut waiters = match ctx.kv_get("verify_waiters").await {
        Ok(Some(Value::Object(map))) => map,
        Ok(_) => return,
        Err(error) => {
            ctx.log("warn", &format!("load verify_waiters failed: {error}"));
            return;
        }
    };
    let Some(entry) = waiters.remove(&wait_id) else {
        return;
    };
    if let Err(error) = ctx
        .kv_set("verify_waiters", Value::Object(waiters))
        .await
    {
        ctx.log("warn", &format!("save verify_waiters failed: {error}"));
    }
    let answer = entry
        .get("answer")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let passed = !answer.is_empty() && text.to_lowercase() == answer.to_lowercase();
    let channel = entry
        .get("channel_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            event
                .get("channel_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let message = if passed {
        "验证通过，欢迎加入本群！"
    } else {
        "验证答案不正确。"
    };
    let result = if channel.is_empty() {
        ctx.send_text(message).await
    } else {
        ctx.send_to(&channel, message, None).await
    };
    if let Err(error) = result {
        ctx.log("warn", &format!("verify result send failed: {error}"));
    }
    ctx.log(
        "info",
        &format!("verify {wait_id} user={} passed={passed}", entry.get("user_id").and_then(Value::as_str).unwrap_or("")),
    );
}

async fn handle_expired(ctx: &PluginContext, data: Value) {
    let Some(wait_id) = data.get("wait_id").and_then(Value::as_str) else {
        return;
    };
    let mut waiters = match ctx.kv_get("verify_waiters").await {
        Ok(Some(Value::Object(map))) => map,
        _ => return,
    };
    let Some(entry) = waiters.remove(wait_id) else {
        return;
    };
    let _ = ctx.kv_set("verify_waiters", Value::Object(waiters)).await;
    let channel = entry
        .get("channel_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let message = "入群验证超时，请联系管理员。";
    let result = if channel.is_empty() {
        ctx.send_text(message).await
    } else {
        ctx.send_to(&channel, message, None).await
    };
    if let Err(error) = result {
        ctx.log("warn", &format!("verify timeout send failed: {error}"));
    }
}
struct Welcome;

#[async_trait::async_trait]
impl Plugin for Welcome {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("welcome manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        match event.topic.as_str() {
            "notice.group_increase" => {
                handle_join(ctx, &event).await;
                EventResult { action: EventAction::Consume, rewrite_text: None }
            }
            "notice.group_decrease" => {
                handle_leave(ctx, &event).await;
                EventResult { action: EventAction::Consume, rewrite_text: None }
            }
            "message.created" => {
                let Some(cmd) = event.command.as_ref() else {
                    return EventResult::default();
                };
                if cmd.name != "欢迎" {
                    return EventResult::default();
                }
                let args = cmd.args.trim().to_string();
                let reply = run_command(ctx, &event, &args).await;
                if !reply.trim().is_empty() {
                    if let Err(error) = ctx.send_text(&reply).await {
                        ctx.log("error", &format!("welcome command send failed: {error}"));
                    }
                }
                EventResult { action: EventAction::Consume, rewrite_text: None }
            }
            _ => EventResult::default(),
        }
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        match event {
            "matcher.matched" => handle_matched(ctx, data).await,
            "matcher.expired" => handle_expired(ctx, data).await,
            _ => {}
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "welcome_console" {
            return Ok(json!({}));
        }
        let cfg = effective_config(ctx).await;
        let waiters = load_waiters(ctx).await.len();
        let verify_enabled = cfg_bool(&cfg, "verify_enabled", false);
        let welcome_text = cfg_str(&cfg, "welcome_text", "");
        let farewell_text = cfg_str(&cfg, "farewell_text", "");
        let verify_question = cfg_str(&cfg, "verify_question", "");
        let verify_answer = cfg_str(&cfg, "verify_answer", "");
        let verify_timeout_seconds = cfg_u64(&cfg, "verify_timeout_seconds", 60);
        let summary = format!(
            "欢迎语：{}；送别语：{}；入群验证：{}；待验证：{}",
            welcome_text,
            farewell_text,
            if verify_enabled { "开启" } else { "关闭" },
            waiters
        );
        Ok(json!({
            "panel": "welcome_console",
            "enabled": true,
            "welcome_text": welcome_text,
            "farewell_text": farewell_text,
            "verify_enabled": verify_enabled,
            "verify_question": verify_question,
            "verify_answer": verify_answer,
            "verify_timeout_seconds": verify_timeout_seconds,
            "pending_verify": waiters,
            "waiters": waiters,
            "summary": summary,
            "config": cfg,
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "welcome_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        match action {
            "preview" => {
                let cfg = effective_config(ctx).await;
                let welcome = render(&cfg_str(&cfg, "welcome_text", ""), "新成员", "新成员", "");
                let farewell = render(&cfg_str(&cfg, "farewell_text", ""), "新成员", "新成员", "");
                let text = if welcome.trim().is_empty() { farewell.clone() } else { welcome.clone() };
                Ok(json!({
                    "ok": true,
                    "text": text,
                    "welcome_text": welcome,
                    "farewell_text": farewell,
                    "verify_enabled": cfg_bool(&cfg, "verify_enabled", false),
                    "verify_question": cfg_str(&cfg, "verify_question", ""),
                }))
            }
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }
}

fn main() {
    acumen_sdk::run(Welcome);
}
