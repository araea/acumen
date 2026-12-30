//! 知微 oai 回复卡片 v3：Lumen Folio 2030「对话即刊本」原生直绘。
//!
//! - 设计系统：`acumen_cards::folio`（三层令牌 / HarfRust 塑形 / CJK 断行禁则 /
//!   tiny-skia 光栅 / 排版审计 / HTML 镜像），不启动浏览器、不依赖 CSS 排版；
//! - 帮助/房间/模型/默认模型等公共目录走内容哈希缓存；提示词、历史、长报错等
//!   敏感或一次性内容用一次性文件渲染，发出后清理、不进长期缓存；
//! - 卡片内文字与命令全部转义；错误文本先脱敏；超像素预算自动下调倍率完整出图，
//!   超高返回错误回退纯文本；
//! - 每张卡片在出图前跑一遍排版审计（越界 / 重叠 / 字号下限 / 行宽），
//!   离屏夹具要求零违规。
#![allow(dead_code)]

use acumen_cards::folio::kit::{
    callout, chips_grid, clamp_text, command_grid, empty_state, gauge, inline_spans, kv_panel,
    ops_extent_x, prompt_plate, section_head, CmdRow, Doc, GaugeStat, TextStyle,
};
use acumen_cards::folio::md::parse_inline;
use acumen_cards::folio::md_render::{render_markdown, MdStyle};
use acumen_cards::folio::mirror::{page_html, MirrorOpts};
use acumen_cards::folio::paint::{Op, OpKind, Page, ShapeOp, StrokeStyle, Tag};
use acumen_cards::folio::text::{self, Align, StyledSpan};
use acumen_cards::folio::tokens::{self as tok, fs, r, Palette, Rgba, Role, Theme, ToneRole};
use acumen_cards::folio::{audit_page, fonts, render_png, Violation};
use acumen_sdk::PluginContext;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::OnceLock;

const CARD_MAX_HEIGHT: u32 = 18_000;
const PIXEL_BUDGET: f64 = 29_000_000.0;
const CACHE_TTL_SECS: u64 = 24 * 3600;
const CACHE_KEEP: usize = 24;
const CACHE_SAFE_AGE_SECS: u64 = 600;
/// 设计系统版本：参与缓存键，升级版式后旧缓存自动失效。
const DESIGN_VERSION: &str = "folio-2030.1";

static RENDER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 兼容常量：版心 480px。
pub const CARD_WIDTH: u32 = 480;

fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

pub fn is_night() -> bool {
    use chrono::Timelike;
    let hour = beijing_now().hour();
    !(7..19).contains(&hour)
}

fn short_model_name(model: &str) -> String {
    model.rsplit('/').next().unwrap_or(model).to_string()
}

fn clean_prefix_emoji(s: &str) -> String {
    s.trim_start_matches(|c: char| !c.is_alphanumeric() && !('一'..='鿿').contains(&c))
        .trim()
        .to_string()
}

/// 把错误串里可能夹带的密钥/token 打码，避免写进 PNG 与磁盘缓存。
pub fn redact_secrets(text: &str) -> String {
    static SK: OnceLock<Regex> = OnceLock::new();
    static BEARER: OnceLock<Regex> = OnceLock::new();
    static KV: OnceLock<Regex> = OnceLock::new();
    let sk = SK.get_or_init(|| Regex::new(r"sk-[A-Za-z0-9_\-]{6,}").unwrap());
    let bearer = BEARER.get_or_init(|| Regex::new(r"(?i)bearer\s+[A-Za-z0-9._\-]{8,}").unwrap());
    let kv = KV.get_or_init(|| {
        Regex::new(r#"(?i)(api[_-]?key|token|secret|password)(['"\s:=]+)([A-Za-z0-9_\-]{6,})"#)
            .unwrap()
    });
    let s = sk.replace_all(text, "sk-***").into_owned();
    let s = bearer.replace_all(&s, "Bearer ***").into_owned();
    kv.replace_all(&s, "12***").into_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Primary,
    Mint,
    Success,
    Warn,
    Error,
}

impl Tone {
    fn role(self) -> ToneRole {
        match self {
            Tone::Primary | Tone::Mint => ToneRole::Accent,
            Tone::Success => ToneRole::Success,
            Tone::Warn => ToneRole::Warn,
            Tone::Error => ToneRole::Danger,
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tone::Success => "check",
            Tone::Error | Tone::Warn => "warn",
            _ => "info",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Stat {
    pub label: String,
    pub value: String,
    pub mono: bool,
}

impl Stat {
    pub fn new(label: &str, value: impl Into<String>, mono: bool) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            mono,
        }
    }
}

#[derive(Clone, Debug)]
pub struct CommandItem {
    pub code: String,
    pub note: String,
}

impl CommandItem {
    pub fn new(code: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            note: note.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RoomItem {
    pub name: String,
    pub description: String,
    pub model: String,
    pub model_custom: bool,
    pub tools: String,
    pub thinking: String,
    pub public_count: usize,
    pub private_count: usize,
}

#[derive(Clone, Debug)]
pub struct ProviderGroup {
    pub name: String,
    pub models: Vec<String>,
    pub error: Option<String>,
    pub default_badge: bool,
    pub highlight: Vec<String>,
    pub more: usize,
    pub prefix_hint: String,
}

#[derive(Clone, Debug)]
pub struct HistoryItem {
    pub index: usize,
    pub role: String,
    pub content: String,
    pub meta: String,
    pub atts: Vec<String>,
    pub missing: bool,
}

#[derive(Clone, Debug)]
pub enum Block {
    Commands {
        title: String,
        en: String,
        icon: String,
        mint: bool,
        items: Vec<CommandItem>,
    },
    Rooms {
        title: String,
        icon: String,
        mint: bool,
        items: Vec<RoomItem>,
    },
    Models {
        title: String,
        icon: String,
        mint: bool,
        groups: Vec<ProviderGroup>,
        legend: bool,
    },
    Timeline {
        title: String,
        icon: String,
        mint: bool,
        items: Vec<HistoryItem>,
    },
    Prompt {
        title: String,
        text: String,
    },
    Chips {
        title: String,
        label: String,
        items: Vec<String>,
        highlight: Vec<String>,
    },
    Pairs {
        title: String,
        items: Vec<(String, String, bool)>,
    },
    Callout {
        tone: Tone,
        title: String,
        text: String,
    },
    Markdown {
        title: String,
        icon: String,
        mint: bool,
        text: String,
    },
    Text {
        title: String,
        text: String,
    },
    Empty {
        title: String,
        detail: String,
    },
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub kicker_en: String,
    pub title: String,
    pub subtitle: String,
    pub command: String,
    pub stamp_right: bool,
    pub stats: Vec<Stat>,
    pub blocks: Vec<Block>,
    pub hint: String,
    pub trace: String,
    pub file_label: String,
    pub cacheable: bool,
}

impl Notice {
    pub fn base(title: &str, subtitle: &str, kicker_en: &str) -> Self {
        Self {
            kicker_en: kicker_en.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            command: String::new(),
            stamp_right: false,
            stats: Vec::new(),
            blocks: Vec::new(),
            hint: String::new(),
            trace: String::new(),
            file_label: title
                .chars()
                .filter(|c| !c.is_whitespace() && !matches!(c, '/' | '\\' | ':'))
                .take(16)
                .collect(),
            cacheable: true,
        }
    }

    pub fn with_command(mut self, cmd: &str) -> Self {
        self.command = cmd.to_string();
        self
    }

    pub fn with_hint(mut self, hint: &str) -> Self {
        self.hint = hint.to_string();
        self
    }

    pub fn chat_reply(room: &str, text: &str, trace: &str) -> Self {
        let mut n = Self::base(room, "", "AI REPLY");
        n.blocks.push(Block::Markdown {
            title: String::new(),
            icon: String::new(),
            mint: true,
            text: text.to_string(),
        });
        n.trace = trace.to_string();
        n.file_label = "知微回复".into();
        n.cacheable = false;
        n
    }

    pub fn from_plain(text: &str) -> Self {
        let safe = redact_secrets(text);
        let tone = if safe.trim_start().starts_with('❌') {
            Tone::Error
        } else if safe.trim_start().starts_with('⚠') {
            Tone::Warn
        } else if safe.trim_start().starts_with('✅') {
            Tone::Success
        } else {
            Tone::Primary
        };
        let cleaned = safe.trim();
        let mut lines = cleaned.lines();
        let first = lines.next().unwrap_or("").trim().to_string();
        let rest = lines.collect::<Vec<_>>().join("\n");
        let (title, mut body) = if first.chars().count() <= 36 && !rest.trim().is_empty() {
            let t = clean_prefix_emoji(&first);
            (
                if t.is_empty() { "提示".into() } else { t },
                rest.trim().to_string(),
            )
        } else {
            let fallback_title = match tone {
                Tone::Error => "操作未完成",
                Tone::Warn => "需要注意",
                Tone::Success => "已完成",
                _ => "提示",
            };
            (fallback_title.to_string(), cleaned.to_string())
        };
        body = body
            .trim_start_matches(['❌', '⚠', '✅', '️'])
            .trim()
            .to_string();
        let mut n = Self::base(&title, "", "ACUMEN · NOTICE");
        n.cacheable = false;
        n.blocks.push(match tone {
            Tone::Error | Tone::Warn => Block::Callout {
                tone,
                title: String::new(),
                text: body,
            },
            _ => Block::Markdown {
                title: String::new(),
                icon: String::new(),
                mint: true,
                text: body,
            },
        });
        n.file_label = "知微提示".into();
        n
    }

    pub fn to_text(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        if !self.title.trim().is_empty() {
            out.push(self.title.trim().to_string());
        }
        if !self.subtitle.trim().is_empty() {
            out.push(self.subtitle.trim().to_string());
        }
        for s in &self.stats {
            out.push(format!("{}：{}", s.label, s.value));
        }
        for b in &self.blocks {
            match b {
                Block::Commands { title, items, .. } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    for it in items {
                        out.push(format!("{} — {}", it.code, it.note));
                    }
                }
                Block::Rooms { title, items, .. } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    for r in items {
                        let desc = if r.description.trim().is_empty() {
                            "无描述"
                        } else {
                            r.description.trim()
                        };
                        out.push(format!(
                            "- {}｜{}｜{}｜工具 {}｜公共 {} 条/私聊 {} 条",
                            r.name, desc, r.model, r.tools, r.public_count, r.private_count
                        ));
                    }
                }
                Block::Models { title, groups, .. } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    for g in groups {
                        match &g.error {
                            Some(e) => out.push(format!("{}：拉取失败（{}）", g.name, e)),
                            None => out.push(format!(
                                "{}（{} 个）：{}",
                                g.name,
                                g.models.len() + g.more,
                                if g.models.is_empty() {
                                    "(无)".into()
                                } else {
                                    g.models.join("、")
                                }
                            )),
                        }
                    }
                }
                Block::Timeline { title, items, .. } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    for it in items {
                        if it.missing {
                            out.push(format!("{}. (不存在)", it.index));
                            continue;
                        }
                        let meta = if it.meta.is_empty() {
                            String::new()
                        } else {
                            format!(" {}", it.meta)
                        };
                        out.push(format!("{}. [{}]{} {}", it.index, it.role, meta, it.content));
                    }
                }
                Block::Prompt { title, text } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    out.push(text.clone());
                }
                Block::Chips { title, label, items, .. } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    if !label.is_empty() {
                        out.push(label.clone());
                    }
                    out.push(items.join("、"));
                }
                Block::Pairs { title, items } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    for (k, v, _) in items {
                        out.push(format!("{}：{}", k, v));
                    }
                }
                Block::Callout { title, text, .. } => {
                    if !title.is_empty() {
                        out.push(title.clone());
                    }
                    out.push(text.clone());
                }
                Block::Markdown { title, text, .. } => {
                    if !title.is_empty() {
                        out.push(title.clone());
                    }
                    out.push(text.clone());
                }
                Block::Text { title, text } => {
                    if !title.is_empty() {
                        out.push(title.clone());
                    }
                    out.push(text.clone());
                }
                Block::Empty { title, detail } => {
                    out.push(title.clone());
                    out.push(detail.clone());
                }
            }
        }
        let mut text = out.join("\n");
        if !self.trace.trim().is_empty() {
            text.push_str(&format!("\n({})", self.trace));
        }
        text = text.trim().to_string();
        if text.is_empty() {
            text = "（无内容）".into();
        }
        text
    }
}

// ===========================================================================
// Folio 版式：Notice → Page（排版 IR）
// ===========================================================================

fn kicker_zh(kicker_en: &str) -> &str {
    match kicker_en {
        "AI REPLY" => "AI 回复",
        "ACUMEN · NOTICE" => "通知",
        "AI ROOMS" => "速查",
        "ROOMS" => "房间",
        "MODELS" => "模型",
        "DEFAULT MODEL" => "默认模型",
        "PROMPT" => "提示词",
        "HISTORY" => "历史",
        other => other,
    }
}

fn icon_name(raw: &str) -> &'static str {
    match raw {
        "chat" => "chat",
        "sliders" => "sliders",
        "rooms" => "rooms",
        "models" => "models",
        "history" => "history",
        "prompt" => "prompt",
        "spark" => "spark",
        "help" => "help",
        "search" => "search",
        "check" => "check",
        "warn" => "warn",
        "book" => "book",
        "clock" => "clock",
        "layers" => "layers",
        "shield" => "shield",
        "stats" => "stats",
        _ => "info",
    }
}

fn inline_text_spans(
    pal: &Palette,
    text: &str,
    size: f32,
    weight: u16,
    color: Rgba,
    chip_fg: Rgba,
    chip_bg: Rgba,
) -> Vec<StyledSpan> {
    inline_spans(&parse_inline(text), size, weight, color, pal.accent_strong, chip_fg, chip_bg)
}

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

fn draw_masthead(sh: &mut Shell, n: &Notice) {
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    let y = sh.y;
    let tile = 28.0;
    sh.doc.brand(cx, y + 1.0, tile);
    let brand_st = TextStyle::new(sh.display, 16.5, 900, pal.ink).ls(0.04);
    let bw = sh.doc.text_baseline(
        Tag::Chrome,
        cx + tile + 9.0,
        y + 20.5,
        "知微",
        &brand_st,
        "brand-name",
        0,
    );
    let kx = cx + tile + 9.0 + bw + 9.0;
    sh.doc.vline(Tag::Chrome, kx, y + 7.0, y + 21.0, pal.hairline);
    let kick = TextStyle::new(Role::Sans, fs::MICRO, 650, pal.ink_faint).ls(0.08);
    sh.doc.text_baseline(
        Tag::Chrome,
        kx + 9.0,
        y + 19.5,
        kicker_zh(&n.kicker_en),
        &kick,
        "kicker-zh",
        0,
    );
    // 右侧：指令胶囊 / 时间戳胶囊
    if !n.command.is_empty() {
        let st = TextStyle::new(Role::Mono, 12.0, 700, pal.accent_strong);
        let tw = sh.doc.measure_style(&st, &n.command);
        let pw = (tw + 27.0).min(cw * 0.45);
        let px = cx + cw - pw;
        sh.doc.panel(Tag::Chrome, px, y + 2.0, pw, 24.0, [r::FULL; 4], pal.well, pal.hairline);
        let arrow_st = TextStyle::new(Role::Mono, 12.0, 700, pal.accent);
        sh.doc.text_baseline(Tag::Chrome, px + 10.0, y + 18.0, "›", &arrow_st, "cmd-prompt", 0);
        let cmd_text = text::truncate_line(sh.doc.book, Role::Mono, 700, 12.0, 0.0, &n.command, pw - 20.0);
        sh.doc.text_baseline(Tag::Chrome, px + 18.0, y + 18.0, &cmd_text, &st, "cmd-text", 0);
    } else if n.stamp_right {
        let stamp = beijing_now().format("%m-%d %H:%M").to_string();
        let st = TextStyle::new(Role::Mono, 11.5, 600, pal.ink_muted);
        let tw = sh.doc.measure_style(&st, &stamp);
        let pw = tw + 20.0;
        let px = cx + cw - pw;
        sh.doc.panel(Tag::Chrome, px, y + 2.0, pw, 24.0, [r::FULL; 4], pal.well, pal.hairline);
        sh.doc.text_baseline(Tag::Chrome, px + 10.0, y + 18.0, &stamp, &st, "stamp", 0);
    }
}

fn draw_hero(sh: &mut Shell, n: &Notice) {
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    let title = n.title.trim();
    let mut has_any = false;
    if !title.is_empty() || !n.subtitle.trim().is_empty() {
        has_any = true;
    }
    // 聊天回复：无副标题时补一行「可读性元信息」（2030 自描述刊本）
    let auto_meta = if n.kicker_en == "AI REPLY" && n.subtitle.trim().is_empty() {
        let chars: usize = n
            .blocks
            .iter()
            .map(|b| match b {
                Block::Markdown { text, .. } => text.chars().filter(|c| !c.is_whitespace()).count(),
                _ => 0,
            })
            .sum();
        if chars > 0 {
            has_any = true;
            let mins = chars.div_ceil(420).max(1);
            Some(format!("{chars} 字 · 阅读约 {mins} 分钟"))
        } else {
            None
        }
    } else {
        None
    };
    if !has_any {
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
        sh.doc.emit_lines(&lines, cx, sh.y, Tag::Hero, "hero-title", pal.accent_soft, 1);
        sh.y += h;
    }
    if !n.subtitle.trim().is_empty() {
        sh.y += 5.0;
        let spans = inline_text_spans(&pal, &n.subtitle, fs::SUB, 400, pal.ink_muted, pal.accent_strong, pal.accent_soft);
        sh.y += sh.doc.paragraph(Tag::Hero, cx, sh.y, cw, &spans, 22.5, Align::Left, "hero-sub", pal.accent_soft, 1);
    } else if let Some(meta) = auto_meta {
        sh.y += 5.0;
        let st = TextStyle::new(Role::Sans, 12.5, 600, pal.ink_faint);
        let h = sh.doc.paragraph(Tag::Hero, cx, sh.y, cw, &[st.to_span(meta)], 20.0, Align::Left, "hero-meta", pal.accent_soft, 1);
        sh.y += h;
    }
}

fn draw_room_list(sh: &mut Shell, x: f32, y: f32, w: f32, items: &[RoomItem], reveal: u16) -> f32 {
    let pal = sh.pal();
    let book = sh.doc.book;
    let pad_x = 12.0;
    let pad_y = 11.0;
    let avatar = 36.0;
    let gap = 10.0;
    let main_x = x + pad_x + avatar + gap;
    let main_w = w - (pad_x + avatar + gap) - pad_x;
    let name_st = TextStyle::new(sh.display, 15.5, 800, pal.ink).ls(0.005);
    let desc_lh = 20.0;

    struct ChipSpec {
        text: String,
        role: Role,
        size: f32,
        weight: u16,
        color: Rgba,
        bg: Rgba,
        border: Option<Rgba>,
    }
    struct RowLay {
        desc_lines: Vec<text::Line>,
        chips: Vec<(f32, f32, f32, ChipSpec)>, // x, y (rel to main), w, spec
        tags_h: f32,
        right_h: f32,
        counts: Vec<text::Line>,
        counts_w: f32,
        name: String,
        name_w: f32,
    }
    let mut lays: Vec<RowLay> = Vec::new();
    for (i, r) in items.iter().enumerate() {
        let desc = if r.description.trim().is_empty() {
            "（无描述）".to_string()
        } else {
            clamp_text(book, Role::Sans, 400, fs::NOTE, 0.0, r.description.trim(), main_w, desc_lh, 2)
        };
        let desc_lines = sh.doc.layout(&[TextStyle::new(Role::Sans, fs::NOTE, 400, pal.ink_muted).to_span(desc)], main_w, desc_lh, Align::Left);
        let tools = if r.tools.trim().is_empty() { "off" } else { r.tools.trim() };
        let tool_label = match tools {
            "off" => "工具 off".to_string(),
            "web" => "联网 web".to_string(),
            "full" => "全量 full".to_string(),
            other => other.to_string(),
        };
        let model_label = if r.model_custom {
            r.model.clone()
        } else {
            format!("默认 · {}", short_model_name(&r.model))
        };
        let (t_bg, t_fg, t_line) = match tools {
            "full" => (pal.accent_tint, pal.on_accent_tint, None),
            "web" => (pal.success.bg, pal.success.fg, Some(pal.success.line)),
            _ => (pal.well_strong, pal.ink_muted, Some(pal.hairline)),
        };
        let mut specs: Vec<ChipSpec> = vec![
            ChipSpec {
                text: model_label,
                role: Role::Mono,
                size: fs::CODE_SM,
                weight: 700,
                color: pal.on_accent_tint,
                bg: pal.accent_tint,
                border: None,
            },
            ChipSpec {
                text: tool_label,
                role: Role::Sans,
                size: fs::MICRO,
                weight: 700,
                color: t_fg,
                bg: t_bg,
                border: t_line,
            },
        ];
        if !r.thinking.trim().is_empty() {
            specs.push(ChipSpec {
                text: format!("思考 {}", r.thinking.trim()),
                role: Role::Sans,
                size: fs::MICRO,
                weight: 650,
                color: pal.ink_muted,
                bg: pal.well_strong,
                border: Some(pal.hairline),
            });
        }
        // 芯片流式换行
        let mut chips: Vec<(f32, f32, f32, ChipSpec)> = Vec::new();
        let mut cxp = 0.0f32;
        let mut cyp = 0.0f32;
        let chip_h = 20.0;
        let chip_gap = 5.0;
        for spec in specs {
            let tw = sh.doc.measure(spec.role, spec.weight, spec.size, 0.0, &spec.text);
            let cw_chip = tw + 14.0;
            if cxp > 0.0 && cxp + cw_chip > main_w + 0.01 {
                cxp = 0.0;
                cyp += chip_h + chip_gap;
            }
            chips.push((cxp, cyp, cw_chip, spec));
            cxp += cw_chip + chip_gap;
        }
        let tags_h = if chips.is_empty() { 0.0 } else { cyp + chip_h };
        // 计数行（右对齐）
        let cnt_num = |num: usize| StyledSpan::new(format!("{num}"), Role::Sans, 11.5, if num == 0 { 600 } else { 750 }, if num == 0 { pal.ink_faint } else { pal.ink });
        let cnt_lbl = |label: &str| StyledSpan::new(format!(" {label}"), Role::Sans, 11.5, 550, pal.ink_muted);
        let cnt_spans: Vec<StyledSpan> = vec![
            cnt_num(r.public_count),
            cnt_lbl("公共"),
            StyledSpan::new(" · ", Role::Sans, 11.5, 550, pal.ink_faint),
            cnt_num(r.private_count),
            cnt_lbl("私聊"),
        ];
        let counts = sh.doc.layout(&cnt_spans, main_w, 18.0, Align::Left);
        let counts_w = counts.iter().map(|l| l.width).fold(0f32, f32::max);
        // 名称：为计数留位，过长截断
        let name_avail = (main_w - counts_w - 8.0).max(40.0);
        let name = if sh.doc.measure_style(&name_st, &r.name) > name_avail {
            text::truncate_line(book, sh.display, 800, 15.5, 0.005, &r.name, name_avail)
        } else {
            r.name.clone()
        };
        let name_w = sh.doc.measure_style(&name_st, &name);
        let desc_h = desc_lines.len() as f32 * desc_lh;
        let right_h = 20.0 + if desc_h > 0.0 { 3.0 + desc_h } else { 0.0 } + if tags_h > 0.0 { 7.0 + tags_h } else { 0.0 };
        let _ = i;
        lays.push(RowLay {
            desc_lines,
            chips,
            tags_h,
            right_h,
            counts,
            counts_w,
            name,
            name_w,
        });
    }
    let row_heights: Vec<f32> = lays
        .iter()
        .map(|l| pad_y * 2.0 + l.right_h.max(avatar))
        .collect();
    let total: f32 = row_heights.iter().sum();
    sh.doc.panel(Tag::Section, x, y, w, total, [r::BLOCK; 4], pal.well, pal.hairline);
    let mut ry = y;
    for (i, lay) in lays.iter().enumerate() {
        let rh = row_heights[i];
        if i > 0 {
            sh.doc.hline(Tag::Section, x + 1.0, x + w - 1.0, ry, pal.hairline_soft);
        }
        // 头像
        let tone = i % 4;
        let (bgc, fgc, bdc) = match tone {
            0 => (pal.accent_tint, pal.on_accent_tint, pal.accent_line),
            1 => (pal.info.bg, pal.info.fg, pal.info.line),
            2 => (pal.warn.bg, pal.warn.fg, pal.warn.line),
            _ => (pal.well_strong, pal.ink, pal.hairline),
        };
        let ax = x + pad_x;
        let ay = ry + pad_y;
        sh.doc.panel(Tag::Section, ax, ay, avatar, avatar, [10.0; 4], bgc, bdc);
        let initial: String = items[i].name.chars().take(1).collect();
        let ini_st = TextStyle::new(Role::Serif, 17.0, 800, fgc);
        sh.doc.text_center(Tag::Section, ax + avatar / 2.0, ay + 24.5, &initial, &ini_st, "room-avatar", reveal);
        // 名称 + 计数
        sh.doc.text_baseline(Tag::Section, main_x, ry + pad_y + 15.0, &lay.name, &name_st, "room-name", reveal);
        sh.doc.emit_lines(&lay.counts, main_x + main_w - lay.counts_w, ry + pad_y + 1.0, Tag::Section, "room-counts", pal.well, reveal);
        // 描述
        let mut cy = ry + pad_y + 23.0;
        if !lay.desc_lines.is_empty() {
            sh.doc.emit_lines(&lay.desc_lines, main_x, cy, Tag::Section, "room-desc", pal.well, reveal);
            cy += lay.desc_lines.len() as f32 * desc_lh + 7.0;
        }
        // 芯片
        for (cxp, cyp, cw_chip, spec) in &lay.chips {
            let bx = main_x + cxp;
            let by = cy + cyp;
            sh.doc.panel(
                Tag::Section,
                bx,
                by,
                *cw_chip,
                20.0,
                [6.0; 4],
                spec.bg,
                spec.border.unwrap_or(spec.bg),
            );
            let st = TextStyle::new(spec.role, spec.size, spec.weight, spec.color);
            sh.doc.text_baseline(Tag::Section, bx + 7.0, by + 14.0, &spec.text, &st, "room-tag", reveal);
        }
        ry += rh;
    }
    total
}

fn draw_models_v2(sh: &mut Shell, x: f32, y: f32, w: f32, groups: &[ProviderGroup], legend: bool, reveal: u16) -> f32 {
    let pal = sh.pal();
    let book = sh.doc.book;
    let pad_x = 13.0;
    let pad_y = 12.0;
    let inner_w = w - pad_x * 2.0;
    let col_gap = 6.0;
    let col_w = (inner_w - col_gap) / 2.0;
    let hl_bg = if pal.is_dark { pal.accent } else { pal.accent_strong };
    // 第一遍：测量每张供应商卡
    struct ProvLay<'g> {
        g: &'g ProviderGroup,
        is_err: bool,
        err_lines: Vec<text::Line>,
        chips: Vec<(Vec<text::Line>, bool)>,
        row_h: Vec<f32>,
        body_h: f32,
        card_h: f32,
    }
    let chip_st = TextStyle::new(Role::Mono, fs::CODE_SM, 650, pal.ink);
    let chip_hl_st = TextStyle::new(Role::Mono, fs::CODE_SM, 700, pal.on_accent);
    let chip_lh = 15.5;
    let mut lays: Vec<ProvLay> = Vec::new();
    for g in groups {
        let is_err = g.error.is_some();
        let err_lines = if let Some(err) = &g.error {
            let spans = vec![TextStyle::new(Role::Sans, 12.5, 500, pal.danger.fg).to_span(err.clone())];
            sh.doc.layout(&spans, inner_w, 19.5, Align::Left)
        } else {
            Vec::new()
        };
        let mut chips: Vec<(Vec<text::Line>, bool)> = Vec::new();
        let mut row_h: Vec<f32> = Vec::new();
        let body_h: f32;
        if is_err {
            body_h = err_lines.len() as f32 * 19.5;
        } else if g.models.is_empty() {
            body_h = 19.5;
        } else {
            for m in &g.models {
                let is_hl = g.highlight.iter().any(|h| h.eq_ignore_ascii_case(m));
                let style = if is_hl { &chip_hl_st } else { &chip_st };
                let lines = sh.doc.layout(&[style.to_span(m.clone())], col_w - 16.0, chip_lh, Align::Left);
                chips.push((lines, is_hl));
            }
            let rows = chips.len().div_ceil(2);
            for rr in 0..rows {
                let mut hm = 26.0f32;
                for c in 0..2 {
                    if let Some((lines, _)) = chips.get(rr * 2 + c) {
                        hm = hm.max(lines.len() as f32 * chip_lh + 10.5);
                    }
                }
                row_h.push(hm);
            }
            let gaps = if row_h.len() > 1 { (row_h.len() as f32 - 1.0) * 6.0 } else { 0.0 };
            body_h = row_h.iter().sum::<f32>() + gaps + if g.more > 0 { 6.0 + 24.0 } else { 0.0 };
        }
        let head_h = 20.0;
        let card_h = pad_y + head_h + if body_h > 0.0 { 9.0 + body_h } else { 0.0 } + pad_y;
        lays.push(ProvLay {
            g,
            is_err,
            err_lines,
            chips,
            row_h,
            body_h,
            card_h,
        });
    }
    let mut cy = y;
    for lay in &lays {
        let g = lay.g;
        let (bg, border) = if lay.is_err {
            (pal.danger.bg, pal.danger.line)
        } else {
            (pal.well, pal.hairline)
        };
        sh.doc.panel(Tag::Section, x, cy, w, lay.card_h, [r::BLOCK; 4], bg, border);
        let name_st = TextStyle::new(sh.display, 15.5, 800, pal.ink).ls(0.005);
        let count_text = if lay.is_err {
            "拉取失败".to_string()
        } else {
            format!("{} 个", g.models.len() + g.more)
        };
        let count_st = if lay.is_err {
            TextStyle::new(Role::Sans, 11.5, 750, pal.danger.fg)
        } else {
            TextStyle::new(Role::Sans, 11.5, 650, pal.ink_muted)
        };
        let count_w = sh.doc.measure_style(&count_st, &count_text);
        let head_base = cy + pad_y + 14.0;
        let mut hx = x + pad_x;
        let dot = 7.0;
        sh.doc.shape(
            Tag::Section,
            ShapeOp::round(hx, head_base - 6.5, dot, dot, dot / 2.0, if lay.is_err { pal.danger.bar } else { pal.success.bar }),
        );
        hx += dot + 7.0;
        let max_name_w = x + w - pad_x - count_w - 10.0 - hx;
        let name = if sh.doc.measure_style(&name_st, &g.name) > max_name_w {
            text::truncate_line(book, sh.display, 800, 15.5, 0.005, &g.name, max_name_w.max(40.0))
        } else {
            g.name.clone()
        };
        let nw = sh.doc.text_baseline(Tag::Section, hx, head_base, &name, &name_st, "prov-name", reveal);
        hx += nw;
        if g.default_badge && !lay.is_err {
            let bst = TextStyle::new(Role::Sans, fs::MICRO_XS, 700, pal.on_accent_tint);
            let bw = sh.doc.measure_style(&bst, "默认") + 14.0;
            if hx + 6.0 + bw < x + w - pad_x - count_w - 8.0 {
                hx += 6.0;
                sh.doc.shape(Tag::Section, ShapeOp::round(hx, head_base - 12.0, bw, 17.0, r::FULL, pal.accent_tint));
                sh.doc.text_baseline(Tag::Section, hx + 7.0, head_base - 0.5, "默认", &bst, "prov-badge", reveal);
                hx += bw;
            }
        }
        if !g.prefix_hint.trim().is_empty() && !lay.is_err {
            let pst = TextStyle::new(Role::Mono, fs::MICRO, 600, pal.ink_faint);
            let pref_avail = (x + w - pad_x - count_w - 10.0 - hx - 7.0).max(0.0);
            if pref_avail > 40.0 {
                let hint = if sh.doc.measure_style(&pst, &g.prefix_hint) > pref_avail {
                    text::truncate_line(book, Role::Mono, 600, fs::MICRO, 0.0, &g.prefix_hint, pref_avail)
                } else {
                    g.prefix_hint.trim().to_string()
                };
                sh.doc.text_baseline(Tag::Section, hx + 7.0, head_base - 0.5, &hint, &pst, "prov-prefix", reveal);
            }
        }
        sh.doc.text_right(Tag::Section, x + w - pad_x, head_base, &count_text, &count_st, "prov-count", reveal);
        let mut by = cy + pad_y + 20.0 + 9.0;
        if lay.is_err {
            sh.doc.emit_lines(&lay.err_lines, x + pad_x, by, Tag::Section, "prov-err", pal.danger.bg, reveal);
        } else if g.models.is_empty() {
            let st = TextStyle::new(Role::Sans, 12.5, 500, pal.ink_muted);
            sh.doc.text_baseline(Tag::Section, x + pad_x, by + 14.0, "（接口未返回模型）", &st, "prov-empty", reveal);
        } else {
            for (ri, rh) in lay.row_h.iter().enumerate() {
                for c in 0..2 {
                    if let Some((lines, is_hl)) = lay.chips.get(ri * 2 + c) {
                        let cx = x + pad_x + c as f32 * (col_w + col_gap);
                        let (fill, bd) = if *is_hl { (hl_bg, hl_bg) } else { (pal.sheet, pal.hairline) };
                        sh.doc.panel(Tag::Section, cx, by, col_w, *rh, [8.0; 4], fill, bd);
                        let ty = by + (*rh - lines.len() as f32 * chip_lh) / 2.0;
                        sh.doc.emit_lines(lines, cx + 8.0, ty, Tag::Section, "mchip", if *is_hl { hl_bg } else { pal.well_strong }, reveal);
                    }
                }
                by += rh + 6.0;
            }
            if g.more > 0 {
                let more_h = 24.0;
                let mst = TextStyle::new(Role::Sans, fs::MICRO, 650, pal.ink_muted);
                let txt = format!("… 另 {} 个见控制台", g.more);
                sh.doc.shape(
                    Tag::Section,
                    ShapeOp {
                        x: x + pad_x,
                        y: by,
                        w: inner_w,
                        h: more_h,
                        radii: [8.0; 4],
                        cut_br: 0.0,
                        fill: Some(pal.well_strong.with_a(120)),
                        stroke: Some(StrokeStyle { width: 1.0, color: pal.hairline }),
                        dash: Some((4.0, 3.0)),
                    },
                );
                sh.doc.text_center(Tag::Section, x + pad_x + inner_w / 2.0, by + 16.2, &txt, &mst, "mchip-more", reveal);
            }
        }
        cy += lay.card_h + 8.0;
    }
    if legend {
        // 图例：实心胶囊示意高亮
        let ly = cy + 2.0;
        sh.doc.shape(Tag::Section, ShapeOp::round(x, ly, 18.0, 9.0, 4.5, hl_bg));
        let st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_muted);
        sh.doc.text_baseline(Tag::Section, x + 25.0, ly + 9.5, "实心胶囊为当前默认模型", &st, "legend", reveal);
        cy += 20.0;
    }
    cy - y
}

fn draw_timeline(sh: &mut Shell, x: f32, y: f32, w: f32, items: &[HistoryItem], reveal: u16) -> f32 {
    let pal = sh.pal();
    let max_bubble_w = w * 0.86;
    let pad_x = 12.0;
    let pad_top = 9.0;
    let pad_bottom = 10.0;
    let inner_max = max_bubble_w - pad_x * 2.0;
    let mut cy = y;
    for it in items {
        if it.missing {
            let st_num = TextStyle::new(Role::Mono, 11.0, 700, pal.ink);
            let st_txt = TextStyle::new(Role::Sans, 12.0, 500, pal.ink_faint);
            let num = format!("#{}", it.index);
            let nw = sh.doc.measure_style(&st_num, &num);
            let tw = sh.doc.measure_style(&st_txt, "该序号不存在");
            let bw = nw + 8.0 + tw + pad_x * 2.0;
            let bh = 34.0;
            sh.doc.shape(
                Tag::Content,
                ShapeOp {
                    x,
                    y: cy,
                    w: bw,
                    h: bh,
                    radii: [r::BLOCK, r::BLOCK, r::BLOCK, 4.0],
                    cut_br: 0.0,
                    fill: None,
                    stroke: Some(StrokeStyle { width: 1.2, color: pal.hairline }),
                    dash: Some((5.0, 4.0)),
                },
            );
            sh.doc.text_baseline(Tag::Content, x + pad_x, cy + 21.0, &num, &st_num, "msg-missing-num", reveal);
            sh.doc.text_baseline(Tag::Content, x + pad_x + nw + 8.0, cy + 21.0, "该序号不存在", &st_txt, "msg-missing", reveal);
            cy += bh + 9.0;
            continue;
        }
        let is_user = it.role == "用户" || it.role == "user";
        let mut sub = sh.doc.sub();
        let mut sy = 0.0f32;
        let chip_bg = if is_user { pal.sheet.with_a(150) } else { pal.accent_soft };
        // 头行：#序号 + 角色 + 元信息
        let mut head_spans: Vec<StyledSpan> = Vec::new();
        head_spans.push(StyledSpan::new(
            format!("#{}", it.index),
            Role::Mono,
            11.0,
            700,
            if is_user { pal.on_accent_tint } else { pal.accent_strong },
        ));
        head_spans.push(StyledSpan::new(
            format!("  {}", if it.role.trim().is_empty() { if is_user { "用户" } else { "助手" } } else { it.role.trim() }),
            Role::Sans,
            11.5,
            700,
            if is_user { pal.on_accent_tint } else { pal.accent_strong },
        ));
        if !it.meta.trim().is_empty() {
            head_spans.push(StyledSpan::new(
                format!("  {}", it.meta.trim()),
                Role::Sans,
                11.0,
                500,
                if is_user { pal.on_accent_tint.with_a(200) } else { pal.ink_faint },
            ));
        }
        let head_lines = sub.layout(&head_spans, inner_max, 17.0, Align::Left);
        sub.emit_lines(&head_lines, 0.0, sy, Tag::Content, "msg-head", chip_bg, reveal);
        sy += head_lines.len() as f32 * 17.0 + 3.0;
        let st = if is_user {
            let mut s = MdStyle::on_tint(&pal, 14.5, 24.5);
            s.chip_bg = pal.sheet.with_a(165);
            s
        } else {
            let mut s = MdStyle::from_pal(&pal, 14.5, 24.5);
            s.compact = true;
            s
        };
        let content = it.content.trim();
        if !content.is_empty() {
            sy += render_markdown(&mut sub, 0.0, sy, inner_max, content, &st, reveal);
        }
        if !it.atts.is_empty() {
            sy += 3.0;
            for a in &it.atts {
                let ast = TextStyle::new(Role::Sans, 11.5, 500, if is_user { pal.on_accent_tint } else { pal.ink_muted });
                let lines = sub.layout(&[ast.to_span(a.clone())], inner_max - 14.0, 17.0, Align::Left);
                let ah = lines.len().max(1) as f32 * 17.0 + 6.0;
                let aw = lines.first().map(|l| l.width).unwrap_or(0.0) + 14.0;
                let abg = if is_user { pal.sheet.with_a(150) } else { pal.well_strong };
                sub.shape(Tag::Content, ShapeOp::round(0.0, sy, aw.min(inner_max), ah, 6.0, abg));
                sub.emit_lines(&lines, 7.0, sy + 3.0, Tag::Content, "msg-att", abg, reveal);
                sy += ah + 3.0;
            }
            sy -= 3.0;
        }
        let sub_h = sy;
        let ext = ops_extent_x(&sub.ops).min(inner_max).max(24.0);
        let bubble_w = (ext + pad_x * 2.0).clamp(64.0, max_bubble_w);
        let bubble_h = sub_h + pad_top + pad_bottom;
        let bx = if is_user { x + w - bubble_w } else { x };
        if is_user {
            sh.doc.shape(
                Tag::Content,
                ShapeOp {
                    x: bx,
                    y: cy,
                    w: bubble_w,
                    h: bubble_h,
                    radii: [r::BLOCK, r::BLOCK, 4.0, r::BLOCK],
                    cut_br: 0.0,
                    fill: Some(pal.accent_tint),
                    stroke: None,
                    dash: None,
                },
            );
        } else {
            sh.doc.shape(
                Tag::Content,
                ShapeOp {
                    x: bx,
                    y: cy,
                    w: bubble_w,
                    h: bubble_h,
                    radii: [r::BLOCK, r::BLOCK, r::BLOCK, 4.0],
                    cut_br: 0.0,
                    fill: Some(pal.well),
                    stroke: Some(StrokeStyle { width: 1.0, color: pal.hairline }),
                    dash: None,
                },
            );
        }
        let dx = bx + pad_x;
        let dy = cy + pad_top;
        for mut op in sub.ops {
            op = op.translated(dx, dy);
            sh.doc.ops.push(op);
        }
        cy += bubble_h + 9.0;
    }
    (cy - 9.0 - y).max(0.0)
}

fn draw_footer(sh: &mut Shell, n: &Notice, trace_footer: bool) {
    let pal = sh.pal();
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;
    let seal = 20.0;
    let rule_y = sh.y;
    sh.doc.hline(Tag::Footer, cx, cx + cw, rule_y, pal.hairline_soft);
    let row_top = rule_y + 11.0;
    let baseline = row_top + 12.0;
    let left_max = cw - seal - 12.0;
    let mut left_h = seal;
    if trace_footer && !n.trace.trim().is_empty() {
        sh.doc.shape(Tag::Footer, ShapeOp::round(cx, row_top + 6.0, 6.0, 6.0, 3.0, pal.accent));
        let st = TextStyle::new(Role::Mono, 11.5, 600, pal.ink_faint);
        let txt = text::truncate_line(sh.doc.book, Role::Mono, 600, 11.5, 0.0, n.trace.trim(), left_max - 12.0);
        sh.doc.text_baseline(Tag::Footer, cx + 12.0, baseline, &txt, &st, "foot-trace", 5);
    } else if !n.hint.trim().is_empty() {
        let spans = inline_text_spans(&pal, &n.hint, 12.0, 500, pal.ink_faint, pal.accent_strong, pal.accent_soft);
        let lines = sh.doc.layout(&spans, left_max, 18.0, Align::Left);
        let h = lines.len() as f32 * 18.0;
        let oy = row_top + (seal - h).max(0.0) / 2.0;
        sh.doc.emit_lines(&lines, cx, oy, Tag::Footer, "foot-hint", pal.accent_soft, 5);
        left_h = h.max(seal);
    } else if !n.command.trim().is_empty() {
        let st = TextStyle::new(Role::Mono, 11.5, 600, pal.ink_faint);
        let txt = text::truncate_line(sh.doc.book, Role::Mono, 600, 11.5, 0.0, n.command.trim(), left_max);
        sh.doc.text_baseline(Tag::Footer, cx, baseline, &txt, &st, "foot-cmd", 5);
    }
    // 右：朱砂印（品牌签名，仅「微」一字，不与顶栏品牌名重复）
    let sx = cx + cw - seal;
    sh.doc.shape(Tag::Footer, ShapeOp::round(sx, row_top, seal, seal, 5.0, pal.seal));
    let seal_st = TextStyle::new(Role::Serif, 12.5, 900, pal.on_seal);
    sh.doc.text_center(Tag::Footer, sx + seal / 2.0, row_top + 14.8, "微", &seal_st, "seal", 5);
    sh.y = row_top + left_h;
}

/// 把 Notice 排成排版 IR（Page）。返回 (Page, 排版审计违规列表)。
pub fn layout_notice(n: &Notice, dark: bool, trace_footer: bool) -> Result<(Page, Vec<Violation>), String> {
    layout_notice_with_display(n, dark, trace_footer, Role::Serif)
}

/// 指定展示字族的排版入口（设计对比用：衬线刊本 / 无衬线 / 等宽标签）。
pub fn layout_notice_with_display(
    n: &Notice,
    dark: bool,
    trace_footer: bool,
    display: Role,
) -> Result<(Page, Vec<Violation>), String> {
    let book = fonts()?;
    let pal = Theme::by(dark).pal;
    let mut sh = Shell::new(book, pal, display);
    let cx = tok::CONTENT_X;
    let cw = tok::CONTENT_W;

    draw_masthead(&mut sh, n);
    sh.y += 28.0;
    draw_hero(&mut sh, n);

    if !n.stats.is_empty() {
        let stats: Vec<GaugeStat> = n
            .stats
            .iter()
            .map(|s| GaugeStat {
                label: &s.label,
                value: &s.value,
                mono: s.mono,
            })
            .collect();
        sh.y += 14.0;
        sh.y += gauge(&mut sh.doc, cx, sh.y, cw, &stats, 1);
    }

    let mut first_block = true;
    for b in &n.blocks {
        match b {
            Block::Commands { title, en: _, icon, mint: _, items } => {
                if items.is_empty() {
                    continue;
                }
                sh.y += 18.0;
                sh.sec += 1;
                let count = format!("{} 条", items.len());
                sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, Some(&count), Some(icon_name(icon)), sh.sec.min(9) as u16);
                sh.y += 9.0;
                let rows: Vec<CmdRow> = items
                    .iter()
                    .map(|it| CmdRow {
                        code: &it.code,
                        note: inline_text_spans(&pal, &it.note, fs::NOTE, 400, pal.ink_muted, pal.accent_strong, pal.well_strong),
                    })
                    .collect();
                sh.y += command_grid(&mut sh.doc, cx, sh.y, cw, &rows, sh.sec.min(9) as u16);
                first_block = false;
            }
            Block::Rooms { title, icon, mint: _, items } => {
                sh.y += 18.0;
                sh.sec += 1;
                let rv = sh.sec.min(9) as u16;
                sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, Some(&format!("{} 间", items.len())), Some(icon_name(icon)), rv);
                sh.y += 9.0;
                if items.is_empty() {
                    let detail = inline_text_spans(&pal, "发 ##名称 (描述) 建一间，或发 oai 看速查", fs::NOTE, 400, pal.ink_muted, pal.accent_strong, pal.well_strong);
                    sh.y += empty_state(&mut sh.doc, cx, sh.y, cw, "rooms", "还没有房间", &detail, rv);
                } else {
                    let y0 = sh.y;
                    let bh = draw_room_list(&mut sh, cx, y0, cw, items, rv);
                    sh.y += bh;
                }
                first_block = false;
            }
            Block::Models { title, icon, mint: _, groups, legend } => {
                sh.y += 18.0;
                sh.sec += 1;
                let rv = sh.sec.min(9) as u16;
                sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, None, Some(icon_name(icon)), rv);
                sh.y += 9.0;
                if groups.is_empty() {
                    let detail = inline_text_spans(&pal, "发 oai <供应商> <密钥> 接入后再拉取", fs::NOTE, 400, pal.ink_muted, pal.accent_strong, pal.well_strong);
                    sh.y += empty_state(&mut sh.doc, cx, sh.y, cw, "models", "还没有配模型接口", &detail, rv);
                } else {
                    let y0 = sh.y;
                    let bh = draw_models_v2(&mut sh, cx, y0, cw, groups, *legend, rv);
                    sh.y += bh;
                }
                first_block = false;
            }
            Block::Timeline { title, icon, mint: _, items } => {
                sh.y += 18.0;
                sh.sec += 1;
                let rv = sh.sec.min(9) as u16;
                sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, Some(&format!("{} 条", items.len())), Some(icon_name(icon)), rv);
                sh.y += 10.0;
                if items.is_empty() {
                    let detail = inline_text_spans(&pal, "在房间里发一句内容，这里就会出现历史", fs::NOTE, 400, pal.ink_muted, pal.accent_strong, pal.well_strong);
                    sh.y += empty_state(&mut sh.doc, cx, sh.y, cw, "history", "还没有对话记录", &detail, rv);
                } else {
                    let y0 = sh.y;
                    let bh = draw_timeline(&mut sh, cx, y0, cw, items, rv);
                    sh.y += bh;
                }
                first_block = false;
            }
            Block::Prompt { title, text } => {
                sh.y += 18.0;
                if !title.trim().is_empty() {
                    sh.sec += 1;
                    sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, None, Some("prompt"), sh.sec.min(9) as u16);
                    sh.y += 9.0;
                }
                sh.y += prompt_plate(&mut sh.doc, cx, sh.y, cw, text, 2);
                first_block = false;
            }
            Block::Chips { title, label, items, highlight } => {
                sh.y += 18.0;
                sh.sec += 1;
                let rv = sh.sec.min(9) as u16;
                if !title.trim().is_empty() {
                    sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, Some(&format!("{} 个", items.len())), Some("models"), rv);
                    sh.y += 9.0;
                }
                if !label.trim().is_empty() {
                    let st = TextStyle::new(Role::Sans, 12.5, 500, pal.ink_muted);
                    let h = sh.doc.paragraph(Tag::Section, cx, sh.y, cw, &[st.to_span(label.clone())], 19.0, Align::Left, "chips-label", pal.accent_soft, rv);
                    sh.y += h + 7.0;
                }
                sh.y += chips_grid(&mut sh.doc, cx, sh.y, cw, items, highlight, true, rv);
                first_block = false;
            }
            Block::Pairs { title, items } => {
                sh.y += 18.0;
                if !title.trim().is_empty() {
                    sh.sec += 1;
                    sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, None, Some("rooms"), sh.sec.min(9) as u16);
                    sh.y += 9.0;
                }
                sh.y += kv_panel(&mut sh.doc, cx, sh.y, cw, items, 2);
                first_block = false;
            }
            Block::Callout { tone, title, text } => {
                sh.y += if first_block { 16.0 } else { 16.0 };
                let tc = pal.tone(tone.role());
                let spans = inline_text_spans(&pal, text, 13.5, 400, pal.ink, pal.ink, tc.line);
                let t = if title.trim().is_empty() { None } else { Some(title.as_str()) };
                let rv = sh.sec.clamp(1, 9) as u16;
                sh.y += callout(&mut sh.doc, cx, sh.y, cw, tc, Some(tone.icon()), t, &spans, rv);
                first_block = false;
            }
            Block::Markdown { title, icon: _, mint: _, text } => {
                if !title.trim().is_empty() {
                    sh.y += 18.0;
                    sh.sec += 1;
                    sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, None, Some("spark"), sh.sec.min(9) as u16);
                    sh.y += 10.0;
                } else {
                    sh.y += if first_block { 14.0 } else { 16.0 };
                }
                let rv = sh.sec.clamp(1, 9) as u16;
                let st = MdStyle::from_pal(&pal, fs::BODY, 25.5);
                sh.y += render_markdown(&mut sh.doc, cx, sh.y, cw, text, &st, rv);
                first_block = false;
            }
            Block::Text { title, text } => {
                sh.y += 18.0;
                if !title.trim().is_empty() {
                    sh.sec += 1;
                    sh.y += section_head(&mut sh.doc, cx, sh.y, cw, Some(sh.sec), title, None, None, sh.sec.min(9) as u16);
                    sh.y += 9.0;
                }
                let spans = vec![TextStyle::new(Role::Sans, fs::BODY, 400, pal.ink).to_span(text.clone())];
                sh.y += sh.doc.paragraph(Tag::Section, cx, sh.y, cw, &spans, 25.5, Align::Left, "text-block", pal.accent_soft, 2);
                first_block = false;
            }
            Block::Empty { title, detail } => {
                sh.y += 16.0;
                let spans = inline_text_spans(&pal, detail, fs::NOTE, 400, pal.ink_muted, pal.accent_strong, pal.well_strong);
                sh.y += empty_state(&mut sh.doc, cx, sh.y, cw, "info", title, &spans, 2);
                first_block = false;
            }
        }
    }

    sh.y += 18.0;
    draw_footer(&mut sh, n, trace_footer);

    // 组装整页：阴影 → 卡片底 → 内容
    let card_y = tok::SHOT_PAD;
    let card_w = tok::CARD_WIDTH - 2.0 * tok::SHOT_PAD;
    let card_h = (sh.y - card_y) + tok::PAD_BOTTOM;
    if card_h > CARD_MAX_HEIGHT as f32 {
        return Err("内容超出卡片最大高度".into());
    }
    let page_h = card_y + card_h + tok::SHOT_PAD;
    let mut ops: Vec<Op> = Vec::new();
    // 柔和投影：解析式 SDF 柔影（只扫描卡外环带）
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
    // 卡片底（右下微切角签名）；夜墨主题边线略提亮，模拟顶部受光
    let card_border = if dark { Rgba::hex(0x343D4B) } else { pal.hairline };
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
    let page = Page {
        width: tok::CARD_WIDTH,
        height: page_h,
        backdrop: pal.paper,
        ops,
    };
    let audit = audit_page(&page);
    Ok((page, audit))
}

/// 估算高度（真实排版，精确到像素）。
pub fn estimate_notice_height(n: &Notice) -> f64 {
    match layout_notice(n, is_night(), !n.trace.is_empty()) {
        Ok((p, _)) => p.height as f64,
        Err(_) => 600.0,
    }
}

fn scale_for_height(logical_h: f32, requested: f64) -> f64 {
    let est_h = (logical_h as f64).max(400.0);
    let max_s = (PIXEL_BUDGET / (CARD_WIDTH as f64 * est_h)).sqrt();
    let s = requested.clamp(1.0, 4.0).min(max_s).clamp(1.0, 4.0);
    ((s * 100.0).floor() / 100.0).max(1.0)
}

pub fn effective_scale(n: &Notice, requested: f64) -> f64 {
    let h = estimate_notice_height(n) as f32;
    scale_for_height(h, requested)
}

// ===========================================================================
// HTML 镜像（离屏验收 / 可交互舞台 / 兼容旧检查）
// ===========================================================================

pub fn notice_html(n: &Notice, dark: bool, trace_footer: bool) -> String {
    match layout_notice(n, dark, trace_footer) {
        Ok((page, _)) => {
            let pal = Theme::by(dark).pal;
            page_html(
                &page,
                &pal,
                &MirrorOpts {
                    dark,
                    kicker_en: &n.kicker_en,
                    animate: false,
                },
            )
        }
        Err(e) => format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><style>body{{width:480px;margin:0;padding:12px;font-family:sans-serif;background:#fffefb;color:#14161a}}.card{{border:1px solid #ddd6c8;border-radius:24px;padding:20px}}Kicker-EN{{display:none}}</style></head><body><div class=\"card\"><span class=\"brand-name\">知微</span><h1>{}</h1><p>{}</p><p style=\"color:#a83324\">卡片排版失败：{}</p><span class=\"kicker-en\">{}</span></div></body></html>",
            esc(&n.title),
            esc(&n.subtitle),
            esc(&e),
            esc(&n.kicker_en)
        ),
    }
}

// ===========================================================================
// 渲染与缓存
// ===========================================================================

fn cache_file_valid(path: &std::path::Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if meta.len() < 200 {
        return false;
    }
    if let Ok(mut f) = std::fs::File::open(path) {
        let mut magic = [0u8; 8];
        if f.read_exact(&mut magic).is_err() || &magic != b"\x89PNG\r\n\x1a\n" {
            return false;
        }
    } else {
        return false;
    }
    if let Some(mtime) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now > mtime && now - mtime > CACHE_TTL_SECS {
            return false;
        }
        return true;
    }
    true
}

fn touch_file(path: &std::path::Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
        let now = std::time::SystemTime::now();
        let _ = f.set_times(
            std::fs::FileTimes::new()
                .set_modified(now)
                .set_accessed(now),
        );
    }
}

fn set_private_perms(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
}

fn prune_notice_cache(dir: &std::path::Path) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(u64, std::path::PathBuf)> = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("notice-") || !name.ends_with(".png") {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let mt = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now > mt && now - mt > CACHE_TTL_SECS {
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        files.push((mt, e.path()));
    }
    files.sort_by_key(|(t, _)| *t);
    let mut kept = files.len();
    for (mt, path) in files {
        if kept <= CACHE_KEEP {
            break;
        }
        if mt != 0 && now.saturating_sub(mt) < CACHE_SAFE_AGE_SECS {
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            kept -= 1;
        }
    }
}

fn cleanup_once_dir(dir: &std::path::Path) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let mt = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if mt != 0 && now.saturating_sub(mt) > 3600 {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

fn unique_stamp() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", nanos)
}

/// 原子写 PNG 到数据目录的 `rel_dest`（临时文件同目录 + rename）。
fn write_png_to(ctx: &PluginContext, rel_dest: &str, png: &[u8]) -> Result<(), String> {
    let dest = ctx.data_dir().join(rel_dest);
    let parent = dest.parent().ok_or("卡片路径无父目录")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("创建卡片目录失败：{e}"))?;
    let tmp = parent.join(format!(".tmp-{}-{}.png", std::process::id(), unique_stamp()));
    std::fs::write(&tmp, png).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("写入卡片失败：{e}")
    })?;
    set_private_perms(&tmp);
    if let Err(e) = std::fs::rename(&tmp, &dest) {
        // 某些文件系统不允许覆盖 rename：先删后重试
        let _ = std::fs::remove_file(&dest);
        if let Err(e2) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("保存卡片失败：{e} / {e2}"));
        }
    }
    set_private_perms(&dest);
    if !cache_file_valid(&dest) {
        let _ = std::fs::remove_file(&dest);
        return Err("生成的卡片不是有效 PNG".into());
    }
    Ok(())
}

fn paint_page(page: &Page, scale: f64) -> Result<Vec<u8>, String> {
    let book = fonts()?;
    render_png(page, book, scale as f32)
}

pub async fn render_notice(
    ctx: &PluginContext,
    notice: &Notice,
    scale: f64,
    trace_footer: bool,
) -> Result<(String, bool), String> {
    let dark = is_night();
    let (page, violations) = layout_notice(notice, dark, trace_footer)?;
    if !violations.is_empty() {
        ctx.log(
            "warn",
            &format!("oai card layout audit: {} violation(s), first={:?}", violations.len(), violations[0]),
        );
    }
    let scale = scale_for_height(page.height, scale);
    if !notice.cacheable {
        let png = paint_page(&page, scale)?;
        let mut h = Sha256::new();
        h.update(format!("{notice:?}|{dark}|{trace_footer}|{scale:.3}").as_bytes());
        h.update(unique_stamp().as_bytes());
        let short = &hex::encode(h.finalize())[..16];
        let rel = format!("out/once/notice-{short}.png");
        let _guard = RENDER_LOCK.lock().await;
        cleanup_once_dir(&ctx.data_dir().join("out/once"));
        write_png_to(ctx, &rel, &png)?;
        return Ok((rel, false));
    }
    let mut hasher = Sha256::new();
    hasher.update(format!("{notice:?}|{dark}|{trace_footer}").as_bytes());
    hasher.update(format!("|{scale:.3}|png|{DESIGN_VERSION}|w{}", tok::CARD_WIDTH as u32).as_bytes());
    let digest = hex::encode(hasher.finalize());
    let short = &digest[..20];
    let rel = format!("out/cards/notice-{short}.png");
    let dest = ctx.data_dir().join(&rel);
    if cache_file_valid(&dest) {
        touch_file(&dest);
        return Ok((rel, true));
    }
    let _guard = RENDER_LOCK.lock().await;
    if cache_file_valid(&dest) {
        touch_file(&dest);
        return Ok((rel, true));
    }
    if let Some(dir) = dest.parent() {
        let _ = std::fs::create_dir_all(dir);
        prune_notice_cache(dir);
        cleanup_once_dir(&ctx.data_dir().join("out/once"));
    }
    let png = paint_page(&page, scale)?;
    write_png_to(ctx, &rel, &png)?;
    Ok((rel, true))
}

pub async fn render(
    ctx: &PluginContext,
    room: &str,
    text: &str,
    footer: &str,
    scale: f64,
    job_id: &str,
) -> Result<String, String> {
    let mut safe_id: String = job_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    if safe_id.is_empty() {
        safe_id = hex::encode(Sha256::digest(job_id.as_bytes()))[..16].to_string();
    }
    let rel = format!("out/card-{safe_id}.png");
    let notice = Notice::chat_reply(room, text, footer);
    let (page, violations) = layout_notice(&notice, is_night(), !footer.is_empty())?;
    if !violations.is_empty() {
        ctx.log(
            "warn",
            &format!("oai chat card layout audit: {} violation(s), first={:?}", violations.len(), violations[0]),
        );
    }
    let scale = scale_for_height(page.height, scale);
    let png = paint_page(&page, scale)?;
    let _guard = RENDER_LOCK.lock().await;
    cleanup_once_dir(&ctx.data_dir().join("out/once"));
    write_png_to(ctx, &rel, &png)?;
    Ok(rel)
}

pub fn should_render(cfg_enabled: bool, text: &str, plain_max: usize) -> bool {
    cfg_enabled && !text.trim().is_empty() && (plain_max == 0 || text.chars().count() > plain_max)
}

pub fn should_render_notice_text(cfg_enabled: bool, text: &str, plain_max: usize) -> bool {
    if !should_render(cfg_enabled, text, plain_max) {
        return false;
    }
    text.chars().count() <= 14_000
}

// —— 结构化提示面板构建器（纯函数） ——

fn model_short_parts(model: &str) -> (String, String) {
    match model.split_once('/') {
        Some((prov, rest)) if !prov.is_empty() && !rest.is_empty() => {
            (prov.to_string(), rest.to_string())
        }
        _ => (String::new(), model.to_string()),
    }
}

pub fn help_notice(
    cfg: &crate::state::OaiCfg,
    stored: &crate::state::StoredConfig,
    default_model: &str,
    prefix: &str,
) -> Notice {
    let p = prefix;
    let mut prov_names: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for (name, entry) in &cfg.providers {
        if !entry.api_base.trim().is_empty() && !entry.api_key.trim().is_empty() {
            prov_names.insert(name.clone());
        }
    }
    for (name, local) in &stored.local_providers {
        if !local.api_base.trim().is_empty() && !local.api_key.trim().is_empty() {
            prov_names.insert(name.clone());
        }
    }
    if !stored.api_base.trim().is_empty() && !stored.api_key.trim().is_empty() {
        prov_names.insert("默认接口".to_string());
    }
    let provider_count = prov_names.len();
    let (_, model_short) = model_short_parts(default_model);
    let mut n = Notice::base(
        "知微 AI 房间",
        "照抄指令即可进房对话、换模型、查历史",
        "AI ROOMS",
    )
    .with_command(&format!("{p}oai"))
    .with_hint("符号指令须带 / 或 ! 前缀（/#、/%）；单个 # 或 % 不触发");
    n.file_label = "AI房间速查".into();
    n.stats = vec![
        Stat::new("房间", format!("{} 间", stored.agents.len()), false),
        Stat::new(
            "接口",
            if provider_count == 0 {
                "未接入".to_string()
            } else {
                format!("{provider_count} 家")
            },
            false,
        ),
        Stat::new("默认模型", model_short, true),
    ];
    n.blocks.push(Block::Commands {
        title: "对话与房间".into(),
        en: "CHAT".into(),
        icon: "chat".into(),
        mint: false,
        items: vec![
            CommandItem::new("<房间> <内容>", "进房对话；`&` 私聊 `~` 临时"),
            CommandItem::new("<房间>~", "重生；`<房间>!` 停止"),
            CommandItem::new("/#", "房间列表与状态一览（!# 同效）"),
            CommandItem::new("##名称 (描述)", "建房 · `-#名称` 删房"),
            CommandItem::new("<房间>~#新名", "复制 · `~=` 改名 · `:` 描述"),
            CommandItem::new(format!("{p}oai 用 <模型>"), "查看或切换全局默认模型"),
        ],
    });
    n.blocks.push(Block::Commands {
        title: "模型与工具".into(),
        en: "MODEL & TOOLS".into(),
        icon: "sliders".into(),
        mint: true,
        items: vec![
            CommandItem::new("<房间>%模型 [名称]", "换房间模型 · `默认` 跟随全局"),
            CommandItem::new("<房间>%思考 [档位]", "7 档：off 到 max（含 minimal/xhigh）"),
            CommandItem::new("<房间>? [off|web|full]", "无工具 / 联网 / 全量三档"),
            CommandItem::new("/%", "拉取可用模型列表（!% 同效）"),
        ],
    });
    n.blocks.push(Block::Commands {
        title: "提示词与历史".into(),
        en: "MEMORY".into(),
        icon: "history".into(),
        mint: false,
        items: vec![
            CommandItem::new("<房间>$ 提示词", "设置（留空会清空）"),
            CommandItem::new("<房间>/$", "查看当前提示词"),
            CommandItem::new("<房间>/*", "看历史 · `&` 查私聊"),
            CommandItem::new("<房间>_*", "导出 JSON 历史"),
            CommandItem::new("<房间>'序号 内容", "改写指定历史条目"),
            CommandItem::new("<房间>-序号", "删除条目 · `-*` 清空"),
        ],
    });
    n.blocks.push(Block::Commands {
        title: "接入与清理".into(),
        en: "ACCESS".into(),
        icon: "spark".into(),
        mint: true,
        items: vec![
            CommandItem::new(format!("{p}oai <供应商> <密钥>"), "管理员接入（可附地址）"),
            CommandItem::new(format!("{p}oai <供应商> 清除"), "清除指令保存的密钥"),
        ],
    });
    n.blocks.push(Block::Callout {
        tone: Tone::Warn,
        title: "清空全局历史（不可恢复）".into(),
        text: format!("`{p}-*` 清公共历史（不含私聊）\n`{p}-*!` 清全部（含私聊，慎发）"),
    });
    n
}

pub fn rooms_notice(agents: &[crate::state::Agent], default_model: &str, prefix: &str) -> Notice {
    let items: Vec<RoomItem> = agents
        .iter()
        .map(|a| {
            let custom = !a.model.trim().is_empty();
            RoomItem {
                name: a.name.clone(),
                description: a.description.clone(),
                model: if custom {
                    a.model.clone()
                } else {
                    default_model.to_string()
                },
                model_custom: custom,
                tools: if a.tools.trim().is_empty() {
                    "off".into()
                } else {
                    a.tools.clone()
                },
                thinking: a.thinking.clone(),
                public_count: a.public_history.len(),
                private_count: a.private_histories.values().map(Vec::len).sum(),
            }
        })
        .collect();
    let tools_on = items.iter().filter(|r| r.tools != "off").count();
    let (_, default_short) = model_short_parts(default_model);
    let mut n = Notice::base("AI 房间", "发对应房间名即可对话 · 名前加 & 私聊", "ROOMS")
        .with_command("/#")
        .with_hint(&format!("##名称 建房 · {prefix}oai 速查"));
    n.file_label = "房间列表".into();
    n.stats = vec![
        Stat::new("共", format!("{} 间", items.len()), false),
        Stat::new("默认模型", default_short, true),
        Stat::new("启用工具", format!("{tools_on} 间"), false),
    ];
    n.blocks.push(Block::Rooms {
        title: "房间列表".into(),
        icon: "rooms".into(),
        mint: false,
        items,
    });
    n
}

pub fn models_notice(
    groups: Vec<ProviderGroup>,
    _default_model: &str,
    ok_count: usize,
    prefix: &str,
) -> Notice {
    let failed = groups.iter().filter(|g| g.error.is_some()).count();
    let subtitle = if failed == 0 {
        format!("{ok_count} 个接口已连接")
    } else {
        format!("{ok_count} 个接口可用 · {failed} 个拉取失败（可重发重试）")
    };
    let mut n = Notice::base("可用模型", &subtitle, "MODELS").with_command("/%");
    n.file_label = "可用模型".into();
    n.hint = format!("{prefix}oai 用 <模型> 换全局默认");
    n.blocks.push(Block::Models {
        title: "模型接口".into(),
        icon: "models".into(),
        mint: false,
        groups,
        legend: true,
    });
    n
}

pub fn default_model_notice(default_model: &str, models: &[String], prefix: &str) -> Notice {
    let (prov, short) = model_short_parts(default_model);
    let prov_label = if prov.is_empty() {
        "当前默认".to_string()
    } else {
        format!("默认 · {prov}")
    };
    let shown: Vec<String> = models
        .iter()
        .take(60)
        .enumerate()
        .map(|(i, m)| format!("{}. {}", i + 1, m))
        .collect();
    let mut highlight = Vec::new();
    for (i, m) in models.iter().take(60).enumerate() {
        if m.eq_ignore_ascii_case(default_model) {
            highlight.push(format!("{}. {}", i + 1, m));
        }
    }
    let mut n = Notice::base("默认模型", "发序号或模型名即可切换全局默认", "DEFAULT MODEL")
        .with_command(&format!("{prefix}oai 用"));
    n.file_label = "默认模型".into();
    n.stats = vec![Stat::new(&prov_label, short, true)];
    n.hint = format!("{prefix}oai 用 <序号或模型名>");
    if !shown.is_empty() {
        n.blocks.push(Block::Chips {
            title: "可选模型（前 60 个，序号全局一致）".into(),
            label: String::new(),
            items: shown,
            highlight,
        });
    }
    n
}

pub fn prompt_notice(agent_name: &str, prompt: &str) -> Notice {
    let mut n = Notice::base(
        &format!("{agent_name}的提示词"),
        &format!("共 {} 字", prompt.chars().count()),
        "PROMPT",
    )
    .with_command(&format!("{agent_name}/$"));
    n.cacheable = false;
    n.file_label = format!("{agent_name}-提示词");
    n.hint = format!("更新：{agent_name}$ 新内容");
    n.blocks.push(Block::Prompt {
        title: String::new(),
        text: prompt.to_string(),
    });
    n
}

pub fn history_notice(
    agent_name: &str,
    scope_label: &str,
    items: Vec<HistoryItem>,
    command: &str,
    subtitle: &str,
) -> Notice {
    let mut n = Notice::base(
        &format!("{agent_name}的{scope_label}历史"),
        subtitle,
        "HISTORY",
    )
    .with_command(command);
    n.cacheable = false;
    n.file_label = format!("{agent_name}-{scope_label}历史");
    n.hint = format!("{agent_name}_* 导出");
    n.blocks.push(Block::Timeline {
        title: "对话明细".into(),
        icon: "history".into(),
        mint: false,
        items,
    });
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_help() -> Notice {
        let cfg = crate::state::OaiCfg::from_value(
            &serde_json::json!({"providers": {"deepseek": {"api_base": "https://api.deepseek.com", "api_key": "sk-x", "models": ["deepseek-flash"]}}}),
        );
        let mut stored = crate::state::StoredConfig::default();
        let mut a = crate::state::Agent::new("小智", "deepseek/deepseek-flash", "你是助手", "智能助手");
        a.tools = "web".into();
        stored.agents.push(a);
        help_notice(&cfg, &stored, "deepseek/deepseek-flash", "!")
    }

    fn sample_rooms() -> Notice {
        let mut stored = crate::state::StoredConfig::default();
        for (name, desc, model, tools, think, pubn, privn) in [
            ("nnn", "新建智能体", "deepseek/deepseek-flash", "full", "max", 0usize, 12usize),
            ("管家", "日程与设备管理助手，整理每日待办与提醒", "apilio/gemini-3.8-flash", "web", "medium", 38, 6),
            ("歌", "点歌与写歌专用", "deepseek/deepseek-flash", "off", "", 5, 0),
            ("译", "中英日互译，保留专业术语与语气", "deepseek/deepseek-flash", "web", "off", 120, 44),
        ] {
            let mut a = crate::state::Agent::new(name, model, "", desc);
            a.tools = tools.into();
            a.thinking = think.into();
            a.public_history = vec![crate::state::ChatMessage::new("user", "x", ""); pubn];
            if privn > 0 {
                a.private_histories.insert(
                    "u".into(),
                    vec![crate::state::ChatMessage::new("user", "x", ""); privn],
                );
            }
            stored.agents.push(a);
        }
        rooms_notice(&stored.agents, "deepseek/deepseek-flash", "!")
    }

    fn sample_models() -> Notice {
        let groups = vec![
            ProviderGroup {
                name: "deepseek".into(),
                models: vec!["deepseek-flash".into(), "deepseek-v4-pro".into()],
                error: None,
                default_badge: true,
                highlight: vec!["deepseek-flash".into()],
                more: 0,
                prefix_hint: String::new(),
            },
            ProviderGroup {
                name: "apilio".into(),
                models: (1..=12)
                    .map(|i| format!("gemini-3.{}-flash-preview", i % 3))
                    .collect(),
                error: None,
                default_badge: false,
                highlight: Vec::new(),
                more: 6,
                prefix_hint: "前缀 apilio/".into(),
            },
            ProviderGroup {
                name: "备用中转".into(),
                models: Vec::new(),
                error: Some("连接上游接口超过 20 秒（HTTP 504）".into()),
                default_badge: false,
                highlight: Vec::new(),
                more: 0,
                prefix_hint: String::new(),
            },
        ];
        models_notice(groups, "deepseek/deepseek-flash", 2, "!")
    }

    fn sample_history() -> Notice {
        let mut items = Vec::new();
        for i in 1..=6 {
            items.push(HistoryItem {
                index: i,
                role: if i % 2 == 1 { "用户".into() } else { "助手".into() },
                content: if i == 2 {
                    "这周重点三件事：\n1. **周一前**冻结接口字段；\n2. **周三前**完成深浅双色走查；\n3. **周五前**跑完灰度回归。".into()
                } else if i == 3 {
                    "ASR-OK".into()
                } else {
                    format!("第 {i} 条示例对话，检查气泡折行与行高。")
                },
                meta: String::new(),
                atts: if i == 1 { vec!["图片附件：发布排期.png".into()] } else { vec![] },
                missing: false,
            });
        }
        items.push(HistoryItem {
            index: 99,
            role: String::new(),
            content: String::new(),
            meta: String::new(),
            atts: vec![],
            missing: true,
        });
        history_notice(
            "nnn",
            "公共",
            items,
            "nnn/*",
            "共 7 条记录 · 发 nnn/序号 看单条",
        )
    }

    fn sample_chat() -> Notice {
        Notice::chat_reply(
            "nnn",
            "### 方案对比与建议\n\n先看目前的接入方式，**推荐方案 B**，延迟和成本都更可控：\n\n- **延迟**：本地网关 120 ms，低于远端 900 ms\n- **稳定性**：断线自动重连与续传\n- **成本**：默认模型峰值下降约 60%\n\n> 注意：开启 full 工具档前请先配好管理员账号。\n\n```toml\n[oai]\nagent_default_model = \"deepseek/deepseek-flash\"\n```\n\n| 方案 | 延迟 | 成本 |\n| :--- | ---: | ---: |\n| A | 900 ms | 高 |\n| **B** | 120 ms | 低 |\n\n确认后我可以直接给完整配置。",
            "deepseek/deepseek-flash · 2.4s",
        )
    }

    fn sample_error() -> Notice {
        let mut err = Notice::from_plain(
            "❌ 模型请求失败：上游接口返回 429 Too Many Requests（当前供应商额度已耗尽或触发每分钟限流）。你可以发 !房间%模型 换其它模型，或发 oai 检查当前接入状态。",
        );
        err.command = "!oai".into();
        err
    }

    fn sample_prompt() -> Notice {
        prompt_notice(
            "nnn",
            "你是群里的智能助手。回答简洁、先给结论，再给依据；代码用围栏代码块，命令用行内代码。\n遇到不确定的信息先查证，不要编造。",
        )
    }

    fn sample_default_model() -> Notice {
        default_model_notice(
            "deepseek/deepseek-flash",
            &[
                "deepseek/deepseek-flash".into(),
                "deepseek/deepseek-v4-pro".into(),
                "apilio/gemini-3.8-flash".into(),
                "apilio/gemini-3.8-pro".into(),
            ],
            "!",
        )
    }

    #[test]
    fn escapes_and_keeps_paragraphs() {
        let page = notice_html(
            &Notice::chat_reply("测试房", "第一行\n<script>alert(1)</script>", "模型 deepseek-flash · 1.2s"),
            false,
            true,
        );
        assert!(page.contains("测试房"));
        assert!(!page.contains("<script>"));
        assert!(page.contains("&lt;script&gt;"));
        assert!(page.contains("width=480"));
    }

    #[test]
    fn plain_threshold_controls_card() {
        assert!(!should_render(true, "短句", 120));
        assert!(should_render(true, &"长".repeat(121), 120));
        assert!(should_render(true, "短句", 0));
        assert!(!should_render(false, &"长".repeat(500), 120));
        assert!(!should_render_notice_text(true, &"长".repeat(14_001), 120));
    }

    #[test]
    fn markdown_parses_structures_and_handles_unpaired_backtick() {
        let blocks = acumen_cards::folio::parse_markdown(
            "## 标题\n**重点** 与 `code<1>`\n未闭合 `尾\n\n- 第一项\n- 第二项\n\n> 引用\n\n```bash\ncat <<'EOF'\n```extra\nEOF\n```\n<script>x</script>",
        );
        let dbg = format!("{blocks:?}");
        assert!(dbg.contains("标题"));
        assert!(dbg.contains("重点"));
        assert!(dbg.contains("code<1>"));
        assert!(dbg.contains("`尾"));
        assert!(dbg.contains("第一项"));
        assert!(dbg.contains("```extra"));
        assert!(dbg.contains("<script>x</script>"));
    }

    #[test]
    fn redact_secrets_masks_keys_and_tokens() {
        let s = redact_secrets("401 失败：Bearer abcdefghijklmno，api_key=sk-abcdefghijk12345");
        assert!(!s.contains("abcdefghijk"), "{s}");
        assert!(s.contains("sk-***"), "{s}");
        assert!(s.contains("Bearer ***"), "{s}");
    }

    #[test]
    fn notice_html_and_text_are_consistent_and_safe() {
        let mut n = Notice::base("AI 房间速查", "模型 <script>bad</script>", "GUIDE").with_command("!oai");
        n.blocks.push(Block::Commands {
            title: "开始使用".into(),
            en: "START".into(),
            icon: "chat".into(),
            mint: false,
            items: vec![CommandItem::new("!#", "看房间列表")],
        });
        let html = notice_html(&n, true, false);
        assert!(html.contains("cmd-code"));
        assert!(html.contains("class=\"dark\""));
        assert!(!html.contains("<script>bad</script>"));
        // 品牌只在顶栏出现一次；页脚只有朱砂印「微」。
        assert_eq!(html.matches("brand-name").count(), 1);
        assert!(html.contains("知微"));
        assert!(!html.contains("知微 Acumen"));
        assert!(!html.contains("foot-left"));
        assert!(!html.contains("foot-mark"));
        let plain = Notice::base("短句", "", "TIP");
        let plain_html = notice_html(&plain, false, false);
        assert!(plain_html.contains("brand-name"));
        assert!(plain_html.contains("知微"));
    }

    #[test]
    fn plain_notice_titles_and_tones() {
        let n = Notice::from_plain("❌ 模型请求超时：连接上游服务超过 180 秒，请稍后重试");
        assert_eq!(n.title, "操作未完成");
        assert!(!n.cacheable);
        let html = notice_html(&n, false, false);
        assert!(html.contains("callout"));
        // 错误卡片主色应为 danger 柔底
        assert!(html.contains(&Palette::DAY.danger.bg.css()));
    }

    #[test]
    fn builders_produce_expected_prefixes_and_help_copy_matches_parser() {
        let h = sample_help();
        let html = notice_html(&h, false, false);
        assert!(html.contains("/#"));
        assert!(html.contains("/%"));
        assert!(html.contains("!oai &lt;供应商&gt; 清除"));
        assert!(!html.contains("清除密钥"));
        assert!(html.contains("oai 用"));
        let r = sample_rooms();
        let rhtml = notice_html(&r, true, false);
        assert!(rhtml.contains("管家"));
        let m = sample_models();
        assert!(notice_html(&m, false, false).contains("另 3 个见控制台") || notice_html(&m, false, false).contains("另 6 个见控制台"));
        let dm = sample_default_model();
        assert!(notice_html(&dm, false, false).contains("1. deepseek/deepseek-flash"));
    }

    #[test]
    fn effective_scale_reduces_for_huge_cards() {
        let items: Vec<HistoryItem> = (1..=80)
            .map(|i| HistoryItem {
                index: i,
                role: "助手".into(),
                content: "长内容测试".repeat(20),
                meta: String::new(),
                atts: vec![],
                missing: false,
            })
            .collect();
        let mut n = Notice::base("巨大历史", "", "H");
        n.blocks.push(Block::Timeline {
            title: "明细".into(),
            icon: "history".into(),
            mint: false,
            items,
        });
        assert!(estimate_notice_height(&n) > 12_000.0);
        assert!(effective_scale(&n, 4.0) < 4.0);
        assert!(effective_scale(&n, 4.0) >= 1.0);
    }

    #[test]
    fn all_fixtures_pass_layout_audit() {
        let fixtures: Vec<(&str, Notice)> = vec![
            ("help", sample_help()),
            ("rooms", sample_rooms()),
            ("models", sample_models()),
            ("history", sample_history()),
            ("chat", sample_chat()),
            ("error", sample_error()),
            ("prompt", sample_prompt()),
            ("default_model", sample_default_model()),
        ];
        for (name, n) in &fixtures {
            for dark in [false, true] {
                let trace = !n.trace.is_empty();
                let (page, v) = layout_notice(n, dark, trace).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(v.is_empty(), "{name} dark={dark} violations: {:?}", v);
                assert!(page.height >= 200.0);
            }
        }
        // 极端边界：空块、超长不可断字符串、多行标记、emoji
        let mut edge = Notice::base("边界", "x", "EDGE");
        edge.blocks.push(Block::Markdown {
            title: String::new(),
            icon: String::new(),
            mint: true,
            text: "超级长的一行没有空格ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ\n\n- 列表项 **粗体** `很长的行内代码标识符_abcdefghijklmnopqrstuvwxyz_0123456789`\n- [ ] 未完成\n  - 嵌套项 🚀\n\n| A | B | C | D | E |\n|---|---|---|---|---|\n| 1 | 2 | 3 | 4 | 5 |\n".to_string(),
        });
        edge.blocks.push(Block::Callout { tone: Tone::Error, title: String::new(), text: "错误 ⚠️ 行".into() });
        edge.blocks.push(Block::Empty { title: "空".into(), detail: "说明".into() });
        let (page, v) = layout_notice(&edge, false, false).unwrap();
        assert!(v.is_empty(), "edge violations: {:?}", v);
        assert!(page.height > 200.0);
        // 超长卡片应报错回退纯文本
        let huge = "长".repeat(14_000);
        let big = Notice::chat_reply("大", &huge, "");
        let r = layout_notice(&big, false, false);
        // 若仍在 18000 高度内则允许，否则必须 Err
        match r {
            Ok((p, _)) => assert!(p.height <= 18_000.0),
            Err(e) => assert!(e.contains("最大高度")),
        }
    }

    #[test]
    fn write_preview_fixtures_when_requested() {
        let Some(dir) = std::env::var_os("OAI_CARD_PREVIEW_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let book = fonts().expect("fonts");
        let samples: Vec<(&str, Notice)> = vec![
            ("help", sample_help()),
            ("rooms", sample_rooms()),
            ("models", sample_models()),
            ("history", sample_history()),
            ("chat", sample_chat()),
            ("error", sample_error()),
            ("prompt", sample_prompt()),
            ("default_model", sample_default_model()),
        ];
        let mut manifest: Vec<serde_json::Value> = Vec::new();
        for (name, n) in &samples {
            for (theme, dark) in [("light", false), ("dark", true)] {
                let trace = !n.trace.is_empty();
                let (page, violations) = layout_notice(n, dark, trace).unwrap();
                let pal = Theme::by(dark).pal;
                let html = page_html(
                    &page,
                    &pal,
                    &MirrorOpts {
                        dark,
                        kicker_en: &n.kicker_en,
                        animate: false,
                    },
                );
                let stage = page_html(
                    &page,
                    &pal,
                    &MirrorOpts {
                        dark,
                        kicker_en: &n.kicker_en,
                        animate: true,
                    },
                );
                let scale = 2.0f32;
                let t = std::time::Instant::now();
                let png = render_png(&page, book, scale).expect("png");
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let png_name = format!("{name}-{theme}.png");
                let html_name = format!("{name}-{theme}.html");
                let stage_name = format!("{name}-{theme}.stage.html");
                std::fs::write(dir.join(&png_name), &png).unwrap();
                std::fs::write(dir.join(&html_name), &html).unwrap();
                std::fs::write(dir.join(&stage_name), &stage).unwrap();
                manifest.push(serde_json::json!({
                    "name": name,
                    "theme": theme,
                    "png": png_name,
                    "html": html_name,
                    "stage_html": stage_name,
                    "width": (page.width * scale) as u32,
                    "height": (page.height * scale).ceil() as u32,
                    "logical_height": page.height,
                    "bytes": png.len(),
                    "ms": (ms * 100.0).round() / 100.0,
                    "violations": violations.len(),
                    "kicker": n.kicker_en,
                }));
            }
        }
        std::fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        // 关键设计对比方案（展示字族：衬线刊本 / 无衬线 / 等宽标签）
        if std::env::var("OAI_CARD_VARIANTS").as_deref() == Ok("1") {
            let vdir = dir.join("variants");
            std::fs::create_dir_all(&vdir).unwrap();
            let mut rows: Vec<serde_json::Value> = Vec::new();
            for (name, n) in [("chat", sample_chat()), ("help", sample_help())] {
                for (vid, display) in [
                    ("v1-serif", Role::Serif),
                    ("v2-sans", Role::Sans),
                    ("v3-mono", Role::Mono),
                ] {
                    let (page, v) = layout_notice_with_display(&n, false, !n.trace.is_empty(), display).unwrap();
                    let _ = render_png(&page, book, 2.0).unwrap();
                    let t = std::time::Instant::now();
                    let mut bytes = 0;
                    for _ in 0..8 {
                        bytes = render_png(&page, book, 2.0).unwrap().len();
                    }
                    let ms = t.elapsed().as_secs_f64() * 1000.0 / 8.0;
                    let png = render_png(&page, book, 2.0).unwrap();
                    let file = format!("{name}-{vid}.png");
                    std::fs::write(vdir.join(&file), &png).unwrap();
                    rows.push(serde_json::json!({
                        "fixture": name, "variant": vid,
                        "height": page.height, "bytes": bytes,
                        "ms": (ms * 100.0).round() / 100.0, "violations": v.len(),
                        "file": file,
                    }));
                }
            }
            std::fs::write(
                vdir.join("variants.json"),
                serde_json::to_string_pretty(&rows).unwrap(),
            )
            .unwrap();
        }
    }

    #[test]
    fn bench_render_speed_when_requested() {
        if std::env::var("CARD_BENCH").as_deref() != Ok("1") {
            return;
        }
        let book = fonts().unwrap();
        let samples = vec![
            ("help", sample_help()),
            ("rooms", sample_rooms()),
            ("models", sample_models()),
            ("history", sample_history()),
            ("chat", sample_chat()),
            ("error", sample_error()),
            ("prompt", sample_prompt()),
        ];
        // 冷启动首卡：字体加载 + 首轮塑形 + 字形光栅缓存填充
        let t_cold = std::time::Instant::now();
        let (p0, _) = layout_notice(&samples[4].1, false, true).unwrap();
        let _ = render_png(&p0, book, 2.0).unwrap();
        let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;
        let rounds = 20;
        let mut total_ms = 0f64;
        let mut total_bytes = 0usize;
        let mut per: Vec<(String, f64, usize)> = Vec::new();
        let mut layout_ms_sum = 0f64;
        for (name, n) in &samples {
            // 布局耗时（含排版审计）
            let tl = std::time::Instant::now();
            let mut page = None;
            for _ in 0..10 {
                page = Some(layout_notice(n, false, !n.trace.is_empty()).unwrap().0);
            }
            layout_ms_sum += tl.elapsed().as_secs_f64() * 1000.0 / 10.0;
            let page = page.unwrap();
            let _ = render_png(&page, book, 2.0).unwrap(); // warm
            let t = std::time::Instant::now();
            let mut bytes = 0usize;
            for _ in 0..rounds {
                bytes = render_png(&page, book, 2.0).unwrap().len();
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / rounds as f64;
            total_ms += ms;
            total_bytes += bytes;
            per.push((name.to_string(), (ms * 100.0).round() / 100.0, bytes));
        }
        let avg = total_ms / samples.len() as f64;
        let layout_avg = layout_ms_sum / samples.len() as f64;
        // 并行吞吐：4 线程并发渲染（演示会话回复卡），与 CDP 串行锁对照
        let (pc, _) = layout_notice(&samples[4].1, false, true).unwrap();
        let par_threads = 4usize;
        let par_rounds = 20usize;
        let tp = std::time::Instant::now();
        std::thread::scope(|scope| {
            for _ in 0..par_threads {
                scope.spawn(|| {
                    for _ in 0..par_rounds {
                        let _ = render_png(&pc, book, 2.0).unwrap();
                    }
                });
            }
        });
        let par_ms = tp.elapsed().as_secs_f64() * 1000.0;
        let par_cards_per_s = (par_threads * par_rounds) as f64 / (par_ms / 1000.0);
        println!(
            "CARD_BENCH avg_ms={avg:.2} cold_first_ms={cold_ms:.2} layout_avg_ms={layout_avg:.2} rounds={rounds} cases={} avg_bytes={} par_cards_per_s={par_cards_per_s:.1} per={:?}",
            samples.len(),
            total_bytes / samples.len(),
            per
        );
    }
}
