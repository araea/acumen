use crate::instance::Instance;
use crate::util::atomic_write;
use axum::http::StatusCode;
use serde_json::{Value, json};
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const KEEP_EDGE: u32 = 2560;
const KEEP_BYTES: usize = 3 * 1024 * 1024;
const MAX_EDGE: u32 = 12000;
const THUMB_MAX: u32 = 1024;
const THUMB_MIN: u32 = 48;

pub enum GalleryError {
    Bad(String),
    NotFound(String),
    Internal(String),
}

impl GalleryError {
    pub fn status(&self) -> (StatusCode, String) {
        match self {
            Self::Bad(message) => (StatusCode::BAD_REQUEST, message.clone()),
            Self::NotFound(message) => (StatusCode::NOT_FOUND, message.clone()),
            Self::Internal(message) => (StatusCode::INTERNAL_SERVER_ERROR, message.clone()),
        }
    }
}

fn bed(plugin: &str) -> Option<&'static str> {
    match plugin {
        "welcome" => Some("welcome"),
        _ => None,
    }
}

fn data_dir(inst: &Instance, plugin: &str) -> Result<PathBuf, GalleryError> {
    let Some(name) = bed(plugin) else {
        return Err(GalleryError::NotFound(format!("no gallery for {plugin}")));
    };
    Ok(inst.plugin_data_dir(name))
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
}

fn ext_of(name: &str) -> Option<&'static str> {
    match Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => Some("png"),
        "jpg" | "jpeg" => Some("jpg"),
        "webp" => Some("webp"),
        "gif" => Some("gif"),
        _ => None,
    }
}

fn mime_for(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/jpeg",
    }
}

fn ok_path(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn dims(path: &Path) -> Option<(u32, u32)> {
    let file = std::fs::File::open(path).ok()?;
    let reader = image::ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    reader.into_dimensions().ok()
}

pub async fn list(inst: &Instance, plugin: &str) -> Result<Value, GalleryError> {
    let dir = data_dir(inst, plugin)?;
    if !tokio::fs::metadata(&dir).await.is_ok_and(|m| m.is_dir()) {
        return Ok(json!({"plugin": plugin, "assets": []}));
    }
    let mut entries = tokio::fs::read_dir(&dir)
        .await
        .map_err(|e| GalleryError::Internal(e.to_string()))?;
    let mut names = Vec::new();
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| GalleryError::Internal(e.to_string()))?
    {
        let Ok(kind) = entry.file_type().await else {
            continue;
        };
        if !kind.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if plain(&name) && ext_of(&name).is_some() {
            names.push(name);
        }
    }
    let scan_dir = dir.clone();
    let mut assets = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        for name in names {
            let path = scan_dir.join(&name);
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let (width, height) = dims(&path).unwrap_or((0, 0));
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            out.push(json!({
                "name": name, "size": meta.len(), "width": width, "height": height, "mtime": mtime,
            }));
        }
        out
    })
    .await
    .map_err(|e| GalleryError::Internal(e.to_string()))?;
    assets.sort_by(|a, b| {
        b["mtime"]
            .as_i64()
            .cmp(&a["mtime"].as_i64())
            .then_with(|| a["name"].as_str().cmp(&b["name"].as_str()))
    });
    assets.truncate(200);
    Ok(json!({"plugin": plugin, "assets": assets}))
}

fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(256 * 1024 * 1024);
    limits
}

struct Prepared {
    bytes: Vec<u8>,
    ext: &'static str,
    width: u32,
    height: u32,
}

fn prepare(bytes: Vec<u8>) -> Result<Prepared, String> {
    let mut reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| "not an image".to_string())?;
    let format = reader
        .format()
        .ok_or_else(|| "unknown image format".to_string())?;
    reader.limits(limits());
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| "image unreadable or too large".to_string())?;
    if width > MAX_EDGE || height > MAX_EDGE {
        return Err("image edge exceeds limit".to_string());
    }
    let known = match format {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Gif => "gif",
        _ => return Err("unsupported image format".to_string()),
    };
    if format == image::ImageFormat::Gif
        || (width <= KEEP_EDGE && height <= KEEP_EDGE && bytes.len() <= KEEP_BYTES)
    {
        return Ok(Prepared {
            bytes,
            ext: known,
            width,
            height,
        });
    }
    let mut fresh = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| "not an image".to_string())?;
    fresh.limits(limits());
    let image = fresh
        .decode()
        .map_err(|_| "image decode failed".to_string())?;
    let image = image.thumbnail(KEEP_EDGE, KEEP_EDGE);
    let (neww, newh) = (image.width(), image.height());
    let mut out = Cursor::new(Vec::new());
    let ext = if image.color().has_alpha() {
        "png"
    } else {
        "jpg"
    };
    let encoded = if ext == "png" {
        image.write_to(&mut out, image::ImageFormat::Png)
    } else {
        image.to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg)
    };
    encoded.map_err(|_| "image re-encode failed".to_string())?;
    Ok(Prepared {
        bytes: out.into_inner(),
        ext,
        width: neww,
        height: newh,
    })
}

fn stem_of(raw: Option<&str>) -> String {
    let base = raw
        .unwrap_or_default()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let base = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    let kept: String = base
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        .take(24)
        .collect();
    if kept.is_empty() {
        "image".into()
    } else {
        kept
    }
}

async fn existing(dir: &Path, short: &str, ext: &str) -> Option<String> {
    let tail = format!("-{short}.{ext}");
    let mut entries = tokio::fs::read_dir(dir).await.ok()?;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(&tail) && plain(&name) {
            return Some(name);
        }
    }
    None
}

pub async fn upload(
    inst: &Instance,
    plugin: &str,
    original: Option<&str>,
    content_type: &str,
    body: Vec<u8>,
) -> Result<Value, GalleryError> {
    let dir = data_dir(inst, plugin)?;
    let ct = content_type.to_ascii_lowercase();
    if !ct.is_empty() && !ct.starts_with("image/") && !ct.starts_with("application/octet-stream") {
        return Err(GalleryError::Bad("only image uploads are accepted".into()));
    }
    if body.is_empty() {
        return Err(GalleryError::Bad("empty image".into()));
    }
    if body.len() > MAX_BYTES {
        return Err(GalleryError::Bad(format!(
            "image exceeds {} MB limit",
            MAX_BYTES / 1024 / 1024
        )));
    }
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| GalleryError::Internal(format!("create gallery dir failed: {e}")))?;
    let sha = crate::util::sha256_hex(&body);
    let short = sha[..8.min(sha.len())].to_string();
    let prepared = tokio::task::spawn_blocking(move || prepare(body))
        .await
        .map_err(|e| GalleryError::Internal(e.to_string()))?
        .map_err(GalleryError::Bad)?;
    let (name, reused) = match existing(&dir, &short, prepared.ext).await {
        Some(found) => (found, true),
        None => (
            format!("{}-{short}.{}", stem_of(original), prepared.ext),
            false,
        ),
    };
    let bytes_len = prepared.bytes.len();
    if !reused {
        atomic_write(&dir.join(&name), &prepared.bytes, 0o600)
            .map_err(|e| GalleryError::Internal(format!("write image failed: {e}")))?;
    }
    Ok(json!({
        "name": name, "width": prepared.width, "height": prepared.height,
        "bytes": bytes_len, "reused": reused,
    }))
}

fn thumb(source: &[u8], width: u32) -> Result<Vec<u8>, String> {
    let mut reader = image::ImageReader::new(Cursor::new(source))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    reader.limits(limits());
    let image = reader
        .decode()
        .map_err(|e| e.to_string())?
        .thumbnail(width, width);
    let mut out = Cursor::new(Vec::new());
    image
        .to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

pub async fn read_asset(
    inst: &Instance,
    plugin: &str,
    name: &str,
    width: Option<u32>,
) -> Result<(Vec<u8>, &'static str), GalleryError> {
    let dir = data_dir(inst, plugin)?;
    if !plain(name) {
        return Err(GalleryError::NotFound("asset not found".into()));
    }
    let Some(ext) = ext_of(name) else {
        return Err(GalleryError::NotFound("asset not found".into()));
    };
    let path = dir.join(name);
    if !ok_path(&path) {
        return Err(GalleryError::NotFound("asset not found".into()));
    }
    if let Some(width) = width.filter(|w| (THUMB_MIN..=THUMB_MAX).contains(w)) {
        let cache = dir.join(".thumbs").join(format!("{name}.{width}.jpg"));
        if let Ok(bytes) = tokio::fs::read(&cache).await {
            return Ok((bytes, "image/jpeg"));
        }
        if let Ok(source) = tokio::fs::read(&path).await {
            let owned = source.clone();
            if let Ok(Ok(bytes)) = tokio::task::spawn_blocking(move || thumb(&owned, width)).await {
                let _ = tokio::fs::create_dir_all(dir.join(".thumbs")).await;
                let _ = atomic_write(&cache, &bytes, 0o600);
                return Ok((bytes, "image/jpeg"));
            }
        }
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| GalleryError::Internal(format!("read image failed: {e}")))?;
    Ok((bytes, mime_for(ext)))
}

pub async fn delete_asset(
    inst: &Instance,
    plugin: &str,
    name: &str,
) -> Result<Value, GalleryError> {
    let dir = data_dir(inst, plugin)?;
    if !plain(name) || ext_of(name).is_none() {
        return Err(GalleryError::NotFound("asset not found".into()));
    }
    let path = dir.join(name);
    if !ok_path(&path) {
        return Ok(json!({"deleted": false}));
    }
    tokio::fs::remove_file(&path)
        .await
        .map_err(|e| GalleryError::Internal(format!("delete image failed: {e}")))?;
    let prefix = format!("{name}.");
    if let Ok(mut entries) = tokio::fs::read_dir(dir.join(".thumbs")).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let thumb_name = entry.file_name().to_string_lossy().into_owned();
            if thumb_name.starts_with(&prefix) {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
        }
    }
    Ok(json!({"deleted": true}))
}
