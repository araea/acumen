use crate::app::App;
use crate::config::HostConfig;
use crate::instance::Instance;
use crate::util::{atomic_write, now_secs, random_hex};
use acumen_proto::canonical_json;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

const FALLBACK_HTML: &str = "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>知微 2.0</title><style>body{font-family:system-ui;background:#f7f2fa;color:#1d1b20;padding:24px}code{background:#e8def8;padding:2px 6px;border-radius:6px}</style><h1>知微 2.0 救援页</h1><p>控制台资源未安装或验签失败，核心宿主仍在运行。</p><p>把已验签的 console 资源包放进实例 resources/console，或用 <code>--dev-assets</code> 预览。</p>";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AssetEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AssetBundle {
    pub version: String,
    pub files: Vec<AssetEntry>,
    pub key_id: String,
    pub signature: String,
}

pub struct Assets {
    dev_dir: Option<PathBuf>,
    cache: RwLock<HashMap<String, Arc<Vec<u8>>>>,
    signed: Option<Instance>,
    bundle_sig: std::sync::Mutex<(u64, u64)>,
}

impl Assets {
    pub fn load(instance: &Instance, cfg: &crate::config::ConsoleConfig) -> Self {
        if let Some(dir) = cfg.dev_assets.as_deref().map(PathBuf::from) {
            if dir.is_dir() {
                return Self { dev_dir: Some(dir), cache: RwLock::new(HashMap::new()), signed: None, bundle_sig: std::sync::Mutex::new((0, 0)) };
            }
        }
        let cache = Self::load_signed(instance).unwrap_or_default();
        let bundle_path = instance.resources_dir().join("console/bundle.json");
        let sig = crate::app::file_sig(&bundle_path);
        Self { dev_dir: None, cache: RwLock::new(cache), signed: Some(instance.clone()), bundle_sig: std::sync::Mutex::new(sig) }
    }

    fn load_signed(instance: &Instance) -> Option<HashMap<String, Arc<Vec<u8>>>> {
        let trust = crate::trust::load_trust(instance).ok()?;
        let dir = instance.resources_dir().join("console");
        let text = std::fs::read_to_string(dir.join("bundle.json")).ok()?;
        let bundle: AssetBundle = serde_json::from_str(&text).ok()?;
        let publisher = trust.publishers.values().find(|p| crate::crypto::key_id(&p.public) == bundle.key_id)?;
        let payload = format!("acumen2-console-v1\n{}", canonical_json(&json!({"version": bundle.version, "files": bundle.files})));
        crate::crypto::verify_bytes(&publisher.public, payload.as_bytes(), &bundle.signature).ok()?;
        let mut cache = HashMap::new();
        for entry in &bundle.files {
            if !acumen_proto::safe_relative_path(&entry.path) { return None; }
            let bytes = std::fs::read(dir.join(&entry.path)).ok()?;
            if bytes.len() as u64 != entry.size || crate::util::sha256_hex(&bytes) != entry.sha256 { return None; }
            cache.insert(entry.path.clone(), Arc::new(bytes));
        }
        Some(cache)
    }

    pub fn get(&self, path: &str) -> Option<Arc<Vec<u8>>> {
        let path = if path.is_empty() { "index.html" } else { path };
        if !acumen_proto::safe_relative_path(path) { return None; }
        if let Some(dir) = &self.dev_dir {
            let bytes = std::fs::read(dir.join(path)).ok()?;
            return Some(Arc::new(bytes));
        }
        if let Some(instance) = &self.signed {
            let sig = crate::app::file_sig(&instance.resources_dir().join("console/bundle.json"));
            let changed = { *self.bundle_sig.lock().unwrap() != sig };
            if changed {
                *self.bundle_sig.lock().unwrap() = sig;
                if let Some(new_cache) = Self::load_signed(instance) {
                    *self.cache.write().unwrap() = new_cache;
                }
            }
        }
        self.cache.read().unwrap().get(path).cloned()
    }
}

pub struct ConsoleState {
    pub app: Arc<App>,
    pub token: String,
    pub assets: Assets,
    pub doctor_cache: std::sync::Mutex<Option<(u64, i64, Value)>>,
}

pub struct ConsoleHandle {
    pub port: u16,
    pub token: String,
    pub task: tokio::task::JoinHandle<()>,
}

pub async fn start(app: Arc<App>) -> Result<Option<ConsoleHandle>, String> {
    let cfg = app.config.read().unwrap().console.clone();
    if !cfg.enabled {
        return Ok(None);
    }
    let bind = if cfg.bind == "localhost" || cfg.bind.is_empty() { "127.0.0.1".to_string() } else { cfg.bind.clone() };
    if !(bind.starts_with("127.") || bind == "::1" || bind == "[::1]") {
        return Err(format!("console 只允许绑定回环地址，拒绝 {bind}"));
    }
    let token_path = app.instance.state_dir().join("console-token");
    let token = if !cfg.token.trim().is_empty() {
        cfg.token.trim().to_string()
    } else if let Ok(existing) = std::fs::read_to_string(&token_path) {
        let existing = existing.trim().to_string();
        if existing.len() >= 16 { existing } else { let t = random_hex(16); let _ = atomic_write(&token_path, t.as_bytes(), 0o600); t }
    } else {
        let t = random_hex(16);
        atomic_write(&token_path, t.as_bytes(), 0o600).map_err(|e| e.to_string())?;
        t
    };
    let assets = Assets::load(&app.instance, &cfg);
    let state = Arc::new(ConsoleState { app: app.clone(), token: token.clone(), assets, doctor_cache: std::sync::Mutex::new(None) });
    let router = Router::new()
        .route("/", get(root_asset))
        .route("/api/state", get(api_state))
        .route("/api/settings", get(api_settings).post(api_settings_post))
        .route("/api/config/backups", get(api_config_backups).post(api_config_backup_create))
        .route("/api/config/backups/{id}", get(api_config_backup_detail))
        .route("/api/config/backups/{id}/restore", post(api_config_backup_restore))
        .route("/api/migrate", get(api_migrate))
        .route("/api/migrate/verify", post(api_migrate_verify))
        .route("/api/cache/clear", post(api_cache_clear))
        .route("/api/plugins/{id}/config", post(api_plugin_config))
        .route("/api/plugins/{id}/gallery", get(api_gallery_list))
        .route("/api/plugins/{id}/asset", post(api_gallery_upload))
        .route("/api/plugins/{id}/asset/{name}", get(api_gallery_asset).delete(api_gallery_delete))
        .route("/api/plugins/{id}/enable", post(api_plugin_enable))
        .route("/api/plugins/{id}/remove", post(api_plugin_remove))
        .route("/api/plugins/{id}/rollback", post(api_plugin_rollback))
        .route("/api/plugins/{id}/lock", post(api_plugin_lock))
        .route("/api/plugins/{id}/panel/{panel}", get(api_panel_get))
        .route("/api/plugins/{id}/panel/{panel}/action/{action}", post(api_panel_action))
        .route("/api/plugins/{id}/panel/{panel}/page", get(api_panel_page))
        .route("/api/receipts", get(api_receipts))
        .route("/api/receipts/{id}/reconcile", post(api_receipt_reconcile))
        .route("/api/receipts/{id}/retry", post(api_receipt_retry))
        .route("/api/receipts/{id}/dismiss", post(api_receipt_dismiss))
        .route("/api/receipts/dismiss-failed", post(api_receipt_dismiss_all))
        .route("/api/reconcile", post(api_reconcile_all))
        .route("/api/tasks", get(api_tasks))
        .route("/api/tasks/{id}/run", post(api_task_run))
        .route("/api/tasks/{id}/cancel", post(api_task_cancel))
        .route("/api/jobs", get(api_jobs))
        .route("/api/jobs/{id}/cancel", post(api_job_cancel))
        .route("/api/jobs/{id}/retry", post(api_job_retry))
        .route("/api/trace", get(api_trace))
        .route("/api/audit", get(api_audit))
        .route("/api/install", post(api_install))
        .route("/api/update/check", post(api_update_check))
        .route("/api/update/apply", post(api_update_apply))
        .route("/api/update/settings", post(api_update_settings))
        .route("/api/help", get(api_help))
        .route("/api/logs", get(api_logs))
        .route("/api/logs/stream", get(api_logs_stream))
        .route("/api/power", post(api_power))
        .route("/api/doctor", get(api_doctor))
        .route("/favicon.ico", get(favicon_asset))
        .route("/{*path}", get(static_asset))
        .layer(DefaultBodyLimit::max(128 * 1024 * 1024))
        .with_state(state);
    let addr = format!("{bind}:{}", cfg.port);
    let listener = tokio::net::TcpListener::bind(&addr).await.map_err(|e| format!("bind console {addr}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let url = format!("http://127.0.0.1:{port}/?t={token}");
    let _ = atomic_write(&app.instance.state_dir().join("console-url.txt"), url.as_bytes(), 0o600);
    app.log_line(&format!("console ready at {url}"));
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(Some(ConsoleHandle { port, token, task }))
}

fn authorized(state: &ConsoleState, headers: &HeaderMap, query: &HashMap<String, String>) -> bool {
    if let Some(value) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if value.strip_prefix("Bearer ").is_some_and(|t| t == state.token) {
            return true;
        }
    }
    if let Some(cookie) = headers.get("cookie").and_then(|v| v.to_str().ok()) {
        if cookie.split(';').any(|part| part.trim() == format!("acumen_token={}", state.token)) {
            return true;
        }
    }
    query.get("t").is_some_and(|t| t == &state.token)
}

type ApiResult = Result<Json<Value>, (StatusCode, String)>;

fn unauthorized() -> (StatusCode, String) {
    (StatusCode::UNAUTHORIZED, "unauthorized".into())
}

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "webmanifest" => "application/manifest+json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn cached_doctor(st: &ConsoleState) -> Value {
    let generation = st.app.index().generation;
    let now = now_secs();
    if let Some((cached_gen, at, value)) = st.doctor_cache.lock().unwrap().as_ref() {
        if *cached_gen == generation && now - *at < 300 {
            return value.clone();
        }
    }
    let value = crate::doctor::report(&st.app.instance);
    *st.doctor_cache.lock().unwrap() = Some((generation, now, value.clone()));
    value
}

fn serve_asset(st: &ConsoleState, path: &str) -> Response {
    match st.assets.get(path) {
        Some(bytes) => (
            [
                (header::CONTENT_TYPE, mime_for(path)),
                (header::CACHE_CONTROL, if st.assets.dev_dir.is_some() { "no-store" } else { "private, max-age=60" }),
            ],
            bytes.as_ref().clone(),
        ).into_response(),
        None if path == "index.html" || path.is_empty() => (
            [(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")],
            FALLBACK_HTML,
        ).into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

fn set_auth_cookie(resp: &mut Response, st: &ConsoleState, q: &HashMap<String, String>) {
    if q.get("t").is_some_and(|t| t == &st.token) {
        if let Ok(value) = HeaderValue::from_str(&format!("acumen_token={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000", st.token)) {
            resp.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
}

async fn root_asset(State(st): State<Arc<ConsoleState>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut resp = serve_asset(&st, "index.html");
    set_auth_cookie(&mut resp, &st, &q);
    resp
}

async fn favicon_asset(State(st): State<Arc<ConsoleState>>) -> Response {
    match st.assets.get("icon.svg") {
        Some(bytes) => ([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "private, max-age=3600")], bytes.as_ref().clone()).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

async fn static_asset(State(st): State<Arc<ConsoleState>>, Path(path): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut resp = serve_asset(&st, path.trim_start_matches('/'));
    if path.trim_start_matches('/') == "index.html" {
        set_auth_cookie(&mut resp, &st, &q);
    }
    resp
}

async fn api_state(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let app = &st.app;
    let cfg = app.config.read().unwrap().clone();
    let state = app.state.read().unwrap().clone();
    let index = app.index();
    let mut plugins = Vec::new();
    for pkg in state.packages.values() {
        let features: Vec<Value> = pkg.manifest.feature_ids().iter().map(|feature| {
            let entry = index.features.get(feature);
            let config_redacted = entry.map(|e| acumen_proto::redact_value(&pkg.manifest.config, &e.config)).unwrap_or_else(|| json!({}));
            let errors = entry.map(|e| e.config_errors.clone()).unwrap_or_default();
            let status = app.supervisor.status_for(feature);
            json!({
                "id": feature,
                "enabled": cfg.plugin_enabled(feature),
                "running": status.get("running").and_then(Value::as_bool).unwrap_or(false),
                "pid": status.get("pid"),
                "config": config_redacted,
                "config_errors": errors,
            })
        }).collect();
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
    let catalog = match crate::update::catalog(app) {
        Ok(items) => json!(items),
        Err(_error) => json!([]),
    };
    let satori = app.satori.snapshot();
    let workers = app.supervisor.snapshot();
    let dispatch = app.metrics.snapshot();
    let routing = app.index().summary();
    let errors = app.supervisor.errors();
    let logs = tail_logs(app, 60);
    let task_counts = app.db.query("SELECT COUNT(*), COALESCE(SUM(CASE WHEN active = 1 THEN 1 ELSE 0 END), 0) FROM tasks", &[])
        .ok().and_then(|r| r.first().cloned()).unwrap_or_default();
    let task_total = task_counts.first().map(|v| v.as_i64()).unwrap_or(0);
    let task_active = task_counts.get(1).map(|v| v.as_i64()).unwrap_or(0);
    let unresolved = crate::receipts::unresolved(app, 200).len();
    let (failed, failed_dismissed) = crate::receipts::failed_counts(app);
    let recent_receipts = crate::receipts::list(app, None, 20);
    Ok(Json(json!({
        "receipts_summary": {"unresolved": unresolved, "failed": failed, "failed_dismissed": failed_dismissed, "recent": recent_receipts},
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
            "prefixes": cfg.command_prefix,
            "console_port": st.app.config.read().unwrap().console.port,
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
        "update": cfg.update,
        "doctor": cached_doctor(&st),
        "power": {
            "restart_configured": std::env::var("ACUMEN_POWER_RESTART_CMD").ok().is_some_and(|v| !v.trim().is_empty()),
            "stop_configured": std::env::var("ACUMEN_POWER_STOP_CMD").ok().is_some_and(|v| !v.trim().is_empty()),
        },
        "logs": logs,
    })))
}

async fn api_settings(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    Ok(Json(crate::configapi::settings_view(&st.app)))
}

async fn api_settings_post(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let result = crate::configapi::apply_settings(&st.app, &body, "update").await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(result))
}

async fn api_config_backups(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    Ok(Json(json!({"ok": true, "backups": crate::configapi::list_backups(&st.app.instance)})))
}

async fn api_config_backup_create(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let reason = body.get("reason").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).unwrap_or("manual");
    let name = crate::configapi::backup_config(&st.app.instance, reason)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let _ = st.app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
        crate::db::SqlVal::Int(now_secs()), crate::db::SqlVal::Text("console".into()),
        crate::db::SqlVal::Text("config:backup".into()), crate::db::SqlVal::Text(json!({"id": name, "reason": reason}).to_string()),
    ]);
    Ok(Json(json!({"ok": true, "backup": name, "backups": crate::configapi::list_backups(&st.app.instance)})))
}

async fn api_config_backup_detail(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let detail = crate::configapi::backup_detail(&st.app.instance, &id)
        .map_err(|e| (StatusCode::NOT_FOUND, e))?;
    Ok(Json(detail))
}

async fn api_config_backup_restore(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let result = crate::configapi::restore_backup(&st.app, &id).await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(result))
}

async fn api_migrate(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    Ok(Json(crate::configapi::migration_status(&st.app.instance)))
}

async fn api_migrate_verify(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    Ok(Json(crate::configapi::migration_verify(&st.app.instance)))
}

async fn api_cache_clear(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    *st.doctor_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let _ = st.app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
        crate::db::SqlVal::Int(now_secs()), crate::db::SqlVal::Text("console".into()),
        crate::db::SqlVal::Text("cache:clear".into()), crate::db::SqlVal::Text("diagnostic cache cleared".into()),
    ]);
    Ok(Json(json!({"ok": true, "cleared": ["doctor_cache"], "message": "已清理诊断缓存"})))
}

async fn api_plugin_config(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let config = body.get("config").cloned().unwrap_or(body);
    let mut report = st.app.update_plugin_config(&id, config).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    report.config = report.redacted.clone();
    if report.ok {
        let detail = json!({"feature": id, "changed": report.changed_fields}).to_string();
        let _ = st.app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
            crate::db::SqlVal::Int(now_secs()), crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("config:update".into()), crate::db::SqlVal::Text(detail),
        ]);
    }
    Ok(Json(json!({"ok": report.ok, "report": report})))
}


async fn api_gallery_list(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let value = crate::gallery::list(&st.app.instance, &id).await.map_err(|e| e.status())?;
    Ok(Json(value))
}

async fn api_gallery_upload(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    if body.len() > 16 * 1024 * 1024 {
        return Err((StatusCode::BAD_REQUEST, "image exceeds 16 MB limit".into()));
    }
    let content_type = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let name = q.get("name").map(String::as_str);
    let value = crate::gallery::upload(&st.app.instance, &id, name, content_type, body.to_vec()).await.map_err(|e| e.status())?;
    Ok(Json(value))
}

async fn api_gallery_asset(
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
        ).into_response(),
        Err(error) => error.status().into_response(),
    }
}

async fn api_gallery_delete(
    State(st): State<Arc<ConsoleState>>,
    Path((id, name)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let value = crate::gallery::delete_asset(&st.app.instance, &id, &name).await.map_err(|e| e.status())?;
    Ok(Json(value))
}

async fn api_plugin_enable(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let enabled = body.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    st.app.set_feature_enabled(&id, enabled).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "feature": id, "enabled": enabled})))
}

async fn api_plugin_remove(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let msg = st.app.uninstall_package(&id).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "message": msg})))
}

async fn api_plugin_rollback(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let outcome = st.app.rollback_feature(&id).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "outcome": outcome})))
}

async fn api_plugin_lock(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let pinned = body.get("pinned").and_then(Value::as_bool).unwrap_or(true);
    st.app.pin_package(&id, pinned).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "pinned": pinned})))
}

fn panel_call_grant(app: &Arc<App>, package_id: &str, feature: &str, worker: &crate::runtime::Worker, topic: &str) -> String {
    let live = app.satori.connections.read().unwrap().values()
        .find(|c| c.online.load(std::sync::atomic::Ordering::Relaxed))
        .map(|c| (c.login_id.clone(), c.platform.clone(), c.adapter.clone(), c.self_id.clone()))
        .unwrap_or_else(|| (String::new(), "console".into(), "console".into(), String::new()));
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
        actor: acumen_sdk::Actor { user_id: "console".into(), login_id: "console".into(), platform: "console".into(), ..Default::default() },
        event_id: format!("panel:{topic}"),
        topic: topic.to_string(),
        trigger_message_id: String::new(),
        allowed_targets: Vec::new(),
        created_at: now_secs() as u64,
        job_id: None,
        deadline_at_ms: 0,
    })
}

async fn api_panel_get(State(st): State<Arc<ConsoleState>>, Path((id, panel)): Path<(String, String)>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let state = st.app.state.read().unwrap().clone();
    let pkg = state.packages.get(&id).cloned().or_else(|| state.package_for_feature(&id).cloned())
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("package {id} is not installed")))?;
    let decl = pkg.manifest.panels.iter().find(|p| p.id == panel).cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("panel {panel} is not declared")))?;
    let feature = pkg.manifest.feature_ids().into_iter().next().ok_or_else(|| (StatusCode::BAD_REQUEST, "package has no feature".into()))?;
    let entry = st.app.index().features.get(&feature).cloned().ok_or_else(|| (StatusCode::NOT_FOUND, "feature not indexed".into()))?;
    if !entry.enabled {
        if decl.kind == "resource" {
            return Ok(Json(json!({"ok": true, "panel": decl, "data": {}, "resource": decl.resource})));
        }
        return Err((StatusCode::BAD_REQUEST, "feature is disabled or misconfigured".into()));
    }
    let worker = st.app.supervisor.ensure(&st.app, &feature).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let token = panel_call_grant(&st.app, &pkg.id, &feature, &worker, "panel.view");
    let mut params = serde_json::Map::new();
    for (k, v) in q {
        if k != "t" { params.insert(k, json!(v)); }
    }
    let result = worker.call("panel_get", json!({"token": token, "panel": panel, "params": Value::Object(params)}), 10_000).await;
    st.app.revoke_grant(&token);
    if decl.kind == "resource" {
        let data = result.unwrap_or_else(|_| json!({}));
        return Ok(Json(json!({"ok": true, "panel": decl, "data": data, "resource": decl.resource})));
    }
    match result {
        Ok(data) => Ok(Json(json!({"ok": true, "panel": decl, "data": data}))),
        Err(error) => Err((StatusCode::BAD_GATEWAY, error.to_string())),
    }
}

async fn api_panel_action(State(st): State<Arc<ConsoleState>>, Path((id, panel, action)): Path<(String, String, String)>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let state = st.app.state.read().unwrap().clone();
    let pkg = state.packages.get(&id).cloned().or_else(|| state.package_for_feature(&id).cloned())
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("package {id} is not installed")))?;
    let decl = pkg.manifest.panels.iter().find(|p| p.id == panel).cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("panel {panel} is not declared")))?;
    let act = decl.actions.iter().find(|a| a.id == action).cloned()
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("action {action} is not declared")))?;
    let confirm = body.get("confirm").and_then(Value::as_str).unwrap_or("");
    if !act.confirm.trim().is_empty() && confirm != act.confirm {
        return Err((StatusCode::CONFLICT, format!("confirmation text required: {}", act.confirm)));
    }
    let feature = pkg.manifest.feature_ids().into_iter().next().ok_or_else(|| (StatusCode::BAD_REQUEST, "package has no feature".into()))?;
    let entry = st.app.index().features.get(&feature).cloned().ok_or_else(|| (StatusCode::NOT_FOUND, "feature not indexed".into()))?;
    if !entry.enabled {
        return Err((StatusCode::BAD_REQUEST, "feature is disabled or misconfigured".into()));
    }
    let worker = st.app.supervisor.ensure(&st.app, &feature).await.map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;
    let token = panel_call_grant(&st.app, &pkg.id, &feature, &worker, &format!("panel.action:{panel}:{action}"));
    let inner = body.get("params").cloned().unwrap_or_else(|| json!({}));
    let result = worker.call("panel_action", json!({"token": token, "panel": panel, "action": action, "params": inner}), 25_000).await;
    st.app.revoke_grant(&token);
    match result {
        Ok(value) => {
            let detail = json!({"panel": panel, "action": action, "actor": "console", "dangerous": act.dangerous}).to_string();
            let _ = st.app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
                crate::db::SqlVal::Int(now_secs()),
                crate::db::SqlVal::Text("console".into()),
                crate::db::SqlVal::Text(format!("panel:{panel}:{action}")),
                crate::db::SqlVal::Text(detail),
            ]);
            Ok(Json(json!({"ok": true, "result": value})))
        }
        Err(error) => Err((StatusCode::BAD_REQUEST, error.to_string())),
    }
}

async fn api_panel_page(State(st): State<Arc<ConsoleState>>, Path((id, panel)): Path<(String, String)>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !authorized(&st, &headers, &q) { return unauthorized().into_response(); }
    let state = st.app.state.read().unwrap().clone();
    let Some(pkg) = state.packages.get(&id).cloned().or_else(|| state.package_for_feature(&id).cloned()) else {
        return (StatusCode::NOT_FOUND, "package not installed").into_response();
    };
    let Some(decl) = pkg.manifest.panels.iter().find(|p| p.id == panel).cloned() else {
        return (StatusCode::NOT_FOUND, "panel not declared").into_response();
    };
    let Some(resource) = decl.resource else {
        return (StatusCode::NOT_FOUND, "panel has no resource page").into_response();
    };
    let Some(decl_file) = pkg.manifest.files.iter().find(|f| f.path == resource) else {
        return (StatusCode::NOT_FOUND, "resource missing from manifest").into_response();
    };
    let path = st.app.instance.packages_dir().join(&pkg.id).join(&pkg.version).join(&resource);
    let Ok(bytes) = std::fs::read(&path) else {
        return (StatusCode::NOT_FOUND, "resource missing on disk").into_response();
    };
    if bytes.len() as u64 != decl_file.size || crate::util::sha256_hex(&bytes) != decl_file.sha256 {
        return (StatusCode::INTERNAL_SERVER_ERROR, "panel resource digest mismatch").into_response();
    }
    let mime = mime_for(&resource);
    (
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; img-src data: https:; connect-src 'self'; base-uri 'none'; form-action 'none'".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    ).into_response()
}

async fn api_receipts(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let status = q.get("status").map(String::as_str);
    let limit = q.get("limit").and_then(|v| v.parse::<usize>().ok()).unwrap_or(100);
    let include_dismissed = q.get("include_dismissed").is_some_and(|v| v == "1" || v == "true");
    let rows = crate::receipts::list_filtered(&st.app, status, limit, include_dismissed);
    let (failed, failed_dismissed) = crate::receipts::failed_counts(&st.app);
    Ok(Json(json!({"ok": true, "receipts": rows, "unresolved": crate::receipts::unresolved(&st.app, 200).len(), "failed": failed, "failed_dismissed": failed_dismissed})))
}

async fn api_receipt_reconcile(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let receipt = crate::receipts::reconcile(&st.app, &id).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "receipt": receipt})))
}

async fn api_receipt_retry(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let receipt = crate::receipts::retry_failed(&st.app, &id).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "receipt": receipt})))
}

async fn api_receipt_dismiss(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let receipt = crate::receipts::dismiss_failed(&st.app, &id).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "receipt": receipt})))
}

async fn api_receipt_dismiss_all(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let dismissed = crate::receipts::dismiss_all_failed(&st.app).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "dismissed": dismissed})))
}

async fn api_reconcile_all(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let pending = crate::receipts::unresolved(&st.app, 200);
    let mut results = Vec::new();
    for row in pending {
        let Some(id) = row.get("receipt_id").and_then(Value::as_str) else { continue; };
        if let Ok(updated) = crate::receipts::reconcile(&st.app, id).await {
            results.push(updated);
        }
    }
    Ok(Json(json!({"ok": true, "checked": results.len(), "receipts": results})))
}

async fn api_tasks(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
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

async fn api_task_run(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let changes = st.app.db.execute("UPDATE tasks SET next_run = 1, updated_at = ? WHERE id = ?", &[crate::db::SqlVal::Int(now_secs()), crate::db::SqlVal::Text(id.clone())])
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if changes == 0 { return Err((StatusCode::NOT_FOUND, "task not found".into())); }
    Ok(Json(json!({"ok": true, "id": id})))
}

async fn api_task_cancel(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let changes = st.app.db.execute("UPDATE tasks SET active = 0, updated_at = ? WHERE id = ?", &[crate::db::SqlVal::Int(now_secs()), crate::db::SqlVal::Text(id.clone())])
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if changes == 0 { return Err((StatusCode::NOT_FOUND, "task not found".into())); }
    Ok(Json(json!({"ok": true, "id": id, "active": false})))
}

async fn api_jobs(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let feature = q.get("feature").map(String::as_str);
    let status = q.get("status").map(String::as_str);
    let limit = q.get("limit").and_then(|v| v.parse::<usize>().ok()).unwrap_or(100);
    Ok(Json(json!({"ok": true, "jobs": crate::jobs::list_jobs(&st.app, feature, status, limit), "summary": crate::jobs::summary(&st.app)})))
}

async fn api_job_cancel(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let job = crate::jobs::cancel_job(&st.app, &id, "cancelled by console").map_err(|e| (StatusCode::NOT_FOUND, e.message))?;
    st.app.log_line(&format!("console cancelled job {id}"));
    Ok(Json(json!({"ok": true, "job": job})))
}

async fn api_job_retry(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let job = crate::jobs::retry_job(&st.app, &id, None).map_err(|e| (StatusCode::NOT_FOUND, e.message))?;
    st.app.log_line(&format!("console retried job {id}"));
    Ok(Json(json!({"ok": true, "job": job})))
}

async fn api_trace(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let event_id = q.get("event_id").map(String::as_str).filter(|s| !s.is_empty())
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "event_id required".to_string()))?;
    let flow = st.app.metrics.flow_for(event_id);
    let jobs = crate::jobs::list_by_event(&st.app, event_id, 20);
    let like = format!("%{event_id}%");
    let receipt_rows = st.app.db.query(
        &format!("SELECT {} FROM receipts WHERE call_chain LIKE ? ORDER BY created_at DESC LIMIT 20", crate::receipts::RECEIPT_COLS),
        &[crate::db::SqlVal::Text(like)],
    ).unwrap_or_default();
    let receipts: Vec<Value> = receipt_rows.iter().filter_map(|r| crate::receipts::row_to_json(r)).collect();
    Ok(Json(json!({"ok": true, "event_id": event_id, "flow": flow, "jobs": jobs, "receipts": receipts})))
}

async fn api_audit(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(100).clamp(1, 1000);
    let query = q.get("q").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let rows = st.app.db.query("SELECT id, ts, actor, action, detail FROM audit ORDER BY id DESC LIMIT ?", &[crate::db::SqlVal::Int(limit)])
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let items: Vec<Value> = rows.iter().map(|r| json!({
        "id": r[0].as_i64(), "ts": r[1].as_i64(), "actor": r[2].as_str(), "action": r[3].as_str(), "detail": r[4].as_str()
    })).filter(|item| query.is_empty() || item.to_string().to_ascii_lowercase().contains(&query)).collect();
    Ok(Json(json!({"ok": true, "items": items})))
}

async fn api_install(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, body: Bytes) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    if body.len() > 64 * 1024 * 1024 {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "package exceeds 64 MiB".into()));
    }
    let is_json = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json"));
    let (bytes, allow_downgrade) = if is_json {
        let value: Value = serde_json::from_slice(&body).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let file = value.get("file").and_then(Value::as_str).ok_or_else(|| (StatusCode::BAD_REQUEST, "file path required".to_string()))?;
        let bytes = std::fs::read(file).map_err(|e| (StatusCode::BAD_REQUEST, format!("read {file}: {e}")))?;
        (bytes, value.get("allow_downgrade").and_then(Value::as_bool).unwrap_or(false))
    } else {
        (body.to_vec(), q.get("allow_downgrade").is_some_and(|v| v == "1" || v == "true"))
    };
    let outcome = st.app.install_package(&bytes, "console", allow_downgrade).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "outcome": outcome})))
}

async fn api_update_check(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let report = crate::update::refresh(&st.app).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "report": report})))
}

async fn api_update_apply(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let id = body.get("id").and_then(Value::as_str);
    let accept_major = body.get("accept_major").and_then(Value::as_bool).unwrap_or(false);
    let report = crate::update::apply(&st.app, id, accept_major).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "report": report})))
}

async fn api_update_settings(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let result = crate::configapi::apply_settings(&st.app, &body, "update").await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(result))
}

async fn api_help(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let index = st.app.index();
    let cfg = st.app.config.read().unwrap().clone();
    let mut sections = Vec::new();
    for feature in index.features.values().filter(|f| f.enabled) {
        sections.push(json!({
            "id": feature.feature,
            "display_name": feature.manifest.display_name,
            "section": feature.manifest.section,
            "tagline": feature.manifest.tagline,
            "help_text": feature.manifest.help_text,
            "commands": feature.manifest.commands,
            "keywords": feature.manifest.keywords,
        }));
    }
    sections.sort_by_key(|v| (v["section"].as_str().unwrap_or("").to_string(), v["display_name"].as_str().unwrap_or("").to_string()));
    Ok(Json(json!({"ok": true, "prefixes": cfg.command_prefix, "titles": cfg.command_prefix, "features": sections})))
}

async fn api_logs(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let n = q.get("n").or_else(|| q.get("limit")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(300).clamp(1, 5000);
    let query = crate::configapi::LogsQuery {
        file: q.get("file").cloned(),
        limit: n,
        query: q.get("q").cloned().unwrap_or_default(),
        level: q.get("level").cloned().unwrap_or_default(),
    };
    Ok(Json(crate::configapi::read_logs(&st.app, &query)))
}

fn tail_new_logs(app: &App, offsets: &mut HashMap<String, u64>) -> Vec<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let dir = app.instance.logs_dir();
    let mut entries = Vec::new();
    let Ok(read) = std::fs::read_dir(&dir) else { return entries; };
    let mut files: Vec<(String, PathBuf)> = read.flatten().filter_map(|e| {
        let path = e.path();
        let name = path.file_name()?.to_str()?.to_string();
        (name.ends_with(".log") && !name.contains('/') && !name.contains('\\')).then_some((name, path))
    }).collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path) in files {
        let Ok(meta) = std::fs::metadata(&path) else { continue; };
        let len = meta.len();
        let off = offsets.entry(name.clone()).or_insert(0);
        if len < *off { *off = 0; }
        if len <= *off { continue; }
        let Ok(mut file) = std::fs::File::open(&path) else { continue; };
        if file.seek(SeekFrom::Start(*off)).is_err() { continue; }
        let mut bytes = Vec::new();
        let to_read = (len - *off).min(2 * 1024 * 1024) as usize;
        bytes.resize(to_read, 0);
        let Ok(n) = file.read(&mut bytes) else { continue; };
        bytes.truncate(n);
        let Some(last_nl) = bytes.iter().rposition(|b| *b == b'\n') else { continue; };
        let consumed = last_nl + 1;
        *off += consumed as u64;
        let text = String::from_utf8_lossy(&bytes[..consumed]);
        for line in text.lines() {
            if line.trim().is_empty() { continue; }
            let clean = redact_log_line(line);
            let level = crate::configapi::line_level(&clean);
            entries.push(json!({"file": name, "level": level, "text": clean}));
            if entries.len() >= 500 { return entries; }
        }
    }
    entries
}

async fn api_logs_stream(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if !authorized(&st, &headers, &q) { return unauthorized().into_response(); }
    let app = st.app.clone();
    let mut offsets: HashMap<String, u64> = HashMap::new();
    if let Ok(read) = std::fs::read_dir(app.instance.logs_dir()) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.ends_with(".log") { continue; }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            offsets.insert(name, size);
        }
    }
    let state = (app, offsets, true, 0u64);
    let stream = futures_util::stream::unfold(state, |(app, mut offsets, first, tick)| async move {
        if !first { tokio::time::sleep(std::time::Duration::from_millis(600)).await; }
        if app.shutdown.load(std::sync::atomic::Ordering::Relaxed) { return None; }
        let chunk = if first {
            "retry: 2000\n\nevent: ready\ndata: {\"ok\":true}\n\n".to_string()
        } else {
            let entries = tail_new_logs(&app, &mut offsets);
            if entries.is_empty() {
                if tick % 15 == 14 { ": keepalive\n\n".to_string() } else { String::new() }
            } else {
                format!("data: {}\n\n", json!({"entries": entries}))
            }
        };
        Some((Ok::<Bytes, std::io::Error>(Bytes::from(chunk)), (app, offsets, false, tick + 1)))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "stream failed").into_response())
}

async fn api_power(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let action = body.get("action").and_then(Value::as_str).unwrap_or("");
    let confirm = body.get("confirm").and_then(Value::as_str).unwrap_or("");
    let (env_key, expected, audit_action) = match action {
        "restart" => ("ACUMEN_POWER_RESTART_CMD", "重启知微", "power.restart"),
        "stop" => ("ACUMEN_POWER_STOP_CMD", "停止知微", "power.stop"),
        _ => return Err((StatusCode::BAD_REQUEST, "action 必须是 restart 或 stop".into())),
    };
    if confirm.trim() != expected {
        return Err((StatusCode::CONFLICT, format!("confirmation text required: {expected}")));
    }
    let command = std::env::var(env_key).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        .ok_or_else(|| (StatusCode::CONFLICT, format!("未配置外部启停命令（{env_key}）；请使用 acumen restart / acumen stop，或在服务环境变量里设置后重启服务")))?;
    let now = now_secs();
    let _ = st.app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
        crate::db::SqlVal::Int(now),
        crate::db::SqlVal::Text("console".into()),
        crate::db::SqlVal::Text(audit_action.into()),
        crate::db::SqlVal::Text(json!({"action": action}).to_string()),
    ]);
    let mut proc = std::process::Command::new("sh");
    proc.arg("-c").arg(format!("sleep 1; {command}"));
    proc.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    proc.spawn().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("spawn power command: {e}")))?;
    Ok(Json(json!({"ok": true, "action": action, "scheduled": true})))
}

async fn api_doctor(State(st): State<Arc<ConsoleState>>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    Ok(Json(json!({
        "ok": true,
        "report": crate::doctor::report(&st.app.instance),
        "workers": st.app.supervisor.snapshot(),
        "worker_errors": st.app.supervisor.errors(),
        "satori": st.app.satori.snapshot(),
    })))
}

pub(crate) fn redact_log_line(line: &str) -> String {
    let lower = line.to_lowercase();
    if lower.contains("console ready") && lower.contains("://") {
        return "console ready at <redacted-url>".to_string();
    }
    if (lower.contains("api_key") || lower.contains("token") || lower.contains("password") || lower.contains("secret") || lower.contains("cookie")) && line.contains('=') {
        let (head, _) = line.split_once('=').unwrap_or((line, ""));
        return format!("{}= ***", head.trim_end());
    }
    // 脱敏 URL 查询参数里的 t= 口令（含 http://...?t=xxx&...）。
    let mut out = String::new();
    let mut rest = line;
    while let Some(idx) = rest.find("?t=").or_else(|| rest.find("&t=")) {
        let sep_len = 3;
        out.push_str(&rest[..idx + sep_len]);
        let tail = &rest[idx + sep_len..];
        let end = tail.find(|c: char| c.is_whitespace() || c == '&' || c == '#' || c == '"' || c == '\'').unwrap_or(tail.len());
        out.push_str("***");
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn tail_logs(app: &App, limit: usize) -> Vec<String> {
    let dir = app.instance.logs_dir();
    let mut lines: Vec<(i64, String)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new(); };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() { continue; }
        let Ok(text) = std::fs::read_to_string(&path) else { continue; };
        let take: Vec<&str> = text.lines().rev().take(limit).collect();
        for line in take.into_iter().rev() {
            lines.push((now_secs(), redact_log_line(line)));
        }
    }
    let skip = lines.len().saturating_sub(limit);
    lines.into_iter().skip(skip).map(|(_, l)| l).collect()
}
