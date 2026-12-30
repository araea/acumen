use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use chrono::Timelike;
use serde_json::Value;
use std::collections::BTreeMap;

fn design_css() -> String {
    format!(
        "{}\n{}",
        acumen_cards::CARD_CSS,
        include_str!("../res/cards/help.css")
    )
}
const CARD_WIDTH: u32 = 480;
const CARD_MAX_HEIGHT: u32 = 18_000;

struct Help;

#[derive(Clone, Debug)]
struct Config {
    enabled: bool,
    private_only: bool,
    image_enabled: bool,
    image_scale: f64,
}

impl Config {
    fn from_value(v: &Value) -> Self {
        Self {
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            private_only: v
                .get("private_only")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            image_enabled: v
                .get("image_enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            image_scale: v
                .get("image_scale")
                .and_then(Value::as_f64)
                .unwrap_or(3.0)
                .clamp(1.5, 4.0),
        }
    }
}

fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

fn theme_class() -> &'static str {
    let hour = beijing_now().hour();
    if (7..=18).contains(&hour) {
        ""
    } else {
        " dark"
    }
}

fn stamp() -> String {
    beijing_now().format("%Y-%m-%d %H:%M").to_string()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn highlight(raw: &str, query: &str) -> String {
    if query.is_empty() {
        return esc(raw);
    }
    let lower_raw = raw.to_lowercase();
    let lower_q = query.to_lowercase();
    if lower_q.is_empty() {
        return esc(raw);
    }
    let mut out = String::new();
    let mut cursor = 0usize;
    while cursor < raw.len() {
        let Some(found) = lower_raw[cursor..].find(&lower_q) else {
            break;
        };
        let start = cursor + found;
        let end = start + lower_q.len();
        if !raw.is_char_boundary(start) || !raw.is_char_boundary(end) || end <= start {
            break;
        }
        if start > cursor {
            out.push_str(&esc(&raw[cursor..start]));
        }
        out.push_str("<mark>");
        out.push_str(&esc(&raw[start..end]));
        out.push_str("</mark>");
        cursor = end;
    }
    out.push_str(&esc(&raw[cursor..]));
    out
}

fn section_order() -> [&'static str; 7] {
    ["ai", "chat", "media", "group", "feed", "system", "data"]
}

fn section_title(section: &str) -> &'static str {
    match section {
        "system" => "系统",
        "chat" => "消息",
        "group" => "群管",
        "feed" => "资讯",
        "data" => "数据",
        "media" => "媒体",
        "ai" => "智能",
        _ => "其他",
    }
}

fn feature_section(feature: &Value) -> &str {
    feature.get("section").and_then(Value::as_str).unwrap_or("")
}

fn grouped(features: &[Value]) -> Vec<(String, Vec<&Value>)> {
    let order = section_order();
    let mut map: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for f in features {
        map.entry(feature_section(f).to_string())
            .or_default()
            .push(f);
    }
    let mut out = Vec::new();
    for key in order {
        if let Some(items) = map.remove(key) {
            out.push((key.to_string(), items));
        }
    }
    for (key, items) in map {
        out.push((key, items));
    }
    out
}

struct CmdLine {
    head: String,
    args: String,
    aliases: String,
    note: String,
}

impl CmdLine {
    fn raw(&self) -> String {
        format!("{} {} {} {}", self.head, self.args, self.aliases, self.note).to_lowercase()
    }
}

fn cmd_lines(prefix: &str, feature: &Value) -> Vec<CmdLine> {
    let mut out = Vec::new();
    let Some(commands) = feature.get("commands").and_then(Value::as_array) else {
        return out;
    };
    for cmd in commands {
        let name = cmd.get("name").and_then(Value::as_str).unwrap_or("");
        let args = cmd.get("args").and_then(Value::as_str).unwrap_or("");
        let note = cmd.get("note").and_then(Value::as_str).unwrap_or("");
        let aliases: Vec<&str> = cmd
            .get("aliases")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let prefixed = cmd.get("prefix").and_then(Value::as_bool).unwrap_or(true);
        let head = if prefixed {
            format!("{prefix}{name}")
        } else {
            name.to_string()
        };
        let alias = if aliases.is_empty() {
            String::new()
        } else {
            format!("（{}）", aliases.join(" / "))
        };
        out.push(CmdLine {
            head,
            args: args.trim().to_string(),
            aliases: alias,
            note: note.to_string(),
        });
    }
    out
}

fn text_commands(prefix: &str, feature: &Value) -> Vec<String> {
    cmd_lines(prefix, feature)
        .into_iter()
        .map(|c| {
            format!("  {} {} {} — {}", c.head, c.args, c.aliases, c.note)
                .trim_end()
                .to_string()
        })
        .collect()
}

fn brand_svg(class: &str) -> String {
    acumen_cards::brand_tile(class)
}

fn section_icon(section: &str) -> &'static str {
    match section {
        "ai" => "spark",
        "chat" => "chat",
        "media" => "layers",
        "group" => "shield",
        "feed" => "book",
        "system" => "sliders",
        "data" => "stats",
        _ => "puzzle",
    }
}

fn shell(
    kicker_en: &str,
    title: &str,
    subtitle: &str,
    body: &str,
    foot_right: &str,
    theme: &str,
) -> String {
    let title_class = if title.chars().count() > 15 {
        " class=\"tiny\""
    } else if title.chars().count() > 9 {
        " class=\"long\""
    } else {
        ""
    };
    let subtitle_html = if subtitle.is_empty() {
        String::new()
    } else {
        format!(r#"<p class="sub">{}</p>"#, esc(subtitle))
    };
    let foot_html = if foot_right.trim().is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="foot"><div class="foot-right">{}</div></div>"#,
            esc(foot_right)
        )
    };
    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>{css}</style></head>
<body class="md-text{theme}">{defs}<div class="shot"><div class="card">
<div class="top"><div class="brand">{brand}<div class="brand-text"><span class="brand-name">知微</span><span class="kicker-en">{kicker_en}</span></div></div><span class="stamp-pill">{stamp}</span></div>
<div class="hero"><h1{title_class}>{title}</h1>{subtitle_html}</div>
{body}
{foot_html}
</div></div></body></html>"#,
        css = design_css(),
        defs = acumen_cards::brand_defs(),
        theme = theme,
        brand = brand_svg("brand-tile"),
        kicker_en = esc(kicker_en),
        stamp = stamp(),
        title = esc(title),
        title_class = title_class,
        subtitle_html = subtitle_html,
        body = body,
        foot_html = foot_html,
    )
}

fn empty_block(title: &str, detail_html: &str) -> String {
    format!(
        r#"<div class="empty"><span class="empty-ico">{0}</span><b>{1}</b><span>{2}</span></div>"#,
        acumen_cards::icon("search"),
        esc(title),
        detail_html
    )
}

fn overview_html(prefix: &str, features: &[Value], theme: &str) -> String {
    let groups = grouped(features);
    let total = features.len();
    let cmd_total: usize = features
        .iter()
        .map(|f| {
            f.get("commands")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .unwrap_or(0)
        })
        .sum();
    let mut sections = String::new();
    for (key, items) in &groups {
        let mut rows = String::new();
        for f in items {
            let name = f
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let tagline = f
                .get("tagline")
                .and_then(Value::as_str)
                .or_else(|| f.get("summary").and_then(Value::as_str))
                .unwrap_or("")
                .trim();
            rows.push_str(&format!(
                r#"<div class="feat-row"><span class="feat-name">{}</span><span class="feat-desc">{}</span></div>"#,
                esc(name), esc(tagline),
            ));
        }
        sections.push_str(&format!(
            r#"<div class="block dir-section"><div class="sec-head"><span class="sec-ico">{icon}</span><span class="sec-title">{name}</span><span class="sec-count">{count} 项</span></div><div class="panel">{rows}</div></div>"#,
            icon = acumen_cards::icon(section_icon(key)),
            name = esc(section_title(key)),
            count = items.len(),
            rows = rows,
        ));
    }
    let gauge = format!(
        r#"<div class="gauge"><div class="g-cell"><span class="g-label">已启用功能</span><span class="g-value">{total} 项</span></div><div class="g-cell"><span class="g-label">功能分区</span><span class="g-value">{sections_n} 个</span></div><div class="g-cell"><span class="g-label">可用指令</span><span class="g-value">{cmd_total} 条</span></div></div>"#,
        sections_n = groups.len()
    );
    let body = format!("{gauge}{sections}");
    let subtitle =
        format!("发 {prefix}帮助 <功能|关键词> 看详情 · 发 {prefix}帮助 指令 看全部指令");
    shell(
        "HELP DIRECTORY",
        "功能总览",
        &subtitle,
        &body,
        &format!("{prefix}帮助 指令"),
        theme,
    )
}

fn detail_html(prefix: &str, feature: &Value, theme: &str) -> String {
    let name = feature
        .get("display_name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let id = feature.get("id").and_then(Value::as_str).unwrap_or("");
    let section = feature_section(feature);
    let summary = feature
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let help_text = feature
        .get("help_text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let mut body = String::new();
    if !summary.is_empty() {
        body.push_str(&format!(r#"<div class="lead">{}</div>"#, esc(summary)));
    }
    if !help_text.is_empty() {
        body.push_str(&format!(r#"<div class="lead">{}</div>"#, esc(help_text)));
    }
    let cmds = cmd_lines(prefix, feature);
    if !cmds.is_empty() {
        body.push_str(&format!(
            r#"<div class="block"><div class="sec-head"><span class="sec-ico">{icon}</span><span class="sec-title">指令</span><span class="sec-count">{} 条</span></div><div class="cmd-list">"#,
            cmds.len(),
            icon = acumen_cards::icon("chat")
        ));
        for c in &cmds {
            let args = if c.args.is_empty() {
                String::new()
            } else {
                format!(r#"<span class="cmd-args">{}</span>"#, esc(&c.args))
            };
            let alias = if c.aliases.is_empty() {
                String::new()
            } else {
                format!(r#"<span class="cmd-alias">别名 {}</span>"#, esc(&c.aliases))
            };
            body.push_str(&format!(
                r#"<div class="cmd-card"><div class="cmd-head"><span class="cmd-code">{}</span>{args}{alias}</div><div class="cmd-note">{}</div></div>"#,
                esc(&c.head), esc(&c.note),
            ));
        }
        body.push_str("</div></div>");
    }
    let mut chips = String::new();
    if let Some(panels) = feature.get("panels").and_then(Value::as_array) {
        for panel in panels {
            if let Some(title) = panel
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                chips.push_str(&format!(
                    r#"<span class="chip primary">面板 · {}</span>"#,
                    esc(title.trim())
                ));
            }
        }
    }
    if let Some(provides) = feature.get("provides").and_then(Value::as_array) {
        for item in provides.iter().filter_map(Value::as_str) {
            chips.push_str(&format!(
                r#"<span class="chip outline">服务 · {}</span>"#,
                esc(item)
            ));
        }
    }
    if !chips.is_empty() {
        body.push_str(&format!(r#"<div class="chips">{chips}</div>"#));
    }
    let subtitle = if id.is_empty() {
        section_title(section).to_string()
    } else {
        format!("插件 {id} · {}", section_title(section))
    };
    shell(
        "FEATURE GUIDE",
        name,
        &subtitle,
        &body,
        &format!("{prefix}帮助 <功能|关键词> 继续查"),
        theme,
    )
}

fn command_index_html(prefix: &str, features: &[Value], theme: &str) -> String {
    let mut groups = String::new();
    let mut total = 0usize;
    let mut group_count = 0usize;
    for f in features {
        let cmds = cmd_lines(prefix, f);
        if cmds.is_empty() {
            continue;
        }
        group_count += 1;
        total += cmds.len();
        let name = f
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let mut rows = String::new();
        for c in &cmds {
            let args = if c.args.is_empty() {
                String::from(" ")
            } else {
                esc(&c.args)
            };
            let alias = if c.aliases.is_empty() {
                String::new()
            } else {
                format!(" {}", esc(&c.aliases))
            };
            rows.push_str(&format!(
                r#"<div class="idx-row"><div class="idx-cmd"><span class="idx-code">{}</span><span class="idx-args">{args}</span></div><div class="idx-note">{}{alias}</div></div>"#,
                esc(&c.head), esc(&c.note),
            ));
        }
        groups.push_str(&format!(
            r#"<div class="idx-group"><div class="idx-head"><span class="idx-name">{}</span><span class="tag" data-tone="accent">{}</span><span class="idx-count">{} 条</span></div><div class="panel">{rows}</div></div>"#,
            esc(name), esc(section_title(feature_section(f))), cmds.len(),
        ));
    }
    let body = if groups.is_empty() {
        empty_block("还没有可用指令", "启用插件后指令会自动出现在这里。")
    } else {
        format!(r#"<div class="block">{groups}</div>"#)
    };
    let subtitle = format!("共 {total} 条指令 · {group_count} 项功能 · 指令前缀 {prefix}");
    shell(
        "COMMANDS",
        "指令索引",
        &subtitle,
        &body,
        &format!("{prefix}帮助 <功能|关键词> 看详情"),
        theme,
    )
}

fn search_html(prefix: &str, features: &[Value], query: &str, theme: &str) -> String {
    let q = query.to_lowercase();
    let mut hits = String::new();
    let mut count = 0usize;
    for f in features {
        let hay = f.to_string().to_lowercase();
        if !hay.contains(&q) {
            continue;
        }
        count += 1;
        let name = f
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let tagline = f
            .get("tagline")
            .and_then(Value::as_str)
            .or_else(|| f.get("summary").and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        let matching: Vec<CmdLine> = cmd_lines(prefix, f)
            .into_iter()
            .filter(|c| c.raw().contains(&q))
            .collect();
        let mut inner = String::new();
        if !matching.is_empty() {
            inner.push_str(r#"<div class="hit-cmds">"#);
            for c in matching.iter().take(8) {
                let args = if c.args.is_empty() {
                    String::new()
                } else {
                    format!(" {}", highlight(&c.args, query))
                };
                inner.push_str(&format!(
                    r#"<div class="hit-cmd"><code>{} {}</code><span>{}</span></div>"#,
                    highlight(&c.head, query),
                    args,
                    highlight(&c.note, query),
                ));
            }
            inner.push_str("</div>");
        }
        hits.push_str(&format!(
            r#"<div class="hit-card"><div class="hit-head"><span class="hit-name">{}</span><span class="hit-tag">{}</span></div>{inner}</div>"#,
            highlight(name, query), highlight(tagline, query),
        ));
    }
    let body = if count == 0 {
        empty_block(
            &format!("没有找到「{query}」"),
            &format!(
                "试试功能名、指令名或关键词；发 <code>{}</code> 看全部功能。",
                esc(&format!("{prefix}帮助"))
            ),
        )
    } else {
        format!(r#"<div class="block grid-cards">{hits}</div>"#)
    };
    let title = format!("搜索「{query}」");
    let subtitle = if count == 0 {
        format!("关键词「{query}」")
    } else {
        format!("找到 {count} 项功能 · 关键词「{query}」")
    };
    shell(
        "SEARCH",
        &title,
        &subtitle,
        &body,
        &format!("{prefix}帮助 指令 · 看全部指令"),
        theme,
    )
}

fn overview_text(prefix: &str, features: &[Value]) -> String {
    let mut out = String::from("功能总览\n");
    for (section, items) in grouped(features) {
        out.push_str(&format!("\n【{}】\n", section_title(&section)));
        for f in &items {
            let name = f.get("display_name").and_then(Value::as_str).unwrap_or("");
            let tagline = f.get("tagline").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!("· {name} — {tagline}\n"));
        }
    }
    out.push_str(&format!(
        "\n发 {prefix}帮助 指令 看全部指令；发 {prefix}帮助 <功能名|关键词> 看详情与搜索。"
    ));
    out
}

fn command_index_text(prefix: &str, features: &[Value]) -> String {
    let mut out = String::from("指令索引\n");
    for f in features {
        let lines = text_commands(prefix, f);
        if lines.is_empty() {
            continue;
        }
        let name = f.get("display_name").and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!("\n【{name}】\n"));
        out.push_str(&lines.join("\n"));
        out.push('\n');
    }
    out
}

fn search_text(prefix: &str, features: &[Value], query: &str) -> String {
    let q = query.to_lowercase();
    let mut out = String::new();
    for f in features {
        let name = f.get("display_name").and_then(Value::as_str).unwrap_or("");
        let text = f.to_string().to_lowercase();
        if text.contains(&q) {
            let tagline = f.get("tagline").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!("· {name} — {tagline}\n"));
            for line in text_commands(prefix, f) {
                if line.to_lowercase().contains(&q) {
                    out.push_str(&format!("  {line}\n"));
                }
            }
        }
    }
    if out.trim().is_empty() {
        format!("没有找到与「{query}」相关的功能或指令。发 {prefix}帮助 看功能总览。")
    } else {
        format!("搜索「{query}」：\n{out}")
    }
}

fn detail_text(prefix: &str, feature: &Value) -> String {
    let name = feature
        .get("display_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let id = feature.get("id").and_then(Value::as_str).unwrap_or("");
    let summary = feature.get("summary").and_then(Value::as_str).unwrap_or("");
    let help_text = feature
        .get("help_text")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut out = format!("{name}（{id}）\n{summary}");
    if !help_text.is_empty() {
        out.push_str(&format!("\n\n{help_text}"));
    }
    let lines = text_commands(prefix, feature);
    if !lines.is_empty() {
        out.push_str("\n\n指令：\n");
        out.push_str(&lines.join("\n"));
    }
    if let Some(panels) = feature.get("panels").and_then(Value::as_array)
        && !panels.is_empty()
    {
        let names: Vec<&str> = panels
            .iter()
            .filter_map(|p| p.get("title").and_then(Value::as_str))
            .collect();
        out.push_str(&format!("\n面板：{}（可在控制台打开）", names.join("、")));
    }
    if let Some(provides) = feature.get("provides").and_then(Value::as_array)
        && !provides.is_empty()
    {
        let names: Vec<&str> = provides.iter().filter_map(Value::as_str).collect();
        out.push_str(&format!("\n提供服务：{}", names.join("、")));
    }
    out
}

fn prune_help_files(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter(|e| e.file_name().to_string_lossy().starts_with("help-"))
        .filter_map(|e| {
            e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| (t, e.path()))
        })
        .collect();
    files.sort_by_key(|(t, _)| *t);
    while files.len() > 40 {
        let (_, path) = files.remove(0);
        let _ = std::fs::remove_file(path);
    }
}

async fn send_help_image(
    ctx: &PluginContext,
    html: &str,
    scale: f64,
    quote: Option<&str>,
) -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let rel = format!("out/help-{stamp}.png");
    let shot = ctx
        .screenshot_html_full(
            html,
            CARD_WIDTH,
            1,
            CARD_MAX_HEIGHT,
            scale,
            "png",
            96,
            &rel,
            30_000,
        )
        .await
        .map_err(|e| e.to_string())?;
    if shot.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("截图服务未返回成功".into());
    }
    let raw = shot.get("raw_path").and_then(Value::as_str).unwrap_or("");
    if raw.is_empty() || !acumen_proto::safe_relative_path(raw) {
        return Err("截图服务返回了非法缓存路径".into());
    }
    let base = ctx.data_dir();
    let bytes = std::fs::read(base.join(raw)).map_err(|e| format!("读取帮助卡片失败：{e}"))?;
    let _ = std::fs::remove_file(base.join(raw));
    if bytes.len() < 200 {
        return Err("帮助卡片为空".into());
    }
    let dest = base.join(&rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建帮助目录失败：{e}"))?;
    }
    std::fs::write(&dest, &bytes).map_err(|e| format!("写入帮助卡片失败：{e}"))?;
    if let Some(dir) = dest.parent() {
        prune_help_files(dir);
    }
    ctx.send_image(&rel, "知微帮助.png", "image/png", None, quote)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

async fn send_text_fallback(ctx: &PluginContext, text: &str) {
    let chars: Vec<char> = text.chars().collect();
    let limit = 3200usize;
    if chars.len() <= limit {
        if let Err(error) = ctx.send_text(text).await {
            ctx.log("error", &format!("help send failed: {error}"));
        }
        return;
    }
    let mut start = 0usize;
    while start < chars.len() {
        let mut end = (start + limit).min(chars.len());
        if end < chars.len()
            && let Some(pos) = (start..end).rev().find(|i| chars[*i] == '\n')
            && pos > start + limit / 2
        {
            end = pos + 1;
        }
        let chunk: String = chars[start..end].iter().collect();
        if let Err(error) = ctx.send_text(&chunk).await {
            ctx.log("error", &format!("help send failed: {error}"));
            break;
        }
        start = end;
    }
}

#[async_trait::async_trait]
impl Plugin for Help {
    fn manifest(&self) -> Manifest {
        // 运行时优先读取宿主投放的 manifest.json（改版本/文案/配置 schema 零编译）；
        // 单测与开发态回退到编译期 crate 目录路径。
        if let Ok(dir) = std::env::var("ACUMEN_PACKAGE_DIR")
            && let Ok(text) =
                std::fs::read_to_string(std::path::Path::new(&dir).join("manifest.json"))
            && let Ok(manifest) = serde_json::from_str::<Manifest>(&text)
        {
            return manifest;
        }
        let fallback = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("manifest.json");
        std::fs::read_to_string(fallback)
            .ok()
            .and_then(|text| serde_json::from_str::<Manifest>(&text).ok())
            .expect("help manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if cmd.name != "帮助" && cmd.used != "help" {
            return EventResult::default();
        }
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled {
            return EventResult::default();
        }
        if cfg.private_only && event.group_id.as_deref().is_some_and(|g| !g.is_empty()) {
            return EventResult::default();
        }
        let args = cmd.args.trim().to_string();
        let catalog = match ctx.help_catalog().await {
            Ok(v) => v,
            Err(error) => {
                let _ = ctx.send_text(&format!("帮助目录读取失败：{error}")).await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
        };
        let prefixes = catalog
            .get("prefixes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let prefix = cmd
            .prefix
            .clone()
            .unwrap_or_else(|| prefixes.first().cloned().unwrap_or_else(|| "/".into()));
        let features: Vec<Value> = catalog
            .get("features")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let theme = theme_class();
        let (html, text): (String, String) = if args.is_empty() {
            (
                overview_html(&prefix, &features, theme),
                overview_text(&prefix, &features),
            )
        } else if args == "指令" || args == "命令" || args.eq_ignore_ascii_case("commands") {
            (
                command_index_html(&prefix, &features, theme),
                command_index_text(&prefix, &features),
            )
        } else {
            let lower = args.to_lowercase();
            let matched = features.iter().find(|f| {
                f.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case(&lower))
                    || f.get("display_name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| n.to_lowercase() == lower)
            });
            match matched {
                Some(feature) => (
                    detail_html(&prefix, feature, theme),
                    detail_text(&prefix, feature),
                ),
                None => (
                    search_html(&prefix, &features, &args, theme),
                    search_text(&prefix, &features, &args),
                ),
            }
        };
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        if cfg.image_enabled && ctx.has_permission("screenshot") && ctx.has_permission("send_file")
        {
            match send_help_image(ctx, &html, cfg.image_scale, quote).await {
                Ok(()) => {
                    return EventResult {
                        action: EventAction::Consume,
                        rewrite_text: None,
                    };
                }
                Err(error) => ctx.log(
                    "warn",
                    &format!(
                        "帮助卡片图未发出，回退文字：{}",
                        error.chars().take(180).collect::<String>()
                    ),
                ),
            }
        }
        send_text_fallback(ctx, &text).await;
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }
}

fn main() {
    acumen_sdk::run(Help);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Vec<Value> {
        vec![
            json!({"id":"echo","display_name":"回声","section":"system","tagline":"复读群友的话","summary":"原样复读","help_text":"发 !echo 内容",
                "commands":[{"name":"echo","aliases":["复读"],"args":"<文本>","note":"原样复读","prefix":true}]}),
            json!({"id":"webshot","display_name":"网页截图","section":"media","tagline":"链接自动截图","summary":"网页长截图",
                "commands":[{"name":"截图","aliases":[],"args":"[链接]","note":"手动截图网页","prefix":true}]}),
            json!({"id":"ambient","display_name":"搭话","section":"ai","tagline":"像群友一样接话","summary":"自然搭话"}),
        ]
    }

    #[test]
    fn overview_card_uses_lumen_directory_and_gauge() {
        let html = overview_html("!", &catalog(), "");
        assert!(html.contains("md-text"));
        assert!(html.contains("class=\"gauge\""));
        assert!(html.contains("已启用功能"));
        assert!(html.contains("HELP DIRECTORY"));
        assert!(html.contains("功能总览"));
        assert!(html.contains("3 项"));
        assert!(html.contains("class=\"feat-row\""));
        assert!(html.contains("网页截图"));
        assert!(html.contains("链接自动截图"));
        assert!(html.contains("width=480") || html.contains("width: 480px"));
        // 品牌只在顶栏出现一次，页脚只保留上下文提示。
        assert_eq!(html.matches("class=\"brand-name\">知微").count(), 1);
        assert!(!html.contains("知微 Acumen"));
        assert!(!html.contains("foot-left"));
    }

    #[test]
    fn detail_card_lists_commands_and_escapes_html() {
        let feature = json!({"id":"echo","display_name":"回声<角>","section":"system","summary":"原样复读",
            "help_text":"发 <script>alert(1)</script>",
            "commands":[{"name":"echo","aliases":["复读"],"args":"<文本>","note":"原样复读","prefix":true}],
            "panels":[{"title":"面板"}]});
        let html = detail_html("!", &feature, " dark");
        assert!(html.contains("FEATURE GUIDE"));
        assert!(html.contains("回声&lt;角&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("!echo"));
        assert!(html.contains("别名 （复读）"));
        assert!(html.contains("面板 · 面板"));
        assert!(html.contains("cmd-list"));
        assert!(html.contains(" dark"));
    }

    #[test]
    fn write_preview_fixtures_when_requested() {
        let Some(dir) = std::env::var_os("HELP_CARD_PREVIEW_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let features = catalog();
        let samples = [
            ("overview-light", overview_html("!", &features, "")),
            ("overview-dark", overview_html("!", &features, " dark")),
            ("detail-light", detail_html("!", &features[0], "")),
            ("detail-dark", detail_html("!", &features[0], " dark")),
            ("index-light", command_index_html("!", &features, "")),
            ("index-dark", command_index_html("!", &features, " dark")),
            ("search-light", search_html("!", &features, "截图", "")),
            (
                "search-empty-light",
                search_html("!", &features, "不存在", ""),
            ),
        ];
        for (name, html) in samples {
            std::fs::write(dir.join(format!("{name}.html")), html).unwrap();
        }
    }

    #[test]
    fn command_index_and_search_cards() {
        let features = catalog();
        let index = command_index_html("!", &features, "");
        assert!(index.contains("指令索引"));
        assert!(index.contains("共 2 条指令"));
        assert!(index.contains("!截图"));
        let search = search_html("!", &features, "截图", "");
        assert!(search.contains("搜索「截图」"));
        assert!(search.contains("找到 1 项功能"));
        assert!(search.contains("<mark>截图</mark>"));
        assert!(search.contains("hit-card"));
        let empty = search_html("!", &features, "不存在", "");
        assert!(empty.contains("没有找到「不存在」"));
        assert!(empty.contains("class=\"empty\""));
    }
}
