#![allow(clippy::type_complexity, dead_code)]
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

mod config;
mod directory;
mod gallery;
mod jobs;
mod logs;
mod plugins;
mod receipts;
mod search;
mod state;
pub(crate) use config::*;
pub(crate) use directory::*;
pub(crate) use gallery::*;
pub(crate) use jobs::*;
pub(crate) use logs::*;
pub(crate) use plugins::*;
pub(crate) use receipts::*;
pub(crate) use search::*;
pub(crate) use state::*;

const FALLBACK_HTML: &str = r###"<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>知微控制台</title><style>body{font-family:system-ui,sans-serif;background:#f4f4f2;color:#101012;padding:28px;line-height:1.6;display:flex;justify-content:center}main{max-width:520px}.card{background:#fff;border:1px solid #e7e7e3;border-radius:18px;padding:22px}.logo{display:block;width:56px;height:56px;border-radius:14px;margin-bottom:12px}code{background:#f0f0ed;padding:2px 6px;border-radius:6px;color:#101012}h1{color:#101012;margin:0 0 8px;font-size:1.4rem}p{color:#4e4e55}</style><main><div class="card"><svg class="logo" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="acumen-bg" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#273443"/><stop offset=".52" stop-color="#16232d"/><stop offset="1" stop-color="#0a1118"/></linearGradient><radialGradient id="acumen-glow" cx=".79" cy=".12" r=".76"><stop stop-color="#5eead4" stop-opacity=".34"/><stop offset=".48" stop-color="#34d399" stop-opacity=".11"/><stop offset="1" stop-color="#34d399" stop-opacity="0"/></radialGradient><radialGradient id="acumen-halo" cx=".5" cy=".57" r=".34"><stop stop-color="#6ee7b7" stop-opacity=".24"/><stop offset="1" stop-color="#6ee7b7" stop-opacity="0"/></radialGradient><linearGradient id="acumen-seed" x1="0" y1="1" x2="1" y2="0"><stop stop-color="#10b981"/><stop offset=".56" stop-color="#34d399"/><stop offset="1" stop-color="#a7f3d0"/></linearGradient></defs><rect width="64" height="64" rx="15" fill="url(#acumen-bg)"/><rect width="64" height="64" rx="15" fill="url(#acumen-glow)"/><rect width="64" height="64" rx="15" fill="url(#acumen-halo)"/><g transform="translate(32 32) scale(1.0000) translate(-32 -32)"><path d="M13.1 33.7C17.7 25.5 24.1 21.2 32 21.2C39.9 21.2 46.3 25.5 50.9 33.7C46.3 41.9 39.9 46.1 32 46.1C24.1 46.1 17.7 41.9 13.1 33.7Z" fill="none" stroke="#FAFAFA" stroke-width="4.1" stroke-linecap="round" stroke-linejoin="round"/><circle cx="32" cy="33.8" r="10.1" fill="url(#acumen-halo)"/><circle cx="32" cy="33.8" r="6.25" fill="url(#acumen-seed)"/><path d="M34.4 21.5C34.8 16.9 38.2 13.4 43.4 12.7C42.9 17.6 39.8 21 34.4 21.5Z" fill="url(#acumen-seed)"/><path d="M34.9 22.2C33.6 18.9 34 15.8 36.1 13.1C38 16 37.8 19.8 34.9 22.2Z" fill="url(#acumen-seed)"/><path d="M27.4 31.1C29.2 29.4 31 29 32.8 29.6" fill="none" stroke="#ECFDF5" stroke-width="1.35" stroke-linecap="round" opacity=".55"/><path d="M35.9 31.8l.45 1.15 1.15.45-1.15.45-.45 1.15-.45-1.15-1.15-.45 1.15-.45Z" fill="#ecfdf5" opacity=".72"/></g><rect x=".5" y=".5" width="63" height="63" rx="14.5" fill="none" stroke="#FFFFFF" stroke-opacity=".14"/></svg><h1>知微控制台</h1><p>控制台界面资源还没有安装，或签名校验未通过；机器人核心仍在正常运行。</p><p>可以稍后刷新重试，或在命令行运行 <code>acumen assets install --src &lt;目录&gt;</code> 安装已签名的控制台资源。</p></div></main></html>"###;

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

#[derive(Clone)]
struct AssetBlob {
    raw: Arc<Vec<u8>>,
    gz: Option<Arc<Vec<u8>>>,
    etag: String,
    compressible: bool,
}

pub struct Assets {
    dev_dir: Option<PathBuf>,
    cache: RwLock<HashMap<String, Arc<AssetBlob>>>,
    signed: Option<Instance>,
    bundle_sig: std::sync::Mutex<(u64, u64)>,
}

fn compressible_asset(path: &str) -> bool {
    matches!(
        path.rsplit('.').next().unwrap_or(""),
        "html" | "css" | "js" | "mjs" | "json" | "webmanifest" | "svg" | "ico"
    )
}

impl Assets {
    pub fn load(instance: &Instance, cfg: &crate::config::ConsoleConfig) -> Self {
        if let Some(dir) = cfg.dev_assets.as_deref().map(PathBuf::from)
            && dir.is_dir()
        {
            return Self {
                dev_dir: Some(dir),
                cache: RwLock::new(HashMap::new()),
                signed: None,
                bundle_sig: std::sync::Mutex::new((0, 0)),
            };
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

    fn load_signed(instance: &Instance) -> Option<HashMap<String, Arc<AssetBlob>>> {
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
        let mut raw: HashMap<String, (Arc<Vec<u8>>, String)> = HashMap::new();
        for entry in &bundle.files {
            if !acumen_proto::safe_relative_path(&entry.path) {
                return None;
            }
            let bytes = std::fs::read(dir.join(&entry.path)).ok()?;
            if bytes.len() as u64 != entry.size || crate::util::sha256_hex(&bytes) != entry.sha256 {
                return None;
            }
            let etag = format!("\"{}\"", &entry.sha256[..entry.sha256.len().min(24)]);
            raw.insert(entry.path.clone(), (Arc::new(bytes), etag));
        }
        let mut cache = HashMap::new();
        for (path, (bytes, etag)) in &raw {
            if path.ends_with(".gz") {
                continue;
            }
            let gz = raw.get(&format!("{path}.gz")).map(|(b, _)| b.clone());
            cache.insert(
                path.clone(),
                Arc::new(AssetBlob {
                    raw: bytes.clone(),
                    gz,
                    etag: etag.clone(),
                    compressible: compressible_asset(path),
                }),
            );
        }
        Some(cache)
    }

    fn get_blob(&self, path: &str) -> Option<Arc<AssetBlob>> {
        let path = if path.is_empty() { "index.html" } else { path };
        if !acumen_proto::safe_relative_path(path) || path.ends_with(".gz") {
            return None;
        }
        if let Some(dir) = &self.dev_dir {
            let bytes = std::fs::read(dir.join(path)).ok()?;
            let etag = state_etag(&bytes);
            return Some(Arc::new(AssetBlob {
                raw: Arc::new(bytes),
                gz: None,
                etag,
                compressible: compressible_asset(path),
            }));
        }
        if let Some(instance) = &self.signed {
            let sig = crate::app::file_sig(&instance.resources_dir().join("console/bundle.json"));
            let changed = { *self.bundle_sig.lock().unwrap_or_else(|e| e.into_inner()) != sig };
            if changed {
                *self.bundle_sig.lock().unwrap_or_else(|e| e.into_inner()) = sig;
                if let Some(new_cache) = Self::load_signed(instance) {
                    *self.cache.write().unwrap_or_else(|e| e.into_inner()) = new_cache;
                }
            }
        }
        self.cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(path)
            .cloned()
    }

    pub fn get(&self, path: &str) -> Option<Arc<Vec<u8>>> {
        self.get_blob(path).map(|b| b.raw.clone())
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
    plugins_cache: std::sync::Mutex<Option<(u64, u64, (u64, u64), Value)>>,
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

#[derive(Clone)]
struct AvatarCache {
    bytes: Arc<Vec<u8>>,
    content_type: String,
    etag: String,
    source_url: String,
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
    let cfg = app
        .config
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .console
        .clone();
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
        plugins_cache: std::sync::Mutex::new(None),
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
        .route("/api/cache/clear", post(api_cache_clear))
        .route("/api/plugins/{id}/config", post(api_plugin_config))
        .route(
            "/api/plugins/{id}/config/sync-field",
            post(api_plugin_config_sync_field),
        )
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
        .route("/api/plugins/batch", post(api_plugin_batch))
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
    if let Some(value) = headers.get("authorization").and_then(|v| v.to_str().ok())
        && value
            .strip_prefix("Bearer ")
            .is_some_and(|t| t == state.token)
    {
        return true;
    }
    if let Some(cookie) = headers.get("cookie").and_then(|v| v.to_str().ok())
        && cookie
            .split(';')
            .any(|part| part.trim() == format!("acumen_token={}", state.token))
    {
        return true;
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
    if let Some((cached_gen, at, value)) = st
        .doctor_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        && *cached_gen == generation
        && now - *at < 300
    {
        return value.clone();
    }
    let value = crate::doctor::report(&st.app.instance);
    *st.doctor_cache.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((generation, now, value.clone()));
    value
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("gzip"))
}

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| {
            raw.split(',').any(|part| {
                let t = part.trim();
                t == "*" || t == etag || t.strip_prefix("W/").map(str::trim) == Some(etag)
            })
        })
}

pub(super) fn gzip_if_accepted(headers: &HeaderMap, bytes: Vec<u8>) -> (Vec<u8>, bool) {
    if bytes.len() < 1024 || !accepts_gzip(headers) {
        return (bytes, false);
    }
    use std::io::Write as _;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(4));
    if enc.write_all(&bytes).is_ok()
        && let Ok(gz) = enc.finish()
        && gz.len() < bytes.len()
    {
        return (gz, true);
    }
    (bytes, false)
}

pub(super) fn bytes_response(
    headers: &HeaderMap,
    bytes: Vec<u8>,
    content_type: &'static str,
    cache_control: &'static str,
) -> Response {
    let (body, encoded) = gzip_if_accepted(headers, bytes);
    let len = body.len();
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, cache_control)
        .header(header::CONTENT_LENGTH, len)
        .header(header::VARY, "Accept-Encoding");
    if encoded {
        builder = builder.header(header::CONTENT_ENCODING, "gzip");
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub(super) fn json_gzip_response(
    headers: &HeaderMap,
    value: &Value,
    cache_control: &'static str,
) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => bytes_response(headers, bytes, "application/json", cache_control),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn serve_asset(st: &ConsoleState, path: &str, headers: &HeaderMap) -> Response {
    let path = if path.is_empty() { "index.html" } else { path };
    let dev = st.assets.dev_dir.is_some();
    let is_index = path == "index.html";
    match st.assets.get_blob(path) {
        Some(blob) => {
            let cache_control = if dev || is_index {
                "no-store"
            } else if path == "manifest.webmanifest" || path.ends_with(".webmanifest") {
                "private, no-cache"
            } else {
                "private, max-age=31536000, immutable"
            };
            let use_gz = !dev
                && blob.gz.is_some()
                && (blob.compressible || path.ends_with(".webmanifest"))
                && accepts_gzip(headers);
            let mut builder = Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, mime_for(path))
                .header(header::CACHE_CONTROL, cache_control)
                .header(header::ETAG, &blob.etag)
                .header(header::VARY, "Accept-Encoding");
            if !dev && !is_index && etag_matches(headers, &blob.etag) {
                return builder
                    .status(StatusCode::NOT_MODIFIED)
                    .body(Body::empty())
                    .unwrap_or_else(|_| StatusCode::NOT_MODIFIED.into_response());
            }
            let bytes = if use_gz {
                builder = builder.header(header::CONTENT_ENCODING, "gzip");
                blob.gz
                    .as_ref()
                    .map(|b| b.as_ref().clone())
                    .unwrap_or_else(|| blob.raw.as_ref().clone())
            } else {
                blob.raw.as_ref().clone()
            };
            builder
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        None if is_index || path.is_empty() => (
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
    if q.get("t").is_some_and(|t| t == &st.token)
        && let Ok(value) = HeaderValue::from_str(&format!(
            "acumen_token={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000",
            st.token
        ))
    {
        resp.headers_mut().insert(header::SET_COOKIE, value);
    }
}

async fn root_asset(
    State(st): State<Arc<ConsoleState>>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let mut resp = serve_asset(&st, "index.html", &headers);
    set_auth_cookie(&mut resp, &st, &q);
    resp
}

async fn favicon_asset(State(st): State<Arc<ConsoleState>>, headers: HeaderMap) -> Response {
    let resp = serve_asset(&st, "icon.svg", &headers);
    if resp.status() == StatusCode::NOT_FOUND {
        StatusCode::NO_CONTENT.into_response()
    } else {
        resp
    }
}

async fn static_asset(
    State(st): State<Arc<ConsoleState>>,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let path = path.trim_start_matches('/');
    let mut resp = serve_asset(&st, path, &headers);
    if path == "index.html" {
        set_auth_cookie(&mut resp, &st, &q);
    }
    resp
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

fn theme_file(st: &ConsoleState) -> PathBuf {
    st.app.instance.state_dir().join("console-theme.json")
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
