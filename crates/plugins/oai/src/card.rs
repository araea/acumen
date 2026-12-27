//! 知微 oai 卡片渲染 v2：Material 3 Expressive × 靛蓝薄荷（480px 手机优先版心）。
//! - 帮助/房间/模型/默认模型等公共目录走内容哈希缓存与串行渲染锁；
//! - 系统提示词、历史、长报错等敏感或一次性内容用一次性文件渲染，发出后清理、不进长期缓存；
//! - 卡片内文字与命令 HTML 转义；错误文本先脱敏；超像素预算自动下调倍率完整出图，超高截断回退文字。
#![allow(dead_code)]

use acumen_sdk::PluginContext;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::sync::OnceLock;

const DESIGN_CSS: &str = include_str!("../res/cards/oai.css");
pub const CARD_WIDTH: u32 = 480;
const CARD_MAX_HEIGHT: u32 = 18_000;
const PIXEL_BUDGET: f64 = 29_000_000.0;
const NOTICE_TIMEOUT_MS: u64 = 30_000;
const CACHE_TTL_SECS: u64 = 24 * 3600;
const CACHE_KEEP: usize = 24;
const CACHE_SAFE_AGE_SECS: u64 = 600;

static RENDER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
    fn class(self) -> &'static str {
        match self {
            Tone::Primary => "",
            Tone::Mint => "mint",
            Tone::Success => "success",
            Tone::Warn => "warn",
            Tone::Error => "error",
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
                if t.is_empty() {
                    "知微提示".into()
                } else {
                    t
                },
                rest.trim().to_string(),
            )
        } else {
            let fallback_title = match tone {
                Tone::Error => "操作未完成",
                Tone::Warn => "需要注意",
                Tone::Success => "已完成",
                _ => "知微提示",
            };
            (fallback_title.to_string(), cleaned.to_string())
        };
        body = body
            .trim_start_matches(['❌', '⚠', '✅', '️'])
            .trim()
            .to_string();
        let mut n = Self::base(&title, "", "ACUMEN · NOTICE");
        n.cacheable = false;
        n.hint = "知微提示".into();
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
                        out.push(format!(
                            "{}. [{}]{} {}",
                            it.index, it.role, meta, it.content
                        ));
                    }
                }
                Block::Prompt { title, text } => {
                    if !title.is_empty() {
                        out.push(format!("【{title}】"));
                    }
                    out.push(text.clone());
                }
                Block::Chips {
                    title,
                    label,
                    items,
                    ..
                } => {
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

fn bold_html(escaped: &str) -> String {
    static BOLD: OnceLock<Regex> = OnceLock::new();
    let re = BOLD.get_or_init(|| Regex::new(r"\*\*([^*\n]+)\*\*").unwrap());
    re.replace_all(escaped, "<b>$1</b>").into_owned()
}

fn inline_html(raw: &str) -> String {
    let parts: Vec<&str> = raw.split('`').collect();
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i % 2 == 1 && i + 1 < parts.len() {
            out.push_str("<code class=\"ic\">");
            out.push_str(&esc(part));
            out.push_str("</code>");
        } else {
            if i % 2 == 1 {
                out.push('`');
            }
            out.push_str(&bold_html(&esc(part)));
        }
    }
    out
}

fn flush_para(out: &mut String, buf: &mut Vec<String>) {
    if buf.is_empty() {
        return;
    }
    let joined = buf
        .iter()
        .map(|s| inline_html(s))
        .collect::<Vec<_>>()
        .join("\n");
    out.push_str("<p>");
    out.push_str(&joined);
    out.push_str("</p>");
    buf.clear();
}

fn flush_list(out: &mut String, kind: &mut Option<bool>, items: &mut Vec<String>) {
    let Some(is_ul) = *kind else { return };
    out.push_str(if is_ul { "<ul>" } else { "<ol>" });
    for it in items.iter() {
        out.push_str("<li>");
        out.push_str(it);
        out.push_str("</li>");
    }
    out.push_str(if is_ul { "</ul>" } else { "</ol>" });
    *kind = None;
    items.clear();
}

fn ordered_prefix(line: &str) -> Option<&str> {
    static OL: OnceLock<Regex> = OnceLock::new();
    let re = OL.get_or_init(|| Regex::new(r"^\s*\d+[.、)]\s+").unwrap());
    re.find(line).map(|m| &line[m.end()..])
}

fn unordered_prefix(line: &str) -> Option<&str> {
    let t = line.trim_start();
    for p in ["- ", "* ", "• ", "· "] {
        if let Some(rest) = t.strip_prefix(p) {
            return Some(rest);
        }
    }
    None
}

fn emit_code(out: &mut String, lang: &str, lines: &[String]) {
    out.push_str("<pre>");
    if !lang.trim().is_empty() {
        out.push_str("<span class=\"code-lang\">");
        out.push_str(&esc(lang.trim()));
        out.push_str("</span>");
    }
    out.push_str("<code>");
    out.push_str(&esc(&lines.join("\n")));
    out.push_str("</code></pre>");
}

fn fence_close_only(line: &str, open_len: usize) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| c == '`') && t.chars().count() >= open_len
}

pub fn markdown_html(text: &str) -> String {
    let mut out = String::new();
    let mut para: Vec<String> = Vec::new();
    let mut list_kind: Option<bool> = None;
    let mut list_items: Vec<String> = Vec::new();
    let mut fence_len = 0usize;
    let mut code_lang = String::new();
    let mut code_lines: Vec<String> = Vec::new();
    let normalized = text.replace("\r\n", "\n");
    let raw_lines: Vec<&str> = normalized.split('\n').collect();
    let mut i = 0usize;
    while i < raw_lines.len() {
        let line = raw_lines[i];
        let t = line.trim_start();
        if fence_len > 0 {
            if fence_close_only(line, fence_len) {
                emit_code(&mut out, &code_lang, &code_lines);
                fence_len = 0;
                code_lang.clear();
                code_lines.clear();
            } else {
                code_lines.push(line.to_string());
            }
            i += 1;
            continue;
        }
        if t.starts_with("```") {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            fence_len = t.chars().take_while(|c| *c == '`').count();
            code_lang = t
                .chars()
                .skip(fence_len)
                .collect::<String>()
                .trim()
                .chars()
                .take(24)
                .collect();
            i += 1;
            continue;
        }
        if t.starts_with('>') {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            let mut qlines: Vec<String> = Vec::new();
            while i < raw_lines.len() {
                let qt = raw_lines[i].trim_start();
                if let Some(q) = qt.strip_prefix('>') {
                    qlines.push(q.trim_start().to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("<blockquote><p>");
            out.push_str(
                &qlines
                    .iter()
                    .map(|s| inline_html(s))
                    .collect::<Vec<_>>()
                    .join("<br>"),
            );
            out.push_str("</p></blockquote>");
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            i += 1;
            continue;
        }
        if trimmed.len() >= 3
            && (trimmed.chars().all(|c| c == '-') || trimmed.chars().all(|c| c == '*'))
        {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            out.push_str("<hr class=\"md-sep\">");
            i += 1;
            continue;
        }
        if let Some(rest) = t.strip_prefix("#### ") {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            out.push_str("<h4>");
            out.push_str(&inline_html(rest));
            out.push_str("</h4>");
            i += 1;
            continue;
        }
        if let Some(rest) = t.strip_prefix("### ") {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            out.push_str("<h3>");
            out.push_str(&inline_html(rest));
            out.push_str("</h3>");
            i += 1;
            continue;
        }
        if let Some(rest) = t.strip_prefix("## ") {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            out.push_str("<h2>");
            out.push_str(&inline_html(rest));
            out.push_str("</h2>");
            i += 1;
            continue;
        }
        if let Some(rest) = t.strip_prefix("# ") {
            flush_para(&mut out, &mut para);
            flush_list(&mut out, &mut list_kind, &mut list_items);
            out.push_str("<h2>");
            out.push_str(&inline_html(rest));
            out.push_str("</h2>");
            i += 1;
            continue;
        }
        if let Some(rest) = unordered_prefix(line) {
            flush_para(&mut out, &mut para);
            if list_kind != Some(true) {
                flush_list(&mut out, &mut list_kind, &mut list_items);
                list_kind = Some(true);
            }
            list_items.push(inline_html(rest));
            i += 1;
            continue;
        }
        if let Some(rest) = ordered_prefix(line) {
            flush_para(&mut out, &mut para);
            if list_kind != Some(false) {
                flush_list(&mut out, &mut list_kind, &mut list_items);
                list_kind = Some(false);
            }
            list_items.push(inline_html(rest));
            i += 1;
            continue;
        }
        flush_list(&mut out, &mut list_kind, &mut list_items);
        para.push(line.to_string());
        i += 1;
    }
    if fence_len > 0 {
        emit_code(&mut out, &code_lang, &code_lines);
    }
    flush_para(&mut out, &mut para);
    flush_list(&mut out, &mut list_kind, &mut list_items);
    out
}

fn icon_svg(name: &str) -> &'static str {
    match name {
        "chat" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M20.5 11.5a7.5 7.5 0 0 1-7.5 7.3c-1.3 0-2.6-.3-3.6-.7L4 19l1.2-4.6A7.3 7.3 0 0 1 5 11a7.5 7.5 0 0 1 15 .5Z\"/><path d=\"M9 11.5h.01M12 11.5h.01M15 11.5h.01\"/></svg>"
        }
        "sliders" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"><path d=\"M4 7h16M4 12h16M4 17h16\"/><circle cx=\"9\" cy=\"7\" r=\"2.2\" fill=\"currentColor\"/><circle cx=\"15.5\" cy=\"12\" r=\"2.2\" fill=\"currentColor\"/><circle cx=\"8\" cy=\"17\" r=\"2.2\" fill=\"currentColor\"/></svg>"
        }
        "rooms" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"><rect x=\"3.5\" y=\"4\" width=\"17\" height=\"6.2\" rx=\"2.5\"/><rect x=\"3.5\" y=\"13.8\" width=\"17\" height=\"6.2\" rx=\"2.5\"/><path d=\"M7 7.1h.01M7 16.9h.01\"/></svg>"
        }
        "models" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linejoin=\"round\"><path d=\"M12 3 20 7.4v9.2L12 21l-8-4.4V7.4Z\"/><path d=\"m4.5 7.6 7.5 4.2 7.5-4.2M12 11.8V21\"/></svg>"
        }
        "history" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M3.5 12a8.5 8.5 0 1 0 2.6-6.1\"/><path d=\"M3.5 4.4v4.6h4.6M12 7.5V12l3 2\"/></svg>"
        }
        "prompt" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"><path d=\"M5 6.5h14M5 11h11M5 15.5h8\"/></svg>"
        }
        "spark" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linejoin=\"round\"><path d=\"M12 3.5 14 10l6.5 2-6.5 2-2 6.5-2-6.5-6.5-2 6.5-2Z\"/></svg>"
        }
        _ => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 11v5M12 8h.01\"/></svg>"
        }
    }
}

fn brand_svg_defs() -> &'static str {
    r##"<svg width="0" height="0" style="position:absolute;left:-999px" aria-hidden="true"><defs>
    <linearGradient id="zwbg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#7C6BFF"/><stop offset=".52" stop-color="#573BDD"/><stop offset="1" stop-color="#332196"/></linearGradient>
    <radialGradient id="zwglow" cx=".82" cy=".1" r=".68"><stop offset="0" stop-color="#7CFFD9" stop-opacity=".26"/><stop offset="1" stop-color="#7CFFD9" stop-opacity="0"/></radialGradient>
    <linearGradient id="zwleaf" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="#2BD7A2"/><stop offset="1" stop-color="#9BFFE4"/></linearGradient>
    </defs></svg>"##
}

fn brand_tile(class: &str) -> String {
    format!(
        r##"<svg class="{class}" viewBox="0 0 64 64" aria-hidden="true"><rect width="64" height="64" rx="15" fill="url(#zwbg)"/><rect width="64" height="64" rx="15" fill="url(#zwglow)"/><g transform="rotate(-7 32 32)"><path fill="#FFFEFF" fill-rule="evenodd" d="M10.2 34.2C10.2 23.3 19.1 18.2 32 18.2C44.9 18.2 53.8 23.3 53.8 34.2C53.8 44.9 45 50.2 32.4 50.2C29.1 50.2 26 49.7 23.4 48.8L13.8 55.4C12.4 56.4 10.6 55.4 10.6 53.7V45.8C9.6 42.3 9.4 38.4 10.2 34.2ZM24.2 27.7a4.1 4.1 0 0 0-4.1 4.1v3.6a4.1 4.1 0 0 0 8.2 0v-3.6a4.1 4.1 0 0 0-4.1-4.1ZM39.8 27.7a4.1 4.1 0 0 0-4.1 4.1v3.6a4.1 4.1 0 0 0 8.2 0v-3.6a4.1 4.1 0 0 0-4.1-4.1Z"/><path fill="url(#zwleaf)" d="M31 18.3C31.6 11.4 36.8 6.7 45.2 6.6C45.7 13.3 40.7 18 33.2 18.9Z"/></g><rect x=".5" y=".5" width="63" height="63" rx="14.5" fill="none" stroke="#FFFFFF" stroke-opacity=".18"/></svg>"##,
        class = class
    )
}

fn sec_head(title: &str, en: &str, icon: &str, mint: bool, count_label: Option<String>) -> String {
    let ico = if icon.is_empty() {
        String::new()
    } else {
        format!(
            r#"<span class="sec-ico{}">{}</span>"#,
            if mint { " mint" } else { "" },
            icon_svg(icon)
        )
    };
    let en_html = if en.is_empty() {
        String::new()
    } else {
        format!(r#"<span class="sec-en">{}</span>"#, esc(en))
    };
    let count_html = match count_label {
        Some(c) if !c.is_empty() => format!(r#"<span class="sec-count">{}</span>"#, esc(&c)),
        _ => String::new(),
    };
    format!(
        r#"<div class="sec-head">{ico}<span class="sec-title">{title}</span>{en_html}{count_html}</div>"#,
        ico = ico,
        title = esc(title),
        en_html = en_html,
        count_html = count_html
    )
}

fn empty_html(title: &str, detail: &str) -> String {
    format!(
        r#"<div class="empty"><b>{}</b><span>{}</span></div>"#,
        esc(title),
        inline_html(detail)
    )
}

pub fn notice_body_html(n: &Notice) -> String {
    let mut body = String::new();
    if !n.stats.is_empty() {
        body.push_str("<div class=\"stats\">");
        for s in &n.stats {
            body.push_str(&format!(r#"<div class="stat"><span class="stat-label">{}</span><span class="stat-value{}">{}</span></div>"#,
                esc(&s.label), if s.mono { " mono" } else { "" }, esc(&s.value)));
        }
        body.push_str("</div>");
    }
    for b in &n.blocks {
        match b {
            Block::Commands {
                title,
                en,
                icon,
                mint,
                items,
            } => {
                if items.is_empty() {
                    continue;
                }
                body.push_str("<div class=\"block\">");
                body.push_str(&sec_head(
                    title,
                    en,
                    icon,
                    *mint,
                    Some(format!("{} 条", items.len())),
                ));
                body.push_str("<div class=\"cmd-grid\">");
                for it in items {
                    body.push_str(&format!(r#"<div class="cmd-card{}"><div class="cmd-code">{}</div><div class="cmd-note">{}</div></div>"#,
                        if *mint { " mint" } else { "" }, esc(&it.code), inline_html(&it.note)));
                }
                body.push_str("</div></div>");
            }
            Block::Rooms {
                title,
                icon,
                mint,
                items,
            } => {
                body.push_str("<div class=\"block\">");
                body.push_str(&sec_head(title, "ROOMS", icon, *mint, None));
                if items.is_empty() {
                    body.push_str(&empty_html(
                        "还没有房间",
                        "发 ##名称 (描述) 建一间，或发 oai 看速查",
                    ));
                } else {
                    body.push_str("<div class=\"seg\">");
                    for (i, r) in items.iter().enumerate() {
                        let initial: String = r.name.chars().take(1).collect();
                        let desc = if r.description.trim().is_empty() {
                            "（无描述）"
                        } else {
                            r.description.trim()
                        };
                        let tools = if r.tools.trim().is_empty() {
                            "off"
                        } else {
                            r.tools.trim()
                        };
                        let tool_label = match tools {
                            "off" => "工具 off",
                            "web" => "联网 web",
                            "full" => "全量 full",
                            other => other,
                        };
                        let model_label = if r.model_custom {
                            r.model.clone()
                        } else {
                            format!("默认 · {}", short_model_name(&r.model))
                        };
                        let mut tags = format!(
                            r#"<span class="tag model">{}</span><span class="tag tool-{}">{}</span>"#,
                            esc(&model_label),
                            esc(tools),
                            esc(tool_label)
                        );
                        if !r.thinking.trim().is_empty() {
                            tags.push_str(&format!(
                                r#"<span class="tag">思考 {}</span>"#,
                                esc(&r.thinking)
                            ));
                        }
                        body.push_str(&format!(
                            r#"<div class="seg-item room-item"><div class="room-body"><div class="room-avatar tone-{tone}">{initial}</div><div class="room-main"><div class="room-top"><span class="room-name">{name}</span><span class="room-counts"><b class="{z1}">{pub_n}</b> 公共 · <b class="{z2}">{priv_n}</b> 私聊</span></div><div class="room-desc">{desc}</div><div class="room-tags">{tags}</div></div></div></div>"#,
                            tone = i % 4, initial = esc(&initial), name = esc(&r.name), pub_n = r.public_count, priv_n = r.private_count,
                            z1 = if r.public_count == 0 { "zero" } else { "" }, z2 = if r.private_count == 0 { "zero" } else { "" },
                            desc = esc(desc), tags = tags,
                        ));
                    }
                    body.push_str("</div>");
                }
                body.push_str("</div>");
            }
            Block::Models {
                title,
                icon,
                mint,
                groups,
                legend,
            } => {
                body.push_str("<div class=\"block\">");
                body.push_str(&sec_head(title, "MODELS", icon, *mint, None));
                if groups.is_empty() {
                    body.push_str(&empty_html(
                        "还没有配模型接口",
                        "发 oai <供应商> <密钥> 接入后再拉取",
                    ));
                } else {
                    body.push_str("<div class=\"prov-group\">");
                    for g in groups {
                        let is_err = g.error.is_some();
                        let badge = if is_err {
                            String::new()
                        } else if g.default_badge {
                            r#"<span class="prov-badge">默认</span>"#.to_string()
                        } else {
                            String::new()
                        };
                        let count = if is_err {
                            "拉取失败".to_string()
                        } else {
                            format!("{} 个", g.models.len() + g.more)
                        };
                        body.push_str(&format!(r#"<div class="prov{}"><div class="prov-head"><span class="prov-status"></span><span class="prov-name">{}</span>{}<span class="prov-prefix">{}</span><span class="prov-count">{}</span></div>"#,
                            if is_err { " err" } else { "" }, esc(&g.name), badge, esc(&g.prefix_hint), esc(&count)));
                        if let Some(err) = &g.error {
                            body.push_str(&format!(
                                r#"<div class="prov-err-text">{}</div>"#,
                                esc(err)
                            ));
                        } else if g.models.is_empty() {
                            body.push_str("<div class=\"prov-err-text\" style=\"color:var(--ink-muted)\">（接口未返回模型）</div>");
                        } else {
                            body.push_str("<div class=\"model-chips\">");
                            for m in &g.models {
                                let is_hl = g.highlight.iter().any(|h| h.eq_ignore_ascii_case(m));
                                if is_hl {
                                    body.push_str(&format!(
                                        r#"<span class="mchip hl"><i></i><span>{}</span></span>"#,
                                        esc(m)
                                    ));
                                } else {
                                    body.push_str(&format!(
                                        r#"<span class="mchip"><span>{}</span></span>"#,
                                        esc(m)
                                    ));
                                }
                            }
                            if g.more > 0 {
                                body.push_str(&format!(
                                    r#"<span class="mchip more">… 另 {} 个见控制台</span>"#,
                                    g.more
                                ));
                            }
                            body.push_str("</div>");
                        }
                        body.push_str("</div>");
                    }
                    body.push_str("</div>");
                    if *legend {
                        body.push_str("<div class=\"legend\"><i></i><span>实心胶囊为当前默认模型</span></div>");
                    }
                }
                body.push_str("</div>");
            }
            Block::Timeline {
                title,
                icon,
                mint,
                items,
            } => {
                body.push_str("<div class=\"block\">");
                body.push_str(&sec_head(
                    title,
                    "HISTORY",
                    icon,
                    *mint,
                    Some(format!("{} 条", items.len())),
                ));
                if items.is_empty() {
                    body.push_str(&empty_html(
                        "还没有对话记录",
                        "在房间里发一句内容，这里就会出现历史",
                    ));
                } else {
                    body.push_str("<div class=\"tl\">");
                    for it in items {
                        if it.missing {
                            body.push_str(&format!(r#"<div class="msg missing"><div class="msg-bubble"><div class="msg-head"><span class="msg-num">#{idx}</span><span style="color:var(--ink-faint)">该序号不存在</span></div></div></div>"#, idx = it.index));
                            continue;
                        }
                        let is_user = it.role == "用户" || it.role == "user";
                        let meta = if it.meta.is_empty() {
                            String::new()
                        } else {
                            format!(r#"<span class="msg-meta">{}</span>"#, esc(&it.meta))
                        };
                        let mut atts_html = String::new();
                        if !it.atts.is_empty() {
                            atts_html.push_str("<div class=\"msg-atts\">");
                            for a in &it.atts {
                                atts_html.push_str(&format!(
                                    r#"<span class="msg-att">{}</span>"#,
                                    esc(a)
                                ));
                            }
                            atts_html.push_str("</div>");
                        }
                        body.push_str(&format!(
                            r#"<div class="msg{u}"><div class="msg-bubble"><div class="msg-head"><span class="msg-num">#{idx}</span><span>{role}</span>{meta}</div><div class="md msg-md">{text}</div>{atts}</div></div>"#,
                            u = if is_user { " user" } else { "" }, idx = it.index, role = esc(&it.role), meta = meta, text = markdown_html(&it.content), atts = atts_html,
                        ));
                    }
                    body.push_str("</div>");
                }
                body.push_str("</div>");
            }
            Block::Prompt { title, text } => {
                body.push_str("<div class=\"block\">");
                if !title.is_empty() {
                    body.push_str(&sec_head(title, "PROMPT", "prompt", true, None));
                }
                body.push_str(&format!(
                    r#"<div class="prompt-box"><div class="prompt-text">{}</div></div>"#,
                    esc(text)
                ));
                body.push_str("</div>");
            }
            Block::Chips {
                title,
                label,
                items,
                highlight,
            } => {
                body.push_str("<div class=\"block\">");
                if !title.is_empty() {
                    body.push_str(&sec_head(
                        title,
                        "",
                        "models",
                        false,
                        Some(format!("{} 个", items.len())),
                    ));
                }
                if !label.is_empty() {
                    body.push_str(&format!(
                        r#"<div class="sub" style="margin:0 0 8px">{}</div>"#,
                        esc(label)
                    ));
                }
                body.push_str("<div class=\"model-chips\" style=\"margin-top:0\">");
                for it in items {
                    let is_hl = highlight.iter().any(|h| h == it);
                    if is_hl {
                        body.push_str(&format!(
                            r#"<span class="mchip hl"><i></i><span>{}</span></span>"#,
                            esc(it)
                        ));
                    } else {
                        body.push_str(&format!(
                            r#"<span class="mchip"><span>{}</span></span>"#,
                            esc(it)
                        ));
                    }
                }
                body.push_str("</div></div>");
            }
            Block::Pairs { title, items } => {
                body.push_str("<div class=\"block\">");
                if !title.is_empty() {
                    body.push_str(&sec_head(title, "", "rooms", false, None));
                }
                body.push_str("<div class=\"kv-panel\">");
                for (k, v, mono) in items {
                    body.push_str(&format!(r#"<div class="kv"><span class="kv-k">{}</span><span class="kv-v{}">{}</span></div>"#, esc(k), if *mono { " mono" } else { "" }, esc(v)));
                }
                body.push_str("</div></div>");
            }
            Block::Callout { tone, title, text } => {
                body.push_str("<div class=\"block\" style=\"margin-top:12px\">");
                let title_html = if title.is_empty() {
                    String::new()
                } else {
                    format!(r#"<div class="callout-title">{}</div>"#, esc(title))
                };
                body.push_str(&format!(
                    r#"<div class="callout {}">{}<div class="callout-text">{}</div></div>"#,
                    tone.class(),
                    title_html,
                    inline_html(text)
                ));
                body.push_str("</div>");
            }
            Block::Markdown {
                title,
                icon,
                mint,
                text,
            } => {
                body.push_str("<div class=\"block\">");
                if !title.is_empty() {
                    body.push_str(&sec_head(title, "", icon, *mint, None));
                }
                body.push_str("<div class=\"md\">");
                body.push_str(&markdown_html(text));
                body.push_str("</div></div>");
            }
            Block::Text { title, text } => {
                body.push_str("<div class=\"block\">");
                if !title.is_empty() {
                    body.push_str(&sec_head(title, "", "", false, None));
                }
                body.push_str("<div class=\"prompt-text\">");
                body.push_str(&esc(text));
                body.push_str("</div></div>");
            }
            Block::Empty { title, detail } => {
                body.push_str("<div class=\"block\">");
                body.push_str(&empty_html(title, detail));
                body.push_str("</div>");
            }
        }
    }
    body
}

pub fn notice_html(n: &Notice, dark: bool, trace_footer: bool) -> String {
    let title_cls = if n.title.chars().count() > 17 {
        "tiny"
    } else if n.title.chars().count() > 10 {
        "long"
    } else {
        ""
    };
    let right_top = if !n.command.is_empty() {
        format!(
            r#"<span class="cmd-pill"><span class="cmd-prompt">›</span><span>{}</span></span>"#,
            esc(&n.command)
        )
    } else if n.stamp_right {
        format!(
            r#"<span class="stamp-pill">{}</span>"#,
            beijing_now().format("%m-%d %H:%M")
        )
    } else {
        String::new()
    };
    let sub_html = if n.subtitle.trim().is_empty() {
        String::new()
    } else {
        format!(r#"<p class="sub">{}</p>"#, inline_html(&n.subtitle))
    };
    let right_foot = if trace_footer && !n.trace.is_empty() {
        esc(&n.trace)
    } else if !n.hint.is_empty() {
        inline_html(&n.hint)
    } else if !n.command.is_empty() {
        esc(&n.command)
    } else {
        String::new()
    };
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=480"><style>{css}</style></head>
<body class="{dark_cls}">{defs}<div class="shot"><div class="card">
<div class="top"><div class="brand">{brand}<div class="brand-text"><span class="brand-name">知微</span><span class="kicker-en">{kicker}</span></div></div>{right_top}</div>
<div class="hero"><h1 class="{title_cls}">{title}</h1>{sub_html}</div>
{body}
<div class="foot"><div class="foot-left">{foot_brand}<span><b>知微 Acumen</b></span></div><div class="foot-right">{right_foot}</div></div>
</div></div></body></html>"#,
        css = DESIGN_CSS,
        dark_cls = if dark { "dark" } else { "" },
        defs = brand_svg_defs(),
        brand = brand_tile("brand-tile"),
        kicker = esc(&n.kicker_en),
        right_top = right_top,
        title_cls = title_cls,
        title = esc(&n.title),
        sub_html = sub_html,
        body = notice_body_html(n),
        foot_brand = brand_tile("foot-mark"),
        right_foot = right_foot,
    )
}

fn est_lines(s: &str, per_line: usize) -> usize {
    let per = per_line.max(1);
    s.split('\n')
        .map(|l| l.chars().count().div_ceil(per).max(1))
        .sum::<usize>()
        .max(1)
}

pub fn estimate_notice_height(n: &Notice) -> f64 {
    let mut h = 175.0;
    if !n.stats.is_empty() {
        h += 40.0;
    }
    for b in &n.blocks {
        h += 44.0;
        match b {
            Block::Commands { items, .. } => h += (items.len().div_ceil(2).max(1) as f64) * 80.0,
            Block::Rooms { items, .. } => h += (items.len().max(1) as f64) * 98.0,
            Block::Models { groups, legend, .. } => {
                for g in groups {
                    h += 46.0 + g.models.len().min(60).div_ceil(2) as f64 * 44.0;
                }
                if *legend {
                    h += 24.0;
                }
            }
            Block::Timeline { items, .. } => {
                for it in items {
                    h += if it.missing {
                        42.0
                    } else {
                        (est_lines(&it.content, 21) as f64) * 24.0
                            + 38.0
                            + (it.atts.len() as f64) * 22.0
                    };
                }
            }
            Block::Prompt { text, .. } | Block::Text { text, .. } => {
                h += (est_lines(text, 22) as f64) * 25.0 + 36.0
            }
            Block::Markdown { text, .. } => h += (est_lines(text, 22) as f64) * 26.0 + 30.0,
            Block::Callout { text, title, .. } => {
                h +=
                    (est_lines(text, 24) as f64) * 21.0 + if title.is_empty() { 32.0 } else { 54.0 }
            }
            Block::Chips { items, label, .. } => {
                h += (items.len().div_ceil(2).max(1) as f64) * 40.0
                    + if label.is_empty() { 8.0 } else { 30.0 }
            }
            Block::Pairs { items, .. } => h += (items.len() as f64) * 36.0,
            Block::Empty { .. } => h += 92.0,
        }
    }
    (h * 1.15 + 120.0).min(60_000.0)
}

pub fn effective_scale(n: &Notice, requested: f64) -> f64 {
    let est_h = estimate_notice_height(n).max(400.0);
    let max_s = (PIXEL_BUDGET / (CARD_WIDTH as f64 * est_h)).sqrt();
    let s = requested.clamp(1.0, 4.0).min(max_s).clamp(1.0, 4.0);
    ((s * 100.0).floor() / 100.0).max(1.0)
}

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

async fn screenshot_to(
    ctx: &PluginContext,
    page: &str,
    scale: f64,
    rel_dest: &str,
) -> Result<(), String> {
    let resp = ctx
        .screenshot_html_full(
            page,
            CARD_WIDTH,
            1,
            CARD_MAX_HEIGHT,
            scale,
            "png",
            96,
            rel_dest,
            NOTICE_TIMEOUT_MS,
        )
        .await
        .map_err(|e| format!("截图失败：{}", e.message))?;
    if resp.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("截图服务未返回成功".into());
    }
    let raw_rel = resp
        .get("raw_path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if raw_rel.is_empty() || !acumen_proto::safe_relative_path(&raw_rel) {
        return Err("截图服务没有返回安全路径".into());
    }
    let raw = ctx.data_dir().join(&raw_rel);
    if resp
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let _ = std::fs::remove_file(&raw);
        return Err("内容超出卡片最大高度".into());
    }
    let dest = ctx.data_dir().join(rel_dest);
    if let Some(parent) = dest.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        let _ = std::fs::remove_file(&raw);
        return Err(format!("创建卡片目录失败：{e}"));
    }
    if dest.exists() {
        let _ = std::fs::remove_file(&dest);
    }
    match std::fs::rename(&raw, &dest) {
        Ok(_) => {}
        Err(_) => {
            if let Err(e) = std::fs::copy(&raw, &dest) {
                let _ = std::fs::remove_file(&dest);
                let _ = std::fs::remove_file(&raw);
                return Err(format!("保存卡片失败：{e}"));
            }
            let _ = std::fs::remove_file(&raw);
        }
    }
    set_private_perms(&dest);
    if !cache_file_valid(&dest) {
        let _ = std::fs::remove_file(&dest);
        return Err("生成的卡片不是有效 PNG".into());
    }
    Ok(())
}

pub async fn render_notice(
    ctx: &PluginContext,
    notice: &Notice,
    scale: f64,
    trace_footer: bool,
) -> Result<(String, bool), String> {
    let scale = effective_scale(notice, scale);
    let page = notice_html(notice, is_night(), trace_footer);
    if page.len() > 480 * 1024 {
        return Err("卡片内容过大".into());
    }
    if !notice.cacheable {
        let mut h = Sha256::new();
        h.update(page.as_bytes());
        h.update(unique_stamp().as_bytes());
        let short = &hex::encode(h.finalize())[..16];
        let rel = format!("out/once/notice-{short}.png");
        let tmp_rel = format!("cache/notice-once-{short}.png");
        let _guard = RENDER_LOCK.lock().await;
        cleanup_once_dir(&ctx.data_dir().join("out/once"));
        screenshot_to(ctx, &page, scale, &tmp_rel).await?;
        let dest = ctx.data_dir().join(&rel);
        let tmp_path = ctx.data_dir().join(&tmp_rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
        }
        std::fs::rename(&tmp_path, &dest).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            format!("移动卡片失败：{e}")
        })?;
        return Ok((rel, false));
    }
    let mut hasher = Sha256::new();
    hasher.update(page.as_bytes());
    hasher.update(format!("|{scale:.3}|png|v3-{CARD_WIDTH}").as_bytes());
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
    let tmp_rel = format!("cache/notice-tmp-{short}.png");
    screenshot_to(ctx, &page, scale, &tmp_rel).await?;
    let tmp_path = ctx.data_dir().join(&tmp_rel);
    match std::fs::rename(&tmp_path, &dest) {
        Ok(_) => {}
        Err(_) => {
            if let Err(e) = std::fs::copy(&tmp_path, &dest) {
                let _ = std::fs::remove_file(&dest);
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!("写入卡片缓存失败：{e}"));
            }
            let _ = std::fs::remove_file(&tmp_path);
        }
    }
    set_private_perms(&dest);
    Ok((rel, true))
}

fn unique_stamp() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}", nanos)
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
    let scale = effective_scale(&notice, scale);
    let page = notice_html(&notice, is_night(), !footer.is_empty());
    if page.len() > 480 * 1024 {
        return Err("卡片内容过大".into());
    }
    let _guard = RENDER_LOCK.lock().await;
    screenshot_to(ctx, &page, scale, &rel).await?;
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
    .with_hint("支持 ! 与 / 前缀");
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
        Stat::new("默认模型", model_short, false),
    ];
    n.blocks.push(Block::Commands {
        title: "对话与房间".into(),
        en: "CHAT".into(),
        icon: "chat".into(),
        mint: false,
        items: vec![
            CommandItem::new("<房间> <内容>", "进房对话；`&` 私聊 `~` 临时"),
            CommandItem::new("<房间>~", "重生；`<房间>!` 停止"),
            CommandItem::new(format!("{p}#"), "房间列表与状态一览"),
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
            CommandItem::new(format!("{p}%"), "拉取可用模型列表"),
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
        .with_command(&format!("{prefix}#"))
        .with_hint(&format!("##名称 建房 · {prefix}oai 速查"));
    n.file_label = "房间列表".into();
    n.stats = vec![
        Stat::new("共", format!("{} 间", items.len()), false),
        Stat::new("默认模型", default_short, false),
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
    let mut n = Notice::base("可用模型", &subtitle, "MODELS").with_command(&format!("{prefix}%"));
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
    let mut n = Notice::base(
        "默认模型",
        "发序号或模型名即可切换全局默认",
        "DEFAULT MODEL",
    )
    .with_command(&format!("{prefix}oai 用"));
    n.file_label = "默认模型".into();
    n.stats = vec![Stat::new(&prov_label, short, false)];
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

    #[test]
    fn escapes_and_keeps_paragraphs() {
        let page = notice_html(
            &Notice::chat_reply(
                "测试房",
                "第一行\n<script>alert(1)</script>",
                "模型 deepseek-flash · 1.2s",
            ),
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
    fn markdown_renders_structures_and_handles_unpaired_backtick() {
        let md = "## 标题\n**重点** 与 `code<1>`\n未闭合 `尾\n\n- 第一项\n- 第二项\n\n> 引用\n\n```bash\ncat <<'EOF'\n```extra\nEOF\n```\n<script>x</script>";
        let html = markdown_html(md);
        assert!(html.contains("<h2>标题</h2>"));
        assert!(html.contains("<b>重点</b>"));
        assert!(html.contains("<code class=\"ic\">code&lt;1&gt;</code>"));
        assert!(html.contains("`尾"));
        assert!(html.contains("<ul><li>第一项</li><li>第二项</li></ul>"));
        assert!(html.contains("```extra"));
        assert!(!html.contains("<script>x</script>"));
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
        let mut n =
            Notice::base("AI 房间速查", "模型 <script>bad</script>", "GUIDE").with_command("!oai");
        n.blocks.push(Block::Commands {
            title: "开始使用".into(),
            en: "START".into(),
            icon: "chat".into(),
            mint: false,
            items: vec![CommandItem::new("!#", "看房间列表")],
        });
        let html = notice_html(&n, true, false);
        assert!(html.contains("cmd-grid"));
        assert!(html.contains("class=\"dark\""));
        assert!(!html.contains("<script>bad</script>"));
    }

    #[test]
    fn plain_notice_titles_and_tones() {
        let n = Notice::from_plain("❌ 模型请求超时：连接上游服务超过 180 秒，请稍后重试");
        assert_eq!(n.title, "操作未完成");
        assert!(!n.cacheable);
        assert!(notice_html(&n, false, false).contains("callout error"));
    }

    #[test]
    fn builders_produce_expected_prefixes_and_help_copy_matches_parser() {
        let cfg = crate::state::OaiCfg::from_value(
            &serde_json::json!({"providers": {"deepseek": {"api_base": "https://api.deepseek.com", "api_key": "sk-x", "models": ["deepseek-flash"]}}}),
        );
        let mut stored = crate::state::StoredConfig::default();
        let mut a =
            crate::state::Agent::new("小智", "deepseek/deepseek-flash", "你是助手", "智能助手");
        a.tools = "web".into();
        stored.agents.push(a);
        let h = help_notice(&cfg, &stored, "deepseek/deepseek-flash", "!");
        let html = notice_html(&h, false, false);
        assert!(html.contains("!oai &lt;供应商&gt; 清除"));
        assert!(!html.contains("清除密钥"));
        assert!(html.contains("oai 用"));
        let r = rooms_notice(&stored.agents, "deepseek/deepseek-flash", "!");
        assert!(notice_html(&r, true, false).contains("小智"));
        let groups = vec![ProviderGroup {
            name: "deepseek".into(),
            models: vec!["deepseek/deepseek-flash".into()],
            error: None,
            default_badge: true,
            highlight: vec!["deepseek/deepseek-flash".into()],
            more: 3,
            prefix_hint: String::new(),
        }];
        let m = models_notice(groups, "deepseek/deepseek-flash", 1, "!");
        assert!(notice_html(&m, false, false).contains("另 3 个见控制台"));
        let dm = default_model_notice(
            "deepseek/deepseek-flash",
            &["deepseek/deepseek-flash".into(), "mock/m".into()],
            "!",
        );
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
    fn write_preview_fixtures_when_requested() {
        let Some(dir) = std::env::var_os("OAI_CARD_PREVIEW_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut samples: Vec<(String, Notice, bool)> = Vec::new();
        let mut stored = crate::state::StoredConfig::default();
        for (name, desc, model, tools, think, pubn, privn) in [
            (
                "nnn",
                "新建智能体",
                "deepseek/deepseek-flash",
                "full",
                "max",
                0,
                12,
            ),
            (
                "管家",
                "日程与设备管理助手，整理每日待办与提醒",
                "apilio/gemini-3.8-flash",
                "web",
                "medium",
                38,
                6,
            ),
            (
                "歌",
                "点歌与写歌专用",
                "deepseek/deepseek-flash",
                "off",
                "",
                5,
                0,
            ),
            (
                "译",
                "中英日互译，保留专业术语与语气",
                "deepseek/deepseek-flash",
                "web",
                "off",
                120,
                44,
            ),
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
        let cfg = crate::state::OaiCfg::from_value(
            &serde_json::json!({"providers": {"deepseek": {"api_base": "https://api.deepseek.com", "api_key": "k"}}}),
        );
        stored.local_providers.insert(
            "apilio".into(),
            crate::state::LocalProvider {
                api_base: "https://x".into(),
                api_key: "k".into(),
                models: vec![],
            },
        );
        let help = help_notice(&cfg, &stored, "deepseek/deepseek-flash", "!");
        samples.push(("help-light".into(), help.clone(), false));
        samples.push(("help-dark".into(), help, true));
        let r = rooms_notice(&stored.agents, "deepseek/deepseek-flash", "!");
        samples.push(("rooms-light".into(), r.clone(), false));
        samples.push(("rooms-dark".into(), r, true));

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
        let m = models_notice(groups, "deepseek/deepseek-flash", 2, "!");
        samples.push(("models-light".into(), m.clone(), false));
        samples.push(("models-dark".into(), m, true));

        let mut items = Vec::new();
        for i in 1..=6 {
            items.push(HistoryItem {
                index: i, role: if i % 2 == 1 { "用户".into() } else { "助手".into() },
                content: if i == 2 { "这周重点三件事：\n1. **周一前**冻结接口字段；\n2. **周三前**完成深浅双色走查；\n3. **周五前**跑完灰度回归。".into() }
                    else if i == 3 { "ASR-OK".into() }
                    else { format!("第 {i} 条示例对话，检查气泡折行与行高。") },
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
        let h = history_notice(
            "nnn",
            "公共",
            items,
            "nnn/*",
            "共 7 条记录 · 发 nnn/序号 看单条",
        );
        samples.push(("history-light".into(), h.clone(), false));
        samples.push(("history-dark".into(), h, true));

        let mut err = Notice::from_plain(
            "❌ 模型请求失败：上游接口返回 429 Too Many Requests（当前供应商额度已耗尽或触发每分钟限流）。你可以发 !房间%模型 换其它模型，或发 oai 检查当前接入状态。",
        );
        err.command = "!oai".into();
        samples.push(("error-light".into(), err.clone(), false));
        samples.push(("error-dark".into(), err, true));

        let chat = Notice::chat_reply(
            "nnn",
            "### 方案对比与建议\n\n先看目前的接入方式，**推荐方案 B**，延迟和成本都更可控：\n\n- **延迟**：本地网关 120 ms，低于远端 900 ms\n- **稳定性**：断线自动重连与续传\n- **成本**：默认模型峰值下降约 60%\n\n> 注意：开启 full 工具档前请先配好管理员账号。\n\n```toml\n[oai]\nagent_default_model = \"deepseek/deepseek-flash\"\n```\n\n确认后我可以直接给完整配置。",
            "deepseek/deepseek-flash · 2.4s",
        );
        samples.push(("chat-light".into(), chat.clone(), false));
        samples.push(("chat-dark".into(), chat, true));

        for (name, n, d) in samples {
            let page = notice_html(&n, d, !n.trace.is_empty());
            std::fs::write(dir.join(format!("{name}.html")), page).unwrap();
        }
    }
}
