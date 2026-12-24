use acumen_sdk::PluginContext;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ListCfg {
    pub rows_per_image: u32,
    /// 是否把名单渲染成长图（带序号、分节、头像）发到群里；文字分页始终保留便于复制。
    pub image: bool,
}
impl Default for ListCfg {
    fn default() -> Self { Self { rows_per_image: 50, image: true } }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PaceCfg {
    pub interval_seconds: u32,
    pub burst: u32,
    pub rest_seconds: u32,
    pub max_per_run: u32,
}
impl Default for PaceCfg {
    fn default() -> Self { Self { interval_seconds: 4, burst: 15, rest_seconds: 40, max_per_run: 100 } }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct WarnCfg {
    pub grace_days: u32,
    pub mode: String,
    pub batch: u32,
    pub pause_seconds: u32,
    pub text: Vec<String>,
    pub digest_text: Vec<String>,
    pub private_text: Vec<String>,
    pub escalate: bool,
}
impl Default for WarnCfg {
    fn default() -> Self {
        Self {
            grace_days: 3, mode: "mention".into(), batch: 20, pause_seconds: 2,
            text: vec!["{at}\n你们在群里已经 {days} 天以上没说话了。按群规，{deadline}前还没冒泡的会被移出群聊——说句话就好，不用多～".into()],
            digest_text: vec!["{names}\n你们在群里已经 {days} 天以上没说话了。按群规，{deadline}前还没冒泡的会被移出群聊——说句话就好，不用多～".into()],
            private_text: vec!["你在「{group}」已经 {days} 天以上没说话了。按群规，{deadline}前还没冒泡的会被移出群聊——说句话就好，不用多～".into()],
            escalate: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AutoCfg {
    pub enabled: bool,
    pub groups: Vec<String>,
    pub weekdays: Vec<u32>,
    pub time: String,
    pub warn: bool,
    pub max_kicks: u32,
    pub max_ratio: u32,
    pub announce: bool,
    pub announce_text: Vec<String>,
}
impl Default for AutoCfg {
    fn default() -> Self {
        Self {
            enabled: false, groups: Vec::new(), weekdays: vec![1], time: "20:00".into(), warn: true,
            max_kicks: 30, max_ratio: 15, announce: true,
            announce_text: vec!["按群规，{count} 位 {days} 天以上没说话的成员已移出群聊：{names}。".into()],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct GroupRule {
    pub days: Option<u32>,
    pub min_messages: Option<u32>,
    pub newcomer_days: Option<u32>,
    pub exempt: Option<Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub days: u32,
    pub min_messages: u32,
    pub newcomer_days: u32,
    pub protect_titled: bool,
    pub protect_level: u32,
    pub exempt: Vec<String>,
    pub managers: String,
    pub admins: Vec<String>,
    pub permanent: bool,
    pub list: ListCfg,
    pub pace: PaceCfg,
    pub warn: WarnCfg,
    pub auto: AutoCfg,
    pub groups: BTreeMap<String, GroupRule>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true, days: 30, min_messages: 1, newcomer_days: 0, protect_titled: false,
            protect_level: 0, exempt: Vec::new(), managers: "staff".into(), admins: Vec::new(),
            permanent: false, list: ListCfg::default(), pace: PaceCfg::default(),
            warn: WarnCfg::default(), auto: AutoCfg::default(), groups: BTreeMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Entry {
    pub no: u32,
    pub id: String,
    pub name: String,
    pub joined: i64,
    pub last: i64,
    pub said: u32,
    pub level: u32,
    pub title: String,
    pub warned: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub avatar: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Scan {
    pub group: String,
    pub at: i64,
    pub days: u32,
    pub min_messages: u32,
    pub total: usize,
    pub entries: Vec<Entry>,
    pub unsure: Vec<Entry>,
    pub newcomers: usize,
    pub protected: Vec<(String, usize)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Target {
    pub no: u32,
    pub id: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Plan {
    pub group: String,
    pub operator: String,
    pub created_at: i64,
    pub scan_at: i64,
    pub targets: Vec<Target>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct HistoryItem {
    pub ts: i64,
    pub action: String,
    pub names: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Override {
    pub days: Option<u32>,
    pub min_messages: Option<u32>,
    pub newcomer_days: Option<u32>,
    pub exempt: Option<Vec<String>>,
}

pub async fn effective_config(ctx: &PluginContext) -> Config {
    let mut cfg: Config = serde_json::from_value(ctx.config()).unwrap_or_default();
    if cfg.days == 0 { cfg.days = 30; }
    if cfg.min_messages == 0 { cfg.min_messages = 1; }
    if cfg.managers != "admin" { cfg.managers = "staff".into(); }
    cfg
}

pub async fn load_override(ctx: &PluginContext, group: &str) -> Override {
    match ctx.kv_get(&format!("override:{group}")).await {
        Ok(Some(v)) => serde_json::from_value(v).unwrap_or_default(),
        _ => Override::default(),
    }
}

pub async fn save_override(ctx: &PluginContext, group: &str, value: &Override) -> Result<(), String> {
    ctx.kv_set(&format!("override:{group}"), json!(value)).await.map_err(|e| e.to_string())
}

pub struct EffectiveRule {
    pub days: u32,
    pub min_messages: u32,
    pub newcomer_days: u32,
    pub exempt: Vec<String>,
}

pub async fn rule_for(ctx: &PluginContext, cfg: &Config, group: &str) -> EffectiveRule {
    let over = load_override(ctx, group).await;
    let own = cfg.groups.get(group).cloned().unwrap_or_default();
    let mut exempt = cfg.exempt.clone();
    if let Some(list) = &own.exempt { exempt.extend(list.clone()); }
    if let Some(list) = &over.exempt { exempt.extend(list.clone()); }
    EffectiveRule {
        days: over.days.or(own.days).unwrap_or(cfg.days),
        min_messages: over.min_messages.or(own.min_messages).unwrap_or(cfg.min_messages),
        newcomer_days: over.newcomer_days.or(own.newcomer_days).unwrap_or(cfg.newcomer_days),
        exempt,
    }
}

pub async fn load_scan(ctx: &PluginContext, group: &str) -> Option<Scan> {
    match ctx.kv_get(&format!("scan:{group}")).await {
        Ok(Some(v)) => serde_json::from_value(v).ok(),
        _ => None,
    }
}

pub async fn save_scan(ctx: &PluginContext, scan: &Scan) {
    let _ = ctx.kv_set(&format!("scan:{}", scan.group), json!(scan)).await;
}

pub async fn load_plan(ctx: &PluginContext, group: &str, operator: &str) -> Option<Plan> {
    match ctx.kv_get(&format!("plan:{group}:{operator}")).await {
        Ok(Some(v)) => serde_json::from_value(v).ok(),
        _ => None,
    }
}

pub async fn save_plan(ctx: &PluginContext, plan: &Plan) {
    let _ = ctx.kv_set(&format!("plan:{}:{}", plan.group, plan.operator), json!(plan)).await;
}

pub async fn clear_plan(ctx: &PluginContext, group: &str, operator: &str) {
    let _ = ctx.kv_del(&format!("plan:{group}:{operator}")).await;
}

pub async fn load_history(ctx: &PluginContext, group: &str) -> Vec<HistoryItem> {
    match ctx.kv_get(&format!("history:{group}")).await {
        Ok(Some(Value::Array(items))) => serde_json::from_value(Value::Array(items)).unwrap_or_default(),
        _ => Vec::new(),
    }
}

pub async fn push_history(ctx: &PluginContext, group: &str, item: HistoryItem) {
    let mut items = load_history(ctx, group).await;
    items.push(item);
    let overflow = items.len().saturating_sub(30);
    if overflow > 0 { items.drain(..overflow); }
    let _ = ctx.kv_set(&format!("history:{group}"), json!(items)).await;
}

fn num_secs(value: &Value) -> i64 {
    let raw = value.as_i64().or_else(|| value.as_u64().map(|v| v as i64)).unwrap_or(0);
    if raw > 1_000_000_000_000 { raw / 1000 } else { raw }
}

fn visible_name(name: &str) -> bool {
    name.chars().any(|c| !c.is_whitespace() && !c.is_control())
}

pub fn member_from_row(row: &Value) -> Option<(String, String, bool, i64, i64, u32, String, String)> {
    let user = row.get("user")?;
    let id = match user.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return None,
    };
    if id.trim().is_empty() { return None; }
    let nick = user.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let card = row.get("nick").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let name = if visible_name(&card) { card } else if visible_name(&nick) { nick } else { id.clone() };
    let mut staff = false;
    if let Some(roles) = row.get("roles").and_then(Value::as_array) {
        for role in roles {
            let text = role.get("id").and_then(Value::as_str).or_else(|| role.get("name").and_then(Value::as_str)).unwrap_or("");
            if text.eq_ignore_ascii_case("OWNER") || text.eq_ignore_ascii_case("ADMIN") { staff = true; }
        }
    }
    let joined = row.get("joined_at").map(num_secs).unwrap_or(0);
    let last_sent = row.get("last_sent_at").filter(|v| !v.is_null()).map(num_secs).unwrap_or(0);
    let level = row.get("level").and_then(Value::as_u64).unwrap_or(0) as u32;
    let title = row.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let avatar = row.get("avatar").or_else(|| user.get("avatar")).and_then(Value::as_str).unwrap_or("").trim().to_string();
    Some((id, name, staff, joined, last_sent, level, title, avatar))
}

pub async fn fetch_members(ctx: &PluginContext, group: &str) -> Result<Vec<(String, String, bool, i64, i64, u32, String, String)>, String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut next: Option<String> = None;
    for page in 0..40 {
        let value = ctx.member_list(group, next.as_deref(), page == 0).await.map_err(|e| format!("群成员名单读不出来：{e}"))?;
        if let Some(data) = value.get("data").and_then(Value::as_array) {
            for row in data {
                if let Some(member) = member_from_row(row) {
                    if seen.insert(member.0.clone()) { out.push(member); }
                }
            }
        }
        let cursor = value.get("next").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        if cursor.is_none() { return Ok(out); }
        next = cursor;
    }
    Err("群成员名单超过 40 页，没读完，这次先不判".into())
}

pub async fn scan_group(ctx: &PluginContext, cfg: &Config, group: &str) -> Result<Scan, String> {
    let rule = rule_for(ctx, cfg, group).await;
    let now = now_secs();
    let cutoff = now - rule.days as i64 * 86400;
    let members = fetch_members(ctx, group).await?;
    let mut activity: HashMap<String, (u32, i64)> = HashMap::new();
    if let Ok(value) = ctx.activity_query(json!({"group_id": group, "since": cutoff})).await {
        if let Some(items) = value.get("activity").and_then(Value::as_array) {
            for item in items {
                let id = item.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
                if id.is_empty() { continue; }
                let count = item.get("count").and_then(Value::as_u64).unwrap_or(0) as u32;
                let last = item.get("last").and_then(Value::as_i64).unwrap_or(0);
                activity.insert(id, (count, last));
            }
        }
    }
    let mut prev_warned: HashMap<String, i64> = HashMap::new();
    if let Some(prev) = load_scan(ctx, group).await {
        for entry in prev.entries.iter().chain(prev.unsure.iter()) {
            if entry.warned > 0 { prev_warned.insert(entry.id.clone(), entry.warned); }
        }
    }
    let newcomer_cutoff = if rule.newcomer_days > 0 { now - rule.newcomer_days as i64 * 86400 } else { i64::MAX };
    let mut entries: Vec<Entry> = Vec::new();
    let mut unsure: Vec<Entry> = Vec::new();
    let mut newcomers = 0usize;
    let mut protected: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (id, name, staff, joined, last_sent, level, title, avatar) in &members {
        if *staff { *protected.entry("群主与管理员").or_insert(0) += 1; continue; }
        if rule.exempt.iter().any(|e| e == id) { *protected.entry("豁免名单").or_insert(0) += 1; continue; }
        if cfg.protect_titled && !title.is_empty() { *protected.entry("群头衔").or_insert(0) += 1; continue; }
        if cfg.protect_level > 0 && *level >= cfg.protect_level { *protected.entry("群等级").or_insert(0) += 1; continue; }
        if rule.newcomer_days > 0 && *joined > newcomer_cutoff { newcomers += 1; continue; }
        let (count, last_msg) = activity.get(id).copied().unwrap_or((0, 0));
        let last = (*last_sent).max(last_msg).max(0);
        let active = count >= rule.min_messages || (last >= cutoff && rule.min_messages <= 1);
        if active { continue; }
        let warned = prev_warned.get(id).copied().unwrap_or(0);
        let entry = Entry { no: 0, id: id.clone(), name: name.clone(), joined: *joined, last, said: count, level: *level, title: title.clone(), warned, avatar: avatar.clone() };
        if *joined == 0 && last == 0 { unsure.push(entry); } else { entries.push(entry); }
    }
    entries.sort_by_key(|e| if e.last > 0 { e.last } else if e.joined > 0 { e.joined } else { 0 });
    for (idx, entry) in entries.iter_mut().enumerate() { entry.no = idx as u32 + 1; }
    let scan = Scan {
        group: group.to_string(), at: now, days: rule.days, min_messages: rule.min_messages,
        total: members.len(), entries, unsure, newcomers,
        protected: protected.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    };
    save_scan(ctx, &scan).await;
    Ok(scan)
}

/// 按 list.rows_per_image 把潜水名单切成多条文本消息（每条最多 rows_per_image 行成员）。
pub fn format_scan_pages(scan: &Scan, rows_per: u32) -> Vec<String> {
    let now = now_secs();
    let page_rows = (rows_per as usize).max(1).min(200);
    let mut tail = String::new();
    if !scan.unsure.is_empty() { tail.push_str(&format!("\n待观察（无进群与发言记录，不编号）：{} 人", scan.unsure.len())); }
    if scan.newcomers > 0 { tail.push_str(&format!("\n新人保护：{} 人", scan.newcomers)); }
    if !scan.protected.is_empty() {
        let text: Vec<String> = scan.protected.iter().map(|(k, v)| format!("{} {}", k, v)).collect();
        tail.push_str(&format!("\n受保护：{}", text.join("、")));
    }
    tail.push_str("\n用法：潜水 踢 1-20 先看计划，再回「潜水 确认」；潜水 提醒 1-20；潜水 豁免 <账号>。");

    if scan.entries.is_empty() {
        return vec![format!(
            "潜水名单（{} 人 / 共 {} 人，{} 天没说话）：\n没有符合条件的潜水成员。{}",
            scan.entries.len(), scan.total, scan.days, tail
        )];
    }
    let chunks: Vec<&[Entry]> = scan.entries.chunks(page_rows).collect();
    let total_pages = chunks.len();
    let mut out = Vec::with_capacity(total_pages);
    for (pi, chunk) in chunks.into_iter().enumerate() {
        let header = if total_pages <= 1 {
            format!("潜水名单（{} 人 / 共 {} 人，{} 天没说话）：", scan.entries.len(), scan.total, scan.days)
        } else {
            format!("潜水名单（第 {}/{} 页，共 {} 人 / 群 {} 人，{} 天没说话）：", pi + 1, total_pages, scan.entries.len(), scan.total, scan.days)
        };
        let mut lines = vec![header];
        for entry in chunk {
            let days = if entry.last > 0 { (now - entry.last).max(0) / 86400 } else if entry.joined > 0 { (now - entry.joined).max(0) / 86400 } else { 0 };
            let when = if entry.last > 0 { format!("{} 天没说话", days) } else { format!("进群 {} 天未见发言", days) };
            lines.push(format!("{}. {}（{}）— {}", entry.no, entry.name, entry.id, when));
        }
        let mut msg = lines.join("\n");
        if pi + 1 == total_pages {
            msg.push_str(&tail);
        }
        out.push(msg);
    }
    out
}


fn esc_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn scan_sections(scan: &Scan, now: i64) -> Vec<(String, Vec<&Entry>)> {
    let mut sections: Vec<(String, Vec<&Entry>)> = Vec::new();
    for entry in &scan.entries {
        let days = if entry.last > 0 { ((now - entry.last).max(0)) / 86400 }
            else if entry.joined > 0 { ((now - entry.joined).max(0)) / 86400 } else { 0 };
        let label = if entry.last <= 0 && entry.joined <= 0 { "记录不全".to_string() }
            else if days >= 365 { "一年以上没说话".to_string() }
            else if days >= 180 { "半年以上没说话".into() }
            else if days >= 90 { "三个月以上没说话".into() }
            else if days >= 60 { "两个月以上没说话".into() }
            else if days >= 30 { "一个月以上没说话".into() }
            else if days >= 14 { "两周以上没说话".into() }
            else if days >= 7 { "一周以上没说话".into() }
            else { "不到一周没说话".into() };
        if let Some(last) = sections.last_mut() {
            if last.0 == label { last.1.push(entry); continue; }
        }
        sections.push((label, vec![entry]));
    }
    if !scan.unsure.is_empty() {
        sections.push(("待观察（记录不全，不编号）".into(), scan.unsure.iter().collect()));
    }
    sections
}

fn avatar_data_url(avatar: &str) -> String {
    let trimmed = avatar.trim();
    if trimmed.is_empty() { return String::new(); }
    trimmed.to_string()
}

/// 把当前扫描名单渲染成长图（灯光跟随深浅？名单统一暗底石墨高可读排版），返回截图文件相对路径。
pub async fn render_scan_image(ctx: &PluginContext, scan: &Scan) -> Result<String, String> {
    let now = now_secs();
    // 并发取头像（最多 60 个，失败退回首字圆标）
    let entries_for_avatar: Vec<(String, String)> = scan.entries.iter().chain(scan.unsure.iter())
        .filter(|e| !e.avatar.starts_with("http")).take(0).map(|e| (e.id.clone(), e.avatar.clone())).collect();
    let _ = entries_for_avatar;
    let mut avatars: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut fetch_list: Vec<(String, String)> = scan.entries.iter().chain(scan.unsure.iter())
        .filter(|e| e.avatar.starts_with("http://") || e.avatar.starts_with("https://"))
        .take(60).map(|e| (e.id.clone(), e.avatar.clone())).collect();
    fetch_list.dedup_by(|a, b| a.0 == b.0);
    if !fetch_list.is_empty() {
        let mut set = tokio::task::JoinSet::new();
        for (uid, url) in fetch_list {
            let ctx2 = ctx.clone();
            set.spawn(async move {
                let res = ctx2.call_timeout("http_request", json!({
                    "method": "GET", "url": url, "headers": {}, "max_bytes": 160_000, "response_base64": true,
                }), 4500).await;
                let b64 = res.ok().and_then(|v| v.get("body_base64").and_then(Value::as_str).map(str::to_string));
                (uid, b64)
            });
        }
        while let Some(joined) = set.join_next().await {
            if let Ok((uid, Some(b64))) = joined { avatars.insert(uid, b64); }
        }
    }
    let _ = avatar_data_url;
    let mut sections_html = String::new();
    let mut row_count = 0usize;
    let max_rows = 120usize;
    for (title, rows) in scan_sections(scan, now) {
        let shown = rows.iter().filter(|r| r.no > 0).count();
        sections_html.push_str(&format!("<div class='sec'><div class='sec-h'><span>{}</span><em>{} 人</em></div>", esc_html(&title), shown.max(rows.len())));
        for entry in rows {
            if row_count >= max_rows { break; }
            row_count += 1;
            let face = match avatars.get(&entry.id) {
                Some(b64) => format!("<img class='av' src='data:image/jpeg;base64,{}' alt=''>", esc_html(b64)),
                None => {
                    let initial = entry.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "?".into());
                    format!("<span class='av'>{}</span>", esc_html(&initial))
                }
            };
            let no = if entry.no > 0 { entry.no.to_string() } else { "—".into() };
            let days = if entry.last > 0 { ((now - entry.last).max(0)) / 86400 }
                else if entry.joined > 0 { ((now - entry.joined).max(0)) / 86400 } else { 0 };
            let when = if entry.last > 0 { format!("{} 天没说话", days) } else if entry.joined > 0 { format!("进群 {} 天未见发言", days) } else { "无发言记录".into() };
            let meta = format!("{} · {} 条发言{}{}", entry.id, entry.said, if entry.level > 0 { format!(" · LV{}", entry.level) } else { String::new() }, if entry.warned > 0 { " · 已提醒" } else { "" });
            sections_html.push_str(&format!(
                "<div class='row'><span class='no'>{}</span>{}<div class='who'><div class='name'>{}</div><div class='meta'>{}</div></div><div class='when'><b>{}</b></div></div>",
                no, face, esc_html(&entry.name), esc_html(&meta), esc_html(&when)
            ));
        }
        sections_html.push_str("</div>");
    }
    if scan.entries.is_empty() && scan.unsure.is_empty() {
        sections_html.push_str("<div class='empty'>没有符合条件的潜水成员。</div>");
    }
    let more = if scan.entries.len() + scan.unsure.len() > max_rows {
        format!("<div class='more'>仅展示前 {} 人，其余 {} 人请见文字名单。</div>", max_rows, scan.entries.len() + scan.unsure.len() - max_rows)
    } else { String::new() };
    let mut tail = String::new();
    if scan.newcomers > 0 { tail.push_str(&format!("新人保护 {} 人 · ", scan.newcomers)); }
    for (k, v) in &scan.protected { tail.push_str(&format!("{} {} · ", k, v)); }
    let tail = tail.trim_end_matches(" · ").to_string();
    let rows_total = scan_sections(scan, now).iter().map(|(_, r)| r.len()).sum::<usize>();
    let sections_count = scan_sections(scan, now).len();
    let height = (210 + sections_count as u32 * 48 + rows_total.min(max_rows) as u32 * 64 + 90).clamp(420, 12_000);
    let html = format!(
        "<!doctype html><html><head><meta charset='utf-8'><style>\
        *{{box-sizing:border-box}}body{{margin:0;background:#101416;color:#E6EDF3;font-family:'Noto Sans CJK SC','Noto Sans SC',sans-serif;}}\
        .card{{padding:28px 30px 24px;width:680px;}}\
        .eyebrow{{font-size:12px;letter-spacing:2px;color:#A6C8DC;font-weight:700;}}\
        .title{{font-size:30px;font-weight:800;margin-top:6px;}}\
        .sub{{font-size:15px;color:#9FB0BD;margin-top:8px;}}\
        .meta-line{{font-size:13px;color:#8EA2B2;margin-top:10px;}}\
        .sec{{margin-top:22px;}}\
        .sec-h{{display:flex;justify-content:space-between;align-items:center;border-bottom:1px solid #26323B;padding-bottom:8px;margin-bottom:10px;}}\
        .sec-h span{{font-size:18px;font-weight:700;color:#C8DCEB;}}\
        .sec-h em{{font-style:normal;font-size:13px;color:#8EA2B2;}}\
        .row{{display:flex;align-items:center;gap:12px;background:#171C21;border:1px solid #232C34;border-radius:14px;padding:10px 14px;margin-bottom:8px;}}\
        .no{{width:32px;text-align:center;font-weight:800;font-size:17px;color:#A6C8DC;}}\
        .av{{width:40px;height:40px;border-radius:50%;object-fit:cover;display:flex;align-items:center;justify-content:center;background:#2B3A46;color:#DCE8F2;font-weight:700;font-size:17px;flex:none;}}\
        .who{{flex:1;min-width:0;}}\
        .name{{font-size:16px;font-weight:700;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;}}\
        .meta{{font-size:12.5px;color:#8EA2B2;margin-top:3px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;}}\
        .when{{font-size:14px;color:#C8DCEB;white-space:nowrap;font-weight:600;}}\
        .empty,.more{{font-size:14px;color:#9FB0BD;padding:14px 0;}}\
        .foot{{margin-top:18px;font-size:13px;color:#8EA2B2;line-height:1.6;}}\
        </style></head><body><div class='card'>\
        <div class='eyebrow'>潜水名单 · INACTIVE MEMBERS</div>\
        <div class='title'>{}</div>\
        <div class='sub'>全群 {} 人，按「{} 天没说话」查到 {} 人</div>\
        <div class='meta-line'>{}</div>\
        {}{}\
        <div class='foot'>发「潜水 踢 1-20」计划移出，回「潜水 确认」才执行；本图仅作名单展示，不会自动移出。</div>\
        </div></body></html>",
        esc_html(&scan.group), scan.total, scan.days, scan.entries.len(),
        esc_html(&if tail.is_empty() { "无受保护统计".to_string() } else { tail }),
        sections_html, more,
    );
    let rel = format!("cache/lurker-scan-{}.png", crate::core::now_secs());
    let res = ctx.screenshot_html(&html, 680, height, 2.0, &rel, 20_000).await.map_err(|e| e.message)?;
    if res.get("ok").and_then(Value::as_bool) == Some(false) { return Err("截图失败".into()); }
    Ok(rel)
}
