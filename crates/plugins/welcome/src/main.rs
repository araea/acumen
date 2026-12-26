mod config;
mod template;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext, Target};
use config::{
    Config, GroupOverride, chances_text, date_text, duration_text, punish_text, task_text,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use template::{Piece, Template, Vars, parse_pieces, rand_index, rand_range, xml_escape};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn state_text(v: &Value, pointers: &[&str]) -> String {
    for p in pointers {
        if let Some(s) = v
            .pointer(p)
            .and_then(Value::as_str)
            .or_else(|| v.pointer(p).and_then(Value::as_i64).map(|_| ""))
        {
            if !s.trim().is_empty() {
                return s.to_string();
            }
        }
        if let Some(n) = v.pointer(p).and_then(Value::as_i64) {
            return n.to_string();
        }
    }
    String::new()
}

fn id_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn normalize_answer(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}'))
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn template_vars(
    cfg: &Config,
    group: &str,
    group_name: &str,
    group_id: &str,
    member_count: Option<u64>,
    user_id: &str,
    name: &str,
) -> Vars {
    let mut vars = cfg.vars(group);
    vars.set_mut("group", group_name.to_string());
    vars.set_mut("group_id", group_id.to_string());
    vars.set_mut(
        "member_count",
        member_count.map(|n| n.to_string()).unwrap_or_default(),
    );
    vars.set_mut("user_id", user_id.to_string());
    vars.set_mut(
        "name",
        if name.trim().is_empty() {
            user_id
        } else {
            name
        },
    );
    vars
}

fn random_hex(n: usize) -> String {
    let mut out = String::new();
    let chars = b"0123456789abcdef";
    let mut x = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
        ^ ((std::process::id() as u64) << 32);
    while out.len() < n {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.push(chars[(x as usize) % 16] as char);
    }
    out
}

fn group_override(cfg: &Config, group: &str) -> GroupOverride {
    cfg.groups.get(group).cloned().unwrap_or_default()
}

// ==================== 持久状态 ====================

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Pending {
    login_id: String,
    platform: String,
    self_id: String,
    group: String,
    user_id: String,
    name: String,
    joined_at: i64,
    deadline: i64,
    started: bool,
    answers: Vec<String>,
    mode: String,
    question: String,
    reminded: Vec<u64>,
    notices: Vec<String>,
    wrong: u32,
    hinted_at: i64,
    welcome: Option<(String, i64)>,
    wait_id: String,
    wait_until_ms: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Reminder {
    login_id: String,
    platform: String,
    group: String,
    message_id: String,
    users: Vec<String>,
    at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Recall {
    login_id: String,
    platform: String,
    group: String,
    message_id: String,
    at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct PendingTarget {
    user_id: String,
    name: String,
    revision: String,
    no: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct ConfirmPlan {
    kind: String,
    login_id: String,
    platform: String,
    group: String,
    actor: String,
    ids: Vec<String>,
    targets: Vec<PendingTarget>,
    count: usize,
    expires: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct PageRow {
    no: usize,
    user_id: String,
    name: String,
    revision: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct PageSnap {
    at: i64,
    start: usize,
    rows: Vec<PageRow>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct WelcomeState {
    pending: Vec<Pending>,
    reminders: Vec<Reminder>,
    recalls: Vec<Recall>,
    confirms: Vec<ConfirmPlan>,
    pages: HashMap<String, PageSnap>,
    spoke: HashMap<String, i64>,
    expected: Vec<(String, String, i64)>,
    cancel_review: Vec<(String, i64)>,
}

static STATE: LazyLock<tokio::sync::Mutex<WelcomeState>> =
    LazyLock::new(|| tokio::sync::Mutex::new(WelcomeState::default()));
static STATE_LOADED: AtomicBool = AtomicBool::new(false);

async fn ensure_state(ctx: &PluginContext) {
    if STATE_LOADED.load(Ordering::Acquire) {
        return;
    }
    let mut lock = STATE.lock().await;
    if STATE_LOADED.load(Ordering::Acquire) {
        return;
    }
    let mut loaded: WelcomeState = match ctx.kv_get("state_v2").await {
        Ok(Some(v)) => serde_json::from_value(v).unwrap_or_default(),
        _ => WelcomeState::default(),
    };
    let now = now_secs();
    loaded.expected.retain(|(_, _, at)| now - *at < 3600);
    loaded.spoke.retain(|_, at| now - *at < 3600);
    loaded.cancel_review.retain(|(_, at)| now - *at < 3600);
    *lock = loaded;
    STATE_LOADED.store(true, Ordering::Release);
}

async fn persist_state(ctx: &PluginContext, st: &WelcomeState) {
    if let Err(error) = ctx
        .kv_set("state_v2", serde_json::to_value(st).unwrap_or_default())
        .await
    {
        ctx.log("warn", &format!("welcome save state failed: {error}"));
    }
}

// ==================== 验证留档 ====================

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Record {
    self_id: String,
    group: String,
    revision: String,
    user_id: String,
    name: String,
    joined_at: i64,
    failed_at: i64,
    mode: String,
    reason: String,
    attempts: u32,
}
impl Record {
    fn matches_pick(&self, user_id: &str, revision: &str) -> bool {
        self.user_id == user_id && self.revision == revision
    }
}

static RECORDS: LazyLock<tokio::sync::Mutex<Vec<Record>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(Vec::new()));
static RECORDS_LOADED: AtomicBool = AtomicBool::new(false);

async fn ensure_records(ctx: &PluginContext) {
    if RECORDS_LOADED.load(Ordering::Acquire) {
        return;
    }
    let mut lock = RECORDS.lock().await;
    if RECORDS_LOADED.load(Ordering::Acquire) {
        return;
    }
    let loaded: Vec<Record> = match ctx.kv_get("records_v2").await {
        Ok(Some(v)) => serde_json::from_value(v).unwrap_or_default(),
        _ => Vec::new(),
    };
    *lock = loaded;
    RECORDS_LOADED.store(true, Ordering::Release);
}

async fn persist_records(ctx: &PluginContext, records: &[Record]) {
    if let Err(error) = ctx
        .kv_set(
            "records_v2",
            serde_json::to_value(records).unwrap_or_default(),
        )
        .await
    {
        ctx.log("warn", &format!("welcome save records failed: {error}"));
    }
}

fn prune_records(records: &mut Vec<Record>, cfg: &Config, at: i64) {
    let days = cfg.verify.record_days.clamp(1, 3650) as i64;
    let limit = cfg.verify.record_limit.clamp(10, 2000) as usize;
    let oldest = at - days * 86400;
    records.retain(|r| r.failed_at >= oldest);
    records.sort_by(|a, b| b.failed_at.cmp(&a.failed_at));
    let mut counts: HashMap<(String, String), usize> = HashMap::new();
    records.retain(|r| {
        let key = (r.self_id.clone(), r.group.clone());
        let c = counts.entry(key).or_default();
        *c += 1;
        *c <= limit
    });
    if records.len() > 5000 {
        records.truncate(5000);
    }
}

async fn add_record(ctx: &PluginContext, cfg: &Config, p: &Pending, reason: &str) {
    ensure_records(ctx).await;
    let mut records = RECORDS.lock().await;
    let failed_at = now_secs();
    records.retain(|r| !(r.self_id == p.self_id && r.group == p.group && r.user_id == p.user_id));
    records.insert(
        0,
        Record {
            self_id: p.self_id.clone(),
            group: p.group.clone(),
            revision: format!("{:016x}{}", failed_at, random_hex(8)),
            user_id: p.user_id.clone(),
            name: p.name.clone(),
            joined_at: p.joined_at,
            failed_at,
            mode: p.mode.clone(),
            reason: reason.to_string(),
            attempts: p.wrong,
        },
    );
    prune_records(&mut records, cfg, failed_at);
    persist_records(ctx, &records).await;
}

async fn forget_record(ctx: &PluginContext, self_id: &str, group: &str, user_id: &str) {
    ensure_records(ctx).await;
    let mut records = RECORDS.lock().await;
    let before = records.len();
    records.retain(|r| !(r.self_id == self_id && r.group == group && r.user_id == user_id));
    if records.len() != before {
        persist_records(ctx, &records).await;
    }
}

// ==================== 缓存与远端读取 ====================

#[derive(Default)]
struct Cache {
    groups: HashMap<String, (String, Option<u64>, i64)>,
    roles: HashMap<String, (Option<String>, i64)>,
    names: HashMap<String, (String, i64)>,
    ticks: HashSet<String>,
    cooldowns: HashMap<String, i64>,
}
static CACHE: LazyLock<std::sync::Mutex<Cache>> =
    LazyLock::new(|| std::sync::Mutex::new(Cache::default()));

async fn satori_call(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    method: &str,
    args: Value,
    timeout_ms: u64,
) -> Result<Value, ProtoError> {
    let mut params = json!({"method": method, "params": args});
    if !login_id.is_empty() {
        params["login_id"] = json!(login_id);
    }
    if !platform.is_empty() {
        params["platform"] = json!(platform);
    }
    let value = ctx.call_timeout("satori_api", params, timeout_ms).await?;
    Ok(value.get("result").cloned().unwrap_or(Value::Null))
}

fn unwrap_member(v: &Value) -> &Value {
    if v.get("member").is_some() {
        v.get("member").unwrap()
    } else {
        v
    }
}

fn role_from_roles(roles: Option<&Value>) -> Option<String> {
    let mut any_member = false;
    if let Some(arr) = roles.and_then(Value::as_array) {
        for role in arr {
            let text = role
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| role.get("name").and_then(Value::as_str))
                .or_else(|| role.get("role").and_then(Value::as_str))
                .or_else(|| role.as_str())
                .unwrap_or("");
            let lower = text.to_ascii_lowercase();
            if lower.contains("owner") || text == "群主" {
                return Some("owner".into());
            }
            if lower.contains("admin") || text == "管理员" {
                return Some("admin".into());
            }
            if !text.is_empty() {
                any_member = true;
            }
        }
    }
    any_member.then(|| "member".to_string())
}

async fn member_role(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    user_id: &str,
) -> Option<String> {
    if group.is_empty() || user_id.is_empty() {
        return None;
    }
    let key = format!("{login_id}|{group}|{user_id}");
    let now = now_secs();
    if let Some((role, at)) = CACHE.lock().unwrap().roles.get(&key).cloned() {
        if now - at < 300 {
            return role;
        }
    }
    let res = satori_call(
        ctx,
        login_id,
        platform,
        "guild.member.get",
        json!({"guild_id": group, "user_id": user_id}),
        4000,
    )
    .await;
    let role = res.ok().and_then(|v| {
        let m = unwrap_member(&v);
        role_from_roles(m.get("roles")).or_else(|| {
            if m.get("user").is_some() {
                Some("member".into())
            } else {
                None
            }
        })
    });
    CACHE.lock().unwrap().roles.insert(key, (role.clone(), now));
    role
}

async fn own_role(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    self_id: &str,
) -> Option<String> {
    member_role(ctx, login_id, platform, group, self_id).await
}

fn role_is_staff(role: Option<&str>) -> bool {
    matches!(role, Some("owner") | Some("admin"))
}

async fn group_info(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    payload: &Value,
) -> (String, Option<u64>) {
    let mut name = state_text(payload, &["/guild/name", "/channel/name"]);
    let mut count = payload
        .pointer("/guild/member_count")
        .and_then(Value::as_u64);
    if !name.is_empty() && count.is_some() {
        return (name, count);
    }
    let now = now_secs();
    let cached = CACHE.lock().unwrap().groups.get(group).cloned();
    if let Some((n, c, at)) = cached {
        if now - at < 600 {
            if name.is_empty() {
                name = n;
            }
            if count.is_none() {
                count = c;
            }
            if !name.is_empty() {
                return (name, count);
            }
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
        let n = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let c = obj.get("member_count").and_then(Value::as_u64);
        if !n.is_empty() {
            CACHE
                .lock()
                .unwrap()
                .groups
                .insert(group.to_string(), (n.clone(), c, now));
            if name.is_empty() {
                name = n;
            }
            if count.is_none() {
                count = c;
            }
        }
    }
    if name.is_empty() {
        name = group.to_string();
    }
    (name, count)
}

async fn display_name(
    ctx: &PluginContext,
    login_id: &str,
    platform: &str,
    group: &str,
    user_id: &str,
    payload: &Value,
) -> String {
    let mut name = state_text(
        payload,
        &[
            "/member/nick",
            "/member/user/name",
            "/user/name",
            "/user/nick",
            "/member/name",
        ],
    );
    if !name.is_empty() {
        return name;
    }
    let key = format!("{login_id}|{group}|{user_id}");
    let now = now_secs();
    if let Some((n, at)) = CACHE.lock().unwrap().names.get(&key).cloned() {
        if now - at < 600 {
            return n;
        }
    }
    if let Ok(v) = satori_call(
        ctx,
        login_id,
        platform,
        "guild.member.get",
        json!({"guild_id": group, "user_id": user_id}),
        1200,
    )
    .await
    {
        let m = unwrap_member(&v);
        let n = state_text(m, &["/nick", "/user/name", "/user/nick", "/name"]);
        if !n.is_empty() {
            CACHE.lock().unwrap().names.insert(key, (n.clone(), now));
            return n;
        }
    }
    if name.is_empty() {
        name = user_id.to_string();
    }
    name
}

async fn ensure_tick(ctx: &PluginContext, login_id: &str, platform: &str) {
    if login_id.is_empty() || platform.is_empty() {
        return;
    }
    let key = format!("{login_id}|{platform}");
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
    let id = format!("tick-{}", safe);
    let res = ctx
        .call(
            "schedule_set",
            json!({
                "id": id, "every_seconds": 5,
                "channel_id": "__acumen_tick__", "target_type": "group",
                "platform": platform, "login_id": login_id,
                "payload": {"kind": "welcome_tick"},
            }),
        )
        .await;
    if res.is_ok() {
        CACHE.lock().unwrap().ticks.insert(key);
    }
}

async fn register_existing_ticks(ctx: &PluginContext) {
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

// ==================== 消息发送 ====================

#[derive(Clone, Debug)]
struct Dest {
    platform: String,
    login_id: String,
    group: String,
}

impl Dest {
    fn from_event(event: &EventEnvelope, group: &str) -> Self {
        Self {
            platform: event.platform.clone(),
            login_id: event.login_id.clone(),
            group: group.to_string(),
        }
    }
    fn target(&self) -> Option<Target> {
        Target::group(&self.platform, &self.group)
            .ok()
            .map(|t| t.with_login(&self.login_id))
    }
}

struct Composed {
    xml: String,
    images: Vec<String>,
    visible: bool,
}

fn compose_pieces(
    tpl: &str,
    vars: &Vars,
    at_users: &[String],
    gallery_images: &[String],
    avatar_urls: &[String],
) -> Composed {
    let pieces = parse_pieces(tpl, vars, true);
    let has_image = pieces.iter().any(|p| matches!(p, Piece::Image(_)));
    let mut xml = String::new();
    let mut images: Vec<String> = Vec::new();
    let mut visible = false;
    for piece in pieces {
        match piece {
            Piece::Text(t) => {
                if !t.is_empty() {
                    xml.push_str(&xml_escape(&t));
                }
                if !t.trim().is_empty() {
                    visible = true;
                }
            }
            Piece::At => {
                for (i, user) in at_users.iter().enumerate() {
                    if user.is_empty() {
                        continue;
                    }
                    if i > 0 {
                        xml.push(' ');
                    }
                    xml.push_str(&format!("<at id=\"{}\"/>", xml_escape(user)));
                }
                visible = true;
            }
            Piece::Face(id) => {
                xml.push_str(&format!("<face id=\"{}\"/>", xml_escape(&id)));
                visible = true;
            }
            Piece::Image(Some(src)) => {
                images.push(src);
                visible = true;
            }
            Piece::Image(None) => {
                if !gallery_images.is_empty() {
                    images.push(gallery_images[rand_index(gallery_images.len())].clone());
                    visible = true;
                }
            }
            Piece::Avatar => {
                for url in avatar_urls.iter().take(5) {
                    images.push(url.clone());
                    visible = true;
                }
            }
        }
    }
    if !has_image && !gallery_images.is_empty() {
        images.push(gallery_images[rand_index(gallery_images.len())].clone());
        visible = true;
    }
    Composed {
        xml,
        images,
        visible,
    }
}

fn avatar_urls_for(platform: &str, at_users: &[String], known_avatar: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(url) = known_avatar.filter(|u| u.starts_with("http")) {
        out.push(url.to_string());
    }
    let qq = matches!(platform.to_ascii_lowercase().as_str(), "red" | "qq");
    if qq {
        for u in at_users {
            if !u.is_empty() && u.bytes().all(|b| b.is_ascii_digit()) {
                let url = format!("https://q.qlogo.cn/headimg_dl?dst_uin={u}&spec=640");
                if !out.contains(&url) {
                    out.push(url);
                }
            }
        }
    }
    out
}

fn extract_message_ids(v: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    for pointer in ["/message_ids", "/result/message_ids"] {
        if let Some(arr) = v.pointer(pointer).and_then(Value::as_array) {
            for id in arr {
                if let Some(s) = id.as_str() {
                    ids.push(s.to_string());
                }
            }
        }
    }
    if let Some(arr) = v.get("message_ids").and_then(Value::as_array) {
        for id in arr {
            if let Some(s) = id.as_str() {
                if !ids.contains(&s.to_string()) {
                    ids.push(s.to_string());
                }
            }
        }
    }
    ids
}

fn image_mime(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

fn plain_gallery_name(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 160
        && !raw.starts_with('.')
        && !raw.contains(['/', '\\', '\0'])
        && raw != ".."
}

async fn send_xml(
    ctx: &PluginContext,
    dest: &Dest,
    xml: &str,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let mut params = json!({"text": "", "content": xml, "op_id": op_id});
    if let Some(r) = reply_to {
        params["reply_to"] = json!(r);
    }
    if let Some(target) = dest.target() {
        let mut obj = target.params();
        for (k, v) in params.as_object().unwrap() {
            obj.insert(k.clone(), v.clone());
        }
        params = Value::Object(obj);
    }
    ctx.call_timeout("send_message", params, 30_000).await
}

async fn send_gallery_image(
    ctx: &PluginContext,
    dest: &Dest,
    image: &str,
    stamp: u128,
    reply_to: Option<&str>,
) -> Result<Option<String>, ProtoError> {
    let (rel, name, mime, cleanup) =
        if image.starts_with("http://") || image.starts_with("https://") {
            let ext = image
                .rsplit_once('.')
                .map(|(_, e)| e.trim().to_ascii_lowercase())
                .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
                .unwrap_or_else(|| "jpg".to_string());
            let rel_tmp = format!("cache/join-{stamp}.{ext}");
            let mut fp = json!({"url": image, "path": rel_tmp, "max_bytes": 16 * 1024 * 1024});
            if !dest.login_id.is_empty() {
                fp["login_id"] = json!(dest.login_id);
            }
            if !dest.platform.is_empty() {
                fp["platform"] = json!(dest.platform);
            }
            ctx.call_timeout("fetch_media", fp, 30_000).await?;
            let fname = format!("welcome.{ext}");
            let mime = image_mime(&fname).unwrap_or("image/jpeg");
            (rel_tmp, fname, mime, true)
        } else {
            if !plain_gallery_name(image) {
                return Err(ProtoError::new("bad_params", "invalid gallery image name"));
            }
            let Some(mime) = image_mime(image) else {
                return Err(ProtoError::new(
                    "bad_params",
                    "unsupported gallery image type",
                ));
            };
            if !ctx.data_dir().join(image).is_file() {
                return Err(ProtoError::new(
                    "not_found",
                    format!("gallery image missing: {image}"),
                ));
            }
            (image.to_string(), image.to_string(), mime, false)
        };
    let mut params = json!({"path": rel, "name": name, "mime": mime, "image": true});
    if let Some(r) = reply_to {
        params["reply_to"] = json!(r);
    }
    if let Some(target) = dest.target() {
        let mut obj = target.params();
        for (k, v) in params.as_object().unwrap() {
            obj.insert(k.clone(), v.clone());
        }
        params = Value::Object(obj);
    }
    let res = ctx.call_timeout("send_file", params, 40_000).await;
    if cleanup {
        let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    }
    res.map(|v| extract_message_ids(&v).into_iter().next())
}

async fn schedule_recall(ctx: &PluginContext, dest: &Dest, ids: &[String], seconds: u64) {
    if seconds == 0 || ids.is_empty() {
        return;
    }
    let due = now_secs() + seconds as i64;
    let mut st = STATE.lock().await;
    for id in ids {
        st.recalls.push(Recall {
            login_id: dest.login_id.clone(),
            platform: dest.platform.clone(),
            group: dest.group.clone(),
            message_id: id.clone(),
            at: due,
        });
    }
    persist_state(ctx, &st).await;
}

async fn send_composed(
    ctx: &PluginContext,
    dest: &Dest,
    comp: &Composed,
    reply_to: Option<&str>,
    op_id: &str,
    recall_seconds: u64,
) -> Result<Vec<String>, ProtoError> {
    let mut ids = Vec::new();
    if !comp.xml.is_empty() && comp.xml.chars().any(|c| !c.is_whitespace()) {
        match send_xml(ctx, dest, &comp.xml, reply_to, op_id).await {
            Ok(v) => ids.extend(extract_message_ids(&v)),
            Err(error) => {
                ctx.log("warn", &format!("welcome text send failed: {error}"));
                return Err(error);
            }
        }
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for (i, image) in comp.images.iter().enumerate() {
        let img_op = format!("{op_id}-img{i}");
        match send_gallery_image(ctx, dest, image, stamp + i as u128, None).await {
            Ok(Some(mid)) => ids.push(mid),
            Ok(None) => {}
            Err(error) => ctx.log("warn", &format!("welcome image send failed: {error}")),
        }
        let _ = img_op;
    }
    if recall_seconds > 0 {
        schedule_recall(ctx, dest, &ids, recall_seconds).await;
    }
    Ok(ids)
}

// ==================== 验证逻辑 ====================

fn challenge(mode: &str, answers: &[String], cfg: &Config) -> (String, Vec<String>, String) {
    match mode {
        "code" => (
            "code".into(),
            vec![format!("{:04}", rand_range(0, 9999))],
            String::new(),
        ),
        "math" => {
            let a = rand_range(2, 19);
            let b = rand_range(2, 19);
            (
                "math".into(),
                vec![(a + b).to_string()],
                format!("{a} + {b}"),
            )
        }
        "answer" if answers.iter().any(|a| !a.trim().is_empty()) => (
            "answer".into(),
            answers
                .iter()
                .filter(|a| !a.trim().is_empty())
                .cloned()
                .collect(),
            String::new(),
        ),
        _ => {
            let _ = cfg;
            ("any".into(), Vec::new(), String::new())
        }
    }
}

fn passes(p: &Pending, text: &str) -> bool {
    let text = normalize_answer(text);
    match p.mode.as_str() {
        "code" | "math" => {
            let digits: String = text.chars().filter(char::is_ascii_digit).collect();
            p.answers.iter().any(|a| a == &digits)
                || text
                    .split(|c: char| !c.is_ascii_digit())
                    .any(|n| !n.is_empty() && p.answers.iter().any(|a| a == n))
        }
        _ if p.answers.is_empty() => !text.is_empty(),
        _ => p
            .answers
            .iter()
            .map(|a| normalize_answer(a))
            .any(|a| !a.is_empty() && text.contains(&a)),
    }
}

fn pending_key(self_id: &str, group: &str, user_id: &str) -> String {
    format!("{self_id}|{group}|{user_id}")
}
fn page_key(self_id: &str, group: &str, user_id: &str) -> String {
    format!("{self_id}|{group}|{user_id}")
}
fn confirm_key(group: &str, actor: &str) -> String {
    format!("{group}|{actor}")
}

async fn submit_waiter(
    ctx: &PluginContext,
    p: &Pending,
    remaining_ms: i64,
) -> Option<(String, i64)> {
    let timeout = remaining_ms.clamp(1000, 300_000);
    let res = ctx
        .matcher_submit(json!({
            "group_id": p.group, "user_id": p.user_id,
            "login_id": p.login_id, "platform": p.platform,
            "topics": ["message.created"], "timeout_ms": timeout, "passthrough": true,
        }))
        .await;
    match res {
        Ok(v) => {
            let wait_id = v
                .get("wait_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if wait_id.is_empty() {
                None
            } else {
                Some((wait_id, now_ms() + timeout))
            }
        }
        Err(error) => {
            ctx.log("warn", &format!("welcome matcher_submit failed: {error}"));
            None
        }
    }
}

fn phrase_vars(cfg: &Config, p: &Pending, group_name: &str) -> Vars {
    let mut vars = template_vars(
        cfg, &p.group, group_name, &p.group, None, &p.user_id, &p.name,
    );
    vars.set_mut("timeout", duration_text(cfg.verify.timeout_seconds));
    vars.set_mut("task", task_text(cfg, &p.mode, &p.answers, &p.question));
    vars.set_mut(
        "answer",
        if p.mode == "math" {
            p.question.clone()
        } else {
            p.answers.first().cloned().unwrap_or_default()
        },
    );
    vars.set_mut(
        "punish",
        punish_text(cfg, &cfg.verify.action, cfg.verify.mute_seconds),
    );
    let left = if cfg.verify.attempts > 0 {
        Some(cfg.verify.attempts.saturating_sub(p.wrong))
    } else {
        None
    };
    vars.set_mut("chances", chances_text(cfg, left));
    vars
}

async fn send_prompt_and_welcome(
    ctx: &PluginContext,
    cfg: &Config,
    p: &Pending,
    dest: &Dest,
    group_name: &str,
    member_count: Option<u64>,
    _event_payload: &Value,
    known_avatar: Option<&str>,
) -> Result<Option<(String, i64)>, ProtoError> {
    let eff = cfg.for_group(&p.group);
    let avatars = avatar_urls_for(&p.platform, std::slice::from_ref(&p.user_id), known_avatar);
    let mut comp = Composed {
        xml: String::new(),
        images: Vec::new(),
        visible: false,
    };
    if eff.join {
        if let Some(template) = eff.join_text.pick() {
            let vars = template_vars(
                cfg,
                &p.group,
                group_name,
                &p.group,
                member_count,
                &p.user_id,
                &p.name,
            );
            comp = compose_pieces(
                &template,
                &vars,
                std::slice::from_ref(&p.user_id),
                &eff.images,
                &avatars,
            );
        }
    }
    if eff.verify {
        if let Some(prompt_tpl) = cfg.verify.prompt_text.pick() {
            let pv = phrase_vars(cfg, p, group_name);
            let prompt =
                compose_pieces(&prompt_tpl, &pv, std::slice::from_ref(&p.user_id), &[], &[]);
            if prompt.visible && !prompt.xml.is_empty() {
                if !comp.xml.is_empty() {
                    comp.xml.push('\n');
                }
                comp.xml.push_str(&prompt.xml);
                comp.visible = true;
            }
        }
    }
    if !comp.visible {
        return Ok(None);
    }
    let recall = if eff.verify {
        0
    } else {
        cfg.join.recall_seconds
    };
    let op_id = format!("welcome:{}:{}:{}", p.group, p.user_id, p.joined_at);
    let ids = send_composed(ctx, dest, &comp, None, &op_id, recall).await?;
    Ok(ids.first().cloned().map(|id| (id, now_secs())))
}

async fn ask_question_only(
    ctx: &PluginContext,
    cfg: &Config,
    p: &Pending,
    dest: &Dest,
    group_name: &str,
) {
    if let Some(prompt_tpl) = cfg.verify.prompt_text.pick() {
        let pv = phrase_vars(cfg, p, group_name);
        let prompt = compose_pieces(&prompt_tpl, &pv, std::slice::from_ref(&p.user_id), &[], &[]);
        if prompt.visible {
            let op_id = format!("welcome-prompt:{}:{}:{}", p.group, p.user_id, p.joined_at);
            let _ = send_composed(ctx, dest, &prompt, None, &op_id, 0).await;
        }
    }
}

async fn settle_reminders(ctx: &PluginContext, self_id: &str, group: &str, user_id: &str) {
    let mut stale: Vec<(String, String)> = Vec::new();
    {
        let mut st = STATE.lock().await;
        st.reminders.retain_mut(|r| {
            if r.group != group {
                return true;
            }
            let before = r.users.len();
            r.users.retain(|u| u != user_id);
            if r.users.is_empty() && before > 0 {
                stale.push((r.login_id.clone(), r.message_id.clone()));
                false
            } else {
                true
            }
        });
        // 清理该用户不在 pending 的提醒用户也可以顺手做
        let _ = self_id;
        if !stale.is_empty() {
            persist_state(ctx, &st).await;
        }
    }
    for (login, mid) in stale {
        let _ = ctx.call("satori_api", json!({
            "method": "message.delete", "login_id": login,
            "params": {"message_id": mid, "channel_id": group, "group_id": group, "guild_id": group},
        })).await;
    }
}

async fn delete_notices(ctx: &PluginContext, login_id: &str, group: &str, ids: Vec<String>) {
    for mid in ids {
        if mid.is_empty() {
            continue;
        }
        let _ = ctx.call("satori_api", json!({
            "method": "message.delete", "login_id": login_id,
            "params": {"message_id": mid, "channel_id": group, "group_id": group, "guild_id": group},
        })).await;
    }
}

async fn drop_pending(ctx: &PluginContext, p: &Pending) {
    settle_reminders(ctx, &p.self_id, &p.group, &p.user_id).await;
    delete_notices(ctx, &p.login_id, &p.group, p.notices.clone()).await;
    if !p.wait_id.is_empty() {
        let _ = ctx.matcher_cancel(&p.wait_id).await;
    }
}

async fn pass_pending(
    ctx: &PluginContext,
    cfg: &Config,
    p: Pending,
    dest: &Dest,
    group_name: &str,
) {
    forget_record(ctx, &p.self_id, &p.group, &p.user_id).await;
    drop_pending(ctx, &p).await;
    if let Some(tpl) = cfg.verify.pass_text.pick() {
        let vars = phrase_vars(cfg, &p, group_name);
        let comp = compose_pieces(&tpl, &vars, std::slice::from_ref(&p.user_id), &[], &[]);
        let op_id = format!("welcome-pass:{}:{}:{}", p.group, p.user_id, p.joined_at);
        let _ = send_composed(ctx, dest, &comp, None, &op_id, cfg.verify.recall_seconds).await;
    }
    if let Some((wid, sent)) = p.welcome.clone() {
        let recall = cfg.join.recall_seconds as i64;
        if recall > 0 {
            let left = (sent + recall - now_secs()).max(1) as u64;
            schedule_recall(ctx, dest, &[wid], left).await;
        }
    }
    ctx.log(
        "info",
        &format!("welcome verify passed group={} user={}", p.group, p.user_id),
    );
}

async fn expire_pending(
    ctx: &PluginContext,
    cfg: &Config,
    mut p: Pending,
    reason: &str,
    dest: &Dest,
    group_name: &str,
) {
    if p.wait_id.is_empty() == false {
        let _ = ctx.matcher_cancel(&p.wait_id).await;
    }
    drop_pending(ctx, &p).await;
    let action = cfg.verify.action.as_str();
    let mut handled = false;
    if matches!(action, "kick" | "mute") {
        let role = own_role(ctx, &p.login_id, &p.platform, &p.group, &p.self_id).await;
        if role.is_some() && !role_is_staff(role.as_deref()) {
            ctx.log(
                "info",
                &format!(
                    "welcome verify skip punish (bot not staff) group={} user={}",
                    p.group, p.user_id
                ),
            );
            return;
        }
        let op_id = format!(
            "welcome-verify:{action}:{}:{}:{}",
            p.group, p.user_id, p.joined_at
        );
        let args = if action == "kick" {
            json!({"guild_id": p.group, "user_id": p.user_id, "permanent": cfg.verify.kick_permanent})
        } else {
            let minutes = ((cfg.verify.mute_seconds + 59) / 60).max(1);
            json!({"guild_id": p.group, "user_id": p.user_id, "duration": minutes * 60 * 1000})
        };
        let method = if action == "kick" {
            "guild.member.kick"
        } else {
            "guild.member.mute"
        };
        let mut res =
            satori_call(ctx, &p.login_id, &p.platform, method, args.clone(), 20_000).await;
        if res.is_err() {
            tokio::time::sleep(Duration::from_secs(2)).await;
            res = satori_call(ctx, &p.login_id, &p.platform, method, args, 20_000).await;
        }
        let _ = op_id;
        match res {
            Ok(_) => {
                handled = true;
                if action == "kick" {
                    let mut st = STATE.lock().await;
                    st.expected
                        .push((p.group.clone(), p.user_id.clone(), now_secs()));
                    persist_state(ctx, &st).await;
                }
                ctx.log(
                    "info",
                    &format!(
                        "welcome verify {action} ok group={} user={}",
                        p.group, p.user_id
                    ),
                );
            }
            Err(error) => ctx.log(
                "warn",
                &format!(
                    "welcome verify {action} failed group={} user={}: {}",
                    p.group, p.user_id, error.message
                ),
            ),
        }
    }
    if action == "kick" && handled {
        forget_record(ctx, &p.self_id, &p.group, &p.user_id).await;
    } else {
        p.wrong = p.wrong.max(0);
        add_record(ctx, cfg, &p, reason).await;
    }
    if let Some(tpl) = cfg.verify.fail_text.pick() {
        let vars = phrase_vars(cfg, &p, group_name);
        let comp = compose_pieces(&tpl, &vars, std::slice::from_ref(&p.user_id), &[], &[]);
        let op_id = format!("welcome-fail:{}:{}:{}", p.group, p.user_id, p.joined_at);
        let _ = send_composed(ctx, dest, &comp, None, &op_id, cfg.verify.recall_seconds).await;
    }
}

async fn wrong_hint(
    ctx: &PluginContext,
    cfg: &Config,
    p: &Pending,
    dest: &Dest,
    group_name: &str,
) -> Option<String> {
    let tpl = cfg.verify.wrong_text.pick()?;
    let vars = phrase_vars(cfg, p, group_name);
    let comp = compose_pieces(&tpl, &vars, std::slice::from_ref(&p.user_id), &[], &[]);
    if !comp.visible {
        return None;
    }
    let op = format!("welcome-wrong:{}:{}:{}", p.group, p.user_id, now_ms());
    let ids = send_composed(ctx, dest, &comp, Some(""), &op, 0)
        .await
        .ok()
        .unwrap_or_default();
    ids.first().cloned()
}

// ==================== 留档复核辅助 ====================

async fn is_manager(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) -> bool {
    if cfg.admins.iter().any(|u| u == &event.user_id) {
        return true;
    }
    if role_from_roles(event.payload.pointer("/member/roles"))
        .or_else(|| role_from_roles(event.payload.pointer("/roles")))
        .is_some_and(|r| r != "member")
    {
        return true;
    }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    role_is_staff(
        member_role(ctx, &event.login_id, &event.platform, group, &event.user_id)
            .await
            .as_deref(),
    )
}

async fn is_manager_lenient(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) -> bool {
    if is_manager(ctx, cfg, event).await {
        return true;
    }
    let levels = role_from_roles(event.payload.pointer("/member/roles"))
        .or_else(|| role_from_roles(event.payload.pointer("/roles")));
    if levels.is_some() {
        return false;
    }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return true;
    };
    match member_role(ctx, &event.login_id, &event.platform, group, &event.user_id).await {
        Some(role) => role != "member",
        None => true,
    }
}

fn parse_indices(spec: &str, total: usize) -> Option<Vec<usize>> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    if spec == "全部" || spec == "all" {
        return Some((1..=total).collect());
    }
    if let Some(rest) = spec.strip_prefix("全部") {
        let rest = rest.trim();
        if let Some(ex) = rest
            .strip_prefix("除")
            .or_else(|| rest.strip_prefix("除了"))
        {
            let mut out: Vec<usize> = (1..=total).collect();
            let ex = parse_indices(ex, total)?;
            out.retain(|n| !ex.contains(n));
            return if out.is_empty() { None } else { Some(out) };
        }
    }
    let mut out = Vec::new();
    for token in spec.split(|c: char| c.is_whitespace() || c == ',' || c == '，' || c == '、') {
        if token.is_empty() {
            continue;
        }
        if let Some((a, b)) = token.split_once('-').or_else(|| token.split_once('~')) {
            let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) else {
                return None;
            };
            if a == 0 || b < a || b > total {
                return None;
            }
            for i in a..=b {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        } else {
            let Ok(n) = token.parse::<usize>() else {
                return None;
            };
            if n == 0 || n > total {
                return None;
            }
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn record_reason_text(r: &Record) -> String {
    if r.reason == "attempts" {
        format!("答错 {} 次", r.attempts)
    } else {
        "验证超时".into()
    }
}

fn record_line(idx: usize, r: &Record) -> String {
    let name = if r.name.trim().is_empty() {
        &r.user_id
    } else {
        &r.name
    };
    format!(
        "{}. {}（{}）· {} · {}",
        idx,
        name,
        r.user_id,
        record_reason_text(r),
        date_text(r.failed_at)
    )
}

async fn collect_records_page(
    ctx: &PluginContext,
    cfg: &Config,
    page: usize,
) -> (Vec<Record>, usize, usize, usize) {
    ensure_records(ctx).await;
    let mut records = RECORDS.lock().await;
    let before = records.len();
    prune_records(&mut records, cfg, now_secs());
    if records.len() != before {
        persist_records(ctx, &records).await;
    }
    let per = cfg.verify.record_page_size.clamp(5, 100) as usize;
    let total = records.len();
    let pages = total.div_ceil(per).max(1);
    let page = page.clamp(1, pages);
    let start = (page - 1) * per;
    let slice = records.iter().skip(start).take(per).cloned().collect();
    (slice, page, pages, total)
}

async fn show_records(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    group: &str,
    page: usize,
    staff: bool,
) -> String {
    let all = {
        ensure_records(ctx).await;
        let mut records = RECORDS.lock().await;
        prune_records(&mut records, cfg, now_secs());
        records
            .iter()
            .filter(|r| r.group == group && r.self_id == event.self_id)
            .cloned()
            .collect::<Vec<_>>()
    };
    if all.is_empty() {
        return "本群没有仍在保留期内的入群验证留档。".into();
    }
    let per = cfg.verify.record_page_size.clamp(5, 100) as usize;
    let pages = all.len().div_ceil(per).max(1);
    if page == 0 || page > pages {
        return format!(
            "页码写 1 到 {pages}；本群共 {} 条留档，每页 {per} 人。",
            all.len()
        );
    }
    let start = (page - 1) * per;
    let rows: Vec<Record> = all.iter().skip(start).take(per).cloned().collect();
    let mut lines = vec![format!(
        "验证未通过留档（本群共 {} 条，第 {page}/{pages} 页）：",
        all.len()
    )];
    if staff {
        let mut st = STATE.lock().await;
        let snap = PageSnap {
            at: now_secs(),
            start,
            rows: rows
                .iter()
                .enumerate()
                .map(|(i, r)| PageRow {
                    no: start + i + 1,
                    user_id: r.user_id.clone(),
                    name: r.name.clone(),
                    revision: r.revision.clone(),
                })
                .collect(),
        };
        st.pages
            .insert(page_key(&event.self_id, group, &event.user_id), snap);
        persist_state(ctx, &st).await;
    }
    for (i, r) in rows.iter().enumerate() {
        let mut line = record_line(start + i + 1, r);
        if staff && cfg.verify.record_review_hours == 0 {
            let role = member_role(ctx, &event.login_id, &event.platform, group, &r.user_id).await;
            if role.as_deref() == Some("member") {
                line.push_str(" · 可复核移出");
            }
        }
        lines.push(line);
    }
    lines.push(format!("发「欢迎 记录 清除 1-{}」清除留档；「欢迎 记录 移出 1-{}」复核并批量移出；清除与移出都需要再次确认。未通过验证不等于潜水。", rows.len(), rows.len()));
    clip_lines(&lines.join("\n"))
}

async fn handle_record_clear(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    group: &str,
    selector: &str,
) -> String {
    let all = {
        ensure_records(ctx).await;
        let records = RECORDS.lock().await;
        records
            .iter()
            .filter(|r| r.group == group && r.self_id == event.self_id)
            .cloned()
            .collect::<Vec<_>>()
    };
    if all.is_empty() {
        return "本群没有仍在保留期内的入群验证留档。".into();
    }
    let mut picks: Vec<(usize, Record)> = Vec::new();
    let at_ids: Vec<String> = event
        .segments
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|s| s.get("type").and_then(Value::as_str) == Some("at"))
                .filter_map(|s| {
                    s.pointer("/data/id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();
    if !at_ids.is_empty() && selector.trim().is_empty() {
        for (idx, r) in all.iter().enumerate() {
            if at_ids.contains(&r.user_id) {
                picks.push((idx + 1, r.clone()));
            }
        }
    } else {
        let Some(indices) = parse_indices(selector, all.len()) else {
            return format!(
                "没有找到要清除的留档。用法：欢迎 记录 清除 1-3 或 欢迎 记录 清除 全部"
            );
        };
        for i in indices {
            if let Some(r) = all.get(i - 1) {
                picks.push((i, r.clone()));
            }
        }
    }
    if picks.is_empty() {
        return "没有找到要清除的留档。".into();
    }
    let ids: Vec<String> = picks.iter().map(|(_, r)| r.user_id.clone()).collect();
    let shown: Vec<String> = picks
        .iter()
        .take(6)
        .map(|(n, r)| format!("#{n} {}", r.name))
        .collect();
    let plan = ConfirmPlan {
        kind: "clear".into(),
        login_id: event.login_id.clone(),
        platform: event.platform.clone(),
        group: group.to_string(),
        actor: event.user_id.clone(),
        ids,
        targets: Vec::new(),
        count: picks.len(),
        expires: now_ms() + 120_000,
    };
    {
        let mut st = STATE.lock().await;
        let key = confirm_key(group, &event.user_id);
        st.confirms
            .retain(|c| confirm_key(&c.group, &c.actor) != key);
        st.confirms.push(plan);
        persist_state(ctx, &st).await;
    }
    let _ = cfg;
    format!(
        "将清除 {} 条留档：{}{}。\n清除只删留档，不会移出群。2 分钟内回「确认清除」才删，或回「取消清除」。",
        picks.len(),
        shown.join("、"),
        if picks.len() > 6 { " 等" } else { "" }
    )
}

async fn handle_record_review(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    group: &str,
    selector: &str,
    mode: &str,
) -> String {
    if mode == "进度" {
        let st = STATE.lock().await;
        if let Some(plan) = st
            .confirms
            .iter()
            .find(|c| c.group == group && c.actor == event.user_id)
        {
            let n = if plan.kind == "kick" {
                plan.targets.len()
            } else {
                plan.ids.len()
            };
            return format!(
                "待{} {} 条，等待确认。",
                if plan.kind == "kick" {
                    "移出"
                } else {
                    "清除"
                },
                n
            );
        }
        return "当前没有待确认的留档操作。".into();
    }
    if mode == "停止移出" {
        let mut st = STATE.lock().await;
        st.cancel_review.push((group.to_string(), now_secs()));
        persist_state(ctx, &st).await;
        return "已请求停止剩余复核移出。".into();
    }
    if mode == "取消移出" || mode == "取消清除" || mode == "取消" {
        let mut st = STATE.lock().await;
        let key = confirm_key(group, &event.user_id);
        st.confirms
            .retain(|c| confirm_key(&c.group, &c.actor) != key);
        persist_state(ctx, &st).await;
        return "已取消。".into();
    }
    let all = {
        ensure_records(ctx).await;
        let records = RECORDS.lock().await;
        records
            .iter()
            .filter(|r| r.group == group && r.self_id == event.self_id)
            .cloned()
            .collect::<Vec<_>>()
    };
    let page = STATE
        .lock()
        .await
        .pages
        .get(&page_key(&event.self_id, group, &event.user_id))
        .cloned();
    let max_no = if let Some(snap) = page.as_ref().filter(|snap| now_secs() - snap.at <= 600) {
        snap.rows
            .iter()
            .map(|r| r.no)
            .max()
            .unwrap_or(all.len())
            .max(all.len())
    } else {
        all.len()
    };
    let Some(indices) = parse_indices(selector, max_no) else {
        return "没有找到要复核的留档。用法：欢迎 记录 移出 1-3".into();
    };
    let mut picked: Vec<(usize, Record)> = Vec::new();
    if let Some(snap) = page.as_ref().filter(|snap| now_secs() - snap.at <= 600) {
        for &no in &indices {
            if let Some(row) = snap.rows.iter().find(|r| r.no == no) {
                if let Some(rec) = all
                    .iter()
                    .find(|r| r.matches_pick(&row.user_id, &row.revision))
                {
                    picked.push((no, rec.clone()));
                }
            }
        }
        if picked.is_empty() {
            for &no in &indices {
                if let Some(rec) = all.get(no - 1) {
                    if snap.rows.iter().any(|r| r.no == no) {
                        picked.push((no, rec.clone()));
                    }
                }
            }
        }
    } else {
        for &no in &indices {
            if let Some(rec) = all.get(no - 1) {
                picked.push((no, rec.clone()));
            }
        }
    }
    let mut eligible: Vec<PendingTarget> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let now = now_secs();
    for (i, r) in picked {
        let i = i;
        let name = if r.name.trim().is_empty() {
            r.user_id.clone()
        } else {
            r.name.clone()
        };
        if cfg.verify.record_review_hours > 0
            && now - r.failed_at < cfg.verify.record_review_hours as i64 * 3600
        {
            skipped.push(format!("#{i} {name}：观察期未满"));
            continue;
        }
        match member_role(ctx, &event.login_id, &event.platform, group, &r.user_id).await {
            None => {
                skipped.push(format!("#{i} {name}：已不在群内或无法核实"));
                continue;
            }
            Some(role) if role != "member" => {
                skipped.push(format!("#{i} {name}：受保护（{role}）"));
                continue;
            }
            _ => {}
        }
        if r.joined_at > 0 {
            if let Ok(v) = ctx.call("activity_query", json!({"group_id": group, "since": r.failed_at.max(r.joined_at), "until": now + 1})).await {
                let spoke = v.get("activity").and_then(Value::as_array).map(|a| a.iter().any(|x| x.get("user_id").and_then(Value::as_str) == Some(r.user_id.as_str()) && x.get("count").and_then(Value::as_i64).unwrap_or(0) > 0)).unwrap_or(false);
                if spoke { skipped.push(format!("#{i} {name}：留档后已有发言")); continue; }
            } else {
                skipped.push(format!("#{i} {name}：发言记录读不出来，暂不处理")); continue;
            }
        }
        eligible.push(PendingTarget {
            user_id: r.user_id.clone(),
            name,
            revision: r.revision.clone(),
            no: i,
        });
    }
    if eligible.is_empty() {
        return format!(
            "没有可复核移出的人：\n{}",
            if skipped.is_empty() {
                "请检查编号。".into()
            } else {
                skipped.join("\n")
            }
        );
    }
    let list: Vec<String> = eligible
        .iter()
        .map(|t| format!("#{} {}（{}）", t.no, t.name, t.user_id))
        .collect();
    let shown: Vec<String> = eligible
        .iter()
        .take(8)
        .map(|t| format!("#{} {}", t.no, t.name))
        .collect();
    let plan = ConfirmPlan {
        kind: "kick".into(),
        login_id: event.login_id.clone(),
        platform: event.platform.clone(),
        group: group.to_string(),
        actor: event.user_id.clone(),
        ids: Vec::new(),
        targets: eligible.clone(),
        count: eligible.len(),
        expires: now_ms() + 120_000,
    };
    {
        let mut st = STATE.lock().await;
        let key = confirm_key(group, &event.user_id);
        st.confirms
            .retain(|c| confirm_key(&c.group, &c.actor) != key);
        st.confirms.push(plan);
        persist_state(ctx, &st).await;
    }
    let cond = if eligible.len() > 8 { " 等" } else { "" };
    let sep = if list.is_empty() { "" } else { "\n" };
    let mut reply = format!(
        "将复核移出 {} 人：{}{}。\n{}{}2 分钟内回「确认移出」执行，或回「取消移出」。",
        eligible.len(),
        shown.join("、"),
        cond,
        list.join("\n"),
        sep
    );
    if !skipped.is_empty() {
        reply.push_str(&format!("\n跳过：\n{}", skipped.join("\n")));
    }
    reply
}

async fn confirm_plan(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    group: &str,
    actor: &str,
    text: &str,
) -> Option<String> {
    let is_clear = text == "确认清除" || text == "取消清除";
    let is_kick = text == "确认移出" || text == "取消移出";
    if !is_clear && !is_kick {
        return None;
    }
    let kind = if is_clear { "clear" } else { "kick" };
    let cancel = text.starts_with("取消");
    let key = confirm_key(group, actor);
    let mut st = STATE.lock().await;
    let pos = st
        .confirms
        .iter()
        .position(|c| confirm_key(&c.group, &c.actor) == key && c.kind == kind)?;
    if cancel {
        st.confirms.remove(pos);
        persist_state(ctx, &st).await;
        return Some("已取消。".into());
    }
    let plan = st.confirms.remove(pos);
    persist_state(ctx, &st).await;
    drop(st);
    if plan.expires < now_ms() {
        return Some("确认已过期，请重新发起。".into());
    }
    if plan.login_id != event.login_id || plan.platform != event.platform {
        // 以发起时的账号为准
    }
    let dest = Dest {
        platform: plan.platform.clone(),
        login_id: plan.login_id.clone(),
        group: plan.group.clone(),
    };
    if plan.kind == "clear" {
        let mut records = RECORDS.lock().await;
        let before = records.len();
        records.retain(|r| !(r.group == group && plan.ids.contains(&r.user_id)));
        let removed = before - records.len();
        persist_records(ctx, &records).await;
        drop(records);
        return Some(format!("已清除 {} 条验证留档（未改动群成员）。", removed));
    }
    let now = now_secs();
    let cancel_flag = {
        let st = STATE.lock().await;
        st.cancel_review
            .iter()
            .any(|(g, ts)| g == group && now - *ts < 300)
    };
    let _ = cancel_flag;
    let mut ok_ids: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for (idx, t) in plan.targets.iter().enumerate() {
        let cancelled = {
            let st = STATE.lock().await;
            st.cancel_review
                .iter()
                .any(|(g, ts)| g == group && now_secs() - *ts < 300)
        };
        if cancelled {
            skipped.push(format!("{}（已停止）", t.name));
            break;
        }
        // 执行前逐人再核
        let still = {
            ensure_records(ctx).await;
            let records = RECORDS.lock().await;
            records
                .iter()
                .any(|r| r.matches_pick(&t.user_id, &t.revision))
        };
        if !still {
            skipped.push(format!("{}：原留档已清除或发生变化", t.name));
            continue;
        }
        if cfg.verify.record_review_hours > 0 {
            // 重新检查观察期
            let failed_at = {
                let records = RECORDS.lock().await;
                records
                    .iter()
                    .find(|r| r.matches_pick(&t.user_id, &t.revision))
                    .map(|r| r.failed_at)
                    .unwrap_or(0)
            };
            if failed_at > 0
                && now_secs() - failed_at < cfg.verify.record_review_hours as i64 * 3600
            {
                skipped.push(format!("{}：观察期未满", t.name));
                continue;
            }
        }
        match member_role(ctx, &plan.login_id, &plan.platform, group, &t.user_id).await {
            Some(role) if role == "member" => {}
            Some(role) => {
                skipped.push(format!("{}：受保护（{role}）", t.name));
                continue;
            }
            None => {
                skipped.push(format!("{}：已不在群内或无法核实", t.name));
                continue;
            }
        }
        let failed_at = {
            let records = RECORDS.lock().await;
            records
                .iter()
                .find(|r| r.matches_pick(&t.user_id, &t.revision))
                .map(|r| r.failed_at)
                .unwrap_or(0)
        };
        if failed_at > 0 {
            if let Ok(v) = ctx.call("activity_query", json!({"group_id": group, "since": failed_at, "until": now_secs() + 1, "login_id": plan.login_id, "self_id": plan.login_id.split_once(':').map(|(_, id)| id).unwrap_or("")})).await {
                let spoke = v.get("activity").and_then(Value::as_array).map(|a| a.iter().any(|x| x.get("user_id").and_then(Value::as_str) == Some(t.user_id.as_str()) && x.get("count").and_then(Value::as_i64).unwrap_or(0) > 0)).unwrap_or(false);
                if spoke { skipped.push(format!("{}：留档后已有发言", t.name)); continue; }
            }
        }
        let args = json!({"guild_id": group, "user_id": t.user_id, "permanent": false});
        let op = format!("welcome-review:{group}:{}:{}", t.user_id, t.revision);
        let _ = op;
        match satori_call(
            ctx,
            &plan.login_id,
            &plan.platform,
            "guild.member.kick",
            args,
            20_000,
        )
        .await
        {
            Ok(_) => {
                ok_ids.push(t.user_id.clone());
                ctx.log(
                    "info",
                    &format!("welcome review kicked group={group} user={}", t.user_id),
                );
            }
            Err(error) => skipped.push(format!("{}：{}", t.name, error.message)),
        }
        if idx + 1 < plan.targets.len() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    if !ok_ids.is_empty() {
        let mut records = RECORDS.lock().await;
        let before = records.len();
        records.retain(|r| !(r.group == group && ok_ids.contains(&r.user_id)));
        if records.len() != before {
            persist_records(ctx, &records).await;
        }
    }
    let mut reply = format!("已复核移出 {} 人，对应留档已清除。", ok_ids.len());
    if !skipped.is_empty() {
        reply.push_str(&format!(
            "\n跳过 {} 人：\n{}",
            skipped.len(),
            skipped.join("\n")
        ));
    }
    let _ = dest;
    Some(reply)
}

fn clip_lines(text: &str) -> String {
    if text.chars().count() <= 3800 {
        return text.to_string();
    }
    let mut out: String = text.chars().take(3800).collect();
    out.push_str("\n…（内容过长已截断）");
    out
}

// ==================== 群申请审批 ====================

async fn list_requests(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) -> String {
    if !is_manager(ctx, cfg, event).await {
        return "查看入群申请需要群主或管理员。".into();
    }
    match satori_call(
        ctx,
        &event.login_id,
        &event.platform,
        "internal/request_list",
        json!({"refresh": true}),
        8000,
    )
    .await
    {
        Ok(v) => {
            let items = v
                .get("result")
                .and_then(|r| r.get("data"))
                .or_else(|| v.get("data"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut lines = vec![format!("待处理申请 {} 条：", items.len())];
            for (i, item) in items.iter().take(30).enumerate() {
                let ty = item
                    .get("type")
                    .or_else(|| item.get("request_type"))
                    .and_then(Value::as_str)
                    .unwrap_or("request");
                let uid = item
                    .pointer("/user/id")
                    .or_else(|| item.get("user_id"))
                    .map(id_value)
                    .unwrap_or_default();
                let name = item
                    .pointer("/user/name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let comment = item
                    .pointer("/message/content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let flag = item
                    .pointer("/message/id")
                    .map(id_value)
                    .unwrap_or_default();
                lines.push(format!(
                    "{}. [{}] {}（{}）附言：{} · 编号 {}",
                    i + 1,
                    ty,
                    name,
                    uid,
                    comment,
                    flag
                ));
            }
            lines.push("发「欢迎 通过 <编号>」或「欢迎 拒绝 <编号>」处理。".into());
            clip_lines(&lines.join("\n"))
        }
        Err(error) => format!("读取申请列表失败：{}", error.message),
    }
}

async fn approve_manual(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    flag: &str,
    approve: bool,
) -> String {
    if !is_manager(ctx, cfg, event).await {
        return "处理入群申请需要群主或管理员。".into();
    }
    if flag.is_empty() {
        return "用法：欢迎 通过|拒绝 <申请编号>".into();
    }
    let mut params = json!({"message_id": flag, "approve": approve});
    if !approve {
        let msg = cfg.approve.reject_message.clone();
        if !msg.trim().is_empty() {
            params["comment"] = json!(msg);
        }
    }
    match satori_call(
        ctx,
        &event.login_id,
        &event.platform,
        "guild.member.approve",
        params,
        10_000,
    )
    .await
    {
        Ok(_) => format!("已{}申请 {}。", if approve { "同意" } else { "拒绝" }, flag),
        Err(error) => format!("处理申请失败：{}", error.message),
    }
}

async fn handle_request(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) {
    let eff = if let Some(g) = event.group_id.as_deref() {
        cfg.for_group(g)
    } else {
        cfg.for_group("")
    };
    if !cfg.enabled || !eff.approve {
        return;
    }
    let ty = event
        .payload
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("");
    if ty == "guild-request" {
        return;
    }
    if let Some(sub) = event.payload.get("sub_type").and_then(Value::as_str) {
        if !matches!(sub, "add" | "apply") {
            return;
        }
    }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return;
    };
    let flag = if !event.message_id.is_empty() {
        event.message_id.clone()
    } else {
        event
            .payload
            .pointer("/message/id")
            .map(id_value)
            .unwrap_or_default()
    };
    if flag.is_empty() {
        return;
    }
    let comment_raw = event
        .payload
        .pointer("/message/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    let comment = normalize_answer(comment_raw);
    let keywords: Vec<String> = eff
        .keywords
        .iter()
        .map(|k| normalize_answer(k))
        .filter(|k| !k.is_empty())
        .collect();
    let matched = keywords.is_empty() || keywords.iter().any(|k| comment.contains(k));
    if !matched && !cfg.approve.reject {
        ctx.log(
            "info",
            &format!(
                "welcome request group={group} user={} comment mismatch, left for admin",
                event.user_id
            ),
        );
        return;
    }
    let mut params = json!({"message_id": flag, "approve": matched});
    if !matched {
        params["comment"] = json!(cfg.approve.reject_message.clone());
    }
    let mut result = satori_call(
        ctx,
        &event.login_id,
        &event.platform,
        "guild.member.approve",
        params.clone(),
        10_000,
    )
    .await;
    if result.is_err() {
        tokio::time::sleep(Duration::from_millis(700)).await;
        result = satori_call(
            ctx,
            &event.login_id,
            &event.platform,
            "guild.member.approve",
            params,
            10_000,
        )
        .await;
    }
    match result {
        Ok(_) => ctx.log(
            "info",
            &format!(
                "welcome request group={group} user={} auto={}",
                event.user_id,
                if matched { "approve" } else { "reject" }
            ),
        ),
        Err(error) => ctx.log(
            "warn",
            &format!(
                "welcome request approve failed group={group}: {}",
                error.message
            ),
        ),
    }
}

// ==================== 事件处理 ====================

async fn handle_join(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return;
    };
    let user_id = if !event.user_id.is_empty() {
        event.user_id.clone()
    } else {
        state_text(
            &event.payload,
            &["/member/user/id", "/user/id", "/satori_qq/actual_user_id"],
        )
    };
    if user_id.is_empty() {
        return;
    }
    let eff = cfg.for_group(group);
    let dest = Dest::from_event(event, group);
    let (group_name, member_count) =
        group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
    let name = display_name(
        ctx,
        &event.login_id,
        &event.platform,
        group,
        &user_id,
        &event.payload,
    )
    .await;
    let mut created: Option<Pending> = None;
    if eff.verify {
        // 机器人不是管理员时验证不生效（身份未知时照常发，处罚前再核）
        let role = own_role(ctx, &event.login_id, &event.platform, group, &event.self_id).await;
        let allowed = !(role.is_some() && !role_is_staff(role.as_deref()));
        if allowed {
            let (mode, answers, question) = challenge(&eff.mode, &eff.answers, cfg);
            let mut p = Pending {
                login_id: event.login_id.clone(),
                platform: event.platform.clone(),
                self_id: event.self_id.clone(),
                group: group.to_string(),
                user_id: user_id.clone(),
                name: name.clone(),
                joined_at: now_secs(),
                deadline: now_secs() + cfg.verify.timeout_seconds as i64,
                started: false,
                answers,
                mode,
                question,
                reminded: Vec::new(),
                notices: Vec::new(),
                wrong: 0,
                hinted_at: 0,
                welcome: None,
                wait_id: String::new(),
                wait_until_ms: 0,
            };
            let spoke_before = {
                STATE
                    .lock()
                    .await
                    .spoke
                    .get(&pending_key(&event.self_id, group, &user_id))
                    .copied()
                    .unwrap_or(0)
                    > p.joined_at
            };
            if spoke_before && p.mode == "any" {
                ctx.log(
                    "info",
                    &format!("welcome early pass group={group} user={user_id}"),
                );
            } else {
                let waiter = submit_waiter(ctx, &p, (p.deadline - now_secs()) * 1000).await;
                if let Some((wid, until)) = waiter {
                    p.wait_id = wid;
                    p.wait_until_ms = until;
                }
                created = Some(p.clone());
                let mut st = STATE.lock().await;
                st.pending.retain(|x| {
                    !(x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
                });
                st.pending.push(p);
                persist_state(ctx, &st).await;
            }
        }
    }
    let (welcome_sent, sent_at) = if eff.join || eff.verify {
        let base = created.clone().unwrap_or_else(|| Pending {
            login_id: event.login_id.clone(),
            platform: event.platform.clone(),
            self_id: event.self_id.clone(),
            group: group.to_string(),
            user_id: user_id.clone(),
            name: name.clone(),
            joined_at: now_secs(),
            deadline: now_secs() + cfg.verify.timeout_seconds as i64,
            started: false,
            answers: Vec::new(),
            mode: "any".into(),
            question: String::new(),
            reminded: Vec::new(),
            notices: Vec::new(),
            wrong: 0,
            hinted_at: 0,
            welcome: None,
            wait_id: String::new(),
            wait_until_ms: 0,
        });
        let known_avatar = event
            .payload
            .pointer("/user/avatar")
            .or_else(|| event.payload.pointer("/member/user/avatar"))
            .and_then(Value::as_str);
        match send_prompt_and_welcome(
            ctx,
            cfg,
            &base,
            &dest,
            &group_name,
            member_count,
            &event.payload,
            known_avatar,
        )
        .await
        {
            Ok(sent) => sent
                .map(|(id, at)| (Some(id), at))
                .unwrap_or((None, now_secs())),
            Err(error) => {
                ctx.log("warn", &format!("welcome send failed: {error}"));
                (None, now_secs())
            }
        }
    } else {
        (None, now_secs())
    };
    if let Some(p) = created {
        let mut st = STATE.lock().await;
        if let Some(cur) = st
            .pending
            .iter_mut()
            .find(|x| x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
        {
            cur.started = welcome_sent.is_some();
            cur.welcome = welcome_sent.map(|id| (id, sent_at));
            if cur.started {
                cur.deadline = sent_at + cfg.verify.timeout_seconds as i64;
            }
            persist_state(ctx, &st).await;
        }
    }
    ctx.log(
        "info",
        &format!(
            "welcome join group={group} user={user_id} verify={} join={}",
            eff.verify, eff.join
        ),
    );
}

async fn handle_leave(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return;
    };
    let user_id = if !event.user_id.is_empty() {
        event.user_id.clone()
    } else {
        state_text(&event.payload, &["/member/user/id", "/user/id"])
    };
    if user_id.is_empty() {
        return;
    }
    let gone = {
        let mut st = STATE.lock().await;
        let idx = st
            .pending
            .iter()
            .position(|p| p.self_id == event.self_id && p.group == group && p.user_id == user_id);
        let p = idx.map(|i| st.pending.remove(i));
        st.spoke
            .remove(&pending_key(&event.self_id, group, &user_id));
        if p.is_some() {
            persist_state(ctx, &st).await;
        }
        p
    };
    if let Some(p) = gone {
        drop_pending(ctx, &p).await;
        ctx.log(
            "info",
            &format!("welcome pending left group={group} user={user_id}"),
        );
    }
    forget_record(ctx, &event.self_id, group, &user_id).await;
    let eff = cfg.for_group(group);
    if !eff.leave {
        return;
    }
    let operator = state_text(
        &event.payload,
        &["/operator_id", "/operator/id", "/member/operator_id"],
    );
    let kicked = !operator.is_empty() && operator != user_id;
    if kicked && operator == event.self_id {
        let mut st = STATE.lock().await;
        if let Some(pos) = st
            .expected
            .iter()
            .position(|(g, u, _)| g == group && u == &user_id)
        {
            st.expected.remove(pos);
            persist_state(ctx, &st).await;
            return;
        }
    }
    let template = if kicked {
        eff.kicked_text.clone()
    } else {
        eff.leave_text.clone()
    };
    let Some(tpl) = template.pick() else {
        return;
    };
    let dest = Dest::from_event(event, group);
    let (group_name, member_count) =
        group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
    let name = display_name(
        ctx,
        &event.login_id,
        &event.platform,
        group,
        &user_id,
        &event.payload,
    )
    .await;
    let op_name = if kicked {
        display_name(
            ctx,
            &event.login_id,
            &event.platform,
            group,
            &operator,
            &Value::Null,
        )
        .await
    } else {
        String::new()
    };
    let mut vars = template_vars(
        cfg,
        group,
        &group_name,
        group,
        member_count,
        &user_id,
        &name,
    );
    vars.set_mut("operator", op_name);
    let avatars = avatar_urls_for(&event.platform, std::slice::from_ref(&user_id), None);
    let comp = compose_pieces(&tpl, &vars, std::slice::from_ref(&user_id), &[], &avatars);
    let op_id = format!("welcome-farewell:{}:{}:{}", group, user_id, event.event_id);
    let _ = send_composed(ctx, &dest, &comp, None, &op_id, cfg.leave.recall_seconds).await;
}

async fn handle_matched(ctx: &PluginContext, cfg: &Config, data: Value) {
    let Some(wait_id) = data
        .get("wait_id")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return;
    };
    let event_val = data.get("event").cloned().unwrap_or(Value::Null);
    let text = event_val
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let segments = event_val.get("segments").cloned().unwrap_or(Value::Null);
    let payload = event_val.get("payload").cloned().unwrap_or(Value::Null);
    let body = !text.trim().is_empty() || segments.as_array().is_some_and(|a| !a.is_empty());
    let group = event_val
        .get("group_id")
        .and_then(Value::as_str)
        .or_else(|| event_val.get("channel_id").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let user_id = event_val
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let message_id = event_val
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let now = now_secs();
    enum Action {
        Ignore,
        Early,
        Passed(Pending),
        Out(Pending),
        Hint(Pending),
    }
    let action = {
        let mut st = STATE.lock().await;
        let Some(idx) = st.pending.iter().position(|p| p.wait_id == wait_id) else {
            return;
        };
        let started = st.pending[idx].started;
        let is_any = st.pending[idx].mode == "any";
        let passed = is_any || passes(&st.pending[idx], &text);
        let mut action = Action::Ignore;
        if !started {
            if passed {
                let _removed = st.pending.remove(idx);
                action = Action::Early;
            }
        } else if passed {
            let removed = st.pending.remove(idx);
            action = Action::Passed(removed);
        } else if normalize_answer(&text).is_empty() {
            if body && st.pending[idx].hinted_at <= now - 15 {
                st.pending[idx].hinted_at = now;
                action = Action::Hint(st.pending[idx].clone());
            }
        } else {
            st.pending[idx].wrong += 1;
            let limit = cfg.verify.attempts;
            if limit > 0 && st.pending[idx].wrong >= limit {
                let removed = st.pending.remove(idx);
                action = Action::Out(removed);
            } else if st.pending[idx].hinted_at <= now - 15 {
                st.pending[idx].hinted_at = now;
                action = Action::Hint(st.pending[idx].clone());
            }
        }
        if matches!(action, Action::Ignore) {
            if let Some(cur) = st
                .pending
                .iter_mut()
                .find(|p| p.user_id == user_id && p.group == group)
            {
                let remaining = (cur.deadline - now).max(1) * 1000;
                cur.wait_id.clear();
                let waiter = submit_waiter(ctx, cur, remaining).await;
                if let Some((wid, until)) = waiter {
                    cur.wait_id = wid;
                    cur.wait_until_ms = until;
                }
            }
        }
        persist_state(ctx, &st).await;
        action
    };
    let _ = payload;
    match action {
        Action::Early => {
            ctx.log(
                "info",
                &format!("welcome early verified group={group} user={user_id}"),
            );
            return;
        }
        Action::Passed(p) => {
            let dest = Dest {
                platform: p.platform.clone(),
                login_id: p.login_id.clone(),
                group: p.group.clone(),
            };
            let (gn, _) = group_info(ctx, &p.login_id, &p.platform, &p.group, &Value::Null).await;
            pass_pending(ctx, cfg, p, &dest, &gn).await;
            return;
        }
        Action::Out(p) => {
            let dest = Dest {
                platform: p.platform.clone(),
                login_id: p.login_id.clone(),
                group: p.group.clone(),
            };
            let (gn, _) = group_info(ctx, &p.login_id, &p.platform, &p.group, &Value::Null).await;
            expire_pending(ctx, cfg, p, "attempts", &dest, &gn).await;
            return;
        }
        Action::Hint(p) => {
            let dest = Dest {
                platform: p.platform.clone(),
                login_id: p.login_id.clone(),
                group: p.group.clone(),
            };
            let (gn, _) = group_info(ctx, &p.login_id, &p.platform, &p.group, &Value::Null).await;
            if let Some(mid) = wrong_hint(ctx, cfg, &p, &dest, &gn).await {
                let mut st = STATE.lock().await;
                if let Some(cur) = st
                    .pending
                    .iter_mut()
                    .find(|x| x.user_id == p.user_id && x.group == p.group)
                {
                    let stale = std::mem::replace(&mut cur.notices, vec![mid]);
                    cur.wait_id.clear();
                    cur.wait_until_ms = 0;
                    persist_state(ctx, &st).await;
                    drop(st);
                    delete_notices(ctx, &p.login_id, &p.group, stale).await;
                }
            }
            // 答错后立刻重新挂一个等待，避免下一条回复落在 tick 重挂之前
            {
                let mut st = STATE.lock().await;
                let idx = st
                    .pending
                    .iter()
                    .position(|x| x.user_id == p.user_id && x.group == p.group);
                if let Some(idx) = idx {
                    let remaining = (st.pending[idx].deadline - now_secs()).max(1) * 1000;
                    let waiter = submit_waiter(ctx, &st.pending[idx].clone(), remaining).await;
                    if let Some((wid, until)) = waiter {
                        st.pending[idx].wait_id = wid;
                        st.pending[idx].wait_until_ms = until;
                        persist_state(ctx, &st).await;
                    }
                }
            }
            return;
        }
        Action::Ignore => {}
    }
    // 撤回验证通过前未验证成员的发言
    if cfg.verify.recall_unverified && !message_id.is_empty() {
        let login = event_val
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        let platform = event_val
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("");
        let mut params = json!({
            "method": "message.delete",
            "params": {"message_id": message_id, "channel_id": group, "group_id": group, "guild_id": group},
        });
        if !login.is_empty() {
            params["login_id"] = json!(login);
        }
        if !platform.is_empty() {
            params["platform"] = json!(platform);
        }
        let _ = ctx.call("satori_api", params).await;
        let _ = body;
    }
}

async fn expire_due(ctx: &PluginContext, cfg: &Config) {
    let now = now_secs();
    let nowm = now_ms();
    let due: Vec<Pending> = {
        let st = STATE.lock().await;
        st.pending
            .iter()
            .filter(|p| {
                if !p.started {
                    p.deadline <= now
                } else {
                    p.deadline <= now
                        || (p.wait_id.is_empty() || p.wait_until_ms <= nowm + 1000) && false
                }
            })
            .cloned()
            .collect()
    };
    let mut expired = Vec::new();
    for p in due {
        if !p.started {
            let mut st = STATE.lock().await;
            st.pending.retain(|x| {
                !(x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
            });
            persist_state(ctx, &st).await;
            drop(st);
            drop_pending(ctx, &p).await;
        } else {
            let eff = cfg.for_group(&p.group);
            if !eff.verify {
                let mut st = STATE.lock().await;
                st.pending.retain(|x| {
                    !(x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
                });
                persist_state(ctx, &st).await;
                drop(st);
                drop_pending(ctx, &p).await;
            } else {
                let mut st = STATE.lock().await;
                st.pending.retain(|x| {
                    !(x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
                });
                persist_state(ctx, &st).await;
                drop(st);
                expired.push(p);
            }
        }
    }
    for p in expired {
        let dest = Dest {
            platform: p.platform.clone(),
            login_id: p.login_id.clone(),
            group: p.group.clone(),
        };
        let (gn, _) = group_info(ctx, &p.login_id, &p.platform, &p.group, &Value::Null).await;
        expire_pending(ctx, cfg, p, "timeout", &dest, &gn).await;
    }
}

async fn tick(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) {
    ensure_state(ctx).await;
    let now = now_secs();
    let nowm = now_ms();
    // 1) 到期撤回
    let recalls = {
        let mut st = STATE.lock().await;
        let mut due = Vec::new();
        st.recalls.retain(|r| {
            if r.at <= now {
                due.push(r.clone());
                false
            } else {
                true
            }
        });
        if !due.is_empty() {
            persist_state(ctx, &st).await;
        }
        due
    };
    for r in recalls {
        let _ = ctx.call("satori_api", json!({
            "method": "message.delete", "login_id": r.login_id, "platform": r.platform,
            "params": {"message_id": r.message_id, "channel_id": r.group, "group_id": r.group, "guild_id": r.group},
        })).await;
    }
    // 2) pending：扩期重挂 matcher、提醒、超时
    let snapshot = { STATE.lock().await.pending.clone() };
    let mut remind_due: Vec<Pending> = Vec::new();
    let mut expire_due: Vec<Pending> = Vec::new();
    for p in snapshot {
        let eff = cfg.for_group(&p.group);
        if !cfg.enabled || !eff.verify {
            let mut st = STATE.lock().await;
            st.pending.retain(|x| {
                !(x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
            });
            persist_state(ctx, &st).await;
            drop(st);
            drop_pending(ctx, &p).await;
            continue;
        }
        if !p.started {
            if p.deadline <= now {
                let mut st = STATE.lock().await;
                st.pending.retain(|x| {
                    !(x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
                });
                persist_state(ctx, &st).await;
                drop(st);
                drop_pending(ctx, &p).await;
            }
            continue;
        }
        if p.deadline <= now {
            expire_due.push(p.clone());
            continue;
        }
        let remaining = p.deadline - now;
        let mut points: Vec<u64> = cfg.verify.remind_seconds.clone();
        points.sort_unstable_by(|a, b| b.cmp(a));
        let due_point = points
            .iter()
            .copied()
            .filter(|pt| remaining <= *pt as i64 && !p.reminded.contains(pt))
            .min();
        if let Some(point) = due_point {
            let mut st = STATE.lock().await;
            let idx = st.pending.iter().position(|x| {
                x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id
            });
            if let Some(idx) = idx {
                for skipped in points.iter().filter(|q| **q >= point) {
                    if !st.pending[idx].reminded.contains(skipped) {
                        st.pending[idx].reminded.push(*skipped);
                    }
                }
                let cloned = st.pending[idx].clone();
                persist_state(ctx, &st).await;
                remind_due.push(cloned);
            }
        }
        if p.wait_id.is_empty() || p.wait_until_ms <= nowm + 1000 {
            let mut st = STATE.lock().await;
            if let Some(cur) = st
                .pending
                .iter_mut()
                .find(|x| x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id)
            {
                let remaining_ms = (cur.deadline - now).max(1) * 1000;
                if let Some((wid, until)) = submit_waiter(ctx, cur, remaining_ms).await {
                    cur.wait_id = wid;
                    cur.wait_until_ms = until;
                    persist_state(ctx, &st).await;
                }
            }
        }
    }
    for p in expire_due {
        let mut st = STATE.lock().await;
        st.pending
            .retain(|x| !(x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id));
        persist_state(ctx, &st).await;
        drop(st);
        let dest = Dest {
            platform: p.platform.clone(),
            login_id: p.login_id.clone(),
            group: p.group.clone(),
        };
        let (gn, _) = group_info(ctx, &p.login_id, &p.platform, &p.group, &Value::Null).await;
        expire_pending(ctx, cfg, p, "timeout", &dest, &gn).await;
    }
    // 3) 合并提醒：按账号/群分组后逐群发一条
    if !remind_due.is_empty() {
        let mut groups: BTreeMap<(String, String, String), Vec<Pending>> = BTreeMap::new();
        for p in remind_due {
            groups
                .entry((p.login_id.clone(), p.platform.clone(), p.group.clone()))
                .or_default()
                .push(p);
        }
        for ((login_id, platform, group), people) in groups {
            let mut st = STATE.lock().await;
            let mut stale: Vec<String> = Vec::new();
            st.reminders.retain(|r| {
                if r.login_id == login_id && r.group == group {
                    if !r.message_id.is_empty() {
                        stale.push(r.message_id.clone());
                    }
                    false
                } else {
                    true
                }
            });
            st.spoke.retain(|_, at| now - *at < 3600);
            persist_state(ctx, &st).await;
            drop(st);
            delete_notices(ctx, &login_id, &group, stale).await;
            let Some(tpl) = cfg.verify.remind_text.pick() else {
                continue;
            };
            let (gn, _) = group_info(ctx, &login_id, &platform, &group, &Value::Null).await;
            let mut sections: BTreeMap<(String, String, String, String, bool), Vec<Pending>> =
                BTreeMap::new();
            for p in &people {
                let remaining = (p.deadline - now).max(0);
                let rounded = if remaining >= 120 {
                    remaining / 60 * 60
                } else {
                    ((remaining + 9) / 10) * 10
                };
                let task = task_text(cfg, &p.mode, &p.answers, &p.question);
                let answer = if p.mode == "math" {
                    p.question.clone()
                } else {
                    p.answers.first().cloned().unwrap_or_default()
                };
                let punish = punish_text(cfg, &cfg.verify.action, cfg.verify.mute_seconds);
                sections
                    .entry((
                        duration_text(rounded as u64),
                        task,
                        answer,
                        punish,
                        p.mode == "any",
                    ))
                    .or_default()
                    .push(p.clone());
            }
            let mut xml = String::new();
            let mut all_users: Vec<String> = Vec::new();
            for ((rem, task, answer, punish, _), group_people) in sections {
                let mut vars = cfg.vars(&group);
                vars.set_mut("group", gn.clone());
                vars.set_mut("group_id", group.clone());
                vars.set_mut(
                    "name",
                    group_people
                        .iter()
                        .map(|p| {
                            if p.name.trim().is_empty() {
                                p.user_id.clone()
                            } else {
                                p.name.clone()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("、"),
                );
                vars.set_mut("remaining", rem);
                vars.set_mut("timeout", duration_text(cfg.verify.timeout_seconds));
                vars.set_mut("task", task);
                vars.set_mut("answer", answer);
                vars.set_mut("punish", punish);
                let at_users: Vec<String> =
                    group_people.iter().map(|p| p.user_id.clone()).collect();
                let comp = compose_pieces(&tpl, &vars, &at_users, &[], &[]);
                if comp.visible && !comp.xml.is_empty() {
                    if !xml.is_empty() {
                        xml.push('\n');
                    }
                    xml.push_str(&comp.xml);
                    all_users.extend(at_users);
                }
            }
            if xml.is_empty() {
                continue;
            }
            let dest = Dest {
                platform: platform.clone(),
                login_id: login_id.clone(),
                group: group.clone(),
            };
            let op = format!("welcome-remind:{}:{}:{}", group, people[0].joined_at, now);
            let comp = Composed {
                xml,
                images: Vec::new(),
                visible: true,
            };
            if let Ok(ids) = send_composed(ctx, &dest, &comp, None, &op, 0).await {
                if let Some(mid) = ids.first().cloned() {
                    let mut st = STATE.lock().await;
                    st.reminders.push(Reminder {
                        login_id,
                        platform,
                        group,
                        message_id: mid,
                        users: all_users,
                        at: now,
                    });
                    persist_state(ctx, &st).await;
                }
            }
        }
    }
}

async fn handle_verify_message(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) -> bool {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    let user_id = if event.user_id.is_empty() {
        return false;
    } else {
        event.user_id.clone()
    };
    let now = now_secs();
    let body =
        !event.text.trim().is_empty() || event.segments.as_array().is_some_and(|a| !a.is_empty());
    enum Step {
        None,
        Early,
        Pass(Pending),
        Out(Pending),
        Hint(Pending),
    }
    let step = {
        let mut st = STATE.lock().await;
        let idx = st
            .pending
            .iter()
            .position(|p| p.self_id == event.self_id && p.group == group && p.user_id == user_id);
        if let Some(idx) = idx {
            let started = st.pending[idx].started;
            let passed = st.pending[idx].mode == "any" || passes(&st.pending[idx], &event.text);
            let mut step = Step::None;
            if !started {
                if passed {
                    st.pending.remove(idx);
                    persist_state(ctx, &st).await;
                    step = Step::Early;
                }
            } else if passed {
                let p2 = st.pending.remove(idx);
                persist_state(ctx, &st).await;
                step = Step::Pass(p2);
            } else if normalize_answer(&event.text).is_empty() {
                if body && st.pending[idx].hinted_at <= now - 15 {
                    st.pending[idx].hinted_at = now;
                    let c = st.pending[idx].clone();
                    persist_state(ctx, &st).await;
                    step = Step::Hint(c);
                }
            } else {
                st.pending[idx].wrong += 1;
                let limit = cfg.verify.attempts;
                if limit > 0 && st.pending[idx].wrong >= limit {
                    let p2 = st.pending.remove(idx);
                    persist_state(ctx, &st).await;
                    step = Step::Out(p2);
                } else if st.pending[idx].hinted_at <= now - 15 {
                    st.pending[idx].hinted_at = now;
                    let c = st.pending[idx].clone();
                    persist_state(ctx, &st).await;
                    step = Step::Hint(c);
                }
            }
            step
        } else {
            st.spoke
                .insert(pending_key(&event.self_id, group, &user_id), now);
            Step::None
        }
    };
    match step {
        Step::None => {}
        Step::Early => {
            ctx.log(
                "info",
                &format!("welcome early verified group={group} user={user_id}"),
            );
            return false;
        }
        Step::Pass(p) => {
            let dest = Dest::from_event(event, group);
            let (gn, _) =
                group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
            pass_pending(ctx, cfg, p, &dest, &gn).await;
            return cfg.verify.recall_unverified;
        }
        Step::Out(p) => {
            let dest = Dest::from_event(event, group);
            let (gn, _) =
                group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
            expire_pending(ctx, cfg, p, "attempts", &dest, &gn).await;
            return cfg.verify.recall_unverified;
        }
        Step::Hint(p) => {
            let dest = Dest::from_event(event, group);
            let (gn, _) =
                group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
            if let Some(mid) = wrong_hint(ctx, cfg, &p, &dest, &gn).await {
                let mut st = STATE.lock().await;
                if let Some(cur) = st.pending.iter_mut().find(|x| {
                    x.self_id == p.self_id && x.group == p.group && x.user_id == p.user_id
                }) {
                    let stale = std::mem::replace(&mut cur.notices, vec![mid]);
                    persist_state(ctx, &st).await;
                    drop(st);
                    delete_notices(ctx, &p.login_id, &p.group, stale).await;
                }
            }
            return false;
        }
    }
    if cfg.verify.recall_unverified && !event.message_id.is_empty() {
        let _ = ctx.call("satori_api", json!({
            "method": "message.delete",
            "params": {"message_id": event.message_id, "channel_id": event.channel_id, "group_id": group, "guild_id": group},
        })).await;
        return true;
    }
    false
}

// ==================== 指令与面板 ====================

async fn status_text(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) -> String {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return "欢迎设置在群里查看。".into();
    };
    let eff = cfg.for_group(group);
    let onoff = |b: bool| if b { "开" } else { "关" };
    let mut lines = vec!["本群的入群欢迎".to_string()];
    let mut j = format!("· 欢迎：{}", onoff(eff.join && !eff.join_text.silent()));
    if eff.join && !eff.join_text.silent() {
        let mut bits = vec![format!("{} 种说法随机发", eff.join_text.count())];
        if !eff.images.is_empty() {
            bits.push(format!("配图 {} 张", eff.images.len()));
        }
        if cfg.join.recall_seconds > 0 {
            bits.push(format!("{}后撤回", duration_text(cfg.join.recall_seconds)));
        }
        j.push_str(&format!("（{}）", bits.join("，")));
    }
    lines.push(j);
    lines.push(format!("· 送别：{}", onoff(eff.leave)));
    if eff.verify {
        let mode = match eff.mode.as_str() {
            "code" => "回验证码".to_string(),
            "math" => "算一道加法".to_string(),
            "answer" => "发口令".to_string(),
            _ => "说任意一句话".to_string(),
        };
        lines.push(format!(
            "· 入群验证：{mode}，{}内完成，超时{}",
            duration_text(cfg.verify.timeout_seconds),
            punish_text(cfg, &cfg.verify.action, cfg.verify.mute_seconds)
        ));
    } else {
        lines.push("· 入群验证：关".into());
    }
    lines.push(format!("· 申请审批：{}", onoff(eff.approve)));
    let st = STATE.lock().await;
    let pending: Vec<&Pending> = st
        .pending
        .iter()
        .filter(|p| p.group == group && p.self_id == event.self_id)
        .collect();
    if !pending.is_empty() {
        let names: Vec<String> = pending
            .iter()
            .map(|p| {
                format!(
                    "{}（{}）",
                    p.name,
                    if p.started {
                        "验证中"
                    } else {
                        "等待欢迎发出"
                    }
                )
            })
            .collect();
        lines.push(format!(
            "· 待验证 {} 人：{}",
            pending.len(),
            names.join("、")
        ));
    }
    drop(st);
    let archived = {
        ensure_records(ctx).await;
        RECORDS
            .lock()
            .await
            .iter()
            .filter(|r| r.group == group && r.self_id == event.self_id)
            .count()
    };
    if archived > 0 {
        lines.push(format!(
            "· 验证留档 {} 人：发「欢迎 记录」分页查看；未通过验证不等于潜水",
            archived
        ));
    }
    lines.push("发「欢迎 预览」看看新人会收到什么。".into());
    lines.join("\n")
}

async fn preview(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    what: &str,
) -> Result<String, String> {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return Err("预览只能在群里用。".into());
    };
    let eff = cfg.for_group(group);
    let (tpl, images): (Template, Vec<String>) = match what.trim() {
        "" | "欢迎" => (eff.join_text.clone(), eff.images.clone()),
        "送别" | "退群" => (eff.leave_text.clone(), Vec::new()),
        "移出" | "踢" => (eff.kicked_text.clone(), Vec::new()),
        "验证" => (cfg.verify.prompt_text.clone(), Vec::new()),
        "提醒" | "倒计时" => (cfg.verify.remind_text.clone(), Vec::new()),
        "答错" => (cfg.verify.wrong_text.clone(), Vec::new()),
        "通过" => (cfg.verify.pass_text.clone(), Vec::new()),
        "超时" | "失败" => (cfg.verify.fail_text.clone(), Vec::new()),
        other => return Err(format!("没有「{other}」这条提示。")),
    };
    let Some(text) = tpl.pick() else {
        return Err("这条提示留空了，真遇到时不会发".into());
    };
    let (group_name, count) =
        group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
    let name = display_name(
        ctx,
        &event.login_id,
        &event.platform,
        group,
        &event.user_id,
        &event.payload,
    )
    .await;
    let (mode, answers, question) = challenge(&eff.mode, &eff.answers, cfg);
    let sample = Pending {
        login_id: event.login_id.clone(),
        platform: event.platform.clone(),
        self_id: event.self_id.clone(),
        group: group.to_string(),
        user_id: event.user_id.clone(),
        name: name.clone(),
        joined_at: now_secs(),
        deadline: now_secs() + cfg.verify.timeout_seconds as i64,
        started: true,
        answers,
        mode,
        question,
        reminded: Vec::new(),
        notices: Vec::new(),
        wrong: 1,
        hinted_at: 0,
        welcome: None,
        wait_id: String::new(),
        wait_until_ms: 0,
    };
    let mut vars = phrase_vars(cfg, &sample, &group_name);
    vars.set_mut("group", group_name.clone());
    vars.set_mut("group_id", group.to_string());
    vars.set_mut(
        "member_count",
        count.map(|n| n.to_string()).unwrap_or_default(),
    );
    vars.set_mut("user_id", event.user_id.clone());
    vars.set_mut("name", name.clone());
    let rem = cfg
        .verify
        .remind_seconds
        .iter()
        .copied()
        .max()
        .unwrap_or(60)
        .min(cfg.verify.timeout_seconds);
    vars.set_mut("remaining", duration_text(rem));
    let avatars = avatar_urls_for(
        &event.platform,
        std::slice::from_ref(&event.user_id),
        event
            .payload
            .pointer("/user/avatar")
            .and_then(Value::as_str),
    );
    let mut comp = compose_pieces(
        &text,
        &vars,
        std::slice::from_ref(&event.user_id),
        &images,
        &avatars,
    );
    if matches!(what.trim(), "" | "欢迎") && eff.verify {
        if let Some(prompt_tpl) = cfg.verify.prompt_text.pick() {
            let pv = phrase_vars(cfg, &sample, &group_name);
            let prompt = compose_pieces(
                &prompt_tpl,
                &pv,
                std::slice::from_ref(&event.user_id),
                &[],
                &[],
            );
            if prompt.visible && !prompt.xml.is_empty() {
                if !comp.xml.is_empty() {
                    comp.xml.push('\n');
                }
                comp.xml.push_str(&prompt.xml);
            }
        }
    }
    if !comp.visible {
        return Err("这条提示渲染出来是空的".into());
    }
    let dest = Dest::from_event(event, group);
    let op = format!("welcome-preview:{}:{}:{}", group, event.user_id, now_ms());
    send_composed(ctx, &dest, &comp, Some(&event.message_id), &op, 0)
        .await
        .map_err(|e| format!("没发出去：{e}"))?;
    Ok(String::new())
}

async fn usage() -> String {
    "「欢迎」看本群的欢迎与验证设置、待验证名单\n\
     「欢迎 预览」把欢迎对自己发一遍；也可以预览 送别、移出、验证、提醒、答错、通过、超时\n\
     「欢迎 放行 @某人」让待验证的新人直接通过\n\
     「欢迎 记录 [页码]」查看未通过验证的留档并核对可复核移出成员\n\
     「欢迎 记录 清除 1-20 25」按编号批量清除留档，也可「全部」「全部 除 3 7」；回「确认清除」才删\n\
     「欢迎 记录 移出 1-3」选择刚查看页面里可复核移出的人，再回「确认移出」；可发「欢迎 记录 取消移出」「欢迎 记录 进度」「欢迎 记录 停止移出」"
        .to_string()
}

async fn run_command(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    args: &str,
) -> Option<String> {
    let group = event.group_id.clone().unwrap_or_default();
    let args = args.trim();
    let (word, rest) = args
        .split_once(char::is_whitespace)
        .map_or((args, ""), |(w, r)| (w, r.trim()));
    // 兼容 3.x 设置指令
    if args.is_empty() || matches!(args, "状态" | "设置" | "列表") {
        return Some(status_text(ctx, cfg, event).await);
    }
    if args == "帮助" || args == "help" || args == "-h" {
        return Some(usage().await);
    }
    if args == "预览" || args.starts_with("预览 ") || matches!(word, "预览" | "试试" | "测试")
    {
        let what = if word == "预览" { rest } else { "" };
        return Some(match preview(ctx, cfg, event, what).await {
            Ok(t) if t.is_empty() => String::new(),
            Ok(t) => t,
            Err(e) => e,
        });
    }
    if let Some(text) = args.strip_prefix("设置欢迎语") {
        let text = text.trim();
        if text.is_empty() {
            return Some("用法：欢迎 设置欢迎语 <内容>".into());
        }
        return Some(
            match save_config_patch(ctx, json!({"welcome_text": text, "join": {"text": [text]}}))
                .await
            {
                Ok(_) => "已更新欢迎语".into(),
                Err(e) => format!("保存失败：{e}"),
            },
        );
    }
    if args == "关闭验证" {
        return Some(
            match save_config_patch(
                ctx,
                json!({"verify_enabled": false, "verify": {"enabled": false}}),
            )
            .await
            {
                Ok(_) => "已关闭入群验证".into(),
                Err(e) => format!("保存失败：{e}"),
            },
        );
    }
    if let Some(rest) = args.strip_prefix("设置验证") {
        let rest = rest.trim();
        let pair = rest.split_once('|').or_else(|| rest.split_once('｜'));
        let Some((q, a)) = pair else {
            return Some("用法：欢迎 设置验证 <问题>|<答案>".into());
        };
        let (q, a) = (q.trim(), a.trim());
        if q.is_empty() || a.is_empty() {
            return Some("用法：欢迎 设置验证 <问题>|<答案>".into());
        }
        let prompt = format!("{{at}} {q}");
        return Some(match save_config_patch(ctx, json!({
            "verify_enabled": true, "verify_question": q, "verify_answer": a,
            "verify": {"enabled": true, "mode": "answer", "answers": [a], "prompt_text": [prompt]},
        })).await {
            Ok(_) => format!("已开启入群验证：{q}（答案：{a}）"),
            Err(e) => format!("保存失败：{e}"),
        });
    }
    if matches!(word, "申请" | "申请列表") {
        return Some(list_requests(ctx, cfg, event).await);
    }
    if matches!(word, "放行" | "通过") {
        let at_ids: Vec<String> = event
            .segments
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|s| s.get("type").and_then(Value::as_str) == Some("at"))
                    .filter_map(|s| {
                        s.pointer("/data/id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut ids: Vec<String> = at_ids;
        for token in rest.split_whitespace() {
            if !token.is_empty() && !token.chars().all(|c| c.is_ascii_digit()) {
                ids.push(token.trim_start_matches('@').to_string());
            }
        }
        let pending_ids: Vec<String> = {
            STATE
                .lock()
                .await
                .pending
                .iter()
                .filter(|p| p.group == group && p.self_id == event.self_id)
                .map(|p| p.user_id.clone())
                .collect()
        };
        let target_ids: Vec<String> = ids
            .iter()
            .filter(|id| pending_ids.contains(id))
            .cloned()
            .collect();
        if !target_ids.is_empty() {
            let mut missed = Vec::new();
            for id in target_ids {
                let p = {
                    let mut st = STATE.lock().await;
                    let idx = st.pending.iter().position(|p| {
                        p.group == group && p.self_id == event.self_id && p.user_id == id
                    });
                    let p = idx.map(|i| st.pending.remove(i));
                    if p.is_some() {
                        persist_state(ctx, &st).await;
                    }
                    p
                };
                if let Some(p) = p {
                    let dest = Dest::from_event(event, &group);
                    let (gn, _) = group_info(
                        ctx,
                        &event.login_id,
                        &event.platform,
                        &group,
                        &event.payload,
                    )
                    .await;
                    pass_pending(ctx, cfg, p, &dest, &gn).await;
                } else {
                    missed.push(id);
                }
            }
            return Some(if missed.is_empty() {
                String::new()
            } else {
                format!("{} 不在本群的待验证名单里", missed.join("、"))
            });
        }
        // 无待验证匹配时：处理入群申请（按编号 / 申请编号）
        let token = rest.split_whitespace().next().unwrap_or(rest).trim();
        if token.is_empty() {
            return Some("要放行谁？发「欢迎 放行 @某人」，或发「欢迎 申请」查看申请编号。".into());
        }
        let flag = if token.chars().all(|c| c.is_ascii_digit()) {
            let idx: usize = token.parse().unwrap_or(0);
            match satori_call(
                ctx,
                &event.login_id,
                &event.platform,
                "internal/request_list",
                json!({"refresh": true}),
                8000,
            )
            .await
            .ok()
            {
                Some(v) => {
                    let items = v
                        .get("result")
                        .and_then(|r| r.get("data"))
                        .or_else(|| v.get("data"))
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    items
                        .get(idx.saturating_sub(1))
                        .and_then(|it| it.pointer("/message/id").map(id_value))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| token.to_string())
                }
                None => token.to_string(),
            }
        } else {
            token.to_string()
        };
        return Some(
            approve_manual(ctx, cfg, event, &flag, word == "通过" || word == "放行").await,
        );
    }
    if matches!(word, "拒绝") {
        if !is_manager(ctx, cfg, event).await {
            return Some("处理入群申请需要群主或管理员。".into());
        }
        let flag = if rest.is_empty() {
            String::new()
        } else {
            rest.split_whitespace().next().unwrap_or(rest).to_string()
        };
        return Some(approve_manual(ctx, cfg, event, &flag, false).await);
    }
    if matches!(word, "记录" | "留档") {
        if rest.is_empty()
            || rest == "查看"
            || rest == "列表"
            || rest.chars().all(|c| c.is_ascii_digit())
        {
            let page = if rest.is_empty() {
                1
            } else {
                rest.parse::<usize>().unwrap_or(1)
            };
            let staff = is_manager(ctx, cfg, event).await;
            let text = show_records(ctx, cfg, event, &group, page, staff).await;
            return Some(text);
        }
        let (op, tail) = rest
            .split_once(char::is_whitespace)
            .map_or((rest, ""), |(o, t)| (o, t.trim()));
        if matches!(op, "清除" | "删除" | "移除") {
            if !is_manager(ctx, cfg, event).await {
                return Some("清除留档需要群主或管理员。".into());
            }
            return Some(handle_record_clear(ctx, cfg, event, &group, tail).await);
        }
        if matches!(
            op,
            "移出"
                | "踢"
                | "复核"
                | "确认清除"
                | "确认移出"
                | "取消移出"
                | "进度"
                | "停止移出"
                | "取消清除"
        ) {
            if op == "进度" {
                return Some(handle_record_review(ctx, cfg, event, &group, tail, "进度").await);
            }
            if !is_manager(ctx, cfg, event).await {
                return Some("复核移出需要群主或管理员。".into());
            }
            if op == "确认清除" || op == "确认移出" || op == "取消移出" || op == "取消清除"
            {
                let txt = if op == "确认移出" {
                    "确认移出"
                } else if op == "确认清除" {
                    "确认清除"
                } else if op == "取消清除" {
                    "取消清除"
                } else {
                    "取消移出"
                };
                return Some(
                    confirm_plan(ctx, cfg, event, &group, &event.user_id, txt)
                        .await
                        .unwrap_or_else(|| "当前没有待确认的留档操作。".into()),
                );
            }
            return Some(handle_record_review(ctx, cfg, event, &group, tail, op).await);
        }
        return Some(format!(
            "不认识的留档用法「{op}」。发「{}{}」查看说明。",
            "",
            usage().await
        ));
    }
    Some(format!("不认识「{word}」\n{}", usage().await))
}

async fn save_config_patch(ctx: &PluginContext, patch: Value) -> Result<(), String> {
    ctx.call_timeout("self_config_update", json!({"config": patch}), 30_000)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

// ==================== 插件入口 ====================

struct Welcome;

#[async_trait::async_trait]
impl Plugin for Welcome {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("welcome manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        ensure_state(ctx).await;
        ensure_records(ctx).await;
        let _ = ctx.kv_del("settings").await;
        register_existing_ticks(ctx).await;
        Ok(())
    }

    async fn on_config_changed(&self, ctx: &PluginContext, _config: Value) {
        register_existing_ticks(ctx).await;
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = {
            let raw = ctx.config();
            serde_json::from_value::<Config>(raw)
                .unwrap_or_default()
                .effective()
        };
        if event.topic == "schedule.tick" {
            ensure_state(ctx).await;
            ensure_records(ctx).await;
            if cfg.enabled {
                tick(ctx, &cfg, &event).await;
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if !event.login_id.is_empty() {
            ensure_tick(ctx, &event.login_id, &event.platform).await;
        }
        match event.topic.as_str() {
            "notice.group_increase" => {
                if cfg.enabled {
                    handle_join(ctx, &cfg, &event).await;
                }
                EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                }
            }
            "notice.group_decrease" => {
                if cfg.enabled {
                    handle_leave(ctx, &cfg, &event).await;
                }
                EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                }
            }
            "request.group" => {
                if cfg.enabled {
                    handle_request(ctx, &cfg, &event).await;
                }
                EventResult::default()
            }
            "message.created" => {
                if !cfg.enabled && event.command.is_none() {
                    return EventResult::default();
                }
                ensure_state(ctx).await;
                ensure_records(ctx).await;
                if cfg.enabled {
                    expire_due(ctx, &cfg).await;
                }
                // 1) 无前缀二次确认
                if event.command.is_none() {
                    let group = event.group_id.clone().unwrap_or_default();
                    let text = event.text.trim().trim_matches(|c: char| {
                        c == '。' || c == '！' || c == '!' || c == '.' || c == ' '
                    });
                    if matches!(text, "确认清除" | "取消清除" | "确认移出" | "取消移出")
                    {
                        if let Some(reply) =
                            confirm_plan(ctx, &cfg, &event, &group, &event.user_id, text).await
                        {
                            if !reply.is_empty() {
                                let _ = ctx.send_text(&reply).await;
                            }
                            return EventResult {
                                action: EventAction::Consume,
                                rewrite_text: None,
                            };
                        }
                    }
                }
                // 2) 入群验证消息（不依赖 matcher 的兜底路径；通常 matcher 已先消费）
                if event.command.is_none()
                    || event.command.as_ref().is_some_and(|c| c.name != "欢迎")
                {
                    let handled = handle_verify_message(ctx, &cfg, &event).await;
                    if handled {
                        return EventResult {
                            action: EventAction::Consume,
                            rewrite_text: None,
                        };
                    }
                }
                // 3) 指令
                let Some(cmd) = event.command.as_ref() else {
                    return EventResult::default();
                };
                if cmd.name != "欢迎" {
                    return EventResult::default();
                }
                let args = cmd.args.trim().to_string();
                if let Some(reply) = run_command(ctx, &cfg, &event, &args).await {
                    if !reply.trim().is_empty() {
                        if let Err(error) = ctx.send_text(&reply).await {
                            ctx.log("error", &format!("welcome command send failed: {error}"));
                        }
                    }
                }
                EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                }
            }
            _ => EventResult::default(),
        }
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        if event != "matcher.matched" {
            return;
        }
        let cfg = {
            let raw = ctx.config();
            serde_json::from_value::<Config>(raw)
                .unwrap_or_default()
                .effective()
        };
        ensure_state(ctx).await;
        ensure_records(ctx).await;
        handle_matched(ctx, &cfg, data).await;
    }

    async fn on_service(
        &self,
        ctx: &PluginContext,
        service: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if service != "welcome_records" {
            return Err(ProtoError::new("not_found", "unknown service"));
        }
        ensure_records(ctx).await;
        match method {
            "marks" => {
                let group = params.get("group").and_then(Value::as_str).unwrap_or("");
                let self_id = params.get("self_id").and_then(Value::as_str).unwrap_or("");
                let records = RECORDS.lock().await;
                let mut out = Map::new();
                for r in records
                    .iter()
                    .filter(|r| r.group == group && (self_id.is_empty() || r.self_id == self_id))
                {
                    out.insert(r.user_id.clone(), json!(r.failed_at));
                }
                Ok(json!({"marks": out}))
            }
            "forget" => {
                let self_id = params.get("self_id").and_then(Value::as_str).unwrap_or("");
                let group = params.get("group").and_then(Value::as_str).unwrap_or("");
                let user_id = params.get("user_id").and_then(Value::as_str).unwrap_or("");
                forget_record(ctx, self_id, group, user_id).await;
                Ok(json!({"ok": true}))
            }
            _ => Err(ProtoError::new("not_found", "unknown method")),
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "welcome_console" {
            return Ok(json!({}));
        }
        let cfg = {
            let raw = ctx.config();
            serde_json::from_value::<Config>(raw)
                .unwrap_or_default()
                .effective()
        };
        ensure_state(ctx).await;
        ensure_records(ctx).await;
        expire_due(ctx, &cfg).await;
        let waiters = STATE.lock().await.pending.len();
        let records = RECORDS.lock().await.clone();
        let summary = format!(
            "欢迎语：{}；送别语：{}；入群验证：{}；待验证：{}；留档：{}",
            cfg.join.text.pick().unwrap_or_default(),
            cfg.leave.text.pick().unwrap_or_default(),
            if cfg.verify.enabled {
                "开启"
            } else {
                "关闭"
            },
            waiters,
            records.len()
        );
        Ok(json!({
            "panel": "welcome_console",
            "enabled": cfg.enabled,
            "welcome_text": cfg.join.text.pick().unwrap_or_default(),
            "farewell_text": cfg.leave.text.pick().unwrap_or_default(),
            "verify_enabled": cfg.verify.enabled,
            "verify_question": cfg.verify.prompt_text.pick().unwrap_or_default(),
            "verify_timeout_seconds": cfg.verify.timeout_seconds,
            "join": cfg.join,
            "leave": cfg.leave,
            "verify": cfg.verify,
            "approve": cfg.approve,
            "images": cfg.join.images,
            "pending_verify": waiters,
            "waiters": waiters,
            "records": records.iter().take(100).cloned().map(|r| json!({
                "self_id": r.self_id, "group": r.group, "user_id": r.user_id, "name": r.name,
                "joined_at": r.joined_at, "failed_at": r.failed_at, "mode": r.mode, "reason": r.reason, "attempts": r.attempts,
            })).collect::<Vec<_>>(),
            "record_count": records.len(),
            "record_days": cfg.verify.record_days,
            "record_review_hours": cfg.verify.record_review_hours,
            "summary": summary,
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "welcome_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        let cfg = {
            serde_json::from_value::<Config>(ctx.config())
                .unwrap_or_default()
                .effective()
        };
        match action {
            "preview" => {
                let tpl = cfg.join.text.pick().unwrap_or_default();
                let mut vars = cfg.vars("");
                vars.set_mut("group", "示例群");
                vars.set_mut("group_id", "123456");
                vars.set_mut("user_id", "10001");
                vars.set_mut("name", "新成员");
                vars.set_mut("timeout", duration_text(cfg.verify.timeout_seconds));
                vars.set_mut(
                    "task",
                    task_text(&cfg, &cfg.verify.mode, &cfg.verify.answers, "7 + 5"),
                );
                vars.set_mut(
                    "answer",
                    cfg.verify
                        .answers
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "4821".into()),
                );
                vars.set_mut(
                    "punish",
                    punish_text(&cfg, &cfg.verify.action, cfg.verify.mute_seconds),
                );
                let text = {
                    let mut out = String::new();
                    for piece in parse_pieces(&tpl, &vars, false) {
                        if let Piece::Text(t) = piece {
                            out.push_str(&t);
                        }
                    }
                    out
                };
                let empty = text.trim().is_empty();
                let welcome_text = if empty {
                    "尚未设置欢迎语".to_string()
                } else {
                    text.clone()
                };
                Ok(
                    json!({"ok": true, "text": welcome_text, "welcome_text": text, "farewell_text": cfg.leave.text.pick().unwrap_or_default(), "verify_enabled": cfg.verify.enabled, "verify_question": cfg.verify.prompt_text.pick().unwrap_or_default()}),
                )
            }
            "records" => {
                ensure_records(ctx).await;
                let group = params.get("group").and_then(Value::as_str).unwrap_or("");
                let records = RECORDS.lock().await;
                let list: Vec<Value> = records.iter().filter(|r| group.is_empty() || r.group == group).take(200).map(|r| json!({
                    "group": r.group, "user_id": r.user_id, "name": r.name, "failed_at": r.failed_at, "reason": r.reason, "attempts": r.attempts, "mode": r.mode,
                })).collect();
                Ok(json!({"ok": true, "records": list, "count": list.len()}))
            }
            "clear_records" => {
                ensure_records(ctx).await;
                let group = params.get("group").and_then(Value::as_str).unwrap_or("");
                let mut records = RECORDS.lock().await;
                let before = records.len();
                if group.is_empty() {
                    records.clear();
                } else {
                    records.retain(|r| r.group != group);
                }
                let removed = before - records.len();
                persist_records(ctx, &records).await;
                Ok(json!({"ok": true, "removed": removed}))
            }
            other => Err(ProtoError::new(
                "unsupported",
                format!("unknown action {other}"),
            )),
        }
    }
}

fn main() {
    acumen_sdk::run(Welcome);
}
