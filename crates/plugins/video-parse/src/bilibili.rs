//! B 站原生 API 取片：view + playurl(DASH) 选流、宿主下载与 FFmpeg 合流。
use acumen_sdk::PluginContext;
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::process::Command;
use crate::ytdlp::{ffmpeg_program, Artifact};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

fn api_base() -> String {
    std::env::var("ACUMEN2_BILI_API_BASE").ok().filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.bilibili.com".to_string()).trim_end_matches('/').to_string()
}

fn qn_for(prefer_quality: u32) -> u32 {
    match prefer_quality {
        0..=360 => 16,
        361..=480 => 32,
        481..=720 => 64,
        721..=1080 => 80,
        _ => 112,
    }
}

fn cookie_header(cookie: &str) -> String {
    let raw = cookie.trim();
    if raw.to_ascii_lowercase().starts_with("cookie:") { raw[7..].trim().to_string() } else { raw.to_string() }
}

async fn get_json(ctx: &PluginContext, url: &str, cookie: &str, timeout_ms: u64) -> Result<Value, String> {
    let mut headers = json!({
        "User-Agent": UA,
        "Referer": "https://www.bilibili.com/",
        "Accept": "application/json, text/plain, */*",
    });
    let ck = cookie_header(cookie);
    if !ck.is_empty() { headers["Cookie"] = json!(ck); }
    let resp = ctx.http_request_with_timeout("GET", url, headers, None, 1024 * 1024, timeout_ms).await
        .map_err(|e| e.to_string())?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if !(200..300).contains(&status) { return Err(format!("B 站接口 HTTP {status}")); }
    let body = resp.get("body").and_then(Value::as_str).unwrap_or("");
    serde_json::from_str(body).map_err(|e| format!("B 站接口返回非 JSON：{e}"))
}

fn stream_urls(item: &Value) -> Vec<String> {
    let mut urls = Vec::new();
    for key in ["baseUrl", "base_url"] {
        if let Some(u) = item.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
            urls.push(u.trim().to_string());
        }
    }
    for key in ["backupUrl", "backup_url"] {
        if let Some(arr) = item.get(key).and_then(Value::as_array) {
            for u in arr.iter().filter_map(Value::as_str) {
                if !u.trim().is_empty() { urls.push(u.trim().to_string()); }
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    urls.retain(|u| seen.insert(u.clone()));
    urls
}

fn parse_id(id: &str) -> Result<(Option<String>, Option<u64>, u32), String> {
    let (base, page) = match id.rsplit_once('.') {
        Some((base, p)) => (base, p.parse::<u32>().unwrap_or(1).max(1)),
        None => (id, 1),
    };
    if base.len() > 2 && base[..2].eq_ignore_ascii_case("bv") {
        Ok((Some(format!("BV{}", &base[2..])), None, page))
    } else if base.len() > 2 && base[..2].eq_ignore_ascii_case("av") {
        let aid = base[2..].parse::<u64>().map_err(|_| "不支持的 B 站作品号".to_string())?;
        Ok((None, Some(aid), page))
    } else {
        Err("不支持的作品号（仅 BV/AV 视频，番剧走 yt-dlp）".into())
    }
}

fn estimate_size(item: &Value, duration: f64) -> f64 {
    if let Some(size) = item.get("size").and_then(Value::as_u64) { return size as f64; }
    let bandwidth = item.get("bandwidth").and_then(Value::as_u64).unwrap_or(0) as f64;
    bandwidth * duration / 8.0
}

fn pick_video<'a>(streams: &'a [Value], prefer_qn: u32, cap: f64, duration: f64) -> Option<&'a Value> {
    let mut best: Option<(&Value, (u8, u8, u8, u64, i64))> = None;
    for item in streams {
        let id = item.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
        let codec_id = item.get("codecid").and_then(Value::as_u64).unwrap_or(0);
        let is_avc = codec_id == 7 || item.get("codecs").and_then(Value::as_str).is_some_and(|c| c.starts_with("avc1"));
        let est = estimate_size(item, duration);
        let score = (
            (id <= prefer_qn) as u8,
            (est <= cap) as u8,
            is_avc as u8,
            id as u64,
            -(est as i64),
        );
        if best.is_none_or(|(_, best_score)| score > best_score) {
            best = Some((item, score));
        }
    }
    best.map(|(item, _)| item)
}

fn pick_audio<'a>(streams: &'a [Value], cap: f64, duration: f64) -> Option<&'a Value> {
    let mut sorted: Vec<(&Value, f64)> = streams.iter().map(|item| (item, estimate_size(item, duration))).collect();
    // 优先能装进预算里音质最好的，否则取最小的。
    sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    if let Some((item, _)) = sorted.iter().find(|(_, est)| *est <= cap) { return Some(*item); }
    sorted.last().map(|(item, _)| *item)
}


async fn download_stream(
    ctx: &PluginContext,
    rel_job: &str,
    job_dir: &Path,
    headers: &Value,
    urls: Vec<String>,
    name: &str,
    limit: u64,
    timeout_ms: u64,
) -> Result<(std::path::PathBuf, u64), String> {
    let rel = format!("{rel_job}/{name}");
    let mut last = String::new();
    for url in urls {
        let parsed = url::Url::parse(&url).map_err(|e| format!("CDN 地址无效：{e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") { last = "CDN 地址不是 http/https".into(); continue; }
        let params = json!({
            "url": url, "path": rel, "headers": headers.clone(),
            "max_bytes": limit, "timeout_ms": timeout_ms.clamp(10_000, 180_000),
        });
        match ctx.call_timeout("http_download", params, timeout_ms.clamp(10_000, 180_000) + 5_000).await {
            Ok(v) if v.get("saved").and_then(Value::as_bool).unwrap_or(false) => {
                return Ok((job_dir.join(name), v.get("size").and_then(Value::as_u64).unwrap_or(0)));
            }
            Ok(v) => last = format!("HTTP {}", v.get("status").and_then(Value::as_u64).unwrap_or(0)),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("下载 {name} 失败：{last}"))
}

pub async fn fetch(
    ctx: &PluginContext,
    id: &str,
    data_dir: &Path,
    job_dir: &Path,
    cap: u64,
    prefer_quality: u32,
    max_duration: u64,
    budget: Duration,
    cookie: &str,
) -> Result<Artifact, String> {
    let started = Instant::now();
    let (bvid, aid, page) = parse_id(id)?;
    let timeout_ms = || -> u64 {
        let left = budget.saturating_sub(started.elapsed()).min(Duration::from_secs(30)).max(Duration::from_secs(5));
        left.as_millis() as u64
    };
    let base = api_base();
    let view_url = if let Some(bvid) = &bvid {
        format!("{base}/x/web-interface/view?bvid={bvid}")
    } else {
        format!("{base}/x/web-interface/view?aid={}", aid.unwrap_or(0))
    };
    let view = get_json(ctx, &view_url, cookie, timeout_ms()).await?;
    let code = view.get("code").and_then(Value::as_i64).unwrap_or(-1);
    if code != 0 { return Err(format!("B 站 view 接口返回 code={code}：{}", view.get("message").and_then(Value::as_str).unwrap_or(""))); }
    let data = view.get("data").ok_or("B 站 view 缺少 data")?;
    let title = data.get("title").and_then(Value::as_str).unwrap_or("bilibili").trim().to_string();
    let mut cid = data.get("cid").and_then(Value::as_u64).unwrap_or(0);
    let mut duration = data.get("duration").and_then(Value::as_u64).unwrap_or(0) as f64;
    let mut part_title = String::new();
    if let Some(pages) = data.get("pages").and_then(Value::as_array) {
        if let Some(p) = pages.get(page.saturating_sub(1) as usize) {
            if let Some(c) = p.get("cid").and_then(Value::as_u64) { cid = c; }
            if let Some(d) = p.get("duration").and_then(Value::as_u64) { duration = d as f64; }
            if pages.len() > 1 { part_title = p.get("part").and_then(Value::as_str).unwrap_or("").trim().to_string(); }
        }
    }
    if cid == 0 { return Err("B 站 view 缺少 cid".into()); }
    if max_duration > 0 && duration > max_duration as f64 {
        return Err(format!("视频时长 {:.0} 秒超过上限 {}", duration, max_duration));
    }
    let prefer_qn = qn_for(prefer_quality);
    let query_id = if let Some(bvid) = &bvid { format!("bvid={bvid}") } else { format!("aid={}", aid.unwrap_or(0)) };
    let play_url = format!("{base}/x/player/playurl?{query_id}&cid={cid}&qn={prefer_qn}&fnval=4048&fnver=0&fourk=1");
    let play = get_json(ctx, &play_url, cookie, timeout_ms()).await?;
    let code = play.get("code").and_then(Value::as_i64).unwrap_or(-1);
    if code != 0 { return Err(format!("B 站 playurl 返回 code={code}：{}", play.get("message").and_then(Value::as_str).unwrap_or(""))); }
    let pdata = play.get("data").ok_or("B 站 playurl 缺少 data")?;
    let dash = pdata.get("dash").ok_or("B 站 playurl 没有 DASH 流（可能需要登录或走 yt-dlp）")?;
    let videos = dash.get("video").and_then(Value::as_array).ok_or("B 站 DASH 缺少视频流")?;
    let audios = dash.get("audio").and_then(Value::as_array).cloned().unwrap_or_default();
    let cap_f = cap as f64 * 0.94;
    let video_stream = pick_video(videos, prefer_qn, cap_f, duration).ok_or("B 站没有可用的视频流")?;
    let video_est = estimate_size(video_stream, duration);
    let audio_stream = pick_audio(&audios, (cap_f - video_est).max(cap_f * 0.08), duration);
    let height = video_stream.get("height").and_then(Value::as_u64).unwrap_or(0);
    let v_width = video_stream.get("width").and_then(Value::as_u64).unwrap_or(0);
    let rel_job = job_dir.strip_prefix(data_dir).map_err(|_| "任务目录不在插件数据目录内".to_string())?.to_string_lossy().replace('\\', "/");
    let dl_headers = json!({
        "User-Agent": UA,
        "Referer": "https://www.bilibili.com/",
        "Accept": "*/*",
        "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.6",
    });
    let mut download_errors = Vec::new();
    let (v_path, v_size) = match download_stream(ctx, &rel_job, job_dir, &dl_headers, stream_urls(video_stream), "native-video.m4s", cap, timeout_ms()).await {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    let a_path = if let Some(audio) = audio_stream {
        let remaining = cap.saturating_sub(v_size);
        if remaining < 1024 { return Err("视频已占满体积上限".into()); }
        match download_stream(ctx, &rel_job, job_dir, &dl_headers, stream_urls(audio), "native-audio.m4s", remaining, timeout_ms()).await {
            Ok((p, _)) => Some(p),
            Err(e) => { download_errors.push(e); None }
        }
    } else { None };
    if !v_path.is_file() { return Err("原生视频文件缺失".into()); }
    let out_path = job_dir.join("video.mp4");
    let mut ff = Command::new(ffmpeg_program());
    ff.current_dir(job_dir).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    ff.args(["-nostdin", "-v", "error", "-y", "-i"]).arg(&v_path);
    if let Some(a) = &a_path {
        if a.is_file() { ff.arg("-i").arg(a); }
    }
    ff.args(["-map", "0:v:0"]);
    if a_path.as_ref().is_some_and(|a| a.is_file()) { ff.args(["-map", "1:a:0"]); }
    ff.args(["-c", "copy", "-movflags", "+faststart"]).arg(&out_path);
    let remain = budget.saturating_sub(started.elapsed()).max(Duration::from_secs(30)).min(Duration::from_secs(180));
    let status = tokio::time::timeout(remain, ff.output()).await
        .map_err(|_| "原生合流超时".to_string())?
        .map_err(|e| format!("无法运行 FFmpeg：{e}"))?;
    if !status.status.success() {
        let err = String::from_utf8_lossy(&status.stderr);
        return Err(format!("FFmpeg 合流失败：{}", err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("unknown").chars().take(160).collect::<String>()));
    }
    let size = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
    if size == 0 || size > cap { return Err(format!("原生成品为空或超过大小上限（{size} > {cap}）")); }
    let header_ok = std::fs::read(&out_path).map(|b| b.len() >= 12 && &b[4..8] == b"ftyp").unwrap_or(false);
    if !header_ok { return Err("原生合流产物不是可用 MP4".into()); }
    let note = if height > 0 { format!("{height}p 原生") } else if v_width > 0 { format!("{v_width}w 原生") } else { "原生".into() };
    let title = if part_title.is_empty() || title.contains(&part_title) { title } else { format!("{title} - {part_title}") };
    if !download_errors.is_empty() { ctx.log("info", &format!("B 站音频下载未成，已输出无声视频：{}", download_errors.join("；"))); }
    Ok(Artifact { path: out_path, size, title, note })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn id_parsing() {
        assert_eq!(parse_id("BV1GJ411x7h7.2").unwrap().0.as_deref(), Some("BV1GJ411x7h7"));
        assert_eq!(parse_id("BV1GJ411x7h7.2").unwrap().2, 2);
        assert_eq!(parse_id("av80433022.1").unwrap().1, Some(80433022));
        assert!(parse_id("ep123.1").is_err());
    }
    #[test]
    fn quality_preferences() {
        assert_eq!(qn_for(0), 16);
        assert_eq!(qn_for(480), 32);
        assert_eq!(qn_for(720), 64);
        assert_eq!(qn_for(1080), 80);
        assert_eq!(qn_for(2160), 112);
    }
    #[test]
    fn picks_avc_and_fitting_stream() {
        let streams = vec![
            json!({"id": 64, "codecid": 12, "bandwidth": 2_000_000, "size": 120_000_000}),
            json!({"id": 32, "codecid": 7, "bandwidth": 800_000, "size": 20_000_000}),
            json!({"id": 16, "codecid": 7, "bandwidth": 400_000, "size": 10_000_000}),
        ];
        let picked = pick_video(&streams, 64, 50_000_000.0, 100.0).unwrap();
        assert_eq!(picked.get("id").and_then(Value::as_u64), Some(32));
        let audio = vec![json!({"id":30280,"bandwidth":200000,"size":15_000_000}), json!({"id":30216,"bandwidth":60000,"size":4_000_000})];
        assert_eq!(pick_audio(&audio, 8_000_000.0, 100.0).unwrap().get("id").and_then(Value::as_u64), Some(30216));
    }
}
