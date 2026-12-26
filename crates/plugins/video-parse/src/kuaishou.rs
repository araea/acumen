//! 快手移动分享页自带的 INIT_STATE。`mainMvUrls` 是 CDN 镜像，不是分片。

use super::{API_TIMEOUT, Source, Variant, VariantBody, egress, page_state};
use anyhow::{Result, anyhow};
use serde_json::Value;
use url::Url;

pub(super) const UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

pub(super) async fn parse(
    network: egress::Network,
    url: &Url,
    warmed: Option<reqwest::Response>,
) -> Result<Source> {
    let response = match warmed {
        Some(response) => response,
        None => egress::page(network, &page_url(url), UA, API_TIMEOUT).await?,
    };
    let response = if response.url().path().starts_with("/fw/long-video/") {
        let mut url = response.url().clone();
        url.set_path(&url.path().replacen("/fw/long-video/", "/fw/photo/", 1));
        egress::page(network, &url, UA, API_TIMEOUT).await?
    } else {
        response
    };
    let html = egress::html(response).await?;
    from_html(&html).ok_or_else(|| anyhow!("快手页面未提供公开视频（图集不取片）"))
}

fn from_html(html: &str) -> Option<Source> {
    let state = page_state(html, "window.INIT_STATE")?;
    let photo = state.as_object()?.values().find_map(|entry| {
        (entry.get("result")?.as_u64()? == 1)
            .then(|| entry.get("photo"))
            .flatten()
    })?;
    let urls = photo
        .get("mainMvUrls")?
        .as_array()?
        .iter()
        .filter_map(|entry| entry.get("url")?.as_str())
        .filter(|url| Url::parse(url).is_ok_and(|url| egress::public_shape(&url)))
        .take(4)
        .map(|s| vec![s.to_owned()])
        .collect::<Vec<_>>();
    if urls.is_empty() {
        return None;
    }
    Some(Source {
        title: photo
            .get("caption")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        duration: photo
            .get("duration")
            .and_then(Value::as_u64)
            .map(|ms| ms.div_ceil(1000)),
        ua: UA,
        referer: Some("https://www.kuaishou.com/"),
        variants: vec![Variant {
            note: "原画".to_owned(),
            body: VariantBody::Direct { mirrors: urls },
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_public_video_and_preserves_mirror_boundaries() {
        let html = r#"<script>window.INIT_STATE = {"photo":{"result":1,"photo":{"caption":"含 } 的标题","duration":12345,"mainMvUrls":[{"url":"https://one.example/a.mp4"},{"url":"https://two.example/b.mp4"}]}}};</script>"#;
        let video = from_html(html).unwrap();
        assert_eq!(video.duration, Some(13));
        assert_eq!(video.title, "含 } 的标题");
        assert_eq!(video.variants.len(), 1);
        match &video.variants[0].body {
            VariantBody::Direct { mirrors } => {
                assert_eq!(mirrors.len(), 2);
                assert!(mirrors.iter().all(|urls| urls.len() == 1));
            }
            _ => panic!("快手应走直链"),
        }
        assert!(from_html(&html.replace("mainMvUrls", "coverUrls")).is_none());
    }
}

fn page_url(url: &Url) -> Url {
    if let Ok(base) =
        std::env::var("ACUMEN_KUAISHOU_BASE").or_else(|_| std::env::var("ACUMEN2_KUAISHOU_BASE"))
    {
        if let Ok(mut out) = Url::parse(base.trim()) {
            out.set_path(url.path());
            out.set_query(url.query());
            return out;
        }
    }
    url.clone()
}
