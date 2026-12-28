//! 统计卡片渲染器：纯 HTML/CSS/SVG，零外部资源，2× Chromium 截图输出。
//!
//! 三套实测设计方向：Lumen 澄明（默认）/ 暖纸编辑 / 雾蓝精密。
//! 横条五列口径延续 V1 的「名次 → 头像 → 横条 → 数值 → 占比」与亮度归一色族：
//! 头像由调用方下载并缩成 data URI 后嵌入；无头像时回退同色首字徽章。

pub fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn fmt_num(n: i64) -> String {
    if n.abs() < 1_000 {
        return n.to_string();
    }
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out.chars().rev().collect()
}

/// V1 `format_percent`：四舍五入到整数，非零不足半点写 `<1%`，零或总量为零写 `0%`。
pub fn fmt_pct(part: i64, total: i64) -> String {
    if total <= 0 || part <= 0 {
        return "0%".into();
    }
    let rounded = (part as f64 * 100.0 / total as f64).round() as i64;
    if rounded == 0 {
        "<1%".into()
    } else {
        format!("{rounded}%")
    }
}

/// V1 `format_duration`：只写最大的两级，整的那一级不拖尾巴。
pub fn fmt_duration(secs: i64) -> String {
    let v = secs.max(0);
    let (d, h, m) = (v / 86400, v % 86400 / 3600, v % 3600 / 60);
    let tail = |n: i64, unit: &str| {
        if n == 0 {
            String::new()
        } else {
            format!("{n}{unit}")
        }
    };
    match v {
        0..60 => format!("{v}秒"),
        60..3_600 => format!("{m}分钟"),
        3_600..86_400 => format!("{h}小时{}", tail(m, "分钟")),
        _ => format!("{d}天{}", tail(h, "小时")),
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub paper: &'static str,
    pub surface: &'static str,
    pub ink: &'static str,
    pub sub: &'static str,
    pub line: &'static str,
    pub accent: &'static str,
    pub mint: &'static str,
    pub gold: &'static str,
    pub silver: &'static str,
    pub bronze: &'static str,
    pub track: &'static str,
    pub avatar_ring: &'static str,
    pub title_font: &'static str,
}

pub const THEMES: [Theme; 4] = [
    // V1 v1.167.0 原版暖白纸墨与横条榜几何，默认风格。
    Theme {
        name: "v167",
        paper: "#FCF9F5",
        surface: "#F0EDE8",
        ink: "#32302D",
        sub: "#605E5A",
        line: "#B3B0AC",
        accent: "#24389C",
        mint: "#006951",
        gold: "#8A640A",
        silver: "#687076",
        bronze: "#8C5834",
        track: "#EBE8E2",
        avatar_ring: "#B3B0AC",
        title_font: "'Noto Sans CJK SC','Noto Sans SC','PingFang SC',sans-serif",
    },
    Theme {
        name: "lumen",
        paper: "#F7F8FC",
        surface: "#FFFFFF",
        ink: "#171D31",
        sub: "#5B657C",
        line: "#E3E7F1",
        accent: "#5346C7",
        mint: "#0EA37A",
        gold: "#A6760B",
        silver: "#667083",
        bronze: "#9A5932",
        track: "#EDF0F8",
        avatar_ring: "#DCE1F0",
        title_font: "'Noto Sans CJK SC','Noto Sans SC','PingFang SC',sans-serif",
    },
    Theme {
        name: "parchment",
        paper: "#FFFEFA",
        surface: "#FFFFFF",
        ink: "#1F2A27",
        sub: "#4F5C57",
        line: "#E6E1D8",
        accent: "#1F6350",
        mint: "#2E8B6E",
        gold: "#8A640A",
        silver: "#687076",
        bronze: "#8C5834",
        track: "#EFECE5",
        avatar_ring: "#DEE5DF",
        title_font: "'Noto Serif CJK SC','Noto Sans CJK SC','Source Han Serif SC',serif",
    },
    Theme {
        name: "mist",
        paper: "#F2F6FA",
        surface: "#FFFFFF",
        ink: "#152737",
        sub: "#52687B",
        line: "#DCE6EF",
        accent: "#2563A6",
        mint: "#0C8C82",
        gold: "#9C6C09",
        silver: "#5E7182",
        bronze: "#8E5533",
        track: "#E8EFF6",
        avatar_ring: "#D5E2EE",
        title_font: "'Noto Sans CJK SC','Noto Sans SC',sans-serif",
    },
];

pub fn theme_of(style: &str) -> Theme {
    THEMES
        .iter()
        .copied()
        .find(|t| t.name == style)
        .unwrap_or(THEMES[0])
}

fn theme_css(theme: &Theme, css: &str) -> String {
    css.replace("{surface}", theme.surface)
        .replace("{line}", theme.line)
        .replace("{ink}", theme.ink)
        .replace("{sub}", theme.sub)
        .replace("{accent}", theme.accent)
        .replace("{mint}", theme.mint)
        .replace("{track}", theme.track)
        .replace("{ring}", theme.avatar_ring)
        .replace("{{", "{")
        .replace("}}", "}")
}

fn hex_to_rgb(hex: &str) -> [u8; 3] {
    let h = hex.trim_start_matches('#');
    if h.len() == 6
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        )
    {
        return [r, g, b];
    }
    [36, 56, 156]
}

fn rgb_to_hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn to_hsl(rgb: [u8; 3]) -> (f64, f64, f64) {
    let (r, g, b) = (
        rgb[0] as f64 / 255.0,
        rgb[1] as f64 / 255.0,
        rgb[2] as f64 / 255.0,
    );
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d.abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    ((h + 360.0) % 360.0, s, l)
}

fn from_hsl(h: f64, s: f64, l: f64) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let enc = |v: f64| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    [enc(r), enc(g), enc(b)]
}

fn relative_luminance(rgb: [u8; 3]) -> f64 {
    let lin = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (x, y) = (relative_luminance(a), relative_luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn ensure_contrast(fg: [u8; 3], bg: [u8; 3], min: f64) -> [u8; 3] {
    if contrast_ratio(fg, bg) >= min {
        return fg;
    }
    let dark = fg.map(|c| (c as f64 * 0.18).round() as u8);
    let light = fg.map(|c| (c as f64 * 0.35 + 165.0).round() as u8);
    if contrast_ratio(dark, bg) >= contrast_ratio(light, bg) {
        dark
    } else {
        light
    }
}

fn tone_luminance(tone: f64) -> f64 {
    let f = (tone + 16.0) / 116.0;
    if tone > 8.0 { f * f * f } else { tone / 903.3 }
}

fn at_luminance(h: f64, s: f64, target: f64) -> [u8; 3] {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if relative_luminance(from_hsl(h, s, mid)) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    from_hsl(h, s, (lo + hi) / 2.0)
}

fn at_tone(rgb: [u8; 3], tone: f64) -> [u8; 3] {
    let (h, s, _) = to_hsl(rgb);
    at_luminance(h, s, tone_luminance(tone))
}

/// V1 v1.167.0 同一支色相的五个调子：轨道 T94 / 条 T84 / 把手 T40 / 墨 T30 / 徽章 T84。
/// 色相与饱和度来自头像的彩度加权均色；灰白头像退回主色相 #24389C。
/// 返回 `(bar, track, handle, name_ink, badge)`。
pub fn row_palette(
    idx: usize,
    avatar_rgb: Option<[u8; 3]>,
) -> (String, String, String, String, String) {
    const FALLBACK_HUE: [u8; 3] = [36, 56, 156];
    let bar = match avatar_rgb {
        Some(base) => {
            let chroma = (base[0].max(base[1]).max(base[2]) - base[0].min(base[1]).min(base[2]))
                as f64
                / 255.0;
            if chroma < 0.02 {
                at_luminance(to_hsl(FALLBACK_HUE).0, 0.18, tone_luminance(84.0))
            } else {
                let (h, s, _) = to_hsl(base);
                at_luminance(h, s.clamp(0.36, 0.62), tone_luminance(84.0))
            }
        }
        None => {
            // 无头像时按行号给一支稳定的色相，仍走同一套 tone 归一，避免整榜灰成一片。
            let h = (to_hsl(FALLBACK_HUE).0 + idx as f64 * 47.5) % 360.0;
            at_luminance(h, 0.46, tone_luminance(84.0))
        }
    };
    let track = at_tone(bar, 94.0);
    let handle = at_tone(bar, 40.0);
    let ink = ensure_contrast(at_tone(bar, 30.0), bar, 4.5);
    let badge = at_tone(bar, 84.0);
    (
        rgb_to_hex(bar),
        rgb_to_hex(track),
        rgb_to_hex(handle),
        rgb_to_hex(ink),
        rgb_to_hex(badge),
    )
}

/// V1 语义色：文本 / 图片 / 语音 / 视频 / 动画表情 / 表情。
pub fn type_color(key: &str) -> String {
    let c = match key {
        "text" => [69, 70, 82],
        "image" => [36, 56, 156],
        "voice" => [86, 92, 132],
        "video" => [108, 52, 0],
        "anim_emoji" => [0, 105, 81],
        "face" => [132, 80, 0],
        _ => [36, 56, 156],
    };
    rgb_to_hex(c)
}
pub fn type_track(key: &str) -> String {
    let c = hex_to_rgb(&type_color(key));
    rgb_to_hex(at_tone(c, 94.0))
}

fn doc_open(width: u32, _height: u32, theme: &Theme, font_override: &str) -> String {
    let font = if font_override.trim().is_empty() {
        "'Noto Sans CJK SC','Noto Sans SC',sans-serif"
    } else {
        font_override
    };
    format!(
        "<!doctype html><html><head><meta charset='utf-8'><style>\
        *{{box-sizing:border-box}}\
        html,body{{margin:0;padding:0;width:{width}px;background:{paper};color:{ink};\
        font-family:{font};font-variant-numeric:tabular-nums;-webkit-font-smoothing:antialiased;}}\
        .wrap{{padding:26px 26px 22px}}\
        .head{{display:flex;align-items:baseline;justify-content:space-between;gap:12px}}\
        .title{{font-family:{title_font};font-size:27px;font-weight:750;letter-spacing:.2px;line-height:1.25}}\
        .brand{{font-size:11px;font-weight:600;color:{sub};letter-spacing:.9px;white-space:nowrap}}\
        .sub{{margin-top:6px;font-size:13px;color:{sub};line-height:1.45}}\
        .kpis{{display:grid;grid-template-columns:repeat(4,1fr);gap:9px;margin-top:16px}}\
        .kpi{{background:{surface};border:1px solid {line};border-radius:14px;padding:11px 13px}}\
        .kpi-v{{font-size:22px;font-weight:750;color:{ink};line-height:1.2;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .kpi-v.accent{{color:{accent}}}\
        .kpi-l{{font-size:11px;color:{sub};margin-top:3px}}\
        .section{{margin-top:17px;font-size:13px;font-weight:700;color:{sub};letter-spacing:.4px}}\
        .empty{{margin-top:18px;font-size:15px;color:{sub};padding:20px 0;text-align:center}}\
        .foot{{margin-top:14px;font-size:11px;color:{sub};display:flex;justify-content:space-between;gap:12px}}\
        </style></head><body><div class='wrap'>",
        width = width,
        paper = theme.paper,
        ink = theme.ink,
        font = font,
        title_font = theme.title_font,
        sub = theme.sub,
        surface = theme.surface,
        line = theme.line,
        accent = theme.accent,
    )
}

fn doc_close() -> &'static str {
    "</div></body></html>"
}

#[derive(Clone)]
pub struct BarRow {
    pub rank: usize,
    pub name: String,
    pub avatar_url: Option<String>,
    /// 头像彩度加权均色（V1 `avatar_theme_color`），用于生成同色相五行调子。
    pub theme_color: Option<[u8; 3]>,
    pub value: f64,
    pub value_text: String,
    pub detail: String,
    pub share: String,
    pub is_me: bool,
}

#[derive(Clone)]
pub struct ChartInfo {
    pub title: String,
    pub subtitle: String,
    pub kpis: Vec<(String, String, bool)>,
    pub notes: Vec<String>,
}

/// V1 名次墨色：前三名固定奖牌色，其余弱化前景色。
fn rank_color(rank: usize, theme: &Theme) -> &'static str {
    match rank {
        1 => theme.gold,
        2 => theme.silver,
        3 => theme.bronze,
        _ => theme.sub,
    }
}

/// V1 前三名头像外的奖牌圈与小皇冠（叠在头像之上）。
fn avatar_medal(rank: usize, theme: &Theme) -> String {
    if rank == 0 || rank > 3 {
        return String::new();
    }
    let color = rank_color(rank, theme);
    let crown = if rank == 1 {
        "<path d='M6 4 L8 1.4 L10 3.2 L12 0.8 L14 4 Z' fill='#fff' opacity='.95'/>"
    } else {
        ""
    };
    format!(
        "<svg class='mdal' viewBox='0 0 32 32' aria-hidden='true'>\
         <circle cx='16' cy='16' r='14.5' fill='none' stroke='{color}' stroke-width='1.5'/>\
         <circle cx='16' cy='16' r='13' fill='none' stroke='{color}' stroke-width='2' opacity='.35'/>\
         {crown}</svg>"
    )
}

/// V1 v1.167.0 横条排行榜：名次 → 头像 → 横条 → 数值 → 占比，姓名写在实色条内。
///
/// 几何与配色照搬 `v1.167.0:src/plugins/stats/chart/renderer.rs::draw_bar_chart`
/// 与 `utils.rs`（CSS 像素 = V1 源码像素 / 2，配合 2× Chromium 出图）：
/// 行高 50、行距 10、头像 25、头像缝 3、条最短 75、轨道 425、圆角 5、
/// 把手 2×53（两侧纸缝 1.5）、7 道 1px 构图线、字号 15/11/10/16/9。
#[allow(clippy::too_many_arguments)]
pub fn bar_ranking_html(
    theme: &Theme,
    info: &ChartInfo,
    rows: &[BarRow],
    width: u32,
    grid: bool,
    value_follows_bar: bool,
    avatars: bool,
    font_override: &str,
) -> (String, u32) {
    let pad = 24u32;
    let row_h = 50u32;
    let row_gap = 10u32;
    let pitch = row_h + row_gap;
    let avatar = 25u32;
    let avatar_gap = 3u32;
    let rank_gap = 6u32;
    let bar_min = 75.0f64;
    let bar_radius = 5u32;
    let handle_w = 2.0f64;
    let handle_gap = 1.5f64;
    let handle_overhang = 1.5f64;
    let text_inset = 5.0f64;
    let pct_gap = 4.0f64;

    let text_w = |s: &str, size: f64| -> f64 {
        s.chars()
            .map(|c| if c.is_ascii() { size * 0.56 } else { size })
            .sum()
    };
    let digits = rows.len().to_string().len().max(1);
    let rank_col_w = (11.0 * 0.6 * digits as f64).ceil() as u32;
    let max_val_w = rows
        .iter()
        .map(|r| text_w(&r.value_text, 15.0))
        .fold(0.0f64, f64::max)
        .max(24.0);
    let max_pct_w = rows
        .iter()
        .map(|r| text_w(&r.share, 10.0))
        .fold(0.0f64, f64::max)
        .max(18.0);
    let max_detail_w = rows
        .iter()
        .map(|r| text_w(&r.detail, 9.0).min(110.0))
        .fold(0.0f64, f64::max);
    let numbers_w = if value_follows_bar {
        (handle_gap + text_inset + max_val_w + pct_gap + max_pct_w + pct_gap + max_detail_w).ceil()
            as u32
    } else {
        (7.0 + max_val_w + pct_gap + max_pct_w + pct_gap + max_detail_w).ceil() as u32
    };
    let fixed = pad * 2 + rank_col_w + rank_gap + avatar + avatar_gap + numbers_w + 8;
    let track_w = (width as i64 - fixed as i64).max(200) as u32;
    let scale_w = (track_w as f64 - bar_min).max(1.0);
    let max_val = rows.iter().map(|r| r.value).fold(0.0f64, f64::max).max(1.0);

    let kpi_h = if info.kpis.is_empty() { 0 } else { 50 };
    let notes_text_len: usize = info.notes.iter().map(|n| n.chars().count()).sum::<usize>()
        + info.notes.len().saturating_sub(1) * 3;
    let notes_lines = if info.notes.is_empty() {
        0
    } else {
        ((notes_text_len * 9) / 640).max(1) as u32
    };
    let notes_h = if notes_lines == 0 {
        0
    } else {
        8 + notes_lines * 14
    };
    let rows_h = if rows.is_empty() {
        96
    } else {
        12 + (rows.len() as u32) * pitch - row_gap
    };
    let head_h = 24 + 20 + 6 + 12 + 12 + kpi_h;
    let height = head_h + notes_h + rows_h + 20 + 24;

    let css = format!(
        ".wrap{{padding:24px}}\
        .head{{display:block;text-align:center}}\
        .title{{font-family:{title_font};font-size:16px;font-weight:760;line-height:20px;color:{ink}}}\
        .sub{{margin-top:6px;font-size:9px;line-height:12px;color:{sub};text-align:center}}\
        .cells{{display:grid;grid-template-columns:repeat(4,1fr);background:{surface};border-radius:6px;\
        margin-top:12px;overflow:hidden}}\
        .cell{{padding:8px 10px;border-right:1px solid {line}}}\
        .cell:last-child{{border-right:none}}\
        .cv{{font-size:15px;line-height:20px;font-weight:760;color:{ink};white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .cl{{font-size:9px;line-height:12px;color:{sub};margin-top:2px}}\
        .cn{{font-size:8px;color:{sub};margin-top:1px}}\
        .rows{{margin-top:12px}}\
        .row{{display:flex;align-items:center;height:{row_h}px;margin-bottom:{row_gap}px;position:relative}}\
        .row:last-child{{margin-bottom:0}}\
        .rk{{width:{rank_col_w}px;text-align:right;font-size:11px;font-weight:700;flex:none;line-height:1}}\
        .avw{{width:{avatar}px;height:{avatar}px;margin-left:{rank_gap}px;margin-right:{avatar_gap}px;\
        position:relative;flex:none}}\
        .av{{width:100%;height:100%;border-radius:50%;overflow:hidden;display:flex;align-items:center;\
        justify-content:center;font-size:12px;font-weight:750;color:#fff;border:1px solid {ring}}}\
        .mdal{{position:absolute;left:-4px;top:-4px;width:33px;height:33px;pointer-events:none}}\
        .av img{{width:100%;height:100%;object-fit:cover;display:block}}\
        .track{{position:relative;height:{row_h}px;border-radius:{bar_radius}px;overflow:visible;width:{track_w}px;flex:none}}\
        .bar{{position:absolute;left:0;top:0;height:{row_h}px;border-radius:{bar_radius}px 0 0 {bar_radius}px}}\
        .nm{{position:absolute;left:{text_inset}px;top:0;height:{row_h}px;display:flex;align-items:center;\
        font-size:15px;font-weight:680;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .grid{{position:absolute;top:0;height:{row_h}px;width:1px;background:rgba(0,0,0,.05);z-index:0}}\
        .grid.over{{z-index:3}}\
        .gap{{position:absolute;top:0;height:{row_h}px;background:{paper};z-index:4}}\
        .handle{{position:absolute;top:-{handle_overhang}px;height:{row_h_plus}px;\
        width:{handle_w}px;border-radius:1px;z-index:5}}\
        .nums{{position:absolute;top:0;height:{row_h}px;display:flex;align-items:center;gap:{pct_gap}px;\
        white-space:nowrap;z-index:6}}\
        .val{{font-size:15px;font-weight:740;white-space:nowrap}}\
        .pct{{font-size:10px;font-weight:600;white-space:nowrap}}\
        .det{{font-size:9px;color:{sub};white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:110px}}\
        .colnums{{width:{numbers_w}px;flex:none;display:flex;align-items:center;justify-content:flex-end;gap:{pct_gap}px}}\
        .notes{{margin-top:8px;font-size:9px;color:{sub};line-height:14px;text-align:center}}\
        .foot{{margin-top:8px;font-size:9px;line-height:12px;color:{sub};display:flex;justify-content:space-between;gap:12px}}",
        title_font = theme.title_font,
        ink = theme.ink,
        sub = theme.sub,
        surface = theme.surface,
        line = theme.line,
        ring = theme.avatar_ring,
        paper = theme.paper,
        row_h = row_h,
        row_gap = row_gap,
        rank_col_w = rank_col_w,
        avatar = avatar,
        rank_gap = rank_gap,
        avatar_gap = avatar_gap,
        bar_radius = bar_radius,
        track_w = track_w,
        text_inset = text_inset,
        handle_w = handle_w,
        handle_overhang = handle_overhang,
        row_h_plus = row_h as f64 + handle_overhang * 2.0,
        numbers_w = numbers_w,
        pct_gap = pct_gap,
    );
    let paper_rgb = hex_to_rgb(theme.paper);
    let mut body_rows = String::new();
    for (i, r) in rows.iter().enumerate() {
        let (bar, track, handle, name_ink, badge) = row_palette(i, r.theme_color);
        let ground = if value_follows_bar {
            hex_to_rgb(&track)
        } else {
            paper_rgb
        };
        let value_ink = ensure_contrast(hex_to_rgb(&name_ink), ground, 4.5);
        let mut mixed = [0u8; 3];
        for c in 0..3 {
            mixed[c] = (value_ink[c] as f64 * 0.38 + ground[c] as f64 * 0.62).round() as u8;
        }
        let pct_ink = ensure_contrast(mixed, ground, 4.5);
        let ratio = (r.value / max_val).clamp(0.0, 1.0);
        let bar_end = (bar_min + scale_w * ratio).min(track_w as f64 - handle_w - handle_gap);
        let fill_end = bar_end - handle_w - handle_gap;
        let handle_left = bar_end - handle_w;
        let grid_lines = if grid {
            let mut g = String::new();
            for k in 0..7 {
                let x = bar_min + scale_w * k as f64 / 7.0;
                g.push_str(&format!(
                    "<span class='grid over' style='left:{x:.1}px'></span>"
                ));
            }
            g
        } else {
            String::new()
        };
        let h = if bar_end > 0.0 {
            format!(
                "<span class='gap' style='left:{:.1}px;width:{:.1}px'></span>\
                 <span class='handle' style='left:{:.1}px;background:{handle}'></span>",
                handle_left - handle_gap,
                handle_w + handle_gap * 2.0,
                handle_left,
            )
        } else {
            String::new()
        };
        let av = if avatars {
            let initial = r.name.chars().next().unwrap_or('?');
            let inner = if let Some(src) = r.avatar_url.as_deref().filter(|s| !s.is_empty()) {
                if src.starts_with("data:") {
                    format!("<img src='{src}' alt=''/>")
                } else {
                    format!("<img src='{}' alt=''/>", esc(src))
                }
            } else {
                format!(
                    "<span style='background:{badge};color:{handle}'>{}</span>",
                    esc(&initial.to_string())
                )
            };
            format!(
                "<div class='avw'><div class='av'>{inner}</div>{}</div>",
                avatar_medal(r.rank, theme)
            )
        } else {
            String::new()
        };
        let rk = if r.rank == 0 {
            format!("<span class='rk' style='color:{}'>★</span>", theme.accent)
        } else {
            format!(
                "<span class='rk' style='color:{}'>{}</span>",
                rank_color(r.rank, theme),
                r.rank
            )
        };
        let name_max = (fill_end - text_inset * 2.0 - handle_gap).max(24.0);
        let nm = format!(
            "<span class='nm' style='color:{name_ink};max-width:{name_max:.1}px'>{}{}</span>",
            esc(&r.name),
            if r.is_me { " ★" } else { "" }
        );
        let detail_span = if r.detail.is_empty() {
            String::new()
        } else {
            format!(
                "<span class='det'>{}</span>",
                esc(&r.detail.chars().take(28).collect::<String>())
            )
        };
        let numbers = format!(
            "<span class='val' style='color:{}'>{}</span><span class='pct' style='color:{}'>{}</span>{detail_span}",
            rgb_to_hex(value_ink),
            esc(&r.value_text),
            rgb_to_hex(pct_ink),
            esc(&r.share)
        );
        let nums = if value_follows_bar {
            format!(
                "<span class='nums' style='left:{:.1}px'>{numbers}</span>",
                bar_end + handle_gap + 2.0
            )
        } else {
            String::new()
        };
        let colnums = if value_follows_bar {
            String::new()
        } else {
            format!("<span class='colnums'>{numbers}</span>")
        };
        body_rows.push_str(&format!(
            "<div class='row'>{rk}{av}<div class='track' style='background:{track}'>\
             {grid_lines}<div class='bar' style='width:{fill_end:.1}px;background:{bar}'></div>{h}{nm}{nums}\
             </div>{colnums}</div>",
            rk = rk,
            av = av,
            track = track,
            grid_lines = grid_lines,
            fill_end = fill_end,
            bar = bar,
            h = h,
            nm = nm,
            nums = nums,
            colnums = colnums,
        ));
    }
    let kpis = if info.kpis.is_empty() {
        String::new()
    } else {
        let cells: String = info
            .kpis
            .iter()
            .map(|(v, l, _)| {
                format!(
                    "<div class='cell'><div class='cv'>{}</div><div class='cl'>{}</div></div>",
                    esc(v),
                    esc(l)
                )
            })
            .collect();
        format!("<div class='cells'>{cells}</div>")
    };
    let notes = if info.notes.is_empty() {
        String::new()
    } else {
        format!(
            "<div class='notes'>{}</div>",
            info.notes
                .iter()
                .map(|n| esc(n))
                .collect::<Vec<_>>()
                .join(" · ")
        )
    };
    let empty = if rows.is_empty() {
        "<div class='empty'>该时段暂无记录</div>".into()
    } else {
        String::new()
    };
    let html = format!(
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='sub'>{}</div></div>\
         {}{}<div class='rows'>{}</div>{}\
         <div class='foot'><span>北京时间自然日口径 · 排除机器人自身</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override),
        css,
        esc(&info.title),
        esc(&info.subtitle),
        kpis,
        notes,
        body_rows,
        empty,
        esc(theme.name),
        doc_close(),
    );
    (html, height)
}

/// 消息类型构成条 + 六张语义色卡片。
pub fn type_cards_html(
    theme: &Theme,
    info: &ChartInfo,
    types: &[(&str, &str, i64)],
    width: u32,
    font_override: &str,
) -> (String, u32) {
    let height = 240u32;
    let total: i64 = types.iter().map(|(_, _, v)| *v).sum();
    let max_val = types.iter().map(|(_, _, v)| *v).max().unwrap_or(1).max(1);
    let mut strip = String::new();
    let mut cards = String::new();
    for (rank, (key, label, val)) in types.iter().enumerate() {
        let solid = type_color(key);
        let track = type_track(key);
        let pct = if total > 0 {
            *val as f64 * 100.0 / total as f64
        } else {
            0.0
        };
        let rel = *val as f64 / max_val as f64 * 100.0;
        if pct > 0.0 && *val > 0 {
            strip.push_str(&format!(
                "<div style='width:{:.2}%;background:{}'></div>",
                pct, solid
            ));
        }
        let icon = label.chars().next().unwrap_or('·');
        cards.push_str(&format!(
            "<div class='tc'><div class='top'><span class='rk'>{}</span>\
             <span class='ico' style='background:{track};color:{solid}'>{icon}</span>\
             <span class='tl'>{label}</span></div>\
             <div class='mid'><span class='tv'>{val}</span><span class='tp'>{pct}</span></div>\
             <div class='bar' style='background:{track}'><span style='width:{rel:.1}%;background:{solid}'></span></div></div>",
            rank + 1,
            track = track,
            solid = solid,
            icon = esc(&icon.to_string()),
            label = esc(label),
            val = fmt_num(*val),
            pct = fmt_pct(*val, total),
            rel = rel,
        ));
    }
    let css = theme_css(
        theme,
        "\
        .head{{display:block;text-align:center}}\
        .title{{font-family:{title_font};font-size:16px;font-weight:760;line-height:20px;color:{ink}}}\
        .sub{{margin-top:6px;font-size:9px;line-height:12px;color:{sub};text-align:center}}\
        .strip{{display:flex;height:4px;border-radius:2px;overflow:hidden;background:{track};margin-top:18px}}\
        .cards{{display:grid;grid-template-columns:repeat(6,1fr);gap:8px;margin-top:14px}}\
        .tc{{background:{surface};border:1px solid {line};border-radius:8px;padding:10px 9px}}\
        .top{{display:flex;align-items:center;gap:5px}}\
        .rk{{font-size:9px;color:{sub};font-weight:700}}\
        .ico{{width:24px;height:24px;border-radius:6px;display:flex;align-items:center;justify-content:center;font-size:12px;font-weight:750}}\
        .tl{{font-size:10px;color:{sub};font-weight:640;white-space:nowrap}}\
        .mid{{display:flex;align-items:baseline;justify-content:space-between;margin-top:16px}}\
        .tv{{font-size:17px;font-weight:760;color:{ink}}}\
        .tp{{font-size:9px;color:{sub}}}\
        .bar{{height:4px;border-radius:2px;margin-top:8px;overflow:hidden}}\
        .bar span{{display:block;height:100%}}\
        .foot{{margin-top:12px;font-size:9px;color:{sub};display:flex;justify-content:space-between;gap:12px}}",
    );
    let html = format!(
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='sub'>{}</div></div>\
         <div class='strip'>{}</div><div class='cards'>{}</div>\
         <div class='foot'><span>类别可重叠：图文同发同时计入文本与图片</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override),
        css,
        esc(&info.title),
        esc(&info.subtitle),
        strip,
        cards,
        esc(theme.name),
        doc_close(),
    );
    (html, height)
}

#[derive(Clone)]
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
    pub color: String,
    pub axis: &'static str, // "left" | "right"
}

/// 4 档 nice 刻度：把最大值向上取整到合适的步长 × 4，左右轴共用同一组水平网格。
fn nice_top(max_v: f64) -> f64 {
    if max_v <= 0.0 {
        return 4.0;
    }
    let raw_step = max_v / 4.0;
    let exp = raw_step.log10().floor();
    let base = 10f64.powf(exp);
    let frac = raw_step / base;
    let step = if frac <= 1.0 {
        1.0
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 2.5 {
        2.5
    } else if frac <= 5.0 {
        5.0
    } else {
        10.0
    } * base;
    step * 4.0
}

fn axis_label(v: f64) -> String {
    if v >= 100_000_000.0 {
        let w = v / 100_000_000.0;
        if (w - w.round()).abs() < 0.05 {
            format!("{}亿", w.round() as i64)
        } else {
            format!("{w:.1}亿")
        }
    } else if v >= 10000.0 {
        let w = v / 10000.0;
        if (w - w.round()).abs() < 0.05 {
            format!("{}万", w.round() as i64)
        } else {
            format!("{w:.1}万")
        }
    } else if (v - v.round()).abs() < 0.05 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.1}")
    }
}

/// 折线/双轴走势图，含 StatCells、环比、峰值标注与图例。
#[allow(clippy::too_many_arguments)]
pub fn line_chart_html(
    theme: &Theme,
    info: &ChartInfo,
    labels: &[String],
    series: &[Series],
    cells: &[(String, String)],
    delta: Option<&str>,
    width: u32,
    height: u32,
    font_override: &str,
    footer_note: &str,
) -> (String, u32) {
    let svg_w = width.saturating_sub(52);
    let pad_l = 54.0;
    let has_right = series.iter().any(|s| s.axis == "right");
    let pad_r = if has_right { 54.0 } else { 44.0 };
    let pad_t = 22.0;
    let pad_b = 36.0;
    let head_h: u32 = if info.kpis.is_empty() { 108 } else { 166 };
    let cells_h: u32 = if cells.is_empty() { 0 } else { 64 };
    let chart_h =
        (height as f64 - head_h as f64 - cells_h as f64 - pad_t - pad_b - 24.0).max(150.0);
    let chart_w = svg_w as f64 - pad_l - pad_r;
    let has_left = series.iter().any(|s| s.axis == "left") || !has_right;
    let left_max = series
        .iter()
        .filter(|s| s.axis == "left" || !has_left)
        .flat_map(|s| s.values.iter().copied())
        .fold(0.0_f64, f64::max);
    let right_max = series
        .iter()
        .filter(|s| s.axis == "right")
        .flat_map(|s| s.values.iter().copied())
        .fold(0.0_f64, f64::max);
    let l_top = nice_top(left_max);
    let r_top = if has_right && right_max > 0.0 {
        nice_top(right_max)
    } else {
        0.0
    };
    let n = labels.len().max(1);
    let x_at = |i: usize| -> f64 { pad_l + (i as f64 + 0.5) * chart_w / n as f64 };
    let y_at = |v: f64, top: f64| -> f64 {
        pad_t + chart_h - (v / top.max(1e-9)).clamp(0.0, 1.0) * chart_h
    };
    let mut svg = String::new();
    const STEPS: usize = 4;
    for k in 0..=STEPS {
        let y = pad_t + k as f64 * chart_h / STEPS as f64;
        let zero = k == STEPS;
        svg.push_str(&format!(
            "<line x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}' stroke='{}' stroke-width='{}'/>",
            pad_l,
            y,
            pad_l + chart_w,
            y,
            theme.line,
            if zero { 1.3 } else { 0.8 }
        ));
        let lv = l_top * (1.0 - k as f64 / STEPS as f64);
        svg.push_str(&format!(
            "<text x='{}' y='{:.1}' font-size='11' fill='{}' text-anchor='end'>{}</text>",
            pad_l - 8.0,
            y + 4.0,
            theme.sub,
            axis_label(lv)
        ));
        if r_top > 0.0 {
            let rv = r_top * (1.0 - k as f64 / STEPS as f64);
            svg.push_str(&format!(
                "<text x='{}' y='{:.1}' font-size='11' fill='{}' text-anchor='start'>{}</text>",
                pad_l + chart_w + 8.0,
                y + 4.0,
                theme.sub,
                axis_label(rv)
            ));
        }
    }
    let max_ticks = 10usize;
    let every = n.div_ceil(max_ticks);
    let every = every.max(1);
    for (i, lb) in labels.iter().enumerate() {
        if i % every == 0 || i + 1 == n {
            let x = x_at(i);
            let short = if lb.len() > 10 {
                &lb[lb.len() - 5..]
            } else {
                lb.as_str()
            };
            svg.push_str(&format!(
                "<text x='{:.1}' y='{:.1}' font-size='10.5' fill='{}' text-anchor='middle'>{}</text>",
                x,
                pad_t + chart_h + 20.0,
                theme.sub,
                esc(short)
            ));
        }
    }
    let mut peak_labels: Vec<(f64, f64, String, String, &'static str)> = Vec::new();
    for (si, s) in series.iter().enumerate() {
        let top = if s.axis == "right" && r_top > 0.0 {
            r_top
        } else {
            l_top
        };
        let pts: Vec<(f64, f64)> = s
            .values
            .iter()
            .enumerate()
            .map(|(i, v)| (x_at(i), y_at(*v, top)))
            .collect();
        let path: String = pts
            .iter()
            .enumerate()
            .map(|(i, (x, y))| format!("{}{x:.1},{y:.1}", if i == 0 { "M" } else { "L" }))
            .collect();
        if series.len() == 1 && s.axis != "right" && pts.len() > 1 {
            let area = format!(
                "{path} L{:.1},{:.1} L{:.1},{:.1} Z",
                pts.last().unwrap().0,
                pad_t + chart_h,
                pts[0].0,
                pad_t + chart_h
            );
            svg.push_str(&format!(
                "<path d='{area}' fill='{}' opacity='.12'/>",
                s.color
            ));
        }
        svg.push_str(&format!(
            "<path d='{path}' fill='none' stroke='{}' stroke-width='2.6' stroke-linejoin='round' stroke-linecap='round'/>",
            s.color
        ));
        if pts.len() <= 32 {
            for (x, y) in &pts {
                svg.push_str(&format!(
                    "<circle cx='{x:.1}' cy='{y:.1}' r='3' fill='{}' stroke='{}' stroke-width='1.5'/>",
                    theme.surface, s.color
                ));
            }
        }
        if si < 6
            && let Some((pi, pv)) = s
                .values
                .iter()
                .enumerate()
                .filter(|(_, v)| v.is_finite())
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            && *pv > 0.0
        {
            let (x, y) = pts[pi];
            svg.push_str(&format!(
                "<circle cx='{x:.1}' cy='{y:.1}' r='5' fill='{}' stroke='{}' stroke-width='2'/>",
                s.color, theme.surface
            ));
            let mut ly = y - 11.0;
            for (px, py, _, _, _) in &peak_labels {
                if (*px - x).abs() < 78.0 && (ly - *py).abs() < 17.0 {
                    ly = *py - 16.0;
                }
            }
            let anchor = if x > pad_l + chart_w * 0.8 {
                "end"
            } else if x < pad_l + 30.0 {
                "start"
            } else {
                "middle"
            };
            let dx = if anchor == "end" {
                -6.0
            } else if anchor == "start" {
                6.0
            } else {
                0.0
            };
            let text = if (*pv - pv.round()).abs() < 0.05 {
                fmt_num(*pv as i64)
            } else {
                axis_label(*pv)
            };
            peak_labels.push((x, ly, text.clone(), s.color.clone(), anchor));
            svg.push_str(&format!(
                "<text x='{:.1}' y='{:.1}' font-size='12' font-weight='750' fill='{}' text-anchor='{anchor}' \
                 style='paint-order:stroke;stroke:{};stroke-width:4px;stroke-linejoin:round'>{}</text>",
                x + dx,
                ly,
                s.color,
                theme.paper,
                esc(&text)
            ));
        }
    }
    let legend: String = series
        .iter()
        .map(|s| {
            let suf = if s.axis == "right" && has_left {
                "（右轴）"
            } else {
                ""
            };
            format!(
                "<span class='lg'><i style='background:{}'></i>{}{suf}</span>",
                s.color,
                esc(&s.name)
            )
        })
        .collect();
    let kpis = if info.kpis.is_empty() {
        String::new()
    } else {
        format!(
            "<div class='kpis'>{}</div>",
            info.kpis
                .iter()
                .map(|(v, l, hi)| format!(
                    "<div class='kpi'><div class='kpi-v{}'>{}</div><div class='kpi-l'>{}</div></div>",
                    if *hi { " accent" } else { "" },
                    esc(v),
                    esc(l)
                ))
                .collect::<String>()
        )
    };
    let cells_html = if cells.is_empty() {
        String::new()
    } else {
        format!(
            "<div class='cells'>{}</div>",
            cells
                .iter()
                .map(|(v, l)| format!(
                    "<div class='cell'><b>{}</b><span>{}</span></div>",
                    esc(v),
                    esc(l)
                ))
                .collect::<String>()
        )
    };
    let dnote = delta
        .map(|d| format!("<span class='delta'>{}</span>", esc(d)))
        .unwrap_or_default();
    let css = theme_css(
        theme,
        "\
        .kpis{{display:grid;grid-template-columns:repeat(4,1fr);gap:9px;margin-top:14px}}\
        .kpi{{background:{surface};border:1px solid {line};border-radius:14px;padding:10px 13px}}\
        .kpi-v{{font-size:21px;font-weight:760;color:{ink};line-height:1.2;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .kpi-v.accent{{color:{accent}}}\
        .kpi-l{{font-size:11px;color:{sub};margin-top:3px}}\
        .cells{{display:flex;gap:8px;margin-top:12px}}\
        .cell{{flex:1;min-width:0;background:{surface};border:1px solid {line};border-radius:12px;padding:8px 10px}}\
        .cell b{{display:block;font-size:15px;color:{ink};white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .cell span{{display:block;font-size:11px;color:{sub};white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .legend{{display:flex;flex-wrap:wrap;gap:6px 16px;margin-top:10px;font-size:12px;color:{sub};align-items:center}}\
        .lg{{display:inline-flex;align-items:center;gap:6px}}\
        .lg i{{width:11px;height:4px;border-radius:2px;display:inline-block}}\
        .delta{{margin-left:auto;font-size:12px;color:{mint};font-weight:650;white-space:nowrap}}",
    );
    let foot = if footer_note.is_empty() {
        "北京时间自然日聚合 · 独立刻度双轴".to_string()
    } else {
        footer_note.to_string()
    };
    let html = format!(
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div>{}<div class='legend'>{}{}</div>{}\
         <svg width='{}' height='{:.0}' viewBox='0 0 {} {:.0}' xmlns='http://www.w3.org/2000/svg'>{}</svg>\
         <div class='foot'><span>{}</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override),
        css,
        esc(&info.title),
        esc(&info.subtitle),
        kpis,
        legend,
        dnote,
        cells_html,
        svg_w,
        pad_t + chart_h + pad_b,
        svg_w,
        pad_t + chart_h + pad_b,
        svg,
        esc(&foot),
        esc(theme.name),
        doc_close(),
    );
    (html, height)
}

fn text_width_units(s: &str) -> f64 {
    s.chars()
        .map(|c| {
            if c.is_ascii() {
                if c.is_ascii_alphanumeric() {
                    0.58
                } else {
                    0.36
                }
            } else {
                1.0
            }
        })
        .sum()
}

/// 词云卡：确定性椭圆螺旋排布 + 碰撞检测（横向 / 纵向词混排），无重叠、边界内。
pub fn wordcloud_html(
    theme: &Theme,
    title: &str,
    subtitle: &str,
    words: &[(String, i64)],
    width: u32,
    font_override: &str,
    source_note: &str,
) -> (String, u32) {
    let height = 420u32;
    let svg_w = width.saturating_sub(52) as f64;
    let svg_h = height.saturating_sub(152) as f64;
    let inner_x = 12.0;
    let inner_y = 8.0;
    let inner_w = (svg_w - inner_x * 2.0).max(80.0);
    let inner_h = (svg_h - inner_y * 2.0).max(80.0);
    // V1 v1.167.0 tokens::WORD_COLORS
    let colors = ["#24389c", "#565c84", "#6c3400", "#006951", "#845000"];
    let mut list: Vec<(&str, i64)> = words
        .iter()
        .filter(|(w, c)| !w.trim().is_empty() && *c > 0)
        .map(|(w, c)| (w.as_str(), *c))
        .take(50)
        .collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let max_w = list.iter().map(|(_, c)| *c).max().unwrap_or(1).max(1) as f64;
    let min_w = list.iter().map(|(_, c)| *c).min().unwrap_or(1).max(1) as f64;
    let cx = inner_x + inner_w / 2.0;
    let cy = inner_y + inner_h / 2.0;
    let aspect_x = (inner_w / inner_h).clamp(1.0, 2.4);
    let max_r = ((inner_w / (2.0 * aspect_x)).powi(2) + (inner_h / 2.0).powi(2)).sqrt();
    let golden = 2.399_963_229_728_653_f64;
    let mut placed: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut items = String::new();
    let mut count = 0usize;
    for (idx, (word, weight)) in list.iter().enumerate() {
        let norm = ((*weight as f64).ln() - min_w.ln()) / ((max_w.ln() - min_w.ln()).max(0.001));
        let base_size = 13.5 + norm.clamp(0.0, 1.0) * 27.0;
        let vertical = word.chars().count() >= 2 && idx % 3 == 2;
        let mut done = false;
        for scale in [1.0_f64, 0.84, 0.7, 0.58] {
            let size = (base_size * scale).max(11.0);
            let units = text_width_units(word);
            let tw = units * size + 6.0;
            let th = size * 1.16;
            let (bw, bh) = if vertical { (th, tw) } else { (tw, th) };
            let mut step = 0usize;
            let max_step = 320usize;
            let mut placed_pos: Option<(f64, f64)> = None;
            while step < max_step {
                let r = (step as f64 * 1.35) + idx as f64 * 0.4;
                if r > max_r + 4.0 {
                    break;
                }
                let ang = idx as f64 * 0.7 + step as f64 * golden;
                let px = cx + r * ang.cos() * aspect_x;
                let py = cy + r * ang.sin() * 0.9;
                let x0 = px - bw / 2.0;
                let y0 = py - bh / 2.0;
                let x1 = px + bw / 2.0;
                let y1 = py + bh / 2.0;
                let inside = x0 >= inner_x - 0.5
                    && y0 >= inner_y - 0.5
                    && x1 <= inner_x + inner_w + 0.5
                    && y1 <= inner_y + inner_h + 0.5;
                if inside
                    && !placed.iter().any(|(ox0, oy0, ox1, oy1)| {
                        x0 < ox1 + 3.0 && x1 > ox0 - 3.0 && y0 < oy1 + 2.5 && y1 > oy0 - 2.5
                    })
                {
                    placed.push((x0, y0, x1, y1));
                    placed_pos = Some((px, py));
                    break;
                }
                step += 1;
            }
            if let Some((px, py)) = placed_pos {
                let color = colors[idx % colors.len()];
                let weight_css = if idx < 3 {
                    780
                } else if idx < 10 {
                    680
                } else {
                    600
                };
                let opacity = if idx < 20 { 1.0 } else { 0.86 };
                let style = if vertical {
                    "writing-mode:vertical-rl;text-orientation:upright;"
                } else {
                    ""
                };
                items.push_str(&format!(
                    "<text transform='translate({px:.1},{py:.1})' style='{style}' text-anchor='middle' dominant-baseline='central' \
                     font-size='{size:.1}' font-weight='{weight_css}' fill='{color}' opacity='{opacity}'>{}</text>",
                    esc(word)
                ));
                count += 1;
                done = true;
                break;
            }
        }
        if !done && idx > 30 {
            break;
        }
    }
    let css = theme_css(
        theme,
        ".wc{{background:{surface};border:1px solid {line};border-radius:18px;margin-top:12px;overflow:hidden}}",
    );
    let html = format!(
        "{}<style>{}</style>\
         <div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div><div class='wc'><svg width='{svg_w:.0}' height='{svg_h:.0}' viewBox='0 0 {svg_w:.0} {svg_h:.0}'>{}</svg></div>\
         <div class='foot'><span>{}</span><span>{} · {}</span></div>{}",
        doc_open(width, height, theme, font_override),
        css,
        esc(title),
        esc(subtitle),
        items,
        esc(source_note),
        count,
        esc(theme.name),
        doc_close(),
    );
    (html, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_render_distinct_dual_axis_and_bars() {
        let info = ChartInfo {
            title: "本群我的近7天发言走势".into(),
            subtitle: "占比 12.3%".into(),
            kpis: vec![("100".into(), "总计".into(), true)],
            notes: vec![],
        };
        let (mine_html, _) = line_chart_html(
            &THEMES[0],
            &info,
            &["2026-12-01".into(), "2026-12-02".into()],
            &[
                Series {
                    name: "我".into(),
                    values: vec![3.0, 8.0],
                    color: "#5346C7".into(),
                    axis: "left",
                },
                Series {
                    name: "本群".into(),
                    values: vec![30.0, 80.0],
                    color: "#0EA37A".into(),
                    axis: "right",
                },
            ],
            &[("11".into(), "合计".into())],
            Some("↑ 12%"),
            760,
            460,
            "",
            "",
        );
        assert!(mine_html.contains("（右轴）"));
        assert!(mine_html.contains("合计"));
        assert!(mine_html.contains("↑ 12%"));
        let rows = vec![BarRow {
            rank: 1,
            name: "u1".into(),
            avatar_url: None,
            theme_color: None,
            value: 1234.0,
            value_text: "1,234".into(),
            detail: "100 字".into(),
            share: "42.1%".into(),
            is_me: true,
        }];
        for theme in THEMES {
            let (html, h) = bar_ranking_html(&theme, &info, &rows, 760, true, true, true, "");
            assert!(h >= 150, "height {h}");
            assert!(html.contains("1,234"), "missing value");
            assert!(html.contains("★"), "missing self marker");
            assert!(html.contains("class='track'"), "missing V1 bar track");
            assert!(html.contains(theme.paper), "missing paper {}", theme.paper);
        }
        let words = vec![
            ("聊天".to_string(), 30),
            ("摸鱼".to_string(), 21),
            ("表情包".to_string(), 12),
        ];
        let (wc, _) = wordcloud_html(&THEMES[0], "热词", "测试", &words, 760, "", "jieba 分词");
        assert!(wc.contains("聊天") && wc.contains("摸鱼"));
    }
}

#[cfg(test)]
mod design_dump {
    use super::*;
    use base64::Engine as _;
    use std::fs;

    fn avatar_uri(initial: &str, bg: &str, fg: &str) -> String {
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='96' height='96'><rect width='96' height='96' fill='{bg}'/><text x='48' y='63' font-size='44' font-family='sans-serif' font-weight='700' text-anchor='middle' fill='{fg}'>{initial}</text></svg>"
        );
        format!(
            "data:image/svg+xml;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(svg)
        )
    }

    #[test]
    fn dump_design_compare_fixtures() {
        if std::env::var("STATS_DUMP_DESIGN").as_deref() != Ok("1") {
            return;
        }
        let dir = std::path::PathBuf::from(
            std::env::var("STATS_DUMP_DIR")
                .unwrap_or_else(|_| "/data/data/com.termux/files/usr/tmp/stats-design".into()),
        );
        fs::create_dir_all(&dir).unwrap();
        let info = ChartInfo {
            title: "本群近7天发言排行榜".into(),
            subtitle: "发言合计 12,486 · 参与 38 人 · 榜首 2,140".into(),
            kpis: vec![
                ("12,486".into(), "发言合计".into(), true),
                ("38".into(), "发言人数".into(), false),
                ("2,410".into(), "峰值 12-26".into(), false),
                ("328.6".into(), "人均".into(), false),
            ],
            notes: vec![
                "2 次提前解除，按实际时长算".into(),
                "1 次禁言还没结束，只算已过的那段".into(),
            ],
        };
        let names = [
            "山海有归期",
            "林间听雨",
            "阿澈",
            "半糖去冰",
            "折枝",
            "南风知我意",
            "老陈",
            "星野",
        ];
        let counts = [2140, 1893, 1502, 1210, 988, 845, 702, 615];
        let colors = [
            ("#5346C7", "#EEF0FF"),
            ("#0EA37A", "#E6F8F2"),
            ("#C2557A", "#FFF0F5"),
            ("#B07A12", "#FFF7E5"),
            ("#2F7FBF", "#EAF4FF"),
            ("#7A5AD6", "#F2EEFF"),
            ("#3E8E5A", "#ECF8EF"),
            ("#C26B2E", "#FFF1E8"),
        ];
        let rows: Vec<BarRow> = names
            .iter()
            .zip(counts.iter())
            .zip(colors.iter())
            .enumerate()
            .map(|(i, ((n, c), (bg, fg)))| BarRow {
                rank: i + 1,
                name: (*n).into(),
                avatar_url: Some(avatar_uri(&n.chars().next().unwrap().to_string(), bg, fg)),
                theme_color: None,
                value: *c as f64,
                value_text: fmt_num(*c),
                detail: format!(
                    "{} 字 · {} 文本 · {} 表情",
                    fmt_num(c * 7),
                    fmt_num(c * 5),
                    fmt_num(c / 4)
                ),
                share: fmt_pct(*c, 12486),
                is_me: i == 2,
            })
            .collect();
        let labels: Vec<String> = (22..=28).map(|d| format!("2026-12-{d}")).collect();
        let vals: Vec<f64> = vec![980.0, 1340.0, 2410.0, 1880.0, 2120.0, 1760.0, 1996.0];
        let series = vec![Series {
            name: "消息量".into(),
            values: vals.clone(),
            color: "#5346C7".into(),
            axis: "left",
        }];
        let types = [
            ("text", "文本", 8420i64),
            ("image", "图片", 1640),
            ("voice", "语音", 520),
            ("video", "视频", 210),
            ("anim_emoji", "动画表情", 1380),
            ("face", "表情", 2316),
        ];
        let words: Vec<(String, i64)> = vec![
            ("周末", 64),
            ("摸鱼", 58),
            ("原神", 47),
            ("外卖", 39),
            ("哈哈", 36),
            ("考试", 31),
            ("steam", 28),
            ("猫猫", 26),
            ("加班", 24),
            ("奶茶", 22),
            ("王者", 20),
            ("电脑", 19),
            ("好看", 18),
            ("群主", 16),
            ("睡觉", 15),
            ("放假", 14),
            ("聚餐", 13),
            ("剧情", 12),
            ("显卡", 12),
            ("露营", 11),
            ("打工", 10),
            ("游戏", 10),
            ("下午茶", 9),
            ("地铁", 9),
            ("下雨", 8),
            ("回家", 8),
        ]
        .into_iter()
        .map(|(w, c)| (w.to_string(), c))
        .collect();
        for theme in THEMES {
            let (bar, bh) = bar_ranking_html(&theme, &info, &rows, 760, true, true, true, "");
            fs::write(dir.join(format!("{}-bar.html", theme.name)), &bar).unwrap();
            let (line, lh) =
                line_chart_html(&theme, &info, &labels, &series, &[], None, 760, 430, "", "");
            fs::write(dir.join(format!("{}-line.html", theme.name)), &line).unwrap();
            let (ty, th) = type_cards_html(&theme, &info, &types, 760, "");
            fs::write(dir.join(format!("{}-types.html", theme.name)), &ty).unwrap();
            let (mine, mh) = line_chart_html(
                &theme,
                &ChartInfo {
                    title: "本群我的近7天发言走势".into(),
                    subtitle: "我的占比 12.3% · 本群总量 2,140 条".into(),
                    kpis: vec![],
                    notes: vec![],
                },
                &labels,
                &[
                    Series {
                        name: "我".into(),
                        values: vec![12.0, 18.0, 46.0, 22.0, 35.0, 20.0, 31.0],
                        color: theme.accent.into(),
                        axis: "left",
                    },
                    Series {
                        name: "本群".into(),
                        values: vals.clone(),
                        color: theme.mint.into(),
                        axis: "right",
                    },
                ],
                &[
                    ("184 条".into(), "合计".into()),
                    ("6 / 7 天".into(), "活跃".into()),
                    ("46 条".into(), "高峰 12-24".into()),
                    ("第 3 / 38".into(), "本群排名 · 占 12.3%".into()),
                ],
                Some("较上周同期 +18%"),
                760,
                470,
                "",
                "北京时间自然日对齐 · 独立刻度双轴",
            );
            fs::write(dir.join(format!("{}-mine.html", theme.name)), &mine).unwrap();
            let (wc, wh) = wordcloud_html(
                &theme,
                "本群近7天发言 · 热词",
                "26 个热词 · 高频：周末、摸鱼、原神",
                &words,
                760,
                "",
                "jieba 分词 · 停用词过滤",
            );
            fs::write(dir.join(format!("{}-wc.html", theme.name)), &wc).unwrap();
            println!(
                "{} bar={} line={} types={} mine={} wc={}",
                theme.name, bh, lh, th, mh, wh
            );
        }
    }
}
