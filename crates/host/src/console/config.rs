use super::*;

pub(crate) async fn api_settings(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::configapi::settings_view(&st.app)))
}

pub(crate) async fn api_settings_post(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let result = crate::configapi::apply_settings(&st.app, &body, "update")
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(result))
}

pub(crate) async fn api_theme(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    match std::fs::read_to_string(theme_file(&st)) {
        Ok(text) => Ok(Json(
            serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
        )),
        Err(_) => Ok(Json(Value::Null)),
    }
}

pub(crate) async fn api_theme_post(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let seed = body
        .get("seed")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let valid_seed = seed.len() == 7
        && seed.starts_with('#')
        && seed[1..].chars().all(|c| c.is_ascii_hexdigit());
    let variant = body.get("variant").and_then(Value::as_str).unwrap_or("");
    let paper = body.get("paper").and_then(Value::as_str).unwrap_or("white");
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or("");
    let contrast = body.get("contrast").and_then(Value::as_str).unwrap_or("");
    if !valid_seed
        || ![
            "fidelity",
            "tonal",
            "vibrant",
            "expressive",
            "neutral",
            "monochrome",
        ]
        .contains(&variant)
        || !["white", "cream", "fog"].contains(&paper)
        || !["system", "light", "dark"].contains(&mode)
        || !["system", "standard", "medium", "high"].contains(&contrast)
    {
        return Err((StatusCode::BAD_REQUEST, "invalid theme preference".into()));
    }
    let prefs = json!({"seed": seed, "variant": variant, "paper": paper, "mode": mode, "contrast": contrast});
    crate::util::atomic_write(
        &theme_file(&st),
        serde_json::to_string(&prefs)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .as_bytes(),
        0o600,
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(json!({"ok": true, "theme": prefs})))
}

pub(crate) async fn api_config_backups(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(
        json!({"ok": true, "backups": crate::configapi::list_backups(&st.app.instance)}),
    ))
}

pub(crate) async fn api_config_backup_create(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("manual");
    let name = crate::configapi::backup_config(&st.app.instance, reason)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("config:backup".into()),
            crate::db::SqlVal::Text(json!({"id": name, "reason": reason}).to_string()),
        ],
    );
    Ok(Json(
        json!({"ok": true, "backup": name, "backups": crate::configapi::list_backups(&st.app.instance)}),
    ))
}

pub(crate) async fn api_config_backup_detail(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let detail = crate::configapi::backup_detail(&st.app.instance, &id)
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    Ok(Json(detail))
}

pub(crate) async fn api_config_backup_restore(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let result = crate::configapi::restore_backup(&st.app, &id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(result))
}

pub(crate) async fn api_cache_clear(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    *st.doctor_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("cache:clear".into()),
            crate::db::SqlVal::Text("diagnostic cache cleared".into()),
        ],
    );
    Ok(Json(
        json!({"ok": true, "cleared": ["doctor_cache"], "message": "已清理诊断缓存"}),
    ))
}

pub(crate) async fn api_plugin_config(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let config = body.get("config").cloned().unwrap_or(body.clone());
    let replace_keys: Vec<String> = body
        .get("replace_keys")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let remove_keys: Vec<String> = body
        .get("remove_keys")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut report = st
        .app
        .update_plugin_config_mode(&id, config, &replace_keys, &remove_keys)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    report.config = report.redacted.clone();
    if report.ok {
        let detail = json!({"feature": id, "changed": report.changed_fields}).to_string();
        let _ = st.app.db.execute(
            "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
            &[
                crate::db::SqlVal::Int(now_secs()),
                crate::db::SqlVal::Text("console".into()),
                crate::db::SqlVal::Text("config:update".into()),
                crate::db::SqlVal::Text(detail),
            ],
        );
    }
    Ok(Json(json!({"ok": report.ok, "report": report})))
}

pub(crate) async fn api_install(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    if body.len() > 64 * 1024 * 1024 {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "package exceeds 64 MiB".into(),
        ));
    }
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    let (bytes, allow_downgrade) = if is_json {
        let value: Value =
            serde_json::from_slice(&body).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let file = value
            .get("file")
            .and_then(Value::as_str)
            .ok_or_else(|| (StatusCode::BAD_REQUEST, "file path required".to_string()))?;
        let bytes = std::fs::read(file)
            .map_err(|e| (StatusCode::BAD_REQUEST, format!("read {file}: {e}")))?;
        (
            bytes,
            value
                .get("allow_downgrade")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        )
    } else {
        (
            body.to_vec(),
            q.get("allow_downgrade")
                .is_some_and(|v| v == "1" || v == "true"),
        )
    };
    let outcome = st
        .app
        .install_package(&bytes, "console", allow_downgrade)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "outcome": outcome})))
}

pub(crate) async fn api_update_check(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let report = crate::update::refresh(&st.app)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "report": report})))
}

pub(crate) async fn api_update_apply(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let id = body.get("id").and_then(Value::as_str);
    let accept_major = body
        .get("accept_major")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let report = crate::update::apply(&st.app, id, accept_major)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "report": report})))
}

pub(crate) async fn api_update_console(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let report = crate::coreupdate::apply_console(&st.app)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let updated = report
        .get("updated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if updated {
        st.app
            .log_line("console assets hot update applied from console");
    }
    Ok(Json(json!({"ok": true, "report": report})))
}

pub(crate) async fn api_update_core(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let report = crate::coreupdate::apply_core(&st.app)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("update:core".into()),
            crate::db::SqlVal::Text(report.to_string()),
        ],
    );
    Ok(Json(json!({"ok": true, "report": report})))
}

pub(crate) async fn api_update_core_rollback(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let report =
        crate::coreupdate::rollback_core(&st.app).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("update:core_rollback".into()),
            crate::db::SqlVal::Text(report.to_string()),
        ],
    );
    Ok(Json(json!({"ok": true, "report": report})))
}

pub(crate) async fn api_update_settings(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let result = crate::configapi::apply_settings(&st.app, &body, "update")
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(result))
}

pub(crate) async fn api_help(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Response, (StatusCode, String)> {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let include_disabled = q.get("all").is_some_and(|v| v == "1" || v == "true");
    let index = st.app.index();
    let cfg = st
        .app
        .config
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let mut sections = Vec::new();
    let mut command_count = 0usize;
    for (fid, feature) in &index.features {
        let enabled = feature.enabled;
        if !enabled && !include_disabled {
            continue;
        }
        let cmds = &feature.manifest.commands;
        if cmds.is_empty() && feature.manifest.help_text.trim().is_empty() {
            continue;
        }
        command_count += cmds.len();
        sections.push(json!({
            "id": fid,
            "display_name": feature.manifest.display_name,
            "summary": feature.manifest.summary,
            "section": feature.manifest.section,
            "tagline": feature.manifest.tagline,
            "rank": feature.manifest.rank,
            "enabled": enabled,
            "help_text": feature.manifest.help_text,
            "commands": cmds,
            "keywords": feature.manifest.keywords,
        }));
    }
    sections.sort_by(|a, b| {
        let sa = a["section"].as_str().unwrap_or("");
        let sb = b["section"].as_str().unwrap_or("");
        let ra = a["rank"].as_i64().unwrap_or(999);
        let rb = b["rank"].as_i64().unwrap_or(999);
        sa.cmp(sb).then(ra.cmp(&rb)).then(
            a["display_name"]
                .as_str()
                .unwrap_or("")
                .cmp(b["display_name"].as_str().unwrap_or("")),
        )
    });
    Ok(json_gzip_response(
        &headers,
        &json!({"ok": true, "prefixes": cfg.command_prefix, "titles": cfg.command_prefix, "features": sections, "command_count": command_count}),
        "no-store",
    ))
}

pub(crate) async fn api_plugin_config_sync_field(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let key = body
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "缺少要同步的配置字段".to_string()))?
        .to_string();
    let requested_feature = body
        .get("feature")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let state = st
        .app
        .state
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let pkg = state
        .packages
        .get(&id)
        .cloned()
        .or_else(|| state.package_for_feature(&id).cloned())
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("插件 {id} 尚未安装")))?;
    let features = pkg.manifest.feature_ids();
    let feature = match requested_feature {
        Some(f) if features.iter().any(|x| x == &f) => f,
        Some(f) => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("插件 {} 不包含功能 {f}", pkg.manifest.display_name),
            ));
        }
        None if features.len() == 1 => features[0].clone(),
        None => {
            return Err((
                StatusCode::BAD_REQUEST,
                "缺少 feature，无法确定要同步到哪个功能".to_string(),
            ));
        }
    };
    let field = pkg
        .manifest
        .config
        .iter()
        .find(|f| f.key == key)
        .cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("配置项 {key} 不存在")))?;
    if field.sync_from.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "这个配置项没有声明可同步的来源".to_string(),
        ));
    }
    if !(field.kind == "secret" || acumen_proto::secret_like_key(&key)) {
        return Err((
            StatusCode::BAD_REQUEST,
            "只有密钥类配置项支持从其他插件同步".to_string(),
        ));
    }
    let (source_feature, source_key) = field
        .sync_from
        .split_once('.')
        .or_else(|| field.sync_from.split_once(':'))
        .map(|(a, b)| (a.trim(), b.trim()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .ok_or_else(|| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "同步来源格式无效".to_string(),
            )
        })?;
    let source_pkg = state
        .packages
        .get(source_feature)
        .cloned()
        .or_else(|| state.package_for_feature(source_feature).cloned())
        .ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                format!("同步来源插件 {source_feature} 尚未安装"),
            )
        })?;
    let source_field = source_pkg
        .manifest
        .config
        .iter()
        .find(|f| f.key == source_key)
        .ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                format!("同步来源配置项 {source_feature}.{source_key} 不存在"),
            )
        })?;
    if !(source_field.kind == "secret" || acumen_proto::secret_like_key(source_key)) {
        return Err((
            StatusCode::BAD_REQUEST,
            "只能从密钥类配置项同步".to_string(),
        ));
    }
    let source_label = source_pkg.manifest.display_name.clone();
    let source_field_label = if source_field.label.trim().is_empty() {
        source_key.to_string()
    } else {
        source_field.label.clone()
    };
    let cfg_path = st.app.instance.config_path();
    let (source_value, current_value) = {
        let cfg = crate::config::HostConfig::load(&cfg_path)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let read = |feature_id: &str, field_key: &str| -> String {
            let table = cfg.plugin_table(feature_id);
            let json = crate::index::toml_to_json(&toml::Value::Table(table));
            json.get(field_key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string()
        };
        (read(source_feature, source_key), read(&feature, &key))
    };
    if source_value.is_empty() || source_value == "********" {
        return Err((
            StatusCode::CONFLICT,
            format!(
                "「{source_label}」里还没有配置「{source_field_label}」，请先到该插件里填写并保存"
            ),
        ));
    }
    if current_value == source_value {
        return Ok(Json(json!({
            "ok": true,
            "synced": true,
            "changed": false,
            "feature": feature,
            "key": key,
            "sync_from": format!("{source_feature}.{source_key}"),
            "message": format!("当前「{}」已与「{source_label}」一致，无需更改", field.label),
        })));
    }
    let mut report = st
        .app
        .update_plugin_config_mode(&feature, json!({ key.clone(): source_value }), &[], &[])
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    if !report.ok {
        let detail = report
            .errors
            .first()
            .map(|e| format!("{}：{}", e.key, e.message))
            .unwrap_or_else(|| "配置校验未通过".to_string());
        return Err((StatusCode::BAD_REQUEST, format!("同步失败：{detail}")));
    }
    report.config = report.redacted.clone();
    let detail = json!({
        "feature": feature,
        "field": key,
        "sync_from": format!("{source_feature}.{source_key}")
    })
    .to_string();
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("config:sync".into()),
            crate::db::SqlVal::Text(detail),
        ],
    );
    Ok(Json(json!({
        "ok": true,
        "synced": true,
        "changed": true,
        "feature": feature,
        "key": key,
        "sync_from": format!("{source_feature}.{source_key}"),
        "message": format!("已从「{source_label}」同步「{}」并保存", field.label),
        "report": report,
    })))
}

pub(crate) async fn api_plugin_config_reset(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let keys: Vec<String> = body
        .get("keys")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if keys.is_empty() || keys.len() > 64 {
        return Err((StatusCode::BAD_REQUEST, "keys 需为 1..=64 个字段名".into()));
    }
    let mut report = st
        .app
        .update_plugin_config_mode(&id, json!({}), &[], &keys)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    report.config = report.redacted.clone();
    if report.ok {
        let detail = json!({"feature": id, "reset_keys": keys}).to_string();
        let _ = st.app.db.execute(
            "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
            &[
                crate::db::SqlVal::Int(now_secs()),
                crate::db::SqlVal::Text("console".into()),
                crate::db::SqlVal::Text("config:reset".into()),
                crate::db::SqlVal::Text(detail),
            ],
        );
    }
    Ok(Json(json!({"ok": report.ok, "report": report})))
}
