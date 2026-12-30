use super::*;

pub(crate) fn plugin_data_file_path(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    rel: &str,
) -> Result<(std::path::PathBuf, std::path::PathBuf), ProtoError> {
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe file path"));
    }
    let base = app.instance.plugin_data_dir(&worker.feature);
    std::fs::create_dir_all(&base)
        .map_err(|e| ProtoError::new("io", format!("create data dir: {e}")))?;
    let canonical_base = base
        .canonicalize()
        .map_err(|e| ProtoError::new("io", format!("canonicalize data dir: {e}")))?;
    let full = base.join(rel);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ProtoError::new("io", format!("create parent dir: {e}")))?;
    }
    Ok((canonical_base, full))
}

/// 把插件目录内的本地文件上传到 Satori，换回可直接放进 XML（含合并转发节点）的 internal: 资源链接。
pub(crate) async fn upload_media(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "send_file")?;
    let grant = require_grant(app, worker, &params)?;
    let grant = crate::receipts::effective_grant(app, worker, &grant, &params)?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    let (base_canon, full) = plugin_data_file_path(app, worker, rel)?;
    let canonical = full
        .canonicalize()
        .map_err(|e| ProtoError::new("not_found", format!("file not found: {e}")))?;
    if !canonical.starts_with(&base_canon) {
        return Err(ProtoError::new(
            "bad_params",
            "file path escapes plugin data directory",
        ));
    }
    let meta = std::fs::metadata(&canonical)
        .map_err(|e| ProtoError::new("io", format!("stat file: {e}")))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(ProtoError::new(
            "bad_params",
            "upload_media needs a non-empty file",
        ));
    }
    crate::receipts::check_upload_capability(app, &grant.login_id, meta.len())?;
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            canonical
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "media.bin".into());
    let mime = params
        .get("mime")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let head = read_head(&canonical, 32);
            mime_for_bytes(&head, &name)
        });
    let media = app
        .satori
        .upload_media_file(&grant.login_id, &canonical, &name, &mime)
        .await
        .map_err(proto_from_adapter)?;
    Ok(json!({"ok": true, "url": media.uri, "media": media}))
}

fn read_head(path: &std::path::Path, max: usize) -> Vec<u8> {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut buf = vec![0u8; max];
    let n = file.read(&mut buf).unwrap_or(0);
    buf.truncate(n);
    buf
}

fn mime_for_bytes(head: &[u8], name: &str) -> String {
    if let Some(mime) = acumen_media_core::sniff_image_mime(head) {
        return mime.to_string();
    }
    acumen_media_core::mime_for_name(name).to_string()
}

pub(crate) fn proto_from_adapter(error: crate::satori::SatoriError) -> ProtoError {
    let code = match error.category {
        acumen_contract::ErrorCategory::Unsupported => "unsupported",
        acumen_contract::ErrorCategory::InvalidTarget => "bad_params",
        acumen_contract::ErrorCategory::PermissionDenied => "permission_denied",
        acumen_contract::ErrorCategory::TemporarilyUnavailable => "temporarily_unavailable",
        acumen_contract::ErrorCategory::RateLimited => "rate_limited",
        acumen_contract::ErrorCategory::OutcomeUnknown => "outcome_unknown",
        acumen_contract::ErrorCategory::PlatformError => "platform_error",
    };
    ProtoError::new(code, error.message)
}

fn media_ref_from_file(
    uri: &str,
    owner_login: &str,
    path: &std::path::Path,
    mime: &str,
    max_bytes: usize,
    sha256: &str,
    size_bytes: u64,
) -> acumen_contract::MediaRef {
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "media.bin".into());
    acumen_contract::MediaRef {
        uri: uri.to_string(),
        owner_login: owner_login.to_string(),
        mime: mime.to_string(),
        filename,
        size_bytes,
        sha256: Some(sha256.to_string()),
        max_bytes: Some(max_bytes as u64),
        streaming: true,
        range: true,
        ttl_ms: None,
        expires_at_ms: None,
    }
}

/// 下载图片/语音等媒体到插件数据目录：流式落盘并计算 sha256，不整文件入内存。
/// 显式支持 internal:、本实例 Satori 端点、公网 http(s)、base64:/data:（后者仅显式传入且受限）。
pub(crate) async fn fetch_media(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "network")?;
    let grant = require_grant(app, worker, &params)?;
    let grant = crate::receipts::effective_grant(app, worker, &grant, &params).unwrap_or(grant);
    let raw_url = params
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    let max_bytes = params
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(16 * 1024 * 1024)
        .clamp(1024, 64 * 1024 * 1024);
    let (base_canon, dest) = plugin_data_file_path(app, worker, rel)?;
    let tmp = dest.with_extension(format!("part-{}", crate::util::random_hex(6)));
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ProtoError::new("io", format!("create parent dir: {e}")))?;
    }

    let mut mime_hint: Option<String> = None;
    if let Some(b64) = raw_url.strip_prefix("base64://") {
        use base64::Engine;
        let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
        if clean.len() as u64 > max_bytes.saturating_mul(2) {
            return Err(ProtoError::new("too_large", "base64 media too large"));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(clean)
            .map_err(|_| ProtoError::new("bad_params", "invalid base64 media"))?;
        write_bytes_atomic(&tmp, &dest, &bytes).await?;
    } else if let Some(rest) = raw_url.strip_prefix("data:") {
        let Some((header, payload)) = rest.split_once(',') else {
            return Err(ProtoError::new("bad_params", "malformed data URI"));
        };
        if !header.to_ascii_lowercase().contains(";base64") {
            return Err(ProtoError::new(
                "bad_params",
                "data URI must be explicit ;base64",
            ));
        }
        if payload.len() as u64 > max_bytes.saturating_mul(2) {
            return Err(ProtoError::new("too_large", "data uri too large"));
        }
        if let Some(mime) = header.split(';').next().filter(|s| !s.is_empty()) {
            mime_hint = Some(mime.to_string());
        }
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .map_err(|_| ProtoError::new("bad_params", "invalid data URI base64"))?;
        write_bytes_atomic(&tmp, &dest, &bytes).await?;
    } else {
        let (source_url, trusted_local) = if raw_url.starts_with("internal:") {
            let tail = raw_url.trim_start_matches("internal:");
            let mut it = tail.splitn(3, '/');
            let (plat, sid, sub) = (
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
            );
            if plat.is_empty() || sid.is_empty() || !sub.starts_with("_tmp/") || sub.contains("..")
            {
                return Err(ProtoError::new(
                    "bad_params",
                    "malformed internal media url",
                ));
            }
            let conn = app
                .satori
                .lookup_connection(&grant.login_id)
                .ok_or_else(|| ProtoError::new("not_connected", "login not connected"))?;
            (
                format!(
                    "{}/v1/internal/{}/{}/{}",
                    conn.endpoint.trim_end_matches('/'),
                    plat,
                    sid,
                    sub
                ),
                true,
            )
        } else if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
            let parsed = url::Url::parse(raw_url)
                .map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
            let is_satori_endpoint = app.satori.connections().iter().any(|c| {
                url::Url::parse(&c.endpoint).ok().is_some_and(|base| {
                    base.host_str() == parsed.host_str()
                        && base.port_or_known_default().unwrap_or(80)
                            == parsed.port_or_known_default().unwrap_or(80)
                })
            });
            if !is_satori_endpoint {
                let _ = validate_url(raw_url).await?;
            }
            (raw_url.to_string(), is_satori_endpoint)
        } else {
            return Err(ProtoError::new(
                "bad_params",
                "unsupported media url scheme (use internal:, http(s), base64:// or data:)",
            ));
        };
        let conn = app.satori.lookup_connection(&grant.login_id);
        fetch_media_stream(
            app,
            conn.as_ref(),
            &source_url,
            &tmp,
            max_bytes,
            trusted_local,
            &mut mime_hint,
        )
        .await?;
    }
    let meta = tokio::fs::metadata(&tmp)
        .await
        .map_err(|e| ProtoError::new("io", format!("stat downloaded media: {e}")))?;
    if meta.len() == 0 {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ProtoError::new("io", "media download returned empty bytes"));
    }
    if meta.len() > max_bytes {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ProtoError::new(
            "too_large",
            format!("media {} bytes exceeds limit {}", meta.len(), max_bytes),
        ));
    }
    let (sha256, size_bytes) = hash_file(&tmp)
        .await
        .map_err(|e| ProtoError::new("io", format!("hash media: {e}")))?;
    tokio::fs::rename(&tmp, &dest).await.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        ProtoError::new("io", format!("rename media: {e}"))
    })?;
    let canon = dest
        .canonicalize()
        .map_err(|e| ProtoError::new("io", e.to_string()))?;
    if !canon.starts_with(&base_canon) {
        let _ = std::fs::remove_file(&dest);
        return Err(ProtoError::new("bad_params", "media path escapes data dir"));
    }
    let head = read_head(&canon, 32);
    let mime = mime_hint.unwrap_or_else(|| mime_for_bytes(&head, rel));
    let owner = if grant.login_id.is_empty() {
        "local:acumen"
    } else {
        &grant.login_id
    };
    let media = media_ref_from_file(
        raw_url,
        owner,
        &canon,
        &mime,
        max_bytes as usize,
        &sha256,
        size_bytes,
    );
    Ok(
        json!({"ok": true, "path": rel, "size": size_bytes, "sha256": sha256, "mime": mime, "media": media}),
    )
}

async fn write_bytes_atomic(
    tmp: &std::path::Path,
    dest: &std::path::Path,
    bytes: &[u8],
) -> Result<(), ProtoError> {
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::File::create(tmp)
        .await
        .map_err(|e| ProtoError::new("io", format!("create media temp: {e}")))?;
    file.write_all(bytes)
        .await
        .map_err(|e| ProtoError::new("io", format!("write media: {e}")))?;
    file.flush()
        .await
        .map_err(|e| ProtoError::new("io", format!("flush media: {e}")))?;
    drop(file);
    tokio::fs::rename(tmp, dest)
        .await
        .map_err(|e| ProtoError::new("io", format!("rename media: {e}")))?;
    Ok(())
}

async fn hash_file(path: &std::path::Path) -> std::io::Result<(String, u64)> {
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

fn is_connection_endpoint(conn: &crate::satori::Connection, raw_url: &str) -> bool {
    let Ok(target) = url::Url::parse(raw_url) else {
        return false;
    };
    url::Url::parse(&conn.endpoint).ok().is_some_and(|base| {
        base.host_str() == target.host_str()
            && base.port_or_known_default().unwrap_or(80)
                == target.port_or_known_default().unwrap_or(80)
    })
}

pub(crate) async fn fetch_media_stream(
    app: &Arc<App>,
    conn: Option<&crate::satori::Connection>,
    raw_url: &str,
    dest: &std::path::Path,
    max_bytes: u64,
    trusted_local: bool,
    mime_hint: &mut Option<String>,
) -> Result<(), ProtoError> {
    let client = crate::http::builder()
        .timeout(Duration::from_secs(120))
        .redirect(if trusted_local {
            reqwest::redirect::Policy::limited(4)
        } else {
            reqwest::redirect::Policy::none()
        })
        .build()
        .map_err(|e| ProtoError::new("http", e.to_string()))?;
    let mut current = raw_url.to_string();
    let max_hops = if trusted_local { 1 } else { 5 };
    for hop in 0..max_hops {
        let mut req = client.get(&current);
        if let Some(conn) = conn
            && is_connection_endpoint(conn, &current)
        {
            // 认证头只能发给本实例的 Satori 端点，绝不能把适配器令牌泄露给第三方媒体站。
            req = req
                .header("Satori-Platform", &conn.platform)
                .header("Satori-User-ID", &conn.self_id);
            if !conn.token.is_empty() {
                req = req.bearer_auth(&conn.token);
            }
        }
        let resp = req
            .send()
            .await
            .map_err(|e| ProtoError::new("http", format!("media fetch failed: {e}")))?;
        let status = resp.status();
        if !trusted_local && status.is_redirection() {
            let location = resp
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .trim();
            if location.is_empty() {
                return Err(ProtoError::new(
                    "http",
                    format!("media fetch redirect {} without location", status.as_u16()),
                ));
            }
            let base = url::Url::parse(&current)
                .map_err(|e| ProtoError::new("http", format!("bad media url: {e}")))?;
            let next = base
                .join(location)
                .or_else(|_| url::Url::parse(location))
                .map_err(|e| ProtoError::new("http", format!("bad redirect: {e}")))?;
            current = validate_url(next.as_str()).await?.to_string();
            if hop + 1 >= max_hops {
                break;
            }
            continue;
        }
        if !status.is_success() {
            return Err(ProtoError::new(
                "http",
                format!("media fetch HTTP {}", status.as_u16()),
            ));
        }
        if resp.content_length().is_some_and(|l| l > max_bytes) {
            return Err(ProtoError::new(
                "too_large",
                "media content-length exceeds limit",
            ));
        }
        if let Some(ct) = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            && !ct.is_empty()
            && !ct.starts_with("application/json")
        {
            *mime_hint = Some(ct.split(';').next().unwrap_or(ct).trim().to_string());
        }
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| ProtoError::new("io", format!("create media temp: {e}")))?;
        let mut stream = resp.bytes_stream();
        let mut written = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk =
                chunk.map_err(|e| ProtoError::new("http", format!("media read failed: {e}")))?;
            written += chunk.len() as u64;
            if written > max_bytes {
                drop(file);
                let _ = tokio::fs::remove_file(dest).await;
                return Err(ProtoError::new("too_large", "media body exceeds limit"));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| ProtoError::new("io", format!("write media: {e}")))?;
        }
        file.flush()
            .await
            .map_err(|e| ProtoError::new("io", format!("flush media: {e}")))?;
        drop(file);
        let _ = app;
        return Ok(());
    }
    Err(ProtoError::new("http", "media fetch too many redirects"))
}

pub(crate) fn safe_path_join(
    base: &std::path::Path,
    rel: &str,
) -> Result<std::path::PathBuf, ProtoError> {
    let candidate = base.join(rel);
    let parent = candidate
        .parent()
        .ok_or_else(|| ProtoError::new("bad_params", "path has no parent"))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| ProtoError::new("io", format!("create dir: {e}")))?;
    Ok(candidate)
}

/// 整页截图：CDP 量高后拉大视口整页截取，原始 PNG 写入插件数据目录 cache/full-*.png。
/// 切片与压缩降质由 webshot 插件用 image crate 完成，宿主不依赖图像编解码重库。
pub(crate) async fn screenshot_full_page(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: &Value,
) -> Result<Value, ProtoError> {
    let html = params.get("html").and_then(Value::as_str);
    let target_url = params
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if html.is_none() && target_url.is_none() {
        return Err(ProtoError::new("bad_params", "html or url required"));
    }
    if let Some(html) = html
        && (html.trim().is_empty() || html.len() > 512 * 1024)
    {
        return Err(ProtoError::new("bad_params", "html must be 1..=512 KiB"));
    }
    let width = params
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(608)
        .clamp(200, 2000) as u32;
    let scale = params
        .get("scale")
        .and_then(Value::as_f64)
        .unwrap_or(1.0)
        .clamp(1.0, 4.0);
    let image_format = if params.get("format").and_then(Value::as_str) == Some("jpeg") {
        "jpeg"
    } else {
        "png"
    };
    let quality = params
        .get("quality")
        .and_then(Value::as_u64)
        .unwrap_or(90)
        .clamp(30, 100) as u8;
    let min_height = params
        .get("min_height")
        .and_then(Value::as_u64)
        .or_else(|| params.get("height").and_then(Value::as_u64))
        .unwrap_or(800)
        .clamp(1, 30_000) as u32;
    let max_height = params
        .get("max_height")
        .and_then(Value::as_u64)
        .unwrap_or(30_000)
        .clamp(600, 60_000) as u32;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(25_000)
        .clamp(1000, 45_000);
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe screenshot path"));
    }
    let validated_url = match target_url {
        Some(url) => Some(validate_url(url).await?.to_string()),
        None => None,
    };
    let data_dir = app.instance.plugin_data_dir(&worker.feature);
    let cache_dir = data_dir.join("cache");
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| ProtoError::new("io", format!("create cache: {e}")))?;
    let measure_gaps = params.get("gaps").and_then(Value::as_bool).unwrap_or(false);
    let user_agent = params
        .get("user_agent")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let view = crate::cdp_shot::ViewOptions {
        user_agent,
        mobile: params
            .get("mobile")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        wechat_rehydrate: params
            .get("wechat_rehydrate")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        verify_path: params
            .get("verify_path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty()),
    };
    let shot = crate::cdp_shot::capture_formatted(
        if validated_url.is_some() { None } else { html },
        validated_url.as_deref(),
        width,
        scale,
        min_height,
        max_height,
        image_format,
        quality,
        measure_gaps,
        &view,
        Duration::from_millis(timeout_ms),
        &cache_dir,
    )
    .await
    .map_err(|e| {
        if e.starts_with(crate::cdp_shot::VERIFY_PAGE_PREFIX) {
            ProtoError::new("verification_page", e)
        } else if e.contains("timed out") {
            ProtoError::new("screenshot_timeout", e)
        } else {
            ProtoError::new("screenshot_failed", e)
        }
    })?;
    let ext = if image_format == "jpeg" { "jpg" } else { "png" };
    let raw_rel = format!("cache/full-{}.{ext}", crate::util::random_hex(8));
    let raw_path = safe_path_join(&data_dir, &raw_rel)?;
    std::fs::write(&raw_path, &shot.png)
        .map_err(|e| ProtoError::new("io", format!("write screenshot: {e}")))?;
    Ok(json!({
        "ok": true, "full_page": true, "raw_path": raw_rel, "bytes": shot.png.len(),
        "width": shot.width, "height": shot.height, "page_height": shot.page_height,
        "truncated": shot.truncated, "scale": scale, "format": image_format,
        "mime": if image_format == "jpeg" { "image/jpeg" } else { "image/png" },
        "gaps": shot.gaps.iter().map(|(top, bottom)| json!([top, bottom])).collect::<Vec<_>>(),
        "landed_url": shot.landed_url,
    }))
}

pub(crate) async fn screenshot_html(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "screenshot")?;
    let _grant = require_grant(app, worker, &params)?;
    if params
        .get("full_page")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return screenshot_full_page(app, worker, &params).await;
    }
    let html = params.get("html").and_then(Value::as_str);
    let target_url = params
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if html.is_none() && target_url.is_none() {
        return Err(ProtoError::new("bad_params", "html or url required"));
    }
    if let Some(html) = html
        && (html.trim().is_empty() || html.len() > 512 * 1024)
    {
        return Err(ProtoError::new("bad_params", "html must be 1..=512 KiB"));
    }
    let width = params
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(608)
        .clamp(200, 2000);
    let height = params
        .get("height")
        .and_then(Value::as_u64)
        .unwrap_or(800)
        .clamp(200, 8000);
    let scale = params
        .get("scale")
        .and_then(Value::as_f64)
        .unwrap_or(2.0)
        .clamp(1.0, 3.0);
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(20_000)
        .clamp(1000, 40_000);
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe screenshot path"));
    }
    let data_dir = app.instance.plugin_data_dir(&worker.feature);
    let dest = safe_path_join(&data_dir, rel)?;
    let stamp = crate::util::random_hex(8);
    let (target_arg, temp_html) = if let Some(url) = target_url {
        let validated = validate_url(url).await?;
        (validated.to_string(), None)
    } else {
        let html = html.unwrap_or("");
        let tmp_dir = data_dir.join("cache");
        std::fs::create_dir_all(&tmp_dir)
            .map_err(|e| ProtoError::new("io", format!("create cache: {e}")))?;
        let html_path = tmp_dir.join(format!("shot-{stamp}.html"));
        std::fs::write(&html_path, html.as_bytes())
            .map_err(|e| ProtoError::new("io", format!("write html: {e}")))?;
        (format!("file://{}", html_path.display()), Some(html_path))
    };
    let _ = std::fs::remove_file(&dest);
    let bin =
        crate::util::env_var("ACUMEN_CHROMIUM_BIN").unwrap_or_else(|_| "chromium-browser".into());
    let mut command = tokio::process::Command::new(&bin);
    command
        .args([
            "--headless",
            "--disable-gpu",
            "--no-sandbox",
            "--hide-scrollbars",
        ])
        .arg(format!("--window-size={width},{height}"))
        .arg(format!("--force-device-scale-factor={scale}"))
        .args(["--virtual-time-budget=4000"])
        .arg(format!("--screenshot={}", dest.display()))
        .arg(target_arg)
        .kill_on_drop(true);
    let output =
        match tokio::time::timeout(Duration::from_millis(timeout_ms), command.output()).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                if let Some(path) = &temp_html {
                    let _ = std::fs::remove_file(path);
                }
                return Err(ProtoError::new(
                    "screenshot_failed",
                    format!("cannot run {bin}: {error}"),
                ));
            }
            Err(_) => {
                if let Some(path) = &temp_html {
                    let _ = std::fs::remove_file(path);
                }
                return Err(ProtoError::new(
                    "screenshot_timeout",
                    "chromium screenshot timed out",
                ));
            }
        };
    if let Some(path) = &temp_html {
        let _ = std::fs::remove_file(path);
    }
    if !dest.is_file() {
        let _ = std::fs::remove_file(&dest);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ProtoError::new(
            "screenshot_failed",
            format!(
                "chromium produced no image: {}",
                stderr.chars().take(200).collect::<String>()
            ),
        ));
    }
    let bytes =
        std::fs::read(&dest).map_err(|e| ProtoError::new("io", format!("read screenshot: {e}")))?;
    if bytes.len() < 100 || bytes.len() > 16 * 1024 * 1024 {
        let _ = std::fs::remove_file(&dest);
        return Err(ProtoError::new(
            "screenshot_failed",
            "screenshot size invalid",
        ));
    }
    let sha = crate::util::sha256_hex(&bytes);
    Ok(json!({"ok": true, "path": rel, "size": bytes.len(), "sha256": sha}))
}

pub(crate) async fn notify(
    _app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "notify")?;
    let _grant = require_grant(_app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "notify id required"))?;
    let title = params
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("知微");
    let content = params.get("content").and_then(Value::as_str).unwrap_or("");
    if title.chars().count() > 200 || content.chars().count() > 4000 || id.len() > 120 {
        return Err(ProtoError::new("bad_params", "notification too large"));
    }
    let bin =
        crate::util::env_var("ACUMEN_NOTIFY_BIN").unwrap_or_else(|_| "termux-notification".into());
    let mut command = tokio::process::Command::new(bin);
    command
        .args(["--id", id, "--title", title, "--content", content])
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(4), command.output()).await {
        Ok(Ok(output)) if output.status.success() => Ok(json!({"ok": true})),
        Ok(Ok(output)) => Err(ProtoError::new(
            "notify_failed",
            format!("notification command exited with {}", output.status),
        )),
        Ok(Err(error)) => Err(ProtoError::new(
            "notify_unavailable",
            format!("cannot run termux-notification: {error}"),
        )),
        Err(_) => Err(ProtoError::new(
            "notify_timeout",
            "notification command timed out",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_credentials_only_attach_to_adapter_endpoint() {
        let conn = crate::satori::Connection {
            connection_id: 1,
            login_id: "red:1".into(),
            platform: "red".into(),
            adapter: "satori-qq".into(),
            self_id: "1".into(),
            endpoint: "http://127.0.0.1:5700".into(),
            token: "secret".into(),
            online: true,
            events_live: true,
            connected_at: 0,
            last_pong: 0,
            session_id: String::new(),
            session_epoch: 0,
            profile: Default::default(),
            platform_profile: None,
            capability: None,
            capabilities_stale: false,
        };
        assert!(is_connection_endpoint(
            &conn,
            "http://127.0.0.1:5700/v1/internal/red/1/_tmp/a"
        ));
        assert!(!is_connection_endpoint(
            &conn,
            "http://wxapp.tc.qq.com/262/20304/stodownload"
        ));
        assert!(!is_connection_endpoint(
            &conn,
            "https://127.0.0.1:6000/v1/internal/red/1/_tmp/a"
        ));
    }
}
