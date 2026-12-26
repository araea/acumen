use crate::cmd;
use crate::core::{self, Scan, Target};
use acumen_proto::ProtoError;
use acumen_sdk::PluginContext;
use serde_json::{Value, json};

async fn group_of(ctx: &PluginContext, params: &Value) -> String {
    if let Some(g) = params
        .get("group")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return g.to_string();
    }
    if let Ok(Some(Value::String(g))) = ctx.kv_get("last_group").await {
        if !g.is_empty() {
            return g;
        }
    }
    String::new()
}

pub async fn view(ctx: &PluginContext, panel: &str, params: Value) -> Result<Value, ProtoError> {
    let cfg = core::load_config(ctx);
    let group = group_of(ctx, &params).await;
    let scan = if group.is_empty() {
        None
    } else {
        core::load_scan(ctx, &group).await
    };
    let plan = if group.is_empty() {
        None
    } else {
        cmd::load_plan(ctx, &group, "console").await
    };
    let history = if group.is_empty() {
        Vec::new()
    } else {
        cmd::load_history(ctx, &group).await
    };
    let rule = if group.is_empty() {
        None
    } else {
        let r = core::rule_for(ctx, &cfg, &group).await;
        Some(
            json!({"days": r.days, "min_messages": r.min_messages, "newcomer_days": r.newcomer_days, "exempt": r.exempt, "text": r.describe()}),
        )
    };
    let warning_book = ctx
        .kv_get("warnings")
        .await
        .ok()
        .flatten()
        .unwrap_or(json!({}));
    let pending_warn = warning_book
        .pointer(&format!("/pending/{group}"))
        .cloned()
        .unwrap_or(json!({}));
    let auto_results = cmd::auto_results(ctx, &cfg).await;
    let active_run = cmd::load_kick_run(ctx)
        .await
        .filter(|r| group.is_empty() || (r.group == group && !r.finished));
    let mut scan_json = scan.as_ref().and_then(|s| serde_json::to_value(s).ok());
    if let Some(obj) = scan_json.as_mut().and_then(Value::as_object_mut) {
        obj.insert(
            "note".into(),
            core::source_note(scan.as_ref().unwrap()).map_or(Value::Null, Value::from),
        );
    }
    let summary = match &scan {
        Some(s) => format!(
            "群 {}（{}）：{} 人潜水 / 共 {} 人，{}；待冲观察 {} 人",
            s.group_name,
            s.group,
            s.entries.len(),
            s.total,
            s.rule_text,
            s.unsure.len()
        ),
        None => "还没有扫描记录；先填群号并扫描。".to_string(),
    };
    Ok(json!({
        "panel": panel,
        "enabled": cfg.enabled,
        "group": group,
        "scan": scan_json,
        "plan": plan,
        "history": history,
        "rule": rule,
        "list": cfg.list,
        "pace": cfg.pace,
        "warn": { "mode": cfg.warn.mode, "grace_days": cfg.warn.grace_days, "batch": cfg.warn.batch, "pause_seconds": cfg.warn.pause_seconds, "escalate": cfg.warn.escalate, "text": cfg.warn.text, "digest_text": cfg.warn.digest_text, "private_text": cfg.warn.private_text },
        "auto": cfg.auto,
        "auto_results": auto_results,
        "warn_pending": pending_warn,
        "active_run": active_run,
        "summary": summary,
    }))
}

pub async fn action(
    ctx: &PluginContext,
    _panel: &str,
    action: &str,
    params: Value,
) -> Result<Value, ProtoError> {
    let cfg = core::load_config(ctx);
    let group = group_of(ctx, &params).await;
    if group.is_empty() && action != "auto_run" {
        return Err(ProtoError::new("bad_params", "group required"));
    }
    match action {
        "scan" => {
            let days = params.get("days").and_then(Value::as_u64).map(|d| d as u32);
            let login = params.get("login_id").and_then(Value::as_str);
            let platform = params.get("platform").and_then(Value::as_str);
            let scan: Scan = cmd::panel_scan(ctx, &cfg, &group, login, platform, days)
                .await
                .map_err(|e| ProtoError::new("scan_failed", e))?;
            let _ = ctx.kv_set("last_group", json!(group)).await;
            let text = core::format_scan_pages(&scan, cfg.list.rows_per_image).join("\n\n");
            Ok(json!({"ok": true, "scan": scan, "message": text}))
        }
        "plan_kick" => {
            let nums = params.get("nums").and_then(Value::as_str).unwrap_or("全部");
            let plan = cmd::panel_plan(ctx, &group, nums, "console")
                .await
                .map_err(|e| ProtoError::new("bad_params", e))?;
            let names: Vec<String> = plan
                .targets
                .iter()
                .map(|t| format!("{}. {}（{}）", t.no, t.name, t.id))
                .collect();
            let count = plan.targets.len();
            Ok(
                json!({"ok": true, "plan": plan, "message": format!("计划移出 {} 人：{}；2 分钟内确认", count, names.join("、"))}),
            )
        }
        "confirm_kick" => {
            let msg = cmd::confirm_plan(ctx, &cfg, &group, "console", None)
                .await
                .map_err(|e| ProtoError::new("kick_failed", e))?;
            Ok(json!({"ok": true, "message": msg}))
        }
        "warn" => {
            let Some(scan) = core::load_scan(ctx, &group).await else {
                return Err(ProtoError::new("not_found", "scan first"));
            };
            let nums = params
                .get("nums")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let targets: Vec<Target> = if nums.is_empty() || nums == "全部" {
                scan.entries
                    .iter()
                    .map(|e| Target {
                        no: e.no,
                        id: e.id.clone(),
                        name: e.name.clone(),
                        since: e.since,
                        kind: e.kind.clone(),
                    })
                    .collect()
            } else {
                cmd::parse_selection(&nums, &scan)
                    .map_err(|e| ProtoError::new("bad_params", e))?
                    .0
            };
            let private = params
                .get("private")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let login = params.get("login_id").and_then(Value::as_str);
            let platform = params.get("platform").and_then(Value::as_str);
            let msg = cmd::warn_panel(ctx, &cfg, &group, &targets, private, login, platform)
                .await
                .map_err(|e| ProtoError::new("warn_failed", e))?;
            Ok(json!({"ok": true, "message": msg}))
        }
        "auto_run" => {
            let only = params
                .get("group")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let login = params.get("login_id").and_then(Value::as_str);
            let platform = params.get("platform").and_then(Value::as_str);
            let messages = cmd::auto_run(ctx, &cfg, true, only, login, platform).await;
            Ok(
                json!({"ok": true, "messages": messages, "message": if messages.is_empty() { "自动规则未启用或未配置群".to_string() } else { messages.join("；") }}),
            )
        }
        "stop" => {
            if let Some(mut run) = cmd::load_kick_run(ctx)
                .await
                .filter(|r| r.group == group && !r.finished)
            {
                run.cancelled = true;
                let _ = ctx.kv_set("kick_run", json!(run)).await;
                Ok(json!({"ok": true, "message": "已请求停止后台移出"}))
            } else {
                Ok(json!({"ok": true, "message": "本群没有正在进行的移出"}))
            }
        }
        "exempt" => {
            let id = params
                .get("user_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let on = params.get("on").and_then(Value::as_bool).unwrap_or(true);
            if id.is_empty() {
                return Err(ProtoError::new("bad_params", "user_id required"));
            }
            let mut over = core::load_override(ctx, &group).await;
            let mut list = over.exempt.clone().unwrap_or_default();
            if on {
                if !list.contains(&id) {
                    list.push(id.clone());
                }
            } else {
                list.retain(|x| x != &id);
            }
            over.exempt = Some(list);
            core::save_override(ctx, &group, &over)
                .await
                .map_err(|e| ProtoError::new("io", e))?;
            Ok(
                json!({"ok": true, "message": if on { format!("{id} 不会再进这个群的名单") } else { format!("{id} 不再豁免") }}),
            )
        }
        other => Err(ProtoError::new(
            "unsupported",
            format!("unknown panel action {other}"),
        )),
    }
}
