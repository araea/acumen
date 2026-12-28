//! 排行榜头像：经宿主网络服务下载、缩成小方形 JPEG 并缓存为 data URI。
//!
//! - 内存缓存 + 磁盘缓存（72 小时新鲜期）；过期缓存可作断网兜底。
//! - 单张请求 3.5 秒超时，整批并发上限 6；失败或超时的头像进入 60 秒冷却，
//!   整批全部失败时暂停外网头像尝试 30 秒，断网也不会拖慢出图（自动回退首字徽章）。
//! - 缩成 44–64px JPEG（约 1–4KB）并转 data URI 嵌入 HTML：
//!   即使 100 人长图也远低于宿主 512KB 的截图 HTML 上限，且截图无需访问外网。

use acumen_sdk::PluginContext;
use base64::Engine as _;
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

const FRESH: Duration = Duration::from_secs(72 * 3600);
const RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const NET_DOWN_COOLDOWN: Duration = Duration::from_secs(30);
const CONCURRENCY: usize = 6;
const REQUEST_TIMEOUT_MS: u64 = 3500;

struct MemEntry {
    uri: String,
    at: Instant,
}

type FetchResult = (
    String,
    PathBuf,
    Option<String>,
    Option<Result<Vec<u8>, String>>,
);

fn mem() -> &'static Mutex<HashMap<String, MemEntry>> {
    static MEM: OnceLock<Mutex<HashMap<String, MemEntry>>> = OnceLock::new();
    MEM.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cooldown() -> &'static Mutex<HashMap<String, Instant>> {
    static CD: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    CD.get_or_init(|| Mutex::new(HashMap::new()))
}

fn net_down_until() -> &'static Mutex<Option<Instant>> {
    static ND: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    ND.get_or_init(|| Mutex::new(None))
}

fn hash_url(url: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in url.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}_{}", url.len())
}

fn cache_path(dir: &Path, url: &str) -> PathBuf {
    dir.join(format!("h_{}.jpg", hash_url(url)))
}

fn data_uri(bytes: &[u8]) -> String {
    format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

fn is_cooling(key: &str) -> bool {
    let guard = cooldown().lock().unwrap_or_else(|e| e.into_inner());
    guard.get(key).is_some_and(|until| *until > Instant::now())
}

fn cool_down(key: &str) {
    let mut guard = cooldown().lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    guard.retain(|_, until| *until > now);
    guard.insert(key.to_string(), now + RETRY_COOLDOWN);
}

fn network_down() -> bool {
    let guard = net_down_until().lock().unwrap_or_else(|e| e.into_inner());
    guard.is_some_and(|until| until > Instant::now())
}

fn mark_network_down() {
    let mut guard = net_down_until().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(Instant::now() + NET_DOWN_COOLDOWN);
}

fn disk_fresh(path: &PathBuf) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or(Duration::MAX);
    if age > FRESH {
        return None;
    }
    std::fs::read(path).ok().filter(|b| !b.is_empty())
}

fn disk_stale(path: &PathBuf) -> Option<Vec<u8>> {
    std::fs::read(path).ok().filter(|b| !b.is_empty())
}

fn store_disk(path: &PathBuf, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension(format!("jpg.tmp{}", std::process::id()));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn decode_and_resize(bytes: &[u8], size: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.resize_exact(size, size, image::imageops::FilterType::Triangle);
    let rgb = resized.to_rgb8();
    let mut out: Vec<u8> = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 78);
    enc.encode_image(&rgb).ok()?;
    Some(out)
}

async fn fetch_avatar(ctx: &PluginContext, url: &str, size: u32) -> Result<Vec<u8>, String> {
    let params = json!({
        "method": "GET",
        "url": url,
        "headers": { "Accept": "image/avif,image/webp,image/png,image/jpeg,image/*;q=0.8" },
        "max_bytes": 600_000,
        "response_base64": true,
        "timeout_ms": REQUEST_TIMEOUT_MS,
    });
    let resp: Value = ctx
        .call_timeout("http_request", params, REQUEST_TIMEOUT_MS + 1500)
        .await
        .map_err(|e| e.message)?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if status != 200 {
        return Err(format!("http {status}"));
    }
    let b64 = resp
        .get("body_base64")
        .and_then(Value::as_str)
        .ok_or_else(|| "no body".to_string())?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| e.to_string())?;
    decode_and_resize(&raw, size).ok_or_else(|| "decode failed".to_string())
}

/// 把 `urls` 中的 http(s) 头像地址就地替换为 data URI；失败保持 None（由渲染器回退首字徽章）。
pub async fn prepare(ctx: &PluginContext, urls: &mut [Option<String>]) {
    let mut unique: Vec<String> = Vec::new();
    for url in urls.iter().flatten() {
        if (url.starts_with("http://") || url.starts_with("https://"))
            && !unique.iter().any(|u| u == url)
        {
            if unique.len() >= 140 {
                break;
            }
            unique.push(url.clone());
        }
    }
    if unique.is_empty() {
        return;
    }
    let size = if urls.len() > 40 { 44 } else { 64 };
    let dir = ctx.data_dir().join("cache").join("avatars");
    let _ = std::fs::create_dir_all(&dir);
    let mut resolved: HashMap<String, Option<String>> = HashMap::new();
    let mut pending: Vec<(String, PathBuf, Option<String>)> = Vec::new();

    for url in &unique {
        let key = hash_url(url);
        if let Some(entry) = mem()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|e| e.at.elapsed() < FRESH)
        {
            resolved.insert(url.clone(), Some(entry.uri.clone()));
            continue;
        }
        let path = cache_path(&dir, url);
        if let Some(bytes) = disk_fresh(&path) {
            let uri = data_uri(&bytes);
            mem().lock().unwrap_or_else(|e| e.into_inner()).insert(
                key,
                MemEntry {
                    uri: uri.clone(),
                    at: Instant::now(),
                },
            );
            resolved.insert(url.clone(), Some(uri));
            continue;
        }
        let stale = disk_stale(&path).map(|b| data_uri(&b));
        pending.push((url.clone(), path, stale));
    }

    if !pending.is_empty() {
        let skip_fetch = network_down();
        let results: Vec<FetchResult> =
            stream::iter(pending.into_iter().map(|(url, path, stale)| {
                let ctx = ctx.clone();
                let skip = skip_fetch || is_cooling(&hash_url(&url));
                async move {
                    let res = if skip || network_down() {
                        None
                    } else {
                        Some(fetch_avatar(&ctx, &url, size).await)
                    };
                    (url, path, stale, res)
                }
            }))
            .buffered(CONCURRENCY)
            .collect()
            .await;

        let mut attempted = 0usize;
        let mut succeeded = 0usize;
        for (url, path, stale, res) in results {
            let key = hash_url(&url);
            match res {
                Some(Ok(bytes)) => {
                    attempted += 1;
                    succeeded += 1;
                    store_disk(&path, &bytes);
                    let uri = data_uri(&bytes);
                    mem().lock().unwrap_or_else(|e| e.into_inner()).insert(
                        key,
                        MemEntry {
                            uri: uri.clone(),
                            at: Instant::now(),
                        },
                    );
                    resolved.insert(url, Some(uri));
                }
                Some(Err(_)) => {
                    attempted += 1;
                    cool_down(&key);
                    if let Some(stale_uri) = stale {
                        mem().lock().unwrap_or_else(|e| e.into_inner()).insert(
                            key,
                            MemEntry {
                                uri: stale_uri.clone(),
                                at: Instant::now(),
                            },
                        );
                        resolved.insert(url, Some(stale_uri));
                    } else {
                        resolved.insert(url, None);
                    }
                }
                None => {
                    resolved.insert(url, stale);
                }
            }
        }
        if attempted >= 2 && succeeded == 0 {
            mark_network_down();
        }
    }

    for slot in urls.iter_mut() {
        if let Some(url) = slot.as_ref()
            && (url.starts_with("http://") || url.starts_with("https://"))
            && let Some(hit) = resolved.get(url)
        {
            *slot = hit.clone();
        }
    }
}

/// V1 `avatar_theme_color`：按彩度加权取头像均色，明度收进窄带。
/// 输入是 `data:image/jpeg;base64,...` 的缩略图。
pub fn theme_color(uri: &str) -> Option<[u8; 3]> {
    let b64 = uri.strip_prefix("data:image/")?.split_once(";base64,")?.1;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (mut r, mut g, mut b, mut w) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let (mut pr, mut pg, mut pb, mut count) = (0u32, 0u32, 0u32, 0u32);
    for p in img.pixels() {
        if p[3] == 0 {
            continue;
        }
        let chroma = (p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])) as f64 / 255.0;
        let weight = (p[3] as f64 / 255.0) * (chroma + 0.04);
        r += p[0] as f64 * weight;
        g += p[1] as f64 * weight;
        b += p[2] as f64 * weight;
        w += weight;
        pr += p[0] as u32;
        pg += p[1] as u32;
        pb += p[2] as u32;
        count += 1;
    }
    if w <= 0.0 || count == 0 {
        return None;
    }
    let tinted = [
        (r / w).round() as u8,
        (g / w).round() as u8,
        (b / w).round() as u8,
    ];
    // 明度收进 V1 的 0.36..0.50 窄带，避免白底头像的色相被 HSL 压扁。
    let plain = [(pr / count) as u8, (pg / count) as u8, (pb / count) as u8];
    let l = hsl_lightness(plain).clamp(0.36, 0.50);
    let (h, s, _) = hsl(tinted);
    Some(from_hsl(h, s, l))
}

fn hsl(rgb: [u8; 3]) -> (f64, f64, f64) {
    let (r, g, b) = (
        rgb[0] as f64 / 255.0,
        rgb[1] as f64 / 255.0,
        rgb[2] as f64 / 255.0,
    );
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d.abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    ((h + 360.0) % 360.0, s, l)
}

fn hsl_lightness(rgb: [u8; 3]) -> f64 {
    hsl(rgb).2
}

fn from_hsl(h: f64, s: f64, l: f64) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let enc = |v: f64| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    [enc(r), enc(g), enc(b)]
}
