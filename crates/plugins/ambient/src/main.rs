use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventEnvelope, EventResult, Plugin, PluginContext};
mod life;
mod agent;
use agent::{LearnProfile, ReflectResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

const PERSONA: &str = include_str!("../res/persona.md");
const SELF_TEMPLATE: &str = include_str!("../res/self.md");
const RULES_TEMPLATE: &str = include_str!("../res/rules.md");
const VOICE_TEMPLATE: &str = include_str!("../res/voice.md");
const GATE_PROMPT: &str = "你是群聊搭话判定器。看最近群聊，判断这个具有固定人格的群友会不会想接一句。只回一个 0-100 的整数分数（越高越想接），不要解释。";
const REFLECT_PROMPT: &str = "你是群聊记忆整理助手。把最近的群聊整理成几行短笔记，只输出下面这种带标签的行，每行不超过 60 字，不要解释：[事] 最近在聊的事（最多 4 条）；[梗] 群里的梗或约定（最多 2 条）；[我] 你自己说过、以后要对得上的话（最多 2 条）；[人] 关于群友的新印象（最多 3 条）。没有的类别不要写。";
const LEARN_PROMPT: &str = "你是群聊说话风格的归纳助手。看下面群友的消息，归纳这个群的说话习惯，只输出带标签的行，每行不超过 40 字，不要解释：[风格] 句子长短、语气与标点习惯（最多 3 条）；[口癖] 常挂嘴边的短词（最多 5 条）；[接法] 常见接话方式（最多 3 条）。不要引用完整句子，不要写人名或账号。";

static STATE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn state_lock() -> &'static Mutex<()> {
    STATE_LOCK.get_or_init(|| Mutex::new(()))
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Entry {
    role: String,
    user: String,
    text: String,
    ts: i64,
    message_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Sticker {
    file: String,
    name: String,
    mime: String,
    hint: String,
    added_at: i64,
    last_used: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct ChatState {
    recent: Vec<Entry>,
    last_spoke: i64,
    last_gate: i64,
    spoken: Vec<i64>,
    notes: Vec<String>,
    threads: Vec<String>,
    lore: Vec<String>,
    claims: Vec<String>,
    fresh: usize,
    last_reflect: i64,
    reflect_pending: bool,
    learn_profile: LearnProfile,
    learn_fresh: usize,
    last_learn: i64,
    learn_pending: bool,
    last_scan: i64,
    scan_pending: bool,
    actions_day: String,
    actions_count: u32,
    action_log: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Data {
    chats: HashMap<String, ChatState>,
    stickers: Vec<Sticker>,
}

#[derive(Debug, Clone)]
struct Cfg {
    enabled: bool,
    groups: Vec<String>,
    private: bool,
    private_users: Vec<String>,
    talk: String,
    gate_model: String,
    gate_fast: bool,
    reply_model: String,
    thinking: String,
    temperature: Option<f64>,
    score_threshold: u8,
    context_turns: usize,
    cooldown_seconds: u64,
    max_per_hour: usize,
    aliases: Vec<String>,
    preferred_name: String,
    summon_command: String,
    memory_enabled: bool,
    gate_persona: String,
    life_enabled: bool,
    mood_enabled: bool,
    world: Value,
    peak: Value,
    management_auto: bool,
    management_groups: Vec<String>,
    management_excluded: Vec<String>,
    management_daily: u32,
    management_actions: Vec<String>,
    reflect_enabled: bool,
    reflect_interval_minutes: u64,
    reflect_min_fresh: usize,
    learning_enabled: bool,
    learning_min_messages: usize,
    learning_interval_minutes: u64,
    learning_idle_seconds: u64,
    learning_model: String,
    sticker_max: usize,
    scan_enabled: bool,
    scan_interval_seconds: u64,
}

impl Default for Cfg {
    fn default() -> Self {
        Self {
            enabled: true,
            groups: Vec::new(),
            private: false,
            private_users: Vec::new(),
            talk: "normal".into(),
            gate_model: "deepseek/deepseek-flash".into(),
            gate_fast: true,
            reply_model: "deepseek/deepseek-flash".into(),
            thinking: "low".into(),
            temperature: None,
            score_threshold: 55,
            context_turns: 30,
            cooldown_seconds: 90,
            max_per_hour: 4,
            aliases: Vec::new(),
            preferred_name: String::new(),
            summon_command: "/搭话".into(),
            memory_enabled: true,
            gate_persona: String::new(),
            life_enabled: false,
            mood_enabled: true,
            world: json!({}),
            peak: json!({}),
            management_auto: true,
            management_groups: Vec::new(),
            management_excluded: Vec::new(),
            management_daily: 20,
            management_actions: vec!["recall".into(), "mute".into()],
            reflect_enabled: true,
            reflect_interval_minutes: 60,
            reflect_min_fresh: 40,
            learning_enabled: false,
            learning_min_messages: 6,
            learning_interval_minutes: 360,
            learning_idle_seconds: 90,
            learning_model: String::new(),
            sticker_max: 120,
            scan_enabled: false,
            scan_interval_seconds: 300,
        }
    }
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

impl Cfg {
    fn from_value(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) { cfg.enabled = b; }
        cfg.groups = str_list(v.get("groups"));
        if let Some(b) = v.get("private").and_then(Value::as_bool) { cfg.private = b; }
        cfg.private_users = str_list(v.get("private_users"));
        if let Some(s) = v.get("talk").and_then(Value::as_str) { cfg.talk = s.to_string(); }
        if let Some(s) = v.get("gate_model").and_then(Value::as_str) { cfg.gate_model = s.to_string(); }
        if let Some(b) = v.get("gate_fast").and_then(Value::as_bool) { cfg.gate_fast = b; }
        if let Some(s) = v.get("reply_model").and_then(Value::as_str) { cfg.reply_model = s.to_string(); }
        if let Some(s) = v.get("thinking").and_then(Value::as_str) { cfg.thinking = s.to_string(); }
        if let Some(f) = v.get("temperature").and_then(Value::as_f64) { cfg.temperature = Some(f); }
        if let Some(n) = v.get("score_threshold").and_then(Value::as_u64) { cfg.score_threshold = n.min(100) as u8; }
        if let Some(n) = v.get("context_turns").and_then(Value::as_u64) { cfg.context_turns = n.clamp(2, 200) as usize; }
        if let Some(n) = v.get("cooldown_seconds").and_then(Value::as_u64) { cfg.cooldown_seconds = n.min(86400); }
        if let Some(n) = v.get("max_per_hour").and_then(Value::as_u64) { cfg.max_per_hour = n.min(1000) as usize; }
        cfg.aliases = str_list(v.get("aliases"));
        if let Some(s) = v.get("preferred_name").and_then(Value::as_str) { cfg.preferred_name = s.to_string(); }
        if let Some(s) = v.get("summon_command").and_then(Value::as_str) { cfg.summon_command = s.to_string(); }
        if let Some(b) = v.get("memory_enabled").and_then(Value::as_bool) { cfg.memory_enabled = b; }
        if let Some(s) = v.get("gate_persona").and_then(Value::as_str) { cfg.gate_persona = s.to_string(); }
        if let Some(b) = v.get("life_enabled").and_then(Value::as_bool) { cfg.life_enabled = b; }
        if let Some(b) = v.get("mood_enabled").and_then(Value::as_bool) { cfg.mood_enabled = b; }
        if let Some(w) = v.get("world") { cfg.world = w.clone(); }
        if let Some(p) = v.get("peak") { cfg.peak = p.clone(); }
        if let Some(b) = v.get("management_auto").and_then(Value::as_bool) { cfg.management_auto = b; }
        cfg.management_groups = str_list(v.get("management_groups"));
        cfg.management_excluded = str_list(v.get("management_excluded"));
        if let Some(n) = v.get("management_daily").and_then(Value::as_u64) { cfg.management_daily = n.min(500) as u32; }
        if let Some(a) = v.get("management_actions").and_then(Value::as_array) {
            cfg.management_actions = a.iter().filter_map(Value::as_str)
                .filter(|s| matches!(*s, "recall" | "mute" | "kick"))
                .map(str::to_string).collect();
            cfg.management_actions.sort(); cfg.management_actions.dedup();
        }
        if let Some(b) = v.get("reflect_enabled").and_then(Value::as_bool) { cfg.reflect_enabled = b; }
        if let Some(n) = v.get("reflect_interval_minutes").and_then(Value::as_u64) { cfg.reflect_interval_minutes = n.clamp(10, 1440); }
        if let Some(n) = v.get("reflect_min_fresh").and_then(Value::as_u64) { cfg.reflect_min_fresh = n.clamp(8, 400) as usize; }
        if let Some(l) = v.get("learning") {
            if let Some(b) = l.get("enabled").and_then(Value::as_bool) { cfg.learning_enabled = b; }
            if let Some(n) = l.get("min_messages").and_then(Value::as_u64) { cfg.learning_min_messages = n.clamp(2, 64) as usize; }
            if let Some(n) = l.get("interval_minutes").and_then(Value::as_u64) { cfg.learning_interval_minutes = n.clamp(5, 10080); }
            if let Some(n) = l.get("idle_seconds").and_then(Value::as_u64) { cfg.learning_idle_seconds = n.clamp(0, 900); }
            if let Some(s) = l.get("model").and_then(Value::as_str) { cfg.learning_model = s.to_string(); }
        }
        if let Some(n) = v.get("sticker_max").and_then(Value::as_u64) { cfg.sticker_max = n.min(300) as usize; }
        if let Some(b) = v.get("scan_enabled").and_then(Value::as_bool) { cfg.scan_enabled = b; }
        if let Some(n) = v.get("scan_interval_seconds").and_then(Value::as_u64) { cfg.scan_interval_seconds = n.clamp(5, 3600); }
        cfg
    }
    fn threshold(&self) -> i64 {
        let base = self.score_threshold as i64;
        match self.talk.to_ascii_lowercase().as_str() {
            "quiet" | "安静" => (base + 12).min(100),
            "lively" | "活跃" => (base - 12).max(0),
            _ => base,
        }
    }
    fn management_open(&self, group: &str) -> bool {
        self.management_auto && !self.management_actions.is_empty()
            && self.management_groups.iter().any(|g| g == group || g == "*")
    }
    fn cheap_model(&self) -> String {
        if self.gate_model.trim().is_empty() { self.reply_model.clone() } else { self.gate_model.clone() }
    }
    fn learn_model(&self) -> String {
        if self.learning_model.trim().is_empty() { self.cheap_model() } else { self.learning_model.clone() }
    }
}

fn data_dir(ctx: &PluginContext) -> PathBuf { ctx.data_dir() }

fn seed_files(ctx: &PluginContext) {
    let dir = data_dir(ctx);
    let _ = std::fs::create_dir_all(&dir);
    for (name, content) in [
        ("persona.md", PERSONA),
        ("self.md", SELF_TEMPLATE),
        ("rules.md", RULES_TEMPLATE),
        ("voice.md", VOICE_TEMPLATE),
    ] {
        let path = dir.join(name);
        if !path.exists() { let _ = std::fs::write(&path, content); }
    }
}

fn read_text(ctx: &PluginContext, name: &str, fallback: &str) -> String {
    std::fs::read_to_string(data_dir(ctx).join(name)).unwrap_or_else(|_| fallback.to_string())
}

fn ambient_file(name: &str) -> Option<(&'static str, &'static str)> {
    match name.trim().trim_end_matches(".md") {
        "persona" => Some(("persona.md", PERSONA)),
        "self" => Some(("self.md", SELF_TEMPLATE)),
        "rules" => Some(("rules.md", RULES_TEMPLATE)),
        "voice" => Some(("voice.md", VOICE_TEMPLATE)),
        _ => None,
    }
}

fn write_persona_file(ctx: &PluginContext, file: &str, content: &str) -> Result<(), String> {
    let dir = data_dir(ctx);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create data dir: {e}"))?;
    let tmp = dir.join(format!("{file}.tmp-{}", std::process::id()));
    std::fs::write(&tmp, content.as_bytes()).map_err(|e| format!("write {file}: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    }
    std::fs::rename(&tmp, dir.join(file)).map_err(|e| format!("replace {file}: {e}"))?;
    Ok(())
}

fn load_data(ctx: &PluginContext) -> Data {
    std::fs::read_to_string(data_dir(ctx).join("state.json")).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_data(ctx: &PluginContext, data: &Data) {
    let dir = data_dir(ctx);
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join(format!("state.json.tmp-{}", std::process::id()));
    if let Ok(text) = serde_json::to_string_pretty(data) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("state.json"));
        }
    }
}

fn load_world(ctx: &PluginContext) -> life::WorldState {
    std::fs::read_to_string(data_dir(ctx).join("world.json")).ok()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_world(ctx: &PluginContext, state: &life::WorldState) {
    let dir = data_dir(ctx);
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join(format!("world.json.tmp-{}", std::process::id()));
    if let Ok(text) = serde_json::to_string_pretty(state) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("world.json"));
        }
    }
}

fn chat_key(event: &EventEnvelope) -> Option<String> {
    if let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) {
        Some(format!("g:{group}"))
    } else if !event.channel_id.is_empty() {
        Some(format!("c:{}", event.channel_id))
    } else {
        Some(format!("u:{}", event.user_id))
    }
}

fn plain_text(event: &EventEnvelope) -> String {
    let mut parts = Vec::new();
    if let Some(items) = event.segments.as_array() {
        for seg in items {
            if seg.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(t) = seg.pointer("/data/text").and_then(Value::as_str) {
                    parts.push(t.to_string());
                }
            }
        }
    }
    if parts.is_empty() { event.text.clone() } else { parts.join("") }
}

fn extract_image_url(segments: &Value) -> Option<String> {
    for seg in segments.as_array()? {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        if kind != "image" && kind != "mface" { continue; }
        let data = seg.get("data")?;
        for key in ["url", "src", "file"] {
            if let Some(url) = data.get(key).and_then(Value::as_str) {
                let url = url.trim();
                if url.starts_with("http://") || url.starts_with("https://") {
                    return Some(url.to_string());
                }
            }
        }
    }
    None
}

fn is_explicit(cfg: &Cfg, event: &EventEnvelope, text: &str) -> bool {
    if event.command.as_ref().is_some_and(|c| c.name == "搭话") { return true; }
    let trimmed = text.trim();
    if !cfg.summon_command.trim().is_empty() && trimmed.starts_with(cfg.summon_command.trim()) { return true; }
    if !cfg.preferred_name.trim().is_empty() && text.contains(cfg.preferred_name.trim()) { return true; }
    if cfg.aliases.iter().any(|a| !a.trim().is_empty() && text.contains(a.trim())) { return true; }
    if let Some(items) = event.segments.as_array() {
        for seg in items {
            if seg.get("type").and_then(Value::as_str) == Some("at") {
                let id = seg.pointer("/data/id").and_then(Value::as_str)
                    .or_else(|| seg.pointer("/data/qq").and_then(Value::as_str))
                    .unwrap_or("");
                if !event.self_id.is_empty() && id == event.self_id { return true; }
                if id == "all" { return false; }
            }
        }
    }
    false
}

fn format_window(recent: &[Entry], turns: usize, with_ids: bool) -> String {
    let start = recent.len().saturating_sub(turns * 2);
    recent[start..].iter().map(|e| {
        let who = if e.role == "assistant" { "你".to_string() }
            else if e.user.is_empty() { "群友".to_string() }
            else { e.user.clone() };
        if with_ids && !e.message_id.is_empty() {
            format!("[{}][msg:{}] {}：{}", if e.role == "assistant" { "你" } else { "群友" }, e.message_id, who, e.text)
        } else {
            format!("{}：{}", who, e.text)
        }
    }).collect::<Vec<_>>().join("\n")
}

fn first_score(text: &str) -> Option<i64> {
    let mut digits = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() { digits.push(c); } else if !digits.is_empty() { break; }
    }
    if digits.is_empty() {
        let start = text.find(|c: char| c.is_ascii_digit() || c == '-')?;
        let rest = &text[start..];
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '-')).unwrap_or(rest.len());
        return rest[..end].parse::<i64>().ok().map(|n| n.clamp(0, 100));
    }
    digits.parse::<i64>().ok().map(|n| n.clamp(0, 100))
}

async fn call_oai(ctx: &PluginContext, params: Value) -> Result<Value, String> {
    ctx.service_call_with_timeout("oai", "complete", params, 120_000).await
        .map_err(|e| e.to_string())
}

async fn call_oai_text(ctx: &PluginContext, params: Value) -> Result<String, String> {
    let result = call_oai(ctx, params).await?;
    result.get("text").and_then(Value::as_str).map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "oai 服务没有返回文本".to_string())
}

fn hash_str(s: &str) -> String {
    let mut hash: u64 = 1469598103934665603;
    for b in s.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    format!("{hash:016x}")
}

fn sniff_image(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) { return Some(("image/png", "png")); }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) { return Some(("image/jpeg", "jpg")); }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") { return Some(("image/gif", "gif")); }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" { return Some(("image/webp", "webp")); }
    None
}

async fn submit_job(ctx: &PluginContext, kind: &str, payload: Value, deadline_ms: u64) -> Result<(), String> {
    let opts = json!({ "deadline_ms": deadline_ms, "max_attempts": 1 });
    ctx.submit_job(kind, payload, opts).await.map(|_| ()).map_err(|e| format!("{e}"))
}

async fn run_gate(ctx: &PluginContext, cfg: &Cfg, window: &str, gate_model: &str) -> Option<i64> {
    let gate_persona = if cfg.gate_persona.trim().is_empty() { GATE_PROMPT.to_string() } else { cfg.gate_persona.clone() };
    let gate_messages = json!([
        { "role": "system", "content": gate_persona },
        { "role": "user", "content": format!("最近群聊：\n{window}\n\n请给一个 0-100 的整数分数。") }
    ]);
    let mut params = json!({
        "model": gate_model,
        "messages": gate_messages,
        "thinking": if cfg.gate_fast { "off" } else { "low" },
        "max_tokens": 16
    });
    if let Some(temp) = cfg.temperature { params["temperature"] = json!(temp.min(0.5)); }
    match call_oai_text(ctx, params).await {
        Ok(answer) => Some(first_score(&answer).unwrap_or(0)),
        Err(error) => { ctx.log("warn", &format!("搭话判定请求失败：{error}")); None }
    }
}

fn sticker_hints(stickers: &[Sticker], max: usize) -> Vec<String> {
    let mut hints: Vec<String> = Vec::new();
    for st in stickers.iter().rev() {
        let hint = if st.hint.is_empty() { "表情".to_string() } else { st.hint.clone() };
        if !hints.iter().any(|h| h == &hint) { hints.push(hint); }
        if hints.len() >= max { break; }
    }
    hints.reverse();
    hints
}

fn pick_sticker<'a>(stickers: &'a [Sticker], keyword: &str) -> Option<&'a Sticker> {
    let kw = keyword.trim().to_lowercase();
    if !kw.is_empty() {
        if let Some(st) = stickers.iter().find(|s| s.hint.to_lowercase().contains(&kw) || kw.contains(&s.hint.to_lowercase())) {
            return Some(st);
        }
        if let Some(st) = stickers.iter().find(|s| s.name.to_lowercase().contains(&kw)) {
            return Some(st);
        }
    }
    stickers.iter().min_by_key(|s| s.last_used.max(0))
}

fn management_allowed_target(chat: &ChatState, user_id: &str, now: i64) -> bool {
    chat.recent.iter().rev().take(80).any(|e| e.role == "user" && e.user == user_id && now - e.ts <= 1800)
}

fn management_allowed_message(chat: &ChatState, message_id: &str, now: i64) -> bool {
    chat.recent.iter().rev().take(80).any(|e| e.role == "user" && e.message_id == message_id && now - e.ts <= 1800)
}

async fn execute_management(ctx: &PluginContext, cfg: &Cfg, key: &str, group: &str, req: &agent::ActionReq, now: i64) -> Option<String> {
    if !cfg.management_open(group) { return None; }
    if !cfg.management_actions.iter().any(|a| a == &req.action) { return None; }
    let today = life::now().format("%Y-%m-%d").to_string();
    let (target_uid, target_mid) = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        let Some(chat) = data.chats.get(key) else { return None; };
        let uid = req.user_id.clone().unwrap_or_default();
        let mid = req.message_id.clone().unwrap_or_default();
        if cfg.management_excluded.iter().any(|x| x == &uid || x == group) { return None; }
        match req.action.as_str() {
            "recall" => {
                if mid.is_empty() || !management_allowed_message(chat, &mid, now) { return None; }
            }
            "mute" | "kick" => {
                if uid.is_empty() || !management_allowed_target(chat, &uid, now) { return None; }
            }
            _ => return None,
        }
        let count = if chat.actions_day == today { chat.actions_count } else { 0 };
        if count >= cfg.management_daily { return None; }
        let key_target = if mid.is_empty() { uid.clone() } else { mid.clone() };
        let prefix = format!("{today} {} {}", req.action, key_target);
        if chat.action_log.iter().rev().take(30).any(|l| l.starts_with(&prefix)) { return None; }
        (uid, mid)
    };
    let result: Result<Value, ProtoError> = match req.action.as_str() {
        "recall" => ctx.call_timeout("recall_message", json!({ "message_id": target_mid }), 15_000).await,
        "mute" => {
            let minutes = req.minutes.unwrap_or(10).clamp(1, 1440);
            ctx.call_timeout("group_action", json!({
                "action": "mute", "group_id": group, "user_id": target_uid, "minutes": minutes,
                "op_id": format!("ambient:{}:{now}", hash_str(&format!("{key}:{target_uid}:{now}")))
            }), 20_000).await
        }
        "kick" => ctx.call_timeout("group_action", json!({
            "action": "kick", "group_id": group, "user_id": target_uid, "permanent": false,
            "op_id": format!("ambient:{}:{now}", hash_str(&format!("{key}:{target_uid}:{now}")))
        }), 20_000).await,
        _ => return None,
    };
    match result {
        Ok(_) => {
            let desc = format!("{today} {} {} {}", req.action, if target_uid.is_empty() { &target_mid } else { &target_uid }, req.reason);
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            let chat = data.chats.entry(key.to_string()).or_default();
            if chat.actions_day != today { chat.actions_day = today; chat.actions_count = 0; }
            chat.actions_count = chat.actions_count.saturating_add(1);
            chat.action_log.push(desc.clone());
            if chat.action_log.len() > 50 { let drain = chat.action_log.len() - 50; chat.action_log.drain(0..drain); }
            save_data(ctx, &data);
            ctx.log("info", &format!("群管动作已执行：{desc}"));
            Some(desc)
        }
        Err(error) => {
            ctx.log("warn", &format!("群管动作失败（{}）：{error}", req.action));
            None
        }
    }
}

async fn send_sticker(ctx: &PluginContext, keyword: &str) -> bool {
    let chosen = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let selected = pick_sticker(&data.stickers, keyword).cloned();
        if let Some(st) = &selected {
            if let Some(item) = data.stickers.iter_mut().find(|s| s.file == st.file) {
                item.last_used = now_secs();
                save_data(ctx, &data);
            }
        }
        selected
    };
    let Some(st) = chosen else { return false; };
    let rel = format!("stickers/{}", st.file);
    let name = if st.name.is_empty() { st.file.clone() } else { st.name.clone() };
    let mime = if st.mime.is_empty() { "image/png".to_string() } else { st.mime.clone() };
    match ctx.call_timeout("send_file", json!({ "path": rel, "name": name, "mime": mime, "image": true }), 30_000).await {
        Ok(_) => true,
        Err(error) => { ctx.log("warn", &format!("发送表情失败：{error}")); false }
    }
}

async fn speak(ctx: &PluginContext, cfg: &Cfg, key: &str, group: Option<&str>, trigger_text: &str, explicit: bool) -> bool {
    let (chat, stickers) = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        (data.chats.get(key).cloned().unwrap_or_default(), data.stickers.clone())
    };
    let now = now_secs();
    let now_dt = life::now();
    let peak_stance = life::stance(&cfg.peak, now_dt);
    let reply_model = life::swap_reply_model(&cfg.reply_model, &cfg.peak, peak_stance);
    let persona = read_text(ctx, "persona.md", PERSONA);
    let self_facts = read_text(ctx, "self.md", SELF_TEMPLATE);
    let rules = read_text(ctx, "rules.md", RULES_TEMPLATE);
    let voice = read_text(ctx, "voice.md", VOICE_TEMPLATE);
    let mut system = format!("{persona}\n\n## 本体档案\n{self_facts}\n\n## 群规\n{rules}\n\n## 语感\n{voice}");
    if cfg.memory_enabled {
        let mem = agent::format_memory_prompt(&chat.threads, &chat.lore, &chat.claims, &chat.notes);
        if !mem.is_empty() { system.push_str("\n\n"); system.push_str(&mem); }
    }
    if cfg.learning_enabled {
        let learn = agent::format_learning_prompt(&chat.learn_profile);
        if !learn.is_empty() { system.push_str("\n\n"); system.push_str(&learn); }
    }
    if cfg.sticker_max > 0 && !stickers.is_empty() {
        let hints = sticker_hints(&stickers, 12);
        let sp = agent::format_sticker_prompt(&hints);
        if !sp.is_empty() { system.push_str("\n\n"); system.push_str(&sp); }
    }
    let mgmt_open = group.is_some_and(|g| cfg.management_open(g));
    if mgmt_open {
        system.push_str("\n\n");
        system.push_str(&agent::format_management_prompt(&cfg.management_actions, true));
    }
    if cfg.life_enabled && cfg.world.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
        let mut world_state = load_world(ctx);
        life::world_tick(&mut world_state, &cfg.world, now_dt);
        system.push_str("\n\n");
        system.push_str(&life::world_prompt(&cfg.world, &world_state, now_dt));
        save_world(ctx, &world_state);
    }
    let instruction = if explicit || trigger_text.is_empty() {
        if !trigger_text.is_empty() {
            format!("\n\n[系统] 有人叫了你（{trigger_text}）。请以你的身份自然地在群里回一句，只输出要发送的群消息正文。")
        } else {
            "\n\n[系统] 请以你的身份自然地在群里接一句，只输出要发送的群消息正文。".into()
        }
    } else {
        format!("\n\n[系统] 群友刚才说的是：{trigger_text}\n请以你的身份自然地在群里接一句，只输出要发送的群消息正文。")
    };
    system.push_str(&instruction);
    let window = format_window(&chat.recent, cfg.context_turns, mgmt_open);
    let messages = json!([
        { "role": "system", "content": system },
        { "role": "user", "content": format!("最近的群聊：\n{window}\n\n请你现在要说的话：") }
    ]);
    let mut params = json!({
        "model": reply_model,
        "messages": messages,
        "thinking": cfg.thinking,
        "max_tokens": 600
    });
    if let Some(temp) = cfg.temperature { params["temperature"] = json!(temp); }
    let raw = match call_oai_text(ctx, params).await {
        Ok(text) => text,
        Err(error) => { ctx.log("warn", &format!("搭话发言失败：{error}")); return false; }
    };
    let markers = agent::parse_markers(&raw, &cfg.management_actions);
    let mut action_desc: Option<String> = None;
    if let (Some(req), Some(group)) = (markers.action.clone(), group) {
        action_desc = execute_management(ctx, cfg, key, group, &req, now).await;
    }
    let reply_text: String = markers.text.trim().trim_matches('"').trim().chars().take(1500).collect();
    let mut sent = false;
    if !reply_text.is_empty() {
        match ctx.call_timeout("send_message", json!({ "text": reply_text }), 25_000).await {
            Ok(_) => { sent = true; }
            Err(error) => ctx.log("warn", &format!("搭话发送失败：{error}")),
        }
    }
    if let Some(keyword) = markers.sticker.as_deref() {
        if cfg.sticker_max > 0 && !stickers.is_empty() && send_sticker(ctx, keyword).await { sent = true; }
    }
    if !sent && action_desc.is_none() { return false; }
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let chat = data.chats.entry(key.to_string()).or_default();
        if !reply_text.is_empty() {
            chat.recent.push(Entry { role: "assistant".into(), user: String::new(), text: reply_text.clone(), ts: now, message_id: String::new() });
            let cap = cfg.context_turns * 2;
            if chat.recent.len() > cap { let drain = chat.recent.len() - cap; chat.recent.drain(0..drain); }
        }
        chat.last_spoke = now;
        chat.spoken.retain(|t| *t >= now - 3600);
        chat.spoken.push(now);
        save_data(ctx, &data);
    }
    if cfg.life_enabled || cfg.mood_enabled {
        let mut world_state = load_world(ctx);
        life::world_tick(&mut world_state, &cfg.world, now_dt);
        world_state.spoke_today = world_state.spoke_today.saturating_add(1);
        life::touch_mood(&mut world_state, if explicit { 2.5 } else { 4.0 });
        save_world(ctx, &world_state);
    }
    ctx.log("info", &format!("已搭话（{}，{} 字{}）", if explicit { "点名" } else { "判定通过" }, reply_text.chars().count(),
        action_desc.as_ref().map(|d| format!("，群管：{d}")).unwrap_or_default()));
    true
}

async fn maybe_schedule_tick(ctx: &PluginContext, cfg: &Cfg, event: &EventEnvelope, key: &str) {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else { return; };
    if !(cfg.scan_enabled || cfg.learning_enabled) { return; }
    let every = if cfg.scan_enabled { cfg.scan_interval_seconds.clamp(5, 60) } else { 15 };
    let channel = if event.channel_id.is_empty() { group } else { event.channel_id.as_str() };
    let id = format!("ambient_tick_{group}");
    let payload = json!({ "phase": "ambient_tick", "group": group, "chat_key": key });
    if let Err(error) = ctx.schedule_set_for(&id, every, channel, Some(group), payload).await {
        ctx.log("warn", &format!("登记扫群定时任务失败：{error}"));
    }
}

async fn maybe_trigger_reflect(ctx: &PluginContext, cfg: &Cfg, key: &str) {
    if !cfg.reflect_enabled || !cfg.memory_enabled { return; }
    let now = now_secs();
    let payload = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let (due, payload) = if let Some(chat) = data.chats.get(key) {
            if chat.reflect_pending || chat.fresh < cfg.reflect_min_fresh.max(1)
                || now - chat.last_reflect < cfg.reflect_interval_minutes as i64 * 60
            { (false, Value::Null) } else {
                let recent: Vec<Value> = chat.recent.iter().rev().take(60).rev().map(|e| json!({
                    "role": e.role, "user": e.user, "text": e.text, "ts": e.ts
                })).collect();
                let existing = json!({ "threads": chat.threads, "lore": chat.lore, "claims": chat.claims, "notes": chat.notes });
                (true, json!({ "key": key, "recent": recent, "existing": existing, "model": cfg.cheap_model() }))
            }
        } else { (false, Value::Null) };
        if due {
            if let Some(chat) = data.chats.get_mut(key) { chat.reflect_pending = true; }
            save_data(ctx, &data);
        }
        payload
    };
    if payload.is_null() { return; }
    if let Err(error) = submit_job(ctx, "reflect", payload, 120_000).await {
        ctx.log("warn", &format!("提交复盘任务失败：{error}"));
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(key) { chat.reflect_pending = false; save_data(ctx, &data); }
    }
}

async fn maybe_trigger_learn(ctx: &PluginContext, cfg: &Cfg, key: &str, idle_enough: bool) {
    if !cfg.learning_enabled || !idle_enough { return; }
    let now = now_secs();
    let payload = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let (due, payload) = if let Some(chat) = data.chats.get(key) {
            if chat.learn_pending || chat.learn_fresh < cfg.learning_min_messages.max(2)
                || now - chat.last_learn < cfg.learning_interval_minutes as i64 * 60
            { (false, Value::Null) } else {
                let samples: Vec<String> = chat.recent.iter().rev().filter(|e| e.role == "user" && !e.text.trim().is_empty())
                    .take(40).map(|e| e.text.chars().take(120).collect::<String>()).collect::<Vec<_>>().into_iter().rev().collect();
                (true, json!({ "key": key, "samples": samples, "model": cfg.learn_model() }))
            }
        } else { (false, Value::Null) };
        if due {
            if let Some(chat) = data.chats.get_mut(key) { chat.learn_pending = true; }
            save_data(ctx, &data);
        }
        payload
    };
    if payload.is_null() { return; }
    if let Err(error) = submit_job(ctx, "learn", payload, 120_000).await {
        ctx.log("warn", &format!("提交风格学习任务失败：{error}"));
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(key) { chat.learn_pending = false; save_data(ctx, &data); }
    }
}

async fn handle_tick(ctx: &PluginContext, cfg: &Cfg, event: &EventEnvelope) {
    let payload = &event.payload;
    if payload.get("phase").and_then(Value::as_str) != Some("ambient_tick") { return; }
    let Some(group) = payload.get("group").and_then(Value::as_str).filter(|s| !s.is_empty()) else { return; };
    if !cfg.groups.iter().any(|g| g == group || g == "*") { return; }
    let key = payload.get("chat_key").and_then(Value::as_str).filter(|s| !s.is_empty())
        .map(str::to_string).unwrap_or_else(|| format!("g:{group}"));
    let now = now_secs();
    let (scan_payload, learn_payload) = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let mut scan = None;
        let mut learn = None;
        if let Some(chat) = data.chats.get_mut(&key) {
            if cfg.scan_enabled && !chat.scan_pending && now - chat.last_scan >= cfg.scan_interval_seconds as i64 && !chat.recent.is_empty() {
                let latest = chat.recent.last().map(|e| e.ts).unwrap_or(0);
                if latest > chat.last_scan {
                    chat.last_scan = now;
                    chat.scan_pending = true;
                    scan = Some(json!({ "key": key, "group": group }));
                }
            }
            let latest = chat.recent.last().map(|e| e.ts).unwrap_or(0);
            let idle_enough = latest == 0 || now - latest >= cfg.learning_idle_seconds as i64;
            if cfg.learning_enabled && !chat.learn_pending && idle_enough
                && chat.learn_fresh >= cfg.learning_min_messages.max(2)
                && now - chat.last_learn >= cfg.learning_interval_minutes as i64 * 60
            {
                let samples: Vec<String> = chat.recent.iter().rev().filter(|e| e.role == "user" && !e.text.trim().is_empty())
                    .take(40).map(|e| e.text.chars().take(120).collect::<String>()).collect::<Vec<_>>().into_iter().rev().collect();
                chat.learn_pending = true;
                learn = Some(json!({ "key": key, "samples": samples, "model": cfg.learn_model() }));
            }
            if scan.is_some() || learn.is_some() { save_data(ctx, &data); }
        }
        (scan, learn)
    };
    if let Some(payload) = scan_payload {
        if let Err(error) = submit_job(ctx, "scan", payload, 180_000).await {
            ctx.log("warn", &format!("提交扫群任务失败：{error}"));
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            if let Some(chat) = data.chats.get_mut(&key) { chat.scan_pending = false; save_data(ctx, &data); }
        }
    }
    if let Some(payload) = learn_payload {
        if let Err(error) = submit_job(ctx, "learn", payload, 120_000).await {
            ctx.log("warn", &format!("提交风格学习任务失败：{error}"));
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            if let Some(chat) = data.chats.get_mut(&key) { chat.learn_pending = false; save_data(ctx, &data); }
        }
    }
}

fn clear_pending(ctx: &PluginContext, key: &str, field: &str) {
    let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut data = load_data(ctx);
    if let Some(chat) = data.chats.get_mut(key) {
        if field == "scan" { chat.scan_pending = false; }
        else if field == "learn" { chat.learn_pending = false; }
        else if field == "reflect" { chat.reflect_pending = false; }
        save_data(ctx, &data);
    }
}

async fn run_reflect_job(ctx: &PluginContext, cfg: &Cfg, job: &acumen_sdk::JobEnvelope) -> Result<Value, ProtoError> {
    let key = job.payload.get("key").and_then(Value::as_str).unwrap_or("").to_string();
    if key.is_empty() { return Err(ProtoError::new("bad_params", "missing key")); }
    let now = now_secs();
    let payload = job.payload.clone();
    let recent: Vec<Entry> = payload.get("recent").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| serde_json::from_value::<Entry>(v.clone()).ok()).collect()).unwrap_or_default();
    let window = format_window(&recent, 30, false);
    let existing = payload.get("existing").cloned().unwrap_or(Value::Null);
    let model = payload.get("model").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string).unwrap_or_else(|| cfg.cheap_model());
    let messages = json!([
        { "role": "system", "content": REFLECT_PROMPT },
        { "role": "user", "content": format!("最近的群聊：\n{window}\n\n已有记忆：{existing}\n\n请整理。") }
    ]);
    let params = json!({ "model": model, "messages": messages, "thinking": "off", "max_tokens": 300 });
    let raw = match call_oai_text(ctx, params).await {
        Ok(text) => text,
        Err(error) => {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            if let Some(chat) = data.chats.get_mut(&key) {
                chat.reflect_pending = false;
                chat.last_reflect = now - cfg.reflect_interval_minutes as i64 * 60 + 480;
                save_data(ctx, &data);
            }
            return Err(ProtoError::new("llm_failed", error));
        }
    };
    let result: ReflectResult = agent::parse_reflect(&raw);
    if result.threads.is_empty() && result.lore.is_empty() && result.claims.is_empty() && result.notes.is_empty() {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(&key) {
            chat.reflect_pending = false;
            chat.last_reflect = now - cfg.reflect_interval_minutes as i64 * 60 + 480;
            save_data(ctx, &data);
        }
        return Ok(json!({ "ok": false, "reason": "empty" }));
    }
    let log_line = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let mut line = String::new();
        if let Some(chat) = data.chats.get_mut(&key) {
            if !result.threads.is_empty() { chat.threads = result.threads.iter().rev().take(6).rev().cloned().collect(); }
            for item in &result.lore { if !chat.lore.contains(item) { chat.lore.push(item.clone()); } }
            if chat.lore.len() > 8 { let d = chat.lore.len() - 8; chat.lore.drain(0..d); }
            for item in &result.claims { if !chat.claims.contains(item) { chat.claims.push(item.clone()); } }
            if chat.claims.len() > 8 { let d = chat.claims.len() - 8; chat.claims.drain(0..d); }
            for item in &result.notes { if !chat.notes.contains(item) { chat.notes.push(item.clone()); } }
            if chat.notes.len() > 30 { let d = chat.notes.len() - 30; chat.notes.drain(0..d); }
            chat.fresh = 0;
            chat.last_reflect = now;
            chat.reflect_pending = false;
            line = format!("复盘完成：{key} 事 {} / 梗 {} / 我 {} / 记 {}", chat.threads.len(), chat.lore.len(), chat.claims.len(), chat.notes.len());
            save_data(ctx, &data);
        }
        line
    };
    if !log_line.is_empty() { ctx.log("info", &log_line); }
    Ok(json!({ "ok": true, "threads": result.threads.len() }))
}

async fn run_learn_job(ctx: &PluginContext, cfg: &Cfg, job: &acumen_sdk::JobEnvelope) -> Result<Value, ProtoError> {
    let key = job.payload.get("key").and_then(Value::as_str).unwrap_or("").to_string();
    if key.is_empty() { return Err(ProtoError::new("bad_params", "missing key")); }
    let samples: Vec<String> = job.payload.get("samples").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if samples.is_empty() { clear_pending(ctx, &key, "learn"); return Err(ProtoError::new("bad_params", "no samples")); }
    let model = job.payload.get("model").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string).unwrap_or_else(|| cfg.learn_model());
    let now = now_secs();
    let messages = json!([
        { "role": "system", "content": LEARN_PROMPT },
        { "role": "user", "content": format!("群友最近的消息：\n{}", samples.join("\n")) }
    ]);
    let params = json!({ "model": model, "messages": messages, "thinking": "off", "max_tokens": 300 });
    let raw = match call_oai_text(ctx, params).await {
        Ok(text) => text,
        Err(error) => {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            if let Some(chat) = data.chats.get_mut(&key) {
                chat.learn_pending = false;
                chat.last_learn = now - cfg.learning_interval_minutes as i64 * 60 + 600;
                save_data(ctx, &data);
            }
            return Err(ProtoError::new("llm_failed", error));
        }
    };
    let profile = agent::parse_learning(&raw, now);
    if agent::profile_empty(&profile) {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(&key) {
            chat.learn_pending = false;
            chat.last_learn = now - cfg.learning_interval_minutes as i64 * 60 + 600;
            save_data(ctx, &data);
        }
        return Ok(json!({ "ok": false, "reason": "empty" }));
    }
    let count = profile.style.len() + profile.expressions.len() + profile.replies.len();
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(&key) {
            chat.learn_profile = profile;
            chat.learn_fresh = 0;
            chat.last_learn = now;
            chat.learn_pending = false;
            save_data(ctx, &data);
        }
    }
    ctx.log("info", &format!("风格学习完成：{key} 共 {count} 条"));
    Ok(json!({ "ok": true, "items": count }))
}

async fn run_scan_job(ctx: &PluginContext, cfg: &Cfg, job: &acumen_sdk::JobEnvelope) -> Result<Value, ProtoError> {
    let key = job.payload.get("key").and_then(Value::as_str).unwrap_or("").to_string();
    let group = job.payload.get("group").and_then(Value::as_str).unwrap_or("").to_string();
    let now = now_secs();
    let snapshot = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        data.chats.get(&key).cloned()
    };
    let Some(chat) = snapshot else { clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "no_chat" })); };
    if chat.recent.is_empty() { clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "empty" })); }
    if cfg.cooldown_seconds > 0 && now - chat.last_spoke < cfg.cooldown_seconds as i64 {
        clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "cooldown" }));
    }
    if cfg.max_per_hour > 0 && chat.spoken.iter().filter(|t| **t >= now - 3600).count() >= cfg.max_per_hour {
        clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "rate" }));
    }
    let stance = life::stance(&cfg.peak, life::now());
    if matches!(stance, life::Stance::Asleep) {
        clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "asleep" }));
    }
    let window = format_window(&chat.recent, cfg.context_turns, false);
    let gate_model = life::swap_gate_model(&cfg.cheap_model(), &cfg.peak, stance);
    if gate_model.trim().is_empty() { clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "no_gate" })); }
    let Some(score) = run_gate(ctx, cfg, &window, &gate_model).await else {
        clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "gate_error" }));
    };
    let threshold = cfg.threshold();
    ctx.log("info", &format!("扫群判定分数 {score}，门槛 {threshold}"));
    if score < threshold { clear_pending(ctx, &key, "scan"); return Ok(json!({ "ok": false, "reason": "below", "score": score })); }
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(&key) { chat.last_gate = now; save_data(ctx, &data); }
    }
    let sent = speak(ctx, cfg, &key, Some(&group), "", false).await;
    clear_pending(ctx, &key, "scan");
    Ok(json!({ "ok": sent, "score": score }))
}

async fn run_sticker_job(ctx: &PluginContext, cfg: &Cfg, job: &acumen_sdk::JobEnvelope) -> Result<Value, ProtoError> {
    let url = job.payload.get("url").and_then(Value::as_str).unwrap_or("").to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(ProtoError::new("bad_params", "unsupported sticker url"));
    }
    if cfg.sticker_max == 0 { return Ok(json!({ "ok": false, "reason": "disabled" })); }
    let hint: String = job.payload.get("hint").and_then(Value::as_str).unwrap_or("").trim().chars().take(24).collect();
    let hash = hash_str(&url);
    let dir = data_dir(ctx).join("stickers");
    std::fs::create_dir_all(&dir).map_err(|e| ProtoError::new("io", format!("create stickers dir: {e}")))?;
    let existing = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        data.stickers.iter().any(|s| s.file.starts_with(&format!("{hash}.")))
    };
    if existing { return Ok(json!({ "ok": true, "existing": true })); }
    let tmp_rel = format!("stickers/.tmp-{hash}");
    let headers = json!({ "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36" });
    let downloaded = ctx.call_timeout("http_download", json!({
        "url": url, "path": tmp_rel, "headers": headers, "max_bytes": 3 * 1024 * 1024
    }), 45_000).await.map_err(|e| ProtoError::new("download_failed", format!("{e}")))?;
    let tmp_path = data_dir(ctx).join(&tmp_rel);
    if downloaded.get("saved").and_then(Value::as_bool) != Some(true) {
        let _ = std::fs::remove_file(&tmp_path);
        let status = downloaded.get("status").and_then(Value::as_u64).unwrap_or(0);
        return Ok(json!({ "ok": false, "status": status }));
    }
    let bytes = std::fs::read(&tmp_path).map_err(|e| ProtoError::new("io", format!("read tmp: {e}")))?;
    let Some((mime, ext)) = sniff_image(&bytes) else {
        let _ = std::fs::remove_file(&tmp_path);
        return Ok(json!({ "ok": false, "reason": "not_image" }));
    };
    let filename = format!("{hash}.{ext}");
    let final_path = dir.join(&filename);
    let _ = std::fs::rename(&tmp_path, &final_path);
    let name = url_file_name(&url).unwrap_or_else(|| format!("sticker.{ext}"));
    let mut removed: Vec<String> = Vec::new();
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if !data.stickers.iter().any(|s| s.file == filename) {
            if data.stickers.len() >= cfg.sticker_max {
                if let Some((idx, _)) = data.stickers.iter().enumerate().min_by_key(|(_, s)| s.last_used) {
                    removed.push(data.stickers.remove(idx).file);
                }
            }
            data.stickers.push(Sticker {
                file: filename.clone(), name, mime: mime.to_string(),
                hint: if hint.is_empty() { "[图片]".to_string() } else { hint },
                added_at: now_secs(), last_used: 0,
            });
            save_data(ctx, &data);
        }
    }
    for old in removed { let _ = std::fs::remove_file(dir.join(old)); }
    ctx.log("info", &format!("表情库已收藏 {filename}"));
    Ok(json!({ "ok": true, "file": filename }))
}

fn url_file_name(url: &str) -> Option<String> {
    let path = url.split('?').next().unwrap_or(url);
    let name = path.rsplit('/').next()?.trim();
    if name.is_empty() || name.len() > 80 { return None; }
    let safe: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    if safe.is_empty() { None } else { Some(safe) }
}

struct Ambient;

#[async_trait::async_trait]
impl Plugin for Ambient {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("ambient manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        seed_files(ctx);
        Ok(())
    }

    async fn on_config_changed(&self, _ctx: &PluginContext, _config: Value) {}

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = Cfg::from_value(&ctx.config());
        if !cfg.enabled { return EventResult::default(); }
        if event.topic == "schedule.tick" {
            handle_tick(ctx, &cfg, &event).await;
            return EventResult::default();
        }
        if event.topic != "message.created" { return EventResult::default(); }
        if !event.self_id.is_empty() && event.user_id == event.self_id { return EventResult::default(); }
        if let Some(is_group) = event.group_id.as_ref().map(|g| !g.is_empty()) {
            if is_group {
                let g = event.group_id.as_deref().unwrap_or("");
                if !cfg.groups.iter().any(|x| x == g || x == "*") { return EventResult::default(); }
            } else { return EventResult::default(); }
        } else {
            if !cfg.private { return EventResult::default(); }
            if !cfg.private_users.is_empty() && !cfg.private_users.iter().any(|u| u == &event.user_id) {
                return EventResult::default();
            }
        }
        if let Some(cmd) = event.command.as_ref() {
            if cmd.name != "搭话" { return EventResult::default(); }
        }
        let mut text = plain_text(&event);
        if event.command.as_ref().is_some_and(|c| c.name == "搭话") {
            if let Some(cmd) = event.command.as_ref() {
                if !cmd.args.trim().is_empty() { text = cmd.args.trim().to_string(); }
                else {
                    let cleaned = text.trim();
                    let without = cleaned.strip_prefix(&cfg.summon_command).map(str::trim).unwrap_or(cleaned);
                    let without = without.strip_prefix("搭话").map(str::trim).unwrap_or(without);
                    if !without.is_empty() { text = without.to_string(); }
                }
            }
        }
        let text = text.trim().to_string();
        if text.is_empty() && event.command.is_none() { return EventResult::default(); }
        let explicit = is_explicit(&cfg, &event, &text) || event.command.as_ref().is_some_and(|c| c.name == "搭话");
        let key = chat_key(&event).unwrap_or_else(|| "c:unknown".into());
        let now = now_secs();
        if cfg.sticker_max > 0 {
            if let Some(url) = extract_image_url(&event.segments) {
                let hint: String = text.chars().take(24).collect();
                if let Err(error) = submit_job(ctx, "sticker", json!({ "url": url, "hint": hint, "key": key }), 60_000).await {
                    ctx.log("info", &format!("表情收藏任务未提交：{error}"));
                }
            }
        }
        let user_name = event.user_id.clone();
        let prev_last_ts;
        {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            let chat = data.chats.entry(key.clone()).or_default();
            prev_last_ts = chat.recent.last().map(|e| e.ts).unwrap_or(0);
            if !text.is_empty() {
                chat.recent.push(Entry {
                    role: "user".into(), user: user_name.clone(), text: text.clone(), ts: now,
                    message_id: event.message_id.clone(),
                });
                let cap = cfg.context_turns * 2;
                if chat.recent.len() > cap { let drain = chat.recent.len() - cap; chat.recent.drain(0..drain); }
                chat.fresh = chat.fresh.saturating_add(1);
                if event.command.is_none() && !explicit { chat.learn_fresh = chat.learn_fresh.saturating_add(1); }
            }
            save_data(ctx, &data);
        }
        maybe_schedule_tick(ctx, &cfg, &event, &key).await;
        maybe_trigger_reflect(ctx, &cfg, &key).await;
        let idle_enough = if prev_last_ts == 0 { cfg.learning_idle_seconds <= 1 } else { now - prev_last_ts >= cfg.learning_idle_seconds as i64 };
        maybe_trigger_learn(ctx, &cfg, &key, idle_enough).await;
        let (recent_snapshot, last_spoke, last_gate, spoken) = {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let data = load_data(ctx);
            let chat = data.chats.get(&key).cloned().unwrap_or_default();
            (chat.recent.clone(), chat.last_spoke, chat.last_gate, chat.spoken.clone())
        };
        if !explicit {
            if cfg.cooldown_seconds > 0 && now - last_spoke < cfg.cooldown_seconds as i64 {
                ctx.log("info", "搭话冷却中，跳过");
                return EventResult::default();
            }
            if cfg.max_per_hour > 0 {
                let count = spoken.iter().filter(|t| **t >= now - 3600).count();
                if count >= cfg.max_per_hour {
                    ctx.log("info", "本小时搭话次数已达上限，跳过");
                    return EventResult::default();
                }
            }
        }
        let now_dt = life::now();
        let peak_stance = life::stance(&cfg.peak, now_dt);
        if !explicit && peak_stance == life::Stance::Asleep {
            ctx.log("info", "高峰时段停用，跳过搭话");
            return EventResult::default();
        }
        if !explicit && peak_stance == life::Stance::Dozing {
            let (gate_gap, reply_limit) = life::doze_config(&cfg.peak);
            if gate_gap == 0 {
                ctx.log("info", "高峰时段休眠，仅点名/指令唤醒");
                return EventResult::default();
            }
            if last_gate > 0 && now - last_gate < gate_gap as i64 { return EventResult::default(); }
            if reply_limit > 0 && spoken.iter().filter(|t| **t >= now - 3600).count() >= reply_limit {
                ctx.log("info", "高峰打盹已达每小时发言上限，跳过");
                return EventResult::default();
            }
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            let chat = data.chats.entry(key.clone()).or_default();
            chat.last_gate = now;
            save_data(ctx, &data);
        }
        let window = format_window(&recent_snapshot, cfg.context_turns, false);
        let base_gate_model = if cfg.gate_model.trim().is_empty() { cfg.reply_model.clone() } else { cfg.gate_model.clone() };
        let gate_model = life::swap_gate_model(&base_gate_model, &cfg.peak, peak_stance);
        if !explicit {
            if gate_model.trim().is_empty() { return EventResult::default(); }
            let Some(score) = run_gate(ctx, &cfg, &window, &gate_model).await else { return EventResult::default(); };
            let threshold = cfg.threshold();
            ctx.log("info", &format!("搭话判定分数 {score}，门槛 {threshold}"));
            if score < threshold { return EventResult::default(); }
        }
        let group = event.group_id.as_deref().filter(|g| !g.is_empty());
        speak(ctx, &cfg, &key, group, &text, explicit).await;
        EventResult::default()
    }

    async fn on_job(&self, ctx: &PluginContext, job: acumen_sdk::JobEnvelope) -> Result<Value, ProtoError> {
        let cfg = Cfg::from_value(&ctx.config());
        match job.kind.as_str() {
            "reflect" => run_reflect_job(ctx, &cfg, &job).await,
            "learn" => run_learn_job(ctx, &cfg, &job).await,
            "scan" => run_scan_job(ctx, &cfg, &job).await,
            "sticker" => run_sticker_job(ctx, &cfg, &job).await,
            other => Err(ProtoError::new("unsupported", format!("unknown ambient job kind {other}"))),
        }
    }

    async fn on_panel_view(&self, ctx: &PluginContext, panel: &str, _params: Value) -> Result<Value, ProtoError> {
        if panel != "ambient_console" { return Ok(json!({})); }
        seed_files(ctx);
        let files = ["persona", "self", "rules", "voice"].iter().filter_map(|name| {
            let (file, fallback) = ambient_file(name)?;
            Some(json!({"name": name, "file": file, "content": read_text(ctx, file, fallback), "template_chars": fallback.chars().count()}))
        }).collect::<Vec<_>>();
        let data = load_data(ctx);
        let world = load_world(ctx);
        let mut chats: Vec<Value> = data.chats.iter().map(|(key, chat)| {
            let recent: Vec<Value> = chat.recent.iter().rev().take(30).map(|e| json!({
                "role": e.role, "user": e.user, "text": e.text, "ts": e.ts,
            })).collect();
            json!({
                "key": key, "last_spoke": chat.last_spoke, "last_gate": chat.last_gate,
                "spoken_count": chat.spoken.len(), "notes": chat.notes,
                "threads": chat.threads, "lore": chat.lore, "claims": chat.claims,
                "learn_profile": chat.learn_profile, "actions_count": chat.actions_count,
                "action_log": chat.action_log, "recent": recent,
            })
        }).collect();
        chats.sort_by(|a, b| {
            let at = a.pointer("/recent/0/ts").and_then(Value::as_i64).unwrap_or(0);
            let bt = b.pointer("/recent/0/ts").and_then(Value::as_i64).unwrap_or(0);
            bt.cmp(&at)
        });
        chats.truncate(24);
        let stickers: Vec<Value> = data.stickers.iter().map(|s| json!({
            "file": s.file, "name": s.name, "mime": s.mime, "hint": s.hint,
            "added_at": s.added_at, "last_used": s.last_used,
        })).collect();
        let cfg = Cfg::from_value(&ctx.config());
        Ok(json!({
            "files": files, "world": world, "chats": chats, "stickers": stickers,
            "enabled": cfg.enabled, "groups": cfg.groups, "talk": cfg.talk,
            "reply_model": cfg.reply_model, "gate_model": cfg.gate_model,
            "scan_enabled": cfg.scan_enabled, "reflect_enabled": cfg.reflect_enabled,
            "learning_enabled": cfg.learning_enabled,
            "management_groups": cfg.management_groups, "management_actions": cfg.management_actions,
            "data_dir": ctx.data_dir().to_string_lossy(),
        }))
    }

    async fn on_panel_action(&self, ctx: &PluginContext, panel: &str, action: &str, params: Value) -> Result<Value, ProtoError> {
        if panel != "ambient_console" { return Err(ProtoError::new("not_found", "unknown panel")); }
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        match action {
            "refresh" => self.on_panel_view(ctx, panel, json!({})).await,
            "save_file" => {
                let Some((file, _)) = ambient_file(name) else {
                    return Err(ProtoError::new("bad_params", "未知人格文件"));
                };
                let content = params.get("content").and_then(Value::as_str).unwrap_or("");
                if content.trim().is_empty() {
                    return Err(ProtoError::new("bad_params", "内容不能为空；要恢复模板请用恢复模板"));
                }
                if content.chars().count() > 30_000 {
                    return Err(ProtoError::new("bad_params", "内容过长（最多 30000 字）"));
                }
                write_persona_file(ctx, file, content).map_err(|e| ProtoError::new("io", e))?;
                let chars = content.chars().count();
                ctx.log("info", &format!("ambient panel saved {file} ({chars} chars)"));
                Ok(json!({"ok": true, "name": name, "file": file, "chars": chars}))
            }
            "reset_file" => {
                let Some((file, template)) = ambient_file(name) else {
                    return Err(ProtoError::new("bad_params", "未知人格文件"));
                };
                write_persona_file(ctx, file, template).map_err(|e| ProtoError::new("io", e))?;
                ctx.log("info", &format!("ambient panel reset {file} to template"));
                Ok(json!({"ok": true, "name": name, "file": file, "content": template}))
            }
            "sticker_delete" => {
                let file = params.get("file").and_then(Value::as_str).unwrap_or("").to_string();
                if file.is_empty() || !acumen_proto::safe_relative_path(&file) {
                    return Err(ProtoError::new("bad_params", "表情文件名无效"));
                }
                let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
                let mut data = load_data(ctx);
                let before = data.stickers.len();
                data.stickers.retain(|s| s.file != file);
                if data.stickers.len() == before {
                    return Err(ProtoError::new("not_found", "表情不存在"));
                }
                save_data(ctx, &data);
                let _ = std::fs::remove_file(data_dir(ctx).join("stickers").join(&file));
                ctx.log("info", &format!("ambient panel deleted sticker {file}"));
                Ok(json!({"ok": true, "file": file}))
            }
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }

    async fn on_service(&self, _ctx: &PluginContext, service: &str, method: &str, _params: Value) -> Result<Value, ProtoError> {
        Err(ProtoError::new("unsupported", format!("ambient service {service}.{method} not supported")))
    }
}

fn main() { acumen_sdk::run(Ambient); }
