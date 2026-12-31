//! 原生排字引擎（Folio 2030）：字体发现 → HarfRust 塑形 → CJK/Latin 断行 →
//! 字形轮廓光栅缓存与彩色 emoji 位图缓存。全程不启动浏览器、不依赖 CSS 排版。
//!
//! 设计约束：
//! - 逻辑坐标（CSS px，480 版心），光栅化按 `scale` 放大；
//! - 字号/字重/字距全部走设计令牌，任何调用方不直接选字体；
//! - 缓存进程级复用（线程安全），单卡热渲染毫秒级完成。

use super::tokens::{Rgba, Role};
use skrifa::MetadataProvider;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// 一段带样式的行内文字（Markdown 内联解析的输出单位）。
#[derive(Clone, Debug)]
pub struct StyledSpan {
    pub text: String,
    pub role: Role,
    pub size: f32,
    pub weight: u16,
    pub color: Rgba,
    pub letter_spacing: f32,
    /// 行内代码：绘制芯片底色 + 等宽字体
    pub code: bool,
    pub underline: bool,
    pub strike: bool,
}

impl StyledSpan {
    pub fn new(text: impl Into<String>, role: Role, size: f32, weight: u16, color: Rgba) -> Self {
        Self {
            text: text.into(),
            role,
            size,
            weight,
            color,
            letter_spacing: 0.0,
            code: false,
            underline: false,
            strike: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct LaidGlyph {
    /// 相对当前文本项原点的 x 偏移（逻辑 px）
    pub dx: f32,
    /// 相对基线 的 y 偏移（逻辑 px，向下为正）
    pub dy: f32,
    /// 字体槽（FontBook::faces 下标）；emoji 时为 emoji 槽，gid 无意义
    pub font: u8,
    pub gid: u16,
    /// 彩色 emoji 字符序列（非空表示位图绘制）
    pub emoji: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Text,
    /// 行内代码芯片：先铺底再排字
    Code { bg: Rgba, border: Rgba },
}

#[derive(Clone, Debug)]
pub struct LineItem {
    /// 行内偏移（相对行左边界，未含对齐偏移）
    pub x: f32,
    pub width: f32,
    pub kind: ItemKind,
    pub color: Rgba,
    pub size: f32,
    pub role: Role,
    pub weight: u16,
    pub underline: bool,
    pub strike: bool,
    pub glyphs: Vec<LaidGlyph>,
    /// 该文本项的纯文本内容（HTML 镜像 / 可复制预览用）
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Line {
    /// 相对段落顶部
    pub y: f32,
    pub height: f32,
    /// 相对段落顶部的基线位置
    pub baseline: f32,
    /// 对齐后的行左偏移（在 max_width 内）
    pub x_off: f32,
    pub width: f32,
    pub items: Vec<LineItem>,
}

// ---------------------------------------------------------------------------
// FontBook
// ---------------------------------------------------------------------------

struct Face {
    id: fontdb::ID,
    upem: f32,
    ascent: f32,
    descent: f32,
    /// 可变字重轴 (min, default, max)
    wght: Option<(f32, f32, f32)>,
    emoji: bool,
}

pub struct FontBook {
    db: fontdb::Database,
    faces: Vec<Face>,
    sans: u8,
    serif: u8,
    mono: u8,
    emoji: Option<u8>,
    char_cache: Mutex<HashMap<(u8, char), u16>>,
    emoji_db: OnceLock<std::sync::Arc<fontdb::Database>>,
}

const SANS_FAMILIES: &[&str] = &[
    "Noto Sans CJK SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "HarmonyOS Sans SC",
    "MiSans",
    "PingFang SC",
    "Microsoft YaHei",
    "Noto Sans",
    "Roboto",
    "DejaVu Sans",
    "sans-serif",
];
const SERIF_FAMILIES: &[&str] = &[
    "Noto Serif CJK SC",
    "Noto Serif SC",
    "Source Han Serif SC",
    "Songti SC",
    "STSong",
    "SimSun",
    "Noto Serif",
    "DejaVu Serif",
    "serif",
];
const MONO_FAMILIES: &[&str] = &[
    "JetBrains Mono",
    "DejaVu Sans Mono",
    "Droid Sans Mono",
    "Noto Sans Mono",
    "Roboto Mono",
    "Liberation Mono",
    "Menlo",
    "Consolas",
    "monospace",
];
const EMOJI_FAMILIES: &[&str] = &[
    "Noto Color Emoji",
    "Apple Color Emoji",
    "Segoe UI Emoji",
    "Noto Emoji",
    "Twemoji Mozilla",
];

fn curated_font_files() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in [
        "ACUMEN_FOLIO_FONT_SANS",
        "ACUMEN_FOLIO_FONT_SERIF",
        "ACUMEN_FOLIO_FONT_MONO",
        "ACUMEN_FOLIO_FONT_EMOJI",
    ] {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim();
            if !v.is_empty() {
                out.push(v.to_string());
            }
        }
    }
    if let Ok(dir) = std::env::var("ACUMEN_FOLIO_FONT_DIR") {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut files: Vec<String> = entries
                .flatten()
                .map(|e| e.path().to_string_lossy().into_owned())
                .filter(|p| {
                    let l = p.to_ascii_lowercase();
                    l.ends_with(".ttf") || l.ends_with(".ttc") || l.ends_with(".otf")
                })
                .collect();
            files.sort();
            out.extend(files);
        }
    }
    let candidates = [
        // Android / Termux
        "/system/fonts/NotoSansCJK-Regular.ttc",
        "/system/fonts/NotoSerifCJK-Regular.ttc",
        "/system/fonts/NotoColorEmoji.ttf",
        "/system/fonts/NotoSansCJK-Bold.ttc",
        "/data/data/com.termux/files/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        "/data/data/com.termux/files/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
        "/data/data/com.termux/files/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/data/data/com.termux/files/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        // Linux
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSerifCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSerifCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        // macOS
        "/System/Library/Fonts/PingFang.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/System/Library/Fonts/Supplemental/Songti.ttc",
        "/System/Library/Fonts/Apple Color Emoji.ttc",
        "/System/Library/Fonts/Menlo.ttc",
        // Windows
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/msyhbd.ttc",
        "C:/Windows/Fonts/simsun.ttc",
        "C:/Windows/Fonts/simhei.ttf",
        "C:/Windows/Fonts/consola.ttf",
        "C:/Windows/Fonts/seguisym.ttf",
    ];
    for c in candidates {
        out.push(c.to_string());
    }
    out
}

fn pick_family(db: &fontdb::Database, families: &[&str]) -> Option<fontdb::ID> {
    for fam in families {
        let mut best: Option<(u32, fontdb::ID)> = None;
        for face in db.faces() {
            let hit = face
                .families
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(fam))
                || (fam.eq_ignore_ascii_case("sans-serif")
                    && face.families.iter().any(|(n, _)| n == "sans-serif"))
                || (fam.eq_ignore_ascii_case("serif")
                    && face.families.iter().any(|(n, _)| n == "serif"))
                || (fam.eq_ignore_ascii_case("monospace")
                    && face.families.iter().any(|(n, _)| n == "monospace"));
            if hit {
                // 同一家族有多个字重面时选 Regular（最接近 400）
                let dist = (face.weight.0 as i32 - 400).unsigned_abs();
                if best.as_ref().map(|(d, _)| dist < *d).unwrap_or(true) {
                    best = Some((dist, face.id));
                }
            }
        }
        if let Some((_, id)) = best {
            return Some(id);
        }
    }
    None
}

impl FontBook {
    fn load_db(db: fontdb::Database) -> Result<Self, String> {
        let sans = pick_family(&db, SANS_FAMILIES).ok_or("no sans font found")?;
        let serif = pick_family(&db, SERIF_FAMILIES).unwrap_or(sans);
        let mono = pick_family(&db, MONO_FAMILIES).unwrap_or(sans);
        let emoji = pick_family(&db, EMOJI_FAMILIES);
        let mut faces: Vec<Face> = Vec::new();
        let mut push_face = |id: fontdb::ID| -> Result<u8, String> {
            let (upem, ascent, descent, wght, emoji_face) = db
                .with_face_data(id, |data, fi| {
                    let font = skrifa::FontRef::from_index(data, fi).ok()?;
                    let m = font.metrics(
                        skrifa::instance::Size::new(1000.0),
                        skrifa::instance::LocationRef::default(),
                    );
                    let mut wght = None;
                    for a in font.axes().iter() {
                        if a.tag() == skrifa::Tag::new(b"wght") {
                            wght = Some((a.min_value(), a.default_value(), a.max_value()));
                        }
                    }
                    // 简化：度量以 1000 upem 为基准换算成比例
                    let upem = m.units_per_em.max(1) as f32;
                    let asc = m.ascent / upem;
                    let desc = m.descent / upem;
                    // 标记 emoji 字体：含彩色字形表
                    let is_emoji = font.charmap().map('😀').is_some()
                        || font.charmap().map('\u{1F680}').is_some();
                    Some((upem, asc, desc, wght, is_emoji))
                })
                .flatten()
                .ok_or("font unreadable")?;
            faces.push(Face {
                id,
                upem,
                ascent: ascent.max(0.5),
                descent: (-descent).abs().max(0.05),
                wght,
                emoji: emoji_face,
            });
            Ok((faces.len() - 1) as u8)
        };
        let sans_i = push_face(sans)?;
        let serif_i = if serif == sans { sans_i } else { push_face(serif)? };
        let mono_i = if mono == sans || mono == serif {
            sans_i
        } else {
            push_face(mono)?
        };
        let emoji_i = match emoji {
            Some(id) => {
                if id == sans || id == serif || id == mono {
                    Some(sans_i)
                } else {
                    Some(push_face(id)?)
                }
            }
            None => None,
        };
        // 若 emoji 字体实际上被当成 sans/serif/mono（极端环境），仍建立索引
        for (i, f) in faces.iter().enumerate() {
            if f.emoji && emoji_i.is_none() {
                let _ = i;
            }
        }
        Ok(Self {
            db,
            faces,
            sans: sans_i,
            serif: serif_i,
            mono: mono_i,
            emoji: emoji_i,
            char_cache: Mutex::new(HashMap::new()),
            emoji_db: OnceLock::new(),
        })
    }

    pub fn sans(&self) -> u8 {
        self.sans
    }
    pub fn serif(&self) -> u8 {
        self.serif
    }
    pub fn mono(&self) -> u8 {
        self.mono
    }
    pub fn emoji(&self) -> Option<u8> {
        self.emoji
    }

    pub fn primary(&self, role: Role) -> u8 {
        match role {
            Role::Sans => self.sans,
            Role::Serif => self.serif,
            Role::Mono => self.mono,
        }
    }

    pub fn ascent_ratio(&self, font: u8) -> f32 {
        self.faces.get(font as usize).map(|f| f.ascent).unwrap_or(0.88)
    }
    pub fn descent_ratio(&self, font: u8) -> f32 {
        self.faces.get(font as usize).map(|f| f.descent).unwrap_or(0.12)
    }

    /// 字符在该字体槽中的字形（None = 字体不含该字符）。
    pub fn glyph_for(&self, font: u8, ch: char) -> Option<u16> {
        if let Ok(cache) = self.char_cache.lock() {
            if let Some(&g) = cache.get(&(font, ch)) {
                return if g == u16::MAX { None } else { Some(g) };
            }
        }
        let face = self.faces.get(font as usize)?;
        let gid = self
            .db
            .with_face_data(face.id, |data, fi| {
                let f = skrifa::FontRef::from_index(data, fi).ok()?;
                f.charmap().map(ch).map(|g| g.to_u32() as u16)
            })
            .flatten();
        if let Ok(mut cache) = self.char_cache.lock() {
            if cache.len() < 200_000 {
                cache.insert((font, ch), gid.unwrap_or(u16::MAX));
            }
        }
        gid
    }

    fn supports(&self, font: u8, ch: char) -> bool {
        self.glyph_for(font, ch).is_some()
    }

    /// 为单个字符选择字体槽：role 字体 → 其余角色 → emoji。
    fn font_for_char(&self, role: Role, ch: char, emoji_preferred: bool) -> u8 {
        let primary = self.primary(role);
        if emoji_preferred {
            if let Some(e) = self.emoji {
                if self.supports(e, ch) {
                    return e;
                }
            }
        }
        if self.supports(primary, ch) {
            return primary;
        }
        for cand in [self.sans, self.serif, self.mono] {
            if self.supports(cand, ch) {
                return cand;
            }
        }
        if let Some(e) = self.emoji {
            if self.supports(e, ch) {
                return e;
            }
        }
        primary
    }

    /// 该字体槽在给定字号下的字形度量（逻辑 px）。
    pub fn effective_weight(&self, font: u8, weight: u16) -> f32 {
        match self.faces.get(font as usize).and_then(|f| f.wght) {
            Some((min, _, max)) => (weight as f32).clamp(min, max),
            None => 400.0,
        }
    }
}

fn env_font_sets() -> Vec<Vec<String>> {
    // 主集合：显式路径 + Android/Termux/Linux 常用字体；不足时退化到系统扫描。
    let all = curated_font_files();
    vec![all]
}

pub fn fonts() -> Result<&'static FontBook, String> {
    static BOOK: OnceLock<Result<FontBook, String>> = OnceLock::new();
    BOOK.get_or_init(|| {
        let mut last_err = String::from("no fonts loaded");
        for set in env_font_sets() {
            let mut db = fontdb::Database::new();
            let mut loaded = 0usize;
            for path in &set {
                if std::path::Path::new(path).is_file() && db.load_font_file(path).is_ok() {
                    loaded += 1;
                }
            }
            if loaded == 0 {
                continue;
            }
            let has_sans = pick_family(&db, SANS_FAMILIES).is_some();
            let has_serif = pick_family(&db, SERIF_FAMILIES).is_some();
            let has_mono = pick_family(&db, MONO_FAMILIES).is_some();
            if !(has_sans && has_serif && has_mono) {
                let _ = db.load_system_fonts();
            }
            match FontBook::load_db(db) {
                Ok(book) => return Ok(book),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    })
    .as_ref()
    .map_err(|e| e.clone())
}

// ---------------------------------------------------------------------------
// 断行分类（CJK 禁则）
// ---------------------------------------------------------------------------

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x2FFF | 0x3000..=0x303F | 0x3040..=0x30FF | 0x3100..=0x312F |
        0x31A0..=0x31BF | 0x31F0..=0x31FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF |
        0xA000..=0xA4CF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F |
        0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x20000..=0x3FFFD)
}

fn is_no_line_start(c: char) -> bool {
    matches!(c,
        '，' | '。' | '、' | '；' | '：' | '？' | '！' | '）' | '］' | '｝' | '〉' | '》' | '」'
        | '』' | '】' | '〕' | '〗' | '〙' | '〛' | '…' | '—' | '～' | '·' | '”' | '’' | '‰'
        | '℃' | '・' | 'ー' | 'ゝ' | 'ゞ' | 'ヽ' | 'ヾ' | ',' | '.' | ';' | ':' | '?' | '!'
        | ')' | ']' | '}' | '%' | '›')
}

fn is_no_line_end(c: char) -> bool {
    matches!(c,
        '（' | '［' | '｛' | '〈' | '《' | '「' | '『' | '【' | '〔' | '〖' | '〘' | '〚' | '“'
        | '‘' | '(' | '[' | '{' | '¥' | '$' | '£' | '€')
}

fn is_emoji_base(c: char) -> bool {
    let u = c as u32;
    if (0x1F000..=0x1FAFF).contains(&u) || (0x1F1E6..=0x1F1FF).contains(&u) {
        return true;
    }
    matches!(u,
        0x231A | 0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD | 0x25FE |
        0x2614 | 0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA | 0x26AB |
        0x26BD | 0x26BE | 0x26C4 | 0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2 | 0x26F3 |
        0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A | 0x270B | 0x2728 | 0x274C | 0x274E |
        0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B | 0x2B1C |
        0x2B50 | 0x2B55)
}

fn is_emoji_modifier(c: char) -> bool {
    let u = c as u32;
    u == 0xFE0F || u == 0xFE0E || u == 0x200D || (0x1F3FB..=0x1F3FF).contains(&u) || u == 0x20E3
}

// ---------------------------------------------------------------------------
// 塑形
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Cluster {
    span: usize,
    adv: f32,
    font: u8,
    emoji: bool,
    glyphs: Vec<(u16, f32, f32, f32)>, // gid, dx, dy, adv (logical px)
    ch_first: char,
    ch_last: char,
    text: String,
    is_space: bool,
    code: bool,
    /// 段首/段尾的代码芯片内边距虚拟宽度
    pad_before: f32,
    pad_after: f32,
}

thread_local! {
    static SHAPERS: RefCell<HashMap<u8, Rc<harfrust::ShaperData>>> = RefCell::new(HashMap::new());
}

fn shape_run(
    book: &FontBook,
    font: u8,
    weight: u16,
    size: f32,
    _span: usize,
    text: &str,
    seg_start: usize,
    seg_end: usize,
) -> Vec<(usize, usize, f32, Vec<(u16, f32, f32, f32)>)> {
    // 返回 (start, end, total_adv, glyphs)
    let face = &book.faces[font as usize];
    let wght = book.effective_weight(font, weight);
    let slice = &text[seg_start..seg_end];
    if slice.is_empty() {
        return Vec::new();
    }
    let raw = book.db.with_face_data(face.id, |data, fi| {
        use harfrust::{ShapeOptions, ShaperInstance, Tag, UnicodeBuffer, Variation};
        let hr_font = harfrust::FontRef::from_index(data, fi).ok()?;
        let sd: Rc<harfrust::ShaperData> = SHAPERS.with(|c| {
            let mut map = c.borrow_mut();
            if let Some(sd) = map.get(&font) {
                return sd.clone();
            }
            let sd = Rc::new(harfrust::ShaperData::new(&hr_font));
            map.insert(font, sd.clone());
            sd
        });
        let instance_data = (face.wght.is_some()).then(|| {
            let vars = [Variation {
                tag: Tag::from_be_bytes(*b"wght"),
                value: wght,
            }];
            ShaperInstance::from_variations(&hr_font, &vars)
        });
        let shaper = sd
            .shaper(&hr_font)
            .instance(instance_data.as_ref())
            .build();
        let mut buf = UnicodeBuffer::new();
        buf.push_str(slice);
        buf.guess_segment_properties();
        let out = shaper.shape(buf, ShapeOptions::new());
        let infos = out.glyph_infos();
        let pos = out.glyph_positions();
        let mut rows: Vec<(u32, u16, i32, i32, i32)> = Vec::with_capacity(out.len());
        for i in 0..out.len() {
            rows.push((
                infos[i].cluster,
                infos[i].glyph_id as u16,
                pos[i].x_advance,
                pos[i].x_offset,
                pos[i].y_offset,
            ));
        }
        Some(rows)
    }).flatten();
    let Some(rows) = raw else {
        return Vec::new();
    };
    let scale = size / face.upem;
    let mut out: Vec<(usize, usize, f32, Vec<(u16, f32, f32, f32)>)> = Vec::new();
    let mut i = 0usize;
    while i < rows.len() {
        let cluster_off = rows[i].0 as usize;
        let start = seg_start + cluster_off;
        // 同一 cluster 可能有多个字形（分解/连字）
        let mut glyphs: Vec<(u16, f32, f32, f32)> = Vec::new();
        let mut adv_sum = 0f32;
        let mut j = i;
        let mut cluster_next = slice.len();
        while j < rows.len() && rows[j].0 as usize == cluster_off {
            let (_, gid, xa, xo, yo) = rows[j];
            glyphs.push((
                gid,
                xo as f32 * scale,
                -yo as f32 * scale,
                xa as f32 * scale,
            ));
            adv_sum += xa as f32 * scale;
            j += 1;
        }
        if j < rows.len() {
            cluster_next = rows[j].0 as usize;
        }
        let end = seg_start + cluster_next;
        out.push((start, end, adv_sum, glyphs));
        i = j;
    }
    out
}

/// 把一个 span 的文本（不含换行）拆成 cluster 列表。
fn shape_span(
    book: &FontBook,
    span_idx: usize,
    role: Role,
    weight: u16,
    size: f32,
    letter_spacing: f32,
    code: bool,
    text: &str,
) -> Vec<Cluster> {
    // 1) 按字符选字体（emoji 优先、缺字回退）
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut runs: Vec<(u8, usize, usize, bool)> = Vec::new(); // font, byte start, byte end, emoji
    let mut k = 0usize;
    while k < chars.len() {
        let (byte, ch) = chars[k];
        let next_is_vs16 = chars.get(k + 1).map(|(_, c)| *c == '\u{FE0F}').unwrap_or(false);
        let emoji_pref = is_emoji_base(ch)
            && (book.emoji.is_some())
            && (next_is_vs16 || !book.supports(book.primary(role), ch) || is_emoji_default(ch));
        let font = book.font_for_char(role, ch, emoji_pref);
        let is_emoji_font = Some(font) == book.emoji && book.faces[font as usize].emoji;
        // 把后续 emoji 修饰符（VS16/ZWJ/肤色/组合键）并入同一 emoji run
        let mut end_idx = k + 1;
        if is_emoji_font {
            while end_idx < chars.len() && is_emoji_modifier(chars[end_idx].1) {
                end_idx += 1;
                // ZWJ 连接的下一字符
                if end_idx < chars.len()
                    && (0x1F000..=0x1FAFF).contains(&(chars[end_idx].1 as u32))
                {
                    end_idx += 1;
                } else if end_idx < chars.len()
                    && is_emoji_base(chars[end_idx].1)
                    && (chars[end_idx].1 as u32) >= 0x1F000
                {
                    end_idx += 1;
                }
            }
        }
        let run_start = byte;
        let run_end = if end_idx < chars.len() {
            chars[end_idx].0
        } else {
            text.len()
        };
        if let Some(last) = runs.last_mut() {
            if last.0 == font && last.3 == is_emoji_font && last.2 == run_start {
                last.2 = run_end;
                k = end_idx;
                continue;
            }
        }
        runs.push((font, run_start, run_end, is_emoji_font));
        k = end_idx;
    }

    // 2) 每个 run 塑形并拆 cluster
    let mut clusters: Vec<Cluster> = Vec::new();
    for (font, rs, re, is_emoji_font) in runs {
        let seg = &text[rs..re];
        if is_emoji_font {
            // emoji run：按 emoji 序列（ZWJ 连接的整体）拆簇
            let mut starts: Vec<usize> = Vec::new();
            for (b, ch) in seg.char_indices() {
                if b == 0 {
                    starts.push(0);
                    continue;
                }
                let prev = seg[..b].chars().next_back().unwrap_or(' ');
                if is_emoji_modifier(ch) || is_emoji_modifier(prev) || prev == '\u{200D}' {
                    continue;
                }
                starts.push(b);
            }
            if starts.is_empty() {
                starts.push(0);
            }
            // 用塑形结果拿 advance
            let shaped = shape_run(book, font, weight, size, span_idx, text, rs, re);
            for idx in 0..starts.len() {
                let s = rs + starts[idx];
                let e = if idx + 1 < starts.len() {
                    rs + starts[idx + 1]
                } else {
                    re
                };
                let text_slice = &text[s..e];
                // 找到覆盖 s 的塑形 advance；若缺失用 size 估
                let adv = shaped
                    .iter()
                    .find(|(cs, _, _, _)| *cs == s)
                    .map(|(_, _, a, _)| *a)
                    .unwrap_or(size);
                let first = text_slice.chars().next().unwrap_or(' ');
                let last = text_slice.chars().next_back().unwrap_or(first);
                clusters.push(Cluster {
                    span: span_idx,
                    adv,
                    font,
                    emoji: true,
                    glyphs: Vec::new(),
                    ch_first: first,
                    ch_last: last,
                    text: text_slice.to_string(),
                    is_space: false,
                    code,
                    pad_before: 0.0,
                    pad_after: 0.0,
                });
            }
            continue;
        }
        let shaped = shape_run(book, font, weight, size, span_idx, text, rs, re);
        for (start, end, adv, glyphs) in shaped {
            let sub = &text[start..end.min(text.len())];
            let first = sub.chars().next().unwrap_or(' ');
            let last = sub.chars().next_back().unwrap_or(first);
            let is_space = sub.chars().all(|c| c == ' ' || c == '\t');
            clusters.push(Cluster {
                span: span_idx,
                adv,
                font,
                emoji: false,
                glyphs,
                ch_first: first,
                ch_last: last,
                text: sub.to_string(),
                is_space,
                code,
                pad_before: 0.0,
                pad_after: 0.0,
            });
        }
    }
    // 3) 字距与代码内边距
    let n = clusters.len();
    for (i, c) in clusters.iter_mut().enumerate() {
        if letter_spacing != 0.0 && i + 1 < n {
            c.adv += letter_spacing;
        }
    }
    if code && !clusters.is_empty() {
        clusters[0].pad_before = 4.0;
        clusters.last_mut().unwrap().pad_after = 4.0;
    }
    clusters
}

fn is_emoji_default(c: char) -> bool {
    let u = c as u32;
    (0x1F000..=0x1FAFF).contains(&u)
        || matches!(u, 0x2705 | 0x274C | 0x2728 | 0x26A1 | 0x2B50 | 0x2B55)
}

// ---------------------------------------------------------------------------
// 断行与排版
// ---------------------------------------------------------------------------

fn can_break(prev: &Cluster, cur: &Cluster) -> bool {
    let p = prev.ch_last;
    let c = cur.ch_first;
    if prev.is_space {
        return !cur.is_space;
    }
    if cur.is_space {
        return false;
    }
    if prev.emoji || cur.emoji {
        // emoji 序列之间允许断行
        return true;
    }
    if is_no_line_start(c) {
        return false;
    }
    if is_no_line_end(p) {
        return false;
    }
    if prev.code != cur.code {
        // 代码与正文交界处允许断行（芯片自带内边距）
        return true;
    }
    let pc = is_cjk(p);
    let cc = is_cjk(c);
    if pc && cc {
        return true;
    }
    if pc != cc {
        // 中西文混排允许在边界断行
        return true;
    }
    if matches!(p, '-' | '—' | '–' | '·' | '→') {
        return true;
    }
    false
}

/// 把一段文本（多 span）排成行。返回相对于段落原点的行（含对齐）。
pub fn layout_rich(
    book: &FontBook,
    spans: &[StyledSpan],
    max_width: f32,
    line_height: f32,
    align: Align,
) -> Vec<Line> {
    layout_rich_opt(book, spans, max_width, line_height, align, false)
}

/// 带选项的行排版：`preserve_spaces = true` 用于代码块（保留缩进与连续空格）。
pub fn layout_rich_opt(
    book: &FontBook,
    spans: &[StyledSpan],
    max_width: f32,
    line_height: f32,
    align: Align,
    preserve_spaces: bool,
) -> Vec<Line> {
    let max_width = max_width.max(1.0);

    // 1) 收集全部 cluster（保留硬换行）
    enum Item {
        Cluster(Cluster),
        HardBreak,
    }
    let mut items: Vec<Item> = Vec::new();
    for (si, sp) in spans.iter().enumerate() {
        let role = if sp.code { Role::Mono } else { sp.role };
        let size = if sp.code {
            sp.size * super::tokens::fs::CODE_SCALE
        } else {
            sp.size
        };
        let weight = if sp.code && sp.weight < 700 {
            700
        } else {
            sp.weight
        };
        let mut first_seg = true;
        for seg in sp.text.split('\n') {
            if !first_seg {
                items.push(Item::HardBreak);
            }
            first_seg = false;
            if seg.is_empty() {
                continue;
            }
            let mut cls = shape_span(
                book,
                si,
                role,
                weight,
                size,
                sp.letter_spacing,
                sp.code,
                seg,
            );
            // 连续空白折叠（代码块保留）
            if !preserve_spaces {
                let mut prev_space = false;
                cls.retain(|c| {
                    if c.is_space && !c.code {
                        if prev_space {
                            return false;
                        }
                        prev_space = true;
                        true
                    } else {
                        prev_space = false;
                        true
                    }
                });
            }
            for c in cls {
                items.push(Item::Cluster(c));
            }
        }
    }

    // 2) 切分为不可断片段（Segment）
    struct Seg {
        atoms: Vec<Cluster>,
        hard_after: bool,
    }
    let mut segs: Vec<Seg> = Vec::new();
    let mut cur: Vec<Cluster> = Vec::new();
    let mut prev_ctx: Option<Cluster> = None;
    for it in items {
        match it {
            Item::HardBreak => {
                segs.push(Seg {
                    atoms: std::mem::take(&mut cur),
                    hard_after: true,
                });
                prev_ctx = None;
            }
            Item::Cluster(c) => {
                if let Some(prev) = &prev_ctx {
                    if can_break(prev, &c) && !cur.is_empty() {
                        segs.push(Seg {
                            atoms: std::mem::take(&mut cur),
                            hard_after: false,
                        });
                    }
                }
                // 记录前一个非空格的上下文用于判断
                let ctx = c.clone();
                cur.push(c);
                prev_ctx = Some(ctx);
            }
        }
    }
    if !cur.is_empty() || segs.is_empty() {
        segs.push(Seg {
            atoms: cur,
            hard_after: true,
        });
    }

    // 3) 贪心成行
    struct RawLine {
        atoms: Vec<Cluster>,
    }
    let mut lines: Vec<RawLine> = Vec::new();
    let mut line: Vec<Cluster> = Vec::new();
    let mut line_w = 0f32;

    let measure_visible = |atoms: &[Cluster]| -> f32 {
        let mut end = atoms.len();
        while end > 0 && atoms[end - 1].is_space {
            end -= 1;
        }
        atoms[..end]
            .iter()
            .map(|c| c.adv + c.pad_before + c.pad_after)
            .sum()
    };

    let seg_width = |atoms: &[Cluster]| -> f32 {
        // 可见宽度（去掉尾部空格）+ 尾部空格（供行内排版用）
        measure_visible(atoms)
    };

    for seg in segs {
        if seg.atoms.is_empty() {
            if seg.hard_after {
                lines.push(RawLine {
                    atoms: std::mem::take(&mut line),
                });
                line_w = 0.0;
            }
            continue;
        }
        // 可见宽度（去掉段尾空格，用于断行判断）与总宽度（含段尾空格，用于行宽累计）。
        // 段尾空格在下一段并入同一行后会变成行内空格，必须计入行宽，否则行会悄悄超栏。
        let w = seg_width(&seg.atoms);
        let w_total: f32 = seg
            .atoms
            .iter()
            .map(|c| c.adv + c.pad_before + c.pad_after)
            .sum();
        if !line.is_empty() && line_w + w > max_width + 0.01 {
            lines.push(RawLine {
                atoms: std::mem::take(&mut line),
            });
            line_w = 0.0;
        }
        if w <= max_width + 0.01 {
            line_w += w_total;
            line.extend(seg.atoms);
        } else {
            // 超长不可断片段：逐字强制断行
            for c in seg.atoms {
                let cw = c.adv + c.pad_before + c.pad_after;
                let visual = if c.is_space { 0.0 } else { cw };
                if !line.is_empty() && line_w + visual > max_width + 0.01 {
                    lines.push(RawLine {
                        atoms: std::mem::take(&mut line),
                    });
                    line_w = 0.0;
                }
                line_w += cw;
                line.push(c);
            }
        }
        if seg.hard_after {
            lines.push(RawLine {
                atoms: std::mem::take(&mut line),
            });
            line_w = 0.0;
        }
    }
    if !line.is_empty() {
        lines.push(RawLine { atoms: line });
    }
    if lines.is_empty() {
        lines.push(RawLine { atoms: Vec::new() });
    }

    // 4) 行内定位与行盒
    let mut out: Vec<Line> = Vec::with_capacity(lines.len());
    let mut y = 0f32;
    for rl in lines {
        let mut atoms = rl.atoms;
        while atoms.last().map(|c| c.is_space).unwrap_or(false) {
            atoms.pop();
        }
        let mut x = 0f32;
        let mut items_out: Vec<LineItem> = Vec::new();
        let mut ascent = 0f32;
        let mut descent = 0f32;
        let mut idx = 0usize;
        while idx < atoms.len() {
            let a = &atoms[idx];
            let spx = spans.get(a.span);
            let sp = spx.expect("span index");
            let role = if a.code { Role::Mono } else { sp.role };
            let size = if a.code {
                sp.size * super::tokens::fs::CODE_SCALE
            } else {
                sp.size
            };
            // 连续同 span 且同代码属性的 cluster 合并为一个文本项
            let mut end = idx + 1;
            while end < atoms.len()
                && atoms[end].span == a.span
                && atoms[end].code == a.code
            {
                end += 1;
            }
            // 若中间有空格，空格也以相同样式排（保持词间距）
            let seg_atoms = &atoms[idx..end];
            // item.x = 片段（含代码芯片内边距）左边界；字形从 x + pad_before 开始
            let start_x = x;
            let mut glyph_x = x + a.pad_before;
            let mut glyphs: Vec<LaidGlyph> = Vec::new();
            let mut a_ascent = 0f32;
            let mut a_descent = 0f32;
            let mut item_text = String::new();
            for (k, c) in seg_atoms.iter().enumerate() {
                item_text.push_str(&c.text);
                let font_ascent = size * book.ascent_ratio(if c.emoji { book.emoji.unwrap_or(c.font) } else { c.font });
                let font_descent = size * book.descent_ratio(if c.emoji { book.emoji.unwrap_or(c.font) } else { c.font });
                a_ascent = a_ascent.max(font_ascent);
                a_descent = a_descent.max(font_descent);
                if c.emoji {
                    glyphs.push(LaidGlyph {
                        dx: glyph_x - start_x,
                        dy: 0.0,
                        font: c.font,
                        gid: 0,
                        emoji: Some(c.text.clone()),
                    });
                    glyph_x += c.adv;
                } else {
                    for (gid, gdx, gdy, _gadv) in &c.glyphs {
                        glyphs.push(LaidGlyph {
                            dx: glyph_x - start_x + gdx,
                            dy: *gdy,
                            font: c.font,
                            gid: *gid,
                            emoji: None,
                        });
                    }
                    glyph_x += c.adv;
                }
                let _ = k;
            }
            let pad_after = seg_atoms.last().map(|c| c.pad_after).unwrap_or(0.0);
            let width = glyph_x - start_x + pad_after;
            let kind = if a.code {
                ItemKind::Code {
                    bg: sp.color.with_a(0), // 占位：渲染层用主题色覆盖
                    border: sp.color.with_a(0),
                }
            } else {
                ItemKind::Text
            };
            ascent = ascent.max(a_ascent);
            descent = descent.max(a_descent);
            items_out.push(LineItem {
                x: start_x,
                width,
                kind,
                color: sp.color,
                size,
                role,
                weight: if a.code && sp.weight < 700 { 700 } else { sp.weight },
                underline: sp.underline,
                strike: sp.strike,
                glyphs,
                text: item_text,
            });
            x = glyph_x + pad_after;
            idx = end;
        }
        if ascent == 0.0 {
            ascent = 0.86 * 14.0;
            descent = 0.24 * 14.0;
        }
        let leading = line_height - (ascent + descent);
        let baseline_off = (leading / 2.0 + ascent).max(ascent * 0.86);
        let width = x;
        let x_off = match align {
            Align::Left => 0.0,
            Align::Center => ((max_width - width) / 2.0).max(0.0),
            Align::Right => (max_width - width).max(0.0),
        };
        for it in items_out.iter_mut() {
            it.x += x_off;
        }
        out.push(Line {
            y,
            height: line_height,
            baseline: y + baseline_off,
            x_off,
            width,
            items: items_out,
        });
        y += line_height;
    }
    out
}

/// 测量单行文本宽度（不换行）。
pub fn measure_line(
    book: &FontBook,
    role: Role,
    weight: u16,
    size: f32,
    letter_spacing: f32,
    text: &str,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let mut w = 0f32;
    for (i, seg) in text.split('\n').enumerate() {
        let cls = shape_span(book, 0, role, weight, size, letter_spacing, false, seg);
        let seg_w: f32 = cls.iter().map(|c| c.adv).sum();
        if i == 0 || seg_w > w {
            w = seg_w;
        }
    }
    w
}

/// 按最大宽度截断单行文本并在末尾加省略号。
pub fn truncate_line(
    book: &FontBook,
    role: Role,
    weight: u16,
    size: f32,
    letter_spacing: f32,
    text: &str,
    max_width: f32,
) -> String {
    if measure_line(book, role, weight, size, letter_spacing, text) <= max_width {
        return text.to_string();
    }
    let ell = "…";
    let ell_w = measure_line(book, role, weight, size, letter_spacing, ell);
    let mut out = String::new();
    let mut w = 0f32;
    for ch in text.chars() {
        let mut probe = String::with_capacity(8);
        probe.push(ch);
        let cw = measure_line(book, role, weight, size, letter_spacing, &probe);
        if w + cw + ell_w > max_width {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push_str(ell);
    out
}

// ---------------------------------------------------------------------------
// 字形光栅缓存
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct RasterGlyph {
    pub w: u16,
    pub h: u16,
    pub left: i16,
    pub top: i16,
    pub cov: Vec<u8>,
}

static GLYPH_CACHE: OnceLock<Mutex<HashMap<u64, std::sync::Arc<RasterGlyph>>>> = OnceLock::new();

fn glyph_cache() -> &'static Mutex<HashMap<u64, std::sync::Arc<RasterGlyph>>> {
    GLYPH_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct PathPen {
    pb: tiny_skia::PathBuilder,
    open: bool,
}

impl skrifa::outline::OutlinePen for PathPen {
    // 字体轮廓为 y 向上，光栅画布为 y 向下：在此翻转一次。
    fn move_to(&mut self, x: f32, y: f32) {
        if self.open {
            self.pb.close();
        }
        self.pb.move_to(x, -y);
        self.open = true;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(x, -y);
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.pb.quad_to(cx0, -cy0, x, -y);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.pb.cubic_to(cx0, -cy0, cx1, -cy1, x, -y);
    }
    fn close(&mut self) {
        self.pb.close();
        self.open = false;
    }
}

/// 取（或光栅化）字形覆盖率位图。`ppem_q` = 设备像素字号 × 4 取整；`phase_q` = 亚像素相位 0..4。
pub fn raster_glyph(
    book: &FontBook,
    font: u8,
    gid: u16,
    ppem_q: u32,
    phase_q: u8,
    weight: u16,
) -> Option<std::sync::Arc<RasterGlyph>> {
    let key = ((font as u64) << 56)
        | ((gid as u64) << 40)
        | ((ppem_q as u64 & 0xffff) << 16)
        | ((weight.min(1000) as u64) << 5)
        | (phase_q as u64 & 0x7);
    if let Ok(cache) = glyph_cache().lock() {
        if let Some(g) = cache.get(&key) {
            return Some(g.clone());
        }
    }
    let face = book.faces.get(font as usize)?;
    let ppem = ppem_q as f32 / 4.0;
    let wght = book.effective_weight(font, weight);
    let phase = phase_q as f32 / 4.0;
    let raster = book
        .db
        .with_face_data(face.id, |data, fi| {
            use skrifa::MetadataProvider;
            let f = skrifa::FontRef::from_index(data, fi).ok()?;
            let loc = f.axes().location(&[("wght", wght)]);
            let outlines = f.outline_glyphs();
            let Some(glyph) = outlines.get(skrifa::GlyphId::new(gid as u32)) else {
                // 空白字形（空格 / 零宽）没有轮廓：返回空位图而不是报缺失
                return Some(RasterGlyph {
                    w: 0,
                    h: 0,
                    left: 0,
                    top: 0,
                    cov: Vec::new(),
                });
            };
            let mut pen = PathPen {
                pb: tiny_skia::PathBuilder::new(),
                open: false,
            };
            let settings = skrifa::outline::DrawSettings::unhinted(
                skrifa::instance::Size::new(ppem),
                &loc,
            );
            glyph.draw(settings, &mut pen).ok()?;
            if pen.open {
                pen.pb.close();
            }
            let path = pen.pb.finish()?;
            let bounds = path.bounds();
            if !bounds.width().is_finite() || !bounds.height().is_finite() {
                return Some(RasterGlyph {
                    w: 0,
                    h: 0,
                    left: 0,
                    top: 0,
                    cov: Vec::new(),
                });
            }
            let x0 = bounds.left().floor() as i32 - 1;
            let y0 = bounds.top().floor() as i32 - 1;
            let x1 = bounds.right().ceil() as i32 + 1;
            let y1 = bounds.bottom().ceil() as i32 + 1;
            let w = (x1 - x0).clamp(0, 1024) as u32;
            let h = (y1 - y0).clamp(0, 1024) as u32;
            if w == 0 || h == 0 {
                return Some(RasterGlyph {
                    w: 0,
                    h: 0,
                    left: 0,
                    top: 0,
                    cov: Vec::new(),
                });
            }
            let mut pm = tiny_skia::Pixmap::new(w, h)?;
            let paint = tiny_skia::Paint {
                shader: tiny_skia::Shader::SolidColor(tiny_skia::Color::WHITE),
                anti_alias: true,
                ..Default::default()
            };
            let ts = tiny_skia::Transform::from_translate(-x0 as f32 - phase, -y0 as f32);
            pm.fill_path(&path, &paint, tiny_skia::FillRule::Winding, ts, None);
            let mut cov = vec![0u8; (w * h) as usize];
            let px = pm.data();
            for (i, c) in cov.iter_mut().enumerate() {
                *c = px[i * 4 + 3];
            }
            Some(RasterGlyph {
                w: w as u16,
                h: h as u16,
                left: x0 as i16,
                top: y0 as i16,
                cov,
            })
        })
        .flatten()?;
    let rc = std::sync::Arc::new(raster);
    if let Ok(mut cache) = glyph_cache().lock() {
        if cache.len() > 60_000 {
            cache.clear();
        }
        cache.insert(key, rc.clone());
    }
    Some(rc)
}

// ---------------------------------------------------------------------------
// 彩色 emoji 位图缓存（resvg + COLR/CPAL 字体，首次渲染后常驻）
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct EmojiBitmap {
    pub w: u32,
    pub h: u32,
    /// 相对笔位原点的左上偏移（设备 px）
    pub left: i32,
    pub top: i32,
    /// 预乘 RGBA
    pub rgba: Vec<u8>,
}

static EMOJI_CACHE: OnceLock<Mutex<HashMap<(String, u32), std::sync::Arc<EmojiBitmap>>>> =
    OnceLock::new();

fn emoji_cache() -> &'static Mutex<HashMap<(String, u32), std::sync::Arc<EmojiBitmap>>> {
    EMOJI_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn emoji_bitmap(
    book: &FontBook,
    text: &str,
    px_q: u32,
) -> Option<std::sync::Arc<EmojiBitmap>> {
    let key = (text.to_string(), px_q);
    if let Ok(c) = emoji_cache().lock() {
        if let Some(b) = c.get(&key) {
            return Some(b.clone());
        }
    }
    let emoji_font = book.emoji?;
    let db = book
        .emoji_db
        .get_or_init(|| {
            let mut edb = fontdb::Database::new();
            // 重新加载仅 emoji 字体（慢路径只发生一次；数据由 fontdb 自持）
            let paths = curated_font_files();
            for p in paths {
                let lower = p.to_ascii_lowercase();
                if lower.contains("emoji") && std::path::Path::new(&p).is_file() {
                    let _ = edb.load_font_file(&p);
                }
            }
            if edb.faces().next().is_none() {
                let _ = edb.load_system_fonts();
            }
            std::sync::Arc::new(edb)
        })
        .clone();
    let _ = emoji_font;
    let px = (px_q as f32 / 4.0).max(4.0);
    let side = (px * 2.0).ceil().max(px + 8.0);
    let baseline = (px * 1.12).ceil();
    let escaped = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let family = "Noto Color Emoji";
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}" viewBox="0 0 {side} {side}"><text x="0" y="{baseline}" font-family="{family}" font-size="{px}">{escaped}</text></svg>"##
    );
    let opts = usvg::Options {
        fontdb: db,
        font_family: family.to_string(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &opts).ok()?;
    let mut pm = tiny_skia::Pixmap::new(side as u32, side as u32)?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pm.as_mut());
    let data = pm.data();
    let sw = side as i32;
    let mut min_x = sw;
    let mut min_y = sw;
    let mut max_x = -1i32;
    let mut max_y = -1i32;
    for y in 0..sw {
        for x in 0..sw {
            if data[((y * sw + x) * 4 + 3) as usize] > 6 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if max_x < min_x || max_y < min_y {
        return None;
    }
    let w = (max_x - min_x + 1) as u32;
    let h = (max_y - min_y + 1) as u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let s = (((min_y + y as i32) * sw + (min_x + x as i32)) * 4) as usize;
            let d = ((y * w + x) * 4) as usize;
            rgba[d..d + 4].copy_from_slice(&data[s..s + 4]);
        }
    }
    let bmp = std::sync::Arc::new(EmojiBitmap {
        w,
        h,
        left: min_x,
        top: min_y - baseline as i32,
        rgba,
    });
    if let Ok(mut c) = emoji_cache().lock() {
        if c.len() > 2048 {
            c.clear();
        }
        c.insert(key, bmp.clone());
    }
    Some(bmp)
}

/// 测试/工具：把 emoji 字体可用性暴露出来。
pub fn emoji_available(book: &FontBook) -> bool {
    book.emoji.is_some()
}
