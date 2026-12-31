//! 媒体生成房间：仅保留 Qwen Image 3.5 图像生成。
//! 产物下载到 data/oai/out/media/ 后发送到当前会话；发送带稳定
//! op_id，重试不重复副作用；所有外部请求限时、错误回一句原因。
use crate::state::{self, OaiCfg, StoredConfig};
use acumen_sdk::PluginContext;
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::Instant;

async fn http_json(
    ctx: &PluginContext,
    method: &str,
    url: &str,
    key: &str,
    body: Option<&Value>,
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<(u64, Value, String), String> {
    let headers = json!({
        "Content-Type": "application/json",
        "Authorization": format!("Bearer {key}"),
    });
    // 带参考图的图像请求 JSON 可能包含多张 Base64 图片，远超 2 MiB 字符串 body 上限；
    // 统一走 body_file / response_file 文件通道，避免大图请求被宿主提前拒绝。
    let Some(body_text) = body.map(|b| b.to_string()) else {
        let resp = ctx
            .http_request_with_timeout(method, url, headers, None, max_bytes, timeout_ms)
            .await
            .map_err(|e| format!("请求 {url} 失败：{}", e.message))?;
        let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
        let text = resp
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        return Ok((status, value, text));
    };
    let req_rel = crate::fetch::temp_rel("media-req", "json");
    let resp_rel = crate::fetch::temp_rel("media-resp", "json");
    let req_path = ctx.data_dir().join(&req_rel);
    let resp_path = ctx.data_dir().join(&resp_rel);
    crate::fetch::write_temp(ctx, &req_rel, body_text.as_bytes())?;
    let params = json!({
        "method": method,
        "url": url,
        "headers": headers,
        "body_file": req_rel,
        "response_file": resp_rel,
        "max_bytes": max_bytes,
        "timeout_ms": timeout_ms,
    });
    let result = ctx
        .call_timeout("http_request", params, timeout_ms + 2_500)
        .await;
    let resp = match result {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_file(&req_path);
            let _ = std::fs::remove_file(&resp_path);
            return Err(format!("请求 {url} 失败：{}", e.message));
        }
    };
    let text = std::fs::read_to_string(&resp_path).unwrap_or_else(|_| {
        resp.get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    });
    let _ = std::fs::remove_file(&req_path);
    let _ = std::fs::remove_file(&resp_path);
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok((status, value, text))
}

fn api_error(value: &Value, raw: &str) -> String {
    let msg = value
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| value.pointer("/error/message").and_then(Value::as_str))
        .unwrap_or("")
        .trim();
    if !msg.is_empty() {
        msg.to_string()
    } else {
        raw.chars().take(240).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ImageOptions {
    prompt: String,
    size: Option<String>,
    n: u32,
    prompt_extend: bool,
    force_rgba: bool,
    consistent_edit: bool,
    seed: Option<u32>,
}

impl Default for ImageOptions {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            size: None,
            n: 1,
            prompt_extend: true,
            force_rgba: false,
            consistent_edit: false,
            seed: None,
        }
    }
}

fn parse_image_options(input: &str) -> ImageOptions {
    let mut opts = ImageOptions::default();
    let mut words = Vec::new();
    let mut it = input.split_whitespace().peekable();
    while let Some(tok) = it.next() {
        match tok.to_ascii_lowercase().as_str() {
            "--size" | "-s" | "尺寸" => {
                if let Some(v) = it.peek().copied().filter(|v| {
                    let v = v.to_ascii_lowercase();
                    v == "auto"
                        || v.split_once('x').is_some_and(|(a, b)| {
                            a.chars().all(|c| c.is_ascii_digit())
                                && b.chars().all(|c| c.is_ascii_digit())
                                && !a.is_empty()
                                && !b.is_empty()
                        })
                }) {
                    opts.size = Some(v.to_ascii_lowercase());
                    it.next();
                } else {
                    words.push(tok);
                }
            }
            "--n" | "--count" | "--数量" | "数量" => {
                if let Some(v) = it.peek().copied().and_then(|v| v.parse::<u32>().ok()) {
                    opts.n = v.clamp(1, 6);
                    it.next();
                } else {
                    words.push(tok);
                }
            }
            "--seed" | "种子" => {
                if let Some(v) = it.peek().copied().and_then(|v| v.parse::<u32>().ok()) {
                    opts.seed = Some(v.min(2_147_483_647));
                    it.next();
                } else {
                    words.push(tok);
                }
            }
            "--no-extend" | "--prompt-extend=false" | "--直出" => opts.prompt_extend = false,
            "--extend" | "--prompt-extend" | "--prompt-extend=true" => opts.prompt_extend = true,
            "--rgba" | "--force-rgba" | "--transparent" | "--透明" => opts.force_rgba = true,
            "--consistent-edit" | "--consistent" | "--连续编辑" => opts.consistent_edit = true,
            _ => words.push(tok),
        }
    }
    opts.prompt = words.join(" ");
    opts
}

pub fn is_image_model(model: &str) -> bool {
    is_qwen_image_35_model(model)
}

pub fn is_qwen_image_35_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let bare = lower.rsplit('/').next().unwrap_or(&lower);
    bare == "qwen-image-3.5"
}

fn is_qwen_dashscope_endpoint(endpoint: &state::Endpoint) -> bool {
    if !is_qwen_image_35_model(&endpoint.model) {
        return false;
    }
    let provider = endpoint
        .provider
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let base = endpoint.base.to_ascii_lowercase();
    provider == "qwen"
        || base.contains("dashscope")
        || base.contains("maas.")
        || base.contains("qwencloud")
}

fn dashscope_root(base: &str) -> String {
    let mut root = base.trim().trim_end_matches('/').to_string();
    for suffix in ["/compatible-mode/v1", "/api/v1", "/v1"] {
        if let Some(stripped) = root.strip_suffix(suffix) {
            root = stripped.trim_end_matches('/').to_string();
            break;
        }
    }
    root
}

fn qwen_size(size: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = size.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if raw.eq_ignore_ascii_case("auto") {
        // 官方文档：不指定 size 时由模型按提示词自动推荐分辨率。
        return Ok(None);
    }
    let normalized = raw.replace('x', "*").replace('X', "*");
    let (w, h) = normalized
        .split_once('*')
        .ok_or_else(|| format!("Qwen Image 尺寸格式应为 宽*高：{raw}"))?;
    let width: u32 = w
        .trim()
        .parse()
        .map_err(|_| format!("Qwen Image 尺寸宽度无效：{raw}"))?;
    let height: u32 = h
        .trim()
        .parse()
        .map_err(|_| format!("Qwen Image 尺寸高度无效：{raw}"))?;
    if width == 0 || height == 0 {
        return Err(format!("Qwen Image 尺寸必须为正数：{raw}"));
    }
    let total = u64::from(width) * u64::from(height);
    let (lo, hi) = (512u64 * 512, 2048u64 * 2048);
    if !(lo..=hi).contains(&total) {
        return Err(format!(
            "Qwen Image 尺寸总像素需在 512*512 到 2048*2048 之间，当前 {width}*{height}"
        ));
    }
    // 官方约束宽高比 1:8 到 8:1；用乘法精确判断避免小数截断。
    if u64::from(width.max(height)) > u64::from(width.min(height)).saturating_mul(8) {
        return Err(format!(
            "Qwen Image 宽高比需在 1:8 到 8:1 之间，当前 {width}*{height}"
        ));
    }
    Ok(Some(format!("{width}*{height}")))
}

/// Qwen Image 3.5 官方支持最多 10 张参考图。
fn qwen_ref_limit() -> usize {
    10
}

fn detect_mime(bytes: &[u8]) -> (&'static str, &'static str) {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return ("png", "image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        return ("jpg", "image/jpeg");
    }
    if bytes.starts_with(b"GIF8") {
        return ("gif", "image/gif");
    }
    if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return ("webp", "image/webp");
    }
    ("jpg", "image/jpeg")
}

fn safe_job_id(job_id: &str) -> String {
    let value: String = job_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(48)
        .collect();
    if value.is_empty() {
        "image".into()
    } else {
        value
    }
}

fn image_file_to_data_url(path: &std::path::Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("读图片元数据失败：{e}"))?;
    if meta.len() == 0 || meta.len() > 10 * 1024 * 1024 {
        return Err(format!("图片大小不合适（{} 字节）", meta.len()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("读图片失败：{e}"))?;
    image_bytes_to_data_url(&bytes)
}

fn image_bytes_to_data_url(bytes: &[u8]) -> Result<String, String> {
    let mut image = image::load_from_memory(bytes).map_err(|e| format!("图片解码失败：{e}"))?;
    if image.width() > 2048 || image.height() > 2048 {
        image = image.thumbnail(2048, 2048);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    use image::ImageEncoder as _;
    let rgb = image.to_rgb8();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("图片转 PNG 失败：{e}"))?;
    Ok(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    ))
}

async fn image_input_data_url(ctx: &PluginContext, source: &str) -> Result<String, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("参考图路径不能为空".into());
    }
    if source.starts_with("https://") || source.starts_with("http://") {
        return Ok(source.to_string());
    }
    if source.starts_with("data:image/") {
        return Ok(source.to_string());
    }
    if source.starts_with("internal:") {
        let bytes = crate::fetch::fetch_media_bytes(ctx, source, "imgref", 10 * 1024 * 1024).await?;
        return image_bytes_to_data_url(&bytes);
    }
    let inbox_name = source.strip_prefix("inbox/").unwrap_or(source);
    if let Some(path) = crate::attachments::inbox_path(ctx, inbox_name) {
        return image_file_to_data_url(&path);
    }
    let path = if std::path::Path::new(source).is_absolute() {
        std::path::PathBuf::from(source)
    } else {
        crate::local::workspace_path(ctx, source)?
    };
    image_file_to_data_url(&path)
}

async fn send_image_payloads(
    ctx: &PluginContext,
    payloads: &[(Option<String>, Option<String>)],
    reply_to: Option<&str>,
    job_id: &str,
    label: &str,
) -> Result<(usize, bool), String> {
    let out_dir = ctx.data_dir().join("out/media");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建输出目录失败：{e}"))?;
    let stamp = chrono::Utc::now().timestamp_millis();
    let safe_id = safe_job_id(job_id);
    let mut sent = 0usize;
    for (i, (img_url, b64)) in payloads.iter().take(6).enumerate() {
        let bytes = if let Some(raw) = b64.as_deref() {
            let encoded = raw.split_once(',').map(|(_, data)| data).unwrap_or(raw);
            base64::engine::general_purpose::STANDARD
                .decode(encoded.trim())
                .ok()
        } else if let Some(img_url) = img_url.as_deref() {
            if let Some(rest) = img_url.strip_prefix("data:image/") {
                rest.split_once(',').and_then(|(_, data)| {
                    base64::engine::general_purpose::STANDARD
                        .decode(data.trim())
                        .ok()
                })
            } else {
                let rel = format!("out/media/download-{safe_id}-{i}.bin");
                let headers = json!({ "User-Agent": "Acumen-OAI/1" });
                match ctx
                    .http_download(img_url, &rel, headers, 32 * 1024 * 1024)
                    .await
                {
                    Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {
                        let data = std::fs::read(ctx.data_dir().join(&rel)).ok();
                        let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
                        data
                    }
                    Ok(v) => {
                        let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
                        ctx.log(
                            "warn",
                            &format!(
                                "image download failed status={}",
                                v.get("status").and_then(Value::as_u64).unwrap_or(0)
                            ),
                        );
                        None
                    }
                    Err(e) => {
                        let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
                        ctx.log("warn", &format!("image download error: {}", e.message));
                        None
                    }
                }
            }
        } else {
            None
        };
        let Some(bytes) = bytes.filter(|b| b.len() >= 32 && b.len() <= 32 * 1024 * 1024) else {
            continue;
        };
        let (ext, mime) = detect_mime(&bytes);
        let filename = format!("img-{safe_id}-{stamp}-{i}.{ext}");
        let rel = format!("out/media/{filename}");
        std::fs::write(ctx.data_dir().join(&rel), &bytes)
            .map_err(|e| format!("写图片失败：{e}"))?;
        let params = json!({
            "path": rel,
            "name": format!("{label}-{stamp}-{i}.{ext}"),
            "mime": mime,
            "image": true,
            "reply_to": if i == 0 { reply_to } else { None },
            "op_id": format!("job:{safe_id}:img:{i}"),
        });
        match ctx.call_timeout("send_file", params, 30_000).await {
            Ok(_) => {
                sent += 1;
                let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
            }
            Err(error) if error.code == "send_unknown" => {
                let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
                return Ok((sent, true));
            }
            Err(error) => {
                let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
                ctx.log("warn", &format!("send image failed: {}", error.message));
            }
        }
    }
    if sent == 0 {
        return Err(format!("{label}接口没有返回可用图片"));
    }
    Ok((sent, false))
}

async fn generate_qwen_image(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    endpoint: &state::Endpoint,
    opts: &ImageOptions,
    source_images: &[String],
    reply_to: Option<&str>,
    job_id: &str,
) -> Result<String, String> {
    // consistent_edit 只对单张参考图有效；模型在多图合成时可能误设该开关，这里自动降级
    // 为普通多图编辑，避免整次生成失败。用户显式要求且只有一张参考图时保持原语义。
    let ref_limit = qwen_ref_limit();
    let refs: Vec<&String> = source_images.iter().take(ref_limit).collect();
    let consistent_edit = opts.consistent_edit && refs.len() == 1;
    if opts.consistent_edit && !consistent_edit {
        ctx.log(
            "info",
            &format!(
                "Qwen Image consistent_edit ignored: {} reference images",
                refs.len()
            ),
        );
    }
    if consistent_edit && opts.force_rgba {
        return Err("Qwen Image 的 consistent_edit 与 force_rgba 不能同时开启".into());
    }
    let mut content = Vec::new();
    for source in &refs {
        content.push(json!({"image": image_input_data_url(ctx, source).await?}));
    }
    content.push(json!({"text": opts.prompt.trim()}));
    let mut parameters = json!({
        "n": opts.n,
        "prompt_extend": opts.prompt_extend,
    });
    if opts.prompt_extend {
        // 质量优先：开启提示词改写思考，并使用 Qwen Image 3.5 的 agent 改写。
        parameters["enable_thinking"] = json!(true);
        parameters["prompt_extend_mode"] = json!("agent");
    }
    if let Some(size) = qwen_size(opts.size.as_deref())? {
        parameters["size"] = json!(size);
    }
    if let Some(seed) = opts.seed {
        parameters["seed"] = json!(seed);
    }
    if opts.force_rgba {
        parameters["force_rgba"] = json!(true);
    }
    if consistent_edit {
        parameters["consistent_edit"] = json!(true);
    }
    let body = json!({
        "model": endpoint.model,
        "input": {"messages": [{"role": "user", "content": content}]},
        "parameters": parameters,
    });
    let url = format!(
        "{}/api/v1/services/aigc/multimodal-generation/generation",
        dashscope_root(&endpoint.base)
    );
    // 官方 OpenAI 兼容文档建议图像生成从 600 秒起设置客户端超时（多图/并发更慢），
    // 同步生成在高峰期可达 3 分钟以上；统一给满 600 秒，避免中途掐断。
    let timeout_ms = cfg.request_timeout_ms().max(600_000).clamp(60_000, 600_000);
    let started = Instant::now();
    let (status, value, raw) = http_json(
        ctx,
        "POST",
        &url,
        &endpoint.key,
        Some(&body),
        timeout_ms,
        4 * 1024 * 1024,
    )
    .await?;
    ctx.log(
        "info",
        &format!(
            "Qwen Image request model={} refs={} elapsed_ms={} status={}",
            endpoint.model,
            source_images.len(),
            started.elapsed().as_millis(),
            status
        ),
    );
    if !(200..300).contains(&status) || value.get("code").is_some_and(|v| !v.is_null()) {
        return Err(format!(
            "Qwen Image 接口 HTTP {status}：{}",
            api_error(&value, &raw)
        ));
    }
    let mut payloads = Vec::new();
    if let Some(choices) = value.pointer("/output/choices").and_then(Value::as_array) {
        for choice in choices {
            if let Some(items) = choice.pointer("/message/content").and_then(Value::as_array) {
                for item in items {
                    let url = item
                        .get("image")
                        .or_else(|| item.get("url"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string);
                    let b64 = item
                        .get("b64_json")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .map(str::to_string);
                    if url.is_some() || b64.is_some() {
                        payloads.push((url, b64));
                    }
                }
            }
        }
    }
    if payloads.is_empty() {
        return Err(format!(
            "Qwen Image 已返回但没有图片地址：{}",
            api_error(&value, &raw)
        ));
    }
    let (sent, unknown) =
        send_image_payloads(ctx, &payloads, reply_to, job_id, "Qwen-Image").await?;
    if unknown {
        return Ok(format!("[Qwen Image] {}", opts.prompt.trim()));
    }
    Ok(format!(
        "[Qwen Image] {}（{} 张，{}）",
        opts.prompt.trim(),
        sent,
        endpoint.model
    ))
}

pub async fn generate_image(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    model_spec: &str,
    full_prompt: &str,
    source_images: &[String],
    reply_to: Option<&str>,
    job_id: &str,
) -> Result<String, String> {
    let endpoint = state::resolve_endpoint(ctx, cfg, stored, model_spec)?;
    let opts = parse_image_options(full_prompt);
    if opts.prompt.trim().is_empty() {
        return Err("没说画什么，例如：画图 窗台晒太阳的橘猫".into());
    }
    if !is_qwen_image_35_model(&endpoint.model) || !is_qwen_dashscope_endpoint(&endpoint) {
        return Err(format!(
            "Harness 绘图仅支持 {}，请移除其它图像模型配置",
            state::QWEN_IMAGE_35_MODEL
        ));
    }
    generate_qwen_image(ctx, cfg, &endpoint, &opts, source_images, reply_to, job_id).await
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen_image_options_keep_prompt_and_parse_controls() {
        let opts = parse_image_options(
            "一只猫 --size 1536x1024 --n 3 --seed 42 --no-extend --rgba --consistent-edit",
        );
        assert_eq!(opts.prompt, "一只猫");
        assert_eq!(opts.size.as_deref(), Some("1536x1024"));
        assert_eq!(opts.n, 3);
        assert_eq!(opts.seed, Some(42));
        assert!(!opts.prompt_extend);
        assert!(opts.force_rgba);
        assert!(opts.consistent_edit);
    }

    #[test]
    fn qwen_image_size_and_endpoint_detection_are_region_agnostic() {
        assert_eq!(
            qwen_size(Some("1536x1024")).unwrap(),
            Some("1536*1024".into())
        );
        assert_eq!(qwen_size(Some("auto")).unwrap(), None);
        assert!(qwen_size(Some("256x256")).is_err());
        assert!(qwen_size(Some("4096x4096")).is_err());
        assert!(qwen_size(Some("1024x100")).is_err());
        assert_eq!(qwen_ref_limit(), 10);
        assert!(is_qwen_image_35_model("qwen/qwen-image-3.5"));
        assert!(!is_qwen_image_35_model("qwen-image-3.0-pro"));
        assert!(!is_qwen_image_35_model("qwen-plus"));
        assert_eq!(
            dashscope_root("https://dashscope.aliyuncs.com/compatible-mode/v1"),
            "https://dashscope.aliyuncs.com"
        );
        assert_eq!(
            dashscope_root("https://ws.cn-beijing.maas.aliyuncs.com/api/v1"),
            "https://ws.cn-beijing.maas.aliyuncs.com"
        );
        assert!(is_qwen_dashscope_endpoint(&state::Endpoint {
            base: "http://127.0.0.1:9000/v1".into(),
            key: "test".into(),
            model: "qwen-image-3.5".into(),
            provider: Some("qwen".into()),
        }));
    }

    #[test]
    fn qwen_image_options_clamp_untrusted_counts() {
        let opts = parse_image_options("poster --n 99 --seed 999999999999999999999");
        assert_eq!(opts.n, 6);
        assert_eq!(opts.seed, None);
    }
}
