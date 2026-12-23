use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub link: String,
    pub original: String,
    pub source: String,
    pub category: String,
    pub score: Option<f64>,
    pub selected: bool,
    pub published_at: i64,
    pub alt_sources: usize,
}

fn pick_str(v: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(s) = v.get(*key).and_then(Value::as_str) {
            let t = s.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    String::new()
}

pub fn parse_ts(s: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(s).map(|d| d.timestamp()).unwrap_or(0)
}

pub fn parse_item(v: &Value) -> Item {
    let links = v.get("links").cloned().unwrap_or(Value::Null);
    let id = pick_str(v, &["id", "publicId"]);
    let title = pick_str(v, &["title"]);
    let summary = pick_str(v, &["summary", "reason", "digest"]);
    let link = pick_str(&links, &["aihot"]);
    let link = if link.is_empty() { pick_str(v, &["url", "link"]) } else { link };
    let original = pick_str(&links, &["original"]);
    let source = v.pointer("/source/name").and_then(Value::as_str).map(str::to_string)
        .or_else(|| v.get("source").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let category = pick_str(v, &["category"]);
    let score = v.get("score").and_then(Value::as_f64);
    let selected = v.get("selected").and_then(Value::as_bool).unwrap_or(false);
    let published_at = parse_ts(&pick_str(v, &["publishedAt", "discoveredAt"]));
    Item { id, title, summary, link, original, source, category, score, selected, published_at, alt_sources: 0 }
}


pub fn parse_items_value(value: &Value) -> Vec<Item> {
    let arr = value.get("items").and_then(Value::as_array).cloned()
        .or_else(|| value.get("data").and_then(Value::as_array).cloned())
        .or_else(|| if value.is_array() { value.as_array().cloned() } else { None })
        .unwrap_or_default();
    arr.iter().map(parse_item).filter(|it| !it.title.trim().is_empty()).collect()
}

fn similar_titles(a: &str, b: &str) -> bool {
    if a == b { return true; }
    let ca: Vec<char> = a.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    let cb: Vec<char> = b.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    if ca.len() < 6 || cb.len() < 6 { return false; }
    let pairs = |v: &[char]| -> HashSet<String> { v.windows(2).map(|w| w.iter().collect::<String>()).collect() };
    let sa = pairs(&ca);
    let sb = pairs(&cb);
    let inter = sa.intersection(&sb).count();
    let union = sa.union(&sb).count().max(1);
    inter * 2 >= union
}

pub fn fold_items(items: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for item in items {
        let mut merged = false;
        for existing in out.iter_mut() {
            if similar_titles(&existing.title, &item.title) {
                existing.alt_sources += 1;
                merged = true;
                break;
            }
        }
        if !merged { out.push(item); }
    }
    out
}

pub fn item_key(item: &Item) -> String {
    if !item.id.is_empty() { return format!("id:{}", item.id); }
    if !item.link.is_empty() { return format!("url:{}", item.link); }
    format!("title:{}", item.title)
}

pub fn category_label(slug: &str) -> &str {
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

pub fn format_item(index: usize, item: &Item, include_summary: bool) -> String {
    let mut line = format!("{}. {}", index + 1, item.title);
    if item.alt_sources > 0 {
        line.push_str(&format!("（另有 {} 家信源报道）", item.alt_sources));
    }
    line.push('\n');
    let mut meta: Vec<String> = Vec::new();
    if !item.source.is_empty() { meta.push(item.source.clone()); }
    if !item.category.is_empty() { meta.push(category_label(&item.category).to_string()); }
    if let Some(score) = item.score { meta.push(format!("AI 评分 {score:.0}")); }
    if !meta.is_empty() { line.push_str(&format!("   {}\n", meta.join(" · "))); }
    if include_summary && !item.summary.is_empty() {
        let short: String = item.summary.chars().take(180).collect();
        line.push_str(&format!("   {}\n", short.replace('\n', " ")));
    }
    if !item.link.is_empty() { line.push_str(&format!("   {}\n", item.link)); }
    if !item.original.is_empty() && item.original != item.link {
        line.push_str(&format!("   原文 {}\n", item.original));
    }
    line
}

pub fn uri_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub async fn backoff_left(ctx: &PluginContext) -> i64 {
    let until = ctx.kv_get("backoff_until").await.ok().flatten().and_then(|v| v.as_i64()).unwrap_or(0);
    (until - chrono::Utc::now().timestamp()).max(0)
}

pub async fn get_json(ctx: &PluginContext, base: &str, path: &str, cache: Option<&str>, poll: bool) -> Result<Option<Value>, String> {
    if poll {
        let left = backoff_left(ctx).await;
        if left > 0 { return Err(format!("AIHOT backoff {left}s")); }
    }
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut headers = serde_json::Map::new();
    headers.insert("Accept-Encoding".into(), json!("gzip"));
    headers.insert("User-Agent".into(), json!("acumen-ai-news/2.0"));
    let etag_key = cache.map(|c| format!("etag:{c}:{path}"));
    if let Some(key) = &etag_key {
        if let Some(tag) = ctx.kv_get(key).await.ok().flatten().and_then(|v| v.as_str().map(str::to_string)) {
            headers.insert("If-None-Match".into(), json!(tag));
        }
    }
    let response = ctx.http_request("GET", &url, Value::Object(headers), None, 768 * 1024).await.map_err(|e| e.to_string())?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
    let body = response.get("body").and_then(Value::as_str).unwrap_or("");
    if status == 304 { return Ok(None); }
    if status == 429 || status == 503 || status == 502 {
        let retry = response.pointer("/headers/retry-after").and_then(Value::as_str).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(60).clamp(1, 3600);
        let _ = ctx.kv_set("backoff_until", json!(chrono::Utc::now().timestamp() + retry)).await;
        return Err(format!("AIHOT HTTP {status}, retry after {retry}s"));
    }
    if !(200..300).contains(&status) {
        let detail = serde_json::from_str::<Value>(body).ok().and_then(|v| v.get("detail").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| body.chars().take(160).collect());
        return Err(format!("AIHOT HTTP {status}: {detail}"));
    }
    if let Some(key) = etag_key {
        if let Some(tag) = response.pointer("/headers/etag").and_then(Value::as_str) {
            let _ = ctx.kv_set(&key, json!(tag)).await;
        }
    }
    serde_json::from_str::<Value>(body).map(Some).map_err(|e| format!("AIHOT JSON: {e}"))
}

pub fn items_text(title: &str, items: &[Item], include_summary: bool) -> String {
    if items.is_empty() { return format!("{title}\n暂无资讯。"); }
    let mut out = format!("{title}\n");
    for (i, item) in items.iter().enumerate() {
        out.push_str(&format_item(i, item, include_summary));
    }
    out.push_str("\n数据来源：AIHOT (aihot.news)");
    out
}

pub fn hot_topics_value(value: &Value) -> Vec<Value> {
    value.get("items").and_then(Value::as_array).cloned()
        .or_else(|| value.get("topics").and_then(Value::as_array).cloned())
        .or_else(|| if value.is_array() { value.as_array().cloned() } else { None })
        .unwrap_or_default()
}

pub fn hot_topics_text(value: &Value) -> String {
    let list = hot_topics_value(value);
    if list.is_empty() { return "当前热点榜暂无条目。".to_string(); }
    let mut out = String::from("AIHOT 热点榜\n");
    for (i, item) in list.iter().take(10).enumerate() {
        let rank = item.get("rank").and_then(Value::as_u64).unwrap_or((i + 1) as u64);
        let title = pick_str(item, &["title"]);
        out.push_str(&format!("{rank}. {title}\n"));
        let summary = pick_str(item, &["summary"]);
        if !summary.is_empty() { out.push_str(&format!("   {}\n", summary.chars().take(120).collect::<String>())); }
        let count = item.get("sourceCount").and_then(Value::as_u64).unwrap_or(0);
        if count > 0 { out.push_str(&format!("   {count} 家信源\n")); }
    }
    out.push_str("\n数据来源：AIHOT (aihot.news)");
    out
}

pub fn report_text(label: &str, value: &Value) -> String {
    let report = value.get("report").unwrap_or(value);
    let lead_obj = report.get("lead").cloned().unwrap_or(Value::Null);
    let key = pick_str(report, &["date", "week", "month"]);
    let headline = pick_str(report, &["headline"]);
    let headline = if headline.is_empty() { pick_str(&lead_obj, &["title"]) } else { headline };
    let lead = pick_str(report, &["overview"]);
    let lead = if lead.is_empty() { pick_str(&lead_obj, &["leadParagraph"]) } else { lead };
    let mut out = if key.is_empty() { format!("AIHOT {label}\n") } else { format!("AIHOT {label} {key}\n") };
    if !headline.is_empty() { out.push_str(&format!("\n【{headline}】\n")); }
    if !lead.is_empty() { out.push_str(&format!("{}\n", lead.chars().take(500).collect::<String>())); }
    if let Some(sections) = report.get("sections").and_then(Value::as_array) {
        for section in sections {
            let section_label = pick_str(section, &["label"]);
            let items = parse_items_value(section);
            if items.is_empty() { continue; }
            out.push_str(&format!("\n▍{}\n", if section_label.is_empty() { "要闻" } else { &section_label }));
            for (i, item) in items.iter().take(4).enumerate() {
                out.push_str(&format_item(i, item, false));
            }
        }
    }
    let flashes = parse_items_value(report.get("flashes").unwrap_or(&Value::Null));
    if !flashes.is_empty() {
        out.push_str("\n▍快讯\n");
        for item in flashes.iter().take(8) {
            out.push_str(&format!("· {}\n", item.title));
        }
    }
    if out.lines().count() <= 2 { return format!("AIHOT {label} 暂无内容。"); }
    out.push_str("\n数据来源：AIHOT (aihot.news)");
    out
}

pub fn markdown_table_text(md: &str, limit: usize) -> String {
    let mut lines: Vec<&str> = md.lines().filter(|l| l.trim_start().starts_with('|') && !l.contains("---")).collect();
    if lines.is_empty() { return md.chars().take(1500).collect(); }
    let header = lines.remove(0);
    let cols = header.matches('|').count().saturating_sub(1);
    let keep = cols.min(6);
    let mut out = String::new();
    for (i, line) in lines.into_iter().take(limit).enumerate() {
        let cells: Vec<&str> = line.trim().trim_matches('|').split('|').map(str::trim).collect();
        let mut row = format!("{}. ", i + 1);
        for cell in cells.iter().take(keep) {
            let plain = strip_links(cell);
            row.push_str(&format!("{plain} · "));
        }
        out.push_str(row.trim_end_matches(" · ").trim());
        out.push('\n');
    }
    out
}

fn strip_links(cell: &str) -> String {
    let mut out = String::new();
    let mut rest = cell;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        if let Some(mid) = rest[start..].find("](") {
            let text = &rest[start + 1..start + mid];
            out.push_str(text);
            if let Some(end) = rest[start + mid + 2..].find(')') {
                rest = &rest[start + mid + 2 + end + 1..];
                continue;
            }
        }
        rest = &rest[start + 1..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

pub fn reset_events(value: &Value) -> Vec<Value> {
    value.get("events").and_then(Value::as_array).cloned()
        .or_else(|| value.get("items").and_then(Value::as_array).cloned())
        .or_else(|| if value.is_array() { value.as_array().cloned() } else { None })
        .unwrap_or_default()
}

pub fn reset_event_view(event: &Value) -> (String, String, String, String) {
    let id = pick_str(event, &["id"]);
    let title = pick_str(event, &["title"]);
    let status = event.pointer("/presentation/status").and_then(Value::as_str).map(str::to_string)
        .filter(|s| !s.is_empty()).unwrap_or_else(|| pick_str(event, &["status"]));
    let schedule = event.pointer("/schedule/label").and_then(Value::as_str).map(str::to_string)
        .filter(|s| !s.is_empty()).or_else(|| event.pointer("/schedule/from").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
    (id, title, status, schedule)
}

pub fn resets_text(value: &Value) -> String {
    let events = reset_events(value);
    if events.is_empty() { return "最近 7 天没有额度重置事件。".to_string(); }
    let mut out = String::from("额度重置\n");
    for event in events.iter().take(12) {
        let (_id, title, status, schedule) = reset_event_view(event);
        let label = if status.is_empty() { String::new() } else { format!(" [{status}]") };
        out.push_str(&format!("· {title}{label}\n"));
        if !schedule.is_empty() { out.push_str(&format!("  {schedule}\n")); }
        if let Some(text) = event.pointer("/posts/0/text").and_then(Value::as_str) {
            out.push_str(&format!("  {}\n", text.chars().take(120).collect::<String>()));
        }
    }
    out
}

pub async fn get_text(ctx: &PluginContext, base: &str, path: &str) -> Result<String, String> {
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let headers = json!({"Accept-Encoding": "gzip", "User-Agent": "acumen-ai-news/2.0"});
    let response = ctx.http_request("GET", &url, headers, None, 768 * 1024).await.map_err(|e| e.to_string())?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
    if !(200..300).contains(&status) {
        return Err(format!("AIHOT HTTP {status} for {path}"));
    }
    Ok(response.get("body").and_then(Value::as_str).unwrap_or("").to_string())
}
