use crate::model::{Bubble, Reply, Rule};
use acumen_sdk::PluginContext;
use chrono::{Datelike, FixedOffset, Timelike};
use serde_json::{Value, json};

pub struct Asker<'a> {
    pub user_id: &'a str,
    pub name: &'a str,
    pub group: Option<&'a str>,
    pub keyword: &'a str,
    pub bot_id: &'a str,
    pub bot_name: &'a str,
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
        "weekday" => Some(format!(
            "星期{}",
            ["一", "二", "三", "四", "五", "六", "日"]
                [now8().weekday().num_days_from_monday() as usize]
        )),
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
            if !text.is_empty() {
                out.push(Piece::Text(std::mem::take(&mut text)));
            }
            out.push(Piece::At);
        } else if let Some(id) = inner.strip_prefix("face:") {
            if !text.is_empty() {
                out.push(Piece::Text(std::mem::take(&mut text)));
            }
            out.push(Piece::Face(id.trim().to_string()));
        } else if let Some(src) = inner.strip_prefix("image:") {
            if !text.is_empty() {
                out.push(Piece::Text(std::mem::take(&mut text)));
            }
            out.push(Piece::Image(src.trim().to_string()));
        } else if inner.contains('|') {
            let choices: Vec<&str> = inner.split('|').collect();
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() as usize)
                .unwrap_or(0);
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
    if !text.is_empty() {
        out.push(Piece::Text(text));
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn mime_for(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

fn ext_for(url: &str) -> &'static str {
    let path = url.split('?').next().unwrap_or(url);
    let lower = path.to_lowercase();
    if lower.ends_with(".png") {
        "png"
    } else if lower.ends_with(".gif") {
        "gif"
    } else if lower.ends_with(".webp") {
        "webp"
    } else if lower.ends_with(".jpeg") || lower.ends_with(".jpg") {
        "jpg"
    } else {
        "jpg"
    }
}

fn safe_rel(path: &str) -> bool {
    !path.is_empty() && !path.starts_with('/') && !path.contains("..") && !path.contains('\\')
}

async fn send_one(
    ctx: &PluginContext,
    template: &str,
    asker: &Asker<'_>,
    quote: Option<&str>,
) -> bool {
    let mut pieces = Vec::new();
    parse_into(template, asker, &mut pieces);
    let mut xml = String::new();
    let mut plain = String::new();
    let mut need_xml = false;
    let mut images: Vec<String> = Vec::new();
    for piece in &pieces {
        match piece {
            Piece::Text(t) => {
                xml.push_str(&xml_escape(t));
                plain.push_str(t);
            }
            Piece::At => {
                need_xml = true;
                xml.push_str(&format!("<at id=\"{}\"/>", xml_escape(asker.user_id)));
            }
            Piece::Face(id) => {
                need_xml = true;
                xml.push_str(&format!("<face id=\"{}\"/>", xml_escape(id)));
            }
            Piece::Image(src) => {
                images.push(src.clone());
            }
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
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let file = format!("img-{}-{}.{}", stamp, idx, ext_for(src));
            rel = format!("cache/autoreply/{}", file);
            name = file;
            let headers = json!({"User-Agent": "Mozilla/5.0"});
            match ctx
                .http_download(src, &rel, headers, 12 * 1024 * 1024)
                .await
            {
                Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {}
                Ok(v) => {
                    ctx.log(
                        "warn",
                        &format!(
                            "image download failed: {}",
                            v.get("status").and_then(Value::as_u64).unwrap_or(0)
                        ),
                    );
                    continue;
                }
                Err(error) => {
                    ctx.log("warn", &format!("image download error: {error}"));
                    continue;
                }
            }
        } else if safe_rel(src) {
            let path = ctx.data_dir().join(src);
            if !path.is_file() {
                ctx.log("warn", &format!("local image missing: {src}"));
                continue;
            }
            rel = src.clone();
            name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "image.jpg".into());
        } else {
            ctx.log("warn", &format!("unsafe image path: {src}"));
            continue;
        }
        match ctx
            .send_image(
                &rel,
                &name,
                mime_for(&name),
                None,
                if sent { None } else { quote },
            )
            .await
        {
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
            if !last.is_empty() {
                last.push('\n');
            }
            last.push_str(line);
        }
    }
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn xml_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn inline_xml(template: &str, asker: &Asker<'_>) -> String {
    let mut pieces = Vec::new();
    parse_into(template, asker, &mut pieces);
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(t) => out.push_str(&xml_escape(&t)),
            Piece::At => out.push_str(&format!("<at id=\"{}\"/>", xml_attr(asker.user_id))),
            Piece::Face(id) => out.push_str(&format!("<face id=\"{}\"/>", xml_attr(&id))),
            Piece::Image(src) => {
                if src.starts_with("http://") || src.starts_with("https://") {
                    out.push_str(&format!("<img src=\"{}\"/>", xml_attr(&src)));
                }
            }
        }
    }
    out.trim().to_string()
}

fn forward_xml(nodes: &[(String, String, String)]) -> String {
    let mut out = String::from("<message forward=\"true\">");
    for (id, name, content) in nodes {
        out.push_str("<message><author id=\"");
        out.push_str(&xml_attr(id));
        out.push_str("\" name=\"");
        out.push_str(&xml_attr(name));
        out.push_str("\"/>");
        out.push_str(content);
        out.push_str("</message>");
    }
    out.push_str("</message>");
    out
}

async fn send_forward(
    ctx: &PluginContext,
    nodes: &[(String, String, String)],
    quote: Option<&str>,
) -> bool {
    if nodes.is_empty() {
        return false;
    }
    let xml = forward_xml(nodes);
    let mut params = json!({ "text": "", "content": xml });
    if let Some(quote) = quote {
        params["reply_to"] = json!(quote);
    }
    match ctx.call_timeout("send_message", params, 30_000).await {
        Ok(_) => true,
        Err(error) => {
            ctx.log("warn", &format!("autoreply forward send failed: {error}"));
            false
        }
    }
}

fn expand_plain(template: &str, asker: &Asker<'_>) -> String {
    let mut pieces = Vec::new();
    parse_into(template, asker, &mut pieces);
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(t) => out.push_str(&t),
            Piece::At => out.push_str(&format!("@{}", asker.name)),
            Piece::Face(_) => {}
            Piece::Image(src) => {
                if src.starts_with("http") {
                    out.push_str(&src);
                }
            }
        }
    }
    out
}

fn bubble_html(bubble: &Bubble, asker: &Asker<'_>) -> String {
    use chrono::{FixedOffset, Timelike};
    let hour = chrono::Utc::now()
        .with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
        .hour();
    let dark = if hour >= 19 || hour < 7 {
        " class=\"dark\""
    } else {
        ""
    };
    let title = xml_escape(&expand_plain(&bubble.title, asker));
    let desc = xml_escape(&expand_plain(&bubble.desc, asker));
    let price = xml_escape(&expand_plain(&bubble.price, asker));
    let shop = xml_escape(&expand_plain(&bubble.shop, asker));
    let link = xml_escape(&expand_plain(&bubble.link, asker));
    let image = expand_plain(&bubble.image, asker);
    let image_src = if image.starts_with("http://") || image.starts_with("https://") {
        xml_escape(&image)
    } else {
        String::new()
    };
    let media = if image_src.is_empty() {
        String::new()
    } else {
        format!(
            "<div class=\"media\"><img src=\"{}\" alt=\"\"/></div>",
            image_src
        )
    };
    let shop_row = if shop.is_empty() {
        String::new()
    } else {
        format!("<span class=\"shop\">{}</span>", shop)
    };
    let price_row = if price.is_empty() {
        String::new()
    } else {
        format!("<div class=\"price\">{}</div>", price)
    };
    let desc_row = if desc.is_empty() {
        String::new()
    } else {
        format!("<div class=\"desc\">{}</div>", desc)
    };
    let link_row = if link.is_empty() {
        String::new()
    } else {
        format!("<div class=\"link\">{}</div>", link)
    };
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=520"><style>
*{{box-sizing:border-box}}html,body{{margin:0;padding:0}}
body{{width:520px;background:#f7f8f9;color:#181c1f;font-family:"Noto Sans SC","HarmonyOS Sans SC",system-ui,-apple-system,"Segoe UI",sans-serif;-webkit-font-smoothing:antialiased}}
body.dark{{background:#101416;color:#e1e6ea}}
.card{{padding:18px}}
.bubble{{background:#ffffff;border:1px solid #c2c8ce;border-radius:22px;overflow:hidden;box-shadow:0 1px 2px rgba(16,24,30,.08),0 1px 3px rgba(16,24,30,.05)}}
body.dark .bubble{{background:#181d20;border-color:#404950;box-shadow:none}}
.media{{width:100%;height:190px;background:#d6e7f3;display:flex;align-items:center;justify-content:center;overflow:hidden}}
body.dark .media{{background:#27495c}}
.media img{{width:100%;height:100%;object-fit:cover;display:block}}
.inner{{padding:16px 18px 18px}}
.head{{display:flex;align-items:center;gap:8px;margin-bottom:8px;font-size:12px;font-weight:700;letter-spacing:.04em;color:#3d5a6c}}
body.dark .head{{color:#a6c8dc}}
.dot{{width:8px;height:8px;border-radius:50%;background:currentColor;display:inline-block}}
.shop{{margin-left:auto;color:#40484e;font-weight:600;letter-spacing:0}}
body.dark .shop{{color:#bfc8cf}}
.title{{font-size:20px;font-weight:800;line-height:1.35;margin:0 0 6px;color:#102430;word-break:break-word}}
body.dark .title{{color:#cde7f6}}
.desc{{font-size:14.5px;line-height:1.6;color:#40484e;white-space:pre-wrap;word-break:break-word}}
body.dark .desc{{color:#bfc8cf}}
.price{{margin-top:12px;font-size:24px;font-weight:800;color:#3d5a6c;letter-spacing:.01em}}
body.dark .price{{color:#a6c8dc}}
.link{{margin-top:12px;padding:9px 12px;border-radius:12px;background:#eef3f6;border:1px solid #c2c8ce;font-size:12.5px;color:#3d5a6c;word-break:break-all}}
body.dark .link{{background:#141b1f;border-color:#404950;color:#a6c8dc}}
.foot{{margin-top:10px;display:flex;justify-content:space-between;font-size:11px;color:#6b7780}}
body.dark .foot{{color:#8e9aa3}}
</style></head><body{dark}><div class="card"><div class="bubble">{media}<div class="inner"><div class="head"><span class="dot"></span><span>推荐</span>{shop_row}</div><div class="title">{title}</div>{desc_row}{price_row}{link_row}</div></div><div class="foot"><span>知微 · 自动回复</span><span>商品卡</span></div></div></body></html>"#,
        dark = dark,
        media = media,
        shop_row = shop_row,
        title = title,
        desc_row = desc_row,
        price_row = price_row,
        link_row = link_row
    )
}

async fn send_bubble(
    ctx: &PluginContext,
    bubble: &Bubble,
    asker: &Asker<'_>,
    quote: Option<&str>,
) -> bool {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let rel = format!("cache/autoreply/bubble-{stamp:032x}.jpg");
    let page = bubble_html(bubble, asker);
    let rendered = ctx
        .screenshot_html_full(&page, 520, 1, 1600, 2.0, "jpeg", 86, &rel, 25_000)
        .await;
    match rendered {
        Ok(resp) if resp.get("ok").and_then(Value::as_bool) == Some(true) => {
            if let Some(raw_rel) = resp.get("raw_path").and_then(Value::as_str) {
                if acumen_proto::safe_relative_path(raw_rel) {
                    let raw = ctx.data_dir().join(raw_rel);
                    let dest = ctx.data_dir().join(&rel);
                    if let Some(parent) = dest.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if std::fs::rename(&raw, &dest).is_err() {
                        let _ = std::fs::copy(&raw, &dest);
                        let _ = std::fs::remove_file(&raw);
                    }
                }
            }
            let sent = ctx
                .send_image(&rel, "商品卡.jpg", "image/jpeg", None, quote)
                .await
                .is_ok();
            let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
            if sent {
                return true;
            }
            ctx.log(
                "warn",
                "autoreply bubble image send failed, fallback to text",
            );
        }
        Ok(resp) => ctx.log(
            "warn",
            &format!("autoreply bubble screenshot not ok: {resp}"),
        ),
        Err(error) => ctx.log(
            "warn",
            &format!("autoreply bubble screenshot failed: {error}"),
        ),
    }
    // 回退：文字版商品卡
    let mut lines = Vec::new();
    let title = expand_plain(&bubble.title, asker);
    let price = expand_plain(&bubble.price, asker);
    let desc = expand_plain(&bubble.desc, asker);
    let link = expand_plain(&bubble.link, asker);
    if !title.trim().is_empty() {
        lines.push(title);
    }
    if !price.trim().is_empty() {
        lines.push(format!("价格：{price}"));
    }
    if !desc.trim().is_empty() {
        lines.push(desc);
    }
    if !link.trim().is_empty() {
        lines.push(link);
    }
    if lines.is_empty() {
        return false;
    }
    send_one(ctx, &lines.join("\n"), asker, quote).await
}

pub async fn send_reply(
    ctx: &PluginContext,
    rule: &Rule,
    reply: &Reply,
    asker: &Asker<'_>,
    quote: Option<&str>,
) -> bool {
    match reply {
        Reply::Text { text } if rule.forward => {
            let nodes: Vec<(String, String, String)> = sections(text)
                .into_iter()
                .map(|part| {
                    (
                        asker.bot_id.to_string(),
                        asker.bot_name.to_string(),
                        inline_xml(&part, asker),
                    )
                })
                .filter(|(_, _, content)| !content.is_empty())
                .collect();
            if send_forward(ctx, &nodes, None).await {
                return true;
            }
            let mut any = false;
            for part in sections(text) {
                if send_one(ctx, &part, asker, None).await {
                    any = true;
                }
            }
            any
        }
        Reply::Text { text } => send_one(ctx, text, asker, quote).await,
        Reply::Forward { forward } => {
            let nodes: Vec<(String, String, String)> = forward
                .iter()
                .filter_map(|node| {
                    let content = inline_xml(&node.text, asker);
                    if content.is_empty() {
                        return None;
                    }
                    let (id, name) = if node.user_id.is_empty() {
                        (
                            asker.bot_id.to_string(),
                            if node.name.is_empty() {
                                asker.bot_name.to_string()
                            } else {
                                node.name.clone()
                            },
                        )
                    } else {
                        (
                            node.user_id.clone(),
                            if node.name.is_empty() {
                                node.user_id.clone()
                            } else {
                                node.name.clone()
                            },
                        )
                    };
                    Some((id, name, content))
                })
                .collect();
            if send_forward(ctx, &nodes, None).await {
                return true;
            }
            let mut any = false;
            for node in forward {
                if send_one(ctx, &node.text, asker, None).await {
                    any = true;
                }
            }
            any
        }
        Reply::Bubble { bubble } => send_bubble(ctx, bubble, asker, quote).await,
    }
}
