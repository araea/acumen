//! B 站取片：链接 → 稿件信息 → 可直下的分片地址。
//!
//! 普通稿件走 `x/web-interface/view` + `x/player/playurl`；免费番剧单集走
//! `pgc/view/web/season` + `pgc/player/web/playurl`。默认用 `fnval=1` 的 mp4
//! `durl`（每段字节数写在回包里，挑画质时就能算准体积、下载后也不用合流）；
//! 目标画质高于 720P 或没有 mp4 分片时改走 DASH，由 FFmpeg 无转码合流。
//!
//! 未登录时 B 站只放 360P/480P，多数稿件给到 720P；要 1080P 得填登录 Cookie，
//! 所以插件配置里留了 `cookie` 一栏。

use super::egress::Network;
use super::{Variant, VariantBody};
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// 请求头。这三样都有讲究：
///
/// - UA 必须是**桌面**浏览器。`playurl` 回的分片地址带 `platform=pc`，CDN 会按 UA
///   复核：手机 UA 一律 403（实测同一个地址，`Mozilla/5.0` 拿 200、Chrome/Android
///   拿 403），而桌面 UA 与接口、分片两头都对得上。
/// - Referer 缺了分片也是 403，退回到站内页面。
pub(crate) const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub(crate) const REFERER: &str = "https://www.bilibili.com";

fn api_base() -> String {
    std::env::var("ACUMEN_BILI_API_BASE")
        .or_else(|_| std::env::var("ACUMEN2_BILI_API_BASE"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.bilibili.com".to_string())
        .trim_end_matches('/')
        .to_string()
}

// 链接解析在框架层的 `links` 里：webshot 也要判断一条链接该不该让给视频解析。
use acumen_video_links::VideoRef;

/// 取片要用的那几样。成品本身就是要发出去的东西，不另外给它写一段说明，
/// 所以这里只留「取哪一 P 的哪条流」与一个能当文件名用的标题。
#[derive(Debug, Clone)]
pub(crate) struct Video {
    pub(crate) bvid: String,
    /// 选中那一 P 的 `cid`，取流时要用
    pub(crate) cid: i64,
    pub(crate) duration: Option<u64>,
    pub(crate) title: String,
    /// 番剧单集编号；普通稿件为 `None`。
    pub(crate) ep: Option<u64>,
}

const INFO_CACHE_TTL: Duration = Duration::from_mins(10);
const INFO_CACHE_MAX: usize = 256;

struct CachedVideo {
    at: Instant,
    video: Video,
}

static INFO_CACHE: LazyLock<Mutex<HashMap<String, CachedVideo>>> = LazyLock::new(Mutex::default);

fn info_cache_key(reference: &VideoRef) -> String {
    format!(
        "b={};a={};p={};e={};s={}",
        reference.bvid.as_deref().unwrap_or(""),
        reference.aid.map(|id| id.to_string()).unwrap_or_default(),
        reference.page.max(1),
        reference.ep.map(|id| id.to_string()).unwrap_or_default(),
        reference
            .season
            .map(|id| id.to_string())
            .unwrap_or_default(),
    )
}

fn cached_info(key: &str) -> Option<Video> {
    let cache = INFO_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let entry = cache.get(key)?;
    (entry.at.elapsed() < INFO_CACHE_TTL).then(|| entry.video.clone())
}

fn remember_info(key: String, video: &Video) {
    let mut cache = INFO_CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.retain(|_, entry| entry.at.elapsed() < INFO_CACHE_TTL);
    if cache.len() >= INFO_CACHE_MAX
        && !cache.contains_key(&key)
        && let Some(stale) = cache.keys().next().cloned()
    {
        cache.remove(&stale);
    }
    cache.insert(
        key,
        CachedVideo {
            at: Instant::now(),
            video: video.clone(),
        },
    );
}

/// 拉一次稿件信息。同一作品的多种链接往往前后脚到达，短期缓存能省掉重复的接口请求。
pub(super) async fn info(
    network: Network,
    reference: &VideoRef,
    cookie: &str,
    timeout: Duration,
) -> Result<Video> {
    let key = info_cache_key(reference);
    if let Some(video) = cached_info(&key) {
        return Ok(video);
    }
    let video = fetch_info(network, reference, cookie, timeout).await?;
    remember_info(key, &video);
    Ok(video)
}

async fn fetch_info(
    network: Network,
    reference: &VideoRef,
    cookie: &str,
    timeout: Duration,
) -> Result<Video> {
    if reference.ep.is_some() || reference.season.is_some() {
        return pgc_info(network, reference, cookie, timeout).await;
    }
    let query = reference.query();
    if query.is_empty() {
        return Err(anyhow!("认不出稿件号"));
    }
    let data: ViewData = get_json(
        network,
        &format!("{}/x/web-interface/view?{query}", api_base()),
        cookie,
        timeout,
    )
    .await?;
    if data.is_upower_exclusive
        || data.is_upower_preview
        || data.is_chargeable_season
        || data.rights.ugc_pay != 0
        || data.rights.arc_pay != 0
        || data.rights.pay != 0
    {
        bail!("付费、充电或大会员专属视频不解析");
    }

    // 分 P 的 cid 在 `pages` 里；`data.cid` 只是第一 P 的。
    let page = reference.page.max(1);
    let chosen = data.pages.get(page as usize - 1);
    let cid = match chosen {
        Some(part) => part.cid,
        None if page == 1 => data.cid,
        None => return Err(anyhow!("稿件没有第 {page} 分 P")),
    };
    if cid == 0 {
        return Err(anyhow!("这页没有可播放的分 P"));
    }

    Ok(Video {
        bvid: data.bvid,
        cid,
        duration: chosen.and_then(|part| part.duration).or(if page == 1 {
            data.duration
        } else {
            None
        }),
        title: data.title.trim().to_string(),
        ep: None,
    })
}

async fn pgc_info(
    network: Network,
    reference: &VideoRef,
    cookie: &str,
    timeout: Duration,
) -> Result<Video> {
    let url = if let Some(ep) = reference.ep {
        format!("{}/pgc/view/web/season?ep_id={ep}", api_base())
    } else if let Some(season) = reference.season {
        format!("{}/pgc/view/web/season?season_id={season}", api_base())
    } else {
        bail!("认不出番剧集号");
    };
    let season: PgcData = get_json(network, &url, cookie, timeout).await?;
    let episode = if let Some(ep) = reference.ep {
        season
            .episodes
            .iter()
            .find(|item| item.ep_id == ep as i64 || item.id == ep as i64)
    } else {
        season.episodes.first()
    };
    let Some(episode) = episode else {
        // 偶尔站点只回了季信息、没带剧集列表；只知道 ep 号也能直接取流。
        if let Some(ep) = reference.ep {
            let title = if season.title.trim().is_empty() {
                format!("ep{ep}")
            } else {
                format!("{} ep{ep}", season.title.trim())
            };
            return Ok(Video {
                bvid: format!("ep{ep}"),
                cid: 0,
                duration: None,
                title,
                ep: Some(ep),
            });
        }
        bail!("没有找到这一集");
    };
    let ep_id = if episode.ep_id > 0 {
        episode.ep_id as u64
    } else if episode.id > 0 {
        episode.id as u64
    } else {
        reference.ep.unwrap_or(0)
    };
    if ep_id == 0 {
        bail!("认不出番剧集号");
    }
    let season_title = season.title.trim();
    let long_title = episode.long_title.trim();
    let episode_title = episode.title.trim();
    let label = if !long_title.is_empty() {
        if !episode_title.is_empty() && episode_title.bytes().all(|b| b.is_ascii_digit()) {
            format!("第{episode_title}话 {long_title}")
        } else {
            long_title.to_owned()
        }
    } else if !episode_title.is_empty() {
        episode_title.to_owned()
    } else {
        format!("ep{ep_id}")
    };
    let title = if season_title.is_empty() {
        label
    } else {
        format!("{season_title} {label}")
    };
    let bvid = if episode.bvid.trim().is_empty() {
        format!("ep{ep_id}")
    } else {
        episode.bvid.clone()
    };
    Ok(Video {
        bvid,
        cid: episode.cid,
        duration: (episode.duration > 0).then(|| episode.duration.div_ceil(1000)),
        title,
        ep: Some(ep_id),
    })
}

#[derive(Deserialize)]
struct Envelope<T> {
    code: i64,
    #[serde(default)]
    message: Option<String>,
    #[serde(alias = "result")]
    data: Option<T>,
}

#[derive(Deserialize)]
struct ViewData {
    bvid: String,
    #[serde(default)]
    cid: i64,
    #[serde(default)]
    title: String,
    #[serde(default)]
    pages: Vec<Page>,
    duration: Option<u64>,
    #[serde(default)]
    is_upower_exclusive: bool,
    #[serde(default)]
    is_upower_preview: bool,
    #[serde(default)]
    is_chargeable_season: bool,
    #[serde(default)]
    rights: Rights,
}

#[derive(Deserialize, Default)]
struct Rights {
    #[serde(default)]
    pay: i64,
    #[serde(default)]
    ugc_pay: i64,
    #[serde(default)]
    arc_pay: i64,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    cid: i64,
    duration: Option<u64>,
}

#[derive(Deserialize)]
struct PgcData {
    #[serde(default)]
    title: String,
    #[serde(default)]
    episodes: Vec<PgcEpisode>,
}

#[derive(Deserialize)]
struct PgcEpisode {
    #[serde(default)]
    ep_id: i64,
    #[serde(default)]
    id: i64,
    #[serde(default)]
    cid: i64,
    #[serde(default)]
    bvid: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    long_title: String,
    #[serde(default)]
    duration: u64,
}

#[derive(Deserialize)]
struct PlayData {
    #[serde(default)]
    quality: u32,
    #[serde(default)]
    accept_quality: Vec<u32>,
    #[serde(default)]
    durl: Vec<Durl>,
    #[serde(default)]
    dash: Option<Dash>,
    #[serde(default)]
    is_preview: i64,
    #[serde(default)]
    is_drm: bool,
}

#[derive(Deserialize)]
struct Durl {
    #[serde(default)]
    size: u64,
    #[serde(default)]
    url: String,
    #[serde(default)]
    backup_url: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Dash {
    #[serde(default)]
    video: Vec<DashItem>,
    #[serde(default)]
    audio: Vec<DashItem>,
    #[serde(default)]
    duration: u64,
}

#[derive(Deserialize, Clone)]
struct DashItem {
    // B 站同时回 camelCase 与 snake_case 两份同名字段；serde 的 alias 会把两份
    // 都当成同一个字段而报重复，所以各存一份，用时取非空的那份。
    #[serde(default, rename = "baseUrl")]
    base_url: String,
    #[serde(default, rename = "base_url")]
    base_url_snake: String,
    #[serde(default, rename = "backupUrl")]
    backup_url: Option<Vec<String>>,
    #[serde(default, rename = "backup_url")]
    backup_url_snake: Option<Vec<String>>,
    #[serde(default)]
    id: u32,
    #[serde(default)]
    bandwidth: u64,
    #[serde(default)]
    codecs: String,
}

impl DashItem {
    fn base(&self) -> &str {
        if self.base_url.trim().is_empty() {
            &self.base_url_snake
        } else {
            &self.base_url
        }
    }

    fn backups(&self) -> &[String] {
        self.backup_url
            .as_deref()
            .or(self.backup_url_snake.as_deref())
            .unwrap_or_default()
    }
}

struct Planned {
    top_quality: u32,
    variants: Vec<Variant>,
}

/// 按体积上限挑画质，返回按优先顺序排列的下载方案。
///
/// 目标画质 ≤720P 时先走不带 FFmpeg 的 mp4 `durl`；高于 720P 或没有 mp4 分片时
/// 走 DASH。`durl` 拿到的画质低于请求值时（例如未登录的番剧只剩 360P），也再
/// 试一次 DASH，能高就高，放不下再退回 mp4。
pub(super) async fn plan(
    network: Network,
    video: &Video,
    prefer: u32,
    cap: u64,
    cookie: &str,
    timeout: Duration,
) -> Result<Vec<Variant>> {
    let prefer = if prefer < 6 { 64 } else { prefer };
    let want_dash = quality_rank(prefer) > quality_rank(64);
    if want_dash
        && let Ok(mut dash) = dash_plan(network, video, prefer, cap, cookie, timeout).await
        && !dash.variants.is_empty()
    {
        // DASH 下载或合流失败时退回 720P mp4，别让高画质偏好变成整条失败。
        if let Ok(durl) = durl_plan(network, video, prefer, cap, cookie, timeout).await {
            dash.variants.extend(durl.variants);
        }
        return Ok(dash.variants);
    }
    match durl_plan(network, video, prefer, cap, cookie, timeout).await {
        Ok(plan) => {
            if !want_dash
                && quality_rank(plan.top_quality) < quality_rank(prefer)
                && prefer > 32
                && let Ok(mut dash) = dash_plan(network, video, prefer, cap, cookie, timeout).await
                && quality_rank(dash.top_quality) > quality_rank(plan.top_quality)
            {
                // DASH 估算有偏差时仍可退回已经确认放得下的 mp4 分片。
                dash.variants.extend(plan.variants);
                return Ok(dash.variants);
            }
            Ok(plan.variants)
        }
        Err(durl_error) => match dash_plan(network, video, prefer, cap, cookie, timeout).await {
            Ok(plan) if !plan.variants.is_empty() => Ok(plan.variants),
            _ => Err(durl_error),
        },
    }
}

async fn durl_plan(
    network: Network,
    video: &Video,
    prefer: u32,
    cap: u64,
    cookie: &str,
    timeout: Duration,
) -> Result<Planned> {
    let first = play(network, video, prefer, 1, cookie, timeout).await?;
    if first.durl.is_empty() {
        bail!("这条稿件没有可直下的 mp4 分片");
    }
    let mirrors = durl_mirrors(&first)?;
    let size = play_size(&first);
    let quality = if first.quality == 0 {
        prefer
    } else {
        first.quality
    };
    if size <= cap {
        return Ok(Planned {
            top_quality: quality,
            variants: vec![Variant {
                note: quality_label(quality),
                body: VariantBody::Direct { mirrors },
            }],
        });
    }

    let mut smallest = (quality, size, mirrors);
    for next_quality in lower_qualities(&first.accept_quality, quality) {
        let Ok(play) = play(network, video, next_quality, 1, cookie, timeout).await else {
            continue;
        };
        if play.durl.is_empty() {
            continue;
        }
        let mirrors = durl_mirrors(&play)?;
        let size = play_size(&play);
        let quality = if play.quality == 0 {
            next_quality
        } else {
            play.quality
        };
        if size <= cap {
            return Ok(Planned {
                top_quality: quality,
                variants: vec![Variant {
                    note: quality_label(quality),
                    body: VariantBody::Direct { mirrors },
                }],
            });
        }
        if size < smallest.1 {
            smallest = (quality, size, mirrors);
        }
    }

    Err(anyhow!(
        "最小的 {} 也有 {:.0} MB，超过了大小上限",
        quality_label(smallest.0),
        smallest.1 as f64 / 1_048_576.0
    ))
}

fn durl_mirrors(data: &PlayData) -> Result<Vec<Vec<String>>> {
    let mirrors = (0usize..4)
        .map(|index| {
            data.durl
                .iter()
                .map(|part| {
                    let backup = part.backup_url.as_deref().unwrap_or_default();
                    let url = index
                        .checked_sub(1)
                        .and_then(|i| backup.get(i))
                        .unwrap_or(&part.url);
                    url.trim().to_owned()
                })
                .collect::<Vec<_>>()
        })
        .fold(Vec::new(), |mut groups, group| {
            if !group.iter().any(String::is_empty) && !groups.contains(&group) {
                groups.push(group);
            }
            groups
        });
    if mirrors.is_empty() {
        bail!("这条稿件没有完整的 mp4 地址");
    }
    Ok(mirrors)
}

fn play_size(data: &PlayData) -> u64 {
    data.durl.iter().map(|part| part.size).sum()
}

async fn dash_plan(
    network: Network,
    video: &Video,
    prefer: u32,
    cap: u64,
    cookie: &str,
    timeout: Duration,
) -> Result<Planned> {
    let data = play(network, video, prefer, 16, cookie, timeout).await?;
    let dash = data
        .dash
        .as_ref()
        .ok_or_else(|| anyhow!("这条稿件没有 DASH 流"))?;
    let duration = video
        .duration
        .or_else(|| (dash.duration > 0).then_some(dash.duration));
    let (choices, smallest) = select_dash(dash, prefer, duration, cap);
    if choices.is_empty() {
        if let Some((quality, size)) = smallest {
            bail!(
                "最小的 {} 也有 {:.0} MB，超过了大小上限",
                quality_label(quality),
                size as f64 / 1_048_576.0
            );
        }
        bail!("这条稿件没有可下载的 DASH 流");
    }
    let top_quality = choices[0].quality;
    let variants = choices
        .into_iter()
        .map(|choice| Variant {
            note: quality_label(choice.quality),
            body: VariantBody::Dash {
                video: choice.video,
                audio: choice.audio,
            },
        })
        .collect();
    Ok(Planned {
        top_quality,
        variants,
    })
}

struct DashChoice {
    quality: u32,
    video: Vec<String>,
    audio: Vec<String>,
}

/// 从 DASH 流里按画质从高到低挑出放得下的组合，最多保留四档作下载失败时的回退。
///
/// 体积用 `bandwidth × 时长 / 8` 估算；真实下载时还会按字节上限硬裁一次，所以
/// 估算有偏差也不会把超限文件放出去。
fn select_dash(
    dash: &Dash,
    prefer: u32,
    duration: Option<u64>,
    cap: u64,
) -> (Vec<DashChoice>, Option<(u32, u64)>) {
    let mut groups: std::collections::BTreeMap<u32, Vec<&DashItem>> =
        std::collections::BTreeMap::new();
    for item in &dash.video {
        if item.base().trim().is_empty() {
            continue;
        }
        groups.entry(item.id).or_default().push(item);
    }
    let mut qualities = groups
        .keys()
        .copied()
        .filter(|quality| quality_rank(*quality) <= quality_rank(prefer))
        .collect::<Vec<_>>();
    qualities.sort_by(|a, b| {
        quality_rank(*b)
            .cmp(&quality_rank(*a))
            .then_with(|| b.cmp(a))
    });
    let mut audios = dash
        .audio
        .iter()
        .filter(|item| !item.base().trim().is_empty())
        .collect::<Vec<_>>();
    audios.sort_by(|a, b| b.bandwidth.cmp(&a.bandwidth).then_with(|| b.id.cmp(&a.id)));

    let estimate = |item: &DashItem| -> Option<u64> {
        duration.map(|seconds| item.bandwidth.saturating_mul(seconds).div_ceil(8))
    };
    let smallest_audio = audios
        .iter()
        .filter_map(|item| estimate(item))
        .min()
        .unwrap_or(0);
    let mut choices = Vec::new();
    let mut smallest: Option<(u32, u64)> = None;

    for quality in qualities {
        let Some(items) = groups.get(&quality) else {
            continue;
        };
        let Some(video_item) = items
            .iter()
            .find(|item| item.codecs.contains("avc1"))
            .or_else(|| items.iter().find(|item| item.codecs.contains("avc")))
            .or_else(|| items.iter().max_by_key(|item| item.bandwidth))
        else {
            continue;
        };
        let video_size = estimate(video_item);
        if duration.is_some()
            && let Some(video_size) = video_size
        {
            let total_min = video_size.saturating_add(smallest_audio);
            if smallest.is_none_or(|(_, size)| total_min < size) {
                smallest = Some((quality, total_min));
            }
            if total_min > cap {
                continue;
            }
        }

        let mut chosen_audio = None;
        for audio in &audios {
            let audio_size = estimate(audio).unwrap_or(0);
            let total = video_size.unwrap_or(0).saturating_add(audio_size);
            if duration.is_none() || total <= cap {
                chosen_audio = Some(*audio);
                break;
            }
        }
        // 没有音轨（或极少数纯画面视频）时仍可只下画面。
        let audio_urls = if let Some(audio) = chosen_audio {
            dash_urls(audio)
        } else if audios.is_empty() || duration.is_none() {
            Vec::new()
        } else {
            continue;
        };
        choices.push(DashChoice {
            quality,
            video: dash_urls(video_item),
            audio: audio_urls,
        });
        if choices.len() >= 4 {
            break;
        }
    }
    if duration.is_none() && choices.is_empty() && !groups.is_empty() {
        // 没有时长时无法估算；挑最高画质交给下载端按真实字节数兜底。
        let Some((&quality, items)) = groups
            .iter()
            .filter(|(quality, _)| quality_rank(**quality) <= quality_rank(prefer))
            .max_by_key(|(quality, _)| quality_rank(**quality))
        else {
            return (Vec::new(), None);
        };
        if let Some(video_item) = items
            .iter()
            .find(|item| item.codecs.contains("avc1"))
            .or_else(|| items.iter().max_by_key(|item| item.bandwidth))
        {
            choices.push(DashChoice {
                quality,
                video: dash_urls(video_item),
                audio: audios
                    .first()
                    .map(|item| dash_urls(item))
                    .unwrap_or_default(),
            });
        }
    }
    (choices, smallest)
}

fn dash_urls(item: &DashItem) -> Vec<String> {
    let mut urls = Vec::new();
    let backups = item.backups();
    for raw in std::iter::once(item.base()).chain(backups.iter().map(String::as_str)) {
        let url = raw.trim();
        if !url.is_empty() && !urls.iter().any(|seen| seen == url) {
            urls.push(url.to_owned());
        }
    }
    urls
}

async fn play(
    network: Network,
    video: &Video,
    quality: u32,
    fnval: u32,
    cookie: &str,
    timeout: Duration,
) -> Result<PlayData> {
    let url = if let Some(ep) = video.ep {
        format!(
            "{}/pgc/player/web/playurl?ep_id={ep}&cid={}&qn={quality}&fnval={fnval}&fourk=1",
            api_base(),
            video.cid
        )
    } else {
        format!(
            "{}/x/player/playurl?bvid={}&cid={}&qn={quality}&fnval={fnval}&fourk=1",
            api_base(),
            video.bvid,
            video.cid
        )
    };
    let data: PlayData = get_json(network, &url, cookie, timeout).await?;
    if data.is_drm {
        bail!("这条视频受 DRM 保护，无法直接下载");
    }
    if data.is_preview != 0 {
        bail!("这是大会员/付费内容的试看片段，不解析");
    }
    Ok(data)
}

/// 比 `prefer` 低的几档，从高到低。匿名状态下画质列表只有两三档，
/// 这里收全量（上限 8 档），免得长视频连最低的 240P 也漏掉。
fn lower_qualities(accept: &[u32], prefer: u32) -> Vec<u32> {
    let prefer_rank = quality_rank(prefer);
    let mut ladder: Vec<u32> = accept
        .iter()
        .copied()
        .filter(|quality| *quality > 0 && quality_rank(*quality) < prefer_rank)
        .collect();
    ladder.sort_by(|a, b| {
        quality_rank(*b)
            .cmp(&quality_rank(*a))
            .then_with(|| b.cmp(a))
    });
    ladder.dedup();
    ladder.truncate(8);
    ladder
}

fn quality_rank(quality: u32) -> u32 {
    match quality {
        6 => 10,
        16 => 20,
        32 => 30,
        64 => 40,
        74 => 45,
        80 => 50,
        112 => 55,
        116 => 60,
        120 => 70,
        125 => 75,
        126 => 76,
        127 => 80,
        other => other,
    }
}

/// 画质编号的中文档位名。
pub(crate) fn quality_label(quality: u32) -> String {
    match quality {
        6 => "240P",
        16 => "360P",
        32 => "480P",
        64 => "720P",
        74 => "720P60",
        80 => "1080P",
        112 => "1080P+",
        116 => "1080P60",
        120 => "4K",
        125 => "HDR",
        126 => "杜比视界",
        127 => "8K",
        other => return other.to_string(),
    }
    .to_string()
}

/// `code != 0` 时翻成一句能直接写日志的话。
fn fail(code: i64, message: Option<&str>) -> anyhow::Error {
    match code {
        -404 | -400 | 62002 | 62004 => anyhow!("这条稿件不存在、不可见或还在审核中"),
        -403 => anyhow!("这条稿件看不了（可能仅限特定地区或需要登录）"),
        -10403 => anyhow!("这条视频受地区限制，当前网络看不了"),
        -352 => anyhow!("B 站风控拦下了这次请求（配置里填一个登录 Cookie 通常就好了）"),
        -509 => anyhow!("被 B 站限流了，过一会儿再试"),
        -101 => anyhow!("这条视频需要登录才能看（请检查 Cookie）"),
        87007 => anyhow!("充电专属视频不解析"),
        87008 => anyhow!("大会员或付费视频不解析"),
        other => {
            let detail = message.unwrap_or("").trim();
            anyhow!("B 站回了个错误（{other} {detail}）")
        }
    }
}

async fn get_json<T: serde::de::DeserializeOwned>(
    network: Network,
    url: &str,
    cookie: &str,
    timeout: Duration,
) -> Result<T> {
    let envelope: Envelope<T> = request(network, url, cookie, timeout)
        .await?
        .json()
        .await
        .map_err(reqwest::Error::without_url)?;
    if envelope.code != 0 {
        return Err(fail(envelope.code, envelope.message.as_deref()));
    }
    envelope.data.ok_or_else(|| anyhow!("B 站没有回内容"))
}

async fn request(
    network: Network,
    url: &str,
    cookie: &str,
    timeout: Duration,
) -> Result<reqwest::Response> {
    let cookie = effective_cookie(network, cookie, timeout).await;
    let mut request = network
        .client()
        .get(url)
        .header(reqwest::header::USER_AGENT, UA)
        .header(reqwest::header::REFERER, REFERER)
        .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
        .header(reqwest::header::ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9")
        .header("origin", REFERER)
        .timeout(timeout);
    if !cookie.is_empty() {
        request = request.header(reqwest::header::COOKIE, cookie);
    }
    let response = request.send().await.map_err(reqwest::Error::without_url)?;
    // 412/429 是风控与限流，HTTP 层就该拦下，进了 JSON 只会看到一坨 HTML。
    match response.status().as_u16() {
        412 | 429 => {
            return Err(anyhow!(
                "B 站风控拦下了这次请求（配置里填一个登录 Cookie 通常就好了）"
            ));
        }
        403 => return Err(anyhow!("B 站接口拒绝了这次请求（HTTP 403）")),
        _ => {}
    }
    Ok(response
        .error_for_status()
        .map_err(reqwest::Error::without_url)?)
}

/// 未填 Cookie 时向站点要一份匿名指纹（buvid3/buvid4），降低风控命中率；
/// 只取一次，之后整个进程复用。
async fn effective_cookie(network: Network, cookie: &str, timeout: Duration) -> String {
    let trimmed = cookie.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    static ANON_COOKIE: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    ANON_COOKIE
        .get_or_init(|| async {
            fetch_anon_cookie(network, timeout)
                .await
                .unwrap_or_default()
        })
        .await
        .clone()
}

async fn fetch_anon_cookie(network: Network, timeout: Duration) -> Option<String> {
    let response = network
        .client()
        .get(format!("{}/x/frontend/finger/spi", api_base()))
        .header(reqwest::header::USER_AGENT, UA)
        .header(reqwest::header::REFERER, REFERER)
        .timeout(timeout)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let value: serde_json::Value = response.json().await.ok()?;
    let b3 = value.pointer("/data/b_3")?.as_str()?.trim();
    if b3.is_empty() {
        return None;
    }
    let b4 = value
        .pointer("/data/b_4")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim();
    Some(if b4.is_empty() {
        format!("buvid3={b3}")
    } else {
        format!("buvid3={b3}; buvid4={b4}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lower_qualities_covers_small_streams_for_long_videos() {
        let accept = [116, 112, 80, 74, 64, 32, 16, 6];
        assert_eq!(lower_qualities(&accept, 80), [74, 64, 32, 16, 6]);
        assert_eq!(lower_qualities(&accept, 64), [32, 16, 6]);
        assert_eq!(lower_qualities(&accept, 16), [6]);
    }

    #[test]
    fn dash_prefers_h264_and_respects_cap_with_lower_fallback() {
        let dash: Dash = serde_json::from_str(
            r#"{
                "duration": 100,
                "video": [
                    {"id": 80, "baseUrl": "https://a/80-avc.m4s", "backupUrl": ["https://b/80.m4s"], "bandwidth": 8000000, "codecs": "avc1.640033"},
                    {"id": 80, "baseUrl": "https://a/80-hevc.m4s", "bandwidth": 4000000, "codecs": "hvc1.1.6"},
                    {"id": 64, "baseUrl": "https://a/64.m4s", "bandwidth": 2000000, "codecs": "avc1.640033"},
                    {"id": 32, "baseUrl": "https://a/32.m4s", "bandwidth": 500000, "codecs": "avc1.640033"}
                ],
                "audio": [
                    {"id": 30280, "baseUrl": "https://a/a1.m4s", "bandwidth": 160000, "codecs": "mp4a.40.2"},
                    {"id": 30216, "baseUrl": "https://a/a0.m4s", "bandwidth": 64000, "codecs": "mp4a.40.2"}
                ]
            }"#,
        )
        .unwrap();
        // 上限 30 MB：1080P 估算 100 MB 放不下，720P 25 MB 放得下。
        let (choices, smallest) = select_dash(&dash, 80, Some(100), 30 * 1_048_576);
        assert_eq!(choices.first().unwrap().quality, 64);
        assert!(choices[0].video.contains(&"https://a/64.m4s".to_owned()));
        assert_eq!(choices[0].audio, ["https://a/a1.m4s"]);
        assert!(smallest.is_some());
        assert!(!choices.is_empty());
    }

    #[test]
    fn select_dash_uses_lower_audio_to_fit_cap() {
        let dash: Dash = serde_json::from_str(
            r#"{
                "video": [{"id": 64, "baseUrl": "https://a/v.m4s", "bandwidth": 1900000, "codecs": "avc1"}],
                "audio": [
                    {"id": 30280, "baseUrl": "https://a/hi.m4s", "bandwidth": 1600000, "codecs": "mp4a"},
                    {"id": 30216, "baseUrl": "https://a/lo.m4s", "bandwidth": 80000, "codecs": "mp4a"}
                ]
            }"#,
        )
        .unwrap();
        // 视频约 23.75 MB；高音质约 20 MB 超 30 MB，低音质约 1 MB 放得下。
        let (choices, _) = select_dash(&dash, 64, Some(100), 30 * 1_048_576);
        assert_eq!(choices[0].audio, ["https://a/lo.m4s"]);
    }
}
