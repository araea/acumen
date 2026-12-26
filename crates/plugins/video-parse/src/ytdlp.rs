//! 下载后端只接准入表里的 extractor。分离的音视频由 ffmpeg 无转码合流，
//! 网络传输留给 yt-dlp 的 native downloader（统一过本地出网闸）。

use super::{Artifact, egress};
use crate::links::Platform;
use anyhow::{Context as _, Result, anyhow, bail};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use url::Url;

fn program(env_key: &str, name: &str) -> String {
    if let Some(bin) = env_fallback(env_key) {
        if !bin.trim().is_empty() {
            return bin;
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let candidate = format!("{prefix}/bin/{name}");
        if Path::new(&candidate).exists() {
            return candidate;
        }
    }
    name.to_string()
}

fn env_fallback(key: &str) -> Option<String> {
    std::env::var(key).ok().or_else(|| {
        key.strip_prefix("ACUMEN_")
            .and_then(|s| std::env::var(format!("ACUMEN2_{s}")).ok())
    })
}
pub(crate) fn ytdlp_program() -> String {
    program("ACUMEN_YTDLP_BIN", "yt-dlp")
}
pub(crate) fn ffmpeg_program() -> String {
    program("ACUMEN_FFMPEG_BIN", "ffmpeg")
}
pub(crate) fn ffprobe_program() -> String {
    program("ACUMEN_FFPROBE_BIN", "ffprobe")
}

pub(super) async fn fetch(
    network: egress::Network,
    platform: Platform,
    url: &Url,
    dir: &Path,
    cap: u64,
    quality: u32,
    max_duration: u64,
) -> Result<Artifact> {
    let extractor = platform.extractor().ok_or_else(|| anyhow!("没有下载器"))?;
    let tunnel = egress::Tunnel::start(network).await?;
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
    let size_limit = cap.to_string();
    let (status, stdout, stderr) = run(
        Command::new(ytdlp_program()).current_dir(dir).args([
            "--ignore-config",
            "--no-plugin-dirs",
            "--no-cache-dir",
            "--no-update",
            "--no-playlist",
            "--playlist-items",
            "1",
            "--no-progress",
            "--no-warnings",
            "--no-continue",
            "--use-extractors",
            extractor,
            "--proxy",
            &tunnel.proxy,
            "--downloader",
            "native",
            "--hls-prefer-native",
            // 个别 HLS 清单会让 native 回退到 ffmpeg；也禁止该路径自己访问网络。
            "--downloader-args",
            "ffmpeg_i:-protocol_whitelist file,pipe",
            "--abort-on-unavailable-fragments",
            "--socket-timeout",
            "12",
            "--retries",
            "1",
            "--fragment-retries",
            "1",
            "--extractor-retries",
            "1",
            "--max-filesize",
            &size_limit,
            "--match-filter",
            &filter,
            "--merge-output-format",
            "mp4",
            "--fixup",
            "never",
            "--compat-options",
            "manifest-filesize-approx",
            "--postprocessor-args",
            "ffmpeg_i:-protocol_whitelist file,pipe",
            "--format",
            &selector,
            "--format-sort-force",
            "--format-sort",
            &sort,
            "--js-runtimes",
            "node",
            "--print",
            "after_move:%(title)j",
            "--output",
            "video.%(ext)s",
            "--",
            url.as_str(),
        ]),
        dir,
        cap,
    )
    .await
    .context("无法运行 yt-dlp（请安装或更新 yt-dlp 与 FFmpeg）")?;
    if !status.success() {
        bail!("{}", diagnostic(&stderr));
    }
    let path = dir.join("video.mp4");
    checked_size(&path, cap).await?;
    let path = if super::has_mp4_header(&path).await? {
        path
    } else {
        // HLS native 的单音视频流可能是 TS，即使站点标了 mp4 扩展名。
        remux_transport_stream(&path, dir, cap).await?
    };
    let size = checked_size(&path, cap).await?;
    let probe = verify(&path, dir, cap, max_duration).await?;
    let title = serde_json::from_slice::<String>(&stdout).unwrap_or_default();
    Ok(Artifact {
        path,
        size,
        title: if title.trim().is_empty() {
            platform.id().to_owned()
        } else {
            title
        },
        note: probe,
    })
}

/// 优先选兼容的 H.264/AAC；分离流给音频预留少量空间，或改取现成的 MP4。
/// DASH/HLS 清单常只有估算体积，最终再用文件上限和探测兜住。
fn format_selector(cap: u64) -> String {
    fn limit(size: u64) -> String {
        format!(
            "[protocol~='^(https?|m3u8(_native)?|http_dash_segments)$'][filesize<=?{size}][filesize_approx<=?{size}]"
        )
    }
    let audio = (cap / 8).min(12 * 1_048_576);
    let (vlimit, alimit, all) = (limit(cap - audio), limit(audio), limit(cap));
    format!(
        "bv[ext=mp4][vcodec^=avc]{vlimit}+ba[ext~='^(m4a|mp4)$']{alimit}/b[ext=mp4][vcodec^=avc]{all}/bv[ext=mp4]{vlimit}+ba[ext~='^(m4a|mp4)$']{alimit}/b[ext=mp4]{all}/bv[ext=mp4]{all}"
    )
}

async fn checked_size(path: &Path, cap: u64) -> Result<u64> {
    let bytes = tokio::fs::metadata(path)
        .await
        .map_err(|_| anyhow!("没有可上传的 MP4（作品无视频或超过时长/体积限制）"))?
        .len();
    if bytes == 0 || bytes > cap {
        bail!("成品为空或超过大小上限");
    }
    Ok(bytes)
}

async fn remux_transport_stream(path: &Path, dir: &Path, cap: u64) -> Result<std::path::PathBuf> {
    let output = dir.join("remux.mp4");
    let (status, _, _) = run(
        Command::new(ffmpeg_program())
            .args([
                "-nostdin",
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-f",
                "mpegts",
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
            ])
            .arg(&output),
        dir,
        cap,
    )
    .await
    .context("无法运行 FFmpeg")?;
    if !status.success() {
        bail!("视频流转封装失败或超过大小上限");
    }
    Ok(output)
}

async fn verify(path: &Path, dir: &Path, cap: u64, max_duration: u64) -> Result<String> {
    let (status, out, _) = run(
        Command::new(ffprobe_program())
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-f",
                "mov",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=width,height:format=duration",
                "-of",
                "json",
            ])
            .arg(path),
        dir,
        cap,
    )
    .await
    .context("无法运行 ffprobe（请安装 FFmpeg）")?;
    if !status.success() {
        bail!("成品不是可用的 MP4 视频");
    }
    let info: serde_json::Value = serde_json::from_slice(&out)?;
    let Some(stream) = info.pointer("/streams/0") else {
        bail!("成品没有视频轨");
    };
    let duration = info
        .pointer("/format/duration")
        .and_then(serde_json::Value::as_str)
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0);
    if max_duration > 0 && !duration.is_some_and(|d| d <= max_duration as f64 + 1.0) {
        bail!("成品超出时长限制或时长未知");
    }
    let width = stream
        .get("width")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_default();
    let height = stream
        .get("height")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or_default();
    Ok(format!("{width}×{height}"))
}

fn diagnostic(stderr: &[u8]) -> &'static str {
    // 第三方输出可能含分享参数、CDN 签名或代理口令；不直接入日志。
    let message = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if message.contains("sign in") || message.contains("login") || message.contains("cookies") {
        "平台要求登录或触发风控"
    } else if message.contains("429") || message.contains("too many requests") {
        "平台限流，请过一会再试"
    } else if message.contains("unsupported url")
        || message.contains("no suitable extractor")
        || message.contains("extractor") && message.contains("not found")
    {
        "当前下载器版本不支持该链接"
    } else if message.contains("requested format")
        || message.contains("no video formats")
        || message.contains("file too large")
    {
        "没有符合体积与格式限制的视频"
    } else if message.contains("ffmpeg") {
        "FFmpeg 合流失败（请检查是否安装）"
    } else if message.contains("403") || message.contains("502") || message.contains("timed out") {
        "平台/CDN 拒绝连接、超时或目标不受支持"
    } else {
        "平台没有可下载的公开视频，或下载器解析失败"
    }
}

async fn run(
    command: &mut Command,
    dir: &Path,
    cap: u64,
) -> Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    // 不把主进程的 API key、用户的代理设置、Python 配置等透传给外部工具。
    command.env_clear().env("HOME", dir).env("TMPDIR", dir);
    for name in [
        "PATH",
        "PREFIX",
        "LD_LIBRARY_PATH",
        "LD_PRELOAD",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    #[cfg(unix)]
    {
        command.process_group(0);
        // SAFETY: 子进程 exec 前只调用 async-signal-safe 的系统调用，不分配、不加锁。
        // 单个文件一旦超过上限，下载器与其子进程都不能再写；合流允许同时保留输入和输出。
        unsafe {
            command.pre_exec(move || {
                let limit = libc::rlimit {
                    rlim_cur: cap as libc::rlim_t,
                    rlim_max: cap as libc::rlim_t,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = cap;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    #[cfg(unix)]
    let mut group = ProcessGroup(child.id().map(|pid| pid as i32));
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (status, stdout, stderr) =
        tokio::try_join!(child.wait(), collect(stdout), collect(stderr))?;
    #[cfg(unix)]
    {
        group.0 = None;
    }
    Ok((status, stdout, stderr))
}

async fn collect(mut pipe: impl AsyncRead + Unpin) -> std::io::Result<Vec<u8>> {
    const LIMIT: usize = 32 * 1024;
    let mut out = Vec::new();
    let mut buf = [0; 4096];
    loop {
        let n = pipe.read(&mut buf).await?;
        if n == 0 {
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n.min(LIMIT.saturating_sub(out.len()))]);
    }
}

#[cfg(unix)]
struct ProcessGroup(Option<i32>);

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            // SAFETY: pid is the group leader just spawned by this invocation.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
}
