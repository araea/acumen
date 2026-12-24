use crate::cmd;
use crate::core::{self, Config, Plan, Target};
use acumen_proto::ProtoError;
use acumen_sdk::PluginContext;
use serde_json::{json, Value};

async fn group_of(ctx: &PluginContext, params: &Value) -> String {
    if let Some(g) = params.get("group").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return g.to_string();
    }
    if let Ok(Some(Value::String(g))) = ctx.kv_get("last_group").await {
        if !g.is_empty() { return g; }
    }
    String::new()
}

async fn scan_targets(ctx: &PluginContext, cfg: &Config, group: &str) -> Result<(Value, Vec<Target>), String> {
    let scan = core::scan_group(ctx, cfg, group).await?;
    let targets: Vec<Target> = scan.entries.iter().map(|e| Target { no: e.no, id: e.id.clone(), name: e.name.clone() }).collect();
    let value = serde_json::to_value(&scan).unwrap_or(Value::Null);
    let _ = ctx.kv_set("last_group", json!(group)).await;
    Ok((value, targets))
}

pub async fn view(ctx: &PluginContext, panel: &str, params: Value) -> Result<Value, ProtoError> {
    let cfg = core::effective_config(ctx).await;
    let group = group_of(ctx, &params).await;
    let scan = if group.is_empty() { None } else { core::load_scan(ctx, &group).await };
    let plan = if group.is_empty() { None } else { core::load_plan(ctx, &group, "console").await };
    let history = if group.is_empty() { Vec::new() } else { core::load_history(ctx, &group).await };
    let rule = if group.is_empty() { None } else {
        let r = core::rule_for(ctx, &cfg, &group).await;
        Some(json!({"days": r.days, "min_messages": r.min_messages, "newcomer_days": r.newcomer_days, "exempt": r.exempt}))
    };
    let scan_json = scan.as_ref().and_then(|s| serde_json::to_value(s).ok());
    let summary = match &scan {
        Some(s) => format!("群 {}：{} 人潜水 / 共 {} 人，{} 天口径；待确认计划 {} 个", s.group, s.entries.len(), s.total, s.days, plan.is_some() as u8),
        None => "还没有扫描记录；先填群号并扫描。".to_string(),
    };
    let _ = Config::default();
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
        "warn": cfg.warn,
        "auto": cfg.auto,
        "summary": summary
    }))
}

pub async fn action(ctx: &PluginContext, _panel: &str, action: &str, params: Value) -> Result<Value, ProtoError> {
    let cfg = core::effective_config(ctx).await;
    let group = group_of(ctx, &params).await;
    if group.is_empty() { return Err(ProtoError::new("bad_params", "group required")); }
    match action {
        "scan" => {
            let (scan, _targets) = scan_targets(ctx, &cfg, &group).await.map_err(|e| ProtoError::new("scan_failed", e))?;
            let text = core::load_scan(ctx, &group).await.map(|s| core::format_scan_pages(&s, cfg.list.rows_per_image).join("\n\n")).unwrap_or_default();
            Ok(json!({"ok": true, "scan": scan, "message": text}))
        }
        "plan_kick" => {
            let Some(scan) = core::load_scan(ctx, &group).await else { return Err(ProtoError::new("not_found", "scan first")); };
            let nums = params.get("nums").and_then(Value::as_str).unwrap_or("全部");
            let (targets, count) = cmd::parse_selection(nums, &scan).map_err(|e| ProtoError::new("bad_params", e))?;
            let max = cfg.pace.max_per_run.max(1);
            if count > max { return Err(ProtoError::new("bad_params", format!("最多 {} 人，请分批", max))); }
            let plan = Plan { group: group.clone(), operator: "console".into(), created_at: core::now_secs(), scan_at: scan.at, targets: targets.clone() };
            core::save_plan(ctx, &plan).await;
            let names: Vec<String> = targets.iter().map(|t| format!("{}. {}（{}）", t.no, t.name, t.id)).collect();
            Ok(json!({"ok": true, "plan": plan, "message": format!("计划移出 {} 人：{}；2 分钟内确认", count, names.join("、"))}))
        }
        "confirm_kick" => {
            let msg = cmd::confirm_plan(ctx, &cfg, &group, "console").await.map_err(|e| ProtoError::new("kick_failed", e))?;
            Ok(json!({"ok": true, "message": msg}))
        }
        "warn" => {
            let Some(scan) = core::load_scan(ctx, &group).await else { return Err(ProtoError::new("not_found", "scan first")); };
            let nums = params.get("nums").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let targets: Vec<Target> = if nums.is_empty() || nums == "全部" {
                scan.entries.iter().map(|e| Target { no: e.no, id: e.id.clone(), name: e.name.clone() }).collect()
            } else {
                cmd::parse_selection(&nums, &scan).map_err(|e| ProtoError::new("bad_params", e))?.0
            };
            let private = params.get("private").and_then(Value::as_bool).unwrap_or(false);
            let msg = cmd::warn_targets(ctx, &cfg, &group, &targets, private).await.map_err(|e| ProtoError::new("warn_failed", e))?;
            Ok(json!({"ok": true, "message": msg}))
        }
        "auto_run" => {
            let only = params.get("group").and_then(Value::as_str).filter(|s| !s.is_empty());
            let messages = cmd::auto_run(ctx, &cfg, true, only).await;
            Ok(json!({"ok": true, "messages": messages, "message": if messages.is_empty() { "自动规则未启用或未配置群".to_string() } else { messages.join("；") }}))
        }
        other => Err(ProtoError::new("unsupported", format!("unknown panel action {other}"))),
    }
}
