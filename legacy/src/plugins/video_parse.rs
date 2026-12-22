//! 正文或 QQ 分享卡里的公开视频：直接发送成品，不在群里报进度或失败。
//! 平台各管取流，其余（准入、排队、去重、体积上限、发送）共用一条链路。

pub(crate) mod bilibili;
mod douyin;
mod egress;
mod kuaishou;
mod state;
mod ytdlp;

use crate::adapters::satori::{LockedWriter, send_msg};
use crate::command::message_links;
use crate::event::Context;
pub(crate) use crate::links::video::Platform;
use crate::links::video::{self, Route};
use crate::message::{Message, SendMode};
use crate::plugins::{PluginConfig, PluginError, get_config_or_default, get_data_dir};
use crate::storage::media_file_name;
use anyhow::{Result, anyhow, bail};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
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

const LOG_TARGET: &str = "Plugin/VideoParse";
const API_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_INTERVAL_SECONDS: u64 = 600;
const MAX_LINKS: usize = 10;
/// 同一条消息里可能混着同作品的多条短链/长链；原始候选先留够余量，
/// 归一成作品键后再按 `max_videos_per_message` 计数，免得别名把后面的新作品挤掉。
const MAX_RAW_CANDIDATES: usize = MAX_LINKS * 4;
static QUEUE: Semaphore = Semaphore::const_new(12);
/// 点歌的「导出音频」也走这道闸，别和视频取片挤在一起。
pub(crate) static TAKE_GATE: Semaphore = Semaphore::const_new(2);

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
            allow_fake_ip_dns: false,
            cookie: String::new(),
            platforms: vec!["bilibili".into()],
        }
    }
}

impl PluginConfig for Config {
    const NAME: &'static str = "video_parse";

    fn check(&self) -> Result<(), String> {
        if self.interval_max_seconds > MAX_INTERVAL_SECONDS {
            return Err(format!(
                "interval_max_seconds 最多 {MAX_INTERVAL_SECONDS} 秒"
            ));
        }
        if self.interval_min_seconds > self.interval_max_seconds {
            return Err("interval_min_seconds 不能大于 interval_max_seconds".into());
        }
        if self.max_videos_per_message > MAX_LINKS {
            return Err(format!("max_videos_per_message 最多 {MAX_LINKS} 条"));
        }
        for platform in &self.platforms {
            if Platform::from_config(platform).is_none() {
                return Err(format!("不支持的视频平台：{platform}"));
            }
        }
        Ok(())
    }
}

impl Config {
    pub(super) fn claims(&self, raw: &str) -> bool {
        self.enabled
            && Url::parse(raw)
                .ok()
                .and_then(|url| video::route(&url))
                .is_some_and(|route| {
                    self.platforms
                        .iter()
                        .any(|id| Platform::from_config(id) == Some(route.platform))
                })
    }

    fn network(&self) -> egress::Network {
        egress::Network(self.allow_fake_ip_dns)
    }

    fn cap(&self, writer: &LockedWriter) -> u64 {
        writer.fit_upload_cap(self.max_size_mb.clamp(1, 2048) * 1_048_576)
    }

    fn budget(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds.clamp(30, 1800))
    }
}

struct Candidate {
    route: Route,
    url: Url,
}

fn candidates_from_links(
    links: impl IntoIterator<Item = String>,
    config: &Config,
) -> Vec<Candidate> {
    let enabled = config
        .platforms
        .iter()
        .filter_map(|id| Platform::from_config(id))
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    links
        .into_iter()
        .filter_map(|raw| {
            let mut url = Url::parse(&raw).ok()?;
            let route = video::route(&url)?;
            if !enabled.contains(&route.platform) {
                return None;
            }
            url.set_fragment(None);
            if !seen.insert((
                route.platform,
                route.key.as_deref().unwrap_or(url.as_str()).to_owned(),
            )) {
                return None;
            }
            Some(Candidate { route, url })
        })
        .take(MAX_RAW_CANDIDATES)
        .collect()
}

fn video_limit(config: &Config) -> usize {
    if config.max_videos_per_message == 0 {
        MAX_LINKS
    } else {
        config.max_videos_per_message.min(MAX_LINKS)
    }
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

static SHORT_CACHE: LazyLock<Mutex<HashMap<String, CachedLanding>>> =
    LazyLock::new(Mutex::default);

/// B 站短链同一 token 的每次分享都带不同追踪参数，缓存键只留域名与路径。
fn short_cache_key(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    if crate::links::is_short_host(host) {
        format!("https://{}{}", host.to_ascii_lowercase(), url.path())
    } else {
        url.as_str().to_owned()
    }
}

fn cached_landing(url: &Url) -> Option<Url> {
    let cache = SHORT_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = cache.get(&short_cache_key(url))?;
    (entry.at.elapsed() < SHORT_CACHE_TTL).then(|| entry.url.clone())
}

fn remember_landing(input: &Url, landing: &Url) {
    let key = short_cache_key(input);
    let mut cache = SHORT_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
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

async fn resolve(network: egress::Network, candidate: Candidate) -> Result<Resolved> {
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
            _ => bilibili::UA,
        };
        let original = url.clone();
        let cached = cached_landing(&original);
        let was_cached = cached.is_some();
        let (landing, warmed) = if let Some(landing) = cached {
            (landing, None)
        } else {
            match platform {
                // 这两个平台的原生解析会复用落地页 HTML，保留响应对象。
                Platform::Douyin | Platform::Kuaishou => {
                    let response = egress::page(network, &original, ua, API_TIMEOUT).await?;
                    let landing = response.url().clone();
                    (landing, Some(response))
                }
                // B 站主站页偶尔对匿名请求回 403/412，但重定向地址已经给出作品号；
                // 其它平台交给 yt-dlp 时同样只需要最终地址。
                _ => (
                    egress::landing_url(network, &original, ua, API_TIMEOUT).await?,
                    None,
                ),
            }
        };
        let id = video::route(&landing)
            .filter(|r| r.platform == platform)
            .and_then(|r| r.key)
            .ok_or_else(|| anyhow!("分享短链没有落到同平台的作品页"))?;
        if !was_cached {
            remember_landing(&original, &landing);
        }
        url = landing;
        (id, warmed)
    };
    normalize(platform, &id, &mut url)?;
    Ok(Resolved {
        platform,
        id,
        url,
        page,
    })
}

fn normalize(platform: Platform, id: &str, url: &mut Url) -> Result<()> {
    let _ = url.set_scheme("https");
    url.set_fragment(None);
    let (host, path) = match platform {
        // B 站作品页：短路地址与播放器页都收回标准地址；BV/av 的分 P 写回 `?p=`。
        Platform::Bilibili => {
            let (video, page) = match id.rsplit_once('.') {
                Some((video, page)) if page.bytes().all(|b| b.is_ascii_digit()) => {
                    (video, page.parse::<u32>().unwrap_or(1))
                }
                _ => (id, 1),
            };
            url.set_query(None);
            if let Some(ep) = video.strip_prefix("ep").filter(|rest| rest.bytes().all(|b| b.is_ascii_digit())) {
                ("www.bilibili.com", format!("/bangumi/play/ep{ep}"))
            } else if let Some(season) = video
                .strip_prefix("ss")
                .filter(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
            {
                ("www.bilibili.com", format!("/bangumi/play/ss{season}"))
            } else {
                if page > 1 {
                    url.query_pairs_mut().append_pair("p", &page.to_string());
                }
                ("www.bilibili.com", format!("/video/{video}"))
            }
        }
        // Shorts、分享、内嵌链接统一到单视频地址，不带列表或播放时间参数。
        Platform::Youtube => {
            url.set_query(None);
            url.query_pairs_mut().append_pair("v", id);
            ("www.youtube.com", "/watch".to_owned())
        }
        // 小红书的 xsec_token 等分享参数需原样保留。
        Platform::Xiaohongshu => ("www.xiaohongshu.com", format!("/explore/{id}")),
        Platform::Weibo if id.contains(':') => ("weibo.com", format!("/tv/show/{id}")),
        Platform::Weibo => ("m.weibo.cn", format!("/detail/{id}")),
        Platform::Xigua => ("www.ixigua.com", format!("/{id}/")),
        Platform::Acfun => ("www.acfun.cn", format!("/v/{id}")),
        Platform::Tiktok if !url.path().starts_with("/@") => {
            ("www.tiktok.com", format!("/embed/{id}"))
        }
        Platform::Facebook if !url.path().trim_start_matches('/').starts_with("reel/") => {
            url.query_pairs_mut().clear().append_pair("v", id);
            ("www.facebook.com", "/watch/".to_owned())
        }
        Platform::Dailymotion => ("www.dailymotion.com", format!("/video/{id}")),
        Platform::Snapchat => ("www.snapchat.com", format!("/spotlight/{id}")),
        _ => return Ok(()),
    };
    url.set_host(Some(host))?;
    url.set_path(&path);
    Ok(())
}

pub fn handle(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        let Some(msg) = ctx.as_message() else {
            return Ok(Some(ctx));
        };
        let config: Config = get_config_or_default(&ctx);
        if !config.enabled || (msg.user_id() == ctx.bot.self_id() && !msg.is_manual_self()) {
            return Ok(Some(ctx));
        }
        if crate::plugins::enabled_here(&ctx, "webshot") && super::webshot::is_manual_request(&ctx)
        {
            return Ok(Some(ctx));
        }
        let candidates = candidates_from_links(message_links(&ctx), &config);
        if candidates.is_empty() {
            return Ok(Some(ctx));
        }
        let request = Request {
            ctx: &ctx,
            writer: &writer,
            config: &config,
            group: msg.group_id(),
            user: msg.user_id(),
        };
        let limit = video_limit(&config);
        let mut remaining = candidates.into_iter();
        let mut seen = HashSet::new();
        let mut attempted = 0usize;
        let mut delay_before_next = false;
        while attempted < limit {
            let Some(candidate) = remaining.next() else {
                break;
            };
            if delay_before_next {
                let wait = task_interval_seconds(&config);
                if wait > 0 {
                    time::sleep(Duration::from_secs(wait)).await;
                }
            }
            let platform = candidate.route.platform.id();
            match take(&request, candidate, &mut seen).await {
                Ok(TakeOutcome::Delivered) => {
                    attempted += 1;
                    delay_before_next = true;
                }
                Ok(TakeOutcome::Duplicate) => {}
                Err(error) => {
                    attempted += 1;
                    delay_before_next = true;
                    warn!(target: LOG_TARGET, "{platform} 取片失败：{error:#}");
                }
            }
        }
        // 截图自己跳过视频链接；同一条消息的非视频链接仍可截图。
        Ok(Some(ctx))
    })
}

fn task_interval_seconds(config: &Config) -> u64 {
    let a = config.interval_min_seconds.min(MAX_INTERVAL_SECONDS);
    let b = config.interval_max_seconds.min(MAX_INTERVAL_SECONDS);
    rand::random_range(a.min(b)..=a.max(b))
}

struct Request<'a> {
    ctx: &'a Context,
    writer: &'a LockedWriter,
    config: &'a Config,
    group: Option<&'a str>,
    user: &'a str,
}

fn queue_permit() -> Result<SemaphorePermit<'static>> {
    QUEUE.try_acquire().map_err(|_| anyhow!("取片队列已满"))
}

async fn gate_permit() -> Result<SemaphorePermit<'static>> {
    time::timeout(Duration::from_secs(30), TAKE_GATE.acquire())
        .await
        .map_err(|_| anyhow!("排队时间过长"))?
        .map_err(Into::into)
}

enum TakeOutcome {
    Delivered,
    Duplicate,
}

async fn take(
    request: &Request<'_>,
    candidate: Candidate,
    seen: &mut HashSet<String>,
) -> Result<TakeOutcome> {
    let _queued = queue_permit()?;
    time::timeout(request.config.budget(), async {
        let config = request.config;
        let resolved = resolve(config.network(), candidate).await?;
        // B 站先拿统一 BV + CID，确保 AV/BV 别名去重且各分 P 互不冲突。
        let bili = if resolved.platform == Platform::Bilibili {
            let reference =
                bilibili::reference(&resolved.url).ok_or_else(|| anyhow!("链接没落到稿件页"))?;
            Some(bilibili::info(config.network(), &reference, &config.cookie, API_TIMEOUT).await?)
        } else {
            None
        };
        let key = bili
            .as_ref()
            .map(|b| format!("bilibili:{}:{}", b.bvid, b.cid))
            .unwrap_or_else(|| format!("{}:{}", resolved.platform.id(), resolved.id));
        if !seen.insert(key.clone()) {
            debug!(target: LOG_TARGET, "跳过本条消息内重复作品：{key}");
            return Ok(TakeOutcome::Duplicate);
        }
        let target = request.group.map_or_else(
            || format!("u:{}", request.user),
            |group| format!("g:{group}"),
        );
        let Some(lease) = state::Lease::claim(&target, request.user, &key).await else {
            debug!(target: LOG_TARGET, "跳过本会话内已解析或正在解析的同一作品：{key}");
            return Ok(TakeOutcome::Duplicate);
        };
        let _gate = gate_permit().await?;
        let scratch = Scratch::create().await?;
        let cap = config.cap(request.writer);
        let artifact = fetch(resolved, bili.as_ref(), config, &scratch.0, cap).await?;
        send(request, &artifact, &key).await?;
        lease.complete().await;
        Ok(TakeOutcome::Delivered)
    })
    .await
    .map_err(|_| anyhow!("取片总预算已用完"))?
}

pub(crate) async fn take_by_bvid(
    ctx: &Context,
    writer: &LockedWriter,
    config: &Config,
    bvid: &str,
    group_id: Option<&str>,
    user_id: &str,
) -> Result<()> {
    let _queued = queue_permit()?;
    let _gate = gate_permit().await?;
    time::timeout(config.budget(), async {
        let reference = bilibili::VideoRef {
            bvid: Some(bvid.to_owned()),
            aid: None,
            page: 1,
            ep: None,
            season: None,
        };
        let video =
            bilibili::info(config.network(), &reference, &config.cookie, API_TIMEOUT).await?;
        let scratch = Scratch::create().await?;
        let cap = config.cap(writer);
        // 点歌本身已经有独立的选曲时长限制，不再用自动解析的限制筛一次。
        let source = bili_source(&video, config, cap).await?;
        let artifact = download_source(config.network(), &source, &scratch.0, cap, bvid).await?;
        send(
            &Request {
                ctx,
                writer,
                config,
                group: group_id,
                user: user_id,
            },
            &artifact,
            bvid,
        )
        .await
    })
    .await
    .map_err(|_| anyhow!("取片总预算已用完"))?
}

pub(super) struct Variant {
    pub(super) note: String,
    pub(super) body: VariantBody,
}

pub(super) enum VariantBody {
    /// 外层是可替换的 CDN，内层才是按顺序下载的 `durl` 分片。
    Direct { mirrors: Vec<Vec<String>> },
    /// DASH 的视频轨与音频轨分开下载，再由 FFmpeg 无转码合流。
    Dash { video: Vec<String>, audio: Vec<String> },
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

fn check_duration(duration: Option<u64>, limit: u64) -> Result<()> {
    if limit > 0 && duration.is_some_and(|d| d > limit) {
        bail!("超过视频时长上限（{limit} 秒）");
    }
    Ok(())
}

async fn bili_source(video: &bilibili::Video, config: &Config, cap: u64) -> Result<Source> {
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

async fn fetch(
    resolved: Resolved,
    bili: Option<&bilibili::Video>,
    config: &Config,
    dir: &Path,
    cap: u64,
) -> Result<Artifact> {
    let Resolved {
        platform,
        id,
        mut url,
        page,
    } = resolved;
    if cap == 0 {
        bail!("实现端不允许上传视频");
    }
    let limit = config.max_duration_seconds;
    let network = config.network();
    let native = match platform {
        Platform::Bilibili => {
            let video = bili.ok_or_else(|| anyhow!("缺少 B 站稿件信息"))?;
            check_duration(video.duration, limit)?;
            Some(bili_source(video, config, cap).await)
        }
        Platform::Douyin => Some(douyin::parse(network, &url, page).await),
        Platform::Kuaishou => Some(kuaishou::parse(network, &url, page).await),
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
            Err(error) if platform == Platform::Douyin => {
                debug!(target: LOG_TARGET, "抖音原生取片失败，尝试 yt-dlp：{error}");
                url = Url::parse(&format!("https://www.douyin.com/video/{id}"))?;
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
    async fn create() -> Result<Self> {
        let dir = get_data_dir("video_parse")
            .await
            .map_err(|err| anyhow!("{err}"))?;
        Self::in_dir(&dir)
    }

    fn in_dir(dir: &Path) -> Result<Self> {
        let path = dir.join(format!("job-{:032x}", rand::random::<u128>()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn page_state(html: &str, marker: &str) -> Option<serde_json::Value> {
    let (_, rest) = html.split_once(marker)?;
    let json = rest.trim_start().strip_prefix('=')?.trim_start();
    serde_json::Deserializer::from_str(json)
        .into_iter()
        .next()?
        .ok()
}

async fn download_source(
    network: egress::Network,
    source: &Source,
    dir: &Path,
    cap: u64,
    id: &str,
) -> Result<Artifact> {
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
            Err(error) => {
                debug!(target: LOG_TARGET, "画质 {} 下载失败，尝试下一档：{error:#}", variant.note);
                failure = error;
            }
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
) -> Result<u64> {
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
) -> Result<reqwest::Response> {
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
) -> Result<u64> {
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

    fn reserve(&self, bytes: u64) -> Result<()> {
        let mut used = self.used.load(Ordering::Relaxed);
        loop {
            let next = used
                .checked_add(bytes)
                .filter(|next| *next <= self.cap)
                .ok_or_else(|| anyhow!("视频超过大小上限"))?;
            match self.used.compare_exchange_weak(
                used,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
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
) -> Result<u64> {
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
) -> Result<(PathBuf, u64)> {
    let video_path = dir.join("video.m4s");
    let audio_path = dir.join("audio.m4s");
    let budget = ByteBudget::new(cap);
    let has_audio = !audio.is_empty();
    // 音视频轨互不依赖，并行下载能把 1080P DASH 的等待时间压到较慢那一条。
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
) -> Result<()> {
    let mut command = Command::new("ffmpeg");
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
        .map_err(|_| anyhow!("FFmpeg 合流超时"))??;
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

async fn has_mp4_header(path: &Path) -> Result<bool> {
    let mut head = [0; 12];
    let mut file = tokio::fs::File::open(path).await?;
    Ok(file.read_exact(&mut head).await.is_ok() && &head[4..8] == b"ftyp")
}

async fn send(request: &Request<'_>, artifact: &Artifact, key: &str) -> Result<()> {
    let Request {
        ctx,
        writer,
        config,
        group,
        user,
    } = *request;
    let name = format!("{}.mp4", media_file_name(&artifact.title));
    let bytes = tokio::fs::read(&artifact.path).await?;
    let uploaded = writer
        .upload(ctx, bytes, &name, "video/mp4")
        .await
        .map_err(|err| anyhow!("{err}"))?;
    let resource = uploaded
        .get("file")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| anyhow!("上传没有返回资源"))?;

    // QQ 顺媒体消息不能和引用或正文混发。both 先发气泡；任一路成功即送到。
    let mode = SendMode::parse(&config.send);
    let mut sent = false;
    let mut failure = None;
    if matches!(mode, SendMode::Bubble | SendMode::Both) {
        match send_msg(
            ctx,
            writer.clone(),
            group,
            Some(user),
            Message::new().video(resource),
        )
        .await
        {
            Ok(()) => sent = true,
            Err(err) => {
                warn!(target: LOG_TARGET, "视频气泡没发出去：{err}");
                failure = Some(anyhow!("{err}"));
            }
        }
    }
    if matches!(mode, SendMode::File | SendMode::Both) {
        match send_msg(
            ctx,
            writer.clone(),
            group,
            Some(user),
            Message::new().file(resource, Some(name)),
        )
        .await
        {
            Ok(()) => sent = true,
            Err(err) => {
                warn!(target: LOG_TARGET, "视频文件没发出去：{err}");
                failure = Some(anyhow!("{err}"));
            }
        }
    }
    if !sent {
        return Err(failure.unwrap_or_else(|| anyhow!("成品没有发出去")));
    }
    info!(target: LOG_TARGET, "已取片：{key}（{} · {:.1} MiB）", artifact.note, artifact.size as f64 / 1_048_576.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_enabled_unique_works_become_candidates_and_limit_counts_works() {
        let links = [
            "https://example.org/",
            "https://v.douyin.com/abc/",
            "https://youtu.be/dQw4w9WgXcQ?t=1",
            "https://m.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://x.com/abc/status/123",
            "https://b23.tv/123",
        ];
        let config = Config {
            platforms: vec!["YT".into(), "x".into()],
            max_videos_per_message: 2,
            ..Config::default()
        };
        let candidates = candidates_from_links(links.map(str::to_owned), &config);
        assert_eq!(
            candidates
                .iter()
                .map(|c| c.route.platform)
                .collect::<Vec<_>>(),
            [Platform::Youtube, Platform::Twitter]
        );
        assert_eq!(video_limit(&config), 2);
        // 候选保留全部去重后的原始链接，别名在归一成作品键后才占额度。
        let more = [
            "https://youtu.be/dQw4w9WgXcQ",
            "https://youtu.be/abcdefghijk",
            "https://x.com/abc/status/123",
        ];
        let config_one = Config {
            max_videos_per_message: 1,
            ..config.clone()
        };
        assert_eq!(
            candidates_from_links(more.map(str::to_owned), &config_one).len(),
            3
        );
        assert_eq!(video_limit(&config_one), 1);
        assert_eq!(
            video_limit(&Config {
                max_videos_per_message: 0,
                ..Config::default()
            }),
            MAX_LINKS
        );
    }

    #[test]
    fn bilibili_short_cache_ignores_share_tracking_query() {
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
    fn bilibili_short_tokens_normalise_to_canonical_pages() {
        let mut url = Url::parse("https://b23.tv/BV1GJ411x7h7?p=2").unwrap();
        normalize(Platform::Bilibili, "BV1GJ411x7h7.2", &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://www.bilibili.com/video/BV1GJ411x7h7?p=2"
        );
        let mut url = Url::parse("https://b23.tv/ep323085").unwrap();
        normalize(Platform::Bilibili, "ep323085", &mut url).unwrap();
        assert_eq!(
            url.as_str(),
            "https://www.bilibili.com/bangumi/play/ep323085"
        );
    }

    #[test]
    fn short_and_long_bilibili_links_deduplicate_in_one_message() {
        let config = Config {
            platforms: vec!["bilibili".into()],
            ..Config::default()
        };
        let links = [
            "https://b23.tv/BV1GJ411x7h7",
            "https://www.bilibili.com/video/BV1GJ411x7h7/",
            "https://b23.tv/ep323085",
            "https://www.bilibili.com/bangumi/play/ep323085",
        ];
        let candidates = candidates_from_links(links.map(str::to_owned), &config);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].route.key.as_deref(), Some("BV1GJ411x7h7.1"));
        assert_eq!(candidates[1].route.key.as_deref(), Some("ep323085"));
    }

    #[test]
    fn config_rejects_bad_platforms_and_keeps_interval_bounded() {
        let mut config = Config {
            interval_min_seconds: 2,
            interval_max_seconds: 5,
            ..Config::default()
        };
        assert!(config.check().is_ok());
        for _ in 0..32 {
            assert!((2..=5).contains(&task_interval_seconds(&config)));
        }
        config.interval_min_seconds = 6;
        assert!(config.check().is_err());
        config.interval_min_seconds = 1;
        config.platforms.push("example".into());
        assert!(config.check().is_err());
    }

    // 可选的真机冒烟：下载并校验，不需要 QQ 登录，不会往群里发送。
    #[tokio::test]
    #[ignore = "访问真实视频站；设置 ACUMEN_VIDEO_TEST_URL"]
    async fn public_video_smoke() -> Result<()> {
        let url = Url::parse(&std::env::var("ACUMEN_VIDEO_TEST_URL")?)?;
        let route = video::route(&url).ok_or_else(|| anyhow!("URL 未准入"))?;
        let mut config = Config {
            allow_fake_ip_dns: std::env::var_os("ACUMEN_VIDEO_TEST_FAKE_IP").is_some(),
            ..Config::default()
        };
        if let Ok(quality) = std::env::var("ACUMEN_VIDEO_TEST_QUALITY") {
            config.prefer_quality = quality.parse()?;
        }
        if let Ok(cookie) = std::env::var("ACUMEN_VIDEO_TEST_COOKIE") {
            config.cookie = cookie;
        }
        let resolved = resolve(config.network(), Candidate { route, url }).await?;
        let bili = if resolved.platform == Platform::Bilibili {
            Some(
                bilibili::info(
                    config.network(),
                    &bilibili::reference(&resolved.url).unwrap(),
                    &config.cookie,
                    API_TIMEOUT,
                )
                .await?,
            )
        } else {
            None
        };
        let scratch = Scratch::in_dir(&std::env::temp_dir())?;
        let cap = std::env::var("ACUMEN_VIDEO_TEST_MAX_MB")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .map_or(32 << 20, |mb| mb.clamp(1, 512) << 20);
        let result = time::timeout(
            Duration::from_secs(90),
            fetch(resolved, bili.as_ref(), &config, &scratch.0, cap),
        )
        .await??;
        println!("{}：{} 字节（{}）", result.title, result.size, result.note);
        Ok(())
    }
}
