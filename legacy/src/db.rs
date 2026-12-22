#![allow(dead_code)]

use sea_orm::sqlx::sqlite::{SqliteAutoVacuum, SqliteJournalMode, SqliteSynchronous};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbErr, Statement};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::fs;

use crate::{info, warn};

pub mod activity;
pub mod bans;
pub mod entity;
pub mod interactions;
pub mod mentions;
pub mod queries;
pub mod replies;
pub mod slots;
pub mod stats;
pub mod utils;

const LOG_TARGET: &str = "Database";

/// 初始化数据库连接
pub async fn init() -> Result<DatabaseConnection, DbErr> {
    if !Path::new("data").exists() {
        let _ = fs::create_dir("data").await;
    }

    // mode=rwc 允许 读/写/创建
    let db_url = "sqlite:data/bot.db?mode=rwc";

    // 配置连接池选项
    // 注意: SQLite 为单写者模型，并发写会串行排队，过大的连接池不仅无用，
    // 还会让每个连接各自持有 page cache / prepared statement 缓存，白占内存。
    // 8 个连接已远够用；idle_timeout 会在空闲时及时回收。
    let mut opt = ConnectOptions::new(db_url);
    opt.max_connections(8)
        .min_connections(1)
        .connect_timeout(Duration::from_secs(8))
        .acquire_timeout(Duration::from_secs(8))
        .idle_timeout(Duration::from_secs(8))
        .max_lifetime(Duration::from_mins(8)); // 设置连接最大生命周期，防止长时间空闲后连接失效
    // 每条池连接都带上同一组 PRAGMA：WAL、NORMAL 同步与增量回收。
    // 走连接选项而不是连上以后再执行，保证新开的连接不会漏掉其中一条。
    opt.map_sqlx_sqlite_opts(|opts| {
        opts.journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .auto_vacuum(SqliteAutoVacuum::Incremental)
            // 整理、全量重建这类一次性大写入之后，WAL 可能比库还大；给回收后的
            // 文件设一个上限，下一次 checkpoint 会把它截到这个尺寸以内。
            .pragma("journal_size_limit", "67108864")
    });

    // 设置日志级别（可选）
    // opt.sqlx_logging(true)
    //    .sqlx_logging_level(log::LevelFilter::Debug);

    let db = Database::connect(opt).await?;
    migrate(&db).await?;
    // 在线格子与记录表无关：记录插件关着时潜水复核也要能查「哪些十分钟收到过消息」。
    slots::init(&db).await?;
    info!(target: LOG_TARGET, "连接成功: {} (WAL Mode)", db_url);

    Ok(db)
}

/// 老库的一次性结构升级：删掉每条消息的分词副本，并真正打开增量回收。
///
/// `tokens` 曾经是词云的原料，现在词云改成出图时从 `content_rich` 现切。
/// 删列在 SQLite 里会重写整张表；删完再做一次 `VACUUM`，既回收空出来的页，
/// 也把 `auto_vacuum` 从 NONE 切到 INCREMENTAL（SQLite 只允许在 VACUUM 时改它）。
/// 之后每日清理删掉的旧消息会按页归还，文件不再只涨不落。
///
/// 这一步只在老库上做一次；新库没有 `tokens` 列，直接跳过。
async fn migrate(db: &DatabaseConnection) -> Result<(), DbErr> {
    let backend = db.get_database_backend();

    if has_column(db, "message_records", "tokens").await? {
        info!(
            target: LOG_TARGET,
            "数据库升级：删除每条消息的分词副本（词云改为出图时现切）……"
        );
        let started = Instant::now();
        db.execute_raw(Statement::from_string(
            backend,
            "ALTER TABLE message_records DROP COLUMN tokens".to_owned(),
        ))
        .await?;
        info!(
            target: LOG_TARGET,
            "已删除 tokens 列，耗时 {:?}",
            started.elapsed()
        );
    }

    let mode = pragma_i64(db, "auto_vacuum").await?;
    if mode != 2 {
        info!(target: LOG_TARGET, "数据库整理并启用增量回收（只需一次，可能稍等）……");
        let started = Instant::now();
        if let Err(error) = db
            .execute_raw(Statement::from_string(backend, "VACUUM".to_owned()))
            .await
        {
            // 整理失败不影响读写；下次启动还会再试。
            warn!(
                target: LOG_TARGET,
                "数据库整理没有完成（{error}），继续启动；下次会再试"
            );
        } else {
            info!(
                target: LOG_TARGET,
                "数据库整理完成，耗时 {:?}",
                started.elapsed()
            );
            // VACUUM 会把整库写进 WAL；不显式收一次，文件可能一直停在一整个库那么大。
            checkpoint_wal(db).await;
        }
    }
    Ok(())
}

/// 把 WAL 收回到主库并截断。只用于一次性大写入之后；平时交给 SQLite 自动 checkpoint。
async fn checkpoint_wal(db: &DatabaseConnection) {
    let stmt = Statement::from_string(
        db.get_database_backend(),
        "PRAGMA wal_checkpoint(TRUNCATE)".to_owned(),
    );
    match db.query_one_raw(stmt).await {
        Ok(Some(row)) => {
            let busy = row.try_get_by_index::<i64>(0).unwrap_or(0);
            let pages = row.try_get_by_index::<i64>(2).unwrap_or(0);
            if busy != 0 {
                warn!(target: LOG_TARGET, "WAL 暂时收不干净（还有读快照），下次会再收");
            } else {
                info!(target: LOG_TARGET, "WAL 已收回，{} 页", pages);
            }
        }
        Ok(None) => {}
        Err(error) => warn!(target: LOG_TARGET, "WAL 回收失败: {error}"),
    }
}

/// `message_records` 上有没有某一列。表还不存在（首次启动）也返回 false。
async fn has_column(db: &DatabaseConnection, table: &str, column: &str) -> Result<bool, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!("PRAGMA table_info({table})"),
        ))
        .await?;
    Ok(rows.iter().any(|row| {
        row.try_get::<String>("", "name")
            .is_ok_and(|name| name == column)
    }))
}

/// 读一个返回单列整数的 PRAGMA。
async fn pragma_i64(db: &DatabaseConnection, name: &str) -> Result<i64, DbErr> {
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!("PRAGMA {name}"),
        ))
        .await?;
    match row {
        Some(row) => row.try_get_by_index::<i64>(0),
        None => Ok(0),
    }
}
