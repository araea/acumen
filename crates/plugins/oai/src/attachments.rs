//! 会话附件取回与收件箱：把群里发来的图片、语音、文件落到 data/oai/inbox/，
//! 供模型识别、语音转写、文件读取与面板清理；文件名只取安全普通名，拒绝路径穿越。
use acumen_sdk::{EventEnvelope, PluginContext};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

const MAX_IMAGES: usize = 4;
const MAX_MENTION_AVATARS: usize = 10;
const MAX_RECORDS: usize = 2;
const MAX_FILES: usize = 4;
/// 单张图片附件落盘上限：与 Qwen Image API 的 10 MB 输入上限对齐。
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_AUDIO_BYTES: usize = 8 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;
const INBOX_KEEP: usize = 200;
const INBOX_TTL_SECS: i64 = 7 * 86_400;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Captured {
    pub images: Vec<String>,
    /// 与 images 平行：每张图片来自引用消息还是当前消息。
    pub image_labels: Vec<String>,
    /// 被 @ 用户头像 URL：不落收件箱，直接作为图像生成的参考图。
    pub avatars: Vec<String>,
    /// 与 avatars 平行：被 @ 用户的显示名（用于提示词“图N=@某某 的头像”）。
    pub avatar_names: Vec<String>,
    pub records: Vec<String>,
    pub files: Vec<String>,
    /// 附件读取失败说明（不拦消息，但会告知模型与 image_generate）。
    pub issues: Vec<String>,
}

impl Captured {
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
            && self.avatars.is_empty()
            && self.records.is_empty()
            && self.files.is_empty()
            && self.issues.is_empty()
    }
    pub fn describe(&self) -> String {
        let mut out = String::new();
        for name in &self.images {
            out.push_str(&format!("\n[图片附件：{name}（已收进收件箱）]"));
        }
        for name in &self.records {
            out.push_str(&format!("\n[语音附件：{name}（已收进收件箱）]"));
        }
        for name in &self.files {
            out.push_str(&format!("\n[文件附件：{name}（已收进收件箱）]"));
        }
        // 明确给出参考图顺序，模型写提示词时可直接用“图1/图2”指代引用图片与 @ 头像。
        if !self.images.is_empty() || !self.avatars.is_empty() {
            let mut parts: Vec<String> = Vec::new();
            let mut next = 1usize;
            for (i, name) in self.images.iter().enumerate() {
                let label = self
                    .image_labels
                    .get(i)
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| "图片附件".to_string());
                parts.push(format!("图{next}={label}（{name}）"));
                next += 1;
            }
            for (i, _) in self.avatars.iter().enumerate() {
                let name = self
                    .avatar_names
                    .get(i)
                    .map(|s| s.trim().trim_start_matches('@').to_string())
                    .filter(|s| !s.is_empty());
                let label = match name {
                    Some(name) => format!("@{name} 的头像"),
                    None => "被 @ 用户头像".to_string(),
                };
                parts.push(format!("图{next}={label}"));
                next += 1;
            }
            if !parts.is_empty() {
                out.push_str(&format!(
                    "\n[参考图顺序（调用 image_generate 省略 images 时自动按此顺序附带）：{}]",
                    parts.join("；")
                ));
            }
        }
        for issue in &self.issues {
            out.push_str(&format!("\n[附件读取失败：{issue}]"));
        }
        out
    }
}

fn safe_name(raw: &str, fallback: &str) -> String {
    let base = raw.replace('\\', "/");
    let last = base
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim()
        .split('?')
        .next()
        .unwrap_or("");
    let mut out: String = last
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(80)
        .collect();
    out = out.trim_matches('.').trim_matches('-').to_string();
    if out.is_empty() || out == "." || out == ".." {
        out = fallback.to_string();
    }
    out
}

fn unique_name(dir: &Path, want: &str) -> String {
    if !dir.join(want).exists() {
        return want.to_string();
    }
    let (stem, ext) = match want.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 8 => (s.to_string(), format!(".{e}")),
        _ => (want.to_string(), String::new()),
    };
    for n in 2..1000 {
        let suffix = format!("-{n}");
        let keep = 80usize.saturating_sub(suffix.len() + ext.len());
        let candidate = format!(
            "{}{}{}",
            stem.chars().take(keep).collect::<String>(),
            suffix,
            ext
        );
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("att-{}", chrono::Utc::now().timestamp_millis())
}

fn clean_path(ctx: &PluginContext, name: &str) -> Option<PathBuf> {
    if name.is_empty()
        || name.contains(['/', '\\', '\0'])
        || name.starts_with('.')
        || name.contains("..")
    {
        return None;
    }
    let dir = ctx.data_dir().join("inbox");
    let path = dir.join(name);
    if let Ok(canon) = path.canonicalize()
        && let Ok(base) = dir.canonicalize()
        && canon.starts_with(&base)
        && canon.is_file()
    {
        return Some(canon);
    }
    None
}

pub fn inbox_path(ctx: &PluginContext, name: &str) -> Option<PathBuf> {
    clean_path(ctx, name)
}

fn prune(ctx: &PluginContext) {
    let dir = ctx.data_dir().join("inbox");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(i64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64);
            Some((mtime, e.path()))
        })
        .collect();
    files.sort_by_key(|(t, _)| *t);
    let now = chrono::Utc::now().timestamp();
    while files.len() > INBOX_KEEP {
        let (_, path) = files.remove(0);
        let _ = std::fs::remove_file(path);
    }
    for (mtime, path) in files {
        if now - mtime > INBOX_TTL_SECS {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn segment_list(_ctx: &PluginContext, event: &EventEnvelope) -> Vec<Value> {
    if let Some(arr) = event.segments.as_array().filter(|a| !a.is_empty()) {
        return arr.clone();
    }
    if event.message_id.is_empty() {
        return Vec::new();
    }
    Vec::new()
}

async fn history_segments(ctx: &PluginContext, event: &EventEnvelope, message_id: &str) -> Vec<Value> {
    // 兜底：适配器 message.get 不可用或消息已过保留期时，从宿主聊天库取已落盘消息的 segments。
    match ctx
        .history_query(serde_json::json!({
            "message_id": message_id,
            "channel_id": event.channel_id,
            "limit": 1,
        }))
        .await
    {
        Ok(value) => value
            .pointer("/messages/0/segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        Err(error) => {
            ctx.log(
                "debug",
                &format!("oai history segments fallback failed: {}", error.message),
            );
            Vec::new()
        }
    }
}

async fn segment_list_with_get(ctx: &PluginContext, event: &EventEnvelope) -> Vec<Value> {
    let local = segment_list(ctx, event);
    if !local.is_empty() {
        return local;
    }
    if event.message_id.is_empty() {
        return Vec::new();
    }
    if let Ok(value) = ctx
        .message_get(&event.message_id, Some(&event.channel_id))
        .await
    {
        let segments = segments_from_get(&value);
        if !segments.is_empty() {
            return segments;
        }
    }
    history_segments(ctx, event, &event.message_id).await
}

fn segments_from_get(value: &Value) -> Vec<Value> {
    for pointer in ["/segments", "/message/segments"] {
        if let Some(arr) = value.pointer(pointer).and_then(Value::as_array) {
            return arr.clone();
        }
    }
    Vec::new()
}

/// 引用消息里的图片、语音、文件同样收进收件箱，后续视觉与图像编辑共用。
async fn quoted_segments(ctx: &PluginContext, event: &EventEnvelope) -> Vec<Value> {
    let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let mut primary_err: Option<String> = None;
    match ctx.message_get(reply_id, Some(&event.channel_id)).await {
        Ok(value) => {
            let segments = segments_from_get(&value);
            if !segments.is_empty() {
                return segments;
            }
        }
        Err(error) => primary_err = Some(error.message),
    }
    let fallback = history_segments(ctx, event, reply_id).await;
    if !fallback.is_empty() {
        ctx.log(
            "info",
            &format!(
                "oai quoted message resolved via history fallback segments={}",
                fallback.len()
            ),
        );
        return fallback;
    }
    if let Some(error) = primary_err {
        ctx.log(
            "debug",
            &format!("oai quoted message not readable: {error}"),
        );
    }
    Vec::new()
}

fn mention_id(seg: &Value) -> String {
    let Some(data) = seg.get("data") else {
        return String::new();
    };
    let raw = data.get("id").or_else(|| data.get("qq"));
    match raw {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn mention_name(seg: &Value) -> String {
    let Some(data) = seg.get("data") else {
        return String::new();
    };
    for key in ["name", "nick", "card"] {
        if let Some(v) = data
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .map(|s| s.trim_start_matches('@').trim())
            .filter(|s| !s.is_empty())
        {
            return v.to_string();
        }
    }
    String::new()
}

fn seg_url(seg: &Value) -> Option<String> {
    let data = seg.get("data")?;
    for key in ["url", "src", "file"] {
        if let Some(v) = data
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(v.to_string());
        }
    }
    None
}

fn seg_name(seg: &Value) -> String {
    seg.get("data")
        .and_then(|d| d.get("name").or_else(|| d.get("file_name")))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn fallback_name(kind: &str, url: &str, index: usize) -> String {
    let last = url
        .split('?')
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    let clean = safe_name(last, "");
    if !clean.is_empty() && clean.contains('.') {
        return clean;
    }
    let ext = match kind {
        "image" => "jpg",
        "record" | "audio" => "silk",
        _ => "bin",
    };
    format!("{kind}-{}-{index}.{ext}", chrono::Utc::now().timestamp())
}

async fn fetch(
    ctx: &PluginContext,
    kind: &str,
    url: &str,
    suggested: &str,
    index: usize,
    cap: usize,
) -> Result<String, String> {
    let dir = ctx.data_dir().join("inbox");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建立收件箱失败：{e}"))?;
    let fallback = fallback_name(kind, url, index);
    let want = safe_name(suggested, &fallback);
    if url.starts_with("base64://") {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&url[8..])
            .map_err(|_| "附件 base64 编码无效".to_string())?;
        if raw.is_empty() {
            return Err("附件为空".to_string());
        }
        if raw.len() > cap {
            return Err(format!("附件超过 {} MiB 上限", cap / (1024 * 1024)));
        }
        let name = unique_name(&dir, &want);
        std::fs::write(dir.join(&name), raw).map_err(|e| format!("写入附件失败：{e}"))?;
        return Ok(name);
    }
    // QQ / 微信等适配器的媒体引用是 internal: 临时句柄，必须走宿主 fetch_media
    // 鉴权拉取；直接当 http URL 会全部丢失。data: 同理交给宿主落盘。
    if url.starts_with("internal:") || url.starts_with("data:") {
        let name = unique_name(&dir, &want);
        let rel = format!("inbox/{name}");
        match crate::fetch::fetch_media_to_file(ctx, url, &rel, cap).await {
            Ok(_) if dir.join(&name).is_file() => return Ok(name),
            Ok(_) => {
                ctx.log(
                    "warn",
                    &format!("oai attachment fetch_media saved nothing kind={kind}"),
                );
                return Err("媒体拉取后没有内容".to_string());
            }
            Err(error) => {
                let clean = crate::media::sanitize_note(&error);
                ctx.log(
                    "warn",
                    &format!("oai attachment fetch_media error kind={kind}: {clean}"),
                );
                return Err(clean);
            }
        }
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("不支持的媒体地址格式".to_string());
    }
    let name = unique_name(&dir, &want);
    let rel = format!("inbox/{name}");
    let headers = serde_json::json!({
        "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36",
        "Accept": "*/*",
    });
    match ctx.http_download(url, &rel, headers, cap).await {
        Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {
            if dir.join(&name).is_file() {
                Ok(name)
            } else {
                Err("下载后没有落盘".to_string())
            }
        }
        Ok(v) => {
            let status = v.get("status").and_then(Value::as_u64).unwrap_or(0);
            ctx.log(
                "warn",
                &format!("oai attachment download failed status={status} kind={kind}"),
            );
            if status == 413 {
                Err(format!("附件超过 {} MiB 上限", cap / (1024 * 1024)))
            } else if status == 0 {
                Err("附件下载失败".to_string())
            } else {
                Err(format!("附件下载失败（HTTP {status}）"))
            }
        }
        Err(error) => {
            let clean = crate::media::sanitize_note(&error.message);
            ctx.log(
                "warn",
                &format!("oai attachment download error kind={kind}: {clean}"),
            );
            Err(format!("附件下载失败：{clean}"))
        }
    }
}

struct Cursor {
    image_i: usize,
    record_i: usize,
    file_i: usize,
}

#[allow(clippy::too_many_arguments)]
async fn collect_segments(
    ctx: &PluginContext,
    event: &EventEnvelope,
    segments: &[Value],
    out: &mut Captured,
    cursor: &mut Cursor,
    trigger: Option<&str>,
    found_trigger: &mut bool,
    mentions: bool,
    origin_label: &str,
    seen_urls: &mut Vec<String>,
) {
    for seg in segments {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "text" {
            if mentions
                && !*found_trigger
                && let Some(name) = trigger
                && let Some(text) = seg.pointer("/data/text").and_then(Value::as_str)
            {
                let norm = crate::parser::normalize(text).to_lowercase();
                let want = crate::parser::normalize(name).to_lowercase();
                if !want.is_empty() && norm.contains(&want) {
                    *found_trigger = true;
                }
            }
            continue;
        }
        if kind == "at" {
            if mentions && *found_trigger && out.avatars.len() < MAX_MENTION_AVATARS {
                let id = mention_id(seg);
                if !id.is_empty() && !id.eq_ignore_ascii_case("all") && id != event.self_id {
                    let mut url: Option<String> = None;
                    if let Ok(Some(found)) = ctx.avatar_url(&event.platform, &id, None).await {
                        let found = found.trim().to_string();
                        if found.starts_with("http://") || found.starts_with("https://") {
                            url = Some(found);
                        }
                    }
                    // 目录查询失败时，QQ 平台的数字账号可用 qlogo 头像地址兜底。
                    if url.is_none()
                        && (event.platform.eq_ignore_ascii_case("red")
                            || event.platform.eq_ignore_ascii_case("qq"))
                        && id.chars().all(|c| c.is_ascii_digit())
                    {
                        url = Some(format!(
                            "https://q.qlogo.cn/headimg_dl?dst_uin={id}&spec=640"
                        ));
                    }
                    if let Some(url) = url
                        && !out.avatars.contains(&url)
                    {
                        out.avatars.push(url);
                        let name = mention_name(seg);
                        out.avatar_names
                            .push(if name.is_empty() { id } else { name });
                    }
                }
            }
            continue;
        }
        let Some(url) = seg_url(seg) else {
            continue;
        };
        if seen_urls.iter().any(|seen| seen == &url) {
            continue;
        }
        let suggested = seg_name(seg);
        match kind {
            "image" | "mface" if out.images.len() < MAX_IMAGES && cursor.image_i < 12 => {
                cursor.image_i += 1;
                seen_urls.push(url.clone());
                let label = format!("{origin_label}图片");
                match fetch(
                    ctx,
                    "image",
                    &url,
                    &suggested,
                    cursor.image_i,
                    MAX_IMAGE_BYTES,
                )
                .await
                {
                    Ok(name) => {
                        out.images.push(name);
                        out.image_labels.push(label);
                    }
                    Err(reason) => out.issues.push(format!("{label}：{reason}")),
                }
            }
            "record" | "audio" if out.records.len() < MAX_RECORDS && cursor.record_i < 6 => {
                cursor.record_i += 1;
                seen_urls.push(url.clone());
                match fetch(
                    ctx,
                    "record",
                    &url,
                    &suggested,
                    cursor.record_i,
                    MAX_AUDIO_BYTES,
                )
                .await
                {
                    Ok(name) => out.records.push(name),
                    Err(reason) => out.issues.push(format!("{origin_label}语音：{reason}")),
                }
            }
            "file" | "video" if out.files.len() < MAX_FILES && cursor.file_i < 12 => {
                cursor.file_i += 1;
                seen_urls.push(url.clone());
                match fetch(
                    ctx,
                    "file",
                    &url,
                    &suggested,
                    cursor.file_i,
                    MAX_FILE_BYTES,
                )
                .await
                {
                    Ok(name) => out.files.push(name),
                    Err(reason) => out.issues.push(format!("{origin_label}文件：{reason}")),
                }
            }
            _ => {}
        }
    }
}

/// 把当前消息、引用消息里的图片/语音/文件取回 data/oai/inbox/，并把触发词之后的
/// @ 用户头像收集为参考图 URL；失败只记日志与 issues，不拦消息提交。
pub async fn capture(
    ctx: &PluginContext,
    event: &EventEnvelope,
    enabled: bool,
    trigger: Option<&str>,
) -> Captured {
    if !enabled {
        return Captured::default();
    }
    let quoted = quoted_segments(ctx, event).await;
    let current = segment_list_with_get(ctx, event).await;
    if quoted.is_empty() && current.is_empty() {
        return Captured::default();
    }
    prune(ctx);
    let mut out = Captured::default();
    let mut cursor = Cursor {
        image_i: 0,
        record_i: 0,
        file_i: 0,
    };
    let mut seen_urls: Vec<String> = Vec::new();
    if !quoted.is_empty() {
        let mut quoted_trigger = true;
        collect_segments(
            ctx,
            event,
            &quoted,
            &mut out,
            &mut cursor,
            None,
            &mut quoted_trigger,
            false,
            "引用消息",
            &mut seen_urls,
        )
        .await;
    }
    let mut found_trigger = false;
    collect_segments(
        ctx,
        event,
        &current,
        &mut out,
        &mut cursor,
        trigger,
        &mut found_trigger,
        true,
        "当前消息",
        &mut seen_urls,
    )
    .await;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_stay_plain_and_bounded() {
        assert_eq!(safe_name("../../etc/passwd", "fallback.jpg"), "passwd");
        assert_eq!(safe_name("C:\\tmp\\a.png", "fallback.jpg"), "a.png");
        assert_eq!(safe_name("..", "fallback.jpg"), "fallback.jpg");
        assert!(safe_name(&"长".repeat(200), "x.jpg").chars().count() <= 80);
    }
}
