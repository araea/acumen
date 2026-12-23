use acumen_proto::ProtoError;
use acumen_sdk::{PluginContext, Target};
use chrono::Timelike;
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::aihot::Item;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn beijing_hour() -> u32 {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap()).hour()
}

fn theme_class(cfg: &Value) -> &'static str {
    let mode = cfg.get("card_theme").and_then(Value::as_str).unwrap_or("auto");
    match mode {
        "light" => "light",
        "dark" => "dark",
        _ => { let h = beijing_hour(); if (7..=18).contains(&h) { "light" } else { "dark" } }
    }
}

fn accent(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "hot" => ("热点榜", "#b35400"),
        "daily" => ("AI 日报", "#006951"),
        "models" => ("模型榜", "#7a5900"),
        "prices" => ("价格榜", "#006951"),
        "reset" => ("额度重置", "#6c3400"),
        "news" => ("AI 资讯", "#24389c"),
        _ => ("速报", "#3f51b5"),
    }
}

/// 用宿主 CDP 整页截图按内容实际高度取图，避免用估算高度裁掉底部引用行。
async fn capture_html_page(ctx: &PluginContext, html: &str, width: u32, scale: f64, rel: &str, timeout_ms: u64) -> Result<(), String> {
    let shot = ctx
        .screenshot_html_full(html, width, 1, 20_000, scale, "png", 90, rel, timeout_ms)
        .await
        .map_err(|e| e.to_string())?;
    if shot.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("screenshot failed".into());
    }
    let raw = shot.get("raw_path").and_then(Value::as_str).unwrap_or("");
    if raw.is_empty() {
        return Err("screenshot returned no path".into());
    }
    let base = ctx.data_dir();
    let bytes = std::fs::read(base.join(raw)).map_err(|e| format!("read screenshot: {e}"))?;
    let _ = std::fs::remove_file(base.join(raw));
    if bytes.len() < 100 {
        return Err("screenshot file empty".into());
    }
    let dest = base.join(rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create screenshot dir: {e}"))?;
    }
    std::fs::write(&dest, &bytes).map_err(|e| format!("write screenshot: {e}"))?;
    Ok(())
}

fn build_html(theme: &str, kind_label: &str, accent_hex: &str, title: &str, items: &[Item], include_summary: bool, extra_count: usize) -> String {
    let dark = theme == "dark";
    let bg = if dark { "#131318" } else { "#fbf8ff" };
    let surface = if dark { "#1f1f25" } else { "#ffffff" };
    let text = if dark { "#e7e3ec" } else { "#1a1b22" };
    let sub = if dark { "#b9b4c2" } else { "#55545f" };
    let outline = if dark { "#3a3a44" } else { "#d9d6e2" };
    let mut html = String::new();
    html.push_str("<!doctype html><html><head><meta charset=\"utf-8\"><style>");
    html.push_str(&format!(
        "*{{box-sizing:border-box}}html,body{{margin:0;padding:0;background:{bg};color:{text};font-family:'Noto Sans CJK SC','Noto Sans SC','Droid Sans Fallback',sans-serif;-webkit-font-smoothing:antialiased}}body{{padding:22px 22px 18px}}.wrap{{width:564px}}.top{{height:64px;display:flex;align-items:center;justify-content:space-between}}.brand{{font-size:14px;font-weight:700;letter-spacing:.08em;color:{sub}}}.pill{{font-size:13px;font-weight:700;color:{bg};background:{accent_hex};padding:5px 12px;border-radius:999px}}.title{{font-size:26px;font-weight:800;line-height:1.25;margin:0 0 14px;letter-spacing:.01em}}.item{{min-height:178px;background:{surface};border:1px solid {outline};border-radius:20px;padding:14px 18px;margin-bottom:14px;position:relative}}.item:before{{content:'';position:absolute;left:0;top:18px;bottom:18px;width:4px;border-radius:0 4px 4px 0;background:{accent_hex}}}.meta{{display:flex;align-items:center;gap:8px;font-size:12px;font-weight:700;color:{sub};margin-bottom:4px}}.num{{color:{accent_hex}}}.ititle{{font-size:19px;font-weight:800;line-height:1.35;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2;overflow:hidden;margin:0 0 6px}}.isum{{font-size:14px;line-height:1.55;display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:3;overflow:hidden;color:{sub};margin:0}}.foot{{font-size:12px;line-height:1.55;color:{sub};display:flex;flex-wrap:wrap;justify-content:space-between;gap:2px 12px;margin-top:8px;padding-top:4px}}",
        bg=bg, surface=surface, text=text, sub=sub, outline=outline, accent_hex=accent_hex
    ));
    html.push_str("</style></head><body><div class=\"wrap\">");
    html.push_str(&format!("<div class=\"top\"><div class=\"brand\">知微 · AI 资讯</div><div class=\"pill\">{}</div></div>", esc(kind_label)));
    html.push_str(&format!("<h1 class=\"title\">{}</h1>", esc(title)));
    for (idx, item) in items.iter().enumerate() {
        html.push_str("<div class=\"item\">");
        let meta_source = if item.source.is_empty() { String::new() } else { format!(" · {}", esc(&item.source)) };
        html.push_str(&format!("<div class=\"meta\"><span class=\"num\">{:02}</span>{}{}</div>", idx + 1, esc(&item.category), meta_source));
        html.push_str(&format!("<div class=\"ititle\">{}</div>", esc(&item.title)));
        if include_summary && !item.summary.trim().is_empty() {
            html.push_str(&format!("<div class=\"isum\">{}</div>", esc(&item.summary)));
        }
        html.push_str("</div>");
    }
    html.push_str("<div class=\"foot\"><span>引用本图回复序号提取链接（0 = 全部）</span>");
    if extra_count > 0 { html.push_str(&format!("<span>另有 {} 条</span>", extra_count)); }
    html.push_str("</div></div></body></html>");
    html
}


fn build_doc_html(theme: &str, kind_label: &str, accent_hex: &str, title: &str, body: &str) -> String {
    let dark = theme == "dark";
    let bg = if dark { "#131318" } else { "#fbf8ff" };
    let text = if dark { "#e7e3ec" } else { "#1a1b22" };
    let sub = if dark { "#b9b4c2" } else { "#55545f" };
    let outline = if dark { "#3a3a44" } else { "#d9d6e2" };
    let css = format!(
        r#"*{{box-sizing:border-box}}html,body{{margin:0;padding:0;background:{bg};color:{text};font-family:'Noto Sans CJK SC','Noto Sans SC','Droid Sans Fallback',sans-serif;-webkit-font-smoothing:antialiased}}body{{padding:22px 24px 16px}}.wrap{{width:560px}}.top{{height:48px;display:flex;align-items:center;justify-content:space-between}}.brand{{font-size:14px;font-weight:700;letter-spacing:.08em;color:{sub}}}.pill{{font-size:13px;font-weight:700;color:{bg};background:{accent_hex};padding:5px 12px;border-radius:999px}}.title{{font-size:24px;font-weight:800;line-height:1.3;margin:4px 0 14px;letter-spacing:.01em}}.doc{{background:transparent;border:1px solid {outline};border-radius:18px;padding:16px 18px;font-size:14px;line-height:1.62;white-space:pre-wrap;word-break:break-word;color:{text}}}.foot{{font-size:12px;color:{sub};margin-top:10px;display:flex;justify-content:space-between}}"#,
        bg=bg, text=text, sub=sub, outline=outline, accent_hex=accent_hex
    );
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><style>{css}</style></head><body><div class="wrap"><div class="top"><div class="brand">知微 · AI 资讯</div><div class="pill">{kind}</div></div><h1 class="title">{title}</h1><div class="doc">{body}</div><div class="foot"><span>数据来源：AIHOT (aihot.news)</span><span>知微 2.0</span></div></div></body></html>"#,
        css=css, kind=esc(kind_label), title=esc(title), body=esc(body)
    )
}

fn wrapped_lines(body: &str, width_chars: usize) -> usize {
    let width_chars = width_chars.max(10);
    body.lines().map(|line| {
        let count = line.chars().count();
        if count == 0 { 1 } else { (count + width_chars - 1) / width_chars }
    }).sum()
}

pub async fn send_doc_card(ctx: &PluginContext, cfg: &Value, kind: &str, title: &str, body: &str, quote: Option<&str>) -> Result<Vec<String>, String> {
    let (kind_label, accent_hex) = accent(kind);
    let theme = theme_class(cfg);
    let html = build_doc_html(theme, kind_label, accent_hex, title, body);
    let _lines = wrapped_lines(body, 36);
    let scale = cfg.get("card_scale").and_then(Value::as_f64).unwrap_or(2.0).clamp(1.0, 3.0);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let rel = format!("out/cards/doc-{}.png", stamp);
    capture_html_page(ctx, &html, 608, scale, &rel, 20_000).await?;
    let receipt = ctx.send_image(&rel, "ai-news-doc.png", "image/png", None, quote).await.map_err(|e| e.to_string())?;
    Ok(receipt.message_ids)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn item_json(item: &Item) -> Value {
    json!({"title": item.title, "summary": item.summary, "link": item.link, "original": item.original, "source": item.source})
}

async fn remember_card(ctx: &PluginContext, ids: &[String], title: &str, items: &[Item]) {
    if ids.is_empty() { return; }
    let mut cards: BTreeMap<String, Value> = ctx.kv_get("cards").await.ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let now = now_secs();
    cards.retain(|_, v| v.get("at").and_then(Value::as_i64).unwrap_or(0) >= now - 30 * 86400);
    while cards.len() > 200 {
        let oldest = cards.iter().min_by_key(|(_, v)| v.get("at").and_then(Value::as_i64).unwrap_or(0)).map(|(k, _)| k.clone());
        match oldest { Some(k) => { cards.remove(&k); } None => break }
    }
    let items_json: Vec<Value> = items.iter().map(item_json).collect();
    for id in ids {
        cards.insert(id.clone(), json!({"at": now, "title": title, "items": items_json}));
    }
    let _ = ctx.kv_set("cards", json!(cards)).await;
}

pub async fn send_items_card(ctx: &PluginContext, cfg: &Value, kind: &str, title: &str, items: &[Item], target: &Target, op_id: &str) -> Result<Vec<String>, ProtoError> {
    if items.is_empty() { return Err(ProtoError::new("bad_params", "no items")); }
    let max = cfg.get("card_max_items").and_then(Value::as_u64).unwrap_or(6).clamp(1, 10) as usize;
    let shown: Vec<Item> = items.iter().take(max).cloned().collect();
    let extra = items.len().saturating_sub(shown.len());
    let include_summary = cfg.get("include_summary").and_then(Value::as_bool).unwrap_or(true);
    let theme = theme_class(cfg);
    let (kind_label, accent_hex) = accent(kind);
    let html = build_html(theme, kind_label, accent_hex, title, &shown, include_summary, extra);
    let scale = cfg.get("card_scale").and_then(Value::as_f64).unwrap_or(2.0).clamp(1.0, 3.0);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let rel = format!("out/cards/card-{}.png", stamp);
    capture_html_page(ctx, &html, 608, scale, &rel, 20_000).await.map_err(|e| ProtoError::new("screenshot_failed", e))?;
    let params = json!({
        "path": rel, "name": "ai-news.png", "mime": "image/png", "image": true,
        "channel_id": target.channel_id, "target_type": target.kind, "platform": target.platform,
        "group_id": if target.kind == "group" { Some(target.channel_id.as_str()) } else { None },
        "user_id": if target.kind == "group" { None } else { Some(target.channel_id.as_str()) },
        "login_id": if target.login_id.is_empty() { None } else { Some(target.login_id.as_str()) },
        "op_id": op_id,
    });
    let receipt = ctx.call_timeout("send_file", params, 30_000).await?;
    let ids: Vec<String> = receipt.get("message_ids").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_default();
    remember_card(ctx, &ids, title, &shown).await;
    Ok(ids)
}

fn parse_request(text: &str) -> Option<Vec<usize>> {
    let trimmed = text.trim();
    let mut cleaned = trimmed;
    if let Some(rest) = trimmed.strip_prefix('@') {
        if let Some((_, tail)) = rest.split_once(char::is_whitespace) { cleaned = tail.trim(); }
    }
    if cleaned.is_empty() { return None; }
    let mut out: Vec<usize> = Vec::new();
    for part in cleaned.split(|c| c == ',' || c == '，' || c == '、') {
        let part = part.trim();
        if part == "0" { return Some(vec![0]); }
        if let Some((a, b)) = part.split_once('-') {
            let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) else { return None; };
            if a == 0 || b < a || b > 200 { return None; }
            out.extend(a..=b);
        } else {
            let n = part.parse::<usize>().ok()?;
            if n == 0 || n > 200 { return None; }
            out.push(n);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

pub async fn extract_reply(ctx: &PluginContext, reply_to: Option<&str>, text: &str) -> Option<String> {
    let reply_id = reply_to.filter(|s| !s.is_empty())?;
    let Some(requests) = parse_request(text) else { return None; };
    let cards: BTreeMap<String, Value> = ctx.kv_get("cards").await.ok().flatten().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    let Some(entry) = cards.get(reply_id) else {
        return Some("❌ 没有找到这张卡片对应的资讯\n引用本插件近 30 天内发出的资讯卡片再回复序号才算数。".into());
    };
    let items = entry.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
    if items.is_empty() { return Some("这张卡片没有可提取的资讯条目。".into()); }
    let indices: Vec<usize> = if requests == vec![0] { (0..items.len()).collect() } else {
        let mut picked = Vec::new();
        for n in requests {
            if n >= 1 && n <= items.len() && !picked.contains(&(n - 1)) { picked.push(n - 1); }
        }
        picked
    };
    if indices.is_empty() { return Some(format!("序号超出范围，这张卡片共有 {} 条。", items.len())); }
    let mut out = String::new();
    for idx in indices {
        let item = &items[idx];
        let title = item.get("title").and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!("{}. {}\n", idx + 1, title));
        let link = item.get("link").and_then(Value::as_str).unwrap_or("");
        if !link.is_empty() { out.push_str(&format!("🔗 AIHOT：{}\n", link)); }
        let original = item.get("original").and_then(Value::as_str).unwrap_or("");
        if !original.is_empty() && original != link { out.push_str(&format!("📄 原文：{}\n", original)); }
        let summary = item.get("summary").and_then(Value::as_str).unwrap_or("");
        if !summary.is_empty() { out.push_str(&format!("{}\n", summary)); }
        out.push('\n');
    }
    Some(out.trim().chars().take(7500).collect())
}
