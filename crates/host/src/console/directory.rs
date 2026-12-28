use super::*;

pub(crate) async fn api_directory(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let action_raw = q.get("action").map(String::as_str).unwrap_or("groups");
    let action = match action_raw {
        "groups" | "guilds" => "groups",
        "friends" | "contacts" => "friends",
        "recent" => "recent",
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("unknown action {action_raw}（支持 groups / friends / recent）"),
            ));
        }
    };
    let req_login = q
        .get("login_id")
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let req_plat = q
        .get("platform")
        .map(String::as_str)
        .filter(|s| !s.is_empty() && *s != "all")
        .unwrap_or("");
    let query = q
        .get("query")
        .map(|s| norm_search_text(s))
        .unwrap_or_default();
    let limit = q
        .get("limit")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(80)
        .clamp(1, 2000);

    let mut conns: Vec<(String, String)> = st
        .app
        .satori
        .connections()
        .into_iter()
        .filter(|c| {
            c.available()
                && (req_login.is_empty() || c.login_id == req_login)
                && (req_plat.is_empty() || c.platform == req_plat)
        })
        .map(|c| (c.login_id, c.platform))
        .collect();
    conns.sort();

    if conns.is_empty() {
        return Ok(Json(
            json!({"ok": true, "items": [], "count": 0, "total_matched": 0, "failed": [], "note": "对应平台暂无在线账号，连上后即可按名字搜索"}),
        ));
    }

    let now = now_secs();
    let mut all_items: Vec<DirectoryItem> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for (login_id, _plat) in &conns {
        let ck = format!("{login_id}|{action}");
        let cached: Option<Arc<Vec<DirectoryItem>>> = {
            let mut cache = st.directory_cache.lock().unwrap_or_else(|e| e.into_inner());
            match cache.get(&ck) {
                Some(entry) if now - entry.at < 120 => Some(entry.indexed.clone()),
                _ => {
                    cache.remove(&ck);
                    None
                }
            }
        };
        let items = if let Some(entry) = cached {
            entry
        } else {
            let (fetched, err) =
                crate::directory::fetch_platform_directory(&st.app, login_id, action).await;
            if let Some(e) = err {
                failed.push(format!(
                    "{login_id}: {}",
                    crate::configapi::redact_toml_text(&e.chars().take(80).collect::<String>())
                ));
            }
            let indexed = Arc::new(index_directory(fetched));
            st.directory_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    ck,
                    DirectoryCache {
                        at: now,
                        indexed: indexed.clone(),
                    },
                );
            indexed
        };
        all_items.extend(items.iter().cloned());
    }

    let terms: Vec<&str> = query.split_whitespace().collect();
    let mut filtered: Vec<DirectoryItem> = if terms.is_empty() {
        all_items
    } else {
        all_items
            .into_iter()
            .filter(|it| terms.iter().all(|tok| it.hay.contains(tok)))
            .collect()
    };
    let rank_code = |it: &DirectoryItem| -> u8 {
        if it.id == query {
            0
        } else if it.name_norm.starts_with(&query) {
            1
        } else {
            2
        }
    };
    filtered.sort_by(|a, b| {
        rank_code(a)
            .cmp(&rank_code(b))
            .then_with(|| a.name_norm.cmp(&b.name_norm))
    });
    let total_matched = filtered.len();
    let items: Vec<Value> = filtered.into_iter().take(limit).map(|it| it.item).collect();
    Ok(Json(
        json!({"ok": true, "items": items, "count": items.len(), "total_matched": total_matched, "failed": failed}),
    ))
}

pub(crate) async fn api_avatar(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    let login_id = q.get("login_id").map(String::as_str).unwrap_or("").trim();
    if login_id.is_empty() {
        return (StatusCode::BAD_REQUEST, "login_id required").into_response();
    }
    let now = now_secs();
    let mut avatar_url = st
        .app
        .satori
        .lookup_connection(login_id)
        .map(|conn| conn.profile.avatar.trim().to_string())
        .unwrap_or_default();
    if let Some(rest) = avatar_url.strip_prefix("//") {
        avatar_url = format!("https://{rest}");
    }
    let cache_entry = {
        let cache = st.avatar_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.get(login_id).cloned()
    };
    let serve = |bytes: Arc<Vec<u8>>, content_type: String, etag: String| -> Response {
        if headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            == Some(etag.as_str())
        {
            return (
                StatusCode::NOT_MODIFIED,
                [(
                    header::ETAG,
                    HeaderValue::from_str(&etag)
                        .unwrap_or_else(|_| HeaderValue::from_static("\"0\"")),
                )],
            )
                .into_response();
        }
        (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_str(&content_type)
                        .unwrap_or(HeaderValue::from_static("image/jpeg")),
                ),
                (
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("private, max-age=21600"),
                ),
                (
                    header::ETAG,
                    HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"0\"")),
                ),
            ],
            bytes.as_ref().clone(),
        )
            .into_response()
    };
    // 缓存必须同时匹配当前头像地址：账号换头像/首次拿到头像后立刻重新拉取。
    if let Some(entry) = &cache_entry
        && entry.source_url == avatar_url
        && !avatar_url.is_empty()
        && now - entry.at < 6 * 3600
    {
        return serve(
            entry.bytes.clone(),
            entry.content_type.clone(),
            entry.etag.clone(),
        );
    }
    if avatar_url.is_empty()
        || !(avatar_url.starts_with("http://") || avatar_url.starts_with("https://"))
    {
        return (StatusCode::NOT_FOUND, "avatar unavailable").into_response();
    }
    let fetched = st
        .app
        .satori
        .http()
        .get(&avatar_url)
        .header(
            header::ACCEPT,
            "image/avif,image/webp,image/png,image/jpeg,image/*;q=0.8",
        )
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await;
    let Ok(resp) = fetched else {
        if let Some(entry) = &cache_entry
            && entry.source_url == avatar_url
        {
            return serve(
                entry.bytes.clone(),
                entry.content_type.clone(),
                entry.etag.clone(),
            );
        }
        return (StatusCode::BAD_GATEWAY, "avatar fetch failed").into_response();
    };
    if !resp.status().is_success() {
        if let Some(entry) = &cache_entry
            && entry.source_url == avatar_url
        {
            return serve(
                entry.bytes.clone(),
                entry.content_type.clone(),
                entry.etag.clone(),
            );
        }
        return (StatusCode::BAD_GATEWAY, "avatar upstream error").into_response();
    }
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    if !content_type.starts_with("image/") {
        return (StatusCode::BAD_GATEWAY, "avatar is not image").into_response();
    }
    let bytes = match resp.bytes().await {
        Ok(b) if !b.is_empty() && b.len() <= 3 * 1024 * 1024 => b.to_vec(),
        _ => return (StatusCode::BAD_GATEWAY, "avatar too large or empty").into_response(),
    };
    let etag = format!("\"{}\"", crate::util::sha256_hex(&bytes));
    let arc = Arc::new(bytes.clone());
    st.avatar_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(
            login_id.to_string(),
            AvatarCache {
                bytes: arc,
                content_type: content_type.clone(),
                etag: etag.clone(),
                source_url: avatar_url,
                at: now,
            },
        );
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_str(&content_type)
                    .unwrap_or(HeaderValue::from_static("image/jpeg")),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=21600"),
            ),
            (
                header::ETAG,
                HeaderValue::from_str(&etag).unwrap_or(HeaderValue::from_static("\"0\"")),
            ),
        ],
        bytes,
    )
        .into_response()
}

pub(crate) async fn api_targets_validate(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let list: Vec<Value> = if let Some(arr) = body.get("targets").and_then(Value::as_array) {
        arr.clone()
    } else if let Some(t) = body.get("target") {
        vec![t.clone()]
    } else {
        return Err((StatusCode::BAD_REQUEST, "需要 target 或 targets".into()));
    };
    if list.is_empty() || list.len() > 20 {
        return Err((StatusCode::BAD_REQUEST, "targets 数量需为 1..=20".into()));
    }
    let mut results = Vec::new();
    for item in &list {
        results.push(crate::directory::validate_one_target(&st.app, item).await);
    }
    let ok_count = results
        .iter()
        .filter(|r| r.get("ok").and_then(Value::as_bool) == Some(true))
        .count();
    Ok(Json(
        json!({"ok": true, "all_ok": ok_count == results.len(), "ok_count": ok_count, "results": results}),
    ))
}
