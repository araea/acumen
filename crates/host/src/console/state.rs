use super::*;

pub(crate) async fn api_state(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Response, (StatusCode, String)> {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let app = &st.app;
    // 注意：std RwLock 的读锁不可在持有时再次读取同一把锁（有写者排队时会与写者互等死锁）。
    // 这里只在构建插件列表期间短暂持有 config/state 读锁，随后立刻释放，再调用会重新读取
    // config 的 catalog/receipts/jobs 等；所需配置字段先按需克隆。
    let cache_key = (
        app.index().generation,
        app.state_revision(),
        *app.config_sig.lock().unwrap_or_else(|e| e.into_inner()),
    );
    let cached = {
        let guard = st.plugins_cache.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .filter(|(generation, revision, sig, _)| {
                *generation == cache_key.0 && *revision == cache_key.1 && *sig == cache_key.2
            })
            .map(|(_, _, _, value)| value.clone())
    };
    let snapshot = if let Some(value) = cached {
        value
    } else {
        let built = {
            let cfg = app.config.read().unwrap_or_else(|e| e.into_inner());
            let state = app.state.read().unwrap_or_else(|e| e.into_inner());
            let index = app.index();
            let mut plugins = Vec::new();
            for pkg in state.packages.values() {
                let features: Vec<Value> = pkg
                    .manifest
                    .feature_ids()
                    .iter()
                    .map(|feature| {
                        let entry = index.features.get(feature);
                        let config_redacted = entry
                            .map(|e| acumen_proto::redact_value(&pkg.manifest.config, &e.config))
                            .unwrap_or_else(|| json!({}));
                        let errors = entry.map(|e| e.config_errors.clone()).unwrap_or_default();
                        let warnings = entry
                            .map(|e| e.config_warnings.clone())
                            .unwrap_or_default();
                        let status = app.supervisor.status_for(feature);
                        json!({
                            "id": feature,
                            "enabled": cfg.plugin_enabled(feature),
                            "running": status.get("running").and_then(Value::as_bool).unwrap_or(false),
                            "pid": status.get("pid"),
                            "config": config_redacted,
                            "config_errors": errors,
                            "config_warnings": warnings,
                        })
                    })
                    .collect();
                plugins.push(json!({
                    "id": pkg.id,
                    "version": pkg.version,
                    "version_epoch": pkg.version_epoch,
                    "display_name": pkg.manifest.display_name,
                    "summary": pkg.manifest.summary,
                    "tagline": pkg.manifest.tagline,
                    "section": pkg.manifest.section,
                    "rank": pkg.manifest.rank,
                    "keywords": pkg.manifest.keywords,
                    "help_text": pkg.manifest.help_text,
                    "commands": pkg.manifest.commands,
                    "permissions": pkg.manifest.permissions,
                    "requires": pkg.manifest.requires,
                    "panels": pkg.manifest.panels,
                    "features": features,
                    "config_schema": pkg.manifest.config,
                    "pinned": pkg.pinned,
                    "previous_versions": pkg.previous_versions,
                    "source": pkg.source,
                    "size": pkg.file_size,
                    "installed_at": pkg.installed_at,
                }));
            }
            json!({
                "plugins": plugins,
                "prefixes": cfg.command_prefix.clone(),
                "satori_accounts": cfg.bots.iter().filter(|b| b.protocol == "satori").count(),
                "console_port": cfg.console.port,
                "dev_assets": cfg.console.dev_assets.clone(),
                "update": cfg.update.clone(),
            })
        };
        *st.plugins_cache.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((cache_key.0, cache_key.1, cache_key.2, built.clone()));
        built
    };
    let plugins = snapshot
        .get("plugins")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let prefixes = snapshot
        .get("prefixes")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let satori_accounts = snapshot.get("satori_accounts").cloned().unwrap_or(json!(0));
    let console_port = snapshot.get("console_port").cloned().unwrap_or(json!(0));
    let dev_assets: Option<String> = snapshot
        .get("dev_assets")
        .and_then(Value::as_str)
        .map(str::to_string);
    let update_cfg = snapshot.get("update").cloned().unwrap_or(Value::Null);
    let catalog = match crate::update::catalog(app) {
        Ok(items) => json!(items),
        Err(_error) => json!([]),
    };
    let satori = app.satori.snapshot();
    let workers = app.supervisor.snapshot();
    let dispatch = app.metrics.snapshot();
    let routing = app.index().summary();
    let errors = app.supervisor.errors();
    let logs = tail_logs(app, &st.log_tail_cache, 60);
    let task_counts = app
        .db
        .query(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN active = 1 THEN 1 ELSE 0 END), 0) FROM tasks",
            &[],
        )
        .ok()
        .and_then(|r| r.first().cloned())
        .unwrap_or_default();
    let task_total = task_counts.first().map(|v| v.as_i64()).unwrap_or(0);
    let task_active = task_counts.get(1).map(|v| v.as_i64()).unwrap_or(0);
    let unresolved = crate::receipts::unresolved_count(app);
    let (failed, failed_dismissed) = crate::receipts::failed_counts(app);
    let console_version = {
        let v = crate::coreupdate::console_version(&app.instance);
        if v == "未安装" && dev_assets.as_deref().is_some_and(|d| !d.trim().is_empty()) {
            "开发资源".to_string()
        } else {
            v
        }
    };
    let mut payload = json!({
        "receipts_summary": {"unresolved": unresolved, "failed": failed, "failed_dismissed": failed_dismissed},
        "tasks_summary": {"total": task_total, "active": task_active},
        "jobs": crate::jobs::summary(app),
        "matcher_waiting": app.matcher.waiting_count(),
        "ok": true,
        "host": {
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "started_at": app.started_at,
            "uptime_seconds": (now_secs() as u64).saturating_sub(app.started_at),
            "host_sha256": app.host_sha256,
            "instance_root": app.instance.root,
            "instance_id": app.instance.instance_id(),
            "dev": app.instance.dev,
            "prefixes": prefixes,
            "satori_accounts": satori_accounts,
            "console_port": console_port,
        },
        "plugins": plugins,
        "catalog": catalog,
        "satori": satori,
        "workers": workers,
        "budget": {
            "max_workers": app.max_workers,
            "idle_ttl_ms": app.idle_ttl_ms,
            "live_workers": app.supervisor.live_count(),
            "observe_pending": app.observer.pending_total(),
            "observe_timeout_ms": app.observer.timeout_ms,
        },
        "routing": routing,
        "dispatch": dispatch,
        "worker_errors": errors,
        "update": update_cfg,
        "update_remote": crate::coreupdate::read_remote(&app.instance),
        "update_status": crate::coreupdate::read_status(&app.instance),
        "console_version": console_version,
        "core_update": crate::coreupdate::read_pending(&app.instance).map(|p| serde_json::to_value(p).unwrap_or(Value::Null)).unwrap_or(Value::Null),
        "core_rollback_available": crate::coreupdate::rollback_available(&app.instance),
        "doctor": cached_doctor(&st),
        "power": {
            "restart_configured": std::env::var("ACUMEN_POWER_RESTART_CMD").ok().is_some_and(|v| !v.trim().is_empty()),
            "stop_configured": std::env::var("ACUMEN_POWER_STOP_CMD").ok().is_some_and(|v| !v.trim().is_empty()),
        },
        "logs": logs,
    });
    // uptime_seconds 每秒变化：用固定占位值计算 ETag，200 时直接在序列化字节里替换，避免重复整树序列化。
    let real_uptime = payload["host"]["uptime_seconds"].as_u64().unwrap_or(0);
    payload["host"]["uptime_seconds"] = json!(0);
    let masked = serde_json::to_vec(&payload)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let etag = state_etag(&masked);
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|raw| {
            raw.split(',').any(|part| {
                let t = part.trim();
                t == etag || t.strip_prefix("W/").map(|w| w.trim()) == Some(etag.as_str())
            })
        })
        .unwrap_or(false);
    let mut builder = Response::builder()
        .header(header::ETAG, etag.as_str())
        .header(header::CACHE_CONTROL, "no-store");
    if not_modified {
        return builder
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()));
    }
    let marker = b"\"uptime_seconds\":0";
    let replacement = format!("\"uptime_seconds\":{real_uptime}");
    let bytes = match masked.windows(marker.len()).position(|w| w == marker) {
        Some(pos) => {
            let mut out = Vec::with_capacity(masked.len() + replacement.len());
            out.extend_from_slice(&masked[..pos]);
            out.extend_from_slice(replacement.as_bytes());
            out.extend_from_slice(&masked[pos + marker.len()..]);
            out
        }
        None => masked,
    };
    builder = builder
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json");
    let (body, encoded) = gzip_if_accepted(&headers, bytes);
    let len = body.len();
    builder = builder
        .header(header::CONTENT_LENGTH, len)
        .header(header::VARY, "Accept-Encoding");
    if encoded {
        builder = builder.header(header::CONTENT_ENCODING, "gzip");
    }
    builder
        .body(Body::from(body))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

pub(crate) async fn api_power(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let action = body.get("action").and_then(Value::as_str).unwrap_or("");
    let confirm = body.get("confirm").and_then(Value::as_str).unwrap_or("");
    let (env_key, expected, audit_action) = match action {
        "restart" => ("ACUMEN_POWER_RESTART_CMD", "重启知微", "power.restart"),
        "stop" => ("ACUMEN_POWER_STOP_CMD", "停止知微", "power.stop"),
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                "action 必须是 restart 或 stop".into(),
            ));
        }
    };
    if confirm.trim() != expected {
        return Err((
            StatusCode::CONFLICT,
            format!("confirmation text required: {expected}"),
        ));
    }
    let command = std::env::var(env_key).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        .ok_or_else(|| (StatusCode::CONFLICT, format!("未配置外部启停命令（{env_key}）；请使用 acumen restart / acumen stop，或在服务环境变量里设置后重启服务")))?;
    let now = now_secs();
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text(audit_action.into()),
            crate::db::SqlVal::Text(json!({"action": action}).to_string()),
        ],
    );
    let mut proc = std::process::Command::new("sh");
    proc.arg("-c").arg(format!("sleep 1; {command}"));
    proc.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    proc.spawn().map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("spawn power command: {e}"),
        )
    })?;
    Ok(Json(
        json!({"ok": true, "action": action, "scheduled": true}),
    ))
}

pub(crate) async fn api_doctor(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(json!({
        "ok": true,
        "report": crate::doctor::report(&st.app.instance),
        "workers": st.app.supervisor.snapshot(),
        "worker_errors": st.app.supervisor.errors(),
        "satori": st.app.satori.snapshot(),
    })))
}
