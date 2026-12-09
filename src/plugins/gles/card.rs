//! 排序统计卡片图：站点给出结构化数字，这里只负责排版与出图。
//!
//! 群里的「排序统计」原来是一条长文字：字号一样、层级一样，一屏只能扫见
//! 「4 单 · 4 序 · 68 EA」，料车地址还在scroll屏下面。现在把同一份数字排成一张图：
//!
//! ```text
//! 页眉   ● 远天排序台  SORT CONSOLE            出图 18:42
//! 标题   排序统计   [夜班]
//! 副题   12-08 周一 · 19:00–次日 07:00
//! 读数   12 单   5 序   11 看板          ← 三个格子，扫一眼就有总量
//! 事实   件数 84 EA      物料 23 种       ← 两列，标题左、数字右
//!        需求位 3 · 1P06 类型 SOG 9 · SOO 3
//! 提示   ⚠ 2 单明细待齐 · 1 序方向待核
//! 分组   ▍雾灯   6 种 · 4 单 · 84 EA
//!        9493J16 右        28 EA
//!        4 单 · 序 1-2 · 1P06 · 看板 06840 08144
//! ```
//!
//! 三条约定：
//!
//! - **一屏之内**。版心 608 CSS px、根字号 20px，与资讯卡同一套令牌与字阶；
//!   群里缩略图里正文仍有 10dp 左右，标题与数字先被看见。
//! - **只画能扫的东西**。分组按部位归并（站点已排好序），组头给「几种 · 几单 · 几件」，
//!   行里是零件号 + 数量 + 一行元信息（单数、序、库位、看板）。看板号省掉公共前缀，
//!   一列短号才排得下、认得出。
//! - **不编数字**。图上每个字都来自 `/api/summary` 的 `card` 投影，与文字版同源；
//!   超出上限（组数、行数）就少画几行，并在页脚说明「另有 N 种」，全文仍可发文字。
//!
//! 色板跟着站点走：石墨中性表面 + 冷灰蓝强调（`scheme-sort`，见 `res/cards/tokens.css`），
//! 群里的图与手机上的排序台看起来是同一个产品。

use crate::render::web::{DESIGN_SYSTEM, Shot, esc, shoot};
use anyhow::Result;
use chrono::DateTime;
use serde::Deserialize;

/// 卡片版心宽度（CSS 像素）。与资讯卡同宽：608 × `image_scale` 出图。
const WIDTH: u32 = 608;
/// 最多画几组、每组几行、整张图几行。再多就换成文字版，
/// 群里没人会把一张两千像素高的表从头看到尾。
const MAX_GROUPS: usize = 8;
const MAX_ITEMS: usize = 6;
const MAX_ROWS: usize = 34;
/// 一行里最多列几个看板号，其余折成「+N」。
const MAX_BOARDS: usize = 4;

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

use chrono::Timelike;

/// 北京时间的一小段格式化。
fn clock(ts: i64, fmt: &str) -> String {
    DateTime::from_timestamp(ts, 0)
        .map(|at| at.with_timezone(&crate::clock::beijing()).format(fmt).to_string())
        .unwrap_or_default()
}

/// 出图时刻（北京时间）。
fn stamp() -> String {
    crate::clock::beijing_now().format("%m-%d %H:%M").to_string()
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

/// 一张卡片图。
pub async fn capture(html: &str, scale: f64) -> Result<Vec<u8>> {
    let b64 = shoot(
        Shot::new(html, WIDTH)
            .scale(scale)
            .jpeg(93)
            .max_height(13_000.0),
    )
    .await?;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    Ok(STANDARD.decode(b64)?)
}

/// 版式。令牌与组件基元来自 `res/cards/m3e.css`（[`DESIGN_SYSTEM`]），
/// 这里只写这张卡自己的位置与节奏，不写色值字面量。
const CSS: &str = r#"
body{width:608px}
.shot{padding:var(--md-space-5)}
.card{padding:var(--md-space-6)}
.card .md-eyebrow{margin-bottom:var(--md-space-4)}

/* —— 标题行：标题、当前班次 ——
   班次是这张图的口径，跟标题同一行，读者不会把白班的数字当成周期。 */
.head{display:flex;align-items:center;gap:var(--md-space-3);flex-wrap:wrap}
.head h1{margin:0;font-size:var(--md-type-headline-large-size);line-height:1.12;
  font-weight:700;letter-spacing:-.01em;color:var(--md-sys-color-on-surface)}
.scope{margin-left:auto;display:inline-flex;align-items:center;padding:3px 12px;
  border-radius:var(--md-shape-full);background:var(--md-sys-color-primary);
  color:var(--md-sys-color-on-primary);font-size:var(--md-type-label-large-size);
  line-height:1.5;font-weight:700;letter-spacing:.04em;white-space:nowrap}
.sub{margin-top:7px;font-size:var(--md-type-title-small-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);font-variant-numeric:tabular-nums}
.rule{margin:var(--md-space-4) 0 0}

/* —— 三个读数格 ——
   总量只有三个数，用格子把它们从一排字里拎出来；再多的数都放不下，
   也不该抢这三格的注意力。 */
.tiles{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));
  gap:var(--md-space-3);margin-top:var(--md-space-4)}
.tile{padding:9px 12px 10px;border-radius:var(--md-shape-m);
  background:var(--md-sys-color-primary-tint-strong);
  border:1px solid var(--md-sys-color-outline-variant)}
.tile b{display:block;font-size:34px;line-height:1.12;font-weight:800;letter-spacing:-.02em;
  color:var(--md-sys-color-primary);font-variant-numeric:tabular-nums}
.tile span{display:block;margin-top:1px;font-size:var(--md-type-label-medium-size);
  line-height:1.4;color:var(--md-sys-color-on-surface-variant)}

/* —— 事实清单 ——
   两列、标签左数字右：左列读标题、右列读值，两列各自成线，扫一列就能找数。
   每条一格浅底（M3E 的 tonal 分层），不用横线——横线在格子数不成双时会对不齐。 */
.facts{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));
  gap:6px;margin-top:var(--md-space-4)}
.fact{display:flex;align-items:baseline;justify-content:space-between;gap:var(--md-space-3);
  min-width:0;padding:5px 11px;border-radius:var(--md-shape-s);
  background:var(--md-sys-color-surface-container)}
.fact span{flex:none;font-size:var(--md-type-label-medium-size);line-height:1.4;
  letter-spacing:.05em;color:var(--md-sys-color-on-surface-variant)}
.fact b{min-width:0;font-size:var(--md-type-body-medium-size);line-height:1.35;font-weight:700;
  color:var(--md-sys-color-on-surface);text-align:right;overflow:hidden;
  text-overflow:ellipsis;white-space:nowrap;font-variant-numeric:tabular-nums}

/* —— 供应商 ——
   一排芯片，按单量从多到少；名字本身比「N 家供应商」有用。 */
.chips{display:flex;flex-wrap:wrap;gap:6px;margin-top:var(--md-space-3)}
.chip{padding:2px 10px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-secondary-container);
  color:var(--md-sys-color-on-secondary-container);
  font-size:var(--md-type-label-medium-size);line-height:1.55;font-weight:600;
  white-space:nowrap;font-variant-numeric:tabular-nums}

/* —— 待核提示 ——
   唯一允许用警示色的地方：这是「要不要现在去核对」的开关，不是装饰。
   底色只用一成警示色——满了会压住下面的分组，而这一条通常只是「几单待齐」。 */
.notes{margin-top:var(--md-space-3);padding:8px 13px;border-radius:var(--md-shape-s);
  background:color-mix(in srgb, var(--md-sys-color-warning) 14%, transparent);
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
  line-height:1.45;font-weight:800;color:var(--md-sys-color-on-surface)}
.gname::before{content:"";flex:none;width:4px;height:15px;border-radius:2px;
  background:var(--md-sys-color-primary)}
.gmeta{margin-left:auto;font-size:var(--md-type-label-medium-size);line-height:1.5;
  color:var(--md-sys-color-on-surface-variant);white-space:nowrap;
  font-variant-numeric:tabular-nums}
.row{display:grid;grid-template-columns:minmax(0,1fr) auto;gap:0 var(--md-space-4);
  padding:6px 0 7px;border-bottom:1px solid var(--md-sys-color-outline-variant)}
.row:last-child{border-bottom:0}
.who{display:flex;align-items:baseline;gap:7px;min-width:0}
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
.meta{grid-column:1/-1;margin-top:1px;font-size:var(--md-type-label-small-size);
  line-height:1.55;color:var(--md-sys-color-on-surface-variant);
  font-variant-numeric:tabular-nums}
.meta em{font-style:normal;font-weight:700;color:var(--md-sys-color-warning)}
.meta b{font-weight:700;color:var(--md-sys-color-on-surface-variant)}
.dot{margin:0 5px;color:var(--md-sys-color-outline)}

/* —— 收尾 —— */
.more{margin-top:var(--md-space-4);padding:8px 12px;border-radius:var(--md-shape-m);
  border:1px dashed var(--md-sys-color-outline-variant);
  font-size:var(--md-type-label-medium-size);line-height:1.6;
  color:var(--md-sys-color-on-surface-variant)}
.foot{margin-top:var(--md-space-5);padding-top:var(--md-space-4);
  border-top:1px solid var(--md-sys-color-outline-variant);
  display:flex;align-items:center;justify-content:space-between;gap:var(--md-space-4);
  font-size:var(--md-type-label-medium-size);line-height:1.55;
  color:var(--md-sys-color-on-surface-faint)}
.foot .next{color:var(--md-sys-color-primary);font-weight:700}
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
    let mut bits = Vec::new();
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
        .iter()
        .map(|bit| esc(bit))
        .collect::<Vec<_>>()
        .join(r#"<span class="dot">·</span>"#);
    for note in &item.notes {
        // 待核（待补、待齐、缺…）才用警示色；「另含某某第几序」只是说明，
        // 同一种颜色出现在两种意思上，警告就不警告了。
        let tag = if is_alert(note) { "em" } else { "b" };
        out.push_str(&format!(
            r#"<span class="dot">·</span><{tag}>{}</{tag}>"#,
            esc(note)
        ));
    }
    out
}

/// 分组区块；返回 (HTML, 少画了几种物料)。
fn groups_html(card: &Card) -> (String, usize) {
    let mut out = String::from(r#"<div class="groups">"#);
    let mut rows = 0usize;
    let mut drawn = 0usize;
    // 一张图只画得下几组，先画最忙的那几组（单多的在前）：
    // 按部位顺序从第一组画起，周期视图里排在后面的雾灯就整片落下了。
    let mut order: Vec<usize> = (0..card.groups.len()).collect();
    order.sort_by(|a, b| card.groups[*b].docs.cmp(&card.groups[*a].docs).then(a.cmp(b)));
    for index in order.into_iter().take(MAX_GROUPS) {
        let group = &card.groups[index];
        let mut body = String::new();
        for (in_group, item) in group.items.iter().enumerate() {
            if rows >= MAX_ROWS || in_group >= MAX_ITEMS {
                break;
            }
            rows += 1;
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
        out.push_str(&format!(
            r#"<div class="group"><div class="ghead"><span class="gname">{}</span><span class="gmeta">{}</span></div>{body}</div>"#,
            esc(&group.name),
            esc(&meta.join(" · ")),
        ));
    }
    out.push_str("</div>");
    (out, card.total_items.max(0) as usize - drawn)
}

/// 把卡片状态排成整页 HTML。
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

    let mut facts = String::new();
    if !card.quantities.is_empty() {
        facts.push_str(&fact("件数", &card.quantities));
    }
    facts.push_str(&fact("物料", &format!("{} 种", card.material_count)));
    // 库位只在两位以内点名：格子只有一行，写不下就会被省略号吃掉；
    // 每个物料自己的库位在下面每行的元信息里都写着，这里只需要给个数。
    let places = match card.locations.as_slice() {
        [] => "待补".to_string(),
        [one] => format!("1 位 · {one}"),
        [one, two] => format!("2 位 · {one}、{two}"),
        all => format!("{} 位", all.len()),
    };
    facts.push_str(&fact("需求位", &places));
    facts.push_str(&fact(
        "类型",
        &format!("SOG {} · SOO {}", card.sog, card.soo),
    ));
    facts.push_str(&fact("看板", &format!("{} 张", card.board_count)));
    if card.mixed > 0 {
        facts.push_str(&fact("共板", &format!("{} 单", card.mixed)));
    }
    if let Some(shifts) = card.shifts {
        facts.push_str(&fact(
            "班次",
            &format!("白班 {} · 夜班 {}", shifts.day, shifts.night),
        ));
    }
    if let Some(deliveries) = card.deliveries {
        let waiting = if deliveries.waiting > 0 {
            format!("{} 张 · 待发 {}", deliveries.total, deliveries.waiting)
        } else {
            format!("{} 张 · 已发齐", deliveries.total)
        };
        facts.push_str(&fact("配送单", &waiting));
    }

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

    let foot_left = if card.prefix.is_empty() {
        format!("远天排序台 · 采集 {}", clock(card.through, "%H:%M"))
    } else {
        format!("看板号省略前缀 {} · 采集 {}", esc(&card.prefix), clock(card.through, "%H:%M"))
    };

    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><style>{css}</style></head>
<body class="scheme-sort md-text{theme}"><div class="shot"><div class="card md-card">
<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>远天排序台<span class="md-kicker-en">SORT CONSOLE</span></div><span class="md-stamp">{stamp_text}</span></div>
<div class="head"><h1>{title}</h1><span class="scope">{label}</span></div>
<div class="sub">{sub}</div>
<hr class="rule md-rule">
<div class="tiles"><div class="tile"><b>{docs}</b><span>排序单</span></div><div class="tile"><b>{sequences}</b><span>序</span></div><div class="tile"><b>{boards}</b><span>看板</span></div></div>
<div class="facts">{facts}</div>
{chips}
{notes}
{groups}
{more}
<div class="foot"><span>{foot_left}</span><span class="next">「排序统计 全文」取文字版</span></div>
</div></div></body></html>"#,
        css = css,
        theme = theme.class(),
        stamp_text = esc(&stamp_text),
        title = esc(title),
        label = esc(&card.label),
        sub = esc(&sub),
        docs = card.docs,
        sequences = card.sequences,
        boards = card.board_count,
        facts = facts,
        chips = chips,
        notes = notes,
        groups = groups,
        more = more,
        foot_left = foot_left,
    )
}

#[cfg(test)]
mod tests {
    use super::{Card, Theme, html};

    const SAMPLE: &str = r#"{
        "title": "排序统计", "label": "白班", "view": "白班", "window": "07:00–19:00",
        "date": "01-01", "weekday": "周四", "start": 0, "through": 28800, "now": 29800,
        "lag": 1000, "docs": 4, "sequences": 4, "quantities": "68 EA",
        "headline": "4 单 · 4 序 · 68 EA", "locations": ["1P06", "1P07"],
        "material_count": 3, "board_count": 4, "sog": 4, "soo": 0, "mixed": 1,
        "suppliers": [{"name":"美辰","docs":2},{"name":"物产","docs":1}],
        "shifts": null,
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
        assert!(page.contains("看板 06840 08144 09921 10017"));
        assert!(page.contains("+1"), "多看板要折成 +N");
        assert!(page.contains("<em>缺方向 右前</em>"));
        assert!(page.contains("RLN2612086"));
        assert!(page.contains("scheme-sort"));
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
