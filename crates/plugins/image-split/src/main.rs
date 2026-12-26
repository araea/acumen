use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use image::GenericImageView;
use serde_json::{Value, json};

fn parse_grid(arg: &str) -> Option<(u32, u32)> {
    let normalized = arg.replace(['×', '＊', '*', 'x', 'X', ' '], " ");
    let parts: Vec<&str> = normalized.split_whitespace().collect();
    if parts.len() == 1 && arg.trim().is_empty() {
        return Some((3, 3));
    }
    if parts.len() == 2 {
        return Some((parts[0].parse().ok()?, parts[1].parse().ok()?));
    }
    if parts.len() == 1 {
        let p = parts[0];
        if let Some(idx) = p.find('x').or_else(|| p.find('X')) {
            return Some((p[..idx].parse().ok()?, p[idx + 1..].parse().ok()?));
        }
    }
    None
}

fn image_url_in_segments(segments: &Value) -> Option<String> {
    for seg in segments.as_array()? {
        if seg.get("type").and_then(Value::as_str) != Some("image") {
            continue;
        }
        let data = seg.get("data")?;
        for key in ["url", "file", "src"] {
            if let Some(v) = data.get(key).and_then(Value::as_str) {
                if !v.trim().is_empty() {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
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

fn prune_dirs(out: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(out) else {
        return;
    };
    let mut dirs: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| {
            e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| (t, e.path()))
        })
        .collect();
    dirs.sort_by_key(|(t, _)| *t);
    while dirs.len() > 3 {
        let (_, path) = dirs.remove(0);
        let _ = std::fs::remove_dir_all(path);
    }
}

fn split_tiles(
    bytes: &[u8],
    rows: u32,
    cols: u32,
    out_dir: &std::path::Path,
) -> Result<Vec<String>, String> {
    if rows == 0 || cols == 0 || rows * cols > 100 {
        return Err("切分行列必须为正数且不超过 100 块".into());
    }
    let img = image::load_from_memory(bytes).map_err(|e| format!("图片读取失败：{e}"))?;
    let (width, height) = (img.width(), img.height());
    if width / cols == 0 || height / rows == 0 {
        return Err("图片太小，无法按该规格裁剪".into());
    }
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let x = (c as u64 * width as u64 / cols as u64) as u32;
            let y = (r as u64 * height as u64 / rows as u64) as u32;
            let right = ((c + 1) as u64 * width as u64 / cols as u64) as u32;
            let bottom = ((r + 1) as u64 * height as u64 / rows as u64) as u32;
            let tile = img.view(x, y, right - x, bottom - y).to_image();
            let path = out_dir.join(format!("t{}-{}.png", r + 1, c + 1));
            tile.save(&path).map_err(|e| format!("切片生成失败：{e}"))?;
            out.push(format!("t{}-{}.png", r + 1, c + 1));
        }
    }
    Ok(out)
}

struct ImageSplit;

#[async_trait::async_trait]
impl Plugin for ImageSplit {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("image_split manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if cfg.get("enabled").and_then(Value::as_bool) == Some(false) {
            return EventResult::default();
        }
        let Some(cmd_match) = event.command.as_ref() else {
            return EventResult::default();
        };
        if !matches!(cmd_match.name.as_str(), "裁剪" | "切图" | "分割") {
            return EventResult::default();
        }
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        let arg_text = cmd_match.args.trim().to_string();
        let (rows, cols) = match parse_grid(&arg_text) {
            Some(v) => v,
            None => {
                reply(
                    ctx,
                    "参数格式不正确，请用 行x列，例如 3x3，并附带或引用图片。",
                    quote,
                )
                .await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
        };
        let max_rows = cfg.get("max_rows").and_then(Value::as_u64).unwrap_or(10) as u32;
        let max_cols = cfg.get("max_cols").and_then(Value::as_u64).unwrap_or(10) as u32;
        if rows == 0 || cols == 0 {
            reply(ctx, "行数和列数都须大于 0，例如 3x3。", quote).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if rows > max_rows || cols > max_cols {
            reply(
                ctx,
                &format!("切片数量过多，最多 {} 行 x {} 列", max_rows, max_cols),
                quote,
            )
            .await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let mut url = image_url_in_segments(&event.segments);
        if url.is_none() {
            if let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty()) {
                if let Ok(value) = ctx.message_get(reply_id, Some(&event.channel_id)).await {
                    url = image_url_in_segments(&value["segments"]);
                }
            }
        }
        let Some(url) = url else {
            reply(ctx, "请在发送指令时附带图片，或引用一张图片。", quote).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let src_rel = format!("cache/input-{}.img", stamp);
        let headers = json!({"User-Agent": "Mozilla/5.0"});
        match ctx
            .http_download(&url, &src_rel, headers, 32 * 1024 * 1024)
            .await
        {
            Ok(value) if value.get("saved").and_then(Value::as_bool) == Some(true) => {}
            Ok(value) => {
                reply(
                    ctx,
                    &format!(
                        "图片下载失败：HTTP {}",
                        value.get("status").and_then(Value::as_u64).unwrap_or(0)
                    ),
                    quote,
                )
                .await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            Err(error) => {
                reply(ctx, &format!("图片下载失败：{error}"), quote).await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
        }
        let data_dir = ctx.data_dir();
        let src_abs = data_dir.join(&src_rel);
        let out_rel_dir = format!("out/split-{}", stamp);
        let out_abs = data_dir.join(&out_rel_dir);
        let out_root = data_dir.join("out");
        let _ = std::fs::create_dir_all(&out_root);
        prune_dirs(&out_root);
        let result = tokio::task::spawn_blocking(move || {
            let bytes = std::fs::read(&src_abs).map_err(|e| format!("读取下载图片失败：{e}"))?;
            let _ = std::fs::remove_file(&src_abs);
            split_tiles(&bytes, rows, cols, &out_abs)
        })
        .await;
        let files = match result {
            Ok(Ok(files)) => files,
            Ok(Err(error)) => {
                ctx.log("warn", &format!("split failed: {error}"));
                reply(ctx, &format!("处理失败：{error}"), quote).await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            Err(error) => {
                reply(ctx, &format!("处理任务中断：{error}"), quote).await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
        };
        let mut sent = 0usize;
        for file in &files {
            let rel = format!("{}/{}", out_rel_dir, file);
            match ctx.send_image(&rel, file, "image/png", None, None).await {
                Ok(_) => sent += 1,
                Err(error) => {
                    ctx.log("warn", &format!("send tile {file} failed: {error}"));
                    break;
                }
            }
        }
        ctx.log(
            "info",
            &format!("split {} tiles, sent {}", files.len(), sent),
        );
        if sent == 0 {
            reply(ctx, "发送合并图片失败：一张都没有发出去。", quote).await;
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }
}

fn main() {
    acumen_sdk::run(ImageSplit);
}
