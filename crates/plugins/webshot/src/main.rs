use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Map, Value, json};

const WALLED: &[&str] = &["douyin.com", "iesdouyin.com", "kuaishou.com", "xiaohongshu.com", "xhslink.com", "tiktok.com", "instagram.com", "facebook.com", "x.com", "twitter.com", "linkedin.com", "weibo.com", "zhihu.com", "xueqiu.com", "nga.cn", "ngabbs.com", "coolapk.com", "anibase.net", "mp.weixin.qq.com", "weixin.qq.com"];

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn cfg_str(cfg: &Value, key: &str, default: &str) -> String {
    cfg.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(default).to_string()
}
fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}
fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}
fn cfg_list(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

fn extract_urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find("http://").or_else(|| rest.find("https://")) {
        let tail = &rest[pos..];
        let end = tail.char_indices().find(|(_, c)| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | ')' | ']' | '，' | '。' | '；' | '、')).map(|(i, _)| i).unwrap_or(tail.len());
        let raw = tail[..end].trim_end_matches(|c: char| matches!(c, '.' | ',' | '!' | '?' | ';' | ':'));
        if raw.len() > 10 && !out.iter().any(|u| u == raw) { out.push(raw.to_string()); }
        rest = &tail[end..];
    }
    out
}

fn is_tracking_param(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    key.starts_with("utm_") || matches!(key.as_str(), "spm" | "scm" | "fbclid" | "gclid" | "msclkid" | "dclid" | "twclid" | "igshid" | "mc_cid" | "mc_eid" | "email_hash" | "trk" | "cnl" | "share_source" | "share_source_id" | "share_from" | "share_tag" | "share_token")
}

fn url_key(raw: &str) -> String {
    let no_frag = raw.split('#').next().unwrap_or(raw);
    let (base, query) = no_frag.split_once('?').unwrap_or((no_frag, ""));
    let mut pairs: Vec<(String, String)> = query.split('&').filter(|p| !p.is_empty()).filter_map(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        if is_tracking_param(k) { None } else { Some((k.to_string(), v.to_string())) }
    }).collect();
    pairs.sort();
    if pairs.is_empty() { base.to_string() } else {
        format!("{}?{}", base, pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&"))
    }
}

fn host_of(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.split('@').last().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    host.trim_matches('[').trim_matches(']').to_ascii_lowercase()
}

fn domain_matches(host: &str, suffix: &str) -> bool {
    let s = suffix.trim().trim_start_matches('.').to_ascii_lowercase();
    if s.is_empty() { return false; }
    host == s || host.ends_with(&format!(".{s}"))
}

fn ignored(host: &str, cfg: &Value) -> bool {
    cfg_list(cfg, "ignore_domains").iter().any(|d| domain_matches(host, d))
}

fn walled(host: &str, cfg: &Value) -> bool {
    cfg_bool(cfg, "block_walled_sites", true) && WALLED.iter().any(|d| domain_matches(host, d))
}

fn is_official(user: &str) -> bool {
    let lower = user.to_ascii_lowercase();
    lower.starts_with("openim") || lower.contains("openim") || lower.starts_with("wechat")
}

fn is_video_url(url: &str) -> bool {
    const VIDEO_HOSTS: &[&str] = &[
        "b23.tv", "bili2233.cn", "youtu.be", "youtube.com", "youtube-nocookie.com",
        "v.douyin.com", "jx.douyin.com", "iesdouyin.com", "douyin.com",
        "v.kuaishou.com", "v.kuaishou.cn", "kuaishou.com", "chenzhongtech.com",
        "xhslink.com", "xiaohongshu.com", "xhs.cn", "v.ixigua.com", "ixigua.com",
        "acfun.cn", "vm.tiktok.com", "vt.tiktok.com", "tiktok.com",
        "instagr.am", "instagram.com", "x.com", "twitter.com", "fb.watch", "facebook.com",
        "vimeo.com", "dai.ly", "dailymotion.com", "redd.it", "reddit.com",
        "bsky.app", "twitch.tv", "clips.twitch.tv", "nicovideo.jp", "nico.ms",
        "streamable.com", "loom.com", "snapchat.com",
    ];
    let host = host_of(url);
    VIDEO_HOSTS.iter().any(|d| domain_matches(&host, d))
}

fn prune_files(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return; };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries.flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok()).map(|t| (t, e.path())))
        .collect();
    files.sort_by_key(|(t, _)| *t);
    while files.len() > 40 { let (_, p) = files.remove(0); let _ = std::fs::remove_file(p); }
}

async fn claim_dedup(ctx: &PluginContext, cfg: &Value, login: &str, channel: &str, user: &str, url: &str) -> bool {
    let window = cfg_u64(cfg, "dedup_window_seconds", 600).min(7 * 86400) as i64;
    if window <= 0 { return true; }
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
        if owner == user { return false; }
        if now - at < window.min(30) { return false; }
    }
    map.insert(key, json!({"at": now, "user": user}));
    let _ = ctx.kv_set("dedup", Value::Object(map)).await;
    true
}

async fn capture_one(ctx: &PluginContext, cfg: &Value, url: &str, quote: Option<&str>, stamp: u128, idx: usize) -> Result<(), String> {
    let width = cfg_u64(cfg, "viewport_width", 1280).clamp(320, 1920) as u32;
    let max_h = cfg_u64(cfg, "max_height", 30000).clamp(600, 3000);
    let slice_h = cfg_u64(cfg, "slice_height", 1800).clamp(600, 3000);
    let height = max_h.min(slice_h) as u32;
    let scale = cfg.get("device_scale_factor").and_then(Value::as_f64).unwrap_or(1.0).clamp(1.0, 3.0);
    let timeout_secs = cfg_u64(cfg, "timeout_seconds", 30).clamp(5, 40);
    let rel = format!("out/shot/shot-{stamp}-{idx}.png");
    let dir = ctx.data_dir().join("out/shot");
    let _ = std::fs::create_dir_all(&dir);
    prune_files(&dir);
    let shot = ctx.screenshot_url(url, width, height, scale, &rel, timeout_secs * 1000).await.map_err(|e| e.to_string())?;
    if shot.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("截图服务未返回成功".into());
    }
    ctx.send_image(&rel, "shot.png", "image/png", None, quote).await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn reply(ctx: &PluginContext, text: &str, quote: Option<&str>) {
    let _ = ctx.call_timeout("send_message", json!({"text": text, "reply_to": quote}), 25_000).await;
}

struct Webshot;

#[async_trait::async_trait]
impl Plugin for Webshot {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("webshot manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" { return EventResult::default(); }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) { return EventResult::default(); }
        let quote = if event.message_id.is_empty() { None } else { Some(event.message_id.as_str()) };
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let manual = event.command.as_ref().is_some_and(|c| matches!(c.name.as_str(), "截图" | "webshot"));
        if manual {
            let cmd = event.command.as_ref().unwrap();
            let mut urls = extract_urls(&cmd.args);
            if urls.is_empty() { urls = extract_urls(&event.text); }
            if urls.is_empty() {
                if let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty()) {
                    if let Ok(value) = ctx.message_get(reply_id, Some(&event.channel_id)).await {
                        urls = value.get("text").and_then(Value::as_str).map(extract_urls).unwrap_or_default();
                    }
                }
            }
            if urls.is_empty() {
                reply(ctx, "用法：截图 <链接>，或引用一条含链接的消息再发「截图」。", quote).await;
                return EventResult { action: EventAction::Consume, rewrite_text: None };
            }
            urls.truncate(4);
            let mut sent = 0usize;
            for (idx, url) in urls.iter().enumerate() {
                let q = if idx == 0 { quote } else { None };
                match capture_one(ctx, &cfg, url, q, stamp, idx).await {
                    Ok(_) => sent += 1,
                    Err(error) => { reply(ctx, &format!("截图失败：{error}"), quote).await; }
                }
            }
            if sent > 0 { ctx.log("info", &format!("webshot manual sent {} for {:?}", sent, urls)); }
            return EventResult { action: EventAction::Consume, rewrite_text: None };
        }
        let group = event.group_id.clone().filter(|g| !g.is_empty());
        if let Some(group) = &group {
            if cfg_list(&cfg, "manual_channels").iter().any(|g| g.trim() == group) { return EventResult::default(); }
        }
        if cfg_bool(&cfg, "skip_official_bots", true) && is_official(&event.user_id) { return EventResult::default(); }
        let candidates: Vec<String> = extract_urls(&event.text).into_iter().take(4).collect();
        if candidates.is_empty() { return EventResult::default(); }
        let channel = group.clone().unwrap_or_else(|| event.channel_id.clone());
        let mut sent = 0usize;
        for (idx, url) in candidates.iter().enumerate() {
            let host = host_of(url);
            if host.is_empty() || ignored(&host, &cfg) || walled(&host, &cfg) || is_video_url(url) { continue; }
            if !claim_dedup(ctx, &cfg, &event.login_id, &channel, &event.user_id, url).await { continue; }
            let q = if idx == 0 { quote } else { None };
            match capture_one(ctx, &cfg, url, q, stamp, idx).await {
                Ok(_) => sent += 1,
                Err(error) => ctx.log("warn", &format!("webshot auto failed {url}: {error}")),
            }
        }
        if sent > 0 { ctx.log("info", &format!("webshot auto sent {} for {channel}", sent)); }
        EventResult::default()
    }
}

fn main() {
    acumen_sdk::run(Webshot);
}
