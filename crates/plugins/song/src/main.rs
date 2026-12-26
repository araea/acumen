use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde::Deserialize;
use serde_json::{Value, json};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const DEFAULT_SEARCH_API: &str = "https://api.bilibili.com/x/web-interface/search/type";
const DEFAULT_SPI_API: &str = "https://api.bilibili.com/x/frontend/finger/spi";
const BUVID_TTL: Duration = Duration::from_secs(86_400);

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
struct Config {
    enabled: bool,
    model: String,
    candidates: u32,
    max_seconds: u64,
    timeout_seconds: u64,
    llm_api_base: String,
    llm_api_key: String,
    search_api: String,
    spi_api: String,
    sources: Vec<String>,
    netease_api: String,
    netease_media_api: String,
    bilibili_cookie: String,
    netease_cookie: String,
}

const DEFAULT_NETEASE_API: &str = "https://music.163.com/api/search/get/web";
const DEFAULT_NETEASE_MEDIA: &str = "https://music.163.com/song/media/outer/url?id=";

impl Config {
    fn from_value(v: &Value) -> Self {
        let mut cfg = Config {
            enabled: true,
            model: "deepseek/deepseek-flash".into(),
            candidates: 10,
            max_seconds: 600,
            timeout_seconds: 30,
            sources: vec!["bilibili".into(), "netease".into()],
            ..Default::default()
        };
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = b;
        }
        if let Some(s) = v.get("model").and_then(Value::as_str) {
            cfg.model = s.to_string();
        }
        if let Some(n) = v.get("candidates").and_then(Value::as_u64) {
            cfg.candidates = n as u32;
        }
        if let Some(n) = v.get("max_seconds").and_then(Value::as_u64) {
            cfg.max_seconds = n;
        }
        if let Some(n) = v.get("timeout_seconds").and_then(Value::as_u64) {
            cfg.timeout_seconds = n;
        }
        if let Some(s) = v.get("llm_api_base").and_then(Value::as_str) {
            cfg.llm_api_base = s.to_string();
        }
        if let Some(s) = v.get("llm_api_key").and_then(Value::as_str) {
            cfg.llm_api_key = s.to_string();
        }
        if let Some(s) = v
            .get("search_api")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cfg.search_api = s.to_string();
        }
        if let Some(s) = v
            .get("spi_api")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cfg.spi_api = s.to_string();
        }
        if let Some(a) = v.get("sources").and_then(Value::as_array) {
            let list: Vec<String> = a
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s == "bilibili" || s == "netease")
                .collect();
            if !list.is_empty() {
                cfg.sources = list;
            }
        }
        if let Some(s) = v
            .get("netease_api")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cfg.netease_api = s.to_string();
        }
        if let Some(s) = v
            .get("netease_media_api")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            cfg.netease_media_api = s.to_string();
        }
        if let Some(s) = v.get("bilibili_cookie").and_then(Value::as_str) {
            cfg.bilibili_cookie = s.trim().to_string();
        }
        if let Some(s) = v.get("netease_cookie").and_then(Value::as_str) {
            cfg.netease_cookie = s.trim().to_string();
        }
        cfg
    }
    fn search_api(&self) -> &str {
        if self.search_api.is_empty() {
            DEFAULT_SEARCH_API
        } else {
            &self.search_api
        }
    }
    fn spi_api(&self) -> &str {
        if self.spi_api.is_empty() {
            DEFAULT_SPI_API
        } else {
            &self.spi_api
        }
    }
    fn netease_api(&self) -> &str {
        if self.netease_api.is_empty() {
            DEFAULT_NETEASE_API
        } else {
            &self.netease_api
        }
    }
    fn netease_media_api(&self) -> &str {
        if self.netease_media_api.is_empty() {
            DEFAULT_NETEASE_MEDIA
        } else {
            &self.netease_media_api
        }
    }
    fn has_source(&self, source: &str) -> bool {
        self.sources.iter().any(|s| s == source)
    }
    fn netease_media_url(&self, id: &str) -> String {
        let base = self.netease_media_api();
        if base.contains("{id}") {
            base.replace("{id}", id)
        } else {
            format!("{base}{id}")
        }
    }
}

#[derive(Debug, Clone)]
struct Candidate {
    bvid: String,
    song_id: String,
    source: String,
    title: String,
    author: String,
    duration: u64,
    play: u64,
}

static BUVID: Mutex<Option<(String, Instant)>> = Mutex::new(None);

fn clean_title(raw: &str) -> String {
    let mut text = raw.to_string();
    for (from, to) in [
        ("<em class=\"keyword\">", ""),
        ("</em>", ""),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&nbsp;", " "),
        ("&amp;", "&"),
    ] {
        text = text.replace(from, to);
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn duration_seconds(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse().ok();
    }
    let mut total = 0u64;
    for part in text.split(':') {
        total = total
            .checked_mul(60)?
            .checked_add(part.trim().parse().ok()?)?;
    }
    Some(total)
}

async fn fresh_buvid(ctx: &PluginContext, cfg: &Config) -> Result<String, String> {
    let headers = json!({ "User-Agent": UA, "Referer": "https://search.bilibili.com" });
    let resp = ctx
        .http_request_with_timeout("GET", cfg.spi_api(), headers, None, 65_536, 10_000)
        .await
        .map_err(|e| e.to_string())?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if !(200..300).contains(&status) {
        return Err(format!("领 Cookie 失败（HTTP {status}）"));
    }
    let body = resp.get("body").and_then(Value::as_str).unwrap_or("");
    let value: Value =
        serde_json::from_str(body).map_err(|e| format!("Cookie 响应不是 JSON：{e}"))?;
    let code = value.get("code").and_then(Value::as_i64).unwrap_or(-1);
    let buvid3 = value
        .pointer("/data/b_3")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("领 Cookie 失败（{code}）"))?
        .to_string();
    if let Ok(mut guard) = BUVID.lock() {
        *guard = Some((buvid3.clone(), Instant::now()));
    }
    Ok(buvid3)
}

async fn buvid(ctx: &PluginContext, cfg: &Config) -> Result<String, String> {
    if let Ok(guard) = BUVID.lock() {
        if let Some((value, at)) = guard.as_ref() {
            if at.elapsed() < BUVID_TTL {
                return Ok(value.clone());
            }
        }
    }
    fresh_buvid(ctx, cfg).await
}

async fn fetch_search(
    ctx: &PluginContext,
    cfg: &Config,
    keyword: &str,
    cookie: &str,
    page_size: u32,
) -> Result<Vec<Candidate>, String> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("search_type", "video")
        .append_pair("keyword", keyword)
        .append_pair("page", "1")
        .append_pair("page_size", &page_size.to_string())
        .finish();
    let url = format!("{}?{query}", cfg.search_api());
    let mut cookie_header = format!("buvid3={cookie}");
    if !cfg.bilibili_cookie.trim().is_empty() {
        cookie_header.push_str("; ");
        cookie_header.push_str(cfg.bilibili_cookie.trim());
    }
    let headers = json!({
        "User-Agent": UA,
        "Referer": "https://search.bilibili.com",
        "Cookie": cookie_header,
    });
    let resp = ctx
        .http_request_with_timeout("GET", &url, headers, None, 1024 * 1024, 12_000)
        .await
        .map_err(|e| format!("B 站搜索请求失败：{e}"))?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if matches!(status, 412 | 429) {
        return Err("B 站风控拦下了这次搜索".into());
    }
    if !(200..300).contains(&status) {
        return Err(format!("B 站搜索返回 HTTP {status}"));
    }
    let body = resp.get("body").and_then(Value::as_str).unwrap_or("");
    let envelope: Value =
        serde_json::from_str(body).map_err(|e| format!("搜索响应不是 JSON：{e}"))?;
    let code = envelope.get("code").and_then(Value::as_i64).unwrap_or(-1);
    if code != 0 {
        let msg = envelope
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("");
        return Err(format!("B 站搜索回了个错误（{code} {msg}）"));
    }
    let mut list = Vec::new();
    if let Some(items) = envelope.pointer("/data/result").and_then(Value::as_array) {
        for item in items {
            let bvid = item.get("bvid").and_then(Value::as_str).unwrap_or("");
            let title = item.get("title").and_then(Value::as_str).unwrap_or("");
            if bvid.is_empty() || title.is_empty() {
                continue;
            }
            let duration =
                duration_seconds(item.get("duration").and_then(Value::as_str).unwrap_or(""))
                    .unwrap_or(0);
            if duration == 0 {
                continue;
            }
            list.push(Candidate {
                bvid: bvid.to_string(),
                song_id: String::new(),
                source: "bilibili".to_string(),
                title: clean_title(title),
                author: item
                    .get("author")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                duration,
                play: item.get("play").and_then(Value::as_u64).unwrap_or(0),
            });
        }
    }
    Ok(list)
}

async fn search_videos(
    ctx: &PluginContext,
    cfg: &Config,
    keyword: &str,
    page_size: u32,
) -> Result<Vec<Candidate>, String> {
    let cookie = buvid(ctx, cfg).await?;
    match fetch_search(ctx, cfg, keyword, &cookie, page_size).await {
        Ok(list) => Ok(list),
        Err(first) => {
            let fresh = fresh_buvid(ctx, cfg).await?;
            fetch_search(ctx, cfg, keyword, &fresh, page_size)
                .await
                .map_err(|second| format!("B 站搜索两次都没成（{first} / {second}）"))
        }
    }
}

async fn search_netease(
    ctx: &PluginContext,
    cfg: &Config,
    keyword: &str,
    limit: u32,
) -> Result<Vec<Candidate>, String> {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("s", keyword)
        .append_pair("type", "1")
        .append_pair("limit", &limit.to_string())
        .append_pair("offset", "0")
        .finish();
    let sep = if cfg.netease_api().contains('?') {
        '&'
    } else {
        '?'
    };
    let url = format!("{}{sep}{query}", cfg.netease_api());
    let mut headers = json!({
        "User-Agent": UA,
        "Referer": "https://music.163.com/",
    });
    if !cfg.netease_cookie.trim().is_empty() {
        headers["Cookie"] = json!(cfg.netease_cookie.trim());
    }
    let resp = ctx
        .http_request_with_timeout("GET", &url, headers, None, 1024 * 1024, 8_000)
        .await
        .map_err(|e| format!("网易云搜索请求失败：{e}"))?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if !(200..300).contains(&status) {
        return Err(format!("网易云搜索返回 HTTP {status}"));
    }
    let body = resp.get("body").and_then(Value::as_str).unwrap_or("");
    let envelope: Value =
        serde_json::from_str(body).map_err(|e| format!("网易云搜索响应不是 JSON：{e}"))?;
    let code = envelope.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code != 200 && code != 0 {
        let msg = envelope
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("");
        return Err(format!("网易云搜索返回错误（{code} {msg}）"));
    }
    let mut out = Vec::new();
    if let Some(items) = envelope.pointer("/result/songs").and_then(Value::as_array) {
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if name.is_empty() {
                continue;
            }
            let artists: Vec<String> = item
                .get("artists")
                .or_else(|| item.get("ar"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.get("name").and_then(Value::as_str))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let artist = artists.join("/");
            let duration_ms = item
                .get("duration")
                .or_else(|| item.get("dt"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let duration = duration_ms / 1000;
            if duration == 0 {
                continue;
            }
            let title = if artist.is_empty() {
                name.to_string()
            } else {
                format!("{name} - {artist}")
            };
            out.push(Candidate {
                bvid: String::new(),
                song_id: id.to_string(),
                source: "netease".into(),
                title,
                author: artist,
                duration,
                play: 0,
            });
        }
    }
    Ok(out)
}

fn extract_netease_id(raw: &str) -> Option<String> {
    let url = raw.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    if !url.contains("music.163.com") {
        return None;
    }
    // 支持 /song?id=123 与 /song/123 两种形式
    if let Some(rest) = url.split("id=").nth(1) {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    if let Some(pos) = url.find("/song/") {
        let rest = &url[pos + 6..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    None
}

async fn deliver_netease_audio(
    ctx: &PluginContext,
    cfg: &Config,
    cand: &Candidate,
) -> Result<(), String> {
    let url = cfg.netease_media_url(&cand.song_id);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let data_dir = ctx.data_dir();
    let out_dir = data_dir.join("out");
    let _ = std::fs::create_dir_all(&out_dir);
    let rel_part = format!("out/net-{stamp:032x}.part");
    let rel_out = format!("out/net-{stamp:032x}.mp3");
    let mut headers = json!({ "User-Agent": UA, "Referer": "https://music.163.com/" });
    if !cfg.netease_cookie.trim().is_empty() {
        headers["Cookie"] = json!(cfg.netease_cookie.trim());
    }
    let result: Result<(), String> = async {
        let downloaded = ctx
            .http_download(&url, &rel_part, headers, 32 * 1024 * 1024)
            .await
            .map_err(|e| format!("下载失败：{e}"))?;
        if downloaded.get("saved").and_then(Value::as_bool) != Some(true) {
            let status = downloaded
                .get("status")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            return Err(format!("下载失败：HTTP {status}"));
        }
        let bytes =
            std::fs::read(data_dir.join(&rel_part)).map_err(|e| format!("读取下载失败：{e}"))?;
        if bytes.len() < 16 * 1024 {
            return Err("返回内容太小，不像音频".into());
        }
        let looks_audio = bytes.starts_with(b"ID3")
            || bytes.starts_with(b"fLaC")
            || (bytes.len() > 1 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0);
        if !looks_audio {
            return Err("返回内容不是音频（可能需要登录或无版权）".into());
        }
        let output = data_dir.join(&rel_out);
        std::fs::write(&output, &bytes).map_err(|e| format!("写入音频失败：{e}"))?;
        let file_name = format!("{}.mp3", sanitize_name(&cand.title));
        ctx.send_file(&rel_out, &file_name, "audio/mpeg", None, None)
            .await
            .map_err(|e| format!("发送失败：{e}"))?;
        ctx.log(
            "info",
            &format!("网易云点歌已送达：{}（{}）", cand.title, file_name),
        );
        Ok(())
    }
    .await;
    let _ = std::fs::remove_file(data_dir.join(&rel_part));
    let _ = std::fs::remove_file(data_dir.join(&rel_out));
    result
}

async fn deliver_video_parse(
    ctx: &PluginContext,
    cand: &Candidate,
    event: &EventEnvelope,
) -> Result<(), String> {
    let url = format!("https://www.bilibili.com/video/{}", cand.bvid);
    let params = json!({
        "url": url,
        "channel_id": event.channel_id,
        "group_id": event.group_id,
        "user_id": event.user_id,
        "skip_duration_limit": true,
    });
    let result = ctx
        .service_call_with_timeout("video_parse", "take", params, 175_000)
        .await
        .map_err(|e| format!("取片失败：{e}"))?;
    if result.get("delivered").and_then(Value::as_bool) == Some(true) {
        ctx.log(
            "info",
            &format!("点歌已送达：{} ({})", cand.title, cand.bvid),
        );
        Ok(())
    } else {
        Err("取片服务没有送出成品".into())
    }
}

fn format_duration(seconds: u64) -> String {
    let (h, rest) = (seconds / 3600, seconds % 3600);
    let (m, s) = (rest / 60, rest % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

async fn pick_model(
    ctx: &PluginContext,
    cfg: &Config,
    keyword: &str,
    pool: &[Candidate],
) -> Option<usize> {
    if cfg.llm_api_base.trim().is_empty() || pool.is_empty() {
        return None;
    }
    let list = pool
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                "{}. {} | {} | {} | {}",
                i + 1,
                c.title,
                c.author,
                format_duration(c.duration),
                c.play
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let prompt = format!(
        "群友点歌：{keyword}\n候选：\n{list}\n只回一个最贴近点歌意图的编号（1-{}），没合适的回 0。",
        pool.len()
    );
    let model = cfg
        .model
        .rsplit('/')
        .next()
        .unwrap_or(&cfg.model)
        .to_string();
    let url = format!(
        "{}/chat/completions",
        cfg.llm_api_base.trim_end_matches('/')
    );
    let body = json!({
        "model": model,
        "messages": [{ "role": "user", "content": prompt }],
        "temperature": 0,
        "max_tokens": 8
    })
    .to_string();
    let headers = json!({
        "Content-Type": "application/json",
        "Authorization": format!("Bearer {}", cfg.llm_api_key)
    });
    let timeout = cfg.timeout_seconds.clamp(5, 120) * 1000;
    let resp = match ctx
        .http_request_with_timeout("POST", &url, headers, Some(&body), 65_536, timeout)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            ctx.log("warn", &format!("挑歌请求失败 {url}: {e}"));
            return None;
        }
    };
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    let body = resp.get("body").and_then(Value::as_str).unwrap_or("");
    let value: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(e) => {
            ctx.log(
                "warn",
                &format!("挑歌响应非 JSON ({status}): {e} body={body}"),
            );
            return None;
        }
    };
    let content = value
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    let trimmed = content.trim();
    let digits: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit() || c.is_whitespace())
        .filter(|c| c.is_ascii_digit())
        .collect();
    let mut numbers: Vec<usize> = Vec::new();
    if let Ok(n) = digits.parse::<usize>() {
        numbers.push(n);
    }
    let mut current = String::new();
    for ch in content.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            if let Ok(n) = current.parse::<usize>() {
                numbers.push(n);
            }
            current.clear();
        }
    }
    let number = numbers.into_iter().find(|n| (1..=pool.len()).contains(n));
    match number {
        Some(n) => {
            ctx.log("info", &format!("挑歌模型返回 {n}"));
            Some(n - 1)
        }
        None => {
            ctx.log("warn", &format!("挑歌响应没有有效编号: {body}"));
            None
        }
    }
}

async fn request_song(
    ctx: &PluginContext,
    cfg: &Config,
    keyword: &str,
    event: &EventEnvelope,
) -> Result<(), String> {
    let trimmed = keyword.trim();
    // 网易云直链：尽量直接下载成品音频
    if let Some(id) = extract_netease_id(trimmed) {
        let cand = Candidate {
            bvid: String::new(),
            song_id: id.clone(),
            source: "netease".into(),
            title: format!("网易云-{id}"),
            author: String::new(),
            duration: 0,
            play: 0,
        };
        match deliver_netease_audio(ctx, cfg, &cand).await {
            Ok(()) => return Ok(()),
            Err(error) => ctx.log(
                "warn",
                &format!("网易云直链下载失败，改走 video_parse：{error}"),
            ),
        }
        let params = json!({
            "url": trimmed, "channel_id": event.channel_id, "group_id": event.group_id,
            "user_id": event.user_id, "skip_duration_limit": true,
        });
        let result = ctx
            .service_call_with_timeout("video_parse", "take", params, 175_000)
            .await
            .map_err(|e| format!("取片失败：{e}"))?;
        return if result.get("delivered").and_then(Value::as_bool) == Some(true) {
            Ok(())
        } else {
            Err("取片服务没有送出成品".into())
        };
    }
    // 其他站点直链交给 video_parse
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let params = json!({
            "url": trimmed, "channel_id": event.channel_id, "group_id": event.group_id,
            "user_id": event.user_id, "skip_duration_limit": true,
        });
        let result = ctx
            .service_call_with_timeout("video_parse", "take", params, 175_000)
            .await
            .map_err(|e| format!("取片失败：{e}"))?;
        return if result.get("delivered").and_then(Value::as_bool) == Some(true) {
            Ok(())
        } else {
            Err("取片服务没有送出成品".into())
        };
    }
    let mut found: Vec<Candidate> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    if cfg.has_source("netease") || cfg.sources.is_empty() {
        match search_netease(ctx, cfg, keyword, 10).await {
            Ok(list) => {
                ctx.log("info", &format!("网易云搜到 {} 条候选", list.len()));
                found.extend(list);
            }
            Err(error) => {
                ctx.log("warn", &format!("网易云搜索失败：{error}"));
                errors.push(error);
            }
        }
    }
    if cfg.has_source("bilibili") || cfg.sources.is_empty() {
        match search_videos(ctx, cfg, keyword, 20).await {
            Ok(list) => {
                found.extend(list);
            }
            Err(error) => {
                ctx.log("warn", &format!("B 站搜索失败：{error}"));
                errors.push(error);
                if found.is_empty() {
                    return Err(format!("搜索失败：{}", errors.join("；")));
                }
            }
        }
    }
    let max = cfg.max_seconds.max(1);
    let pool: Vec<Candidate> = found
        .into_iter()
        .filter(|item| item.duration <= max)
        .take(cfg.candidates.max(1) as usize)
        .collect();
    let Some(fallback) = pool.first().cloned() else {
        return Err(if errors.is_empty() {
            "没有搜到时长合格的结果".into()
        } else {
            format!("没有搜到时长合格的结果（{}）", errors.join("；"))
        });
    };
    let picked = match pick_model(ctx, cfg, keyword, &pool).await {
        Some(index) => {
            ctx.log(
                "info",
                &format!(
                    "模型选中第 {} 条（{}）：{}",
                    index + 1,
                    pool[index].source,
                    pool[index].title
                ),
            );
            pool[index].clone()
        }
        None => {
            ctx.log("info", "未启用挑歌模型或没挑出来，取相关度最高的一条");
            fallback
        }
    };
    if picked.source == "netease" {
        match deliver_netease_audio(ctx, cfg, &picked).await {
            Ok(()) => return Ok(()),
            Err(error) => {
                ctx.log(
                    "warn",
                    &format!("网易云下载失败（{}），回退 B 站：{error}", picked.title),
                );
                if cfg.has_source("bilibili") || cfg.sources.is_empty() {
                    let query = if picked.title.trim().is_empty() {
                        keyword
                    } else {
                        picked.title.as_str()
                    };
                    let fallback_list = search_videos(ctx, cfg, query, 20)
                        .await
                        .map_err(|e| format!("回退 B 站搜索失败：{e}"))?;
                    let fallback_pool: Vec<Candidate> = fallback_list
                        .into_iter()
                        .filter(|c| c.duration <= max)
                        .take(cfg.candidates.max(1) as usize)
                        .collect();
                    if let Some(alt) = fallback_pool.first() {
                        return deliver_video_parse(ctx, alt, event).await;
                    }
                }
                return Err(format!("网易云下载失败且无法回退 B 站：{error}"));
            }
        }
    }
    deliver_video_parse(ctx, &picked, event).await
}

fn sanitize_name(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| {
            if matches!(
                c,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' | '\t'
            ) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = clean.trim().trim_matches('.').trim();
    let short: String = trimmed.chars().take(60).collect();
    if short.is_empty() {
        "audio".into()
    } else {
        short
    }
}

fn ffmpeg_program() -> String {
    if let Ok(bin) =
        std::env::var("ACUMEN_FFMPEG_BIN").or_else(|_| std::env::var("ACUMEN2_FFMPEG_BIN"))
    {
        if !bin.trim().is_empty() {
            return bin;
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let candidate = format!("{prefix}/bin/ffmpeg");
        if std::path::Path::new(&candidate).exists() {
            return candidate;
        }
    }
    "ffmpeg".to_string()
}

async fn run_ffmpeg(
    input: &std::path::Path,
    output: &std::path::Path,
    codec: &[&str],
) -> Result<(), String> {
    let mut command = tokio::process::Command::new(ffmpeg_program());
    command
        .arg("-y")
        .arg("-nostdin")
        .arg("-v")
        .arg("error")
        .arg("-i")
        .arg(input)
        .arg("-vn")
        .args(codec)
        .arg(output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let out = tokio::time::timeout(Duration::from_secs(300), command.output())
        .await
        .map_err(|_| "ffmpeg 超时".to_string())?
        .map_err(|e| format!("起不了 ffmpeg：{e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("ffmpeg 抽不出音轨")
            .chars()
            .take(160)
            .collect())
    }
}

async fn reply(ctx: &PluginContext, event: &EventEnvelope, text: &str) {
    let quote = if event.message_id.is_empty() {
        None
    } else {
        Some(event.message_id.clone())
    };
    let _ = ctx
        .call_timeout(
            "send_message",
            json!({ "text": text, "reply_to": quote }),
            25_000,
        )
        .await;
}

async fn export_audio(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) {
    let _ = cfg;
    let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty()) else {
        reply(ctx, event, "没有引用消息：先引用那条视频，再发「导出音频」").await;
        return;
    };
    let quoted = match ctx.message_get(reply_id, Some(&event.channel_id)).await {
        Ok(v) => v,
        Err(error) => {
            reply(
                ctx,
                event,
                &format!("音频没导出来：引用的消息取不到：{error}"),
            )
            .await;
            return;
        }
    };
    let mut found: Option<(String, String)> = None;
    if let Some(items) = quoted.get("segments").and_then(Value::as_array) {
        for seg in items {
            if seg.get("type").and_then(Value::as_str) != Some("video") {
                continue;
            }
            if let Some(data) = seg.get("data") {
                let url = data
                    .get("url")
                    .and_then(Value::as_str)
                    .or_else(|| data.get("src").and_then(Value::as_str))
                    .or_else(|| data.get("file").and_then(Value::as_str))
                    .filter(|s| !s.is_empty());
                if let Some(url) = url {
                    let name = data
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    found = Some((url.to_string(), name));
                    break;
                }
            }
        }
    }
    let Some((url, title)) = found else {
        reply(ctx, event, "引用的消息里没有视频").await;
        return;
    };
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        reply(
            ctx,
            event,
            "音频没导出来：视频地址不是可直接下载的 HTTP 链接",
        )
        .await;
        return;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let rel_in = format!("out/export-{stamp:032x}.part");
    let rel_out = format!("out/export-{stamp:032x}.m4a");
    let data_dir = ctx.data_dir();
    let out_dir = data_dir.join("out");
    let _ = std::fs::create_dir_all(&out_dir);
    let headers = json!({ "User-Agent": UA });
    let cap = 64 * 1024 * 1024usize;
    let result: Result<(), String> = async {
        let downloaded = ctx
            .http_download(&url, &rel_in, headers, cap)
            .await
            .map_err(|e| format!("下载失败：{e}"))?;
        if downloaded.get("saved").and_then(Value::as_bool) != Some(true) {
            let status = downloaded
                .get("status")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            return Err(format!("下载失败：HTTP {status}"));
        }
        let input = data_dir.join(&rel_in);
        let output = data_dir.join(&rel_out);
        let mut last = String::new();
        for codec in [&["-c:a", "copy"][..], &["-c:a", "aac", "-b:a", "192k"][..]] {
            let _ = std::fs::remove_file(&output);
            if let Err(e) = run_ffmpeg(&input, &output, codec).await {
                last = e;
                continue;
            }
            if std::fs::metadata(&output)
                .map(|m| m.len() > 1024)
                .unwrap_or(false)
            {
                break;
            }
            last = "成品为空".into();
        }
        if !std::fs::metadata(&output)
            .map(|m| m.len() > 1024)
            .unwrap_or(false)
        {
            return Err(format!("ffmpeg 抽不出音轨（{last}）"));
        }
        let stem = std::path::Path::new(&title)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| chrono::Utc::now().format("audio-%Y%m%d-%H%M%S").to_string());
        let file_name = format!("{}.m4a", sanitize_name(&stem));
        ctx.send_file(&rel_out, &file_name, "audio/mp4", None, None)
            .await
            .map_err(|e| format!("发送失败：{e}"))?;
        ctx.log("info", &format!("已导出音频：{file_name}"));
        Ok(())
    }
    .await;
    let _ = std::fs::remove_file(data_dir.join(&rel_in));
    let _ = std::fs::remove_file(data_dir.join(&rel_out));
    if let Err(error) = result {
        reply(ctx, event, &format!("音频没导出来：{error}")).await;
    }
}

struct Song;

#[async_trait::async_trait]
impl Plugin for Song {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("song manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled {
            return EventResult::default();
        }
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        match cmd.name.as_str() {
            "点歌" => {
                let keyword = cmd.args.trim();
                if keyword.is_empty() {
                    ctx.log("info", "点歌没带关键词，不作声");
                    return EventResult {
                        action: EventAction::Consume,
                        rewrite_text: None,
                    };
                }
                if keyword == "登录" || keyword == "状态" {
                    let sources: Vec<String> = cfg
                        .sources
                        .iter()
                        .map(|s| match s.as_str() {
                            "bilibili" => format!(
                                "B站（{}）",
                                if cfg.bilibili_cookie.is_empty() {
                                    "匿名"
                                } else {
                                    "已登录"
                                }
                            ),
                            "netease" => format!(
                                "网易云（{}）",
                                if cfg.netease_cookie.is_empty() {
                                    "匿名"
                                } else {
                                    "已登录"
                                }
                            ),
                            other => other.to_string(),
                        })
                        .collect();
                    reply(ctx, &event, &format!("点歌音源：{}。\n登录用配置设置 bilibili_cookie / netease_cookie（只看是否已设置，不回显内容）。", sources.join("；"))).await;
                    return EventResult {
                        action: EventAction::Consume,
                        rewrite_text: None,
                    };
                }
                if let Err(error) = request_song(ctx, &cfg, keyword, &event).await {
                    ctx.log("warn", &format!("点歌失败（{keyword}）：{error}"));
                }
                EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                }
            }
            "导出音频" | "提取音频" => {
                export_audio(ctx, &cfg, &event).await;
                EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                }
            }
            _ => EventResult::default(),
        }
    }
}

fn main() {
    acumen_sdk::run(Song);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_and_title_helpers() {
        assert_eq!(duration_seconds("4:03"), Some(243));
        assert_eq!(duration_seconds("1:02:03"), Some(3723));
        assert_eq!(duration_seconds("75"), Some(75));
        assert_eq!(
            clean_title("<em class=\"keyword\">晴天</em> &amp; x"),
            "晴天 & x"
        );
        assert_eq!(format_duration(243), "4:03");
    }

    #[test]
    fn netease_link_and_media_url() {
        assert_eq!(
            extract_netease_id("https://music.163.com/song?id=12345&x=1"),
            Some("12345".into())
        );
        assert_eq!(
            extract_netease_id("https://music.163.com/#/song?id=987"),
            Some("987".into())
        );
        assert_eq!(
            extract_netease_id("https://music.163.com/song/321"),
            Some("321".into())
        );
        assert_eq!(extract_netease_id("https://example.com/song?id=1"), None);
        let mut c = Config::from_value(&json!({"netease_media_api": "http://x/outer?id="}));
        assert_eq!(c.netease_media_url("42"), "http://x/outer?id=42");
        c = Config::from_value(&json!({"netease_media_api": "http://x/{id}/a.mp3"}));
        assert_eq!(c.netease_media_url("42"), "http://x/42/a.mp3");
        let d = Config::from_value(&json!({"sources": ["netease", "bilibili", "bad"]}));
        assert!(d.has_source("netease") && d.has_source("bilibili"));
        let e = Config::from_value(&json!({"sources": []}));
        assert!(e.has_source("bilibili") && e.has_source("netease"));
    }
}
