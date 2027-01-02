//! 知微 AI 资讯 · Lumen Folio 2030「资讯刊本」原生直绘。
//!
//! 与 OAI 回复卡片共享同一套 `acumen-cards::folio` 设计系统（晨纸/夜墨、翡翠信号、
//! 朱砂印、右下微切角、宋体刊头），并把「对话即刊本」扩展为「资讯即报刊」：
//! - 刊头 Masthead + 宋体刊名 Hero + 栏目卷号 Section + 条目 Row + 来源 strip 页脚；
//! - 全场景原生出图（速报/搜索/日报周报月报/热点榜/事件详情/榜单/型号/厂商/额度重置/
//!   Token 羊毛/研究月报），不启动浏览器、不依赖宿主 screenshot 服务；
//! - 每页出图前跑排版零容忍审计（越界 / 重叠 / 字号下限 / 栏宽）；
//! - 同一排版 IR 投影 HTML 镜像，供离屏验收与设计舞台复用；
//! - 出图失败/超高返回错误，由调用方回退纯文本/合并转发。

#![allow(clippy::too_many_arguments)]

use acumen_cards::folio::kit::{Doc, GaugeStat, TextStyle, callout};
use acumen_cards::folio::mirror::{MirrorOpts, page_html};
use acumen_cards::folio::paint::{Op, OpKind, Page, ShapeOp, StrokeStyle, Tag};
use acumen_cards::folio::text::{self, Align};
use acumen_cards::folio::tokens::{self as tok, Palette, Rgba, Role, Theme, ToneRole, fs, r};
use acumen_cards::folio::{Violation, audit_page, fonts, render_png};
use acumen_proto::ProtoError;
use acumen_sdk::{EventEnvelope, PluginContext, Target};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::aihot::{self, HotTopicView, Item, Report, ResetEventView, StoryView};
use crate::board::{BoardTable, ModelDetail, ProviderDetail};
use crate::cfg::{self, card_max_items, card_scale, cfg_bool, cfg_u64, summary_max_chars};
use crate::freetokens::FreeTokensDoc;

const CARD_MAX_HEIGHT: f32 = 18_000.0;
const PIXEL_BUDGET: f64 = 29_000_000.0;
/// 设计系统版本：参与缓存键/验收签名。
pub const DESIGN_VERSION: &str = "news-folio-2030.3";

static SEQ: AtomicU64 = AtomicU64::new(1);

// ===================== 基础工具 =====================

fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

fn is_night(cfg: &Value) -> bool {
    use chrono::Timelike;
    match cfg
        .get("card_theme")
        .and_then(Value::as_str)
        .unwrap_or("auto")
    {
        "light" => false,
        "dark" => true,
        _ => !(7..19).contains(&beijing_now().hour()),
    }
}

/// 是否可以把标点当作一个句子的结束。
///
/// ASCII 的句点同时承担小数点、版本号和域名分隔符。旧实现只看字符本身，
/// 因而会把 `1.8` 误判为句尾，速报摘要就会稳定地停在「模型为 1.」。
fn is_sentence_end(chars: &[char], index: usize) -> bool {
    let Some(&ch) = chars.get(index) else {
        return false;
    };
    if matches!(ch, '。' | '！' | '？' | '!' | '?') {
        return true;
    }
    if ch != '.' {
        return false;
    }
    let prev = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
    let next = chars.get(index + 1).copied();
    // 数字小数、版本号与常见的拉丁标识符/域名都不能在这里断句。
    if prev.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit()) {
        return false;
    }
    if prev.is_some_and(|c| c.is_ascii_alphanumeric())
        && next.is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return false;
    }
    true
}

fn clip_text(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = cleaned.chars().collect();
    if max_chars == 0 || chars.is_empty() {
        return String::new();
    }
    if chars.len() <= max_chars {
        return cleaned;
    }
    if max_chars == 1 {
        return "…".into();
    }
    let limit = max_chars.min(chars.len());
    // 早于 83% 的句号会让信息密度明显下降。速报允许在接近上限处收束，
    // 其余情况保留到字符预算并用省略号提示还有后续内容。
    let min = (limit * 83 / 100).min(limit.saturating_sub(1));
    // 优先在可视范围内收束到完整句子。`is_sentence_end` 会跳过 1.8 / v2.0。
    for i in (min..limit).rev() {
        if is_sentence_end(&chars, i) {
            return chars[..=i].iter().collect();
        }
    }
    // 句子稍微超过上限时，最多向后取一个完整的中文句子，避免截断在标点前。
    let upper = ((limit as f64 * 1.35) as usize).min(chars.len().saturating_sub(1));
    for i in limit..upper {
        if matches!(chars[i], '。' | '！' | '？') {
            return chars[..=i].iter().collect();
        }
    }
    for i in (min..limit).rev() {
        if matches!(chars[i], '，' | ',' | '；' | ';') {
            let mut s: String = chars[..i].iter().collect();
            s.push('…');
            return s;
        }
    }
    let mut s: String = chars[..limit.saturating_sub(1)].iter().collect();
    s.push('…');
    s
}

fn tone_of(name: &str) -> ToneRole {
    match name {
        "success" => ToneRole::Success,
        "warn" => ToneRole::Warn,
        "danger" => ToneRole::Danger,
        "info" => ToneRole::Info,
        "neutral" => ToneRole::Neutral,
        _ => ToneRole::Accent,
    }
}

// ===================== 版式骨架 =====================

struct Shell<'a> {
    doc: Doc<'a>,
    y: f32,
    sec: usize,
    display: Role,
}

impl<'a> Shell<'a> {
    fn new(book: &'a text::FontBook, pal: Palette, display: Role) -> Self {
        Self {
            doc: Doc::new(book, pal).with_display(display),
            y: tok::SHOT_PAD + tok::PAD_TOP,
            sec: 0,
            display,
        }
    }
    fn pal(&self) -> Palette {
        self.doc.pal
    }
}

#[allow(dead_code)]
pub struct CardHead<'a> {
    pub kicker_zh: &'a str,
    pub kicker_en: &'a str,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub badge: &'a str,
    pub hint: &'a str,
    pub src_label: &'a str,
}

fn draw_masthead(sh: &mut Shell, kicker_zh: &str, badge: &str) {
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    let y = sh.y;
    // 顶栏品牌锁定位：与 WebUI 站点图标同源的品牌磁贴 + 知微刊名 + 发丝竖线 + 语境标签
    acumen_cards::folio::kit::masthead_brand(&mut sh.doc, cx, y, kicker_zh);
    // 右侧：页序胶囊 + 时间戳胶囊
    let stamp = beijing_now().format("%m-%d %H:%M").to_string();
    let st = TextStyle::new(Role::Mono, 11.5, 600, pal.ink_muted);
    let sw = sh.doc.measure_style(&st, &stamp);
    let spw = sw + 20.0;
    let sx = cx + cw - spw;
    sh.doc.panel(
        Tag::Chrome,
        sx,
        y + 2.0,
        spw,
        24.0,
        [r::FULL; 4],
        pal.well,
        pal.hairline,
    );
    sh.doc
        .text_baseline(Tag::Chrome, sx + 10.0, y + 18.0, &stamp, &st, "stamp", 0);
    if !badge.is_empty() {
        let bst = TextStyle::new(Role::Mono, 11.5, 700, pal.accent_strong);
        let bw = sh.doc.measure_style(&bst, badge);
        let bpw = bw + 18.0;
        let bx = sx - bpw - 6.0;
        let bg = if pal.is_dark {
            pal.accent_soft
        } else {
            pal.accent_soft
        };
        sh.doc.panel(
            Tag::Chrome,
            bx,
            y + 2.0,
            bpw,
            24.0,
            [r::FULL; 4],
            bg,
            pal.accent_line,
        );
        sh.doc.text_baseline(
            Tag::Chrome,
            bx + 9.0,
            y + 18.0,
            badge,
            &bst,
            "page-badge",
            0,
        );
    }
}

fn draw_hero(sh: &mut Shell, title: &str, subtitle: &str) {
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    let title = title.trim();
    if title.is_empty() && subtitle.trim().is_empty() {
        return;
    }
    sh.y += 14.0;
    if !title.is_empty() {
        let count = title.chars().count();
        let size = if count > 17 {
            fs::HERO_TINY
        } else if count > 10 {
            fs::HERO_LONG
        } else {
            fs::HERO
        };
        let lh = size * tok::lh::HERO;
        let st = TextStyle::new(sh.display, size, 900, pal.ink).ls(-0.012);
        let lines = sh.doc.layout(&[st.to_span(title)], cw, lh, Align::Left);
        let h = lines.len() as f32 * lh;
        sh.doc.emit_lines(
            &lines,
            cx,
            sh.y,
            Tag::Hero,
            "hero-title",
            pal.accent_soft,
            1,
        );
        sh.y += h;
    }
    if !subtitle.trim().is_empty() {
        sh.y += 5.0;
        let st = TextStyle::new(Role::Sans, fs::SUB, 500, pal.ink_muted);
        let lines = sh
            .doc
            .layout(&[st.to_span(subtitle.trim())], cw, 21.0, Align::Left);
        let h = lines.len() as f32 * 21.0;
        sh.doc
            .emit_lines(&lines, cx, sh.y, Tag::Hero, "hero-sub", pal.accent_soft, 1);
        sh.y += h;
    }
}

fn draw_footer(sh: &mut Shell, hint: &str, src_label: &str) {
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    let seal = 20.0;
    let rule_y = sh.y + 14.0;
    sh.doc
        .hline(Tag::Footer, cx, cx + cw, rule_y, pal.hairline_soft);
    let row_top = rule_y + 11.0;
    let baseline = row_top + 13.0;
    // 左：来源 strip（翡翠圆点 + 来源）
    sh.doc.shape(
        Tag::Footer,
        ShapeOp::round(cx, row_top + 6.0, 6.0, 6.0, 3.0, pal.accent),
    );
    let src_st = TextStyle::new(Role::Mono, 11.5, 600, pal.ink_faint);
    let sx = cx + 12.0;
    let src_max = cw - seal - 12.0 - 12.0;
    let src_text = text::truncate_line(
        sh.doc.book,
        Role::Mono,
        600,
        11.5,
        0.0,
        src_label,
        src_max * 0.45,
    );
    let src_w = sh
        .doc
        .text_baseline(Tag::Footer, sx, baseline, &src_text, &src_st, "foot-src", 5);
    // 中右：提示（回复序号…）
    if !hint.trim().is_empty() {
        let hint_st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
        let avail = (src_max - src_w - 14.0).max(60.0);
        let hint_text =
            text::truncate_line(sh.doc.book, Role::Sans, 500, 11.5, 0.0, hint.trim(), avail);
        sh.doc.text_right(
            Tag::Footer,
            cx + cw - seal - 10.0,
            baseline,
            &hint_text,
            &hint_st,
            "foot-hint",
            5,
        );
    }
    // 右：朱砂印（「微」）
    let seal_x = cx + cw - seal;
    sh.doc.shape(
        Tag::Footer,
        ShapeOp::round(seal_x, row_top, seal, seal, 5.0, pal.seal),
    );
    let seal_st = TextStyle::new(Role::Serif, 12.5, 900, pal.on_seal);
    sh.doc.text_center(
        Tag::Footer,
        seal_x + seal / 2.0,
        row_top + 14.8,
        "微",
        &seal_st,
        "seal",
        5,
    );
    sh.y = row_top + seal;
}

fn finish_page(sh: Shell, dark: bool) -> Result<Page, String> {
    let pal = sh.pal();
    let card_y = tok::SHOT_PAD;
    let card_w = tok::CARD_WIDTH - 2.0 * tok::SHOT_PAD;
    let card_h = (sh.y - card_y) + tok::PAD_BOTTOM;
    if card_h > CARD_MAX_HEIGHT {
        return Err("内容超出卡片最大高度".into());
    }
    let page_h = card_y + card_h + tok::SHOT_PAD;
    let mut ops: Vec<Op> = Vec::new();
    ops.push(Op {
        tag: Tag::Shadow,
        kind: OpKind::Shadow {
            x: tok::SHOT_PAD,
            y: card_y,
            w: card_w,
            h: card_h,
            radius: tok::CARD_RADIUS,
            dy: 2.4,
            spread: 13.0,
            color: if dark {
                Rgba::rgba(0, 0, 0, 150)
            } else {
                Rgba::rgba(20, 22, 26, 34)
            },
        },
    });
    let card_border = if dark {
        Rgba::hex(0x343D4B)
    } else {
        pal.hairline
    };
    ops.push(Op {
        tag: Tag::Card,
        kind: OpKind::Shape(ShapeOp {
            x: tok::SHOT_PAD,
            y: card_y,
            w: card_w,
            h: card_h,
            radii: [tok::CARD_RADIUS, tok::CARD_RADIUS, 0.0, tok::CARD_RADIUS],
            cut_br: tok::CARD_CUT,
            fill: Some(pal.sheet),
            stroke: Some(StrokeStyle {
                width: 1.0,
                color: card_border,
            }),
            dash: None,
        }),
    });
    ops.extend(sh.doc.ops);
    Ok(Page {
        width: tok::CARD_WIDTH,
        height: page_h,
        backdrop: pal.paper,
        ops,
    })
}

fn build_shell<'a>(
    book: &'a text::FontBook,
    head: &CardHead<'_>,
    dark: bool,
    display: Role,
) -> Result<Shell<'a>, String> {
    let pal = Theme::by(dark).pal;
    let mut sh = Shell::new(book, pal, display);
    draw_masthead(&mut sh, head.kicker_zh, head.badge);
    sh.y += 28.0;
    draw_hero(&mut sh, head.title, head.subtitle);
    Ok(sh)
}

// ===================== 条目行 =====================

struct RowOpts {
    include_summary: bool,
    show_reason: bool,
    sum_max: usize,
    show_selected: bool,
}

fn row_opts(cfg: &Value, _start_no: usize) -> RowOpts {
    RowOpts {
        include_summary: cfg_bool(cfg, "include_summary", true),
        show_reason: cfg_bool(cfg, "show_reason", false),
        sum_max: summary_max_chars(cfg),
        show_selected: false,
    }
}

/// 资讯条目的正文模块。把「AI 导读」从标题下面的裸段落提升为一个有语义的
/// 阅读面板，正文、标签和信号条共享同一块几何，长中西文混排也只量一次。
fn draw_summary_block(
    sh: &mut Shell,
    x: f32,
    y: f32,
    w: f32,
    summary: &str,
    max_chars: usize,
) -> f32 {
    let pal = sh.pal();
    let clipped = clip_text(summary, max_chars.max(40));
    let label_st = TextStyle::new(Role::Sans, 10.5, 800, pal.accent_strong).ls(0.04);
    let body_st = TextStyle::new(Role::Sans, 13.5, 400, pal.ink_muted);
    let body_x = x + 18.0;
    let body_w = (w - 30.0).max(60.0);
    let lines = sh
        .doc
        .layout(&[body_st.to_span(clipped)], body_w, 21.0, Align::Left);
    let body_h = lines.len() as f32 * 21.0;
    let h = 11.0 + 15.0 + 4.0 + body_h + 11.0;
    sh.doc.panel(
        Tag::Section,
        x,
        y,
        w,
        h,
        [10.0; 4],
        pal.well,
        pal.hairline_soft,
    );
    sh.doc.shape(
        Tag::Section,
        ShapeOp::round(x + 7.0, y + 8.0, 3.0, h - 16.0, 1.5, pal.accent),
    );
    sh.doc.text_baseline(
        Tag::Section,
        body_x,
        y + 20.0,
        "AI 导读",
        &label_st,
        "row-sum-label",
        2,
    );
    sh.doc.emit_lines(
        &lines,
        body_x,
        y + 30.0,
        Tag::Section,
        "row-sum",
        pal.accent_soft,
        2,
    );
    h
}

/// 画一个资讯条目；返回占用高度（不含行尾分隔线的额外间距）。
fn draw_item_row(
    sh: &mut Shell,
    x: f32,
    y: f32,
    w: f32,
    item: &Item,
    no: usize,
    o: &RowOpts,
) -> f32 {
    let pal = sh.pal();
    let mut cy = y;
    // 1) 眉题行：序号 · 分类 · 信源 · 时间 ................ 评分
    let no_text = format!("{no:02}");
    let no_st = TextStyle::new(Role::Mono, 12.5, 800, pal.accent_strong);
    let no_w = 30.0;
    sh.doc.panel(
        Tag::Section,
        x,
        cy + 1.0,
        no_w,
        22.0,
        [7.0; 4],
        pal.accent_tint,
        pal.accent_line,
    );
    sh.doc.text_center(
        Tag::Section,
        x + no_w / 2.0,
        cy + 16.0,
        &no_text,
        &no_st,
        "row-no",
        2,
    );

    let mut right_w = 0f32;
    let score_text = item
        .score
        .filter(|s| *s > 0.0)
        .map(|s| format!("评分 {s:.0}"));
    if let Some(sc) = &score_text {
        let sc_st = TextStyle::new(Role::Mono, 11.5, 700, pal.accent_strong);
        right_w = sh.doc.measure_style(&sc_st, sc) + 10.0;
        sh.doc
            .text_right(Tag::Section, x + w, cy + 14.5, sc, &sc_st, "row-score", 2);
    }
    let cx0 = x + no_w + 8.0;
    let limit = x + w - right_w;
    let avail_total = (limit - cx0).max(0.0);
    let cat_label = if item.category.trim().is_empty() {
        String::new()
    } else {
        aihot::category_label(item.category.trim()).to_string()
    };
    let meta_st = TextStyle::new(Role::Sans, 12.0, 600, pal.ink_muted);
    let cat_st = TextStyle::new(Role::Sans, 12.0, 700, pal.accent_strong);
    let time_st = TextStyle::new(Role::Mono, 11.0, 500, pal.ink_faint);
    let sep_st = TextStyle::new(Role::Sans, 12.0, 500, pal.ink_faint);
    let time_text = time_short(item.published_at).unwrap_or_default();
    let sel_text = if o.show_selected && item.selected {
        "精选"
    } else {
        ""
    };
    let sep_w = 14.0;
    // 预约时间与精选（不截断），分类与信源按剩余宽度分配；信源先截断，分类保底
    let time_w = if time_text.is_empty() {
        0.0
    } else {
        sh.doc.measure_style(&time_st, &time_text)
    };
    let sel_w = if sel_text.is_empty() {
        0.0
    } else {
        sh.doc.measure_style(&cat_st, sel_text)
    };
    let fixed = time_w + sel_w;
    let mut parts: Vec<(String, TextStyle, &'static str)> = Vec::new();
    if !cat_label.is_empty() {
        let max_cat = (avail_total - fixed - 30.0).clamp(30.0, avail_total * 0.4);
        let t = text::truncate_line(sh.doc.book, Role::Sans, 700, 12.0, 0.0, &cat_label, max_cat);
        if !t.is_empty() {
            parts.push((t, cat_st.clone(), "row-meta"));
        }
    }
    let src_text = item.source.trim().to_string();
    let seps_for_fixed = (if !src_text.is_empty() { 2.0 } else { 1.0 }) * sep_w;
    let used_fixed: f32 = parts
        .iter()
        .map(|(t, st, _)| sh.doc.measure_style(st, t))
        .sum::<f32>()
        + fixed
        + seps_for_fixed;
    let src_max = avail_total - used_fixed - if parts.is_empty() { sep_w } else { 0.0 };
    if !src_text.is_empty() && src_max >= 24.0 {
        let t = text::truncate_line(sh.doc.book, Role::Sans, 600, 12.0, 0.0, &src_text, src_max);
        if !t.is_empty() {
            parts.push((t, meta_st.clone(), "row-meta"));
        }
    }
    if !time_text.is_empty() {
        parts.push((time_text, time_st, "row-meta"));
    }
    if !sel_text.is_empty() {
        parts.push((sel_text.to_string(), cat_st, "row-meta"));
    }
    let mut cx = cx0;
    for (i, (txt, st, cls)) in parts.iter().enumerate() {
        if i > 0 {
            if cx + sep_w > limit {
                break;
            }
            sh.doc.text_baseline(
                Tag::Section,
                cx + 2.0,
                cy + 14.5,
                "·",
                &sep_st,
                "row-sep",
                2,
            );
            cx += sep_w;
        }
        let wd = sh
            .doc
            .text_baseline(Tag::Section, cx, cy + 14.5, txt, st, cls, 2);
        cx += wd;
    }
    cy += 23.0;

    // 2) 标题
    let title_st = TextStyle::new(Role::Sans, 16.5, 760, pal.ink);
    let title_lines = sh
        .doc
        .layout(&[title_st.to_span(item.title.trim())], w, 23.5, Align::Left);
    let th = title_lines.len() as f32 * 23.5;
    sh.doc.emit_lines(
        &title_lines,
        x,
        cy,
        Tag::Section,
        "row-title",
        pal.accent_soft,
        2,
    );
    cy += th;

    // 3) 摘要（与标题相同则不重复）
    let summary = item.summary.trim();
    if o.include_summary
        && !summary.is_empty()
        && aihot::norm_title(summary) != aihot::norm_title(&item.title)
    {
        cy += 7.0;
        cy += draw_summary_block(&mut *sh, x, cy, w, summary, o.sum_max);
    }

    // 4) 推荐理由
    let reason = item.reason.trim();
    if o.show_reason
        && !reason.is_empty()
        && aihot::norm_title(reason) != aihot::norm_title(summary)
        && aihot::norm_title(reason) != aihot::norm_title(&item.title)
    {
        cy += 6.0;
        let txt = clip_text(reason, o.sum_max.max(40));
        let st = TextStyle::new(Role::Sans, 12.5, 500, pal.ink_muted);
        let lab = TextStyle::new(Role::Sans, 11.5, 700, pal.accent_strong);
        let mut spans = vec![lab.to_span("推荐理由  ")];
        spans.push(st.to_span(txt));
        let lines = sh.doc.layout(&spans, w - 22.0, 19.5, Align::Left);
        let lh = lines.len() as f32 * 19.5;
        let ph = lh + 14.0;
        sh.doc.panel(
            Tag::Section,
            x,
            cy,
            w,
            ph,
            [8.0; 4],
            pal.well,
            pal.hairline_soft,
        );
        sh.doc.shape(
            Tag::Section,
            ShapeOp::round(x, cy + 5.0, 3.0, ph - 10.0, 1.5, pal.accent),
        );
        sh.doc.emit_lines(
            &lines,
            x + 12.0,
            cy + 7.0,
            Tag::Section,
            "row-reason",
            pal.well_strong,
            2,
        );
        cy += ph;
    }

    // 5) 同事件其他信源
    if item.alt_sources > 0 {
        cy += 5.0;
        let st = TextStyle::new(Role::Sans, 11.5, 650, pal.ink_faint);
        sh.doc.text_baseline(
            Tag::Section,
            x,
            cy + 15.5,
            &format!("另有 {} 家信源报道同一事件", item.alt_sources),
            &st,
            "row-also",
            2,
        );
        cy += 19.0;
    }
    cy - y
}

fn time_short(ts: i64) -> Option<String> {
    if ts <= 0 {
        return None;
    }
    Some(aihot::fmt_bj(ts, "%m-%d %H:%M"))
}

fn with_divider(sh: &mut Shell, y: f32, x: f32, w: f32) -> f32 {
    let pal = sh.pal();
    // Keep the rule optically separated from both neighboring rows.  The old
    // cursor advanced to the rule's bottom edge, leaving the next number chip
    // one pixel away from it and making dense daily reports look fused.
    const DIVIDER_BEFORE: f32 = 11.0;
    const DIVIDER_AFTER: f32 = 8.0;
    sh.doc.hline(
        Tag::Section,
        x,
        x + w,
        y + DIVIDER_BEFORE,
        pal.hairline_soft,
    );
    y + DIVIDER_BEFORE + 1.0 + DIVIDER_AFTER
}

// ===================== 速报 / 搜索 / 资讯 条目卡片 =====================

pub struct ItemsCard {
    pub kicker_zh: String,
    pub kicker_en: String,
    pub title: String,
    pub items: Vec<Item>,
    pub src_label: String,
    pub hint: Option<String>,
}

pub fn layout_items_pages(card: &ItemsCard, cfg: &Value, dark: bool) -> Result<Vec<Page>, String> {
    layout_items_pages_display(card, cfg, dark, Role::Serif)
}

pub fn layout_items_pages_display(
    card: &ItemsCard,
    cfg: &Value,
    dark: bool,
    display: Role,
) -> Result<Vec<Page>, String> {
    let book = fonts()?;
    let per_page = card_max_items(cfg);
    let total_pages = card.items.len().div_ceil(per_page).max(1);
    let mut pages = Vec::new();
    for (p, chunk) in card.items.chunks(per_page).enumerate() {
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let subtitle = if total_pages > 1 {
            format!("共 {} 条 · 本页 {} 条", card.items.len(), chunk.len())
        } else {
            format!("共 {} 条", card.items.len())
        };
        let hint = card
            .hint
            .clone()
            .unwrap_or_else(|| "回复序号取链接 · 0 取全部链接".into());
        let head = CardHead {
            kicker_zh: &card.kicker_zh,
            kicker_en: &card.kicker_en,
            title: &card.title,
            subtitle: &subtitle,
            badge: &badge,
            hint: &hint,
            src_label: &card.src_label,
        };
        let mut sh = build_shell(book, &head, dark, display)?;
        let pal = sh.pal();
        let cx = tok::CONTENT_X;
        let cw = tok::CONTENT_W;
        sh.y += 12.0;
        sh.doc.hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline);
        sh.y += 14.0;
        let opts = row_opts(cfg, p * per_page + 1);
        for (i, it) in chunk.iter().enumerate() {
            let no = p * per_page + i + 1;
            let cy = sh.y;
            let h = draw_item_row(&mut sh, cx, cy, cw, it, no, &opts);
            sh.y = cy + h;
            if i + 1 < chunk.len() {
                {
                    let cy = sh.y;
                    sh.y = with_divider(&mut sh, cy, cx, cw);
                }
            }
        }
        draw_footer(&mut sh, &hint, &card.src_label);
        pages.push(finish_page(sh, dark)?);
    }
    Ok(pages)
}

// ===================== 日报 / 周报 / 月报 =====================

pub fn layout_report_pages(report: &Report, cfg: &Value, dark: bool) -> Result<Vec<Page>, String> {
    let book = fonts()?;
    let budget = if report.kind == "daily" {
        cfg_u64(cfg, "daily_max_blocks", 12).clamp(1, 60)
    } else {
        cfg_u64(cfg, "period_max_items", 18).clamp(1, 80)
    };
    let (groups, total_all) = aihot::report_selection(report, budget as usize);
    struct Entry {
        sec_idx: usize,
        label: String,
        summary: String,
        no: usize,
        item: Item,
        is_flash: bool,
        first_of_sec: bool,
    }
    let mut flat: Vec<Entry> = Vec::new();
    for (si, (label, summary, rows)) in groups.iter().enumerate() {
        for (ri, (no, item, is_flash)) in rows.iter().enumerate() {
            flat.push(Entry {
                sec_idx: si,
                label: label.clone(),
                summary: summary.clone(),
                no: *no,
                item: item.clone(),
                is_flash: *is_flash,
                first_of_sec: ri == 0,
            });
        }
    }
    if flat.is_empty() {
        return Err("empty report".into());
    }
    let per_page = card_max_items(cfg);
    let total_pages = flat.len().div_ceil(per_page);
    let (kicker_zh, kicker_en) = (report.label.clone(), report.kicker_en.clone());
    let edition_part = report
        .subtitle
        .split(" · ")
        .next()
        .unwrap_or(&report.subtitle);
    let title = format!("{} · {}", report.label, edition_part);
    let mut subtitle = if let Some((_, range)) = report.subtitle.split_once(" · ") {
        format!("{range} · 共 {} 条", flat.len())
    } else {
        format!("共 {} 条", flat.len())
    };
    if flat.len() < total_all {
        subtitle.push_str(&format!("（全期 {} 条）", total_all));
    }
    let show_lead =
        !report.lead.trim().is_empty() && !aihot::lead_is_redundant(&report.lead, &groups);
    let hint = if total_pages > 1 || flat.len() < total_all {
        "回复序号取链接 · 0 取整组链接"
    } else {
        "回复序号取链接 · 0 取全部链接"
    };
    let mut pages = Vec::new();
    for (p, chunk) in flat.chunks(per_page).enumerate() {
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let head = CardHead {
            kicker_zh: &kicker_zh,
            kicker_en: &kicker_en,
            title: &title,
            subtitle: &subtitle,
            badge: &badge,
            hint,
            src_label: "AIHOT · aihot.news",
        };
        let mut sh = build_shell(book, &head, dark, Role::Serif)?;
        let pal = sh.pal();
        let cx = tok::CONTENT_X;
        let cw = tok::CONTENT_W;
        sh.y += 10.0;
        sh.doc.hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline);
        sh.y += 14.0;
        if p == 0 && show_lead {
            let lead = clip_text(report.lead.trim(), 300);
            let spans = vec![TextStyle::new(Role::Sans, 13.5, 400, pal.ink).to_span(lead)];
            let tc = pal.tone(ToneRole::Info);
            sh.y += callout(&mut sh.doc, cx, sh.y, cw, tc, None, Some("导语"), &spans, 2);
            sh.y += 14.0;
        }
        let opts = row_opts(cfg, 1);
        let mut cur_sec: Option<usize> = None;
        for (ci, e) in chunk.iter().enumerate() {
            if cur_sec != Some(e.sec_idx) {
                sh.sec += 1;
                let count = format!("{} 条", groups[e.sec_idx].2.len());
                let sec_title = if e.first_of_sec {
                    e.label.clone()
                } else {
                    format!("{}（续）", e.label)
                };
                sh.y += section_gap(ci == 0);
                sh.y += acumen_cards::folio::kit::section_head(
                    &mut sh.doc,
                    cx,
                    sh.y,
                    cw,
                    Some(sh.sec),
                    &sec_title,
                    Some(&count),
                    Some("layers"),
                    sh.sec.min(9) as u16,
                );
                sh.y += 9.0;
                if e.first_of_sec && !e.summary.trim().is_empty() {
                    let st = TextStyle::new(Role::Sans, 12.5, 500, pal.ink_muted);
                    let lines = sh.doc.layout(
                        &[st.to_span(clip_text(&e.summary, 110))],
                        cw - 12.0,
                        19.0,
                        Align::Left,
                    );
                    let h = lines.len() as f32 * 19.0;
                    sh.doc.shape(
                        Tag::Section,
                        ShapeOp::round(cx, sh.y + 2.0, 3.0, h - 4.0, 1.5, pal.accent_line),
                    );
                    sh.doc.emit_lines(
                        &lines,
                        cx + 11.0,
                        sh.y,
                        Tag::Section,
                        "sec-sub",
                        pal.accent_soft,
                        2,
                    );
                    sh.y += h + 8.0;
                }
                cur_sec = Some(e.sec_idx);
            }
            if e.is_flash {
                let no_st = TextStyle::new(Role::Mono, 12.5, 800, pal.accent_strong);
                let nw = sh.doc.text_baseline(
                    Tag::Section,
                    cx,
                    sh.y + 16.0,
                    &format!("{:02}", e.no),
                    &no_st,
                    "flash-no",
                    2,
                );
                let st = TextStyle::new(Role::Sans, 14.5, 650, pal.ink);
                let lines = sh.doc.layout(
                    &[st.to_span(e.item.title.trim())],
                    cw - nw - 10.0,
                    21.0,
                    Align::Left,
                );
                let h = lines.len() as f32 * 21.0;
                sh.doc.emit_lines(
                    &lines,
                    cx + nw + 10.0,
                    sh.y,
                    Tag::Section,
                    "flash-title",
                    pal.accent_soft,
                    2,
                );
                sh.y += h + 8.0;
            } else {
                let cy = sh.y;
                let h = draw_item_row(&mut sh, cx, cy, cw, &e.item, e.no, &opts);
                sh.y = cy + h;
            }
            if ci + 1 < chunk.len() {
                {
                    let cy = sh.y;
                    sh.y = with_divider(&mut sh, cy, cx, cw);
                }
            }
        }
        draw_footer(&mut sh, hint, "AIHOT · aihot.news");
        pages.push(finish_page(sh, dark)?);
    }
    Ok(pages)
}

fn section_gap(_first: bool) -> f32 {
    8.0
}

// ===================== 热点榜 / 事件详情 =====================

pub fn layout_hot_pages(
    topics: &[HotTopicView],
    cfg: &Value,
    dark: bool,
) -> Result<Vec<Page>, String> {
    let book = fonts()?;
    let shown: Vec<&HotTopicView> = topics.iter().take(20).collect();
    if shown.is_empty() {
        return Err("empty hot topics".into());
    }
    let per_page = card_max_items(cfg);
    let total_pages = shown.len().div_ceil(per_page).max(1);
    let title = format!("AIHOT 热点榜 Top {}", shown.len());
    let mut pages = Vec::new();
    for (p, chunk) in shown.chunks(per_page).enumerate() {
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let subtitle = format!(
            "当前热议事件 · 第 {}–{} 名",
            chunk[0].rank,
            chunk[chunk.len() - 1].rank
        );
        let hint = "回复名次取链接 · 0 取全部链接";
        let head = CardHead {
            kicker_zh: "热点榜",
            kicker_en: "AI HOTLIST",
            title: &title,
            subtitle: &subtitle,
            badge: &badge,
            hint,
            src_label: "AIHOT · 热点榜",
        };
        let mut sh = build_shell(book, &head, dark, Role::Serif)?;
        let pal = sh.pal();
        let cx = tok::CONTENT_X;
        let cw = tok::CONTENT_W;
        sh.y += 10.0;
        sh.doc.hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline);
        sh.y += 14.0;
        for (i, t) in chunk.iter().enumerate() {
            let top = t.rank <= 3;
            let rank_st = TextStyle::new(
                Role::Mono,
                13.0,
                800,
                if top { pal.seal } else { pal.ink_faint },
            );
            let rank_text = format!("#{}", t.rank);
            let rw = sh.doc.text_baseline(
                Tag::Section,
                cx,
                sh.y + 15.0,
                &rank_text,
                &rank_st,
                "hot-rank",
                2,
            );
            let mut cx2 = cx + rw + 8.0;
            // 右侧热度
            let mut heat_parts: Vec<String> = Vec::new();
            if t.source_count > 0 {
                heat_parts.push(format!("{} 家信源", t.source_count));
            }
            if t.participant_count > 0 {
                heat_parts.push(format!("{} 人讨论", t.participant_count));
            } else if t.signal_count > 0 {
                heat_parts.push(format!("{} 条信号", t.signal_count));
            }
            let heat_text = heat_parts.join(" · ");
            let heat_st = TextStyle::new(Role::Sans, 11.5, 650, pal.accent_strong);
            let heat_w = if heat_text.is_empty() {
                0.0
            } else {
                sh.doc.text_right(
                    Tag::Section,
                    cx + cw,
                    sh.y + 15.0,
                    &heat_text,
                    &heat_st,
                    "hot-heat",
                    2,
                ) + 10.0
            };
            if let Some(ts) = time_short(t.latest_at) {
                let ts_st = TextStyle::new(Role::Mono, 11.0, 500, pal.ink_faint);
                let avail = (cx + cw - heat_w - cx2).max(20.0);
                let txt = text::truncate_line(
                    sh.doc.book,
                    Role::Mono,
                    500,
                    11.0,
                    0.0,
                    &format!("更新 {ts}"),
                    avail,
                );
                let w = sh.doc.text_baseline(
                    Tag::Section,
                    cx2,
                    sh.y + 15.0,
                    &txt,
                    &ts_st,
                    "hot-time",
                    2,
                );
                cx2 += w + 8.0;
            }
            let _ = cx2;
            sh.y += 24.0;
            // 标题
            let title_st = TextStyle::new(Role::Sans, 16.0, 760, pal.ink);
            let lines = sh.doc.layout(
                &[title_st.to_span(t.title.trim())],
                cw - 34.0,
                23.0,
                Align::Left,
            );
            let th = lines.len() as f32 * 23.0;
            sh.doc.emit_lines(
                &lines,
                cx + 34.0,
                sh.y,
                Tag::Section,
                "hot-title",
                pal.accent_soft,
                2,
            );
            sh.y += th;
            if !t.summary.trim().is_empty() {
                sh.y += 3.0;
                let st = TextStyle::new(Role::Sans, 13.0, 400, pal.ink_muted);
                let ls = sh.doc.layout(
                    &[st.to_span(clip_text(&t.summary, summary_max_chars(cfg)))],
                    cw - 34.0,
                    20.0,
                    Align::Left,
                );
                let h = ls.len() as f32 * 20.0;
                sh.doc.emit_lines(
                    &ls,
                    cx + 34.0,
                    sh.y,
                    Tag::Section,
                    "hot-sum",
                    pal.accent_soft,
                    2,
                );
                sh.y += h;
            }
            if !t.source_names.is_empty() {
                sh.y += 4.0;
                let st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
                let txt = format!("来源：{}", t.source_names.join(" · "));
                let txt =
                    text::truncate_line(sh.doc.book, Role::Sans, 500, 11.5, 0.0, &txt, cw - 34.0);
                sh.doc.text_baseline(
                    Tag::Section,
                    cx + 34.0,
                    sh.y + 15.0,
                    &txt,
                    &st,
                    "hot-srcs",
                    2,
                );
                sh.y += 18.0;
            }
            if i + 1 < chunk.len() {
                {
                    let cy = sh.y;
                    sh.y = with_divider(&mut sh, cy, cx, cw);
                }
            }
        }
        draw_footer(&mut sh, hint, "AIHOT · 热点榜");
        pages.push(finish_page(sh, dark)?);
    }
    Ok(pages)
}

pub fn layout_story_card(
    rank: u64,
    topic: &HotTopicView,
    story: Option<&StoryView>,
    _cfg: &Value,
    dark: bool,
) -> Result<Page, String> {
    let book = fonts()?;
    let title = story
        .map(|s| s.title.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| topic.title.clone());
    let latest_ts_story = story.map(|s| s.latest_at).unwrap_or(topic.latest_at);
    let settled = story.map(|s| s.status == "settled").unwrap_or(false);
    let subtitle = match time_short(latest_ts_story) {
        Some(t) if settled => format!("热点第 {rank} 名 · 已沉淀 · 更新 {t}"),
        Some(t) => format!("热点第 {rank} 名 · 更新 {t} · 事件来龙去脉与报道时间线"),
        None if settled => format!("热点第 {rank} 名 · 已沉淀"),
        None => format!("热点第 {rank} 名 · 事件来龙去脉与报道时间线"),
    };
    let head = CardHead {
        kicker_zh: "热点详情",
        kicker_en: "STORY BRIEF",
        title: &clip_text(&title, 34),
        subtitle: &subtitle,
        badge: "",
        hint: "回复 1 取事件链接",
        src_label: "AIHOT · 热点事件",
    };
    let mut sh = build_shell(book, &head, dark, Role::Serif)?;
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    sh.y += 12.0;
    // 仪表带：信源 / 报道 / 讨论 / 最新时间
    let source_count = story.map(|s| s.source_count).unwrap_or(topic.source_count);
    let report_count = story.map(|s| s.report_count).unwrap_or(0);
    let mut stats: Vec<GaugeStat> = Vec::new();
    let sc_v = format!("{source_count} 家");
    let rc_v = format!("{report_count} 篇");
    let pc_v = format!("{} 人", topic.participant_count);
    if source_count > 0 {
        stats.push(GaugeStat {
            label: "信源",
            value: &sc_v,
            mono: false,
        });
    }
    if report_count > 0 {
        stats.push(GaugeStat {
            label: "报道",
            value: &rc_v,
            mono: false,
        });
    }
    if topic.participant_count > 0 {
        stats.push(GaugeStat {
            label: "讨论",
            value: &pc_v,
            mono: false,
        });
    }
    if !stats.is_empty() {
        let gauge_h = acumen_cards::folio::kit::gauge(&mut sh.doc, cx, sh.y, cw, &stats, 2);
        sh.y += gauge_h + 14.0;
    }

    let story = story.cloned().unwrap_or_default();
    if !story.latest.trim().is_empty() {
        let tc = pal.tone(ToneRole::Accent);
        let spans = vec![
            TextStyle::new(Role::Sans, 13.5, 500, pal.ink).to_span(clip_text(&story.latest, 140)),
        ];
        sh.y += callout(
            &mut sh.doc,
            cx,
            sh.y,
            cw,
            tc,
            Some("spark"),
            Some("最新进展"),
            &spans,
            2,
        );
        sh.y += 14.0;
    }
    let digest = story.digest.trim();
    if !digest.is_empty() {
        let paras: Vec<&str> = digest
            .split("\n\n")
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .take(4)
            .collect();
        for (i, p) in paras.iter().enumerate() {
            if i > 0 {
                sh.y += 6.0;
            }
            let st = TextStyle::new(Role::Sans, 14.0, 400, pal.ink);
            let lines = sh
                .doc
                .layout(&[st.to_span(p.to_string())], cw, 24.0, Align::Left);
            let h = lines.len() as f32 * 24.0;
            sh.doc.emit_lines(
                &lines,
                cx,
                sh.y,
                Tag::Section,
                "story-p",
                pal.accent_soft,
                2,
            );
            sh.y += h;
        }
        sh.y += 12.0;
    } else if !topic.summary.trim().is_empty() {
        let st = TextStyle::new(Role::Sans, 14.0, 400, pal.ink);
        let lines = sh.doc.layout(
            &[st.to_span(clip_text(&topic.summary, 260))],
            cw,
            24.0,
            Align::Left,
        );
        let h = lines.len() as f32 * 24.0;
        sh.doc.emit_lines(
            &lines,
            cx,
            sh.y,
            Tag::Section,
            "story-p",
            pal.accent_soft,
            2,
        );
        sh.y += h + 12.0;
    }
    if !story.reports.is_empty() {
        sh.sec += 1;
        let cnt = format!("{} 篇", story.reports.len());
        sh.y += acumen_cards::folio::kit::section_head(
            &mut sh.doc,
            cx,
            sh.y,
            cw,
            Some(sh.sec),
            "报道时间线",
            Some(&cnt),
            Some("clock"),
            3,
        );
        sh.y += 9.0;
        for (i, r) in story.reports.iter().take(4).enumerate() {
            if i > 0 {
                sh.y += 8.0;
            }
            let mut meta: Vec<String> = Vec::new();
            if let Some(t) = time_short(r.published_at) {
                meta.push(t);
            }
            if !r.source.is_empty() {
                meta.push(r.source.clone());
            }
            let meta_st = TextStyle::new(Role::Mono, 11.0, 500, pal.ink_faint);
            let meta_txt = text::truncate_line(
                sh.doc.book,
                Role::Mono,
                500,
                11.0,
                0.0,
                &meta.join(" · "),
                cw,
            );
            sh.doc.text_baseline(
                Tag::Section,
                cx,
                sh.y + 14.0,
                &meta_txt,
                &meta_st,
                "rep-meta",
                3,
            );
            sh.y += 22.0;
            let st = TextStyle::new(Role::Sans, 14.0, 700, pal.ink);
            let lines = sh
                .doc
                .layout(&[st.to_span(r.title.clone())], cw, 21.0, Align::Left);
            let h = lines.len() as f32 * 21.0;
            sh.doc.emit_lines(
                &lines,
                cx,
                sh.y,
                Tag::Section,
                "rep-title",
                pal.accent_soft,
                3,
            );
            sh.y += h;
            if i == 0 && !r.summary.trim().is_empty() {
                sh.y += 2.0;
                let ss = TextStyle::new(Role::Sans, 12.5, 400, pal.ink_muted);
                let ls = sh.doc.layout(
                    &[ss.to_span(clip_text(&r.summary, 120))],
                    cw,
                    20.0,
                    Align::Left,
                );
                let h2 = ls.len() as f32 * 20.0;
                sh.doc
                    .emit_lines(&ls, cx, sh.y, Tag::Section, "rep-sum", pal.accent_soft, 3);
                sh.y += h2;
            }
        }
        sh.y += 4.0;
    }
    if !story.related.is_empty() || !story.storyline.is_empty() {
        sh.y += 10.0;
        let mut parts: Vec<String> = Vec::new();
        for (t, _) in story.storyline.iter().chain(story.related.iter()).take(3) {
            parts.push(t.clone());
        }
        let st = TextStyle::new(Role::Sans, 12.0, 500, pal.ink_faint);
        let txt = format!("相关事件：{}", parts.join(" · "));
        let lines = sh.doc.layout(&[st.to_span(txt)], cw, 18.0, Align::Left);
        let h = lines.len() as f32 * 18.0;
        sh.doc.emit_lines(
            &lines,
            cx,
            sh.y,
            Tag::Section,
            "story-rel",
            pal.accent_soft,
            3,
        );
        sh.y += h;
    }
    draw_footer(&mut sh, "回复 1 取事件链接", "AIHOT · 热点事件");
    finish_page(sh, dark)
}

// ===================== 榜单表格 =====================

pub struct BoardCard<'a> {
    pub table: &'a BoardTable,
    pub title: String,
    pub kicker_zh: &'a str,
    pub kicker_en: &'a str,
    pub subtitle: String,
    pub intro: Option<String>,
    pub src_label: &'a str,
    pub hint: &'a str,
    pub fallback_link: &'a str,
    pub caption: String,
}

pub fn layout_board_card(card: &BoardCard<'_>, dark: bool) -> Result<Page, String> {
    let book = fonts()?;
    let table = card.table;
    if table.rows.is_empty() {
        return Err("empty board".into());
    }
    let head = CardHead {
        kicker_zh: card.kicker_zh,
        kicker_en: card.kicker_en,
        title: &card.title,
        subtitle: &card.subtitle,
        badge: "",
        hint: card.hint,
        src_label: card.src_label,
    };
    let mut sh = build_shell(book, &head, dark, Role::Serif)?;
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    if let Some(intro) = card.intro.as_deref().filter(|s| !s.trim().is_empty()) {
        sh.y += 10.0;
        let st = TextStyle::new(Role::Sans, 13.5, 400, pal.ink_muted);
        let lines = sh
            .doc
            .layout(&[st.to_span(clip_text(intro, 180))], cw, 22.0, Align::Left);
        let h = lines.len() as f32 * 22.0;
        sh.doc.emit_lines(
            &lines,
            cx,
            sh.y,
            Tag::Section,
            "board-intro",
            pal.accent_soft,
            2,
        );
        sh.y += h;
    }
    sh.y += 14.0;
    let ncols = table.cols.len();
    let rank_w = table
        .rows
        .iter()
        .map(|r| r.rank_label.chars().count())
        .max()
        .unwrap_or(1);
    let rank_w: f32 = if rank_w > 3 { 56.0 } else { 38.0 };
    let weight = |kind: &str| -> f32 {
        match kind {
            "score" => 0.7,
            "pair" => 1.55,
            "price" => 0.95,
            "date" => 0.75,
            "text" => 0.95,
            _ => 0.9,
        }
    };
    let extra_total: f32 = match ncols {
        0 => 0.0,
        1 => 86.0,
        2 => 150.0,
        _ => 198.0,
    };
    let wsum: f32 = table
        .cols
        .iter()
        .map(|c| weight(&c.kind))
        .sum::<f32>()
        .max(0.1);
    let extra_ws: Vec<f32> = table
        .cols
        .iter()
        .map(|c| extra_total * weight(&c.kind) / wsum)
        .collect();
    let name_w = cw - rank_w - extra_total;
    let col_x = |i: usize| -> f32 {
        let mut x = cx + rank_w + name_w;
        for w in extra_ws.iter().take(i) {
            x += *w;
        }
        x
    };
    // 表头
    let head_h = 28.0;
    sh.doc.panel(
        Tag::Section,
        cx,
        sh.y,
        cw,
        head_h,
        [10.0; 4],
        pal.well_strong,
        pal.hairline,
    );
    let hst = TextStyle::new(Role::Sans, 11.5, 700, pal.ink_muted);
    sh.doc.text_baseline(
        Tag::Section,
        cx + 7.0,
        sh.y + 18.5,
        "名次",
        &hst,
        "th-rank",
        2,
    );
    let name_header = if table.cols.iter().any(|c| c.label == "输入价区间") {
        "厂商"
    } else {
        "模型"
    };
    sh.doc.text_baseline(
        Tag::Section,
        cx + rank_w,
        sh.y + 18.5,
        name_header,
        &hst,
        "th-name",
        2,
    );
    for (i, c) in table.cols.iter().enumerate() {
        let bst = TextStyle::new(Role::Sans, 10.5, 700, pal.ink_muted);
        let avail = extra_ws[i] - 8.0;
        let label = text::truncate_line(sh.doc.book, Role::Sans, 700, 10.5, 0.0, &c.label, avail);
        if c.numeric {
            let lw = sh.doc.measure_style(&bst, &label);
            sh.doc.text_baseline(
                Tag::Section,
                col_x(i) + extra_ws[i] - 6.0 - lw,
                sh.y + 18.5,
                &label,
                &bst,
                "th-col",
                2,
            );
        } else {
            sh.doc.text_baseline(
                Tag::Section,
                col_x(i) + 6.0,
                sh.y + 18.5,
                &label,
                &bst,
                "th-col",
                2,
            );
        }
    }
    sh.y += head_h;
    // 数据行
    for (ri, row) in table.rows.iter().enumerate() {
        let cell_font = 11.5;
        let name_st = TextStyle::new(Role::Sans, 13.5, 750, pal.ink);
        let lines = sh.doc.layout(
            &[name_st.to_span(row.name.clone())],
            name_w - 8.0,
            18.0,
            Align::Left,
        );
        let name_h = lines.len().min(2).max(1) as f32 * 18.0;
        let sub = if row.provider.is_empty() {
            String::new()
        } else if row.cutoff {
            format!("斩杀线 · {}", row.provider)
        } else {
            row.provider.clone()
        };
        let sub_h = if sub.is_empty() { 0.0 } else { 17.0 };
        let row_h = 9.0 + name_h + sub_h + 9.0;
        let top = sh.y;
        let mut lines = lines;
        lines.truncate(2);
        sh.doc.emit_lines(
            &lines,
            cx + rank_w,
            top + 9.0,
            Tag::Section,
            "td-name",
            pal.accent_soft,
            3,
        );
        if !sub.is_empty() {
            let sub_st = if row.cutoff {
                TextStyle::new(Role::Sans, 11.0, 700, pal.accent_strong)
            } else {
                TextStyle::new(Role::Sans, 11.0, 500, pal.ink_faint)
            };
            let stxt = text::truncate_line(
                sh.doc.book,
                Role::Sans,
                sub_st.weight,
                11.0,
                0.0,
                &sub,
                name_w - 8.0,
            );
            sh.doc.text_baseline(
                Tag::Section,
                cx + rank_w,
                top + 9.0 + name_h + 14.5,
                &stxt,
                &sub_st,
                "td-sub",
                3,
            );
        }
        // 名次
        let rk_st = TextStyle::new(
            Role::Mono,
            if rank_w > 40.0 { 10.5 } else { 12.0 },
            800,
            if row.rank > 0 && row.rank <= 3 {
                pal.accent_strong
            } else {
                pal.ink_muted
            },
        );
        let rlabel = text::truncate_line(
            sh.doc.book,
            Role::Mono,
            800,
            rk_st.size,
            0.0,
            &row.rank_label,
            rank_w - 8.0,
        );
        sh.doc.text_baseline(
            Tag::Section,
            cx + 6.0,
            top + 22.0,
            &rlabel,
            &rk_st,
            "td-rank",
            3,
        );
        // 数值列
        for (ci, cell) in row.cells.iter().enumerate() {
            let col = table.cols.get(ci);
            let numeric = col.map(|c| c.numeric).unwrap_or(false);
            let kind = col.map(|c| c.kind.as_str()).unwrap_or("");
            let val = if cell.is_empty() {
                "—"
            } else {
                cell.as_str()
            };
            let (st, cls): (TextStyle, &'static str) = match kind {
                "score" => (
                    TextStyle::new(Role::Mono, 12.5, 800, pal.accent_strong),
                    "td-score",
                ),
                "date" | "text" => (
                    TextStyle::new(Role::Sans, cell_font, 600, pal.ink_muted),
                    "td-text",
                ),
                _ => (
                    TextStyle::new(Role::Mono, cell_font, 650, pal.ink),
                    "td-num",
                ),
            };
            let avail = extra_ws[ci] - 10.0;
            let txt =
                text::truncate_line(sh.doc.book, st.role, st.weight, st.size, 0.0, val, avail);
            if numeric {
                let tw = sh.doc.measure_style(&st, &txt);
                sh.doc.text_baseline(
                    Tag::Section,
                    col_x(ci) + extra_ws[ci] - 6.0 - tw,
                    top + 22.0,
                    &txt,
                    &st,
                    cls,
                    3,
                );
            } else {
                sh.doc
                    .text_baseline(Tag::Section, col_x(ci) + 6.0, top + 22.0, &txt, &st, cls, 3);
            }
        }
        sh.y += row_h;
        if ri + 1 < table.rows.len() {
            sh.doc
                .hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline_soft);
        }
    }
    // 表格说明
    sh.y += 10.0;
    let mut note = String::new();
    if !table.updated_at.is_empty() {
        note.push_str(&format!("榜单更新：{}", table.updated_at));
    }
    if !card.caption.trim().is_empty() {
        if !note.is_empty() {
            note.push_str(" · ");
        }
        note.push_str(card.caption.trim());
    }
    if !note.is_empty() {
        let st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
        let lines = sh.doc.layout(&[st.to_span(note)], cw, 17.5, Align::Left);
        let h = lines.len() as f32 * 17.5;
        sh.doc.emit_lines(
            &lines,
            cx,
            sh.y,
            Tag::Section,
            "board-note",
            pal.accent_soft,
            3,
        );
        sh.y += h;
    }
    let _ = card.fallback_link;
    draw_footer(&mut sh, card.hint, card.src_label);
    finish_page(sh, dark)
}

// ===================== 型号详情 / 厂商详情 =====================

pub fn layout_model_detail_card(
    d: &ModelDetail,
    fallback_link: &str,
    dark: bool,
) -> Result<Page, String> {
    let book = fonts()?;
    let name = d
        .title
        .split(" 评测")
        .next()
        .unwrap_or(&d.title)
        .trim()
        .to_string();
    let title = clip_text(&name, 24);
    let subtitle = "AIHOT 模型榜 · 型号详情";
    let head = CardHead {
        kicker_zh: "型号详情",
        kicker_en: "MODEL DOSSIER",
        title: &title,
        subtitle,
        badge: "",
        hint: "回复 1 取模型链接",
        src_label: "AIHOT · 模型评测",
    };
    let mut sh = build_shell(book, &head, dark, Role::Serif)?;
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    if !d.intro.trim().is_empty() {
        sh.y += 12.0;
        let st = TextStyle::new(Role::Sans, 13.5, 400, pal.ink_muted);
        let lines = sh.doc.layout(
            &[st.to_span(clip_text(&d.intro, 220))],
            cw,
            22.0,
            Align::Left,
        );
        let h = lines.len() as f32 * 22.0;
        sh.doc.emit_lines(
            &lines,
            cx,
            sh.y,
            Tag::Section,
            "md-intro",
            pal.accent_soft,
            2,
        );
        sh.y += h;
    }
    // 仪表带：综合名次 / 综合评分 / 输入 / 输出
    let overall = d.ranks.iter().find(|r| r.0 == "综合");
    let rank_v = overall.map(|r| r.1.clone()).unwrap_or_else(|| "—".into());
    let score_v = overall.map(|r| r.2.clone()).unwrap_or_else(|| "—".into());
    let input_v = d
        .prices
        .iter()
        .find(|(k, _)| k == "输入")
        .map(|(_, v)| strip_price(v))
        .unwrap_or_else(|| "—".into());
    let output_v = d
        .prices
        .iter()
        .find(|(k, _)| k == "输出")
        .map(|(_, v)| strip_price(v))
        .unwrap_or_else(|| "—".into());
    let ctx_v = d
        .meta
        .iter()
        .find(|(k, _)| k == "上下文")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    sh.y += 14.0;
    let stats = vec![
        GaugeStat {
            label: "综合名次",
            value: &rank_v,
            mono: false,
        },
        GaugeStat {
            label: "综合评分",
            value: &score_v,
            mono: false,
        },
        GaugeStat {
            label: "输入 / 百万",
            value: &input_v,
            mono: true,
        },
        GaugeStat {
            label: "输出 / 百万",
            value: &output_v,
            mono: true,
        },
    ];
    sh.y += acumen_cards::folio::kit::gauge(&mut sh.doc, cx, sh.y, cw, &stats, 2);
    sh.y += 16.0;
    // 名次表
    if !d.ranks.is_empty() {
        sh.sec += 1;
        let cnt = format!("{} 个榜单", d.ranks.len());
        sh.y += acumen_cards::folio::kit::section_head(
            &mut sh.doc,
            cx,
            sh.y,
            cw,
            Some(sh.sec),
            "模型榜名次",
            Some(&cnt),
            Some("models"),
            3,
        );
        sh.y += 9.0;
        let head_h = 26.0;
        sh.doc.panel(
            Tag::Section,
            cx,
            sh.y,
            cw,
            head_h,
            [8.0; 4],
            pal.well_strong,
            pal.hairline,
        );
        let hst = TextStyle::new(Role::Sans, 11.0, 700, pal.ink_muted);
        let cols = ["榜单", "名次", "评分", "评测数"];
        let xs = [cx + 10.0, cx + cw * 0.36, cx + cw * 0.56, cx + cw * 0.82];
        for (i, c) in cols.iter().enumerate() {
            if i >= 2 {
                let w = sh.doc.measure_style(&hst, c);
                sh.doc.text_baseline(
                    Tag::Section,
                    xs[i] + cw * 0.16 - 10.0 - w,
                    sh.y + 17.5,
                    c,
                    &hst,
                    "rk-th",
                    3,
                );
            } else {
                sh.doc
                    .text_baseline(Tag::Section, xs[i], sh.y + 17.5, c, &hst, "rk-th", 3);
            }
        }
        sh.y += head_h;
        for r in &d.ranks {
            let row_h = 26.0;
            let st = TextStyle::new(Role::Sans, 12.5, 650, pal.ink);
            let mv = TextStyle::new(Role::Mono, 12.5, 800, pal.accent_strong);
            let nv = TextStyle::new(Role::Mono, 11.5, 600, pal.ink_muted);
            sh.doc
                .text_baseline(Tag::Section, xs[0], sh.y + 17.5, &r.0, &st, "rk-list", 3);
            let w1 = sh.doc.measure_style(&mv, &r.1);
            sh.doc.text_baseline(
                Tag::Section,
                xs[1] + 40.0 - w1,
                sh.y + 17.5,
                &r.1,
                &mv,
                "rk-rank",
                3,
            );
            let w2 = sh.doc.measure_style(&mv, &r.2);
            sh.doc.text_baseline(
                Tag::Section,
                xs[2] + cw * 0.16 - 10.0 - w2,
                sh.y + 17.5,
                &r.2,
                &mv,
                "rk-score",
                3,
            );
            let w3 = sh.doc.measure_style(&nv, &r.3);
            sh.doc.text_baseline(
                Tag::Section,
                xs[3] + cw * 0.16 - 10.0 - w3,
                sh.y + 17.5,
                &r.3,
                &nv,
                "rk-count",
                3,
            );
            sh.y += row_h;
            sh.doc
                .hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline_soft);
        }
        sh.y += 14.0;
    }
    // 代表评测
    if !d.benchmarks.is_empty() {
        sh.sec += 1;
        let cnt = format!("{} 项", d.benchmarks.len());
        sh.y += acumen_cards::folio::kit::section_head(
            &mut sh.doc,
            cx,
            sh.y,
            cw,
            Some(sh.sec),
            "代表评测",
            Some(&cnt),
            Some("chart"),
            4,
        );
        sh.y += 9.0;
        for (i, b) in d.benchmarks.iter().take(6).enumerate() {
            let top = sh.y;
            let val_st = TextStyle::new(Role::Mono, 13.0, 800, pal.accent_strong);
            let val = if b.converted.is_empty() || b.converted == "—" {
                b.score.clone()
            } else {
                b.converted.clone()
            };
            let vw = sh.doc.measure_style(&val_st, &val);
            sh.doc.text_baseline(
                Tag::Section,
                cx + cw - vw,
                top + 15.0,
                &val,
                &val_st,
                "bm-val",
                4,
            );
            let name_st = TextStyle::new(Role::Sans, 13.5, 700, pal.ink);
            let nm = text::truncate_line(
                sh.doc.book,
                Role::Sans,
                700,
                13.5,
                0.0,
                &b.name,
                cw - vw - 16.0,
            );
            sh.doc
                .text_baseline(Tag::Section, cx, top + 15.0, &nm, &name_st, "bm-name", 4);
            let mut sub_parts = vec![b.domain.clone()];
            if !b.org.is_empty() {
                sub_parts.push(b.org.clone());
            }
            if !b.score.is_empty() && b.converted != b.score {
                sub_parts.push(format!("公布 {}", b.score));
            }
            if !b.rank.is_empty() {
                sub_parts.push(format!("第 {} 名", b.rank));
            }
            let sub_st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
            let sub_txt = text::truncate_line(
                sh.doc.book,
                Role::Sans,
                500,
                11.5,
                0.0,
                &sub_parts.join(" · "),
                cw - 4.0,
            );
            sh.doc
                .text_baseline(Tag::Section, cx, top + 35.0, &sub_txt, &sub_st, "bm-sub", 4);
            sh.y += 42.0;
            if i + 1 < d.benchmarks.len().min(6) {
                sh.doc
                    .hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline_soft);
                sh.y += 10.0;
            }
        }
        sh.y += 4.0;
    }
    if !ctx_v.is_empty() {
        let st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
        sh.y += 10.0;
        sh.doc.text_baseline(
            Tag::Section,
            cx,
            sh.y + 12.0,
            &format!("上下文窗口：{ctx_v}"),
            &st,
            "md-ctx",
            4,
        );
        sh.y += 16.0;
    }
    let _ = fallback_link;
    draw_footer(&mut sh, "回复 1 取模型链接", "AIHOT · 模型评测");
    finish_page(sh, dark)
}

fn strip_price(raw: &str) -> String {
    raw.split(['（', '('])
        .next()
        .unwrap_or(raw)
        .trim()
        .to_string()
}

pub fn layout_provider_card(p: &ProviderDetail, dark: bool) -> Result<Page, String> {
    let name = p
        .title
        .split(" 大模型")
        .next()
        .unwrap_or(&p.title)
        .trim()
        .to_string();
    let title = format!("{name} · 厂商榜");
    let Some(table) = p.table.as_ref() else {
        return Err("empty provider board".into());
    };
    let card = BoardCard {
        table,
        title,
        kicker_zh: "厂商详情",
        kicker_en: "PROVIDER",
        subtitle: format!("共 {} 个型号", table.rows.len()),
        intro: Some(p.intro.clone()),
        src_label: "AIHOT · 厂商榜",
        hint: "回复序号取模型链接 · 0 取全部",
        fallback_link: "",
        caption: "AIHOT 综合多家第三方实测评分".into(),
    };
    layout_board_card(&card, dark)
}

// ===================== 额度重置 =====================

pub fn layout_reset_pages(
    sections: &[(String, Vec<ResetEventView>, String)],
    title: &str,
    subtitle: &str,
    cfg: &Value,
    dark: bool,
    alert: bool,
) -> Result<Vec<Page>, String> {
    let book = fonts()?;
    struct Row {
        sec_idx: usize,
        provider: String,
        first: bool,
        ev: ResetEventView,
        no: usize,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut no = 0usize;
    for (si, (provider, events, _)) in sections.iter().enumerate() {
        for (ei, ev) in events.iter().enumerate() {
            no += 1;
            rows.push(Row {
                sec_idx: si,
                provider: provider.clone(),
                first: ei == 0,
                ev: ev.clone(),
                no,
            });
        }
    }
    if rows.is_empty() {
        return Err("empty resets".into());
    }
    let per_page = card_max_items(cfg);
    let total_pages = rows.len().div_ceil(per_page);
    let sum_max = summary_max_chars(cfg).max(80);
    let mut pages = Vec::new();
    for (p, chunk) in rows.chunks(per_page).enumerate() {
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let sub = format!("{subtitle} · 共 {} 条事件", rows.len());
        let hint = "回复序号取事件链接 · 0 取全部链接";
        let head = CardHead {
            kicker_zh: "额度重置",
            kicker_en: "RATE LIMITS",
            title,
            subtitle: &sub,
            badge: &badge,
            hint,
            src_label: "AIHOT · 额度重置",
        };
        let mut sh = build_shell(book, &head, dark, Role::Serif)?;
        let pal = sh.pal();
        let cx = tok::CONTENT_X;
        let cw = tok::CONTENT_W;
        sh.y += 10.0;
        sh.doc.hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline);
        sh.y += 14.0;
        let mut cur_sec: Option<usize> = None;
        for (ci, r) in chunk.iter().enumerate() {
            if cur_sec != Some(r.sec_idx) {
                if ci > 0 {
                    sh.y += 10.0;
                }
                sh.sec += 1;
                let label = if r.first {
                    r.provider.clone()
                } else {
                    format!("{}（续）", r.provider)
                };
                let cnt = format!("{} 条", sections[r.sec_idx].1.len());
                sh.y += acumen_cards::folio::kit::section_head(
                    &mut sh.doc,
                    cx,
                    sh.y,
                    cw,
                    Some(sh.sec),
                    &label,
                    Some(&cnt),
                    Some("clock"),
                    sh.sec.min(9) as u16,
                );
                sh.y += 9.0;
                cur_sec = Some(r.sec_idx);
            }
            let ev = &r.ev;
            let top = sh.y;
            let no_st = TextStyle::new(Role::Mono, 12.5, 800, pal.accent_strong);
            let no_w = sh.doc.text_baseline(
                Tag::Section,
                cx,
                top + 14.5,
                &format!("{:02}", r.no),
                &no_st,
                "rst-no",
                2,
            );
            // 状态胶囊
            let tc = pal.tone(tone_of(&ev.tone));
            let pill_st = TextStyle::new(Role::Sans, 11.0, 700, tc.fg);
            let pw_txt = &ev.phase_zh;
            let pw = sh.doc.measure_style(&pill_st, pw_txt) + 16.0;
            let px = cx + no_w + 8.0;
            sh.doc.panel(
                Tag::Section,
                px,
                top + 1.0,
                pw,
                19.0,
                [r::FULL; 4],
                tc.bg,
                tc.line,
            );
            sh.doc.text_baseline(
                Tag::Section,
                px + 8.0,
                top + 14.8,
                pw_txt,
                &pill_st,
                "rst-pill",
                2,
            );
            let mut meta_x = px + pw + 8.0;
            if !ev.display_label.is_empty()
                && ev.display_label != ev.title
                && ev.display_label != ev.phase_zh
                && ev.display_label != "额度重置"
            {
                let dl_st = TextStyle::new(Role::Sans, 11.5, 600, pal.ink_muted);
                let avail = (cx + cw - meta_x).max(20.0);
                let t = text::truncate_line(
                    sh.doc.book,
                    Role::Sans,
                    600,
                    11.5,
                    0.0,
                    &ev.display_label,
                    avail,
                );
                let w = sh.doc.text_baseline(
                    Tag::Section,
                    meta_x,
                    top + 14.5,
                    &t,
                    &dl_st,
                    "rst-kind",
                    2,
                );
                meta_x += w + 8.0;
            }
            let _ = meta_x;
            sh.y += 25.0;
            // 标题
            let t_st = TextStyle::new(Role::Sans, 15.5, 760, pal.ink);
            let lines = sh
                .doc
                .layout(&[t_st.to_span(ev.title.clone())], cw, 22.5, Align::Left);
            let th = lines.len() as f32 * 22.5;
            sh.doc.emit_lines(
                &lines,
                cx,
                sh.y,
                Tag::Section,
                "rst-title",
                pal.accent_soft,
                2,
            );
            sh.y += th;
            if !ev.schedule_label.is_empty() {
                sh.y += 3.0;
                let st = TextStyle::new(Role::Sans, 12.5, 600, pal.ink_muted);
                let txt = format!("窗口：{}", ev.schedule_label);
                let lines = sh.doc.layout(&[st.to_span(txt)], cw, 19.0, Align::Left);
                let h = lines.len() as f32 * 19.0;
                sh.doc.emit_lines(
                    &lines,
                    cx,
                    sh.y,
                    Tag::Section,
                    "rst-window",
                    pal.accent_soft,
                    2,
                );
                sh.y += h;
            }
            let cond = aihot::reset_condition(ev);
            if !cond.is_empty() {
                sh.y += 2.0;
                let st = TextStyle::new(Role::Sans, 12.0, 500, pal.ink_faint);
                let txt = format!("范围：{}", clip_text(&cond, 80));
                let lines = sh.doc.layout(&[st.to_span(txt)], cw, 18.5, Align::Left);
                let h = lines.len() as f32 * 18.5;
                sh.doc.emit_lines(
                    &lines,
                    cx,
                    sh.y,
                    Tag::Section,
                    "rst-scope",
                    pal.accent_soft,
                    2,
                );
                sh.y += h;
            }
            if !ev.redeem_before.is_empty() {
                sh.y += 2.0;
                let st = TextStyle::new(
                    Role::Sans,
                    12.0,
                    650,
                    if ev.redeem_expired {
                        pal.ink_faint
                    } else {
                        pal.tone(ToneRole::Warn).fg
                    },
                );
                let txt = if ev.redeem_expired {
                    format!("兑换截止 {}（已过期）", ev.redeem_before)
                } else {
                    format!("兑换截止 {}", ev.redeem_before)
                };
                let lines = sh.doc.layout(&[st.to_span(txt)], cw, 18.5, Align::Left);
                let h = lines.len() as f32 * 18.5;
                sh.doc.emit_lines(
                    &lines,
                    cx,
                    sh.y,
                    Tag::Section,
                    "rst-redeem",
                    pal.accent_soft,
                    2,
                );
                sh.y += h;
            }
            if !ev.exceptions.is_empty() && (!alert || rows.len() <= 4) {
                sh.y += 2.0;
                let st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
                let txt = format!("注意：{}", clip_text(&ev.exceptions, 70));
                let lines = sh.doc.layout(&[st.to_span(txt)], cw, 18.0, Align::Left);
                let h = lines.len() as f32 * 18.0;
                sh.doc.emit_lines(
                    &lines,
                    cx,
                    sh.y,
                    Tag::Section,
                    "rst-exc",
                    pal.accent_soft,
                    2,
                );
                sh.y += h;
            }
            if !ev.post_text.is_empty() {
                sh.y += 5.0;
                let st = TextStyle::new(Role::Sans, 12.5, 400, pal.ink_muted);
                let txt = clip_text(&ev.post_text, sum_max + 30);
                let lines = sh
                    .doc
                    .layout(&[st.to_span(txt)], cw - 14.0, 20.0, Align::Left);
                let h = lines.len() as f32 * 20.0;
                sh.doc.shape(
                    Tag::Section,
                    ShapeOp::round(cx, sh.y + 2.0, 3.0, h - 4.0, 1.5, pal.accent_line),
                );
                sh.doc.emit_lines(
                    &lines,
                    cx + 12.0,
                    sh.y,
                    Tag::Section,
                    "rst-post",
                    pal.accent_soft,
                    2,
                );
                sh.y += h;
            }
            if ci + 1 < chunk.len() {
                {
                    let cy = sh.y;
                    sh.y = with_divider(&mut sh, cy, cx, cw);
                }
            }
        }
        draw_footer(&mut sh, hint, "AIHOT · 额度重置");
        pages.push(finish_page(sh, dark)?);
    }
    Ok(pages)
}

// ===================== Token 羊毛（免费额度） =====================

pub fn layout_free_tokens_pages(
    doc: &FreeTokensDoc,
    deals: &[crate::freetokens::Deal],
    cfg: &Value,
    dark: bool,
) -> Result<Vec<Page>, String> {
    let book = fonts()?;
    if deals.is_empty() {
        return Err("empty deals".into());
    }
    let per_page = card_max_items(cfg);
    let total_pages = deals.len().div_ceil(per_page).max(1);
    let mut pages = Vec::new();
    let mut seen_per_cad: HashMap<String, usize> = HashMap::new();
    for (p, chunk) in deals.chunks(per_page).enumerate() {
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let title = "Token 羊毛 · 免费额度";
        let subtitle = if doc.updated_at.is_empty() {
            format!("共 {} 项活动 · 本页 {} 项", deals.len(), chunk.len())
        } else {
            format!("更新 {} · 共 {} 项活动", doc.updated_at, deals.len())
        };
        let head = CardHead {
            kicker_zh: "Token 羊毛",
            kicker_en: "FREE TOKENS",
            title,
            subtitle: &subtitle,
            badge: &badge,
            hint: "回复序号取领取链接 · 0 取全部链接",
            src_label: "AIHOT · Token 羊毛",
        };
        let mut sh = build_shell(book, &head, dark, Role::Serif)?;
        let pal = sh.pal();
        let cx = tok::CONTENT_X;
        let cw = tok::CONTENT_W;
        sh.y += 10.0;
        sh.doc.hline(Tag::Section, cx, cx + cw, sh.y, pal.hairline);
        sh.y += 14.0;
        let mut cur_cad: Option<String> = None;
        for (ci, deal) in chunk.iter().enumerate() {
            let no = p * per_page + ci + 1;
            if cur_cad.as_deref() != Some(deal.cadence.as_str()) {
                if cur_cad.is_some() {
                    sh.y += 12.0;
                }
                sh.sec += 1;
                let count = deals.iter().filter(|d| d.cadence == deal.cadence).count();
                let already = *seen_per_cad.get(&deal.cadence).unwrap_or(&0);
                let base_label = format!("{}可领", crate::freetokens::cadence_label(&deal.cadence));
                let label = if already > 0 {
                    format!("{base_label}（续）")
                } else {
                    base_label
                };
                let cnt = format!("{count} 项");
                sh.y += acumen_cards::folio::kit::section_head(
                    &mut sh.doc,
                    cx,
                    sh.y,
                    cw,
                    Some(sh.sec),
                    &label,
                    Some(&cnt),
                    Some("spark"),
                    sh.sec.min(9) as u16,
                );
                sh.y += 9.0;
                cur_cad = Some(deal.cadence.clone());
            }
            *seen_per_cad.entry(deal.cadence.clone()).or_insert(0) += 1;
            let top = sh.y;
            let no_st = TextStyle::new(Role::Mono, 12.5, 800, pal.accent_strong);
            let no_w = sh.doc.text_baseline(
                Tag::Section,
                cx,
                top + 14.5,
                &format!("{no:02}"),
                &no_st,
                "ft-no",
                2,
            );
            let mut mx = cx + no_w + 8.0;
            let prov = if deal.provider.is_empty() {
                &deal.title
            } else {
                &deal.provider
            };
            let prov_st = TextStyle::new(Role::Sans, 12.0, 700, pal.accent_strong);
            let avail = cw - no_w - 8.0;
            let p_txt =
                text::truncate_line(sh.doc.book, Role::Sans, 700, 12.0, 0.0, prov, avail * 0.42);
            let pw =
                sh.doc
                    .text_baseline(Tag::Section, mx, top + 14.5, &p_txt, &prov_st, "ft-prov", 2);
            mx += pw + 10.0;
            let tag = if deal.api.is_empty() {
                String::new()
            } else if deal.api_supported() {
                "支持 API".to_string()
            } else {
                "仅产品内".to_string()
            };
            if !tag.is_empty() {
                let (fg, bg, line) = if deal.api_supported() {
                    (pal.accent_strong, pal.accent_soft, pal.accent_line)
                } else {
                    (pal.ink_muted, pal.well, pal.hairline)
                };
                let ts = TextStyle::new(Role::Sans, 10.5, 700, fg);
                let tw = sh.doc.measure_style(&ts, &tag) + 12.0;
                if mx + tw < cx + cw - 70.0 {
                    sh.doc.panel(
                        Tag::Section,
                        mx,
                        top + 1.5,
                        tw,
                        17.0,
                        [r::FULL; 4],
                        bg,
                        line,
                    );
                    sh.doc.text_baseline(
                        Tag::Section,
                        mx + 6.0,
                        top + 13.8,
                        &tag,
                        &ts,
                        "ft-api",
                        2,
                    );
                    mx += tw + 8.0;
                }
            }
            let _ = mx;
            if !deal.amount.is_empty() {
                let amt_st = TextStyle::new(Role::Sans, 13.0, 800, pal.accent_strong);
                let amt = text::truncate_line(
                    sh.doc.book,
                    Role::Sans,
                    800,
                    13.0,
                    0.0,
                    &deal.amount,
                    avail * 0.4,
                );
                sh.doc.text_right(
                    Tag::Section,
                    cx + cw,
                    top + 14.5,
                    &amt,
                    &amt_st,
                    "ft-amount",
                    2,
                );
            }
            sh.y += 26.0;
            let t_st = TextStyle::new(Role::Sans, 14.5, 720, pal.ink);
            let lines = sh
                .doc
                .layout(&[t_st.to_span(deal.title.clone())], cw, 21.0, Align::Left);
            let th = lines.len() as f32 * 21.0;
            sh.doc.emit_lines(
                &lines,
                cx,
                sh.y,
                Tag::Section,
                "ft-title",
                pal.accent_soft,
                2,
            );
            sh.y += th;
            let mut sub_parts: Vec<String> = Vec::new();
            if !deal.threshold.is_empty() {
                sub_parts.push(format!("门槛：{}", clip_text(&deal.threshold, 30)));
            }
            if !deal.deadline.is_empty() {
                sub_parts.push(format!(
                    "截止 {}",
                    deal.deadline.replace("（北京时间）", "")
                ));
            } else if !deal.validity.is_empty() {
                sub_parts.push(format!("有效：{}", clip_text(&deal.validity, 22)));
            }
            if !sub_parts.is_empty() {
                sh.y += 2.0;
                let st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
                let txt = sub_parts.join(" · ");
                let lines = sh.doc.layout(&[st.to_span(txt)], cw, 18.0, Align::Left);
                let h = lines.len() as f32 * 18.0;
                sh.doc.emit_lines(
                    &lines,
                    cx,
                    sh.y,
                    Tag::Section,
                    "ft-meta",
                    pal.accent_soft,
                    2,
                );
                sh.y += h;
            }
            if !deal.how.is_empty() {
                sh.y += 3.0;
                let st = TextStyle::new(Role::Sans, 12.5, 400, pal.ink_muted);
                let lines = sh.doc.layout(
                    &[st.to_span(clip_text(&deal.how, 72))],
                    cw,
                    19.5,
                    Align::Left,
                );
                let h = lines.len() as f32 * 19.5;
                sh.doc
                    .emit_lines(&lines, cx, sh.y, Tag::Section, "ft-how", pal.accent_soft, 2);
                sh.y += h;
            }
            if ci + 1 < chunk.len() {
                if chunk
                    .get(ci + 1)
                    .map(|d| d.cadence == deal.cadence)
                    .unwrap_or(false)
                {
                    let cy = sh.y;
                    sh.y = with_divider(&mut sh, cy, cx, cw);
                } else {
                    sh.y += 6.0;
                }
            } else {
                sh.y += 4.0;
            }
        }
        draw_footer(
            &mut sh,
            "回复序号取领取链接 · 0 取全部链接",
            "AIHOT · Token 羊毛",
        );
        pages.push(finish_page(sh, dark)?);
    }
    Ok(pages)
}

// ===================== 行业数据月报 =====================

pub fn layout_research_card(
    doc: &crate::research::ResearchDoc,
    dark: bool,
) -> Result<Page, String> {
    let book = fonts()?;
    let title = if doc.period.is_empty() {
        "AI 行业数据月报".to_string()
    } else {
        format!("AI 行业数据月报 · {}", doc.period)
    };
    let subtitle = "公开动态 · 模型发布 · API 报价 · 免费额度";
    let head = CardHead {
        kicker_zh: "数据月报",
        kicker_en: "RESEARCH",
        title: &title,
        subtitle,
        badge: "",
        hint: "回复 1 取报告链接",
        src_label: "AIHOT · 行业数据月报",
    };
    let mut sh = build_shell(book, &head, dark, Role::Serif)?;
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    if !doc.intro.trim().is_empty() {
        sh.y += 12.0;
        let st = TextStyle::new(Role::Sans, 12.5, 400, pal.ink_muted);
        let lines = sh.doc.layout(
            &[st.to_span(clip_text(&doc.intro, 220))],
            cw,
            20.0,
            Align::Left,
        );
        let h = lines.len() as f32 * 20.0;
        sh.doc.emit_lines(
            &lines,
            cx,
            sh.y,
            Tag::Section,
            "rs-intro",
            pal.accent_soft,
            2,
        );
        sh.y += h;
    }
    for sec in &doc.sections {
        if sec.title.contains("回答提示") {
            continue;
        }
        let show_stats = !sec.stats.is_empty() && !sec.title.contains("更新记录");
        if sec.paragraphs.is_empty() && sec.stats.is_empty() && sec.items.is_empty() {
            continue;
        }
        sh.sec += 1;
        sh.y += 16.0;
        let cnt = if !sec.items.is_empty() {
            format!("{} 项", sec.items.len())
        } else if !sec.stats.is_empty() {
            format!("{} 项数据", sec.stats.len())
        } else {
            String::new()
        };
        let cnt_ref = if cnt.is_empty() {
            None
        } else {
            Some(cnt.as_str())
        };
        sh.y += acumen_cards::folio::kit::section_head(
            &mut sh.doc,
            cx,
            sh.y,
            cw,
            Some(sh.sec),
            &sec.title,
            cnt_ref,
            Some("chart"),
            sh.sec.min(9) as u16,
        );
        sh.y += 9.0;
        if let Some(p) = sec.paragraphs.first() {
            let st = TextStyle::new(Role::Sans, 12.5, 450, pal.ink_muted);
            let lines = sh
                .doc
                .layout(&[st.to_span(clip_text(p, 150))], cw, 20.0, Align::Left);
            let h = lines.len() as f32 * 20.0;
            sh.doc
                .emit_lines(&lines, cx, sh.y, Tag::Section, "rs-p", pal.accent_soft, 2);
            sh.y += h + 7.0;
        }
        if show_stats {
            let stats: Vec<&crate::research::ResearchStat> = sec.stats.iter().take(6).collect();
            let cols = 2usize;
            let rows = stats.len().div_ceil(cols);
            let cell_w = (cw - 1.0) / 2.0;
            let row_h = 21.0;
            let panel_h = rows as f32 * row_h + 16.0;
            sh.doc.panel(
                Tag::Section,
                cx,
                sh.y,
                cw,
                panel_h,
                [10.0; 4],
                pal.well,
                pal.hairline,
            );
            sh.doc.vline(
                Tag::Section,
                cx + cell_w,
                sh.y + 1.0,
                sh.y + panel_h - 1.0,
                pal.hairline_soft,
            );
            for (i, st) in stats.iter().enumerate() {
                let r = i / cols;
                let c = i % cols;
                let x = cx + c as f32 * (cell_w + 1.0) + 10.0;
                let y = sh.y + 8.0 + r as f32 * row_h;
                let lab_st = TextStyle::new(Role::Sans, 11.5, 550, pal.ink_muted);
                let val_st = TextStyle::new(Role::Mono, 12.0, 750, pal.accent_strong);
                let vw = sh.doc.measure_style(&val_st, &st.value);
                let lab = text::truncate_line(
                    sh.doc.book,
                    Role::Sans,
                    550,
                    11.5,
                    0.0,
                    &st.label,
                    cell_w - 22.0 - vw - 8.0,
                );
                sh.doc
                    .text_baseline(Tag::Section, x, y + 14.0, &lab, &lab_st, "rs-k", 3);
                sh.doc.text_baseline(
                    Tag::Section,
                    x + cell_w - 20.0 - vw,
                    y + 14.0,
                    &st.value,
                    &val_st,
                    "rs-v",
                    3,
                );
            }
            sh.y += panel_h + 8.0;
        }
        for it in sec.items.iter().take(3) {
            let mut parts: Vec<String> = Vec::new();
            parts.push(it.text.clone());
            if !it.meta.is_empty() {
                parts.push(it.meta.join(" · "));
            }
            let st = TextStyle::new(Role::Sans, 12.0, 500, pal.ink_muted);
            let txt = clip_text(&format!("• {}", parts.join(" · ")), 64);
            let lines = sh.doc.layout(&[st.to_span(txt)], cw, 19.0, Align::Left);
            let h = lines.len() as f32 * 19.0;
            sh.doc.emit_lines(
                &lines,
                cx,
                sh.y,
                Tag::Section,
                "rs-item",
                pal.accent_soft,
                3,
            );
            sh.y += h + 2.0;
        }
    }
    draw_footer(&mut sh, "回复 1 取报告链接", "AIHOT · 行业数据月报");
    finish_page(sh, dark)
}

// ===================== 渲染与发送 =====================

#[allow(dead_code)]
pub fn page_audit(page: &Page) -> Vec<Violation> {
    audit_page(page)
}

pub fn page_scale(page: &Page, requested: f64) -> f64 {
    let est_h = (page.height as f64).max(400.0);
    let max_s = (PIXEL_BUDGET / (tok::CARD_WIDTH as f64 * est_h)).sqrt();
    let s = requested.clamp(1.0, 4.0).min(max_s).clamp(1.0, 4.0);
    ((s * 100.0).floor() / 100.0).max(1.0)
}

pub fn render_page_png(page: &Page, scale: f64) -> Result<Vec<u8>, String> {
    let book = fonts()?;
    render_png(page, book, scale as f32)
}

#[allow(dead_code)]
pub fn page_mirror_html(page: &Page, dark: bool, kicker_en: &str) -> String {
    let pal = Theme::by(dark).pal;
    page_html(
        page,
        &pal,
        &MirrorOpts {
            dark,
            kicker_en,
            animate: false,
        },
    )
}

#[derive(Debug, Default)]
pub struct DeliveryOutcome {
    pub message_ids: Vec<String>,
    pub pages_sent: usize,
    pub complete: bool,
}

impl DeliveryOutcome {
    pub fn sent(&self) -> bool {
        !self.message_ids.is_empty()
    }
}

pub async fn send_text_target(
    ctx: &PluginContext,
    target: &Target,
    text: &str,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let value = ctx.send_to_explicit(target, text, reply_to, op_id).await?;
    if value.get("status").and_then(Value::as_str) == Some("failed") {
        return Err(ProtoError::new("send_failed", "发送回执标记为失败"));
    }
    Ok(value)
}

pub async fn send_forward_target(
    ctx: &PluginContext,
    target: &Target,
    xml: &str,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let mut params = Value::Object(target.params());
    if let Some(obj) = params.as_object_mut() {
        obj.insert("content".into(), json!(xml));
        obj.insert("text".into(), json!(""));
        if let Some(r) = reply_to {
            obj.insert("reply_to".into(), json!(r));
        }
        if !op_id.is_empty() {
            obj.insert("op_id".into(), json!(op_id));
        }
    }
    let value = ctx.call_timeout("send_message", params, 25_000).await?;
    if value.get("status").and_then(Value::as_str) == Some("failed") {
        return Err(ProtoError::new("send_failed", "合并转发回执标记为失败"));
    }
    Ok(value)
}

fn receipt_ids(receipt: &Value) -> Vec<String> {
    let mut ids: Vec<String> = receipt
        .get("message_ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty()
        && let Some(id) = receipt
            .get("message_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    {
        ids.push(id.to_string());
    }
    ids
}

pub fn card_item_json(no: usize, title: &str, summary: &str, link: &str, original: &str) -> Value {
    json!({"no": no, "title": title, "summary": summary, "link": link, "original": original})
}

pub fn item_to_card_json(no: usize, item: &Item, fallback_link: &str) -> Value {
    let link = if item.link.is_empty() {
        fallback_link
    } else {
        item.link.as_str()
    };
    card_item_json(
        no,
        &item.title,
        &clip_text(&item.summary, 160),
        link,
        &item.original,
    )
}

struct CardRegistrar {
    cards: BTreeMap<String, Value>,
    batches: BTreeMap<String, Value>,
    all_items: Vec<Value>,
    page: usize,
    target: Target,
    title: String,
    batch_key: String,
    total_pages: usize,
    now: i64,
}

/// KV 单值上限 512KB：按序列化体积收缩，保留最近记录，避免静默写入失败导致引用提取失效。
fn shrink_kv_map(
    map: &mut BTreeMap<String, Value>,
    at_key: &str,
    max_bytes: usize,
    min_keep: usize,
) {
    loop {
        let size = serde_json::to_string(map).map(|s| s.len()).unwrap_or(0);
        if size <= max_bytes || map.len() <= min_keep {
            break;
        }
        let oldest = map
            .iter()
            .min_by_key(|(_, v)| v.get(at_key).and_then(Value::as_i64).unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

impl CardRegistrar {
    async fn new(
        ctx: &PluginContext,
        target: &Target,
        title: &str,
        batch_key: &str,
        total_pages: usize,
    ) -> Self {
        let mut cards: BTreeMap<String, Value> = ctx
            .kv_get("cards")
            .await
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let mut batches: BTreeMap<String, Value> = ctx
            .kv_get("card_batches")
            .await
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let now = cfg::now_secs();
        cards.retain(|_, v| v.get("at").and_then(Value::as_i64).unwrap_or(0) >= now - 14 * 86400);
        batches.retain(|_, v| v.get("at").and_then(Value::as_i64).unwrap_or(0) >= now - 7 * 86400);
        shrink_kv_map(&mut cards, "at", 360 * 1024, 8);
        shrink_kv_map(&mut batches, "at", 120 * 1024, 2);
        Self {
            cards,
            batches,
            all_items: Vec::new(),
            page: 0,
            target: target.clone(),
            title: title.to_string(),
            batch_key: batch_key.to_string(),
            total_pages,
            now,
        }
    }

    async fn record(&mut self, ctx: &PluginContext, ids: &[String], items: Vec<Value>) {
        self.page += 1;
        self.all_items.extend(items.iter().cloned());
        for id in ids {
            let ns_key = if self.target.login_id.is_empty() {
                format!("{}:{}:{}", self.target.platform, self.target.channel_id, id)
            } else {
                format!(
                    "{}:{}:{}:{}",
                    self.target.platform, self.target.login_id, self.target.channel_id, id
                )
            };
            self.cards.insert(
                ns_key,
                json!({
                    "at": self.now, "message_id": id, "channel_id": self.target.channel_id,
                    "platform": self.target.platform, "login_id": self.target.login_id,
                    "group_id": if self.target.kind == "group" { Some(self.target.channel_id.as_str()) } else { None },
                    "title": self.title, "batch": self.batch_key, "page": self.page, "pages": self.total_pages,
                    "items": items,
                }),
            );
        }
        self.batches.insert(
            self.batch_key.clone(),
            json!({
                "at": self.now, "title": self.title, "platform": self.target.platform,
                "channel_id": self.target.channel_id, "items": self.all_items,
            }),
        );
        shrink_kv_map(&mut self.cards, "at", 360 * 1024, 8);
        shrink_kv_map(&mut self.batches, "at", 120 * 1024, 2);
        let _ = ctx.kv_set("cards", json!(self.cards)).await;
        let _ = ctx.kv_set("card_batches", json!(self.batches)).await;
    }
}

fn prune_card_files(ctx: &PluginContext) {
    let dir = ctx.data_dir().join("out/cards");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for e in entries.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        let Ok(mt) = meta.modified() else { continue };
        if now
            .duration_since(mt)
            .map(|d| d.as_secs() > 1800)
            .unwrap_or(false)
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn unique_stamp() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}

fn write_png_to(ctx: &PluginContext, rel_dest: &str, png: &[u8]) -> Result<(), String> {
    let dest = ctx.data_dir().join(rel_dest);
    let parent = dest.parent().ok_or("卡片路径无父目录")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("创建卡片目录失败：{e}"))?;
    std::fs::write(&dest, png).map_err(|e| format!("写入卡片失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

async fn push_page_png(
    ctx: &PluginContext,
    cfg: &Value,
    page: &Page,
    kicker_en: &str,
    file_prefix: &str,
    send_name: &str,
    target: &Target,
    reply_to: Option<&str>,
    page_op: &str,
) -> Result<Vec<String>, ProtoError> {
    let violations = audit_page(page);
    if !violations.is_empty() {
        ctx.log(
            "warn",
            &format!(
                "ai-news card layout audit: {} violation(s), first={:?}",
                violations.len(),
                violations[0]
            ),
        );
    }
    let _ = kicker_en;
    let scale = page_scale(page, card_scale(cfg));
    let png = render_page_png(page, scale).map_err(|e| ProtoError::new("render_failed", e))?;
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let rel = format!("out/cards/{file_prefix}-{}-{seq}.png", unique_stamp());
    write_png_to(ctx, &rel, &png).map_err(|e| ProtoError::new("io", e))?;
    let receipt = ctx
        .send_file_explicit(
            target,
            &rel,
            send_name,
            "image/png",
            true,
            reply_to,
            page_op,
        )
        .await;
    // 宿主读完并返回回执后即可清理一次性卡片文件
    let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    let receipt = receipt?;
    let ids = receipt_ids(&receipt);
    if ids.is_empty() {
        return Err(ProtoError::new("send_no_id", "图片发送回执没有 message id"));
    }
    Ok(ids)
}

pub struct BuiltPages {
    pub pages: Vec<Page>,
    pub page_items: Vec<Vec<Value>>,
    pub kicker_en: String,
}

/// 统一分页发送：逐页出图、发送、登记引用提取索引。
pub async fn deliver_pages(
    ctx: &PluginContext,
    cfg: &Value,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
    title: &str,
    built: BuiltPages,
) -> Result<DeliveryOutcome, ProtoError> {
    let total_pages = built.pages.len();
    let mut outcome = DeliveryOutcome {
        message_ids: Vec::new(),
        pages_sent: 0,
        complete: true,
    };
    let mut reg =
        CardRegistrar::new(ctx, target, title, &format!("batch-{op_id}"), total_pages).await;
    for (p, page) in built.pages.iter().enumerate() {
        let page_op = format!("{op_id}:p{p}");
        let res = push_page_png(
            ctx,
            cfg,
            page,
            &built.kicker_en,
            "card",
            "ai-news.png",
            target,
            if p == 0 { reply_to } else { None },
            &page_op,
        )
        .await;
        match res {
            Ok(ids) => {
                outcome.message_ids.extend(ids.iter().cloned());
                outcome.pages_sent += 1;
                let items = built.page_items.get(p).cloned().unwrap_or_default();
                reg.record(ctx, &ids, items).await;
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!("news card page {} failed: {}", p + 1, e.code),
                );
                outcome.complete = false;
                break;
            }
        }
    }
    prune_card_files(ctx);
    if outcome.message_ids.is_empty() {
        return Err(ProtoError::new("card_failed", "all card pages failed"));
    }
    Ok(outcome)
}

/// 兼容旧接口：条目卡片分页发送。
pub async fn send_items_card_pages(
    ctx: &PluginContext,
    cfg: &Value,
    kicker_zh: &str,
    kicker_en: &str,
    title: &str,
    items: &[Item],
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
    src_label: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    if items.is_empty() {
        return Err(ProtoError::new("bad_params", "no items"));
    }
    let card = ItemsCard {
        kicker_zh: kicker_zh.to_string(),
        kicker_en: kicker_en.to_string(),
        title: title.to_string(),
        items: items.to_vec(),
        src_label: src_label.to_string(),
        hint: None,
    };
    let pages = layout_items_pages(&card, cfg, is_night(cfg))
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let per_page = card_max_items(cfg);
    let page_items: Vec<Vec<Value>> = items
        .chunks(per_page)
        .enumerate()
        .map(|(p, chunk)| {
            chunk
                .iter()
                .enumerate()
                .map(|(i, it)| item_to_card_json(p * per_page + i + 1, it, ""))
                .collect()
        })
        .collect();
    deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        title,
        BuiltPages {
            pages,
            page_items,
            kicker_en: kicker_en.to_string(),
        },
    )
    .await
}

pub async fn send_report_cards(
    ctx: &PluginContext,
    cfg: &Value,
    report: &Report,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let dark = is_night(cfg);
    let pages =
        layout_report_pages(report, cfg, dark).map_err(|e| ProtoError::new("render_failed", e))?;
    let budget = if report.kind == "daily" {
        cfg_u64(cfg, "daily_max_blocks", 12).clamp(1, 60)
    } else {
        cfg_u64(cfg, "period_max_items", 18).clamp(1, 80)
    };
    let (groups, _) = aihot::report_selection(report, budget as usize);
    let mut flat: Vec<(usize, Item)> = Vec::new();
    for (_, _, rows) in &groups {
        for (no, it, _) in rows {
            flat.push((*no, it.clone()));
        }
    }
    let per_page = card_max_items(cfg);
    let page_items: Vec<Vec<Value>> = flat
        .chunks(per_page)
        .map(|chunk| {
            chunk
                .iter()
                .map(|(no, it)| item_to_card_json(*no, it, &report.link))
                .collect()
        })
        .collect();
    let out = deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        &report.label,
        BuiltPages {
            pages,
            page_items,
            kicker_en: report.kicker_en.clone(),
        },
    )
    .await?;
    if out.sent() && !out.complete {
        return Err(ProtoError::new(
            "card_partial",
            "report card partially sent",
        ));
    }
    Ok(out)
}

pub async fn send_hot_cards(
    ctx: &PluginContext,
    cfg: &Value,
    topics: &[HotTopicView],
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let pages = layout_hot_pages(topics, cfg, is_night(cfg))
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let shown: Vec<&HotTopicView> = topics.iter().take(20).collect();
    let per_page = card_max_items(cfg);
    let page_items: Vec<Vec<Value>> = shown
        .chunks(per_page)
        .map(|chunk| {
            chunk
                .iter()
                .map(|t| {
                    card_item_json(t.rank as usize, &t.title, &t.summary, &t.link, &t.original)
                })
                .collect()
        })
        .collect();
    let out = deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        "AIHOT 热点榜",
        BuiltPages {
            pages,
            page_items,
            kicker_en: "AI HOTLIST".into(),
        },
    )
    .await?;
    if out.sent() && !out.complete {
        return Err(ProtoError::new("card_partial", "hot card partially sent"));
    }
    Ok(out)
}

pub async fn send_story_card(
    ctx: &PluginContext,
    cfg: &Value,
    rank: u64,
    topic: &HotTopicView,
    story_value: Option<&Value>,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let story = story_value.map(aihot::parse_story);
    let page = layout_story_card(rank, topic, story.as_ref(), cfg, is_night(cfg))
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let title = story
        .as_ref()
        .map(|s| s.title.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| topic.title.clone());
    let link = story
        .as_ref()
        .map(|s| s.link.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| topic.link.clone());
    let first_summary = story
        .as_ref()
        .map(|s| clip_text(&s.digest, 160))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| clip_text(&topic.summary, 160));
    deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        &title,
        BuiltPages {
            pages: vec![page],
            page_items: vec![vec![card_item_json(
                1,
                &title,
                &first_summary,
                &link,
                &story
                    .as_ref()
                    .map(|s| s.original.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| topic.original.clone()),
            )]],
            kicker_en: "STORY BRIEF".into(),
        },
    )
    .await
}

/// 榜单表格卡（模型榜/价格榜/性价比/开源/国产/厂商/厂商详情/型号详情）统一入口。
pub async fn send_board_card(
    ctx: &PluginContext,
    cfg: &Value,
    table: &BoardTable,
    title: &str,
    kicker_zh: &str,
    kicker_en: &str,
    subtitle: &str,
    intro: Option<&str>,
    src_label: &str,
    caption: &str,
    fallback_link: &str,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let card = BoardCard {
        table,
        title: title.to_string(),
        kicker_zh,
        kicker_en,
        subtitle: subtitle.to_string(),
        intro: intro.map(str::to_string),
        src_label,
        hint: "回复序号取模型链接 · 0 取全部",
        fallback_link,
        caption: caption.to_string(),
    };
    let page =
        layout_board_card(&card, is_night(cfg)).map_err(|e| ProtoError::new("render_failed", e))?;
    let items: Vec<Value> = table
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let cells: Vec<String> = table
                .cols
                .iter()
                .zip(r.cells.iter())
                .filter(|(_, v)| !v.is_empty() && v.as_str() != "—")
                .map(|(c, v)| format!("{} {}", c.label, v))
                .collect();
            let title_ex = if r.provider.is_empty() {
                r.name.clone()
            } else {
                format!("{}（{}）", r.name, r.provider)
            };
            let link = if r.link.is_empty() {
                fallback_link
            } else {
                r.link.as_str()
            };
            card_item_json(i + 1, &title_ex, &cells.join(" · "), link, "")
        })
        .collect();
    deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        title,
        BuiltPages {
            pages: vec![page],
            page_items: vec![items],
            kicker_en: kicker_en.to_string(),
        },
    )
    .await
}

pub async fn send_model_detail_card(
    ctx: &PluginContext,
    cfg: &Value,
    detail: &ModelDetail,
    fallback_link: &str,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let page = layout_model_detail_card(detail, fallback_link, is_night(cfg))
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let name = detail
        .title
        .split(" 评测")
        .next()
        .unwrap_or(&detail.title)
        .trim()
        .to_string();
    let link = if detail.link.is_empty() {
        fallback_link
    } else {
        detail.link.as_str()
    };
    deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        &name,
        BuiltPages {
            pages: vec![page],
            page_items: vec![vec![card_item_json(
                1,
                &name,
                &clip_text(&detail.intro, 160),
                link,
                "",
            )]],
            kicker_en: "MODEL DOSSIER".into(),
        },
    )
    .await
}

pub async fn send_provider_card(
    ctx: &PluginContext,
    cfg: &Value,
    detail: &ProviderDetail,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let page = layout_provider_card(detail, is_night(cfg))
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let Some(table) = detail.table.as_ref() else {
        return Err(ProtoError::new("bad_params", "empty provider"));
    };
    let name = detail
        .title
        .split(" 大模型")
        .next()
        .unwrap_or(&detail.title)
        .trim()
        .to_string();
    let items: Vec<Value> = table
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let cells: Vec<String> = table
                .cols
                .iter()
                .zip(r.cells.iter())
                .map(|(c, v)| format!("{} {}", c.label, v))
                .collect();
            card_item_json(i + 1, &r.name, &cells.join(" · "), &r.link, "")
        })
        .collect();
    deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        &name,
        BuiltPages {
            pages: vec![page],
            page_items: vec![items],
            kicker_en: "PROVIDER".into(),
        },
    )
    .await
}

pub async fn send_reset_cards(
    ctx: &PluginContext,
    cfg: &Value,
    sections: &[(String, Vec<ResetEventView>, String)],
    title: &str,
    subtitle: &str,
    alert: bool,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let pages = layout_reset_pages(sections, title, subtitle, cfg, is_night(cfg), alert)
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let mut rows: Vec<(String, ResetEventView, String)> = Vec::new();
    for (provider, events, home) in sections {
        for ev in events {
            rows.push((provider.clone(), ev.clone(), home.clone()));
        }
    }
    let per_page = card_max_items(cfg);
    let page_items: Vec<Vec<Value>> = rows
        .chunks(per_page)
        .enumerate()
        .map(|(p, chunk)| {
            chunk
                .iter()
                .enumerate()
                .map(|(i, (provider, ev, home))| {
                    let link = if ev.link.is_empty() {
                        home.as_str()
                    } else {
                        ev.link.as_str()
                    };
                    let sum = if !ev.post_text.is_empty() {
                        clip_text(&ev.post_text, 160)
                    } else {
                        ev.schedule_label.clone()
                    };
                    card_item_json(
                        p * per_page + i + 1,
                        &format!("{provider} · {}", ev.title),
                        &sum,
                        link,
                        &ev.post_url,
                    )
                })
                .collect()
        })
        .collect();
    let out = deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        title,
        BuiltPages {
            pages,
            page_items,
            kicker_en: "RATE LIMITS".into(),
        },
    )
    .await?;
    if out.sent() && !out.complete {
        return Err(ProtoError::new("card_partial", "reset card partially sent"));
    }
    Ok(out)
}

pub async fn send_free_tokens_card(
    ctx: &PluginContext,
    cfg: &Value,
    doc: &FreeTokensDoc,
    deals: &[crate::freetokens::Deal],
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let pages = layout_free_tokens_pages(doc, deals, cfg, is_night(cfg))
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let per_page = card_max_items(cfg);
    let page_items: Vec<Vec<Value>> = deals
        .chunks(per_page)
        .enumerate()
        .map(|(p, chunk)| {
            chunk
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let link = if !d.claim_url.is_empty() {
                        d.claim_url.as_str()
                    } else {
                        d.detail_url.as_str()
                    };
                    let mut sum = Vec::new();
                    if !d.amount.is_empty() {
                        sum.push(d.amount.clone());
                    }
                    if !d.threshold.is_empty() {
                        sum.push(format!("门槛：{}", d.threshold));
                    }
                    if !d.deadline.is_empty() {
                        sum.push(format!("截止 {}", d.deadline));
                    }
                    card_item_json(
                        p * per_page + i + 1,
                        &d.title,
                        &sum.join(" · "),
                        link,
                        &d.detail_url,
                    )
                })
                .collect()
        })
        .collect();
    let out = deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        "Token 羊毛",
        BuiltPages {
            pages,
            page_items,
            kicker_en: "FREE TOKENS".into(),
        },
    )
    .await?;
    if out.sent() && !out.complete {
        return Err(ProtoError::new(
            "card_partial",
            "free tokens card partially sent",
        ));
    }
    Ok(out)
}

pub async fn send_research_card(
    ctx: &PluginContext,
    cfg: &Value,
    doc: &crate::research::ResearchDoc,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let page = layout_research_card(doc, is_night(cfg))
        .map_err(|e| ProtoError::new("render_failed", e))?;
    let link = if doc.page_url.is_empty() {
        "https://aihot.news/research".to_string()
    } else {
        doc.page_url.clone()
    };
    let items = vec![card_item_json(
        1,
        &doc.title,
        &clip_text(&doc.intro, 160),
        &link,
        &doc.csv_url,
    )];
    deliver_pages(
        ctx,
        cfg,
        target,
        reply_to,
        op_id,
        "AI 行业数据月报",
        BuiltPages {
            pages: vec![page],
            page_items: vec![items],
            kicker_en: "RESEARCH".into(),
        },
    )
    .await
}

// ===================== 热点文本块（兜底） =====================

pub fn hot_blocks(topics: &[HotTopicView]) -> Vec<String> {
    topics
        .iter()
        .take(20)
        .map(|t| {
            let mut s = format!("#{} {}", t.rank, t.title);
            if t.source_count > 0 || t.participant_count > 0 {
                let mut heat = Vec::new();
                if t.source_count > 0 {
                    heat.push(format!("{} 家信源", t.source_count));
                }
                if t.participant_count > 0 {
                    heat.push(format!("{} 人讨论", t.participant_count));
                }
                s.push_str(&format!("\n{}", heat.join(" · ")));
            }
            if !t.summary.is_empty() {
                s.push_str(&format!("\n{}", clip_text(&t.summary, 140)));
            }
            if !t.link.is_empty() {
                s.push_str(&format!("\n{}", t.link));
            }
            s
        })
        .collect()
}

// ===================== 引用提取 =====================

fn parse_request(text: &str) -> Option<Vec<usize>> {
    let trimmed = text.trim();
    let mut cleaned = trimmed;
    if let Some(rest) = trimmed.strip_prefix('@')
        && let Some((_, tail)) = rest.split_once(char::is_whitespace)
    {
        cleaned = tail.trim();
    }
    if cleaned.is_empty() {
        return None;
    }
    let mut out: Vec<usize> = Vec::new();
    for part in cleaned.split([',', '，', '、', ' ']) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part == "0" {
            return Some(vec![0]);
        }
        if let Some((a, b)) = part.split_once('-') {
            let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) else {
                return None;
            };
            if a == 0 || b < a || b > 500 {
                return None;
            }
            out.extend(a..=b);
        } else {
            let n = part.parse::<usize>().ok()?;
            if n == 0 || n > 500 {
                return None;
            }
            out.push(n);
        }
    }
    out.dedup();
    if out.is_empty() { None } else { Some(out) }
}

fn pack_blocks_to_chunks(header: &str, blocks: &[String], max_chars: usize) -> Vec<String> {
    let budget = max_chars
        .saturating_sub(header.chars().count() + 14)
        .max(200);
    let mut groups: Vec<String> = Vec::new();
    let mut cur = String::new();
    for block in blocks {
        let parts = if block.chars().count() > budget {
            split_chars(block, budget)
        } else {
            vec![block.clone()]
        };
        for part in parts {
            if !cur.is_empty() && cur.chars().count() + part.chars().count() + 2 > budget {
                groups.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(&part);
        }
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    let total = groups.len();
    groups
        .into_iter()
        .enumerate()
        .map(|(i, g)| {
            if total == 1 {
                format!("{header}\n\n{g}")
            } else {
                format!("{header}（{}/{}）\n\n{g}", i + 1, total)
            }
        })
        .collect()
}

fn split_chars(s: &str, size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut n = 0usize;
    for ch in s.chars() {
        cur.push(ch);
        n += 1;
        if n >= size {
            out.push(std::mem::take(&mut cur));
            n = 0;
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn item_link(item: &Value, show_original: bool) -> String {
    let link = item.get("link").and_then(Value::as_str).unwrap_or("");
    let original = item.get("original").and_then(Value::as_str).unwrap_or("");
    if !link.is_empty() {
        link.to_string()
    } else if show_original {
        original.to_string()
    } else {
        String::new()
    }
}

pub async fn extract_reply(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    text: &str,
) -> Option<Vec<String>> {
    let reply_id = event.reply_to.as_deref().filter(|s| !s.is_empty())?;
    let requests = parse_request(text)?;
    let cards: BTreeMap<String, Value> = ctx
        .kv_get("cards")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let bare_ch = cfg::strip_peer(&event.channel_id);
    let mut matched: Option<&Value> = None;
    for v in cards.values() {
        if v.get("message_id").and_then(Value::as_str) == Some(reply_id) {
            if matched.is_none() {
                matched = Some(v);
            }
            let ch = v.get("channel_id").and_then(Value::as_str).unwrap_or("");
            if ch == event.channel_id
                || ch == bare_ch
                || v.get("group_id").and_then(Value::as_str) == event.group_id.as_deref()
            {
                matched = Some(v);
                break;
            }
        }
    }
    let entry = matched?;
    let show_original = cfg_bool(cfg, "show_original_link", true);
    let title = entry
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("AI 资讯");
    let batches: BTreeMap<String, Value> = ctx
        .kv_get("card_batches")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let group_items: Vec<Value> = entry
        .get("batch")
        .and_then(Value::as_str)
        .and_then(|bk| batches.get(bk))
        .and_then(|b| b.get("items").and_then(Value::as_array).cloned())
        .unwrap_or_else(|| {
            entry
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        });
    if group_items.is_empty() {
        return Some(vec!["这张卡片没有可提取的条目。".into()]);
    }
    let sorted_by_no = |items: &mut Vec<Value>| {
        items.sort_by_key(|v| v.get("no").and_then(Value::as_u64).unwrap_or(0))
    };

    if requests == vec![0] {
        let mut all = group_items.clone();
        sorted_by_no(&mut all);
        let mut lines = Vec::new();
        for (i, it) in all.iter().enumerate() {
            let no = it
                .get("no")
                .and_then(Value::as_u64)
                .unwrap_or((i + 1) as u64);
            let t = it.get("title").and_then(Value::as_str).unwrap_or("");
            let link = item_link(it, show_original);
            if link.is_empty() {
                continue;
            }
            let mut line = format!("{no:02}. {}\n{link}", clip_text(t, 34));
            let original = it.get("original").and_then(Value::as_str).unwrap_or("");
            if show_original && !original.is_empty() && original != link {
                line.push_str(&format!("\n原文：{original}"));
            }
            lines.push(line);
        }
        let chunks = pack_blocks_to_chunks(&format!("{title} · 全部链接"), &lines, 2800);
        return Some(chunks);
    }

    let mut picked: Vec<Value> = Vec::new();
    let mut max_no = 0usize;
    for (i, it) in group_items.iter().enumerate() {
        let n = it
            .get("no")
            .and_then(Value::as_u64)
            .map(|x| x as usize)
            .unwrap_or(i + 1);
        if n > max_no {
            max_no = n;
        }
    }
    for n in requests {
        let found = group_items.iter().enumerate().find(|(i, it)| {
            it.get("no")
                .and_then(Value::as_u64)
                .map(|x| x as usize)
                .unwrap_or(i + 1)
                == n
        });
        if let Some((_, it)) = found
            && !picked
                .iter()
                .any(|p| p.get("title") == it.get("title") && p.get("no") == it.get("no"))
        {
            picked.push(it.clone());
        }
    }
    if picked.is_empty() {
        return Some(vec![format!(
            "这张卡片有效序号为 1–{max_no}，回复 0 可取全部链接。"
        )]);
    }
    picked.sort_by_key(|it| it.get("no").and_then(Value::as_u64).unwrap_or(0));
    let blocks: Vec<String> = picked
        .iter()
        .map(|it| {
            let n = it.get("no").and_then(Value::as_u64).unwrap_or(0);
            let t = it.get("title").and_then(Value::as_str).unwrap_or("");
            let mut s = format!("{n:02}. {t}");
            let link = it.get("link").and_then(Value::as_str).unwrap_or("");
            if !link.is_empty() {
                s.push_str(&format!("\n🔗 AIHOT：{link}"));
            }
            let original = it.get("original").and_then(Value::as_str).unwrap_or("");
            if show_original && !original.is_empty() && original != link {
                s.push_str(&format!("\n📄 原文：{original}"));
            }
            let summary = it.get("summary").and_then(Value::as_str).unwrap_or("");
            if !summary.is_empty() {
                s.push_str(&format!("\n{}", clip_text(summary, 160)));
            }
            s
        })
        .collect();
    Some(pack_blocks_to_chunks(title, &blocks, 2800))
}

// ===================== 纯文本 / 合并转发兜底 =====================

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn build_forward_xml(nodes: &[String], title: &str) -> String {
    let mut out = String::from("<message forward='true'>");
    let name = xml_escape(&clip_text(title, 20));
    for n in nodes {
        out.push_str(&format!(
            "<message><author id=\"acumen\" name=\"{}\"/>{}</message>",
            name,
            xml_escape(n)
        ));
    }
    out.push_str("</message>");
    out
}

pub async fn send_fallback(
    ctx: &PluginContext,
    cfg: &Value,
    target: &Target,
    title: &str,
    blocks: &[String],
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<(), ProtoError> {
    if blocks.is_empty() {
        return Err(ProtoError::new("bad_params", "empty fallback"));
    }
    let full_text = format!(
        "{title}\n\n{}\n\n共 {} 条 · 知微 AI 资讯",
        blocks.join("\n\n"),
        blocks.len()
    );
    let threshold = cfg_u64(cfg, "forward_threshold_chars", 500) as usize;
    if threshold > 0 && full_text.chars().count() > threshold {
        let node_max = cfg_u64(cfg, "forward_node_chars", 300).clamp(80, 2000) as usize;
        let mut nodes: Vec<String> = Vec::new();
        let mut cur = String::new();
        for block in blocks {
            if block.chars().count() > node_max {
                if !cur.is_empty() {
                    nodes.push(std::mem::take(&mut cur));
                }
                for part in split_chars(block, node_max) {
                    nodes.push(part);
                }
                continue;
            }
            if !cur.is_empty() && cur.chars().count() + block.chars().count() + 2 > node_max {
                nodes.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(block);
        }
        if !cur.is_empty() {
            nodes.push(cur);
        }
        let xml = build_forward_xml(&nodes, title);
        if xml.chars().count() <= 19_000 {
            let fwd_op = format!("{op_id}:fwd");
            match send_forward_target(ctx, target, &xml, reply_to, &fwd_op).await {
                Ok(_) => return Ok(()),
                Err(e) => {
                    if e.code == "send_unknown" {
                        return Err(e);
                    }
                    ctx.log(
                        "warn",
                        &format!("forward send failed ({}), falling back to segments", e.code),
                    );
                }
            }
        }
    }
    let chunks = pack_blocks_to_chunks(title, blocks, 2800);
    for (i, chunk) in chunks.iter().enumerate() {
        send_text_target(
            ctx,
            target,
            chunk,
            if i == 0 { reply_to } else { None },
            &format!("{op_id}:seg{i}"),
        )
        .await?;
    }
    Ok(())
}

pub fn items_fallback_blocks(items: &[Item], cfg: &Value) -> Vec<String> {
    items
        .iter()
        .enumerate()
        .map(|(i, it)| aihot::item_block(i + 1, it, cfg, true))
        .collect()
}

// ===================== 离屏夹具 / 审计 / 基准测试 =====================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{self, BoardKind};
    use crate::freetokens::{Deal, parse_free_tokens};
    use crate::research::{ResearchDoc, parse_research};

    const ITEMS_SELECTED: &str = include_str!("../tests/fixtures/items_selected.json");
    const ITEMS_ALL: &str = include_str!("../tests/fixtures/items_all.json");
    const HOT: &str = include_str!("../tests/fixtures/hot.json");
    const STORY: &str = include_str!("../tests/fixtures/story.json");
    const STORY_DIGEST: &str = include_str!("../tests/fixtures/story_digest.json");
    const DAILY: &str = include_str!("../tests/fixtures/daily.json");
    const WEEKLY: &str = include_str!("../tests/fixtures/weekly.json");
    const MONTHLY: &str = include_str!("../tests/fixtures/monthly.json");
    const CODEX: &str = include_str!("../tests/fixtures/codex_recent.json");
    const CLAUDE: &str = include_str!("../tests/fixtures/claude_recent.json");
    const LB_MAIN: &str = include_str!("../tests/fixtures/leaderboard.md");
    const LB_PRICES: &str = include_str!("../tests/fixtures/leaderboard_prices.md");
    const LB_VALUE: &str = include_str!("../tests/fixtures/leaderboard_value.md");
    const LB_OPEN: &str = include_str!("../tests/fixtures/leaderboard_open_weights.md");
    const LB_DOMESTIC: &str = include_str!("../tests/fixtures/leaderboard_domestic.md");
    const LB_PROVIDERS: &str = include_str!("../tests/fixtures/leaderboard_providers.md");
    const LB_PROVIDER: &str = include_str!("../tests/fixtures/leaderboard_provider_anthropic.md");
    const LB_MODEL: &str = include_str!("../tests/fixtures/leaderboard_model_claude_opus_5_6.md");
    const FREE_TOKENS: &str = include_str!("../tests/fixtures/free_tokens.md");
    const RESEARCH: &str = include_str!("../tests/fixtures/research_2026_11.md");

    fn test_cfg() -> Value {
        json!({
            "include_summary": true,
            "show_reason": true,
            "summary_max_chars": 90,
            "card_max_items": 6,
            "leaderboard_max_items": 12,
            "daily_max_blocks": 12,
            "period_max_items": 18,
            "card_scale": 2,
        })
    }

    fn items_selected() -> Vec<Item> {
        let v: Value = serde_json::from_str(ITEMS_SELECTED).unwrap();
        aihot::fold_items(aihot::parse_items_value(&v))
    }

    fn items_all() -> Vec<Item> {
        let v: Value = serde_json::from_str(ITEMS_ALL).unwrap();
        aihot::fold_items(aihot::parse_items_value(&v))
    }

    fn hot_topics() -> Vec<HotTopicView> {
        let v: Value = serde_json::from_str(HOT).unwrap();
        aihot::parse_hot_topics(&v)
    }

    pub struct Built {
        pub name: String,
        pub kicker_en: String,
        pub pages: Vec<Page>,
    }

    /// 构造全部卡片家族的离屏夹具。
    pub fn build_fixtures(dark: bool, display: Role) -> Vec<Built> {
        let cfg = test_cfg();
        let mut out: Vec<Built> = Vec::new();
        fn push(out: &mut Vec<Built>, name: &str, en: &str, pages: Result<Vec<Page>, String>) {
            let pages = pages.unwrap_or_else(|e| panic!("fixture {name} failed: {e}"));
            out.push(Built {
                name: name.to_string(),
                kicker_en: en.to_string(),
                pages,
            });
        }
        // 1. 实时速报（6 条）
        let sel = items_selected();
        let brief = ItemsCard {
            kicker_zh: "实时速报".into(),
            kicker_en: "LIVE BRIEF".into(),
            title: "AI 资讯速报".into(),
            items: sel.iter().take(6).cloned().collect(),
            src_label: "AIHOT · aihot.news".into(),
            hint: None,
        };
        push(
            &mut out,
            "brief",
            "LIVE BRIEF",
            layout_items_pages_display(&brief, &cfg, dark, display),
        );
        // 2. 搜索（全部动态池）
        let all = items_all();
        let search = ItemsCard {
            kicker_zh: "AI 搜索".into(),
            kicker_en: "SEARCH".into(),
            title: "AI 搜索 · 推理模型".into(),
            items: all.iter().take(4).cloned().collect(),
            src_label: "AIHOT · aihot.news".into(),
            hint: None,
        };
        push(
            &mut out,
            "search",
            "SEARCH",
            layout_items_pages(&search, &cfg, dark),
        );
        // 3. 日报 / 周报 / 月报
        let daily = aihot::parse_report(&serde_json::from_str(DAILY).unwrap(), "daily");
        push(
            &mut out,
            "daily",
            "AI DAILY",
            layout_report_pages(&daily, &cfg, dark),
        );
        let weekly = aihot::parse_report(&serde_json::from_str(WEEKLY).unwrap(), "weekly");
        push(
            &mut out,
            "weekly",
            "AI WEEKLY",
            layout_report_pages(&weekly, &cfg, dark),
        );
        let monthly = aihot::parse_report(&serde_json::from_str(MONTHLY).unwrap(), "monthly");
        push(
            &mut out,
            "monthly",
            "AI MONTHLY",
            layout_report_pages(&monthly, &cfg, dark),
        );
        // 4. 热点榜与事件详情
        let hot = hot_topics();
        push(
            &mut out,
            "hot",
            "AI HOTLIST",
            layout_hot_pages(&hot, &cfg, dark),
        );
        let story1 = aihot::parse_story(&serde_json::from_str::<Value>(STORY).unwrap());
        push(
            &mut out,
            "story",
            "STORY BRIEF",
            layout_story_card(1, &hot[0], Some(&story1), &cfg, dark).map(|p| vec![p]),
        );
        let story2 = aihot::parse_story(&serde_json::from_str::<Value>(STORY_DIGEST).unwrap());
        push(
            &mut out,
            "story_digest",
            "STORY BRIEF",
            layout_story_card(2, &hot[1], Some(&story2), &cfg, dark).map(|p| vec![p]),
        );
        // 5. 榜单家族
        let board_fixture = |name: &str,
                             en: &str,
                             md: &str,
                             kind: BoardKind,
                             title: &str,
                             kicker: &str,
                             src: &str|
         -> Built {
            let table =
                board::parse_board_md(md, kind, 12).unwrap_or_else(|| panic!("board {name}"));
            let card = BoardCard {
                table: &table,
                title: title.to_string(),
                kicker_zh: kicker,
                kicker_en: en,
                subtitle: format!("共展示 {} 个模型", table.rows.len()),
                intro: None,
                src_label: src,
                hint: "回复序号取模型链接 · 0 取全部",
                fallback_link: "https://aihot.news/leaderboard",
                caption: match kind {
                    BoardKind::Prices => "每百万 Token 人民币标价（略去括号内美元原价）",
                    BoardKind::Value => "按一般用量折算 · 标「斩杀线」为同预算最高分",
                    _ => "AIHOT 综合多家第三方实测评分",
                }
                .into(),
            };
            Built {
                name: name.to_string(),
                kicker_en: en.to_string(),
                pages: vec![
                    layout_board_card(&card, dark).unwrap_or_else(|e| panic!("{name}: {e}")),
                ],
            }
        };
        out.push(board_fixture(
            "board_models",
            "MODELS",
            LB_MAIN,
            BoardKind::Models,
            "AIHOT 模型榜",
            "模型榜",
            "AIHOT · 模型评测",
        ));
        out.push(board_fixture(
            "board_prices",
            "PRICES",
            LB_PRICES,
            BoardKind::Prices,
            "AIHOT API 价格榜",
            "价格榜",
            "AIHOT · API 价格",
        ));
        out.push(board_fixture(
            "board_value",
            "VALUE",
            LB_VALUE,
            BoardKind::Value,
            "AIHOT 性价比榜",
            "性价比榜",
            "AIHOT · 性价比榜",
        ));
        out.push(board_fixture(
            "board_open",
            "OPEN WEIGHTS",
            LB_OPEN,
            BoardKind::Models,
            "AIHOT 开源模型榜",
            "开源榜",
            "AIHOT · 开源模型榜",
        ));
        out.push(board_fixture(
            "board_domestic",
            "DOMESTIC",
            LB_DOMESTIC,
            BoardKind::Models,
            "AIHOT 国产模型榜",
            "国产榜",
            "AIHOT · 国产模型榜",
        ));
        out.push(board_fixture(
            "board_providers",
            "PROVIDERS",
            LB_PROVIDERS,
            BoardKind::Providers,
            "AIHOT 厂商榜",
            "厂商榜",
            "AIHOT · 厂商榜",
        ));
        let pd = board::parse_provider_detail(LB_PROVIDER, 12).unwrap();
        push(
            &mut out,
            "provider_detail",
            "PROVIDER",
            layout_provider_card(&pd, dark).map(|p| vec![p]),
        );
        let md = board::parse_model_detail(LB_MODEL).unwrap();
        push(
            &mut out,
            "model_detail",
            "MODEL DOSSIER",
            layout_model_detail_card(&md, "", dark).map(|p| vec![p]),
        );
        // 6. 额度重置
        let codex = aihot::parse_reset_events(&serde_json::from_str::<Value>(CODEX).unwrap());
        let claude = aihot::parse_reset_events(&serde_json::from_str::<Value>(CLAUDE).unwrap());
        let sections = vec![
            (
                "Codex".to_string(),
                codex.iter().take(4).cloned().collect::<Vec<_>>(),
                "https://aihot.news/codex-reset".to_string(),
            ),
            (
                "Claude".to_string(),
                claude.iter().take(4).cloned().collect::<Vec<_>>(),
                "https://aihot.news/claude-reset".to_string(),
            ),
        ];
        push(
            &mut out,
            "resets",
            "RATE LIMITS",
            layout_reset_pages(
                &sections,
                "额度重置速览",
                "最近 7 天动态",
                &cfg,
                dark,
                false,
            ),
        );
        let alert_sections = vec![(
            "Codex".to_string(),
            codex
                .iter()
                .filter(|e| e.phase != "completed")
                .take(2)
                .cloned()
                .collect::<Vec<_>>(),
            "https://aihot.news/codex-reset".to_string(),
        )];
        push(
            &mut out,
            "reset_alert",
            "RATE LIMITS",
            layout_reset_pages(&alert_sections, "额度重置提醒", "新动态", &cfg, dark, true),
        );
        // 7. Token 羊毛
        let ft = parse_free_tokens(FREE_TOKENS);
        let deals: Vec<Deal> = ft
            .deals
            .iter()
            .filter(|d| matches!(d.cadence.as_str(), "daily" | "weekly" | "monthly"))
            .cloned()
            .collect();
        push(
            &mut out,
            "free_tokens",
            "FREE TOKENS",
            layout_free_tokens_pages(&ft, &deals, &cfg, dark),
        );
        // 8. 行业数据月报
        let rd: ResearchDoc = parse_research(RESEARCH);
        push(
            &mut out,
            "research",
            "RESEARCH",
            layout_research_card(&rd, dark).map(|p| vec![p]),
        );
        out
    }

    fn all_pages_audit(fixtures: &[Built]) -> Vec<(String, Violation)> {
        let mut out = Vec::new();
        for f in fixtures {
            for (i, p) in f.pages.iter().enumerate() {
                for v in audit_page(p) {
                    out.push((format!("{}[{}]", f.name, i), v));
                }
            }
        }
        out
    }

    #[test]
    fn clip_text_does_not_treat_decimal_point_as_sentence_end() {
        let source = "xAI 发布 Grok 5 beta，定位为面向编程、工程和知识工作的前沿模型，称在 SpaceX 与 Tesla 真实工程基准上超过所有公开模型。模型为 1.8 万亿参数 looped transformer，训练使用 100 万亿 token 和 220,000 块 NVIDIA GPU，历时 11 天。";
        let clipped = clip_text(source, 90);
        assert!(clipped.contains("1.8"), "decimal value was lost: {clipped}");
        assert!(
            !clipped.ends_with("1."),
            "clipped at decimal point: {clipped}"
        );
        assert!(
            clipped.chars().count() <= 90,
            "clip budget exceeded: {clipped}"
        );
        assert!(
            clipped.ends_with('…'),
            "long text needs an explicit continuation mark"
        );
    }

    #[test]
    fn grok_intro_survives_card_layout_and_mirror() {
        let summary = "xAI 发布 Grok 5 beta，定位为面向编程、工程和知识工作的前沿模型，称在 SpaceX 与 Tesla 真实工程基准上超过所有公开模型。模型为 1.8 万亿参数 looped transformer，训练使用 100 万亿 token 和 220,000 块 NVIDIA GPU，历时 11 天。";
        let item = Item {
            title: "xAI 发布 Grok 5 beta".into(),
            summary: summary.into(),
            source: "xAI".into(),
            category: "ai-models".into(),
            ..Item::default()
        };
        let card = ItemsCard {
            kicker_zh: "实时速报".into(),
            kicker_en: "LIVE BRIEF".into(),
            title: "AI 资讯速报".into(),
            items: vec![item],
            src_label: "AIHOT · aihot.news".into(),
            hint: None,
        };
        let cfg = json!({
            "include_summary": true,
            "summary_max_chars": 160,
            "card_max_items": 6,
        });
        let pages = layout_items_pages(&card, &cfg, false).unwrap();
        assert_eq!(pages.len(), 1);
        assert!(page_audit(&pages[0]).is_empty());
        let html = page_mirror_html(&pages[0], false, "LIVE BRIEF");
        for needle in ["AI 导读", "1.8 万亿", "220,000", "NVIDIA GPU", "11 天"] {
            assert!(html.contains(needle), "mirror lost {needle}: {html}");
        }
    }

    #[test]
    fn daily_report_dividers_keep_clearance_from_following_content() {
        let cfg = test_cfg();
        let report = aihot::parse_report(&serde_json::from_str(DAILY).unwrap(), "daily");
        let pages = layout_report_pages(&report, &cfg, false).unwrap();
        let mut full_width_rules = 0usize;
        for page in &pages {
            for pair in page.ops.windows(2) {
                let OpKind::Shape(rule) = &pair[0].kind else {
                    continue;
                };
                if (rule.x - tok::CONTENT_X).abs() > 0.01
                    || (rule.w - tok::CONTENT_W).abs() > 0.01
                    || (rule.h - 1.0).abs() > 0.01
                {
                    continue;
                }
                full_width_rules += 1;
                let gap = pair[1].bbox().y0 - (rule.y + rule.h);
                assert!(
                    gap >= 8.0,
                    "full-width divider is too close to the following operation: gap={gap:.2}"
                );
            }
        }
        assert!(
            full_width_rules >= 5,
            "daily report should contain the header, row, and footer rules"
        );
    }

    #[test]
    fn all_fixtures_pass_layout_audit() {
        let mut problems: Vec<String> = Vec::new();
        for dark in [false, true] {
            let fixtures = build_fixtures(dark, Role::Serif);
            assert!(fixtures.len() >= 17);
            for (name, v) in all_pages_audit(&fixtures) {
                problems.push(format!(
                    "{} {} {}: {}",
                    if dark { "dark" } else { "light" },
                    name,
                    v.rule,
                    v.detail
                ));
            }
        }
        if !problems.is_empty() {
            panic!(
                "layout audit violations ({}):\n{}",
                problems.len(),
                problems.join("\n")
            );
        }
    }

    #[test]
    fn board_name_header_matches_board_family() {
        let fixtures = build_fixtures(false, Role::Serif);
        let text_of = |name: &str| -> String {
            let f = fixtures.iter().find(|f| f.name == name).unwrap();
            let mut out = String::new();
            for op in &f.pages[0].ops {
                if let OpKind::Text(t) = &op.kind
                    && t.class == "th-name"
                {
                    for r in &t.runs {
                        out.push_str(&r.text);
                    }
                }
            }
            out
        };
        assert_eq!(text_of("board_providers"), "厂商");
        assert_eq!(text_of("provider_detail"), "模型");
        assert_eq!(text_of("board_models"), "模型");
    }

    #[test]
    fn mirror_html_has_single_brand_and_no_external_links() {
        let fixtures = build_fixtures(false, Role::Serif);
        for f in &fixtures {
            for (i, page) in f.pages.iter().enumerate() {
                let html = page_mirror_html(page, false, &f.kicker_en);
                assert!(html.starts_with("<!doctype html>"), "{}", f.name);
                assert_eq!(
                    html.matches("brand-name").count(),
                    1,
                    "{}[{}] brand appears once",
                    f.name,
                    i
                );
                for needle in ["src=\"http", "href=\"http", "<link", "url(http", "@import"] {
                    assert!(
                        !html.contains(needle),
                        "{} mirror must be self-contained (found {needle})",
                        f.name
                    );
                }
                assert!(!html.contains("<script"), "{} mirror has no script", f.name);
            }
        }
    }

    #[test]
    fn write_preview_fixtures_when_requested() {
        let Ok(dir) = std::env::var("AI_NEWS_CARD_PREVIEW_DIR") else {
            return;
        };
        let out = std::path::PathBuf::from(&dir);
        let _ = std::fs::create_dir_all(&out);
        let mut manifest: Vec<Value> = Vec::new();
        for dark in [false, true] {
            let theme = if dark { "dark" } else { "light" };
            let fixtures = build_fixtures(dark, Role::Serif);
            for f in &fixtures {
                for (i, page) in f.pages.iter().enumerate() {
                    let suffix = if f.pages.len() > 1 {
                        format!("-p{}", i + 1)
                    } else {
                        String::new()
                    };
                    let stem = format!("{}-{}{}", f.name, theme, suffix);
                    let png_path = out.join(format!("{stem}.png"));
                    let html_path = out.join(format!("{stem}.html"));
                    let scale = page_scale(page, 2.0);
                    let png =
                        render_page_png(page, scale).unwrap_or_else(|e| panic!("{stem}: {e}"));
                    std::fs::write(&png_path, &png).unwrap();
                    let html = page_mirror_html(page, dark, &f.kicker_en);
                    std::fs::write(&html_path, html).unwrap();
                    let violations = audit_page(page);
                    manifest.push(json!({
                        "name": f.name, "theme": theme, "page": i + 1, "pages": f.pages.len(),
                        "width": (page.width * scale as f32).round() as u32,
                        "height": (page.height * scale as f32).round() as u32,
                        "logical_height": page.height,
                        "scale": scale,
                        "png": format!("{stem}.png"),
                        "html": format!("{stem}.html"),
                        "png_bytes": png.len(),
                        "audit_violations": violations.len(),
                        "kicker_en": f.kicker_en,
                        "design_version": DESIGN_VERSION,
                    }));
                }
            }
        }
        // 展示字族三方案对比（速报夹具，晨纸）
        if std::env::var("AI_NEWS_CARD_VARIANTS").is_ok() {
            let cfg = test_cfg();
            let sel = items_selected();
            let brief = ItemsCard {
                kicker_zh: "实时速报".into(),
                kicker_en: "LIVE BRIEF".into(),
                title: "AI 资讯速报".into(),
                items: sel.iter().take(6).cloned().collect(),
                src_label: "AIHOT · aihot.news".into(),
                hint: None,
            };
            let mut variants = Vec::new();
            for (vname, display) in [
                ("serif", Role::Serif),
                ("sans", Role::Sans),
                ("mono", Role::Mono),
            ] {
                let pages = layout_items_pages_display(&brief, &cfg, false, display).unwrap();
                let page = &pages[0];
                let scale = page_scale(page, 2.0);
                let png = render_page_png(page, scale).unwrap();
                let stem = format!("variant-{vname}");
                std::fs::write(out.join(format!("{stem}.png")), &png).unwrap();
                std::fs::write(
                    out.join(format!("{stem}.html")),
                    page_mirror_html(page, false, "LIVE BRIEF"),
                )
                .unwrap();
                variants.push(json!({
                    "variant": vname, "height": page.height, "png_bytes": png.len(),
                    "audit_violations": audit_page(page).len(), "png": format!("{stem}.png"),
                }));
            }
            std::fs::write(
                out.join("variants.json"),
                serde_json::to_string_pretty(&variants).unwrap(),
            )
            .unwrap();
        }
        std::fs::write(
            out.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn bench_render_speed_when_requested() {
        if std::env::var("AI_NEWS_CARD_BENCH").is_err() {
            return;
        }
        let dark = false;
        let fixtures = build_fixtures(dark, Role::Serif);
        let pick =
            |name: &str| -> &Page { &fixtures.iter().find(|f| f.name == name).unwrap().pages[0] };
        let brief = pick("brief");
        let daily = pick("daily");
        let hot = pick("hot");
        let reset = pick("reset_alert");
        let ft = pick("free_tokens");
        let model = pick("model_detail");
        let board = pick("board_prices");
        let scale = page_scale(brief, 2.0);
        // 冷首卡
        let t0 = std::time::Instant::now();
        let cold_png = render_page_png(brief, scale).unwrap();
        let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let mut results = Vec::new();
        let mut means = Vec::new();
        for (name, page, s) in [
            ("brief", brief, scale),
            ("daily", daily, scale),
            ("hot", hot, scale),
            ("reset_alert", reset, scale),
            ("free_tokens", ft, scale),
            ("model_detail", model, scale),
            ("board_prices", board, scale),
        ] {
            let iters = 12;
            let mut samples = Vec::new();
            for _ in 0..iters {
                let t = std::time::Instant::now();
                let png = render_page_png(page, s).unwrap();
                std::hint::black_box(png.len());
                samples.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mean = samples.iter().sum::<f64>() / samples.len() as f64;
            let p50 = samples[samples.len() / 2];
            let p95 = samples[(samples.len() * 95 / 100).min(samples.len() - 1)];
            means.push(mean);
            results.push(json!({"name": name, "mean_ms": round3(mean), "p50_ms": round3(p50), "p95_ms": round3(p95), "height": page.height}));
        }
        // 并行吞吐（4 线程，速报页）
        let n_threads = 4usize;
        let per_thread = 8usize;
        let t = std::time::Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..n_threads {
                scope.spawn(|| {
                    for _ in 0..per_thread {
                        let png = render_page_png(brief, scale).unwrap();
                        std::hint::black_box(png.len());
                    }
                });
            }
        });
        let par_elapsed = t.elapsed().as_secs_f64();
        let cards_per_s = (n_threads * per_thread) as f64 / par_elapsed;
        let mean_all = means.iter().sum::<f64>() / means.len() as f64;
        let out = json!({
            "cold_first_ms": round3(cold_ms),
            "cold_png_bytes": cold_png.len(),
            "mean_ms": round3(mean_all),
            "fixtures": results,
            "parallel_threads": n_threads,
            "parallel_cards": n_threads * per_thread,
            "parallel_secs": round3(par_elapsed * 1000.0 / 1000.0),
            "cards_per_sec": round3(cards_per_s),
            "scale": scale,
            "design_version": DESIGN_VERSION,
        });
        println!("AI_NEWS_CARD_BENCH {out}");
        assert!(cold_ms > 0.0 && mean_all > 0.0 && cards_per_s > 0.0);
    }

    fn round3(v: f64) -> f64 {
        (v * 1000.0).round() / 1000.0
    }
}
