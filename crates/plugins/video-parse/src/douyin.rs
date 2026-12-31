//! 抖音公开视频作品：移动分享页 SSR `_ROUTER_DATA` → 无水印 play 直链。
//!
//! 2026 年起桌面 `www.douyin.com/video/<id>` 只返回 JS 挑战壳（无作品数据，且对
//! 桌面 UA 的 iesdouyin 分享页会 302 到该壳页）；成熟开源方案统一走移动 UA +
//! `www.iesdouyin.com/share/video/<id>/`（或 `m.douyin.com` 同路径镜像）读取
//! `videoInfoRes.item_list[0]`，再把 `playwm` 改写为 `play` 去掉水印。
//! CDN 的 `url_list` 是镜像，逐条择一而不是拼接。

use super::{API_TIMEOUT, Source, Variant, VariantBody, egress, page_state};
use anyhow::{Result, anyhow};
use serde_json::Value;
use url::Url;

/// 移动端 UA：桌面 UA 访问分享页会被重定向到 JS 挑战壳，拿不到 `_ROUTER_DATA`。
pub(super) const UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";
const SHARE_BASE: &str = "https://www.iesdouyin.com";
const MIRROR_SHARE_BASE: &str = "https://m.douyin.com";

enum ParseFailure {
    /// 作品本身不可见（图集、直播、已删除、区域/审核过滤）：换镜像重试无意义。
    Unavailable(String),
    /// 页面结构不匹配（例如命中了 JS 挑战壳）：值得换分享页地址重试。
    NoData(String),
}

pub(super) async fn parse(
    network: egress::Network,
    url: &Url,
    warmed: Option<reqwest::Response>,
    prefer_quality: u32,
) -> Result<Source> {
    let id = aweme_id(url).ok_or_else(|| anyhow!("抖音链接缺少作品号"))?;
    let candidates = page_candidates(url, &id);
    let mut last_error = String::new();
    let mut warmed_key: Option<String> = None;
    if let Some(response) = warmed {
        let final_url = response.url().clone();
        match egress::html(response).await {
            Ok(html) => match parse_html(&html, prefer_quality) {
                Ok(source) => return Ok(source),
                Err(ParseFailure::Unavailable(message)) => return Err(anyhow!(message)),
                Err(ParseFailure::NoData(message)) => {
                    warmed_key = Some(page_key(&final_url));
                    last_error = message;
                }
            },
            Err(error) => last_error = format!("{error:#}"),
        }
    }
    for candidate in &candidates {
        if warmed_key.as_deref() == Some(page_key(candidate).as_str()) {
            continue;
        }
        let response = match egress::page(network, candidate, UA, API_TIMEOUT).await {
            Ok(response) => response,
            Err(error) => {
                last_error = format!("{error:#}");
                continue;
            }
        };
        let html = match egress::html(response).await {
            Ok(html) => html,
            Err(error) => {
                last_error = format!("{error:#}");
                continue;
            }
        };
        match parse_html(&html, prefer_quality) {
            Ok(source) => return Ok(source),
            Err(ParseFailure::Unavailable(message)) => return Err(anyhow!(message)),
            Err(ParseFailure::NoData(message)) => last_error = message,
        }
    }
    Err(anyhow!(if last_error.is_empty() {
        "抖音页面未提供公开视频（图集与直播不取片）".to_string()
    } else {
        last_error
    }))
}

#[cfg(test)]
fn from_html(html: &str) -> Option<Source> {
    parse_html(html, 64).ok()
}

fn parse_html(html: &str, prefer_quality: u32) -> std::result::Result<Source, ParseFailure> {
    let data = page_state(html, "_ROUTER_DATA").ok_or_else(|| {
        ParseFailure::NoData("抖音页面没有作品数据（可能触发了人机校验或页面结构变更）".into())
    })?;
    let loader = data
        .get("loaderData")
        .and_then(Value::as_object)
        .ok_or_else(|| ParseFailure::NoData("抖音页面缺少 loaderData".into()))?;
    let mut filter_reason: Option<String> = None;
    for page in loader.values() {
        let Some(res) = page.get("videoInfoRes") else {
            continue;
        };
        if let Some(reasons) = filter_reasons(res) {
            filter_reason = Some(reasons);
        }
        let Some(item) = res
            .get("item_list")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
        else {
            continue;
        };
        // 图集/图片笔记不能当视频下发。
        if item
            .get("images")
            .and_then(Value::as_array)
            .is_some_and(|images| !images.is_empty())
        {
            return Err(ParseFailure::Unavailable(
                "抖音图集作品不取片（仅支持视频作品）".into(),
            ));
        }
        return source_from_item(item, prefer_quality).ok_or_else(|| {
            ParseFailure::NoData("抖音页面缺少可用的视频播放地址（可能是直播或非视频作品）".into())
        });
    }
    Err(match filter_reason {
        Some(reason) => ParseFailure::Unavailable(format!("抖音作品当前不可见（{reason}）")),
        None => ParseFailure::NoData("抖音页面未提供公开视频（图集与直播不取片）".into()),
    })
}

fn filter_reasons(res: &Value) -> Option<String> {
    let reasons: Vec<String> = res
        .get("filter_list")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|entry| entry.get("filter_reason").and_then(Value::as_str))
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(str::to_string)
        .collect();
    if reasons.is_empty() {
        return None;
    }
    let joined = reasons.join("；");
    if joined.contains("SYSTEM_ITEM_NOT_EXIST") {
        Some("作品不存在或已删除".into())
    } else {
        Some(format!("作品受限：{joined}"))
    }
}

fn source_from_item(item: &Value, prefer_quality: u32) -> Option<Source> {
    if item
        .get("images")
        .and_then(Value::as_array)
        .is_some_and(|images| !images.is_empty())
    {
        return None;
    }
    let video = item.get("video")?;
    let mut urls: Vec<String> = Vec::new();
    let mut push = |url: String| {
        if !urls.contains(&url) {
            urls.push(url);
        }
    };
    for field in ["play_addr", "play_addr_h264", "play_addr_265"] {
        let Some(addr) = video.get(field) else {
            continue;
        };
        for raw in addr
            .get("url_list")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(clean) = clean_play_url(raw) {
                push(clean);
            }
        }
    }
    // SSR 偶尔只给 uri 不给 url_list；按成熟方案直接拼官方 play 端点，而不是失效的
    // `www.douyin.com/aweme/v1/play/?uri=` 旧写法。
    let primary = video
        .get("play_addr")
        .or_else(|| video.get("play_addr_h264"))
        .or_else(|| video.get("play_addr_265"));
    let uri = primary
        .and_then(|addr| addr.get("uri"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|uri| !uri.is_empty());
    if let Some(uri) = uri {
        let ratio = target_ratio(prefer_quality);
        for host in [
            "https://aweme.snssdk.com/aweme/v1/play/",
            "https://www.iesdouyin.com/aweme/v1/play/",
        ] {
            if let Ok(mut url) = Url::parse(host) {
                url.query_pairs_mut()
                    .append_pair("video_id", uri)
                    .append_pair("ratio", ratio)
                    .append_pair("line", "0");
                push(url.to_string());
            }
        }
    }
    if urls.is_empty() {
        return None;
    }
    let mirrors = urls.into_iter().take(6).map(|url| vec![url]).collect();
    Some(Source {
        title: item
            .get("desc")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned(),
        duration: item
            .get("duration")
            .or_else(|| item.pointer("/video/duration"))
            .and_then(Value::as_u64)
            .map(|ms| ms.div_ceil(1000)),
        ua: UA,
        referer: Some("https://www.douyin.com/"),
        variants: vec![Variant {
            note: "原画".to_owned(),
            body: VariantBody::Direct { mirrors },
        }],
    })
}

/// 去掉水印：`/aweme/v1/playwm/` → `/aweme/v1/play/`（query 原样保留，含服务端推荐清晰度）。
fn clean_play_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let mut parsed = Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let path = parsed.path().to_string();
    if path.contains("/playwm/") {
        parsed.set_path(&path.replace("/playwm/", "/play/"));
    } else if let Some(prefix) = path.strip_suffix("/playwm") {
        parsed.set_path(&format!("{prefix}/play"));
    }
    if !egress::public_shape(&parsed) {
        return None;
    }
    Some(parsed.to_string())
}

fn target_ratio(prefer_quality: u32) -> &'static str {
    match prefer_quality {
        0..=16 => "540p",
        17..=74 => "720p",
        _ => "1080p",
    }
}

fn aweme_id(url: &Url) -> Option<String> {
    if let Some(route) = crate::links::route(url)
        && route.platform == crate::links::Platform::Douyin
        && let Some(key) = route.key
    {
        return Some(key);
    }
    url.path_segments()?
        .rev()
        .find(|segment| segment.len() >= 6 && segment.bytes().all(|byte| byte.is_ascii_digit()))
        .map(str::to_string)
}

fn page_candidates(url: &Url, id: &str) -> Vec<Url> {
    let mut out: Vec<Url> = Vec::new();
    let mut push = |mut candidate: Url| {
        candidate.set_fragment(None);
        if !out
            .iter()
            .any(|seen| page_key(seen) == page_key(&candidate))
        {
            out.push(candidate);
        }
    };
    if let Ok(base) = std::env::var("ACUMEN_DOUYIN_BASE")
        && let Ok(base) = Url::parse(base.trim())
    {
        // 本地出网闸/离屏桩：优先真实分享页路径，同时保留原路径兼容只实现 /video/<id> 的桩。
        if let Some(candidate) = with_origin(&base, &format!("/share/video/{id}/"), None) {
            push(candidate);
        }
        if let Some(candidate) = with_origin(&base, url.path(), url.query()) {
            push(candidate);
        }
        return out;
    }
    if let Ok(candidate) = Url::parse(&format!("{SHARE_BASE}/share/video/{id}/")) {
        push(candidate);
    }
    if let Ok(candidate) = Url::parse(&format!("{MIRROR_SHARE_BASE}/share/video/{id}/")) {
        push(candidate);
    }
    out
}

fn with_origin(base: &Url, path: &str, query: Option<&str>) -> Option<Url> {
    let mut out = base.clone();
    out.set_path(path);
    out.set_query(query);
    Some(out)
}

/// 用于跳过重复请求的页面身份：忽略 query 与末尾斜杠。
fn page_key(url: &Url) -> String {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let path = url.path().trim_end_matches('/');
    format!("{host}{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_data_survives_braces_and_uses_alternate_urls_as_mirrors() {
        let html = r#"<script>window._ROUTER_DATA = {"loaderData":{"video_(abc)/page":{"videoInfoRes":{"item_list":[{"desc":"花括号 } 与 { 混排","video":{"play_addr":{"url_list":["https://one.example/video.mp4","https://two.example/video.mp4"]}}}]}}}};</script>"#;
        let source = from_html(html).unwrap();
        assert_eq!(source.title, "花括号 } 与 { 混排");
        assert_eq!(source.variants.len(), 1);
        match &source.variants[0].body {
            VariantBody::Direct { mirrors } => assert_eq!(
                mirrors,
                &[
                    vec!["https://one.example/video.mp4"],
                    vec!["https://two.example/video.mp4"]
                ]
            ),
            _ => panic!("抖音应走直链"),
        }
        assert!(from_html("<html><body>普通页面</body></html>").is_none());
    }

    #[test]
    fn playwm_is_rewritten_to_watermark_free_play_and_uri_fallback_is_valid() {
        let html = r#"<script>window._ROUTER_DATA = {"loaderData":{"video_(id)/page":{"videoInfoRes":{"item_list":[{"desc":"无水印","duration":12345,"video":{"play_addr":{"uri":"v0200fg","url_list":["https://aweme.snssdk.com/aweme/v1/playwm/?video_id=v0200fg&ratio=720p&line=0"]}}}]}}}};</script>"#;
        let source = from_html(html).unwrap();
        assert_eq!(source.duration, Some(13));
        match &source.variants[0].body {
            VariantBody::Direct { mirrors } => {
                assert_eq!(
                    mirrors[0],
                    vec![
                        "https://aweme.snssdk.com/aweme/v1/play/?video_id=v0200fg&ratio=720p&line=0"
                    ]
                );
                // 由 uri 生成的 aweme.snssdk.com play 地址与改写后的 url_list 完全相同，自动去重；
                // 剩余 iesdouyin 镜像继续保留。
                assert_eq!(mirrors.len(), 2, "clean url_list + deduped uri mirrors");
                assert!(
                    mirrors
                        .iter()
                        .all(|m| m.len() == 1 && m[0].contains("/aweme/v1/play/?video_id=v0200fg"))
                );
                assert!(mirrors.iter().all(|m| m[0].contains("ratio=720p")));
            }
            _ => panic!("抖音应走直链"),
        }

        // url_list 为空时只保留由 uri 生成的两条官方 play 镜像，且不再出现旧版 ?uri= 写法。
        let only_uri = r#"<script>window._ROUTER_DATA = {"loaderData":{"video_(id)/page":{"videoInfoRes":{"item_list":[{"desc":"仅uri","video":{"play_addr":{"uri":"v0200fg","url_list":[]}}}]}}}};</script>"#;
        let source = from_html(only_uri).unwrap();
        match &source.variants[0].body {
            VariantBody::Direct { mirrors } => {
                assert_eq!(mirrors.len(), 2);
                assert!(mirrors.iter().all(|m| m[0].contains("video_id=v0200fg")));
                assert!(
                    mirrors
                        .iter()
                        .all(|m| !m[0].contains("www.douyin.com/aweme/v1/play/?uri="))
                );
            }
            _ => panic!("抖音应走直链"),
        }
    }

    #[test]
    fn image_posts_and_filtered_items_report_clear_errors() {
        let images = r#"<script>window._ROUTER_DATA = {"loaderData":{"note_(id)/page":{"videoInfoRes":{"item_list":[{"desc":"图集","images":[{"url_list":["https://p.example/a.jpg"]}],"video":{}}]}}}};</script>"#;
        assert!(
            matches!(parse_html(images, 64), Err(ParseFailure::Unavailable(msg)) if msg.contains("图集"))
        );

        let filtered = r#"<script>window._ROUTER_DATA = {"loaderData":{"video_(id)/page":{"videoInfoRes":{"item_list":[],"filter_list":[{"filter_reason":"SYSTEM_ITEM_NOT_EXIST"}]}}}};</script>"#;
        assert!(
            matches!(parse_html(filtered, 64), Err(ParseFailure::Unavailable(msg)) if msg.contains("不存在或已删除"))
        );

        let challenge = "<html><body><script>var glb;(glb=window)._$jsvmprt=function(){}</script></body></html>";
        assert!(matches!(
            parse_html(challenge, 64),
            Err(ParseFailure::NoData(_))
        ));
    }

    #[test]
    fn page_state_skips_unrelated_marker_mentions() {
        let html = r#"<script>const name = "_ROUTER_DATA";</script><script>window._ROUTER_DATA = {"loaderData":{}};</script>"#;
        let data = page_state(html, "_ROUTER_DATA").expect("router data");
        assert!(data.get("loaderData").is_some());
    }

    #[test]
    fn aweme_ids_and_share_page_candidates_are_normalized() {
        let direct = Url::parse(
            "https://www.douyin.com/video/7464115130314394940?previous_page=app_code_link",
        )
        .unwrap();
        assert_eq!(aweme_id(&direct).as_deref(), Some("7464115130314394940"));
        let share = Url::parse(
            "https://www.iesdouyin.com/share/video/7464115130314394940/?region=CN&mid=1",
        )
        .unwrap();
        assert_eq!(aweme_id(&share).as_deref(), Some("7464115130314394940"));
        let candidates = page_candidates(&direct, "7464115130314394940");
        assert_eq!(
            candidates[0].as_str(),
            "https://www.iesdouyin.com/share/video/7464115130314394940/"
        );
        assert_eq!(candidates[1].host_str(), Some("m.douyin.com"));
        assert_eq!(
            page_key(&share),
            "www.iesdouyin.com/share/video/7464115130314394940"
        );
    }

    #[test]
    fn quality_ratio_mapping_matches_platform_scale() {
        assert_eq!(target_ratio(16), "540p");
        assert_eq!(target_ratio(64), "720p");
        assert_eq!(target_ratio(1080), "1080p");
    }
}
