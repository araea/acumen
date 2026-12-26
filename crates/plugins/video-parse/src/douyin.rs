//! 抖音落地页里的公开 `_ROUTER_DATA`。CDN 的 url_list 是镜像，逐条择一而不是拼接。

use super::{API_TIMEOUT, Source, Variant, VariantBody, egress, page_state};
use anyhow::{Result, anyhow};
use serde_json::Value;
use url::Url;

pub(super) const UA: &str = super::bilibili::UA;

pub(super) async fn parse(
    network: egress::Network,
    url: &Url,
    warmed: Option<reqwest::Response>,
) -> Result<Source> {
    let response = match warmed {
        Some(response) => response,
        None => egress::page(network, &page_url(url), UA, API_TIMEOUT).await?,
    };
    let html = egress::html(response).await?;
    from_html(&html).ok_or_else(|| anyhow!("抖音页面未提供公开视频（图集与直播不取片）"))
}

fn from_html(html: &str) -> Option<Source> {
    let data = page_state(html, "_ROUTER_DATA")?;
    let item = data
        .get("loaderData")?
        .as_object()?
        .values()
        .find_map(|page| {
            let item = page.pointer("/videoInfoRes/item_list/0")?;
            item.pointer("/video/play_addr")?;
            Some(item)
        })?;
    // 视频型封面不是图集成品。
    if item
        .get("images")
        .and_then(Value::as_array)
        .is_some_and(|images| !images.is_empty())
    {
        return None;
    }
    let play = item.pointer("/video/play_addr")?;
    let mut mirrors = play
        .get("url_list")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|url| Url::parse(url).is_ok_and(|url| egress::public_shape(&url)))
        .take(4)
        .map(|url| vec![url.to_owned()])
        .collect::<Vec<_>>();
    if mirrors.is_empty() {
        let uri = play.get("uri")?.as_str().filter(|uri| !uri.is_empty())?;
        let mut url = Url::parse("https://www.douyin.com/aweme/v1/play/").ok()?;
        url.query_pairs_mut().append_pair("uri", uri);
        mirrors.push(vec![url.into()]);
    }
    Some(Source {
        title: item
            .get("desc")
            .and_then(Value::as_str)
            .unwrap_or_default()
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
}

fn page_url(url: &Url) -> Url {
    if let Ok(base) =
        std::env::var("ACUMEN_DOUYIN_BASE").or_else(|_| std::env::var("ACUMEN2_DOUYIN_BASE"))
    {
        if let Ok(mut out) = Url::parse(base.trim()) {
            out.set_path(url.path());
            out.set_query(url.query());
            return out;
        }
    }
    url.clone()
}
