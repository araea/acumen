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

use crate::render::web::{DESIGN_SYSTEM, Shot, esc, shoot};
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
    pub suppliers: Vec<Supplier>,
    pub shifts: Option<Shifts>,
    pub deliveries: Option<Deliveries>,
    pub notes: Vec<String>,
    pub prefix: String,
    pub groups: Vec<Group>,
    pub total_items: i64,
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
    /// 物料短号，如 `9493J16`。
    pub key: String,
    pub side: String,
    pub quantity_text: String,
    pub docs: i64,
    pub seq_text: String,
    pub boards: Vec<String>,
    pub location_text: String,
    pub notes: Vec<String>,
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
        _ => match crate::clock::beijing_now().hour() {
            7..=18 => Theme::Light,
            _ => Theme::Dark,
        },
    }
}

/// 北京时间的一小段格式化。
fn clock(ts: i64, fmt: &str) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|at| {
            at.with_timezone(&crate::clock::beijing())
                .format(fmt)
                .to_string()
        })
        .unwrap_or_default()
}

/// 出图时刻（北京时间）。
fn stamp() -> String {
    crate::clock::beijing_now()
        .format("%m-%d %H:%M")
        .to_string()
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

/// 一张卡片图。统一走 `.shot` 选择器与 JPEG：长统计图比 PNG 小一个量级。
pub async fn capture(html: &str, scale: f64) -> Result<Vec<u8>> {
    let b64 = shoot(
        Shot::new(html, WIDTH)
            .scale(scale)
            .jpeg(93)
            .max_height(20_000.0),
    )
    .await?;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    Ok(STANDARD.decode(b64)?)
}

/// 版式。令牌与组件基元来自 `res/cards/m3e.css`（[`DESIGN_SYSTEM`]），
/// 这里只写这张卡自己的位置与节奏，不写色值字面量。
const CSS: &str = r#"
body{width:608px}
.shot{padding:var(--md-space-3)}
.card{padding:var(--md-space-6)}
.card .md-eyebrow{margin-bottom:var(--md-space-3)}

/* —— 标题区：口径与日期同一条基线 ——
   「排序统计」是这张图的名字，班次是读数的口径；两者同一行，读者不会把白班的数字当周期。 */
.head{display:flex;align-items:center;gap:var(--md-space-3);flex-wrap:wrap}
.head h1{margin:0;font-size:var(--md-type-headline-large-size);line-height:1.12;
  font-weight:800;letter-spacing:-.015em;color:var(--md-sys-color-on-surface)}
.pill{display:inline-flex;align-items:center;padding:3px 12px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-primary);color:var(--md-sys-color-on-primary);
  font-size:var(--md-type-label-large-size);line-height:1.5;font-weight:800;letter-spacing:.04em;
  white-space:nowrap}
.sub{margin-top:7px;font-size:var(--md-type-title-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.sub b{font-weight:700;color:var(--md-sys-color-on-surface)}
.rule{margin:var(--md-space-4) 0 0}

/* —— 四个读数格 ——
   单、序、看板、物料是这张统计的四个坐标；需求量放事实清单，避免一个格子塞两个单位。 */
.kpis{display:grid;grid-auto-flow:column;grid-auto-columns:minmax(0,1fr);
  gap:7px;margin-top:var(--md-space-4)}
.kpi{padding:9px 11px 10px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low);
  border:1px solid var(--md-sys-color-outline-variant);min-width:0}
.kpi b{display:block;font-size:29px;line-height:1.05;font-weight:800;letter-spacing:-.02em;
  color:var(--md-sys-color-primary);font-variant-numeric:tabular-nums;white-space:nowrap}
.kpi span{display:block;margin-top:2px;font-size:var(--md-type-label-medium-size);
  line-height:1.35;color:var(--md-sys-color-on-surface-variant);white-space:nowrap}
.kpi:first-child{background:var(--md-sys-color-primary);border-color:transparent}
.kpi:first-child b,.kpi:first-child span{color:var(--md-sys-color-on-primary)}
.kpi:first-child span{opacity:.82}

/* —— 事实清单 ——
   两列、标签左值右。每条一格浅底（M3E 的 tonal 分层）：格子不成双时也不会留下一条断线。 */
.facts{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));
  gap:6px;margin-top:var(--md-space-3)}
.fact{display:grid;grid-template-columns:auto minmax(0,1fr);align-items:baseline;
  gap:var(--md-space-3);min-width:0;padding:6px 11px;border-radius:var(--md-shape-s);
  background:var(--md-sys-color-surface-container)}
.fact span{flex:none;font-size:var(--md-type-label-medium-size);line-height:1.4;
  letter-spacing:.05em;color:var(--md-sys-color-on-surface-variant);white-space:nowrap}
.fact b{min-width:0;font-size:var(--md-type-body-medium-size);line-height:1.4;font-weight:700;
  color:var(--md-sys-color-on-surface);text-align:right;font-variant-numeric:tabular-nums;overflow-wrap:anywhere}

/* —— 供应商 —— */
.chips{display:flex;flex-wrap:wrap;gap:6px;margin-top:var(--md-space-3)}
.chip{padding:2px 10px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-secondary-container);
  color:var(--md-sys-color-on-secondary-container);
  font-size:var(--md-type-label-medium-size);line-height:1.55;font-weight:600;
  white-space:nowrap;font-variant-numeric:tabular-nums}

/* —— 构成条：供应商占比与白夜班，一眼看结构 ——
   条上不写字，字数在下面的图例里；色块只帮读者看出「大概谁多」，精确数字仍要读得出来。 */
.panels{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));
  gap:10px;margin-top:var(--md-space-3)}
.panel{padding:9px 11px 10px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low);
  border:1px solid var(--md-sys-color-outline-variant);min-width:0}
.panel h3{margin:0;font-size:var(--md-type-label-medium-size);line-height:1.4;font-weight:700;
  letter-spacing:.05em;color:var(--md-sys-color-on-surface-variant)}
.mixbar,.splitbar{display:flex;height:8px;margin-top:8px;border-radius:var(--md-shape-full);
  overflow:hidden;background:var(--md-sys-color-surface-container-high);gap:2px}
.mixbar i,.splitbar i{display:block;height:100%;min-width:2px;border-radius:var(--md-shape-full)}
.mixbar i{flex:1 1 0}
.s1{--c:var(--md-sys-color-primary)}
.s2{--c:var(--md-sys-color-tertiary)}
.s3{--c:var(--md-sys-color-secondary)}
.s4{--c:var(--md-sys-color-warning)}
.s5{--c:var(--md-sys-color-success)}
.mixbar i{background:var(--c)}
.mixleg,.shiftleg{display:flex;flex-wrap:wrap;gap:3px 10px;margin-top:7px;
  font-size:var(--md-type-label-small-size);line-height:1.5;color:var(--md-sys-color-on-surface-variant)}
.mixleg span,.shiftleg span{display:inline-flex;align-items:baseline;gap:4px;white-space:nowrap}
.mixleg span::before,.shiftleg span::before{content:"";width:6px;height:6px;border-radius:50%;
  background:var(--c);flex:none;transform:translateY(-1px)}
.mixleg b,.shiftleg b{font-weight:800;color:var(--md-sys-color-on-surface);font-variant-numeric:tabular-nums}
.splitday{--c:var(--md-sys-color-primary)}
.splitnight{--c:var(--md-sys-color-tertiary)}
.splitbar i{background:var(--c)}

/* —— 待核提示 ——
   唯一允许用警示色的地方：这是「要不要现在去核对」的开关，不是装饰。 */
.notes{margin-top:var(--md-space-3);padding:8px 13px;border-radius:var(--md-shape-s);
  background:color-mix(in srgb, var(--md-sys-color-warning) 13%, transparent);
  border-left:3px solid var(--md-sys-color-warning);
  color:var(--md-sys-color-warning);
  font-size:var(--md-type-label-large-size);line-height:1.55;font-weight:700}

/* —— 分组 ——
   一组一段：组头一行（部位 + 汇总），下面是该部位的几种物料。
   组与组之间一条细线，不加留白块——一眼能看到下一组从哪儿开始。 */
.groups{margin-top:var(--md-space-4)}
.group{padding-top:var(--md-space-3)}
.group+.group{margin-top:var(--md-space-1);
  border-top:1px solid var(--md-sys-color-outline-variant)}
.ghead{display:flex;align-items:baseline;gap:var(--md-space-2);flex-wrap:wrap;
  padding-bottom:2px}
.gname{display:flex;align-items:center;gap:8px;font-size:var(--md-type-title-small-size);
  line-height:1.45;font-weight:800;color:var(--md-sys-color-on-surface);overflow-wrap:anywhere}
.gname::before{content:"";flex:none;width:4px;height:15px;border-radius:2px;
  background:var(--md-sys-color-primary)}
.gmeta{margin-left:auto;font-size:var(--md-type-label-medium-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);white-space:nowrap;
  font-variant-numeric:tabular-nums}
.row{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:1px var(--md-space-4);
  padding:7px 0 8px;border-bottom:1px solid var(--md-sys-color-outline-variant)}
.row:last-child{border-bottom:0}
.who{display:flex;align-items:baseline;gap:7px;min-width:0;flex-wrap:wrap}
.code{font-family:var(--md-font-mono);font-size:var(--md-type-title-small-size);
  line-height:1.45;font-weight:700;letter-spacing:.01em;
  color:var(--md-sys-color-on-surface);font-variant-numeric:tabular-nums}
.side{flex:none;padding:0 5px;border-radius:var(--md-shape-xs);
  background:var(--md-sys-color-primary-container);
  color:var(--md-sys-color-on-primary-container);
  font-size:var(--md-type-label-small-size);line-height:1.7;font-weight:700}
.qty{font-size:var(--md-type-title-small-size);line-height:1.45;font-weight:800;
  color:var(--md-sys-color-on-surface);white-space:nowrap;
  font-variant-numeric:tabular-nums}
.meta{grid-column:1/-1;display:flex;flex-wrap:wrap;align-items:baseline;gap:2px 9px;
  margin-top:2px;font-size:var(--md-type-label-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.meta>span{min-width:0;overflow-wrap:anywhere}
.meta>span+span::before{content:"·";margin-right:9px;color:var(--md-sys-color-outline)}
.meta em{font-style:normal;font-weight:800;color:var(--md-sys-color-warning)}
.meta b{font-weight:700;color:var(--md-sys-color-on-surface-variant)}

/* —— 收尾 —— */
.more{margin-top:var(--md-space-4);padding:8px 12px;border-radius:var(--md-shape-m);
  border:1px dashed var(--md-sys-color-outline-variant);
  font-size:var(--md-type-label-medium-size);line-height:1.6;
  color:var(--md-sys-color-on-surface-variant)}
.foot{margin-top:var(--md-space-5);padding-top:var(--md-space-4);
  border-top:1px solid var(--md-sys-color-outline-variant);
  display:flex;align-items:flex-end;justify-content:space-between;gap:var(--md-space-4);
  font-size:var(--md-type-label-medium-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-faint)}
.foot .left{min-width:0}
.foot .next{color:var(--md-sys-color-primary);font-weight:700;white-space:nowrap}

/* ==================== 新单速递 ==================== */
.orders{display:flex;flex-direction:column;gap:11px;margin-top:var(--md-space-4)}
.order{padding:11px 13px 9px;border-radius:var(--md-shape-l);
  background:var(--md-sys-color-surface-container-low);
  border:1px solid var(--md-sys-color-outline-variant)}
.order.delivery{background:color-mix(in srgb, var(--md-sys-color-warning) 7%, var(--md-sys-color-surface-container-low));
  border-color:color-mix(in srgb, var(--md-sys-color-warning) 30%, var(--md-sys-color-outline-variant))}
.ohead{display:flex;align-items:baseline;gap:8px;flex-wrap:wrap}
.seq{flex:none;padding:2px 9px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-primary);color:var(--md-sys-color-on-primary);
  font-size:var(--md-type-label-medium-size);line-height:1.6;font-weight:800;
  font-variant-numeric:tabular-nums;white-space:nowrap}
.delivery .seq{background:var(--md-sys-color-warning);color:var(--md-sys-color-on-warning)}
.who2{font-size:var(--md-type-title-small-size);line-height:1.45;font-weight:800;
  color:var(--md-sys-color-on-surface);overflow-wrap:anywhere}
.ohead .when{margin-left:auto;font-size:var(--md-type-label-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-faint);white-space:nowrap;font-variant-numeric:tabular-nums}
.oboard{margin-top:5px;font-size:var(--md-type-label-medium-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums;overflow-wrap:anywhere}
.oboard b{font-family:var(--md-font-mono);font-weight:700;color:var(--md-sys-color-on-surface)}
.osum{margin-top:4px;font-size:var(--md-type-label-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.oitems{list-style:none;margin:7px 0 0;padding:0}
.oitem{padding:7px 0 6px;border-top:1px solid var(--md-sys-color-outline-variant)}
.oline{display:flex;align-items:baseline;gap:7px;min-width:0;flex-wrap:wrap}
.oline .qty{margin-left:auto}
.addr{margin-top:2px;font-size:var(--md-type-label-small-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums;overflow-wrap:anywhere}
.ofoot{margin-top:7px;padding-top:6px;border-top:1px dashed var(--md-sys-color-outline-variant);
  display:flex;align-items:baseline;justify-content:space-between;gap:var(--md-space-3);
  font-size:var(--md-type-label-small-size);line-height:1.5;color:var(--md-sys-color-on-surface-faint)}
.ofoot b{font-weight:700;color:var(--md-sys-color-on-surface-variant)}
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
            body.push_str(&format!(
                r#"<div class="row"><div class="who"><b class="code">{}</b>{side}</div><div class="qty">{}</div><div class="meta">{}</div></div>"#,
                esc(&item.key),
                esc(&item.quantity_text),
                item_meta(item),
                side = side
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
        legend.push_str(&format!(
            r#"<span class="{class}"><b>{}</b> {} 单</span>"#,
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
        r#"<div class="panel"><h3>班次构成 · {} 单</h3><div class="splitbar"><i class="splitday" style="width:{day:.2}%"></i><i class="splitnight" style="width:{night:.2}%"></i></div><div class="shiftleg"><span class="splitday"><b>白班</b> {} 单</span><span class="splitnight"><b>夜班</b> {} 单</span></div></div>"#,
        total, shifts.day, shifts.night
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

    let mut chips = String::new();
    for supplier in &card.suppliers {
        chips.push_str(&format!(
            r#"<span class="chip">{} {} 单</span>"#,
            esc(&supplier.name),
            supplier.docs
        ));
    }
    let chips = if chips.is_empty() {
        String::new()
    } else {
        format!(r#"<div class="chips">{chips}</div>"#)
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

    let (groups, omitted) = groups_html(card);
    let more = if omitted == 0 {
        String::new()
    } else {
        format!(
            r#"<div class="more">图上还有 {omitted} 种物料没有画完 · 发「排序统计 全文」取完整文字</div>"#
        )
    };

    let prefix = if card.prefix.is_empty() {
        String::new()
    } else {
        format!(" · 看板号省略前缀 {}", esc(&card.prefix))
    };
    let foot_left = format!(
        "远天排序台 · 采集 {}{prefix}",
        clock(card.through, "%m-%d %H:%M")
    );

    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><style>{css}</style></head>
<body class="scheme-sort md-text{theme}"><div class="shot"><div class="card md-card">
<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>远天排序台<span class="md-kicker-en">SORT CONSOLE</span></div><span class="md-stamp">{stamp_text}</span></div>
<div class="head"><h1>{title}</h1><span class="pill">{label}</span></div>
<div class="sub">{sub}</div>
<hr class="rule md-rule">
<div class="kpis">{kpis}</div>
{facts}
{chips}
{panels}
{notes}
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
        chips = chips,
        panels = panels,
        notes = notes,
        groups = groups,
        more = more,
        foot_left = esc(&foot_left),
    )
}

// ==================== 新单速递 ====================

#[derive(Clone, Debug, Default)]
struct ParsedItem {
    code: String,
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
        .filter(|part| part.starts_with("地址"))
        .collect::<Vec<_>>()
        .join("、");
    let (code, side) = split_sides(who);
    Some(ParsedItem {
        code,
        side,
        quantity,
        address,
    })
}

/// 站点正文里的一行配送物料：`物料 6608181454BD7｜574452`。
fn parse_delivery_item(line: &str) -> Option<ParsedItem> {
    let rest = line.strip_prefix("物料 ")?.trim();
    let (code, quantity) = rest.split_once('｜')?;
    Some(ParsedItem {
        code: code.trim().to_string(),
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

fn order_section_html(section: &ParsedSection, view: &OrderView) -> String {
    let delivery = view.kind.eq_ignore_ascii_case("delivery");
    let who = [section.supplier.as_str(), section.part.as_str()]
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
        // 只用等宽字标出看板号，其余照站点原文。
        let line = &section.board_line;
        let mut body = esc(line);
        if !view.board.is_empty() {
            let full = esc(&view.board);
            if let Some(at) = body.find(&full) {
                body.replace_range(at..at + full.len(), &format!("<b>{full}</b>"));
            }
        }
        format!(r#"<div class="oboard">{body}</div>"#)
    };
    let summary = if section.summary.is_empty() {
        String::new()
    } else {
        format!(r#"<div class="osum">{}</div>"#, esc(&section.summary))
    };
    let mut rows = String::new();
    for item in section.items.iter().take(MAX_ORDER_ITEMS) {
        let side = if item.side.is_empty() {
            String::new()
        } else {
            format!(r#"<i class="side">{}</i>"#, esc(&item.side))
        };
        let address = if item.address.is_empty() {
            String::new()
        } else {
            format!(r#"<p class="addr">{}</p>"#, esc(&item.address))
        };
        rows.push_str(&format!(
            r#"<li class="oitem"><div class="oline"><b class="code">{code}</b>{side}<span class="qty">{qty}</span></div>{address}</li>"#,
            code = esc(&item.code),
            qty = esc(&item.quantity),
        ));
    }
    let items = if rows.is_empty() {
        if section.raw.is_empty() {
            String::new()
        } else {
            format!(r#"<pre class="raw">{}</pre>"#, esc(&section.raw.join("\n")))
        }
    } else {
        format!(r#"<ul class="oitems">{rows}</ul>"#)
    };
    let mut facts = String::new();
    for fact in &section.facts {
        facts.push_str(&format!(r#"<div class="osum">{}</div>"#, esc(fact)));
    }
    // 站点正文已带「车号」时由上面的 facts 原样展示；老站点没有这一行时
    // 用事件里的结构化 VIN 补一条，不让最新版排序台的核心信息在卡片上消失。
    if !section.facts.iter().any(|fact| fact.starts_with("车号"))
        && let Some(vin) = vin_label(view)
    {
        facts.push_str(&format!(r#"<div class="osum">{}</div>"#, esc(&vin)));
    }
    let foot = {
        let mut bits: Vec<String> = Vec::new();
        if section.items.len() > MAX_ORDER_ITEMS {
            bits.push(format!(
                "另有 {} 种物料",
                section.items.len() - MAX_ORDER_ITEMS
            ));
        }
        if view.pdf_count > 0 {
            bits.push(format!("原版纸单随附 {} 份", view.pdf_count));
        } else if !section.items.is_empty() {
            bits.push("明细如上".into());
        }
        if bits.is_empty() {
            String::new()
        } else {
            format!(
                r#"<div class="ofoot"><span>{}</span><b>{}</b></div>"#,
                esc(&bits[0]),
                if view.pdf_count > 0 {
                    "打印看纸单"
                } else {
                    "以现场为准"
                }
            )
        }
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
        r#"<section class="{class}"><div class="ohead"><span class="seq">{seq}</span><span class="who2">{who}</span>{status}<span class="when">{when}</span></div>{board}{summary}{items}{facts}{foot}</section>"#,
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

fn orders_html(orders: &[OrderView], theme: Theme) -> String {
    let css = format!("{DESIGN_SYSTEM}{CSS}");
    let sections: Vec<String> = orders
        .iter()
        .flat_map(|view| {
            view.sequences
                .iter()
                .map(|text| (text, view))
                .collect::<Vec<_>>()
        })
        .take(MAX_ORDER_SECTIONS)
        .map(|(text, view)| {
            let parsed = parse_sequence(text, view);
            order_section_html(&parsed, view)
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
        clock(crate::clock::beijing_now().timestamp(), "%m-%d %H:%M")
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
        format!(r#"<div class="orders">{}</div>"#, sections.join(""))
    };
    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><style>{css}</style></head>
<body class="scheme-sort md-text{theme}"><div class="shot"><div class="card md-card">
<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>远天排序台<span class="md-kicker-en">NEW ORDERS</span></div><span class="md-stamp">出图 {stamp}</span></div>
<div class="head"><h1>新单速递</h1><span class="pill">{counts}</span></div>
<div class="sub">{range} · 明细到齐才整单推送</div>
<hr class="rule md-rule">
{body}
<div class="foot"><span class="left">远天排序台 · 数据来自收件箱</span><span class="next">地址以纸单为准</span></div>
</div></div></body></html>"#,
        css = css,
        theme = theme.class(),
        stamp = esc(&stamp()),
        counts = esc(&counts),
        range = esc(&range),
        body = body,
    )
}

/// 一批新单排成一张图。`orders` 的顺序就是收件箱里的顺序。
pub fn new_orders_html(orders: &[OrderView], theme: Theme) -> String {
    orders_html(orders, theme)
}

#[cfg(test)]
mod tests {
    use super::{Card, OrderView, Theme, html, new_orders_html, parse_sequence};

    const SAMPLE: &str = r#"{
        "title": "排序统计", "label": "白班", "view": "白班", "window": "07:00–19:00",
        "date": "01-01", "weekday": "周四", "start": 0, "through": 28800, "now": 29800,
        "lag": 1000, "docs": 4, "sequences": 4, "quantities": "68 EA",
        "headline": "4 单 · 4 序 · 68 EA", "locations": ["1P06", "1P07"],
        "material_count": 3, "board_count": 4, "sog": 4, "soo": 0, "mixed": 1,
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
            {"name":"右前雾灯装饰罩总成","count":2,"docs":4,"quantity_text":"40 EA","items":[
                {"key":"9493J16","side":"右","quantity_text":"28 EA","docs":4,"seq_text":"1/2",
                 "boards":["06840","08144"],"location_text":"1P06","notes":[]},
                {"key":"9495J16","side":"右","quantity_text":"12 EA","docs":4,"seq_text":"3-7",
                 "boards":["09921"],"location_text":"1P07","notes":["数量待补"]}
            ]}
        ],
        "total_items": 3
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
        assert!(page.contains("地址 1-37"));
        assert!(page.contains("原版纸单随附"));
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
        assert!(page.contains("车号 084593–084613、005331"));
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
        let delivery = OrderView {
            kind: "delivery".into(),
            supplier: "物产".into(),
            part: "6608181454BD7".into(),
            board: "RLN261208607188".into(),
            created: 1_796_752_000,
            pdf_count: 1,
            sequences: vec![
                "看板件配送单｜物产 · 需发货\n配送编号 D1 · 看板 RLN261208607188\n\n物料 6608181454BD7｜574452\n物料 6608181454SE9｜2\n批次 260727 · 原库位 Y01-01-01 → 目标库位 FR12\n出单 12-08".into(),
            ],
            ..Default::default()
        };
        let page = new_orders_html(&[view, delivery], Theme::Light);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".work");
        tokio::fs::create_dir_all(&dir).await.expect("建目录");
        tokio::fs::write(dir.join("orders.html"), &page)
            .await
            .expect("写 HTML");
        let bytes = super::capture(&page, 2.0).await.expect("出图");
        tokio::fs::write(dir.join("orders.jpg"), bytes)
            .await
            .expect("写图");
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
            let bytes = super::capture(&page, 2.0).await.expect("出图");
            tokio::fs::write(dir.join(format!("{name}.jpg")), bytes)
                .await
                .expect("写图");
        }
    }
}
