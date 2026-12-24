//! 回复卡片图：长回复排成一张 520 CSS px 版心的石墨 M3E 卡片，经宿主 CDP 整页
//! 截图返回 JPEG；截图失败由调用方退回纯文本。短回复按 plain_text_max_chars 直接发文字。
use acumen_sdk::PluginContext;
use serde_json::Value;

const CSS: &str = r#"
*{box-sizing:border-box}
html,body{margin:0;padding:0}
body{width:520px;background:#f7f8f9;color:#181c1f;font-family:"Noto Sans SC","HarmonyOS Sans SC",system-ui,-apple-system,"Segoe UI",sans-serif;-webkit-font-smoothing:antialiased}
body.dark{background:#101416;color:#e1e6ea}
.card{padding:20px 20px 16px}
.eyebrow{display:flex;align-items:center;gap:8px;margin-bottom:12px;color:#3d5a6c;font-size:12px;font-weight:700;letter-spacing:.04em}
body.dark .eyebrow{color:#a6c8dc}
.dot{width:8px;height:8px;border-radius:50%;background:currentColor;display:inline-block}
.eyebrow .time{margin-left:auto;color:#40484e;font-weight:600;letter-spacing:0}
body.dark .eyebrow .time{color:#bfc8cf}
.card-inner{background:#ffffff;border:1px solid #c2c8ce;border-radius:22px;padding:18px 18px 16px;box-shadow:0 1px 2px rgba(16,24,30,.08),0 1px 3px rgba(16,24,30,.05)}
body.dark .card-inner{background:#181d20;border-color:#404950;box-shadow:none}
.room{font-size:15px;font-weight:800;margin:0 0 8px;color:#102430}
body.dark .room{color:#cde7f6}
.body{font-size:16px;line-height:1.68;white-space:pre-wrap;word-break:break-word;margin:0;font-weight:450}
.foot{margin-top:14px;padding-top:10px;border-top:1px solid #dfe3e7;color:#40484e;font-size:11.5px;line-height:1.5;display:flex;gap:8px;flex-wrap:wrap}
body.dark .foot{border-color:#272e33;color:#bfc8cf}
.badge{display:inline-flex;align-items:center;padding:1px 8px;border-radius:999px;background:#d6e7f3;color:#102430;font-weight:700}
body.dark .badge{background:#27495c;color:#cde7f6}
"#;

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace("'", "&#39;")
}

fn is_night() -> bool {
    use chrono::Timelike;
    let hour = chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap()).hour();
    hour >= 19 || hour < 7
}

pub fn html(room: &str, body: &str, footer: &str) -> String {
    let dark = if is_night() { " class=\"dark\"" } else { "" };
    let stamp = chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap()).format("%m-%d %H:%M");
    let foot = if footer.trim().is_empty() { String::new() } else { format!(r#"<div class="foot"><span class="badge">知微</span><span>{}</span></div>"#, esc(footer)) };
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=520"><style>{CSS}</style></head>
<body{dark}><div class="card"><div class="eyebrow"><span class="dot"></span><span>知微 · {room}</span><span class="time">{stamp}</span></div>
<div class="card-inner"><h1 class="room">{room}</h1><div class="body">{body}</div>{foot}</div></div></body></html>"#,
        CSS = CSS,
        dark = dark,
        room = esc(room),
        stamp = stamp,
        body = esc(body),
        foot = foot,
    )
}

pub async fn render(ctx: &PluginContext, room: &str, text: &str, footer: &str, scale: f64, job_id: &str) -> Result<String, String> {
    let safe_id: String = job_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(48).collect();
    let rel = format!("out/card-{safe_id}.jpg");
    let page = html(room, text, footer);
    let resp = ctx.screenshot_html_full(&page, 520, 1, 8000, scale, "jpeg", 84, &rel, 25_000).await
        .map_err(|e| format!("截图失败：{}", e.message))?;
    if resp.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("截图服务未返回成功".into());
    }
    let raw_rel = resp.get("raw_path").and_then(Value::as_str).ok_or("截图服务没有返回文件")?;
    if !acumen_proto::safe_relative_path(raw_rel) { return Err("截图路径不安全".into()); }
    let raw = ctx.data_dir().join(raw_rel);
    let dest = ctx.data_dir().join(&rel);
    if let Some(parent) = dest.parent() { let _ = std::fs::create_dir_all(parent); }
    match std::fs::rename(&raw, &dest) {
        Ok(_) => {}
        Err(_) => {
            std::fs::copy(&raw, &dest).map_err(|e| format!("保存卡片失败：{e}"))?;
            let _ = std::fs::remove_file(&raw);
        }
    }
    Ok(rel)
}

pub fn should_render(cfg_enabled: bool, text: &str, plain_max: usize) -> bool {
    cfg_enabled && !text.trim().is_empty() && (plain_max == 0 || text.chars().count() > plain_max)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escapes_and_keeps_paragraphs() {
        let page = html("测试房", "第一行\n<script>alert(1)</script>", "模型 deepseek-flash · 1.2s");
        assert!(page.contains("测试房"));
        assert!(!page.contains("<script>"));
        assert!(page.contains("&lt;script&gt;"));
        assert!(page.contains("white-space:pre-wrap"));
        assert!(page.contains("知微"));
    }
    #[test]
    fn plain_threshold_controls_card() {
        assert!(!should_render(true, "短句", 120));
        assert!(should_render(true, &"长".repeat(121), 120));
        assert!(should_render(true, "短句", 0));
        assert!(!should_render(false, &"长".repeat(500), 120));
    }
}
