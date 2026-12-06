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

/// 把源站的长部位名收成「右前 / 左前 / 右后 / 左后」，只用于分组头的方向标签。
fn direction(part: &str) -> String {
    let p = part.strip_prefix("1P04-PX-").unwrap_or(part);
    let p = p.strip_suffix("-Y01").unwrap_or(p);
    for d in ["右前", "左前", "右后", "左后"] {
        if p.contains(d) {
            return d.into();
        }
    }
    let side = if p.starts_with('L') || p.contains('左') {
        "左"
    } else if p.starts_with('R') || p.contains('右') {
        "右"
    } else {
        ""
    };
    let axis = if p.contains('后') {
        "后"
    } else if p.contains('前') {
        "前"
    } else {
        ""
    };
    if side.is_empty() || axis.is_empty() {
        String::new()
    } else {
        format!("{side}{axis}")
    }
}

/// 物产、乔路铭会为同一块看板各出一张 SOG / SOO 单；看板号相同就是同一单。
const SHARED_BOARD: [&str; 2] = ["物产", "乔路铭"];

/// 统计、列表与提醒共同的去重键：这两家供应商按看板号合并，其余按单号。
pub fn dedup_key(h: &Head) -> String {
    if !h.board.is_empty()
        && h
            .suppliers
            .iter()
            .any(|s| SHARED_BOARD.contains(&s.as_str()))
    {
        format!("board:{}", h.board)
    } else {
        format!("id:{}", h.id)
    }
}

/// 一组同看板的单据。明细取最完整的那一张，计数只算一次。
pub struct Group {
    pub head: Head,
    pub lines: Option<Vec<Line>>,
    pub kinds: BTreeSet<String>,
    pub outbounds: BTreeSet<String>,
    pub sources: usize,
    pub members: Vec<String>,
}
impl Group {
    fn merge(&mut self, mut h: Head, lines: Option<Vec<Line>>) {
        self.members.push(h.id.clone());
        self.sources += 1;
        self.head.suppliers.append(&mut h.suppliers);
        if !h.kind.is_empty() {
            self.kinds.insert(h.kind.clone());
        }
        if !h.outbound.is_empty() {
            self.outbounds.insert(h.outbound.clone());
        }
        self.head.created = self.head.created.min(h.created);
        if self.head.part.is_empty() {
            self.head.part = h.part.clone();
        }
        if self.head.demand.is_empty() {
            self.head.demand = h.demand.clone();
        }
        if self.head.board.is_empty() {
            self.head.board = h.board.clone();
        }
        if self.head.status.is_empty() {
            self.head.status = h.status.clone();
        }
        let adopt = match (&self.lines, &lines) {
            (None, Some(new)) => !new.is_empty(),
            (Some(old), Some(new)) => new.len() > old.len(),
            _ => false,
        };
        if adopt {
            self.head.id = h.id;
            self.head.outbound = h.outbound;
            self.lines = lines;
        }
    }

    /// 微信与界面共用的类型标签；同板 SOG + SOO 显示成「SOG / SOO」。
    pub fn kind_label(&self) -> String {
        if self.kinds.is_empty() {
            self.head.kind.clone()
        } else {
            self.kinds.iter().cloned().collect::<Vec<_>>().join(" / ")
        }
    }
}

/// 按看板号（仅物产 / 乔路铭）或单号分组，保留首次出现的先后顺序。
pub fn group(rows: Vec<(Head, Option<Vec<Line>>)>) -> Vec<Group> {
    let mut groups = Vec::<Group>::new();
    let mut index = BTreeMap::<String, usize>::new();
    for (h, lines) in rows {
        let key = dedup_key(&h);
        if let Some(&i) = index.get(&key) {
            groups[i].merge(h, lines);
            continue;
        }
        let mut kinds = BTreeSet::new();
        if !h.kind.is_empty() {
            kinds.insert(h.kind.clone());
        }
        let mut outbounds = BTreeSet::new();
        if !h.outbound.is_empty() {
            outbounds.insert(h.outbound.clone());
        }
        index.insert(key, groups.len());
        groups.push(Group {
            members: vec![h.id.clone()],
            head: h,
            lines,
            kinds,
            outbounds,
            sources: 1,
        });
    }
    groups
}

/// 一张单在某家供应商、某个部位下的推算序。
///
/// `key` 是「自然日 / 供应商 / 部位 / 序」的稳定字符串。共板单会同时拿到
/// 物产与乔路铭的两个序；列表只把它落在第一个作主分组，其余写进 `other_seqs`。
#[derive(Clone, Serialize)]
pub struct SeqRef {
    pub supplier: String,
    pub seq: usize,
    #[serde(skip)]
    key: String,
}

/// 一个「部位 + 主供应商 + 推算序」分组。界面与微信都读这一份，不再各算一次。
#[derive(Default, Serialize)]
pub struct PartGroup {
    pub id: String,
    pub date: String,
    pub part: String,
    pub supplier: String,
    pub seq: usize,
    pub docs: usize,
    pub sog: usize,
    pub soo: usize,
    pub mixed: usize,
    pub lines: usize,
    pub missing: usize,
    pub units: BTreeMap<String, f64>,
    /// 本组涉及的供应商及单数；共板单在相关供应商分别列入，但组本身只出现一次。
    pub suppliers: BTreeMap<String, usize>,
    /// 同一张板在其它供应商下的序，只作组头标注，不另成组、不再计数。
    pub other_seqs: Vec<SeqRef>,
    pub first: i64,
    pub last: i64,
    pub boards: Vec<String>,
    pub directions: Vec<String>,
    pub order_ids: Vec<String>,
}

impl PartGroup {
    fn add_other(&mut self, seq: &SeqRef) {
        if !self
            .other_seqs
            .iter()
            .any(|s| s.supplier == seq.supplier && s.seq == seq.seq)
        {
            self.other_seqs.push(seq.clone());
        }
    }
}

fn kinds_of(h: &Head, kinds: &BTreeSet<String>) -> (bool, bool) {
    let (mut sog, soo) = if kinds.is_empty() {
        (h.kind != "SOO", h.kind == "SOO")
    } else {
        (kinds.contains("SOG"), kinds.contains("SOO"))
    };
    // 源站若给了没见过的类型，仍然算一张 SOG，别让 docs 与 SOG / SOO 对不上。
    if !sog && !soo {
        sog = true;
    }
    (sog, soo)
}

#[derive(Default, Serialize)]
pub struct Stats {
    pub docs: usize,
    pub sog: usize,
    pub soo: usize,
    /// 同一看板同时有 SOG / SOO 的单数；docs = sog + soo - mixed。
    pub mixed: usize,
    pub lines: usize,
    pub missing: usize,
    pub units: BTreeMap<String, f64>,
    pub suppliers: BTreeMap<String, usize>,
    pub sequences: usize,
    pub groups: Vec<PartGroup>,
    #[serde(skip)]
    seq: BTreeSet<String>,
    #[serde(skip)]
    group_index: BTreeMap<String, usize>,
}
impl Stats {
    #[allow(clippy::too_many_arguments)]
    fn count(
        &mut self,
        h: &Head,
        kinds: &BTreeSet<String>,
        lines: Option<&[Line]>,
        date: &str,
        part: &str,
        seqs: &[SeqRef],
        primary: &SeqRef,
        direction: &str,
    ) {
        self.docs += 1;
        let (sog, soo) = kinds_of(h, kinds);
        if sog {
            self.sog += 1;
        }
        if soo {
            self.soo += 1;
        }
        if sog && soo {
            self.mixed += 1;
        }
        for seq in seqs {
            *self.suppliers.entry(seq.supplier.clone()).or_default() += 1;
        }
        self.seq.insert(primary.key.clone());
        self.sequences = self.seq.len();

        let index = if let Some(&index) = self.group_index.get(&primary.key) {
            index
        } else {
            let index = self.groups.len();
            self.group_index.insert(primary.key.clone(), index);
            self.groups.push(PartGroup {
                id: primary.key.clone(),
                date: date.into(),
                part: part.into(),
                supplier: primary.supplier.clone(),
                seq: primary.seq,
                first: h.created,
                last: h.created,
                ..Default::default()
            });
            index
        };
        let group = &mut self.groups[index];
        group.docs += 1;
        if sog {
            group.sog += 1;
        }
        if soo {
            group.soo += 1;
        }
        if sog && soo {
            group.mixed += 1;
        }
        group.first = group.first.min(h.created);
        group.last = group.last.max(h.created);
        for seq in seqs.iter().skip(1) {
            group.add_other(seq);
        }
        for supplier in &h.suppliers {
            *group.suppliers.entry(supplier.clone()).or_default() += 1;
        }
        if !h.board.is_empty() && !group.boards.contains(&h.board) {
            group.boards.push(h.board.clone());
        }
        if !direction.is_empty() && !group.directions.iter().any(|d| d == direction) {
            group.directions.push(direction.into());
        }
        if !group.order_ids.contains(&h.id) {
            group.order_ids.push(h.id.clone());
        }

        if let Some(lines) = lines.filter(|l| !l.is_empty()) {
            self.lines += lines.len();
            group.lines += lines.len();
            for l in lines {
                if let Ok(q) = l.qty.parse::<f64>()
                    && q.is_finite()
                    && !l.unit.is_empty()
                {
                    *self.units.entry(l.unit.clone()).or_default() += q;
                    *group.units.entry(l.unit.clone()).or_default() += q;
                }
            }
        } else {
            self.missing += 1;
            group.missing += 1;
        }
    }

    /// 分组按「本组第一单」倒序，已有组不会因为后来补进新单而换位；
    /// 同一时刻到达的方向则按序、部位、供应商稳定排开。
    fn finish(&mut self) {
        self.groups.sort_by(|a, b| {
            b.first
                .cmp(&a.first)
                .then_with(|| b.seq.cmp(&a.seq))
                .then_with(|| a.part.cmp(&b.part))
                .then_with(|| a.supplier.cmp(&b.supplier))
        });
    }

    fn groups_text(&self) -> String {
        let mut buckets = BTreeMap::<(&str, &str), Vec<&PartGroup>>::new();
        for group in &self.groups {
            buckets
                .entry((group.part.as_str(), group.supplier.as_str()))
                .or_default()
                .push(group);
        }
        let mut lines = Vec::new();
        for ((part, supplier), groups) in buckets {
            let mut groups = groups;
            groups.sort_by_key(|g| g.seq);
            let tokens = groups
                .iter()
                .map(|g| {
                    let mut token = format!("{} 序 {} 单", g.seq, g.docs);
                    if g.mixed > 0 {
                        token += &format!("（共板 {}）", g.mixed);
                    }
                    if g.missing > 0 {
                        token += &format!("（{} 单待齐）", g.missing);
                    }
                    token
                })
                .collect::<Vec<_>>()
                .join("、");
            let others = groups
                .iter()
                .flat_map(|g| g.other_seqs.iter())
                .map(|s| (s.supplier.as_str(), s.seq))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|(supplier, seq)| format!("{supplier} {seq} 序"))
                .collect::<Vec<_>>()
                .join("、");
            lines.push(format!(
                "{supplier} · {part}：{tokens}{}",
                if others.is_empty() {
                    String::new()
                } else {
                    format!("；另含 {others}")
                }
            ));
        }
        lines.join("\n")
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
        let groups = self.groups_text();
        let mut text = format!(
            "{} 单 · {} 序（推算）\nSOG {} / SOO {}{}\n供应商 {}\n",
            self.docs,
            self.sequences,
            self.sog,
            self.soo,
            if self.mixed > 0 {
                format!("（{} 单同板 SOG+SOO）", self.mixed)
            } else {
                String::new()
            },
            if suppliers.is_empty() {
                "暂无"
            } else {
                &suppliers
            },
        );
        if !groups.is_empty() {
            text += &format!("按部位 · 序\n{groups}\n");
        }
        text += &format!(
            "已取 {} 行 · 需求量 {}{}",
            self.lines,
            if qty.is_empty() { "未提供" } else { &qty },
            if self.missing > 0 {
                format!(" · {} 单明细待齐", self.missing)
            } else {
                String::new()
            }
        );
        text
    }
}
#[derive(Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub head: Head,
    pub shift: usize,
    pub labels: Vec<String>,
    pub rows: Option<usize>,
    /// 同一张看板上的单据类型集合，界面按枚展示。
    pub kinds: Vec<String>,
    pub outbounds: Vec<String>,
    /// 合并了几张源单；1 表示没有共板。
    pub sources: usize,
    /// 列表与统计共用的分组键（自然日 / 主供应商 / 部位 / 序）。
    pub group: String,
    pub part_group: String,
    pub seq: usize,
    pub primary_supplier: String,
    /// 同一张共板单的其它供应商序，只作标注。
    pub seq_refs: Vec<SeqRef>,
    pub direction: String,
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
            "\n按出单时间；同看板号只计一次，共单在相关供应商分别列入。\n最近采集：{}",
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

/// 给一张合并后的单推算各供应商的序，并返回部位、方向与主序。
fn sequences(
    h: &Head,
    counts: &mut BTreeMap<String, usize>,
) -> (String, String, Vec<SeqRef>) {
    let (part, size) = category(h);
    let date = clock(h.created, "%F");
    let direction = direction(&h.part);
    let mut seqs = Vec::new();
    for supplier in &h.suppliers {
        let prefix = format!("{date}/{supplier}/{part}");
        let n = counts.entry(prefix.clone()).or_insert(0usize);
        let seq = *n / size + 1;
        *n += 1;
        seqs.push(SeqRef {
            supplier: supplier.clone(),
            seq,
            key: format!("{prefix}/{seq}"),
        });
    }
    (part.into(), direction, seqs)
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
    let mut raw = Vec::with_capacity(rows.len());
    for row in rows {
        raw.push((store::read_head(&row)?, store::read_board(&row)?));
    }
    let mut counts = BTreeMap::new();
    for group in group(raw) {
        let Group {
            mut head,
            lines,
            kinds,
            outbounds,
            sources,
            ..
        } = group;
        let date = clock(head.created, "%F");
        let (part, direction, seqs) = sequences(&head, &mut counts);
        let primary = seqs.first().cloned().unwrap_or_else(|| SeqRef {
            supplier: "未标记".into(),
            seq: 1,
            key: format!("{date}/未标记/{part}/1"),
        });
        let labels = if seqs.is_empty() {
            vec![format!("{} · {part} · 第 1 序", primary.supplier)]
        } else {
            seqs.iter()
                .map(|s| format!("{} · {part} · 第 {} 序", s.supplier, s.seq))
                .collect()
        };
        if head.created < start {
            continue;
        }
        let shift = usize::from(head.created >= start + 43200);
        let stats = if shift == 0 { &mut r.day } else { &mut r.night };
        stats.count(
            &head,
            &kinds,
            lines.as_deref(),
            &date,
            &part,
            &seqs,
            &primary,
            &direction,
        );
        r.total.count(
            &head,
            &kinds,
            lines.as_deref(),
            &date,
            &part,
            &seqs,
            &primary,
            &direction,
        );
        head.kind = if kinds.is_empty() {
            head.kind
        } else {
            kinds.iter().cloned().collect::<Vec<_>>().join(" / ")
        };
        r.orders.push(Item {
            head,
            shift,
            labels,
            rows: lines.as_ref().map(Vec::len),
            kinds: kinds.into_iter().collect(),
            outbounds: outbounds.into_iter().collect(),
            sources,
            group: primary.key.clone(),
            part_group: part,
            seq: primary.seq,
            primary_supplier: primary.supplier.clone(),
            seq_refs: seqs.iter().skip(1).cloned().collect(),
            direction,
        });
    }
    r.orders.reverse();
    r.day.finish();
    r.night.finish();
    r.total.finish();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn head(id: &str, part: &str, suppliers: &[&str], created: i64, board: &str) -> Head {
        Head {
            id: id.into(),
            outbound: format!("OUT-{id}"),
            board: board.into(),
            kind: "SOO".into(),
            part: part.into(),
            created,
            demand: String::new(),
            suppliers: suppliers.iter().map(|s| (*s).to_owned()).collect(),
            status: "2".into(),
        }
    }

    fn line(qty: &str, unit: &str) -> Line {
        Line {
            pos: "1".into(),
            code: "C".into(),
            name: "物料".into(),
            qty: qty.into(),
            unit: unit.into(),
            supplier: "物产".into(),
            csn: String::new(),
            seq: String::new(),
            location: String::new(),
            ext_order: String::new(),
            demand_group: String::new(),
        }
    }

    #[test]
    fn four_door_panels_share_one_sequence_group() {
        let mut counts = BTreeMap::new();
        let parts = [
            "1P04-PX-右前门下装饰板-Y01",
            "1P04-PX-左前门下装饰板-Y01",
            "1P04-PX-左后门下装饰板-Y01",
            "1P04-PX-右后门下装饰板-Y01",
        ];
        let mut seqs = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let h = head(&format!("{i}"), part, &["物产"], 1000 + i as i64, "");
            let (category, direction, refs) = sequences(&h, &mut counts);
            assert_eq!(category, "门下装饰板");
            assert!(!direction.is_empty());
            seqs.push(refs[0].clone());
        }
        assert!(seqs.iter().all(|s| s.seq == 1));
        assert!(seqs.iter().all(|s| s.key == seqs[0].key));
    }

    #[test]
    fn shared_board_counts_once_but_lists_both_suppliers() {
        let h = head("1", "1P04-PX-左后门下装饰板-Y01", &["乔路铭", "物产"], 1000, "B1");
        let mut counts = BTreeMap::new();
        let (part, direction, seqs) = sequences(&h, &mut counts);
        let primary = seqs[0].clone();
        assert_eq!(primary.supplier, "乔路铭");
        assert_eq!(seqs[1].supplier, "物产");

        let mut stats = Stats::default();
        let kinds = BTreeSet::from(["SOO".to_owned()]);
        stats.count(
            &h,
            &kinds,
            Some(&[line("2", "EA")]),
            "2026-12-05",
            &part,
            &seqs,
            &primary,
            &direction,
        );
        assert_eq!(stats.docs, 1);
        assert_eq!(stats.sequences, 1);
        assert_eq!(stats.groups.len(), 1);
        assert_eq!(stats.groups[0].docs, 1);
        assert_eq!(stats.groups[0].other_seqs.len(), 1);
        assert_eq!(stats.suppliers["乔路铭"], 1);
        assert_eq!(stats.suppliers["物产"], 1);
        assert_eq!(stats.groups[0].suppliers["乔路铭"], 1);
        assert_eq!(stats.groups[0].suppliers["物产"], 1);
        assert_eq!(stats.groups[0].units["EA"], 2.0);
        assert!(stats.text().contains("乔路铭 · 门下装饰板：1 序 1 单"));
        assert!(stats.text().contains("另含 物产 1 序"));
    }

    #[test]
    fn rear_bumper_pairs_group_by_two_directions() {
        let mut counts = BTreeMap::new();
        let left = head("1", "1P04-PX-L后轮眉后段-Y01", &["物产"], 1000, "");
        let right = head("2", "1P04-PX-R后轮眉后段-Y01", &["物产"], 1001, "");
        let (part, left_dir, refs) = sequences(&left, &mut counts);
        assert_eq!((part.as_str(), left_dir.as_str()), ("后轮眉后段", "左后"));
        assert_eq!(refs[0].seq, 1);
        let (_, right_dir, refs) = sequences(&right, &mut counts);
        assert_eq!(right_dir, "右后");
        assert_eq!(refs[0].seq, 1);
    }

    #[test]
    fn unknown_quantity_is_not_reported_as_zero() {
        let h = head("1", "1P04-PX-雾灯装饰罩-Y01", &["美辰"], 1000, "");
        let mut counts = BTreeMap::new();
        let (part, direction, seqs) = sequences(&h, &mut counts);
        let mut stats = Stats::default();
        stats.count(
            &h,
            &BTreeSet::from(["SOG".to_owned()]),
            None,
            "2026-12-05",
            &part,
            &seqs,
            &seqs[0],
            &direction,
        );
        assert_eq!(stats.groups[0].missing, 1);
        assert!(stats.groups[0].units.is_empty());
        assert!(stats.text().contains("1 单明细待齐"));
        assert!(stats.text().contains("需求量 未提供"));
    }
}
