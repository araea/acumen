//! 媒体生成房间：图像（/images/generations）、音乐（/suno/*）、视频（/video/generations）。
//! 产物下载到 data/oai/out/media/ 后按配置以图片/语音/视频气泡或群文件发出；发送带稳定
//! op_id，重试不重复副作用；所有外部请求限时、错误回一句原因。
use crate::state::{self, OaiCfg, StoredConfig};
use acumen_sdk::PluginContext;
use base64::Engine as _;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn slug(raw: &str, fallback: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if matches!(
                c,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t'
            ) {
                '_'
            } else {
                c
            }
        })
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    out = out.trim().trim_matches('.').trim_matches('_').to_string();
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

fn keyword_match(model: &str, keywords: &[String]) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    keywords.iter().any(|k| {
        let k = k.trim().to_ascii_lowercase();
        !k.is_empty() && lower.contains(&k)
    })
}

pub fn is_image_model(model: &str, cfg: &OaiCfg) -> bool {
    keyword_match(model, &cfg.image_models)
}
pub fn is_music_model(model: &str, cfg: &OaiCfg) -> bool {
    keyword_match(model, &cfg.music_models)
}
pub fn is_video_model(model: &str, cfg: &OaiCfg) -> bool {
    keyword_match(model, &cfg.video_models)
}

/// Midjourney 房间模型：支持 mj_relax_imagine / mj_fast_imagine / mj / midjourney / niji 等写法。
pub fn is_mj_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower).trim();
    base == "mj"
        || base.starts_with("mj_")
        || base.starts_with("mj-")
        || base.starts_with("midjourney")
        || base.starts_with("niji")
}

fn mj_mode_for(model: &str, cfg: &OaiCfg) -> String {
    let lower = model.trim().to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    if base.contains("fast") {
        "fast".into()
    } else if base.contains("turbo") {
        "turbo".into()
    } else if base.contains("relax") {
        "relax".into()
    } else {
        let mode = cfg.mj_mode.trim().to_ascii_lowercase();
        if matches!(mode.as_str(), "relax" | "fast" | "turbo") {
            mode
        } else {
            "relax".into()
        }
    }
}

fn mj_root(endpoint_base: &str) -> String {
    let base = endpoint_base.trim().trim_end_matches('/');
    let base = base.strip_suffix("/v1").unwrap_or(base);
    base.trim_end_matches('/').to_string()
}

fn mj_value_id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn mj_task_from_value(value: &Value) -> Value {
    for key in ["result", "data"] {
        if let Some(inner) = value.get(key)
            && (inner.get("status").is_some()
                || inner.get("progress").is_some()
                || inner.get("imageUrl").is_some()
                || inner.get("image_url").is_some())
        {
            return inner.clone();
        }
    }
    value.clone()
}

fn mj_code(value: &Value) -> i64 {
    match value.get("code") {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(-1),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(-1),
        _ => -1,
    }
}

async fn translate_mj_prompt(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    prompt: &str,
) -> Result<String, String> {
    let model = state::effective_default_model(cfg, stored);
    if model.trim().is_empty() {
        return Err("未配置默认文本模型".into());
    }
    let params = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": "You translate Midjourney image prompts into concise natural English. Keep every Midjourney parameter/flag (such as --ar, --v, --style, --stylize, --niji, --relax, --fast) unchanged. Keep quoted text that should appear in the image as English words. Output only the translated prompt, no explanation." },
            { "role": "user", "content": prompt }
        ],
        "thinking": "off",
        "max_tokens": 800,
        "timeout_ms": 60000
    });
    let value = state::complete(ctx, params).await?;
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("翻译模型没有返回文本".into());
    }
    if text.chars().count() > 2000 {
        return Err("翻译结果过长".into());
    }
    Ok(text)
}

pub async fn generate_mj(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    model_spec: &str,
    full_prompt: &str,
    reply_to: Option<&str>,
    job_id: &str,
) -> Result<String, String> {
    let endpoint = state::resolve_endpoint(ctx, cfg, stored, model_spec)?;
    let root = mj_root(&endpoint.base);
    if root.is_empty() {
        return Err("Midjourney 接口地址为空".into());
    }
    let mode = mj_mode_for(model_spec, cfg);
    let raw_prompt = full_prompt.trim();
    if raw_prompt.is_empty() {
        return Err("没说画什么，例如：画一只橘猫 --ar 16:9".into());
    }
    // apilio 的 Midjourney 上游拒绝非 ASCII 提示词（无效参数）；中文等先交给默认文本模型翻译成英文，保留 --ar/--style 等参数。
    let translated;
    let prompt = if !raw_prompt.is_ascii() {
        match translate_mj_prompt(ctx, cfg, stored, raw_prompt).await {
            Ok(text) if !text.trim().is_empty() => {
                ctx.log(
                    "info",
                    &format!(
                        "Midjourney 提示词已自动翻译为英文（{} 字）",
                        text.chars().count()
                    ),
                );
                translated = text.trim().to_string();
                translated.as_str()
            }
            Ok(_) => return Err("Midjourney 提示词需英文，自动翻译结果为空".into()),
            Err(error) => {
                return Err(format!(
                    "Midjourney 提示词含非 ASCII 字符且自动翻译失败：{error}；请直接用英文提示词"
                ));
            }
        }
    } else {
        raw_prompt
    };
    let model_base = model_spec.trim().to_ascii_lowercase();
    let model_base = model_base.rsplit('/').next().unwrap_or(&model_base);
    let is_niji = model_base.starts_with("niji");
    let has_version = prompt.to_ascii_lowercase().split_whitespace().any(|w| {
        w == "--v" || w == "--version" || w.starts_with("--v=") || w.starts_with("--version=")
    });
    let prompt_owned;
    let prompt = if !is_niji && !has_version && !cfg.mj_version.trim().is_empty() {
        prompt_owned = format!("{prompt} --v {}", cfg.mj_version.trim());
        prompt_owned.as_str()
    } else {
        prompt
    };
    let submit_url = format!("{root}/mj-{mode}/mj/submit/imagine");
    let body = json!({
        "prompt": prompt,
        "base64Array": [],
        "notifyHook": "",
        "state": "",
        "botType": "MID_JOURNEY",
    });
    let (status, value, raw) = http_json(
        ctx,
        "POST",
        &submit_url,
        &endpoint.key,
        Some(&body),
        60_000,
        512 * 1024,
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "Midjourney 提交失败（HTTP {status}）：{}",
            api_error(&value, &raw)
        ));
    }
    let code = mj_code(&value);
    let desc = value
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let task_id = value.get("result").and_then(mj_value_id);
    if !(code == 1 || ((code == 21 || code == 22) && task_id.is_some())) {
        return Err(format!(
            "Midjourney 提交失败（code {code}）：{}",
            if desc.is_empty() {
                raw.chars().take(200).collect::<String>()
            } else {
                desc
            }
        ));
    }
    let task_id = task_id.ok_or("Midjourney 提交成功但没返回任务 ID")?;
    ctx.log(
        "info",
        &format!("Midjourney 任务已提交：{task_id}（{mode}）"),
    );

    let deadline = cfg.media_timeout_seconds.clamp(60, 3600) * 1000;
    let started = std::time::Instant::now();
    let fetch_url = format!("{root}/mj-{mode}/mj/task/{task_id}/fetch");
    let image_url: String;
    let mut last_status = String::new();
    loop {
        if ctx.is_cancelled() {
            return Err("cancelled".into());
        }
        let (st, v, raw) = http_json(
            ctx,
            "GET",
            &fetch_url,
            &endpoint.key,
            None,
            45_000,
            1024 * 1024,
        )
        .await?;
        if !(200..300).contains(&st) {
            return Err(format!(
                "Midjourney 查询失败（HTTP {st}）：{}",
                api_error(&v, &raw)
            ));
        }
        let task = mj_task_from_value(&v);
        let task_status = task
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        let progress = task
            .get("progress")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let candidate = task
            .get("imageUrl")
            .or_else(|| task.get("image_url"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if task_status != last_status {
            ctx.log(
                "info",
                &format!(
                    "Midjourney {task_id}: {} {progress}",
                    if task_status.is_empty() {
                        "?"
                    } else {
                        &task_status
                    }
                ),
            );
            last_status = task_status.clone();
        }
        if task_status == "SUCCESS" || (progress == "100%" && !candidate.is_empty()) {
            if candidate.is_empty() {
                return Err("Midjourney 任务完成但没有返回图片地址".into());
            }
            image_url = candidate;
            break;
        }
        if task_status == "FAILURE" || task_status == "CANCEL" {
            let reason = task
                .get("failReason")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    v.get("description")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or("Midjourney 任务失败");
            return Err(format!("Midjourney 任务失败：{}", reason.trim()));
        }
        if task_status.is_empty() && mj_code(&v) != -1 && !(200..300).contains(&st) {
            return Err(format!("Midjourney 查询失败：{}", api_error(&v, &raw)));
        }
        if started.elapsed().as_millis() as u64 >= deadline {
            return Err(format!(
                "Midjourney 任务等待超时（{task_id}，最后状态 {} {progress}）",
                if task_status.is_empty() {
                    "未知"
                } else {
                    &task_status
                }
            ));
        }
        tokio::time::sleep(Duration::from_millis(poll_ms())).await;
    }
    if !(image_url.starts_with("http://") || image_url.starts_with("https://")) {
        return Err("Midjourney 返回的图片地址不是 HTTP 链接".into());
    }
    let stamp = chrono::Utc::now().timestamp_millis();
    let safe_id: String = job_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    let out_dir = ctx.data_dir().join("out/media");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建输出目录失败：{e}"))?;
    let tmp_rel = format!("out/media/mj-{safe_id}-{stamp}.download");
    let headers = json!({ "User-Agent": "Mozilla/5.0", "Referer": "https://www.midjourney.com/" });
    let downloaded = ctx
        .http_download(&image_url, &tmp_rel, headers, 64 * 1024 * 1024)
        .await
        .map_err(|e| format!("Midjourney 图片下载失败：{}", e.message))?;
    if downloaded.get("saved").and_then(Value::as_bool) != Some(true) {
        let _ = std::fs::remove_file(ctx.data_dir().join(&tmp_rel));
        return Err(format!(
            "Midjourney 图片下载失败（HTTP {}）",
            downloaded
                .get("status")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        ));
    }
    let bytes = std::fs::read(ctx.data_dir().join(&tmp_rel))
        .map_err(|e| format!("读取 Midjourney 图片失败：{e}"))?;
    let _ = std::fs::remove_file(ctx.data_dir().join(&tmp_rel));
    if bytes.len() < 64 || bytes.len() > 64 * 1024 * 1024 {
        return Err("Midjourney 图片大小异常".into());
    }
    let (ext, mime) = detect_mime(&bytes);
    let rel = format!("out/media/mj-{safe_id}-{stamp}.{ext}");
    std::fs::write(ctx.data_dir().join(&rel), &bytes)
        .map_err(|e| format!("保存 Midjourney 图片失败：{e}"))?;
    let dims = image::load_from_memory(&bytes)
        .ok()
        .map(|img| (img.width(), img.height()));
    let name = format!("Midjourney-{stamp}.{ext}");
    let params = json!({
        "path": rel, "name": name, "mime": mime, "image": true,
        "reply_to": reply_to, "op_id": format!("job:{job_id}:mj:img"),
    });
    let send_result = ctx.call_timeout("send_file", params, 30_000).await;
    let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    match send_result {
        Ok(_) => {}
        Err(error) if error.code == "send_unknown" => return Ok(format!("[Midjourney] {prompt}")),
        Err(error) => return Err(format!("Midjourney 图片发送失败：{}", error.message)),
    }
    let size_note = dims.map(|(w, h)| format!(" {w}×{h}")).unwrap_or_default();
    Ok(format!("[Midjourney] {prompt}（{mode}{size_note}）"))
}

fn poll_ms() -> u64 {
    std::env::var("ACUMEN_OAI_MEDIA_POLL_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v >= 50)
        .unwrap_or(5000)
}

fn api_base(endpoint_base: &str) -> String {
    let b = endpoint_base.trim().trim_end_matches('/');
    b.strip_suffix("/v1")
        .unwrap_or(b)
        .trim_end_matches('/')
        .to_string()
}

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
    quality: Option<String>,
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
            quality: None,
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
            "--quality" | "-q" | "画质" => {
                if let Some(v) = it.peek().copied().filter(|v| {
                    matches!(
                        v.to_ascii_lowercase().as_str(),
                        "auto" | "low" | "medium" | "high"
                    )
                }) {
                    opts.quality = Some(v.to_ascii_lowercase());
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

fn is_qwen_image_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    let bare = lower.rsplit('/').next().unwrap_or(&lower);
    bare == "qwen-image" || bare.starts_with("qwen-image-") || bare.starts_with("qwen_image_")
}

fn is_qwen_dashscope_endpoint(endpoint: &state::Endpoint) -> bool {
    if !is_qwen_image_model(&endpoint.model) {
        return false;
    }
    let provider = endpoint
        .provider
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let base = endpoint.base.to_ascii_lowercase();
    provider == "qwen"
        || provider == "dashscope"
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

/// 官方文档：qwen-image-3.5 / 2.1 支持 1-10 张参考图，qwen-image-3.0 支持 1-3 张。
fn qwen_ref_limit(model: &str) -> usize {
    let bare = model.trim().to_ascii_lowercase();
    let bare = bare.rsplit('/').next().unwrap_or(&bare).to_string();
    if bare.starts_with("qwen-image-3.0") {
        3
    } else {
        10
    }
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
    let ref_limit = qwen_ref_limit(&endpoint.model);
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
        // 质量优先：开启提示词改写思考，并让 qwen-image-3.5 走官方默认的 agent 改写。
        parameters["enable_thinking"] = json!(true);
        let bare_model = endpoint
            .model
            .trim()
            .to_ascii_lowercase()
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string();
        if bare_model == "qwen-image-3.5" {
            parameters["prompt_extend_mode"] = json!("agent");
        }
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
    if is_qwen_dashscope_endpoint(&endpoint) {
        return generate_qwen_image(ctx, cfg, &endpoint, &opts, source_images, reply_to, job_id)
            .await;
    }
    let url = format!("{}/images/generations", endpoint.base.trim_end_matches('/'));
    let mut body = json!({
        "model": endpoint.model,
        "prompt": opts.prompt.trim(),
        "n": opts.n.min(4),
        "response_format": "url",
    });
    if let Some(size) = opts.size {
        body["size"] = json!(size);
    }
    if let Some(quality) = opts.quality {
        body["quality"] = json!(quality);
    }
    if !source_images.is_empty() && is_qwen_image_model(&endpoint.model) {
        let mut images = Vec::new();
        for source in source_images.iter().take(qwen_ref_limit(&endpoint.model)) {
            images.push(image_input_data_url(ctx, source).await?);
        }
        body["image"] = json!(images);
    }
    let timeout_ms = cfg.request_timeout_ms().clamp(30_000, 240_000);
    let (status, value, raw) = http_json(
        ctx,
        "POST",
        &url,
        &endpoint.key,
        Some(&body),
        timeout_ms,
        2 * 1024 * 1024,
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "图像接口 HTTP {status}：{}",
            api_error(&value, &raw)
        ));
    }
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut payloads = Vec::new();
    for item in items.iter().take(4) {
        let img_url = item.get("url").and_then(Value::as_str).map(str::to_string);
        let b64 = item
            .get("b64_json")
            .and_then(Value::as_str)
            .map(str::to_string);
        if img_url.is_some() || b64.is_some() {
            payloads.push((img_url, b64));
        }
    }
    let (sent, unknown) = send_image_payloads(ctx, &payloads, reply_to, job_id, "画图").await?;
    if unknown {
        return Ok(format!("[画图] {}", opts.prompt.trim()));
    }
    Ok(format!("[画图] {}（{} 张）", opts.prompt.trim(), sent))
}

#[derive(Debug, Default, Clone)]
struct MusicOptions {
    prompt: String,
    title: String,
    tags: String,
    version: String,
    instrumental: bool,
    send: Option<String>,
}

fn parse_music_options(input: &str) -> MusicOptions {
    let mut opts = MusicOptions::default();
    let mut words = Vec::new();
    let mut it = input.split_whitespace().peekable();
    while let Some(tok) = it.next() {
        match tok.to_ascii_lowercase().as_str() {
            "--标题" | "--title" | "--歌名" => {
                if let Some(v) = it.next() {
                    opts.title = v.to_string();
                } else {
                    words.push(tok);
                }
            }
            "--风格" | "--tags" | "--tag" => {
                if let Some(v) = it.next() {
                    opts.tags = v.to_string();
                } else {
                    words.push(tok);
                }
            }
            "--版本" | "--mv" => {
                if let Some(v) = it.next() {
                    opts.version = v.to_string();
                } else {
                    words.push(tok);
                }
            }
            "--纯音乐" | "--instrumental" | "--instrument" => opts.instrumental = true,
            "--语音" | "--voice" => opts.send = Some("voice".into()),
            "--文件" | "--群文件" | "--file" => opts.send = Some("file".into()),
            "--都发" | "--both" => opts.send = Some("both".into()),
            _ => words.push(tok),
        }
    }
    opts.prompt = words.join(" ");
    opts
}

fn looks_like_lyrics(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "[verse",
        "[chorus",
        "[bridge",
        "[intro",
        "[outro",
        "[pre-chorus",
        "[hook",
        "[主歌",
        "[副歌",
        "[间奏",
        "[尾声",
    ]
    .iter()
    .any(|m| lower.contains(m))
}

fn mmss(seconds: f64) -> String {
    let t = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", t / 60, t % 60)
}

pub async fn generate_music(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    model_spec: &str,
    full_prompt: &str,
    reply_to: Option<&str>,
    job_id: &str,
) -> Result<String, String> {
    let endpoint = state::resolve_endpoint(ctx, cfg, stored, model_spec)?;
    let base = api_base(&endpoint.base);
    let opts = parse_music_options(full_prompt);
    if opts.prompt.trim().is_empty() {
        return Err("没说想写什么歌，例如：写歌 一首关于秋天的民谣".into());
    }
    let version = if opts.version.trim().is_empty() {
        cfg.music_version.trim().to_string()
    } else {
        opts.version.trim().to_string()
    };
    let custom = looks_like_lyrics(&opts.prompt);
    let submit_body = json!({
        "prompt": if custom { opts.prompt.trim() } else { "" },
        "tags": opts.tags.trim(),
        "title": opts.title.trim(),
        "mv": if version.is_empty() { "chirp-v5" } else { &version },
        "make_instrumental": opts.instrumental,
        "gpt_description_prompt": if custom { "" } else { opts.prompt.trim() },
        "task_id": "", "continue_at": 0, "continue_clip_id": "", "notify_hook": "",
    });
    let submit_url = format!("{base}/suno/submit/music");
    let (status, value, raw) = http_json(
        ctx,
        "POST",
        &submit_url,
        &endpoint.key,
        Some(&submit_body),
        45_000,
        512 * 1024,
    )
    .await?;
    let code = value.get("code").and_then(Value::as_str).unwrap_or("");
    if !(200..300).contains(&status) || !code.eq_ignore_ascii_case("success") {
        return Err(format!(
            "Suno 提交失败（HTTP {status}）：{}",
            api_error(&value, &raw)
        ));
    }
    let data_str = |v: &Value| -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    let task_id = value
        .get("data")
        .and_then(data_str)
        .ok_or("Suno 提交成功但没返回任务 ID")?;
    let deadline = (cfg.media_timeout_seconds.clamp(60, 3600)) * 1000;
    let started = std::time::Instant::now();
    let poll_url = format!("{base}/suno/fetch/{task_id}");
    let mut clips: Vec<Value>;
    let mut cost: f64;
    loop {
        if ctx.is_cancelled() {
            return Err("cancelled".into());
        }
        let (st, v, raw) = http_json(
            ctx,
            "GET",
            &poll_url,
            &endpoint.key,
            None,
            45_000,
            1024 * 1024,
        )
        .await?;
        let code = v.get("code").and_then(Value::as_str).unwrap_or("");
        if !(200..300).contains(&st) || !code.eq_ignore_ascii_case("success") {
            return Err(format!(
                "查询 Suno 任务失败（HTTP {st}）：{}",
                api_error(&v, &raw)
            ));
        }
        let task = v.get("data").cloned().unwrap_or(Value::Null);
        let status = task
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let progress = task.get("progress").and_then(Value::as_str).unwrap_or("");
        cost = task.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
        let data_clips: Vec<Value> = task
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if status == "SUCCESS" || (progress.trim() == "100%" && !data_clips.is_empty()) {
            clips = data_clips;
            break;
        }
        if status == "FAILURE" {
            let reason = task
                .get("fail_reason")
                .and_then(Value::as_str)
                .unwrap_or("Suno 任务执行失败");
            return Err(reason.to_string());
        }
        if started.elapsed().as_millis() as u64 >= deadline {
            return Err(format!("等了太久还没出歌（任务 {task_id}）"));
        }
        tokio::time::sleep(Duration::from_millis(poll_ms())).await;
    }
    if clips.is_empty() {
        return Err("Suno 任务完成但没有返回音频".into());
    }
    clips.truncate(2);
    let title = clips
        .iter()
        .find_map(|c| {
            c.get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("生成完成")
        .to_string();
    let base_name = slug(&title, "music");
    let send_mode = opts
        .send
        .clone()
        .unwrap_or_else(|| cfg.music_send.clone())
        .to_ascii_lowercase();
    let want_voice = send_mode != "file" && send_mode != "文件" && send_mode != "群文件";
    let want_file = send_mode != "voice" && send_mode != "语音";
    let stamp = chrono::Utc::now().timestamp_millis();
    let out_dir = ctx.data_dir().join("out/media");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建输出目录失败：{e}"))?;
    let mut durations = Vec::new();
    let mut first_lyrics = String::new();
    let mut first_tags = String::new();
    let mut first_version = version.clone();
    let mut sent_any = false;
    let mut cover_sent = false;
    let headers = json!({ "User-Agent": "Mozilla/5.0" });
    for (i, clip) in clips.iter().enumerate() {
        let audio_url = clip
            .get("audio_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if audio_url.is_empty() {
            continue;
        }
        let duration = clip.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
        durations.push(mmss(duration));
        if i == 0 {
            first_lyrics = clip
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            first_tags = clip
                .get("tags")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(v) = clip
                .get("major_model_version")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| clip.get("model_name").and_then(Value::as_str))
            {
                first_version = v.to_string();
            }
        }
        let rel = format!("out/media/music-{job_id}-{stamp}-{i}.mp3");
        match ctx
            .http_download(audio_url, &rel, headers.clone(), 64 * 1024 * 1024)
            .await
        {
            Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {}
            Ok(v) => {
                ctx.log(
                    "warn",
                    &format!(
                        "music download failed status={}",
                        v.get("status").and_then(Value::as_u64).unwrap_or(0)
                    ),
                );
                continue;
            }
            Err(e) => {
                ctx.log("warn", &format!("music download error: {}", e.message));
                continue;
            }
        }
        let file_name = if clips.len() > 1 {
            format!("{base_name} {}.mp3", i + 1)
        } else {
            format!("{base_name}.mp3")
        };
        if i == 0
            && !cover_sent
            && let Some(img_url) = clip
                .get("image_url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            let cover_rel = format!("out/media/music-cover-{job_id}-{stamp}.jpg");
            if let Ok(v) = ctx
                .http_download(img_url, &cover_rel, headers.clone(), 16 * 1024 * 1024)
                .await
                && v.get("saved").and_then(Value::as_bool) == Some(true)
            {
                let _ = ctx.call_timeout("send_file", json!({
                            "path": cover_rel, "name": format!("{base_name}-封面.jpg"), "mime": "image/jpeg", "image": true,
                            "op_id": format!("job:{job_id}:music:cover"),
                        }), 30_000).await;
                cover_sent = true;
                let _ = std::fs::remove_file(ctx.data_dir().join(&cover_rel));
            }
        }
        if want_voice {
            let ok = ctx
                .call_timeout(
                    "send_file",
                    json!({
                        "path": rel, "name": file_name, "mime": "audio/mpeg", "audio": true,
                        "op_id": format!("job:{job_id}:music:audio:{i}"),
                    }),
                    30_000,
                )
                .await
                .is_ok();
            sent_any |= ok;
        }
        if want_file {
            let ok = ctx
                .call_timeout(
                    "send_file",
                    json!({
                        "path": rel, "name": file_name, "mime": "audio/mpeg", "audio": false,
                        "reply_to": if i == 0 { reply_to } else { None },
                        "op_id": format!("job:{job_id}:music:file:{i}"),
                    }),
                    30_000,
                )
                .await
                .is_ok();
            sent_any |= ok;
        }
        let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    }
    if !sent_any {
        return Err("歌曲下载或发送失败".into());
    }
    let mut summary = title.clone();
    let mut meta = if durations.len() > 1 {
        format!("两个版本：{}", durations.join(" / "))
    } else {
        durations.join(" / ")
    };
    if !first_version.trim().is_empty() {
        meta.push_str(&format!(" · Suno {}", first_version.trim()));
    }
    if cost > 0.0 {
        meta.push_str(&format!(" · ${cost:.2}"));
    }
    summary.push('\n');
    summary.push_str(&meta);
    let tags = first_tags.trim();
    if !tags.is_empty() {
        let style: String = tags.chars().take(60).collect();
        summary.push_str("\n风格：");
        summary.push_str(style.trim_end_matches(['，', ',', '；', ';']));
    }
    let lyrics: Vec<&str> = first_lyrics
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !(l.starts_with('[') && l.ends_with(']')))
        .take(4)
        .collect();
    if !lyrics.is_empty() {
        summary.push_str("\n\n歌词\n");
        summary.push_str(&lyrics.join("\n"));
    }
    let _ = ctx
        .call_timeout(
            "send_message",
            json!({
                "text": summary, "reply_to": reply_to, "op_id": format!("job:{job_id}:music:text"),
            }),
            25_000,
        )
        .await;
    Ok(format!("[写歌] {}", summary))
}

#[derive(Debug, Default)]
struct VideoOptions {
    prompt: String,
    seconds: Option<String>,
    size: Option<String>,
    send: Option<String>,
}

fn parse_video_options(input: &str, default_seconds: u32) -> VideoOptions {
    let mut opts = VideoOptions::default();
    let mut words = Vec::new();
    let mut it = input.split_whitespace().peekable();
    while let Some(tok) = it.next() {
        match tok.to_ascii_lowercase().as_str() {
            "--秒数" | "--时长" | "--seconds" | "--duration" | "-t" => {
                if let Some(v) = it
                    .peek()
                    .copied()
                    .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()))
                {
                    opts.seconds = Some(v.to_string());
                    it.next();
                } else {
                    words.push(tok);
                }
            }
            "--尺寸" | "--分辨率" | "--size" | "-s" => {
                if let Some(v) = it.next() {
                    opts.size = Some(v.to_string());
                } else {
                    words.push(tok);
                }
            }
            "--竖屏" | "--portrait" | "--vertical" => opts.size = Some("720x1280".into()),
            "--横屏" | "--landscape" | "--horizontal" => opts.size = Some("1280x720".into()),
            "--视频" | "--video" => opts.send = Some("video".into()),
            "--文件" | "--群文件" | "--file" => opts.send = Some("file".into()),
            "--都发" | "--both" => opts.send = Some("both".into()),
            _ => words.push(tok),
        }
    }
    opts.prompt = words.join(" ");
    if opts.seconds.is_none() {
        opts.seconds = Some(default_seconds.to_string());
    }
    opts
}

pub async fn generate_video(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    model_spec: &str,
    full_prompt: &str,
    reply_to: Option<&str>,
    job_id: &str,
) -> Result<String, String> {
    let endpoint = state::resolve_endpoint(ctx, cfg, stored, model_spec)?;
    // 视频接口沿用 OpenAI 兼容基址（含 /v1）；去掉 /v1 会落到站点首页 HTML（apilio 实测）。
    let base = endpoint.base.trim().trim_end_matches('/').to_string();
    let opts = parse_video_options(full_prompt, cfg.video_seconds);
    if opts.prompt.trim().is_empty() {
        return Err("没说拍什么，例如：视频 雪山日出延时".into());
    }
    let seconds = opts
        .seconds
        .clone()
        .unwrap_or_else(|| cfg.video_seconds.to_string());
    let size = opts.size.clone().unwrap_or_else(|| "1280x720".into());
    let submit_body = json!({ "model": endpoint.model, "prompt": opts.prompt.trim(), "seconds": seconds, "size": size });
    let submit_url = format!("{base}/video/generations");
    let (status, value, raw) = http_json(
        ctx,
        "POST",
        &submit_url,
        &endpoint.key,
        Some(&submit_body),
        60_000,
        512 * 1024,
    )
    .await?;
    let task_id = value
        .get("task_id")
        .and_then(Value::as_str)
        .or_else(|| value.get("id").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "提交视频任务失败（HTTP {status}）：{}",
                api_error(&value, &raw)
            )
        })?;
    let submit_seconds = value
        .get("seconds")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let deadline = cfg.media_timeout_seconds.clamp(60, 3600) * 1000;
    let started = std::time::Instant::now();
    let poll_url = format!("{base}/video/generations/{task_id}");
    let video_url: String;
    let mut shown_seconds = submit_seconds.unwrap_or_else(|| seconds.clone());
    let mut cost: f64;
    loop {
        if ctx.is_cancelled() {
            return Err("cancelled".into());
        }
        let (st, v, raw) = http_json(
            ctx,
            "GET",
            &poll_url,
            &endpoint.key,
            None,
            60_000,
            1024 * 1024,
        )
        .await?;
        if !(200..300).contains(&st) {
            return Err(format!(
                "查询视频任务失败（HTTP {st}）：{}",
                api_error(&v, &raw)
            ));
        }
        let task = v.get("data").cloned().unwrap_or(Value::Null);
        let task_status = task
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase();
        let progress = task.get("progress").and_then(Value::as_str).unwrap_or("");
        cost = task.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
        let inner = task.get("data").cloned().unwrap_or(Value::Null);
        let candidate = inner
            .get("video_url")
            .or_else(|| inner.get("url"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());
        if task_status == "SUCCESS" || (progress.trim() == "100%" && candidate.is_some()) {
            video_url = candidate
                .ok_or("视频任务完成但没给下载地址")?
                .trim()
                .to_string();
            if let Some(s) = inner
                .get("seconds")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                shown_seconds = s.to_string();
            }
            break;
        }
        if task_status == "FAILURE" {
            let reason = task
                .get("fail_reason")
                .and_then(Value::as_str)
                .unwrap_or("视频生成失败");
            return Err(reason.to_string());
        }
        if started.elapsed().as_millis() as u64 >= deadline {
            return Err(format!("等了太久还没出片（任务 {task_id}）"));
        }
        tokio::time::sleep(Duration::from_millis(poll_ms())).await;
    }
    let out_dir = ctx.data_dir().join("out/media");
    std::fs::create_dir_all(&out_dir).map_err(|e| format!("建输出目录失败：{e}"))?;
    let stamp = chrono::Utc::now().timestamp_millis();
    let rel = format!("out/media/video-{job_id}-{stamp}.mp4");
    let headers = json!({ "User-Agent": "Mozilla/5.0" });
    match ctx
        .http_download(&video_url, &rel, headers, 64 * 1024 * 1024)
        .await
    {
        Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {}
        Ok(v) => {
            return Err(format!(
                "视频下载失败（HTTP {}）",
                v.get("status").and_then(Value::as_u64).unwrap_or(0)
            ));
        }
        Err(e) => return Err(format!("视频下载失败：{}", e.message)),
    }
    let caption = slug(&opts.prompt, "video");
    let file_name = format!("{caption}.mp4");
    let mode = opts
        .send
        .clone()
        .unwrap_or_else(|| cfg.video_send.clone())
        .to_ascii_lowercase();
    let want_video = mode != "file" && mode != "文件" && mode != "群文件";
    let want_file = mode != "video" && mode != "视频";
    let mut sent = false;
    if want_video {
        sent |= ctx
            .call_timeout(
                "send_file",
                json!({
                    "path": rel, "name": file_name, "mime": "video/mp4", "video": true,
                    "op_id": format!("job:{job_id}:video:bubble"),
                }),
                30_000,
            )
            .await
            .is_ok();
    }
    if want_file {
        sent |= ctx
            .call_timeout(
                "send_file",
                json!({
                    "path": rel, "name": file_name, "mime": "video/mp4",
                    "reply_to": reply_to, "op_id": format!("job:{job_id}:video:file"),
                }),
                30_000,
            )
            .await
            .is_ok();
    }
    let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    if !sent {
        return Err("视频发送失败".into());
    }
    let mut summary = format!("{} 秒 · {}", shown_seconds.trim(), endpoint.model);
    if cost > 0.0 {
        summary.push_str(&format!(" · ${cost:.2}"));
    }
    let text = format!(
        "{}\n{}",
        opts.prompt.trim().chars().take(80).collect::<String>(),
        summary
    );
    let _ = ctx
        .call_timeout(
            "send_message",
            json!({
                "text": text, "reply_to": reply_to, "op_id": format!("job:{job_id}:video:text"),
            }),
            25_000,
        )
        .await;
    Ok(format!("[视频] {text}"))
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
        assert_eq!(qwen_ref_limit("qwen-image-3.5"), 10);
        assert_eq!(qwen_ref_limit("qwen/qwen-image-2.1-pro"), 10);
        assert_eq!(qwen_ref_limit("qwen-image-3.0"), 3);
        assert!(is_qwen_image_model("qwen/qwen-image-3.5"));
        assert!(is_qwen_image_model("qwen-image-3.0-pro"));
        assert!(!is_qwen_image_model("qwen-plus"));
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
