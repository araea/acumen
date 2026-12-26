//! DeepSeek Search API 图片搜索：以文搜图（text_to_image）与以图搜图（image_to_image）。
//! 支持公网图片/收件箱附件/工作区文件、相对区域裁剪、失败重试与结果图直达视觉上下文。
use acumen_sdk::PluginContext;
use base64::Engine as _;
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::time::Duration;

use crate::search::{SearchConfig, Session};

const MAX_QUERY_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_INPUT_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const MAX_REQUEST_BYTES: usize = 48 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_ATTACH_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOOL_OUTPUT_CHARS: usize = 14_000;

pub struct ImageSearchOutcome {
    pub text: String,
    pub images: Vec<String>,
}

struct TempCleanup(Vec<PathBuf>);
impl TempCleanup {
    fn new() -> Self {
        Self(Vec::new())
    }
    fn track(&mut self, path: PathBuf) {
        self.0.push(path);
    }
}
impl Drop for TempCleanup {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Region {
    x_min: f64,
    y_min: f64,
    x_max: f64,
    y_max: f64,
}

impl Region {
    fn is_full(&self) -> bool {
        self.x_min <= 1e-9
            && self.y_min <= 1e-9
            && self.x_max >= 1.0 - 1e-9
            && self.y_max >= 1.0 - 1e-9
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

fn clip_chars(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        text.to_string()
    } else {
        text.chars().take(max).collect::<String>() + "…"
    }
}

fn parse_region(raw: Option<&Value>) -> Result<Option<Region>, String> {
    let Some(value) = raw else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let obj = value
        .as_object()
        .ok_or("region 必须是对象 {x_min, y_min, x_max, y_max}")?;
    let read_num = |key: &str, default: f64| -> Result<f64, String> {
        match obj.get(key) {
            None => Ok(default),
            Some(Value::Null) => Ok(default),
            Some(Value::Number(n)) => n
                .as_f64()
                .ok_or_else(|| format!("region.{key} 不是有效数字")),
            Some(Value::String(s)) => s
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("region.{key} 不是有效数字")),
            Some(_) => Err(format!("region.{key} 必须是数字")),
        }
    };
    let x_min = read_num("x_min", 0.0)?;
    let y_min = read_num("y_min", 0.0)?;
    let x_max = read_num("x_max", 1.0)?;
    let y_max = read_num("y_max", 1.0)?;
    for (name, v) in [
        ("x_min", x_min),
        ("y_min", y_min),
        ("x_max", x_max),
        ("y_max", y_max),
    ] {
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return Err(format!("region.{name} 必须在 0~1 之间"));
        }
    }
    if x_max <= x_min + 1e-6 || y_max <= y_min + 1e-6 {
        return Err("region 需要 x_max > x_min 且 y_max > y_min".into());
    }
    Ok(Some(Region {
        x_min,
        y_min,
        x_max,
        y_max,
    }))
}

struct PreparedImage {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
    encoding: String,
    cropped: bool,
}

fn prepare_query_image(bytes: Vec<u8>, region: Option<&Region>) -> Result<PreparedImage, String> {
    if bytes.is_empty() {
        return Err("查询图片是空的".into());
    }
    let format = image::guess_format(&bytes).map_err(|e| format!("无法识别图片格式：{e}"))?;
    let source_ok = matches!(
        format,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::Gif
            | image::ImageFormat::WebP
    );
    let decoded = image::load_from_memory(&bytes)
        .map_err(|e| format!("图片解码失败（支持 JPEG/PNG/GIF/WebP）：{e}"))?;
    let (w0, h0) = (decoded.width(), decoded.height());
    if w0 < 10 || h0 < 10 {
        return Err(format!("图片尺寸太小（{w0}×{h0}，单边至少 10 像素）"));
    }
    let active_region = region.filter(|r| !r.is_full());
    if active_region.is_none()
        && source_ok
        && w0 <= 8192
        && h0 <= 8192
        && bytes.len() <= MAX_QUERY_IMAGE_BYTES
    {
        return Ok(PreparedImage {
            bytes,
            width: w0,
            height: h0,
            encoding: "original".into(),
            cropped: false,
        });
    }
    drop(bytes);
    let mut img = if let Some(reg) = active_region {
        let left = (reg.x_min * w0 as f64).floor().clamp(0.0, (w0 - 1) as f64) as u32;
        let top = (reg.y_min * h0 as f64).floor().clamp(0.0, (h0 - 1) as f64) as u32;
        let right = (reg.x_max * w0 as f64)
            .ceil()
            .clamp((left + 1) as f64, w0 as f64) as u32;
        let bottom = (reg.y_max * h0 as f64)
            .ceil()
            .clamp((top + 1) as f64, h0 as f64) as u32;
        let cw = right.saturating_sub(left);
        let ch = bottom.saturating_sub(top);
        if cw < 10 || ch < 10 {
            return Err(format!("裁剪区域太小（{cw}×{ch}，单边至少 10 像素）"));
        }
        decoded.crop_imm(left, top, cw, ch)
    } else {
        decoded
    };
    if img.width() > 8192 || img.height() > 8192 {
        img = img.thumbnail(8192, 8192);
    }
    if img.width() < 10 || img.height() < 10 {
        return Err(format!(
            "图片尺寸太小（{}×{}，单边至少 10 像素）",
            img.width(),
            img.height()
        ));
    }
    let cropped = active_region.is_some();
    let mut rgb = img.to_rgb8();
    let mut quality: u8 = 90;
    loop {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            use image::ImageEncoder as _;
            let mut encoder =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, quality);
            encoder
                .write_image(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(|e| format!("图片编码失败：{e}"))?;
        }
        let out = cursor.into_inner();
        if out.len() <= MAX_QUERY_IMAGE_BYTES {
            return Ok(PreparedImage {
                bytes: out,
                width: rgb.width(),
                height: rgb.height(),
                encoding: "jpeg".into(),
                cropped,
            });
        }
        if quality > 60 {
            quality -= 10;
            continue;
        }
        let nw = (rgb.width() / 2).max(10);
        let nh = (rgb.height() / 2).max(10);
        if nw == rgb.width() && nh == rgb.height() {
            return Err("处理后的图片仍超过 32 MB，请换一张更小的图".into());
        }
        let scaled = image::DynamicImage::ImageRgb8(rgb)
            .thumbnail(nw, nh)
            .to_rgb8();
        rgb = scaled;
        quality = 80;
        if rgb.width() < 10 || rgb.height() < 10 {
            return Err("图片缩得太小（单边至少 10 像素）".into());
        }
    }
}

fn local_image_bytes(ctx: &PluginContext, raw: &str) -> Result<Vec<u8>, String> {
    let read_path = |path: PathBuf| -> Result<Vec<u8>, String> {
        let meta = std::fs::metadata(&path).map_err(|e| format!("读取图片元信息失败：{e}"))?;
        if !meta.is_file() {
            return Err("目标不是普通文件".into());
        }
        if meta.len() == 0 {
            return Err("图片文件是空的".into());
        }
        if meta.len() > MAX_INPUT_IMAGE_BYTES as u64 {
            return Err("图片文件超过 64 MB".into());
        }
        std::fs::read(&path).map_err(|e| format!("读取图片失败：{e}"))
    };
    if let Some(rest) = raw.strip_prefix("inbox/") {
        let path = crate::attachments::inbox_path(ctx, rest)
            .ok_or_else(|| format!("收件箱里找不到图片「{rest}」"))?;
        return read_path(path);
    }
    let mut candidates: Vec<String> = vec![raw.to_string()];
    if let Some(rest) = raw.strip_prefix("workspace/") {
        candidates.push(rest.to_string());
    }
    for cand in &candidates {
        if let Ok(path) = crate::local::workspace_path(ctx, cand) {
            return read_path(path);
        }
    }
    if let Some(path) = crate::attachments::inbox_path(ctx, raw) {
        return read_path(path);
    }
    Err(format!(
        "找不到图片「{raw}」（可给 http(s) 图片链接、收件箱附件名或工作区相对路径）"
    ))
}

fn write_request_json(path: &std::path::Path, body: &Value) -> Result<usize, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建搜索缓存目录失败：{e}"))?;
    }
    let file = std::fs::File::create(path).map_err(|e| format!("创建图片搜索请求文件失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    let mut writer = std::io::BufWriter::new(file);
    serde_json::to_writer(&mut writer, body).map_err(|e| format!("序列化图片搜索请求失败：{e}"))?;
    use std::io::Write as _;
    writer
        .flush()
        .map_err(|e| format!("写入图片搜索请求失败：{e}"))?;
    let len = std::fs::metadata(path)
        .map_err(|e| format!("读取请求文件大小失败：{e}"))?
        .len() as usize;
    if len > MAX_REQUEST_BYTES {
        return Err(format!(
            "图片搜索请求体过大（{len} 字节，上限 48 MB），请换一张更小的图或降低画质"
        ));
    }
    Ok(len)
}

fn error_message_from_text(text: &str) -> String {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        if let Some(msg) = value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return msg.to_string();
        }
        if let Some(msg) = value
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return msg.to_string();
        }
    }
    text.chars()
        .take(200)
        .collect::<String>()
        .replace('\n', " ")
}

enum AttemptError {
    Retry(String),
    Fatal(String),
    NextKey(String),
}

async fn request_deepseek(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    body: Value,
    req_rel: &str,
    resp_rel: &str,
    cleanup: &mut TempCleanup,
) -> Result<Value, String> {
    let keys = cfg.deepseek_keys();
    if keys.is_empty() {
        return Err("图片搜索需要 DeepSeek 官方接口密钥：在 [oai.search.backends.deepseek] 配置 api_key，或接入 deepseek 供应商自动复用".into());
    }
    let base = cfg.deepseek_base();
    let url = format!("{}/v1/tools/search", base.trim_end_matches('/'));
    let timeout_ms = cfg.image_timeout_ms();
    let req_path = ctx.data_dir().join(req_rel);
    let resp_path = ctx.data_dir().join(resp_rel);
    cleanup.track(req_path.clone());
    cleanup.track(resp_path.clone());
    write_request_json(&req_path, &body)?;
    let mut last_error = String::new();
    for key in keys {
        for attempt in 1..=3u32 {
            let headers = json!({
                "Content-Type": "application/json",
                "Authorization": format!("Bearer {key}"),
            });
            let params = json!({
                "method": "POST",
                "url": url,
                "headers": headers,
                "body_file": req_rel,
                "response_file": resp_rel,
                "max_bytes": MAX_RESPONSE_BYTES,
                "timeout_ms": timeout_ms,
            });
            let _ = std::fs::remove_file(&resp_path);
            let outcome = match ctx
                .call_timeout("http_request", params, timeout_ms + 5_000)
                .await
            {
                Ok(resp) => {
                    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
                    let text = std::fs::read_to_string(&resp_path).unwrap_or_else(|_| {
                        resp.get("body")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    });
                    let _ = std::fs::remove_file(&resp_path);
                    if (200..300).contains(&status) {
                        match serde_json::from_str::<Value>(&text) {
                            Ok(value) => Ok(value),
                            Err(e) => Err(AttemptError::NextKey(format!(
                                "DeepSeek 图片搜索响应不是 JSON：{e}"
                            ))),
                        }
                    } else {
                        let msg = error_message_from_text(&text);
                        match status {
                            400 => {
                                if text.contains("Content Exists Risk") {
                                    Err(AttemptError::Fatal("图片或搜索词未通过内容审核（Content Exists Risk），换一张图或搜索词再试".into()))
                                } else {
                                    Err(AttemptError::Fatal(format!(
                                        "DeepSeek 图片搜索请求不合法（HTTP 400）：{msg}"
                                    )))
                                }
                            }
                            401 => Err(AttemptError::NextKey(
                                "DeepSeek 密钥无效（HTTP 401）".into(),
                            )),
                            402 => Err(AttemptError::NextKey(
                                "DeepSeek 账户余额不足（HTTP 402）".into(),
                            )),
                            413 => Err(AttemptError::Fatal(format!(
                                "查询图片或请求过大（HTTP 413）：{msg}"
                            ))),
                            408 | 429 | 500 | 502 | 503 | 504 => Err(AttemptError::Retry(format!(
                                "DeepSeek 图片搜索暂时不可用（HTTP {status}）：{msg}"
                            ))),
                            _ => Err(AttemptError::NextKey(format!(
                                "DeepSeek 图片搜索失败（HTTP {status}）：{msg}"
                            ))),
                        }
                    }
                }
                Err(error) => Err(AttemptError::Retry(format!("请求失败：{}", error.message))),
            };
            match outcome {
                Ok(value) => return Ok(value),
                Err(AttemptError::Fatal(message)) => return Err(message),
                Err(AttemptError::NextKey(message)) => {
                    last_error = message;
                    break;
                }
                Err(AttemptError::Retry(message)) => {
                    last_error = message;
                    if attempt < 3 {
                        tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt))).await;
                        continue;
                    }
                    break;
                }
            }
        }
    }
    Err(if last_error.is_empty() {
        "DeepSeek 图片搜索不可用".into()
    } else {
        last_error
    })
}

async fn fetch_attach_data_url(ctx: &PluginContext, url: &str) -> Result<String, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("结果图片链接不是 http(s)".into());
    }
    let bytes =
        crate::fetch::download_bytes(ctx, url, "isearch-img", MAX_ATTACH_IMAGE_BYTES, 15_000)
            .await?;
    let mut img = image::load_from_memory(&bytes).map_err(|e| format!("结果图片解码失败：{e}"))?;
    if img.width() > 1024 || img.height() > 1024 {
        img = img.thumbnail(1024, 1024);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    let (mime, ext_color) = match img.color() {
        image::ColorType::La8
        | image::ColorType::La16
        | image::ColorType::Rgba8
        | image::ColorType::Rgba16
        | image::ColorType::Rgba32F => ("image/png", "png"),
        _ => ("image/jpeg", "jpeg"),
    };
    if ext_color == "png" {
        use image::ImageEncoder as _;
        let rgba = img.to_rgba8();
        let mut encoder = image::codecs::png::PngEncoder::new(&mut out);
        encoder
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("结果图片转 PNG 失败：{e}"))?;
    } else {
        use image::ImageEncoder as _;
        let rgb = img.to_rgb8();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        encoder
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| format!("结果图片转 JPEG 失败：{e}"))?;
    }
    let encoded = out.into_inner();
    Ok(format!(
        "data:{};base64,{}",
        mime,
        base64::engine::general_purpose::STANDARD.encode(encoded)
    ))
}

fn parse_result_item(item: &Value, index: usize, need_content: bool) -> (Value, Option<String>) {
    let image = item.get("image").cloned().unwrap_or_else(|| json!({}));
    let pick = |key: &str| {
        image
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let origin_url = pick("originurl");
    let temp_image_url = pick("url");
    let thumbnail_url = pick("thumbnail_url");
    let image_alt = pick("image_alt").unwrap_or_default();
    let page_url = item
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let title = item
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let snippet = item
        .get("snippet")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let summary = item
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| snippet.clone());
    let site_name = item
        .get("site_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let site_icon = item
        .get("site_icon")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let date = item
        .get("date")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let authority = item.get("authority").cloned().unwrap_or(Value::Null);
    let rerank_score = item.get("rerank_score").cloned().unwrap_or(Value::Null);
    let best_url = temp_image_url
        .clone()
        .or_else(|| origin_url.clone())
        .or_else(|| thumbnail_url.clone())
        .unwrap_or_default();
    let attach_url = thumbnail_url
        .clone()
        .or_else(|| temp_image_url.clone())
        .or_else(|| origin_url.clone());
    let mut out = Map::new();
    out.insert("index".into(), json!(index));
    out.insert("title".into(), json!(clip_chars(&title, 160)));
    out.insert("page_url".into(), json!(page_url));
    out.insert("image_url".into(), json!(best_url));
    out.insert(
        "thumbnail_url".into(),
        json!(thumbnail_url.unwrap_or_default()),
    );
    out.insert("origin_url".into(), json!(origin_url.unwrap_or_default()));
    out.insert("image_alt".into(), json!(clip_chars(&image_alt, 160)));
    out.insert("site_name".into(), json!(site_name));
    if !site_icon.is_empty() {
        out.insert("site_icon".into(), json!(site_icon));
    }
    if !date.is_empty() {
        out.insert("date".into(), json!(date));
    }
    if !authority.is_null() {
        out.insert("authority".into(), authority);
    }
    if !rerank_score.is_null() {
        out.insert("rerank_score".into(), rerank_score);
    }
    out.insert("snippet".into(), json!(clip_chars(&snippet, 220)));
    out.insert("summary".into(), json!(clip_chars(&summary, 420)));
    if need_content {
        let mut content_text = String::new();
        let mut content_images: Vec<Value> = Vec::new();
        if let Some(blocks) = item.get("content").and_then(Value::as_array) {
            for block in blocks {
                match block.get("type").and_then(Value::as_str).unwrap_or("") {
                    "text" => {
                        if let Some(t) = block
                            .get("text")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            if !content_text.is_empty() {
                                content_text.push('\n');
                            }
                            content_text.push_str(t);
                        }
                    }
                    "image" => {
                        if content_images.len() < 8 {
                            let img_url = block
                                .get("img_url")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim();
                            let alt = block
                                .get("img_alt")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim();
                            if !img_url.is_empty() {
                                content_images
                                    .push(json!({"url": img_url, "alt": clip_chars(alt, 100)}));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if !content_text.is_empty() {
            out.insert("content_text".into(), json!(clip_chars(&content_text, 420)));
        }
        if !content_images.is_empty() {
            out.insert("content_images".into(), json!(content_images));
        }
    }
    (Value::Object(out), attach_url)
}

fn build_search_body(
    mode: &str,
    query: &str,
    count: usize,
    ori_question: &str,
    need_content: bool,
    image: Option<Value>,
) -> Result<Value, String> {
    let mut body = Map::new();
    if mode == "text" {
        let query = query.trim();
        if query.is_empty() {
            return Err("以文搜图需要 query 搜索词".into());
        }
        if query.chars().count() > 10_000 {
            return Err("query 超过 10000 字符上限".into());
        }
        body.insert("type".into(), json!("text_to_image"));
        body.insert("query".into(), json!(query));
    } else {
        let q = query.trim();
        if !q.is_empty() {
            if q.chars().count() > 10_000 {
                return Err("query 超过 10000 字符上限".into());
            }
            body.insert("query".into(), json!(q));
        }
        body.insert("type".into(), json!("image_to_image"));
        let image = image.ok_or("以图搜图需要 source 图片")?;
        body.insert("image".into(), image);
    }
    body.insert("count".into(), json!(count.clamp(1, 50)));
    body.insert("need_content".into(), json!(need_content));
    let ori = ori_question.trim();
    if !ori.is_empty() && ori.chars().count() <= 10_000 {
        body.insert("ori_question".into(), json!(ori));
    }
    Ok(Value::Object(body))
}

fn parse_attach_limit(args: &Value, cfg: &SearchConfig) -> usize {
    match args.get("attach") {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0).min(4) as usize,
        Some(Value::String(s)) => s
            .trim()
            .parse::<u64>()
            .map(|n| n.min(4) as usize)
            .unwrap_or(cfg.image_attach),
        Some(Value::Bool(b)) => {
            if *b {
                cfg.image_attach.min(4)
            } else {
                0
            }
        }
        _ => cfg.image_attach.min(4),
    }
}

fn parse_mode(args: &Value) -> Result<String, String> {
    let raw = args
        .get("mode")
        .or_else(|| args.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("text")
        .trim()
        .to_ascii_lowercase();
    let normalized = raw.replace('-', "_");
    match normalized.as_str() {
        "" | "text" | "text_to_image" | "t2i" | "search" | "以文搜图" => Ok("text".into()),
        "image" | "image_to_image" | "i2i" | "similar" | "reverse" | "以图搜图" => {
            Ok("image".into())
        }
        other => Err(format!(
            "不认识的 mode：{other}（支持 text 以文搜图 / image 以图搜图）"
        )),
    }
}

pub async fn run(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    session: &mut Session,
    args: &Value,
    ori_question: &str,
) -> Result<ImageSearchOutcome, String> {
    if !cfg.enabled {
        return Err("联网搜索已在配置中关闭".into());
    }
    if !cfg.image_enabled {
        return Err("图片搜索已在配置中关闭（search.image_enabled）".into());
    }
    let mode = parse_mode(args)?;
    let query = arg_str(args, "query");
    let count = args
        .get("count")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(cfg.results)
        .clamp(1, 20);
    let need_content = args
        .get("need_content")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let region = parse_region(args.get("region"))?;
    let mut cleanup = TempCleanup::new();
    let mut query_meta = Value::Null;
    let body = if mode == "text" {
        build_search_body("text", query, count, ori_question, need_content, None)?
    } else {
        let source = arg_str(args, "source");
        if source.is_empty() {
            return Err(
                "以图搜图需要 source：http(s) 图片链接、收件箱附件名或工作区相对路径".into(),
            );
        }
        let mut image_obj: Option<Value> = None;
        let mut meta = Map::new();
        if source.starts_with("http://") || source.starts_with("https://") {
            match crate::fetch::download_bytes(
                ctx,
                source,
                "isearch-q",
                MAX_INPUT_IMAGE_BYTES,
                30_000,
            )
            .await
            {
                Ok(bytes) => {
                    let prepared = prepare_query_image(bytes, region.as_ref())?;
                    meta.insert("source".into(), json!("url"));
                    meta.insert("width".into(), json!(prepared.width));
                    meta.insert("height".into(), json!(prepared.height));
                    meta.insert("encoding".into(), json!(prepared.encoding));
                    meta.insert("cropped".into(), json!(prepared.cropped));
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&prepared.bytes);
                    image_obj = Some(json!({ "base64": b64 }));
                }
                Err(download_error) => {
                    let usable_url = source.len() <= 8192
                        && region.as_ref().map(|r| r.is_full()).unwrap_or(true)
                        && url::Url::parse(source).ok().is_some_and(|u| {
                            matches!(u.scheme(), "http" | "https")
                                && u.host_str().is_some()
                                && u.username().is_empty()
                                && u.password().is_none()
                        });
                    if usable_url {
                        ctx.log("info", &format!("image_search 本地下图失败，改由 DeepSeek 直接抓取 URL：{download_error}"));
                        meta.insert("source".into(), json!("url_passthrough"));
                        image_obj = Some(json!({ "url": source }));
                    } else {
                        return Err(format!("下载查询图片失败：{download_error}"));
                    }
                }
            }
        } else {
            let bytes = local_image_bytes(ctx, source)?;
            let prepared = prepare_query_image(bytes, region.as_ref())?;
            meta.insert("source".into(), json!("local"));
            meta.insert("width".into(), json!(prepared.width));
            meta.insert("height".into(), json!(prepared.height));
            meta.insert("encoding".into(), json!(prepared.encoding));
            meta.insert("cropped".into(), json!(prepared.cropped));
            let b64 = base64::engine::general_purpose::STANDARD.encode(&prepared.bytes);
            image_obj = Some(json!({ "base64": b64 }));
        }
        query_meta = Value::Object(meta);
        build_search_body("image", query, count, ori_question, need_content, image_obj)?
    };
    session.take()?;
    let req_rel = crate::fetch::temp_rel("isearch-req", "json");
    let resp_rel = crate::fetch::temp_rel("isearch-resp", "json");
    let parsed = request_deepseek(ctx, cfg, body, &req_rel, &resp_rel, &mut cleanup).await?;
    let response_type = parsed
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or(if mode == "text" {
            "text_to_image"
        } else {
            "image_to_image"
        })
        .to_string();
    let results_arr = parsed
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total = results_arr.len().min(count);
    let attach_limit = parse_attach_limit(args, cfg);
    let mut images = Vec::new();
    let mut attach_urls: Vec<(usize, String)> = Vec::new();
    let mut parsed_results: Vec<Value> = Vec::new();
    for (i, item) in results_arr.iter().take(total).enumerate() {
        let (value, attach_url) = parse_result_item(item, i + 1, need_content);
        if let Some(url) = attach_url {
            if !attach_urls.iter().any(|(_, existing)| existing == &url) {
                attach_urls.push((i + 1, url));
            }
        }
        parsed_results.push(value);
    }
    if attach_limit > 0 && !ctx.is_cancelled() {
        for (_, url) in attach_urls.iter().take(attach_limit) {
            if images.len() >= 4 {
                break;
            }
            match fetch_attach_data_url(ctx, url).await {
                Ok(data_url) => images.push(data_url),
                Err(error) => ctx.log("info", &format!("image_search 结果图附加失败：{error}")),
            }
        }
    }
    let mut base = Map::new();
    base.insert("ok".into(), json!(true));
    base.insert("backend".into(), json!("deepseek"));
    base.insert("type".into(), json!(response_type));
    base.insert("count".into(), json!(total));
    base.insert("attached_images".into(), json!(images.len()));
    base.insert("hint".into(), json!("图片链接为 DeepSeek 临时直链（7 天内有效）；发送图片用 satori_action send parts（type=image, source=图片链接），看大图用 view_image。"));
    if !query_meta.is_null() {
        base.insert("query_image".into(), query_meta);
    }
    if total == 0 {
        base.insert("results".into(), json!([]));
        base.insert("returned".into(), json!(0));
        base.insert("note".into(), json!("没有找到匹配的图片，可换更简短或更具体的搜索词，或在以图搜图时换一张主体更清晰的图。"));
        let text = serde_json::to_string(&Value::Object(base))
            .unwrap_or_else(|_| "{\"ok\":true,\"count\":0,\"results\":[]}".into());
        return Ok(ImageSearchOutcome { text, images });
    }
    // 输出保持合法 JSON 且不超过 14000 字符；必要时只截断结果条数并告知模型。
    let mut picked: Vec<Value> = Vec::new();
    let mut truncated = false;
    for result in parsed_results {
        let mut candidate = picked.clone();
        candidate.push(result.clone());
        let mut probe = base.clone();
        probe.insert("results".into(), Value::Array(candidate.clone()));
        probe.insert("returned".into(), json!(candidate.len()));
        if serde_json::to_string(&Value::Object(probe))
            .map(|s| s.chars().count())
            .unwrap_or(usize::MAX)
            <= MAX_TOOL_OUTPUT_CHARS
        {
            picked = candidate;
        } else if picked.is_empty() {
            let mut shrunk = result;
            if let Some(obj) = shrunk.as_object_mut() {
                obj.insert(
                    "summary".into(),
                    json!(clip_chars(
                        obj.get("summary").and_then(Value::as_str).unwrap_or(""),
                        120
                    )),
                );
                obj.insert(
                    "snippet".into(),
                    json!(clip_chars(
                        obj.get("snippet").and_then(Value::as_str).unwrap_or(""),
                        80
                    )),
                );
                obj.remove("content_text");
                obj.remove("content_images");
            }
            picked.push(shrunk);
            truncated = total > 1;
            break;
        } else {
            truncated = true;
            break;
        }
    }
    base.insert("results".into(), Value::Array(picked.clone()));
    base.insert("returned".into(), json!(picked.len()));
    if truncated {
        base.insert("truncated".into(), json!(true));
    }
    let text = serde_json::to_string(&Value::Object(base))
        .map_err(|e| format!("序列化图片搜索结果失败：{e}"))?;
    Ok(ImageSearchOutcome { text, images })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb([30, 120, 200]));
        let mut out = std::io::Cursor::new(Vec::new());
        use image::ImageEncoder as _;
        let enc = image::codecs::png::PngEncoder::new(&mut out);
        enc.write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn region_parse_validates_bounds_and_orders() {
        assert!(parse_region(None).unwrap().is_none());
        assert!(parse_region(Some(&json!({}))).unwrap().is_some());
        let r = parse_region(Some(
            &json!({"x_min": 0.25, "y_min": 0.2, "x_max": 0.75, "y_max": 0.8}),
        ))
        .unwrap()
        .unwrap();
        assert!((r.x_min - 0.25).abs() < 1e-9 && (r.y_max - 0.8).abs() < 1e-9);
        assert!(parse_region(Some(&json!({"x_min": 0.8, "x_max": 0.2}))).is_err());
        assert!(parse_region(Some(&json!({"x_min": -0.1}))).is_err());
        assert!(parse_region(Some(&json!({"x_max": 1.5}))).is_err());
        assert!(parse_region(Some(&json!("bad"))).is_err());
    }

    #[test]
    fn prepare_image_respects_crop_and_limits() {
        let png = solid_png(120, 80);
        let original = prepare_query_image(png.clone(), None).unwrap();
        assert_eq!(
            (original.width, original.height, original.encoding.as_str()),
            (120, 80, "original")
        );
        assert!(original.bytes.starts_with(b"\x89PNG"));
        let region = parse_region(Some(&json!({"x_min": 0.5, "x_max": 1.0}))).unwrap();
        let cropped = prepare_query_image(png, region.as_ref()).unwrap();
        assert_eq!(
            (
                cropped.width,
                cropped.height,
                cropped.encoding.as_str(),
                cropped.cropped
            ),
            (60, 80, "jpeg", true)
        );
        assert!(cropped.bytes.starts_with(&[0xff, 0xd8]));
        let tiny = solid_png(8, 8);
        assert!(prepare_query_image(tiny, None).is_err());
        let too_small_crop = solid_png(20, 20);
        let reg = parse_region(Some(&json!({"x_min": 0.95, "x_max": 1.0}))).unwrap();
        assert!(prepare_query_image(too_small_crop, reg.as_ref()).is_err());
    }

    #[test]
    fn search_bodies_follow_api_schema() {
        let text = build_search_body("text", "日落 海报", 5, "找一张日落", true, None).unwrap();
        assert_eq!(text["type"], "text_to_image");
        assert_eq!(text["query"], "日落 海报");
        assert_eq!(text["count"], 5);
        assert_eq!(text["need_content"], true);
        assert_eq!(text["ori_question"], "找一张日落");
        assert!(text.get("image").is_none());
        let image =
            build_search_body("image", "", 8, "", false, Some(json!({"base64": "AAAA"}))).unwrap();
        assert_eq!(image["type"], "image_to_image");
        assert_eq!(image["image"]["base64"], "AAAA");
        assert!(image.get("query").is_none());
        assert_eq!(image["need_content"], false);
        assert!(build_search_body("text", "   ", 5, "", false, None).is_err());
        assert!(build_search_body("image", "辅助", 5, "", false, None).is_err());
    }
}
