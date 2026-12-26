//! 长期记忆检索：基于独立 SQLite FTS5 索引与 jieba 分词的海量消息全文搜索。
//!
//! 设计要点：
//! - 索引独立存于 data/search.db，不膨胀也不阻塞主消息库 acumen.db；WAL + busy_timeout 支持
//!   宿主后台索引与离线 CLI/并发读取。
//! - 只把分词后的文本交给 FTS5（unicode61），中文按 jieba cut_for_search 词粒度建索引；查询用
//!   jieba cut + 末词前缀匹配，覆盖搜索即输场景；多词先 AND，零结果再自动放宽为 OR。
//! - rowid 与 messages.id 一一对应；按 id 高水位增量同步，入库后宿主立即唤醒索引任务。
//! - BM25 排序并对原文精确包含整句的结果加权，随后按时间新旧打破平局；片段与高亮在 Rust 侧生成，
//!   返回结构化 pieces（前端只负责转义渲染，避免任何 HTML 注入）。
//! - 作用域由宿主服务层强制：群授权只能搜本群，私聊授权只能搜本对话，并绑定 login_id。
use crate::db::{Db, SqlVal};
use crate::instance::Instance;
use crate::util::now_secs;
use jieba_rs::Jieba;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

const SCHEMA_VERSION: &str = "2";
const MAX_QUERY_CHARS: usize = 120;
const MAX_TERMS: usize = 12;
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 100;
const MAX_OFFSET: usize = 300;
const SNIPPET_BEFORE: usize = 32;
const SNIPPET_AFTER: usize = 96;

pub const FLAG_IMAGE: i64 = 1;
pub const FLAG_REPLY: i64 = 2;
pub const FLAG_VOICE: i64 = 4;
pub const FLAG_VIDEO: i64 = 8;
pub const FLAG_ANIM: i64 = 16;
pub const FLAG_FACE: i64 = 32;
pub const FLAG_MENTION: i64 = 64;

pub struct SearchIndex {
    path: PathBuf,
    /// 写连接：索引增量、DDL 与 meta 写入。
    db: Db,
    /// 读连接：检索/状态/分面；与后台批量索引事务分离，避免读到未提交批次或被阻塞。
    ro: Db,
    jieba: OnceLock<Jieba>,
    wake: tokio::sync::Notify,
    building: AtomicBool,
    write_lock: Mutex<()>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchParams {
    pub query: String,
    pub limit: usize,
    pub offset: usize,
    pub channel_id: Option<String>,
    pub channel_ids: Vec<String>,
    pub group_id: Option<String>,
    pub user_id: Option<String>,
    pub platform: Option<String>,
    pub login_id: Option<String>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub kind: Option<String>,
    /// true 时所有词按 OR 匹配（长期回忆召回等场景），默认 AND。
    pub any_terms: bool,
}

impl SearchParams {
    pub fn from_value(v: &Value) -> Self {
        let s = |key: &str| {
            v.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
        };
        let n = |key: &str| {
            v.get(key).and_then(|x| {
                x.as_i64()
                    .or_else(|| x.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
            })
        };
        Self {
            query: s("query").or_else(|| s("q")).unwrap_or_default(),
            limit: n("limit")
                .unwrap_or(DEFAULT_LIMIT as i64)
                .clamp(1, MAX_LIMIT as i64) as usize,
            offset: n("offset").unwrap_or(0).clamp(0, MAX_OFFSET as i64) as usize,
            channel_id: s("channel_id").or_else(|| s("channel")),
            channel_ids: Vec::new(),
            group_id: s("group_id").or_else(|| s("group")),
            user_id: s("user_id").or_else(|| s("user")),
            platform: s("platform"),
            login_id: s("login_id").or_else(|| s("login")),
            since: n("since"),
            until: n("until").or_else(|| n("before")),
            kind: s("kind"),
            any_terms: matches!(s("mode").as_deref(), Some("any" | "or"))
                || matches!(s("match").as_deref(), Some("any" | "or")),
        }
    }
}

pub struct SyncReport {
    pub scanned: usize,
    pub indexed: usize,
    pub last_id: i64,
    pub indexed_rows: i64,
    pub high_water: i64,
    pub seconds: f64,
}

fn meta_get(db: &Db, key: &str) -> Option<String> {
    db.query(
        "SELECT value FROM meta WHERE key = ?",
        &[SqlVal::Text(key.to_string())],
    )
    .ok()
    .and_then(|rows| rows.into_iter().next())
    .and_then(|r| r.into_iter().next())
    .map(|v| v.as_str().to_string())
}

fn meta_set(db: &Db, key: &str, value: &str) -> Result<(), String> {
    db.execute("INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        &[SqlVal::Text(key.to_string()), SqlVal::Text(value.to_string())])?;
    Ok(())
}

fn create_schema(db: &Db) -> Result<(), String> {
    db.exec("CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS groups(channel_id TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', count INTEGER NOT NULL DEFAULT 0, last_ts INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS users(channel_id TEXT NOT NULL, user_id TEXT NOT NULL, name TEXT NOT NULL DEFAULT '', count INTEGER NOT NULL DEFAULT 0, last_ts INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(channel_id, user_id));
        CREATE INDEX IF NOT EXISTS idx_users_channel_count ON users(channel_id, count);")?;
    // 分词只放 FTS5；原文与元数据放普通 docs 表。避免 FTS5 命中排序时连带物化整行内容导致高频词查询秒级。
    // docs 的二级索引在首次追平后一次性建立（见 ensure_docs_indexes），避免首建 300 万行时逐行维护 8 棵 B 树。
    db.exec("CREATE VIRTUAL TABLE IF NOT EXISTS msg_fts USING fts5(tokens, tokenize = 'unicode61 remove_diacritics 0');
        CREATE TABLE IF NOT EXISTS docs(
            id INTEGER PRIMARY KEY, plain TEXT NOT NULL, sender TEXT NOT NULL DEFAULT '',
            channel_name TEXT NOT NULL DEFAULT '', group_name TEXT NOT NULL DEFAULT '',
            platform TEXT NOT NULL DEFAULT '', login_id TEXT NOT NULL DEFAULT '',
            channel_id TEXT NOT NULL DEFAULT '', group_id TEXT NOT NULL DEFAULT '',
            user_id TEXT NOT NULL DEFAULT '', ts INTEGER NOT NULL DEFAULT 0,
            flags INTEGER NOT NULL DEFAULT 0, message_id TEXT NOT NULL DEFAULT '',
            reply_user TEXT NOT NULL DEFAULT '', image_count INTEGER NOT NULL DEFAULT 0
        );")?;
    Ok(())
}

fn ensure_docs_indexes(db: &Db) -> Result<(), String> {
    db.exec(
        "CREATE INDEX IF NOT EXISTS idx_docs_ts ON docs(ts);
        CREATE INDEX IF NOT EXISTS idx_docs_channel_ts ON docs(channel_id, ts);
        CREATE INDEX IF NOT EXISTS idx_docs_user_ts ON docs(user_id, ts);
        CREATE INDEX IF NOT EXISTS idx_docs_image_ts ON docs(ts) WHERE (flags & 1) != 0;
        CREATE INDEX IF NOT EXISTS idx_docs_reply_ts ON docs(ts) WHERE (flags & 2) != 0;
        CREATE INDEX IF NOT EXISTS idx_docs_voice_ts ON docs(ts) WHERE (flags & 4) != 0;
        CREATE INDEX IF NOT EXISTS idx_docs_video_ts ON docs(ts) WHERE (flags & 8) != 0;
        CREATE INDEX IF NOT EXISTS idx_docs_mention_ts ON docs(ts) WHERE (flags & 64) != 0;",
    )?;
    meta_set(db, "docs_indexes", "ready")?;
    Ok(())
}

fn drop_schema(db: &Db) -> Result<(), String> {
    db.exec("DROP TABLE IF EXISTS msg_fts; DROP TABLE IF EXISTS docs; DROP TABLE IF EXISTS groups; DROP TABLE IF EXISTS users; DROP TABLE IF EXISTS meta;")?;
    Ok(())
}

impl SearchIndex {
    pub fn open(instance: &Instance) -> Result<Arc<Self>, String> {
        let path = instance.data_dir().join("search.db");
        let open_try = || -> Result<Self, String> {
            let db = Db::open_aux(&path)?;
            let existing = meta_get(&db, "schema");
            if existing.as_deref() != Some(SCHEMA_VERSION) {
                if db
                    .query(
                        "SELECT name FROM sqlite_master WHERE type='table' AND name='msg_fts'",
                        &[],
                    )
                    .map(|r| !r.is_empty())
                    .unwrap_or(false)
                {
                    drop_schema(&db)?;
                }
                create_schema(&db)?;
                meta_set(&db, "schema", SCHEMA_VERSION)?;
                meta_set(&db, "indexed_rows", "0")?;
                meta_set(&db, "high_water", "0")?;
                meta_set(&db, "updated_at", "0")?;
            } else {
                create_schema(&db)?;
            }
            let ro = Db::open_aux(&path)?;
            Ok(Self {
                path: path.clone(),
                db,
                ro,
                jieba: OnceLock::new(),
                wake: tokio::sync::Notify::new(),
                building: AtomicBool::new(false),
                write_lock: Mutex::new(()),
            })
        };
        match open_try() {
            Ok(ix) => Ok(Arc::new(ix)),
            Err(first) => {
                // 辅助索引损坏不应阻止宿主启动：把旧文件移走隔离后重建一次。
                let stamp = now_secs();
                for suffix in ["", "-wal", "-shm"] {
                    let src = PathBuf::from(format!("{}{suffix}", path.display()));
                    if src.exists() {
                        let dst =
                            PathBuf::from(format!("{}{suffix}.corrupt-{stamp}", path.display()));
                        let _ = std::fs::rename(&src, &dst);
                    }
                }
                let ix = open_try().map_err(|e| {
                    format!("search index init failed: {e} (first attempt: {first})")
                })?;
                Ok(Arc::new(ix))
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn notify(&self) {
        self.wake.notify_one();
    }
    pub fn wake(&self) -> &tokio::sync::Notify {
        &self.wake
    }
    pub fn is_building(&self) -> bool {
        self.building.load(Ordering::Relaxed)
    }

    fn jieba(&self) -> &Jieba {
        self.jieba.get_or_init(Jieba::new)
    }

    fn indexed_rows(&self) -> i64 {
        meta_get(&self.db, "indexed_rows")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0)
    }

    fn high_water(&self) -> i64 {
        meta_get(&self.db, "high_water")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0)
    }

    pub fn status(&self) -> Value {
        let indexed = meta_get(&self.ro, "indexed_rows")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let high = meta_get(&self.ro, "high_water")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let updated = meta_get(&self.ro, "updated_at")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        let building = self.is_building();
        json!({
            "schema": SCHEMA_VERSION,
            "indexed_rows": indexed,
            "high_water": high,
            "updated_at": updated,
            "size_bytes": size,
            "building": building,
            "ready": !building && indexed > 0,
        })
    }

    fn rebuild_schema(&self) -> Result<(), String> {
        let _g = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        drop_schema(&self.db)?;
        create_schema(&self.db)?;
        meta_set(&self.db, "schema", SCHEMA_VERSION)?;
        meta_set(&self.db, "indexed_rows", "0")?;
        meta_set(&self.db, "high_water", "0")?;
        meta_set(&self.db, "updated_at", "0")?;
        Ok(())
    }

    pub fn rebuild(&self) -> Result<(), String> {
        self.rebuild_schema()
    }

    /// 源库被重建/截断时（MAX(id) 小于索引高水位）自动清空索引重来，避免留下幽灵结果。
    fn reset_if_source_truncated(&self, main: &Db) -> Result<(), String> {
        let high = self.high_water();
        if high <= 0 {
            return Ok(());
        }
        let max_id = main
            .query("SELECT COALESCE(MAX(id), 0) FROM messages", &[])
            .ok()
            .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
            .unwrap_or(0);
        if max_id < high {
            self.rebuild_schema()?;
        }
        Ok(())
    }

    fn extract_payload_names(payload: &str) -> (String, String, String) {
        let Ok(v) = serde_json::from_str::<Value>(payload) else {
            return (String::new(), String::new(), String::new());
        };
        let text = |vals: &[Option<&str>]| {
            vals.iter()
                .flatten()
                .map(|s| s.trim())
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .to_string()
        };
        let sender = text(&[
            v.pointer("/member/name").and_then(Value::as_str),
            v.pointer("/member/nick").and_then(Value::as_str),
            v.pointer("/user/name").and_then(Value::as_str),
            v.pointer("/user/nick").and_then(Value::as_str),
            v.get("member_nick").and_then(Value::as_str),
            v.get("user_name").and_then(Value::as_str),
        ]);
        let channel_name = text(&[
            v.pointer("/channel/name").and_then(Value::as_str),
            v.pointer("/guild/name").and_then(Value::as_str),
            v.get("guild_name").and_then(Value::as_str),
        ]);
        let group_name = text(&[
            v.pointer("/guild/name").and_then(Value::as_str),
            v.get("guild_name").and_then(Value::as_str),
            v.pointer("/channel/name").and_then(Value::as_str),
        ]);
        (sender, channel_name, group_name)
    }

    fn index_tokens(&self, text: &str) -> String {
        let mut out: Vec<String> = Vec::new();
        for tok in self.jieba().cut_for_search(text, true) {
            let normalized = normalize_token(tok.word);
            if !normalized.is_empty() {
                out.push(normalized);
            }
        }
        out.join(" ")
    }

    fn index_batch(&self, main: &Db, limit: usize) -> Result<SyncReport, String> {
        let started = Instant::now();
        let _g = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.db.exec("BEGIN IMMEDIATE")?;
        let outcome = self.index_batch_inner(main, limit);
        match outcome {
            Ok(report) => {
                self.db.exec("COMMIT")?;
                Ok(SyncReport {
                    seconds: started.elapsed().as_secs_f64(),
                    ..report
                })
            }
            Err(e) => {
                let _ = self.db.exec("ROLLBACK");
                Err(e)
            }
        }
    }

    fn index_batch_inner(&self, main: &Db, limit: usize) -> Result<SyncReport, String> {
        let high = self.high_water();
        let rows = main.query(
            "SELECT id, platform, login_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, image_count, is_anim, is_voice, is_video, face_count, mention_count, reply_user FROM messages WHERE id > ? ORDER BY id ASC LIMIT ?",
            &[SqlVal::Int(high), SqlVal::Int(limit.max(1) as i64)],
        )?;
        if rows.is_empty() {
            return Ok(SyncReport {
                scanned: 0,
                indexed: 0,
                last_id: high,
                indexed_rows: self.indexed_rows(),
                high_water: high,
                seconds: 0.0,
            });
        }
        let mut indexed = 0i64;
        let mut last_id = high;
        let mut group_updates: HashMap<String, (String, i64, i64)> = HashMap::new();
        let mut user_updates: HashMap<(String, String), (String, i64, i64)> = HashMap::new();
        for row in &rows {
            let id = row[0].as_i64();
            if id > last_id {
                last_id = id;
            }
            let platform = row[1].as_str().to_string();
            let login_id = row[2].as_str().to_string();
            let channel_id = row[3].as_str().to_string();
            let group_id = row[4].as_str().to_string();
            let user_id = row[5].as_str().to_string();
            let message_id = row[6].as_str().to_string();
            let text = row[7].as_str().to_string();
            let payload = row[8].as_str();
            let ts = row[9].as_i64();
            let image_count = row[10].as_i64().max(0);
            let is_anim = row[11].as_i64();
            let is_voice = row[12].as_i64();
            let is_video = row[13].as_i64();
            let face_count = row[14].as_i64();
            let mention_count = row[15].as_i64();
            let reply_user = row[16].as_str().to_string();
            if text.trim().is_empty() {
                continue;
            }
            let tokens = self.index_tokens(&text);
            if tokens.is_empty() {
                continue;
            }
            let (sender, channel_name, group_name) = Self::extract_payload_names(payload);
            let mut flags = 0i64;
            if image_count > 0 {
                flags |= FLAG_IMAGE;
            }
            if is_anim != 0 {
                flags |= FLAG_ANIM;
            }
            if is_voice != 0 {
                flags |= FLAG_VOICE;
            }
            if is_video != 0 {
                flags |= FLAG_VIDEO;
            }
            if face_count > 0 {
                flags |= FLAG_FACE;
            }
            if mention_count > 0 {
                flags |= FLAG_MENTION;
            }
            if !reply_user.is_empty() {
                flags |= FLAG_REPLY;
            }
            self.db.execute(
                "INSERT OR REPLACE INTO msg_fts(rowid, tokens) VALUES(?,?)",
                &[SqlVal::Int(id), SqlVal::Text(tokens)],
            )?;
            self.db.execute(
                "INSERT OR REPLACE INTO docs(id, plain, sender, channel_name, group_name, platform, login_id, channel_id, group_id, user_id, ts, flags, message_id, reply_user, image_count)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    SqlVal::Int(id), SqlVal::Text(text), SqlVal::Text(sender.clone()),
                    SqlVal::Text(channel_name.clone()), SqlVal::Text(group_name.clone()), SqlVal::Text(platform),
                    SqlVal::Text(login_id), SqlVal::Text(channel_id.clone()), SqlVal::Text(group_id.clone()),
                    SqlVal::Text(user_id.clone()), SqlVal::Int(ts), SqlVal::Int(flags), SqlVal::Text(message_id),
                    SqlVal::Text(reply_user), SqlVal::Int(image_count),
                ],
            )?;
            indexed += 1;
            if !channel_id.is_empty() {
                let g = group_updates
                    .entry(channel_id.clone())
                    .or_insert_with(|| (String::new(), 0, 0));
                if !channel_name.is_empty() && ts >= g.2 {
                    g.0 = channel_name.clone();
                }
                g.1 += 1;
                if ts > g.2 {
                    g.2 = ts;
                }
            }
            if !channel_id.is_empty() && !user_id.is_empty() {
                let u = user_updates
                    .entry((channel_id.clone(), user_id.clone()))
                    .or_insert_with(|| (String::new(), 0, 0));
                if !sender.is_empty() && ts >= u.2 {
                    u.0 = sender.clone();
                }
                u.1 += 1;
                if ts > u.2 {
                    u.2 = ts;
                }
            }
        }
        for (channel_id, (name, count, last_ts)) in &group_updates {
            self.db.execute(
                "INSERT INTO groups(channel_id, name, count, last_ts) VALUES(?,?,?,?) ON CONFLICT(channel_id) DO UPDATE SET count = count + excluded.count, name = CASE WHEN excluded.name != '' AND excluded.last_ts >= last_ts THEN excluded.name ELSE name END, last_ts = MAX(last_ts, excluded.last_ts)",
                &[SqlVal::Text(channel_id.clone()), SqlVal::Text(name.clone()), SqlVal::Int(*count), SqlVal::Int(*last_ts)],
            )?;
        }
        for ((channel_id, user_id), (name, count, last_ts)) in &user_updates {
            self.db.execute(
                "INSERT INTO users(channel_id, user_id, name, count, last_ts) VALUES(?,?,?,?,?) ON CONFLICT(channel_id, user_id) DO UPDATE SET count = count + excluded.count, name = CASE WHEN excluded.name != '' AND excluded.last_ts >= last_ts THEN excluded.name ELSE name END, last_ts = MAX(last_ts, excluded.last_ts)",
                &[SqlVal::Text(channel_id.clone()), SqlVal::Text(user_id.clone()), SqlVal::Text(name.clone()), SqlVal::Int(*count), SqlVal::Int(*last_ts)],
            )?;
        }
        let total_indexed = self.indexed_rows() + indexed;
        meta_set(&self.db, "high_water", &last_id.to_string())?;
        meta_set(&self.db, "indexed_rows", &total_indexed.to_string())?;
        meta_set(&self.db, "updated_at", &now_secs().to_string())?;
        Ok(SyncReport {
            scanned: rows.len(),
            indexed: indexed as usize,
            last_id,
            indexed_rows: total_indexed,
            high_water: last_id,
            seconds: 0.0,
        })
    }

    /// 追平增量；max_batches=0 表示一直追到没有新消息。
    pub fn sync_pending(&self, main: &Db, max_batches: usize) -> Result<SyncReport, String> {
        self.reset_if_source_truncated(main)?;
        let mut total_scanned = 0usize;
        let mut total_indexed = 0usize;
        let mut batches = 0usize;
        let mut last_id = self.high_water();
        let mut indexed_rows = self.indexed_rows();
        let mut caught_up = false;
        let started = Instant::now();
        loop {
            if max_batches > 0 && batches >= max_batches {
                break;
            }
            let batch_size = 1000usize;
            let r = self.index_batch(main, batch_size)?;
            total_scanned += r.scanned;
            total_indexed += r.indexed;
            last_id = r.last_id;
            indexed_rows = r.indexed_rows;
            batches += 1;
            if r.scanned < batch_size {
                caught_up = true;
                break;
            }
        }
        if caught_up && meta_get(&self.db, "docs_indexes").as_deref() != Some("ready") {
            let _g = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
            if meta_get(&self.db, "docs_indexes").as_deref() != Some("ready") {
                ensure_docs_indexes(&self.db)?;
            }
        }
        Ok(SyncReport {
            scanned: total_scanned,
            indexed: total_indexed,
            last_id,
            indexed_rows,
            high_water: last_id,
            seconds: started.elapsed().as_secs_f64(),
        })
    }

    pub fn search(&self, params: &SearchParams) -> Result<Value, String> {
        let started = Instant::now();
        let raw_query = params.query.trim();
        if raw_query.chars().count() > MAX_QUERY_CHARS {
            return Err(format!("搜索词过长（最多 {MAX_QUERY_CHARS} 个字符）"));
        }
        let limit = params.limit.clamp(1, MAX_LIMIT);
        let offset = params.offset.min(MAX_OFFSET);
        let filter = DocFilter::from_params(params)?;
        let jieba = self.jieba();
        let terms = query_terms(jieba, raw_query);
        if terms.is_empty() {
            return Ok(json!({
                "ok": true, "query": raw_query, "terms": [], "count": 0, "results": [],
                "has_more": false, "relaxed": false, "limit": limit, "offset": offset,
                "elapsed_ms": elapsed_ms(started), "index": self.status(),
            }));
        }
        let needed = (offset + limit + 1).min(MAX_OFFSET + MAX_LIMIT + 1);
        let can_relax = !params.any_terms
            && terms.len() >= 2
            && terms.len() <= 3
            && terms.iter().all(|t| t.chars().count() >= 2);
        let (mut hits, relaxed) = if params.any_terms {
            (self.query_phase(&terms, true, &filter, needed)?, false)
        } else {
            let primary = self.query_phase(&terms, false, &filter, needed)?;
            if primary.is_empty() && can_relax {
                let fallback = self.query_phase(&terms, true, &filter, needed)?;
                (fallback, true)
            } else {
                (primary, false)
            }
        };
        let plain_query = raw_query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("")
            .to_lowercase();
        rerank_hits(&mut hits, &plain_query);
        let start = offset.min(hits.len());
        let has_more = hits.len() > start + limit;
        let rows: Vec<Vec<SqlVal>> = hits
            .into_iter()
            .skip(start)
            .take(limit)
            .map(|h| h.row)
            .collect();
        let needles: Vec<Vec<char>> = terms.iter().map(|t| t.chars().collect()).collect();
        let results: Vec<Value> = rows
            .iter()
            .map(|r| result_json(r, &needles, &plain_query))
            .collect();
        Ok(json!({
            "ok": true, "query": raw_query, "terms": terms, "count": results.len(), "results": results,
            "has_more": has_more, "relaxed": relaxed, "limit": limit, "offset": offset,
            "elapsed_ms": elapsed_ms(started), "index": self.status(),
        }))
    }

    fn fts_ranked(&self, expr: &str, limit: usize) -> Result<Vec<(i64, f64)>, String> {
        let rows = self.ro.query(
            "SELECT rowid, bm25(msg_fts) FROM msg_fts WHERE msg_fts MATCH ? ORDER BY bm25(msg_fts) ASC LIMIT ?",
            &[SqlVal::Text(expr.to_string()), SqlVal::Int(limit as i64)],
        )?;
        Ok(rows
            .iter()
            .map(|r| {
                let rank = r
                    .get(1)
                    .map(|v| v.as_str().trim().parse::<f64>().unwrap_or(0.0))
                    .unwrap_or(0.0);
                (r[0].as_i64(), rank)
            })
            .collect())
    }

    fn fetch_docs(
        &self,
        ids: &[i64],
        filter: &DocFilter,
    ) -> Result<HashMap<i64, Vec<SqlVal>>, String> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let marks = vec!["?"; ids.len()].join(",");
        let mut sql = format!("SELECT {DOC_SELECT_COLS} FROM docs d WHERE d.id IN ({marks})");
        let mut args: Vec<SqlVal> = ids.iter().map(|id| SqlVal::Int(*id)).collect();
        let (where_sql, filter_args) = filter.where_sql();
        if !where_sql.is_empty() {
            sql.push_str(" AND ");
            sql.push_str(&where_sql);
            args.extend(filter_args);
        }
        let rows = self.ro.query(&sql, &args)?;
        let mut map = HashMap::with_capacity(rows.len());
        for row in rows {
            map.insert(row[0].as_i64(), row);
        }
        Ok(map)
    }

    /// 先只按 FTS rowid + BM25 取候选，再按主键回表 docs 并应用筛选；筛选后不足一页时逐步放宽候选数并最终回退到限定范围的 LIKE 扫描。
    fn query_phase(
        &self,
        terms: &[String],
        any: bool,
        filter: &DocFilter,
        needed: usize,
    ) -> Result<Vec<Hit>, String> {
        let expr = fts_expr(terms, any, !any);
        let needed = needed.max(1);
        let has_filters = !filter.is_empty();
        let max_candidates = 2500usize;
        let mut cand_limit = if has_filters {
            needed.saturating_add(10).saturating_mul(4).clamp(300, 1200)
        } else {
            (needed + 30).min(MAX_OFFSET + MAX_LIMIT + 60)
        };
        let mut hits: Vec<Hit> = Vec::new();
        loop {
            let cand = self.fts_ranked(&expr, cand_limit)?;
            let total = cand.len();
            if cand.is_empty() {
                break;
            }
            let ids: Vec<i64> = cand.iter().map(|(id, _)| *id).collect();
            let mut docs = self.fetch_docs(&ids, filter)?;
            let mut fetched = Vec::with_capacity(cand.len());
            for (id, bm) in cand {
                if let Some(row) = docs.remove(&id) {
                    fetched.push(Hit { row, score: -bm });
                }
            }
            hits = fetched;
            if !has_filters
                || hits.len() >= needed
                || total < cand_limit
                || cand_limit >= max_candidates
            {
                break;
            }
            let next = cand_limit.saturating_mul(3).min(max_candidates);
            if next == cand_limit {
                break;
            }
            cand_limit = next;
        }
        if has_filters && hits.len() < needed {
            let fallback = self.fallback_like(terms, any, filter, needed)?;
            if !fallback.is_empty() {
                hits = fallback
                    .into_iter()
                    .map(|row| Hit { row, score: 0.0 })
                    .collect();
            }
        }
        Ok(hits)
    }

    fn fallback_like(
        &self,
        terms: &[String],
        any: bool,
        filter: &DocFilter,
        limit: usize,
    ) -> Result<Vec<Vec<SqlVal>>, String> {
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let (where_sql, mut args) = filter.where_sql();
        let mut sql = format!(
            "SELECT {DOC_SELECT_COLS} FROM docs d WHERE {}",
            if where_sql.is_empty() {
                "1=1".to_string()
            } else {
                where_sql
            }
        );
        let mut likes = Vec::new();
        for term in terms {
            likes.push("d.plain LIKE ? ESCAPE '\\'");
            args.push(SqlVal::Text(format!("%{}%", escape_like(term))));
        }
        sql.push_str(&format!(
            " AND ({})",
            likes.join(if any { " OR " } else { " AND " })
        ));
        sql.push_str(" ORDER BY d.ts DESC, d.id DESC LIMIT ?");
        args.push(SqlVal::Int(limit as i64));
        self.ro.query(&sql, &args)
    }

    pub fn facets(&self, channel_id: Option<&str>) -> Result<Value, String> {
        let group_rows = self.ro.query("SELECT channel_id, name, count FROM groups ORDER BY count DESC, channel_id ASC LIMIT 500", &[])?;
        let groups: Vec<Value> = group_rows
            .iter()
            .map(|r| {
                json!({
                    "channel_id": r[0].as_str(), "name": r[1].as_str(), "count": r[2].as_i64(),
                })
            })
            .collect();
        let mut users: Vec<Value> = Vec::new();
        if let Some(ch) = channel_id.filter(|s| !s.trim().is_empty()) {
            let rows = self.ro.query("SELECT user_id, name, count FROM users WHERE channel_id = ? ORDER BY count DESC, user_id ASC LIMIT 120", &[SqlVal::Text(ch.to_string())])?;
            users = rows
                .iter()
                .map(|r| {
                    json!({
                        "user_id": r[0].as_str(), "name": r[1].as_str(), "count": r[2].as_i64(),
                    })
                })
                .collect();
        }
        Ok(json!({ "ok": true, "groups": groups, "users": users, "index": self.status() }))
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis() as u64
}

const DOC_SELECT_COLS: &str = "d.id, d.plain, d.sender, d.channel_name, d.group_name, d.platform, d.login_id, d.channel_id, d.group_id, d.user_id, d.ts, d.flags, d.message_id, d.reply_user, d.image_count";

struct Hit {
    row: Vec<SqlVal>,
    score: f64,
}

#[derive(Debug, Clone, Default)]
struct DocFilter {
    channel_ids: Vec<String>,
    channel_id: Option<String>,
    group_id: Option<String>,
    user_id: Option<String>,
    platform: Option<String>,
    login_id: Option<String>,
    since: Option<i64>,
    until: Option<i64>,
    kind: Option<String>,
}

impl DocFilter {
    fn from_params(p: &SearchParams) -> Result<Self, String> {
        let clean = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let kind = clean(&p.kind).filter(|k| k != "all");
        if let Some(k) = kind.as_deref() {
            if kind_condition(k, "flags").is_none() {
                return Err(format!("未知的类型筛选：{k}"));
            }
        }
        Ok(Self {
            channel_ids: p
                .channel_ids
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect(),
            channel_id: clean(&p.channel_id),
            group_id: clean(&p.group_id),
            user_id: clean(&p.user_id),
            platform: clean(&p.platform),
            login_id: clean(&p.login_id),
            since: p.since,
            until: p.until,
            kind,
        })
    }
    fn is_empty(&self) -> bool {
        self.channel_ids.is_empty()
            && self.channel_id.is_none()
            && self.group_id.is_none()
            && self.user_id.is_none()
            && self.platform.is_none()
            && self.login_id.is_none()
            && self.since.is_none()
            && self.until.is_none()
            && self.kind.is_none()
    }
    fn where_sql(&self) -> (String, Vec<SqlVal>) {
        let mut parts: Vec<String> = Vec::new();
        let mut args: Vec<SqlVal> = Vec::new();
        let mut channel_bound = false;
        if !self.channel_ids.is_empty() {
            let marks = vec!["?"; self.channel_ids.len()].join(",");
            parts.push(format!("d.channel_id IN ({marks})"));
            for ch in &self.channel_ids {
                args.push(SqlVal::Text(ch.clone()));
            }
            channel_bound = true;
        } else if let Some(ch) = &self.channel_id {
            parts.push("d.channel_id = ?".into());
            args.push(SqlVal::Text(ch.clone()));
            channel_bound = true;
        }
        if let Some(g) = &self.group_id {
            if !channel_bound {
                parts.push("d.channel_id = ?".into());
            } else {
                parts.push("d.group_id = ?".into());
            }
            args.push(SqlVal::Text(g.clone()));
        }
        if let Some(u) = &self.user_id {
            parts.push("d.user_id = ?".into());
            args.push(SqlVal::Text(u.clone()));
        }
        if let Some(p) = &self.platform {
            parts.push("d.platform = ?".into());
            args.push(SqlVal::Text(p.clone()));
        }
        if let Some(l) = &self.login_id {
            parts.push("d.login_id = ?".into());
            args.push(SqlVal::Text(l.clone()));
        }
        if let Some(since) = self.since {
            parts.push("d.ts >= ?".into());
            args.push(SqlVal::Int(since));
        }
        if let Some(until) = self.until {
            parts.push("d.ts < ?".into());
            args.push(SqlVal::Int(until));
        }
        if let Some(kind) = self.kind.as_deref() {
            if let Some(cond) = kind_condition(kind, "d.flags") {
                parts.push(cond);
            }
        }
        (parts.join(" AND "), args)
    }
}

fn escape_like(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// 对候选做轻量重排：原文精确包含整句 +3 分，再按时间与 rowid 打破平局。
fn rerank_hits(hits: &mut Vec<Hit>, plain_query: &str) {
    for h in hits.iter_mut() {
        let plain = h.row.get(1).map(|v| v.as_str()).unwrap_or("");
        if !plain_query.is_empty() && plain.to_lowercase().contains(plain_query) {
            h.score += 3.0;
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                b.row
                    .get(10)
                    .map(|v| v.as_i64())
                    .unwrap_or(0)
                    .cmp(&a.row.get(10).map(|v| v.as_i64()).unwrap_or(0))
            })
            .then_with(|| {
                b.row
                    .get(0)
                    .map(|v| v.as_i64())
                    .unwrap_or(0)
                    .cmp(&a.row.get(0).map(|v| v.as_i64()).unwrap_or(0))
            })
    });
}

fn normalize_token(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}

/// 单字虚词不参与检索：既避免 AND 被「的/不/了」拖成全空，也避免 OR 回退被高频字淹没结果。
fn is_query_stopword(term: &str) -> bool {
    matches!(
        term,
        "的" | "了"
            | "吗"
            | "呢"
            | "吧"
            | "啊"
            | "呀"
            | "哦"
            | "嗯"
            | "着"
            | "过"
            | "地"
            | "得"
            | "之"
            | "其"
            | "与"
            | "及"
            | "或"
            | "而"
            | "并"
            | "且"
            | "被"
            | "把"
            | "给"
            | "让"
            | "向"
            | "从"
            | "到"
            | "对"
            | "于"
            | "在"
            | "是"
            | "有"
            | "不"
            | "没"
            | "很"
            | "太"
            | "更"
            | "最"
            | "都"
            | "也"
            | "就"
            | "还"
            | "又"
            | "再"
            | "只"
            | "才"
            | "和"
            | "跟"
            | "同"
            | "这"
            | "那"
            | "哪"
            | "我"
            | "你"
            | "他"
            | "她"
            | "它"
            | "们"
            | "个"
            | "一"
            | "上"
            | "下"
            | "里"
            | "中"
            | "外"
            | "前"
            | "后"
    )
}

fn query_terms(jieba: &Jieba, raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for group in raw.split_whitespace() {
        for tok in jieba.cut(group, true) {
            let term = normalize_token(tok.word);
            if !term.is_empty() && !is_query_stopword(&term) && !out.contains(&term) {
                out.push(term);
                if out.len() >= MAX_TERMS {
                    return out;
                }
            }
        }
    }
    out
}

fn fts_expr(terms: &[String], any: bool, prefix_last: bool) -> String {
    let sep = if any { " OR " } else { " AND " };
    terms
        .iter()
        .enumerate()
        .map(|(i, term)| {
            let mut literal = format!("\"{}\"", term.replace('"', "\"\""));
            if prefix_last && i + 1 == terms.len() {
                literal.push('*');
            }
            format!("tokens : {literal}")
        })
        .collect::<Vec<_>>()
        .join(sep)
}

fn kind_condition(kind: &str, col: &str) -> Option<String> {
    let text = match kind {
        "image" | "img" | "picture" => format!("({col} & 1) != 0"),
        "reply" => format!("({col} & 2) != 0"),
        "voice" | "audio" => format!("({col} & 4) != 0"),
        "video" => format!("({col} & 8) != 0"),
        "anim" | "gif" => format!("({col} & 16) != 0"),
        "face" => format!("({col} & 32) != 0"),
        "mention" | "at" => format!("({col} & 64) != 0"),
        "text" => format!("({col} & (1 | 4 | 8)) = 0"),
        _ => return None,
    };
    Some(text)
}

struct HitRange {
    start: usize,
    end: usize,
}

fn find_ranges(chars: &[char], needles: &[Vec<char>]) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for needle in needles {
        if needle.is_empty() || needle.len() > chars.len() {
            continue;
        }
        let mut i = 0;
        while i + needle.len() <= chars.len() {
            if chars[i..i + needle.len()] == needle[..] {
                ranges.push((i, i + needle.len()));
                i += needle.len();
            } else {
                i += 1;
            }
            if ranges.len() > 200 {
                break;
            }
        }
    }
    ranges.sort();
    ranges
}

fn merged_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (s, e) in ranges {
        if let Some(last) = out.last_mut() {
            if s <= last.1 {
                if e > last.1 {
                    last.1 = e;
                }
                continue;
            }
        }
        out.push((s, e));
    }
    out
}

fn build_snippet(text: &str, needles: &[Vec<char>]) -> Vec<Value> {
    let clean = text.trim();
    if clean.is_empty() {
        return Vec::new();
    }
    let orig: Vec<char> = clean.chars().collect();
    let lower: Vec<char> = orig
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let ranges = merged_ranges(find_ranges(&lower, needles));
    let piece = |s: &str, hit: bool| json!({ "text": s, "hit": hit });
    if ranges.is_empty() {
        let excerpt: String = clean.chars().take(SNIPPET_AFTER + SNIPPET_BEFORE).collect();
        let suffix = if clean.chars().count() > excerpt.chars().count() {
            "…"
        } else {
            ""
        };
        let mut out = vec![piece(&excerpt, false)];
        if !suffix.is_empty() {
            out.push(piece(suffix, false));
        }
        return out;
    }
    // 选包含最多命中的窗口起点，避免只看到无信息量的第一次出现。
    let mut best_start = ranges[0].0;
    let mut best_count = 0usize;
    for (s, _) in ranges.iter().take(40) {
        let win_start = s.saturating_sub(SNIPPET_BEFORE);
        let win_end = win_start + SNIPPET_BEFORE + SNIPPET_AFTER;
        let count = ranges
            .iter()
            .filter(|(a, _)| *a >= win_start && *a < win_end)
            .count();
        if count > best_count {
            best_count = count;
            best_start = win_start;
        }
    }
    let win_start = best_start.min(lower.len().saturating_sub(1));
    let win_end = (win_start + SNIPPET_BEFORE + SNIPPET_AFTER).min(lower.len());
    let mut out: Vec<Value> = Vec::new();
    if win_start > 0 {
        out.push(piece("…", false));
    }
    let slice_ranges: Vec<(usize, usize)> = ranges
        .iter()
        .filter_map(|(s, e)| {
            if *e <= win_start || *s >= win_end {
                return None;
            }
            Some((s.saturating_sub(win_start), (*e).min(win_end) - win_start))
        })
        .collect();
    let mut cursor = 0usize;
    for (s, e) in slice_ranges {
        if s > cursor {
            let seg: String = orig[win_start + cursor..win_start + s].iter().collect();
            out.push(piece(&seg, false));
        }
        let seg: String = orig[win_start + s..win_start + e].iter().collect();
        out.push(piece(&seg, true));
        cursor = e;
    }
    if cursor < win_end - win_start {
        let seg: String = orig[win_start + cursor..win_end].iter().collect();
        out.push(piece(&seg, false));
    }
    if win_end < lower.len() {
        out.push(piece("…", false));
    }
    out
}

fn result_json(row: &[SqlVal], needles: &[Vec<char>], _plain_query: &str) -> Value {
    let id = row[0].as_i64();
    let plain = row[1].as_str();
    let text = plain.trim();
    let char_count = text.chars().count();
    let text_out: String = if char_count > 4000 {
        text.chars().take(4000).collect()
    } else {
        text.to_string()
    };
    let snippet = build_snippet(text, needles);
    json!({
        "id": id,
        "platform": row[5].as_str(),
        "login_id": row[6].as_str(),
        "channel_id": row[7].as_str(),
        "group_id": row[8].as_str(),
        "user_id": row[9].as_str(),
        "sender": row[2].as_str(),
        "channel_name": row[3].as_str(),
        "group_name": row[4].as_str(),
        "ts": row[10].as_i64(),
        "flags": row[11].as_i64(),
        "message_id": row[12].as_str(),
        "reply_user": row[13].as_str(),
        "image_count": row[14].as_i64(),
        "text": text_out,
        "text_truncated": char_count > 4000,
        "snippet": snippet,
    })
}

fn payload_message_flags(payload: &str, image_count: i64, is_voice: i64, is_video: i64) -> i64 {
    let mut flags = 0i64;
    if image_count > 0 {
        flags |= FLAG_IMAGE;
    }
    if is_voice != 0 {
        flags |= FLAG_VOICE;
    }
    if is_video != 0 {
        flags |= FLAG_VIDEO;
    }
    if let Ok(v) = serde_json::from_str::<Value>(payload) {
        if v.get("is_reply").and_then(Value::as_i64).unwrap_or(0) != 0 {
            flags |= FLAG_REPLY;
        }
        if v.get("has_at").and_then(Value::as_i64).unwrap_or(0) != 0 {
            flags |= FLAG_MENTION;
        }
        if v.get("is_forward").and_then(Value::as_i64).unwrap_or(0) != 0 {
            flags |= FLAG_FACE;
        }
    }
    flags
}

/// 读取命中消息前后的对话上下文。上下文直接查主库 messages，包含图片/语音等非文字消息。
pub fn context(main: &Db, id: i64, before: usize, after: usize) -> Result<Value, String> {
    let before = before.min(30);
    let after = after.min(30);
    let anchor_rows = main.query(
        "SELECT id, platform, login_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, image_count, is_anim, is_voice, is_video, face_count, mention_count, reply_user FROM messages WHERE id = ? LIMIT 1",
        &[SqlVal::Int(id)],
    )?;
    let Some(anchor) = anchor_rows.first() else {
        return Err("消息不存在或已被清理".into());
    };
    let channel_id = anchor[3].as_str().to_string();
    let ts = anchor[9].as_i64();
    let mut rows: Vec<Vec<SqlVal>> = Vec::new();
    if before > 0 {
        let mut prev = main.query(
            "SELECT id, platform, login_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, image_count, is_anim, is_voice, is_video, face_count, mention_count, reply_user FROM messages WHERE channel_id = ? AND (timestamp < ? OR (timestamp = ? AND id < ?)) ORDER BY timestamp DESC, id DESC LIMIT ?",
            &[SqlVal::Text(channel_id.clone()), SqlVal::Int(ts), SqlVal::Int(ts), SqlVal::Int(id), SqlVal::Int(before as i64)],
        )?;
        prev.reverse();
        rows.extend(prev);
    }
    rows.push(anchor.clone());
    if after > 0 {
        let mut next = main.query(
            "SELECT id, platform, login_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, image_count, is_anim, is_voice, is_video, face_count, mention_count, reply_user FROM messages WHERE channel_id = ? AND (timestamp > ? OR (timestamp = ? AND id > ?)) ORDER BY timestamp ASC, id ASC LIMIT ?",
            &[SqlVal::Text(channel_id), SqlVal::Int(ts), SqlVal::Int(ts), SqlVal::Int(id), SqlVal::Int(after as i64)],
        )?;
        rows.append(&mut next);
    }
    let messages: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mid = r[0].as_i64();
            let (sender, channel_name, group_name) =
                SearchIndex::extract_payload_names(r[8].as_str());
            let text = r[7].as_str().trim();
            let flags = payload_message_flags(
                r[8].as_str(),
                r[10].as_i64(),
                r[12].as_i64(),
                r[13].as_i64(),
            );
            json!({
                "id": mid, "hit": mid == id, "platform": r[1].as_str(), "login_id": r[2].as_str(),
                "channel_id": r[3].as_str(), "group_id": r[4].as_str(), "user_id": r[5].as_str(),
                "message_id": r[6].as_str(), "text": text, "sender": sender,
                "channel_name": channel_name, "group_name": group_name, "ts": r[9].as_i64(),
                "image_count": r[10].as_i64(), "flags": flags,
            })
        })
        .collect();
    Ok(
        json!({ "ok": true, "anchor_id": id, "channel_id": rows.first().map(|r| r[3].as_str().to_string()).unwrap_or_default(), "messages": messages }),
    )
}

/// 宿主后台索引循环：每 2.5 秒或有新消息通知时增量追平，不阻塞事件处理与模型请求。
pub async fn index_loop(app: Arc<crate::app::App>) {
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    let mut announced = false;
    let mut was_building = false;
    let mut logged_ready = false;
    loop {
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let search = app.search.clone();
        let db = app.db.clone();
        let result = tokio::task::spawn_blocking(move || search.sync_pending(&db, 1)).await;
        let report = match result {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                app.log_line(&format!("warn: search index sync failed: {e}"));
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                continue;
            }
            Err(e) => {
                app.log_line(&format!("warn: search index task failed: {e}"));
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                continue;
            }
        };
        if report.scanned > 0 {
            app.search.building.store(true, Ordering::Relaxed);
            was_building = true;
            logged_ready = false;
            if !announced {
                announced = true;
                app.log_line(&format!(
                    "search index building: {} rows indexed so far (high_water={})",
                    report.indexed_rows, report.high_water
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            continue;
        }
        app.search.building.store(false, Ordering::Relaxed);
        if !logged_ready || was_building {
            logged_ready = true;
            app.log_line(&format!(
                "search index ready: {} rows indexed (high_water={})",
                report.indexed_rows, report.high_water
            ));
            was_building = false;
        }
        let _ = &app.search.wake;
        tokio::select! {
            _ = app.search.wake().notified() => {},
            _ = tokio::time::sleep(std::time::Duration::from_millis(2500)) => {},
        }
    }
}

// ===================== CLI =====================

fn cli_flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn cli_has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn parse_time_arg(raw: &str, is_until: bool) -> Result<i64, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("时间不能为空".into());
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Ok(if n > 1_000_000_000_000 { n / 1000 } else { n });
    }
    let tz = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    use chrono::TimeZone;
    if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        let start = tz
            .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
            .single()
            .unwrap()
            .timestamp();
        return Ok(if is_until { start + 86400 } else { start });
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, fmt) {
            if let Some(dt) = tz.from_local_datetime(&naive).single() {
                return Ok(dt.timestamp());
            }
        }
    }
    Err(format!(
        "无法解析时间 {raw}（支持 YYYY-MM-DD、YYYY-MM-DDTHH:MM 或 Unix 秒）"
    ))
}

pub fn cli_index(instance: &Instance, args: &[String]) -> Result<(u32, String), String> {
    let db_path = instance.db_path();
    if !db_path.exists() {
        return Err(format!("消息库不存在：{}", db_path.display()));
    }
    let main = Db::open_aux(&db_path)?;
    let index = SearchIndex::open(instance)?;
    if cli_has(args, "--rebuild") {
        index.rebuild()?;
    }
    let report = index.sync_pending(&main, 0)?;
    let status = index.status();
    let out = json!({
        "ok": true, "path": index.path(), "scanned": report.scanned, "indexed": report.indexed,
        "seconds": (report.seconds * 1000.0).round() / 1000.0,
        "indexed_rows": status["indexed_rows"], "high_water": status["high_water"],
        "size_bytes": status["size_bytes"], "updated_at": status["updated_at"],
    });
    Ok((0, serde_json::to_string_pretty(&out).unwrap_or_default()))
}

fn ansi_hit(enabled: bool, text: &str) -> String {
    if enabled && !text.is_empty() {
        format!("\x1b[1;36m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn format_thousands(n: i64) -> String {
    let raw = n.to_string();
    let mut out = String::new();
    for (i, ch) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i) % 3 == 0 && ch.is_ascii_digit() {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn cli_search(instance: &Instance, args: &[String]) -> Result<(u32, String), String> {
    let db_path = instance.db_path();
    if !db_path.exists() {
        return Err(format!("消息库不存在：{}", db_path.display()));
    }
    let value_flags = [
        "--root",
        "--group",
        "--user",
        "--channel",
        "--platform",
        "--login",
        "--since",
        "--until",
        "--kind",
        "--limit",
        "--offset",
    ];
    let mut query_parts: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if value_flags.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            i += 1;
            continue;
        }
        query_parts.push(a.clone());
        i += 1;
    }
    let query = query_parts.join(" ");
    if query.trim().is_empty() {
        return Err("用法：acumen history search <关键词…> [--group 群号] [--user 用户ID] [--channel 会话ID] [--since 日期] [--until 日期] [--kind image|voice|video|reply|mention] [--limit N] [--offset N] [--json]".into());
    }
    let main = Db::open_aux(&db_path)?;
    let index = SearchIndex::open(instance)?;
    let pending = index.sync_pending(&main, 0)?;
    if pending.scanned > 0 && !cli_has(args, "--json") {
        eprintln!("已同步 {} 条新消息到记忆索引", pending.indexed);
    }
    let mut params = SearchParams {
        query,
        limit: cli_flag(args, "--limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(20)
            .clamp(1, 100),
        offset: cli_flag(args, "--offset")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .clamp(0, MAX_OFFSET),
        group_id: cli_flag(args, "--group"),
        user_id: cli_flag(args, "--user"),
        channel_id: cli_flag(args, "--channel"),
        platform: cli_flag(args, "--platform"),
        login_id: cli_flag(args, "--login"),
        kind: cli_flag(args, "--kind"),
        ..Default::default()
    };
    if let Some(s) = cli_flag(args, "--since") {
        params.since = Some(parse_time_arg(&s, false)?);
    }
    if let Some(u) = cli_flag(args, "--until") {
        params.until = Some(parse_time_arg(&u, true)?);
    }
    let value = index.search(&params)?;
    if cli_has(args, "--json") {
        return Ok((0, serde_json::to_string_pretty(&value).unwrap_or_default()));
    }
    let tty = unsafe { libc::isatty(1) == 1 } && std::env::var("NO_COLOR").is_err();
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = String::new();
    if results.is_empty() {
        out.push_str(&format!(
            "没有找到包含「{}」的消息。\n",
            value.get("query").and_then(Value::as_str).unwrap_or("")
        ));
    } else {
        let tz = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
        for (idx, r) in results.iter().enumerate() {
            let ts = r.get("ts").and_then(Value::as_i64).unwrap_or(0);
            let when = chrono::DateTime::from_timestamp(ts, 0)
                .map(|d| d.with_timezone(&tz).format("%m-%d %H:%M").to_string())
                .unwrap_or_default();
            let group = {
                let g = r.get("group_name").and_then(Value::as_str).unwrap_or("");
                let c = r.get("channel_name").and_then(Value::as_str).unwrap_or("");
                let id = r.get("channel_id").and_then(Value::as_str).unwrap_or("");
                if !g.is_empty() {
                    g.to_string()
                } else if !c.is_empty() {
                    c.to_string()
                } else {
                    id.to_string()
                }
            };
            let sender = {
                let s = r.get("sender").and_then(Value::as_str).unwrap_or("");
                if !s.is_empty() {
                    s.to_string()
                } else {
                    format!(
                        "用户 {}",
                        r.get("user_id").and_then(Value::as_str).unwrap_or("?")
                    )
                }
            };
            let snippet = r
                .get("snippet")
                .and_then(Value::as_array)
                .map(|pieces| {
                    pieces
                        .iter()
                        .map(|p| {
                            let t = p.get("text").and_then(Value::as_str).unwrap_or("");
                            if p.get("hit").and_then(Value::as_bool).unwrap_or(false) {
                                ansi_hit(tty, t)
                            } else {
                                t.to_string()
                            }
                        })
                        .collect::<String>()
                })
                .unwrap_or_else(|| {
                    r.get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                });
            out.push_str(&format!(
                "{:>2}. {}  [{}] {}: {}\n",
                idx + 1 + params.offset,
                when,
                group,
                sender,
                snippet.replace('\n', " ⏎ ")
            ));
        }
        let more = if value
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            format!(
                "（还有更多，用 --offset {} 翻页）",
                params.offset + params.limit
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "\n显示 {} 条{} · {:.1} ms · 已索引 {} 条{}\n",
            results.len(),
            more,
            value.get("elapsed_ms").and_then(Value::as_u64).unwrap_or(0) as f64,
            format_thousands(
                value
                    .pointer("/index/indexed_rows")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            ),
            if value
                .get("relaxed")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                " · 已放宽为任一词匹配"
            } else {
                ""
            }
        ));
    }
    Ok((0, out.trim_end().to_string()))
}
