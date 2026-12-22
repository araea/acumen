use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{json, Map, Value};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

const SUPPRESS_MS: i64 = 60_000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn id_list(cfg: &Value, key: &str) -> Vec<String> {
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

#[derive(Clone, Debug)]
struct Rule {
    match_text: String,
    action: String,
    minutes: u64,
    message: String,
    source: String,
}

fn parse_action(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "recall" | "撤回" => "recall",
        "mute" | "禁言" => "mute",
        "recall_mute" | "撤回禁言" | "recall+mute" => "recall_mute",
        "remind" | "alert" | "提醒" => "remind",
        _ => "remind",
    }
    .to_string()
}
fn parse_rule(value: &Value, source: &str) -> Option<Rule> {
    if let Some(text) = value.as_str() {
        let keyword = text.trim();
        if keyword.is_empty() {
            return None;
        }
        return Some(Rule {
            match_text: keyword.to_string(),
            action: "remind".to_string(),
            minutes: 10,
            message: String::new(),
            source: source.to_string(),
        });
    }
    let obj = value.as_object()?;
    let keyword = obj
        .get("match")
        .and_then(Value::as_str)
        .or_else(|| obj.get("keyword").and_then(Value::as_str))
        .unwrap_or("")
        .trim();
    if keyword.is_empty() {
        return None;
    }
    let action = parse_action(
        obj.get("action")
            .and_then(Value::as_str)
            .unwrap_or("remind"),
    );
    let minutes = obj
        .get("minutes")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(1, 43200);
    let message = obj
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(Rule {
        match_text: keyword.to_string(),
        action,
        minutes,
        message,
        source: source.to_string(),
    })
}

async fn effective_rules(ctx: &PluginContext, cfg: &Value) -> Vec<Rule> {
    let mut rules = Vec::new();
    if let Some(items) = cfg.get("rules").and_then(Value::as_array) {
        for item in items {
            if let Some(rule) = parse_rule(item, "config") {
                rules.push(rule);
            }
        }
    }
    if let Ok(Some(Value::Array(items))) = ctx.kv_get("rules_custom").await {
        for item in &items {
            if let Some(rule) = parse_rule(item, "custom") {
                rules.push(rule);
            }
        }
    }
    rules
}

fn matches_rule(text: &str, pattern: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if pattern.len() >= 2 && pattern.starts_with('/') && pattern.ends_with('/') {
        let inner = &pattern[1..pattern.len() - 1];
        if inner.is_empty() {
            return false;
        }
        return text.to_lowercase().contains(&inner.to_lowercase());
    }
    text.contains(pattern)
}
fn role_is_staff(role: &Value) -> bool {
    let check = |name: &str| {
        name.eq_ignore_ascii_case("ADMIN") || name.eq_ignore_ascii_case("OWNER")
    };
    if let Some(name) = role.as_str() {
        return check(name);
    }
    for key in ["id", "name", "role"] {
        if let Some(name) = role.get(key).and_then(Value::as_str) {
            if check(name) {
                return true;
            }
        }
    }
    false
}

async fn is_staff(ctx: &PluginContext, group_id: &str, user_id: &str) -> bool {
    if group_id.is_empty() || user_id.is_empty() {
        return false;
    }
    match ctx.member_get(group_id, user_id).await {
        Ok(value) => {
            let member = value.get("member").unwrap_or(&value);
            member
                .get("roles")
                .and_then(Value::as_array)
                .map(|roles| roles.iter().any(role_is_staff))
                .unwrap_or(false)
        }
        Err(_) => false,
    }
}

fn render_message(template: &str, event: &EventEnvelope, keyword: &str) -> String {
    let user = event.user_id.as_str();
    let group = event.group_id.as_deref().unwrap_or("");
    let name = event
        .payload
        .pointer("/member/user/name")
        .or_else(|| event.payload.pointer("/user/name"))
        .and_then(Value::as_str)
        .unwrap_or(user);
    template
        .replace("{user_id}", user)
        .replace("{user}", user)
        .replace("{name}", name)
        .replace("{group_id}", group)
        .replace("{group}", group)
        .replace("{match}", keyword)
        .replace("{keyword}", keyword)
        .replace("{word}", keyword)
}

async fn bump_hit(ctx: &PluginContext, keyword: &str) -> u64 {
    let mut map: Map<String, Value> = match ctx.kv_get("hits").await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    };
    let next = map.get(keyword).and_then(Value::as_u64).unwrap_or(0) + 1;
    map.insert(keyword.to_string(), json!(next));
    if let Err(error) = ctx.kv_set("hits", Value::Object(map)).await {
        ctx.log("warn", &format!("save hits failed: {error}"));
    }
    next
}

fn suppress_key(scope: &str, rule: &Rule) -> String {
    let keyword: String = rule.match_text.chars().take(80).collect();
    format!("suppress:{scope}:{keyword}")
}
fn make_op_id(event: &EventEnvelope, rule: &Rule) -> String {
    let mut hasher = DefaultHasher::new();
    event.message_id.hash(&mut hasher);
    event.group_id.hash(&mut hasher);
    event.user_id.hash(&mut hasher);
    rule.match_text.hash(&mut hasher);
    format!("kg-{:016x}", hasher.finish())
}

async fn send_notice(ctx: &PluginContext, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    if let Err(error) = ctx.send_text(text).await {
        ctx.log("error", &format!("keyword_guard send failed: {error}"));
    }
}
async fn fire_action(ctx: &PluginContext, event: &EventEnvelope, rule: &Rule) -> bool {
    let mut handled = false;
    let custom = if rule.message.trim().is_empty() {
        None
    } else {
        Some(render_message(&rule.message, event, &rule.match_text))
    };
    if rule.action == "remind" {
        let text = custom.unwrap_or_else(|| format!("请注意，消息包含违禁词：{}", rule.match_text));
        send_notice(ctx, &text).await;
    } else if let Some(text) = custom {
        send_notice(ctx, &text).await;
    }
    if rule.action == "recall" || rule.action == "recall_mute" {
        if event.message_id.is_empty() {
            ctx.log("warn", "recall skipped: empty message_id");
        } else {
            match ctx
                .call("recall_message", json!({"message_id": event.message_id}))
                .await
            {
                Ok(_) => handled = true,
                Err(error) => ctx.log("warn", &format!("recall failed: {error}")),
            }
        }
    }
    if rule.action == "mute" || rule.action == "recall_mute" {
        let group = event.group_id.clone().filter(|g| !g.is_empty());
        if let Some(group) = group {
            if event.user_id.is_empty() {
                ctx.log("warn", "mute skipped: empty user_id");
            } else {
                let op_id = make_op_id(event, rule);
                let params = json!({
                    "action": "mute",
                    "group_id": group,
                    "user_id": event.user_id,
                    "minutes": rule.minutes,
                    "op_id": op_id,
                });
                match ctx.call("group_action", params).await {
                    Ok(_) => handled = true,
                    Err(error) => ctx.log("warn", &format!("mute failed: {error}")),
                }
            }
        } else {
            ctx.log("warn", "mute skipped: no group");
        }
    }
    handled
}
async fn load_custom(ctx: &PluginContext) -> Vec<Value> {
    match ctx.kv_get("rules_custom").await {
        Ok(Some(Value::Array(items))) => items,
        _ => Vec::new(),
    }
}

async fn list_text(ctx: &PluginContext, cfg: &Value) -> String {
    let rules = effective_rules(ctx, cfg).await;
    if rules.is_empty() {
        return "当前没有违禁词规则。".to_string();
    }
    let hits = ctx.kv_get("hits").await.ok().flatten().unwrap_or(json!({}));
    let mut lines = vec![format!("违禁词规则（{} 条）：", rules.len())];
    for (index, rule) in rules.iter().enumerate() {
        let count = hits
            .get(&rule.match_text)
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let action = match rule.action.as_str() {
            "mute" => format!("mute {}分钟", rule.minutes),
            "recall_mute" => format!("recall_mute {}分钟", rule.minutes),
            other => other.to_string(),
        };
        let source = if rule.source == "custom" { "（自定义）" } else { "" };
        let notice = if rule.message.trim().is_empty() {
            String::new()
        } else {
            format!(" 提示：{}", rule.message)
        };
        lines.push(format!(
            "{}. {} [{}] 命中{}次{}{}",
            index + 1,
            rule.match_text,
            action,
            count,
            source,
            notice
        ));
    }
    lines.join("\n")
}
fn scope_id(event: &EventEnvelope) -> String {
    event
        .group_id
        .clone()
        .filter(|g| !g.is_empty())
        .unwrap_or_else(|| event.channel_id.clone())
}

async fn clear_suppress(ctx: &PluginContext, event: &EventEnvelope, keyword: &str) {
    let scope = scope_id(event);
    let rule = Rule {
        match_text: keyword.to_string(),
        action: String::new(),
        minutes: 0,
        message: String::new(),
        source: "custom".to_string(),
    };
    let key = suppress_key(&scope, &rule);
    let _ = ctx.kv_del(&key).await;
}
async fn command_add(ctx: &PluginContext, event: &EventEnvelope, rest: &str) -> String {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let Some(first) = tokens.first() else {
        return "用法：违禁词 添加 <词> [remind|recall|mute|recall_mute] [分钟]".to_string();
    };
    let keyword = first.trim();
    if keyword.is_empty() {
        return "用法：违禁词 添加 <词> [remind|recall|mute|recall_mute] [分钟]".to_string();
    }
    let mut action = "remind".to_string();
    let mut minutes = 10u64;
    if let Some(token) = tokens.get(1) {
        let lower = token.to_lowercase();
        if matches!(lower.as_str(), "remind" | "recall" | "mute" | "recall_mute") {
            action = lower;
            if let Some(minutes_token) = tokens.get(2) {
                if let Ok(value) = minutes_token.parse::<u64>() {
                    minutes = value.clamp(1, 43200);
                }
            }
        } else if let Ok(value) = token.parse::<u64>() {
            minutes = value.clamp(1, 43200);
        }
    }
    let new_rule = json!({
        "match": keyword,
        "action": action,
        "minutes": minutes,
        "message": "",
    });
    let mut rules = load_custom(ctx).await;
    let mut updated = false;
    for item in rules.iter_mut() {
        if item.get("match").and_then(Value::as_str) == Some(keyword) {
            *item = new_rule.clone();
            updated = true;
            break;
        }
    }
    if !updated {
        rules.push(new_rule);
    }
    if let Err(error) = ctx.kv_set("rules_custom", Value::Array(rules)).await {
        return format!("保存失败：{error}");
    }
    clear_suppress(ctx, event, keyword).await;
    if updated {
        format!("已更新规则：{keyword}（{action}，{minutes} 分钟）")
    } else {
        format!("已添加规则：{keyword}（{action}，{minutes} 分钟）")
    }
}
async fn command_delete(ctx: &PluginContext, event: &EventEnvelope, rest: &str) -> String {
    let keyword = rest.trim();
    if keyword.is_empty() {
        return "用法：违禁词 删除 <词>".to_string();
    }
    let mut rules = load_custom(ctx).await;
    let before = rules.len();
    rules.retain(|item| {
        if let Some(text) = item.as_str() {
            return text.trim() != keyword;
        }
        item.get("match").and_then(Value::as_str).map(str::trim) != Some(keyword)
    });
    if rules.len() == before {
        return format!("未找到自定义规则：{keyword}");
    }
    if let Err(error) = ctx.kv_set("rules_custom", Value::Array(rules)).await {
        return format!("保存失败：{error}");
    }
    clear_suppress(ctx, event, keyword).await;
    format!("已删除规则：{keyword}")
}

async fn run_command(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    args: &str,
) -> String {
    if args.is_empty() || args == "列表" {
        return list_text(ctx, cfg).await;
    }
    if let Some(rest) = args.strip_prefix("添加") {
        return command_add(ctx, event, rest).await;
    }
    if let Some(rest) = args.strip_prefix("删除") {
        return command_delete(ctx, event, rest).await;
    }
    "用法：违禁词 [列表|添加 <词> [remind|recall|mute|recall_mute] [分钟]|删除 <词>]".to_string()
}
async fn guard_message(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope) -> EventResult {
    if event.text.trim().is_empty() {
        return EventResult::default();
    }
    let user_id = &event.user_id;
    if id_list(cfg, "exempt_users").iter().any(|u| u == user_id)
        || id_list(cfg, "admins").iter().any(|u| u == user_id)
    {
        return EventResult::default();
    }
    let rules = effective_rules(ctx, cfg).await;
    let Some(rule) = rules.iter().find(|r| matches_rule(&event.text, &r.match_text)) else {
        return EventResult::default();
    };
    if let Some(group) = event.group_id.as_deref() {
        if is_staff(ctx, group, user_id).await {
            return EventResult::default();
        }
    }
    bump_hit(ctx, &rule.match_text).await;
    let scope = scope_id(event);
    let key = suppress_key(&scope, rule);
    let last = ctx
        .kv_get(&key)
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let now = now_ms();
    if last > 0 && now >= last && now - last < SUPPRESS_MS {
        return EventResult::default();
    }
    if let Err(error) = ctx.kv_set(&key, json!(now)).await {
        ctx.log("warn", &format!("save suppress failed: {error}"));
    }
    let handled = fire_action(ctx, event, rule).await;
    if handled {
        EventResult { action: EventAction::Consume, rewrite_text: None }
    } else {
        EventResult::default()
    }
}
struct KeywordGuard;

#[async_trait::async_trait]
impl Plugin for KeywordGuard {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("keyword_guard manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        if let Some(cmd) = event.command.as_ref() {
            if cmd.name == "违禁词" {
                let args = cmd.args.trim().to_string();
                let reply = run_command(ctx, &cfg, &event, &args).await;
                if !reply.trim().is_empty() {
                    if let Err(error) = ctx.send_text(&reply).await {
                        ctx.log("error", &format!("keyword_guard command send failed: {error}"));
                    }
                }
                return EventResult { action: EventAction::Consume, rewrite_text: None };
            }
            return EventResult::default();
        }
        guard_message(ctx, &cfg, &event).await
    }
    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "keyword_guard_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let rules = effective_rules(ctx, &cfg).await;
        let hits = ctx.kv_get("hits").await.ok().flatten().unwrap_or(json!({}));
        let mut rules_view = Vec::new();
        let mut custom_view = Vec::new();
        let mut config_view = Vec::new();
        for rule in &rules {
            let count = hits
                .get(&rule.match_text)
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let item = json!({
                "match": rule.match_text,
                "action": rule.action,
                "minutes": rule.minutes,
                "message": rule.message,
                "source": rule.source,
                "hits": count,
            });
            rules_view.push(item.clone());
            if rule.source == "custom" {
                custom_view.push(item);
            } else {
                config_view.push(item);
            }
        }
        Ok(json!({
            "panel": "keyword_guard_console",
            "enabled": cfg_bool(&cfg, "enabled", true),
            "rules": rules_view,
            "config_rules": config_view,
            "custom_rules": custom_view,
            "hits": hits,
            "exempt_users": id_list(&cfg, "exempt_users"),
            "admins": id_list(&cfg, "admins"),
            "summary": format!("{} 条规则", rules.len()),
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "keyword_guard_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        match action {
            "clear_hits" => {
                ctx.kv_del("hits").await?;
                Ok(json!({"ok": true, "cleared": "hits"}))
            }
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }
}

fn main() {
    acumen_sdk::run(KeywordGuard);
}
