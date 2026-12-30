use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use acumen_video_links as vlink;
use serde_json::{Map, Value, json};
use url::Url;

const WALLED: &[&str] = &[
    "douyin.com",
    "iesdouyin.com",
    "kuaishou.com",
    "xiaohongshu.com",
    "xhslink.com",
    "tiktok.com",
    "instagram.com",
    "facebook.com",
    "x.com",
    "twitter.com",
    "linkedin.com",
    "weibo.com",
    "zhihu.com",
    "xueqiu.com",
    "nga.cn",
    "ngabbs.com",
    "coolapk.com",
    "anibase.net",
    // 微信客户端专属兜底页与小游戏/公众号壳页；公众号文章 mp.weixin.qq.com 另有移动长截图链路。
    "support.weixin.qq.com",
    "channels.weixin.qq.com",
    // QQ 小程序拉起地址（m.q.qq.com/a/s/...）只有壳页，没有可看的正文。
    "m.q.qq.com",
];

/// 微信文章专用：MicroMessenger UA 避开展示「环境异常」，移动视口 480 宽，补回懒加载图片。
const WECHAT_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 16_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 MicroMessenger/8.0.42(0x18002a2f) NetType/WIFI Language/zh_CN";
const WECHAT_VIEWPORT_WIDTH: u32 = 480;
const WECHAT_CAPTCHA_PATH: &str = "/mp/wappoc_appmsgcaptcha";

/// 今日头条移动版 SSR：桌面页返回反爬挑战壳，移动端 UA 才能读到标题/正文与懒加载图。
const TOUTIAO_UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";
const TOUTIAO_VIEWPORT_WIDTH: u32 = 480;

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}
fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}
fn cfg_list(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_urls(text: &str) -> Vec<String> {
    vlink::extract_http_urls(text)
}

fn url_key(raw: &str) -> String {
    vlink::canonical_url_key(raw)
}

fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.split('@').next_back().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    host.trim_matches('[')
        .trim_matches(']')
        .to_ascii_lowercase()
}

fn domain_matches(host: &str, suffix: &str) -> bool {
    let s = suffix.trim().trim_start_matches('.').to_ascii_lowercase();
    if s.is_empty() {
        return false;
    }
    host == s || host.ends_with(&format!(".{s}"))
}

fn ignored(host: &str, cfg: &Value) -> bool {
    cfg_list(cfg, "ignore_domains")
        .iter()
        .any(|d| domain_matches(host, d))
}

fn walled(host: &str, cfg: &Value) -> bool {
    cfg_bool(cfg, "block_walled_sites", true) && WALLED.iter().any(|d| domain_matches(host, d))
}

fn segment_is_forward(seg: &Value) -> bool {
    seg.get("type").and_then(Value::as_str) == Some("forward")
        || seg.get("type").and_then(Value::as_str) == Some("node")
}

fn has_forward_card(segments: &Value) -> bool {
    segments
        .as_array()
        .is_some_and(|items| items.iter().any(segment_is_forward))
}

/// 文本里的链接 + 卡片/链接段里的落地页（与 video_parse/host 共用同一份判据）。
fn message_urls(text: &str, segments: &Value) -> Vec<String> {
    let mut out = extract_urls(text);
    if let Some(items) = segments.as_array() {
        for seg in items {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            if vlink::is_card_segment_type(kind) || matches!(kind, "link" | "url") {
                for url in vlink::segment_urls(seg) {
                    if !out.iter().any(|seen| seen == &url) {
                        out.push(url);
                    }
                }
            }
        }
    }
    out
}

/// 返回 Some(claims) 表示服务可用；None 表示 video_parse 未安装/未启用，按本地路由判断让路。
async fn video_claims(ctx: &PluginContext, urls: &[String]) -> Option<Vec<bool>> {
    if urls.is_empty() {
        return Some(Vec::new());
    }
    let payload: Vec<&String> = urls.iter().collect();
    let result = ctx
        .service_call("video_parse", "claims", json!({ "urls": payload }))
        .await;
    let value = result.ok()?;
    let claimed: Vec<bool> = value
        .get("claims")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|x| x.as_bool().unwrap_or(false)).collect())
        .unwrap_or_default();
    Some(
        (0..urls.len())
            .map(|i| claimed.get(i).copied().unwrap_or(false))
            .collect(),
    )
}

/// 视频作品页本身没有可读正文：B 站与今日头条无论 video_parse 是否订阅都不进入网页截图。
fn always_video_page(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|u| vlink::route(&u))
        .is_some_and(|route| {
            matches!(
                route.platform,
                vlink::Platform::Bilibili | vlink::Platform::Toutiao
            )
        })
}

fn claimed_by_video(idx: usize, url: &str, claims: &Option<Vec<bool>>) -> bool {
    if always_video_page(url) {
        return true;
    }
    match claims {
        Some(list) => list.get(idx).copied().unwrap_or(false),
        None => Url::parse(url)
            .ok()
            .and_then(|u| vlink::route(&u))
            .is_some(),
    }
}

fn toutiao_mobile_url(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host != "toutiao.com" && !host.ends_with(".toutiao.com") {
        return None;
    }
    if always_video_page(url) {
        return None;
    }
    let path = parsed.path();
    if path.starts_with("/video/") || path.starts_with("/is/") {
        return None;
    }
    let mut out = parsed;
    out.set_scheme("https").ok()?;
    out.set_host(Some("m.toutiao.com")).ok()?;
    out.set_fragment(None);
    Some(out.to_string())
}

/// 整页截图空白检测：全黑（头条视频页/暗色壳页）或全白（反爬壳页）视为无内容。
fn blank_image_reason(image: &image::DynamicImage) -> Option<&'static str> {
    if image.width() == 0 || image.height() == 0 {
        return Some("空图片");
    }
    // 压成 64×64 缩略图：既能平均掉细文字/细线，也避免对 3 万像素长图做全量遍历。
    let small = image
        .resize_exact(64, 64, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let mut dark = 0usize;
    let mut light = 0usize;
    for pixel in small.pixels() {
        if pixel[0] <= 24 && pixel[1] <= 24 && pixel[2] <= 24 {
            dark += 1;
        }
        if pixel[0] >= 235 && pixel[1] >= 235 && pixel[2] >= 235 {
            light += 1;
        }
    }
    let total = (small.width() * small.height()) as usize;
    if total == 0 {
        return Some("空图片");
    }
    if dark * 100 >= total * 90 {
        return Some("画面几乎全黑");
    }
    if light * 1000 >= total * 995 {
        return Some("画面几乎全白");
    }
    None
}

fn prune_files(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| (t, e.path()))
        })
        .collect();
    files.sort_by_key(|(t, _)| *t);
    while files.len() > 40 {
        let (_, p) = files.remove(0);
        let _ = std::fs::remove_file(p);
    }
}

async fn claim_dedup(
    ctx: &PluginContext,
    cfg: &Value,
    login: &str,
    channel: &str,
    user: &str,
    url: &str,
) -> bool {
    let window = cfg_u64(cfg, "dedup_window_seconds", 600).min(7 * 86400) as i64;
    if window <= 0 {
        return true;
    }
    let mut map = match ctx.kv_get("dedup").await.ok().flatten() {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    let now = now_secs();
    map.retain(|_, v| now - v.get("at").and_then(Value::as_i64).unwrap_or(0) < window);
    let key = format!("{login}|{channel}|{}", url_key(url));
    if let Some(entry) = map.get(&key) {
        let at = entry.get("at").and_then(Value::as_i64).unwrap_or(0);
        let owner = entry.get("user").and_then(Value::as_str).unwrap_or("");
        if owner == user {
            return false;
        }
        if now - at < window.min(30) {
            return false;
        }
    }
    map.insert(key, json!({"at": now, "user": user}));
    let _ = ctx.kv_set("dedup", Value::Object(map)).await;
    true
}

fn png_bytes(image: &image::DynamicImage) -> Result<Vec<u8>, String> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("编码 PNG 失败：{e}"))?;
    Ok(cursor.into_inner())
}

fn jpeg_bytes(image: &image::DynamicImage, quality: u8) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let rgb = image.to_rgb8();
    let mut out = Vec::new();
    let encoder =
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(20, 95));
    encoder
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| format!("编码 JPEG 失败：{e}"))?;
    Ok(out)
}

fn part_path(base: &str, part: usize, total: usize, ext: &str) -> String {
    let file_start = base.rfind('/').map(|v| v + 1).unwrap_or(0);
    let ext_dot = base.rfind('.').filter(|idx| *idx > file_start);
    if total <= 1 {
        if base.to_ascii_lowercase().ends_with(&format!(".{ext}")) {
            return base.to_string();
        }
        let stem = match ext_dot {
            Some(idx) => &base[..idx],
            None => base,
        };
        return format!("{stem}.{ext}");
    }
    let stem = match ext_dot {
        Some(idx) => &base[..idx],
        None => base,
    };
    format!("{stem}-p{:02}.{ext}", part + 1)
}

fn encode_part(
    image: &image::DynamicImage,
    quality: u8,
    budget: usize,
) -> Result<(Vec<u8>, &'static str, &'static str), String> {
    // 首轮直接使用切片引用，避免为整页切片额外复制一份像素；只有需要缩小时才生成新图。
    let mut resized: Option<image::DynamicImage> = None;
    for attempt in 0..5 {
        let current = resized.as_ref().unwrap_or(image);
        let png = png_bytes(current)?;
        if png.len() <= budget {
            return Ok((png, "png", "image/png"));
        }
        let mut q = quality.clamp(20, 95);
        let jpeg = loop {
            let jb = jpeg_bytes(current, q)?;
            if jb.len() <= budget || q <= 35 {
                break jb;
            }
            q = q.saturating_sub(15).max(35);
        };
        if jpeg.len() <= budget {
            return Ok((jpeg, "jpg", "image/jpeg"));
        }
        if attempt == 4 {
            eprintln!(
                "[webshot] JPEG q=35 缩到第 5 档仍有 {} KB，超过预算 {} KB，按当前结果发送",
                jpeg.len() / 1024,
                budget / 1024
            );
            return Ok((jpeg, "jpg", "image/jpeg"));
        }
        // 极端噪声页在最低质量仍超预算时逐档等比缩小（每档 0.85），直到预算内或用尽 5 档
        let nw = ((current.width() as f64) * 0.85).round().max(96.0) as u32;
        let nh = ((current.height() as f64) * 0.85).round().max(96.0) as u32;
        let next = current.resize(nw, nh, image::imageops::FilterType::Triangle);
        resized = Some(next);
    }
    Err("截图编码失败".into())
}

fn encode_one_slice(
    full: &image::DynamicImage,
    img_w: u32,
    top: u32,
    bottom: u32,
    quality: u8,
    budget: usize,
    rel: &str,
    part_idx: usize,
    total: usize,
    data_dir: &std::path::Path,
) -> Result<ShotPart, String> {
    let cropped = full.crop_imm(0, top, img_w, bottom - top);
    let (bytes, ext, mime) = encode_part(&cropped, quality, budget)?;
    let rel_part = part_path(rel, part_idx, total, ext);
    if !acumen_proto::safe_relative_path(&rel_part) {
        return Err("生成的切片路径不安全".into());
    }
    let dest = data_dir.join(&rel_part);
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&dest, &bytes).map_err(|e| format!("写入截图失败：{e}"))?;
    let single_name = if ext == "png" { "shot.png" } else { "shot.jpg" };
    let actual_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("shot.png");
    let name = if total == 1 { single_name } else { actual_name };
    Ok(ShotPart {
        rel: rel_part,
        name: name.to_string(),
        mime: mime.to_string(),
    })
}

fn encode_slices(
    full: &image::DynamicImage,
    img_w: u32,
    spans: &[(u32, u32)],
    quality: u8,
    budget: usize,
    rel: &str,
    data_dir: &std::path::Path,
) -> Result<Vec<ShotPart>, String> {
    let total = spans.len();
    if total == 0 {
        return Ok(Vec::new());
    }
    let parallel = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(total);
    if total == 1 || parallel <= 1 {
        return spans
            .iter()
            .enumerate()
            .map(|(part_idx, &(top, bottom))| {
                encode_one_slice(
                    full, img_w, top, bottom, quality, budget, rel, part_idx, total, data_dir,
                )
            })
            .collect();
    }
    // 多切片独立编码与落盘：按顺序收集结果，保持切片编号与回复顺序稳定。
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = spans
            .iter()
            .enumerate()
            .map(|(part_idx, &(top, bottom))| {
                scope.spawn(move || {
                    encode_one_slice(
                        full, img_w, top, bottom, quality, budget, rel, part_idx, total, data_dir,
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err("截图编码线程异常".into()))
            })
            .collect::<Vec<_>>()
    });
    results.into_iter().collect()
}

#[derive(Debug, Clone)]
struct ShotPart {
    rel: String,
    name: String,
    mime: String,
}

#[derive(Debug)]
enum CaptureOutcome {
    Sent(Vec<ShotPart>),
    SkippedVerification,
    SkippedBlank(String),
}

fn should_fold(count: usize, fold_images: u64) -> bool {
    count > fold_images.max(1) as usize
}

fn xml_attr(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn is_uncertain_send(error: &acumen_proto::ProtoError) -> bool {
    matches!(
        error.code.as_str(),
        "send_unknown"
            | "send_partial"
            | "partial"
            | "outcome_unknown"
            | "timeout"
            | "closed"
            | "cancelled"
            | "action_unknown"
            | "backpressure"
    )
}

/// 图片批量发送完全由平台能力驱动：不按平台名猜测。QQ 一条消息可带多图，
/// 微信适配器会按自己的媒体分段规则拆成多条消息；两者共用同一份交付链路。
const DEFAULT_IMAGES_PER_MESSAGE: usize = 4;

fn max_images_per_message(capability: &Value) -> usize {
    let limits = capability.pointer("/capabilities/limits");
    let images = limits
        .and_then(|l| l.get("images_per_message"))
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_IMAGES_PER_MESSAGE as u64) as usize;
    let elements = limits
        .and_then(|l| l.get("message_elements"))
        .and_then(Value::as_u64)
        .unwrap_or(8) as usize;
    images.max(1).min(elements.max(1)).min(16)
}

async fn image_batch_limit(ctx: &PluginContext, event: &EventEnvelope) -> usize {
    let login = (!event.login_id.is_empty()).then_some(event.login_id.as_str());
    let platform = (!event.platform.is_empty()).then_some(event.platform.as_str());
    match ctx.capabilities(login, platform).await {
        Ok(value) => max_images_per_message(&value),
        Err(_) => DEFAULT_IMAGES_PER_MESSAGE,
    }
}

fn plan_image_batches(count: usize, max_images: usize) -> Vec<std::ops::Range<usize>> {
    let limit = max_images.max(1);
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < count {
        let end = (start + limit).min(count);
        out.push(start..end);
        start = end;
    }
    out
}

fn should_retry_without_reply(error: &acumen_proto::ProtoError) -> bool {
    !matches!(
        error.code.as_str(),
        "bad_params" | "unsupported" | "permission_denied" | "scope_denied"
    )
}

fn target_params(event: &EventEnvelope) -> Map<String, Value> {
    let mut params = Map::new();
    if !event.channel_id.is_empty() {
        params.insert("channel_id".into(), json!(event.channel_id));
    }
    if let Some(gid) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        params.insert("group_id".into(), json!(gid));
    } else if let Some(uid) = event
        .channel_id
        .strip_prefix("private:")
        .filter(|s| !s.is_empty())
    {
        params.insert("user_id".into(), json!(uid));
    }
    params
}

async fn upload_image(
    ctx: &PluginContext,
    part: &ShotPart,
) -> Result<String, acumen_proto::ProtoError> {
    let res = ctx
        .call_timeout(
            "upload_media",
            json!({"path": part.rel, "name": part.name, "mime": part.mime}),
            60_000,
        )
        .await?;
    let url = res
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            acumen_proto::ProtoError::new("bad_result", "upload_media returned no url")
        })?;
    Ok(url.to_string())
}

fn batch_image_content(parts: &[ShotPart], urls: &[String], quote: Option<&str>) -> String {
    let mut content = String::new();
    if let Some(q) = quote.filter(|s| !s.is_empty()) {
        content.push_str(&format!("<quote id=\"{}\"/>", xml_attr(q)));
    }
    for (part, url) in parts.iter().zip(urls) {
        content.push_str(&format!(
            "<img src=\"{}\" name=\"{}\"/>",
            xml_attr(url),
            xml_attr(&part.name)
        ));
    }
    content
}

/// 把一组图片作为同一条消息发送：QQ 端是一条带多图的消息，微信端由适配器拆条；
/// 平台若拒绝批量内容，调用方再退回逐张发送。
async fn send_image_batch(
    ctx: &PluginContext,
    event: &EventEnvelope,
    parts: &[ShotPart],
    quote: Option<&str>,
    op_id: &str,
) -> Result<Value, acumen_proto::ProtoError> {
    let uploads =
        futures_util::future::join_all(parts.iter().map(|part| upload_image(ctx, part))).await;
    let mut urls = Vec::with_capacity(parts.len());
    for result in uploads {
        // 上传失败时消息尚未进入发送阶段，转成确定失败让调用方安全退回逐张发送。
        urls.push(result.map_err(|error| {
            acumen_proto::ProtoError::new("upload_failed", format!("upload image failed: {error}"))
        })?);
    }
    let mk_params = |with_reply: bool, op: String| {
        let mut params = target_params(event);
        params.insert("text".into(), json!(""));
        params.insert(
            "content".into(),
            json!(batch_image_content(
                parts,
                &urls,
                if with_reply { quote } else { None }
            )),
        );
        params.insert("op_id".into(), json!(op));
        params.insert("strict_http_failure".into(), json!(true));
        if with_reply && let Some(q) = quote.filter(|s| !s.is_empty()) {
            params.insert("reply_to".into(), json!(q));
        }
        Value::Object(params)
    };
    let first = ctx
        .call_timeout("send_message", mk_params(true, op_id.to_string()), 60_000)
        .await;
    match first {
        Ok(v) => Ok(v),
        Err(error) if is_uncertain_send(&error) => Err(error),
        Err(first_error) => {
            if quote.filter(|s| !s.is_empty()).is_none()
                || !should_retry_without_reply(&first_error)
            {
                return Err(first_error);
            }
            ctx.log(
                "info",
                &format!(
                    "webshot image batch with reply failed, retrying without reply: {first_error}"
                ),
            );
            ctx.call_timeout(
                "send_message",
                mk_params(false, format!("{op_id}:noreply")),
                60_000,
            )
            .await
        }
    }
}

async fn send_image_part(
    ctx: &PluginContext,
    event: &EventEnvelope,
    part: &ShotPart,
    quote: Option<&str>,
    op_id: &str,
) -> Result<Value, acumen_proto::ProtoError> {
    let mk_params = |with_reply: bool, op: String| {
        let mut params = target_params(event);
        params.insert("path".into(), json!(part.rel));
        params.insert("name".into(), json!(part.name));
        params.insert("mime".into(), json!(part.mime));
        params.insert("image".into(), json!(true));
        params.insert("op_id".into(), json!(op));
        params.insert("strict_http_failure".into(), json!(true));
        if with_reply && let Some(q) = quote.filter(|s| !s.is_empty()) {
            params.insert("reply_to".into(), json!(q));
        }
        Value::Object(params)
    };
    let first = ctx
        .call_timeout("send_file", mk_params(true, op_id.to_string()), 60_000)
        .await;
    match first {
        Ok(v) => Ok(v),
        Err(error) if is_uncertain_send(&error) => Err(error),
        Err(first_error) => {
            if quote.filter(|s| !s.is_empty()).is_none()
                || !should_retry_without_reply(&first_error)
            {
                return Err(first_error);
            }
            // 引用对象被平台拒绝时，去掉引用再试一次：内容仍能送达，且确定未发出的第一次不会重复。
            ctx.log(
                "info",
                &format!("webshot image with reply failed, retrying without reply: {first_error}"),
            );
            match ctx
                .call_timeout(
                    "send_file",
                    mk_params(false, format!("{op_id}:noreply")),
                    60_000,
                )
                .await
            {
                Ok(v) => Ok(v),
                Err(error) => {
                    if is_uncertain_send(&error) {
                        return Err(error);
                    }
                    Err(error)
                }
            }
        }
    }
}

async fn send_failure_text(
    ctx: &PluginContext,
    event: &EventEnvelope,
    urls: &[String],
    op_id: &str,
) -> bool {
    let mut text = if urls.is_empty() {
        "截图已生成但图片发送失败，请稍后重试。".to_string()
    } else {
        format!("截图已生成但图片发送失败，原链接：{}", urls.join(" "))
    };
    if text.chars().count() > 500 {
        text = text.chars().take(499).collect::<String>() + "…";
    }
    let mut params = target_params(event);
    params.insert("text".into(), json!(text));
    params.insert("op_id".into(), json!(op_id));
    params.insert("strict_http_failure".into(), json!(true));
    ctx.call_timeout("send_message", Value::Object(params), 45_000)
        .await
        .is_ok()
}

async fn send_plain_parts(
    ctx: &PluginContext,
    event: &EventEnvelope,
    parts: &[ShotPart],
    quote: Option<&str>,
    urls: &[String],
) -> bool {
    if parts.is_empty() {
        return false;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let max_images = if parts.len() > 1 {
        image_batch_limit(ctx, event).await
    } else {
        1
    };
    let mut ok_count = 0usize;
    let mut any_uncertain = false;
    let mut quote_used = false;
    for (batch_idx, range) in plan_image_batches(parts.len(), max_images)
        .into_iter()
        .enumerate()
    {
        let batch = &parts[range];
        let q = if quote_used { None } else { quote };
        quote_used = true;
        let op_id = if batch.len() > 1 {
            format!("webshot-{nanos}-b{batch_idx}")
        } else {
            format!("webshot-{nanos}-{batch_idx}")
        };
        let result = if batch.len() > 1 {
            send_image_batch(ctx, event, batch, q, &op_id).await
        } else {
            send_image_part(ctx, event, &batch[0], q, &op_id).await
        };
        match result {
            Ok(_) => ok_count += batch.len(),
            Err(error) if is_uncertain_send(&error) => {
                any_uncertain = true;
                ctx.log(
                    "warn",
                    &format!("webshot image batch outcome uncertain, not resending: {error}"),
                );
            }
            Err(error) => {
                ctx.log("warn", &format!("webshot send image batch failed: {error}"));
                if batch.len() > 1 {
                    // 批量请求确定未发出：退回逐张发送，保证这批内容仍尽量送达。
                    for (j, part) in batch.iter().enumerate() {
                        let fallback_op = format!("webshot-{nanos}-b{batch_idx}-p{j}");
                        match send_image_part(ctx, event, part, None, &fallback_op).await {
                            Ok(_) => ok_count += 1,
                            Err(part_error) => {
                                if is_uncertain_send(&part_error) {
                                    any_uncertain = true;
                                }
                                ctx.log(
                                    "warn",
                                    &format!("webshot fallback send image failed: {part_error}"),
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    if ok_count == 0 && !any_uncertain {
        // 仅确定未送达时用文字兜底；出图成功或结果不明绝不重复发文本。
        send_failure_text(ctx, event, urls, &format!("webshot-text-{nanos}")).await;
    }
    ok_count > 0
}

/// 按 fold_images 阈值交付：不超过阈值逐张发图，超过则合成一张合并转发卡片；
/// 合并转发确定未发出时退回逐张发图，结果不明（send_unknown）绝不重发。
async fn deliver_parts(
    ctx: &PluginContext,
    event: &EventEnvelope,
    parts: &[ShotPart],
    quote: Option<&str>,
    fold_images: u64,
    urls: &[String],
) -> bool {
    if parts.is_empty() {
        return false;
    }
    if should_fold(parts.len(), fold_images) {
        let author_id = if event.self_id.is_empty() {
            "0"
        } else {
            event.self_id.as_str()
        };
        let mut xml = String::from("<message forward=\"true\">");
        let mut uploaded_all = true;
        for part in parts {
            match ctx
                .call(
                    "upload_media",
                    json!({"path": part.rel, "name": part.name, "mime": part.mime}),
                )
                .await
            {
                Ok(res) => {
                    let url = res.get("url").and_then(Value::as_str).unwrap_or("");
                    if url.is_empty() {
                        uploaded_all = false;
                        break;
                    }
                    xml.push_str(&format!(
                        "<message><author id=\"{}\" name=\"网页截图\"/><img src=\"{}\" name=\"{}\"/></message>",
                        xml_attr(author_id),
                        xml_attr(url),
                        xml_attr(&part.name),
                    ));
                }
                Err(error) => {
                    ctx.log(
                        "warn",
                        &format!("webshot upload_media for fold failed: {error}"),
                    );
                    uploaded_all = false;
                    break;
                }
            }
        }
        xml.push_str("</message>");
        if uploaded_all && xml.chars().count() <= 20_000 {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let mut params = target_params(event);
            params.insert("text".into(), json!(""));
            params.insert("content".into(), json!(xml));
            params.insert("op_id".into(), json!(format!("webshot-fwd-{nanos}")));
            params.insert("strict_http_failure".into(), json!(true));
            if let Some(q) = quote.filter(|s| !s.is_empty()) {
                params.insert("reply_to".into(), json!(q));
            }
            match ctx
                .call_timeout("send_message", Value::Object(params), 45_000)
                .await
            {
                Ok(_) => return true,
                Err(error) if is_uncertain_send(&error) => {
                    ctx.log(
                        "warn",
                        &format!("webshot forward outcome unknown, not resending: {error}"),
                    );
                    return false;
                }
                Err(error) => ctx.log(
                    "warn",
                    &format!("webshot fold forward failed, falling back to plain images: {error}"),
                ),
            }
        }
    }
    send_plain_parts(ctx, event, parts, quote, urls).await
}

fn is_wechat_article_url(url: &str) -> bool {
    Url::parse(url)
        .ok()
        .is_some_and(|u| vlink::is_wechat_article(&u))
}

fn is_verification_error(error: &str) -> bool {
    error.contains("verification_page") || error.contains(WECHAT_CAPTCHA_PATH)
}

async fn capture_one(
    ctx: &PluginContext,
    cfg: &Value,
    url: &str,
    stamp: u128,
    idx: usize,
) -> Result<CaptureOutcome, String> {
    let wechat = is_wechat_article_url(url);
    let toutiao_url = toutiao_mobile_url(url);
    let toutiao = toutiao_url.is_some();
    let target = toutiao_url.as_deref().unwrap_or(url);
    let width = if wechat {
        WECHAT_VIEWPORT_WIDTH
    } else if toutiao {
        TOUTIAO_VIEWPORT_WIDTH
    } else {
        cfg_u64(cfg, "viewport_width", 1280).clamp(320, 1920) as u32
    };
    let max_h = cfg_u64(cfg, "max_height", 30000).clamp(600, 30000) as u32;
    let slice_h = cfg_u64(cfg, "slice_height", 1800).clamp(600, 12000) as u32;
    let scale = cfg
        .get("device_scale_factor")
        .and_then(Value::as_f64)
        .unwrap_or(1.0)
        .clamp(1.0, 3.0);
    let timeout_secs = cfg_u64(cfg, "timeout_seconds", 30).clamp(5, 40);
    let full_page = cfg_bool(cfg, "full_page", true);
    let rel = format!("out/shot/shot-{stamp}-{idx}.png");
    let data_dir = ctx.data_dir();
    let dir = data_dir.join("out/shot");
    let _ = std::fs::create_dir_all(&dir);
    prune_files(&dir);
    if full_page || wechat || toutiao {
        let max_kb = cfg_u64(cfg, "max_image_kb", 2500).clamp(50, 20000);
        let quality = cfg_u64(cfg, "quality", 80).clamp(20, 100) as u8;
        let mut params = json!({
            "url": target, "width": width, "min_height": 1,
            "max_height": max_h, "scale": scale, "path": rel, "timeout_ms": timeout_secs * 1000,
            "full_page": true, "gaps": true,
        });
        if wechat {
            // 微信文章按手机版式长截图：MicroMessenger UA + 480 宽 + 补回 data-src/data-lazy-bgimg。
            params["user_agent"] = json!(WECHAT_UA);
            params["mobile"] = json!(true);
            params["wechat_rehydrate"] = json!(true);
            params["verify_path"] = json!(WECHAT_CAPTCHA_PATH);
        } else if toutiao {
            // 今日头条桌面页是反爬挑战壳；移动 UA 的 m.toutiao.com 才有完整 SSR 正文。
            params["user_agent"] = json!(TOUTIAO_UA);
            params["mobile"] = json!(true);
        }
        match ctx
            .call_timeout("screenshot", params, timeout_secs * 1000 + 12000)
            .await
        {
            Ok(shot) if shot.get("ok").and_then(Value::as_bool) == Some(true) => {
                let raw_rel = shot.get("raw_path").and_then(Value::as_str).unwrap_or("");
                if raw_rel.is_empty() || !acumen_proto::safe_relative_path(raw_rel) {
                    return Err("截图服务返回了非法缓存路径".into());
                }
                let raw_path = data_dir.join(raw_rel);
                let raw_data =
                    std::fs::read(&raw_path).map_err(|e| format!("读取整页截图失败：{e}"))?;
                let _ = std::fs::remove_file(&raw_path);
                let full = image::load_from_memory(&raw_data)
                    .map_err(|e| format!("解码整页截图失败：{e}"))?;
                if let Some(reason) = blank_image_reason(&full) {
                    ctx.log(
                        "info",
                        &format!("webshot skipped blank capture for {url}: {reason}"),
                    );
                    return Ok(CaptureOutcome::SkippedBlank(reason.to_string()));
                }
                let img_w = full.width();
                let img_h = full.height();
                let gaps: Vec<(f64, f64)> = shot
                    .get("gaps")
                    .and_then(Value::as_array)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(|row| {
                                let a = row.get(0)?.as_f64()?;
                                let b = row.get(1)?.as_f64()?;
                                Some((a, b))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let scale_f = scale.max(1.0);
                let total_css = f64::from(img_h) / scale_f;
                let target_css = f64::from(slice_h);
                let max_slices = 8usize;
                let snippet_height = slice_h.saturating_mul(scale_f.round().max(1.0) as u32);
                let mut spans: Vec<(u32, u32)> = Vec::new();
                if slice_h > 0 && img_h > snippet_height {
                    let needed = (total_css / target_css).ceil() as usize;
                    let adjusted = if needed > max_slices {
                        (total_css / max_slices as f64).ceil().max(1.0)
                    } else {
                        target_css
                    };
                    for (top_css, bottom_css) in plan_slices(total_css, adjusted, &gaps) {
                        let top = (top_css * scale_f).round().clamp(0.0, f64::from(img_h)) as u32;
                        let bottom =
                            (bottom_css * scale_f).round().clamp(0.0, f64::from(img_h)) as u32;
                        if bottom > top {
                            spans.push((top, bottom));
                        }
                    }
                    if spans.is_empty() {
                        spans.push((0, img_h));
                    }
                } else {
                    spans.push((0, img_h));
                }
                if shot.get("truncated").and_then(Value::as_bool) == Some(true) {
                    ctx.log(
                        "info",
                        &format!(
                            "webshot page truncated at max_height (page {}px) for {target}",
                            shot.get("page_height").and_then(Value::as_u64).unwrap_or(0)
                        ),
                    );
                }
                let budget = max_kb as usize * 1024;
                let parts = encode_slices(&full, img_w, &spans, quality, budget, &rel, &data_dir)?;
                return Ok(CaptureOutcome::Sent(parts));
            }
            Ok(_) => {
                if wechat || toutiao {
                    return Err("截图服务未返回成功".into());
                }
            }
            Err(error) => {
                let msg = error.to_string();
                if is_verification_error(&msg) {
                    ctx.log(
                        "info",
                        &format!("webshot skipped verification page for {url}"),
                    );
                    return Ok(CaptureOutcome::SkippedVerification);
                }
                if wechat {
                    return Err(format!("微信文章截图失败：{msg}"));
                }
                if toutiao {
                    return Err(format!("今日头条页面截图失败：{msg}"));
                }
                ctx.log(
                    "warn",
                    &format!("webshot full_page failed, falling back to single viewport: {msg}"),
                );
            }
        }
    }
    let height = max_h.min(slice_h);
    let shot = ctx
        .screenshot_url(target, width, height, scale, &rel, timeout_secs * 1000)
        .await
        .map_err(|e| e.to_string())?;
    if shot.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("截图服务未返回成功".into());
    }
    let dest = data_dir.join(&rel);
    if let Ok(image) = image::open(&dest)
        && let Some(reason) = blank_image_reason(&image)
    {
        let _ = std::fs::remove_file(&dest);
        ctx.log(
            "info",
            &format!("webshot skipped blank capture for {url}: {reason}"),
        );
        return Ok(CaptureOutcome::SkippedBlank(reason.to_string()));
    }
    Ok(CaptureOutcome::Sent(vec![ShotPart {
        rel,
        name: "shot.png".into(),
        mime: "image/png".into(),
    }]))
}

/// 把整页按目标高度切段；切点优先落在页面行盒缝隙里，避免把一行字拦腰截断。
fn plan_slices(total: f64, target: f64, gaps: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let target = target.max(1.0);
    if total <= target {
        return vec![(0.0, total)];
    }
    let parts = (total / target).ceil().max(1.0);
    let ideal = total / parts;
    let min_slice = (ideal * 0.6).floor();
    let max_slice = target.ceil();
    let mut cuts = vec![0.0_f64];
    for i in 1..parts as usize {
        let prev = *cuts.last().unwrap();
        let left = (parts as usize - i) as f64;
        let lower = (prev + min_slice).max(total - left * max_slice);
        let upper = (prev + max_slice).min(total - left * min_slice);
        let goal = ideal * i as f64;
        let cut = if lower <= upper {
            best_cut(gaps, lower, upper, goal.clamp(lower, upper))
        } else {
            goal
        };
        cuts.push(cut.round().clamp(prev + 1.0, total));
    }
    cuts.push(total);
    cuts.windows(2)
        .map(|pair| (pair[0], pair[1]))
        .filter(|(a, b)| b > a)
        .collect()
}

/// 在 [lower, upper] 里挑切点：优先缝隙，离目标越近越好，宽缝优于行距（最多抵 60px）。
fn best_cut(gaps: &[(f64, f64)], lower: f64, upper: f64, target: f64) -> f64 {
    let mut best: Option<(f64, f64)> = None;
    for &(top, bottom) in gaps {
        let (from, to) = (top.max(lower), bottom.min(upper));
        if from > to {
            continue;
        }
        let point = target.clamp(from, to);
        let score = (point - target).abs() - (bottom - top).min(60.0);
        if best.is_none_or(|(current, _)| score < current) {
            best = Some((score, point));
        }
    }
    best.map_or(target, |(_, point)| point)
}

async fn reply(ctx: &PluginContext, text: &str, quote: Option<&str>) {
    let _ = ctx
        .call_timeout(
            "send_message",
            json!({"text": text, "reply_to": quote}),
            25_000,
        )
        .await;
}

struct Webshot;

#[async_trait::async_trait]
impl Plugin for Webshot {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("webshot manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let manual = event
            .command
            .as_ref()
            .is_some_and(|c| matches!(c.name.as_str(), "截图" | "webshot"));
        if manual {
            let cmd = event.command.as_ref().unwrap();
            let mut urls = extract_urls(&cmd.args);
            if urls.is_empty() {
                urls = message_urls(&event.text, &event.segments);
            }
            if urls.is_empty()
                && let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty())
                && let Ok(value) = ctx.message_get(reply_id, Some(&event.channel_id)).await
            {
                let text = value.get("text").and_then(Value::as_str).unwrap_or("");
                let segments = value.get("segments").cloned().unwrap_or(Value::Null);
                urls = message_urls(text, &segments);
            }
            if urls.is_empty() {
                reply(
                    ctx,
                    "用法：截图 <链接>，或引用一条含链接的消息再发「截图」。",
                    quote,
                )
                .await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            urls.truncate(4);
            let claims = video_claims(ctx, &urls).await;
            let mut sent = 0usize;
            let mut parts_all: Vec<ShotPart> = Vec::new();
            for (idx, url) in urls.iter().enumerate() {
                if claimed_by_video(idx, url, &claims) {
                    reply(ctx, "截图失败：视频站链接由视频解析插件接", quote).await;
                    continue;
                }
                match capture_one(ctx, &cfg, url, stamp, idx).await {
                    Ok(CaptureOutcome::Sent(mut parts)) => {
                        sent += 1;
                        parts_all.append(&mut parts);
                    }
                    Ok(CaptureOutcome::SkippedVerification) => {
                        reply(ctx, "截图跳过：微信要求验证，未取得正文", quote).await;
                    }
                    Ok(CaptureOutcome::SkippedBlank(reason)) => {
                        reply(
                            ctx,
                            &format!("截图跳过：页面没有可显示内容（{reason}）"),
                            quote,
                        )
                        .await;
                    }
                    Err(error) => {
                        reply(ctx, &format!("截图失败：{error}"), quote).await;
                    }
                }
            }
            if !parts_all.is_empty() {
                deliver_parts(
                    ctx,
                    &event,
                    &parts_all,
                    quote,
                    cfg_u64(&cfg, "fold_images", 3),
                    &urls,
                )
                .await;
            }
            if sent > 0 {
                ctx.log(
                    "info",
                    &format!("webshot manual sent {} for {:?}", sent, urls),
                );
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        // 合并转发是被转发的历史记录，整条跳过，不逐条截图。
        if has_forward_card(&event.segments) {
            return EventResult::default();
        }
        let group = event.group_id.clone().filter(|g| !g.is_empty());
        if let Some(group) = &group
            && cfg_list(&cfg, "manual_channels")
                .iter()
                .any(|g| g.trim() == group)
        {
            return EventResult::default();
        }
        if cfg_bool(&cfg, "skip_official_bots", true) && event.user_official {
            return EventResult::default();
        }
        let raw_candidates = message_urls(&event.text, &event.segments);
        if raw_candidates.is_empty() {
            return EventResult::default();
        }
        let channel = group.clone().unwrap_or_else(|| event.channel_id.clone());
        let mut candidates: Vec<String> = Vec::new();
        let mut candidate_keys: Vec<String> = Vec::new();
        for url in raw_candidates {
            let host = host_of(&url);
            if host.is_empty() || ignored(&host, &cfg) || walled(&host, &cfg) {
                continue;
            }
            let key = url_key(&url);
            if candidate_keys.iter().any(|seen| seen == &key) {
                continue;
            }
            candidate_keys.push(key);
            candidates.push(url);
            if candidates.len() >= 4 {
                break;
            }
        }
        if candidates.is_empty() {
            return EventResult::default();
        }
        let claims = video_claims(ctx, &candidates).await;
        let mut sent = 0usize;
        let mut parts_all: Vec<ShotPart> = Vec::new();
        for (idx, url) in candidates.iter().enumerate() {
            if claimed_by_video(idx, url, &claims) {
                continue;
            }
            if !claim_dedup(ctx, &cfg, &event.login_id, &channel, &event.user_id, url).await {
                continue;
            }
            match capture_one(ctx, &cfg, url, stamp, idx).await {
                Ok(CaptureOutcome::Sent(mut parts)) => {
                    sent += 1;
                    parts_all.append(&mut parts);
                }
                Ok(CaptureOutcome::SkippedVerification) => {}
                Ok(CaptureOutcome::SkippedBlank(reason)) => ctx.log(
                    "info",
                    &format!("webshot auto skipped blank page for {url}: {reason}"),
                ),
                Err(error) => ctx.log("warn", &format!("webshot auto failed {url}: {error}")),
            }
        }
        if !parts_all.is_empty() {
            deliver_parts(
                ctx,
                &event,
                &parts_all,
                quote,
                cfg_u64(&cfg, "fold_images", 3),
                &candidates,
            )
            .await;
        }
        if sent > 0 {
            ctx.log("info", &format!("webshot auto sent {} for {channel}", sent));
        }
        EventResult::default()
    }
}

fn main() {
    acumen_sdk::run(Webshot);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_batches_follow_platform_limit() {
        assert_eq!(plan_image_batches(3, 4), vec![0..3]);
        assert_eq!(plan_image_batches(5, 3), vec![0..3, 3..5]);
        assert_eq!(plan_image_batches(3, 1), vec![0..1, 1..2, 2..3]);
        assert!(plan_image_batches(0, 4).is_empty());
        let cap =
            json!({"capabilities": {"limits": {"images_per_message": 3, "message_elements": 8}}});
        assert_eq!(max_images_per_message(&cap), 3);
        let cap =
            json!({"capabilities": {"limits": {"images_per_message": 9, "message_elements": 4}}});
        assert_eq!(max_images_per_message(&cap), 4);
        let cap = json!({"capabilities": null});
        assert_eq!(max_images_per_message(&cap), DEFAULT_IMAGES_PER_MESSAGE);
    }

    #[test]
    fn batch_image_content_keeps_order_and_escapes_attributes() {
        let parts = vec![
            ShotPart {
                rel: "a".into(),
                name: "shot-p01.png".into(),
                mime: "image/png".into(),
            },
            ShotPart {
                rel: "b".into(),
                name: "a&b.png".into(),
                mime: "image/png".into(),
            },
        ];
        let urls = vec![
            "internal:red/1/_tmp/a".to_string(),
            "internal:red/1/_tmp/b".to_string(),
        ];
        let content = batch_image_content(&parts, &urls, Some("m&1"));
        assert_eq!(
            content,
            "<quote id=\"m&amp;1\"/><img src=\"internal:red/1/_tmp/a\" name=\"shot-p01.png\"/><img src=\"internal:red/1/_tmp/b\" name=\"a&amp;b.png\"/>"
        );
    }

    #[test]
    fn partial_send_is_uncertain_and_never_retried_as_new() {
        assert!(is_uncertain_send(&acumen_proto::ProtoError::new(
            "send_partial",
            "partial"
        )));
        assert!(is_uncertain_send(&acumen_proto::ProtoError::new(
            "send_unknown",
            "unknown"
        )));
        assert!(!is_uncertain_send(&acumen_proto::ProtoError::new(
            "send_failed",
            "failed"
        )));
        assert!(!should_retry_without_reply(&acumen_proto::ProtoError::new(
            "bad_params",
            "x"
        )));
    }

    #[test]
    fn slices_encode_in_parallel_with_stable_order_and_outputs() {
        let dir =
            std::env::temp_dir().join(format!("acumen-webshot-slices-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let full = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(40, 30, |x, y| {
            image::Rgb([(x * 5) as u8, (y * 7) as u8, 120])
        }));
        let parts = encode_slices(
            &full,
            40,
            &[(0, 10), (10, 20), (20, 30)],
            80,
            256 * 1024,
            "shot.png",
            &dir,
        )
        .unwrap();
        assert_eq!(parts.len(), 3);
        for (i, part) in parts.iter().enumerate() {
            assert!(
                part.rel.contains(&format!("-p{:02}.", i + 1)),
                "{}",
                part.rel
            );
            assert!(dir.join(&part.rel).is_file());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn slices_prefer_text_gaps() {
        let gaps = vec![(1420.0, 1530.0), (2810.0, 2900.0)];
        let spans = plan_slices(3000.0, 1700.0, &gaps);
        assert_eq!(spans.len(), 2);
        assert!(
            spans[0].1 >= 1420.0 && spans[0].1 <= 1530.0,
            "cut should land in first gap: {:?}",
            spans
        );
        assert_eq!(spans[0].0, 0.0);
        assert_eq!(spans[1].1, 3000.0);
    }
    #[test]
    fn slices_fall_back_without_gaps() {
        let spans = plan_slices(3200.0, 1800.0, &[]);
        assert_eq!(spans.len(), 2);
        assert!((spans[0].1 - 1600.0).abs() <= 1.0, "{:?}", spans);
    }
    #[test]
    fn fold_threshold_matches_v1() {
        assert!(!should_fold(1, 3));
        assert!(!should_fold(3, 3));
        assert!(should_fold(4, 3));
        assert!(!should_fold(1, 0));
        assert!(should_fold(2, 0));
    }

    #[test]
    fn short_page_single_slice() {
        let spans = plan_slices(900.0, 1800.0, &[]);
        assert_eq!(spans, vec![(0.0, 900.0)]);
    }

    #[test]
    fn wechat_articles_use_mobile_chain_and_walled_list_does_not_swallow_them() {
        let cfg = json!({"block_walled_sites": true});
        assert!(is_wechat_article_url("https://mp.weixin.qq.com/s/abc?x=1"));
        assert!(!is_wechat_article_url(
            "https://mp.weixin.qq.com.attacker.net/s/abc"
        ));
        assert!(!walled("mp.weixin.qq.com", &cfg));
        assert!(walled("support.weixin.qq.com", &cfg));
        assert!(walled("m.q.qq.com", &cfg));
        assert!(is_verification_error(
            "action_failed: verification_page:https://mp.weixin.qq.com/mp/wappoc_appmsgcaptcha?x=1"
        ));
    }

    #[test]
    fn message_urls_reads_escaped_card_payloads_and_keeps_text_links() {
        let content = "<satori-qq:json data=\"{&quot;meta&quot;:{&quot;news&quot;:{&quot;preview&quot;:&quot;https://img.example/p.png&quot;,&quot;jumpUrl&quot;:&quot;https://example.org/a?id=1&quot;}}}\"/>";
        // 模拟宿主解析后的段（属性已反转义）。
        let value: Value = serde_json::from_str(
            &content
                .trim_start_matches("<satori-qq:json data=\"")
                .trim_end_matches("\"/>")
                .replace("&quot;", "\""),
        )
        .unwrap();
        let seg = json!({"type": "json", "data": {"data": value.to_string()}});
        let urls = message_urls("看 https://example.org/a?id=1", &json!([seg]));
        assert_eq!(urls, vec!["https://example.org/a?id=1"]);
        let bare = message_urls("b23.tv/6VRU27s", &json!([]));
        assert!(
            bare.is_empty(),
            "webshot only handles explicit http links: {bare:?}"
        );
    }

    #[test]
    fn toutiao_video_pages_are_never_screenshotted_but_articles_use_mobile_ssr() {
        assert!(always_video_page("https://m.toutiao.com/is/PoD5aqbVYMc/"));
        assert!(always_video_page(
            "https://www.toutiao.com/video/7697204038022136364/"
        ));
        assert!(always_video_page(
            "https://m.toutiao.com/i7697204038022136364/"
        ));
        assert!(!always_video_page(
            "https://www.toutiao.com/article/7671187880156578306/"
        ));
        assert_eq!(
            toutiao_mobile_url("https://www.toutiao.com/article/7671187880156578306/?wid=1")
                .as_deref(),
            Some("https://m.toutiao.com/article/7671187880156578306/?wid=1")
        );
        assert_eq!(
            toutiao_mobile_url("https://m.toutiao.com/w/1876628745217031/").as_deref(),
            Some("https://m.toutiao.com/w/1876628745217031/")
        );
        assert!(toutiao_mobile_url("https://www.toutiao.com/video/7697204038022136364/").is_none());
        assert!(toutiao_mobile_url("https://example.org/article/1").is_none());
        let claims = Some(vec![false]);
        assert!(claimed_by_video(
            0,
            "https://m.toutiao.com/is/PoD5aqbVYMc/",
            &claims
        ));
        assert!(claimed_by_video(
            0,
            "https://www.bilibili.com/video/BV1GJ411x7h7",
            &claims
        ));
        assert!(!claimed_by_video(
            0,
            "https://www.toutiao.com/article/7671187880156578306/",
            &claims
        ));
    }

    #[test]
    fn blank_capture_detection_catches_black_white_and_solid_but_keeps_content() {
        let solid = |w: u32, h: u32, rgb: [u8; 3]| {
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb(rgb)))
        };
        assert!(blank_image_reason(&solid(320, 200, [0, 0, 0])).is_some());
        assert!(blank_image_reason(&solid(320, 200, [255, 255, 255])).is_some());
        // 纯色但非黑非白的版面（如色块卡片页）不应被当作空白误杀。
        assert!(blank_image_reason(&solid(320, 200, [30, 80, 120])).is_none());
        // 全黑页面里 2% 的彩色条（头条视频页形状）仍判为空白。
        let mut dark = solid(400, 400, [0, 0, 0]).to_rgb8();
        for y in 0..8 {
            for x in 0..400 {
                dark.put_pixel(x, y, image::Rgb([255, 64, 58]));
            }
        }
        assert!(blank_image_reason(&image::DynamicImage::ImageRgb8(dark)).is_some());
        // 白底文章正文：有足够多的深色文字像素，不应误判。
        let mut article = solid(480, 600, [255, 255, 255]).to_rgb8();
        for y in (40..560).step_by(24) {
            for x in 40..420 {
                article.put_pixel(x, y, image::Rgb([20, 20, 20]));
                article.put_pixel(x, y + 1, image::Rgb([20, 20, 20]));
            }
        }
        assert!(blank_image_reason(&image::DynamicImage::ImageRgb8(article)).is_none());
    }
}
