use libsqlite3_sys as ffi;
use std::ffi::{CStr, CString};
use std::os::raw::c_int;
use std::path::Path;
use std::ptr;

#[derive(Debug, Clone)]
pub enum SqlVal {
    Null,
    Int(i64),
    Text(String),
}

impl SqlVal {
    pub fn as_str(&self) -> &str {
        match self {
            SqlVal::Text(s) => s,
            _ => "",
        }
    }
    pub fn as_i64(&self) -> i64 {
        match self {
            SqlVal::Int(n) => *n,
            SqlVal::Text(s) => s.parse().unwrap_or(0),
            SqlVal::Null => 0,
        }
    }
}

pub struct Db {
    raw: *mut ffi::sqlite3,
}
unsafe impl Send for Db {}
unsafe impl Sync for Db {}

impl Db {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let cpath = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "bad db path")?;
        let mut raw: *mut ffi::sqlite3 = ptr::null_mut();
        let flags =
            ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE | ffi::SQLITE_OPEN_FULLMUTEX;
        let rc = unsafe { ffi::sqlite3_open_v2(cpath.as_ptr(), &mut raw, flags, ptr::null()) };
        if rc != ffi::SQLITE_OK {
            let msg = if raw.is_null() {
                format!("sqlite open error {rc}")
            } else {
                let m = unsafe { CStr::from_ptr(ffi::sqlite3_errmsg(raw)) }
                    .to_string_lossy()
                    .to_string();
                unsafe { ffi::sqlite3_close(raw) };
                m
            };
            return Err(msg);
        }
        let db = Self { raw };
        db.exec("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=8000; PRAGMA foreign_keys=ON;")?;
        db.migrate()?;
        db.migrate_rest()?;
        Ok(db)
    }

    /// 打开独立的辅助数据库（如记忆索引 search.db）：启用 WAL/忙等待，但不建宿主业务表。
    pub fn open_aux(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let cpath = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "bad db path")?;
        let mut raw: *mut ffi::sqlite3 = ptr::null_mut();
        let flags =
            ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE | ffi::SQLITE_OPEN_FULLMUTEX;
        let rc = unsafe { ffi::sqlite3_open_v2(cpath.as_ptr(), &mut raw, flags, ptr::null()) };
        if rc != ffi::SQLITE_OK {
            let msg = if raw.is_null() {
                format!("sqlite open error {rc}")
            } else {
                let m = unsafe { CStr::from_ptr(ffi::sqlite3_errmsg(raw)) }
                    .to_string_lossy()
                    .to_string();
                unsafe { ffi::sqlite3_close(raw) };
                m
            };
            return Err(msg);
        }
        let db = Self { raw };
        db.exec("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=15000; PRAGMA temp_store=MEMORY;")?;
        Ok(db)
    }

    pub fn open_readonly(path: &Path) -> Result<Self, String> {
        let cpath = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "bad db path")?;
        let mut raw: *mut ffi::sqlite3 = ptr::null_mut();
        let flags = ffi::SQLITE_OPEN_READONLY | ffi::SQLITE_OPEN_FULLMUTEX;
        let rc = unsafe { ffi::sqlite3_open_v2(cpath.as_ptr(), &mut raw, flags, ptr::null()) };
        if rc != ffi::SQLITE_OK {
            return Err(format!("open readonly {} failed: rc={rc}", path.display()));
        }
        let db = Self { raw };
        let _ = db.exec("PRAGMA busy_timeout=5000;");
        Ok(db)
    }

    pub fn err(&self) -> String {
        unsafe { CStr::from_ptr(ffi::sqlite3_errmsg(self.raw)) }
            .to_string_lossy()
            .to_string()
    }

    pub fn exec(&self, sql: &str) -> Result<(), String> {
        let csql = CString::new(sql).map_err(|_| "sql contains nul")?;
        let mut errmsg: *mut std::os::raw::c_char = ptr::null_mut();
        let rc = unsafe {
            ffi::sqlite3_exec(self.raw, csql.as_ptr(), None, ptr::null_mut(), &mut errmsg)
        };
        if rc != ffi::SQLITE_OK {
            let msg = if errmsg.is_null() {
                self.err()
            } else {
                let m = unsafe { CStr::from_ptr(errmsg) }
                    .to_string_lossy()
                    .to_string();
                unsafe { ffi::sqlite3_free(errmsg as *mut _) };
                m
            };
            return Err(msg);
        }
        Ok(())
    }

    fn prepare(&self, sql: &str) -> Result<*mut ffi::sqlite3_stmt, String> {
        let csql = CString::new(sql).map_err(|_| "sql contains nul")?;
        let mut stmt: *mut ffi::sqlite3_stmt = ptr::null_mut();
        let rc = unsafe {
            ffi::sqlite3_prepare_v2(self.raw, csql.as_ptr(), -1, &mut stmt, ptr::null_mut())
        };
        if rc != ffi::SQLITE_OK {
            return Err(self.err());
        }
        Ok(stmt)
    }

    fn bind(&self, stmt: *mut ffi::sqlite3_stmt, params: &[SqlVal]) -> Result<(), String> {
        for (i, value) in params.iter().enumerate() {
            let idx = (i + 1) as c_int;
            let rc = match value {
                SqlVal::Null => unsafe { ffi::sqlite3_bind_null(stmt, idx) },
                SqlVal::Int(n) => unsafe { ffi::sqlite3_bind_int64(stmt, idx, *n) },
                SqlVal::Text(s) => {
                    let transient =
                        unsafe { std::mem::transmute::<isize, ffi::sqlite3_destructor_type>(-1) };
                    unsafe {
                        ffi::sqlite3_bind_text(
                            stmt,
                            idx,
                            s.as_ptr() as *const _,
                            s.len() as c_int,
                            transient,
                        )
                    }
                }
            };
            if rc != ffi::SQLITE_OK {
                return Err(self.err());
            }
        }
        Ok(())
    }

    pub fn execute(&self, sql: &str, params: &[SqlVal]) -> Result<i64, String> {
        let stmt = self.prepare(sql)?;
        self.bind(stmt, params)?;
        let rc = unsafe { ffi::sqlite3_step(stmt) };
        unsafe { ffi::sqlite3_finalize(stmt) };
        if rc != ffi::SQLITE_DONE && rc != ffi::SQLITE_ROW {
            return Err(self.err());
        }
        Ok(unsafe { ffi::sqlite3_changes64(self.raw) })
    }

    /// 同一 SQL 批量写入：只 prepare 一次，逐条 reset/rebind/step，调用方可在单事务里包住以消除 N 次 WAL 提交。
    pub fn execute_batch(&self, sql: &str, rows: &[Vec<SqlVal>]) -> Result<i64, String> {
        if rows.is_empty() {
            return Ok(0);
        }
        let stmt = self.prepare(sql)?;
        let mut total = 0i64;
        for params in rows {
            unsafe {
                ffi::sqlite3_reset(stmt);
                ffi::sqlite3_clear_bindings(stmt);
            }
            if let Err(e) = self.bind(stmt, params) {
                unsafe {
                    ffi::sqlite3_finalize(stmt);
                }
                return Err(e);
            }
            loop {
                let rc = unsafe { ffi::sqlite3_step(stmt) };
                if rc == ffi::SQLITE_ROW {
                    continue;
                }
                if rc == ffi::SQLITE_DONE {
                    total += unsafe { ffi::sqlite3_changes64(self.raw) };
                    break;
                }
                let msg = self.err();
                unsafe {
                    ffi::sqlite3_finalize(stmt);
                }
                return Err(msg);
            }
        }
        unsafe {
            ffi::sqlite3_finalize(stmt);
        }
        Ok(total)
    }

    pub fn query(&self, sql: &str, params: &[SqlVal]) -> Result<Vec<Vec<SqlVal>>, String> {
        let stmt = self.prepare(sql)?;
        self.bind(stmt, params)?;
        let mut rows = Vec::new();
        loop {
            let rc = unsafe { ffi::sqlite3_step(stmt) };
            if rc == ffi::SQLITE_DONE {
                break;
            }
            if rc != ffi::SQLITE_ROW {
                let msg = self.err();
                unsafe { ffi::sqlite3_finalize(stmt) };
                return Err(msg);
            }
            let cols = unsafe { ffi::sqlite3_column_count(stmt) };
            let mut row = Vec::with_capacity(cols as usize);
            for i in 0..cols {
                let ty = unsafe { ffi::sqlite3_column_type(stmt, i) };
                let value = match ty {
                    ffi::SQLITE_INTEGER => {
                        SqlVal::Int(unsafe { ffi::sqlite3_column_int64(stmt, i) })
                    }
                    ffi::SQLITE_NULL => SqlVal::Null,
                    _ => {
                        let ptr = unsafe { ffi::sqlite3_column_text(stmt, i) };
                        let len = unsafe { ffi::sqlite3_column_bytes(stmt, i) } as usize;
                        if ptr.is_null() {
                            SqlVal::Null
                        } else {
                            let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
                            SqlVal::Text(String::from_utf8_lossy(bytes).to_string())
                        }
                    }
                };
                row.push(value);
            }
            rows.push(row);
        }
        unsafe { ffi::sqlite3_finalize(stmt) };
        Ok(rows)
    }

    pub fn backup_to(&self, dest: &Path) -> Result<(), String> {
        let cpath = CString::new(dest.to_string_lossy().as_bytes()).map_err(|_| "bad dest path")?;
        let mut dst: *mut ffi::sqlite3 = ptr::null_mut();
        let flags = ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE;
        let rc = unsafe { ffi::sqlite3_open_v2(cpath.as_ptr(), &mut dst, flags, ptr::null()) };
        if rc != ffi::SQLITE_OK {
            return Err("open backup destination failed".into());
        }
        let name = CString::new("main").unwrap();
        let backup =
            unsafe { ffi::sqlite3_backup_init(dst, name.as_ptr(), self.raw, name.as_ptr()) };
        if backup.is_null() {
            unsafe { ffi::sqlite3_close(dst) };
            return Err("backup init failed".into());
        }
        let mut rc = ffi::SQLITE_OK;
        // 大库（GB 级旧 bot.db）需要持续分块复制直至 DONE；只有遇到 BUSY/LOCKED 才短暂退避重试。
        let mut busy_retries = 0u32;
        loop {
            rc = unsafe { ffi::sqlite3_backup_step(backup, 4096) };
            if rc == ffi::SQLITE_DONE {
                break;
            }
            if rc == ffi::SQLITE_OK {
                busy_retries = 0;
                continue;
            }
            if rc == ffi::SQLITE_BUSY || rc == ffi::SQLITE_LOCKED {
                busy_retries += 1;
                if busy_retries > 500 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
            break;
        }
        let finish = unsafe { ffi::sqlite3_backup_finish(backup) };
        unsafe { ffi::sqlite3_close(dst) };
        if rc == ffi::SQLITE_DONE && finish == ffi::SQLITE_OK {
            Ok(())
        } else {
            Err(format!("backup rc={rc} finish={finish}"))
        }
    }

    fn migrate(&self) -> Result<(), String> {
        self.exec(
            "CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            event_id TEXT UNIQUE,
            platform TEXT NOT NULL,
            adapter TEXT,
            login_id TEXT,
            self_id TEXT,
            channel_id TEXT NOT NULL,
            group_id TEXT,
            user_id TEXT,
            message_id TEXT,
            text TEXT,
            payload TEXT,
            timestamp INTEGER,
            received_at INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_messages_channel_time ON messages(channel_id, timestamp);
        CREATE INDEX IF NOT EXISTS idx_messages_group_time ON messages(group_id, timestamp);
        CREATE TABLE IF NOT EXISTS daily_stats (
            day TEXT NOT NULL,
            platform TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            group_id TEXT,
            user_id TEXT NOT NULL,
            count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (day, platform, channel_id, user_id)
        );",
        )?;
        Ok(())
    }

    fn ensure_column(&self, table: &str, column: &str, decl: &str) -> Result<(), String> {
        let rows = self.query(&format!("PRAGMA table_info({table})"), &[])?;
        let exists = rows
            .iter()
            .any(|r| r.get(1).map(|v| v.as_str()) == Some(column));
        if !exists {
            self.exec(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
        }
        Ok(())
    }

    fn migrate_rest(&self) -> Result<(), String> {
        self.exec(
            "CREATE TABLE IF NOT EXISTS receipts (
            receipt_id TEXT PRIMARY KEY,
            op_id TEXT,
            idem_key TEXT,
            plugin_id TEXT,
            feature TEXT,
            generation INTEGER,
            channel_id TEXT,
            group_id TEXT,
            login_id TEXT,
            platform TEXT,
            self_id TEXT,
            actor TEXT,
            call_chain TEXT,
            status TEXT,
            message_ids TEXT,
            detail TEXT,
            text TEXT,
            reply_to TEXT,
            sent_after_ms INTEGER DEFAULT 0,
            reconcile_attempts INTEGER DEFAULT 0,
            next_reconcile INTEGER DEFAULT 0,
            resolved_at INTEGER DEFAULT 0,
            dismissed_at INTEGER DEFAULT 0,
            media_kind TEXT DEFAULT '',
            media_size INTEGER DEFAULT 0,
            track_since_ms INTEGER DEFAULT 0,
            retry_payload TEXT DEFAULT '',
            retry_attempts INTEGER DEFAULT 0,
            created_at INTEGER,
            updated_at INTEGER
        );
        DROP INDEX IF EXISTS idx_receipts_op;
        CREATE INDEX IF NOT EXISTS idx_receipts_op_idx ON receipts(op_id);
        CREATE TABLE IF NOT EXISTS kv (
            feature TEXT NOT NULL,
            plugin_id TEXT NOT NULL,
            key TEXT NOT NULL,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL,
            PRIMARY KEY (feature, key)
        );
        CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            plugin_id TEXT NOT NULL,
            feature TEXT NOT NULL,
            generation INTEGER NOT NULL,
            login_id TEXT,
            platform TEXT DEFAULT '',
            adapter TEXT DEFAULT '',
            channel_id TEXT,
            payload TEXT,
            every_seconds INTEGER NOT NULL,
            next_run INTEGER NOT NULL,
            active INTEGER NOT NULL DEFAULT 1,
            last_run INTEGER DEFAULT 0,
            failures INTEGER DEFAULT 0,
            last_error TEXT DEFAULT '',
            created_at INTEGER,
            updated_at INTEGER
        );
        CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS audit (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL,
            actor TEXT,
            action TEXT NOT NULL,
            detail TEXT
        );
        ",
        )?;
        for (col, decl) in [
            ("idem_key", "TEXT"),
            ("self_id", "TEXT"),
            ("text", "TEXT"),
            ("reply_to", "TEXT"),
            ("sent_after_ms", "INTEGER DEFAULT 0"),
            ("reconcile_attempts", "INTEGER DEFAULT 0"),
            ("next_reconcile", "INTEGER DEFAULT 0"),
            ("resolved_at", "INTEGER DEFAULT 0"),
            ("dismissed_at", "INTEGER DEFAULT 0"),
            ("media_kind", "TEXT DEFAULT ''"),
            ("media_size", "INTEGER DEFAULT 0"),
            ("track_since_ms", "INTEGER DEFAULT 0"),
            ("retry_payload", "TEXT DEFAULT ''"),
            ("retry_attempts", "INTEGER DEFAULT 0"),
        ] {
            self.ensure_column("receipts", col, decl)?;
        }
        // 一次性回执活跃集部分索引迁移：以 sqlite_master 索引定义幂等判断，不写 meta 表以免干扰迁移行数核验。
        let need_receipt_idx = self.query(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'idx_receipts_active_failed'",
            &[],
        ).ok().and_then(|r| r.first().and_then(|r0| r0.first()).map(|v| v.as_str().to_string()))
            .map(|sql| !sql.contains("dismissed_at = 0") || sql.contains("COALESCE"))
            .unwrap_or(true);
        if need_receipt_idx {
            self.exec("UPDATE receipts SET dismissed_at = 0 WHERE dismissed_at IS NULL; UPDATE receipts SET next_reconcile = 0 WHERE next_reconcile IS NULL;")?;
            self.exec("DROP INDEX IF EXISTS idx_receipts_active_failed; DROP INDEX IF EXISTS idx_receipts_dismissed_failed; DROP INDEX IF EXISTS idx_receipts_active_pending; DROP INDEX IF EXISTS idx_receipts_due_reconcile;")?;
            self.exec("CREATE INDEX idx_receipts_active_failed ON receipts(created_at DESC) WHERE status = 'failed' AND dismissed_at = 0; CREATE INDEX idx_receipts_dismissed_failed ON receipts(dismissed_at DESC) WHERE status = 'failed' AND dismissed_at > 0; CREATE INDEX idx_receipts_active_pending ON receipts(created_at ASC) WHERE status IN ('pending', 'unknown') AND dismissed_at = 0; CREATE INDEX idx_receipts_due_reconcile ON receipts(next_reconcile ASC) WHERE status IN ('pending', 'unknown') AND dismissed_at = 0;")?;
            self.exec("ANALYZE receipts")?;
        }
        for (col, decl) in [
            ("last_run", "INTEGER DEFAULT 0"),
            ("failures", "INTEGER DEFAULT 0"),
            ("last_error", "TEXT DEFAULT ''"),
            ("platform", "TEXT DEFAULT ''"),
            ("adapter", "TEXT DEFAULT ''"),
        ] {
            self.ensure_column("tasks", col, decl)?;
        }
        for (col, decl) in [
            ("msg_chars", "INTEGER DEFAULT 0"),
            ("image_count", "INTEGER DEFAULT 0"),
            ("is_anim", "INTEGER DEFAULT 0"),
            ("is_voice", "INTEGER DEFAULT 0"),
            ("is_video", "INTEGER DEFAULT 0"),
            ("face_count", "INTEGER DEFAULT 0"),
            ("mention_count", "INTEGER DEFAULT 0"),
            ("reply_user", "TEXT DEFAULT ''"),
        ] {
            self.ensure_column("messages", col, decl)?;
        }
        self.exec(
            "CREATE TABLE IF NOT EXISTS message_mentions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL, platform TEXT, login_id TEXT, group_id TEXT, channel_id TEXT,
            message_id TEXT, from_user TEXT NOT NULL, to_user TEXT NOT NULL, to_name TEXT DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_mentions_group_ts ON message_mentions(group_id, ts);
        CREATE INDEX IF NOT EXISTS idx_mentions_login_ts ON message_mentions(login_id, ts);
        CREATE TABLE IF NOT EXISTS member_bans (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            guild_id TEXT NOT NULL, user_id TEXT NOT NULL, operator_id TEXT NOT NULL DEFAULT '',
            duration INTEGER NOT NULL, time INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_bans_guild_time ON member_bans(guild_id, time);",
        )?;
        self.exec("CREATE UNIQUE INDEX IF NOT EXISTS idx_receipts_idem ON receipts(idem_key) WHERE idem_key IS NOT NULL AND idem_key != '';")?;
        self.exec("CREATE INDEX IF NOT EXISTS idx_receipts_status_created ON receipts(status, created_at);")?;
        self.exec("CREATE INDEX IF NOT EXISTS idx_receipts_status_next ON receipts(status, next_reconcile);")?;

        self.exec("CREATE INDEX IF NOT EXISTS idx_messages_login_group_time ON messages(login_id, group_id, timestamp);")?;
        self.exec("CREATE INDEX IF NOT EXISTS idx_messages_login_group_ts_user ON messages(login_id, group_id, timestamp, user_id);")?;
        self.exec("CREATE TABLE IF NOT EXISTS message_activity (
            login_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            day INTEGER NOT NULL,
            count INTEGER NOT NULL,
            last_ts INTEGER NOT NULL,
            PRIMARY KEY (login_id, group_id, user_id, day)
        );
        CREATE INDEX IF NOT EXISTS idx_message_activity_scope_day ON message_activity(login_id, group_id, day);
        CREATE INDEX IF NOT EXISTS idx_message_activity_cover ON message_activity(login_id, group_id, day, user_id, count, last_ts);
        CREATE TRIGGER IF NOT EXISTS trg_message_activity_insert AFTER INSERT ON messages
        WHEN NEW.group_id IS NOT NULL AND NEW.group_id != '' AND NEW.user_id IS NOT NULL AND NEW.user_id != ''
             AND NEW.login_id IS NOT NULL AND NEW.login_id != '' AND NEW.timestamp > 0
        BEGIN
            INSERT INTO message_activity(login_id, group_id, user_id, day, count, last_ts)
            VALUES (NEW.login_id, NEW.group_id, NEW.user_id, CAST(NEW.timestamp / 86400 AS INTEGER), 1, NEW.timestamp)
            ON CONFLICT(login_id, group_id, user_id, day) DO UPDATE SET
                count = count + 1,
                last_ts = CASE WHEN excluded.last_ts > last_ts THEN excluded.last_ts ELSE last_ts END;
        END;
        CREATE TRIGGER IF NOT EXISTS trg_message_activity_delete AFTER DELETE ON messages
        WHEN OLD.group_id IS NOT NULL AND OLD.group_id != '' AND OLD.user_id IS NOT NULL AND OLD.user_id != ''
             AND OLD.login_id IS NOT NULL AND OLD.login_id != '' AND OLD.timestamp > 0
        BEGIN
            UPDATE message_activity SET count = count - 1
            WHERE login_id = OLD.login_id AND group_id = OLD.group_id AND user_id = OLD.user_id
              AND day = CAST(OLD.timestamp / 86400 AS INTEGER);
            DELETE FROM message_activity WHERE login_id = OLD.login_id AND group_id = OLD.group_id
              AND user_id = OLD.user_id AND day = CAST(OLD.timestamp / 86400 AS INTEGER) AND count <= 0;
        END;")?;
        let schema_version = self
            .query("PRAGMA user_version", &[])
            .ok()
            .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
            .unwrap_or(0);
        let legacy_activity_done = self
            .query(
                "SELECT value FROM meta WHERE key = 'message_activity_v1'",
                &[],
            )
            .ok()
            .and_then(|r| {
                r.first()
                    .and_then(|row| row.first())
                    .map(|v| v.as_str() == "done")
            })
            .unwrap_or(false);
        let activity_ready = schema_version >= 1 || legacy_activity_done;
        if !activity_ready {
            let _ = self.exec("DELETE FROM message_activity");
            self.exec("INSERT INTO message_activity(login_id, group_id, user_id, day, count, last_ts)
                SELECT login_id, group_id, user_id, CAST(timestamp / 86400 AS INTEGER), COUNT(*), MAX(timestamp)
                FROM messages
                WHERE group_id IS NOT NULL AND group_id != '' AND user_id IS NOT NULL AND user_id != ''
                  AND login_id IS NOT NULL AND login_id != '' AND timestamp > 0
                GROUP BY login_id, group_id, user_id, CAST(timestamp / 86400 AS INTEGER)")?;
            // 用 SQLite 内建 user_version 记录派生表已回填，避免写 meta 表破坏迁移前后的源/目标行数核验。
            let _ = self.exec("PRAGMA user_version = 1");
        }
        self.exec("CREATE INDEX IF NOT EXISTS idx_messages_login_channel_time ON messages(login_id, channel_id, timestamp);
        CREATE INDEX IF NOT EXISTS idx_messages_login_msgid ON messages(login_id, message_id, timestamp);
        CREATE INDEX IF NOT EXISTS idx_messages_msgid ON messages(message_id, timestamp);")?;
        self.exec("CREATE TABLE IF NOT EXISTS jobs (
            id TEXT PRIMARY KEY,
            plugin_id TEXT NOT NULL,
            feature TEXT NOT NULL,
            package_version TEXT NOT NULL,
            kind TEXT NOT NULL,
            op_key TEXT,
            payload TEXT,
            status TEXT NOT NULL,
            priority INTEGER NOT NULL DEFAULT 0,
            attempts INTEGER NOT NULL DEFAULT 0,
            max_attempts INTEGER NOT NULL DEFAULT 1,
            deadline_at INTEGER NOT NULL DEFAULT 0,
            next_run_at INTEGER NOT NULL DEFAULT 0,
            lease_until INTEGER NOT NULL DEFAULT 0,
            worker_id INTEGER NOT NULL DEFAULT 0,
            generation INTEGER NOT NULL DEFAULT 0,
            login_id TEXT,
            platform TEXT,
            adapter TEXT,
            self_id TEXT,
            channel_id TEXT,
            group_id TEXT,
            user_id TEXT,
            actor TEXT,
            call_chain TEXT,
            allowed_targets TEXT,
            event_id TEXT,
            topic TEXT,
            trigger_message_id TEXT,
            result TEXT,
            error TEXT,
            progress TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            started_at INTEGER NOT NULL DEFAULT 0,
            finished_at INTEGER NOT NULL DEFAULT 0,
            dedupe_key TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_jobs_status_next ON jobs(status, next_run_at, priority);
        CREATE INDEX IF NOT EXISTS idx_jobs_feature_status ON jobs(feature, status);
        CREATE INDEX IF NOT EXISTS idx_jobs_op ON jobs(feature, op_key, status);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_jobs_dedupe ON jobs(feature, dedupe_key) WHERE dedupe_key IS NOT NULL AND dedupe_key != '';")?;
        Ok(())
    }

    /// 统计明细列的后台回填：只处理导入的历史消息（新消息在入库时即写入派生列）。
    pub fn stats_backfill_done(&self) -> bool {
        self.query(
            "SELECT value FROM meta WHERE key = 'stats_backfill_v1'",
            &[],
        )
        .ok()
        .and_then(|r| {
            r.first()
                .and_then(|row| row.first())
                .map(|v| v.as_str() == "done")
        })
        .unwrap_or(false)
    }

    pub fn backfill_stats_meta(&self) -> Result<i64, String> {
        if self.stats_backfill_done() {
            return Ok(0);
        }
        let mut total = 0i64;
        loop {
            let n = self.execute(
                "UPDATE messages SET
                    msg_chars = CASE WHEN msg_chars > 0 THEN msg_chars ELSE length(COALESCE(text,'')) END,
                    image_count = CASE WHEN image_count > 0 THEN image_count WHEN json_extract(payload, '$.has_image') = 1 THEN MAX(1, COALESCE(json_extract(payload, '$.image_count'), 1)) ELSE 0 END,
                    is_voice = CASE WHEN is_voice = 0 AND json_extract(payload, '$.is_voice') = 1 THEN 1 ELSE is_voice END,
                    is_video = CASE WHEN is_video = 0 AND json_extract(payload, '$.is_video') = 1 THEN 1 ELSE is_video END
                 WHERE rowid IN (SELECT rowid FROM messages WHERE (event_id LIKE 'hist:%' OR event_id LIKE 'legacy:%') AND msg_chars = 0 AND (text IS NOT NULL AND text != '') LIMIT 20000)",
                &[],
            )?;
            if n == 0 {
                break;
            }
            total += n;
            if total > 5_000_000 {
                break;
            }
        }
        let _ = self.execute("INSERT INTO meta(key, value) VALUES('stats_backfill_v1','done') ON CONFLICT(key) DO UPDATE SET value='done'", &[]);
        Ok(total)
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe { ffi::sqlite3_close(self.raw) };
    }
}

#[cfg(test)]
mod bench_tests {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore = "manual 1M-row benchmark"]
    fn receipts_summary_sql_and_batch_write_bench() {
        let dir = std::env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = dir.join(format!("acumen-db-bench-{}-{nanos}.db", std::process::id()));
        let db = Db::open(&path).expect("open bench db");
        db.exec("BEGIN").unwrap();
        let mut batch = Vec::with_capacity(5000);
        for i in 0..1_000_000usize {
            let (st, dis) = if i < 200_000 {
                ("failed", if i < 5000 { 0 } else { 1_798_000_000_000i64 })
            } else {
                ("sent", 0)
            };
            batch.push(vec![
                SqlVal::Text(format!("rc-{i}")),
                SqlVal::Text(st.into()),
                SqlVal::Text("[]".into()),
                SqlVal::Text("detail".into()),
                SqlVal::Text("some text".into()),
                SqlVal::Int(1_798_000_000),
                SqlVal::Int(1_798_000_000),
                SqlVal::Int(0),
                SqlVal::Int(0),
                SqlVal::Int(0),
                SqlVal::Int(dis),
            ]);
            if batch.len() == 5000 {
                db.execute_batch("INSERT INTO receipts(receipt_id,status,message_ids,detail,text,created_at,updated_at,reconcile_attempts,next_reconcile,resolved_at,dismissed_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)", &batch).unwrap();
                batch.clear();
            }
        }
        for j in 0..100usize {
            batch.push(vec![
                SqlVal::Text(format!("rc-active-{j}")),
                SqlVal::Text("unknown".into()),
                SqlVal::Text("[]".into()),
                SqlVal::Text("not observed yet".into()),
                SqlVal::Text("hello".into()),
                SqlVal::Int(1_798_000_000),
                SqlVal::Int(1_798_000_000),
                SqlVal::Int(1),
                SqlVal::Int(1),
                SqlVal::Int(0),
                SqlVal::Int(0),
            ]);
        }
        db.execute_batch("INSERT INTO receipts(receipt_id,status,message_ids,detail,text,created_at,updated_at,reconcile_attempts,next_reconcile,resolved_at,dismissed_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)", &batch).unwrap();
        db.exec("COMMIT").unwrap();

        // 1) 旧 failed_counts SUM vs 新 INDEXED BY 部分覆盖索引 COUNT
        let t0 = Instant::now();
        for _ in 0..30 {
            db.query("SELECT COALESCE(SUM(CASE WHEN COALESCE(dismissed_at, 0) = 0 THEN 1 ELSE 0 END), 0) FROM receipts WHERE status = 'failed'", &[]).unwrap();
        }
        let old_sum_us = t0.elapsed().as_micros() / 30;
        let t1 = Instant::now();
        for _ in 0..30 {
            db.query("SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0", &[]).unwrap();
        }
        let new_count_us = t1.elapsed().as_micros() / 30;

        // 2) 旧 touch 每行 6 次 Db::execute/query（autocommit）vs 新单事务 execute_batch
        let mut old_rounds = Vec::new();
        for _ in 0..5 {
            let s = Instant::now();
            for j in 0..100usize {
                let rid = format!("rc-active-{j}");
                db.query(
                    "SELECT receipt_id FROM receipts WHERE receipt_id = ?",
                    &[SqlVal::Text(rid.clone())],
                )
                .unwrap();
                db.execute(
                    "UPDATE receipts SET next_reconcile=? WHERE receipt_id=?",
                    &[SqlVal::Int(1_798_999_000_000), SqlVal::Text(rid.clone())],
                )
                .unwrap();
                let cur = db
                    .query(
                        "SELECT reconcile_attempts FROM receipts WHERE receipt_id = ?",
                        &[SqlVal::Text(rid.clone())],
                    )
                    .unwrap()[0][0]
                    .as_i64();
                db.query(
                    "SELECT created_at FROM receipts WHERE receipt_id = ?",
                    &[SqlVal::Text(rid.clone())],
                )
                .unwrap();
                db.execute("UPDATE receipts SET reconcile_attempts=?, next_reconcile=?, detail=?, updated_at=? WHERE receipt_id=?", &[SqlVal::Int(cur + 1), SqlVal::Int(1_798_999_000_000), SqlVal::Text("not observed yet".into()), SqlVal::Int(1_798_000_000), SqlVal::Text(rid.clone())]).unwrap();
                db.query(
                    "SELECT receipt_id FROM receipts WHERE receipt_id = ?",
                    &[SqlVal::Text(rid)],
                )
                .unwrap();
            }
            old_rounds.push(s.elapsed().as_micros() as u64);
        }
        old_rounds.sort();
        let mut new_rounds = Vec::new();
        for _ in 0..5 {
            let s = Instant::now();
            db.exec("BEGIN IMMEDIATE").unwrap();
            let rows: Vec<Vec<SqlVal>> = (0..100usize)
                .map(|j| {
                    vec![
                        SqlVal::Text("unknown".into()),
                        SqlVal::Int(2),
                        SqlVal::Int(1_798_999_000_000),
                        SqlVal::Text("not observed yet".into()),
                        SqlVal::Int(1_798_000_000),
                        SqlVal::Text(format!("rc-active-{j}")),
                    ]
                })
                .collect();
            db.execute_batch("UPDATE receipts SET status=?, reconcile_attempts=?, next_reconcile=?, detail=?, updated_at=? WHERE receipt_id=?", &rows).unwrap();
            db.exec("COMMIT").unwrap();
            new_rounds.push(s.elapsed().as_micros() as u64);
        }
        new_rounds.sort();

        let out = serde_json::json!({
            "rows_in_receipts": 1_000_100,
            "rust_old_failed_sum_ms": old_sum_us as f64 / 1000.0,
            "rust_new_active_failed_count_ms": new_count_us as f64 / 1000.0,
            "rust_failed_count_speedup_x": ((old_sum_us as f64 / new_count_us.max(1) as f64) * 10.0).round() / 10.0,
            "rust_old_100_touch_db_calls_ms_median": old_rounds[2] as f64 / 1000.0,
            "rust_new_100_batch_tx_ms_median": new_rounds[2] as f64 / 1000.0,
            "rust_reconcile_db_speedup_x": ((old_rounds[2] as f64 / new_rounds[2].max(1) as f64) * 10.0).round() / 10.0,
            "old_sql_statements_per_100": 600,
            "new_prepared_statements_per_100": 1,
        });
        println!("BENCH_DB_JSON {out}");
        assert!(
            old_sum_us > new_count_us * 50,
            "active count partial index must be much faster: {out}"
        );
        assert!(
            old_rounds[2] > new_rounds[2] * 2,
            "batch transaction must be much faster: {out}"
        );
        drop(db);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
