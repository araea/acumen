//! 共享群聊记忆：表情库提示/工具与头像视觉描述（OAI 侧）。
//!
//! 表情库本体由宿主维护（data/social/stickers），ambient 与 oai 共用。这里负责给 oai 房间
//! 注入可用的表情清单、提供 sticker 工具（看库/贴图/偷图/改名）以及 satori_action 的表情部件。
//! 头像描述按账号缓存（data/oai/social/avatars.json），内容摘要没变就不重复调用视觉模型。

use acumen_proto::ProtoError;
use acumen_sdk::{JobEnvelope, PluginContext};
use base64::Engine as _;
use sha2::{Digest as _, Sha256};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::state::OaiCfg;

const AVATAR_TTL_SECONDS: i64 = 6 * 3600;
const AVATAR_CHARS: usize = 60;
const AVATAR_MAX_BYTES: usize = 5 * 1024 * 1024;
const AVATAR_EDGE: u32 = 512;
const STICKER_MAX_DOWNLOAD: usize = 5 * 1024 * 1024;
const AVATAR_RUBRIC: &str = "这是某个 QQ 用户的头像。用一句不超过 30 字的话描述它长什么样，让没见过的人能想象出来：画的是什么、什么风格、主色调。只描述看得见的东西，看不清就说看不清，不要猜它象征什么，不要加任何前缀或标点之外的修饰。";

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

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn avatar_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn cache_path(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir().join("social").join("avatars.json")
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

fn avatar_data_url(bytes: &[u8]) -> Result<String, String> {
    let mut img = image::load_from_memory(bytes).map_err(|e| format!("头像图片无法解码：{e}"))?;
    if img.width() > AVATAR_EDGE || img.height() > AVATAR_EDGE {
        img = img.thumbnail(AVATAR_EDGE, AVATAR_EDGE);
    }
    let rgb = img.to_rgb8();
    let mut png = Cursor::new(Vec::new());
    {
        use image::ImageEncoder as _;
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
            .map_err(|e| format!("头像转码失败：{e}"))?;
    }
    Ok(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png.into_inner())))
}

fn fallback(old_note: &str, warning: String) -> Result<AvatarNote, String> {
    if old_note.is_empty() {
        Err(warning)
    } else {
        Ok(AvatarNote { note: old_note.to_string(), cached: true, digest: String::new(), warning: Some(warning) })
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
        if map.len() > 200 { map.retain(|_, (at, _)| now - *at < 3600); }
    }
    fallback(old_note, warning)
}

/// 取（必要时生成）某个账号的头像描述。缓存按 key（platform:self_id）存，内容摘要不变不重复看。
pub async fn avatar_note(ctx: &PluginContext, key: &str, url: &str, model: &str) -> Result<AvatarNote, String> {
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
        let _guard = avatar_lock().lock().map_err(|_| "头像缓存锁异常")?;
        let cache = load_cache(ctx);
        if let Some(entry) = cache.entries.get(key) {
            old_note = entry.note.clone();
            if entry.url == url && !entry.note.is_empty() && now - entry.checked_at < AVATAR_TTL_SECONDS {
                clear_failure(key);
                return Ok(AvatarNote { note: entry.note.clone(), cached: true, digest: entry.digest.clone(), warning: None });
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
    let resp = match ctx.call_timeout("http_request", json!({
        "method": "GET", "url": url,
        "headers": {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36"},
        "max_bytes": AVATAR_MAX_BYTES, "response_base64": true,
    }), 20_000).await {
        Ok(resp) => resp,
        Err(error) => return failed(key, &old_note, now, format!("下载头像失败：{}", error.message)),
    };
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if !(200..300).contains(&status) {
        return failed(key, &old_note, now, format!("头像接口返回 HTTP {status}"));
    }
    let Some(b64) = resp.get("body_base64").and_then(Value::as_str) else {
        return failed(key, &old_note, now, "头像响应为空".into());
    };
    let bytes = match base64::engine::general_purpose::STANDARD.decode(b64) {
        Ok(bytes) if !bytes.is_empty() && bytes.len() <= AVATAR_MAX_BYTES => bytes,
        _ => return failed(key, &old_note, now, "头像图片为空或过大".into()),
    };
    let digest = sha256_hex(&bytes);
    {
        let _guard = avatar_lock().lock().map_err(|_| "头像缓存锁异常")?;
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
                return Ok(AvatarNote { note, cached: true, digest, warning: None });
            }
        }
    }
    let data_url = match tokio::task::spawn_blocking(move || avatar_data_url(&bytes)).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return failed(key, &old_note, now, e),
        Err(e) => return failed(key, &old_note, now, format!("头像转码失败：{e}")),
    };
    let model = model.trim();
    if model.is_empty() {
        return failed(key, &old_note, now, "未配置头像描述模型".into());
    }
    let messages = json!([
        {"role": "system", "content": AVATAR_RUBRIC},
        {"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": data_url}},
            {"type": "text", "text": "这张头像长什么样？"}
        ]}
    ]);
    let params = json!({"model": model, "messages": messages, "thinking": "off", "max_tokens": 120});
    let raw = match tokio::time::timeout(std::time::Duration::from_secs(25), crate::state::complete(ctx, params)).await {
        Ok(Ok(value)) => value.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
        Ok(Err(error)) => return failed(key, &old_note, now, format!("看头像失败：{error}")),
        Err(_) => return failed(key, &old_note, now, "看头像超时".into()),
    };
    let note = trim_note(&raw);
    if note.is_empty() {
        return failed(key, &old_note, now, "模型没有给出头像描述".into());
    }
    {
        let _guard = avatar_lock().lock().map_err(|_| "头像缓存锁异常")?;
        let mut cache = load_cache(ctx);
        cache.entries.insert(key.to_string(), AvatarEntry {
            url: url.to_string(), digest: digest.clone(), note: note.clone(), checked_at: now,
        });
        if let Err(error) = save_cache(ctx, &cache) {
            ctx.log("warn", &format!("保存头像描述失败：{error}"));
        }
    }
    clear_failure(key);
    Ok(AvatarNote { note, cached: false, digest, warning: None })
}

/// oai 服务方法：ambient 或其它插件传入头像地址、缓存键与模型，换回一句话描述。
pub async fn service_avatar(ctx: &PluginContext, cfg: &OaiCfg, params: Value) -> Result<Value, ProtoError> {
    let url = params.get("url").and_then(Value::as_str).unwrap_or("").trim();
    if url.is_empty() {
        return Err(ProtoError::new("bad_params", "url required"));
    }
    let key = params.get("key").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("url:{url}"));
    let model = match params.get("model").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        Some(model) => model.to_string(),
        None => {
            let stored = { let _guard = crate::state::store_lock().lock().unwrap_or_else(|e| e.into_inner()); crate::state::load(ctx) };
            crate::state::effective_default_model(cfg, &stored)
        }
    };
    match avatar_note(ctx, &key, url, &model).await {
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

pub async fn sticker_entries(ctx: &PluginContext) -> Result<Vec<Value>, String> {
    let value = ctx.call_timeout("sticker_list", json!({}), 8_000).await
        .map_err(|e| format!("读取共享表情库失败：{}", e.message))?;
    Ok(value.get("stickers").and_then(Value::as_array).cloned().unwrap_or_default())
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
        out.push_str("想贴图时用 sticker 工具 send（id 或 keyword），或在 satori_action 的 send parts 里写 {\"type\":\"sticker\",\"id\":编号}；看到群里的图想收藏用 sticker save（message_id，index 从 0 数）并在 note 写一句它长什么样、什么场合发；可用 note 给旧表情改名。贴图本身就是一句回复，不必再配文字；一轮最多贴一张。\n");
    }
    out
}

fn value_id(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok())
        .or_else(|| v.as_str().and_then(|s| s.trim().trim_start_matches('#').parse::<u32>().ok()))
}

fn bigrams(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    if chars.len() < 2 {
        return if chars.is_empty() { Vec::new() } else { vec![chars[0].to_string()] };
    }
    chars.windows(2).map(|w| w.iter().collect::<String>()).collect()
}

fn sticker_score(entry: &Value, keyword: &str) -> i32 {
    let label = entry.get("label").and_then(Value::as_str).unwrap_or("").to_lowercase();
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
    let scored: Vec<(i64, i32, u64, u32)> = entries.iter().filter_map(|entry| {
        let id = value_id(entry.get("id")?)?;
        let score = sticker_score(entry, kw);
        if !kw.is_empty() && score <= 0 {
            return None;
        }
        let last_used = entry.get("last_used").and_then(Value::as_i64).unwrap_or(0);
        let uses = entry.get("uses").and_then(Value::as_u64).unwrap_or(0);
        Some((last_used, score, uses, id))
    }).collect();
    if kw.is_empty() || scored.iter().any(|(_, score, _, _)| *score > 0) {
        // 同分先用得少的，再看上次使用时间，最后新编号优先
        scored.into_iter().min_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)).then(a.0.cmp(&b.0)).then(b.3.cmp(&a.3))).map(|(_, _, _, id)| id)
    } else {
        // 没有贴题的：退回最久没用过的一张，别让模型空等
        entries.iter().filter_map(|e| value_id(&e["id"]).map(|id| (e.get("last_used").and_then(Value::as_i64).unwrap_or(0), id)))
            .min_by_key(|(last_used, _)| *last_used).map(|(_, id)| id)
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn job_channel(job: &JobEnvelope) -> String {
    if !job.channel_id.is_empty() { job.channel_id.clone() } else { job.group_id.clone().unwrap_or_default() }
}

fn collect_image_urls(segments: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(items) = segments.as_array() else { return out };
    for seg in items {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        if kind != "image" && kind != "mface" { continue; }
        let Some(data) = seg.get("data") else { continue };
        for key in ["url", "src", "file"] {
            if let Some(url) = data.get(key).and_then(Value::as_str) {
                let url = url.trim();
                if (url.starts_with("http://") || url.starts_with("https://")) && !out.contains(&url.to_string()) {
                    out.push(url.to_string());
                    break;
                }
            }
        }
    }
    out
}

pub async fn sticker_tool(ctx: &PluginContext, job: &JobEnvelope, args: &Value, state: &mut crate::agent::ToolState) -> Result<String, String> {
    let action = arg_str(args, "action");
    if action != "list" {
        if state.stickers >= 20 { return Err("本轮表情操作次数已达上限（20）".into()); }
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
                let keyword = [arg_str(args, "keyword"), arg_str(args, "label"), arg_str(args, "query"), arg_str(args, "name")]
                    .into_iter().find(|s| !s.is_empty()).unwrap_or("");
                pick_sticker_id(&entries, keyword).ok_or("没有可发送的表情")?
            };
            let exported = ctx.call_timeout("sticker_export", json!({"id": id}), 10_000).await
                .map_err(|e| format!("取出表情失败：{}", e.message))?;
            let params = json!({
                "path": exported.get("path"), "name": exported.get("name"), "mime": exported.get("mime"),
                "image": true, "sticker": true,
            });
            let sent = ctx.call_timeout("send_file", params, 30_000).await
                .map_err(|e| format!("发送表情失败：{}", e.message))?;
            Ok(json!({
                "ok": true, "action": "send", "id": id,
                "label": exported.get("label"), "ids": sent.get("message_ids"),
            }).to_string())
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
                let message = ctx.message_get(&message_id, Some(&channel)).await
                    .map_err(|e| format!("读取原消息失败：{}", e.message))?;
                source_text = message.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let urls = collect_image_urls(message.get("segments").unwrap_or(&Value::Null));
                if urls.is_empty() {
                    return Err(format!("消息 {message_id} 里没有可收藏的图片或表情（商城表情需自带图片地址）"));
                }
                if index >= urls.len() {
                    return Err(format!("index 超出范围：这条消息有 {} 张图，index 从 0 数", urls.len()));
                }
                url = urls[index].clone();
            }
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("图片地址必须是 http(s)".into());
            }
            let tmp_rel = format!("social-tmp/{}-{}.bin", chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0), std::process::id());
            let tmp_dir = ctx.data_dir().join("social-tmp");
            std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("创建临时目录失败：{e}"))?;
            let downloaded = ctx.call_timeout("http_download", json!({
                "url": url, "path": tmp_rel,
                "headers": {"User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36"},
                "max_bytes": STICKER_MAX_DOWNLOAD,
            }), 45_000).await.map_err(|e| format!("下载表情失败：{}", e.message))?;
            if downloaded.get("saved").and_then(Value::as_bool) != Some(true) {
                let _ = std::fs::remove_file(ctx.data_dir().join(&tmp_rel));
                let status = downloaded.get("status").and_then(Value::as_u64).unwrap_or(0);
                return Err(format!("下载表情失败（HTTP {status} 或超过大小限制）"));
            }
            let note = [arg_str(args, "note"), arg_str(args, "label")].into_iter().find(|s| !s.is_empty()).unwrap_or("").to_string();
            let label = if !note.is_empty() { note.clone() } else { source_text.chars().take(24).collect() };
            let imported = ctx.call_timeout("sticker_import", json!({
                "path": tmp_rel, "label": label, "max": 0, "source": "oai",
                "group": job.group_id.clone().unwrap_or_default(), "from_user": job.user_id,
                "replace_label": !note.is_empty(),
            }), 15_000).await;
            let _ = std::fs::remove_file(ctx.data_dir().join(&tmp_rel));
            let imported = imported.map_err(|e| format!("收藏表情失败：{}", e.message))?;
            let sticker = imported.get("sticker").cloned().unwrap_or(json!({}));
            Ok(json!({
                "ok": true, "action": "save", "id": sticker.get("id"),
                "label": sticker.get("label"), "duplicate": imported.get("duplicate"),
                "message_id": message_id,
            }).to_string())
        }
        "note" => {
            let id = args.get("id").and_then(value_id).ok_or("note 需要表情 id")?;
            let label = [arg_str(args, "label"), arg_str(args, "note")].into_iter().find(|s| !s.is_empty())
                .ok_or("note 需要新的 label（一句话说明它长什么样、什么场合发）")?;
            let updated = ctx.call_timeout("sticker_update", json!({"id": id, "label": label}), 8_000).await
                .map_err(|e| format!("修改表情标签失败：{}", e.message))?;
            Ok(json!({"ok": true, "action": "note", "sticker": updated.get("sticker")}).to_string())
        }
        other => Err(format!("不认识的 sticker 动作：{other}（支持 list/send/save/note）")),
    }
}
