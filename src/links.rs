//! 链接归类：是不是视频站稿件、指向哪一个稿件。
//!
//! 纯解析、不发请求。`video_parse` 用它决定接不接，`webshot` 用它决定要不要让路——
//! 两边读同一个判据，归属只在 `links` 里写一次。

use url::Url;

pub(crate) mod video;

/// 分享短链的域名，两个都见过——手机端分享出来的是这些。
const SHORT_HOSTS: &[&str] = &["b23.tv", "bili2233.cn"];

/// 主机是不是分享短链。短链要真正跟随一次跳转才知道落到哪个页面。
pub(crate) fn is_short_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    SHORT_HOSTS
        .iter()
        .any(|rule| host == *rule || host.ends_with(&format!(".{rule}")))
}

/// 链接指向哪一个稿件、哪一分 P，或哪一集番剧。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VideoRef {
    /// 稿件号。`BV…` 与 `av…` 两种写法各存各的，接口两样都收。
    pub(crate) bvid: Option<String>,
    pub(crate) aid: Option<u64>,
    pub(crate) page: u32,
    /// 番剧单集编号（`ep…`）；与稿件号互斥。
    pub(crate) ep: Option<u64>,
    /// 番剧季编号（`ss…`）；未指定单集时由取片端取第一集。
    pub(crate) season: Option<u64>,
}

impl VideoRef {
    pub(crate) fn query(&self) -> String {
        match (&self.bvid, self.aid) {
            (Some(bvid), _) => format!("bvid={bvid}"),
            (None, Some(aid)) => format!("aid={aid}"),
            _ => String::new(),
        }
    }

    /// 统一的作品标识：同一条作品的不同链接写法归到同一个键。
    ///
    /// 稿件带分 P 后缀（`.1`、`.2`），番剧单集与整季各用 `ep…` / `ss…`；
    /// B 站路由与取片端去重都读这一个值。
    pub(crate) fn route_key(&self) -> String {
        if let Some(ep) = self.ep {
            return format!("ep{ep}");
        }
        if let Some(season) = self.season {
            return format!("ss{season}");
        }
        let id = self
            .bvid
            .clone()
            .unwrap_or_else(|| format!("av{}", self.aid.unwrap_or_default()));
        format!("{id}.{}", self.page.max(1))
    }
}

/// 从这个地址里认出稿件页或番剧页；不是作品页就返回 `None`。
///
/// 只认单条作品：直播、空间、专栏、动态与课程不算——那些页面截个图比取片有用，
/// 留给 `webshot`。免费番剧单集与普通稿件一样能取，和大会员/付费内容由 B 站接口区分。
pub(crate) fn reference(url: &Url) -> Option<VideoRef> {
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if host != "bilibili.com" && !host.ends_with(".bilibili.com") {
        return None;
    }
    let page = page_of(url);
    let segments = url.path_segments()?.collect::<Vec<_>>();

    // 分享出来的地址形态不止一种：`/video/BV…`、`/s/video/BV…`、`/video/av123`。
    // 统一按段找 `video`，它后面那一段就是稿件号。
    if let Some(index) = segments
        .iter()
        .position(|segment| segment.eq_ignore_ascii_case("video"))
        && let Some(id) = segments.get(index + 1)
        && let Some((bvid, aid)) = video_id(id)
    {
        return Some(VideoRef {
            bvid,
            aid,
            page,
            ep: None,
            season: None,
        });
    }

    // 番剧单集 / 整季：`/bangumi/play/ep323085`、`/bangumi/play/ss33415`。
    if let Some(index) = segments
        .iter()
        .position(|segment| segment.eq_ignore_ascii_case("bangumi"))
        && segments
            .get(index + 1)
            .is_some_and(|segment| segment.eq_ignore_ascii_case("play"))
        && let Some(id) = segments.get(index + 2)
        && let Some((ep, season)) = bangumi_id(id)
    {
        return Some(VideoRef {
            bvid: None,
            aid: None,
            page,
            ep,
            season,
        });
    }

    // 播放器 / 内嵌页把作品号放在查询参数里：`player.html?bvid=BV…`。
    if let Some(video) = reference_query(url, page) {
        return Some(video);
    }
    None
}

fn reference_query(url: &Url, page: u32) -> Option<VideoRef> {
    let query = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    };
    if let Some(id) = query("bvid")
        && let Some((bvid, aid)) = video_id(id.as_ref())
    {
        return Some(VideoRef {
            bvid,
            aid,
            page,
            ep: None,
            season: None,
        });
    }
    if let Some(aid) = query("aid").and_then(|value| value.parse::<u64>().ok()) {
        return Some(VideoRef {
            bvid: None,
            aid: Some(aid),
            page,
            ep: None,
            season: None,
        });
    }
    if let Some(ep) = query("ep_id")
        .or_else(|| query("episode_id"))
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|id| *id > 0)
    {
        return Some(VideoRef {
            bvid: None,
            aid: None,
            page,
            ep: Some(ep),
            season: None,
        });
    }
    if let Some(season) = query("season_id")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|id| *id > 0)
    {
        return Some(VideoRef {
            bvid: None,
            aid: None,
            page,
            ep: None,
            season: Some(season),
        });
    }
    None
}

/// 从分享短链的路径段里直接认出稿件或番剧号（`b23.tv/BV…` / `b23.tv/ep…`）。
/// 认不出时返回 `None`，由取片端跟随跳转。
pub(crate) fn token_ref(token: &str, page: u32) -> Option<VideoRef> {
    if let Some((bvid, aid)) = video_id(token) {
        return Some(VideoRef {
            bvid,
            aid,
            page,
            ep: None,
            season: None,
        });
    }
    let (ep, season) = bangumi_id(token)?;
    Some(VideoRef {
        bvid: None,
        aid: None,
        page,
        ep,
        season,
    })
}

/// 把消息里没有写协议的已知视频链接补成 HTTPS；不是视频站作品就返回 `None`。
pub(crate) fn normalize_video_link(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let candidate = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    let url = Url::parse(&candidate).ok()?;
    video::route(&url)?;
    Some(url.to_string())
}

/// B 站稿件页一向不截图（自动、手动都交给取片）。其它平台仅在取片功能生效时分流。
pub(crate) fn is_bilibili_video(raw: &str) -> bool {
    Url::parse(raw)
        .ok()
        .and_then(|url| video::route(&url))
        .is_some_and(|route| route.platform == video::Platform::Bilibili)
}

/// 稿件号的两种写法。`BV` 后面的字符**区分大小写**（那是编码过的数字），
/// 只把前缀本身折成大写，其余原样留着。
///
/// `BV` 号定长 12 位，长度也要卡：`/video/BV1GJ/other` 那种路径片段不该被当成稿件。
fn video_id(id: &str) -> Option<(Option<String>, Option<u64>)> {
    if !id.is_ascii() || id.len() < 3 {
        return None;
    }
    let (prefix, rest) = id.split_at(2);
    if prefix.eq_ignore_ascii_case("bv") {
        let valid = rest.len() == 10 && rest.chars().all(|c| c.is_ascii_alphanumeric());
        return valid.then(|| (Some(format!("BV{rest}")), None));
    }
    if prefix.eq_ignore_ascii_case("av") {
        return rest.parse::<u64>().ok().map(|aid| (None, Some(aid)));
    }
    None
}

/// 番剧单集 `ep…` 或整季 `ss…`。
fn bangumi_id(id: &str) -> Option<(Option<u64>, Option<u64>)> {
    let lower = id.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("ep")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return rest
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
            .map(|ep| (Some(ep), None));
    }
    if let Some(rest) = lower.strip_prefix("ss")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return rest
            .parse::<u64>()
            .ok()
            .filter(|id| *id > 0)
            .map(|ss| (None, Some(ss)));
    }
    None
}

/// 分 P 号，地址里写作 `?p=3`；缺省是第一 P。
pub(crate) fn page_of(url: &Url) -> u32 {
    url.query_pairs()
        .find(|(key, _)| key == "p")
        .and_then(|(_, value)| value.parse::<u32>().ok())
        .filter(|page| *page > 0)
        .unwrap_or(1)
}
