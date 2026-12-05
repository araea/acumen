//! Private, local SQLite handoff. Only a fully validated scan can call `save`.
use super::{Failure, Result, digest, warehouse::Scan};
use chrono::{DateTime, SecondsFormat, Utc};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement,
    TransactionTrait,
};
use std::{path::Path, time::Duration};

pub(super) const ERROR: Failure = Failure("台账数据库不可写或未初始化");
pub(super) const NOT_INITIALIZED: Failure = Failure("本机台账尚未初始化");
const VERSION: i32 = 1;
const SCHEMA: &str = include_str!("../../../ledger/schema.sql");

pub(super) struct Register(pub(super) DatabaseConnection);

// Additive extension: legacy v1 readers and the backup/restore tool still use the same database.
const SHIFT_OUTBOX: &str = "CREATE TABLE IF NOT EXISTS gles_shift_outbox (\
    shift_end TEXT PRIMARY KEY, target_hash TEXT NOT NULL,\
    outcome TEXT NOT NULL CHECK(outcome IN ('in_flight','sent','not_sent'))) WITHOUT ROWID";

pub(super) fn utc(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl Register {
    async fn connect(path: &Path, mode: &str) -> Result<DatabaseConnection> {
        let meta = tokio::fs::symlink_metadata(path).await.map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                NOT_INITIALIZED
            } else {
                ERROR
            }
        })?;
        let parent = tokio::fs::symlink_metadata(path.parent().ok_or(ERROR)?)
            .await
            .map_err(|_| ERROR)?;
        if !meta.is_file() || !parent.is_dir() {
            return Err(ERROR);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if (meta.permissions().mode() | parent.permissions().mode()) & 0o077 != 0 {
                return Err(ERROR);
            }
        }
        let path = reqwest::Url::from_file_path(path).map_err(|_| ERROR)?;
        let url = format!("sqlite{}?mode={mode}", &path.as_str()[4..]);
        let mut options = ConnectOptions::new(url);
        options
            .max_connections(1)
            .sqlx_logging(false)
            .connect_timeout(Duration::from_secs(4))
            .acquire_timeout(Duration::from_secs(6));
        Database::connect(options).await.map_err(|_| ERROR)
    }

    async fn version(db: &DatabaseConnection) -> Result<i32> {
        db.query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA user_version",
        ))
        .await
        .map_err(|_| ERROR)?
        .ok_or(ERROR)?
        .try_get("", "user_version")
        .map_err(|_| ERROR)
    }

    async fn checked(path: &Path, mode: &str) -> Result<DatabaseConnection> {
        let db = Self::connect(path, mode).await?;
        match Self::version(&db).await? {
            VERSION => Ok(db),
            0 => Err(NOT_INITIALIZED),
            _ => Err(Failure("台账数据库版本不受支持")),
        }
    }

    pub async fn open(path: &Path) -> Result<Self> {
        let db = Self::checked(path, "rw").await?;
        db.execute_unprepared("PRAGMA synchronous=FULL")
            .await
            .map_err(|_| ERROR)?;
        Ok(Self(db))
    }

    pub async fn claim_shift(&self, end: DateTime<Utc>, target: &str) -> Result<bool> {
        self.0
            .execute_unprepared(SHIFT_OUTBOX)
            .await
            .map_err(|_| ERROR)?;
        // Both same-target duplicates and a changed target for this shift are blocked.
        self.0.execute_raw(Statement::from_sql_and_values(DbBackend::Sqlite,
            "INSERT INTO gles_shift_outbox VALUES (?,?,'in_flight') ON CONFLICT(shift_end) DO NOTHING",
            [utc(end).into(), target.into()]))
            .await.map(|row| row.rows_affected() == 1).map_err(|_| ERROR)
    }

    pub async fn finish_shift(&self, end: DateTime<Utc>, target: &str, sent: bool) -> Result<()> {
        self.0.execute_raw(Statement::from_sql_and_values(DbBackend::Sqlite,
            "UPDATE gles_shift_outbox SET outcome=? WHERE shift_end=? AND target_hash=? AND outcome='in_flight'",
            [(if sent { "sent" } else { "not_sent" }).into(), utc(end).into(), target.into()]))
            .await.map_err(|_| ERROR)?;
        Ok(())
    }

    pub async fn read(path: &Path) -> Result<DatabaseConnection> {
        Self::checked(path, "ro").await
    }

    pub async fn init(path: &Path) -> Result<()> {
        let dir = path.parent().ok_or(ERROR)?;
        let mut builder = tokio::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(dir).await.map_err(|_| ERROR)?;
        let meta = tokio::fs::symlink_metadata(dir).await.map_err(|_| ERROR)?;
        if !meta.is_dir() {
            return Err(ERROR);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(ERROR);
            }
        }
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(path).await {
            Ok(_) => (),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(ERROR),
        }
        let db = Self::connect(path, "rw").await?;
        match Self::version(&db).await? {
            VERSION => Ok(()),
            0 => {
                db.execute_unprepared("PRAGMA journal_mode=WAL")
                    .await
                    .map_err(|_| ERROR)?;
                db.execute_unprepared(SCHEMA).await.map_err(|_| ERROR)?;
                Ok(())
            }
            _ => Err(Failure("台账数据库版本不受支持")),
        }
    }

    pub async fn through(&self, scope: &str) -> Result<Option<DateTime<Utc>>> {
        let row = self
            .0
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT scope,through FROM sync WHERE id=1",
            ))
            .await
            .map_err(|_| ERROR)?
            .ok_or(ERROR)?;
        let saved: Option<String> = row.try_get("", "scope").map_err(|_| ERROR)?;
        if saved.as_deref().is_some_and(|s| s != scope) {
            return Err(Failure("当前仓库与台账已登记的仓库不一致"));
        }
        let through: Option<String> = row.try_get("", "through").map_err(|_| ERROR)?;
        through.map(|t| t.parse().map_err(|_| ERROR)).transpose()
    }

    pub async fn failure(&self, reason: Failure) -> Result<()> {
        // Callers pass only static, non-sensitive error messages, never SQL/HTTP error details.
        self.0
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "UPDATE sync SET attempt_at=?,issue=? WHERE id=1",
                [utc(Utc::now()).into(), reason.0.into()],
            ))
            .await
            .map_err(|_| ERROR)?;
        Ok(())
    }

    pub async fn save(&self, scope: &str, through: DateTime<Utc>, scan: &Scan) -> Result<()> {
        let txn = self.0.begin().await.map_err(|_| ERROR)?;
        let at = utc(Utc::now());
        let skip = scan.missing_ids + scan.heads.values().filter(|h| h.is_none()).count();
        let sync = txn
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                "UPDATE sync SET scope=?,through=?,success_at=?,attempt_at=?,issue=NULL,skipped=? \
             WHERE id=1 AND (scope IS NULL OR scope=?) AND (through IS NULL OR through<=?)",
                [
                    scope.into(),
                    utc(through).into(),
                    at.clone().into(),
                    at.clone().into(),
                    (skip as i64).into(),
                    scope.into(),
                    utc(through).into(),
                ],
            ))
            .await
            .map_err(|_| ERROR)?;
        if sync.rows_affected() != 1 {
            return Err(ERROR);
        }
        for (id, head) in &scan.heads {
            let Some(head) = head else { continue };
            let key = digest(&format!("{scope}:{id}"));
            // Legacy shipped rows have no verified observation timestamp. Do not assign
            // them the time of an upgrade or re-scan as if they were newly shipped.
            let newly_verified = head.state == "shipped"
                && txn
                    .query_one_raw(Statement::from_sql_and_values(
                        DbBackend::Sqlite,
                        "SELECT 1 FROM docs WHERE source_key=? AND warehouse_state='shipped'",
                        [key.clone().into()],
                    ))
                    .await
                    .map_err(|_| ERROR)?
                    .is_none();
            txn.execute_raw(Statement::from_sql_and_values(DbBackend::Sqlite,
                "INSERT INTO docs(source,source_key,server_id,kanban,supplier,kind,created_at,demand_at, \
                 first_seen_at,last_seen_at,warehouse_state,outbound_code) VALUES('warehouse',?,?,?,?,?,?,?,?,?,?,?) \
                 ON CONFLICT(source_key) DO UPDATE SET \
                 kanban=coalesce(excluded.kanban,docs.kanban),supplier=excluded.supplier,kind=excluded.kind, \
                 created_at=coalesce(excluded.created_at,docs.created_at),demand_at=coalesce(excluded.demand_at,docs.demand_at), \
                 last_seen_at=excluded.last_seen_at,warehouse_state=CASE WHEN docs.warehouse_state='shipped' \
                 THEN 'shipped' ELSE excluded.warehouse_state END,outbound_code=excluded.outbound_code",
                [key.clone().into(), id.clone().into(), head.kanban.clone().into(),
                 head.supplier.clone().into(), head.kind.clone().into(), head.created.map(utc).into(),
                 head.demand.map(utc).into(), at.clone().into(), at.clone().into(), head.state.into(),
                 head.outbound_code.clone().into()]))
                .await.map_err(|_| ERROR)?;
            if newly_verified {
                txn.execute_raw(Statement::from_sql_and_values(DbBackend::Sqlite,
                    "INSERT INTO audit(doc_id,at,actor,action,after) SELECT id,?,'GLES','warehouse_shipped',? FROM docs WHERE source_key=?",
                    [at.clone().into(), r#"{"warehouse_state":"shipped"}"#.into(), key.into()]))
                    .await.map_err(|_| ERROR)?;
            }
        }
        txn.commit().await.map_err(|_| ERROR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::gles::warehouse::Head;

    #[cfg(unix)]
    #[tokio::test]
    async fn disk_database_can_be_reopened_without_duplicate_heads() {
        use std::os::unix::fs::DirBuilderExt;
        use std::time::{SystemTime, UNIX_EPOCH};
        let dir = std::env::temp_dir().join(format!(
            "ledger-test-{} {}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Cleanup(dir);
        let path = dir.0.join("a # b.sqlite3");
        assert!(Register::open(&path).await.is_err());
        Register::init(&path).await.unwrap();
        Register::init(&path).await.unwrap();
        let view = Register::read(&path).await.unwrap();
        assert!(view.execute_unprepared("DELETE FROM docs").await.is_err());
        view.close().await.unwrap();
        let mut scan = Scan::default();
        scan.heads.insert(
            "42".into(),
            Some(Head {
                kanban: None,
                supplier: "示例".into(),
                kind: "SOG".into(),
                created: None,
                demand: None,
                state: "pending",
                outbound_code: None,
            }),
        );
        let t = Utc::now();
        let reg = Register::open(&path).await.unwrap();
        reg.save("demo", t, &scan).await.unwrap();
        reg.0.close().await.unwrap();
        let reg = Register::open(&path).await.unwrap();
        reg.save("demo", t, &scan).await.unwrap();
        scan.heads.get_mut("42").unwrap().as_mut().unwrap().kind = "invalid kind".into();
        assert!(
            reg.save("demo", t + chrono::Duration::minutes(1), &scan)
                .await
                .is_err()
        );
        assert_eq!(
            reg.through("demo").await.unwrap().unwrap().timestamp(),
            t.timestamp()
        );
        let row = reg
            .0
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT count(*) AS total,max(kind) AS kind FROM docs",
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.try_get::<i32>("", "total").unwrap(), 1);
        assert_eq!(row.try_get::<String>("", "kind").unwrap(), "SOG");
        // A subsequent complete but empty pending list is not evidence of shipping/deletion.
        reg.save("demo", t + chrono::Duration::minutes(2), &Scan::default())
            .await
            .unwrap();
        let row = reg
            .0
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT warehouse_state FROM docs",
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.try_get::<String>("", "warehouse_state").unwrap(),
            "pending"
        );
        reg.0.close().await.unwrap();
    }

    #[tokio::test]
    async fn commits_complete_batches_only_and_preserves_local_changes() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_unprepared(include_str!("../../../ledger/schema.sql"))
            .await
            .unwrap();
        let reg = Register(db);
        let mut scan = Scan::default();
        scan.heads.insert(
            "101".into(),
            Some(Head {
                kanban: Some("KB200001010001".into()),
                supplier: "示例".into(),
                kind: "SOG".into(),
                created: None,
                demand: None,
                state: "pending",
                outbound_code: Some("0".into()),
            }),
        );
        let t = Utc::now();
        reg.save("demo", t, &scan).await.unwrap();
        reg.0
            .execute_unprepared(
                "UPDATE docs SET confirmed_at='2000-01-01T00:00:00Z',confirmed_by='demo'; \
            INSERT INTO lines(doc_id,line_id,source,code) VALUES(1,'paper-01','manual','DEMO');",
            )
            .await
            .unwrap();
        reg.save("demo", t, &scan).await.unwrap();
        assert!(reg.save("other", t, &scan).await.is_err());
        reg.failure(Failure("仓库分页不完整")).await.unwrap();
        assert_eq!(
            reg.through("demo").await.unwrap().unwrap().timestamp(),
            t.timestamp()
        );
        let res = reg.0.query_one_raw(Statement::from_string(DbBackend::Sqlite,
            "SELECT count(*) AS total, max(confirmed_by) AS actor,(SELECT count(*) FROM lines) AS lines FROM docs"))
            .await.unwrap().unwrap();
        assert_eq!(res.try_get::<i32>("", "total").unwrap(), 1);
        assert_eq!(res.try_get::<i32>("", "lines").unwrap(), 1);
        assert_eq!(res.try_get::<String>("", "actor").unwrap(), "demo");
    }
}
