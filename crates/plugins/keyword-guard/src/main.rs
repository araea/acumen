use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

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
fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}
fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}
fn id_list(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}
fn valid_action(raw: &str) -> Option<&'static str> {
    match raw.trim().to_lowercase().as_str() {
        "recall" | "撤回" | "撤" => Some("recall"),
        "mute" | "禁言" => Some("mute"),
        "recall_mute" | "撤回禁言" | "撤回并禁言" | "撤回+禁言" | "recallmute" | "撤禁" => {
            Some("recall_mute")
        }
        "remind" | "alert" | "提醒" | "仅提醒" | "只提醒" => Some("remind"),
        _ => None,
    }
}
fn default_action_of(cfg: &Value) -> String {
    cfg.get("default_action")
        .and_then(Value::as_str)
        .and_then(valid_action)
        .unwrap_or("remind")
        .to_string()
}
fn default_minutes(cfg: &Value) -> u64 {
    cfg_u64(cfg, "mute_seconds", 600)
        .clamp(60, 2_592_000)
        .div_ceil(60)
        .clamp(1, 43200)
}
fn action_label(action: &str) -> &'static str {
    match action {
        "recall" => "撤回",
        "mute" => "禁言",
        "recall_mute" => "撤回并禁言",
        _ => "提醒",
    }
}
fn fold(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let c = if ('\u{FF01}'..='\u{FF5E}').contains(&ch) {
            char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
        } else if ch == '\u{3000}' {
            '\u{20}'
        } else {
            ch
        };
        if c.is_whitespace()
            || c.is_control()
            || matches!(c, '\u{200B}'..='\u{200F}' | '\u{FEFF}' | '\u{2060}')
        {
            continue;
        }
        if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                out.push(lower);
            }
        }
    }
    out
}
fn plain(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let c = if ('\u{FF01}'..='\u{FF5E}').contains(&ch) {
            char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
        } else if ch == '\u{3000}' {
            '\u{20}'
        } else {
            ch
        };
        for lower in c.to_lowercase() {
            out.push(lower);
        }
    }
    out
}
fn compile_regex(word: &str) -> Result<regex::Regex, String> {
    let w = word.trim();
    let inner = w
        .strip_prefix('/')
        .and_then(|s| s.strip_suffix('/'))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(w);
    RegexBuilder::new(inner)
        .case_insensitive(true)
        .size_limit(256 * 1024)
        .build()
        .map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Rule {
    id: u32,
    enabled: bool,
    words: Vec<String>,
    mode: String,
    action: String,
    mute_seconds: Option<u64>,
    groups: Vec<String>,
    require_all: bool,
    author: String,
    created_at: i64,
    updated_at: i64,
    hits: u64,
    last_hit: i64,
    message: String,
}
impl Default for Rule {
    fn default() -> Self {
        Self {
            id: 0,
            enabled: true,
            words: Vec::new(),
            mode: "contains".into(),
            action: "remind".into(),
            mute_seconds: None,
            groups: Vec::new(),
            require_all: false,
            author: String::new(),
            created_at: 0,
            updated_at: 0,
            hits: 0,
            last_hit: 0,
            message: String::new(),
        }
    }
}
impl Rule {
    fn is_regex(&self) -> bool {
        self.mode == "regex"
    }
    fn covers(&self, group: &str) -> bool {
        self.groups.is_empty() || self.groups.iter().any(|g| g == group)
    }
    fn global(&self) -> bool {
        self.groups.is_empty()
    }
    fn belongs_to(&self, group: &str) -> bool {
        self.groups.len() == 1 && self.groups[0] == group
    }
    fn display_words(&self) -> String {
        if self.words.len() > 1 && self.require_all {
            format!("{}（全含）", self.words.join(" + "))
        } else {
            self.words.join(" / ")
        }
    }
    fn summary(&self, default_mute: u64) -> String {
        let minutes = self
            .mute_seconds
            .map(|s| s.div_ceil(60))
            .unwrap_or(default_mute);
        let act = if self.action == "mute" || self.action == "recall_mute" {
            format!("{} {}分钟", action_label(&self.action), minutes)
        } else {
            action_label(&self.action).to_string()
        };
        let mut flags = Vec::new();
        if !self.enabled {
            flags.push("停用".to_string());
        }
        if self.is_regex() {
            flags.push("正则".into());
        }
        if self.require_all && self.words.len() > 1 {
            flags.push("全含".into());
        }
        let flag = if flags.is_empty() {
            String::new()
        } else {
            format!("（{}）", flags.join("、"))
        };
        let notice = if self.message.trim().is_empty() {
            String::new()
        } else {
            format!(" · 提示：{}", self.message)
        };
        format!(
            "#{} {}{} → {}{} · 命中{}次",
            self.id,
            self.display_words(),
            flag,
            act,
            notice,
            self.hits
        )
    }
    fn hit_unchecked(&self, raw: &str) -> Option<String> {
        if self.words.is_empty() {
            return None;
        }
        let normalized = plain(raw);
        let folded = fold(raw);
        let mut first: Option<String> = None;
        for word in &self.words {
            let matched = if self.is_regex() {
                match compile_regex(word) {
                    Ok(re) => !re.is_match("") && (re.is_match(raw) || re.is_match(&normalized)),
                    Err(_) => false,
                }
            } else {
                let key = fold(word);
                key.chars().count() >= 2 && folded.contains(&key)
            };
            if matched {
                if first.is_none() {
                    first = Some(word.clone());
                }
                if !self.require_all {
                    break;
                }
            } else if self.require_all {
                return None;
            }
        }
        first
    }
    fn validate(&self) -> Option<String> {
        let words: Vec<&String> = self.words.iter().filter(|w| !w.trim().is_empty()).collect();
        if words.is_empty() {
            return Some("至少写一个词".into());
        }
        if words.len() > 50 {
            return Some("一条规则最多 50 个词".into());
        }
        for word in &words {
            if word.chars().count() > 80 {
                return Some("词太长了，最多 80 个字".into());
            }
            if self.is_regex() {
                if let Err(e) = compile_regex(word) {
                    return Some(format!("正则「{word}」写得不对：{e}"));
                }
                if compile_regex(word)
                    .map(|re| re.is_match(""))
                    .unwrap_or(false)
                {
                    return Some(format!("正则「{word}」连空消息都对得上，等于见谁都处理"));
                }
            } else if fold(word).chars().count() < 2 {
                return Some(format!(
                    "「{word}」太短了：包含匹配至少两个字；要按单字或精确匹配请改成模式「正则」"
                ));
            }
        }
        if let Some(secs) = self.mute_seconds {
            if !(60..=2_592_000).contains(&secs) {
                return Some("禁言时长要在 1 分钟到 30 天之间".into());
            }
        }
        None
    }
    fn tidy(&mut self) {
        let regex = self.mode == "regex";
        for w in &mut self.words {
            *w = w.trim().to_string();
            if regex {
                if let Some(inner) = w
                    .strip_prefix('/')
                    .and_then(|s| s.strip_suffix('/'))
                    .filter(|s| !s.trim().is_empty())
                {
                    *w = inner.to_string();
                }
            }
        }
        let mut seen: Vec<String> = Vec::new();
        self.words.retain(|w| {
            if w.is_empty() {
                return false;
            }
            let key = if regex { w.clone() } else { fold(w) };
            if key.is_empty() || seen.contains(&key) {
                return false;
            }
            seen.push(key);
            true
        });
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    next_id: u32,
    rules: Vec<Rule>,
    trash: Vec<Rule>,
}
fn legacy_rule(value: &Value, default_action: &str) -> Option<Rule> {
    if let Some(text) = value.as_str() {
        let keyword = text.trim();
        if keyword.is_empty() {
            return None;
        }
        return Some(Rule {
            words: vec![keyword.to_string()],
            action: default_action.to_string(),
            ..Default::default()
        });
    }
    let obj = value.as_object()?;
    let keyword = obj
        .get("match")
        .or_else(|| obj.get("keyword"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if keyword.is_empty() {
        return None;
    }
    let action = obj
        .get("action")
        .and_then(Value::as_str)
        .and_then(valid_action)
        .unwrap_or(default_action)
        .to_string();
    let seconds = obj
        .get("mute_seconds")
        .and_then(Value::as_u64)
        .or_else(|| {
            obj.get("minutes")
                .and_then(Value::as_u64)
                .map(|m| m.saturating_mul(60))
        })
        .filter(|s| *s > 0)
        .map(|s| s.clamp(60, 2_592_000));
    let message = obj
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(Rule {
        words: vec![keyword.to_string()],
        action,
        mute_seconds: seconds,
        message,
        ..Default::default()
    })
}
async fn load_book(ctx: &PluginContext, cfg: &Value) -> Book {
    if let Ok(Some(value)) = ctx.kv_get("book").await {
        if let Ok(book) = serde_json::from_value::<Book>(value) {
            return book;
        }
    }
    let mut book = Book {
        next_id: 1,
        rules: Vec::new(),
        trash: Vec::new(),
    };
    if let Ok(Some(Value::Array(items))) = ctx.kv_get("rules_custom").await {
        let def_action = default_action_of(cfg);
        for item in items {
            if let Some(mut rule) = legacy_rule(&item, &def_action) {
                rule.id = book.next_id;
                book.next_id += 1;
                rule.enabled = true;
                rule.groups = Vec::new();
                rule.created_at = now_secs();
                rule.updated_at = rule.created_at;
                book.rules.push(rule);
            }
        }
        if !book.rules.is_empty() {
            let _ = save_book(ctx, &book).await;
        }
    }
    book
}
async fn save_book(ctx: &PluginContext, book: &Book) -> Result<(), ProtoError> {
    ctx.kv_set("book", serde_json::to_value(book).unwrap_or(json!({})))
        .await
}
fn config_rules(cfg: &Value) -> Vec<Rule> {
    let def = default_action_of(cfg);
    let mut rules = Vec::new();
    if let Some(items) = cfg.get("rules").and_then(Value::as_array) {
        for item in items {
            if let Some(rule) = legacy_rule(item, &def) {
                rules.push(rule);
            }
        }
    }
    rules
}
fn matches_prefix_command(text: &str) -> bool {
    let t = text.trim_start();
    let Some(first) = t.chars().next() else {
        return false;
    };
    matches!(first, '/' | '!' | '！' | '／') && t.chars().count() > 1
}
fn role_is_staff(role: &Value) -> bool {
    let check = |name: &str| {
        name.eq_ignore_ascii_case("ADMIN")
            || name.eq_ignore_ascii_case("OWNER")
            || name == "管理员"
            || name == "群主"
    };
    if let Some(name) = role.as_str() {
        return check(name);
    }
    for key in ["id", "name", "role"] {
        if let Some(name) = role.get(key).and_then(Value::as_str) {
            if check(name) {
                return true;
            }
        }
    }
    false
}
async fn is_staff(ctx: &PluginContext, group_id: &str, user_id: &str) -> bool {
    if group_id.is_empty() || user_id.is_empty() {
        return false;
    }
    match ctx.member_get(group_id, user_id).await {
        Ok(value) => {
            let member = value.get("member").unwrap_or(&value);
            member
                .get("roles")
                .and_then(Value::as_array)
                .map(|roles| roles.iter().any(role_is_staff))
                .unwrap_or(false)
        }
        Err(_) => false,
    }
}
fn payload_is_staff(event: &EventEnvelope) -> bool {
    for ptr in ["/member/roles", "/roles"] {
        if let Some(roles) = event.payload.pointer(ptr).and_then(Value::as_array) {
            if roles.iter().any(role_is_staff) {
                return true;
            }
        }
    }
    false
}
async fn is_admin(_ctx: &PluginContext, cfg: &Value, event: &EventEnvelope) -> bool {
    if id_list(cfg, "admins").iter().any(|u| u == &event.user_id) {
        return true;
    }
    payload_is_staff(event)
}
async fn may_manage_local(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope) -> bool {
    if id_list(cfg, "admins").iter().any(|u| u == &event.user_id) {
        return true;
    }
    if cfg.get("managers").and_then(Value::as_str) == Some("admin") {
        return false;
    }
    if payload_is_staff(event) {
        return true;
    }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    is_staff(ctx, group, &event.user_id).await
}
fn notice_templates(cfg: &Value) -> Vec<String> {
    match cfg.get("notice") {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => vec!["{at} 本群禁止广告、引流等违规内容，{action}。".to_string()],
    }
}
fn render_message(
    template: &str,
    event: &EventEnvelope,
    keyword: &str,
    action: &str,
    minutes: u64,
) -> String {
    let user = event.user_id.as_str();
    let group = event.group_id.as_deref().unwrap_or("");
    let name = event
        .payload
        .pointer("/member/nick")
        .or_else(|| event.payload.pointer("/member/user/name"))
        .or_else(|| event.payload.pointer("/user/name"))
        .and_then(Value::as_str)
        .unwrap_or(user);
    let is_mute = action == "mute" || action == "recall_mute";
    let at = if user.is_empty() {
        String::new()
    } else {
        format!("<at id=\"{user}\"/>")
    };
    let duration = if is_mute {
        format!("{minutes} 分钟")
    } else {
        String::new()
    };
    template
        .replace("{user_id}", user)
        .replace("{user}", user)
        .replace("{name}", name)
        .replace("{group_id}", group)
        .replace("{group}", group)
        .replace("{match}", keyword)
        .replace("{keyword}", keyword)
        .replace("{word}", keyword)
        .replace("{at}", &at)
        .replace("{action}", action_label(action))
        .replace("{duration}", &duration)
}
async fn bump_hit(ctx: &PluginContext, book: &mut Book, idx: Option<usize>, keyword: &str) {
    if let Some(i) = idx {
        if let Some(rule) = book.rules.get_mut(i) {
            rule.hits += 1;
            rule.last_hit = now_secs();
        }
    }
    let mut map: Map<String, Value> = match ctx.kv_get("hits").await {
        Ok(Some(Value::Object(m))) => m,
        _ => Map::new(),
    };
    let next = map.get(keyword).and_then(Value::as_u64).unwrap_or(0) + 1;
    map.insert(keyword.to_string(), json!(next));
    let _ = ctx.kv_set("hits", Value::Object(map)).await;
}
fn suppress_key(scope: &str, rule: &Rule, user: &str) -> String {
    format!(
        "suppress:{scope}:{}:{user}",
        if rule.id > 0 {
            rule.id.to_string()
        } else {
            format!("cfg:{}", rule.words.join("+"))
        }
    )
}
fn make_op_id(event: &EventEnvelope, rule: &Rule) -> String {
    let mut hasher = DefaultHasher::new();
    event.message_id.hash(&mut hasher);
    event.group_id.hash(&mut hasher);
    event.user_id.hash(&mut hasher);
    rule.words.join("|").hash(&mut hasher);
    format!("kg-{:016x}", hasher.finish())
}
async fn send_notice(ctx: &PluginContext, text: &str, notice_seconds: u64, seed: &str) {
    if text.trim().is_empty() {
        return;
    }
    match ctx.send_content(text).await {
        Ok(receipt) => {
            if notice_seconds == 0 || notice_seconds > 60 {
                return;
            }
            let ids: Vec<String> = receipt
                .message_ids
                .into_iter()
                .filter(|id| !id.trim().is_empty())
                .collect();
            if ids.is_empty() {
                return;
            }
            let timer_id = format!("kg-notice-{seed}");
            if let Err(error) = ctx
                .schedule_once(
                    &timer_id,
                    notice_seconds.clamp(1, 60) * 1000,
                    json!({ "message_ids": ids }),
                )
                .await
            {
                ctx.log(
                    "warn",
                    &format!("keyword_guard schedule notice recall failed: {error}"),
                );
            }
        }
        Err(error) => ctx.log("error", &format!("keyword_guard send failed: {error}")),
    }
}
async fn handle_notice_timer(ctx: &PluginContext, event: &EventEnvelope) -> EventResult {
    if let Some(ids) = event.payload.get("message_ids").and_then(Value::as_array) {
        for id in ids
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let _ = ctx
                .call("recall_message", json!({ "message_id": id }))
                .await;
        }
    }
    EventResult {
        action: EventAction::Consume,
        rewrite_text: None,
    }
}
async fn fire_action(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    rule: &Rule,
    suppressed: bool,
) -> bool {
    let mut handled = false;
    let minutes = rule
        .mute_seconds
        .map(|s| s.div_ceil(60))
        .unwrap_or_else(|| default_minutes(cfg));
    let notice_seconds = cfg_u64(cfg, "notice_seconds", 60).min(60);
    let recalls = rule.action == "recall" || rule.action == "recall_mute";
    let mutes = rule.action == "mute" || rule.action == "recall_mute";
    if !suppressed {
        let tpl = if !rule.message.trim().is_empty() {
            rule.message.clone()
        } else {
            let templates = notice_templates(cfg);
            let nonempty: Vec<String> = templates
                .into_iter()
                .filter(|t| !t.trim().is_empty())
                .collect();
            if nonempty.is_empty() {
                String::new()
            } else {
                nonempty[(now_ms() as usize / 1000) % nonempty.len()].clone()
            }
        };
        let text = if !tpl.trim().is_empty() {
            let run = render_message(
                &tpl,
                event,
                &rule.words.first().cloned().unwrap_or_default(),
                &rule.action,
                minutes,
            );
            if run.trim().is_empty() {
                None
            } else {
                Some(run)
            }
        } else if rule.action == "remind" {
            Some(format!(
                "请注意，消息包含违禁词：{}",
                rule.words.first().cloned().unwrap_or_default()
            ))
        } else {
            None
        };
        if let Some(text) = text {
            let seed = make_op_id(event, rule)
                .trim_start_matches("kg-")
                .to_string();
            send_notice(ctx, &text, notice_seconds, &seed).await;
        }
    }
    if recalls {
        if event.message_id.is_empty() {
            ctx.log("warn", "recall skipped: empty message_id");
        } else {
            match ctx
                .call("recall_message", json!({"message_id": event.message_id}))
                .await
            {
                Ok(_) => handled = true,
                Err(error) => ctx.log("warn", &format!("recall failed: {error}")),
            }
        }
    }
    if mutes && !suppressed {
        if let Some(group) = event.group_id.clone().filter(|g| !g.is_empty()) {
            if event.user_id.is_empty() {
                ctx.log("warn", "mute skipped: empty user_id");
            } else {
                let op_id = make_op_id(event, rule);
                match ctx.call("group_action", json!({"action":"mute","group_id":group,"user_id":event.user_id,"minutes":minutes,"op_id":op_id})).await {
                    Ok(_) => handled = true,
                    Err(error) => ctx.log("warn", &format!("mute failed: {error}")),
                }
            }
        }
    }
    handled
}
fn split_verb(rest: &str) -> (&str, &str) {
    let rest = rest.trim();
    match rest.split_once(char::is_whitespace) {
        Some((v, tail)) => (v, tail.trim()),
        None => (rest, ""),
    }
}
fn scope_of<'a>(raw: &'a str, group: Option<&str>) -> (&'static str, &'a str) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("全局") {
        return ("global", rest.trim_start());
    }
    if let Some(rest) = raw.strip_prefix("本群") {
        return ("local", rest.trim_start());
    }
    (if group.is_some() { "local" } else { "global" }, raw)
}
fn scope_label(scope: &str) -> &'static str {
    if scope == "global" {
        "全局"
    } else {
        "本群"
    }
}
fn applicable(rule: &Rule, group: &str) -> bool {
    rule.enabled && (rule.groups.is_empty() || rule.covers(group))
}
fn parse_words_and_tail(rest: &str, cfg: &Value) -> (Vec<String>, String, Option<u64>) {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    let mut words: Vec<String> = Vec::new();
    let mut action = default_action_of(cfg);
    let mut seconds: Option<u64> = None;
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        if let Some(valid) = valid_action(tok) {
            action = valid.to_string();
            if let Some(next) = tokens.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                seconds = Some(next.clamp(1, 43200) * 60);
                i += 1;
            }
        } else if let Some(num) = tok.parse::<u64>().ok().filter(|_| !words.is_empty()) {
            seconds = Some(num.clamp(1, 43200) * 60);
        } else {
            words.push(tok.to_string());
        }
        i += 1;
    }
    (words, action, seconds)
}
fn book_indices_for_scope(book: &Book, scope: &str, group: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, rule) in book.rules.iter().enumerate() {
        if scope == "global" {
            if rule.global() {
                out.push(i);
            }
        } else if rule.belongs_to(group) {
            out.push(i);
        }
    }
    out
}
fn resolve_rule_index(book: &Book, scope: &str, group: &str, token: &str) -> Option<usize> {
    let candidates = book_indices_for_scope(book, scope, group);
    if let Ok(num) = token.trim().parse::<usize>() {
        if num >= 1 && num <= candidates.len() {
            return Some(candidates[num - 1]);
        }
    }
    let key = fold(token);
    if key.is_empty() {
        return None;
    }
    candidates.into_iter().find(|&i| {
        book.rules[i]
            .words
            .iter()
            .any(|w| fold(w) == key || w.trim().eq_ignore_ascii_case(token.trim()))
    })
}
async fn list_scope(cfg: &Value, scope: &str, group: &str, book: &Book) -> String {
    let def_min = default_minutes(cfg);
    let cfg_rules = config_rules(cfg);
    let mut lines = Vec::new();
    if scope == "local" {
        let ids = book_indices_for_scope(book, "local", group);
        lines.push(format!(
            "违禁词 · 本群 {} 条（群主、管理员可改）",
            ids.len()
        ));
        if ids.is_empty() {
            lines.push("还没有本群的规则。发「违禁词 添加 加微信 撤回禁言」就能加一条。".into());
        }
        for (n, &i) in ids.iter().take(40).enumerate() {
            lines.push(format!("{}. {}", n + 1, book.rules[i].summary(def_min)));
        }
        let globals: Vec<&Rule> = book.rules.iter().filter(|r| r.global()).collect();
        if !globals.is_empty() {
            let brief: Vec<String> = globals.iter().take(6).map(|r| r.summary(def_min)).collect();
            lines.push(format!(
                "全局 {} 条（号主维护，本群只读）：{}{}",
                globals.len(),
                brief.join("；"),
                if globals.len() > 6 { "；……" } else { "" }
            ));
        }
    } else {
        let ids = book_indices_for_scope(book, "global", group);
        lines.push(format!("违禁词 · 全局 {} 条（所有群生效）", ids.len()));
        if ids.is_empty() {
            lines.push("还没有全局规则。发「违禁词 全局添加 加微信 撤回禁言」就能加一条。".into());
        }
        for (n, &i) in ids.iter().take(40).enumerate() {
            lines.push(format!("{}. {}", n + 1, book.rules[i].summary(def_min)));
        }
    }
    if !cfg_rules.is_empty() {
        lines.push(format!(
            "配置规则 {} 条（config.toml 维护，只读）：{}",
            cfg_rules.len(),
            cfg_rules
                .iter()
                .map(|r| r.summary(def_min))
                .collect::<Vec<_>>()
                .join("；")
        ));
    }
    lines.join("\n")
}
async fn add_rule(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    scope: &str,
    group: &str,
    rest: &str,
    regex_mode: bool,
    force_all: bool,
    book: &mut Book,
) -> String {
    let (words, action, seconds) = parse_words_and_tail(rest, cfg);
    if words.is_empty() {
        return "用法：违禁词 [全局] 添加 <词> [remind|recall|mute|recall_mute] [分钟]".into();
    }
    let mut rule = Rule {
        id: 0,
        enabled: true,
        words,
        mode: if regex_mode {
            "regex".into()
        } else {
            "contains".into()
        },
        action,
        mute_seconds: seconds,
        groups: if scope == "global" {
            Vec::new()
        } else {
            vec![group.to_string()]
        },
        require_all: force_all,
        author: event.user_id.clone(),
        created_at: now_secs(),
        updated_at: now_secs(),
        ..Default::default()
    };
    rule.tidy();
    if let Some(why) = rule.validate() {
        return format!("没加进去：{why}");
    }
    if let Some(existing) = book
        .rules
        .iter_mut()
        .find(|r| r.groups == rule.groups && r.words == rule.words && r.mode == rule.mode)
    {
        existing.action = rule.action;
        existing.mute_seconds = rule.mute_seconds;
        existing.enabled = true;
        existing.updated_at = now_secs();
        let id = existing.id;
        let words = existing.display_words();
        let act = existing.action.clone();
        let mins = existing
            .mute_seconds
            .map(|s| s.div_ceil(60))
            .unwrap_or_else(|| default_minutes(cfg));
        let _ = save_book(ctx, book).await;
        return format!("已更新规则 #{id}：{words}（{act}，{mins} 分钟）");
    }
    rule.id = book.next_id.max(1);
    book.next_id = rule.id + 1;
    let id = rule.id;
    let words = rule.display_words();
    let act = rule.action.clone();
    let mins = rule
        .mute_seconds
        .map(|s| s.div_ceil(60))
        .unwrap_or_else(|| default_minutes(cfg));
    book.rules.push(rule);
    if let Err(e) = save_book(ctx, book).await {
        return format!("保存失败：{e}");
    }
    if scope == "global" {
        format!("已添加规则（全局）：{words}（{act}，{mins} 分钟，#{id}）")
    } else {
        format!("已添加规则：{words}（{act}，{mins} 分钟，#{id}）")
    }
}
async fn delete_rule(
    ctx: &PluginContext,
    scope: &str,
    group: &str,
    rest: &str,
    book: &mut Book,
) -> String {
    let token = rest.trim();
    if token.is_empty() {
        return "用法：违禁词 [全局] 删除 <编号|词>".into();
    }
    let Some(i) = resolve_rule_index(book, scope, group, token) else {
        return format!("没找到{}规则：{token}", scope_label(scope));
    };
    let mut removed = book.rules.remove(i);
    removed.enabled = false;
    book.trash.push(removed.clone());
    while book.trash.len() > 20 {
        book.trash.remove(0);
    }
    let _ = save_book(ctx, book).await;
    format!(
        "已删除规则 #{}：{}（发「违禁词 {}恢复」可找回）",
        removed.id,
        removed.display_words(),
        if scope == "global" { "全局 " } else { "" }
    )
}
async fn restore_rule(
    ctx: &PluginContext,
    scope: &str,
    group: &str,
    rest: &str,
    book: &mut Book,
) -> String {
    let token = rest.trim();
    let idx = if token.is_empty() {
        book.trash.len().checked_sub(1)
    } else {
        resolve_index_in_trash(book, scope, group, token)
            .or_else(|| book.trash.len().checked_sub(1))
    };
    let Some(idx) = idx else {
        return "回收站是空的，没有可恢复的规则。".into();
    };
    let mut removed = book.trash.remove(idx);
    removed.enabled = true;
    removed.updated_at = now_secs();
    if removed.id == 0 || book.rules.iter().any(|r| r.id == removed.id) {
        removed.id = book.next_id.max(1);
        book.next_id = removed.id + 1;
    }
    let id = removed.id;
    let words = removed.display_words();
    book.rules.push(removed);
    let _ = save_book(ctx, book).await;
    format!("已恢复规则 #{id}：{words}")
}
fn resolve_index_in_trash(book: &Book, scope: &str, group: &str, token: &str) -> Option<usize> {
    if let Ok(num) = token.parse::<usize>() {
        if num >= 1 && num <= book.trash.len() {
            return Some(num - 1);
        }
    }
    let key = fold(token);
    let groups = if scope == "global" {
        Vec::new()
    } else {
        vec![group.to_string()]
    };
    (0..book.trash.len()).rev().find(|&i| {
        book.trash[i].groups == groups && book.trash[i].words.iter().any(|w| fold(w) == key)
    })
}
async fn edit_rule(
    ctx: &PluginContext,
    cfg: &Value,
    scope: &str,
    group: &str,
    rest: &str,
    book: &mut Book,
) -> String {
    let (target, tail) = split_verb(rest);
    if target.is_empty() || tail.is_empty() {
        return "用法：违禁词 [全局] 改 <编号|词> <动作> [分钟]".into();
    }
    let Some(i) = resolve_rule_index(book, scope, group, target) else {
        return format!("没找到{}规则：{target}", scope_label(scope));
    };
    let mut action: Option<String> = None;
    let mut seconds: Option<u64> = None;
    for tok in tail.split_whitespace() {
        if let Some(valid) = valid_action(tok) {
            action = Some(valid.to_string());
        } else if let Ok(n) = tok.parse::<u64>() {
            seconds = Some(n.clamp(1, 43200) * 60);
        }
    }
    if action.is_none() && seconds.is_none() {
        return "用法：违禁词 [全局] 改 <编号|词> <动作> [分钟]".into();
    }
    let rule = &mut book.rules[i];
    if let Some(a) = action {
        rule.action = a;
    }
    if let Some(s) = seconds {
        rule.mute_seconds = Some(s);
    }
    rule.updated_at = now_secs();
    let summary = rule.summary(default_minutes(cfg));
    let _ = save_book(ctx, book).await;
    format!("已修改：{summary}")
}
async fn toggle_rule(
    ctx: &PluginContext,
    cfg: &Value,
    scope: &str,
    group: &str,
    rest: &str,
    enabled: bool,
    book: &mut Book,
) -> String {
    let token = rest.trim();
    if token.is_empty() {
        return format!(
            "用法：违禁词 [全局] {} <编号|词>",
            if enabled { "启用" } else { "停用" }
        );
    }
    let Some(i) = resolve_rule_index(book, scope, group, token) else {
        return format!("没找到{}规则：{token}", scope_label(scope));
    };
    book.rules[i].enabled = enabled;
    book.rules[i].updated_at = now_secs();
    let s = book.rules[i].summary(default_minutes(cfg));
    let _ = save_book(ctx, book).await;
    format!("已{}：{s}", if enabled { "启用" } else { "停用" })
}
async fn mode_rule(
    ctx: &PluginContext,
    cfg: &Value,
    scope: &str,
    group: &str,
    rest: &str,
    book: &mut Book,
) -> String {
    let (target, tail) = split_verb(rest);
    let mode = match tail.split_whitespace().next().unwrap_or("") {
        "正则" | "regex" => "regex",
        "包含" | "含" | "contains" => "contains",
        _ => return "用法：违禁词 [全局] 模式 <编号|词> 包含|正则".into(),
    };
    if target.is_empty() {
        return "用法：违禁词 [全局] 模式 <编号|词> 包含|正则".into();
    }
    let Some(i) = resolve_rule_index(book, scope, group, target) else {
        return format!("没找到{}规则：{target}", scope_label(scope));
    };
    let old = book.rules[i].mode.clone();
    book.rules[i].mode = mode.to_string();
    book.rules[i].updated_at = now_secs();
    if let Some(why) = book.rules[i].validate() {
        book.rules[i].mode = old;
        return format!("没有改：{why}");
    }
    let s = book.rules[i].summary(default_minutes(cfg));
    let _ = save_book(ctx, book).await;
    format!("已切换模式：{s}")
}
async fn all_rule(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    scope: &str,
    group: &str,
    rest: &str,
    book: &mut Book,
) -> String {
    let (target, tail) = split_verb(rest);
    let onoff = match tail.trim() {
        "开" | "开启" | "启用" | "on" | "true" | "是" => Some(true),
        "关" | "关闭" | "停用" | "off" | "false" | "否" => Some(false),
        _ => None,
    };
    if let Some(flag) = onoff {
        let Some(i) = resolve_rule_index(book, scope, group, target) else {
            return format!("没找到{}规则：{target}", scope_label(scope));
        };
        book.rules[i].require_all = flag;
        book.rules[i].updated_at = now_secs();
        let s = book.rules[i].summary(default_minutes(cfg));
        let _ = save_book(ctx, book).await;
        return format!("已设置全含：{s}");
    }
    add_rule(ctx, cfg, event, scope, group, rest, false, true, book).await
}
fn trial_text(cfg: &Value, book: &Book, group: &str, text: &str) -> String {
    let def_min = default_minutes(cfg);
    let mut lines = Vec::new();
    let mut matched = false;
    for rule in config_rules(cfg) {
        if let Some(word) = rule.hit_unchecked(text) {
            matched = true;
            lines.push(format!(
                "配置规则 {} → {}（命中「{word}」）",
                rule.display_words(),
                action_label(&rule.action)
            ));
        }
    }
    for rule in &book.rules {
        if !(rule.groups.is_empty() || rule.covers(group)) {
            continue;
        }
        if let Some(word) = rule.hit_unchecked(text) {
            matched = true;
            let mins = rule.mute_seconds.map(|s| s.div_ceil(60)).unwrap_or(def_min);
            let dur = if rule.action == "mute" || rule.action == "recall_mute" {
                format!(" {mins}分钟")
            } else {
                String::new()
            };
            lines.push(format!(
                "#{} {} → {}{}（命中「{word}」{}）",
                rule.id,
                rule.display_words(),
                action_label(&rule.action),
                dur,
                if rule.enabled {
                    ""
                } else {
                    "，但规则已停用"
                }
            ));
        }
    }
    if matched {
        format!("试运行结果（不会执行动作）：\n{}", lines.join("\n"))
    } else {
        "试运行结果：没有规则命中这句话。".into()
    }
}
async fn run_command(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    args: &str,
    book: &mut Book,
) -> String {
    let group = event.group_id.clone().unwrap_or_default();
    let (scope, rest) = scope_of(args, event.group_id.as_deref());
    let (verb, tail) = split_verb(rest);
    if verb == "帮助" || verb == "用法" || verb == "?" {
        return "违禁词用法：\n违禁词 [列表|查看]\n违禁词 [全局] 列表\n违禁词 [全局] 添加 <词> [remind|recall|mute|recall_mute] [分钟]\n违禁词 [全局] 正则添加 <正则> [动作] [分钟]\n违禁词 [全局] 全含 <词1> <词2> … [动作] [分钟]\n违禁词 [全局] 改 <编号|词> <动作> [分钟]\n违禁词 [全局] 模式 <编号|词> 包含|正则\n违禁词 [全局] 全含 <编号|词> 开|关\n违禁词 [全局] 停用|启用 <编号|词>\n违禁词 [全局] 删除 <编号|词>\n违禁词 [全局] 恢复 [编号|词]\n违禁词 [全局] 试 <一句话>".to_string();
    }
    if verb == "试" || verb == "测试" || verb == "检查" {
        let allowed = if scope == "global" {
            is_admin(ctx, cfg, event).await
        } else {
            may_manage_local(ctx, cfg, event).await
        };
        if !allowed {
            return denied_message(cfg, scope);
        }
        return trial_text(cfg, book, &group, tail);
    }
    let allowed = if scope == "global" {
        is_admin(ctx, cfg, event).await
    } else {
        may_manage_local(ctx, cfg, event).await
    };
    if !allowed {
        return denied_message(cfg, scope);
    }
    match verb {
        "" | "列表" | "查看" | "状态" => list_scope(cfg, scope, &group, book).await,
        "添加" | "加" | "新增" => {
            add_rule(ctx, cfg, event, scope, &group, tail, false, false, book).await
        }
        "正则添加" | "添加正则" | "正则" => {
            add_rule(ctx, cfg, event, scope, &group, tail, true, false, book).await
        }
        "全含" | "都要" | "全部" => {
            all_rule(ctx, cfg, event, scope, &group, tail, book).await
        }
        "删除" | "删" | "移除" => delete_rule(ctx, scope, &group, tail, book).await,
        "改" | "设置" | "动作" => edit_rule(ctx, cfg, scope, &group, tail, book).await,
        "模式" => mode_rule(ctx, cfg, scope, &group, tail, book).await,
        "停用" | "关闭" | "关" => {
            toggle_rule(ctx, cfg, scope, &group, tail, false, book).await
        }
        "启用" | "打开" | "开" => toggle_rule(ctx, cfg, scope, &group, tail, true, book).await,
        "恢复" | "撤销" | "找回" => restore_rule(ctx, scope, &group, tail, book).await,
        other => format!("不认识的用法「{other}」。发「违禁词 帮助」看全部。"),
    }
}
fn denied_message(cfg: &Value, scope: &str) -> String {
    if scope == "global" {
        "全局规则只有管理员名单中的账号能看、能改。".to_string()
    } else if cfg.get("managers").and_then(Value::as_str) == Some("admin") {
        "只有管理员名单中的账号可以管理违禁词规则。".to_string()
    } else {
        "只有群主、群管理员或管理员名单中的账号可以管理违禁词规则。".to_string()
    }
}
async fn guard_message(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    book: &mut Book,
) -> EventResult {
    if event.text.trim().is_empty() {
        return EventResult::default();
    }
    let user_id = &event.user_id;
    if matches_prefix_command(&event.text) {
        return EventResult::default();
    }
    let ignored = id_list(cfg, "exempt_users")
        .into_iter()
        .chain(id_list(cfg, "ignore_users"))
        .chain(id_list(cfg, "exempt"))
        .chain(id_list(cfg, "admins"))
        .any(|u| u == *user_id);
    if ignored {
        return EventResult::default();
    }
    if cfg_bool(cfg, "exempt_staff", true) {
        if let Some(gid) = event.group_id.as_deref().filter(|g| !g.is_empty()) {
            if payload_is_staff(event) || is_staff(ctx, gid, user_id).await {
                return EventResult::default();
            }
        }
    }
    let mut matched: Option<(Rule, Option<usize>, String)> = None;
    for rule in config_rules(cfg) {
        if let Some(word) = rule.hit_unchecked(&event.text) {
            matched = Some((rule, None, word));
            break;
        }
    }
    if matched.is_none() {
        let gid = event.group_id.as_deref().unwrap_or("");
        for (i, rule) in book.rules.iter().enumerate() {
            if !(rule.belongs_to(gid) && applicable(rule, gid)) {
                continue;
            }
            if let Some(word) = rule.hit_unchecked(&event.text) {
                matched = Some((rule.clone(), Some(i), word));
                break;
            }
        }
    }
    if matched.is_none() {
        let gid = event.group_id.as_deref().unwrap_or("");
        for (i, rule) in book.rules.iter().enumerate() {
            if !(rule.global() && applicable(rule, gid)) {
                continue;
            }
            if let Some(word) = rule.hit_unchecked(&event.text) {
                matched = Some((rule.clone(), Some(i), word));
                break;
            }
        }
    }
    let Some((rule, idx, word)) = matched else {
        return EventResult::default();
    };
    let keyword = if !word.trim().is_empty() {
        word
    } else {
        rule.words.first().cloned().unwrap_or_default()
    };
    bump_hit(ctx, book, idx, &keyword).await;
    if idx.is_some() {
        if let Err(e) = save_book(ctx, book).await {
            ctx.log("warn", &format!("save book failed: {e}"));
        }
    }
    let scope = event
        .group_id
        .clone()
        .unwrap_or_else(|| event.channel_id.clone());
    let key = suppress_key(&scope, &rule, user_id);
    let last = ctx
        .kv_get(&key)
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let now = now_ms();
    let suppress_ms = (cfg_u64(cfg, "repeat_seconds", 60).clamp(1, 86_400) * 1000) as i64;
    let suppressed = last > 0 && now >= last && now - last < suppress_ms;
    if !suppressed {
        let _ = ctx.kv_set(&key, json!(now)).await;
    }
    if suppressed && !(rule.action == "recall" || rule.action == "recall_mute") {
        return EventResult::default();
    }
    let handled = fire_action(ctx, cfg, event, &rule, suppressed).await;
    if handled {
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    } else {
        EventResult::default()
    }
}
struct KeywordGuard;
#[async_trait::async_trait]
impl Plugin for KeywordGuard {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("keyword_guard manifest")
    }
    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic == "timer.fired" {
            return handle_notice_timer(ctx, &event).await;
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        if let Some(cmd) = event.command.as_ref() {
            if cmd.name == "违禁词" {
                let args = cmd.args.trim().to_string();
                let mut book = load_book(ctx, &cfg).await;
                let reply = run_command(ctx, &cfg, &event, &args, &mut book).await;
                if !reply.trim().is_empty() {
                    if let Err(error) = ctx.send_text(&reply).await {
                        ctx.log(
                            "error",
                            &format!("keyword_guard command send failed: {error}"),
                        );
                    }
                }
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            return EventResult::default();
        }
        let mut book = load_book(ctx, &cfg).await;
        guard_message(ctx, &cfg, &event, &mut book).await
    }
    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "keyword_guard_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let book = load_book(ctx, &cfg).await;
        let def_min = default_minutes(&cfg);
        let hits = ctx.kv_get("hits").await.ok().flatten().unwrap_or(json!({}));
        let mut rules_view = Vec::new();
        let mut custom_view = Vec::new();
        let mut config_view = Vec::new();
        for rule in config_rules(&cfg) {
            let first = rule.words.first().cloned().unwrap_or_default();
            let item = json!({"match": first, "action": rule.action, "minutes": rule.mute_seconds.map(|s| s.div_ceil(60)).unwrap_or(def_min), "message": rule.message, "source": "config", "enabled": true, "mode": rule.mode, "require_all": rule.require_all, "groups": rule.groups, "hits": hits.get(&first).and_then(Value::as_u64).unwrap_or(0)});
            rules_view.push(item.clone());
            config_view.push(item);
        }
        for rule in &book.rules {
            let item = json!({"id": rule.id, "match": rule.display_words(), "words": rule.words, "action": rule.action, "minutes": rule.mute_seconds.map(|s| s.div_ceil(60)).unwrap_or(def_min), "mute_seconds": rule.mute_seconds, "message": rule.message, "source": if rule.groups.is_empty() { "global" } else { "group" }, "enabled": rule.enabled, "mode": rule.mode, "require_all": rule.require_all, "groups": rule.groups, "hits": rule.hits});
            rules_view.push(item.clone());
            custom_view.push(item);
        }
        Ok(
            json!({"panel": "keyword_guard_console", "enabled": cfg_bool(&cfg, "enabled", true), "rules": rules_view, "config_rules": config_view, "custom_rules": custom_view, "hits": hits, "exempt_users": id_list(&cfg, "exempt_users"), "admins": id_list(&cfg, "admins"), "trash": book.trash.len(), "summary": format!("{} 条规则", rules_view.len())}),
        )
    }
    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "keyword_guard_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        match action {
            "clear_hits" => {
                ctx.kv_del("hits").await?;
                Ok(json!({"ok": true, "cleared": "hits"}))
            }
            other => Err(ProtoError::new(
                "unknown_action",
                format!("unknown action {other}"),
            )),
        }
    }
}
fn main() {
    acumen_sdk::run(KeywordGuard);
}
