//! 今日头条移动端 SSR `RENDER_DATA` + 字节 VOD `GetPlayInfo`。
//! 视频页不用登录：移动端页面给 `playAuthTokenV2`，解码出官方 VOD 签名请求，
//! 返回 360p–1080p 的 MP4 直链/备份镜像；文章、图集与微头条没有视频凭证会被拒绝。

use super::{API_TIMEOUT, Source, Variant, VariantBody, egress};
use anyhow::{Result, anyhow, bail};
use base64::Engine as _;
use serde_json::Value;
use url::Url;

pub(super) const UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";

pub(super) async fn parse(
    network: egress::Network,
    url: &Url,
    warmed: Option<reqwest::Response>,
    prefer_quality: u32,
) -> Result<Source> {
    let response = match warmed {
        Some(response) => response,
        None => egress::page(network, &page_url(url), UA, API_TIMEOUT).await?,
    };
    let html = egress::html(response).await?;
    let page =
        parse_page(&html).ok_or_else(|| anyhow!("今日头条页面不是视频（文章与图集不取片）"))?;
    let mut variants = initial_video_variants(&html);
    if variants.is_empty() {
        let token = page
            .token
            .as_deref()
            .ok_or_else(|| anyhow!("今日头条页面缺少播放凭证"))?;
        let info = fetch_play_info(network, token).await?;
        variants = play_info_variants(&info);
    }
    if variants.is_empty() {
        bail!("今日头条 VOD 没有返回可播放的视频地址");
    }
    let target_height = match prefer_quality {
        0..=16 => 360,
        17..=32 => 480,
        33..=74 => 720,
        _ => 1080,
    };
    let variants = rank_variants(variants, target_height);
    Ok(Source {
        title: page.title,
        duration: page.duration,
        ua: UA,
        referer: Some("https://m.toutiao.com/"),
        variants,
    })
}

struct PageData {
    title: String,
    duration: Option<u64>,
    token: Option<String>,
}

fn parse_page(html: &str) -> Option<PageData> {
    let root = render_data(html)?;
    let article = root.get("articleInfo");
    let initial = root
        .pointer("/data/initialVideo")
        .or_else(|| root.get("initialVideo"));
    if article.is_none() && initial.is_none() {
        return None;
    }
    let title = article
        .and_then(|a| a.get("title"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| initial.and_then(|v| v.get("title")).and_then(Value::as_str))
        .or_else(|| {
            root.pointer("/seoTDK/title")
                .and_then(Value::as_str)
                .map(str::trim)
        })
        .map(|s| s.trim_end_matches(" - 今日头条").trim().to_string())
        .unwrap_or_default();
    let duration = article
        .and_then(|a| a.get("videoDuration"))
        .and_then(numberish)
        .or_else(|| {
            initial
                .and_then(|v| v.pointer("/videoPlayInfo/video_duration"))
                .and_then(numberish)
        })
        .or_else(|| {
            article
                .and_then(|a| a.pointer("/videoPlayInfo/video_duration"))
                .and_then(numberish)
        });
    let token = article
        .and_then(|a| a.get("playAuthTokenV2"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| {
            article
                .and_then(|a| a.get("content"))
                .and_then(Value::as_str)
                .and_then(extract_data_token)
        })
        .or_else(|| extract_data_token(html));
    Some(PageData {
        title,
        duration,
        token,
    })
}

fn numberish(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| {
            value
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(|n| n.ceil() as u64)
        })
        .or_else(|| {
            value
                .as_str()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map(|n| n.ceil() as u64)
        })
}

/// RENDER_DATA 是 `<script id="RENDER_DATA" type="application/json">` 里的百分号编码 JSON。
fn render_data(html: &str) -> Option<Value> {
    let start = html.find("id=\"RENDER_DATA\"")?;
    let open = html[start..].find('>')? + start + 1;
    let end = html[open..].find("</script>")? + open;
    let body = html[open..end].trim();
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        return Some(value);
    }
    serde_json::from_str::<Value>(&percent_decode(body)).ok()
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

fn extract_data_token(text: &str) -> Option<String> {
    let marker = "data-token=";
    let index = text.find(marker)?;
    let rest = &text[index + marker.len()..];
    let quote = rest.chars().next().filter(|c| *c == '\'' || *c == '"')?;
    let rest = &rest[quote.len_utf8()..];
    let end = rest.find(quote)?;
    let token = rest[..end].trim();
    (!token.is_empty()).then(|| token.to_string())
}

fn initial_video_variants(html: &str) -> Vec<Variant> {
    let Some(root) = render_data(html) else {
        return Vec::new();
    };
    let Some(initial) = root
        .pointer("/data/initialVideo")
        .or_else(|| root.get("initialVideo"))
    else {
        return Vec::new();
    };
    let Some(list) = initial.pointer("/videoPlayInfo/video_list") else {
        return Vec::new();
    };
    let entries: Vec<&Value> = match list {
        Value::Array(items) => items.iter().collect(),
        Value::Object(map) => map.values().collect(),
        _ => Vec::new(),
    };
    let mut ranked: Vec<(u64, u64, Variant)> = Vec::new();
    for entry in entries {
        let mut mirrors = Vec::new();
        for key in ["main_url", "backup_url_1", "backup_url_2", "backup_url_3"] {
            let Some(raw) = entry.get(key).and_then(Value::as_str) else {
                continue;
            };
            if let Ok(parsed) = Url::parse(raw) {
                if egress::public_shape(&parsed) {
                    mirrors.push(vec![raw.to_string()]);
                }
            }
        }
        if mirrors.is_empty() {
            continue;
        }
        let meta = entry.get("video_meta");
        let height = meta
            .and_then(|m| m.get("vheight"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let bitrate = meta
            .and_then(|m| m.get("real_bitrate"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let definition = meta
            .and_then(|m| m.get("definition"))
            .and_then(Value::as_str)
            .unwrap_or("原画");
        ranked.push((
            height,
            bitrate,
            Variant {
                note: definition.to_owned(),
                body: VariantBody::Direct { mirrors },
            },
        ));
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    ranked.into_iter().map(|(_, _, variant)| variant).collect()
}

async fn fetch_play_info(network: egress::Network, token: &str) -> Result<Value> {
    let raw = token.trim();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(raw))
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(raw))
        .map_err(|_| anyhow!("今日头条播放凭证无效"))?;
    let query = match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => value
            .get("GetPlayInfoToken")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("今日头条播放凭证缺少 GetPlayInfoToken"))?,
        Err(_) => String::from_utf8(bytes).map_err(|_| anyhow!("今日头条播放凭证无效"))?,
    };
    let base = match std::env::var("ACUMEN_TOUTIAO_VOD_BASE")
        .or_else(|_| std::env::var("ACUMEN2_TOUTIAO_VOD_BASE"))
    {
        Ok(value) if !value.trim().is_empty() => value,
        _ => "https://vod.bytedanceapi.com/".to_owned(),
    };
    let base = base.trim();
    let url = Url::parse(&format!(
        "{base}{}?{query}",
        if base.ends_with('/') { "" } else { "/" }
    ))
    .map_err(|_| anyhow!("今日头条 VOD 地址无效"))?;
    if !egress::public_shape(&url) {
        bail!("今日头条 VOD 地址不受支持");
    }
    let response = network
        .client()
        .get(url)
        .header(reqwest::header::USER_AGENT, UA)
        .header(reqwest::header::REFERER, "https://m.toutiao.com/")
        .header(reqwest::header::ACCEPT, "application/json")
        .timeout(API_TIMEOUT)
        .send()
        .await
        .map_err(|error| anyhow!("今日头条 VOD 请求失败：{}", error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        bail!("今日头条 VOD 返回 HTTP {status}");
    }
    let body = response
        .bytes()
        .await
        .map_err(|error| anyhow!("今日头条 VOD 读取失败：{}", error.without_url()))?;
    if body.len() > 4 * 1024 * 1024 {
        bail!("今日头条 VOD 响应过大");
    }
    serde_json::from_slice(&body).map_err(|_| anyhow!("今日头条 VOD 返回了无效 JSON"))
}

fn play_info_variants(value: &Value) -> Vec<Variant> {
    let Some(list) = value
        .pointer("/Result/Data/PlayInfoList")
        .or_else(|| value.pointer("/Result/PlayInfoList"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut ranked: Vec<(u64, u64, Variant)> = Vec::new();
    for item in list {
        let mut mirrors = Vec::new();
        for key in ["MainPlayUrl", "BackupPlayUrl"] {
            let Some(raw) = item.get(key).and_then(Value::as_str) else {
                continue;
            };
            if let Ok(parsed) = Url::parse(raw) {
                if egress::public_shape(&parsed) {
                    mirrors.push(vec![raw.to_string()]);
                }
            }
        }
        if mirrors.is_empty() {
            continue;
        }
        let height = item.get("Height").and_then(Value::as_u64).unwrap_or(0);
        let bitrate = item.get("Bitrate").and_then(Value::as_u64).unwrap_or(0);
        let definition = item
            .get("Definition")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("原画");
        let format = item.get("Format").and_then(Value::as_str).unwrap_or("mp4");
        if !format.eq_ignore_ascii_case("mp4") {
            continue;
        }
        ranked.push((
            height,
            bitrate,
            Variant {
                note: definition.to_owned(),
                body: VariantBody::Direct { mirrors },
            },
        ));
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    ranked.into_iter().map(|(_, _, variant)| variant).collect()
}

fn variant_height(note: &str) -> u64 {
    note.chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<u64>()
        .unwrap_or(0)
}

/// 按 prefer_quality 过滤（不超过目标高度优先）；目标档位没有时仍保留全部可用档，
/// 再按高度/原始顺序从高到低尝试，下载超体积会自动落到下一档。
fn rank_variants(variants: Vec<Variant>, target_height: u64) -> Vec<Variant> {
    let mut indexed: Vec<(usize, u64, Variant)> = variants
        .into_iter()
        .enumerate()
        .map(|(i, v)| (i, variant_height(&v.note), v))
        .collect();
    indexed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let allowed: Vec<(usize, u64, Variant)> = indexed
        .iter()
        .filter(|(_, h, _)| *h > 0 && *h <= target_height)
        .map(|(i, h, v)| {
            (
                *i,
                *h,
                Variant {
                    note: v.note.clone(),
                    body: match &v.body {
                        VariantBody::Direct { mirrors } => VariantBody::Direct {
                            mirrors: mirrors.clone(),
                        },
                        VariantBody::Dash { video, audio } => VariantBody::Dash {
                            video: video.clone(),
                            audio: audio.clone(),
                        },
                    },
                },
            )
        })
        .collect();
    if allowed.is_empty() {
        return indexed.into_iter().map(|(_, _, v)| v).collect();
    }
    allowed.into_iter().map(|(_, _, v)| v).collect()
}

fn page_url(url: &Url) -> Url {
    if let Ok(base) =
        std::env::var("ACUMEN_TOUTIAO_BASE").or_else(|_| std::env::var("ACUMEN2_TOUTIAO_BASE"))
    {
        if let Ok(mut out) = Url::parse(base.trim()) {
            out.set_path(url.path());
            out.set_query(url.query());
            return out;
        }
    }
    let id = url.path_segments().and_then(|segments| {
        segments
            .filter(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .next()
    });
    if let Some(id) = id {
        if let Ok(mut out) = Url::parse("https://m.toutiao.com/") {
            out.set_path(&format!("/video/{id}/"));
            return out;
        }
    }
    url.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded_render(value: &Value) -> String {
        let raw = serde_json::to_string(value).unwrap();
        raw.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'*') {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    }

    #[test]
    fn mobile_render_data_yields_title_duration_and_play_token() {
        let raw_token = base64::engine::general_purpose::STANDARD
            .encode(br#"{"GetPlayInfoToken":"Action=GetPlayInfo&video_id=v1","Version":"v1"}"#);
        let root = serde_json::json!({
            "articleInfo": {"gid": "1", "title": "测试头条视频", "videoDuration": 46, "playAuthTokenV2": raw_token}
        });
        let html = format!(
            "<html><head><script id=\"RENDER_DATA\" type=\"application/json\">{}</script></head></html>",
            encoded_render(&root)
        );
        let page = parse_page(&html).unwrap();
        assert_eq!(page.title, "测试头条视频");
        assert_eq!(page.duration, Some(46));
        assert!(page.token.unwrap().starts_with("eyJ"));
        assert!(parse_page("<html><body>普通页面</body></html>").is_none());
    }

    #[test]
    fn vod_play_info_prefers_highest_quality_and_keeps_backup_mirror() {
        let value = serde_json::json!({
            "Result": {"Data": {"PlayInfoList": [
                {"Definition": "480p", "Height": 480, "Bitrate": 900, "Format": "mp4", "MainPlayUrl": "https://one.example/480.mp4", "BackupPlayUrl": "https://two.example/480.mp4"},
                {"Definition": "1080p", "Height": 1080, "Bitrate": 3500, "Format": "mp4", "MainPlayUrl": "https://one.example/1080.mp4", "BackupPlayUrl": "https://two.example/1080.mp4"},
                {"Definition": "audio", "Height": 0, "Bitrate": 64, "Format": "m4a", "MainPlayUrl": "https://one.example/a.m4a"}
            ]}}
        });
        let variants = play_info_variants(&value);
        assert_eq!(variants.len(), 2);
        assert_eq!(variants[0].note, "1080p");
        match &variants[0].body {
            VariantBody::Direct { mirrors } => assert_eq!(
                mirrors,
                &[
                    vec!["https://one.example/1080.mp4"],
                    vec!["https://two.example/1080.mp4"],
                ]
            ),
            _ => panic!("头条应走直链"),
        }
    }

    #[test]
    fn preference_caps_quality_but_keeps_lower_fallbacks() {
        let value = serde_json::json!({
            "Result": {"Data": {"PlayInfoList": [
                {"Definition": "1080p", "Height": 1080, "Bitrate": 3500, "Format": "mp4", "MainPlayUrl": "https://one.example/1080.mp4"},
                {"Definition": "720p", "Height": 720, "Bitrate": 1900, "Format": "mp4", "MainPlayUrl": "https://one.example/720.mp4"},
                {"Definition": "480p", "Height": 480, "Bitrate": 900, "Format": "mp4", "MainPlayUrl": "https://one.example/480.mp4"}
            ]}}
        });
        let variants = rank_variants(play_info_variants(&value), 720);
        assert_eq!(
            variants.iter().map(|v| v.note.as_str()).collect::<Vec<_>>(),
            vec!["720p", "480p"]
        );
        let all = rank_variants(play_info_variants(&value), 1440);
        assert_eq!(
            all.iter().map(|v| v.note.as_str()).collect::<Vec<_>>(),
            vec!["1080p", "720p", "480p"]
        );
    }

    #[test]
    fn invalid_token_is_rejected_instead_of_panicking() {
        assert!(extract_data_token("data-token='abc'").is_some());
        assert!(extract_data_token("no token").is_none());
    }
}
