#![allow(dead_code)]
use crate::config::HostConfig;
use crate::event::InboundEvent;
use crate::instance::Instance;
use crate::pkg::InstalledState;
use acumen_proto::{Manifest, SubscriptionDecl, normalize_config};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct FeatureEntry {
    pub feature: String,
    pub package_id: String,
    pub version: String,
    pub manifest: Arc<Manifest>,
    pub dir: PathBuf,
    pub enabled: bool,
    pub config: Value,
    pub config_errors: Vec<String>,
    /// 运行时容错规范化产生的提醒（越界值已夹取 / 非法枚举已回退默认值等），不阻止插件启用。
    pub config_warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct CommandRoute {
    feature: String,
    decl: acumen_proto::CommandDecl,
}

#[derive(Debug, Clone)]
pub struct CommandMatch {
    pub name: String,
    pub used: String,
    pub args: String,
    pub prefix: Option<String>,
    pub feature: String,
}

/// 每条消息一次性计算的廉价事实，供路由条件复用，避免每个订阅重复扫描段与文本。
#[derive(Debug, Clone)]
pub struct EventFacts {
    pub chars: usize,
    pub has_prefix: bool,
    pub has_link: bool,
    pub reply: bool,
    pub mentions_self: bool,
    pub media_mask: u8,
    lower_text: Option<String>,
    scope_ids: Vec<String>,
    is_group: bool,
    platform: String,
    login_id: String,
    channel_id: String,
    group_id: Option<String>,
}

/// QQ 小程序/分享卡把落地地址放在 JSON/XML 载荷里；与 video_parse/webshot 共用同一份
/// 提取判据（实体反转义、递归取 qqdocurl/jumpUrl/mqqapi oldlink、排除预览图）。
fn segment_card_has_link(seg: &Value) -> bool {
    acumen_video_links::segment_has_link(seg)
}

pub fn media_bit(kind: &str) -> u8 {
    match kind {
        "image" => 1,
        "video" => 2,
        "audio" => 4,
        "file" => 8,
        "forward" => 16,
        _ => 0,
    }
}

impl EventFacts {
    pub fn from_event(event: &InboundEvent, index: &Index) -> Self {
        let chars = event.text.chars().count();
        let mut has_link = acumen_video_links::text_has_link(&event.text);
        let mut media_mask = 0u8;
        let mut mentions_self = false;
        if let Some(items) = event.segments.as_array() {
            for seg in items {
                let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
                match kind {
                    "link" | "url" => has_link = true,
                    kind if acumen_video_links::is_card_segment_type(kind) => {
                        if segment_card_has_link(seg) {
                            has_link = true;
                        }
                    }
                    "image" => media_mask |= 1,
                    "video" => media_mask |= 2,
                    "audio" => media_mask |= 4,
                    "file" => media_mask |= 8,
                    "forward" => {
                        media_mask |= 16;
                        // 原生合并转发只带资源 id/父消息 id；标记为潜在链接，交给 video_parse
                        // 异步展开后取片（普通聊天内容由其他订阅处理，不在这里阻塞）。
                        if seg
                            .pointer("/data/id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| !id.is_empty())
                        {
                            has_link = true;
                        }
                    }
                    "at" => {
                        let id = seg
                            .pointer("/data/id")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if !id.is_empty() && id == event.self_id {
                            mentions_self = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        let is_group = event.is_group();
        let mut scope_ids = Vec::with_capacity(3);
        if let Some(group) = &event.group_id {
            scope_ids.push(group.clone());
        }
        if !event.channel_id.is_empty() && !scope_ids.contains(&event.channel_id) {
            scope_ids.push(event.channel_id.clone());
        }
        if !is_group && !event.user_id.is_empty() {
            scope_ids.push(event.user_id.clone());
        }
        let lower_text = if index.needs_keywords {
            Some(event.text.to_lowercase())
        } else {
            None
        };
        let trimmed = strip_leading_mentions(event.text.trim_start());
        let has_prefix = index
            .prefixes
            .iter()
            .any(|p| prefix_match_len(trimmed, p).is_some());
        Self {
            chars,
            has_prefix,
            has_link,
            reply: event.reply_to.as_deref().is_some_and(|s| !s.is_empty()),
            mentions_self,
            media_mask,
            lower_text,
            scope_ids,
            is_group,
            platform: event.platform.clone(),
            login_id: event.login_id.clone(),
            channel_id: event.channel_id.clone(),
            group_id: event.group_id.clone(),
        }
    }

    fn scope_allows(&self, policy: &crate::config::ChannelPolicy) -> bool {
        let ids: Vec<&str> = self.scope_ids.iter().map(String::as_str).collect();
        policy.allows_scoped(&self.platform, self.is_group, &ids)
    }
}

#[derive(Debug, Clone, Default)]
struct Conditions {
    groups_only: bool,
    direct_only: bool,
    text_prefix_command: bool,
    prefix_required: bool,
    min_chars: Option<usize>,
    links_only: bool,
    reply_only: bool,
    mentions_self: bool,
    media_mask: u8,
    keywords_any: Vec<String>,
    exclude_keywords: Vec<String>,
    platforms: Vec<String>,
    logins: Vec<String>,
    config_groups_key: Option<String>,
}

#[derive(Debug, Clone)]
struct CompiledRoute {
    feature: String,
    order: usize,
    priority: i32,
    rank: u8,
    observe: bool,
    command_only: bool,
    cond: Conditions,
}

impl CompiledRoute {
    fn sort_key(&self) -> (i32, u8, &str, usize) {
        (self.priority, self.rank, self.feature.as_str(), self.order)
    }
}

#[derive(Debug, Clone, Default)]
struct TopicIndex {
    direct: Vec<Arc<CompiledRoute>>,
    command_owner: HashMap<String, Vec<Arc<CompiledRoute>>>,
}

impl TopicIndex {
    fn finish(&mut self) {
        let key = |r: &Arc<CompiledRoute>| {
            let (p, k, f, o) = r.sort_key();
            (p, k, f.to_string(), o)
        };
        self.direct.sort_by_key(key);
        for list in self.command_owner.values_mut() {
            list.sort_by_key(key);
        }
    }
}

#[derive(Debug, Clone, Default)]
struct HookIndex {
    exact: HashMap<String, TopicIndex>,
    /// (前缀, 索引)；"*" 存空前缀，后缀通配 *.x / x* 归一为前缀匹配。
    wildcards: Vec<(String, TopicIndex)>,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub feature: String,
    /// true: 投递到该功能的有界异步观察队列，返回值忽略。
    pub observe: bool,
}

pub struct Index {
    pub generation: u64,
    pub prefixes: Vec<String>,
    pub features: BTreeMap<String, FeatureEntry>,
    commands: HashMap<String, CommandRoute>,
    non_prefixed: Vec<(String, CommandRoute)>,
    non_prefixed_by_first: HashMap<char, Vec<(String, CommandRoute)>>,
    hooks: HashMap<String, HookIndex>,
    init_features: Vec<String>,
    needs_keywords: bool,
    pub command_conflicts: Vec<String>,
    channels: HashMap<String, crate::config::ChannelPolicy>,
}

pub fn toml_to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(items) => Value::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Value::Object(
            table
                .iter()
                .map(|(k, v)| (k.clone(), toml_to_json(v)))
                .collect(),
        ),
    }
}

fn topic_prefix(pattern: &str) -> Option<String> {
    if pattern == "*" {
        return Some(String::new());
    }
    if let Some(prefix) = pattern.strip_suffix(".*") {
        return Some(format!("{prefix}."));
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return Some(prefix.to_string());
    }
    None
}

/// 越过微信/QQ 里 @ 机器人显示名与引用回复自带的前缀，返回真正的消息正文起点。
fn strip_leading_mentions(trimmed: &str) -> &str {
    if !trimmed.starts_with('@') {
        return trimmed;
    }
    let mut tail = trimmed.trim_start_matches('@').trim_start();
    for _ in 0..6 {
        if tail.is_empty() {
            return trimmed;
        }
        match tail.split_once(char::is_whitespace) {
            Some((_, next)) => tail = next.trim_start(),
            None => return trimmed,
        }
        if !tail.starts_with('@') {
            return tail;
        }
        tail = tail.trim_start_matches('@').trim_start();
    }
    trimmed
}

/// 返回文本命中全局指令前缀的字节长度；半角前缀同时接受同形全角写法。
fn prefix_match_len(text: &str, prefix: &str) -> Option<usize> {
    if prefix.is_empty() {
        return None;
    }
    if text.starts_with(prefix) {
        return Some(prefix.len());
    }
    // 中文输入法常把半角感叹号打成全角；命令行前缀也接受同形的全角写法。
    let wide: String = prefix
        .chars()
        .map(|c| {
            if ('!'..='~').contains(&c) {
                char::from_u32(c as u32 + 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect();
    (wide != prefix && text.starts_with(wide.as_str())).then_some(wide.len())
}

impl Index {
    pub fn build(instance: &Instance, state: &InstalledState, config: &HostConfig) -> Self {
        let mut features = BTreeMap::new();
        let mut commands: HashMap<String, CommandRoute> = HashMap::new();
        let mut non_prefixed: Vec<(String, CommandRoute)> = Vec::new();
        let mut hooks: HashMap<String, HookIndex> = HashMap::new();
        let mut init_features: Vec<String> = Vec::new();
        let mut command_conflicts = Vec::new();
        let mut needs_keywords = false;
        let mut route_order = 0usize;
        for pkg in state.packages.values() {
            let dir = instance.packages_dir().join(&pkg.id).join(&pkg.version);
            let manifest = Arc::new(pkg.manifest.clone());
            let feature_ids = manifest.feature_ids();
            let mut enabled_features = Vec::new();
            for feature in &feature_ids {
                let table = config.plugin_table(feature);
                let raw = toml_to_json(&toml::Value::Table(table));
                // 运行时容错：单个外观参数越界/失效只夹取或回退默认值并记 warning，
                // 不让整个 feature 因配置漂移被禁用。
                let report = normalize_config(&manifest.config, &raw);
                let enabled = config.plugin_enabled(feature) && report.ok;
                if enabled {
                    enabled_features.push(feature.clone());
                }
                features.insert(
                    feature.clone(),
                    FeatureEntry {
                        feature: feature.clone(),
                        package_id: pkg.id.clone(),
                        version: pkg.version.clone(),
                        manifest: manifest.clone(),
                        dir: dir.clone(),
                        enabled,
                        config: report.config.clone(),
                        config_errors: report
                            .errors
                            .iter()
                            .map(|e| format!("{}: {}", e.key, e.message))
                            .collect(),
                        config_warnings: report.warnings.clone(),
                    },
                );
            }
            let owner = enabled_features
                .first()
                .cloned()
                .or_else(|| feature_ids.first().cloned());
            let Some(owner) = owner else {
                continue;
            };
            let owner_enabled = enabled_features.iter().any(|f| f == &owner);
            for decl in &manifest.commands {
                let route = CommandRoute {
                    feature: owner.clone(),
                    decl: decl.clone(),
                };
                let mut names: Vec<String> = vec![decl.name.to_lowercase()];
                names.extend(decl.aliases.iter().map(|a| a.to_lowercase()));
                for key in names {
                    match commands.entry(key.clone()) {
                        std::collections::hash_map::Entry::Occupied(_) => {
                            command_conflicts.push(format!("{}: {} already owned", owner, key));
                        }
                        std::collections::hash_map::Entry::Vacant(slot) => {
                            if decl.prefix {
                                slot.insert(route.clone());
                            } else {
                                non_prefixed.push((key, route.clone()));
                            }
                        }
                    }
                }
            }
            if !owner_enabled {
                continue;
            }
            for decl in &manifest.subscriptions {
                if decl.hook == "init" && !init_features.contains(&owner) {
                    init_features.push(owner.clone());
                }
                let compiled = compile_route(
                    &owner,
                    manifest.rank,
                    route_order,
                    decl,
                    &mut needs_keywords,
                );
                route_order += 1;
                let compiled = Arc::new(compiled);
                let hook = hooks.entry(decl.hook.clone()).or_default();
                for pattern in &decl.topics {
                    if let Some(prefix) = topic_prefix(pattern) {
                        let slot = match hook.wildcards.iter_mut().find(|(p, _)| p == &prefix) {
                            Some((_, idx)) => idx,
                            None => {
                                hook.wildcards.push((prefix, TopicIndex::default()));
                                let last = hook.wildcards.len().saturating_sub(1);
                                &mut hook.wildcards[last].1
                            }
                        };
                        attach_route(slot, compiled.clone());
                    } else {
                        let slot = hook.exact.entry(pattern.clone()).or_default();
                        attach_route(slot, compiled.clone());
                    }
                }
            }
        }
        for hook in hooks.values_mut() {
            for idx in hook.exact.values_mut() {
                idx.finish();
            }
            for (_, idx) in hook.wildcards.iter_mut() {
                idx.finish();
            }
        }
        non_prefixed.sort_by(|a, b| {
            b.0.chars()
                .count()
                .cmp(&a.0.chars().count())
                .then(b.0.len().cmp(&a.0.len()))
                .then(a.0.cmp(&b.0))
        });
        let mut non_prefixed_by_first: HashMap<char, Vec<(String, CommandRoute)>> = HashMap::new();
        for (key, route) in &non_prefixed {
            if let Some(first) = key.chars().next() {
                non_prefixed_by_first
                    .entry(first)
                    .or_default()
                    .push((key.clone(), route.clone()));
            }
        }
        init_features.sort();
        Self {
            generation: state.generation,
            prefixes: config.command_prefix.clone(),
            features,
            commands,
            non_prefixed,
            non_prefixed_by_first,
            hooks,
            init_features,
            needs_keywords,
            command_conflicts,
            channels: config.channels.clone(),
        }
    }

    pub fn init_features(&self) -> &[String] {
        &self.init_features
    }

    fn parse_command_once(&self, trimmed: &str) -> Option<CommandMatch> {
        for prefix in &self.prefixes {
            let Some(matched_len) = prefix_match_len(trimmed, prefix) else {
                continue;
            };
            let rest = trimmed[matched_len..].trim_start();
            if rest.len() == trimmed.len() {
                continue;
            }
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let token = &rest[..end];
            if let Some(route) = self.commands.get(&token.to_lowercase()) {
                let args = rest[end..].trim_start();
                return Some(CommandMatch {
                    name: route.decl.name.clone(),
                    used: token.to_string(),
                    args: args.to_string(),
                    prefix: Some(prefix.clone()),
                    feature: route.feature.clone(),
                });
            }
        }
        if self.non_prefixed.is_empty() {
            return None;
        }
        let lowered = trimmed.to_lowercase();
        let first = lowered.chars().next()?;
        let bucket = self.non_prefixed_by_first.get(&first)?;
        for (key, route) in bucket {
            if lowered.starts_with(key.as_str()) {
                let rest = &lowered[key.len()..];
                if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                    let original_rest = trimmed.get(key.len()..).unwrap_or("");
                    return Some(CommandMatch {
                        name: route.decl.name.clone(),
                        used: key.clone(),
                        args: original_rest.trim_start().to_string(),
                        prefix: None,
                        feature: route.feature.clone(),
                    });
                }
            }
        }
        None
    }

    pub fn parse_command(&self, text: &str) -> Option<CommandMatch> {
        let trimmed = text.trim_start();
        if let Some(found) = self.parse_command_once(trimmed) {
            return Some(found);
        }
        // 微信里 @ 机器人后接指令（或引用回复自带的「@昵称 」）：逐段越过 @ 开头的显示名再试。
        let stripped = strip_leading_mentions(trimmed);
        if stripped != trimmed {
            return self.parse_command_once(stripped);
        }
        None
    }

    fn route_matches(
        &self,
        route: &CompiledRoute,
        facts: &EventFacts,
        command: Option<&CommandMatch>,
        lane: Option<&Value>,
    ) -> bool {
        let cond = &route.cond;
        if cond.groups_only && !facts.is_group {
            return false;
        }
        if cond.direct_only && facts.is_group {
            return false;
        }
        if cond.text_prefix_command && command.is_none() {
            return false;
        }
        // An empty command_prefix intentionally disables prefix gating. The
        // normal config validator keeps one prefix, but embedded instances and
        // transient config still follow the manifest contract here.
        if cond.prefix_required && !self.prefixes.is_empty() && !facts.has_prefix {
            return false;
        }
        if let Some(min) = cond.min_chars
            && facts.chars < min
        {
            return false;
        }
        if cond.links_only && !facts.has_link {
            return false;
        }
        if cond.reply_only && !facts.reply {
            return false;
        }
        if cond.mentions_self && !facts.mentions_self {
            return false;
        }
        if cond.media_mask != 0 && facts.media_mask & cond.media_mask == 0 {
            return false;
        }
        if !cond.platforms.is_empty() && !cond.platforms.iter().any(|p| p == &facts.platform) {
            return false;
        }
        if !cond.logins.is_empty() && !cond.logins.iter().any(|l| l == &facts.login_id) {
            return false;
        }
        if let Some(key) = &cond.config_groups_key
            && facts.is_group
        {
            let allowed =
                lane.and_then(|lane| lane.get(key))
                    .and_then(Value::as_array)
                    .map(|items| {
                        let group = facts.group_id.as_deref().unwrap_or("");
                        items.iter().filter_map(Value::as_str).any(|entry| {
                            entry == "*" || entry == group || entry == facts.channel_id
                        })
                    })
                    .unwrap_or(false);
            if !allowed {
                return false;
            }
        }
        if !cond.keywords_any.is_empty() || !cond.exclude_keywords.is_empty() {
            if let Some(lower) = &facts.lower_text {
                if !cond.keywords_any.is_empty()
                    && !cond
                        .keywords_any
                        .iter()
                        .any(|kw| lower.contains(kw.as_str()))
                {
                    return false;
                }
                if cond
                    .exclude_keywords
                    .iter()
                    .any(|kw| lower.contains(kw.as_str()))
                {
                    return false;
                }
            } else {
                return false;
            }
        }
        if let Some(policy) = self.channels.get(&route.feature)
            && !facts.scope_allows(policy)
        {
            return false;
        }
        true
    }

    fn collect_topic<'a>(
        &'a self,
        hook: &str,
        topic: &str,
        command: Option<&CommandMatch>,
        out: &mut Vec<&'a Arc<CompiledRoute>>,
    ) -> bool {
        let Some(hook_index) = self.hooks.get(hook) else {
            return false;
        };
        let mut found = false;
        if let Some(idx) = hook_index.exact.get(topic) {
            found = true;
            out.extend(idx.direct.iter());
            if let Some(command) = command
                && topic == "message.created"
                && let Some(list) = idx.command_owner.get(&command.feature)
            {
                out.extend(list.iter());
            }
        }
        for (prefix, idx) in &hook_index.wildcards {
            if topic.starts_with(prefix.as_str()) {
                found = true;
                out.extend(idx.direct.iter());
                if let Some(command) = command
                    && topic == "message.created"
                    && let Some(list) = idx.command_owner.get(&command.feature)
                {
                    out.extend(list.iter());
                }
            }
        }
        found
    }

    fn select(
        &self,
        hook: &str,
        facts: &EventFacts,
        command: Option<&CommandMatch>,
        event: &InboundEvent,
    ) -> Vec<Candidate> {
        let mut routes: Vec<&Arc<CompiledRoute>> = Vec::new();
        if !self.collect_topic(hook, &event.topic, command, &mut routes) {
            return Vec::new();
        }
        let mut matched: HashMap<&str, ((i32, u8, usize), bool)> = HashMap::new();
        let mut lane_cache: HashMap<&str, Option<&Value>> = HashMap::new();
        for route in routes {
            // command_only 路由只可能在 command_owner 桶里，collect_topic 已按归属挑选；
            // direct 策略里不会出现 command_only（attach_route 已分流）。
            let lane = if route.cond.config_groups_key.is_some() {
                *lane_cache
                    .entry(route.feature.as_str())
                    .or_insert_with(|| self.features.get(&route.feature).map(|entry| &entry.config))
            } else {
                None
            };
            if !self.route_matches(route, facts, command, lane) {
                continue;
            }
            let key = (route.priority, route.rank, route.order);
            let sync = !route.observe;
            match matched.get_mut(route.feature.as_str()) {
                Some((best, best_sync)) => {
                    if key < *best {
                        *best = key;
                    }
                    *best_sync |= sync;
                }
                None => {
                    matched.insert(route.feature.as_str(), (key, sync));
                }
            }
        }
        let mut ordered: Vec<(&str, (i32, u8, usize), bool)> = matched
            .into_iter()
            .map(|(feature, (key, sync))| (feature, key, sync))
            .collect();
        ordered.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(b.0)));
        ordered
            .into_iter()
            .map(|(feature, _, sync)| Candidate {
                feature: feature.to_string(),
                observe: !sync,
            })
            .collect()
    }

    /// 路由：返回按优先级、rank、功能名排序的候选，同一功能去重；同步命中优先于观察命中。
    pub fn candidates(
        &self,
        hook: &str,
        event: &InboundEvent,
        command: Option<&CommandMatch>,
    ) -> Vec<Candidate> {
        let facts = EventFacts::from_event(event, self);
        self.select(hook, &facts, command, event)
    }

    pub fn candidates_with(
        &self,
        hook: &str,
        facts: &EventFacts,
        event: &InboundEvent,
        command: Option<&CommandMatch>,
    ) -> Vec<Candidate> {
        self.select(hook, facts, command, event)
    }

    /// 供 sent 等通知型钩子使用：返回命中的功能（去重，按优先级）。
    pub fn hook_features(&self, hook: &str, topic: &str, event: &InboundEvent) -> Vec<String> {
        let facts = EventFacts::from_event(event, self);
        let mut routes: Vec<&Arc<CompiledRoute>> = Vec::new();
        if !self.collect_topic(hook, topic, None, &mut routes) {
            return Vec::new();
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        let mut matches: Vec<&Arc<CompiledRoute>> = Vec::new();
        for route in routes {
            let lane = if route.cond.config_groups_key.is_some() {
                self.features.get(&route.feature).map(|e| &e.config)
            } else {
                None
            };
            if self.route_matches(route, &facts, None, lane) {
                matches.push(route);
            }
        }
        matches.sort_by_key(|r| r.sort_key());
        for route in matches {
            if seen.insert(route.feature.clone()) {
                out.push(route.feature.clone());
            }
        }
        out
    }

    pub fn summary(&self) -> Value {
        let hooks: serde_json::Map<String, Value> = self
            .hooks
            .iter()
            .map(|(hook, idx)| {
                let direct: usize = idx.exact.values().map(|t| t.direct.len()).sum::<usize>()
                    + idx
                        .wildcards
                        .iter()
                        .map(|(_, t)| t.direct.len())
                        .sum::<usize>();
                let command: usize = idx
                    .exact
                    .values()
                    .map(|t| t.command_owner.values().map(Vec::len).sum::<usize>())
                    .sum::<usize>()
                    + idx
                        .wildcards
                        .iter()
                        .map(|(_, t)| t.command_owner.values().map(Vec::len).sum::<usize>())
                        .sum::<usize>();
                (
                    hook.clone(),
                    json!({
                        "topics": idx.exact.len(),
                        "wildcards": idx.wildcards.len(),
                        "direct_routes": direct,
                        "command_routes": command,
                    }),
                )
            })
            .collect();
        json!({
            "generation": self.generation,
            "prefix_commands": self.commands.len(),
            "non_prefixed_commands": self.non_prefixed.len(),
            "hooks": hooks,
            "init_features": self.init_features,
            "needs_keywords": self.needs_keywords,
        })
    }

    pub fn enabled_features(&self) -> Vec<FeatureEntry> {
        self.features
            .values()
            .filter(|f| f.enabled)
            .cloned()
            .collect()
    }
}

fn attach_route(idx: &mut TopicIndex, route: Arc<CompiledRoute>) {
    if route.command_only {
        idx.command_owner
            .entry(route.feature.clone())
            .or_default()
            .push(route);
    } else {
        idx.direct.push(route);
    }
}

fn compile_route(
    feature: &str,
    rank: u8,
    order: usize,
    decl: &SubscriptionDecl,
    needs_keywords: &mut bool,
) -> CompiledRoute {
    let f = &decl.filter;
    let mut media_mask = 0u8;
    for kind in &f.media_any {
        media_mask |= media_bit(kind);
    }
    let keywords_any: Vec<String> = f.keywords_any.iter().map(|k| k.to_lowercase()).collect();
    let exclude_keywords: Vec<String> = f
        .exclude_keywords
        .iter()
        .map(|k| k.to_lowercase())
        .collect();
    if !keywords_any.is_empty() || !exclude_keywords.is_empty() {
        *needs_keywords = true;
    }
    CompiledRoute {
        feature: feature.to_string(),
        order,
        priority: decl.priority,
        rank,
        observe: decl.observe,
        command_only: f.command_only,
        cond: Conditions {
            groups_only: f.groups_only,
            direct_only: f.direct_only,
            text_prefix_command: f.text_prefix_command,
            prefix_required: f.prefix_required,
            min_chars: f.min_chars,
            links_only: f.links_only,
            reply_only: f.reply_only,
            mentions_self: f.mentions_self,
            media_mask,
            keywords_any,
            exclude_keywords,
            platforms: f.platforms.clone(),
            logins: f.logins.clone(),
            config_groups_key: f.config_groups_key.clone(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(seg_type: &str, payload: &str) -> Value {
        json!({ "type": seg_type, "data": { "data": payload } })
    }

    #[test]
    fn card_segments_with_hidden_urls_count_as_links() {
        let mini = r#"{"app":"com.tencent.miniapp_01","meta":{"detail_1":{"qqdocurl":"https:\/\/b23.tv\/6VRU27s?share_source=qq"}}}"#;
        assert!(segment_card_has_link(&card("json", mini)));
        assert!(segment_card_has_link(&card(
            "lightapp",
            r#"{"meta":{"detail":{"jumpUrl":"https://www.bilibili.com/video/BV1GJ411x7h7"}}}"#
        )));
        assert!(segment_card_has_link(
            &json!({"type":"ark","data":{"content":"<msg url=\"https://b23.tv/abc\"/>"}})
        ));
        assert!(segment_card_has_link(
            &json!({"type":"xml","data":{"xml":"<msg><url>https://youtu.be/dQw4w9WgXcQ</url></msg>"}})
        ));
        assert!(!segment_card_has_link(&card(
            "json",
            r#"{"meta":{"detail_1":{"title":"没有链接的卡片"}}}"#
        )));
        assert!(segment_card_has_link(&card(
            "miniapp",
            r#"{"meta":{"detail_1":{"qqdocurl":"https:\/\/b23.tv\/abc"}}}"#
        )));
        assert!(segment_card_has_link(
            &json!({"type":"json","data":{"data":"{\"meta\":{\"detail_1\":{\"qqdocurl\":\"https://b23.tv/escaped\"}}}"}})
        ));
        assert!(segment_card_has_link(
            &json!({"type":"json","data":{"meta":{"news":{"jumpUrl":"https://example.org/post"}}}})
        ));
        assert!(!segment_card_has_link(
            &json!({"type":"text","data":{"text":"https://b23.tv/abc"}})
        ));
        assert!(!segment_card_has_link(
            &json!({"type":"at","data":{"id":"123"}})
        ));
    }

    #[test]
    fn prefix_required_gates_natural_language_routes_by_global_prefix() {
        let prefixes = vec!["!".to_string(), "#".to_string()];
        let make_index = |prefixes: Vec<String>| Index {
            generation: 0,
            prefixes,
            features: BTreeMap::new(),
            commands: HashMap::new(),
            non_prefixed: Vec::new(),
            non_prefixed_by_first: HashMap::new(),
            hooks: HashMap::new(),
            init_features: Vec::new(),
            needs_keywords: true,
            command_conflicts: Vec::new(),
            channels: HashMap::new(),
        };
        let index = make_index(prefixes.clone());
        let route = CompiledRoute {
            feature: "stats".into(),
            order: 0,
            priority: 50,
            rank: 40,
            observe: false,
            command_only: false,
            cond: Conditions {
                prefix_required: true,
                keywords_any: vec!["排行榜".into()],
                ..Default::default()
            },
        };
        let facts_for = |index: &Index, text: &str| {
            let event = InboundEvent {
                topic: "message.created".into(),
                event_id: "e1".into(),
                platform: "red".into(),
                adapter: "satori_qq".into(),
                login_id: String::new(),
                self_id: "1".into(),
                channel_id: "g1".into(),
                group_id: Some("g1".into()),
                user_id: "u1".into(),
                message_id: "m1".into(),
                text: text.into(),
                reply_to: None,
                segments: Value::Null,
                raw: json!({}),
                timestamp: 0,
                received_at: 0,
                is_self: false,
                manual_self: false,
                actor: None,
                call_chain: Vec::new(),
                skip_features: Vec::new(),
                session_id: String::new(),
                session_epoch: 0,
                sequence: 0,
                echo_of: None,
                late_session: false,
                user_official: false,
            };
            EventFacts::from_event(&event, index)
        };
        let matches = |text: &str| {
            let facts = facts_for(&index, text);
            index.route_matches(&route, &facts, None, None)
        };
        assert!(!matches("本群今日发言排行榜"), "无前缀自然语言不应唤醒");
        assert!(matches("!本群今日发言排行榜"), "全局前缀应放行");
        assert!(matches("！本群今日发言排行榜"), "全角同形前缀应放行");
        assert!(matches("#本群今日发言排行榜"), "第二个全局前缀应放行");
        assert!(
            matches("@知微 !本群今日发言排行榜"),
            "@ 机器人后的前缀应放行"
        );
        assert!(!matches("!今天天气不错"), "关键词不匹配不应唤醒");
        assert_eq!(prefix_match_len("!词云", "!"), Some(1));
        assert_eq!(prefix_match_len("  ！词云", "!"), None);

        let no_prefix = make_index(Vec::new());
        let facts = facts_for(&no_prefix, "本群今日发言排行榜");
        assert!(no_prefix.route_matches(&route, &facts, None, None));
    }
}
