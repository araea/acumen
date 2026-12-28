//! 文本报告与语料词频（卡片失败时的等价兜底，也是聊天里的即时响应）。

use crate::chart::{fmt_duration, fmt_num, fmt_pct};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub fn clip_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

pub fn val_of(item: &Value, key: &str) -> i64 {
    match key {
        "count" => item.get("count").and_then(Value::as_i64).unwrap_or(0),
        "chars" => item.get("chars").and_then(Value::as_i64).unwrap_or(0),
        "text" => item.get("text_count").and_then(Value::as_i64).unwrap_or(0),
        "emoji" => item.get("emoji").and_then(Value::as_i64).unwrap_or(0),
        "image" => item.get("image").and_then(Value::as_i64).unwrap_or(0),
        "voice" => item.get("voice").and_then(Value::as_i64).unwrap_or(0),
        "video" => item.get("video").and_then(Value::as_i64).unwrap_or(0),
        "mention_given" | "mention_received" | "reply_given" | "reply_received"
        | "times" | "secs" | "longest" | "declared" | "undeclared" => {
            item.get(key).and_then(Value::as_i64).unwrap_or(0)
        }
        other => item.get(other).and_then(Value::as_i64).unwrap_or(0),
    }
}

pub fn no_data_hint(metric: &str) -> String {
    match metric {
        "mention_received" => "📭 这个时段还没有被艾特过".into(),
        "mention_given" => "📭 这个时段还没有艾特过别人".into(),
        "reply_received" => "📭 这个时段还没有被回复过".into(),
        "reply_given" => "📭 这个时段还没有回复过别人".into(),
        m if m.starts_with("ban_") => "📭 这个时段没有禁言记录".into(),
        "types" => "📭 这个时段没有消息类型记录".into(),
        _ => "📭 这个时段还没有消息记录".into(),
    }
}

pub fn rank_lines(items: &[Value], metric: &str, limit: usize, label: &str, duration: bool) -> Vec<String> {
    let mut rows: Vec<(String, i64, i64)> = items.iter().map(|it| {
        let uid = match it.get("user_id") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => "未知".into(),
        };
        (uid, val_of(it, metric), it.get("times").and_then(Value::as_i64).unwrap_or(0))
    }).filter(|(_, v, _)| *v > 0).collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1));
    rows.truncate(limit);
    let mut out = vec![format!("{label}：")];
    if rows.is_empty() {
        out.push("暂无".into());
        return out;
    }
    for (i, (uid, v, times)) in rows.iter().enumerate() {
        let shown = if duration { fmt_duration(*v) } else { fmt_num(*v) };
        let extra = if *times > 0 && metric.starts_with("ban_") {
            format!(" · {times}次")
        } else {
            String::new()
        };
        out.push(format!("{}. {}：{}{}", i + 1, uid, shown, extra));
    }
    out
}

pub fn mine_rank_line(stats: &Value, uid: &str, metric: &str, label: &str, time_label: &str) -> String {
    let mine = stats.get("detail").and_then(|d| d.get("mine"));
    let count = mine.and_then(|m| m.get("count")).and_then(Value::as_i64).unwrap_or(0);
    let field = match metric {
        "chars" => "chars", "text" => "text_count", "emoji" => "emoji",
        other => other,
    };
    let mine_val = mine.and_then(|m| m.get(field)).and_then(Value::as_i64).unwrap_or(count);
    if mine_val <= 0 {
        return format!("📭 你在本群{time_label}还没有{label}记录");
    }
    let rank = mine.and_then(|m| m.get("rank")).and_then(Value::as_i64).unwrap_or(0);
    let people = mine.and_then(|m| m.get("people")).and_then(Value::as_i64).unwrap_or(0);
    let share = mine.and_then(|m| m.get("share")).and_then(Value::as_f64).unwrap_or(0.0);
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let unit = if metric == "chars" { "字" } else { "条" };
    let _ = uid;
    format!(
        "📊 本群{time_label}{label}：你排第 {rank} / {people} 人，{mine_val} {unit}，占全群 {share:.1}%（全群共 {total} 条）"
    )
}

/// 本群我的…走势：StatCells + 环比 + 我/本群双轴对照（纯文本形态）。
pub fn mine_trend_lines(stats: &Value, label: &str, time_label: &str) -> Vec<String> {
    let mine = stats.get("detail").and_then(|d| d.get("mine")).cloned().unwrap_or_else(|| serde_json::json!({}));
    let total = mine.get("count").and_then(Value::as_i64).unwrap_or(0);
    let active = mine.get("active_days").and_then(Value::as_i64).unwrap_or(0);
    let peak = mine.get("peak_count").and_then(Value::as_i64).unwrap_or(0);
    let peak_day = mine.get("peak_day").and_then(Value::as_str).unwrap_or("");
    let rank = mine.get("rank").and_then(Value::as_i64).unwrap_or(0);
    let people = mine.get("people").and_then(Value::as_i64).unwrap_or(0);
    let share = mine.get("share").and_then(Value::as_f64).unwrap_or(0.0);
    let prev = mine.get("prev_total").and_then(Value::as_i64).unwrap_or(0);
    let mut lines = vec![
        format!("本群我的{time_label}{label}走势"),
        format!("合计 {} · 活跃 {active} 天 · 高峰 {}（{peak_day}）", fmt_num(total), fmt_num(peak)),
        format!("本群排名：第 {rank}/{people} 人，占全群 {share:.1}%"),
    ];
    if prev > 0 {
        let pct = (total - prev) as f64 * 100.0 / prev as f64;
        lines.push(format!("较上一同长时段：{:+0.1}%（上期 {}）", pct, fmt_num(prev)));
    }
    lines.push("我 / 本群按日对照：".into());
    for p in mine.get("comparison").and_then(Value::as_array).cloned().unwrap_or_default() {
        lines.push(format!("{}：我 {} / 本群 {}",
            p.get("day").and_then(Value::as_str).unwrap_or("?"),
            fmt_num(val_of(&p, "mine")), fmt_num(val_of(&p, "group"))));
    }
    lines
}

/// V1 跨群我的…排行榜：按群参与榜。
pub fn mine_guild_rank_lines(stats: &Value, label: &str, time_label: &str) -> Vec<String> {
    let mine = stats.get("detail").and_then(|d| d.get("mine")).cloned().unwrap_or_else(|| serde_json::json!({}));
    let guilds = mine.get("guilds").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut lines = vec![format!("我的{time_label}{label}参与群排行")];
    if guilds.is_empty() {
        lines.push("📭 这个时段还没有发言记录".into());
        return lines;
    }
    for (i, g) in guilds.iter().enumerate() {
        let c = val_of(g, "count");
        let total = val_of(g, "group_total");
        let share = g.get("share").and_then(Value::as_f64).unwrap_or(0.0);
        lines.push(format!("{}. {}：{} 条（该群 {} 条，占 {:.1}%）", i + 1,
            g.get("group_id").and_then(Value::as_str).unwrap_or("?"),
            fmt_num(c), fmt_num(total), share));
    }
    lines
}

/// V1 所有群今日发言走势：Top 10 分群多线。
pub fn all_groups_trend_lines(stats: &Value, time_label: &str) -> Vec<String> {
    let detail = stats.get("detail").cloned().unwrap_or_else(|| serde_json::json!({}));
    let guilds = detail.get("guilds").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut lines = vec![format!("所有群{time_label}发言走势（按群）")];
    if guilds.is_empty() {
        lines.push("暂无".into());
        return lines;
    }
    for g in guilds.iter().take(10) {
        lines.push(format!("{}：{} 条 · {} 人",
            g.get("group_id").and_then(Value::as_str).unwrap_or("?"),
            fmt_num(val_of(g, "count")), val_of(g, "users")));
    }
    lines
}

pub fn build_text_report(
    title: &str,
    stats: &Value,
    metric: &str,
    metric_label: &str,
    chart: &str,
    top_n: usize,
    include_days: bool,
    news: &[String],
) -> String {
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let detail = stats.get("detail").cloned().unwrap_or_else(|| Value::Null);
    let mut lines = vec![title.to_string(), format!("总计：{} 条消息", fmt_num(total))];
    if chart == "trend" && metric != "types" && !metric.starts_with("ban_") {
        let field = match metric {
            "text" => "text_count", other => other,
        };
        lines.push("按日走势：".into());
        let trend = detail.get("trend").and_then(Value::as_array).cloned().unwrap_or_default();
        if trend.is_empty() {
            lines.push("暂无".into());
        }
        for p in trend {
            lines.push(format!("{}：{}", p.get("day").and_then(Value::as_str).unwrap_or("?"),
                fmt_num(val_of(&p, field))));
        }
        return clip_text(&lines.join("\n"), 19_000);
    }
    if metric == "types" {
        let types = detail.get("types").cloned().unwrap_or_else(|| serde_json::json!({}));
        let defs = [("text", "文本"), ("image", "图片"), ("voice", "语音"),
            ("video", "视频"), ("anim_emoji", "动画表情"), ("face", "表情")];
        let mut rows: Vec<(&str, &str, i64)> = defs.iter().map(|(k, l)| {
            (*k, *l, types.get(*k).and_then(Value::as_i64).unwrap_or(0))
        }).collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.2));
        lines.push("消息类型分布：".into());
        for (_, label, v) in rows {
            if v <= 0 { continue; }
            lines.push(format!("{label}：{}（{}）", fmt_num(v), fmt_pct(v, total)));
        }
        return clip_text(&lines.join("\n"), 19_000);
    }
    let duration = metric.starts_with("ban_");
    let (items, field) = match metric {
        "mention_received" => (detail.get("mention_received"), "count"),
        "mention_given" => (detail.get("mention_given"), "count"),
        "reply_received" => (detail.get("reply_received"), "count"),
        "reply_given" => (detail.get("reply_given"), "count"),
        m if m.starts_with("ban_") => {
            let operator = m.contains("operator");
            let bans = detail.get("bans").cloned().unwrap_or_else(|| serde_json::json!({}));
            let field = if m.ends_with("times") { "times" }
                else if m.ends_with("longest") { "longest" }
                else if m.ends_with("declared") { "declared" }
                else { "secs" };
            let key = if operator { "by_operator" } else { "by_member" };
            let mut rows = bans.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
            if field != "times" {
                rows.retain(|r| r.get("secs").and_then(Value::as_i64).unwrap_or(0) > 0 || r.get(field).and_then(Value::as_i64).unwrap_or(0) > 0);
                rows.sort_by_key(|r| std::cmp::Reverse(val_of(r, field)));
            }
            let label = if operator { "管理员禁言榜" } else { "被禁言榜" };
            lines.extend(rank_lines(&rows, field, top_n, label, field != "times"));
            let mut notes = Vec::new();
            if bans.get("ongoing").and_then(Value::as_i64).unwrap_or(0) > 0 {
                notes.push(format!("{} 次仍在禁言中（只算到此刻）", bans["ongoing"]));
            }
            if bans.get("cut_short").and_then(Value::as_i64).unwrap_or(0) > 0 {
                notes.push(format!("{} 次提前解除（按实际时长计）", bans["cut_short"]));
            }
            if operator && bans.get("unattributed").and_then(Value::as_i64).unwrap_or(0) > 0 {
                notes.push(format!("{} 次未记录操作管理员", bans["unattributed"]));
            }
            if !notes.is_empty() { lines.push(format!("说明：{}", notes.join("；"))); }
            return clip_text(&lines.join("\n"), 19_000);
        }
        _ => (detail.get("users"), match metric {
            "chars" => "chars", "text" => "text_count", "emoji" => "emoji", _ => "count",
        }),
    };
    let items = items.and_then(Value::as_array).cloned().unwrap_or_default();
    lines.extend(rank_lines(&items, field, top_n, &format!("{metric_label}排行榜"), duration));
    if include_days {
        lines.push("按日趋势：".into());
        for p in stats.get("by_day").and_then(Value::as_array).cloned().unwrap_or_default() {
            lines.push(format!("{}：{}", p.get("day").and_then(Value::as_str).unwrap_or("?"),
                fmt_num(val_of(&p, "count"))));
        }
    }
    if !news.is_empty() {
        lines.push("要闻：".into());
        lines.extend(news.iter().cloned());
    }
    clip_text(&lines.join("\n"), 19_000)
}

const STOPWORDS: &[&str] = &[
    "的", "了", "是", "我", "你", "他", "她", "它", "我们", "你们", "他们", "这个", "那个",
    "一个", "就是", "不是", "没有", "有", "在", "和", "与", "也", "都", "很", "吗", "呢", "吧",
    "啊", "呀", "哦", "嗯", "哈哈", "哈哈哈", "可以", "这个", "什么", "怎么", "今天", "大家",
    "一下", "现在", "还是", "但是", "因为", "所以", "然后", "已经", "感觉", "觉得", "真的",
    "一下", "一点", "知道", "看看", "来", "去", "说", "好", "对", "会", "要", "能", "到",
];

/// 轻量中文二元 + 英文词频，供定时回顾词云使用（避免引入额外分词依赖）。
pub fn top_words(texts: &[String], limit: usize) -> Vec<(String, i64)> {
    let mut counts: HashMap<String, i64> = HashMap::new();
    for text in texts.iter().take(20_000) {
        let clean = text
            .replace('\n', " ")
            .replace("[at:", " ")
            .replace("[img]", " ")
            .replace("[face:", " ");
        let cjk: Vec<char> = clean.chars().collect();
        let mut i = 0;
        while i < cjk.len() {
            let c = cjk[i];
            if c.is_ascii_alphanumeric() && c.is_ascii_alphabetic() {
                let mut word = String::new();
                while i < cjk.len() && cjk[i].is_ascii_alphanumeric() {
                    word.push(cjk[i]);
                    i += 1;
                }
                if word.len() >= 3 && !STOPWORDS.contains(&word.as_str()) {
                    *counts.entry(word.to_lowercase()).or_default() += 1;
                }
                continue;
            }
            if ('\u{4E00}'..='\u{9FFF}').contains(&c) {
                if i + 1 < cjk.len() && ('\u{4E00}'..='\u{9FFF}').contains(&cjk[i + 1]) {
                    let bi: String = [c, cjk[i + 1]].iter().collect();
                    if !STOPWORDS.contains(&bi.as_str()) {
                        *counts.entry(bi).or_default() += 1;
                    }
                    i += 2;
                    continue;
                }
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
