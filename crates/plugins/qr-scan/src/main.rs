mod qr;

use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Value, json};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq)]
enum Intent {
    Scan,
    Generate,
    Either,
}

fn intent_of(name: &str) -> Option<Intent> {
    match name {
        "扫码" | "识别二维码" => Some(Intent::Scan),
        "生成二维码" | "转二维码" | "做二维码" | "二维码生成" | "qrgen" => {
            Some(Intent::Generate)
        }
        "二维码" | "qr" | "qrcode" => Some(Intent::Either),
        _ => None,
    }
}

fn image_urls(segments: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(items) = segments.as_array() {
        for seg in items {
            if seg.get("type").and_then(Value::as_str) != Some("image") {
                continue;
            }
            let Some(data) = seg.get("data") else {
                continue;
            };
            for key in ["url", "file", "src"] {
                if let Some(v) = data.get(key).and_then(Value::as_str) {
                    let v = v.trim();
                    if !v.is_empty() && !out.iter().any(|x| x == v) {
                        out.push(v.to_string());
                        break;
                    }
                }
            }
        }
    }
    out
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
        let (_, p) = dirs.remove(0);
        let _ = std::fs::remove_dir_all(p);
    }
}

async fn do_scan(ctx: &PluginContext, cfg: &Value, urls: &[String], quote: Option<&str>) {
    let max_images = cfg
        .get("max_images")
        .and_then(Value::as_u64)
        .unwrap_or(4)
        .clamp(1, 8) as usize;
    let max_codes = cfg
        .get("max_codes")
        .and_then(Value::as_u64)
        .unwrap_or(12)
        .clamp(1, 50) as usize;
    let timeout_secs = cfg
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(30)
        .clamp(5, 120);
    let started = Instant::now();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let data_dir = ctx.data_dir();
    let mut scanned: Vec<(Vec<u8>, Vec<qr::Decoded>)> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let mut total = 0usize;
    for (idx, url) in urls.iter().take(max_images).enumerate() {
        if started.elapsed().as_secs() >= timeout_secs {
            break;
        }
        let rel = format!("cache/qr-{}-{}.img", stamp, idx);
        let headers = json!({"User-Agent": "Mozilla/5.0"});
        match ctx
            .http_download(url, &rel, headers, 30 * 1024 * 1024)
            .await
        {
            Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {}
            Ok(v) => {
                failures.push(format!(
                    "第 {} 张下载失败：HTTP {}",
                    idx + 1,
                    v.get("status").and_then(Value::as_u64).unwrap_or(0)
                ));
                continue;
            }
            Err(error) => {
                failures.push(format!("第 {} 张下载失败：{error}", idx + 1));
                continue;
            }
        }
        let bytes = match std::fs::read(data_dir.join(&rel)) {
            Ok(b) => b,
            Err(error) => {
                failures.push(format!("第 {} 张读取失败：{error}", idx + 1));
                continue;
            }
        };
        let _ = std::fs::remove_file(data_dir.join(&rel));
        let remaining = timeout_secs
            .saturating_sub(started.elapsed().as_secs())
            .max(5);
        let scan_bytes = bytes.clone();
        let codes = match tokio::task::spawn_blocking(move || {
            qr::scan_image(&scan_bytes, max_codes, remaining)
        })
        .await
        {
            Ok(Ok(codes)) => codes,
            Ok(Err(error)) => {
                failures.push(format!("第 {} 张识别失败：{error}", idx + 1));
                continue;
            }
            Err(error) => {
                failures.push(format!("第 {} 张识别任务异常：{error}", idx + 1));
                continue;
            }
        };
        total += codes.len();
        scanned.push((bytes, codes));
        if total >= max_codes {
            break;
        }
    }
    if total == 0 {
        let mut out =
            String::from("没有识别到二维码\n请确认图片清晰、二维码完整；可以放大后再试。");
        for failure in &failures {
            out.push('\n');
            out.push_str(failure);
        }
        reply(ctx, &out, quote).await;
        return;
    }
    let mut lines: Vec<String> = Vec::new();
    for (_, codes) in &scanned {
        for code in codes {
            lines.push(code.text.clone());
        }
    }
    lines.truncate(max_codes);
    let text = if lines.len() == 1 {
        lines[0].clone()
    } else {
        let mut out = format!("识别到 {} 个二维码：\n", lines.len());
        for (idx, line) in lines.iter().enumerate() {
            out.push_str(&format!("{}. {}\n", idx + 1, line));
        }
        out.trim_end().to_string()
    };
    reply(ctx, &text, quote).await;
    let annotate = cfg.get("annotate").and_then(Value::as_bool).unwrap_or(true);
    if annotate && lines.len() > 1 {
        let out_root = data_dir.join("out");
        let _ = std::fs::create_dir_all(&out_root);
        prune_dirs(&out_root);
        let rel_dir = format!("out/qr-{}", stamp);
        let abs_dir = data_dir.join(&rel_dir);
        let _ = std::fs::create_dir_all(&abs_dir);
        let mut seq = 0usize;
        for (bytes, codes) in &scanned {
            if codes.is_empty() {
                continue;
            }
            let b = bytes.clone();
            let c = codes.clone();
            let png = match tokio::task::spawn_blocking(move || qr::annotate_png(&b, &c)).await {
                Ok(Ok(png)) => png,
                Ok(Err(error)) => {
                    ctx.log("warn", &format!("qr annotate failed: {error}"));
                    continue;
                }
                Err(error) => {
                    ctx.log("warn", &format!("qr annotate task failed: {error}"));
                    continue;
                }
            };
            seq += 1;
            let file = format!("qr-mark-{}.png", seq);
            if std::fs::write(abs_dir.join(&file), &png).is_err() {
                continue;
            }
            let rel = format!("{}/{}", rel_dir, file);
            let _ = ctx.send_image(&rel, &file, "image/png", None, None).await;
        }
    }
    ctx.log(
        "info",
        &format!(
            "qr scan: {} codes from {} images",
            lines.len(),
            scanned.len()
        ),
    );
}

async fn do_generate(ctx: &PluginContext, cfg: &Value, content: &str, quote: Option<&str>) {
    if !cfg.get("generate").and_then(Value::as_bool).unwrap_or(true) {
        reply(
            ctx,
            "二维码生成已关闭，当前只支持识别图片里的二维码。",
            quote,
        )
        .await;
        return;
    }
    let content = content.trim();
    if content.is_empty() {
        reply(ctx, "❌ 没有可以转成二维码的内容\n发「生成二维码 内容」，或引用一条文字消息再发「生成二维码」。", quote).await;
        return;
    }
    let prepared = qr::prepare(content);
    let to_encode = prepared.text.clone();
    let rendered = match tokio::task::spawn_blocking(move || qr::generate(&to_encode)).await {
        Ok(Ok(rendered)) => rendered,
        Ok(Err(chars)) => {
            reply(ctx, &format!("❌ 内容太长，一个二维码装不下\n这段有 {} 个字，一个码最多装约 980 个汉字或 2900 个英文字符\n长内容可以先放到网页或文档里，再用链接生成", chars), quote).await;
            return;
        }
        Err(error) => {
            reply(ctx, &format!("❌ 二维码生成任务异常：{error}"), quote).await;
            return;
        }
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let data_dir = ctx.data_dir();
    let out_root = data_dir.join("out");
    let _ = std::fs::create_dir_all(&out_root);
    prune_dirs(&out_root);
    let rel_dir = format!("out/qr-{}", stamp);
    let abs_dir = data_dir.join(&rel_dir);
    if let Err(error) = std::fs::create_dir_all(&abs_dir) {
        reply(ctx, &format!("❌ 保存失败：{error}"), quote).await;
        return;
    }
    let file = "qr.png".to_string();
    if let Err(error) = std::fs::write(abs_dir.join(&file), &rendered.png) {
        reply(ctx, &format!("❌ 保存失败：{error}"), quote).await;
        return;
    }
    let rel = format!("{}/{}", rel_dir, file);
    match ctx
        .send_image(&rel, "qr.png", "image/png", None, quote)
        .await
    {
        Ok(_) => ctx.log(
            "info",
            &format!(
                "qr generate: {} chars, {} modules",
                prepared.text.chars().count(),
                rendered.modules
            ),
        ),
        Err(error) => {
            ctx.log("error", &format!("qr image send failed: {error}"));
            reply(ctx, &format!("❌ 二维码图片没能发出：{error}"), quote).await;
            return;
        }
    }
    let mut notes: Vec<String> = Vec::new();
    if prepared.completed {
        notes.push(format!("🔗 已补全协议头\n{}", prepared.text));
    }
    if rendered.is_dense() {
        notes.push(
            "⚠️ 内容较多，二维码比较密\n扫不出来时，先把图片放大再扫，或缩短内容".to_string(),
        );
    }
    if !notes.is_empty() {
        let _ = ctx
            .call_timeout("send_message", json!({"text": notes.join("\n\n")}), 25_000)
            .await;
    }
}

struct QrScan;

#[async_trait::async_trait]
impl Plugin for QrScan {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("qr_scan manifest")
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
        let Some(intent) = intent_of(&cmd.name) else {
            return EventResult::default();
        };
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        let mut urls = image_urls(&event.segments);
        let mut quoted_text = String::new();
        let mut quoted_media_loaded = false;
        let load_quoted = async |urls: &mut Vec<String>, quoted_text: &mut String| {
            if let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty()) {
                if let Ok(value) = ctx.message_get(reply_id, Some(&event.channel_id)).await {
                    for u in image_urls(&value["segments"]) {
                        if !urls.contains(&u) {
                            urls.push(u);
                        }
                    }
                    if let Some(t) = value.get("text").and_then(Value::as_str) {
                        *quoted_text = t.to_string();
                    }
                }
            }
        };
        let args = cmd.args.trim().to_string();
        let do_generate_mode = match intent {
            Intent::Scan => false,
            Intent::Generate => true,
            Intent::Either => {
                if urls.is_empty() && args.is_empty() {
                    load_quoted(&mut urls, &mut quoted_text).await;
                    quoted_media_loaded = true;
                }
                urls.is_empty() && (cfg.get("generate").and_then(Value::as_bool).unwrap_or(true))
            }
        };
        if do_generate_mode {
            let content = if !args.is_empty() {
                args
            } else {
                if !quoted_media_loaded {
                    load_quoted(&mut urls, &mut quoted_text).await;
                }
                quoted_text
            };
            do_generate(ctx, &cfg, &content, quote).await;
        } else {
            if urls.is_empty() {
                load_quoted(&mut urls, &mut quoted_text).await;
            }
            if urls.is_empty() {
                if intent == Intent::Either {
                    reply(ctx, "❌ 没有找到图片或文字\n识别：发「二维码」时附上图片，或引用一张图片\n生成：发「二维码 内容」，或引用一条文字消息", quote).await;
                } else {
                    reply(
                        ctx,
                        "❌ 没有可以识别的图片\n发「扫码」时附上图片，或引用一张含二维码的图片。",
                        quote,
                    )
                    .await;
                }
            } else {
                do_scan(ctx, &cfg, &urls, quote).await;
            }
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }
}

fn main() {
    acumen_sdk::run(QrScan);
}
