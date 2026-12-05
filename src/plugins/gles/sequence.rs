//! 每日排序单编号：按供应商、零件分类，从上海时间零点起从 1 递增。
//!
//! 一条「序」对应纸本上同时打出来的一组方向单：门下装饰板 4 张，三段轮眉
//! 各 2 张，雾灯与待归类 1 张。台账里没有纸本上的方向字段，所以一序的边界
//! 只能按出单时间顺序每 N 张切一组；N 就是该部位组的方向数。编号对每个
//! （上海日、供应商、分类）各自从 1 开始，只列出本班窗口内至少有一张单的序。

use super::{
    Failure, Result,
    ledger_view::{CATEGORIES, local},
};
use chrono::{DateTime, Days, NaiveDate, Utc};
use sea_orm::{ConnectionTrait, Value as Bind};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const READ: Failure = Failure("暂时读不到本机台账，请检查数据库及私有文件权限");

// 人工补录必须有明确的供应商与允许的类型；仓库行已在采集时过滤过。
pub(super) const SCOPE: &str = "(d.source='warehouse' OR (d.source='manual' AND (\
    (d.shown_supplier IN ('物产','574452','乔路铭','280088') AND d.shown_kind IN ('SOG','SOO')) OR\
    (d.shown_supplier IN ('美辰','576075') AND d.shown_kind='SOG'))))";

/// 每个部位组一序要出几张方向单，按纸本固定顺序。
pub(super) fn directions(category: &str) -> &'static [&'static str] {
    match category {
        "door" => &["右后", "左后", "右前", "左前"],
        "rear-front" | "rear-rear" => &["右后", "左后"],
        "front-front" => &["右前", "左前"],
        _ => &[],
    }
}

/// 只有物产、乔路铭的四个部位组按方向数成组；其余供应商与分类一单就是一序。
fn group_size(supplier: &str, category: &str) -> usize {
    if matches!(supplier, "物产" | "574452" | "乔路铭" | "280088") {
        directions(category).len().max(1)
    } else {
        1
    }
}

fn category_name(value: Option<String>) -> &'static str {
    value
        .as_deref()
        .and_then(|id| CATEGORIES.iter().find(|(key, _)| *key == id))
        .map_or("unknown", |(key, _)| *key)
}

fn parse_at(value: &str) -> Option<DateTime<Utc>> {
    value.parse().ok()
}

fn label(doc_no: &Option<String>, kanban: &Option<String>, server: &Option<String>) -> String {
    if let Some(no) = doc_no.as_ref().filter(|s| !s.trim().is_empty()) {
        no.clone()
    } else if let Some(kanban) = kanban.as_ref().filter(|s| !s.trim().is_empty()) {
        format!("看板 {kanban}")
    } else if let Some(server) = server.as_ref().filter(|s| !s.trim().is_empty()) {
        format!("单 {server}")
    } else {
        "单据号未提供".into()
    }
}

#[derive(Clone)]
pub(super) struct Sheet {
    pub doc: i64,
    /// 单据号；没有就退回看板号或服务端 ID，仍然没有时写明未提供。
    pub label: String,
    pub doc_no: Option<String>,
    pub kanban: Option<String>,
    pub at: DateTime<Utc>,
    /// 是否落在本班窗口内；一序可能跨零点，班外的张数仍列出供核对。
    pub shown: bool,
    pub confirmed: bool,
}

#[derive(Clone)]
pub(super) struct Sequence {
    /// 这一序在当天该（供应商、分类）里的序号，从 1 开始。
    pub no: i64,
    pub at: DateTime<Utc>,
    /// 本序的理论张数（方向数），用来判断这一组是否齐全。
    pub expected: usize,
    pub sheets: Vec<Sheet>,
}

pub(super) struct Category {
    pub label: &'static str,
    pub directions: &'static [&'static str],
    pub expected: usize,
    pub sequences: Vec<Sequence>,
    /// 本班窗口内该分类的去重单数。
    pub docs: usize,
}

pub(super) struct Supplier {
    pub name: String,
    pub categories: Vec<Category>,
    /// 本班窗口内该供应商的去重单数（一单跨类只算一次）。
    pub docs: usize,
}

pub(super) struct Day {
    pub date: NaiveDate,
    pub suppliers: Vec<Supplier>,
    /// 本班窗口内该日的去重单数。
    pub docs: usize,
    /// 本班列出的序数（跨分类累加；同一单跨类会在多序出现）。
    pub sequences: usize,
}

#[derive(Clone)]
struct Raw {
    sheet: Sheet,
}

/// 从窗口覆盖的整个自然日读单，按（日、供应商、分类）切序。
///
/// 必须读整日而不是只读窗口：7 点的班报里，前一晚 23 点出的一张单的序号
/// 要算上前一天白天已经出过的单；只读窗口会把隔夜单错编成第 1 序。
pub(super) async fn daily(
    db: &impl ConnectionTrait,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<Vec<Day>> {
    let first = start.with_timezone(&local()).date_naive();
    let last = (end - chrono::Duration::seconds(1))
        .with_timezone(&local())
        .date_naive();
    let from = first
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(local())
        .single()
        .unwrap()
        .to_utc();
    let until = last
        .checked_add_days(Days::new(1))
        .unwrap_or(last)
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_local_timezone(local())
        .single()
        .unwrap()
        .to_utc();
    let rows = db
        .query_all_raw(super::ledger_view::stmt(
            format!(
                "SELECT d.id,d.shown_supplier,d.shown_doc_no,d.shown_kanban,d.server_id,\
                 d.shown_created_at,d.confirmed_at,l.category FROM effective_docs d \
                 LEFT JOIN effective_lines l ON l.doc_id=d.id \
                 WHERE {SCOPE} AND d.shown_created_at>=? AND d.shown_created_at<?"
            ),
            vec![
                Bind::from(super::register::utc(from)),
                Bind::from(super::register::utc(until)),
            ],
        ))
        .await
        .map_err(|_| READ)?;

    let mut raw = BTreeMap::<(NaiveDate, String, &'static str), BTreeMap<i64, Raw>>::new();
    for row in rows {
        let doc: i64 = super::ledger_view::val(&row, "id")?;
        let Some(at) = super::ledger_view::text(&row, "shown_created_at")?
            .as_deref()
            .and_then(parse_at)
        else {
            continue;
        };
        let supplier = super::ledger_view::text(&row, "shown_supplier")?
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "未提供".into());
        let category = category_name(super::ledger_view::text(&row, "category")?);
        let doc_no = super::ledger_view::text(&row, "shown_doc_no")?;
        let kanban = super::ledger_view::text(&row, "shown_kanban")?;
        let server = super::ledger_view::text(&row, "server_id")?;
        let sheet = Sheet {
            doc,
            label: label(&doc_no, &kanban, &server),
            doc_no,
            kanban,
            at,
            shown: at >= start && at < end,
            confirmed: super::ledger_view::text(&row, "confirmed_at")?.is_some(),
        };
        raw.entry((at.with_timezone(&local()).date_naive(), supplier.clone(), category))
            .or_default()
            .entry(doc)
            .or_insert(Raw { sheet });
    }

    let mut days: BTreeMap<NaiveDate, BTreeMap<String, BTreeMap<&'static str, Vec<Sequence>>>> =
        BTreeMap::new();
    for ((date, supplier, category), sheets) in raw {
        let mut ordered = sheets.into_values().collect::<Vec<_>>();
        ordered.sort_by_key(|raw| (raw.sheet.at, raw.sheet.doc));
        let expected = group_size(&supplier, category);
        let mut sequences = Vec::new();
        for (index, chunk) in ordered.chunks(expected).enumerate() {
            let sheets = chunk.iter().map(|raw| raw.sheet.clone()).collect::<Vec<_>>();
            if !sheets.iter().any(|sheet| sheet.shown) {
                continue;
            }
            sequences.push(Sequence {
                no: index as i64 + 1,
                at: sheets[0].at,
                expected,
                sheets,
            });
        }
        if !sequences.is_empty() {
            days.entry(date)
                .or_default()
                .entry(supplier)
                .or_default()
                .insert(category, sequences);
        }
    }

    Ok(days
        .into_iter()
        .map(|(date, suppliers)| build_day(date, suppliers))
        .collect())
}

fn build_day(
    date: NaiveDate,
    suppliers: BTreeMap<String, BTreeMap<&'static str, Vec<Sequence>>>,
) -> Day {
    let mut day_docs = BTreeSet::new();
    let mut sequence_count = 0;
    let suppliers = suppliers
        .into_iter()
        .map(|(name, by_category)| {
            let mut docs = BTreeSet::new();
            let mut categories = Vec::new();
            for (id, label) in CATEGORIES {
                let Some(sequences) = by_category.get(id) else {
                    continue;
                };
                let mut category_docs = BTreeSet::new();
                for sequence in sequences {
                    for sheet in &sequence.sheets {
                        if sheet.shown {
                            category_docs.insert(sheet.doc);
                        }
                    }
                }
                docs.extend(category_docs.iter().copied());
                day_docs.extend(category_docs.iter().copied());
                sequence_count += sequences.len();
                categories.push(Category {
                    label,
                    directions: directions(id),
                    expected: sequences
                        .first()
                        .map_or(1, |sequence| sequence.expected),
                    docs: category_docs.len(),
                    sequences: sequences.clone(),
                });
            }
            Supplier {
                name,
                docs: docs.len(),
                categories,
            }
        })
        .collect::<Vec<_>>();
    Day {
        date,
        docs: day_docs.len(),
        sequences: sequence_count,
        suppliers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::{Database, DatabaseConnection};

    async fn db() -> DatabaseConnection {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_unprepared(include_str!("../../../ledger/schema.sql"))
            .await
            .unwrap();
        db
    }

    fn at(value: &str) -> DateTime<Utc> {
        value.parse().unwrap()
    }

    #[tokio::test]
    async fn numbers_reset_at_midnight_and_group_directions() {
        let db = db().await;
        // 物产门下装饰板：前一天 23:00 已出 4 张（第 1 序），零点后另出 4 张（第 2 序）。
        // 乔路铭轮眉后段 1 张，一序 2 张，所以是第 1 序的前半组。
        db.execute_unprepared(
            "INSERT INTO docs(id,source,source_key,supplier,kind,created_at,first_seen_at) VALUES \
             (1,'warehouse','a','物产','SOG','2026-11-23T15:00:00Z','2026-11-23T15:00:01Z'),\
             (2,'warehouse','b','物产','SOG','2026-11-23T15:00:01Z','2026-11-23T15:00:02Z'),\
             (3,'warehouse','c','物产','SOG','2026-11-23T15:00:02Z','2026-11-23T15:00:03Z'),\
             (4,'warehouse','d','物产','SOG','2026-11-23T15:00:03Z','2026-11-23T15:00:04Z'),\
             (5,'warehouse','e','物产','SOG','2026-11-23T16:00:00Z','2026-11-23T16:00:01Z'),\
             (6,'warehouse','f','物产','SOG','2026-11-23T16:00:01Z','2026-11-23T16:00:02Z'),\
             (7,'warehouse','g','物产','SOG','2026-11-23T16:00:02Z','2026-11-23T16:00:03Z'),\
             (8,'warehouse','h','物产','SOG','2026-11-23T16:00:03Z','2026-11-23T16:00:04Z'),\
             (9,'warehouse','i','乔路铭','SOG','2026-11-23T17:00:00Z','2026-11-23T17:00:01Z');\
             INSERT INTO lines(doc_id,line_id,source,code,category_override) VALUES \
             (1,'1','manual','A','door'),(2,'1','manual','A','door'),(3,'1','manual','A','door'),\
             (4,'1','manual','A','door'),(5,'1','manual','A','door'),(6,'1','manual','A','door'),\
             (7,'1','manual','A','door'),(8,'1','manual','A','door'),(9,'1','manual','A','rear-rear');",
        )
        .await
        .unwrap();
        // 窗口是 11-24 00:00 到 07:00（上海），只含 5..9 号单。
        let days = daily(&db, at("2026-11-23T16:00:00Z"), at("2026-11-23T23:00:00Z"))
            .await
            .unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!(days[0].date.to_string(), "2026-11-24");
        assert_eq!(days[0].docs, 5);
        let suppliers = &days[0].suppliers;
        assert_eq!(suppliers.len(), 2);
        let wuchan = suppliers.iter().find(|s| s.name == "物产").unwrap();
        assert_eq!(wuchan.docs, 4);
        let door = &wuchan.categories[0];
        assert_eq!(door.label, "门下装饰板");
        assert_eq!(door.docs, 4);
        assert_eq!(door.sequences.len(), 1);
        assert_eq!(door.sequences[0].no, 1);
        assert_eq!(door.sequences[0].sheets.len(), 4);
        assert_eq!(door.expected, 4);
        let qlm = suppliers.iter().find(|s| s.name == "乔路铭").unwrap();
        assert_eq!(qlm.categories[0].sequences[0].no, 1);
        assert_eq!(qlm.categories[0].sequences[0].sheets.len(), 1);
        assert_eq!(qlm.categories[0].expected, 2);
        assert_eq!(days[0].sequences, 2);
    }

    #[tokio::test]
    async fn sheets_outside_the_window_keep_the_day_number() {
        let db = db().await;
        db.execute_unprepared(
            "INSERT INTO docs(id,source,source_key,supplier,kind,created_at,first_seen_at) VALUES \
             (1,'warehouse','a','美辰','SOG','2026-11-23T16:00:00Z','2026-11-23T16:00:01Z'),\
             (2,'warehouse','b','美辰','SOG','2026-11-23T22:00:00Z','2026-11-23T22:00:01Z');\
             INSERT INTO lines(doc_id,line_id,source,code,category_override) VALUES \
             (1,'1','manual','A','fog'),(2,'1','manual','A','fog');",
        )
        .await
        .unwrap();
        // 窗口从 22:00Z（上海 06:00）之后才开始，只含 2 号单；1 号单仍在同日第 1 序。
        let days = daily(&db, at("2026-11-23T22:00:00Z"), at("2026-11-23T23:00:00Z"))
            .await
            .unwrap();
        let fog = &days[0].suppliers[0].categories[0];
        assert_eq!(fog.sequences[0].no, 2);
        assert_eq!(fog.docs, 1);
        assert_eq!(days[0].suppliers[0].docs, 1);
    }
}
