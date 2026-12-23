use chrono::Timelike;
use acumen_proto::ProtoError;
use acumen_sdk::{PluginContext, Target};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use crate::aihot::Item;

const DESIGN_CSS: &str = concat!(
    include_str!("../res/cards/tokens.css"), "\n",
    include_str!("../res/cards/m3e.css"), "\n",
    include_str!("../res/cards/news.css")
);

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

fn theme_class(cfg: &Value) -> &'static str {
    let mode = cfg.get("card_theme").and_then(Value::as_str).unwrap_or("auto");
    match mode {
        "light" => "",
        "dark" => "dark",
        _ => { let h = beijing_now().hour(); if (7..=18).contains(&h) { "" } else { "dark" } }
    }
}

fn stamp() -> String { beijing_now().format("%Y-%m-%d %H:%M").to_string() }

fn accent(kind: &str) -> (&'static str, &'static str, &'static str) {
    match kind {
        "hot" => ("热点榜", "AI HOTLIST", "seed-hot"),
        "daily" => ("AI 日报", "AI REPORT", "seed-daily"),
        "models" => ("模型榜", "AI MODELS", "seed-models"),
        "prices" => ("价格榜", "PRICE BOARD", "seed-price"),
        "reset" => ("额度重置", "RATE LIMITS", "seed-reset"),
        _ => ("AI 资讯", "AI NEWS", "seed-brief"),
    }
}

fn category_label(slug: &str) -> &str {
    match slug {
        "ai-models" => "模型",
        "ai-products" => "产品",
        "industry" => "行业",
        "paper" => "论文",
        "tip" => "教程",
        "opinion" => "观点",
        _ => slug,
    }
}

fn fmt_time(ts: i64) -> Option<String> {
    if ts <= 0 { return None; }
    let dt = chrono::DateTime::from_timestamp(ts, 0)?;
    let local = dt.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap());
    if local.time().num_seconds_from_midnight() == 0 {
        Some(local.format("%m-%d").to_string())
    } else {
        Some(local.format("%m-%d %H:%M").to_string())
    }
}

fn clip_text(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.len() <= max_chars { return cleaned; }
    let min = max_chars * 6 / 10;
    for i in (min..max_chars).rev() {
        if matches!(chars[i], '。' | '！' | '？' | '.' | '!' | '?') {
            return chars[..=i].iter().collect();
        }
    }
    let upper = ((max_chars as f64 * 1.35) as usize).min(chars.len() - 1);
    for i in max_chars..upper {
        if matches!(chars[i], '。' | '！' | '？') {
            return chars[..=i].iter().collect();
        }
    }
    for i in (min..max_chars).rev() {
        if matches!(chars[i], '，' | ',' | '；' | ';') {
            let mut s: String = chars[..i].iter().collect();
            s.push('…');
            return s;
        }
    }
    let mut s: String = chars[..max_chars].iter().collect();
    s.push('…');
    s
}

fn shell(seed: &str, theme: &str, label: &str, label_en: &str, title: &str, subtitle: &str, body: &str, foot_note: &str) -> String {
    let title_size = if title.chars().count() > 12 { "headline-medium" } else { "display-small" };
    let subtitle_html = if subtitle.is_empty() {
        String::new()
    } else {
        format!("<div class=\"subtitle md-subtitle md-type-title-small\">{}</div>", esc(subtitle))
    };
    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>{css}</style></head>
<body class="scheme-news md-text {seed} {theme}"><div class="shot"><div class="card md-card">
<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>{label}<span class="md-kicker-en">{label_en}</span></div><span class="md-stamp">{stamp}</span></div>
<div class="title md-title md-type-{title_size} md-balance">{title}</div>{subtitle_html}
<hr class="rule md-rule">
{body}
<div class="foot md-foot md-foot-row"><div class="src"><span class="mark"></span>AIHOT · aihot.news</div><div>{foot_note}</div></div>
</div></div></body></html>"#,
        css = DESIGN_CSS, seed = seed, theme = theme, label = esc(label), label_en = esc(label_en),
        stamp = stamp(), title = esc(title), title_size = title_size, subtitle_html = subtitle_html,
        body = body, foot_note = esc(foot_note),
    )
}

async fn capture_html_page(ctx: &PluginContext, html: &str, width: u32, scale: f64, rel: &str, timeout_ms: u64) -> Result<(), String> {
    let shot = ctx.screenshot_html_full(html, width, 1, 20_000, scale, "png", 96, rel, timeout_ms).await.map_err(|e| e.to_string())?;
    if shot.get("ok").and_then(Value::as_bool) != Some(true) { return Err("screenshot failed".into()); }
    let raw = shot.get("raw_path").and_then(Value::as_str).unwrap_or("");
    if raw.is_empty() { return Err("screenshot returned no path".into()); }
    let base = ctx.data_dir();
    let bytes = std::fs::read(base.join(raw)).map_err(|e| format!("read screenshot: {e}"))?;
    let _ = std::fs::remove_file(base.join(raw));
    if bytes.len() < 100 { return Err("screenshot file empty".into()); }
    let dest = base.join(rel);
    if let Some(parent) = dest.parent() { std::fs::create_dir_all(parent).map_err(|e| format!("create screenshot dir: {e}"))?; }
    std::fs::write(&dest, &bytes).map_err(|e| format!("write screenshot: {e}"))?;
    Ok(())
}

fn item_row(index: usize, item: &Item, include_summary: bool) -> String {
    let mut ey = vec![format!("<span class=\"no\">{:02}</span>", index + 1)];
    if !item.category.trim().is_empty() {
        ey.push(format!("<span class=\"cat\">{}</span>", esc(category_label(&item.category))));
    }
    if !item.source.trim().is_empty() { ey.push(format!("<span>{}</span>", esc(item.source.trim()))); }
    if let Some(t) = fmt_time(item.published_at) { ey.push(format!("<span>{}</span>", esc(&t))); }
    if let Some(score) = item.score.filter(|s| *s > 0.0) { ey.push(format!("<span class=\"sc\">评分 {score:.0}</span>")); }
    let mut html = format!("<div class=\"row\"><div class=\"ey\">{}</div><div class=\"h\">{}</div>", ey.concat(), esc(item.title.trim()));
    if include_summary && !item.summary.trim().is_empty() {
        html.push_str(&format!("<div class=\"sum\">{}</div>", esc(&clip_text(item.summary.trim(), 128))));
    }
    if item.alt_sources > 0 {
        html.push_str(&format!("<div class=\"also\"><b>另有 {} 家信源报道</b></div>", item.alt_sources));
    }
    html.push_str("</div>");
    html
}

pub async fn send_items_card(ctx: &PluginContext, cfg: &Value, kind: &str, title: &str, items: &[Item], target: &Target, op_id: &str) -> Result<Vec<String>, ProtoError> {
    if items.is_empty() { return Err(ProtoError::new("bad_params", "no items")); }
    let max = cfg.get("card_max_items").and_then(Value::as_u64).unwrap_or(6).clamp(1, 10) as usize;
    let shown: Vec<Item> = items.iter().take(max).cloned().collect();
    let extra = items.len().saturating_sub(shown.len());
    let include_summary = cfg.get("include_summary").and_then(Value::as_bool).unwrap_or(true);
    let theme = theme_class(cfg);
    let (kind_label, kind_en, seed) = accent(kind);
    let body: String = shown.iter().enumerate().map(|(i, item)| item_row(i, item, include_summary)).collect();
    let subtitle = if extra > 0 {
        format!("共 {} 条 · 另有 {} 条", shown.len() + extra, extra)
    } else {
        format!("共 {} 条", shown.len())
    };
    let foot_note = "回复序号取链接 · 0 取全部";
    let html = shell(seed, theme, kind_label, kind_en, title, &subtitle, &body, &foot_note);
    let scale = cfg.get("card_scale").and_then(Value::as_f64).unwrap_or(3.0).clamp(1.0, 3.0);
    let stamp_ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let rel = format!("out/cards/card-{}.png", stamp_ns);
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

fn split_num_item(line: &str) -> Option<(String, String)> {
    let idx = line.find(". ")?;
    let head = &line[..idx];
    if head.is_empty() || !head.chars().all(|c| c.is_ascii_digit()) { return None; }
    Some((head.to_string(), line[idx + 2..].trim().to_string()))
}

fn doc_body_html(body: &str) -> String {
    let mut out = String::new();
    for raw in body.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "数据来源：AIHOT (aihot.news)" { continue; }
        if trimmed.starts_with('【') && trimmed.ends_with('】') && trimmed.chars().count() > 2 {
            let inner: String = trimmed.chars().skip(1).take(trimmed.chars().count() - 2).collect();
            out.push_str(&format!("<div class=\"lead\"><div class=\"headline md-balance\">{}</div></div>", esc(inner.trim())));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('▍') {
            out.push_str(&format!("<div class=\"sec-h\"><span class=\"bar\"></span>{}</div>", esc(rest.trim())));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("· ") {
            out.push_str(&format!("<div class=\"bullet\">{}</div>", esc(rest.trim())));
            continue;
        }
        if let Some((num, text)) = split_num_item(trimmed) {
            out.push_str(&format!("<div class=\"li\"><span class=\"n\">{num}</span><div class=\"lt\">{}</div></div>", esc(&text)));
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            out.push_str(&format!("<div class=\"doc-sub\">{}</div>", esc(trimmed)));
            continue;
        }
        out.push_str(&format!("<p class=\"para\">{}</p>", esc(trimmed)));
    }
    format!("<div class=\"doc\">{out}</div>")
}

pub async fn send_doc_card(ctx: &PluginContext, cfg: &Value, kind: &str, title: &str, body: &str, quote: Option<&str>) -> Result<Vec<String>, String> {
    let (kind_label, kind_en, seed) = accent(kind);
    let theme = theme_class(cfg);
    let mut subtitle = String::new();
    let mut lines: Vec<&str> = body.lines().collect();
    if let Some(first) = lines.first() {
        let f = first.trim();
        if f.starts_with("AIHOT ") && f.chars().count() <= 48 {
            subtitle = f.to_string();
            lines.remove(0);
        }
    }
    let rest = lines.join("\n");
    let html_body = doc_body_html(if rest.trim().is_empty() { body } else { &rest });
    let html = shell(seed, theme, kind_label, kind_en, title, &subtitle, &html_body, "引用回复本图查看详情");
    let scale = cfg.get("card_scale").and_then(Value::as_f64).unwrap_or(3.0).clamp(1.0, 3.0);
    let stamp_ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let rel = format!("out/cards/doc-{}.png", stamp_ns);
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
    // 引用的是别人的普通消息（例如群里回「6」）时静默忽略，不能误报成卡片失效。
    let Some(entry) = cards.get(reply_id) else { return None; };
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
