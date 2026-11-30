//! 艾特记录表（`message_mentions`）：谁在什么时候 @ 了谁。
//!
//! `message_records` 只存一条消息里有没有 @、有几个（`has_at` / `at_count`），
//! 存不下「@ 的是谁」——而「被艾特排行榜」问的恰恰是这个。本表由 recorder 在消息入库的
//! 同一事务里写入，一条 @ 记一行；@全体成员不算「别人」，不入表。
//!
//! 查询在 [`super::interactions`]：艾特与回复两张表只差表名，口径共用一份。
//! 机器人自己（`self_id`）两侧都不入榜：被 @ 是家常便饭，混进去会常年霸榜；
//! 机器人回复时 @ 群友也一样。

use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};

/// 建表与索引。recorder 初始化时调用。
pub async fn init(db: &DatabaseConnection) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let stmts = [
        r"CREATE TABLE IF NOT EXISTS message_mentions (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            platform    TEXT    NOT NULL DEFAULT '',
            self_id     TEXT    NOT NULL DEFAULT '',
            guild_id    TEXT    NOT NULL DEFAULT '',
            guild_name  TEXT    NOT NULL DEFAULT '',
            message_id  TEXT    NOT NULL DEFAULT '',
            atter_id    TEXT    NOT NULL DEFAULT '',
            atte_id     TEXT    NOT NULL DEFAULT '',
            atte_name   TEXT    NOT NULL DEFAULT '',
            time        INTEGER NOT NULL DEFAULT 0
        )",
        "CREATE INDEX IF NOT EXISTS idx_mentions_guild_time ON message_mentions (guild_id, time)",
        "CREATE INDEX IF NOT EXISTS idx_mentions_atte ON message_mentions (atte_id, time)",
        "CREATE INDEX IF NOT EXISTS idx_mentions_atter ON message_mentions (atter_id, time)",
    ];
    for sql in stmts {
        db.execute_raw(Statement::from_string(backend, sql.to_owned()))
            .await?;
    }
    Ok(())
}

/// 一次入库的一条 @。recorder 从消息段里解析出来，事务里写入。
pub struct MentionRow {
    pub guild_id: String,
    pub guild_name: String,
    pub message_id: String,
    pub atter_id: String,
    pub atte_id: String,
    pub atte_name: String,
    pub time: i64,
}

/// 与消息记录同事务写入几条 @。目标认不出（`atte_id` 空）就不记。
pub async fn insert<C>(
    txn: &C,
    platform: &str,
    self_id: &str,
    rows: &[MentionRow],
) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    for row in rows {
        if row.atte_id.is_empty() {
            continue;
        }
        txn.execute_raw(Statement::from_sql_and_values(
            txn.get_database_backend(),
            r"INSERT INTO message_mentions
              (platform, self_id, guild_id, guild_name, message_id, atter_id, atte_id, atte_name, time)
              VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            [
                platform.into(),
                self_id.into(),
                row.guild_id.clone().into(),
                row.guild_name.clone().into(),
                row.message_id.clone().into(),
                row.atter_id.clone().into(),
                row.atte_id.clone().into(),
                row.atte_name.clone().into(),
                row.time.into(),
            ],
        ))
        .await?;
    }
    Ok(())
}
