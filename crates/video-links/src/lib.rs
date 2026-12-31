//! 视频站链接准入表与作品号归一：纯解析、不发请求。
//! video_parse 用它决定接不接，webshot 用它决定要不要让路——两边读同一份判据。

use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    Bilibili,
    Douyin,
    Kuaishou,
    Xiaohongshu,
    Weibo,
    Xigua,
    Acfun,
    Youtube,
    Tiktok,
    Instagram,
    Twitter,
    Facebook,
    Vimeo,
    Dailymotion,
    Reddit,
    Bluesky,
    Twitch,
    Niconico,
    Streamable,
    Loom,
    Snapchat,
    Toutiao,
}

macro_rules! platforms {
    ($($variant:ident, $id:literal, $label:literal, $extractors:literal $(, $alias:literal)*;)*) => {
        impl Platform {
            pub const IDS: &'static [&'static str] = &[$($id),*];
            pub const LABELS: &'static [(&'static str, &'static str)] = &[$(($id, $label)),*];
            pub fn from_config(value: &str) -> Option<Self> {
                match value.trim().to_ascii_lowercase().as_str() {
                    $($id $(| $alias)* => Some(Self::$variant),)*
                    _ => None,
                }
            }
            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => $id,)* }
            }
            pub fn label(self) -> &'static str {
                match self { $(Self::$variant => $label,)* }
            }
            pub fn extractor(self) -> Option<&'static str> {
                match self { $(Self::$variant => Some($extractors).filter(|s| !s.is_empty()),)* }
            }
        }
    };
}

platforms! {
    Bilibili, "bilibili", "哔哩哔哩", "Bilibili", "bili", "b站", "哔哩哔哩";
    Douyin, "douyin", "抖音", "Douyin", "抖音";
    Kuaishou, "kuaishou", "快手", "", "快手";
    Xiaohongshu, "xiaohongshu", "小红书", "XiaoHongShu", "xhs", "小红书";
    Weibo, "weibo", "微博", "Weibo,WeiboVideo", "微博";
    Xigua, "xigua", "西瓜视频", "Ixigua", "ixigua", "西瓜视频";
    Toutiao, "toutiao", "今日头条", "Toutiao", "头条", "今日头条";
    Acfun, "acfun", "AcFun", "AcFunVideo", "a站";
    Youtube, "youtube", "YouTube", "youtube", "yt";
    Tiktok, "tiktok", "TikTok", "TikTok";
    Instagram, "instagram", "Instagram", "Instagram,InstagramIOS", "ig";
    Twitter, "twitter", "X / Twitter", "twitter,twitter:amplify", "x";
    Facebook, "facebook", "Facebook", "facebook,facebook:reel", "fb";
    Vimeo, "vimeo", "Vimeo", "vimeo";
    Dailymotion, "dailymotion", "Dailymotion", "dailymotion", "dm";
    Reddit, "reddit", "Reddit", "Reddit";
    Bluesky, "bluesky", "Bluesky", "Bluesky", "bsky";
    Twitch, "twitch", "Twitch", "twitch:clips,twitch:vod";
    Niconico, "niconico", "Niconico", "niconico", "nico";
    Streamable, "streamable", "Streamable", "Streamable";
    Loom, "loom", "Loom", "loom";
    Snapchat, "snapchat", "Snapchat Spotlight", "SnapchatSpotlight";
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Route {
    pub platform: Platform,
    /// 同一作品多种链接的共同标识；分享短链没有，由取片端先展开。
    pub key: Option<String>,
}

impl Route {
    fn new(platform: Platform, id: &str) -> Option<Self> {
        valid_id(id).then(|| Self {
            platform,
            key: Some(id.to_owned()),
        })
    }
    fn short(platform: Platform, token: &str) -> Option<Self> {
        valid_id(token).then_some(Self {
            platform,
            key: None,
        })
    }
}

/// 干净的 http(s) 地址且无显式端口（作品页/跳转用）。
pub fn plain_http(url: &Url) -> bool {
    http_url(url) && url.port().is_none()
}

/// 只要求是干净的 http(s) 地址，允许显式端口（CDN 分片可能用非标准端口）。
pub fn http_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
}

pub fn is_short_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    ["b23.tv", "bili2233.cn"]
        .iter()
        .any(|rule| host == *rule || host.ends_with(&format!(".{rule}")))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        && id != "."
        && id != ".."
}

fn number(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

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

fn page_of(url: &Url) -> u32 {
    url.query_pairs()
        .find(|(k, _)| k == "p")
        .and_then(|(_, v)| v.parse::<u32>().ok())
        .filter(|p| *p > 0)
        .unwrap_or(1)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoRef {
    pub bvid: Option<String>,
    pub aid: Option<u64>,
    pub page: u32,
    pub ep: Option<u64>,
    pub season: Option<u64>,
}

impl VideoRef {
    pub fn query(&self) -> String {
        match (&self.bvid, self.aid) {
            (Some(bvid), _) => format!("bvid={bvid}"),
            (None, Some(aid)) => format!("aid={aid}"),
            _ => String::new(),
        }
    }
    pub fn route_key(&self) -> String {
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

pub fn reference(url: &Url) -> Option<VideoRef> {
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if host != "bilibili.com" && !host.ends_with(".bilibili.com") {
        return None;
    }
    let page = page_of(url);
    let segments = url.path_segments()?.collect::<Vec<_>>();
    if let Some(index) = segments
        .iter()
        .position(|s| s.eq_ignore_ascii_case("video"))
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
    if let Some(index) = segments
        .iter()
        .position(|s| s.eq_ignore_ascii_case("bangumi"))
        && segments
            .get(index + 1)
            .is_some_and(|s| s.eq_ignore_ascii_case("play"))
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
    let query = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v);
    if let Some(id) = query("bvid")
        && let Some((bvid, aid)) = video_id(&id)
    {
        return Some(VideoRef {
            bvid,
            aid,
            page,
            ep: None,
            season: None,
        });
    }
    if let Some(aid) = query("aid").and_then(|v| v.parse::<u64>().ok()) {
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
        .and_then(|v| v.parse::<u64>().ok())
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
        .and_then(|v| v.parse::<u64>().ok())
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

pub fn token_ref(token: &str, page: u32) -> Option<VideoRef> {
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

pub fn weibo_video(id: &str) -> Option<Route> {
    let (tag, value) = id.split_once(':')?;
    (number(tag) && valid_id(value)).then(|| Route {
        platform: Platform::Weibo,
        key: Some(id.to_owned()),
    })
}

fn youtube(id: &str) -> Option<Route> {
    (id.len() == 11)
        .then(|| Route::new(Platform::Youtube, id))
        .flatten()
}

pub fn route(url: &Url) -> Option<Route> {
    use Platform::*;
    if !plain_http(url) {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.');
    let on = |domain: &str| {
        host == domain || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'))
    };
    let parts = url.path().trim_matches('/').split('/').collect::<Vec<_>>();
    let path = parts.as_slice();
    let query = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v);

    if is_short_host(host) {
        let token = path.first()?;
        if let Some(video) = token_ref(token, page_of(url)) {
            return Route::new(Bilibili, &video.route_key());
        }
        return Route::short(Bilibili, token);
    }
    if let Some(video) = reference(url) {
        return Route::new(Bilibili, &video.route_key());
    }
    if on("toutiao.com") {
        if let ["is", token] = path {
            return Route::short(Toutiao, token);
        }
        if let ["video", id] = path {
            return Route::new(Toutiao, id);
        }
        if let [token] = path
            && let Some(id) = token.strip_prefix('i').filter(|rest| number(rest))
        {
            return Route::new(Toutiao, id);
        }
    }
    if host == "adshare.toutiao.com"
        && let Some(token) = path.last()
    {
        return Route::short(Toutiao, token);
    }
    let short = match host {
        "v.douyin.com" | "jx.douyin.com" => Some(Douyin),
        "v.kuaishou.com" | "v.kuaishou.cn" => Some(Kuaishou),
        "xhslink.com" | "www.xhslink.com" => Some(Xiaohongshu),
        "instagr.am" => Some(Instagram),
        "v.ixigua.com" => Some(Xigua),
        "vm.tiktok.com" | "vt.tiktok.com" => Some(Tiktok),
        "fb.watch" => Some(Facebook),
        "redd.it" => Some(Reddit),
        _ => None,
    };
    if let Some(platform) = short {
        return Route::short(platform, path.last()?);
    }
    match path {
        ["video", id] | ["share", "video", id]
            if (on("douyin.com") || on("iesdouyin.com")) && number(id) =>
        {
            Route::new(Douyin, id)
        }
        ["short-video" | "f", id] | ["fw", "photo" | "long-video", id]
            if on("kuaishou.com") || on("kuaishou.cn") || on("chenzhongtech.com") =>
        {
            Route::new(Kuaishou, id)
        }
        ["explore", id] | ["discovery", "item", id] | ["user", "profile", _, id]
            if (on("xiaohongshu.com") || on("xhs.cn"))
                && id.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            Route::new(Xiaohongshu, id)
        }
        ["detail" | "status", id] if on("weibo.com") || on("weibo.cn") => Route::new(Weibo, id),
        ["tv", "show" | "v", id] if on("weibo.com") => weibo_video(id),
        ["show"] if host == "video.weibo.com" => weibo_video(&query("fid")?),
        [user, id] if on("weibo.com") && number(user) => Route::new(Weibo, id),
        [id] | ["video" | "i", id] if on("ixigua.com") && number(id) => Route::new(Xigua, id),
        ["v", id] if on("acfun.cn") && id.strip_prefix("ac").is_some_and(number) => {
            Route::new(Acfun, id)
        }
        ["v", id]
            if on("acfun.cn")
                && id
                    .strip_prefix("ac")
                    .and_then(|i| i.split_once('_'))
                    .is_some_and(|(a, b)| number(a) && number(b)) =>
        {
            Route::new(Acfun, id)
        }
        ["watch"] if on("youtube.com") || on("youtube-nocookie.com") => youtube(&query("v")?),
        ["shorts" | "embed" | "live" | "v", id]
            if on("youtube.com") || on("youtube-nocookie.com") =>
        {
            youtube(id)
        }
        [id] if host == "youtu.be" => youtube(id),
        [user, "video", id] if on("tiktok.com") && user.starts_with('@') && number(id) => {
            Route::new(Tiktok, id)
        }
        ["embed" | "v", id] | ["embed", "v2", id] | ["share", "video", id]
            if on("tiktok.com") && number(id) =>
        {
            Route::new(Tiktok, id)
        }
        ["t", token] if on("tiktok.com") => Route::short(Tiktok, token),
        ["reel" | "reels" | "p" | "tv", id] | [_, "reel" | "p", id] if on("instagram.com") => {
            Route::new(Instagram, id)
        }
        ["i", "web", "status", id, ..] | [_, "status" | "statuses", id, ..]
            if (on("x.com") || on("twitter.com")) && number(id) =>
        {
            Route::new(Twitter, id)
        }
        ["watch" | "video.php"] if on("facebook.com") => {
            Route::new(Facebook, &query("v").or_else(|| query("video_id"))?)
        }
        ["reel" | "videos", id] | [_, "videos", id] | [_, "videos", _, id]
            if on("facebook.com") && number(id) =>
        {
            Route::new(Facebook, id)
        }
        ["share", "v" | "r", token] if on("facebook.com") => Route::short(Facebook, token),
        [id] | ["video", id] | [id, _] if on("vimeo.com") && number(id) => Route::new(Vimeo, id),
        ["video", id] | ["embed" | "crawler", "video", id] if on("dailymotion.com") => {
            Route::new(Dailymotion, id.split('_').next()?)
        }
        [id] if host == "dai.ly" => Route::new(Dailymotion, id),
        ["r" | "user", _, "comments", id, ..] | ["comments", id, ..] if on("reddit.com") => {
            Route::new(Reddit, id)
        }
        ["r" | "user", _, "s", token] if on("reddit.com") => Route::short(Reddit, token),
        ["profile", actor, "post", id]
            if host == "bsky.app" && !actor.is_empty() && actor.len() <= 253 && valid_id(id) =>
        {
            Some(Route {
                platform: Bluesky,
                key: Some(format!("{actor}/{id}")),
            })
        }
        ["videos", id] if on("twitch.tv") && number(id) => Route::new(Twitch, id),
        ["clip", id] | [_, "clip", id] if on("twitch.tv") => Route::new(Twitch, id),
        ["embed"] if host == "clips.twitch.tv" => Route::new(Twitch, &query("clip")?),
        [id] if host == "clips.twitch.tv" => Route::new(Twitch, id),
        ["watch" | "shorts", id] if on("nicovideo.jp") => Route::new(Niconico, id),
        [id] if host == "nico.ms" && id.strip_prefix("sm").is_some_and(number) => {
            Route::short(Niconico, id)
        }
        [id] | ["e" | "s", id]
            if host == "streamable.com"
                && id.len() <= 12
                && id.bytes().all(|b| b.is_ascii_alphanumeric())
                && !matches!(
                    *id,
                    "login"
                        | "signup"
                        | "pricing"
                        | "features"
                        | "dashboard"
                        | "privacy"
                        | "terms"
                        | "upload"
                        | "about"
                        | "blog"
                ) =>
        {
            Route::new(Streamable, id)
        }
        ["share" | "embed", id] if on("loom.com") && id.len() == 32 => Route::new(Loom, id),
        ["spotlight", id] | ["add", _, "spotlight", id] if on("snapchat.com") => {
            Route::new(Snapchat, id)
        }
        _ => None,
    }
}

/// 把消息里没有写协议的已知视频链接补成 HTTPS；不是视频站作品就返回 None。
pub fn normalize_video_link(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let candidate = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    let url = Url::parse(&candidate).ok()?;
    route(&url)?;
    Some(url.to_string())
}

/// B 站稿件页/番剧页/短链：webshot 见到就让路给视频解析。
pub fn is_bilibili_video(raw: &str) -> bool {
    Url::parse(raw)
        .ok()
        .and_then(|url| route(&url))
        .is_some_and(|route| route.platform == Platform::Bilibili)
}

pub fn normalize(platform: Platform, id: &str, url: &mut Url) -> bool {
    let _ = url.set_scheme("https");
    url.set_fragment(None);
    let (host, path) = match platform {
        Platform::Bilibili => {
            let (video, page) = match id.rsplit_once('.') {
                Some((video, page)) if page.bytes().all(|b| b.is_ascii_digit()) => {
                    (video, page.parse::<u32>().unwrap_or(1))
                }
                _ => (id, 1),
            };
            url.set_query(None);
            if let Some(ep) = video
                .strip_prefix("ep")
                .filter(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
            {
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
        Platform::Youtube => {
            url.set_query(None);
            url.query_pairs_mut().append_pair("v", id);
            ("www.youtube.com", "/watch".to_owned())
        }
        Platform::Xiaohongshu => ("www.xiaohongshu.com", format!("/explore/{id}")),
        Platform::Weibo if id.contains(':') => ("weibo.com", format!("/tv/show/{id}")),
        Platform::Weibo => ("m.weibo.cn", format!("/detail/{id}")),
        Platform::Xigua => ("www.ixigua.com", format!("/{id}/")),
        Platform::Toutiao => {
            url.set_query(None);
            ("www.toutiao.com", format!("/video/{id}/"))
        }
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
        _ => return true,
    };
    if url.set_host(Some(host)).is_err() {
        return false;
    }
    url.set_path(&path);
    true
}

// ================= 链接识别、卡片提取与统一判据 =================
// 宿主（事件路由）、video_parse、webshot 共用同一份识别结果：
// - 文本里显式 http(s) 链接、以及省略协议的已知视频短链/作品页；
// - QQ 小程序 / 分享卡的 JSON 载荷：先按 XML 实体反转义，再递归取
//   qqdocurl / jumpUrl / url_list / mqqapi oldlink 等目的地址，避免把预览图当链接；
// - 公众号文章与视频站分流规则；
// - 去重用的规范化 URL（去跟踪参数、参数排序）。

use base64::Engine as _;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub const CARD_SEGMENT_TYPES: &[&str] = &["json", "lightapp", "ark", "xml", "miniapp"];

pub fn is_card_segment_type(kind: &str) -> bool {
    matches!(kind, "json" | "lightapp" | "ark" | "xml" | "miniapp")
}

static URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[A-Za-z0-9\-._~:/?#\[\]@!$&'()*+,;=%]+"#).unwrap());
static BARE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:^|[^A-Za-z0-9@._/:-])((?:[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?\.)+[A-Za-z]{2,}(?::\d+)?/[A-Za-z0-9\-._~:/?#\[\]@!$&'()*+,;=%]+)"#).unwrap()
});
static CARD_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)"(?:qqdocurl|jumpurl|jump_url|webpageurl|webpage_url|url|url_list|contenturl|shareurl|oldlink)"\s*:\s*"((?:[^"\\]|\\.)*)""#).unwrap()
});
static CARD_XML_FIELD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(?:qqdocurl|jumpurl|jump_url|webpageurl|webpage_url|url|url_list|contenturl|content_url|shareurl|share_url|oldlink)\s*=\s*["']([^"']+)["']"#).unwrap()
});

/// XML 实体反转义（属性值与文本共用）。支持五个预定义实体与数字字符引用；
/// 无法识别的实体原样保留，避免吞掉 URL 里的 & 参数。
pub fn unescape_xml(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some(end) = input[i..]
                .find(';')
                .map(|d| i + d)
                .filter(|end| *end - i <= 12)
        {
            let name = &input[i + 1..end];
            let decoded = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if name.starts_with("#x") || name.starts_with("#X") => {
                    u32::from_str_radix(&name[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if name.starts_with('#') => {
                    name[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i = end + 1;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn trim_url_tail(url: &str) -> &str {
    let mut end = url.len();
    while end > 0 {
        let keep = match url.as_bytes()[end - 1] {
            b'.' | b',' | b';' | b':' | b'!' | b'?' | b'\'' | b'"' => false,
            b')' => {
                let open = url[..end].bytes().filter(|b| *b == b'(').count();
                let close = url[..end].bytes().filter(|b| *b == b')').count();
                open >= close
            }
            b']' => {
                let open = url[..end].bytes().filter(|b| *b == b'[').count();
                let close = url[..end].bytes().filter(|b| *b == b']').count();
                open >= close
            }
            b'[' => {
                let open = url[..end].bytes().filter(|b| *b == b'[').count();
                let close = url[..end].bytes().filter(|b| *b == b']').count();
                open <= close
            }
            _ => true,
        };
        if keep {
            break;
        }
        end -= 1;
    }
    &url[..end]
}

fn looks_like_url(raw: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 8192 || raw.chars().any(char::is_whitespace) {
        return false;
    }
    if raw.starts_with("http://") || raw.starts_with("https://") || raw.starts_with("//") {
        return true;
    }
    let Some((host, _)) = raw.split_once('/') else {
        return false;
    };
    host.contains('.') && !host.starts_with('.') && !host.ends_with('.')
}

fn normalize_http_candidate(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let raw = if raw.contains("&quot;") || raw.contains("&amp;") || raw.contains("&#") {
        unescape_xml(raw)
    } else {
        raw.to_string()
    };
    let raw = raw.trim();
    let candidate = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else if looks_like_url(raw) {
        format!("https://{raw}")
    } else {
        return None;
    };
    let url = Url::parse(&candidate).ok()?;
    if !http_url(&url) || url.host_str().is_none_or(|h| h.is_empty()) {
        return None;
    }
    Some(url.to_string())
}

/// 判断 URL 是否直接指向图片资源（图片 CDN 或常见图片扩展名）。
/// 这类地址出现在消息里通常已经是图片本身；网页截图再截一遍只会重复发图。
pub fn is_image_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    if !http_url(&url) {
        return false;
    }
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    const IMAGE_HOSTS: &[&str] = &[
        "qlogo.cn",
        "qpic.cn",
        "ugcimg.cn",
        "gchat.qpic.cn",
        "multimedia.nt.qq.com.cn",
        "wx.qlogo.cn",
        "wx.qpic.cn",
    ];
    if IMAGE_HOSTS
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
    {
        return true;
    }
    let ext = url
        .path()
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map(|(_, ext)| ext.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "bmp"
                | "ico"
                | "svg"
                | "avif"
                | "heic"
                | "heif"
                | "tif"
                | "tiff"
                | "apng"
        )
    )
}

/// Markdown 图片语法 `![alt](url)` 的字节区间：其中的 URL 是图片资源，不是网页链接。
fn markdown_image_spans(text: &str) -> Vec<(usize, usize)> {
    if !text.contains("![") {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'!' && bytes[i + 1] == b'[' {
            if let Some(rel_close) = text[i + 2..].find(']') {
                let close = i + 2 + rel_close;
                if close + 1 < bytes.len()
                    && bytes[close + 1] == b'('
                    && let Some(rel_end) = text[close + 2..].find(')')
                {
                    let end = close + 2 + rel_end + 1;
                    spans.push((i, end));
                    i = end;
                    continue;
                }
            }
        }
        let step = text[i..].chars().next().map(char::len_utf8).unwrap_or(1);
        i += step;
    }
    spans
}

fn inside_spans(pos: usize, spans: &[(usize, usize)], cursor: &mut usize) -> bool {
    while *cursor < spans.len() && spans[*cursor].1 <= pos {
        *cursor += 1;
    }
    spans
        .get(*cursor)
        .is_some_and(|&(start, end)| pos >= start && pos < end)
}

fn dedupe_urls(urls: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for url in urls {
        if !out.iter().any(|seen| seen == &url) {
            out.push(url);
        }
    }
    out
}

fn extract_http_urls_inner(text: &str, spans: &[(usize, usize)]) -> Vec<String> {
    if !text.contains("http://") && !text.contains("https://") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for matched in URL_RE.find_iter(text) {
        if !spans.is_empty() && inside_spans(matched.start(), spans, &mut cursor) {
            continue;
        }
        let raw = trim_url_tail(matched.as_str());
        if raw.len() > 10 && !is_image_url(raw) && !out.iter().any(|seen| seen == raw) {
            out.push(raw.to_string());
        }
    }
    out
}

/// 文本里显式 http(s) 网页链接（跳过 Markdown 图片与图片资源地址，按 URL 规则截尾，去重）。
/// 网页截图与视频解析共用同一份提取判据。
pub fn extract_http_urls(text: &str) -> Vec<String> {
    let spans = markdown_image_spans(text);
    extract_http_urls_inner(text, &spans)
}

/// 文本中显式链接 + 省略协议的已知视频作品/短链；视频解析取候选统一走这里。
pub fn find_video_urls(text: &str) -> Vec<String> {
    let spans = markdown_image_spans(text);
    let mut urls: Vec<String> = extract_http_urls_inner(text, &spans);
    if text.contains('/') {
        let mut cursor = 0usize;
        for caps in BARE_RE.captures_iter(text) {
            if let Some(matched) = caps.get(1) {
                if !spans.is_empty() && inside_spans(matched.start(), &spans, &mut cursor) {
                    continue;
                }
                let candidate = trim_url_tail(matched.as_str());
                if let Some(url) = normalize_video_link(candidate)
                    && !urls.iter().any(|seen| seen == &url)
                {
                    urls.push(url);
                }
            }
        }
    }
    urls
}

/// 一条普通文本消息是否可能携带网页/视频链接（供宿主 links_only 路由做廉价判断）。
/// 显式 http(s) 只认非图片地址；省略协议的链接只认能路由到视频平台的作品页/短链。
pub fn text_has_link(text: &str) -> bool {
    if !extract_http_urls(text).is_empty() {
        return true;
    }
    if !text.contains('/') {
        return false;
    }
    let spans = markdown_image_spans(text);
    let mut cursor = 0usize;
    BARE_RE.captures_iter(text).any(|caps| {
        caps.get(1).is_some_and(|matched| {
            !(!spans.is_empty() && inside_spans(matched.start(), &spans, &mut cursor))
                && normalize_video_link(trim_url_tail(matched.as_str())).is_some()
        })
    })
}

fn key_rank(key: &str) -> Option<u8> {
    let key = key.to_ascii_lowercase();
    match key.as_str() {
        "qqdocurl" => Some(0),
        "jumpurl" | "jump_url" => Some(1),
        "webpageurl" | "webpage_url" => Some(2),
        "url" | "url_list" | "urllist" | "contenturl" | "content_url" | "shareurl"
        | "share_url" | "oldlink" | "link" | "targeturl" | "target_url" => Some(3),
        _ => None,
    }
}

fn is_media_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    matches!(
        key.as_str(),
        "preview"
            | "tagicon"
            | "icon"
            | "sourcelogo"
            | "logo"
            | "avatar"
            | "cover"
            | "thumb"
            | "thumbnail"
            | "photo"
            | "pic"
            | "image"
            | "img"
            | "head"
            | "headimg"
            | "qlogo"
    ) || key.ends_with("icon")
        || key.ends_with("avatar")
        || key.ends_with("preview")
        || key.ends_with("logo")
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|s| u8::from_str_radix(s, 16).ok());
            if let Some(byte) = hex {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_base64ish(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.len() < 12 {
        return None;
    }
    for engine in [
        base64::engine::general_purpose::STANDARD,
        base64::engine::general_purpose::URL_SAFE,
        base64::engine::general_purpose::STANDARD_NO_PAD,
        base64::engine::general_purpose::URL_SAFE_NO_PAD,
    ] {
        if let Ok(bytes) = engine.decode(trimmed)
            && let Ok(text) = String::from_utf8(bytes)
            && (text.contains("http") || text.contains("://") || text.contains("?"))
        {
            return Some(text);
        }
    }
    None
}

/// mqqapi 跳转里常把真正的 https 落地页藏在 query 的 base64 schema / oldlink 中。
fn mqqapi_links(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let query = raw.split_once('?').map(|(_, q)| q).unwrap_or(raw);
    for pair in query.split('&') {
        let (_, value) = pair.split_once('=').unwrap_or(("", pair));
        let decoded_percent = percent_decode(value);
        for candidate in [value.to_string(), decoded_percent] {
            let Some(decoded) = decode_base64ish(&candidate) else {
                continue;
            };
            out.extend(extract_urls_from_text(&decoded, 3));
            let inner_query = decoded
                .split_once('?')
                .map(|(_, q)| q)
                .unwrap_or(decoded.as_str());
            for part in inner_query.split('&') {
                let Some((k, v)) = part.split_once('=') else {
                    continue;
                };
                if k.eq_ignore_ascii_case("oldlink")
                    || k.eq_ignore_ascii_case("url")
                    || k.eq_ignore_ascii_case("jumpurl")
                {
                    let link = percent_decode(v);
                    out.extend(extract_urls_from_text(&link, 3));
                }
            }
        }
    }
    out
}

fn extract_urls_from_text(text: &str, score: u8) -> Vec<String> {
    let text = if text.contains("&quot;") || text.contains("&amp;") || text.contains("&#") {
        unescape_xml(text)
    } else {
        text.to_string()
    };
    let spans = markdown_image_spans(&text);
    let mut out = Vec::new();
    if let Some(url) = normalize_http_candidate(&text)
        && !is_image_url(&url)
    {
        out.push(url);
    }
    let mut cursor = 0usize;
    for matched in URL_RE.find_iter(&text) {
        if !spans.is_empty() && inside_spans(matched.start(), &spans, &mut cursor) {
            continue;
        }
        let raw = trim_url_tail(matched.as_str());
        if let Some(url) = normalize_http_candidate(raw)
            && !is_image_url(&url)
        {
            out.push(url);
        }
    }
    if out.is_empty() && score <= 3 && text.contains('/') {
        let mut cursor = 0usize;
        for caps in BARE_RE.captures_iter(&text) {
            if let Some(matched) = caps.get(1) {
                if !spans.is_empty() && inside_spans(matched.start(), &spans, &mut cursor) {
                    continue;
                }
                let candidate = trim_url_tail(matched.as_str());
                if let Some(url) = normalize_video_link(candidate) {
                    out.push(url);
                }
            }
        }
    }
    out
}

fn collect_value_urls(
    value: &Value,
    key: Option<&str>,
    inherited_score: Option<u8>,
    depth: usize,
    seq: &mut usize,
    out: &mut Vec<(u8, usize, String)>,
) {
    if depth > 12 || *seq > 4000 {
        return;
    }
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return;
            }
            let rank = key.and_then(key_rank).or(inherited_score);
            if key.is_some_and(is_media_key) && rank.is_none() {
                // 图片/图标地址不是卡片落地页；除非它本身就是可路由视频链接，否则跳过。
                if normalize_video_link(trimmed).is_none() {
                    return;
                }
            }
            if (trimmed.starts_with('{') || trimmed.starts_with('['))
                && trimmed.len() < 32_768
                && let Ok(nested) = serde_json::from_str::<Value>(trimmed)
            {
                collect_value_urls(&nested, key, rank, depth + 1, seq, out);
                return;
            }
            if trimmed.starts_with("mqqapi://") {
                for url in mqqapi_links(trimmed) {
                    *seq += 1;
                    out.push((rank.unwrap_or(3).min(3), *seq, url));
                }
                return;
            }
            if trimmed.len() > 8192 && rank.is_none() {
                return;
            }
            let score = rank.unwrap_or(5);
            for url in extract_urls_from_text(trimmed, score) {
                *seq += 1;
                out.push((score, *seq, url));
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_value_urls(item, key, inherited_score, depth + 1, seq, out);
            }
        }
        Value::Object(map) => {
            for (child_key, child) in map {
                collect_value_urls(child, Some(child_key), None, depth + 1, seq, out);
            }
        }
        _ => {}
    }
}

fn ranked_value_urls(value: &Value) -> Vec<String> {
    let mut ranked = Vec::new();
    let mut seq = 0usize;
    collect_value_urls(value, None, None, 0, &mut seq, &mut ranked);
    ranked.sort_by_key(|(score, order, _)| (*score, *order));
    dedupe_urls(ranked.into_iter().map(|(_, _, url)| url).collect())
}

fn parse_card_json_variants(payload: &str) -> Option<Value> {
    let trimmed = payload.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        return Some(value);
    }
    let once = unescape_xml(trimmed);
    if let Ok(value) = serde_json::from_str::<Value>(once.trim()) {
        return Some(value);
    }
    let twice = unescape_xml(&once);
    serde_json::from_str::<Value>(twice.trim()).ok()
}

fn fallback_card_urls(payload: &str) -> Vec<String> {
    let mut text = payload.to_string();
    for _ in 0..2 {
        let next = unescape_xml(&text);
        if next == text {
            break;
        }
        text = next;
    }
    text = text.replace("\\/", "/");
    let mut out = Vec::new();
    for caps in CARD_FIELD_RE.captures_iter(&text) {
        if let Some(raw) = caps.get(1) {
            let val = raw.as_str().replace("\\/", "/").replace("\\\"", "\"");
            if let Some(url) = normalize_http_candidate(&val) {
                out.push(url);
            } else {
                out.extend(extract_urls_from_text(&val, 1));
            }
        }
    }
    for caps in CARD_XML_FIELD_RE.captures_iter(&text) {
        if let Some(raw) = caps.get(1) {
            let val = unescape_xml(raw.as_str())
                .replace("\\/", "/")
                .replace("\\\"", "\"");
            if let Some(url) = normalize_http_candidate(&val) {
                out.push(url);
            } else {
                out.extend(extract_urls_from_text(&val, 1));
            }
        }
    }
    dedupe_urls(out)
}

/// QQ 小程序 / 分享卡载荷 → 候选落地页链接（视频作品优先，预览图/图标不算链接）。
pub fn card_payload_urls(payload: &str) -> Vec<String> {
    let mut urls = if let Some(value) = parse_card_json_variants(payload) {
        ranked_value_urls(&value)
    } else {
        Vec::new()
    };
    if urls.is_empty() {
        urls = fallback_card_urls(payload);
    }
    urls.retain(|url| !is_image_url(url));
    urls.sort_by_key(|url| {
        let is_video = Url::parse(url).ok().and_then(|u| route(&u)).is_some();
        if is_video { 0 } else { 1 }
    });
    urls
}

/// 一条 Satori 消息段（卡片或链接）里的候选目的地址。
pub fn segment_urls(seg: &Value) -> Vec<String> {
    let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
    let Some(data) = seg.get("data") else {
        return Vec::new();
    };
    if kind == "link" || kind == "url" {
        let raw = match data {
            Value::String(text) => Some(text.as_str()),
            other => other
                .get("url")
                .and_then(Value::as_str)
                .or_else(|| other.get("href").and_then(Value::as_str)),
        };
        return raw
            .map(|r| extract_urls_from_text(r, 1))
            .unwrap_or_default();
    }
    if !is_card_segment_type(kind) {
        return Vec::new();
    }
    let mut out = Vec::new();
    match data {
        Value::String(payload) => out.extend(card_payload_urls(payload)),
        other => {
            if let Some(object) = other.as_object() {
                for key in ["data", "content", "xml"] {
                    if let Some(text) = object.get(key).and_then(Value::as_str) {
                        out.extend(card_payload_urls(text));
                    }
                }
            }
            if out.is_empty() {
                out.extend(ranked_value_urls(other));
            }
        }
    }
    dedupe_urls(out)
}

/// 宿主路由用：这一消息段是否是携带链接的卡片/链接。
pub fn segment_has_link(seg: &Value) -> bool {
    !segment_urls(seg).is_empty()
}

pub fn is_wechat_article(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        host.trim_end_matches('.')
            .eq_ignore_ascii_case("mp.weixin.qq.com")
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    Video(Route),
    WechatArticle,
    Web,
}

/// 链接的唯一分流判据：视频站作品/短链 → 视频解析，公众号文章 → 专用移动长截图，其余 → 网页截图。
pub fn classify(url: &Url) -> LinkKind {
    if let Some(route) = route(url) {
        return LinkKind::Video(route);
    }
    if is_wechat_article(url) {
        return LinkKind::WechatArticle;
    }
    LinkKind::Web
}

pub fn is_tracking_param(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    key.starts_with("utm_")
        || matches!(
            key.as_str(),
            "spm"
                | "scm"
                | "fbclid"
                | "gclid"
                | "msclkid"
                | "dclid"
                | "twclid"
                | "igshid"
                | "mc_cid"
                | "mc_eid"
                | "email_hash"
                | "trk"
                | "cnl"
                | "share_source"
                | "share_source_id"
                | "share_from"
                | "share_tag"
                | "share_token"
                | "share_medium"
                | "bbid"
                | "ts"
                | "msource"
                | "ptlang"
                | "vd_source"
                | "spmid"
        )
}

/// 去重键：去掉片段与跟踪参数，保留语义参数并排序，不同分享渠道的同一链接合并。
pub fn canonical_url_key(raw: &str) -> String {
    let raw = raw.trim();
    let no_frag = raw.split('#').next().unwrap_or(raw);
    let (base, query) = no_frag.split_once('?').unwrap_or((no_frag, ""));
    let mut pairs: Vec<(String, String)> = query
        .split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            if is_tracking_param(k) {
                None
            } else {
                Some((k.to_string(), v.to_string()))
            }
        })
        .collect();
    pairs.sort();
    if pairs.is_empty() {
        base.to_string()
    } else {
        format!(
            "{}?{}",
            base,
            pairs
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("&")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_long_bilibili_links_deduplicate_in_one_message() {
        let config_platforms = ["bilibili"];
        let links = [
            "https://b23.tv/BV1GJ411x7h7",
            "https://www.bilibili.com/video/BV1GJ411x7h7/",
            "https://b23.tv/ep323085",
            "https://www.bilibili.com/bangumi/play/ep323085",
        ];
        let mut seen = std::collections::HashSet::new();
        let keys: Vec<_> = links
            .iter()
            .filter_map(|raw| {
                let url = Url::parse(raw).ok()?;
                let route = route(&url)?;
                if !config_platforms.contains(&route.platform.id()) {
                    return None;
                }
                if !seen.insert((route.platform, route.key.clone())) {
                    return None;
                }
                Some(route.key.unwrap_or_default())
            })
            .collect();
        assert_eq!(keys, vec!["BV1GJ411x7h7.1", "ep323085"]);
    }

    #[test]
    fn reference_and_token_ref_cover_av_bv_page_bangumi_and_queries() {
        let url = Url::parse("https://www.bilibili.com/video/BV1GJ411x7h7?p=2").unwrap();
        let r = reference(&url).unwrap();
        assert_eq!(r.bvid.as_deref(), Some("BV1GJ411x7h7"));
        assert_eq!(r.page, 2);
        let url = Url::parse("https://m.bilibili.com/video/av80433022").unwrap();
        let r = reference(&url).unwrap();
        assert_eq!(r.aid, Some(80433022));
        assert_eq!(r.query(), "aid=80433022");
        let url = Url::parse("https://www.bilibili.com/bangumi/play/ss33415").unwrap();
        let r = reference(&url).unwrap();
        assert_eq!(r.season, Some(33415));
        assert_eq!(r.route_key(), "ss33415");
        let url = Url::parse("https://www.bilibili.com/player.html?bvid=BV1GJ411x7h7&p=3").unwrap();
        assert_eq!(reference(&url).unwrap().page, 3);
        let url = Url::parse("https://www.bilibili.com/bangumi/play?ep_id=323085").unwrap();
        assert_eq!(reference(&url).unwrap().ep, Some(323085));
        let url = Url::parse("https://b23.tv/BV1GJ411x7h7").unwrap();
        let route = route(&url).unwrap();
        assert_eq!(route.platform, Platform::Bilibili);
        assert_eq!(route.key.as_deref(), Some("BV1GJ411x7h7.1"));
    }

    #[test]
    fn bilibili_normalises_short_tokens_to_canonical_pages() {
        let mut url = Url::parse("https://b23.tv/BV1GJ411x7h7?p=2").unwrap();
        assert!(normalize(Platform::Bilibili, "BV1GJ411x7h7.2", &mut url));
        assert_eq!(
            url.as_str(),
            "https://www.bilibili.com/video/BV1GJ411x7h7?p=2"
        );
        let mut url = Url::parse("https://b23.tv/ep323085").unwrap();
        assert!(normalize(Platform::Bilibili, "ep323085", &mut url));
        assert_eq!(
            url.as_str(),
            "https://www.bilibili.com/bangumi/play/ep323085"
        );
        let mut url = Url::parse("https://m.toutiao.com/is/PoD5aqbVYMc/").unwrap();
        assert!(normalize(
            Platform::Toutiao,
            "7697204038022136364",
            &mut url
        ));
        assert_eq!(
            url.as_str(),
            "https://www.toutiao.com/video/7697204038022136364/"
        );
    }

    #[test]
    fn routes_major_platforms_and_rejects_homepages() {
        let cases = [
            (
                "https://www.bilibili.com/video/BV1GJ411x7h7",
                Platform::Bilibili,
                Some("BV1GJ411x7h7.1"),
            ),
            ("https://b23.tv/6VRU27s", Platform::Bilibili, None),
            ("https://v.douyin.com/abc/", Platform::Douyin, None),
            (
                "https://www.douyin.com/video/123456",
                Platform::Douyin,
                Some("123456"),
            ),
            (
                "https://www.iesdouyin.com/share/video/123456/?region=CN",
                Platform::Douyin,
                Some("123456"),
            ),
            (
                "https://m.douyin.com/share/video/123456/",
                Platform::Douyin,
                Some("123456"),
            ),
            ("https://v.kuaishou.com/xyz", Platform::Kuaishou, None),
            (
                "https://www.kuaishou.com/short-video/3xabc",
                Platform::Kuaishou,
                Some("3xabc"),
            ),
            (
                "https://www.xiaohongshu.com/explore/64a1b2c3d4",
                Platform::Xiaohongshu,
                Some("64a1b2c3d4"),
            ),
            (
                "https://m.weibo.cn/detail/123456",
                Platform::Weibo,
                Some("123456"),
            ),
            (
                "https://www.ixigua.com/12345/",
                Platform::Xigua,
                Some("12345"),
            ),
            (
                "https://m.toutiao.com/is/PoD5aqbVYMc/",
                Platform::Toutiao,
                None,
            ),
            (
                "https://www.toutiao.com/video/7697204038022136364/",
                Platform::Toutiao,
                Some("7697204038022136364"),
            ),
            (
                "https://m.toutiao.com/video/7697204038022136364/",
                Platform::Toutiao,
                Some("7697204038022136364"),
            ),
            (
                "https://m.toutiao.com/i7697204038022136364/",
                Platform::Toutiao,
                Some("7697204038022136364"),
            ),
            (
                "https://adshare.toutiao.com/s/abc123",
                Platform::Toutiao,
                None,
            ),
            (
                "https://www.acfun.cn/v/ac123_2",
                Platform::Acfun,
                Some("ac123_2"),
            ),
            (
                "https://youtu.be/dQw4w9WgXcQ?t=1",
                Platform::Youtube,
                Some("dQw4w9WgXcQ"),
            ),
            (
                "https://m.youtube.com/shorts/dQw4w9WgXcQ",
                Platform::Youtube,
                Some("dQw4w9WgXcQ"),
            ),
            (
                "https://www.tiktok.com/@u/video/123",
                Platform::Tiktok,
                Some("123"),
            ),
            (
                "https://www.instagram.com/reel/AbC123/",
                Platform::Instagram,
                Some("AbC123"),
            ),
            (
                "https://x.com/abc/status/123",
                Platform::Twitter,
                Some("123"),
            ),
            (
                "https://www.facebook.com/watch?v=123",
                Platform::Facebook,
                Some("123"),
            ),
            ("https://vimeo.com/123", Platform::Vimeo, Some("123")),
            (
                "https://www.dailymotion.com/video/x123_abc",
                Platform::Dailymotion,
                Some("x123"),
            ),
            (
                "https://www.reddit.com/r/t/comments/abc/xyz",
                Platform::Reddit,
                Some("abc"),
            ),
            (
                "https://bsky.app/profile/alice.bsky.social/post/3abc",
                Platform::Bluesky,
                Some("alice.bsky.social/3abc"),
            ),
            (
                "https://www.twitch.tv/videos/123",
                Platform::Twitch,
                Some("123"),
            ),
            (
                "https://www.nicovideo.jp/watch/sm123",
                Platform::Niconico,
                Some("sm123"),
            ),
            (
                "https://streamable.com/abcd",
                Platform::Streamable,
                Some("abcd"),
            ),
            (
                "https://www.loom.com/share/0123456789abcdef0123456789abcdef",
                Platform::Loom,
                Some("0123456789abcdef0123456789abcdef"),
            ),
            (
                "https://www.snapchat.com/spotlight/abc",
                Platform::Snapchat,
                Some("abc"),
            ),
        ];
        for (raw, platform, key) in cases {
            let url = Url::parse(raw).unwrap();
            let route = route(&url).unwrap_or_else(|| panic!("route {raw}"));
            assert_eq!(route.platform, platform, "{raw}");
            assert_eq!(route.key.as_deref(), key, "{raw}");
            assert!(normalize_video_link(raw).is_some(), "{raw}");
        }
        for raw in [
            "https://www.bilibili.com/",
            "https://www.youtube.com/",
            "https://x.com/abc",
            "https://www.toutiao.com/",
            "https://www.toutiao.com/article/7671187880156578306/",
            "https://space.bilibili.com/123",
            "https://example.org/",
            "http://127.0.0.1:80/x",
        ] {
            assert!(route(&Url::parse(raw).unwrap()).is_none(), "{raw}");
        }
    }

    #[test]
    fn bare_video_links_and_bilibili_detection() {
        assert!(normalize_video_link("b23.tv/BV1GJ411x7h7").is_some());
        assert!(normalize_video_link("example.org/video/BV1GJ411x7h7").is_none());
        assert!(is_bilibili_video(
            "https://www.bilibili.com/video/BV1GJ411x7h7"
        ));
        assert!(is_bilibili_video("https://b23.tv/abc"));
        assert!(!is_bilibili_video("https://www.bilibili.com/read/cv123"));
        assert!(!is_bilibili_video("https://youtu.be/dQw4w9WgXcQ"));
    }

    #[test]
    fn xml_entity_unescape_and_card_payload_extraction() {
        assert_eq!(
            unescape_xml("&quot;a&quot; &amp; &lt;b&gt; &#39;c&#x27;"),
            "\"a\" & <b> 'c'"
        );
        // 生产实际卡片的形状：data 属性被 XML 转义，链接在 qqdocurl，预览图在其前面。
        let miniapp = "<satori-qq:json data=\"{&quot;ver&quot;:&quot;1.0.0.19&quot;,&quot;prompt&quot;:&quot;[QQ小程序]虚环永雏塔菲招募动画&quot;,&quot;app&quot;:&quot;com.tencent.miniapp_01&quot;,&quot;meta&quot;:{&quot;detail_1&quot;:{&quot;preview&quot;:&quot;https:\\/\\/qq.ugcimg.cn\\/v1\\/hugepreview.jpg&quot;,&quot;title&quot;:&quot;哔哩哔哩&quot;,&quot;qqdocurl&quot;:&quot;https:\\/\\/b23.tv\\/5auXAAj?share_medium=android&amp;share_source=qq&amp;bbid=ABC&amp;ts=1798085739221&quot;,&quot;url&quot;:&quot;m.q.qq.com\\/a\\/s\\/ed4f756dbd6d0cb6875efec3e2d82ae1&quot;}}}\"/>";
        let unescaped = unescape_xml(miniapp);
        assert!(unescaped.contains("\"qqdocurl\":\"https:\\/\\/b23.tv\\/5auXAAj"));
        let seg = json_seg(
            "json",
            unescaped
                .trim_start_matches("<satori-qq:json data=\"")
                .trim_end_matches("\"/>"),
        );
        let urls = segment_urls(&seg);
        assert_eq!(
            urls.first().map(String::as_str),
            Some(
                "https://b23.tv/5auXAAj?share_medium=android&share_source=qq&bbid=ABC&ts=1798085739221"
            ),
            "{urls:?}"
        );
        assert!(
            !urls.iter().any(|u| u.contains("ugcimg.cn")),
            "预览图不应算落地页: {urls:?}"
        );
        // 新闻分享卡：jumpUrl 指向作品页，预览图不算。
        let news = "<satori-qq:json data=\"{&quot;app&quot;:&quot;com.tencent.tuwen.lua&quot;,&quot;meta&quot;:{&quot;news&quot;:{&quot;preview&quot;:&quot;https:\\/\\/qq.ugcimg.cn\\/v1\\/mtla.jpg&quot;,&quot;jumpUrl&quot;:&quot;https:\\/\\/b23.tv\\/uC1h2gN&quot;,&quot;tag&quot;:&quot;哔哩哔哩&quot;,&quot;title&quot;:&quot;会说日语嘛&quot;}}}\"/>";
        let news_seg = json_seg(
            "json",
            unescape_xml(news)
                .trim_start_matches("<satori-qq:json data=\"")
                .trim_end_matches("\"/>"),
        );
        assert_eq!(segment_urls(&news_seg), vec!["https://b23.tv/uC1h2gN"]);
        // 旧版未反转义载荷也能兜底取到链接，不会把 &quot; 吞进 URL。
        let legacy = "{&quot;meta&quot;:{&quot;news&quot;:{&quot;preview&quot;:&quot;https://qq.ugcimg.cn/v1/a.jpg&quot;,&quot;jumpUrl&quot;:&quot;https://b23.tv/Legacy1&quot;}}}";
        assert_eq!(card_payload_urls(legacy), vec!["https://b23.tv/Legacy1"]);
        // 普通网页分享卡不被预览图干扰；mqqapi oldlink 能解出落地页。
        let web = r#"{"meta":{"news":{"preview":"https://img.example/a.png","jumpUrl":"https://example.org/article?id=7"}}}"#;
        assert_eq!(
            card_payload_urls(web),
            vec!["https://example.org/article?id=7"]
        );
        let schema = "mqqzone://detail?oldlink=https%3A%2F%2Fexample.org%2Fpost%3Fid%3D9";
        let encoded = base64::engine::general_purpose::STANDARD.encode(schema.as_bytes());
        let mqq = format!("mqqapi://qzoneschema/?schema={encoded}");
        let urls = card_payload_urls(&format!(
            "{{\"meta\":{{\"miniapp\":{{\"jumpUrl\":\"{mqq}\"}}}}}}"
        ));
        assert!(
            urls.iter().any(|u| u == "https://example.org/post?id=9"),
            "{urls:?}"
        );
    }

    fn json_seg(kind: &str, data: &str) -> Value {
        serde_json::json!({"type": kind, "data": {"data": data}})
    }

    #[test]
    fn image_messages_and_card_media_are_not_web_links() {
        let markdown = "按钮: [喜欢] [不喜欢][]\n![图片 #129px #211px](https://qqbot.ugcimg.cn/102076836/abc/def)\n[@某人](mqqapi://markdown/mention?at_type=1&at_tinyid=1)";
        assert!(
            extract_http_urls(markdown).is_empty(),
            "{:?}",
            extract_http_urls(markdown)
        );
        assert!(!text_has_link(markdown));
        let with_link =
            "![图](https://qqbot.ugcimg.cn/102/abc/def)\n[查看原文](https://example.org/post/1)";
        assert_eq!(
            extract_http_urls(with_link),
            vec!["https://example.org/post/1"]
        );
        assert!(text_has_link(with_link));
        assert!(extract_http_urls("https://p.qlogo.cn/gh/246760571/246760571_6/100").is_empty());
        assert!(!text_has_link(
            "https://p.qlogo.cn/gh/246760571/246760571_6/100"
        ));
        assert!(is_image_url(
            "https://qqpet.gtimg.com/pet-outdoor/ark/ark_tag_icon.png"
        ));
        assert!(is_image_url(
            "https://qqbot.ugcimg.cn/1906002536/qqbot-media/abc"
        ));
        assert!(!is_image_url("https://example.org/article/1"));
        let activity = r#"{"app":"com.tencent.activity.md","meta":{"activity":{"preview":"https:\/\/qqpet.gtimg.com\/daily-share-material\/x.png","tagIcon":"https:\/\/qqpet.gtimg.com\/pet-outdoor\/ark\/ark_tag_icon.png","jumpUrl":{"jumpUrl":"mqqapi:\/\/qpet\/open?version=1&src_type=app"}}}}"#;
        assert!(
            card_payload_urls(activity).is_empty(),
            "{:?}",
            card_payload_urls(activity)
        );
        let contact = r#"{"app":"com.tencent.contact.lua","meta":{"contact":{"avatar":"https:\/\/p.qlogo.cn\/gh\/246760571\/246760571_6\/100","jumpUrl":"mqqapi:\/\/card\/show_pslcard?authSig=abc&card_type=group&uin=246760571&version=1"}}}"#;
        assert!(
            card_payload_urls(contact).is_empty(),
            "{:?}",
            card_payload_urls(contact)
        );
    }

    #[test]
    fn shared_text_link_detection_and_classification() {
        assert!(text_has_link("看这个 https://example.org/x"));
        assert!(text_has_link("看 b23.tv/BV1GJ411x7h7"));
        assert!(text_has_link(
            "https://www.bilibili.com/video/BV1GJ411x7h7?p=2"
        ));
        assert!(!text_has_link("没有链接的一句话"));
        assert!(!text_has_link("example.org/not-a-video"));
        let urls = extract_http_urls(
            "看 https://example.org/a?x=1&y=2，还有 https://example.org/a?x=1&y=2",
        );
        assert_eq!(urls, vec!["https://example.org/a?x=1&y=2"]);
        let wechat = Url::parse("https://mp.weixin.qq.com/s/abc").unwrap();
        assert_eq!(classify(&wechat), LinkKind::WechatArticle);
        let video = Url::parse("https://b23.tv/abc").unwrap();
        assert!(matches!(classify(&video), LinkKind::Video(_)));
        let page = Url::parse("https://example.org/x").unwrap();
        assert_eq!(classify(&page), LinkKind::Web);
        assert_eq!(
            canonical_url_key(
                "https://b23.tv/5auXAAj?share_medium=android&share_source=qq&bbid=ABC&ts=123"
            ),
            "https://b23.tv/5auXAAj"
        );
        assert_eq!(
            canonical_url_key("https://example.org/p?b=2&a=1&utm_source=qq#top"),
            "https://example.org/p?a=1&b=2"
        );
    }
}
