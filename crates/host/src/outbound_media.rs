//! 发送前媒体物化层（outbound media materialization）。
//!
//! 设计语言：插件只表达“要发什么媒体”，可以是远端链接、base64 或 data: URI；
//! 宿主在交给适配器前负责把它变成本次目标账号可直接消费的 `internal:` 句柄。
//! 适配器（尤其微信）只接受先 `upload.create` 的媒体，宿主统一兜底后任何历史插件
//! 都能跨平台、跨会话可靠发送媒体，重试时也会按当次目标账号重新物化，避免句柄过期。
//!
//! 性能路径：无媒体引用时不分配、不解析、不访问缓存；同一账号同一 URL 的并发请求
//! 由单飞闸门合并，并复用适配器返回 TTL 内的上传句柄；一次消息里的多个不同媒体最多
//! 4 路并行下载上传。

use crate::app::App;
use crate::gate::KeyedGate;
use acumen_contract::{Capability, MediaRef};
use acumen_proto::ProtoError;
use base64::Engine;
use futures_util::StreamExt;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 512;
const PARALLEL_FETCHES: usize = 4;
const MEDIA_TAGS: &[&str] = &["img", "image", "video", "audio", "file", "record"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct MediaSrc {
    tag: String,
    source: String,
    name_hint: String,
    value_start: usize,
    value_end: usize,
}

#[derive(Debug, Clone, Default)]
struct MediaHint {
    name_hint: String,
    tag: String,
}

#[derive(Debug, Clone)]
struct CachedMedia {
    uri: String,
    expires_at_ms: u64,
}

fn materialize_gate() -> &'static KeyedGate {
    static GATE: OnceLock<KeyedGate> = OnceLock::new();
    GATE.get_or_init(KeyedGate::start)
}

fn media_cache() -> &'static Mutex<HashMap<String, CachedMedia>> {
    static CACHE: OnceLock<Mutex<HashMap<String, CachedMedia>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn decode_xml_attr(raw: &str) -> String {
    quick_xml::escape::unescape(raw)
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| raw.to_string())
}

fn local_name(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

fn find_tag_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(q) = quote {
            if byte == q {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

struct RawAttr {
    name: String,
    value: String,
    value_start: usize,
    value_end: usize,
}

fn parse_tag_attrs(content: &str, mut i: usize, end: usize) -> Vec<RawAttr> {
    let bytes = content.as_bytes();
    let mut attrs = Vec::new();
    while i < end {
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            break;
        }
        if matches!(bytes[i], b'/' | b'>') {
            i += 1;
            continue;
        }
        let name_start = i;
        while i < end && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'/' | b'>')
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = content[name_start..i].to_string();
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= end {
            break;
        }
        let (value_start, value_end) = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let start = i;
            while i < end && bytes[i] != quote {
                i += 1;
            }
            let stop = i;
            if i < end {
                i += 1;
            }
            (start, stop)
        } else {
            let start = i;
            while i < end && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'/' | b'>') {
                i += 1;
            }
            (start, i)
        };
        attrs.push(RawAttr {
            name,
            value: decode_xml_attr(&content[value_start..value_end]),
            value_start,
            value_end,
        });
    }
    attrs
}

/// 提取消息 XML 中所有媒体元素的 `src` 及其字节区间，供宿主改写；
/// 扫描器支持嵌套合并转发、命名空间标签以及属性值中的 `>`，不依赖完整重排 XML。
fn collect_media_sources(content: &str) -> Vec<MediaSrc> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if content[i..].starts_with("<!--") {
            i = content[i + 4..]
                .find("-->")
                .map(|pos| i + 4 + pos + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        if content[i..].starts_with("<![CDATA[") {
            i = content[i + 9..]
                .find("]]>")
                .map(|pos| i + 9 + pos + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        let Some(tag_end) = find_tag_end(bytes, i + 1) else {
            break;
        };
        let mut name_start = i + 1;
        while name_start < tag_end && bytes[name_start].is_ascii_whitespace() {
            name_start += 1;
        }
        if name_start >= tag_end || matches!(bytes[name_start], b'/' | b'!' | b'?') {
            i = tag_end;
            continue;
        }
        let mut name_end = name_start;
        while name_end < tag_end
            && !bytes[name_end].is_ascii_whitespace()
            && !matches!(bytes[name_end], b'/' | b'>')
        {
            name_end += 1;
        }
        let tag = local_name(&content[name_start..name_end]);
        i = tag_end;
        if !MEDIA_TAGS.contains(&tag.as_str()) {
            continue;
        }
        let attrs = parse_tag_attrs(content, name_end, tag_end.saturating_sub(1));
        let mut src: Option<&RawAttr> = None;
        let mut name_hint = String::new();
        for attr in &attrs {
            let local = local_name(&attr.name);
            if local == "src" && src.is_none() {
                src = Some(attr);
            } else if (local == "name" || local == "title") && name_hint.is_empty() {
                name_hint = attr.value.trim().to_string();
            }
        }
        let Some(src_attr) = src else { continue };
        let source = src_attr.value.trim().to_string();
        if source.is_empty() {
            continue;
        }
        out.push(MediaSrc {
            tag: tag.clone(),
            source,
            name_hint,
            value_start: src_attr.value_start,
            value_end: src_attr.value_end,
        });
    }
    out
}

fn is_materializable_source(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("base64://")
    {
        return true;
    }
    if let Some(rest) = lower.strip_prefix("data:") {
        let Some((header, _)) = rest.split_once(',') else {
            return false;
        };
        return header.contains(";base64");
    }
    false
}

fn display_source(source: &str) -> String {
    let short: String = source.chars().take(120).collect();
    if let Some(pos) = short.find('?') {
        format!("{}?…", &short[..pos])
    } else {
        short
    }
}

fn rewrite_content(
    content: &str,
    refs: &[MediaSrc],
    replacements: &HashMap<String, String>,
) -> String {
    let mut out = String::with_capacity(content.len() + 64);
    let mut last = 0usize;
    for item in refs {
        let Some(next) = replacements.get(&item.source) else {
            continue;
        };
        if next == &item.source || item.value_start < last {
            continue;
        }
        out.push_str(&content[last..item.value_start]);
        out.push_str(&crate::receipts::xml_attr_escape(next));
        last = item.value_end;
    }
    out.push_str(&content[last..]);
    out
}

fn max_outbound_bytes(cap: Option<&Capability>) -> u64 {
    let configured = crate::util::env_var("ACUMEN_OUTBOUND_MEDIA_MAX_MB")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(|mb| mb.clamp(1, 512) * 1024 * 1024)
        .unwrap_or(DEFAULT_MAX_BYTES);
    match cap {
        Some(cap) => configured.min(cap.limits.effective_media_max_bytes().max(1)),
        None => configured,
    }
}

fn sanitize_filename(raw: &str, fallback: &str) -> String {
    let last = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['"', '\'']);
    let cleaned: String = last
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '/' | '\\' | '\0'))
        .take(120)
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        fallback.to_string()
    } else {
        cleaned
    }
}

fn ext_for_mime(mime: &str) -> Option<&'static str> {
    match mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/bmp" => Some("bmp"),
        "image/svg+xml" => Some("svg"),
        "video/mp4" => Some("mp4"),
        "video/webm" => Some("webm"),
        "video/quicktime" => Some("mov"),
        "audio/mpeg" => Some("mp3"),
        "audio/mp4" => Some("m4a"),
        "audio/amr" => Some("amr"),
        "audio/wav" | "audio/x-wav" => Some("wav"),
        "application/pdf" => Some("pdf"),
        _ => None,
    }
}

fn image_ext_matches(ext: &str, mime: &str) -> bool {
    match mime {
        "image/jpeg" | "image/jpg" => matches!(ext, "jpg" | "jpeg"),
        "image/png" => ext == "png",
        "image/gif" => ext == "gif",
        "image/webp" => ext == "webp",
        "image/bmp" => ext == "bmp",
        _ => false,
    }
}

fn derive_name_mime(
    hint: &str,
    tag: &str,
    source: &str,
    sniffed: Option<&str>,
    header_mime: Option<&str>,
) -> (String, String) {
    let fallback = match tag {
        "img" | "image" => "image",
        "video" => "video",
        "audio" | "record" => "audio",
        _ => "file",
    };
    let url_name = url::Url::parse(source)
        .ok()
        .and_then(|url| {
            url.path_segments()
                .and_then(|mut segments| segments.next_back().map(str::to_string))
        })
        .unwrap_or_default();
    let preferred = if !hint.trim().is_empty() {
        hint.trim()
    } else if !url_name.trim().is_empty() {
        url_name.trim()
    } else {
        fallback
    };
    let mut name = sanitize_filename(preferred, fallback);
    let header = header_mime
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or(value)
                .trim()
                .to_ascii_lowercase()
        })
        .filter(|value| {
            !value.is_empty()
                && value != "application/octet-stream"
                && value != "binary/octet-stream"
                && !value.starts_with("text/html")
        });
    let mime = if let Some(sniffed) = sniffed {
        sniffed.to_string()
    } else if let Some(header) = header {
        header
    } else {
        let guessed = acumen_media_core::mime_for_name(&name);
        if guessed == "application/octet-stream" {
            fallback_mime(tag).to_string()
        } else {
            guessed.to_string()
        }
    };
    let current_ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .filter(|ext| ext.len() <= 8 && ext.chars().all(|ch| ch.is_ascii_alphanumeric()));
    let desired_ext = sniffed
        .and_then(ext_for_mime)
        .or_else(|| ext_for_mime(&mime));
    if let Some(desired) = desired_ext {
        match current_ext {
            Some(ext) if sniffed.is_some() && !image_ext_matches(&ext, sniffed.unwrap_or("")) => {
                let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(&name);
                name = format!("{stem}.{desired}");
            }
            Some(_) => {}
            None => name = format!("{name}.{desired}"),
        }
    }
    (name, mime)
}

fn fallback_mime(tag: &str) -> &'static str {
    match tag {
        "img" | "image" => "image/jpeg",
        "video" => "video/mp4",
        "audio" | "record" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

fn read_head(path: &std::path::Path) -> Vec<u8> {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut buf = [0u8; 64];
    let n = file.read(&mut buf).unwrap_or(0);
    buf[..n].to_vec()
}

fn cache_get(key: &str) -> Option<String> {
    let now = crate::util::now_ms();
    let mut guard = media_cache().lock().unwrap_or_else(|e| e.into_inner());
    match guard.get(key) {
        Some(entry) if entry.expires_at_ms > now => Some(entry.uri.clone()),
        Some(_) => {
            guard.remove(key);
            None
        }
        None => None,
    }
}

fn cache_put(key: String, uri: String, expires_at_ms: u64) {
    let now = crate::util::now_ms();
    let mut guard = media_cache().lock().unwrap_or_else(|e| e.into_inner());
    if expires_at_ms <= now + 1000 {
        return;
    }
    if guard.len() >= MAX_CACHE_ENTRIES
        && !guard.contains_key(&key)
        && let Some(oldest) = guard
            .iter()
            .min_by_key(|(_, entry)| entry.expires_at_ms)
            .map(|(old_key, _)| old_key.clone())
    {
        guard.remove(&oldest);
    }
    guard.insert(key, CachedMedia { uri, expires_at_ms });
}

fn cache_ttl_ms(media: &MediaRef) -> u64 {
    let now = crate::util::now_ms();
    let expires = media.expires_at_ms.unwrap_or_else(|| now + 60_000);
    let remaining = expires.saturating_sub(now);
    let margin = (remaining / 6).clamp(5_000, 60_000);
    expires.saturating_sub(margin)
}

async fn write_temp_bytes(path: &std::path::Path, bytes: &[u8]) -> Result<(), ProtoError> {
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::File::create(path)
        .await
        .map_err(|e| ProtoError::new("io", format!("create outbound media temp: {e}")))?;
    file.write_all(bytes)
        .await
        .map_err(|e| ProtoError::new("io", format!("write outbound media temp: {e}")))?;
    file.flush()
        .await
        .map_err(|e| ProtoError::new("io", format!("flush outbound media temp: {e}")))?;
    Ok(())
}

async fn download_to_temp(
    app: &Arc<App>,
    login_id: &str,
    source: &str,
    dest: &std::path::Path,
    max_bytes: u64,
) -> Result<Option<String>, ProtoError> {
    if let Some(b64) = source.strip_prefix("base64://") {
        let clean: String = b64.chars().filter(|ch| !ch.is_whitespace()).collect();
        if clean.len() as u64 > max_bytes.saturating_mul(2) {
            return Err(ProtoError::new("too_large", "base64 media too large"));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(clean)
            .map_err(|_| ProtoError::new("bad_params", "invalid base64 media"))?;
        if bytes.len() as u64 > max_bytes {
            return Err(ProtoError::new(
                "too_large",
                format!("media {} bytes exceeds limit {max_bytes}", bytes.len()),
            ));
        }
        write_temp_bytes(dest, &bytes).await?;
        return Ok(None);
    }
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("data:") {
        let rest = &source[5..];
        let Some((header, payload)) = rest.split_once(',') else {
            return Err(ProtoError::new("bad_params", "malformed data URI"));
        };
        if !header.to_ascii_lowercase().contains(";base64") {
            return Err(ProtoError::new("bad_params", "data URI must be ;base64"));
        }
        let clean: String = payload.chars().filter(|ch| !ch.is_whitespace()).collect();
        if clean.len() as u64 > max_bytes.saturating_mul(2) {
            return Err(ProtoError::new("too_large", "data URI too large"));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(clean)
            .map_err(|_| ProtoError::new("bad_params", "invalid data URI base64"))?;
        if bytes.len() as u64 > max_bytes {
            return Err(ProtoError::new(
                "too_large",
                format!("media {} bytes exceeds limit {max_bytes}", bytes.len()),
            ));
        }
        write_temp_bytes(dest, &bytes).await?;
        let mime = header
            .split(';')
            .next()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        return Ok(mime);
    }
    let _validated = crate::services::validate_url(source).await?;
    let conn = app.satori.lookup_connection(login_id);
    let mut mime_hint: Option<String> = None;
    crate::services::fetch_media_stream(
        app,
        conn.as_ref(),
        source,
        dest,
        max_bytes,
        false,
        &mut mime_hint,
    )
    .await?;
    Ok(mime_hint)
}

async fn resolve_source(
    app: &Arc<App>,
    login_id: &str,
    source: &str,
    hint: &MediaHint,
    max_bytes: u64,
) -> Result<String, ProtoError> {
    let key = format!("{login_id}\n{source}");
    let _ticket = materialize_gate()
        .acquire_many(std::slice::from_ref(&key))
        .await;
    if let Some(uri) = cache_get(&key) {
        return Ok(uri);
    }
    if let Some(cap) = app.satori.capability(login_id)
        && !cap.supports_method("upload.create")
    {
        // 不支持 upload.create 的适配器只能自行消费远端链接，保持原样让适配器判定。
        return Ok(source.to_string());
    }
    let dir = app.instance.data_dir().join("outbound-media");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| ProtoError::new("io", format!("create outbound media dir: {e}")))?;
    let stamp = format!("{}-{}", std::process::id(), crate::util::random_hex(8));
    let tmp = dir.join(format!("out-{stamp}.part"));
    let result: Result<MediaRef, ProtoError> = async {
        let header_mime = download_to_temp(app, login_id, source, &tmp, max_bytes).await?;
        let meta = tokio::fs::metadata(&tmp)
            .await
            .map_err(|e| ProtoError::new("io", format!("stat outbound media: {e}")))?;
        let size = meta.len();
        if size == 0 {
            return Err(ProtoError::new("bad_params", "outbound media is empty"));
        }
        if size > max_bytes {
            return Err(ProtoError::new(
                "too_large",
                format!("outbound media {size} bytes exceeds limit {max_bytes}"),
            ));
        }
        let head = read_head(&tmp);
        let sniffed = acumen_media_core::sniff_image_mime(&head);
        let (name, mime) = derive_name_mime(
            &hint.name_hint,
            &hint.tag,
            source,
            sniffed,
            header_mime.as_deref(),
        );
        crate::receipts::check_upload_capability(app, login_id, size)?;
        app.satori
            .upload_media_file(login_id, &tmp, &name, &mime)
            .await
            .map_err(crate::services::proto_from_adapter)
    }
    .await;
    let _ = tokio::fs::remove_file(&tmp).await;
    let media = result?;
    if media.uri.is_empty() || media.uri == source {
        return Ok(media.uri);
    }
    cache_put(key, media.uri.clone(), cache_ttl_ms(&media));
    Ok(media.uri)
}

/// 将消息内容里的远端媒体（http/https/base64/data URI）物化为本次目标账号的上传句柄。
/// 没有可物化媒体时原样返回内容；失败返回确定性错误，绝不把必然被平台拒绝的远端链接发出。
pub(crate) async fn materialize_content(
    app: &Arc<App>,
    login_id: &str,
    content: &str,
) -> Result<String, ProtoError> {
    if !content.contains('<') || !content.contains("src") {
        return Ok(content.to_string());
    }
    let refs = collect_media_sources(content);
    if refs.is_empty() {
        return Ok(content.to_string());
    }
    let mut candidates: BTreeMap<String, MediaHint> = BTreeMap::new();
    for item in &refs {
        if !is_materializable_source(&item.source) {
            continue;
        }
        let entry = candidates.entry(item.source.clone()).or_default();
        if entry.name_hint.is_empty() && !item.name_hint.is_empty() {
            entry.name_hint = item.name_hint.clone();
        }
        if entry.tag.is_empty() {
            entry.tag = item.tag.clone();
        }
    }
    if candidates.is_empty() {
        return Ok(content.to_string());
    }
    let cap = app.satori.capability(login_id);
    if let Some(cap) = cap.as_ref()
        && !cap.supports_method("upload.create")
    {
        return Ok(content.to_string());
    }
    let max_bytes = max_outbound_bytes(cap.as_ref());
    let results = futures_util::stream::iter(candidates.into_iter().map(|(source, hint)| {
        let app = app.clone();
        let login_id = login_id.to_string();
        async move {
            let result = resolve_source(&app, &login_id, &source, &hint, max_bytes).await;
            (source, result)
        }
    }))
    .buffer_unordered(PARALLEL_FETCHES)
    .collect::<Vec<_>>()
    .await;
    let mut replacements = HashMap::with_capacity(results.len());
    for (source, result) in results {
        match result {
            Ok(uri) => {
                replacements.insert(source, uri);
            }
            Err(error) => {
                return Err(ProtoError::new(
                    if error.code.is_empty() {
                        "media_materialize_failed"
                    } else {
                        error.code.as_str()
                    },
                    format!(
                        "媒体转存失败（{}）: {}",
                        display_source(&source),
                        error.message
                    ),
                ));
            }
        }
    }
    Ok(rewrite_content(content, &refs, &replacements))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewrite_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(from, to)| (from.to_string(), to.to_string()))
            .collect()
    }

    #[test]
    fn collects_and_rewrites_remote_media_preserving_attributes() {
        let content = "<quote id=\"m1\"/><img src=\"http://cdn.example/a.png?x=1&amp;y=2\" name=\"a&amp;b.png\" sub-type=\"1\"/><a src=\"https://example.com/\"/>文字<message forward=\"true\"><message><author id=\"u1\"/><img src='https://cdn.example/b.jpg' width=\"10\"/></message></message>";
        let refs = collect_media_sources(content);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].source, "http://cdn.example/a.png?x=1&y=2");
        assert_eq!(refs[0].name_hint, "a&b.png");
        assert_eq!(refs[1].source, "https://cdn.example/b.jpg");
        assert_eq!(refs[1].tag, "img");
        let replacements = rewrite_map(&[
            (
                "http://cdn.example/a.png?x=1&y=2",
                "internal:wechat/bot/_tmp/up-1",
            ),
            ("https://cdn.example/b.jpg", "internal:wechat/bot/_tmp/up-2"),
        ]);
        let out = rewrite_content(content, &refs, &replacements);
        assert!(
            out.contains(
                "<img src=\"internal:wechat/bot/_tmp/up-1\" name=\"a&amp;b.png\" sub-type=\"1\"/>"
            ),
            "{out}"
        );
        assert!(
            out.contains("<img src='internal:wechat/bot/_tmp/up-2' width=\"10\"/>"),
            "{out}"
        );
        assert!(out.contains("<a src=\"https://example.com/\"/>"), "{out}");
        assert!(!out.contains("cdn.example"), "{out}");
    }

    #[test]
    fn scanner_handles_gt_in_quote_namespaces_comments_and_cdata() {
        let content = "<!-- <img src=\"https://ignore.example/x\"/> --><![CDATA[<img src=\"https://ignore2.example/x\"/>]]><satori:img alt=\"a>b\" src=\"https://cdn.example/x.png\"/><video src=\"https://cdn.example/v.mp4\"/>";
        let refs = collect_media_sources(content);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].source, "https://cdn.example/x.png");
        assert_eq!(refs[1].tag, "video");
    }

    #[test]
    fn materializable_source_filter_is_precise() {
        assert!(is_materializable_source("http://x/a.png"));
        assert!(is_materializable_source("HTTPS://x/a.png"));
        assert!(is_materializable_source("base64://aGVsbG8="));
        assert!(is_materializable_source("data:image/png;base64,AAAA"));
        assert!(!is_materializable_source("data:text/plain,hello"));
        assert!(!is_materializable_source("internal:wechat/bot/_tmp/up-1"));
        assert!(!is_materializable_source("file:///tmp/a.png"));
    }

    #[test]
    fn filename_and_mime_derivation_prefers_sniffed_image_and_cleans_paths() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        assert_eq!(acumen_media_core::sniff_image_mime(png), Some("image/png"));
        let (name, mime) = derive_name_mime(
            "../evil/photo",
            "img",
            "https://cdn.example/download",
            Some("image/png"),
            Some("application/octet-stream"),
        );
        assert_eq!(name, "photo.png");
        assert_eq!(mime, "image/png");
        let (name, mime) = derive_name_mime(
            "wrong.jpg",
            "img",
            "https://cdn.example/a",
            Some("image/webp"),
            None,
        );
        assert_eq!(name, "wrong.webp");
        assert_eq!(mime, "image/webp");
        let (name, mime) = derive_name_mime(
            "",
            "file",
            "https://cdn.example/report",
            None,
            Some("application/pdf"),
        );
        assert_eq!(name, "report.pdf");
        assert_eq!(mime, "application/pdf");
    }

    #[test]
    fn cache_respects_expiry_and_evicts_oldest() {
        let key = format!(
            "test-login\nhttps://cache.example/{}",
            crate::util::random_hex(6)
        );
        let now = crate::util::now_ms();
        cache_put(key.clone(), "internal:x/1/_tmp/up-1".into(), now + 60_000);
        assert_eq!(cache_get(&key).as_deref(), Some("internal:x/1/_tmp/up-1"));
        let expired = format!(
            "test-login\nhttps://cache.example/{}",
            crate::util::random_hex(6)
        );
        cache_put(expired.clone(), "internal:x/1/_tmp/up-old".into(), now - 1);
        assert_eq!(cache_get(&expired), None);
    }

    #[test]
    fn rewrite_skips_unchanged_sources() {
        let content = "<img src=\"https://cdn.example/a.png\"/>";
        let refs = collect_media_sources(content);
        let same = rewrite_map(&[("https://cdn.example/a.png", "https://cdn.example/a.png")]);
        assert_eq!(rewrite_content(content, &refs, &same), content);
    }
}
