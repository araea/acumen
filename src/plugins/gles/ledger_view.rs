//! Native, read-only console view of the shared register. No warehouse I/O here.
use super::{
    Failure, Result, data,
    register::{NOT_INITIALIZED, Register, utc},
};
use chrono::{DateTime, Days, FixedOffset, NaiveDate, Utc};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, QueryResult, Statement, TransactionTrait,
    Value as Bind,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const READ: Failure = Failure("暂时读不到本机台账，请检查数据库及私有文件权限");
const FILTER: Failure = Failure("筛选值无效，请核对日期和筛选条件");
const PAGE: u32 = 30;
pub(super) const CATEGORIES: [(&str, &str); 6] = [
    ("door", "门下装饰板"),
    ("rear-front", "后轮眉前段"),
    ("rear-rear", "后轮眉后段"),
    ("front-front", "前轮眉前段"),
    ("fog", "雾灯"),
    ("unknown", "待归类"),
];
static INIT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug)]
pub(crate) enum ViewError {
    Filter,
    Missing,
    Conflict,
    Unavailable(&'static str),
}

impl From<Failure> for ViewError {
    fn from(error: Failure) -> Self {
        if error == FILTER {
            Self::Filter
        } else {
            Self::Unavailable(error.0)
        }
    }
}

pub(crate) async fn initialize() -> std::result::Result<(), ViewError> {
    let _init = INIT.lock().await;
    Register::init(&data("register/ledger.sqlite3")?).await?;
    Ok(())
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Filter {
    view: String,
    basis: String,
    start: String,
    end: String,
    q: String,
    category: String,
    supplier: String,
    status: String,
    page: Option<u32>,
}

struct Criteria {
    sql: String,
    args: Vec<Bind>,
    col: &'static str,
}

pub(super) fn local() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}

impl Filter {
    fn validate(&mut self, day: NaiveDate) -> Result<()> {
        if self.view.is_empty() {
            self.view = "today".into();
        }
        if !matches!(self.view.as_str(), "today" | "history") {
            return Err(FILTER);
        }
        if self.view == "today" || self.basis.is_empty() {
            self.basis = "created".into();
        }
        if self.view == "today" || self.start.is_empty() {
            self.start = day.to_string();
        }
        if self.view == "today" || self.end.is_empty() {
            self.end = self.start.clone();
        }
        self.q = self.q.trim().to_owned();
        if !matches!(self.basis.as_str(), "created" | "confirmed" | "undated")
            || !matches!(
                self.status.as_str(),
                "" | "confirmed" | "unconfirmed" | "shipped" | "pending" | "unverified"
            )
            || !self.category.is_empty() && !CATEGORIES.iter().any(|(key, _)| *key == self.category)
            || self.page.is_some_and(|p| !(1..=100_000).contains(&p))
            || [&self.q, &self.supplier]
                .iter()
                .any(|v| v.chars().count() > 128 || v.chars().any(char::is_control))
        {
            return Err(FILTER);
        }
        self.criteria(&self.basis, true)?;
        Ok(())
    }

    fn criteria(&self, basis: &str, include_filters: bool) -> Result<Criteria> {
        let col = if basis == "confirmed" {
            "confirmed_at"
        } else {
            "shown_created_at"
        };
        let mut args = Vec::new();
        let mut sql = if basis == "undated" {
            "d.shown_created_at IS NULL".to_owned()
        } else {
            let parse = |v: &str| {
                NaiveDate::parse_from_str(v, "%Y-%m-%d")
                    .ok()
                    .filter(|d| d.to_string() == v && v.starts_with("20"))
                    .ok_or(FILTER)
            };
            let start = parse(&self.start)?;
            let end = parse(&self.end)?;
            if !(0..=3660).contains(&(end - start).num_days()) {
                return Err(FILTER);
            }
            let bound = |d: NaiveDate| {
                utc(d
                    .and_hms_opt(0, 0, 0)
                    .unwrap()
                    .and_local_timezone(local())
                    .single()
                    .unwrap()
                    .to_utc())
            };
            args.extend([
                bound(start).into(),
                bound(end.checked_add_days(Days::new(1)).ok_or(FILTER)?).into(),
            ]);
            format!("d.{col}>=? AND d.{col}<?")
        };
        if include_filters {
            if !self.supplier.is_empty() {
                sql.push_str(" AND d.shown_supplier=?");
                args.push(self.supplier.clone().into());
            }
            if !self.category.is_empty() {
                sql.push_str(
                    " AND (EXISTS (SELECT 1 FROM effective_lines WHERE doc_id=d.id AND category=?)",
                );
                args.push(self.category.clone().into());
                if self.category == "unknown" {
                    sql.push_str(" OR NOT EXISTS (SELECT 1 FROM lines WHERE doc_id=d.id)");
                }
                sql.push(')');
            }
            if !self.q.is_empty() {
                sql.push_str(" AND (instr(lower(d.shown_doc_no),lower(?))>0 OR instr(lower(d.shown_kanban),lower(?))>0 OR EXISTS (SELECT 1 FROM lines WHERE doc_id=d.id AND instr(lower(code),lower(?))>0))");
                args.extend(std::iter::repeat_n(self.q.clone().into(), 3));
            }
            match self.status.as_str() {
                "confirmed" => sql.push_str(" AND d.confirmed_at IS NOT NULL"),
                "unconfirmed" => sql.push_str(" AND d.confirmed_at IS NULL"),
                "pending" | "shipped" | "unverified" => {
                    sql.push_str(" AND coalesce(d.warehouse_state,'unverified')=?");
                    args.push(self.status.clone().into());
                }
                _ => (),
            }
        }
        Ok(Criteria { sql, args, col })
    }
}

pub(super) fn stmt(sql: impl Into<String>, args: Vec<Bind>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Sqlite, sql.into(), args)
}
pub(super) fn val<T: sea_orm::TryGetable>(row: &QueryResult, col: &str) -> Result<T> {
    row.try_get("", col).map_err(|_| READ)
}
pub(super) fn text(row: &QueryResult, col: &str) -> Result<Option<String>> {
    val(row, col)
}

fn record(row: &QueryResult) -> Result<Value> {
    let mut result = json!({"id":val::<i64>(row,"id")?});
    for col in [
        "source",
        "server_id",
        "first_seen_at",
        "last_seen_at",
        "warehouse_state",
        "outbound_code",
        "confirmed_at",
        "confirmed_by",
    ] {
        result[col] = json!(text(row, col)?);
    }
    for col in [
        "doc_no",
        "kanban",
        "supplier",
        "kind",
        "created_at",
        "demand_at",
    ] {
        result[col] = json!(text(row, &format!("shown_{col}"))?);
    }
    result["manual_fields"] = text(row, "manual_fields")?
        .and_then(|fields| serde_json::from_str::<BTreeMap<String, Value>>(&fields).ok())
        .map_or_else(
            || json!([]),
            |fields| json!(fields.into_keys().collect::<Vec<_>>()),
        );
    Ok(result)
}

#[derive(Default)]
struct Group {
    orders: BTreeSet<i64>,
    units: BTreeMap<String, i128>,
    missing: bool,
}

// The shared schema stores decimal strings. Keep exact six-place fixed-point totals.
pub(super) fn decimal(value: &str) -> Option<i128> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty()
        || whole.len() > 12
        || fraction.len() > 6
        || (value.contains('.') && fraction.is_empty())
        || !digits(whole)
        || !digits(fraction)
    {
        return None;
    }
    let padded = format!("{fraction:0<6}").parse::<i128>().ok()?;
    Some(whole.parse::<i128>().ok()? * 1_000_000 + padded)
}

pub(super) fn quantity(n: i128) -> String {
    let s = format!("{}.{:06}", n / 1_000_000, n % 1_000_000);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

async fn counts(db: &impl ConnectionTrait, where_: &Criteria) -> Result<(i64, i64)> {
    let row = db.query_one_raw(stmt(format!("SELECT count(*) AS total, count(*)-count(confirmed_at) AS pending FROM effective_docs d WHERE {}", where_.sql),where_.args.clone())).await.map_err(|_|READ)?.ok_or(READ)?;
    Ok((val(&row, "total")?, val(&row, "pending")?))
}

pub(crate) async fn list(mut filter: Filter) -> std::result::Result<Value, ViewError> {
    let now = Utc::now();
    let today = now.with_timezone(&local()).date_naive();
    filter.validate(today)?;
    let db = match Register::read(&data("register/ledger.sqlite3")?).await {
        Ok(db) => db,
        Err(NOT_INITIALIZED) => return Ok(json!({"initialized":false,"today":today.to_string()})),
        Err(error) => return Err(error.into()),
    };
    report(&db, filter, now, today).await.map_err(Into::into)
}

async fn report(
    db: &DatabaseConnection,
    filter: Filter,
    now: DateTime<Utc>,
    today: NaiveDate,
) -> Result<Value> {
    let trx = db.begin().await.map_err(|_| READ)?;
    let filtered = filter.criteria(&filter.basis, true)?;
    let page = filter.page.unwrap_or(1);
    let (hits, _) = counts(&trx, &filtered).await?;
    let order = if filter.view == "today" {
        "d.confirmed_at IS NOT NULL,"
    } else {
        ""
    };
    let mut args = filtered.args;
    args.extend([i64::from(PAGE).into(), i64::from((page - 1) * PAGE).into()]);
    let rows = trx.query_all_raw(stmt(format!("SELECT d.*, (SELECT group_concat(DISTINCT category) FROM effective_lines WHERE doc_id=d.id) AS categories FROM effective_docs d WHERE {} ORDER BY {order}d.{} DESC,d.id DESC LIMIT ? OFFSET ?", filtered.sql, filtered.col),args)).await.map_err(|_|READ)?;
    let rows = rows
        .iter()
        .map(|row| {
            let mut info = record(row)?;
            info["categories"] =
                json!(text(row, "categories")?.unwrap_or_else(|| "unknown".into()));
            Ok(info)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut result = json!({"initialized":true,"today":today.to_string(),"rows": rows, "hits": hits, "page":page,"page_size":PAGE,"start":filter.start,"end":filter.end});
    if filter.view == "today" {
        let all = filter.criteria("created", false)?;
        let (total, pending) = counts(&trx, &all).await?;
        let confirmed = counts(&trx, &filter.criteria("confirmed", false)?).await?.0;
        let lines = trx.query_all_raw(stmt(format!("SELECT d.id,l.category,l.qty,l.unit FROM effective_docs d LEFT JOIN effective_lines l ON l.doc_id=d.id WHERE {}", all.sql),all.args)).await.map_err(|_|READ)?;
        let mut groups = BTreeMap::<String, Group>::new();
        for row in &lines {
            let category = text(row, "category")?.unwrap_or_else(|| "unknown".into());
            let group = groups.entry(category).or_default();
            group.orders.insert(val(row, "id")?);
            match (
                text(row, "qty")?.as_deref().and_then(decimal),
                text(row, "unit")?,
            ) {
                (Some(qty), Some(unit)) if !unit.is_empty() => {
                    *group.units.entry(unit).or_default() += qty;
                }
                _ => group.missing = true,
            }
        }
        let categories = CATEGORIES.iter().map(|(key,name)| {
            let g = groups.remove(*key).unwrap_or_default();
            json!({"id":key,"name": name,"orders":g.orders.len(),"units": g.units.into_iter().map(|(u,n)|(u,quantity(n))).collect::<BTreeMap<_,_>>(),"missing":g.missing})
        }).collect::<Vec<_>>();
        result["totals"] =
            json!({"orders":total,"pending":pending,"confirmed":confirmed,"categories":categories});
    }
    let sync = trx
        .query_one_raw(stmt(
            "SELECT through,success_at,issue,skipped FROM sync WHERE id=1",
            vec![],
        ))
        .await
        .map_err(|_| READ)?
        .ok_or(READ)?;
    let success_at = text(&sync, "success_at")?;
    let issue = text(&sync, "issue")?;
    let parse = |v: &str| v.parse::<DateTime<Utc>>().ok();
    let stale = issue.is_some()
        || success_at
            .as_deref()
            .and_then(parse)
            .is_none_or(|t| (now - t).num_seconds() > 300)
        || text(&sync, "through")?
            .as_deref()
            .and_then(parse)
            .is_none_or(|t| t.with_timezone(&local()).date_naive() != today);
    result["sync"] = json!({"success_at":success_at,"issue":issue,"stale":stale,"skipped":val::<i64>(&sync,"skipped")?});
    trx.commit().await.map_err(|_| READ)?;
    Ok(result)
}

pub(crate) async fn detail(id: i64) -> std::result::Result<Value, ViewError> {
    if id <= 0 {
        return Err(ViewError::Missing);
    }
    let db = Register::read(&data("register/ledger.sqlite3")?).await?;
    let trx = db.begin().await.map_err(|_| READ)?;
    let doc = trx
        .query_one_raw(stmt(
            "SELECT * FROM effective_docs WHERE id=?",
            vec![id.into()],
        ))
        .await
        .map_err(|_| READ)?
        .ok_or(ViewError::Missing)?;
    let lines = trx
        .query_all_raw(stmt(
            "SELECT * FROM effective_lines WHERE doc_id=? ORDER BY line_id",
            vec![id.into()],
        ))
        .await
        .map_err(|_| READ)?;
    let lines = lines
        .iter()
        .map(|r| {
            let mut line = json!({});
            for col in [
                "source",
                "line_id",
                "code",
                "name",
                "qty",
                "unit",
                "category",
                "category_override",
            ] {
                line[col] = json!(text(r, col)?);
            }
            Ok(line)
        })
        .collect::<Result<Vec<_>>>()?;
    let revision = confirm_revision(&trx, id).await?;
    let audit = trx.query_all_raw(stmt("SELECT at,actor,action,before,after FROM audit WHERE doc_id=? ORDER BY id DESC LIMIT 100",vec![id.into()])).await.map_err(|_|READ)?;
    let audit = audit
        .iter()
        .map(|r| {
            let mut item = json!({});
            for col in ["at", "actor", "action", "before", "after"] {
                item[col] = json!(text(r, col)?);
            }
            Ok(item)
        })
        .collect::<Result<Vec<_>>>()?;
    trx.commit().await.map_err(|_| READ)?;
    Ok(json!({"doc":record(&doc)?,"lines":lines,"audit":audit,"confirmation_revision":revision}))
}

const ACTOR: &str = "Acumen 本机控制台";

async fn confirm_revision(db: &impl ConnectionTrait, doc: i64) -> Result<Option<i64>> {
    let row = db
        .query_one_raw(stmt(
            "SELECT max(id) AS rev FROM audit WHERE doc_id=? AND action IN ('confirm','undo')",
            vec![doc.into()],
        ))
        .await
        .map_err(|_| READ)?
        .ok_or(READ)?;
    val(&row, "rev")
}

async fn audit(
    db: &impl ConnectionTrait,
    doc: Option<i64>,
    action: &str,
    before: Option<Value>,
    after: Option<Value>,
    time: &str,
) -> Result<()> {
    db.execute_raw(stmt(
        "INSERT INTO audit(doc_id,at,actor,action,before,after) VALUES(?,?,?,?,?,?)",
        vec![
            doc.into(),
            time.into(),
            ACTOR.into(),
            action.into(),
            before.map(|v| v.to_string()).into(),
            after.map(|v| v.to_string()).into(),
        ],
    ))
    .await
    .map_err(|_| READ)?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Confirmation {
    confirmed: bool,
    revision: Option<i64>,
}

pub(crate) async fn confirm(
    id: i64,
    change: Confirmation,
) -> std::result::Result<Value, ViewError> {
    let db = Register::open(&data("register/ledger.sqlite3")?).await?;
    update_confirmation(&db.0, id, change).await
}

async fn update_confirmation(
    db: &DatabaseConnection,
    id: i64,
    change: Confirmation,
) -> std::result::Result<Value, ViewError> {
    let txn = db.begin().await.map_err(|_| READ)?;
    let row = txn
        .query_one_raw(stmt(
            "SELECT confirmed_at,confirmed_by FROM docs WHERE id=?",
            vec![id.into()],
        ))
        .await
        .map_err(|_| READ)?
        .ok_or(ViewError::Missing)?;
    let previous = text(&row, "confirmed_at")?;
    if confirm_revision(&txn, id).await? != change.revision {
        return Err(ViewError::Conflict);
    }
    if previous.is_some() != change.confirmed {
        let now = utc(Utc::now());
        let before = if let Some(at) = previous {
            Some(json!({"confirmed_at":at,"confirmed_by":text(&row,"confirmed_by")?}))
        } else {
            None
        };
        let after = change
            .confirmed
            .then(|| json!({"confirmed_at":now,"confirmed_by":ACTOR}));
        txn.execute_raw(stmt(
            "UPDATE docs SET confirmed_at=?,confirmed_by=? WHERE id=?",
            vec![
                change.confirmed.then_some(now.as_str()).into(),
                change.confirmed.then_some(ACTOR).into(),
                id.into(),
            ],
        ))
        .await
        .map_err(|_| READ)?;
        audit(
            &txn,
            Some(id),
            if change.confirmed { "confirm" } else { "undo" },
            before,
            after,
            &now,
        )
        .await?;
    }
    txn.commit().await.map_err(|_| READ)?;
    Ok(json!({"confirmed":change.confirmed}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LineEdit {
    line_id: String,
    code: String,
    name: String,
    qty: String,
    unit: String,
    category_override: String,
}

fn clean(input: &str, max: usize) -> Result<Option<&str>> {
    let input = input.trim();
    if input.chars().count() > max || input.contains(char::is_control) {
        return Err(FILTER);
    }
    Ok((!input.is_empty()).then_some(input))
}

fn category(input: &str, allow_unknown: bool) -> Result<Option<&str>> {
    if input.is_empty() {
        return Ok(None);
    }
    if (!allow_unknown && input == "unknown") || !CATEGORIES.iter().any(|(id, _)| *id == input) {
        return Err(FILTER);
    }
    Ok(Some(input))
}

pub(crate) async fn put_line(id: i64, change: LineEdit) -> std::result::Result<Value, ViewError> {
    let line = clean(&change.line_id, 72)?.ok_or(FILTER)?;
    let code = clean(&change.code, 128)?;
    let name = clean(&change.name, 128)?;
    let unit = clean(&change.unit, 24)?;
    let qty = clean(&change.qty, 24)?;
    let override_ = category(&change.category_override, true)?;
    if (code.is_none() && name.is_none()) || qty.is_some_and(|q| decimal(q).is_none()) {
        return Err(FILTER.into());
    }
    let db = Register::open(&data("register/ledger.sqlite3")?).await?;
    let txn = db.0.begin().await.map_err(|_| READ)?;
    if txn
        .query_one_raw(stmt("SELECT id FROM docs WHERE id=?", vec![id.into()]))
        .await
        .map_err(|_| READ)?
        .is_none()
    {
        return Err(ViewError::Missing);
    }
    let old = txn
        .query_one_raw(stmt(
            "SELECT * FROM lines WHERE doc_id=? AND line_id=?",
            vec![id.into(), line.into()],
        ))
        .await
        .map_err(|_| READ)?;
    let before = if let Some(row) = old {
        if text(&row, "source")?.as_deref() != Some("manual") {
            return Err(ViewError::Conflict);
        }
        Some(
            json!({"line_id":line,"code":text(&row,"code")?,"name":text(&row,"name")?,"qty":text(&row,"qty")?,"unit":text(&row,"unit")?,"category_override":text(&row,"category_override")?}),
        )
    } else {
        None
    };
    let after = json!({"line_id":line,"code":code,"name":name,"qty":qty,"unit":unit,"category_override":override_});
    if before.as_ref() != Some(&after) {
        txn.execute_raw(stmt("INSERT INTO lines VALUES (?,?,'manual',?,?,?,?,?) ON CONFLICT(doc_id,line_id) DO UPDATE SET \
            code=excluded.code,name=excluded.name,qty=excluded.qty,unit=excluded.unit,category_override=excluded.category_override WHERE lines.source='manual'",
            vec![id.into(), line.into(), code.into(), name.into(), qty.into(), unit.into(), override_.into()]))
            .await.map_err(|_| READ)?;
        audit(
            &txn,
            Some(id),
            "line",
            before,
            Some(after),
            &utc(Utc::now()),
        )
        .await?;
    }
    txn.commit().await.map_err(|_| READ)?;
    Ok(json!({"saved":true}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Mapping {
    kind: String,
    value: String,
    category: String,
}

pub(crate) async fn map_category(change: Mapping) -> std::result::Result<Value, ViewError> {
    let key = clean(&change.value, 128)?.ok_or(FILTER)?;
    let category = category(&change.category, false)?;
    let kind = change.kind.as_str();
    if !matches!(kind, "code" | "alias") {
        return Err(FILTER.into());
    }
    let db = Register::open(&data("register/ledger.sqlite3")?).await?;
    let txn = db.0.begin().await.map_err(|_| READ)?;
    let before = txn
        .query_one_raw(stmt(
            "SELECT category FROM mappings WHERE kind=? AND value=?",
            vec![kind.into(), key.into()],
        ))
        .await
        .map_err(|_| READ)?
        .as_ref()
        .map(|row| text(row, "category"))
        .transpose()?
        .flatten();
    if before.as_deref() != category {
        if let Some(category) = category {
            txn.execute_raw(stmt("INSERT INTO mappings VALUES (?,?,?) ON CONFLICT(kind,value) DO UPDATE SET category=excluded.category",
                vec![kind.into(), key.into(), category.into()])).await.map_err(|_| READ)?;
        } else {
            txn.execute_raw(stmt(
                "DELETE FROM mappings WHERE kind=? AND value=?",
                vec![kind.into(), key.into()],
            ))
            .await
            .map_err(|_| READ)?;
        }
        let entry = |c: &str| json!({"mapping_kind":kind,"value":key,"category":c});
        audit(
            &txn,
            None,
            "mapping",
            before.as_deref().map(entry),
            category.map(entry),
            &utc(Utc::now()),
        )
        .await?;
    }
    txn.commit().await.map_err(|_| READ)?;
    Ok(json!({"saved":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::Database;

    #[tokio::test]
    async fn local_confirmation_is_audited_and_old_undo_cannot_win() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_unprepared(include_str!("../../../ledger/schema.sql"))
            .await
            .unwrap();
        db.execute_unprepared("INSERT INTO docs(id,source,source_key,first_seen_at,warehouse_state) VALUES (1,'warehouse','demo','2000-01-01T00:00:00Z','pending')").await.unwrap();
        update_confirmation(
            &db,
            1,
            Confirmation {
                confirmed: true,
                revision: None,
            },
        )
        .await
        .unwrap();
        let rev = confirm_revision(&db, 1).await.unwrap();
        assert!(rev.is_some());
        assert!(matches!(
            update_confirmation(
                &db,
                1,
                Confirmation {
                    confirmed: false,
                    revision: None
                }
            )
            .await,
            Err(ViewError::Conflict)
        ));
        update_confirmation(
            &db,
            1,
            Confirmation {
                confirmed: false,
                revision: rev,
            },
        )
        .await
        .unwrap();
        let row = db.query_one_raw(stmt("SELECT confirmed_at,warehouse_state,(SELECT count(*) FROM audit) AS events FROM docs", vec![])).await.unwrap().unwrap();
        assert!(text(&row, "confirmed_at").unwrap().is_none());
        assert_eq!(
            text(&row, "warehouse_state").unwrap().as_deref(),
            Some("pending")
        );
        assert_eq!(val::<i64>(&row, "events").unwrap(), 2);
    }

    #[tokio::test]
    async fn native_register_report_uses_shanghai_and_exact_units() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_unprepared(include_str!("../../../ledger/schema.sql"))
            .await
            .unwrap();
        db.execute_unprepared("INSERT INTO docs(id,source,source_key,doc_no,created_at,first_seen_at) VALUES \
            (1,'manual','demo-1','DEMO','2026-11-23T16:00:00Z','2026-11-23T16:10:00Z'), \
            (2,'manual','demo-2','DEMO-OLD','2026-11-23T15:59:59Z','2026-11-23T16:10:00Z'); \
            INSERT INTO lines VALUES(1,'1','manual','DEMO-A',NULL,'1.02','件','door'),\
            (1,'2','manual','DEMO-B',NULL,'0.004','件','door'),(1,'3','manual','DEMO-C',NULL,'2','套','rear-front');")
            .await.unwrap();
        let now: DateTime<Utc> = "2026-11-23T16:20:00Z".parse().unwrap();
        let day = now.with_timezone(&local()).date_naive();
        let mut f = Filter::default();
        f.validate(day).unwrap();
        let r = report(&db, f, now, day).await.unwrap();
        assert_eq!(r["totals"]["orders"], 1);
        assert_eq!(r["totals"]["categories"][0]["units"]["件"], "1.024");
        assert_eq!(r["totals"]["categories"][1]["units"]["套"], "2");
        assert_eq!(r["totals"]["pending"], 1);
        assert_eq!(r["sync"]["stale"], true);
    }
}
