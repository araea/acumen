//! Acumen 存储层。
//!
//! - 独立读写连接池：写连接串行化事务，读连接按 WAL 并发读，避免把全局互斥锁带进业务路径。
//! - 每连接预编译语句缓存：热点 SQL 不再每次 `sqlite3_prepare_v2` 解析。
//! - 事务由存储层统一管理：`Db::transaction` 保证 BEGIN/COMMIT/ROLLBACK 成对出现。
//! - 本层不依赖 HTTP、插件运行时或业务协议。

use libsqlite3_sys as ffi;
use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString};
use std::os::raw::c_int;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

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
            SqlVal::Text(s) => s.trim().parse().unwrap_or(0),
            SqlVal::Null => 0,
        }
    }
}

type Stmt = *mut ffi::sqlite3_stmt;
const STMT_CACHE_CAP: usize = 384;

struct Conn {
    raw: *mut ffi::sqlite3,
    stmts: HashMap<String, Stmt>,
    order: VecDeque<String>,
}

unsafe impl Send for Conn {}

impl Conn {
    fn open(path: &Path, readonly: bool, aux: bool) -> Result<Self, String> {
        if !readonly && let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let cpath = CString::new(path.to_string_lossy().as_bytes()).map_err(|_| "bad db path")?;
        let mut raw: *mut ffi::sqlite3 = ptr::null_mut();
        let flags = if readonly {
            ffi::SQLITE_OPEN_READONLY | ffi::SQLITE_OPEN_NOMUTEX
        } else {
            ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE | ffi::SQLITE_OPEN_NOMUTEX
        };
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
        let conn = Self {
            raw,
            stmts: HashMap::new(),
            order: VecDeque::new(),
        };
        if readonly {
            conn.exec_script("PRAGMA busy_timeout=8000; PRAGMA query_only=ON;")?;
        } else if aux {
            conn.exec_script(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=15000; PRAGMA temp_store=MEMORY; PRAGMA mmap_size=268435456; PRAGMA cache_size=-16384; PRAGMA wal_autocheckpoint=1000; PRAGMA journal_size_limit=67108864;",
            )?;
        } else {
            conn.exec_script(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=8000; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY; PRAGMA mmap_size=268435456; PRAGMA cache_size=-16384; PRAGMA wal_autocheckpoint=1000; PRAGMA journal_size_limit=67108864;",
            )?;
        }
        Ok(conn)
    }

    fn err(&self) -> String {
        unsafe { CStr::from_ptr(ffi::sqlite3_errmsg(self.raw)) }
            .to_string_lossy()
            .to_string()
    }

    fn exec_script(&self, sql: &str) -> Result<(), String> {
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

    fn exec_single(&mut self, sql: &str, params: &[SqlVal]) -> Result<i64, String> {
        let stmt = self.prepare_cached(sql)?;
        self.bind(stmt, params)?;
        let rc = unsafe { ffi::sqlite3_step(stmt) };
        let changes = unsafe { ffi::sqlite3_changes64(self.raw) };
        unsafe {
            ffi::sqlite3_reset(stmt);
            ffi::sqlite3_clear_bindings(stmt);
        }
        if rc != ffi::SQLITE_DONE && rc != ffi::SQLITE_ROW {
            return Err(self.err());
        }
        Ok(changes)
    }

    fn query(&mut self, sql: &str, params: &[SqlVal]) -> Result<Vec<Vec<SqlVal>>, String> {
        self.query_limited(sql, params, usize::MAX)
            .map(|out| out.rows)
    }

    /// 执行查询并收集列名，最多返回 `max_rows` 行；超出时 `truncated=true`。
    /// 只 step 到上限+1 即停止，避免 Agent/控制台探查大表时一次性物化全部结果。
    fn query_limited(
        &mut self,
        sql: &str,
        params: &[SqlVal],
        max_rows: usize,
    ) -> Result<QueryRows, String> {
        let stmt = self.prepare_cached(sql)?;
        self.bind(stmt, params)?;
        let cols = unsafe { ffi::sqlite3_column_count(stmt) } as usize;
        let mut columns = Vec::with_capacity(cols);
        for i in 0..cols {
            let ptr = unsafe { ffi::sqlite3_column_name(stmt, i as c_int) };
            let name = if ptr.is_null() {
                format!("c{i}")
            } else {
                unsafe { CStr::from_ptr(ptr) }.to_string_lossy().to_string()
            };
            columns.push(name);
        }
        let mut rows = Vec::new();
        let mut truncated = false;
        let mut err: Option<String> = None;
        loop {
            let rc = unsafe { ffi::sqlite3_step(stmt) };
            if rc == ffi::SQLITE_DONE {
                break;
            }
            if rc != ffi::SQLITE_ROW {
                err = Some(self.err());
                break;
            }
            if rows.len() >= max_rows {
                truncated = true;
                break;
            }
            let mut row = Vec::with_capacity(cols);
            for i in 0..cols {
                let ty = unsafe { ffi::sqlite3_column_type(stmt, i as c_int) };
                let value = match ty {
                    ffi::SQLITE_INTEGER => {
                        SqlVal::Int(unsafe { ffi::sqlite3_column_int64(stmt, i as c_int) })
                    }
                    ffi::SQLITE_NULL => SqlVal::Null,
                    _ => {
                        let ptr = unsafe { ffi::sqlite3_column_text(stmt, i as c_int) };
                        let len = unsafe { ffi::sqlite3_column_bytes(stmt, i as c_int) } as usize;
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
        unsafe {
            ffi::sqlite3_reset(stmt);
            ffi::sqlite3_clear_bindings(stmt);
        }
        match err {
            Some(e) => Err(e),
            None => Ok(QueryRows {
                columns,
                rows,
                truncated,
            }),
        }
    }

    fn prepare_cached(&mut self, sql: &str) -> Result<Stmt, String> {
        if let Some(stmt) = self.stmts.get(sql) {
            return Ok(*stmt);
        }
        let csql = CString::new(sql).map_err(|_| "sql contains nul")?;
        let mut stmt: Stmt = ptr::null_mut();
        let rc = unsafe {
            ffi::sqlite3_prepare_v2(self.raw, csql.as_ptr(), -1, &mut stmt, ptr::null_mut())
        };
        if rc != ffi::SQLITE_OK {
            return Err(self.err());
        }
        while self.stmts.len() >= STMT_CACHE_CAP {
            if let Some(old) = self.order.pop_front() {
                if let Some(old_stmt) = self.stmts.remove(&old) {
                    unsafe { ffi::sqlite3_finalize(old_stmt) };
                }
            } else {
                break;
            }
        }
        self.stmts.insert(sql.to_string(), stmt);
        self.order.push_back(sql.to_string());
        Ok(stmt)
    }

    fn bind(&self, stmt: Stmt, params: &[SqlVal]) -> Result<(), String> {
        unsafe {
            ffi::sqlite3_reset(stmt);
            ffi::sqlite3_clear_bindings(stmt);
        }
        for (i, value) in params.iter().enumerate() {
            let idx = (i + 1) as c_int;
            let rc = match value {
                SqlVal::Null => unsafe { ffi::sqlite3_bind_null(stmt, idx) },
                SqlVal::Int(n) => unsafe { ffi::sqlite3_bind_int64(stmt, idx, *n) },
                SqlVal::Text(s) => unsafe {
                    ffi::sqlite3_bind_text(
                        stmt,
                        idx,
                        s.as_ptr() as *const _,
                        s.len() as c_int,
                        ffi::SQLITE_TRANSIENT(),
                    )
                },
            };
            if rc != ffi::SQLITE_OK {
                return Err(self.err());
            }
        }
        Ok(())
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        for (_, stmt) in self.stmts.drain() {
            unsafe { ffi::sqlite3_finalize(stmt) };
        }
        unsafe { ffi::sqlite3_close(self.raw) };
    }
}

/// 带列名与截断标记的查询结果，供 Agent 数据库工具等只读探查使用。
#[derive(Debug, Clone)]
pub struct QueryRows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<SqlVal>>,
    pub truncated: bool,
}

/// 存储连接池。读连接按 WAL 并发；写连接在内部锁上串行，锁只在同步 SQL 执行期间持有。
pub struct Db {
    path: PathBuf,
    write: Mutex<Conn>,
    reads: Vec<Mutex<Conn>>,
    next_read: AtomicUsize,
    /// 写版本号：每次经宿主写入（含触发器产出的物化行与消息插入）递增，
    /// 供统计查询构造「零陈旧读」的精确结果缓存键。
    revision: std::sync::atomic::AtomicU64,
    /// 物化统计层是否已在本进程内确认就绪（避免每次查询都读 meta 表）。
    stats_ready: std::sync::atomic::AtomicBool,
}

pub struct Tx<'a> {
    conn: &'a mut Conn,
}

impl Tx<'_> {
    pub fn execute(&mut self, sql: &str, params: &[SqlVal]) -> Result<i64, String> {
        self.conn.exec_single(sql, params)
    }
    pub fn query(&mut self, sql: &str, params: &[SqlVal]) -> Result<Vec<Vec<SqlVal>>, String> {
        self.conn.query(sql, params)
    }
    pub fn exec_script(&mut self, sql: &str) -> Result<(), String> {
        self.conn.exec_script(sql)
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, String> {
        let db = Self::open_pool(path, false, false)?;
        {
            let mut conn = db.write.lock().unwrap_or_else(|e| e.into_inner());
            db.migrate(&mut conn)?;
            let _ = conn.exec_script("PRAGMA optimize=0x10002;");
        }
        Ok(db)
    }

    /// 打开独立的辅助数据库（如记忆索引 search.db）：启用 WAL/忙等待，但不建宿主业务表。
    pub fn open_aux(path: &Path) -> Result<Self, String> {
        Self::open_pool(path, true, false)
    }

    pub fn open_readonly(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Err(format!(
                "open readonly {} failed: file missing",
                path.display()
            ));
        }
        let conn = Conn::open(path, true, false)?;
        Ok(Self {
            path: path.to_path_buf(),
            write: Mutex::new(Conn::open(path, true, false)?),
            reads: vec![Mutex::new(conn)],
            next_read: AtomicUsize::new(0),
            revision: std::sync::atomic::AtomicU64::new(0),
            stats_ready: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn open_pool(path: &Path, aux: bool, readonly: bool) -> Result<Self, String> {
        let write = Conn::open(path, readonly, aux)?;
        let readers = std::env::var("ACUMEN_DB_READERS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get().clamp(2, 4))
                    .unwrap_or(2)
            })
            .clamp(1, 16);
        let mut reads = Vec::with_capacity(readers);
        for _ in 0..readers {
            let conn = Conn::open(path, readonly, aux)?;
            if !readonly {
                let _ = conn.exec_script("PRAGMA query_only=ON;");
            }
            reads.push(Mutex::new(conn));
        }
        Ok(Self {
            path: path.to_path_buf(),
            write: Mutex::new(write),
            reads,
            next_read: AtomicUsize::new(0),
            revision: std::sync::atomic::AtomicU64::new(0),
            stats_ready: std::sync::atomic::AtomicBool::new(false),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn err(&self) -> String {
        self.write.lock().unwrap_or_else(|e| e.into_inner()).err()
    }

    /// 当前写版本号（单调递增）。统计结果缓存以它为精确失效键。
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn stats_agg_ready(&self) -> bool {
        self.stats_ready.load(Ordering::Acquire)
    }

    fn bump(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    /// 执行可能包含多条语句的脚本（DDL/迁移/PRAGMA）。
    pub fn exec(&self, sql: &str) -> Result<(), String> {
        let conn = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let result = conn.exec_script(sql);
        if result.is_ok() {
            self.bump();
        }
        result
    }

    pub fn execute(&self, sql: &str, params: &[SqlVal]) -> Result<i64, String> {
        let mut conn = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let result = conn.exec_single(sql, params);
        if result.is_ok() {
            self.bump();
        }
        result
    }

    /// 同一 SQL 批量写入：只 prepare 一次，逐条 reset/rebind/step；调用方可用事务包住。
    pub fn execute_batch(&self, sql: &str, rows: &[Vec<SqlVal>]) -> Result<i64, String> {
        if rows.is_empty() {
            return Ok(0);
        }
        let mut conn = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let stmt = conn.prepare_cached(sql)?;
        let mut total = 0i64;
        for params in rows {
            if let Err(e) = conn.bind(stmt, params) {
                unsafe { ffi::sqlite3_reset(stmt) };
                return Err(e);
            }
            loop {
                let rc = unsafe { ffi::sqlite3_step(stmt) };
                if rc == ffi::SQLITE_ROW {
                    continue;
                }
                if rc == ffi::SQLITE_DONE {
                    total += unsafe { ffi::sqlite3_changes64(conn.raw) };
                    break;
                }
                let msg = conn.err();
                unsafe { ffi::sqlite3_reset(stmt) };
                return Err(msg);
            }
        }
        unsafe {
            ffi::sqlite3_reset(stmt);
            ffi::sqlite3_clear_bindings(stmt);
        }
        self.bump();
        Ok(total)
    }

    pub fn query(&self, sql: &str, params: &[SqlVal]) -> Result<Vec<Vec<SqlVal>>, String> {
        let idx = self.next_read.fetch_add(1, Ordering::Relaxed) % self.reads.len();
        let mut conn = self.reads[idx].lock().unwrap_or_else(|e| e.into_inner());
        conn.query(sql, params)
    }

    /// 只读查询：返回列名、至多 `max_rows` 行与是否截断。读连接强制 query_only，
    /// 配合只读打开的 Db 可用于 Agent/Cli 安全探查。
    pub fn query_limited(
        &self,
        sql: &str,
        params: &[SqlVal],
        max_rows: usize,
    ) -> Result<QueryRows, String> {
        let idx = self.next_read.fetch_add(1, Ordering::Relaxed) % self.reads.len();
        let mut conn = self.reads[idx].lock().unwrap_or_else(|e| e.into_inner());
        conn.query_limited(sql, params, max_rows)
    }

    /// 写连接上的查询（迁移、写后立即读同一连接等）。
    pub fn query_write(&self, sql: &str, params: &[SqlVal]) -> Result<Vec<Vec<SqlVal>>, String> {
        let mut conn = self.write.lock().unwrap_or_else(|e| e.into_inner());
        conn.query(sql, params)
    }

    /// 存储层事务：自动 BEGIN IMMEDIATE / COMMIT / ROLLBACK。
    pub fn transaction<T>(
        &self,
        f: impl FnOnce(&mut Tx<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut conn = self.write.lock().unwrap_or_else(|e| e.into_inner());
        conn.exec_script("BEGIN IMMEDIATE")?;
        let mut tx = Tx { conn: &mut conn };
        match f(&mut tx) {
            Ok(value) => {
                if let Err(e) = tx.conn.exec_script("COMMIT") {
                    let _ = tx.conn.exec_script("ROLLBACK");
                    return Err(e);
                }
                self.bump();
                Ok(value)
            }
            Err(e) => {
                let _ = tx.conn.exec_script("ROLLBACK");
                Err(e)
            }
        }
    }

    fn ensure_column(conn: &mut Conn, table: &str, column: &str, decl: &str) -> Result<(), String> {
        let rows = conn.query(&format!("PRAGMA table_info({table})"), &[])?;
        let exists = rows
            .iter()
            .any(|r| r.get(1).map(|v| v.as_str()) == Some(column));
        if !exists {
            conn.exec_script(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
        }
        Ok(())
    }

    fn migrate(&self, conn: &mut Conn) -> Result<(), String> {
        conn.exec_script(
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
        );
        CREATE TABLE IF NOT EXISTS receipts (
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
        CREATE INDEX IF NOT EXISTS idx_receipts_op_idx ON receipts(op_id);
        CREATE TABLE IF NOT EXISTS receipt_audit (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            receipt_id TEXT NOT NULL,
            ts INTEGER NOT NULL,
            action TEXT NOT NULL DEFAULT '',
            from_status TEXT NOT NULL DEFAULT '',
            to_status TEXT NOT NULL DEFAULT '',
            detail TEXT NOT NULL DEFAULT '',
            actor TEXT NOT NULL DEFAULT '',
            session_id TEXT NOT NULL DEFAULT '',
            session_epoch INTEGER NOT NULL DEFAULT 0,
            message_ids TEXT NOT NULL DEFAULT '[]',
            idem_key TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_receipt_audit_receipt ON receipt_audit(receipt_id, id);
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
        CREATE TABLE IF NOT EXISTS message_mentions (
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
            ("session_id", "TEXT DEFAULT ''"),
            ("session_epoch", "INTEGER DEFAULT 0"),
        ] {
            Self::ensure_column(conn, "receipts", col, decl)?;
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
            ("session_id", "TEXT DEFAULT ''"),
            ("session_epoch", "INTEGER DEFAULT 0"),
            ("sequence", "INTEGER DEFAULT 0"),
            ("echo_of", "TEXT DEFAULT ''"),
        ] {
            Self::ensure_column(conn, "messages", col, decl)?;
        }
        for (col, decl) in [
            ("last_run", "INTEGER DEFAULT 0"),
            ("failures", "INTEGER DEFAULT 0"),
            ("last_error", "TEXT DEFAULT ''"),
            ("platform", "TEXT DEFAULT ''"),
            ("adapter", "TEXT DEFAULT ''"),
        ] {
            Self::ensure_column(conn, "tasks", col, decl)?;
        }
        // 一次性回执活跃集部分索引迁移（幂等判断，不写 meta 表以免干扰迁移行数核验）。
        let need_receipt_idx = conn
            .query(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'idx_receipts_active_failed'",
                &[],
            )
            .ok()
            .and_then(|r| r.first().and_then(|r0| r0.first()).map(|v| v.as_str().to_string()))
            .map(|sql| !sql.contains("dismissed_at = 0") || sql.contains("COALESCE"))
            .unwrap_or(true);
        if need_receipt_idx {
            conn.exec_script(
                "UPDATE receipts SET dismissed_at = 0 WHERE dismissed_at IS NULL; UPDATE receipts SET next_reconcile = 0 WHERE next_reconcile IS NULL;",
            )?;
            conn.exec_script("DROP INDEX IF EXISTS idx_receipts_active_failed; DROP INDEX IF EXISTS idx_receipts_dismissed_failed; DROP INDEX IF EXISTS idx_receipts_active_pending; DROP INDEX IF EXISTS idx_receipts_due_reconcile;")?;
            conn.exec_script("CREATE INDEX idx_receipts_active_failed ON receipts(created_at DESC) WHERE status = 'failed' AND dismissed_at = 0; CREATE INDEX idx_receipts_dismissed_failed ON receipts(dismissed_at DESC) WHERE status = 'failed' AND dismissed_at > 0; CREATE INDEX idx_receipts_active_pending ON receipts(created_at ASC) WHERE status IN ('pending', 'unknown') AND dismissed_at = 0; CREATE INDEX idx_receipts_due_reconcile ON receipts(next_reconcile ASC) WHERE status IN ('pending', 'unknown') AND dismissed_at = 0;")?;
        }
        conn.exec_script(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_receipts_idem ON receipts(idem_key) WHERE idem_key IS NOT NULL AND idem_key != '';
            CREATE INDEX IF NOT EXISTS idx_receipts_status_created ON receipts(status, created_at);
            CREATE INDEX IF NOT EXISTS idx_receipts_status_next ON receipts(status, next_reconcile);
            CREATE INDEX IF NOT EXISTS idx_messages_login_group_time ON messages(login_id, group_id, timestamp);
            CREATE INDEX IF NOT EXISTS idx_messages_login_group_ts_user ON messages(login_id, group_id, timestamp, user_id);
            CREATE INDEX IF NOT EXISTS idx_messages_login_channel_time ON messages(login_id, channel_id, timestamp);
            CREATE INDEX IF NOT EXISTS idx_messages_login_msgid ON messages(login_id, message_id, timestamp);
            CREATE INDEX IF NOT EXISTS idx_messages_msgid ON messages(message_id, timestamp);",
        )?;
        conn.exec_script(
            "CREATE TABLE IF NOT EXISTS message_activity (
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
        END;",
        )?;
        let schema_version = conn
            .query("PRAGMA user_version", &[])
            .ok()
            .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
            .unwrap_or(0);
        let legacy_activity_done = conn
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
        if schema_version < 1 && !legacy_activity_done {
            conn.exec_script("DELETE FROM message_activity")?;
            conn.exec_script(
                "INSERT INTO message_activity(login_id, group_id, user_id, day, count, last_ts)
                SELECT login_id, group_id, user_id, CAST(timestamp / 86400 AS INTEGER), COUNT(*), MAX(timestamp)
                FROM messages
                WHERE group_id IS NOT NULL AND group_id != '' AND user_id IS NOT NULL AND user_id != ''
                  AND login_id IS NOT NULL AND login_id != '' AND timestamp > 0
                GROUP BY login_id, group_id, user_id, CAST(timestamp / 86400 AS INTEGER)",
            )?;
            let _ = conn.exec_script("PRAGMA user_version = 1");
        }
        // 统计物化增量层：按北京自然日/小时预聚，写路径触发器 O(1) 维护，
        // 查询从「扫全量 messages」变为「扫少量聚合行 + 至多两个边界日」。
        conn.exec_script(
            "CREATE TABLE IF NOT EXISTS stats_daily_agg (
            login_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            day INTEGER NOT NULL,
            cnt INTEGER NOT NULL DEFAULT 0,
            chars INTEGER NOT NULL DEFAULT 0,
            text_cnt INTEGER NOT NULL DEFAULT 0,
            image_cnt INTEGER NOT NULL DEFAULT 0,
            voice_cnt INTEGER NOT NULL DEFAULT 0,
            video_cnt INTEGER NOT NULL DEFAULT 0,
            anim_cnt INTEGER NOT NULL DEFAULT 0,
            face_cnt INTEGER NOT NULL DEFAULT 0,
            reply_cnt INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (login_id, group_id, channel_id, user_id, day)
        );
        CREATE INDEX IF NOT EXISTS idx_stats_agg_scope_day ON stats_daily_agg(login_id, group_id, day, channel_id);
        CREATE INDEX IF NOT EXISTS idx_stats_agg_channel_day ON stats_daily_agg(login_id, channel_id, day, group_id);
        CREATE INDEX IF NOT EXISTS idx_stats_agg_day ON stats_daily_agg(day);
        CREATE TABLE IF NOT EXISTS stats_hour_agg (
            login_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            hour INTEGER NOT NULL,
            cnt INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (login_id, group_id, channel_id, hour)
        );
        CREATE INDEX IF NOT EXISTS idx_stats_hour_scope ON stats_hour_agg(login_id, group_id, hour);
        CREATE TABLE IF NOT EXISTS stats_reply_agg (
            login_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            day INTEGER NOT NULL,
            cnt INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (login_id, group_id, channel_id, user_id, day)
        );
        CREATE INDEX IF NOT EXISTS idx_stats_reply_day ON stats_reply_agg(login_id, group_id, day);
        CREATE INDEX IF NOT EXISTS idx_stats_reply_cover ON stats_reply_agg(
            login_id, group_id, day, user_id, cnt);
        CREATE INDEX IF NOT EXISTS idx_stats_agg_cover ON stats_daily_agg(
            login_id, group_id, day, channel_id, user_id, cnt, chars, text_cnt,
            image_cnt, voice_cnt, video_cnt, anim_cnt, face_cnt, reply_cnt);
        CREATE INDEX IF NOT EXISTS idx_stats_agg_user_day ON stats_daily_agg(
            login_id, group_id, user_id, day, cnt);
        CREATE INDEX IF NOT EXISTS idx_mentions_group_cover ON message_mentions(
            group_id, ts, login_id, message_id, from_user, to_user);
        CREATE TRIGGER IF NOT EXISTS trg_stats_agg_insert AFTER INSERT ON messages
        WHEN NEW.timestamp > 0
        BEGIN
            INSERT INTO stats_daily_agg(
                login_id, group_id, channel_id, user_id, day, cnt, chars, text_cnt,
                image_cnt, voice_cnt, video_cnt, anim_cnt, face_cnt, reply_cnt
            ) VALUES (
                COALESCE(NEW.login_id, ''), COALESCE(NEW.group_id, ''), NEW.channel_id,
                COALESCE(NEW.user_id, ''), CAST((NEW.timestamp + 28800) / 86400 AS INTEGER),
                1,
                CASE WHEN COALESCE(NEW.msg_chars, 0) > 0 THEN NEW.msg_chars ELSE LENGTH(COALESCE(NEW.text, '')) END,
                CASE WHEN COALESCE(NEW.image_count, 0) = 0 AND COALESCE(NEW.is_anim, 0) = 0
                     AND CASE WHEN COALESCE(NEW.msg_chars, 0) > 0 THEN NEW.msg_chars ELSE LENGTH(COALESCE(NEW.text, '')) END > 0
                     THEN 1 ELSE 0 END,
                MAX(0, COALESCE(NEW.image_count, 0) - COALESCE(NEW.is_anim, 0)),
                COALESCE(NEW.is_voice, 0), COALESCE(NEW.is_video, 0),
                COALESCE(NEW.is_anim, 0), COALESCE(NEW.face_count, 0),
                CASE WHEN COALESCE(NEW.reply_user, '') != '' AND NEW.reply_user != COALESCE(NEW.user_id, '') THEN 1 ELSE 0 END
            )
            ON CONFLICT(login_id, group_id, channel_id, user_id, day) DO UPDATE SET
                cnt = cnt + excluded.cnt,
                chars = chars + excluded.chars,
                text_cnt = text_cnt + excluded.text_cnt,
                image_cnt = image_cnt + excluded.image_cnt,
                voice_cnt = voice_cnt + excluded.voice_cnt,
                video_cnt = video_cnt + excluded.video_cnt,
                anim_cnt = anim_cnt + excluded.anim_cnt,
                face_cnt = face_cnt + excluded.face_cnt,
                reply_cnt = reply_cnt + excluded.reply_cnt;
            INSERT INTO stats_hour_agg(login_id, group_id, channel_id, hour, cnt)
            VALUES (
                COALESCE(NEW.login_id, ''), COALESCE(NEW.group_id, ''), NEW.channel_id,
                CAST((NEW.timestamp + 28800) / 3600 AS INTEGER), 1
            )
            ON CONFLICT(login_id, group_id, channel_id, hour) DO UPDATE SET cnt = cnt + 1;
            INSERT INTO stats_reply_agg(login_id, group_id, channel_id, user_id, day, cnt)
            SELECT COALESCE(NEW.login_id, ''), COALESCE(NEW.group_id, ''), NEW.channel_id,
                   NEW.reply_user, CAST((NEW.timestamp + 28800) / 86400 AS INTEGER), 1
            WHERE COALESCE(NEW.reply_user, '') != '' AND NEW.reply_user != COALESCE(NEW.user_id, '')
            ON CONFLICT(login_id, group_id, channel_id, user_id, day) DO UPDATE SET cnt = cnt + 1;
        END;
        CREATE TRIGGER IF NOT EXISTS trg_stats_agg_delete AFTER DELETE ON messages
        WHEN OLD.timestamp > 0
        BEGIN
            UPDATE stats_daily_agg SET
                cnt = cnt - 1,
                chars = chars - (CASE WHEN COALESCE(OLD.msg_chars, 0) > 0 THEN OLD.msg_chars ELSE LENGTH(COALESCE(OLD.text, '')) END),
                text_cnt = text_cnt - (CASE WHEN COALESCE(OLD.image_count, 0) = 0 AND COALESCE(OLD.is_anim, 0) = 0
                     AND CASE WHEN COALESCE(OLD.msg_chars, 0) > 0 THEN OLD.msg_chars ELSE LENGTH(COALESCE(OLD.text, '')) END > 0
                     THEN 1 ELSE 0 END),
                image_cnt = image_cnt - MAX(0, COALESCE(OLD.image_count, 0) - COALESCE(OLD.is_anim, 0)),
                voice_cnt = voice_cnt - COALESCE(OLD.is_voice, 0),
                video_cnt = video_cnt - COALESCE(OLD.is_video, 0),
                anim_cnt = anim_cnt - COALESCE(OLD.is_anim, 0),
                face_cnt = face_cnt - COALESCE(OLD.face_count, 0),
                reply_cnt = reply_cnt - (CASE WHEN COALESCE(OLD.reply_user, '') != '' AND OLD.reply_user != COALESCE(OLD.user_id, '') THEN 1 ELSE 0 END)
            WHERE login_id = COALESCE(OLD.login_id, '') AND group_id = COALESCE(OLD.group_id, '')
              AND channel_id = OLD.channel_id AND user_id = COALESCE(OLD.user_id, '')
              AND day = CAST((OLD.timestamp + 28800) / 86400 AS INTEGER);
            DELETE FROM stats_daily_agg WHERE cnt <= 0;
            UPDATE stats_hour_agg SET cnt = cnt - 1
            WHERE login_id = COALESCE(OLD.login_id, '') AND group_id = COALESCE(OLD.group_id, '')
              AND channel_id = OLD.channel_id AND hour = CAST((OLD.timestamp + 28800) / 3600 AS INTEGER);
            DELETE FROM stats_hour_agg WHERE cnt <= 0;
            UPDATE stats_reply_agg SET cnt = cnt - 1
            WHERE login_id = COALESCE(OLD.login_id, '') AND group_id = COALESCE(OLD.group_id, '')
              AND channel_id = OLD.channel_id AND user_id = OLD.reply_user
              AND day = CAST((OLD.timestamp + 28800) / 86400 AS INTEGER)
              AND COALESCE(OLD.reply_user, '') != '' AND OLD.reply_user != COALESCE(OLD.user_id, '');
            DELETE FROM stats_reply_agg WHERE cnt <= 0;
        END;",
        )?;
        // 统计身份资料层：从消息 payload 抽取昵称与头像，随消息写入 O(1) 维护；
        // 只保留每个用户/群最近一次非空资料，历史导入的旧消息不会覆盖较新的资料。
        conn.exec_script(
            r#"CREATE TABLE IF NOT EXISTS stats_user_profiles (
            login_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            avatar TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (login_id, user_id)
        );
        CREATE TABLE IF NOT EXISTS stats_group_profiles (
            login_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            name TEXT NOT NULL DEFAULT '',
            avatar TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (login_id, group_id)
        );
        CREATE TRIGGER IF NOT EXISTS trg_stats_user_profile_insert AFTER INSERT ON messages
        WHEN COALESCE(NEW.user_id, '') != '' AND COALESCE(NEW.login_id, '') != '' AND NEW.timestamp > 0
        BEGIN
            INSERT INTO stats_user_profiles(login_id, user_id, name, avatar, updated_at)
            VALUES (
                NEW.login_id, NEW.user_id,
                COALESCE(
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.member.name') END, ''),
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.member.nick') END, ''),
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.user.name') END, ''),
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.user.nick') END, ''),
                    ''),
                COALESCE(
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.user.avatar') END, ''),
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.member.avatar') END, ''),
                    ''),
                NEW.timestamp
            )
            ON CONFLICT(login_id, user_id) DO UPDATE SET
                name = CASE WHEN excluded.name != '' AND excluded.updated_at >= stats_user_profiles.updated_at
                            THEN excluded.name ELSE stats_user_profiles.name END,
                avatar = CASE WHEN excluded.avatar != '' AND excluded.updated_at >= stats_user_profiles.updated_at
                              THEN excluded.avatar ELSE stats_user_profiles.avatar END,
                updated_at = CASE WHEN excluded.updated_at > stats_user_profiles.updated_at
                                  THEN excluded.updated_at ELSE stats_user_profiles.updated_at END;
        END;
        CREATE TRIGGER IF NOT EXISTS trg_stats_group_profile_insert AFTER INSERT ON messages
        WHEN COALESCE(NEW.group_id, '') != '' AND COALESCE(NEW.login_id, '') != '' AND NEW.timestamp > 0
        BEGIN
            INSERT INTO stats_group_profiles(login_id, group_id, name, avatar, updated_at)
            VALUES (
                NEW.login_id, NEW.group_id,
                COALESCE(
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.guild.name') END, ''),
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.channel.name') END, ''),
                    ''),
                COALESCE(
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.guild.avatar') END, ''),
                    NULLIF(CASE WHEN json_valid(NEW.payload) THEN json_extract(NEW.payload, '$.channel.avatar') END, ''),
                    ''),
                NEW.timestamp
            )
            ON CONFLICT(login_id, group_id) DO UPDATE SET
                name = CASE WHEN excluded.name != '' AND excluded.updated_at >= stats_group_profiles.updated_at
                            THEN excluded.name ELSE stats_group_profiles.name END,
                avatar = CASE WHEN excluded.avatar != '' AND excluded.updated_at >= stats_group_profiles.updated_at
                              THEN excluded.avatar ELSE stats_group_profiles.avatar END,
                updated_at = CASE WHEN excluded.updated_at > stats_group_profiles.updated_at
                                  THEN excluded.updated_at ELSE stats_group_profiles.updated_at END;
        END;"#,
        )?;
        // 艾特日物化层：message_mentions 窄行按（登录/群/渠道/日/发起/目标）汇总，
        // 触发器 O(1) 维护；查询榜/走势/分群不再逐行扫描 message_mentions 或做 DISTINCT。
        conn.exec_script(
            r#"CREATE TABLE IF NOT EXISTS stats_mentions_daily (
            login_id TEXT NOT NULL,
            group_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            day INTEGER NOT NULL,
            from_user TEXT NOT NULL,
            to_user TEXT NOT NULL,
            cnt INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (login_id, group_id, day, from_user, to_user, channel_id)
        );
        CREATE INDEX IF NOT EXISTS idx_mentions_daily_channel
            ON stats_mentions_daily(login_id, channel_id, day, from_user, to_user);
        CREATE INDEX IF NOT EXISTS idx_mentions_daily_cover ON stats_mentions_daily(
            login_id, group_id, day, from_user, to_user, channel_id, cnt);
        CREATE TRIGGER IF NOT EXISTS trg_mentions_daily_insert AFTER INSERT ON message_mentions
        WHEN COALESCE(NEW.from_user, '') != '' AND COALESCE(NEW.to_user, '') != '' AND NEW.ts > 0
        BEGIN
            INSERT INTO stats_mentions_daily(login_id, group_id, channel_id, day, from_user, to_user, cnt)
            VALUES (
                COALESCE(NEW.login_id, ''), COALESCE(NEW.group_id, ''), COALESCE(NEW.channel_id, ''),
                CAST((NEW.ts + 28800) / 86400 AS INTEGER), NEW.from_user, NEW.to_user, 1
            )
            ON CONFLICT(login_id, group_id, day, from_user, to_user, channel_id) DO UPDATE SET cnt = cnt + 1;
        END;
        CREATE TRIGGER IF NOT EXISTS trg_mentions_daily_delete AFTER DELETE ON message_mentions
        WHEN COALESCE(OLD.from_user, '') != '' AND COALESCE(OLD.to_user, '') != '' AND OLD.ts > 0
        BEGIN
            UPDATE stats_mentions_daily SET cnt = cnt - 1
            WHERE login_id = COALESCE(OLD.login_id, '') AND group_id = COALESCE(OLD.group_id, '')
              AND day = CAST((OLD.ts + 28800) / 86400 AS INTEGER)
              AND from_user = OLD.from_user AND to_user = OLD.to_user
              AND channel_id = COALESCE(OLD.channel_id, '');
            DELETE FROM stats_mentions_daily WHERE cnt <= 0;
        END;"#,
        )?;
        conn.exec_script(
            "CREATE TABLE IF NOT EXISTS jobs (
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
        CREATE UNIQUE INDEX IF NOT EXISTS idx_jobs_dedupe ON jobs(feature, dedupe_key) WHERE dedupe_key IS NOT NULL AND dedupe_key != '';",
        )?;
        Ok(())
    }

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
        let _ = self.execute(
            "INSERT INTO meta(key, value) VALUES('stats_backfill_v1','done') ON CONFLICT(key) DO UPDATE SET value='done'",
            &[],
        );
        Ok(total)
    }

    /// 幂等重建统计物化层（聚合三表 + 身份资料两表）。
    /// 触发器的写开销 O(1)；历史存量只在首次启动或口径版本变化后全量重算一次。
    /// 全程单事务 + 进程内互斥：读连接在提交前始终看到旧的完整快照，不会读到半成品；
    /// 后台重建与首个查询并发调用时也只真正执行一次。
    pub fn ensure_stats_agg(&self) -> Result<i64, String> {
        if self.stats_ready.load(Ordering::Acquire) {
            return Ok(0);
        }
        static ENSURE_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
        let guard = ENSURE_LOCK
            .get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if self.stats_ready.load(Ordering::Acquire) {
            return Ok(0);
        }
        let state = self
            .query(
                "SELECT value FROM meta WHERE key = 'stats_backfill_v1'",
                &[],
            )
            .ok()
            .and_then(|r| {
                r.first()
                    .and_then(|row| row.first())
                    .map(|v| v.as_str().to_string())
            })
            .unwrap_or_else(|| "pending".into());
        let marker = format!("agg_v3:{state}");
        let done = self
            .query("SELECT value FROM meta WHERE key = 'stats_agg_v3'", &[])
            .ok()
            .and_then(|r| {
                r.first()
                    .and_then(|row| row.first())
                    .map(|v| v.as_str() == marker)
            })
            .unwrap_or(false);
        if done {
            self.stats_ready.store(true, Ordering::Release);
            drop(guard);
            return Ok(0);
        }
        let marker_for_db = marker.clone();
        let n = self.transaction(|tx| {
            tx.execute("DELETE FROM stats_daily_agg", &[])?;
            tx.execute("DELETE FROM stats_hour_agg", &[])?;
            tx.execute("DELETE FROM stats_reply_agg", &[])?;
            tx.execute("DELETE FROM stats_user_profiles", &[])?;
            tx.execute("DELETE FROM stats_group_profiles", &[])?;
            tx.execute("DELETE FROM stats_mentions_daily", &[])?;
            let n = tx.execute(
                "INSERT INTO stats_daily_agg(
                    login_id, group_id, channel_id, user_id, day, cnt, chars, text_cnt,
                    image_cnt, voice_cnt, video_cnt, anim_cnt, face_cnt, reply_cnt
                )
                SELECT
                    COALESCE(login_id, ''), COALESCE(group_id, ''), channel_id, COALESCE(user_id, ''),
                    CAST((timestamp + 28800) / 86400 AS INTEGER),
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN COALESCE(msg_chars, 0) > 0 THEN msg_chars ELSE LENGTH(COALESCE(text, '')) END), 0),
                    COALESCE(SUM(CASE WHEN COALESCE(image_count, 0) = 0 AND COALESCE(is_anim, 0) = 0
                        AND CASE WHEN COALESCE(msg_chars, 0) > 0 THEN msg_chars ELSE LENGTH(COALESCE(text, '')) END > 0
                        THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(MAX(0, COALESCE(image_count, 0) - COALESCE(is_anim, 0))), 0),
                    COALESCE(SUM(COALESCE(is_voice, 0)), 0),
                    COALESCE(SUM(COALESCE(is_video, 0)), 0),
                    COALESCE(SUM(COALESCE(is_anim, 0)), 0),
                    COALESCE(SUM(COALESCE(face_count, 0)), 0),
                    COALESCE(SUM(CASE WHEN COALESCE(reply_user, '') != '' AND reply_user != COALESCE(user_id, '') THEN 1 ELSE 0 END), 0)
                FROM messages WHERE timestamp > 0
                GROUP BY COALESCE(login_id, ''), COALESCE(group_id, ''), channel_id,
                         COALESCE(user_id, ''), CAST((timestamp + 28800) / 86400 AS INTEGER)",
                &[],
            )?;
            tx.execute(
                "INSERT INTO stats_reply_agg(login_id, group_id, channel_id, user_id, day, cnt)
                 SELECT COALESCE(login_id, ''), COALESCE(group_id, ''), channel_id, reply_user,
                        CAST((timestamp + 28800) / 86400 AS INTEGER), COUNT(*)
                 FROM messages WHERE timestamp > 0 AND COALESCE(reply_user, '') != ''
                   AND reply_user != COALESCE(user_id, '')
                 GROUP BY COALESCE(login_id, ''), COALESCE(group_id, ''), channel_id, reply_user,
                          CAST((timestamp + 28800) / 86400 AS INTEGER)",
                &[],
            )?;
            tx.execute(
                "INSERT INTO stats_hour_agg(login_id, group_id, channel_id, hour, cnt)
                 SELECT COALESCE(login_id, ''), COALESCE(group_id, ''), channel_id,
                        CAST((timestamp + 28800) / 3600 AS INTEGER), COUNT(*)
                 FROM messages WHERE timestamp > 0
                 GROUP BY COALESCE(login_id, ''), COALESCE(group_id, ''), channel_id,
                          CAST((timestamp + 28800) / 3600 AS INTEGER)",
                &[],
            )?;
            // 每个身份只取最新一条消息的 payload，避免对三百万行逐行解析 JSON。
            tx.execute(
                r#"INSERT INTO stats_user_profiles(login_id, user_id, name, avatar, updated_at)
                SELECT COALESCE(m.login_id, ''), COALESCE(m.user_id, ''),
                    COALESCE(
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.member.name') END, ''),
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.member.nick') END, ''),
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.user.name') END, ''),
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.user.nick') END, ''),
                        ''),
                    COALESCE(
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.user.avatar') END, ''),
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.member.avatar') END, ''),
                        ''),
                    m.timestamp
                FROM messages m
                JOIN (
                    SELECT COALESCE(login_id, '') AS login_id, COALESCE(user_id, '') AS user_id,
                           MAX(id) AS mid
                    FROM messages
                    WHERE COALESCE(user_id, '') != ''
                    GROUP BY 1, 2
                ) latest ON latest.mid = m.id"#,
                &[],
            )?;
            tx.execute(
                r#"INSERT INTO stats_group_profiles(login_id, group_id, name, avatar, updated_at)
                SELECT COALESCE(m.login_id, ''), COALESCE(m.group_id, ''),
                    COALESCE(
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.guild.name') END, ''),
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.channel.name') END, ''),
                        ''),
                    COALESCE(
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.guild.avatar') END, ''),
                        NULLIF(CASE WHEN json_valid(m.payload) THEN json_extract(m.payload, '$.channel.avatar') END, ''),
                        ''),
                    m.timestamp
                FROM messages m
                JOIN (
                    SELECT COALESCE(login_id, '') AS login_id, COALESCE(group_id, '') AS group_id,
                           MAX(id) AS mid
                    FROM messages
                    WHERE COALESCE(group_id, '') != ''
                    GROUP BY 1, 2
                ) latest ON latest.mid = m.id"#,
                &[],
            )?;
            tx.execute(
                r#"INSERT INTO stats_mentions_daily(login_id, group_id, channel_id, day, from_user, to_user, cnt)
                SELECT COALESCE(login_id, ''), COALESCE(group_id, ''), COALESCE(channel_id, ''),
                       CAST((ts + 28800) / 86400 AS INTEGER), from_user, to_user,
                       COUNT(DISTINCT CASE WHEN COALESCE(message_id, '') != ''
                            THEN message_id || ':' || from_user || ':' || to_user
                            ELSE '#' || id END)
                FROM message_mentions
                WHERE COALESCE(from_user, '') != '' AND COALESCE(to_user, '') != '' AND ts > 0
                GROUP BY COALESCE(login_id, ''), COALESCE(group_id, ''), COALESCE(channel_id, ''),
                         CAST((ts + 28800) / 86400 AS INTEGER), from_user, to_user"#,
                &[],
            )?;
            tx.execute(
                "INSERT INTO meta(key, value) VALUES('stats_agg_v3', ?)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                &[SqlVal::Text(marker_for_db)],
            )?;
            Ok(n)
        })?;
        self.stats_ready.store(true, Ordering::Release);
        drop(guard);
        Ok(n)
    }

    /// SQLite 在线备份到目标路径（迁移/手工备份使用）。
    pub fn backup_to(&self, dst_path: &Path) -> Result<(), String> {
        let dst = Conn::open(dst_path, false, false)?;
        let src_ptr = self.write.lock().unwrap_or_else(|e| e.into_inner()).raw;
        let backup = unsafe {
            ffi::sqlite3_backup_init(
                dst.raw,
                c"main".as_ptr().cast(),
                src_ptr,
                c"main".as_ptr().cast(),
            )
        };
        if backup.is_null() {
            return Err(format!("backup init failed: {}", dst.err()));
        }
        let mut rc;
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
        if rc == ffi::SQLITE_DONE && finish == ffi::SQLITE_OK {
            Ok(())
        } else {
            Err(format!("backup rc={rc} finish={finish}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn temp_db(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "acumen-storage-{tag}-{}-{nanos}.db",
            std::process::id()
        ))
    }

    #[test]
    fn transaction_rolls_back_and_commits_atomically() {
        let path = temp_db("tx");
        let db = Db::open(&path).unwrap();
        db.execute(
            "INSERT INTO meta(key, value) VALUES(?, ?)",
            &[SqlVal::Text("k".into()), SqlVal::Text("v".into())],
        )
        .unwrap();
        let failed: Result<(), String> = db.transaction(|tx| {
            tx.execute(
                "INSERT INTO meta(key, value) VALUES(?, ?)",
                &[SqlVal::Text("k2".into()), SqlVal::Text("v2".into())],
            )?;
            Err("boom".into())
        });
        assert!(failed.is_err());
        let rows = db
            .query("SELECT value FROM meta WHERE key = 'k2'", &[])
            .unwrap();
        assert!(rows.is_empty());
        db.transaction(|tx| {
            tx.execute(
                "UPDATE meta SET value = ? WHERE key = ?",
                &[SqlVal::Text("v3".into()), SqlVal::Text("k".into())],
            )?;
            Ok(())
        })
        .unwrap();
        let rows = db
            .query("SELECT value FROM meta WHERE key = 'k'", &[])
            .unwrap();
        assert_eq!(rows[0][0].as_str(), "v3");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn readonly_query_limited_reports_columns_and_blocks_writes() {
        let path = temp_db("limited");
        let db = Db::open(&path).unwrap();
        db.exec("CREATE TABLE t(name TEXT, n INTEGER);").unwrap();
        for i in 0..5i64 {
            db.execute(
                "INSERT INTO t(name, n) VALUES(?, ?)",
                &[SqlVal::Text(format!("row-{i}")), SqlVal::Int(i)],
            )
            .unwrap();
        }
        let ro = Db::open_readonly(&path).unwrap();
        let out = ro
            .query_limited("SELECT name, n FROM t ORDER BY n", &[], 3)
            .unwrap();
        assert_eq!(out.columns, vec!["name", "n"]);
        assert_eq!(out.rows.len(), 3);
        assert!(out.truncated);
        assert_eq!(out.rows[2][0].as_str(), "row-2");
        assert!(ro.query_limited("DELETE FROM t", &[], 10).is_err());
        let _ = ro.query_limited("PRAGMA query_only=OFF", &[], 10);
        assert!(ro.query_limited("DELETE FROM t", &[], 10).is_err());
        let all = ro
            .query_limited("SELECT n FROM t ORDER BY n", &[], 10)
            .unwrap();
        assert_eq!(all.rows.len(), 5);
        assert!(!all.truncated);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn stats_agg_triggers_and_backfill_stay_exact() {
        let path = temp_db("stats-agg");
        let db = Db::open(&path).unwrap();
        db.execute(
            "INSERT INTO messages(platform, login_id, group_id, channel_id, user_id, timestamp, msg_chars, image_count, is_anim, face_count, reply_user)
             VALUES('red','red:1','337','red:group:337','u1',1764067200,10,0,0,2,''),
                    ('red','red:1','337','red:group:337','u2',1764067260,7,1,0,0,'u1'),
                    ('red','red:1','337','red:group:337','u1',1764153600,4,0,1,3,'')",
            &[],
        )
        .unwrap();
        let before = db
            .query("SELECT SUM(cnt), SUM(chars), SUM(text_cnt), SUM(image_cnt), SUM(anim_cnt), SUM(face_cnt), SUM(reply_cnt) FROM stats_daily_agg", &[])
            .unwrap();
        assert_eq!(before[0][0].as_i64(), 3);
        assert_eq!(before[0][1].as_i64(), 21);
        assert_eq!(before[0][2].as_i64(), 1);
        assert_eq!(before[0][3].as_i64(), 1);
        assert_eq!(before[0][4].as_i64(), 1);
        assert_eq!(before[0][5].as_i64(), 5);
        assert_eq!(before[0][6].as_i64(), 1);
        let reply = db
            .query("SELECT user_id, cnt FROM stats_reply_agg", &[])
            .unwrap();
        assert_eq!(reply.len(), 1);
        assert_eq!(reply[0][0].as_str(), "u1");
        assert_eq!(reply[0][1].as_i64(), 1);
        let hours = db
            .query("SELECT COUNT(*), SUM(cnt) FROM stats_hour_agg", &[])
            .unwrap();
        assert_eq!(hours[0][1].as_i64(), 3);
        // 艾特日物化层：重复 message_id/目标行在触发器增量下累计、回填时仍按去重口径。
        db.execute(
            "INSERT INTO message_mentions(ts, login_id, group_id, channel_id, message_id, from_user, to_user)
             VALUES(1764067200,'red:1','337','red:group:337','m1','u1','u2'),
                   (1764067210,'red:1','337','red:group:337','m2','u2','u1')",
            &[],
        )
        .unwrap();
        let md = db
            .query("SELECT COUNT(*), SUM(cnt) FROM stats_mentions_daily", &[])
            .unwrap();
        assert_eq!(md[0][0].as_i64(), 2);
        assert_eq!(md[0][1].as_i64(), 2);
        assert_eq!(db.ensure_stats_agg().unwrap(), 3);
        assert_eq!(db.ensure_stats_agg().unwrap(), 0);
        db.execute("DELETE FROM message_mentions WHERE message_id = 'm2'", &[])
            .unwrap();
        let md2 = db
            .query("SELECT COUNT(*), SUM(cnt) FROM stats_mentions_daily", &[])
            .unwrap();
        assert_eq!(md2[0][0].as_i64(), 1);
        assert_eq!(md2[0][1].as_i64(), 1);
        db.execute("DELETE FROM messages WHERE timestamp = 1764067260", &[])
            .unwrap();
        let after = db
            .query(
                "SELECT SUM(cnt), SUM(chars), SUM(image_cnt), SUM(reply_cnt) FROM stats_daily_agg",
                &[],
            )
            .unwrap();
        assert_eq!(after[0][0].as_i64(), 2);
        assert_eq!(after[0][1].as_i64(), 14);
        assert_eq!(after[0][2].as_i64(), 0);
        assert_eq!(after[0][3].as_i64(), 0);
        assert_eq!(
            db.query("SELECT COUNT(*) FROM stats_reply_agg", &[])
                .unwrap()[0][0]
                .as_i64(),
            0
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn statement_cache_and_batch_execution_are_fast() {
        let path = temp_db("cache");
        let db = Db::open(&path).unwrap();
        db.exec("CREATE TABLE bench(v INTEGER);").unwrap();
        let started = Instant::now();
        db.transaction(|tx| {
            for i in 0..10_000i64 {
                tx.execute("INSERT INTO bench(v) VALUES(?)", &[SqlVal::Int(i)])?;
            }
            Ok(())
        })
        .unwrap();
        let elapsed = started.elapsed();
        let count = db.query("SELECT COUNT(*) FROM bench", &[]).unwrap()[0][0].as_i64();
        assert_eq!(count, 10_000);
        assert!(
            elapsed.as_secs_f64() < 1.0,
            "10000 cached inserts should be fast, took {elapsed:?}"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn stats_profiles_capture_latest_identity_and_skip_self_replies() {
        let path = temp_db("stats-profiles");
        let db = Db::open(&path).unwrap();
        let payload_a = r#"{"user":{"id":"u1","name":"甲","avatar":"https://a/1.png"},"member":{"name":"甲甲"},"guild":{"id":"g1","name":"一群","avatar":"https://a/g.png"}}"#;
        let payload_b = r#"{"user":{"id":"u1","name":"新名","avatar":"https://a/2.png"},"guild":{"id":"g1","name":"新群名"}}"#;
        db.execute(
            "INSERT INTO messages(platform, login_id, group_id, channel_id, user_id, timestamp, msg_chars, payload, reply_user, text)
             VALUES('red','red:1','g1','g1','u1',1764067200,3,?, '', 'abc'),
                    ('red','red:1','g1','g1','u1',1764067260,3,?, 'u1', 'self'),
                    ('red','red:1','g1','g1','u2',1764067320,3,?, 'u1', 'reply')",
            &[
                SqlVal::Text(payload_a.into()),
                SqlVal::Text(payload_b.into()),
                SqlVal::Text(payload_a.into()),
            ],
        )
        .unwrap();
        let prof = db
            .query(
                "SELECT name, avatar FROM stats_user_profiles WHERE user_id = 'u1'",
                &[],
            )
            .unwrap();
        assert_eq!(prof[0][0].as_str(), "新名");
        assert_eq!(prof[0][1].as_str(), "https://a/2.png");
        let new = db
            .query(
                "SELECT name, avatar FROM stats_user_profiles WHERE user_id = 'u2'",
                &[],
            )
            .unwrap();
        assert_eq!(new[0][0].as_str(), "甲甲");
        let grp = db
            .query(
                "SELECT name, avatar FROM stats_group_profiles WHERE group_id = 'g1'",
                &[],
            )
            .unwrap();
        assert_eq!(grp[0][0].as_str(), "一群");
        // 自回复不计入回复他人与 stats_reply_agg。
        let daily = db
            .query("SELECT SUM(reply_cnt) FROM stats_daily_agg", &[])
            .unwrap();
        assert_eq!(daily[0][0].as_i64(), 1);
        let reply = db
            .query(
                "SELECT SUM(cnt) FROM stats_reply_agg WHERE user_id = 'u1'",
                &[],
            )
            .unwrap();
        assert_eq!(reply[0][0].as_i64(), 1);
        // 重建物化层同样保留最新资料（u1 最新一条为 payload_b）。
        db.execute("DELETE FROM meta WHERE key = 'stats_agg_v3'", &[])
            .unwrap();
        // 直接调用内部重建（测试进程内的 stats_ready 置回 false 需要新实例）
        let db2 = Db::open(&path).unwrap();
        db2.ensure_stats_agg().unwrap();
        let prof2 = db2
            .query(
                "SELECT name, avatar FROM stats_user_profiles WHERE user_id = 'u1'",
                &[],
            )
            .unwrap();
        assert_eq!(prof2[0][0].as_str(), "新名");
        assert_eq!(prof2[0][1].as_str(), "https://a/2.png");
        assert_eq!(prof2.len(), 1);
        let _ = std::fs::remove_file(path);
    }
}
