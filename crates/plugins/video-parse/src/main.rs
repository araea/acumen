//! 正文或 QQ 分享卡里的公开视频：直接发送成品，不在群里报进度或失败。
//! 平台各管取流，其余（准入、排队、去重、体积上限、发送）共用一条链路。

pub(crate) mod links {
    pub use acumen_video_links::*;
}
mod bilibili;
mod douyin;
mod egress;
mod extract;
mod kuaishou;
mod state;
mod tls;
mod toutiao;
mod ytdlp;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext};
use anyhow::{Result as AnyResult, anyhow, bail};
use links::Platform;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time;
use url::Url;

const API_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_INTERVAL_SECONDS: u64 = 600;
const MAX_LINKS: usize = 10;
const MAX_RAW_CANDIDATES: usize = MAX_LINKS * 4;
/// 宿主 send_file 的单文件上限（64 MiB）；配置可写更大，实际下发按此裁剪。
const HOST_FILE_CAP: u64 = 64 * 1024 * 1024;
static QUEUE: Semaphore = Semaphore::const_new(12);
/// 点歌的「导出音频」也走这道闸，别和视频取片挤在一起。
static TAKE_GATE: Semaphore = Semaphore::const_new(2);
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub max_size_mb: u64,
    pub prefer_quality: u32,
    pub send: String,
    pub max_videos_per_message: usize,
    pub interval_min_seconds: u64,
    pub interval_max_seconds: u64,
    pub timeout_seconds: u64,
    pub max_duration_seconds: u64,
    pub allow_fake_ip_dns: bool,
    pub cookie: String,
    pub platforms: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            max_size_mb: 80,
            prefer_quality: 64,
            send: "bubble".into(),
            max_videos_per_message: 3,
            interval_min_seconds: 0,
            interval_max_seconds: 0,
            timeout_seconds: 300,
            max_duration_seconds: 0,
            allow_fake_ip_dns: true,
            cookie: String::new(),
            platforms: Platform::IDS.iter().map(|id| (*id).to_string()).collect(),
        }
    }
}

impl Config {
    fn from_value(v: &Value) -> Self {
        let mut cfg = Config::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = b;
        }
        if let Some(n) = v.get("max_size_mb").and_then(Value::as_u64) {
            cfg.max_size_mb = n.clamp(1, 2048);
        }
        if let Some(n) = v.get("prefer_quality").and_then(Value::as_u64) {
            cfg.prefer_quality = n.min(2160) as u32;
        }
        if let Some(s) = v.get("send").and_then(Value::as_str) {
            cfg.send = s.to_string();
        }
        if let Some(n) = v.get("max_videos_per_message").and_then(Value::as_u64) {
            cfg.max_videos_per_message = (n as usize).min(MAX_LINKS);
        }
        if let Some(n) = v.get("interval_min_seconds").and_then(Value::as_u64) {
            cfg.interval_min_seconds = n.min(MAX_INTERVAL_SECONDS);
        }
        if let Some(n) = v.get("interval_max_seconds").and_then(Value::as_u64) {
            cfg.interval_max_seconds = n.min(MAX_INTERVAL_SECONDS);
        }
        if let Some(n) = v.get("timeout_seconds").and_then(Value::as_u64) {
            cfg.timeout_seconds = n.clamp(30, 1800);
        }
        if let Some(n) = v.get("max_duration_seconds").and_then(Value::as_u64) {
            cfg.max_duration_seconds = n.min(86400);
        }
        if let Some(b) = v.get("allow_fake_ip_dns").and_then(Value::as_bool) {
            cfg.allow_fake_ip_dns = b;
        }
        if let Some(s) = v.get("cookie").and_then(Value::as_str) {
            cfg.cookie = s.to_string();
        }
        if let Some(arr) = v.get("platforms").and_then(Value::as_array) {
            cfg.platforms = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        cfg
    }

    fn claims(&self, raw: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let parsed = Url::parse(raw)
            .ok()
            .or_else(|| links::normalize_video_link(raw).and_then(|u| Url::parse(&u).ok()));
        parsed
            .and_then(|url| links::route(&url))
            .is_some_and(|route| {
                self.platforms
                    .iter()
                    .any(|id| Platform::from_config(id) == Some(route.platform))
            })
    }

    fn network(&self) -> egress::Network {
        egress::Network(self.allow_fake_ip_dns)
    }

    fn cap(&self) -> u64 {
        (self.max_size_mb.clamp(1, 2048) * 1_048_576).min(HOST_FILE_CAP)
    }

    fn budget(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds.clamp(30, 1800))
    }

    fn video_limit(&self) -> usize {
        if self.max_videos_per_message == 0 {
            MAX_LINKS
        } else {
            self.max_videos_per_message.min(MAX_LINKS)
        }
    }
}

struct Candidate {
    route: links::Route,
    url: Url,
}

fn candidates_from_links(
    links_in: impl IntoIterator<Item = String>,
    config: &Config,
    enforce_platforms: bool,
) -> Vec<Candidate> {
    let enabled: HashSet<Platform> = if enforce_platforms {
        config
            .platforms
            .iter()
            .filter_map(|id| Platform::from_config(id))
            .collect()
    } else {
        Platform::IDS
            .iter()
            .filter_map(|id| Platform::from_config(id))
            .collect()
    };
    let mut seen = HashSet::new();
    links_in
        .into_iter()
        .filter_map(|raw| {
            let mut url = Url::parse(&raw).ok()?;
            let route = links::route(&url)?;
            if !enabled.contains(&route.platform) {
                return None;
            }
            url.set_fragment(None);
            let dedupe_key = route
                .key
                .clone()
                .unwrap_or_else(|| links::canonical_url_key(url.as_str()));
            if !seen.insert((route.platform, dedupe_key)) {
                return None;
            }
            Some(Candidate { route, url })
        })
        .take(MAX_RAW_CANDIDATES)
        .collect()
}

fn task_interval_seconds(config: &Config) -> u64 {
    let a = config.interval_min_seconds.min(MAX_INTERVAL_SECONDS);
    let b = config.interval_max_seconds.min(MAX_INTERVAL_SECONDS);
    let (lo, hi) = (a.min(b), a.max(b));
    if hi <= lo {
        return lo;
    }
    let span = hi - lo + 1;
    let r = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0) as u64;
    lo + r % span
}

struct Resolved {
    platform: Platform,
    id: String,
    url: Url,
    page: Option<reqwest::Response>,
}

const SHORT_CACHE_TTL: Duration = Duration::from_secs(3600);
const SHORT_CACHE_MAX: usize = 512;

struct CachedLanding {
    at: Instant,
    url: Url,
}

static SHORT_CACHE: LazyLock<Mutex<HashMap<String, CachedLanding>>> = LazyLock::new(Mutex::default);
/// 同一条短链并发到达时单飞展开：第一个请求落地后其余直接命中缓存。
static LANDING_GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// B 站短链同一 token 的每次分享都带不同追踪参数，缓存键只留域名与路径。
fn short_cache_key(url: &Url) -> String {
    // 与 webshot 去重共用同一份规范化：剥离分享跟踪参数，同一短链的不同分享来源合并。
    links::canonical_url_key(url.as_str())
}

fn forward_descriptor(segments: &Value, message_id: &str, channel_id: &str) -> Option<Value> {
    let mut source = extract::forward_source(segments)?;
    source["message_id"] = json!(message_id);
    source["channel_id"] = json!(channel_id);
    Some(source)
}

/// 展开合并转发里带视频链接的消息；优先走宿主 forward_read（内核缓存 → resId 兜底），
/// 限制节点数与嵌套层数，避免恶意转发把一次取片拖垮。
async fn collect_forward_links(ctx: &PluginContext, source: Value, out: &mut Vec<String>) {
    let mut stack = vec![(source, 0usize)];
    let mut visited: HashSet<String> = HashSet::new();
    let mut budget = 80usize;
    while let Some((current, depth)) = stack.pop() {
        if depth > 2 || budget == 0 {
            break;
        }
        let id = current
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let message_id = current
            .get("message_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let channel = current
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if id.is_empty() && message_id.is_empty() {
            continue;
        }
        if !visited.insert(format!("{id}|{message_id}")) {
            continue;
        }
        let mut params = json!({ "id": id, "message_id": message_id });
        if !channel.is_empty() {
            params["channel_id"] = json!(channel);
        }
        let value = match ctx.call_timeout("forward_read", params, 15_000).await {
            Ok(value) => value,
            Err(error) => {
                ctx.log(
                    "debug",
                    &format!("合并转发展开失败：{}", short_message(&error.to_string())),
                );
                continue;
            }
        };
        let nodes = value
            .get("nodes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for node in nodes {
            if budget == 0 {
                break;
            }
            budget -= 1;
            let text = node.get("text").and_then(Value::as_str).unwrap_or("");
            let segments = node.get("segments").cloned().unwrap_or(Value::Null);
            for url in extract::message_links(text, &segments) {
                if !out.iter().any(|seen| seen == &url) {
                    out.push(url);
                }
            }
            if let Some(nested) = extract::forward_source(&segments) {
                let mut child = nested;
                child["message_id"] = node.get("message_id").cloned().unwrap_or(Value::Null);
                if !channel.is_empty() {
                    child["channel_id"] = json!(channel);
                }
                stack.push((child, depth + 1));
            }
        }
    }
}

fn cached_landing(url: &Url) -> Option<Url> {
    let cache = SHORT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let entry = cache.get(&short_cache_key(url))?;
    (entry.at.elapsed() < SHORT_CACHE_TTL).then(|| entry.url.clone())
}

fn remember_landing(input: &Url, landing: &Url) {
    let key = short_cache_key(input);
    let mut cache = SHORT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, entry| entry.at.elapsed() < SHORT_CACHE_TTL);
    if cache.len() >= SHORT_CACHE_MAX
        && !cache.contains_key(&key)
        && let Some(stale) = cache.keys().next().cloned()
    {
        cache.remove(&stale);
    }
    cache.insert(
        key,
        CachedLanding {
            at: Instant::now(),
            url: landing.clone(),
        },
    );
}

fn env_base(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.trim().is_empty())
}

fn override_origin(url: &Url, base: &str) -> Option<Url> {
    let mut out = Url::parse(base.trim()).ok()?;
    out.set_path(url.path());
    out.set_query(url.query());
    Some(out)
}

fn canonical_landing(platform: Platform, url: &Url) -> Option<Url> {
    let host = match platform {
        Platform::Bilibili => "www.bilibili.com",
        Platform::Douyin => "www.douyin.com",
        Platform::Kuaishou => "www.kuaishou.com",
        Platform::Toutiao => "www.toutiao.com",
        _ => return Some(url.clone()),
    };
    let mut out = Url::parse(&format!("https://{host}")).ok()?;
    out.set_path(url.path());
    out.set_query(url.query());
    Some(out)
}

async fn resolve(network: egress::Network, candidate: Candidate) -> AnyResult<Resolved> {
    let Candidate { route, mut url } = candidate;
    let platform = route.platform;
    let _ = url.set_scheme("https");
    url.set_fragment(None);
    let (id, page) = if let Some(id) = route.key {
        (id, None)
    } else {
        let ua = match platform {
            Platform::Kuaishou => kuaishou::UA,
            Platform::Douyin => douyin::UA,
            Platform::Toutiao => toutiao::UA,
            _ => bilibili::UA,
        };
        let original = url.clone();
        let base = match platform {
            Platform::Bilibili => env_base("ACUMEN_BILI_SHORT_BASE"),
            Platform::Douyin => env_base("ACUMEN_DOUYIN_BASE"),
            Platform::Kuaishou => env_base("ACUMEN_KUAISHOU_BASE"),
            Platform::Toutiao => env_base("ACUMEN_TOUTIAO_BASE"),
            _ => None,
        };
        let fetch_url = base
            .as_deref()
            .and_then(|b| override_origin(&original, b))
            .unwrap_or_else(|| original.clone());
        let cached = cached_landing(&original);
        let mut was_cached = cached.is_some();
        let (landing_raw, warmed) = if let Some(landing) = cached {
            (landing, None)
        } else {
            let _guard = LANDING_GUARD.lock().await;
            if let Some(landing) = cached_landing(&original) {
                was_cached = true;
                (landing, None)
            } else {
                match platform {
                    Platform::Douyin | Platform::Kuaishou | Platform::Toutiao => {
                        let response = egress::page(network, &fetch_url, ua, API_TIMEOUT).await?;
                        let landing = response.url().clone();
                        (landing, Some(response))
                    }
                    _ => (
                        egress::landing_url(network, &fetch_url, ua, API_TIMEOUT).await?,
                        None,
                    ),
                }
            }
        };
        let landing = if base.is_some() {
            canonical_landing(platform, &landing_raw).unwrap_or(landing_raw)
        } else {
            landing_raw
        };
        let id = links::route(&landing)
            .filter(|r| r.platform == platform)
            .and_then(|r| r.key)
            .ok_or_else(|| anyhow!("分享短链没有落到同平台的作品页"))?;
        if !was_cached {
            remember_landing(&original, &landing);
        }
        url = landing;
        (id, warmed)
    };
    if !links::normalize(platform, &id, &mut url) {
        bail!("作品地址归一化失败");
    }
    Ok(Resolved {
        platform,
        id,
        url,
        page,
    })
}

enum SendMode {
    File,
    Bubble,
    Both,
}

impl SendMode {
    fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "file" | "文件" | "群文件" => Self::File,
            "video" | "bubble" | "气泡" | "视频" => Self::Bubble,
            _ => Self::Both,
        }
    }
}

pub(crate) struct Variant {
    pub(crate) note: String,
    pub(crate) body: VariantBody,
}

pub(crate) enum VariantBody {
    Direct {
        mirrors: Vec<Vec<String>>,
    },
    Dash {
        video: Vec<String>,
        audio: Vec<String>,
    },
}

struct Source {
    title: String,
    duration: Option<u64>,
    ua: &'static str,
    referer: Option<&'static str>,
    variants: Vec<Variant>,
}

struct Artifact {
    path: PathBuf,
    size: u64,
    title: String,
    note: String,
}

fn check_duration(duration: Option<u64>, limit: u64) -> AnyResult<()> {
    if limit > 0 && duration.is_some_and(|d| d > limit) {
        bail!("超过视频时长上限（{limit} 秒）");
    }
    Ok(())
}

async fn bili_source(video: &bilibili::Video, config: &Config, cap: u64) -> AnyResult<Source> {
    let variants = bilibili::plan(
        config.network(),
        video,
        config.prefer_quality,
        cap,
        &config.cookie,
        API_TIMEOUT,
    )
    .await?;
    Ok(Source {
        title: video.title.clone(),
        duration: video.duration,
        ua: bilibili::UA,
        referer: Some(bilibili::REFERER),
        variants,
    })
}

fn fallback_eligible(error: &str) -> bool {
    ![
        "付费",
        "充电",
        "大会员",
        "试看",
        "DRM",
        "时长上限",
        "大小上限",
        "最小",
    ]
    .iter()
    .any(|needle| error.contains(needle))
}

#[allow(clippy::too_many_arguments)]
async fn fetch(
    ctx: &PluginContext,
    resolved: Resolved,
    bili: Option<&bilibili::Video>,
    config: &Config,
    dir: &Path,
    cap: u64,
    skip_duration: bool,
) -> AnyResult<Artifact> {
    let Resolved {
        platform,
        id,
        mut url,
        page,
    } = resolved;
    if cap == 0 {
        bail!("实现端不允许上传视频");
    }
    let limit = if skip_duration {
        0
    } else {
        config.max_duration_seconds
    };
    let network = config.network();
    let native = match platform {
        Platform::Bilibili => match bili {
            Some(video) => {
                check_duration(video.duration, limit)?;
                Some(bili_source(video, config, cap).await)
            }
            None => None,
        },
        Platform::Douyin => Some(douyin::parse(network, &url, page, config.prefer_quality).await),
        Platform::Kuaishou => Some(kuaishou::parse(network, &url, page).await),
        Platform::Toutiao => Some(toutiao::parse(network, &url, page, config.prefer_quality).await),
        _ => None,
    };
    if let Some(source) = native {
        let result = match source {
            Ok(source) => {
                check_duration(source.duration, limit)?;
                download_source(network, &source, dir, cap, &id).await
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(artifact) => return Ok(artifact),
            Err(error) if platform == Platform::Bilibili => {
                if !fallback_eligible(&format!("{error:#}")) {
                    return Err(error);
                }
                let msg = format!("{error:#}");
                ctx.log(
                    "info",
                    &format!("B 站原生接口未成（{}），回退 yt-dlp", short_message(&msg)),
                );
            }
            Err(error) if platform == Platform::Douyin => {
                ctx.log(
                    "debug",
                    &format!(
                        "抖音原生取片失败，尝试 yt-dlp：{}",
                        short_message(&format!("{error:#}"))
                    ),
                );
                url = Url::parse(&format!("https://www.douyin.com/video/{id}"))?;
            }
            Err(error) if platform == Platform::Toutiao => {
                ctx.log(
                    "debug",
                    &format!(
                        "今日头条原生取片失败，尝试 yt-dlp：{}",
                        short_message(&format!("{error:#}"))
                    ),
                );
                url = Url::parse(&format!("https://www.toutiao.com/video/{id}/"))?;
            }
            Err(error) => return Err(error),
        }
    }
    ytdlp::fetch(
        network,
        platform,
        &url,
        dir,
        cap,
        config.prefer_quality,
        limit,
    )
    .await
}

struct Scratch(PathBuf);

impl Scratch {
    fn in_dir(dir: &Path) -> AnyResult<Self> {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = dir.join(format!(
            "job-{:032x}",
            nanos ^ ((seq as u128) << 64) ^ ((std::process::id() as u128) << 32)
        ));
        std::fs::create_dir_all(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700));
        }
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn page_state(html: &str, marker: &str) -> Option<Value> {
    // 页面里可能先出现同名标识符（例如脚本常量或注释），逐个定位真正的 `= {...}` 赋值。
    let mut rest = html;
    while let Some(pos) = rest.find(marker) {
        let after = rest[pos + marker.len()..].trim_start();
        if let Some(json) = after.strip_prefix('=') {
            if let Some(value) = serde_json::Deserializer::from_str(json.trim_start())
                .into_iter::<Value>()
                .next()
                .and_then(Result::ok)
            {
                return Some(value);
            }
        }
        rest = &rest[pos + marker.len()..];
    }
    None
}

async fn download_source(
    network: egress::Network,
    source: &Source,
    dir: &Path,
    cap: u64,
    id: &str,
) -> AnyResult<Artifact> {
    let mut failure = anyhow!("没有可下载的视频地址");
    for variant in &source.variants {
        let result = match &variant.body {
            VariantBody::Direct { mirrors } => {
                let path = dir.join("direct.mp4");
                match download_direct(network, mirrors, &path, cap, source).await {
                    Ok(size) => Ok((path, size)),
                    Err(error) => {
                        let _ = tokio::fs::remove_file(&path).await;
                        Err(error)
                    }
                }
            }
            VariantBody::Dash { video, audio } => {
                download_dash(network, video, audio, dir, cap, source).await
            }
        };
        match result {
            Ok((path, size)) => {
                return Ok(Artifact {
                    path,
                    size,
                    title: if source.title.trim().is_empty() {
                        id.to_owned()
                    } else {
                        source.title.clone()
                    },
                    note: variant.note.clone(),
                });
            }
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

async fn download_direct(
    network: egress::Network,
    mirrors: &[Vec<String>],
    path: &Path,
    cap: u64,
    source: &Source,
) -> AnyResult<u64> {
    let mut failure = anyhow!("没有可下载的视频地址");
    for urls in mirrors {
        match download_segments(network, urls, path, cap, source).await {
            Ok(size) => {
                if has_mp4_header(path).await? {
                    return Ok(size);
                }
                failure = anyhow!("CDN 没有返回 MP4 视频");
            }
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

async fn request_cdn(
    network: egress::Network,
    raw: &str,
    source: &Source,
) -> AnyResult<reqwest::Response> {
    let url = Url::parse(raw).map_err(|_| anyhow!("CDN 地址无效"))?;
    if !egress::public_shape(&url) {
        bail!("CDN 地址不受支持");
    }
    let mut request = network
        .client()
        .get(url)
        .header(reqwest::header::USER_AGENT, source.ua)
        .header(reqwest::header::ACCEPT, "*/*");
    if let Some(referer) = source.referer {
        request = request.header(reqwest::header::REFERER, referer);
    }
    let response = request
        .send()
        .await
        .map_err(|error| anyhow!("CDN 请求失败：{}", error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        bail!("CDN 返回 HTTP {status}");
    }
    Ok(response)
}

async fn download_segments(
    network: egress::Network,
    urls: &[String],
    path: &Path,
    cap: u64,
    source: &Source,
) -> AnyResult<u64> {
    let mut file = tokio::fs::File::create(path).await?;
    let mut total = 0u64;
    for raw in urls {
        let mut response = request_cdn(network, raw, source).await?;
        if response
            .content_length()
            .is_some_and(|length| length > cap - total)
        {
            bail!("视频超过大小上限");
        }
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| anyhow!("CDN 读取失败：{}", error.without_url()))?
        {
            total = total.saturating_add(chunk.len() as u64);
            if total > cap {
                bail!("视频超过大小上限");
            }
            file.write_all(&chunk).await?;
        }
    }
    file.flush().await?;
    if total == 0 {
        bail!("CDN 返回了空文件");
    }
    Ok(total)
}

/// 视频轨与音频轨并行下载时共享同一个字节预算，超过上限立刻失败。
struct ByteBudget {
    used: AtomicU64,
    cap: u64,
}

impl ByteBudget {
    fn new(cap: u64) -> Self {
        Self {
            used: AtomicU64::new(0),
            cap,
        }
    }
    fn reserve(&self, bytes: u64) -> AnyResult<()> {
        let mut used = self.used.load(Ordering::Relaxed);
        loop {
            let next = used
                .checked_add(bytes)
                .filter(|next| *next <= self.cap)
                .ok_or_else(|| anyhow!("视频超过大小上限"))?;
            match self
                .used
                .compare_exchange_weak(used, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Ok(()),
                Err(actual) => used = actual,
            }
        }
    }
    fn release(&self, bytes: u64) {
        if bytes > 0 {
            self.used.fetch_sub(bytes, Ordering::Relaxed);
        }
    }
}

async fn download_track(
    network: egress::Network,
    urls: &[String],
    path: &Path,
    budget: &ByteBudget,
    source: &Source,
) -> AnyResult<u64> {
    if budget.cap == 0 {
        bail!("视频超过大小上限");
    }
    let mut failure = anyhow!("没有可下载的视频地址");
    for raw in urls {
        let mut reserved = 0u64;
        let result = async {
            let mut response = request_cdn(network, raw, source).await?;
            if response
                .content_length()
                .is_some_and(|length| length > budget.cap)
            {
                bail!("视频超过大小上限");
            }
            let mut file = tokio::fs::File::create(path).await?;
            let mut total = 0u64;
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|error| anyhow!("CDN 读取失败：{}", error.without_url()))?
            {
                let len = chunk.len() as u64;
                budget.reserve(len)?;
                reserved = reserved.saturating_add(len);
                total = total.saturating_add(len);
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
            if total == 0 {
                bail!("CDN 返回了空文件");
            }
            Ok::<u64, anyhow::Error>(total)
        }
        .await;
        match result {
            Ok(size) => return Ok(size),
            Err(error) => {
                budget.release(reserved);
                let _ = tokio::fs::remove_file(path).await;
                failure = error;
            }
        }
    }
    let _ = tokio::fs::remove_file(path).await;
    Err(failure)
}

async fn download_dash(
    network: egress::Network,
    video: &[String],
    audio: &[String],
    dir: &Path,
    cap: u64,
    source: &Source,
) -> AnyResult<(PathBuf, u64)> {
    let video_path = dir.join("video.m4s");
    let audio_path = dir.join("audio.m4s");
    let budget = ByteBudget::new(cap);
    let has_audio = !audio.is_empty();
    tokio::try_join!(
        download_track(network, video, &video_path, &budget, source),
        async {
            if has_audio {
                download_track(network, audio, &audio_path, &budget, source).await
            } else {
                Ok(0)
            }
        }
    )?;
    let output = dir.join("merged.mp4");
    merge_dash(
        &video_path,
        has_audio.then_some(audio_path.as_path()),
        &output,
        dir,
    )
    .await?;
    let size = tokio::fs::metadata(&output)
        .await
        .map_err(|_| anyhow!("没有可上传的 MP4（DASH 合流失败）"))?
        .len();
    if size == 0 || size > cap {
        bail!("成品为空或超过大小上限");
    }
    if !has_mp4_header(&output).await? {
        bail!("DASH 合流后的文件不是 MP4 视频");
    }
    let _ = tokio::fs::remove_file(&video_path).await;
    if has_audio {
        let _ = tokio::fs::remove_file(&audio_path).await;
    }
    Ok((output, size))
}

async fn merge_dash(
    video: &Path,
    audio: Option<&Path>,
    output: &Path,
    dir: &Path,
) -> AnyResult<()> {
    let mut command = Command::new(ytdlp::ffmpeg_program());
    command
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(video);
    if let Some(audio) = audio {
        command.arg("-i").arg(audio);
    }
    command.arg("-map").arg("0:v:0");
    if audio.is_some() {
        command.arg("-map").arg("1:a:0?");
    }
    command
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(output)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env_clear()
        .env("HOME", dir)
        .env("TMPDIR", dir);
    for name in [
        "PATH",
        "PREFIX",
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let output_result = time::timeout(Duration::from_secs(180), command.output())
        .await
        .map_err(|_| anyhow!("FFmpeg 合流超时"))?
        .map_err(|e| anyhow!("无法运行 FFmpeg：{e}"))?;
    if !output_result.status.success() {
        let stderr = String::from_utf8_lossy(&output_result.stderr);
        let hint = if stderr.to_ascii_lowercase().contains("not found") {
            "（请确认已安装 FFmpeg）"
        } else {
            ""
        };
        bail!("DASH 合流失败{hint}");
    }
    Ok(())
}

async fn has_mp4_header(path: &Path) -> AnyResult<bool> {
    let mut head = [0; 12];
    let mut file = tokio::fs::File::open(path).await?;
    Ok(file.read_exact(&mut head).await.is_ok() && &head[4..8] == b"ftyp")
}

fn sanitize_title(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| {
            if matches!(
                c,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t'
            ) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = clean.trim().trim_matches('.').trim();
    let name: String = trimmed.chars().take(60).collect();
    if name.is_empty() {
        "media".into()
    } else {
        name
    }
}

fn short_message(text: &str) -> String {
    text.chars().take(180).collect()
}

async fn send_leg(
    ctx: &PluginContext,
    rel: &str,
    name: &str,
    mime: &str,
    as_video: bool,
    op_id: &str,
) -> Result<(), String> {
    let mut params = json!({ "path": rel, "name": name, "mime": mime, "op_id": op_id });
    if as_video {
        params["video"] = json!(true);
    }
    let value = ctx
        .call_timeout("send_file", params, 160_000)
        .await
        .map_err(|error| format!("{error}"))?;
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "failed" {
        Err(value
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("发送失败")
            .to_string())
    } else {
        Ok(())
    }
}

async fn send(
    ctx: &PluginContext,
    data_dir: &Path,
    config: &Config,
    artifact: &Artifact,
    op_base: &str,
) -> Result<(), String> {
    let rel = artifact
        .path
        .strip_prefix(data_dir)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .map_err(|_| "产物不在插件数据目录内".to_string())?;
    let name = format!("{}.mp4", sanitize_title(&artifact.title));
    let mode = SendMode::parse(&config.send);
    let mut sent = false;
    let mut failure: Option<String> = None;
    if matches!(mode, SendMode::Bubble | SendMode::Both) {
        match send_leg(ctx, &rel, &name, "video/mp4", true, &format!("{op_base}:v")).await {
            Ok(()) => sent = true,
            Err(error) => {
                ctx.log(
                    "warn",
                    &format!("视频气泡没发出去：{}", short_message(&error)),
                );
                failure = Some(error);
            }
        }
    }
    if matches!(mode, SendMode::File | SendMode::Both) {
        match send_leg(
            ctx,
            &rel,
            &name,
            "video/mp4",
            false,
            &format!("{op_base}:f"),
        )
        .await
        {
            Ok(()) => sent = true,
            Err(error) => {
                ctx.log(
                    "warn",
                    &format!("视频文件没发出去：{}", short_message(&error)),
                );
                failure = Some(error);
            }
        }
    }
    if !sent {
        return Err(failure.unwrap_or_else(|| "成品没有发出去".into()));
    }
    Ok(())
}

fn queue_permit() -> Result<SemaphorePermit<'static>, String> {
    QUEUE.try_acquire().map_err(|_| "取片队列已满".to_string())
}

async fn gate_permit() -> Result<SemaphorePermit<'static>, String> {
    time::timeout(Duration::from_secs(30), TAKE_GATE.acquire())
        .await
        .map_err(|_| "排队时间过长".to_string())?
        .map_err(|_| "取片闸门已关闭".to_string())
}

enum TakeOutcome {
    Delivered,
    Duplicate,
}

#[allow(clippy::too_many_arguments)]
async fn take_one(
    ctx: &PluginContext,
    config: &Config,
    target: Option<&str>,
    requester: &str,
    candidate: Candidate,
    seen: &mut HashSet<String>,
    use_lease: bool,
    skip_duration: bool,
    op_base: &str,
    budget: Duration,
) -> Result<TakeOutcome, String> {
    let _queued = queue_permit()?;
    let work = async {
        let network = config.network();
        let resolved = resolve(network, candidate)
            .await
            .map_err(|e| format!("{e:#}"))?;
        let bili = if resolved.platform == Platform::Bilibili {
            let reference =
                links::reference(&resolved.url).ok_or_else(|| "链接没落到稿件页".to_string())?;
            match bilibili::info(network, &reference, &config.cookie, API_TIMEOUT).await {
                Ok(video) => {
                    if !skip_duration
                        && config.max_duration_seconds > 0
                        && video
                            .duration
                            .is_some_and(|d| d > config.max_duration_seconds)
                    {
                        return Err("超过视频时长上限".into());
                    }
                    Some(video)
                }
                Err(error) => {
                    let msg = format!("{error:#}");
                    if !fallback_eligible(&msg) {
                        return Err(msg);
                    }
                    ctx.log(
                        "debug",
                        &format!("B 站稿件信息接口未成：{}", short_message(&msg)),
                    );
                    None
                }
            }
        } else {
            None
        };
        let key = if resolved.platform == Platform::Bilibili {
            bili.as_ref()
                .map(|b| format!("bilibili:{}:{}", b.bvid, b.cid))
                .unwrap_or_else(|| {
                    format!(
                        "bilibili:{}",
                        links::route(&resolved.url)
                            .and_then(|r| r.key)
                            .unwrap_or_else(|| resolved.id.clone())
                    )
                })
        } else {
            format!("{}:{}", resolved.platform.id(), resolved.id)
        };
        if !seen.insert(key.clone()) {
            return Ok(TakeOutcome::Duplicate);
        }
        let lease = if use_lease {
            let target = target.ok_or_else(|| "缺少会话目标".to_string())?;
            let state_path = ctx.data_dir().join("state.json");
            match state::Lease::claim(&state_path, target, requester, &key).await {
                Some(lease) => Some(lease),
                None => return Ok(TakeOutcome::Duplicate),
            }
        } else {
            None
        };
        let _gate = gate_permit().await?;
        let scratch =
            Scratch::in_dir(&ctx.data_dir().join("jobs")).map_err(|e| format!("{e:#}"))?;
        let cap = config.cap();
        let artifact = fetch(
            ctx,
            resolved,
            bili.as_ref(),
            config,
            &scratch.0,
            cap,
            skip_duration,
        )
        .await
        .map_err(|e| format!("{e:#}"))?;
        send(ctx, &ctx.data_dir(), config, &artifact, op_base).await?;
        if let Some(lease) = lease {
            lease.complete().await;
        }
        ctx.log(
            "info",
            &format!(
                "已取片：{key}（{} · {:.1} MiB）",
                artifact.note,
                artifact.size as f64 / 1_048_576.0
            ),
        );
        Ok(TakeOutcome::Delivered)
    };
    match time::timeout(budget, work).await {
        Ok(result) => result,
        Err(_) => Err("取片总预算已用完".into()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_links(
    ctx: &PluginContext,
    config: &Config,
    target: Option<&str>,
    requester: &str,
    links_in: Vec<String>,
    enforce_platforms: bool,
    use_lease: bool,
    skip_duration: bool,
    op_base: &str,
) -> (usize, usize) {
    let candidates = candidates_from_links(links_in, config, enforce_platforms);
    if candidates.is_empty() {
        return (0, 0);
    }
    let limit = config.video_limit();
    let mut remaining = candidates.into_iter();
    let mut seen = HashSet::new();
    let mut attempted = 0usize;
    let mut delivered = 0usize;
    let mut failed = 0usize;
    let mut delay_before_next = false;
    let mut index = 0usize;
    while attempted < limit {
        let Some(candidate) = remaining.next() else {
            break;
        };
        if delay_before_next {
            let wait = task_interval_seconds(config);
            if wait > 0 {
                time::sleep(Duration::from_secs(wait)).await;
            }
        }
        let platform = candidate.route.platform.id();
        let op = format!("{op_base}:{index}");
        index += 1;
        match take_one(
            ctx,
            config,
            target,
            requester,
            candidate,
            &mut seen,
            use_lease,
            skip_duration,
            &op,
            config.budget(),
        )
        .await
        {
            Ok(TakeOutcome::Delivered) => {
                attempted += 1;
                delivered += 1;
                delay_before_next = true;
            }
            Ok(TakeOutcome::Duplicate) => {}
            Err(error) => {
                attempted += 1;
                failed += 1;
                delay_before_next = true;
                ctx.log(
                    "warn",
                    &format!("{platform} 取片失败：{}", short_message(&error)),
                );
            }
        }
    }
    (delivered, failed)
}

async fn reply_hint(ctx: &PluginContext, event: &EventEnvelope, text: &str) {
    let quote = if event.message_id.is_empty() {
        None
    } else {
        Some(event.message_id.as_str())
    };
    let _ = ctx
        .call_timeout(
            "send_message",
            json!({ "text": text, "reply_to": quote }),
            25_000,
        )
        .await;
}

fn job_deadline_ms(config: &Config, count: usize) -> u64 {
    let per = config.budget().as_millis() as u64;
    let total = per
        .saturating_mul(count.max(1) as u64)
        .saturating_add(60_000);
    total.clamp(90_000, 1_800_000)
}

struct VideoParse;

#[async_trait::async_trait]
impl Plugin for VideoParse {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("video_parse manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled {
            return EventResult::default();
        }
        let is_manual = event
            .command
            .as_ref()
            .is_some_and(|c| matches!(c.name.as_str(), "取片" | "视频解析" | "解析视频"));
        if !is_manual {
            if event
                .command
                .as_ref()
                .is_some_and(|c| matches!(c.name.as_str(), "截图" | "webshot"))
            {
                return EventResult::default();
            }
            let links = extract::message_links(&event.text, &event.segments);
            let has_links = !candidates_from_links(links.clone(), &cfg, true).is_empty();
            let forward = forward_descriptor(&event.segments, &event.message_id, &event.channel_id);
            if !has_links && forward.is_none() {
                return EventResult::default();
            }
            let mut payload = json!({ "links": if has_links { json!(links) } else { json!([]) }, "manual": false, "skip_duration": false });
            if !has_links {
                payload["forward"] = forward.unwrap_or(Value::Null);
            }
            match ctx
                .submit_job(
                    "take",
                    payload,
                    json!({
                        "max_attempts": 1,
                        "deadline_ms": job_deadline_ms(&cfg, cfg.video_limit()),
                        "dedupe_key": format!("evt:{}", event.event_id),
                    }),
                )
                .await
            {
                Ok(_) => {}
                Err(error) => ctx.log(
                    "warn",
                    &format!("取片任务入队失败：{}", short_message(&error.to_string())),
                ),
            }
            return EventResult::default();
        }
        let mut links = Vec::new();
        let args = event
            .command
            .as_ref()
            .map(|c| c.args.clone())
            .unwrap_or_default();
        for url in extract::find_video_urls(&args) {
            links.push(url);
        }
        if links.is_empty() {
            for url in extract::find_video_urls(&event.text) {
                links.push(url);
            }
        }
        let mut forward: Option<Value> = None;
        if let Some(reply) = event.reply_to.as_deref().filter(|s| !s.is_empty())
            && let Ok(value) = ctx.message_get(reply, Some(&event.channel_id)).await
        {
            if let Some(text) = value.get("text").and_then(Value::as_str) {
                for url in extract::find_video_urls(text) {
                    links.push(url);
                }
            }
            if let Some(segments) = value.get("segments") {
                for url in extract::message_links("", segments) {
                    links.push(url);
                }
                if forward.is_none() {
                    forward = forward_descriptor(segments, reply, &event.channel_id);
                }
            }
        }
        if forward.is_none() {
            forward = forward_descriptor(&event.segments, &event.message_id, &event.channel_id);
        }
        links.sort();
        links.dedup();
        links.retain(|raw| {
            Url::parse(raw)
                .ok()
                .and_then(|u| links::route(&u))
                .is_some()
        });
        if links.is_empty() && forward.is_none() {
            reply_hint(ctx, &event, "用法：取片 <视频作品链接>\n也可以引用一条包含视频链接的消息；当前链接不在支持的作品页/分享短链范围。").await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let mut payload = json!({ "links": links, "manual": true, "skip_duration": false });
        if payload["links"]
            .as_array()
            .is_none_or(|items| items.is_empty())
        {
            payload["forward"] = forward.unwrap_or(Value::Null);
        } else if let Some(forward) = forward {
            payload["forward"] = forward;
        }
        match ctx
            .submit_job(
                "take",
                payload,
                json!({
                    "max_attempts": 1,
                    "deadline_ms": job_deadline_ms(&cfg, 1),
                    "dedupe_key": format!("evt:{}:manual", event.event_id),
                }),
            )
            .await
        {
            Ok(_) => {}
            Err(error) => ctx.log(
                "warn",
                &format!(
                    "手动取片任务入队失败：{}",
                    short_message(&error.to_string())
                ),
            ),
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }

    async fn on_job(&self, ctx: &PluginContext, job: JobEnvelope) -> Result<Value, ProtoError> {
        if job.kind != "take" {
            return Err(ProtoError::new(
                "bad_params",
                format!("unknown video_parse job kind {}", job.kind),
            ));
        }
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled {
            return Ok(json!({ "ok": true, "delivered": 0, "failed": 0, "disabled": true }));
        }
        let mut links: Vec<String> = job
            .payload
            .get("links")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(forward) = job.payload.get("forward").filter(|v| v.is_object()) {
            let mut forwarded = Vec::new();
            collect_forward_links(ctx, forward.clone(), &mut forwarded).await;
            for url in forwarded {
                if !links.iter().any(|seen| seen == &url) {
                    links.push(url);
                }
            }
        }
        links.sort();
        links.dedup();
        if links.is_empty() {
            return Ok(json!({ "ok": true, "delivered": 0, "failed": 0 }));
        }
        let manual = job
            .payload
            .get("manual")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let skip_duration = job
            .payload
            .get("skip_duration")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let target = match job.group_id.as_deref().filter(|g| !g.is_empty()) {
            Some(group) => format!("g:{group}"),
            None => format!("u:{}", job.user_id),
        };
        let (delivered, failed) = process_links(
            ctx,
            &cfg,
            Some(&target),
            &job.user_id,
            links,
            !manual,
            true,
            skip_duration,
            &job.id,
        )
        .await;
        Ok(json!({ "ok": true, "delivered": delivered, "failed": failed }))
    }

    async fn on_service(
        &self,
        ctx: &PluginContext,
        service: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if service != "video_parse" {
            return Err(ProtoError::new(
                "unsupported",
                format!("unknown service {service}"),
            ));
        }
        match method {
            "claims" => {
                let cfg = Config::from_value(&ctx.config());
                let urls: Vec<String> = params
                    .get("urls")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let claims: Vec<bool> = urls.iter().map(|url| cfg.claims(url)).collect();
                Ok(json!({ "ok": true, "claims": claims }))
            }
            "take" => {
                let cfg = Config::from_value(&ctx.config());
                if !cfg.enabled {
                    return Err(ProtoError::new("video_failed", "视频解析未启用"));
                }
                let url = if let Some(url) = params
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    url.trim().to_string()
                } else if let Some(bvid) = params
                    .get("bvid")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    format!("https://www.bilibili.com/video/{}", bvid.trim())
                } else {
                    return Err(ProtoError::new("bad_params", "url or bvid required"));
                };
                let parsed = Url::parse(&url)
                    .map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
                let route = links::route(&parsed)
                    .ok_or_else(|| ProtoError::new("bad_params", "unsupported video url"))?;
                let mut url = parsed;
                url.set_fragment(None);
                let candidate = Candidate { route, url };
                let skip_duration = params
                    .get("skip_duration_limit")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let requester = params.get("user_id").and_then(Value::as_str).unwrap_or("");
                let op_base = format!("svc-{}", SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed));
                let budget = cfg.budget().min(Duration::from_secs(150));
                let mut seen = HashSet::new();
                match take_one(
                    ctx,
                    &cfg,
                    None,
                    requester,
                    candidate,
                    &mut seen,
                    false,
                    skip_duration,
                    &op_base,
                    budget,
                )
                .await
                {
                    Ok(TakeOutcome::Delivered) => Ok(json!({ "ok": true, "delivered": true })),
                    Ok(TakeOutcome::Duplicate) => {
                        Ok(json!({ "ok": true, "delivered": false, "duplicate": true }))
                    }
                    Err(error) => Err(ProtoError::new("video_failed", error)),
                }
            }
            other => Err(ProtoError::new(
                "unsupported",
                format!("video_parse.{other} not supported"),
            )),
        }
    }
}

fn main() {
    acumen_sdk::run(VideoParse);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_limits_and_intervals() {
        let cfg = Config::from_value(&json!({
            "max_size_mb": 9999,
            "max_duration_seconds": 999999,
            "interval_min_seconds": 2,
            "interval_max_seconds": 9000,
            "max_videos_per_message": 99,
            "platforms": ["YT", "bilibili"],
            "allow_fake_ip_dns": true,
        }));
        assert_eq!(cfg.max_size_mb, 2048);
        assert_eq!(cfg.cap(), HOST_FILE_CAP);
        assert_eq!(cfg.max_duration_seconds, 86400);
        assert_eq!(cfg.video_limit(), MAX_LINKS);
        assert_eq!(cfg.interval_max_seconds, 600);
        assert!(cfg.allow_fake_ip_dns);
        assert!(Platform::from_config("YT").is_some());
        for _ in 0..32 {
            let wait = task_interval_seconds(&cfg);
            assert!((2..=600).contains(&wait));
        }
    }

    #[test]
    fn default_enables_every_supported_platform() {
        let cfg = Config::from_value(&json!({}));
        assert_eq!(cfg.platforms.len(), Platform::IDS.len());
        assert!(
            cfg.platforms
                .iter()
                .all(|id| Platform::from_config(id).is_some())
        );
        for raw in [
            "https://www.bilibili.com/video/BV1GJ411x7h7",
            "https://v.douyin.com/abc/",
            "https://v.kuaishou.com/xyz",
            "https://www.xiaohongshu.com/explore/123456",
            "https://weibo.com/tv/show/1034:123456",
            "https://www.ixigua.com/123456/",
            "https://m.toutiao.com/is/PoD5aqbVYMc/",
            "https://www.acfun.cn/v/ac123456",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://www.tiktok.com/@u/video/123456",
            "https://www.instagram.com/reel/abc123/",
            "https://x.com/u/status/123456",
            "https://www.facebook.com/watch/?v=123456",
            "https://vimeo.com/123456",
            "https://www.dailymotion.com/video/x123",
            "https://www.reddit.com/r/a/comments/abc/title/",
            "https://bsky.app/profile/a.bsky.social/post/abc",
            "https://www.twitch.tv/videos/123",
            "https://www.nicovideo.jp/watch/sm123",
            "https://streamable.com/abc",
            "https://www.loom.com/share/0123456789abcdef0123456789abcdef",
            "https://www.snapchat.com/spotlight/abc",
        ] {
            assert!(cfg.claims(raw), "default config should claim {raw}");
        }
        let mut custom = cfg.clone();
        custom.platforms = vec!["bilibili".into()];
        assert!(custom.claims("https://www.bilibili.com/video/BV1GJ411x7h7"));
        assert!(!custom.claims("https://youtu.be/dQw4w9WgXcQ"));
    }

    #[test]
    fn production_config_claims_bilibili() {
        let cfg = Config::from_value(&json!({
            "enabled": true,
            "max_size_mb": 80,
            "platforms": ["bilibili", "douyin", "youtube"],
            "allow_fake_ip_dns": true,
        }));
        assert_eq!(cfg.max_size_mb, 80);
        assert_eq!(cfg.cap(), HOST_FILE_CAP);
        assert!(cfg.claims("https://www.bilibili.com/video/BV1GJ411x7h7"));
        assert!(cfg.claims("https://b23.tv/6VRU27s"));
        assert!(cfg.claims("https://v.douyin.com/abc/"));
        assert!(!cfg.claims("https://example.org/"));
        let mut tt = cfg.clone();
        tt.platforms.push("toutiao".into());
        assert!(tt.claims("https://m.toutiao.com/is/PoD5aqbVYMc/"));
        assert!(tt.claims("https://www.toutiao.com/video/7697204038022136364/"));
        assert!(!tt.claims("https://www.toutiao.com/article/7671187880156578306/"));
        let mut off = cfg.clone();
        off.enabled = false;
        assert!(!off.claims("https://www.bilibili.com/video/BV1GJ411x7h7"));
    }

    #[test]
    fn default_config_adapts_to_fake_ip_vpn_dns() {
        let cfg = Config::from_value(&json!({}));
        assert!(cfg.allow_fake_ip_dns);
        let manifest: Value =
            serde_json::from_str(include_str!("../manifest.json")).expect("manifest");
        assert_eq!(manifest["config_version"], 3);
        let field = manifest["config"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["key"] == "allow_fake_ip_dns")
            .expect("allow_fake_ip_dns field");
        assert_eq!(field["default"], true);
    }

    #[test]
    fn qq_miniapp_and_share_cards_still_yield_bilibili_candidates() {
        let miniapp = r#"{"prompt":"[QQ小程序]基米这个铠甲合体","app":"com.tencent.miniapp_01","meta":{"detail_1":{"preview":"https:\/\/pic.ugcimg.cn\/a.jpg","title":"哔哩哔哩","url":"m.q.qq.com\/a\/s\/f4c0170f2a68032181fb85589d2e2fee","qqdocurl":"https:\/\/b23.tv\/4oe9ywK"}}}"#;
        let news = r#"{"app":"com.tencent.tuwen.lua","meta":{"news":{"preview":"https://pic.ugcimg.cn/a.jpg","jumpUrl":"https://b23.tv/E4YUnqh","tag":"外部分享"}}}"#;
        let cfg = Config::from_value(&json!({}));
        for payload in [miniapp, news] {
            let segments = json!([{"type": "json", "data": {"data": payload}}]);
            let links = extract::message_links("", &segments);
            let candidates = candidates_from_links(links, &cfg, true);
            assert_eq!(candidates.len(), 1, "payload={payload}");
            assert_eq!(candidates[0].route.platform, Platform::Bilibili);
        }
    }

    #[tokio::test]
    #[ignore = "live network smoke: ACUMEN_LIVE_TEST=1 cargo test -p acumen-video-parse live_b23_share_link -- --ignored --nocapture"]
    async fn live_b23_share_link_resolves_and_fetches_mp4() {
        if std::env::var("ACUMEN_LIVE_TEST").ok().as_deref() != Some("1") {
            eprintln!("skipped: set ACUMEN_LIVE_TEST=1");
            return;
        }
        let raw = std::env::var("ACUMEN_LIVE_BILI_LINK")
            .unwrap_or_else(|_| "https://b23.tv/5auXAAj".into());
        let network = egress::Network(true);
        let parsed = Url::parse(&raw).expect("valid live link");
        let route = links::route(&parsed).expect("live link route");
        let candidate = Candidate { route, url: parsed };
        let resolved = resolve(network, candidate)
            .await
            .expect("resolve short link");
        assert_eq!(resolved.platform, Platform::Bilibili);
        let reference = links::reference(&resolved.url).expect("short link lands on a video page");
        let video = bilibili::info(network, &reference, "", API_TIMEOUT)
            .await
            .expect("bilibili info");
        let variants = bilibili::plan(network, &video, 64, HOST_FILE_CAP, "", API_TIMEOUT)
            .await
            .expect("bilibili playurl");
        assert!(!variants.is_empty());
        assert!(!video.title.trim().is_empty());
        if std::env::var("ACUMEN_LIVE_DOWNLOAD").ok().as_deref() == Some("1") {
            let dir = std::env::temp_dir().join(format!(
                "acumen-video-live-{}-{}",
                std::process::id(),
                SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let source = Source {
                title: video.title.clone(),
                duration: video.duration,
                ua: bilibili::UA,
                referer: Some(bilibili::REFERER),
                variants,
            };
            let artifact = download_source(network, &source, &dir, HOST_FILE_CAP, &resolved.id)
                .await
                .expect("download mp4");
            assert!(artifact.size > 0 && artifact.size <= HOST_FILE_CAP);
            assert!(has_mp4_header(&artifact.path).await.expect("mp4 header"));
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("live ok: {} ({} bytes)", video.title, artifact.size);
        }
    }

    #[tokio::test]
    #[ignore = "live network smoke: ACUMEN_LIVE_TEST=1 cargo test -p acumen-video-parse live_douyin_share_link_resolves_and_fetches_mp4 -- --ignored --nocapture"]
    async fn live_douyin_share_link_resolves_and_fetches_mp4() {
        if std::env::var("ACUMEN_LIVE_TEST").ok().as_deref() != Some("1") {
            eprintln!("skipped: set ACUMEN_LIVE_TEST=1");
            return;
        }
        let raw = std::env::var("ACUMEN_LIVE_DOUYIN_LINK")
            .unwrap_or_else(|_| "https://www.douyin.com/video/7464115130314394940".into());
        let network = egress::Network(true);
        let parsed = Url::parse(&raw).expect("valid live link");
        let route = links::route(&parsed).expect("live link route");
        let candidate = Candidate { route, url: parsed };
        let Resolved { platform, id, url, page } =
            resolve(network, candidate).await.expect("resolve douyin link");
        assert_eq!(platform, Platform::Douyin);
        let source = douyin::parse(network, &url, page, 64)
            .await
            .expect("douyin share page");
        assert!(!source.variants.is_empty());
        assert!(!source.title.trim().is_empty());
        let VariantBody::Direct { mirrors } = &source.variants[0].body else {
            panic!("douyin should be direct");
        };
        assert!(
            mirrors.iter().flatten().all(|u| !u.contains("playwm")),
            "watermark url leaked: {mirrors:?}"
        );
        eprintln!(
            "douyin ok: {} ({}s, {} mirrors, first={})",
            source.title,
            source.duration.unwrap_or(0),
            mirrors.len(),
            mirrors[0][0]
        );
        if std::env::var("ACUMEN_LIVE_DOWNLOAD").ok().as_deref() == Some("1") {
            let dir = std::env::temp_dir().join(format!(
                "acumen-douyin-live-{}-{}",
                std::process::id(),
                SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).expect("temp dir");
            let artifact = download_source(network, &source, &dir, HOST_FILE_CAP, &id)
                .await
                .expect("download douyin mp4");
            assert!(artifact.size > 0 && artifact.size <= HOST_FILE_CAP);
            assert!(has_mp4_header(&artifact.path).await.expect("mp4 header"));
            eprintln!("douyin download ok: {} bytes", artifact.size);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn short_cache_ignores_tracking_params_and_is_platform_scoped() {
        let a = Url::parse("https://b23.tv/6VRU27s?share_source=qq&ts=1").unwrap();
        let b = Url::parse("https://b23.tv/6VRU27s?share_source=wx&ts=2").unwrap();
        assert_eq!(short_cache_key(&a), short_cache_key(&b));
        assert_eq!(short_cache_key(&a), "https://b23.tv/6VRU27s");
        let c = Url::parse("https://v.douyin.com/abc/?x=1").unwrap();
        let d = Url::parse("https://v.douyin.com/abc/?x=2").unwrap();
        assert_ne!(short_cache_key(&c), short_cache_key(&d));
    }

    #[test]
    fn byte_budget_is_shared_and_releases_failed_attempts() {
        let budget = ByteBudget::new(10);
        budget.reserve(6).unwrap();
        budget.reserve(4).unwrap();
        assert!(budget.reserve(1).is_err());
        budget.release(4);
        budget.reserve(4).unwrap();
        assert!(budget.reserve(1).is_err());
        budget.release(0);
    }

    #[test]
    fn candidates_filter_by_platform_and_keep_aliases() {
        let config = Config {
            platforms: vec!["bilibili".into()],
            max_videos_per_message: 2,
            ..Config::default()
        };
        let links = [
            "https://b23.tv/BV1GJ411x7h7",
            "https://www.bilibili.com/video/BV1GJ411x7h7/",
            "https://b23.tv/ep323085",
            "https://www.bilibili.com/bangumi/play/ep323085",
        ];
        let candidates = candidates_from_links(links.map(str::to_owned), &config, true);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].route.key.as_deref(), Some("BV1GJ411x7h7.1"));
        assert_eq!(candidates[1].route.key.as_deref(), Some("ep323085"));
        let yt = candidates_from_links(["https://youtu.be/dQw4w9WgXcQ".to_string()], &config, true);
        assert!(yt.is_empty());
        let manual =
            candidates_from_links(["https://youtu.be/dQw4w9WgXcQ".to_string()], &config, false);
        assert_eq!(manual.len(), 1);
    }
}
