//! 联网搜索与网页读取：仅保留 DeepSeek 官方 `/v1/tools/{search,fetch}` 单后端。
//!
//! 设计约束（单一供应商契约）：
//! - 不存在第三方搜索供应商链，也不在本地抓取/解析 HTML 作为回退；
//! - 凭据优先取 `[plugins.oai.search.backends.deepseek]` 的显式覆盖，
//!   否则复用 `[plugins.oai.providers.deepseek]` / 控制台 / 指令保存的 DeepSeek 供应商
//!   地址与密钥（含 `DEEPSEEK_API_KEY` 环境变量）；
//! - 网络请求只发往归一化后的 DeepSeek 根地址 `/v1/tools/search` 与 `/v1/tools/fetch`。

use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::collections::HashMap;

const DEFAULT_DEEPSEEK_BASE: &str = "https://api.deepseek.com";
/// `web_fetch` 单页返回字符数；长页面通过 offset 翻页，并在会话内缓存原文避免重复请求。
const FETCH_PAGE_CHARS: usize = 6000;
const SESSION_CACHE_MAX: usize = 32;

#[derive(Debug, Clone)]
pub struct SearchConfig {
    pub enabled: bool,
    pub timeout_seconds: u64,
    pub results: usize,
    pub image_enabled: bool,
    pub image_attach: usize,
    pub image_timeout_seconds: u64,
    deepseek_keys: Vec<String>,
    deepseek_base: String,
    explicit_key: bool,
    explicit_base: bool,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            timeout_seconds: 20,
            results: 8,
            image_enabled: true,
            image_attach: 2,
            image_timeout_seconds: 90,
            deepseek_keys: Vec::new(),
            deepseek_base: DEFAULT_DEEPSEEK_BASE.to_string(),
            explicit_key: false,
            explicit_base: false,
        }
    }
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn split_keys(raw: &str) -> Vec<String> {
    raw.split(|c: char| c.is_whitespace() || c == ',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// 归一化 DeepSeek 根地址：去空白、尾斜杠与末尾 `/v1`，调用方统一拼接 `/v1/tools/...`。
fn normalize_base(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let trimmed = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    let trimmed = trimmed.trim_end_matches('/');
    if trimmed.is_empty() {
        DEFAULT_DEEPSEEK_BASE.to_string()
    } else {
        trimmed.to_string()
    }
}

impl SearchConfig {
    /// 纯配置解析：只读取 DeepSeek 逻辑相关键，旧版 `providers` 列表与其它供应商
    /// `backends.*` 一律忽略（不产生任何第三方请求）。
    pub fn from_oai_config(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(search) = v.get("search") {
            if let Some(b) = search.get("enabled").and_then(Value::as_bool) {
                cfg.enabled = b;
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
            // 兼容早期显式 DeepSeek 后端表；它仍然只描述 DeepSeek。
            if let Some(ds) = search.get("backends").and_then(|b| b.get("deepseek")) {
                let keys = split_keys(&text_field(ds, "api_key"));
                if !keys.is_empty() {
                    cfg.deepseek_keys = keys;
                    cfg.explicit_key = true;
                }
                let base = text_field(ds, "base_url");
                if !base.is_empty() {
                    cfg.deepseek_base = normalize_base(&base);
                    cfg.explicit_base = true;
                }
            }
        }
        // 复用 config.toml 的 DeepSeek 供应商地址与密钥（搜索与对话共用同一把官方密钥）。
        if let Some(provider) = v.get("providers").and_then(|p| p.get("deepseek")) {
            if !cfg.explicit_key {
                let keys = split_keys(&text_field(provider, "api_key"));
                if !keys.is_empty() {
                    cfg.deepseek_keys = keys;
                }
            }
            if !cfg.explicit_base {
                let base = text_field(provider, "api_base");
                if !base.is_empty() {
                    cfg.deepseek_base = normalize_base(&base);
                }
            }
        }
        cfg
    }

    /// 合并插件持久化状态（控制台面板 / `oai deepseek <密钥>` 指令写入的供应商凭据）
    /// 与环境变量 `DEEPSEEK_API_KEY`。优先于 config.toml，但低于显式搜索后端覆盖。
    pub fn merge_stored(&mut self, ctx: &PluginContext) {
        let oai_config = ctx.config();
        self.merge_stored_with(ctx, &oai_config);
    }

    pub fn from_ctx(ctx: &PluginContext) -> Self {
        let oai_config = ctx.config();
        let mut cfg = Self::from_oai_config(&oai_config);
        cfg.merge_stored_with(ctx, &oai_config);
        cfg
    }

    fn merge_stored_with(&mut self, ctx: &PluginContext, oai_config: &Value) {
        let oai_cfg = crate::state::OaiCfg::from_value(oai_config);
        let stored = crate::state::load(ctx);
        if let Some((base, key)) = stored.provider_credentials(&oai_cfg, "deepseek") {
            if !self.explicit_key {
                let keys = split_keys(&key);
                if !keys.is_empty() {
                    self.deepseek_keys = keys;
                }
            }
            if !self.explicit_base {
                let base = base.trim();
                if !base.is_empty() {
                    self.deepseek_base = normalize_base(base);
                }
            }
        } else if stored.provider_hidden("deepseek") && !self.explicit_key {
            self.deepseek_keys.clear();
        }
    }

    pub(crate) fn deepseek_keys(&self) -> Vec<String> {
        self.deepseek_keys.clone()
    }

    pub(crate) fn deepseek_base(&self) -> String {
        self.deepseek_base.clone()
    }

    pub(crate) fn image_timeout_ms(&self) -> u64 {
        self.image_timeout_seconds
            .saturating_mul(1000)
            .clamp(10_000, 180_000)
    }

    fn timeout_ms(&self) -> u64 {
        self.timeout_seconds.saturating_mul(1000)
    }
}

pub struct Session {
    pub cache: HashMap<String, (String, Vec<char>)>,
}

impl Session {
    pub fn new(_cfg: &SearchConfig) -> Self {
        Self {
            cache: HashMap::new(),
        }
    }
    /// 联网工具不设次数上限：保留接口以兼容各工具调用点。
    pub(crate) fn take(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn store(&mut self, url: String, title: String, text: String) {
        if self.cache.len() >= SESSION_CACHE_MAX && !self.cache.contains_key(&url) {
            // 防止超长会话无限累积页面原文；淘汰最早插入的条目即可。
            if let Some(oldest) = self.cache.keys().next().cloned() {
                self.cache.remove(&oldest);
            }
        }
        self.cache.insert(url, (title, text.chars().collect()));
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
        let snippet: String = text.chars().take(200).collect();
        return Err(format!("HTTP {status} {}", snippet.replace('\n', " ")));
    }
    serde_json::from_str(text).map_err(|e| format!("响应不是 JSON：{e}"))
}

fn format_deepseek_error(action: &str, raw: &str) -> String {
    let mut parts = raw.splitn(3, ' ');
    let status = if parts.next() == Some("HTTP") {
        parts.next().and_then(|s| s.parse::<u16>().ok())
    } else {
        None
    };
    let detail = if status.is_some() {
        parts.next().unwrap_or("").trim()
    } else {
        raw.trim()
    };
    match status {
        Some(401) => format!("{action}失败：DeepSeek 密钥无效（HTTP 401）"),
        Some(402) => format!("{action}失败：DeepSeek 账户余额不足（HTTP 402）"),
        Some(429) => format!("{action}失败：DeepSeek 接口限流，请稍后重试（HTTP 429）"),
        Some(code) if detail.is_empty() => {
            format!("{action}失败：DeepSeek 返回 HTTP {code}")
        }
        Some(code) => format!("{action}失败：DeepSeek 返回 HTTP {code}（{detail}）"),
        None => format!("{action}失败：{raw}"),
    }
}

fn missing_key_error(action: &str) -> String {
    format!(
        "{action}仅支持 DeepSeek 官方接口：请在 [plugins.oai.providers.deepseek] 配置密钥（或在控制台「AI 供应商」接入 DeepSeek），也可在 [plugins.oai.search.backends.deepseek] 配置 api_key"
    )
}

async fn deepseek_post(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    key: &str,
    tool: &str,
    body: &Value,
    max_bytes: usize,
) -> Result<Value, String> {
    let url = format!(
        "{}/v1/tools/{tool}",
        cfg.deepseek_base().trim_end_matches('/')
    );
    http_json(
        ctx,
        "POST",
        &url,
        json!({
            "Content-Type": "application/json",
            "Authorization": format!("Bearer {key}"),
        }),
        Some(body),
        cfg.timeout_ms(),
        max_bytes,
    )
    .await
}

fn search_body(query: &str, limit: usize) -> Value {
    json!({
        "type": "text",
        "query": query,
        "count": (limit + 3).min(50),
        "need_content": false,
    })
}

fn parse_search_hits(value: &Value, limit: usize) -> Vec<Hit> {
    let mut seen = std::collections::HashSet::new();
    value
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Hit::from_value)
        .filter(|h| seen.insert(h.url.clone()))
        .take(limit)
        .collect()
}

fn format_search_output(provider: &str, hits: &[Hit]) -> String {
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
    out
}

async fn deepseek_search(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<Hit>, String> {
    let keys = cfg.deepseek_keys();
    if keys.is_empty() {
        return Err(missing_key_error("联网搜索"));
    }
    let body = search_body(query, limit);
    let mut last_error = String::new();
    for key in &keys {
        match deepseek_post(ctx, cfg, key, "search", &body, 1536 * 1024).await {
            Ok(value) => {
                let hits = parse_search_hits(&value, limit);
                if !hits.is_empty() {
                    return Ok(hits);
                }
                last_error = "DeepSeek 搜索没有返回结果".into();
            }
            Err(e) => last_error = format_deepseek_error("联网搜索", &e),
        }
    }
    Err(last_error)
}

async fn deepseek_fetch(
    ctx: &PluginContext,
    cfg: &SearchConfig,
    raw_url: &str,
) -> Result<(String, String), String> {
    let keys = cfg.deepseek_keys();
    if keys.is_empty() {
        return Err(missing_key_error("网页读取"));
    }
    let body = json!({ "url": raw_url });
    let mut last_error = String::new();
    for key in &keys {
        match deepseek_post(ctx, cfg, key, "fetch", &body, 1900 * 1024).await {
            Ok(value) => {
                let title = value
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let content = value
                    .get("content")
                    .or_else(|| value.get("markdown"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if content.is_empty() {
                    last_error = "DeepSeek 网页读取没有返回正文".into();
                    continue;
                }
                let title = if title.is_empty() {
                    raw_url.to_string()
                } else {
                    title
                };
                return Ok((title, content));
            }
            Err(e) => last_error = format_deepseek_error("网页读取", &e),
        }
    }
    Err(last_error)
}

fn page_slice(url: &str, title: &str, chars: &[char], start: usize) -> String {
    if start >= chars.len() {
        return format!("已到页面末尾（{}，共 {} 字符）。", title, chars.len());
    }
    let end = (start + FETCH_PAGE_CHARS).min(chars.len());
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
    out
}

pub async fn web_search(
    ctx: &PluginContext,
    oai_config: &Value,
    session: &mut Session,
    query: &str,
    site: Option<&str>,
    count: Option<usize>,
) -> Result<String, String> {
    let mut cfg = SearchConfig::from_oai_config(oai_config);
    cfg.merge_stored(ctx);
    if !cfg.enabled {
        return Err("联网搜索已在配置中关闭".into());
    }
    let mut q = query.trim().to_string();
    if q.is_empty() {
        return Err("搜索词不能为空".into());
    }
    if let Some(site) = site.map(str::trim).filter(|s| !s.is_empty())
        && !q.to_ascii_lowercase().contains("site:")
    {
        q = format!("site:{site} {q}");
    }
    session.take()?;
    let limit = count.unwrap_or(cfg.results).clamp(1, 20);
    let hits = deepseek_search(ctx, &cfg, &q, limit).await?;
    Ok(format_search_output("deepseek", &hits))
}

pub async fn web_fetch(
    ctx: &PluginContext,
    oai_config: &Value,
    session: &mut Session,
    raw_url: &str,
    offset: Option<usize>,
) -> Result<String, String> {
    let mut cfg = SearchConfig::from_oai_config(oai_config);
    cfg.merge_stored(ctx);
    if !cfg.enabled {
        return Err("联网抓取已在配置中关闭".into());
    }
    let url = raw_url.trim().to_string();
    if url.is_empty() {
        return Err("网址不能为空".into());
    }
    let parsed = url::Url::parse(&url).map_err(|e| format!("网址无效：{e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("只支持 http/https 网址".into());
    }
    let start = offset.unwrap_or(0);
    if !session.cache.contains_key(&url) {
        session.take()?;
        let (title, text) = deepseek_fetch(ctx, &cfg, parsed.as_str()).await?;
        session.store(url.clone(), title, text);
    }
    let (title, chars) = session.cache.get(&url).cloned().unwrap();
    Ok(page_slice(&url, &title, &chars, start))
}

pub fn tool_definitions() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "web_search",
                "description": "联网搜索（DeepSeek 官方搜索接口）最新信息、新闻、版本、文档或事实。返回标题、网址、摘要。",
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
                "description": "通过 DeepSeek 官方网页读取接口读取一个网页正文（Markdown/纯文本）。长页面用 offset 继续读。",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_reuses_deepseek_provider_and_ignores_other_backends() {
        let cfg = SearchConfig::from_oai_config(&json!({
            "providers": {
                "deepseek": {
                    "api_base": "https://api.deepseek.com/v1/",
                    "api_key": "sk-provider"
                }
            },
            "search": {
                "enabled": true,
                "results": 5,
                "providers": ["auto", "legacy-provider"],
                "backends": {
                    "legacy-provider": {"api_key": "sk-legacy", "base_url": "https://legacy.example"},
                    "deepseek": {"api_key": ""}
                }
            }
        }));
        assert!(cfg.enabled);
        assert_eq!(cfg.results, 5);
        assert_eq!(cfg.deepseek_keys(), vec!["sk-provider"]);
        assert_eq!(cfg.deepseek_base(), "https://api.deepseek.com");
    }

    #[test]
    fn explicit_deepseek_backend_overrides_provider_and_splits_keys() {
        let cfg = SearchConfig::from_oai_config(&json!({
            "providers": {
                "deepseek": {"api_base": "https://api.deepseek.com/v1", "api_key": "sk-provider"}
            },
            "search": {
                "backends": {
                    "deepseek": {
                        "api_key": " sk-a, sk-b \n sk-c ",
                        "base_url": "https://gateway.example/v1/"
                    }
                }
            }
        }));
        assert_eq!(cfg.deepseek_keys(), vec!["sk-a", "sk-b", "sk-c"]);
        assert_eq!(cfg.deepseek_base(), "https://gateway.example");
    }

    #[test]
    fn legacy_third_party_only_config_has_no_deepseek_key() {
        let cfg = SearchConfig::from_oai_config(&json!({
            "search": {
                "providers": ["legacy-a", "legacy-b"],
                "backends": {
                    "legacy-a": {"api_key": "sk-a", "base_url": "https://a.example"},
                    "legacy-b": {"api_key": "sk-b", "base_url": "https://b.example"}
                }
            }
        }));
        assert!(cfg.deepseek_keys().is_empty());
        assert_eq!(cfg.deepseek_base(), DEFAULT_DEEPSEEK_BASE);
        let err = missing_key_error("联网搜索");
        assert!(
            err.contains("DeepSeek") && err.contains("providers.deepseek"),
            "{err}"
        );
    }

    #[test]
    fn clamps_limits_and_normalizes_base() {
        let cfg = SearchConfig::from_oai_config(&json!({
            "search": {
                "timeout_seconds": 999,
                "results": 0,
                "image_attach": 99,
                "image_timeout_seconds": 1
            }
        }));
        assert_eq!(cfg.timeout_seconds, 120);
        assert_eq!(cfg.results, 1);
        assert_eq!(cfg.image_attach, 4);
        assert_eq!(cfg.image_timeout_seconds, 10);
        assert_eq!(
            normalize_base("http://127.0.0.1:9000/v1"),
            "http://127.0.0.1:9000"
        );
        assert_eq!(
            normalize_base("https://api.deepseek.com/"),
            "https://api.deepseek.com"
        );
    }

    #[test]
    fn search_payload_dedups_hits_and_formats_result() {
        let body = search_body("rust", 3);
        assert_eq!(body["type"], "text");
        assert_eq!(body["query"], "rust");
        assert_eq!(body["count"], 6);
        assert_eq!(body["need_content"], false);

        let value = json!({
            "results": [
                {"title": "A", "url": "https://a.example", "summary": "  摘 要A "},
                {"title": "A dup", "url": "https://a.example", "summary": "dup"},
                {"title": "B", "url": "https://b.example", "site_name": "B站", "date": "2026-12-31"}
            ]
        });
        let hits = parse_search_hits(&value, 8);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].snippet, "摘 要A");
        assert_eq!(hits[1].site, "B站");
        let out = format_search_output("deepseek", &hits);
        assert!(out.starts_with("搜索后端：deepseek；共 2 条结果"));
        assert!(out.contains("1. A\n   https://a.example\n"));
        assert!(out.contains("B站 · 2026-12-31"));
        assert!(parse_search_hits(&value, 1).len() == 1);
    }

    #[test]
    fn fetch_pages_by_chars_and_reports_end() {
        let text: String = (0..6500)
            .map(|i| if i % 10 == 0 { '甲' } else { '字' })
            .collect();
        let chars: Vec<char> = text.chars().collect();
        let first = page_slice("https://e.example", "标题", &chars, 0);
        assert!(first.contains("页面：标题"));
        assert!(first.contains("字符 0..6000 / 6500"));
        assert!(first.contains("offset=6000"));
        let second = page_slice("https://e.example", "标题", &chars, 6000);
        assert!(second.contains("字符 6000..6500 / 6500"));
        assert!(!second.contains("offset="));
        let end = page_slice("https://e.example", "标题", &chars, 9999);
        assert!(end.contains("已到页面末尾"));
    }

    #[test]
    fn deepseek_errors_are_actionable() {
        assert!(format_deepseek_error("联网搜索", "HTTP 401 Unauthorized").contains("密钥无效"));
        assert!(format_deepseek_error("联网搜索", "HTTP 402 ").contains("余额不足"));
        assert!(format_deepseek_error("网页读取", "HTTP 429 slow down").contains("限流"));
        let other = format_deepseek_error("联网搜索", "HTTP 500 boom");
        assert!(
            other.contains("HTTP 500") && other.contains("boom"),
            "{other}"
        );
        assert!(format_deepseek_error("联网搜索", "连接超时").contains("连接超时"));
    }

    #[test]
    fn tool_definitions_only_expose_deepseek_backed_tools() {
        let defs = tool_definitions();
        let names: Vec<&str> = defs
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d.pointer("/function/name").and_then(Value::as_str))
            .collect();
        assert_eq!(names, vec!["web_search", "web_fetch", "image_search"]);
        let dump = defs.to_string().to_ascii_lowercase();
        for removed in [
            "tavily",
            "serper",
            "brave",
            "searxng",
            "duckduckgo",
            "bocha",
            "exa",
            "bing",
        ] {
            assert!(!dump.contains(removed), "tool description leaked {removed}");
        }
        assert!(dump.contains("deepseek"));
    }
}
