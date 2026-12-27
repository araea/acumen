//! Acumen 媒体边界：图库、媒体路径安全、MIME 识别与资源句柄存储。

pub mod gallery;

pub use gallery::{GalleryError, delete_asset, list, read_asset, upload};

pub fn safe_relative_path(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 512
        && !raw.starts_with('/')
        && !raw.contains('\\')
        && !raw
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        && !raw.chars().any(|c| c.is_control())
}

pub fn mime_for_name(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()) {
        Some(ext) if ext == "png" => "image/png",
        Some(ext) if ext == "jpg" || ext == "jpeg" => "image/jpeg",
        Some(ext) if ext == "webp" => "image/webp",
        Some(ext) if ext == "gif" => "image/gif",
        Some(ext) if ext == "pdf" => "application/pdf",
        Some(ext) if ext == "mp4" => "video/mp4",
        Some(ext) if ext == "mp3" => "audio/mpeg",
        Some(ext) if ext == "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// 媒体资源句柄缓存（同步短锁，锁内不跨 await）。
pub struct ResourceStore {
    inner: std::sync::Mutex<ResourceInner>,
}

struct ResourceInner {
    entries: std::collections::HashMap<String, std::sync::Arc<Vec<u8>>>,
    order: std::collections::VecDeque<String>,
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
}

impl ResourceStore {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            inner: std::sync::Mutex::new(ResourceInner {
                entries: std::collections::HashMap::new(),
                order: std::collections::VecDeque::new(),
                max_entries: max_entries.max(1),
                max_bytes: max_bytes.max(1024),
                bytes: 0,
            }),
        }
    }

    pub fn put(&self, id: String, bytes: std::sync::Arc<Vec<u8>>) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = inner.entries.remove(&id) {
            inner.bytes = inner.bytes.saturating_sub(old.len());
        }
        inner.bytes += bytes.len();
        inner.entries.insert(id.clone(), bytes);
        inner.order.push_back(id);
        while inner.entries.len() > inner.max_entries || inner.bytes > inner.max_bytes {
            let Some(old) = inner.order.pop_front() else {
                break;
            };
            if let Some(removed) = inner.entries.remove(&old) {
                inner.bytes = inner.bytes.saturating_sub(removed.len());
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<std::sync::Arc<Vec<u8>>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .get(id)
            .cloned()
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match inner.entries.remove(id) {
            Some(old) => {
                inner.bytes = inner.bytes.saturating_sub(old.len());
                true
            }
            None => false,
        }
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
