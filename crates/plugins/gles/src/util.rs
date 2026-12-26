use anyhow::{Result, anyhow};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest as Sha2Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// 可控时钟：设置 ACUMEN2_GLES_CLOCK_FILE 指向一个写有 Unix 秒的文件时，
/// 每次取时都读它（测试与回放用；生产不设这个环境变量）。
fn clock_override() -> Option<i64> {
    let path = std::env::var("ACUMEN_GLES_CLOCK_FILE")
        .or_else(|_| std::env::var("ACUMEN2_GLES_CLOCK_FILE"))
        .ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    text.trim().parse::<i64>().ok()
}

pub fn now() -> i64 {
    clock_override().unwrap_or_else(|| chrono::Utc::now().timestamp())
}

pub fn now_ms() -> i64 {
    clock_override()
        .map(|seconds| seconds.saturating_mul(1000))
        .unwrap_or_else(|| chrono::Utc::now().timestamp_millis())
}

pub fn beijing() -> chrono::FixedOffset {
    chrono::FixedOffset::east_opt(8 * 3600).expect("东八区")
}

pub fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::DateTime::from_timestamp(now(), 0)
        .unwrap_or_else(chrono::Utc::now)
        .with_timezone(&beijing())
}

pub fn clock(t: i64) -> String {
    if t <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(t, 0)
        .map(|value| {
            value
                .with_timezone(&beijing())
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

pub fn age_text(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 90 {
        format!("{seconds} 秒前")
    } else if seconds < 5400 {
        format!("{} 分钟前", seconds / 60)
    } else if seconds < 172800 {
        format!("{} 小时前", seconds / 3600)
    } else {
        format!("{} 天前", seconds / 86400)
    }
}

pub fn source_text(source: &str) -> String {
    match source {
        "" => "未知".into(),
        "gateway" | "relay" => "网关".into(),
        "intranet" => "仓库内网".into(),
        value if value.starts_with("push:") => format!("现场接力（{}）", &value[5..]),
        value => value.to_string(),
    }
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn md5_hex(bytes: &[u8]) -> String {
    use md5::Digest;
    let mut hasher = md5::Md5::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn sha256_base64(bytes: &[u8]) -> String {
    STANDARD.encode(Sha256::digest(bytes))
}

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn write_atomic_public(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, Some(0o644))?;
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty())
        && let Ok(handle) = std::fs::File::open(dir)
    {
        let _ = handle.sync_all();
    }
    Ok(())
}

pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, bytes, Some(0o600))
}

pub fn write_atomic_with(path: &Path, bytes: &[u8], mode: Option<u32>) -> std::io::Result<()> {
    let parent = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = parent {
        std::fs::create_dir_all(dir)?;
    }
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("路径没有文件名"))?
        .to_string_lossy();
    let temporary = path.with_file_name(format!(
        "{name}.tmp-{}-{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(mode);
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

pub async fn write_atomic_private_async(path: std::path::PathBuf, bytes: Vec<u8>) -> Result<()> {
    tokio::task::spawn_blocking(move || write_atomic_private(&path, &bytes))
        .await
        .map_err(|error| anyhow!("写盘被中断：{error}"))?
        .map_err(|error| anyhow!("写盘失败：{error}"))
}

/// 按 UTF-8 字节预算分片，优先落在空行、换行或空白处。
pub fn readable_chunks(text: &str, limit: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + limit.max(1)).min(text.len());
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            end = text[start..]
                .chars()
                .next()
                .map_or(text.len(), |c| start + c.len_utf8());
        }
        if end < text.len() {
            let slice = &text[start..end];
            let floor = slice.len() * 3 / 5;
            let split = slice
                .rfind("\n\n")
                .filter(|at| *at >= floor)
                .map(|at| at + 2)
                .or_else(|| slice.rfind('\n').map(|at| at + 1))
                .or_else(|| {
                    slice
                        .char_indices()
                        .rev()
                        .find(|(_, c)| c.is_whitespace())
                        .map(|(at, c)| at + c.len_utf8())
                });
            if let Some(at) = split {
                end = start + at;
            }
        }
        chunks.push(text[start..end].to_string());
        start = end;
    }
    chunks
}

/// 发送前按字符数截断，保留末尾省略。
pub fn clip_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

#[cfg(test)]
pub fn now_bj_for_test(y: i32, m: u32, d: u32, hour: u32, minute: u32, second: u32) -> i64 {
    chrono::NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(hour, minute, second)
        .unwrap()
        .and_local_timezone(beijing())
        .single()
        .unwrap()
        .timestamp()
}
