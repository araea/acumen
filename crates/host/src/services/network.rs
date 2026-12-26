use super::*;

pub(crate) fn blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_multicast()
        }
    }
}

pub(crate) async fn validate_url(raw: &str) -> Result<url::Url, ProtoError> {
    let url =
        url::Url::parse(raw).map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProtoError::new("bad_params", "only http/https allowed"));
    }
    if crate::util::env_var("ACUMEN_ALLOW_PRIVATE_HTTP")
        .ok()
        .as_deref()
        == Some("1")
    {
        return Ok(url);
    }
    let host = url.host_str().unwrap_or("").to_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(ProtoError::new("network_denied", "local host is blocked"));
    }
    if let Ok(ip) = host
        .trim_matches(|c| c == '[' || c == ']')
        .parse::<std::net::IpAddr>()
    {
        if blocked_ip(ip) {
            return Err(ProtoError::new(
                "network_denied",
                "private address is blocked",
            ));
        }
        return Ok(url);
    }
    let port = url.port_or_known_default().unwrap_or(80);
    match tokio::net::lookup_host((host.as_str(), port)).await {
        Ok(addrs) => {
            let mut any = false;
            for addr in addrs {
                any = true;
                if blocked_ip(addr.ip()) {
                    return Err(ProtoError::new(
                        "network_denied",
                        "host resolves to a private address",
                    ));
                }
            }
            if !any {
                return Err(ProtoError::retryable("dns", "host resolved to no address"));
            }
        }
        Err(error) => {
            return Err(ProtoError::retryable(
                "dns",
                format!("resolve {host}: {error}"),
            ));
        }
    }
    Ok(url)
}

pub(crate) fn header_map(response: &reqwest::Response) -> Value {
    let mut map = serde_json::Map::new();
    for (name, value) in response.headers() {
        if let Ok(text) = value.to_str() {
            let key = name.as_str().to_ascii_lowercase();
            // 重复的同名头（尤其 set-cookie）不能互相覆盖：按出现顺序用换行拼在一起。
            match map.get_mut(&key) {
                Some(Value::String(existing)) => {
                    existing.push('\n');
                    existing.push_str(text);
                }
                _ => {
                    map.insert(key, json!(text));
                }
            }
        }
    }
    Value::Object(map)
}

pub(crate) fn check_url(raw: &str) -> Result<url::Url, ProtoError> {
    let url =
        url::Url::parse(raw).map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProtoError::new("bad_params", "only http/https allowed"));
    }
    let host = url.host_str().unwrap_or("").to_lowercase();
    if crate::util::env_var("ACUMEN_ALLOW_PRIVATE_HTTP")
        .ok()
        .as_deref()
        == Some("1")
    {
        return Ok(url);
    }
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(ProtoError::new("network_denied", "local host is blocked"));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        let blocked = match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
        };
        if blocked {
            return Err(ProtoError::new(
                "network_denied",
                "private address is blocked",
            ));
        }
    }
    Ok(url)
}

pub(crate) fn allowed_method(raw: &str) -> Result<reqwest::Method, ProtoError> {
    match raw.to_ascii_uppercase().as_str() {
        "GET" => Ok(reqwest::Method::GET),
        "POST" => Ok(reqwest::Method::POST),
        "PUT" => Ok(reqwest::Method::PUT),
        "PATCH" => Ok(reqwest::Method::PATCH),
        "DELETE" => Ok(reqwest::Method::DELETE),
        "HEAD" => Ok(reqwest::Method::HEAD),
        other => Err(ProtoError::new(
            "bad_params",
            format!("unsupported http method {other}"),
        )),
    }
}

pub(crate) fn apply_headers(
    mut req: reqwest::RequestBuilder,
    params: &Value,
) -> reqwest::RequestBuilder {
    if let Some(headers) = params.get("headers").and_then(Value::as_object) {
        for (key, value) in headers {
            if let Some(value) = value.as_str() {
                req = req.header(key.as_str(), value);
            }
        }
    }
    req
}

pub(crate) async fn http_request(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "network")?;
    let grant = require_grant(app, worker, &params)?;
    let raw_url = params
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
    let url = validate_url(raw_url).await?;
    let method = allowed_method(
        params
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET"),
    )?;
    let response_file = params
        .get("response_file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let response_cap: u64 = if response_file.is_some() {
        64 * 1024 * 1024
    } else {
        16 * 1024 * 1024
    };
    let max_bytes = params
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(512 * 1024)
        .clamp(1, response_cap) as usize;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(20_000)
        .clamp(500, 600_000);
    let client = crate::http::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ProtoError::new("http", e.to_string()))?;
    let mut req = client.request(method, url.clone());
    req = apply_headers(req, &params);
    // 大请求体不走 JSON/帧传输：插件先把原始字节写到自己的数据目录，这里按安全相对路径读取后直接作为 HTTP body 发出。
    // 这样突破 1 MiB 协议帧与 2 MiB 字符串 body 限制，DeepSeek 图片搜索等 48 MiB 级请求也能稳定提交。
    if let Some(body) = params.get("body").and_then(Value::as_str) {
        if body.len() > 2 * 1024 * 1024 {
            return Err(ProtoError::new("bad_params", "request body exceeds 2 MiB"));
        }
        req = req.body(body.to_string());
    } else if let Some(body_b64) = params.get("body_base64").and_then(Value::as_str) {
        use base64::Engine as _;
        if body_b64.len() > 24 * 1024 * 1024 {
            return Err(ProtoError::new(
                "bad_params",
                "base64 request body exceeds 24 MiB",
            ));
        }
        let raw = base64::engine::general_purpose::STANDARD
            .decode(body_b64)
            .map_err(|e| ProtoError::new("bad_params", format!("invalid body_base64: {e}")))?;
        if raw.len() > 16 * 1024 * 1024 {
            return Err(ProtoError::new("bad_params", "request body exceeds 16 MiB"));
        }
        req = req.body(raw);
    } else if let Some(rel) = params
        .get("body_file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (base_canon, full) = plugin_data_file_path(app, worker, rel)?;
        let canon = full
            .canonicalize()
            .map_err(|e| ProtoError::new("not_found", format!("body_file not found: {e}")))?;
        if !canon.starts_with(&base_canon) {
            return Err(ProtoError::new(
                "bad_params",
                "body_file escapes plugin data directory",
            ));
        }
        let meta = std::fs::metadata(&canon)
            .map_err(|e| ProtoError::new("io", format!("stat body_file: {e}")))?;
        if !meta.is_file() {
            return Err(ProtoError::new(
                "bad_params",
                "body_file is not a regular file",
            ));
        }
        if meta.len() > 48 * 1024 * 1024 {
            return Err(ProtoError::new("too_large", "request body exceeds 48 MiB"));
        }
        let raw = std::fs::read(&canon)
            .map_err(|e| ProtoError::new("io", format!("read body_file: {e}")))?;
        req = req.body(raw);
    }
    let response = cancellable(app, &grant, req.send())
        .await?
        .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
    let status = response.status().as_u16();
    let headers = header_map(&response);
    if let Some(len) = response.content_length() {
        if len > (max_bytes as u64) * 4 + 65536 {
            return Err(ProtoError::new(
                "too_large",
                format!("response is {len} bytes"),
            ));
        }
    }
    let bytes = cancellable(app, &grant, response.bytes())
        .await?
        .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
    let truncated = bytes.len() > max_bytes;
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let body = if response_file.is_some() {
        // 落盘时只回传一小段预览（错误响应的 message 也能带回去），避免响应体把协议帧撑爆。
        String::from_utf8_lossy(&slice[..slice.len().min(16 * 1024)])
            .chars()
            .take(4000)
            .collect()
    } else {
        String::from_utf8_lossy(slice).to_string()
    };
    let mut result = json!({"status": status, "headers": headers, "body": body, "truncated": truncated, "url": url.as_str()});
    if let Some(rel) = response_file {
        let (base_canon, dest) = plugin_data_file_path(app, worker, rel)?;
        crate::util::atomic_write(&dest, slice, 0o600)
            .map_err(|e| ProtoError::new("io", format!("write response_file: {e}")))?;
        let canon = dest
            .canonicalize()
            .map_err(|e| ProtoError::new("io", format!("canonicalize response_file: {e}")))?;
        if !canon.starts_with(&base_canon) {
            let _ = std::fs::remove_file(&dest);
            return Err(ProtoError::new(
                "bad_params",
                "response_file escapes plugin data directory",
            ));
        }
        result["saved"] = json!(true);
        result["path"] = json!(rel);
        result["size"] = json!(slice.len());
        result["sha256"] = json!(crate::util::sha256_hex(slice));
    } else if params
        .get("response_base64")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        use base64::Engine as _;
        result["body_base64"] = json!(base64::engine::general_purpose::STANDARD.encode(slice));
    }
    Ok(result)
}

pub(crate) async fn http_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let mut req = params.clone();
    if let Some(obj) = req.as_object_mut() {
        obj.insert("method".into(), json!("GET"));
    }
    let result = http_request(app, worker, req).await?;
    Ok(json!({
        "status": result.get("status").cloned().unwrap_or(json!(0)),
        "body": result.get("body").cloned().unwrap_or(json!("")),
        "truncated": result.get("truncated").cloned().unwrap_or(json!(false)),
        "url": result.get("url").cloned().unwrap_or(json!("")),
        "headers": result.get("headers").cloned().unwrap_or(json!({}))
    }))
}

/// 插件更新自身配置（只能改 worker.feature 对应的那一节），走宿主统一的校验、备份、热加载链路。
/// 这样聊天指令、专用面板与 WebUI 改的是同一份 config.toml，不再用 KV 覆盖配置造成“改了不生效”。

pub(crate) async fn http_download(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "network")?;
    let grant = require_grant(app, worker, &params)?;
    let raw_url = params
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
    let url = validate_url(raw_url).await?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe download path"));
    }
    let max_bytes = params
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(8 * 1024 * 1024)
        .clamp(1, 64 * 1024 * 1024) as usize;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(120_000)
        .clamp(1000, 600_000);
    let client = crate::http::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ProtoError::new("http", e.to_string()))?;
    let method = allowed_method(
        params
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET"),
    )?;
    let body = params
        .get("body")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(body) = &body {
        if body.len() > 2 * 1024 * 1024 {
            return Err(ProtoError::new("bad_params", "request body exceeds 2 MiB"));
        }
    }
    let mut current = url.clone();
    for _ in 0..6 {
        let mut req = apply_headers(client.request(method.clone(), current.clone()), &params);
        if let Some(body) = &body {
            req = req.body(body.clone());
        }
        let response = cancellable(app, &grant, req.send())
            .await?
            .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
        let status = response.status().as_u16();
        let headers = header_map(&response);
        if (300..400).contains(&status) {
            let location = headers
                .get("location")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if location.is_empty() {
                return Ok(
                    json!({"status": status, "headers": headers, "saved": false, "url": current.as_str()}),
                );
            }
            let next = current
                .join(location)
                .or_else(|_| url::Url::parse(location))
                .map_err(|e| ProtoError::new("http", format!("bad redirect: {e}")))?;
            current = validate_url(next.as_str()).await?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Ok(
                json!({"status": status, "headers": headers, "saved": false, "url": current.as_str()}),
            );
        }
        if let Some(len) = response.content_length() {
            if len > max_bytes as u64 {
                return Err(ProtoError::new(
                    "too_large",
                    format!("download is {len} bytes, limit {max_bytes}"),
                ));
            }
        }
        let bytes = cancellable(app, &grant, response.bytes())
            .await?
            .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
        if bytes.len() > max_bytes {
            return Err(ProtoError::new(
                "too_large",
                format!("download is {} bytes, limit {max_bytes}", bytes.len()),
            ));
        }
        let dest = app.instance.plugin_data_dir(&worker.feature).join(rel);
        crate::util::atomic_write(&dest, &bytes, 0o600)
            .map_err(|e| ProtoError::new("io", format!("write download: {e}")))?;
        return Ok(json!({
            "status": status, "headers": headers, "saved": true, "path": rel,
            "size": bytes.len(), "sha256": crate::util::sha256_hex(&bytes), "url": current.as_str()
        }));
    }
    Err(ProtoError::new("http", "too many redirects"))
}
