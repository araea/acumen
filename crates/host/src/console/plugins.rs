use super::*;

pub(crate) async fn api_plugin_enable(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let enabled = body.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    st.app
        .set_feature_enabled(&id, enabled)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "feature": id, "enabled": enabled})))
}

pub(crate) async fn api_plugin_batch(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let action = body
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let ids: Vec<String> = body
        .get("ids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "请选择至少一个插件".into()));
    }
    if ids.len() > 256 {
        return Err((StatusCode::BAD_REQUEST, "一次最多操作 256 个插件".into()));
    }
    match action.as_str() {
        "install" | "update" => {
            let accept_major = body
                .get("accept_major")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let report = crate::update::apply_many(&st.app, Some(&ids), accept_major, None, 0)
                .await
                .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
            let applied_ids: Vec<&str> = report
                .get("applied")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("id").and_then(Value::as_str))
                        .collect()
                })
                .unwrap_or_default();
            let skipped_ids: Vec<&str> = report
                .get("skipped")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("id").and_then(Value::as_str))
                        .collect()
                })
                .unwrap_or_default();
            let detail = json!({
                "action": "install", "requested": ids,
                "applied": applied_ids, "skipped": skipped_ids,
            });
            let _ = st.app.db.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    crate::db::SqlVal::Int(now_secs()),
                    crate::db::SqlVal::Text("console".into()),
                    crate::db::SqlVal::Text("plugins.batch_install".into()),
                    crate::db::SqlVal::Text(detail.to_string()),
                ],
            );
            Ok(Json(json!({
                "ok": true,
                "action": "install",
                "applied": report.get("applied").cloned().unwrap_or_else(|| json!([])),
                "skipped": report.get("skipped").cloned().unwrap_or_else(|| json!([])),
                "deferred": report.get("deferred").cloned().unwrap_or_else(|| json!([])),
            })))
        }
        "uninstall" => {
            let results = st.app.uninstall_packages(&ids).await;
            let mut list = Vec::with_capacity(results.len());
            let mut removed = 0usize;
            let mut failed = 0usize;
            for (id, result) in results {
                match result {
                    Ok(message) => {
                        removed += 1;
                        list.push(json!({"id": id, "ok": true, "message": message}));
                    }
                    Err(error) => {
                        failed += 1;
                        list.push(json!({"id": id, "ok": false, "error": error}));
                    }
                }
            }
            let detail = json!({
                "action": "uninstall", "requested": ids,
                "removed": removed, "failed": failed,
            });
            let _ = st.app.db.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    crate::db::SqlVal::Int(now_secs()),
                    crate::db::SqlVal::Text("console".into()),
                    crate::db::SqlVal::Text("plugins.batch_uninstall".into()),
                    crate::db::SqlVal::Text(detail.to_string()),
                ],
            );
            Ok(Json(json!({
                "ok": true,
                "action": "uninstall",
                "results": list,
                "removed": removed,
                "failed": failed,
            })))
        }
        other => Err((
            StatusCode::BAD_REQUEST,
            format!("未知批量操作：{other}（install|uninstall）"),
        )),
    }
}

pub(crate) async fn api_plugin_remove(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let msg = st
        .app
        .uninstall_package(&id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "message": msg})))
}

pub(crate) async fn api_plugin_rollback(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let outcome = st
        .app
        .rollback_feature(&id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "outcome": outcome})))
}

pub(crate) async fn api_plugin_lock(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let pinned = body.get("pinned").and_then(Value::as_bool).unwrap_or(true);
    st.app
        .pin_package(&id, pinned)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "pinned": pinned})))
}

pub(crate) fn panel_call_grant(
    app: &Arc<App>,
    package_id: &str,
    feature: &str,
    worker: &crate::runtime::Worker,
    topic: &str,
) -> String {
    let live = app
        .satori
        .connections()
        .into_iter()
        .find(|c| c.online)
        .map(|c| {
            (
                c.login_id,
                c.platform,
                c.adapter,
                c.self_id,
                c.session_id,
                c.session_epoch,
            )
        })
        .unwrap_or_else(|| {
            (
                String::new(),
                "console".into(),
                "console".into(),
                String::new(),
                String::new(),
                0,
            )
        });
    app.create_grant(crate::app::Grant {
        feature: feature.to_string(),
        package_id: package_id.to_string(),
        worker_id: worker.worker_id,
        generation: worker.generation,
        login_id: live.0,
        platform: live.1,
        adapter: live.2,
        self_id: live.3,
        channel_id: String::new(),
        group_id: None,
        actor: acumen_sdk::Actor {
            user_id: "console".into(),
            login_id: "console".into(),
            platform: "console".into(),
            ..Default::default()
        },
        event_id: format!("panel:{topic}"),
        topic: topic.to_string(),
        trigger_message_id: String::new(),
        allowed_targets: Vec::new(),
        created_at: now_secs() as u64,
        job_id: None,
        deadline_at_ms: 0,
        session_id: live.4,
        session_epoch: live.5,
    })
}

pub(crate) async fn panel_cors_options() -> Response {
    let mut r = StatusCode::NO_CONTENT.into_response();
    add_panel_cors(&mut r);
    r
}

pub(crate) fn add_panel_cors(r: &mut Response) {
    let h = r.headers_mut();
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type"),
    );
    h.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
}

pub(crate) fn with_panel_cors<T: IntoResponse>(res: Result<T, (StatusCode, String)>) -> Response {
    let mut r = match res {
        Ok(v) => v.into_response(),
        Err(e) => e.into_response(),
    };
    add_panel_cors(&mut r);
    r
}

pub(crate) async fn api_panel_get(
    State(st): State<Arc<ConsoleState>>,
    Path((id, panel)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    with_panel_cors(panel_get_inner(&st, &id, &panel, &headers, &q).await)
}

pub(crate) async fn panel_get_inner(
    st: &Arc<ConsoleState>,
    id: &str,
    panel: &str,
    headers: &HeaderMap,
    q: &HashMap<String, String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if !authorized(st, headers, q) {
        return Err(unauthorized());
    }
    let state = st
        .app
        .state
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let pkg = state
        .packages
        .get(id)
        .cloned()
        .or_else(|| state.package_for_feature(id).cloned())
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("package {id} is not installed"),
            )
        })?;
    let decl = pkg
        .manifest
        .panels
        .iter()
        .find(|p| p.id == panel)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("panel {panel} is not declared"),
            )
        })?;
    let feature = pkg
        .manifest
        .feature_ids()
        .into_iter()
        .next()
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "package has no feature".into()))?;
    let entry = st
        .app
        .index()
        .features
        .get(&feature)
        .cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, "feature not indexed".into()))?;
    if !entry.enabled {
        return Err((
            StatusCode::CONFLICT,
            format!(
                "「{}」尚未开启，请先启用插件后再进入工作台",
                pkg.manifest.display_name
            ),
        ));
    }
    let worker = st
        .app
        .supervisor
        .ensure(&st.app, &feature)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let token = panel_call_grant(&st.app, &pkg.id, &feature, &worker, "panel.view");
    let mut params = serde_json::Map::new();
    for (k, v) in q {
        if k != "t" {
            params.insert(k.clone(), json!(v));
        }
    }
    let result = worker
        .call(
            "panel_get",
            json!({"token": token, "panel": panel, "params": Value::Object(params)}),
            20_000,
        )
        .await;
    st.app.revoke_grant(&token);
    if decl.kind == "resource" {
        let data = result.unwrap_or_else(|_| json!({}));
        return Ok(Json(
            json!({"ok": true, "panel": decl, "data": data, "resource": decl.resource}),
        ));
    }
    match result {
        Ok(data) => Ok(Json(json!({"ok": true, "panel": decl, "data": data}))),
        Err(error) => Err((StatusCode::BAD_GATEWAY, error.to_string())),
    }
}

pub(crate) async fn api_panel_action(
    State(st): State<Arc<ConsoleState>>,
    Path((id, panel, action)): Path<(String, String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    with_panel_cors(panel_action_inner(&st, &id, &panel, &action, &headers, &q, body).await)
}

pub(crate) async fn panel_action_inner(
    st: &Arc<ConsoleState>,
    id: &str,
    panel: &str,
    action: &str,
    headers: &HeaderMap,
    q: &HashMap<String, String>,
    body: Value,
) -> Result<Json<Value>, (StatusCode, String)> {
    if !authorized(st, headers, q) {
        return Err(unauthorized());
    }
    let state = st
        .app
        .state
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let pkg = state
        .packages
        .get(id)
        .cloned()
        .or_else(|| state.package_for_feature(id).cloned())
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("package {id} is not installed"),
            )
        })?;
    let decl = pkg
        .manifest
        .panels
        .iter()
        .find(|p| p.id == panel)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("panel {panel} is not declared"),
            )
        })?;
    let act = decl
        .actions
        .iter()
        .find(|a| a.id == action)
        .cloned()
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("action {action} is not declared"),
            )
        })?;
    let confirm = body.get("confirm").and_then(Value::as_str).unwrap_or("");
    if !act.confirm.trim().is_empty() && confirm != act.confirm {
        return Err((
            StatusCode::CONFLICT,
            format!("confirmation text required: {}", act.confirm),
        ));
    }
    let feature = pkg
        .manifest
        .feature_ids()
        .into_iter()
        .next()
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "package has no feature".into()))?;
    let entry = st
        .app
        .index()
        .features
        .get(&feature)
        .cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, "feature not indexed".into()))?;
    if !entry.enabled {
        return Err((
            StatusCode::CONFLICT,
            format!(
                "「{}」尚未开启，请先启用插件后再操作",
                pkg.manifest.display_name
            ),
        ));
    }
    let worker = st
        .app
        .supervisor
        .ensure(&st.app, &feature)
        .await
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let token = panel_call_grant(
        &st.app,
        &pkg.id,
        &feature,
        &worker,
        &format!("panel.action:{panel}:{action}"),
    );
    let inner = body.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = worker
        .call(
            "panel_action",
            json!({"token": token, "panel": panel, "action": action, "params": inner}),
            90_000,
        )
        .await;
    st.app.revoke_grant(&token);
    match result {
        Ok(value) => {
            let detail = json!({"panel": panel, "action": action, "actor": "console", "dangerous": act.dangerous}).to_string();
            let _ = st.app.db.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    crate::db::SqlVal::Int(now_secs()),
                    crate::db::SqlVal::Text("console".into()),
                    crate::db::SqlVal::Text(format!("panel:{panel}:{action}")),
                    crate::db::SqlVal::Text(detail),
                ],
            );
            let action_ok = value.get("ok").and_then(Value::as_bool).unwrap_or(true);
            Ok(Json(
                json!({"ok": true, "action_ok": action_ok, "result": value}),
            ))
        }
        Err(error) => Err((StatusCode::BAD_REQUEST, error.to_string())),
    }
}

pub(crate) async fn api_panel_page(
    State(st): State<Arc<ConsoleState>>,
    Path((id, panel)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut resp = panel_page_inner(&st, &id, &panel, &headers, &q);
    add_panel_cors(&mut resp);
    resp
}

pub(crate) fn panel_page_inner(
    st: &Arc<ConsoleState>,
    id: &str,
    panel: &str,
    headers: &HeaderMap,
    q: &HashMap<String, String>,
) -> Response {
    if !authorized(st, headers, q) {
        return unauthorized().into_response();
    }
    let state = st
        .app
        .state
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let Some(pkg) = state
        .packages
        .get(id)
        .cloned()
        .or_else(|| state.package_for_feature(id).cloned())
    else {
        return (StatusCode::NOT_FOUND, "package not installed").into_response();
    };
    let Some(decl) = pkg.manifest.panels.iter().find(|p| p.id == panel).cloned() else {
        return (StatusCode::NOT_FOUND, "panel not declared").into_response();
    };
    let feature = pkg.manifest.feature_ids().into_iter().next();
    let index = st.app.index();
    let enabled = feature
        .as_deref()
        .and_then(|name| index.features.get(name))
        .is_some_and(|entry| entry.enabled);
    drop(index);
    if !enabled {
        let title = pkg
            .manifest
            .display_name
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let html = format!(
            "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>插件尚未开启 · {title}</title><style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#f3f1ec;color:#1b1d1f;font-family:system-ui,'Noto Sans CJK SC',sans-serif;padding:24px;box-sizing:border-box}}main{{max-width:420px;background:#fbfaf7;border:1px solid #dcd8cf;border-radius:22px;padding:22px;box-shadow:0 14px 32px -26px rgba(24,26,28,.32)}}b{{display:block;font-size:18px;margin-bottom:8px}}p{{margin:0;color:#4d5156;font-size:14px;line-height:1.6}}@media(prefers-color-scheme:dark){{body{{background:#121314;color:#e4e2dd}}main{{background:#1b1c1d;border-color:#343739}}p{{color:#c4c1ba}}}}</style><main><b>「{title}」尚未开启</b><p>这个工作台依赖插件运行。请先在控制台的插件详情里开启插件，然后再进入工作台。</p></main></html>"
        );
        return (
            StatusCode::CONFLICT,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()),
                (header::CACHE_CONTROL, "no-store".to_string()),
            ],
            html,
        )
            .into_response();
    }
    let Some(resource) = decl.resource else {
        return (StatusCode::NOT_FOUND, "panel has no resource page").into_response();
    };
    let Some(decl_file) = pkg.manifest.files.iter().find(|f| f.path == resource) else {
        return (StatusCode::NOT_FOUND, "resource missing from manifest").into_response();
    };
    let path = st
        .app
        .instance
        .packages_dir()
        .join(&pkg.id)
        .join(&pkg.version)
        .join(&resource);
    let Ok(bytes) = std::fs::read(&path) else {
        return (StatusCode::NOT_FOUND, "resource missing on disk").into_response();
    };
    if bytes.len() as u64 != decl_file.size || crate::util::sha256_hex(&bytes) != decl_file.sha256 {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "panel resource digest mismatch",
        )
            .into_response();
    }
    // 沙箱 iframe 是 opaque origin（Origin: null，connect-src 'self' 不匹配），需要明确放开控制台本机源并注入带 token 的 fetch 封装
    let host_hdr = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("127.0.0.1");
    let host_esc = host_hdr.replace(['"', '<'], "");
    let tok_esc = st.token.replace('\\', "\\\\").replace('"', "\\\"");
    let bridge = format!(
        "<script>(function(){{var T=\"{tok_esc}\";var B=\"http://{host_esc}\";var of=window.fetch;window.fetch=function(u,o){{try{{var s=String(u);if(s.charAt(0)==='/'){{s=B+s;}}if(s.indexOf(B)===0){{o=Object.assign({{}},o||{{}});var hh=new Headers(o.headers||{{}});if(!hh.has('Authorization'))hh.set('Authorization','Bearer '+T);o.headers=hh;if(s.indexOf('/api/')>=0){{s+=(s.indexOf('?')>=0?'&':'?')+'t='+encodeURIComponent(T);}}}}return of(s,o);}}catch(e){{return of(u,o);}}}};}})();</script>"
    );
    let raw_html = String::from_utf8_lossy(&bytes).to_string();
    let lower = raw_html.to_ascii_lowercase();
    let html = if let Some(hp) = lower.find("<head>") {
        let at = hp + 6;
        format!("{}{}{}", &raw_html[..at], bridge, &raw_html[at..])
    } else if let Some(hp) = lower.find("<html") {
        if let Some(gt) = lower[hp..].find('>') {
            let at = hp + gt + 1;
            format!("{}{}{}", &raw_html[..at], bridge, &raw_html[at..])
        } else {
            format!("{bridge}{raw_html}")
        }
    } else {
        format!("{bridge}{raw_html}")
    };
    let csp = format!(
        "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data: https: http://{host_esc}; connect-src 'self' http://{host_esc}; base-uri 'none'; form-action 'none'"
    );
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::CONTENT_SECURITY_POLICY, csp),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        html,
    )
        .into_response()
}
