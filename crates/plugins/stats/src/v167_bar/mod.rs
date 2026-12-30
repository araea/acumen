//! V1 v1.167.0 水平柱状条排行榜：原生直绘 PNG（不经过卡片模块 / 浏览器截图）。
//!
//! 几何、配色、排版与数据口径逐项对齐 v1.167.0
//! `src/plugins/stats/chart/renderer.rs::draw_bar_chart`：
//! 名次 → 头像 → 横条（浅色轨道 + 实色条 + 条尾把手）→ 数值 → 占比，
//! 标题居中、元信息行居中，前三名奖牌圈/榜首柔光与小皇冠。
//! 唯一的结构性改动是把渲染逻辑从旧单体 crate 搬进插件、并直接输出 PNG 字节，
//! 使横条榜脱离 Chromium 截图链路。

pub mod medal;
pub mod style;

use crate::v167_bar::style::{
    ColorScheme, TextConfig, draw_left_accent_bar, draw_rounded_rect, ensure_contrast,
    format_duration, format_percent, format_thousands, get_font_family, get_font_with_color,
    handle_tone, harmonize_theme, mix_with_color, on_bar_ink, overlay_image, rank_ink, track_tone,
    truncate_text_to_fit,
};
use chrono::Local;
use image::{RgbImage, RgbaImage};
use plotters::prelude::*;
use plotters::style::text_anchor::{HPos, Pos, VPos};
use std::sync::Arc;

/// 横条榜原生直绘的结果：PNG 字节与画布尺寸。
#[derive(Clone, Debug)]
pub struct BarPng {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// 图表生成不出来的原因：空态与故障分开。
#[derive(Debug)]
pub enum ChartError {
    NoData,
    Failed(String),
}

impl std::fmt::Display for ChartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoData => write!(f, "区间内没有数据"),
            Self::Failed(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for ChartError {}

impl From<String> for ChartError {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

impl From<&str> for ChartError {
    fn from(reason: &str) -> Self {
        Self::Failed(reason.to_string())
    }
}

/// 横条榜输入行（与 v1.167 `BarData` 对齐）。
#[derive(Clone)]
pub struct BarData {
    pub label: String,
    pub value: i64,
    pub avatar_img: Option<Arc<RgbaImage>>,
    pub theme_color: RGBColor,
    /// 数值后面跟的一小段补充（如禁言次数、字数榜的条数），与数值写在同一处。
    pub detail: Option<String>,
}

/// 横条榜渲染配置（V1 原版开关）。
#[derive(Clone, Debug)]
pub struct BarRenderConfig {
    pub font: TextConfig,
    /// 是否在色带上叠加 7 道等距构图参考线（默认 true，压在条上）。
    pub grid: bool,
    /// true：数值与占比紧跟条尾；false：右对齐成固定两列。
    pub value_follows_bar: bool,
    /// 是否绘制头像列（默认 true）。
    pub avatars: bool,
}

/// 用 catch_unwind 包住 plotters 绘制，防止缺字字体 panic 拖垮插件进程。
pub fn render_bar_png(
    config: &BarRenderConfig,
    title: &str,
    data: Vec<BarData>,
    unit: BarUnit,
    notes: &[String],
) -> Result<BarPng, ChartError> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        draw_bar_chart(config, title, data, unit, notes)
    })) {
        Ok(result) => result,
        Err(e) => {
            let msg = e
                .downcast_ref::<&str>()
                .map(ToString::to_string)
                .or_else(|| e.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown rendering error".to_string());
            Err(ChartError::Failed(format!("图表渲染失败：{msg}")))
        }
    }
}

fn encode_png(img: RgbImage) -> Result<Vec<u8>, ChartError> {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let (w, h) = img.dimensions();
    // Sub + Fast：20 行 2150×2648 约 14ms / ~0.7MB（Adaptive 约 20ms / 0.37MB）；
    // 无损 PNG，远低于宿主 9MiB 图片预算，优先保证聊天出图延迟。
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub)
        .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8)
        .map_err(|e| ChartError::Failed(format!("图片编码失败：{e}")))?;
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarUnit {
    Count,
    /// 文本字数：各人的字加起来有意义，写合计与占比。
    Chars,
    /// 累计的秒数：各人的数加起来有意义，写合计与占比。
    Duration,
    /// 每人名下最长的一次（秒）：这是纪录而不是份额，几个人的纪录相加没有意义，
    /// 所以不写合计与占比。
    Record,
}

impl BarUnit {
    fn value(&self, value: i64) -> String {
        match self {
            Self::Count => format_thousands(value),
            Self::Chars => format!("{} 字", format_thousands(value)),
            Self::Duration | Self::Record => format_duration(value),
        }
    }

    /// 数值能不能加总、算占比。
    fn is_share(&self) -> bool {
        !matches!(self, Self::Record)
    }

    /// 元信息行里的「合计」：次数带个「次」字，时长自己带单位；`notes` 是榜外要交代的事
    /// （比如有几次没记下时长），接在合计后面，免得读者把「没记下」当成「没发生」。
    fn total(&self, total: i64, notes: &[String]) -> String {
        let total = match self {
            Self::Count => format!("{} 次", format_thousands(total)),
            Self::Chars => format!("{} 字", format_thousands(total)),
            Self::Duration | Self::Record => format_duration(total),
        };
        notes
            .iter()
            .fold(total, |line, note| format!("{line} · {note}"))
    }
}

/// 一行的几何与配色：位置、条尾、以及从同一支色相里分出来的几个调子。
struct RowStyle {
    y: i32,
    bar_end_x: i32,
    bar: RGBColor,
    track: RGBColor,
    handle: RGBColor,
    name_ink: RGBColor,
    value_ink: RGBColor,
    pct_ink: RGBColor,
}

/// 排行榜的构图线：一组等距的浅色竖线，只刻在每行的色带里。
///
/// **它不表示任何数值。** 间距按像素定、与数据无关，每张图都画在同一处；它要解决的
/// 是构图问题——榜尾那几行整条轨道几乎都是空的，二十行摞起来右半边就是一面空墙，
/// 视线没有落点。曾经试过把它钉在榜首数值的 1/4、1/2、3/4 上，算术是对的，可那会把
/// 一个构图元素变成一个没有标注的假刻度，反而教人用错误的方式量条长（条长与数值不成
/// 正比，见 `base_bar_min_width` 处）。所以位置只跟像素有关，不跟数值有关。
///
/// 只画在色带上、不穿过行距的纸面：线是刻在条上的记号，不是铺在纸上的网格，
/// 行与行之间留白干净，整张图也就轻快。
///
/// 单独拎出来是因为它要么画在实色条之前（被条盖住），要么画在之后（压在条上），
/// 由 `stats.ranking_grid_over_bars` 决定，两处调用同一份几何。
struct ScaleGrid {
    first_x: i32,
    end_x: i32,
    step: i32,
    width: i32,
    row_height: i32,
}

impl ScaleGrid {
    /// `row_tops` 是各行色带的上沿，逐行画出该行高度内的那一段。
    fn draw<DB: DrawingBackend>(
        &self,
        root: &DrawingArea<DB, plotters::coord::Shift>,
        row_tops: impl Iterator<Item = i32> + Clone,
    ) -> Result<(), String> {
        // 条是浅容器之后，从前那档 8% 的黑在条上显得比条尾的把手还抢眼，退到 5%
        let color = RGBAColor(0, 0, 0, 0.05);
        let mut x = self.first_x;
        while x <= self.end_x {
            // 末尾那道向内收一个线宽，落在轨道里，不跑到数字那一列的留白上
            let x0 = x.min(self.end_x - self.width);
            for y in row_tops.clone() {
                root.draw(&Rectangle::new(
                    [(x0, y), (x0 + self.width, y + self.row_height)],
                    color.filled(),
                ))
                .map_err(|e| e.to_string())?;
            }
            x += self.step;
        }
        Ok(())
    }
}

/// 绘制水平条形图 (排行榜)
///
/// 版式分成五个纵列：名次 → 头像 → 横条（浅色容器条 + 条尾把手 + 淡色轨道）→ 数值 → 占比。
///
/// 三条排版上的约定：
///
/// - **名次单独成列。** 从前这张榜只能靠数行数才知道第几名——排行榜没有名次，
///   是缺了它最该有的那一列。前三名走固定的奖牌色，不跟头像色走：名次的颜色
///   本身就是含义，跟着主题走一遍就不认得了。数字本身是第二个通道，转成灰度
///   也还读得出第几名。头像外也包一圈同色的奖牌圈，榜首另有柔光与小皇冠
///   （见 [`super::medal`]）：同一个含义再说一遍，让视线先落在榜首上。
/// - **数值与占比各自右对齐成固定的一列。** 跟着条尾走会排成一串阶梯，二十行
///   就是二十个不同的起点，上下比大小要一个个找；而且短条那几行的数字压在淡色
///   轨道上，长条那几行压在纸上，同一列字踩着两种底。
/// - **色带上有构图线，但没有刻度。** 构图线等距排布、与数据无关，只为给右半边那片
///   留白一点落点；刻度会被读成数值，而这根条的长度不与数值成正比（见
///   `base_bar_min_width`），所以这张图上不能有刻度。精确的比较交给右边那两列数字，
///   色带只负责一眼看出长尾有多陡。
pub fn draw_bar_chart(
    config: &BarRenderConfig,
    title: &str,
    data: Vec<BarData>,
    unit: BarUnit,
    notes: &[String],
) -> Result<BarPng, ChartError> {
    if data.is_empty() {
        return Err(ChartError::NoData);
    }

    let s = 2u32; // Scale factor

    // === 1. 预计算与布局参数 (Scaling) ===
    let padding = 24 * s;

    let colors = ColorScheme::default();
    // 纸面不用纯白：整屏 2000 px 的高亮白在手机上看久了刺眼，退半档到暖白，
    // 淡色轨道与横条反而更浮得出来。取 `utils` 里那一族暖白（每一档为什么是这个值见
    // 那里）；三张统计图同一张纸，message-counter、monetary-rank 的榜单也是。
    let page_bg = colors.card_background;
    let ink = colors.text_primary; // 正文墨色：不写纯黑，对纸 12.5∶1
    let ink_soft = colors.text_secondary;
    let ink_faint = colors.readable_faint();

    // 内部尺寸也随之放大。`row_height` 是条本身的高度，`row_pitch` 是相邻两行的
    // 行距：之间留一道空档，条与条才分得开——紧挨着排会连成一整块三色板，
    // 排行读起来反而费劲。
    let row_height = 50 * s;
    let row_gap = 10 * s;
    let row_pitch = row_height + row_gap;
    let font_size = 30 * s;
    // 名次比昵称小两档：它只作次序参照，不该抢头像与名字的视线
    let rank_font_size = 22 * s;
    let rank_gap = 12 * s;
    let avatar_width = if config.avatars { 50 * s } else { 0 };
    // 头像与横条之间留一道窄缝：圆头像直接贴着实色条会挤成一团。
    let avatar_gap = if config.avatars { 6 * s } else { 0 };
    let gap_text = 14 * s;
    let text_inset = 10 * s; // 文字距条端/轨道端的内缩
    // 色带的圆角：约条高的两成，够软但仍是一根条，不至于圆成胶囊
    let bar_radius = 10 * s as i32;
    // 条尾的把手（M3E 滑块的 handle）：一道窄的竖向胶囊，两侧各让出一道纸色的缝，
    // 上下各探出条外一点。条是浅色的容器，条尾在哪由它交代——见 `utils` 里的调子表。
    let handle_w = 4 * s as i32;
    let handle_gap = 3 * s as i32;
    let handle_overhang = 3 * s as i32;

    // 标题区：标题在最上，时间、榜单范围与合计并成一行小字跟在下面。
    // 把时间挪到标题之下是 iOS/Material 一类版式的通行做法——先看清这是什么，
    // 再看它是什么时候、多大范围的数据，层级比"小字压在标题头上"顺。
    let title_font_size = 32 * s;
    let meta_font_size = 18 * s;

    let meta_margin = 12 * s; // 标题与元信息行
    let title_margin = 24 * s; // 元信息行与列表
    let meta_y = padding + title_font_size + meta_margin;
    let top_area_height = meta_y + meta_font_size + title_margin;

    // 条长 = 最短长度 + 比例长度。最短那一截是给名字留的——名字写在条内，值为 1 的
    // 那一行也得写得下几个字，所以条不能从零开始。
    // 条尾位置与数值是仿射关系，但条长不与数值成正比；构图线不能当刻度读。
    let base_bar_min_width = 150.0 * (s as f64);
    let base_bar_scale_width = 700.0 * (s as f64);
    let max_possible_bar_width = (base_bar_min_width + base_bar_scale_width) as u32;

    let max_val = data.iter().map(|d| d.value).max().unwrap_or(1).max(1);
    let total_val: i64 = data.iter().map(|d| d.value).sum();

    let font_family = get_font_family(&config.font);
    let font_obj = (font_family, font_size).into_font();
    let pct_font_size = 20 * s;
    let pct_font_obj = (font_family, pct_font_size).into_font();
    let rank_font_obj = (font_family, rank_font_size).into_font();

    // 数值与占比写在哪儿，由 `stats.ranking_value_follows_bar` 决定。
    //
    // **跟着条尾（默认）**：值与条连着读，眼睛被条的颜色牵到条尾，答案就在那里，
    // 中间不用换一次视线。代价是二十个数字排成一串阶梯——那串阶梯本身就是条尾的
    // 轮廓，不算噪声。
    //
    // **排成右对齐的两列**：上下扫一眼就能比大小，画面也更齐整。代价是条尾什么都
    // 没有，读完颜色还得横着扫到画面最右边再回头认这是哪一行；一列二十个数字，
    // 认错行是常事。
    //
    // 两种都要留位：跟着条尾时按**最宽的那一串**在轨道右边留（任何一行都从自己的
    // 条尾起写，榜首那根条恰好顶到轨道尽头，所以 `text_inset + 最宽的一串` 就够）；
    // 排成列时按两列各自最宽的一行留。
    let follows_bar = config.value_follows_bar;
    let pct_gap = 8 * s;
    let mut formatted_counts: Vec<(String, String)> = Vec::new();
    let mut max_count_text_width = 0u32;
    let mut value_col_w = 0u32;
    let mut pct_col_w = 0u32;

    for item in &data {
        let value_text = match &item.detail {
            Some(detail) => format!("{} · {detail}", unit.value(item.value)),
            None => unit.value(item.value),
        };
        // 纪录榜没有占比：留空，下面量宽、落笔都跳过它
        let pct_text = if unit.is_share() {
            format_percent(item.value, total_val)
        } else {
            String::new()
        };

        let (vw, _) = font_obj.box_size(&value_text).unwrap_or((0, 0));
        let (pw, _) = pct_font_obj.box_size(&pct_text).unwrap_or((0, 0));
        max_count_text_width = max_count_text_width.max(vw + pct_gap + pw);
        value_col_w = value_col_w.max(vw);
        pct_col_w = pct_col_w.max(pw);
        formatted_counts.push((value_text, pct_text));
    }
    let numbers_width = if follows_bar {
        (handle_gap as u32) + text_inset + max_count_text_width
    } else {
        gap_text + value_col_w + pct_gap + pct_col_w
    };

    let rank_texts: Vec<String> = (1..=data.len()).map(|r| r.to_string()).collect();
    let rank_col_w = rank_texts
        .iter()
        .map(|t| rank_font_obj.box_size(t).unwrap_or((0, 0)).0)
        .max()
        .unwrap_or(0);

    // 计算内容区域尺寸
    let content_width =
        rank_col_w + rank_gap + avatar_width + avatar_gap + max_possible_bar_width + numbers_width;
    // 最后一行的下面不留空档，否则底边会多出一段没有内容的留白。
    let content_height = data.len() as u32 * row_pitch - row_gap + top_area_height;

    // 计算画布尺寸 (增加四周边距)
    let canvas_width = content_width + padding * 2;
    let canvas_height = content_height + padding; // 底部留白

    // 各纵列的边界，从左到右一次算清
    let rank_right_x = (padding + rank_col_w) as i32;
    let avatar_x = rank_right_x + rank_gap as i32;
    let track_start_x = avatar_x + (avatar_width + avatar_gap) as i32;
    let track_end_x = track_start_x + max_possible_bar_width as i32;
    let value_right_x = track_end_x + (gap_text + value_col_w) as i32;
    let pct_right_x = value_right_x + (pct_gap + pct_col_w) as i32;

    // 前三名头像的圆心（像素）。名次就是行号，所以这里不需要等行样式算出来。
    let avatar_radius = (avatar_width / 2) as f32;
    let medal_center = |index: usize| {
        (config.avatars && index < data.len().min(3)).then(|| {
            (
                (avatar_x + (avatar_width / 2) as i32) as f32,
                (top_area_height + index as u32 * row_pitch + row_height / 2) as f32,
            )
        })
    };

    // === 2. 绘图 ===
    let mut buffer = vec![0u8; (canvas_width * canvas_height * 3) as usize];
    {
        let root = BitMapBackend::with_buffer(&mut buffer, (canvas_width, canvas_height))
            .into_drawing_area();

        root.fill(&page_bg).map_err(|e| e.to_string())?;

        // 榜首头像外的一圈柔光：先于一切条与文字写进画布，之后画的东西会盖住它，
        // 它只染纸面（见 `medal` 模块的说明）。
        if let (Some((cx, cy)), Some(champion)) = (medal_center(0), medal::medal(1)) {
            for (x, y, color) in champion.glow(cx, cy, avatar_radius, s as f32, page_bg) {
                root.draw_pixel((x, y), &color).map_err(|e| e.to_string())?;
            }
        }

        let title_style = get_font_with_color(&config.font, title_font_size, &ink)
            .pos(Pos::new(HPos::Center, VPos::Top));
        root.draw_text(
            title,
            &title_style,
            (canvas_width as i32 / 2, padding as i32),
        )
        .map_err(|e| e.to_string())?;

        // 元信息行：榜单范围 + 合计（每行的百分比正是以它为基数）+ 出图时间。
        // 「·」在这套 CJK 字体里自带右侧空腔，两侧各补一个空格才等宽。
        let now_str = Local::now().format("%Y-%m-%d %H:%M").to_string();
        let mut parts = Vec::new();
        if data.len() > 1 {
            parts.push(format!("前 {} 名", data.len()));
        }
        if unit.is_share() {
            parts.push(format!("合计 {}", unit.total(total_val, notes)));
        } else {
            parts.extend(notes.iter().cloned());
        }
        parts.push(now_str);
        let meta = parts.join(" · ");
        let meta_style = get_font_with_color(&config.font, meta_font_size, &ink_soft)
            .pos(Pos::new(HPos::Center, VPos::Top));
        root.draw_text(&meta, &meta_style, (canvas_width as i32 / 2, meta_y as i32))
            .map_err(|e| e.to_string())?;

        // 每行的行位、条长与这一行的色调只算一次，后面几趟共用。
        // 一行的颜色全部出自同一支色相：轨道 → 条 → 把手 → 名字与数值 → 占比，
        // tone 依次压深，底淡字深，二十行也就是二十套同构的配色。
        let rows: Vec<RowStyle> = data
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let y = top_area_height as i32 + (i as u32 * row_pitch) as i32;
                let ratio = item.value.max(0) as f64 / max_val as f64;
                let bar_w = (base_bar_min_width + base_bar_scale_width * ratio).round() as i32;
                let bar = harmonize_theme(item.theme_color);
                let track = track_tone(bar);
                // 数字踩在什么底上，就按什么底量对比度：跟着条尾时压在淡色轨道上
                // （榜首那一行越过轨道落在纸上，纸更浅，一并够）；排成列时全在纸上。
                let ground = if follows_bar { track } else { page_bg };
                let name_ink = on_bar_ink(bar);
                let value_ink = ensure_contrast(name_ink, ground, 4.5);
                RowStyle {
                    y,
                    bar_end_x: track_start_x + bar_w,
                    bar,
                    track,
                    handle: handle_tone(bar),
                    name_ink,
                    value_ink,
                    // 占比是次要信息：把数值的墨往纸里调一点，同一支色相退半档，
                    // 退到刚好还在正文阈值上为止
                    pct_ink: ensure_contrast(mix_with_color(value_ink, ground, 0.62), ground, 4.5),
                }
            })
            .collect();

        // 头像底下垫一圈发丝细的暗边：浅色头像贴在暖白纸上边缘会化掉，
        // 一圈描边正好把圆形收住（iOS 给头像与应用图标描内边同理）。
        // 前三名有奖牌圈包着，不再垫这一圈。
        for (index, (row, item)) in rows.iter().zip(data.iter()).enumerate() {
            if !config.avatars || item.avatar_img.is_none() || medal_center(index).is_some() {
                continue;
            }
            root.draw(&Circle::new(
                (
                    avatar_x + (avatar_width / 2) as i32,
                    row.y + (row_height / 2) as i32,
                ),
                (avatar_width / 2) as i32 + s as i32,
                colors.grid_line.filled(),
            ))
            .map_err(|e| e.to_string())?;
        }

        // 第一趟：整条色带（淡色轨道）。先整条铺满再让实色条盖上去，四角的圆
        // 只需在这里做一次，实色条与轨道交界处自然是平切，不会露出豁口。
        for row in &rows {
            draw_rounded_rect(
                &root,
                track_start_x,
                row.y,
                track_end_x,
                row.y + row_height as i32,
                bar_radius,
                row.track,
            )?;
        }

        // 刻度竖线与实色条的先后由 `ranking_grid_over_bars` 决定：默认构图线画在最上层，
        // 每行的色带都被刻满；关掉则实色条盖住它，每根条是完整的一块颜色。
        // 无论哪种，线只落在色带上、不越进行距的纸面，文字也都在最后一趟画。
        //
        // 间距沿用 100*s：自条的零点（最小条长处）起一格一道。右端那道收在圆角之前——
        // 它若落在圆角上，方头的线会戳出色带的轮廓；色带自己的圆角就是这张表的右边界，
        // 不必再描一道。
        let grid = ScaleGrid {
            first_x: track_start_x + base_bar_min_width as i32,
            end_x: track_end_x - bar_radius,
            step: 100 * s as i32,
            width: 2 * s as i32,
            row_height: row_height as i32,
        };
        let row_tops = || rows.iter().map(|row| row.y);

        // 第二趟：条与构图线（v1.167 默认构图线压在条上；chart_grid=false 时不画）

        // 条收在把手左侧那道缝之前，右端平切；把手本身就是条尾的轮廓。
        for row in &rows {
            let fill_end = row.bar_end_x - handle_w - handle_gap;
            if fill_end > track_start_x {
                draw_left_accent_bar(
                    &root,
                    track_start_x,
                    row.y,
                    fill_end,
                    row.y + row_height as i32,
                    bar_radius,
                    row.bar,
                )?;
            }
        }

        if config.grid {
            grid.draw(&root, row_tops())?;
        }

        // 把手与它两侧的缝最后画，构图线不会从上面穿过去。榜首那一行的把手落在
        // 色带的尽头，右侧那道缝正好把轨道的圆角让出去，与滑块拖到最右时一个样子。
        for row in &rows {
            let right = row.bar_end_x;
            let left = right - handle_w;
            root.draw(&Rectangle::new(
                [
                    (left - handle_gap, row.y),
                    (
                        (right + handle_gap).min(track_end_x),
                        row.y + row_height as i32,
                    ),
                ],
                page_bg.filled(),
            ))
            .map_err(|e| e.to_string())?;
            draw_rounded_rect(
                &root,
                left,
                row.y - handle_overhang,
                right,
                row.y + row_height as i32 + handle_overhang,
                handle_w / 2,
                row.handle,
            )?;
        }

        // 第三趟：行内文字（名次、昵称、数值、占比），始终画在最上层
        for (i, item) in data.iter().enumerate() {
            let row = &rows[i];
            let (y, bar_end_x) = (row.y, row.bar_end_x);
            let start_x = track_start_x;
            let text_mid_y = y + (row_height / 2) as i32 + (2 * s as i32);

            // 名次：右对齐收在头像左边。前三名是奖牌色，固定不跟主题也不跟头像走。
            let rank_color = rank_ink(i + 1, ink_faint);
            let rank_style = get_font_with_color(&config.font, rank_font_size, &rank_color)
                .pos(Pos::new(HPos::Right, VPos::Center));
            root.draw_text(&rank_texts[i], &rank_style, (rank_right_x, text_mid_y))
                .map_err(|e| e.to_string())?;

            // 昵称写在实色条内，放不下就截断；短条也有固定的最小宽度容纳名字。
            let name_color = row.name_ink;
            let max_name_width =
                (bar_end_x - handle_w - handle_gap - start_x - 2 * text_inset as i32).max(0) as u32;
            let display_name = truncate_text_to_fit(&font_obj, &item.label, max_name_width);
            if !display_name.is_empty() {
                let name_style = get_font_with_color(&config.font, font_size, &name_color)
                    .pos(Pos::new(HPos::Left, VPos::Center));
                root.draw_text(
                    &display_name,
                    &name_style,
                    (start_x + text_inset as i32, text_mid_y + (2 * s as i32)),
                )
                .map_err(|e| e.to_string())?;
            }

            // 数值与占比
            let (value_text, pct_text) = &formatted_counts[i];
            if follows_bar {
                let count_x = bar_end_x + handle_gap + text_inset as i32;
                let count_style = get_font_with_color(&config.font, font_size, &row.value_ink)
                    .pos(Pos::new(HPos::Left, VPos::Center));
                root.draw_text(value_text, &count_style, (count_x, text_mid_y))
                    .map_err(|e| e.to_string())?;

                let (vw, _) = font_obj.box_size(value_text).unwrap_or((0, 0));
                let pct_style = get_font_with_color(&config.font, pct_font_size, &row.pct_ink)
                    .pos(Pos::new(HPos::Left, VPos::Center));
                if !pct_text.is_empty() {
                    root.draw_text(
                        pct_text,
                        &pct_style,
                        (count_x + vw as i32 + pct_gap as i32, text_mid_y),
                    )
                    .map_err(|e| e.to_string())?;
                }
            } else {
                let count_style = get_font_with_color(&config.font, font_size, &row.value_ink)
                    .pos(Pos::new(HPos::Right, VPos::Center));
                root.draw_text(value_text, &count_style, (value_right_x, text_mid_y))
                    .map_err(|e| e.to_string())?;

                let pct_style = get_font_with_color(&config.font, pct_font_size, &row.pct_ink)
                    .pos(Pos::new(HPos::Right, VPos::Center));
                if !pct_text.is_empty() {
                    root.draw_text(pct_text, &pct_style, (pct_right_x, text_mid_y))
                        .map_err(|e| e.to_string())?;
                }
            }
        }

        root.present().map_err(|e| e.to_string())?;
    }

    // === 3. 零拷贝转 RGB 画布并叠加头像 ===
    // 画布本就是不透明 RGB：直接在 RGB 上合成头像与奖牌，省掉整幅 RGB→RGBA 展开与 25% 的编码数据量，
    // 合成公式与 V1 在 RGBA 上的结果逐字节一致（alpha 恒为 255）。
    let mut rgb_image = RgbImage::from_raw(canvas_width, canvas_height, buffer)
        .ok_or_else(|| ChartError::Failed("图像缓冲区尺寸不一致".into()))?;

    // 叠加头像：落在名次列右边的那一格里，与上面画的描边圈同心
    if config.avatars {
        for (i, item) in data.iter().enumerate() {
            if let Some(avatar) = &item.avatar_img {
                let y_pos = top_area_height as i32 + (i as u32 * row_pitch) as i32;
                overlay_image(&mut rgb_image, avatar, avatar_x, y_pos);
            }
        }

        // 奖牌圈压在头像之上、条与文字之下的位置已由绘制顺序保证：条与文字在 plotters 那一趟
        // 里画完了，圈落在它们之间的纸缝里，不与任何一样相交。
        for rank in 1..=data.len().min(3) {
            let (Some((cx, cy)), Some(medal)) = (medal_center(rank - 1), medal::medal(rank)) else {
                continue;
            };
            medal.paint_ring(&mut rgb_image, cx, cy, avatar_radius, s as f32);
            medal.paint_crown(&mut rgb_image, cx, cy, avatar_radius, s as f32);
        }
    }

    let png = encode_png(rgb_image)?;
    Ok(BarPng {
        png,
        width: canvas_width,
        height: canvas_height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v167_bar::style::{
        PAPER, PRIMARY, create_default_avatar, handle_tone, harmonize_theme, on_bar_ink, track_tone,
    };
    use image::{Rgba, RgbaImage};

    fn solid_avatar(rgb: [u8; 3]) -> Arc<RgbaImage> {
        let mut img = RgbaImage::new(100, 100);
        for p in img.pixels_mut() {
            *p = Rgba([rgb[0], rgb[1], rgb[2], 255]);
        }
        Arc::new(img)
    }

    fn cfg() -> BarRenderConfig {
        BarRenderConfig {
            font: TextConfig::default(),
            grid: true,
            value_follows_bar: true,
            avatars: true,
        }
    }

    fn sample_rows() -> Vec<BarData> {
        vec![
            BarData {
                label: "山海有归期".into(),
                value: 2140,
                avatar_img: Some(solid_avatar([0x53, 0x46, 0xc7])),
                theme_color: RGBColor(0x53, 0x46, 0xc7),
                detail: None,
            },
            BarData {
                label: "林间听雨".into(),
                value: 1893,
                avatar_img: Some(solid_avatar([0x0e, 0xa3, 0x7a])),
                theme_color: RGBColor(0x0e, 0xa3, 0x7a),
                detail: None,
            },
            BarData {
                label: "阿澈".into(),
                value: 1502,
                avatar_img: Some(Arc::new(create_default_avatar(100))),
                theme_color: PRIMARY,
                detail: Some("3 次".into()),
            },
        ]
    }

    #[test]
    fn units_format_exactly_like_v167() {
        assert_eq!(BarUnit::Count.value(1234567), "1,234,567");
        assert_eq!(BarUnit::Chars.value(1234), "1,234 字");
        assert_eq!(BarUnit::Duration.value(90_061), "1天1小时");
        assert_eq!(BarUnit::Record.value(3_600), "1小时");
        assert!(BarUnit::Count.is_share());
        assert!(BarUnit::Chars.is_share());
        assert!(BarUnit::Duration.is_share());
        assert!(!BarUnit::Record.is_share());
        assert_eq!(
            BarUnit::Count.total(10, &["另 2 次".into()]),
            "10 次 · 另 2 次"
        );
        assert_eq!(BarUnit::Chars.total(12_486, &[]), "12,486 字");
        assert_eq!(format_percent(1, 1000), "<1%");
        assert_eq!(format_percent(0, 1000), "0%");
        assert_eq!(format_percent(3, 10), "30%");
    }

    #[test]
    fn empty_data_is_no_data() {
        let err = render_bar_png(&cfg(), "空榜", Vec::new(), BarUnit::Count, &[]).unwrap_err();
        assert!(matches!(err, ChartError::NoData));
    }

    #[test]
    fn renders_v167_geometry_paper_and_native_png() {
        let out = render_bar_png(
            &cfg(),
            "本群近7天发言排行榜",
            sample_rows(),
            BarUnit::Count,
            &[],
        )
        .unwrap();
        assert!(
            out.png
                .starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])
        );
        let img = image::load_from_memory(&out.png).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (out.width, out.height));
        // 3 行：top_area 220 + 3×120 - row_gap 20 + padding 48 = 608
        assert_eq!(out.height, 220 + 3 * 120 - 20 + 48);
        // 暖白纸墨底
        assert_eq!(img.get_pixel(0, 0).0, [PAPER.0, PAPER.1, PAPER.2, 255]);
        // 头像关掉后恰少 头像 100 + 头像缝 12 = 112px
        let mut noav = cfg();
        noav.avatars = false;
        let out2 = render_bar_png(
            &noav,
            "本群近7天发言排行榜",
            sample_rows(),
            BarUnit::Count,
            &[],
        )
        .unwrap();
        assert_eq!(out.width - out2.width, 112);
        // 图内确有大量非纸面像素（标题/色带/头像），不是空白图
        let paper = [PAPER.0, PAPER.1, PAPER.2];
        let colored = img.pixels().filter(|p| [p[0], p[1], p[2]] != paper).count();
        assert!(colored > (out.width * out.height / 4) as usize);
    }

    #[test]
    fn palette_tones_are_locked_to_v167() {
        let bar = harmonize_theme(RGBColor(0x53, 0x46, 0xc7));
        let track = track_tone(bar);
        let handle = handle_tone(bar);
        let ink = on_bar_ink(bar);
        // 锁死 v1.167 的 tone 结果（T84 条 / T94 轨道 / T40 把手 / T30 墨 + 对比度兜底）
        assert_eq!((bar.0, bar.1, bar.2), (210, 206, 240));
        assert_eq!((track.0, track.1, track.2), (238, 236, 249));
        assert_eq!((handle.0, handle.1, handle.2), (89, 75, 200));
        assert_eq!((ink.0, ink.1, ink.2), (65, 51, 166));
        // 条色亮度归一到 T84，轨道更淡、把手与墨更深
        assert!(track.0 > bar.0 || track.1 > bar.1 || track.2 > bar.2);
        let lum = |c: RGBColor| {
            let f = |v: u8| {
                let s = v as f32 / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
        };
        assert!(lum(handle) < lum(bar) && lum(bar) < lum(track));
        assert!(lum(ink) < lum(bar));
    }

    #[test]
    fn bench_render_speed_when_requested() {
        if std::env::var("STATS_BENCH").as_deref() != Ok("1") {
            return;
        }
        let mut rows = Vec::new();
        for i in 0..20 {
            rows.push(BarData {
                label: format!("测试用户{}", i + 1),
                value: 2200 - i as i64 * 97,
                avatar_img: Some(solid_avatar([
                    (40 + i * 9) as u8,
                    (90 + i * 5) as u8,
                    (160 + i * 3) as u8,
                ])),
                theme_color: PRIMARY,
                detail: None,
            });
        }
        let _ = render_bar_png(&cfg(), "预热", rows.clone(), BarUnit::Count, &[]).unwrap();
        let rounds = 20;
        let t0 = std::time::Instant::now();
        let mut bytes = 0usize;
        for _ in 0..rounds {
            let out = render_bar_png(
                &cfg(),
                "本群近7天发言排行榜",
                rows.clone(),
                BarUnit::Count,
                &[],
            )
            .unwrap();
            bytes += out.png.len();
        }
        let avg = t0.elapsed().as_secs_f64() * 1000.0 / rounds as f64;
        println!(
            "STATS_BENCH avg_ms={avg:.2} rounds={rounds} rows=20 avg_png_bytes={}",
            bytes / rounds
        );
    }
}
