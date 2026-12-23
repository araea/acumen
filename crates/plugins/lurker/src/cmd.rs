use chrono::Datelike;
use crate::core::{self, AutoCfg, Config, Entry, EffectiveRule, HistoryItem, Plan, Scan, Target};
use acumen_sdk::{EventEnvelope, PluginContext};
use serde_json::{json, Value};
use std::time::Duration;

const CONFIRM_WINDOW: i64 = 120;

pub async fn is_manager(ctx: &PluginContext, event: &EventEnvelope, cfg: &Config) -> bool {
    if cfg.admins.iter().any(|u| u == &event.user_id) { return true; }
    if cfg.managers == "admin" { return false; }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else { return false; };
    let Ok(value) = ctx.member_get(group, &event.user_id).await else { return false; };
    let member = value.get("member").cloned().unwrap_or(value);
    if let Some(roles) = member.get("roles").and_then(Value::as_array) {
        for role in roles {
            for key in ["id", "name", "role"] {
                let name = role.get(key).and_then(Value::as_str).unwrap_or("");
                if name.eq_ignore_ascii_case("OWNER") || name.eq_ignore_ascii_case("ADMIN") { return true; }
            }
            if let Some(name) = role.as_str() {
                if name.eq_ignore_ascii_case("OWNER") || name.eq_ignore_ascii_case("ADMIN") { return true; }
            }
        }
    }
    false
}

pub async fn is_admin(ctx: &PluginContext, event: &EventEnvelope, cfg: &Config) -> bool {
    if cfg.admins.iter().any(|u| u == &event.user_id) { return true; }
    if cfg.managers == "admin" { return false; }
    is_manager(ctx, event, cfg).await
}

fn expand_numbers(token: &str, max: u32) -> Vec<u32> {
    let token = token.trim();
    if token.is_empty() { return Vec::new(); }
    if let Some((a, b)) = token.split_once('-').or_else(|| token.split_once('~')) {
        let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) else { return Vec::new(); };
        if a == 0 || b < a || b > max { return Vec::new(); }
        return (a..=b).collect();
    }
    token.parse::<u32>().ok().filter(|n| *n > 0 && *n <= max).into_iter().collect()
}

pub fn parse_selection(arg: &str, scan: &Scan) -> Result<(Vec<Target>, u32), String> {
    let max = scan.entries.len() as u32;
    if max == 0 { return Ok((Vec::new(), 0)); }
    let arg = arg.trim();
    let (all, rest) = if let Some(rest) = arg.strip_prefix("全部") { (true, rest.trim()) } else { (false, arg) };
    let mut exclude: Vec<u32> = Vec::new();
    let mut picks: Vec<u32> = Vec::new();
    let body = if all {
        if let Some(rest) = rest.strip_prefix("除").or_else(|| rest.strip_prefix("除了")) {
            for token in rest.split(|c: char| c == ',' || c == '，' || c == ' ') {
                exclude.extend(expand_numbers(token, max));
            }
        }
        (1..=max).collect()
    } else {
        for token in rest.split(|c: char| c == ',' || c == '，' || c == ' ') {
            for n in expand_numbers(token, max) {
                if !picks.contains(&n) { picks.push(n); }
            }
        }
        picks
    };
    let mut targets = Vec::new();
    for entry in &scan.entries {
        if exclude.contains(&entry.no) { continue; }
        let selected = if all { true } else { body.contains(&entry.no) };
        if selected {
            targets.push(Target { no: entry.no, id: entry.id.clone(), name: entry.name.clone() });
        }
    }
    if targets.is_empty() { return Err("没有选中有效的序号。先用「潜水」查名单。".into()); }
    Ok((targets.clone(), targets.len() as u32))
}

fn random_from(texts: &[String], fallback: &str) -> String {
    if texts.is_empty() { return fallback.to_string(); }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as usize).unwrap_or(0);
    texts[nanos % texts.len()].clone()
}

fn deadline_text(days: i64) -> String {
    let ts = core::now_secs() + days;
    chrono::DateTime::from_timestamp(ts, 0).map(|d| d.format("%m-%d %H:%M").to_string()).unwrap_or_else(|| format!("{} 天后", days))
}

pub async fn warn_targets(ctx: &PluginContext, cfg: &Config, group: &str, targets: &[Target], force_private: bool) -> Result<String, String> {
    if targets.is_empty() { return Ok("名单里没有可提醒的人。".into()); }
    let mode = if force_private { "private".to_string() } else { cfg.warn.mode.clone() };
    let deadline = deadline_text(cfg.warn.grace_days as i64 * 86400);
    let now = core::now_secs();
    let mut warned_ids: Vec<String> = Vec::new();
    let mut failed = 0usize;
    let mention = mode.starts_with("mention");
    let digest = mode.starts_with("digest");
    let private = mode == "private" || mode.ends_with("_private");
    if mention {
        let batch = cfg.warn.batch.max(1) as usize;
        for (bi, chunk) in targets.chunks(batch).enumerate() {
            let mut xml = String::new();
            for t in chunk { xml.push_str(&format!("<at id=\"{}\"/>", t.id)); }
            let template = random_from(&cfg.warn.text, "{days} 天没说话");
            let body = template.replace("{at}", "").replace("{days}", &cfg.days.to_string()).replace("{deadline}", &deadline).replace("{group}", group);
            xml.push_str(&body);
            let op_id = format!("lurker:warn:{}:{}:{}:{}", group, now, now % 100000, bi);
            match ctx.send_content_to(group, Some(group), None, &xml, None, &op_id).await {
                Ok(_) => { warned_ids.extend(chunk.iter().map(|t| t.id.clone())); }
                Err(error) => { ctx.log("warn", &format!("warn batch failed: {error}")); failed += chunk.len(); }
            }
            if bi + 1 < targets.len().div_ceil(batch) && cfg.warn.pause_seconds > 0 {
                tokio::time::sleep(Duration::from_secs(cfg.warn.pause_seconds as u64)).await;
            }
        }
    }
    if digest {
        let names: Vec<String> = targets.iter().map(|t| t.name.clone()).collect();
        let template = random_from(&cfg.warn.digest_text, "{names}\n{days} 天没说话");
        let text = template.replace("{names}", &names.join("、")).replace("{days}", &cfg.days.to_string()).replace("{deadline}", &deadline).replace("{group}", group);
        let op_id = format!("lurker:warn:{}:{}:digest", group, now);
        match ctx.send_to_target(group, Some(group), None, &text, None, &op_id).await {
            Ok(_) => { warned_ids.extend(targets.iter().map(|t| t.id.clone())); }
            Err(error) => { ctx.log("warn", &format!("digest warn failed: {error}")); failed += targets.len(); }
        }
    }
    if private {
        for (idx, target) in targets.iter().enumerate() {
            let template = random_from(&cfg.warn.private_text, "{name}：{days} 天没说话");
            let text = template.replace("{name}", &target.name).replace("{days}", &cfg.days.to_string()).replace("{deadline}", &deadline).replace("{group}", group);
            let op_id = format!("lurker:warn:{}:{}:u:{}:{}", group, now, target.id, idx);
            match ctx.send_to_target(&target.id, None, Some(&target.id), &text, None, &op_id).await {
                Ok(_) => { warned_ids.push(target.id.clone()); }
                Err(error) => { ctx.log("warn", &format!("private warn {} failed: {error}", target.id)); failed += 1; }
            }
            if idx + 1 < targets.len() && cfg.warn.pause_seconds > 0 {
                tokio::time::sleep(Duration::from_secs(cfg.warn.pause_seconds as u64)).await;
            }
        }
    }
    if !warned_ids.is_empty() {
        if let Some(mut scan) = core::load_scan(ctx, group).await {
            for entry in &mut scan.entries {
                if warned_ids.contains(&entry.id) { entry.warned = now; }
            }
            core::save_scan(ctx, &scan).await;
        }
    }
    Ok(format!("已提醒 {} 人（宽限期 {} 天，截止 {}）；失败 {} 条。", warned_ids.len(), cfg.warn.grace_days, deadline, failed))
}

pub async fn kick_targets(ctx: &PluginContext, cfg: &Config, group: &str, targets: &[Target], plan_at: i64) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut removed = Vec::new();
    let mut failed = Vec::new();
    for (idx, target) in targets.iter().enumerate() {
        if idx > 0 && cfg.pace.interval_seconds > 0 {
            tokio::time::sleep(Duration::from_secs(cfg.pace.interval_seconds as u64)).await;
        }
        let op_id = format!("lurker:{group}:{plan_at}:{}:{}", target.id, target.no);
        let params = json!({"action": "kick", "group_id": group, "user_id": target.id, "permanent": cfg.permanent, "op_id": op_id});
        match ctx.call_timeout("group_action", params, 20_000).await {
            Ok(_) => removed.push(target.name.clone()),
            Err(error) => {
                ctx.log("warn", &format!("kick {} failed: {error}", target.id));
                failed.push(format!("{}（{}）", target.name, target.id));
            }
        }
    }
    (removed, Vec::new(), failed)
}

pub async fn confirm_plan(ctx: &PluginContext, cfg: &Config, group: &str, operator: &str) -> Result<String, String> {
    let Some(plan) = core::load_plan(ctx, group, operator).await else {
        return Ok("没有待确认的移出计划。先发「潜水 踢 1-20」。".into());
    };
    let now = core::now_secs();
    if now - plan.created_at > CONFIRM_WINDOW {
        core::clear_plan(ctx, group, operator).await;
        return Ok("确认已超过 2 分钟，已作废；请重新查名单再计划。".into());
    }
    let mut active: Vec<String> = Vec::new();
    if let Ok(value) = ctx.activity_query(json!({"group_id": group, "since": plan.scan_at})).await {
        if let Some(items) = value.get("activity").and_then(Value::as_array) {
            for item in items {
                if item.get("count").and_then(Value::as_u64).unwrap_or(0) > 0 {
                    if let Some(id) = item.get("user_id").and_then(Value::as_str) { active.push(id.to_string()); }
                }
            }
        }
    }
    let mut targets: Vec<Target> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for target in &plan.targets {
        if active.iter().any(|id| id == &target.id) { skipped.push(format!("{}（刚冒泡）", target.name)); }
        else { targets.push(target.clone()); }
    }
    let max = cfg.pace.max_per_run.max(1) as usize;
    if targets.len() > max {
        skipped.extend(targets.iter().skip(max).map(|t| format!("{}（超过单次上限）", t.name)));
        targets.truncate(max);
    }
    let (removed, _silent, failed) = kick_targets(ctx, cfg, group, &targets, plan.created_at).await;
    for item in &failed { skipped.push(item.clone()); }
    core::clear_plan(ctx, group, operator).await;
    let mut names = removed.clone();
    names.extend(skipped.clone());
    core::push_history(ctx, group, HistoryItem { ts: now, action: "kick".into(), names: names.clone(), skipped: skipped.clone() }).await;
    let mut out = format!("已移出 {} 人", removed.len());
    if !removed.is_empty() { out.push_str(&format!("：{}", removed.join("、"))); }
    if !skipped.is_empty() { out.push_str(&format!("；跳过 {} 人：{}", skipped.len(), skipped.join("、"))); }
    out.push('。');
    Ok(out)
}

fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

async fn announce(ctx: &PluginContext, cfg: &Config, group: &str, removed: &[String], stamp: i64) {
    if !cfg.auto.announce || removed.is_empty() { return; }
    let template = cfg.auto.announce_text.first().cloned().unwrap_or_else(|| "已移出 {count} 人：{names}".into());
    let text = template.replace("{count}", &removed.len().to_string()).replace("{days}", &cfg.days.to_string()).replace("{names}", &removed.join("、"));
    let op_id = format!("lurker:announce:{group}:{stamp}");
    let _ = ctx.send_to_target(group, Some(group), None, &text, None, &op_id).await;
}

async fn process_auto_group(ctx: &PluginContext, cfg: &Config, group: &str) -> String {
    let scan = match core::scan_group(ctx, cfg, group).await {
        Ok(scan) => scan,
        Err(error) => return format!("群 {group} 扫描失败：{error}"),
    };
    if scan.entries.is_empty() { return format!("群 {group}：没有潜水成员，无需处理。"); }
    if scan.total > 0 && scan.entries.len() * 100 / scan.total > cfg.auto.max_ratio.max(1) as usize {
        core::push_history(ctx, group, HistoryItem { ts: core::now_secs(), action: "auto_skipped".into(), names: Vec::new(), skipped: vec![format!("比例 {}% 超过阈值 {}%", scan.entries.len() * 100 / scan.total, cfg.auto.max_ratio)] }).await;
        return format!("群 {group}：潜水 {} / {} 人超过比例阈值 {}%，未动手。", scan.entries.len(), scan.total, cfg.auto.max_ratio);
    }
    let now = core::now_secs();
    let grace = cfg.warn.grace_days as i64 * 86400;
    let mut out = String::new();
    let mut to_kick: Vec<Target> = Vec::new();
    if cfg.auto.warn {
        let mut fresh: Vec<Target> = Vec::new();
        for entry in &scan.entries {
            let target = Target { no: entry.no, id: entry.id.clone(), name: entry.name.clone() };
            if entry.warned > 0 && now - entry.warned >= grace { to_kick.push(target); }
            else if entry.warned == 0 { fresh.push(target); }
        }
        if !fresh.is_empty() {
            match warn_targets(ctx, cfg, group, &fresh, false).await {
                Ok(msg) => out.push_str(&msg),
                Err(error) => out.push_str(&format!("提醒失败：{error}")),
            }
        }
    } else {
        for entry in &scan.entries {
            to_kick.push(Target { no: entry.no, id: entry.id.clone(), name: entry.name.clone() });
        }
    }
    if !to_kick.is_empty() {
        let cap = cfg.auto.max_kicks.max(1) as usize;
        let total = to_kick.len();
        to_kick.truncate(cap);
        let (removed, _silent, failed) = kick_targets(ctx, cfg, group, &to_kick, now).await;
        announce(ctx, cfg, group, &removed, now).await;
        core::push_history(ctx, group, HistoryItem { ts: now, action: "auto_kick".into(), names: removed.clone(), skipped: failed.clone() }).await;
        if !out.is_empty() { out.push('；'); }
        out.push_str(&format!("自动移出 {} 人", removed.len()));
        if total > cap { out.push_str(&format!("（另有 {} 人超过单次上限）", total - cap)); }
        if !failed.is_empty() { out.push_str(&format!("，失败 {} 人", failed.len())); }
        out.push('。');
    }
    if out.is_empty() { out = format!("群 {group}：已提醒成员尚在宽限期，暂无动作。"); }
    out
}

pub async fn auto_run(ctx: &PluginContext, cfg: &Config, forced: bool, only_group: Option<&str>) -> Vec<String> {
    if !cfg.auto.enabled || cfg.auto.groups.is_empty() { return Vec::new(); }
    let now = beijing_now();
    let weekday = now.weekday().number_from_monday() as u32;
    let hhmm = now.format("%H:%M").to_string();
    let day = now.format("%Y-%m-%d").to_string();
    let scheduled = cfg.auto.weekdays.contains(&weekday) && hhmm == cfg.auto.time;
    if !forced && !scheduled { return Vec::new(); }
    let mut out = Vec::new();
    for group in &cfg.auto.groups {
        if let Some(only) = only_group { if only != group { continue; } }
        if !forced {
            let key = format!("auto_day:{group}");
            if let Ok(Some(Value::String(last))) = ctx.kv_get(&key).await {
                if last == day { continue; }
            }
            let _ = ctx.kv_set(&key, json!(day)).await;
        }
        let msg = process_auto_group(ctx, cfg, group).await;
        ctx.log("info", &format!("lurker auto {group}: {msg}"));
        out.push(format!("{group}：{msg}"));
    }
    out
}

pub fn usage(prefix: &str) -> String {
    let p = prefix;
    format!("潜水清理用法：\n· {p}潜水 / {p}潜水 名单：查本群谁在潜水；{p}潜水 60 临时按 60 天看\n· {p}潜水 踢 1-20：计划移出，回「{p}潜水 确认」才执行（2 分钟内）\n· {p}潜水 提醒 [1-20] [私聊]：提醒名单成员，宽限 {} 天\n· {p}潜水 豁免 <账号> / 取消豁免 <账号> / 豁免（看名单）\n· {p}潜水 天数 <N|默认>：本群口径覆盖\n· {p}潜水 进度 / 记录 / 取消 / 帮助", 3)
}

fn parse_ids(_ctx: &PluginContext, event: &EventEnvelope, rest: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            if seg.get("type").and_then(Value::as_str) == Some("at") {
                if let Some(id) = seg.pointer("/data/id").and_then(Value::as_str) {
                    if !id.is_empty() && !ids.contains(&id.to_string()) { ids.push(id.to_string()); }
                }
            }
        }
    }
    for token in rest.split(|c: char| c == ',' || c == '，' || c == ' ') {
        let t = token.trim().trim_start_matches('@');
        if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !ids.iter().any(|x| x == t) {
            ids.push(t.to_string());
        }
    }
    ids
}

pub async fn run(ctx: &PluginContext, event: &EventEnvelope, cfg: &Config, raw: &str, prefix: &str) -> String {
    let group = event.group_id.clone().unwrap_or_default();
    if group.is_empty() { return "潜水清理只能在群里用。".into(); }
    let arg = raw.trim();
    let (word, rest) = arg.split_once(char::is_whitespace).map_or((arg, ""), |(w, r)| (w, r.trim()));
    let staff = is_manager(ctx, event, cfg).await;
    let viewing = matches!(word, "" | "名单" | "列表" | "查" | "进度" | "状态" | "记录" | "历史" | "帮助" | "-h" | "help" | "用法")
        || word.parse::<u32>().is_ok()
        || (matches!(word, "豁免" | "白名单") && rest.is_empty());
    if !staff && !viewing {
        return "移出、提醒和改设置要群主或管理员来；名单、进度和记录谁都能看。".into();
    }
    match word {
        "" | "名单" | "列表" | "查" => match core::scan_group(ctx, cfg, &group).await {
            Ok(scan) => { let _ = ctx.kv_set("last_group", json!(group)).await; core::format_scan(&scan) }
            Err(error) => error,
        },
        "帮助" | "-h" | "help" | "用法" => usage(prefix),
        "确认" | "确定" => confirm_plan(ctx, cfg, &group, &event.user_id).await.unwrap_or_else(|e| e),
        "取消" => {
            if core::load_plan(ctx, &group, &event.user_id).await.is_some() {
                core::clear_plan(ctx, &group, &event.user_id).await;
                "好，不移出了。".into()
            } else { "没有待确认的移出计划。".into() }
        }
        "进度" | "状态" => match core::load_plan(ctx, &group, &event.user_id).await {
            Some(plan) => {
                let names: Vec<String> = plan.targets.iter().map(|t| format!("{}（{}）", t.name, t.id)).collect();
                format!("待确认：计划移出 {} 人：{}；{} 秒内有效。", plan.targets.len(), names.join("、"), (CONFIRM_WINDOW - (core::now_secs() - plan.created_at)).max(0))
            }
            None => "本群现在没有待确认的移出计划。".into(),
        },
        days if days.parse::<u32>().is_ok() => {
            let d = days.parse::<u32>().unwrap_or(0);
            if !(1..=3650).contains(&d) { return "天数写 1 到 3650 之间的数".into(); }
            let mut cfg2 = cfg.clone();
            cfg2.days = d;
            cfg2.groups.remove(&group);
            match core::scan_group(ctx, &cfg2, &group).await {
                Ok(scan) => core::format_scan(&scan),
                Err(error) => error,
            }
        }
        "踢" | "移出" | "清理" | "清" => {
            let Some(scan) = core::load_scan(ctx, &group).await else { return "还没有名单，先发「潜水」查一遍。".into(); };
            if core::now_secs() - scan.at > 86400 { return "上次名单已经超过 24 小时，先重新发「潜水」查一遍。".into(); }
            match parse_selection(rest, &scan) {
                Ok((targets, _count)) if targets.is_empty() => "名单里没有可移出的人。".into(),
                Ok((targets, count)) => {
                    let max = cfg.pace.max_per_run.max(1);
                    if count > max { return format!("一次最多移出 {} 人，请分批选序号。", max); }
                    let plan = Plan { group: group.clone(), operator: event.user_id.clone(), created_at: core::now_secs(), scan_at: scan.at, targets: targets.clone() };
                    core::save_plan(ctx, &plan).await;
                    let names: Vec<String> = targets.iter().map(|t| format!("{}. {}（{}）", t.no, t.name, t.id)).collect();
                    format!("将移出 {} 人：\n{}\n2 分钟内回「{prefix}潜水 确认」执行；有人刚冒泡会自动留下。", count, names.join("\n"))
                }
                Err(error) => error,
            }
        }
        "提醒" | "警告" | "通知" => {
            let Some(scan) = core::load_scan(ctx, &group).await else { return "还没有名单，先发「潜水」查一遍。".into(); };
            let force_private = rest.contains("私聊");
            let clean = rest.replace("私聊", "");
            let targets = if clean.trim().is_empty() {
                scan.entries.iter().map(|e| Target { no: e.no, id: e.id.clone(), name: e.name.clone() }).collect::<Vec<_>>()
            } else {
                match parse_selection(clean.trim(), &scan) {
                    Ok((targets, _)) => targets,
                    Err(error) => return error,
                }
            };
            warn_targets(ctx, cfg, &group, &targets, force_private).await.unwrap_or_else(|e| e)
        }
        "记录" | "历史" => {
            let items = core::load_history(ctx, &group).await;
            if items.is_empty() { return "还没有移出记录。".into(); }
            let mut out = String::from("最近记录：\n");
            for item in items.iter().rev().take(10) {
                let when = chrono::DateTime::from_timestamp(item.ts, 0).map(|d| d.format("%m-%d %H:%M").to_string()).unwrap_or_default();
                let names = if item.names.is_empty() { "无".to_string() } else { item.names.join("、") };
                out.push_str(&format!("{} {}：{}\n", when, item.action, names));
                if !item.skipped.is_empty() { out.push_str(&format!("  跳过：{}\n", item.skipped.join("、"))); }
            }
            out.trim_end().to_string()
        }
        "豁免" | "白名单" => {
            let ids = parse_ids(ctx, event, rest);
            if ids.is_empty() {
                let rule = core::rule_for(ctx, cfg, &group).await;
                if rule.exempt.is_empty() { "豁免名单是空的。".to_string() } else { format!("本群豁免账号：{}", rule.exempt.join("、")) }
            } else {
                let mut over = core::load_override(ctx, &group).await;
                let mut list = core::rule_for(ctx, cfg, &group).await.exempt;
                for id in &ids { if !list.contains(id) { list.push(id.clone()); } }
                over.exempt = Some(list);
                if let Err(error) = core::save_override(ctx, &group, &over).await { return format!("保存失败：{error}"); }
                format!("已加入豁免：{}", ids.join("、"))
            }
        }
        "取消豁免" | "移出豁免" => {
            let ids = parse_ids(ctx, event, rest);
            if ids.is_empty() { return format!("用法：{prefix}潜水 取消豁免 <账号>"); }
            let mut over = core::load_override(ctx, &group).await;
            let mut list = core::rule_for(ctx, cfg, &group).await.exempt;
            list.retain(|id| !ids.contains(id));
            over.exempt = Some(list);
            if let Err(error) = core::save_override(ctx, &group, &over).await { return format!("保存失败：{error}"); }
            format!("已取消豁免：{}", ids.join("、"))
        }
        "天数" | "规则" => {
            let mut over = core::load_override(ctx, &group).await;
            if rest == "默认" || rest.is_empty() {
                over.days = None;
                let _ = core::save_override(ctx, &group, &over).await;
                format!("本群已恢复默认天数：{} 天", cfg.days)
            } else {
                let Ok(days) = rest.parse::<u32>() else { return "天数写 1 到 3650 之间的数".into(); };
                if !(1..=3650).contains(&days) { return "天数写 1 到 3650 之间的数".into(); }
                over.days = Some(days);
                if let Err(error) = core::save_override(ctx, &group, &over).await { return format!("保存失败：{error}"); }
                format!("本群潜水天数已设为 {} 天", days)
            }
        }
        other => format!("不认识「{other}」\n{}", usage(prefix)),
    }
}
