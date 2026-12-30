//! 知微统计插件：V1 全功能恢复 + 物化增量加速 + 头像/昵称与当代数据卡片。

mod avatar;
mod chart;
mod parse;
mod push;
mod report;
mod v167_bar;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{
    EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext, Target,
    configured_prefixes, strip_command_prefix,
};
use chart::CardArtifact;
use chrono::{Datelike, Duration, NaiveDate, Timelike};
use parse::{
    DEFAULT_DAYS, beijing_date, bj_midnight_ts, parse_command_args, parse_hhmm,
    parse_natural_request, today_start_ts, yesterday_window,
};
use push::{
    BoardView, MineViewCtx, PushInput, bans_board_view, deliver_push, guilds_board_view,
    mine_guilds_board_view, prepare_board_view, render_board_view, render_trend_view,
    render_types_card, send_card_artifact, trend_view, users_board_view,
};
use report::{ReportCtx, build_text_report, clip_text, mine_rank_line};
use serde_json::{Map, Value, json};
use std::time::{Duration as StdDuration, SystemTime, UNIX_EPOCH};

const SEND_TIMEOUT_MS: u64 = 20_000;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn now_ms_u64() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}

fn hash_hex(seed: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

fn list_strings(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    if let Some(text) = value.as_str() {
        return text
            .split([',', '，', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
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

fn is_kind(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "group" | "user" | "private"
    )
}

fn target_of(cfg: &Value, raw: &str) -> Result<Target, String> {
    let default_platform = cfg
        .get("platform")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("目标为空".into());
    }
    let (body, login_id) = match raw.rsplit_once('|') {
        Some((h, t)) if !h.trim().is_empty() && !t.trim().is_empty() => (h.trim(), Some(t.trim())),
        _ => (raw, None),
    };
    let parts: Vec<&str> = body.splitn(3, ':').collect();
    let mut target = if parts.len() == 2 && is_kind(parts[0]) {
        Target::parse(body, default_platform, "group")?
    } else if parts.len() == 2
        && parts[1]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '_' | '-' | '.'))
        && !body.contains("://")
    {
        Target::group(parts[0], parts[1])?
    } else {
        Target::parse(body, default_platform, "group")?
    };
    if let Some(login) = login_id {
        target = target.with_login(login);
    }
    Ok(target)
}

fn all_targets(cfg: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for raw in list_strings(cfg.get("targets")) {
        if let Ok(target) = target_of(cfg, &raw) {
            let key = target.key();
            if !out.contains(&key) {
                out.push(key);
            }
        }
    }
    out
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
    let entry = json!({"kind": kind, "target": target, "ts": now_secs(), "text": text});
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

async fn news_lines(ctx: &PluginContext) -> Vec<String> {
    match ctx.service_call("news.items", "latest", json!({})).await {
        Ok(value) => headlines_of(&value),
        Err(_) => vec!["要闻暂不可用".into()],
    }
}

fn headlines_of(value: &Value) -> Vec<String> {
    value
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .map(|items| {
            items
                .iter()
                .take(5)
                .enumerate()
                .filter_map(|(idx, it)| {
                    let title = it.get("title").and_then(Value::as_str)?.trim();
                    if title.is_empty() {
                        return None;
                    }
                    let source = it
                        .get("source")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    let link = it.get("link").and_then(Value::as_str).unwrap_or("").trim();
                    Some(format!(
                        "{}. {}{}{}",
                        idx + 1,
                        title,
                        if source.is_empty() {
                            String::new()
                        } else {
                            format!("（{source}）")
                        },
                        if link.is_empty() {
                            String::new()
                        } else {
                            format!(" {link}")
                        }
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn top_n(cfg: &Value) -> usize {
    cfg_u64(cfg, "top_n", 10).clamp(1, 100) as usize
}
fn ranking_limit(cfg: &Value) -> usize {
    cfg_u64(cfg, "ranking_limit", 20).clamp(1, 100) as usize
}
fn ranking_max_limit(cfg: &Value) -> usize {
    cfg_u64(cfg, "ranking_max_limit", 100).clamp(1, 100) as usize
}

async fn query_stats(
    ctx: &PluginContext,
    since: i64,
    before: i64,
    limit: usize,
    target: Option<&Target>,
    extra: Value,
) -> Result<Value, ProtoError> {
    let mut params = Map::new();
    params.insert("since".into(), json!(since));
    params.insert("before".into(), json!(before));
    params.insert("limit".into(), json!(limit.min(100)));
    if let Some(t) = target {
        params.insert("peer_id".into(), json!(t.channel_id));
        params.insert("target_kind".into(), json!(t.kind));
        params.insert("platform".into(), json!(t.platform));
        if !t.login_id.is_empty() {
            params.insert("login_id".into(), json!(t.login_id));
        }
    }
    if let Some(obj) = extra.as_object() {
        for (k, v) in obj {
            params.insert(k.clone(), v.clone());
        }
    }
    ctx.stats_query(Value::Object(params)).await
}

fn chat_target(event: &EventEnvelope) -> Option<Target> {
    let platform = event.platform.trim();
    if platform.is_empty() {
        return None;
    }
    let channel = event.channel_id.trim();
    let group = event
        .group_id
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty());
    if !channel.is_empty() {
        let default_kind = if group.is_some() { "group" } else { "private" };
        if let Ok(t) = Target::parse(channel, platform, default_kind) {
            return Some(t);
        }
    }
    if let Some(group) = group
        && let Ok(t) = Target::group(platform, group)
    {
        return Some(t);
    }
    if group.is_none() {
        let uid = if !event.user_id.trim().is_empty() {
            event.user_id.trim()
        } else {
            channel
        };
        if let Ok(t) = Target::private(platform, uid) {
            return Some(t);
        }
    }
    None
}

fn actor_uid(event: &EventEnvelope) -> String {
    if !event.user_id.is_empty() {
        event.user_id.clone()
    } else {
        event
            .actor
            .as_ref()
            .map(|a| a.user_id.clone())
            .unwrap_or_default()
    }
}

fn board_card(ctx: &PluginContext, cfg: &Value, view: &BoardView) -> Option<CardArtifact> {
    match render_board_view(cfg, view) {
        Ok(card) => Some(card),
        Err(error) => {
            ctx.log("warn", &format!("stats board render failed: {error}"));
            None
        }
    }
}

/// 聊天内出图（可选）或纯文本；出图成功不再补等价文本。
async fn reply_with_card_or_text(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    _title: &str,
    text: &str,
    card: Option<CardArtifact>,
) -> Result<(), ProtoError> {
    // 图像是排行榜交互的默认输出。manifest 负责给新安装配置写入 true，
    // 这里也使用同样的默认值，避免旧配置没有该字段时悄悄降级成纯文本。
    if let Some(card) = card
        && cfg_bool(cfg, "chat_charts", true)
        && cfg_bool(cfg, "chart_enabled", true)
    {
        match chat_target(event) {
            Some(t) => {
                let slot = format!(
                    "chat-{}",
                    hash_hex(&format!("{}:{}", event.message_id, now_ms_u64()))
                );
                let rel = format!("cache/{slot}.png");
                let op = format!("stats-{slot}");
                if send_card_artifact(ctx, &t, cfg, &card, &rel, &op).await {
                    return Ok(());
                }
                ctx.log(
                    "warn",
                    &format!("{op}: 出图或发送失败，回退文本回复（target {}）", t.key()),
                );
            }
            None => {
                ctx.log(
                    "warn",
                    &format!(
                        "stats card target unavailable (platform={:?} channel={:?} group={:?})，回退文本",
                        event.platform, event.channel_id, event.group_id
                    ),
                );
            }
        }
    }
    send_reply(ctx, event, text).await?;
    Ok(())
}

async fn build_command_reply(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    name: &str,
    args: &str,
) -> Result<(), ProtoError> {
    let (days, count) = parse_command_args(args, cfg, ranking_max_limit(cfg), top_n(cfg));
    let ranking_only = name == "排行";
    let now = now_secs();
    let since = today_start_ts(now) - (days - 1).max(0) * 86400;
    let uid = actor_uid(event);
    let mut extra = json!({"detail": true, "bucket": "day"});
    if !uid.is_empty() {
        extra["include_mine"] = json!(true);
        extra["user_id"] = json!(uid);
        extra["mine_metric"] = json!("count");
    }
    let t0 = now_ms_u64();
    let stats = query_stats(ctx, since, now + 1, count, None, extra).await?;
    let t1 = now_ms_u64();
    let title = if ranking_only {
        format!("近{days}天排行")
    } else {
        format!("近{days}天统计")
    };
    let news = if ranking_only {
        Vec::new()
    } else {
        news_lines(ctx).await
    };
    let t2 = now_ms_u64();
    ctx.log(
        "info",
        &format!(
            "stats command: query {}ms, news {}ms, engine {}",
            t1 - t0,
            t2 - t1,
            stats
                .get("meta")
                .and_then(|m| m.get("engine"))
                .and_then(Value::as_str)
                .unwrap_or("?")
        ),
    );
    let time_label = format!("近{days}天");
    let rctx = ReportCtx {
        title: &title,
        metric: "count",
        metric_label: "发言",
        chart: "report",
        scope_label: "本群",
        all_groups: false,
        mine: false,
        time_label: &time_label,
        prev_label: "",
        top_n: count,
        include_days: !ranking_only,
    };
    let text = build_text_report(&rctx, &stats, &news);
    let card = {
        let mut view = users_board_view(&title, &stats, "count", "发言", count, &actor_uid(event));
        prepare_board_view(ctx, cfg, &mut view).await;
        board_card(ctx, cfg, &view)
    };
    reply_with_card_or_text(ctx, cfg, event, &title, &text, card).await
}

fn trend_bucket_for(label: &str, since: i64, before: i64) -> &'static str {
    match label {
        "总" => "auto",
        "今年" | "去年" => "month",
        "今日" | "昨日" => "hour",
        _ => {
            if since > 0 && before - since <= 86400 {
                "hour"
            } else {
                "day"
            }
        }
    }
}

async fn build_natural_reply(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    req: &parse::NaturalReq,
) -> Result<(), ProtoError> {
    if let Some(refusal) = &req.refusal {
        send_reply(ctx, event, refusal).await?;
        return Ok(());
    }
    let needs_group = req.scope_label == "本群" || req.scope_label == "本群我的";
    if needs_group && event.group_id.as_deref().is_none_or(str::is_empty) {
        send_reply(
            ctx,
            event,
            "❌ 这个范围只在群里有效\n用「本群」查群里的统计，或用「我的」查个人的",
        )
        .await?;
        return Ok(());
    }
    let limit = req
        .count
        .unwrap_or_else(|| ranking_limit(cfg))
        .clamp(1, ranking_max_limit(cfg))
        .min(100);
    let uid = actor_uid(event);
    let mut extra = json!({
        "detail": true,
        "include_guilds": req.all_groups || req.mine,
    });
    if req.scope == "all" {
        extra["scope"] = json!("all");
    } else if req.scope == "user" {
        extra["scope"] = json!("user");
    }
    if req.mine {
        if !uid.is_empty() {
            extra["user_id"] = json!(uid);
        }
        extra["include_mine"] = json!(true);
        extra["mine_metric"] = json!(req.metric);
        extra["bucket"] = json!(req.bucket);
        if let Some(ps) = req.prev_since {
            extra["prev_since"] = json!(ps);
        }
        if let Some(pb) = req.prev_before {
            extra["prev_before"] = json!(pb);
        }
    } else if req.chart == "rank" {
        if !req.is_ban && req.metric != "types" {
            if !uid.is_empty() {
                extra["user_id"] = json!(uid);
            }
            extra["include_mine"] = json!(true);
            extra["mine_metric"] = json!(req.metric);
            extra["bucket"] = json!("day");
        }
        if !req.is_interaction && req.metric != "types" {
            extra["rank_by"] = json!(req.metric);
        }
    } else {
        // 走势：按时间词选择分桶
        extra["bucket"] = json!(trend_bucket_for(&req.time_label, req.since, req.before));
    }
    if req.metric == "types" {
        extra["mine_metric"] = json!("count");
    }
    let stats = query_stats(ctx, req.since, req.before, limit, None, extra).await?;
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let ban_rows = stats
        .pointer("/detail/bans")
        .and_then(|b| {
            let key = if req.metric.contains("operator") {
                "by_operator"
            } else {
                "by_member"
            };
            b.get(key).and_then(Value::as_array).map(|a| a.len())
        })
        .unwrap_or(0);
    if (total <= 0 && !req.is_ban) || (req.is_ban && ban_rows == 0) {
        send_reply(ctx, event, &report::no_data_hint(req.metric)).await?;
        return Ok(());
    }
    if req.mine_rank_card {
        send_reply(
            ctx,
            event,
            &mine_rank_line(&stats, req.metric, req.metric_label, &req.time_label),
        )
        .await?;
        return Ok(());
    }
    let title = format!(
        "{} {} {} {}",
        req.scope_label,
        req.time_label,
        req.metric_label,
        if req.chart == "trend" {
            "走势"
        } else {
            "排行榜"
        }
    );
    let rctx = ReportCtx {
        title: &title,
        metric: req.metric,
        metric_label: req.metric_label,
        chart: req.chart,
        scope_label: &req.scope_label,
        all_groups: req.all_groups,
        mine: req.mine,
        time_label: &req.time_label,
        prev_label: &req.prev_label,
        top_n: limit,
        include_days: false,
    };
    let text = build_text_report(&rctx, &stats, &[]);
    let card: Option<CardArtifact> = if cfg_bool(cfg, "chat_charts", true)
        && cfg_bool(cfg, "chart_enabled", true)
    {
        if req.chart == "trend" {
            let tv = if req.mine {
                trend_view(
                    &title,
                    &stats,
                    req.metric,
                    req.metric_label,
                    false,
                    Some(MineViewCtx {
                        scope_label: &req.scope_label,
                        prev_label: &req.prev_label,
                    }),
                )
            } else {
                trend_view(
                    &title,
                    &stats,
                    req.metric,
                    req.metric_label,
                    req.all_groups,
                    None,
                )
            };
            Some(render_trend_view(cfg, &tv))
        } else if req.metric == "types" {
            Some(render_types_card(cfg, &title, &stats))
        } else if req.is_ban {
            let mut view =
                bans_board_view(&title, &stats, req.metric, req.metric_label, limit, &uid);
            prepare_board_view(ctx, cfg, &mut view).await;
            board_card(ctx, cfg, &view)
        } else if req.all_groups {
            let mut view = guilds_board_view(&title, &stats, req.metric, req.metric_label, limit);
            prepare_board_view(ctx, cfg, &mut view).await;
            board_card(ctx, cfg, &view)
        } else if req.mine && req.scope == "user" {
            let mut view =
                mine_guilds_board_view(&title, &stats, req.metric, req.metric_label, limit);
            prepare_board_view(ctx, cfg, &mut view).await;
            board_card(ctx, cfg, &view)
        } else {
            let mut view =
                users_board_view(&title, &stats, req.metric, req.metric_label, limit, &uid);
            prepare_board_view(ctx, cfg, &mut view).await;
            board_card(ctx, cfg, &view)
        }
    } else {
        None
    };
    reply_with_card_or_text(ctx, cfg, event, &title, &text, card).await
}

#[derive(Debug, Clone)]
struct PushSpec {
    slot_key: String,
    kind: String,
    title: String,
    since: i64,
    before: i64,
    bucket: &'static str,
    include_days: bool,
    include_news: bool,
}

fn due_pushes(cfg: &Value, now: i64) -> Vec<PushSpec> {
    let mut out = Vec::new();
    let dt = beijing_date(now);
    let date_today = dt.format("%Y-%m-%d").to_string();
    if cfg_bool(cfg, "daily_report", true) {
        let report_hour = cfg_u64(cfg, "report_hour", 9).min(23) as u32;
        if dt.hour() == report_hour && dt.minute() < 30 {
            let (since, before, ydate) = yesterday_window(now);
            out.push(PushSpec {
                slot_key: format!("slot:stats:{date_today}"),
                kind: "daily".into(),
                title: format!("统计日报（{ydate}）"),
                since,
                before,
                bucket: "hour",
                include_days: true,
                include_news: true,
            });
        }
    }
    let now_min = dt.hour() * 60 + dt.minute();
    let today = dt.date_naive();
    let today_start = bj_midnight_ts(today);
    let recaps: [(&str, &str, &str, &str); 5] = [
        (
            "morning_recap",
            "morning_recap_enabled",
            "morning_recap_time",
            "09:00",
        ),
        (
            "noon_brief",
            "noon_brief_enabled",
            "noon_brief_time",
            "12:30",
        ),
        (
            "daily_push",
            "daily_push_enabled",
            "daily_push_time",
            "23:30",
        ),
        (
            "weekly_recap",
            "weekly_recap_enabled",
            "weekly_recap_time",
            "10:00",
        ),
        (
            "monthly_recap",
            "monthly_recap_enabled",
            "monthly_recap_time",
            "10:20",
        ),
    ];
    for (key, enabled_key, time_key, default_time) in recaps {
        if !cfg_bool(cfg, enabled_key, false) {
            continue;
        }
        let tstr = cfg
            .get(time_key)
            .and_then(Value::as_str)
            .unwrap_or(default_time);
        let Some((h, m)) = parse_hhmm(tstr) else {
            continue;
        };
        let target_min = h * 60 + m;
        if now_min < target_min || now_min >= target_min + 5 {
            continue;
        }
        match key {
            "morning_recap" => {
                let (since, before, ydate) = yesterday_window(now);
                out.push(PushSpec {
                    slot_key: format!("push:morning_recap:{ydate}"),
                    kind: key.into(),
                    title: format!("早安回顾（{ydate}）"),
                    since,
                    before,
                    bucket: "hour",
                    include_days: true,
                    include_news: false,
                });
            }
            "noon_brief" => {
                let end = today_start + (target_min as i64) * 60;
                out.push(PushSpec {
                    slot_key: format!("push:noon_brief:{date_today}"),
                    kind: key.into(),
                    title: format!("午间速览（{date_today}）"),
                    since: today_start,
                    before: end.max(today_start + 1),
                    bucket: "hour",
                    include_days: false,
                    include_news: false,
                });
            }
            "daily_push" => {
                let end = today_start + (target_min as i64) * 60;
                out.push(PushSpec {
                    slot_key: format!("push:daily_push:{date_today}"),
                    kind: key.into(),
                    title: format!("当日总结（{date_today}）"),
                    since: today_start,
                    before: end.max(today_start + 1),
                    bucket: "hour",
                    include_days: false,
                    include_news: false,
                });
            }
            "weekly_recap" => {
                if dt.weekday() != chrono::Weekday::Mon {
                    continue;
                }
                let offset_days = dt.weekday().num_days_from_monday() as i64;
                let this_monday = today - Duration::days(offset_days);
                let last_monday = this_monday - Duration::days(7);
                let last_sunday = this_monday.pred_opt().unwrap_or(last_monday);
                out.push(PushSpec {
                    slot_key: format!("push:weekly_recap:{}", last_monday.format("%Y-%m-%d")),
                    kind: key.into(),
                    title: format!(
                        "上周回顾（{} 至 {}）",
                        last_monday.format("%Y-%m-%d"),
                        last_sunday.format("%Y-%m-%d")
                    ),
                    since: bj_midnight_ts(last_monday),
                    before: bj_midnight_ts(this_monday),
                    bucket: "day",
                    include_days: true,
                    include_news: false,
                });
            }
            "monthly_recap" => {
                if dt.day() != 1 {
                    continue;
                }
                let this_first = NaiveDate::from_ymd_opt(dt.year(), dt.month(), 1).unwrap_or(today);
                let prev_last = this_first.pred_opt().unwrap_or(this_first);
                let prev_first = NaiveDate::from_ymd_opt(prev_last.year(), prev_last.month(), 1)
                    .unwrap_or(prev_last);
                out.push(PushSpec {
                    slot_key: format!("push:monthly_recap:{}", prev_first.format("%Y-%m")),
                    kind: key.into(),
                    title: format!("上月回顾（{}）", prev_first.format("%Y-%m")),
                    since: bj_midnight_ts(prev_first),
                    before: bj_midnight_ts(this_first),
                    bucket: "day",
                    include_days: true,
                    include_news: false,
                });
            }
            _ => {}
        }
    }
    out
}

fn slot_key_for_target(base: &str, target_key: &str) -> String {
    format!("{}:{}", base, hash_hex(target_key))
}

async fn register_schedules(ctx: &PluginContext, cfg: &Value) {
    let mut wanted_ids = Vec::new();
    if cfg_bool(cfg, "enabled", true) {
        for key in all_targets(cfg) {
            let Ok(target) = target_of(cfg, &key) else {
                continue;
            };
            let id = format!("push-{}", hash_hex(&target.key()));
            wanted_ids.push(id.clone());
            let payload = json!({"phase": "stats_tick", "target": target.key()});
            if let Err(error) = ctx.schedule_set_target(&id, 60, &target, payload).await {
                ctx.log(
                    "warn",
                    &format!(
                        "stats schedule for {} failed: {} ({})",
                        target.masked(),
                        error.code,
                        error.message
                    ),
                );
            }
        }
    }
    let old_ids: Vec<String> = ctx
        .kv_get("registered_task_ids")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    for old in old_ids {
        if !wanted_ids.contains(&old) {
            let _ = ctx.schedule_cancel(&old).await;
        }
    }
    let _ = ctx.kv_set("registered_task_ids", json!(wanted_ids)).await;
}

struct Stats;

#[async_trait::async_trait]
impl Plugin for Stats {
    fn manifest(&self) -> Manifest {
        // 运行时优先读取宿主投放的 manifest.json（改版本/文案/配置 schema 零编译）；
        // 单测与开发态回退到编译期 crate 目录路径。
        if let Ok(dir) = std::env::var("ACUMEN_PACKAGE_DIR")
            && let Ok(text) =
                std::fs::read_to_string(std::path::Path::new(&dir).join("manifest.json"))
            && let Ok(manifest) = serde_json::from_str::<Manifest>(&text)
        {
            return manifest;
        }
        let fallback = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("manifest.json");
        std::fs::read_to_string(fallback)
            .ok()
            .and_then(|text| serde_json::from_str::<Manifest>(&text).ok())
            .expect("stats manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        register_schedules(ctx, &ctx.config()).await;
        ctx.log("info", "stats ready (aggregate v3 engine)");
        Ok(())
    }

    async fn on_config_changed(&self, ctx: &PluginContext, config: Value) {
        register_schedules(ctx, &config).await;
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        if event.topic == "schedule.tick" {
            let target_raw = event
                .payload
                .get("target")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if let Some(g) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
                        format!("{}:group:{}", event.platform, g)
                    } else if event.channel_id.starts_with("private:") {
                        format!(
                            "{}:private:{}",
                            event.platform,
                            event.channel_id.trim_start_matches("private:")
                        )
                    } else {
                        format!("{}:private:{}", event.platform, event.channel_id)
                    }
                });
            let Ok(target) = target_of(&cfg, &target_raw) else {
                return EventResult::default();
            };
            let now = now_secs();
            for spec in due_pushes(&cfg, now) {
                let slot_key = slot_key_for_target(&spec.slot_key, &target.key());
                let already = ctx
                    .kv_get(&slot_key)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|v| !v.is_null());
                if already {
                    continue;
                }
                let gap_max = cfg_u64(&cfg, "push_group_gap_max_seconds", 75).min(900);
                let deadline_ms = (gap_max * 1000 + 180_000).min(1_700_000);
                let payload = json!({
                    "slot_key": slot_key, "target": target.key(), "kind": spec.kind,
                    "title": spec.title, "since": spec.since, "before": spec.before,
                    "bucket": spec.bucket,
                    "include_days": spec.include_days, "include_news": spec.include_news,
                });
                let opts = json!({
                    "max_attempts": 1, "deadline_ms": deadline_ms, "priority": 10,
                    "op_key": format!("stats-push-{}", hash_hex(&format!("{}:{}", slot_key, target.key()))),
                });
                if let Err(error) = ctx.submit_job("push", payload, opts).await {
                    ctx.log(
                        "warn",
                        &format!(
                            "stats submit push job failed: {} ({})",
                            error.code, error.message
                        ),
                    );
                }
            }
            return EventResult::default();
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        if let Some(cmd) = event.command.as_ref() {
            let name = cmd.name.as_str();
            if name == "统计" || name == "排行" {
                if let Err(e) = build_command_reply(ctx, &cfg, &event, name, cmd.args.trim()).await
                {
                    ctx.log("error", &format!("stats reply failed: {e}"));
                }
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            return EventResult::default();
        }
        let prefixes = configured_prefixes(ctx);
        let nl_text = if prefixes.is_empty() {
            Some(event.text.trim_start())
        } else {
            strip_command_prefix(&event.text, &prefixes)
        };
        if let Some(req) = nl_text.and_then(|text| parse_natural_request(text, now_secs())) {
            if let Err(e) = build_natural_reply(ctx, &cfg, &event, &req).await {
                ctx.log("error", &format!("stats natural reply failed: {e}"));
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        EventResult::default()
    }

    async fn on_job(&self, ctx: &PluginContext, job: JobEnvelope) -> Result<Value, ProtoError> {
        if job.kind != "push" {
            return Ok(json!({"skipped": true, "kind": job.kind}));
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return Ok(json!({"skipped": true, "reason": "disabled"}));
        }
        let p = &job.payload;
        let slot_key = p
            .get("slot_key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let target_raw = p
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if slot_key.is_empty() || target_raw.is_empty() {
            return Err(ProtoError::new(
                "bad_params",
                "push job missing slot_key or target",
            ));
        }
        if ctx
            .kv_get(&slot_key)
            .await
            .ok()
            .flatten()
            .is_some_and(|v| !v.is_null())
        {
            return Ok(json!({"sent": false, "duplicate": true}));
        }
        let min_s = cfg_u64(&cfg, "push_group_gap_min_seconds", 20).min(600);
        let max_s = cfg_u64(&cfg, "push_group_gap_max_seconds", 75)
            .min(900)
            .max(min_s);
        if max_s > 0 {
            let span = max_s - min_s + 1;
            let seed =
                now_ms_u64() ^ u64::from_str_radix(&hash_hex(&target_raw)[..12], 16).unwrap_or(0);
            let sleep_s = (min_s + (seed % span)).min(600);
            if sleep_s > 0 {
                tokio::time::sleep(StdDuration::from_secs(sleep_s)).await;
            }
        }
        let target = target_of(&cfg, &target_raw).map_err(|e| ProtoError::new("bad_params", e))?;
        let since = p.get("since").and_then(Value::as_i64).unwrap_or(0);
        let before = p
            .get("before")
            .and_then(Value::as_i64)
            .unwrap_or_else(now_secs);
        let title = p
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("统计报告")
            .to_string();
        let kind = p
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("push")
            .to_string();
        let include_days = p
            .get("include_days")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let include_news = p
            .get("include_news")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let bucket = p.get("bucket").and_then(Value::as_str).unwrap_or("day");
        let limit = ranking_limit(&cfg);

        let extra = json!({"detail": true, "bucket": bucket});
        let stats = if job.group_id.as_deref().is_some_and(|g| !g.is_empty()) {
            query_stats(ctx, since, before, limit, None, extra).await?
        } else {
            query_stats(ctx, since, before, limit, Some(&target), extra).await?
        };
        let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
        let min_messages = cfg_u64(&cfg, "push_min_messages", 0);
        if min_messages > 0 && total < min_messages as i64 {
            return Ok(
                json!({"sent": false, "skipped_min_messages": true, "total": total, "min_messages": min_messages}),
            );
        }
        let news = if include_news {
            news_lines(ctx).await
        } else {
            Vec::new()
        };
        let rctx = ReportCtx {
            title: &title,
            metric: "count",
            metric_label: "发言",
            chart: "rank",
            scope_label: "本群",
            all_groups: false,
            mine: false,
            time_label: "",
            prev_label: "",
            top_n: limit,
            include_days,
        };
        let text = build_text_report(&rctx, &stats, &news);
        let target_group = (target.kind == "group").then_some(target.channel_id.as_str());
        let sent_image = deliver_push(PushInput {
            ctx,
            cfg: &cfg,
            target: &target,
            text: &text,
            title: &title,
            stats: &stats,
            kind: &kind,
            limit,
            include_days,
            slot_key: &slot_key,
            target_group,
        })
        .await?;
        let _ = ctx.kv_set(&slot_key, json!(now_secs())).await;
        remember_report(ctx, &kind, &target.key(), &text).await;
        Ok(
            json!({"sent": true, "mode": if sent_image { "image" } else { "text" },
            "target": target.key(), "kind": kind, "total": total}),
        )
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
        let daily_report = cfg_bool(&cfg, "daily_report", true);
        let report_hour = cfg_u64(&cfg, "report_hour", 9);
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
        let push_limit = ranking_limit(&cfg) as u64;
        let summary = format!(
            "{} 个推送目标 · 每日日报 {} · 日报 {} 点 · 推送榜前 {} · {} 风格",
            targets.len(),
            if daily_report { "开启" } else { "关闭" },
            report_hour,
            push_limit,
            cfg.get("chart_style")
                .and_then(Value::as_str)
                .unwrap_or("v167")
        );
        Ok(json!({
            "panel": "stats_console", "enabled": cfg_bool(&cfg, "enabled", true),
            "targets": targets, "daily_report": daily_report, "report_hour": report_hour,
            "top_n": top_n(&cfg) as u64, "ranking_limit": push_limit,
            "push_text_enabled": cfg_bool(&cfg, "push_text_enabled", false),
            "push_text_only": cfg_bool(&cfg, "push_text_only", false),
            "config": cfg, "recent_report": recent_text, "recent_report_text": recent_text,
            "last_report": last, "recent_reports": recent_list, "summary": summary,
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
                let mut errors = Vec::new();
                for key in &targets {
                    let Ok(target) = target_of(&cfg, key) else {
                        continue;
                    };
                    let now = now_secs();
                    let since = today_start_ts(now) - (DEFAULT_DAYS - 1) * 86400;
                    let title = format!("统计报告（近{DEFAULT_DAYS}天）");
                    match query_stats(
                        ctx,
                        since,
                        now + 1,
                        top_n(&cfg),
                        Some(&target),
                        json!({"detail": true, "bucket": "day"}),
                    )
                    .await
                    {
                        Ok(stats) => {
                            let rctx = ReportCtx {
                                title: &title,
                                metric: "count",
                                metric_label: "发言",
                                chart: "rank",
                                scope_label: "本群",
                                all_groups: false,
                                mine: false,
                                time_label: "近7天",
                                prev_label: "",
                                top_n: top_n(&cfg),
                                include_days: true,
                            };
                            let text = build_text_report(&rctx, &stats, &[]);
                            let slot = hash_hex(&format!("{key}:{}", now_secs()));
                            let target_group =
                                (target.kind == "group").then_some(target.channel_id.as_str());
                            match deliver_push(PushInput {
                                ctx,
                                cfg: &cfg,
                                target: &target,
                                text: &text,
                                title: &title,
                                stats: &stats,
                                kind: "manual",
                                limit: top_n(&cfg),
                                include_days: true,
                                slot_key: &slot,
                                target_group,
                            })
                            .await
                            {
                                Ok(_) => {
                                    sent += 1;
                                    remember_report(ctx, "manual", key, &text).await;
                                }
                                Err(error) => errors.push(format!("{key}: {error}")),
                            }
                        }
                        Err(error) => errors.push(format!("{key}: {error}")),
                    }
                }
                Ok(
                    json!({"ok": errors.is_empty(), "sent": sent, "total": targets.len(), "targets": targets, "errors": errors}),
                )
            }
            other => Err(ProtoError::new(
                "unknown_action",
                format!("unknown action {other}"),
            )),
        }
    }
}

fn main() {
    acumen_sdk::run(Stats);
}
