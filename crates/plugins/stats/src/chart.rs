//! 统计卡片渲染器：纯 HTML/CSS/SVG，零外部资源，2× Chromium 截图输出。
//!
//! 三套实测设计方向：Lumen 澄明（默认）/ 暖纸编辑 / 雾蓝精密。
//! 横条五列口径延续 V1 的「名次 → 头像 → 横条 → 数值 → 占比」与亮度归一色族，
//! 走势采用独立双轴 nice_axis，个人报告附 StatCells 与环比。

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

pub fn fmt_pct(part: i64, total: i64) -> String {
    if total <= 0 {
        return "—".into();
    }
    let p = part as f64 * 100.0 / total as f64;
    if p > 0.0 && p < 0.1 {
        "<0.1%".into()
    } else {
        format!("{p:.1}%")
    }
}

pub fn fmt_duration(secs: i64) -> String {
    let v = secs.max(0);
    if v >= 86400 {
        let d = v / 86400;
        let h = (v % 86400) / 3600;
        let m = (v % 3600) / 60;
        if h > 0 { format!("{d}天{h}小时") }
        else if m > 0 { format!("{d}天{m}分钟") }
        else { format!("{d}天") }
    } else if v >= 3600 {
        let h = v / 3600;
        let m = (v % 3600) / 60;
        if m > 0 { format!("{h}小时{m}分钟") } else { format!("{h}小时") }
    } else if v >= 60 {
        let m = v / 60;
        let s = v % 60;
        if s > 0 { format!("{m}分{s}秒") } else { format!("{m}分钟") }
    } else {
        format!("{v}秒")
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
    pub row_pitch: u32,
    pub avatar_ring: &'static str,
    pub title_font: &'static str,
}

pub const THEMES: [Theme; 3] = [
    Theme {
        name: "lumen",
        paper: "#F7F8FC", surface: "#FFFFFF", ink: "#171D31", sub: "#5B657C",
        line: "#E3E7F1", accent: "#5346C7", mint: "#0EA37A",
        gold: "#A6760B", silver: "#667083", bronze: "#9A5932", track: "#EDF0F8",
        row_pitch: 62, avatar_ring: "#DCE1F0",
        title_font: "'Noto Sans CJK SC','Noto Sans SC','PingFang SC',sans-serif",
    },
    Theme {
        name: "parchment",
        paper: "#FFFEFA", surface: "#FFFFFF", ink: "#1F2A27", sub: "#4F5C57",
        line: "#E6E1D8", accent: "#1F6350", mint: "#2E8B6E",
        gold: "#8A640A", silver: "#687076", bronze: "#8C5834", track: "#EFECE5",
        row_pitch: 58, avatar_ring: "#DEE5DF",
        title_font: "'Noto Serif CJK SC','Noto Sans CJK SC','Source Han Serif SC',serif",
    },
    Theme {
        name: "mist",
        paper: "#F2F6FA", surface: "#FFFFFF", ink: "#152737", sub: "#52687B",
        line: "#DCE6EF", accent: "#2563A6", mint: "#0C8C82",
        gold: "#9C6C09", silver: "#5E7182", bronze: "#8E5533", track: "#E8EFF6",
        row_pitch: 54, avatar_ring: "#D5E2EE",
        title_font: "'Noto Sans CJK SC','Noto Sans SC',sans-serif",
    },
];

pub fn theme_of(style: &str) -> Theme {
    THEMES.iter().copied().find(|t| t.name == style).unwrap_or(THEMES[0])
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

/// OKLCH → sRGB 十六进制（V1 亮度归一色族在当代色域下的实现）。
fn oklch(l: f64, c: f64, h_deg: f64) -> String {
    let h = h_deg.to_radians();
    let a = c * h.cos();
    let b = c * h.sin();
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;
    let r = 4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
    let g = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
    let bl = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
    let enc = |x: f64| -> u8 {
        let x = x.clamp(0.0, 1.0);
        let v = if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    format!("#{:02x}{:02x}{:02x}", enc(r), enc(g), enc(bl))
}

/// 每行同色相四色：块 L=0.62、轨道 L=0.93、手柄 L=0.48、徽章 L=0.86，
/// 彩度在 0.16–0.30 之间按序号微变，保证相邻行可分辨且文字对比度稳定。
pub fn row_palette(idx: usize) -> (String, String, String, String) {
    let hue = (idx as f64 * 47.5 + 205.0) % 360.0;
    let c = 0.115 + ((idx % 4) as f64) * 0.016;
    (
        oklch(0.56, c, hue),
        oklch(0.945, c * 0.36, hue),
        oklch(0.38, c * 0.92, hue),
        oklch(0.88, c * 0.55, hue),
    )
}

fn doc_open(width: u32, height: u32, theme: &Theme, font_override: &str) -> String {
    let font = if font_override.trim().is_empty() {
        "'Noto Sans CJK SC','Noto Sans SC',sans-serif"
    } else {
        font_override
    };
    format!(
        "<!doctype html><html><head><meta charset='utf-8'><style>\
        *{{box-sizing:border-box}}\
        html,body{{margin:0;padding:0;width:{width}px;height:{height}px;background:{paper};color:{ink};\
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
        .foot{{margin-top:14px;font-size:11px;color:{sub};display:flex;justify-content:space-between}}\
        </style></head><body><div class='wrap'>",
        width = width, height = height, paper = theme.paper, ink = theme.ink,
        font = font, title_font = theme.title_font, sub = theme.sub,
        surface = theme.surface, line = theme.line, accent = theme.accent,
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
    pub value: String,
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

fn medal_svg(rank: usize, color: &str) -> String {
    if rank > 3 {
        return format!("<span class='rk'>{rank}</span>");
    }
    let crown = if rank == 1 {
        "<path d='M7 9 L9 4 L12 7 L15 3 L17 9 Z' fill='#fff' opacity='.92'/>"
    } else {
        ""
    };
    format!(
        "<span class='medal' style='--mc:{color}'><svg width='30' height='30' viewBox='0 0 30 30'>\
         <circle cx='15' cy='15' r='13' fill='{color}' opacity='.14'/>\
         <circle cx='15' cy='15' r='13' fill='none' stroke='{color}' stroke-width='1.6'/>\
         {crown}<text x='15' y='19' text-anchor='middle' font-size='13' font-weight='800' fill='{color}'>{rank}</text>\
         </svg></span>"
    )
}

/// 五列头像横条榜：名次 → 头像 → 横条 → 数值 → 占比。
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
    let row_h: u32 = theme.row_pitch - 8;
    let head_h: u32 = 118 + if info.kpis.is_empty() { 0 } else { 84 };
    let foot_h: u32 = 38 + (info.notes.len() as u32) * 18;
    let height = head_h + 22 + (rows.len().max(1) as u32) * theme.row_pitch + foot_h + 30;
    let mut css = format!(
        ".rows{{margin-top:10px}}\
        .row{{display:flex;align-items:center;height:{row_h}px;margin-bottom:8px;position:relative}}\
        .rk{{width:42px;text-align:center;font-size:21px;font-weight:750;color:{sub};flex:none}}\
        .medal{{width:42px;display:flex;justify-content:center;flex:none}}\
        .av{{width:42px;height:42px;border-radius:50%;margin-right:9px;flex:none;overflow:hidden;\
        display:flex;align-items:center;justify-content:center;font-size:17px;font-weight:750;color:#fff;\
        border:2px solid {ring};background:{accent}}}\
        .av img{{width:100%;height:100%;object-fit:cover}}\
        .body{{flex:1;min-width:0;margin-right:12px}}\
        .name{{font-size:14px;font-weight:680;line-height:1.2;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .detail{{font-size:10px;color:{sub};margin-top:1px;line-height:1.2}}\
        .track{{position:relative;height:12px;border-radius:6px;margin-top:3px;overflow:visible}}\
        .bar{{position:absolute;left:0;top:0;height:12px;border-radius:6px}}\
        .handle{{position:absolute;top:1px;width:5px;height:10px;border-radius:3px}}\
        .grid{{position:absolute;left:0;top:0;bottom:0;width:1px;background:{line};opacity:.65}}\
        .val{{min-width:86px;text-align:right;font-size:19px;font-weight:760;color:{ink};white-space:nowrap}}\
        .pct{{min-width:58px;text-align:right;font-size:13px;font-weight:600;color:{sub};white-space:nowrap}}\
        .me{{display:inline-block;margin-left:5px;font-size:11px;color:{accent};font-weight:750}}\
        .notes{{margin-top:6px;font-size:11px;color:{sub};line-height:1.6}}",
        row_h = row_h, sub = theme.sub, ring = theme.avatar_ring,
        accent = theme.accent, line = theme.line, ink = theme.ink,
    );
    // 网格与条形样式在每张图内按行色生成
    let mut body_rows = String::new();
    let max_val = rows.iter().map(|r| r.value.replace(',', "").parse::<f64>().unwrap_or(0.0)).fold(0.0_f64, f64::max).max(1.0);
    for (i, r) in rows.iter().enumerate() {
        let (solid, track, handle, badge) = row_palette(i);
        let ratio = r.value.replace(',', "").parse::<f64>().unwrap_or(0.0) / max_val;
        let bar_pct = (ratio * 100.0).max(2.0);
        let handle_css = if grid && value_follows_bar {
            format!("<span class='handle' style='left:calc({bar_pct:.2}% - 3px);background:{handle}'></span>")
        } else {
            String::new()
        };
        let grid_lines = if grid {
            let mut g = String::new();
            for k in 1..7 {
                g.push_str(&format!("<span class='grid' style='left:{:.2}%'></span>", k as f64 * 100.0 / 7.0));
            }
            g
        } else {
            String::new()
        };
        let av = if avatars {
            let initial = r.name.chars().next().unwrap_or('?');
            if let Some(url) = r.avatar_url.as_deref().filter(|s| !s.is_empty()) {
                format!("<div class='av' style='background:{badge}'><img src='{url}' alt=''/></div>")
            } else {
                format!("<div class='av' style='background:{badge};color:{handle}'>{}</div>", esc(&initial.to_string()))
            }
        } else {
            String::new()
        };
        let name_color = if r.is_me { theme.accent } else { theme.ink };
        body_rows.push_str(&format!(
            "<div class='row'>{rk}{av}<div class='body'><div class='name' style='color:{nc}'>{nm}{me}</div>\
             <div class='detail'>{det}</div><div class='track' style='background:{track}'>{grid_lines}\
             <div class='bar' style='width:{bar_pct:.2}%;background:{solid}'></div>{handle_css}</div></div>\
             <div class='val'>{val}</div><div class='pct'>{pct}</div></div>",
            rk = medal_svg(r.rank, if r.rank == 1 { theme.gold } else if r.rank == 2 { theme.silver } else { theme.bronze }),
            av = av, nc = name_color, nm = esc(&r.name),
            me = if r.is_me { "<span class='me'>★</span>" } else { "" },
            det = esc(&r.detail), track = track, grid_lines = grid_lines,
            bar_pct = bar_pct, solid = solid, handle_css = handle_css,
            val = esc(&r.value), pct = esc(&r.share),
        ));
        css.push_str(&format!(".row:nth-child({}) .grid{{z-index:0}}.row:nth-child({}) .bar{{z-index:1}}.row:nth-child({}) .handle{{z-index:2}}", i+1, i+1, i+1));
    }
    let kpis = if info.kpis.is_empty() {
        String::new()
    } else {
        let cells: String = info.kpis.iter().map(|(v, l, hi)| format!(
            "<div class='kpi'><div class='kpi-v{}'>{}</div><div class='kpi-l'>{}</div></div>",
            if *hi { " accent" } else { "" }, esc(v), esc(l)
        )).collect();
        format!("<div class='kpis'>{cells}</div>")
    };
    let notes = if info.notes.is_empty() {
        String::new()
    } else {
        format!("<div class='notes'>{}</div>", info.notes.iter().map(|n| esc(n)).collect::<Vec<_>>().join(" · "))
    };
    let empty = if rows.is_empty() { "<div class='empty'>该时段暂无记录</div>".into() } else { String::new() };
    let html = format!(
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div>{}{}<div class='rows'>{}</div>{}{}\
         <div class='foot'><span>北京时间自然日口径 · 排除机器人自身</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override), css,
        esc(&info.title), esc(&info.subtitle), kpis,
        if rows.is_empty() { "" } else { "<div class='section'>排行明细</div>" },
        body_rows, empty, notes, esc(theme.name), doc_close(),
    );
    (html, height)
}

/// 消息类型构成条 + 六张竖卡。
pub fn type_cards_html(
    theme: &Theme,
    info: &ChartInfo,
    types: &[(&str, &str, i64)],
    width: u32,
    font_override: &str,
) -> (String, u32) {
    let height = 340u32;
    let total: i64 = types.iter().map(|(_, _, v)| *v).sum();
    let mut strip = String::new();
    let mut cards = String::new();
    for (i, (_, label, val)) in types.iter().enumerate() {
        let (solid, track, _, _) = row_palette(i);
        let pct = if total > 0 { *val as f64 * 100.0 / total as f64 } else { 0.0 };
        if pct > 0.0 {
            strip.push_str(&format!("<div style='width:{:.2}%;background:{}'></div>", pct, solid));
        }
        let icon = label.chars().next().unwrap_or('·');
        cards.push_str(&format!(
            "<div class='tc' style='border-color:{line}'><div class='ico' style='background:{track};color:{solid}'>{icon}</div>\
             <div class='tl'>{label}</div><div class='tv'>{val}</div><div class='tp'>{pct}</div></div>",
            line = theme.line, track = track, solid = solid, icon = esc(&icon.to_string()),
            label = esc(label), val = fmt_num(*val), pct = fmt_pct(*val, total),
        ));
    }
    let css = theme_css(theme, "\
        .strip{{display:flex;height:26px;border-radius:13px;overflow:hidden;background:{track};margin-top:18px}}\
        .cards{{display:grid;grid-template-columns:repeat(6,1fr);gap:9px;margin-top:16px}}\
        .tc{{background:{surface};border:1px solid {line};border-radius:16px;padding:14px 10px;text-align:center}}\
        .ico{{width:40px;height:40px;border-radius:13px;margin:0 auto 9px;display:flex;align-items:center;justify-content:center;font-size:18px;font-weight:750}}\
        .tl{{font-size:12px;color:{sub};font-weight:600}}\
        .tv{{font-size:21px;font-weight:760;margin-top:4px;color:{ink}}}\
        .tp{{font-size:11px;color:{sub};margin-top:2px}}");
    let html = format!(
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div><div class='strip'>{}</div><div class='cards'>{}</div>\
         <div class='foot'><span>类别可重叠：图文同发同时计入文本与图片</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override), css,
        esc(&info.title), esc(&info.subtitle), strip, cards, esc(theme.name), doc_close(),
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

fn nice_axis(max_v: f64) -> (f64, usize) {
    if max_v <= 0.0 {
        return (4.0, 4);
    }
    let exp = max_v.log10().floor();
    let base = 10f64.powf(exp);
    let frac = max_v / base;
    let step = if frac <= 1.0 { 1.0 } else if frac <= 2.0 { 2.0 } else if frac <= 2.5 { 2.5 } else if frac <= 5.0 { 5.0 } else { 10.0 } * base;
    let steps = ((max_v / step).ceil() as usize).clamp(2, 5).max(2);
    (step * steps as f64, steps)
}

fn axis_label(v: f64) -> String {
    if v >= 10000.0 {
        let w = v / 10000.0;
        if (w - w.round()).abs() < 0.05 { format!("{}万", w.round() as i64) } else { format!("{w:.1}万") }
    } else {
        format!("{}", v.round() as i64)
    }
}

/// 折线/双轴走势图，含 StatCells、环比、峰值标注与图例。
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
) -> (String, u32) {
    let pad_l = 52.0;
    let pad_r = if series.iter().any(|s| s.axis == "right") { 52.0 } else { 22.0 };
    let pad_t = 24.0;
    let pad_b = 38.0;
    let head_h = if info.kpis.is_empty() { 112 } else { 172 };
    let cells_h = if cells.is_empty() { 0 } else { 58 };
    let chart_h = (height as f64 - head_h as f64 - cells_h as f64 - pad_t - pad_b - 24.0).max(160.0);
    let chart_w = width as f64 - pad_l - pad_r;
    let has_left = series.iter().any(|s| s.axis == "left");
    let left_max = series.iter().filter(|s| s.axis == "left" || !has_left)
        .flat_map(|s| s.values.iter().copied()).fold(0.0_f64, f64::max);
    let right_max = series.iter().filter(|s| s.axis == "right")
        .flat_map(|s| s.values.iter().copied()).fold(0.0_f64, f64::max);
    let (l_top, l_steps) = nice_axis(left_max);
    let (r_top, r_steps) = nice_axis(right_max);
    let n = labels.len().max(1);
    let x_at = |i: usize| -> f64 { pad_l + if n <= 1 { chart_w / 2.0 } else { i as f64 * chart_w / (n - 1) as f64 } };
    let y_at = |v: f64, top: f64| -> f64 { pad_t + chart_h - (v / top).clamp(0.0, 1.0) * chart_h };
    let mut svg = String::new();
    for k in 0..=l_steps {
        let y = pad_t + k as f64 * chart_h / l_steps as f64;
        let val = l_top * (1.0 - k as f64 / l_steps as f64);
        svg.push_str(&format!("<line x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}' stroke='{}' stroke-width='1'/>", pad_l, y, pad_l + chart_w, y, theme.line));
        svg.push_str(&format!("<text x='{}' y='{:.1}' font-size='11' fill='{}' text-anchor='end'>{}</text>", pad_l - 8.0, y + 4.0, theme.sub, axis_label(val)));
        if r_top > 0.0 {
            let rv = r_top * (1.0 - k as f64 / l_steps.min(r_steps) as f64);
            svg.push_str(&format!("<text x='{}' y='{:.1}' font-size='11' fill='{}' text-anchor='start'>{}</text>", pad_l + chart_w + 8.0, y + 4.0, theme.sub, axis_label(rv)));
        }
    }
    let label_every = ((n + 9) / 10).max(1);
    for (i, lb) in labels.iter().enumerate() {
        if i % label_every == 0 || i + 1 == n {
            let x = x_at(i);
            let short = if lb.len() > 10 { &lb[lb.len()-5..] } else { lb.as_str() };
            svg.push_str(&format!("<text x='{:.1}' y='{:.1}' font-size='10.5' fill='{}' text-anchor='middle'>{}</text>", x, pad_t + chart_h + 20.0, theme.sub, esc(short)));
        }
    }
    for (si, s) in series.iter().enumerate() {
        let top = if s.axis == "right" && r_top > 0.0 { r_top } else { l_top.max(1.0) };
        let pts: Vec<(f64, f64)> = s.values.iter().enumerate()
            .map(|(i, v)| (x_at(i), y_at(*v, top))).collect();
        let path: String = pts.iter().enumerate().map(|(i, (x, y))| format!("{}{x:.1},{y:.1}", if i == 0 { "M" } else { "L" })).collect();
        if series.len() == 1 && s.axis != "right" && pts.len() > 1 {
            let area = format!("{path} L{:.1},{:.1} L{:.1},{:.1} Z", pts.last().unwrap().0, pad_t + chart_h, pts[0].0, pad_t + chart_h);
            svg.push_str(&format!("<path d='{area}' fill='{}' opacity='.13'/>", s.color));
        }
        svg.push_str(&format!("<path d='{path}' fill='none' stroke='{}' stroke-width='2.6' stroke-linejoin='round' stroke-linecap='round'/>", s.color));
        if pts.len() <= 40 {
            for (x, y) in &pts {
                svg.push_str(&format!("<circle cx='{x:.1}' cy='{y:.1}' r='3' fill='{}' stroke='{}' stroke-width='1.5'/>", theme.surface, s.color));
            }
        }
        if si == 0
            && let Some((pi, pv)) = s.values.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            && *pv > 0.0
        {
            let (x, y) = pts[pi];
            svg.push_str(&format!("<circle cx='{x:.1}' cy='{y:.1}' r='5' fill='{}'/>", s.color));
            let anchor = if x > pad_l + chart_w * 0.78 { "end" } else { "middle" };
            let dx = if anchor == "end" { -6.0 } else { 0.0 };
            svg.push_str(&format!("<text x='{:.1}' y='{:.1}' font-size='12' font-weight='750' fill='{}' text-anchor='{anchor}'>{}</text>", x + dx, y - 10.0, s.color, fmt_num(*pv as i64)));
        }
    }
    let legend: String = series.iter().map(|s| {
        let suf = if s.axis == "right" && has_left { "（右轴）" } else { "" };
        format!("<span class='lg'><i style='background:{}'></i>{}{suf}</span>", s.color, esc(&s.name))
    }).collect();
    let kpis = if info.kpis.is_empty() { String::new() } else {
        format!("<div class='kpis'>{}</div>", info.kpis.iter().map(|(v, l, hi)| format!(
            "<div class='kpi'><div class='kpi-v{}'>{}</div><div class='kpi-l'>{}</div></div>",
            if *hi { " accent" } else { "" }, esc(v), esc(l)
        )).collect::<String>())
    };
    let cells_html = if cells.is_empty() { String::new() } else {
        format!("<div class='cells'>{}</div>", cells.iter().map(|(v, l)| format!(
            "<div class='cell'><b>{}</b><span>{}</span></div>", esc(v), esc(l)
        )).collect::<String>())
    };
    let dnote = delta.map(|d| format!("<span class='delta'>{d}</span>")).unwrap_or_default();
    let css = theme_css(theme, "\
        .kpis{{display:grid;grid-template-columns:repeat(4,1fr);gap:9px;margin-top:14px}}\
        .kpi{{background:{surface};border:1px solid {line};border-radius:14px;padding:10px 13px}}\
        .kpi-v{{font-size:21px;font-weight:760;color:{ink};line-height:1.2}}\
        .kpi-v.accent{{color:{accent}}}\
        .kpi-l{{font-size:11px;color:{sub};margin-top:3px}}\
        .cells{{display:flex;gap:8px;margin-top:12px}}\
        .cell{{flex:1;background:{surface};border:1px solid {line};border-radius:12px;padding:8px 10px}}\
        .cell b{{display:block;font-size:15px;color:{ink}}}\
        .cell span{{font-size:11px;color:{sub}}}\
        .legend{{display:flex;gap:16px;margin-top:10px;font-size:12px;color:{sub};align-items:center}}\
        .lg{{display:inline-flex;align-items:center;gap:6px}}\
        .lg i{{width:11px;height:4px;border-radius:2px;display:inline-block}}\
        .delta{{margin-left:auto;font-size:12px;color:{mint};font-weight:650}}");
    let html = format!(
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div>{}<div class='legend'>{}{}</div>{}\
         <svg width='{}' height='{:.0}' viewBox='0 0 {} {:.0}' xmlns='http://www.w3.org/2000/svg'>{}</svg>\
         <div class='foot'><span>北京时间自然日聚合 · 独立刻度双轴</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override), css,
        esc(&info.title), esc(&info.subtitle), kpis, legend, dnote, cells_html,
        width, pad_t + chart_h + pad_b, width, pad_t + chart_h + pad_b, svg,
        esc(theme.name), doc_close(),
    );
    (html, height)
}

/// 词云卡（V1 定时回顾多图的一部分，用文本语料统计高频词）。
pub fn wordcloud_html(
    theme: &Theme,
    title: &str,
    subtitle: &str,
    words: &[(String, i64)],
    width: u32,
    font_override: &str,
) -> (String, u32) {
    let height = 360u32;
    let max = words.iter().map(|(_, c)| *c).max().unwrap_or(1).max(1);
    let mut items = String::new();
    for (i, (word, count)) in words.iter().take(34).enumerate() {
        let (solid, _, _, _) = row_palette(i);
        let size = 16.0 + (*count as f64 / max as f64) * 26.0;
        let x = 40.0 + ((i * 137) % (width as usize - 110)) as f64;
        let y = 84.0 + ((i * 73) % 235) as f64;
        items.push_str(&format!(
            "<text x='{x:.0}' y='{y:.0}' font-size='{size:.1}' font-weight='700' fill='{solid}' opacity='.92'>{}</text>",
            esc(word),
        ));
    }
    let css = theme_css(theme, ".wc{{background:{surface};border:1px solid {line};border-radius:18px;margin-top:14px}}");
    let html = format!(
        "{}<style>{}</style>\
         <div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div><div class='wc'><svg width='{}' height='272' viewBox='0 0 {} 272'>{}</svg></div>\
         <div class='foot'><span>中文二元分词 · 停用词过滤</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override), css,
        esc(title), esc(subtitle), width, width, items, esc(theme.name), doc_close(),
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
            &THEMES[0], &info,
            &["2026-12-01".into(), "2026-12-02".into()],
            &[
                Series { name: "我".into(), values: vec![3.0, 8.0], color: "#5346C7".into(), axis: "left" },
                Series { name: "本群".into(), values: vec![30.0, 80.0], color: "#0EA37A".into(), axis: "right" },
            ],
            &[("11".into(), "合计".into())], Some("↑ 12%".into()), 760, 460, "",
        );
        assert!(mine_html.contains("（右轴）"));
        assert!(mine_html.contains("合计"));
        assert!(mine_html.contains("↑ 12%"));
        let rows = vec![BarRow {
            rank: 1, name: "u1".into(), avatar_url: None,
            value: "1,234".into(), detail: "100 字".into(), share: "42.1%".into(), is_me: true,
        }];
        for theme in THEMES {
            let (html, h) = bar_ranking_html(&theme, &info, &rows, 760, true, true, true, "");
            assert!(h >= 250, "height {h}");
            assert!(html.contains("1,234"), "missing value");
            assert!(html.contains("★"), "missing star");
            assert!(html.contains(theme.paper), "missing paper {}", theme.paper);
        }
    }
}

#[cfg(test)]
mod design_dump {
    use super::*;
    use std::fs;

    #[test]
    fn dump_design_compare_fixtures() {
        if std::env::var("STATS_DUMP_DESIGN").as_deref() != Ok("1") {
            return;
        }
        let dir = std::path::PathBuf::from(
            std::env::var("STATS_DUMP_DIR").unwrap_or_else(|_| "/data/data/com.termux/files/usr/tmp/stats-design".into()),
        );
        fs::create_dir_all(&dir).unwrap();
        let info = ChartInfo {
            title: "本群近7天发言排行榜".into(),
            subtitle: "区间消息总量 12,486 · 参与 38 人 · 榜首 2,140 条".into(),
            kpis: vec![
                ("12,486".into(), "区间消息".into(), true),
                ("38".into(), "发言人数".into(), false),
                ("2,410".into(), "峰值日 12-26".into(), false),
                ("328.6".into(), "人均条数".into(), false),
            ],
            notes: vec!["2 次提前解除（按实际时长计）".into(), "1 次仍在禁言中".into()],
        };
        let names = ["山海有归期", "林间听雨", "阿澈", "半糖去冰", "折枝", "南风知我意", "老陈", "星野"];
        let counts = [2140, 1893, 1502, 1210, 988, 845, 702, 615];
        let rows: Vec<BarRow> = names.iter().zip(counts.iter()).enumerate().map(|(i, (n, c))| BarRow {
            rank: i + 1, name: (*n).into(), avatar_url: None,
            value: fmt_num(*c), detail: format!("{} 字 · {} 文本 · {} 表情", fmt_num(c * 7), fmt_num(c * 5), fmt_num(c / 4)),
            share: fmt_pct(*c, 12486), is_me: i == 2,
        }).collect();
        let labels: Vec<String> = (22..=28).map(|d| format!("2026-12-{d}")).collect();
        let vals: Vec<f64> = vec![980.0, 1340.0, 2410.0, 1880.0, 2120.0, 1760.0, 1996.0];
        let series = vec![Series { name: "消息量".into(), values: vals, color: "#5346C7".into(), axis: "left" }];
        for theme in THEMES {
            let (bar, bh) = bar_ranking_html(&theme, &info, &rows, 760, true, true, true, "");
            fs::write(dir.join(format!("{}-bar.html", theme.name)), bar).unwrap();
            let (line, lh) = line_chart_html(&theme, &info, &labels, &series, &[], None, 760, 420, "");
            fs::write(dir.join(format!("{}-line.html", theme.name)), line).unwrap();
            let ty = [("text", "文本", 8420), ("image", "图片", 1640), ("voice", "语音", 520),
                ("video", "视频", 210), ("anim_emoji", "动图", 1380), ("face", "表情", 2316)];
            let (types, th) = type_cards_html(&theme, &info, &ty, 760, "");
            fs::write(dir.join(format!("{}-types.html", theme.name)), types).unwrap();
            let (mine, mh) = line_chart_html(&theme, &ChartInfo {
                title: "本群我的近7天发言走势".into(),
                subtitle: "我的占比 12.3% · 本群总量 2,140 条".into(),
                kpis: vec![], notes: vec![],
            }, &labels, &[
                Series { name: "我".into(), values: vec![12.0, 18.0, 46.0, 22.0, 35.0, 20.0, 31.0], color: theme.accent.into(), axis: "left" },
                Series { name: "本群".into(), values: vec![980.0, 1340.0, 2410.0, 1880.0, 2120.0, 1760.0, 1996.0], color: theme.mint.into(), axis: "right" },
            ], &[("184".into(), "合计发言".into()), ("6 天".into(), "活跃天数".into()),
                ("46".into(), "单日高峰".into()), ("第 3/38".into(), "本群排名".into())],
                Some("↑ 18% 较上期".into()), 760, 460, "");
            fs::write(dir.join(format!("{}-mine.html", theme.name)), mine).unwrap();
            println!("{} bar={} line={} types={} mine={}", theme.name, bh, lh, th, mh);
        }
    }
}
