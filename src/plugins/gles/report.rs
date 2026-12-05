//! 生产日从上海时间 07:00 起；单据按创建时刻分班，序号按自然日、供应商和部位推算。
use super::{
    store,
    warehouse::{Head, Line, clock},
};
use anyhow::Result;
use sea_orm::ConnectionTrait;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub fn cycle(t: i64) -> i64 {
    (t + 3600).div_euclid(86400) * 86400 - 3600
}
fn category(h: &Head) -> (&str, usize) {
    let p = &h.part;
    if p.contains("门下装饰板") {
        ("门下装饰板", 4)
    } else if p.contains("后轮眉后段") {
        ("后轮眉后段", 2)
    } else if p.contains("后段轮眉") || p.contains("后轮眉前段") {
        ("后轮眉前段", 2)
    } else if p.contains("前轮眉") {
        ("前轮眉前段", 2)
    } else if p.contains("雾灯") {
        ("雾灯", 1)
    } else {
        (if p.is_empty() { "待归类" } else { p }, 1)
    }
}
#[derive(Default, Serialize)]
pub struct Stats {
    pub docs: usize,
    pub sog: usize,
    pub soo: usize,
    pub lines: usize,
    pub missing: usize,
    pub units: BTreeMap<String, f64>,
    pub suppliers: BTreeMap<String, usize>,
    pub sequences: usize,
    #[serde(skip)]
    seq: BTreeSet<String>,
}
impl Stats {
    fn count(&mut self, h: &Head, lines: Option<&[Line]>, seqs: &[(String, String)]) {
        self.docs += 1;
        if h.kind == "SOO" {
            self.soo += 1
        } else {
            self.sog += 1
        };
        for (s, k) in seqs {
            *self.suppliers.entry(s.clone()).or_default() += 1;
            self.seq.insert(k.clone());
        }
        self.sequences = self.seq.len();
        if let Some(lines) = lines.filter(|l| !l.is_empty()) {
            self.lines += lines.len();
            for l in lines {
                if let Ok(q) = l.qty.parse::<f64>()
                    && q.is_finite()
                    && !l.unit.is_empty()
                {
                    *self.units.entry(l.unit.clone()).or_default() += q;
                }
            }
        } else {
            self.missing += 1;
        }
    }
    fn text(&self) -> String {
        let suppliers = self
            .suppliers
            .iter()
            .map(|(s, n)| format!("{s} {n}"))
            .collect::<Vec<_>>()
            .join(" · ");
        let qty = self
            .units
            .iter()
            .map(|(u, n)| format!("{n} {u}"))
            .collect::<Vec<_>>()
            .join("、");
        format!(
            "{} 单 · {} 序（推算）\nSOG {} / SOO {}\n{}\n已取 {} 行 · 需求量 {}{}",
            self.docs,
            self.sequences,
            self.sog,
            self.soo,
            suppliers,
            self.lines,
            if qty.is_empty() { "未提供" } else { &qty },
            if self.missing > 0 {
                format!(" · {} 单明细待齐", self.missing)
            } else {
                String::new()
            }
        )
    }
}
#[derive(Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub head: Head,
    pub shift: usize,
    pub labels: Vec<String>,
    pub rows: Option<usize>,
}
#[derive(Serialize)]
pub struct Report {
    pub start: i64,
    pub now: i64,
    pub through: Option<i64>,
    pub day: Stats,
    pub night: Stats,
    pub total: Stats,
    pub orders: Vec<Item>,
}
impl Report {
    pub fn text(&self, view: &str) -> String {
        if self.through.is_none() {
            return "尚未成功采集仓库，暂不能判断单量。".into();
        }
        let current = if self.now < self.start + 43200 {
            "白班"
        } else {
            "夜班"
        };
        let view = if view == "本班" { current } else { view };
        let mut s = format!("排序统计｜{} 生产日\n", clock(self.start, "%m-%d"));
        if view != "夜班" {
            s += &format!("\n白班 07:00—19:00\n{}\n", self.day.text());
        }
        if view != "白班" {
            s += &if self.now < self.start + 43200 {
                "\n夜班 19:00—次日07:00 · 未开始\n".into()
            } else {
                format!("\n夜班 19:00—次日07:00\n{}\n", self.night.text())
            };
        }
        if view == "周期" {
            s += &format!("\n周期汇总｜{}\n", self.total.text());
        }
        s += &format!(
            "\n按出单时间；共单在总计中只计一次。\n最近采集：{}",
            self.through
                .map(|t| clock(t, "%m-%d %T"))
                .unwrap_or_else(|| "尚未成功，不代表零单".into())
        );
        if self.through.is_some_and(|t| self.now - t > 60) {
            s.push_str("（采集滞后，以此时刻的快照为准）");
        }
        s
    }
}
pub async fn snapshot(at: i64) -> Result<Report> {
    let start = cycle(at);
    let db = store::db().await?;
    let rows = db
        .query_all_raw(store::sql(
            "SELECT head,board FROM orders WHERE created>=? AND created<? ORDER BY created,id",
            vec![(start - 7 * 3600).into(), (start + 86400).into()],
        ))
        .await?;
    let mut r = Report {
        start,
        now: chrono::Utc::now().timestamp(),
        through: store::mark("through").await?,
        day: Stats::default(),
        night: Stats::default(),
        total: Stats::default(),
        orders: Vec::new(),
    };
    let mut counts = BTreeMap::new();
    for row in rows {
        let h = store::read_head(&row)?;
        let lines = store::read_board(&row)?;
        let (part, size) = category(&h);
        let mut seqs = Vec::new();
        let mut labels = Vec::new();
        for supplier in &h.suppliers {
            let key = format!("{}/{supplier}/{part}", clock(h.created, "%F"));
            let n = counts.entry(key.clone()).or_insert(0usize);
            let seq = *n / size + 1;
            *n += 1;
            seqs.push((supplier.clone(), format!("{key}/{seq}")));
            labels.push(format!("{supplier} · {part} · 第 {seq} 序"));
        }
        if h.created < start {
            continue;
        }
        let shift = usize::from(h.created >= start + 43200);
        let stats = if shift == 0 { &mut r.day } else { &mut r.night };
        stats.count(&h, lines.as_deref(), &seqs);
        r.total.count(&h, lines.as_deref(), &seqs);
        r.orders.push(Item {
            head: h,
            shift,
            labels,
            rows: lines.map(|l| l.len()),
        });
    }
    r.orders.reverse();
    Ok(r)
}
pub fn sheet(h: &Head, lines: Option<&[Line]>) -> Vec<String> {
    let heading = format!(
        "{}｜{} · {}\n{}  {}\n出库单 {}\n看板 {}{}",
        h.suppliers.iter().cloned().collect::<Vec<_>>().join(" / "),
        h.kind,
        clock(h.created, "%H:%M"),
        h.part,
        clock(h.created, "%m-%d"),
        h.outbound,
        h.board,
        if h.demand.is_empty() {
            String::new()
        } else {
            format!("\n需求时间 {}", h.demand)
        }
    );
    let Some(lines) = lines.filter(|l| !l.is_empty()) else {
        return vec![format!("新排序单｜{heading}\n看板明细待同步")];
    };
    let mut chunks = vec![format!(
        "新排序单｜{heading}\n\n看板详情 · {} 行",
        lines.len()
    )];
    for l in lines {
        let mut text = format!(
            "\n\n{}　{} × {} {}\n{} · {}",
            l.pos, l.name, l.qty, l.unit, l.code, l.supplier
        );
        for (tag, v) in [
            ("CSN", &l.csn),
            ("生产序", &l.seq),
            ("需求仓", &l.demand_group),
            ("需求位", &l.location),
            ("外部单", &l.ext_order),
        ] {
            if !v.is_empty() {
                text += &format!(" · {tag} {v}");
            }
        }
        if chunks.last().unwrap().len() + text.len() > 3400 {
            chunks.push(format!("看板 {} · 续", h.board));
        }
        chunks.last_mut().unwrap().push_str(&text);
    }
    chunks
}
