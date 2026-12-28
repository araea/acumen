//! 文本报告与语料词频（卡片失败时的等价兜底，也是聊天里的即时响应）。

use crate::chart::{fmt_duration, fmt_num, fmt_pct};
use crate::parse::metric_unit;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

pub fn clip_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

pub fn display_name(item: &Value) -> String {
    if let Some(name) = item.get("name").and_then(Value::as_str) {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_string();
        }
    }
    let uid = match item.get("user_id") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    if !uid.is_empty() {
        return uid;
    }
    if let Some(name) = item.get("group_id").and_then(Value::as_str) {
        return name.to_string();
    }
    "未知".into()
}

/// 文本榜单显示名：有昵称且不同于号码时写成「昵称（号码）」，避免重名认不出、也保留可检索号码。
pub fn display_name_id(item: &Value) -> String {
    let id = match item.get("user_id") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => item
            .get("group_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    };
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    if name.is_empty() {
        if !id.is_empty() { id } else { "未知".into() }
    } else if id.is_empty() || name == id {
        name.to_string()
    } else {
        format!("{name}（{id}）")
    }
}

pub fn val_of(item: &Value, key: &str) -> i64 {
    match key {
        "count" => item
            .get("count")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| {
                item.get("metric_value")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            }),
        "chars" => item.get("chars").and_then(Value::as_i64).unwrap_or(0),
        "text" | "text_count" => item.get("text_count").and_then(Value::as_i64).unwrap_or(0),
        "emoji" => item.get("emoji").and_then(Value::as_i64).unwrap_or(0),
        "image" => item.get("image").and_then(Value::as_i64).unwrap_or(0),
        "voice" => item.get("voice").and_then(Value::as_i64).unwrap_or(0),
        "video" => item.get("video").and_then(Value::as_i64).unwrap_or(0),
        "face" => item.get("face").and_then(Value::as_i64).unwrap_or(0),
        "anim_emoji" | "anim" => item.get("anim_emoji").and_then(Value::as_i64).unwrap_or(0),
        other => item.get(other).and_then(Value::as_i64).unwrap_or(0),
    }
}

pub fn trend_val(item: &Value, metric: &str) -> i64 {
    match metric {
        "count" => item.get("count").and_then(Value::as_i64).unwrap_or(0),
        "chars" => item.get("chars").and_then(Value::as_i64).unwrap_or(0),
        "text" | "text_count" => item.get("text_count").and_then(Value::as_i64).unwrap_or(0),
        "emoji" => item.get("emoji").and_then(Value::as_i64).unwrap_or(0),
        "image" => item.get("image").and_then(Value::as_i64).unwrap_or(0),
        "voice" => item.get("voice").and_then(Value::as_i64).unwrap_or(0),
        "video" => item.get("video").and_then(Value::as_i64).unwrap_or(0),
        "face" => item.get("face").and_then(Value::as_i64).unwrap_or(0),
        "anim_emoji" | "anim" => item.get("anim_emoji").and_then(Value::as_i64).unwrap_or(0),
        "mention_given" | "mention_received" => item
            .get("mention_given")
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

pub fn no_data_hint(metric: &str) -> String {
    match metric {
        "mention_received" => "📭 这个时段还没有被艾特过".into(),
        "mention_given" => "📭 这个时段还没有艾特过别人".into(),
        "reply_received" => "📭 这个时段还没有被回复过".into(),
        "reply_given" => "📭 这个时段还没有回复过别人".into(),
        m if m.starts_with("ban_") => {
            "📭 这个时段没有可统计的禁言（只记录机器人在线时发生的）\n换一个时间范围试试".into()
        }
        "types" => "📭 这个时段没有消息类型记录".into(),
        "chars" | "text" => {
            "📭 这个时段没有文字发言（图片、表情包、语音、视频都不算）\n换一个时间范围试试".into()
        }
        _ => "📭 这个时段还没有消息记录\n换一个时间范围，或先让群里聊几句".into(),
    }
}

pub fn rank_lines(
    items: &[Value],
    metric: &str,
    limit: usize,
    label: &str,
    duration: bool,
) -> Vec<String> {
    let mut rows: Vec<(String, i64, i64)> = items
        .iter()
        .map(|it| {
            (
                display_name_id(it),
                val_of(it, metric),
                it.get("times").and_then(Value::as_i64).unwrap_or(0),
            )
        })
        .filter(|(_, v, _)| *v > 0)
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(limit);
    let mut out = vec![format!("{label}：")];
    if rows.is_empty() {
        out.push("暂无".into());
        return out;
    }
    for (i, (name, v, times)) in rows.iter().enumerate() {
        let shown = if duration {
            fmt_duration(*v)
        } else {
            fmt_num(*v)
        };
        let extra = if duration && *times > 0 && metric != "times" {
            format!(" · {times}次")
        } else {
            String::new()
        };
        out.push(format!("{}. {}：{}{}", i + 1, name, shown, extra));
    }
    out
}

fn delta_text(prev: i64, total: i64, label: &str) -> String {
    if label.is_empty() {
        return String::new();
    }
    if prev <= 0 {
        return if total > 0 {
            format!("{label} 新增")
        } else {
            format!("{label} 持平")
        };
    }
    let ratio = total as f64 / prev as f64;
    if ratio >= 10.0 {
        format!("{label} ×{ratio:.0}")
    } else if (ratio - 1.0).abs() < 0.005 {
        format!("{label} 持平")
    } else {
        format!("{label} {:+.0}%", (ratio - 1.0) * 100.0)
    }
}

pub fn mine_rank_line(stats: &Value, metric: &str, label: &str, time_label: &str) -> String {
    let mine = stats
        .pointer("/detail/mine")
        .cloned()
        .unwrap_or(Value::Null);
    let value = mine
        .get("metric_value")
        .and_then(Value::as_i64)
        .or_else(|| mine.get(metric).and_then(Value::as_i64))
        .unwrap_or(0);
    let title = format!("本群{time_label}{label}排行榜");
    if value <= 0 {
        return format!("📭 {title}\n你在这段时间还没在本群留下{label}记录，换个时间范围试试");
    }
    let rank = mine.get("rank").and_then(Value::as_i64).unwrap_or(0);
    let people = mine.get("people").and_then(Value::as_i64).unwrap_or(0);
    let share = mine.get("share").and_then(Value::as_f64).unwrap_or(0.0);
    let unit = metric_unit(metric);
    format!(
        "📊 {title}\n你排第 {rank} / {people} 人，{} {unit}，占全群 {share:.1}%",
        fmt_num(value)
    )
}

pub fn mine_trend_lines(
    stats: &Value,
    metric: &str,
    label: &str,
    time_label: &str,
    scope_label: &str,
    prev_label: &str,
) -> Vec<String> {
    let mine = stats
        .pointer("/detail/mine")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let bucket = mine.get("bucket").and_then(Value::as_str).unwrap_or("day");
    let span_word = match bucket {
        "hour" => "小时",
        "month" => "个月",
        _ => "天",
    };
    let unit = metric_unit(if metric == "types" { "count" } else { metric });
    let value = mine
        .get("metric_value")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| mine.get("count").and_then(Value::as_i64).unwrap_or(0));
    let active = mine.get("active_days").and_then(Value::as_i64).unwrap_or(0);
    let buckets = mine
        .get("comparison")
        .and_then(Value::as_array)
        .map(|a| a.len() as i64)
        .unwrap_or(0);
    let peak = mine.get("peak_count").and_then(Value::as_i64).unwrap_or(0);
    let peak_label = mine.get("peak_label").and_then(Value::as_str).unwrap_or("");
    let rank = mine.get("rank").and_then(Value::as_i64).unwrap_or(0);
    let people = mine.get("people").and_then(Value::as_i64).unwrap_or(0);
    let share = mine.get("share").and_then(Value::as_f64).unwrap_or(0.0);
    let prev = mine.get("prev_total").and_then(Value::as_i64).unwrap_or(0);
    let title = format!("{scope_label} {time_label} {label} 走势");
    let mut lines = vec![
        title,
        format!(
            "合计 {} {unit} · 活跃 {active} / {buckets} {span_word} · 高峰 {}（{peak_label}）",
            fmt_num(value),
            fmt_num(peak)
        ),
    ];
    if scope_label == "本群我的" {
        lines.push(format!(
            "本群排名：第 {rank} / {people} 人，占全群 {share:.1}%"
        ));
    } else if let Some(guilds) = mine.get("guilds").and_then(Value::as_array) {
        let top = guilds.first().map(display_name).unwrap_or_default();
        lines.push(format!(
            "群覆盖：{} 个群{}",
            guilds.len(),
            if top.is_empty() {
                String::new()
            } else {
                format!("，最多：{top}")
            }
        ));
    }
    if prev > 0 || !prev_label.is_empty() {
        let d = delta_text(prev, value, prev_label);
        if !d.is_empty() {
            lines.push(d);
        }
    }
    if metric == "types"
        && let Some(series) = mine.get("type_series").and_then(Value::as_array)
    {
        let defs = [
            ("text", "文本"),
            ("image", "图片"),
            ("voice", "语音"),
            ("video", "视频"),
            ("anim_emoji", "动画表情"),
            ("face", "表情"),
        ];
        for (key, name) in defs {
            let total: i64 = series
                .iter()
                .map(|p| p.get(key).and_then(Value::as_i64).unwrap_or(0))
                .sum();
            if total > 0 {
                lines.push(format!("{name}：{}", fmt_num(total)));
            }
        }
    }
    let compare_label = if bucket == "hour" {
        "按小时"
    } else {
        "按日"
    };
    lines.push(format!("{compare_label}我 / 本群对照："));
    let comparison = mine
        .get("comparison")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if comparison.is_empty() {
        lines.push("暂无".into());
    }
    for p in comparison {
        let g = p.get("group").and_then(Value::as_i64).unwrap_or(0);
        let line = if scope_label == "本群我的" && g > 0 {
            format!(
                "{}：我 {} / 本群 {}",
                p.get("day").and_then(Value::as_str).unwrap_or("?"),
                fmt_num(p.get("mine").and_then(Value::as_i64).unwrap_or(0)),
                fmt_num(g)
            )
        } else {
            format!(
                "{}：{}",
                p.get("day").and_then(Value::as_str).unwrap_or("?"),
                fmt_num(p.get("mine").and_then(Value::as_i64).unwrap_or(0))
            )
        };
        lines.push(line);
    }
    lines
}

pub fn mine_guild_rank_lines(
    stats: &Value,
    title: &str,
    metric: &str,
    top_n: usize,
) -> Vec<String> {
    let guilds = stats
        .pointer("/detail/mine/guilds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let unit = metric_unit(metric);
    let mut lines = vec![title.to_string(), "参与群排行：".into()];
    if guilds.is_empty() {
        lines.push("📭 这个时段还没有发言记录".into());
        return lines;
    }
    for (i, g) in guilds.iter().take(top_n).enumerate() {
        let c = val_of(g, "count");
        let total = g.get("group_total").and_then(Value::as_i64).unwrap_or(0);
        let share = g.get("share").and_then(Value::as_f64).unwrap_or(0.0);
        lines.push(format!(
            "{}. {}：{} {unit}（该群共 {}，占 {:.1}%）",
            i + 1,
            display_name_id(g),
            fmt_num(c),
            fmt_num(total),
            share
        ));
    }
    lines
}

pub fn all_groups_trend_lines(
    stats: &Value,
    metric: &str,
    metric_label: &str,
    time_label: &str,
    top_n: usize,
) -> Vec<String> {
    let detail = stats.get("detail").cloned().unwrap_or(Value::Null);
    let guilds = detail
        .get("guilds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut lines = vec![
        format!("所有群 {time_label} {metric_label} 走势"),
        "分群总览：".into(),
    ];
    if guilds.is_empty() {
        lines.push("暂无".into());
        return lines;
    }
    let total: i64 = guilds.iter().map(|g| val_of(g, metric)).sum();
    for g in guilds.iter().take(top_n.min(10)) {
        let v = val_of(g, metric);
        let users = g.get("users").and_then(Value::as_i64).unwrap_or(0);
        lines.push(format!(
            "{}：{}（{} 人，占 {}）",
            display_name_id(g),
            fmt_num(v),
            users,
            fmt_pct(v, total)
        ));
    }
    lines
}

pub struct ReportCtx<'a> {
    pub title: &'a str,
    pub metric: &'a str,
    pub metric_label: &'a str,
    pub chart: &'a str,
    pub scope_label: &'a str,
    pub all_groups: bool,
    pub mine: bool,
    pub time_label: &'a str,
    pub prev_label: &'a str,
    pub top_n: usize,
    pub include_days: bool,
}

pub fn ban_notes(bans: &Value, operator: bool, field: &str) -> Vec<String> {
    let mut notes = Vec::new();
    let duration = field != "times";
    let unknown = if field == "declared" {
        if operator {
            bans.get("operator_undeclared_total")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else {
            bans.get("undeclared_total")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        }
    } else if operator {
        bans.get("operator_unknown_total")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    } else {
        bans.get("unknown_total")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    if duration && unknown > 0 {
        notes.push(format!("另有 {unknown} 次时长未记录"));
    }
    let cut_short = bans.get("cut_short").and_then(Value::as_i64).unwrap_or(0);
    let ongoing = bans.get("ongoing").and_then(Value::as_i64).unwrap_or(0);
    match field {
        "secs" | "longest" => {
            if cut_short > 0 {
                notes.push(format!("{cut_short} 次提前解除，按实际时长算"));
            }
            if ongoing > 0 {
                notes.push(format!("{ongoing} 次禁言还没结束，只算已过的那段"));
            }
        }
        "declared" => {
            notes.push("按灰条所写时长相加".to_owned());
            if cut_short > 0 {
                notes.push(format!("其中 {cut_short} 次后来提前解除"));
            }
        }
        _ => {}
    }
    let unattributed = bans
        .get("unattributed")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if unattributed > 0 {
        notes.push(format!("另有 {unattributed} 次未识别操作者"));
    }
    notes
}

pub fn ban_field(metric: &str) -> &'static str {
    if metric.ends_with("longest") {
        "longest"
    } else if metric.ends_with("declared") {
        "declared"
    } else if metric.ends_with("times") {
        "times"
    } else {
        "secs"
    }
}

pub fn build_text_report(ctx: &ReportCtx<'_>, stats: &Value, news: &[String]) -> String {
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let detail = stats.get("detail").cloned().unwrap_or(Value::Null);
    let mut lines = vec![
        ctx.title.to_string(),
        format!("总计：{} 条消息", fmt_num(total)),
    ];

    // 所有群：按群排行 / 分群走势
    if ctx.all_groups {
        if ctx.chart == "trend" {
            lines.extend(all_groups_trend_lines(
                stats,
                ctx.metric,
                ctx.metric_label,
                ctx.time_label,
                ctx.top_n,
            ));
        } else {
            let guilds = detail
                .get("guilds")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            lines.extend(rank_lines(
                &guilds,
                ctx.metric,
                ctx.top_n,
                &format!("{}排行榜", ctx.metric_label),
                false,
            ));
        }
        if !news.is_empty() {
            lines.push("要闻：".into());
            lines.extend(news.iter().cloned());
        }
        return clip_text(&lines.join("\n"), 19_000);
    }

    // 个人报告
    if ctx.mine {
        if ctx.chart == "trend" {
            lines = mine_trend_lines(
                stats,
                ctx.metric,
                ctx.metric_label,
                ctx.time_label,
                ctx.scope_label,
                ctx.prev_label,
            );
        } else if ctx.scope_label == "本群我的" && ctx.metric != "types" {
            return mine_rank_line(stats, ctx.metric, ctx.metric_label, ctx.time_label);
        } else {
            lines.extend(mine_guild_rank_lines(
                stats, ctx.title, ctx.metric, ctx.top_n,
            ));
        }
        if !news.is_empty() {
            lines.push("要闻：".into());
            lines.extend(news.iter().cloned());
        }
        return clip_text(&lines.join("\n"), 19_000);
    }

    // 走势
    if ctx.chart == "trend" {
        let trend = detail
            .get("trend")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if ctx.metric == "types" {
            let tt = detail
                .get("trend_types")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            lines.push("消息类型走势：".into());
            if tt.is_empty() {
                lines.push("暂无".into());
            }
            for p in tt {
                let parts: Vec<String> = [
                    ("text", "文本"),
                    ("image", "图片"),
                    ("voice", "语音"),
                    ("video", "视频"),
                    ("anim_emoji", "动画表情"),
                    ("face", "表情"),
                ]
                .iter()
                .filter_map(|(k, label)| {
                    let v = p.get(*k).and_then(Value::as_i64).unwrap_or(0);
                    (v > 0).then(|| format!("{label} {}", fmt_num(v)))
                })
                .collect();
                lines.push(format!(
                    "{}：{}",
                    p.get("day").and_then(Value::as_str).unwrap_or("?"),
                    if parts.is_empty() {
                        "0".to_string()
                    } else {
                        parts.join(" · ")
                    }
                ));
            }
            return clip_text(&lines.join("\n"), 19_000);
        }
        lines.push("按日走势：".into());
        if trend.is_empty() {
            lines.push("暂无".into());
        }
        for p in trend {
            lines.push(format!(
                "{}：{}",
                p.get("day").and_then(Value::as_str).unwrap_or("?"),
                fmt_num(trend_val(&p, ctx.metric))
            ));
        }
        if !news.is_empty() {
            lines.push("要闻：".into());
            lines.extend(news.iter().cloned());
        }
        return clip_text(&lines.join("\n"), 19_000);
    }

    // 消息类型构成
    if ctx.metric == "types" {
        let types = detail
            .get("types")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let defs = [
            ("text", "文本"),
            ("image", "图片"),
            ("voice", "语音"),
            ("video", "视频"),
            ("anim_emoji", "动画表情"),
            ("face", "表情"),
        ];
        let mut rows: Vec<(&str, &str, i64)> = defs
            .iter()
            .map(|(k, l)| (*k, *l, types.get(*k).and_then(Value::as_i64).unwrap_or(0)))
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.2));
        lines.push("消息类型分布：".into());
        for (_, label, v) in rows {
            if v <= 0 {
                continue;
            }
            lines.push(format!("{label}：{}（{}）", fmt_num(v), fmt_pct(v, total)));
        }
        if !news.is_empty() {
            lines.push("要闻：".into());
            lines.extend(news.iter().cloned());
        }
        return clip_text(&lines.join("\n"), 19_000);
    }

    // 禁言榜
    if ctx.metric.starts_with("ban_") {
        let operator = ctx.metric.contains("operator");
        let field = ban_field(ctx.metric);
        let bans = detail
            .get("bans")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let key = if operator { "by_operator" } else { "by_member" };
        let rows = bans
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let label = if operator {
            "管理员禁言榜"
        } else {
            "被禁言榜"
        };
        lines.extend(rank_lines(&rows, field, ctx.top_n, label, field != "times"));
        let notes = ban_notes(&bans, operator, field);
        if !notes.is_empty() {
            lines.push(format!("说明：{}", notes.join("；")));
        }
        if !news.is_empty() {
            lines.push("要闻：".into());
            lines.extend(news.iter().cloned());
        }
        return clip_text(&lines.join("\n"), 19_000);
    }

    // 互动榜与消息指标榜
    let (items, field): (Vec<Value>, &str) =
        if ctx.metric.starts_with("mention_") || ctx.metric.starts_with("reply_") {
            (
                detail
                    .get(ctx.metric)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                "count",
            )
        } else {
            let mut users = detail
                .get("users")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            users.sort_by_key(|u| std::cmp::Reverse(val_of(u, ctx.metric)));
            (users, ctx.metric)
        };
    lines.extend(rank_lines(
        &items,
        field,
        ctx.top_n,
        &format!("{}排行榜", ctx.metric_label),
        false,
    ));
    if ctx.include_days {
        lines.push("按日走势：".into());
        for p in stats
            .get("by_day")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            lines.push(format!(
                "{}：{}",
                p.get("day").and_then(Value::as_str).unwrap_or("?"),
                fmt_num(val_of(&p, "count"))
            ));
        }
    }
    if !news.is_empty() {
        lines.push("要闻：".into());
        lines.extend(news.iter().cloned());
    }
    clip_text(&lines.join("\n"), 19_000)
}

const STOPWORDS: &[&str] = &[
    "的",
    "了",
    "是",
    "我",
    "你",
    "他",
    "她",
    "它",
    "我们",
    "你们",
    "他们",
    "这个",
    "那个",
    "一个",
    "就是",
    "不是",
    "没有",
    "在",
    "和",
    "与",
    "也",
    "都",
    "很",
    "吗",
    "呢",
    "吧",
    "啊",
    "呀",
    "哦",
    "嗯",
    "哈哈",
    "哈哈哈",
    "可以",
    "什么",
    "怎么",
    "今天",
    "昨天",
    "大家",
    "一下",
    "现在",
    "还是",
    "但是",
    "因为",
    "所以",
    "然后",
    "已经",
    "感觉",
    "觉得",
    "真的",
    "一点",
    "知道",
    "看看",
    "来",
    "去",
    "说",
    "好",
    "对",
    "会",
    "要",
    "能",
    "到",
    "这",
    "那",
    "有",
    "不",
    "人",
    "就",
    "都",
    "也",
    "得",
    "着",
    "过",
    "吧",
    "呢",
    "啊",
    "吗",
    "么",
    "http",
    "https",
    "www",
    "com",
    "cn",
    "图片",
    "表情",
    "动画表情",
    "语音",
    "视频",
    "转发",
];

/// 轻量中文二元 + 英文词频，供词云服务不可用时的兜底。
pub fn top_words(texts: &[String], limit: usize) -> Vec<(String, i64)> {
    let stops: HashSet<&str> = STOPWORDS.iter().copied().collect();
    let mut counts: HashMap<String, i64> = HashMap::new();
    for text in texts.iter().take(20_000) {
        let clean = text
            .replace('\n', " ")
            .replace("[at:", " ")
            .replace("[img]", " ")
            .replace("[face:", " ");
        let chars: Vec<char> = clean.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c.is_ascii_alphabetic() {
                let mut word = String::new();
                while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                    word.push(chars[i]);
                    i += 1;
                }
                if word.len() >= 3 && !stops.contains(word.to_lowercase().as_str()) {
                    *counts.entry(word.to_lowercase()).or_default() += 1;
                }
                continue;
            }
            if ('\u{4E00}'..='\u{9FFF}').contains(&c)
                && i + 1 < chars.len()
                && ('\u{4E00}'..='\u{9FFF}').contains(&chars[i + 1])
            {
                let bi: String = [c, chars[i + 1]].iter().collect();
                if !stops.contains(bi.as_str()) {
                    *counts.entry(bi).or_default() += 1;
                }
                i += 2;
                continue;
            }
            i += 1;
        }
    }
    let mut rows: Vec<(String, i64)> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(limit);
    let _ = BTreeMap::<String, i64>::new();
    rows
}
