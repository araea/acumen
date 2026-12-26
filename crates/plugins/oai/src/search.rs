//! 联网搜索与网页读取：后端链、HTML 抓取、工具执行计数。
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
struct Backend {
    api_key: String,
    base_url: String,
}

#[derive(Debug, Clone)]
pub struct SearchConfig {
    pub enabled: bool,
    pub providers: Vec<String>,
    pub max_uses: usize,
    pub timeout_seconds: u64,
    pub results: usize,
    pub image_enabled: bool,
    pub image_attach: usize,
    pub image_timeout_seconds: u64,
    backends: HashMap<String, Backend>,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            providers: vec!["auto".into()],
            max_uses: 4,
            timeout_seconds: 20,
            results: 8,
            image_enabled: true,
            image_attach: 2,
            image_timeout_seconds: 90,
            backends: HashMap::new(),
        }
    }
}

impl SearchConfig {
    pub fn from_oai_config(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(search) = v.get("search") {
            if let Some(b) = search.get("enabled").and_then(Value::as_bool) {
                cfg.enabled = b;
            }
            if let Some(n) = search.get("max_uses").and_then(Value::as_u64) {
                cfg.max_uses = n.clamp(1, 20) as usize;
            }
            if let Some(n) = search.get("timeout_seconds").and_then(Value::as_u64) {
                cfg.timeout_seconds = n.clamp(5, 120);
            }
            if let Some(n) = search.get("results").and_then(Value::as_u64) {
                cfg.results = n.clamp(1, 20) as usize;
            }
            if let Some(b) = search.get("image_enabled").and_then(Value::as_bool) {
                cfg.image_enabled = b;
            }
            if let Some(n) = search.get("image_attach").and_then(Value::as_u64) {
                cfg.image_attach = n.min(4) as usize;
            }
            if let Some(n) = search.get("image_timeout_seconds").and_then(Value::as_u64) {
                cfg.image_timeout_seconds = n.clamp(10, 180);
            }
            // 兼容嵌套 image 表（便于旧配置/手写配置迁移），平铺键优先。
            if let Some(image) = search.get("image").and_then(Value::as_object) {
                if let Some(b) = image.get("enabled").and_then(Value::as_bool) {
                    cfg.image_enabled = b;
                }
                if let Some(n) = image.get("attach").and_then(Value::as_u64) {
                    cfg.image_attach = n.min(4) as usize;
                }
                if let Some(n) = image.get("timeout_seconds").and_then(Value::as_u64) {
                    cfg.image_timeout_seconds = n.clamp(10, 180);
                }
            }
            if let Some(arr) = search.get("providers").and_then(Value::as_array) {
                let list: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
                if !list.is_empty() {
                    cfg.providers = list;
                }
            }
            if let Some(table) = search.get("backends").and_then(Value::as_object) {
                for (name, entry) in table {
                    let api_key = entry
                        .get("api_key")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    let base_url = entry
                        .get("base_url")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    cfg.backends
                        .insert(name.to_ascii_lowercase(), Backend { api_key, base_url });
                }
            }
        }
        // DeepSeek 官方搜索借用同一把官方密钥（仅官方域名）。
        let deep_has_key = cfg.keys("deepseek").into_iter().any(|k| !k.is_empty());
        if !deep_has_key {
            if let Some(p) = v.get("providers").and_then(|p| p.get("deepseek")) {
                let key = p
                    .get("api_key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let base = p
                    .get("api_base")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let official = base.is_empty() || base.contains("api.deepseek.com");
                if !key.is_empty() && official {
                    cfg.backends.entry("deepseek".into()).or_default().api_key = key;
                }
            }
        }
        cfg
    }

    fn keys(&self, provider: &str) -> Vec<String> {
        self.backends
            .get(provider)
            .map(|b| {
                b.api_key
                    .split(|c: char| c.is_whitespace() || c == ',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn base(&self, provider: &str) -> String {
        self.backends
            .get(provider)
            .map(|b| b.base_url.clone())
            .unwrap_or_default()
    }

    fn available(&self, provider: &str) -> bool {
        match provider {
            "bing" | "duckduckgo" => true,
            "searxng" => !self.base("searxng").is_empty(),
            "deepseek" | "tavily" | "brave" | "serper" | "exa" | "bocha" => {
                !self.keys(provider).is_empty()
            }
            _ => false,
        }
    }

    fn chain(&self) -> Vec<String> {
        let mut chain: Vec<String> = Vec::new();
        let mut push = |name: &str, chain: &mut Vec<String>| {
            if !chain.iter().any(|x| x == name) {
                chain.push(name.to_string());
            }
        };
        let named = |name: &str| self.providers.iter().any(|p| p == name || p == "auto");
        if !named("deepseek") && self.available("deepseek") {
            push("deepseek", &mut chain);
        }
        for provider in &self.providers {
            if provider == "auto" {
                for name in [
                    "deepseek",
                    "tavily",
                    "brave",
                    "serper",
                    "exa",
                    "bocha",
                    "searxng",
                    "bing",
                    "duckduckgo",
                ] {
                    if self.available(name) {
                        push(name, &mut chain);
                    }
                }
            } else if self.available(provider) {
                push(provider, &mut chain);
            }
        }
        chain
    }

    fn timeout_ms(&self) -> u64 {
        self.timeout_seconds * 1000
    }

    pub(crate) fn deepseek_keys(&self) -> Vec<String> {
        self.keys("deepseek")
    }
    pub(crate) fn deepseek_base(&self) -> String {
        let base = self.base("deepseek");
        let base = if base.trim().is_empty() {
            "https://api.deepseek.com".to_string()
        } else {
            base.trim().trim_end_matches('/').to_string()
        };
        let trimmed = base.strip_suffix("/v1").unwrap_or(&base);
        trimmed.trim_end_matches('/').to_string()
    }
    pub(crate) fn image_timeout_ms(&self) -> u64 {
        self.image_timeout_seconds
            .saturating_mul(1000)
            .clamp(10_000, 180_000)
    }
}

pub struct Session {
    pub uses: usize,
    pub max_uses: usize,
    pub cache: HashMap<String, (String, Vec<char>)>,
}

impl Session {
    pub fn new(cfg: &SearchConfig) -> Self {
        Self {
            uses: 0,
            max_uses: cfg.max_uses,
            cache: HashMap::new(),
        }
    }
    pub(crate) fn take(&mut self) -> Result<(), String> {
        if self.uses >= self.max_uses {
            return Err(format!(
                "本轮联网工具调用已达上限（{} 次），请基于已有信息作答或直接说明需要换轮再查",
                self.max_uses
            ));
        }
        self.uses += 1;
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct Hit {
    title: String,
    url: String,
    snippet: String,
    date: String,
    site: String,
}

impl Hit {
    fn from_value(v: &Value) -> Option<Self> {
        let url = v
            .get("url")
            .or_else(|| v.get("link"))
            .and_then(Value::as_str)?
            .trim()
            .to_string();
        if url.is_empty() {
            return None;
        }
        let title = v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let snippet = v
            .get("summary")
            .or_else(|| v.get("snippet"))
            .or_else(|| v.get("content"))
            .or_else(|| v.get("description"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let date = v
            .get("date")
            .or_else(|| v.get("published_date"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let site = v
            .get("site_name")
            .or_else(|| v.get("source"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        Some(Self {
            title: if title.is_empty() { url.clone() } else { title },
            url,
            snippet: squash(&snippet),
            date,
            site,
        })
    }
}

fn squash(text: &str) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(320).collect()
}

async fn http_json(
    ctx: &PluginContext,
    method: &str,
    url: &str,
    headers: Value,
    body: Option<&Value>,
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<Value, String> {
    let body_text = body.map(|b| b.to_string());
    let resp = ctx
        .http_request_with_timeout(
            method,
            url,
            headers,
            body_text.as_deref(),
            max_bytes,
            timeout_ms,
        )
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    let text = resp.get("body").and_then(Value::as_str).unwrap_or("");
    if !(200..300).contains(&status) {
        let snippet: String = text.chars().take(160).collect();
        return Err(format!("HTTP {status} {}", snippet.replace('\n', " ")));
    }
    serde_json::from_str(text).map_err(|e| format!("响应不是 JSON：{e}"))
}

async fn http_text(
    ctx: &PluginContext,
    url: &str,
    headers: Value,
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<(u16, Value, String), String> {
    let resp = ctx
        .http_request_with_timeout("GET", url, headers, None, max_bytes, timeout_ms)
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
    let hdrs = resp.get("headers").cloned().unwrap_or_else(|| json!({}));
    let body = resp
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok((status, hdrs, body))
}

fn encode_query(raw: &str) -> String {
    let mut out = String::new();
    for b in raw.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn decode_entities(text: &str) -> String {
    let mut out = text
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…");
    // 常见数字实体
    let mut rebuilt = String::new();
    let mut rest = out.as_str();
    while let Some(pos) = rest.find("&#") {
        rebuilt.push_str(&rest[..pos]);
        let tail = &rest[pos + 2..];
        if let Some(semi) = tail.find(';').filter(|i| *i <= 8) {
            let code = &tail[..semi];
            let parsed =
                if let Some(hex) = code.strip_prefix('x').or_else(|| code.strip_prefix('X')) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    code.parse::<u32>().ok()
                };
            if let Some(ch) = parsed.and_then(char::from_u32) {
                rebuilt.push(ch);
                rest = &tail[semi + 1..];
                continue;
            }
        }
        rebuilt.push_str("&#");
        rest = tail;
    }
    rebuilt.push_str(rest);
    out = rebuilt;
    out
}

pub fn html_to_text(html: &str) -> (String, String) {
    let lower = html.to_ascii_lowercase();
    let mut title = String::new();
    if let Some(start) = lower.find("<title") {
        if let Some(gt) = lower[start..].find('>') {
            let body_start = start + gt + 1;
            if let Some(end) = lower[body_start..].find("</title>") {
                title = squash(&decode_entities(&html[body_start..body_start + end]));
            }
        }
    }
    let mut stripped = html.to_string();
    for (open, close) in [
        ("<script", "</script>"),
        ("<style", "</style>"),
        ("<noscript", "</noscript>"),
    ] {
        loop {
            let lower = stripped.to_ascii_lowercase();
            let Some(start) = lower.find(open) else {
                break;
            };
            let Some(rel_end) = lower[start..].find(close) else {
                break;
            };
            let end = start + rel_end + close.len();
            stripped.replace_range(start..end, " ");
        }
    }
    let mut out = String::with_capacity(stripped.len() / 2);
    let mut in_tag = false;
    for ch in stripped.chars() {
        match ch {
            '<' => {
                in_tag = true;
            }
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = decode_entities(&out);
    let mut lines: Vec<String> = Vec::new();
    for raw_line in decoded.lines() {
        let line = raw_line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            if lines.last().is_some_and(|l| !l.is_empty()) {
                lines.push(String::new());
            }
        } else {
            lines.push(line);
        }
    }
    let text = lines.join("\n").trim().to_string();
    (title, text)
}

async fn bing_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let url = format!(
        "https://cn.bing.com/search?q={}&count={}",
        encode_query(query),
        limit
    );
    let (status, _, body) = http_text(ctx, &url, json!({ "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126 Safari/537.36", "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.6" }), cfg.timeout_ms(), 512 * 1024).await?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    let mut hits = Vec::new();
    let mut rest = body.as_str();
    while let Some(pos) = rest.find("b_algo") {
        let block = &rest[pos..];
        let slice = &block[..block.len().min(4000)];
        if let Some(link_pos) = slice.find("href=\"http") {
            let href = &slice[link_pos + 6..];
            if let Some(end) = href.find('"') {
                let url = decode_entities(&href[..end]);
                let title = if let Some(tpos) = slice.find("<h2") {
                    let after = &slice[tpos..];
                    if let Some(gt) = after.find('>') {
                        let inner = &after[gt + 1..];
                        let end_t = inner.find("</h2>").unwrap_or(inner.len());
                        squash(&decode_entities(&html_to_text(&inner[..end_t]).1))
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                let snippet = if let Some(ppos) = slice.find("<p") {
                    let after = &slice[ppos..];
                    if let Some(gt) = after.find('>') {
                        let inner = &after[gt + 1..];
                        let end_p = inner.find("</p>").unwrap_or(inner.len());
                        squash(&decode_entities(&html_to_text(&inner[..end_p]).1))
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                hits.push(Hit {
                    title: if title.is_empty() { url.clone() } else { title },
                    url,
                    snippet,
                    date: String::new(),
                    site: String::new(),
                });
                if hits.len() >= limit {
                    break;
                }
            }
        }
        rest = &block[1..];
    }
    Ok(hits)
}

async fn duckduckgo_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let url = format!(
        "https://html.duckduckgo.com/html/?q={}",
        encode_query(query)
    );
    let (status, _, body) = http_text(ctx, &url, json!({ "User-Agent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/126 Safari/537.36", "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.6" }), cfg.timeout_ms(), 512 * 1024).await?;
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    let mut hits = Vec::new();
    let mut rest = body.as_str();
    while let Some(pos) = rest.find("result__a") {
        let block = &rest[pos..];
        let slice = &block[..block.len().min(3000)];
        if let Some(hpos) = slice.find("href=\"") {
            let href = &slice[hpos + 6..];
            if let Some(end) = href.find('"') {
                let mut url = decode_entities(&href[..end]);
                if let Some(uddg) = url.find("uddg=") {
                    let val = &url[uddg + 5..];
                    let val = val.split('&').next().unwrap_or(val);
                    url = decode_query_component(val);
                } else if url.starts_with("//") {
                    url = format!("https:{url}");
                }
                let title = if let Some(gt) = slice.find('>') {
                    let inner = &slice[gt + 1..];
                    let end_t = inner.find("</a>").unwrap_or(inner.len());
                    squash(&decode_entities(&html_to_text(&inner[..end_t]).1))
                } else {
                    String::new()
                };
                let mut snippet = String::new();
                if let Some(sp) = slice.find("result__snippet") {
                    let after = &slice[sp..];
                    if let Some(gt) = after.find('>') {
                        let inner = &after[gt + 1..];
                        let end_p = inner
                            .find("</a>")
                            .or_else(|| inner.find("</div>"))
                            .unwrap_or(inner.len());
                        snippet = squash(&decode_entities(&html_to_text(&inner[..end_p]).1));
                    }
                }
                if url.starts_with("http") {
                    hits.push(Hit {
                        title: if title.is_empty() { url.clone() } else { title },
                        url,
                        snippet,
                        date: String::new(),
                        site: String::new(),
                    });
                    if hits.len() >= limit {
                        break;
                    }
                }
            }
        }
        rest = &block[1..];
    }
    Ok(hits)
}

fn decode_query_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

async fn searxng_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let base = cfg.base("searxng");
    let url = format!(
        "{}/search?q={}&format=json",
        base.trim_end_matches('/'),
        encode_query(query)
    );
    let value = http_json(
        ctx,
        "GET",
        &url,
        json!({}),
        None,
        cfg.timeout_ms(),
        1024 * 1024,
    )
    .await?;
    let hits: Vec<Hit> = value
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let mut hit = Hit::from_value(v)?;
            hit.url = hit.url.trim().to_string();
            Some(hit)
        })
        .take(limit)
        .collect();
    Ok(hits)
}

async fn deepseek_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let base = cfg.deepseek_base();
    let url = format!("{}/v1/tools/search", base.trim_end_matches('/'));
    let mut last_error = String::new();
    for key in cfg.keys("deepseek") {
        let body = json!({ "type": "text", "query": query, "count": (limit + 3).min(50), "need_content": false });
        match http_json(
            ctx,
            "POST",
            &url,
            json!({ "Content-Type": "application/json", "Authorization": format!("Bearer {key}") }),
            Some(&body),
            cfg.timeout_ms(),
            1536 * 1024,
        )
        .await
        {
            Ok(value) => {
                let mut seen = std::collections::HashSet::new();
                let hits: Vec<Hit> = value
                    .get("results")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Hit::from_value)
                    .filter(|h| seen.insert(h.url.clone()))
                    .take(limit)
                    .collect();
                if !hits.is_empty() {
                    return Ok(hits);
                }
                last_error = "DeepSeek 搜索没有结果".into();
            }
            Err(e) => last_error = e,
        }
    }
    Err(if last_error.is_empty() {
        "没有可用的 DeepSeek 搜索密钥".into()
    } else {
        last_error
    })
}

async fn tavily_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let base = if cfg.base("tavily").is_empty() {
        "https://api.tavily.com".to_string()
    } else {
        cfg.base("tavily")
    };
    let url = format!("{}/search", base.trim_end_matches('/'));
    let mut last_error = String::new();
    for key in cfg.keys("tavily") {
        let body = json!({ "api_key": key, "query": query, "max_results": limit, "search_depth": "basic", "include_answer": false });
        match http_json(
            ctx,
            "POST",
            &url,
            json!({ "Content-Type": "application/json", "Authorization": format!("Bearer {key}") }),
            Some(&body),
            cfg.timeout_ms(),
            1536 * 1024,
        )
        .await
        {
            Ok(value) => {
                let hits: Vec<Hit> = value
                    .get("results")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Hit::from_value)
                    .take(limit)
                    .collect();
                if !hits.is_empty() {
                    return Ok(hits);
                }
                last_error = "Tavily 没有结果".into();
            }
            Err(e) => last_error = e,
        }
    }
    Err(if last_error.is_empty() {
        "没有可用的 Tavily 密钥".into()
    } else {
        last_error
    })
}

async fn serper_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let base = if cfg.base("serper").is_empty() {
        "https://google.serper.dev".to_string()
    } else {
        cfg.base("serper")
    };
    let url = format!("{}/search", base.trim_end_matches('/'));
    let mut last_error = String::new();
    for key in cfg.keys("serper") {
        let body = json!({ "q": query, "num": limit });
        match http_json(
            ctx,
            "POST",
            &url,
            json!({ "Content-Type": "application/json", "X-API-KEY": key }),
            Some(&body),
            cfg.timeout_ms(),
            1536 * 1024,
        )
        .await
        {
            Ok(value) => {
                let hits: Vec<Hit> = value
                    .get("organic")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Hit::from_value)
                    .take(limit)
                    .collect();
                if !hits.is_empty() {
                    return Ok(hits);
                }
                last_error = "Serper 没有结果".into();
            }
            Err(e) => last_error = e,
        }
    }
    Err(if last_error.is_empty() {
        "没有可用的 Serper 密钥".into()
    } else {
        last_error
    })
}

async fn brave_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let base = if cfg.base("brave").is_empty() {
        "https://api.search.brave.com".to_string()
    } else {
        cfg.base("brave")
    };
    let url = format!(
        "{}/res/v1/web/search?q={}&count={}",
        base.trim_end_matches('/'),
        encode_query(query),
        limit
    );
    let mut last_error = String::new();
    for key in cfg.keys("brave") {
        match http_json(
            ctx,
            "GET",
            &url,
            json!({ "Accept": "application/json", "X-Subscription-Token": key }),
            None,
            cfg.timeout_ms(),
            1536 * 1024,
        )
        .await
        {
            Ok(value) => {
                let hits: Vec<Hit> = value
                    .pointer("/web/results")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|v| {
                        let mut hit = Hit::from_value(v)?;
                        if hit.date.is_empty() {
                            hit.date = v
                                .get("age")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                        }
                        Some(hit)
                    })
                    .take(limit)
                    .collect();
                if !hits.is_empty() {
                    return Ok(hits);
                }
                last_error = "Brave 没有结果".into();
            }
            Err(e) => last_error = e,
        }
    }
    Err(if last_error.is_empty() {
        "没有可用的 Brave 密钥".into()
    } else {
        last_error
    })
}

async fn fetch_text(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    raw_url: &str,
) -> Result<(String, String), String> {
    let parsed = url::Url::parse(raw_url.trim()).map_err(|e| format!("网址无效：{e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("只支持 http/https 网址".into());
    }
    // 配了 DeepSeek 官方密钥时先走官方 fetch（返回 Markdown），失败再本地抓取。
    if !cfg.keys("deepseek").is_empty() {
        let base = cfg.deepseek_base();
        let url = format!("{}/v1/tools/fetch", base.trim_end_matches('/'));
        for key in cfg.keys("deepseek") {
            let body = json!({ "url": parsed.as_str() });
            if let Ok(value) = http_json(ctx, "POST", &url, json!({ "Content-Type": "application/json", "Authorization": format!("Bearer {key}") }), Some(&body), cfg.timeout_ms(), 1900 * 1024).await {
                let title = value.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let content = value.get("content").and_then(Value::as_str).unwrap_or("").trim().to_string();
                if !content.is_empty() {
                    return Ok((if title.is_empty() { raw_url.to_string() } else { title }, content));
                }
            }
        }
    }
    let mut current = parsed;
    for _ in 0..4 {
        let (status, headers, body) = http_text(ctx, current.as_str(), json!({
            "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126 Safari/537.36",
            "Accept": "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5",
            "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.6"
        }), cfg.timeout_ms(), 1024 * 1024).await?;
        if (300..400).contains(&status) {
            if let Some(loc) = headers.get("location").and_then(Value::as_str) {
                current = current
                    .join(loc.trim())
                    .or_else(|_| url::Url::parse(loc.trim()))
                    .map_err(|e| format!("跳转地址无效：{e}"))?;
                continue;
            }
        }
        if !(200..300).contains(&status) {
            return Err(format!("页面返回 HTTP {status}"));
        }
        let (title_now, text) = html_to_text(&body);
        let title = title_now;
        if text.trim().is_empty() {
            return Err("页面没有可读正文".into());
        }
        return Ok((
            if title.is_empty() {
                current.to_string()
            } else {
                title
            },
            text,
        ));
    }
    Err("重定向次数过多".into())
}

pub async fn web_search(
    ctx: &PluginContext,
    oai_config: &Value,
    session: &mut Session,
    query: &str,
    site: Option<&str>,
    count: Option<usize>,
) -> Result<String, String> {
    let cfg = SearchConfig::from_oai_config(oai_config);
    if !cfg.enabled {
        return Err("联网搜索已在配置中关闭".into());
    }
    let mut q = query.trim().to_string();
    if q.is_empty() {
        return Err("搜索词不能为空".into());
    }
    if let Some(site) = site.map(str::trim).filter(|s| !s.is_empty()) {
        if !q.to_ascii_lowercase().contains("site:") {
            q = format!("site:{site} {q}");
        }
    }
    let chain = cfg.chain();
    if chain.is_empty() {
        return Err("没有可用的搜索后端，请在 [plugins.oai.search.backends] 里配置密钥".into());
    }
    session.take()?;
    let limit = count.unwrap_or(cfg.results).clamp(1, 20);
    let mut failures = Vec::new();
    for provider in &chain {
        let result = match provider.as_str() {
            "deepseek" => deepseek_search(ctx, &cfg, &q, limit).await,
            "tavily" => tavily_search(ctx, &cfg, &q, limit).await,
            "serper" => serper_search(ctx, &cfg, &q, limit).await,
            "brave" => brave_search(ctx, &cfg, &q, limit).await,
            "searxng" => searxng_search(ctx, &cfg, &q, limit).await,
            "bing" => bing_search(ctx, &cfg, &q, limit).await,
            "duckduckgo" => duckduckgo_search(ctx, &cfg, &q, limit).await,
            other => Err(format!("不支持的后端 {other}")),
        };
        match result {
            Ok(hits) if !hits.is_empty() => {
                let mut out = format!(
                    "搜索后端：{}；共 {} 条结果（请按需用 web_fetch 阅读原文）\n",
                    provider,
                    hits.len()
                );
                for (i, hit) in hits.iter().enumerate() {
                    out.push_str(&format!("{}. {}\n   {}\n", i + 1, hit.title, hit.url));
                    if !hit.site.is_empty() || !hit.date.is_empty() {
                        out.push_str(&format!(
                            "   {}{}\n",
                            hit.site,
                            if hit.date.is_empty() {
                                String::new()
                            } else {
                                format!(" · {}", hit.date)
                            }
                        ));
                    }
                    if !hit.snippet.is_empty() {
                        out.push_str(&format!("   {}\n", hit.snippet));
                    }
                }
                return Ok(out);
            }
            Ok(_) => failures.push(format!("{provider}：没有结果")),
            Err(e) => failures.push(format!("{provider}：{e}")),
        }
    }
    Err(format!("搜索失败——{}", failures.join("；")))
}

pub async fn web_fetch(
    ctx: &PluginContext,
    oai_config: &Value,
    session: &mut Session,
    raw_url: &str,
    offset: Option<usize>,
) -> Result<String, String> {
    let cfg = SearchConfig::from_oai_config(oai_config);
    if !cfg.enabled {
        return Err("联网抓取已在配置中关闭".into());
    }
    let url = raw_url.trim().to_string();
    if url.is_empty() {
        return Err("网址不能为空".into());
    }
    let start = offset.unwrap_or(0);
    if !session.cache.contains_key(&url) {
        session.take()?;
        let (title, text) = fetch_text(ctx, &cfg, &url).await?;
        let chars: Vec<char> = text.chars().collect();
        session.cache.insert(url.clone(), (title, chars));
    }
    let (title, chars) = session.cache.get(&url).cloned().unwrap();
    const PAGE: usize = 6000;
    if start >= chars.len() {
        return Ok(format!(
            "已到页面末尾（{}，共 {} 字符）。",
            title,
            chars.len()
        ));
    }
    let end = (start + PAGE).min(chars.len());
    let chunk: String = chars[start..end].iter().collect();
    let mut out = format!(
        "页面：{title}\n网址：{url}\n字符 {start}..{end} / {}\n---\n{chunk}",
        chars.len()
    );
    if end < chars.len() {
        out.push_str(&format!(
            "\n---\n（内容未结束，可传 offset={end} 继续读取下一页）"
        ));
    }
    Ok(out)
}

pub fn tool_definitions() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "web_search",
                "description": "联网搜索最新信息、新闻、版本、文档或事实。返回标题、网址、摘要。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "搜索词，尽量具体" },
                        "site": { "type": "string", "description": "可选，限定网站域名，如 github.com" },
                        "count": { "type": "integer", "description": "可选，返回条数 1-10" }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "web_fetch",
                "description": "读取一个网页正文（纯文本或 Markdown）。长页面用 offset 继续读。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": { "type": "string", "description": "要读取的 http/https 网址" },
                        "offset": { "type": "integer", "description": "可选，从第几个字符开始读" }
                    },
                    "required": ["url"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "image_search",
                "description": "联网图片搜索（DeepSeek 官方图片搜索，由自研搜索引擎支持）：mode=text 以文搜图（给 query）；mode=image 以图搜图（给 source：http(s) 图片链接、收件箱附件名或工作区相对路径，可再给辅助 query 与 region 相对裁剪区域）。返回图片临时直链/缩略图、来源页、标题、摘要、站点与时间等，并可自动把最相关结果图附给你看；要把图片发到群里可用 satori_action 的 send parts（type=image, source=图片链接），要看大图可用 view_image。",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "mode": { "type": "string", "enum": ["text", "image"], "description": "text=以文搜图（默认）；image=以图搜图" },
                        "query": { "type": "string", "description": "搜索词；mode=image 时可选，作为辅助检索文本" },
                        "source": { "type": "string", "description": "mode=image 必填：图片 http(s) 链接、收件箱附件名（如 img.jpg）或工作区相对路径" },
                        "region": {
                            "type": "object",
                            "description": "可选：只搜索图片的相对区域（0~1 坐标，默认整图）",
                            "properties": {
                                "x_min": { "type": "number" }, "y_min": { "type": "number" },
                                "x_max": { "type": "number" }, "y_max": { "type": "number" }
                            }
                        },
                        "count": { "type": "integer", "minimum": 1, "maximum": 20, "description": "可选，返回条数 1-20，默认跟随配置" },
                        "need_content": { "type": "boolean", "description": "可选，同时返回来源页图文正文摘要" },
                        "attach": { "type": "integer", "minimum": 0, "maximum": 4, "description": "可选，附带几张结果图片直接给你看（0 表示不看图，默认见配置）" }
                    }
                }
            }
        }
    ])
}
