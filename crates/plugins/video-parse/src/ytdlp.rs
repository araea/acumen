use crate::links::Platform;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

pub struct Artifact {
    pub path: PathBuf,
    pub size: u64,
    pub title: String,
    pub note: String,
}

fn program(env_key: &str, name: &str) -> String {
    if let Ok(bin) = std::env::var(env_key) {
        if !bin.trim().is_empty() { return bin; }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let candidate = format!("{prefix}/bin/{name}");
        if Path::new(&candidate).exists() { return candidate; }
    }
    name.to_string()
}

pub fn ytdlp_program() -> String { program("ACUMEN2_YTDLP_BIN", "yt-dlp") }
pub fn ffmpeg_program() -> String { program("ACUMEN2_FFMPEG_BIN", "ffmpeg") }

fn format_selector(cap: u64) -> String {
    fn limit(size: u64) -> String {
        format!("[protocol~='^(https?|m3u8(_native)?|http_dash_segments)$'][filesize<=?{size}][filesize_approx<=?{size}]")
    }
    let audio = (cap / 8).min(12 * 1_048_576);
    let (vlimit, alimit, all) = (limit(cap.saturating_sub(audio)), limit(audio), limit(cap));
    format!("bv[ext=mp4][vcodec^=avc]{vlimit}+ba[ext~='^(m4a|mp4)$']{alimit}/b[ext=mp4][vcodec^=avc]{all}/bv[ext=mp4]{vlimit}+ba[ext~='^(m4a|mp4)$']{alimit}/b[ext=mp4]{all}/bv[ext=mp4]{all}")
}

fn has_mp4_header(path: &Path) -> bool {
    std::fs::read(path).map(|b| b.len() >= 12 && &b[4..8] == b"ftyp").unwrap_or(false)
}

fn trim_diag(stderr: &str) -> String {
    let line = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("yt-dlp 取片失败");
    line.chars().take(200).collect()
}

pub async fn fetch(
    platform: Platform,
    url: &str,
    dir: &Path,
    cap: u64,
    quality: u32,
    max_duration: u64,
    budget: Duration,
    cookie: &str,
) -> Result<Artifact, String> {
    let res = match quality {
        0..=16 => 360,
        17..=32 => 480,
        33..=74 => 720,
        _ => 1080,
    };
    let filter = if max_duration == 0 {
        "!is_live".to_owned()
    } else {
        format!("!is_live & duration <=? {max_duration}")
    };
    let selector = format_selector(cap);
    let sort = format!("res:{res},codec:h264:aac");
    let mut command = Command::new(ytdlp_program());
    command.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command.args([
        "--ignore-config", "--no-plugin-dirs", "--no-cache-dir", "--no-update", "--no-playlist",
        "--playlist-items", "1", "--no-progress", "--no-warnings", "--no-continue",
    ]);
    if let Some(extractor) = platform.extractor() {
        command.args(["--use-extractors", extractor]);
    }
    if !cookie.trim().is_empty() {
        command.args(["--add-header", &format!("Cookie: {}", cookie.trim())]);
    }
    command.args([
        "--downloader", "native", "--hls-prefer-native",
        "--downloader-args", "ffmpeg_i:-protocol_whitelist file,pipe",
        "--abort-on-unavailable-fragments",
        "--socket-timeout", "12", "--retries", "1", "--fragment-retries", "1",
        "--extractor-retries", "1", "--max-filesize", &cap.to_string(),
        "--match-filter", &filter, "--merge-output-format", "mp4",
        "--fixup", "never", "--compat-options", "manifest-filesize-approx",
        "--postprocessor-args", "ffmpeg_i:-protocol_whitelist file,pipe",
        "--format", &selector, "--format-sort-force", "--format-sort", &sort,
        "--print", "after_move:%(title)j", "--output", "video.%(ext)s", "--", url,
    ]);
    let output = tokio::time::timeout(budget, command.output()).await
        .map_err(|_| "取片超时".to_string())?
        .map_err(|e| format!("无法运行 yt-dlp（请安装或更新 yt-dlp 与 FFmpeg）：{e}"))?;
    if !output.status.success() {
        return Err(trim_diag(&String::from_utf8_lossy(&output.stderr)));
    }
    let mut path = dir.join("video.mp4");
    if !path.exists() {
        let found = std::fs::read_dir(dir).ok().and_then(|entries| {
            entries.flatten().map(|e| e.path()).find(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("video."))
            })
        });
        path = found.ok_or_else(|| "yt-dlp 没有产出视频文件".to_string())?;
    }
    let size = std::fs::metadata(&path).map(|m| m.len()).map_err(|_| "找不到下载视频".to_string())?;
    if size == 0 || size > cap {
        return Err("成品为空或超过大小上限".into());
    }
    if !has_mp4_header(&path) {
        let remux = dir.join("remux.mp4");
        let mut ff = Command::new(ffmpeg_program());
        ff.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        ff.args(["-nostdin", "-v", "error", "-y", "-protocol_whitelist", "file", "-f", "mpegts", "-i"])
            .arg(&path)
            .args(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", "-movflags", "+faststart"])
            .arg(&remux);
        let ok = tokio::time::timeout(Duration::from_secs(180), ff.status()).await
            .ok().and_then(|r| r.ok()).is_some_and(|s| s.success());
        if ok && has_mp4_header(&remux) {
            path = remux;
        } else {
            return Err("成品不是可用的 MP4 视频".into());
        }
    }
    let final_size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(size);
    if final_size == 0 || final_size > cap {
        return Err("成品为空或超过大小上限".into());
    }
    let raw_title = String::from_utf8_lossy(&output.stdout);
    let title = serde_json::from_str::<String>(raw_title.trim()).unwrap_or_else(|_| platform.id().to_string());
    let title = if title.trim().is_empty() { platform.id().to_string() } else { title };
    Ok(Artifact { path, size: final_size, title, note: format!("{res}p") })
}
