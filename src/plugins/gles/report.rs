//! 生产日从上海时间 07:00 起；单据按创建时刻分班，序号按自然日、供应商和部位推算。
use super::{
    store,
    warehouse::{Head, Line, clock},
};
use anyhow::Result;
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde::Serialize;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

pub fn cycle(t: i64) -> i64 {
    (t + 3600).div_euclid(86400) * 86400 - 3600
}
const DIRECTIONS: [&str; 4] = ["左前", "右前", "左后", "右后"];

fn direction_rank(value: &str) -> usize {
    DIRECTIONS
        .iter()
        .position(|&d| d == value)
        .unwrap_or(DIRECTIONS.len())
}

/// 保留每类的历史序边界；只有已知的成组零件才有方向分母。
fn category(p: &str) -> (&str, &'static [&'static str]) {
    if p.contains("门下装饰板") {
        ("门下装饰板", &DIRECTIONS)
    } else if p.contains("后轮眉后段") {
        ("后轮眉后段", &DIRECTIONS[2..])
    } else if p.contains("后段轮眉") || p.contains("后轮眉前段") {
        ("后轮眉前段", &DIRECTIONS[2..])
    } else if p.contains("前轮眉") {
        ("前轮眉前段", &DIRECTIONS[..2])
    } else if p.contains("雾灯") {
        ("雾灯", &[])
    } else {
        (if p.is_empty() { "待归类" } else { p }, &[])
    }
}

/// 先读明确方向，再处理历史部位名中的 L/R；后轮眉前段仍在后轴。
fn direction(part: &str, expected: &[&str]) -> &'static str {
    let p = part.strip_prefix("1P04-PX-").unwrap_or(part);
    let p = p.strip_suffix("-Y01").unwrap_or(p);
    for d in DIRECTIONS {
        if p.contains(d) {
            return d;
        }
    }
    let left = p.starts_with('L') || p.contains('左');
    let right = p.starts_with('R') || p.contains('右');
    let axis = if expected == &DIRECTIONS[2..] {
        Some(2)
    } else if expected == &DIRECTIONS[..2] {
        Some(0)
    } else if p.contains('前') != p.contains('后') {
        Some(if p.contains('后') { 2 } else { 0 })
    } else {
        None
    };
    match axis {
        Some(i) if left != right => DIRECTIONS[i + usize::from(right)],
        _ => "",
    }
}

/// 物产、乔路铭会为同一块看板各出一张 SOG / SOO 单；看板号相同就是同一单。
const SHARED_BOARD: [&str; 2] = ["物产", "乔路铭"];

/// 统计、列表与提醒共同的去重键：这两家供应商按看板号合并，其余按单号。
pub fn dedup_key(h: &Head) -> String {
    if !h.board.is_empty()
        && h.suppliers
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
    pub directions: Vec<&'static str>,
    pub missing_directions: Vec<&'static str>,
    pub direction_note: String,
    pub direction_warning: String,
    #[serde(skip)]
    expected: &'static [&'static str],
    #[serde(skip)]
    direction_counts: BTreeMap<&'static str, usize>,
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

    fn finish(&mut self) {
        self.directions = DIRECTIONS
            .into_iter()
            .filter(|d| self.direction_counts.contains_key(d))
            .collect();
        self.missing_directions = self
            .expected
            .iter()
            .copied()
            .filter(|d| !self.direction_counts.contains_key(d))
            .collect();
        self.direction_note = if self.expected.is_empty() {
            if self.directions.is_empty() {
                "未标方向".into()
            } else {
                "已见方向".into()
            }
        } else {
            format!(
                "已见 {}/{} 个方向",
                self.expected.len() - self.missing_directions.len(),
                self.expected.len()
            )
        };
        let mut warnings = Vec::new();
        let repeated = self
            .directions
            .iter()
            .copied()
            .filter(|d| self.direction_counts[d] > 1)
            .collect::<Vec<_>>();
        if !repeated.is_empty() {
            warnings.push(format!("重复 {}", repeated.join("、")));
        }
        if !self.expected.is_empty() {
            let unassigned: usize = self
                .direction_counts
                .iter()
                .filter(|(d, _)| !self.expected.contains(d))
                .map(|(_, n)| n)
                .sum();
            if unassigned > 0 {
                warnings.push(format!("{unassigned} 单方向未标或不符"));
            }
        }
        self.direction_warning = warnings.join(" · ");
    }

    fn text(&self) -> String {
        let mut flags = Vec::new();
        if !self.missing_directions.is_empty() {
            flags.push(format!("缺 {}", self.missing_directions.join("、")));
        }
        if self.missing > 0 {
            flags.push(format!("{} 单明细待齐", self.missing));
        }
        if !self.direction_warning.is_empty() {
            flags.push(self.direction_warning.clone());
        }
        if !self.expected.is_empty() || !self.directions.is_empty() {
            flags.push(format!(
                "{}{}",
                self.direction_note,
                if self.directions.is_empty() {
                    String::new()
                } else {
                    format!("：{}", self.directions.join("、"))
                }
            ));
        }
        if self.mixed > 0 {
            flags.push(format!("共板 {}", self.mixed));
        }
        for seq in &self.other_seqs {
            flags.push(format!("另含 {} 第 {} 序", seq.supplier, seq.seq));
        }
        format!(
            "{} · {} · 第 {} 序 · {} 单{} · {}",
            self.date,
            self.supplier,
            self.seq,
            self.docs,
            if flags.is_empty() {
                String::new()
            } else {
                format!("（{}）", flags.join("；"))
            },
            if self.boards.is_empty() {
                "看板 暂无".into()
            } else {
                format!("看板 {}", self.boards.join("、"))
            }
        )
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
        expected: &'static [&'static str],
        seqs: &[SeqRef],
        primary: &SeqRef,
        direction: &'static str,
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
                expected,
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
        *group.direction_counts.entry(direction).or_default() += 1;
        if !group.order_ids.contains(&h.id) {
            group.order_ids.push(h.id.clone());
        }

        if let Some(lines) = lines.filter(|l| !l.is_empty()) {
            self.lines += lines.len();
            group.lines += lines.len();
            for l in lines {
                if let Ok(q) = l.qty.trim().parse::<f64>()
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

    fn finish(&mut self, ranks: &BTreeMap<&str, usize>) {
        self.groups.sort_by(|a, b| {
            a.expected
                .is_empty()
                .cmp(&b.expected.is_empty())
                .then_with(|| a.part.cmp(&b.part))
                .then_with(|| b.date.cmp(&a.date))
                .then_with(|| b.seq.cmp(&a.seq))
                .then_with(|| a.supplier.cmp(&b.supplier))
        });
        for group in &mut self.groups {
            group.order_ids.sort_by_key(|id| ranks[id.as_str()]);
            group.finish();
        }
    }

    /// 微信同界面一样按零件分段；一个零件的全部序连续排列，不被别的零件或总量打断。
    fn groups_text(&self) -> String {
        let mut text = String::new();
        for groups in self.groups.chunk_by(|a, b| a.part == b.part) {
            let docs = groups.iter().map(|g| g.docs).sum::<usize>();
            text += &format!(
                "\n{}（{} 序 · {} 单）\n",
                groups[0].part,
                groups.len(),
                docs
            );
            for group in groups {
                text += &group.text();
                text.push('\n');
            }
        }
        text
    }

    fn totals_text(&self) -> String {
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
    /// 不随共板代表单的明细补齐而变。
    pub key: String,
    pub labels: Vec<String>,
    pub materials: Vec<String>,
    pub rows: Option<usize>,
    /// 同一张看板上的单据类型集合，界面按枚展示。
    pub kinds: Vec<String>,
    pub outbounds: Vec<String>,
    /// 合并了几张源单；1 表示没有共板。
    pub sources: usize,
    /// 列表与统计共用的分组键（自然日 / 主供应商 / 部位 / 序）。
    pub group: String,
    pub direction: &'static str,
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
        let stats = match view {
            "周期" => {
                let night = if self.now < self.start + 43200 {
                    "尚未开始".into()
                } else {
                    format!("{} 单", self.night.docs)
                };
                s += &format!(
                    "\n周期汇总｜{}\n白班 {} 单 · 夜班 {night}\n",
                    self.total.totals_text(),
                    self.day.docs
                );
                Some(&self.total)
            }
            "白班" => {
                s += &format!("\n白班 07:00—19:00\n{}\n", self.day.totals_text());
                Some(&self.day)
            }
            _ if self.now < self.start + 43200 => {
                s += "\n夜班 19:00—次日07:00 · 未开始\n";
                None
            }
            _ => {
                s += &format!("\n夜班 19:00—次日07:00\n{}\n", self.night.totals_text());
                Some(&self.night)
            }
        };
        if let Some(stats) = stats.filter(|s| !s.groups.is_empty()) {
            s += "\n按零件 · 自然日推算序";
            s += &stats.groups_text();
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

/// 先推算自然日序号，再投影到生产周期 / 班次，不以筛选结果重新编号。
fn sequences(
    h: &Head,
    date: &str,
    part: &str,
    size: usize,
    counts: &mut BTreeMap<String, usize>,
) -> Vec<SeqRef> {
    let suppliers: Vec<_> = if h.suppliers.is_empty() {
        vec!["未标记"]
    } else {
        h.suppliers.iter().map(String::as_str).collect()
    };
    suppliers
        .into_iter()
        .map(|supplier| {
            let prefix = format!("{date}/{supplier}/{part}");
            let n = counts.entry(prefix.clone()).or_default();
            let seq = *n / size + 1;
            *n += 1;
            SeqRef {
                supplier: supplier.into(),
                seq,
                key: format!("{prefix}/{seq}"),
            }
        })
        .collect()
}

pub async fn snapshot(at: i64) -> Result<Report> {
    let start = cycle(at);
    let tx = store::db().await?.begin().await?;
    let rows = tx
        .query_all_raw(store::sql(
            "SELECT head,board FROM orders WHERE created>=? AND created<? ORDER BY created,id",
            vec![(start - 7 * 3600).into(), (start + 86400).into()],
        ))
        .await?;
    let through = tx
        .query_one_raw(store::sql("SELECT v FROM marker WHERE k='through'", vec![]))
        .await?
        .map(|row| row.try_get("", "v"))
        .transpose()?;
    tx.commit().await?;
    let mut raw = Vec::with_capacity(rows.len());
    for row in rows {
        raw.push((store::read_head(&row)?, store::read_board(&row)?));
    }
    Ok(build(start, chrono::Utc::now().timestamp(), through, raw))
}

fn build(
    start: i64,
    now: i64,
    through: Option<i64>,
    raw: Vec<(Head, Option<Vec<Line>>)>,
) -> Report {
    let mut r = Report {
        start,
        now,
        through,
        day: Stats::default(),
        night: Stats::default(),
        total: Stats::default(),
        orders: Vec::new(),
    };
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
        let (part, expected) = category(&head.part);
        let direction = direction(&head.part, expected);
        let seqs = sequences(&head, &date, part, expected.len().max(1), &mut counts);
        let primary = &seqs[0];
        if head.created < start {
            continue;
        }
        let labels = seqs
            .iter()
            .map(|s| format!("{} · {part} · 第 {} 序", s.supplier, s.seq))
            .collect();
        let materials = lines
            .iter()
            .flatten()
            .flat_map(|line| [&line.code, &line.name])
            .filter(|v| !v.is_empty())
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let shift = usize::from(head.created >= start + 43200);
        let stats = if shift == 0 { &mut r.day } else { &mut r.night };
        for stats in [stats, &mut r.total] {
            stats.count(
                &head,
                &kinds,
                lines.as_deref(),
                &date,
                part,
                expected,
                &seqs,
                primary,
                direction,
            );
        }
        head.kind = if kinds.is_empty() {
            head.kind
        } else {
            kinds.iter().cloned().collect::<Vec<_>>().join(" / ")
        };
        r.orders.push(Item {
            key: dedup_key(&head),
            head,
            shift,
            labels,
            materials,
            rows: lines.as_ref().map(Vec::len).filter(|&n| n > 0),
            kinds: kinds.into_iter().collect(),
            outbounds: outbounds.into_iter().collect(),
            sources,
            group: primary.key.clone(),
            direction,
        });
    }
    r.orders
        .sort_by_key(|o| (direction_rank(o.direction), Reverse(o.head.created)));
    let ranks = r
        .orders
        .iter()
        .enumerate()
        .map(|(index, o)| (o.head.id.as_str(), index))
        .collect();
    r.day.finish(&ranks);
    r.night.finish(&ranks);
    r.total.finish(&ranks);
    r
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
    fn directions_follow_the_part_and_not_the_number_of_orders() {
        let parts = [
            "右前门下装饰板",
            "左前门下装饰板",
            "左后门下装饰板",
            "左后门下装饰板",
            "右后门下装饰板",
            "L后轮眉后段",
            "R后轮眉后段",
            "右前轮眉",
            "雾灯",
        ];
        let r = build(
            -3600,
            100,
            Some(100),
            parts
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    (
                        head(&i.to_string(), p, &["物产"], i as i64, ""),
                        Some(vec![]),
                    )
                })
                .collect(),
        );
        let doors: Vec<_> = r
            .total
            .groups
            .iter()
            .filter(|g| g.part == "门下装饰板")
            .collect();
        assert_eq!((doors[0].seq, doors[1].seq), (2, 1));
        let g = doors[1];
        assert_eq!(g.docs, 4);
        assert_eq!(g.order_ids, ["1", "0", "3", "2"]);
        assert_eq!(g.directions, ["左前", "右前", "左后"]);
        assert_eq!(g.missing_directions, ["右后"]);
        assert_eq!(g.direction_note, "已见 3/4 个方向");
        assert_eq!(g.direction_warning, "重复 左后");
        assert_eq!(g.missing, 4);
        let rear = r
            .total
            .groups
            .iter()
            .find(|g| g.part == "后轮眉后段")
            .unwrap();
        assert_eq!(rear.directions, ["左后", "右后"]);
        assert_eq!(rear.direction_note, "已见 2/2 个方向");
        let front = r
            .total
            .groups
            .iter()
            .find(|g| g.part == "前轮眉前段")
            .unwrap();
        assert_eq!(front.missing_directions, ["左前"]);
        let fog = r.total.groups.iter().find(|g| g.part == "雾灯").unwrap();
        assert!(fog.missing_directions.is_empty());
        assert!(fog.units.is_empty());
        assert!(r.text("周期").contains("需求量 未提供"));
    }

    #[test]
    fn same_board_counts_once_and_midnight_resets_only_the_natural_day() {
        let start = cycle(0);
        let midnight = start + 17 * 3600;
        let pre = head("pre", "前轮眉左前", &["物产"], start - 1, "B0");
        let day = head("day", "前轮眉右前", &["物产"], start, "B1");
        let at_night = head("night0", "前轮眉左前", &["物产"], start + 43200, "B2");
        let rear = head("rear", "L后轮眉后段", &["物产"], midnight - 2, "B3");
        let mut sog = head("copy", &rear.part, &["乔路铭"], midnight - 1, "B3");
        sog.kind = "SOG".into();
        let tomorrow = head("tomorrow", "R后轮眉后段", &["乔路铭"], midnight, "B4");
        let r = build(
            start,
            midnight + 1,
            Some(midnight + 1),
            vec![
                (pre, None),
                (day, None),
                (at_night, None),
                (rear, Some(vec![line("2", "EA")])),
                (
                    sog,
                    Some(vec![line("2", "EA"), line("3", "箱"), line("未知", "KG")]),
                ),
                (tomorrow, None),
            ],
        );
        assert_eq!(
            (r.day.docs, r.night.docs, r.total.docs, r.total.mixed),
            (1, 3, 4, 1)
        );
        assert_eq!(r.day.groups[0].seq, 1);
        assert_eq!(
            r.night
                .groups
                .iter()
                .find(|g| g.part == "前轮眉前段")
                .unwrap()
                .seq,
            2
        );
        let rear: Vec<_> = r
            .night
            .groups
            .iter()
            .filter(|g| g.part == "后轮眉后段")
            .collect();
        assert_eq!(rear.len(), 2);
        assert_ne!(rear[0].date, rear[1].date);
        assert!(rear.iter().all(|g| g.seq == 1));
        assert_eq!(rear[1].boards, ["B3"]);
        assert_eq!(rear[1].suppliers["乔路铭"], 1);
        assert_eq!(rear[1].suppliers["物产"], 1);
        assert_eq!(
            r.total.units,
            BTreeMap::from([("EA".into(), 2.0), ("箱".into(), 3.0)])
        );
        let api = serde_json::to_value(&r).unwrap();
        let wx = r.text("周期");
        assert!(wx.contains(&format!("周期汇总｜{} 单", api["total"]["docs"])));
        assert!(wx.contains("白班 1 单 · 夜班 3 单"));
        assert!(wx.contains("后轮眉后段（2 序 · 2 单）"));
        for g in &rear {
            assert!(wx.contains(&format!("{} · 乔路铭 · 第 1 序 · 1 单", g.date)));
        }
        let section = wx
            .split("后轮眉后段（2 序 · 2 单）\n")
            .nth(1)
            .unwrap()
            .split("\n\n")
            .next()
            .unwrap();
        assert_eq!(section.lines().count(), 2);
        assert!(section.lines().all(|line| line.contains("看板 B")));
        assert!(section.contains("看板 B3") && section.contains("看板 B4"));
        assert!(wx.contains("缺 右后"));
        assert!(wx.contains("另含 物产 第 1 序"));
    }
}
