//! 单头、明细与投递状态独立保存：微信掉线不阻塞仓库游标。
use super::warehouse::{Head, Line};
use anyhow::{Result, anyhow};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, QueryResult,
    Statement, TransactionTrait, Value,
};
use tokio::sync::OnceCell;

pub fn sql(s: &str, args: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Sqlite, s, args)
}
pub async fn db() -> Result<&'static DatabaseConnection> {
    static DB: OnceCell<DatabaseConnection> = OnceCell::const_new();
    DB.get_or_try_init(||async {
        let path=super::path("orders.sqlite3")?;tokio::fs::create_dir_all(path.parent().unwrap()).await?;
        let url=reqwest::Url::from_file_path(path).map_err(|_|anyhow!("台账路径无效"))?;
        let mut opt=ConnectOptions::new(format!("sqlite{}?mode=rwc",&url.as_str()[4..]));opt.max_connections(1).sqlx_logging(false);
        let db=Database::connect(opt).await?;db.execute_unprepared("PRAGMA journal_mode=WAL;CREATE TABLE IF NOT EXISTS orders(id TEXT PRIMARY KEY,created INTEGER NOT NULL,head TEXT NOT NULL,board TEXT,detail_due INTEGER NOT NULL DEFAULT 0,delivery TEXT NOT NULL,target TEXT NOT NULL);CREATE INDEX IF NOT EXISTS by_time ON orders(created);CREATE TABLE IF NOT EXISTS marker(k TEXT PRIMARY KEY,v INTEGER NOT NULL);").await?;Ok(db)
    }).await
}
pub async fn mark(k: &str) -> Result<Option<i64>> {
    Ok(db()
        .await?
        .query_one_raw(sql("SELECT v FROM marker WHERE k=?", vec![k.into()]))
        .await?
        .map(|r| r.try_get("", "v"))
        .transpose()?)
}
pub async fn save(
    heads: Vec<Head>,
    now: i64,
    from: i64,
    full: bool,
    target: &str,
    baseline: i64,
) -> Result<()> {
    let txn = db().await?.begin().await?;
    for h in heads {
        let delivery = if !target.is_empty() && h.created >= baseline {
            "ready"
        } else {
            "quiet"
        };
        txn.execute_raw(sql("INSERT INTO orders(id,created,head,delivery,target) VALUES(?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET head=excluded.head WHERE orders.head<>excluded.head",vec![h.id.clone().into(),h.created.into(),serde_json::to_string(&h)?.into(),delivery.into(),target.into()])).await?;
    }
    for (k, v) in [("through", now), ("since", baseline)] {
        txn.execute_raw(sql(
            "INSERT OR REPLACE INTO marker VALUES(?,?)",
            vec![k.into(), v.into()],
        ))
        .await?;
    }
    if full {
        txn.execute_raw(sql(
            "INSERT OR REPLACE INTO marker VALUES('coverage',?)",
            vec![from.into()],
        ))
        .await?;
        txn.execute_raw(sql(
            "DELETE FROM orders WHERE created<?",
            vec![(now - 8 * 86400).into()],
        ))
        .await?;
    }
    txn.commit().await?;
    Ok(())
}
pub async fn detail_jobs(now: i64) -> Result<Vec<Head>> {
    db().await?.query_all_raw(sql("SELECT head FROM orders WHERE detail_due<=? AND created>=? ORDER BY (delivery='ready' OR delivery='headline') DESC,board IS NULL DESC,created DESC LIMIT 6",vec![now.into(),(now-48*3600).into()])).await?.iter().map(read_head).collect()
}
pub fn read_head(r: &QueryResult) -> Result<Head> {
    Ok(serde_json::from_str(&r.try_get::<String>("", "head")?)?)
}
pub fn read_board(r: &QueryResult) -> Result<Option<Vec<Line>>> {
    Ok(r.try_get::<Option<String>>("", "board")?
        .map(|s| serde_json::from_str(&s))
        .transpose()?)
}
pub async fn save_board(id: &str, lines: Option<Vec<Line>>, now: i64, created: i64) -> Result<()> {
    let wait = match &lines {
        None => 12,
        Some(v) if v.is_empty() => 60,
        Some(_) if created > now - 300 => 90,
        Some(_) => 86400,
    };
    db().await?
        .execute_raw(sql(
            "UPDATE orders SET board=coalesce(?,board), detail_due=? WHERE id=?",
            vec![
                lines.map(|l| serde_json::to_string(&l)).transpose()?.into(),
                (now + wait).into(),
                id.into(),
            ],
        ))
        .await?;
    Ok(())
}
pub async fn detail(id: &str) -> Result<Vec<Line>> {
    let r = db()
        .await?
        .query_one_raw(sql("SELECT board FROM orders WHERE id=?", vec![id.into()]))
        .await?
        .ok_or(anyhow!("未找到排序单"))?;
    read_board(&r)?.ok_or(anyhow!("看板明细正在同步，请稍后再看"))
}
