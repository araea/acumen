use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use pulldown_cmark::{Options, Parser, html};
use serde_json::{Value, json};

const FENCE: &str = "\u{60}\u{60}\u{60}";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn cfg_str(cfg: &Value, key: &str, default: &str) -> String {
    cfg.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
        .to_string()
}
fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}
fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with(FENCE) || t.starts_with("~~~")
}

fn preprocess(source: &str, keep_breaks: bool) -> String {
    if !keep_breaks {
        return source.to_string();
    }
    let mut out = String::new();
    let mut in_fence = false;
    for line in source.lines() {
        if is_fence(line) {
            in_fence = !in_fence;
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if !in_fence && !line.trim().is_empty() && !line.trim_start().starts_with('|') {
            out.push_str(line.trim_end());
            out.push_str("  \n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn markdown_to_html(source: &str, keep_breaks: bool) -> String {
    let prepared = preprocess(source, keep_breaks);
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    let parser = Parser::new_ext(&prepared, options);
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
}

fn split_blocks(source: &str) -> Vec<String> {
    let mut blocks: Vec<String> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut in_fence = false;
    for line in source.lines() {
        if is_fence(line) {
            in_fence = !in_fence;
        }
        if !in_fence && line.trim().is_empty() {
            if !current.is_empty() {
                let block = current.join("\n").trim().to_string();
                if !block.is_empty() {
                    blocks.push(block);
                }
                current.clear();
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        let block = current.join("\n").trim().to_string();
        if !block.is_empty() {
            blocks.push(block);
        }
    }
    blocks
}

fn estimate_height(block: &str, width: u32, font_size: u32) -> f32 {
    let cpl = (((width.saturating_sub(64)) as f32) / (font_size as f32 * 1.05)).max(10.0);
    let line_h = font_size as f32 * 1.8;
    let mut height = 0.0;
    let mut in_fence = false;
    let mut lines = 0.0f32;
    for line in block.lines() {
        let trimmed = line.trim_start();
        if is_fence(line) {
            in_fence = !in_fence;
            height += font_size as f32;
            continue;
        }
        let scale = if in_fence {
            0.92
        } else if trimmed.starts_with('#') {
            1.35
        } else {
            1.0
        };
        let chars = line.chars().count() as f32;
        let wrapped = (chars / (cpl * scale)).ceil().max(1.0);
        height += wrapped * line_h * scale;
        lines += 1.0;
    }
    if block.trim_start().starts_with('|') {
        height *= 1.15;
    }
    height + 18.0 + (lines * 1.5)
}

const CSS: &str = "*{box-sizing:border-box}html,body{margin:0;padding:0;background:__BG__;color:__FG__;font-family:'Noto Sans CJK SC','Noto Sans SC','Droid Sans Fallback',sans-serif;-webkit-font-smoothing:antialiased}body{padding:24px 24px 20px}.doc{font-size:__FS__px;line-height:1.72;word-break:break-word}.doc>*:first-child{margin-top:0}h1,h2,h3,h4{line-height:1.3;font-weight:800;margin:1.1em 0 .5em;letter-spacing:.01em}h1{font-size:1.65em}h2{font-size:1.32em}h3{font-size:1.14em}p{margin:.55em 0}a{color:__ACCENT__;text-decoration:none}strong{font-weight:800}code{font-family:'JuliaMono','Noto Sans Mono CJK SC',monospace;background:__CODEBG__;padding:.12em .38em;border-radius:6px;font-size:.9em}pre{background:__CODEBG__;border:1px solid __BORDER__;border-radius:14px;padding:14px 16px;overflow:hidden;white-space:pre-wrap}pre code{background:transparent;padding:0}blockquote{margin:.8em 0;padding:.35em 0 .35em 14px;border-left:4px solid __ACCENT__;color:__SUB__}ul,ol{padding-left:1.45em;margin:.55em 0}li{margin:.22em 0}table{border-collapse:collapse;margin:.8em 0;width:100%;font-size:.92em}th,td{border:1px solid __BORDER__;padding:7px 10px;text-align:left}th{background:__CODEBG__;font-weight:700}hr{border:0;border-top:1px solid __BORDER__;margin:1em 0}img{max-width:100%}.pageno{position:fixed;right:16px;bottom:10px;font-size:12px;color:__SUB__}";

fn render_page(body_html: &str, cfg: &Value, page: usize, total: usize) -> String {
    let dark = cfg_str(cfg, "theme", "light") == "dark";
    let bg = if dark { "#131318" } else { "#fbf8ff" };
    let fg = if dark { "#e7e3ec" } else { "#1a1b22" };
    let sub = if dark { "#b9b4c2" } else { "#5a5965" };
    let codebg = if dark { "#1f1f25" } else { "#efedf6" };
    let border = if dark { "#3a3a44" } else { "#d9d6e2" };
    let accent = if dark { "#bac3ff" } else { "#24389c" };
    let fs = cfg_u64(cfg, "font_size", 18).clamp(14, 26);
    let css = CSS
        .replace("__BG__", bg)
        .replace("__FG__", fg)
        .replace("__SUB__", sub)
        .replace("__CODEBG__", codebg)
        .replace("__BORDER__", border)
        .replace("__ACCENT__", accent)
        .replace("__FS__", &fs.to_string());
    let pager = if total > 1 {
        format!("<div class=\"pageno\">{}/{}</div>", page, total)
    } else {
        String::new()
    };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>{css}</style></head><body><div class=\"doc\">{body_html}</div>{pager}</body></html>"
    )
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

async fn reply(ctx: &PluginContext, text: &str, quote: Option<&str>) {
    let _ = ctx
        .call_timeout(
            "send_message",
            json!({"text": text, "reply_to": quote}),
            25_000,
        )
        .await;
}

const USAGE: &str =
    "把 Markdown 渲染成图：\n· md 后面直接写内容，可以多行\n· 或者引用一条消息，只发 md";

struct MarkdownRender;

#[async_trait::async_trait]
impl Plugin for MarkdownRender {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("markdown manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if !matches!(cmd.name.as_str(), "md" | "markdown" | "渲染") {
            return EventResult::default();
        }
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        let mut source = cmd.args.trim().to_string();
        if source.is_empty() {
            if let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty()) {
                if let Ok(value) = ctx.message_get(reply_id, Some(&event.channel_id)).await {
                    source = value
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                }
            }
        }
        if source.trim().is_empty() {
            reply(ctx, USAGE, quote).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let max_chars = cfg_u64(&cfg, "max_chars", 20000) as usize;
        let mut truncated_input = false;
        if source.chars().count() > max_chars {
            source = source.chars().take(max_chars).collect();
            truncated_input = true;
        }
        let width = cfg_u64(&cfg, "width", 560).clamp(320, 1200) as u32;
        let font_size = cfg_u64(&cfg, "font_size", 18).clamp(14, 26) as u32;
        let scale = cfg
            .get("image_scale")
            .and_then(Value::as_f64)
            .unwrap_or(2.0)
            .clamp(1.0, 4.0);
        let page_height = cfg_u64(&cfg, "page_height", 2000).clamp(600, 8000) as f32;
        let max_pages = cfg_u64(&cfg, "max_pages", 6).clamp(1, 10) as usize;
        let keep_breaks = cfg_bool(&cfg, "keep_line_breaks", true);
        let blocks = split_blocks(&source);
        let budget = page_height - 72.0;
        let mut pages: Vec<(Vec<String>, f32)> = Vec::new();
        let mut current: Vec<String> = Vec::new();
        let mut current_h = 0.0f32;
        for block in blocks {
            let h = estimate_height(&block, width, font_size);
            if !current.is_empty() && current_h + h > budget {
                pages.push((std::mem::take(&mut current), current_h));
                current_h = 0.0;
            }
            current.push(block);
            current_h += h;
        }
        if !current.is_empty() {
            pages.push((current, current_h));
        }
        if pages.is_empty() {
            reply(ctx, USAGE, quote).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let total_pages = pages.len();
        let send_pages = total_pages.min(max_pages);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let data_dir = ctx.data_dir();
        let out_root = data_dir.join("out/md");
        let _ = std::fs::create_dir_all(&out_root);
        prune_dirs(&out_root);
        let rel_dir = format!("out/md/md-{}", stamp);
        let abs_dir = data_dir.join(&rel_dir);
        if let Err(error) = std::fs::create_dir_all(&abs_dir) {
            reply(ctx, &format!("❌ 保存目录失败：{error}"), quote).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let mut sent = 0usize;
        for idx in 0..send_pages {
            let (parts, est) = &pages[idx];
            let body = markdown_to_html(&parts.join("\n\n"), keep_breaks);
            let html = render_page(&body, &cfg, idx + 1, total_pages);
            let height = ((est * 1.18) + 120.0).min(page_height).max(320.0) as u32;
            let file = format!("page-{}.png", idx + 1);
            let rel = format!("{}/{}", rel_dir, file);
            match ctx
                .screenshot_html(&html, width, height, scale, &rel, 20_000)
                .await
            {
                Ok(shot) if shot.get("ok").and_then(Value::as_bool) == Some(true) => {}
                Ok(_) => {
                    reply(ctx, &format!("❌ 第 {} 页渲染失败", idx + 1), quote).await;
                    break;
                }
                Err(error) => {
                    reply(
                        ctx,
                        &format!("❌ 第 {} 页渲染失败：{error}", idx + 1),
                        quote,
                    )
                    .await;
                    break;
                }
            }
            match ctx
                .send_image(
                    &rel,
                    &file,
                    "image/png",
                    None,
                    if idx == 0 { quote } else { None },
                )
                .await
            {
                Ok(_) => sent += 1,
                Err(error) => {
                    ctx.log(
                        "error",
                        &format!("markdown send page {} failed: {error}", idx + 1),
                    );
                    break;
                }
            }
        }
        if sent == 0 {
            reply(ctx, "❌ 没有渲染出任何页面。", quote).await;
        } else {
            let mut notes: Vec<String> = Vec::new();
            if total_pages > max_pages {
                notes.push(format!(
                    "内容较长，已渲染前 {} 页（共 {} 页）。",
                    max_pages, total_pages
                ));
            }
            if truncated_input {
                notes.push(format!("输入超过 {} 字，已截断后渲染。", max_chars));
            }
            if !notes.is_empty() {
                let _ = ctx.send_text(&notes.join("\n")).await;
            }
            ctx.log(
                "info",
                &format!("markdown rendered {} pages (total {})", sent, total_pages),
            );
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }
}

fn main() {
    acumen_sdk::run(MarkdownRender);
}
