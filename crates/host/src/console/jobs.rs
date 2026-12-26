use super::*;

pub(crate) async fn api_tasks(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let rows = st.app.db.query(
        "SELECT id, plugin_id, feature, generation, login_id, channel_id, payload, every_seconds, next_run, active, last_run, failures, last_error, created_at, updated_at FROM tasks ORDER BY feature ASC, id ASC LIMIT 500",
        &[],
    ).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let tasks: Vec<Value> = rows.iter().map(|r| json!({
        "id": r[0].as_str(), "plugin_id": r[1].as_str(), "feature": r[2].as_str(),
        "generation": r[3].as_i64(), "login_id": r[4].as_str(), "channel_id": r[5].as_str(),
        "payload": serde_json::from_str::<Value>(r[6].as_str()).unwrap_or(Value::Null),
        "every_seconds": r[7].as_i64(), "next_run": r[8].as_i64(), "active": r[9].as_i64() != 0,
        "last_run": r[10].as_i64(), "failures": r[11].as_i64(), "last_error": r[12].as_str(),
        "created_at": r[13].as_i64(), "updated_at": r[14].as_i64()
    })).collect();
    Ok(Json(json!({"ok": true, "tasks": tasks})))
}

pub(crate) async fn api_task_run(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let changes = st
        .app
        .db
        .execute(
            "UPDATE tasks SET next_run = 1, updated_at = ? WHERE id = ?",
            &[
                crate::db::SqlVal::Int(now_secs()),
                crate::db::SqlVal::Text(id.clone()),
            ],
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if changes == 0 {
        return Err((StatusCode::NOT_FOUND, "task not found".into()));
    }
    Ok(Json(json!({"ok": true, "id": id})))
}

pub(crate) async fn api_task_cancel(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let changes = st
        .app
        .db
        .execute(
            "UPDATE tasks SET active = 0, updated_at = ? WHERE id = ?",
            &[
                crate::db::SqlVal::Int(now_secs()),
                crate::db::SqlVal::Text(id.clone()),
            ],
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if changes == 0 {
        return Err((StatusCode::NOT_FOUND, "task not found".into()));
    }
    Ok(Json(json!({"ok": true, "id": id, "active": false})))
}

pub(crate) async fn api_jobs(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let feature = q.get("feature").map(String::as_str);
    let status = q.get("status").map(String::as_str);
    let limit = q
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(100);
    Ok(Json(
        json!({"ok": true, "jobs": crate::jobs::list_jobs(&st.app, feature, status, limit), "summary": crate::jobs::summary(&st.app)}),
    ))
}

pub(crate) async fn api_job_cancel(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let job = crate::jobs::cancel_job(&st.app, &id, "cancelled by console")
        .map_err(|e| (StatusCode::NOT_FOUND, e.message))?;
    st.app.log_line(&format!("console cancelled job {id}"));
    Ok(Json(json!({"ok": true, "job": job})))
}

pub(crate) async fn api_job_retry(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let job = crate::jobs::retry_job(&st.app, &id, None)
        .map_err(|e| (StatusCode::NOT_FOUND, e.message))?;
    st.app.log_line(&format!("console retried job {id}"));
    Ok(Json(json!({"ok": true, "job": job})))
}

pub(crate) async fn api_trace(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let event_id = q
        .get("event_id")
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "event_id required".to_string()))?;
    let flow = st.app.metrics.flow_for(event_id);
    let jobs = crate::jobs::list_by_event(&st.app, event_id, 20);
    let like = format!("%{event_id}%");
    let receipt_rows = st
        .app
        .db
        .query(
            &format!(
                "SELECT {} FROM receipts WHERE call_chain LIKE ? ORDER BY created_at DESC LIMIT 20",
                crate::receipts::RECEIPT_COLS
            ),
            &[crate::db::SqlVal::Text(like)],
        )
        .unwrap_or_default();
    let receipts: Vec<Value> = receipt_rows
        .iter()
        .filter_map(|r| crate::receipts::row_to_json(r))
        .collect();
    Ok(Json(
        json!({"ok": true, "event_id": event_id, "flow": flow, "jobs": jobs, "receipts": receipts}),
    ))
}

pub(crate) async fn api_audit(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let limit = q
        .get("limit")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(100)
        .clamp(1, 1000);
    let query = q
        .get("q")
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let rows = st
        .app
        .db
        .query(
            "SELECT id, ts, actor, action, detail FROM audit ORDER BY id DESC LIMIT ?",
            &[crate::db::SqlVal::Int(limit)],
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let items: Vec<Value> = rows.iter().map(|r| json!({
        "id": r[0].as_i64(), "ts": r[1].as_i64(), "actor": r[2].as_str(), "action": r[3].as_str(), "detail": r[4].as_str()
    })).filter(|item| query.is_empty() || item.to_string().to_ascii_lowercase().contains(&query)).collect();
    Ok(Json(json!({"ok": true, "items": items})))
}
