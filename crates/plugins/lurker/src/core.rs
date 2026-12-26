use acumen_sdk::PluginContext;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const DAY: i64 = 86_400;

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
static RAND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub fn rand_index(len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let mut x =
        RAND.fetch_add(0x9E3779B97F4A7C15, std::sync::atomic::Ordering::Relaxed) ^ now_ms() as u64;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    ((x.wrapping_mul(0x2545F4914F6CDD1D)) as usize) % len
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Target {
    pub no: u32,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct HistoryItem {
    pub ts: i64,
    pub action: String,
    pub names: Vec<String>,
    pub skipped: Vec<String>,
}

// ==================== 配置 ====================

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ListCfg {
    pub rows_per_image: u32,
    pub image: bool,
    #[serde(default = "default_true")]
    pub avatars: bool,
}
fn default_true() -> bool {
    true
}
impl Default for ListCfg {
    fn default() -> Self {
        Self {
            rows_per_image: 50,
            image: true,
            avatars: true,
        }
    }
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
    fn default() -> Self {
        Self {
            interval_seconds: 4,
            burst: 15,
            rest_seconds: 40,
            max_per_run: 100,
        }
    }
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
            enabled: false,
            groups: Vec::new(),
            weekdays: vec![1],
            time: "20:00".into(),
            warn: true,
            max_kicks: 30,
            max_ratio: 15,
            announce: true,
            announce_text: vec![
                "按群规，{count} 位 {days} 天以上没说话的成员已移出群聊：{names}。".into(),
            ],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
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
            enabled: true,
            days: 30,
            min_messages: 1,
            newcomer_days: 0,
            protect_titled: false,
            protect_level: 0,
            exempt: Vec::new(),
            managers: "staff".into(),
            admins: Vec::new(),
            permanent: false,
            list: ListCfg::default(),
            pace: PaceCfg::default(),
            warn: WarnCfg::default(),
            auto: AutoCfg::default(),
            groups: BTreeMap::new(),
        }
    }
}

pub fn load_config(ctx: &PluginContext) -> Config {
    let mut cfg: Config = serde_json::from_value(ctx.config()).unwrap_or_default();
    if cfg.days == 0 {
        cfg.days = 30;
    }
    if cfg.min_messages == 0 {
        cfg.min_messages = 1;
    }
    if cfg.managers != "admin" {
        cfg.managers = "staff".into();
    }
    cfg.list.rows_per_image = cfg.list.rows_per_image.clamp(1, 200);
    cfg.pace.max_per_run = cfg.pace.max_per_run.clamp(1, 1000);
    cfg
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Override {
    pub days: Option<u32>,
    pub min_messages: Option<u32>,
    pub newcomer_days: Option<u32>,
    pub exempt: Option<Vec<String>>,
}
pub async fn load_override(ctx: &PluginContext, group: &str) -> Override {
    match ctx.kv_get(&format!("override:{group}")).await {
        Ok(Some(v)) => serde_json::from_value(v).unwrap_or_default(),
        _ => Override::default(),
    }
}
pub async fn save_override(
    ctx: &PluginContext,
    group: &str,
    value: &Override,
) -> Result<(), String> {
    ctx.kv_set(&format!("override:{group}"), json!(value))
        .await
        .map_err(|e| e.to_string())
}

#[derive(Clone, Debug)]
pub struct EffectiveRule {
    pub days: u32,
    pub min_messages: u32,
    pub newcomer_days: u32,
    pub protect_titled: bool,
    pub protect_level: u32,
    pub exempt: Vec<String>,
}
impl EffectiveRule {
    pub fn cutoff(&self, now: i64) -> i64 {
        now - self.days as i64 * DAY
    }
    pub fn describe(&self) -> String {
        let mut s = if self.min_messages > 1 {
            format!("{} 天里说不到 {} 句", self.days, self.min_messages)
        } else {
            format!("{} 天没说话", self.days)
        };
        if self.newcomer_days > 0 && self.newcomer_days < self.days {
            s.push_str(&format!("，或进群 {} 天一句没说", self.newcomer_days));
        }
        s
    }
}

pub async fn rule_for(ctx: &PluginContext, cfg: &Config, group: &str) -> EffectiveRule {
    let over = load_override(ctx, group).await;
    let own = cfg.groups.get(group).cloned().unwrap_or_default();
    let mut exempt = cfg.exempt.clone();
    for list in [own.exempt.as_ref(), over.exempt.as_ref()]
        .into_iter()
        .flatten()
    {
        for id in list {
            if !exempt.contains(id) {
                exempt.push(id.clone());
            }
        }
    }
    EffectiveRule {
        days: over.days.or(own.days).unwrap_or(cfg.days),
        min_messages: over
            .min_messages
            .or(own.min_messages)
            .unwrap_or(cfg.min_messages),
        newcomer_days: over
            .newcomer_days
            .or(own.newcomer_days)
            .unwrap_or(cfg.newcomer_days),
        protect_titled: cfg.protect_titled,
        protect_level: cfg.protect_level,
        exempt,
    }
}

// ==================== 名单与判定 ====================

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Entry {
    pub no: u32,
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nick: String,
    pub joined: i64,
    pub last: i64,
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub kind: String,
    pub said: u32,
    pub level: u32,
    pub title: String,
    pub warned: i64,
    #[serde(default)]
    pub verify_failed: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub avatar: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Scan {
    pub group: String,
    #[serde(default)]
    pub group_name: String,
    pub at: i64,
    pub days: u32,
    pub min_messages: u32,
    #[serde(default)]
    pub newcomer_days: u32,
    #[serde(default)]
    pub rule_text: String,
    pub total: usize,
    pub entries: Vec<Entry>,
    pub unsure: Vec<Entry>,
    pub newcomers: usize,
    pub protected: Vec<(String, usize)>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub heard_from: i64,
    #[serde(default)]
    pub can_kick: bool,
    #[serde(default)]
    pub verification_records: usize,
}
impl Scan {
    pub fn numbered(&self, no: u32) -> Option<&Entry> {
        self.entries.iter().find(|e| e.no == no)
    }
    pub fn fresh(&self, now: i64) -> bool {
        now - self.at < DAY
    }
}

#[derive(Clone, Debug)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub nick: String,
    pub role: Role,
    pub known_role: bool,
    pub joined: i64,
    pub spoke: Option<i64>,
    pub level: u32,
    pub title: String,
    pub avatar: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Owner,
    Admin,
    Member,
}
impl Role {
    pub fn parse(s: &str) -> Self {
        let l = s.to_ascii_lowercase();
        if l.contains("owner") {
            Self::Owner
        } else if l.contains("admin") {
            Self::Admin
        } else {
            Self::Member
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Owner => "群主",
            Self::Admin => "管理员",
            Self::Member => "成员",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Shield {
    Myself,
    Staff,
    Keeper,
    Exempt,
    Titled,
    Level,
}
impl Shield {
    pub fn label(self) -> &'static str {
        match self {
            Self::Myself => "机器人自己",
            Self::Staff => "群主与管理员",
            Self::Keeper => "号主与机器人管理员",
            Self::Exempt => "豁免名单",
            Self::Titled => "有群头衔",
            Self::Level => "群等级够高",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Never,
    Silent,
    Quiet,
}
impl Kind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Silent => "silent",
            Self::Quiet => "quiet",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Never => "进群后没说过话",
            Self::Silent => "很久没说话",
            Self::Quiet => "说得太少",
        }
    }
}
impl From<Kind> for String {
    fn from(k: Kind) -> Self {
        k.code().to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Missing,
    Stale,
    Trusted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Active,
    Protected(Shield),
    Newcomer,
    Lurking { since: i64, kind: Kind },
    Unsure { since: i64 },
}

#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub last: i64,
    pub count: u32,
}

pub struct Basis<'a> {
    pub now: i64,
    pub rule: &'a EffectiveRule,
    pub trust: Trust,
    pub heard_from: i64,
    pub me: &'a str,
    pub keepers: &'a [String],
}

pub fn trust_level(members: &[Member], seen: &HashMap<String, Seen>, now: i64) -> Trust {
    let given: Vec<&Member> = members.iter().filter(|m| m.spoke.is_some()).collect();
    if given.is_empty() {
        return Trust::Missing;
    }
    let mut checked = 0;
    let mut agreed = 0;
    for member in &given {
        let Some(s) = seen.get(&member.id).filter(|s| s.last >= now - 3 * DAY) else {
            continue;
        };
        checked += 1;
        if member.spoke.unwrap_or(0) >= s.last - 2 * DAY {
            agreed += 1;
        }
    }
    if checked >= 5 {
        return if agreed * 5 >= checked * 4 {
            Trust::Trusted
        } else {
            Trust::Stale
        };
    }
    let zeros = given.iter().filter(|m| m.spoke == Some(0)).count();
    if given.len() >= 10 && zeros * 20 >= given.len() * 19 {
        return Trust::Stale;
    }
    Trust::Trusted
}

pub fn heard_from(spans: &[(i64, i64)], floor: i64, now: i64, tolerance: i64) -> i64 {
    let mut cursor = now;
    for &(start, end) in spans.iter().rev() {
        if end < floor {
            break;
        }
        if end + tolerance < cursor {
            return cursor.max(floor);
        }
        cursor = cursor.min(start);
        if cursor <= floor {
            return floor;
        }
    }
    cursor.max(floor)
}

pub fn judge(member: &Member, seen: Option<&Seen>, basis: &Basis) -> Verdict {
    if member.id == basis.me {
        return Verdict::Protected(Shield::Myself);
    }
    if member.role != Role::Member {
        return Verdict::Protected(Shield::Staff);
    }
    if basis.keepers.iter().any(|k| k == &member.id) {
        return Verdict::Protected(Shield::Keeper);
    }
    if basis.rule.exempt.iter().any(|e| e == &member.id) {
        return Verdict::Protected(Shield::Exempt);
    }
    if basis.rule.protect_titled && !member.title.trim().is_empty() {
        return Verdict::Protected(Shield::Titled);
    }
    if basis.rule.protect_level > 0 && member.level >= basis.rule.protect_level {
        return Verdict::Protected(Shield::Level);
    }
    let rule = basis.rule;
    let now = basis.now;
    let cutoff = rule.cutoff(now);
    let trusted = basis.trust == Trust::Trusted;
    let last_db = seen.map_or(0, |s| s.last);
    let last_qq = if trusted {
        member.spoke.unwrap_or(0)
    } else {
        0
    };
    let last = last_db.max(last_qq);
    let heard_since = |at: i64| trusted || basis.heard_from <= at;
    if last >= cutoff {
        if rule.min_messages > 1 && member.joined <= cutoff && basis.heard_from <= cutoff {
            let said = seen.map_or(0, |s| s.count);
            if said < rule.min_messages {
                return Verdict::Lurking {
                    since: last,
                    kind: Kind::Quiet,
                };
            }
        }
        return Verdict::Active;
    }
    let joined = member.joined;
    let never = last == 0 || (joined > 0 && last < joined);
    if joined > cutoff {
        let newcomer = rule.newcomer_days as i64 * DAY;
        if rule.newcomer_days == 0 || now - joined < newcomer {
            return Verdict::Newcomer;
        }
        return if heard_since(joined) {
            Verdict::Lurking {
                since: joined,
                kind: Kind::Never,
            }
        } else {
            Verdict::Unsure {
                since: basis.heard_from.max(last),
            }
        };
    }
    if !heard_since(cutoff) {
        return Verdict::Unsure {
            since: basis.heard_from.max(last),
        };
    }
    let never_known = never && joined > 0 && heard_since(joined);
    if never_known {
        return Verdict::Lurking {
            since: joined,
            kind: Kind::Never,
        };
    }
    let floor = if trusted {
        0
    } else {
        basis.heard_from.min(cutoff)
    };
    Verdict::Lurking {
        since: last.max(joined).max(floor),
        kind: Kind::Silent,
    }
}

fn visible(name: &str) -> bool {
    name.chars().any(|c| !c.is_whitespace() && !c.is_control() && !matches!(c, '\u{115F}' | '\u{1160}' | '\u{3164}' | '\u{FFA0}' | '\u{2800}' | '\u{FEFF}' | '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{206F}' | '\u{202A}'..='\u{202E}'))
}

fn ms_to_sec(v: &Value) -> Option<i64> {
    v.as_i64()
        .map(|ms| {
            if ms > 1_000_000_000_000 {
                ms / 1000
            } else {
                ms
            }
        })
        .filter(|s| *s > 0)
}

pub fn member_from_row(row: &Value) -> Option<Member> {
    let user = row.get("user")?;
    let id = match user.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return None,
    };
    if id.trim().is_empty() {
        return None;
    }
    let user_name = user
        .get("name")
        .or_else(|| user.get("nick"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let card = row
        .get("nick")
        .or_else(|| row.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| visible(s))
        .map(str::to_string);
    let nick = if visible(&user_name) {
        user_name.clone()
    } else {
        String::new()
    };
    let name = card
        .clone()
        .or_else(|| visible(&user_name).then(|| user_name.clone()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.clone());
    let mut role = Role::Member;
    let mut any_role_text = false;
    if let Some(roles) = row.get("roles").and_then(Value::as_array) {
        for r in roles {
            let text = r
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| r.get("name").and_then(Value::as_str))
                .or_else(|| r.as_str())
                .unwrap_or("");
            if !text.is_empty() {
                any_role_text = true;
                let parsed = Role::parse(text);
                if parsed != Role::Member {
                    role = parsed;
                    break;
                }
            }
        }
    }
    let known_role = role != Role::Member || any_role_text;
    let joined = row.get("joined_at").and_then(ms_to_sec).unwrap_or(0);
    let spoke = match row.get("last_sent_at") {
        Some(Value::Null) | None => None,
        Some(v) => Some(
            v.as_i64()
                .map(|ms| {
                    if ms > 1_000_000_000_000 {
                        ms / 1000
                    } else {
                        ms
                    }
                })
                .unwrap_or(0)
                .max(0),
        ),
    };
    let level = row.get("level").and_then(Value::as_u64).unwrap_or(0) as u32;
    let title = row
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let avatar = row
        .get("avatar")
        .or_else(|| user.get("avatar"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    Some(Member {
        id,
        name,
        nick: if card.is_some() { nick } else { String::new() },
        role,
        known_role,
        joined,
        spoke,
        level,
        title,
        avatar,
    })
}

#[derive(Default)]
struct Cache {
    group_names: HashMap<String, (String, i64)>,
    ticks: HashSet<String>,
    avatars_loaded: HashMap<String, (String, i64)>,
}
static CACHE: LazyLock<std::sync::Mutex<Cache>> =
    LazyLock::new(|| std::sync::Mutex::new(Cache::default()));

pub async fn satori_call(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    method: &str,
    args: Value,
    timeout_ms: u64,
) -> Result<Value, acumen_proto::ProtoError> {
    let mut params = json!({"method": method, "params": args});
    if !login_id.is_empty() {
        params["login_id"] = json!(login_id);
    }
    if !platform.is_empty() {
        params["platform"] = json!(platform);
    }
    let v = ctx.call_timeout("satori_api", params, timeout_ms).await?;
    Ok(v.get("result").cloned().unwrap_or(Value::Null))
}

pub async fn active_account(
    ctx: &PluginContext,
    group: &str,
    event_login: Option<&str>,
    event_platform: Option<&str>,
) -> Option<(String, String)> {
    if let Ok(Some(Value::String(raw))) = ctx.kv_get(&format!("account:{group}")).await {
        if let Some((login, platform)) = raw.split_once('|') {
            if !login.is_empty() {
                return Some((login.to_string(), platform.to_string()));
            }
        }
    }
    if let (Some(login), Some(platform)) = (
        event_login.filter(|s| !s.is_empty()),
        event_platform.filter(|s| !s.is_empty()),
    ) {
        return Some((login.to_string(), platform.to_string()));
    }
    if let Ok(v) = ctx.call("satori_logins", json!({})).await {
        if let Some(list) = v.get("connections").and_then(Value::as_array) {
            for c in list {
                if c.get("online").and_then(Value::as_bool) == Some(true)
                    || c.get("events_live").and_then(Value::as_bool) == Some(true)
                {
                    let login = c.get("login_id").and_then(Value::as_str).unwrap_or("");
                    let platform = c.get("platform").and_then(Value::as_str).unwrap_or("");
                    if !login.is_empty() {
                        return Some((login.to_string(), platform.to_string()));
                    }
                }
            }
        }
    }
    None
}

pub async fn remember_account(ctx: &PluginContext, group: &str, login_id: &str, platform: &str) {
    let _ = ctx
        .kv_set(
            &format!("account:{group}"),
            json!(format!("{login_id}|{platform}")),
        )
        .await;
}

pub async fn ensure_tick(ctx: &PluginContext, login_id: &str, platform: &str) {
    if login_id.is_empty() || platform.is_empty() {
        return;
    }
    let key = format!("tick|{login_id}|{platform}");
    if CACHE.lock().unwrap().ticks.contains(&key) {
        return;
    }
    let safe: String = login_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let res = ctx
        .call(
            "schedule_set",
            json!({
                "id": format!("tick-{safe}"), "every_seconds": 60,
                "channel_id": "__acumen_tick__", "target_type": "group",
                "platform": platform, "login_id": login_id,
                "payload": {"kind": "lurker_tick"},
            }),
        )
        .await;
    if res.is_ok() {
        CACHE.lock().unwrap().ticks.insert(key);
    }
}

pub async fn register_existing_ticks(ctx: &PluginContext) {
    if let Ok(v) = ctx.call("satori_logins", json!({})).await {
        if let Some(list) = v.get("connections").and_then(Value::as_array) {
            for c in list {
                let login = c.get("login_id").and_then(Value::as_str).unwrap_or("");
                let platform = c.get("platform").and_then(Value::as_str).unwrap_or("");
                ensure_tick(ctx, login, platform).await;
            }
        }
    }
}

async fn group_name(ctx: &PluginContext, login_id: &str, platform: &str, group: &str) -> String {
    let now = now_secs();
    if let Some((name, at)) = CACHE.lock().unwrap().group_names.get(group).cloned() {
        if now - at < 600 {
            return name;
        }
    }
    if let Ok(v) = satori_call(
        ctx,
        login_id,
        platform,
        "guild.get",
        json!({"guild_id": group}),
        1800,
    )
    .await
    {
        let obj = v.get("data").unwrap_or(&v);
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !name.is_empty() {
            CACHE
                .lock()
                .unwrap()
                .group_names
                .insert(group.to_string(), (name.clone(), now));
            return name;
        }
    }
    group.to_string()
}

fn parse_members_page(value: &Value) -> (Vec<Member>, Option<String>) {
    let list = value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .or_else(|| value.as_array().cloned())
        .unwrap_or_default();
    let next = value
        .get("next")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            value
                .get("data")
                .and_then(|d| d.get("next"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });
    let data = if let Some(obj) = value.get("data").and_then(Value::as_object) {
        obj.get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    } else if value.get("data").and_then(Value::as_array).is_some() || value.as_array().is_some() {
        list
    } else {
        Vec::new()
    };
    let next = next.or_else(|| {
        value
            .pointer("/data/next")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    });
    (data.iter().filter_map(member_from_row).collect(), next)
}

pub async fn fetch_members(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    refresh: bool,
) -> Result<Vec<Member>, String> {
    let mut out: Vec<Member> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut next: Option<String> = None;
    for page in 0..40 {
        let mut body = json!({"guild_id": group});
        if let Some(n) = &next {
            body["next"] = json!(n);
        }
        if page == 0 && refresh {
            body["refresh"] = json!(true);
        }
        let value = satori_call(ctx, login_id, platform, "guild.member.list", body, 20_000)
            .await
            .map_err(|e| format!("群成员名单读不出来：{e}"))?;
        let (members, cursor) = parse_members_page(&value);
        for m in members {
            if seen.insert(m.id.clone()) {
                out.push(m);
            }
        }
        match cursor {
            Some(c) => next = Some(c),
            None => return Ok(out),
        }
    }
    Err("群成员名单超过 40 页，没读完，这次先不判".into())
}

pub async fn member_get(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    user_id: &str,
) -> Option<Member> {
    let v = satori_call(
        ctx,
        login_id,
        platform,
        "guild.member.get",
        json!({"guild_id": group, "user_id": user_id}),
        5000,
    )
    .await
    .ok()?;
    let obj = v.get("member").unwrap_or(&v);
    let member = member_from_row(obj);
    if member.is_some() {
        return member;
    }
    // guild.member.get 可能只返回 user/roles，没有 user 包装
    if let Some(user) = obj.get("user") {
        let mut row = obj.clone();
        if row.get("nick").is_none() {
            row["nick"] = json!(user.get("name").cloned().unwrap_or(Value::Null));
        }
        return member_from_row(&row);
    }
    None
}

async fn watch_spans(ctx: &PluginContext, now: i64) -> Vec<(i64, i64)> {
    let mut spans: Vec<(i64, i64)> = match ctx.kv_get("watch_spans").await {
        Ok(Some(Value::Array(items))) => items
            .iter()
            .filter_map(|v| {
                let a = v.as_array()?;
                Some((a.first()?.as_i64()?, a.get(1)?.as_i64()?))
            })
            .collect(),
        _ => Vec::new(),
    };
    spans.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (s, e) in spans {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged.retain(|(_, e)| *e >= now - 400 * DAY);
    merged
}

pub async fn watch_tick(ctx: &PluginContext) {
    let now = now_secs();
    let mut spans: Vec<(i64, i64)> = match ctx.kv_get("watch_spans").await {
        Ok(Some(Value::Array(items))) => items
            .iter()
            .filter_map(|v| {
                let a = v.as_array()?;
                Some((a.first()?.as_i64()?, a.get(1)?.as_i64()?))
            })
            .collect(),
        _ => Vec::new(),
    };
    match spans.last_mut() {
        Some(last) if now - last.1 <= 20 * 60 => last.1 = now,
        _ => spans.push((now, now)),
    }
    spans.retain(|(_, e)| *e >= now - 400 * DAY);
    if spans.len() > 2000 {
        let drop = spans.len() - 2000;
        spans.drain(..drop);
    }
    let val: Vec<Value> = spans.iter().map(|(s, e)| json!([s, e])).collect();
    let _ = ctx.kv_set("watch_spans", Value::Array(val)).await;
}

pub async fn load_scan(ctx: &PluginContext, group: &str) -> Option<Scan> {
    match ctx.kv_get(&format!("scan:{group}")).await {
        Ok(Some(v)) => serde_json::from_value(v).ok(),
        _ => None,
    }
}
pub async fn save_scan(ctx: &PluginContext, scan: &Scan) {
    let _ = ctx
        .kv_set(&format!("scan:{}", scan.group), json!(scan))
        .await;
    let mut index: Vec<String> = match ctx.kv_get("scan_index").await {
        Ok(Some(Value::Array(a))) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    if !index.contains(&scan.group) {
        index.push(scan.group.clone());
    }
    let _ = ctx.kv_set("scan_index", json!(index)).await;
}
pub async fn recent_scans(ctx: &PluginContext) -> Vec<Scan> {
    let index: Vec<String> = match ctx.kv_get("scan_index").await {
        Ok(Some(Value::Array(a))) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for g in index {
        if let Some(s) = load_scan(ctx, &g).await {
            out.push(s);
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.at));
    out
}

fn warned_map(book: &Value, group: &str, now: i64) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    if let Some(groups) = book.get("groups").and_then(Value::as_object) {
        if let Some(people) = groups.get(group).and_then(Value::as_object) {
            for (id, at) in people {
                if let Some(ts) = at.as_i64() {
                    if now - ts < 30 * DAY {
                        out.insert(id.clone(), ts);
                    }
                }
            }
        }
    }
    out
}

pub async fn verification_marks(
    ctx: &PluginContext,
    group: &str,
    self_id: &str,
) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    let res = ctx
        .service_call_with_timeout(
            "welcome_records",
            "marks",
            json!({"group": group, "self_id": self_id}),
            1200,
        )
        .await;
    if let Ok(v) = res {
        if let Some(marks) = v.get("marks").and_then(Value::as_object) {
            for (id, ts) in marks {
                if let Some(t) = ts.as_i64() {
                    out.insert(id.clone(), t);
                }
            }
        }
    }
    out
}

pub async fn scan_group(
    ctx: &PluginContext,
    cfg: &Config,
    group: &str,
    event_login: Option<&str>,
    event_platform: Option<&str>,
    days_override: Option<u32>,
) -> Result<Scan, String> {
    let account = active_account(ctx, group, event_login, event_platform)
        .await
        .ok_or_else(|| "还没连上账号，等机器人连上再来".to_string())?;
    let (login_id, platform) = account;
    if event_login.is_some() {
        remember_account(ctx, group, &login_id, &platform).await;
    }
    let rule = rule_for(ctx, cfg, group).await;
    let mut days = rule.days;
    if let Some(d) = days_override {
        days = d.clamp(1, 3650);
    }
    let eff_rule = EffectiveRule {
        days,
        ..rule.clone()
    };
    let now = now_secs();
    let cutoff = eff_rule.cutoff(now);
    let mut members = fetch_members(ctx, &login_id, &platform, group, true).await?;
    if members.is_empty() {
        return Err("群成员名单是空的，实现端可能还没准备好，过一会儿再试".into());
    }
    // 机器人自己不在成员列表时用 member.get 查询身份，判断能否移出
    let self_id = self_id_of_group(&login_id).unwrap_or_default();
    let mut can_kick = members
        .iter()
        .find(|m| !self_id.is_empty() && m.id == self_id)
        .is_some_and(|m| m.role != Role::Member);
    if !can_kick && !self_id.is_empty() {
        if let Some(me) = member_get(ctx, &login_id, &platform, group, &self_id).await {
            can_kick = me.role != Role::Member;
            if !members.iter().any(|m| m.id == self_id) {
                members.push(me);
            }
        }
    }
    let since = cutoff.min(if eff_rule.newcomer_days > 0 {
        now - eff_rule.newcomer_days as i64 * DAY
    } else {
        cutoff
    });
    let mut seen_map: HashMap<String, Seen> = HashMap::new();
    let until = now + 1;
    let mut slots: Vec<i64> = Vec::new();
    if let Ok(v) = ctx
        .activity_query(json!({
            "group_id": group, "since": since.max(0), "until": until,
            "slots": true, "login_id": login_id, "self_id": self_id,
        }))
        .await
    {
        if let Some(arr) = v.get("activity").and_then(Value::as_array) {
            for item in arr {
                if let Some(uid) = item.get("user_id").and_then(Value::as_str) {
                    seen_map.insert(
                        uid.to_string(),
                        Seen {
                            last: item.get("last").and_then(Value::as_i64).unwrap_or(0),
                            count: item.get("count").and_then(Value::as_u64).unwrap_or(0) as u32,
                        },
                    );
                }
            }
        }
        if let Some(arr) = v.get("slots").and_then(Value::as_array) {
            slots = arr.iter().filter_map(Value::as_i64).collect();
        }
    }
    let trust = trust_level(&members, &seen_map, now);
    let mut spans = watch_spans(ctx, now).await;
    spans.extend(slots.iter().map(|s| (*s, *s + 600)));
    spans.sort_unstable();
    let mut merged_spans: Vec<(i64, i64)> = Vec::new();
    for (s, e) in spans {
        match merged_spans.last_mut() {
            Some(last) if s - last.1 <= 3 * 3600 => last.1 = last.1.max(e),
            _ => merged_spans.push((s, e)),
        }
    }
    // floor：最早有记录的时刻与机器人进群时刻取晚
    let mine_joined = members
        .iter()
        .find(|m| m.id == self_id)
        .map(|m| m.joined)
        .unwrap_or(0);
    let first_slot = merged_spans.first().map(|(s, _)| *s).unwrap_or(now);
    let floor = first_slot.max(mine_joined).min(now).max(0);
    let heard_from = heard_from_fn(&merged_spans, floor, now, 20 * 60);
    let keepers = cfg.admins.clone();
    let basis = Basis {
        now,
        rule: &eff_rule,
        trust,
        heard_from,
        me: &self_id,
        keepers: &keepers,
    };
    let book = ctx
        .kv_get("warnings")
        .await
        .ok()
        .flatten()
        .unwrap_or(json!({}));
    let warned = warned_map(&book, group, now);
    let verify_marks = verification_marks(ctx, group, &self_id).await;
    let verification_records = members
        .iter()
        .filter(|m| verify_marks.contains_key(&m.id))
        .count();
    let mut entries: Vec<Entry> = Vec::new();
    let mut unsure: Vec<Entry> = Vec::new();
    let mut newcomers = 0usize;
    let mut protected: BTreeMap<Shield, usize> = BTreeMap::new();
    for m in &members {
        let seen = seen_map.get(&m.id);
        let last = seen.map_or(0, |s| s.last).max(if trust == Trust::Trusted {
            m.spoke.unwrap_or(0)
        } else {
            0
        });
        let row = |since: i64, kind: &str| Entry {
            no: 0,
            id: m.id.clone(),
            name: m.name.clone(),
            nick: m.nick.clone(),
            joined: m.joined,
            last,
            since,
            kind: kind.to_string(),
            said: seen.map_or(0, |s| s.count),
            level: m.level,
            title: m.title.clone(),
            warned: warned.get(&m.id).copied().unwrap_or(0),
            verify_failed: verify_marks.get(&m.id).copied().unwrap_or(0),
            avatar: m.avatar.clone(),
        };
        match judge(m, seen, &basis) {
            Verdict::Active => {}
            Verdict::Protected(shield) => *protected.entry(shield).or_default() += 1,
            Verdict::Newcomer => newcomers += 1,
            Verdict::Lurking { since, kind } => entries.push(row(since, kind.code())),
            Verdict::Unsure { since } => unsure.push(row(since, "unsure")),
        }
    }
    entries.sort_by(|a, b| {
        ((a.kind == "quiet"), a.since, &a.id).cmp(&((b.kind == "quiet"), b.since, &b.id))
    });
    for (i, e) in entries.iter_mut().enumerate() {
        e.no = i as u32 + 1;
    }
    unsure.sort_by(|a, b| (a.last, a.joined, &a.id).cmp(&(b.last, b.joined, &b.id)));
    let gname = group_name(ctx, &login_id, &platform, group).await;
    let scan = Scan {
        group: group.to_string(),
        group_name: gname,
        at: now,
        days,
        min_messages: eff_rule.min_messages,
        newcomer_days: eff_rule.newcomer_days,
        rule_text: eff_rule.describe(),
        total: members.len(),
        entries,
        unsure,
        newcomers,
        protected: protected
            .into_iter()
            .map(|(s, n)| (s.label().to_string(), n))
            .collect(),
        source: match trust {
            Trust::Missing => "missing",
            Trust::Stale => "stale",
            Trust::Trusted => "trusted",
        }
        .into(),
        heard_from,
        can_kick,
        verification_records,
    };
    save_scan(ctx, &scan).await;
    Ok(scan)
}

fn self_id_of_group(login_id: &str) -> Option<String> {
    login_id
        .split_once(':')
        .map(|(_, id)| id.to_string())
        .filter(|s| !s.is_empty())
}

fn heard_from_fn(spans: &[(i64, i64)], floor: i64, now: i64, tolerance: i64) -> i64 {
    heard_from(spans, floor, now, tolerance)
}

pub fn source_note(scan: &Scan) -> Option<String> {
    match scan.source.as_str() {
        "trusted" => None,
        _ if scan.unsure.is_empty() => None,
        "stale" => Some(format!(
            "平台给的最后发言时间像是旧的，没拿它下结论；机器人自己的记录从 {} 起才没断过，那之前说没说过话不知道，所以 {} 人列在「待观察」，不编号、不会被移出。过几天记录够长了再查。",
            crate::core::date_text(scan.heard_from),
            scan.unsure.len()
        )),
        _ => Some(format!(
            "平台端没给最后发言时间，只能看机器人收到的消息；记录从 {} 起才没断过，那之前说没说过话不知道，所以 {} 人列在「待观察」，不编号、不会被移出。",
            crate::core::date_text(scan.heard_from),
            scan.unsure.len()
        )),
    }
}

pub fn date_text(at: i64) -> String {
    use chrono::{Datelike, TimeZone};
    let tz = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    tz.timestamp_opt(at, 0)
        .single()
        .map_or_else(String::new, |t| {
            let year = chrono::Utc::now().with_timezone(&tz).year();
            if t.year() == year {
                t.format("%-m 月 %-d 日").to_string()
            } else {
                t.format("%Y 年 %-m 月 %-d 日").to_string()
            }
        })
}

pub fn format_scan_pages(scan: &Scan, rows_per: u32) -> Vec<String> {
    let now = scan.at;
    let page_rows = (rows_per as usize).clamp(1, 200);
    let mut tail = String::new();
    if !scan.unsure.is_empty() {
        tail.push_str(&format!(
            "\n待观察（记录不全，不编号）：{} 人",
            scan.unsure.len()
        ));
    }
    if scan.newcomers > 0 {
        tail.push_str(&format!("\n新人保护：{} 人", scan.newcomers));
    }
    if !scan.protected.is_empty() {
        let text: Vec<String> = scan
            .protected
            .iter()
            .map(|(k, v)| format!("{} {}", k, v))
            .collect();
        tail.push_str(&format!("\n受保护：{}", text.join("、")));
    }
    if let Some(note) = source_note(scan) {
        tail.push_str(&format!("\n{note}"));
    }
    if !scan.can_kick {
        tail.push_str("\n机器人在本群不是管理员，只能看。");
    }
    tail.push_str(
        "\n用法：潜水 踢 1-20 先看计划，再回「潜水 确认」；潜水 提醒 1-20；潜水 豁免 <账号>。",
    );

    let mut lines_all: Vec<String> = Vec::new();
    for e in &scan.entries {
        let since_days = ((now - e.since) / DAY).max(0);
        let gone = match e.kind.as_str() {
            "never" => format!("进群 {} 天没说过话", since_days),
            "quiet" => format!("{} 天里 {} 句", scan.days, e.said),
            _ if e.last > 0 => format!("{} 天没说话（最后 {}）", since_days, date_text(e.last)),
            _ => format!("至少 {} 天没说话", since_days),
        };
        let verify = if e.verify_failed > 0 {
            "｜验证未通过（仅作复核标签）"
        } else {
            ""
        };
        lines_all.push(format!(
            "{}. {}（{}）{}{}",
            e.no, e.name, e.id, gone, verify
        ));
    }
    if scan.entries.is_empty() {
        return vec![format!(
            "潜水名单（{} 人 / 共 {} 人，{}）：\n没有符合条件的潜水成员。{}",
            scan.entries.len(),
            scan.total,
            scan.rule_text,
            tail
        )];
    }
    let chunks: Vec<&[String]> = lines_all.chunks(page_rows).collect();
    let total_pages = chunks.len();
    let mut out = Vec::with_capacity(total_pages);
    for (pi, chunk) in chunks.into_iter().enumerate() {
        let header = if total_pages <= 1 {
            format!(
                "潜水名单（{} 人 / 共 {} 人，{}）：",
                scan.entries.len(),
                scan.total,
                scan.rule_text
            )
        } else {
            format!(
                "潜水名单（第 {}/{} 页，共 {} 人 / 群 {} 人，{}）：",
                pi + 1,
                total_pages,
                scan.entries.len(),
                scan.total,
                scan.rule_text
            )
        };
        let mut msg = header;
        for line in chunk {
            msg.push('\n');
            msg.push_str(line);
        }
        if pi + 1 == total_pages {
            msg.push_str(&tail);
        }
        out.push(msg);
    }
    out
}

// ==================== 长图渲染 ====================

fn esc_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn initial_of(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".into())
}

fn part_title(e: &Entry, now: i64) -> String {
    match e.kind.as_str() {
        "quiet" => "说得太少".into(),
        "unsure" => "待观察（记录不全，不编号）".into(),
        "never" => "进群后没说过话".into(),
        _ => {
            let days = ((now - e.since) / DAY).max(0);
            if days >= 365 {
                "一年以上没说话"
            } else if days >= 180 {
                "半年以上没说话"
            } else if days >= 90 {
                "三个月以上没说话"
            } else if days >= 60 {
                "两个月以上没说话"
            } else if days >= 30 {
                "一个月以上没说话"
            } else if days >= 14 {
                "两周以上没说话"
            } else if days >= 7 {
                "一周以上没说话"
            } else {
                "不到一周没说话"
            }
            .into()
        }
    }
}

async fn avatar_base64(ctx: &PluginContext, id: &str, url: &str, platform: &str) -> Option<String> {
    let cached = ctx.data_dir().join("avatars").join(format!("{id}.jpg"));
    if let Ok(meta) = std::fs::metadata(&cached) {
        if let Ok(bytes) = std::fs::read(&cached) {
            if bytes.len() > 100
                && meta
                    .modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d.as_secs() < 7 * 86400)
            {
                use base64::Engine;
                return Some(base64::engine::general_purpose::STANDARD.encode(bytes));
            }
        }
    }
    let fetch_url = if url.starts_with("http") {
        url.to_string()
    } else if matches!(platform.to_ascii_lowercase().as_str(), "red" | "qq")
        && id.bytes().all(|b| b.is_ascii_digit())
    {
        format!("https://q1.qlogo.cn/g?b=qq&nk={id}&s=100")
    } else {
        return None;
    };
    let res = ctx.call_timeout("http_request", json!({
        "method": "GET", "url": fetch_url, "headers": {}, "max_bytes": 200_000, "response_base64": true, "timeout_ms": 4500,
    }), 6500).await.ok()?;
    let b64 = res.get("body_base64").and_then(Value::as_str)?.to_string();
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&b64)
        .ok()?;
    if bytes.len() <= 100 {
        return None;
    }
    let dir = ctx.data_dir().join("avatars");
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&cached, &bytes);
    Some(b64)
}

async fn load_avatars(ctx: &PluginContext, scan: &Scan, platform: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let list: Vec<(String, String)> = scan
        .entries
        .iter()
        .chain(scan.unsure.iter())
        .filter(|e| !e.id.is_empty())
        .take(60)
        .map(|e| (e.id.clone(), e.avatar.clone()))
        .collect();
    if list.is_empty() {
        return out;
    }
    let mut set = tokio::task::JoinSet::new();
    for (id, url) in list {
        let ctx2 = ctx.clone();
        let plat = platform.to_string();
        set.spawn(async move {
            let b64 = avatar_base64(&ctx2, &id, &url, &plat).await;
            (id, b64)
        });
    }
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(12);
    loop {
        match tokio::time::timeout_at(deadline, set.join_next()).await {
            Ok(Some(Ok((id, Some(b64))))) => {
                out.insert(id, b64);
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(_))) => {}
            Ok(None) | Err(_) => {
                set.abort_all();
                break;
            }
        }
    }
    out
}

pub async fn render_scan_images(
    ctx: &PluginContext,
    cfg: &Config,
    scan: &Scan,
    prefix: &str,
    platform: &str,
) -> Result<Vec<String>, String> {
    let per = cfg.list.rows_per_image.clamp(10, 200) as usize;
    let avatars = if cfg.list.avatars {
        load_avatars(ctx, scan, platform).await
    } else {
        HashMap::new()
    };
    let mut all: Vec<(String, Entry)> = Vec::new();
    for e in &scan.entries {
        all.push((part_title(e, scan.at), e.clone()));
    }
    for e in &scan.unsure {
        all.push(("待观察（记录不全，不编号）".into(), e.clone()));
    }
    let pages: Vec<Vec<(String, Entry)>> = if all.is_empty() {
        vec![Vec::new()]
    } else {
        all.chunks(per).map(|c| c.to_vec()).collect()
    };
    let count = pages.len();
    let mut files = Vec::new();
    for (page_idx, page_rows) in pages.into_iter().enumerate() {
        let mut sections = String::new();
        let mut last_title = String::new();
        let mut bucket: Vec<Entry> = Vec::new();
        let flush = |title: &str, rows: &mut Vec<Entry>, sections: &mut String| {
            if rows.is_empty() {
                return;
            }
            sections.push_str(&format!(
                "<div class='sec'><div class='sec-h'><span>{}</span><em>{} 人</em></div>",
                esc_html(title),
                rows.len()
            ));
            for e in rows.drain(..) {
                let face = match avatars.get(&e.id) {
                    Some(b64) => {
                        format!("<img class='av' src='data:image/jpeg;base64,{b64}' alt=''>")
                    }
                    None => format!("<span class='av'>{}</span>", esc_html(&initial_of(&e.name))),
                };
                let no = if e.no > 0 {
                    e.no.to_string()
                } else {
                    "—".into()
                };
                let gone = match e.kind.as_str() {
                    "never" => {
                        let d = ((scan.at - e.since) / DAY).max(0);
                        format!("<b>{d}</b><small>天</small>")
                    }
                    "quiet" => format!("<b>{}</b><small>句</small>", e.said),
                    "unsure" => {
                        let d = ((scan.at - e.since) / DAY).max(0);
                        format!("<b>{d}+</b><small>天</small>")
                    }
                    _ => {
                        let d = ((scan.at - e.since) / DAY).max(0);
                        format!("<b>{d}</b><small>天</small>")
                    }
                };
                let mut meta_bits = Vec::new();
                if !e.nick.is_empty() && e.nick != e.name {
                    meta_bits.push(esc_html(&e.nick));
                }
                meta_bits.push(esc_html(&e.id));
                if e.level > 0 {
                    meta_bits.push(format!("LV{}", e.level));
                }
                if !e.title.trim().is_empty() {
                    meta_bits.push(format!("「{}」", esc_html(e.title.trim())));
                }
                if e.joined > 0 {
                    meta_bits.push(format!("{}进群", esc_html(&date_text(e.joined))));
                }
                let mut flag = String::new();
                if e.verify_failed > 0 {
                    flag.push_str("<span class='tag'>验证未通过</span>");
                }
                if e.warned > 0 {
                    flag.push_str("<span class='tag'>提醒过</span>");
                }
                let last_line = match e.kind.as_str() {
                    "never" => format!("{flag}<span class='tag'>进群后没说过话</span>"),
                    "unsure" if e.last > 0 => format!(
                        "{flag}<span class='tag'>记录不全</span> 见过 {}",
                        esc_html(&date_text(e.last))
                    ),
                    "unsure" => format!("{flag}<span class='tag'>记录不全</span> 没见过他说话"),
                    _ if e.last > 0 => format!("{flag}最后 {}", esc_html(&date_text(e.last))),
                    _ => format!("{flag}没有发言记录"),
                };
                sections.push_str(&format!(
                    "<div class='row{}'><span class='no'>{}</span>{}<div class='who'><div class='name'>{}</div><div class='meta'>{}</div></div><div class='when'><div class='gone'>{}</div><div class='meta'>{}</div></div></div>",
                    if e.no == 0 { " unsure" } else { "" }, no, face, esc_html(&e.name), meta_bits.join(" · "), gone, last_line
                ));
            }
            sections.push_str("</div>");
        };
        for (title, e) in page_rows {
            if title != last_title {
                flush(&last_title, &mut bucket, &mut sections);
                last_title = title;
            }
            bucket.push(e);
        }
        flush(&last_title, &mut bucket, &mut sections);
        if all.is_empty() && page_idx == 0 {
            sections.push_str("<div class='empty'>没有符合条件的潜水成员。</div>");
        }
        let tally = {
            let never = scan.entries.iter().filter(|e| e.kind == "never").count();
            let quiet = scan.entries.iter().filter(|e| e.kind == "quiet").count();
            let silent = scan.entries.len().saturating_sub(never + quiet);
            let mut parts = Vec::new();
            for (label, n) in [
                ("很久没说话", silent),
                ("进群后没说过话", never),
                ("说得太少", quiet),
                ("待观察", scan.unsure.len()),
            ] {
                if n > 0 {
                    parts.push(format!("<span>{label}<b>{n}</b></span>"));
                }
            }
            parts.join("")
        };
        let head = if page_idx == 0 {
            format!(
                "<div class='eyebrow'><span>潜水名单 · INACTIVE</span><em>{}</em></div><div class='title'>{}</div><div class='sub'>全群 <b>{}</b> 人，按「{}」查到 <b>{}</b> 人{}</div><div class='tally'>{}</div>",
                esc_html(&stamp(scan.at)),
                esc_html(&scan.group_name),
                scan.total,
                esc_html(&scan.rule_text),
                scan.entries.len(),
                if scan.entries.is_empty() {
                    "，没有要清理的"
                } else {
                    ""
                },
                tally
            )
        } else {
            format!(
                "<div class='eyebrow'><span>潜水名单 · 第 {}/{} 张</span><em>{}</em></div><div class='title'>{}</div>",
                page_idx + 1,
                count,
                esc_html(&stamp(scan.at)),
                esc_html(&scan.group_name)
            )
        };
        let foot = if page_idx + 1 == count {
            let mut kept: Vec<String> = scan
                .protected
                .iter()
                .map(|(l, n)| format!("{} {n}", esc_html(l)))
                .collect();
            if scan.newcomers > 0 {
                kept.push(format!(
                    "进群不满 {} 天的新人 {}",
                    scan.days, scan.newcomers
                ));
            }
            let mut f = String::from("<div class='foot'>");
            if !kept.is_empty() {
                f.push_str(&format!("<p><b>不在名单上的：</b>{}</p>", kept.join(" · ")));
            }
            if scan.entries.is_empty() {
                f.push_str("<p>没有要清理的人。</p>");
            } else if !scan.can_kick {
                f.push_str("<p>机器人在这个群里不是管理员，只能看，移不出人。</p>");
            } else {
                f.push_str(&format!("<p><b>怎么移出：</b>发「{}潜水 踢 1-{}」，也可「{}潜水 踢 全部 除 3 7」；先打个招呼：「{}潜水 提醒 1-{}」。</p>", esc_html(prefix), scan.entries.len(), esc_html(prefix), esc_html(prefix), scan.entries.len()));
                f.push_str("<p>序号 24 小时内有效；移出前会再核一遍，期间冒过泡的自动留下。</p>");
            }
            if let Some(note) = source_note(scan) {
                f.push_str(&format!("<p class='note'>{}</p>", esc_html(&note)));
            }
            f.push_str("</div>");
            f
        } else {
            String::new()
        };
        let height = (260 + page_rows_len(&sections) * 64 + 120).clamp(420, 12000);
        let rel = format!("out/lurker-{}-{}.jpg", scan.group, page_idx);
        let html = card_html(&head, &sections, &foot);
        let shot = ctx
            .screenshot_html_full(&html, 720, 400, 15000, 2.0, "jpeg", 90, &rel, 25_000)
            .await
            .map_err(|e| e.message)?;
        let raw = shot
            .get("raw_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let _ = height;
        if raw.is_empty() {
            return Err("截图失败".into());
        }
        // 转存到稳定文件名，避免下一张覆盖
        let src = ctx.data_dir().join(&raw);
        let dest_rel = format!("out/lurker-{}-{}-{}.jpg", scan.group, scan.at, page_idx);
        let dest = ctx.data_dir().join(&dest_rel);
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::rename(&src, &dest).map_err(|e| format!("保存名单图失败：{e}"))?;
        files.push(dest_rel);
    }
    Ok(files)
}

fn page_rows_len(sections: &str) -> usize {
    sections.matches("<div class='row").count()
}

fn stamp(at: i64) -> String {
    use chrono::TimeZone;
    chrono::FixedOffset::east_opt(8 * 3600)
        .unwrap()
        .timestamp_opt(at, 0)
        .single()
        .map(|t| t.format("%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn card_html(head: &str, sections: &str, foot: &str) -> String {
    format!(
        "<!doctype html><html lang='zh-CN'><head><meta charset='utf-8'><meta name='viewport' content='width=device-width,initial-scale=1'><style>\
        *{{box-sizing:border-box}}html,body{{margin:0;background:#0f1316;color:#E8EEF2;font-family:'Noto Sans CJK SC','Noto Sans SC',sans-serif;}}\
        .card{{width:720px;padding:34px 36px 28px;background:radial-gradient(120% 100% at 100% 0%,rgba(110,170,150,.16),transparent 55%),linear-gradient(150deg,#1b2126,#12171b);}}\
        .eyebrow{{display:flex;justify-content:space-between;font-size:12px;letter-spacing:.12em;color:#8fb3c4;font-weight:700}}.eyebrow em{{font-style:normal;color:#7d8d99;letter-spacing:.04em}}\
        .title{{font-size:31px;font-weight:800;margin-top:8px;letter-spacing:-.02em}}.sub{{font-size:14px;color:#9fb0bd;margin-top:8px}}.sub b{{color:#fff}}\
        .tally{{display:flex;flex-wrap:wrap;gap:8px;margin-top:14px}}.tally span{{font-size:12px;padding:4px 10px;border-radius:999px;background:rgba(255,255,255,.08);color:#c5d3dc}}.tally b{{color:#9fe4cc;margin-left:5px}}\
        .sec{{margin-top:20px}}.sec-h{{display:flex;justify-content:space-between;align-items:center;border-bottom:1px solid rgba(255,255,255,.12);padding-bottom:7px;margin-bottom:9px}}\
        .sec-h span{{font-size:17px;font-weight:750;color:#dcebf2}}.sec-h em{{font-style:normal;font-size:12px;color:#8ea2b2}}\
        .row{{display:flex;align-items:center;gap:12px;background:rgba(255,255,255,.045);border:1px solid rgba(255,255,255,.08);border-radius:14px;padding:9px 13px;margin-bottom:7px}}\
        .row.unsure{{opacity:.78;border-style:dashed}}.no{{width:30px;text-align:center;font-weight:800;font-size:16px;color:#9fe4cc;flex:none}}\
        .av{{width:38px;height:38px;border-radius:50%;object-fit:cover;display:flex;align-items:center;justify-content:center;background:#26343d;color:#dce8f2;font-weight:750;font-size:16px;flex:none}}\
        .who{{flex:1;min-width:0}}.name{{font-size:15px;font-weight:750;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .meta{{font-size:11.5px;color:#90a2b0;margin-top:2px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
        .when{{text-align:right;flex:none}}.gone{{font-size:13px;color:#d6e4ec;font-weight:750;white-space:nowrap}}.gone b{{font-size:17px}}.gone small{{font-weight:600;margin-left:1px}}\
        .tag{{display:inline-block;font-size:10px;padding:1px 6px;border-radius:999px;background:rgba(159,228,204,.16);color:#9fe4cc;margin-right:4px;font-weight:700}}\
        .empty{{font-size:14px;color:#9fb0bd;padding:18px 0}}\
        .foot{{margin-top:18px;border-top:1px solid rgba(255,255,255,.1);padding-top:12px;font-size:12px;color:#8ea2b2;line-height:1.7}}.foot p{{margin:4px 0}}.foot b{{color:#cfe0ea}}\
        </style></head><body><div class='card'>{head}<div class='sec' style='margin-top:0'>{sections}</div>{foot}</div></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    fn member(id: &str, joined_days_ago: i64, spoke: Option<i64>) -> Member {
        Member {
            id: id.into(),
            name: id.into(),
            nick: String::new(),
            role: Role::Member,
            known_role: true,
            joined: NOW - joined_days_ago * DAY,
            spoke,
            level: 1,
            title: String::new(),
            avatar: String::new(),
        }
    }
    fn mk_rule(min_messages: u32, newcomer_days: u32) -> EffectiveRule {
        EffectiveRule {
            days: 30,
            min_messages,
            newcomer_days,
            protect_titled: true,
            protect_level: 0,
            exempt: Vec::new(),
        }
    }
    fn basis(rule: &EffectiveRule, trust: Trust, heard: i64) -> Basis<'_> {
        Basis {
            now: NOW,
            rule,
            trust,
            heard_from: heard,
            me: "bot",
            keepers: &[],
        }
    }

    #[test]
    fn untrusted_old_silence_is_unsure_not_kicked() {
        let rule = mk_rule(1, 0);
        let b = basis(&rule, Trust::Missing, NOW - 10 * DAY);
        let m = member("1", 200, None);
        assert_eq!(
            judge(&m, None, &b),
            Verdict::Unsure {
                since: NOW - 10 * DAY
            }
        );
        let spoken = Seen {
            last: NOW - 3 * DAY,
            count: 4,
        };
        assert_eq!(judge(&m, Some(&spoken), &b), Verdict::Active);
    }

    #[test]
    fn trusted_last_spoke_and_never_spoke_are_classified() {
        let rule = mk_rule(1, 0);
        let b = basis(&rule, Trust::Trusted, NOW - DAY);
        let spoke = member("2", 200, Some(NOW - 10 * DAY));
        assert_eq!(judge(&spoke, None, &b), Verdict::Active);
        let silent = member("3", 200, Some(NOW - 90 * DAY));
        assert_eq!(
            judge(&silent, None, &b),
            Verdict::Lurking {
                since: NOW - 90 * DAY,
                kind: Kind::Silent
            }
        );
        let never = member("4", 200, Some(0));
        assert_eq!(
            judge(&never, None, &b),
            Verdict::Lurking {
                since: never.joined,
                kind: Kind::Never
            }
        );
    }

    #[test]
    fn stale_qq_is_not_used_to_condemn() {
        let rule = mk_rule(1, 0);
        let b = basis(&rule, Trust::Stale, NOW - 5 * DAY);
        let m = member("1", 200, Some(NOW - 90 * DAY));
        assert!(matches!(judge(&m, None, &b), Verdict::Unsure { .. }));
    }

    #[test]
    fn newcomers_and_protections_work() {
        let mut rule = mk_rule(1, 0);
        let m = member("1", 10, Some(0));
        let b = basis(&rule, Trust::Trusted, NOW);
        assert_eq!(judge(&m, None, &b), Verdict::Newcomer);
        rule.newcomer_days = 7;
        let b = basis(&rule, Trust::Trusted, NOW);
        assert_eq!(
            judge(&m, None, &b),
            Verdict::Lurking {
                since: m.joined,
                kind: Kind::Never
            }
        );
        let fresh = member("2", 3, Some(0));
        assert_eq!(judge(&fresh, None, &b), Verdict::Newcomer);

        let keepers = vec!["k".to_string()];
        let exempt = vec!["e".to_string()];
        let mut rule2 = mk_rule(1, 0);
        rule2.exempt = exempt;
        let b = Basis {
            keepers: &keepers,
            ..basis(&rule2, Trust::Trusted, NOW)
        };
        let mut admin = member("a", 300, Some(0));
        admin.role = Role::Admin;
        assert_eq!(judge(&admin, None, &b), Verdict::Protected(Shield::Staff));
        assert_eq!(
            judge(&member("k", 300, Some(0)), None, &b),
            Verdict::Protected(Shield::Keeper)
        );
        assert_eq!(
            judge(&member("e", 300, Some(0)), None, &b),
            Verdict::Protected(Shield::Exempt)
        );
        let mut titled = member("t", 300, Some(0));
        titled.title = "元老".into();
        assert_eq!(judge(&titled, None, &b), Verdict::Protected(Shield::Titled));
    }

    #[test]
    fn quiet_requires_reliable_recent_count() {
        let mut rule = mk_rule(3, 0);
        rule.days = 30;
        let m = member("1", 200, Some(NOW - DAY));
        let full = basis(&rule, Trust::Trusted, NOW - 100 * DAY);
        let two = Seen {
            last: NOW - DAY,
            count: 2,
        };
        assert_eq!(
            judge(&m, Some(&two), &full),
            Verdict::Lurking {
                since: NOW - DAY,
                kind: Kind::Quiet
            }
        );
        let three = Seen {
            last: NOW - DAY,
            count: 3,
        };
        assert_eq!(judge(&m, Some(&three), &full), Verdict::Active);
    }

    #[test]
    fn trust_checks_qq_against_bot_seen_messages() {
        let seen: HashMap<String, Seen> = (0..6)
            .map(|i| {
                (
                    i.to_string(),
                    Seen {
                        last: NOW - DAY,
                        count: 5,
                    },
                )
            })
            .collect();
        let fresh: Vec<Member> = (0..6)
            .map(|i| member(&i.to_string(), 100, Some(NOW - DAY)))
            .collect();
        assert_eq!(trust_level(&fresh, &seen, NOW), Trust::Trusted);
        let stale: Vec<Member> = (0..6)
            .map(|i| member(&i.to_string(), 100, Some(NOW - 40 * DAY)))
            .collect();
        assert_eq!(trust_level(&stale, &seen, NOW), Trust::Stale);
        let missing: Vec<Member> = (0..6).map(|i| member(&i.to_string(), 100, None)).collect();
        assert_eq!(trust_level(&missing, &seen, NOW), Trust::Missing);
        let zeros: Vec<Member> = (0..20)
            .map(|i| member(&format!("z{i}"), 100, Some(0)))
            .collect();
        assert_eq!(trust_level(&zeros, &HashMap::new(), NOW), Trust::Stale);
    }

    #[test]
    fn heard_from_stops_at_latest_real_gap() {
        let h = |x: i64| NOW - x * 3600;
        let spans = [(h(100), h(50)), (h(50) + 30, NOW)];
        assert_eq!(heard_from(&spans, h(90), NOW, 1200), h(90));
        let spans = [(h(100), h(8)), (h(5), NOW)];
        assert_eq!(heard_from(&spans, h(90), NOW, 1200), h(5));
        let spans = [(h(100), h(2))];
        assert_eq!(heard_from(&spans, h(90), NOW, 1200), NOW);
        assert_eq!(heard_from(&[], h(90), NOW, 1200), NOW);
    }
}
