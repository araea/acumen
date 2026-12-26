use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Value, json};

fn media_in_segments(segments: &Value) -> Option<(String, String)> {
    let items = segments.as_array()?;
    for seg in items {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        let data = seg.get("data")?;
        let pick = |keys: &[&str]| -> Option<String> {
            for key in keys {
                if let Some(v) = data.get(*key).and_then(Value::as_str) {
                    let v = v.trim();
                    if !v.is_empty() {
                        return Some(v.to_string());
                    }
                }
            }
            None
        };
        if kind == "image" {
            if let Some(url) = pick(&["url", "file", "src"]) {
                return Some((url, "image".into()));
            }
        } else if kind == "video" {
            if let Some(url) = pick(&["url", "file", "src"]) {
                return Some((url, "video".into()));
            }
        }
    }
    None
}

fn find_url(text: &str) -> Option<String> {
    let start = text.find("http://").or_else(|| text.find("https://"))?;
    let rest = &text[start..];
    let end = rest
        .char_indices()
        .find(|(_, c)| {
            c.is_whitespace() || matches!(c, ')' | '>' | ']' | '，' | '。' | '"' | '<' | '\n')
        })
        .map(|(i, _)| i)
        .unwrap_or(rest.len());
    let raw =
        rest[..end].trim_end_matches(|c: char| matches!(c, '.' | ',' | '!' | '?' | ';' | ':'));
    if raw.len() > 8 {
        Some(raw.to_string())
    } else {
        None
    }
}

fn ext_and_mime(url: &str, video_hint: bool) -> (String, String, bool) {
    let path = url.split('?').next().unwrap_or(url).to_lowercase();
    let known = [
        (".png", "png", "image/png"),
        (".jpg", "jpg", "image/jpeg"),
        (".jpeg", "jpg", "image/jpeg"),
        (".gif", "gif", "image/gif"),
        (".webp", "webp", "image/webp"),
        (".mp4", "mp4", "video/mp4"),
        (".mov", "mov", "video/quicktime"),
        (".webm", "webm", "video/webm"),
    ];
    for (suffix, ext, mime) in known {
        if path.ends_with(suffix) {
            return (
                ext.to_string(),
                mime.to_string(),
                video_hint || mime.starts_with("video/"),
            );
        }
    }
    if video_hint {
        ("mp4".into(), "video/mp4".into(), true)
    } else {
        ("jpg".into(), "image/jpeg".into(), false)
    }
}

async fn reply_text(
    ctx: &PluginContext,
    text: &str,
    quote: Option<&str>,
) -> Result<(), ProtoError> {
    ctx.call_timeout(
        "send_message",
        json!({"text": text, "reply_to": quote}),
        25_000,
    )
    .await?;
    Ok(())
}

fn prune_cache(base: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now
            .duration_since(modified)
            .map(|d| d.as_secs())
            .unwrap_or(0)
            > 24 * 3600
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

struct Media;

#[async_trait::async_trait]
impl Plugin for Media {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("media manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if cfg.get("enabled").and_then(Value::as_bool) == Some(false) {
            return EventResult::default();
        }
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        let name = cmd.name.as_str();
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        if name == "转链接" || name == "看链接" || name == "提取地址" || name == "url" {
            let mut found = media_in_segments(&event.segments);
            if found.is_none() {
                if let Some(reply) = event.reply_to.as_deref().filter(|s| !s.is_empty()) {
                    match ctx.message_get(reply, Some(&event.channel_id)).await {
                        Ok(value) => {
                            found = media_in_segments(&value["segments"]);
                        }
                        Err(error) => ctx.log("warn", &format!("message_get failed: {error}")),
                    }
                }
            }
            match found {
                Some((url, _kind)) => {
                    if let Err(error) = reply_text(ctx, &url, quote).await {
                        ctx.log("error", &format!("send url failed: {error}"));
                    }
                }
                None => {
                    let _ = reply_text(
                        ctx,
                        "未检测到媒体文件\n请附带图片或视频，或引用一条包含图片或视频的消息。",
                        quote,
                    )
                    .await;
                }
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if name == "转图片" || name == "转视频" || name == "预览" {
            let want_video = name == "转视频";
            let mut url = find_url(&cmd.args).or_else(|| find_url(&event.text));
            if url.is_none() {
                if let Some(reply) = event.reply_to.as_deref().filter(|s| !s.is_empty()) {
                    if let Ok(value) = ctx.message_get(reply, Some(&event.channel_id)).await {
                        url = value.get("text").and_then(Value::as_str).and_then(find_url);
                    }
                }
            }
            let Some(url) = url else {
                let _ = reply_text(
                    ctx,
                    "未检测到有效链接\n请在指令后附带 URL，或引用一条包含 URL 的消息。",
                    quote,
                )
                .await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            };
            let (ext, mime, is_video) = ext_and_mime(&url, want_video);
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let file = format!("dl-{}.{}", stamp, ext);
            let rel = format!("cache/media/{}", file);
            let cache_dir = ctx.data_dir().join("cache/media");
            let _ = std::fs::create_dir_all(&cache_dir);
            prune_cache(&cache_dir);
            let headers = json!({"User-Agent": "Mozilla/5.0"});
            match ctx
                .http_download(&url, &rel, headers, 32 * 1024 * 1024)
                .await
            {
                Ok(value) if value.get("saved").and_then(Value::as_bool) == Some(true) => {
                    let result = if is_video {
                        ctx.send_video(&rel, &file, &mime, None, None).await
                    } else {
                        ctx.send_image(&rel, &file, &mime, None, quote).await
                    };
                    if let Err(error) = result {
                        ctx.log("error", &format!("send media failed: {error}"));
                        let _ = reply_text(ctx, &format!("发送失败：{error}"), quote).await;
                    }
                }
                Ok(value) => {
                    let status = value.get("status").and_then(Value::as_u64).unwrap_or(0);
                    let _ = reply_text(ctx, &format!("下载失败：HTTP {status}"), quote).await;
                }
                Err(error) => {
                    ctx.log("error", &format!("download failed: {error}"));
                    let _ = reply_text(ctx, &format!("下载失败：{error}"), quote).await;
                }
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        EventResult::default()
    }
}

fn main() {
    acumen_sdk::run(Media);
}
