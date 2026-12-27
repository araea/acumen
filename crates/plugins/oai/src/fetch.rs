//! 大文件/媒体传输辅助：经由宿主 `http_download` 直接把远端内容落到插件数据目录，
//! 避免把几 MB 二进制塞进 1 MiB 的协议帧；调用方读取后自行清理临时文件。
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

pub fn temp_rel(tag: &str, ext: &str) -> String {
    let tag: String = tag
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(32)
        .collect();
    let ext: String = ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let stamp = chrono::Utc::now().timestamp_millis();
    format!(
        "cache/{}-{}-{}-{}.{}",
        if tag.is_empty() { "tmp" } else { &tag },
        std::process::id(),
        stamp,
        seq,
        if ext.is_empty() { "bin" } else { &ext }
    )
}

pub fn write_temp(ctx: &PluginContext, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let path = ctx.data_dir().join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建缓存目录失败：{e}"))?;
    }
    std::fs::write(&path, bytes).map_err(|e| format!("写缓存文件失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// 直接下载到插件数据目录的相对路径，保留文件供 send_file / 解析使用。
pub async fn download_to_file(
    ctx: &PluginContext,
    url: &str,
    rel: &str,
    headers: Value,
    max_bytes: usize,
    timeout_ms: u64,
) -> Result<Value, String> {
    let resp = ctx
        .call_timeout(
            "http_download",
            json!({
                "url": url,
                "path": rel,
                "headers": headers,
                "max_bytes": max_bytes,
                "timeout_ms": timeout_ms,
            }),
            timeout_ms + 2_500,
        )
        .await
        .map_err(|e| format!("下载失败：{}", e.message))?;
    if resp.get("saved").and_then(Value::as_bool) != Some(true) {
        let _ = std::fs::remove_file(ctx.data_dir().join(rel));
        let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
        return Err(format!("下载失败（HTTP {status}）"));
    }
    Ok(resp)
}

/// 下载到临时文件后读入内存并清理；适合图片/音频小中等文件与读取后即用的场景。
pub async fn download_bytes(
    ctx: &PluginContext,
    url: &str,
    tag: &str,
    max_bytes: usize,
    timeout_ms: u64,
) -> Result<Vec<u8>, String> {
    let rel = temp_rel(tag, "bin");
    let headers = json!({
        "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36",
        "Accept": "*/*",
    });
    let saved = download_to_file(ctx, url, &rel, headers, max_bytes, timeout_ms).await;
    let path = ctx.data_dir().join(&rel);
    if let Err(error) = saved {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取下载文件失败：{e}"));
    let _ = std::fs::remove_file(&path);
    let bytes = bytes?;
    if bytes.is_empty() {
        return Err("下载内容为空".into());
    }
    if bytes.len() > max_bytes {
        return Err(format!("下载内容过大（{} 字节）", bytes.len()));
    }
    Ok(bytes)
}

/// 按文件头识别常见图片类型，供 send_file 设置正确文件名与 MIME（避免 JPEG/WebP 被当作 PNG）。
pub fn sniff_image(path: &std::path::Path) -> Option<(&'static str, &'static str)> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 16];
    let n = file.read(&mut head).ok()?;
    let head = &head[..n];
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(("image.png", "image/png"));
    }
    if head.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(("image.jpg", "image/jpeg"));
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some(("image.gif", "image/gif"));
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some(("image.webp", "image/webp"));
    }
    None
}

/// 经宿主 `fetch_media` 通道拉取 `internal:` / `base64:` / `data:` / `http(s)` 媒体到插件数据目录，
/// 支持 Satori 内部资源鉴权与流式落盘；返回宿主的 path/size/mime/media。
pub async fn fetch_media_to_file(
    ctx: &PluginContext,
    source: &str,
    rel: &str,
    max_bytes: usize,
) -> Result<Value, String> {
    let value = ctx
        .call_timeout(
            "fetch_media",
            json!({
                "url": source,
                "path": rel,
                "max_bytes": max_bytes,
            }),
            130_000,
        )
        .await
        .map_err(|e| format!("拉取媒体失败：{} {}", e.code, e.message))?;
    if value.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(format!("拉取媒体失败：{value}"));
    }
    Ok(value)
}

/// 同 `fetch_media_to_file`，读取到内存后立刻清理临时文件（用于看图等小/中文件）。
pub async fn fetch_media_bytes(
    ctx: &PluginContext,
    source: &str,
    tag: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    let rel = temp_rel(tag, "bin");
    let path = ctx.data_dir().join(&rel);
    let result = fetch_media_to_file(ctx, source, &rel, max_bytes).await;
    if let Err(error) = result {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取临时媒体失败：{e}"));
    let _ = std::fs::remove_file(&path);
    let bytes = bytes?;
    if bytes.is_empty() {
        return Err("媒体内容为空".into());
    }
    Ok(bytes)
}
