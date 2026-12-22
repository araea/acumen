use crate::model::{Reply, Rule};
use acumen_sdk::PluginContext;
use chrono::{Datelike, FixedOffset, Timelike};
use serde_json::{json, Value};

pub struct Asker<'a> {
    pub user_id: &'a str,
    pub name: &'a str,
    pub group: Option<&'a str>,
    pub keyword: &'a str,
}

#[derive(Debug)]
enum Piece {
    Text(String),
    At,
    Face(String),
    Image(String),
}

fn now8() -> chrono::DateTime<FixedOffset> {
    let offset = FixedOffset::east_opt(8 * 3600).unwrap();
    chrono::Utc::now().with_timezone(&offset)
}

fn greeting(hour: u32) -> &'static str {
    match hour {
        0..=4 => "夜深了",
        5..=8 => "早上好",
        9..=11 => "上午好",
        12..=13 => "中午好",
        14..=17 => "下午好",
        18..=22 => "晚上好",
        _ => "夜深了",
    }
}

fn value_of(key: &str, asker: &Asker) -> Option<String> {
    match key {
        "name" => Some(asker.name.to_string()),
        "user_id" => Some(asker.user_id.to_string()),
        "keyword" => Some(asker.keyword.to_string()),
        "group_id" => Some(asker.group.unwrap_or("").to_string()),
        "group" => Some(asker.group.unwrap_or("").to_string()),
        "time" => Some(now8().format("%H:%M").to_string()),
        "date" => Some(format!("{} 月 {} 日", now8().month(), now8().day())),
        "weekday" => Some(format!("星期{}", ["一","二","三","四","五","六","日"][now8().weekday().num_days_from_monday() as usize])),
        "greeting" => Some(greeting(now8().hour()).to_string()),
        _ => None,
    }
}

fn parse_into(template: &str, asker: &Asker, out: &mut Vec<Piece>) {
    let mut text = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        text.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            text.push('{');
            rest = after;
            continue;
        };
        let inner = &after[..close];
        rest = &after[close + 1..];
        if inner == "at" {
            if !text.is_empty() { out.push(Piece::Text(std::mem::take(&mut text))); }
            out.push(Piece::At);
        } else if let Some(id) = inner.strip_prefix("face:") {
            if !text.is_empty() { out.push(Piece::Text(std::mem::take(&mut text))); }
            out.push(Piece::Face(id.trim().to_string()));
        } else if let Some(src) = inner.strip_prefix("image:") {
            if !text.is_empty() { out.push(Piece::Text(std::mem::take(&mut text))); }
            out.push(Piece::Image(src.trim().to_string()));
        } else if inner.contains('|') {
            let choices: Vec<&str> = inner.split('|').collect();
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as usize).unwrap_or(0);
            let chosen = choices[nanos % choices.len()];
            parse_into(chosen, asker, out);
        } else if let Some(v) = value_of(inner, asker) {
            text.push_str(&v);
        } else {
            text.push('{');
            text.push_str(inner);
            text.push('}');
        }
    }
    text.push_str(rest);
    if !text.is_empty() { out.push(Piece::Text(text)); }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn mime_for(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.ends_with(".png") { "image/png" }
    else if lower.ends_with(".gif") { "image/gif" }
    else if lower.ends_with(".webp") { "image/webp" }
    else { "image/jpeg" }
}

fn ext_for(url: &str) -> &'static str {
    let path = url.split('?').next().unwrap_or(url);
    let lower = path.to_lowercase();
    if lower.ends_with(".png") { "png" }
    else if lower.ends_with(".gif") { "gif" }
    else if lower.ends_with(".webp") { "webp" }
    else if lower.ends_with(".jpeg") || lower.ends_with(".jpg") { "jpg" }
    else { "jpg" }
}

fn safe_rel(path: &str) -> bool {
    !path.is_empty() && !path.starts_with('/') && !path.contains("..") && !path.contains('\\')
}

async fn send_one(ctx: &PluginContext, template: &str, asker: &Asker<'_>, quote: Option<&str>) -> bool {
    let mut pieces = Vec::new();
    parse_into(template, asker, &mut pieces);
    let mut xml = String::new();
    let mut plain = String::new();
    let mut need_xml = false;
    let mut images: Vec<String> = Vec::new();
    for piece in &pieces {
        match piece {
            Piece::Text(t) => { xml.push_str(&xml_escape(t)); plain.push_str(t); }
            Piece::At => {
                need_xml = true;
                xml.push_str(&format!("<at id=\"{}\"/>", xml_escape(asker.user_id)));
            }
            Piece::Face(id) => {
                need_xml = true;
                xml.push_str(&format!("<face id=\"{}\"/>", xml_escape(id)));
            }
            Piece::Image(src) => { images.push(src.clone()); }
        }
    }
    let mut sent = false;
    let visible = !plain.trim().is_empty() || need_xml;
    if visible {
        let mut params = json!({ "reply_to": quote });
        if need_xml {
            params["text"] = json!("");
            params["content"] = json!(xml);
        } else {
            params["text"] = json!(plain);
        }
        match ctx.call_timeout("send_message", params, 25_000).await {
            Ok(_) => sent = true,
            Err(error) => ctx.log("error", &format!("autoreply text send failed: {error}")),
        }
    }
    for (idx, src) in images.iter().enumerate() {
        let mut rel = String::new();
        let mut name = String::new();
        if src.starts_with("http://") || src.starts_with("https://") {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let file = format!("img-{}-{}.{}", stamp, idx, ext_for(src));
            rel = format!("cache/autoreply/{}", file);
            name = file;
            let headers = json!({"User-Agent": "Mozilla/5.0"});
            match ctx.http_download(src, &rel, headers, 12 * 1024 * 1024).await {
                Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {}
                Ok(v) => { ctx.log("warn", &format!("image download failed: {}", v.get("status").and_then(Value::as_u64).unwrap_or(0))); continue; }
                Err(error) => { ctx.log("warn", &format!("image download error: {error}")); continue; }
            }
        } else if safe_rel(src) {
            let path = ctx.data_dir().join(src);
            if !path.is_file() { ctx.log("warn", &format!("local image missing: {src}")); continue; }
            rel = src.clone();
            name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "image.jpg".into());
        } else {
            ctx.log("warn", &format!("unsafe image path: {src}"));
            continue;
        }
        match ctx.send_image(&rel, &name, mime_for(&name), None, if sent { None } else { quote }).await {
            Ok(_) => sent = true,
            Err(error) => ctx.log("error", &format!("autoreply image send failed: {error}")),
        }
    }
    sent
}

fn sections(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![String::new()];
    for line in text.lines() {
        let t = line.trim();
        if t == "---" || t == "——" || t == "---" || t == "----" {
            out.push(String::new());
        } else {
            let last = out.last_mut().unwrap();
            if !last.is_empty() { last.push('\n'); }
            last.push_str(line);
        }
    }
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

pub async fn send_reply(ctx: &PluginContext, rule: &Rule, reply: &Reply, asker: &Asker<'_>, quote: Option<&str>) -> bool {
    match reply {
        Reply::Text { text } if rule.forward => {
            let mut any = false;
            for part in sections(text) {
                if send_one(ctx, &part, asker, None).await { any = true; }
            }
            any
        }
        Reply::Text { text } => send_one(ctx, text, asker, quote).await,
        Reply::Forward { forward } => {
            let mut any = false;
            for node in forward {
                if send_one(ctx, &node.text, asker, None).await { any = true; }
            }
            any
        }
    }
}
