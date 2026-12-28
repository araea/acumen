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
        if h > 0 {
            format!("{d}天{h}小时")
        } else if m > 0 {
            format!("{d}天{m}分钟")
        } else {
            format!("{d}天")
        }
    } else if v >= 3600 {
        let h = v / 3600;
        let m = (v % 3600) / 60;
        if m > 0 {
            format!("{h}小时{m}分钟")
        } else {
            format!("{h}小时")
        }
    } else if v >= 60 {
        let m = v / 60;
        let s = v % 60;
        if s > 0 {
            format!("{m}分{s}秒")
        } else {
            format!("{m}分钟")
        }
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
        row_pitch: 62,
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
        row_pitch: 58,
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
        row_pitch: 54,
        avatar_ring: "#D5E2EE",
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
pub fn oklch(l: f64, c: f64, h_deg: f64) -> String {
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
        let v = if x <= 0.0031308 {
            12.92 * x
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    format!("#{:02x}{:02x}{:02x}", enc(r), enc(g), enc(bl))
}

/// 每行同色相四色：块 L=0.56、轨道 L=0.945、手柄 L=0.38、徽章 L=0.88，
/// 彩度按序号微变，保证相邻行可分辨且文字对比度稳定。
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

/// 消息类型语义色：同一种类型在排行榜与走势图中使用同一色相。
fn type_hue(key: &str) -> f64 {
    match key {
        "text" => 250.0,
        "image" => 265.0,
        "voice" => 172.0,
        "video" => 32.0,
        "anim_emoji" => 328.0,
        "face" => 112.0,
        _ => 205.0,
    }
}
pub fn type_color(key: &str) -> String {
    match key {
        "text" => oklch(0.5, 0.06, 250.0),
        _ => oklch(0.55, 0.13, type_hue(key)),
    }
}
pub fn type_track(key: &str) -> String {
    oklch(0.945, 0.03, type_hue(key))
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

fn medal_svg(rank: usize, color: &str, sub: &str) -> String {
    if rank == 0 {
        return "<span class='rk star'>★</span>".to_string();
    }
    if rank > 3 {
        return format!("<span class='rk' style='color:{sub}'>{rank}</span>");
    }
    let crown = if rank == 1 {
        "<path d='M9 9 L11 5 L14 7.6 L16 4 L18 9 Z' fill='#fff' opacity='.94'/>"
    } else {
        ""
    };
    format!(
        "<span class='medal' style='--mc:{color}'><svg width='34' height='34' viewBox='0 0 34 34'>\
         <circle cx='17' cy='17' r='15' fill='{color}' opacity='.14'/>\
         <circle cx='17' cy='17' r='14' fill='none' stroke='{color}' stroke-width='1.8'/>\
         {crown}<text x='17' y='21.5' text-anchor='middle' font-size='14' font-weight='800' fill='{color}'>{rank}</text>\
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
    let kpi_h: u32 = if info.kpis.is_empty() { 0 } else { 90 };
    let notes_h: u32 = if info.notes.is_empty() {
        0
    } else {
        20 + (info.notes.len() as u32) * 18
    };
    let height = 26 + 36 + 22 + kpi_h + 34
        + (rows.len().max(1) as u32) * theme.row_pitch
        + notes_h
        + 46
        + 18;
    let mut css = format!(
        ".rows{{margin-top:10px}}\
        .row{{display:flex;align-items:center;height:{row_h}px;margin-bottom:8px;position:relative}}\
        .rk{{width:44px;text-align:center;font-size:21px;font-weight:750;flex:none}}\
        .rk.star{{color:{accent};font-size:22px}}\
        .medal{{width:44px;display:flex;justify-content:center;flex:none}}\
        .av{{width:42px;height:42px;border-radius:50%;margin-right:10px;flex:none;overflow:hidden;\
        display:flex;align-items:center;justify-content:center;font-size:17px;font-weight:750;color:#fff;\
        border:2px solid {ring};background:{accent}}}\
        .av img{{width:100%;height:100%;object-fit:cover;display:block}}\
        .body{{flex:1;min-width:0;margin-right:12px}}\
        .name{{font-size:14.5px;font-weight:680;line-height:1.2;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .detail{{font-size:10.5px;color:{sub};margin-top:1px;line-height:1.2;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .track{{position:relative;height:12px;border-radius:6px;margin-top:4px;overflow:visible}}\
        .bar{{position:absolute;left:0;top:0;height:12px;border-radius:6px}}\
        .handle{{position:absolute;top:1px;width:5px;height:10px;border-radius:3px}}\
        .grid{{position:absolute;left:0;top:0;bottom:0;width:1px;background:{line};opacity:.72}}\
        .val{{min-width:94px;text-align:right;font-size:20px;font-weight:760;color:{ink};white-space:nowrap}}\
        .pct{{min-width:60px;text-align:right;font-size:13px;font-weight:620;color:{sub};white-space:nowrap}}\
        .me{{display:inline-block;margin-left:5px;font-size:11px;color:{accent};font-weight:750}}\
        .notes{{margin-top:8px;font-size:11.5px;color:{sub};line-height:1.65}}\
        .legend-dot{{display:inline-block;width:8px;height:8px;border-radius:50%;margin-right:5px;vertical-align:1px}}",
        row_h = row_h,
        sub = theme.sub,
        ring = theme.avatar_ring,
        accent = theme.accent,
        line = theme.line,
        ink = theme.ink,
    );
    let max_val = rows.iter().map(|r| r.value).fold(0.0_f64, f64::max).max(1.0);
    let mut body_rows = String::new();
    for (i, r) in rows.iter().enumerate() {
        let (solid, track, handle, badge) = row_palette(i);
        let ratio = (r.value / max_val).clamp(0.0, 1.0);
        let bar_pct = (ratio * 100.0).max(2.0);
        let handle_css = if grid && value_follows_bar {
            format!(
                "<span class='handle' style='left:calc({bar_pct:.2}% - 3px);background:{handle}'></span>"
            )
        } else {
            String::new()
        };
        let grid_lines = if grid {
            let mut g = String::new();
            for k in 1..7 {
                g.push_str(&format!(
                    "<span class='grid' style='left:{:.2}%'></span>",
                    k as f64 * 100.0 / 7.0
                ));
            }
            g
        } else {
            String::new()
        };
        let av = if avatars {
            let initial = r.name.chars().next().unwrap_or('?');
            if let Some(src) = r.avatar_url.as_deref().filter(|s| !s.is_empty()) {
                if src.starts_with("data:") {
                    format!("<div class='av' style='background:{badge}'><img src='{src}' alt=''/></div>")
                } else {
                    format!(
                        "<div class='av' style='background:{badge}'><img src='{}' alt=''/></div>",
                        esc(src)
                    )
                }
            } else {
                format!(
                    "<div class='av' style='background:{badge};color:{handle}'>{}</div>",
                    esc(&initial.to_string())
                )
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
            rk = medal_svg(
                r.rank,
                if r.rank == 1 {
                    theme.gold
                } else if r.rank == 2 {
                    theme.silver
                } else {
                    theme.bronze
                },
                theme.sub
            ),
            av = av,
            nc = name_color,
            nm = esc(&r.name),
            me = if r.is_me { "<span class='me'>本人</span>" } else { "" },
            det = esc(&r.detail),
            track = track,
            grid_lines = grid_lines,
            bar_pct = bar_pct,
            solid = solid,
            handle_css = handle_css,
            val = esc(&r.value_text),
            pct = esc(&r.share),
        ));
        css.push_str(&format!(
            ".row:nth-child({}) .grid{{z-index:0}}.row:nth-child({}) .bar{{z-index:1}}.row:nth-child({}) .handle{{z-index:2}}",
            i + 1,
            i + 1,
            i + 1
        ));
    }
    let kpis = if info.kpis.is_empty() {
        String::new()
    } else {
        let cells: String = info
            .kpis
            .iter()
            .map(|(v, l, hi)| {
                format!(
                    "<div class='kpi'><div class='kpi-v{}'>{}</div><div class='kpi-l'>{}</div></div>",
                    if *hi { " accent" } else { "" },
                    esc(v),
                    esc(l)
                )
            })
            .collect();
        format!("<div class='kpis'>{cells}</div>")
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
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div>{}{}<div class='rows'>{}</div>{}{}\
         <div class='foot'><span>北京时间自然日口径 · 排除机器人自身</span><span>{}</span></div>{}",
        doc_open(width, height, theme, font_override),
        css,
        esc(&info.title),
        esc(&info.subtitle),
        kpis,
        if rows.is_empty() { "" } else { "<div class='section'>排行明细</div>" },
        body_rows,
        empty,
        notes,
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
    let height = 340u32;
    let total: i64 = types.iter().map(|(_, _, v)| *v).sum();
    let mut strip = String::new();
    let mut cards = String::new();
    for (key, label, val) in types {
        let solid = type_color(key);
        let track = type_track(key);
        let pct = if total > 0 {
            *val as f64 * 100.0 / total as f64
        } else {
            0.0
        };
        if pct > 0.0 && *val > 0 {
            strip.push_str(&format!(
                "<div style='width:{:.2}%;background:{}'></div>",
                pct, solid
            ));
        }
        let icon = label.chars().next().unwrap_or('·');
        cards.push_str(&format!(
            "<div class='tc' style='border-color:{line}'><div class='ico' style='background:{track};color:{solid}'>{icon}</div>\
             <div class='tl'>{label}</div><div class='tv'>{val}</div><div class='tp'>{pct}</div></div>",
            line = theme.line,
            track = track,
            solid = solid,
            icon = esc(&icon.to_string()),
            label = esc(label),
            val = fmt_num(*val),
            pct = fmt_pct(*val, total),
        ));
    }
    let css = theme_css(
        theme,
        "\
        .strip{{display:flex;height:26px;border-radius:13px;overflow:hidden;background:{track};margin-top:18px}}\
        .cards{{display:grid;grid-template-columns:repeat(6,1fr);gap:9px;margin-top:16px}}\
        .tc{{background:{surface};border:1px solid {line};border-radius:16px;padding:14px 8px;text-align:center}}\
        .ico{{width:40px;height:40px;border-radius:13px;margin:0 auto 9px;display:flex;align-items:center;justify-content:center;font-size:18px;font-weight:750}}\
        .tl{{font-size:12px;color:{sub};font-weight:620;white-space:nowrap}}\
        .tv{{font-size:21px;font-weight:760;margin-top:4px;color:{ink}}}\
        .tp{{font-size:11px;color:{sub};margin-top:2px}}",
    );
    let html = format!(
        "{}<style>{}</style><div class='head'><div class='title'>{}</div><div class='brand'>知微 · 统计</div></div>\
         <div class='sub'>{}</div><div class='strip'>{}</div><div class='cards'>{}</div>\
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
    let chart_h = (height as f64 - head_h as f64 - cells_h as f64 - pad_t - pad_b - 24.0)
        .max(150.0);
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
    let x_at = |i: usize| -> f64 {
        pad_l + if n <= 1 {
            chart_w / 2.0
        } else {
            i as f64 * chart_w / (n - 1) as f64
        }
    };
    let y_at = |v: f64, top: f64| -> f64 {
        pad_t + chart_h - (v / top.max(1e-9)).clamp(0.0, 1.0) * chart_h
    };
    let mut svg = String::new();
    const STEPS: usize = 4;
    for k in 0..=STEPS {
        let y = pad_t + k as f64 * chart_h / STEPS as f64;
        svg.push_str(&format!(
            "<line x1='{:.1}' y1='{:.1}' x2='{:.1}' y2='{:.1}' stroke='{}' stroke-width='1'/>",
            pad_l,
            y,
            pad_l + chart_w,
            y,
            theme.line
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
    let max_ticks = 7usize;
    let every = (n + max_ticks - 1) / max_ticks;
    let every = every.max(1);
    for (i, lb) in labels.iter().enumerate() {
        if i % every == 0 || i + 1 == n {
            let x = x_at(i);
            let short = if lb.len() > 10 { &lb[lb.len() - 5..] } else { lb.as_str() };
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
            let anchor = if x > pad_l + chart_w * 0.8 { "end" } else if x < pad_l + 30.0 { "start" } else { "middle" };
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
    let colors = [
        theme.accent.to_string(),
        theme.mint.to_string(),
        oklch(0.5, 0.14, 25.0),
        oklch(0.46, 0.12, 275.0),
        oklch(0.46, 0.11, 150.0),
        oklch(0.52, 0.13, 55.0),
        oklch(0.5, 0.13, 330.0),
    ];
    let mut list: Vec<(&str, i64)> = words
        .iter()
        .filter(|(w, c)| !w.trim().is_empty() && *c > 0)
        .map(|(w, c)| (w.as_str(), *c))
        .take(46)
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
        let norm = ((*weight as f64).ln() - min_w.ln())
            / ((max_w.ln() - min_w.ln()).max(0.001));
        let base_size = 13.5 + norm.clamp(0.0, 1.0) * 27.0;
        let vertical = word.chars().count() >= 2 && idx % 5 == 3;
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
                let color = &colors[idx % colors.len()];
                let weight_css = if idx < 3 { 780 } else if idx < 10 { 680 } else { 600 };
                let opacity = if idx < 20 { 1.0 } else { 0.86 };
                let transform = if vertical {
                    format!("translate({px:.1},{py:.1}) rotate(-90)")
                } else {
                    format!("translate({px:.1},{py:.1})")
                };
                items.push_str(&format!(
                    "<text transform='{transform}' text-anchor='middle' dominant-baseline='central' \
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
                Series { name: "我".into(), values: vec![3.0, 8.0], color: "#5346C7".into(), axis: "left" },
                Series { name: "本群".into(), values: vec![30.0, 80.0], color: "#0EA37A".into(), axis: "right" },
            ],
            &[("11".into(), "合计".into())],
            Some("↑ 12%".into()),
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
            value: 1234.0,
            value_text: "1,234".into(),
            detail: "100 字".into(),
            share: "42.1%".into(),
            is_me: true,
        }];
        for theme in THEMES {
            let (html, h) = bar_ranking_html(&theme, &info, &rows, 760, true, true, true, "");
            assert!(h >= 250, "height {h}");
            assert!(html.contains("1,234"), "missing value");
            assert!(html.contains("本人"), "missing self marker");
            assert!(html.contains(theme.paper), "missing paper {}", theme.paper);
        }
        let words = vec![("聊天".to_string(), 30), ("摸鱼".to_string(), 21), ("表情包".to_string(), 12)];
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
            notes: vec!["2 次提前解除，按实际时长算".into(), "1 次禁言还没结束，只算已过的那段".into()],
        };
        let names = ["山海有归期", "林间听雨", "阿澈", "半糖去冰", "折枝", "南风知我意", "老陈", "星野"];
        let counts = [2140, 1893, 1502, 1210, 988, 845, 702, 615];
        let colors = [("#5346C7", "#EEF0FF"), ("#0EA37A", "#E6F8F2"), ("#C2557A", "#FFF0F5"), ("#B07A12", "#FFF7E5"), ("#2F7FBF", "#EAF4FF"), ("#7A5AD6", "#F2EEFF"), ("#3E8E5A", "#ECF8EF"), ("#C26B2E", "#FFF1E8")];
        let rows: Vec<BarRow> = names.iter().zip(counts.iter()).zip(colors.iter()).enumerate().map(|(i, ((n, c), (bg, fg)))| BarRow {
            rank: i + 1,
            name: (*n).into(),
            avatar_url: Some(avatar_uri(&n.chars().next().unwrap().to_string(), bg, fg)),
            value: *c as f64,
            value_text: fmt_num(*c),
            detail: format!("{} 字 · {} 文本 · {} 表情", fmt_num(c * 7), fmt_num(c * 5), fmt_num(c / 4)),
            share: fmt_pct(*c, 12486),
            is_me: i == 2,
        }).collect();
        let labels: Vec<String> = (22..=28).map(|d| format!("2026-12-{d}")).collect();
        let vals: Vec<f64> = vec![980.0, 1340.0, 2410.0, 1880.0, 2120.0, 1760.0, 1996.0];
        let series = vec![Series { name: "消息量".into(), values: vals.clone(), color: "#5346C7".into(), axis: "left" }];
        let types = [("text", "文本", 8420i64), ("image", "图片", 1640), ("voice", "语音", 520), ("video", "视频", 210), ("anim_emoji", "动画表情", 1380), ("face", "表情", 2316)];
        let words: Vec<(String, i64)> = vec![
            ("周末", 64), ("摸鱼", 58), ("原神", 47), ("外卖", 39), ("哈哈", 36), ("考试", 31), ("steam", 28),
            ("猫猫", 26), ("加班", 24), ("奶茶", 22), ("王者", 20), ("电脑", 19), ("好看", 18), ("群主", 16),
            ("睡觉", 15), ("放假", 14), ("聚餐", 13), ("剧情", 12), ("显卡", 12), ("露营", 11),
            ("打工", 10), ("游戏", 10), ("下午茶", 9), ("地铁", 9), ("下雨", 8), ("回家", 8),
        ].into_iter().map(|(w, c)| (w.to_string(), c)).collect();
        for theme in THEMES {
            let (bar, bh) = bar_ranking_html(&theme, &info, &rows, 760, true, true, true, "");
            fs::write(dir.join(format!("{}-bar.html", theme.name)), &bar).unwrap();
            let (line, lh) = line_chart_html(&theme, &info, &labels, &series, &[], None, 760, 430, "", "");
            fs::write(dir.join(format!("{}-line.html", theme.name)), &line).unwrap();
            let (ty, th) = type_cards_html(&theme, &info, &types, 760, "");
            fs::write(dir.join(format!("{}-types.html", theme.name)), &ty).unwrap();
            let (mine, mh) = line_chart_html(&theme, &ChartInfo {
                title: "本群我的近7天发言走势".into(), subtitle: "我的占比 12.3% · 本群总量 2,140 条".into(),
                kpis: vec![], notes: vec![],
            }, &labels, &[
                Series { name: "我".into(), values: vec![12.0, 18.0, 46.0, 22.0, 35.0, 20.0, 31.0], color: theme.accent.into(), axis: "left" },
                Series { name: "本群".into(), values: vals.clone(), color: theme.mint.into(), axis: "right" },
            ], &[("184 条".into(), "合计".into()), ("6 / 7 天".into(), "活跃".into()),
                ("46 条".into(), "高峰 12-24".into()), ("第 3 / 38".into(), "本群排名 · 占 12.3%".into())],
                Some("较上周同期 +18%".into()), 760, 470, "", "北京时间自然日对齐 · 独立刻度双轴");
            fs::write(dir.join(format!("{}-mine.html", theme.name)), &mine).unwrap();
            let (wc, wh) = wordcloud_html(&theme, "本群近7天发言 · 热词", "26 个热词 · 高频：周末、摸鱼、原神", &words, 760, "", "jieba 分词 · 停用词过滤");
            fs::write(dir.join(format!("{}-wc.html", theme.name)), &wc).unwrap();
            println!("{} bar={} line={} types={} mine={} wc={}", theme.name, bh, lh, th, mh, wh);
        }
    }
}
