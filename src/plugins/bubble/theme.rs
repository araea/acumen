//! 气泡的样式、配色与字面。
//!
//! 三样各自独立，能任意组合：样式管形状（圆角、尾巴、阴影），配色管颜色，
//! 字面管字体。配色表是手挑的，每一组都过了 WCAG AA：正文对气泡底 ≥ 4.5:1，
//! 时间与名字对纸面 ≥ 4.5:1，首字头像的字对头像底 ≥ 4.5:1。`cargo test`
//! 会把全部组合再算一遍，改了色值没改注释也会被拦下。
//!
//! 自定义颜色只覆盖用户真的填了的那几项，没填的仍走主题；覆盖之后同样要过
//! 对比度这一道，不让人一不小心调出一张读不清的图。

use chrono::Timelike;

/// 一整套配色。字段都是 `#rrggbb` 的静态字符串，运行时只在拼 CSS 变量时用。
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub bg: &'static str,
    pub bg2: &'static str,
    pub ink: &'static str,
    pub page: &'static str,
    pub page2: &'static str,
    pub meta: &'static str,
    pub stroke: &'static str,
    pub accent: &'static str,
}

/// 可选样式：id、中文名、一句话说明。
pub const STYLES: &[(&str, &str, &str)] = &[
    ("soft", "柔和", "大圆角、小尾巴、极浅的投影，最像日常聊天"),
    ("sharp", "利落", "小圆角、细描边，像一条说清就走的通知"),
    ("flat", "扁平", "没有尾巴也没有阴影，只留下颜色与字"),
    ("outline", "描边", "气泡内几乎透明，用一圈线把话框住"),
    ("glass", "琉璃", "同色系渐变与高光边，适合深色主题"),
    ("pure", "纯净", "只有气泡：没有尾巴、阴影、时间、名字与头像，留白最紧，字占满整张图"),
];

/// 可选配色。
pub const THEMES: &[Theme] = &[
    Theme {
        id: "jade",
        name: "青玉",
        bg: "#dcefdc",
        bg2: "#d2e9d5",
        ink: "#122a17",
        page: "#f3f8f2",
        page2: "#e8f2e5",
        meta: "#43664a",
        stroke: "#b8d4bb",
        accent: "#2f6b40",
    },
    Theme {
        id: "indigo",
        name: "靛青",
        bg: "#e0e0f8",
        bg2: "#d6d8f4",
        ink: "#1e2140",
        page: "#f6f5fd",
        page2: "#ecebf8",
        meta: "#565a7d",
        stroke: "#c3c5e8",
        accent: "#545c8c",
    },
    Theme {
        id: "sky",
        name: "天青",
        bg: "#d8ecfa",
        bg2: "#cfe6f7",
        ink: "#102a3a",
        page: "#f2f8fc",
        page2: "#e8f2fa",
        meta: "#41657a",
        stroke: "#b7d4e6",
        accent: "#2f6a8a",
    },
    Theme {
        id: "sakura",
        name: "樱",
        bg: "#f9dfe4",
        bg2: "#f6d5dd",
        ink: "#3a1720",
        page: "#fdf6f7",
        page2: "#f9edf0",
        meta: "#7a4a56",
        stroke: "#e7c1c9",
        accent: "#9a4b60",
    },
    Theme {
        id: "sand",
        name: "沙",
        bg: "#f3e3c8",
        bg2: "#eedcbd",
        ink: "#33260f",
        page: "#fbf7f0",
        page2: "#f6efe3",
        meta: "#6b5837",
        stroke: "#ddc9a6",
        accent: "#8a6a32",
    },
    Theme {
        id: "ink",
        name: "墨",
        bg: "#262a34",
        bg2: "#2c313d",
        ink: "#f2f3f7",
        page: "#14161b",
        page2: "#1b1e25",
        meta: "#a7acbb",
        stroke: "#3b4150",
        accent: "#aeb6d6",
    },
    Theme {
        id: "mono",
        name: "素",
        bg: "#ffffff",
        bg2: "#f7f7f7",
        ink: "#1a1a1a",
        page: "#f5f5f5",
        page2: "#ededed",
        meta: "#5c5c5c",
        stroke: "#d6d6d6",
        accent: "#3a3a3a",
    },
];

/// 可选字面：id、中文名。
pub const FONTS: &[(&str, &str)] = &[
    ("sans", "黑体"),
    ("serif", "宋体"),
    ("hei", "汉仪中黑"),
    ("fangsong", "仿宋"),
    ("mono", "等宽"),
];

pub fn style_name(id: &str) -> &'static str {
    STYLES
        .iter()
        .find(|(key, _, _)| *key == id)
        .map(|(_, name, _)| *name)
        .unwrap_or(id_static(id))
}

/// 没登记的值原样返回需要一个静态引用；调用方只在展示用名称时用它。
fn id_static(id: &str) -> &'static str {
    match id {
        "soft" => "柔和",
        "sharp" => "利落",
        "flat" => "扁平",
        "outline" => "描边",
        "glass" => "琉璃",
        "pure" => "纯净",
        _ => "未知",
    }
}

pub fn theme_name(id: &str) -> &'static str {
    find_theme(id).map_or("未知", |theme| theme.name)
}

pub fn font_name(id: &str) -> &'static str {
    FONTS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, name)| *name)
        .unwrap_or("未知")
}

pub fn find_theme(id: &str) -> Option<&'static Theme> {
    let id = match id {
        "auto" => theme_at(now_hour()),
        other => other,
    };
    THEMES.iter().find(|theme| theme.id == id)
}

/// `auto` 的取法：北京时间 6 点到 18 点用青玉，其余时间用墨。
/// 只按钟点，不按系统暗色设置——出图发进群里，跟谁的手机是什么模式无关。
pub fn theme_at(hour: u32) -> &'static str {
    if (6..18).contains(&hour) {
        "jade"
    } else {
        "ink"
    }
}

fn now_hour() -> u32 {
    crate::clock::beijing_now().hour()
}

/// 样式与配色、字面的别名：指令里写中文也认。
pub fn normalize_style(value: &str) -> Option<&'static str> {
    let value = value.trim().to_ascii_lowercase();
    STYLES
        .iter()
        .find(|(id, name, _)| *id == value || name.to_ascii_lowercase() == value)
        .map(|(id, _, _)| *id)
        .or(match value.as_str() {
            "soft" | "柔和" | "圆" | "自然" => Some("soft"),
            "sharp" | "利落" | "硬" | "清爽" => Some("sharp"),
            "flat" | "扁平" | "平" => Some("flat"),
            "outline" | "描边" | "线" => Some("outline"),
            "glass" | "琉璃" | "玻璃" => Some("glass"),
            "pure" | "纯净" | "极简" | "纯" | "简洁" => Some("pure"),
            _ => None,
        })
}

pub fn normalize_theme(value: &str) -> Option<&'static str> {
    let value = value.trim().to_ascii_lowercase();
    if value == "auto" || value == "自动" {
        return Some("auto");
    }
    THEMES
        .iter()
        .find(|theme| theme.id == value || theme.name.to_ascii_lowercase() == value)
        .map(|theme| theme.id)
        .or(match value.as_str() {
            "青玉" | "绿" | "翡翠" => Some("jade"),
            "靛青" | "靛" | "蓝" => Some("indigo"),
            "天青" | "天空" => Some("sky"),
            "樱" | "粉" | "樱花" => Some("sakura"),
            "沙" | "米" | "暖" => Some("sand"),
            "墨" | "夜" | "暗" | "dark" => Some("ink"),
            "素" | "白" | "灰" | "mono" => Some("mono"),
            _ => None,
        })
}

pub fn normalize_font(value: &str) -> Option<&'static str> {
    let value = value.trim().to_ascii_lowercase();
    FONTS
        .iter()
        .find(|(id, name)| *id == value || name.to_ascii_lowercase() == value)
        .map(|(id, _)| *id)
        .or(match value.as_str() {
            "黑体" | "黑" | "无衬线" => Some("sans"),
            "宋体" | "宋" | "衬线" => Some("serif"),
            "汉仪" | "中黑" => Some("hei"),
            "仿宋" => Some("fangsong"),
            "等宽" | "代码" => Some("mono"),
            _ => None,
        })
}

/// CSS 里的字面栈。本机装了什么就落到什么，链末端总有系统无衬线字体兜底。
pub fn font_stack(id: &str) -> &'static str {
    match id {
        "serif" => "'Noto Serif CJK SC', 'OPPO Serif SC', 'Songti SC', 'STSong', 'SimSun', serif",
        "hei" => "'HYZhongHei', '汉仪中黑', 'MiSans', var(--md-font-plain)",
        "fangsong" => "'FZZWXBTOT_Uni', 'FangSong', 'STFangsong', var(--md-font-plain)",
        "mono" => "var(--md-font-mono)",
        _ => "var(--md-font-plain)",
    }
}

/// 炫彩渐变的三档：关、主题内轻微变化、更明显的同色系变化。
/// 字色与时间色始终不动，只挪气泡底、纸面与强调色，挪完再过一遍对比度。
pub const GRADIENTS: &[(&str, &str)] = &[
    ("off", "关闭"),
    ("theme", "主题内"),
    ("vivid", "炫彩"),
];

pub fn gradient_name(id: &str) -> &'static str {
    GRADIENTS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, name)| *name)
        .unwrap_or("主题内")
}

pub fn normalize_gradient(value: &str) -> Option<&'static str> {
    let value = value.trim().to_ascii_lowercase();
    GRADIENTS
        .iter()
        .find(|(id, name)| *id == value || *name == value.as_str())
        .map(|(id, _)| *id)
        .or(match value.as_str() {
            "off" | "关" | "关闭" | "none" | "disable" => Some("off"),
            "theme" | "主题" | "主题内" | "默认" | "on" | "开" => Some("theme"),
            "vivid" | "炫彩" | "鲜艳" | "强" | "prism" => Some("vivid"),
            _ => None,
        })
}

/// 尾巴朝哪边、要不要画。一张图只能有一个方向，所以它只可能对上其中一边：
/// `right`（气泡在对话框右边）是自己那份，`left` 是群里别人看到的样子。
pub const TAILS: &[(&str, &str, &str)] = &[
    ("right", "朝右", "自己的视角：自己那份看着正常，群友那份像镜像"),
    ("left", "朝左", "群友的视角：别人看着正常，自己那份像镜像"),
    ("none", "不画", "两边都不别扭，气泡像一个干净的圆角框"),
];

pub fn tail_name(id: &str) -> &'static str {
    TAILS
        .iter()
        .find(|(key, _, _)| *key == id)
        .map(|(_, name, _)| *name)
        .unwrap_or("朝右")
}

pub fn normalize_tail(value: &str) -> Option<&'static str> {
    let value = value.trim().to_ascii_lowercase();
    TAILS
        .iter()
        .find(|(id, name, _)| *id == value || name.to_ascii_lowercase() == value)
        .map(|(id, _, _)| *id)
        .or(match value.as_str() {
            "右" | "右边" | "自己" | "自己的视角" | "after" | "end" => Some("right"),
            "左" | "左边" | "群友" | "别人" | "对方的视角" | "before" | "start" => Some("left"),
            "无" | "没有" | "关" | "off" | "无尾" => Some("none"),
            _ => None,
        })
}

/// 一条消息配一组同色系的颜色。`seed` 决定这一次的整体色相偏移，`index` 让同一张图里
/// 的几条气泡各差一小步；两条消息内容不同或时间不同，`seed` 就不同。
pub fn gradient_palette(base: &Palette, mode: &str, seed: u64, index: usize) -> Palette {
    if mode == "off" {
        return base.clone();
    }
    let vivid = mode == "vivid";
    let span = if vivid { 42.0 } else { 18.0 };
    let step = if vivid { 15.0 } else { 7.0 };
    let base_shift = (pseudo(seed, 1) * 2.0 - 1.0) * span;
    let shift = base_shift + index as f64 * step;
    let sat = 1.0 + (pseudo(seed, 2) * 2.0 - 1.0) * if vivid { 0.2 } else { 0.1 };
    let light = (pseudo(seed, 3) * 2.0 - 1.0) * if vivid { 0.055 } else { 0.03 };
    let rotate = |color: &str, hue: f64, sat: f64, light: f64| {
        rotate_hsl(color, hue, sat, light).unwrap_or_else(|| color.to_string())
    };
    let bg = rotate(&base.bg, shift, sat, light);
    // 气泡内部那一段渐变也挪开一点，不然整颗气泡看着还是一块纯色。
    let bg2_shift = if vivid { step * 1.15 } else { step * 0.9 };
    let bg2_light = if vivid { 0.028 } else { 0.014 };
    let bg2 = rotate(&base.bg2, shift + bg2_shift, sat * if vivid { 1.06 } else { 1.02 }, light + bg2_light);
    let page = rotate(&base.page, shift * 0.55, 1.0 + (sat - 1.0) * 0.45, -light * 0.4);
    let page2 = rotate(&base.page2, shift * 0.55 + step * 0.25, 1.0 + (sat - 1.0) * 0.45, -light * 0.4 + 0.004);
    let stroke = rotate(&base.stroke, shift * 0.5, sat * 0.92, light * 0.4);
    let accent = rotate(&base.accent, shift * 0.8, sat, light * 0.5);
    let bg = readable_on(&bg, &base.ink, &base.bg);
    let bg2 = readable_on(&bg2, &base.ink, &base.bg2);
    let page = readable_on(&page, &base.meta, &base.page);
    let page2 = readable_on(&page2, &base.meta, &base.page2);
    let accent = readable_on(&accent, &page, &base.accent);
    Palette {
        bg,
        bg2,
        ink: base.ink.clone(),
        page,
        page2,
        meta: base.meta.clone(),
        stroke,
        accent,
    }
}

fn pseudo(seed: u64, salt: u64) -> f64 {
    let mut x = seed ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^= x >> 33;
    ((x >> 11) as f64) / ((1u64 << 53) as f64)
}

/// 把候选底色往「远离字色」的方向挪，直到对比度够为止；挪不到就退回主题原色。
/// 这一步是阅读舒适度的底线：炫彩只许挪色相，不许把字糊进背景里。
fn readable_on(candidate: &str, foreground: &str, fallback: &str) -> String {
    if contrast(foreground, candidate).is_some_and(|ratio| ratio >= 4.5) {
        return candidate.to_string();
    }
    let Some((h, s, mut l)) = rgb_to_hsl(candidate) else {
        return fallback.to_string();
    };
    let fg_light = luminance(foreground).unwrap_or(0.0) >= 0.5;
    for _ in 0..40 {
        l = if fg_light { l - 0.02 } else { l + 0.02 };
        l = l.clamp(0.0, 1.0);
        let next = hsl_to_hex(h, s, l);
        if contrast(foreground, &next).is_some_and(|ratio| ratio >= 4.5) {
            return next;
        }
        if l <= 0.0 || l >= 1.0 {
            break;
        }
    }
    fallback.to_string()
}

/// 只挪色相、彩度与明度，色系仍落在原来那一支里。单色主题（素、墨）挪动很小，
/// 这是有意的：它们的「炫彩」是明暗与灰阶的细微变化，不是彩虹。
fn rotate_hsl(color: &str, hue_delta: f64, saturation_mul: f64, lightness_delta: f64) -> Option<String> {
    let (h, s, l) = rgb_to_hsl(color)?;
    let h = (h + hue_delta).rem_euclid(360.0);
    let s = (s * saturation_mul).clamp(0.0, 1.0);
    let l = (l + lightness_delta).clamp(0.0, 1.0);
    Some(hsl_to_hex(h, s, l))
}

fn rgb_to_hsl(color: &str) -> Option<(f64, f64, f64)> {
    let (r, g, b) = parse_hex(color)?;
    let (r, g, b) = (f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return Some((0.0, 0.0, l));
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    Some((h.rem_euclid(360.0), s, l))
}

fn hsl_to_hex(h: f64, s: f64, l: f64) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match h.rem_euclid(360.0) {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", to(r), to(g), to(b))
}

/// 解析 `#rgb` / `#rrggbb` / `rrggbb`；返回 (r, g, b)。
pub fn parse_hex(text: &str) -> Option<(u8, u8, u8)> {
    let text = text.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    let expand = |short: &str| -> Option<String> {
        if short.len() != 3 || !short.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        Some(short.chars().flat_map(|c| [c, c]).collect())
    };
    let hex = if hex.len() == 3 {
        expand(hex)?
    } else if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        hex.to_string()
    } else {
        return None;
    };
    Some((
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ))
}

/// 统一写成 `#rrggbb`，拼进 CSS 之前过这一道。
pub fn normalize_hex(text: &str) -> Option<String> {
    parse_hex(text).map(|(r, g, b)| format!("#{r:02x}{g:02x}{b:02x}"))
}

fn channel_luminance(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn luminance(text: &str) -> Option<f32> {
    let (r, g, b) = parse_hex(text)?;
    Some(
        0.2126 * channel_luminance(r)
            + 0.7152 * channel_luminance(g)
            + 0.0722 * channel_luminance(b),
    )
}

/// WCAG 对比度，1.0 到 21.0。
pub fn contrast(a: &str, b: &str) -> Option<f32> {
    let (a, b) = (luminance(a)?, luminance(b)?);
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    Some((hi + 0.05) / (lo + 0.05))
}

/// 一组最终要用的颜色（十六进制字符串）。
#[derive(Clone, Debug)]
pub struct Palette {
    pub bg: String,
    pub bg2: String,
    pub ink: String,
    pub page: String,
    pub page2: String,
    pub meta: String,
    pub stroke: String,
    pub accent: String,
}

/// 覆盖项：空串表示仍用主题。
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    pub bubble: String,
    pub text: String,
    pub page: String,
    pub meta: String,
    pub accent: String,
    pub custom: bool,
}

impl Overrides {
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("bubble", self.bubble.as_str()),
            ("text", self.text.as_str()),
            ("page", self.page.as_str()),
            ("meta", self.meta.as_str()),
            ("accent", self.accent.as_str()),
        ]
        .into_iter()
        .filter(|(_, value)| !value.trim().is_empty())
    }

    /// 自定义色写错时，指出来是哪一项。
    pub fn check(&self) -> Result<(), String> {
        if !self.custom {
            return Ok(());
        }
        for (key, value) in self.iter() {
            if parse_hex(value).is_none() {
                return Err(format!("colors.{key} 应为 #rrggbb 或 #rgb"));
            }
        }
        Ok(())
    }
}

pub fn palette(theme: &Theme, overrides: &Overrides) -> Palette {
    let pick = |value: &str, fallback: &str| {
        normalize_hex(value)
            .filter(|_| overrides.custom)
            .unwrap_or_else(|| fallback.to_string())
    };
    let bg = pick(&overrides.bubble, theme.bg);
    let mut bg2 = pick(&overrides.bubble, theme.bg2);
    // 自定义底色只给了一个值时，让渐变的另一端也落在同一个色上，免得冒出主题的第二种颜色。
    if overrides.custom && normalize_hex(&overrides.bubble).is_some() {
        bg2 = bg.clone();
    }
    let page = pick(&overrides.page, theme.page);
    let mut page2 = pick(&overrides.page, theme.page2);
    if overrides.custom && normalize_hex(&overrides.page).is_some() {
        page2 = page.clone();
    }
    Palette {
        bg,
        bg2,
        ink: pick(&overrides.text, theme.ink),
        page,
        page2,
        meta: pick(&overrides.meta, theme.meta),
        stroke: theme.stroke.to_string(),
        accent: pick(&overrides.accent, theme.accent),
    }
}

/// 自定义颜色过一遍 WCAG AA：正文对气泡、时间对纸面、首字对头像底。
pub fn check_palette(palette: &Palette) -> Result<(), String> {
    let need = |what: &str, fg: &str, bg: &str| -> Result<(), String> {
        let ratio = contrast(fg, bg)
            .ok_or_else(|| format!("{what}的颜色写法读不出来（需要 #rrggbb）"))?;
        if ratio < 4.5 {
            return Err(format!(
                "{what}的对比度只有 {ratio:.1}:1，低于 WCAG AA 的 4.5:1；把字色调深或把底色调浅一些"
            ));
        }
        Ok(())
    };
    need("气泡文字对气泡底色", &palette.ink, &palette.bg)?;
    need("气泡文字对气泡渐变", &palette.ink, &palette.bg2)?;
    need("时间与名字对纸面", &palette.meta, &palette.page)?;
    need("首字头像对头像底色", &palette.page, &palette.accent)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_theme_passes_wcag_aa() {
        for theme in THEMES {
            let palette = palette(theme, &Overrides::default());
            check_palette(&palette).unwrap_or_else(|error| panic!("{}：{error}", theme.id));
        }
    }

    #[test]
    fn tails_are_forgiving_but_do_not_invent_directions() {
        assert_eq!(normalize_tail("右"), Some("right"));
        assert_eq!(normalize_tail("朝右"), Some("right"));
        assert_eq!(normalize_tail("left"), Some("left"));
        assert_eq!(normalize_tail("左"), Some("left"));
        assert_eq!(normalize_tail("群友"), Some("left"));
        assert_eq!(normalize_tail("不画"), Some("none"));
        assert_eq!(normalize_tail("none"), Some("none"));
        assert_eq!(normalize_tail("中间"), None);
        assert_eq!(normalize_tail(""), None);
        assert_eq!(tail_name("left"), "朝左");
    }

    #[test]
    fn auto_picks_a_readable_theme_at_any_hour() {
        for hour in 0..24 {
            let id = theme_at(hour);
            assert!(find_theme(id).is_some(), "{hour} 点落到了不存在的主题 {id}");
        }
        assert_eq!(theme_at(9), "jade");
        assert_eq!(theme_at(23), "ink");
        assert!(now_hour() < 24);
    }

    #[test]
    fn aliases_are_forgiving_but_do_not_invent_values() {
        assert_eq!(normalize_style("柔和"), Some("soft"));
        assert_eq!(normalize_style("SOFT"), Some("soft"));
        assert_eq!(normalize_style("不存在"), None);
        assert_eq!(normalize_theme("自动"), Some("auto"));
        assert_eq!(normalize_theme("墨"), Some("ink"));
        assert_eq!(normalize_font("宋体"), Some("serif"));
        assert_eq!(normalize_font("comic"), None);
    }

    #[test]
    fn gradient_off_is_the_theme_itself() {
        for theme in THEMES {
            let base = palette(theme, &Overrides::default());
            let same = gradient_palette(&base, "off", 12345, 3);
            assert_eq!(same.bg, base.bg);
            assert_eq!(same.page, base.page);
            assert_eq!(same.ink, base.ink);
        }
    }

    #[test]
    fn gradient_variants_stay_readable_for_every_theme_and_seed() {
        for theme in THEMES {
            let base = palette(theme, &Overrides::default());
            for mode in ["theme", "vivid"] {
                for seed in 0..12u64 {
                    for index in 0..5 {
                        let variant = gradient_palette(&base, mode, seed, index);
                        check_palette(&variant).unwrap_or_else(|error| {
                            panic!("{} / {mode} / seed {seed} / #{index}：{error}", theme.id)
                        });
                    }
                }
            }
        }
    }

    #[test]
    fn gradient_actually_moves_the_colour_inside_the_family() {
        let base = palette(&THEMES[0], &Overrides::default());
        let variant = gradient_palette(&base, "theme", 7, 1);
        assert_ne!(variant.bg, base.bg);
        assert_eq!(variant.ink, base.ink);
        assert_eq!(variant.meta, base.meta);
        // 不至于挪成另一种颜色：色相变化仍在青绿这一支的附近。
        let (base_h, _, _) = rgb_to_hsl(&base.bg).unwrap();
        let (var_h, _, _) = rgb_to_hsl(&variant.bg).unwrap();
        let delta = (var_h - base_h).abs().min(360.0 - (var_h - base_h).abs());
        assert!(delta <= 40.0, "色相挪了 {delta} 度，太远了");
    }

    #[test]
    fn hsl_round_trips_common_colours() {
        for hex in ["#dcefdc", "#14161b", "#ffffff", "#000000", "#545c8c", "#f9dfe4"] {
            let (h, s, l) = rgb_to_hsl(hex).unwrap();
            let again = hsl_to_hex(h, s, l);
            assert_eq!(parse_hex(&again), parse_hex(hex), "{hex} -> {again}");
        }
    }

    #[test]
    fn font_stacks_can_sit_inside_a_double_quoted_style_attribute() {
        for (id, _) in FONTS {
            let stack = font_stack(id);
            assert!(!stack.contains('"'), "{id} 的字面栈里不能有双引号：{stack}");
        }
    }

    #[test]
    fn hex_accepts_the_forms_people_actually_type() {
        assert_eq!(parse_hex("#fff"), Some((255, 255, 255)));
        assert_eq!(parse_hex("0a0b0c"), Some((10, 11, 12)));
        assert_eq!(parse_hex("#12"), None);
        assert_eq!(parse_hex("#gggggg"), None);
        assert_eq!(normalize_hex("#ABC").as_deref(), Some("#aabbcc"));
    }

    #[test]
    fn low_contrast_overrides_are_refused() {
        let overrides = Overrides {
            custom: true,
            text: "#eeeeee".into(),
            bubble: "#f5f5f5".into(),
            ..Default::default()
        };
        assert!(overrides.check().is_ok(), "写法本身是对的");
        let palette = palette(&THEMES[0], &overrides);
        assert!(check_palette(&palette).is_err(), "浅字压浅底该被拦下");
    }

    #[test]
    fn a_single_custom_color_does_not_leak_the_theme_gradient() {
        let overrides = Overrides {
            custom: true,
            bubble: "#123456".into(),
            ..Default::default()
        };
        let palette = palette(&THEMES[0], &overrides);
        assert_eq!(palette.bg, "#123456");
        assert_eq!(palette.bg2, "#123456");
    }
}
