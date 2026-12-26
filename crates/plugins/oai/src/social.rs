//! 共享群聊记忆：表情库提示/工具与头像视觉描述（OAI 侧）。
//!
//! 表情库本体由宿主维护（data/social/stickers），ambient 与 oai 共用。这里负责给 oai 房间
//! 注入可用的表情清单、提供 sticker 工具（看库/贴图/偷图/改名）以及 satori_action 的表情部件。
//! 头像描述按账号缓存（data/oai/social/avatars.json），内容摘要没变就不重复调用视觉模型。

use acumen_proto::ProtoError;
use acumen_sdk::{JobEnvelope, PluginContext};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::state::OaiCfg;

const AVATAR_TTL_SECONDS: i64 = 6 * 3600;
const AVATAR_CHARS: usize = 60;
const AVATAR_MAX_BYTES: usize = 5 * 1024 * 1024;
const AVATAR_EDGE: u32 = 512;
const STICKER_EDGE: u32 = 768;
const STICKER_LABEL_CHARS: usize = 24;
const STICKER_MAX_DOWNLOAD: usize = 5 * 1024 * 1024;
const AVATAR_RUBRIC: &str = "这是某个 QQ 用户的头像。用一句不超过 30 字的话描述它长什么样，让没见过的人能想象出来：画的是什么、什么风格、主色调。只描述看得见的东西，看不清就说看不清，不要猜它象征什么，不要加任何前缀或标点之外的修饰。";
const STICKER_RUBRIC: &str = "这是群聊里的一张表情包或图片。用一句不超过 20 个字的中文描述画面主体、表情或情绪，适合当作收藏标签，方便以后按内容挑图（例如「猫猫捂嘴笑」「无语凝噎」）。只输出这一句，不要引号、序号或解释。";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct AvatarEntry {
    url: String,
    digest: String,
    note: String,
    checked_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct AvatarCache {
    #[serde(default)]
    entries: HashMap<String, AvatarEntry>,
}

pub struct AvatarNote {
    pub note: String,
    pub cached: bool,
    pub digest: String,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct VisionEntry {
    note: String,
    checked_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct VisionCache {
    entries: HashMap<String, VisionEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct VisionUsage {
    day: String,
    calls: u32,
    stickers: u32,
    avatars: u32,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// 跨 worker 进程的视觉单飞锁（文件锁）：避免并发重复调用视觉模型、预算丢更新，也保护缓存文件。
struct VisionFileLock {
    path: PathBuf,
}

impl Drop for VisionFileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

async fn acquire_vision_lock(ctx: &PluginContext) -> Result<VisionFileLock, String> {
    let dir = ctx.data_dir().join("social").join("locks");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建视觉锁目录失败：{e}"))?;
    let path = dir.join("vision.lock");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        if let Ok(meta) = std::fs::metadata(&path) {
            if meta
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(120))
            {
                let _ = std::fs::remove_file(&path);
            }
        }
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write as _;
                let _ = write!(
                    file,
                    "{} {}",
                    std::process::id(),
                    chrono::Utc::now().timestamp()
                );
                return Ok(VisionFileLock { path });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if tokio::time::Instant::now() >= deadline {
                    return Err("视觉任务排队中，稍后重试".into());
                }
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            }
            Err(error) => return Err(format!("创建视觉锁失败：{error}")),
        }
    }
}

fn social_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn cache_path(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir().join("social").join("avatars.json")
}

fn vision_cache_path(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir().join("social").join("vision.json")
}

fn usage_path(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir().join("social").join("usage.json")
}

fn bj_today() -> String {
    chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
        .format("%Y-%m-%d")
        .to_string()
}

fn load_vision_cache(ctx: &PluginContext) -> VisionCache {
    std::fs::read_to_string(vision_cache_path(ctx))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write_private_json<T: Serialize>(path: &PathBuf, value: &T, what: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {what} dir: {e}"))?;
    }
    let body = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, &body).map_err(|e| format!("write {what}: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("rename {what}: {e}"))
}

fn load_usage(ctx: &PluginContext) -> VisionUsage {
    std::fs::read_to_string(usage_path(ctx))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// 视觉模型调用预算：表情打标与头像描述共用一份每日额度，按北京时间零点翻篇，缓存命中不扣。
fn consume_vision_budget(ctx: &PluginContext, cfg: &OaiCfg, kind: &str) -> Result<(), String> {
    if !cfg.vision_enabled {
        return Err("视觉描述已关闭".into());
    }
    let _guard = social_lock().lock().map_err(|_| "视觉缓存锁异常")?;
    let mut usage = load_usage(ctx);
    let today = bj_today();
    if usage.day != today {
        usage.day = today;
        usage.calls = 0;
        usage.stickers = 0;
        usage.avatars = 0;
    }
    if cfg.vision_daily_limit > 0 && usage.calls >= cfg.vision_daily_limit {
        return Err(format!(
            "今日视觉额度已用完（{} 次）",
            cfg.vision_daily_limit
        ));
    }
    usage.calls = usage.calls.saturating_add(1);
    if kind == "avatar" {
        usage.avatars = usage.avatars.saturating_add(1);
    } else {
        usage.stickers = usage.stickers.saturating_add(1);
    }
    write_private_json(&usage_path(ctx), &usage, "vision usage")?;
    Ok(())
}

/// 读取内容摘要对应的视觉缓存（同一张图/头像在 TTL 内不重复调用模型）。
fn vision_cache_get(ctx: &PluginContext, key: &str, ttl_seconds: i64) -> Option<String> {
    let _guard = social_lock().lock().ok()?;
    let cache = load_vision_cache(ctx);
    let entry = cache.entries.get(key)?;
    if entry.note.trim().is_empty() {
        return None;
    }
    if chrono::Utc::now().timestamp() - entry.checked_at > ttl_seconds {
        return None;
    }
    Some(entry.note.clone())
}

fn vision_cache_put(ctx: &PluginContext, key: &str, note: &str) {
    let Ok(_guard) = social_lock().lock() else {
        return;
    };
    let mut cache = load_vision_cache(ctx);
    cache.entries.insert(
        key.to_string(),
        VisionEntry {
            note: note.to_string(),
            checked_at: chrono::Utc::now().timestamp(),
        },
    );
    if cache.entries.len() > 800 {
        let now = chrono::Utc::now().timestamp();
        cache.entries.retain(|_, e| now - e.checked_at < 30 * 86400);
        if cache.entries.len() > 800 {
            let mut older: Vec<(String, i64)> = cache
                .entries
                .iter()
                .map(|(k, v)| (k.clone(), v.checked_at))
                .collect();
            older.sort_by_key(|(_, t)| *t);
            for (k, _) in older.into_iter().take(cache.entries.len() - 600) {
                cache.entries.remove(&k);
            }
        }
    }
    if let Err(error) = write_private_json(&vision_cache_path(ctx), &cache, "vision cache") {
        eprintln!("oai vision cache save failed: {error}");
    }
}

fn vision_failures() -> &'static Mutex<HashMap<String, (i64, String)>> {
    static FAILS: OnceLock<Mutex<HashMap<String, (i64, String)>>> = OnceLock::new();
    FAILS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn recent_vision_failure(key: &str) -> Option<String> {
    let map = vision_failures().lock().ok()?;
    let (at, message) = map.get(key)?;
    if chrono::Utc::now().timestamp() - *at < 600 {
        Some(message.clone())
    } else {
        None
    }
}

fn note_vision_failure(key: &str, message: &str) {
    if let Ok(mut map) = vision_failures().lock() {
        let now = chrono::Utc::now().timestamp();
        map.insert(key.to_string(), (now, message.to_string()));
        if map.len() > 200 {
            map.retain(|_, (at, _)| now - *at < 3600);
        }
    }
}

fn clear_vision_failure(key: &str) {
    if let Ok(mut map) = vision_failures().lock() {
        map.remove(key);
    }
}

fn load_cache(ctx: &PluginContext) -> AvatarCache {
    std::fs::read_to_string(cache_path(ctx))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_cache(ctx: &PluginContext, cache: &AvatarCache) -> Result<(), String> {
    let path = cache_path(ctx);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create avatar dir: {e}"))?;
    }
    let body = serde_json::to_vec_pretty(cache).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, &body).map_err(|e| format!("write avatar cache: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename avatar cache: {e}"))
}

pub fn trim_note(raw: &str) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .trim_start_matches(['-', '*', '·', '•', '「', '"', '\'', '“'])
        .trim_end_matches(['」', '"', '\'', '”'])
        .trim();
    line.chars().take(AVATAR_CHARS).collect()
}

fn image_data_url(bytes: &[u8], edge: u32, what: &str) -> Result<String, String> {
    let mut img = image::load_from_memory(bytes).map_err(|e| format!("{what}图片无法解码：{e}"))?;
    if img.width() > edge || img.height() > edge {
        img = img.thumbnail(edge, edge);
    }
    let rgb = img.to_rgb8();
    let mut png = Cursor::new(Vec::new());
    {
        use image::ImageEncoder as _;
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| format!("{what}转码失败：{e}"))?;
    }
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    ))
}

/// 视觉描述选模型：显式配置的 vision_model 优先，其次调用方指定，最后沿用全局默认模型。
pub fn resolve_vision_model(ctx: &PluginContext, cfg: &OaiCfg, requested: &str) -> String {
    if !cfg.vision_model.trim().is_empty() {
        return cfg.vision_model.trim().to_string();
    }
    if !requested.trim().is_empty() {
        return requested.trim().to_string();
    }
    let stored = {
        let _guard = crate::state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::state::load(ctx)
    };
    crate::state::effective_default_model(cfg, &stored)
}

fn fallback(old_note: &str, warning: String) -> Result<AvatarNote, String> {
    if old_note.is_empty() {
        Err(warning)
    } else {
        Ok(AvatarNote {
            note: old_note.to_string(),
            cached: true,
            digest: String::new(),
            warning: Some(warning),
        })
    }
}

fn failures() -> &'static Mutex<HashMap<String, (i64, String)>> {
    static FAILURES: OnceLock<Mutex<HashMap<String, (i64, String)>>> = OnceLock::new();
    FAILURES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clear_failure(key: &str) {
    if let Ok(mut map) = failures().lock() {
        map.remove(key);
    }
}

fn failed(key: &str, old_note: &str, now: i64, warning: String) -> Result<AvatarNote, String> {
    if let Ok(mut map) = failures().lock() {
        map.insert(key.to_string(), (now, warning.clone()));
        if map.len() > 200 {
            map.retain(|_, (at, _)| now - *at < 3600);
        }
    }
    fallback(old_note, warning)
}

/// 取（必要时生成）某个账号的头像描述。缓存按 key（platform:self_id）存，内容摘要不变不重复看。
pub async fn avatar_note(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    key: &str,
    url: &str,
    model: &str,
) -> Result<AvatarNote, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("头像缓存键不能为空".into());
    }
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("头像地址不是 http(s)".into());
    }
    let now = chrono::Utc::now().timestamp();
    let mut old_note = String::new();
    {
        let _guard = social_lock().lock().map_err(|_| "头像缓存锁异常")?;
        let cache = load_cache(ctx);
        if let Some(entry) = cache.entries.get(key) {
            old_note = entry.note.clone();
            if entry.url == url
                && !entry.note.is_empty()
                && now - entry.checked_at < AVATAR_TTL_SECONDS
            {
                clear_failure(key);
                return Ok(AvatarNote {
                    note: entry.note.clone(),
                    cached: true,
                    digest: entry.digest.clone(),
                    warning: None,
                });
            }
        }
    }
    if let Ok(map) = failures().lock() {
        if let Some((at, message)) = map.get(key) {
            if now - *at < 600 {
                return fallback(&old_note, format!("{message}（稍后重试）"));
            }
        }
    }
    let bytes =
        match crate::fetch::download_bytes(ctx, url, "avatar", AVATAR_MAX_BYTES, 20_000).await {
            Ok(bytes) => bytes,
            Err(error) => return failed(key, &old_note, now, format!("下载头像失败：{error}")),
        };
    let digest = sha256_hex(&bytes);
    let vision_key = format!("avatar:{digest}");
    let ttl = cfg.vision_ttl_hours as i64 * 3600;
    let _vision_guard = match acquire_vision_lock(ctx).await {
        Ok(guard) => guard,
        Err(error) => return failed(key, &old_note, now, error),
    };
    {
        let _guard = social_lock().lock().map_err(|_| "头像缓存锁异常")?;
        let mut cache = load_cache(ctx);
        if let Some(entry) = cache.entries.get(key) {
            if entry.digest == digest && !entry.note.is_empty() {
                let note = entry.note.clone();
                if let Some(entry) = cache.entries.get_mut(key) {
                    entry.url = url.to_string();
                    entry.checked_at = now;
                }
                let _ = save_cache(ctx, &cache);
                clear_failure(key);
                return Ok(AvatarNote {
                    note,
                    cached: true,
                    digest,
                    warning: None,
                });
            }
        }
    }
    if let Some(note) = vision_cache_get(ctx, &vision_key, ttl) {
        let _guard = social_lock().lock().map_err(|_| "头像缓存锁异常")?;
        let mut cache = load_cache(ctx);
        cache.entries.insert(
            key.to_string(),
            AvatarEntry {
                url: url.to_string(),
                digest: digest.clone(),
                note: note.clone(),
                checked_at: now,
            },
        );
        let _ = save_cache(ctx, &cache);
        clear_failure(key);
        return Ok(AvatarNote {
            note,
            cached: true,
            digest,
            warning: None,
        });
    }
    let model = resolve_vision_model(ctx, cfg, model);
    if model.is_empty() {
        return failed(key, &old_note, now, "未配置头像描述模型".into());
    }
    if let Err(error) = consume_vision_budget(ctx, cfg, "avatar") {
        return failed(key, &old_note, now, error);
    }
    let data_url = match tokio::task::spawn_blocking(move || {
        image_data_url(&bytes, AVATAR_EDGE, "头像")
    })
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return failed(key, &old_note, now, e),
        Err(e) => return failed(key, &old_note, now, format!("头像转码失败：{e}")),
    };
    let messages = json!([
        {"role": "system", "content": AVATAR_RUBRIC},
        {"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": data_url}},
            {"type": "text", "text": "这张头像长什么样？"}
        ]}
    ]);
    let params =
        json!({"model": model, "messages": messages, "thinking": "off", "max_tokens": 120});
    let raw = match tokio::time::timeout(
        std::time::Duration::from_secs(25),
        crate::state::complete(ctx, params),
    )
    .await
    {
        Ok(Ok(value)) => value
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        Ok(Err(error)) => return failed(key, &old_note, now, format!("看头像失败：{error}")),
        Err(_) => return failed(key, &old_note, now, "看头像超时".into()),
    };
    let note = trim_note(&raw);
    if note.is_empty() {
        return failed(key, &old_note, now, "模型没有给出头像描述".into());
    }
    {
        let _guard = social_lock().lock().map_err(|_| "头像缓存锁异常")?;
        let mut cache = load_cache(ctx);
        cache.entries.insert(
            key.to_string(),
            AvatarEntry {
                url: url.to_string(),
                digest: digest.clone(),
                note: note.clone(),
                checked_at: now,
            },
        );
        if let Err(error) = save_cache(ctx, &cache) {
            ctx.log("warn", &format!("保存头像描述失败：{error}"));
        }
    }
    vision_cache_put(ctx, &vision_key, &note);
    clear_failure(key);
    Ok(AvatarNote {
        note,
        cached: false,
        digest,
        warning: None,
    })
}

/// oai 服务方法：ambient 或其它插件传入头像地址、缓存键与模型，换回一句话描述。
pub async fn service_avatar(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    params: Value,
) -> Result<Value, ProtoError> {
    let url = params
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if url.is_empty() {
        return Err(ProtoError::new("bad_params", "url required"));
    }
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("url:{url}"));
    let requested = params.get("model").and_then(Value::as_str).unwrap_or("");
    let model = resolve_vision_model(ctx, cfg, requested);
    match avatar_note(ctx, cfg, &key, url, &model).await {
        Ok(note) => Ok(json!({
            "ok": true, "note": note.note, "cached": note.cached, "digest": note.digest, "warning": note.warning,
        })),
        // 看不成就先空着：不把服务调用标成失败，避免宿主日志记 error 或 ambient 反复重试。
        Err(error) => {
            ctx.log("debug", &format!("头像描述暂不可用：{error}"));
            Ok(json!({"ok": false, "note": "", "cached": false, "digest": "", "warning": error}))
        }
    }
}

fn clean_vision_label(raw: &str) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .trim_matches(|c| matches!(c, '"' | '\'' | '「' | '」' | '“' | '”' | '`' | '*' | '-'));
    line.trim().chars().take(STICKER_LABEL_CHARS).collect()
}

async fn host_auto_label(
    ctx: &PluginContext,
    id: u32,
    digest: &str,
    label: &str,
    force: bool,
) -> Result<(String, bool), String> {
    let value = ctx
        .call_timeout(
            "sticker_auto_label",
            json!({
                "id": id, "digest": digest, "label": label, "force": force,
            }),
            8_000,
        )
        .await
        .map_err(|e| format!("写入表情标签失败：{}", e.message))?;
    let updated = value.get("sticker").cloned().unwrap_or(json!({}));
    let changed = value
        .get("changed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let final_label = updated
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or(label)
        .to_string();
    Ok((final_label, changed))
}

/// 给一张共享表情自动写视觉标签：按内容摘要缓存，预算按天限额，人工改过的名字不动。
pub async fn vision_sticker(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    id: u32,
    force: bool,
    model: &str,
) -> Result<Value, String> {
    let _vision_guard = acquire_vision_lock(ctx).await?;
    let entries = sticker_entries(ctx).await?;
    let entry = entries
        .iter()
        .find(|e| e.get("id").and_then(Value::as_u64) == Some(id as u64))
        .cloned()
        .ok_or_else(|| format!("表情 #{id} 不存在"))?;
    let digest = entry
        .get("digest")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let label_auto = entry
        .get("label_auto")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let current_label = entry
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let vision_at = entry.get("vision_at").and_then(Value::as_i64).unwrap_or(0);
    if !label_auto && !force {
        return Ok(
            json!({"ok": true, "id": id, "skipped": "manual", "label": current_label, "cached": false}),
        );
    }
    let now = chrono::Utc::now().timestamp();
    let ttl = cfg.vision_ttl_hours as i64 * 3600;
    if !force && vision_at > 0 && now - vision_at < ttl {
        return Ok(
            json!({"ok": true, "id": id, "skipped": "fresh", "label": current_label, "cached": true}),
        );
    }
    let cache_key = if digest.is_empty() {
        format!(
            "sticker-file:{}",
            entry.get("file").and_then(Value::as_str).unwrap_or("")
        )
    } else {
        format!("sticker:{digest}")
    };
    if let Some(note) = vision_cache_get(ctx, &cache_key, ttl) {
        let (final_label, changed) = host_auto_label(ctx, id, &digest, &note, force).await?;
        clear_vision_failure(&cache_key);
        return Ok(
            json!({"ok": true, "id": id, "cached": true, "label": final_label, "changed": changed}),
        );
    }
    if let Some(recent) = recent_vision_failure(&cache_key) {
        return Err(format!("{recent}（稍后重试）"));
    }
    if !cfg.vision_enabled {
        return Err("视觉描述已关闭".into());
    }
    if let Err(error) = consume_vision_budget(ctx, cfg, "sticker") {
        return Err(error);
    }
    let staged = match ctx
        .call_timeout("sticker_stage", json!({ "id": id }), 15_000)
        .await
    {
        Ok(v) => v,
        Err(error) => {
            let message = format!("取表情原图失败：{}", error.message);
            note_vision_failure(&cache_key, &message);
            return Err(message);
        }
    };
    let rel = staged
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if rel.is_empty() || !acumen_proto::safe_relative_path(&rel) {
        let message = "取表情原图失败：没有返回有效路径".to_string();
        note_vision_failure(&cache_key, &message);
        return Err(message);
    }
    let local = ctx.data_dir().join(&rel);
    let bytes = match std::fs::read(&local) {
        Ok(bytes) => bytes,
        Err(error) => {
            let message = format!("读取表情原图失败：{error}");
            note_vision_failure(&cache_key, &message);
            return Err(message);
        }
    };
    let _ = std::fs::remove_file(&local);
    let data_url =
        match tokio::task::spawn_blocking(move || image_data_url(&bytes, STICKER_EDGE, "表情"))
            .await
        {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => {
                note_vision_failure(&cache_key, &error);
                return Err(error);
            }
            Err(error) => {
                let message = format!("表情转码失败：{error}");
                note_vision_failure(&cache_key, &message);
                return Err(message);
            }
        };
    let model = resolve_vision_model(ctx, cfg, model);
    if model.is_empty() {
        let message = "未配置表情视觉模型".to_string();
        note_vision_failure(&cache_key, &message);
        return Err(message);
    }
    let messages = json!([
        {"role": "system", "content": STICKER_RUBRIC},
        {"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": data_url}},
            {"type": "text", "text": "这张表情适合用什么短标签？"}
        ]}
    ]);
    let params = json!({"model": model, "messages": messages, "thinking": "off", "max_tokens": 48});
    let raw = match tokio::time::timeout(
        std::time::Duration::from_secs(25),
        crate::state::complete(ctx, params),
    )
    .await
    {
        Ok(Ok(value)) => value
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        Ok(Err(error)) => {
            let message = format!("看表情失败：{error}");
            note_vision_failure(&cache_key, &message);
            return Err(message);
        }
        Err(_) => {
            let message = "看表情超时".to_string();
            note_vision_failure(&cache_key, &message);
            return Err(message);
        }
    };
    let note = clean_vision_label(&raw);
    if note.is_empty() {
        let message = "模型没有给出表情标签".to_string();
        note_vision_failure(&cache_key, &message);
        return Err(message);
    }
    vision_cache_put(ctx, &cache_key, &note);
    let (final_label, changed) = host_auto_label(ctx, id, &digest, &note, force).await?;
    clear_vision_failure(&cache_key);
    ctx.log("info", &format!("共享表情 #{id} 视觉标签：{final_label}"));
    Ok(json!({"ok": true, "id": id, "cached": false, "label": final_label, "changed": changed}))
}

/// 批量补全还没看过或没有标签的自动表情（控制台按钮与后台定时扫描共用）。
pub async fn vision_pending(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    limit: usize,
    model: &str,
    force: bool,
) -> Result<Value, String> {
    if !cfg.vision_enabled {
        return Ok(
            json!({"ok": true, "tagged": 0, "pending": 0, "skipped": "disabled", "results": []}),
        );
    }
    let entries = sticker_entries(ctx).await?;
    let mut ids: Vec<u32> = entries
        .iter()
        .filter_map(|entry| {
            let auto = entry
                .get("label_auto")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let watched = entry.get("vision_at").and_then(Value::as_i64).unwrap_or(0);
            if (auto || force) && (watched == 0 || force) {
                entry
                    .get("id")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
            } else {
                None
            }
        })
        .collect();
    ids.sort_unstable();
    let total = ids.len();
    ids.truncate(limit.max(1).min(4));
    let mut results = Vec::new();
    let mut tagged = 0u32;
    let mut changed = 0u32;
    for id in ids {
        match vision_sticker(ctx, cfg, id, force, model).await {
            Ok(value) => {
                if value.get("ok").and_then(Value::as_bool) == Some(true)
                    && value.get("skipped").is_none()
                {
                    tagged += 1;
                }
                if value.get("changed").and_then(Value::as_bool) == Some(true) {
                    changed += 1;
                }
                let stop = value.get("ok").and_then(Value::as_bool) == Some(false);
                results.push(value);
                if stop {
                    break;
                }
            }
            Err(error) => {
                let quota = error.contains("额度") || error.contains("已关闭");
                results.push(json!({"ok": false, "id": id, "warning": error}));
                if quota {
                    break;
                }
            }
        }
    }
    Ok(
        json!({"ok": true, "pending": total, "tagged": tagged, "changed": changed, "results": results}),
    )
}

pub async fn run_social_enrich_job(
    ctx: &PluginContext,
    job: &JobEnvelope,
) -> Result<Value, ProtoError> {
    let cfg = OaiCfg::from_value(&ctx.config());
    let limit = job
        .payload
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(3)
        .clamp(1, 4) as usize;
    match vision_pending(ctx, &cfg, limit, "", false).await {
        Ok(value) => {
            if value.get("tagged").and_then(Value::as_u64).unwrap_or(0) > 0 {
                ctx.log("info", &format!("后台补全表情标签：{}", value));
            }
            Ok(value)
        }
        Err(error) => Err(ProtoError::new("vision_failed", error)),
    }
}

/// oai 服务方法：给共享表情补视觉标签（单张或 pending 批量）。
pub async fn service_vision(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    params: Value,
) -> Result<Value, ProtoError> {
    let pending_raw = params.get("pending");
    let pending = match pending_raw {
        Some(Value::Bool(true)) => 1usize,
        Some(Value::Number(n)) => n.as_u64().unwrap_or(1).max(1) as usize,
        _ => 0,
    };
    let model = params.get("model").and_then(Value::as_str).unwrap_or("");
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if pending > 0 {
        return vision_pending(ctx, cfg, pending, model, force)
            .await
            .map_err(|e| ProtoError::new("vision_failed", e));
    }
    let raw_id = params.get("sticker_id").or_else(|| params.get("id"));
    let id = raw_id
        .and_then(|v| {
            v.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| {
                v.as_str()
                    .and_then(|s| s.trim().trim_start_matches('#').parse::<u32>().ok())
            })
        })
        .ok_or_else(|| ProtoError::new("bad_params", "sticker id required"))?;
    match vision_sticker(ctx, cfg, id, force, model).await {
        Ok(value) => Ok(value),
        Err(error) => {
            ctx.log("debug", &format!("表情视觉标签暂不可用：{error}"));
            Ok(json!({"ok": false, "id": id, "warning": error}))
        }
    }
}

pub async fn sticker_entries(ctx: &PluginContext) -> Result<Vec<Value>, String> {
    let value = ctx
        .call_timeout("sticker_list", json!({}), 8_000)
        .await
        .map_err(|e| format!("读取共享表情库失败：{}", e.message))?;
    Ok(value
        .get("stickers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

pub async fn sticker_brief(ctx: &PluginContext, limit: usize) -> String {
    let entries = sticker_entries(ctx).await.unwrap_or_default();
    let mut out = String::from("## 共享表情库（与 ambient 共用，控制台可整理）\n");
    if entries.is_empty() {
        out.push_str("库里还没有表情。看到群里好玩的图片或表情包，可以用 sticker 工具 save（message_id + index，index 从 0 数）偷进库里；记得在 note 写一句它长什么样、什么场合发。\n");
    } else {
        let shown = entries.len().min(limit.max(1));
        out.push_str(&format!("共 {} 张。最近 {} 张：\n", entries.len(), shown));
        for entry in entries.iter().take(shown) {
            let id = entry.get("id").and_then(Value::as_u64).unwrap_or(0);
            let label = entry.get("label").and_then(Value::as_str).unwrap_or("表情");
            let uses = entry.get("uses").and_then(Value::as_u64).unwrap_or(0);
            out.push_str(&format!("- #{id} {label}（用过 {uses} 次）\n"));
        }
        out.push_str("想贴图时用 sticker 工具 send（id 或 keyword），或在 satori_action 的 send parts 里写 {\"type\":\"sticker\",\"id\":编号}；看到群里的图想收藏用 sticker save（message_id，index 从 0 数），不写 note 时系统会自动让视觉模型补全标签，写了 note 则以你写的为准；可用 note 给旧表情改名。贴图本身就是一句回复，不必再配文字；一轮最多贴一张。\n");
    }
    out
}

fn value_id(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| {
        v.as_str()
            .and_then(|s| s.trim().trim_start_matches('#').parse::<u32>().ok())
    })
}

fn bigrams(text: &str) -> Vec<String> {
    let chars: Vec<char> = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if chars.len() < 2 {
        return if chars.is_empty() {
            Vec::new()
        } else {
            vec![chars[0].to_string()]
        };
    }
    chars
        .windows(2)
        .map(|w| w.iter().collect::<String>())
        .collect()
}

fn sticker_score(entry: &Value, keyword: &str) -> i32 {
    let label = entry
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let kw = keyword.trim().to_lowercase();
    if kw.is_empty() {
        return 0;
    }
    if label == kw {
        return 1000;
    }
    if label.contains(&kw) || kw.contains(&label) && !label.is_empty() {
        return 500;
    }
    let label_grams = bigrams(&label);
    let kw_grams = bigrams(&kw);
    let overlap = kw_grams.iter().filter(|g| label_grams.contains(g)).count() as i32;
    overlap * 20
}

fn pick_sticker_id(entries: &[Value], keyword: &str) -> Option<u32> {
    let kw = keyword.trim().trim_start_matches('#').trim();
    if !kw.is_empty() {
        if let Ok(num) = kw.parse::<u32>() {
            if entries.iter().any(|e| value_id(&e["id"]) == Some(num)) {
                return Some(num);
            }
        }
    }
    let scored: Vec<(i64, i32, u64, u32)> = entries
        .iter()
        .filter_map(|entry| {
            let id = value_id(entry.get("id")?)?;
            let score = sticker_score(entry, kw);
            if !kw.is_empty() && score <= 0 {
                return None;
            }
            let last_used = entry.get("last_used").and_then(Value::as_i64).unwrap_or(0);
            let uses = entry.get("uses").and_then(Value::as_u64).unwrap_or(0);
            Some((last_used, score, uses, id))
        })
        .collect();
    if kw.is_empty() || scored.iter().any(|(_, score, _, _)| *score > 0) {
        // 同分先用得少的，再看上次使用时间，最后新编号优先
        scored
            .into_iter()
            .min_by(|a, b| {
                b.1.cmp(&a.1)
                    .then(a.2.cmp(&b.2))
                    .then(a.0.cmp(&b.0))
                    .then(b.3.cmp(&a.3))
            })
            .map(|(_, _, _, id)| id)
    } else {
        // 没有贴题的：退回最久没用过的一张，别让模型空等
        entries
            .iter()
            .filter_map(|e| {
                value_id(&e["id"])
                    .map(|id| (e.get("last_used").and_then(Value::as_i64).unwrap_or(0), id))
            })
            .min_by_key(|(last_used, _)| *last_used)
            .map(|(_, id)| id)
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn job_channel(job: &JobEnvelope) -> String {
    if !job.channel_id.is_empty() {
        job.channel_id.clone()
    } else {
        job.group_id.clone().unwrap_or_default()
    }
}

fn collect_image_urls(segments: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(items) = segments.as_array() else {
        return out;
    };
    for seg in items {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        if kind != "image" && kind != "mface" {
            continue;
        }
        let Some(data) = seg.get("data") else {
            continue;
        };
        for key in ["url", "src", "file"] {
            if let Some(url) = data.get(key).and_then(Value::as_str) {
                let url = url.trim();
                if (url.starts_with("http://") || url.starts_with("https://"))
                    && !out.contains(&url.to_string())
                {
                    out.push(url.to_string());
                    break;
                }
            }
        }
    }
    out
}

pub async fn sticker_tool(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
    state: &mut crate::agent::ToolState,
) -> Result<String, String> {
    let action = arg_str(args, "action");
    if action != "list" {
        if state.stickers >= 20 {
            return Err("本轮表情操作次数已达上限（20）".into());
        }
        state.stickers += 1;
    }
    match action {
        "list" => {
            let entries = sticker_entries(ctx).await?;
            let items: Vec<Value> = entries.iter().take(80).map(|e| json!({
                "id": e.get("id"), "label": e.get("label"), "uses": e.get("uses"),
                "last_used": e.get("last_used"), "source": e.get("source"), "mime": e.get("mime"),
            })).collect();
            Ok(json!({"count": entries.len(), "stickers": items}).to_string())
        }
        "send" => {
            let entries = sticker_entries(ctx).await?;
            if entries.is_empty() {
                return Err("共享表情库还是空的，用 sticker save 先收藏一张".into());
            }
            let id = if let Some(raw) = args.get("id").filter(|v| !v.is_null()) {
                value_id(raw).ok_or("表情编号无效")?
            } else {
                let keyword = [
                    arg_str(args, "keyword"),
                    arg_str(args, "label"),
                    arg_str(args, "query"),
                    arg_str(args, "name"),
                ]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or("");
                pick_sticker_id(&entries, keyword).ok_or("没有可发送的表情")?
            };
            let exported = ctx
                .call_timeout("sticker_export", json!({"id": id}), 10_000)
                .await
                .map_err(|e| format!("取出表情失败：{}", e.message))?;
            let params = json!({
                "path": exported.get("path"), "name": exported.get("name"), "mime": exported.get("mime"),
                "image": true, "sticker": true,
            });
            let sent = ctx
                .call_timeout("send_file", params, 30_000)
                .await
                .map_err(|e| format!("发送表情失败：{}", e.message))?;
            Ok(json!({
                "ok": true, "action": "send", "id": id,
                "label": exported.get("label"), "ids": sent.get("message_ids"),
            })
            .to_string())
        }
        "save" => {
            let index = args.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            let mut url = arg_str(args, "url").to_string();
            let mut source_text = String::new();
            let mut message_id = arg_str(args, "message_id").to_string();
            if url.is_empty() {
                if message_id.is_empty() {
                    message_id = job.trigger_message_id.clone();
                }
                if message_id.is_empty() {
                    return Err("save 需要 url，或 message_id 加 index（从 0 数）".into());
                }
                let channel = job_channel(job);
                let message = ctx
                    .message_get(&message_id, Some(&channel))
                    .await
                    .map_err(|e| format!("读取原消息失败：{}", e.message))?;
                source_text = message
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let urls = collect_image_urls(message.get("segments").unwrap_or(&Value::Null));
                if urls.is_empty() {
                    return Err(format!(
                        "消息 {message_id} 里没有可收藏的图片或表情（商城表情需自带图片地址）"
                    ));
                }
                if index >= urls.len() {
                    return Err(format!(
                        "index 超出范围：这条消息有 {} 张图，index 从 0 数",
                        urls.len()
                    ));
                }
                url = urls[index].clone();
            }
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("图片地址必须是 http(s)".into());
            }
            let tmp_rel = format!(
                "social-tmp/{}-{}.bin",
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
                std::process::id()
            );
            let tmp_dir = ctx.data_dir().join("social-tmp");
            std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("创建临时目录失败：{e}"))?;
            let downloaded = ctx.call_timeout("http_download", json!({
                "url": url, "path": tmp_rel,
                "headers": {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36"},
                "max_bytes": STICKER_MAX_DOWNLOAD,
            }), 45_000).await.map_err(|e| format!("下载表情失败：{}", e.message))?;
            if downloaded.get("saved").and_then(Value::as_bool) != Some(true) {
                let _ = std::fs::remove_file(ctx.data_dir().join(&tmp_rel));
                let status = downloaded
                    .get("status")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                return Err(format!("下载表情失败（HTTP {status} 或超过大小限制）"));
            }
            let note = [arg_str(args, "note"), arg_str(args, "label")]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .to_string();
            let label = if !note.is_empty() {
                note.clone()
            } else {
                source_text.chars().take(24).collect()
            };
            let imported = ctx
                .call_timeout(
                    "sticker_import",
                    json!({
                        "path": tmp_rel, "label": label, "max": 0, "source": "oai",
                        "group": job.group_id.clone().unwrap_or_default(), "from_user": job.user_id,
                        "replace_label": !note.is_empty(),
                    }),
                    15_000,
                )
                .await;
            let _ = std::fs::remove_file(ctx.data_dir().join(&tmp_rel));
            let imported = imported.map_err(|e| format!("收藏表情失败：{}", e.message))?;
            let sticker = imported.get("sticker").cloned().unwrap_or(json!({}));
            let sticker_id = sticker
                .get("id")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            let mut final_label = sticker.get("label").cloned().unwrap_or(json!("表情"));
            let mut vision_value = Value::Null;
            if note.trim().is_empty() {
                if let Some(sid) = sticker_id {
                    let oai_cfg = OaiCfg::from_value(&ctx.config());
                    match vision_sticker(ctx, &oai_cfg, sid, false, "").await {
                        Ok(value) => {
                            if let Some(label) = value.get("label").and_then(Value::as_str) {
                                final_label = json!(label);
                            }
                            vision_value = value;
                        }
                        Err(error) => {
                            ctx.log("debug", &format!("收藏表情后自动视觉标签暂不可用：{error}"))
                        }
                    }
                }
            }
            Ok(json!({
                "ok": true, "action": "save", "id": sticker.get("id"),
                "label": final_label, "duplicate": imported.get("duplicate"),
                "message_id": message_id, "vision": vision_value,
            })
            .to_string())
        }
        "note" => {
            let id = args
                .get("id")
                .and_then(value_id)
                .ok_or("note 需要表情 id")?;
            let label = [arg_str(args, "label"), arg_str(args, "note")]
                .into_iter()
                .find(|s| !s.is_empty())
                .ok_or("note 需要新的 label（一句话说明它长什么样、什么场合发）")?;
            let updated = ctx
                .call_timeout("sticker_update", json!({"id": id, "label": label}), 8_000)
                .await
                .map_err(|e| format!("修改表情标签失败：{}", e.message))?;
            Ok(
                json!({"ok": true, "action": "note", "sticker": updated.get("sticker")})
                    .to_string(),
            )
        }
        other => Err(format!(
            "不认识的 sticker 动作：{other}（支持 list/send/save/note）"
        )),
    }
}
