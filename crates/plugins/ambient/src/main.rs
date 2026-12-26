use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventEnvelope, EventResult, Plugin, PluginContext};
mod agent;
mod life;
use agent::{LearnProfile, ReflectResult};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    image: String,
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
    #[serde(default)]
    samples: Vec<String>,
    #[serde(default)]
    spoken_lines: Vec<String>,
    #[serde(default)]
    observations: Vec<String>,
    #[serde(default)]
    gate_streak: u32,
    #[serde(default)]
    spoke_day: String,
    #[serde(default)]
    spoke_day_count: u32,
    #[serde(default)]
    newcomers: Vec<(String, i64)>,
    #[serde(default)]
    identity_at: i64,
    #[serde(default)]
    group_name: String,
    #[serde(default)]
    bot_name: String,
    #[serde(default)]
    bot_title: String,
    #[serde(default)]
    tool_actions_day: String,
    #[serde(default)]
    tool_actions_count: u32,
    #[serde(default)]
    bot_avatar: String,
    #[serde(default)]
    avatar_note: String,
    #[serde(default)]
    avatar_at: i64,
    #[serde(default)]
    members: HashMap<String, MemberNote>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct MemberNote {
    user: String,
    name: String,
    avatar: String,
    note: String,
    checked_at: i64,
    seen_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Data {
    chats: HashMap<String, ChatState>,
    #[serde(default)]
    stickers: Vec<Sticker>,
    #[serde(default)]
    stickers_migrated: bool,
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
    images_enabled: bool,
    image_limit: usize,
    tools_enabled: bool,
    tool_steps: u32,
    tool_action_budget: u32,
    quote_probability: f64,
    assist_questions: bool,
    assist_newcomers: bool,
    newcomer_within_seconds: u64,
    adaptive_enabled: bool,
    adaptive_relax: u8,
    burst_ahead: bool,
    burst_window_seconds: u64,
    burst_delay_seconds: u64,
    daily_budget: u32,
    budget_breakthrough: bool,
    cooldown_escalation: bool,
    identity_enabled: bool,
    voice_samples: usize,
    observations_limit: usize,
    members_enabled: bool,
    member_limit: usize,
    member_refresh_hours: u64,
    recall_enabled: bool,
    recall_max: usize,
    recall_older_minutes: u64,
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
            images_enabled: true,
            image_limit: 3,
            tools_enabled: true,
            tool_steps: 4,
            tool_action_budget: 12,
            quote_probability: 0.15,
            assist_questions: true,
            assist_newcomers: false,
            newcomer_within_seconds: 180,
            adaptive_enabled: true,
            adaptive_relax: 5,
            burst_ahead: false,
            burst_window_seconds: 5,
            burst_delay_seconds: 2,
            daily_budget: 60,
            budget_breakthrough: true,
            cooldown_escalation: true,
            identity_enabled: true,
            voice_samples: 12,
            observations_limit: 8,
            members_enabled: true,
            member_limit: 4,
            member_refresh_hours: 12,
            recall_enabled: true,
            recall_max: 3,
            recall_older_minutes: 60,
        }
    }
}

fn str_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

impl Cfg {
    fn from_value(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = b;
        }
        cfg.groups = str_list(v.get("groups"));
        if let Some(b) = v.get("private").and_then(Value::as_bool) {
            cfg.private = b;
        }
        cfg.private_users = str_list(v.get("private_users"));
        if let Some(s) = v.get("talk").and_then(Value::as_str) {
            cfg.talk = s.to_string();
        }
        if let Some(s) = v.get("gate_model").and_then(Value::as_str) {
            cfg.gate_model = s.to_string();
        }
        if let Some(b) = v.get("gate_fast").and_then(Value::as_bool) {
            cfg.gate_fast = b;
        }
        if let Some(s) = v.get("reply_model").and_then(Value::as_str) {
            cfg.reply_model = s.to_string();
        }
        if let Some(s) = v.get("thinking").and_then(Value::as_str) {
            cfg.thinking = s.to_string();
        }
        if let Some(f) = v.get("temperature").and_then(Value::as_f64) {
            cfg.temperature = Some(f);
        }
        if let Some(n) = v.get("score_threshold").and_then(Value::as_u64) {
            cfg.score_threshold = n.min(100) as u8;
        }
        if let Some(n) = v.get("context_turns").and_then(Value::as_u64) {
            cfg.context_turns = n.clamp(2, 200) as usize;
        }
        if let Some(n) = v.get("cooldown_seconds").and_then(Value::as_u64) {
            cfg.cooldown_seconds = n.min(86400);
        }
        if let Some(n) = v.get("max_per_hour").and_then(Value::as_u64) {
            cfg.max_per_hour = n.min(1000) as usize;
        }
        cfg.aliases = str_list(v.get("aliases"));
        if let Some(s) = v.get("preferred_name").and_then(Value::as_str) {
            cfg.preferred_name = s.to_string();
        }
        if let Some(s) = v.get("summon_command").and_then(Value::as_str) {
            cfg.summon_command = s.to_string();
        }
        if let Some(b) = v.get("memory_enabled").and_then(Value::as_bool) {
            cfg.memory_enabled = b;
        }
        if let Some(s) = v.get("gate_persona").and_then(Value::as_str) {
            cfg.gate_persona = s.to_string();
        }
        if let Some(b) = v.get("life_enabled").and_then(Value::as_bool) {
            cfg.life_enabled = b;
        }
        if let Some(b) = v.get("mood_enabled").and_then(Value::as_bool) {
            cfg.mood_enabled = b;
        }
        if let Some(w) = v.get("world") {
            cfg.world = w.clone();
        }
        if let Some(p) = v.get("peak") {
            cfg.peak = p.clone();
        }
        if let Some(b) = v.get("management_auto").and_then(Value::as_bool) {
            cfg.management_auto = b;
        }
        cfg.management_groups = str_list(v.get("management_groups"));
        cfg.management_excluded = str_list(v.get("management_excluded"));
        if let Some(n) = v.get("management_daily").and_then(Value::as_u64) {
            cfg.management_daily = n.min(500) as u32;
        }
        if let Some(a) = v.get("management_actions").and_then(Value::as_array) {
            cfg.management_actions = a
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| matches!(*s, "recall" | "mute" | "kick"))
                .map(str::to_string)
                .collect();
            cfg.management_actions.sort();
            cfg.management_actions.dedup();
        }
        if let Some(b) = v.get("reflect_enabled").and_then(Value::as_bool) {
            cfg.reflect_enabled = b;
        }
        if let Some(n) = v.get("reflect_interval_minutes").and_then(Value::as_u64) {
            cfg.reflect_interval_minutes = n.clamp(10, 1440);
        }
        if let Some(n) = v.get("reflect_min_fresh").and_then(Value::as_u64) {
            cfg.reflect_min_fresh = n.clamp(8, 400) as usize;
        }
        if let Some(l) = v.get("learning") {
            if let Some(b) = l.get("enabled").and_then(Value::as_bool) {
                cfg.learning_enabled = b;
            }
            if let Some(n) = l.get("min_messages").and_then(Value::as_u64) {
                cfg.learning_min_messages = n.clamp(2, 64) as usize;
            }
            if let Some(n) = l.get("interval_minutes").and_then(Value::as_u64) {
                cfg.learning_interval_minutes = n.clamp(5, 10080);
            }
            if let Some(n) = l.get("idle_seconds").and_then(Value::as_u64) {
                cfg.learning_idle_seconds = n.clamp(0, 900);
            }
            if let Some(s) = l.get("model").and_then(Value::as_str) {
                cfg.learning_model = s.to_string();
            }
        }
        if let Some(n) = v.get("sticker_max").and_then(Value::as_u64) {
            cfg.sticker_max = n.min(300) as usize;
        }
        if let Some(b) = v.get("scan_enabled").and_then(Value::as_bool) {
            cfg.scan_enabled = b;
        }
        if let Some(n) = v.get("scan_interval_seconds").and_then(Value::as_u64) {
            cfg.scan_interval_seconds = n.clamp(5, 3600);
        }
        if let Some(b) = v.get("images_enabled").and_then(Value::as_bool) {
            cfg.images_enabled = b;
        }
        if let Some(n) = v.get("image_limit").and_then(Value::as_u64) {
            cfg.image_limit = n.clamp(0, 6) as usize;
        }
        if let Some(b) = v.get("tools_enabled").and_then(Value::as_bool) {
            cfg.tools_enabled = b;
        }
        if let Some(n) = v.get("tool_steps").and_then(Value::as_u64) {
            cfg.tool_steps = n.clamp(1, 8) as u32;
        }
        if let Some(n) = v.get("tool_action_budget").and_then(Value::as_u64) {
            cfg.tool_action_budget = n.clamp(0, 100) as u32;
        }
        if let Some(f) = v.get("quote_probability").and_then(Value::as_f64) {
            cfg.quote_probability = f.clamp(0.0, 1.0);
        }
        if let Some(b) = v.get("assist_questions").and_then(Value::as_bool) {
            cfg.assist_questions = b;
        }
        if let Some(b) = v.get("assist_newcomers").and_then(Value::as_bool) {
            cfg.assist_newcomers = b;
        }
        if let Some(n) = v.get("newcomer_within_seconds").and_then(Value::as_u64) {
            cfg.newcomer_within_seconds = n.clamp(10, 3600);
        }
        if let Some(b) = v.get("adaptive_enabled").and_then(Value::as_bool) {
            cfg.adaptive_enabled = b;
        }
        if let Some(n) = v.get("adaptive_relax").and_then(Value::as_u64) {
            cfg.adaptive_relax = n.min(30) as u8;
        }
        if let Some(b) = v.get("burst_ahead").and_then(Value::as_bool) {
            cfg.burst_ahead = b;
        }
        if let Some(n) = v.get("burst_window_seconds").and_then(Value::as_u64) {
            cfg.burst_window_seconds = n.clamp(2, 30);
        }
        if let Some(n) = v.get("burst_delay_seconds").and_then(Value::as_u64) {
            cfg.burst_delay_seconds = n.clamp(1, 20);
        }
        if let Some(n) = v.get("daily_budget").and_then(Value::as_u64) {
            cfg.daily_budget = n.min(10000) as u32;
        }
        if let Some(b) = v.get("budget_breakthrough").and_then(Value::as_bool) {
            cfg.budget_breakthrough = b;
        }
        if let Some(b) = v.get("cooldown_escalation").and_then(Value::as_bool) {
            cfg.cooldown_escalation = b;
        }
        if let Some(b) = v.get("identity_enabled").and_then(Value::as_bool) {
            cfg.identity_enabled = b;
        }
        if let Some(n) = v.get("voice_samples").and_then(Value::as_u64) {
            cfg.voice_samples = n.clamp(0, 30) as usize;
        }
        if let Some(n) = v.get("observations_limit").and_then(Value::as_u64) {
            cfg.observations_limit = n.clamp(0, 20) as usize;
        }
        if let Some(b) = v.get("members_enabled").and_then(Value::as_bool) {
            cfg.members_enabled = b;
        }
        if let Some(n) = v.get("member_limit").and_then(Value::as_u64) {
            cfg.member_limit = n.clamp(0, 12) as usize;
        }
        if let Some(n) = v.get("member_refresh_hours").and_then(Value::as_u64) {
            cfg.member_refresh_hours = n.clamp(1, 168);
        }
        if let Some(b) = v.get("recall_enabled").and_then(Value::as_bool) {
            cfg.recall_enabled = b;
        }
        if let Some(n) = v.get("recall_max").and_then(Value::as_u64) {
            cfg.recall_max = n.min(8) as usize;
        }
        if let Some(n) = v.get("recall_older_minutes").and_then(Value::as_u64) {
            cfg.recall_older_minutes = n.clamp(0, 4320);
        }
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
        self.management_auto
            && !self.management_actions.is_empty()
            && self
                .management_groups
                .iter()
                .any(|g| g == group || g == "*")
    }
    fn cheap_model(&self) -> String {
        if self.gate_model.trim().is_empty() {
            self.reply_model.clone()
        } else {
            self.gate_model.clone()
        }
    }
    fn learn_model(&self) -> String {
        if self.learning_model.trim().is_empty() {
            self.cheap_model()
        } else {
            self.learning_model.clone()
        }
    }
}

fn data_dir(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir()
}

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
        if !path.exists() {
            let _ = std::fs::write(&path, content);
        }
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
    std::fs::read_to_string(data_dir(ctx).join("state.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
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
    std::fs::read_to_string(data_dir(ctx).join("world.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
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
    if parts.is_empty() {
        event.text.clone()
    } else {
        parts.join("")
    }
}

fn extract_image_url(segments: &Value) -> Option<String> {
    for seg in segments.as_array()? {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        if kind != "image" && kind != "mface" {
            continue;
        }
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

fn is_question(text: &str) -> bool {
    let t = text.trim();
    if t.ends_with('?') || t.ends_with('？') {
        return true;
    }
    let lower = t.to_lowercase();
    [
        "怎么",
        "为什么",
        "为啥",
        "能不能",
        "可不可以",
        "如何",
        "哪",
        "谁",
        "多少",
        "什么",
        "报错",
        "求助",
        "请问",
        "咋",
        "是不是",
        "有没有",
        "how ",
        "why ",
        "what ",
    ]
    .iter()
    .any(|k| lower.contains(k))
}

fn today_bj() -> String {
    chrono::Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
        .format("%Y-%m-%d")
        .to_string()
}

fn random_roll(seed_text: &str, modu: u64) -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut h: u64 = 1469598103934665603;
    for b in seed_text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h ^= nanos;
    if modu == 0 { 0 } else { h % modu }
}

const IMAGE_MAX_AGE_SECONDS: i64 = 600;
const IMAGE_CACHE_TTL_SECONDS: i64 = 3600;

fn image_data_cache() -> &'static Mutex<HashMap<String, (i64, String)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (i64, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 下载并把图片统一转成 PNG data URL（取首帧、最长边 1024），避免模型拒收 GIF/超大图；同一 URL 内存缓存 1 小时。
async fn image_data_url(ctx: &PluginContext, url: &str) -> Option<String> {
    let now = now_secs();
    {
        let mut cache = image_data_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, data)) = cache.get(url) {
            if now - *at < IMAGE_CACHE_TTL_SECONDS {
                return Some(data.clone());
            }
            cache.remove(url);
        }
    }
    let resp = ctx.call_timeout("http_request", json!({
        "method": "GET", "url": url, "headers": {}, "max_bytes": 6_000_000, "response_base64": true,
    }), 8_000).await.ok()?;
    let b64 = resp.get("body_base64").and_then(Value::as_str)?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let mut img = image::load_from_memory(&bytes).ok()?;
    if img.width() > 1024 || img.height() > 1024 {
        img = img.thumbnail(1024, 1024);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    use image::ImageEncoder as _;
    let rgb = img.to_rgb8();
    let enc = image::codecs::png::PngEncoder::new(&mut png);
    enc.write_image(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    let data = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png.into_inner())
    );
    {
        let mut cache = image_data_cache().lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() > 24 {
            cache.retain(|_, (at, _)| now - *at < IMAGE_CACHE_TTL_SECONDS);
        }
        if cache.len() > 24 {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(url.to_string(), (now, data.clone()));
    }
    Some(data)
}

async fn recent_image_parts(ctx: &PluginContext, recent: &[Entry], limit: usize) -> Vec<Value> {
    if limit == 0 {
        return Vec::new();
    }
    let now = now_secs();
    let urls: Vec<String> = recent
        .iter()
        .rev()
        .filter(|e| !e.image.is_empty() && now - e.ts <= IMAGE_MAX_AGE_SECONDS)
        .take(limit)
        .map(|e| e.image.clone())
        .collect();
    let mut parts = Vec::new();
    for url in urls.into_iter().rev() {
        if let Some(data) = image_data_url(ctx, &url).await {
            parts.push(json!({"type": "image_url", "image_url": {"url": data}}));
        }
    }
    parts
}

fn is_explicit(cfg: &Cfg, event: &EventEnvelope, text: &str) -> bool {
    if event.command.as_ref().is_some_and(|c| c.name == "搭话") {
        return true;
    }
    let trimmed = text.trim();
    if !cfg.summon_command.trim().is_empty() && trimmed.starts_with(cfg.summon_command.trim()) {
        return true;
    }
    if !cfg.preferred_name.trim().is_empty() && text.contains(cfg.preferred_name.trim()) {
        return true;
    }
    if cfg
        .aliases
        .iter()
        .any(|a| !a.trim().is_empty() && text.contains(a.trim()))
    {
        return true;
    }
    if let Some(items) = event.segments.as_array() {
        for seg in items {
            if seg.get("type").and_then(Value::as_str) == Some("at") {
                let id = seg
                    .pointer("/data/id")
                    .and_then(Value::as_str)
                    .or_else(|| seg.pointer("/data/qq").and_then(Value::as_str))
                    .unwrap_or("");
                if !event.self_id.is_empty() && id == event.self_id {
                    return true;
                }
                if id == "all" {
                    return false;
                }
            }
        }
    }
    false
}

fn format_window(recent: &[Entry], turns: usize, with_ids: bool) -> String {
    let start = recent.len().saturating_sub(turns * 2);
    recent[start..]
        .iter()
        .map(|e| {
            let who = if e.role == "assistant" {
                "你".to_string()
            } else if e.user.is_empty() {
                "群友".to_string()
            } else {
                e.user.clone()
            };
            if with_ids && !e.message_id.is_empty() {
                format!(
                    "[{}][msg:{}] {}：{}",
                    if e.role == "assistant" {
                        "你"
                    } else {
                        "群友"
                    },
                    e.message_id,
                    who,
                    e.text
                )
            } else {
                format!("{}：{}", who, e.text)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn first_score(text: &str) -> Option<i64> {
    let mut digits = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else if !digits.is_empty() {
            break;
        }
    }
    if digits.is_empty() {
        let start = text.find(|c: char| c.is_ascii_digit() || c == '-')?;
        let rest = &text[start..];
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '-'))
            .unwrap_or(rest.len());
        return rest[..end].parse::<i64>().ok().map(|n| n.clamp(0, 100));
    }
    digits.parse::<i64>().ok().map(|n| n.clamp(0, 100))
}

async fn call_oai(ctx: &PluginContext, params: Value) -> Result<Value, String> {
    ctx.service_call_with_timeout("oai", "complete", params, 120_000)
        .await
        .map_err(|e| e.to_string())
}

async fn call_oai_text(ctx: &PluginContext, params: Value) -> Result<String, String> {
    let result = call_oai(ctx, params).await?;
    result
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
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

async fn submit_job(
    ctx: &PluginContext,
    kind: &str,
    payload: Value,
    deadline_ms: u64,
) -> Result<(), String> {
    let opts = json!({ "deadline_ms": deadline_ms, "max_attempts": 1 });
    ctx.submit_job(kind, payload, opts)
        .await
        .map(|_| ())
        .map_err(|e| format!("{e}"))
}

async fn run_gate(
    ctx: &PluginContext,
    cfg: &Cfg,
    window: &str,
    gate_model: &str,
    recent: &[Entry],
) -> Option<i64> {
    let gate_persona = if cfg.gate_persona.trim().is_empty() {
        GATE_PROMPT.to_string()
    } else {
        cfg.gate_persona.clone()
    };
    let prompt_text = format!("最近群聊：\n{window}\n\n请给一个 0-100 的整数分数。");
    let image_parts = if cfg.images_enabled {
        recent_image_parts(ctx, recent, cfg.image_limit.min(3)).await
    } else {
        Vec::new()
    };
    let user_content = if image_parts.is_empty() {
        json!(prompt_text)
    } else {
        let mut parts = vec![json!({"type": "text", "text": prompt_text})];
        parts.extend(image_parts);
        json!(parts)
    };
    let gate_messages = json!([
        { "role": "system", "content": gate_persona },
        { "role": "user", "content": user_content }
    ]);
    let mut params = json!({
        "model": gate_model,
        "messages": gate_messages,
        "thinking": if cfg.gate_fast { "off" } else { "low" },
        "max_tokens": 16
    });
    if let Some(temp) = cfg.temperature {
        params["temperature"] = json!(temp.min(0.5));
    }
    match call_oai_text(ctx, params).await {
        Ok(answer) => Some(first_score(&answer).unwrap_or(0)),
        Err(error) => {
            ctx.log("warn", &format!("搭话判定请求失败：{error}"));
            None
        }
    }
}

async fn shared_stickers(ctx: &PluginContext) -> Vec<Value> {
    ctx.call_timeout("sticker_list", json!({}), 6_000)
        .await
        .ok()
        .and_then(|v| v.get("stickers").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

fn sticker_id(entry: &Value) -> Option<u32> {
    entry
        .get("id")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

fn sticker_label(entry: &Value) -> String {
    entry
        .get("label")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("表情")
        .to_string()
}

fn text_grams(text: &str) -> Vec<String> {
    let chars: Vec<char> = text
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if chars.len() < 2 {
        return if chars.is_empty() {
            Vec::new()
        } else {
            vec![chars[0].to_string()]
        };
    }
    chars
        .windows(2)
        .map(|w| w.iter().collect::<String>())
        .collect()
}

fn sticker_affinity(label: &str, topic_grams: &[String]) -> f32 {
    if topic_grams.is_empty() {
        return 0.0;
    }
    let label_grams = text_grams(label);
    if label_grams.is_empty() {
        return 0.0;
    }
    let overlap = label_grams
        .iter()
        .filter(|g| topic_grams.contains(g))
        .count() as f32;
    overlap / label_grams.len() as f32
}

/// 按当下话题挑几张给模型看：贴题的排前面，没怎么用过的抬一点，刚发过的收一收。
fn sticker_ranked_hints(entries: &[Value], recent: &[Entry], max: usize) -> Vec<String> {
    let topic: String = recent
        .iter()
        .rev()
        .take(12)
        .map(|e| e.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let topic_grams = text_grams(&topic);
    let now = now_secs();
    let mut scored: Vec<(f32, i64, u64, u32, String)> = entries
        .iter()
        .filter_map(|entry| {
            let id = sticker_id(entry)?;
            let label = sticker_label(entry);
            let last_used = entry.get("last_used").and_then(Value::as_i64).unwrap_or(0);
            let uses = entry.get("uses").and_then(Value::as_u64).unwrap_or(0);
            let fresh = if uses == 0 { 0.12 } else { 0.0 };
            let quiet = if last_used > 0 && now - last_used < 8 * 60 {
                -0.4
            } else {
                0.0
            };
            let score = sticker_affinity(&label, &topic_grams) + fresh + quiet;
            Some((score, last_used, uses, id, format!("#{id} {label}")))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)).then(b.3.cmp(&a.3)));
    scored
        .into_iter()
        .take(max.max(1))
        .map(|item| item.4)
        .collect()
}

fn pick_shared_sticker<'a>(entries: &'a [Value], keyword: &str) -> Option<&'a Value> {
    let kw = keyword.trim().trim_start_matches('#').trim().to_lowercase();
    let lru = |items: &'a [Value]| {
        items.iter().min_by_key(|e| {
            (
                e.get("last_used").and_then(Value::as_i64).unwrap_or(0),
                e.get("uses").and_then(Value::as_u64).unwrap_or(0),
            )
        })
    };
    if kw.is_empty() {
        return lru(entries);
    }
    if let Ok(num) = kw.parse::<u32>() {
        if let Some(hit) = entries.iter().find(|e| sticker_id(e) == Some(num)) {
            return Some(hit);
        }
    }
    let kw_grams = text_grams(&kw);
    let mut best: Option<(i32, i64, u64, &'a Value)> = None;
    for entry in entries {
        let label = sticker_label(entry).to_lowercase();
        let score = if label == kw {
            1000
        } else if !label.is_empty() && (label.contains(&kw) || kw.contains(&label)) {
            500
        } else {
            let label_grams = text_grams(&label);
            let overlap = kw_grams.iter().filter(|g| label_grams.contains(g)).count() as i32;
            overlap * 20
        };
        if score <= 0 {
            continue;
        }
        let last_used = entry.get("last_used").and_then(Value::as_i64).unwrap_or(0);
        let uses = entry.get("uses").and_then(Value::as_u64).unwrap_or(0);
        let better = match best {
            None => true,
            Some((bs, bl, bu, _)) => {
                score > bs || (score == bs && (uses < bu || (uses == bu && last_used < bl)))
            }
        };
        if better {
            best = Some((score, last_used, uses, entry));
        }
    }
    best.map(|(_, _, _, e)| e).or_else(|| lru(entries))
}

fn management_allowed_target(chat: &ChatState, user_id: &str, now: i64) -> bool {
    chat.recent
        .iter()
        .rev()
        .take(80)
        .any(|e| e.role == "user" && e.user == user_id && now - e.ts <= 1800)
}

fn management_allowed_message(chat: &ChatState, message_id: &str, now: i64) -> bool {
    chat.recent
        .iter()
        .rev()
        .take(80)
        .any(|e| e.role == "user" && e.message_id == message_id && now - e.ts <= 1800)
}

async fn execute_management(
    ctx: &PluginContext,
    cfg: &Cfg,
    key: &str,
    group: &str,
    req: &agent::ActionReq,
    now: i64,
) -> Option<String> {
    if !cfg.management_open(group) {
        return None;
    }
    if !cfg.management_actions.iter().any(|a| a == &req.action) {
        return None;
    }
    let today = life::now().format("%Y-%m-%d").to_string();
    let (target_uid, target_mid) = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        let Some(chat) = data.chats.get(key) else {
            return None;
        };
        let uid = req.user_id.clone().unwrap_or_default();
        let mid = req.message_id.clone().unwrap_or_default();
        if cfg
            .management_excluded
            .iter()
            .any(|x| x == &uid || x == group)
        {
            return None;
        }
        match req.action.as_str() {
            "recall" => {
                if mid.is_empty() || !management_allowed_message(chat, &mid, now) {
                    return None;
                }
            }
            "mute" | "kick" => {
                if uid.is_empty() || !management_allowed_target(chat, &uid, now) {
                    return None;
                }
            }
            _ => return None,
        }
        let count = if chat.actions_day == today {
            chat.actions_count
        } else {
            0
        };
        if count >= cfg.management_daily {
            return None;
        }
        let key_target = if mid.is_empty() {
            uid.clone()
        } else {
            mid.clone()
        };
        let prefix = format!("{today} {} {}", req.action, key_target);
        if chat
            .action_log
            .iter()
            .rev()
            .take(30)
            .any(|l| l.starts_with(&prefix))
        {
            return None;
        }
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
            let desc = format!(
                "{today} {} {} {}",
                req.action,
                if target_uid.is_empty() {
                    &target_mid
                } else {
                    &target_uid
                },
                req.reason
            );
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            let chat = data.chats.entry(key.to_string()).or_default();
            if chat.actions_day != today {
                chat.actions_day = today;
                chat.actions_count = 0;
            }
            chat.actions_count = chat.actions_count.saturating_add(1);
            chat.action_log.push(desc.clone());
            if chat.action_log.len() > 50 {
                let drain = chat.action_log.len() - 50;
                chat.action_log.drain(0..drain);
            }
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
    let entries = shared_stickers(ctx).await;
    let Some(entry) = pick_shared_sticker(&entries, keyword) else {
        return false;
    };
    let Some(id) = sticker_id(entry) else {
        return false;
    };
    let exported = match ctx
        .call_timeout("sticker_export", json!({ "id": id }), 10_000)
        .await
    {
        Ok(value) => value,
        Err(error) => {
            ctx.log("warn", &format!("取出表情失败：{error}"));
            return false;
        }
    };
    let params = json!({
        "path": exported.get("path"), "name": exported.get("name"), "mime": exported.get("mime"),
        "image": true, "sticker": true,
    });
    match ctx.call_timeout("send_file", params, 30_000).await {
        Ok(_) => true,
        Err(error) => {
            ctx.log("warn", &format!("发送表情失败：{error}"));
            false
        }
    }
}

fn member_prompt(chat: &ChatState, cfg: &Cfg, now: i64) -> String {
    if !cfg.members_enabled || cfg.member_limit == 0 {
        return String::new();
    }
    let mut list: Vec<&MemberNote> = chat
        .members
        .values()
        .filter(|m| !m.note.trim().is_empty() && now - m.seen_at <= 86400)
        .collect();
    list.sort_by(|a, b| b.seen_at.cmp(&a.seen_at));
    list.truncate(cfg.member_limit);
    if list.is_empty() {
        return String::new();
    }
    let mut out = String::from("## 群友头像（最近说过话的群友长什么样）\n");
    for m in list {
        let name = if m.name.trim().is_empty() {
            m.user.trim()
        } else {
            m.name.trim()
        };
        out.push_str(&format!(
            "- {}：{}\n",
            name,
            m.note.trim().trim_end_matches(['。', '.'])
        ));
    }
    out
}

/// 长期记忆召回：用当前话题去宿主全文索引里翻更早的群聊（排除最近窗口与自己的话），
/// 命中才注入提示词；查不到或索引还没就绪就静默跳过，绝不影响正常搭话。
async fn long_term_recall(
    ctx: &PluginContext,
    cfg: &Cfg,
    trigger_text: &str,
    chat: &ChatState,
    now: i64,
    self_id: &str,
) -> String {
    if !cfg.recall_enabled || cfg.recall_max == 0 {
        return String::new();
    }
    let mut query = trigger_text.trim().to_string();
    if query.is_empty() {
        query = chat
            .recent
            .iter()
            .rev()
            .find(|e| e.role == "user" && !e.text.trim().is_empty())
            .map(|e| e.text.trim().to_string())
            .unwrap_or_default();
    }
    let query: String = query.chars().take(90).collect();
    if query.trim().is_empty() {
        return String::new();
    }
    let older = cfg.recall_older_minutes as i64 * 60;
    let recent_oldest = chat.recent.iter().map(|e| e.ts).min();
    let cutoff = match recent_oldest {
        Some(t) => (now - older).min(t),
        None => now - older,
    };
    let until = cutoff.max(1);
    let params = json!({
        "query": query.trim(),
        "limit": cfg.recall_max.saturating_mul(2).saturating_add(2).min(20),
        "until": until,
        "mode": "any",
    });
    let Ok(v) = ctx.history_search(params).await else {
        return String::new();
    };
    let mut lines: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let tz = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    let empty: Vec<Value> = Vec::new();
    let results = v.get("results").and_then(Value::as_array).unwrap_or(&empty);
    for r in results {
        if !self_id.is_empty() && r.get("user_id").and_then(Value::as_str) == Some(self_id) {
            continue;
        }
        let ts = r.get("ts").and_then(Value::as_i64).unwrap_or(0);
        if ts >= until {
            continue;
        }
        let text: String = r
            .get("snippet")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<String>()
            })
            .unwrap_or_else(|| {
                r.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            });
        let text: String = text.replace('\n', " ").trim().chars().take(96).collect();
        if text.is_empty() || seen.iter().any(|s| s == &text) {
            continue;
        }
        seen.push(text.clone());
        let when = chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.with_timezone(&tz).format("%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let sender = r
            .get("sender")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                format!(
                    "用户 {}",
                    r.get("user_id").and_then(Value::as_str).unwrap_or("?")
                )
            });
        lines.push(format!("· {when} {sender}：{text}"));
        if lines.len() >= cfg.recall_max {
            break;
        }
    }
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "\n\n## 更早以前的群聊回忆（按当前话题从历史记录里翻出来的，可能只是巧合）\n自然参考即可，别硬说「我记得」；与当下无关就当没看见。\n{}",
        lines.join("\n")
    )
}

async fn speak(
    ctx: &PluginContext,
    cfg: &Cfg,
    event: Option<&EventEnvelope>,
    key: &str,
    group: Option<&str>,
    trigger_text: &str,
    explicit: bool,
    extra_note: &str,
) -> bool {
    let mut chat = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        data.chats.get(key).cloned().unwrap_or_default()
    };
    let now = now_secs();
    let now_dt = life::now();
    let recall_note = long_term_recall(
        ctx,
        cfg,
        trigger_text,
        &chat,
        now,
        event.map(|e| e.self_id.as_str()).unwrap_or(""),
    )
    .await;
    let peak_stance = life::stance(&cfg.peak, now_dt);
    let reply_model = life::swap_reply_model(&cfg.reply_model, &cfg.peak, peak_stance);
    let persona = read_text(ctx, "persona.md", PERSONA);
    let self_facts = read_text(ctx, "self.md", SELF_TEMPLATE);
    let rules = read_text(ctx, "rules.md", RULES_TEMPLATE);
    let voice = read_text(ctx, "voice.md", VOICE_TEMPLATE);
    let mut system =
        format!("{persona}\n\n## 本体档案\n{self_facts}\n\n## 群规\n{rules}\n\n## 语感\n{voice}");

    // 群与自己的身份信息（缓存 10 分钟，取不到就用上次的）
    if let Some(group) = group {
        if cfg.identity_enabled {
            if now - chat.identity_at > 600 || chat.group_name.is_empty() {
                if let Ok(v) = ctx
                    .satori_api("guild.get", json!({"guild_id": group}))
                    .await
                {
                    let root = v.get("result").unwrap_or(&v);
                    if let Some(name) = root.get("name").and_then(Value::as_str) {
                        chat.group_name = name.to_string();
                    }
                }
                let mut avatar_url = String::new();
                if let Some(ev) = event {
                    if !ev.self_id.is_empty() {
                        if let Ok(m) = ctx.member_get(group, &ev.self_id).await {
                            let mem = m.get("member").unwrap_or(&m);
                            if let Some(n) = mem
                                .get("nick")
                                .or_else(|| mem.get("name"))
                                .or_else(|| mem.pointer("/user/name"))
                                .and_then(Value::as_str)
                            {
                                chat.bot_name = n.to_string();
                            }
                            if let Some(t) = mem.get("title").and_then(Value::as_str) {
                                chat.bot_title = t.to_string();
                            }
                            if let Some(av) = mem
                                .pointer("/user/avatar")
                                .or_else(|| mem.get("avatar"))
                                .and_then(Value::as_str)
                            {
                                if av.starts_with("http://") || av.starts_with("https://") {
                                    avatar_url = av.to_string();
                                }
                            }
                        }
                    }
                }
                chat.identity_at = now;
                // 头像描述：换了头像立即看；没有描述时 1 小时后重试；有描述则 6 小时复核一次。
                let note_stale = if chat.avatar_note.is_empty() {
                    now - chat.avatar_at > 3600
                } else {
                    now - chat.avatar_at > 6 * 3600
                };
                if !avatar_url.is_empty() && (chat.bot_avatar != avatar_url || note_stale) {
                    let av_key = event
                        .map(|ev| {
                            if !ev.platform.is_empty() {
                                format!("{}:{}", ev.platform, ev.self_id)
                            } else {
                                ev.login_id.clone()
                            }
                        })
                        .filter(|k| !k.is_empty())
                        .unwrap_or_else(|| format!("ambient:{key}"));
                    let av_model = if cfg.gate_model.trim().is_empty() {
                        cfg.reply_model.clone()
                    } else {
                        cfg.gate_model.clone()
                    };
                    match ctx
                        .service_call_with_timeout(
                            "oai",
                            "social_avatar",
                            json!({
                                "url": avatar_url, "key": av_key, "model": av_model,
                            }),
                            20_000,
                        )
                        .await
                    {
                        Ok(v) => {
                            let note = v
                                .get("note")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if let Some(warning) = v
                                .get("warning")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                ctx.log("info", &format!("头像描述暂不可用：{warning}"));
                            }
                            if !note.is_empty() {
                                if chat.avatar_note != note {
                                    ctx.log("info", &format!("头像描述已更新：{note}"));
                                }
                                chat.avatar_note = note;
                            }
                        }
                        Err(error) => {
                            ctx.log("info", &format!("头像描述暂不可用：{}", error.message))
                        }
                    }
                    chat.bot_avatar = avatar_url;
                    chat.avatar_at = now;
                }
                let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
                let mut data = load_data(ctx);
                let stored = data.chats.entry(key.to_string()).or_default();
                stored.group_name = chat.group_name.clone();
                stored.bot_name = chat.bot_name.clone();
                stored.bot_title = chat.bot_title.clone();
                stored.identity_at = chat.identity_at;
                stored.bot_avatar = chat.bot_avatar.clone();
                stored.avatar_note = chat.avatar_note.clone();
                stored.avatar_at = chat.avatar_at;
                save_data(ctx, &data);
            }
            if !chat.group_name.is_empty()
                || !chat.bot_name.is_empty()
                || !chat.avatar_note.is_empty()
            {
                let avatar = if chat.avatar_note.is_empty() {
                    String::new()
                } else {
                    format!(
                        "；你的头像：{}（有人夸头像或问你头像是什么，说的就是这张）",
                        chat.avatar_note.trim_end_matches(['。', '.'])
                    )
                };
                system.push_str(&format!(
                    "\n\n## 本群信息\n群名：{}；你在这个群里的名片：{}；群头衔：{}{}",
                    chat.group_name,
                    if chat.bot_name.is_empty() {
                        "（未知）"
                    } else {
                        &chat.bot_name
                    },
                    if chat.bot_title.is_empty() {
                        "（无）"
                    } else {
                        &chat.bot_title
                    },
                    avatar
                ));
            }
        }
    }
    let mp = member_prompt(&chat, cfg, now);
    if !mp.is_empty() {
        system.push_str("\n\n");
        system.push_str(&mp);
    }
    // 群友说话样本 / 自己最近说的话 / 见闻（口吻、引用与防复读）
    if cfg.voice_samples > 0 && !chat.samples.is_empty() {
        let picked: Vec<String> = chat
            .samples
            .iter()
            .rev()
            .take(cfg.voice_samples)
            .rev()
            .map(|s| format!("· {}", s.chars().take(60).collect::<String>()))
            .collect();
        system.push_str(&format!(
            "\n\n## 群友说话样本（学语气与句长，别照抄内容）\n{}",
            picked.join("\n")
        ));
    }
    if !chat.spoken_lines.is_empty() {
        let lines: Vec<String> = chat
            .spoken_lines
            .iter()
            .rev()
            .take(8)
            .rev()
            .map(|s| format!("· {}", s.chars().take(80).collect::<String>()))
            .collect();
        system.push_str(&format!(
            "\n\n## 你最近说过的话（别重复自己刚说过的意思或句式）\n{}",
            lines.join("\n")
        ));
    }
    if !chat.observations.is_empty() {
        let obs: Vec<String> = chat
            .observations
            .iter()
            .rev()
            .take(cfg.observations_limit.max(1))
            .map(|s| format!("· {}", s))
            .collect();
        system.push_str(&format!("\n\n## 群里最近的见闻\n{}", obs.join("\n")));
    }
    if cfg.memory_enabled {
        let mem = agent::format_memory_prompt(&chat.threads, &chat.lore, &chat.claims, &chat.notes);
        if !mem.is_empty() {
            system.push_str("\n\n");
            system.push_str(&mem);
        }
    }
    if !recall_note.is_empty() {
        system.push_str(&recall_note);
    }
    if cfg.learning_enabled {
        let learn = agent::format_learning_prompt(&chat.learn_profile);
        if !learn.is_empty() {
            system.push_str("\n\n");
            system.push_str(&learn);
        }
    }
    if cfg.sticker_max > 0 {
        let shared = shared_stickers(ctx).await;
        if !shared.is_empty() {
            let hints = sticker_ranked_hints(&shared, &chat.recent, 12);
            let sp = agent::format_sticker_prompt(&hints);
            if !sp.is_empty() {
                system.push_str("\n\n");
                system.push_str(&sp);
            }
        }
    }
    let mgmt_open = group.is_some_and(|g| cfg.management_open(g));
    if mgmt_open {
        system.push_str("\n\n");
        system.push_str(&agent::format_management_prompt(
            &cfg.management_actions,
            true,
        ));
    }
    if cfg.life_enabled
        && cfg
            .world
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        let mut world_state = load_world(ctx);
        life::world_tick(&mut world_state, &cfg.world, now_dt);
        system.push_str("\n\n");
        system.push_str(&life::world_prompt(&cfg.world, &world_state, now_dt));
        save_world(ctx, &world_state);
    }
    if !extra_note.trim().is_empty() {
        system.push_str("\n\n");
        system.push_str(extra_note.trim());
    }
    let instruction = if explicit || trigger_text.is_empty() {
        if !trigger_text.is_empty() {
            format!(
                "\n\n[系统] 有人叫了你（{trigger_text}）。请以你的身份自然地在群里回一句，只输出要发送的群消息正文。"
            )
        } else {
            "\n\n[系统] 请以你的身份自然地在群里接一句，只输出要发送的群消息正文。".into()
        }
    } else {
        format!(
            "\n\n[系统] 群友刚才说的是：{trigger_text}\n请以你的身份自然地在群里接一句，只输出要发送的群消息正文。"
        )
    };
    system.push_str(&instruction);
    let window = format_window(&chat.recent, cfg.context_turns, mgmt_open);
    let mut user_parts: Vec<Value> = vec![
        json!({"type": "text", "text": format!("最近的群聊：\n{window}\n\n请你现在要说的话：")}),
    ];
    if cfg.images_enabled {
        let imgs = recent_image_parts(ctx, &chat.recent, cfg.image_limit).await;
        user_parts.extend(imgs);
    }
    let user_content = if user_parts.len() > 1 {
        json!(user_parts)
    } else {
        json!(user_parts[0].get("text").cloned().unwrap_or(json!("")))
    };

    // 工具调用（复用 oai 的群聊能力层；有额度与步数上限）
    let tools: Vec<Value> = if cfg.tools_enabled {
        ctx.service_call_with_timeout("oai", "agent_tools", json!({}), 5_000)
            .await
            .ok()
            .and_then(|v| v.get("tools").and_then(Value::as_array).cloned())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let max_steps = cfg.tool_steps.max(1) as usize;
    let mut conversation = vec![
        json!({"role": "system", "content": system}),
        json!({"role": "user", "content": user_content}),
    ];
    let mut raw = String::new();
    let mut model_error: Option<String> = None;
    let today = today_bj();
    let budget_day = if chat.tool_actions_day == today {
        chat.tool_actions_day.clone()
    } else {
        today.clone()
    };
    let mut budget_used = if chat.tool_actions_day == today {
        chat.tool_actions_count
    } else {
        0
    };
    let mut tools_called = 0u32;
    let mut quota_exhausted = false;
    let mut cancelled = false;
    if tools.is_empty() || !cfg.tools_enabled {
        let mut params = json!({ "model": reply_model, "messages": conversation, "thinking": cfg.thinking, "max_tokens": 600 });
        if let Some(temp) = cfg.temperature {
            params["temperature"] = json!(temp);
        }
        match call_oai_text(ctx, params).await {
            Ok(text) => raw = text,
            Err(error) => model_error = Some(error),
        }
    } else {
        for step in 0..=max_steps {
            let mut params = json!({ "model": reply_model, "messages": conversation, "thinking": cfg.thinking, "max_tokens": 600 });
            if let Some(temp) = cfg.temperature {
                params["temperature"] = json!(temp);
            }
            if step < max_steps && !quota_exhausted {
                params["tools"] = json!(tools);
            }
            let value = match call_oai(ctx, params).await {
                Ok(v) => v,
                Err(error) => {
                    model_error = Some(error);
                    break;
                }
            };
            let text = value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let calls = value
                .get("tool_calls")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if calls.is_empty() || step >= max_steps {
                raw = text;
                break;
            }
            conversation.push(json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }, "tool_calls": calls}));
            let mut hit_quota = false;
            for call in calls.iter().take(4) {
                let id = call
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = call
                    .pointer("/function/name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let args: Value = match call.pointer("/function/arguments") {
                    Some(Value::String(raw_args)) => {
                        serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}))
                    }
                    Some(other) => other.clone(),
                    None => json!({}),
                };
                if cfg.tool_action_budget > 0 && budget_used >= cfg.tool_action_budget {
                    conversation.push(json!({"role": "tool", "tool_call_id": id, "content": "今日群聊工具动作额度已用完，请直接用已有信息回答或保持沉默。"}));
                    hit_quota = true;
                    continue;
                }
                budget_used += 1;
                tools_called += 1;
                let (platform, login_id, self_id, channel_id, user_id) = event
                    .map(|e| {
                        (
                            e.platform.clone(),
                            e.login_id.clone(),
                            e.self_id.clone(),
                            e.channel_id.clone(),
                            e.user_id.clone(),
                        )
                    })
                    .unwrap_or_default();
                let res = ctx.service_call_with_timeout("oai", "agent_tool", json!({
                    "name": name, "args": args, "model": reply_model,
                    "platform": platform, "login_id": login_id, "self_id": self_id,
                    "channel_id": channel_id, "group_id": group.unwrap_or(""), "user_id": user_id, "user_name": "",
                }), 60_000).await;
                let (content, images) = match res {
                    Ok(v) => {
                        let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
                        let c = if ok {
                            v.get("result")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string()
                        } else {
                            format!(
                                "工具执行失败：{}",
                                v.get("error").and_then(Value::as_str).unwrap_or("")
                            )
                        };
                        let imgs: Vec<String> = v
                            .get("images")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        (c, imgs)
                    }
                    Err(error) => (format!("工具调用失败：{}", error.message), Vec::new()),
                };
                conversation.push(json!({"role": "tool", "tool_call_id": id, "content": content.chars().take(8000).collect::<String>()}));
                if !images.is_empty() {
                    let mut parts = vec![json!({"type": "text", "text": "（工具附上的图片）"})];
                    for url in images.into_iter().take(3) {
                        parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                    }
                    conversation.push(json!({"role": "user", "content": parts}));
                }
                if ctx.is_cancelled() {
                    cancelled = true;
                    break;
                }
            }
            if cancelled {
                break;
            }
            if hit_quota {
                quota_exhausted = true;
            }
        }
    }
    // 只要真的调用过工具就把当日预算落盘：哪怕这一轮最终没开口或被打断，也不能让额度清零重算。
    if tools_called > 0 {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let chat2 = data.chats.entry(key.to_string()).or_default();
        chat2.tool_actions_day = budget_day.clone();
        chat2.tool_actions_count = budget_used;
        save_data(ctx, &data);
    }
    if cancelled {
        return false;
    }
    if let Some(error) = model_error {
        if raw.trim().is_empty() {
            ctx.log("warn", &format!("搭话发言失败：{error}"));
            return false;
        }
    }
    let markers = agent::parse_markers(&raw, &cfg.management_actions);
    let mut action_desc: Option<String> = None;
    if let (Some(req), Some(group)) = (markers.action.clone(), group) {
        action_desc = execute_management(ctx, cfg, key, group, &req, now).await;
    }
    let reply_text: String = markers
        .text
        .trim()
        .trim_matches('"')
        .trim()
        .chars()
        .take(1500)
        .collect();
    // 引用概率：按配置偶尔引用最近某一条群友消息
    let mut reply_to: Option<String> = None;
    if cfg.quote_probability > 0.0 {
        let roll = random_roll(&format!("{key}:{now}"), 1000);
        if (roll as f64) < cfg.quote_probability * 1000.0 {
            let candidates: Vec<&Entry> = chat
                .recent
                .iter()
                .rev()
                .filter(|e| e.role == "user" && !e.message_id.is_empty())
                .take(6)
                .collect();
            if !candidates.is_empty() {
                let pick = random_roll(&format!("{key}:{now}:q"), candidates.len() as u64) as usize;
                reply_to = Some(candidates[pick].message_id.clone());
            }
        }
    }
    let mut sent = false;
    if !reply_text.is_empty() {
        let mut send_params = json!({ "text": reply_text });
        if let Some(rid) = &reply_to {
            send_params["reply_to"] = json!(rid);
        }
        match ctx.call_timeout("send_message", send_params, 25_000).await {
            Ok(_) => {
                sent = true;
            }
            Err(error) => ctx.log("warn", &format!("搭话发送失败：{error}")),
        }
    }
    if let Some(keyword) = markers.sticker.as_deref() {
        if cfg.sticker_max > 0 && send_sticker(ctx, keyword).await {
            sent = true;
        }
    }
    if !sent && action_desc.is_none() {
        return false;
    }
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let chat2 = data.chats.entry(key.to_string()).or_default();
        if !reply_text.is_empty() {
            chat2.recent.push(Entry {
                role: "assistant".into(),
                user: String::new(),
                text: reply_text.clone(),
                ts: now,
                message_id: String::new(),
                image: String::new(),
            });
            let cap = cfg.context_turns * 2;
            if chat2.recent.len() > cap {
                let drain = chat2.recent.len() - cap;
                chat2.recent.drain(0..drain);
            }
            chat2.spoken_lines.push(reply_text.clone());
            if chat2.spoken_lines.len() > 12 {
                let drain = chat2.spoken_lines.len() - 12;
                chat2.spoken_lines.drain(0..drain);
            }
        }
        chat2.last_spoke = now;
        chat2.spoken.retain(|t| *t >= now - 3600);
        chat2.spoken.push(now);
        chat2.gate_streak = 0;
        if chat2.spoke_day != today {
            chat2.spoke_day = today.clone();
            chat2.spoke_day_count = 0;
        }
        chat2.spoke_day_count = chat2.spoke_day_count.saturating_add(1);
        if cfg.assist_newcomers {
            chat2.newcomers.clear();
        }
        save_data(ctx, &data);
    }
    if cfg.life_enabled || cfg.mood_enabled {
        let mut world_state = load_world(ctx);
        life::world_tick(&mut world_state, &cfg.world, now_dt);
        world_state.spoke_today = world_state.spoke_today.saturating_add(1);
        life::touch_mood(&mut world_state, if explicit { 2.5 } else { 4.0 });
        save_world(ctx, &world_state);
    }
    ctx.log(
        "info",
        &format!(
            "已搭话（{}，{} 字{}，工具 {} 次）",
            if explicit { "点名" } else { "判定通过" },
            reply_text.chars().count(),
            action_desc
                .as_ref()
                .map(|d| format!("，群管：{d}"))
                .unwrap_or_default(),
            tools_called
        ),
    );
    true
}

async fn gate_and_speak(
    ctx: &PluginContext,
    cfg: &Cfg,
    event: &EventEnvelope,
    key: &str,
    group: Option<&str>,
    trigger_text: &str,
    explicit: bool,
) -> bool {
    let now = now_secs();
    let mut explicit = explicit;
    let mut extra_note = String::new();
    if let Some(group) = group {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let chat = data.chats.entry(key.to_string()).or_default();
        let within = cfg.newcomer_within_seconds as i64;
        chat.newcomers.retain(|(_, ts)| now - *ts <= within);
        if cfg.assist_newcomers && !chat.newcomers.is_empty() {
            let names: Vec<String> = chat.newcomers.iter().map(|(u, _)| u.clone()).collect();
            extra_note = format!(
                "[系统] 有新人刚进群（{}），可以自然打个招呼、顺便回答他们的问题；这一句不必经过判定。",
                names.join("、")
            );
            explicit = true;
        }
        let _ = group;
        save_data(ctx, &data);
    }
    let (recent_snapshot, last_spoke, last_gate, spoken, chat_snapshot) = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        let chat = data.chats.get(key).cloned().unwrap_or_default();
        (
            chat.recent.clone(),
            chat.last_spoke,
            chat.last_gate,
            chat.spoken.clone(),
            chat,
        )
    };
    if !explicit {
        if cfg.cooldown_seconds > 0 && now - last_spoke < cfg.cooldown_seconds as i64 {
            ctx.log("info", "搭话冷却中，跳过");
            return false;
        }
        if cfg.max_per_hour > 0 {
            let count = spoken.iter().filter(|t| **t >= now - 3600).count();
            if count >= cfg.max_per_hour {
                ctx.log("info", "本小时搭话次数已达上限，跳过");
                return false;
            }
        }
    }
    let now_dt = life::now();
    let peak_stance = life::stance(&cfg.peak, now_dt);
    if !explicit && peak_stance == life::Stance::Asleep {
        ctx.log("info", "高峰时段停用，跳过搭话");
        return false;
    }
    if !explicit && peak_stance == life::Stance::Dozing {
        let (gate_gap, reply_limit) = life::doze_config(&cfg.peak);
        if gate_gap == 0 {
            ctx.log("info", "高峰时段休眠，仅点名/指令唤醒");
            return false;
        }
        if last_gate > 0 && now - last_gate < gate_gap as i64 {
            return false;
        }
        if reply_limit > 0 && spoken.iter().filter(|t| **t >= now - 3600).count() >= reply_limit {
            ctx.log("info", "高峰打盹已达每小时发言上限，跳过");
            return false;
        }
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        data.chats.entry(key.to_string()).or_default().last_gate = now;
        save_data(ctx, &data);
    }
    let gate_model = life::swap_gate_model(
        &if cfg.gate_model.trim().is_empty() {
            cfg.reply_model.clone()
        } else {
            cfg.gate_model.clone()
        },
        &cfg.peak,
        peak_stance,
    );
    if !explicit {
        if gate_model.trim().is_empty() {
            return false;
        }
        let mut threshold = cfg.threshold();
        // 答疑：像问题的消息放宽一点门槛并提醒可以简洁回答
        if cfg.assist_questions && is_question(trigger_text) {
            threshold = (threshold - 8).max(0);
            extra_note
                .push_str("\n[系统] 有群友在提问，如果你知道可以简洁回答（不知道就别硬编）。");
        }
        // 自适应：连续几次差一点过线后下次放宽
        if cfg.adaptive_enabled && chat_snapshot.gate_streak >= 3 {
            threshold = (threshold - cfg.adaptive_relax as i64).max(0);
        }
        // 冷却/刚说过话抬价：最近 15 分钟说得越多门槛越高
        if cfg.cooldown_escalation {
            let recent_spokes = spoken.iter().filter(|t| **t >= now - 900).count() as i64;
            if recent_spokes > 0 {
                threshold = (threshold + (recent_spokes * 6).min(24)).min(100);
            }
        }
        // 每日预算：达到后抬价；突破开关允许特别高的分数仍说一句
        let mut over_budget = false;
        if cfg.daily_budget > 0 {
            let today = today_bj();
            let count = if chat_snapshot.spoke_day == today {
                chat_snapshot.spoke_day_count
            } else {
                0
            };
            if count >= cfg.daily_budget {
                over_budget = true;
                threshold = (threshold + 15).min(100);
            }
        }
        let window = format_window(&recent_snapshot, cfg.context_turns, false);
        let Some(score) = run_gate(ctx, cfg, &window, &gate_model, &recent_snapshot).await else {
            return false;
        };
        let base_threshold = cfg.threshold();
        let pass = score >= threshold
            || (over_budget && cfg.budget_breakthrough && score >= (base_threshold + 20).min(100));
        ctx.log(
            "info",
            &format!(
                "搭话判定分数 {score}，门槛 {threshold}{}",
                if pass { "" } else { "，不开口" }
            ),
        );
        {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            let chat = data.chats.entry(key.to_string()).or_default();
            if pass {
                chat.gate_streak = 0;
            } else if score >= threshold - 8 {
                chat.gate_streak = chat.gate_streak.saturating_add(1);
            } else {
                chat.gate_streak = 0;
            }
            save_data(ctx, &data);
        }
        if !pass {
            return false;
        }
    } else {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        data.chats.entry(key.to_string()).or_default().gate_streak = 0;
        save_data(ctx, &data);
    }
    speak(
        ctx,
        cfg,
        Some(event),
        key,
        group,
        trigger_text,
        explicit,
        &extra_note,
    )
    .await
}

fn member_stale(cfg: &Cfg, entry: Option<&MemberNote>, now: i64) -> bool {
    match entry {
        None => true,
        Some(m) => {
            if m.note.trim().is_empty() {
                m.checked_at == 0 || now - m.checked_at > 3600
            } else {
                now - m.checked_at > cfg.member_refresh_hours as i64 * 3600
            }
        }
    }
}

fn member_vision_model(cfg: &Cfg) -> String {
    if cfg.gate_model.trim().is_empty() {
        cfg.reply_model.clone()
    } else {
        cfg.gate_model.clone()
    }
}

async fn submit_member_job(
    ctx: &PluginContext,
    cfg: &Cfg,
    key: &str,
    group: &str,
    platform: &str,
    users: Vec<String>,
) -> Result<(), String> {
    if users.is_empty() {
        return Ok(());
    }
    let payload = json!({
        "key": key, "group": group, "platform": platform, "model": member_vision_model(cfg), "users": users,
    });
    submit_job(ctx, "member_avatar", payload, 90_000).await
}

async fn maybe_schedule_tick(ctx: &PluginContext, cfg: &Cfg, event: &EventEnvelope, key: &str) {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return;
    };
    if !(cfg.scan_enabled || cfg.learning_enabled || cfg.members_enabled) {
        return;
    }
    let every = if cfg.scan_enabled {
        cfg.scan_interval_seconds.clamp(5, 60)
    } else {
        15
    };
    let channel = if event.channel_id.is_empty() {
        group
    } else {
        event.channel_id.as_str()
    };
    let id = format!("ambient_tick_{group}");
    let payload = json!({ "phase": "ambient_tick", "group": group, "chat_key": key });
    if let Err(error) = ctx
        .schedule_set_for(&id, every, channel, Some(group), payload)
        .await
    {
        ctx.log("warn", &format!("登记扫群定时任务失败：{error}"));
    }
}

async fn maybe_trigger_reflect(ctx: &PluginContext, cfg: &Cfg, key: &str) {
    if !cfg.reflect_enabled || !cfg.memory_enabled {
        return;
    }
    let now = now_secs();
    let payload = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let (due, payload) = if let Some(chat) = data.chats.get(key) {
            if chat.reflect_pending
                || chat.fresh < cfg.reflect_min_fresh.max(1)
                || now - chat.last_reflect < cfg.reflect_interval_minutes as i64 * 60
            {
                (false, Value::Null)
            } else {
                let recent: Vec<Value> = chat
                    .recent
                    .iter()
                    .rev()
                    .take(60)
                    .rev()
                    .map(|e| {
                        json!({
                            "role": e.role, "user": e.user, "text": e.text, "ts": e.ts
                        })
                    })
                    .collect();
                let existing = json!({ "threads": chat.threads, "lore": chat.lore, "claims": chat.claims, "notes": chat.notes });
                (
                    true,
                    json!({ "key": key, "recent": recent, "existing": existing, "model": cfg.cheap_model() }),
                )
            }
        } else {
            (false, Value::Null)
        };
        if due {
            if let Some(chat) = data.chats.get_mut(key) {
                chat.reflect_pending = true;
            }
            save_data(ctx, &data);
        }
        payload
    };
    if payload.is_null() {
        return;
    }
    if let Err(error) = submit_job(ctx, "reflect", payload, 120_000).await {
        ctx.log("warn", &format!("提交复盘任务失败：{error}"));
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(key) {
            chat.reflect_pending = false;
            save_data(ctx, &data);
        }
    }
}

async fn maybe_trigger_learn(ctx: &PluginContext, cfg: &Cfg, key: &str, idle_enough: bool) {
    if !cfg.learning_enabled || !idle_enough {
        return;
    }
    let now = now_secs();
    let payload = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let (due, payload) = if let Some(chat) = data.chats.get(key) {
            if chat.learn_pending
                || chat.learn_fresh < cfg.learning_min_messages.max(2)
                || now - chat.last_learn < cfg.learning_interval_minutes as i64 * 60
            {
                (false, Value::Null)
            } else {
                let samples: Vec<String> = chat
                    .recent
                    .iter()
                    .rev()
                    .filter(|e| e.role == "user" && !e.text.trim().is_empty())
                    .take(40)
                    .map(|e| e.text.chars().take(120).collect::<String>())
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                (
                    true,
                    json!({ "key": key, "samples": samples, "model": cfg.learn_model() }),
                )
            }
        } else {
            (false, Value::Null)
        };
        if due {
            if let Some(chat) = data.chats.get_mut(key) {
                chat.learn_pending = true;
            }
            save_data(ctx, &data);
        }
        payload
    };
    if payload.is_null() {
        return;
    }
    if let Err(error) = submit_job(ctx, "learn", payload, 120_000).await {
        ctx.log("warn", &format!("提交风格学习任务失败：{error}"));
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(key) {
            chat.learn_pending = false;
            save_data(ctx, &data);
        }
    }
}

async fn handle_tick(ctx: &PluginContext, cfg: &Cfg, event: &EventEnvelope) {
    let payload = &event.payload;
    if payload.get("phase").and_then(Value::as_str) != Some("ambient_tick") {
        return;
    }
    let Some(group) = payload
        .get("group")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    if !cfg.groups.iter().any(|g| g == group || g == "*") {
        return;
    }
    let key = payload
        .get("chat_key")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("g:{group}"));
    let now = now_secs();
    let (scan_payload, learn_payload, member_users) = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let mut scan = None;
        let mut learn = None;
        let mut member_users: Vec<String> = Vec::new();
        if let Some(chat) = data.chats.get_mut(&key) {
            if cfg.scan_enabled
                && !chat.scan_pending
                && now - chat.last_scan >= cfg.scan_interval_seconds as i64
                && !chat.recent.is_empty()
            {
                let latest = chat.recent.last().map(|e| e.ts).unwrap_or(0);
                if latest > chat.last_scan {
                    chat.last_scan = now;
                    chat.scan_pending = true;
                    scan = Some(json!({ "key": key, "group": group }));
                }
            }
            let latest = chat.recent.last().map(|e| e.ts).unwrap_or(0);
            let idle_enough = latest == 0 || now - latest >= cfg.learning_idle_seconds as i64;
            if cfg.learning_enabled
                && !chat.learn_pending
                && idle_enough
                && chat.learn_fresh >= cfg.learning_min_messages.max(2)
                && now - chat.last_learn >= cfg.learning_interval_minutes as i64 * 60
            {
                let samples: Vec<String> = chat
                    .recent
                    .iter()
                    .rev()
                    .filter(|e| e.role == "user" && !e.text.trim().is_empty())
                    .take(40)
                    .map(|e| e.text.chars().take(120).collect::<String>())
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                chat.learn_pending = true;
                learn = Some(json!({ "key": key, "samples": samples, "model": cfg.learn_model() }));
            }
            if cfg.members_enabled && cfg.member_limit > 0 {
                let mut seen = std::collections::HashSet::new();
                for e in chat.recent.iter().rev() {
                    if e.role != "user" || e.user.trim().is_empty() || now - e.ts > 1800 {
                        continue;
                    }
                    if !seen.insert(e.user.clone()) {
                        continue;
                    }
                    if member_stale(cfg, chat.members.get(&e.user), now) {
                        let entry = chat.members.entry(e.user.clone()).or_default();
                        entry.user = e.user.clone();
                        if entry.seen_at == 0 {
                            entry.seen_at = e.ts;
                        }
                        entry.checked_at = now;
                        member_users.push(e.user.clone());
                        if member_users.len() >= 2 {
                            break;
                        }
                    }
                }
                chat.members.retain(|_, m| now - m.seen_at <= 7 * 86400);
            }
            if scan.is_some() || learn.is_some() || !member_users.is_empty() {
                save_data(ctx, &data);
            }
        }
        (scan, learn, member_users)
    };
    if let Some(payload) = scan_payload {
        if let Err(error) = submit_job(ctx, "scan", payload, 180_000).await {
            ctx.log("warn", &format!("提交扫群任务失败：{error}"));
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            if let Some(chat) = data.chats.get_mut(&key) {
                chat.scan_pending = false;
                save_data(ctx, &data);
            }
        }
    }
    if let Some(payload) = learn_payload {
        if let Err(error) = submit_job(ctx, "learn", payload, 120_000).await {
            ctx.log("warn", &format!("提交风格学习任务失败：{error}"));
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            if let Some(chat) = data.chats.get_mut(&key) {
                chat.learn_pending = false;
                save_data(ctx, &data);
            }
        }
    }
    if !member_users.is_empty() {
        let platform = if event.platform.is_empty() {
            "unknown"
        } else {
            event.platform.as_str()
        };
        let users = member_users.clone();
        if let Err(error) = submit_member_job(ctx, cfg, &key, group, platform, member_users).await {
            ctx.log("warn", &format!("提交群友头像任务失败：{error}"));
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            if let Some(chat) = data.chats.get_mut(&key) {
                for user in users {
                    if let Some(m) = chat.members.get_mut(&user) {
                        m.checked_at = 0;
                    }
                }
                save_data(ctx, &data);
            }
        }
    }
}

fn clear_pending(ctx: &PluginContext, key: &str, field: &str) {
    let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut data = load_data(ctx);
    if let Some(chat) = data.chats.get_mut(key) {
        if field == "scan" {
            chat.scan_pending = false;
        } else if field == "learn" {
            chat.learn_pending = false;
        } else if field == "reflect" {
            chat.reflect_pending = false;
        }
        save_data(ctx, &data);
    }
}

async fn run_reflect_job(
    ctx: &PluginContext,
    cfg: &Cfg,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, ProtoError> {
    let key = job
        .payload
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if key.is_empty() {
        return Err(ProtoError::new("bad_params", "missing key"));
    }
    let now = now_secs();
    let payload = job.payload.clone();
    let recent: Vec<Entry> = payload
        .get("recent")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| serde_json::from_value::<Entry>(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let window = format_window(&recent, 30, false);
    let existing = payload.get("existing").cloned().unwrap_or(Value::Null);
    let model = payload
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| cfg.cheap_model());
    let messages = json!([
        { "role": "system", "content": REFLECT_PROMPT },
        { "role": "user", "content": format!("最近的群聊：\n{window}\n\n已有记忆：{existing}\n\n请整理。") }
    ]);
    let params =
        json!({ "model": model, "messages": messages, "thinking": "off", "max_tokens": 300 });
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
    if result.threads.is_empty()
        && result.lore.is_empty()
        && result.claims.is_empty()
        && result.notes.is_empty()
    {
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
            if !result.threads.is_empty() {
                chat.threads = result.threads.iter().rev().take(6).rev().cloned().collect();
            }
            for item in &result.lore {
                if !chat.lore.contains(item) {
                    chat.lore.push(item.clone());
                }
            }
            if chat.lore.len() > 8 {
                let d = chat.lore.len() - 8;
                chat.lore.drain(0..d);
            }
            for item in &result.claims {
                if !chat.claims.contains(item) {
                    chat.claims.push(item.clone());
                }
            }
            if chat.claims.len() > 8 {
                let d = chat.claims.len() - 8;
                chat.claims.drain(0..d);
            }
            for item in &result.notes {
                if !chat.notes.contains(item) {
                    chat.notes.push(item.clone());
                }
            }
            if chat.notes.len() > 30 {
                let d = chat.notes.len() - 30;
                chat.notes.drain(0..d);
            }
            chat.fresh = 0;
            chat.last_reflect = now;
            chat.reflect_pending = false;
            line = format!(
                "复盘完成：{key} 事 {} / 梗 {} / 我 {} / 记 {}",
                chat.threads.len(),
                chat.lore.len(),
                chat.claims.len(),
                chat.notes.len()
            );
            save_data(ctx, &data);
        }
        line
    };
    if !log_line.is_empty() {
        ctx.log("info", &log_line);
    }
    Ok(json!({ "ok": true, "threads": result.threads.len() }))
}

async fn run_learn_job(
    ctx: &PluginContext,
    cfg: &Cfg,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, ProtoError> {
    let key = job
        .payload
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if key.is_empty() {
        return Err(ProtoError::new("bad_params", "missing key"));
    }
    let samples: Vec<String> = job
        .payload
        .get("samples")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if samples.is_empty() {
        clear_pending(ctx, &key, "learn");
        return Err(ProtoError::new("bad_params", "no samples"));
    }
    let model = job
        .payload
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| cfg.learn_model());
    let now = now_secs();
    let messages = json!([
        { "role": "system", "content": LEARN_PROMPT },
        { "role": "user", "content": format!("群友最近的消息：\n{}", samples.join("\n")) }
    ]);
    let params =
        json!({ "model": model, "messages": messages, "thinking": "off", "max_tokens": 300 });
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

async fn run_scan_job(
    ctx: &PluginContext,
    cfg: &Cfg,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, ProtoError> {
    let key = job
        .payload
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let group = job
        .payload
        .get("group")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let now = now_secs();
    let snapshot = {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let data = load_data(ctx);
        data.chats.get(&key).cloned()
    };
    let Some(chat) = snapshot else {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "no_chat" }));
    };
    if chat.recent.is_empty() {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "empty" }));
    }
    if cfg.cooldown_seconds > 0 && now - chat.last_spoke < cfg.cooldown_seconds as i64 {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "cooldown" }));
    }
    if cfg.max_per_hour > 0
        && chat.spoken.iter().filter(|t| **t >= now - 3600).count() >= cfg.max_per_hour
    {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "rate" }));
    }
    let stance = life::stance(&cfg.peak, life::now());
    if matches!(stance, life::Stance::Asleep) {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "asleep" }));
    }
    let window = format_window(&chat.recent, cfg.context_turns, false);
    let gate_model = life::swap_gate_model(&cfg.cheap_model(), &cfg.peak, stance);
    if gate_model.trim().is_empty() {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "no_gate" }));
    }
    let Some(score) = run_gate(ctx, cfg, &window, &gate_model, &chat.recent).await else {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "gate_error" }));
    };
    let threshold = cfg.threshold();
    ctx.log("info", &format!("扫群判定分数 {score}，门槛 {threshold}"));
    if score < threshold {
        clear_pending(ctx, &key, "scan");
        return Ok(json!({ "ok": false, "reason": "below", "score": score }));
    }
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        if let Some(chat) = data.chats.get_mut(&key) {
            chat.last_gate = now;
            save_data(ctx, &data);
        }
    }
    let sent = speak(ctx, cfg, None, &key, Some(&group), "", false, "").await;
    clear_pending(ctx, &key, "scan");
    Ok(json!({ "ok": sent, "score": score }))
}

async fn run_sticker_job(
    ctx: &PluginContext,
    cfg: &Cfg,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, ProtoError> {
    let url = job
        .payload
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(ProtoError::new("bad_params", "unsupported sticker url"));
    }
    if cfg.sticker_max == 0 {
        return Ok(json!({ "ok": false, "reason": "disabled" }));
    }
    let hint: String = job
        .payload
        .get("hint")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(24)
        .collect();
    let group = job
        .payload
        .get("group")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let from_user = job
        .payload
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let tmp_dir = data_dir(ctx).join("sticker-tmp");
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| ProtoError::new("io", format!("create sticker tmp dir: {e}")))?;
    let tmp_rel = format!(
        "sticker-tmp/{}-{}.bin",
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
        std::process::id()
    );
    let headers = json!({ "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36" });
    let downloaded = ctx
        .call_timeout(
            "http_download",
            json!({
                "url": url, "path": tmp_rel, "headers": headers, "max_bytes": 5 * 1024 * 1024
            }),
            45_000,
        )
        .await
        .map_err(|e| ProtoError::new("download_failed", format!("{}", e)))?;
    let tmp_path = data_dir(ctx).join(&tmp_rel);
    if downloaded.get("saved").and_then(Value::as_bool) != Some(true) {
        let _ = std::fs::remove_file(&tmp_path);
        let status = downloaded
            .get("status")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        return Ok(json!({ "ok": false, "status": status }));
    }
    let imported = ctx
        .call_timeout(
            "sticker_import",
            json!({
                "path": tmp_rel, "label": hint, "max": cfg.sticker_max, "source": "ambient",
                "group": group, "from_user": from_user,
            }),
            20_000,
        )
        .await;
    let _ = std::fs::remove_file(&tmp_path);
    let imported = imported.map_err(|e| ProtoError::new("import_failed", format!("{}", e)))?;
    let sticker = imported.get("sticker").cloned().unwrap_or(json!({}));
    let duplicate = imported
        .get("duplicate")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !duplicate {
        ctx.log(
            "info",
            &format!(
                "共享表情库已收藏 #{} {}",
                sticker.get("id").and_then(Value::as_u64).unwrap_or(0),
                sticker
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("表情")
            ),
        );
    }
    // 自动收藏后让视觉模型补一句标签（缓存按内容摘要，人工标签不动，额度用完会安静跳过）。
    let mut vision = Value::Null;
    let label_auto = sticker
        .get("label_auto")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if label_auto {
        if let Some(sid) = sticker_id(&sticker) {
            let model = member_vision_model(cfg);
            match ctx
                .service_call_with_timeout(
                    "oai",
                    "social_vision",
                    json!({
                        "sticker_id": sid, "model": model,
                    }),
                    25_000,
                )
                .await
            {
                Ok(value) => {
                    if let Some(warning) = value
                        .get("warning")
                        .and_then(Value::as_str)
                        .filter(|w| !w.is_empty())
                    {
                        ctx.log("info", &format!("表情视觉标签暂不可用：{warning}"));
                    }
                    vision = value;
                }
                Err(error) => ctx.log("info", &format!("表情视觉标签暂不可用：{}", error.message)),
            }
        }
    }
    Ok(json!({ "ok": true, "duplicate": duplicate, "sticker": sticker, "vision": vision }))
}

async fn run_member_avatar_job(
    ctx: &PluginContext,
    cfg: &Cfg,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, ProtoError> {
    let key = job
        .payload
        .get("key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let group = job
        .payload
        .get("group")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let platform = job
        .payload
        .get("platform")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let model = job
        .payload
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| member_vision_model(cfg));
    let users: Vec<String> = job
        .payload
        .get("users")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if key.is_empty() || group.is_empty() || users.is_empty() {
        return Ok(json!({ "ok": false, "reason": "bad_payload" }));
    }
    if !cfg.members_enabled {
        return Ok(json!({ "ok": true, "skipped": "disabled", "updated": 0 }));
    }
    let now = now_secs();
    let mut updated = 0usize;
    let mut resolved = Vec::new();
    for user in users.into_iter().take(2) {
        let mut entry = {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let data = load_data(ctx);
            data.chats
                .get(&key)
                .and_then(|c| c.members.get(&user))
                .cloned()
                .unwrap_or_default()
        };
        entry.user = user.clone();
        entry.checked_at = now;
        let mut name = String::new();
        let mut avatar = String::new();
        match ctx.member_get(&group, &user).await {
            Ok(m) => {
                let mem = m.get("member").unwrap_or(&m);
                name = mem
                    .get("nick")
                    .or_else(|| mem.get("card"))
                    .or_else(|| mem.get("name"))
                    .or_else(|| mem.pointer("/user/name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if let Some(av) = mem
                    .pointer("/user/avatar")
                    .or_else(|| mem.get("avatar"))
                    .and_then(Value::as_str)
                {
                    let av = av.trim();
                    if av.starts_with("http://") || av.starts_with("https://") {
                        avatar = av.to_string();
                    }
                }
            }
            Err(error) => ctx.log(
                "debug",
                &format!("读取群友 {user} 资料失败：{}", error.message),
            ),
        }
        if !name.is_empty() {
            entry.name = name;
        }
        if !avatar.is_empty() {
            let plat = if platform.is_empty() {
                "unknown"
            } else {
                platform.as_str()
            };
            let av_key = format!("member:{plat}:{user}");
            entry.avatar = avatar.clone();
            match ctx
                .service_call_with_timeout(
                    "oai",
                    "social_avatar",
                    json!({
                        "url": avatar, "key": av_key, "model": model,
                    }),
                    25_000,
                )
                .await
            {
                Ok(v) => {
                    if let Some(note) = v
                        .get("note")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if entry.note != note {
                            updated += 1;
                        }
                        entry.note = note.to_string();
                    }
                    if let Some(warning) = v
                        .get("warning")
                        .and_then(Value::as_str)
                        .filter(|w| !w.is_empty())
                    {
                        ctx.log("debug", &format!("群友头像描述暂不可用：{warning}"));
                    }
                }
                Err(error) => ctx.log("debug", &format!("群友头像描述暂不可用：{}", error.message)),
            }
        }
        resolved.push((user, entry));
    }
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut data = load_data(ctx);
        let chat = data.chats.entry(key.clone()).or_default();
        for (user, entry) in resolved {
            chat.members.insert(user, entry);
        }
        chat.members.retain(|_, m| now - m.seen_at <= 7 * 86400);
        save_data(ctx, &data);
    }
    if updated > 0 {
        ctx.log("info", &format!("群友头像描述更新 {updated} 位"));
    }
    Ok(json!({ "ok": true, "updated": updated }))
}

/// 把旧版本存在插件目录里的表情搬进宿主共享表情库（同一张图由共享库去重）。
async fn run_migrate_stickers_job(ctx: &PluginContext, cfg: &Cfg) -> Result<Value, ProtoError> {
    let data = load_data(ctx);
    if data.stickers.is_empty() || data.stickers_migrated {
        return Ok(json!({ "ok": true, "imported": 0 }));
    }
    let mut remaining = Vec::new();
    let mut imported = 0usize;
    for st in &data.stickers {
        let rel = format!("stickers/{}", st.file);
        let res = ctx
            .call_timeout(
                "sticker_import",
                json!({
                    "path": rel, "label": st.hint, "max": cfg.sticker_max, "source": "ambient",
                }),
                15_000,
            )
            .await;
        if res.is_ok() {
            let _ = std::fs::remove_file(data_dir(ctx).join(&rel));
            imported += 1;
        } else {
            remaining.push(st.clone());
        }
    }
    {
        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
        let mut fresh = load_data(ctx);
        fresh.stickers = remaining;
        fresh.stickers_migrated = fresh.stickers.is_empty();
        save_data(ctx, &fresh);
    }
    if imported > 0 {
        ctx.log("info", &format!("已把 {imported} 张本地表情迁入共享表情库"));
    }
    let mut vision = Value::Null;
    if imported > 0 && cfg.sticker_max > 0 {
        let model = member_vision_model(cfg);
        match ctx
            .service_call_with_timeout(
                "oai",
                "social_vision",
                json!({ "pending": 2, "model": model }),
                55_000,
            )
            .await
        {
            Ok(value) => vision = value,
            Err(error) => ctx.log(
                "info",
                &format!("迁移表情后视觉标签暂不可用：{}", error.message),
            ),
        }
    }
    Ok(json!({ "ok": true, "imported": imported, "vision": vision }))
}

struct Ambient;

#[async_trait::async_trait]
impl Plugin for Ambient {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("ambient manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        seed_files(ctx);
        let data = load_data(ctx);
        if !data.stickers.is_empty() && !data.stickers_migrated {
            if let Err(error) = submit_job(ctx, "migrate_stickers", json!({}), 120_000).await {
                ctx.log("warn", &format!("本地表情迁移任务未提交：{error}"));
            }
        }
        Ok(())
    }

    async fn on_config_changed(&self, _ctx: &PluginContext, _config: Value) {}

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = Cfg::from_value(&ctx.config());
        if !cfg.enabled {
            return EventResult::default();
        }
        if event.topic == "schedule.tick" {
            handle_tick(ctx, &cfg, &event).await;
            return EventResult::default();
        }
        if event.topic == "timer.fired" {
            if event.payload.get("phase").and_then(Value::as_str) == Some("ambient_burst") {
                let key = event
                    .payload
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let text = event
                    .payload
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let group_owned;
                let group = if let Some(g) = event.group_id.clone().filter(|g| !g.is_empty()) {
                    group_owned = g;
                    Some(group_owned.as_str())
                } else {
                    None
                };
                if !key.is_empty() {
                    gate_and_speak(ctx, &cfg, &event, &key, group, &text, false).await;
                }
            }
            return EventResult::default();
        }
        if event.topic == "notice.group_increase" {
            let group = event.group_id.clone().filter(|g| !g.is_empty());
            if let Some(group) = group {
                if cfg.groups.iter().any(|x| x == &group || x == "*") {
                    let mut uid = event.user_id.clone();
                    if uid.is_empty() {
                        uid = event
                            .payload
                            .pointer("/user/id")
                            .and_then(|v| {
                                v.as_str()
                                    .map(str::to_string)
                                    .or_else(|| v.as_i64().map(|n| n.to_string()))
                            })
                            .unwrap_or_default();
                    }
                    if !uid.is_empty() {
                        let key = format!("g:{group}");
                        let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
                        let mut data = load_data(ctx);
                        let chat = data.chats.entry(key).or_default();
                        chat.newcomers.push((uid, now_secs()));
                        if chat.newcomers.len() > 10 {
                            let drain = chat.newcomers.len() - 10;
                            chat.newcomers.drain(0..drain);
                        }
                        save_data(ctx, &data);
                    }
                }
            }
            return EventResult::default();
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        if !event.self_id.is_empty() && event.user_id == event.self_id {
            return EventResult::default();
        }
        if let Some(is_group) = event.group_id.as_ref().map(|g| !g.is_empty()) {
            if is_group {
                let g = event.group_id.as_deref().unwrap_or("");
                if !cfg.groups.iter().any(|x| x == g || x == "*") {
                    return EventResult::default();
                }
            } else {
                return EventResult::default();
            }
        } else {
            if !cfg.private {
                return EventResult::default();
            }
            if !cfg.private_users.is_empty()
                && !cfg.private_users.iter().any(|u| u == &event.user_id)
            {
                return EventResult::default();
            }
        }
        if let Some(cmd) = event.command.as_ref() {
            if cmd.name != "搭话" {
                return EventResult::default();
            }
        }
        let mut text = plain_text(&event);
        if event.command.as_ref().is_some_and(|c| c.name == "搭话") {
            if let Some(cmd) = event.command.as_ref() {
                if !cmd.args.trim().is_empty() {
                    text = cmd.args.trim().to_string();
                } else {
                    let cleaned = text.trim();
                    let without = cleaned
                        .strip_prefix(&cfg.summon_command)
                        .map(str::trim)
                        .unwrap_or(cleaned);
                    let without = without
                        .strip_prefix("搭话")
                        .map(str::trim)
                        .unwrap_or(without);
                    if !without.is_empty() {
                        text = without.to_string();
                    }
                }
            }
        }
        let text = text.trim().to_string();
        if text.is_empty() && event.command.is_none() {
            return EventResult::default();
        }
        let explicit = is_explicit(&cfg, &event, &text)
            || event.command.as_ref().is_some_and(|c| c.name == "搭话");
        let key = chat_key(&event).unwrap_or_else(|| "c:unknown".into());
        let now = now_secs();
        if cfg.sticker_max > 0 {
            if let Some(url) = extract_image_url(&event.segments) {
                let hint: String = text.chars().take(24).collect();
                let job_payload = json!({ "url": url, "hint": hint, "key": key, "group": event.group_id.clone().unwrap_or_default(), "user_id": event.user_id.clone() });
                if let Err(error) = submit_job(ctx, "sticker", job_payload, 120_000).await {
                    ctx.log("info", &format!("表情收藏任务未提交：{error}"));
                }
            }
        }
        let user_name = event.user_id.clone();
        let prev_last_ts;
        let mut member_due: Option<String> = None;
        {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            let chat = data.chats.entry(key.clone()).or_default();
            prev_last_ts = chat.recent.last().map(|e| e.ts).unwrap_or(0);
            if cfg.members_enabled
                && cfg.member_limit > 0
                && event.group_id.as_deref().is_some_and(|g| !g.is_empty())
                && !event.user_id.trim().is_empty()
            {
                let entry = chat.members.entry(event.user_id.clone()).or_default();
                entry.user = event.user_id.clone();
                entry.seen_at = now;
                if member_stale(&cfg, Some(&entry), now) {
                    entry.checked_at = now;
                    member_due = Some(event.user_id.clone());
                }
                chat.members.retain(|_, m| now - m.seen_at <= 7 * 86400);
                if chat.members.len() > 24 {
                    let mut order: Vec<(String, i64)> = chat
                        .members
                        .iter()
                        .map(|(k, m)| (k.clone(), m.seen_at))
                        .collect();
                    order.sort_by_key(|(_, seen)| *seen);
                    for (user, _) in order.into_iter().take(chat.members.len() - 24) {
                        chat.members.remove(&user);
                    }
                }
            }
            if !text.is_empty() {
                let image = extract_image_url(&event.segments).unwrap_or_default();
                chat.recent.push(Entry {
                    role: "user".into(),
                    user: user_name.clone(),
                    text: text.clone(),
                    ts: now,
                    message_id: event.message_id.clone(),
                    image: image.clone(),
                });
                let cap = cfg.context_turns * 2;
                if chat.recent.len() > cap {
                    let drain = chat.recent.len() - cap;
                    chat.recent.drain(0..drain);
                }
                if event.command.is_none() && !explicit {
                    let sample: String = text.chars().take(80).collect();
                    if !sample.trim().is_empty() && !chat.samples.iter().any(|s| s == &sample) {
                        chat.samples.push(sample);
                        if chat.samples.len() > 40 {
                            let drain = chat.samples.len() - 40;
                            chat.samples.drain(0..drain);
                        }
                    }
                }
                chat.fresh = chat.fresh.saturating_add(1);
                if chat.fresh % 20 == 0 && text.chars().count() >= 6 {
                    let seen: String = format!(
                        "{}：{}",
                        user_name,
                        text.chars().take(50).collect::<String>()
                    );
                    chat.observations.push(seen);
                    let lim = cfg.observations_limit.max(1);
                    if chat.observations.len() > lim {
                        let drain = chat.observations.len() - lim;
                        chat.observations.drain(0..drain);
                    }
                }
                if event.command.is_none() && !explicit {
                    chat.learn_fresh = chat.learn_fresh.saturating_add(1);
                }
            }
            save_data(ctx, &data);
        }
        maybe_schedule_tick(ctx, &cfg, &event, &key).await;
        if let Some(uid) = member_due {
            let group_id = event.group_id.clone().unwrap_or_default();
            let platform = if event.platform.is_empty() {
                "unknown"
            } else {
                event.platform.as_str()
            };
            let users = vec![uid.clone()];
            if let Err(error) = submit_member_job(ctx, &cfg, &key, &group_id, platform, users).await
            {
                ctx.log("info", &format!("群友头像任务未提交：{error}"));
                let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
                let mut data = load_data(ctx);
                if let Some(chat) = data.chats.get_mut(&key) {
                    if let Some(m) = chat.members.get_mut(&uid) {
                        m.checked_at = 0;
                    }
                    save_data(ctx, &data);
                }
            }
        }
        maybe_trigger_reflect(ctx, &cfg, &key).await;
        let idle_enough = if prev_last_ts == 0 {
            cfg.learning_idle_seconds <= 1
        } else {
            now - prev_last_ts >= cfg.learning_idle_seconds as i64
        };
        maybe_trigger_learn(ctx, &cfg, &key, idle_enough).await;
        let group = event.group_id.as_deref().filter(|g| !g.is_empty());
        if cfg.burst_ahead && !explicit {
            let burst = {
                let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
                let data = load_data(ctx);
                let chat = data.chats.get(&key).cloned().unwrap_or_default();
                chat.recent
                    .iter()
                    .filter(|e| e.role == "user" && now - e.ts <= cfg.burst_window_seconds as i64)
                    .count()
            };
            if burst >= 3 {
                let id = format!("ambient_burst_{}", hash_str(&key));
                let delay_ms = cfg.burst_delay_seconds.clamp(1, 60) * 1000;
                let payload = json!({"phase": "ambient_burst", "key": key, "text": text});
                if let Err(error) = ctx.schedule_once(&id, delay_ms, payload).await {
                    ctx.log("warn", &format!("ambient burst schedule failed: {error}"));
                    gate_and_speak(ctx, &cfg, &event, &key, group, &text, explicit).await;
                }
                return EventResult::default();
            }
        }
        gate_and_speak(ctx, &cfg, &event, &key, group, &text, explicit).await;
        EventResult::default()
    }

    async fn on_job(
        &self,
        ctx: &PluginContext,
        job: acumen_sdk::JobEnvelope,
    ) -> Result<Value, ProtoError> {
        let cfg = Cfg::from_value(&ctx.config());
        match job.kind.as_str() {
            "reflect" => run_reflect_job(ctx, &cfg, &job).await,
            "learn" => run_learn_job(ctx, &cfg, &job).await,
            "scan" => run_scan_job(ctx, &cfg, &job).await,
            "sticker" => run_sticker_job(ctx, &cfg, &job).await,
            "migrate_stickers" => run_migrate_stickers_job(ctx, &cfg).await,
            "member_avatar" => run_member_avatar_job(ctx, &cfg, &job).await,
            other => Err(ProtoError::new(
                "unsupported",
                format!("unknown ambient job kind {other}"),
            )),
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "ambient_console" {
            return Ok(json!({}));
        }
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
            let mut members: Vec<&MemberNote> = chat.members.values()
                .filter(|m| !m.note.trim().is_empty() || !m.name.trim().is_empty() || !m.avatar.is_empty())
                .collect();
            members.sort_by(|a, b| b.seen_at.cmp(&a.seen_at));
            let members: Vec<Value> = members.into_iter().take(12).map(|m| json!({
                "user": m.user, "name": m.name, "note": m.note, "avatar": m.avatar,
                "checked_at": m.checked_at, "seen_at": m.seen_at,
            })).collect();
            json!({
                "key": key, "last_spoke": chat.last_spoke, "last_gate": chat.last_gate,
                "spoken_count": chat.spoken.len(), "notes": chat.notes,
                "threads": chat.threads, "lore": chat.lore, "claims": chat.claims,
                "learn_profile": chat.learn_profile, "actions_count": chat.actions_count,
                "action_log": chat.action_log, "recent": recent, "members": members,
                "group_name": chat.group_name, "bot_name": chat.bot_name, "bot_title": chat.bot_title,
                "bot_avatar": chat.bot_avatar, "avatar_note": chat.avatar_note,
            })
        }).collect();
        chats.sort_by(|a, b| {
            let at = a
                .pointer("/recent/0/ts")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let bt = b
                .pointer("/recent/0/ts")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            bt.cmp(&at)
        });
        chats.truncate(24);
        let stickers = shared_stickers(ctx).await;
        let cfg = Cfg::from_value(&ctx.config());
        Ok(json!({
            "files": files, "world": world, "chats": chats, "stickers": stickers,
            "members_enabled": cfg.members_enabled, "member_limit": cfg.member_limit,
            "enabled": cfg.enabled, "groups": cfg.groups, "talk": cfg.talk,
            "reply_model": cfg.reply_model, "gate_model": cfg.gate_model,
            "scan_enabled": cfg.scan_enabled, "reflect_enabled": cfg.reflect_enabled,
            "learning_enabled": cfg.learning_enabled,
            "management_groups": cfg.management_groups, "management_actions": cfg.management_actions,
            "data_dir": ctx.data_dir().to_string_lossy(),
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "ambient_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        match action {
            "refresh" => self.on_panel_view(ctx, panel, json!({})).await,
            "save_file" => {
                let Some((file, _)) = ambient_file(name) else {
                    return Err(ProtoError::new("bad_params", "未知人格文件"));
                };
                let content = params.get("content").and_then(Value::as_str).unwrap_or("");
                if content.trim().is_empty() {
                    return Err(ProtoError::new(
                        "bad_params",
                        "内容不能为空；要恢复模板请用恢复模板",
                    ));
                }
                if content.chars().count() > 30_000 {
                    return Err(ProtoError::new("bad_params", "内容过长（最多 30000 字）"));
                }
                write_persona_file(ctx, file, content).map_err(|e| ProtoError::new("io", e))?;
                let chars = content.chars().count();
                ctx.log(
                    "info",
                    &format!("ambient panel saved {file} ({chars} chars)"),
                );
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
                let id = params
                    .get("id")
                    .and_then(|v| {
                        v.as_u64()
                            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
                    })
                    .ok_or_else(|| ProtoError::new("bad_params", "表情编号无效"))?;
                let value = ctx
                    .call_timeout("sticker_delete", json!({ "id": id }), 8_000)
                    .await
                    .map_err(|e| ProtoError::new("delete_failed", format!("{}", e)))?;
                if value.get("deleted").and_then(Value::as_bool) != Some(true) {
                    return Err(ProtoError::new("not_found", "表情不存在"));
                }
                ctx.log("info", &format!("ambient panel deleted sticker #{id}"));
                Ok(json!({"ok": true, "id": id}))
            }
            "sticker_autotag" => {
                let cfg = Cfg::from_value(&ctx.config());
                let pending = params
                    .get("pending")
                    .and_then(Value::as_u64)
                    .unwrap_or(2)
                    .clamp(1, 4);
                let model = member_vision_model(&cfg);
                let value = ctx
                    .service_call_with_timeout(
                        "oai",
                        "social_vision",
                        json!({
                            "pending": pending, "model": model,
                        }),
                        55_000,
                    )
                    .await
                    .map_err(|e| ProtoError::new("vision_failed", format!("{}", e)))?;
                ctx.log(
                    "info",
                    &format!(
                        "ambient panel sticker_autotag tagged={} pending={}",
                        value.get("tagged").and_then(Value::as_u64).unwrap_or(0),
                        value.get("pending").and_then(Value::as_u64).unwrap_or(0)
                    ),
                );
                Ok(json!({
                    "ok": true,
                    "tagged": value.get("tagged").cloned().unwrap_or(json!(0)),
                    "pending": value.get("pending").cloned().unwrap_or(json!(0)),
                    "result": value,
                }))
            }
            other => Err(ProtoError::new(
                "unknown_action",
                format!("unknown action {other}"),
            )),
        }
    }

    async fn on_service(
        &self,
        _ctx: &PluginContext,
        service: &str,
        method: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Err(ProtoError::new(
            "unsupported",
            format!("ambient service {service}.{method} not supported"),
        ))
    }
}

fn main() {
    acumen_sdk::run(Ambient);
}
