//! Satori XML 消息内容解析：标准化段类型、属性名与引用目标。

use quick_xml::Reader as XmlReader;
use quick_xml::events::Event as XmlEvent;
use serde_json::{Value, json};

fn extract_text(content: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in content.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\u{22}")
        .replace("&#39;", "\u{27}")
}

/// Satori element tag names that capability snapshots can meaningfully advertise.  Arbitrary
/// angle-bracketed text (for example a command placeholder like `<账号>`) is not an element and
/// must never be rejected by capability prechecks.
pub fn is_known_element(raw: &str) -> bool {
    matches!(
        raw,
        "text"
            | "at"
            | "a"
            | "br"
            | "p"
            | "sharp"
            | "quote"
            | "img"
            | "image"
            | "audio"
            | "video"
            | "file"
            | "face"
            | "mface"
            | "emoji"
            | "button"
            | "forward"
            | "message"
            | "json"
            | "lightapp"
            | "xml"
            | "ark"
            | "link"
            | "url"
            | "record"
            | "unknown"
    )
}

fn xml_local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or("").to_ascii_lowercase()
}

fn xml_attrs(e: &quick_xml::events::BytesStart<'_>) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for attr in e.attributes().flatten() {
        let key = xml_local(attr.key.as_ref());
        // XML 属性值按规范必须反转义：QQ 卡片是 <satori-qq:json data="{&quot;meta&quot;:...}"/>，
        // 不反转义会把 &quot; 留在 JSON 里，下游解析失败并把预览图当链接。
        let value = attr
            .unescape_value()
            .map(|value| value.into_owned())
            .unwrap_or_else(|_| attr.value.to_string());
        out.insert(key, value);
    }
    out
}

fn push_text_segment(segments: &mut Vec<Value>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = segments.last_mut() {
        if last.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(slot) = last
                .pointer_mut("/data/text")
                .and_then(|v| v.as_str())
                .map(str::to_string)
            {
                let mut merged = slot;
                merged.push_str(text);
                last["data"]["text"] = json!(merged);
                return;
            }
        }
    }
    segments.push(json!({"type": "text", "data": {"text": text}}));
}

/// Satori XML 方言会把布尔属性写成裸属性（如 <message forward id="..."/>），
/// 标准 XML 解析器要求属性必须有值；先在标签内规范化，引号里的内容原样保留。
fn normalize_satori_xml(content: &str) -> String {
    if !content.contains('<') {
        return content.to_string();
    }
    let chars: Vec<char> = content.chars().collect();
    let mut out = String::with_capacity(content.len() + 16);
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '<' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        if i + 1 < chars.len() && matches!(chars[i + 1], '/' | '!' | '?') {
            while i < chars.len() {
                out.push(chars[i]);
                let done = chars[i] == '>';
                i += 1;
                if done {
                    break;
                }
            }
            continue;
        }
        out.push('<');
        i += 1;
        while i < chars.len() && !chars[i].is_whitespace() && !matches!(chars[i], '>' | '/') {
            out.push(chars[i]);
            i += 1;
        }
        loop {
            while i < chars.len() && chars[i].is_whitespace() {
                out.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                break;
            }
            if chars[i] == '>' {
                out.push('>');
                i += 1;
                break;
            }
            if chars[i] == '/' {
                out.push('/');
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len()
                && !chars[i].is_whitespace()
                && !matches!(chars[i], '=' | '/' | '>')
            {
                i += 1;
            }
            if i == start {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            for ch in &chars[start..i] {
                out.push(*ch);
            }
            let mut gap = String::new();
            while i < chars.len() && chars[i].is_whitespace() {
                gap.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == '=' {
                out.push_str(&gap);
                out.push('=');
                i += 1;
                while i < chars.len() && chars[i].is_whitespace() {
                    out.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() && matches!(chars[i], '"' | '\'') {
                    let quote = chars[i];
                    out.push(quote);
                    i += 1;
                    while i < chars.len() {
                        let ch = chars[i];
                        out.push(ch);
                        i += 1;
                        if ch == quote {
                            break;
                        }
                    }
                } else {
                    while i < chars.len()
                        && !chars[i].is_whitespace()
                        && !matches!(chars[i], '>' | '/')
                    {
                        out.push(chars[i]);
                        i += 1;
                    }
                }
            } else {
                out.push_str("=\"true\"");
                out.push_str(&gap);
            }
        }
    }
    out
}

fn snake_attr_key(key: &str) -> String {
    let mut out = String::new();
    let mut prev_lower_or_digit = false;
    for ch in key.chars() {
        if matches!(ch, '-' | '_' | ' ') {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            prev_lower_or_digit = false;
        } else if ch.is_ascii_uppercase() {
            if prev_lower_or_digit && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_lower_or_digit = false;
        } else {
            out.push(ch.to_ascii_lowercase());
            prev_lower_or_digit = ch.is_ascii_alphanumeric();
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn attr_value_for_key(key: &str, raw: &str) -> Value {
    // 媒体尺寸/类型这类字段给数字，其余保留字符串，避免插件按字符串读时丢精度或类型错。
    if matches!(
        key,
        "sub_type" | "file_size" | "width" | "height" | "duration" | "size"
    ) {
        if let Ok(n) = raw.trim().parse::<i64>() {
            return json!(n);
        }
    }
    json!(raw)
}

fn normalized_attrs(
    attrs: &std::collections::HashMap<String, String>,
) -> serde_json::Map<String, Value> {
    let mut data = serde_json::Map::new();
    for (key, value) in attrs {
        let normalized = snake_attr_key(key);
        if normalized.is_empty() {
            continue;
        }
        data.insert(normalized.clone(), attr_value_for_key(&normalized, value));
    }
    data
}

fn string_attr(data: &mut serde_json::Map<String, Value>, key: &str, fallback: &str) {
    let value = data
        .get(key)
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| fallback.to_string());
    data.insert(key.to_string(), json!(value));
}

/// 把 Satori 消息 XML 解析成纯文本、结构化消息段与引用目标。
/// 解析失败时退回旧的去标签文本，保证任何外来内容都不会丢。
/// Escape literal user text for the Satori element-string wire format. Used by the plain-text
/// send path so snippet text like `<img ...>` or `<b>` can never be mistaken for real elements.
pub fn escape_plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn parse_content(content: &str) -> (String, Value, Option<String>) {
    if content.trim().is_empty() {
        return (String::new(), json!([]), None);
    }
    let normalized = normalize_satori_xml(content);
    let mut reader = XmlReader::from_str(&normalized);
    reader.config_mut().trim_text(false);
    let mut text = String::new();
    let mut segments: Vec<Value> = Vec::new();
    let mut reply_to: Option<String> = None;
    let mut forward_depth = 0usize;
    loop {
        let (start, is_empty) = match reader.read_event() {
            Ok(XmlEvent::Start(e)) => (e, false),
            Ok(XmlEvent::Empty(e)) => (e, true),
            Ok(XmlEvent::End(e)) => {
                if forward_depth > 0 && xml_local(e.name().as_ref()) == "message" {
                    forward_depth -= 1;
                }
                continue;
            }
            Ok(XmlEvent::Text(e)) => {
                let raw = e.into_inner();
                let decoded = quick_xml::escape::unescape(raw.as_ref())
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| raw.as_ref().to_string());
                text.push_str(&decoded);
                if forward_depth == 0 {
                    push_text_segment(&mut segments, &decoded);
                }
                continue;
            }
            Ok(XmlEvent::CData(e)) => {
                let decoded = e.into_inner().as_ref().to_string();
                text.push_str(&decoded);
                if forward_depth == 0 {
                    push_text_segment(&mut segments, &decoded);
                }
                continue;
            }
            Ok(XmlEvent::GeneralRef(r)) => {
                let name = r.into_inner().as_ref().to_string();
                let value = if let Some(number) = name.strip_prefix("#x") {
                    u32::from_str_radix(number, 16)
                        .ok()
                        .and_then(char::from_u32)
                } else if let Some(number) = name.strip_prefix('#') {
                    number.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    quick_xml::escape::resolve_xml_entity(&name).and_then(|v| v.chars().next())
                }
                .map(|c| c.to_string())
                .unwrap_or_else(|| format!("&{name};"));
                text.push_str(&value);
                if forward_depth == 0 {
                    push_text_segment(&mut segments, &value);
                }
                continue;
            }
            Ok(XmlEvent::Eof) => break,
            Err(_) => {
                let plain = extract_text(content);
                let segments = if plain.is_empty() {
                    json!([])
                } else {
                    json!([{"type": "text", "data": {"text": plain}}])
                };
                return (plain, segments, None);
            }
            _ => continue,
        };
        let name = xml_local(start.name().as_ref());
        let attrs = xml_attrs(&start);
        if name == "message" {
            let is_forward = attrs
                .get("forward")
                .is_some_and(|v| !matches!(v.as_str(), "false" | "0"));
            if forward_depth > 0 {
                // A nested <message> is one node of the forward card. It is not a top-level
                // element and must not be counted or capability-checked on its own.
                if !is_empty {
                    forward_depth += 1;
                }
                continue;
            }
            if is_forward {
                // Satori 的合并转发是 <message forward ...>；它和消息根标签同名，只看名字会被
                // 当成根节点丢掉。整张卡片对能力预检而言是单个 `message` 元素。
                let data: serde_json::Map<String, Value> =
                    attrs.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                segments.push(json!({"type": "forward", "data": data}));
                if !is_empty {
                    forward_depth = 1;
                }
            }
            continue;
        }
        if forward_depth > 0 {
            // Nested <author>, <img>, text segments are internal parts of the forward card.
            continue;
        }
        match name.as_str() {
            "root" => {}
            "at" => {
                let mut data = normalized_attrs(&attrs);
                string_attr(&mut data, "id", "");
                string_attr(&mut data, "name", "");
                let id = data
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if id.eq_ignore_ascii_case("all") && !data.contains_key("type") {
                    data.insert("type".into(), json!("all"));
                }
                segments.push(json!({"type": "at", "data": data}));
            }
            "img" | "image" => {
                let mut data = normalized_attrs(&attrs);
                string_attr(&mut data, "src", "");
                string_attr(&mut data, "file", "");
                segments.push(json!({"type": "image", "data": data}));
            }
            "file" => {
                let mut data = normalized_attrs(&attrs);
                string_attr(&mut data, "src", "");
                string_attr(&mut data, "name", "");
                if let Some(raw) = attrs.get("size") {
                    if let Ok(n) = raw.parse::<u64>() {
                        data.insert("size".into(), json!(n));
                    }
                } else if let Some(raw) =
                    attrs.get("file-size").or_else(|| attrs.get("file_size"))
                {
                    if let Ok(n) = raw.parse::<u64>() {
                        data.insert("size".into(), json!(n));
                    }
                }
                segments.push(json!({"type": "file", "data": data}));
            }
            "audio" | "video" | "face" | "emoji" | "button" => {
                let mut data = normalized_attrs(&attrs);
                let kind = if name == "emoji" {
                    "face"
                } else {
                    name.as_str()
                };
                if kind == "face" {
                    string_attr(&mut data, "id", "");
                }
                segments.push(json!({"type": kind, "data": data}));
            }
            "quote" => {
                let id = attrs.get("id").cloned().unwrap_or_default();
                if !id.is_empty() {
                    reply_to = Some(id.clone());
                }
                segments.push(json!({"type": "quote", "data": {"id": id}}));
            }
            "forward" => {
                let data: serde_json::Map<String, Value> =
                    attrs.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                segments.push(json!({"type": "forward", "data": data}));
            }
            other => {
                let mut data = normalized_attrs(&attrs);
                if other == "mface" {
                    if data
                        .get("emoji_id")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    {
                        if let Some(id) = data
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            data.insert("emoji_id".into(), json!(id));
                        }
                    }
                    string_attr(&mut data, "emoji_id", "");
                }
                segments.push(json!({"type": other, "data": data}));
            }
        }
    }
    let cleaned = text.trim().to_string();
    (cleaned, Value::Array(segments), reply_to)
}

#[cfg(test)]
mod content_tests {
    use super::*;

    #[test]
    fn escape_plain_text_keeps_literal_markup_as_text() {
        let raw = "a <b>c</b> & <img src=\"x\"/>";
        let escaped = escape_plain_text(raw);
        assert_eq!(escaped, "a &lt;b&gt;c&lt;/b&gt; &amp; &lt;img src=\"x\"/&gt;");
        let (text, segments, _) = parse_content(&escaped);
        assert_eq!(text, raw);
        let arr = segments.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["type"], "text");
    }

    #[test]
    fn parse_content_unescapes_real_miniapp_card_data() {
        // 生产实际收到的形状：属性值里 &quot; 与换行并存，再由下游 serde_json 解析。
        let content = "<satori-qq:json data=\"{\n  &quot;app&quot; : &quot;com.tencent.miniapp_01&quot;,\n  &quot;meta&quot; : {\n    &quot;detail_1&quot; : {\n      &quot;preview&quot; : &quot;https:\\/\\/qq.ugcimg.cn\\/v1\\/preview.jpg&quot;,\n      &quot;title&quot; : &quot;哔哩哔哩&quot;,\n      &quot;qqdocurl&quot; : &quot;https:\\/\\/b23.tv\\/5auXAAj?share_medium=android&amp;share_source=qq&amp;bbid=ABC&quot;\n    }\n  }\n}\"/>";
        let (text, segments, reply) = parse_content(content);
        assert!(text.is_empty(), "text={text}");
        assert!(reply.is_none());
        let seg = &segments.as_array().expect("segments")[0];
        assert_eq!(seg.get("type").and_then(Value::as_str), Some("json"));
        let payload = seg
            .pointer("/data/data")
            .and_then(Value::as_str)
            .expect("raw payload");
        assert!(
            !payload.contains("&quot;"),
            "payload still escaped: {payload}"
        );
        let value: Value = serde_json::from_str(payload).expect("valid json after unescape");
        assert_eq!(
            value
                .pointer("/meta/detail_1/qqdocurl")
                .and_then(Value::as_str),
            Some("https://b23.tv/5auXAAj?share_medium=android&share_source=qq&bbid=ABC")
        );
    }

    #[test]
    fn parse_content_keeps_forward_descriptor_fields() {
        let content = "<message forward id=\"res-1\" content=\"&lt;msg&gt;x&lt;/msg&gt;\" element_type=\"16\"/>";
        let (_, segments, _) = parse_content(content);
        let seg = &segments.as_array().expect("segments")[0];
        assert_eq!(seg.get("type").and_then(Value::as_str), Some("forward"));
        assert_eq!(
            seg.pointer("/data/id").and_then(Value::as_str),
            Some("res-1")
        );
        assert_eq!(
            seg.pointer("/data/content").and_then(Value::as_str),
            Some("<msg>x</msg>")
        );
        assert_eq!(
            seg.pointer("/data/element_type").and_then(Value::as_str),
            Some("16")
        );
    }

    #[test]
    fn parse_content_folds_forward_card_into_single_element() {
        let content = "<message forward=\"true\"><message><author id=\"u1\" name=\"甲\"/><img src=\"https://x/a.png\"/>第一条</message><message><author id=\"u2\" name=\"乙\"/>第二条</message></message>";
        let (text, segments, _) = parse_content(content);
        let arr = segments.as_array().expect("segments");
        assert_eq!(arr.len(), 1, "{segments}");
        assert_eq!(arr[0].get("type").and_then(Value::as_str), Some("forward"));
        assert!(text.contains("第一条") && text.contains("第二条"), "text={text}");
    }

    #[test]
    fn parse_content_normalizes_segment_types_and_snake_case_attrs() {
        let content = "<satori-qq:mface emoji-id=\"2d2be8c4\" emoji-package-id=\"248204\" key=\"fefb\" summary=\"[跳舞]\"/><emoji id=\"14\"/><img src=\"https://x/a.gif\" sub-type=\"1\" summary=\"[动画表情]\" file-size=\"1234\"/><at id=\"all\"/>";
        let (_, segments, _) = parse_content(content);
        let arr = segments.as_array().expect("segments");
        assert_eq!(arr.len(), 4, "{segments}");
        assert_eq!(arr[0].get("type").and_then(Value::as_str), Some("mface"));
        assert_eq!(
            arr[0].pointer("/data/emoji_id").and_then(Value::as_str),
            Some("2d2be8c4")
        );
        assert_eq!(
            arr[0]
                .pointer("/data/emoji_package_id")
                .and_then(Value::as_str),
            Some("248204")
        );
        assert_eq!(
            arr[0].pointer("/data/key").and_then(Value::as_str),
            Some("fefb")
        );
        assert_eq!(arr[1].get("type").and_then(Value::as_str), Some("face"));
        assert_eq!(
            arr[1].pointer("/data/id").and_then(Value::as_str),
            Some("14")
        );
        assert_eq!(arr[2].get("type").and_then(Value::as_str), Some("image"));
        assert_eq!(
            arr[2].pointer("/data/src").and_then(Value::as_str),
            Some("https://x/a.gif")
        );
        assert_eq!(
            arr[2].pointer("/data/sub_type").and_then(Value::as_i64),
            Some(1)
        );
        assert_eq!(
            arr[2].pointer("/data/summary").and_then(Value::as_str),
            Some("[动画表情]")
        );
        assert_eq!(
            arr[2].pointer("/data/file_size").and_then(Value::as_i64),
            Some(1234)
        );
        assert_eq!(
            arr[3].pointer("/data/type").and_then(Value::as_str),
            Some("all")
        );
    }
}
