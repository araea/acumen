//! 持久化 outbox、回执状态机与回声去重 actor。
//!
//! 回执的每次状态迁移都通过存储事务写入 `receipts` 与 `receipt_audit`，形成可审计轨迹；
//! 回声去重由独立 actor 持有近期发送指纹，不持锁、不跨 await，支持用回声确认 unknown 回执。

use acumen_contract::{ReceiptAuditAction, SendStatus};
use acumen_storage::{Db, SqlVal};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};

pub const RECEIPT_COLS: &str = "receipt_id, op_id, status, channel_id, login_id, platform, message_ids, detail, text, reply_to, self_id, group_id, idem_key, created_at, updated_at, reconcile_attempts, resolved_at, dismissed_at, feature, media_kind, media_size, track_since_ms, retry_payload, retry_attempts, next_reconcile, session_id, session_epoch, plugin_id, generation, actor, call_chain, sent_after_ms";

const IN_FLIGHT_RECONCILE_GRACE_MS: i64 = 300_000;
static RECEIPT_SEQ: AtomicU64 = AtomicU64::new(1);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn new_receipt_id() -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let seq = RECEIPT_SEQ.fetch_add(1, Ordering::Relaxed);
    let mixed = t ^ (seq.wrapping_mul(0x9e3779b97f4a7c15));
    format!("rc-{mixed:016x}{seq:04x}")
}

pub fn row_str<'a>(row: &'a [SqlVal], i: usize) -> &'a str {
    row.get(i).map(SqlVal::as_str).unwrap_or("")
}

pub fn row_int(row: &[SqlVal], i: usize) -> i64 {
    row.get(i).map(SqlVal::as_i64).unwrap_or(0)
}

/// 回执 DTO：保持既有字段兼容，同时显式给出 `confirmed` 与规范 `state`。
pub fn row_to_json(row: &[SqlVal]) -> Option<Value> {
    if row.len() < 17 {
        return None;
    }
    let status = row_str(row, 2);
    let canonical = SendStatus::parse(status);
    let ids: Vec<String> = serde_json::from_str(row_str(row, 6)).unwrap_or_default();
    let mut out = json!({
        "receipt_id": row_str(row, 0),
        "op_id": row_str(row, 1),
        "status": status,
        "state": canonical.map(|s| s.state()).unwrap_or(status),
        "confirmed": canonical == Some(SendStatus::Confirmed),
        "channel_id": row_str(row, 3),
        "login_id": row_str(row, 4),
        "platform": row_str(row, 5),
        "message_ids": ids,
        "detail": row_str(row, 7),
        "text": row_str(row, 8),
        "reply_to": row_str(row, 9),
        "self_id": row_str(row, 10),
        "group_id": row_str(row, 11),
        "idem_key": row_str(row, 12),
        "created_at": row_int(row, 13),
        "updated_at": row_int(row, 14),
        "reconcile_attempts": row_int(row, 15),
        "resolved_at": row_int(row, 16),
        "dismissed_at": row_int(row, 17),
        "feature": row_str(row, 18),
        "media_kind": row_str(row, 19),
        "media_size": row_int(row, 20),
        "track_since_ms": row_int(row, 21),
        "retry_pending": !row_str(row, 22).is_empty(),
        "retry_attempts": row_int(row, 23),
        "next_reconcile": row_int(row, 24),
        "session_id": row.get(25).map(|_| row_str(row, 25)).unwrap_or(""),
        "session_epoch": row.get(26).map(|_| row_int(row, 26)).unwrap_or(0),
    });
    if let Some(obj) = out.as_object_mut() {
        obj.insert(
            "plugin_id".into(),
            json!(row.get(27).map(|_| row_str(row, 27)).unwrap_or("")),
        );
        obj.insert(
            "generation".into(),
            json!(row.get(28).map(|_| row_int(row, 28)).unwrap_or(0)),
        );
        obj.insert(
            "actor".into(),
            json!(row.get(29).map(|_| row_str(row, 29)).unwrap_or("")),
        );
        obj.insert(
            "call_chain".into(),
            json!(row.get(30).map(|_| row_str(row, 30)).unwrap_or("")),
        );
        obj.insert(
            "sent_after_ms".into(),
            json!(row.get(31).map(|_| row_int(row, 31)).unwrap_or(0)),
        );
    }
    Some(out)
}

#[derive(Debug, Clone)]
pub struct BeginReceipt {
    pub receipt_id: String,
    pub op_id: String,
    pub idem_key: String,
    pub plugin_id: String,
    pub feature: String,
    pub generation: u64,
    pub channel_id: String,
    pub group_id: String,
    pub login_id: String,
    pub platform: String,
    pub self_id: String,
    pub actor_json: String,
    pub call_chain_json: String,
    pub text: String,
    pub reply_to: String,
    pub media_kind: String,
    pub media_size: i64,
    pub session_id: String,
    pub session_epoch: u32,
    pub track_since_ms: i64,
}

pub enum BeginOutcome {
    New(String),
    Existing(Value),
}

#[derive(Debug, Clone, Default)]
pub struct ReceiptQuery {
    pub status: Option<String>,
    pub limit: usize,
    pub include_dismissed: bool,
}

pub struct OutboxStore {
    db: Arc<Db>,
}

impl OutboxStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    pub fn by_id(&self, receipt_id: &str) -> Option<Value> {
        let sql = format!("SELECT {RECEIPT_COLS} FROM receipts WHERE receipt_id = ? LIMIT 1");
        self.db
            .query(&sql, &[SqlVal::Text(receipt_id.to_string())])
            .ok()?
            .first()
            .and_then(|r| row_to_json(r))
    }

    pub fn by_idem(&self, idem_key: &str) -> Option<Value> {
        if idem_key.is_empty() {
            return None;
        }
        let sql = format!(
            "SELECT {RECEIPT_COLS} FROM receipts WHERE idem_key = ? ORDER BY created_at DESC, rowid DESC LIMIT 1"
        );
        self.db
            .query(&sql, &[SqlVal::Text(idem_key.to_string())])
            .ok()?
            .first()
            .and_then(|r| row_to_json(r))
    }

    pub fn by_op_scoped(&self, feature: &str, op_id: &str) -> Option<Value> {
        let sql = format!(
            "SELECT {RECEIPT_COLS} FROM receipts WHERE feature = ? AND op_id = ? ORDER BY created_at DESC LIMIT 1"
        );
        self.db
            .query(
                &sql,
                &[
                    SqlVal::Text(feature.to_string()),
                    SqlVal::Text(op_id.to_string()),
                ],
            )
            .ok()?
            .first()
            .and_then(|r| row_to_json(r))
    }

    fn query(&self, sql: &str, params: &[SqlVal]) -> Vec<Value> {
        self.db
            .query(sql, params)
            .unwrap_or_default()
            .iter()
            .filter_map(|r| row_to_json(r))
            .collect()
    }

    pub fn list_filtered(&self, query: &ReceiptQuery) -> Vec<Value> {
        let limit = query.limit.clamp(1, 500) as i64;
        let status = query.status.as_deref();
        match status {
            Some("failed") if !query.include_dismissed => self.query(
                &format!(
                    "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0 ORDER BY created_at DESC LIMIT ?"
                ),
                &[SqlVal::Int(limit)],
            ),
            Some("failed") => {
                let mut rows = self.query(
                    &format!(
                        "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0 ORDER BY created_at DESC LIMIT ?"
                    ),
                    &[SqlVal::Int(limit)],
                );
                rows.extend(self.query(
                    &format!("SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_dismissed_failed WHERE status = 'failed' AND dismissed_at > 0 ORDER BY dismissed_at DESC LIMIT 30"),
                    &[],
                ));
                rows
            }
            Some("pending" | "unresolved") => self.query(
                &format!(
                    "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_pending WHERE status IN ('pending', 'unknown') AND dismissed_at = 0 ORDER BY created_at ASC LIMIT ?"
                ),
                &[SqlVal::Int(limit)],
            ),
            Some("unverified") if !query.include_dismissed => self.query(
                &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE status = 'unverified' AND dismissed_at = 0 ORDER BY created_at DESC LIMIT ?"),
                &[SqlVal::Int(limit)],
            ),
            Some(status) if !status.is_empty() && status != "all" => {
                let normalized = if status == "confirmed" { "sent" } else { status };
                self.query(
                    &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE status = ? ORDER BY created_at DESC LIMIT ?"),
                    &[SqlVal::Text(normalized.to_string()), SqlVal::Int(limit)],
                )
            }
            _ => self.query(
                &format!("SELECT {RECEIPT_COLS} FROM receipts ORDER BY created_at DESC LIMIT ?"),
                &[SqlVal::Int(limit)],
            ),
        }
    }

    pub fn failed_counts(&self) -> (usize, usize) {
        let count = |sql: &str| -> usize {
            self.db
                .query(sql, &[])
                .ok()
                .and_then(|r| r.first().and_then(|r0| r0.first()).map(SqlVal::as_i64))
                .unwrap_or(0)
                .max(0) as usize
        };
        (
            count(
                "SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0",
            ),
            count(
                "SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_dismissed_failed WHERE status = 'failed' AND dismissed_at > 0",
            ),
        )
    }

    pub fn unresolved_count(&self) -> usize {
        self.db
            .query(
                "SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_active_pending WHERE status IN ('pending', 'unknown') AND dismissed_at = 0",
                &[],
            )
            .ok()
            .and_then(|r| r.first().and_then(|r0| r0.first()).map(SqlVal::as_i64))
            .unwrap_or(0)
            .max(0) as usize
    }

    pub fn unresolved(&self, limit: usize) -> Vec<Value> {
        let limit = limit.clamp(1, 500) as i64;
        self.query(
            &format!(
                "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_pending WHERE status IN ('pending', 'unknown') AND dismissed_at = 0 ORDER BY created_at ASC LIMIT ?"
            ),
            &[SqlVal::Int(limit)],
        )
    }

    pub fn begin_receipt(&self, req: &BeginReceipt) -> Result<BeginOutcome, String> {
        let now = now_secs();
        let now_msv = now_ms();
        let next_ms = now_msv + IN_FLIGHT_RECONCILE_GRACE_MS;
        let mut outcome: Option<BeginOutcome> = None;
        self.db.transaction(|tx| {
            if !req.idem_key.is_empty() {
                let rows = tx.query(
                    &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE idem_key = ? ORDER BY created_at DESC, rowid DESC LIMIT 1"),
                    &[SqlVal::Text(req.idem_key.clone())],
                )?;
                if let Some(row) = rows.first() {
                    let existing = row_to_json(row).ok_or("bad receipt row")?;
                    let status = existing.get("status").and_then(Value::as_str).unwrap_or("");
                    if status == "failed" {
                        let receipt_id = existing.get("receipt_id").and_then(Value::as_str).unwrap_or("").to_string();
                        if !receipt_id.is_empty() {
                            tx.execute(
                                "UPDATE receipts SET status=?, generation=?, channel_id=?, group_id=?, login_id=?, platform=?, self_id=?, actor=?, call_chain=?, message_ids=?, detail=?, text=?, reply_to=?, sent_after_ms=?, reconcile_attempts=?, next_reconcile=?, resolved_at=?, dismissed_at=?, media_kind=?, media_size=?, track_since_ms=?, retry_payload='', retry_attempts=0, session_id=?, session_epoch=?, created_at=?, updated_at=? WHERE receipt_id=?",
                                &[
                                    SqlVal::Text("pending".into()), SqlVal::Int(req.generation as i64),
                                    SqlVal::Text(req.channel_id.clone()), SqlVal::Text(req.group_id.clone()),
                                    SqlVal::Text(req.login_id.clone()), SqlVal::Text(req.platform.clone()),
                                    SqlVal::Text(req.self_id.clone()), SqlVal::Text(req.actor_json.clone()),
                                    SqlVal::Text(req.call_chain_json.clone()), SqlVal::Text("[]".into()),
                                    SqlVal::Text(String::new()), SqlVal::Text(req.text.clone()),
                                    SqlVal::Text(req.reply_to.clone()), SqlVal::Int(now_msv),
                                    SqlVal::Int(0), SqlVal::Int(next_ms), SqlVal::Int(0), SqlVal::Int(0),
                                    SqlVal::Text(req.media_kind.clone()), SqlVal::Int(req.media_size),
                                    SqlVal::Int(req.track_since_ms), SqlVal::Text(req.session_id.clone()),
                                    SqlVal::Int(req.session_epoch as i64), SqlVal::Int(now), SqlVal::Int(now),
                                    SqlVal::Text(receipt_id.clone()),
                                ],
                            )?;
                            audit_tx(tx, &receipt_id, ReceiptAuditAction::Created, "failed", "pending", "idempotency_key_reused_after_failed", "host", &req.session_id, req.session_epoch, &[], &req.idem_key)?;
                            outcome = Some(BeginOutcome::New(receipt_id));
                            return Ok(());
                        }
                    }
                    outcome = Some(BeginOutcome::Existing(existing));
                    return Ok(());
                }
            }
            tx.execute(
                "INSERT OR IGNORE INTO receipts(receipt_id, op_id, idem_key, plugin_id, feature, generation, channel_id, group_id, login_id, platform, self_id, actor, call_chain, status, message_ids, detail, text, reply_to, sent_after_ms, reconcile_attempts, next_reconcile, resolved_at, dismissed_at, media_kind, media_size, track_since_ms, created_at, updated_at, session_id, session_epoch) VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                &[
                    SqlVal::Text(req.receipt_id.clone()), SqlVal::Text(req.op_id.clone()),
                    SqlVal::Text(req.idem_key.clone()), SqlVal::Text(req.plugin_id.clone()),
                    SqlVal::Text(req.feature.clone()), SqlVal::Int(req.generation as i64),
                    SqlVal::Text(req.channel_id.clone()), SqlVal::Text(req.group_id.clone()),
                    SqlVal::Text(req.login_id.clone()), SqlVal::Text(req.platform.clone()),
                    SqlVal::Text(req.self_id.clone()), SqlVal::Text(req.actor_json.clone()),
                    SqlVal::Text(req.call_chain_json.clone()), SqlVal::Text("pending".into()),
                    SqlVal::Text("[]".into()), SqlVal::Text(String::new()), SqlVal::Text(req.text.clone()),
                    SqlVal::Text(req.reply_to.clone()), SqlVal::Int(now_msv), SqlVal::Int(0),
                    SqlVal::Int(next_ms), SqlVal::Int(0), SqlVal::Int(0),
                    SqlVal::Text(req.media_kind.clone()), SqlVal::Int(req.media_size),
                    SqlVal::Int(req.track_since_ms), SqlVal::Int(now), SqlVal::Int(now),
                    SqlVal::Text(req.session_id.clone()), SqlVal::Int(req.session_epoch as i64),
                ],
            )?;
            audit_tx(tx, &req.receipt_id, ReceiptAuditAction::Created, "", "pending", "receipt_created", "host", &req.session_id, req.session_epoch, &[], &req.idem_key)?;
            outcome = Some(BeginOutcome::New(req.receipt_id.clone()));
            Ok(())
        })?;
        outcome.ok_or_else(|| "receipt transaction produced no outcome".into())
    }

    pub fn mark_status(
        &self,
        receipt_id: &str,
        to: SendStatus,
        ids: &[String],
        detail: &str,
        action: ReceiptAuditAction,
        resolved: bool,
        next_reconcile: i64,
        actor: &str,
    ) -> Result<Option<Value>, String> {
        let now_sec = now_secs();
        let now_msv = now_ms();
        let ids_json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
        let status = to.as_str();
        self.db.transaction(|tx| {
            let before = tx
                .query(
                    "SELECT status, session_id, session_epoch, idem_key FROM receipts WHERE receipt_id = ?",
                    &[SqlVal::Text(receipt_id.to_string())],
                )?
                .into_iter()
                .next();
            let from_status = before.as_ref().map(|r| row_str(r, 0).to_string()).unwrap_or_default();
            let session_id = before.as_ref().map(|r| row_str(r, 1).to_string()).unwrap_or_default();
            let session_epoch = before.as_ref().map(|r| row_int(r, 2) as u32).unwrap_or(0);
            let idem = before.as_ref().map(|r| row_str(r, 3).to_string()).unwrap_or_default();
            if resolved {
                tx.execute(
                    "UPDATE receipts SET status=?, message_ids=?, detail=?, updated_at=?, resolved_at=?, next_reconcile=0, retry_payload='', reconcile_attempts=CASE WHEN ?='unknown' THEN 0 ELSE reconcile_attempts END WHERE receipt_id=?",
                    &[SqlVal::Text(status.into()), SqlVal::Text(ids_json.clone()), SqlVal::Text(detail.to_string()), SqlVal::Int(now_sec), SqlVal::Int(now_msv), SqlVal::Text(status.into()), SqlVal::Text(receipt_id.to_string())],
                )?;
            } else {
                tx.execute(
                    "UPDATE receipts SET status=?, message_ids=?, detail=?, updated_at=?, next_reconcile=?, retry_payload='', reconcile_attempts=CASE WHEN ?='unknown' THEN 0 ELSE reconcile_attempts END WHERE receipt_id=?",
                    &[SqlVal::Text(status.into()), SqlVal::Text(ids_json.clone()), SqlVal::Text(detail.to_string()), SqlVal::Int(now_sec), SqlVal::Int(next_reconcile), SqlVal::Text(status.into()), SqlVal::Text(receipt_id.to_string())],
                )?;
            }
            audit_tx(tx, receipt_id, action, &from_status, status, detail, actor, &session_id, session_epoch, ids, &idem)?;
            Ok(())
        })?;
        Ok(self.by_id(receipt_id))
    }

    pub fn mark_dispatch_started(&self, receipt_id: &str, ts_ms: i64) -> Result<(), String> {
        self.db.execute(
            "UPDATE receipts SET sent_after_ms=?, track_since_ms=? WHERE receipt_id=?",
            &[
                SqlVal::Int(ts_ms),
                SqlVal::Int(ts_ms),
                SqlVal::Text(receipt_id.to_string()),
            ],
        )?;
        Ok(())
    }

    pub fn update_retry(
        &self,
        receipt_id: &str,
        payload: &str,
        next_reconcile: i64,
        attempts_delta: i64,
        detail: &str,
        action: ReceiptAuditAction,
    ) -> Result<(), String> {
        let now = now_secs();
        self.db.transaction(|tx| {
            let before = tx.query(
                "SELECT status, session_id, session_epoch, idem_key FROM receipts WHERE receipt_id = ?",
                &[SqlVal::Text(receipt_id.to_string())],
            )?;
            let from = before.first().map(|r| row_str(r, 0).to_string()).unwrap_or_default();
            let session_id = before.first().map(|r| row_str(r, 1).to_string()).unwrap_or_default();
            let session_epoch = before.first().map(|r| row_int(r, 2) as u32).unwrap_or(0);
            let idem = before.first().map(|r| row_str(r, 3).to_string()).unwrap_or_default();
            tx.execute(
                "UPDATE receipts SET retry_payload=?, next_reconcile=?, retry_attempts=CASE WHEN retry_attempts + ? < 0 THEN 0 ELSE retry_attempts + ? END, detail=CASE WHEN ? != '' THEN ? ELSE detail END, updated_at=? WHERE receipt_id=?",
                &[SqlVal::Text(payload.to_string()), SqlVal::Int(next_reconcile), SqlVal::Int(attempts_delta), SqlVal::Int(attempts_delta), SqlVal::Text(detail.to_string()), SqlVal::Text(detail.to_string()), SqlVal::Int(now), SqlVal::Text(receipt_id.to_string())],
            )?;
            audit_tx(tx, receipt_id, action, &from, &from, detail, "host", &session_id, session_epoch, &[], &idem)?;
            Ok(())
        })
    }

    pub fn mark_scheduled_retry(
        &self,
        receipt_id: &str,
        payload_json: &str,
        next_reconcile: i64,
        detail: &str,
    ) -> Result<Option<Value>, String> {
        let now = now_secs();
        self.db.transaction(|tx| {
            let before = tx.query(
                "SELECT status, session_id, session_epoch, idem_key FROM receipts WHERE receipt_id = ?",
                &[SqlVal::Text(receipt_id.to_string())],
            )?;
            let from = before.first().map(|r| row_str(r, 0).to_string()).unwrap_or_default();
            let sid = before.first().map(|r| row_str(r, 1).to_string()).unwrap_or_default();
            let epoch = before.first().map(|r| row_int(r, 2) as u32).unwrap_or(0);
            let idem = before.first().map(|r| row_str(r, 3).to_string()).unwrap_or_default();
            tx.execute(
                "UPDATE receipts SET status='pending', message_ids='[]', detail=?, next_reconcile=?, retry_payload=?, updated_at=? WHERE receipt_id=?",
                &[SqlVal::Text(detail.to_string()), SqlVal::Int(next_reconcile), SqlVal::Text(payload_json.to_string()), SqlVal::Int(now), SqlVal::Text(receipt_id.to_string())],
            )?;
            audit_tx(tx, receipt_id, ReceiptAuditAction::RetryScheduled, &from, "pending", detail, "host", &sid, epoch, &[], &idem)?;
            Ok(())
        })?;
        Ok(self.by_id(receipt_id))
    }

    pub fn audit_action(
        &self,
        receipt_id: &str,
        action: ReceiptAuditAction,
        detail: &str,
        actor: &str,
        message_ids: &[String],
    ) -> Result<(), String> {
        self.db.transaction(|tx| {
            let before = tx.query(
                "SELECT status, session_id, session_epoch, idem_key FROM receipts WHERE receipt_id = ?",
                &[SqlVal::Text(receipt_id.to_string())],
            )?;
            let st = before.first().map(|r| row_str(r, 0).to_string()).unwrap_or_default();
            let sid = before.first().map(|r| row_str(r, 1).to_string()).unwrap_or_default();
            let epoch = before.first().map(|r| row_int(r, 2) as u32).unwrap_or(0);
            let idem = before.first().map(|r| row_str(r, 3).to_string()).unwrap_or_default();
            audit_tx(tx, receipt_id, action, &st, &st, detail, actor, &sid, epoch, message_ids, &idem)?;
            Ok(())
        })
    }

    /// 对账补丁批量落盘：状态迁移与审计轨迹在同一事务内完成。
    pub fn apply_reconcile_patches(
        &self,
        patches: &[(String, String, String, i64, i64, i64, i64)],
        audits: &[Vec<SqlVal>],
    ) -> Result<(), String> {
        let now = now_secs();
        self.db.transaction(|tx| {
            for (rid, status, ids_json, attempts, next_reconcile, resolved_at, dismissed_at) in patches {
                let before = tx.query(
                    "SELECT status, session_id, session_epoch, idem_key FROM receipts WHERE receipt_id = ?",
                    &[SqlVal::Text(rid.clone())],
                )?;
                let from = before.first().map(|r| row_str(r, 0).to_string()).unwrap_or_default();
                let sid = before.first().map(|r| row_str(r, 1).to_string()).unwrap_or_default();
                let epoch = before.first().map(|r| row_int(r, 2) as u32).unwrap_or(0);
                let idem = before.first().map(|r| row_str(r, 3).to_string()).unwrap_or_default();
                tx.execute(
                    "UPDATE receipts SET status=?, message_ids=?, detail=?, reconcile_attempts=?, next_reconcile=?, resolved_at=?, dismissed_at=?, updated_at=? WHERE receipt_id=?",
                    &[
                        SqlVal::Text(status.clone()),
                        SqlVal::Text(ids_json.clone()),
                        SqlVal::Text(String::new()),
                        SqlVal::Int(*attempts),
                        SqlVal::Int(*next_reconcile),
                        SqlVal::Int(*resolved_at),
                        SqlVal::Int(*dismissed_at),
                        SqlVal::Int(now),
                        SqlVal::Text(rid.clone()),
                    ],
                )?;
                let action = match SendStatus::parse(status) {
                    Some(SendStatus::Confirmed) => ReceiptAuditAction::ConfirmedByReconcile,
                    Some(SendStatus::Failed) => ReceiptAuditAction::Failed,
                    Some(SendStatus::Unknown) => ReceiptAuditAction::Unknown,
                    Some(SendStatus::Unverified) => ReceiptAuditAction::ReconcileAttempt,
                    _ => ReceiptAuditAction::ReconcileAttempt,
                };
                let ids: Vec<String> = serde_json::from_str(ids_json).unwrap_or_default();
                audit_tx(tx, rid, action, &from, status, "reconcile patch", "reconcile", &sid, epoch, &ids, &idem)?;
            }
            for row in audits {
                if row.len() >= 4 {
                    tx.execute(
                        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                        row,
                    )?;
                }
            }
            Ok(())
        })
    }

    pub fn dismiss_receipt(&self, receipt_id: &str) -> Result<Value, String> {
        let Some(receipt) = self.by_id(receipt_id) else {
            return Err(format!("receipt {receipt_id} not found"));
        };
        let status = receipt
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !matches!(
            status.as_str(),
            "failed" | "unknown" | "pending" | "unverified"
        ) {
            return Err(format!("receipt {receipt_id} is already {status}"));
        }
        let now_msv = now_ms();
        let now = now_secs();
        self.db.transaction(|tx| {
            tx.execute(
                "UPDATE receipts SET dismissed_at=?, next_reconcile=0, retry_payload='', updated_at=? WHERE receipt_id=? AND status IN ('failed', 'unknown', 'pending', 'unverified')",
                &[SqlVal::Int(now_msv), SqlVal::Int(now), SqlVal::Text(receipt_id.to_string())],
            )?;
            tx.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    SqlVal::Int(now),
                    SqlVal::Text("console".into()),
                    SqlVal::Text("receipt.dismissed".into()),
                    SqlVal::Text(format!("receipt_id={receipt_id} status={status}")),
                ],
            )?;
            audit_tx(tx, receipt_id, ReceiptAuditAction::Dismissed, &status, &status, "dismissed_by_console", "console", "", 0, &[], "")?;
            Ok(())
        })?;
        Ok(self.by_id(receipt_id).unwrap_or(receipt))
    }

    pub fn dismiss_all_scope(&self, scope: &str) -> Result<usize, String> {
        let predicate = match scope {
            "failed" => "status = 'failed' AND dismissed_at = 0",
            "pending" | "unresolved" => "status IN ('pending', 'unknown') AND dismissed_at = 0",
            _ => "status IN ('failed', 'pending', 'unknown', 'unverified') AND dismissed_at = 0",
        };
        let now_msv = now_ms();
        let now = now_secs();
        let changes = self.db.transaction(|tx| {
            let rows = tx.query(
                &format!("SELECT receipt_id, status, session_id, session_epoch, idem_key FROM receipts WHERE {predicate}"),
                &[],
            )?;
            let changes = tx.execute(
                &format!("UPDATE receipts SET dismissed_at=?, next_reconcile=0, retry_payload='', updated_at=? WHERE {predicate}"),
                &[SqlVal::Int(now_msv), SqlVal::Int(now)],
            )?;
            if changes > 0 {
                tx.execute(
                    "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                    &[
                        SqlVal::Int(now),
                        SqlVal::Text("console".into()),
                        SqlVal::Text("receipt.dismissed_all".into()),
                        SqlVal::Text(format!("scope={scope} count={changes}")),
                    ],
                )?;
            }
            for row in &rows {
                let rid = row_str(row, 0);
                let st = row_str(row, 1);
                let sid = row_str(row, 2);
                let epoch = row_int(row, 3) as u32;
                let idem = row_str(row, 4);
                audit_tx(tx, rid, ReceiptAuditAction::Dismissed, st, st, &format!("dismissed_all scope={scope}"), "console", sid, epoch, &[], idem)?;
            }
            Ok(changes)
        })?;
        Ok(changes.max(0) as usize)
    }

    pub fn audit_trail(&self, receipt_id: &str, limit: usize) -> Vec<Value> {
        let limit = limit.clamp(1, 500) as i64;
        let rows = self.db.query(
            "SELECT id, ts, action, from_status, to_status, detail, actor, session_id, session_epoch, message_ids, idem_key FROM receipt_audit WHERE receipt_id = ? ORDER BY id ASC LIMIT ?",
            &[SqlVal::Text(receipt_id.to_string()), SqlVal::Int(limit)],
        ).unwrap_or_default();
        rows.iter().map(|r| {
            let ids: Value = serde_json::from_str(row_str(r, 9)).unwrap_or_else(|_| json!([]));
            json!({
                "id": row_int(r, 0), "ts": row_int(r, 1), "action": row_str(r, 2),
                "from": row_str(r, 3), "to": row_str(r, 4), "detail": row_str(r, 5),
                "actor": row_str(r, 6), "session_id": row_str(r, 7), "session_epoch": row_int(r, 8),
                "message_ids": ids, "idem_key": row_str(r, 10),
            })
        }).collect()
    }

    /// 读取近期可由回声确认/去重的回执，用于宿主启动时回填 EchoDedup actor。
    pub fn recent_echo_candidates(&self, since_secs: i64, limit: usize) -> Vec<EchoRecord> {
        let sql = format!(
            "SELECT receipt_id, login_id, channel_id, group_id, message_ids, text, media_kind, created_at, status FROM receipts WHERE status IN ('sent','pending','unknown','partial') AND created_at >= ? ORDER BY created_at DESC LIMIT ?"
        );
        let rows = self
            .db
            .query(
                &sql,
                &[
                    SqlVal::Int(since_secs),
                    SqlVal::Int(limit.clamp(1, 4096) as i64),
                ],
            )
            .unwrap_or_default();
        rows.iter()
            .map(|r| {
                let ids: Vec<String> = serde_json::from_str(row_str(r, 4)).unwrap_or_default();
                EchoRecord {
                    receipt_id: row_str(r, 0).to_string(),
                    login_id: row_str(r, 1).to_string(),
                    channel_id: row_str(r, 2).to_string(),
                    group_id: row_str(r, 3).to_string(),
                    message_ids: ids,
                    text: row_str(r, 5).to_string(),
                    media_kind: row_str(r, 6).to_string(),
                    ts_ms: row_int(r, 7) * 1000,
                    status: row_str(r, 8).to_string(),
                }
            })
            .collect()
    }
}

fn audit_tx(
    tx: &mut acumen_storage::Tx<'_>,
    receipt_id: &str,
    action: ReceiptAuditAction,
    from_status: &str,
    to_status: &str,
    detail: &str,
    actor: &str,
    session_id: &str,
    session_epoch: u32,
    ids: &[String],
    idem_key: &str,
) -> Result<(), String> {
    let ids_json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    tx.execute(
        "INSERT INTO receipt_audit(receipt_id, ts, action, from_status, to_status, detail, actor, session_id, session_epoch, message_ids, idem_key) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        &[
            SqlVal::Text(receipt_id.to_string()),
            SqlVal::Int(now_secs()),
            SqlVal::Text(action.as_str().to_string()),
            SqlVal::Text(from_status.to_string()),
            SqlVal::Text(to_status.to_string()),
            SqlVal::Text(detail.chars().take(2000).collect()),
            SqlVal::Text(actor.to_string()),
            SqlVal::Text(session_id.to_string()),
            SqlVal::Int(session_epoch as i64),
            SqlVal::Text(ids_json),
            SqlVal::Text(idem_key.to_string()),
        ],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Echo dedup actor
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EchoRecord {
    pub receipt_id: String,
    pub login_id: String,
    pub channel_id: String,
    pub group_id: String,
    pub message_ids: Vec<String>,
    pub text: String,
    pub media_kind: String,
    pub ts_ms: i64,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EchoDecision {
    NotEcho,
    /// 确认是机器人自己发出的回声；附带可确认的回执与命中方式。
    Echo {
        receipt_id: Option<String>,
        status: Option<String>,
        matched_by: &'static str,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EchoQuery {
    pub login_id: String,
    pub channel_id: String,
    pub message_id: String,
    pub text: String,
    /// 由宿主根据标准元素生成的媒体/内容指纹（空则只用 text）。
    pub media_fingerprint: String,
    pub is_self: bool,
    pub ts_ms: i64,
}

impl EchoQuery {
    pub fn text_key(&self) -> String {
        let text = normalize_echo_text(&self.text);
        if !text.is_empty() {
            return format!("text:{text}");
        }
        let media = normalize_echo_text(&self.media_fingerprint);
        if !media.is_empty() {
            return format!("media:{media}");
        }
        String::new()
    }
}

pub fn normalize_echo_text(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

enum EchoCommand {
    Record(EchoRecord),
    Classify(EchoQuery, oneshot::Sender<EchoDecision>),
    ConfirmMarked {
        receipt_id: String,
        message_ids: Vec<String>,
    },
    Stats(oneshot::Sender<Value>),
}

#[derive(Clone)]
pub struct EchoHandle {
    tx: mpsc::Sender<EchoCommand>,
}

impl EchoHandle {
    pub fn start(capacity: usize) -> Self {
        let (tx, rx) = mpsc::channel(capacity.max(64));
        tokio::spawn(echo_actor(rx));
        Self { tx }
    }

    pub async fn record(&self, record: EchoRecord) {
        let _ = self.tx.send(EchoCommand::Record(record)).await;
    }

    pub async fn classify(&self, query: EchoQuery) -> EchoDecision {
        let (tx, rx) = oneshot::channel();
        if self
            .tx
            .send(EchoCommand::Classify(query, tx))
            .await
            .is_err()
        {
            return EchoDecision::NotEcho;
        }
        rx.await.unwrap_or(EchoDecision::NotEcho)
    }

    pub async fn confirm_marked(&self, receipt_id: String, message_ids: Vec<String>) {
        let _ = self
            .tx
            .send(EchoCommand::ConfirmMarked {
                receipt_id,
                message_ids,
            })
            .await;
    }

    pub async fn stats(&self) -> Value {
        let (tx, rx) = oneshot::channel();
        if self.tx.send(EchoCommand::Stats(tx)).await.is_err() {
            return json!({});
        }
        rx.await.unwrap_or_else(|_| json!({}))
    }
}

struct EchoState {
    by_id: HashMap<String, String>,
    by_content: HashMap<String, VecDeque<String>>,
    records: HashMap<String, EchoRecord>,
    order: VecDeque<String>,
    cap: usize,
    matched: u64,
    ignored_self: u64,
}

impl EchoState {
    fn new(cap: usize) -> Self {
        Self {
            by_id: HashMap::new(),
            by_content: HashMap::new(),
            records: HashMap::new(),
            order: VecDeque::new(),
            cap: cap.max(64),
            matched: 0,
            ignored_self: 0,
        }
    }

    fn remove(&mut self, receipt_id: &str) {
        if let Some(rec) = self.records.remove(receipt_id) {
            for id in &rec.message_ids {
                self.by_id.remove(&format!("{}:{id}", rec.login_id));
            }
            let keys = [record_text_key(&rec)];
            for key in keys {
                if key.is_empty() {
                    continue;
                }
                if let Some(q) = self.by_content.get_mut(&key) {
                    q.retain(|r| r != receipt_id);
                    if q.is_empty() {
                        self.by_content.remove(&key);
                    }
                }
            }
        }
    }

    fn prune(&mut self, now_ms: i64) {
        while self.order.len() > self.cap {
            if let Some(old) = self.order.pop_front() {
                self.remove(&old);
            }
        }
        while let Some(old) = self.order.front().cloned() {
            let expired = self
                .records
                .get(&old)
                .map(|r| now_ms.saturating_sub(r.ts_ms) > 30 * 60_000)
                .unwrap_or(true);
            if !expired {
                break;
            }
            self.order.pop_front();
            self.remove(&old);
        }
    }

    fn record(&mut self, rec: EchoRecord) {
        self.remove(&rec.receipt_id);
        for id in &rec.message_ids {
            if !id.is_empty() {
                self.by_id
                    .insert(format!("{}:{id}", rec.login_id), rec.receipt_id.clone());
            }
        }
        let key = record_text_key(&rec);
        if !key.is_empty() {
            self.by_content
                .entry(key)
                .or_default()
                .push_back(rec.receipt_id.clone());
        }
        self.order.push_back(rec.receipt_id.clone());
        self.records.insert(rec.receipt_id.clone(), rec);
        self.prune(now_ms());
    }

    fn classify(&mut self, q: &EchoQuery) -> EchoDecision {
        if !q.is_self {
            return EchoDecision::NotEcho;
        }
        self.ignored_self += 1;
        if !q.message_id.is_empty() {
            if let Some(rid) = self.by_id.get(&format!("{}:{}", q.login_id, q.message_id)) {
                if let Some(rec) = self.records.get(rid) {
                    self.matched += 1;
                    return EchoDecision::Echo {
                        receipt_id: Some(rid.clone()),
                        status: Some(rec.status.clone()),
                        matched_by: "message_id",
                    };
                }
            }
        }
        let content = q.text_key();
        if !content.is_empty() && !q.channel_id.is_empty() {
            let full = format!("{content}|{}:{}", q.login_id, q.channel_id);
            if let Some(qd) = self.by_content.get_mut(&full) {
                while let Some(rid) = qd.pop_front() {
                    if let Some(rec) = self.records.get(&rid) {
                        self.matched += 1;
                        return EchoDecision::Echo {
                            receipt_id: Some(rid.clone()),
                            status: Some(rec.status.clone()),
                            matched_by: "content",
                        };
                    }
                }
            }
        }
        EchoDecision::Echo {
            receipt_id: None,
            status: None,
            matched_by: if q.message_id.is_empty() {
                "self_flag"
            } else {
                "self_message_id"
            },
        }
    }
}

fn record_text_key(rec: &EchoRecord) -> String {
    let text = normalize_echo_text(&rec.text);
    let content = if !text.is_empty() {
        format!("text:{text}")
    } else if !rec.media_kind.is_empty() {
        format!("media:{}:{}", rec.media_kind, rec.receipt_id)
    } else {
        String::new()
    };
    if content.is_empty() {
        String::new()
    } else {
        format!("{content}|{}:{}", rec.login_id, rec.channel_id)
    }
}

async fn echo_actor(mut rx: mpsc::Receiver<EchoCommand>) {
    let mut state = EchoState::new(4096);
    while let Some(cmd) = rx.recv().await {
        match cmd {
            EchoCommand::Record(rec) => state.record(rec),
            EchoCommand::Classify(q, tx) => {
                let decision = state.classify(&q);
                let _ = tx.send(decision);
            }
            EchoCommand::ConfirmMarked {
                receipt_id,
                message_ids,
            } => {
                // 把回声带来的 message_id 补充到映射，后续同 ID 回声直接识别。
                if let Some(rec) = state.records.get_mut(&receipt_id) {
                    for id in &message_ids {
                        if !id.is_empty() && !rec.message_ids.contains(id) {
                            rec.message_ids.push(id.clone());
                            state
                                .by_id
                                .insert(format!("{}:{id}", rec.login_id), receipt_id.clone());
                        }
                    }
                    rec.status = "sent".into();
                }
            }
            EchoCommand::Stats(tx) => {
                let _ = tx.send(json!({
                    "records": state.records.len(),
                    "by_id": state.by_id.len(),
                    "content_queues": state.by_content.len(),
                    "matched": state.matched,
                    "self_events": state.ignored_self,
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use acumen_storage::Db;

    fn temp_db(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "acumen-outbox-{tag}-{}-{nanos}.db",
            std::process::id()
        ))
    }

    fn begin(idem: &str) -> BeginReceipt {
        BeginReceipt {
            receipt_id: new_receipt_id(),
            op_id: "op1".into(),
            idem_key: idem.into(),
            plugin_id: "echo".into(),
            feature: "echo".into(),
            generation: 1,
            channel_id: "g1".into(),
            group_id: "g1".into(),
            login_id: "red:1".into(),
            platform: "red".into(),
            self_id: "1".into(),
            actor_json: "{}".into(),
            call_chain_json: "[]".into(),
            text: "hello".into(),
            reply_to: "".into(),
            media_kind: "".into(),
            media_size: 0,
            session_id: "s1".into(),
            session_epoch: 1,
            track_since_ms: now_ms(),
        }
    }

    #[test]
    fn receipt_state_machine_is_idempotent_and_audited() {
        let path = temp_db("state");
        let db = Arc::new(Db::open(&path).unwrap());
        let store = OutboxStore::new(db);
        let req = begin("echo|red:1|g1|op1");
        let id = match store.begin_receipt(&req).unwrap() {
            BeginOutcome::New(id) => id,
            _ => panic!("new expected"),
        };
        match store.begin_receipt(&begin("echo|red:1|g1|op1")).unwrap() {
            BeginOutcome::Existing(v) => assert_eq!(v["receipt_id"].as_str(), Some(id.as_str())),
            _ => panic!("existing expected"),
        }
        store
            .mark_status(
                &id,
                SendStatus::Confirmed,
                &["m1".into()],
                "",
                ReceiptAuditAction::Confirmed,
                true,
                0,
                "host",
            )
            .unwrap();
        let row = store.by_id(&id).unwrap();
        assert_eq!(row["status"], "sent");
        assert_eq!(row["state"], "confirmed");
        assert_eq!(row["confirmed"], true);
        let trail = store.audit_trail(&id, 20);
        assert!(trail.len() >= 2);
        assert_eq!(trail.last().unwrap()["to"], "sent");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn failed_idempotency_key_can_be_reused_and_audits_unknown() {
        let path = temp_db("retry");
        let db = Arc::new(Db::open(&path).unwrap());
        let store = OutboxStore::new(db);
        let req = begin("idem-2");
        let id = match store.begin_receipt(&req).unwrap() {
            BeginOutcome::New(id) => id,
            _ => panic!(),
        };
        store
            .mark_status(
                &id,
                SendStatus::Unknown,
                &[],
                "timeout",
                ReceiptAuditAction::Unknown,
                false,
                0,
                "host",
            )
            .unwrap();
        let row = store.by_id(&id).unwrap();
        assert_eq!(row["status"], "unknown");
        assert_eq!(row["state"], "unknown");
        assert_eq!(row["confirmed"], false);
        // unknown 同幂等键必须复用原回执，不得重发
        match store.begin_receipt(&begin("idem-2")).unwrap() {
            BeginOutcome::Existing(v) => assert_eq!(v["receipt_id"].as_str(), Some(id.as_str())),
            _ => panic!("unknown must be reused"),
        }
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn echo_actor_matches_message_id_and_content() {
        let handle = EchoHandle::start(128);
        handle
            .record(EchoRecord {
                receipt_id: "rc-1".into(),
                login_id: "red:1".into(),
                channel_id: "g1".into(),
                group_id: "g1".into(),
                message_ids: vec!["m-1".into()],
                text: "hello world".into(),
                media_kind: "".into(),
                ts_ms: now_ms(),
                status: "pending".into(),
            })
            .await;
        let d = handle
            .classify(EchoQuery {
                login_id: "red:1".into(),
                channel_id: "g1".into(),
                message_id: "m-1".into(),
                text: "".into(),
                media_fingerprint: "".into(),
                is_self: true,
                ts_ms: now_ms(),
            })
            .await;
        assert!(matches!(
            d,
            EchoDecision::Echo {
                matched_by: "message_id",
                ..
            }
        ));
        let d = handle
            .classify(EchoQuery {
                login_id: "red:1".into(),
                channel_id: "g1".into(),
                message_id: "m-x".into(),
                text: "Hello  World".into(),
                media_fingerprint: "".into(),
                is_self: true,
                ts_ms: now_ms(),
            })
            .await;
        assert!(matches!(
            d,
            EchoDecision::Echo {
                matched_by: "content",
                ..
            }
        ));
        let other = handle
            .classify(EchoQuery {
                login_id: "red:1".into(),
                channel_id: "g1".into(),
                message_id: "m-y".into(),
                text: "user message".into(),
                media_fingerprint: "".into(),
                is_self: false,
                ts_ms: now_ms(),
            })
            .await;
        assert_eq!(other, EchoDecision::NotEcho);
    }
}
