use super::*;

pub(crate) fn job_submit(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let grant = require_grant(app, worker, &params)?;
    crate::jobs::submit_job(app, worker, &grant, &params)
}

pub(crate) fn job_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("job_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "job_id required"))?;
    let Some(job) = crate::jobs::get_job(app, id) else {
        return Err(ProtoError::new("not_found", format!("job {id} not found")));
    };
    if job.get("feature").and_then(Value::as_str) != Some(worker.feature.as_str()) {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "job belongs to another feature",
        ));
    }
    Ok(job)
}

pub(crate) fn job_cancel(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("job_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "job_id required"))?;
    let Some(job) = crate::jobs::get_job(app, id) else {
        return Err(ProtoError::new("not_found", format!("job {id} not found")));
    };
    if job.get("feature").and_then(Value::as_str) != Some(worker.feature.as_str()) {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "job belongs to another feature",
        ));
    }
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("cancelled by plugin");
    crate::jobs::cancel_job(app, id, reason)
}

pub(crate) fn job_cancel_op(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let op_key = params
        .get("op_key")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "op_key required"))?;
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("cancelled by plugin");
    let cancelled = crate::jobs::cancel_jobs_by_op(app, &worker.feature, op_key, reason);
    Ok(json!({"ok": true, "cancelled": cancelled, "count": cancelled.len()}))
}

pub(crate) fn job_update(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let grant = require_grant(app, worker, &params)?;
    crate::jobs::update_job(app, worker, &grant, &params)
}
