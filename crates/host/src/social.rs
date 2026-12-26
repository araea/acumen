//! 共享社交资产：群聊表情库。
//!
//! 表情是群里共有的东西：ambient 会在群里随手收藏与贴图，oai 房间能偷图、能挑图，控制台可以整理。
//! 过去每个插件各存一份，现在统一落在实例的 data/social/stickers/ 下，由宿主维护索引、去重、
//! 裁剪、校验与缩略图；图片文件用内容摘要命名，同一张图从哪个群、哪个插件来都只留一份。
//!
//! 存储结构：
//! - data/social/stickers/index.json —— 条目索引（编号、标签、来源、使用次数、尺寸）
//! - data/social/stickers/<sha16>.<ext> —— 原图字节（GIF 动图原样保留）
//! - data/social/stickers/thumbs/<file>.png —— 固定 320 边长缩略图（保留透明底），供控制台表情墙快速加载
//!
//! 并发：宿主进程内按库目录各一把锁；写入先落临时文件再原子改名，索引不会写坏。

use crate::instance::Instance;
use crate::util::{atomic_write, now_secs, sha256_hex};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// 单张表情的体积上限。表情包通常几百 KB，超过这个量级多半是照片或长图。
pub const MAX_BYTES: usize = 5 * 1024 * 1024;
/// 单边像素上限，避免解码超大图把手机内存吃光。
const MAX_EDGE: u32 = 4096;
/// 缩略图边长。
const THUMB_EDGE: u32 = 320;
/// 标签字数上限：它会跟着提示词进模型，长了就是花钱买废话。
const LABEL_CHARS: usize = 24;
/// 默认与硬上限。
pub const DEFAULT_MAX: usize = 120;
pub const HARD_MAX: usize = 400;
/// 无标签时落库的名字。
pub const FALLBACK_LABEL: &str = "表情";
const GENERIC_LABELS: &[&str] = &[
    "",
    "表情",
    "[图片]",
    "图片",
    "[表情]",
    "表情包",
    "[动画表情]",
];

#[derive(Debug, Clone)]
pub enum SocialError {
    Bad(String),
    NotFound(String),
    Internal(String),
}

impl SocialError {
    pub fn message(&self) -> &str {
        match self {
            Self::Bad(m) | Self::NotFound(m) | Self::Internal(m) => m,
        }
    }
    pub fn status(&self) -> (StatusCode, String) {
        match self {
            Self::Bad(m) => (StatusCode::BAD_REQUEST, m.clone()),
            Self::NotFound(m) => (StatusCode::NOT_FOUND, m.clone()),
            Self::Internal(m) => (StatusCode::INTERNAL_SERVER_ERROR, m.clone()),
        }
    }
}

impl std::fmt::Display for SocialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sticker {
    pub id: u32,
    pub file: String,
    pub mime: String,
    pub ext: String,
    pub label: String,
    pub source: String,
    pub group: String,
    pub from_user: String,
    pub added_at: i64,
    pub uses: u32,
    pub last_used: i64,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    /// 原图内容 SHA-256；视觉描述缓存与自动打标都以它为准，同一张图只识一次。
    #[serde(default)]
    pub digest: String,
    /// 标签是否仍可由视觉模型自动补全：群聊文本/空标签自动收藏为 true，手动改名与模型 note 为 false。
    #[serde(default = "default_true")]
    pub label_auto: bool,
    /// 最近一次视觉描述写入时间；0 表示还没看过。
    #[serde(default)]
    pub vision_at: i64,
}

fn default_true() -> bool {
    true
}

impl Sticker {
    pub fn public(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label,
            "mime": self.mime,
            "ext": self.ext,
            "source": self.source,
            "group": self.group,
            "from_user": self.from_user,
            "added_at": self.added_at,
            "uses": self.uses,
            "last_used": self.last_used,
            "bytes": self.bytes,
            "width": self.width,
            "height": self.height,
            "digest": self.digest,
            "label_auto": self.label_auto,
            "vision_at": self.vision_at,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Library {
    next_id: u32,
    entries: Vec<Sticker>,
}

fn stores() -> &'static Mutex<HashMap<PathBuf, Arc<Mutex<Library>>>> {
    static STORES: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<Library>>>>> = OnceLock::new();
    STORES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn root_dir(inst: &Instance) -> PathBuf {
    inst.data_dir().join("social").join("stickers")
}

fn load_library(root: &Path) -> Library {
    let mut lib: Library = std::fs::read_to_string(root.join("index.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let max_id = lib.entries.iter().map(|e| e.id).max().unwrap_or(0);
    if lib.next_id < max_id {
        lib.next_id = max_id;
    }
    // 旧索引没有内容摘要：按原图补算一次，之后就能直接复用视觉缓存。
    for entry in &mut lib.entries {
        if entry.digest.is_empty() && safe_file(&entry.file) {
            if let Ok(bytes) = std::fs::read(root.join(&entry.file)) {
                entry.digest = sha256_hex(&bytes);
            }
        }
    }
    lib
}

fn store_for(inst: &Instance) -> Arc<Mutex<Library>> {
    let root = root_dir(inst);
    let mut map = stores().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = map.get(&root) {
        return found.clone();
    }
    let library = load_library(&root);
    let arc = Arc::new(Mutex::new(library));
    map.insert(root, arc.clone());
    arc
}

fn lock_store(inst: &Instance) -> (PathBuf, Arc<Mutex<Library>>) {
    (root_dir(inst), store_for(inst))
}

fn persist(root: &Path, lib: &Library) -> Result<(), SocialError> {
    let bytes = serde_json::to_vec_pretty(lib).map_err(|e| SocialError::Internal(e.to_string()))?;
    atomic_write(&root.join("index.json"), &bytes, 0o600)
        .map_err(|e| SocialError::Internal(format!("write sticker index: {e}")))
}

pub fn clean_label(raw: &str) -> String {
    let flat = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat = flat.trim();
    if flat.is_empty() {
        return String::new();
    }
    let mut out: String = flat.chars().take(LABEL_CHARS).collect();
    if flat.chars().count() > LABEL_CHARS {
        out.pop();
        out.push('…');
    }
    out
}

fn is_generic(label: &str) -> bool {
    GENERIC_LABELS.iter().any(|g| g == &label.trim())
}

struct Prepared {
    bytes: Vec<u8>,
    thumb: Vec<u8>,
    ext: &'static str,
    mime: &'static str,
    width: u32,
    height: u32,
}

fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(160 * 1024 * 1024);
    limits
}

fn prepare(bytes: Vec<u8>) -> Result<Prepared, SocialError> {
    if bytes.is_empty() {
        return Err(SocialError::Bad("图片内容为空".into()));
    }
    if bytes.len() > MAX_BYTES {
        return Err(SocialError::Bad(format!(
            "表情不能超过 {} MB",
            MAX_BYTES / 1024 / 1024
        )));
    }
    let mut reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| SocialError::Bad("不是可识别的图片".into()))?;
    let format = reader
        .format()
        .ok_or_else(|| SocialError::Bad("不是可识别的图片".into()))?;
    let (ext, mime) = match format {
        image::ImageFormat::Png => ("png", "image/png"),
        image::ImageFormat::Jpeg => ("jpg", "image/jpeg"),
        image::ImageFormat::WebP => ("webp", "image/webp"),
        image::ImageFormat::Gif => ("gif", "image/gif"),
        _ => return Err(SocialError::Bad("只支持 PNG / JPEG / GIF / WebP".into())),
    };
    reader.limits(limits());
    let image = reader
        .decode()
        .map_err(|_| SocialError::Bad("图片损坏或尺寸超过上限".into()))?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
        return Err(SocialError::Bad("图片损坏或尺寸超过上限".into()));
    }
    let mut out = Cursor::new(Vec::new());
    // 缩略图保留透明通道：表情多是透明底 PNG，转成 JPEG 会把底涂成黑色，在浅色卡片上很脏。
    image
        .thumbnail(THUMB_EDGE, THUMB_EDGE)
        .to_rgba8()
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| SocialError::Internal(format!("缩略图生成失败：{e}")))?;
    Ok(Prepared {
        bytes,
        thumb: out.into_inner(),
        ext,
        mime,
        width,
        height,
    })
}

#[derive(Debug, Clone, Default)]
pub struct ImportMeta {
    pub label: String,
    pub source: String,
    pub group: String,
    pub from_user: String,
    /// 明确给图起名（如模型偷图时顺手写的 note）时，命中重复图允许改名；自动收藏不覆盖已有标签。
    pub replace_label: bool,
}

fn clamp_max(max: usize) -> usize {
    if max == 0 {
        DEFAULT_MAX
    } else {
        max.clamp(1, HARD_MAX)
    }
}

fn trim_library(lib: &mut Library, max: usize) -> Vec<String> {
    let mut removed = Vec::new();
    while lib.entries.len() > max {
        let Some(index) = lib
            .entries
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                a.uses
                    .cmp(&b.uses)
                    .then(a.last_used.cmp(&b.last_used))
                    .then(a.added_at.cmp(&b.added_at))
                    .then(a.id.cmp(&b.id))
            })
            .map(|(i, _)| i)
        else {
            break;
        };
        removed.push(lib.entries.remove(index).file);
    }
    removed
}

fn safe_file(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 64
        && !file.contains(['/', '\\', '\0'])
        && !file.contains("..")
        && !file.starts_with('.')
}

fn remove_files(root: &Path, files: &[String]) {
    for file in files {
        if safe_file(file) {
            let _ = std::fs::remove_file(root.join(file));
            let _ = std::fs::remove_file(root.join("thumbs").join(format!("{file}.png")));
        }
    }
}

/// 校验并收下一张表情。返回条目与是否命中已有重复图。
pub async fn import_bytes(
    inst: &Instance,
    bytes: Vec<u8>,
    meta: ImportMeta,
    max: usize,
) -> Result<(Sticker, bool), SocialError> {
    let prepared = tokio::task::spawn_blocking(move || prepare(bytes))
        .await
        .map_err(|e| SocialError::Internal(e.to_string()))??;
    let root = root_dir(inst);
    std::fs::create_dir_all(root.join("thumbs"))
        .map_err(|e| SocialError::Internal(format!("create sticker dir: {e}")))?;
    let sha = sha256_hex(&prepared.bytes);
    let short: String = sha.chars().take(16).collect();
    let file = format!("{short}.{}", prepared.ext);
    let label = clean_label(&meta.label);
    // 只有群聊顺手带的文本/空标签交给视觉模型补全；模型写的 note 与控制台/接口明确给的标签视为人工锁定。
    let label_auto = label.is_empty()
        || is_generic(&label)
        || !(meta.replace_label || meta.source.eq_ignore_ascii_case("console"));
    let (root, store) = lock_store(inst);
    let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(index) = guard.entries.iter().position(|e| e.file == file) {
        let existing_label = guard.entries[index].label.clone();
        let mut changed = false;
        if !label.is_empty() && !is_generic(&label) && label != existing_label {
            if meta.replace_label {
                guard.entries[index].label = label;
                guard.entries[index].label_auto = false;
                changed = true;
            } else if existing_label.is_empty() || is_generic(&existing_label) {
                guard.entries[index].label = label;
                guard.entries[index].label_auto = label_auto;
                changed = true;
            }
        }
        if guard.entries[index].digest.is_empty() {
            guard.entries[index].digest = sha;
            changed = true;
        }
        if changed {
            persist(&root, &guard)?;
        }
        let entry = guard.entries[index].clone();
        return Ok((entry, true));
    }
    let final_label = if label.is_empty() {
        FALLBACK_LABEL.to_string()
    } else {
        label
    };
    let path = root.join(&file);
    atomic_write(&path, &prepared.bytes, 0o600)
        .map_err(|e| SocialError::Internal(format!("write sticker image: {e}")))?;
    let _ = atomic_write(
        &root.join("thumbs").join(format!("{file}.png")),
        &prepared.thumb,
        0o600,
    );
    let id = guard.next_id.saturating_add(1);
    guard.next_id = id;
    let entry = Sticker {
        id,
        file,
        mime: prepared.mime.to_string(),
        ext: prepared.ext.to_string(),
        label: final_label,
        source: meta.source.trim().chars().take(24).collect(),
        group: meta.group.trim().chars().take(48).collect(),
        from_user: meta.from_user.trim().chars().take(48).collect(),
        added_at: now_secs(),
        uses: 0,
        last_used: 0,
        bytes: prepared.bytes.len() as u64,
        width: prepared.width,
        height: prepared.height,
        digest: sha,
        label_auto,
        vision_at: 0,
    };
    guard.entries.push(entry.clone());
    let removed = trim_library(&mut guard, clamp_max(max));
    if !removed.is_empty() {
        for old in &removed {
            if old != &entry.file {
                remove_files(&root, std::slice::from_ref(old));
            }
        }
    }
    persist(&root, &guard)?;
    Ok((entry, false))
}

/// 从插件自己的数据目录导入（路径相对且不能逃逸）。
pub async fn import_from_plugin_path(
    inst: &Instance,
    plugin_data: &Path,
    rel: &str,
    meta: ImportMeta,
    max: usize,
) -> Result<(Sticker, bool), SocialError> {
    if !acumen_proto::safe_relative_path(rel) {
        return Err(SocialError::Bad("图片路径无效".into()));
    }
    let base = plugin_data
        .canonicalize()
        .map_err(|e| SocialError::Bad(format!("插件数据目录不可用：{e}")))?;
    let path = plugin_data.join(rel);
    let canonical = path
        .canonicalize()
        .map_err(|e| SocialError::NotFound(format!("图片文件不存在：{e}")))?;
    if !canonical.starts_with(&base) {
        return Err(SocialError::Bad("图片路径越界".into()));
    }
    let meta_meta = std::fs::metadata(&canonical)
        .map_err(|e| SocialError::NotFound(format!("图片文件不可读：{e}")))?;
    if !meta_meta.is_file() {
        return Err(SocialError::Bad("图片路径不是文件".into()));
    }
    if meta_meta.len() > MAX_BYTES as u64 {
        return Err(SocialError::Bad(format!(
            "表情不能超过 {} MB",
            MAX_BYTES / 1024 / 1024
        )));
    }
    let bytes = std::fs::read(&canonical)
        .map_err(|e| SocialError::Internal(format!("read sticker file: {e}")))?;
    import_bytes(inst, bytes, meta, max).await
}

/// 导出给插件发送：把图片拷进该插件数据目录的 social-cache/，同时记一次使用。
pub fn export_to_plugin(
    inst: &Instance,
    id: u32,
    plugin_data: &Path,
) -> Result<Value, SocialError> {
    let (root, store) = lock_store(inst);
    let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
    let index = guard
        .entries
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| SocialError::NotFound(format!("表情 #{id} 不存在")))?;
    let file = guard.entries[index].file.clone();
    if !safe_file(&file) {
        return Err(SocialError::Internal("表情索引里的文件名不规范".into()));
    }
    let source = root.join(&file);
    let bytes = match std::fs::read(&source) {
        Ok(bytes) => bytes,
        Err(_) => {
            guard.entries.remove(index);
            let _ = persist(&root, &guard);
            return Err(SocialError::NotFound(format!(
                "表情 #{id} 的图片文件已丢失，已从库里移除"
            )));
        }
    };
    let now = now_secs();
    let entry = &mut guard.entries[index];
    entry.uses = entry.uses.saturating_add(1);
    entry.last_used = now;
    let entry = entry.clone();
    persist(&root, &guard)?;
    let cache_rel = format!("social-cache/{file}");
    let dest = plugin_data.join(&cache_rel);
    atomic_write(&dest, &bytes, 0o600)
        .map_err(|e| SocialError::Internal(format!("write sticker cache: {e}")))?;
    let clean: String = entry
        .label
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let stem = if clean.trim().is_empty() {
        format!("sticker-{}", entry.id)
    } else {
        clean.trim().chars().take(24).collect()
    };
    Ok(json!({
        "ok": true,
        "id": entry.id,
        "path": cache_rel,
        "name": format!("{stem}.{}", entry.ext),
        "mime": entry.mime,
        "label": entry.label,
        "sticker": entry.public(),
    }))
}

/// 视觉识别取原图：复制到调用插件的数据目录，但不增加使用次数（看图和贴图不是一回事）。
pub fn stage_for_plugin(
    inst: &Instance,
    id: u32,
    plugin_data: &Path,
) -> Result<Value, SocialError> {
    let root = root_dir(inst);
    let entry =
        by_id(inst, id).ok_or_else(|| SocialError::NotFound(format!("表情 #{id} 不存在")))?;
    if !safe_file(&entry.file) {
        return Err(SocialError::Internal("表情索引里的文件名不规范".into()));
    }
    let bytes = std::fs::read(root.join(&entry.file))
        .map_err(|_| SocialError::NotFound(format!("表情 #{id} 的图片文件已丢失")))?;
    let rel = format!("social-stage/{}", entry.file);
    atomic_write(&plugin_data.join(&rel), &bytes, 0o600)
        .map_err(|e| SocialError::Internal(format!("write staged sticker: {e}")))?;
    Ok(json!({
        "ok": true,
        "id": entry.id,
        "path": rel,
        "mime": entry.mime,
        "label": entry.label,
        "digest": entry.digest,
        "label_auto": entry.label_auto,
        "vision_at": entry.vision_at,
    }))
}

pub fn list_entries(inst: &Instance) -> Vec<Sticker> {
    let (_, store) = lock_store(inst);
    let guard = store.lock().unwrap_or_else(|e| e.into_inner());
    let mut entries = guard.entries.clone();
    entries.sort_by(|a, b| b.id.cmp(&a.id));
    entries
}

pub fn list_json(inst: &Instance) -> Value {
    let entries = list_entries(inst);
    let total_bytes: u64 = entries.iter().map(|e| e.bytes).sum();
    json!({
        "stickers": entries.iter().map(Sticker::public).collect::<Vec<_>>(),
        "total": entries.len(),
        "bytes": total_bytes,
        "max": HARD_MAX,
    })
}

pub fn by_id(inst: &Instance, id: u32) -> Option<Sticker> {
    let (_, store) = lock_store(inst);
    let guard = store.lock().unwrap_or_else(|e| e.into_inner());
    guard.entries.iter().find(|e| e.id == id).cloned()
}

pub fn update_label(inst: &Instance, id: u32, label: &str) -> Result<Sticker, SocialError> {
    let cleaned = clean_label(label);
    if cleaned.is_empty() {
        return Err(SocialError::Bad("标签不能为空".into()));
    }
    let (root, store) = lock_store(inst);
    let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
    let index = guard
        .entries
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| SocialError::NotFound(format!("表情 #{id} 不存在")))?;
    guard.entries[index].label = cleaned;
    guard.entries[index].label_auto = false;
    let updated = guard.entries[index].clone();
    persist(&root, &guard)?;
    Ok(updated)
}

/// 视觉模型给表情写标签：只改自动标签（或 force），不改人工改过的名字；同时记下看过的时间。
pub fn apply_auto_label(
    inst: &Instance,
    id: u32,
    expected_digest: &str,
    label: &str,
    force: bool,
) -> Result<(Sticker, bool), SocialError> {
    let cleaned = clean_label(label);
    if cleaned.is_empty() {
        return Err(SocialError::Bad("标签不能为空".into()));
    }
    let (root, store) = lock_store(inst);
    let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
    let index = guard
        .entries
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| SocialError::NotFound(format!("表情 #{id} 不存在")))?;
    let now = now_secs();
    let entry = &mut guard.entries[index];
    let digest_ok = expected_digest.trim().is_empty()
        || entry.digest.is_empty()
        || entry.digest == expected_digest.trim();
    if !digest_ok || (!entry.label_auto && !force) {
        return Ok((entry.clone(), false));
    }
    let changed = entry.label != cleaned;
    if changed {
        entry.label = cleaned;
    }
    entry.vision_at = now;
    let updated = entry.clone();
    persist(&root, &guard)?;
    Ok((updated, changed))
}

pub fn delete(inst: &Instance, id: u32) -> Result<Value, SocialError> {
    let (root, store) = lock_store(inst);
    let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
    let Some(index) = guard.entries.iter().position(|e| e.id == id) else {
        return Ok(json!({"deleted": false, "id": id}));
    };
    let entry = guard.entries.remove(index);
    if !guard.entries.iter().any(|e| e.file == entry.file) {
        remove_files(&root, std::slice::from_ref(&entry.file));
    }
    persist(&root, &guard)?;
    Ok(json!({"deleted": true, "id": id, "label": entry.label}))
}

/// 控制台/预览读取图片；width 给定时返回缩略图（JPEG）。
pub fn read_image(
    inst: &Instance,
    id: u32,
    width: Option<u32>,
) -> Result<(Vec<u8>, &'static str), SocialError> {
    let root = root_dir(inst);
    let entry =
        by_id(inst, id).ok_or_else(|| SocialError::NotFound(format!("表情 #{id} 不存在")))?;
    if !safe_file(&entry.file) {
        return Err(SocialError::NotFound(format!("表情 #{id} 的文件名不规范")));
    }
    let source = root.join(&entry.file);
    let want_thumb = width.map(|w| w > 0 && w <= 1024).unwrap_or(false);
    if want_thumb {
        let cache = root.join("thumbs").join(format!("{}.png", entry.file));
        if let Ok(bytes) = std::fs::read(&cache) {
            return Ok((bytes, "image/png"));
        }
        if let Ok(bytes) = std::fs::read(&source) {
            if let Ok(prepared) = prepare(bytes) {
                let _ = atomic_write(&cache, &prepared.thumb, 0o600);
                return Ok((prepared.thumb, "image/png"));
            }
        }
    }
    let bytes = std::fs::read(&source)
        .map_err(|_| SocialError::NotFound(format!("表情 #{id} 的图片文件已丢失")))?;
    let mime = match entry.mime.as_str() {
        "image/png" => "image/png",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        _ => "image/jpeg",
    };
    Ok((bytes, mime))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn png_bytes(rgb: [u8; 3]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb(rgb));
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn temp_inst(tag: &str) -> Instance {
        let root = std::env::temp_dir().join(format!(
            "acumen-social-{tag}-{}",
            crate::util::random_hex(6)
        ));
        let inst = Instance { root, dev: false };
        inst.init().unwrap();
        inst
    }

    #[tokio::test]
    async fn import_dedups_labels_trims_and_tracks_uses() {
        let inst = temp_inst("dedup");
        let a = png_bytes([255, 0, 0]);
        let b = png_bytes([0, 255, 0]);
        let c = png_bytes([0, 0, 255]);
        let (s1, dup) = import_bytes(
            &inst,
            a.clone(),
            ImportMeta {
                label: "红方块".into(),
                source: "test".into(),
                ..Default::default()
            },
            2,
        )
        .await
        .unwrap();
        assert!(!dup);
        assert_eq!(s1.label, "红方块");
        assert_eq!(s1.width, 8);
        let (again, dup2) = import_bytes(
            &inst,
            a.clone(),
            ImportMeta {
                label: "另一个名字".into(),
                ..Default::default()
            },
            2,
        )
        .await
        .unwrap();
        assert!(dup2);
        assert_eq!(again.id, s1.id);
        assert_eq!(again.label, "红方块");
        let (s2, _) = import_bytes(
            &inst,
            b,
            ImportMeta {
                label: "绿方块".into(),
                ..Default::default()
            },
            2,
        )
        .await
        .unwrap();
        let (s3, _) = import_bytes(
            &inst,
            c,
            ImportMeta {
                label: "蓝方块".into(),
                ..Default::default()
            },
            2,
        )
        .await
        .unwrap();
        let all = list_entries(&inst);
        assert_eq!(all.len(), 2, "trim to max 2");
        assert!(all.iter().any(|e| e.id == s2.id));
        assert!(all.iter().any(|e| e.id == s3.id));
        assert!(!all.iter().any(|e| e.id == s1.id));
        assert!(!root_dir(&inst).join(&s1.file).exists());
        let (thumb, mime) = read_image(&inst, s3.id, Some(320)).unwrap();
        assert_eq!(mime, "image/png");
        assert!(thumb.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(thumb.len() > 20);
        let _ = std::fs::remove_dir_all(&inst.root);
    }

    #[tokio::test]
    async fn generic_label_gets_upgraded_and_rejects_junk() {
        let inst = temp_inst("labels");
        let (entry, _) = import_bytes(
            &inst,
            png_bytes([10, 20, 30]),
            ImportMeta {
                label: "[图片]".into(),
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        assert_eq!(entry.label, "[图片]");
        let (upgraded, dup) = import_bytes(
            &inst,
            png_bytes([10, 20, 30]),
            ImportMeta {
                label: "猫猫点头".into(),
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        assert!(dup);
        assert_eq!(upgraded.label, "猫猫点头");
        assert!(
            import_bytes(&inst, b"not an image".to_vec(), ImportMeta::default(), 10)
                .await
                .is_err()
        );
        let renamed = update_label(&inst, entry.id, "  新 标签  ").unwrap();
        assert_eq!(renamed.label, "新 标签");
        assert!(update_label(&inst, entry.id, "   ").is_err());
        let _ = std::fs::remove_dir_all(&inst.root);
    }

    #[tokio::test]
    async fn export_copies_file_and_increments_use() {
        let inst = temp_inst("export");
        let plugin_data = inst.plugin_data_dir("demo");
        std::fs::create_dir_all(&plugin_data).unwrap();
        let (entry, _) = import_bytes(
            &inst,
            png_bytes([7, 8, 9]),
            ImportMeta {
                label: "小图".into(),
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        let exported = export_to_plugin(&inst, entry.id, &plugin_data).unwrap();
        let rel = exported["path"].as_str().unwrap();
        assert!(plugin_data.join(rel).is_file());
        assert!(exported["name"].as_str().unwrap().ends_with(".png"));
        let updated = by_id(&inst, entry.id).unwrap();
        assert_eq!(updated.uses, 1);
        assert!(updated.last_used > 0);
        let deleted = delete(&inst, entry.id).unwrap();
        assert_eq!(deleted["deleted"], true);
        assert!(by_id(&inst, entry.id).is_none());
        let _ = std::fs::remove_dir_all(&inst.root);
    }

    #[tokio::test]
    async fn import_from_plugin_path_rejects_escape() {
        let inst = temp_inst("escape");
        let plugin_data = inst.plugin_data_dir("demo");
        std::fs::create_dir_all(&plugin_data).unwrap();
        let err = import_from_plugin_path(
            &inst,
            &plugin_data,
            "../evil.png",
            ImportMeta::default(),
            10,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, SocialError::Bad(_)));
        let tmp = plugin_data.join("tmp.png");
        let mut f = std::fs::File::create(&tmp).unwrap();
        f.write_all(&png_bytes([1, 2, 3])).unwrap();
        let (entry, _) = import_from_plugin_path(
            &inst,
            &plugin_data,
            "tmp.png",
            ImportMeta {
                label: "来自插件".into(),
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        assert_eq!(entry.label, "来自插件");
        let _ = std::fs::remove_dir_all(&inst.root);
    }

    #[tokio::test]
    async fn auto_label_respects_manual_names_and_stage_does_not_count_use() {
        let inst = temp_inst("autolabel");
        let plugin_data = inst.plugin_data_dir("demo");
        std::fs::create_dir_all(&plugin_data).unwrap();
        let (entry, _) = import_bytes(
            &inst,
            png_bytes([90, 120, 150]),
            ImportMeta {
                label: "群里说的".into(),
                source: "ambient".into(),
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        assert!(entry.label_auto);
        assert_eq!(entry.digest.len(), 64);
        assert_eq!(entry.vision_at, 0);
        let staged = stage_for_plugin(&inst, entry.id, &plugin_data).unwrap();
        let rel = staged["path"].as_str().unwrap();
        assert!(plugin_data.join(rel).is_file());
        assert_eq!(by_id(&inst, entry.id).unwrap().uses, 0);
        let (updated, changed) =
            apply_auto_label(&inst, entry.id, &entry.digest, "橘猫点头", false).unwrap();
        assert!(changed);
        assert_eq!(updated.label, "橘猫点头");
        assert!(updated.label_auto);
        assert!(updated.vision_at > 0);
        // 人工改名后视觉自动标签不再覆盖，force 才允许
        let manual = update_label(&inst, entry.id, "我自己起的名").unwrap();
        assert!(!manual.label_auto);
        let (same, changed) =
            apply_auto_label(&inst, entry.id, &entry.digest, "模型又想改名", false).unwrap();
        assert!(!changed);
        assert_eq!(same.label, "我自己起的名");
        let (forced, changed) =
            apply_auto_label(&inst, entry.id, "wrong-digest", "摘要不符", true).unwrap();
        assert!(!changed);
        assert_eq!(forced.label, "我自己起的名");
        let (forced, changed) =
            apply_auto_label(&inst, entry.id, &entry.digest, "强制改名", true).unwrap();
        assert!(changed);
        assert_eq!(forced.label, "强制改名");
        // 带 note 的重复导入（replace_label）视为人工改名
        let (again, dup) = import_bytes(
            &inst,
            png_bytes([90, 120, 150]),
            ImportMeta {
                label: "带 note 的名字".into(),
                source: "oai".into(),
                replace_label: true,
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        assert!(dup);
        assert_eq!(again.id, entry.id);
        assert!(!again.label_auto);
        assert_eq!(again.label, "带 note 的名字");
        let _ = std::fs::remove_dir_all(&inst.root);
    }

    #[tokio::test]
    async fn console_label_is_locked_but_generic_label_stays_auto() {
        let inst = temp_inst("console-lock");
        let (a, _) = import_bytes(
            &inst,
            png_bytes([1, 2, 3]),
            ImportMeta {
                label: "潮牌猫".into(),
                source: "console".into(),
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        assert!(!a.label_auto);
        let (b, _) = import_bytes(
            &inst,
            png_bytes([4, 5, 6]),
            ImportMeta {
                label: "表情".into(),
                source: "console".into(),
                ..Default::default()
            },
            10,
        )
        .await
        .unwrap();
        assert!(b.label_auto);
        let _ = std::fs::remove_dir_all(&inst.root);
    }
}
