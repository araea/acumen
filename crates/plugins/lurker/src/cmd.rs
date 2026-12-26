use crate::core::{self, Config, DAY, HistoryItem, Scan, Target};
use acumen_sdk::{EventEnvelope, PluginContext, Target as SdkTarget};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

pub const CONFIRM_WINDOW: i64 = 120;
const LATE: i64 = 7 * 86400;
const WARN_EXPIRE: i64 = 30 * 86400;

#[derive(Clone, Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Plan {
    pub group: String,
    pub operator: String,
    pub created_at: i64,
    pub scan_at: i64,
    pub targets: Vec<Target>,
}

#[derive(Clone, Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct KickRun {
    pub group: String,
    pub operator: String,
    pub created_at: i64,
    pub plan_at: i64,
    pub targets: Vec<Target>,
    pub index: usize,
    pub removed: Vec<String>,
    pub skipped: Vec<String>,
    pub paused: bool,
    pub cancelled: bool,
    pub finished: bool,
    /// 后台 job 是否在本进程/本次运行中存活；插件进程重启后由 recover_interrupted 归零。
    pub running: bool,
    /// 是否处于“上次被打断、等待用户 继续/停”的状态。
    pub interrupted: bool,
}

pub async fn load_plan(ctx: &PluginContext, group: &str, operator: &str) -> Option<Plan> {
    match ctx.kv_get(&format!("plan:{group}:{operator}")).await {
        Ok(Some(v)) => serde_json::from_value(v).ok(),
        _ => None,
    }
}
pub async fn save_plan(ctx: &PluginContext, plan: &Plan) {
    let _ = ctx
        .kv_set(
            &format!("plan:{}:{}", plan.group, plan.operator),
            json!(plan),
        )
        .await;
}
pub async fn clear_plan(ctx: &PluginContext, group: &str, operator: &str) {
    let _ = ctx.kv_del(&format!("plan:{group}:{operator}")).await;
}

pub async fn load_history(ctx: &PluginContext, group: &str) -> Vec<HistoryItem> {
    match ctx.kv_get(&format!("history:{group}")).await {
        Ok(Some(Value::Array(items))) => {
            serde_json::from_value(Value::Array(items)).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}
pub async fn push_history(ctx: &PluginContext, group: &str, item: HistoryItem) {
    let mut items = load_history(ctx, group).await;
    items.push(item);
    let overflow = items.len().saturating_sub(30);
    if overflow > 0 {
        items.drain(..overflow);
    }
    let _ = ctx.kv_set(&format!("history:{group}"), json!(items)).await;
}

pub async fn load_kick_run(ctx: &PluginContext) -> Option<KickRun> {
    match ctx.kv_get("kick_run").await {
        Ok(Some(v)) => serde_json::from_value(v).ok(),
        _ => None,
    }
}
async fn save_kick_run(ctx: &PluginContext, run: &KickRun) {
    let _ = ctx
        .kv_set("kick_run", serde_json::to_value(run).unwrap_or(json!({})))
        .await;
}

fn prefix_of(ctx: &PluginContext) -> String {
    ctx.instance_info()
        .get("prefixes")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| "!".into())
}

/// 插件进程启动时调用：上一次后台移出 job 已随旧进程消失；标为中断，等待用户「继续」或「停」。
/// 持久化的 index/removed/skipped 保留，继续时从断点接着移出。
pub async fn recover_interrupted(ctx: &PluginContext) {
    let Some(mut run) = load_kick_run(ctx).await else {
        return;
    };
    if run.finished {
        return;
    }
    if run.running || !run.interrupted || run.paused {
        run.running = false;
        run.interrupted = true;
        save_kick_run(ctx, &run).await;
    }
}

/// 启动（或从重启断点续跑）后台 kick_run job。
pub async fn resume_kick_job(ctx: &PluginContext, run: &mut KickRun) -> Result<(), String> {
    let left = run.targets.len().saturating_sub(run.index);
    if left == 0 {
        run.finished = true;
        run.running = false;
        run.interrupted = false;
        save_kick_run(ctx, run).await;
        return Ok(());
    }
    let (login_id, platform) = core::active_account(ctx, &run.group, None, None)
        .await
        .ok_or_else(|| "还没连上账号".to_string())?;
    run.running = true;
    run.interrupted = false;
    run.paused = false;
    save_kick_run(ctx, run).await;
    let opts = json!({
        "max_attempts": 1,
        "deadline_ms": 3_600_000u64,
        "priority": 5,
        "op_key": format!("lurker-kick:{}:{}:resume:{}", run.group, run.plan_at, run.index),
    });
    let payload = json!({"group": run.group, "login_id": login_id, "platform": platform});
    match ctx.submit_job("kick_run", payload, opts).await {
        Ok(_) => Ok(()),
        Err(error) => {
            run.running = false;
            run.interrupted = true;
            save_kick_run(ctx, run).await;
            Err(error.to_string())
        }
    }
}

/// 定时 tick 调用：若上次移出被重启打断，在群里提示一次（连接恢复后）。
pub async fn notify_interrupted(ctx: &PluginContext, cfg: &Config) {
    if !cfg.enabled {
        return;
    }
    let Some(mut run) = load_kick_run(ctx).await else {
        return;
    };
    if run.finished || run.running || !run.interrupted {
        return;
    }
    let left = run.targets.len().saturating_sub(run.index);
    if left == 0 {
        run.finished = true;
        run.interrupted = false;
        save_kick_run(ctx, &run).await;
        return;
    }
    let Some((login_id, platform)) = core::active_account(ctx, &run.group, None, None).await else {
        return;
    };
    let prefix = prefix_of(ctx);
    let text = format!(
        "上次的潜水清理被打断了（机器人重启），还剩 {left} 人没处理。发「{prefix}潜水 继续」接着移出，或「{prefix}潜水 停」作罢。"
    );
    if send_group_text(
        ctx,
        &login_id,
        &platform,
        &run.group,
        &text,
        None,
        &format!("lurker-kick-interrupted:{}", run.plan_at),
    )
    .await
    .is_ok()
    {
        run.interrupted = false;
        save_kick_run(ctx, &run).await;
    }
}

// ==================== 权限 ====================

fn payload_roles_staff(payload: &Value) -> Option<bool> {
    for ptr in ["/member/roles", "/roles"] {
        if let Some(arr) = payload.pointer(ptr).and_then(Value::as_array) {
            let mut any = false;
            for role in arr {
                let text = role
                    .get("id")
                    .and_then(Value::as_str)
                    .or_else(|| role.get("name").and_then(Value::as_str))
                    .or_else(|| role.as_str())
                    .unwrap_or("");
                if !text.is_empty() {
                    any = true;
                }
                let l = text.to_ascii_lowercase();
                if l.contains("owner") || l.contains("admin") || text == "群主" || text == "管理员"
                {
                    return Some(true);
                }
            }
            if any {
                return Some(false);
            }
        }
    }
    None
}

fn roles_staff_from_value(v: &Value) -> Option<bool> {
    let arr = v
        .get("roles")
        .and_then(Value::as_array)
        .or_else(|| v.pointer("/member/roles").and_then(Value::as_array))?;
    let mut any = false;
    for role in arr {
        let text = role
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| role.get("name").and_then(Value::as_str))
            .or_else(|| role.as_str())
            .unwrap_or("");
        if !text.is_empty() {
            any = true;
        }
        let l = text.to_ascii_lowercase();
        if l.contains("owner") || l.contains("admin") || text == "群主" || text == "管理员" {
            return Some(true);
        }
    }
    if any { Some(false) } else { None }
}

pub async fn is_manager(ctx: &PluginContext, event: &EventEnvelope, cfg: &Config) -> bool {
    if cfg.admins.iter().any(|u| u == &event.user_id) {
        return true;
    }
    if let Some(staff) = payload_roles_staff(&event.payload) {
        return staff;
    }
    if cfg.managers == "admin" {
        return false;
    }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    if let Ok(v) = core::satori_call(
        ctx,
        &event.login_id,
        &event.platform,
        "guild.member.get",
        json!({"guild_id": group, "user_id": event.user_id}),
        4000,
    )
    .await
    {
        return roles_staff_from_value(&v).unwrap_or(false);
    }
    false
}

fn is_admin_only(cfg: &Config, user: &str) -> bool {
    cfg.admins.iter().any(|u| u == user)
}

// ==================== 警告记录 ====================

#[derive(Clone, Serialize, Deserialize, Default, Debug)]
#[serde(default)]
struct WarnBook {
    groups: BTreeMap<String, BTreeMap<String, i64>>,
    pending: BTreeMap<String, BTreeMap<String, i64>>,
}

async fn load_warn_book(ctx: &PluginContext) -> WarnBook {
    match ctx.kv_get("warnings").await {
        Ok(Some(v)) => serde_json::from_value(v).unwrap_or_default(),
        _ => WarnBook::default(),
    }
}
async fn save_warn_book(ctx: &PluginContext, book: &WarnBook) {
    let _ = ctx.kv_set("warnings", json!(book)).await;
    // 兼容旧的 warn_pending 键
    let pending: serde_json::Map<String, Value> = book
        .pending
        .iter()
        .map(|(g, people)| (g.clone(), json!(people)))
        .collect();
    let _ = ctx.kv_set("warn_pending", Value::Object(pending)).await;
}

fn warned_recent(book: &WarnBook, group: &str, now: i64) -> HashMap<String, i64> {
    book.groups
        .get(group)
        .map(|m| {
            m.iter()
                .filter(|(_, at)| now - **at < WARN_EXPIRE)
                .map(|(id, at)| (id.clone(), *at))
                .collect()
        })
        .unwrap_or_default()
}

fn names_line(people: &[(String, String)]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for (id, name) in people {
        let n = if name.trim().is_empty() {
            id.as_str()
        } else {
            name.as_str()
        };
        if !names.contains(&n) {
            names.push(n);
        }
    }
    let mut text = names
        .iter()
        .take(30)
        .copied()
        .collect::<Vec<_>>()
        .join("、");
    if names.len() > 30 {
        text.push_str(&format!(" 等 {} 人", people.len()));
    }
    text
}

fn pick_variant(variants: &[String]) -> Option<String> {
    let usable: Vec<&String> = variants.iter().filter(|t| !t.trim().is_empty()).collect();
    if usable.is_empty() {
        None
    } else {
        Some(usable[core::rand_index(usable.len())].clone())
    }
}

fn render_warn_text(
    template: &str,
    at_users: &[String],
    names: &str,
    values: &[(String, String)],
) -> String {
    let mut out = String::new();
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '{' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let Some(rel) = chars[i + 1..].iter().position(|c| *c == '}') else {
            out.push(chars[i]);
            i += 1;
            continue;
        };
        let key: String = chars[i + 1..i + 1 + rel].iter().collect();
        i = i + 1 + rel + 1;
        match key.as_str() {
            "at" => {
                for u in at_users {
                    if !u.is_empty() {
                        out.push_str(&format!("<at id=\"{}\"/>", u.replace('"', "&quot;")));
                    }
                }
            }
            "names" => out.push_str(
                &names
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;"),
            ),
            _ => {
                if let Some((_, v)) = values.iter().find(|(k, _)| k == &key) {
                    out.push_str(v);
                } else {
                    out.push_str(&format!("{{{key}}}"));
                }
            }
        }
    }
    out
}

fn style_mode(mode: &str) -> (&'static str, bool) {
    match mode {
        "digest" => ("digest", false),
        "private" => ("none", true),
        "mention_private" => ("mention", true),
        "digest_private" => ("digest", true),
        _ => ("mention", false),
    }
}

pub fn parse_mode(rest: &str) -> (Option<String>, String) {
    let mut words: Vec<&str> = rest.split_whitespace().collect();
    let mut group: Option<&str> = None;
    let mut private = false;
    while let Some(last) = words.last().copied() {
        match last {
            "群里" | "群内" | "at" | "@" => group = Some("mention"),
            "一条" | "安静" | "不@" | "digest" => group = Some("digest"),
            "私聊" | "private" => private = true,
            "都要" | "两者" | "both" => {
                group = Some("mention");
                private = true;
            }
            _ => break,
        }
        words.pop();
    }
    let mode = match (group, private) {
        (Some("digest"), true) => Some("digest_private"),
        (Some("digest"), false) => Some("digest"),
        (Some(_), true) => Some("mention_private"),
        (Some(g), false) => Some(g),
        (None, true) => Some("private"),
        (None, false) => None,
    };
    (mode.map(str::to_string), words.join(" "))
}

fn deadline_text(days: i64) -> String {
    core::date_text(core::now_secs() + days * DAY)
}

async fn send_group_content(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    content: &str,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<Value, acumen_proto::ProtoError> {
    let target = SdkTarget::group(platform, group)
        .map_err(|e| acumen_proto::ProtoError::new("bad_params", e))?
        .with_login(login_id);
    let mut params = target.params();
    let obj = params;
    // params is Map<String, Value>
    let mut map = obj;
    map.insert("text".into(), json!(""));
    map.insert("content".into(), json!(content));
    map.insert("op_id".into(), json!(op_id));
    if let Some(r) = reply_to {
        map.insert("reply_to".into(), json!(r));
    }
    ctx.call_timeout("send_message", Value::Object(map), 25_000)
        .await
}

async fn send_group_text(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    text: &str,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<Value, acumen_proto::ProtoError> {
    let target = SdkTarget::group(platform, group)
        .map_err(|e| acumen_proto::ProtoError::new("bad_params", e))?
        .with_login(login_id);
    let mut map = target.params();
    map.insert("text".into(), json!(text));
    map.insert("op_id".into(), json!(op_id));
    if let Some(r) = reply_to {
        map.insert("reply_to".into(), json!(r));
    }
    ctx.call_timeout("send_message", Value::Object(map), 25_000)
        .await
}

async fn send_private_text(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    user_id: &str,
    text: &str,
    op_id: &str,
) -> Result<Value, acumen_proto::ProtoError> {
    let target = SdkTarget::private(platform, user_id)
        .map_err(|e| acumen_proto::ProtoError::new("bad_params", e))?
        .with_login(login_id);
    let mut map = target.params();
    map.insert("text".into(), json!(text));
    map.insert("op_id".into(), json!(op_id));
    ctx.call_timeout("send_message", Value::Object(map), 25_000)
        .await
}

async fn tell_keepers(
    ctx: &PluginContext,
    cfg: &Config,
    login_id: &str,
    platform: &str,
    text: &str,
) {
    let self_id = login_id
        .split_once(':')
        .map(|(_, id)| id.to_string())
        .unwrap_or_default();
    for admin in cfg.admins.iter().filter(|id| **id != self_id) {
        let _ = send_private_text(
            ctx,
            login_id,
            platform,
            admin,
            text,
            &format!("lurker-keeper:{}:{}", admin, core::now_secs()),
        )
        .await;
    }
}

async fn send_warn(
    ctx: &PluginContext,
    cfg: &Config,
    login_id: &str,
    platform: &str,
    group: &str,
    people: &[(String, String)],
    group_name: &str,
    rule: &core::EffectiveRule,
    force_mode: Option<&str>,
) -> Result<String, String> {
    if people.is_empty() {
        return Ok("名单里没有可提醒的人。".into());
    }
    let mode = force_mode.unwrap_or(&cfg.warn.mode);
    let (where_group, private) = style_mode(mode);
    let now = core::now_secs();
    let grace = cfg.warn.grace_days as i64;
    let deadline = deadline_text(grace);
    let values = vec![
        ("days".to_string(), rule.days.to_string()),
        ("deadline".to_string(), deadline.clone()),
        ("grace".to_string(), grace.to_string()),
        ("count".to_string(), people.len().to_string()),
        (
            "group".to_string(),
            if group_name.is_empty() {
                group.to_string()
            } else {
                group_name.to_string()
            },
        ),
    ];
    let names = names_line(people);
    let mut reached: Vec<String> = Vec::new();
    let mut group_messages = 0usize;
    let mut failed = 0usize;
    if where_group == "mention" {
        let Some(tpl) = pick_variant(&cfg.warn.text) else {
            return Err("提醒的话（warn.text）是空的，在控制台写一句再来".into());
        };
        let batch = cfg.warn.batch.clamp(1, 50) as usize;
        let chunks = people.len().div_ceil(batch);
        for (i, chunk) in people.chunks(batch).enumerate() {
            let at_ids: Vec<String> = chunk.iter().map(|(id, _)| id.clone()).collect();
            let xml = render_warn_text(&tpl, &at_ids, &names, &values);
            let op = format!("lurker-warn:{group}:{now}:{i}");
            match send_group_content(ctx, login_id, platform, group, &xml, None, &op).await {
                Ok(_) => {
                    group_messages += 1;
                    reached.extend(at_ids);
                }
                Err(e) => {
                    failed += chunk.len();
                    ctx.log("warn", &format!("warn batch failed: {e}"));
                }
            }
            if i + 1 < chunks && cfg.warn.pause_seconds > 0 {
                tokio::time::sleep(Duration::from_secs(cfg.warn.pause_seconds as u64)).await;
            }
        }
    } else if where_group == "digest" {
        let Some(tpl) = pick_variant(&cfg.warn.digest_text) else {
            return Err("群里那条提醒（warn.digest_text）是空的".into());
        };
        let xml = render_warn_text(&tpl, &[], &names, &values);
        let op = format!("lurker-warn:{group}:{now}:digest");
        match send_group_content(ctx, login_id, platform, group, &xml, None, &op).await {
            Ok(_) => {
                group_messages += 1;
                reached.extend(people.iter().map(|(id, _)| id.clone()));
            }
            Err(e) => {
                failed += people.len();
                ctx.log("warn", &format!("digest warn failed: {e}"));
            }
        }
    }
    let mut private_ok = 0usize;
    if private {
        let Some(tpl) = pick_variant(&cfg.warn.private_text) else {
            return Err("私聊说的话（warn.private_text）是空的".into());
        };
        for (idx, (id, name)) in people.iter().enumerate() {
            let mut vals = values.clone();
            vals.push(("name".to_string(), name.clone()));
            vals.push(("name".to_string(), name.clone()));
            let text = render_warn_text(&tpl, &[], &names, &vals);
            let op = format!("lurker-warn-private:{group}:{now}:{id}:{idx}");
            match send_private_text(ctx, login_id, platform, id, &text, &op).await {
                Ok(_) => {
                    private_ok += 1;
                    reached.push(id.clone());
                }
                Err(e) => {
                    failed += 1;
                    ctx.log("warn", &format!("private warn {id} failed: {e}"));
                }
            }
            if idx + 1 < people.len() && cfg.warn.pause_seconds > 0 {
                tokio::time::sleep(Duration::from_secs(cfg.warn.pause_seconds as u64)).await;
            }
        }
    }
    let mut ids = reached.clone();
    ids.sort();
    ids.dedup();
    let mut book = load_warn_book(ctx).await;
    if !ids.is_empty() {
        let entry = book.groups.entry(group.to_string()).or_default();
        entry.retain(|_, at| now - *at < WARN_EXPIRE);
        for id in &ids {
            entry.insert(id.clone(), now);
        }
        let pending = book.pending.entry(group.to_string()).or_default();
        pending.retain(|_, at| *at > now - WARN_EXPIRE);
        if cfg.warn.escalate {
            for id in &ids {
                pending.entry(id.clone()).or_insert(now + grace * DAY);
            }
        } else {
            pending.clear();
        }
        save_warn_book(ctx, &book).await;
        if let Some(mut scan) = core::load_scan(ctx, group).await {
            let mut changed = false;
            for e in &mut scan.entries {
                if ids.contains(&e.id) {
                    e.warned = now;
                    changed = true;
                }
            }
            if changed {
                core::save_scan(ctx, &scan).await;
            }
        }
    }
    let mut msg = format!(
        "已提醒 {} 人（宽限期 {} 天，截止 {}）；失败 {} 条。",
        ids.len(),
        cfg.warn.grace_days,
        deadline,
        failed
    );
    if cfg.warn.escalate {
        msg.push_str("宽限期满仍未冒泡的将自动移出（到期超 7 天未执行的作废）。");
    }
    let _ = (group_messages, private_ok);
    Ok(msg)
}

pub async fn warn_targets(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    group: &str,
    targets: &[Target],
    force_private: bool,
) -> Result<String, String> {
    let account = core::active_account(ctx, group, Some(&event.login_id), Some(&event.platform))
        .await
        .ok_or_else(|| "还没连上账号".to_string())?;
    let (login_id, platform) = account;
    let rule = core::rule_for(ctx, cfg, group).await;
    let scan = core::load_scan(ctx, group).await;
    let gname = scan
        .as_ref()
        .map(|s| s.group_name.clone())
        .unwrap_or_else(|| group.to_string());
    let people: Vec<(String, String)> = targets
        .iter()
        .map(|t| (t.id.clone(), t.name.clone()))
        .collect();
    send_warn(
        ctx,
        cfg,
        &login_id,
        &platform,
        group,
        &people,
        &gname,
        &rule,
        if force_private { Some("private") } else { None },
    )
    .await
}

pub async fn warn_status(ctx: &PluginContext, group: &str) -> String {
    let book = load_warn_book(ctx).await;
    let now = core::now_secs();
    let warned = warned_recent(&book, group, now);
    if warned.is_empty() {
        return "本群最近一个月没有提醒过谁。发「潜水 提醒」可以把名单上的人一次性提醒一遍。"
            .into();
    }
    let pending = book.pending.get(group).cloned().unwrap_or_default();
    let scan = core::load_scan(ctx, group).await;
    let (mut here, mut returned) = (0, 0);
    if let Some(scan) = &scan {
        let listed: Vec<&str> = scan
            .entries
            .iter()
            .chain(scan.unsure.iter())
            .map(|e| e.id.as_str())
            .collect();
        for id in warned.keys() {
            if listed.contains(&id.as_str()) {
                here += 1;
            } else {
                returned += 1;
            }
        }
    }
    let mut text = if scan.is_some() {
        format!(
            "提醒过 {} 人（最近一个月）：{returned} 人已经冒泡或不在名单上，{here} 人还没说话。",
            warned.len()
        )
    } else {
        format!("提醒过 {} 人（最近一个月）。", warned.len())
    };
    let overdue = pending.values().filter(|at| **at <= now).count();
    let due = pending.values().copied().filter(|at| *at > now).min();
    if overdue > 0 {
        text.push_str(&format!(
            "有 {overdue} 人已经到期，等下一次检查（每分钟看一眼）。"
        ));
    } else if let Some(due) = due {
        text.push_str(&format!("下一批在 {} 到期移出。", core::date_text(due)));
    } else if here > 0 {
        text.push_str("没有排在后面的自动移出；到时候重新查一遍名单，再按序号移出。");
    }
    text
}

// ==================== 选人与移出 ====================

fn expand_numbers(token: &str, max: u32) -> Vec<u32> {
    let token = token.trim();
    if token.is_empty() {
        return Vec::new();
    }
    if let Some((a, b)) = token.split_once('-').or_else(|| token.split_once('~')) {
        let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) else {
            return Vec::new();
        };
        if a == 0 || b < a || b > max {
            return Vec::new();
        }
        return (a..=b).collect();
    }
    token
        .parse::<u32>()
        .ok()
        .filter(|n| *n > 0 && *n <= max)
        .into_iter()
        .collect()
}

pub fn parse_selection(arg: &str, scan: &Scan) -> Result<(Vec<Target>, u32), String> {
    let max = scan.entries.len() as u32;
    if max == 0 {
        return Err("名单里没有可移出的人。先发「潜水」查一遍。".into());
    }
    let arg = arg.trim();
    if arg.is_empty() {
        return Err(
            "要移出哪些人？按序号写，如「潜水 踢 1-20」，或「潜水 踢 全部 除 3 7」。".into(),
        );
    }
    let (all, rest) = if let Some(rest) = arg.strip_prefix("全部") {
        (true, rest.trim())
    } else {
        (false, arg)
    };
    let mut exclude: Vec<u32> = Vec::new();
    let picks: Vec<u32>;
    if all {
        if let Some(rest) = rest
            .strip_prefix("除")
            .or_else(|| rest.strip_prefix("除了"))
        {
            for token in rest.split(|c: char| c == ',' || c == '，' || c == ' ') {
                exclude.extend(expand_numbers(token, max));
            }
        }
        picks = (1..=max).collect();
    } else {
        let mut out = Vec::new();
        for token in rest.split(|c: char| c == ',' || c == '，' || c == ' ') {
            for n in expand_numbers(token, max) {
                if !out.contains(&n) {
                    out.push(n);
                }
            }
        }
        if out.is_empty() {
            return Err("没有选中有效的序号。先用「潜水」查名单。".into());
        }
        picks = out;
    }
    let targets: Vec<Target> = scan
        .entries
        .iter()
        .filter(|e| picks.contains(&e.no) && !exclude.contains(&e.no))
        .map(|e| Target {
            no: e.no,
            id: e.id.clone(),
            name: e.name.clone(),
            since: e.since,
            kind: e.kind.clone(),
        })
        .collect();
    if targets.is_empty() {
        return Err("没有选中有效的序号。先用「潜水」查名单。".into());
    }
    let count = targets.len() as u32;
    Ok((targets, count))
}

pub async fn list_with_image(
    ctx: &PluginContext,
    cfg: &Config,
    scan: &Scan,
    login_id: &str,
    platform: &str,
    prefix: &str,
) -> Vec<String> {
    if cfg.list.image && cfg.list.rows_per_image >= 10 && ctx.has_permission("screenshot") {
        match core::render_scan_images(ctx, cfg, scan, prefix, platform).await {
            Ok(files) => {
                let account_name = login_id
                    .split_once(':')
                    .map(|(_, id)| id.to_string())
                    .unwrap_or_default();
                let _ = account_name;
                for (i, rel) in files.iter().enumerate() {
                    let target = match SdkTarget::group(platform, &scan.group) {
                        Ok(t) => t.with_login(login_id),
                        Err(_) => continue,
                    };
                    let name = format!("lurk-list-{}-{}.jpg", scan.group, i);
                    let mut map = target.params();
                    map.insert("path".into(), json!(rel));
                    map.insert("name".into(), json!(name));
                    map.insert("mime".into(), json!("image/jpeg"));
                    map.insert("image".into(), json!(true));
                    map.insert(
                        "op_id".into(),
                        json!(format!("lurker-img:{}:{}:{}", scan.group, scan.at, i)),
                    );
                    if let Err(error) = ctx
                        .call_timeout("send_file", Value::Object(map), 40_000)
                        .await
                    {
                        ctx.log("warn", &format!("lurker image send failed: {error}"));
                    }
                    let _ = std::fs::remove_file(ctx.data_dir().join(rel));
                }
            }
            Err(error) => ctx.log("warn", &format!("lurker image render failed: {error}")),
        }
    }
    core::format_scan_pages(scan, cfg.list.rows_per_image)
}

async fn kick_one(
    ctx: &PluginContext,
    cfg: &Config,
    group: &str,
    target: &Target,
    login_id: &str,
    platform: &str,
    op_id: &str,
) -> Result<(), acumen_proto::ProtoError> {
    let args = json!({"guild_id": group, "user_id": target.id, "permanent": cfg.permanent});
    let _ = op_id;
    core::satori_call(ctx, login_id, platform, "guild.member.kick", args, 20_000)
        .await
        .map(|_| ())
}

pub async fn kick_targets(
    ctx: &PluginContext,
    cfg: &Config,
    group: &str,
    login_id: &str,
    platform: &str,
    targets: &[Target],
    plan_at: i64,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut removed = Vec::new();
    let mut skipped = Vec::new();
    let mut failed = Vec::new();
    for (idx, target) in targets.iter().enumerate() {
        if idx > 0 {
            let burst = cfg.pace.burst as usize;
            if burst > 0 && idx % burst == 0 && cfg.pace.rest_seconds > 0 {
                tokio::time::sleep(Duration::from_secs(cfg.pace.rest_seconds as u64)).await;
            } else if cfg.pace.interval_seconds > 0 {
                tokio::time::sleep(Duration::from_secs(cfg.pace.interval_seconds as u64)).await;
            }
        }
        // 执行前再看一眼他有没有说话
        if let Ok(v) = ctx.call("activity_query", json!({"group_id": group, "since": plan_at, "until": core::now_secs() + 1, "login_id": login_id, "self_id": login_id.split_once(':').map(|(_, id)| id).unwrap_or("")})).await {
            let spoke = v.get("activity").and_then(Value::as_array).map(|a| a.iter().any(|x| x.get("user_id").and_then(Value::as_str) == Some(target.id.as_str()) && x.get("count").and_then(Value::as_i64).unwrap_or(0) > 0)).unwrap_or(false);
            if spoke { skipped.push(format!("{}（刚冒泡）", target.name)); continue; }
        }
        let op = format!("lurker:{group}:{plan_at}:{}:{}", target.id, target.no);
        match kick_one(ctx, cfg, group, target, login_id, platform, &op).await {
            Ok(_) => {
                removed.push(target.name.clone());
                let _ = ctx
                    .service_call_with_timeout(
                        "welcome_records",
                        "forget",
                        json!({
                            "self_id": login_id.split_once(':').map(|(_, id)| id).unwrap_or(""),
                            "group": group, "user_id": target.id,
                        }),
                        1000,
                    )
                    .await;
            }
            Err(error) => {
                ctx.log("warn", &format!("kick {} failed: {error}", target.id));
                let line = format!("{}（{}）", target.name, target.id);
                failed.push(line.clone());
                skipped.push(line);
            }
        }
    }
    (removed, skipped, failed)
}

pub async fn confirm_plan(
    ctx: &PluginContext,
    cfg: &Config,
    group: &str,
    operator: &str,
    reply_to: Option<&str>,
) -> Result<String, String> {
    let Some(plan) = load_plan(ctx, group, operator).await else {
        return Ok("没有待确认的移出计划。先发「潜水 踢 1-20」。".into());
    };
    let now = core::now_secs();
    if now - plan.created_at > CONFIRM_WINDOW {
        clear_plan(ctx, group, operator).await;
        return Ok("确认已超过 2 分钟，已作废；请重新查名单再计划。".into());
    }
    clear_plan(ctx, group, operator).await;
    let mut active: Vec<String> = Vec::new();
    let acct_early = core::active_account(ctx, group, None, None).await;
    let q_login = acct_early
        .as_ref()
        .map(|(l, _)| l.clone())
        .unwrap_or_default();
    let q_self = q_login
        .split_once(':')
        .map(|(_, id)| id.to_string())
        .unwrap_or_default();
    if let Ok(v) = ctx.call("activity_query", json!({"group_id": group, "since": plan.scan_at, "until": now + 1, "login_id": q_login, "self_id": q_self})).await {
        if let Some(items) = v.get("activity").and_then(Value::as_array) {
            for item in items {
                if item.get("count").and_then(Value::as_u64).unwrap_or(0) > 0 {
                    if let Some(id) = item.get("user_id").and_then(Value::as_str) { active.push(id.to_string()); }
                }
            }
        }
    }
    let mut targets: Vec<Target> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for t in &plan.targets {
        if active.contains(&t.id) {
            skipped.push(format!("{}（刚冒泡）", t.name));
        } else {
            targets.push(t.clone());
        }
    }
    let max = cfg.pace.max_per_run.max(1) as usize;
    if targets.len() > max {
        skipped.extend(
            targets
                .iter()
                .skip(max)
                .map(|t| format!("{}（超过单次上限）", t.name)),
        );
        targets.truncate(max);
    }
    if targets.is_empty() {
        return Ok(format!(
            "没有可移出的人：{}",
            if skipped.is_empty() {
                "名单已空".into()
            } else {
                skipped.join("、")
            }
        ));
    }
    let account = core::active_account(ctx, group, None, None)
        .await
        .ok_or_else(|| "还没连上账号".to_string())?;
    let (login_id, platform) = account;
    let scan = core::load_scan(ctx, group).await;
    let group_name = scan
        .as_ref()
        .map(|s| s.group_name.clone())
        .unwrap_or_else(|| group.to_string());
    if targets.len() > 8 {
        let mut run = KickRun {
            group: group.to_string(),
            operator: operator.to_string(),
            created_at: now,
            plan_at: plan.created_at,
            targets: targets.clone(),
            index: 0,
            removed: Vec::new(),
            skipped: skipped.clone(),
            paused: false,
            cancelled: false,
            finished: false,
            running: true,
            interrupted: false,
        };
        save_kick_run(ctx, &run).await;
        let opts = json!({"max_attempts": 1, "deadline_ms": 3_600_000u64, "priority": 5, "op_key": format!("lurker-kick:{group}:{}", plan.created_at)});
        let login = login_id.clone();
        let plat = platform.clone();
        match ctx
            .submit_job(
                "kick_run",
                json!({"group": group, "login_id": login, "platform": plat}),
                opts,
            )
            .await
        {
            Ok(_) => {
                let _ = reply_to;
                return Ok(format!(
                    "已开始后台分批移出 {} 人（发「潜水 暂停」可暂停、「潜水 继续」继续、「潜水 取消」取消、「潜水 进度」查看）。{}",
                    targets.len(),
                    if skipped.is_empty() {
                        String::new()
                    } else {
                        format!("已跳过 {} 人：{}。", skipped.len(), skipped.join("、"))
                    }
                ));
            }
            Err(error) => {
                ctx.log(
                    "warn",
                    &format!("submit kick_run job failed: {error}; fallback sync"),
                );
                run.running = false;
                run.interrupted = false;
                run.finished = true;
                save_kick_run(ctx, &run).await;
            }
        }
    }
    let (removed, mut all_skipped, failed) = kick_targets(
        ctx,
        cfg,
        group,
        &login_id,
        &platform,
        &targets,
        plan.created_at,
    )
    .await;
    all_skipped.extend(failed);
    all_skipped.extend(skipped);
    let mut names = removed.clone();
    names.extend(all_skipped.clone());
    push_history(
        ctx,
        group,
        HistoryItem {
            ts: now,
            action: "kick".into(),
            names,
            skipped: all_skipped.clone(),
        },
    )
    .await;
    let mut out = format!("已移出 {} 人", removed.len());
    if !removed.is_empty() {
        out.push_str(&format!("：{}", removed.join("、")));
    }
    if !all_skipped.is_empty() {
        out.push_str(&format!(
            "；跳过 {} 人：{}",
            all_skipped.len(),
            all_skipped.join("、")
        ));
    }
    out.push('。');
    let _ = group_name;
    Ok(out)
}

pub async fn run_kick_job(
    ctx: &PluginContext,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, acumen_proto::ProtoError> {
    let cfg = core::load_config(ctx);
    let group = job
        .payload
        .get("group")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    loop {
        let Some(mut run) = load_kick_run(ctx).await else {
            return Ok(json!({"skipped": true, "reason": "no kick_run state"}));
        };
        if run.group != group {
            return Ok(json!({"skipped": true, "reason": "group mismatch"}));
        }
        if run.finished {
            if run.running || run.interrupted {
                run.running = false;
                run.interrupted = false;
                save_kick_run(ctx, &run).await;
            }
            return Ok(
                json!({"done": true, "removed": run.removed.len(), "skipped": run.skipped.len()}),
            );
        }
        let account = core::active_account(
            ctx,
            &run.group,
            job.payload.get("login_id").and_then(Value::as_str),
            job.payload.get("platform").and_then(Value::as_str),
        )
        .await
        .unwrap_or((job.login_id.clone(), job.platform.clone()));
        let (login_id, platform) = account;
        if run.cancelled {
            run.finished = true;
            run.running = false;
            run.interrupted = false;
            let remain = run.targets.len().saturating_sub(run.index);
            save_kick_run(ctx, &run).await;
            push_history(
                ctx,
                &run.group,
                HistoryItem {
                    ts: core::now_secs(),
                    action: "kick_cancelled".into(),
                    names: run.removed.clone(),
                    skipped: run.skipped.clone(),
                },
            )
            .await;
            let text = format!(
                "已取消后台移出：已移出 {} 人，剩余 {} 人未处理。",
                run.removed.len(),
                remain
            );
            let _ = send_group_text(
                ctx,
                &login_id,
                &platform,
                &run.group,
                &text,
                None,
                &format!("lurker-kick-cancel:{}", run.created_at),
            )
            .await;
            return Ok(
                json!({"cancelled": true, "removed": run.removed.len(), "remaining": remain}),
            );
        }
        if run.paused {
            tokio::time::sleep(Duration::from_millis(500)).await;
            continue;
        }
        if run.index >= run.targets.len() {
            run.finished = true;
            run.running = false;
            run.interrupted = false;
            save_kick_run(ctx, &run).await;
            push_history(
                ctx,
                &run.group,
                HistoryItem {
                    ts: core::now_secs(),
                    action: "kick".into(),
                    names: run
                        .removed
                        .iter()
                        .chain(run.skipped.iter())
                        .cloned()
                        .collect(),
                    skipped: run.skipped.clone(),
                },
            )
            .await;
            let mut out = format!("已移出 {} 人", run.removed.len());
            if !run.removed.is_empty() {
                out.push_str(&format!("：{}", run.removed.join("、")));
            }
            if !run.skipped.is_empty() {
                out.push_str(&format!(
                    "；跳过 {} 人：{}",
                    run.skipped.len(),
                    run.skipped.join("、")
                ));
            }
            out.push('。');
            let _ = send_group_text(
                ctx,
                &login_id,
                &platform,
                &run.group,
                &out,
                None,
                &format!("lurker-kick-done:{}", run.created_at),
            )
            .await;
            return Ok(
                json!({"done": true, "removed": run.removed.len(), "skipped": run.skipped.len()}),
            );
        }
        let target = run.targets[run.index].clone();
        let idx = run.index;
        if idx > 0 {
            let burst = cfg.pace.burst.max(1) as usize;
            let wait_secs = if cfg.pace.burst > 0 && idx % burst == 0 && cfg.pace.rest_seconds > 0 {
                cfg.pace.rest_seconds
            } else {
                cfg.pace.interval_seconds
            };
            let mut remaining_ms = wait_secs as u64 * 1000;
            while remaining_ms > 0 {
                tokio::time::sleep(Duration::from_millis(remaining_ms.min(500))).await;
                remaining_ms = remaining_ms.saturating_sub(500);
                if let Some(now) = load_kick_run(ctx).await {
                    if now.cancelled || now.paused {
                        break;
                    }
                }
            }
            if let Some(now) = load_kick_run(ctx).await {
                if now.cancelled || now.paused {
                    continue;
                }
            }
        }
        let op = format!(
            "lurker:{}:{}:{}:{}",
            run.group, run.plan_at, target.id, target.no
        );
        match kick_one(ctx, &cfg, &run.group, &target, &login_id, &platform, &op).await {
            Ok(_) => run.removed.push(target.name.clone()),
            Err(error) => {
                ctx.log("warn", &format!("kick {} failed: {error}", target.id));
                run.skipped
                    .push(format!("{}（{}）", target.name, target.id));
            }
        }
        run.index += 1;
        save_kick_run(ctx, &run).await;
    }
}

// ==================== 自动清理与到期升级 ====================

fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

pub async fn announce(
    ctx: &PluginContext,
    cfg: &Config,
    login_id: &str,
    platform: &str,
    group: &str,
    removed: &[String],
    stamp: i64,
) {
    if !cfg.auto.announce || removed.is_empty() {
        return;
    }
    let template = pick_variant(&cfg.auto.announce_text)
        .unwrap_or_else(|| "已移出 {count} 人：{names}".into());
    let mut names = removed
        .iter()
        .take(10)
        .cloned()
        .collect::<Vec<_>>()
        .join("、");
    if removed.len() > 10 {
        names.push_str(&format!(" 等 {} 人", removed.len()));
    }
    let text = template
        .replace("{count}", &removed.len().to_string())
        .replace("{days}", &cfg.days.to_string())
        .replace("{names}", &names)
        .replace("{group}", group)
        .replace("{grace}", &cfg.warn.grace_days.to_string())
        .replace("{deadline}", &deadline_text(cfg.warn.grace_days as i64));
    let op = format!("lurker:announce:{group}:{stamp}");
    let _ = send_group_text(ctx, login_id, platform, group, &text, None, &op).await;
}

async fn process_auto_group(ctx: &PluginContext, cfg: &Config, group: &str, wake: bool) -> String {
    let account = match core::active_account(ctx, group, None, None).await {
        Some(a) => a,
        None => return "还没连上账号".into(),
    };
    let (login_id, platform) = account;
    if let Some(run) = load_kick_run(ctx).await {
        if run.group == group && !run.finished {
            return "上一批还没做完，这次跳过".into();
        }
    }
    let scan = match core::scan_group(ctx, cfg, group, None, None, None).await {
        Ok(s) => s,
        Err(e) => return format!("没查成：{e}"),
    };
    if !scan.can_kick {
        tell_keepers(
            ctx,
            cfg,
            &login_id,
            &platform,
            &format!(
                "自动清理潜水：我在「{}」（{group}）不是管理员，这次跳过了。",
                scan.group_name
            ),
        )
        .await;
        return "机器人不是管理员，跳过".into();
    }
    if scan.entries.is_empty() {
        return "没有潜水的人".into();
    }
    let ratio = scan.entries.len() * 100 / scan.total.max(1);
    if ratio > cfg.auto.max_ratio.max(1) as usize {
        tell_keepers(ctx, cfg, &login_id, &platform, &format!("自动清理潜水：「{}」（{group}）查出 {} 人潜水，占全群 {ratio}%，超过上限 {}%，这次没动手。", scan.group_name, scan.entries.len(), cfg.auto.max_ratio)).await;
        return format!("{} 人（{ratio}%）超过上限，没动手", scan.entries.len());
    }
    let now = core::now_secs();
    let grace = cfg.warn.grace_days as i64 * DAY;
    let cap = cfg.auto.max_kicks.max(1) as usize;
    let mut to_kick: Vec<Target> = Vec::new();
    let mut said: Vec<String> = Vec::new();
    if cfg.auto.warn {
        let mut fresh: Vec<(String, String)> = Vec::new();
        for e in &scan.entries {
            if e.warned > 0 && now - e.warned >= grace {
                to_kick.push(Target {
                    no: e.no,
                    id: e.id.clone(),
                    name: e.name.clone(),
                    since: e.since,
                    kind: e.kind.clone(),
                });
            } else if e.warned == 0 && wake {
                fresh.push((e.id.clone(), e.name.clone()));
            }
        }
        if !fresh.is_empty() {
            let rule = core::rule_for(ctx, cfg, group).await;
            match send_warn(
                ctx,
                cfg,
                &login_id,
                &platform,
                group,
                &fresh,
                &scan.group_name,
                &rule,
                None,
            )
            .await
            {
                Ok(msg) => said.push(msg),
                Err(e) => said.push(format!("提醒失败：{e}")),
            }
        }
    } else if wake {
        for e in scan.entries.iter().take(cap) {
            to_kick.push(Target {
                no: e.no,
                id: e.id.clone(),
                name: e.name.clone(),
                since: e.since,
                kind: e.kind.clone(),
            });
        }
    }
    if !to_kick.is_empty() {
        let total = to_kick.len();
        to_kick.truncate(cap);
        let (removed, _skipped, failed) =
            kick_targets(ctx, cfg, group, &login_id, &platform, &to_kick, now).await;
        announce(ctx, cfg, &login_id, &platform, group, &removed, now).await;
        push_history(
            ctx,
            group,
            HistoryItem {
                ts: now,
                action: "auto_kick".into(),
                names: removed.clone(),
                skipped: failed.clone(),
            },
        )
        .await;
        if let Some(err) = said.first_mut() {
            let _ = err;
        }
        said.push(format!(
            "自动移出 {} 人{}",
            removed.len(),
            if total > cap {
                format!("（另有 {} 人超过单次上限）", total - cap)
            } else {
                String::new()
            }
        ));
        if !failed.is_empty() {
            said.push(format!("失败 {} 人", failed.len()));
        }
    }
    if said.is_empty() {
        said.push(format!("{} 人潜水，等宽限期满", scan.entries.len()));
    }
    let out = said.join("，");
    let _ = ctx
        .kv_set(
            &format!("auto_result:{group}"),
            json!(format!("{} {out}", beijing_now().format("%Y-%m-%d"))),
        )
        .await;
    out
}

pub async fn auto_run(
    ctx: &PluginContext,
    cfg: &Config,
    forced: bool,
    only_group: Option<&str>,
    event_login: Option<&str>,
    event_platform: Option<&str>,
) -> Vec<String> {
    if !cfg.auto.enabled || cfg.auto.groups.is_empty() {
        return Vec::new();
    }
    let now = beijing_now();
    use chrono::{Datelike, Timelike};
    let weekday = now.weekday().number_from_monday() as u32;
    let minutes_now = now.hour() * 60 + now.minute();
    let mut at_minutes = None;
    if let Some((h, m)) = cfg.auto.time.split_once(':') {
        if let (Ok(h), Ok(m)) = (h.trim().parse::<u32>(), m.trim().parse::<u32>()) {
            at_minutes = Some(h * 60 + m);
        }
    }
    let in_window =
        at_minutes.is_some_and(|at| (0..120).contains(&(minutes_now as i64 - at as i64)));
    let warn_day = cfg.auto.weekdays.contains(&weekday);
    if !forced && !in_window {
        return Vec::new();
    }
    let today = now.format("%Y-%m-%d").to_string();
    let mut out = Vec::new();
    for group in &cfg.auto.groups {
        if let Some(only) = only_group {
            if only != group {
                continue;
            }
        }
        if !forced {
            if let Ok(Some(Value::String(last))) = ctx.kv_get(&format!("auto_day:{group}")).await {
                if last == today {
                    continue;
                }
            }
            let _ = ctx.kv_set(&format!("auto_day:{group}"), json!(today)).await;
        }
        let msg = process_auto_group(ctx, cfg, group, warn_day).await;
        ctx.log("info", &format!("lurker auto {group}: {msg}"));
        out.push(format!("{group}：{msg}"));
    }
    out
}

pub async fn escalate_due(ctx: &PluginContext, cfg: &Config) -> Vec<String> {
    if !cfg.enabled || !cfg.warn.escalate {
        return Vec::new();
    }
    let mut book = load_warn_book(ctx).await;
    if book.pending.is_empty() {
        return Vec::new();
    }
    let now = core::now_secs();
    let mut out = Vec::new();
    let groups: Vec<String> = book.pending.keys().cloned().collect();
    for group in groups {
        let Some(people) = book.pending.get(&group).cloned() else {
            continue;
        };
        let original = people.clone();
        let mut due_ids = Vec::new();
        let mut keep = BTreeMap::new();
        for (id, due) in people {
            if due > now {
                keep.insert(id, due);
            } else if now - due <= LATE {
                due_ids.push(id);
            }
        }
        if due_ids.is_empty() {
            if keep.is_empty() {
                book.pending.remove(&group);
            } else {
                book.pending.insert(group.clone(), keep);
            }
            continue;
        }
        if let Some(run) = load_kick_run(ctx).await {
            if run.group == group && !run.finished {
                continue;
            }
        }
        let account = match core::active_account(ctx, &group, None, None).await {
            Some(a) => a,
            None => continue,
        };
        let (login_id, platform) = account;
        let scan = match core::scan_group(ctx, cfg, &group, None, None, None).await {
            Ok(s) => s,
            Err(error) => {
                ctx.log("warn", &format!("escalate scan {group} failed: {error}"));
                for id in due_ids {
                    if let Some(d) = original.get(&id) {
                        keep.insert(id, *d);
                    }
                }
                if keep.is_empty() {
                    book.pending.remove(&group);
                } else {
                    book.pending.insert(group.clone(), keep);
                }
                continue;
            }
        };
        if keep.is_empty() {
            book.pending.remove(&group);
        } else {
            book.pending.insert(group.clone(), keep);
        }
        if !scan.can_kick {
            tell_keepers(
                ctx,
                cfg,
                &login_id,
                &platform,
                &format!(
                    "到期清理潜水：我在「{}」（{group}）不是管理员，这次跳过了。",
                    scan.group_name
                ),
            )
            .await;
            continue;
        }
        let mut targets: Vec<Target> = scan
            .entries
            .iter()
            .filter(|e| due_ids.contains(&e.id))
            .map(|e| Target {
                no: e.no,
                id: e.id.clone(),
                name: e.name.clone(),
                since: e.since,
                kind: e.kind.clone(),
            })
            .collect();
        if targets.is_empty() {
            out.push(format!("{group}：被提醒成员均已冒泡，未移出"));
            continue;
        }
        let ratio = targets.len() * 100 / scan.total.max(1);
        if ratio > cfg.auto.max_ratio.max(1) as usize {
            tell_keepers(ctx, cfg, &login_id, &platform, &format!("到期清理潜水：「{}」（{group}）到期未冒泡占比 {ratio}% 超过上限 {}%，本次未自动移出。", scan.group_name, cfg.auto.max_ratio)).await;
            out.push(format!("{group}：占比 {ratio}% 超过上限，未移出"));
            continue;
        }
        let cap = cfg.auto.max_kicks.max(1) as usize;
        if targets.len() > cap {
            targets.truncate(cap);
        }
        let (removed, _s, failed) =
            kick_targets(ctx, cfg, &group, &login_id, &platform, &targets, now).await;
        announce(ctx, cfg, &login_id, &platform, &group, &removed, now).await;
        let mut hist = removed.clone();
        hist.extend(failed.clone());
        push_history(
            ctx,
            &group,
            HistoryItem {
                ts: now,
                action: "escalate_kick".into(),
                names: hist,
                skipped: failed.clone(),
            },
        )
        .await;
        out.push(format!(
            "{group}：到期自动移出 {} 人，失败 {} 人",
            removed.len(),
            failed.len()
        ));
    }
    save_warn_book(ctx, &book).await;
    out
}

// ==================== 指令入口 ====================

pub fn usage(prefix: &str) -> String {
    format!(
        "潜水清理用法（查看谁都能用；移出、提醒、改设置只有群主、管理员或机器人管理员能用）：\n\
· {prefix}潜水 / {prefix}潜水 名单：查本群谁在潜水；{prefix}潜水 60：这次按 60 天看\n\
· {prefix}潜水 踢 1-20 25：移出这些序号的人，回「确认」才动手；也可以写「全部」「全部 除 3 7」\n\
· {prefix}潜水 提醒 [1-20] [群里|一条|私聊]：提醒名单成员，宽限 {} 天\n\
· {prefix}潜水 进度 / 暂停 / 继续 / 取消：看进展、停下、接着中断的那批\n\
· {prefix}潜水 豁免 <账号> / 取消豁免 <账号> / 豁免：管理豁免名单\n\
· {prefix}潜水 天数 <N|默认>：本群口径覆盖；{prefix}潜水 记录 / 历史：看最近移出记录\n\
· {prefix}潜水 提醒 状态：看提醒与到期进度",
        3
    )
}

async fn parse_ids(event: &EventEnvelope, rest: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(arr) = event.segments.as_array() {
        for seg in arr {
            if seg.get("type").and_then(Value::as_str) == Some("at") {
                if let Some(id) = seg.pointer("/data/id").and_then(Value::as_str) {
                    if !id.is_empty() && !ids.contains(&id.to_string()) {
                        ids.push(id.to_string());
                    }
                }
            }
        }
    }
    for token in rest.split(|c: char| c == ',' || c == '，' || c.is_whitespace()) {
        let t = token.trim().trim_start_matches('@');
        if !t.is_empty()
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ':')
            && !ids.contains(&t.to_string())
        {
            ids.push(t.to_string());
        }
    }
    ids
}

pub async fn run(
    ctx: &PluginContext,
    event: &EventEnvelope,
    cfg: &Config,
    raw: &str,
    prefix: &str,
) -> Vec<String> {
    let group = event.group_id.clone().unwrap_or_default();
    if group.is_empty() {
        return vec!["潜水清理只能在群里用。".into()];
    }
    let account =
        core::active_account(ctx, &group, Some(&event.login_id), Some(&event.platform)).await;
    let (login_id, platform) = account
        .clone()
        .unwrap_or((event.login_id.clone(), event.platform.clone()));
    if !event.login_id.is_empty() {
        core::remember_account(ctx, &group, &event.login_id, &event.platform).await;
    }
    let arg = raw.trim();
    let (word, rest) = arg
        .split_once(char::is_whitespace)
        .map_or((arg, ""), |(w, r)| (w, r.trim()));
    let staff = is_manager(ctx, event, cfg).await;
    let viewing = matches!(
        word,
        "" | "名单"
            | "列表"
            | "查"
            | "进度"
            | "状态"
            | "记录"
            | "历史"
            | "帮助"
            | "-h"
            | "help"
            | "用法"
    ) || word.parse::<u32>().is_ok()
        || (matches!(word, "豁免" | "白名单") && rest.is_empty())
        || (matches!(word, "提醒" | "警告" | "通知") && matches!(rest, "状态" | "进度" | "情况"));
    if !staff && !viewing {
        return vec!["移出、提醒和改设置要群主或管理员来；名单、进度和记录谁都能看。".into()];
    }
    match word {
        "" | "名单" | "列表" | "查" => {
            match core::scan_group(
                ctx,
                cfg,
                &group,
                Some(&event.login_id),
                Some(&event.platform),
                None,
            )
            .await
            {
                Ok(scan) => {
                    let rule = core::rule_for(ctx, cfg, &group).await;
                    let mut out = Vec::new();
                    out.push(format!(
                        "全群 {} 人，按「{}」查到 {} 人{}。",
                        scan.total,
                        scan.rule_text,
                        scan.entries.len(),
                        if scan.entries.is_empty() {
                            "，没有要清理的"
                        } else {
                            ""
                        }
                    ));
                    out.extend(
                        list_with_image(ctx, cfg, &scan, &login_id, &platform, prefix).await,
                    );
                    let _ = rule;
                    out
                }
                Err(error) => vec![format!("没查成：{error}")],
            }
        }
        d if d.parse::<u32>().is_ok() => {
            let days = d.parse::<u32>().unwrap_or(0);
            if !(1..=3650).contains(&days) {
                return vec!["天数写 1 到 3650 之间的数".into()];
            }
            match core::scan_group(
                ctx,
                cfg,
                &group,
                Some(&event.login_id),
                Some(&event.platform),
                Some(days),
            )
            .await
            {
                Ok(scan) => {
                    let mut out = vec![format!(
                        "全群 {} 人，按「{}」查到 {} 人。",
                        scan.total,
                        scan.rule_text,
                        scan.entries.len()
                    )];
                    out.extend(
                        list_with_image(ctx, cfg, &scan, &login_id, &platform, prefix).await,
                    );
                    out
                }
                Err(error) => vec![format!("没查成：{error}")],
            }
        }
        "帮助" | "-h" | "help" | "用法" => vec![usage(prefix)],
        "确认" | "确定" => vec![
            confirm_plan(ctx, cfg, &group, &event.user_id, Some(&event.message_id))
                .await
                .unwrap_or_else(|e| e),
        ],
        "暂停" | "暂停移出" => match load_kick_run(ctx).await {
            Some(mut run) if run.group == group && !run.finished => {
                run.paused = true;
                if !run.running {
                    run.interrupted = true;
                }
                save_kick_run(ctx, &run).await;
                if run.running {
                    vec![format!(
                        "已暂停后台移出：已移出 {} 人 / 共 {} 人，剩余 {} 人。发「{}潜水 继续」恢复，或「{}潜水 取消」取消剩余。",
                        run.removed.len(),
                        run.targets.len(),
                        run.targets.len().saturating_sub(run.index),
                        prefix,
                        prefix
                    )]
                } else {
                    vec![format!(
                        "后台移出已中断（机器人重启），还剩 {} 人未处理，已记为暂停。发「{}潜水 继续」接着移出，或「{}潜水 停」作罢。",
                        run.targets.len().saturating_sub(run.index),
                        prefix,
                        prefix
                    )]
                }
            }
            _ => vec!["当前没有正在进行的后台移出任务。".into()],
        },
        "继续" | "继续移出" | "恢复移出" => match load_kick_run(ctx).await {
            Some(mut run) if run.group == group && !run.finished => {
                let left = run.targets.len().saturating_sub(run.index);
                if run.running {
                    run.paused = false;
                    run.interrupted = false;
                    save_kick_run(ctx, &run).await;
                    vec![format!("已继续后台移出：还剩 {} 人待处理。", left)]
                } else if left == 0 {
                    run.finished = true;
                    run.running = false;
                    run.interrupted = false;
                    save_kick_run(ctx, &run).await;
                    vec!["后台移出已经处理完了，没有剩余的人。".into()]
                } else {
                    match resume_kick_job(ctx, &mut run).await {
                        Ok(()) => vec![format!("已继续后台移出：还剩 {} 人待处理。", left)],
                        Err(error) => vec![format!(
                            "没能继续后台移出：{error}。稍后再发「{}潜水 继续」，或发「{}潜水 停」结束这一批。",
                            prefix, prefix
                        )],
                    }
                }
            }
            _ => vec!["当前没有正在进行的后台移出任务。".into()],
        },
        "取消" => {
            if load_plan(ctx, &group, &event.user_id).await.is_some() {
                clear_plan(ctx, &group, &event.user_id).await;
                vec!["好，不移出了。".into()]
            } else if let Some(mut run) = load_kick_run(ctx)
                .await
                .filter(|r| r.group == group && !r.finished)
            {
                if run.running {
                    run.cancelled = true;
                    save_kick_run(ctx, &run).await;
                    vec!["已取消后台移出，当前这一位处理完就停，剩余的人保留。".into()]
                } else {
                    let remain = run.targets.len().saturating_sub(run.index);
                    run.cancelled = true;
                    run.finished = true;
                    run.running = false;
                    run.interrupted = false;
                    save_kick_run(ctx, &run).await;
                    push_history(
                        ctx,
                        &group,
                        HistoryItem {
                            ts: core::now_secs(),
                            action: "kick_cancelled".into(),
                            names: run.removed.clone(),
                            skipped: run.skipped.clone(),
                        },
                    )
                    .await;
                    vec![format!(
                        "已取消后台移出：此前已移出 {} 人，剩余 {} 人保留。",
                        run.removed.len(),
                        remain
                    )]
                }
            } else {
                vec!["没有待确认的移出计划，也没有进行中的后台移出。".into()]
            }
        }
        "停" | "停下" | "停止" => {
            if let Some(mut run) = load_kick_run(ctx)
                .await
                .filter(|r| r.group == group && !r.finished)
            {
                if run.running {
                    run.cancelled = true;
                    save_kick_run(ctx, &run).await;
                    vec!["好，下一个人之前停下。".into()]
                } else {
                    let remain = run.targets.len().saturating_sub(run.index);
                    run.cancelled = true;
                    run.finished = true;
                    run.running = false;
                    run.interrupted = false;
                    save_kick_run(ctx, &run).await;
                    push_history(
                        ctx,
                        &group,
                        HistoryItem {
                            ts: core::now_secs(),
                            action: "kick_cancelled".into(),
                            names: run.removed.clone(),
                            skipped: run.skipped.clone(),
                        },
                    )
                    .await;
                    vec![format!(
                        "已停止后台移出：此前已移出 {} 人，剩余 {} 人保留。",
                        run.removed.len(),
                        remain
                    )]
                }
            } else {
                vec!["本群现在没有在移出。".into()]
            }
        }
        "进度" | "状态" => {
            if let Some(run) = load_kick_run(ctx)
                .await
                .filter(|r| r.group == group && !r.finished)
            {
                let phase = if run.paused {
                    "已暂停"
                } else if !run.running {
                    "已中断，待继续"
                } else {
                    "进行中"
                };
                vec![format!(
                    "后台移出{}：已移出 {} 人，进度 {}/{}，跳过 {} 人。",
                    phase,
                    run.removed.len(),
                    run.index,
                    run.targets.len(),
                    run.skipped.len()
                )]
            } else {
                match load_plan(ctx, &group, &event.user_id).await {
                    Some(plan) => {
                        let names: Vec<String> = plan
                            .targets
                            .iter()
                            .map(|t| format!("{}（{}）", t.name, t.id))
                            .collect();
                        vec![format!(
                            "待确认：计划移出 {} 人：{}；{} 秒内有效。",
                            plan.targets.len(),
                            names.join("、"),
                            (CONFIRM_WINDOW - (core::now_secs() - plan.created_at)).max(0)
                        )]
                    }
                    None => {
                        let hist = load_history(ctx, &group).await;
                        let last = hist
                            .last()
                            .map(|h| {
                                format!(
                                    "上一次（{}）：{}",
                                    core::date_text(h.ts),
                                    if h.action == "auto_kick" {
                                        "自动清理"
                                    } else {
                                        "移出"
                                    }
                                )
                            })
                            .unwrap_or_else(|| "还没有移出记录".into());
                        vec![format!("本群现在没有在移出。{last}。")]
                    }
                }
            }
        }
        "踢" | "移出" | "清理" | "清" => {
            let Some(scan) = core::load_scan(ctx, &group).await else {
                return vec!["还没有名单，先发「潜水」查一遍。".into()];
            };
            if !scan.fresh(core::now_secs()) {
                return vec!["上次名单已经超过 24 小时，先重新发「潜水」查一遍。".into()];
            }
            if !scan.can_kick {
                return vec!["机器人在本群不是管理员，移不出人。".into()];
            }
            if let Some(run) = load_kick_run(ctx).await {
                if run.group == group && !run.finished {
                    return vec![format!(
                        "本群正在移出（已移出 {} / {} 人），做完再来。",
                        run.removed.len(),
                        run.targets.len()
                    )];
                }
            }
            match parse_selection(rest, &scan) {
                Ok((targets, count)) => {
                    let max = cfg.pace.max_per_run.max(1);
                    if count > max {
                        return vec![format!("一次最多移出 {} 人，请分批选序号。", max)];
                    }
                    let plan = Plan {
                        group: group.clone(),
                        operator: event.user_id.clone(),
                        created_at: core::now_secs(),
                        scan_at: scan.at,
                        targets: targets.clone(),
                    };
                    save_plan(ctx, &plan).await;
                    let names: Vec<String> = targets
                        .iter()
                        .map(|t| format!("{}. {}（{}）", t.no, t.name, t.id))
                        .collect();
                    let mut msg = format!(
                        "将移出 {} 人：\n{}\n2 分钟内回「{}潜水 确认」执行；有人刚冒泡会自动留下。",
                        count,
                        names.join("\n"),
                        prefix
                    );
                    if cfg.permanent {
                        msg.push_str("\n移出后他们不能再申请加群。");
                    }
                    if count as usize * 2 > scan.total {
                        msg.push_str(&format!(
                            "\n⚠ 这是全群 {} 人里的一半以上，确认前再看一眼名单。",
                            scan.total
                        ));
                    }
                    vec![msg]
                }
                Err(error) => vec![error],
            }
        }
        "提醒" | "警告" | "通知" => {
            if matches!(rest, "状态" | "进度" | "情况") {
                return vec![warn_status(ctx, &group).await];
            }
            let (mode, selection) = parse_mode(rest);
            let Some(scan) = core::load_scan(ctx, &group).await else {
                return vec!["还没有名单，先发「潜水」查一遍。".into()];
            };
            if !scan.fresh(core::now_secs()) {
                return vec!["上次名单已经超过 24 小时，先重新发「潜水」查一遍。".into()];
            }
            let targets: Vec<Target> = if selection.trim().is_empty() {
                scan.entries
                    .iter()
                    .map(|e| Target {
                        no: e.no,
                        id: e.id.clone(),
                        name: e.name.clone(),
                        since: e.since,
                        kind: e.kind.clone(),
                    })
                    .collect()
            } else {
                match parse_selection(selection.trim(), &scan) {
                    Ok((t, _)) => t,
                    Err(e) => return vec![e],
                }
            };
            if targets.is_empty() {
                return vec!["名单里没有可提醒的人。".into()];
            }
            let now = core::now_secs();
            let book = load_warn_book(ctx).await;
            let warned = warned_recent(&book, &group, now);
            let (recent, people): (Vec<&Target>, Vec<&Target>) = targets
                .iter()
                .partition(|t| warned.get(&t.id).is_some_and(|at| now - *at < DAY));
            if people.is_empty() {
                return vec!["这些人今天都提醒过了。发「潜水 提醒 状态」看还剩谁。".into()];
            }
            let rule = core::rule_for(ctx, cfg, &group).await;
            let people2: Vec<(String, String)> = people
                .iter()
                .map(|t| (t.id.clone(), t.name.clone()))
                .collect();
            let force = mode.as_deref();
            let msg = match send_warn(
                ctx,
                cfg,
                &login_id,
                &platform,
                &group,
                &people2,
                &scan.group_name,
                &rule,
                force,
            )
            .await
            {
                Ok(m) => m,
                Err(e) => e,
            };
            let mut out = msg;
            if !recent.is_empty() {
                out.push_str(&format!("另有 {} 人今天已经提醒过，跳过了。", recent.len()));
            }
            out.push_str(&format!(
                "重新查一遍：「{}潜水」；看提醒进展：「{}潜水 提醒 状态」。",
                prefix, prefix
            ));
            vec![out]
        }
        "记录" | "历史" => {
            let mut hist = load_history(ctx, &group).await;
            if hist.is_empty() {
                return vec!["本群还没有移出过人。".into()];
            }
            hist.reverse();
            let mut out = String::from("最近记录：\n");
            for item in hist.into_iter().take(10) {
                let when = chrono::DateTime::from_timestamp(item.ts, 0)
                    .map(|d| {
                        d.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                            .format("%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let names = if item.names.is_empty() {
                    "无".to_string()
                } else {
                    item.names.join("、")
                };
                out.push_str(&format!("{} {}：{}\n", when, item.action, names));
                if !item.skipped.is_empty() {
                    out.push_str(&format!("  跳过：{}\n", item.skipped.join("、")));
                }
            }
            vec![out.trim_end().to_string()]
        }
        "豁免" | "白名单" => {
            let ids = parse_ids(event, rest).await;
            if ids.is_empty() {
                let rule = core::rule_for(ctx, cfg, &group).await;
                return vec![if rule.exempt.is_empty() {
                    "本群豁免名单是空的。发「潜水 豁免 <账号>」加一个：他永远不会进名单。".into()
                } else {
                    format!(
                        "不会进名单的人（{} 个）：{}",
                        rule.exempt.len(),
                        rule.exempt.join("、")
                    )
                }];
            }
            let mut over = core::load_override(ctx, &group).await;
            let mut list = over.exempt.clone().unwrap_or_default();
            for id in &ids {
                if !list.contains(id) {
                    list.push(id.clone());
                }
            }
            over.exempt = Some(list);
            if let Err(e) = core::save_override(ctx, &group, &over).await {
                return vec![format!("保存失败：{e}")];
            }
            if let Some(mut scan) = core::load_scan(ctx, &group).await {
                scan.entries.retain(|e| !ids.contains(&e.id));
                for (i, e) in scan.entries.iter_mut().enumerate() {
                    e.no = i as u32 + 1;
                }
                core::save_scan(ctx, &scan).await;
            }
            vec![format!("已加入豁免：{}", ids.join("、"))]
        }
        "取消豁免" | "移出豁免" => {
            let ids = parse_ids(event, rest).await;
            if ids.is_empty() {
                return vec![format!("用法：{prefix}潜水 取消豁免 <账号>")];
            }
            let mut over = core::load_override(ctx, &group).await;
            let mut list = over.exempt.clone().unwrap_or_default();
            list.retain(|id| !ids.contains(id));
            over.exempt = Some(list);
            if let Err(e) = core::save_override(ctx, &group, &over).await {
                return vec![format!("保存失败：{e}")];
            }
            vec![format!("已取消豁免：{}", ids.join("、"))]
        }
        "天数" | "规则" => {
            if rest.is_empty() {
                let rule = core::rule_for(ctx, cfg, &group).await;
                return vec![format!(
                    "本群的口径：{}。改：「{}潜水 天数 45」；照全局：「{}潜水 天数 默认」",
                    rule.describe(),
                    prefix,
                    prefix
                )];
            }
            let mut over = core::load_override(ctx, &group).await;
            if rest == "默认" || rest == "全局" || rest == "重置" {
                over.days = None;
                if let Err(e) = core::save_override(ctx, &group, &over).await {
                    return vec![format!("保存失败：{e}")];
                }
                vec![format!("本群已恢复默认天数：{} 天", cfg.days)]
            } else {
                let Ok(days) = rest.trim_end_matches('天').trim().parse::<u32>() else {
                    return vec!["天数写 1 到 3650 之间的数".into()];
                };
                if !(1..=3650).contains(&days) {
                    return vec!["天数写 1 到 3650 之间的数".into()];
                }
                over.days = Some(days);
                if let Err(e) = core::save_override(ctx, &group, &over).await {
                    return vec![format!("保存失败：{e}")];
                }
                vec![format!("本群潜水天数已设为 {} 天", days)]
            }
        }
        other => vec![format!("不认识「{other}」\n{}", usage(prefix))],
    }
}

pub async fn answer_plain(ctx: &PluginContext, event: &EventEnvelope, text: &str) -> bool {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    let t = text
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim_end_matches(['。', '！', '!', '.', ' ']);
    let yes = matches!(t, "确认" | "确定" | "确认移出" | "是");
    let no = matches!(t, "取消" | "算了" | "不了" | "否");
    if !yes && !no {
        return false;
    }
    if load_plan(ctx, group, &event.user_id).await.is_none() {
        return false;
    }
    let cfg = core::load_config(ctx);
    let reply = if yes {
        confirm_plan(ctx, &cfg, group, &event.user_id, Some(&event.message_id))
            .await
            .unwrap_or_else(|e| e)
    } else {
        clear_plan(ctx, group, &event.user_id).await;
        "好，不移出了。".into()
    };
    let _ = ctx.send_text(&reply).await;
    true
}

pub async fn panel_scan(
    ctx: &PluginContext,
    cfg: &Config,
    group: &str,
    login: Option<&str>,
    platform: Option<&str>,
    days: Option<u32>,
) -> Result<Scan, String> {
    core::scan_group(ctx, cfg, group, login, platform, days).await
}

pub async fn panel_plan(
    ctx: &PluginContext,
    group: &str,
    nums: &str,
    operator: &str,
) -> Result<Plan, String> {
    let Some(scan) = core::load_scan(ctx, group).await else {
        return Err("scan first".into());
    };
    let (targets, count) = parse_selection(nums, &scan)?;
    let cfg = core::load_config(ctx);
    let max = cfg.pace.max_per_run.max(1);
    if count > max {
        return Err(format!("最多 {} 人，请分批", max));
    }
    let plan = Plan {
        group: group.to_string(),
        operator: operator.to_string(),
        created_at: core::now_secs(),
        scan_at: scan.at,
        targets,
    };
    save_plan(ctx, &plan).await;
    Ok(plan)
}

pub async fn auto_results(ctx: &PluginContext, cfg: &Config) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for g in &cfg.auto.groups {
        if let Ok(Some(Value::String(s))) = ctx.kv_get(&format!("auto_result:{g}")).await {
            out.insert(g.clone(), s);
        }
    }
    out
}

pub async fn warn_panel(
    ctx: &PluginContext,
    cfg: &Config,
    group: &str,
    targets: &[Target],
    force_private: bool,
    login: Option<&str>,
    platform: Option<&str>,
) -> Result<String, String> {
    let account = core::active_account(ctx, group, login, platform)
        .await
        .ok_or_else(|| "还没连上账号".to_string())?;
    let (login_id, plat) = account;
    let rule = core::rule_for(ctx, cfg, group).await;
    let scan = core::load_scan(ctx, group).await;
    let gname = scan
        .as_ref()
        .map(|s| s.group_name.clone())
        .unwrap_or_else(|| group.to_string());
    let people: Vec<(String, String)> = targets
        .iter()
        .map(|t| (t.id.clone(), t.name.clone()))
        .collect();
    send_warn(
        ctx,
        cfg,
        &login_id,
        &plat,
        group,
        &people,
        &gname,
        &rule,
        if force_private { Some("private") } else { None },
    )
    .await
}
