//! Lumen Folio 2030 · 设计令牌（三层：原始色 → 语义角色 → 组件别名）。
//!
//! 语义角色只有一张表：`Palette`。组件层不直接写色值，一律从 `Theme::pal`
//! 取角色；明暗两套全部通过 WCAG 2.2 AA（正文 ≥ 4.5:1，图标/图形 ≥ 3:1），
//! 由单元测试锁死。

/// 直通 8-bit sRGB 颜色（非预乘）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn hex(v: u32) -> Self {
        Self {
            r: ((v >> 16) & 0xff) as u8,
            g: ((v >> 8) & 0xff) as u8,
            b: (v & 0xff) as u8,
            a: 255,
        }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn with_a(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// 把自身（带 alpha）叠在 `dst` 上，返回不透明结果；仅用于派生色。
    pub fn over(self, dst: Rgba) -> Rgba {
        let sa = self.a as u32;
        let da = dst.a as u32;
        let out_a = sa + da * (255 - sa) / 255;
        if out_a == 0 {
            return Rgba::rgba(0, 0, 0, 0);
        }
        let mix = |s: u8, d: u8| -> u8 {
            let num = s as u32 * sa * 255 + d as u32 * da * (255 - sa);
            (num / out_a / 255).min(255) as u8
        };
        Rgba::rgba(
            mix(self.r, dst.r),
            mix(self.g, dst.g),
            mix(self.b, dst.b),
            out_a as u8,
        )
    }

    /// CSS 文本形式（`#rrggbb` 或 `rgba(...)`），供 HTML 镜像/舞台复用。
    pub fn css(self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!(
                "rgba({},{},{},{:.3})",
                self.r,
                self.g,
                self.b,
                self.a as f32 / 255.0
            )
        }
    }

    /// 相对亮度（WCAG 2.x）。
    pub fn luminance(self) -> f64 {
        fn ch(v: u8) -> f64 {
            let v = v as f64 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * ch(self.r) + 0.7152 * ch(self.g) + 0.0722 * ch(self.b)
    }

    /// WCAG 对比度（假设两者不透明）。
    pub fn contrast(self, other: Rgba) -> f64 {
        let a = self.luminance();
        let b = other.luminance();
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Sans,
    Serif,
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Day,
    Night,
}

/// 语义色调四件套：强调条 / 文字 / 柔底 / 边线。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToneColors {
    pub bar: Rgba,
    pub fg: Rgba,
    pub bg: Rgba,
    pub line: Rgba,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneRole {
    Accent,
    Info,
    Success,
    Warn,
    Danger,
    Neutral,
}

/// 语义角色表（组件唯一取色入口）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub is_dark: bool,
    /// 画布纸面（卡片外）
    pub paper: Rgba,
    /// 卡面
    pub sheet: Rgba,
    /// 内嵌面板（well）
    pub well: Rgba,
    /// 强内嵌（表头、计数胶囊）
    pub well_strong: Rgba,
    pub ink: Rgba,
    pub ink_muted: Rgba,
    pub ink_faint: Rgba,
    pub hairline: Rgba,
    pub hairline_soft: Rgba,
    pub accent: Rgba,
    pub accent_strong: Rgba,
    pub accent_soft: Rgba,
    pub accent_tint: Rgba,
    pub on_accent_tint: Rgba,
    pub accent_line: Rgba,
    pub on_accent: Rgba,
    /// 朱砂印（极少面积：卷号、印章）
    pub seal: Rgba,
    pub on_seal: Rgba,
    pub inverse: Rgba,
    pub inverse_ink: Rgba,
    pub inverse_faint: Rgba,
    pub inverse_line: Rgba,
    pub shadow: Rgba,
    /// 代码高亮（夜墨底板专用）
    pub code_kw: Rgba,
    pub code_str: Rgba,
    pub code_num: Rgba,
    pub code_com: Rgba,
    pub code_punct: Rgba,
    pub code_lang: Rgba,
    pub info: ToneColors,
    pub success: ToneColors,
    pub warn: ToneColors,
    pub danger: ToneColors,
    pub neutral: ToneColors,
}

impl Palette {
    pub const DAY: Palette = Palette {
        is_dark: false,
        paper: Rgba::hex(0xEBE7DD),
        sheet: Rgba::hex(0xFFFDF8),
        well: Rgba::hex(0xF6F2E9),
        well_strong: Rgba::hex(0xEAE4D6),
        ink: Rgba::hex(0x14161A),
        ink_muted: Rgba::hex(0x474D59),
        ink_faint: Rgba::hex(0x636976),
        hairline: Rgba::hex(0xDDD6C8),
        hairline_soft: Rgba::rgba(20, 22, 26, 22),
        accent: Rgba::hex(0x0A7A5A),
        accent_strong: Rgba::hex(0x075C45),
        accent_soft: Rgba::hex(0xE2F2EB),
        accent_tint: Rgba::hex(0xC5E8DB),
        on_accent_tint: Rgba::hex(0x063B2C),
        accent_line: Rgba::hex(0x9BD4C1),
        on_accent: Rgba::hex(0xFFFFFF),
        seal: Rgba::hex(0xA83324),
        on_seal: Rgba::hex(0xFFF8F2),
        inverse: Rgba::hex(0x11161D),
        inverse_ink: Rgba::hex(0xE9EDF3),
        inverse_faint: Rgba::hex(0x96A2B2),
        inverse_line: Rgba::rgba(233, 237, 243, 26),
        shadow: Rgba::rgba(20, 22, 26, 20),
        code_kw: Rgba::hex(0x7FE3B8),
        code_str: Rgba::hex(0xEFC97F),
        code_num: Rgba::hex(0x9DC2FF),
        code_com: Rgba::hex(0x8B97A7),
        code_punct: Rgba::hex(0xAEB8C6),
        code_lang: Rgba::hex(0x7FE3B8),
        info: ToneColors {
            bar: Rgba::hex(0x1F5FBF),
            fg: Rgba::hex(0x17449A),
            bg: Rgba::hex(0xEDF3FB),
            line: Rgba::hex(0xC5D6F1),
        },
        success: ToneColors {
            bar: Rgba::hex(0x177347),
            fg: Rgba::hex(0x0E5735),
            bg: Rgba::hex(0xE7F3EB),
            line: Rgba::hex(0xB7DEC6),
        },
        warn: ToneColors {
            bar: Rgba::hex(0xA2620F),
            fg: Rgba::hex(0x7C4708),
            bg: Rgba::hex(0xFBF1DA),
            line: Rgba::hex(0xE8CE98),
        },
        danger: ToneColors {
            bar: Rgba::hex(0xC02834),
            fg: Rgba::hex(0x9A1822),
            bg: Rgba::hex(0xFBEAEC),
            line: Rgba::hex(0xEEBEC3),
        },
        neutral: ToneColors {
            bar: Rgba::hex(0x6A707C),
            fg: Rgba::hex(0x14161A),
            bg: Rgba::hex(0xF6F2E9),
            line: Rgba::hex(0xDDD6C8),
        },
    };

    pub const NIGHT: Palette = Palette {
        is_dark: true,
        paper: Rgba::hex(0x0C0F13),
        sheet: Rgba::hex(0x141920),
        well: Rgba::hex(0x1A2029),
        well_strong: Rgba::hex(0x242B37),
        ink: Rgba::hex(0xF2F4F7),
        ink_muted: Rgba::hex(0xB4BCC8),
        ink_faint: Rgba::hex(0x909AA9),
        hairline: Rgba::hex(0x2B3340),
        hairline_soft: Rgba::rgba(242, 244, 247, 20),
        accent: Rgba::hex(0x46D9A0),
        accent_strong: Rgba::hex(0x86EDC2),
        accent_soft: Rgba::hex(0x103327),
        accent_tint: Rgba::hex(0x0E3D30),
        on_accent_tint: Rgba::hex(0xB8F5DC),
        accent_line: Rgba::hex(0x1F5847),
        on_accent: Rgba::hex(0x04281D),
        seal: Rgba::hex(0xE8836C),
        on_seal: Rgba::hex(0x1F0B07),
        inverse: Rgba::hex(0x0A0D12),
        inverse_ink: Rgba::hex(0xE9EDF3),
        inverse_faint: Rgba::hex(0x8E9AAA),
        inverse_line: Rgba::rgba(233, 237, 243, 22),
        shadow: Rgba::rgba(0, 0, 0, 110),
        code_kw: Rgba::hex(0x7FE3B8),
        code_str: Rgba::hex(0xEFC97F),
        code_num: Rgba::hex(0x9DC2FF),
        code_com: Rgba::hex(0x8B97A7),
        code_punct: Rgba::hex(0xAEB8C6),
        code_lang: Rgba::hex(0x7FE3B8),
        info: ToneColors {
            bar: Rgba::hex(0x7FB2FF),
            fg: Rgba::hex(0xA9C9FF),
            bg: Rgba::hex(0x12233B),
            line: Rgba::hex(0x27456E),
        },
        success: ToneColors {
            bar: Rgba::hex(0x5FD68A),
            fg: Rgba::hex(0x9FE7B8),
            bg: Rgba::hex(0x0F2A1C),
            line: Rgba::hex(0x22543A),
        },
        warn: ToneColors {
            bar: Rgba::hex(0xF0B34A),
            fg: Rgba::hex(0xF7C873),
            bg: Rgba::hex(0x2F230D),
            line: Rgba::hex(0x5C441A),
        },
        danger: ToneColors {
            bar: Rgba::hex(0xFB7D84),
            fg: Rgba::hex(0xFF9AA0),
            bg: Rgba::hex(0x35151A),
            line: Rgba::hex(0x6B2A31),
        },
        neutral: ToneColors {
            bar: Rgba::hex(0x8792A2),
            fg: Rgba::hex(0xF2F4F7),
            bg: Rgba::hex(0x1A2029),
            line: Rgba::hex(0x2B3340),
        },
    };

    pub fn tone(&self, role: ToneRole) -> ToneColors {
        match role {
            ToneRole::Accent => ToneColors {
                bar: self.accent,
                fg: self.accent_strong,
                bg: self.accent_soft,
                line: self.accent_line,
            },
            ToneRole::Info => self.info,
            ToneRole::Success => self.success,
            ToneRole::Warn => self.warn,
            ToneRole::Danger => self.danger,
            ToneRole::Neutral => self.neutral,
        }
    }
}

/// 主题（当前只有明暗两套纸面；未来可挂皮肤）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub pal: Palette,
}

impl Theme {
    pub const fn day() -> Self {
        Self { pal: Palette::DAY }
    }

    pub const fn night() -> Self {
        Self { pal: Palette::NIGHT }
    }

    pub const fn by(dark: bool) -> Self {
        if dark { Self::night() } else { Self::day() }
    }
}

// —— 版式尺度（4px 基准网格；逻辑像素 = CSS px @480 版心） ——

/// 版心宽度（与历史保持一致，聊天窗口按 480 渲染）。
pub const CARD_WIDTH: f32 = 480.0;
/// 画布留白（纸面到卡片）
pub const SHOT_PAD: f32 = 12.0;
/// 卡片内边距：上 / 左右 / 下
pub const PAD_TOP: f32 = 15.0;
pub const PAD_X: f32 = 20.0;
pub const PAD_BOTTOM: f32 = 12.0;
/// 卡片圆角与右下微切角（FOLIO 签名）
pub const CARD_RADIUS: f32 = 24.0;
pub const CARD_CUT: f32 = 14.0;
/// 正文栏宽度 = 480 - 2*12 - 2*20
pub const CONTENT_X: f32 = SHOT_PAD + PAD_X;
pub const CONTENT_W: f32 = CARD_WIDTH - 2.0 * SHOT_PAD - 2.0 * PAD_X;

/// 字阶（逻辑 px）。禁用小于 10.5 的字号（审计硬约束）。
pub mod fs {
    pub const HERO: f32 = 29.0;
    pub const HERO_LONG: f32 = 25.0;
    pub const HERO_TINY: f32 = 22.0;
    pub const SUB: f32 = 14.0;
    pub const SEC: f32 = 16.5;
    pub const BODY: f32 = 15.0;
    pub const BODY_SM: f32 = 14.0;
    pub const NOTE: f32 = 13.0;
    pub const NOTE_SM: f32 = 12.0;
    pub const MICRO: f32 = 11.0;
    pub const MICRO_XS: f32 = 10.5;
    pub const CODE: f32 = 12.5;
    pub const CODE_SM: f32 = 11.5;
    pub const MONO_LABEL: f32 = 10.5;
    /// 行内代码相对正文的比例
    pub const CODE_SCALE: f32 = 0.875;
}

pub mod lh {
    pub const HERO: f32 = 1.24;
    pub const BODY: f32 = 1.72;
    pub const MD: f32 = 1.7;
    pub const NOTE: f32 = 1.56;
    pub const TIGHT: f32 = 1.42;
    pub const CODE: f32 = 1.68;
}

/// 间距圆角尺度
pub mod r {
    pub const BLOCK: f32 = 14.0;
    pub const CTRL: f32 = 10.0;
    pub const CHIP: f32 = 7.0;
    pub const FULL: f32 = 999.0;
}
