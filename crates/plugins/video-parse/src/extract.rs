use crate::links;
use regex::Regex;
use std::sync::LazyLock;
use serde_json::Value;

static URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[A-Za-z0-9\-._~:/?#\[\]@!$&'()*+,;=%]+"#).unwrap());
static BARE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:^|[^A-Za-z0-9@._/:-])((?:[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?\.)+[A-Za-z]{2,}(?::\d+)?/[A-Za-z0-9\-._~:/?#\[\]@!$&'()*+,;=%]+)"#).unwrap()
});

fn trim_tail(url: &str) -> &str {
    let mut end = url.len();
    while end > 0 {
        let keep = match url.as_bytes()[end - 1] {
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b'\'' | b'"' => false,
            b')' => {
                let open = url[..end].bytes().filter(|b| *b == b'(').count();
                let close = url[..end].bytes().filter(|b| *b == b')').count();
                open >= close
            }
            b']' => {
                let open = url[..end].bytes().filter(|b| *b == b'[').count();
                let close = url[..end].bytes().filter(|b| *b == b']').count();
                open >= close
            }
            b'[' => {
                let open = url[..end].bytes().filter(|b| *b == b'[').count();
                let close = url[..end].bytes().filter(|b| *b == b']').count();
                open <= close
            }
            _ => true,
        };
        if keep { break; }
        end -= 1;
    }
    &url[..end]
}

pub fn find_video_urls(text: &str) -> Vec<String> {
    let mut urls: Vec<String> = URL_RE.find_iter(text).map(|m| trim_tail(m.as_str()).to_string()).collect();
    for caps in BARE_RE.captures_iter(text) {
        if let Some(matched) = caps.get(1) {
            let candidate = trim_tail(matched.as_str());
            if let Some(url) = links::normalize_video_link(candidate) {
                if !urls.iter().any(|seen| seen == &url) {
                    urls.push(url);
                }
            }
        }
    }
    urls
}

fn nested_str(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(key)?;
    }
    current.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

fn search_card_key(value: &Value, key: &str, depth: usize) -> Option<String> {
    if depth > 6 { return None; }
    let object = value.as_object()?;
    if let Some(found) = object.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        return Some(found.to_string());
    }
    object.values().find_map(|child| search_card_key(child, key, depth + 1))
}

fn search_video_value(value: &Value, depth: usize) -> Option<String> {
    if depth > 8 { return None; }
    if let Some(text) = value.as_str() {
        let text = text.trim();
        if text.is_empty() || text.len() > 4096 { return None; }
        if let Some(url) = links::normalize_video_link(text) { return Some(url); }
        return find_video_urls(text).into_iter().next();
    }
    if let Some(array) = value.as_array() {
        return array.iter().find_map(|child| search_video_value(child, depth + 1));
    }
    let object = value.as_object()?;
    object.values().find_map(|child| search_video_value(child, depth + 1))
}

fn normalize_card_url(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with("http://") || raw.starts_with("https://") { return raw.to_owned(); }
    if raw.starts_with("//") { return format!("https:{raw}"); }
    format!("https://{raw}")
}

pub fn card_target_url(payload: &str) -> Option<String> {
    const PATHS: &[&[&str]] = &[
        &["meta", "detail_1", "qqdocurl"], &["meta", "detail", "qqdocurl"],
        &["meta", "news", "qqdocurl"], &["meta", "miniapp", "qqdocurl"],
        &["meta", "detail_1", "jumpUrl"], &["meta", "detail", "jumpUrl"],
        &["meta", "news", "jumpUrl"], &["meta", "miniapp", "jumpUrl"],
        &["qqdocurl"], &["jumpUrl"],
    ];
    let Ok(value) = serde_json::from_str::<Value>(payload) else {
        let cleaned = payload.replace("\\/", "/").replace("&amp;", "&");
        return find_video_urls(&cleaned).into_iter().next();
    };
    if let Some(url) = PATHS.iter().find_map(|path| nested_str(&value, path))
        .or_else(|| ["qqdocurl", "jumpUrl"].iter().find_map(|key| search_card_key(&value, key, 0)))
    {
        return Some(normalize_card_url(&url));
    }
    search_video_value(&value, 0)
}

fn part_urls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for url in find_video_urls(text) {
        if links::normalize_video_link(&url).is_some() || url.contains("http") {
            // keep only URLs that route (invalid routes are filtered later)
            out.push(url);
        }
    }
    out
}

pub fn message_links(event_text: &str, segments: &Value) -> Vec<String> {
    let mut links_out: Vec<String> = Vec::new();
    let mut push = |url: String| {
        if !links_out.iter().any(|seen| seen == &url) { links_out.push(url); }
    };
    let mut has_segments = false;
    if let Some(items) = segments.as_array() {
        has_segments = true;
        for seg in items {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data");
            match kind {
                "json" | "lightapp" | "ark" | "xml" => {
                    if let Some(data) = data {
                        let payload = data.get("data").and_then(Value::as_str)
                            .or_else(|| data.get("content").and_then(Value::as_str))
                            .or_else(|| data.get("xml").and_then(Value::as_str))
                            .unwrap_or("");
                        if let Some(url) = card_target_url(payload) { push(url); }
                    }
                }
                "text" => {
                    if let Some(text) = data.and_then(|d| d.get("text")).and_then(Value::as_str) {
                        for url in part_urls(text) { push(url); }
                    }
                }
                _ => {}
            }
        }
    }
    if !has_segments {
        for url in find_video_urls(event_text) { push(url); }
    }
    links_out
}
