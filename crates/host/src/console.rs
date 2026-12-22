use crate::app::App;
use crate::config::HostConfig;
use crate::instance::Instance;
use crate::util::{atomic_write, now_secs, random_hex};
use acumen_proto::canonical_json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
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
    let state = Arc::new(ConsoleState { app: app.clone(), token: token.clone(), assets });
    let router = Router::new()
        .route("/", get(root_asset))
        .route("/api/state", get(api_state))
        .route("/api/plugins/{id}/config", post(api_plugin_config))
        .route("/api/plugins/{id}/enable", post(api_plugin_enable))
        .route("/api/plugins/{id}/remove", post(api_plugin_remove))
        .route("/api/plugins/{id}/rollback", post(api_plugin_rollback))
        .route("/api/plugins/{id}/lock", post(api_plugin_lock))
        .route("/api/install", post(api_install))
        .route("/api/update/check", post(api_update_check))
        .route("/api/update/apply", post(api_update_apply))
        .route("/api/update/settings", post(api_update_settings))
        .route("/api/help", get(api_help))
        .route("/api/logs", get(api_logs))
        .route("/api/doctor", get(api_doctor))
        .route("/{*path}", get(static_asset))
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

async fn root_asset(State(st): State<Arc<ConsoleState>>) -> Response {
    serve_asset(&st, "index.html")
}

async fn static_asset(State(st): State<Arc<ConsoleState>>, Path(path): Path<String>) -> Response {
    serve_asset(&st, path.trim_start_matches('/'))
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
    let errors = app.supervisor.errors();
    let logs = tail_logs(app, 60);
    Ok(Json(json!({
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
        "worker_errors": errors,
        "update": cfg.update,
        "doctor": crate::doctor::report(&app.instance),
        "logs": logs,
    })))
}

async fn api_plugin_config(State(st): State<Arc<ConsoleState>>, Path(id): Path<String>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>, Json(body): Json<Value>) -> ApiResult {
    if !authorized(&st, &headers, &q) { return Err(unauthorized()); }
    let config = body.get("config").cloned().unwrap_or(body);
    let mut report = st.app.update_plugin_config(&id, config).await.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    report.config = report.redacted.clone();
    Ok(Json(json!({"ok": report.ok, "report": report})))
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
    let _txn = st.app.txn.lock().await;
    let _flock = st.app.instance.lock().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let mut cfg = HostConfig::load(&st.app.instance.config_path()).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if let Some(auto) = body.get("auto").and_then(Value::as_bool) { cfg.update.auto = auto; }
    if let Some(channel) = body.get("channel").and_then(Value::as_str) { cfg.update.channel = channel.to_string(); }
    if let Some(v) = body.get("window_start").and_then(Value::as_str) { cfg.update.window_start = v.to_string(); }
    if let Some(v) = body.get("window_end").and_then(Value::as_str) { cfg.update.window_end = v.to_string(); }
    if let Some(v) = body.get("repositories").and_then(Value::as_array) {
        cfg.update.repositories = v.iter().filter_map(Value::as_str).map(str::to_string).collect();
    }
    cfg.save(&st.app.instance.config_path()).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    *st.app.config.write().unwrap() = cfg.clone();
    Ok(Json(json!({"ok": true, "update": cfg.update})))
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
    let n = q.get("n").and_then(|v| v.parse::<usize>().ok()).unwrap_or(200).clamp(1, 2000);
    Ok(Json(json!({"ok": true, "lines": tail_logs(&st.app, n)})))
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

fn redact_log_line(line: &str) -> String {
    let lower = line.to_lowercase();
    if (lower.contains("api_key") || lower.contains("token") || lower.contains("password") || lower.contains("secret")) && line.contains('=') {
        let (head, _) = line.split_once('=').unwrap_or((line, ""));
        return format!("{}= ***", head.trim_end());
    }
    line.to_string()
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
