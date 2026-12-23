use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use url::Url;

mod bilibili;
mod extract;
mod links;
mod ytdlp;
use links::Platform;

const MAX_LINKS: usize = 10;
const MAX_RAW_CANDIDATES: usize = MAX_LINKS * 4;
const REPEAT_WINDOW_SECONDS: i64 = 600;
const CROSS_REQUESTER_WINDOW_SECONDS: i64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    enabled: bool,
    max_size_mb: u64,
    prefer_quality: u32,
    send: String,
    max_videos_per_message: usize,
    interval_min_seconds: u64,
    interval_max_seconds: u64,
    timeout_seconds: u64,
    max_duration_seconds: u64,
    cookie: String,
    platforms: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            max_size_mb: 80,
            prefer_quality: 64,
            send: "bubble".into(),
            max_videos_per_message: 3,
            interval_min_seconds: 0,
            interval_max_seconds: 0,
            timeout_seconds: 300,
            max_duration_seconds: 0,
            cookie: String::new(),
            platforms: vec!["bilibili".into()],
        }
    }
}

impl Config {
    fn from_value(v: &Value) -> Self {
        let mut cfg = Config::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) { cfg.enabled = b; }
        if let Some(n) = v.get("max_size_mb").and_then(Value::as_u64) { cfg.max_size_mb = n.clamp(1, 64); }
        if let Some(n) = v.get("prefer_quality").and_then(Value::as_u64) { cfg.prefer_quality = n as u32; }
        if let Some(s) = v.get("send").and_then(Value::as_str) { cfg.send = s.to_string(); }
        if let Some(n) = v.get("max_videos_per_message").and_then(Value::as_u64) { cfg.max_videos_per_message = n as usize; }
        if let Some(n) = v.get("interval_min_seconds").and_then(Value::as_u64) { cfg.interval_min_seconds = n.min(600); }
        if let Some(n) = v.get("interval_max_seconds").and_then(Value::as_u64) { cfg.interval_max_seconds = n.min(600); }
        if let Some(n) = v.get("timeout_seconds").and_then(Value::as_u64) { cfg.timeout_seconds = n; }
        if let Some(n) = v.get("max_duration_seconds").and_then(Value::as_u64) { cfg.max_duration_seconds = n; }
        if let Some(s) = v.get("cookie").and_then(Value::as_str) { cfg.cookie = s.to_string(); }
        if let Some(arr) = v.get("platforms").and_then(Value::as_array) {
            let list: Vec<String> = arr.iter().filter_map(Value::as_str).map(str::to_string).collect();
            if !list.is_empty() { cfg.platforms = list; }
        }
        cfg
    }
    fn budget(&self) -> Duration { Duration::from_secs(self.timeout_seconds.clamp(30, 1800)) }
    fn max_links(&self) -> usize {
        if self.max_videos_per_message == 0 { MAX_LINKS } else { self.max_videos_per_message.min(MAX_LINKS) }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Taken {
    target_id: String,
    #[serde(default)]
    requester: String,
    #[serde(alias = "bvid")]
    video: String,
    created_ts: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct State { #[serde(default)] takes: Vec<Taken> }

static IN_FLIGHT: LazyLock<Mutex<HashSet<(String, String)>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn state_path(ctx: &PluginContext) -> PathBuf { ctx.data_dir().join("state.json") }

fn load_state(ctx: &PluginContext) -> State {
    std::fs::read_to_string(state_path(ctx)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_state(ctx: &PluginContext, state: &State) {
    let dir = ctx.data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let tmp = dir.join(format!("state.json.tmp-{}", std::process::id()));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, state_path(ctx));
        }
    }
}

struct Lease { key: (String, String), requester: String }

impl Lease {
    fn claim(ctx: &PluginContext, target: &str, requester: &str, video: &str) -> Option<Self> {
        let key = (target.to_string(), video.to_string());
        if !IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).insert(key.clone()) { return None; }
        let now = chrono::Utc::now().timestamp();
        let state = load_state(ctx);
        let blocked = state.takes.iter().any(|t| {
            if t.target_id != key.0 || t.video != key.1 { return false; }
            let window = if t.requester == requester { REPEAT_WINDOW_SECONDS } else { CROSS_REQUESTER_WINDOW_SECONDS };
            t.created_ts >= now - window
        });
        if blocked {
            IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            return None;
        }
        Some(Self { key, requester: requester.to_string() })
    }
    fn complete(self, ctx: &PluginContext) {
        let now = chrono::Utc::now().timestamp();
        let mut state = load_state(ctx);
        state.takes.retain(|t| t.created_ts >= now - REPEAT_WINDOW_SECONDS);
        state.takes.push(Taken { target_id: self.key.0.clone(), requester: self.requester.clone(), video: self.key.1.clone(), created_ts: now });
        save_state(ctx, &state);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
    }
}

struct Candidate { route: links::Route, url: Url }

fn candidates_from_links<'a>(links_in: impl IntoIterator<Item = String>, cfg: &'a Config) -> Vec<Candidate> {
    let enabled: HashSet<Platform> = cfg.platforms.iter().filter_map(|id| Platform::from_config(id)).collect();
    let mut seen = HashSet::new();
    links_in.into_iter().filter_map(|raw| {
        let mut url = Url::parse(&raw).ok()?;
        let route = links::route(&url)?;
        if !enabled.contains(&route.platform) { return None; }
        url.set_fragment(None);
        let dedupe_key = route.key.clone().unwrap_or_else(|| url.as_str().to_string());
        if !seen.insert((route.platform, dedupe_key)) { return None; }
        Some(Candidate { route, url })
    }).take(MAX_RAW_CANDIDATES).collect()
}

fn user_agent(platform: Platform) -> &'static str {
    match platform {
        Platform::Kuaishou => "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
        Platform::Douyin => "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1",
        _ => "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36",
    }
}

async fn follow_location(ctx: &PluginContext, start: &Url) -> Result<Url, String> {
    let mut current = start.clone();
    for _ in 0..6 {
        let ua = user_agent(Platform::Bilibili);
        let headers = json!({ "User-Agent": ua, "Accept": "*/*" });
        let head = ctx.http_request_with_timeout("HEAD", current.as_str(), headers.clone(), None, 2048, 10_000).await
            .map_err(|e| format!("短链解析失败：{e}"))?;
        let status = head.get("status").and_then(Value::as_u64).unwrap_or(0);
        let mut location = head.get("headers").and_then(|h| h.get("location")).and_then(Value::as_str).map(str::to_string);
        if location.is_none() && !(300..400).contains(&status) {
            if let Ok(get) = ctx.http_request_with_timeout("GET", current.as_str(), headers, None, 4096, 10_000).await {
                let gs = get.get("status").and_then(Value::as_u64).unwrap_or(0);
                if (300..400).contains(&gs) {
                    location = get.get("headers").and_then(|h| h.get("location")).and_then(Value::as_str).map(str::to_string);
                } else if gs >= 400 {
                    return Err(format!("短链返回 HTTP {gs}"));
                }
            }
        }
        match location {
            Some(loc) if !loc.trim().is_empty() => {
                let next = Url::parse(current.as_str()).and_then(|base| base.join(loc.trim()));
                match next {
                    Ok(next) => { current = next; }
                    Err(_) => return Err("短链跳转地址无效".into()),
                }
            }
            _ => {
                if (200..300).contains(&status) { return Ok(current); }
                return Err(format!("短链没有给出跳转地址（HTTP {status}）"));
            }
        }
    }
    Err("短链跳转次数过多".into())
}

async fn resolve(ctx: &PluginContext, candidate: Candidate) -> Result<(Platform, String, Url), String> {
    let platform = candidate.route.platform;
    let mut url = candidate.url;
    let _ = url.set_scheme("https");
    url.set_fragment(None);
    let id = if let Some(id) = candidate.route.key {
        id
    } else {
        let landing = follow_location(ctx, &url).await?;
        let id = links::route(&landing)
            .filter(|r| r.platform == platform)
            .and_then(|r| r.key)
            .ok_or_else(|| "分享短链没有落到同平台的作品页".to_string())?;
        url = landing;
        id
    };
    if !links::normalize(platform, &id, &mut url) {
        return Err("作品地址归一化失败".into());
    }
    Ok((platform, id, url))
}

fn sanitize_title(title: &str) -> String {
    let clean: String = title.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t') { '_' } else { c }).collect();
    let trimmed = clean.trim().trim_matches('.').trim();
    let name: String = trimmed.chars().take(60).collect();
    if name.is_empty() { "video".into() } else { name }
}

struct JobDir(PathBuf);
impl Drop for JobDir {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

async fn take_one(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope, candidate: Candidate, seen: &mut HashSet<String>) -> Result<bool, String> {
    let _ = event;
    let timeout = cfg.budget();
    let work = async {
        let (platform, id, url) = resolve(ctx, candidate).await?;
        let key = format!("{}:{id}", platform.id());
        if !seen.insert(key.clone()) { return Ok(false); }
        let target = event.group_id.clone().map_or_else(|| format!("u:{}", event.user_id), |g| format!("g:{g}"));
        let Some(lease) = Lease::claim(ctx, &target, &event.user_id, &key) else { return Ok(false); };
        let data = ctx.data_dir();
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let job = JobDir(data.join("jobs").join(format!("job-{stamp:032x}")));
        std::fs::create_dir_all(&job.0).map_err(|e| format!("建立临时目录失败：{e}"))?;
        let cap = cfg.max_size_mb.clamp(1, 64) * 1_048_576;
        let artifact = if platform == Platform::Bilibili {
            match bilibili::fetch(ctx, &id, &data, &job.0, cap, cfg.prefer_quality, cfg.max_duration_seconds, timeout, &cfg.cookie).await {
                Ok(artifact) => artifact,
                Err(native_error) => {
                    ctx.log("info", &format!("B 站原生接口未成（{native_error}），回退 yt-dlp"));
                    ytdlp::fetch(platform, url.as_str(), &job.0, cap, cfg.prefer_quality, cfg.max_duration_seconds, timeout, &cfg.cookie).await?
                }
            }
        } else {
            ytdlp::fetch(platform, url.as_str(), &job.0, cap, cfg.prefer_quality, cfg.max_duration_seconds, timeout, &cfg.cookie).await?
        };
        let rel = artifact.path.strip_prefix(&data).map(|p| p.to_string_lossy().to_string())
            .map_err(|_| "产物不在插件数据目录内".to_string())?;
        let name = format!("{}.mp4", sanitize_title(&artifact.title));
        let mode = cfg.send.as_str();
        let mut sent = false;
        let mut last_err: Option<ProtoError> = None;
        if matches!(mode, "bubble" | "both") {
            match ctx.send_video(&rel, &name, "video/mp4", None, None).await {
                Ok(_) => sent = true,
                Err(error) => { ctx.log("warn", &format!("视频气泡没发出去：{error}")); last_err = Some(error); }
            }
        }
        if matches!(mode, "file" | "both") {
            match ctx.send_file(&rel, &name, "video/mp4", None, None).await {
                Ok(_) => sent = true,
                Err(error) => { ctx.log("warn", &format!("视频文件没发出去：{error}")); last_err = Some(error); }
            }
        }
        if !sent {
            return Err(format!("成品没有发出去：{}", last_err.map(|e| e.to_string()).unwrap_or_default()));
        }
        lease.complete(ctx);
        ctx.log("info", &format!("已取片：{key}（{} · {:.1} MiB）", artifact.note, artifact.size as f64 / 1_048_576.0));
        Ok(true)
    };
    match tokio::time::timeout(timeout, work).await {
        Ok(result) => result,
        Err(_) => Err("取片总预算已用完".into()),
    }
}

async fn process_links(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope, links_in: Vec<String>) {
    let candidates = candidates_from_links(links_in, cfg);
    if candidates.is_empty() { return; }
    let limit = cfg.max_links();
    let mut remaining = candidates.into_iter();
    let mut seen = HashSet::new();
    let mut attempted = 0usize;
    let mut delay_before_next = false;
    while attempted < limit {
        let Some(candidate) = remaining.next() else { break; };
        if delay_before_next {
            let a = cfg.interval_min_seconds.min(600);
            let b = cfg.interval_max_seconds.min(600);
            let (lo, hi) = (a.min(b), a.max(b));
            if hi > 0 {
                let span = (hi - lo + 1) as u128;
                let r = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) as u128;
                let wait = lo + (r % span) as u64;
                if wait > 0 { tokio::time::sleep(Duration::from_secs(wait)).await; }
            }
        }
        let platform = candidate.route.platform.id();
        match take_one(ctx, cfg, event, candidate, &mut seen).await {
            Ok(true) => { attempted += 1; delay_before_next = true; }
            Ok(false) => {}
            Err(error) => {
                attempted += 1;
                delay_before_next = true;
                ctx.log("warn", &format!("{platform} 取片失败：{error}"));
            }
        }
    }
}

async fn reply_hint(ctx: &PluginContext, event: &EventEnvelope, text: &str) {
    let quote = if event.message_id.is_empty() { None } else { Some(event.message_id.clone()) };
    let _ = ctx.call_timeout("send_message", json!({ "text": text, "reply_to": quote }), 25_000).await;
}

struct VideoParse;

#[async_trait::async_trait]
impl Plugin for VideoParse {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("video_parse manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" { return EventResult::default(); }
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled { return EventResult::default(); }
        let is_manual = event.command.as_ref().is_some_and(|c| matches!(c.name.as_str(), "取片" | "视频解析" | "解析视频"));
        if !is_manual {
            // 截图指令或多链接消息不抢 webshot 的手动请求
            if event.command.as_ref().is_some_and(|c| matches!(c.name.as_str(), "截图" | "webshot")) {
                return EventResult::default();
            }
            let links = extract::message_links(&event.text, &event.segments);
            if !links.is_empty() {
                process_links(ctx, &cfg, &event, links).await;
            }
            return EventResult::default();
        }
        let args = event.command.as_ref().map(|c| c.args.clone()).unwrap_or_default();
        let mut links = Vec::new();
        for url in extract::find_video_urls(&args) { links.push(url); }
        if links.is_empty() {
            for url in extract::find_video_urls(&event.text) { links.push(url); }
        }
        if let Some(reply) = event.reply_to.as_deref().filter(|s| !s.is_empty()) {
            if let Ok(value) = ctx.message_get(reply, Some(&event.channel_id)).await {
                if let Some(text) = value.get("text").and_then(Value::as_str) {
                    for url in extract::find_video_urls(text) { links.push(url); }
                }
                if let Some(segments) = value.get("segments") {
                    for url in extract::message_links("", segments) { links.push(url); }
                }
            }
        }
        links.sort(); links.dedup();
        links.retain(|raw| Url::parse(raw).ok().and_then(|u| links::route(&u)).is_some());
        if links.is_empty() {
            reply_hint(ctx, &event, "用法：取片 <视频作品链接>\n也可以引用一条包含视频链接的消息；当前链接不在支持的作品页/分享短链范围。").await;
        } else {
            process_links(ctx, &cfg, &event, links).await;
        }
        EventResult { action: EventAction::Consume, rewrite_text: None }
    }

    async fn on_service(&self, ctx: &PluginContext, service: &str, method: &str, params: Value) -> Result<Value, ProtoError> {
        if service != "video_parse" || method != "take" {
            return Err(ProtoError::new("unsupported", format!("video_parse.{method} not supported")));
        }
        let url = params.get("url").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
        let mut parsed = Url::parse(url).map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
        let route = links::route(&parsed).ok_or_else(|| ProtoError::new("bad_params", "unsupported video url"))?;
        parsed.set_fragment(None);
        let cfg = Config::from_value(&ctx.config());
        let event = EventEnvelope {
            topic: "service".into(),
            channel_id: params.get("channel_id").and_then(Value::as_str).unwrap_or("").to_string(),
            group_id: params.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
            user_id: params.get("user_id").and_then(Value::as_str).unwrap_or("").to_string(),
            ..Default::default()
        };
        let candidate = Candidate { route, url: parsed };
        let mut seen = HashSet::new();
        match take_one(ctx, &cfg, &event, candidate, &mut seen).await {
            Ok(delivered) => Ok(json!({"ok": true, "delivered": delivered})),
            Err(error) => Err(ProtoError::new("video_failed", error)),
        }
    }
}

fn main() { acumen_sdk::run(VideoParse); }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_limits_and_intervals() {
        let cfg = Config::from_value(&json!({"max_size_mb": 999, "interval_max_seconds": 9000, "platforms": ["YT"]}));
        assert_eq!(cfg.max_size_mb, 64);
        assert_eq!(cfg.interval_max_seconds, 600);
        assert!(Platform::from_config("YT").is_some());
    }
}
