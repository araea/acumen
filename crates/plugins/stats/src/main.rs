use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{
    EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext, Target,
};
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, Timelike};
use serde_json::{Map, Value, json};
use std::time::{Duration as StdDuration, SystemTime, UNIX_EPOCH};

const DEFAULT_DAYS: i64 = 7;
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
        let mut out = Vec::new();
        for part in text.split([',', '，', '\n']) {
            let t = part.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        return out;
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

fn norm_platform(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "qq" => "red".into(),
        "wx" => "wechat".into(),
        other => other.to_string(),
    }
}

fn is_kind(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "group" | "user" | "private"
    )
}

/// 解析 targets 条目：支持 平台:group:ID / 平台:private:ID / group:ID / user:ID / private:ID，
/// 裸数字默认群，wxid_/gh_ 自动识别为微信私聊，@chatroom 识别为微信群，可带 |login_id 绑定账号。
fn target_of(cfg: &Value, raw: &str) -> Result<Target, String> {
    let default_platform = cfg
        .get("platform")
        .and_then(Value::as_str)
        .map(norm_platform)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "red".into());
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("目标为空".into());
    }
    let (body, login_id) = match raw.rsplit_once('|') {
        Some((h, t)) if !t.trim().is_empty() => (h.trim(), t.trim()),
        _ => (raw, ""),
    };
    let parts: Vec<&str> = body.splitn(3, ':').collect();
    let (mut plat, mut kind, mut ch) = match parts.as_slice() {
        [p, k, id] if is_kind(k) => {
            let k = if k.trim().eq_ignore_ascii_case("group") {
                "group"
            } else {
                "private"
            };
            (norm_platform(p), k.to_string(), id.trim().to_string())
        }
        [k, id] if is_kind(k) => {
            let k = if k.trim().eq_ignore_ascii_case("group") {
                "group"
            } else {
                "private"
            };
            (
                default_platform.clone(),
                k.to_string(),
                id.trim().to_string(),
            )
        }
        [p, id] if matches!(norm_platform(p).as_str(), "red" | "wechat") && !id.contains(':') => {
            (norm_platform(p), "group".to_string(), id.trim().to_string())
        }
        _ => (
            default_platform.clone(),
            "group".to_string(),
            body.trim().to_string(),
        ),
    };
    if kind == "private" {
        for pre in ["private:", "user:"] {
            if let Some(rest) = ch.strip_prefix(pre) {
                ch = rest.trim().to_string();
            }
        }
    } else if let Some(rest) = ch.strip_prefix("group:") {
        ch = rest.trim().to_string();
    }
    if ch.ends_with("@chatroom") {
        kind = "group".into();
        plat = "wechat".into();
    } else if ch.starts_with("wxid_") || ch.starts_with("gh_") {
        kind = "private".into();
        plat = "wechat".into();
    }
    if plat.is_empty() {
        plat = default_platform;
    }
    let mut t = Target::new(&plat, &kind, &ch)?;
    if !login_id.is_empty() {
        t = t.with_login(login_id);
    }
    Ok(t)
}

/// stats_query 的 channel_id 列在 V3 与 messages.channel_id 一致：QQ 私聊为 private:<uin>，微信私聊为裸 talker，群为群号。
fn stats_query_channel(t: &Target) -> String {
    if t.kind == "group" {
        return t.channel_id.clone();
    }
    let bare = t
        .channel_id
        .strip_prefix("private:")
        .unwrap_or(&t.channel_id);
    if t.platform == "wechat" {
        bare.to_string()
    } else {
        format!("private:{bare}")
    }
}

fn all_targets(cfg: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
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

fn esc_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn send_to_target(
    ctx: &PluginContext,
    cfg: &Value,
    raw: &str,
    text: &str,
) -> Result<Value, ProtoError> {
    let target = target_of(cfg, raw).map_err(|e| ProtoError::new("bad_params", e))?;
    ctx.send_to_explicit(&target, &clip_text(text, 19_000), None, "")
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

fn bj_midnight_ts(date: NaiveDate) -> i64 {
    date.and_hms_opt(0, 0, 0)
        .and_then(|dt| dt.and_local_timezone(beijing_offset()).single())
        .map(|d| d.timestamp())
        .unwrap_or(0)
}

fn today_start_ts(now: i64) -> i64 {
    bj_midnight_ts(beijing_date(now).date_naive())
}

fn yesterday_window(now: i64) -> (i64, i64, String) {
    let dt = beijing_date(now);
    let today = dt.date_naive();
    let end = bj_midnight_ts(today);
    let yesterday = today.pred_opt().unwrap_or(today);
    (end - 86400, end, yesterday.format("%Y-%m-%d").to_string())
}

fn parse_hhmm(raw: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let h: u32 = parts[0].trim().parse().ok()?;
    let m: u32 = parts[1].trim().parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some((h, m))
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
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if title.is_empty() {
                continue;
            }
            let link = item
                .get("link")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let source = item
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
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
    params.insert("limit".into(), json!(top_n.min(100)));
    if let Some(channel) = channel_override.filter(|c| !c.is_empty()) {
        params.insert("channel_id".into(), json!(channel));
    }
    ctx.stats_query(Value::Object(params)).await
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

fn parse_command_args(args: &str, cfg: &Value) -> (i64, usize) {
    let mut tokens = args.split_whitespace();
    let days = tokens
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|d| *d > 0)
        .unwrap_or(DEFAULT_DAYS)
        .clamp(1, 3650);
    let count = tokens
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .map(|n| (n as usize).min(ranking_max_limit(cfg)).clamp(1, 100))
        .unwrap_or_else(|| top_n(cfg));
    (days, count)
}

async fn build_command_report(
    ctx: &PluginContext,
    days: i64,
    ranking_only: bool,
    count: usize,
) -> String {
    let now = now_secs();
    let since = today_start_ts(now) - (days - 1).max(0) * 86400;
    let stats = match query_stats(ctx, since, now, count, None).await {
        Ok(stats) => stats,
        Err(error) => return format!("统计读取失败：{error}"),
    };
    if ranking_only {
        let mut lines = vec![format!("近{}天排行", days)];
        lines.extend(user_lines(&stats, count));
        clip_text(&lines.join("\n"), 19_000)
    } else {
        let title = format!("近{}天统计", days);
        build_report(ctx, &title, &stats, count, true, true).await
    }
}

#[derive(Debug, Clone)]
struct PushSpec {
    slot_key: String,
    kind: String,
    title: String,
    since: i64,
    before: i64,
    include_days: bool,
    include_news: bool,
}

fn due_pushes(cfg: &Value, now: i64) -> Vec<PushSpec> {
    let mut out: Vec<PushSpec> = Vec::new();
    let dt = beijing_date(now);
    let date_today = dt.format("%Y-%m-%d").to_string();
    if cfg_bool(cfg, "daily_report", true) {
        let report_hour = cfg_u64(cfg, "report_hour", 9).min(23) as u32;
        if dt.hour() == report_hour && dt.minute() < 30 {
            let (since, before, ydate) = yesterday_window(now);
            out.push(PushSpec {
                slot_key: format!("slot:stats:{date_today}"),
                kind: "daily".into(),
                title: format!("统计日报（{}）", ydate),
                since,
                before,
                include_days: true,
                include_news: true,
            });
        }
    }
    // 5 组周期回顾：时间解析支持 HH:MM 与 HH:MM:SS，到点后 5 分钟内首次 tick 触发，按周期键去重。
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
                    include_days: false,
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
                let since = bj_midnight_ts(last_monday);
                let before = bj_midnight_ts(this_monday);
                out.push(PushSpec {
                    slot_key: format!("push:weekly_recap:{}", last_monday.format("%Y-%m-%d")),
                    kind: key.into(),
                    title: format!(
                        "上周回顾（{} 至 {}）",
                        last_monday.format("%Y-%m-%d"),
                        last_sunday.format("%Y-%m-%d")
                    ),
                    since,
                    before,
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
                let since = bj_midnight_ts(prev_first);
                let before = bj_midnight_ts(this_first);
                out.push(PushSpec {
                    slot_key: format!("push:monthly_recap:{}", prev_first.format("%Y-%m")),
                    kind: key.into(),
                    title: format!("上月回顾（{}）", prev_first.format("%Y-%m")),
                    since,
                    before,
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

fn build_card_html(title: &str, stats: &Value, top_n: usize, include_days: bool) -> (String, u32) {
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let users: Vec<(String, i64)> = stats
        .get("by_user")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(top_n)
        .map(|it| {
            let u = match it.get("user_id") {
                Some(Value::String(s)) if !s.is_empty() => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => "未知".into(),
            };
            (u, entry_count(it))
        })
        .collect();
    let max_c = users.iter().map(|u| u.1).max().unwrap_or(1).max(1);
    let mut rows_html = String::new();
    for (i, (u, c)) in users.iter().enumerate() {
        let pct = ((*c as f64 / max_c as f64) * 100.0).max(2.0);
        rows_html.push_str(&format!(
            "<div class='row'><span class='rank'>{}</span><div class='mid'><div class='uid'>{}</div><div class='track'><div class='bar' style='width:{:.1}%'></div></div></div><div class='cnt'>{}</div></div>",
            i + 1,
            esc_html(u),
            pct,
            c
        ));
    }
    if users.is_empty() {
        rows_html.push_str("<div class='empty'>该时段暂无发言记录</div>");
    }
    let mut days_html = String::new();
    let mut day_count = 0usize;
    if include_days {
        if let Some(arr) = stats.get("by_day").and_then(Value::as_array) {
            for d in arr.iter().take(14) {
                day_count += 1;
                days_html.push_str(&format!(
                    "<div class='chip'>{} · {} 条</div>",
                    esc_html(d.get("day").and_then(Value::as_str).unwrap_or("")),
                    entry_count(d)
                ));
            }
        }
    }
    let height = (240
        + users.len().max(1) as u32 * 58
        + if day_count > 0 {
            90 + (day_count as u32 / 2 + 1) * 44
        } else {
            40
        })
    .clamp(360, 6000);
    let html = format!(
        "<!doctype html><html><head><meta charset='utf-8'><style>\
         body{{margin:0;background:#f4f5f7;color:#1f2328;font-family:'Noto Sans CJK SC','Noto Sans SC',sans-serif;}}\
         .card{{padding:28px 32px 26px;}}\
         .title{{font-size:28px;font-weight:700;color:#1f2328;letter-spacing:.3px;}}\
         .sub{{margin-top:8px;font-size:16px;color:#5f6b76;}}\
         .kpi{{margin-top:20px;background:#ffffff;border:1px solid #e3e7eb;border-radius:18px;padding:18px 22px;}}\
         .kpi-num{{font-size:40px;font-weight:800;color:#2f5d8a;}}\
         .kpi-label{{font-size:15px;color:#5f6b76;margin-top:2px;}}\
         .sec{{margin-top:22px;font-size:19px;font-weight:700;color:#2b323a;margin-bottom:10px;}}\
         .row{{display:flex;align-items:center;background:#ffffff;border:1px solid #e8ecef;border-radius:14px;padding:10px 16px;margin-bottom:8px;}}\
         .rank{{width:36px;font-size:18px;font-weight:700;color:#5f6b76;}}\
         .mid{{flex:1;margin-right:16px;}}\
         .uid{{font-size:16px;font-weight:600;margin-bottom:5px;color:#2b323a;}}\
         .track{{height:10px;background:#edf1f5;border-radius:6px;overflow:hidden;}}\
         .bar{{height:10px;background:#4b78a8;border-radius:6px;}}\
         .cnt{{min-width:64px;text-align:right;font-size:20px;font-weight:700;color:#2f5d8a;}}\
         .chips{{display:flex;flex-wrap:wrap;gap:8px;}}\
         .chip{{background:#ffffff;border:1px solid #e3e7eb;border-radius:10px;padding:7px 12px;font-size:14px;color:#3c4652;}}\
         .empty{{font-size:16px;color:#7a8691;padding:14px 0;}}\
         </style></head><body><div class='card'>\
         <div class='title'>{}</div><div class='sub'>北京时间统计口径 · 排除机器人自身发言</div>\
         <div class='kpi'><div class='kpi-num'>{}</div><div class='kpi-label'>区间消息总量（条）</div></div>\
         <div class='sec'>发言排行</div>{}\
         {}\
         </div></body></html>",
        esc_html(title),
        total,
        rows_html,
        if days_html.is_empty() {
            String::new()
        } else {
            format!(
                "<div class='sec'>按日趋势</div><div class='chips'>{}</div>",
                days_html
            )
        }
    );
    (html, height)
}

async fn deliver_push(
    ctx: &PluginContext,
    cfg: &Value,
    target: &Target,
    text: &str,
    title: &str,
    stats: &Value,
    top_n: usize,
    include_days: bool,
    slot_key: &str,
) -> Result<bool, ProtoError> {
    // 返回 true 表示发了卡片图，false 表示发了纯文本。
    let use_text = cfg_bool(cfg, "push_text_enabled", false);
    if !use_text {
        let (html, height) = build_card_html(title, stats, top_n, include_days);
        let rel = format!(
            "cache/push-{}.png",
            hash_hex(&format!("{}{}", slot_key, now_ms_u64()))
        );
        let shot = ctx
            .screenshot_html(&html, 760, height, 2.0, &rel, 18_000)
            .await;
        if shot
            .as_ref()
            .ok()
            .and_then(|v| v.get("ok"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            let op = format!("stats-img-{}", hash_hex(slot_key));
            let sent = ctx
                .send_file_explicit(target, &rel, "统计报告.png", "image/png", true, None, &op)
                .await;
            if sent.is_ok() {
                let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
                return Ok(true);
            }
        }
        // 出图或发图失败自动回退纯文本，保证报告不丢。
    }
    let op_text = format!("stats-text-{}", hash_hex(slot_key));
    ctx.send_to_explicit(target, text, None, &op_text).await?;
    Ok(false)
}

async fn register_schedules(ctx: &PluginContext, cfg: &Value) {
    let mut wanted_ids: Vec<String> = Vec::new();
    if cfg_bool(cfg, "enabled", true) {
        for key in all_targets(cfg) {
            let Ok(target) = target_of(cfg, &key) else {
                continue;
            };
            let slot = hash_hex(&target.key());
            let id = format!("push-{slot}");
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
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();
    for old in old_ids {
        if !wanted_ids.contains(&old) {
            let _ = ctx.schedule_cancel(&old).await;
        }
    }
    let _ = ctx.kv_set("registered_task_ids", json!(wanted_ids)).await;
}

// ==================== V1 自然语言统计指令 ====================

#[derive(Debug, Clone)]
struct NaturalReq {
    scope: &'static str,
    scope_label: &'static str,
    mine: bool,
    time_label: &'static str,
    since: i64,
    before: i64,
    metric: &'static str,
    metric_label: &'static str,
    chart: &'static str,
    count: Option<usize>,
}

fn fullwidth_digits(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\u{FF10}'..='\u{FF19}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            other => other,
        })
        .collect()
}

fn parse_tail_count(text: &str) -> (&str, Option<usize>) {
    let trimmed = text.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(char::is_whitespace) {
        let digits = fullwidth_digits(tail.trim());
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(n) = digits.parse::<usize>() {
                return (head.trim(), Some(n));
            }
        }
    }
    (trimmed, None)
}

fn time_words() -> Vec<(&'static str, &'static str)> {
    vec![
        ("近30天", "近30天"),
        ("近三十日", "近30天"),
        ("近三十天", "近30天"),
        ("近30日", "近30天"),
        ("近7天", "近7天"),
        ("近七日", "近7天"),
        ("近七天", "近7天"),
        ("近7日", "近7天"),
        ("今日", "今日"),
        ("今天", "今日"),
        ("昨日", "昨日"),
        ("昨天", "昨日"),
        ("本周", "本周"),
        ("上周", "上周"),
        ("本月", "本月"),
        ("上月", "上月"),
        ("今年", "今年"),
        ("去年", "去年"),
        ("总", "总"),
    ]
}

fn time_window(canonical: &str, now: i64) -> (i64, i64) {
    let dt = beijing_date(now);
    let today = dt.date_naive();
    let today_start = bj_midnight_ts(today);
    let this_monday = today - Duration::days(dt.weekday().num_days_from_monday() as i64);
    match canonical {
        "今日" => (today_start, now + 1),
        "昨日" => (today_start - 86400, today_start),
        "本周" => (bj_midnight_ts(this_monday), now + 1),
        "上周" => (
            bj_midnight_ts(this_monday - Duration::days(7)),
            bj_midnight_ts(this_monday),
        ),
        "近7天" => (today_start - 6 * 86400, now + 1),
        "近30天" => (today_start - 29 * 86400, now + 1),
        "本月" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), dt.month(), 1).unwrap_or(today);
            (bj_midnight_ts(first), now + 1)
        }
        "上月" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), dt.month(), 1).unwrap_or(today);
            let prev_last = first.pred_opt().unwrap_or(first);
            let prev_first = NaiveDate::from_ymd_opt(prev_last.year(), prev_last.month(), 1)
                .unwrap_or(prev_last);
            (bj_midnight_ts(prev_first), bj_midnight_ts(first))
        }
        "今年" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), 1, 1).unwrap_or(today);
            (bj_midnight_ts(first), now + 1)
        }
        "去年" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), 1, 1).unwrap_or(today);
            let prev = NaiveDate::from_ymd_opt(dt.year() - 1, 1, 1).unwrap_or(first);
            (bj_midnight_ts(prev), bj_midnight_ts(first))
        }
        _ => (0, now + 1),
    }
}

fn metric_of(raw: &str) -> Option<(&'static str, &'static str)> {
    let m = raw.trim();
    if let Some(rest) = m
        .strip_prefix("管理员")
        .or_else(|| m.strip_prefix("群管理员"))
    {
        if rest.contains("禁言") {
            let known = [
                "灰条禁言时长",
                "标称禁言时长",
                "单次最长禁言",
                "最长禁言",
                "累计禁言时长",
                "禁言总时长",
                "禁言时长",
                "禁言",
            ];
            if known.contains(&rest) {
                let field = if rest.contains("最长") {
                    "longest"
                } else if rest.contains("标称") {
                    "declared"
                } else {
                    "secs"
                };
                let key = match field {
                    "longest" => "ban_operator_longest",
                    "declared" => "ban_operator_declared",
                    _ => "ban_operator_secs",
                };
                return Some((key, "管理员禁言"));
            }
        }
    }
    if m.contains("禁言") {
        let known = [
            "灰条禁言时长",
            "标称禁言时长",
            "单次最长禁言",
            "最长禁言",
            "累计禁言时长",
            "禁言总时长",
            "禁言时长",
            "禁言",
        ];
        if known.contains(&m) {
            let field = if m.contains("最长") {
                "longest"
            } else if m.contains("标称") {
                "declared"
            } else {
                "secs"
            };
            let key = match field {
                "longest" => "ban_member_longest",
                "declared" => "ban_member_declared",
                _ => "ban_member_secs",
            };
            return Some((key, "禁言时长"));
        }
    }
    Some(match m {
        "发言" | "发言数" | "消息" | "消息量" | "消息数" => ("count", "发言"),
        "发言字数" | "字数" | "文本字数" => ("chars", "发言字数"),
        "文本消息" | "纯文本" | "文本" => ("text", "文本消息"),
        "表情包" | "表情" => ("emoji", "表情包"),
        "消息类型" => ("types", "消息类型"),
        "被艾特" | "被提及" | "被@" | "被at" => ("mention_received", "被艾特"),
        "艾特别人次数" | "艾特别人" | "艾特他人" | "艾特" | "艾特他人次数" => {
            ("mention_given", "艾特他人")
        }
        "被回复次数" | "被回复" => ("reply_received", "被回复"),
        "回复他人次数" | "回复他人" | "回复" => ("reply_given", "回复他人"),
        _ => return None,
    })
}

fn parse_natural_request(raw_text: &str, cfg: &Value) -> Option<NaturalReq> {
    let trimmed = raw_text
        .trim()
        .trim_start_matches(|c: char| matches!(c, '/' | '!' | '！' | '／'))
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let (body, count) = parse_tail_count(trimmed);
    let (chart, rest) = if let Some(r) = body.strip_suffix("排行榜") {
        ("rank", r.trim())
    } else if let Some(r) = body.strip_suffix("走势") {
        ("trend", r.trim())
    } else {
        return None;
    };
    if rest.is_empty() {
        return None;
    }
    let mut rest = rest;
    let mut scope = "group";
    let mut scope_label = "本群";
    let mut mine = false;
    for (prefix, sc, label, mn) in [
        ("跨群我的", "user", "跨群我的", true),
        ("本群我的", "group", "本群我的", true),
        ("所有群", "all", "所有群", false),
        ("跨群", "all", "跨群", false),
        ("我的", "user", "我的", true),
        ("本群", "group", "本群", false),
    ] {
        if let Some(r) = rest.strip_prefix(prefix) {
            scope = sc;
            scope_label = label;
            mine = mn;
            rest = r.trim_start();
            break;
        }
    }
    let mut canonical = None;
    let mut after_time = "";
    for (alias, canon) in time_words() {
        if let Some(r) = rest.strip_prefix(alias) {
            canonical = Some(canon);
            after_time = r.trim_start();
            break;
        }
    }
    let canonical = canonical?;
    if after_time.is_empty() {
        return None;
    }
    let (metric, metric_label) = metric_of(after_time)?;
    // 「所有群」按 V1 口径只支持发言；其它指标仍放行但由宿主按跨群查询。
    let _ = cfg;
    let now = now_secs();
    let (since, before) = time_window(canonical, now);
    Some(NaturalReq {
        scope,
        scope_label,
        mine,
        time_label: canonical,
        since,
        before,
        metric,
        metric_label,
        chart,
        count,
    })
}

fn fmt_duration(secs: i64) -> String {
    let v = secs.max(0);
    if v >= 86400 {
        let d = v / 86400;
        let h = (v % 86400) / 3600;
        let m = (v % 3600) / 60;
        if h > 0 {
            format!("{d}天{h}小时")
        } else if m > 0 {
            format!("{d}天{m}分钟")
        } else {
            format!("{d}天")
        }
    } else if v >= 3600 {
        let h = v / 3600;
        let m = (v % 3600) / 60;
        if m > 0 {
            format!("{h}小时{m}分钟")
        } else {
            format!("{h}小时")
        }
    } else if v >= 60 {
        let m = v / 60;
        let s = v % 60;
        if s > 0 {
            format!("{m}分{s}秒")
        } else {
            format!("{m}分钟")
        }
    } else {
        format!("{v}秒")
    }
}

fn val_of(item: &Value, key: &str) -> i64 {
    match key {
        "count" => item.get("count").and_then(Value::as_i64).unwrap_or(0),
        "chars" => item.get("chars").and_then(Value::as_i64).unwrap_or(0),
        "text" => item.get("text_count").and_then(Value::as_i64).unwrap_or(0),
        "emoji" => item.get("emoji").and_then(Value::as_i64).unwrap_or(0),
        "mention_given" => item
            .get("mention_given")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        "mention_received" => item
            .get("mention_received")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        "reply_given" => item.get("reply_given").and_then(Value::as_i64).unwrap_or(0),
        "reply_received" => item
            .get("reply_received")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        other => item.get(other).and_then(Value::as_i64).unwrap_or(0),
    }
}

fn rank_list(
    items: &[Value],
    metric: &str,
    limit: usize,
    label: &str,
    duration: bool,
) -> Vec<String> {
    let mut rows: Vec<(String, i64, i64)> = items
        .iter()
        .map(|it| {
            let uid = match it.get("user_id") {
                Some(Value::String(s)) if !s.is_empty() => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => "未知".into(),
            };
            let times = it.get("times").and_then(Value::as_i64).unwrap_or(0);
            (uid, val_of(it, metric), times)
        })
        .filter(|(_, v, _)| *v > 0)
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    rows.truncate(limit);
    let mut lines = Vec::new();
    lines.push(format!("{}：", label));
    if rows.is_empty() {
        lines.push("暂无".into());
    }
    for (idx, (uid, value, times)) in rows.iter().enumerate() {
        let shown = if duration {
            fmt_duration(*value)
        } else {
            value.to_string()
        };
        let extra = if *times > 0 && (metric.starts_with("ban_")) {
            format!(" · {}次", times)
        } else {
            String::new()
        };
        lines.push(format!("{}. {}：{}{}", idx + 1, uid, shown, extra));
    }
    lines
}

async fn build_natural_report(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    req: &NaturalReq,
) -> String {
    let limit = req
        .count
        .unwrap_or_else(|| ranking_limit(cfg))
        .clamp(1, ranking_max_limit(cfg))
        .min(100);
    let mut params = Map::new();
    params.insert("since".into(), json!(req.since));
    params.insert("before".into(), json!(req.before));
    params.insert("limit".into(), json!(limit));
    params.insert("detail".into(), json!(true));
    if req.scope == "all" {
        params.insert("scope".into(), json!("all"));
    }
    if req.scope == "user" {
        params.insert("scope".into(), json!("user"));
    }
    if req.mine {
        let uid = if !event.user_id.is_empty() {
            event.user_id.clone()
        } else {
            event
                .actor
                .as_ref()
                .map(|a| a.user_id.clone())
                .unwrap_or_default()
        };
        if !uid.is_empty() {
            params.insert("user_id".into(), json!(uid));
        }
    }
    let rank_by = match req.metric {
        "chars" => Some("chars"),
        "text" => Some("text_count"),
        "emoji" => Some("emoji"),
        "reply_given" => Some("reply_given"),
        _ => None,
    };
    if let Some(r) = rank_by {
        params.insert("rank_by".into(), json!(r));
    }
    let stats = match ctx.stats_query(Value::Object(params)).await {
        Ok(v) => v,
        Err(e) => return format!("统计读取失败：{}", e.message),
    };
    let header = format!(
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
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let mut lines = vec![header, format!("总计：{} 条消息", total)];
    if req.metric == "types" {
        let types = detail.get("types").cloned().unwrap_or_else(|| json!({}));
        let defs = [
            ("text", "文本"),
            ("image", "图片"),
            ("voice", "语音"),
            ("video", "视频"),
            ("anim_emoji", "动画表情"),
            ("face", "表情"),
        ];
        if req.chart == "rank" {
            let mut rows: Vec<(&str, &str, i64)> = defs
                .iter()
                .map(|(k, l)| (*k, *l, types.get(*k).and_then(Value::as_i64).unwrap_or(0)))
                .collect();
            rows.sort_by(|a, b| b.2.cmp(&a.2));
            lines.push("消息类型分布：".into());
            let mut any = false;
            for (idx, (_, label, value)) in rows.iter().enumerate() {
                if *value <= 0 {
                    continue;
                }
                any = true;
                let pct = if total > 0 {
                    format!("（{:.1}%）", *value as f64 * 100.0 / total as f64)
                } else {
                    String::new()
                };
                lines.push(format!("{}. {}：{}{}", idx + 1, label, value, pct));
            }
            if !any {
                lines.push("暂无".into());
            }
        } else {
            let trend = detail
                .get("trend_types")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if trend.is_empty() {
                lines.push("暂无".into());
            }
            for point in trend {
                let day = point.get("day").and_then(Value::as_str).unwrap_or("?");
                let mut parts = Vec::new();
                for (k, l) in defs {
                    let v = point.get(k).and_then(Value::as_i64).unwrap_or(0);
                    if v > 0 {
                        parts.push(format!("{} {}", l, v));
                    }
                }
                lines.push(format!(
                    "{}：{}",
                    day,
                    if parts.is_empty() {
                        "—".into()
                    } else {
                        parts.join(" · ")
                    }
                ));
            }
        }
        return clip_text(&lines.join("\n"), 19_000);
    }
    let duration = req.metric.starts_with("ban_");
    if req.chart == "trend" {
        if duration {
            lines.push(
                "禁言时长类指标仅支持排行榜；走势请看消息量、字数、表情、艾特/回复等指标。".into(),
            );
            return lines.join("\n");
        }
        let field = match req.metric {
            "text" => "text_count",
            other => other,
        };
        let trend = detail
            .get("trend")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        lines.push("按日走势：".into());
        if trend.is_empty() {
            lines.push("暂无".into());
        }
        for point in trend {
            let day = point.get("day").and_then(Value::as_str).unwrap_or("?");
            let value = point.get(field).and_then(Value::as_i64).unwrap_or(0);
            lines.push(format!("{}：{}", day, value));
        }
        return clip_text(&lines.join("\n"), 19_000);
    }
    match req.metric {
        "mention_received" | "mention_given" => {
            let field = if req.metric == "mention_received" {
                "mention_received"
            } else {
                "mention_given"
            };
            let items = detail
                .get(field)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut renamed: Vec<Value> = items
                .into_iter()
                .map(|it| json!({"user_id": it.get("user_id"), "count": it.get("count")}))
                .collect();
            if renamed.len() > limit {
                renamed.truncate(limit);
            }
            lines.extend(rank_list(
                &renamed,
                "count",
                limit,
                &format!("{}排行榜", req.metric_label),
                false,
            ));
        }
        "reply_received" | "reply_given" => {
            let field = if req.metric == "reply_received" {
                "reply_received"
            } else {
                "reply_given"
            };
            let items = detail
                .get(field)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut renamed: Vec<Value> = items
                .into_iter()
                .map(|it| json!({"user_id": it.get("user_id"), "count": it.get("count")}))
                .collect();
            if renamed.len() > limit {
                renamed.truncate(limit);
            }
            lines.extend(rank_list(
                &renamed,
                "count",
                limit,
                &format!("{}排行榜", req.metric_label),
                false,
            ));
        }
        "ban_member_secs"
        | "ban_member_longest"
        | "ban_member_declared"
        | "ban_operator_secs"
        | "ban_operator_longest"
        | "ban_operator_declared" => {
            let operator = req.metric.contains("operator");
            let field = if req.metric.ends_with("longest") {
                "longest"
            } else if req.metric.ends_with("declared") {
                "declared"
            } else {
                "secs"
            };
            let bans = detail.get("bans").cloned().unwrap_or_else(|| json!({}));
            let items = bans
                .get(if operator { "by_operator" } else { "by_member" })
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let label = if operator {
                "管理员禁言榜"
            } else {
                "被禁言榜"
            };
            lines.extend(rank_list(&items, field, limit, label, true));
            let ongoing = bans.get("ongoing").and_then(Value::as_i64).unwrap_or(0);
            let cut = bans.get("cut_short").and_then(Value::as_i64).unwrap_or(0);
            let unattributed = bans
                .get("unattributed")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let mut notes = Vec::new();
            if ongoing > 0 {
                notes.push(format!("{ongoing} 次仍在禁言中（只算到此刻）"));
            }
            if cut > 0 {
                notes.push(format!("{cut} 次提前解除（按实际时长计）"));
            }
            if operator && unattributed > 0 {
                notes.push(format!("{unattributed} 次未记录操作管理员"));
            }
            if !notes.is_empty() {
                lines.push(format!("说明：{}", notes.join("；")));
            }
        }
        _ => {
            let users = detail
                .get("users")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            lines.extend(rank_list(
                &users,
                req.metric,
                limit,
                &format!("{}排行榜", req.metric_label),
                false,
            ));
        }
    }
    clip_text(&lines.join("\n"), 19_000)
}

struct Stats;

#[async_trait::async_trait]
impl Plugin for Stats {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("stats manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let cfg = ctx.config();
        register_schedules(ctx, &cfg).await;
        ctx.log("info", "stats ready");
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
                    "slot_key": slot_key,
                    "target": target.key(),
                    "kind": spec.kind,
                    "title": spec.title,
                    "since": spec.since,
                    "before": spec.before,
                    "include_days": spec.include_days,
                    "include_news": spec.include_news,
                });
                let opts = json!({
                    "max_attempts": 1,
                    "deadline_ms": deadline_ms,
                    "priority": 10,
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
                let (days, count) = parse_command_args(cmd.args.trim(), &cfg);
                let ranking_only = name == "排行";
                let text = build_command_report(ctx, days, ranking_only, count).await;
                if let Err(error) = send_reply(ctx, &event, &text).await {
                    ctx.log("error", &format!("stats reply failed: {error}"));
                }
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            return EventResult::default();
        }
        if let Some(req) = parse_natural_request(&event.text, &cfg) {
            let text = build_natural_report(ctx, &cfg, &event, &req).await;
            if let Err(error) = send_reply(ctx, &event, &text).await {
                ctx.log("error", &format!("stats reply failed: {error}"));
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
        // 多目标随机间隔分散在后台任务内执行，不阻塞消息事件管线。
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
        let limit = ranking_limit(&cfg);

        let ch_override = if job.group_id.as_deref().is_some_and(|g| !g.is_empty()) {
            None
        } else {
            Some(stats_query_channel(&target))
        };
        let stats = query_stats(ctx, since, before, limit, ch_override.as_deref()).await?;
        let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
        let min_messages = cfg_u64(&cfg, "push_min_messages", 0);
        if min_messages > 0 && total < min_messages as i64 {
            ctx.log(
                "info",
                &format!(
                    "stats push {} skipped: {} < min {}",
                    target.masked(),
                    total,
                    min_messages
                ),
            );
            return Ok(
                json!({"sent": false, "skipped_min_messages": true, "total": total, "min_messages": min_messages}),
            );
        }
        let text = build_report(ctx, &title, &stats, limit, include_days, include_news).await;
        let sent_image = deliver_push(
            ctx,
            &cfg,
            &target,
            &text,
            &title,
            &stats,
            limit,
            include_days,
            &slot_key,
        )
        .await?;
        let _ = ctx.kv_set(&slot_key, json!(now_secs())).await;
        remember_report(ctx, &kind, &target.key(), &text).await;
        Ok(json!({
            "sent": true,
            "mode": if sent_image { "image" } else { "text" },
            "target": target.key(),
            "kind": kind,
            "total": total,
        }))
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
        let push_limit = ranking_limit(&cfg) as u64;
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
            "{} 个推送目标 · 每日日报 {} · 日报 {} 点 · 推送榜前 {}",
            targets.len(),
            if daily_report { "开启" } else { "关闭" },
            report_hour,
            push_limit
        );
        Ok(json!({
            "panel": "stats_console",
            "enabled": enabled,
            "targets": targets,
            "daily_report": daily_report,
            "report_hour": report_hour,
            "top_n": limit,
            "ranking_limit": push_limit,
            "push_text_enabled": cfg_bool(&cfg, "push_text_enabled", false),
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
                for key in &targets {
                    let Ok(target) = target_of(&cfg, key) else {
                        continue;
                    };
                    let now = now_secs();
                    let since = today_start_ts(now) - (DEFAULT_DAYS - 1) * 86400;
                    let ch = stats_query_channel(&target);
                    let title = format!("统计报告（近{}天）", DEFAULT_DAYS);
                    match query_stats(ctx, since, now, top_n(&cfg), Some(&ch)).await {
                        Ok(stats) => {
                            let text =
                                build_report(ctx, &title, &stats, top_n(&cfg), true, true).await;
                            match send_to_target(ctx, &cfg, key, &text).await {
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
                Ok(json!({
                    "ok": errors.is_empty(),
                    "sent": sent,
                    "total": targets.len(),
                    "targets": targets,
                    "errors": errors,
                }))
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
