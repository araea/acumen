//! GLES 卡片图：排序统计总览，以及新单速递。
//!
//! 群里的新单与统计原来都是长文字：字号一样、层级一样，微信还有 4000 字节的单条上限。
//! 现在同一份数据排成图，手机缩略图里先看见标题与数字，点开再读明细。
//!
//! 三条约定：
//!
//! - **一屏之内先给结论**。第一屏是页眉、标题、四个读数格与一页事实；明细再往下排。
//!   周期统计可以是一张长图——现场愿意往下翻，但不该翻三屏才看见总量。
//! - **只画能扫的东西**。分组按部位归并，组头给「几种 · 几单 · 几件」，行里是零件号 +
//!   左右 + 数量 + 一行元信息（单数、序、库位、看板后段）。看板号省掉公共前缀。
//! - **不编数字**。图上每个字都来自站点 `/api/summary` 的 `card` 投影或收件箱正文，
//!   与文字版同源；超出上限就少画几行，并在页脚说明「另有 N 种」，全文仍可发文字。
//!
//! 新单卡只解析站点已经渲染好的正文，不猜地址、不重算数量；解析不出来就原样排成
//! 等宽块，宁可难看一点也不篡改现场看到的内容。
//!
//! 色板跟着站点走：石墨中性表面 + 冷灰蓝强调（`scheme-sort`，见 `res/cards/tokens.css`），
//! 群里的图与手机上的排序台看起来是同一个产品。

use crate::util::esc;
use acumen_sdk::PluginContext;
use anyhow::Result;
use chrono::{DateTime, Timelike};
use serde::Deserialize;

/// 卡片版心宽度（CSS 像素）。与资讯卡同宽：608 × `image_scale` 出图。
const WIDTH: u32 = 608;
/// 一张图最多画多少组、每组多少行、整张图多少行。再多就换成分页文字版；
/// 周期统计的真实快照是 26 组 60 行，这里留足余量，不让「有明细却没画」成为常态。
const MAX_GROUPS: usize = 48;
const MAX_ITEMS: usize = 18;
const MAX_ROWS: usize = 170;
/// 一行里最多列几个看板号，其余折成「+N」。
const MAX_BOARDS: usize = 6;
/// 新单卡最多画几个序段、每个序段几行物料。收件箱一批最多 8 个事件。
const MAX_ORDER_SECTIONS: usize = 16;
const MAX_ORDER_ITEMS: usize = 24;

/// `/api/summary` 的 `card` 投影。字段与站点 `report.summary_card` 一一对应，
/// 缺字段一律按默认值处理：站点升级与机器人升级之间不必严格同时。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Card {
    pub title: String,
    /// 解析后的班次：白班 / 夜班 / 周期 / 上周期。
    pub label: String,
    pub view: String,
    pub window: String,
    /// 这条统计的筛选范围（供应商 / 部位）；空表示全量。
    pub scope: String,
    pub date: String,
    pub weekday: String,
    pub start: i64,
    pub through: i64,
    pub now: i64,
    /// 采集滞后秒数（`through` 距现在）。
    pub lag: i64,
    pub docs: i64,
    pub sequences: i64,
    /// 汇总数量，如「84 EA」；多单位时是「84 EA + 6 件」。
    pub quantities: String,
    pub headline: String,
    pub locations: Vec<String>,
    pub material_count: i64,
    pub board_count: i64,
    pub sog: i64,
    pub soo: i64,
    pub mixed: i64,
    /// 当前视图里尚未出库（含部分拣配中）的排序单板数；站点 summary_card 顶层字段。
    pub pending: i64,
    pub suppliers: Vec<Supplier>,
    pub shifts: Option<Shifts>,
    pub deliveries: Option<Deliveries>,
    pub notes: Vec<String>,
    pub prefix: String,
    /// 统计时段的排序速查：部位 → 供应商 → 自然日序号区间。
    pub ranges: Vec<RangeRow>,
    pub groups: Vec<Group>,
    pub total_items: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RangeRow {
    pub part: String,
    pub docs: i64,
    pub sequences: i64,
    pub suppliers: Vec<RangeSupplier>,
    /// 该部位当前待出库的板数（站点 ranges 扩展字段；旧站点缺省为 0）。
    pub pending: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RangeSupplier {
    pub name: String,
    pub docs: i64,
    pub sequences: i64,
    pub spans: Vec<RangeSpan>,
    pub omitted: i64,
    /// 该供应商当前待出库的板数（旧站点缺省为 0）。
    pub pending: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RangeSpan {
    pub date: String,
    pub day: String,
    pub seqs: String,
    pub count: i64,
}

impl Card {
    pub(super) fn has_orders(&self) -> bool {
        self.docs > 0 || self.deliveries.is_some_and(|d| d.total > 0)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Supplier {
    pub name: String,
    pub docs: i64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Shifts {
    pub day: i64,
    pub night: i64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Deliveries {
    pub total: i64,
    pub waiting: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Group {
    /// 部位名（物料名称里去掉左右），组头的粗体。
    pub name: String,
    pub count: i64,
    pub docs: i64,
    pub quantity_text: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Item {
    /// 物料短号，如 `9493J16`；也可能是完整料号，颜色与件别都按尾段校验。
    pub key: String,
    pub side: String,
    pub quantity_text: String,
    pub docs: i64,
    pub seq_text: String,
    pub boards: Vec<String>,
    pub location_text: String,
    pub notes: Vec<String>,
    /// 站点后续若显式下发漆色字段则优先采用；老站点没有这些字段时按料号推断。
    #[serde(default, alias = "paint", alias = "swatch")]
    pub color: String,
    #[serde(default, alias = "paint_code")]
    pub color_code: String,
    #[serde(default, alias = "variant_key")]
    pub variant: String,
}

/// 一条新单在卡片上的样子。由收件箱事件投影而来，不依赖站点私有结构。
#[derive(Clone, Debug, Default)]
pub struct OrderView {
    /// `board`（排序单）或 `delivery`（看板件配送单）。
    pub kind: String,
    pub seq: Option<i64>,
    pub supplier: String,
    pub part: String,
    pub board: String,
    pub outbound: String,
    pub direction: String,
    /// VIN 后六位起止车号。站点 3.12 起随事件下发；旧站点或旧快照留空。
    pub vin_start: String,
    pub vin_end: String,
    pub vin_missing: i64,
    /// 多段车号（补板 / 跨批次共板）；单段时为空。
    pub vin_segments: Vec<Vec<String>>,
    /// 出单时间（Unix 秒）。
    pub created: i64,
    /// 站点已经渲染好的正文，一段一个序。
    pub sequences: Vec<String>,
    /// 这一条随附几份纸单（共板可能不止一份）。
    pub pdf_count: usize,
    /// 本单的彩色架位速查（站点 api/sort-guide?format=json）；缺省不画。
    pub guides: Vec<GuideEntry>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuideBatch {
    pub entries: Vec<GuideEntry>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuideEntry {
    pub id: String,
    pub group: String,
    pub supplier: String,
    pub part: String,
    pub direction: String,
    pub board: String,
    pub outbound: String,
    pub seq: Option<i64>,
    pub simple: bool,
    pub rack: Option<GuideRack>,
    pub cells: Vec<Option<GuideCell>>,
    pub separators: Vec<usize>,
    pub reserved: Vec<usize>,
    pub mapping: Vec<GuideMapping>,
    pub mixed: bool,
    pub mode: String,
    pub overflow: i64,
    pub conflicts: i64,
    pub missing: i64,
    pub used: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuideRack {
    pub key: String,
    pub label: String,
    pub cols: usize,
    pub rows: usize,
    pub capacity: usize,
    pub physical: usize,
    pub split: usize,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuideCell {
    pub slot: i64,
    pub addr: String,
    pub direction: String,
    pub code: String,
    pub tag: String,
    pub paint: String,
    pub variant: String,
    pub own: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuideMapping {
    pub own: bool,
    pub label: String,
    pub text: String,
}

/// 明暗主题。默认跟随北京时间：白天出浅色、夜间出深色，
/// 与资讯卡同一口径，半夜刷屏不至于糊一脸白光。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    fn class(self) -> &'static str {
        match self {
            Self::Light => "",
            Self::Dark => " dark",
        }
    }
}

pub fn resolve_theme(mode: &str) -> Theme {
    match mode.trim().to_ascii_lowercase().as_str() {
        "light" | "day" | "白天" | "日间" => Theme::Light,
        "dark" | "night" | "夜晚" | "夜间" => Theme::Dark,
        _ => match crate::util::beijing_now().hour() {
            7..=18 => Theme::Light,
            _ => Theme::Dark,
        },
    }
}

/// 北京时间的一小段格式化。
fn clock(ts: i64, fmt: &str) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|at| {
            at.with_timezone(&crate::util::beijing())
                .format(fmt)
                .to_string()
        })
        .unwrap_or_default()
}

/// 出图时刻（北京时间）。
fn stamp() -> String {
    crate::util::beijing_now().format("%m-%d %H:%M").to_string()
}

/// 采集滞后的说法。90 秒以内不写：那只是轮询间隔，不是「滞后」。
fn lag_text(lag: i64) -> String {
    if lag < 90 {
        String::new()
    } else if lag < 3600 {
        format!("滞后 {} 分", lag / 60)
    } else {
        format!("滞后 {} 小时", lag / 3600)
    }
}

/// 远天 5.3.1 零件汇总的漆色色板。色名文字是主识别，色点只做辅助。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaintColor {
    HighlightBlack,
    Wine,
    PlatinumBrown,
    PalaceBeige,
    IcelandGrey,
    QueenPurple,
    TechGrey,
    TechMagenta,
    SkyWhite,
    EaveGreen,
    AzureBlue,
    PassionRed,
}

impl PaintColor {
    fn name(self) -> &'static str {
        match self {
            Self::HighlightBlack => "高亮黑",
            Self::Wine => "酒红",
            Self::PlatinumBrown => "铂金棕",
            Self::PalaceBeige => "宫廷米",
            Self::IcelandGrey => "冰岛灰",
            Self::QueenPurple => "女王紫",
            Self::TechGrey => "科技灰",
            Self::TechMagenta => "科技品红",
            Self::SkyWhite => "天青月白",
            Self::EaveGreen => "瓦当绿",
            Self::AzureBlue => "碧霄蓝",
            Self::PassionRed => "激情红",
        }
    }

    fn from_name(raw: &str) -> Option<Self> {
        match raw.trim() {
            "高亮黑" | "黑" => Some(Self::HighlightBlack),
            "酒红" | "红" => Some(Self::Wine),
            "铂金棕" | "棕" => Some(Self::PlatinumBrown),
            "宫廷米" => Some(Self::PalaceBeige),
            "冰岛灰" => Some(Self::IcelandGrey),
            "女王紫" => Some(Self::QueenPurple),
            "科技灰" => Some(Self::TechGrey),
            "科技品红" => Some(Self::TechMagenta),
            "天青月白" => Some(Self::SkyWhite),
            "瓦当绿" => Some(Self::EaveGreen),
            "碧霄蓝" => Some(Self::AzureBlue),
            "激情红" => Some(Self::PassionRed),
            _ => None,
        }
    }
}

/// 件别只改变主漆色胶囊的漆点形状/描边，并附一个低干扰标记。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variant {
    P,
    Trial,
}

impl Variant {
    fn key(self) -> &'static str {
        match self {
            Self::P => "p",
            Self::Trial => "trial",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::P => "杠P",
            Self::Trial => "试装",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::P => "杠P 件 · 仅高亮黑",
            Self::Trial => "试装件 · 6216 左 / 6215 右",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "p" | "P" | "杠P" | "杠p" => Some(Self::P),
            "trial" | "试装" | "试" => Some(Self::Trial),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PaintStyle {
    color: PaintColor,
    code: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct VariantCounts {
    p: usize,
    trial: usize,
}

impl VariantCounts {
    fn add(&mut self, variant: Option<Variant>) {
        match variant {
            Some(Variant::P) => self.p += 1,
            Some(Variant::Trial) => self.trial += 1,
            None => {}
        }
    }

    fn is_empty(self) -> bool {
        self.p == 0 && self.trial == 0
    }

    fn html(self) -> String {
        if self.is_empty() {
            return String::new();
        }
        let mut spans = Vec::new();
        if self.p > 0 {
            spans.push(format!(
                r#"<span class="vcount" data-variant="p">杠P {}</span>"#,
                self.p
            ));
        }
        if self.trial > 0 {
            spans.push(format!(
                r#"<span class="vcount" data-variant="trial">试装 {}</span>"#,
                self.trial
            ));
        }
        format!(r#"<span class="vcounts">{}</span>"#, spans.join(""))
    }
}

/// 料号尾段 `四位基础号 + 三位色码`，例如 `6608509493K34` / `9493K34`。
/// 严格校验字符形状，非 ASCII 或长度不足一律不猜。
fn code_tail(code: &str) -> Option<(&str, &str)> {
    let code = code.trim();
    if !code.is_ascii() || code.len() < 7 {
        return None;
    }
    let start = code.len() - 7;
    let base = &code[start..start + 4];
    let suffix = &code[start + 4..];
    if !base.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let bytes = suffix.as_bytes();
    if !bytes[0].is_ascii_uppercase()
        || !(bytes[1].is_ascii_uppercase() || bytes[1].is_ascii_digit())
        || !bytes[2].is_ascii_digit()
    {
        return None;
    }
    Some((base, suffix))
}

fn fog_base(base: &str) -> bool {
    matches!(base, "9493" | "9494" | "6215" | "6216")
}

fn common_base(base: &str) -> bool {
    matches!(
        base,
        "3004"
            | "3005"
            | "3006"
            | "3007"
            | "3008"
            | "3009"
            | "2493"
            | "2494"
            | "2495"
            | "2496"
            | "2823"
            | "2824"
            | "2825"
            | "2826"
            | "2827"
            | "2828"
            | "2829"
            | "2830"
            | "2831"
            | "2832"
    )
}

fn p_base(base: &str) -> bool {
    matches!(
        base,
        "0424"
            | "0425"
            | "0426"
            | "0427"
            | "0092"
            | "0094"
            | "6819"
            | "6821"
            | "6824"
            | "6832"
            | "3873"
            | "3874"
            | "3875"
            | "3876"
            | "3877"
            | "3878"
            | "3879"
            | "3880"
            | "3881"
            | "3882"
    )
}

fn fog_color(suffix: &str) -> Option<PaintColor> {
    match suffix {
        "K34" => Some(PaintColor::PalaceBeige),
        "C49" => Some(PaintColor::IcelandGrey),
        "J16" => Some(PaintColor::QueenPurple),
        "C34" => Some(PaintColor::TechGrey),
        "E62" => Some(PaintColor::TechMagenta),
        "G79" => Some(PaintColor::SkyWhite),
        "I66" => Some(PaintColor::EaveGreen),
        "GC4" => Some(PaintColor::AzureBlue),
        _ => None,
    }
}

/// 按编号段推断漆色。`contexts` 是组名 / 部位名，只在 3261/3264 这类无尾缀料号上
/// 用来确认属于雾灯，避免把无关长料号误标成激情红。
fn infer_color(code: &str, contexts: &[&str]) -> Option<PaintStyle> {
    let code = code.trim();
    if code.is_empty() {
        return None;
    }
    if let Some((base, suffix)) = code_tail(code) {
        if fog_base(base)
            && let Some(color) = fog_color(suffix)
        {
            return Some(PaintStyle {
                color,
                code: suffix.to_string(),
            });
        }
        if suffix == "BD7" && (common_base(base) || p_base(base)) {
            return Some(PaintStyle {
                color: PaintColor::HighlightBlack,
                code: suffix.to_string(),
            });
        }
        if (suffix == "E69" || suffix == "K48") && (common_base(base) || p_base(base)) {
            let color = if suffix == "E69" {
                PaintColor::Wine
            } else {
                PaintColor::PlatinumBrown
            };
            return Some(PaintStyle {
                color,
                code: suffix.to_string(),
            });
        }
        return None;
    }
    let rally = if code.ends_with("3261") {
        "3261"
    } else if code.ends_with("3264") {
        "3264"
    } else {
        return None;
    };
    let exact = code == rally;
    if !exact && !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let has_context = contexts.iter().any(|context| !context.trim().is_empty());
    if !exact && has_context && !contexts.iter().any(|context| context.contains("雾灯")) {
        return None;
    }
    Some(PaintStyle {
        color: PaintColor::PassionRed,
        code: rally.to_string(),
    })
}

fn infer_variant(code: &str) -> Option<Variant> {
    let (base, suffix) = code_tail(code.trim())?;
    if p_base(base) && suffix == "BD7" {
        Some(Variant::P)
    } else if matches!(base, "6215" | "6216") {
        Some(Variant::Trial)
    } else {
        None
    }
}

fn item_variant(item: &Item) -> Option<Variant> {
    Variant::parse(&item.variant).or_else(|| infer_variant(&item.key))
}

/// 名称括号里的颜色标注（如 `（酒红）`）作为老数据 / 缺颜色字段时的兜底。
fn name_color(names: &[&str]) -> Option<PaintStyle> {
    for name in names {
        let mut tag = String::new();
        let mut depth = 0usize;
        for ch in name.chars() {
            match ch {
                '（' | '(' => {
                    depth += 1;
                    tag.clear();
                }
                '）' | ')' => {
                    if depth > 0 {
                        if let Some(color) = PaintColor::from_name(&tag) {
                            return Some(PaintStyle {
                                color,
                                code: String::new(),
                            });
                        }
                        tag.clear();
                        depth -= 1;
                    }
                }
                _ if depth > 0 => tag.push(ch),
                _ => {}
            }
        }
    }
    None
}

fn item_style(item: &Item, group_name: &str) -> (Option<PaintStyle>, Option<Variant>) {
    let variant = item_variant(item);
    let mut color = PaintColor::from_name(&item.color).map(|color| PaintStyle {
        color,
        code: item.color_code.trim().to_string(),
    });
    if color.is_none() {
        color = infer_color(&item.key, &[group_name]);
    }
    if color.is_none() {
        color = name_color(&[group_name]);
    }
    (color, variant)
}

fn paint_html(style: Option<&PaintStyle>, variant: Option<Variant>) -> String {
    let Some(style) = style else {
        return String::new();
    };
    let name = style.color.name();
    let mut attrs = String::new();
    if !style.code.is_empty() {
        attrs.push_str(&format!(r#" data-color-code="{}""#, esc(&style.code)));
    }
    if let Some(variant) = variant {
        attrs.push_str(&format!(r#" data-variant="{}""#, variant.key()));
    }
    let mut tip = vec![name.to_string()];
    if !style.code.is_empty() {
        tip.push(style.code.clone());
    }
    if let Some(variant) = variant {
        tip.push(variant.hint().to_string());
    }
    format!(
        r#"<span class="paint" data-swatch="{name}"{attrs} title="{}">{name}</span>"#,
        esc(&tip.join(" · "))
    )
}

fn variant_mark_html(variant: Option<Variant>) -> String {
    let Some(variant) = variant else {
        return String::new();
    };
    format!(
        r#"<span class="vmark" data-variant="{}" title="{}">{}</span>"#,
        variant.key(),
        esc(variant.hint()),
        variant.label()
    )
}

fn card_variant_counts(card: &Card) -> VariantCounts {
    let mut counts = VariantCounts::default();
    for group in &card.groups {
        for item in &group.items {
            counts.add(item_variant(item));
        }
    }
    counts
}

/// 一张卡片图。统一走 `.shot` 选择器与 JPEG：长统计图比 PNG 小一个量级。
pub async fn capture(ctx: &PluginContext, html: &str, scale: f64) -> Result<Vec<u8>> {
    let rel = format!(
        "out/cards/shot-{}-{}.jpg",
        crate::util::now_ms(),
        rand_suffix()
    );
    let params = serde_json::json!({
        "html": html,
        "width": WIDTH,
        "scale": scale.clamp(1.0, 4.0),
        "min_height": 1,
        "max_height": 20_000,
        "full_page": true,
        "format": "jpeg",
        "quality": 93,
        "path": rel,
        "timeout_ms": 35_000,
    });
    let value = ctx
        .call_timeout("screenshot", params, 45_000)
        .await
        .map_err(|e| anyhow::anyhow!("出图失败：{}", e.message))?;
    if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        anyhow::bail!("出图未返回图片");
    }
    let raw = value
        .get("raw_path")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if raw.is_empty() {
        anyhow::bail!("出图没有路径");
    }
    let bytes = std::fs::read(ctx.data_dir().join(raw))
        .map_err(|e| anyhow::anyhow!("读取图片失败：{e}"))?;
    let _ = std::fs::remove_file(ctx.data_dir().join(raw));
    if bytes.len() < 100 {
        anyhow::bail!("图片为空");
    }
    Ok(bytes)
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    t ^ SEQ
        .fetch_add(1, Ordering::Relaxed)
        .wrapping_mul(0x9E3779B97F4A7C15)
}

pub const DESIGN_SYSTEM: &str = concat!(
    include_str!("../res/cards/tokens.css"),
    "\n",
    include_str!("../res/cards/m3e.css")
);

/// 版式。令牌与组件基元来自 `res/cards/m3e.css`（[`DESIGN_SYSTEM`]），
/// 这里只写这张卡自己的位置与节奏，不写色值字面量。
const CSS: &str = r#"
html,body{margin:0;padding:0}
/* 画布底色跟着当前主题走：整页 clip 高度向上取整时，底部不会露出透明/白边。 */
body{width:608px;background:var(--md-sys-color-surface-dim)}
.shot{padding:var(--md-space-3)}
.card{padding:var(--md-space-6)}
.card .md-eyebrow{margin-bottom:var(--md-space-3)}

/* —— 标题区 —— */
.head{display:flex;align-items:center;gap:var(--md-space-3);flex-wrap:wrap}
.head h1{margin:0;font-size:var(--md-type-headline-large-size);line-height:1.12;
  font-weight:800;letter-spacing:-.015em;color:var(--md-sys-color-on-surface)}
.pill{display:inline-flex;align-items:center;padding:2px 12px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-primary);color:var(--md-sys-color-on-primary);
  font-size:var(--md-type-label-large-size);line-height:1.5;font-weight:800;letter-spacing:.02em;
  white-space:nowrap;font-variant-numeric:tabular-nums}
.sub{margin-top:7px;font-size:var(--md-type-title-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.sub b{font-weight:700;color:var(--md-sys-color-on-surface)}
.rule{margin:var(--md-space-4) 0 0;height:1px;border:0;
  background:var(--md-sys-color-outline-variant)}

/* —— 四个读数格 —— */
.kpis{display:grid;grid-auto-flow:column;grid-auto-columns:minmax(0,1fr);
  gap:8px;margin-top:var(--md-space-4)}
.kpi{padding:10px 12px 11px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low);min-width:0}
.kpi b{display:block;font-size:29px;line-height:1.05;font-weight:800;letter-spacing:-.02em;
  color:var(--md-sys-color-primary);font-variant-numeric:tabular-nums;white-space:nowrap}
.kpi span{display:block;margin-top:2px;font-size:var(--md-type-label-medium-size);
  line-height:1.35;color:var(--md-sys-color-on-surface-variant);white-space:nowrap}
.kpi:first-child{background:var(--md-sys-color-primary)}
.kpi:first-child b,.kpi:first-child span{color:var(--md-sys-color-on-primary)}
.kpi:first-child span{opacity:.84}

/* —— 排序速查（统计结算图最前） —— */
.ranges{margin-top:var(--md-space-4);padding:12px 13px 13px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low);
  border:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 54%,transparent)}
.ranges h3{margin:0 0 9px;display:flex;align-items:baseline;gap:8px;
  font-size:var(--md-type-title-small-size);line-height:1.4;font-weight:800;
  color:var(--md-sys-color-on-surface)}
.rhint{margin-left:auto;font-size:var(--md-type-label-small-size);line-height:1.5;
  font-weight:500;color:var(--md-sys-color-on-surface-variant)}
.rrows{display:flex;flex-direction:column;gap:8px}
.rrow{padding-top:8px;border-top:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 68%,transparent)}
.rrow:first-child{padding-top:0;border-top:0}
.rhead{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.ranges.has-pending{border-color:color-mix(in oklab,var(--md-sys-color-warning) 42%,var(--md-sys-color-outline-variant))}
.rpending{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin:0 0 9px;padding:6px 10px;
  border-radius:var(--md-shape-m);background:var(--md-sys-color-warning-container);
  color:var(--md-sys-color-on-warning-container);font-size:var(--md-type-label-medium-size);
  line-height:1.45;font-weight:700}
.rpending-ico{display:block;width:15px;height:15px;flex:none}
.rpending-ico svg{width:100%;height:100%}
.rpending b{font-size:var(--md-type-title-small-size);font-weight:800;font-variant-numeric:tabular-nums}
.rchip{display:inline-flex;align-items:center;gap:4px;padding:1px 7px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-warning-container);color:var(--md-sys-color-on-warning-container);
  font-size:var(--md-type-label-small-size);line-height:1.5;font-weight:700;white-space:nowrap;
  font-variant-numeric:tabular-nums}
.rchip-ico{width:12px;height:12px;flex:none}
.rchip-soft{background:color-mix(in oklab,var(--md-sys-color-warning-container) 66%,var(--md-sys-color-surface-container-low));
  font-weight:700}
.ranges-empty{padding:4px 2px;font-size:var(--md-type-label-medium-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant)}
.rpart{font-size:var(--md-type-title-small-size);line-height:1.4;font-weight:800;
  color:var(--md-sys-color-on-surface)}
.rtotal{margin-left:auto;font-size:var(--md-type-label-medium-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums;
  white-space:nowrap}
.rtotal b{font-weight:800;color:var(--md-sys-color-on-surface)}
.rsup{display:flex;align-items:center;gap:4px 7px;flex-wrap:wrap;margin-top:4px}
.rname{flex:none;min-width:50px;justify-content:center;padding:1px 8px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-primary-container);
  color:var(--md-sys-color-on-primary-container);
  font-size:var(--md-type-label-small-size);line-height:1.5;font-weight:700;text-align:center}
.rstat{flex:none;min-width:86px;font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums;
  font-weight:600}
.rspans{display:flex;flex-wrap:wrap;gap:4px 5px;flex:1 1 50%;min-width:0}
.rspan{display:inline-flex;align-items:center;gap:3px;padding:1px 6px 1px 3px;
  border-radius:var(--md-shape-xs);background:var(--md-sys-color-surface-container-lowest);
  border:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 72%,transparent);
  font-variant-numeric:tabular-nums;white-space:nowrap}
.rday{font-style:normal;padding:0 5px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-surface-container-high);
  color:var(--md-sys-color-on-surface-variant);
  font-size:10px;line-height:1.55;font-weight:700}
.rday[data-day="今日"]{background:var(--md-sys-color-primary-container);
  color:var(--md-sys-color-on-primary-container)}
.rspan b{font-family:var(--md-font-mono);font-size:var(--md-type-label-medium-size);
  line-height:1.4;font-weight:800;color:var(--md-sys-color-on-surface)}
.runit{font-size:10px;line-height:1.4;color:var(--md-sys-color-on-surface-variant)}
.rmore{font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-faint)}

/* —— 事实清单：一张浅底面板，两列用细线分隔，不再堆一排小卡片 —— */
.facts{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));column-gap:18px;
  margin-top:var(--md-space-3);padding:3px 13px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low)}
.fact{display:grid;grid-template-columns:auto minmax(0,1fr);align-items:baseline;
  gap:10px;min-width:0;padding:7px 0;
  border-bottom:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 56%,transparent)}
.fact:last-child,.fact:nth-last-child(2):nth-child(odd){border-bottom:0}
.fact span{flex:none;font-size:var(--md-type-label-small-size);line-height:1.4;
  letter-spacing:.02em;color:var(--md-sys-color-on-surface-variant);white-space:nowrap}
.fact b{min-width:0;font-size:var(--md-type-body-medium-size);line-height:1.4;font-weight:700;
  color:var(--md-sys-color-on-surface);text-align:right;font-variant-numeric:tabular-nums;overflow-wrap:anywhere}

/* —— 构成面板 —— */
.panels{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));
  gap:10px;margin-top:var(--md-space-3)}
.panel{padding:10px 12px 11px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low);min-width:0}
.panel h3{margin:0;font-size:var(--md-type-label-medium-size);line-height:1.4;font-weight:700;
  letter-spacing:.02em;color:var(--md-sys-color-on-surface-variant)}
.mixbar,.splitbar{display:flex;height:8px;margin-top:8px;border-radius:var(--md-shape-full);
  overflow:hidden;background:var(--md-sys-color-surface-container-high);gap:2px}
.mixbar i,.splitbar i{display:block;height:100%;min-width:2px;border-radius:var(--md-shape-full)}
.mixbar i{flex:1 1 0}
.s1{--c:var(--md-sys-color-primary)}
.s2{--c:var(--md-sys-color-success)}
.s3{--c:var(--md-sys-color-secondary)}
.s4{--c:var(--md-sys-color-tertiary)}
.s5{--c:var(--md-sys-color-outline)}
.mixbar i{background:var(--c)}
.mixleg,.shiftleg{display:flex;flex-wrap:wrap;gap:3px 10px;margin-top:7px;
  font-size:var(--md-type-label-small-size);line-height:1.5;color:var(--md-sys-color-on-surface-variant)}
.mixleg span,.shiftleg span{display:inline-flex;align-items:baseline;gap:4px;white-space:nowrap}
.mixleg span::before,.shiftleg span::before{content:"";width:6px;height:6px;border-radius:50%;
  background:var(--c);flex:none;transform:translateY(-1px)}
.mixleg b,.shiftleg b{font-weight:800;color:var(--md-sys-color-on-surface);font-variant-numeric:tabular-nums}
.pct{font-style:normal;font-size:10px;color:var(--md-sys-color-on-surface-faint);font-variant-numeric:tabular-nums}
.splitday{--c:var(--md-sys-color-primary)}
.splitnight{--c:var(--md-sys-color-outline)}
.splitbar i{background:var(--c)}

/* —— 待核提示 —— */
.notes{margin-top:var(--md-space-3);padding:7px 11px;border-radius:var(--md-shape-m);
  background:color-mix(in oklab,var(--md-sys-color-warning) 13%,var(--md-sys-color-surface-container-low));
  color:var(--md-sys-color-warning);
  font-size:var(--md-type-label-medium-size);line-height:1.55;font-weight:700}

/* —— 分组 —— */
.groups{margin-top:var(--md-space-4)}
.group{padding-top:var(--md-space-3)}
.group+.group{margin-top:2px;
  border-top:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 62%,transparent)}
.ghead{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding-bottom:3px}
.gname{display:flex;align-items:center;gap:8px;font-size:var(--md-type-title-small-size);
  line-height:1.45;font-weight:800;color:var(--md-sys-color-on-surface);overflow-wrap:anywhere}
.gname::before{content:"";flex:none;width:6px;height:6px;border-radius:50%;
  background:var(--md-sys-color-primary)}
.gmeta{margin-left:auto;font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);white-space:nowrap;font-weight:600;
  font-variant-numeric:tabular-nums}
.row{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:1px var(--md-space-4);
  align-items:baseline;padding:7px 0;border-bottom:1px solid
  color-mix(in oklab,var(--md-sys-color-outline-variant) 56%,transparent)}
.row:last-child{border-bottom:0;padding-bottom:2px}
.who{display:flex;align-items:baseline;gap:7px;min-width:0;flex-wrap:wrap}
.code{font-family:var(--md-font-mono);font-size:var(--md-type-title-small-size);
  line-height:1.45;font-weight:700;letter-spacing:.01em;
  color:var(--md-sys-color-on-surface);font-variant-numeric:tabular-nums}
.side{flex:none;padding:0 5px;border-radius:4px;
  background:var(--md-sys-color-surface-container-high);
  color:var(--md-sys-color-on-surface-variant);
  font-size:12px;line-height:1.55;font-weight:700}
.qty{font-size:var(--md-type-label-large-size);line-height:1.45;font-weight:700;
  color:var(--md-sys-color-on-surface);white-space:nowrap;
  font-variant-numeric:tabular-nums}
.meta{grid-column:1/-1;display:flex;flex-wrap:wrap;align-items:baseline;gap:2px 8px;
  margin-top:3px;font-size:var(--md-type-label-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.meta>span{min-width:0;overflow-wrap:anywhere}
.meta>span+span::before{content:"·";margin-right:8px;color:var(--md-sys-color-outline)}
.meta em{font-style:normal;font-weight:700;color:var(--md-sys-color-warning)}
.meta b{font-weight:600;color:var(--md-sys-color-on-surface-variant)}

/* —— 漆色胶囊与件别 ——
   色名文字是主识别，色点与同系浅底/描边辅助分辨；杠P/试装徽标与汇总处统一形状。 */
.paint{display:inline-flex;align-items:center;gap:4px;flex:none;max-width:100%;
  padding:1px 7px 1px 6px;border:1px solid color-mix(in oklab,var(--paint) 70%,var(--md-sys-color-on-surface));
  border-radius:var(--md-shape-full);
  --paint:var(--md-sys-color-primary);--paint-ink:#fff;
  background:var(--paint);color:var(--paint-ink);
  font-size:var(--md-type-label-small-size);line-height:1.45;font-weight:700;
  letter-spacing:0;white-space:nowrap}
.paint::before{content:"";position:relative;top:-.12em;flex:none;width:.78em;height:.78em;border-radius:50%;
  background:var(--paint-ink);opacity:.86;box-shadow:none}
.paint[data-swatch="高亮黑"]{--paint:var(--md-paint-highlight-black)}
.paint[data-swatch="酒红"]{--paint:var(--md-paint-wine)}
.paint[data-swatch="铂金棕"]{--paint:var(--md-paint-platinum-brown)}
.paint[data-swatch="宫廷米"]{--paint:var(--md-paint-palace-beige);--paint-ink:#101416}
.paint[data-swatch="冰岛灰"]{--paint:var(--md-paint-iceland-grey);--paint-ink:#101416}
.paint[data-swatch="女王紫"]{--paint:var(--md-paint-queen-purple)}
.paint[data-swatch="科技灰"]{--paint:var(--md-paint-tech-grey)}
.paint[data-swatch="科技品红"]{--paint:var(--md-paint-tech-magenta)}
.paint[data-swatch="天青月白"]{--paint:var(--md-paint-sky-white);--paint-ink:#101416}
.paint[data-swatch="瓦当绿"]{--paint:var(--md-paint-eave-green)}
.paint[data-swatch="碧霄蓝"]{--paint:var(--md-paint-azure-blue)}
.paint[data-swatch="激情红"]{--paint:var(--md-paint-passion-red)}
.paint[data-variant="p"]{border-width:1.5px;border-color:var(--md-variant-p);
  box-shadow:inset 0 0 0 .7px color-mix(in oklab,var(--paint-ink) 40%,transparent)}
.paint[data-variant="p"]::before{border-radius:2px;width:.78em;height:.78em;opacity:1;
  background:
    repeating-linear-gradient(135deg, var(--paint-ink) 0 1.5px, transparent 1.5px 4px),
    var(--paint);
  border:1px solid var(--paint-ink);box-shadow:none}
.paint[data-variant="trial"]{border-style:dashed;
  border-color:color-mix(in oklab,var(--md-sys-color-tertiary) 58%,var(--md-sys-color-on-surface))}
.paint[data-variant="trial"]::before{width:.68em;height:.68em;border-radius:1px;transform:rotate(45deg);
  background:var(--paint);border:1px solid var(--paint-ink);opacity:1;box-sizing:border-box}
.vmark{display:inline-flex;align-items:center;justify-content:center;flex:none;
  min-height:17px;padding:0 5px;border-radius:4px;
  border:1px solid color-mix(in oklab,var(--md-sys-color-outline) 36%,transparent);
  background:var(--md-sys-color-surface-container-low);
  color:var(--md-sys-color-on-surface-variant);font-family:var(--md-font-mono);
  font-size:10px;font-weight:800;line-height:1.25;white-space:nowrap}
.vmark[data-variant="p"]{min-height:17px;padding:0 6px;border:1px solid var(--md-variant-p);
  border-radius:4px;background:var(--md-variant-p);color:var(--md-on-variant-p);
  font-family:var(--md-font-plain);font-size:10.5px;font-weight:800;letter-spacing:.03em;
  box-shadow:none}
.vmark[data-variant="trial"]{border:1px dashed color-mix(in oklab,var(--md-sys-color-tertiary) 58%,var(--md-sys-color-outline-variant));
  border-radius:4px;
  background:color-mix(in oklab,var(--md-sys-color-tertiary-container) 62%,var(--md-sys-color-surface-container-lowest));
  color:var(--md-sys-color-on-tertiary-container)}
.vcounts{display:inline-flex;flex-wrap:wrap;align-items:center;gap:5px}
.vcount{display:inline-flex;align-items:center;padding:1px 7px;
  border:1px solid color-mix(in oklab,var(--md-sys-color-outline) 34%,transparent);
  border-radius:4px;background:var(--md-sys-color-surface-container-low);
  color:var(--md-sys-color-on-surface-variant);font-size:11px;line-height:1.4;
  font-weight:700;white-space:nowrap;font-variant-numeric:tabular-nums}
.vcount[data-variant="p"]{font-weight:800;
  border-color:var(--md-variant-p);
  background:var(--md-variant-p);color:var(--md-on-variant-p)}
.vcount[data-variant="trial"]{border:1px dashed color-mix(in oklab,var(--md-sys-color-tertiary) 58%,var(--md-sys-color-outline-variant));
  border-radius:4px;
  background:color-mix(in oklab,var(--md-sys-color-tertiary-container) 62%,var(--md-sys-color-surface-container-lowest));
  color:var(--md-sys-color-on-tertiary-container)}
.vsummary{display:inline-flex;align-items:center;flex-wrap:wrap;gap:6px;margin-top:var(--md-space-3);
  max-width:100%;vertical-align:middle;padding:5px 10px;border-radius:var(--md-shape-m);
  background:var(--md-sys-color-surface-container-low);
  font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant)}
.vsummary-label{font-weight:700;letter-spacing:.02em;white-space:nowrap}
.vsummary+.groups{margin-top:10px}
.ghead .vcounts{margin-left:2px}
.ovariants{display:flex;align-items:center;flex-wrap:wrap;gap:6px;margin-top:5px}
.ovariants-label{font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-weight:700;letter-spacing:.02em}
@media (max-width:420px){.vmark{display:none}}
.dark .pill,.dark .seq{background:var(--md-sys-color-primary-container);color:var(--md-sys-color-on-primary-container)}
.dark .delivery .seq{background:var(--md-sys-color-warning-container);color:var(--md-sys-color-on-warning-container)}
.dark .kpi:first-child{background:var(--md-sys-color-primary-container)}
.dark .kpi:first-child b,.dark .kpi:first-child span{color:var(--md-sys-color-on-primary-container)}

/* —— 收尾 —— */
.more{margin-top:var(--md-space-4);padding:8px 12px;border-radius:var(--md-shape-m);
  background:var(--md-sys-color-surface-container-low);
  font-size:var(--md-type-label-medium-size);line-height:1.6;
  color:var(--md-sys-color-on-surface-variant)}
.foot{margin-top:var(--md-space-5);padding-top:var(--md-space-3);
  border-top:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 72%,transparent);
  display:flex;align-items:center;justify-content:space-between;gap:var(--md-space-4);
  font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-faint)}
.foot .left{min-width:0;display:flex;flex-wrap:wrap;gap:0 10px}
.foot .keep{white-space:nowrap}
.foot .next{color:var(--md-sys-color-on-primary-container);font-weight:700;white-space:nowrap;
  padding:2px 9px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-primary-container)}
.foot .hint{color:var(--md-sys-color-on-surface-variant);font-weight:600;white-space:nowrap}

/* —— 新单速递里的彩色架位速查 ——
   格底回归中性纸面，漆色名做成实色色块：色名与色块始终在一起；
   色块用可读的深/浅字并与格子背景拉开明度，密集架与深浅主题都不会把色看飘。 */
.rk{margin:8px -10px 0;padding:9px 7px 10px;border-radius:var(--md-shape-m);
  background:var(--md-sys-color-surface-container-lowest);
  border:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 46%,transparent)}
.rk+.rk{margin-top:6px}
.rk-head{display:flex;align-items:center;gap:7px;flex-wrap:wrap;margin-bottom:7px;padding:0 1px}
.rk-title{font-size:var(--md-type-label-large-size);line-height:1.4;font-weight:800;
  color:var(--md-sys-color-on-surface)}
.rk-dims{font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.rk-map{display:flex;flex-direction:column;gap:2px;margin-bottom:7px;
  padding:6px 8px;border-radius:var(--md-shape-s);
  background:var(--md-sys-color-surface-container-low)}
.rk-map-line{font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.rk-map-line.is-own{font-weight:800;color:var(--md-sys-color-on-surface);
  border-left:2px solid var(--md-sys-color-primary);padding-left:6px;margin-left:-6px}
.rk-grid{display:grid;gap:2px}
.rk-grid[data-cols="13"],.rk-grid[data-cols="16"]{gap:1px}
.rk-cell{box-sizing:border-box;position:relative;display:flex;flex-direction:column;justify-content:space-between;
  min-width:0;min-height:38px;padding:2px 3px;border-radius:4px;border:0;
  background:var(--md-sys-color-surface-container-lowest);
  box-shadow:inset 0 0 0 1px color-mix(in oklab,var(--md-sys-color-outline-variant) 68%,transparent);
  color:var(--md-sys-color-on-surface);font-variant-numeric:tabular-nums;overflow:hidden}
.rk-cell.is-own{background:color-mix(in oklab,var(--md-sys-color-primary) 9%,var(--md-sys-color-surface-container-lowest));
  box-shadow:inset 0 0 0 1.8px var(--md-sys-color-primary)}
.rk-cell.is-other{opacity:1}
.rk-cell.is-empty{background:color-mix(in oklab,var(--md-sys-color-surface-container-low) 42%,transparent);
  box-shadow:none;color:var(--md-sys-color-on-surface-faint);padding:2px 3px}
.rk-cell.is-empty .rk-num{opacity:.55}
.rk-cell.is-reserved{background:var(--md-sys-color-surface-container);box-shadow:none;
  color:var(--md-sys-color-on-surface-variant);align-items:center;justify-content:center;font-weight:700}
.rk-cell.is-sep{background:color-mix(in oklab,var(--md-sys-color-surface-container-high) 66%,transparent);
  box-shadow:none;align-items:center;justify-content:center;
  color:var(--md-sys-color-on-surface-variant);font-weight:700}
.rk-top{display:flex;align-items:center;gap:3px;min-width:0;line-height:1.25}
.rk-num{flex:none;font-style:normal;font-size:7px;line-height:1.25;font-weight:700;
  white-space:nowrap;color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.rk-dir{flex:none;padding:0 2px;border-radius:2px;font-size:6px;line-height:1.25;font-weight:700;
  background:var(--md-sys-color-surface-container-high);color:var(--md-sys-color-on-surface-variant)}
.rk-flag{flex:none;margin-left:auto;font-style:normal;font-family:var(--md-font-plain);
  min-width:8px;font-size:6px;line-height:1.3;font-weight:900;padding:0 2px;border-radius:2px;
  text-align:center;letter-spacing:0;box-sizing:border-box}
.rk-flag[data-variant="p"]{background:var(--md-variant-p);color:var(--md-on-variant-p);
  border:1px solid var(--md-variant-p);font-family:var(--md-font-plain);font-weight:900}
.rk-flag[data-variant="trial"]{background:var(--md-sys-color-tertiary-container);
  color:var(--md-sys-color-on-tertiary-container);
  border:1px solid color-mix(in oklab,var(--md-sys-color-tertiary) 45%,transparent)}
.rk-tag{box-sizing:border-box;display:inline-flex;align-items:center;justify-content:center;align-self:flex-start;max-width:100%;
  padding:0 3px;border-radius:3px;background:var(--rk-paint,var(--md-sys-color-outline));
  color:var(--rk-ink,#fff);font-size:7px;line-height:1.5;font-weight:800;letter-spacing:0;
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis;
  box-shadow:0 0 0 .75px color-mix(in oklab,var(--rk-paint,var(--md-sys-color-outline)) 55%,var(--md-sys-color-on-surface))}
.rk-code{box-sizing:border-box;display:block;max-width:100%;font-family:var(--md-font-mono);font-size:7.4px;line-height:1.3;
  font-weight:800;letter-spacing:-.025em;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;
  color:var(--md-sys-color-on-surface);font-variant-numeric:tabular-nums}
.rk-grid[data-cols="13"] .rk-cell,.rk-grid[data-cols="16"] .rk-cell{min-height:38px;padding:3px 1px;row-gap:1px}
.rk-grid[data-cols="13"] .rk-top,.rk-grid[data-cols="16"] .rk-top{align-items:center;gap:2px;padding:0 1px}
.rk-grid[data-cols="13"] .rk-num,.rk-grid[data-cols="16"] .rk-num{font-size:6.8px}
.rk-grid[data-cols="13"] .rk-dir,.rk-grid[data-cols="16"] .rk-dir{font-size:5.6px;padding:0 .5px}
.rk-grid[data-cols="13"] .rk-flag,.rk-grid[data-cols="16"] .rk-flag{min-width:6px;font-size:5.8px;padding:0 1px;border:0}
.rk-grid[data-cols="13"] .rk-tag,.rk-grid[data-cols="16"] .rk-tag{align-self:center;width:auto;max-width:100%;
  padding:0 1px;font-weight:800}
.rk-grid[data-cols="16"] .rk-tag{font-size:6.1px}
.rk-grid[data-cols="13"] .rk-tag{font-size:6.9px}
.rk-grid[data-cols="16"] .rk-code{font-size:6.5px;line-height:1.3;text-align:center}
.rk-grid[data-cols="13"] .rk-code{font-size:7.4px;line-height:1.3;text-align:center}
.rk-grid[data-cols="13"] .rk-digit,.rk-grid[data-cols="16"] .rk-digit{font-size:6.6px;line-height:1.35}
.rk-digit{font-size:6.4px;line-height:1.35;font-weight:700}
.rk-split{grid-column:auto;background:linear-gradient(90deg,transparent 45%,
  var(--md-sys-color-outline) 45%,var(--md-sys-color-outline) 55%,transparent 55%);opacity:.6}
.rk-warn{display:flex;align-items:flex-start;gap:5px;margin-top:6px;padding:5px 8px;
  border-radius:var(--md-shape-s);
  background:color-mix(in oklab,var(--md-sys-color-warning) 13%,transparent);
  font-size:var(--md-type-label-small-size);line-height:1.5;
  font-weight:700;color:var(--md-sys-color-warning)}
.rk-warn-ico{width:13px;height:13px;flex:none;margin-top:1px}
.rk-note{margin-top:6px;font-size:10px;line-height:1.55;text-wrap:balance;
  color:var(--md-sys-color-on-surface-faint)}
.rk-tail{margin-top:6px;padding:0 1px;font-size:10px;line-height:1.5;
  color:var(--md-sys-color-on-surface-faint)}
.rk-cell{--rk-paint:var(--md-sys-color-outline);--rk-ink:#fff}
.rk-cell[data-paint="高亮黑"]{--rk-paint:var(--md-paint-highlight-black);--rk-ink:#fff}
.rk-cell[data-paint="酒红"]{--rk-paint:var(--md-paint-wine);--rk-ink:#fff}
.rk-cell[data-paint="铂金棕"]{--rk-paint:var(--md-paint-platinum-brown);--rk-ink:#fff}
.rk-cell[data-paint="宫廷米"]{--rk-paint:var(--md-paint-palace-beige);--rk-ink:#101416}
.rk-cell[data-paint="冰岛灰"]{--rk-paint:var(--md-paint-iceland-grey);--rk-ink:#101416}
.rk-cell[data-paint="女王紫"]{--rk-paint:var(--md-paint-queen-purple);--rk-ink:#fff}
.rk-cell[data-paint="科技灰"]{--rk-paint:var(--md-paint-tech-grey);--rk-ink:#fff}
.rk-cell[data-paint="科技品红"]{--rk-paint:var(--md-paint-tech-magenta);--rk-ink:#fff}
.rk-cell[data-paint="天青月白"]{--rk-paint:var(--md-paint-sky-white);--rk-ink:#101416}
.rk-cell[data-paint="瓦当绿"]{--rk-paint:var(--md-paint-eave-green);--rk-ink:#fff}
.rk-cell[data-paint="碧霄蓝"]{--rk-paint:var(--md-paint-azure-blue);--rk-ink:#fff}
.rk-cell[data-paint="激情红"]{--rk-paint:var(--md-paint-passion-red);--rk-ink:#fff}
.rk-cell[data-paint="未知"]{--rk-paint:var(--md-sys-color-outline-variant);--rk-ink:var(--md-sys-color-on-surface)}

/* —— 件别在架位格里的强识别 ——
   不靠读字：基础版是中性格底 + 实色漆名条；杠P 是暖橙斜纹底、切角 P 标与漆名斜纹样块；
   试装是紫调虚线框 + 试标。三条语义与主色（本单描边）、三级色（试装）互不抢占。 */
.rk-legend{display:inline-flex;align-items:center;gap:8px;margin-left:auto;
  font-size:9.5px;line-height:1.5;font-weight:700;color:var(--md-sys-color-on-surface-variant);white-space:nowrap}
.rk-lg{display:inline-flex;align-items:center;gap:3px}
.rk-lg-box{width:10px;height:10px;border-radius:2px;background:var(--md-sys-color-surface-container-lowest);
  box-shadow:inset 0 0 0 1px color-mix(in oklab,var(--md-sys-color-outline-variant) 78%,transparent)}
.rk-lg-p,.rk-lg-trial{display:inline-flex;align-items:center;justify-content:center;
  width:10px;height:10px;border-radius:2px;font-style:normal;font-size:7px;line-height:1;font-weight:900}
.rk-lg-p{background:var(--md-variant-p);color:var(--md-on-variant-p);border-radius:2px 6px 3px 3px}
.rk-lg-trial{background:color-mix(in oklab,var(--md-sys-color-tertiary-container) 72%,var(--md-sys-color-surface-container-lowest));
  color:var(--md-sys-color-on-tertiary-container);
  box-shadow:inset 0 0 0 1px color-mix(in oklab,var(--md-sys-color-tertiary) 62%,transparent)}
.rk-cell[data-variant="p"]{
  background:repeating-linear-gradient(135deg,
    color-mix(in oklab,var(--md-variant-p) 13%,var(--md-variant-p-container)) 0 2px,
    color-mix(in oklab,var(--md-variant-p-container) 82%,var(--md-sys-color-surface-container-lowest)) 2px 4px);
  box-shadow:inset 0 0 0 1.7px var(--md-variant-p);
  border-radius:3px 12px 4px 4px}
.rk-cell.is-own[data-variant="p"]{box-shadow:inset 0 0 0 1.8px var(--md-sys-color-primary)}
.rk-cell[data-variant="p"] .rk-top{gap:1px;padding-right:11px}
.rk-cell[data-variant="p"] .rk-flag{
  position:absolute;top:0;right:0;z-index:1;margin:0;
  display:inline-flex;align-items:center;justify-content:center;
  width:12px;height:12px;min-width:12px;padding:0;border:0;border-radius:0 0 0 5px;
  background:var(--md-variant-p);color:var(--md-on-variant-p);
  font-family:var(--md-font-plain);font-size:8px;line-height:1;font-weight:900;
  box-shadow:inset 0 0 0 .5px color-mix(in oklab,var(--md-on-variant-p) 22%,transparent)}
.rk-cell[data-variant="p"] .rk-tag{gap:1.5px;padding:0 2px;border-radius:2px;
  box-shadow:0 0 0 1px var(--md-variant-p)}
.rk-cell[data-variant="p"] .rk-tag.has-sw{padding:0 2px 0 1px}
.rk-cell[data-variant="p"] .rk-tag.has-sw::before{content:"";flex:none;width:4.5px;height:5.5px;border-radius:.5px;
  background:repeating-linear-gradient(135deg,var(--rk-ink) 0 1.1px,transparent 1.1px 2.4px),var(--rk-paint);
  box-shadow:0 0 0 .5px var(--rk-ink)}
.rk-cell[data-variant="trial"]{
  background:color-mix(in oklab,var(--md-sys-color-tertiary-container) 24%,var(--md-sys-color-surface-container-lowest));
  box-shadow:inset 0 0 0 1.2px color-mix(in oklab,var(--md-sys-color-tertiary) 46%,transparent)}
.rk-cell[data-variant="trial"]::after{content:"";position:absolute;inset:0;border-radius:inherit;pointer-events:none;
  border:1px dashed color-mix(in oklab,var(--md-sys-color-tertiary) 72%,transparent)}
.rk-cell[data-variant="trial"] .rk-top{gap:1px;padding-right:11px}
.rk-cell[data-variant="trial"] .rk-flag{
  position:absolute;top:1px;right:1px;z-index:1;margin:0;
  display:inline-flex;align-items:center;justify-content:center;
  width:10px;height:10px;min-width:10px;padding:0;
  border:1px solid color-mix(in oklab,var(--md-sys-color-tertiary) 45%,transparent);
  border-radius:3px;background:var(--md-sys-color-tertiary-container);color:var(--md-sys-color-on-tertiary-container);
  font-size:7px;line-height:1;font-weight:900}
.rk-grid[data-cols="13"] .rk-cell[data-variant="p"] .rk-flag,
.rk-grid[data-cols="16"] .rk-cell[data-variant="p"] .rk-flag{min-width:12px;font-size:8px;padding:0;border:0}
.rk-grid[data-cols="13"] .rk-cell[data-variant="trial"] .rk-flag,
.rk-grid[data-cols="16"] .rk-cell[data-variant="trial"] .rk-flag{min-width:10px;font-size:7px;padding:0;
  border:1px solid color-mix(in oklab,var(--md-sys-color-tertiary) 45%,transparent)}

/* ==================== 新单速递 ==================== */
.orders{display:flex;flex-direction:column;gap:12px;margin-top:var(--md-space-4)}
.order{padding:12px 14px 11px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low);
  border:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 58%,transparent)}
.order.delivery{background:color-mix(in srgb, var(--md-sys-color-warning) 6%, var(--md-sys-color-surface-container-low));
  border-color:color-mix(in srgb, var(--md-sys-color-warning) 28%, var(--md-sys-color-outline-variant))}
.ohead{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
.seq{flex:none;padding:1px 9px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-primary);color:var(--md-sys-color-on-primary);
  font-size:var(--md-type-label-medium-size);line-height:1.55;font-weight:800;
  font-variant-numeric:tabular-nums;white-space:nowrap;letter-spacing:.02em}
.delivery .seq{background:var(--md-sys-color-warning);color:var(--md-sys-color-on-warning)}
.who2{font-size:var(--md-type-title-small-size);line-height:1.4;font-weight:800;
  color:var(--md-sys-color-on-surface);overflow-wrap:anywhere}
.ohead .chip{font-size:11px;line-height:1.55;padding:1px 8px;
  background:var(--md-sys-color-surface-container-high);
  color:var(--md-sys-color-on-surface-variant)}
.ohead .when{margin-left:auto;font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-faint);white-space:nowrap;font-variant-numeric:tabular-nums}
.oboard{margin-top:6px;font-size:var(--md-type-label-medium-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums;overflow-wrap:anywhere}
.oboard b{font-family:var(--md-font-mono);font-weight:700;color:var(--md-sys-color-on-surface)}
.osum{margin-top:3px;font-size:var(--md-type-label-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.osum .anum{font-weight:800;color:var(--md-sys-color-on-surface)}
.ovin{display:inline-flex;align-items:center;gap:6px;margin-top:6px;padding:3px 9px 3px 8px;
  border-radius:var(--md-shape-s);
  background:var(--md-sys-color-surface-container);
  color:var(--md-sys-color-on-surface);
  font-size:var(--md-type-label-small-size);line-height:1.5;
  font-variant-numeric:tabular-nums;max-width:100%}
.ovin-label{flex:none;font-weight:700;letter-spacing:.03em;color:var(--md-sys-color-on-surface-variant)}
.ovin-value{min-width:0;font-weight:700;overflow-wrap:anywhere}
.ovin-value .anum{font-family:var(--md-font-mono);font-weight:800;color:inherit}

.otable{margin-top:9px;--ocol:212px 44px minmax(0,1fr)}
.osumrow{display:flex;align-items:center;flex-wrap:wrap;gap:2px 8px;margin-top:4px}
.osumrow .osum{margin-top:0}
.osumrow .ovariants{margin-top:0;margin-left:auto}
.oheadrow{display:grid;grid-template-columns:var(--ocol);
  align-items:center;column-gap:8px;padding:3px 0 5px;
  border-bottom:1px solid var(--md-sys-color-outline-variant);
  font-size:10px;line-height:1.4;font-weight:700;letter-spacing:.06em;
  color:var(--md-sys-color-on-surface-variant)}
.oheadrow span:nth-child(2){text-align:center}
.oheadrow.sn2{grid-template-columns:minmax(0,1fr) 84px}
.oitems{list-style:none;margin:0;padding:0}
.oitem{padding:7px 0;border-bottom:1px solid
  color-mix(in oklab,var(--md-sys-color-outline-variant) 56%, transparent)}
.oitem:last-child{border-bottom:0}
.oline{display:grid;grid-template-columns:var(--ocol);
  align-items:baseline;column-gap:8px;min-width:0}
.oline.dline{grid-template-columns:minmax(0,1fr) 84px;align-items:center}
.oline:not(.dline) .opart{min-height:38px}
.opart{display:flex;flex-direction:column;align-items:flex-start;gap:0;min-width:0}
.opart-main{display:flex;align-items:center;gap:4px;min-width:0;flex-wrap:wrap}
.opart .code{font-size:var(--md-type-title-small-size);line-height:1.3;letter-spacing:0}
.opart .oname{margin-left:1px;font-size:var(--md-type-label-large-size);line-height:1.35;
  font-weight:600;color:var(--md-sys-color-on-surface-variant);overflow-wrap:anywhere}
.opart .ofull{font-family:var(--md-font-mono);font-size:0.6rem;line-height:1.25;
  letter-spacing:.01em;color:var(--md-sys-color-on-surface-variant);opacity:.82;
  white-space:nowrap}
.opart .side{line-height:1.5}
.opart .paint{font-size:0.6rem;gap:2px;padding:1px 5px 1px 4px}
.opart .paint[data-variant="p"]{padding-right:6px;border-width:1px}
.opart .vmark{padding:0 4px}
.opart .vmark[data-variant="p"]{font-size:10px;line-height:1.25;padding:0 5px;min-height:16px;border-radius:4px}
.oitem.is-p,.row.is-p{background:linear-gradient(90deg,
  color-mix(in oklab,var(--md-variant-p) 8%,transparent), transparent 72%)}
.oitem.is-p .opart .code,.row.is-p .code{color:var(--md-on-variant-p-container)}
.oitem.is-trial .opart .code,.row.is-trial .code{color:var(--md-sys-color-on-tertiary-container)}
.oqty{display:flex;align-items:baseline;justify-content:center;justify-self:center;gap:2px;
  min-width:32px;padding:0;border-radius:0;
  background:none;color:var(--md-sys-color-on-surface);
  line-height:1.35;white-space:nowrap;font-variant-numeric:tabular-nums}
.qnum{font-size:var(--md-type-title-small-size);font-weight:800;letter-spacing:-.01em}
.qunit{font-size:10px;line-height:1;font-weight:700;letter-spacing:.02em;
  color:var(--md-sys-color-on-surface-variant);opacity:1}
.oaddr{min-width:0;font-size:0.8125rem;line-height:1.55;
  color:var(--md-sys-color-on-surface);font-variant-numeric:tabular-nums;
  overflow-wrap:anywhere}
.oaddr .au{display:inline-flex;align-items:baseline;gap:.22em;white-space:nowrap;max-width:100%}
.oaddr .anum{display:inline-block;padding:1px 5px;border-radius:4px;
  background:color-mix(in srgb, var(--md-sys-color-primary-container) 72%, transparent);
  color:var(--md-sys-color-on-primary-container);
  font-family:var(--md-font-mono);font-size:0.8125rem;
  font-weight:800;line-height:1.32;letter-spacing:-.01em;white-space:nowrap}
.oaddr .aparity{font-size:0.625rem;color:var(--md-sys-color-on-surface-variant);opacity:.86}
.oaddr .asep{font-style:normal;color:var(--md-sys-color-outline);margin:0 1px 0 -.22em}
.oaddr .aexcl{display:inline-flex;align-items:baseline;gap:.18em;margin-left:.1em;
  padding:1px 4px;border-radius:4px;white-space:nowrap;
  background:color-mix(in srgb, var(--md-sys-color-warning) 17%, transparent);
  color:var(--md-sys-color-on-surface-variant);
  font-size:0.625rem;line-height:1.38;font-weight:700}
.oaddr .aexcl .anum{padding:0;border-radius:0;background:none;
  color:var(--md-sys-color-on-surface);font-size:0.6875rem;line-height:1.3}
.oaddr .aexcl .asep{font-style:normal;color:inherit;margin:0;opacity:.78}

.ofacts{display:flex;flex-wrap:wrap;align-items:baseline;gap:3px 12px;margin-top:8px}
.ofact{font-size:var(--md-type-label-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums;overflow-wrap:anywhere}
.ofact .anum{font-family:var(--md-font-mono);font-weight:700;color:var(--md-sys-color-on-surface)}
.ofoot{margin-top:6px;padding-top:5px;border-top:1px solid color-mix(in oklab,var(--md-sys-color-outline-variant) 56%, transparent);
  display:flex;align-items:baseline;gap:var(--md-space-3);
  font-size:var(--md-type-label-small-size);line-height:1.5;color:var(--md-sys-color-on-surface-faint)}
.raw{margin:7px 0 0;padding:8px 10px;border-radius:var(--md-shape-s);
  background:var(--md-sys-color-surface-container);font-family:var(--md-font-mono);
  font-size:12px;line-height:1.6;white-space:pre-wrap;word-break:break-word;
  color:var(--md-sys-color-on-surface-variant)}

"#;

fn fact(label: &str, value: &str) -> String {
    if value.trim().is_empty() {
        return String::new();
    }
    format!(
        r#"<div class="fact"><span>{}</span><b>{}</b></div>"#,
        esc(label),
        esc(value)
    )
}

/// 这条说明是不是「要去核对一下」的事。
fn is_alert(note: &str) -> bool {
    ["待补", "待齐", "待核", "缺"]
        .iter()
        .any(|word| note.contains(word))
}

/// 一行的元信息：单数、序、库位、看板，最后是待核。
fn item_meta(item: &Item) -> String {
    let mut bits: Vec<String> = Vec::new();
    if item.docs > 0 {
        bits.push(format!("{} 单", item.docs));
    }
    if !item.seq_text.is_empty() && item.seq_text != "待补" {
        bits.push(format!("序 {}", item.seq_text));
    }
    if !item.location_text.is_empty() && item.location_text != "待补" {
        bits.push(item.location_text.clone());
    }
    if !item.boards.is_empty() {
        let mut shown = item
            .boards
            .iter()
            .take(MAX_BOARDS)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        if item.boards.len() > MAX_BOARDS {
            shown.push_str(&format!(" +{}", item.boards.len() - MAX_BOARDS));
        }
        bits.push(format!("看板 {shown}"));
    }
    let mut out = bits
        .into_iter()
        .map(|bit| format!(r"<span>{}</span>", esc(&bit)))
        .collect::<Vec<_>>()
        .join("");
    for note in &item.notes {
        // 待核（待补、待齐、缺…）才用警示色；「另含某某第几序」只是说明，
        // 同一种颜色出现在两种意思上，警告就不警告了。
        let tag = if is_alert(note) { "em" } else { "b" };
        out.push_str(&format!(r"<span><{tag}>{}</{tag}></span>", esc(note)));
    }
    out
}

/// 分组区块；返回 (HTML, 少画了几种物料)。
fn groups_html(card: &Card) -> (String, usize) {
    let mut out = String::from(r#"<div class="groups">"#);
    let mut rows = 0usize;
    let mut drawn = 0usize;
    // 一张图只画得下几组，先画最忙的那几组（单多的在前）：
    // 周期视图里排在后面的雾灯不该整片落下。
    let mut order: Vec<usize> = (0..card.groups.len()).collect();
    order.sort_by(|a, b| {
        card.groups[*b]
            .docs
            .cmp(&card.groups[*a].docs)
            .then(a.cmp(b))
    });
    for index in order.into_iter().take(MAX_GROUPS) {
        let group = &card.groups[index];
        let mut body = String::new();
        let mut in_group = 0usize;
        for item in &group.items {
            if rows >= MAX_ROWS || in_group >= MAX_ITEMS {
                break;
            }
            rows += 1;
            in_group += 1;
            let side = if item.side.is_empty() {
                String::new()
            } else {
                format!(r#"<i class="side">{}</i>"#, esc(&item.side))
            };
            let (paint, variant) = item_style(item, &group.name);
            let paint = paint_html(paint.as_ref(), variant);
            let mark = variant_mark_html(variant);
            let row_class = match variant {
                Some(Variant::P) => "row is-p",
                Some(Variant::Trial) => "row is-trial",
                None => "row",
            };
            body.push_str(&format!(
                r#"<div class="{row_class}"><div class="who"><b class="code">{}</b>{side}{paint}{mark}</div><div class="qty">{}</div><div class="meta">{}</div></div>"#,
                esc(&item.key),
                esc(&item.quantity_text),
                item_meta(item),
            ));
            drawn += 1;
        }
        if body.is_empty() {
            continue;
        }
        let mut meta = Vec::new();
        if group.count > 1 {
            meta.push(format!("{} 种", group.count));
        }
        meta.push(format!("{} 单", group.docs));
        if !group.quantity_text.is_empty() {
            meta.push(group.quantity_text.clone());
        }
        if in_group < group.items.len() {
            meta.push(format!("另有 {} 种", group.items.len() - in_group));
        }
        out.push_str(&format!(
            r#"<div class="group"><div class="ghead"><span class="gname">{}</span><span class="gmeta">{}</span></div>{body}</div>"#,
            esc(&group.name),
            esc(&meta.join(" · ")),
        ));
    }
    out.push_str("</div>");
    (out, card.total_items.max(0) as usize - drawn)
}

fn mix_html(card: &Card) -> String {
    let total: i64 = card.suppliers.iter().map(|s| s.docs.max(0)).sum();
    if total <= 0 || card.suppliers.is_empty() {
        return String::new();
    }
    let mut bars = String::new();
    let mut legend = String::new();
    for (index, supplier) in card.suppliers.iter().enumerate() {
        let class = format!("s{}", index % 5 + 1);
        // 用 flex-grow 分配：供应商再多也不会因为每条至少 1% 而溢出一条 103% 的条。
        bars.push_str(&format!(
            r#"<i class="{class}" style="flex-grow:{}"></i>"#,
            supplier.docs.max(0)
        ));
        let pct = supplier.docs.max(0) as f64 / total as f64 * 100.0;
        legend.push_str(&format!(
            r#"<span class="{class}"><b>{}</b> {} 单 <i class="pct">{pct:.0}%</i></span>"#,
            esc(&supplier.name),
            supplier.docs
        ));
    }
    format!(
        r#"<div class="panel"><h3>供应商构成 · {} 家</h3><div class="mixbar">{bars}</div><div class="mixleg">{legend}</div></div>"#,
        card.suppliers.len()
    )
}

fn shifts_html(card: &Card) -> String {
    let Some(shifts) = card.shifts else {
        return String::new();
    };
    let total = shifts.day + shifts.night;
    if total <= 0 {
        return String::new();
    }
    let day = (shifts.day.max(0) as f64 / total as f64 * 100.0).max(if shifts.day > 0 {
        1.0
    } else {
        0.0
    });
    let night = (shifts.night.max(0) as f64 / total as f64 * 100.0).max(if shifts.night > 0 {
        1.0
    } else {
        0.0
    });
    format!(
        r#"<div class="panel"><h3>班次构成 · {} 单</h3><div class="splitbar"><i class="splitday" style="width:{day:.2}%"></i><i class="splitnight" style="width:{night:.2}%"></i></div><div class="shiftleg"><span class="splitday"><b>白班</b> {} 单 <i class="pct">{day_pct:.0}%</i></span><span class="splitnight"><b>夜班</b> {} 单 <i class="pct">{night_pct:.0}%</i></span></div></div>"#,
        total,
        shifts.day,
        shifts.night,
        day_pct = shifts.day.max(0) as f64 / total as f64 * 100.0,
        night_pct = shifts.night.max(0) as f64 / total as f64 * 100.0,
    )
}

fn warn_icon(class: &str) -> String {
    format!(
        r#"<svg class="{}" viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3 2.6 19.5h18.8L12 3Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/><path d="M12 9.5v5M12 16.8v.6" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>"#,
        class
    )
}

fn ranges_html(card: &Card) -> String {
    if card.ranges.is_empty() && card.pending <= 0 {
        return String::new();
    }
    let mut rows = String::new();
    for row in &card.ranges {
        let mut sups = String::new();
        for sup in &row.suppliers {
            let sup_chip = if sup.pending > 0 {
                format!(
                    r#"<span class="rchip rchip-soft">待出库 {}</span>"#,
                    sup.pending
                )
            } else {
                String::new()
            };
            let mut spans = String::new();
            for span in &sup.spans {
                let day = if span.day.is_empty() {
                    span.date.get(5..).unwrap_or("").to_string()
                } else {
                    span.day.clone()
                };
                spans.push_str(&format!(
                    r#"<span class="rspan"><i class="rday" data-day="{}">{}</i><b>{}</b><span class="runit">序</span></span>"#,
                    esc(&day),
                    esc(&day),
                    esc(&span.seqs),
                ));
            }
            if sup.omitted > 0 {
                spans.push_str(&format!(
                    r#"<span class="rmore">另 {} 天</span>"#,
                    sup.omitted
                ));
            }
            sups.push_str(&format!(
                r#"<div class="rsup"><span class="rname">{}</span><span class="rstat">{} 单 · {} 序</span>{}<span class="rspans">{}</span></div>"#,
                esc(&sup.name),
                sup.docs,
                sup.sequences,
                sup_chip,
                spans,
            ));
        }
        rows.push_str(&format!(
            r#"<div class="rrow"><div class="rhead"><span class="rpart">{}</span><span class="rtotal"><b>{}</b> 单 · <b>{}</b> 序</span></div>{}</div>"#,
            esc(&row.part),
            row.docs,
            row.sequences,
            sups,
        ));
    }
    let banner = if card.pending > 0 {
        format!(
            r#"<div class="rpending" role="note">{}<span>待出库</span><b>{}</b><span>板 · 尚未排完</span></div>"#,
            warn_icon("rpending-ico"),
            card.pending
        )
    } else {
        String::new()
    };
    let body = if rows.is_empty() {
        r#"<div class="ranges-empty">尚未排完，序号区间待补</div>"#.to_string()
    } else {
        format!(r#"<div class="rrows">{rows}</div>"#)
    };
    format!(
        r#"<div class="ranges{}"><h3>排序速查<span class="rhint">按部位与自然日 · 序号区间</span></h3>{}{}</div>"#,
        if card.pending > 0 { " has-pending" } else { "" },
        banner,
        body,
    )
}

fn summary_facts(card: &Card) -> String {
    let mut facts = String::new();
    if !card.quantities.is_empty() {
        facts.push_str(&fact("需求量", &card.quantities));
    }
    // 库位只在两位以内点名：格子写不下就会被省略号吃掉；每个物料自己的库位在下面每行的
    // 元信息里都写着，这里只需要给个数。
    let places = match card.locations.as_slice() {
        [] => "待补".to_string(),
        [one] => format!("1 位 · {one}"),
        [one, two] => format!("2 位 · {one}、{two}"),
        all => format!("{} 位", all.len()),
    };
    facts.push_str(&fact("需求位", &places));
    facts.push_str(&fact("SOG · SOO", &format!("{} · {}", card.sog, card.soo)));
    // 共板写 0 单也有意义：读者不必猜「没写是没有，还是没统计」。
    facts.push_str(&fact("共板", &format!("{} 单", card.mixed)));
    if let Some(deliveries) = card.deliveries {
        let waiting = if deliveries.waiting > 0 {
            format!("{} 张 · 待发 {}", deliveries.total, deliveries.waiting)
        } else {
            format!("{} 张 · 已发齐", deliveries.total)
        };
        facts.push_str(&fact("配送单", &waiting));
    }
    if card.sequences > 0 {
        facts.push_str(&fact(
            "平均每序",
            &format!("{:.1} 单", card.docs as f64 / card.sequences as f64),
        ));
    }
    format!(r#"<div class="facts">{facts}</div>"#)
}

/// 把统计卡片状态排成整页 HTML。
pub fn html(card: &Card, theme: Theme) -> String {
    let css = format!("{DESIGN_SYSTEM}{CSS}");
    let title = if card.title.is_empty() {
        "排序统计"
    } else {
        &card.title
    };
    let lag = lag_text(card.lag);
    let stamp_text = if lag.is_empty() {
        format!("出图 {}", stamp())
    } else {
        format!("出图 {} · {}", stamp(), lag)
    };
    // 日期与星期是同一件事（哪一天），中间用空格；班次时段才是另一件事。
    let day = [card.date.as_str(), card.weekday.as_str()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let mut sub = [day.as_str(), card.window.as_str()]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ");
    if !card.scope.is_empty() {
        if !sub.is_empty() {
            sub.push_str(" · ");
        }
        sub.push_str("筛选 ");
        sub.push_str(&card.scope);
    }

    // 只有配送单时把总数和待发放在首行，省去全为零的排序指标与库位占位。
    let delivery_only = card.deliveries.filter(|d| card.docs == 0 && d.total > 0);
    let metrics = if let Some(d) = delivery_only {
        vec![(d.total, "配送单"), (d.waiting, "待发货"), (0, "排序单")]
    } else {
        vec![
            (card.docs, "排序单"),
            (card.sequences, "序"),
            (card.board_count, "看板"),
            (card.material_count, "物料种数"),
        ]
    };
    let mut kpis = String::new();
    for (count, label) in metrics {
        kpis.push_str(&format!(
            r#"<div class="kpi"><b>{count}</b><span>{label}</span></div>"#
        ));
    }
    let facts = if delivery_only.is_some() {
        String::new()
    } else {
        summary_facts(card)
    };
    let ranges = if delivery_only.is_some() {
        String::new()
    } else {
        ranges_html(card)
    };

    let mix = mix_html(card);
    let shifts = shifts_html(card);
    let panels = if mix.is_empty() && shifts.is_empty() {
        String::new()
    } else {
        format!(r#"<div class="panels">{mix}{shifts}</div>"#)
    };

    let notes = if card.notes.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="notes">⚠ {}</div>"#,
            esc(&card.notes.join(" · "))
        )
    };

    let variant_counts = card_variant_counts(card);
    let variants = if variant_counts.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="vsummary"><span class="vsummary-label">本批含</span>{}</div>"#,
            variant_counts.html()
        )
    };
    let (groups, omitted) = groups_html(card);
    let more = if omitted == 0 {
        String::new()
    } else {
        format!(
            r#"<div class="more">图上还有 {omitted} 种物料没有画完 · 发「排序统计 全文」取完整文字</div>"#
        )
    };

    let mut foot_parts = vec![format!(
        "远天排序台 · 采集 {}",
        clock(card.through, "%m-%d %H:%M")
    )];
    if !card.prefix.is_empty() {
        foot_parts.push(format!("看板号省略前缀 {}", card.prefix));
    }
    let foot_left = foot_parts
        .iter()
        .map(|part| format!(r#"<span class="keep">{}</span>"#, esc(part)))
        .collect::<String>();

    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><style>{css}</style></head>
<body class="scheme-sort md-text{theme}"><div class="shot"><div class="card md-card">
<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>远天排序台<span class="md-kicker-en">SORT CONSOLE</span></div><span class="md-stamp">{stamp_text}</span></div>
<div class="head"><h1>{title}</h1><span class="pill">{label}</span></div>
<div class="sub">{sub}</div>
<hr class="rule md-rule">
<div class="kpis">{kpis}</div>
{ranges}
{facts}
{panels}
{notes}
{variants}
{groups}
{more}
<div class="foot"><span class="left">{foot_left}</span><span class="next">「排序统计 全文」取文字版</span></div>
</div></div></body></html>"#,
        css = css,
        theme = theme.class(),
        stamp_text = esc(&stamp_text),
        title = esc(title),
        label = esc(&card.label),
        sub = esc(&sub),
        facts = facts,
        ranges = ranges,
        panels = panels,
        notes = notes,
        variants = variants,
        groups = groups,
        more = more,
        foot_left = foot_left,
    )
}

// ==================== 新单速递 ====================

#[derive(Clone, Debug, Default)]
struct ParsedItem {
    code: String,
    name: String,
    side: String,
    quantity: String,
    address: String,
}

#[derive(Clone, Debug, Default)]
struct ParsedSection {
    title: String,
    supplier: String,
    part: String,
    status: String,
    board_line: String,
    summary: String,
    items: Vec<ParsedItem>,
    facts: Vec<String>,
    raw: Vec<String>,
}

fn split_header(line: &str) -> (String, Vec<String>) {
    let mut parts = line.split('｜').map(str::trim).filter(|s| !s.is_empty());
    let title = parts.next().unwrap_or("").to_string();
    (title, parts.map(str::to_string).collect())
}

fn split_sides(text: &str) -> (String, String) {
    let text = text.trim();
    for side in ["左", "右"] {
        if let Some(head) = text.strip_suffix(side) {
            return (head.trim().to_string(), side.to_string());
        }
    }
    (text.to_string(), String::new())
}

/// 站点正文里的一行物料：`9493J16 右｜23 EA｜地址 1-37 奇数、41-47 奇数`。
fn parse_board_item(line: &str) -> Option<ParsedItem> {
    if !line.contains('｜') {
        return None;
    }
    let mut parts = line.split('｜').map(str::trim);
    let who = parts.next()?.trim();
    if who.is_empty() || who.starts_with("地址与明细") {
        return None;
    }
    let quantity = parts.next().unwrap_or("").trim().to_string();
    let address = parts
        .filter(|part| part.starts_with("地址") || part.starts_with("料车地址"))
        .collect::<Vec<_>>()
        .join("、");
    let (code, side) = split_sides(who);
    Some(ParsedItem {
        code,
        name: String::new(),
        side,
        quantity,
        address,
    })
}

/// 把数量拆成数字与单位：`23 EA` → (`23`, `EA`)，`574452` → (`574452`, ``)。
/// 无法确认单位时整段保留，不猜、不改写原文。
fn split_quantity(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let Some((head, tail)) = raw.rsplit_once(char::is_whitespace) {
        let head = head.trim();
        let tail = tail.trim();
        if !head.is_empty()
            && !tail.is_empty()
            && head.chars().any(|ch| ch.is_ascii_digit())
            && tail
                .chars()
                .all(|ch| ch.is_ascii_alphabetic() || !ch.is_ascii())
        {
            return (head.to_string(), tail.to_string());
        }
    }
    // 兼容 `23EA` 这类紧贴单位的旧写法；前段必须是纯数字（可带小数点）。
    if let Some(cut) = raw
        .char_indices()
        .rev()
        .find(|(_, ch)| !ch.is_ascii_alphabetic())
        .map(|(index, ch)| index + ch.len_utf8())
        && cut < raw.len()
        && cut > 0
    {
        let (head, tail) = raw.split_at(cut);
        if head
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.' || ch == ',')
            && head.chars().any(|ch| ch.is_ascii_digit())
        {
            return (head.to_string(), tail.to_string());
        }
    }
    (raw.to_string(), String::new())
}

fn push_escaped(out: &mut String, text: &str) {
    out.push_str(&esc(text));
}

/// 把一段正文里的数字与字母数字编号（地址、料位、车号）逐段加粗，
/// 非数字的说明文字（奇数 / 偶数 / 地址）仍用弱一档的字重。
/// 只改变呈现，不改原文：前导零、跳号与范围写法都原样保留。
fn rich_text_html(raw: &str, address: bool) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 24);
    let mut plain = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_ascii_alphanumeric() {
            let start = i;
            i += 1;
            while i < chars.len() {
                let next = chars[i];
                let connector = matches!(next, '-' | '–' | '—' | '~' | '～' | '/')
                    && i + 1 < chars.len()
                    && chars[i + 1].is_ascii_alphanumeric();
                if next.is_ascii_alphanumeric() || connector {
                    i += 1;
                } else {
                    break;
                }
            }
            let token: String = chars[start..i].iter().collect();
            if token.chars().any(|c| c.is_ascii_digit()) {
                push_escaped(&mut out, &plain);
                plain.clear();
                out.push_str(&format!(r#"<b class="anum">{}</b>"#, esc(&token)));
            } else {
                plain.push_str(&token);
            }
            continue;
        }
        if address {
            let parity = (ch == '奇' || ch == '偶') && chars.get(i + 1) == Some(&'数');
            if parity {
                push_escaped(&mut out, &plain);
                plain.clear();
                let word: String = chars[i..i + 2].iter().collect();
                out.push_str(&format!(r#"<span class="aparity">{}</span>"#, esc(&word)));
                i += 2;
                continue;
            }
            if matches!(ch, '、' | '，' | ',' | '；' | ';') {
                push_escaped(&mut out, &plain);
                plain.clear();
                out.push_str(&format!(r#"<i class="asep">{}</i>"#, esc(&ch.to_string())));
                i += 1;
                continue;
            }
        }
        plain.push(ch);
        i += 1;
    }
    push_escaped(&mut out, &plain);
    out
}

/// 料车地址单元格：列头已经说明「料车地址」，行内不再重复「地址」二字，
/// 避免每行都占掉一小段宽度；只有数字段加粗并用主色容器底突出。
/// 每个地址段（如 `1-37 奇数`）连同尾随顿号包成一个不可拆的 `.au`，
/// 换行只发生在段与段之间，奇偶说明不会与前面的数字被拆散。
/// 一个地址段里可能带「（不含 37）」：区间数字保持主色胶囊，排除项单独用
/// 一枚低干扰的警示标签，现场先看到完整范围，再知道哪几个地址不归本零件。
fn address_unit_html(body: &str) -> String {
    let Some(marker) = body.find("不含") else {
        return rich_text_html(body, true);
    };
    let before = &body[..marker];
    let open_len = if before.ends_with('（') || before.ends_with('(') {
        before.chars().last().map(char::len_utf8).unwrap_or(0)
    } else {
        return rich_text_html(body, true);
    };
    let main = &before[..before.len() - open_len];
    let rest = body[marker + "不含".len()..].trim_start();
    let Some((cut, close_len)) = rest
        .char_indices()
        .find(|(_, ch)| *ch == '）' || *ch == ')')
        .map(|(index, ch)| (index, ch.len_utf8()))
    else {
        return rich_text_html(body, true);
    };
    let excluded = rest[..cut].trim();
    let after = rest[cut + close_len..].trim();
    let mut out = rich_text_html(main, true);
    if !main.trim().is_empty() || !excluded.is_empty() {
        out.push_str(r#"<span class="aexcl">不含 "#);
        out.push_str(&rich_text_html(excluded, true));
        out.push_str("</span>");
    }
    if !after.is_empty() {
        out.push_str(&esc(after));
    }
    out
}

fn address_html(raw: &str) -> String {
    let text = raw.trim();
    let text = text
        .strip_prefix("料车地址")
        .or_else(|| text.strip_prefix("地址"))
        .unwrap_or(text)
        .trim_start();
    let is_sep = |ch: char| matches!(ch, '、' | '，' | ',' | '；' | ';');
    let mut units: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for ch in text.chars() {
        if matches!(ch, '（' | '(') {
            depth += 1;
        }
        current.push(ch);
        // 「（不含 37、42）」里的顿号不是地址段分隔符，先包在同一段里再拆排除项。
        if is_sep(ch) && depth == 0 {
            units.push(std::mem::take(&mut current));
            continue;
        }
        if matches!(ch, '）' | ')') {
            depth = (depth - 1).max(0);
        }
    }
    if !current.is_empty() {
        units.push(current);
    }
    let mut out = String::with_capacity(text.len() + 32);
    for unit in units {
        let body_len = unit.trim_end_matches(is_sep).len();
        let (body, tail) = unit.split_at(body_len);
        let inner = address_unit_html(body);
        let mut seps = String::new();
        for ch in tail.chars() {
            seps.push_str(&format!(r#"<i class="asep">{}</i>"#, esc(&ch.to_string())));
        }
        if inner.trim().is_empty() && seps.is_empty() {
            continue;
        }
        out.push_str(&format!(r#"<span class="au">{inner}{seps}</span>"#));
    }
    out
}

fn qty_html(raw: &str) -> String {
    let (number, unit) = split_quantity(raw);
    if unit.is_empty() {
        format!(r#"<span class="qnum">{}</span>"#, esc(&number))
    } else {
        format!(
            r#"<span class="qnum">{}</span><span class="qunit">{}</span>"#,
            esc(&number),
            esc(&unit)
        )
    }
}

/// 站点正文里的一行配送物料：`物料 6608181454BD7 左翼子板盖板｜112 EA`；
/// 老站点不带名称时只有 `物料 6608181454BD7｜574452`。
fn parse_delivery_item(line: &str) -> Option<ParsedItem> {
    let rest = line.strip_prefix("物料 ")?.trim();
    let (who, quantity) = rest.split_once('｜')?;
    let who = who.trim();
    let (code, name) = match who.split_once(char::is_whitespace) {
        Some((code, name)) if !code.is_empty() && !name.trim().is_empty() => {
            (code.trim(), name.trim().to_string())
        }
        _ => (who, String::new()),
    };
    Some(ParsedItem {
        code: code.to_string(),
        name,
        side: String::new(),
        quantity: quantity.trim().to_string(),
        address: String::new(),
    })
}

fn parse_sequence(text: &str, view: &OrderView) -> ParsedSection {
    let mut section = ParsedSection {
        supplier: view.supplier.clone(),
        part: view.part.clone(),
        ..Default::default()
    };
    let delivery =
        view.kind.eq_ignore_ascii_case("delivery") || text.trim_start().starts_with("看板件配送单");
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let Some((head, rest)) = lines.split_first() else {
        return section;
    };
    let (title, meta) = split_header(head);
    if !title.is_empty() {
        section.title = title;
    }
    if let Some(first) = meta.first() {
        // 站点把「供应商 · 部位」放在同一段里；共板或配送单还会在后面接状态与自然日。
        let mut bits = first
            .split('·')
            .map(str::trim)
            .filter(|bit| !bit.is_empty());
        if let Some(name) = bits.next() {
            section.supplier = name.to_string();
        }
        let mut part_done = false;
        for bit in bits {
            if bit.contains("发货") && section.status.is_empty() {
                section.status = bit.to_string();
            } else if !part_done {
                section.part = bit.to_string();
                part_done = true;
            }
        }
    }
    for extra in meta.iter().skip(1) {
        if extra.contains("发货") && section.status.is_empty() {
            section.status = extra.clone();
        }
    }
    for line in rest {
        if line.starts_with("看板 ") || line.starts_with("配送编号") {
            section.board_line = line.to_string();
            continue;
        }
        if line.contains("种零件") || line.contains("种物料") {
            section.summary = line.to_string();
            continue;
        }
        if let Some(item) = if delivery {
            parse_delivery_item(line)
        } else {
            parse_board_item(line)
        } {
            section.items.push(item);
            continue;
        }
        if line.starts_with("批次")
            || line.starts_with("原库位")
            || line.starts_with("目标库位")
            || line.starts_with("车号")
            || line.starts_with("出单 ")
            || line.starts_with("出库单")
            || line.starts_with("地址与明细")
        {
            section.facts.push(line.to_string());
            continue;
        }
        section.raw.push(line.to_string());
    }
    if section.title.is_empty() {
        section.title = if delivery {
            "看板件配送单".into()
        } else if let Some(seq) = view.seq {
            format!("第 {seq} 序")
        } else {
            "排序单".into()
        };
    }
    section
}

/// 与远天排序台一致的短料号：长料号取末七位做主识别（如 `6608509493K34` → `9493K34`），
/// 完整料号在下一行小字保留；本来就短的料号不重复显示第二行。
fn short_code(code: &str) -> &str {
    let code = code.trim();
    if !code.is_ascii() || code.len() <= 7 {
        code
    } else {
        &code[code.len() - 7..]
    }
}

fn order_item_style(
    item: &ParsedItem,
    section: &ParsedSection,
    view: &OrderView,
) -> (Option<PaintStyle>, Option<Variant>) {
    let variant = infer_variant(&item.code);
    let color = infer_color(&item.code, &[section.part.as_str(), view.part.as_str()]);
    (color, variant)
}

/// 站点正文的看板行把方向和出单时间写在一起；卡片右上角已经给出时间，
/// 这里只留下看板号与方向，避免同一张卡上同一个时刻出现两遍。
/// 配送单正文里的「出单 …」与页眉时间是同一件事，状态词又与标题芯片重复；
/// 保留发货时间、批次、库位等额外事实，整段都重复时就整行不画。
fn dedupe_fact(fact: &str, status: &str) -> String {
    fact.split('·')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .filter(|part| {
            if part.starts_with("出单") {
                return false;
            }
            if !status.is_empty() && matches!(*part, "待发货" | "需发货" | "已发货") {
                return false;
            }
            true
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn strip_out_time(line: &str) -> String {
    let kept: Vec<&str> = line
        .split('·')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .filter(|part| {
            !(part.ends_with("出单")
                && part.chars().any(|ch| ch.is_ascii_digit())
                && part.chars().any(|ch| ch == ':'))
        })
        .collect();
    if kept.is_empty() {
        line.trim().to_string()
    } else {
        kept.join(" · ")
    }
}

/// 配送编号通常就是「看板号-行号」（如 `RLN…-001`）；看板号已在编号里时不再单列。
fn dedupe_delivery_board(line: &str) -> String {
    let parts: Vec<&str> = line
        .split('·')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let delivery_no = parts.iter().find_map(|part| {
        part.strip_prefix("配送编号 ")
            .map(str::trim)
            .filter(|value| !value.is_empty())
    });
    let board = parts.iter().find_map(|part| {
        part.strip_prefix("看板 ")
            .map(str::trim)
            .filter(|value| !value.is_empty())
    });
    if let (Some(delivery_no), Some(board)) = (delivery_no, board)
        && (delivery_no == board || delivery_no.starts_with(&format!("{board}-")))
    {
        return parts
            .into_iter()
            .filter(|part| !part.starts_with("看板 "))
            .collect::<Vec<_>>()
            .join(" · ");
    }
    line.trim().to_string()
}

fn order_section_html(section: &ParsedSection, view: &OrderView, guide_html: &str) -> String {
    let delivery = view.kind.eq_ignore_ascii_case("delivery");
    // 配送单的 part 来自首行物料（物料号或名称），明细里已经列过，不在标题重复一遍。
    let part_dup = delivery
        && !section.part.trim().is_empty()
        && section
            .items
            .iter()
            .any(|item| item.code == section.part || item.name == section.part);
    let who = [
        section.supplier.as_str(),
        if part_dup { "" } else { section.part.as_str() },
    ]
    .iter()
    .filter(|part| !part.is_empty())
    .copied()
    .collect::<Vec<_>>()
    .join(" · ");
    let when = clock(view.created, "%m-%d %H:%M");
    let status = if section.status.is_empty() {
        String::new()
    } else {
        format!(r#"<span class="chip">{}</span>"#, esc(&section.status))
    };
    let board = if section.board_line.is_empty() {
        let bits = [
            view.board.as_str(),
            view.outbound.as_str(),
            view.direction.as_str(),
        ]
        .iter()
        .filter(|part| !part.trim().is_empty())
        .copied()
        .collect::<Vec<_>>();
        if bits.is_empty() {
            String::new()
        } else {
            format!(r#"<div class="oboard">{}</div>"#, esc(&bits.join(" · ")))
        }
    } else {
        // 只用等宽字标出看板号；出单时间已放在右上角，这里不再重复。
        let line = strip_out_time(&section.board_line);
        let line = if delivery {
            dedupe_delivery_board(&line)
        } else {
            line
        };
        let mut body = esc(&line);
        if !view.board.is_empty() {
            let full = esc(&view.board);
            let needle = format!("看板 {full}");
            if let Some(at) = body.find(&needle) {
                let start = at + "看板 ".len();
                body.replace_range(start..start + full.len(), &format!("<b>{full}</b>"));
            }
        }
        format!(r#"<div class="oboard">{body}</div>"#)
    };
    let summary_inner = if section.summary.is_empty() {
        String::new()
    } else {
        rich_text_html(&section.summary, false)
    };
    // 车号是整单的上下文，放到明细前一行；批次 / 库位 / 出单等说明仍跟在明细之后。
    let vin_block = {
        let vin = section
            .facts
            .iter()
            .find(|fact| fact.starts_with("车号"))
            .cloned()
            .or_else(|| vin_label(view));
        match vin {
            Some(vin) => {
                let (label, value) = match vin.trim().split_once(char::is_whitespace) {
                    Some((head, rest)) if !rest.trim().is_empty() => (head.trim(), rest.trim()),
                    _ => ("车号", vin.trim()),
                };
                let value_html = if value == label {
                    String::new()
                } else {
                    rich_text_html(value, false)
                };
                format!(
                    r#"<div class="ovin"><span class="ovin-label">{}</span><span class="ovin-value">{value_html}</span></div>"#,
                    esc(label)
                )
            }
            None => String::new(),
        }
    };
    let mut variant_counts = VariantCounts::default();
    for item in &section.items {
        let (_, variant) = order_item_style(item, section, view);
        variant_counts.add(variant);
    }
    let variants = if variant_counts.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="ovariants"><span class="ovariants-label">件别</span>{}</div>"#,
            variant_counts.html()
        )
    };
    let summary_row = match (summary_inner.is_empty(), variants.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!(r#"<div class="osum">{summary_inner}</div>"#),
        (true, false) => format!(r#"<div class="osumrow">{variants}</div>"#),
        (false, false) => {
            format!(
                r#"<div class="osumrow"><div class="osum">{summary_inner}</div>{variants}</div>"#
            )
        }
    };
    let ea_column = !delivery
        && !section.items.is_empty()
        && section
            .items
            .iter()
            .all(|item| split_quantity(&item.quantity).1.eq_ignore_ascii_case("EA"));
    let qty_head = if ea_column { "EA" } else { "数量" };
    let mut rows = String::new();
    for item in section.items.iter().take(MAX_ORDER_ITEMS) {
        let side = if item.side.is_empty() {
            String::new()
        } else {
            format!(r#"<i class="side">{}</i>"#, esc(&item.side))
        };
        let (paint, variant) = order_item_style(item, section, view);
        let paint = paint_html(paint.as_ref(), variant);
        let mark = variant_mark_html(variant);
        let part = if delivery {
            // 配送单行数少、核对的是整串编号与名称：完整料号与名称各写一次，
            // 不再套「短码 + 完整料号」两层，也不在页眉重复首行名称。
            let name = if item.name.is_empty() {
                String::new()
            } else {
                format!(r#"<span class="oname">{}</span>"#, esc(&item.name))
            };
            format!(
                r#"<div class="opart"><div class="opart-main"><b class="code">{}</b>{name}{side}{paint}{mark}</div></div>"#,
                esc(&item.code),
            )
        } else {
            let short = short_code(&item.code);
            let full = if short != item.code {
                format!(r#"<span class="ofull">{}</span>"#, esc(&item.code))
            } else {
                String::new()
            };
            format!(
                r#"<div class="opart"><div class="opart-main"><b class="code">{}</b>{side}{paint}{mark}</div>{full}</div>"#,
                esc(short),
            )
        };
        let qty = if ea_column {
            let (number, _) = split_quantity(&item.quantity);
            format!(
                r#"<div class="oqty"><span class="qnum">{}</span></div>"#,
                esc(&number)
            )
        } else {
            format!(r#"<div class="oqty">{}</div>"#, qty_html(&item.quantity))
        };
        let item_class = match variant {
            Some(Variant::P) => "oitem is-p",
            Some(Variant::Trial) => "oitem is-trial",
            None => "oitem",
        };
        if delivery {
            rows.push_str(&format!(
                r#"<li class="{item_class}"><div class="oline dline">{part}{qty}</div></li>"#
            ));
        } else {
            let address = format!(
                r#"<div class="oaddr">{}</div>"#,
                address_html(&item.address)
            );
            rows.push_str(&format!(
                r#"<li class="{item_class}"><div class="oline">{part}{qty}{address}</div></li>"#
            ));
        }
    }
    let items = if rows.is_empty() {
        if section.raw.is_empty() {
            String::new()
        } else {
            format!(r#"<pre class="raw">{}</pre>"#, esc(&section.raw.join("\n")))
        }
    } else {
        let header = if delivery {
            r#"<div class="oheadrow sn2"><span>物料号</span><span>数量</span></div>"#.to_string()
        } else {
            format!(
                r#"<div class="oheadrow"><span>零件号</span><span>{}</span><span>料车地址</span></div>"#,
                esc(qty_head)
            )
        };
        format!(r#"<div class="otable">{header}<ul class="oitems">{rows}</ul></div>"#)
    };
    let mut facts = String::new();
    for fact in &section.facts {
        if fact.starts_with("车号") {
            continue;
        }
        let text = dedupe_fact(fact, &section.status);
        if text.is_empty() {
            continue;
        }
        facts.push_str(&format!(
            r#"<div class="ofact">{}</div>"#,
            rich_text_html(&text, false)
        ));
    }
    let facts_block = if facts.is_empty() {
        String::new()
    } else {
        format!(r#"<div class="ofacts">{facts}</div>"#)
    };
    let raw_block = if !section.raw.is_empty() && !rows.is_empty() {
        format!(r#"<pre class="raw">{}</pre>"#, esc(&section.raw.join("\n")))
    } else {
        String::new()
    };
    // 纸单份数由页眉统一说一次，这里只在真有物料被截断时补一句。
    let foot = if section.items.len() > MAX_ORDER_ITEMS {
        format!(
            r#"<div class="ofoot"><span>另有 {} 种物料</span></div>"#,
            section.items.len() - MAX_ORDER_ITEMS
        )
    } else {
        String::new()
    };
    let class = if delivery { "order delivery" } else { "order" };
    let seq = if section.title.is_empty() {
        if delivery {
            "配送".to_string()
        } else {
            "新单".to_string()
        }
    } else {
        section.title.clone()
    };
    format!(
        r#"<section class="{class}"><div class="ohead"><span class="seq">{seq}</span><span class="who2">{who}</span>{status}<span class="when">{when}</span></div>{board}{summary_row}{vin_block}{items}{facts_block}{guide_html}{raw_block}{foot}</section>"#,
        class = class,
        seq = esc(&seq),
        who = esc(&who),
        when = esc(&when),
    )
}

/// 事件里的 VIN 后六位起止：单段写 `084593–084613`，多段用、连接。
fn vin_label(view: &OrderView) -> Option<String> {
    let segments = view
        .vin_segments
        .iter()
        .filter_map(|seg| match seg.as_slice() {
            [start, end] if !start.is_empty() && !end.is_empty() => Some((start, end)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let text = if !segments.is_empty() {
        segments
            .iter()
            .map(|(start, end)| {
                if start == end {
                    (*start).clone()
                } else {
                    format!("{start}–{end}")
                }
            })
            .collect::<Vec<_>>()
            .join("、")
    } else if !view.vin_start.is_empty() {
        if view.vin_start == view.vin_end {
            view.vin_start.clone()
        } else {
            format!("{}–{}", view.vin_start, view.vin_end)
        }
    } else {
        return None;
    };
    Some(format!(
        "车号 {text}{}",
        if view.vin_missing > 0 {
            format!("（{} 条待核对）", view.vin_missing)
        } else {
            String::new()
        }
    ))
}

fn rack_guide_html(guide: &GuideEntry) -> String {
    let Some(rack) = &guide.rack else {
        return String::new();
    };
    if rack.cols == 0 || rack.rows == 0 || guide.cells.is_empty() {
        return String::new();
    }
    let cols = rack.cols;
    let rows = rack.rows;
    let split = if rack.split > 0 && rack.split < cols {
        rack.split
    } else {
        0
    };
    let template = if split > 0 {
        format!(
            "grid-template-columns:repeat({split},minmax(0,1fr)) 5px repeat({},minmax(0,1fr))",
            cols - split
        )
    } else {
        format!("grid-template-columns:repeat({cols},minmax(0,1fr))")
    };
    // 末尾整排都没放东西时不再画空框：保留原行列口径，用一行字说明其余空位。
    let last_used = (0..cols * rows).rev().find(|idx| {
        guide.cells.get(*idx).and_then(|c| c.as_ref()).is_some()
            || guide.separators.contains(idx)
            || guide.reserved.contains(idx)
    });
    let visible_rows = match last_used {
        Some(last) => (last / cols + 1).min(rows),
        None => rows,
    };
    let tail_cells = (rows - visible_rows) * cols;
    let mut cells = String::new();
    let mut shortened = false;
    let mut has_p = false;
    let mut has_trial = false;
    for idx in 0..cols * visible_rows {
        let row = idx / cols;
        let col = idx % cols;
        let col_no = col + 1 + if split > 0 && col >= split { 1 } else { 0 };
        let place = format!("grid-column:{col_no};grid-row:{}", row + 1);
        let slot_label = (idx + 1).to_string();
        let cell = guide.cells.get(idx).and_then(|c| c.as_ref());
        if let Some(cell) = cell {
            let paint = if cell.paint.trim().is_empty() {
                "未知"
            } else {
                cell.paint.trim()
            };
            let raw_label = if !cell.tag.trim().is_empty() {
                cell.tag.trim()
            } else if !cell.paint.trim().is_empty() {
                cell.paint.trim()
            } else {
                "未知"
            };
            let variant = match cell.variant.trim() {
                "杠P" | "p" | "P" => "p",
                "试装" | "试" | "trial" => "trial",
                _ => "",
            };
            // 远天漆名短标里把 P/试 缀在末尾（黑P、科技品红试）；件别已由切角标与纹理承载，
            // 这里去掉重复后缀，既避免 16 列密格裁字，也让基础版与件别格共用同一漆名。
            let stripped = match variant {
                "p" => raw_label.strip_suffix('P'),
                "trial" => raw_label.strip_suffix('试'),
                _ => None,
            };
            let label = match stripped {
                Some(text) if !text.trim().is_empty() => text,
                _ => raw_label,
            };
            let own = cell.own;
            let classes = if guide.mixed && !own {
                "rk-cell is-other"
            } else if own {
                "rk-cell is-own"
            } else {
                "rk-cell"
            };
            let dir = if guide.mixed && !cell.direction.trim().is_empty() {
                format!(
                    r#"<span class="rk-dir">{}</span>"#,
                    esc(cell.direction.trim())
                )
            } else {
                String::new()
            };
            let flag = match variant {
                "p" => r#"<span class="rk-flag" data-variant="p">P</span>"#,
                "trial" => r#"<span class="rk-flag" data-variant="trial">试</span>"#,
                _ => "",
            };
            match variant {
                "p" => has_p = true,
                "trial" => has_trial = true,
                _ => {}
            }
            // 短漆名（如「黑P」）留出位置给斜纹样块；长名不加样块，避免挤占 16 列密格。
            let tag_class = if variant == "p" && label.chars().count() <= 2 {
                "rk-tag has-sw"
            } else {
                "rk-tag"
            };
            // 架位格空间有限：长料号按远天短码规则取末七位，完整料号留在
            // 明细与 title/悬停提示里；非 ASCII 或超长短码用省略号兜底，绝不越格。
            let full = cell.code.trim();
            let short = short_code(full);
            let title = if short != full || short.chars().count() > 7 {
                shortened = true;
                format!(r#" title="{}""#, esc(full))
            } else {
                String::new()
            };
            let variant_attr = if variant.is_empty() {
                String::new()
            } else {
                format!(r#" data-variant="{variant}""#)
            };
            cells.push_str(&format!(
                r#"<div class="{classes}" data-paint="{}"{variant_attr} style="{place}"><span class="rk-top"><i class="rk-num">{}</i>{dir}{flag}</span><span class="{tag_class}">{}</span><b class="rk-code"{title}>{}</b></div>"#,
                esc(paint),
                cell.slot,
                esc(label),
                esc(short),
            ));
        } else if guide.separators.contains(&idx) {
            cells.push_str(&format!(
                r#"<div class="rk-cell is-sep" style="{place}"><span class="rk-digit">{slot_label}</span><span class="rk-digit">隔</span></div>"#
            ));
        } else if guide.reserved.contains(&idx) {
            cells.push_str(&format!(
                r#"<div class="rk-cell is-reserved" style="{place}"><span class="rk-num">{slot_label}</span><span class="rk-digit">备</span></div>"#
            ));
        } else {
            cells.push_str(&format!(
                r#"<div class="rk-cell is-empty" style="{place}"><span class="rk-num">{slot_label}</span></div>"#
            ));
        }
    }
    if split > 0 {
        cells.push_str(&format!(
            r#"<i class="rk-split" style="grid-column:{};grid-row:1 / span {visible_rows}"></i>"#,
            split + 1
        ));
    }
    let dims = if split > 0 {
        format!("{cols} × {rows} · 每排 {split}+{}", cols - split)
    } else {
        format!("{cols} × {rows}")
    };
    let mapping = if guide.mixed && !guide.mapping.is_empty() {
        let mut lines = String::new();
        for item in guide.mapping.iter().take(4) {
            let class = if item.own {
                "rk-map-line is-own"
            } else {
                "rk-map-line"
            };
            lines.push_str(&format!(
                r#"<div class="{class}">{}：{}</div>"#,
                esc(&item.label),
                esc(&item.text),
            ));
        }
        format!(r#"<div class="rk-map">{lines}</div>"#)
    } else {
        String::new()
    };
    let warnings = {
        let mut bits = Vec::new();
        if guide.overflow > 0 {
            bits.push(format!("{} 条地址超出架位", guide.overflow));
        }
        if guide.conflicts > 0 {
            bits.push(format!("{} 处同址多件", guide.conflicts));
        }
        if guide.missing > 0 {
            bits.push(format!("{} 条地址待补", guide.missing));
        }
        if bits.is_empty() {
            String::new()
        } else {
            format!(
                r#"<div class="rk-warn">{}<span>{}</span></div>"#,
                warn_icon("rk-warn-ico"),
                esc(&(bits.join("，") + "，请按明细核对"))
            )
        }
    };
    let tail = if visible_rows < rows {
        format!(
            r#"<div class="rk-tail">其余 {} 排 · {} 格空位未画</div>"#,
            rows - visible_rows,
            tail_cells
        )
    } else {
        String::new()
    };
    let mut note = if guide.mixed {
        "色块即漆色，色名随色块；主色描边为本单格位；混放按原址核对".to_string()
    } else {
        "色块即漆色，色名随色块；主色描边为本单格位；格内短码对应架位".to_string()
    };
    if shortened {
        note.push_str(" · 长料号取末七位，全码见明细");
    }
    let legend = if has_p || has_trial {
        let mut items =
            vec![r#"<span class="rk-lg"><i class="rk-lg-box"></i>基础</span>"#.to_string()];
        if has_p {
            items.push(r#"<span class="rk-lg"><i class="rk-lg-p">P</i>杠P</span>"#.to_string());
        }
        if has_trial {
            items.push(
                r#"<span class="rk-lg"><i class="rk-lg-trial">试</i>试装</span>"#.to_string(),
            );
        }
        format!(r#"<span class="rk-legend">{}</span>"#, items.concat())
    } else {
        String::new()
    };
    format!(
        r#"<div class="rk"><div class="rk-head"><span class="rk-title">架位速查 · {}</span><span class="rk-dims">{dims}</span>{legend}</div>{mapping}<div class="rk-grid" data-cols="{cols}" style="{template}">{cells}</div>{tail}{warnings}<div class="rk-note">{note}</div></div>"#,
        esc(&rack.label),
    )
}

fn orders_html(orders: &[OrderView], theme: Theme) -> String {
    let css = format!("{DESIGN_SYSTEM}{CSS}");
    let all_sections: Vec<(&String, &OrderView, usize)> = orders
        .iter()
        .flat_map(|view| {
            view.sequences
                .iter()
                .enumerate()
                .map(move |(index, text)| (text, view, index))
                .collect::<Vec<_>>()
        })
        .collect();
    let omitted_sections = all_sections.len().saturating_sub(MAX_ORDER_SECTIONS);
    let sections: Vec<String> = all_sections
        .into_iter()
        .take(MAX_ORDER_SECTIONS)
        .map(|(text, view, index)| {
            let parsed = parse_sequence(text, view);
            let guides = if index == 0 {
                view.guides.iter().map(rack_guide_html).collect::<String>()
            } else {
                String::new()
            };
            order_section_html(&parsed, view, &guides)
        })
        .collect();
    let boards = orders
        .iter()
        .filter(|view| !view.kind.eq_ignore_ascii_case("delivery"))
        .count();
    let deliveries = orders.len().saturating_sub(boards);
    let pdfs: usize = orders.iter().map(|view| view.pdf_count).sum();
    let first = orders.iter().map(|view| view.created).min().unwrap_or(0);
    let last = orders.iter().map(|view| view.created).max().unwrap_or(0);
    let range = if first > 0 && last > 0 {
        if clock(first, "%m-%d") == clock(last, "%m-%d") {
            format!(
                "{} {}–{}",
                clock(first, "%m-%d"),
                clock(first, "%H:%M"),
                clock(last, "%H:%M")
            )
        } else {
            format!(
                "{} – {}",
                clock(first, "%m-%d %H:%M"),
                clock(last, "%m-%d %H:%M")
            )
        }
    } else {
        clock(crate::util::beijing_now().timestamp(), "%m-%d %H:%M")
    };
    let counts = {
        let mut bits = Vec::new();
        if boards > 0 {
            bits.push(format!("{boards} 张排序单"));
        }
        if deliveries > 0 {
            bits.push(format!("{deliveries} 张配送单"));
        }
        if pdfs > 0 {
            bits.push(format!("{pdfs} 份纸单"));
        }
        bits.join(" · ")
    };
    let body = if sections.is_empty() {
        r#"<div class="more">这一批没有可显示的正文；发「排序状态」看采集与入口是否正常。</div>"#
            .to_string()
    } else {
        let more = if omitted_sections > 0 {
            format!(
                r#"<div class="more">另有 {omitted_sections} 段未画完 · 发「排序状态」或看随附纸单</div>"#
            )
        } else {
            String::new()
        };
        format!(r#"<div class="orders">{}</div>{more}"#, sections.join(""))
    };
    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><style>{css}</style></head>
<body class="scheme-sort md-text{theme}"><div class="shot"><div class="card md-card">
<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>远天排序台<span class="md-kicker-en">NEW ORDERS</span></div><span class="md-stamp">出图 {stamp}</span></div>
<div class="head"><h1>新单速递</h1><span class="pill">{counts}</span></div>
<div class="sub">{range}</div>
<hr class="rule md-rule">
{body}
<div class="foot"><span class="left">远天排序台 · 数据来自收件箱</span><span class="hint">{foot_note}</span></div>
</div></div></body></html>"#,
        css = css,
        theme = theme.class(),
        stamp = esc(&stamp()),
        counts = esc(&counts),
        range = esc(&range),
        body = body,
        foot_note = if pdfs > 0 {
            "随附纸单为准"
        } else {
            "以现场为准"
        },
    )
}

/// 一批新单排成一张图。`orders` 的顺序就是收件箱里的顺序。
pub fn new_orders_html(orders: &[OrderView], theme: Theme) -> String {
    orders_html(orders, theme)
}

#[cfg(test)]
mod tests {
    use super::{
        Card, OrderView, PaintColor, Theme, Variant, address_html, html, infer_color,
        infer_variant, new_orders_html, parse_sequence, split_quantity,
    };

    const SAMPLE: &str = r#"{
        "title": "排序统计", "label": "白班", "view": "白班", "window": "07:00–19:00",
        "date": "01-01", "weekday": "周四", "start": 0, "through": 28800, "now": 29800,
        "lag": 1000, "docs": 4, "sequences": 4, "quantities": "68 EA",
        "headline": "4 单 · 4 序 · 68 EA", "locations": ["1P06", "1P07"],
        "material_count": 5, "board_count": 4, "sog": 4, "soo": 0, "mixed": 1,
        "suppliers": [{"name":"美辰","docs":2},{"name":"物产","docs":1}],
        "shifts": {"day": 3, "night": 1},
        "deliveries": {"total": 4, "waiting": 2},
        "notes": ["2 序方向待核", "1 单明细待齐"],
        "prefix": "RLN2612086",
        "groups": [
            {"name":"左前雾灯装饰罩总成","count":1,"docs":4,"quantity_text":"28 EA","items":[
                {"key":"9494J16","side":"左","quantity_text":"28 EA","docs":4,"seq_text":"1/2",
                 "boards":["06840","08144","09921","10017","10018"],"location_text":"1P06",
                 "notes":["缺方向 右前"]}
            ]},
            {"name":"右前雾灯装饰罩总成","count":4,"docs":4,"quantity_text":"40 EA","items":[
                {"key":"9493J16","side":"右","quantity_text":"28 EA","docs":4,"seq_text":"1/2",
                 "boards":["06840","08144"],"location_text":"1P06","notes":[]},
                {"key":"9495J16","side":"右","quantity_text":"12 EA","docs":4,"seq_text":"3-7",
                 "boards":["09921"],"location_text":"1P07","notes":["数量待补"]},
                {"key":"6216K34","side":"左","quantity_text":"4 EA","docs":1,"seq_text":"3",
                 "boards":["09921"],"location_text":"1P06","notes":[]},
                {"key":"3873BD7","side":"右","quantity_text":"2 EA","docs":1,"seq_text":"3",
                 "boards":["09921"],"location_text":"1P07","notes":[]}
            ]}
        ],
        "total_items": 5
    }"#;

    fn sample() -> Card {
        serde_json::from_str(SAMPLE).expect("样例卡片可解析")
    }

    #[test]
    fn card_html_keeps_the_numbers_and_the_escape() {
        let card = sample();
        let page = html(&card, Theme::Light);
        assert!(page.contains(r"<b>4</b><span>排序单</span>"));
        assert!(page.contains("68 EA"));
        assert!(page.contains("9494J16"));
        assert!(page.contains("看板 06840 08144 09921 10017 10018"));
        assert!(page.contains("<em>缺方向 右前</em>"));
        assert!(page.contains("RLN2612086"));
        assert!(page.contains("scheme-sort"));
        assert!(page.contains("mixbar"));
        // 全量漆色与件别：9494J16 / 9493J16 女王紫、6216K34 宫廷米试装、3873BD7 高亮黑杠P。
        assert!(page.contains(r#"class="paint" data-swatch="女王紫" data-color-code="J16""#));
        assert!(page.contains(
            r#"class="paint" data-swatch="宫廷米" data-color-code="K34" data-variant="trial""#
        ));
        assert!(page.contains(
            r#"class="paint" data-swatch="高亮黑" data-color-code="BD7" data-variant="p""#
        ));
        assert!(page.contains(r#"class="vmark" data-variant="trial""#));
        assert!(page.contains(r#"class="vmark" data-variant="p""#));
        assert!(page.contains("试装 1"));
        assert!(page.contains("杠P 1"));
        // 9495J16 不在映射表里，保持旧样式、不误标漆色。
        assert!(page.contains(">9495J16</b>"));
        // 版式里不许出现未转义的裸尖括号：正文里的零件名可能带任何字符。
        let hostile = Card {
            groups: vec![super::Group {
                name: "<script>".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!html(&hostile, Theme::Dark).contains("<script>"));
    }

    #[test]
    fn paint_mapping_covers_fog_and_trial_codes_from_short_or_full_codes() {
        let colors = [
            ("K34", "宫廷米"),
            ("C49", "冰岛灰"),
            ("J16", "女王紫"),
            ("C34", "科技灰"),
            ("E62", "科技品红"),
            ("G79", "天青月白"),
            ("I66", "瓦当绿"),
            ("GC4", "碧霄蓝"),
        ];
        for (suffix, name) in colors {
            for base in ["9493", "9494"] {
                let short = format!("{base}{suffix}");
                let full = format!("660850{base}{suffix}");
                for code in [&short, &full] {
                    let style = infer_color(code, &[]).expect("雾灯应有漆色");
                    assert_eq!(style.color.name(), name, "{code}");
                    assert_eq!(style.code, suffix, "{code}");
                    assert_eq!(infer_variant(code), None, "{code}");
                }
            }
            for base in ["6215", "6216"] {
                let short = format!("{base}{suffix}");
                let full = format!("660850{base}{suffix}");
                for code in [&short, &full] {
                    let style = infer_color(code, &["左前雾灯装饰罩总成"]).expect("试装应有漆色");
                    assert_eq!(style.color.name(), name, "{code}");
                    assert_eq!(infer_variant(code), Some(Variant::Trial), "{code}");
                }
            }
        }
    }

    #[test]
    fn paint_mapping_covers_common_and_p_base_ranges() {
        let common = [
            "3004", "3005", "3006", "3007", "3008", "3009", "2493", "2494", "2495", "2496", "2823",
            "2824", "2825", "2826", "2827", "2828", "2829", "2830", "2831", "2832",
        ];
        for base in common {
            for (suffix, name) in [("BD7", "高亮黑"), ("E69", "酒红"), ("K48", "铂金棕")] {
                let short = format!("{base}{suffix}");
                let full = format!("660820{base}{suffix}");
                for code in [&short, &full] {
                    let style = infer_color(code, &[]).expect("普通色应有漆色");
                    assert_eq!(style.color.name(), name, "{code}");
                    assert_eq!(style.code, suffix, "{code}");
                    assert_eq!(infer_variant(code), None, "{code}");
                }
            }
        }
        let p_bases = [
            "0424", "0425", "0426", "0427", "0092", "0094", "6819", "6821", "6824", "6832", "3873",
            "3874", "3875", "3876", "3877", "3878", "3879", "3880", "3881", "3882",
        ];
        for base in p_bases {
            let short = format!("{base}BD7");
            let full = format!("660839{base}BD7");
            for code in [&short, &full] {
                let style = infer_color(code, &[]).expect("杠P 应为高亮黑");
                assert_eq!(style.color, PaintColor::HighlightBlack, "{code}");
                assert_eq!(infer_variant(code), Some(Variant::P), "{code}");
            }
            // 三色共用编号；杠P 只跟高亮黑 BD7，酒红 / 铂金棕正常标色不标杠P。
            for (suffix, name, color) in [
                ("E69", "酒红", PaintColor::Wine),
                ("K48", "铂金棕", PaintColor::PlatinumBrown),
            ] {
                let short = format!("{base}{suffix}");
                let full = format!("660839{base}{suffix}");
                for code in [&short, &full] {
                    let style = infer_color(code, &[]).expect("普通色应有漆色");
                    assert_eq!(style.color.name(), name, "{code}");
                    assert_eq!(style.color, color, "{code}");
                    assert_eq!(infer_variant(code), None, "{code}");
                }
            }
        }
    }

    #[test]
    fn paint_mapping_handles_rally_and_rejects_unmapped_codes() {
        for code in ["3261", "3264"] {
            let style = infer_color(code, &[]).expect("激情红");
            assert_eq!(style.color, PaintColor::PassionRed);
            assert_eq!(style.code, code);
            assert_eq!(infer_variant(code), None);
        }
        // 长料号须带雾灯上下文才确认是激情红；其他部位的同尾号不误标。
        let full = "6608503261";
        assert_eq!(
            infer_color(full, &["左前雾灯装饰罩总成"])
                .expect("雾灯激情红")
                .color,
            PaintColor::PassionRed
        );
        assert!(infer_color(full, &["左前轮眉总成"]).is_none());
        assert_eq!(
            infer_color("6608503264", &["雾灯"])
                .expect("右前激情红")
                .code,
            "3264"
        );
        for code in [
            "3262",
            "3263",
            "6608503262",
            "9495J16",
            "6608509495K34",
            "1234BD7",
            "9999K48",
            "1454BD7",
            "ABC3261",
            "待补明细",
        ] {
            assert!(infer_color(code, &["雾灯"]).is_none(), "{code}");
            assert_eq!(infer_variant(code), None, "{code}");
        }
        // 3262/3263 碳纤维不进入排序单系统，也不标试装。
        assert_eq!(infer_variant("3262"), None);
        assert_eq!(infer_variant("6215J16"), Some(Variant::Trial));
        assert_eq!(infer_variant("6216J16"), Some(Variant::Trial));
    }

    #[test]
    fn card_accepts_optional_color_fields_and_preserves_old_rows() {
        let page = html(&sample(), Theme::Dark);
        assert!(page.contains("md-text dark"));
        // 老数据没有 color 字段时仍按料号尾段推断；未知料号回退为原来的无胶囊行。
        assert!(page.contains(r#"data-swatch="女王紫""#));
        assert!(!page.contains("data-swatch=\"碳纤维\""));
        let with_field: Card = serde_json::from_str(
            r#"{"groups":[{"name":"测试组","count":1,"docs":1,"items":[{
                "key":"6600000000ZZ9","side":"左","quantity_text":"1 EA","docs":1,
                "color":"科技品红","color_code":"E62","variant":"trial"
            }]}],"total_items":1}"#,
        )
        .expect("显式颜色字段可解析");
        let page = html(&with_field, Theme::Light);
        assert!(
            page.contains(r#"data-swatch="科技品红" data-color-code="E62" data-variant="trial""#)
        );
        assert!(page.contains("试装 1"));
    }

    #[test]
    fn order_card_marks_colors_and_variants_from_full_and_short_codes() {
        let view = OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261209646226".into(),
            created: 1_796_758_000,
            pdf_count: 1,
            sequences: vec![
                "第 6 序｜美辰 · 雾灯\n看板 RLN261209646226 · 12-09 18:26 出单\n\n6 种零件 · 50 EA · 6 个地址 · 库位 1P06\n6608509493K34 右｜23 EA｜地址 1\n9494C49 左｜2 EA｜地址 2\n6216J16 左｜1 EA｜地址 3\n6608390094BD7 左｜1 EA｜地址 4\n3261 右｜1 EA｜地址 5\n3262 右｜1 EA｜地址 6".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains(r#"data-swatch="宫廷米" data-color-code="K34""#));
        assert!(page.contains(r#"data-swatch="冰岛灰" data-color-code="C49""#));
        assert!(
            page.contains(r#"data-swatch="女王紫" data-color-code="J16" data-variant="trial""#)
        );
        assert!(page.contains(r#"data-swatch="高亮黑" data-color-code="BD7" data-variant="p""#));
        assert_eq!(
            page.matches(r#"class="paint" data-swatch="激情红""#)
                .count(),
            1
        );
        assert!(page.contains("试装 1"));
        assert!(page.contains("杠P 1"));
        assert!(page.contains("6608509493K34"));
        assert!(page.contains(r"<span>零件号</span><span>EA</span><span>料车地址</span>"));
        assert!(page.contains(r#"<b class="anum">1</b>"#));
        assert!(page.contains(">3262</b>"));
    }

    #[test]
    fn old_order_text_without_mapped_code_falls_back_to_plain_rows() {
        let view = OrderView {
            kind: "delivery".into(),
            supplier: "物产".into(),
            part: "6608181454BD7".into(),
            sequences: vec![
                "看板件配送单｜物产 · 需发货\n配送编号 D1 · 看板 RLN261208607188\n\n物料 6608181454BD7｜574452\n批次 260727 · 原库位 Y01-01-01 → 目标库位 FR12\n出单 12-08".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Dark);
        assert!(page.contains("6608181454BD7"));
        assert!(page.contains("574452"));
        assert!(!page.contains(r#"class="paint""#));
        assert!(!page.contains(r#"class="vmark""#));
        assert!(page.contains(
            r#"原库位 <b class="anum">Y01-01-01</b> → 目标库位 <b class="anum">FR12</b>"#
        ));
    }

    #[test]
    fn order_card_parses_site_text_without_rewriting_it() {
        let view = OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261209646226".into(),
            created: 1_796_758_000,
            pdf_count: 1,
            sequences: vec![
                "第 22 序｜美辰 · 雾灯\n看板 RLN261209646226 · 12-09 18:26 出单\n\n4 种零件 · 48 EA · 48 个地址 · 库位 1P06\n6608509493K34 右｜23 EA｜地址 1-37 奇数、41-47 奇数\n6608509494K34 左｜23 EA｜地址 2-38 偶数、42-48 偶数\n6608509494J16 左｜1 EA｜地址 39".into(),
            ],
            ..Default::default()
        };
        let section = parse_sequence(&view.sequences[0], &view);
        assert_eq!(section.title, "第 22 序");
        assert_eq!(section.supplier, "美辰");
        assert_eq!(section.part, "雾灯");
        assert_eq!(section.items.len(), 3);
        assert_eq!(section.items[0].code, "6608509493K34");
        assert_eq!(section.items[0].side, "右");
        assert_eq!(section.items[0].quantity, "23 EA");
        assert!(section.items[0].address.contains("1-37"));
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains("新单速递"));
        assert!(page.contains("6608509493K34"));
        assert!(page.contains(r#"<b class="anum">1-37</b>"#));
        assert!(page.contains(r#"<b class="anum">41-47</b>"#));
        assert!(page.contains("1 份纸单"));
        assert!(page.contains("随附纸单为准"));
        assert!(!page.contains("打印看纸单"));
        assert!(!page.contains("地址以纸单为准"));
    }

    #[test]
    fn order_card_dedupes_time_ea_unit_and_delivery_part() {
        let view = OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261209646226".into(),
            created: 1_796_758_000,
            pdf_count: 1,
            sequences: vec![
                "第 22 序｜美辰 · 雾灯\n看板 RLN261209646226 · 右后 · 12-09 18:26 出单\n\n1 种零件 · 23 EA · 1 个地址 · 库位 1P06\n6608509493K34 右｜23 EA｜地址 1-37 奇数".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        // 时间只在右上角出现一次，看板行保留方向但不重复时刻。
        assert!(page.contains(r#"<span class="when">12-09 03:26</span>"#));
        assert!(!page.contains("18:26"));
        assert!(page.contains("看板 <b>RLN261209646226</b> · 右后"));
        // 列头已经写 EA，行内不再重复单位。
        assert!(page.contains(r"<span>零件号</span><span>EA</span><span>料车地址</span>"));
        assert!(page.contains(r#"<div class="oqty"><span class="qnum">23</span></div>"#));
        assert!(!page.contains(r#"class="qunit""#));
        // 页眉说纸单份数，页脚只说一次以纸单为准；段底不再重复纸单行。
        assert!(page.contains("1 份纸单"));
        assert!(page.contains("随附纸单为准"));
        assert!(!page.contains("原版纸单随附"));
        assert!(!page.contains("打印看纸单"));
        assert!(!page.contains("地址以纸单为准"));

        let delivery = OrderView {
            kind: "delivery".into(),
            supplier: "物产".into(),
            part: "6608181454BD7".into(),
            board: "RLN261208607188".into(),
            created: 1_796_752_000,
            sequences: vec![
                "看板件配送单｜物产 · 需发货\n配送编号 D1 · 看板 RLN261208607188\n\n物料 6608181454BD7｜574452\n批次 260727 · 原库位 Y01-01-01 → 目标库位 FR12\n出单 12-09 03:26 · 待发货".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[delivery], Theme::Light);
        assert!(page.contains(r#"<span class="who2">物产</span>"#));
        assert_eq!(page.matches("6608181454BD7").count(), 1);
        // 出单时间与「待发货」不在明细下重复，批次与库位仍然保留。
        assert!(!page.contains(">出单 <"));
        assert!(!page.contains("待发货"));
        assert!(page.contains("批次 <b class=\"anum\">260727</b>"));
    }

    #[test]
    fn delivery_card_shows_code_and_name_once_without_repeated_board() {
        let view = OrderView {
            kind: "delivery".into(),
            supplier: "物产".into(),
            part: "左翼子板盖板".into(),
            board: "RLN261216804467".into(),
            outbound: "PDO3261216015653".into(),
            created: 1_797_421_868,
            pdf_count: 1,
            sequences: vec![
                "看板件配送单｜物产 · 需发货\n配送编号 RLN261216804467-001 · 看板 RLN261216804467\n\n物料 6608181454SE9 左翼子板盖板｜112 EA\n批次 260525 · 原库位 Y01-01-01 → 目标库位 FR12 · 需求组 AS01\n\n出单 12-16 19:51 · 待发货".into(),
            ],
            ..Default::default()
        };
        let section = parse_sequence(&view.sequences[0], &view);
        assert_eq!(section.items.len(), 1);
        assert_eq!(section.items[0].code, "6608181454SE9");
        assert_eq!(section.items[0].name, "左翼子板盖板");
        assert_eq!(section.items[0].quantity, "112 EA");
        let page = new_orders_html(std::slice::from_ref(&view), Theme::Light);
        // 名称只在物料行出现一次，页眉只留供应商。
        assert!(page.contains(r#"<span class="who2">物产</span>"#));
        assert!(page.contains(
            r#"<b class="code">6608181454SE9</b><span class="oname">左翼子板盖板</span>"#
        ));
        assert_eq!(page.matches("6608181454SE9").count(), 1);
        assert_eq!(page.matches("左翼子板盖板").count(), 1);
        assert!(!page.contains(r#"<span class="ofull">"#));
        // 配送编号已经带出看板号，不再单列看板。
        assert_eq!(page.matches("RLN261216804467").count(), 1);
        assert!(!page.contains("看板 <b>"));
        assert!(page.contains(r#"批次 <b class="anum">260525</b>"#));
        assert!(page.contains(r#"需求组 <b class="anum">AS01</b>"#));
        assert!(!page.contains("出单 <"));
        assert!(!page.contains("待发货"));
    }

    #[test]
    fn delivery_card_keeps_distinct_board_number() {
        let view = OrderView {
            kind: "delivery".into(),
            supplier: "物产".into(),
            part: "左翼子板盖板".into(),
            board: "RLN261208607188".into(),
            created: 1_796_752_000,
            sequences: vec![
                "看板件配送单｜物产 · 需发货\n配送编号 OTHER-1 · 看板 RLN261208607188\n\n物料 6608181454SE9 左翼子板盖板｜112 EA\n出单 12-09 03:26 · 待发货".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains("配送编号 OTHER-1 · 看板 <b>RLN261208607188</b>"));
        assert_eq!(page.matches("左翼子板盖板").count(), 1);
        assert_eq!(page.matches("6608181454SE9").count(), 1);
    }

    #[test]
    fn order_card_shows_vin_even_when_the_site_text_has_no_vin_line() {
        let view = OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261209646226".into(),
            created: 1_796_758_000,
            pdf_count: 1,
            vin_start: "084593".into(),
            vin_end: "084613".into(),
            vin_segments: vec![
                vec!["084593".into(), "084613".into()],
                vec!["005331".into(), "005331".into()],
            ],
            sequences: vec![
                "第 22 序｜美辰 · 雾灯\n看板 RLN261209646226 · 12-09 18:26 出单\n\n1 种零件 · 1 EA · 1 个地址 · 库位 1P06\n6608509493K34 右｜1 EA｜地址 1".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains(r#"<span class="ovin-label">车号</span>"#));
        assert!(page.contains(r#"<b class="anum">084593–084613</b>"#));
        assert!(page.contains(r#"<b class="anum">005331</b>"#));
    }

    #[test]
    fn address_numbers_are_emphasized_without_rewriting_the_text() {
        // 数字、区间与料位加粗；前导零、跳号、非数字地址与分隔符原样保留。
        let html = address_html("地址 01-04 奇数、41-47 奇数");
        assert!(html.contains(r#"<b class="anum">01-04</b>"#));
        assert!(html.contains(r#"<b class="anum">41-47</b>"#));
        assert!(html.contains(r#"<span class="aparity">奇数</span>"#));
        assert!(!html.contains("地址"));
        // 范围与奇偶包在同一个不可拆单元里，尾随顿号也留在段内。
        assert!(html.contains(
            r#"<span class="au"><b class="anum">01-04</b> <span class="aparity">奇数</span><i class="asep">、</i></span><span class="au"><b class="anum">41-47</b> <span class="aparity">奇数</span></span>"#
        ));
        let mixed = address_html("地址 A区 9、B2");
        assert!(mixed.contains("A区"));
        assert!(mixed.contains(r#"<b class="anum">9</b>"#));
        assert!(mixed.contains(r#"<b class="anum">B2</b>"#));
        // 站点正文里的特殊字符只按文本呈现，不会带进标签。
        let safe = address_html(r"地址 <script>1-2</script>");
        assert!(!safe.contains("<script>"));
        assert!(safe.contains("&lt;script&gt;"));
    }

    #[test]
    fn excluded_cart_addresses_keep_the_outer_range_and_mark_the_exclusions() {
        let html = address_html("地址 1-47（不含 37）");
        assert!(html.contains(r#"<b class="anum">1-47</b>"#));
        assert!(html.contains(r#"<span class="aexcl">不含 <b class="anum">37</b></span>"#));
        assert!(!html.contains("（"));
        let parity = address_html("地址 1-47 奇数（不含 37、42）");
        assert!(parity.contains(r#"<b class="anum">1-47</b>"#));
        assert!(parity.contains(r#"<span class="aparity">奇数</span>"#));
        assert!(parity.contains(r#"<span class="aexcl">不含 "#));
        assert!(parity.contains(r#"<b class="anum">37</b>"#));
        assert!(parity.contains(r#"<b class="anum">42</b>"#));
        assert!(parity.contains("</span>"));
        // 待核对条数这类说明不是排除项，保持原文呈现。
        let note = address_html("地址 1-4（2 条待核对）");
        assert!(!note.contains("aexcl"));
        assert!(note.contains(r#"<b class="anum">2</b>"#));
        assert!(note.contains("条待核对"));
    }

    #[test]
    fn long_part_codes_show_a_short_lead_with_full_code_below() {
        assert_eq!(super::short_code("6608509493K34"), "9493K34");
        assert_eq!(super::short_code("6608390094BD7"), "0094BD7");
        assert_eq!(super::short_code("9494J16"), "9494J16");
        let view = OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261209646226".into(),
            created: 1_796_758_000,
            sequences: vec![
                "第 22 序｜美辰 · 雾灯\n看板 RLN261209646226\n\n2 种零件 · 2 EA · 2 个地址 · 库位 1P06\n6608509493K34 右｜1 EA｜地址 1\n9494J16 左｜1 EA｜地址 2".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains(r#"<b class="code">9493K34</b>"#));
        assert!(page.contains(r#"<span class="ofull">6608509493K34</span>"#));
        // 本来就是短码的料号不再把同料号重复第二遍。
        assert!(page.contains(r#"<b class="code">9494J16</b>"#));
        assert_eq!(
            page.matches(r#"<span class="ofull">9494J16</span>"#)
                .count(),
            0
        );
    }

    #[test]
    fn quantity_splits_number_and_unit_without_guessing() {
        assert_eq!(split_quantity("23 EA"), ("23".into(), "EA".into()));
        assert_eq!(split_quantity("1.5 EA"), ("1.5".into(), "EA".into()));
        assert_eq!(split_quantity("23EA"), ("23".into(), "EA".into()));
        assert_eq!(split_quantity("574452"), ("574452".into(), String::new()));
        assert_eq!(split_quantity("待补"), ("待补".into(), String::new()));
    }

    #[test]
    fn order_card_keeps_raw_lines_next_to_parsed_items() {
        let view = OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261209646226".into(),
            created: 1_796_758_000,
            sequences: vec![
                "第 4 序｜美辰 · 雾灯\n\n1 种零件 · 1 EA · 1 个地址 · 库位 1P06\n9493J16 左｜1 EA｜地址 1\n新增说明行".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains("9493J16"));
        assert!(page.contains("新增说明行"));
        assert!(page.contains("oheadrow"));
    }

    #[test]
    fn order_card_keeps_unparsed_lines_verbatim() {
        let view = OrderView {
            kind: "board".into(),
            sequences: vec!["第 3 序｜物产 · 前轮眉\n看板 X · 出单\n\n某种新的正文格式".into()],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Dark);
        assert!(page.contains("某种新的正文格式"));
    }

    /// 肉眼验收新单卡：`cargo test render_sample_orders -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn render_sample_orders() {
        let paints = [
            "宫廷米",
            "冰岛灰",
            "女王紫",
            "科技品红",
            "高亮黑",
            "铂金棕",
            "瓦当绿",
            "碧霄蓝",
        ];
        let codes = [
            "9493K34", "9494C49", "9494J16", "6216E62", "9493BD7", "9494K48", "9493I66", "9494GC4",
        ];
        let mut cells: Vec<Option<super::GuideCell>> = (0..48).map(|_| None).collect();
        for (i, code) in codes.iter().enumerate() {
            let slot = i * 4 + 1;
            cells[slot - 1] = Some(super::GuideCell {
                slot: slot as i64,
                addr: slot.to_string(),
                code: (*code).into(),
                tag: paints[i].into(),
                paint: paints[i].into(),
                variant: if i == 4 { "杠P".into() } else { String::new() },
                own: true,
                ..Default::default()
            });
        }
        let guide = super::GuideEntry {
            id: "guide-sample".into(),
            group: "fog|guide-sample".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            seq: Some(22),
            rack: Some(super::GuideRack {
                key: "fog".into(),
                label: "雾灯排序架".into(),
                cols: 16,
                rows: 3,
                capacity: 48,
                physical: 48,
                split: 0,
            }),
            cells,
            ..Default::default()
        };
        let view = OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261209646226".into(),
            created: 1_796_758_000,
            pdf_count: 1,
            guides: vec![guide],
            sequences: vec![
                "第 22 序｜美辰 · 雾灯\n看板 RLN261209646226 · 12-09 18:26 出单\n\n6 种零件 · 52 EA · 50 个地址 · 库位 1P06\n6608509493K34 右｜23 EA｜地址 1-47 奇数（不含 37）\n6608509494C49 左｜23 EA｜地址 2-48 偶数（不含 40）\n9494J16 左｜1 EA｜地址 39\n6216J16 左｜1 EA｜地址 40\n6608390094BD7 右｜2 EA｜地址 41、43、45\n9495J16 右｜1 EA｜地址 42".into(),
            ],
            ..Default::default()
        };
        let delivery = OrderView {
            kind: "delivery".into(),
            supplier: "物产".into(),
            part: "左翼子板盖板".into(),
            board: "RLN261216804467".into(),
            created: 1_797_421_868,
            pdf_count: 1,
            sequences: vec![
                "看板件配送单｜物产 · 需发货\n配送编号 RLN261216804467-001 · 看板 RLN261216804467\n\n物料 6608181454SE9 左翼子板盖板｜112 EA\n批次 260525 · 原库位 Y01-01-01 → 目标库位 FR12 · 需求组 AS01\n物料 6608203004BD7 右翼子板盖板｜56 EA\n批次 260526 · 原库位 Y01-01-02 → 目标库位 FR12 · 需求组 AS01\n\n出单 12-16 19:51 · 待发货".into(),
            ],
            ..Default::default()
        };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".work");
        tokio::fs::create_dir_all(&dir).await.expect("建目录");
        for (theme, name) in [(Theme::Light, "orders"), (Theme::Dark, "orders-dark")] {
            let page = new_orders_html(&[view.clone(), delivery.clone()], theme);
            tokio::fs::write(dir.join(format!("{name}.html")), &page)
                .await
                .expect("写 HTML");
            let _ = page;
            let bytes: Vec<u8> = Vec::new();
            tokio::fs::write(dir.join(format!("{name}.jpg")), bytes)
                .await
                .expect("写图");
        }
    }

    #[test]
    fn summary_card_shows_sort_ranges_with_yesterday_today() {
        let mut card = sample();
        card.ranges = vec![super::RangeRow {
            part: "雾灯".into(),
            docs: 12,
            sequences: 5,
            suppliers: vec![super::RangeSupplier {
                name: "美辰".into(),
                docs: 12,
                sequences: 5,
                spans: vec![
                    super::RangeSpan {
                        date: "2026-12-18".into(),
                        day: "昨日".into(),
                        seqs: "20–24".into(),
                        count: 5,
                    },
                    super::RangeSpan {
                        date: "2026-12-19".into(),
                        day: "今日".into(),
                        seqs: "1–5".into(),
                        count: 5,
                    },
                ],
                omitted: 0,
                ..Default::default()
            }],
            ..Default::default()
        }];
        let page = html(&card, Theme::Light);
        assert!(page.contains("排序速查"));
        assert!(page.find("排序速查").unwrap() < page.find(r#"class="facts""#).unwrap());
        assert!(page.contains(r#"<i class="rday" data-day="昨日">昨日</i>"#));
        assert!(page.contains(r#"<i class="rday" data-day="今日">今日</i>"#));
        assert!(page.contains("<b>20–24</b>"));
        assert!(page.contains("<b>12</b> 单 · <b>5</b> 序"));
        assert!(page.contains("美辰"));
    }

    #[test]
    fn summary_card_marks_pending_in_ranges_and_keeps_quiet_when_zero() {
        let mut card = sample();
        card.ranges = Vec::new();
        card.pending = 0;
        let quiet = html(&card, Theme::Light);
        assert!(!quiet.contains("待出库"));
        assert!(!quiet.contains(r#"<div class="ranges"#));
        assert!(!quiet.contains(r#"<div class="ranges-empty"#));
        card.pending = 4;
        card.ranges = vec![super::RangeRow {
            part: "雾灯".into(),
            docs: 9,
            sequences: 3,
            pending: 4,
            suppliers: vec![super::RangeSupplier {
                name: "美辰".into(),
                docs: 9,
                sequences: 3,
                pending: 3,
                spans: vec![super::RangeSpan {
                    date: "2026-12-24".into(),
                    day: "今日".into(),
                    seqs: "1–3".into(),
                    count: 3,
                }],
                omitted: 0,
            }],
        }];
        for theme in [Theme::Light, Theme::Dark] {
            let page = html(&card, theme);
            assert!(page.contains(r#"class="ranges has-pending""#));
            assert!(page.contains(r#"class="rpending""#));
            assert!(page.contains("待出库</span><b>4</b>"));
            assert!(page.contains("板 · 尚未排完"));
            assert!(page.contains("待出库 3"));
            assert!(page.contains("var(--md-sys-color-warning-container)"));
            assert!(page.contains("var(--md-sys-color-on-warning-container)"));
            assert!(page.contains("var(--md-sys-color-warning)"));
        }
        // 还没排完、没有任何序号区间时，仍在速查区域给出待出库提示而不是空白。
        card.ranges.clear();
        let empty = html(&card, Theme::Dark);
        assert!(empty.contains("排序速查"));
        assert!(empty.contains("待出库"));
        assert!(empty.contains("尚未排完，序号区间待补"));
    }

    #[test]
    fn new_order_card_draws_colored_rack_guide() {
        let guide: super::GuideEntry = serde_json::from_str(
            r#"{
                "id":"1","group":"fog|1","supplier":"物产","part":"雾灯","seq":6,
                "rack":{"key":"fog","label":"雾灯排序架","cols":16,"rows":3,
                        "capacity":48,"physical":48,"split":0},
                "cells":[{"slot":1,"addr":"1","direction":"","code":"9493K34",
                          "tag":"宫廷米","paint":"宫廷米","variant":"","own":true}],
                "separators":[],"reserved":[],"mapping":[],"mixed":false
            }"#,
        )
        .expect("guide parses");
        let view = OrderView {
            kind: "board".into(),
            supplier: "物产".into(),
            part: "雾灯".into(),
            board: "RLN000000000001".into(),
            created: 1_797_421_868,
            sequences: vec![
                "第 6 序｜物产 · 雾灯\n看板 RLN000000000001\n\n9493K34 右｜1 EA｜料车地址 1".into(),
            ],
            guides: vec![guide],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains("架位速查 · 雾灯排序架"));
        assert!(page.contains(r#"data-cols="16""#));
        assert!(page.contains(r#"class="rk-cell is-own" data-paint="宫廷米""#));
        assert!(page.contains(r#"<span class="rk-tag">宫廷米</span>"#));
        assert!(page.contains(r#"<b class="rk-code">9493K34</b>"#));
        assert!(!page.contains("rk-who"), "架位表头不再重复上方供应商与序号");
        assert!(page.contains("16 × 3"));
        assert!(page.contains("top:-.12em"));
    }

    /// 肉眼验收：`cargo test render_sample_card -- --ignored --nocapture`
    /// 把样例卡片写到 `.work/card.html` 与 `.work/card.jpg`；
    /// 设了 `GLES_CARD_JSON` 就读那份真实快照（从站点 `/api/summary` 取的 `card`）出图。
    #[tokio::test]
    #[ignore]
    async fn render_sample_card() {
        let card = match std::env::var("GLES_CARD_JSON") {
            Ok(path) => serde_json::from_str(&std::fs::read_to_string(path).expect("读快照"))
                .expect("快照可解析"),
            Err(_) => sample(),
        };
        for (theme, name) in [(Theme::Light, "card"), (Theme::Dark, "card-dark")] {
            let page = html(&card, theme);
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".work");
            tokio::fs::create_dir_all(&dir).await.expect("建目录");
            tokio::fs::write(dir.join(format!("{name}.html")), &page)
                .await
                .expect("写 HTML");
            let _ = page;
            let bytes: Vec<u8> = Vec::new();
            tokio::fs::write(dir.join(format!("{name}.jpg")), bytes)
                .await
                .expect("写图");
        }
    }
    #[test]
    fn order_card_distinguishes_black_base_and_black_p() {
        let view = OrderView {
            kind: "board".into(),
            supplier: "物产".into(),
            part: "雾灯".into(),
            board: "RLN261224000001".into(),
            created: 1_797_421_868,
            sequences: vec![
                "第 6 序｜物产 · 雾灯\n看板 RLN261224000001\n\n2 种零件 · 2 EA\n3004BD7 右｜1 EA｜地址 1\n3873BD7 左｜1 EA｜地址 2".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view], Theme::Light);
        let all = page
            .matches(r#"class="paint" data-swatch="高亮黑" data-color-code="BD7""#)
            .count();
        let bold = page
            .matches(r#"class="paint" data-swatch="高亮黑" data-color-code="BD7" data-variant="p""#)
            .count();
        assert_eq!(all, 2, "应同时出现基础版与杠P 两枚高亮黑胶囊");
        assert_eq!(bold, 1, "杠P 应带 p 变体胶囊");
        assert_eq!(all - bold, 1, "黑色基础版应保留普通胶囊");
        assert_eq!(page.matches(r#"class="vmark" data-variant="p""#).count(), 1);
        assert_eq!(page.matches(r#"class="oitem is-p""#).count(), 1);
        assert_eq!(page.matches(r#"class="oitem""#).count(), 1);
        assert!(page.contains("杠P 1"));
        assert!(page.contains(r#".paint[data-variant="p"]"#));
        assert!(page.contains("repeating-linear-gradient(135deg"));
        assert!(page.contains(r#".vmark[data-variant="p"]"#));
        assert!(page.contains(r#".oitem.is-p"#));
    }

    fn all_color_order(supplier: &str, codes: &[(&str, &str)]) -> OrderView {
        let mut lines = format!(
            "第 8 序｜{supplier} · 雾灯\n看板 RLN261224000009\n\n{} 种零件\n",
            codes.len()
        );
        for (index, (code, side)) in codes.iter().enumerate() {
            lines.push_str(&format!("{code} {side}｜1 EA｜地址 {}\n", index + 1));
        }
        OrderView {
            kind: "board".into(),
            supplier: supplier.into(),
            part: "雾灯".into(),
            board: "RLN261224000009".into(),
            created: 1_797_421_868,
            sequences: vec![lines],
            ..Default::default()
        }
    }

    fn dense_rack_guide(cols: usize) -> OrderView {
        let paints = [
            "高亮黑",
            "酒红",
            "铂金棕",
            "宫廷米",
            "冰岛灰",
            "女王紫",
            "科技灰",
            "科技品红",
            "天青月白",
            "瓦当绿",
            "碧霄蓝",
            "激情红",
        ];
        let mut cells = Vec::new();
        for idx in 0..(cols * 3) {
            if idx % 7 == 6 || idx == cols * 3 - 1 {
                cells.push(None);
                continue;
            }
            let paint = paints[idx % paints.len()];
            let variant = match idx % 5 {
                1 => "杠P",
                3 => "试装",
                _ => "",
            };
            cells.push(Some(super::GuideCell {
                slot: (idx + 1) as i64,
                addr: (idx + 1).to_string(),
                direction: if idx % 2 == 0 {
                    "右".into()
                } else {
                    "左".into()
                },
                code: format!("9493{}", ["K34", "C49", "J16", "C34", "E62"][idx % 5]),
                tag: paint.to_string(),
                paint: paint.to_string(),
                variant: variant.to_string(),
                own: idx % 6 == 0,
            }));
        }
        let guide = super::GuideEntry {
            id: "rack".into(),
            group: "fog|rack".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            seq: Some(6),
            rack: Some(super::GuideRack {
                key: "fog".into(),
                label: "雾灯排序架".into(),
                cols,
                rows: 3,
                capacity: cols * 3,
                physical: cols * 3,
                split: 0,
            }),
            cells,
            ..Default::default()
        };
        OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261224000016".into(),
            created: 1_797_421_868,
            sequences: vec!["第 6 序｜美辰 · 雾灯\n看板 RLN261224000016\n\n2 种零件 · 2 EA".into()],
            guides: vec![guide],
            ..Default::default()
        }
    }

    /// 黑色基础版 vs 黑色杠P 的视觉对照样张：真实站点给漆名短标「黑」/「黑P」。
    fn variant_rack_guide() -> OrderView {
        let mut cells = Vec::new();
        let dirs = ["右", "左", ""];
        let codes = ["9493J16", "9493C49", "9493K34", "9493C34"];
        for idx in 0..48usize {
            if matches!(idx, 6 | 21 | 39) {
                cells.push(None);
                continue;
            }
            let (paint, variant, own) = match idx / 16 {
                0 => (
                    "高亮黑",
                    if idx % 2 == 1 { "杠P" } else { "" },
                    idx % 4 == 0,
                ),
                1 => match idx % 8 {
                    0 => ("高亮黑", "", idx % 5 == 0),
                    1 => ("高亮黑", "杠P", false),
                    2 => ("宫廷米", "试装", idx % 5 == 0),
                    3 => ("宫廷米", "", false),
                    4 => ("科技品红", "试装", false),
                    5 => ("科技品红", "", idx % 5 == 0),
                    6 => ("冰岛灰", "", false),
                    _ => ("冰岛灰", "杠P", false),
                },
                _ => match idx % 6 {
                    0 => ("高亮黑", "", idx % 4 == 0),
                    1 => ("高亮黑", "杠P", true),
                    2 => ("高亮黑", "", false),
                    3 => ("高亮黑", "杠P", false),
                    4 => ("宫廷米", "试装", true),
                    _ => ("科技品红", "试装", false),
                },
            };
            let short = match paint {
                "高亮黑" => "黑",
                "铂金棕" => "棕",
                other => other,
            };
            let tag = match variant {
                "杠P" => format!("{short}P"),
                "试装" => format!("{short}试"),
                _ => short.to_string(),
            };
            cells.push(Some(super::GuideCell {
                slot: (idx + 1) as i64,
                addr: (idx + 1).to_string(),
                direction: dirs[idx % dirs.len()].into(),
                code: codes[idx % codes.len()].into(),
                tag,
                paint: paint.to_string(),
                variant: variant.to_string(),
                own,
            }));
        }
        let guide = super::GuideEntry {
            id: "rack-variants".into(),
            group: "fog|rack-variants".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            seq: Some(6),
            rack: Some(super::GuideRack {
                key: "fog".into(),
                label: "雾灯排序架".into(),
                cols: 16,
                rows: 3,
                capacity: 48,
                physical: 48,
                split: 0,
            }),
            cells,
            ..Default::default()
        };
        OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261224000017".into(),
            created: 1_797_421_868,
            sequences: vec!["第 6 序｜美辰 · 雾灯\n看板 RLN261224000017\n\n2 种零件 · 2 EA".into()],
            guides: vec![guide],
            ..Default::default()
        }
    }

    #[test]
    fn rack_cells_separate_black_p_from_black_base_without_reading_text() {
        let page = new_orders_html(&[variant_rack_guide()], Theme::Light);
        // 两种黑色共用同一漆名文本；P 后缀改由切角标/纹理/图例承载，不再塞回文本。
        assert!(page.contains(r#"<span class="rk-tag">黑</span>"#));
        assert!(page.contains(r#"<span class="rk-tag has-sw">黑</span>"#));
        assert!(!page.contains("黑P</span>"));
        assert!(page.contains(r#"class="rk-cell is-own" data-paint="高亮黑" data-variant="p""#));
        assert!(
            page.matches(r#"<span class="rk-flag" data-variant="p">P</span>"#)
                .count()
                >= 4
        );
        assert!(page.contains(r#"class="rk-legend""#));
        assert!(page.contains(r#"<i class="rk-lg-box"></i>基础"#));
        assert!(page.contains(r#"<i class="rk-lg-p">P</i>杠P"#));
        assert!(page.contains(r#"<i class="rk-lg-trial">试</i>试装"#));
        // 试装后缀同样不占漆名宽度（科技品红试 -> 科技品红）。
        assert!(page.contains(r#"<span class="rk-tag">科技品红</span>"#));
        assert!(!page.contains("科技品红试"));
        // 件别视觉：暖橙切角 + 斜纹底 + 斜纹样块；试装虚线框。
        assert!(page.contains("--md-variant-p: #9d3607;"));
        assert!(page.contains("--md-variant-p: #ffb27a;"));
        assert!(page.contains(".rk-cell[data-variant=\"p\"]{"));
        assert!(page.contains("border-radius:3px 12px 4px 4px"));
        assert!(page.contains("repeating-linear-gradient(135deg"));
        assert!(page.contains(".rk-cell[data-variant=\"p\"] .rk-tag.has-sw::before"));
        assert!(page.contains(".rk-cell[data-variant=\"trial\"]::after"));
        assert!(page.contains("1px dashed"));
        assert!(!page.contains("P=杠P，试=试装"));
    }

    #[test]
    fn dense_rack_css_keeps_long_paint_names_and_badges_inside_cells() {
        for cols in [16usize, 13usize] {
            let page = new_orders_html(&[dense_rack_guide(cols)], Theme::Light);
            assert!(page.contains(&format!(r#"class="rk-grid" data-cols="{cols}""#)));
            for paint in ["高亮黑", "科技品红", "天青月白", "铂金棕", "激情红"] {
                assert!(
                    page.contains(&format!(r#"<span class="rk-tag">{paint}</span>"#)),
                    "missing {paint}"
                );
            }
            assert!(page.contains(&format!(
                ".rk-grid[data-cols=\"{cols}\"] .rk-tag{{font-size:"
            )));
            assert!(page.contains(".rk-grid[data-cols=\"16\"] .rk-tag{font-size:6.1px}"));
            assert!(page.contains(".rk-grid[data-cols=\"13\"] .rk-tag{font-size:6.9px}"));
            assert!(page.contains("white-space:nowrap;overflow:hidden;text-overflow:ellipsis"));
            assert!(page.contains(r#"<span class="rk-flag" data-variant="p">P</span>"#));
            assert!(page.contains(r#"<span class="rk-flag" data-variant="trial">试</span>"#));
            assert!(!page.contains("::after{content:\"P\""));
            assert!(page.contains(".rk-cell.is-other{opacity:1}"));
            // 漆色块实色填充 + 高对比墨色，不靠整格浅底表达漆色。
            assert!(page.contains(".rk-cell[data-paint=\"冰岛灰\"]{--rk-paint:var(--md-paint-iceland-grey);--rk-ink:#101416}"));
            assert!(page.contains(".rk-cell[data-paint=\"瓦当绿\"]{--rk-paint:var(--md-paint-eave-green);--rk-ink:#fff}"));
            assert!(page.contains("--md-paint-iceland-grey: #93a1ad;"));
            assert!(page.contains("--md-paint-eave-green: #2f7358;"));
        }
    }

    #[test]
    fn long_rack_codes_keep_short_tail_and_full_code_without_overflowing() {
        let mut view = dense_rack_guide(16);
        let cells = &mut view.guides[0].cells;
        cells[0] = Some(super::GuideCell {
            slot: 1,
            addr: "1".into(),
            direction: "右".into(),
            code: "6608509493K34".into(),
            tag: "宫廷米".into(),
            paint: "宫廷米".into(),
            variant: "杠P".into(),
            own: true,
        });
        cells[1] = Some(super::GuideCell {
            slot: 2,
            addr: "2".into(),
            direction: "左".into(),
            code: "超长中文料号测试".into(),
            tag: String::new(),
            paint: "冰岛灰".into(),
            variant: "试装".into(),
            own: false,
        });
        let page = new_orders_html(&[view], Theme::Light);
        assert!(page.contains(r#"<b class="rk-code" title="6608509493K34">9493K34</b>"#));
        assert!(!page.contains(r#"<b class="rk-code">6608509493K34</b>"#));
        assert!(
            page.contains(r#"<b class="rk-code" title="超长中文料号测试">超长中文料号测试</b>"#)
        );
        assert!(
            page.contains(r#"<span class="rk-tag">冰岛灰</span>"#),
            "缺 tag 时退回漆色名"
        );
        assert!(page.contains("长料号取末七位，全码见明细"));
    }

    /// 肉眼与 DOM 验收：把 16/13 列全漆色样张写到 .work/，再用浏览器测量是否裁切。
    #[tokio::test]
    #[ignore]
    async fn render_rack_guide_samples() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".work");
        tokio::fs::create_dir_all(&dir).await.expect("建目录");
        for cols in [16usize, 13usize] {
            for (theme, suffix) in [(Theme::Light, ""), (Theme::Dark, "-dark")] {
                let page = new_orders_html(&[dense_rack_guide(cols)], theme);
                tokio::fs::write(dir.join(format!("rack-{cols}{suffix}.html")), page)
                    .await
                    .expect("写 HTML");
            }
        }
        for (theme, suffix) in [(Theme::Light, ""), (Theme::Dark, "-dark")] {
            let page = new_orders_html(&[variant_rack_guide()], theme);
            tokio::fs::write(dir.join(format!("rack-variants{suffix}.html")), page)
                .await
                .expect("写 HTML");
            let page = new_orders_html(&[long_mixed_rack_guide()], theme);
            tokio::fs::write(dir.join(format!("rack-mixed-long{suffix}.html")), page)
                .await
                .expect("写 HTML");
            let ranges = ranges_sample();
            let summary = html(&ranges, theme);
            tokio::fs::write(dir.join(format!("summary-ranges{suffix}.html")), summary)
                .await
                .expect("写 HTML");
        }
    }

    fn long_mixed_rack_guide() -> OrderView {
        let paints = [
            "冰岛灰",
            "冰岛灰",
            "冰岛灰",
            "瓦当绿",
            "冰岛灰",
            "科技灰",
            "冰岛灰",
            "冰岛灰",
            "天青月白",
            "冰岛灰",
            "碧霄蓝",
            "冰岛灰",
            "群岛灰",
            "冰岛灰",
            "宫廷米",
            "冰岛灰",
        ];
        let mut cells = Vec::new();
        for idx in 0..48usize {
            if idx % 9 == 8 {
                cells.push(None);
                continue;
            }
            let paint = paints[idx % paints.len()];
            let (code, variant) = match idx % 6 {
                0 => ("6608509493K34".to_string(), "杠P"),
                1 => ("6608181454BD7".to_string(), "试装"),
                2 => ("9493C49".to_string(), ""),
                3 => ("超长中文料号测试".to_string(), ""),
                4 => ("9493E62".to_string(), ""),
                _ => (format!("9494{}", ["J16", "C34", "E62"][idx % 3]), ""),
            };
            cells.push(Some(super::GuideCell {
                slot: (idx + 1) as i64,
                addr: (idx + 1).to_string(),
                direction: if idx % 2 == 0 {
                    "右".into()
                } else {
                    "左".into()
                },
                code,
                tag: if paint == "群岛灰" {
                    String::new()
                } else {
                    paint.to_string()
                },
                paint: if paint == "群岛灰" {
                    "冰岛灰".into()
                } else {
                    paint.to_string()
                },
                variant: variant.to_string(),
                own: idx % 7 == 0 || idx == 3,
            }));
        }
        let guide = super::GuideEntry {
            id: "rack".into(),
            group: "fog|rack".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            seq: Some(6),
            rack: Some(super::GuideRack {
                key: "fog".into(),
                label: "雾灯排序架".into(),
                cols: 16,
                rows: 3,
                capacity: 48,
                physical: 48,
                split: 0,
            }),
            cells,
            mixed: true,
            mapping: vec![
                super::GuideMapping {
                    own: true,
                    label: "本单原址".into(),
                    text: "第 6 序 · 雾灯".into(),
                },
                super::GuideMapping {
                    own: false,
                    label: "同架混放".into(),
                    text: "同架其它单按原址核对".into(),
                },
            ],
            overflow: 1,
            conflicts: 1,
            missing: 2,
            ..Default::default()
        };
        OrderView {
            kind: "board".into(),
            supplier: "美辰".into(),
            part: "雾灯".into(),
            board: "RLN261224000016".into(),
            created: 1_797_421_868,
            sequences: vec!["第 6 序｜美辰 · 雾灯\n看板 RLN261224000016 · 12-24 18:26 出单\n\n2 种零件 · 23 EA\n6608509493K34 右｜23 EA｜地址 1-37 奇数\n6608181454BD7 左｜2 EA｜地址 1-3".into()],
            guides: vec![guide],
            ..Default::default()
        }
    }

    fn ranges_sample() -> Card {
        let mut card = sample();
        card.pending = 3;
        card.ranges = vec![super::RangeRow {
            part: "雾灯".into(),
            docs: 12,
            sequences: 5,
            pending: 3,
            suppliers: vec![
                super::RangeSupplier {
                    name: "美辰".into(),
                    docs: 9,
                    sequences: 3,
                    pending: 2,
                    spans: vec![
                        super::RangeSpan {
                            date: "2026-12-23".into(),
                            day: "昨日".into(),
                            seqs: "20–24".into(),
                            count: 5,
                        },
                        super::RangeSpan {
                            date: "2026-12-24".into(),
                            day: "今日".into(),
                            seqs: "1–5".into(),
                            count: 5,
                        },
                    ],
                    omitted: 0,
                },
                super::RangeSupplier {
                    name: "物产".into(),
                    docs: 3,
                    sequences: 2,
                    pending: 1,
                    spans: vec![super::RangeSpan {
                        date: "2026-12-24".into(),
                        day: "今日".into(),
                        seqs: "6–7".into(),
                        count: 2,
                    }],
                    omitted: 0,
                },
            ],
        }];
        card
    }

    /// 一次生成全部 GLES 卡片视觉回归样张（架位/混放长码/统计速查/订单/全色矩阵）。
    #[test]
    #[ignore]
    fn render_gles_card_samples() {
        render_rack_guide_samples();
        render_sample_card();
        render_sample_orders();
        render_color_matrix_orders();
    }

    /// 全部漆色 × 件别组合的一页样张（物产/乔路铭 普通色 + 杠P，美辰 雾灯多色 + 试装）。
    #[tokio::test]
    #[ignore]
    async fn render_color_matrix_orders() {
        let wuchan = all_color_order(
            "物产",
            &[
                ("3004BD7", "右"),
                ("3004E69", "左"),
                ("3004K48", "右"),
                ("3873BD7", "左"),
                ("3874BD7", "右"),
                ("3873E69", "左"),
            ],
        );
        let qiaolum = all_color_order(
            "乔路铭",
            &[
                ("2823BD7", "右"),
                ("2823K48", "左"),
                ("2824E69", "右"),
                ("3882BD7", "左"),
            ],
        );
        let meichen = all_color_order(
            "美辰",
            &[
                ("9493K34", "右"),
                ("9494C49", "左"),
                ("9493J16", "右"),
                ("9494C34", "左"),
                ("9493E62", "右"),
                ("9494G79", "左"),
                ("9493I66", "右"),
                ("9494GC4", "左"),
                ("6216K34", "左"),
                ("6215C49", "右"),
            ],
        );
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".work");
        tokio::fs::create_dir_all(&dir).await.expect("建目录");
        for (theme, name) in [(Theme::Light, "colors"), (Theme::Dark, "colors-dark")] {
            let page = new_orders_html(&[wuchan.clone(), qiaolum.clone(), meichen.clone()], theme);
            tokio::fs::write(dir.join(format!("{name}.html")), &page)
                .await
                .expect("写 HTML");
        }
    }
}
