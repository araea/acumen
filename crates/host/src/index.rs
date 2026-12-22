use crate::config::HostConfig;
use crate::event::InboundEvent;
use crate::instance::Instance;
use crate::pkg::InstalledState;
use acumen_proto::{validate_config, Manifest, SubscriptionDecl};
use serde_json::Value;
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
}

#[derive(Debug, Clone)]
struct CommandRoute {
    feature: String,
    decl: acumen_proto::CommandDecl,
}

#[derive(Debug, Clone)]
struct SubRoute {
    feature: String,
    decl: SubscriptionDecl,
    rank: u8,
}

#[derive(Debug, Clone)]
pub struct CommandMatch {
    pub name: String,
    pub used: String,
    pub args: String,
    pub prefix: Option<String>,
    pub feature: String,
}

pub struct Index {
    pub generation: u64,
    pub prefixes: Vec<String>,
    pub features: BTreeMap<String, FeatureEntry>,
    commands: HashMap<String, CommandRoute>,
    non_prefixed: Vec<(String, CommandRoute)>,
    subs: Vec<SubRoute>,
    pub command_conflicts: Vec<String>,
    channels: HashMap<String, crate::config::ChannelPolicy>,
}

pub fn toml_to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f).map(Value::Number).unwrap_or(Value::Null),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(d) => Value::String(d.to_string()),
        toml::Value::Array(items) => Value::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Value::Object(table.iter().map(|(k, v)| (k.clone(), toml_to_json(v))).collect()),
    }
}

impl Index {
    pub fn build(instance: &Instance, state: &InstalledState, config: &HostConfig) -> Self {
        let mut features = BTreeMap::new();
        let mut commands: HashMap<String, CommandRoute> = HashMap::new();
        let mut non_prefixed: Vec<(String, CommandRoute)> = Vec::new();
        let mut subs: Vec<SubRoute> = Vec::new();
        let mut command_conflicts = Vec::new();
        for pkg in state.packages.values() {
            let dir = instance.packages_dir().join(&pkg.id).join(&pkg.version);
            let manifest = Arc::new(pkg.manifest.clone());
            let feature_ids = manifest.feature_ids();
            let mut enabled_features = Vec::new();
            for feature in &feature_ids {
                let table = config.plugin_table(feature);
                let raw = toml_to_json(&toml::Value::Table(table));
                let report = validate_config(&manifest.config, &raw);
                let enabled = config.plugin_enabled(feature) && report.ok;
                if enabled {
                    enabled_features.push(feature.clone());
                }
                features.insert(feature.clone(), FeatureEntry {
                    feature: feature.clone(),
                    package_id: pkg.id.clone(),
                    version: pkg.version.clone(),
                    manifest: manifest.clone(),
                    dir: dir.clone(),
                    enabled,
                    config: report.config.clone(),
                    config_errors: report.errors.iter().map(|e| format!("{}: {}", e.key, e.message)).collect(),
                });
            }
            let owner = enabled_features.first().cloned().or_else(|| feature_ids.first().cloned());
            if let Some(owner) = owner {
                for decl in &manifest.commands {
                    let route = CommandRoute { feature: owner.clone(), decl: decl.clone() };
                    let mut names: Vec<String> = vec![decl.name.to_lowercase()];
                    names.extend(decl.aliases.iter().map(|a| a.to_lowercase()));
                    for key in names {
                        if commands.contains_key(&key) {
                            command_conflicts.push(format!("{}: {} already owned", owner, key));
                        } else if decl.prefix {
                            commands.insert(key, route.clone());
                        } else {
                            non_prefixed.push((key, route.clone()));
                        }
                    }
                }
                for decl in &manifest.subscriptions {
                    subs.push(SubRoute { feature: owner.clone(), decl: decl.clone(), rank: manifest.rank });
                }
            }
        }
        non_prefixed.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        subs.sort_by(|a, b| a.decl.priority.cmp(&b.decl.priority).then(a.rank.cmp(&b.rank)).then(a.feature.cmp(&b.feature)));
        Self {
            generation: state.generation,
            prefixes: config.command_prefix.clone(),
            features,
            commands,
            non_prefixed,
            subs,
            command_conflicts,
            channels: config.channels.clone(),
        }
    }
}

impl Index {
    pub fn parse_command(&self, text: &str) -> Option<CommandMatch> {
        let trimmed = text.trim_start();
        for prefix in &self.prefixes {
            if prefix.is_empty() || !trimmed.starts_with(prefix.as_str()) {
                continue;
            }
            let rest = trimmed[prefix.len()..].trim_start();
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
        for (key, route) in &self.non_prefixed {
            if trimmed.starts_with(key.as_str()) {
                let rest = &trimmed[key.len()..];
                if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                    return Some(CommandMatch {
                        name: route.decl.name.clone(),
                        used: key.clone(),
                        args: rest.trim_start().to_string(),
                        prefix: None,
                        feature: route.feature.clone(),
                    });
                }
            }
        }
        None
    }

    fn topic_matches(pattern: &str, topic: &str) -> bool {
        pattern == "*"
            || pattern == topic
            || (pattern.ends_with(".*") && topic.starts_with(&pattern[..pattern.len() - 1]))
            || (pattern.ends_with('*') && topic.starts_with(&pattern[..pattern.len() - 1]))
    }

    pub fn scope_allows(&self, feature: &str, event: &InboundEvent) -> bool {
        let Some(policy) = self.channels.get(feature) else {
            return true;
        };
        let ids = event.scope_ids();
        if event.is_group() {
            policy.allows_any(ids.iter().map(String::as_str))
        } else {
            !ids.iter().any(|id| policy.black.iter().any(|b| b == id))
        }
    }

    pub fn candidates(&self, hook: &str, event: &InboundEvent, command: Option<&CommandMatch>) -> Vec<FeatureEntry> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for sub in &self.subs {
            if sub.decl.hook != hook {
                continue;
            }
            if !sub.decl.topics.iter().any(|t| Self::topic_matches(t, &event.topic)) {
                continue;
            }
            let Some(entry) = self.features.get(&sub.feature) else {
                continue;
            };
            if !entry.enabled || seen.contains(&sub.feature) {
                continue;
            }
            if !self.scope_allows(&sub.feature, event) {
                continue;
            }
            let has_commands = !entry.manifest.commands.is_empty();
            if event.topic.starts_with("message.") && has_commands {
                match command {
                    Some(cmd) if cmd.feature == sub.feature => {}
                    _ => continue,
                }
            }
            let filter = &sub.decl.filter;
            if filter.groups_only && !event.is_group() {
                continue;
            }
            if filter.direct_only && event.is_group() {
                continue;
            }
            if let Some(min) = filter.min_chars {
                if event.text.chars().count() < min {
                    continue;
                }
            }
            if filter.links_only && !event.has_link() {
                continue;
            }
            if filter.text_prefix_command && command.is_none() {
                continue;
            }
            seen.insert(sub.feature.clone());
            out.push(entry.clone());
        }
        out
    }

    pub fn enabled_features(&self) -> Vec<FeatureEntry> {
        self.features.values().filter(|f| f.enabled).cloned().collect()
    }
}
