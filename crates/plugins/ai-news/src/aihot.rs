#![allow(clippy::type_complexity)]
//! AIHOT Public API v2.0.0 客户端与数据解析。
//!
//! 对齐站点最新公开契约（https://aihot.news/openapi-v1.json）：
//! - JSON 接口 `User-Agent: aihot-api/2.0.0`，必须 `Accept-Encoding: gzip`（否则 406）；
//! - 同一 IP 的开放 API / RSS / Markdown 共用 150 次/小时配额，约 60 次/分钟触发 429，
//!   超出小时配额返回 566/567；这里内置滚动小时配额账本与冷却/减速退避；
//! - 所有可缓存接口带 ETag 条件请求（304 复用缓存），避免重复下载；
//! - 解析 `notice` 之外的正式字段：items、hot-topics、stories、dailies/weeklies/monthlies、
//!   五路额度重置（status/recent + revision）、RSS/Atom。

use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::collections::HashSet;

use crate::cfg::{hourly_request_budget, now_secs, request_timeout_ms, summary_max_chars};

/// JSON API / 公开 Markdown 的推荐 User-Agent。
pub const API_UA: &str = "aihot-api/2.0.0";
/// RSS 抓取（第三方站点）使用插件自身 UA。
pub const RSS_UA: &str = "acumen-ai-news/2.0";
/// 手动指令允许消耗到的硬上限（留 5 次安全余量，低于站点 150 次/小时封锁线）。
pub const QUOTA_HARD_LIMIT: u64 = 145;

// ===================== 通用工具 =====================

pub fn fnv_hex(input: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

pub async fn kv_get<T: serde::de::DeserializeOwned>(ctx: &PluginContext, key: &str) -> Option<T> {
    ctx.kv_get(key)
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
}

pub async fn kv_set<T: serde::Serialize>(ctx: &PluginContext, key: &str, value: &T) {
    if let Ok(v) = serde_json::to_value(value) {
        let _ = ctx.kv_set(key, v).await;
    }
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

pub fn fmt_bj(ts: i64, fmt: &str) -> String {
    if ts <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| {
            d.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                .format(fmt)
                .to_string()
        })
        .unwrap_or_default()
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

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(semi) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let ent = &rest[1..semi];
        let decoded: Option<String> = match ent {
            "nbsp" => Some(" ".into()),
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                u32::from_str_radix(&ent[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
            }
            _ if ent.starts_with('#') => ent[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|c| c.to_string()),
            _ => None,
        };
        if let Some(d) = decoded {
            out.push_str(&d);
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// 去掉 HTML 标签并解码常见实体，把多行压成单行。
pub fn clean_inline(raw: &str) -> String {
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
    let out = decode_entities(&out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 只清理多行文本里的标签/实体，保留段落换行。
pub fn clean_text(raw: &str) -> String {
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
    decode_entities(&out)
}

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

// ===================== 配额账本 / 退避 =====================

async fn quota_log(ctx: &PluginContext) -> Vec<i64> {
    let now = now_secs();
    let mut arr: Vec<i64> = kv_get(ctx, "quota_log").await.unwrap_or_default();
    arr.retain(|t| *t > now - 3600 && *t <= now + 60);
    arr
}

async fn record_quota(ctx: &PluginContext) {
    let now = now_secs();
    let mut arr = quota_log(ctx).await;
    arr.push(now);
    if arr.len() > 480 {
        let drop_n = arr.len() - 480;
        arr.drain(0..drop_n);
    }
    kv_set(ctx, "quota_log", &arr).await;
}

/// 最近 60 分钟已消耗的 AIHOT 请求数（含 304）。
pub async fn quota_used(ctx: &PluginContext) -> usize {
    quota_log(ctx).await.len()
}

/// 自动任务（轮询/重置/定时档）是否还有预算：自动预算默认 120 次/小时，给手动指令留余量。
pub async fn quota_allow_auto(ctx: &PluginContext, cfg: &Value, reserve: u64) -> bool {
    let used = quota_used(ctx).await as u64;
    used + reserve <= hourly_request_budget(cfg)
}

/// 手动指令是否还有预算：硬上限 145 次/小时，避免触发站点整小时封锁。
pub async fn quota_allow_manual(ctx: &PluginContext, reserve: u64) -> bool {
    let used = quota_used(ctx).await as u64;
    used + reserve <= QUOTA_HARD_LIMIT
}

pub async fn backoff_left(ctx: &PluginContext) -> i64 {
    let until: i64 = ctx
        .kv_get("backoff_until")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    (until - now_secs()).max(0)
}

/// 站点 429/566 后的减速期：期间自动轮询间隔翻倍（“恢复后请拉长请求间隔”）。
pub async fn slow_left(ctx: &PluginContext) -> i64 {
    let until: i64 = ctx
        .kv_get("slow_until")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    (until - now_secs()).max(0)
}

async fn set_backoff(ctx: &PluginContext, secs: i64, slow_secs: i64) {
    let now = now_secs();
    let cur: i64 = ctx
        .kv_get("backoff_until")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let until = (now + secs).max(cur);
    let _ = ctx.kv_set("backoff_until", json!(until)).await;
    if slow_secs > 0 {
        let cur_slow: i64 = ctx
            .kv_get("slow_until")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let _ = ctx
            .kv_set("slow_until", json!((now + slow_secs).max(cur_slow)))
            .await;
    }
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

fn parse_retry_after(response: &Value) -> Option<i64> {
    if let Some(s) = response
        .get("headers")
        .and_then(|h| header_get(h, "retry-after"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Ok(n) = s.parse::<i64>() {
            return Some(n);
        }
        if let Ok(dt) = chrono::DateTime::parse_from_rfc2822(s) {
            return Some((dt.timestamp() - now_secs()).max(1));
        }
    }
    response
        .get("body")
        .and_then(Value::as_str)
        .and_then(|b| serde_json::from_str::<Value>(b).ok())
        .and_then(|v| v.get("retryAfter").and_then(Value::as_i64))
}

async fn note_rate_limit(ctx: &PluginContext, response: &Value, status: u64) {
    match status {
        429 | 502 | 503 => {
            let default_secs = if status == 429 { 30 } else { 10 };
            let retry = parse_retry_after(response)
                .unwrap_or(default_secs)
                .clamp(1, 3600);
            // 连续限流时进入一小时的减速期
            let slow = if status == 429 && retry <= 120 {
                1800
            } else {
                1200
            };
            set_backoff(ctx, retry, slow).await;
        }
        566 | 567 => {
            // 站点安全防护：共享配额整小时封锁，无 Retry-After
            set_backoff(ctx, 3600, 7200).await;
        }
        _ => {}
    }
}

fn error_detail(response: &Value) -> String {
    let body = response.get("body").and_then(Value::as_str).unwrap_or("");
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        let detail = pick_str(&v, &["detail", "title", "message"]);
        let code = pick_str(&v, &["code", "type"]);
        if !detail.is_empty() {
            return if code.is_empty() || detail.contains(&code) {
                detail
            } else {
                format!("{code}：{detail}")
            };
        }
    }
    body.chars().take(140).collect()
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
    if let Some(stripped) = loc.strip_prefix("//") {
        Some(format!("{scheme}://{stripped}"))
    } else if loc.starts_with('/') {
        Some(format!("{scheme}://{host}{loc}"))
    } else {
        Some(format!("{scheme}://{host}/{loc}"))
    }
}

async fn http_get_body(
    ctx: &PluginContext,
    cfg: &Value,
    url: &str,
    accept: &str,
    extra_headers: &Value,
    ua: &str,
    max_bytes: u64,
    count_quota: bool,
) -> Result<Value, String> {
    let timeout_ms = request_timeout_ms(cfg);
    let mut headers = json!({
        "Accept": accept,
        "Accept-Encoding": "gzip",
        "User-Agent": ua,
    });
    if let (Some(h), Some(extra)) = (headers.as_object_mut(), extra_headers.as_object()) {
        for (k, v) in extra {
            h.insert(k.clone(), v.clone());
        }
    }
    let mut cur_url = url.to_string();
    let mut redirects = 0usize;
    let mut retried = false;
    loop {
        if count_quota {
            record_quota(ctx).await;
        }
        let params = json!({
            "method": "GET", "url": cur_url, "headers": headers,
            "max_bytes": max_bytes, "timeout_ms": timeout_ms,
        });
        let response = match ctx
            .call_timeout("http_request", params, timeout_ms + 5000)
            .await
        {
            Ok(r) => r,
            Err(e) => {
                if !retried {
                    retried = true;
                    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
                    continue;
                }
                return Err(format!("HTTP 请求失败（{}）", e.code));
            }
        };
        let status = response.get("status").and_then(Value::as_u64).unwrap_or(0);
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = header_get(response.get("headers").unwrap_or(&Value::Null), "location")
                .unwrap_or("");
            if let Some(next) = resolve_location(&cur_url, loc) {
                if redirects >= 4 {
                    return Err("HTTP 重定向次数过多".into());
                }
                redirects += 1;
                cur_url = next;
                continue;
            }
        }
        if !retried && matches!(status, 500 | 502 | 504) {
            retried = true;
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            continue;
        }
        return Ok(response);
    }
}

async fn prefetch_guard(ctx: &PluginContext, cfg: &Value, manual: bool) -> Result<(), String> {
    let left = backoff_left(ctx).await;
    if left > 0 {
        return Err(format!("AIHOT 冷却中（剩余 {left} 秒）"));
    }
    let ok = if manual {
        quota_allow_manual(ctx, 1).await
    } else {
        quota_allow_auto(ctx, cfg, 1).await
    };
    if !ok {
        let used = quota_used(ctx).await;
        return Err(format!(
            "AIHOT 请求配额已用尽（近 60 分钟已用 {used} 次，站点上限 150 次/小时），请稍后再试"
        ));
    }
    Ok(())
}

/// 条件 GET JSON：带 ETag 缓存；304 时返回缓存值。`cache_ns` 为 None 时不读写缓存。
pub async fn get_json(
    ctx: &PluginContext,
    cfg: &Value,
    base: &str,
    path: &str,
    cache_ns: Option<&str>,
    conditional: bool,
) -> Result<Option<Value>, String> {
    prefetch_guard(ctx, cfg, false).await?;
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let cache_key = cache_ns.map(|ns| format!("http_cache:{}", fnv_hex(&format!("{ns}|{path}"))));
    let cached: Option<Value> = match &cache_key {
        Some(k) => ctx.kv_get(k).await.ok().flatten(),
        None => None,
    };
    let mut extra = json!({});
    if conditional
        && let Some(tag) = cached
            .as_ref()
            .and_then(|c| c.get("etag"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    {
        extra["If-None-Match"] = json!(tag);
    }
    let response = http_get_body(
        ctx,
        cfg,
        &url,
        "application/json",
        &extra,
        API_UA,
        1024 * 1024,
        true,
    )
    .await?;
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
        return Err(format!("AIHOT HTTP {status}：{}", error_detail(&response)));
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

/// 手动指令使用的 JSON GET：预算按手动硬上限判断。
pub async fn get_json_manual(
    ctx: &PluginContext,
    cfg: &Value,
    base: &str,
    path: &str,
    cache_ns: Option<&str>,
    conditional: bool,
) -> Result<Option<Value>, String> {
    prefetch_guard(ctx, cfg, true).await?;
    // 复用 get_json 的完整实现；仅配额入口不同：先临时放行（手动余量已校验）。
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let cache_key = cache_ns.map(|ns| format!("http_cache:{}", fnv_hex(&format!("{ns}|{path}"))));
    let cached: Option<Value> = match &cache_key {
        Some(k) => ctx.kv_get(k).await.ok().flatten(),
        None => None,
    };
    let mut extra = json!({});
    if conditional
        && let Some(tag) = cached
            .as_ref()
            .and_then(|c| c.get("etag"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    {
        extra["If-None-Match"] = json!(tag);
    }
    let response = http_get_body(
        ctx,
        cfg,
        &url,
        "application/json",
        &extra,
        API_UA,
        1024 * 1024,
        true,
    )
    .await?;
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
        return Err(format!("AIHOT HTTP {status}：{}", error_detail(&response)));
    }
    let body = response.get("body").and_then(Value::as_str).unwrap_or("");
    let parsed: Value =
        serde_json::from_str(body).map_err(|e| format!("AIHOT 响应解析失败：{e}"))?;
    if let Some(k) = &cache_key {
        let etag = header_get(response.get("headers").unwrap_or(&Value::Null), "etag")
            .map(str::to_string)
            .unwrap_or_default();
        let _ = ctx.kv_set(k, json!({"etag": etag, "value": parsed})).await;
    }
    Ok(Some(parsed))
}

/// 带 ETag 与本地 TTL 的文本（Markdown）获取，用于榜单 / 羊毛 / 研究月报。
pub async fn get_text_cached(
    ctx: &PluginContext,
    cfg: &Value,
    base: &str,
    path: &str,
    cache_minutes: u64,
    manual: bool,
) -> Result<String, String> {
    let key = format!("text_cache:{}", fnv_hex(path));
    let cached: Option<Value> = ctx.kv_get(&key).await.ok().flatten();
    let now = now_secs();
    if cache_minutes > 0
        && let Some(c) = &cached
    {
        let at = c.get("fetched_at").and_then(Value::as_i64).unwrap_or(0);
        let text = c.get("text").and_then(Value::as_str).unwrap_or("");
        if !text.is_empty() && now - at >= 0 && now - at < (cache_minutes * 60) as i64 {
            return Ok(text.to_string());
        }
    }
    prefetch_guard(ctx, cfg, manual).await?;
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut extra = json!({});
    if let Some(tag) = cached
        .as_ref()
        .and_then(|c| c.get("etag"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        extra["If-None-Match"] = json!(tag);
    }
    let response = http_get_body(
        ctx,
        cfg,
        &url,
        "text/markdown, text/plain, */*",
        &extra,
        API_UA,
        2 * 1024 * 1024,
        true,
    )
    .await?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0);
    if status == 304
        && let Some(text) = cached
            .as_ref()
            .and_then(|c| c.get("text"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    {
        let etag = cached
            .as_ref()
            .and_then(|c| c.get("etag"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let _ = ctx
            .kv_set(&key, json!({"etag": etag, "text": text, "fetched_at": now}))
            .await;
        return Ok(text.to_string());
    }
    note_rate_limit(ctx, &response, status).await;
    if !(200..300).contains(&status) {
        return Err(format!(
            "AIHOT HTTP {status}（{path}）：{}",
            error_detail(&response)
        ));
    }
    let text = response
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let etag = header_get(response.get("headers").unwrap_or(&Value::Null), "etag")
        .map(str::to_string)
        .unwrap_or_default();
    let _ = ctx
        .kv_set(&key, json!({"etag": etag, "text": text, "fetched_at": now}))
        .await;
    Ok(text)
}

// ===================== 资讯条目 =====================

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
    pub selected: bool,
}

pub fn parse_item(v: &Value) -> Item {
    let links = v.get("links").cloned().unwrap_or(Value::Null);
    let id = pick_str(v, &["id", "publicId"]);
    let title = clean_inline(&pick_str(v, &["title"]));
    let reason = pick_str(v, &["reason"]);
    let mut summary = clean_text(&pick_str(v, &["summary", "digest"]));
    summary = summary.trim().to_string();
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
    let selected = v.get("selected").and_then(Value::as_bool).unwrap_or(false);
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
        selected,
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

fn norm_chars(s: &str) -> Vec<char> {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn norm_title(s: &str) -> String {
    norm_chars(s).into_iter().take(120).collect()
}

pub fn similar_titles(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ca = norm_chars(a);
    let cb = norm_chars(b);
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

/// 跨轮同事件指纹：候选标题与近期已推标题相似即视为同一事件。
pub fn matches_seen_title(title: &str, seen_titles: &[String]) -> bool {
    seen_titles.iter().any(|t| similar_titles(title, t))
}

pub fn fold_items(items: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for item in items {
        let mut merged = false;
        for existing in out.iter_mut() {
            if similar_titles(&existing.title, &item.title) {
                existing.alt_sources += 1 + item.alt_sources;
                if existing.score.unwrap_or(0.0) < item.score.unwrap_or(0.0) {
                    existing.score = item.score;
                }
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

// ===================== 热点 / 事件 =====================

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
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

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct StoryReportView {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub source: String,
    pub published_at: i64,
    pub link: String,
    pub original: String,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct StoryView {
    pub public_id: String,
    pub title: String,
    pub status: String,
    pub source_count: u64,
    pub report_count: u64,
    pub first_at: i64,
    pub latest_at: i64,
    pub latest: String,
    pub digest: String,
    pub link: String,
    pub original: String,
    pub reports: Vec<StoryReportView>,
    pub related: Vec<(String, String)>,
    pub storyline: Vec<(String, String)>,
}

pub fn parse_story(value: &Value) -> StoryView {
    let s = value.get("story").unwrap_or(value);
    let links = s.get("links").cloned().unwrap_or(Value::Null);
    let reports = s
        .get("reports")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let title = clean_inline(&pick_str(r, &["title"]));
                    if title.is_empty() {
                        return None;
                    }
                    let l = r.get("links").cloned().unwrap_or(Value::Null);
                    Some(StoryReportView {
                        id: pick_str(r, &["id"]),
                        title,
                        summary: clean_text(&pick_str(r, &["summary"])),
                        source: clean_source_name(
                            r.pointer("/source/name")
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                        ),
                        published_at: parse_ts(&pick_str(r, &["publishedAt"])),
                        link: pick_str(&l, &["aihot"]),
                        original: pick_str(&l, &["original"]),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let neighbors = |key: &str| -> Vec<(String, String)> {
        s.get(key)
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|n| {
                        let t = pick_str(n, &["title"]);
                        let id = pick_str(n, &["publicId"]);
                        if t.is_empty() { None } else { Some((t, id)) }
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    StoryView {
        public_id: pick_str(s, &["publicId"]),
        title: clean_inline(&pick_str(s, &["title"])),
        status: pick_str(s, &["status"]),
        source_count: s.get("sourceCount").and_then(Value::as_u64).unwrap_or(0),
        report_count: s.get("reportCount").and_then(Value::as_u64).unwrap_or(0),
        first_at: parse_ts(&pick_str(s, &["firstReportAt"])),
        latest_at: parse_ts(&pick_str(s, &["latestAt"])),
        latest: pick_str(s, &["latest"]),
        digest: clean_text(&pick_str(s, &["digest"])),
        link: pick_str(&links, &["aihot"]),
        original: pick_str(&links, &["original"]),
        reports,
        related: neighbors("related"),
        storyline: neighbors("storyline"),
    }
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
    pub period_start: String,
    pub period_end: String,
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
        let o = pick_str(report, &["overview", "leadParagraph"]);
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
        label: default_title.to_string(),
        kicker_en: kicker_en.to_string(),
        key,
        headline,
        lead,
        subtitle,
        link,
        generated_at,
        period_start: ps.clone(),
        period_end: pe.clone(),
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
            // 栏目的 summary 若与首条内容相同则视为冗余，不重复展示
            let mut summary = sec.summary.clone();
            let n_sum = norm_title(&summary);
            if !summary.is_empty()
                && items
                    .iter()
                    .any(|it| norm_title(&it.summary) == n_sum || norm_title(&it.title) == n_sum)
            {
                summary.clear();
            }
            clean.push((sec.label.clone(), summary, items));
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

/// 报告导语是否只是重复首条条目内容（日报常见：lead == 头条标题+摘要）。
pub fn lead_is_redundant(
    lead: &str,
    groups: &[(String, String, Vec<(usize, Item, bool)>)],
) -> bool {
    let nl = norm_title(lead);
    if nl.chars().count() < 8 {
        return true;
    }
    for (_, _, rows) in groups.iter().take(3) {
        for (_, it, _) in rows {
            let ns = norm_title(&it.summary);
            let nt = norm_title(&it.title);
            if nl == ns || nl == nt {
                return true;
            }
            // 导语几乎就是某条摘要本身（日报 leadParagraph == 头条 summary）
            if !ns.is_empty()
                && ns.starts_with(&nl)
                && ns.chars().count() <= nl.chars().count() + 60
            {
                return true;
            }
            // 导语只是某条标题的复述（没有新增信息）
            if !nt.is_empty()
                && nl.starts_with(&nt)
                && nl.chars().count() <= nt.chars().count() + 14
            {
                return true;
            }
            if !ns.is_empty()
                && nl.starts_with(&ns)
                && nl.chars().count() <= ns.chars().count() + 14
            {
                return true;
            }
        }
    }
    false
}

pub fn report_is_empty(report: &Report) -> bool {
    report.headline.is_empty()
        && report.lead.is_empty()
        && report.sections.iter().all(|s| s.items.is_empty())
        && report.flashes.is_empty()
        && report.highlights.is_empty()
}

// ===================== 额度重置（revision + phase） =====================

#[derive(Clone, Debug, Default)]
pub struct ResetEventView {
    pub id: String,
    pub title: String,
    pub display_label: String,
    pub kind_type: String,
    pub status: String,
    pub phase: String,
    pub phase_zh: String,
    pub tone: String,
    pub schedule_label: String,
    pub estimate_label: String,
    pub scope_label: String,
    pub audience: String,
    pub products: String,
    pub exceptions: String,
    pub redeem_before: String,
    pub redeem_expired: bool,
    pub terms_url: String,
    pub post_text: String,
    pub post_url: String,
    pub post_author: String,
    pub post_at: i64,
    pub link: String,
    pub recency: i64,
}

pub fn effective_reset_phase(status: &str, phase_raw: &str) -> String {
    let p = phase_raw.trim();
    if !p.is_empty() {
        return p.to_string();
    }
    match status.trim() {
        "announced" => "announced".into(),
        "in_progress" => "in_progress".into(),
        "confirmed" => "completed".into(),
        "expired_unconfirmed" | "likely_completed" => "unverified".into(),
        _ => String::new(),
    }
}

pub fn reset_phase_label(phase: &str) -> (&'static str, &'static str) {
    match phase.trim() {
        "announced" => ("已预告", "info"),
        "in_progress" => ("进行中", "accent"),
        "mostly" => ("大部分已到账", "accent"),
        "received" => ("已有回执", "success"),
        "completed" => ("已完成", "success"),
        "unverified" => ("待确认", "warn"),
        _ => ("状态未知", "neutral"),
    }
}

pub fn is_reset_upcoming(ev: &ResetEventView) -> bool {
    match ev.phase.as_str() {
        "announced" | "in_progress" | "mostly" | "received" => true,
        "" => matches!(ev.status.as_str(), "announced" | "in_progress"),
        _ => false,
    }
}

pub fn is_reset_confirmed(ev: &ResetEventView) -> bool {
    ev.phase == "completed" || (ev.phase.is_empty() && ev.status == "confirmed")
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
            let s = pick_str(v, &["status"]);
            if s.is_empty() {
                pick_str(&presentation, &["status"])
            } else {
                s
            }
        };
        let phase = effective_reset_phase(&status, &pick_str(&presentation, &["phase"]));
        let (phase_zh, tone) = reset_phase_label(&phase);
        let display_label = clean_opt(pick_str(v, &["displayLabel", "label"]));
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
        let estimate_label = clean_opt(pick_str(&estimate, &["label"]));
        let audience = clean_opt(pick_str(&presentation, &["audienceZh"]));
        let products = clean_opt(pick_str(&presentation, &["productsZh"]));
        let scope_label = {
            let a = clean_opt(pick_str(&presentation, &["scopeLabel"]));
            if a.is_empty() {
                clean_opt(pick_str(v, &["scope"]))
            } else {
                a
            }
        };
        let exceptions = clean_opt(pick_str(&presentation, &["exceptionsZh"]));
        let redeem_before = fmt_iso_short_long(&pick_str(&presentation, &["redeemBefore"]));
        let redeem_expired = presentation
            .get("redeemExpired")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let terms_url = pick_str(&presentation, &["termsUrl"]);
        let kind_type = pick_str(v, &["type"]);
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
        let (post_text, post_url, post_author, post_at) = if let Some((p, ts)) = posts.first() {
            let full = pick_str(p, &["fullText"]);
            let text = if full.is_empty() {
                pick_str(p, &["text"])
            } else {
                full
            };
            (
                clean_text(&text),
                pick_str(p, &["url"]),
                pick_str(p, &["author"]),
                *ts,
            )
        } else {
            (String::new(), String::new(), String::new(), 0)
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
        let id_final = if id.is_empty() {
            format!("{title}-{}", pick_str(v, &["createdAt"]))
        } else {
            id
        };
        out.push(ResetEventView {
            id: id_final,
            title,
            display_label,
            kind_type,
            status,
            phase,
            phase_zh: phase_zh.to_string(),
            tone: tone.to_string(),
            schedule_label,
            estimate_label,
            scope_label,
            audience,
            products,
            exceptions,
            redeem_before,
            redeem_expired,
            terms_url,
            post_text,
            post_url,
            post_author,
            post_at,
            link,
            recency,
        });
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.recency));
    out
}

fn fmt_iso_short_long(s: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        let local = dt.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap());
        return local.format("%m-%d %H:%M").to_string();
    }
    String::new()
}

/// 重置事件展示用的范围摘要（去重拼接）。
pub fn reset_condition(ev: &ResetEventView) -> String {
    let mut parts: Vec<String> = Vec::new();
    for s in [&ev.audience, &ev.products, &ev.scope_label] {
        let t = s.trim();
        if !t.is_empty() && !parts.iter().any(|p| p == t) {
            parts.push(t.to_string());
        }
    }
    parts.join(" · ")
}

#[derive(Clone, Debug, Default)]
pub struct ResetFeedMeta {
    pub revision: String,
    pub checked_at: String,
    pub monitor: Value,
    pub outage: Value,
}

pub fn parse_reset_meta(value: &Value) -> ResetFeedMeta {
    ResetFeedMeta {
        revision: pick_str(value, &["revision"]),
        checked_at: pick_str(value, &["checkedAt"]),
        monitor: value.get("monitor").cloned().unwrap_or(Value::Null),
        outage: value.get("outage").cloned().unwrap_or(Value::Null),
    }
}

// ===================== RSS / Atom =====================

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
    let mut search = block;
    let mut offset = 0usize;
    while let Some(start) = search.find(&open) {
        let start = start + offset;
        let gt = block[start..].find('>')? + start;
        let head = &block[start..gt];
        if let Some(pos) = head.find("href=") {
            let pos = pos + 5;
            let quote = head[pos..].chars().next()?;
            let rest = &head[pos + 1..];
            if let Some(end) = rest.find(quote) {
                let v = decode_entities(rest[..end].trim());
                if !v.is_empty() {
                    return Some(v);
                }
            }
        }
        offset = gt + 1;
        search = &block[offset..];
        if offset >= block.len() {
            break;
        }
    }
    None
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
                selected: true,
                ..Default::default()
            });
        }
    }
    items
}

pub async fn fetch_feed(ctx: &PluginContext, cfg: &Value, feed: &str) -> Result<Value, String> {
    let response = http_get_body(
        ctx,
        cfg,
        feed,
        "application/rss+xml, application/atom+xml, application/xml, text/xml, */*",
        &json!({}),
        RSS_UA,
        2 * 1024 * 1024,
        false,
    )
    .await?;
    Ok(response)
}

// ===================== 文本兜底块 =====================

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

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS_SELECTED: &str = include_str!("../tests/fixtures/items_selected.json");
    const ITEMS_ALL: &str = include_str!("../tests/fixtures/items_all.json");
    const HOT: &str = include_str!("../tests/fixtures/hot.json");
    const STORY: &str = include_str!("../tests/fixtures/story.json");
    const STORY_DIGEST: &str = include_str!("../tests/fixtures/story_digest.json");
    const DAILY: &str = include_str!("../tests/fixtures/daily.json");
    const WEEKLY: &str = include_str!("../tests/fixtures/weekly.json");
    const MONTHLY: &str = include_str!("../tests/fixtures/monthly.json");
    const CODEX: &str = include_str!("../tests/fixtures/codex_recent.json");
    const CLAUDE: &str = include_str!("../tests/fixtures/claude_recent.json");

    #[test]
    fn items_parse_matches_openapi_v2_shape() {
        let v: Value = serde_json::from_str(ITEMS_SELECTED).unwrap();
        let items = parse_items_value(&v);
        assert!(!items.is_empty());
        for it in &items {
            assert!(!it.id.is_empty());
            assert!(!it.title.is_empty());
            assert!(it.link.starts_with("https://aihot.news/items/"));
            assert!(it.selected, "selected pool items carry selected=true");
            assert!(it.published_at > 0);
        }
        let all = parse_items_value(&serde_json::from_str::<Value>(ITEMS_ALL).unwrap());
        assert!(!all.is_empty());
        // 全部动态里存在未入选精选的条目
        assert!(all.iter().any(|it| !it.selected));
    }

    #[test]
    fn fold_items_merges_similar_titles_and_counts_sources() {
        let mk = |id: &str, title: &str| Item {
            id: id.into(),
            title: title.into(),
            ..Default::default()
        };
        let folded = fold_items(vec![
            mk("a", "OpenAI 发布 GPT-6.2 网络安全模型"),
            mk("b", "OpenAI 发布 GPT-6.2 网络安全模型并扩大访问"),
            mk("c", "欧盟 AI 法案进入实施阶段"),
        ]);
        assert_eq!(folded.len(), 2);
        assert_eq!(folded[0].alt_sources, 1);
    }

    #[test]
    fn seen_title_similarity_blocks_duplicate_event() {
        let seen = vec![norm_title("Anthropic 发布 Claude Opus 5.6 与 Sonnet 5.6")];
        assert!(matches_seen_title(
            "Anthropic 发布 Claude Opus 5.6 与 Sonnet 5.6 模型",
            &seen
        ));
        assert!(!matches_seen_title("Google 发布 Gemini 4 Neon", &seen));
    }

    #[test]
    fn hot_topics_parse_without_summary_field() {
        let v: Value = serde_json::from_str(HOT).unwrap();
        let topics = parse_hot_topics(&v);
        assert_eq!(topics.len(), 10);
        assert_eq!(topics[0].rank, 1);
        assert!(!topics[0].story_public_id.is_empty());
        assert!(topics[0].link.starts_with("https://aihot.news/story/"));
        assert!(topics[0].source_count > 0);
    }

    #[test]
    fn story_parse_handles_digest_and_reports() {
        let v: Value = serde_json::from_str(STORY).unwrap();
        let s = parse_story(&v);
        assert!(!s.title.is_empty());
        assert!(!s.reports.is_empty());
        assert!(s.digest.is_empty(), "story 1 has null digest");
        let v2: Value = serde_json::from_str(STORY_DIGEST).unwrap();
        let s2 = parse_story(&v2);
        assert!(!s2.digest.is_empty());
        assert!(s2.report_count >= s2.reports.len() as u64);
    }

    #[test]
    fn reports_parse_and_dedupe_lead() {
        let daily = parse_report(&serde_json::from_str(DAILY).unwrap(), "daily");
        assert_eq!(daily.kind, "daily");
        assert_eq!(daily.key.len(), 10);
        assert!(!daily.sections.is_empty());
        assert!(!daily.highlights.is_empty());
        let (groups, total) = report_selection(&daily, 10);
        assert_eq!(
            total,
            daily.sections.iter().map(|s| s.items.len()).sum::<usize>()
        );
        assert!(!groups.is_empty());
        assert!(
            lead_is_redundant(&daily.lead, &groups),
            "daily lead repeats top item"
        );

        let weekly = parse_report(&serde_json::from_str(WEEKLY).unwrap(), "weekly");
        assert!(weekly.subtitle.contains("周"));
        assert_eq!(weekly.label, "AI 周报");
        let (wg, _) = report_selection(&weekly, 12);
        assert!(
            !lead_is_redundant(&weekly.lead, &wg),
            "weekly overview is a synthesis"
        );

        let monthly = parse_report(&serde_json::from_str(MONTHLY).unwrap(), "monthly");
        assert!(monthly.subtitle.contains("年"));
        assert!(!monthly.sections.is_empty());
    }

    #[test]
    fn reset_events_parse_v2_phases() {
        let v: Value = serde_json::from_str(CODEX).unwrap();
        let evs = parse_reset_events(&v);
        assert!(!evs.is_empty());
        let phases: HashSet<String> = evs.iter().map(|e| e.phase.clone()).collect();
        assert!(phases.contains("mostly") || phases.contains("in_progress"));
        assert!(evs.iter().any(|e| e.phase == "completed"));
        assert!(evs.iter().any(|e| is_reset_confirmed(e)));
        assert!(evs.iter().any(|e| is_reset_upcoming(e)));
        for e in &evs {
            assert!(!e.phase_zh.is_empty());
            assert!(!e.tone.is_empty());
        }
        let meta = parse_reset_meta(&v);
        assert!(!meta.revision.is_empty());
        assert!(!meta.checked_at.is_empty());
        assert!(meta.monitor.is_object());
    }

    #[test]
    fn reset_claude_credit_fields() {
        let v: Value = serde_json::from_str(CLAUDE).unwrap();
        let evs = parse_reset_events(&v);
        let credit = evs
            .iter()
            .find(|e| e.kind_type == "reset_credit")
            .expect("claude recent has reset credits");
        assert_eq!(credit.display_label, "重置卡发放");
        assert!(!credit.exceptions.is_empty());
        assert!(!credit.audience.is_empty());
        assert!(!credit.products.is_empty());
        assert!(credit.tone != "neutral");
    }

    #[test]
    fn rss_and_atom_parse() {
        let xml = r#"<rss><channel><item><title>Hello &amp; World</title><link>https://e.com/1</link><description><![CDATA[<p>Body</p>]]></description><pubDate>Tue, 30 Dec 2026 12:00:00 +0000</pubDate><guid>g1</guid></item></channel></rss>"#;
        let items = parse_rss(xml, "https://feed.example/rss");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Hello & World");
        assert_eq!(items[0].link, "https://e.com/1");
        assert_eq!(items[0].summary, "Body");
        let atom = r#"<feed><entry><title>Atom Post</title><link rel="alternate" href="https://e.com/a"/><published>2026-12-30T12:00:00Z</published><id>tag:a</id></entry></feed>"#;
        let a = parse_rss(atom, "https://feed.example/atom");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].link, "https://e.com/a");
        assert_eq!(a[0].id, "tag:a");
    }

    #[test]
    fn clean_inline_decodes_numeric_entities() {
        assert_eq!(clean_inline("A &#38; B &#x4E2D;"), "A & B 中");
        assert_eq!(clean_inline("<b>bold</b> &quot;x&quot;"), "bold \"x\"");
    }
}
