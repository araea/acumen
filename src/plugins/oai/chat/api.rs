//! Satori 协议接口目录：把实现端声明的标准方法、内部动作与扩展能力收成一张表。
//!
//! 实现端不同版本提供的方法不一样：知弦与知言都在 `internal/capabilities` 里给出
//! `standard_methods`、`unsupported`、`actions` 与逐条的 `catalog`（名字、读写分类、
//! 参数说明、别名）。这里不自己维护第二份动作清单，只把实现端给的目录整理成统一的
//! [`Registry`]，供 `satori_context`、`satori_api` 与旧的 `action: capability` 共用。
//!
//! 旧实现端可能只有 `login.features` 或只有 `actions`，没有 `catalog`：这时按方法名
//! 补出保守的分类与参数提示，仍然允许调用，实际支持与否以实现端回执为准。

use serde_json::{Value, json};
use std::collections::HashSet;

/// 接口的读写分类。`Read` 不占动作额度、不改变外部状态；`Write` 会改状态；
/// `Manage` 落在群或别人头上，需要群管理授权。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Read,
    Write,
    Manage,
}

impl Kind {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read" | "只读" | "ro" => Some(Self::Read),
            "write" | "写" | "写入" => Some(Self::Write),
            "manage" | "管理" => Some(Self::Manage),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Manage => "manage",
        }
    }
}

/// 目录里的一条接口。
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub name: String,
    /// 标准 Satori 方法（带点，如 `message.create`）走 `/v1/{name}`；
    /// 内部动作（如 `message_search`）走 `/v1/internal/{name}`。
    pub standard: bool,
    pub kind: Kind,
    pub params: String,
    pub note: String,
    pub aliases: Vec<String>,
}

impl Entry {
    /// 发到实现端时用的完整方法名。
    pub(crate) fn wire(&self) -> String {
        if self.standard {
            self.name.clone()
        } else {
            format!("internal/{}", self.name)
        }
    }
}

/// 实现端此刻声明的一份接口目录。
#[derive(Debug, Clone, Default)]
pub(crate) struct Registry {
    pub adapter: String,
    pub version: String,
    pub platform: String,
    pub entries: Vec<Entry>,
    pub removed: Value,
    pub unsupported: Vec<String>,
    pub standard: Vec<String>,
    pub features: Vec<String>,
}

impl Registry {
    /// 从 `login.get` 与 `internal/capabilities` 的回包搭出目录。
    pub(crate) fn build(login: Option<&Value>, capabilities: Option<&Value>) -> Self {
        let mut registry = Self {
            removed: capabilities
                .and_then(|value| value.get("removed"))
                .cloned()
                .unwrap_or(Value::Null),
            ..Self::default()
        };
        if let Some(login) = login {
            registry.adapter = login
                .get("adapter")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            registry.platform = login
                .get("platform")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            registry.features = string_list(login.get("features"));
        }
        let mut catalog_seen = HashSet::new();
        if let Some(cap) = capabilities {
            if registry.adapter.is_empty() {
                registry.adapter = cap
                    .get("adapter")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
            }
            registry.platform = if registry.platform.is_empty() {
                cap.get("platform")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            } else {
                registry.platform.clone()
            };
            registry.version = cap
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            registry.unsupported = string_list(cap.get("unsupported"));
            registry.standard = string_list(cap.get("standard_methods"));

            if let Some(catalog) = cap.get("catalog").and_then(Value::as_array) {
                for row in catalog {
                    let Some(name) = row.get("name").and_then(Value::as_str).filter(|name| !name.is_empty())
                    else {
                        continue;
                    };
                    let kind = row
                        .get("kind")
                        .and_then(Value::as_str)
                        .and_then(Kind::parse)
                        .unwrap_or_else(|| classify(name));
                    let standard = name.contains('.');
                    let aliases = string_list(row.get("aliases"));
                    registry.entries.push(Entry {
                        name: name.to_string(),
                        standard,
                        kind,
                        params: row.get("params").and_then(Value::as_str).unwrap_or("").to_string(),
                        note: row.get("note").and_then(Value::as_str).unwrap_or("").to_string(),
                        aliases,
                    });
                    catalog_seen.insert(name.to_ascii_lowercase());
                }
            }

            // 没有 catalog 的实现端只有 actions / params / read_actions / write_actions。
            let params = cap.get("params");
            let read = name_set(cap.get("read_actions"));
            for name in string_list(cap.get("actions")) {
                if catalog_seen.contains(&name.to_ascii_lowercase()) {
                    continue;
                }
                let kind = if read.contains(&name) {
                    Kind::Read
                } else {
                    classify_internal(&name)
                };
                let hint = params
                    .and_then(|map| map.get(&name))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                registry.entries.push(Entry {
                    name: name.clone(),
                    standard: false,
                    kind,
                    params: hint,
                    note: "实现端扩展动作".to_string(),
                    aliases: Vec::new(),
                });
                catalog_seen.insert(name.to_ascii_lowercase());
            }
        }

        // 标准方法：以实现端声明的清单为准；catalog 里已经有的不重复加。
        let mut standard_names = registry.standard.clone();
        for name in &registry.features {
            if !standard_names.iter().any(|seen| seen == name) {
                standard_names.push(name.clone());
            }
        }
        for name in &standard_names {
            if catalog_seen.contains(&name.to_ascii_lowercase()) || registry.unsupported.contains(name) {
                continue;
            }
            registry.entries.push(Entry {
                name: name.clone(),
                standard: true,
                kind: classify(name),
                params: standard_params_hint(name).to_string(),
                note: "标准 Satori 方法".to_string(),
                aliases: Vec::new(),
            });
            catalog_seen.insert(name.to_ascii_lowercase());
        }
        if registry.standard.is_empty() {
            registry.standard = standard_names;
        }
        registry
    }

    /// 按名字、别名找一条；带不带 `internal/` 前缀都认。
    pub(crate) fn find(&self, raw: &str) -> Option<&Entry> {
        let raw = raw.trim();
        let name = raw.strip_prefix("internal/").unwrap_or(raw);
        self.entries.iter().find(|entry| {
            entry.name.eq_ignore_ascii_case(name)
                || entry
                    .aliases
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(name))
        })
    }

    /// 被实现端标成移除的能力原因。
    pub(crate) fn removed_reason(&self, raw: &str) -> Option<String> {
        let name = raw.trim().strip_prefix("internal/").unwrap_or(raw.trim());
        self.removed
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    /// 这个实现端是否声明过某个标准方法（没有清单时不拦）。
    pub(crate) fn declares_standard(&self, name: &str) -> bool {
        let names: Vec<&str> = if !self.standard.is_empty() {
            self.standard.iter().map(String::as_str).collect()
        } else {
            self.features.iter().map(String::as_str).collect()
        };
        names.is_empty() || names.iter().any(|known| known.eq_ignore_ascii_case(name))
    }

    /// 目录清单：无关键词时只给名字（按分类分组），有关键词时连参数说明一起给。
    pub(crate) fn index(&self, kind: Option<Kind>, keyword: &str, limit: usize) -> Value {
        let rows: usize = limit.clamp(1, 60);
        let words: Vec<String> = keyword
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .filter(|word| !word.is_empty())
            .collect();
        if words.is_empty() {
            let mut names = serde_json::Map::new();
            for entry in &self.entries {
                if kind.is_some_and(|wanted| wanted != entry.kind) {
                    continue;
                }
                let list = names
                    .entry(entry.kind.as_str().to_string())
                    .or_insert_with(|| json!([]));
                if let Some(list) = list.as_array_mut() {
                    list.push(json!(entry.name));
                }
            }
            return json!({
                "adapter": self.adapter,
                "version": self.version,
                "platform": self.platform,
                "count": self.entries.len(),
                "unsupported": self.unsupported,
                "names": names,
                "note": "要某一类别的参数说明，带上 keyword（如 message、群文件、remark、title）再查一次；\
                         也可以直接 action=call 传 method 与 params。read 不占额度，write / manage 会占动作额度。",
            });
        }
        let mut hits: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|entry| kind.is_none_or(|wanted| wanted == entry.kind))
            .filter(|entry| {
                let hay = format!(
                    "{} {} {} {} {}",
                    entry.name,
                    entry.kind.as_str(),
                    entry.params,
                    entry.note,
                    entry.aliases.join(" ")
                )
                .to_ascii_lowercase();
                words.iter().any(|word| hay.contains(word))
            })
            .collect();
        hits.sort_by_key(|entry| entry.name.to_lowercase());
        let matched = hits.len();
        let shown: Vec<Value> = hits
            .into_iter()
            .take(rows)
            .map(|entry| {
                let mut row = json!({
                    "name": entry.name,
                    "kind": entry.kind.as_str(),
                    "params": entry.params,
                    "note": entry.note,
                });
                if !entry.aliases.is_empty() {
                    row["aliases"] = json!(entry.aliases);
                }
                row
            })
            .collect();
        json!({
            "adapter": self.adapter,
            "version": self.version,
            "matched": matched,
            "catalog": shown,
            "note": "照 name 与 params 调 satori_api 的 action=call；标准方法带点（message.list），\
                     内部动作不带点（message_search），两者都接受。",
        })
    }

    /// 塞进 `satori_context` 的紧凑目录：只有名字，按读写分类。返回一段不大的名单，
    /// 让模型知道实现端此刻到底提供哪些接口，而不用把两万字的参数说明全背上。
    pub(crate) fn compact_index(&self) -> Value {
        let mut names = serde_json::Map::new();
        for entry in &self.entries {
            let list = names
                .entry(entry.kind.as_str().to_string())
                .or_insert_with(|| json!([]));
            if let Some(list) = list.as_array_mut() {
                list.push(json!(entry.name));
            }
        }
        json!({
            "standard_methods": self.standard,
            "unsupported": self.unsupported,
            "names": names,
            "note": "完整参数说明用 satori_api 的 action=list 加 keyword 查",
        })
    }
}

/// 标准方法的保守分类。实现端有 catalog 时以 catalog 为准，这里只在没有目录时兜底。
pub(crate) fn classify(name: &str) -> Kind {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "login.get"
            | "message.get"
            | "message.list"
            | "channel.get"
            | "channel.list"
            | "guild.get"
            | "guild.list"
            | "guild.member.get"
            | "guild.member.list"
            | "guild.role.list"
            | "guild.member.role.list"
            | "user.get"
            | "friend.list"
            | "reaction.list"
    ) || lower.ends_with(".get")
        || lower.ends_with(".list")
    {
        return Kind::Read;
    }
    if lower.starts_with("internal/") {
        return classify_internal(lower.trim_start_matches("internal/"));
    }
    match lower.as_str() {
        "message.create"
        | "message.delete"
        | "user.channel.create"
        | "friend.approve"
        | "guild.approve"
        | "guild.member.approve"
        | "reaction.create"
        | "reaction.delete"
        | "upload.create" => Kind::Write,
        _ if lower.contains("kick")
            || lower.contains("mute")
            || lower.contains("delete")
            || lower.contains("update")
            || lower.contains("create")
            || lower.contains("set")
            || lower.contains("unset")
            || lower.starts_with("webhook.")
            || lower.starts_with("meta.webhook.") =>
        {
            Kind::Manage
        }
        _ => Kind::Manage,
    }
}

pub(crate) fn classify_internal(name: &str) -> Kind {
    let lower = name.to_ascii_lowercase();
    // 微信扩展路由带点（message.search / message.context），知弦的核心动作带下划线；
    // 分类时统一成下划线口径。
    let normalized = lower.replace('.', "_");
    const READ: &[&str] = &[
        "get_forward",
        "reaction_summary",
        "title_display",
        "title_list",
        "honor_display",
        "chat_screenshot",
        "message_search",
        "message_context",
        "voice_to_text",
        "request_list",
        "search_probe",
        "status",
        "version",
        "capabilities",
        "compat",
        "selftest",
        "stealth",
        "message_abstract",
        "image_ocr",
        "ocr_data",
        "ocr_by_aio",
        "group_detail",
        "group_essence_list",
        "group_essence_latest",
        "group_essence_cached",
        "group_bulletin_get",
        "group_file_count",
        "group_file_list",
        "group_file_get",
        "group_file_search",
        "group_file_download",
        "group_honor",
        "group_honors",
        "group_join_info",
        "group_join_link",
        "group_identity_list",
        "group_member_level",
        "group_member_card",
        "group_profile_card",
        "group_remark",
        "group_shut_up_list",
        "user_detail",
        "user_detail_by_uin",
        "user_simple_info",
        "user_info",
        "friend_remark_get",
        "fav_emoji_list",
        "custom_face_list",
        "online_file_list",
        "temp_chat_info",
        "at_all_quota",
        "help",
        "conversation_list",
        "message_search",
        "message_context",
        "contact_search",
        "request_list",
        "guild_announcement",
    ];
    if READ.contains(&normalized.as_str()) || normalized.ends_with("_list") || normalized.ends_with("_get") {
        return Kind::Read;
    }
    const MANAGE: &[&str] = &[
        "essence",
        "special_title",
        "invite",
        "group_file_delete",
        "group_file_rename",
        "group_file_move",
        "group_file_folder_delete",
        "group_file_folder_rename",
        "group_bulletin_publish",
        "group_bulletin_delete",
        "group_quit",
        "group_join_noverify",
        "online_file_refuse",
        "group_file_trans",
        "group_kick",
        "group_mute",
        "group_transfer",
        "group_destroy",
        "group_settings",
        "group_msg_mask",
        "group_remark",
        "restart",
        "clean_cache",
    ];
    if MANAGE.contains(&normalized.as_str()) {
        return Kind::Manage;
    }
    Kind::Write
}

fn standard_params_hint(name: &str) -> &'static str {
    match name {
        "login.get" => "无参数",
        "message.create" => "channel_id, content",
        "message.get" => "channel_id, message_id",
        "message.list" => "channel_id, next?, limit?, order?",
        "message.delete" => "channel_id, message_id",
        "channel.get" => "channel_id",
        "channel.list" => "guild_id, next?",
        "channel.mute" => "channel_id, duration（毫秒；0 解除）",
        "channel.update" => "channel_id, name?",
        "guild.get" => "guild_id",
        "guild.list" => "next?",
        "guild.member.get" => "guild_id, user_id",
        "guild.member.list" => "guild_id, next?, limit?",
        "guild.member.kick" => "guild_id, user_id, permanent?",
        "guild.member.mute" => "guild_id, user_id, duration（毫秒）",
        "guild.member.role.set" | "guild.member.role.unset" => "guild_id, user_id, role_id",
        "guild.member.role.list" => "guild_id, user_id",
        "guild.role.list" => "guild_id, next?",
        "reaction.create" | "reaction.delete" => "channel_id, message_id, emoji_id",
        "reaction.list" => "channel_id, message_id, emoji_id?, next?",
        "user.get" => "user_id",
        "friend.list" => "next?",
        "friend.delete" => "user_id",
        "friend.approve" => "message_id, approve",
        "guild.approve" | "guild.member.approve" => "message_id, approve, comment?",
        "upload.create" => "multipart；在 satori_api 里传 path + name?",
        "user.channel.create" => "user_id, guild_id?",
        _ => "",
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn name_set(value: Option<&Value>) -> HashSet<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => HashSet::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Registry {
        Registry::build(
            Some(&json!({"adapter": "satori-qq", "platform": "red", "features": ["message.get", "message.create", "login.get"]})),
            Some(&json!({
                "version": "0.60.0",
                "standard_methods": ["login.get", "message.get", "message.create", "message.list"],
                "unsupported": ["message.update"],
                "actions": ["message_search", "group_remark"],
                "read_actions": {"message_search": true},
                "write_actions": {"group_remark": true},
                "params": {"message_search": "keyword, channel_id?", "group_remark": "guild_id, remark"},
                "catalog": [
                    {"name":"message.list","kind":"read","params":"channel_id, limit","note":"标准 Satori 方法","aliases":[]},
                    {"name":"message.create","kind":"write","params":"channel_id, content","note":"发消息","aliases":[]},
                    {"name":"message_search","kind":"read","params":"keyword, channel_id?","note":"全库检索","aliases":[]},
                    {"name":"group_remark","kind":"manage","params":"guild_id, remark","note":"改群备注","aliases":["set_group_remark"]}
                ],
                "removed": {"group_overview": "0.17.0 起移除"}
            })),
        )
    }

    #[test]
    fn catalog_is_authoritative_and_aliases_resolve() {
        let registry = sample();
        assert_eq!(registry.find("group_remark").unwrap().kind, Kind::Manage);
        assert_eq!(registry.find("set_group_remark").unwrap().name, "group_remark");
        assert_eq!(registry.find("internal/message_search").unwrap().wire(), "internal/message_search");
        assert_eq!(registry.find("message.list").unwrap().wire(), "message.list");
        assert_eq!(registry.find("message_search").unwrap().kind, Kind::Read);
        assert!(registry.find("no_such").is_none());
        assert_eq!(registry.removed_reason("group_overview").as_deref(), Some("0.17.0 起移除"));
    }

    #[test]
    fn standard_methods_fill_missing_catalog_rows_and_classify() {
        let registry = sample();
        let list = registry.find("message.list").unwrap();
        assert_eq!(list.kind, Kind::Read);
        // catalog 里没有 message.get，按实现端声明的 standard_methods 补上。
        let get = registry.find("message.get").expect("标准方法应补入目录");
        assert!(get.standard);
        assert_eq!(get.kind, Kind::Read);
        // 实现端没有声明的标准方法不应凭外观放进来。
        assert!(registry.find("message.delete").is_none());
        assert!(registry.declares_standard("message.create"));
        assert!(!registry.declares_standard("message.update"));
    }

    #[test]
    fn index_groups_and_searches_params() {
        let registry = sample();
        let all = registry.index(None, "", 30);
        assert!(all["names"]["read"].as_array().unwrap().iter().any(|v| v == "message.list"));
        let found = registry.index(None, "remark", 30);
        assert_eq!(found["matched"], 1);
        assert_eq!(found["catalog"][0]["name"], "group_remark");
        let only_manage = registry.index(Some(Kind::Manage), "", 30);
        assert!(only_manage["names"].get("read").is_none());
        assert!(only_manage["names"]["manage"].as_array().unwrap().iter().any(|v| v == "group_remark"));
    }

    #[test]
    fn fallback_without_catalog_still_lists_actions_and_features() {
        let registry = Registry::build(
            Some(&json!({"features": ["message.get", "message.create"]})),
            Some(&json!({"actions": ["message_search", "message.search", "conversation.list"]})),
        );
        assert_eq!(registry.find("message_search").unwrap().kind, Kind::Read);
        assert_eq!(registry.find("message.search").unwrap().kind, Kind::Read);
        assert_eq!(registry.find("message.search").unwrap().wire(), "internal/message.search");
        assert_eq!(registry.find("conversation.list").unwrap().kind, Kind::Read);
        assert_eq!(registry.find("message.get").unwrap().kind, Kind::Read);
        assert_eq!(registry.find("message.create").unwrap().kind, Kind::Write);
    }
}
