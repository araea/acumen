//! 视频站准入表：只接作品页和指定的分享短链，不把平台首页、搜索、直播或播放列表
//! 自动交给下载器。截图与取片读同一张表。

use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Platform {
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
}

macro_rules! platforms {
    ($($variant:ident, $id:literal, $label:literal, $extractors:literal $(, $alias:literal)*;)*) => {
        impl Platform {
            pub const IDS: &[&str] = &[$($id),*];
            pub const LABELS: &[(&str, &str)] = &[$(($id, $label)),*];

            pub fn from_config(value: &str) -> Option<Self> {
                match value.trim().to_ascii_lowercase().as_str() {
                    $($id $(| $alias)* => Some(Self::$variant),)*
                    _ => None,
                }
            }

            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => $id,)* }
            }

            pub fn extractors(self) -> Option<&'static str> {
                match self { $(Self::$variant => Some($extractors).filter(|s| !s.is_empty()),)* }
            }
        }
    };
}

platforms! {
    Bilibili, "bilibili", "哔哩哔哩", "", "bili", "b站", "哔哩哔哩";
    Douyin, "douyin", "抖音", "Douyin", "抖音";
    Kuaishou, "kuaishou", "快手", "", "快手";
    Xiaohongshu, "xiaohongshu", "小红书", "XiaoHongShu", "xhs", "小红书";
    Weibo, "weibo", "微博", "Weibo,WeiboVideo", "微博";
    Xigua, "xigua", "西瓜视频", "Ixigua", "ixigua", "西瓜视频";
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
    Twitch, "twitch", "Twitch（片段与回放）", "twitch:clips,twitch:vod";
    Niconico, "niconico", "Niconico", "niconico", "nico";
    Streamable, "streamable", "Streamable", "Streamable";
    Loom, "loom", "Loom", "loom";
    Snapchat, "snapchat", "Snapchat Spotlight", "SnapchatSpotlight";
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) struct Route {
    pub platform: Platform,
    /// 同一作品多种链接的共同标识。分享短链没有 ID，由取片端先展开。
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

pub(crate) fn plain_http(url: &Url) -> bool {
    http_url(url) && url.port().is_none()
}

/// 只要求是干净的 http(s) 地址，允许显式端口：CDN 分片（如 B 站 PCDN 的
/// `:4483`）本来就不走默认端口，实际连接前仍会做公网地址检查。
pub(crate) fn http_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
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
    !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit())
}

pub(crate) fn route(url: &Url) -> Option<Route> {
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

    if super::is_short_host(host) {
        let token = path.first()?;
        // `b23.tv/BV…`、`b23.tv/ep…` 这类短链本身已经带着作品号，直接归并，
        // 不必为了展开跳转多打一次网络请求。
        if let Some(video) = super::token_ref(token, super::page_of(url)) {
            return Route::new(Bilibili, &video.route_key());
        }
        return Route::short(Bilibili, token);
    }
    if let Some(video) = super::reference(url) {
        return Route::new(Bilibili, &video.route_key());
    }

    // 短链单独准入；解析完的落点仍需是同一平台的一条作品。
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
        ["show"] if host == "video.weibo.com" => weibo_video(query("fid")?.as_ref()),
        [user, id] if on("weibo.com") && number(user) => Route::new(Weibo, id),
        [id] | ["video" | "i", id] if on("ixigua.com") && number(id) => Route::new(Xigua, id),
        ["v", id] if on("acfun.cn") && id.strip_prefix("ac").is_some_and(number) => {
            // AcFun 多 P 用 ac123_2（见下面的单独分支）。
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
        ["watch"] if on("youtube.com") || on("youtube-nocookie.com") => {
            youtube(query("v")?.as_ref())
        }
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
            Route::new(Facebook, query("v").or_else(|| query("video_id"))?.as_ref())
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
        ["embed"] if host == "clips.twitch.tv" => Route::new(Twitch, query("clip")?.as_ref()),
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

fn weibo_video(id: &str) -> Option<Route> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_resolve_to_the_same_identity_and_fragments_do_not_matter() {
        let at = |input| route(&Url::parse(input).unwrap()).unwrap();
        assert_eq!(
            at("https://youtu.be/dQw4w9WgXcQ?t=12"),
            at("https://m.youtube.com/watch?v=dQw4w9WgXcQ&list=PLxyz")
        );
        assert_eq!(
            at("https://x.com/i/web/status/123#foo"),
            at("https://twitter.com/person/status/123/video/1")
        );
        assert_ne!(
            at("https://www.bilibili.com/video/BV1GJ411x7h7?p=2"),
            at("https://www.bilibili.com/video/BV1GJ411x7h7")
        );
        assert_eq!(at("https://xhslink.com/a/AbcDef").key, None);
        assert_eq!(
            at("https://b23.tv/BV1GJ411x7h7"),
            at("https://www.bilibili.com/video/BV1GJ411x7h7")
        );
        assert_eq!(
            at("https://b23.tv/BV1GJ411x7h7/?p=2").key.as_deref(),
            Some("BV1GJ411x7h7.2")
        );
        assert_eq!(
            at("https://b23.tv/ep323085"),
            at("https://www.bilibili.com/bangumi/play/ep323085")
        );
        assert_eq!(
            at("https://www.bilibili.com/bangumi/play/ss33415")
                .key
                .as_deref(),
            Some("ss33415")
        );
        assert_eq!(
            at("https://player.bilibili.com/player.html?bvid=BV1GJ411x7h7")
                .key
                .as_deref(),
            Some("BV1GJ411x7h7.1")
        );
    }

    #[test]
    fn does_not_claim_unrelated_pages_or_disguised_urls() {
        for url in [
            "https://www.youtube.com/playlist?list=PLabc",
            "https://www.youtube.com/@someone",
            "https://live.douyin.com/123",
            "https://www.douyin.com/note/123",
            "https://www.douyin.com/user/abc",
            "https://www.twitch.tv/someone",
            "https://x.com/hashtag/video",
            "https://www.instagram.com/username/",
            "https://youtube.com.example.org/watch?v=dQw4w9WgXcQ",
            "https://name@youtu.be/dQw4w9WgXcQ",
            "https://youtu.be:8443/dQw4w9WgXcQ",
            "ftp://youtu.be/dQw4w9WgXcQ",
            "https://streamable.com/pricing",
        ] {
            assert!(route(&Url::parse(url).unwrap()).is_none(), "{url}");
        }
    }

    #[test]
    fn routes_cover_the_registry() {
        let urls = [
            "https://b23.tv/abc",
            "https://www.iesdouyin.com/share/video/123/",
            "https://v.kuaishou.com/2yAnzeZ",
            "https://www.xiaohongshu.com/explore/123",
            "https://weibo.com/tv/show/1034:123",
            "https://www.ixigua.com/123",
            "https://www.acfun.cn/v/ac123_2",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.tiktok.com/@test/video/123",
            "https://instagram.com/reel/ABC",
            "https://x.com/abc/status/123",
            "https://fb.watch/Abc",
            "https://player.vimeo.com/video/123",
            "https://dai.ly/x123",
            "https://www.reddit.com/r/funny/comments/abcd/slug/",
            "https://bsky.app/profile/alice.bsky.social/post/123",
            "https://clips.twitch.tv/ABC",
            "https://www.nicovideo.jp/watch/sm9",
            "https://streamable.com/abc12",
            "https://www.loom.com/share/0123456789abcdef0123456789abcdef",
            "https://www.snapchat.com/spotlight/abc",
        ];
        let ids = urls.map(|url| route(&Url::parse(url).unwrap()).unwrap().platform.id());
        assert_eq!(ids.as_slice(), Platform::IDS);
    }
}
