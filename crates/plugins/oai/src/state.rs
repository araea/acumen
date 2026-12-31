use acumen_sdk::PluginContext;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub const DEFAULT_MODEL: &str = "deepseek/deepseek-flash";
/// Harness 图像能力的唯一模型契约。其它图像供应商与模型不再进入运行时。
pub const QWEN_IMAGE_35_MODEL: &str = "qwen/qwen-image-3.5";
/// 当前产品只适配这两个模型供应商。通用 OpenAI 兼容请求仍由同一核心承载。
pub const SUPPORTED_PROVIDERS: [&str; 2] = ["deepseek", "qwen"];
pub const BUILTIN_ROOM: &str = "管家大人";
pub const BUILTIN_PERSONA: &str = "你是管家大人：一位干练的老管家，务实、可靠、有分寸，不卖萌也不谄媚。\
办正事时先给结论再给依据，条理清楚、不说废话；该提醒的风险直说，不绕弯。\
闲聊时随和自然，一两句就好，偶尔带点不动声色的幽默。对号主忠心但不盲从，对客人客气但守得住分寸。";
const CURRENT_DEFAULTS_VERSION: u32 = 7;

static STORE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn store_lock() -> &'static Mutex<()> {
    STORE_LOCK.get_or_init(|| Mutex::new(()))
}

pub fn is_supported_provider(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    SUPPORTED_PROVIDERS.contains(&lower.as_str())
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub images: Vec<String>,
    pub files: Vec<String>,
    pub timestamp: i64,
    pub work: String,
    pub from: String,
    pub note: String,
}

impl ChatMessage {
    pub fn new(role: &str, content: &str, from: &str) -> Self {
        Self {
            role: role.to_string(),
            content: content.to_string(),
            images: Vec::new(),
            files: Vec::new(),
            timestamp: chrono::Utc::now().timestamp(),
            work: String::new(),
            from: from.to_string(),
            note: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Agent {
    pub name: String,
    pub description: String,
    pub section: String,
    pub tools: String,
    pub model: String,
    pub thinking: String,
    #[serde(skip_serializing)]
    pub engine: String,
    pub system_prompt: String,
    pub public_history: Vec<ChatMessage>,
    pub private_histories: HashMap<String, Vec<ChatMessage>>,
    pub generation_id: u64,
    pub created_at: i64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Agent {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            section: String::new(),
            tools: "off".into(),
            model: String::new(),
            thinking: String::new(),
            engine: String::new(),
            system_prompt: String::new(),
            public_history: Vec::new(),
            private_histories: HashMap::new(),
            generation_id: 0,
            created_at: chrono::Utc::now().timestamp(),
            extra: Map::new(),
        }
    }
}

impl Agent {
    pub fn new(name: &str, model: &str, prompt: &str, desc: &str) -> Self {
        Self {
            name: name.to_string(),
            description: desc.to_string(),
            model: model.to_string(),
            system_prompt: prompt.to_string(),
            ..Default::default()
        }
    }
    pub fn history(&self, private: bool, uid: &str) -> &[ChatMessage] {
        if private {
            self.private_histories
                .get(uid)
                .map(Vec::as_slice)
                .unwrap_or(&[])
        } else {
            &self.public_history
        }
    }
    pub fn history_mut(&mut self, private: bool, uid: &str) -> &mut Vec<ChatMessage> {
        if private {
            self.private_histories.entry(uid.to_string()).or_default()
        } else {
            &mut self.public_history
        }
    }
    pub fn clear_history(&mut self, private: bool, uid: &str) {
        if private {
            if let Some(h) = self.private_histories.get_mut(uid) {
                h.clear();
            }
        } else {
            self.public_history.clear();
        }
    }
    pub fn effective_thinking(&self, default_model: &str, default_flash: &str) -> Option<String> {
        let (_, suffix) = super::parser::split_thinking(&self.model);
        if suffix.is_some() {
            return suffix;
        }
        if let Some(level) = normalize_thinking(&self.thinking) {
            return Some(level);
        }
        let model = if self.model.trim().is_empty() {
            default_model
        } else {
            &self.model
        };
        let id = model
            .split(':')
            .next()
            .unwrap_or(model)
            .rsplit('/')
            .next()
            .unwrap_or(model);
        if id.eq_ignore_ascii_case("deepseek-flash") {
            return Some(normalize_thinking(default_flash).unwrap_or_else(|| "max".into()));
        }
        None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LocalProvider {
    pub api_base: String,
    pub api_key: String,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StoredConfig {
    pub api_base: String,
    pub api_key: String,
    pub models: Vec<String>,
    pub provider_models: BTreeMap<String, Vec<String>>,
    pub agents: Vec<Agent>,
    pub default_model: String,
    pub defaults_version: u32,
    pub seeded_presets: Vec<String>,
    pub local_providers: BTreeMap<String, LocalProvider>,
    /// 面板移除的配置文件供应商（config.toml 仍保留原表，但运行时与面板都不再使用）。
    #[serde(default)]
    pub hidden_providers: Vec<String>,
    pub use_model: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default)]
pub struct Provider {
    pub api_base: String,
    pub api_key: String,
    pub models: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DeepSeekCfg {
    pub enabled: bool,
    pub asr: bool,
    pub tts: String,
    pub voice_id: String,
    pub tts_stream: bool,
    pub official_base: String,
}

impl Default for DeepSeekCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            asr: true,
            tts: "keyword".into(),
            voice_id: "stella".into(),
            tts_stream: false,
            official_base: "https://api.deepseek.com".into(),
        }
    }
}

/// 拉取模型列表的过滤规则：只作用于模型列表的拉取展示与保存，不限制房间显式指定模型。
/// keep/drop 内每条规则不区分大小写：含 '*' 按通配符匹配整名，否则按子串匹配。
#[derive(Debug, Clone, Default)]
pub struct ModelFilter {
    pub keep: Vec<String>,
    pub drop: Vec<String>,
}

fn filter_str_list(v: Option<&Value>) -> Vec<String> {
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

fn wildcard_match(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut i, mut j, mut star, mut mark) = (0usize, 0usize, usize::MAX, 0usize);
    while j < t.len() {
        if i < p.len() && p[i] == t[j] {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = i;
            mark = j;
            i += 1;
        } else if star != usize::MAX {
            i = star + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

fn rule_matches(rule: &str, lower_full: &str, lower_bare: &str) -> bool {
    let p = rule.trim().to_ascii_lowercase();
    if p.is_empty() {
        return false;
    }
    if p.contains('*') {
        wildcard_match(&p, lower_full) || wildcard_match(&p, lower_bare)
    } else {
        lower_full.contains(&p) || lower_bare.contains(&p)
    }
}

impl ModelFilter {
    pub fn from_value(v: Option<&Value>) -> Self {
        let Some(obj) = v.and_then(Value::as_object) else {
            return Self::default();
        };
        Self {
            keep: filter_str_list(obj.get("keep")),
            drop: filter_str_list(obj.get("drop")),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.keep.iter().all(|s| s.trim().is_empty())
            && self.drop.iter().all(|s| s.trim().is_empty())
    }

    pub fn accepts(&self, model: &str) -> bool {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            return false;
        }
        let full = trimmed.to_ascii_lowercase();
        let bare = trimmed
            .rsplit('/')
            .next()
            .unwrap_or(trimmed)
            .to_ascii_lowercase();
        if self.drop.iter().any(|r| rule_matches(r, &full, &bare)) {
            return false;
        }
        let keeps: Vec<&String> = self.keep.iter().filter(|s| !s.trim().is_empty()).collect();
        if keeps.is_empty() {
            return true;
        }
        keeps.iter().any(|r| rule_matches(r, &full, &bare))
    }

    pub fn filter(&self, models: Vec<String>) -> Vec<String> {
        if self.is_empty() {
            return models;
        }
        models.into_iter().filter(|m| self.accepts(m)).collect()
    }
}

#[derive(Debug, Clone)]
pub struct OaiCfg {
    pub enabled: bool,
    pub agent_default_model: String,
    pub agent_default_thinking: String,
    pub agent_owner_only: bool,
    pub request_timeout_seconds: u64,
    pub request_stall_seconds: u64,
    pub plain_text_max_chars: usize,
    pub image_enabled: bool,
    pub image_scale: f64,
    pub show_trace_footer: bool,
    pub providers: HashMap<String, Provider>,
    pub admins: Vec<String>,
    pub search_enabled: bool,
    pub model_filter: ModelFilter,
    pub chat_max_messages: u32,
    pub chat_max_images: u32,
    pub image_models: Vec<String>,
    pub image_default_model: String,
    pub deepseek: DeepSeekCfg,
    pub terminal_enabled: bool,
    pub terminal_timeout_seconds: u64,
    pub host_shell_enabled: bool,
    pub host_shell_timeout_seconds: u64,
    pub attachment_inbox: bool,
    pub vision_enabled: bool,
    pub vision_daily_limit: u32,
    pub vision_ttl_hours: u32,
    pub vision_model: String,
}

impl Default for OaiCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            agent_default_model: DEFAULT_MODEL.into(),
            agent_default_thinking: "max".into(),
            agent_owner_only: false,
            request_timeout_seconds: 180,
            request_stall_seconds: 240,
            plain_text_max_chars: 120,
            image_enabled: true,
            image_scale: 2.0,
            show_trace_footer: true,
            providers: HashMap::new(),
            admins: Vec::new(),
            search_enabled: true,
            model_filter: ModelFilter::default(),
            chat_max_messages: 100,
            chat_max_images: 4,
            image_models: vec!["qwen-image-3.5".into()],
            image_default_model: QWEN_IMAGE_35_MODEL.into(),
            deepseek: DeepSeekCfg::default(),
            terminal_enabled: true,
            terminal_timeout_seconds: 10,
            host_shell_enabled: true,
            // 0 = 不设默认超时（pi 风格）：命令运行到结束、被取消或 24 小时任务截止。
            host_shell_timeout_seconds: 0,
            attachment_inbox: true,
            vision_enabled: true,
            vision_daily_limit: 40,
            vision_ttl_hours: 168,
            vision_model: String::new(),
        }
    }
}

impl OaiCfg {
    #[allow(dead_code)]
    pub fn from_value(v: &Value) -> Self {
        let mut cfg = Self::default();
        if let Some(b) = v.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = b;
        }
        if let Some(s) = v.get("agent_default_model").and_then(Value::as_str)
            && !s.trim().is_empty()
        {
            cfg.agent_default_model = s.to_string();
        }
        if let Some(s) = v.get("agent_default_thinking").and_then(Value::as_str) {
            cfg.agent_default_thinking = s.to_string();
        }
        if let Some(b) = v.get("agent_owner_only").and_then(Value::as_bool) {
            cfg.agent_owner_only = b;
        }
        if let Some(n) = v.get("request_timeout_seconds").and_then(Value::as_u64) {
            cfg.request_timeout_seconds = n.clamp(30, 600);
        }
        if let Some(n) = v.get("request_stall_seconds").and_then(Value::as_u64) {
            cfg.request_stall_seconds = n.min(600);
        }
        if let Some(n) = v.get("plain_text_max_chars").and_then(Value::as_u64) {
            cfg.plain_text_max_chars = n as usize;
        }
        if let Some(b) = v.get("image_enabled").and_then(Value::as_bool) {
            cfg.image_enabled = b;
        }
        if let Some(n) = v.get("image_scale").and_then(Value::as_f64)
            && (1.0..=4.0).contains(&n)
        {
            cfg.image_scale = n;
        }
        if let Some(b) = v.get("show_trace_footer").and_then(Value::as_bool) {
            cfg.show_trace_footer = b;
        }
        if let Some(arr) = v.get("admins").and_then(Value::as_array) {
            cfg.admins = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        if let Some(table) = v.get("providers").and_then(Value::as_object) {
            for (name, entry) in table {
                if !is_supported_provider(name) {
                    continue;
                }
                cfg.providers.insert(
                    name.to_ascii_lowercase(),
                    Provider {
                        api_base: entry
                            .get("api_base")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        api_key: entry
                            .get("api_key")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        models: entry
                            .get("models")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    },
                );
            }
        }
        if let (Some(provider), _) = super::parser::split_provider(&cfg.agent_default_model)
            && !is_supported_provider(&provider)
        {
            cfg.agent_default_model = DEFAULT_MODEL.into();
        }
        if let Some(search) = v.get("search").and_then(Value::as_object)
            && let Some(b) = search.get("enabled").and_then(Value::as_bool)
        {
            cfg.search_enabled = b;
        }
        cfg.model_filter = ModelFilter::from_value(v.get("model_filter"));
        if let Some(chat) = v.get("chat").and_then(Value::as_object) {
            if let Some(n) = chat.get("max_messages").and_then(Value::as_u64) {
                cfg.chat_max_messages = n.min(1000) as u32;
            }
            if let Some(n) = chat.get("max_images").and_then(Value::as_u64) {
                cfg.chat_max_images = n.min(4) as u32;
            }
        }
        // 图像能力固定收敛到 Qwen Image 3.5。保留旧字段读取兼容性，但不再让
        // 线上遗留的其它图像模型重新进入 Harness；其它媒体生成（Midjourney、
        // 音乐、视频）通道及其配置键已全部移除。
        cfg.image_models = vec!["qwen-image-3.5".into()];
        cfg.image_default_model = QWEN_IMAGE_35_MODEL.into();
        if let Some(b) = v.get("terminal_enabled").and_then(Value::as_bool) {
            cfg.terminal_enabled = b;
        }
        if let Some(n) = v.get("terminal_timeout_seconds").and_then(Value::as_u64) {
            cfg.terminal_timeout_seconds = n.clamp(3, 60);
        }
        if let Some(b) = v.get("host_shell_enabled").and_then(Value::as_bool) {
            cfg.host_shell_enabled = b;
        }
        if let Some(n) = v.get("host_shell_timeout_seconds").and_then(Value::as_u64) {
            cfg.host_shell_timeout_seconds = n.min(86_400);
        }
        if let Some(b) = v.get("attachment_inbox").and_then(Value::as_bool) {
            cfg.attachment_inbox = b;
        }
        if let Some(b) = v.get("vision_enabled").and_then(Value::as_bool) {
            cfg.vision_enabled = b;
        }
        if let Some(n) = v.get("vision_daily_limit").and_then(Value::as_u64) {
            cfg.vision_daily_limit = n.min(500) as u32;
        }
        if let Some(n) = v.get("vision_ttl_hours").and_then(Value::as_u64) {
            cfg.vision_ttl_hours = n.clamp(1, 720) as u32;
        }
        if let Some(s) = v.get("vision_model").and_then(Value::as_str) {
            cfg.vision_model = s.trim().to_string();
        }
        if let (Some(provider), _) = super::parser::split_provider(&cfg.vision_model)
            && !is_supported_provider(&provider)
        {
            cfg.vision_model.clear();
        }
        if let Some(deep) = v.get("deepseek").and_then(Value::as_object) {
            if let Some(b) = deep.get("enabled").and_then(Value::as_bool) {
                cfg.deepseek.enabled = b;
            }
            if let Some(b) = deep.get("asr").and_then(Value::as_bool) {
                cfg.deepseek.asr = b;
            }
            if let Some(s) = deep.get("tts").and_then(Value::as_str) {
                cfg.deepseek.tts = s.to_string();
            }
            if let Some(s) = deep
                .get("voice_id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                cfg.deepseek.voice_id = s.trim().to_string();
            }
            if let Some(b) = deep.get("tts_stream").and_then(Value::as_bool) {
                cfg.deepseek.tts_stream = b;
            }
            if let Some(s) = deep
                .get("official_base")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                cfg.deepseek.official_base = s.trim().trim_end_matches('/').to_string();
            }
        }
        cfg
    }
    /// 管理员判定：admins 留空表示不限制（默认开箱即用）；填写后只允许名单内账号。
    /// 同时兼容 QQ 客户端手打消息的 `qq-client:<self_id>` 归一身份。
    pub fn is_admin(&self, user_id: &str) -> bool {
        self.is_admin_identity(user_id, "", false)
    }
    pub fn is_admin_identity(&self, user_id: &str, self_id: &str, manual_self: bool) -> bool {
        if self.admins.is_empty() {
            return true;
        }
        let raw = user_id.trim();
        let mut ids: Vec<String> = Vec::new();
        if !raw.is_empty() {
            ids.push(raw.to_string());
            if let Some(stripped) = raw.strip_prefix("qq-client:")
                && !stripped.is_empty()
            {
                ids.push(stripped.to_string());
            }
        }
        if manual_self && !self_id.is_empty() {
            ids.push(self_id.to_string());
            ids.push(format!("qq-client:{self_id}"));
        }
        self.admins
            .iter()
            .map(|a| a.trim())
            .filter(|a| !a.is_empty())
            .any(|admin| ids.iter().any(|id| id == admin))
    }
    pub fn request_timeout_ms(&self) -> u64 {
        self.request_timeout_seconds
            .saturating_mul(1000)
            .clamp(30_000, 600_000)
    }
    /// 非流式模型补全请求的实际超时：取「请求超时」与「静默超时」较小者；静默超时为 0 时只看请求超时。
    /// 未显式传 timeout_ms 时使用该上限（默认 180s，与线上原默认一致；调小静默超时会立即收紧）。
    pub fn chat_request_timeout_ms(&self, override_ms: Option<u64>) -> u64 {
        if let Some(ms) = override_ms {
            return ms.clamp(500, 600_000);
        }
        let req_ms = self.request_timeout_ms();
        if self.request_stall_seconds > 0 {
            req_ms
                .min(self.request_stall_seconds.saturating_mul(1000))
                .clamp(500, 600_000)
        } else {
            req_ms
        }
    }
}

pub fn normalize_thinking(value: &str) -> Option<String> {
    let level = value.trim().to_ascii_lowercase();
    let canonical = match level.as_str() {
        "off" | "none" | "关" | "关闭" | "不思考" | "0" => "off",
        "minimal" | "最低" | "极少" => "minimal",
        "low" | "少" | "低" => "low",
        "medium" | "中" | "中等" => "medium",
        "high" | "高" => "high",
        "xhigh" | "超高" => "xhigh",
        "max" | "ultra" | "最高" | "拉满" | "满" | "极限" => "max",
        _ => return None,
    };
    Some(canonical.to_string())
}

pub fn config_path(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir().join("config.json")
}

/// 清理持久化状态里非 DeepSeek/Qwen 的供应商残留：旧版本写入的本地供应商、
/// 模型缓存、隐藏名单，以及指向其它供应商的默认模型/房间模型。返回是否有改动。
pub fn sanitize_stored(cfg: &mut StoredConfig) -> bool {
    let mut dirty = false;
    let local_before = cfg.local_providers.len();
    cfg.local_providers.retain(|name, _| is_supported_provider(name));
    dirty |= cfg.local_providers.len() != local_before;
    let models_before = cfg.provider_models.len();
    cfg.provider_models
        .retain(|name, _| is_supported_provider(name));
    dirty |= cfg.provider_models.len() != models_before;
    let hidden_before = cfg.hidden_providers.len();
    cfg.hidden_providers.retain(|name| is_supported_provider(name));
    dirty |= cfg.hidden_providers.len() != hidden_before;
    if let (Some(provider), _) = super::parser::split_provider(&cfg.default_model)
        && !is_supported_provider(&provider)
    {
        cfg.default_model = DEFAULT_MODEL.into();
        dirty = true;
    }
    if let (Some(provider), _) = super::parser::split_provider(&cfg.use_model)
        && !is_supported_provider(&provider)
    {
        cfg.use_model.clear();
        dirty = true;
    }
    for agent in &mut cfg.agents {
        if let (Some(provider), _) = super::parser::split_provider(&agent.model)
            && !is_supported_provider(&provider)
        {
            agent.model.clear();
            dirty = true;
        }
    }
    dirty
}

pub fn load(ctx: &PluginContext) -> StoredConfig {
    let path = config_path(ctx);
    let mut cfg: StoredConfig = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let mut dirty = sanitize_stored(&mut cfg);
    if cfg.default_model.trim().is_empty() || cfg.default_model.eq_ignore_ascii_case("gpt-4o") {
        cfg.default_model = DEFAULT_MODEL.to_string();
        dirty = true;
    }
    if cfg.defaults_version < CURRENT_DEFAULTS_VERSION {
        for agent in &mut cfg.agents {
            if agent.system_prompt == "You are a helpful assistant." {
                agent.system_prompt.clear();
            }
            if ["agent", "pi"].contains(&agent.engine.to_ascii_lowercase().as_str()) {
                agent.tools = "full".into();
            } else if agent.tools.is_empty() || agent.tools == "off" {
                agent.tools = "off".into();
            }
            if agent.name.eq_ignore_ascii_case(BUILTIN_ROOM)
                && ["agent", "pi"].contains(&agent.engine.to_ascii_lowercase().as_str())
                && [DEFAULT_MODEL, "deepseek/deepseek-flash"]
                    .iter()
                    .any(|m| agent.model.eq_ignore_ascii_case(m))
            {
                agent.model.clear();
            }
        }
        cfg.seeded_presets
            .retain(|n| n.eq_ignore_ascii_case(BUILTIN_ROOM));
        cfg.defaults_version = CURRENT_DEFAULTS_VERSION;
        dirty = true;
    }
    if !cfg
        .seeded_presets
        .iter()
        .any(|n| n.eq_ignore_ascii_case(BUILTIN_ROOM))
    {
        if !cfg
            .agents
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case(BUILTIN_ROOM))
        {
            let mut room = Agent::new(BUILTIN_ROOM, "", BUILTIN_PERSONA, "终端与联网工具助手");
            room.tools = "full".into();
            cfg.agents.push(room);
        }
        cfg.seeded_presets.push(BUILTIN_ROOM.to_string());
        dirty = true;
    }
    if dirty {
        let _ = save(ctx, &cfg);
    }
    cfg
}

pub fn save(ctx: &PluginContext, cfg: &StoredConfig) -> Result<(), String> {
    let dir = ctx.data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = config_path(ctx);
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("config.json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = &tmp;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn with_store<T>(ctx: &PluginContext, f: impl FnOnce(&mut StoredConfig) -> T) -> T {
    let _guard = store_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut cfg = load(ctx);
    let out = f(&mut cfg);
    let _ = save(ctx, &cfg);
    out
}

pub fn effective_default_model(cfg: &OaiCfg, stored: &StoredConfig) -> String {
    if !stored.use_model.trim().is_empty() {
        stored.use_model.clone()
    } else if !cfg.agent_default_model.trim().is_empty() {
        cfg.agent_default_model.clone()
    } else if !stored.default_model.trim().is_empty() {
        stored.default_model.clone()
    } else {
        DEFAULT_MODEL.to_string()
    }
}

pub fn openai_api_base(configured: &str) -> String {
    let configured = configured.trim().trim_end_matches('/');
    if let Ok(mut parsed) = url::Url::parse(configured) {
        if parsed.path().is_empty() || parsed.path() == "/" {
            parsed.set_path("/v1");
        }
        parsed.to_string().trim_end_matches('/').to_string()
    } else {
        configured.to_string()
    }
}

pub fn known_official(name: &str) -> Option<(&'static str, &'static str)> {
    match name.to_ascii_lowercase().as_str() {
        "deepseek" => Some(("https://api.deepseek.com", "DEEPSEEK_API_KEY")),
        "qwen" => Some((
            "https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1",
            "DASHSCOPE_API_KEY",
        )),
        _ => None,
    }
}

impl StoredConfig {
    pub fn provider_hidden(&self, name: &str) -> bool {
        self.hidden_providers
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name))
    }
    /// 读取供应商当前生效的地址与密钥（面板覆盖优先于 config.toml，已移除的返回 None）。
    pub fn provider_credentials(&self, cfg: &OaiCfg, name: &str) -> Option<(String, String)> {
        if self.provider_hidden(name) || !is_supported_provider(name) {
            return None;
        }
        let lower = name.to_ascii_lowercase();
        let local = self.local_providers.get(&lower);
        let configured = cfg.providers.get(&lower);
        let mut base = local
            .map(|p| p.api_base.trim().to_string())
            .unwrap_or_default();
        if base.is_empty() {
            base = configured
                .map(|p| p.api_base.trim().to_string())
                .unwrap_or_default();
        }
        if base.is_empty()
            && let Some((official, _)) = known_official(&lower)
        {
            base = official.to_string();
        }
        let mut key = local
            .map(|p| p.api_key.trim().to_string())
            .unwrap_or_default();
        if key.is_empty() {
            key = configured
                .map(|p| p.api_key.trim().to_string())
                .unwrap_or_default();
        }
        if key.is_empty()
            && let Some((_, env_name)) = known_official(&lower)
            && let Ok(value) = std::env::var(env_name)
        {
            key = value;
        }
        Some((base, key))
    }
}

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub base: String,
    pub key: String,
    pub model: String,
    pub provider: Option<String>,
}

fn model_in_list(model: &str, list: &[String]) -> bool {
    let target = model.trim().to_ascii_lowercase();
    let bare_target = target.rsplit('/').next().unwrap_or(&target).to_string();
    list.iter().any(|entry| {
        let entry = entry.trim().to_ascii_lowercase();
        if entry.is_empty() {
            return false;
        }
        let bare_entry = entry.rsplit('/').next().unwrap_or(&entry);
        entry == target || bare_entry == bare_target
    })
}

/// 无供应商前缀的模型名（如 Harness 工具参数里常见的 `qwen-image-3.5`、`deepseek-flash`）
/// 从未经配置的顶层密钥解析会必然失败；这里优先按已配置供应商的模型清单推断归属，
/// 再按模型家族（deepseek / qwen）兜底，保证裸模型名与 `供应商/模型` 解析到同一端点。
pub fn infer_provider_for_model(
    cfg: &OaiCfg,
    stored: &StoredConfig,
    model: &str,
) -> Option<String> {
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    let mut candidates: Vec<String> = Vec::new();
    let mut push = |name: &str, models: &[String]| {
        let lower = name.trim().to_ascii_lowercase();
        if is_supported_provider(&lower)
            && !stored.provider_hidden(&lower)
            && model_in_list(model, models)
            && !candidates.contains(&lower)
        {
            candidates.push(lower);
        }
    };
    for (name, provider) in &stored.local_providers {
        push(name, &provider.models);
    }
    for (name, provider) in &cfg.providers {
        push(name, &provider.models);
    }
    for (name, models) in &stored.provider_models {
        push(name, models);
    }
    if let Some(found) = candidates.iter().find(|name| {
        stored
            .provider_credentials(cfg, name)
            .is_some_and(|(base, key)| !base.trim().is_empty() && !key.trim().is_empty())
    }) {
        return Some(found.clone());
    }
    if let Some(found) = candidates.first() {
        return Some(found.clone());
    }
    let lower = model.to_ascii_lowercase();
    let bare = lower.rsplit('/').next().unwrap_or(&lower);
    if bare.starts_with("deepseek") {
        return Some("deepseek".into());
    }
    if bare.starts_with("qwen") {
        return Some("qwen".into());
    }
    None
}

pub fn resolve_endpoint(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    stored: &StoredConfig,
    spec: &str,
) -> Result<Endpoint, String> {
    let _ = ctx;
    resolve_endpoint_spec(cfg, stored, spec)
}

/// 纯函数版端点解析（不依赖宿主上下文），便于单测覆盖裸模型名推断与服务商优先级。
pub fn resolve_endpoint_spec(
    cfg: &OaiCfg,
    stored: &StoredConfig,
    spec: &str,
) -> Result<Endpoint, String> {
    let (bare, _) = super::parser::split_thinking(spec.trim());
    let spec = if bare.trim().is_empty() {
        effective_default_model(cfg, stored)
    } else {
        bare
    };
    let (explicit_provider, model) = super::parser::split_provider(&spec);
    let model = if model.trim().is_empty() {
        spec.clone()
    } else {
        model
    };
    let explicit = explicit_provider.is_some();
    let provider = match explicit_provider {
        Some(name) => Some(name),
        None => infer_provider_for_model(cfg, stored, &model),
    };
    let mut base = String::new();
    let mut key = String::new();
    match provider.as_deref() {
        None => {
            base = stored.api_base.clone();
            key = stored.api_key.clone();
        }
        Some(name) => {
            let lower = name.to_ascii_lowercase();
            if stored.provider_hidden(&lower) {
                if explicit {
                    return Err(format!(
                        "供应商 {lower} 已在控制台移除：请到「AI 供应商」重新添加或恢复配置"
                    ));
                }
                base = stored.api_base.clone();
                key = stored.api_key.clone();
            } else if !is_supported_provider(&lower) {
                if explicit {
                    return Err(format!(
                        "当前仅支持 DeepSeek 与 Qwen 供应商，已忽略 {lower}"
                    ));
                }
                base = stored.api_base.clone();
                key = stored.api_key.clone();
            } else {
                if let Some((effective_base, effective_key)) =
                    stored.provider_credentials(cfg, &lower)
                {
                    base = effective_base;
                    key = effective_key;
                }
                // 推断出来的供应商缺少凭据时，回退到顶层旧式配置，避免裸模型名比带前缀更难用。
                if !explicit && (base.trim().is_empty() || key.trim().is_empty()) {
                    base = stored.api_base.clone();
                    key = stored.api_key.clone();
                }
            }
        }
    }
    if base.trim().is_empty() || key.trim().is_empty() {
        return Err("模型接口还没配：发 oai deepseek <密钥>、oai <地址> <密钥>，或在控制台配置 [oai.providers]".into());
    }
    let model = model.trim();
    // 官方模型名大小写敏感（qwen-image-3.5），统一规范化，避免模型工具参数写成 Qwen-Image-3.5 被上游 400。
    let model = if model.eq_ignore_ascii_case("qwen-image-3.5") {
        "qwen-image-3.5".to_string()
    } else {
        model.to_string()
    };
    Ok(Endpoint {
        base: openai_api_base(&base),
        key,
        model,
        provider,
    })
}

/// Parsed assistant turn from an OpenAI-compatible Chat Completions response.
///
/// `text` is the only field that may ever be shown to users.  `reasoning` is hidden
/// chain-of-thought / tool planning returned by thinking models: it is preserved so
/// tool-call turns can pass `reasoning_content` back to providers that require it, but
/// it must never be treated as a reply, a subtitle, or a fallback answer.
#[derive(Debug, Clone, Default)]
pub struct AssistantTurn {
    pub text: String,
    pub reasoning: String,
    pub tool_calls: Vec<Value>,
    pub finish_reason: String,
    pub model: String,
    pub usage: Value,
}

impl AssistantTurn {
    pub fn has_tool_calls(&self) -> bool {
        !self.tool_calls.is_empty()
    }
    /// A turn with neither tools nor visible text is an incomplete reply (often a
    /// thinking-only generation truncated by the output budget), never a silent answer.
    pub fn is_empty_final(&self) -> bool {
        !self.has_tool_calls() && self.text.trim().is_empty()
    }
    pub fn to_value(&self) -> Value {
        json!({
            "text": self.text,
            "reasoning": self.reasoning,
            "tool_calls": self.tool_calls,
            "finish_reason": self.finish_reason,
            "empty": self.is_empty_final(),
            "model": self.model,
            "usage": self.usage,
        })
    }
    #[allow(dead_code)]
    pub fn from_value(v: &Value) -> Self {
        Self {
            text: v
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            reasoning: v
                .get("reasoning")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            tool_calls: v
                .get("tool_calls")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            finish_reason: v
                .get("finish_reason")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            model: v
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            usage: v.get("usage").cloned().unwrap_or(Value::Null),
        }
    }
}

/// Borrowed request description so agent loops serialize the conversation and tool
/// definitions straight into the HTTP body without cloning them into intermediate JSON.
#[derive(Debug, Clone, Copy, Default)]
pub struct CompleteOptions<'a> {
    pub model: &'a str,
    pub messages: &'a [Value],
    pub tools: Option<&'a [Value]>,
    pub thinking: Option<&'a str>,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u64>,
    pub timeout_ms: Option<u64>,
}

#[derive(Serialize)]
struct WireRequest<'a> {
    model: &'a str,
    messages: &'a [Value],
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'a [Value]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u64>,
}

/// Extract user-visible message content.  Reasoning fields are deliberately excluded.
pub fn extract_content(message: &Value) -> Option<String> {
    let content = message.get("content")?;
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| {
                p.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| p.get("content").and_then(Value::as_str))
            })
            .collect::<Vec<_>>()
            .join(""),
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}

fn text_from_parts_or_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str).or_else(|| p.as_str()))
                .collect::<Vec<_>>()
                .join(""),
        ),
        _ => None,
    }
}

/// Extract hidden reasoning text without mixing it into visible content.
pub fn extract_reasoning(message: &Value) -> String {
    for key in ["reasoning_content", "reasoning", "thinking"] {
        if let Some(value) = message.get(key)
            && let Some(text) = text_from_parts_or_string(value)
            && !text.trim().is_empty()
        {
            return text;
        }
    }
    String::new()
}

/// Visible content of a raw Chat Completions response (never reasoning).
#[allow(dead_code)]
pub fn extract_text(value: &Value) -> Option<String> {
    let message = value.pointer("/choices/0/message")?;
    extract_content(message)
}

/// Parse a raw Chat Completions response into the canonical turn contract.
pub fn parse_completion(parsed: &Value, model: String) -> Result<AssistantTurn, String> {
    let message = parsed
        .pointer("/choices/0/message")
        .ok_or_else(|| "模型响应里没有可读文本".to_string())?;
    let text = extract_content(message).unwrap_or_default();
    let reasoning = extract_reasoning(message);
    let tool_calls = message
        .get("tool_calls")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let finish_reason = parsed
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok(AssistantTurn {
        text,
        reasoning,
        tool_calls,
        finish_reason,
        model,
        usage: parsed.get("usage").cloned().unwrap_or(Value::Null),
    })
}

/// Build the assistant message carrying tool calls.  Only real `content` is placed in
/// `content`; reasoning goes into `reasoning_content` for providers that require it
/// (DeepSeek thinking-mode tool calls), so it can never leak as a visible reply.
pub fn assistant_tool_message(turn: &AssistantTurn, calls: &[Value]) -> Value {
    let mut message = json!({
        "role": "assistant",
        "content": if turn.text.trim().is_empty() { Value::Null } else { json!(turn.text) },
        "tool_calls": calls,
    });
    if !turn.reasoning.trim().is_empty() {
        message["reasoning_content"] = json!(turn.reasoning);
    }
    message
}

/// Whether a model transport error is worth retrying (skip obvious configuration / client errors).
pub fn is_retryable_model_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    const FATAL: [&str; 9] = [
        "密钥无效",
        "还没配",
        "http 400",
        "http 401",
        "http 403",
        "http 404",
        "http 422",
        "模型响应不是 json",
        "没有可读文本",
    ];
    !FATAL.iter().any(|needle| lower.contains(needle))
}

pub async fn complete(ctx: &PluginContext, params: Value) -> Result<Value, String> {
    let model = params
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let messages = params
        .get("messages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let tools = params
        .get("tools")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .filter(|a| !a.is_empty());
    let opts = CompleteOptions {
        model: &model,
        messages,
        tools,
        thinking: params.get("thinking").and_then(Value::as_str),
        temperature: params.get("temperature").and_then(Value::as_f64),
        max_tokens: params.get("max_tokens").and_then(Value::as_u64),
        timeout_ms: params.get("timeout_ms").and_then(Value::as_u64),
    };
    let turn = complete_request(ctx, &opts).await?;
    Ok(turn.to_value())
}

/// Transport core for Chat Completions.  Serializes borrowed messages/tools in a single pass
/// (no intermediate clone of the whole conversation) and returns the canonical `AssistantTurn`.
pub async fn complete_request(
    ctx: &PluginContext,
    req: &CompleteOptions<'_>,
) -> Result<AssistantTurn, String> {
    let config_val = ctx.config();
    let cfg = OaiCfg::from_value(&config_val);
    if !cfg.enabled {
        return Err("oai 插件已停用".into());
    }
    let stored = {
        let _g = store_lock().lock().unwrap_or_else(|e| e.into_inner());
        load(ctx)
    };
    let endpoint = resolve_endpoint(ctx, &cfg, &stored, req.model)?;
    let effort = req
        .thinking
        .and_then(normalize_thinking)
        .and_then(|thinking| match thinking.as_str() {
            "off" => None,
            "xhigh" => Some("max".to_string()),
            other => Some(other.to_string()),
        });
    let tools = req.tools.filter(|a| !a.is_empty());
    let wire = WireRequest {
        model: &endpoint.model,
        messages: req.messages,
        stream: false,
        tools,
        reasoning_effort: effort.as_deref(),
        temperature: req.temperature,
        max_tokens: req.max_tokens,
    };
    let url = format!("{}/chat/completions", endpoint.base.trim_end_matches('/'));
    let headers = json!({
        "Content-Type": "application/json",
        "Authorization": format!("Bearer {}", endpoint.key)
    });
    let timeout_ms = cfg.chat_request_timeout_ms(req.timeout_ms);
    // 走文件通道：图片/长上下文请求体可能远超 1 MiB 协议帧与 2 MiB 字符串上限，
    // 由宿主按安全相对路径读取请求文件并把响应落盘，插件本地解析后立刻清理。
    let req_rel = crate::fetch::temp_rel("llm-req", "json");
    let resp_rel = crate::fetch::temp_rel("llm-resp", "json");
    let req_path = ctx.data_dir().join(&req_rel);
    let resp_path = ctx.data_dir().join(&resp_rel);
    let body_bytes = serde_json::to_vec(&wire).map_err(|e| format!("模型请求序列化失败：{e}"))?;
    crate::fetch::write_temp(ctx, &req_rel, &body_bytes)?;
    let http_params = json!({
        "method": "POST", "url": url, "headers": headers,
        "body_file": req_rel, "response_file": resp_rel,
        "max_bytes": 16 * 1024 * 1024, "timeout_ms": timeout_ms,
    });
    let started = std::time::Instant::now();
    let call_result = ctx
        .call_timeout("http_request", http_params, timeout_ms + 5_000)
        .await;
    let resp = match call_result {
        Ok(value) => value,
        Err(e) => {
            let _ = std::fs::remove_file(&req_path);
            let _ = std::fs::remove_file(&resp_path);
            let lower = e.message.to_ascii_lowercase();
            let hit_timeout = started.elapsed().as_millis() + 60 >= u128::from(timeout_ms)
                || lower.contains("timed out")
                || lower.contains("timeout")
                || e.code == "timeout"
                || e.code == "rpc_timeout";
            return Err(if hit_timeout {
                format!("模型请求超时（等待上限 {} 秒）：{e}", timeout_ms / 1000)
            } else {
                format!("模型请求失败：{e}")
            });
        }
    };
    let text = std::fs::read_to_string(&resp_path).unwrap_or_else(|_| {
        resp.get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    });
    let _ = std::fs::remove_file(&req_path);
    let _ = std::fs::remove_file(&resp_path);
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if !(200..300).contains(&status) {
        let snippet: String = text.chars().take(160).collect();
        return Err(format!("模型接口返回 HTTP {status}：{snippet}"));
    }
    let parsed: Value =
        serde_json::from_str(&text).map_err(|e| format!("模型响应不是 JSON：{e}"))?;
    if let Some(err) = parsed.get("error") {
        return Err(format!(
            "模型接口报错：{}",
            err.get("message")
                .and_then(Value::as_str)
                .unwrap_or(&err.to_string())
        ));
    }
    let model_label = match &endpoint.provider {
        Some(provider) => format!("{provider}/{}", endpoint.model),
        None => endpoint.model.clone(),
    };
    parse_completion(&parsed, model_label)
}

pub async fn list_models_for(
    ctx: &PluginContext,
    base: &str,
    key: &str,
) -> Result<Vec<String>, String> {
    let url = format!("{}/models", openai_api_base(base).trim_end_matches('/'));
    let headers = json!({ "Authorization": format!("Bearer {key}") });
    let resp = ctx
        .http_request_with_timeout("GET", &url, headers, None, 512 * 1024, 20_000)
        .await
        .map_err(|e| format!("请求模型列表失败：{e}"))?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if matches!(status, 401 | 403) {
        return Err(format!("密钥无效（HTTP {status}）"));
    }
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    let body = resp.get("body").and_then(Value::as_str).unwrap_or("");
    let value: Value = serde_json::from_str(body).map_err(|e| format!("模型列表不是 JSON：{e}"))?;
    let mut models: Vec<String> = value
        .get("data")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    models.sort();
    models.dedup();
    Ok(models)
}

#[cfg(test)]
mod completion_contract_tests {
    use super::*;

    #[test]
    fn reasoning_is_never_visible_text() {
        let raw = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "",
                    "reasoning_content": "Let me search the local state files...",
                    "tool_calls": []
                },
                "finish_reason": "length"
            }]
        });
        let turn = parse_completion(&raw, "test/model".into()).expect("turn");
        assert!(turn.text.is_empty());
        assert!(turn.is_empty_final());
        assert_eq!(turn.reasoning, "Let me search the local state files...");
        assert_eq!(turn.finish_reason, "length");
        assert_eq!(extract_text(&raw), None);
    }

    #[test]
    fn visible_content_and_reasoning_stay_separate() {
        let raw = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "最终答复",
                    "reasoning_content": "internal plan",
                    "tool_calls": []
                },
                "finish_reason": "stop"
            }],
            "usage": {"total_tokens": 9}
        });
        let turn = parse_completion(&raw, "test/model".into()).expect("turn");
        assert_eq!(turn.text, "最终答复");
        assert_eq!(turn.reasoning, "internal plan");
        assert!(!turn.is_empty_final());
        let value = turn.to_value();
        assert_eq!(value["text"], "最终答复");
        assert_eq!(value["reasoning"], "internal plan");
        assert_eq!(value["empty"], false);
    }

    #[test]
    fn multimodal_content_parts_and_reasoning_parts_are_parsed() {
        let raw = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": [{"type": "text", "text": "第一段"}, {"type": "text", "text": "第二段"}],
                    "reasoning_content": [{"type": "text", "text": "思路"}]
                },
                "finish_reason": "stop"
            }]
        });
        let turn = parse_completion(&raw, "test/model".into()).expect("turn");
        assert_eq!(turn.text, "第一段第二段");
        assert_eq!(turn.reasoning, "思路");
    }

    #[test]
    fn tool_call_message_keeps_reasoning_out_of_content() {
        let raw = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": null,
                    "reasoning_content": "need to check history",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "satori_context", "arguments": "{}"}
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        });
        let turn = parse_completion(&raw, "test/model".into()).expect("turn");
        assert!(turn.has_tool_calls());
        assert!(turn.text.is_empty());
        let message = assistant_tool_message(&turn, &turn.tool_calls);
        assert!(message["content"].is_null());
        assert_eq!(message["reasoning_content"], "need to check history");
        assert_eq!(message["tool_calls"][0]["id"], "call_1");
    }

    #[test]
    fn preamble_content_is_preserved_with_tool_calls_but_reasoning_is_separate() {
        let raw = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "我先查一下。",
                    "reasoning_content": "plan",
                    "tool_calls": [{"id": "call_2", "type": "function", "function": {"name": "x", "arguments": "{}"}}]
                },
                "finish_reason": "tool_calls"
            }]
        });
        let turn = parse_completion(&raw, "test/model".into()).expect("turn");
        let message = assistant_tool_message(&turn, &turn.tool_calls);
        assert_eq!(message["content"], "我先查一下。");
        assert_eq!(message["reasoning_content"], "plan");
    }

    #[test]
    fn retry_classification_skips_fatal_client_errors() {
        assert!(!is_retryable_model_error(
            "模型接口返回 HTTP 400：bad request"
        ));
        assert!(!is_retryable_model_error("密钥无效（HTTP 401）"));
        assert!(!is_retryable_model_error("模型响应不是 JSON：eof"));
        assert!(is_retryable_model_error("模型请求超时（等待上限 180 秒）"));
        assert!(is_retryable_model_error("模型接口返回 HTTP 503：busy"));
    }
}

#[cfg(test)]
mod config_truth_unit_tests {
    use super::*;

    #[test]
    fn model_filter_keep_drop_wildcard_and_substring() {
        let f = ModelFilter::from_value(Some(
            &json!({"keep": ["deepseek/*", "*flash*"], "drop": ["-mini", "legacy"]}),
        ));
        assert!(f.accepts("deepseek/deepseek-chat"));
        assert!(f.accepts("apilio/gemini-flash"));
        assert!(!f.accepts("deepseek/deepseek-v3-mini"));
        assert!(!f.accepts("gpt-4o-legacy"));
        assert!(!f.accepts("gpt-4o"));
        let empty = ModelFilter::from_value(Some(&json!({"keep": [], "drop": []})));
        assert!(empty.accepts("anything/at-all"));
        assert_eq!(
            empty.filter(vec!["a".into(), "b".into()]),
            vec!["a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn admin_admin_identity_is_open_when_empty_and_handles_manual_self() {
        let open = OaiCfg::from_value(&json!({}));
        assert!(open.is_admin("anyone"));
        assert!(open.is_admin_identity("u2", "bot", false));
        let strict = OaiCfg::from_value(&json!({"admins": ["3373167460", "wxid_a"]}));
        assert!(!strict.is_admin("u2"));
        assert!(strict.is_admin("3373167460"));
        assert!(strict.is_admin("qq-client:3373167460"));
        assert!(strict.is_admin_identity("qq-client:3373167460", "3373167460", true));
        assert!(strict.is_admin_identity("self", "3373167460", true));
        assert!(strict.is_admin("wxid_a"));
    }

    #[test]
    fn host_shell_defaults_and_clamps() {
        let default = OaiCfg::from_value(&json!({}));
        assert!(default.host_shell_enabled);
        assert_eq!(default.host_shell_timeout_seconds, 0);
        assert_eq!(default.chat_max_messages, 100);
        let cfg = OaiCfg::from_value(&json!({
            "host_shell_enabled": false,
            "host_shell_timeout_seconds": 999_999
        }));
        assert!(!cfg.host_shell_enabled);
        assert_eq!(cfg.host_shell_timeout_seconds, 86_400);
        let long = OaiCfg::from_value(&json!({
            "host_shell_timeout_seconds": 7200,
            "chat": {"max_messages": 500}
        }));
        assert_eq!(long.host_shell_timeout_seconds, 7200);
        let zero = OaiCfg::from_value(&json!({"host_shell_timeout_seconds": 0}));
        assert_eq!(zero.host_shell_timeout_seconds, 0);
        assert_eq!(long.chat_max_messages, 500);
    }

    #[test]
    fn chat_limits_and_stall_timeout_follow_config() {
        let cfg = OaiCfg::from_value(
            &json!({"chat": {"max_messages": 3, "max_images": 1}, "request_stall_seconds": 7}),
        );
        assert_eq!(cfg.chat_max_messages, 3);
        assert_eq!(cfg.chat_max_images, 1);
        assert_eq!(cfg.chat_request_timeout_ms(None), 7_000);
        let off = OaiCfg::from_value(&json!({"request_stall_seconds": 0}));
        assert_eq!(off.chat_request_timeout_ms(None), 180_000);
        let req600 = OaiCfg::from_value(
            &json!({"request_timeout_seconds": 600, "request_stall_seconds": 0}),
        );
        assert_eq!(req600.chat_request_timeout_ms(None), 600_000);
        assert_eq!(req600.chat_request_timeout_ms(Some(400)), 500);
    }

    #[test]
    fn only_deepseek_and_qwen_providers_survive_config_parsing() {
        assert!(is_supported_provider("DeepSeek"));
        assert!(is_supported_provider(" qwen "));
        assert!(!is_supported_provider("apilio"));
        assert!(!is_supported_provider("moonshot"));
        assert_eq!(known_official("deepseek").unwrap().0, "https://api.deepseek.com");
        assert!(known_official("qwen").is_some());
        assert!(known_official("moonshot").is_none());
        assert!(known_official("openai").is_none());
        assert!(known_official("zhipu").is_none());
        assert!(known_official("stepfun").is_none());
        assert!(known_official("xai").is_none());
        assert!(known_official("openrouter").is_none());
        assert!(known_official("siliconflow").is_none());

        let cfg = OaiCfg::from_value(&json!({
            "agent_default_model": "apilio/gemini-3.8-flash",
            "vision_model": "openai/gpt-4o",
            "providers": {
                "deepseek": {"api_base": "https://api.deepseek.com", "api_key": "sk-d", "models": ["deepseek-flash"]},
                "qwen": {"api_base": "https://dashscope.aliyuncs.com/compatible-mode/v1", "api_key": "sk-q"},
                "apilio": {"api_base": "https://api.apilio.example", "api_key": "sk-a", "models": ["gemini-3.8-flash"]},
                "openai": {"api_base": "https://api.openai.com", "api_key": "sk-o"},
                "moonshot": {"api_base": "https://api.moonshot.cn", "api_key": "sk-m"}
            }
        }));
        let mut names: Vec<&str> = cfg.providers.keys().map(String::as_str).collect();
        names.sort();
        assert_eq!(names, vec!["deepseek", "qwen"]);
        assert_eq!(cfg.agent_default_model, DEFAULT_MODEL);
        assert!(cfg.vision_model.is_empty());

        let qwen_default = OaiCfg::from_value(&json!({"agent_default_model": "qwen/qwen-plus"}));
        assert_eq!(qwen_default.agent_default_model, "qwen/qwen-plus");
    }

    #[test]
    fn sanitize_stored_drops_other_provider_residue() {
        let mut stored = StoredConfig::default();
        stored.local_providers.insert(
            "apilio".into(),
            LocalProvider {
                api_base: "https://api.apilio.example/v1".into(),
                api_key: "sk-a".into(),
                models: vec!["gemini-3.8-flash".into()],
            },
        );
        stored.local_providers.insert(
            "deepseek".into(),
            LocalProvider {
                api_base: "https://api.deepseek.com/v1".into(),
                api_key: "sk-d".into(),
                models: vec!["deepseek-flash".into()],
            },
        );
        stored
            .provider_models
            .insert("moonshot".into(), vec!["kimi-k2".into()]);
        stored
            .provider_models
            .insert("qwen".into(), vec!["qwen-image-3.5".into()]);
        stored.hidden_providers = vec!["apilio".into(), "qwen".into()];
        stored.default_model = "openai/gpt-4o".into();
        stored.use_model = "apilio/gemini-3.8-flash".into();
        let mut mine = Agent::new("管家", "apilio/gemini-3.8-flash", "", "");
        mine.model = "apilio/gemini-3.8-flash".into();
        let mut kept = Agent::new("画师", "qwen/qwen-image-3.5", "", "");
        kept.model = "qwen/qwen-image-3.5".into();
        stored.agents = vec![mine, kept];

        assert!(sanitize_stored(&mut stored));
        assert_eq!(
            stored.local_providers.keys().cloned().collect::<Vec<_>>(),
            vec!["deepseek".to_string()]
        );
        assert_eq!(
            stored.provider_models.keys().cloned().collect::<Vec<_>>(),
            vec!["qwen".to_string()]
        );
        assert_eq!(stored.hidden_providers, vec!["qwen".to_string()]);
        assert_eq!(stored.default_model, DEFAULT_MODEL);
        assert!(stored.use_model.is_empty());
        assert!(stored.agents[0].model.is_empty());
        assert_eq!(stored.agents[1].model, "qwen/qwen-image-3.5");
        // 已清理过的状态再次运行不再报告改动。
        assert!(!sanitize_stored(&mut stored));
    }
}

#[cfg(test)]
mod endpoint_resolution_tests {
    use super::*;

    fn stored_with_providers() -> StoredConfig {
        let mut stored = StoredConfig::default();
        stored.local_providers.insert(
            "deepseek".into(),
            LocalProvider {
                api_base: "https://api.deepseek.com/v1".into(),
                api_key: "sk-d".into(),
                models: vec!["deepseek-flash".into()],
            },
        );
        stored.local_providers.insert(
            "qwen".into(),
            LocalProvider {
                api_base: "https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1".into(),
                api_key: "sk-q".into(),
                models: vec!["qwen-image-3.5".into()],
            },
        );
        stored
    }

    #[test]
    fn bare_image_model_resolves_to_qwen_provider_credentials() {
        let cfg = OaiCfg::from_value(&json!({}));
        let stored = stored_with_providers();
        // 生产故障复现：Harness 模型参数常把 qwen/qwen-image-3.5 写成裸 qwen-image-3.5；
        // 顶层 api_base/api_key 为空时必须推断到 qwen 供应商，而不是报“模型接口还没配”。
        assert_eq!(
            infer_provider_for_model(&cfg, &stored, "qwen-image-3.5").as_deref(),
            Some("qwen")
        );
        for spec in ["qwen-image-3.5", "Qwen-Image-3.5", "qwen/qwen-image-3.5"] {
            let ep = resolve_endpoint_spec(&cfg, &stored, spec).expect(spec);
            assert_eq!(ep.key, "sk-q", "{spec}");
            assert_eq!(ep.model, "qwen-image-3.5", "{spec}");
            assert_eq!(ep.provider.as_deref(), Some("qwen"), "{spec}");
            assert!(ep.base.contains("qianwenaiapi.com"), "{spec}: {}", ep.base);
        }
    }

    #[test]
    fn bare_chat_model_resolves_by_family_and_explicit_provider_wins() {
        let cfg = OaiCfg::from_value(&json!({}));
        let stored = stored_with_providers();
        let ep = resolve_endpoint_spec(&cfg, &stored, "deepseek-flash").expect("bare deepseek");
        assert_eq!(ep.key, "sk-d");
        assert_eq!(ep.provider.as_deref(), Some("deepseek"));
        // 显式前缀始终按前缀解析（即使模型家族不同）。
        let ep = resolve_endpoint_spec(&cfg, &stored, "qwen/deepseek-flash").expect("explicit");
        assert_eq!(ep.key, "sk-q");
        assert_eq!(ep.model, "deepseek-flash");
    }

    #[test]
    fn inferred_provider_falls_back_to_legacy_top_level_credentials() {
        let cfg = OaiCfg::from_value(&json!({}));
        let mut stored = StoredConfig::default();
        stored.api_base = "https://legacy.example/v1".into();
        stored.api_key = "legacy-key".into();
        let ep = resolve_endpoint_spec(&cfg, &stored, "qwen-image-3.5").expect("legacy fallback");
        assert_eq!(ep.key, "legacy-key");
        assert!(ep.base.starts_with("https://legacy.example/v1"));
        // 顶层与供应商都没有凭据时保持原有可操作报错。
        let empty = StoredConfig::default();
        assert!(
            resolve_endpoint_spec(&cfg, &empty, "qwen-image-3.5")
                .unwrap_err()
                .contains("模型接口还没配")
        );
    }

    #[test]
    fn hidden_or_unsupported_explicit_provider_still_errors() {
        let cfg = OaiCfg::from_value(&json!({}));
        let mut stored = stored_with_providers();
        stored.hidden_providers = vec!["qwen".into()];
        let err = resolve_endpoint_spec(&cfg, &stored, "qwen/qwen-image-3.5").unwrap_err();
        assert!(err.contains("已在控制台移除"), "{err}");
        // 未隐藏的推断仍然可用。
        assert!(resolve_endpoint_spec(&cfg, &stored, "deepseek-flash").is_ok());
        let err = resolve_endpoint_spec(&cfg, &stored, "openai/gpt-4o").unwrap_err();
        assert!(err.contains("仅支持 DeepSeek 与 Qwen"), "{err}");
    }
}
