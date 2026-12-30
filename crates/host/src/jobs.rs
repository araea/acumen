#![allow(clippy::too_many_arguments, clippy::type_complexity, dead_code)]
use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::{Worker, append_log};
use acumen_proto::ProtoError;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const JOB_COLS: &str = "id, plugin_id, feature, package_version, kind, op_key, payload, status, priority, attempts, max_attempts, deadline_at, next_run_at, lease_until, worker_id, generation, login_id, platform, adapter, self_id, channel_id, group_id, user_id, actor, call_chain, allowed_targets, event_id, topic, trigger_message_id, result, error, progress, created_at, updated_at, started_at, finished_at, dedupe_key";

pub struct ActiveJob {
    pub job_id: String,
    pub feature: String,
    pub worker: Arc<Worker>,
    pub rpc_id: Arc<AtomicU64>,
    pub token: String,
}

pub struct JobRuntime {
    pub active: Mutex<HashMap<String, ActiveJob>>,
    pub cancel_flags: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub active_by_feature: Mutex<HashMap<String, usize>>,
    pub notify: tokio::sync::Notify,
    pub concurrency: usize,
    pub per_feature: usize,
    pub max_queue_per_feature: usize,
}

impl JobRuntime {
    pub fn from_env() -> Arc<Self> {
        let concurrency = crate::util::env_var("ACUMEN_JOB_CONCURRENCY")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(32)
            .clamp(1, 1024);
        let per_feature = crate::util::env_var("ACUMEN_JOB_PER_FEATURE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(8)
            .clamp(1, 256);
        let max_queue_per_feature = crate::util::env_var("ACUMEN_JOB_QUEUE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(256)
            .clamp(8, 8192);
        Arc::new(Self {
            active: Mutex::new(HashMap::new()),
            cancel_flags: Mutex::new(HashMap::new()),
            active_by_feature: Mutex::new(HashMap::new()),
            notify: tokio::sync::Notify::new(),
            concurrency,
            per_feature,
            max_queue_per_feature,
        })
    }

    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn active_for_feature(&self, feature: &str) -> usize {
        *self
            .active_by_feature
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(feature)
            .unwrap_or(&0)
    }

    fn add_active_feature(&self, feature: &str) {
        let mut map = self
            .active_by_feature
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *map.entry(feature.to_string()).or_insert(0) += 1;
    }

    fn remove_active_feature(&self, feature: &str) {
        let mut map = self
            .active_by_feature
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(n) = map.get_mut(feature) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                map.remove(feature);
            }
        }
    }

    pub fn cancel_flag(&self, job_id: &str) -> Option<Arc<AtomicBool>> {
        self.cancel_flags
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(job_id)
            .cloned()
    }
}

fn col_json(row: &[SqlVal]) -> Option<Value> {
    if row.len() < 36 {
        return None;
    }
    let payload: Value = serde_json::from_str(row[6].as_str()).unwrap_or(Value::Null);
    let actor: Value = serde_json::from_str(row[23].as_str()).unwrap_or(Value::Null);
    let chain: Value = serde_json::from_str(row[24].as_str()).unwrap_or_else(|_| json!([]));
    let targets: Value = serde_json::from_str(row[25].as_str()).unwrap_or_else(|_| json!([]));
    let result: Value = if row[29].as_str().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(row[29].as_str())
            .unwrap_or(Value::String(row[29].as_str().to_string()))
    };
    let progress: Value = if row[31].as_str().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(row[31].as_str()).unwrap_or(Value::Null)
    };
    Some(json!({
        "id": row[0].as_str(),
        "job_id": row[0].as_str(),
        "plugin_id": row[1].as_str(),
        "feature": row[2].as_str(),
        "package_version": row[3].as_str(),
        "kind": row[4].as_str(),
        "op_key": row[5].as_str(),
        "payload": payload,
        "status": row[7].as_str(),
        "priority": row[8].as_i64(),
        "attempts": row[9].as_i64(),
        "max_attempts": row[10].as_i64(),
        "deadline_at": row[11].as_i64(),
        "next_run_at": row[12].as_i64(),
        "worker_id": row[14].as_i64(),
        "generation": row[15].as_i64(),
        "login_id": row[16].as_str(),
        "platform": row[17].as_str(),
        "adapter": row[18].as_str(),
        "self_id": row[19].as_str(),
        "channel_id": row[20].as_str(),
        "group_id": row[21].as_str(),
        "user_id": row[22].as_str(),
        "actor": actor,
        "call_chain": chain,
        "allowed_targets": targets,
        "event_id": row[26].as_str(),
        "topic": row[27].as_str(),
        "trigger_message_id": row[28].as_str(),
        "result": result,
        "error": row[30].as_str(),
        "progress": progress,
        "created_at": row[32].as_i64(),
        "updated_at": row[33].as_i64(),
        "started_at": row[34].as_i64(),
        "finished_at": row[35].as_i64(),
        "dedupe_key": row.get(36).map(|v| v.as_str().to_string()).unwrap_or_default(),
    }))
}

pub fn get_job(app: &App, id: &str) -> Option<Value> {
    let sql = format!("SELECT {JOB_COLS} FROM jobs WHERE id = ? LIMIT 1");
    let rows = app.db.query(&sql, &[SqlVal::Text(id.to_string())]).ok()?;
    rows.first().and_then(|r| col_json(r))
}

pub fn list_by_event(app: &App, event_id: &str, limit: usize) -> Vec<Value> {
    let sql =
        format!("SELECT {JOB_COLS} FROM jobs WHERE event_id = ? ORDER BY created_at ASC LIMIT ?");
    app.db
        .query(
            &sql,
            &[
                SqlVal::Text(event_id.to_string()),
                SqlVal::Int(limit.clamp(1, 100) as i64),
            ],
        )
        .unwrap_or_default()
        .iter()
        .filter_map(|r| col_json(r))
        .collect()
}

pub fn cleanup_old_jobs(app: &Arc<App>) {
    let days = crate::util::env_var("ACUMEN_JOB_RETENTION_DAYS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(14)
        .max(1);
    let cutoff = crate::util::now_ms().saturating_sub(days.saturating_mul(86_400_000)) as i64;
    let _ = app.db.execute(
        "DELETE FROM jobs WHERE status IN ('done','failed','cancelled','expired') AND finished_at > 0 AND finished_at < ?",
        &[SqlVal::Int(cutoff)],
    );
    // 诊断留存上限：终态任务最多保留 5000 条，防止磁盘无界增长。
    let _ = app.db.execute(
        "DELETE FROM jobs WHERE id IN (SELECT id FROM jobs WHERE status IN ('done','failed','cancelled','expired') ORDER BY finished_at DESC LIMIT -1 OFFSET 5000)",
        &[],
    );
}

pub fn list_jobs(
    app: &App,
    feature: Option<&str>,
    status: Option<&str>,
    limit: usize,
) -> Vec<Value> {
    let limit = limit.clamp(1, 500) as i64;
    let mut sql = format!("SELECT {JOB_COLS} FROM jobs WHERE 1=1");
    let mut args: Vec<SqlVal> = Vec::new();
    if let Some(feature) = feature.filter(|f| !f.is_empty()) {
        sql.push_str(" AND feature = ?");
        args.push(SqlVal::Text(feature.to_string()));
    }
    if let Some(status) = status.filter(|s| !s.is_empty() && *s != "all") {
        sql.push_str(" AND status = ?");
        args.push(SqlVal::Text(status.to_string()));
    }
    sql.push_str(" ORDER BY created_at DESC LIMIT ?");
    args.push(SqlVal::Int(limit));
    app.db
        .query(&sql, &args)
        .unwrap_or_default()
        .iter()
        .filter_map(|r| col_json(r))
        .collect()
}

pub fn summary(app: &App) -> Value {
    let rows = app
        .db
        .query("SELECT status, COUNT(*) FROM jobs GROUP BY status", &[])
        .unwrap_or_default();
    let mut counts = serde_json::Map::new();
    let mut total = 0i64;
    for row in rows {
        let n = row.get(1).map(|v| v.as_i64()).unwrap_or(0);
        total += n;
        counts.insert(row[0].as_str().to_string(), json!(n));
    }
    let jobs = &app.jobs;
    json!({
        "total": total,
        "counts": counts,
        "active": jobs.active_count(),
        "queued": counts.get("queued").and_then(Value::as_i64).unwrap_or(0),
        "running": jobs.active_count(),
        "concurrency": jobs.concurrency,
        "per_feature": jobs.per_feature,
        "max_queue_per_feature": jobs.max_queue_per_feature,
    })
}

fn parse_actor(grant: &Grant) -> String {
    serde_json::to_string(&grant.actor).unwrap_or_else(|_| "{}".into())
}

fn parse_chain(grant: &Grant) -> String {
    serde_json::to_string(&grant.actor.call_chain).unwrap_or_else(|_| "[]".into())
}

fn parse_targets(grant: &Grant) -> String {
    serde_json::to_string(&grant.allowed_targets).unwrap_or_else(|_| "[]".into())
}

fn validate_job_params(
    params: &Value,
) -> Result<(String, Value, u64, u64, i64, String, String, bool), ProtoError> {
    let kind = params
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "kind required"))?;
    if kind.len() > 64
        || !kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(ProtoError::new("bad_params", "invalid kind"));
    }
    let payload = params.get("payload").cloned().unwrap_or(Value::Null);
    let payload_len = serde_json::to_string(&payload)
        .map(|s| s.len())
        .unwrap_or(usize::MAX);
    if payload_len > 256 * 1024 {
        return Err(ProtoError::new(
            "bad_params",
            "job payload too large (limit 256 KiB)",
        ));
    }
    let deadline_ms = params
        .get("deadline_ms")
        .and_then(Value::as_u64)
        .unwrap_or(120_000)
        .clamp(100, 86_400_000);
    let max_attempts = params
        .get("max_attempts")
        .and_then(Value::as_u64)
        .unwrap_or(2)
        .clamp(1, 5);
    let priority = params
        .get("priority")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(-100, 100);
    let op_key = params
        .get("op_key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(200)
        .collect::<String>();
    let dedupe_key = params
        .get("dedupe_key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(200)
        .collect::<String>();
    let replace = params
        .get("replace")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Ok((
        kind.to_string(),
        payload,
        deadline_ms,
        max_attempts,
        priority,
        op_key,
        dedupe_key,
        replace,
    ))
}

pub fn submit_job(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    grant: &Grant,
    params: &Value,
) -> Result<Value, ProtoError> {
    let (kind, payload, deadline_ms, max_attempts, priority, op_key, dedupe_key, replace) =
        validate_job_params(params)?;
    let feature = worker.feature.clone();
    let now = crate::util::now_ms();
    let deadline_at = now.saturating_add(deadline_ms);
    let scope_dedupe = if dedupe_key.is_empty() {
        String::new()
    } else {
        format!("{feature}|{}", dedupe_key)
    };
    // 幂等创建键：跨重启和重试返回同一任务。
    if !scope_dedupe.is_empty() {
        let rows = app
            .db
            .query(
                &format!(
                    "SELECT {JOB_COLS} FROM jobs WHERE feature = ? AND dedupe_key = ? LIMIT 1"
                ),
                &[
                    SqlVal::Text(feature.clone()),
                    SqlVal::Text(scope_dedupe.clone()),
                ],
            )
            .unwrap_or_default();
        if let Some(job) = rows.first().and_then(|r| col_json(r)) {
            let mut out = job;
            if let Some(obj) = out.as_object_mut() {
                obj.insert("existing".into(), json!(true));
            }
            return Ok(out);
        }
    }
    // 队列上限：每功能排队+运行中任务数量有界，超限返回可重试过载，不静默丢弃。
    let pending: i64 = app
        .db
        .query(
            "SELECT COUNT(*) FROM jobs WHERE feature = ? AND status IN ('queued', 'running')",
            &[SqlVal::Text(feature.clone())],
        )
        .ok()
        .and_then(|rows| rows.first().and_then(|r| r.first().map(|v| v.as_i64())))
        .unwrap_or(0);
    if pending as usize >= app.jobs.max_queue_per_feature {
        return Err(ProtoError::retryable(
            "overloaded",
            format!(
                "job queue full for {feature} (limit {})",
                app.jobs.max_queue_per_feature
            ),
        ));
    }
    let mut replaced: Vec<String> = Vec::new();
    if !op_key.is_empty() {
        let rows = app.db.query(
            "SELECT id FROM jobs WHERE feature = ? AND op_key = ? AND status IN ('queued', 'running') ORDER BY created_at ASC",
            &[SqlVal::Text(feature.clone()), SqlVal::Text(op_key.clone())],
        ).unwrap_or_default();
        let ids: Vec<String> = rows
            .iter()
            .filter_map(|r| r.first().map(|v| v.as_str().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
        if !ids.is_empty() {
            if !replace && let Some(existing) = get_job(app, &ids[0]) {
                let mut out = existing;
                if let Some(obj) = out.as_object_mut() {
                    obj.insert("existing".into(), json!(true));
                }
                return Ok(out);
            }
            for id in ids {
                let _ = cancel_job(app, &id, "replaced");
                replaced.push(id);
            }
        }
    }
    let id = format!("job-{}", crate::util::random_hex(8));
    let payload_text = serde_json::to_string(&payload).unwrap_or_else(|_| "null".into());
    let actor = parse_actor(grant);
    let chain = parse_chain(grant);
    let targets = parse_targets(grant);
    let deadline_i = deadline_at as i64;
    let now_i = now as i64;
    app.db.execute(
        "INSERT INTO jobs(id, plugin_id, feature, package_version, kind, op_key, payload, status, priority, attempts, max_attempts, deadline_at, next_run_at, lease_until, worker_id, generation, login_id, platform, adapter, self_id, channel_id, group_id, user_id, actor, call_chain, allowed_targets, event_id, topic, trigger_message_id, result, error, progress, created_at, updated_at, started_at, finished_at, dedupe_key) VALUES(?,?,?,?,?,?,?,'queued',?,0,?,?,?,0,0,0,?,?,?,?,?,?,?,?,?,?,?,?,?,'','','',?,?,0,0,?)",
        &[
            SqlVal::Text(id.clone()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(feature.clone()),
            SqlVal::Text(worker.version.clone()), SqlVal::Text(kind.clone()), SqlVal::Text(op_key.clone()),
            SqlVal::Text(payload_text), SqlVal::Int(priority), SqlVal::Int(max_attempts as i64),
            SqlVal::Int(deadline_i), SqlVal::Int(now_i),
            SqlVal::Text(grant.login_id.clone()), SqlVal::Text(grant.platform.clone()), SqlVal::Text(grant.adapter.clone()),
            SqlVal::Text(grant.self_id.clone()), SqlVal::Text(grant.channel_id.clone()),
            SqlVal::Text(grant.group_id.clone().unwrap_or_default()), SqlVal::Text(grant.actor.user_id.clone()),
            SqlVal::Text(actor), SqlVal::Text(chain), SqlVal::Text(targets),
            SqlVal::Text(grant.event_id.clone()), SqlVal::Text(grant.topic.clone()), SqlVal::Text(grant.trigger_message_id.clone()),
            SqlVal::Int(now_i), SqlVal::Int(now_i), SqlVal::Text(scope_dedupe),
        ],
    ).map_err(|e| ProtoError::new("db", e))?;
    app.metrics.note_job_submitted(&feature, &kind);
    app.jobs.notify.notify_one();
    Ok(json!({
        "job_id": id, "id": id, "status": "queued", "kind": kind, "op_key": op_key,
        "deadline_at": deadline_at, "max_attempts": max_attempts, "existing": false, "replaced": replaced,
    }))
}

pub fn cancel_job(app: &Arc<App>, id: &str, reason: &str) -> Result<Value, ProtoError> {
    let Some(job) = get_job(app, id) else {
        return Err(ProtoError::new("not_found", format!("job {id} not found")));
    };
    let status = job.get("status").and_then(Value::as_str).unwrap_or("");
    if !matches!(status, "queued" | "running") {
        return Ok(job);
    }
    let now = crate::util::now_ms() as i64;
    app.db.execute(
        "UPDATE jobs SET status = 'cancelled', error = ?, updated_at = ?, finished_at = ?, lease_until = 0 WHERE id = ? AND status IN ('queued', 'running')",
        &[SqlVal::Text(reason.to_string()), SqlVal::Int(now), SqlVal::Int(now), SqlVal::Text(id.to_string())],
    ).map_err(|e| ProtoError::new("db", e))?;
    if let Some(flag) = app.jobs.cancel_flag(id) {
        flag.store(true, Ordering::SeqCst);
    }
    if let Some(active) = app
        .jobs
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(id)
    {
        let rpc_id = active.rpc_id.load(Ordering::SeqCst);
        if rpc_id > 0 {
            active.worker.cancel_rpc(rpc_id, reason);
        }
    }
    // 任务确实开始执行过才可能留下运行期状态（例如 oai 的「正在处理」表情）；排队中直接取消没有。
    if job.get("started_at").and_then(Value::as_i64).unwrap_or(0) > 0 {
        spawn_job_finished_hook(app, id);
    }
    if let Some(updated) = get_job(app, id) {
        app.metrics
            .note_job_cancelled(updated.get("feature").and_then(Value::as_str).unwrap_or(""));
        Ok(updated)
    } else {
        Ok(job)
    }
}

pub fn cancel_jobs_by_op(app: &Arc<App>, feature: &str, op_key: &str, reason: &str) -> Vec<String> {
    let rows = app.db.query(
        "SELECT id FROM jobs WHERE feature = ? AND op_key = ? AND status IN ('queued', 'running') ORDER BY created_at ASC",
        &[SqlVal::Text(feature.to_string()), SqlVal::Text(op_key.to_string())],
    ).unwrap_or_default();
    let mut cancelled = Vec::new();
    for row in rows {
        let id = row
            .first()
            .map(|v| v.as_str().to_string())
            .unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        if cancel_job(app, &id, reason).is_ok() {
            cancelled.push(id);
        }
    }
    cancelled
}

/// 插件换代/禁用/卸载：该功能的排队与在途任务立即失效，丢弃过期结果。
pub fn expire_feature_jobs(app: &Arc<App>, feature: &str, reason: &str) {
    let rows = app
        .db
        .query(
            "SELECT id FROM jobs WHERE feature = ? AND status IN ('queued', 'running')",
            &[SqlVal::Text(feature.to_string())],
        )
        .unwrap_or_default();
    for row in rows {
        if let Some(id) = row.first().map(|v| v.as_str().to_string())
            && !id.is_empty()
        {
            let _ = cancel_job(app, &id, reason);
        }
    }
}

/// 人工恢复：把失败/取消/过期的任务重新排队（同 id 保持 op_id 幂等，避免重复副作用）。
pub fn retry_job(app: &Arc<App>, id: &str, deadline_ms: Option<u64>) -> Result<Value, ProtoError> {
    let Some(job) = get_job(app, id) else {
        return Err(ProtoError::new("not_found", format!("job {id} not found")));
    };
    let status = job.get("status").and_then(Value::as_str).unwrap_or("");
    if matches!(status, "queued" | "running") {
        return Ok(job);
    }
    let now = crate::util::now_ms();
    let deadline = (now + deadline_ms.unwrap_or(300_000).clamp(100, 86_400_000)) as i64;
    app.db.execute(
        "UPDATE jobs SET status = 'queued', attempts = 0, next_run_at = ?, deadline_at = ?, error = '', result = '', lease_until = 0, worker_id = 0, finished_at = 0, updated_at = ? WHERE id = ?",
        &[SqlVal::Int(now as i64), SqlVal::Int(deadline), SqlVal::Int(now as i64), SqlVal::Text(id.to_string())],
    ).map_err(|e| ProtoError::new("db", e))?;
    app.jobs.notify.notify_one();
    Ok(get_job(app, id).unwrap_or(job))
}

pub fn job_is_cancelled(app: &Arc<App>, job_id: &str) -> bool {
    if let Some(flag) = app.jobs.cancel_flag(job_id) {
        return flag.load(Ordering::SeqCst);
    }
    // 没有内存标志（例如主机刚重启或任务已结束）时以持久状态为准。
    get_job(app, job_id)
        .map(|j| j.get("status").and_then(Value::as_str) != Some("running"))
        .unwrap_or(true)
}

pub fn job_live(app: &Arc<App>, job_id: &str) -> bool {
    let Some(job) = get_job(app, job_id) else {
        return false;
    };
    if job.get("status").and_then(Value::as_str) != Some("running") {
        return false;
    }
    let deadline = job.get("deadline_at").and_then(Value::as_i64).unwrap_or(0);
    if deadline > 0 && (crate::util::now_ms() as i64) > deadline {
        return false;
    }
    !job_is_cancelled(app, job_id)
}

fn finish_job(app: &Arc<App>, id: &str, status: &str, result: Option<&Value>, error: &str) {
    let now = crate::util::now_ms() as i64;
    let result_text = result
        .map(|v| serde_json::to_string(v).unwrap_or_else(|_| "null".into()))
        .unwrap_or_default();
    let changed = app
        .db
        .execute(
            "UPDATE jobs SET status = ?, result = ?, error = ?, updated_at = ?, finished_at = ?, lease_until = 0 WHERE id = ? AND status = 'running'",
            &[SqlVal::Text(status.to_string()), SqlVal::Text(result_text), SqlVal::Text(error.to_string()), SqlVal::Int(now), SqlVal::Int(now), SqlVal::Text(id.to_string())],
        )
        .unwrap_or(0)
        > 0;
    if changed {
        spawn_job_finished_hook(app, id);
    }
}

/// 以同一会话范围但不再绑定 `job_id` 的短时授权，向插件发出终态通知 `job.finished`。
///
/// 绑定 job 的授权在任务取消/结束后会被 `require_grant` 拒绝，插件无法再用它清理运行期留下的
/// 临时状态（例如 oai 给触发消息贴的「正在处理」表情）。这里走既有 `Frame::Event` 通道，旧版
/// SDK 会把未知事件交给默认空实现的 `on_notify`，无需协议或 SDK 换代。失败只记日志，不影响终态。
fn spawn_job_finished_hook(app: &Arc<App>, job_id: &str) {
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    struct HookGuard(Arc<App>);
    impl Drop for HookGuard {
        fn drop(&mut self) {
            self.0.supervisor.hook_end();
        }
    }
    let app = app.clone();
    app.supervisor.hook_begin();
    let guard = HookGuard(app.clone());
    let job_id = job_id.to_string();
    tokio::spawn(async move {
        let _guard = guard;
        let Some(job) = get_job(&app, &job_id) else {
            return;
        };
        if job.get("started_at").and_then(Value::as_i64).unwrap_or(0) <= 0 {
            return;
        }
        let feature = job
            .get("feature")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if feature.is_empty() {
            return;
        }
        // 优先交给仍在运行的 worker（包括禁用/卸载/换代后正在排空的旧代）；都不在时再按需
        // 拉起当前启用的版本（崩溃恢复走这条路径）。功能被禁用/卸载后绝不为收尾再拉新进程。
        let worker = if let Some(worker) = app.supervisor.worker_for_feature(&feature) {
            worker
        } else {
            let entry = app.index().features.get(&feature).cloned();
            let Some(entry) = entry.filter(|entry| entry.enabled) else {
                return;
            };
            drop(entry);
            match app.supervisor.ensure(&app, &feature).await {
                Ok(worker) => worker,
                Err(error) => {
                    append_log(
                        &app.instance.logs_dir(),
                        &feature,
                        &format!("job_finished hook skipped for {job_id}: {error}"),
                    );
                    return;
                }
            }
        };
        let token = app.create_grant(build_job_grant(&worker, &job, None, 0));
        let snapshot = json!({
            "id": job_id,
            "job_id": job_id,
            "kind": job.get("kind").cloned().unwrap_or(Value::Null),
            "status": job.get("status").cloned().unwrap_or(Value::Null),
            "platform": job.get("platform").cloned().unwrap_or(Value::Null),
            "login_id": job.get("login_id").cloned().unwrap_or(Value::Null),
            "channel_id": job.get("channel_id").cloned().unwrap_or(Value::Null),
            "group_id": job.get("group_id").cloned().unwrap_or(Value::Null),
            "trigger_message_id": job.get("trigger_message_id").cloned().unwrap_or(Value::Null),
        });
        let result = worker
            .call(
                "job_finished",
                json!({"token": token, "job": snapshot}),
                10_000,
            )
            .await;
        app.revoke_grant(&token);
        if let Err(error) = result {
            // 旧版插件/SDK 不认识这个回调，静默忽略；其余失败记一行日志。
            if !error.message.contains("unknown method") {
                append_log(
                    &app.instance.logs_dir(),
                    &feature,
                    &format!("job_finished hook failed for {job_id}: {error}"),
                );
            }
        }
    });
}

fn build_job_grant(
    worker: &Arc<Worker>,
    job: &Value,
    job_id: Option<String>,
    deadline_at_ms: u64,
) -> Grant {
    let actor: acumen_sdk::Actor = job
        .get("actor")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let allowed_targets: Vec<String> = job
        .get("allowed_targets")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let group_id = job
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Grant {
        feature: worker.feature.clone(),
        package_id: worker.package_id.clone(),
        worker_id: worker.worker_id,
        generation: worker.generation,
        login_id: job
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        platform: job
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        adapter: job
            .get("adapter")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        self_id: job
            .get("self_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        channel_id: job
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        group_id,
        actor,
        event_id: job
            .get("event_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        topic: job
            .get("topic")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        trigger_message_id: job
            .get("trigger_message_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        allowed_targets,
        created_at: crate::util::now_secs() as u64,
        job_id,
        deadline_at_ms,
        session_id: job
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        session_epoch: job
            .get("session_epoch")
            .and_then(Value::as_i64)
            .unwrap_or(0) as u32,
    }
}

fn requeue_job(app: &Arc<App>, id: &str, delay_ms: u64, error: &str) {
    let now = crate::util::now_ms();
    let next = now.saturating_add(delay_ms) as i64;
    let _ = app.db.execute(
        "UPDATE jobs SET status = 'queued', next_run_at = ?, error = ?, lease_until = 0, worker_id = 0, updated_at = ? WHERE id = ? AND status = 'running'",
        &[SqlVal::Int(next), SqlVal::Text(error.to_string()), SqlVal::Int(now as i64), SqlVal::Text(id.to_string())],
    );
}

fn recover_stale(app: &Arc<App>) {
    let now = crate::util::now_ms();
    let rows = app
        .db
        .query(
            "SELECT id, attempts, max_attempts, deadline_at FROM jobs WHERE status = 'running'",
            &[],
        )
        .unwrap_or_default();
    for row in rows {
        let id = row[0].as_str().to_string();
        let attempts = row[1].as_i64();
        let max_attempts = row[2].as_i64();
        let deadline_at = row[3].as_i64();
        if attempts < max_attempts && (deadline_at as u64) > now {
            let _ = app.db.execute(
                "UPDATE jobs SET status = 'queued', next_run_at = ?, lease_until = 0, worker_id = 0, updated_at = ?, error = 'host restarted; retry' WHERE id = ? AND status = 'running'",
                &[SqlVal::Int(now as i64), SqlVal::Int(now as i64), SqlVal::Text(id)],
            );
        } else {
            finish_job(
                app,
                &id,
                "failed",
                None,
                "host restarted and attempts exhausted",
            );
        }
    }
}

pub async fn run_job_runner(app: Arc<App>) {
    recover_stale(&app);
    let mut last_cleanup = crate::util::now_ms();
    loop {
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let now = crate::util::now_ms();
        if now.saturating_sub(last_cleanup) > 300_000 {
            last_cleanup = now;
            cleanup_old_jobs(&app);
        }
        dispatch_available(&app).await;
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(120)) => {}
            _ = app.jobs.notify.notified() => {}
        }
    }
}

async fn dispatch_available(app: &Arc<App>) {
    loop {
        let active_total = app.jobs.active_count();
        if active_total >= app.jobs.concurrency {
            return;
        }
        let now = crate::util::now_ms();
        let rows = app.db.query(
            "SELECT id, feature FROM jobs WHERE status = 'queued' AND next_run_at <= ? ORDER BY priority DESC, created_at ASC LIMIT 32",
            &[SqlVal::Int(now as i64)],
        ).unwrap_or_default();
        let mut claimed_any = false;
        for row in rows {
            let id = row[0].as_str().to_string();
            let feature = row[1].as_str().to_string();
            if app.jobs.active_count() >= app.jobs.concurrency {
                break;
            }
            if app.jobs.active_for_feature(&feature) >= app.jobs.per_feature {
                continue;
            }
            let lease_until = (now + 1_900_000) as i64;
            let changed = app.db.execute(
                "UPDATE jobs SET status = 'running', attempts = attempts + 1, started_at = ?, updated_at = ?, lease_until = ? WHERE id = ? AND status = 'queued'",
                &[SqlVal::Int(now as i64), SqlVal::Int(now as i64), SqlVal::Int(lease_until), SqlVal::Text(id.clone())],
            ).unwrap_or(0);
            if changed == 0 {
                continue;
            }
            claimed_any = true;
            app.jobs.add_active_feature(&feature);
            let app2 = app.clone();
            tokio::spawn(async move {
                let feature2 = feature.clone();
                run_job(app2.clone(), &id).await;
                app2.jobs.remove_active_feature(&feature2);
                app2.jobs.notify.notify_one();
            });
        }
        if !claimed_any {
            return;
        }
    }
}

async fn run_job(app: Arc<App>, id: &str) {
    let Some(job) = get_job(&app, id) else {
        return;
    };
    let feature = job
        .get("feature")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let now = crate::util::now_ms();
    let deadline_at = job.get("deadline_at").and_then(Value::as_i64).unwrap_or(0) as u64;
    if deadline_at <= now {
        finish_job(&app, id, "expired", None, "deadline exceeded before start");
        app.metrics.note_job_expired(&feature);
        return;
    }
    let package_version = job
        .get("package_version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let index = app.index();
    let Some(entry) = index.features.get(&feature).cloned() else {
        finish_job(&app, id, "failed", None, "feature not installed");
        app.metrics.note_job_failed(&feature);
        return;
    };
    if !entry.enabled {
        finish_job(&app, id, "cancelled", None, "feature disabled");
        app.metrics.note_job_cancelled(&feature);
        return;
    }
    if entry.version != package_version {
        finish_job(
            &app,
            id,
            "expired",
            None,
            &format!(
                "plugin version changed {} -> {}",
                package_version, entry.version
            ),
        );
        app.metrics.note_job_expired(&feature);
        return;
    }
    let worker = match app.supervisor.ensure(&app, &feature).await {
        Ok(worker) => worker,
        Err(error) => {
            let attempts = job.get("attempts").and_then(Value::as_i64).unwrap_or(1);
            let max_attempts = job.get("max_attempts").and_then(Value::as_i64).unwrap_or(1);
            if error.retryable && attempts < max_attempts {
                requeue_job(
                    &app,
                    id,
                    300 * (1u64 << (attempts.clamp(1, 5) as u64 - 1)),
                    &error.to_string(),
                );
                app.metrics.note_job_retried(&feature);
            } else {
                finish_job(&app, id, "failed", None, &error.to_string());
                app.metrics.note_job_failed(&feature);
            }
            return;
        }
    };
    if !worker
        .capabilities
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|c| c == "jobs")
    {
        finish_job(
            &app,
            id,
            "failed",
            None,
            "plugin does not support background jobs",
        );
        app.metrics.note_job_failed(&feature);
        return;
    }
    // 再次确认任务仍处于 running 且未被取消（cancel 可能发生在 ensure 期间）。
    let Some(current) = get_job(&app, id) else {
        return;
    };
    if current.get("status").and_then(Value::as_str) != Some("running") {
        return;
    }
    let cancel_flag = Arc::new(AtomicBool::new(false));
    app.jobs
        .cancel_flags
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id.to_string(), cancel_flag.clone());
    let chain: Vec<String> = job
        .get("call_chain")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let token = app.create_grant(build_job_grant(
        &worker,
        &job,
        Some(id.to_string()),
        deadline_at,
    ));
    let mut envelope = job.clone();
    if let Some(obj) = envelope.as_object_mut() {
        obj.insert("token".into(), json!(token));
        obj.insert("plugin_id".into(), json!(worker.package_id));
        obj.insert("feature".into(), json!(feature));
        obj.insert("generation".into(), json!(worker.generation));
        obj.insert("call_chain".into(), json!(chain));
    }
    let rpc_id = Arc::new(AtomicU64::new(0));
    app.jobs
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            id.to_string(),
            ActiveJob {
                job_id: id.to_string(),
                feature: feature.clone(),
                worker: worker.clone(),
                rpc_id: rpc_id.clone(),
                token: token.clone(),
            },
        );
    let remaining = deadline_at.saturating_sub(crate::util::now_ms()).max(100);
    let timeout_ms = remaining.min(86_400_000);
    let started = crate::util::now_ms();
    let result = worker
        .call_tracked(
            "handle_job",
            json!({"token": token, "job": envelope}),
            timeout_ms,
            Some(rpc_id.clone()),
        )
        .await;
    let elapsed = crate::util::now_ms().saturating_sub(started);
    app.revoke_grant(&token);
    app.jobs
        .active
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
    app.jobs
        .cancel_flags
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(id);
    let latest = get_job(&app, id);
    let status = latest
        .as_ref()
        .and_then(|j| j.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if status == "cancelled" || cancel_flag.load(Ordering::SeqCst) {
        app.metrics.note_job_cancelled(&feature);
        append_log(
            &app.instance.logs_dir(),
            &feature,
            &format!("job {id} cancelled after {} ms", elapsed),
        );
        return;
    }
    let attempts = latest
        .as_ref()
        .and_then(|j| j.get("attempts"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let max_attempts = latest
        .as_ref()
        .and_then(|j| j.get("max_attempts"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    match result {
        Ok(value) => {
            let inner = value.get("result").cloned();
            let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(true);
            if ok {
                let result_value = inner.or(Some(value));
                finish_job(&app, id, "done", result_value.as_ref(), "");
                app.metrics.note_job_done(&feature, elapsed);
                append_log(
                    &app.instance.logs_dir(),
                    &feature,
                    &format!("job {id} done in {} ms", elapsed),
                );
            } else {
                let err = value
                    .get("error")
                    .cloned()
                    .unwrap_or_else(|| json!("job failed"));
                let error_text = err
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| err.to_string());
                let retryable = err
                    .get("retryable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                handle_job_error(
                    &app,
                    id,
                    &feature,
                    attempts,
                    max_attempts,
                    deadline_at,
                    &error_text,
                    retryable,
                )
                .await;
                app.metrics.note_job_failed(&feature);
            }
        }
        Err(error) => {
            let cancelled = error.code == "cancelled";
            if cancelled {
                finish_job(&app, id, "cancelled", None, &error.to_string());
                app.metrics.note_job_cancelled(&feature);
                return;
            }
            let retryable = error.retryable;
            handle_job_error(
                &app,
                id,
                &feature,
                attempts,
                max_attempts,
                deadline_at,
                &error.to_string(),
                retryable,
            )
            .await;
            app.metrics.note_job_failed(&feature);
        }
    }
}

async fn handle_job_error(
    app: &Arc<App>,
    id: &str,
    feature: &str,
    attempts: i64,
    max_attempts: i64,
    deadline_at: u64,
    error: &str,
    retryable: bool,
) {
    let now = crate::util::now_ms();
    if now >= deadline_at {
        finish_job(app, id, "expired", None, error);
        app.metrics.note_job_expired(feature);
        return;
    }
    if retryable && attempts < max_attempts {
        let delay = 300u64.saturating_mul(1u64 << (attempts.clamp(1, 5) as u64 - 1));
        requeue_job(app, id, delay, error);
        app.metrics.note_job_retried(feature);
    } else {
        finish_job(app, id, "failed", None, error);
    }
}

pub fn update_job(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    grant: &Grant,
    params: &Value,
) -> Result<Value, ProtoError> {
    let job_id = params
        .get("job_id")
        .and_then(Value::as_str)
        .or(grant.job_id.as_deref())
        .ok_or_else(|| ProtoError::new("bad_params", "job_id required"))?;
    let Some(job) = get_job(app, job_id) else {
        return Err(ProtoError::new("not_found", "job not found"));
    };
    if job.get("feature").and_then(Value::as_str) != Some(worker.feature.as_str()) {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "job belongs to another feature",
        ));
    }
    if let Some(progress) = params.get("progress") {
        let text = serde_json::to_string(progress).unwrap_or_else(|_| "null".into());
        if text.len() <= 16 * 1024 {
            let now = crate::util::now_ms() as i64;
            app.db
                .execute(
                    "UPDATE jobs SET progress = ?, updated_at = ? WHERE id = ?",
                    &[
                        SqlVal::Text(text),
                        SqlVal::Int(now),
                        SqlVal::Text(job_id.to_string()),
                    ],
                )
                .map_err(|e| ProtoError::new("db", e))?;
        }
    }
    Ok(json!({"ok": true, "job_id": job_id}))
}
