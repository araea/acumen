use crate::config::{Config, Subscription, site_join, uri_encode};
use acumen_sdk::PluginContext;
use anyhow::{Result, anyhow, bail, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

static INBOX_TAGS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

pub fn inbox_tags_reset() {
    INBOX_TAGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Inbox {
    pub events: Vec<Event>,
    pub pending: Vec<Pending>,
    pub handoff: Option<Handoff>,
    #[serde(skip)]
    pub not_modified: bool,
}

#[derive(Clone, Deserialize)]
pub struct Pdf {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub outbound: String,
}

#[derive(Clone, Deserialize)]
pub struct Event {
    pub key: String,
    pub created: i64,
    #[serde(default)]
    pub kind: String,
    #[serde(default = "yes")]
    pub ready: bool,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub rev: i64,
    #[serde(default)]
    pub sequences: Vec<String>,
    #[serde(default)]
    pub pdfs: Vec<Pdf>,
    #[serde(flatten)]
    pub meta: crate::config::Meta,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
pub struct Pending {
    pub key: String,
    pub created: i64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(flatten)]
    pub meta: crate::config::Meta,
}

#[derive(Clone, Deserialize)]
pub struct Handoff {
    pub boundary: i64,
    #[serde(default)]
    pub has_orders: Option<bool>,
    pub text: String,
    #[serde(default)]
    pub view: String,
    #[serde(default)]
    pub previous: bool,
}

impl Handoff {
    pub fn request(&self) -> (&str, bool) {
        let view = self.view.trim();
        if !view.is_empty() {
            return (view, self.previous);
        }
        let at = chrono::DateTime::from_timestamp(self.boundary, 0)
            .map(|at| at.with_timezone(&crate::util::beijing()));
        if at.is_some_and(|at| at.hour() == 7 && at.minute() == 0) {
            ("上周期", false)
        } else {
            ("白班", false)
        }
    }
}

use chrono::Timelike;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub text: String,
    #[serde(default)]
    pub card: Option<crate::card::Card>,
    #[serde(default)]
    pub incomplete: bool,
    #[serde(default)]
    pub previous: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Status {
    pub alive: bool,
    pub through: Option<i64>,
    pub lag: Option<i64>,
    pub status: String,
    pub source: String,
    pub relay: Option<Relay>,
    pub origin: Option<Origin>,
    pub mirror: Option<Mirror>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Relay {
    pub active: bool,
    pub at: Option<i64>,
    pub age: Option<i64>,
    pub source: String,
    pub origin: String,
    pub device: String,
    pub through: Option<i64>,
    pub window: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Origin {
    pub profile: String,
    pub active: String,
    pub origins: Vec<OriginLine>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct OriginLine {
    pub name: String,
    pub down: bool,
    pub retry_in: i64,
    pub errors: i64,
    pub last_ok: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Mirror {
    pub pending: i64,
    pub sent: i64,
    pub failed: i64,
}

#[derive(Debug)]
pub struct SiteHttpError {
    pub status: u16,
    pub detail: String,
}

impl std::fmt::Display for SiteHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            401 => write!(f, "站点拒绝了只读令牌（HTTP 401）")?,
            403 => write!(f, "站点拒绝访问（HTTP 403）")?,
            _ => write!(f, "站点 HTTP {}", self.status)?,
        }
        if !self.detail.is_empty() {
            write!(f, "：{}", self.detail)?;
        }
        Ok(())
    }
}

impl std::error::Error for SiteHttpError {}

fn token_error(cfg: &Config) -> Option<anyhow::Error> {
    let token = cfg.token();
    if token.is_empty() {
        return Some(anyhow!(
            "尚未配置只读令牌：请在 GLES 推送台 → 站点与推送 → 只读令牌填写站点的 api_token"
        ));
    }
    if token
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control() || !ch.is_ascii())
    {
        return Some(anyhow!(
            "只读令牌格式无效：应为站点 api_token 原文，不含空格或换行"
        ));
    }
    None
}

fn auth_header(cfg: &Config) -> Result<String> {
    if let Some(error) = token_error(cfg) {
        return Err(error);
    }
    Ok(format!("Bearer {}", cfg.token()))
}

fn error_detail(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed)
        && let Some(text) = value
            .get("error")
            .or_else(|| value.get("message"))
            .and_then(Value::as_str)
    {
        return text.trim().chars().take(160).collect();
    }
    trimmed.chars().take(160).collect()
}

fn status_error(status: u16, raw: &str) -> anyhow::Error {
    SiteHttpError {
        status,
        detail: error_detail(raw),
    }
    .into()
}

pub async fn read_json(
    ctx: &PluginContext,
    cfg: &Config,
    path: &str,
    params: &[(&str, String)],
) -> Result<Value> {
    let authorization = auth_header(cfg)?;
    let mut url = site_join(cfg, path)?;
    if !params.is_empty() {
        let pairs: Vec<String> = params
            .iter()
            .map(|(key, value)| format!("{}={}", uri_encode(key), uri_encode(value)))
            .collect();
        url.push('?');
        url.push_str(&pairs.join("&"));
    }
    let headers = json!({
        "Authorization": authorization,
        "Accept": "application/json",
        "Accept-Encoding": "gzip"
    });
    let response = ctx
        .http_request_with_timeout("GET", &url, headers, None, 2 * 1024 * 1024, 20_000)
        .await
        .map_err(|error| anyhow!("排序站点连接失败（{}）", error.message))?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
    ensure!(response.get("status").is_some(), "排序站点未响应");
    let raw = response.get("body").and_then(Value::as_str).unwrap_or("");
    ensure!((200..300).contains(&status), status_error(status, raw));
    let value: Value = serde_json::from_str(raw).map_err(|_| anyhow!("排序站点响应不可读"))?;
    Ok(value)
}

pub async fn read<T: DeserializeOwned>(
    ctx: &PluginContext,
    cfg: &Config,
    path: &str,
    params: &[(&str, String)],
) -> Result<T> {
    let value = read_json(ctx, cfg, path, params).await?;
    serde_json::from_value(value).map_err(|error| anyhow!("排序站点响应格式不对：{error}"))
}

pub async fn read_inbox(
    ctx: &PluginContext,
    cfg: &Config,
    routes: &[Subscription],
    force: bool,
) -> Result<Inbox> {
    let authorization = auth_header(cfg)?;
    let brief = if cfg.pdf_attachments
        && routes
            .iter()
            .all(|r| !r.format_for(&cfg.push_format).image())
    {
        "1"
    } else {
        "0"
    };
    let tag_key = format!("{}|{brief}", cfg.site_url);
    let tag = if force {
        String::new()
    } else {
        INBOX_TAGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&tag_key)
            .cloned()
            .unwrap_or_default()
    };
    let url = format!("{}?brief={brief}", site_join(cfg, "api/inbox")?);
    let mut headers = serde_json::Map::new();
    headers.insert("Authorization".into(), json!(authorization));
    headers.insert("Accept".into(), json!("application/json"));
    headers.insert("Accept-Encoding".into(), json!("gzip"));
    if !tag.is_empty() {
        headers.insert("If-None-Match".into(), json!(tag));
    }
    let response = ctx
        .http_request_with_timeout(
            "GET",
            &url,
            Value::Object(headers),
            None,
            2 * 1024 * 1024,
            20_000,
        )
        .await
        .map_err(|error| anyhow!("排序站点连接失败（{}）", error.message))?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
    if status == 304 {
        return Ok(Inbox {
            not_modified: true,
            ..Default::default()
        });
    }
    let raw = response.get("body").and_then(Value::as_str).unwrap_or("");
    ensure!((200..300).contains(&status), status_error(status, raw));
    let etag = response
        .get("headers")
        .and_then(Value::as_object)
        .and_then(|map| {
            map.iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("etag"))
                .and_then(|(_, value)| value.as_str().map(str::to_string))
        })
        .filter(|value| !value.is_empty());
    let inbox: Inbox = serde_json::from_str(raw).map_err(|_| anyhow!("排序站点响应不可读"))?;
    if let Some(etag) = etag {
        INBOX_TAGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(tag_key, etag);
    }
    Ok(inbox)
}

/// 取站点文档（PDF）。保存到数据目录 cache/site/ 临时文件，读入内存后立即删除。
pub async fn fetch_document(ctx: &PluginContext, cfg: &Config, path: &str) -> Result<Vec<u8>> {
    let authorization = auth_header(cfg)?;
    let url = site_join(cfg, path)?;
    let headers = json!({"Authorization": authorization, "Accept": "*/*"});
    let data_dir = ctx.data_dir();
    let mut last_error: Option<anyhow::Error> = None;
    for attempt in 0..2 {
        let rel = format!("cache/site/fetch-{}-{}.bin", crate::util::now_ms(), attempt);
        let params = json!({
            "url": url,
            "path": rel,
            "headers": headers,
            "max_bytes": 64 * 1024 * 1024,
            "timeout_ms": 60_000,
            "method": "POST",
            "body": "",
        });
        let response = ctx
            .call_timeout("http_download", params, 65_000)
            .await
            .map_err(|error| anyhow!("站点连接失败：{}", error.message))?;
        let status = response.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
        if response.get("saved").and_then(Value::as_bool) == Some(true) {
            let bytes = std::fs::read(data_dir.join(&rel)).unwrap_or_default();
            let _ = std::fs::remove_file(data_dir.join(&rel));
            if !bytes.starts_with(b"%PDF-") {
                bail!("站点返回的不是 PDF");
            }
            ensure!(
                bytes.len() >= 128 && bytes.windows(5).any(|window| window == b"%%EOF"),
                "站点返回的 PDF 不完整"
            );
            return Ok(bytes);
        }
        let _ = std::fs::remove_file(data_dir.join(&rel));
        let retry_after = response
            .get("headers")
            .and_then(Value::as_object)
            .and_then(|map| {
                map.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"))
                    .and_then(|(_, v)| v.as_str())
            })
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(1)
            .clamp(1, 5);
        let detail = response
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("");
        let error = status_error(status, detail);
        if attempt == 0 && matches!(status, 429 | 502 | 503 | 504) {
            tokio::time::sleep(Duration::from_secs(retry_after)).await;
            last_error = Some(error);
            continue;
        }
        return Err(error);
    }
    Err(last_error.unwrap_or_else(|| anyhow!("站点 PDF 暂时不可用")))
}

pub async fn fetch_pdf(ctx: &PluginContext, cfg: &Config, id: &str) -> Result<Vec<u8>> {
    ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "出库单编号无效"
    );
    let path = format!("api/pdf/{id}");
    fetch_document(ctx, cfg, &path).await
}
