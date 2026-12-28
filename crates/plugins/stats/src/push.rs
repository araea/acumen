//! 推送与卡片组合：排行榜 + 走势 + 类型构成 + 词云，失败自动回退纯文本。

use crate::chart::{
    BarRow, ChartInfo, Series, bar_ranking_html, fmt_num, fmt_pct,
    line_chart_html, theme_of, type_cards_html, wordcloud_html,
};
use crate::report::top_words;
use acumen_proto::ProtoError;
use acumen_sdk::{PluginContext, Target};
use serde_json::{Value, json};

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

fn now_ms_u64() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn chart_width(cfg: &Value) -> u32 {
    cfg_u64(cfg, "chart_width", 760).clamp(600, 960) as u32
}

pub fn build_rank_card(cfg: &Value, title: &str, stats: &Value, top_n: usize) -> (String, u32) {
    let theme = theme_of(cfg.get("chart_style").and_then(Value::as_str).unwrap_or("lumen"));
    let font = cfg.get("chart_font_family").and_then(Value::as_str).unwrap_or("");
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let users: Vec<Value> = detail.get("users").and_then(Value::as_array).cloned().unwrap_or_default();
    let people = users.iter().filter(|u| u.get("count").and_then(Value::as_i64).unwrap_or(0) > 0).count() as i64;
    let trend = detail.get("trend").and_then(Value::as_array).cloned().unwrap_or_default();
    let peak = trend.iter().max_by_key(|p| p.get("count").and_then(Value::as_i64).unwrap_or(0));
    let peak_val = peak.map(|p| fmt_num(p.get("count").and_then(Value::as_i64).unwrap_or(0))).unwrap_or_else(|| "—".into());
    let peak_label = peak.map(|p| format!("峰值日 {}", p.get("day").and_then(Value::as_str).unwrap_or(""))).unwrap_or_else(|| "峰值日".into());
    let max_user = users.iter().map(|u| u.get("count").and_then(Value::as_i64).unwrap_or(0)).max().unwrap_or(0);
    let subs = format!("区间消息总量 {} · 参与 {} 人 · 榜首 {} 条", fmt_num(total), people, fmt_num(max_user));
    let info = ChartInfo {
        title: title.to_string(),
        subtitle: subs,
        kpis: vec![
            (fmt_num(total), "区间消息".into(), true),
            (people.to_string(), "发言人数".into(), false),
            (peak_val, peak_label, false),
            (if people > 0 { format!("{:.1}", total as f64 / people as f64) } else { "0".into() }, "人均条数".into(), false),
        ],
        notes: Vec::new(),
    };
    let rows: Vec<BarRow> = users.iter().take(top_n).enumerate().map(|(i, u)| {
        let name = u.get("user_id").and_then(Value::as_str).unwrap_or("未知").to_string();
        let count = u.get("count").and_then(Value::as_i64).unwrap_or(0);
        let chars = u.get("chars").and_then(Value::as_i64).unwrap_or(0);
        let text_count = u.get("text_count").and_then(Value::as_i64).unwrap_or(0);
        let emoji = u.get("emoji").and_then(Value::as_i64).unwrap_or(0);
        let detail = format!("{} 字 · {} 文本 · {} 表情", fmt_num(chars), fmt_num(text_count), fmt_num(emoji));
        BarRow {
            rank: i + 1, name, avatar_url: None, value: fmt_num(count), detail,
            share: fmt_pct(count, total), is_me: false,
        }
    }).collect();
    bar_ranking_html(
        &theme, &info, &rows, chart_width(cfg),
        cfg_bool(cfg, "chart_grid", true),
        cfg_bool(cfg, "chart_value_follows_bar", true),
        cfg_bool(cfg, "chart_avatars", true),
        font,
    )
}

pub fn build_trend_card(cfg: &Value, title: &str, stats: &Value, hourly: bool) -> (String, u32) {
    let theme = theme_of(cfg.get("chart_style").and_then(Value::as_str).unwrap_or("lumen"));
    let font = cfg.get("chart_font_family").and_then(Value::as_str).unwrap_or("");
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
    let width = chart_width(cfg);
    let height = if hourly { 400 } else { 420 };
    let (labels, values): (Vec<String>, Vec<f64>) = if hourly {
        let arr = detail.get("hourly").and_then(Value::as_array).cloned().unwrap_or_default();
        let labels = arr.iter().map(|p| format!("{}:00", p.get("hour").and_then(Value::as_str).unwrap_or("?"))).collect();
        let values = arr.iter().map(|p| p.get("count").and_then(Value::as_i64).unwrap_or(0) as f64).collect();
        (labels, values)
    } else {
        let arr = detail.get("trend").and_then(Value::as_array).cloned().unwrap_or_default();
        let labels = arr.iter().map(|p| p.get("day").and_then(Value::as_str).unwrap_or("?").to_string()).collect();
        let values = arr.iter().map(|p| p.get("count").and_then(Value::as_i64).unwrap_or(0) as f64).collect();
        (labels, values)
    };
    let peak = values.iter().copied().fold(0.0_f64, f64::max) as i64;
    let sum: i64 = values.iter().map(|v| *v as i64).sum();
    let info = ChartInfo {
        title: format!("{title} · 走势"),
        subtitle: format!("{} 个采样点 · 峰值 {} 条 · 合计 {} 条",
            labels.len(), fmt_num(peak), fmt_num(sum.max(total))),
        kpis: vec![
            (fmt_num(total), "区间消息".into(), true),
            (fmt_num(peak), (if hourly { "峰值小时" } else { "峰值日" }).into(), false),
            (format!("{} 点", labels.len()), "采样粒度".into(), false),
            (if !labels.is_empty() && sum > 0 { format!("{:.1}", sum as f64 / labels.len() as f64) } else { "0".into() }, "均值".into(), false),
        ],
        notes: Vec::new(),
    };
    let series = vec![Series {
        name: "消息量".into(), values, color: theme.accent.into(), axis: "left",
    }];
    line_chart_html(&theme, &info, &labels, &series, &[], None, width, height, font)
}

pub fn build_type_card(cfg: &Value, title: &str, stats: &Value) -> (String, u32) {
    let theme = theme_of(cfg.get("chart_style").and_then(Value::as_str).unwrap_or("lumen"));
    let font = cfg.get("chart_font_family").and_then(Value::as_str).unwrap_or("");
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let types = detail.get("types").cloned().unwrap_or_else(|| json!({}));
    let get = |k: &str| types.get(k).and_then(Value::as_i64).unwrap_or(0);
    let arr = [
        ("text", "文本", get("text")), ("image", "图片", get("image")),
        ("voice", "语音", get("voice")), ("video", "视频", get("video")),
        ("anim_emoji", "动图", get("anim_emoji")), ("face", "表情", get("face")),
    ];
    let info = ChartInfo {
        title: format!("{title} · 消息类型"),
        subtitle: "文本 / 图片 / 语音 / 视频 / 动画表情 / 表情 构成".into(),
        kpis: vec![],
        notes: vec![],
    };
    type_cards_html(&theme, &info, &arr, chart_width(cfg), font)
}

/// V1 personal 报告升级：个人折线（左轴）+ 本群对比（右轴）+ StatCells + 环比说明。
pub fn build_mine_card(cfg: &Value, title: &str, stats: &Value) -> (String, u32) {
    let theme = theme_of(cfg.get("chart_style").and_then(Value::as_str).unwrap_or("lumen"));
    let font = cfg.get("chart_font_family").and_then(Value::as_str).unwrap_or("");
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let mine = detail.get("mine").cloned().unwrap_or_else(|| json!({}));
    let comparison = mine.get("comparison").and_then(Value::as_array).cloned().unwrap_or_default();
    let labels: Vec<String> = comparison.iter().map(|p| p.get("day").and_then(Value::as_str).unwrap_or("").to_string()).collect();
    let mine_vals: Vec<f64> = comparison.iter().map(|p| p.get("mine").and_then(Value::as_i64).unwrap_or(0) as f64).collect();
    let group_vals: Vec<f64> = comparison.iter().map(|p| p.get("group").and_then(Value::as_i64).unwrap_or(0) as f64).collect();
    let total = mine.get("count").and_then(Value::as_i64).unwrap_or(0);
    let active = mine.get("active_days").and_then(Value::as_i64).unwrap_or(0);
    let peak = mine.get("peak_count").and_then(Value::as_i64).unwrap_or(0);
    let rank = mine.get("rank").and_then(Value::as_i64).unwrap_or(0);
    let people = mine.get("people").and_then(Value::as_i64).unwrap_or(0);
    let share = mine.get("share").and_then(Value::as_f64).unwrap_or(0.0);
    let prev = mine.get("prev_total").and_then(Value::as_i64).unwrap_or(0);
    let delta = if prev > 0 {
        let pct = (total - prev) as f64 * 100.0 / prev as f64;
        let sign = if pct >= 0.0 { "↑" } else { "↓" };
        Some(format!("{sign} 较上期 {:.0}%", pct.abs()))
    } else {
        Some("上期无记录".into())
    };
    let cells = vec![
        (fmt_num(total), "合计发言".into()),
        (format!("{active} 天"), "活跃天数".into()),
        (fmt_num(peak), "单日高峰".into()),
        (if rank > 0 { format!("第 {rank}/{people}") } else { "—".into() }, "本群排名".into()),
    ];
    let info = ChartInfo {
        title: title.to_string(),
        subtitle: format!("我的占比 {share:.1}% · 本群总量 {} 条", stats.get("total").and_then(Value::as_i64).unwrap_or(0)),
        kpis: vec![],
        notes: vec![],
    };
    let series = vec![
        Series { name: "我".into(), values: mine_vals, color: theme.accent.into(), axis: "left" },
        Series { name: "本群".into(), values: group_vals, color: theme.mint.into(), axis: "right" },
    ];
    line_chart_html(&theme, &info, &labels, &series, &cells, delta.as_deref(), chart_width(cfg), 480, font)
}

pub fn build_wordcloud_card(cfg: &Value, title: &str, words: &[(String, i64)]) -> Option<(String, u32)> {
    if words.is_empty() {
        return None;
    }
    let theme = theme_of(cfg.get("chart_style").and_then(Value::as_str).unwrap_or("lumen"));
    let font = cfg.get("chart_font_family").and_then(Value::as_str).unwrap_or("");
    Some(wordcloud_html(&theme, &format!("{title} · 热词"), &format!("共 {} 个高频词", words.len()), words, chart_width(cfg), font))
}

async fn send_card(
    ctx: &PluginContext,
    target: &Target,
    html: &str,
    height: u32,
    rel: &str,
    op: &str,
) -> bool {
    let shot = ctx.screenshot_html(html, chart_width(&ctx.config()), height, 2.0, rel, 18_000).await;
    if shot.as_ref().ok().and_then(|v| v.get("ok")).and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let sent = ctx.send_file_explicit(target, rel, "统计报告.png", "image/png", true, None, op).await;
    let _ = std::fs::remove_file(ctx.data_dir().join(rel));
    sent.is_ok()
}

/// 返回 true 表示至少发出一张卡片图（按「出图成功不再补等价文本」不额外发文字）。
pub async fn deliver_push(
    ctx: &PluginContext,
    cfg: &Value,
    target: &Target,
    text: &str,
    title: &str,
    stats: &Value,
    kind: &str,
    top_n: usize,
    include_days: bool,
    slot_key: &str,
) -> Result<bool, ProtoError> {
    if !cfg_bool(cfg, "chart_enabled", true) || cfg_bool(cfg, "push_text_enabled", false) {
        ctx.send_to_explicit(target, text, None, &format!("stats-text-{}", hash_hex(slot_key))).await?;
        return Ok(false);
    }
    let mut cards: Vec<(String, u32)> = Vec::new();
    cards.push(build_rank_card(cfg, title, stats, top_n));
    let hourly = matches!(kind, "noon_brief" | "daily_push");
    if cfg_bool(cfg, "push_trend_chart", true) && (include_days || hourly) {
        cards.push(build_trend_card(cfg, title, stats, hourly));
    }
    if cfg_bool(cfg, "push_type_chart", true) && include_days {
        cards.push(build_type_card(cfg, title, stats));
    }
    if cfg_bool(cfg, "push_wordcloud", true) && include_days {
        let since = stats.get("since").and_then(Value::as_i64).unwrap_or(0);
        let before = stats.get("before").and_then(Value::as_i64).unwrap_or(0);
        if let Ok(corpus) = ctx.text_corpus(json!({"since": since, "until": before, "limit": 8000})).await {
            let texts: Vec<String> = corpus.get("texts").and_then(Value::as_array)
                .into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
            if let Some(card) = build_wordcloud_card(cfg, title, &top_words(&texts, 30)) {
                cards.push(card);
            }
        }
    }
    let mut sent_any = false;
    for (i, (html, height)) in cards.iter().enumerate() {
        let rel = format!("cache/push-{}-{}.png", hash_hex(slot_key), i);
        let op = format!("stats-img-{}-{}", hash_hex(slot_key), i);
        let tag = format!("{slot_key}-{i}-{}", now_ms_u64());
        let _ = tag;
        if send_card(ctx, target, html, *height, &rel, &op).await {
            sent_any = true;
        } else {
            break;
        }
    }
    if sent_any {
        return Ok(true);
    }
    ctx.send_to_explicit(target, text, None, &format!("stats-text-{}", hash_hex(slot_key))).await?;
    Ok(false)
}
