use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::collections::HashSet;

use crate::cfg::{request_timeout_ms, summary_max_chars};

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub reason: String,
    pub link: String,
    pub original: String,
    pub source: String,
    pub category: String,
    pub score: Option<f64>,
    pub published_at: i64,
    pub alt_sources: usize,
}

pub fn pick_str(v: &Value, keys: &[&str]) -> String {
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
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|d| d.timestamp())
        .unwrap_or(0)
}

pub fn clean_source_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in ["（RSS）", "(RSS)", "（rss）", "(rss)"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim().to_string();
        }
    }
    s
}

fn clean_inline(raw: &str) -> String {
    let s = raw.replace("<![CDATA[", "").replace("]]>", "");
    let mut out = String::new();
    let mut in_tag = false;
    for ch in s.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse_item(v: &Value) -> Item {
    let links = v.get("links").cloned().unwrap_or(Value::Null);
    let id = pick_str(v, &["id", "publicId"]);
    let title = clean_inline(&pick_str(v, &["title"]));
    let reason = pick_str(v, &["reason"]);
    let mut summary = pick_str(v, &["summary", "digest"]);
    if summary.is_empty() {
        summary = reason.clone();
    }
    let link = pick_str(&links, &["aihot"]);
    let link = if link.is_empty() {
        pick_str(v, &["url", "link"])
    } else {
        link
    };
    let original = {
        let o = pick_str(&links, &["original"]);
        if o.is_empty() {
            pick_str(v, &["originalUrl", "original_url"])
        } else {
            o
        }
    };
    let source = v
        .pointer("/source/name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| v.get("source").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let category = pick_str(v, &["category"]);
    let score = v.get("score").and_then(|s| {
        s.as_f64()
            .or_else(|| s.as_str().and_then(|t| t.trim().parse::<f64>().ok()))
    });
    let published_at = parse_ts(&pick_str(
        v,
        &["publishedAt", "published_at", "discoveredAt"],
    ));
    Item {
        id,
        title,
        summary,
        reason,
        link,
        original,
        source: clean_source_name(&source),
        category,
        score,
        published_at,
        alt_sources: 0,
    }
}

pub fn parse_items_value(value: &Value) -> Vec<Item> {
    let arr = value
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| {
            value
                .pointer("/data/items")
                .and_then(Value::as_array)
                .cloned()
        })
        .or_else(|| value.get("data").and_then(Value::as_array).cloned())
        .or_else(|| value.get("entries").and_then(Value::as_array).cloned())
        .or_else(|| {
            if value.is_array() {
                value.as_array().cloned()
            } else {
                None
            }
        })
        .unwrap_or_default();
    arr.iter()
        .map(parse_item)
        .filter(|it| !it.title.trim().is_empty())
        .collect()
}

fn similar_titles(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ca: Vec<char> = a
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    let cb: Vec<char> = b
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if ca.len() < 6 || cb.len() < 6 {
        return false;
    }
    let pairs = |v: &[char]| -> HashSet<String> {
        v.windows(2).map(|w| w.iter().collect::<String>()).collect()
    };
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
                existing.alt_sources += 1 + item.alt_sources;
                merged = true;
                break;
            }
        }
        if !merged {
            out.push(item);
        }
    }
    out
}

pub fn item_key(item: &Item) -> String {
    if !item.id.is_empty() {
        return format!("id:{}", item.id);
    }
    if !item.link.is_empty() {
        return format!("url:{}", item.link);
    }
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
        other => other,
    }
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

fn fnv_hex(input: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

fn header_get<'a>(headers: &'a Value, name: &str) -> Option<&'a str> {
    let obj = headers.as_object()?;
    if let Some(v) = obj.get(name).and_then(Value::as_str) {
        return Some(v);
    }
    for (k, v) in obj {
        if k.eq_ignore_ascii_case(name) {
            return v.as_str();
        }
    }
    None
}

fn resolve_location(current_url: &str, loc: &str) -> Option<String> {
    let loc = loc.trim();
    if loc.is_empty() {
        return None;
    }
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return Some(loc.to_string());
    }
    let (scheme, rest) = current_url.split_once("://")?;
    let host = rest.split('/').next().unwrap_or("");
    if loc.starts_with('/') {
        Some(format!("{scheme}://{host}{loc}"))
    } else {
        Some(format!("{scheme}://{host}/{loc}"))
    }
}

async fn http_get_body(
    ctx: &PluginContext,
    cfg: &Value,
    url: &str,
    extra_headers: Value,
    max_bytes: u64,
) -> Result<Value, String> {
    let timeout_ms = request_timeout_ms(cfg);
    let mut headers = json!({"Accept-Encoding": "gzip", "User-Agent": "acumen-ai-news/1.2"});
    if let (Some(h), Some(extra)) = (headers.as_object_mut(), extra_headers.as_object()) {
        for (k, v) in extra {
            h.insert(k.clone(), v.clone());
        }
    }
    let mut cur_url = url.to_string();
    for _ in 0..=3 {
        let params = json!({
            "method": "GET", "url": cur_url, "headers": headers,
            "max_bytes": max_bytes, "timeout_ms": timeout_ms,
        });
        let response = ctx
            .call_timeout("http_request", params, timeout_ms + 5000)
            .await
            .map_err(|e| format!("HTTP 请求失败（{}）", e.code))?;
        let status = response.get("status").and_then(Value::as_u64).unwrap_or(0);
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = header_get(response.get("headers").unwrap_or(&Value::Null), "location")
                .unwrap_or("");
            if let Some(next) = resolve_location(&cur_url, loc) {
                cur_url = next;
                continue;
            }
        }
        return Ok(response);
    }
    Err("HTTP 重定向次数过多".into())
}

pub async fn backoff_left(ctx: &PluginContext) -> i64 {
    let until = ctx
        .kv_get("backoff_until")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    (until - chrono::Utc::now().timestamp()).max(0)
}

async fn note_rate_limit(ctx: &PluginContext, response: &Value, status: u64) {
    if status == 429 || status == 503 || status == 502 {
        let retry = response
            .get("headers")
            .and_then(|h| header_get(h, "retry-after"))
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(60)
            .clamp(1, 3600);
        let _ = ctx
            .kv_set(
                "backoff_until",
                json!(chrono::Utc::now().timestamp() + retry),
            )
            .await;
    }
}

pub async fn get_json(
    ctx: &PluginContext,
    cfg: &Value,
    base: &str,
    path: &str,
    cache_ns: Option<&str>,
    conditional: bool,
) -> Result<Option<Value>, String> {
    let left = backoff_left(ctx).await;
    if left > 0 {
        return Err(format!("AIHOT 限流冷却中（剩余 {left} 秒）"));
    }
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let cache_key = cache_ns.map(|ns| format!("http_cache:{}", fnv_hex(&format!("{ns}|{path}"))));
    let cached: Option<Value> = match &cache_key {
        Some(k) => ctx.kv_get(k).await.ok().flatten(),
        None => None,
    };
    let mut extra = json!({"Accept": "application/json"});
    if conditional {
        if let Some(tag) = cached
            .as_ref()
            .and_then(|c| c.get("etag"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            extra["If-None-Match"] = json!(tag);
        }
    }
    let response = http_get_body(ctx, cfg, &url, extra, 768 * 1024).await?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0);
    if status == 304 {
        if let Some(v) = cached
            .as_ref()
            .and_then(|c| c.get("value"))
            .filter(|v| v.is_object() || v.is_array())
        {
            return Ok(Some(v.clone()));
        }
        return Ok(None);
    }
    note_rate_limit(ctx, &response, status).await;
    if !(200..300).contains(&status) {
        let body = response.get("body").and_then(Value::as_str).unwrap_or("");
        let detail = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v.get("detail").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| body.chars().take(120).collect());
        return Err(format!("AIHOT HTTP {status}：{detail}"));
    }
    let body = response.get("body").and_then(Value::as_str).unwrap_or("");
    let parsed: Value =
        serde_json::from_str(body).map_err(|e| format!("AIHOT 响应解析失败：{e}"))?;
    if let Some(k) = &cache_key {
        let etag = header_get(response.get("headers").unwrap_or(&Value::Null), "etag")
            .map(str::to_string)
            .or_else(|| {
                cached
                    .as_ref()
                    .and_then(|c| c.get("etag"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let _ = ctx.kv_set(k, json!({"etag": etag, "value": parsed})).await;
    }
    Ok(Some(parsed))
}

pub async fn get_text(
    ctx: &PluginContext,
    cfg: &Value,
    base: &str,
    path: &str,
) -> Result<String, String> {
    let left = backoff_left(ctx).await;
    if left > 0 {
        return Err(format!("AIHOT 限流冷却中（剩余 {left} 秒）"));
    }
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let extra = json!({"Accept": "text/markdown, text/plain, */*"});
    let response = http_get_body(ctx, cfg, &url, extra, 1024 * 1024).await?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0);
    note_rate_limit(ctx, &response, status).await;
    if !(200..300).contains(&status) {
        return Err(format!("AIHOT HTTP {status}（{path}）"));
    }
    Ok(response
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string())
}

pub async fn get_board_markdown(
    ctx: &PluginContext,
    cfg: &Value,
    base: &str,
    path: &str,
    cache_minutes: u64,
) -> Result<String, String> {
    let key = format!("board_cache:{}", fnv_hex(path));
    let now = crate::cfg::now_secs();
    if cache_minutes > 0 {
        if let Some(c) = ctx.kv_get(&key).await.ok().flatten() {
            let at = c.get("fetched_at").and_then(Value::as_i64).unwrap_or(0);
            let md = c.get("md").and_then(Value::as_str).unwrap_or("");
            if !md.is_empty() && now - at >= 0 && now - at < (cache_minutes * 60) as i64 {
                return Ok(md.to_string());
            }
        }
    }
    let md = get_text(ctx, cfg, base, path).await?;
    let _ = ctx.kv_set(&key, json!({"fetched_at": now, "md": md})).await;
    Ok(md)
}

// ===================== RSS =====================

fn xml_block_text(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = block.find(&open)?;
    let gt = block[start..].find('>')? + start;
    let rest = &block[gt + 1..];
    let close = format!("</{tag}>");
    let end = rest.find(&close)?;
    let text = clean_inline(&rest[..end]);
    if text.is_empty() { None } else { Some(text) }
}

fn xml_href(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = block.find(&open)?;
    let gt = block[start..].find('>')? + start;
    let head = &block[start..gt];
    let pos = head.find("href=")? + 5;
    let quote = head[pos..].chars().next()?;
    let rest = &head[pos + 1..];
    let end = rest.find(quote)?;
    let v = rest[..end].trim().to_string();
    if v.is_empty() { None } else { Some(v) }
}

fn host_of_url(url: &str) -> String {
    if let Some((_, rest)) = url.split_once("://") {
        let host = rest.split('/').next().unwrap_or("");
        return host.strip_prefix("www.").unwrap_or(host).to_string();
    }
    String::new()
}

pub fn parse_rss(xml: &str, feed_url: &str) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut rest = xml;
    loop {
        let item_at = rest.find("<item");
        let entry_at = rest.find("<entry");
        let (tag, start) = match (item_at, entry_at) {
            (Some(a), Some(b)) if a <= b => ("item", a),
            (Some(a), None) => ("item", a),
            (_, Some(b)) => ("entry", b),
            (None, None) => break,
        };
        let close = format!("</{tag}>");
        let Some(rel_end) = rest[start..].find(&close) else {
            break;
        };
        let block = &rest[start..start + rel_end];
        rest = &rest[start + rel_end + close.len()..];
        let Some(title) = xml_block_text(block, "title") else {
            continue;
        };
        let link = xml_block_text(block, "link")
            .or_else(|| xml_href(block, "link"))
            .unwrap_or_default();
        let summary = xml_block_text(block, "description")
            .or_else(|| xml_block_text(block, "summary"))
            .or_else(|| xml_block_text(block, "content"))
            .unwrap_or_default();
        let summary: String = summary.chars().take(600).collect();
        let published_at = xml_block_text(block, "pubDate")
            .and_then(|s| {
                chrono::DateTime::parse_from_rfc2822(&s)
                    .ok()
                    .map(|d| d.timestamp())
            })
            .or_else(|| xml_block_text(block, "published").map(|s| parse_ts(&s)))
            .or_else(|| xml_block_text(block, "updated").map(|s| parse_ts(&s)))
            .unwrap_or(0);
        let source = xml_block_text(block, "source").unwrap_or_else(|| host_of_url(feed_url));
        let guid = xml_block_text(block, "guid")
            .or_else(|| xml_block_text(block, "id"))
            .unwrap_or_default();
        if items.iter().all(|it| it.title != title) {
            items.push(Item {
                id: guid,
                title,
                summary,
                link,
                source: clean_source_name(&source),
                published_at,
                ..Default::default()
            });
        }
    }
    items
}

// ===================== 报告（日报/周报/月报） =====================

#[derive(Clone, Debug)]
pub struct ReportSection {
    pub label: String,
    pub summary: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub kind: String,
    pub label: String,
    pub kicker_en: String,
    pub key: String,
    pub headline: String,
    pub lead: String,
    pub subtitle: String,
    pub link: String,
    pub generated_at: i64,
    pub sections: Vec<ReportSection>,
    pub flashes: Vec<Item>,
    pub highlights: Vec<Item>,
}

pub fn report_meta(kind: &str) -> (&'static str, &'static str, &'static str) {
    match kind {
        "weekly" => ("周报", "AI 周报", "AI WEEKLY"),
        "monthly" => ("月报", "AI 月报", "AI MONTHLY"),
        _ => ("日报", "AI 日报", "AI DAILY"),
    }
}

fn section_items(v: &Value) -> Vec<Item> {
    v.get("items")
        .and_then(Value::as_array)
        .or_else(|| v.get("entries").and_then(Value::as_array))
        .or_else(|| v.get("articles").and_then(Value::as_array))
        .map(|arr| {
            arr.iter()
                .map(parse_item)
                .filter(|it| !it.title.trim().is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_report(value: &Value, kind: &str) -> Report {
    let (noun, default_title, kicker_en) = report_meta(kind);
    let label = if kind == "daily" { noun } else { default_title };
    let label = label.to_string();
    let report = value.get("report").unwrap_or(value);
    let lead_obj = report.get("lead").cloned().unwrap_or(Value::Null);
    let key = pick_str(report, &["date", "week", "month"]);
    let headline = {
        let h = pick_str(report, &["headline"]);
        if h.is_empty() {
            pick_str(&lead_obj, &["title"])
        } else {
            h
        }
    };
    let lead = {
        let o = pick_str(report, &["overview"]);
        if o.is_empty() {
            pick_str(&lead_obj, &["leadParagraph"])
        } else {
            o
        }
    };
    let generated_at = parse_ts(&pick_str(report, &["generatedAt"]));
    let link = pick_str(report.get("links").unwrap_or(&Value::Null), &["aihot"]);
    let raw_sections = report
        .get("sections")
        .and_then(Value::as_array)
        .or_else(|| report.get("blocks").and_then(Value::as_array));
    let mut sections: Vec<ReportSection> = Vec::new();
    if let Some(arr) = raw_sections {
        for sec in arr {
            let items = section_items(sec);
            if items.is_empty() {
                continue;
            }
            let sec_label = {
                let l = pick_str(sec, &["label", "title", "name"]);
                if l.is_empty() {
                    "要闻".to_string()
                } else {
                    l
                }
            };
            let summary = pick_str(sec, &["summary", "description", "overview"]);
            sections.push(ReportSection {
                label: sec_label,
                summary,
                items,
            });
        }
    }
    let highlights: Vec<Item> = report
        .get("highlights")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(parse_item)
                .filter(|it| !it.title.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    if sections.is_empty() && !highlights.is_empty() {
        sections.push(ReportSection {
            label: "今日看点".into(),
            summary: String::new(),
            items: highlights.clone(),
        });
    }
    let flashes: Vec<Item> = report
        .get("flashes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(parse_item)
                .filter(|it| !it.title.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    let edition = if key.is_empty() {
        format!("AIHOT {noun}")
    } else if kind == "weekly" {
        match key.split_once("-W") {
            Some((y, w)) if w.parse::<u32>().is_ok() => {
                format!("{y} 年第 {} 周", w.parse::<u32>().unwrap_or(0))
            }
            _ => key.clone(),
        }
    } else if kind == "monthly" {
        match key.split_once('-') {
            Some((y, m)) if m.parse::<u32>().is_ok() => {
                format!("{y} 年 {} 月", m.parse::<u32>().unwrap_or(0))
            }
            _ => key.clone(),
        }
    } else {
        key.clone()
    };
    let ps = pick_str(report, &["periodStart"]);
    let pe = pick_str(report, &["periodEnd"]);
    let subtitle = if !ps.is_empty() && !pe.is_empty() {
        let short = |d: &str| {
            d.get(5..)
                .map(|m| m.replace('-', "."))
                .unwrap_or_else(|| d.to_string())
        };
        format!("{edition} · {}—{}", short(&ps), short(&pe))
    } else {
        edition
    };
    Report {
        kind: kind.to_string(),
        label,
        kicker_en: kicker_en.to_string(),
        key,
        headline,
        lead,
        subtitle,
        link,
        generated_at,
        sections,
        flashes,
        highlights,
    }
}

pub fn report_selection(
    report: &Report,
    budget: usize,
) -> (Vec<(String, String, Vec<(usize, Item, bool)>)>, usize) {
    let mut clean: Vec<(String, String, Vec<Item>)> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    for sec in &report.sections {
        let mut items = Vec::new();
        for it in &sec.items {
            let k = item_key(it);
            if used.insert(k) {
                items.push(it.clone());
            }
        }
        if !items.is_empty() {
            clean.push((sec.label.clone(), sec.summary.clone(), items));
        }
    }
    let total = clean.iter().map(|(_, _, v)| v.len()).sum::<usize>() + report.flashes.len();
    let mut budget_left = budget.max(1);
    let mut picked: Vec<Vec<(usize, Item)>> = clean.iter().map(|_| Vec::new()).collect();
    loop {
        let mut progressed = false;
        for i in 0..clean.len() {
            if budget_left == 0 {
                break;
            }
            let next_idx = picked[i].len();
            if next_idx < clean[i].2.len() {
                picked[i].push((0, clean[i].2[next_idx].clone()));
                budget_left -= 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    let mut groups: Vec<(String, String, Vec<(usize, Item, bool)>)> = Vec::new();
    for i in 0..clean.len() {
        if picked[i].is_empty() {
            continue;
        }
        let rows: Vec<(usize, Item, bool)> = picked[i]
            .drain(..)
            .map(|(_, it)| (0usize, it, false))
            .collect();
        groups.push((clean[i].0.clone(), clean[i].1.clone(), rows));
    }
    if budget_left > 0 {
        let mut flashes = Vec::new();
        for f in &report.flashes {
            if flashes.len() >= budget_left {
                break;
            }
            let k = item_key(f);
            if used.insert(k) {
                flashes.push((0usize, f.clone(), true));
            }
        }
        if !flashes.is_empty() {
            groups.push(("快讯".into(), String::new(), flashes));
        }
    }
    let mut no = 0usize;
    for (_, _, rows) in groups.iter_mut() {
        for (slot_no, _, _) in rows.iter_mut() {
            no += 1;
            *slot_no = no;
        }
    }
    (groups, total)
}

pub fn report_is_empty(report: &Report) -> bool {
    report.headline.is_empty()
        && report.lead.is_empty()
        && report.sections.iter().all(|s| s.items.is_empty())
        && report.flashes.is_empty()
        && report.highlights.is_empty()
}

// ===================== 热点榜 =====================

#[derive(Clone, Debug, Default)]
pub struct HotTopicView {
    pub rank: u64,
    pub title: String,
    pub summary: String,
    pub source_count: u64,
    pub participant_count: u64,
    pub signal_count: u64,
    pub source_names: Vec<String>,
    pub latest_at: i64,
    pub story_public_id: String,
    pub link: String,
    pub original: String,
}

pub fn parse_hot_topics(value: &Value) -> Vec<HotTopicView> {
    let arr = value
        .get("items")
        .and_then(Value::as_array)
        .or_else(|| value.get("topics").and_then(Value::as_array))
        .or_else(|| value.get("data").and_then(Value::as_array))
        .cloned()
        .or_else(|| {
            if value.is_array() {
                value.as_array().cloned()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let mut out: Vec<HotTopicView> = Vec::new();
    for (i, v) in arr.iter().enumerate() {
        let title = clean_inline(&pick_str(v, &["title"]));
        if title.is_empty() {
            continue;
        }
        let links = v.get("links").cloned().unwrap_or(Value::Null);
        let mut story_public_id = pick_str(v, &["storyPublicId"]);
        let links_story = pick_str(&links, &["story"]);
        if story_public_id.is_empty() && !links_story.is_empty() {
            story_public_id = links_story
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
        }
        let aihot = pick_str(&links, &["aihot"]);
        let link = if !links_story.is_empty() {
            links_story
        } else if !aihot.is_empty() {
            aihot
        } else {
            pick_str(v, &["url"])
        };
        let mut names: Vec<String> = Vec::new();
        if let Some(sa) = v.get("sourceNames").and_then(Value::as_array) {
            for n in sa {
                if let Some(s) = n.as_str() {
                    let c = clean_source_name(s);
                    if !c.is_empty() && !names.contains(&c) && names.len() < 3 {
                        names.push(c);
                    }
                }
            }
        }
        let summary = pick_str(v, &["summary", "digest"]);
        out.push(HotTopicView {
            rank: v
                .get("rank")
                .and_then(Value::as_u64)
                .unwrap_or((i + 1) as u64),
            title,
            summary: summary
                .split("\n\n")
                .next()
                .unwrap_or("")
                .trim()
                .to_string(),
            source_count: v.get("sourceCount").and_then(Value::as_u64).unwrap_or(0),
            participant_count: v
                .get("participantCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            signal_count: v.get("signalCount").and_then(Value::as_u64).unwrap_or(0),
            source_names: names,
            latest_at: parse_ts(&pick_str(v, &["latestAt"])),
            story_public_id,
            link,
            original: pick_str(&links, &["original"]),
        });
    }
    if out.iter().all(|t| t.rank > 0) {
        out.sort_by_key(|t| t.rank);
    }
    out
}

// ===================== 模型榜 / 价格榜 Markdown =====================

#[derive(Clone, Debug)]
pub struct BoardCol {
    pub label: String,
    pub numeric: bool,
    pub kind: String,
}

#[derive(Clone, Debug)]
pub struct BoardRow {
    pub rank: u64,
    pub name: String,
    pub provider: String,
    pub link: String,
    pub cells: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct BoardTable {
    pub cols: Vec<BoardCol>,
    pub rows: Vec<BoardRow>,
    pub updated_at: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ColKind {
    Rank,
    Model,
    Provider,
    Score,
    Price,
    Input,
    Output,
    Cache,
    Blended,
    Context,
    Release,
    Other,
}

fn col_kind(header: &str) -> ColKind {
    let h = header.trim();
    if h.contains("名次") || h.contains("排名") {
        ColKind::Rank
    } else if h.contains("模型") {
        ColKind::Model
    } else if h.contains("厂商") || h.contains("开发方") {
        ColKind::Provider
    } else if h.contains("评分") {
        ColKind::Score
    } else if h.contains("缓存") {
        ColKind::Cache
    } else if h.contains("输入") {
        ColKind::Input
    } else if h.contains("输出") {
        ColKind::Output
    } else if h.contains("折算") || h.contains("一般用量") || h.contains("编程用量") {
        ColKind::Blended
    } else if h.contains("上下文") {
        ColKind::Context
    } else if h.contains("价格") {
        ColKind::Price
    } else if h.contains("上线") {
        ColKind::Release
    } else {
        ColKind::Other
    }
}

fn split_row(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .split('|')
        .map(|s| s.trim().to_string())
        .collect()
}

fn is_separator_row(line: &str) -> bool {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    !inner.trim().is_empty()
        && inner.split('|').all(|cell| {
            cell.trim()
                .chars()
                .all(|c| c == '-' || c == ':' || c.is_whitespace())
        })
}

fn clean_md_cell(cell: &str) -> String {
    cell.replace("**", "")
        .replace('\u{60}', "")
        .trim()
        .to_string()
}

fn parse_model_link(cell: &str) -> (String, String) {
    let trimmed = cell.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((label, tail)) = rest.split_once("](") {
            let name = label.trim().to_string();
            let url = tail.split(')').next().unwrap_or("").trim().to_string();
            if !name.is_empty() {
                return (name, url);
            }
        }
    }
    (clean_md_cell(trimmed), String::new())
}

fn clean_cell(raw: &str) -> String {
    let s = clean_md_cell(raw);
    if s.is_empty() || s == "—" || s == "-" {
        String::new()
    } else {
        s
    }
}

fn strip_parens(raw: &str) -> String {
    let head = raw.split(['（', '(']).next().unwrap_or(raw).trim();
    head.to_string()
}

fn compact_price(raw: &str) -> String {
    strip_parens(&clean_md_cell(raw))
}

fn compact_pair_price(raw: &str) -> String {
    let head = strip_parens(&clean_md_cell(raw));
    head.split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

fn first_int(text: &str) -> Option<u64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

pub fn parse_markdown_board(md: &str, prices: bool, limit: usize) -> Option<BoardTable> {
    let mut updated_at = String::new();
    for line in md.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("- 更新：") {
            updated_at = rest.trim().to_string();
        }
    }
    let mut has_ranked_heading = false;
    for line in md.lines() {
        if let Some(h) = line.trim().strip_prefix("## ") {
            if h.starts_with("排名") || h.starts_with("价格") {
                has_ranked_heading = true;
                break;
            }
        }
    }
    let mut in_preferred = false;
    let mut header_kinds: Option<Vec<ColKind>> = None;
    let mut raw_rows: Vec<Vec<String>> = Vec::new();
    for raw in md.lines() {
        let line = raw.trim();
        if let Some(h) = line.strip_prefix("## ") {
            if header_kinds.is_some() && !raw_rows.is_empty() {
                break;
            }
            in_preferred = h.starts_with("排名") || h.starts_with("价格");
            continue;
        }
        if !line.starts_with('|') {
            if header_kinds.is_some() && !raw_rows.is_empty() {
                break;
            }
            continue;
        }
        if has_ranked_heading && !in_preferred {
            continue;
        }
        if is_separator_row(line) {
            continue;
        }
        let cells = split_row(line);
        if header_kinds.is_none() {
            if !cells.iter().any(|c| col_kind(c) == ColKind::Model) {
                continue;
            }
            header_kinds = Some(cells.iter().map(|c| col_kind(c)).collect());
            continue;
        }
        let kinds = header_kinds.as_ref().unwrap();
        if cells.len() != kinds.len() {
            continue;
        }
        raw_rows.push(cells);
    }
    let kinds = header_kinds?;
    if raw_rows.is_empty() {
        return None;
    }

    let mut wanted: Vec<ColKind> = if prices {
        vec![ColKind::Input, ColKind::Output, ColKind::Blended]
    } else {
        vec![ColKind::Score, ColKind::Price, ColKind::Release]
    };
    if !prices {
        let has_price = kinds.contains(&ColKind::Price);
        let has_score = kinds.contains(&ColKind::Score);
        wanted = if has_price && has_score {
            vec![ColKind::Score, ColKind::Price]
        } else if has_price {
            vec![ColKind::Price, ColKind::Release]
        } else {
            vec![ColKind::Score, ColKind::Release]
        };
    }
    let max_extra = if prices { 3 } else { 2 };
    let mut chosen: Vec<(usize, ColKind)> = Vec::new();
    for w in wanted {
        if let Some(idx) = kinds.iter().position(|k| *k == w) {
            chosen.push((idx, w));
        }
        if chosen.len() >= max_extra {
            break;
        }
    }
    if chosen.is_empty() {
        for (i, k) in kinds.iter().enumerate() {
            if !matches!(
                k,
                ColKind::Rank | ColKind::Model | ColKind::Provider | ColKind::Other
            ) {
                chosen.push((i, *k));
                if chosen.len() >= max_extra {
                    break;
                }
            }
        }
    }

    let cols: Vec<BoardCol> = chosen
        .iter()
        .map(|(_, k)| match k {
            ColKind::Score => BoardCol {
                label: "评分".into(),
                numeric: true,
                kind: "score".into(),
            },
            ColKind::Price => BoardCol {
                label: "输入/输出".into(),
                numeric: false,
                kind: "pair".into(),
            },
            ColKind::Input => BoardCol {
                label: "输入".into(),
                numeric: true,
                kind: "price".into(),
            },
            ColKind::Output => BoardCol {
                label: "输出".into(),
                numeric: true,
                kind: "price".into(),
            },
            ColKind::Blended => BoardCol {
                label: "折算价".into(),
                numeric: true,
                kind: "price".into(),
            },
            ColKind::Release => BoardCol {
                label: "上线".into(),
                numeric: false,
                kind: "date".into(),
            },
            _ => BoardCol {
                label: "数值".into(),
                numeric: false,
                kind: "text".into(),
            },
        })
        .collect();

    let rank_idx = kinds.iter().position(|k| *k == ColKind::Rank);
    let model_idx = kinds.iter().position(|k| *k == ColKind::Model)?;
    let prov_idx = kinds.iter().position(|k| *k == ColKind::Provider);

    let mut rows: Vec<BoardRow> = Vec::new();
    for cells in raw_rows.into_iter().take(limit.max(1)) {
        let (name, link) = parse_model_link(&cells[model_idx]);
        if name.is_empty() {
            continue;
        }
        let rank = rank_idx
            .and_then(|i| first_int(&cells[i]))
            .unwrap_or((rows.len() + 1) as u64);
        let provider = prov_idx.map(|i| clean_cell(&cells[i])).unwrap_or_default();
        let out_cells: Vec<String> = chosen
            .iter()
            .map(|(idx, k)| match k {
                ColKind::Price => compact_pair_price(&cells[*idx]),
                ColKind::Input | ColKind::Output | ColKind::Blended | ColKind::Score => {
                    compact_price(&cells[*idx])
                }
                ColKind::Release => {
                    let v = clean_cell(&cells[*idx]);
                    if v.len() >= 10 {
                        v[5..10].to_string()
                    } else {
                        v
                    }
                }
                _ => clean_cell(&cells[*idx]),
            })
            .collect();
        rows.push(BoardRow {
            rank,
            name,
            provider,
            link,
            cells: out_cells,
        });
    }
    if rows.is_empty() {
        return None;
    }
    Some(BoardTable {
        cols,
        rows,
        updated_at,
    })
}

// ===================== 额度重置 =====================

#[derive(Clone, Debug, Default)]
pub struct ResetEventView {
    pub id: String,
    pub title: String,
    pub status: String,
    pub status_zh: String,
    pub status_class: String,
    pub schedule_label: String,
    pub condition: String,
    pub post_text: String,
    pub post_url: String,
    pub link: String,
    pub recency: i64,
}

pub fn reset_status_label(status: &str) -> (&'static str, &'static str) {
    match status.trim() {
        "announced" => ("已预告", "st-live"),
        "in_progress" => ("进行中", "st-live"),
        "confirmed" => ("已确认", "st-confirmed"),
        "expired_unconfirmed" => ("预计已过·待确认", "st-wait"),
        "likely_completed" => ("预计已落地", "st-wait"),
        _ => ("状态未知", "st-wait"),
    }
}

pub fn is_reset_upcoming(status: &str) -> bool {
    matches!(status.trim(), "announced" | "in_progress")
}

pub fn is_reset_confirmed(status: &str) -> bool {
    status.trim() == "confirmed"
}

fn clean_opt(raw: String) -> String {
    let t = raw.trim();
    if t.is_empty() || t == "None" || t == "null" {
        String::new()
    } else {
        t.to_string()
    }
}

fn fmt_iso_short(s: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        let local = dt.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap());
        return local.format("%m-%d %H:%M").to_string();
    }
    String::new()
}

pub fn parse_reset_events(value: &Value) -> Vec<ResetEventView> {
    let feed = value.get("feed").unwrap_or(value);
    let arr = feed
        .get("events")
        .and_then(Value::as_array)
        .or_else(|| feed.get("items").and_then(Value::as_array))
        .cloned()
        .or_else(|| {
            if value.is_array() {
                value.as_array().cloned()
            } else {
                None
            }
        })
        .unwrap_or_default();
    let mut out: Vec<ResetEventView> = Vec::new();
    for v in arr.iter() {
        let id = clean_opt(pick_str(v, &["id"]));
        let presentation = v.get("presentation").cloned().unwrap_or(Value::Null);
        let status = {
            let p = pick_str(&presentation, &["status"]);
            if p.is_empty() {
                pick_str(v, &["status"])
            } else {
                p
            }
        };
        let display_label = pick_str(v, &["displayLabel", "label"]);
        let title = {
            let t = clean_opt(pick_str(v, &["title"]));
            if t.is_empty() {
                if display_label.is_empty() {
                    "额度重置".into()
                } else {
                    display_label.clone()
                }
            } else {
                t
            }
        };
        if id.is_empty() && title == "额度重置" {
            continue;
        }
        let schedule = v.get("schedule").cloned().unwrap_or(Value::Null);
        let estimate = v.get("estimate").cloned().unwrap_or(Value::Null);
        let mut schedule_label = clean_opt(pick_str(&schedule, &["label"]));
        if schedule_label.is_empty() {
            schedule_label = clean_opt(pick_str(&estimate, &["label"]));
        }
        if schedule_label.is_empty() {
            let from = pick_str(&schedule, &["from"]);
            let through = pick_str(&schedule, &["through"]);
            if !from.is_empty() && !through.is_empty() && from != through {
                schedule_label = format!("{} — {}", fmt_iso_short(&from), fmt_iso_short(&through));
            } else if !from.is_empty() {
                schedule_label = format!("窗口 {}", fmt_iso_short(&from));
            }
        }
        let mut cond_parts: Vec<String> = Vec::new();
        for s in [
            clean_opt(pick_str(&presentation, &["productsZh"])),
            clean_opt(pick_str(&presentation, &["audienceZh"])),
            clean_opt(pick_str(v, &["scope"])),
        ] {
            if !s.is_empty() && !cond_parts.contains(&s) {
                cond_parts.push(s);
            }
        }
        let mut posts: Vec<(&Value, i64)> = v
            .get("posts")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|p| (p, parse_ts(&pick_str(p, &["publishedAt"]))))
                    .collect()
            })
            .unwrap_or_default();
        posts.sort_by_key(|(_, ts)| std::cmp::Reverse(*ts));
        let (post_text, post_url) = if let Some((p, _)) = posts.first() {
            let full = pick_str(p, &["fullText"]);
            let text = if full.is_empty() {
                pick_str(p, &["text"])
            } else {
                full
            };
            (clean_inline(&text), pick_str(p, &["url"]))
        } else {
            (String::new(), String::new())
        };
        let link = {
            let u = pick_str(v, &["url"]);
            if u.is_empty() { post_url.clone() } else { u }
        };
        let recency = {
            let ts = parse_ts(&pick_str(v, &["updatedAt", "confirmedAt", "createdAt"]));
            if ts > 0 {
                ts
            } else {
                parse_ts(&pick_str(&schedule, &["from"]))
            }
        };
        let (status_zh, status_class) = reset_status_label(&status);
        let id_final = if id.is_empty() {
            format!("{title}-{}", pick_str(v, &["createdAt"]))
        } else {
            id
        };
        out.push(ResetEventView {
            id: id_final,
            title,
            status,
            status_zh: status_zh.to_string(),
            status_class: status_class.to_string(),
            schedule_label,
            condition: cond_parts.join(" · "),
            post_text,
            post_url,
            link,
            recency,
        });
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.recency));
    out
}

// ===================== 文本要点块 =====================

pub fn clip_clean(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.len() <= max_chars {
        return cleaned;
    }
    let mut s: String = chars[..max_chars].iter().collect();
    s.push('…');
    s
}

pub fn item_block(no: usize, item: &Item, cfg: &Value, include_link: bool) -> String {
    let mut s = format!("{no:02}. {}", item.title);
    if item.alt_sources > 0 {
        s.push_str(&format!("（另有 {} 家信源）", item.alt_sources));
    }
    s.push('\n');
    let mut meta: Vec<String> = Vec::new();
    if !item.source.is_empty() {
        meta.push(item.source.clone());
    }
    if !item.category.is_empty() {
        meta.push(category_label(&item.category).to_string());
    }
    if let Some(score) = item.score.filter(|v| *v > 0.0) {
        meta.push(format!("评分 {score:.0}"));
    }
    if !meta.is_empty() {
        s.push_str(&format!("{}\n", meta.join(" · ")));
    }
    let sum_len = summary_max_chars(cfg);
    if crate::cfg::cfg_bool(cfg, "include_summary", true) && !item.summary.trim().is_empty() {
        s.push_str(&format!("{}\n", clip_clean(&item.summary, sum_len)));
    }
    if crate::cfg::cfg_bool(cfg, "show_reason", false)
        && !item.reason.trim().is_empty()
        && item.reason.trim() != item.summary.trim()
    {
        s.push_str(&format!(
            "推荐理由：{}\n",
            clip_clean(&item.reason, sum_len)
        ));
    }
    if include_link && !item.link.is_empty() {
        s.push_str(&format!("链接：{}\n", item.link));
    }
    if crate::cfg::cfg_bool(cfg, "show_original_link", true)
        && !item.original.is_empty()
        && item.original != item.link
    {
        s.push_str(&format!("原文：{}\n", item.original));
    }
    s.trim_end().to_string()
}
