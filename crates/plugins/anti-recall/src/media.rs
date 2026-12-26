use acumen_sdk::{PluginContext, Target};
use serde_json::{Value, json};

pub const MEDIA_TTL_SECS: i64 = 30 * 60;
pub const MEDIA_BUDGET_BYTES: u64 = 100 * 1024 * 1024;
pub const IMAGE_VOICE_LIMIT: usize = 16 * 1024 * 1024;
pub const VIDEO_FILE_LIMIT: usize = 32 * 1024 * 1024;

pub fn media_kind(seg_type: &str) -> Option<&'static str> {
    match seg_type {
        "image" => Some("image"),
        "record" | "audio" => Some("record"),
        "video" => Some("video"),
        "file" => Some("file"),
        _ => None,
    }
}

pub fn media_label(kind: &str) -> &'static str {
    match kind {
        "image" => "图片",
        "record" => "语音",
        "video" => "视频",
        _ => "文件",
    }
}

pub fn seg_url(seg: &Value) -> String {
    let data = seg.get("data").cloned().unwrap_or(Value::Null);
    for key in ["src", "url", "file"] {
        if let Some(s) = data
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if s.starts_with("internal:")
                || s.starts_with("http://")
                || s.starts_with("https://")
                || s.starts_with("base64://")
                || s.starts_with("data:")
            {
                return s.to_string();
            }
        }
    }
    data.get("src")
        .or_else(|| data.get("url"))
        .or_else(|| data.get("file"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn fnv_hex(input: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

pub fn seg_ext(kind: &str, url: &str, seg: &Value) -> String {
    let name_hint = seg
        .pointer("/data/name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let last = url
        .split('?')
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    for cand in [last, name_hint] {
        if let Some((_, ext)) = cand.rsplit_once('.') {
            let e: String = ext
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(5)
                .collect::<String>()
                .to_lowercase();
            if (2..=4).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()) {
                return e;
            }
        }
    }
    match kind {
        "image" => "jpg".into(),
        "record" => "amr".into(),
        "video" => "mp4".into(),
        _ => "bin".into(),
    }
}

pub fn seg_mime(kind: &str, ext: &str) -> String {
    match (kind, ext) {
        ("image", "png") => "image/png".into(),
        ("image", "gif") => "image/gif".into(),
        ("image", "webp") => "image/webp".into(),
        ("image", _) => "image/jpeg".into(),
        ("record", "mp3") => "audio/mpeg".into(),
        ("record", "wav") => "audio/wav".into(),
        ("record", _) => "audio/amr".into(),
        ("video", _) => "video/mp4".into(),
        (_, "pdf") => "application/pdf".into(),
        _ => "application/octet-stream".into(),
    }
}

pub fn media_key(seg: &Value, kind: &str) -> String {
    format!("{kind}:{}", seg_url(seg))
}

#[derive(Clone, Debug)]
pub struct LocalMedia {
    pub rel: String,
    pub ext: String,
    pub mime: String,
}

fn magic_ext(kind: &str, head: &[u8]) -> Option<&'static str> {
    if head.len() >= 12 && &head[0..4] == b"RIFF" {
        if &head[8..12] == b"WEBP" && kind == "image" {
            return Some("webp");
        }
        if &head[8..12] == b"WAVE" && kind == "record" {
            return Some("wav");
        }
    }
    if head.len() >= 8 && &head[4..8] == b"ftyp" && kind == "video" {
        return Some("mp4");
    }
    if head.len() >= 3 && head[0] == 0xff && head[1] == 0xd8 && head[2] == 0xff && kind == "image" {
        return Some("jpg");
    }
    if head.len() >= 8 && &head[0..8] == b"\x89PNG\r\n\x1a\n" && kind == "image" {
        return Some("png");
    }
    if head.len() >= 6 && (&head[0..6] == b"GIF87a" || &head[0..6] == b"GIF89a") && kind == "image"
    {
        return Some("gif");
    }
    if head.len() >= 2 && &head[0..2] == b"BM" && kind == "image" {
        return Some("bmp");
    }
    if kind == "record" {
        if head.len() >= 6 && &head[0..6] == b"#!AMR\n" {
            return Some("amr");
        }
        if head.len() >= 6 && &head[0..6] == b"#!SILK" {
            return Some("silk");
        }
        if head.len() >= 3
            && (&head[0..3] == b"ID3" || (head[0] == 0xff && (head[1] & 0xe0) == 0xe0))
        {
            return Some("mp3");
        }
    }
    if kind == "file" && head.len() >= 4 && &head[0..4] == b"%PDF" {
        return Some("pdf");
    }
    None
}

fn read_head(path: &std::path::Path, max: usize) -> Vec<u8> {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut buf = vec![0u8; max];
    let n = f.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    buf
}

fn candidate_exts(kind: &str, preferred: &str) -> Vec<String> {
    let mut v = vec![preferred.to_string()];
    let base: &[&str] = match kind {
        "image" => &["jpg", "jpeg", "png", "gif", "webp", "bmp"],
        "record" => &["amr", "silk", "mp3", "wav", "ogg", "m4a"],
        "video" => &["mp4", "mov", "webm", "mkv"],
        _ => &["bin", "dat", "pdf", "zip", "apk"],
    };
    for e in base {
        if !v.iter().any(|x| x == e) {
            v.push((*e).to_string());
        }
    }
    v
}

fn normalize_local(
    data_dir: &std::path::Path,
    hash: &str,
    kind: &str,
    current_ext: &str,
    fallback_mime: Option<&str>,
) -> Option<LocalMedia> {
    let cur = data_dir.join(format!("media/{hash}.{current_ext}"));
    let meta = std::fs::metadata(&cur).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    let head = read_head(&cur, 64);
    let ext = magic_ext(kind, &head).unwrap_or(current_ext).to_string();
    let mut rel = format!("media/{hash}.{current_ext}");
    if ext != current_ext {
        let want = format!("media/{hash}.{ext}");
        let want_path = data_dir.join(&want);
        if std::fs::rename(&cur, &want_path).is_ok()
            || std::fs::metadata(&want_path)
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        {
            rel = want;
        } else {
            rel = format!("media/{hash}.{current_ext}");
        }
    }
    let final_ext = rel
        .rsplit_once('.')
        .map(|(_, e)| e.to_string())
        .unwrap_or_else(|| current_ext.to_string());
    let mut mime = seg_mime(kind, &final_ext);
    if mime == "application/octet-stream" {
        if let Some(m) = fallback_mime.filter(|m| !m.trim().is_empty()) {
            mime = m.to_string();
        }
    }
    Some(LocalMedia {
        rel,
        ext: final_ext,
        mime,
    })
}

fn find_existing_local(
    data_dir: &std::path::Path,
    hash: &str,
    kind: &str,
    preferred: &str,
) -> Option<LocalMedia> {
    for ext in candidate_exts(kind, preferred) {
        if data_dir.join(format!("media/{hash}.{ext}")).is_file() {
            if let Some(found) = normalize_local(data_dir, hash, kind, &ext, None) {
                return Some(found);
            }
        }
    }
    None
}

/// 确保某媒体已取到插件本地目录。失败不缓存；媒体字节决定最终扩展名与 MIME。
pub async fn ensure_local(ctx: &PluginContext, seg: &Value, timeout_ms: u64) -> Option<LocalMedia> {
    let kind = media_kind(seg.get("type").and_then(Value::as_str).unwrap_or(""))?;
    let url = seg_url(seg);
    if url.is_empty() {
        return None;
    }
    let key = media_key(seg, kind);
    let hash = fnv_hex(&key);
    let preferred = seg_ext(kind, &url, seg);
    let max_bytes = if kind == "image" || kind == "record" {
        IMAGE_VOICE_LIMIT
    } else {
        VIDEO_FILE_LIMIT
    };
    let data_dir = ctx.data_dir();
    if let Some(found) = find_existing_local(&data_dir, &hash, kind, &preferred) {
        return Some(found);
    }

    let lock = crate::store::media_lock(&key);
    let fut = async {
        let _guard = lock.lock().await;
        if let Some(found) = find_existing_local(&data_dir, &hash, kind, &preferred) {
            return Some(found);
        }
        let rel = format!("media/{hash}.{preferred}");
        let fetched = ctx
            .call_timeout(
                "fetch_media",
                json!({"url": url, "path": rel, "max_bytes": max_bytes}),
                timeout_ms,
            )
            .await
            .ok()?;
        if fetched.get("ok").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let mime_hint = fetched.get("mime").and_then(Value::as_str);
        normalize_local(&data_dir, &hash, kind, &preferred, mime_hint)
    };
    match tokio::time::timeout(std::time::Duration::from_millis(timeout_ms + 1500), fut).await {
        Ok(v) => v,
        Err(_) => None,
    }
}

pub fn safe_display_name(seg: &Value, kind: &str, rel: &str) -> String {
    let raw = seg
        .pointer("/data/name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !raw.is_empty() && !raw.contains('/') && !raw.contains('\\') {
        return raw.chars().take(80).collect();
    }
    if kind == "image" {
        let ext = rel.rsplit_once('.').map(|(_, e)| e).unwrap_or("jpg");
        return format!("image.{ext}");
    }
    rel.rsplit('/').next().unwrap_or("media.bin").to_string()
}

static TRIM_TICK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn trim_media(data_dir: &std::path::Path, retention_minutes: i64) {
    if TRIM_TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 16 != 0 {
        return;
    }
    trim_media_force(data_dir, retention_minutes);
}

pub fn trim_media_force(data_dir: &std::path::Path, retention_minutes: i64) {
    let dir = data_dir.join("media");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let ttl = MEDIA_TTL_SECS.max(retention_minutes.clamp(1, 1440) * 60);
    let horizon = crate::now_secs() - ttl;
    let mut files: Vec<(i64, u64, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs() as i64;
            Some((mtime, meta.len(), e.path()))
        })
        .collect();
    files.sort_by_key(|(mtime, _, _)| *mtime);
    let mut total: u64 = files.iter().map(|(_, sz, _)| *sz).sum();
    for (mtime, sz, path) in files {
        if mtime >= horizon && total <= MEDIA_BUDGET_BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(sz);
        }
    }
}

pub async fn upload_url_for_local(
    ctx: &PluginContext,
    target: &Target,
    rel: &str,
    mime: &str,
) -> Option<String> {
    // 每次发送前新鲜上传，并且必须绑定到目标账号：internal: 句柄带平台与登录前缀，
    // 跨平台转存（如微信撤回转存到 QQ）若沿用事件来源授权，会把微信句柄发给 QQ 导致 404。
    let name = rel.rsplit('/').next().unwrap_or("img.jpg").to_string();
    let mut params = json!({"path": rel, "name": name, "mime": mime});
    if !target.platform.is_empty() {
        params["platform"] = json!(target.platform);
    }
    if !target.login_id.is_empty() {
        params["login_id"] = json!(target.login_id);
    }
    let res = ctx.call_timeout("upload_media", params, 30_000).await;
    if let Ok(v) = res {
        if let Some(url) = v
            .get("url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(url.to_string());
        }
    }
    None
}

pub fn user_name_from_payload(payload: &Value) -> String {
    for ptr in [
        "/member/nick",
        "/member/name",
        "/user/name",
        "/user/nick",
        "/sender/nickname",
    ] {
        if let Some(s) = payload
            .pointer(ptr)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return s.to_string();
        }
    }
    String::new()
}

pub fn group_name_from_payload(payload: &Value) -> String {
    for ptr in ["/guild/name", "/group_name", "/group/name"] {
        if let Some(s) = payload
            .pointer(ptr)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return s.to_string();
        }
    }
    String::new()
}
