mod ops;

use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use ops::{Transform, parse_grid_dim};
use serde_json::{Value, json};

const HELP: &str = "gif指令列表：\n· gif帮助 / gifhelp - 显示本帮助\n· 合成gif [行x列] [间隔秒] [边距] - 网格图合成动图\n· gif拼图 [列数] - 动图帧拼成网格图\n· gif拆分 - 动图拆成多张静态图\n· gif变速 [倍率] - 调整播放速度\n· gif倒放 - 倒序播放\n· gif缩放 [倍率|宽x高]\n· gif旋转 [角度]\n· gif翻转 [水平|垂直]\n· gif信息 - 查看 GIF 详情\n使用时请附带图片或引用图片消息。";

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

enum Output {
    Text(String),
    Gif(Vec<u8>),
    Png(Vec<u8>),
    Pngs(Vec<Vec<u8>>),
}

fn run_op(cmd: &str, args: &[String], bytes: &[u8]) -> Result<Output, String> {
    let arg = |i: usize| args.get(i).map(String::as_str);
    match cmd {
        "gif信息" => Ok(Output::Text(ops::gif_info(bytes)?)),
        "合成gif" => {
            let (rows, cols) = arg(0).and_then(parse_grid_dim).unwrap_or((3, 3));
            let interval: f64 = arg(1).and_then(|s| s.parse().ok()).unwrap_or(0.1);
            let margin: u32 = arg(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            Ok(Output::Gif(ops::grid_to_gif(
                bytes, rows, cols, interval, margin,
            )?))
        }
        "gif变速" => {
            let factor: f64 = arg(0).and_then(|s| s.parse().ok()).unwrap_or(2.0);
            Ok(Output::Gif(ops::process_gif(
                bytes,
                Transform::Speed(factor),
            )?))
        }
        "gif倒放" => Ok(Output::Gif(ops::process_gif(bytes, Transform::Reverse)?)),
        "gif缩放" => {
            let op = match arg(0) {
                Some(s) => {
                    if let Some((w, h)) = parse_grid_dim(s) {
                        Transform::Resize(w, h)
                    } else {
                        Transform::Scale(s.parse().unwrap_or(0.5))
                    }
                }
                None => Transform::Scale(0.5),
            };
            Ok(Output::Gif(ops::process_gif(bytes, op)?))
        }
        "gif旋转" => {
            let deg: i32 = arg(0).and_then(|s| s.parse().ok()).unwrap_or(90);
            Ok(Output::Gif(ops::process_gif(
                bytes,
                Transform::Rotate(deg),
            )?))
        }
        "gif翻转" => {
            let vertical = arg(0)
                .map(|s| s.to_lowercase())
                .is_some_and(|s| matches!(s.as_str(), "垂直" | "v" | "vertical" | "纵向"));
            Ok(Output::Gif(ops::process_gif(
                bytes,
                if vertical {
                    Transform::FlipV
                } else {
                    Transform::FlipH
                },
            )?))
        }
        "gif拼图" => {
            let cols = arg(0).and_then(|s| s.parse().ok());
            Ok(Output::Png(ops::gif_to_grid(bytes, cols)?))
        }
        "gif拆分" => Ok(Output::Pngs(ops::gif_to_pngs(bytes)?)),
        other => Err(format!("不支持的指令 {other}")),
    }
}

struct GifTool;

#[async_trait::async_trait]
impl Plugin for GifTool {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("gif manifest")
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
        let known = [
            "gif帮助",
            "gifhelp",
            "合成gif",
            "gif变速",
            "gif倒放",
            "gif信息",
            "gif缩放",
            "gif旋转",
            "gif翻转",
            "gif拆分",
            "gif拼图",
        ];
        if !known.contains(&name) {
            return EventResult::default();
        }
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        if name == "gif帮助" || name == "gifhelp" {
            let _ = reply(ctx, HELP, None).await;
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
            reply(ctx, "请附带图片或引用图片消息。", quote).await;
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
        let args: Vec<String> = cmd.args.split_whitespace().map(|s| s.to_string()).collect();
        let name_owned = name.to_string();
        let src_abs = ctx.data_dir().join(&src_rel);
        let result = tokio::task::spawn_blocking(move || {
            let bytes = std::fs::read(&src_abs).map_err(|e| format!("读取下载图片失败：{e}"))?;
            let _ = std::fs::remove_file(&src_abs);
            run_op(&name_owned, &args, &bytes)
        })
        .await;
        let output = match result {
            Ok(Ok(v)) => v,
            Ok(Err(error)) => {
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
        let data_dir = ctx.data_dir();
        let out_root = data_dir.join("out");
        let _ = std::fs::create_dir_all(&out_root);
        prune_dirs(&out_root);
        let out_rel_dir = format!("out/gif-{}", stamp);
        let out_abs = data_dir.join(&out_rel_dir);
        let _ = std::fs::create_dir_all(&out_abs);
        match output {
            Output::Text(text) => {
                reply(ctx, &text, quote).await;
            }
            Output::Gif(bytes) => {
                let path = out_abs.join("out.gif");
                if let Err(error) = std::fs::write(&path, &bytes) {
                    reply(ctx, &format!("保存失败：{error}"), quote).await;
                } else {
                    let rel = format!("{}/out.gif", out_rel_dir);
                    if let Err(error) = ctx
                        .send_image(&rel, "out.gif", "image/gif", None, None)
                        .await
                    {
                        reply(ctx, &format!("发送失败：{error}"), quote).await;
                    }
                }
            }
            Output::Png(bytes) => {
                let path = out_abs.join("out.png");
                if let Err(error) = std::fs::write(&path, &bytes) {
                    reply(ctx, &format!("保存失败：{error}"), quote).await;
                } else {
                    let rel = format!("{}/out.png", out_rel_dir);
                    if let Err(error) = ctx
                        .send_image(&rel, "out.png", "image/png", None, None)
                        .await
                    {
                        reply(ctx, &format!("发送失败：{error}"), quote).await;
                    }
                }
            }
            Output::Pngs(list) => {
                let total = list.len();
                let cap = total.min(99);
                for (idx, bytes) in list.into_iter().take(cap).enumerate() {
                    let file = format!("f{}.png", idx + 1);
                    if let Err(error) = std::fs::write(out_abs.join(&file), &bytes) {
                        ctx.log("warn", &format!("write frame {file} failed: {error}"));
                        continue;
                    }
                    let rel = format!("{}/{}", out_rel_dir, file);
                    if let Err(error) = ctx.send_image(&rel, &file, "image/png", None, None).await {
                        ctx.log("warn", &format!("send frame {file} failed: {error}"));
                        break;
                    }
                }
                if total > cap {
                    reply(ctx, &format!("切片数量过多，仅发送前 {} 张。", cap), quote).await;
                }
            }
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }
}

fn main() {
    acumen_sdk::run(GifTool);
}
