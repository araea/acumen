//! Qwen Image 参考图管线（`acumen-image-ref/v1`）：
//! 把任意来源（收件箱文件名、本机路径、`internal:`、`data:`、`base64://`、公网 URL）
//! 统一拉取、修正 EXIF 方向、处理超宽/超长比例、缩放到官方推荐尺寸，并按总请求预算
//! 自适应编码为 `data:image/...;base64,...`，保证每一张参考图都满足 Qwen 官方约束：
//! 宽高 1..8000、长宽比 ≤ 10:1、单图 ≤ 10 MiB、总请求体 ≤ 宿主 48 MiB 通道上限。
//!
//! 关键设计：
//! - 所有公网 URL（包括 QQ 头像）都在本机下载后转 Base64，不把可达性交给上游服务；
//! - 文本类 PNG 保留无损（≤ 预算且 ≤ 3MP），照片/大图走自适应 JPEG（质量/尺寸逐级回退）；
//! - 结果按（源字节哈希 + 编码参数）做进程内 LRU 缓存，多提示词并行、重试与二次编辑零重编码；
//! - 所有 CPU 密集工作经 `spawn_blocking` 执行，不阻塞插件运行时。
use acumen_sdk::PluginContext;
use base64::Engine as _;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder as _, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Qwen Image 3.5 官方单次最多 10 张参考图。
pub const MAX_REFS: usize = 10;
/// 官方单张输入图片文件大小上限。
pub const API_MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// 官方允许的输入最大边长（超出返回 400）。
pub const API_MAX_SIDE: u32 = 8000;
/// 官方输入长宽比上限（长边/短边 ≤ 10）。
pub const API_MAX_ASPECT: u64 = 10;
/// 官方推荐的最优输入边长区间上限。
pub const RECOMMENDED_MAX_SIDE: u32 = 2048;
/// 我们主动预留的参考图总 data URL 预算（宿主 body_file 上限 48 MiB，留出 JSON 与提示词余量）。
pub const TOTAL_DATA_URL_BUDGET: usize = 30 * 1024 * 1024;
/// 本地来源（路径/URL）最大读取字节；入库的聊天附件仍由 attachments 限制在 10 MiB。
pub const MAX_SOURCE_BYTES: usize = 24 * 1024 * 1024;
/// 单次解码最大像素分配，防止压缩炸弹。
const MAX_DECODE_ALLOC: u64 = 192 * 1024 * 1024;
const MAX_DECODE_SIDE: u32 = 12_000;
const CACHE_MAX_ENTRIES: usize = 16;
const CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefOrigin {
    Explicit,
    PayloadImage,
    PayloadAvatar,
}

#[derive(Debug, Clone)]
pub struct RefInput {
    /// 原始来源字符串（收件箱名、路径、URL、internal:、data: 等）。
    pub source: String,
    /// 给模型看的顺序标签（如“引用图片”“@是傻瓜喔 的头像”），不包含内部路径或长 URL。
    pub label: String,
    pub origin: RefOrigin,
}

#[derive(Debug, Clone)]
pub struct ResolvedRef {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
    pub mime: &'static str,
    /// data URL 对应的原始编码字节数（已 ≤ 10 MiB）。
    pub bytes: usize,
    pub label: String,
    #[allow(dead_code)]
    pub origin: RefOrigin,
    pub source_digest: String,
}

#[derive(Debug, Clone)]
pub struct SkippedRef {
    pub label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub struct RefResolution {
    pub refs: Vec<ResolvedRef>,
    pub skipped: Vec<SkippedRef>,
}

#[derive(Debug, Clone, Copy)]
pub struct NormalizeConfig {
    pub max_side: u32,
    /// 单张参考图编码后的原始字节预算（不含 Base64 膨胀）。
    pub budget_bytes: usize,
    /// consistent_edit 等场景强制 RGB，丢弃透明通道。
    pub force_rgb: bool,
}

impl NormalizeConfig {
    pub fn for_ref_count(count: usize, max_side: u32, force_rgb: bool) -> Self {
        let count = count.max(1);
        // base64 约为原始字节的 4/3；总预算按张数均分后留 25% 安全边际。
        let per = (TOTAL_DATA_URL_BUDGET * 3 / 4 / count).clamp(1024 * 1024, 6 * 1024 * 1024);
        Self {
            max_side: max_side.clamp(256, RECOMMENDED_MAX_SIDE),
            budget_bytes: per.min(API_MAX_IMAGE_BYTES),
            force_rgb,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Normalized {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
}

/// 官方输入约束校验（单测与最终编码后兜底共用）。
pub fn validate_qwen_input(bytes_len: usize, width: u32, height: u32) -> Result<(), String> {
    if bytes_len == 0 || bytes_len > API_MAX_IMAGE_BYTES {
        return Err(format!(
            "图片大小 {} 字节超出 Qwen 10 MiB 上限",
            bytes_len
        ));
    }
    if width == 0 || height == 0 || width > API_MAX_SIDE || height > API_MAX_SIDE {
        return Err(format!("图片尺寸 {width}x{height} 超出 Qwen 1..8000 像素范围"));
    }
    let (long, short) = (width.max(height) as u64, width.min(height) as u64);
    if long > short.saturating_mul(API_MAX_ASPECT) {
        return Err(format!("图片长宽比超过 Qwen 10:1 上限（{width}x{height}）"));
    }
    Ok(())
}

fn checked_reader(bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>, String> {
    if bytes.is_empty() {
        return Err("图片为空".into());
    }
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(format!(
            "图片超过 {} MiB 上限",
            MAX_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("图片格式识别失败：{e}"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    Ok(reader)
}

fn format_mime(format: Option<ImageFormat>) -> Option<&'static str> {
    match format? {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

struct Probe {
    format: Option<ImageFormat>,
    width: u32,
    height: u32,
    orientation: Orientation,
    has_alpha: bool,
}

fn probe_image(bytes: &[u8]) -> Result<Probe, String> {
    let reader = checked_reader(bytes)?;
    let format = reader.format();
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("图片解码失败（格式不支持或文件损坏）：{e}"))?;
    let dimensions = decoder.dimensions();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let has_alpha = decoder.color_type().has_alpha();
    Ok(Probe {
        format,
        width: dimensions.0,
        height: dimensions.1,
        orientation,
        has_alpha,
    })
}

fn decode_image(bytes: &[u8]) -> Result<(DynamicImage, Option<ImageFormat>), String> {
    let reader = checked_reader(bytes)?;
    let format = reader.format();
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("图片解码失败（格式不支持或文件损坏）：{e}"))?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("图片解码失败（尺寸过大或文件损坏）：{e}"))?;
    image.apply_orientation(orientation);
    Ok((image, format))
}

fn has_real_transparency(image: &DynamicImage) -> bool {
    if !image.color().has_alpha() {
        return false;
    }
    image.to_rgba8().pixels().any(|p| p[3] < 255)
}

fn pad_to_max_aspect(mut image: DynamicImage, max_ratio: u64) -> DynamicImage {
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        return image;
    }
    let (long, short) = (w.max(h), w.min(h));
    if u64::from(long) <= u64::from(short) * max_ratio {
        return image;
    }
    let new_short = long.div_ceil(max_ratio as u32).max(1);
    let (nw, nh, ox, oy) = if w >= h {
        (w, new_short, 0i64, ((new_short - h) / 2) as i64)
    } else {
        (new_short, h, ((new_short - w) / 2) as i64, 0i64)
    };
    if image.color().has_alpha() {
        let Some(src) = image.as_rgba8() else {
            return image;
        };
        let mut canvas =
            image::RgbaImage::from_pixel(nw, nh, image::Rgba([255, 255, 255, 255]));
        image::imageops::replace(&mut canvas, src, ox, oy);
        image = DynamicImage::ImageRgba8(canvas);
    } else {
        let Some(src) = image.as_rgb8() else {
            return image;
        };
        let mut canvas = image::RgbImage::from_pixel(nw, nh, image::Rgb([255, 255, 255]));
        image::imageops::replace(&mut canvas, src, ox, oy);
        image = DynamicImage::ImageRgb8(canvas);
    }
    image
}

fn encode_png(image: &DynamicImage) -> Result<Vec<u8>, String> {
    use image::ImageEncoder as _;
    let mut out = Cursor::new(Vec::new());
    if image.color().has_alpha() {
        let rgba = image.to_rgba8();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("图片转 PNG 失败：{e}"))?;
    } else {
        let rgb = image.to_rgb8();
        image::codecs::png::PngEncoder::new(&mut out)
            .write_image(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| format!("图片转 PNG 失败：{e}"))?;
    }
    Ok(out.into_inner())
}

fn encode_jpeg(image: &DynamicImage, quality: u8) -> Result<Vec<u8>, String> {
    let rgb = image.to_rgb8();
    let mut out = Cursor::new(Vec::new());
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .encode_image(&rgb)
        .map_err(|e| format!("图片转 JPEG 失败：{e}"))?;
    Ok(out.into_inner())
}

/// 纯 CPU 归一化：解码 → EXIF 方向 → 透明判定 → 极端长宽比补边 → 缩放到 ≤ max_side →
/// 预算内自适应编码（PNG 无损优先 / JPEG 质量与尺寸逐级回退）→ 官方约束终检。
pub fn normalize_image(input: &[u8], cfg: &NormalizeConfig) -> Result<Normalized, String> {
    let budget = cfg
        .budget_bytes
        .clamp(256 * 1024, API_MAX_IMAGE_BYTES)
        .min(API_MAX_IMAGE_BYTES);
    // 快速通道：已完全满足官方约束且无需旋转/缩放/补边/去透明通道的图片直接原样透传，
    // 零像素解码与重编码（常见收件箱附件与截图命中）。
    let probe = probe_image(input)?;
    let passthrough_mime = format_mime(probe.format);
    if let Some(mime) = passthrough_mime
        && probe.orientation == Orientation::NoTransforms
        && probe.width >= 1
        && probe.height >= 1
        && probe.width <= cfg.max_side
        && probe.height <= cfg.max_side
        && u64::from(probe.width.max(probe.height))
            <= u64::from(probe.width.min(probe.height)) * API_MAX_ASPECT
        && input.len() <= budget
        && input.len() <= API_MAX_IMAGE_BYTES
        && (!cfg.force_rgb || !probe.has_alpha)
    {
        validate_qwen_input(input.len(), probe.width, probe.height)?;
        return Ok(Normalized {
            bytes: input.to_vec(),
            mime,
            width: probe.width,
            height: probe.height,
        });
    }
    let (image, source_format) = decode_image(input)?;
    let transparent = has_real_transparency(&image);
    let preserve_alpha = transparent && !cfg.force_rgb;
    let mut image = if preserve_alpha {
        DynamicImage::ImageRgba8(image.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(image.to_rgb8())
    };
    image = pad_to_max_aspect(image, API_MAX_ASPECT);
    if image.width().max(image.height()) > cfg.max_side {
        image = image.thumbnail(cfg.max_side, cfg.max_side);
    }
    // 缩小后极端长宽比仍可能因取整越界，再兜底一次（同时保证不放大）。
    image = pad_to_max_aspect(image, API_MAX_ASPECT);
    if image.width().max(image.height()) > cfg.max_side {
        image = image.thumbnail(cfg.max_side, cfg.max_side);
    }
    if preserve_alpha {
        let mut current = image;
        for side in [cfg.max_side, 1536, 1280, 1024, 768, 512] {
            if current.width().max(current.height()) > side {
                current = current.thumbnail(side, side);
            }
            let bytes = encode_png(&current)?;
            if bytes.len() <= budget || side == 512 {
                validate_qwen_input(bytes.len(), current.width(), current.height())?;
                return Ok(Normalized {
                    bytes,
                    mime: "image/png",
                    width: current.width(),
                    height: current.height(),
                });
            }
        }
        unreachable!("alpha loop always returns");
    }

    // 文本/图形类 PNG 优先无损（避免二次压缩糊字）；照片与超大 PNG 走自适应 JPEG。
    let source_is_lossless = matches!(
        source_format,
        Some(ImageFormat::Png) | Some(ImageFormat::Gif) | Some(ImageFormat::WebP)
    );
    let pixels = u64::from(image.width()) * u64::from(image.height());
    if source_is_lossless && pixels <= 3_000_000 && input.len() <= budget / 2 {
        let bytes = encode_png(&image)?;
        if bytes.len() <= budget {
            validate_qwen_input(bytes.len(), image.width(), image.height())?;
            return Ok(Normalized {
                bytes,
                mime: "image/png",
                width: image.width(),
                height: image.height(),
            });
        }
    }

    let mut current = image;
    let sides = [cfg.max_side, 1600, 1280, 1024, 768, 512];
    let mut last_len = 0usize;
    for (side_idx, &side) in sides.iter().enumerate() {
        if current.width().max(current.height()) > side {
            current = current.thumbnail(side, side);
        }
        // 质量自适应：先按高质量编码一次，再按体积比估算下一档质量（JPEG 体积约为质量的幂函数），
        // 通常 1~2 次编码即可落入预算，避免逐档枚举的重复编码开销。
        let mut quality: u8 = if side_idx == 0 { 90 } else { 82 };
        for _ in 0..3 {
            let bytes = encode_jpeg(&current, quality)?;
            last_len = bytes.len();
            if bytes.len() <= budget {
                validate_qwen_input(bytes.len(), current.width(), current.height())?;
                return Ok(Normalized {
                    bytes,
                    mime: "image/jpeg",
                    width: current.width(),
                    height: current.height(),
                });
            }
            if quality <= 40 {
                break;
            }
            let ratio = budget as f64 / bytes.len().max(1) as f64;
            let estimate = (f64::from(quality) * ratio.powf(0.55)).floor() as u8;
            quality = estimate
                .clamp(40, quality.saturating_sub(4))
                .min(quality.saturating_sub(2))
                .max(40);
        }
        if side_idx == sides.len() - 1 {
            return Err(format!(
                "图片压缩后仍超过大小预算（{last_len} 字节）"
            ));
        }
    }
    Err(format!("图片压缩后仍超过大小预算（{last_len} 字节）"))
}

// ---------------------------------------------------------------------------
// 进程内 LRU 缓存：多提示词并行、工具重试、重复引用同一张图时避免重复解码编码。
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct CacheEntry {
    data_url: String,
    bytes: usize,
    width: u32,
    height: u32,
    mime: &'static str,
}

#[derive(Default)]
struct RefCache {
    entries: VecDeque<(String, CacheEntry)>,
    total: usize,
}

fn cache() -> &'static Mutex<RefCache> {
    static CACHE: OnceLock<Mutex<RefCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(RefCache::default()))
}

fn cache_get(key: &str) -> Option<CacheEntry> {
    let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
    let pos = guard.entries.iter().position(|(k, _)| k == key)?;
    let entry = guard.entries.remove(pos)?;
    let value = entry.1.clone();
    guard.entries.push_front(entry);
    Some(value)
}

fn cache_put(key: String, entry: CacheEntry) {
    let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pos) = guard.entries.iter().position(|(k, _)| *k == key) {
        if let Some((_, old)) = guard.entries.remove(pos) {
            guard.total = guard.total.saturating_sub(old.data_url.len());
        }
    }
    guard.total = guard.total.saturating_add(entry.data_url.len());
    guard.entries.push_front((key, entry));
    while guard.entries.len() > CACHE_MAX_ENTRIES || guard.total > CACHE_MAX_BYTES {
        let Some((_, old)) = guard.entries.pop_back() else {
            break;
        };
        guard.total = guard.total.saturating_sub(old.data_url.len());
    }
}

#[cfg(test)]
pub fn clear_cache() {
    let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
    guard.entries.clear();
    guard.total = 0;
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn data_url_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/png" => "image/png",
        "image/jpeg" => "image/jpeg",
        _ => "image/jpeg",
    }
}

/// 对源字节做归一化并生成 data URL（带 LRU 缓存）。
pub fn encode_normalized_data_url(
    source_digest: &str,
    bytes: &[u8],
    cfg: NormalizeConfig,
) -> Result<(CacheEntry, bool), String> {
    let key = format!(
        "{source_digest}:{}:{}:{}",
        cfg.max_side, cfg.budget_bytes, cfg.force_rgb
    );
    if let Some(hit) = cache_get(&key) {
        return Ok((hit, true));
    }
    let normalized = normalize_image(bytes, &cfg)?;
    let data_url = format!(
        "data:{};base64,{}",
        data_url_for_mime(normalized.mime),
        base64::engine::general_purpose::STANDARD.encode(&normalized.bytes)
    );
    let entry = CacheEntry {
        data_url,
        bytes: normalized.bytes.len(),
        width: normalized.width,
        height: normalized.height,
        mime: normalized.mime,
    };
    cache_put(key, entry.clone());
    Ok((entry, false))
}

// ---------------------------------------------------------------------------
// 来源读取
// ---------------------------------------------------------------------------

fn parse_data_uri(source: &str) -> Result<Vec<u8>, String> {
    let rest = source
        .strip_prefix("data:")
        .ok_or_else(|| "不是 data URI".to_string())?;
    let (header, payload) = rest
        .split_once(',')
        .ok_or_else(|| "data URI 格式不完整".to_string())?;
    if !header.to_ascii_lowercase().contains(";base64") {
        return Err("data URI 不是 base64 编码".into());
    }
    if payload.len() > MAX_SOURCE_BYTES * 2 {
        return Err("data URI 超过大小上限".into());
    }
    base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|_| "data URI 的 base64 数据无效".to_string())
}

fn read_local_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|_| "图片文件不存在".to_string())?;
    if !meta.is_file() {
        return Err("不是普通文件".into());
    }
    if meta.len() == 0 {
        return Err("图片为空".into());
    }
    if meta.len() > MAX_SOURCE_BYTES as u64 {
        return Err(format!(
            "图片超过 {} MiB 上限",
            MAX_SOURCE_BYTES / (1024 * 1024)
        ));
    }
    std::fs::read(path).map_err(|e| format!("读取图片失败：{e}"))
}

async fn load_source_bytes(ctx: &PluginContext, source: &str) -> Result<Vec<u8>, String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("参考图来源为空".into());
    }
    if source.starts_with("data:") {
        return parse_data_uri(source);
    }
    if let Some(rest) = source.strip_prefix("base64://") {
        if rest.len() > MAX_SOURCE_BYTES * 2 {
            return Err("base64 图片超过大小上限".into());
        }
        return base64::engine::general_purpose::STANDARD
            .decode(rest.trim())
            .map_err(|_| "base64 图片数据无效".to_string());
    }
    if source.starts_with("internal:") {
        return crate::fetch::fetch_media_bytes(ctx, source, "imgref", MAX_SOURCE_BYTES).await;
    }
    if source.starts_with("http://") || source.starts_with("https://") {
        let rel = crate::fetch::temp_rel("imgref-dl", "bin");
        let path = ctx.data_dir().join(&rel);
        let headers = serde_json::json!({
            "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36",
            "Accept": "image/*,*/*;q=0.8",
        });
        let downloaded = ctx
            .http_download(source, &rel, headers, MAX_SOURCE_BYTES)
            .await;
        let first_err = match downloaded {
            Ok(v) if v.get("saved").and_then(serde_json::Value::as_bool) == Some(true) => {
                let data = std::fs::read(&path).map_err(|e| format!("读取下载图片失败：{e}"));
                let _ = std::fs::remove_file(&path);
                return data.and_then(|bytes| {
                    if bytes.is_empty() {
                        Err("下载到的图片为空".into())
                    } else {
                        Ok(bytes)
                    }
                });
            }
            Ok(v) => {
                let status = v.get("status").and_then(serde_json::Value::as_u64).unwrap_or(0);
                if status == 413 {
                    "图片超过大小上限".to_string()
                } else if status == 0 {
                    "下载失败".to_string()
                } else {
                    format!("下载失败（HTTP {status}）")
                }
            }
            Err(e) => format!("下载失败（{}）", e.message),
        };
        let _ = std::fs::remove_file(&path);
        // 回退到宿主 fetch_media（流式校验与媒体语义更完整）。
        match crate::fetch::fetch_media_bytes(ctx, source, "imgref", MAX_SOURCE_BYTES).await {
            Ok(bytes) => Ok(bytes),
            Err(e) => Err(format!("{first_err}；{}", e.replace("拉取媒体失败：", ""))),
        }
    } else {
        let inbox_name = source.strip_prefix("inbox/").unwrap_or(source);
        if let Some(path) = crate::attachments::inbox_path(ctx, inbox_name) {
            return read_local_file(&path);
        }
        let path = crate::local::workspace_path(ctx, source)?;
        read_local_file(&path)
    }
}

fn fallback_label(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return "网络图片".into();
    }
    if trimmed.starts_with("internal:") || trimmed.starts_with("data:") || trimmed.starts_with("base64:") {
        return "聊天图片".into();
    }
    let name = trimmed
        .trim_start_matches("inbox/")
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim();
    if name.is_empty() {
        "图片".into()
    } else {
        name.to_string()
    }
}

fn canonical_source_key(source: &str) -> String {
    let s = source.trim();
    if s.starts_with("http://") || s.starts_with("https://") || s.starts_with("data:") {
        return s.to_string();
    }
    s.strip_prefix("inbox/").unwrap_or(s).to_string()
}

/// 解析并归一化全部参考图（保持输入顺序，去除重复内容）。
/// 当输入非空且没有任何一张可用时返回 Err（包含失败原因），否则返回成功清单与跳过清单。
pub async fn resolve_refs(
    ctx: &PluginContext,
    inputs: &[RefInput],
    max_side: u32,
    force_rgb: bool,
) -> Result<RefResolution, String> {
    let inputs: Vec<&RefInput> = inputs.iter().take(MAX_REFS).collect();
    let cfg = NormalizeConfig::for_ref_count(inputs.len(), max_side, force_rgb);
    let mut out = RefResolution::default();
    let mut seen_sources: Vec<String> = Vec::new();
    let mut seen_digests: Vec<String> = Vec::new();
    for input in &inputs {
        let key = canonical_source_key(&input.source);
        if key.is_empty() {
            continue;
        }
        if seen_sources.iter().any(|k| k == &key) {
            continue;
        }
        seen_sources.push(key);
        let label = if input.label.trim().is_empty() {
            fallback_label(&input.source)
        } else {
            input.label.trim().to_string()
        };
        let started = Instant::now();
        let bytes = match load_source_bytes(ctx, &input.source).await {
            Ok(bytes) => bytes,
            Err(error) => {
                out.skipped.push(SkippedRef {
                    label,
                    reason: error,
                });
                continue;
            }
        };
        let source_digest = sha256_hex(&bytes);
        if seen_digests.iter().any(|d| d == &source_digest) {
            continue;
        }
        seen_digests.push(source_digest.clone());
        let digest_for_thread = source_digest.clone();
        let normalized = tokio::task::spawn_blocking(move || {
            encode_normalized_data_url(&digest_for_thread, &bytes, cfg)
        })
        .await
        .map_err(|e| format!("参考图处理线程失败：{e}"))?;
        match normalized {
            Ok((entry, cache_hit)) => {
                ctx.log(
                    "info",
                    &format!(
                        "image ref normalized label={} {}x{} {} bytes={} cache_hit={} elapsed_ms={}",
                        label,
                        entry.width,
                        entry.height,
                        entry.mime,
                        entry.bytes,
                        cache_hit,
                        started.elapsed().as_millis()
                    ),
                );
                out.refs.push(ResolvedRef {
                    data_url: entry.data_url,
                    width: entry.width,
                    height: entry.height,
                    mime: entry.mime,
                    bytes: entry.bytes,
                    label,
                    origin: input.origin,
                    source_digest,
                });
            }
            Err(error) => out.skipped.push(SkippedRef {
                label,
                reason: error,
            }),
        }
    }
    if !inputs.is_empty() && out.refs.is_empty() {
        let detail = out
            .skipped
            .iter()
            .map(|s| format!("{}：{}", s.label, s.reason))
            .collect::<Vec<_>>()
            .join("；");
        return Err(format!("参考图全部读取失败（{detail}）"));
    }
    Ok(out)
}

/// 从 job/service payload 汇总自动参考图（顺序：图片附件 → 被 @ 用户头像），
/// 同时保留可读标签，供提示词与工具结果说明“图1/图2”的引用顺序。
pub fn payload_refs(payload: &serde_json::Value) -> Vec<RefInput> {
    let mut out = Vec::new();
    let images: Vec<String> = payload
        .get("images")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let labels: Vec<String> = payload
        .get("image_labels")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(|s| s.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    for (i, source) in images.into_iter().enumerate() {
        let label = labels
            .get(i)
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| "图片附件".into());
        out.push(RefInput {
            source,
            label,
            origin: RefOrigin::PayloadImage,
        });
    }
    let avatars: Vec<String> = payload
        .get("image_refs")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let names: Vec<String> = payload
        .get("image_ref_names")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(|s| s.trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    for (i, source) in avatars.into_iter().enumerate() {
        let name = names
            .get(i)
            .map(|s| s.trim().trim_start_matches('@').to_string())
            .filter(|s| !s.is_empty());
        let label = match name {
            Some(name) => format!("@{name} 的头像"),
            None => "被 @ 用户头像".to_string(),
        };
        out.push(RefInput {
            source,
            label,
            origin: RefOrigin::PayloadAvatar,
        });
    }
    out
}

pub fn payload_attachment_issues(payload: &serde_json::Value) -> Vec<String> {
    payload
        .get("attachment_issues")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(w: u32, h: u32, rgba: bool, noise: bool) -> Vec<u8> {
        use image::ImageEncoder as _;
        let mut out = Cursor::new(Vec::new());
        if rgba {
            let mut img = image::RgbaImage::new(w, h);
            for (i, p) in img.pixels_mut().enumerate() {
                let v = if noise { ((i * 2654435761usize) >> 16) as u8 } else { 128 };
                let a = if i % 7 == 0 { 0 } else { 255 };
                *p = image::Rgba([v, v.wrapping_add(40), v.wrapping_add(80), a]);
            }
            image::codecs::png::PngEncoder::new(&mut out)
                .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8)
                .unwrap();
        } else {
            let mut img = image::RgbImage::new(w, h);
            for (i, p) in img.pixels_mut().enumerate() {
                let v = if noise { ((i * 2654435761usize) >> 16) as u8 } else { 128 };
                *p = image::Rgb([v, v.wrapping_add(40), v.wrapping_add(80)]);
            }
            image::codecs::png::PngEncoder::new(&mut out)
                .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8)
                .unwrap();
        }
        out.into_inner()
    }

    fn jpeg_bytes(w: u32, h: u32, quality: u8) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([
                ((x * 7 + y * 3) % 256) as u8,
                ((x * 5 + y * 11) % 256) as u8,
                ((x + y * 13) % 256) as u8,
            ])
        });
        let mut out = Cursor::new(Vec::new());
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(&img)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn extremes_are_padded_and_resized_within_official_limits() {
        clear_cache();
        // 极长截图 200x3000（15:1 > 10:1）→ 补边后满足 ≤10:1，且 ≤2048。
        let wide = png_bytes(200, 3000, false, false);
        let cfg = NormalizeConfig::for_ref_count(1, 2048, false);
        let out = normalize_image(&wide, &cfg).unwrap();
        assert!(out.width.max(out.height) <= 2048, "{}x{}", out.width, out.height);
        let (long, short) = (out.width.max(out.height), out.width.min(out.height));
        assert!(u64::from(long) <= u64::from(short) * 10, "{}x{}", out.width, out.height);
        validate_qwen_input(out.bytes.len(), out.width, out.height).unwrap();

        // 超大尺寸 3000x1000 → 缩到最长边 2048。
        let big = jpeg_bytes(3000, 1000, 90);
        let out = normalize_image(&big, &cfg).unwrap();
        assert_eq!(out.width.max(out.height), 2048, "{}x{}", out.width, out.height);
        validate_qwen_input(out.bytes.len(), out.width, out.height).unwrap();
    }

    #[test]
    fn transparency_is_preserved_but_consistent_edit_forces_rgb() {
        clear_cache();
        let transparent = png_bytes(64, 64, true, false);
        let cfg = NormalizeConfig::for_ref_count(1, 2048, false);
        let out = normalize_image(&transparent, &cfg).unwrap();
        assert_eq!(out.mime, "image/png");
        assert!(out.bytes.starts_with(b"\x89PNG"));
        // 解码后仍有透明像素。
        let decoded = image::load_from_memory(&out.bytes).unwrap();
        assert!(decoded.color().has_alpha());
        assert!(decoded.to_rgba8().pixels().any(|p| p[3] < 255));

        let cfg_rgb = NormalizeConfig::for_ref_count(1, 2048, true);
        let out_rgb = normalize_image(&transparent, &cfg_rgb).unwrap();
        let decoded_rgb = image::load_from_memory(&out_rgb.bytes).unwrap();
        assert!(!decoded_rgb.color().has_alpha());
    }

    #[test]
    fn noisy_photo_png_is_recompressed_to_jpeg_within_budget() {
        clear_cache();
        // 4:3 的 1800x1350（>3MP）噪声照片：PNG 体积大，应走自适应 JPEG。
        let noisy = png_bytes(1800, 1350, false, true);
        assert!(noisy.len() > 1_500_000, "noisy png {} bytes", noisy.len());
        let cfg = NormalizeConfig::for_ref_count(1, 2048, false);
        let out = normalize_image(&noisy, &cfg).unwrap();
        assert_eq!(out.mime, "image/jpeg");
        assert!(out.bytes.len() <= cfg.budget_bytes, "{} > {}", out.bytes.len(), cfg.budget_bytes);
        assert!(out.bytes.len() < noisy.len());
        validate_qwen_input(out.bytes.len(), out.width, out.height).unwrap();
    }

    #[test]
    fn corrupt_and_oversized_inputs_get_clear_errors() {
        clear_cache();
        let cfg = NormalizeConfig::for_ref_count(1, 2048, false);
        let err = normalize_image(b"not an image", &cfg).unwrap_err();
        assert!(err.contains("格式") || err.contains("解码"), "{err}");
        let huge = vec![0u8; MAX_SOURCE_BYTES + 1];
        let err = normalize_image(&huge, &cfg).unwrap_err();
        assert!(err.contains("上限"), "{err}");
    }

    #[test]
    fn data_uri_and_cache_roundtrip() {
        clear_cache();
        let img = png_bytes(320, 240, false, false);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&img);
        let uri = format!("data:image/png;base64,{encoded}");
        assert_eq!(parse_data_uri(&uri).unwrap(), img);
        let digest = sha256_hex(&img);
        let cfg = NormalizeConfig::for_ref_count(2, 1536, false);
        let (first, hit1) = encode_normalized_data_url(&digest, &img, cfg).unwrap();
        assert!(!hit1);
        assert!(first.data_url.starts_with("data:image/"));
        let (second, hit2) = encode_normalized_data_url(&digest, &img, cfg).unwrap();
        assert!(hit2);
        assert_eq!(first.data_url, second.data_url);
        assert_eq!(first.width, 320);
    }

    #[test]
    fn per_ref_budget_stays_under_host_body_limit_for_ten_refs() {
        let cfg = NormalizeConfig::for_ref_count(10, 2048, false);
        // 10 张最坏情况：raw * 10 * 4/3 必须低于 40 MiB（宿主 48 MiB 通道上限之内）。
        assert!(cfg.budget_bytes * 10 * 4 / 3 < 40 * 1024 * 1024);
        assert!(cfg.budget_bytes >= 1024 * 1024);
    }

    /// 方案 A/B/C 对比与缓存命中基准：
    /// `cargo test --release-fast --locked --offline -p acumen-oai bench_image_ref -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_image_ref_pipeline() {
        clear_cache();
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("jpeg_950x1920_ref", jpeg_bytes(950, 1920, 88)),
            ("png_1024x2048_output", png_bytes(1024, 2048, false, true)),
            ("png_2048x2048_photo", png_bytes(2048, 2048, false, true)),
        ];
        let cfg = NormalizeConfig::for_ref_count(2, 2048, false);
        for (name, data) in &cases {
            // 方案 A：解码 → 缩放 2048 → 全量 PNG 重编码（旧实现）。
            let started = Instant::now();
            let (image, _) = decode_image(data).unwrap();
            let mut image = DynamicImage::ImageRgb8(image.to_rgb8());
            if image.width() > 2048 || image.height() > 2048 {
                image = image.thumbnail(2048, 2048);
            }
            let a_bytes = encode_png(&image).unwrap();
            let a_ms = started.elapsed().as_secs_f64() * 1000.0;

            // 方案 B：解码 → 缩放 2048 → 固定 JPEG q85。
            let started = Instant::now();
            let (image, _) = decode_image(data).unwrap();
            let mut image = DynamicImage::ImageRgb8(image.to_rgb8());
            if image.width() > 2048 || image.height() > 2048 {
                image = image.thumbnail(2048, 2048);
            }
            let b_bytes = encode_jpeg(&image, 85).unwrap();
            let b_ms = started.elapsed().as_secs_f64() * 1000.0;

            // 方案 C（当前实现）：快速透传 / 无损 PNG / 预算内自适应 JPEG。
            clear_cache();
            let digest = sha256_hex(data);
            let started = Instant::now();
            let (entry, _) = encode_normalized_data_url(&digest, data, cfg).unwrap();
            let c_ms = started.elapsed().as_secs_f64() * 1000.0;
            let started = Instant::now();
            let (cached, hit) = encode_normalized_data_url(&digest, data, cfg).unwrap();
            let hit_ms = started.elapsed().as_secs_f64() * 1000.0;
            assert!(hit);
            assert_eq!(cached.data_url, entry.data_url);
            println!(
                "BENCH {name}: src={}B | A_png={}B/{:.2}ms | B_jpeg={}B/{:.2}ms | C={}x{} {}={}B(data_url={}B)/{:.2}ms | C_cache_hit={:.4}ms({:.0}x)",
                data.len(),
                a_bytes.len(),
                a_ms,
                b_bytes.len(),
                b_ms,
                entry.width,
                entry.height,
                entry.mime,
                entry.bytes,
                entry.data_url.len(),
                c_ms,
                hit_ms,
                if hit_ms > 0.0 { c_ms / hit_ms } else { 0.0 },
            );
        }
    }
}
