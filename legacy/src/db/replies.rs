//! 回复记录表（`message_replies`）：谁回复了谁的消息。
//!
//! `message_records.is_reply` 只说明「这条是回复」，不知道回的是谁——「被回复排行榜」
//! 要的正是原消息的作者。回复段里只有被引消息的 ID（`<quote id="…"/>`），所以 recorder
//! 在入库时按 ID 查一次原作者，查到了就在同一事务里记一行；原消息不在库里
//! （实现端没给、已被保留期清掉）就不记，不猜。
//!
//! 查询在 [`super::interactions`]，与艾特榜共用一套口径：一条消息算一次，
//! 机器人两侧都不进榜。

use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};

/// 建表与索引。recorder 初始化时调用。
pub async fn init(db: &DatabaseConnection) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let stmts = [
        r"CREATE TABLE IF NOT EXISTS message_replies (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            platform    TEXT    NOT NULL DEFAULT '',
            self_id     TEXT    NOT NULL DEFAULT '',
            guild_id    TEXT    NOT NULL DEFAULT '',
            guild_name  TEXT    NOT NULL DEFAULT '',
            message_id  TEXT    NOT NULL DEFAULT '',
            atter_id    TEXT    NOT NULL DEFAULT '',
            atte_id     TEXT    NOT NULL DEFAULT '',
            time        INTEGER NOT NULL DEFAULT 0
        )",
        "CREATE INDEX IF NOT EXISTS idx_replies_guild_time ON message_replies (guild_id, time)",
        "CREATE INDEX IF NOT EXISTS idx_replies_atte ON message_replies (atte_id, time)",
        "CREATE INDEX IF NOT EXISTS idx_replies_atter ON message_replies (atter_id, time)",
    ];
    for sql in stmts {
        db.execute_raw(Statement::from_string(backend, sql.to_owned()))
            .await?;
    }
    Ok(())
}

/// 一次入库的一条回复。`atte_id` 是原消息的作者。
pub struct ReplyRow {
    pub guild_id: String,
    pub guild_name: String,
    pub message_id: String,
    pub atter_id: String,
    pub atte_id: String,
    pub time: i64,
}

/// 与消息记录同事务写入。一条消息只回一条，目标认不出就不记。
pub async fn insert<C>(
    txn: &C,
    platform: &str,
    self_id: &str,
    row: Option<&ReplyRow>,
) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    let Some(row) = row.filter(|row| !row.atte_id.is_empty()) else {
        return Ok(());
    };
    txn.execute_raw(Statement::from_sql_and_values(
        txn.get_database_backend(),
        r"INSERT INTO message_replies
          (platform, self_id, guild_id, guild_name, message_id, atter_id, atte_id, time)
          VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        [
            platform.into(),
            self_id.into(),
            row.guild_id.clone().into(),
            row.guild_name.clone().into(),
            row.message_id.clone().into(),
            row.atter_id.clone().into(),
            row.atte_id.clone().into(),
            row.time.into(),
        ],
    ))
    .await?;
    Ok(())
}
