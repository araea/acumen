use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::Value;

struct Help;

fn section_title(section: &str) -> &'static str {
    match section {
        "system" => "系统",
        "chat" => "聊天",
        "group" => "群管",
        "feed" => "资讯",
        "data" => "数据",
        "media" => "媒体",
        "ai" => "智能",
        _ => "其他",
    }
}

fn commands_text(prefix: &str, feature: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(commands) = feature.get("commands").and_then(Value::as_array) {
        for cmd in commands {
            let name = cmd.get("name").and_then(Value::as_str).unwrap_or("");
            let args = cmd.get("args").and_then(Value::as_str).unwrap_or("");
            let note = cmd.get("note").and_then(Value::as_str).unwrap_or("");
            let aliases: Vec<&str> = cmd.get("aliases").and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let prefixed = cmd.get("prefix").and_then(Value::as_bool).unwrap_or(true);
            let head = if prefixed { format!("{prefix}{name}") } else { name.to_string() };
            let alias = if aliases.is_empty() { String::new() } else { format!("（{}）", aliases.join(" / ")) };
            lines.push(format!("  {head} {args} {alias} — {note}").replace("  ", "  ").trim_end().to_string());
        }
    }
    lines
}

async fn overview(prefix: &str, features: &[Value]) -> String {
    let mut sections: std::collections::BTreeMap<String, Vec<&Value>> = std::collections::BTreeMap::new();
    for f in features {
        sections.entry(f.get("section").and_then(Value::as_str).unwrap_or("").to_string()).or_default().push(f);
    }
    let mut out = String::from("功能总览\n");
    for (section, items) in sections {
        out.push_str(&format!("\n【{}】\n", section_title(&section)));
        for f in items {
            let name = f.get("display_name").and_then(Value::as_str).unwrap_or("");
            let tagline = f.get("tagline").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!("· {name} — {tagline}\n"));
        }
    }
    out.push_str(&format!("\n发 {prefix}帮助 指令 看全部指令；发 {prefix}帮助 <功能名|关键词> 看详情与搜索。"));
    out
}

async fn command_index(prefix: &str, features: &[Value]) -> String {
    let mut out = String::from("指令索引\n");
    for f in features {
        let lines = commands_text(prefix, f);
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


async fn search(prefix: &str, features: &[Value], query: &str) -> String {
    let q = query.to_lowercase();
    let mut out = String::new();
    for f in features {
        let name = f.get("display_name").and_then(Value::as_str).unwrap_or("");
        let text = f.to_string().to_lowercase();
        if text.contains(&q) {
            let tagline = f.get("tagline").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!("· {name} — {tagline}\n"));
            for line in commands_text(prefix, f) {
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

async fn detail(prefix: &str, feature: &Value) -> String {
    let name = feature.get("display_name").and_then(Value::as_str).unwrap_or("");
    let id = feature.get("id").and_then(Value::as_str).unwrap_or("");
    let summary = feature.get("summary").and_then(Value::as_str).unwrap_or("");
    let help_text = feature.get("help_text").and_then(Value::as_str).unwrap_or("");
    let mut out = format!("{name}（{id}）\n{summary}");
    if !help_text.is_empty() {
        out.push_str(&format!("\n\n{help_text}"));
    }
    let lines = commands_text(prefix, feature);
    if !lines.is_empty() {
        out.push_str("\n\n指令：\n");
        out.push_str(&lines.join("\n"));
    }
    if let Some(panels) = feature.get("panels").and_then(Value::as_array) {
        if !panels.is_empty() {
            let names: Vec<&str> = panels.iter().filter_map(|p| p.get("title").and_then(Value::as_str)).collect();
            out.push_str(&format!("\n面板：{}（可在控制台打开）", names.join("、")));
        }
    }
    if let Some(provides) = feature.get("provides").and_then(Value::as_array) {
        if !provides.is_empty() {
            let names: Vec<&str> = provides.iter().filter_map(Value::as_str).collect();
            out.push_str(&format!("\n提供服务：{}", names.join("、")));
        }
    }
    out
}


#[async_trait::async_trait]
impl Plugin for Help {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("help manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if cmd.name != "帮助" && cmd.used != "help" {
            return EventResult::default();
        }
        let args = cmd.args.trim().to_string();
        let catalog = match ctx.help_catalog().await {
            Ok(v) => v,
            Err(error) => {
                let _ = ctx.send_text(&format!("帮助目录读取失败：{error}")).await;
                return EventResult { action: EventAction::Consume, rewrite_text: None };
            }
        };
        let prefixes = catalog.get("prefixes").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
        let prefix = cmd.prefix.clone().unwrap_or_else(|| prefixes.first().cloned().unwrap_or_else(|| "/".into()));
        let features: Vec<Value> = catalog.get("features").and_then(Value::as_array).cloned().unwrap_or_default();
        let text = if args.is_empty() {
            overview(&prefix, &features).await
        } else if args == "指令" || args == "命令" || args.eq_ignore_ascii_case("commands") {
            command_index(&prefix, &features).await
        } else {
            let lower = args.to_lowercase();
            let matched = features.iter().find(|f| {
                f.get("id").and_then(Value::as_str).is_some_and(|id| id.eq_ignore_ascii_case(&lower))
                    || f.get("display_name").and_then(Value::as_str).is_some_and(|n| n.to_lowercase() == lower)
            });
            match matched {
                Some(feature) => detail(&prefix, feature).await,
                None => search(&prefix, &features, &args).await,
            }
        };
        let clipped: String = text.chars().take(7800).collect();
        match ctx.send_text(&clipped).await {
            Ok(_) => {}
            Err(error) => ctx.log("error", &format!("help send failed: {error}")),
        }
        EventResult { action: EventAction::Consume, rewrite_text: None }
    }
}

fn main() {
    acumen_sdk::run(Help);
}

