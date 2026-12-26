use crate::{Config, book_lock, gate, match_rule, model};
use acumen_sdk::{EventEnvelope, PluginContext};
use serde_json::{Value, json};

fn object(value: &Value) -> Value {
    value
        .get("member")
        .cloned()
        .unwrap_or_else(|| value.clone())
}

async fn is_manager(ctx: &PluginContext, event: &EventEnvelope, cfg: &Config) -> bool {
    if cfg.admins.iter().any(|u| u == &event.user_id) {
        return true;
    }
    if cfg.managers == "admin" {
        return false;
    }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    let Ok(value) = ctx.member_get(group, &event.user_id).await else {
        return false;
    };
    let member = object(&value);
    let roles = member
        .get("roles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for role in roles {
        for key in ["id", "name", "role"] {
            let name = role.get(key).and_then(Value::as_str).unwrap_or("");
            if name.eq_ignore_ascii_case("OWNER") || name.eq_ignore_ascii_case("ADMIN") {
                return true;
            }
        }
        if let Some(name) = role.as_str() {
            if name.eq_ignore_ascii_case("OWNER") || name.eq_ignore_ascii_case("ADMIN") {
                return true;
            }
        }
    }
    false
}

pub fn command_prefix(ctx: &PluginContext, text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let prefixes = ctx
        .instance_info()
        .get("prefixes")
        .and_then(Value::as_array)?;
    for p in prefixes {
        if let Some(p) = p.as_str() {
            if !p.is_empty() && trimmed.starts_with(p) {
                return Some(p.to_string());
            }
        }
    }
    None
}

pub async fn trial(
    ctx: &PluginContext,
    cfg: &Config,
    text: &str,
    group: Option<&str>,
    at_bot: bool,
) -> Value {
    let text = text.trim();
    if text.is_empty() {
        return json!({"hit": false, "message": "先说一句要试的话。"});
    }
    let prefix = command_prefix(ctx, text);
    let asked = match_rule::Asked::new(text, at_bot, group, prefix.as_deref());
    let found = {
        let _guard = book_lock().lock().await;
        let book = model::load_book(ctx);
        match_rule::best(&book.rules, &asked, cfg.limits.contains_max_chars)
            .map(|(r, k)| (r.clone(), k))
    };
    let Some((rule, keyword)) = found else {
        let _guard = book_lock().lock().await;
        let book = model::load_book(ctx);
        let near = match_rule::near_miss(&book.rules, &asked, cfg.limits.contains_max_chars);
        let message = match near {
            Some(why) => format!("没有规则会回这句：{why}"),
            None => "没有规则会回这句。".to_string(),
        };
        return json!({"hit": false, "message": message});
    };
    let mut blocks: Vec<String> = Vec::new();
    if !cfg.enabled {
        blocks.push("插件总开关关着。".into());
    }
    let place = group.unwrap_or("*");
    if place != "*" {
        let mut g = gate::gate();
        if let Some(why) = g.hold(place, "", &rule, cfg) {
            blocks.push(why);
        }
    }
    let message = format!(
        "会由 #{} {} 回复：{}匹配，对上了「{}」。",
        rule.id,
        rule.title(),
        match_rule::mode_label(&rule.mode),
        keyword
    );
    json!({"hit": true, "rule_id": rule.id, "keyword": keyword, "message": message, "blocks": blocks})
}

fn rule_line(rule: &model::Rule) -> String {
    let state = if rule.enabled { "" } else { " [停用]" };
    let scope = if rule.groups.is_empty() {
        "全部群".to_string()
    } else {
        rule.groups.join(",")
    };
    let reply = rule
        .replies
        .first()
        .map(|r| r.brief(28))
        .unwrap_or_default();
    format!(
        "#{}{} {}「{}」→ {}（{}；回过 {} 次）",
        rule.id,
        state,
        match_rule::mode_label(&rule.mode),
        rule.title(),
        reply,
        scope,
        rule.hits
    )
}

pub async fn list_text(ctx: &PluginContext, group: Option<&str>, covers_only: bool) -> String {
    let _guard = book_lock().lock().await;
    let book = model::load_book(ctx);
    let mut lines: Vec<String> = Vec::new();
    for rule in &book.rules {
        if covers_only && (!rule.enabled || !rule.covers(group)) {
            continue;
        }
        lines.push(rule_line(rule));
    }
    if lines.is_empty() {
        return "现在没有自动回复规则。".into();
    }
    let mut out = format!("自动回复规则（{} 条）：\n", lines.len());
    for line in lines.into_iter().take(50) {
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

pub async fn run_menu(ctx: &PluginContext, event: &EventEnvelope) -> String {
    let group = event.group_id.as_deref().filter(|g| !g.is_empty());
    let _guard = book_lock().lock().await;
    let book = model::load_book(ctx);
    let mut lines: Vec<String> = Vec::new();
    for rule in &book.rules {
        if !rule.enabled || !rule.covers(group) {
            continue;
        }
        let kw = rule.keywords.join("、");
        let hint = rule
            .replies
            .first()
            .map(|r| r.brief(24))
            .unwrap_or_default();
        lines.push(format!("· {} — {}", kw, hint));
    }
    if lines.is_empty() {
        return "本群暂时没有可问的问答。".into();
    }
    let mut out = String::from("本群能问：\n");
    for line in lines.into_iter().take(40) {
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

const USAGE: &str = "用法：自动回复 列表 | 加 [精确|包含|开头|正则] 触发词[,触发词] => 回复 | 删 <序号> | 开关 <序号> | 试 <一句话> | 恢复 | 帮助";

async fn add_rule(ctx: &PluginContext, event: &EventEnvelope, arg: &str) -> String {
    let mut rest = arg.trim();
    let mut mode = "contains".to_string();
    for word in ["精确", "包含", "开头", "正则"] {
        if let Some(after) = rest.strip_prefix(word) {
            if after.starts_with(' ') || after.starts_with(':') || after.starts_with('：') {
                mode = match_rule::mode_parse(word).unwrap_or_else(|| "contains".into());
                rest = after
                    .trim_start_matches(|c: char| c == ' ' || c == ':' || c == '：')
                    .trim();
                break;
            }
        }
    }
    let Some((kw_part, reply_part)) = rest
        .split_once("=>")
        .or_else(|| rest.split_once("＝>"))
        .or_else(|| rest.split_once("->"))
    else {
        return format!("没找到回复分隔符。{}", USAGE);
    };
    let keywords: Vec<String> = kw_part
        .split(|c| c == '/' || c == ',' || c == '，')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let reply = reply_part.trim().to_string();
    let group = event.group_id.clone().filter(|g| !g.is_empty());
    let now = model::now_secs();
    let mut rule = model::Rule {
        mode,
        keywords,
        replies: vec![model::Reply::text(reply)],
        groups: group.iter().cloned().collect(),
        private: group.is_none(),
        author: event.user_id.clone(),
        created_at: now,
        updated_at: now,
        ..Default::default()
    };
    rule.tidy();
    if let Some(problem) = rule.problem() {
        return format!("规则有问题：{problem}");
    }
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    if book.rules.len() >= model::MAX_RULES {
        return format!("规则已经 {} 条了，删掉一些再加。", model::MAX_RULES);
    }
    let next = book
        .rules
        .iter()
        .filter_map(|r| Some(r.id))
        .max()
        .unwrap_or(0)
        .max(book.next_id)
        + 1;
    rule.id = next;
    book.next_id = next;
    book.rules.push(rule);
    if let Err(error) = model::save_book(ctx, &book) {
        return format!("保存失败：{error}");
    }
    format!("已添加规则 #{}。", next)
}

fn parse_id(arg: &str) -> Option<u32> {
    let raw = arg.trim().trim_start_matches('#').trim_start_matches('＃');
    raw.parse::<u32>().ok()
}

async fn delete_rule(ctx: &PluginContext, event: &EventEnvelope, arg: &str) -> String {
    let Some(id) = parse_id(arg) else {
        return "要删哪条？发「自动回复 删 <序号>」。".into();
    };
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    let Some(pos) = book.rules.iter().position(|r| r.id == id) else {
        return format!("没有规则 #{}。", id);
    };
    let rule = book.rules.remove(pos);
    book.trash.push(model::Trashed {
        rule,
        at: model::now_secs(),
        group: event.group_id.clone().unwrap_or_default(),
    });
    let overflow = book.trash.len().saturating_sub(model::TRASH_KEEP);
    book.trash.drain(..overflow);
    if let Err(error) = model::save_book(ctx, &book) {
        return format!("保存失败：{error}");
    }
    format!("已删除规则 #{}，可用「自动回复 恢复」找回。", id)
}

async fn toggle_rule(ctx: &PluginContext, arg: &str) -> String {
    let Some(id) = parse_id(arg) else {
        return "要切换哪条？发「自动回复 开关 <序号>」。".into();
    };
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    let Some(rule) = book.rules.iter_mut().find(|r| r.id == id) else {
        return format!("没有规则 #{}。", id);
    };
    rule.enabled = !rule.enabled;
    rule.updated_at = model::now_secs();
    let enabled = rule.enabled;
    if let Err(error) = model::save_book(ctx, &book) {
        return format!("保存失败：{error}");
    }
    format!("规则 #{} 已{}。", id, if enabled { "启用" } else { "停用" })
}

async fn restore_rule(ctx: &PluginContext, event: &EventEnvelope) -> String {
    let group = event.group_id.clone().unwrap_or_default();
    let _guard = book_lock().lock().await;
    let mut book = model::load_book(ctx);
    let pos = if group.is_empty() {
        book.trash.len().checked_sub(1)
    } else {
        book.trash
            .iter()
            .rposition(|t| t.group == group)
            .or_else(|| book.trash.len().checked_sub(1))
    };
    let Some(pos) = pos else {
        return "回收站是空的。".into();
    };
    let mut trashed = book.trash.remove(pos);
    let used = book.rules.iter().any(|r| r.id == trashed.rule.id) || trashed.rule.id == 0;
    if used {
        let next = book
            .rules
            .iter()
            .map(|r| r.id)
            .max()
            .unwrap_or(0)
            .max(book.next_id)
            + 1;
        trashed.rule.id = next;
        book.next_id = next;
    }
    let id = trashed.rule.id;
    trashed.rule.enabled = true;
    trashed.rule.updated_at = model::now_secs();
    book.rules.push(trashed.rule);
    if let Err(error) = model::save_book(ctx, &book) {
        return format!("保存失败：{error}");
    }
    format!("已恢复规则 #{}。", id)
}

pub async fn run_manage(
    ctx: &PluginContext,
    event: &EventEnvelope,
    cfg: &Config,
    raw: &str,
) -> String {
    let args = raw.trim();
    if args.is_empty() || args == "列表" || args == "查看" {
        let group = event.group_id.as_deref().filter(|g| !g.is_empty());
        return list_text(ctx, group, false).await;
    }
    if args == "帮助" || args == "?" {
        return USAGE.to_string();
    }
    if !is_manager(ctx, event, cfg).await {
        return "只有群主、群管理员或机器人管理员可以维护自动回复规则。".into();
    }
    if let Some(rest) = args.strip_prefix("加") {
        return add_rule(ctx, event, rest).await;
    }
    if let Some(rest) = args.strip_prefix("删") {
        return delete_rule(ctx, event, rest).await;
    }
    if let Some(rest) = args.strip_prefix("开关") {
        return toggle_rule(ctx, rest).await;
    }
    if args == "恢复" {
        return restore_rule(ctx, event).await;
    }
    if let Some(rest) = args.strip_prefix("试") {
        let group = event.group_id.as_deref().filter(|g| !g.is_empty());
        let value = trial(ctx, cfg, rest, group, false).await;
        let mut out = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(blocks) = value.get("blocks").and_then(Value::as_array) {
            for b in blocks {
                if let Some(b) = b.as_str() {
                    out.push('\n');
                    out.push_str(b);
                }
            }
        }
        return out;
    }
    USAGE.to_string()
}
