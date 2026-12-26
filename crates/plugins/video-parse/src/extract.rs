use crate::links;
use serde_json::Value;

pub fn find_video_urls(text: &str) -> Vec<String> {
    links::find_video_urls(text)
}

pub fn card_target_url(payload: &str) -> Option<String> {
    links::card_payload_urls(payload).into_iter().next()
}

fn push_unique(out: &mut Vec<String>, url: String) {
    if !out.iter().any(|seen| seen == &url) {
        out.push(url);
    }
}

pub fn message_links(event_text: &str, segments: &Value) -> Vec<String> {
    let mut links_out: Vec<String> = Vec::new();
    let mut has_segments = false;
    if let Some(items) = segments.as_array() {
        has_segments = true;
        for seg in items {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            if links::is_card_segment_type(kind) || matches!(kind, "link" | "url") {
                for url in links::segment_urls(seg) {
                    push_unique(&mut links_out, url);
                }
            } else if kind == "text" {
                if let Some(text) = seg.pointer("/data/text").and_then(Value::as_str) {
                    for url in find_video_urls(text) {
                        push_unique(&mut links_out, url);
                    }
                }
            } else if kind == "forward" {
                // 合并转发若内联了子消息 XML（部分适配器），先把其中可见链接收进来；
                // 原生 QQ 合并转发由宿主 forward_read 服务异步展开。
                if let Some(text) = seg.pointer("/data/content").and_then(Value::as_str) {
                    for url in links::extract_http_urls(text) {
                        push_unique(&mut links_out, url);
                    }
                }
            }
        }
    }
    if !has_segments || links_out.is_empty() {
        if !event_text.is_empty() {
            for url in find_video_urls(event_text) {
                push_unique(&mut links_out, url);
            }
        }
    }
    links_out
}

/// 消息段里第一个合并转发的定位信息（原生 QQ 合并转发只有 id；内核路径需要父消息 ID）。
pub fn forward_source(segments: &Value) -> Option<Value> {
    let items = segments.as_array()?;
    for seg in items {
        if seg.get("type").and_then(Value::as_str) == Some("forward") {
            let data = seg.get("data");
            let id = data
                .and_then(|d| d.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !id.is_empty() {
                return Some(serde_json::json!({
                    "id": id,
                    "content": data.and_then(|d| d.get("content")).and_then(Value::as_str).unwrap_or(""),
                }));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn card_payload_with_xml_escaped_json_yields_video_link_first() {
        let payload = "{\n  &quot;meta&quot;: {\n    &quot;detail_1&quot;: {\n      &quot;preview&quot;: &quot;https:\\/\\/pic.example\\/p.jpg&quot;,\n      &quot;qqdocurl&quot;: &quot;https:\\/\\/b23.tv\\/VmG72ac?share_source=qq&amp;bbid=X&quot;\n    }\n  }\n}";
        let url = card_target_url(payload);
        // 原始转义载荷走兜底：先实体反转义，再取 qqdocurl，不把 &quot; 吞进链接。
        assert_eq!(
            url.as_deref(),
            Some("https://b23.tv/VmG72ac?share_source=qq&bbid=X")
        );
        let unescaped = links::unescape_xml(payload);
        assert_eq!(
            card_target_url(&unescaped).as_deref(),
            Some("https://b23.tv/VmG72ac?share_source=qq&bbid=X")
        );
        let seg = json!({"type": "json", "data": {"data": unescaped}});
        let urls = message_links("", &json!([seg]));
        assert_eq!(urls, vec!["https://b23.tv/VmG72ac?share_source=qq&bbid=X"]);
    }

    #[test]
    fn plain_text_and_segments_share_bare_link_tokens() {
        let urls = message_links("看看 b23.tv/6VRU27s 和 https://example.org/x", &json!([]));
        assert!(
            urls.iter()
                .any(|u| u.contains("b23.tv/6VRU27s") || u == "https://b23.tv/6VRU27s"),
            "{urls:?}"
        );
        assert!(
            urls.iter().any(|u| u == "https://example.org/x"),
            "{urls:?}"
        );
    }
}
