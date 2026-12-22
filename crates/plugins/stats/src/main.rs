use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use chrono::{DateTime, FixedOffset, Timelike};
use serde_json::{json, Map, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_DAYS: i64 = 7;
const SEND_TIMEOUT_MS: u64 = 20_000;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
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

fn list_strings(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    if let Some(text) = value.as_str() {
        let text = text.trim();
        return if text.is_empty() {
            Vec::new()
        } else {
            vec![text.to_string()]
        };
    }
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let text = item
            .as_str()
            .or_else(|| item.get("target").and_then(Value::as_str))
            .or_else(|| item.get("id").and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        if !text.is_empty() && !out.iter().any(|seen| seen == text) {
            out.push(text.to_string());
        }
    }
    out
}

fn all_targets(cfg: &Value) -> Vec<String> {
    list_strings(cfg.get("targets"))
}

fn parse_target(raw: &str) -> (String, Option<String>) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("group:") {
        let id = rest.trim().to_string();
        return (id.clone(), Some(id));
    }
    if let Some(rest) = raw.strip_prefix("user:") {
        return (rest.trim().to_string(), None);
    }
    if raw.ends_with("@chatroom") {
        return (raw.to_string(), Some(raw.to_string()));
    }
    (raw.to_string(), None)
}

fn hash_hex(seed: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

fn clip_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

async fn send_to_target(ctx: &PluginContext, raw: &str, text: &str) -> Result<Value, ProtoError> {
    let (channel, group) = parse_target(raw);
    if channel.is_empty() {
        return Err(ProtoError::new("bad_params", "target is empty"));
    }
    let mut params = Map::new();
    params.insert("text".into(), json!(clip_text(text, 19_000)));
    params.insert("channel_id".into(), json!(channel));
    if let Some(group) = group {
        params.insert("group_id".into(), json!(group));
    } else {
        params.insert("user_id".into(), json!(channel));
    }
    ctx.call_timeout("send_message", Value::Object(params), SEND_TIMEOUT_MS)
        .await
}

async fn send_reply(
    ctx: &PluginContext,
    event: &EventEnvelope,
    text: &str,
) -> Result<Value, ProtoError> {
    let channel = if !event.channel_id.is_empty() {
        event.channel_id.clone()
    } else if let Some(group) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        group.to_string()
    } else {
        event.user_id.clone()
    };
    if channel.is_empty() {
        return Err(ProtoError::new("bad_params", "reply channel is empty"));
    }
    let mut params = Map::new();
    params.insert("text".into(), json!(clip_text(text, 19_000)));
    params.insert("channel_id".into(), json!(channel));
    if let Some(group) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        params.insert("group_id".into(), json!(group));
    } else {
        let user = if !event.user_id.is_empty() {
            event.user_id.as_str()
        } else {
            channel.as_str()
        };
        params.insert("user_id".into(), json!(user));
    }
    ctx.call_timeout("send_message", Value::Object(params), SEND_TIMEOUT_MS)
        .await
}

async fn remember_report(ctx: &PluginContext, kind: &str, target: &str, text: &str) {
    let entry = json!({
        "kind": kind,
        "target": target,
        "ts": now_secs(),
        "text": text,
    });
    let _ = ctx.kv_set("last_report", entry.clone()).await;
    let mut list = ctx
        .kv_get("recent_reports")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    list.push(entry);
    if list.len() > 5 {
        let cut = list.len() - 5;
        list.drain(0..cut);
    }
    let _ = ctx.kv_set("recent_reports", Value::Array(list)).await;
}

fn beijing_offset() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}

fn beijing_date(ts: i64) -> DateTime<FixedOffset> {
    DateTime::from_timestamp(ts, 0)
        .unwrap_or_else(|| DateTime::from_timestamp(0, 0).unwrap())
        .with_timezone(&beijing_offset())
}

fn yesterday_window(now: i64) -> (i64, i64, String) {
    let dt = beijing_date(now);
    let today = dt.date_naive();
    let midnight = today.and_hms_opt(0, 0, 0).unwrap();
    let end = midnight
        .and_local_timezone(beijing_offset())
        .single()
        .map(|d| d.timestamp())
        .unwrap_or(now);
    let yesterday = today.pred_opt().unwrap_or(today);
    (end - 86400, end, yesterday.format("%Y-%m-%d").to_string())
}

fn entry_count(item: &Value) -> i64 {
    item.get("count").and_then(Value::as_i64).unwrap_or(0)
}

fn user_lines(stats: &Value, top_n: usize) -> Vec<String> {
    let mut lines = vec!["按用户排行：".to_string()];
    let items = stats.get("by_user").and_then(Value::as_array);
    let mut any = false;
    if let Some(items) = items {
        for (idx, item) in items.iter().take(top_n).enumerate() {
            let user = match item.get("user_id") {
                Some(Value::String(s)) if !s.is_empty() => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => "未知".to_string(),
            };
            lines.push(format!("{}. {}：{}", idx + 1, user, entry_count(item)));
            any = true;
        }
    }
    if !any {
        lines.push("暂无".to_string());
    }
    lines
}

fn day_lines(stats: &Value) -> Vec<String> {
    let mut lines = vec!["按日趋势：".to_string()];
    let items = stats.get("by_day").and_then(Value::as_array);
    let mut any = false;
    if let Some(items) = items {
        for item in items {
            let day = item.get("day").and_then(Value::as_str).unwrap_or("未知");
            lines.push(format!("{}：{}", day, entry_count(item)));
            any = true;
        }
    }
    if !any {
        lines.push("暂无".to_string());
    }
    lines
}

async fn news_lines(ctx: &PluginContext) -> Result<Vec<String>, ()> {
    let value = ctx
        .service_call("news.items", "latest", json!({}))
        .await
        .map_err(|_| ())?;
    let mut headlines = Vec::new();
    if let Some(items) = value.get("items").and_then(Value::as_array) {
        for (idx, item) in items.iter().take(5).enumerate() {
            let title = item.get("title").and_then(Value::as_str).unwrap_or("").trim();
            if title.is_empty() {
                continue;
            }
            let link = item.get("link").and_then(Value::as_str).unwrap_or("").trim();
            let source = item.get("source").and_then(Value::as_str).unwrap_or("").trim();
            let mut line = format!("{}. {}", idx + 1, title);
            if !source.is_empty() {
                line.push_str(&format!("（{}）", source));
            }
            if !link.is_empty() {
                line.push(' ');
                line.push_str(link);
            }
            headlines.push(line);
        }
    }
    Ok(headlines)
}

async fn build_report(
    ctx: &PluginContext,
    title: &str,
    stats: &Value,
    top_n: usize,
    include_days: bool,
    include_news: bool,
) -> String {
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let mut lines = vec![title.to_string(), format!("总计：{} 条", total)];
    lines.extend(user_lines(stats, top_n));
    if include_days {
        lines.extend(day_lines(stats));
    }
    if include_news {
        match news_lines(ctx).await {
            Ok(headlines) if !headlines.is_empty() => {
                lines.push("要闻：".to_string());
                lines.extend(headlines);
            }
            Ok(_) => {}
            Err(()) => lines.push("要闻暂不可用".to_string()),
        }
    }
    clip_text(&lines.join("\n"), 19_000)
}

async fn query_stats(
    ctx: &PluginContext,
    since: i64,
    before: i64,
    top_n: usize,
    channel_override: Option<&str>,
) -> Result<Value, ProtoError> {
    let mut params = Map::new();
    params.insert("since".into(), json!(since));
    params.insert("before".into(), json!(before));
    params.insert("limit".into(), json!(top_n));
    if let Some(channel) = channel_override {
        params.insert("channel_id".into(), json!(channel));
    }
    ctx.stats_query(Value::Object(params)).await
}

fn parse_days(args: &str) -> i64 {
    args.split_whitespace()
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|d| *d > 0)
        .unwrap_or(DEFAULT_DAYS)
        .clamp(1, 3650)
}

fn top_n(cfg: &Value) -> usize {
    cfg_u64(cfg, "top_n", 10).clamp(1, 100) as usize
}

async fn build_command_report(
    ctx: &PluginContext,
    cfg: &Value,
    days: i64,
    ranking_only: bool,
) -> String {
    let now = now_secs();
    let since = now - days * 86400;
    let limit = top_n(cfg);
    let stats = match query_stats(ctx, since, now, limit, None).await {
        Ok(stats) => stats,
        Err(error) => return format!("统计读取失败：{error}"),
    };
    if ranking_only {
        let mut lines = vec![format!("近{}天排行", days)];
        lines.extend(user_lines(&stats, limit));
        clip_text(&lines.join("\n"), 19_000)
    } else {
        let title = format!("近{}天统计", days);
        build_report(ctx, &title, &stats, limit, true, true).await
    }
}

async fn build_daily_report(
    ctx: &PluginContext,
    cfg: &Value,
    now: i64,
) -> Result<String, ProtoError> {
    let (since, before, date) = yesterday_window(now);
    let limit = top_n(cfg);
    let stats = query_stats(ctx, since, before, limit, None).await?;
    let title = format!("统计日报（{}）", date);
    Ok(build_report(ctx, &title, &stats, limit, true, true).await)
}

async fn handle_schedule_tick(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope) {
    if !cfg_bool(cfg, "enabled", true) || !cfg_bool(cfg, "daily_report", true) {
        return;
    }
    let phase = event.payload.get("phase").and_then(Value::as_str).unwrap_or("");
    if phase != "report" {
        return;
    }
    let target = event
        .payload
        .get("target")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if target.is_empty() {
        return;
    }
    let now = now_secs();
    let dt = beijing_date(now);
    let report_hour = cfg_u64(cfg, "report_hour", 9).min(23) as u32;
    if dt.hour() != report_hour || dt.minute() >= 30 {
        return;
    }
    let date = dt.format("%Y-%m-%d").to_string();
    let slot_key = format!("slot:stats:{}:{}", target, date);
    if ctx
        .kv_get(&slot_key)
        .await
        .ok()
        .flatten()
        .filter(|v| !v.is_null())
        .is_some()
    {
        return;
    }
    let text = match build_daily_report(ctx, cfg, now).await {
        Ok(text) => text,
        Err(error) => {
            ctx.log("warn", &format!("stats daily query for {target}: {error}"));
            return;
        }
    };
    match send_to_target(ctx, &target, &text).await {
        Ok(_) => {
            let _ = ctx.kv_set(&slot_key, json!(now)).await;
            remember_report(ctx, "daily", &target, &text).await;
        }
        Err(error) => {
            ctx.log("error", &format!("stats daily send to {target}: {error}"));
        }
    }
}

async fn build_current_report(
    ctx: &PluginContext,
    cfg: &Value,
    target: &str,
) -> Result<String, ProtoError> {
    let (channel, _) = parse_target(target);
    let now = now_secs();
    let since = now - DEFAULT_DAYS * 86400;
    let limit = top_n(cfg);
    let stats = query_stats(ctx, since, now, limit, Some(&channel)).await?;
    let title = format!("统计报告（近{}天）", DEFAULT_DAYS);
    Ok(build_report(ctx, &title, &stats, limit, true, true).await)
}

struct Stats;

#[async_trait::async_trait]
impl Plugin for Stats {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("stats manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return Ok(());
        }
        for raw in all_targets(&cfg) {
            let (channel, group) = parse_target(&raw);
            if channel.is_empty() {
                continue;
            }
            let slot = hash_hex(&raw);
            let payload = json!({"phase": "report", "target": raw});
            if let Err(error) = ctx
                .schedule_set_for(
                    &format!("hourly-{}", slot),
                    900,
                    &channel,
                    group.as_deref(),
                    payload,
                )
                .await
            {
                ctx.log("error", &format!("stats schedule for {raw}: {error}"));
            }
        }
        ctx.log("info", "stats ready");
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        if event.topic == "schedule.tick" {
            handle_schedule_tick(ctx, &cfg, &event).await;
            return EventResult::default();
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        let name = cmd.name.as_str();
        if name != "统计" && name != "排行" {
            return EventResult::default();
        }
        let days = parse_days(cmd.args.trim());
        let ranking_only = name == "排行";
        let text = build_command_report(ctx, &cfg, days, ranking_only).await;
        if let Err(error) = send_reply(ctx, &event, &text).await {
            ctx.log("error", &format!("stats reply failed: {error}"));
        }
        EventResult { action: EventAction::Consume, rewrite_text: None }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "stats_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let targets = all_targets(&cfg);
        let enabled = cfg_bool(&cfg, "enabled", true);
        let daily_report = cfg_bool(&cfg, "daily_report", true);
        let report_hour = cfg_u64(&cfg, "report_hour", 9);
        let limit = top_n(&cfg) as u64;
        let last = ctx
            .kv_get("last_report")
            .await
            .ok()
            .flatten()
            .unwrap_or(Value::Null);
        let recent_list = ctx
            .kv_get("recent_reports")
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| json!([]));
        let recent_text = last
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let summary = format!(
            "{} 个目标 · 日报 {} · 报告小时 {} 点 · 排行前 {}",
            targets.len(),
            if daily_report { "开启" } else { "关闭" },
            report_hour,
            limit
        );
        Ok(json!({
            "panel": "stats_console",
            "enabled": enabled,
            "targets": targets,
            "daily_report": daily_report,
            "report_hour": report_hour,
            "top_n": limit,
            "config": cfg,
            "recent_report": recent_text,
            "recent_report_text": recent_text,
            "last_report": last,
            "recent_reports": recent_list,
            "summary": summary,
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "stats_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        match action {
            "report_now" => {
                let cfg = ctx.config();
                let targets = all_targets(&cfg);
                let mut sent = 0usize;
                let mut errors: Vec<String> = Vec::new();
                for target in &targets {
                    match build_current_report(ctx, &cfg, target).await {
                        Ok(text) => match send_to_target(ctx, target, &text).await {
                            Ok(_) => {
                                sent += 1;
                                remember_report(ctx, "manual", target, &text).await;
                            }
                            Err(error) => {
                                errors.push(format!("{target}: {error}"));
                            }
                        },
                        Err(error) => {
                            errors.push(format!("{target}: {error}"));
                        }
                    }
                }
                Ok(json!({
                    "ok": errors.is_empty(),
                    "sent": sent,
                    "total": targets.len(),
                    "targets": targets,
                    "errors": errors,
                }))
            }
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }
}

fn main() {
    acumen_sdk::run(Stats);
}
