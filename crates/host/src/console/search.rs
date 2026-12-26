use super::*;

pub(crate) fn search_pending_view(st: &ConsoleState, mut index: Value) -> Value {
    let max_id = st
        .app
        .db
        .query("SELECT COALESCE(MAX(id), 0) FROM messages", &[])
        .ok()
        .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
        .unwrap_or(0);
    let high = index.get("high_water").and_then(Value::as_i64).unwrap_or(0);
    if let Some(obj) = index.as_object_mut() {
        obj.insert("source_max_id".into(), json!(max_id));
        obj.insert("pending_estimate".into(), json!((max_id - high).max(0)));
    }
    index
}

pub(crate) async fn api_search(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let val = |k: &str| {
        q.get(k)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let since = match val("since") {
        Some(s) => Some(s.parse::<i64>().map_err(|_| {
            (
                StatusCode::BAD_REQUEST,
                "since 需要 Unix 秒时间戳".to_string(),
            )
        })?),
        None => None,
    };
    let until = match val("until") {
        Some(s) => Some(s.parse::<i64>().map_err(|_| {
            (
                StatusCode::BAD_REQUEST,
                "until 需要 Unix 秒时间戳".to_string(),
            )
        })?),
        None => None,
    };
    let params = crate::search::SearchParams {
        query: val("q").or_else(|| val("query")).unwrap_or_default(),
        limit: q
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(20)
            .clamp(1, 50),
        offset: q
            .get("offset")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .clamp(0, 300),
        group_id: val("group").or_else(|| val("group_id")),
        channel_id: val("channel").or_else(|| val("channel_id")),
        user_id: val("user").or_else(|| val("user_id")),
        platform: val("platform"),
        login_id: val("login_id"),
        since,
        until,
        kind: val("kind"),
        ..Default::default()
    };
    let index = st.app.search.clone();
    let mut result = tokio::task::spawn_blocking(move || index.search(&params))
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("search task failed: {e}"),
            )
        })?
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let idx = result.get("index").cloned().unwrap_or_else(|| json!({}));
    result["index"] = search_pending_view(&st, idx);
    Ok(Json(result))
}

pub(crate) async fn api_search_status(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let index = search_pending_view(&st, st.app.search.status());
    Ok(Json(json!({ "ok": true, "index": index })))
}

pub(crate) async fn api_search_facets(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let channel = q
        .get("channel")
        .or_else(|| q.get("channel_id"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut result = st
        .app
        .search
        .facets(channel.as_deref())
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let idx = result.get("index").cloned().unwrap_or_else(|| json!({}));
    result["index"] = search_pending_view(&st, idx);
    Ok(Json(result))
}

pub(crate) async fn api_search_context(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let id = q
        .get("id")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .ok_or((StatusCode::BAD_REQUEST, "id 需要消息编号".to_string()))?;
    let before = q
        .get("before")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10)
        .min(30);
    let after = q
        .get("after")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10)
        .min(30);
    let value = crate::search::context(&st.app.db, id, before, after)
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    Ok(Json(value))
}

pub(crate) async fn api_search_sync(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    st.app.search.notify();
    let index = search_pending_view(&st, st.app.search.status());
    Ok(Json(
        json!({ "ok": true, "requested": true, "index": index }),
    ))
}
