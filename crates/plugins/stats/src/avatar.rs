//! 排行榜头像：经宿主网络服务下载、按 v1.167.0 口径缩成 100px 圆形 PNG 并缓存。
//!
//! - 内存缓存（解码后的 `RgbaImage` + 头像主题色）+ 磁盘缓存（72 小时新鲜期）；
//! - 单张请求 3.5 秒超时，整批并发上限 6；失败或超时进入 60 秒冷却，
//!   整批全部失败时暂停外网头像尝试 30 秒，断网也不会拖慢出图；
//! - 磁盘缓存存的是已裁圆的 100px PNG（与 v1.167 `char/avatar.rs` 一致），
//!   命中后只解码一次并留在内存缓存里，后续出图零网络、零解码。

use crate::v167_bar::style::{avatar_theme_color, make_circular_avatar};
use acumen_sdk::PluginContext;
use base64::Engine as _;
use futures_util::stream::{self, StreamExt};
use image::RgbaImage;
use image::imageops::FilterType;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// v1.167.0 `AVATAR_SIZE`：s=2 下头像列宽 50 逻辑像素 × 2 = 100 物理像素。
pub const AVATAR_SIZE: u32 = 100;

const FRESH: Duration = Duration::from_secs(72 * 3600);
const RETRY_COOLDOWN: Duration = Duration::from_secs(60);
const NET_DOWN_COOLDOWN: Duration = Duration::from_secs(30);
const CONCURRENCY: usize = 6;
const REQUEST_TIMEOUT_MS: u64 = 3500;

/// 已解码的圆形头像与从它提取的主题色（供同色相五行调子使用）。
#[derive(Clone)]
pub struct AvatarAsset {
    pub image: Arc<RgbaImage>,
    pub theme: [u8; 3],
}

struct MemEntry {
    asset: AvatarAsset,
    at: Instant,
}

type FetchRaw = (
    String,
    PathBuf,
    Option<Vec<u8>>,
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
    dir.join(format!("h_{}_{}.png", hash_url(url), AVATAR_SIZE))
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

fn asset_from_rgba(image: RgbaImage) -> AvatarAsset {
    let c = avatar_theme_color(&image);
    AvatarAsset {
        image: Arc::new(image),
        theme: [c.0, c.1, c.2],
    }
}

fn decode_asset(bytes: &[u8]) -> Option<AvatarAsset> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    if img.width() != AVATAR_SIZE || img.height() != AVATAR_SIZE {
        // 尺寸不符的旧缓存当作未命中，重新按 100px 生成。
        return None;
    }
    Some(asset_from_rgba(img))
}

fn disk_fresh(path: &Path, url: &str) -> Option<AvatarAsset> {
    let key = hash_url(url);
    if let Some(hit) = mem()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .filter(|e| e.at.elapsed() < FRESH)
    {
        return Some(hit.asset.clone());
    }
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let age = SystemTime::now()
        .duration_since(modified)
        .unwrap_or(Duration::MAX);
    if age > FRESH {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let asset = decode_asset(&bytes)?;
    mem().lock().unwrap_or_else(|e| e.into_inner()).insert(
        key,
        MemEntry {
            asset: asset.clone(),
            at: Instant::now(),
        },
    );
    Some(asset)
}

fn disk_stale(path: &Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok().filter(|b| !b.is_empty())
}

fn store_disk(path: &Path, image: &RgbaImage) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut out: Vec<u8> = Vec::new();
    if image
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .is_err()
    {
        return;
    }
    let tmp = path.with_extension(format!("png.tmp{}", std::process::id()));
    if std::fs::write(&tmp, &out).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn process_raw(bytes: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.resize_exact(AVATAR_SIZE, AVATAR_SIZE, FilterType::Lanczos3);
    Some(make_circular_avatar(&resized, AVATAR_SIZE))
}

async fn fetch_avatar(ctx: &PluginContext, url: &str) -> Result<Vec<u8>, String> {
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
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| e.to_string())
}

/// 解析一批头像地址，返回与输入等长的资产列表（失败/未提供为 None）。
/// http(s) 地址走磁盘/内存缓存与宿主下载；已存在的 data URI 不在这里处理。
pub async fn prepare(ctx: &PluginContext, urls: &[Option<String>]) -> Vec<Option<AvatarAsset>> {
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
        return vec![None; urls.len()];
    }
    let dir = ctx.data_dir().join("cache").join("avatars");
    let _ = std::fs::create_dir_all(&dir);
    let mut resolved: HashMap<String, Option<AvatarAsset>> = HashMap::new();
    let mut pending: Vec<(String, PathBuf, Option<Vec<u8>>)> = Vec::new();

    for url in &unique {
        let path = cache_path(&dir, url);
        if let Some(asset) = disk_fresh(&path, url) {
            resolved.insert(url.clone(), Some(asset));
            continue;
        }
        let stale = disk_stale(&path);
        pending.push((url.clone(), path, stale));
    }

    if !pending.is_empty() {
        let skip_fetch = network_down();
        let results: Vec<FetchRaw> = stream::iter(pending.into_iter().map(|(url, path, stale)| {
            let ctx = ctx.clone();
            let skip = skip_fetch || is_cooling(&hash_url(&url));
            async move {
                let res = if skip || network_down() {
                    None
                } else {
                    Some(fetch_avatar(&ctx, &url).await)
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
                Some(Ok(raw)) => {
                    attempted += 1;
                    let processed = {
                        let raw = raw.clone();
                        tokio::task::spawn_blocking(move || process_raw(&raw))
                            .await
                            .ok()
                            .flatten()
                    };
                    if let Some(image) = processed {
                        succeeded += 1;
                        store_disk(&path, &image);
                        let asset = asset_from_rgba(image);
                        mem().lock().unwrap_or_else(|e| e.into_inner()).insert(
                            key,
                            MemEntry {
                                asset: asset.clone(),
                                at: Instant::now(),
                            },
                        );
                        resolved.insert(url, Some(asset));
                    } else {
                        cool_down(&key);
                        let asset = stale.and_then(|b| decode_asset(&b));
                        if let Some(a) = &asset {
                            mem().lock().unwrap_or_else(|e| e.into_inner()).insert(
                                key.clone(),
                                MemEntry {
                                    asset: a.clone(),
                                    at: Instant::now(),
                                },
                            );
                        }
                        resolved.insert(url, asset);
                    }
                }
                Some(Err(_)) => {
                    attempted += 1;
                    cool_down(&key);
                    let asset = stale.and_then(|b| decode_asset(&b));
                    if let Some(a) = &asset {
                        mem().lock().unwrap_or_else(|e| e.into_inner()).insert(
                            key,
                            MemEntry {
                                asset: a.clone(),
                                at: Instant::now(),
                            },
                        );
                    }
                    resolved.insert(url, asset);
                }
                None => {
                    resolved.insert(url, stale.and_then(|b| decode_asset(&b)));
                }
            }
        }
        if attempted >= 2 && succeeded == 0 {
            mark_network_down();
        }
    }

    urls.iter()
        .map(|slot| {
            let url = slot.as_deref()?;
            if url.starts_with("http://") || url.starts_with("https://") {
                resolved.get(url).cloned().flatten()
            } else {
                None
            }
        })
        .collect()
}
