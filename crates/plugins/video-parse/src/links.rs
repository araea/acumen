use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    Bilibili, Douyin, Kuaishou, Xiaohongshu, Weibo, Xigua, Acfun,
    Youtube, Tiktok, Instagram, Twitter, Facebook, Vimeo, Dailymotion,
    Reddit, Bluesky, Twitch, Niconico, Streamable, Loom, Snapchat,
}

macro_rules! platforms {
    ($($variant:ident, $id:literal, $extractors:literal $(, $alias:literal)*;)*) => {
        impl Platform {
            pub fn from_config(value: &str) -> Option<Self> {
                match value.trim().to_ascii_lowercase().as_str() {
                    $($id $(| $alias)* => Some(Self::$variant),)*
                    _ => None,
                }
            }
            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => $id,)* }
            }
            pub fn extractor(self) -> Option<&'static str> {
                match self { $(Self::$variant => Some($extractors).filter(|s| !s.is_empty()),)* }
            }
        }
    };
}

platforms! {
    Bilibili, "bilibili", "Bilibili", "bili", "b站", "哔哩哔哩";
    Douyin, "douyin", "Douyin", "抖音";
    Kuaishou, "kuaishou", "", "快手";
    Xiaohongshu, "xiaohongshu", "XiaoHongShu", "xhs", "小红书";
    Weibo, "weibo", "Weibo,WeiboVideo", "微博";
    Xigua, "xigua", "Ixigua", "ixigua", "西瓜视频";
    Acfun, "acfun", "AcFunVideo", "a站";
    Youtube, "youtube", "youtube", "yt";
    Tiktok, "tiktok", "TikTok";
    Instagram, "instagram", "Instagram", "ig";
    Twitter, "twitter", "twitter,twitter:amplify", "x";
    Facebook, "facebook", "facebook", "fb";
    Vimeo, "vimeo", "vimeo";
    Dailymotion, "dailymotion", "dailymotion", "dm";
    Reddit, "reddit", "Reddit";
    Bluesky, "bluesky", "Bluesky", "bsky";
    Twitch, "twitch", "twitch:clips,twitch:vod";
    Niconico, "niconico", "niconico", "nico";
    Streamable, "streamable", "Streamable";
    Loom, "loom", "loom";
    Snapchat, "snapchat", "SnapchatSpotlight";
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Route {
    pub platform: Platform,
    pub key: Option<String>,
}

impl Route {
    fn new(platform: Platform, id: &str) -> Option<Self> {
        valid_id(id).then(|| Self { platform, key: Some(id.to_owned()) })
    }
    fn short(platform: Platform, token: &str) -> Option<Self> {
        valid_id(token).then_some(Self { platform, key: None })
    }
}

pub fn plain_http(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
}

pub fn is_short_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    ["b23.tv", "bili2233.cn"].iter().any(|rule| host == *rule || host.ends_with(&format!(".{rule}")))
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        && id != "."
        && id != ".."
}

fn number(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

fn video_id(id: &str) -> Option<(Option<String>, Option<u64>)> {
    if !id.is_ascii() || id.len() < 3 { return None; }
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
    if let Some(rest) = lower.strip_prefix("ep") {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return rest.parse::<u64>().ok().filter(|id| *id > 0).map(|ep| (Some(ep), None));
        }
    }
    if let Some(rest) = lower.strip_prefix("ss") {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            return rest.parse::<u64>().ok().filter(|id| *id > 0).map(|ss| (None, Some(ss)));
        }
    }
    None
}

fn page_of(url: &Url) -> u32 {
    url.query_pairs().find(|(k, _)| k == "p")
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
    pub fn route_key(&self) -> String {
        if let Some(ep) = self.ep { return format!("ep{ep}"); }
        if let Some(season) = self.season { return format!("ss{season}"); }
        let id = self.bvid.clone().unwrap_or_else(|| format!("av{}", self.aid.unwrap_or_default()));
        format!("{id}.{}", self.page.max(1))
    }
}

pub fn reference(url: &Url) -> Option<VideoRef> {
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if host != "bilibili.com" && !host.ends_with(".bilibili.com") { return None; }
    let page = page_of(url);
    let segments = url.path_segments()?.collect::<Vec<_>>();
    if let Some(index) = segments.iter().position(|s| s.eq_ignore_ascii_case("video")) {
        if let Some(id) = segments.get(index + 1) {
            if let Some((bvid, aid)) = video_id(id) {
                return Some(VideoRef { bvid, aid, page, ep: None, season: None });
            }
        }
    }
    if let Some(index) = segments.iter().position(|s| s.eq_ignore_ascii_case("bangumi"))
        && segments.get(index + 1).is_some_and(|s| s.eq_ignore_ascii_case("play"))
        && let Some(id) = segments.get(index + 2)
        && let Some((ep, season)) = bangumi_id(id)
    {
        return Some(VideoRef { bvid: None, aid: None, page, ep, season });
    }
    let query = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v);
    if let Some(id) = query("bvid") {
        if let Some((bvid, aid)) = video_id(&id) {
            return Some(VideoRef { bvid, aid, page, ep: None, season: None });
        }
    }
    if let Some(aid) = query("aid").and_then(|v| v.parse::<u64>().ok()) {
        return Some(VideoRef { bvid: None, aid: Some(aid), page, ep: None, season: None });
    }
    if let Some(ep) = query("ep_id").or_else(|| query("episode_id")).and_then(|v| v.parse::<u64>().ok()).filter(|id| *id > 0) {
        return Some(VideoRef { bvid: None, aid: None, page, ep: Some(ep), season: None });
    }
    if let Some(season) = query("season_id").and_then(|v| v.parse::<u64>().ok()).filter(|id| *id > 0) {
        return Some(VideoRef { bvid: None, aid: None, page, ep: None, season: Some(season) });
    }
    None
}

pub fn token_ref(token: &str, page: u32) -> Option<VideoRef> {
    if let Some((bvid, aid)) = video_id(token) {
        return Some(VideoRef { bvid, aid, page, ep: None, season: None });
    }
    let (ep, season) = bangumi_id(token)?;
    Some(VideoRef { bvid: None, aid: None, page, ep, season })
}

pub fn weibo_video(id: &str) -> Option<Route> {
    let (tag, value) = id.split_once(':')?;
    (number(tag) && valid_id(value)).then(|| Route { platform: Platform::Weibo, key: Some(id.to_owned()) })
}

fn youtube(id: &str) -> Option<Route> {
    (id.len() == 11).then(|| Route::new(Platform::Youtube, id)).flatten()
}

pub fn route(url: &Url) -> Option<Route> {
    use Platform::*;
    if !plain_http(url) { return None; }
    let host = url.host_str()?.trim_end_matches('.');
    let on = |domain: &str| host == domain || host.strip_suffix(domain).is_some_and(|p| p.ends_with('.'));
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
        ["video", id] | ["share", "video", id] if (on("douyin.com") || on("iesdouyin.com")) && number(id) => Route::new(Douyin, id),
        ["short-video" | "f", id] | ["fw", "photo" | "long-video", id] if on("kuaishou.com") || on("kuaishou.cn") || on("chenzhongtech.com") => Route::new(Kuaishou, id),
        ["explore", id] | ["discovery", "item", id] | ["user", "profile", _, id] if (on("xiaohongshu.com") || on("xhs.cn")) && id.bytes().all(|b| b.is_ascii_hexdigit()) => Route::new(Xiaohongshu, id),
        ["detail" | "status", id] if on("weibo.com") || on("weibo.cn") => Route::new(Weibo, id),
        ["tv", "show" | "v", id] if on("weibo.com") => weibo_video(id),
        ["show"] if host == "video.weibo.com" => weibo_video(&query("fid")?),
        [user, id] if on("weibo.com") && number(user) => Route::new(Weibo, id),
        [id] | ["video" | "i", id] if on("ixigua.com") && number(id) => Route::new(Xigua, id),
        ["v", id] if on("acfun.cn") && id.strip_prefix("ac").is_some_and(number) => Route::new(Acfun, id),
        ["v", id] if on("acfun.cn") && id.strip_prefix("ac").and_then(|i| i.split_once('_')).is_some_and(|(a, b)| number(a) && number(b)) => Route::new(Acfun, id),
        ["watch"] if on("youtube.com") || on("youtube-nocookie.com") => youtube(&query("v")?),
        ["shorts" | "embed" | "live" | "v", id] if on("youtube.com") || on("youtube-nocookie.com") => youtube(id),
        [id] if host == "youtu.be" => youtube(id),
        [user, "video", id] if on("tiktok.com") && user.starts_with('@') && number(id) => Route::new(Tiktok, id),
        ["embed" | "v", id] | ["embed", "v2", id] | ["share", "video", id] if on("tiktok.com") && number(id) => Route::new(Tiktok, id),
        ["t", token] if on("tiktok.com") => Route::short(Tiktok, token),
        ["reel" | "reels" | "p" | "tv", id] | [_, "reel" | "p", id] if on("instagram.com") => Route::new(Instagram, id),
        ["i", "web", "status", id, ..] | [_, "status" | "statuses", id, ..] if (on("x.com") || on("twitter.com")) && number(id) => Route::new(Twitter, id),
        ["watch" | "video.php"] if on("facebook.com") => Route::new(Facebook, &query("v").or_else(|| query("video_id"))?),
        ["reel" | "videos", id] | [_, "videos", id] | [_, "videos", _, id] if on("facebook.com") && number(id) => Route::new(Facebook, id),
        ["share", "v" | "r", token] if on("facebook.com") => Route::short(Facebook, token),
        [id] | ["video", id] | [id, _] if on("vimeo.com") && number(id) => Route::new(Vimeo, id),
        ["video", id] | ["embed" | "crawler", "video", id] if on("dailymotion.com") => Route::new(Dailymotion, id.split('_').next()?),
        [id] if host == "dai.ly" => Route::new(Dailymotion, id),
        ["r" | "user", _, "comments", id, ..] | ["comments", id, ..] if on("reddit.com") => Route::new(Reddit, id),
        ["r" | "user", _, "s", token] if on("reddit.com") => Route::short(Reddit, token),
        ["profile", actor, "post", id] if host == "bsky.app" && !actor.is_empty() && actor.len() <= 253 && valid_id(id) => Some(Route { platform: Bluesky, key: Some(format!("{actor}/{id}")) }),
        ["videos", id] if on("twitch.tv") && number(id) => Route::new(Twitch, id),
        ["clip", id] | [_, "clip", id] if on("twitch.tv") => Route::new(Twitch, id),
        ["embed"] if host == "clips.twitch.tv" => Route::new(Twitch, &query("clip")?),
        [id] if host == "clips.twitch.tv" => Route::new(Twitch, id),
        ["watch" | "shorts", id] if on("nicovideo.jp") => Route::new(Niconico, id),
        [id] if host == "nico.ms" && id.strip_prefix("sm").is_some_and(number) => Route::short(Niconico, id),
        [id] | ["e" | "s", id] if host == "streamable.com" && id.len() <= 12 && id.bytes().all(|b| b.is_ascii_alphanumeric())
            && !matches!(*id, "login" | "signup" | "pricing" | "features" | "dashboard" | "privacy" | "terms" | "upload" | "about" | "blog") => Route::new(Streamable, id),
        ["share" | "embed", id] if on("loom.com") && id.len() == 32 => Route::new(Loom, id),
        ["spotlight", id] | ["add", _, "spotlight", id] if on("snapchat.com") => Route::new(Snapchat, id),
        _ => None,
    }
}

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

pub fn normalize(platform: Platform, id: &str, url: &mut Url) -> bool {
    let _ = url.set_scheme("https");
    url.set_fragment(None);
    let (host, path) = match platform {
        Platform::Bilibili => {
            let (video, page) = match id.rsplit_once('.') {
                Some((video, page)) if page.bytes().all(|b| b.is_ascii_digit()) => (video, page.parse::<u32>().unwrap_or(1)),
                _ => (id, 1),
            };
            url.set_query(None);
            if let Some(ep) = video.strip_prefix("ep").filter(|rest| rest.bytes().all(|b| b.is_ascii_digit())) {
                ("www.bilibili.com", format!("/bangumi/play/ep{ep}"))
            } else if let Some(season) = video.strip_prefix("ss").filter(|rest| rest.bytes().all(|b| b.is_ascii_digit())) {
                ("www.bilibili.com", format!("/bangumi/play/ss{season}"))
            } else {
                if page > 1 { url.query_pairs_mut().append_pair("p", &page.to_string()); }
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
        Platform::Acfun => ("www.acfun.cn", format!("/v/{id}")),
        Platform::Tiktok if !url.path().starts_with("/@") => ("www.tiktok.com", format!("/embed/{id}")),
        Platform::Facebook if !url.path().trim_start_matches('/').starts_with("reel/") => {
            url.query_pairs_mut().clear().append_pair("v", id);
            ("www.facebook.com", "/watch/".to_owned())
        }
        Platform::Dailymotion => ("www.dailymotion.com", format!("/video/{id}")),
        Platform::Snapchat => ("www.snapchat.com", format!("/spotlight/{id}")),
        _ => return true,
    };
    if url.set_host(Some(host)).is_err() { return false; }
    url.set_path(&path);
    true
}
