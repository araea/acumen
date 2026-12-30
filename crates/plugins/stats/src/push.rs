//! 推送与卡片组合：排行榜 + 走势 + 类型构成 + 词云，失败自动回退纯文本。
//! 卡片数据视图（BoardView / TrendView）也供聊天内自然语言查询复用。

use crate::avatar;
use crate::chart::{
    BarRow, CardArtifact, ChartInfo, Series, fmt_duration, fmt_num, fmt_pct, line_chart_html,
    theme_of, type_cards_html, type_color, wordcloud_html,
};
use crate::parse::metric_unit;
use crate::report::{ban_field, ban_notes, display_name, top_words, trend_val, val_of};
use crate::v167_bar::style::{PRIMARY, create_default_avatar};
use crate::v167_bar::{self, BarData as V167BarData, BarRenderConfig, BarUnit};
use acumen_proto::ProtoError;
use acumen_sdk::{PluginContext, Target};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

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
    // 与 Lumen Ink 共享卡片系统同一版心：默认 480，手机端等效字号稳定可读。
    cfg_u64(cfg, "chart_width", 480).clamp(420, 960) as u32
}

pub fn summary_val(summary: &Value, metric: &str) -> i64 {
    let get = |k: &str| summary.get(k).and_then(Value::as_i64).unwrap_or(0);
    match metric {
        "count" | "types" => get("count"),
        "chars" => get("chars"),
        "text" | "text_count" => get("text_count"),
        "emoji" => get("emoji"),
        "image" => get("image"),
        "voice" => get("voice"),
        "video" => get("video"),
        "anim_emoji" | "anim" => get("anim_emoji"),
        "face" => get("face"),
        "mention_given" => get("mention_given_total"),
        "mention_received" => get("mention_received_total"),
        "reply_given" => get("reply_given_total"),
        "reply_received" => get("reply_received_total"),
        _ => get("count"),
    }
}

pub struct BoardView {
    pub info: ChartInfo,
    pub rows: Vec<BarRow>,
    pub unit: BarUnit,
}

/// V1 v1.167.0 文字类榜的「另一面」：字数榜写条数，条数榜写字数，其余榜不带。
fn side_detail_of(metric: &str, item: &Value) -> String {
    let get = |k: &str| item.get(k).and_then(Value::as_i64).unwrap_or(0);
    match metric {
        "chars" => format!("{} 条", fmt_num(get("count"))),
        "text" | "text_count" => format!("{} 字", fmt_num(get("chars"))),
        _ => String::new(),
    }
}

fn mine_entry<'a>(detail: &'a Value, metric: &str, self_uid: &str) -> Option<&'a Value> {
    let mine = detail.get("mine")?;
    if self_uid.is_empty() {
        return None;
    }
    if mine.get("user_id").and_then(Value::as_str) != Some(self_uid) {
        return None;
    }
    let mine_metric = mine
        .get("metric")
        .and_then(Value::as_str)
        .unwrap_or("count");
    let want = match metric {
        "text" => "text_count",
        other => other,
    };
    (mine_metric == want).then_some(mine)
}

/// 用户榜 / 互动榜共用的横条视图：含头像、昵称、榜外本人补位与去重 ★。
pub fn users_board_view(
    title: &str,
    stats: &Value,
    metric: &str,
    label: &str,
    top_n: usize,
    self_uid: &str,
) -> BoardView {
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let summary = detail.get("summary").cloned().unwrap_or_else(|| json!({}));
    let is_board = metric.starts_with("mention_") || metric.starts_with("reply_");
    let mut items: Vec<Value> = if is_board {
        detail
            .get(metric)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else {
        detail
            .get("users")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    items.retain(|it| val_of(it, metric) > 0);
    items.sort_by(|a, b| {
        val_of(b, metric)
            .cmp(&val_of(a, metric))
            .then_with(|| display_name(a).cmp(&display_name(b)))
    });
    let total = summary_val(&summary, metric);
    let active_users = summary
        .get("active_users")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let people_metric = summary
        .get(format!("{metric}_people"))
        .and_then(Value::as_i64)
        .unwrap_or(active_users);
    let max_val = items.first().map(|i| val_of(i, metric)).unwrap_or(0);
    let mut rows: Vec<BarRow> = Vec::new();
    let mut self_in = false;
    for (i, it) in items.iter().take(top_n).enumerate() {
        let uid = it.get("user_id").and_then(Value::as_str).unwrap_or("");
        let v = val_of(it, metric);
        let is_me = !self_uid.is_empty() && uid == self_uid;
        self_in |= is_me;
        let avatar = it
            .get("avatar")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        rows.push(BarRow {
            rank: i + 1,
            name: display_name(it),
            avatar_url: avatar,
            theme_color: None,
            value: v as f64,
            value_text: fmt_num(v),
            detail: if is_board {
                String::new()
            } else {
                side_detail_of(metric, it)
            },
            share: fmt_pct(v, total),
            is_me,
            avatar_img: None,
        });
    }
    if !self_uid.is_empty()
        && !self_in
        && let Some(mine) = mine_entry(&detail, metric, self_uid)
    {
        let v = mine
            .get("metric_value")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if v > 0 {
            rows.push(BarRow {
                rank: 0,
                name: display_name(mine),
                avatar_url: mine
                    .get("avatar")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                theme_color: None,
                value: v as f64,
                value_text: fmt_num(v),
                detail: side_detail_of(metric, mine),
                share: fmt_pct(v, total),
                is_me: true,
                avatar_img: None,
            });
        }
    }
    let trend = detail.get("trend").and_then(Value::as_array);
    let peak = trend
        .and_then(|t| {
            t.iter().max_by_key(|p| trend_val(p, metric)).map(|p| {
                (
                    trend_val(p, metric),
                    p.get("day")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                )
            })
        })
        .unwrap_or((0, String::new()));
    let avg = if active_users > 0 {
        format!("{:.1}", total as f64 / active_users as f64)
    } else {
        "0".into()
    };
    let subtitle = format!(
        "{label}合计 {} · 参与 {} 人 · 榜首 {}",
        fmt_num(total),
        people_metric.max(active_users),
        fmt_num(max_val)
    );
    let info = ChartInfo {
        title: title.to_string(),
        subtitle,
        kpis: vec![
            (fmt_num(total), format!("{label}合计"), true),
            (active_users.to_string(), "发言人数".into(), false),
            (
                fmt_num(peak.0),
                if peak.1.is_empty() {
                    "峰值".into()
                } else {
                    format!("峰值 {}", peak.1)
                },
                false,
            ),
            (avg, "人均".into(), false),
        ],
        notes: Vec::new(),
    };
    let unit = if metric == "chars" {
        BarUnit::Chars
    } else {
        BarUnit::Count
    };
    BoardView { info, rows, unit }
}

/// 所有群：按群排行。
pub fn guilds_board_view(
    title: &str,
    stats: &Value,
    metric: &str,
    label: &str,
    top_n: usize,
) -> BoardView {
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let summary = detail.get("summary").cloned().unwrap_or_else(|| json!({}));
    let mut items = detail
        .get("guilds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    items.retain(|it| val_of(it, metric) > 0);
    items.sort_by_key(|a| std::cmp::Reverse(val_of(a, metric)));
    let total = summary_val(&summary, metric).max(items.iter().map(|i| val_of(i, metric)).sum());
    let rows: Vec<BarRow> = items
        .iter()
        .take(top_n)
        .enumerate()
        .map(|(i, it)| {
            let v = val_of(it, metric);
            BarRow {
                rank: i + 1,
                name: display_name(it),
                avatar_url: it
                    .get("avatar")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                theme_color: None,
                value: v as f64,
                value_text: fmt_num(v),
                detail: String::new(),
                share: fmt_pct(v, total),
                is_me: false,
                avatar_img: None,
            }
        })
        .collect();
    let top_name = items
        .first()
        .map(display_name)
        .unwrap_or_else(|| "—".into());
    let avg = if items.is_empty() {
        "0".into()
    } else {
        format!("{:.1}", total as f64 / items.len() as f64)
    };
    let info = ChartInfo {
        title: title.to_string(),
        subtitle: format!(
            "共 {} 个活跃群 · {label}合计 {} · 榜首 {}",
            items.len(),
            fmt_num(total),
            top_name
        ),
        kpis: vec![
            (fmt_num(total), format!("{label}合计"), true),
            (items.len().to_string(), "活跃群数".into(), false),
            (
                items
                    .first()
                    .map(|i| fmt_num(val_of(i, metric)))
                    .unwrap_or_else(|| "—".into()),
                "榜首群".into(),
                false,
            ),
            (avg, "群均".into(), false),
        ],
        notes: Vec::new(),
    };
    let unit = if metric == "chars" {
        BarUnit::Chars
    } else {
        BarUnit::Count
    };
    BoardView { info, rows, unit }
}

/// 我的跨群参与榜：一行一个群，占比按该群内我的占比显示。
pub fn mine_guilds_board_view(
    title: &str,
    stats: &Value,
    metric: &str,
    label: &str,
    top_n: usize,
) -> BoardView {
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let mine = detail.get("mine").cloned().unwrap_or_else(|| json!({}));
    let items = mine
        .get("guilds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let unit = metric_unit(metric);
    let rows: Vec<BarRow> = items
        .iter()
        .filter(|g| val_of(g, "count") > 0)
        .take(top_n)
        .enumerate()
        .map(|(i, g)| {
            let v = val_of(g, "count");
            let _total = g.get("group_total").and_then(Value::as_i64).unwrap_or(0);
            let share = g.get("share").and_then(Value::as_f64).unwrap_or(0.0);
            BarRow {
                rank: i + 1,
                name: display_name(g),
                avatar_url: g
                    .get("avatar")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                theme_color: None,
                value: v as f64,
                value_text: fmt_num(v),
                detail: String::new(),
                share: format!("{share:.1}%"),
                is_me: false,
                avatar_img: None,
            }
        })
        .collect();
    let total = mine
        .get("metric_value")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let active = mine.get("active_days").and_then(Value::as_i64).unwrap_or(0);
    let buckets = mine
        .get("comparison")
        .and_then(Value::as_array)
        .map(|a| a.len() as i64)
        .unwrap_or(0);
    let top_name = items
        .first()
        .map(display_name)
        .unwrap_or_else(|| "—".into());
    let info = ChartInfo {
        title: title.to_string(),
        subtitle: format!(
            "我的{label} {} {unit} · 活跃 {active} / {buckets} · 参与 {} 个群",
            fmt_num(total),
            rows.len()
        ),
        kpis: vec![
            (fmt_num(total), format!("我的{label}"), true),
            (rows.len().to_string(), "参与群数".into(), false),
            (top_name, "最活跃群".into(), false),
            (
                if rows.is_empty() {
                    "0".into()
                } else {
                    format!("{:.1}", total as f64 / rows.len() as f64)
                },
                "群均".into(),
                false,
            ),
        ],
        notes: Vec::new(),
    };
    BoardView {
        info,
        rows,
        unit: BarUnit::Count,
    }
}

/// 禁言榜（被禁言人 / 管理员；次数 / 实际时长 / 单次最长 / 标称时长）。
pub fn bans_board_view(
    title: &str,
    stats: &Value,
    metric: &str,
    label: &str,
    top_n: usize,
    self_uid: &str,
) -> BoardView {
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let bans = detail.get("bans").cloned().unwrap_or_else(|| json!({}));
    let operator = metric.contains("operator");
    let field = ban_field(metric);
    let key = if operator { "by_operator" } else { "by_member" };
    let duration = field != "times";
    let mut items = bans
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    items.retain(|r| val_of(r, field) > 0);
    items.sort_by_key(|a| std::cmp::Reverse(val_of(a, field)));
    let total: i64 = items.iter().map(|i| val_of(i, field)).sum();
    let max_val = items.first().map(|i| val_of(i, field)).unwrap_or(0);
    let rows: Vec<BarRow> = items
        .iter()
        .take(top_n)
        .enumerate()
        .map(|(i, r)| {
            let v = val_of(r, field);
            let times = r.get("times").and_then(Value::as_i64).unwrap_or(0);
            BarRow {
                rank: i + 1,
                name: display_name(r),
                avatar_url: r
                    .get("avatar")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                theme_color: None,
                value: v as f64,
                value_text: if duration {
                    fmt_duration(v)
                } else {
                    fmt_num(v)
                },
                detail: match field {
                    "times" => String::new(),
                    "longest" => format!("共 {times} 次"),
                    _ => format!("{times} 次"),
                },
                share: fmt_pct(v, total),
                is_me: !self_uid.is_empty()
                    && r.get("user_id").and_then(Value::as_str) == Some(self_uid),
                avatar_img: None,
            }
        })
        .collect();
    let notes = ban_notes(&bans, operator, field);
    let ongoing = bans.get("ongoing").and_then(Value::as_i64).unwrap_or(0);
    let cut_short = bans.get("cut_short").and_then(Value::as_i64).unwrap_or(0);
    let info = ChartInfo {
        title: title.to_string(),
        subtitle: format!(
            "{label} · 命中 {} 人 · 提前解除 {} 次 · 进行中 {} 次",
            items.len(),
            cut_short,
            ongoing
        ),
        kpis: vec![
            (items.len().to_string(), "上榜人数".into(), true),
            (
                if duration {
                    fmt_duration(total)
                } else {
                    fmt_num(total)
                },
                if duration {
                    "合计时长".into()
                } else {
                    "合计次数".into()
                },
                false,
            ),
            (
                if duration {
                    fmt_duration(max_val)
                } else {
                    fmt_num(max_val)
                },
                "最高".into(),
                false,
            ),
            (ongoing.to_string(), "仍在禁言".into(), false),
        ],
        notes,
    };
    let unit = match field {
        "times" => BarUnit::Count,
        "longest" => BarUnit::Record,
        _ => BarUnit::Duration,
    };
    BoardView { info, rows, unit }
}

pub async fn prepare_board_view(ctx: &PluginContext, cfg: &Value, view: &mut BoardView) {
    let avatars_on = cfg_bool(cfg, "chart_avatars", true);
    let slots: Vec<Option<String>> = if avatars_on {
        view.rows.iter().map(|r| r.avatar_url.clone()).collect()
    } else {
        vec![None; view.rows.len()]
    };
    let assets = if avatars_on {
        avatar::prepare(ctx, &slots).await
    } else {
        vec![None; view.rows.len()]
    };
    let default_avatar = Arc::new(create_default_avatar(avatar::AVATAR_SIZE));
    for (r, asset) in view.rows.iter_mut().zip(assets) {
        match asset {
            Some(asset) => {
                r.theme_color = Some(asset.theme);
                r.avatar_img = Some(asset.image);
            }
            None => {
                r.theme_color = None;
                r.avatar_img = Some(default_avatar.clone());
            }
        }
        r.avatar_url = None;
    }
}

/// 横条排行榜：直接调用 v1.167.0 原生直绘，输出 PNG（不经过卡片模块与浏览器截图）。
pub fn render_board_view(
    cfg: &Value,
    view: &BoardView,
) -> Result<CardArtifact, v167_bar::ChartError> {
    let font = cfg
        .get("chart_font_family")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let font_path = cfg
        .get("chart_font_path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let render_cfg = BarRenderConfig {
        font: crate::v167_bar::style::TextConfig {
            font_path,
            font_family: font,
        },
        grid: cfg_bool(cfg, "chart_grid", true),
        value_follows_bar: cfg_bool(cfg, "chart_value_follows_bar", true),
        avatars: cfg_bool(cfg, "chart_avatars", true),
    };
    let data: Vec<V167BarData> = view
        .rows
        .iter()
        .map(|r| {
            let label = if r.is_me && !r.name.starts_with('★') {
                format!("★ {}", r.name)
            } else {
                r.name.clone()
            };
            let theme_color = r
                .theme_color
                .map(|c| crate::v167_bar::style::rgb(c[0], c[1], c[2]))
                .unwrap_or(PRIMARY);
            V167BarData {
                label,
                value: r.value.round() as i64,
                avatar_img: r.avatar_img.clone(),
                theme_color,
                detail: if r.detail.trim().is_empty() {
                    None
                } else {
                    Some(r.detail.clone())
                },
            }
        })
        .collect();
    let png = v167_bar::render_bar_png(
        &render_cfg,
        &view.info.title,
        data,
        view.unit,
        &view.info.notes,
    )?;
    Ok(CardArtifact::Png {
        bytes: png.png,
        width: png.width,
        height: png.height,
    })
}

pub fn render_types_card(cfg: &Value, title: &str, stats: &Value) -> CardArtifact {
    let theme = theme_of(
        cfg.get("chart_style")
            .and_then(Value::as_str)
            .unwrap_or("v167"),
    );
    let font = cfg
        .get("chart_font_family")
        .and_then(Value::as_str)
        .unwrap_or("");
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    let types = detail.get("types").cloned().unwrap_or_else(|| json!({}));
    let get = |k: &str| types.get(k).and_then(Value::as_i64).unwrap_or(0);
    let mut arr: Vec<(&str, &str, i64)> = vec![
        ("text", "文本", get("text")),
        ("image", "图片", get("image")),
        ("voice", "语音", get("voice")),
        ("video", "视频", get("video")),
        ("anim_emoji", "动画表情", get("anim_emoji")),
        ("face", "表情", get("face")),
    ];
    arr.sort_by_key(|t| std::cmp::Reverse(t.2));
    let info = ChartInfo {
        title: format!("{title} · 消息类型"),
        subtitle: "文本 / 图片 / 语音 / 视频 / 动画表情 / 表情 构成".into(),
        kpis: vec![],
        notes: vec![],
    };
    let (html, height) = type_cards_html(&theme, &info, &arr, chart_width(cfg), font);
    CardArtifact::Html { html, height }
}

pub struct MineViewCtx<'a> {
    pub scope_label: &'a str,
    pub prev_label: &'a str,
}

pub struct TrendView {
    pub info: ChartInfo,
    pub labels: Vec<String>,
    pub series: Vec<Series>,
    pub cells: Vec<(String, String)>,
    pub delta: Option<String>,
    pub mine_series: bool,
}

/// V1 v1.167.0 的 HUES 语义色，走势多线与类型卡片共用。
const SERIES_PALETTE: [&str; 10] = [
    "#0a7a5a", "#1d5bbf", "#96560a", "#b02a37", "#6d4bad", "#0e7490", "#9a5a2c", "#4b5260",
    "#2f6f44", "#7a3e8f",
];

fn delta_note(prev: i64, total: i64, label: &str) -> Option<String> {
    if label.is_empty() {
        return None;
    }
    if prev <= 0 {
        return Some(if total > 0 {
            format!("{label} 新增")
        } else {
            format!("{label} 持平")
        });
    }
    let ratio = total as f64 / prev as f64;
    if ratio >= 10.0 {
        Some(format!("{label} ×{ratio:.0}"))
    } else if (ratio - 1.0).abs() < 0.005 {
        Some(format!("{label} 持平"))
    } else {
        Some(format!("{label} {:+.0}%", (ratio - 1.0) * 100.0))
    }
}

pub fn trend_view(
    title: &str,
    stats: &Value,
    metric: &str,
    metric_label: &str,
    all_groups: bool,
    mine: Option<MineViewCtx<'_>>,
) -> TrendView {
    let detail = stats.get("detail").cloned().unwrap_or_else(|| json!({}));
    if let Some(mctx) = mine {
        let m = detail.get("mine").cloned().unwrap_or_else(|| json!({}));
        let bucket = m.get("bucket").and_then(Value::as_str).unwrap_or("day");
        let span_word = match bucket {
            "hour" => "小时",
            "month" => "个月",
            _ => "天",
        };
        let comparison = m
            .get("comparison")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let labels: Vec<String> = comparison
            .iter()
            .map(|p| {
                p.get("day")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        let mine_vals: Vec<f64> = comparison
            .iter()
            .map(|p| p.get("mine").and_then(Value::as_i64).unwrap_or(0) as f64)
            .collect();
        let group_vals: Vec<f64> = comparison
            .iter()
            .map(|p| p.get("group").and_then(Value::as_i64).unwrap_or(0) as f64)
            .collect();
        let mut series: Vec<Series> = Vec::new();
        if metric == "types" {
            let ts = m
                .get("type_series")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for (key, name) in [
                ("text", "文本"),
                ("image", "图片"),
                ("voice", "语音"),
                ("video", "视频"),
                ("anim_emoji", "动画表情"),
                ("face", "表情"),
            ] {
                let vals: Vec<f64> = ts
                    .iter()
                    .map(|p| p.get(key).and_then(Value::as_i64).unwrap_or(0) as f64)
                    .collect();
                if vals.iter().any(|v| *v > 0.0) {
                    series.push(Series {
                        name: name.into(),
                        values: vals,
                        color: type_color(key),
                        axis: "left",
                    });
                }
            }
        } else {
            let group_compare =
                mctx.scope_label == "本群我的" && group_vals.iter().any(|v| *v > 0.0);
            series.push(Series {
                name: if group_compare {
                    "我".into()
                } else {
                    metric_label.into()
                },
                values: mine_vals.clone(),
                color: SERIES_PALETTE[0].into(),
                axis: "left",
            });
            if group_compare {
                series.push(Series {
                    name: "本群".into(),
                    values: group_vals.clone(),
                    color: "#757684".into(),
                    axis: "right",
                });
            }
        }
        let unit = metric_unit(if metric == "types" { "count" } else { metric });
        let value = if metric == "types" {
            m.get("count").and_then(Value::as_i64).unwrap_or(0)
        } else {
            m.get("metric_value")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| m.get("count").and_then(Value::as_i64).unwrap_or(0))
        };
        let active = m.get("active_days").and_then(Value::as_i64).unwrap_or(0);
        let peak = m.get("peak_count").and_then(Value::as_i64).unwrap_or(0);
        let peak_label = m.get("peak_label").and_then(Value::as_str).unwrap_or("");
        let rank = m.get("rank").and_then(Value::as_i64).unwrap_or(0);
        let people = m.get("people").and_then(Value::as_i64).unwrap_or(0);
        let share = m.get("share").and_then(Value::as_f64).unwrap_or(0.0);
        let prev = m.get("prev_total").and_then(Value::as_i64).unwrap_or(0);
        let guilds = m
            .get("guilds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let scope_cell = if mctx.scope_label == "本群我的" {
            (
                if rank > 0 {
                    format!("第 {rank} / {people}")
                } else {
                    "—".into()
                },
                if rank > 0 {
                    format!("本群排名 · 占 {share:.1}%")
                } else {
                    "本群排名".into()
                },
            )
        } else {
            let top = guilds.first().map(display_name).unwrap_or_default();
            (
                format!("{} 个群", guilds.len()),
                if top.is_empty() {
                    "群覆盖".into()
                } else {
                    format!("群覆盖 · 最多 {top}")
                },
            )
        };
        let cells = vec![
            (
                format!("{} {unit}", fmt_num(value)),
                if metric == "types" {
                    "合计发言".into()
                } else {
                    "合计".into()
                },
            ),
            (
                format!("{active} / {} {span_word}", labels.len()),
                "活跃".into(),
            ),
            (
                format!("{} {unit}", fmt_num(peak)),
                if peak_label.is_empty() {
                    "高峰".into()
                } else {
                    format!("高峰 {peak_label}")
                },
            ),
            scope_cell,
        ];
        let delta = delta_note(prev, value, mctx.prev_label);
        let scope_text = if mctx.scope_label == "本群我的" {
            "本群".to_string()
        } else {
            format!("跨群 · {} 个群", guilds.len())
        };
        let group_total: i64 = if metric == "types" {
            group_vals.iter().map(|v| *v as i64).sum()
        } else {
            m.get("total").and_then(Value::as_i64).unwrap_or(0)
        };
        let subtitle = if mctx.scope_label == "本群我的" {
            format!(
                "我的占比 {share:.1}% · 本群总量 {} {unit}",
                fmt_num(group_total)
            )
        } else {
            format!(
                "{scope_text} · 共 {} {span_word} · 合计 {} {unit}",
                labels.len(),
                fmt_num(value)
            )
        };
        let _ = title;
        return TrendView {
            info: ChartInfo {
                title: title.to_string(),
                subtitle,
                kpis: vec![],
                notes: vec![],
            },
            labels,
            series,
            cells,
            delta,
            mine_series: metric != "types",
        };
    }

    let trend = detail
        .get("trend")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let labels: Vec<String> = trend
        .iter()
        .map(|p| {
            p.get("day")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let mut series: Vec<Series> = Vec::new();
    if all_groups && metric == "count" {
        let guilds = detail
            .get("guilds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let guild_trend = detail
            .get("guild_trend")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut by_gid: HashMap<String, HashMap<String, i64>> = HashMap::new();
        for row in &guild_trend {
            let gid = row
                .get("group_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let day = row
                .get("day")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let c = row.get("count").and_then(Value::as_i64).unwrap_or(0);
            by_gid.entry(gid).or_default().insert(day, c);
        }
        for (i, g) in guilds.iter().take(10).enumerate() {
            let gid = g.get("group_id").and_then(Value::as_str).unwrap_or("");
            let vals: Vec<f64> = labels
                .iter()
                .map(|d| by_gid.get(gid).and_then(|m| m.get(d)).copied().unwrap_or(0) as f64)
                .collect();
            if vals.iter().any(|v| *v > 0.0) {
                series.push(Series {
                    name: display_name(g),
                    values: vals,
                    color: SERIES_PALETTE[i % SERIES_PALETTE.len()].into(),
                    axis: "left",
                });
            }
        }
    } else if metric == "types" {
        let tt = detail
            .get("trend_types")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for (key, name) in [
            ("text", "文本"),
            ("image", "图片"),
            ("voice", "语音"),
            ("video", "视频"),
            ("anim_emoji", "动画表情"),
            ("face", "表情"),
        ] {
            let vals: Vec<f64> = tt
                .iter()
                .map(|p| p.get(key).and_then(Value::as_i64).unwrap_or(0) as f64)
                .collect();
            if vals.iter().any(|v| *v > 0.0) {
                series.push(Series {
                    name: name.into(),
                    values: vals,
                    color: type_color(key),
                    axis: "left",
                });
            }
        }
    } else {
        let vals: Vec<f64> = trend.iter().map(|p| trend_val(p, metric) as f64).collect();
        series.push(Series {
            name: if metric == "count" {
                "消息量".into()
            } else {
                metric_label.into()
            },
            values: vals,
            color: SERIES_PALETTE[0].into(),
            axis: "left",
        });
    }
    let (sum, peak): (i64, i64) = if all_groups || metric == "types" {
        let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
        let peak = (0..labels.len())
            .map(|i| {
                series
                    .iter()
                    .filter(|s| s.axis == "left")
                    .filter_map(|s| s.values.get(i))
                    .sum::<f64>() as i64
            })
            .max()
            .unwrap_or(0);
        (total, peak)
    } else {
        let vals: Vec<f64> = series
            .iter()
            .flat_map(|s| s.values.iter().copied())
            .collect();
        let sum: i64 = vals.iter().map(|v| *v as i64).sum();
        let sum = if metric == "count" {
            stats.get("total").and_then(Value::as_i64).unwrap_or(sum)
        } else {
            sum
        };
        let peak = vals.iter().copied().fold(0.0_f64, f64::max) as i64;
        (sum, peak)
    };
    let avg = if labels.is_empty() {
        "0".into()
    } else {
        format!("{:.1}", sum as f64 / labels.len() as f64)
    };
    let subtitle = if all_groups {
        format!(
            "{} 个采样点 · Top {} 群 · 峰值 {} 条 · 合计 {}",
            labels.len(),
            series.len(),
            fmt_num(peak),
            fmt_num(sum)
        )
    } else {
        format!(
            "{} 个采样点 · 峰值 {} · 合计 {}",
            labels.len(),
            fmt_num(peak),
            fmt_num(sum)
        )
    };
    TrendView {
        info: ChartInfo {
            title: title.to_string(),
            subtitle,
            kpis: vec![
                (fmt_num(sum), format!("{metric_label}合计"), true),
                (fmt_num(peak), "峰值".into(), false),
                (format!("{} 点", labels.len()), "采样粒度".into(), false),
                (avg, "均值".into(), false),
            ],
            notes: vec![],
        },
        labels,
        series,
        cells: vec![],
        delta: None,
        mine_series: false,
    }
}

pub fn render_trend_view(cfg: &Value, view: &TrendView) -> CardArtifact {
    let theme = theme_of(
        cfg.get("chart_style")
            .and_then(Value::as_str)
            .unwrap_or("v167"),
    );
    let font = cfg
        .get("chart_font_family")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut series = view.series.clone();
    if view.mine_series {
        if let Some(s) = series.get_mut(0) {
            s.color = theme.accent.to_string();
        }
        if let Some(s) = series.get_mut(1) {
            s.color = theme.mint.to_string();
        }
    }
    let height = if view.cells.is_empty() { 610 } else { 670 };
    let note = if view.mine_series
        || view.cells.len() == 4 && !view.labels.is_empty() && view.delta.is_some()
    {
        "北京时间自然日对齐 · 独立刻度双轴"
    } else {
        "北京时间自然日聚合 · 独立刻度双轴"
    };
    let (html, height) = line_chart_html(
        &theme,
        &view.info,
        &view.labels,
        &series,
        &view.cells,
        view.delta.as_deref(),
        chart_width(cfg),
        height,
        font,
        note,
    );
    CardArtifact::Html { html, height }
}

pub fn render_wordcloud_card(
    cfg: &Value,
    title: &str,
    words: &[(String, i64)],
    source_note: &str,
) -> Option<CardArtifact> {
    if words.is_empty() {
        return None;
    }
    let theme = theme_of(
        cfg.get("chart_style")
            .and_then(Value::as_str)
            .unwrap_or("v167"),
    );
    let font = cfg
        .get("chart_font_family")
        .and_then(Value::as_str)
        .unwrap_or("");
    let top: Vec<String> = words.iter().take(5).map(|(w, _)| w.clone()).collect();
    let subtitle = format!(
        "{} 个热词 · 高频：{}",
        words.len(),
        if top.is_empty() {
            "—".into()
        } else {
            top.join("、")
        }
    );
    let (html, height) = wordcloud_html(
        &theme,
        &format!("{title} · 热词"),
        &subtitle,
        words,
        chart_width(cfg),
        font,
        source_note,
    );
    Some(CardArtifact::Html { html, height })
}

/// 词云语料：优先调用词云插件的 jieba 分词服务，不可用时回退内置二元词频。
pub async fn wordcloud_words(
    ctx: &PluginContext,
    group_id: Option<&str>,
    since: i64,
    until: i64,
    max_words: usize,
) -> (Vec<(String, i64)>, String) {
    let now = crate::now_secs();
    let until = if until <= 0 { now + 1 } else { until };
    let service_params = json!({
        "since": since,
        "until": until,
        "limit": 20000,
        "max_words": max_words.clamp(10, 80),
        "group_id": group_id,
    });
    if let Ok(v) = ctx
        .service_call_with_timeout(
            "wordcloud.tokens",
            "extract",
            service_params.clone(),
            15_000,
        )
        .await
    {
        let words: Vec<(String, i64)> = v
            .get("words")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|w| {
                        if let Some(pair) = w.as_array() {
                            let text = pair.first()?.as_str()?.to_string();
                            let count = pair.get(1)?.as_i64()?;
                            Some((text, count))
                        } else {
                            let text = w.get("word")?.as_str()?.to_string();
                            let count = w.get("count")?.as_i64()?;
                            Some((text, count))
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !words.is_empty() {
            return (words, "jieba 分词 · 停用词过滤".into());
        }
    }
    let mut params = json!({"since": since, "until": until, "limit": 12000});
    if let Some(g) = group_id.filter(|g| !g.is_empty()) {
        params["group_id"] = json!(g);
    }
    let texts: Vec<String> = match ctx.text_corpus(params).await {
        Ok(corpus) => corpus
            .get("texts")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    (top_words(&texts, max_words.min(36)), "内置二元词频".into())
}

const CARD_TIMEOUT_MS: u64 = 24_000;
const CARD_MAX_HTML: usize = 470 * 1024;
const CARD_CACHE_KEEP: usize = 48;
const CARD_MAX_BYTES: usize = 9 * 1024 * 1024;

fn html_hash(html: &str) -> String {
    // 两路 FNV-1a 64 位 + 长度，足够区分卡片内容且零依赖。
    let mut a: u64 = 1469598103934665603;
    let mut b: u64 = 0x9e3779b97f4a7c15;
    for (i, byte) in html.as_bytes().iter().enumerate() {
        a ^= *byte as u64;
        a = a.wrapping_mul(1099511628211);
        b ^= (*byte as u64).wrapping_add(i as u64);
        b = b.wrapping_mul(0x100000001b3);
    }
    format!("{a:016x}{:08x}", (b >> 32) as u32 ^ html.len() as u32)
}

/// 去掉超出宿主 512 KiB HTML 上限的头像 data URI（优先保留头部名次）。
fn shrink_data_images(mut html: String) -> String {
    while html.len() > CARD_MAX_HTML {
        let Some(start) = html.rfind("<img src='data:") else {
            break;
        };
        let Some(end_rel) = html[start..].find("/>") else {
            break;
        };
        html.replace_range(start..start + end_rel + 2, "");
    }
    html
}

fn prune_card_cache(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.starts_with("stats-")
        })
        .filter_map(|e| {
            e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| (t, e.path()))
        })
        .collect();
    if files.len() <= CARD_CACHE_KEEP {
        return;
    }
    files.sort_by_key(|(t, _)| *t);
    let remove = files.len() - CARD_CACHE_KEEP;
    for (_, path) in files.into_iter().take(remove) {
        let _ = std::fs::remove_file(path);
    }
}

fn card_file_valid(path: &std::path::Path, png: bool) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    if bytes.len() < 200 {
        return false;
    }
    if png {
        bytes.starts_with(&[0x89, b'P', b'N', b'G'])
    } else {
        bytes.starts_with(&[0xff, 0xd8])
    }
}

/// 用宿主 CDP 整页截图（按内容实际高度、支持大尺寸）落盘到目标路径。
async fn render_card_to(
    ctx: &PluginContext,
    html: &str,
    width: u32,
    scale: f64,
    format: &str,
    quality: u8,
    dest_rel: &str,
) -> Result<usize, String> {
    let resp = ctx
        .screenshot_html_full(
            html,
            width,
            1,
            60_000,
            scale,
            format,
            quality,
            dest_rel,
            CARD_TIMEOUT_MS,
        )
        .await
        .map_err(|e| format!("{}: {}", e.code, e.message))?;
    if resp.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("截图服务未返回成功".into());
    }
    if resp
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err("卡片超出最大高度".into());
    }
    let raw = resp
        .get("raw_path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if raw.is_empty() || !acumen_proto::safe_relative_path(&raw) {
        return Err("截图服务返回了非法缓存路径".into());
    }
    let base = ctx.data_dir();
    let src = base.join(&raw);
    let bytes = std::fs::read(&src).map_err(|e| format!("读取卡片失败：{e}"))?;
    let _ = std::fs::remove_file(&src);
    if bytes.len() < 200 {
        return Err("截图结果为空".into());
    }
    let dest = base.join(dest_rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建卡片目录失败：{e}"))?;
    }
    let tmp = dest.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, &bytes).map_err(|e| format!("写入卡片失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("保存卡片失败：{e}")
    })?;
    Ok(bytes.len())
}

async fn send_card(
    ctx: &PluginContext,
    target: &Target,
    cfg: &Value,
    html: &str,
    height: u32,
    _rel: &str,
    op: &str,
) -> bool {
    let width = chart_width(cfg);
    let html = if html.len() > CARD_MAX_HTML {
        shrink_data_images(html.to_string())
    } else {
        html.to_string()
    };
    if html.len() > CARD_MAX_HTML {
        ctx.log(
            "error",
            &format!(
                "{op}: 卡片 HTML {} B 超过宿主 512 KiB 上限，无法出图",
                html.len()
            ),
        );
        return false;
    }
    let prefer_jpeg = height > 3_400;
    let key = html_hash(&format!("v2|{width}|{html}"));
    let cache_dir = ctx.data_dir().join("out/cards");
    let _ = std::fs::create_dir_all(&cache_dir);
    let (dest_rel, mime, filename) = if prefer_jpeg {
        (
            format!("out/cards/stats-{key}.jpg"),
            "image/jpeg",
            "统计报告.jpg",
        )
    } else {
        (
            format!("out/cards/stats-{key}.png"),
            "image/png",
            "统计报告.png",
        )
    };
    let dest = ctx.data_dir().join(&dest_rel);
    if !card_file_valid(&dest, !prefer_jpeg) {
        let attempts: [(&str, f64, u8); 3] = if prefer_jpeg {
            [("jpeg", 2.0, 92), ("jpeg", 1.5, 88), ("png", 1.5, 96)]
        } else {
            [("png", 2.0, 96), ("jpeg", 2.0, 92), ("png", 1.5, 96)]
        };
        let mut rendered = false;
        let mut last_err = String::new();
        for (idx, (fmt, scale, quality)) in attempts.iter().enumerate() {
            match render_card_to(ctx, &html, width, *scale, fmt, *quality, &dest_rel).await {
                Ok(bytes) if bytes <= CARD_MAX_BYTES => {
                    rendered = true;
                    ctx.log(
                        "info",
                        &format!(
                            "{op}: 卡片已渲染 {width}px×{scale}x {fmt} {bytes}B (try {})",
                            idx + 1
                        ),
                    );
                    break;
                }
                Ok(bytes) => {
                    last_err = format!("输出过大 {bytes}B");
                    let _ = std::fs::remove_file(&dest);
                }
                Err(error) => {
                    last_err = error;
                }
            }
        }
        if !rendered {
            ctx.log(
                "warn",
                &format!(
                    "{op}: 卡片截图失败，回退文本：{}",
                    last_err.chars().take(200).collect::<String>()
                ),
            );
            return false;
        }
        prune_card_cache(&cache_dir);
    } else {
        // 命中缓存也更新 mtime，避免被 LRU 清理。
        let _ = std::fs::OpenOptions::new().append(true).open(&dest);
    }
    match ctx
        .send_file_explicit(target, &dest_rel, filename, mime, true, None, op)
        .await
    {
        Ok(_) => true,
        Err(error) => {
            ctx.log(
                "warn",
                &format!(
                    "{op}: 卡片发送失败（已生成图片）：{}: {}",
                    error.code, error.message
                ),
            );
            false
        }
    }
}

fn bytes_hash(bytes: &[u8]) -> String {
    let mut a: u64 = 0xcbf29ce484222325;
    let mut b: u64 = 0x9e3779b97f4a7c15;
    for (i, byte) in bytes.iter().enumerate() {
        a ^= *byte as u64;
        a = a.wrapping_mul(1099511628211);
        b ^= (*byte as u64).wrapping_add(i as u64);
        b = b.wrapping_mul(0x100000001b3);
    }
    format!("{a:016x}{:08x}", (b >> 32) as u32 ^ bytes.len() as u32)
}

/// 发送原生直绘 PNG：直接落盘到内容寻址缓存并走 send_file，不经过宿主截图。
async fn send_png_card(
    ctx: &PluginContext,
    target: &Target,
    bytes: &[u8],
    width: u32,
    height: u32,
    op: &str,
) -> bool {
    if bytes.len() > CARD_MAX_BYTES {
        ctx.log(
            "error",
            &format!(
                "{op}: 原生横条榜 PNG {} B 超过 {} B 上限",
                bytes.len(),
                CARD_MAX_BYTES
            ),
        );
        return false;
    }
    let key = format!("v167-{}x{}-{}", width, height, bytes_hash(bytes));
    let cache_dir = ctx.data_dir().join("out/cards");
    let _ = std::fs::create_dir_all(&cache_dir);
    let dest_rel = format!("out/cards/stats-{key}.png");
    let dest = ctx.data_dir().join(&dest_rel);
    if card_file_valid(&dest, true) {
        let _ = std::fs::OpenOptions::new().append(true).open(&dest);
    } else {
        let tmp = dest.with_extension(format!("tmp{}", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, bytes) {
            ctx.log("warn", &format!("{op}: 写入原生横条榜失败：{e}"));
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if let Err(e) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_file(&tmp);
            ctx.log("warn", &format!("{op}: 保存原生横条榜失败：{e}"));
            return false;
        }
        prune_card_cache(&cache_dir);
        ctx.log(
            "info",
            &format!(
                "{op}: V1 横条榜原生直绘 {width}×{height} PNG {}B",
                bytes.len()
            ),
        );
    }
    match ctx
        .send_file_explicit(
            target,
            &dest_rel,
            "统计报告.png",
            "image/png",
            true,
            None,
            op,
        )
        .await
    {
        Ok(_) => true,
        Err(error) => {
            ctx.log(
                "warn",
                &format!(
                    "{op}: 横条榜发送失败（已生成图片）：{}: {}",
                    error.code, error.message
                ),
            );
            false
        }
    }
}

pub async fn send_card_artifact(
    ctx: &PluginContext,
    target: &Target,
    cfg: &Value,
    card: &CardArtifact,
    rel: &str,
    op: &str,
) -> bool {
    match card {
        CardArtifact::Html { html, height } => {
            send_card(ctx, target, cfg, html, *height, rel, op).await
        }
        CardArtifact::Png {
            bytes,
            width,
            height,
        } => send_png_card(ctx, target, bytes, *width, *height, op).await,
    }
}

pub struct PushInput<'a> {
    pub ctx: &'a PluginContext,
    pub cfg: &'a Value,
    pub target: &'a Target,
    pub text: &'a str,
    pub title: &'a str,
    pub stats: &'a Value,
    pub kind: &'a str,
    pub limit: usize,
    pub include_days: bool,
    pub slot_key: &'a str,
    pub target_group: Option<&'a str>,
}

fn push_intro(kind: &str, title: &str, total: i64, active: i64) -> String {
    let body = format!("共 {} 条消息，{} 位群友活跃", fmt_num(total), active);
    match kind {
        "morning_recap" => format!("早安，{title}\n{body}"),
        "noon_brief" => format!("中午好，{title}\n{body}"),
        "daily_push" => format!("{title}\n今日{body}"),
        "weekly_recap" => format!("新一周开工，{title}\n{body}"),
        "monthly_recap" => format!("月度回顾，{title}\n{body}"),
        _ => format!("{title}\n{body}"),
    }
}

/// 返回 true 表示至少发出一张卡片图（出图成功不补等价文字）。
pub async fn deliver_push(input: PushInput<'_>) -> Result<bool, ProtoError> {
    let PushInput {
        ctx,
        cfg,
        target,
        text,
        title,
        stats,
        kind,
        limit,
        include_days,
        slot_key,
        target_group,
    } = input;
    let key = hash_hex(slot_key);
    if !cfg_bool(cfg, "chart_enabled", true) || cfg_bool(cfg, "push_text_only", false) {
        ctx.send_to_explicit(target, text, None, &format!("stats-text-{key}"))
            .await?;
        return Ok(false);
    }
    let mut cards: Vec<CardArtifact> = Vec::new();
    let mut view = users_board_view(title, stats, "count", "发言", limit, "");
    prepare_board_view(ctx, cfg, &mut view).await;
    match render_board_view(cfg, &view) {
        Ok(card) => cards.push(card),
        Err(error) => ctx.log("warn", &format!("stats push board render failed: {error}")),
    }
    let hourly = matches!(
        kind,
        "morning_recap" | "noon_brief" | "daily_push" | "daily_report" | "daily"
    );
    if cfg_bool(cfg, "push_trend_chart", true) && (include_days || hourly) {
        let trend = trend_view(title, stats, "count", "发言", false, None);
        if !trend.labels.is_empty() {
            cards.push(render_trend_view(cfg, &trend));
        }
    }
    if cfg_bool(cfg, "push_type_chart", true) && include_days {
        cards.push(render_types_card(cfg, title, stats));
    }
    if cfg_bool(cfg, "push_wordcloud", true) && (include_days || kind == "daily_push") {
        let since = stats.get("since").and_then(Value::as_i64).unwrap_or(0);
        let until = stats.get("before").and_then(Value::as_i64).unwrap_or(0);
        let (words, source) = wordcloud_words(ctx, target_group, since, until, 42).await;
        if let Some(card) = render_wordcloud_card(cfg, title, &words, &source) {
            cards.push(card);
        }
    }
    if cfg_bool(cfg, "push_text_enabled", false) {
        let summary = stats
            .pointer("/detail/summary")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let total = stats.get("total").and_then(Value::as_i64).unwrap_or(0);
        let active = summary
            .get("active_users")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let intro = push_intro(kind, title, total, active);
        ctx.send_to_explicit(target, &intro, None, &format!("stats-intro-{key}"))
            .await?;
    }
    let mut sent_any = false;
    for (i, card) in cards.iter().enumerate() {
        let rel = format!("cache/push-{key}-{i}.png");
        let op = format!("stats-img-{key}-{i}");
        let _ = now_ms_u64();
        if send_card_artifact(ctx, target, cfg, card, &rel, &op).await {
            sent_any = true;
        } else {
            break;
        }
    }
    if sent_any {
        return Ok(true);
    }
    ctx.send_to_explicit(target, text, None, &format!("stats-text-{key}"))
        .await?;
    Ok(false)
}

#[cfg(test)]
mod render_tests {
    use super::*;

    #[test]
    fn shrink_data_images_stays_within_host_budget() {
        let payload = "A".repeat(600);
        let img = format!("<img src='data:image/jpeg;base64,{payload}' alt=''/>");
        let mut html = String::from("<div>");
        for _ in 0..800 {
            html.push_str(&img);
        }
        html.push_str("</div>");
        assert!(html.len() > CARD_MAX_HTML);
        let shrunk = shrink_data_images(html);
        assert!(shrunk.len() <= CARD_MAX_HTML);
        assert!(shrunk.starts_with("<div><img"), "应保留头部高名次头像");
        let kept = shrunk.matches("<img src='data:").count();
        assert!(
            kept > 0 && kept < 800,
            "应按预算裁掉尾部头像，保留 {kept} 个"
        );
    }

    #[test]
    fn chart_width_defaults_and_clamps_without_legacy_aliases() {
        assert_eq!(chart_width(&json!({})), 480);
        assert_eq!(chart_width(&json!({"chart_width": 640})), 640);
        assert_eq!(chart_width(&json!({"chart_width": 760})), 760);
        assert_eq!(chart_width(&json!({"chart_width": 960})), 960);
        assert_eq!(chart_width(&json!({"chart_width": 300})), 420);
        assert_eq!(chart_width(&json!({"chart_width": 2000})), 960);
    }

    #[test]
    fn html_hash_is_stable_and_sensitive() {
        let a = html_hash("v2|480|<p>本群 今日</p>");
        let b = html_hash("v2|480|<p>本群 今日</p>");
        let c = html_hash("v2|480|<p>本群 昨日</p>");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.len(), 24);
    }
}
