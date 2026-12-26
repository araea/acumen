use super::*;

fn gallery_err(error: crate::gallery::GalleryError) -> (StatusCode, String) {
    match error {
        crate::gallery::GalleryError::Bad(m) => (StatusCode::BAD_REQUEST, m),
        crate::gallery::GalleryError::NotFound(m) => (StatusCode::NOT_FOUND, m),
        crate::gallery::GalleryError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
    }
}

fn social_err(error: crate::social::SocialError) -> (StatusCode, String) {
    match error {
        crate::social::SocialError::Bad(m) => (StatusCode::BAD_REQUEST, m),
        crate::social::SocialError::NotFound(m) => (StatusCode::NOT_FOUND, m),
        crate::social::SocialError::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m),
    }
}

pub(crate) async fn api_gallery_list(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let value = crate::gallery::list(&st.app.instance, &id)
        .await
        .map_err(gallery_err)?;
    Ok(Json(value))
}

pub(crate) async fn api_gallery_upload(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    if body.len() > 16 * 1024 * 1024 {
        return Err((StatusCode::BAD_REQUEST, "image exceeds 16 MB limit".into()));
    }
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let name = q.get("name").map(String::as_str);
    let value = crate::gallery::upload(&st.app.instance, &id, name, content_type, body.to_vec())
        .await
        .map_err(gallery_err)?;
    Ok(Json(value))
}

pub(crate) async fn api_gallery_asset(
    State(st): State<Arc<ConsoleState>>,
    Path((id, name)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return (StatusCode::UNAUTHORIZED, "unauthorized".to_string()).into_response();
    }
    let width = q.get("w").and_then(|v| v.parse::<u32>().ok());
    match crate::gallery::read_asset(&st.app.instance, &id, &name, width).await {
        Ok((bytes, mime)) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "private, max-age=86400"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        Err(error) => gallery_err(error).into_response(),
    }
}

pub(crate) async fn api_gallery_delete(
    State(st): State<Arc<ConsoleState>>,
    Path((id, name)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let value = crate::gallery::delete_asset(&st.app.instance, &id, &name)
        .await
        .map_err(gallery_err)?;
    Ok(Json(value))
}

pub(crate) async fn api_social_stickers(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::social::list_json(&st.app.instance)))
}

pub(crate) async fn api_social_sticker_add(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let name = q.get("name").map(String::as_str).unwrap_or("");
    let raw_label = q.get("label").map(String::as_str).unwrap_or("").trim();
    let label = if raw_label.is_empty() {
        let stem = name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .rsplit_once('.')
            .map_or("", |(s, _)| s)
            .trim();
        stem.to_string()
    } else {
        raw_label.to_string()
    };
    let meta = crate::social::ImportMeta {
        label,
        source: "console".into(),
        ..Default::default()
    };
    let (entry, duplicate) = crate::social::import_bytes(&st.app.instance, body.to_vec(), meta, 0)
        .await
        .map_err(social_err)?;
    Ok(Json(
        json!({"ok": true, "duplicate": duplicate, "sticker": entry.public()}),
    ))
}

pub(crate) async fn api_social_sticker_update(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<u32>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let label = body.get("label").and_then(Value::as_str).unwrap_or("");
    let entry = crate::social::update_label(&st.app.instance, id, label).map_err(social_err)?;
    Ok(Json(json!({"ok": true, "sticker": entry.public()})))
}

pub(crate) async fn api_social_sticker_delete(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<u32>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let value = crate::social::delete(&st.app.instance, id).map_err(social_err)?;
    Ok(Json(value))
}

pub(crate) async fn api_social_sticker_image(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<u32>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return (StatusCode::UNAUTHORIZED, "unauthorized".to_string()).into_response();
    }
    let width = q.get("w").and_then(|v| v.parse::<u32>().ok());
    match crate::social::read_image(&st.app.instance, id, width) {
        Ok((bytes, mime)) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, "private, max-age=86400"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        Err(error) => social_err(error).into_response(),
    }
}
