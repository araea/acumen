use super::*;

pub(crate) async fn api_receipts(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let status = q.get("status").map(String::as_str);
    let limit = q
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(100);
    let include_dismissed = q
        .get("include_dismissed")
        .is_some_and(|v| v == "1" || v == "true");
    let rows = crate::receipts::list_filtered(&st.app, status, limit, include_dismissed);
    let (failed, failed_dismissed) = crate::receipts::failed_counts(&st.app);
    Ok(Json(
        json!({"ok": true, "receipts": rows, "unresolved": crate::receipts::unresolved_count(&st.app), "failed": failed, "failed_dismissed": failed_dismissed}),
    ))
}

pub(crate) async fn api_receipt_reconcile(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let receipt = crate::receipts::reconcile(&st.app, &id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "receipt": receipt})))
}

pub(crate) async fn api_receipt_retry(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let receipt = crate::receipts::retry_failed(&st.app, &id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "receipt": receipt})))
}

pub(crate) async fn api_receipt_dismiss(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let receipt =
        crate::receipts::dismiss_receipt(&st.app, &id).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "receipt": receipt})))
}

pub(crate) async fn api_receipt_dismiss_all(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let dismissed =
        crate::receipts::dismiss_all_failed(&st.app).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "dismissed": dismissed})))
}

pub(crate) async fn api_reconcile_all(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let pending = crate::receipts::unresolved(&st.app, 500);
    let ids: Vec<String> = pending
        .iter()
        .filter_map(|r| {
            r.get("receipt_id")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .collect();
    let results = crate::receipts::reconcile_many(&st.app, &ids, false)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let mut sent = 0usize;
    let mut still_pending = 0usize;
    let mut failed = 0usize;
    let mut unverified = 0usize;
    for r in &results {
        match r.get("status").and_then(Value::as_str).unwrap_or("") {
            "sent" => sent += 1,
            "failed" => failed += 1,
            "unverified" => unverified += 1,
            _ => still_pending += 1,
        }
    }
    Ok(Json(json!({
        "ok": true, "checked": results.len(), "sent": sent, "pending": still_pending,
        "failed": failed, "unverified": unverified, "receipts": results,
    })))
}

pub(crate) async fn api_receipts_dismiss_all(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let scope = body.get("scope").and_then(Value::as_str).unwrap_or("all");
    let dismissed = crate::receipts::dismiss_all_scope(&st.app, scope)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "dismissed": dismissed})))
}
