//! Qwen Image 3.5 图像生成：唯一通道为 DashScope 原生同步多模态接口。
//!
//! 结构（与 pi 风格的极简内核一致：确定性逻辑全部收在工具内部）：
//! 1. `ImageRequest`：结构化参数（prompt/prompts、参考图、尺寸、n、seed、质量开关）；
//! 2. 参考图统一交给 `image_refs` 拉取/归一化/预算控制（含 QQ 头像与引用图片）；
//! 3. 多个提示词按序并行请求（有界并发），每个请求独立重试 429/5xx/传输抖动；
//! 4. 结果统一下载、校验、按序发送（稳定 op_id 幂等），输出结构化结果给模型与用户兜底文案。
use crate::image_refs::{self, RefInput, RefResolution, ResolvedRef};
use crate::state::{self, OaiCfg, StoredConfig};
use acumen_proto::ProtoError;
use acumen_sdk::PluginContext;
use base64::Engine as _;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 单次工具调用最多接受的不同画面提示词数量（同一画面多变体用 n）。
pub const MAX_PROMPTS: usize = 4;
/// 单次工具调用最多输出的图片总数。
pub const MAX_TOTAL_IMAGES: usize = 12;
/// 同时在途的 Qwen 请求数（并行绘制多图时避免触发上游突发限流）。
const MAX_PARALLEL_REQUESTS: usize = 3;
/// 宿主 http_request body_file 通道上限 48 MiB，预留提示词与 JSON 结构开销。
const MAX_BODY_BYTES: usize = 44 * 1024 * 1024;

// ---------------------------------------------------------------------------
// HTTP 文件通道
// ---------------------------------------------------------------------------

struct HttpFailure {
    message: String,
    cancelled: bool,
    retryable: bool,
}

fn proto_failure(error: ProtoError, prefix: &str) -> HttpFailure {
    let cancelled = matches!(
        error.code.as_str(),
        "cancelled" | "job_cancelled" | "job_expired" | "stale_token"
    );
    HttpFailure {
        message: format!("{prefix}：{}", sanitize_note(&error.message)),
        cancelled,
        retryable: !cancelled,
    }
}

async fn http_json(
    ctx: &PluginContext,
    method: &str,
    url: &str,
    key: &str,
    body: Option<&Value>,
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<(u64, Value, String), HttpFailure> {
    let headers = json!({
        "Content-Type": "application/json",
        "Authorization": format!("Bearer {key}"),
    });
    // 带参考图的图像请求 JSON 可能包含多张 Base64 图片，远超 2 MiB 字符串 body 上限；
    // 统一走 body_file / response_file 文件通道，避免大图请求被宿主提前拒绝。
    let Some(body_text) = body.map(Value::to_string) else {
        let resp = ctx
            .http_request_with_timeout(method, url, headers, None, max_bytes, timeout_ms)
            .await
            .map_err(|e| proto_failure(e, "请求 Qwen 接口失败"))?;
        let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
        let text = resp
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        return Ok((status, value, text));
    };
    if body_text.len() > MAX_BODY_BYTES {
        return Err(HttpFailure {
            message: "参考图总体积过大，请减少参考图数量后重试".into(),
            cancelled: false,
            retryable: false,
        });
    }
    let req_rel = crate::fetch::temp_rel("media-req", "json");
    let resp_rel = crate::fetch::temp_rel("media-resp", "json");
    let req_path = ctx.data_dir().join(&req_rel);
    let resp_path = ctx.data_dir().join(&resp_rel);
    crate::fetch::write_temp(ctx, &req_rel, body_text.as_bytes()).map_err(|e| HttpFailure {
        message: format!("准备图像请求失败：{e}"),
        cancelled: false,
        retryable: false,
    })?;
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
            return Err(proto_failure(e, "请求 Qwen 接口失败"));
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
        .or_else(|| value.pointer("/output/message").and_then(Value::as_str))
        .unwrap_or("")
        .trim();
    if !msg.is_empty() {
        msg.chars().take(240).collect()
    } else {
        raw.chars().take(240).collect()
    }
}

/// 清理任何可能进入模型/用户文本的细节：隐藏 URL、压平换行并截断到 160 字。
pub fn sanitize_note(text: &str) -> String {
    static URL_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = URL_RE.get_or_init(|| {
        regex::Regex::new(r#"https?://[^\s，。；）)\]」】'"]+"#).expect("url regex")
    });
    let flattened: String = text
        .chars()
        .map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c })
        .collect();
    let redacted = re.replace_all(flattened.trim(), "[链接]");
    let clean = redacted.trim();
    if clean.chars().count() <= 160 {
        clean.to_string()
    } else {
        format!("{}…", clean.chars().take(160).collect::<String>())
    }
}

// ---------------------------------------------------------------------------
// 选项解析
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ImageOptions {
    pub prompt: String,
    pub size: Option<String>,
    pub n: u32,
    pub prompt_extend: bool,
    pub force_rgba: bool,
    pub consistent_edit: bool,
    pub seed: Option<u32>,
    pub watermark: bool,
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
            watermark: false,
        }
    }
}

fn looks_like_size(v: &str) -> bool {
    let lower = v.trim().to_ascii_lowercase();
    if lower == "auto"
        || matches!(
            lower.as_str(),
            "square" | "landscape" | "portrait" | "方图" | "横图" | "竖图" | "横版" | "竖版"
        )
    {
        return true;
    }
    if let Some((a, b)) = lower.split_once(':') {
        return !a.is_empty()
            && !b.is_empty()
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit());
    }
    let norm = lower.replace('×', "x");
    if let Some((a, b)) = norm.split_once('x').or_else(|| norm.split_once('*')) {
        return !a.is_empty()
            && !b.is_empty()
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit());
    }
    false
}

fn parse_image_options(input: &str) -> ImageOptions {
    let mut opts = ImageOptions::default();
    let mut words = Vec::new();
    let mut it = input.split_whitespace().peekable();
    while let Some(tok) = it.next() {
        match tok.to_ascii_lowercase().as_str() {
            "--size" | "-s" | "尺寸" => {
                if let Some(v) = it.peek().copied().filter(|v| looks_like_size(v)) {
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
                if let Some(v) = it.peek().copied().and_then(|v| v.parse::<u64>().ok()) {
                    opts.seed = Some(v.min(2_147_483_647) as u32);
                    it.next();
                } else {
                    words.push(tok);
                }
            }
            "--no-extend" | "--prompt-extend=false" | "--直出" => opts.prompt_extend = false,
            "--extend" | "--prompt-extend" | "--prompt-extend=true" => opts.prompt_extend = true,
            "--rgba" | "--force-rgba" | "--transparent" | "--透明" => opts.force_rgba = true,
            "--consistent-edit" | "--consistent" | "--连续编辑" => opts.consistent_edit = true,
            "--watermark" | "--水印" => opts.watermark = true,
            "--no-watermark" => opts.watermark = false,
            _ => words.push(tok),
        }
    }
    opts.prompt = words.join(" ");
    opts
}

/// 合并基础参数（工具结构化参数）与提示词内联控制项；没有控制项时保留原始换行格式。
pub fn merge_prompt_options(raw_prompt: &str, base: &ImageOptions) -> ImageOptions {
    let parsed = parse_image_options(raw_prompt);
    let has_flags = parsed.size.is_some()
        || parsed.seed.is_some()
        || parsed.n != 1
        || !parsed.prompt_extend
        || parsed.force_rgba
        || parsed.consistent_edit
        || parsed.watermark;
    let mut out = base.clone();
    if has_flags {
        out.prompt = parsed.prompt;
        if parsed.size.is_some() {
            out.size = parsed.size;
        }
        if parsed.n != 1 {
            out.n = parsed.n;
        }
        if parsed.seed.is_some() {
            out.seed = parsed.seed;
        }
        if !parsed.prompt_extend {
            out.prompt_extend = false;
        }
        if parsed.force_rgba {
            out.force_rgba = true;
        }
        if parsed.consistent_edit {
            out.consistent_edit = true;
        }
        if parsed.watermark {
            out.watermark = true;
        }
    } else {
        out.prompt = raw_prompt.trim().to_string();
    }
    if out.prompt.trim().is_empty() && !base.prompt.trim().is_empty() {
        out.prompt = base.prompt.trim().to_string();
    }
    out
}

pub fn is_image_model(model: &str) -> bool {
    is_qwen_image_35_model(model)
}

pub fn is_qwen_image_35_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let bare = lower.rsplit('/').next().unwrap_or(&lower);
    bare == "qwen-image-3.5"
}

/// 把模型参数规范为唯一受支持的 `qwen/qwen-image-3.5`：
/// 裸名、大小写变体、带空白/说明的写法都接受；其它模型名回退默认并在 notes 说明。
pub fn canonical_image_model_spec(requested: Option<&str>) -> (String, Option<String>) {
    let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return (state::QWEN_IMAGE_35_MODEL.to_string(), None);
    };
    let lower = raw.to_ascii_lowercase();
    if lower.contains("qwen-image-3.5") || lower.contains("qwen_image_3.5") {
        return (state::QWEN_IMAGE_35_MODEL.to_string(), None);
    }
    (
        state::QWEN_IMAGE_35_MODEL.to_string(),
        Some(format!(
            "不支持的图像模型「{}」，已改用 {}",
            sanitize_note(raw),
            state::QWEN_IMAGE_35_MODEL
        )),
    )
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

fn validate_size(width: u32, height: u32, raw: &str) -> Result<String, String> {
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
    if u64::from(width.max(height)) > u64::from(width.min(height)).saturating_mul(8) {
        return Err(format!(
            "Qwen Image 宽高比需在 1:8 到 8:1 之间，当前 {width}*{height}"
        ));
    }
    Ok(format!("{width}*{height}"))
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

fn ratio_size(a: u64, b: u64) -> Result<String, String> {
    if a == 0 || b == 0 {
        return Err("宽高比不能为 0".into());
    }
    let g = gcd(a, b);
    let (a, b) = (a / g, b / g);
    if a.max(b) > b.min(b).saturating_mul(8) {
        return Err(format!("Qwen Image 宽高比需在 1:8 到 8:1 之间，当前 {a}:{b}"));
    }
    let area = 1024f64 * 1024f64;
    let align = |v: u64| ((v + 7) / 8 * 8).max(8);
    let round8 = |v: f64| ((v / 8.0).round().max(1.0) as u64 * 8).max(8);
    let mut w = round8((area * a as f64 / b as f64).sqrt());
    let mut h = round8(w as f64 * b as f64 / a as f64);
    for _ in 0..4 {
        if w >= h {
            h = align(h.max(w.div_ceil(8)));
        } else {
            w = align(w.max(h.div_ceil(8)));
        }
        let total = w.saturating_mul(h);
        if total > 2048 * 2048 {
            w = align(w * 7 / 8);
            h = align(h * 7 / 8);
        } else if total < 512 * 512 {
            w = align(w * 9 / 8);
            h = align(h * 9 / 8);
        } else {
            break;
        }
    }
    if w > 8000 || h > 8000 {
        return Err(format!("比例 {a}:{b} 无法映射到合法分辨率"));
    }
    validate_size(w as u32, h as u32, &format!("{a}:{b}"))
}

/// 官方尺寸解析：`auto` / 预设（square、landscape、portrait、方图、横图、竖图）/
/// 常见比例（16:9、9:16、4:3、3:2…）/ 像素（1024x1024、1024*1024）。
pub fn qwen_size(size: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = size.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        // 官方文档：不指定 size 时由模型按提示词自动推荐分辨率。
        "auto" => return Ok(None),
        "square" | "方图" | "正方形" => return ratio_size(1, 1).map(Some),
        "landscape" | "横图" | "横版" => return ratio_size(16, 9).map(Some),
        "portrait" | "竖图" | "竖版" => return ratio_size(9, 16).map(Some),
        _ => {}
    }
    if let Some((a, b)) = lower.split_once(':') {
        let a: u64 = a
            .trim()
            .parse()
            .map_err(|_| format!("Qwen Image 尺寸比例无效：{raw}"))?;
        let b: u64 = b
            .trim()
            .parse()
            .map_err(|_| format!("Qwen Image 尺寸比例无效：{raw}"))?;
        return ratio_size(a, b).map(Some);
    }
    let normalized = raw.trim().replace(['x', 'X', '×'], "*");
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
    validate_size(width, height, raw).map(Some)
}

/// Qwen Image 3.5 官方支持最多 10 张参考图。
fn qwen_ref_limit() -> usize {
    image_refs::MAX_REFS
}

fn detect_mime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("png", "image/png"));
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(("jpg", "image/jpeg"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(("gif", "image/gif"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("webp", "image/webp"));
    }
    None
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

fn safe_agent_name(name: &str) -> String {
    let value: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-') || !c.is_ascii())
        .take(20)
        .collect();
    if value.trim().is_empty() {
        "image".into()
    } else {
        value
    }
}

pub fn summarize_prompt(prompt: &str) -> String {
    let flat: String = prompt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    if flat.chars().count() <= 48 {
        flat
    } else {
        format!("{}…", flat.chars().take(48).collect::<String>())
    }
}

// ---------------------------------------------------------------------------
// Qwen 请求
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CallError {
    message: String,
    cancelled: bool,
}

impl CallError {
    fn fatal(message: String) -> Self {
        Self {
            message,
            cancelled: false,
        }
    }
    fn cancelled() -> Self {
        Self {
            message: "已取消".into(),
            cancelled: true,
        }
    }
}

fn describe_qwen_error(status: u64, value: &Value, raw: &str) -> (String, bool) {
    let code = value
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let msg = sanitize_note(&api_error(value, raw));
    let retryable = matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504)
        || matches!(
            code.as_str(),
            "Throttling"
                | "Throttling.RateQuota"
                | "Throttling.AllocationQuota"
                | "InternalError"
                | "ServiceUnavailable"
                | "Timeout"
        );
    let friendly = match code.as_str() {
        "InvalidApiKey" | "Unauthorized" => {
            "Qwen 密钥无效或已过期，请在控制台检查 qwen 供应商密钥".to_string()
        }
        "Arrearage" | "AccessDenied" | "Forbidden" => {
            "Qwen 账户欠费或没有该模型的访问权限".to_string()
        }
        c if c.starts_with("Throttling") => {
            "Qwen 接口限流（请求过于频繁），请稍后重试".to_string()
        }
        "DataInspectionFailed" | "InvalidContentDetection" => {
            "提示词或参考图未通过内容安全审核".to_string()
        }
        "InvalidParameter" | "BadRequest" => format!("Qwen 参数错误：{msg}"),
        _ if status == 401 || status == 403 => format!("Qwen 认证失败（HTTP {status}）：{msg}"),
        _ if status == 413 => "参考图或请求体过大，Qwen 拒绝接收".to_string(),
        _ if status >= 500 => format!("Qwen 服务暂时不可用（HTTP {status}）"),
        _ if status >= 400 => format!("Qwen 参数错误（HTTP {status}）：{msg}"),
        _ => format!("Qwen 接口返回异常：{msg}"),
    };
    (friendly, retryable)
}

fn payload_from_item(item: &Value) -> Option<(Option<String>, Option<String>)> {
    let url = item
        .get("image")
        .or_else(|| item.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let b64 = item
        .get("b64_json")
        .or_else(|| item.get("base64"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    (url.is_some() || b64.is_some()).then_some((url, b64))
}

fn extract_image_payloads(value: &Value) -> Vec<(Option<String>, Option<String>)> {
    let mut payloads = Vec::new();
    for pointer in ["/output/choices", "/output/results", "/data"] {
        let Some(choices) = value.pointer(pointer).and_then(Value::as_array) else {
            continue;
        };
        for choice in choices {
            if let Some(items) = choice
                .pointer("/message/content")
                .and_then(Value::as_array)
                .or_else(|| choice.pointer("/content").and_then(Value::as_array))
            {
                for item in items {
                    if let Some(text) = item.as_str() {
                        if text.starts_with("http://")
                            || text.starts_with("https://")
                            || text.starts_with("data:image/")
                        {
                            payloads.push((Some(text.to_string()), None));
                        }
                    } else if let Some(payload) = payload_from_item(item) {
                        payloads.push(payload);
                    }
                }
            } else if let Some(payload) = payload_from_item(choice) {
                payloads.push(payload);
            }
        }
    }
    payloads
}

fn build_qwen_body(
    endpoint: &state::Endpoint,
    opts: &ImageOptions,
    size: Option<&str>,
    refs: &[ResolvedRef],
    consistent_edit: bool,
) -> Value {
    let mut content = Vec::with_capacity(refs.len() + 1);
    // 官方约定：参考图按输入顺序在提示词中引用（图1/图2…），这里保持解析顺序一致。
    for reference in refs {
        content.push(json!({"image": reference.data_url}));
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
    if let Some(size) = size {
        parameters["size"] = json!(size);
    }
    if let Some(seed) = opts.seed {
        parameters["seed"] = json!(seed);
    }
    if opts.force_rgba && !consistent_edit {
        parameters["force_rgba"] = json!(true);
    }
    if consistent_edit {
        parameters["consistent_edit"] = json!(true);
    }
    if opts.watermark {
        parameters["watermark"] = json!(true);
    }
    json!({
        "model": endpoint.model,
        "input": {"messages": [{"role": "user", "content": content}]},
        "parameters": parameters,
    })
}

async fn sleep_cancel(ctx: &PluginContext, ms: u64) -> bool {
    let mut left = ms;
    while left > 0 {
        if ctx.is_cancelled() {
            return false;
        }
        let step = left.min(150);
        tokio::time::sleep(Duration::from_millis(step)).await;
        left -= step;
    }
    !ctx.is_cancelled()
}

async fn call_qwen_with_retry(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    endpoint: &state::Endpoint,
    opts: &ImageOptions,
    size: Option<&str>,
    refs: &[ResolvedRef],
    consistent_edit: bool,
    call_index: usize,
) -> Result<Vec<(Option<String>, Option<String>)>, CallError> {
    let body = build_qwen_body(endpoint, opts, size, refs, consistent_edit);
    let body_text = serde_json::to_string(&body)
        .map_err(|e| CallError::fatal(format!("构造图像请求失败：{e}")))?;
    if body_text.len() > MAX_BODY_BYTES {
        return Err(CallError::fatal(
            "参考图总体积过大，请减少参考图数量后重试".into(),
        ));
    }
    let url = format!(
        "{}/api/v1/services/aigc/multimodal-generation/generation",
        dashscope_root(&endpoint.base)
    );
    // 官方 OpenAI 兼容文档建议图像生成从 600 秒起设置客户端超时（多图/并发更慢），
    // 同步生成在高峰期可达 3 分钟以上；统一给满 600 秒，避免中途掐断。
    let timeout_ms = cfg.request_timeout_ms().max(600_000).clamp(60_000, 600_000);
    let mut status_retries = 0u32;
    let mut transport_retries = 0u32;
    loop {
        if ctx.is_cancelled() {
            return Err(CallError::cancelled());
        }
        let started = Instant::now();
        let attempt = status_retries + transport_retries + 1;
        match http_json(
            ctx,
            "POST",
            &url,
            &endpoint.key,
            Some(&body),
            timeout_ms,
            4 * 1024 * 1024,
        )
        .await
        {
            Ok((status, value, raw)) => {
                let request_id = value
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                ctx.log(
                    "info",
                    &format!(
                        "Qwen Image request call={} model={} refs={} prompt_chars={} body_bytes={} elapsed_ms={} status={} attempt={} request_id={}",
                        call_index + 1,
                        endpoint.model,
                        refs.len(),
                        opts.prompt.chars().count(),
                        body_text.len(),
                        started.elapsed().as_millis(),
                        status,
                        attempt,
                        request_id
                    ),
                );
                let code_present = value.get("code").map_or(false, |v| !v.is_null());
                if (200..300).contains(&status) && !code_present {
                    let payloads = extract_image_payloads(&value);
                    if payloads.is_empty() {
                        let detail = sanitize_note(&api_error(&value, &raw));
                        return Err(CallError::fatal(if detail.is_empty() {
                            "Qwen 接口返回成功但没有图片".into()
                        } else {
                            format!("Qwen 接口返回成功但没有图片：{detail}")
                        }));
                    }
                    return Ok(payloads);
                }
                let (message, retryable) = describe_qwen_error(status, &value, &raw);
                ctx.log(
                    "warn",
                    &format!(
                        "Qwen Image error call={} status={} code={} retryable={} request_id={}",
                        call_index + 1,
                        status,
                        value.get("code").and_then(Value::as_str).unwrap_or(""),
                        retryable,
                        request_id
                    ),
                );
                if retryable && status_retries < 2 {
                    status_retries += 1;
                    let delay = 1500u64 << (status_retries - 1).min(2);
                    if !sleep_cancel(ctx, delay).await {
                        return Err(CallError::cancelled());
                    }
                    continue;
                }
                let _ = retryable;
                return Err(CallError {
                    message,
                    cancelled: false,
                });
            }
            Err(failure) => {
                ctx.log(
                    "warn",
                    &format!(
                        "Qwen Image request failed call={} elapsed_ms={} cancelled={} retryable={} message={}",
                        call_index + 1,
                        started.elapsed().as_millis(),
                        failure.cancelled,
                        failure.retryable,
                        failure.message
                    ),
                );
                if failure.cancelled {
                    return Err(CallError::cancelled());
                }
                // 同步生图在传输层失败可能是网络抖动；只补一次，避免重复计费面过大。
                if failure.retryable && transport_retries < 1 {
                    transport_retries += 1;
                    if !sleep_cancel(ctx, 1500).await {
                        return Err(CallError::cancelled());
                    }
                    continue;
                }
                return Err(CallError {
                    message: failure.message,
                    cancelled: false,
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 结果下载与发送
// ---------------------------------------------------------------------------

struct DeliveryItem {
    url: Option<String>,
    b64: Option<String>,
    prompt_summary: String,
}

struct DeliveryResult {
    sent: usize,
    unknown: usize,
    failed: Vec<String>,
    delivered_summaries: Vec<String>,
}

async fn payload_bytes(
    ctx: &PluginContext,
    item: &DeliveryItem,
    safe_id: &str,
    index: usize,
) -> Result<Vec<u8>, String> {
    if let Some(raw) = item.b64.as_deref() {
        if raw.len() > 64 * 1024 * 1024 {
            return Err("返回的 base64 图片过大".into());
        }
        let encoded = raw.split_once(',').map(|(_, data)| data).unwrap_or(raw);
        return base64::engine::general_purpose::STANDARD
            .decode(encoded.trim())
            .map_err(|_| "返回的 base64 图片无法解码".to_string());
    }
    let Some(img_url) = item.url.as_deref() else {
        return Err("图片地址为空".into());
    };
    if let Some(rest) = img_url.strip_prefix("data:image/") {
        let Some((_, data)) = rest.split_once(',') else {
            return Err("返回的 data URL 不完整".into());
        };
        return base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .map_err(|_| "返回的 data URL 无法解码".to_string());
    }
    if !(img_url.starts_with("http://") || img_url.starts_with("https://")) {
        return Err("返回的图片地址格式无效".into());
    }
    let rel = format!("out/media/download-{safe_id}-{index}.bin");
    let path = ctx.data_dir().join(&rel);
    let headers = json!({ "User-Agent": "Mozilla/5.0 (Acumen-OAI image fetch)" });
    let mut last_err = String::new();
    for attempt in 0..2u32 {
        match ctx
            .http_download(img_url, &rel, headers.clone(), 32 * 1024 * 1024)
            .await
        {
            Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {
                let data = std::fs::read(&path);
                let _ = std::fs::remove_file(&path);
                return match data {
                    Ok(bytes) if !bytes.is_empty() => Ok(bytes),
                    Ok(_) => Err("下载到的图片为空".into()),
                    Err(e) => Err(format!("读取下载图片失败：{e}")),
                };
            }
            Ok(v) => {
                let status = v.get("status").and_then(Value::as_u64).unwrap_or(0);
                last_err = format!("下载生成结果失败（HTTP {status}）");
            }
            Err(e) => last_err = format!("下载生成结果失败（{}）", sanitize_note(&e.message)),
        }
        let _ = std::fs::remove_file(&path);
        if attempt == 0 {
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
    }
    Err(last_err)
}

async fn send_one_image(
    ctx: &PluginContext,
    bytes: &[u8],
    reply_to: Option<&str>,
    safe_id: &str,
    agent_name: &str,
    stamp: i64,
    index: usize,
) -> Result<bool, (String, bool)> {
    // 返回 Ok(unknown?) 或 Err((message, cancelled))
    let Some((ext, mime)) = detect_mime(bytes) else {
        return Err(("生成结果不是可识别的图片格式".into(), false));
    };
    if bytes.len() < 32 || bytes.len() > 32 * 1024 * 1024 {
        return Err(("生成结果大小异常".into(), false));
    }
    let filename = format!("img-{safe_id}-{stamp}-{index}.{ext}");
    let rel = format!("out/media/{filename}");
    let path = ctx.data_dir().join(&rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| (format!("建输出目录失败：{e}"), false))?;
    }
    std::fs::write(&path, bytes).map_err(|e| (format!("写图片失败：{e}"), false))?;
    let params = json!({
        "path": rel,
        "name": format!("{agent_name}-{stamp}-{index}.{ext}"),
        "mime": mime,
        "image": true,
        "reply_to": reply_to,
        "op_id": format!("job:{safe_id}:img:{index}"),
    });
    let mut attempt = 0u32;
    loop {
        match ctx.call_timeout("send_file", params.clone(), 30_000).await {
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
                return Ok(false);
            }
            Err(error) if error.code == "send_unknown" => {
                let _ = std::fs::remove_file(&path);
                return Ok(true);
            }
            Err(error)
                if matches!(
                    error.code.as_str(),
                    "cancelled" | "job_cancelled" | "job_expired" | "stale_token"
                ) =>
            {
                let _ = std::fs::remove_file(&path);
                return Err(("发送已取消".into(), true));
            }
            Err(error) => {
                // 同一 op_id 重试是幂等的：宿主回执层保证不会重复发送副作用。
                if attempt < 1 {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    continue;
                }
                let _ = std::fs::remove_file(&path);
                return Err((format!("发送图片失败：{}", sanitize_note(&error.message)), false));
            }
        }
    }
}

async fn deliver_payloads(
    ctx: &PluginContext,
    items: &[DeliveryItem],
    reply_to: Option<&str>,
    job_id: &str,
    agent_name: &str,
) -> Result<DeliveryResult, String> {
    let out_dir = ctx.data_dir().join("out/media");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建输出目录失败：{e}"))?;
    let stamp = chrono::Utc::now().timestamp_millis();
    let safe_id = safe_job_id(job_id);
    let name = safe_agent_name(agent_name);
    let mut result = DeliveryResult {
        sent: 0,
        unknown: 0,
        failed: Vec::new(),
        delivered_summaries: Vec::new(),
    };
    let mut reply_used = false;
    for (index, item) in items.iter().enumerate() {
        if ctx.is_cancelled() {
            return Err("图片发送已取消".into());
        }
        let bytes = match payload_bytes(ctx, item, &safe_id, index).await {
            Ok(bytes) => bytes,
            Err(error) => {
                result.failed.push(error);
                continue;
            }
        };
        let quote = if reply_used { None } else { reply_to };
        match send_one_image(ctx, &bytes, quote, &safe_id, &name, stamp, index).await {
            Ok(unknown) => {
                reply_used = true;
                result.sent += 1;
                if unknown {
                    result.unknown += 1;
                }
                result.delivered_summaries.push(item.prompt_summary.clone());
            }
            Err((message, cancelled)) => {
                if cancelled {
                    return Err("图片发送已取消".into());
                }
                ctx.log("warn", &format!("oai send generated image failed: {message}"));
                result.failed.push(message);
            }
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// 对外请求 / 结果
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ImageRequest {
    /// 模型标识（任意写法，内部会规范化到 qwen/q-image-3.5 并推断供应商）。
    pub model_spec: String,
    /// 原始提示词列表（每个元素可含内联控制项，如 `--size 1024x1024`）。
    pub prompts: Vec<String>,
    /// 结构化基础参数（工具参数里的 size/n/seed/开关）。
    pub base_options: ImageOptions,
    /// 计划使用的参考图（已按期望顺序排列）。
    pub refs: Vec<RefInput>,
    /// `refs` 全部不可用时的自动回退参考图（当前消息附件 + 引用图片 + @头像）。
    pub fallback_refs: Vec<RefInput>,
    pub reply_to: Option<String>,
    pub job_id: String,
    pub agent_name: String,
    /// 工具参数里的非法 size 是否回退为自动分辨率（Harness 为 true，图像房间严格报错）。
    pub allow_size_fallback: bool,
    /// 消息附件读取阶段产生的失败说明（会进入 notes 告知模型）。
    pub attachment_issues: Vec<String>,
    /// 调用方附加的说明（例如模型参数被自动修正）。
    pub extra_notes: Vec<String>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct RefSummary {
    pub label: String,
    pub width: u32,
    pub height: u32,
    pub bytes: usize,
    pub mime: &'static str,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ImageOutcome {
    pub sent: usize,
    pub requested: usize,
    pub model: String,
    pub refs: Vec<RefSummary>,
    pub notes: Vec<String>,
    pub history_text: String,
    /// 图片确实发出后，模型总结失败或空回复时发送给用户的自然兜底文案。
    pub user_fallback: String,
    /// 给模型看的完整工具结果（包含参考图顺序、注意事项与回复要求）。
    pub tool_text: String,
}

fn build_outcome(
    model: &str,
    requested: usize,
    delivery: DeliveryResult,
    refs: &[ResolvedRef],
    notes: Vec<String>,
) -> ImageOutcome {
    let sent = delivery.sent;
    let ref_summaries: Vec<RefSummary> = refs
        .iter()
        .map(|r| RefSummary {
            label: r.label.clone(),
            width: r.width,
            height: r.height,
            bytes: r.bytes,
            mime: r.mime,
        })
        .collect();
    let first_prompt = delivery
        .delivered_summaries
        .first()
        .cloned()
        .unwrap_or_else(|| "图片".into());
    let history_text = format!("画图：{first_prompt}（{sent} 张，{model}）");
    let user_fallback = if sent == 1 {
        "图片已经发出来啦。".to_string()
    } else {
        format!("{sent} 张图片已经发出来啦。")
    };
    let mut tool = format!(
        "已生成并发送 {sent} 张图片到当前会话（模型 {model}；本次计划 {requested} 张）。"
    );
    if delivery.unknown > 0 {
        tool.push_str(&format!(
            "其中 {} 张发送结果状态未知（可能已送达）。",
            delivery.unknown
        ));
    }
    if !delivery.delivered_summaries.is_empty() {
        tool.push('\n');
        for (i, summary) in delivery.delivered_summaries.iter().enumerate() {
            tool.push_str(&format!(
                "- 第{}张：{}\n",
                i + 1,
                if summary.trim().is_empty() { "图片" } else { summary }
            ));
        }
        if tool.ends_with('\n') {
            tool.pop();
        }
    }
    if !ref_summaries.is_empty() {
        let parts = ref_summaries
            .iter()
            .enumerate()
            .map(|(i, r)| format!("图{}= {}（{}x{}）", i + 1, r.label, r.width, r.height))
            .collect::<Vec<_>>()
            .join("、");
        tool.push_str(&format!("\n参考图（按实际传入顺序）：{parts}"));
    }
    if !notes.is_empty() {
        tool.push_str("\n注意：");
        for note in &notes {
            tool.push_str(&format!("\n- {note}"));
        }
    }
    tool.push_str(
        "\n图片已由工具直接发送到会话。请用一两句自然的话简短回复用户，不要复述本工具结果、提示词参数、参考图路径或内部报错。",
    );
    ImageOutcome {
        sent,
        requested,
        model: model.to_string(),
        refs: ref_summaries,
        notes,
        history_text,
        user_fallback,
        tool_text: tool,
    }
}

pub async fn generate_images(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    req: ImageRequest,
) -> Result<ImageOutcome, String> {
    let endpoint = state::resolve_endpoint(ctx, cfg, stored, &req.model_spec)?;
    if !is_qwen_image_35_model(&endpoint.model) || !is_qwen_dashscope_endpoint(&endpoint) {
        return Err(format!(
            "Harness 绘图仅支持 {}，请移除其它图像模型配置",
            state::QWEN_IMAGE_35_MODEL
        ));
    }
    let mut notes: Vec<String> = req.extra_notes.clone();
    for issue in &req.attachment_issues {
        let clean = sanitize_note(issue);
        if !clean.is_empty() {
            notes.push(format!("消息附件：{clean}"));
        }
    }
    let raw_prompts: Vec<String> = if req.prompts.is_empty() {
        vec![String::new()]
    } else {
        req.prompts.clone()
    };
    if raw_prompts.len() > MAX_PROMPTS {
        notes.push(format!(
            "一次最多处理 {MAX_PROMPTS} 条提示词，已只保留前 {MAX_PROMPTS} 条"
        ));
    }
    let mut options_list: Vec<ImageOptions> = raw_prompts
        .iter()
        .take(MAX_PROMPTS)
        .map(|raw| merge_prompt_options(raw, &req.base_options))
        .collect();
    for (i, o) in options_list.iter_mut().enumerate() {
        if o.prompt.chars().count() > 12_000 {
            return Err(format!(
                "第 {} 条提示词太长（{} 字，最多 12000 字）",
                i + 1,
                o.prompt.chars().count()
            ));
        }
        if o.prompt.trim().is_empty() {
            return Err("没说画什么：请在 prompt 中写完整画面描述".into());
        }
    }
    let mut sizes: Vec<Option<String>> = Vec::with_capacity(options_list.len());
    for o in &options_list {
        match qwen_size(o.size.as_deref()) {
            Ok(v) => sizes.push(v),
            Err(error) if req.allow_size_fallback => {
                notes.push(format!(
                    "尺寸「{}」无效（{}），已改为由模型自动推荐分辨率",
                    sanitize_note(o.size.as_deref().unwrap_or("")),
                    sanitize_note(&error)
                ));
                sizes.push(None);
            }
            Err(error) => return Err(error),
        }
    }
    let max_n_each = ((MAX_TOTAL_IMAGES / options_list.len()).max(1)) as u32;
    let mut capped = false;
    for o in &mut options_list {
        let clamped = o.n.clamp(1, 6).min(max_n_each);
        if clamped != o.n {
            capped = true;
            o.n = clamped;
        }
    }
    if capped {
        notes.push(format!(
            "单次最多输出 {MAX_TOTAL_IMAGES} 张图片，已相应下调每次请求的张数"
        ));
    }
    let planned: usize = options_list.iter().map(|o| o.n as usize).sum();

    // 参考图统一拉取、去重、归一化（按官方约束与总请求预算）。
    let planned_refs = req.refs.len().min(qwen_ref_limit());
    let _ = planned_refs;
    let want_consistent = options_list.iter().any(|o| o.consistent_edit);
    // consistent_edit 要求 RGB 参考图；多图合成会被自动降级，这里统一按 RGB 处理最稳妥。
    let force_rgb = want_consistent;
    let mut resolution: Option<RefResolution> = if req.refs.is_empty() {
        None
    } else {
        match image_refs::resolve_refs(
            ctx,
            &req.refs,
            image_refs::RECOMMENDED_MAX_SIDE,
            force_rgb,
        )
        .await
        {
            Ok(res) => Some(res),
            Err(error) if !req.fallback_refs.is_empty() => {
                // 模型显式传入的参考图不可读取（常见于把“引用图片”当文件名传）：
                // 自动回退到当前消息附件与 @ 头像，避免整次画图失败。
                notes.push(format!(
                    "指定的参考图无法读取（{}），已自动改用当前消息附件、引用图片与 @ 头像",
                    sanitize_note(&error)
                ));
                match image_refs::resolve_refs(
                    ctx,
                    &req.fallback_refs,
                    image_refs::RECOMMENDED_MAX_SIDE,
                    false,
                )
                .await
                {
                    Ok(res) if !res.refs.is_empty() => Some(res),
                    Ok(_) => None,
                    Err(fallback_err) => {
                        return Err(format!("{fallback_err}。图片没有生成。"));
                    }
                }
            }
            Err(error) => return Err(format!("{error}。图片没有生成。")),
        }
    };
    // 显式参考图部分失败时，补充自动参考图（当前/引用图片、@头像）里尚未包含的图片。
    if let Some(res) = resolution.as_mut()
        && !res.skipped.is_empty()
        && !req.fallback_refs.is_empty()
    {
        if let Ok(extra) = image_refs::resolve_refs(
            ctx,
            &req.fallback_refs,
            image_refs::RECOMMENDED_MAX_SIDE,
            force_rgb,
        )
        .await
        {
            let mut added = 0usize;
            for reference in extra.refs {
                if res.refs.len() >= qwen_ref_limit() {
                    break;
                }
                if !res
                    .refs
                    .iter()
                    .any(|existing| existing.source_digest == reference.source_digest)
                {
                    res.refs.push(reference);
                    added += 1;
                }
            }
            if added > 0 {
                notes.push(format!(
                    "指定的参考图有部分读取失败，已自动补充 {added} 张当前消息/引用图片或 @ 头像"
                ));
            }
        }
    }
    if let Some(res) = &resolution {
        for skipped in &res.skipped {
            notes.push(format!(
                "已跳过参考图「{}」：{}",
                skipped.label,
                sanitize_note(&skipped.reason)
            ));
        }
    }

    let refs: Arc<Vec<ResolvedRef>> = Arc::new(
        resolution
            .as_ref()
            .map(|r| r.refs.clone())
            .unwrap_or_default(),
    );
    let mut effective_consistent: Vec<bool> = Vec::with_capacity(options_list.len());
    for o in &options_list {
        let mut consistent = o.consistent_edit;
        if consistent && refs.len() != 1 {
            notes.push(format!(
                "consistent_edit 仅适用于恰好 1 张参考图（本次 {} 张），已按普通编辑处理",
                refs.len()
            ));
            consistent = false;
        }
        if consistent && o.force_rgba {
            notes.push(
                "consistent_edit 与透明输出（force_rgba）不能同时开启，已按透明输出处理".into(),
            );
            consistent = false;
        }
        effective_consistent.push(consistent);
    }

    // 并行执行全部提示词请求（有界并发）。
    let semaphore = Arc::new(tokio::sync::Semaphore::new(MAX_PARALLEL_REQUESTS));
    let mut set = tokio::task::JoinSet::new();
    for (idx, (options, size)) in options_list.iter().cloned().zip(sizes.iter().cloned()).enumerate()
    {
        let ctx = ctx.clone();
        let cfg = cfg.clone();
        let endpoint = endpoint.clone();
        let refs = refs.clone();
        let semaphore = semaphore.clone();
        let consistent = effective_consistent[idx];
        set.spawn(async move {
            let _permit = semaphore.acquire_owned().await;
            let result = call_qwen_with_retry(
                &ctx,
                &cfg,
                &endpoint,
                &options,
                size.as_deref(),
                &refs,
                consistent,
                idx,
            )
            .await;
            (idx, options, result)
        });
    }
    let mut results: Vec<Option<(ImageOptions, Result<Vec<(Option<String>, Option<String>)>, CallError>)>> =
        (0..options_list.len()).map(|_| None).collect();
    let mut join_errors: Vec<String> = Vec::new();
    let mut cancelled = false;
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((idx, options, result)) => {
                if let Err(err) = &result
                    && err.cancelled
                {
                    cancelled = true;
                }
                results[idx] = Some((options, result));
            }
            Err(error) => join_errors.push(format!("图像请求任务异常：{error}")),
        }
    }
    if cancelled || ctx.is_cancelled() {
        return Err("图片生成已取消".into());
    }

    let mut items: Vec<DeliveryItem> = Vec::new();
    let mut first_error: Option<String> = None;
    let mut planned_ok = 0usize;
    for (idx, slot) in results.into_iter().enumerate() {
        let Some((options, result)) = slot else {
            continue;
        };
        let summary = summarize_prompt(&options.prompt);
        match result {
            Ok(payloads) => {
                if payloads.is_empty() {
                    notes.push(format!("第 {} 项没有返回图片", idx + 1));
                    continue;
                }
                planned_ok += payloads.len();
                for (url, b64) in payloads {
                    items.push(DeliveryItem {
                        url,
                        b64,
                        prompt_summary: summary.clone(),
                    });
                }
            }
            Err(error) => {
                let reason = sanitize_note(&error.message);
                notes.push(format!("第 {} 项生成失败：{reason}", idx + 1));
                if first_error.is_none() {
                    first_error = Some(reason);
                }
            }
        }
    }
    for error in join_errors {
        notes.push(sanitize_note(&error));
        if first_error.is_none() {
            first_error = Some(sanitize_note(&error));
        }
    }
    if items.is_empty() {
        let reason = first_error.unwrap_or_else(|| "没有返回可用图片".into());
        return Err(format!("图片生成失败：{reason}"));
    }

    let delivery = deliver_payloads(
        ctx,
        &items,
        req.reply_to.as_deref(),
        &req.job_id,
        &req.agent_name,
    )
    .await?;
    for failed in &delivery.failed {
        notes.push(format!("有图片发送失败：{}", sanitize_note(failed)));
    }
    if delivery.sent == 0 {
        let reason = delivery
            .failed
            .first()
            .cloned()
            .unwrap_or_else(|| "未知发送错误".into());
        return Err(format!("图片已生成但发送失败：{}", sanitize_note(&reason)));
    }
    let requested = planned.max(planned_ok);
    Ok(build_outcome(
        &endpoint.model,
        requested,
        delivery,
        &refs,
        notes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen_image_options_keep_prompt_and_parse_controls() {
        let opts = parse_image_options(
            "一只猫 --size 1536x1024 --n 3 --seed 42 --no-extend --rgba --consistent-edit --watermark",
        );
        assert_eq!(opts.prompt, "一只猫");
        assert_eq!(opts.size.as_deref(), Some("1536x1024"));
        assert_eq!(opts.n, 3);
        assert_eq!(opts.seed, Some(42));
        assert!(!opts.prompt_extend);
        assert!(opts.force_rgba);
        assert!(opts.consistent_edit);
        assert!(opts.watermark);
    }

    #[test]
    fn qwen_image_size_and_endpoint_detection_are_region_agnostic() {
        assert_eq!(
            qwen_size(Some("1536x1024")).unwrap(),
            Some("1536*1024".into())
        );
        assert_eq!(qwen_size(Some("auto")).unwrap(), None);
        assert_eq!(qwen_size(Some("1:1")).unwrap(), Some("1024*1024".into()));
        assert_eq!(qwen_size(Some("square")).unwrap(), Some("1024*1024".into()));
        let landscape = qwen_size(Some("16:9")).unwrap().unwrap();
        let (w, h) = landscape
            .split_once('*')
            .map(|(a, b)| (a.parse::<u32>().unwrap(), b.parse::<u32>().unwrap()))
            .unwrap();
        assert!(w > h);
        assert!(w * h >= 512 * 512 && w * h <= 2048 * 2048);
        assert!(w <= h * 8);
        assert!(qwen_size(Some("256x256")).is_err());
        assert!(qwen_size(Some("4096x4096")).is_err());
        assert!(qwen_size(Some("1024x100")).is_err());
        assert_eq!(qwen_ref_limit(), 10);
        assert!(is_qwen_image_35_model("qwen/qwen-image-3.5"));
        assert!(is_qwen_image_35_model("qwen-image-3.5"));
        assert!(is_qwen_image_35_model("Qwen-Image-3.5"));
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

    #[test]
    fn canonical_image_model_accepts_bare_and_falls_back_for_unknown() {
        assert_eq!(
            canonical_image_model_spec(Some("qwen-image-3.5")).0,
            "qwen/qwen-image-3.5"
        );
        assert_eq!(
            canonical_image_model_spec(Some("Qwen-Image-3.5")).0,
            "qwen/qwen-image-3.5"
        );
        assert_eq!(
            canonical_image_model_spec(None).0,
            "qwen/qwen-image-3.5"
        );
        let (spec, note) = canonical_image_model_spec(Some("dall-e-3"));
        assert_eq!(spec, "qwen/qwen-image-3.5");
        assert!(note.unwrap().contains("已改用"));
    }

    #[test]
    fn prompt_merge_preserves_multiline_and_structured_defaults() {
        let base = ImageOptions {
            prompt: String::new(),
            size: Some("1024x1024".into()),
            n: 2,
            prompt_extend: true,
            force_rgba: false,
            consistent_edit: false,
            seed: Some(7),
            watermark: false,
        };
        let merged = merge_prompt_options("第一行\n第二行\n", &base);
        assert_eq!(merged.prompt, "第一行\n第二行");
        assert_eq!(merged.size.as_deref(), Some("1024x1024"));
        assert_eq!(merged.n, 2);
        assert_eq!(merged.seed, Some(7));
        // 内联控制项覆盖结构化默认。
        let flagged = merge_prompt_options("画一只狗 --size 16:9 --n 3 --no-extend", &base);
        assert_eq!(flagged.prompt, "画一只狗");
        assert_eq!(flagged.size.as_deref(), Some("16:9"));
        assert_eq!(flagged.n, 3);
        assert!(!flagged.prompt_extend);
    }

    #[test]
    fn api_error_classification_marks_retryable_and_friendly_messages() {
        let (msg, retry) = describe_qwen_error(
            429,
            &json!({"code": "Throttling.RateQuota", "message": "Requests rate limit exceeded"}),
            "",
        );
        assert!(retry);
        assert!(msg.contains("限流"), "{msg}");
        let (msg, retry) = describe_qwen_error(
            400,
            &json!({"code": "InvalidParameter", "message": "image size invalid"}),
            "",
        );
        assert!(!retry);
        assert!(msg.contains("尺寸") || msg.contains("参数"), "{msg}");
        let (msg, retry) = describe_qwen_error(
            400,
            &json!({"code": "DataInspectionFailed", "message": "blocked"}),
            "",
        );
        assert!(!retry);
        assert!(msg.contains("审核"), "{msg}");
        let (_, retry) = describe_qwen_error(503, &json!({}), "");
        assert!(retry);
    }

    #[test]
    fn payload_extraction_handles_url_data_url_and_b64() {
        let value = json!({
            "output": {
                "choices": [
                    {"message": {"content": [{"image": "https://example.invalid/a.png"}, {"image": "data:image/png;base64,AAAA"}]}},
                    {"message": {"content": [{"b64_json": "BBBB"}]}}
                ]
            }
        });
        let payloads = extract_image_payloads(&value);
        assert_eq!(payloads.len(), 3);
        assert!(payloads[0].0.as_deref().unwrap().starts_with("https://"));
        assert!(payloads[1].0.as_deref().unwrap().starts_with("data:image/"));
        assert_eq!(payloads[2].1.as_deref(), Some("BBBB"));
    }

    #[test]
    fn sanitize_note_redacts_urls_and_truncates() {
        let text = sanitize_note("请求 https://example.com/very/long?x=1 失败，请重试");
        assert!(!text.contains("example.com"), "{text}");
        assert!(text.contains("[链接]"), "{text}");
        let long = "长".repeat(300);
        assert!(sanitize_note(&long).chars().count() <= 161);
    }

    #[test]
    fn outcome_keeps_user_fallback_natural_and_tool_text_structured() {
        let refs = vec![ResolvedRef {
            data_url: "data:image/png;base64,AA==".into(),
            width: 100,
            height: 200,
            mime: "image/png",
            bytes: 4,
            label: "引用图片".into(),
            origin: image_refs::RefOrigin::PayloadImage,
            source_digest: "x".into(),
        }];
        let delivery = DeliveryResult {
            sent: 2,
            unknown: 0,
            failed: vec![],
            delivered_summaries: vec!["橘子猫".into(), "橘子猫".into()],
        };
        let outcome = build_outcome(
            "qwen-image-3.5",
            2,
            delivery,
            &refs,
            vec!["已跳过参考图「坏图」：图片解码失败".into()],
        );
        assert_eq!(outcome.sent, 2);
        assert_eq!(outcome.user_fallback, "2 张图片已经发出来啦。");
        assert!(outcome.tool_text.contains("已生成并发送 2 张图片"));
        assert!(outcome.tool_text.contains("图1= 引用图片（100x200）"));
        assert!(outcome.tool_text.contains("不要复述本工具结果"));
        assert!(outcome.history_text.contains("画图："));
    }
}
