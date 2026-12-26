use crate::{Config, book_lock, cmd, model};
use acumen_proto::ProtoError;
use acumen_sdk::PluginContext;
use serde_json::{Value, json};

pub async fn view(ctx: &PluginContext, panel: &str, _params: Value) -> Result<Value, ProtoError> {
    let cfg = Config::from_value(&ctx.config());
    let _guard = book_lock().lock().await;
    let book = model::load_book(ctx);
    let enabled_rules = book.rules.iter().filter(|r| r.enabled).count();
    let summary = format!(
        "规则 {} 条（启用 {}），回收站 {} 条；包含上限 {} 字，规则冷却 {} 秒，个人冷却 {} 秒，每分钟 {} 次",
        book.rules.len(),
        enabled_rules,
        book.trash.len(),
        cfg.limits.contains_max_chars,
        cfg.limits.cooldown_seconds,
        cfg.limits.user_cooldown_seconds,
        cfg.limits.per_minute
    );
    Ok(json!({
        "panel": panel,
        "enabled": cfg.enabled,
        "quote": cfg.quote,
        "menu": cfg.menu,
        "managers": cfg.managers,
        "rules": book.rules,
        "trash": book.trash,
        "limits": {
            "contains_max_chars": cfg.limits.contains_max_chars,
            "cooldown_seconds": cfg.limits.cooldown_seconds,
            "user_cooldown_seconds": cfg.limits.user_cooldown_seconds,
            "per_minute": cfg.limits.per_minute
        },
        "summary": summary,
        "placeholders": ["{at}", "{name}", "{keyword}", "{user_id}", "{group_id}", "{time}", "{date}", "{weekday}", "{greeting}", "{image:URL}", "{face:ID}", "{甲|乙}"]
    }))
}

pub async fn action(
    ctx: &PluginContext,
    _panel: &str,
    action: &str,
    params: Value,
) -> Result<Value, ProtoError> {
    let cfg = Config::from_value(&ctx.config());
    match action {
        "trial" => {
            let text = params.get("text").and_then(Value::as_str).unwrap_or("");
            let group = params
                .get("group")
                .and_then(Value::as_str)
                .filter(|g| !g.is_empty());
            let at_bot = params
                .get("at_bot")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let trial = cmd::trial(ctx, &cfg, text, group, at_bot).await;
            let message = trial
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Ok(json!({"ok": true, "trial": trial, "message": message}))
        }
        "save_rule" => save_rule(ctx, params).await,
        "toggle_rule" => toggle_rule(ctx, params).await,
        "delete_rule" => delete_rule(ctx, params).await,
        "restore_rule" => restore_rule(ctx, params).await,
        other => Err(ProtoError::new(
            "unsupported",
            format!("unknown panel action {other}"),
        )),
    }
}

async fn save_rule(ctx: &PluginContext, params: Value) -> Result<Value, ProtoError> {
    let raw = params.get("rule").cloned().unwrap_or(params);
    let mut rule: model::Rule = serde_json::from_value(raw)
        .map_err(|e| ProtoError::new("bad_params", format!("rule: {e}")))?;
    rule.tidy();
    if let Some(problem) = rule.problem() {
        return Err(ProtoError::new("bad_params", problem));
    }
    let now = model::now_secs();
    rule.updated_at = now;
    if rule.author.trim().is_empty() {
        rule.author = "console".into();
    }
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    if rule.id == 0 {
        if book.rules.len() >= model::MAX_RULES {
            return Err(ProtoError::new("too_many", "rule limit reached"));
        }
        let next = book
            .rules
            .iter()
            .map(|r| r.id)
            .max()
            .unwrap_or(0)
            .max(book.next_id)
            + 1;
        rule.id = next;
        rule.created_at = now;
        book.next_id = next;
        book.rules.push(rule.clone());
    } else {
        match book.rules.iter_mut().find(|r| r.id == rule.id) {
            Some(slot) => {
                if rule.created_at == 0 {
                    rule.created_at = slot.created_at;
                }
                *slot = rule.clone();
            }
            None => {
                return Err(ProtoError::new(
                    "not_found",
                    format!("rule {} not found", rule.id),
                ));
            }
        }
    }
    model::save_book(ctx, &book).map_err(|e| ProtoError::new("io", e))?;
    Ok(json!({"ok": true, "id": rule.id, "rule": rule}))
}

fn id_of(params: &Value) -> Result<u32, ProtoError> {
    params
        .get("id")
        .and_then(|v| {
            v.as_u64()
                .map(|n| n as u32)
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .ok_or_else(|| ProtoError::new("bad_params", "rule id required"))
}

async fn toggle_rule(ctx: &PluginContext, params: Value) -> Result<Value, ProtoError> {
    let id = id_of(&params)?;
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    let Some(rule) = book.rules.iter_mut().find(|r| r.id == id) else {
        return Err(ProtoError::new("not_found", format!("rule {id} not found")));
    };
    rule.enabled = !rule.enabled;
    rule.updated_at = model::now_secs();
    let enabled = rule.enabled;
    model::save_book(ctx, &book).map_err(|e| ProtoError::new("io", e))?;
    Ok(json!({"ok": true, "id": id, "enabled": enabled}))
}

async fn delete_rule(ctx: &PluginContext, params: Value) -> Result<Value, ProtoError> {
    let id = id_of(&params)?;
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    let Some(pos) = book.rules.iter().position(|r| r.id == id) else {
        return Err(ProtoError::new("not_found", format!("rule {id} not found")));
    };
    let rule = book.rules.remove(pos);
    let group = params
        .get("group")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    book.trash.push(model::Trashed {
        rule,
        at: model::now_secs(),
        group,
    });
    let overflow = book.trash.len().saturating_sub(model::TRASH_KEEP);
    book.trash.drain(..overflow);
    model::save_book(ctx, &book).map_err(|e| ProtoError::new("io", e))?;
    Ok(json!({"ok": true, "id": id, "trash": book.trash.len()}))
}

async fn restore_rule(ctx: &PluginContext, params: Value) -> Result<Value, ProtoError> {
    let wanted = params.get("id").and_then(|v| {
        v.as_u64()
            .map(|n| n as u32)
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    });
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    let pos = match wanted {
        Some(id) => book.trash.iter().rposition(|t| t.rule.id == id),
        None => book.trash.len().checked_sub(1),
    };
    let Some(pos) = pos else {
        return Err(ProtoError::new("not_found", "trash is empty"));
    };
    let mut trashed = book.trash.remove(pos);
    if trashed.rule.id == 0 || book.rules.iter().any(|r| r.id == trashed.rule.id) {
        let next = book
            .rules
            .iter()
            .map(|r| r.id)
            .max()
            .unwrap_or(0)
            .max(book.next_id)
            + 1;
        trashed.rule.id = next;
        book.next_id = next;
    }
    trashed.rule.updated_at = model::now_secs();
    let id = trashed.rule.id;
    book.rules.push(trashed.rule);
    model::save_book(ctx, &book).map_err(|e| ProtoError::new("io", e))?;
    Ok(json!({"ok": true, "id": id}))
}
