use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventEnvelope, EventResult, Plugin, PluginContext};
mod life;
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

static STATE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn state_lock() -> &'static Mutex<()> {
    STATE_LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Entry {
    role: String,
    user: String,
    text: String,
    ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct ChatState {
    recent: Vec<Entry>,
    last_spoke: i64,
    last_gate: i64,
    spoken: Vec<i64>,
    notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Data {
    chats: HashMap<String, ChatState>,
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
        }
    }
}

impl Cfg {
    fn from_value(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) { cfg.enabled = b; }
        if let Some(a) = v.get("groups").and_then(Value::as_array) {
            cfg.groups = a.iter().filter_map(Value::as_str).map(str::to_string).collect();
        }
        if let Some(b) = v.get("private").and_then(Value::as_bool) { cfg.private = b; }
        if let Some(a) = v.get("private_users").and_then(Value::as_array) {
            cfg.private_users = a.iter().filter_map(Value::as_str).map(str::to_string).collect();
        }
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
        if let Some(a) = v.get("aliases").and_then(Value::as_array) {
            cfg.aliases = a.iter().filter_map(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string).collect();
        }
        if let Some(s) = v.get("preferred_name").and_then(Value::as_str) { cfg.preferred_name = s.to_string(); }
        if let Some(s) = v.get("summon_command").and_then(Value::as_str) { cfg.summon_command = s.to_string(); }
        if let Some(b) = v.get("memory_enabled").and_then(Value::as_bool) { cfg.memory_enabled = b; }
        if let Some(s) = v.get("gate_persona").and_then(Value::as_str) { cfg.gate_persona = s.to_string(); }
        if let Some(b) = v.get("life_enabled").and_then(Value::as_bool) { cfg.life_enabled = b; }
        if let Some(b) = v.get("mood_enabled").and_then(Value::as_bool) { cfg.mood_enabled = b; }
        if let Some(w) = v.get("world") { cfg.world = w.clone(); }
        if let Some(p) = v.get("peak") { cfg.peak = p.clone(); }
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

fn format_window(recent: &[Entry], turns: usize) -> String {
    let start = recent.len().saturating_sub(turns * 2);
    recent[start..].iter().map(|e| {
        if e.role == "assistant" {
            format!("你：{}", e.text)
        } else if e.user.is_empty() {
            format!("群友：{}", e.text)
        } else {
            format!("{}：{}", e.user, e.text)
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

async fn call_oai(ctx: &PluginContext, params: Value) -> Result<String, String> {
    let result = ctx.service_call_with_timeout("oai", "complete", params, 120_000).await
        .map_err(|e| e.to_string())?;
    result.get("text").and_then(Value::as_str).map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "oai 服务没有返回文本".to_string())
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

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" { return EventResult::default(); }
        let cfg = Cfg::from_value(&ctx.config());
        if !cfg.enabled { return EventResult::default(); }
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
        let now = chrono::Utc::now().timestamp();
        let user_name = event.user_id.clone();
        if !text.is_empty() {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let mut data = load_data(ctx);
            let chat = data.chats.entry(key.clone()).or_default();
            chat.recent.push(Entry { role: "user".into(), user: user_name.clone(), text: text.clone(), ts: now });
            let cap = cfg.context_turns * 2;
            if chat.recent.len() > cap {
                let drain = chat.recent.len() - cap;
                chat.recent.drain(0..drain);
            }
            save_data(ctx, &data);
        }
        // cooldown & hourly rate limit (explicit call skips)
        let (recent_snapshot, notes_snapshot, last_spoke, last_gate, spoken) = {
            let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
            let data = load_data(ctx);
            let chat = data.chats.get(&key).cloned().unwrap_or_default();
            (chat.recent.clone(), chat.notes.clone(), chat.last_spoke, chat.last_gate, chat.spoken.clone())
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
            if last_gate > 0 && now - last_gate < gate_gap as i64 {
                return EventResult::default();
            }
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
        let window = format_window(&recent_snapshot, cfg.context_turns);
        let base_gate_model = if cfg.gate_model.trim().is_empty() { cfg.reply_model.clone() } else { cfg.gate_model.clone() };
        let gate_model = life::swap_gate_model(&base_gate_model, &cfg.peak, peak_stance);
        let reply_model = life::swap_reply_model(&cfg.reply_model, &cfg.peak, peak_stance);
        if !explicit {
            if gate_model.trim().is_empty() {
                return EventResult::default();
            }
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
            match call_oai(ctx, params).await {
                Ok(answer) => {
                    let score = first_score(&answer).unwrap_or(0);
                    let threshold = cfg.threshold();
                    ctx.log("info", &format!("搭话判定分数 {score}，门槛 {threshold}"));
                    if score < threshold { return EventResult::default(); }
                }
                Err(error) => {
                    ctx.log("warn", &format!("搭话判定请求失败：{error}"));
                    return EventResult::default();
                }
            }
        }
        let persona = read_text(ctx, "persona.md", PERSONA);
        let self_facts = read_text(ctx, "self.md", SELF_TEMPLATE);
        let rules = read_text(ctx, "rules.md", RULES_TEMPLATE);
        let voice = read_text(ctx, "voice.md", VOICE_TEMPLATE);
        let mut system = format!("{persona}\n\n## 本体档案\n{self_facts}\n\n## 群规\n{rules}\n\n## 语感\n{voice}");
        if cfg.memory_enabled && !notes_snapshot.is_empty() {
            system.push_str("\n\n## 记住的事\n");
            system.push_str(&notes_snapshot.iter().rev().take(20).cloned().collect::<Vec<_>>().join("\n"));
        }
        if cfg.life_enabled && cfg.world.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
            let mut world_state = load_world(ctx);
            life::world_tick(&mut world_state, &cfg.world, now_dt);
            system.push_str("\n\n");
            system.push_str(&life::world_prompt(&cfg.world, &world_state, now_dt));
            save_world(ctx, &world_state);
        }
        let instruction = if event.command.as_ref().is_some_and(|c| c.name == "搭话") || !explicit {
            if !text.is_empty() { format!("\n\n[系统] 群友刚才说的是：{text}\n请以你的身份自然地在群里接一句，只输出要发送的群消息正文。") }
            else { "\n\n[系统] 请以你的身份自然地在群里接一句，只输出要发送的群消息正文。".into() }
        } else {
            format!("\n\n[系统] 有人叫了你（{text}）。请以你的身份自然地在群里回一句，只输出要发送的群消息正文。")
        };
        system.push_str(&instruction);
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
        let reply_text = match call_oai(ctx, params).await {
            Ok(text) => text,
            Err(error) => { ctx.log("warn", &format!("搭话发言失败：{error}")); return EventResult::default(); }
        };
        let reply_text = reply_text.trim().trim_matches('"').trim().to_string();
        if reply_text.is_empty() { return EventResult::default(); }
        let reply_text: String = reply_text.chars().take(1500).collect();
        match ctx.call_timeout("send_message", json!({ "text": reply_text }), 25_000).await {
            Ok(_) => {
                let _g = state_lock().lock().unwrap_or_else(|e| e.into_inner());
                let mut data = load_data(ctx);
                let chat = data.chats.entry(key).or_default();
                chat.recent.push(Entry { role: "assistant".into(), user: String::new(), text: reply_text.clone(), ts: now });
                let cap = cfg.context_turns * 2;
                if chat.recent.len() > cap {
                    let drain = chat.recent.len() - cap;
                    chat.recent.drain(0..drain);
                }
                chat.last_spoke = now;
                chat.spoken.retain(|t| *t >= now - 3600);
                chat.spoken.push(now);
                let _ = chat.notes.len();
                save_data(ctx, &data);
                if cfg.life_enabled || cfg.mood_enabled {
                    let mut world_state = load_world(ctx);
                    life::world_tick(&mut world_state, &cfg.world, now_dt);
                    world_state.spoke_today = world_state.spoke_today.saturating_add(1);
                    life::touch_mood(&mut world_state, if explicit { 2.5 } else { 4.0 });
                    save_world(ctx, &world_state);
                }
                ctx.log("info", &format!("已搭话（{}，{} 字）", if explicit { "点名" } else { "判定通过" }, reply_text.chars().count()));
            }
            Err(error) => ctx.log("warn", &format!("搭话发送失败：{error}")),
        }
        EventResult::default()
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
        let mut chats: Vec<Value> = data.chats.into_iter().map(|(key, chat)| {
            let recent: Vec<Value> = chat.recent.iter().rev().take(30).map(|e| json!({
                "role": e.role, "user": e.user, "text": e.text, "ts": e.ts,
            })).collect();
            json!({
                "key": key, "last_spoke": chat.last_spoke, "last_gate": chat.last_gate,
                "spoken_count": chat.spoken.len(), "notes": chat.notes, "recent": recent,
            })
        }).collect();
        chats.sort_by(|a, b| {
            let at = a.pointer("/recent/0/ts").and_then(Value::as_i64).unwrap_or(0);
            let bt = b.pointer("/recent/0/ts").and_then(Value::as_i64).unwrap_or(0);
            bt.cmp(&at)
        });
        chats.truncate(24);
        let cfg = Cfg::from_value(&ctx.config());
        Ok(json!({
            "files": files, "world": world, "chats": chats,
            "enabled": cfg.enabled, "groups": cfg.groups, "talk": cfg.talk,
            "reply_model": cfg.reply_model, "gate_model": cfg.gate_model,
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
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }

    async fn on_service(&self, _ctx: &PluginContext, service: &str, method: &str, _params: Value) -> Result<Value, ProtoError> {
        Err(ProtoError::new("unsupported", format!("ambient service {service}.{method} not supported")))
    }
}

fn main() { acumen_sdk::run(Ambient); }
