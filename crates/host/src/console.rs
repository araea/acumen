use crate::app::App;
use crate::instance::Instance;
use crate::util::{atomic_write, now_secs, random_hex};
use acumen_proto::canonical_json;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

const FALLBACK_HTML: &str = "<!doctype html><html lang='zh-CN'><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>知微控制台</title><style>body{font-family:system-ui,sans-serif;background:#F7F8F9;color:#181C1F;padding:28px;line-height:1.6;display:flex;justify-content:center}main{max-width:520px}.card{background:#F1F3F5;border:1px solid #C2C8CE;border-radius:24px;padding:22px}.logo{width:56px;height:56px;border-radius:16px;margin-bottom:12px}code{background:#E5E8EC;padding:2px 6px;border-radius:6px;color:#3D5A6C}h1{color:#22343F;margin:0 0 8px;font-size:1.4rem}p{color:#40484E}</style><main><div class=card><svg class=logo viewBox='0 0 512 512'><rect width=512 height=512 rx=112 fill='#22343F'/><g fill=none stroke-width=27 stroke-linecap=round><path d='M140.7 183.9A136 136 0 0 1 390.7 274.9' stroke='#D3E7F3'/><path d='M371.3 328.1A136 136 0 0 1 121.3 237.1' stroke='#9FC1D4'/></g><path d='M256 158C264 197 315 248 354 256C315 264 264 315 256 354C248 315 197 264 158 256C197 248 248 197 256 158Z' fill='#F3C36D'/><path d='M256 210C264 228 284 248 302 256C284 264 264 284 256 302C248 284 228 264 210 256C228 248 248 228 256 210Z' fill='#FFE3AE'/></svg><h1>知微控制台</h1><p>控制台界面资源还没有安装，或签名校验未通过；机器人核心仍在正常运行。</p><p>可以稍后刷新重试，或在命令行运行 <code>acumen assets install --src &lt;目录&gt;</code> 安装已签名的控制台资源。</p></div></main></html>";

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
                return Self {
                    dev_dir: Some(dir),
                    cache: RwLock::new(HashMap::new()),
                    signed: None,
                    bundle_sig: std::sync::Mutex::new((0, 0)),
                };
            }
        }
        let cache = Self::load_signed(instance).unwrap_or_default();
        let bundle_path = instance.resources_dir().join("console/bundle.json");
        let sig = crate::app::file_sig(&bundle_path);
        Self {
            dev_dir: None,
            cache: RwLock::new(cache),
            signed: Some(instance.clone()),
            bundle_sig: std::sync::Mutex::new(sig),
        }
    }

    fn load_signed(instance: &Instance) -> Option<HashMap<String, Arc<Vec<u8>>>> {
        let trust = crate::trust::load_trust(instance).ok()?;
        let dir = instance.resources_dir().join("console");
        let text = std::fs::read_to_string(dir.join("bundle.json")).ok()?;
        let bundle: AssetBundle = serde_json::from_str(&text).ok()?;
        let publisher = trust
            .publishers
            .values()
            .find(|p| crate::crypto::key_id(&p.public) == bundle.key_id)?;
        let payload = format!(
            "acumen2-console-v1\n{}",
            canonical_json(&json!({"version": bundle.version, "files": bundle.files}))
        );
        crate::crypto::verify_bytes(&publisher.public, payload.as_bytes(), &bundle.signature)
            .ok()?;
        let mut cache = HashMap::new();
        for entry in &bundle.files {
            if !acumen_proto::safe_relative_path(&entry.path) {
                return None;
            }
            let bytes = std::fs::read(dir.join(&entry.path)).ok()?;
            if bytes.len() as u64 != entry.size || crate::util::sha256_hex(&bytes) != entry.sha256 {
                return None;
            }
            cache.insert(entry.path.clone(), Arc::new(bytes));
        }
        Some(cache)
    }

    pub fn get(&self, path: &str) -> Option<Arc<Vec<u8>>> {
        let path = if path.is_empty() { "index.html" } else { path };
        if !acumen_proto::safe_relative_path(path) {
            return None;
        }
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
    directory_cache: std::sync::Mutex<HashMap<String, DirectoryCache>>,
    avatar_cache: std::sync::Mutex<HashMap<String, AvatarCache>>,
    log_tail_cache: std::sync::Mutex<HashMap<String, (u64, u128, Vec<(i64, String)>)>>,
}

#[derive(Clone)]
struct DirectoryCache {
    at: i64,
    indexed: Arc<Vec<DirectoryItem>>,
}

#[derive(Clone)]
struct DirectoryItem {
    item: Value,
    hay: String,
    id: String,
    name: String,
    name_norm: String,
    platform: String,
}

struct AvatarCache {
    bytes: Arc<Vec<u8>>,
    content_type: String,
    etag: String,
    at: i64,
}

fn index_directory(items: Vec<Value>) -> Vec<DirectoryItem> {
    items
        .into_iter()
        .map(|item| {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let nick = item.get("nick").and_then(Value::as_str).unwrap_or("");
            let platform = item
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let hay = norm_search_text(&format!("{id} {name} {nick} {platform}"));
            let name_norm = norm_search_text(&name);
            DirectoryItem {
                item,
                hay,
                id,
                name,
                name_norm,
                platform,
            }
        })
        .collect()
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
    let bind = if cfg.bind == "localhost" || cfg.bind.is_empty() {
        "127.0.0.1".to_string()
    } else {
        cfg.bind.clone()
    };
    if !(bind.starts_with("127.") || bind == "::1" || bind == "[::1]") {
        return Err(format!("console 只允许绑定回环地址，拒绝 {bind}"));
    }
    let token_path = app.instance.state_dir().join("console-token");
    let token = if !cfg.token.trim().is_empty() {
        cfg.token.trim().to_string()
    } else if let Ok(existing) = std::fs::read_to_string(&token_path) {
        let existing = existing.trim().to_string();
        if existing.len() >= 16 {
            existing
        } else {
            let t = random_hex(16);
            let _ = atomic_write(&token_path, t.as_bytes(), 0o600);
            t
        }
    } else {
        let t = random_hex(16);
        atomic_write(&token_path, t.as_bytes(), 0o600).map_err(|e| e.to_string())?;
        t
    };
    let assets = Assets::load(&app.instance, &cfg);
    let state = Arc::new(ConsoleState {
        app: app.clone(),
        token: token.clone(),
        assets,
        doctor_cache: std::sync::Mutex::new(None),
        directory_cache: std::sync::Mutex::new(HashMap::new()),
        avatar_cache: std::sync::Mutex::new(HashMap::new()),
        log_tail_cache: std::sync::Mutex::new(HashMap::new()),
    });
    let router = Router::new()
        .route("/", get(root_asset))
        .route("/api/state", get(api_state))
        .route("/api/search", get(api_search))
        .route("/api/search/status", get(api_search_status))
        .route("/api/search/facets", get(api_search_facets))
        .route("/api/search/context", get(api_search_context))
        .route("/api/search/sync", post(api_search_sync))
        .route("/api/settings", get(api_settings).post(api_settings_post))
        .route("/api/theme", get(api_theme).post(api_theme_post))
        .route(
            "/api/config/backups",
            get(api_config_backups).post(api_config_backup_create),
        )
        .route("/api/config/backups/{id}", get(api_config_backup_detail))
        .route(
            "/api/config/backups/{id}/restore",
            post(api_config_backup_restore),
        )
        .route("/api/migrate", get(api_migrate))
        .route("/api/migrate/verify", post(api_migrate_verify))
        .route("/api/migrate/scan", post(api_migrate_scan))
        .route("/api/migrate/plan", post(api_migrate_plan))
        .route("/api/migrate/apply", post(api_migrate_apply))
        .route("/api/migrate/rollback", post(api_migrate_rollback))
        .route("/api/cache/clear", post(api_cache_clear))
        .route("/api/plugins/{id}/config", post(api_plugin_config))
        .route(
            "/api/plugins/{id}/config/reset",
            post(api_plugin_config_reset),
        )
        .route("/api/directory", get(api_directory))
        .route("/api/avatar", get(api_avatar))
        .route("/api/targets/validate", post(api_targets_validate))
        .route("/api/plugins/{id}/gallery", get(api_gallery_list))
        .route("/api/plugins/{id}/asset", post(api_gallery_upload))
        .route(
            "/api/plugins/{id}/asset/{name}",
            get(api_gallery_asset).delete(api_gallery_delete),
        )
        .route(
            "/api/social/stickers",
            get(api_social_stickers).post(api_social_sticker_add),
        )
        .route(
            "/api/social/stickers/{id}",
            patch(api_social_sticker_update).delete(api_social_sticker_delete),
        )
        .route(
            "/api/social/stickers/{id}/image",
            get(api_social_sticker_image),
        )
        .route("/api/plugins/{id}/enable", post(api_plugin_enable))
        .route("/api/plugins/{id}/remove", post(api_plugin_remove))
        .route("/api/plugins/{id}/rollback", post(api_plugin_rollback))
        .route("/api/plugins/{id}/lock", post(api_plugin_lock))
        .route(
            "/api/plugins/{id}/panel/{panel}",
            get(api_panel_get).options(panel_cors_options),
        )
        .route(
            "/api/plugins/{id}/panel/{panel}/action/{action}",
            post(api_panel_action).options(panel_cors_options),
        )
        .route(
            "/api/plugins/{id}/panel/{panel}/page",
            get(api_panel_page).options(panel_cors_options),
        )
        .route("/api/receipts", get(api_receipts))
        .route("/api/receipts/{id}/reconcile", post(api_receipt_reconcile))
        .route("/api/receipts/{id}/retry", post(api_receipt_retry))
        .route("/api/receipts/{id}/dismiss", post(api_receipt_dismiss))
        .route(
            "/api/receipts/dismiss-failed",
            post(api_receipt_dismiss_all),
        )
        .route("/api/receipts/dismiss-all", post(api_receipts_dismiss_all))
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
        .route("/api/update/console", post(api_update_console))
        .route("/api/update/core", post(api_update_core))
        .route("/api/update/core/rollback", post(api_update_core_rollback))
        .route("/api/update/settings", post(api_update_settings))
        .route("/api/help", get(api_help))
        .route("/api/logs", get(api_logs))
        .route("/api/logs/stream", get(api_logs_stream))
        .route("/api/events", get(api_events))
        .route("/api/events/stream", get(api_events_stream))
        .route("/api/power", post(api_power))
        .route("/api/doctor", get(api_doctor))
        .route("/favicon.ico", get(favicon_asset))
        .route("/{*path}", get(static_asset))
        .layer(DefaultBodyLimit::max(128 * 1024 * 1024))
        .with_state(state);
    let addr = format!("{bind}:{}", cfg.port);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("bind console {addr}: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let url = format!("http://127.0.0.1:{port}/?t={token}");
    let _ = atomic_write(
        &app.instance.state_dir().join("console-url.txt"),
        url.as_bytes(),
        0o600,
    );
    app.log_line(&format!("console ready at {url}"));
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok(Some(ConsoleHandle { port, token, task }))
}

fn authorized(state: &ConsoleState, headers: &HeaderMap, query: &HashMap<String, String>) -> bool {
    if let Some(value) = headers.get("authorization").and_then(|v| v.to_str().ok()) {
        if value
            .strip_prefix("Bearer ")
            .is_some_and(|t| t == state.token)
        {
            return true;
        }
    }
    if let Some(cookie) = headers.get("cookie").and_then(|v| v.to_str().ok()) {
        if cookie
            .split(';')
            .any(|part| part.trim() == format!("acumen_token={}", state.token))
        {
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
                (
                    header::CACHE_CONTROL,
                    if st.assets.dev_dir.is_some() {
                        "no-store"
                    } else {
                        "private, max-age=60"
                    },
                ),
            ],
            bytes.as_ref().clone(),
        )
            .into_response(),
        None if path == "index.html" || path.is_empty() => (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            FALLBACK_HTML,
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

fn set_auth_cookie(resp: &mut Response, st: &ConsoleState, q: &HashMap<String, String>) {
    if q.get("t").is_some_and(|t| t == &st.token) {
        if let Ok(value) = HeaderValue::from_str(&format!(
            "acumen_token={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000",
            st.token
        )) {
            resp.headers_mut().insert(header::SET_COOKIE, value);
        }
    }
}

async fn root_asset(
    State(st): State<Arc<ConsoleState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut resp = serve_asset(&st, "index.html");
    set_auth_cookie(&mut resp, &st, &q);
    resp
}

async fn favicon_asset(State(st): State<Arc<ConsoleState>>) -> Response {
    match st.assets.get("icon.svg") {
        Some(bytes) => (
            [
                (header::CONTENT_TYPE, "image/svg+xml"),
                (header::CACHE_CONTROL, "private, max-age=3600"),
            ],
            bytes.as_ref().clone(),
        )
            .into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

async fn static_asset(
    State(st): State<Arc<ConsoleState>>,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut resp = serve_asset(&st, path.trim_start_matches('/'));
    if path.trim_start_matches('/') == "index.html" {
        set_auth_cookie(&mut resp, &st, &q);
    }
    resp
}

async fn api_state(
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
    let (mut plugins, prefixes, satori_accounts, console_port, dev_assets, update_cfg) = {
        let cfg = app.config.read().unwrap();
        let state = app.state.read().unwrap();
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
                    let status = app.supervisor.status_for(feature);
                    json!({
                        "id": feature,
                        "enabled": cfg.plugin_enabled(feature),
                        "running": status.get("running").and_then(Value::as_bool).unwrap_or(false),
                        "pid": status.get("pid"),
                        "config": config_redacted,
                        "config_errors": errors,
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
        (
            plugins,
            cfg.command_prefix.clone(),
            cfg.bots.iter().filter(|b| b.protocol == "satori").count(),
            cfg.console.port,
            cfg.console.dev_assets.clone(),
            cfg.update.clone(),
        )
    };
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
    // uptime_seconds 每秒变化，计算 ETag 时置空掩码；真正返回 200 时再填回真实运行秒数。
    let real_uptime = payload["host"]["uptime_seconds"].clone();
    payload["host"]["uptime_seconds"] = Value::Null;
    let hash_bytes = serde_json::to_vec(&payload)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let etag = state_etag(&hash_bytes);
    drop(hash_bytes);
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
    payload["host"]["uptime_seconds"] = real_uptime;
    let bytes = serde_json::to_vec(&payload)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    builder = builder
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json");
    builder
        .body(Body::from(bytes))
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn state_etag(bytes: &[u8]) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x9e3779b97f4a7c15;
    for &b in bytes {
        h1 = (h1 ^ b as u64).wrapping_mul(0x100000001b3);
        h2 = (h2 ^ b as u64).wrapping_mul(0x100000001b3).rotate_left(7);
    }
    format!("\"{h1:016x}{h2:016x}\"")
}

async fn api_settings(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::configapi::settings_view(&st.app)))
}

async fn api_settings_post(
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

fn theme_file(st: &ConsoleState) -> PathBuf {
    st.app.instance.state_dir().join("console-theme.json")
}

async fn api_theme(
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

async fn api_theme_post(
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

async fn api_config_backups(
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

async fn api_config_backup_create(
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

async fn api_config_backup_detail(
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

async fn api_config_backup_restore(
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

async fn api_migrate(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::configapi::migration_status(&st.app.instance)))
}

async fn api_migrate_verify(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::configapi::migration_verify(&st.app.instance)))
}

async fn api_cache_clear(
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

async fn api_plugin_config(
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

async fn api_gallery_list(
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
        .map_err(|e| e.status())?;
    Ok(Json(value))
}

async fn api_gallery_upload(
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
        .map_err(|e| e.status())?;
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
        )
            .into_response(),
        Err(error) => error.status().into_response(),
    }
}

async fn api_gallery_delete(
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
        .map_err(|e| e.status())?;
    Ok(Json(value))
}

fn search_pending_view(st: &ConsoleState, mut index: Value) -> Value {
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

async fn api_search(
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

async fn api_search_status(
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

async fn api_search_facets(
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

async fn api_search_context(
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

async fn api_search_sync(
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

async fn api_social_stickers(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::social::list_json(&st.app.instance)))
}

async fn api_social_sticker_add(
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
        .map_err(|e| e.status())?;
    Ok(Json(
        json!({"ok": true, "duplicate": duplicate, "sticker": entry.public()}),
    ))
}

async fn api_social_sticker_update(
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
    let entry = crate::social::update_label(&st.app.instance, id, label).map_err(|e| e.status())?;
    Ok(Json(json!({"ok": true, "sticker": entry.public()})))
}

async fn api_social_sticker_delete(
    State(st): State<Arc<ConsoleState>>,
    Path(id): Path<u32>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let value = crate::social::delete(&st.app.instance, id).map_err(|e| e.status())?;
    Ok(Json(value))
}

async fn api_social_sticker_image(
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
        Err(error) => error.status().into_response(),
    }
}

async fn api_plugin_enable(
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

async fn api_plugin_remove(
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

async fn api_plugin_rollback(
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

async fn api_plugin_lock(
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

fn panel_call_grant(
    app: &Arc<App>,
    package_id: &str,
    feature: &str,
    worker: &crate::runtime::Worker,
    topic: &str,
) -> String {
    let live = app
        .satori
        .connections
        .read()
        .unwrap()
        .values()
        .find(|c| c.online.load(std::sync::atomic::Ordering::Relaxed))
        .map(|c| {
            (
                c.login_id.clone(),
                c.platform.clone(),
                c.adapter.clone(),
                c.self_id.clone(),
            )
        })
        .unwrap_or_else(|| {
            (
                String::new(),
                "console".into(),
                "console".into(),
                String::new(),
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
    })
}

async fn panel_cors_options() -> Response {
    let mut r = StatusCode::NO_CONTENT.into_response();
    add_panel_cors(&mut r);
    r
}

fn add_panel_cors(r: &mut Response) {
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

fn with_panel_cors<T: IntoResponse>(res: Result<T, (StatusCode, String)>) -> Response {
    let mut r = match res {
        Ok(v) => v.into_response(),
        Err(e) => e.into_response(),
    };
    add_panel_cors(&mut r);
    r
}

async fn api_panel_get(
    State(st): State<Arc<ConsoleState>>,
    Path((id, panel)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    with_panel_cors(panel_get_inner(&st, &id, &panel, &headers, &q).await)
}

async fn panel_get_inner(
    st: &Arc<ConsoleState>,
    id: &str,
    panel: &str,
    headers: &HeaderMap,
    q: &HashMap<String, String>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if !authorized(st, headers, q) {
        return Err(unauthorized());
    }
    let state = st.app.state.read().unwrap().clone();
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
        if decl.kind == "resource" {
            return Ok(Json(
                json!({"ok": true, "panel": decl, "data": {}, "resource": decl.resource}),
            ));
        }
        return Err((
            StatusCode::BAD_REQUEST,
            "feature is disabled or misconfigured".into(),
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

async fn api_panel_action(
    State(st): State<Arc<ConsoleState>>,
    Path((id, panel, action)): Path<(String, String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    with_panel_cors(panel_action_inner(&st, &id, &panel, &action, &headers, &q, body).await)
}

async fn panel_action_inner(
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
    let state = st.app.state.read().unwrap().clone();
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
            StatusCode::BAD_REQUEST,
            "feature is disabled or misconfigured".into(),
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

async fn api_panel_page(
    State(st): State<Arc<ConsoleState>>,
    Path((id, panel)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let mut resp = panel_page_inner(&st, &id, &panel, &headers, &q);
    add_panel_cors(&mut resp);
    resp
}

fn panel_page_inner(
    st: &Arc<ConsoleState>,
    id: &str,
    panel: &str,
    headers: &HeaderMap,
    q: &HashMap<String, String>,
) -> Response {
    if !authorized(st, headers, q) {
        return unauthorized().into_response();
    }
    let state = st.app.state.read().unwrap().clone();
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
    let host_esc = host_hdr.replace('"', "").replace('<', "");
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

async fn api_receipts(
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

async fn api_receipt_reconcile(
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

async fn api_receipt_retry(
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

async fn api_receipt_dismiss(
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

async fn api_receipt_dismiss_all(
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

async fn api_reconcile_all(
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

async fn api_receipts_dismiss_all(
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

async fn api_tasks(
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

async fn api_task_run(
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

async fn api_task_cancel(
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

async fn api_jobs(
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

async fn api_job_cancel(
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

async fn api_job_retry(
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

async fn api_trace(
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

async fn api_audit(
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

async fn api_install(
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

async fn api_update_check(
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

async fn api_update_apply(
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

async fn api_update_console(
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

async fn api_update_core(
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

async fn api_update_core_rollback(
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

async fn api_update_settings(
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

async fn api_help(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let include_disabled = q.get("all").is_some_and(|v| v == "1" || v == "true");
    let index = st.app.index();
    let cfg = st.app.config.read().unwrap().clone();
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
    Ok(Json(
        json!({"ok": true, "prefixes": cfg.command_prefix, "titles": cfg.command_prefix, "features": sections, "command_count": command_count}),
    ))
}

async fn api_logs(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return unauthorized().into_response();
    }
    let n = q
        .get("n")
        .or_else(|| q.get("limit"))
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(300)
        .clamp(1, 5000);
    let query = crate::configapi::LogsQuery {
        file: q.get("file").cloned(),
        limit: n,
        query: q.get("q").cloned().unwrap_or_default(),
        level: q.get("level").cloned().unwrap_or_default(),
    };
    let bytes = st.app.logs.query_bytes(&query);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes.as_ref().clone()))
        .unwrap_or_else(|_| {
            (StatusCode::INTERNAL_SERVER_ERROR, "logs encode failed").into_response()
        })
}

fn tail_new_logs(app: &App, offsets: &mut HashMap<String, u64>) -> Vec<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let dir = app.instance.logs_dir();
    let mut entries = Vec::new();
    let Ok(read) = std::fs::read_dir(&dir) else {
        return entries;
    };
    let mut files: Vec<(String, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?.to_string();
            (name.ends_with(".log") && !name.contains('/') && !name.contains('\\'))
                .then_some((name, path))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path) in files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let len = meta.len();
        let off = offsets.entry(name.clone()).or_insert(0);
        if len < *off {
            *off = 0;
        }
        if len <= *off {
            continue;
        }
        let Ok(mut file) = std::fs::File::open(&path) else {
            continue;
        };
        if file.seek(SeekFrom::Start(*off)).is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        let to_read = (len - *off).min(2 * 1024 * 1024) as usize;
        bytes.resize(to_read, 0);
        let Ok(n) = file.read(&mut bytes) else {
            continue;
        };
        bytes.truncate(n);
        let Some(last_nl) = bytes.iter().rposition(|b| *b == b'\n') else {
            continue;
        };
        let consumed = last_nl + 1;
        *off += consumed as u64;
        let text = String::from_utf8_lossy(&bytes[..consumed]);
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let clean = redact_log_line(line);
            let level = crate::configapi::line_level(&clean);
            entries.push(json!({"file": name, "level": level, "text": clean}));
            if entries.len() >= 500 {
                return entries;
            }
        }
    }
    entries
}

async fn api_logs_stream(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return unauthorized().into_response();
    }
    let app = st.app.clone();
    let mut offsets: HashMap<String, u64> = HashMap::new();
    if let Ok(read) = std::fs::read_dir(app.instance.logs_dir()) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.ends_with(".log") {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            offsets.insert(name, size);
        }
    }
    let state = (app, offsets, true, 0u64);
    let stream =
        futures_util::stream::unfold(state, |(app, mut offsets, first, tick)| async move {
            if !first {
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            }
            if app.shutdown.load(std::sync::atomic::Ordering::Relaxed) {
                return None;
            }
            let chunk = if first {
                "retry: 2000\n\nevent: ready\ndata: {\"ok\":true}\n\n".to_string()
            } else {
                let entries = tail_new_logs(&app, &mut offsets);
                if entries.is_empty() {
                    if tick % 15 == 14 {
                        ": keepalive\n\n".to_string()
                    } else {
                        String::new()
                    }
                } else {
                    format!("data: {}\n\n", json!({"entries": entries}))
                }
            };
            Some((
                Ok::<Bytes, std::io::Error>(Bytes::from(chunk)),
                (app, offsets, false, tick + 1),
            ))
        });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "stream failed").into_response())
}

async fn api_events(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let limit = q
        .get("n")
        .or_else(|| q.get("limit"))
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1000)
        .clamp(1, 5000);
    let after_id = q.get("after_id").and_then(|v| v.parse::<u64>().ok());
    let query = crate::eventlog::EventsQuery {
        limit,
        after_id,
        kind: q.get("kind").cloned().unwrap_or_default(),
        q: q.get("q").cloned().unwrap_or_default(),
        platform: q.get("platform").cloned().unwrap_or_default(),
        group: q.get("group").cloned().unwrap_or_default(),
    };
    Ok(Json(st.app.events.query(&query)))
}

async fn api_events_stream(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return unauthorized().into_response();
    }
    let app = st.app.clone();
    let rx = app.events.subscribe();
    let cursor = q
        .get("after_id")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or_else(|| app.events.latest_id());
    let ready = format!(
        "retry: 2000\n\nevent: ready\ndata: {}\n\n",
        json!({"ok": true, "latest_id": cursor})
    );
    let state = (app, rx, cursor, Some(Bytes::from(ready)));
    let stream =
        futures_util::stream::unfold(state, |(app, mut rx, mut cursor, first)| async move {
            if let Some(ready) = first {
                return Some((Ok::<Bytes, std::io::Error>(ready), (app, rx, cursor, None)));
            }
            let mut chunk: Option<String> = None;
            loop {
                if app.shutdown.load(std::sync::atomic::Ordering::Relaxed) {
                    return None;
                }
                match tokio::time::timeout(std::time::Duration::from_secs(15), rx.recv()).await {
                    Ok(Ok(event)) => {
                        let id = event.get("id").and_then(Value::as_u64).unwrap_or(0);
                        if id <= cursor {
                            continue;
                        }
                        cursor = id;
                        chunk = Some(format!("data: {}\n\n", json!({"events": [event]})));
                        break;
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                        let snap = app.events.query(&crate::eventlog::EventsQuery {
                            limit: 500,
                            after_id: Some(cursor),
                            kind: String::new(),
                            q: String::new(),
                            platform: String::new(),
                            group: String::new(),
                        });
                        let events = snap.get("events").cloned().unwrap_or_else(|| json!([]));
                        if let Some(id) = events
                            .as_array()
                            .and_then(|a| a.last())
                            .and_then(|e| e.get("id"))
                            .and_then(Value::as_u64)
                        {
                            cursor = id;
                        }
                        chunk = Some(format!("data: {}\n\n", json!({"events": events})));
                        break;
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => return None,
                    Err(_) => {
                        chunk = Some(": keepalive\n\n".to_string());
                        break;
                    }
                }
            }
            let bytes = Bytes::from(chunk.unwrap_or_default());
            Some((Ok::<Bytes, std::io::Error>(bytes), (app, rx, cursor, None)))
        });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "stream failed").into_response())
}

async fn api_power(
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

async fn api_doctor(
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

pub(crate) fn redact_log_line(line: &str) -> String {
    let lower = line.to_lowercase();
    if lower.contains("console ready") && lower.contains("://") {
        return "console ready at <redacted-url>".to_string();
    }
    if (lower.contains("api_key")
        || lower.contains("token")
        || lower.contains("password")
        || lower.contains("secret")
        || lower.contains("cookie"))
        && line.contains('=')
    {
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
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '&' || c == '#' || c == '"' || c == '\'')
            .unwrap_or(tail.len());
        out.push_str("***");
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn tail_logs(
    app: &App,
    cache: &std::sync::Mutex<HashMap<String, (u64, u128, Vec<(i64, String)>)>>,
    limit: usize,
) -> Vec<String> {
    // 增量尾部缓存：元数据（长度+mtime）未变的日志文件完全不打开；变更时只读末尾 64KB 并仅脱敏末尾 limit 行。
    let dir = app.instance.logs_dir();
    let limit = limit.clamp(1, 200);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut seen = std::collections::HashSet::new();
    let mut per_file: Vec<Vec<(i64, String)>> = Vec::new();
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("log") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let len = meta.len();
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = entry.file_name().to_string_lossy().to_string();
        seen.insert(key.clone());
        if let Some((clen, cmtime, lines)) = cache.get(&key) {
            if *clen == len && *cmtime == mtime_ns {
                per_file.push(lines.clone());
                continue;
            }
        }
        let chunk = (len.min(65536)) as usize;
        let mut parsed: Vec<(i64, String)> = Vec::new();
        if chunk > 0 {
            if let Ok(mut f) = std::fs::File::open(&path) {
                use std::io::{Read, Seek, SeekFrom};
                if f.seek(SeekFrom::End(-(chunk as i64))).is_ok() {
                    let mut buf = vec![0u8; chunk];
                    if let Ok(n) = f.read(&mut buf) {
                        let text = String::from_utf8_lossy(&buf[..n]);
                        let raw_lines: Vec<&str> =
                            text.lines().filter(|l| !l.trim().is_empty()).collect();
                        let start = raw_lines.len().saturating_sub(limit);
                        for l in &raw_lines[start..] {
                            let ts = l
                                .split_whitespace()
                                .next()
                                .filter(|t| t.len() >= 10 && t.bytes().all(|b| b.is_ascii_digit()))
                                .and_then(|t| t.parse::<i64>().ok())
                                .unwrap_or((mtime_ns / 1_000_000_000) as i64);
                            parsed.push((ts, redact_log_line(l)));
                        }
                    }
                }
            }
        }
        cache.insert(key, (len, mtime_ns, parsed.clone()));
        per_file.push(parsed);
    }
    cache.retain(|k, _| seen.contains(k));
    drop(cache);
    let mut all: Vec<(i64, String)> = Vec::new();
    for lines in per_file {
        all.extend(lines);
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let start = all.len().saturating_sub(limit);
    all[start..].iter().map(|(_, s)| s.clone()).collect()
}

async fn api_plugin_config_reset(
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

fn norm_search_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            'Ａ'..='Ｚ' => char::from_u32(c as u32 - 'Ａ' as u32 + 'a' as u32).unwrap_or(c),
            'ａ'..='ｚ' => char::from_u32(c as u32 - 'ａ' as u32 + 'a' as u32).unwrap_or(c),
            _ => c.to_ascii_lowercase(),
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn dir_item_from_raw(
    conn_platform: &str,
    login_id: &str,
    kind_hint: &str,
    raw: &Value,
) -> Option<Value> {
    let plat = if conn_platform == "wx" {
        "wechat"
    } else {
        conn_platform
    };
    let obj = raw.get("user").unwrap_or(raw);
    let id = obj
        .get("id")
        .or_else(|| raw.get("id"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        })
        .unwrap_or_default();
    if id.is_empty() {
        return None;
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            raw.get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            obj.get("nick")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(&id)
        .to_string();
    let nick = raw
        .get("nick")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("nick")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
        .to_string();
    let kind = if kind_hint == "group" {
        "group"
    } else if kind_hint == "private" {
        "private"
    } else if raw.get("type").and_then(Value::as_i64) == Some(0) || id.ends_with("@chatroom") {
        "group"
    } else {
        "private"
    };
    let target = format!("{plat}:{kind}:{id}");
    Some(json!({
        "id": id, "name": name, "nick": nick, "platform": plat, "kind": kind,
        "channel_id": id, "login_id": login_id, "target": target,
        "avatar": obj.get("avatar").or_else(|| raw.get("avatar")).cloned().unwrap_or(Value::Null),
        "member_count": raw.get("member_count").cloned().unwrap_or(Value::Null),
    }))
}

async fn fetch_platform_directory(
    app: &Arc<App>,
    login_id: &str,
    action: &str,
) -> (Vec<Value>, Option<String>) {
    let plat = app
        .satori
        .lookup_connection(login_id)
        .map(|c| c.platform.clone())
        .unwrap_or_else(|| "red".into());
    let is_wx = plat == "wechat";
    let method = match action {
        "groups" => "guild.list",
        "friends" => "friend.list",
        "recent" => {
            if is_wx {
                "internal/conversation.list"
            } else {
                "friend.list"
            }
        }
        _ => "friend.list",
    };
    let kind_hint = match action {
        "groups" => "group",
        "friends" => "private",
        _ => "",
    };
    let mut collected: Vec<Value> = Vec::new();
    let mut next = String::new();
    let mut last_err: Option<String> = None;
    for _page in 0..5 {
        let mut body = json!({"limit": 100});
        if !next.is_empty() {
            body["next"] = json!(next);
        }
        match app.satori.call_api(login_id, method, body).await {
            Ok(v) => {
                let arr = v
                    .get("data")
                    .and_then(Value::as_array)
                    .cloned()
                    .or_else(|| v.as_array().cloned())
                    .unwrap_or_default();
                for item in &arr {
                    if let Some(n) = dir_item_from_raw(&plat, login_id, kind_hint, item) {
                        if !collected.iter().any(|x| x.get("target") == n.get("target")) {
                            collected.push(n);
                        }
                    }
                }
                next = v
                    .get("next")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if next.is_empty() || arr.is_empty() {
                    break;
                }
            }
            Err(e) => {
                last_err = Some(e.message);
                break;
            }
        }
    }
    if collected.is_empty() {
        // 回退：本机消息库最近出现过的会话，保证断流/接口不支持时也能挑到最近群/会话
        let rows = app.db.query(
            "SELECT channel_id, group_id, MAX(timestamp) AS last FROM messages WHERE login_id = ? AND channel_id != '' GROUP BY channel_id ORDER BY last DESC LIMIT 300",
            &[crate::db::SqlVal::Text(login_id.to_string())],
        ).unwrap_or_default();
        for r in rows {
            let ch = r[0].as_str();
            let g = r[1].as_str();
            if action == "groups" && g.is_empty() {
                continue;
            }
            if action != "groups" && !g.is_empty() {
                continue;
            }
            let kind = if !g.is_empty() { "group" } else { "private" };
            let target = format!("{plat}:{kind}:{ch}");
            if !collected
                .iter()
                .any(|x| x.get("target") == Some(&json!(target)))
            {
                collected.push(json!({
                    "id": ch, "name": ch, "nick": "", "platform": plat, "kind": kind,
                    "channel_id": ch, "login_id": login_id, "target": target, "source": "history",
                }));
            }
        }
    }
    (collected, last_err)
}

async fn api_directory(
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

    let mut conns: Vec<(String, String)> = {
        let map = st.app.satori.connections.read().unwrap();
        map.values()
            .filter(|c| {
                (c.online.load(std::sync::atomic::Ordering::Relaxed)
                    || c.events_live.load(std::sync::atomic::Ordering::Relaxed))
                    && (req_login.is_empty() || c.login_id == req_login)
                    && (req_plat.is_empty() || c.platform == req_plat)
            })
            .map(|c| (c.login_id.clone(), c.platform.clone()))
            .collect()
    };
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
            let mut cache = st.directory_cache.lock().unwrap();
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
            let (fetched, err) = fetch_platform_directory(&st.app, login_id, action).await;
            if let Some(e) = err {
                failed.push(format!(
                    "{login_id}: {}",
                    crate::configapi::redact_toml_text(&e.chars().take(80).collect::<String>())
                ));
            }
            let indexed = Arc::new(index_directory(fetched));
            st.directory_cache.lock().unwrap().insert(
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

async fn api_avatar(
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
    let cached = {
        let cache = st.avatar_cache.lock().unwrap();
        cache
            .get(login_id)
            .filter(|entry| now - entry.at < 6 * 3600)
            .map(|entry| {
                (
                    entry.bytes.clone(),
                    entry.content_type.clone(),
                    entry.etag.clone(),
                )
            })
    };
    if let Some((bytes, content_type, etag)) = cached {
        if headers
            .get(header::IF_NONE_MATCH)
            .and_then(|v| v.to_str().ok())
            == Some(etag.as_str())
        {
            return (
                StatusCode::NOT_MODIFIED,
                [(header::ETAG, HeaderValue::from_str(&etag).unwrap())],
            )
                .into_response();
        }
        return (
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
            .into_response();
    }
    let avatar_url = st
        .app
        .satori
        .lookup_connection(login_id)
        .map(|conn| {
            conn.profile
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .avatar
                .clone()
        })
        .unwrap_or_default();
    if avatar_url.is_empty()
        || !(avatar_url.starts_with("http://") || avatar_url.starts_with("https://"))
    {
        return (StatusCode::NOT_FOUND, "avatar unavailable").into_response();
    }
    let fetched = st
        .app
        .satori
        .http
        .get(&avatar_url)
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await;
    let Ok(resp) = fetched else {
        return (StatusCode::BAD_GATEWAY, "avatar fetch failed").into_response();
    };
    if !resp.status().is_success() {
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
    st.avatar_cache.lock().unwrap().insert(
        login_id.to_string(),
        AvatarCache {
            bytes: arc,
            content_type: content_type.clone(),
            etag: etag.clone(),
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

fn target_str_of(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return Some(s.trim().to_string());
    }
    v.get("target").and_then(Value::as_str).map(str::to_string)
}

async fn validate_one_target(app: &Arc<App>, input: &Value) -> Value {
    let raw_label = target_str_of(input).unwrap_or_else(|| input.to_string());
    let default_plat = input
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("red");
    let parsed = if let Some(s) = input.as_str() {
        let s = s.trim();
        if s.starts_with("wxid_") || s.starts_with("gh_") {
            acumen_sdk::Target::new("wechat", "private", s)
        } else if s.ends_with("@chatroom") {
            acumen_sdk::Target::new("wechat", "group", s)
        } else {
            acumen_sdk::Target::parse(s, default_plat, "group")
        }
    } else {
        acumen_sdk::Target::from_value(input, default_plat, "group")
    };
    let Ok(target) = parsed else {
        return json!({"input": raw_label, "ok": false, "reachable": false, "code": "bad_target", "reason": "目标格式不对：支持群号、private:QQ号、平台:group:群号 或 平台:private:ID"});
    };
    // 查找连接
    let conn = if !target.login_id.is_empty() {
        app.satori.lookup_connection(&target.login_id)
    } else {
        app.satori.resolve_connection(&target.platform, "", "").ok()
    };
    let Some(conn) = conn else {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "not_connected", "reason": format!("平台 {} 当前没有在线连接", target.platform)});
    };
    let is_wx = crate::receipts::is_wechat_platform(&conn.platform, &conn.adapter);
    let bare_peer = if target.kind == "group" {
        target.channel_id.clone()
    } else {
        crate::receipts::strip_private_prefix(&target.channel_id).to_string()
    };
    let peer_is_wx = bare_peer.starts_with("wxid_")
        || bare_peer.starts_with("gh_")
        || bare_peer.ends_with("@chatroom");
    if peer_is_wx && !is_wx {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "platform_mismatch", "reason": "这是微信会话 ID，不能通过 QQ 连接发送；请选微信联系人或绑定微信账号"});
    }
    if !conn.online.load(std::sync::atomic::Ordering::Relaxed)
        && !conn.events_live.load(std::sync::atomic::Ordering::Relaxed)
    {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "not_connected", "reason": "该账号当前离线"});
    }

    if target.kind == "group" {
        let gid = bare_peer.trim_start_matches("group:").to_string();
        let g1 = app
            .satori
            .call_api(&conn.login_id, "guild.get", json!({"guild_id": gid}))
            .await;
        if let Ok(g) = g1 {
            if g.get("id").is_some() || g.pointer("/data/id").is_some() {
                let obj = if g.get("id").is_some() {
                    g
                } else {
                    g.get("data").cloned().unwrap_or(Value::Null)
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                return json!({"input": raw_label, "key": target.key(), "target": format!("{}:group:{}", conn.platform, gid), "ok": true, "reachable": true, "platform": conn.platform, "kind": "group", "channel_id": gid, "login_id": conn.login_id, "name": name, "label": if name.is_empty() { format!("群 {gid}") } else { format!("{name}（群 {gid}）") }});
            }
        }
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "group_not_found", "reason": format!("机器人不在群 {gid} 或该群不存在（未发送任何消息）")});
    }

    let peer = bare_peer
        .strip_prefix("user:")
        .unwrap_or(&bare_peer)
        .to_string();
    if peer.is_empty() {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "bad_target", "reason": "私聊缺少对方 ID"});
    }
    let ures = app
        .satori
        .call_api(&conn.login_id, "user.get", json!({"user_id": peer}))
        .await;
    if let Ok(u) = ures {
        let uo = if u.get("id").is_some() {
            u.clone()
        } else {
            u.get("data").cloned().unwrap_or(Value::Null)
        };
        if uo.get("id").is_some() {
            let name = uo
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| uo.get("nick").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let is_self = peer == conn.self_id;
            let label = if is_self {
                if is_wx {
                    format!("{name}（你自己的微信）")
                } else {
                    format!("{name}（你自己的 QQ 会话 {peer}）")
                }
            } else if name.is_empty() {
                format!("私聊 {peer}")
            } else {
                format!("{name}（私聊 {peer}）")
            };
            return json!({"input": raw_label, "key": target.key(), "target": format!("{}:private:{}", conn.platform, peer), "ok": true, "reachable": true, "platform": conn.platform, "kind": "private", "channel_id": peer, "login_id": conn.login_id, "name": name, "is_self": is_self, "label": label});
        }
    }
    // QQ 私聊兜底只读 channel.get private:<uin>
    if !is_wx {
        if let Ok(ch) = app
            .satori
            .call_api(
                &conn.login_id,
                "channel.get",
                json!({"channel_id": format!("private:{peer}")}),
            )
            .await
        {
            let ch = ch
                .get("data")
                .cloned()
                .filter(|v| v.is_object())
                .unwrap_or(ch);
            if ch.get("type").and_then(Value::as_i64) == Some(1) {
                let is_self = peer == conn.self_id;
                return json!({"input": raw_label, "key": target.key(), "target": format!("{}:private:{}", conn.platform, peer), "ok": true, "reachable": true, "platform": conn.platform, "kind": "private", "channel_id": peer, "login_id": conn.login_id, "is_self": is_self, "label": format!("QQ 私聊 {peer}")});
            }
        }
    }
    json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "user_not_found", "reason": format!("未找到可达私聊对象 {peer}（请确认是好友/会话存在；未发送任何消息）")})
}

async fn api_targets_validate(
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
        results.push(validate_one_target(&st.app, item).await);
    }
    let ok_count = results
        .iter()
        .filter(|r| r.get("ok").and_then(Value::as_bool) == Some(true))
        .count();
    Ok(Json(
        json!({"ok": true, "all_ok": ok_count == results.len(), "ok_count": ok_count, "results": results}),
    ))
}

fn detect_instance_kind(p: &std::path::Path) -> Option<&'static str> {
    if !p.is_dir() {
        return None;
    }
    if p.join("state/packages.json").exists()
        || p.join("data/acumen.db").exists()
        || p.join("data/acumen2.db").exists()
    {
        return Some("v2_or_v3");
    }
    if p.join("data/bot.db").exists() {
        return Some("v1");
    }
    None
}

async fn api_migrate_scan(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let mut paths: Vec<PathBuf> = vec![
        PathBuf::from(&home).join("dev/acumen"),
        PathBuf::from(&home).join("dev/acumen2"),
        PathBuf::from(&home).join("acumen-old"),
        PathBuf::from(&home).join("acumen2"),
        PathBuf::from(&home).join(".local/share/acumen2"),
    ];
    if let Some(extra) = body.get("paths").and_then(Value::as_array) {
        for e in extra.iter().filter_map(Value::as_str).take(20) {
            paths.push(PathBuf::from(e));
        }
    }
    paths.sort();
    paths.dedup();
    let cur_root = st.app.instance.root.clone();
    let mut found = Vec::new();
    for p in paths {
        let canon = p.canonicalize().unwrap_or(p.clone());
        let Some(kind) = detect_instance_kind(&canon) else {
            continue;
        };
        if canon == cur_root {
            // 当前运行实例本身也列出但标明，不作为源推荐
        }
        let is_current = canon == cur_root;
        let pids = crate::migrate_monolith::processes_under(&canon);
        let db = if canon.join("data/bot.db").exists() {
            canon.join("data/bot.db")
        } else if canon.join("data/acumen2.db").exists() {
            canon.join("data/acumen2.db")
        } else {
            canon.join("data/acumen.db")
        };
        let db_mb = std::fs::metadata(&db)
            .map(|m| m.len() / 1048576)
            .unwrap_or(0);
        let label = match kind {
            "v1" => "早期旧版实例（单体 bot.db 与 config.toml）",
            _ => "上一代插件包实例（packages.json）",
        };
        found.push(json!({
            "path": canon.to_string_lossy(), "kind": kind, "label": label,
            "is_current": is_current, "running": !pids.is_empty(), "pids_count": pids.len(),
            "db_size_mb": db_mb, "has_config": canon.join("config.toml").exists(),
        }));
    }
    Ok(Json(json!({"ok": true, "candidates": found})))
}

fn plan_kind_of_dir(from: &std::path::Path) -> bool {
    from.join("state/packages.json").exists()
        || from.join("data/acumen.db").exists()
        || from.join("data/acumen2.db").exists()
}

async fn api_migrate_plan(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let from = body
        .get("from")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "需要 from 旧实例目录".into()))?;
    let from_p = std::path::PathBuf::from(from)
        .canonicalize()
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("找不到目录 {from}: {e}")))?;
    let target_root = body
        .get("target_root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join("acumen-v3-new")
        });
    if target_root.canonicalize().unwrap_or(target_root.clone()) == from_p {
        return Err((
            StatusCode::BAD_REQUEST,
            "目标目录不能与旧实例目录相同".into(),
        ));
    }
    let inst = Instance::resolve(Some(&target_root.to_string_lossy()))
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    inst.init().map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let is_v2 = plan_kind_of_dir(&from_p);
    let kind_str = if is_v2 { "v2" } else { "v1" };
    let plan = if is_v2 {
        crate::migrate_packages::plan(&inst, &from_p).map_err(|e| (StatusCode::BAD_REQUEST, e))?
    } else {
        serde_json::to_value(
            crate::migrate_monolith::plan(&inst, &from_p)
                .map_err(|e| (StatusCode::BAD_REQUEST, e))?,
        )
        .unwrap_or_default()
    };
    let plan_id = plan
        .get("plan_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let conflicts = plan
        .get("conflicts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(Json(json!({
        "ok": true, "kind": kind_str, "is_v2": is_v2, "plan_id": plan_id,
        "from": from_p.to_string_lossy(), "target_root": inst.root.to_string_lossy(),
        "plan": plan, "conflicts": conflicts,
    })))
}

async fn api_migrate_apply(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    if body.get("confirm").and_then(Value::as_str) != Some("开始迁移") {
        return Err((
            StatusCode::CONFLICT,
            "confirmation text required: 开始迁移".into(),
        ));
    }
    let target_root = body
        .get("target_root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "需要 target_root 目标实例目录".into(),
            )
        })?;
    let plan_id = body
        .get("plan_id")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "需要有效 plan_id".into()))?;
    let inst = Instance::resolve(Some(target_root)).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let canon_target = inst.root.canonicalize().unwrap_or(inst.root.clone());
    let canon_cur = st
        .app
        .instance
        .root
        .canonicalize()
        .unwrap_or(st.app.instance.root.clone());
    if canon_target == canon_cur {
        return Err((StatusCode::BAD_REQUEST, "为保护正在运行的机器人，网页向导不会原地覆盖当前实例。请把数据迁移到一个新目录（预检与验证通过后，按指引一条命令切换服务），或使用命令行 acumen migrate。".into()));
    }
    let stop_old = body
        .get("stop_old")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let inst_run = inst.clone();
    let pid = plan_id.to_string();
    let result = tokio::task::spawn_blocking(move || -> Result<(Value, Value, bool), String> {
        let plan_path = inst_run
            .migration_dir()
            .join("plans")
            .join(format!("{pid}.json"));
        let is_v2 = std::fs::read_to_string(&plan_path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("kind").and_then(Value::as_str).map(|s| s == "v2"))
            .unwrap_or(false);
        let rep = if is_v2 {
            crate::migrate_packages::apply(&inst_run, &pid, stop_old)
        } else {
            crate::migrate_monolith::apply(&inst_run, &pid, stop_old)
        }?;
        let ver = if is_v2 {
            crate::migrate_packages::verify(&inst_run)
        } else {
            crate::migrate_monolith::verify(&inst_run)
        }?;
        Ok((rep, ver, is_v2))
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("迁移任务异常: {e}"),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("migrate.apply".into()),
            crate::db::SqlVal::Text(
                json!({"target_root": canon_target.to_string_lossy(), "plan_id": plan_id})
                    .to_string(),
            ),
        ],
    );
    Ok(Json(
        json!({"ok": result.1.get("ok").and_then(Value::as_bool).unwrap_or(false), "kind": if result.2 { "v2" } else { "v1" }, "apply": result.0, "verify": result.1}),
    ))
}

async fn api_migrate_rollback(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    if body.get("confirm").and_then(Value::as_str) != Some("确认回滚") {
        return Err((
            StatusCode::CONFLICT,
            "confirmation text required: 确认回滚".into(),
        ));
    }
    let target_root = body
        .get("target_root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "需要 target_root 目标实例目录".into(),
            )
        })?;
    let inst = Instance::resolve(Some(target_root)).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let canon_target = inst.root.canonicalize().unwrap_or(inst.root.clone());
    let canon_cur = st
        .app
        .instance
        .root
        .canonicalize()
        .unwrap_or(st.app.instance.root.clone());
    if canon_target == canon_cur {
        return Err((StatusCode::BAD_REQUEST, "为保护运行中的实例，不能在线回滚当前实例自身；请在停服状态下用命令行 acumen migrate --rollback。".into()));
    }
    let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
    let res = tokio::task::spawn_blocking(move || {
        let is_v2 = inst.state_dir().join("migration2.json").exists();
        if is_v2 {
            crate::migrate_packages::rollback(&inst, force)
        } else {
            crate::migrate_monolith::rollback(&inst, force)
        }
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "rollback": res})))
}
