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
    let bytes =
        std::fs::read(&canonical).map_err(|e| ProtoError::new("io", format!("read file: {e}")))?;
    if bytes.is_empty() || bytes.len() > 64 * 1024 * 1024 {
        return Err(ProtoError::new(
            "too_large",
            "upload_media requires 1 byte..=64 MiB file",
        ));
    }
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
        .filter(|s| !s.is_empty())
        .unwrap_or("application/octet-stream");
    let url = app
        .satori
        .upload_file(&grant.login_id, &name, mime, bytes)
        .await
        .map_err(|e| {
            ProtoError::new(
                "action_failed",
                format!("upload.create failed: {}", e.message),
            )
        })?;
    Ok(json!({"ok": true, "url": url}))
}

/// 下载图片/语音等媒体到插件数据目录：支持 internal: 资源链接、Satori 端点 URL、公网 http(s)、file:// 与 base64:/data:。
/// 对 internal: 和本实例 Satori 端点直接内网取回（不受 SSRF 公网限制），其余 http(s) 仍走 validate_url SSRF 校验。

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
        .clamp(1024, 64 * 1024 * 1024) as usize;
    let (base_canon, dest) = plugin_data_file_path(app, worker, rel)?;

    let mut bytes: Option<Vec<u8>> = None;
    if let Some(b64) = raw_url.strip_prefix("base64://") {
        use base64::Engine;
        let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
        if clean.len() > max_bytes.saturating_mul(2) {
            return Err(ProtoError::new("too_large", "base64 media too large"));
        }
        bytes = base64::engine::general_purpose::STANDARD.decode(clean).ok();
    } else if let Some(rest) = raw_url.strip_prefix("data:") {
        if let Some((_, payload)) = rest.split_once(";base64,") {
            use base64::Engine;
            if payload.len() > max_bytes.saturating_mul(2) {
                return Err(ProtoError::new("too_large", "data uri too large"));
            }
            bytes = base64::engine::general_purpose::STANDARD
                .decode(payload)
                .ok();
        }
    } else if raw_url.starts_with("internal:") {
        // internal:<platform>/<selfId>/<path>
        let tail = raw_url.trim_start_matches("internal:");
        let mut it = tail.splitn(3, '/');
        let (plat, sid, sub) = (
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
        );
        if plat.is_empty() || sid.is_empty() || !sub.starts_with("_tmp/") || sub.contains("..") {
            return Err(ProtoError::new(
                "bad_params",
                "malformed internal media url",
            ));
        }
        let conn = app
            .satori
            .lookup_connection(&grant.login_id)
            .ok_or_else(|| ProtoError::new("not_connected", "login not connected"))?;
        let url = format!(
            "{}/v1/internal/{}/{}/{}",
            conn.endpoint.trim_end_matches('/'),
            plat,
            sid,
            sub
        );
        bytes = Some(fetch_media_http(app, &conn, &url, max_bytes, true).await?);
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
        if is_satori_endpoint {
            let conn = app
                .satori
                .lookup_connection(&grant.login_id)
                .ok_or_else(|| ProtoError::new("not_connected", "login not connected"))?;
            bytes = Some(fetch_media_http(app, &conn, raw_url, max_bytes, true).await?);
        } else {
            let _ = validate_url(raw_url).await?;
            let conn = app
                .satori
                .lookup_connection(&grant.login_id)
                .ok_or_else(|| ProtoError::new("not_connected", "login not connected"))?;
            bytes = Some(fetch_media_http(app, &conn, raw_url, max_bytes, false).await?);
        }
    } else {
        return Err(ProtoError::new(
            "bad_params",
            "unsupported media url scheme (use internal:, http(s), base64:// or data:)",
        ));
    };

    let bytes = bytes
        .filter(|b| !b.is_empty())
        .ok_or_else(|| ProtoError::new("io", "media download returned empty bytes"))?;
    if bytes.len() > max_bytes {
        return Err(ProtoError::new(
            "too_large",
            format!("media {} bytes exceeds limit {}", bytes.len(), max_bytes),
        ));
    }
    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, &bytes).map_err(|e| ProtoError::new("io", format!("write media: {e}")))?;
    std::fs::rename(&tmp, &dest).map_err(|e| {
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
    Ok(json!({"ok": true, "path": rel, "size": bytes.len()}))
}

pub(crate) async fn fetch_media_http(
    app: &Arc<App>,
    conn: &crate::satori::Connection,
    raw_url: &str,
    max_bytes: usize,
    trusted_local: bool,
) -> Result<Vec<u8>, ProtoError> {
    let _ = app;
    let mut req = crate::http::builder()
        .timeout(Duration::from_secs(25))
        .redirect(if trusted_local {
            reqwest::redirect::Policy::limited(4)
        } else {
            reqwest::redirect::Policy::none()
        })
        .build()
        .map_err(|e| ProtoError::new("http", e.to_string()))?
        .get(raw_url)
        .header("Satori-Platform", &conn.platform)
        .header("Satori-User-ID", &conn.self_id);
    if !conn.token.is_empty() {
        req = req.bearer_auth(&conn.token);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| ProtoError::new("http", format!("media fetch failed: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(ProtoError::new(
            "http",
            format!("media fetch HTTP {}", status.as_u16()),
        ));
    }
    if resp.content_length().is_some_and(|l| l > max_bytes as u64) {
        return Err(ProtoError::new(
            "too_large",
            "media content-length exceeds limit",
        ));
    }
    let data = resp
        .bytes()
        .await
        .map_err(|e| ProtoError::new("http", format!("media read failed: {e}")))?;
    if data.len() > max_bytes {
        return Err(ProtoError::new("too_large", "media body exceeds limit"));
    }
    Ok(data.to_vec())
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
    if let Some(html) = html {
        if html.trim().is_empty() || html.len() > 512 * 1024 {
            return Err(ProtoError::new("bad_params", "html must be 1..=512 KiB"));
        }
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
    if let Some(html) = html {
        if html.trim().is_empty() || html.len() > 512 * 1024 {
            return Err(ProtoError::new("bad_params", "html must be 1..=512 KiB"));
        }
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
