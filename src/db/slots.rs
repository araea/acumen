//! 收到过消息的十分钟格子（`message_slots`）。
//!
//! 潜水判定要回答「机器人哪些时候在线」：原始消息里每十分钟有没有一条，
//! 比看群成员的最后发言更可靠——群安静不等于机器人掉线。但直接
//! `SELECT DISTINCT time / 600 FROM message_records` 要扫几百万行，
//! 每次查潜水、复核入群留档都要多等近一秒。
//!
//! 这里把格子单独存一张只增不改的小表：260 万条消息、两三个月也只落一万多行。
//! 消息入库的同一个事务里 `INSERT OR IGNORE` 一格，查询只读这万来行。
//! 格子按 Unix 秒 / 600 编号，与「本地日」无关，跨时区也一致。

use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, FromQueryResult, Statement};

use crate::info;

const LOG_TARGET: &str = "Database/Slots";

/// 一格多少秒。潜水侧按十分钟看「有没有断」，这里沿用同一个口径。
const SLOT_SECONDS: i64 = 600;

/// 建表；首次升级时用原始消息回填一遍（只在表为空且已有消息时做）。
pub async fn init(db: &DatabaseConnection) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    db.execute_raw(Statement::from_string(
        backend,
        "CREATE TABLE IF NOT EXISTS message_slots (\
           slot INTEGER PRIMARY KEY\
         ) WITHOUT ROWID"
            .to_owned(),
    ))
    .await?;

    let existing = scalar(db, "SELECT COUNT(*) AS c FROM message_slots").await?;
    if existing == 0 && table_exists(db, "message_records").await? {
        let records = scalar(db, "SELECT COUNT(*) AS c FROM message_records").await?;
        if records > 0 {
            let started = std::time::Instant::now();
            db.execute_raw(Statement::from_string(
                backend,
                "INSERT OR IGNORE INTO message_slots (slot) \
                 SELECT DISTINCT time / 600 FROM message_records WHERE time > 0"
                    .to_owned(),
            ))
            .await?;
            info!(
                target: LOG_TARGET,
                "已从原始消息回填十分钟格子（{} 条，耗时 {:?}）",
                records,
                started.elapsed()
            );
        }
    }
    Ok(())
}

/// 与消息写入同事务记一格。时间为 0（实现端没给）的消息不记。
pub async fn record<C>(txn: &C, time: i64) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    if time <= 0 {
        return Ok(());
    }
    txn.execute_raw(Statement::from_sql_and_values(
        txn.get_database_backend(),
        "INSERT OR IGNORE INTO message_slots (slot) VALUES (?)",
        vec![(time / SLOT_SECONDS).into()],
    ))
    .await?;
    Ok(())
}

/// `since` 之后的格子（Unix 秒 / 600，升序）。
pub async fn since(db: &DatabaseConnection, since: i64) -> Result<Vec<i64>, DbErr> {
    #[derive(FromQueryResult)]
    struct Slot {
        slot: i64,
    }
    let rows = Slot::find_by_statement(Statement::from_sql_and_values(
        db.get_database_backend(),
        "SELECT slot FROM message_slots WHERE slot >= ? ORDER BY slot",
        vec![(since / SLOT_SECONDS).into()],
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|row| row.slot).collect())
}

/// 丢掉早于 `before` 的格子，跟原始消息的保留期一起收。
pub async fn prune(db: &DatabaseConnection, before: i64) -> Result<u64, DbErr> {
    let result = db
        .execute_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "DELETE FROM message_slots WHERE slot < ?",
            vec![(before / SLOT_SECONDS).into()],
        ))
        .await?;
    Ok(result.rows_affected())
}

async fn table_exists(db: &DatabaseConnection, name: &str) -> Result<bool, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "SELECT COUNT(*) AS c FROM sqlite_master WHERE type = 'table' AND name = ?",
            vec![name.into()],
        ))
        .await?;
    Ok(row.is_some_and(|row| row.try_get::<i64>("", "c").unwrap_or(0) > 0))
}

async fn scalar(db: &DatabaseConnection, sql: &str) -> Result<i64, DbErr> {
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            sql.to_owned(),
        ))
        .await?;
    match row {
        Some(row) => row.try_get::<i64>("", "c"),
        None => Ok(0),
    }
}
