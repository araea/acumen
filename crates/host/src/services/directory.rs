use super::*;
use acumen_contract::Capability;

pub(crate) fn platform_info(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "satori_read")?;
    let _grant = require_grant(app, worker, &params)?;
    let catalog = app.platform_catalog();
    Ok(json!({"platforms": catalog.profiles()}))
}

pub(crate) fn avatar_url(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "satori_read")?;
    let grant = require_grant(app, worker, &params)?;
    let platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&grant.platform);
    let user_id = params
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let known = params
        .get("known_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let catalog = app.platform_catalog();
    let url = catalog
        .profile(platform)
        .and_then(|p| p.avatar_url(user_id, known));
    Ok(json!({"url": url, "platform": catalog.canonical_or_lower(platform)}))
}

pub(crate) fn satori_logins(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "satori_read")?;
    let _grant = require_grant(app, worker, &params)?;
    let connections: Vec<Value> = app.satori.connections().into_iter().map(|c| json!({
        "login_id": c.login_id, "platform": c.platform, "adapter": c.adapter, "self_id": c.self_id,
        "online": c.online, "events_live": c.events_live,
        "connected_at": c.connected_at, "last_pong": c.last_pong,
        "session_id": c.session_id, "session_epoch": c.session_epoch,
        "platform_profile": c.platform_profile,
        "capabilities": c.capability.as_ref().map(|cap| {
            let mut value = serde_json::to_value(cap).unwrap_or(Value::Null);
            if let Some(obj) = value.as_object_mut() {
                obj.remove("platform_extension");
            }
            value
        }),
        "capabilities_stale": c.capabilities_stale,
    })).collect();
    Ok(json!({"connections": connections}))
}

pub(crate) async fn directory_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "satori_read")?;
    let grant = require_grant(app, worker, &params)?;
    let action = params.get("action").and_then(Value::as_str).unwrap_or("");
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_plat = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_adapter = params.get("adapter").and_then(Value::as_str).unwrap_or("");

    // 显式指定账号/平台时走对应连接（QQ 与微信均可），未指定时保持原有微信优先逻辑兼容旧调用
    let selected: Option<String> = if let Some(l) = req_login {
        let conn = app
            .satori
            .lookup_connection(l)
            .ok_or_else(|| ProtoError::new("not_connected", format!("login {l} not connected")))?;
        Some(conn.login_id.clone())
    } else if let Some(p) = req_plat {
        let conn = app
            .satori
            .resolve_connection(p, req_adapter, "")
            .map_err(|(code, msg)| ProtoError::new(code, msg))?;
        Some(conn.login_id.clone())
    } else if !grant.login_id.is_empty() {
        // 未显式指定时只绑定当前授权账号，不在多个账号间兜底。
        Some(grant.login_id.clone())
    } else {
        None
    };

    if action == "groups" || action == "guilds" || action == "friends" {
        let login = selected.ok_or_else(|| {
            ProtoError::new(
                "target_platform_required",
                "directory query requires explicit login_id/platform",
            )
        })?;
        let method = if action == "friends" {
            "friend.list"
        } else {
            "guild.list"
        };
        let mut body = json!({"limit": params.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 100)});
        if let Some(next) = params
            .get("next")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            body["next"] = json!(next);
        }
        return match app.satori.call_api(&login, method, body).await {
            Ok(value) => Ok(value),
            Err(error) => Err(ProtoError::new(
                if error.ambiguous {
                    "action_unknown"
                } else {
                    "action_failed"
                },
                error.message,
            )),
        };
    }

    let (method, body) = match action {
        "contacts" => {
            let query = params
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if query.is_empty() {
                ("friend.list", json!({"limit": 100}))
            } else {
                ("internal/contact.search", json!({"query": query}))
            }
        }
        "recent" => ("internal/conversation.list", json!({})),
        "members" => {
            let group = params
                .get("group")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if group.is_empty() {
                return Err(ProtoError::new("bad_params", "group required"));
            }
            let mut body = json!({"guild_id": group});
            if let Some(next) = params
                .get("next")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                body["next"] = json!(next);
            }
            ("guild.member.list", body)
        }
        other => {
            return Err(ProtoError::new(
                "bad_params",
                format!("unknown directory action {other}"),
            ));
        }
    };
    let login_id = selected.ok_or_else(|| {
        ProtoError::new(
            "target_platform_required",
            "directory query requires explicit login_id/platform",
        )
    })?;
    match app.satori.call_api(&login_id, method, body).await {
        Ok(value) => {
            // contacts 对 QQ/空搜索用 friend.list，若带 query 在这里做一次名称过滤；contact.search 失败时回退 friend.list
            Ok(value)
        }
        Err(error) => {
            if action == "contacts" && method == "internal/contact.search" {
                let fallback = app
                    .satori
                    .call_api(&login_id, "friend.list", json!({"limit": 100}))
                    .await;
                if let Ok(v) = fallback {
                    return Ok(v);
                }
            }
            Err(ProtoError::new(
                if error.ambiguous {
                    "action_unknown"
                } else {
                    "action_failed"
                },
                error.message,
            ))
        }
    }
}

pub(crate) async fn member_list(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "member_read")?;
    let grant = require_grant(app, worker, &params)?;
    let group_id = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| grant.group_id.clone())
        .ok_or_else(|| ProtoError::new("bad_params", "group_id required"))?;
    let allowed = grant.group_id.as_deref() == Some(group_id.as_str())
        || grant.allowed_targets.iter().any(|t| t == &group_id)
        || worker.manifest.requires_permission("broadcast");
    if !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "member list outside grant group",
        ));
    }
    let mut body = json!({"guild_id": group_id});
    if let Some(next) = params
        .get("next")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        body["next"] = json!(next);
    }
    if params.get("refresh").and_then(Value::as_bool) == Some(true) {
        body["refresh"] = json!(true);
    }
    match app
        .satori
        .call_api(&grant.login_id, "guild.member.list", body)
        .await
    {
        Ok(value) => {
            let data = value
                .get("data")
                .and_then(Value::as_array)
                .cloned()
                .or_else(|| value.as_array().cloned())
                .unwrap_or_default();
            let next = value
                .get("next")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Ok(json!({"data": data, "next": next, "raw": value}))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

pub(crate) async fn member_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "member_read")?;
    let grant = require_grant(app, worker, &params)?;
    let group_id = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| grant.group_id.clone())
        .ok_or_else(|| ProtoError::new("bad_params", "group_id required"))?;
    let allowed = grant.group_id.as_deref() == Some(group_id.as_str())
        || grant.allowed_targets.iter().any(|t| t == &group_id)
        || worker.manifest.requires_permission("broadcast");
    if !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "member lookup outside grant group",
        ));
    }
    let user_id = params
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "user_id required"))?;
    match app
        .satori
        .call_api(
            &grant.login_id,
            "guild.member.get",
            json!({"guild_id": group_id, "user_id": user_id}),
        )
        .await
    {
        Ok(value) => Ok(json!({"member": value})),
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

/// 把智能体/插件发起的 Satori 调用转发给当前账号的实现端。
///
/// 读方法只要求 satori_read；写与管理方法要求 group_action。参数里的群/频道必须落在
/// 本次调用授权范围内，跨账号或跨群要求 broadcast。未知方法一律拒绝，避免把宿主变成
/// 任意协议跳板。
pub(crate) async fn satori_api(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let grant = require_grant(app, worker, &params)?;
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "method required"))?;
    let args = params.get("params").cloned().unwrap_or_else(|| json!({}));
    if !args.is_object() {
        return Err(ProtoError::new("bad_params", "params must be an object"));
    }
    let broadcast = worker.manifest.requires_permission("broadcast")
        && params.get("scope").and_then(Value::as_str) != Some("grant");
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_adapter = params.get("adapter").and_then(Value::as_str).unwrap_or("");
    let login_id = if let Some(login) = req_login {
        let conn = app.satori.lookup_connection(login).ok_or_else(|| {
            ProtoError::new("not_connected", format!("login {login} not connected"))
        })?;
        if !broadcast && !grant.login_id.is_empty() && conn.login_id != grant.login_id {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "satori_api login outside grant",
            ));
        }
        conn.login_id.clone()
    } else if let Some(platform) = req_platform {
        let conn = app
            .satori
            .resolve_connection(platform, req_adapter, "")
            .map_err(|(code, message)| ProtoError::new(code, message))?;
        if !broadcast && !grant.login_id.is_empty() && conn.login_id != grant.login_id {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "satori_api platform outside grant",
            ));
        }
        conn.login_id.clone()
    } else {
        if grant.login_id.is_empty() {
            return Err(ProtoError::new(
                "bad_params",
                "satori_api needs login context",
            ));
        }
        grant.login_id.clone()
    };
    let cap = app.satori.capability(&login_id);
    let resolved = resolve_satori_method(cap.as_ref(), method, &args)?;
    if resolved.class == "read" {
        require_perm(worker, "satori_read")?;
    } else {
        require_perm(worker, "group_action")?;
    }
    // 授权范围：显式给出的群/频道必须落在当前会话、授权目标或 broadcast 内。
    let allowed_gid = |gid: &str| -> bool {
        broadcast
            || grant.group_id.as_deref() == Some(gid)
            || grant.allowed_targets.iter().any(|t| t == gid)
    };
    let obj = args
        .as_object()
        .ok_or_else(|| ProtoError::new("bad_params", "params must be an object"))?;
    for key in ["guild_id", "group_id"] {
        if let Some(gid) = obj
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            && !allowed_gid(gid)
        {
            return Err(ProtoError::new(
                "cross_group_denied",
                "satori_api target group outside grant",
            ));
        }
    }
    if let Some(ch) = obj
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let same = ch == grant.channel_id
            || grant.group_id.as_deref() == Some(ch)
            || (grant.group_id.is_none()
                && crate::receipts::strip_private_prefix(ch)
                    == crate::receipts::strip_private_prefix(&grant.channel_id));
        if !allowed_gid(ch) && !same && !(grant.topic == "init" && grant.channel_id.is_empty()) {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "satori_api channel outside grant",
            ));
        }
    }
    let record_args = if resolved.class == "write" {
        Some(args.clone())
    } else {
        None
    };
    let timeout_secs = params
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 120);
    match app
        .satori
        .call_api_timeout(&login_id, &resolved.effective, args, timeout_secs)
        .await
    {
        Ok(value) => {
            if let Some(args) = record_args.as_ref() {
                record_satori_action(app, &grant, &login_id, &resolved.effective, args);
            }
            Ok(json!({
                "ok": true,
                "method": resolved.effective,
                "method_class": resolved.class,
                "result": value,
            }))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

struct ResolvedSatoriMethod {
    effective: String,
    class: &'static str,
}

const SATORI_READ_METHODS: &[&str] = &[
    "guild.get",
    "guild.list",
    "guild.member.get",
    "guild.member.list",
    "guild.member.role.list",
    "guild.role.list",
    "guild.role.get",
    "friend.list",
    "friend.get",
    "user.get",
    "user.channel.create",
    "login.get",
    "channel.get",
    "channel.list",
    "message.get",
    "message.list",
    "reaction.list",
    "upload.create",
    "get_forward",
    "reaction_summary",
    "title_display",
    "title_list",
    "group_identity_list",
    "group_member_card",
    "group_profile_card",
    "group_detail",
    "group_join_info",
    "group_join_noverify",
    "group_file_list",
    "group_file_search",
    "group_file_get",
    "group_file_count",
    "group_essence_list",
    "group_essence_latest",
    "group_essence_cached",
    "group_bulletin_get",
    "group_honor",
    "group_honors",
    "group_shut_up_list",
    "group_join_link",
    "group_ext_list",
    "group_member_level",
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
    "stealth",
    "at_all_quota",
    "fav_emoji_list",
    "custom_face_list",
    "contact_card",
    "online_file_list",
    "temp_chat_info",
    "user_detail",
    "user_detail_by_uin",
    "user_simple_info",
    "user_info",
    "user_profile",
    "friend_remark_get",
    "message_abstract",
    "image_ocr",
    "ocr_data",
    "ocr_by_aio",
    "media.info",
    "pskey",
    "group_files",
];

const SATORI_WRITE_METHODS: &[&str] = &[
    "message.create",
    "message.delete",
    "reaction.create",
    "reaction.delete",
    "channel.mute",
    "channel.update",
    "guild.update",
    "friend.delete",
    "friend.approve",
    "guild.approve",
    "guild.member.approve",
    "guild.member.kick",
    "guild.member.mute",
    "guild.member.role.set",
    "guild.member.role.unset",
    "special_title",
    "title_display",
    "title_wear",
    "essence",
    "card",
    "invite",
    "poke",
    "reaction_clear",
    "message_forward",
    "dice",
    "rps",
    "honor_display",
    "sign",
    "identity_title_info",
    "identity_level_info",
    "identity_manage",
    "identity_level_names",
    "group_remark",
    "group_quit",
    "group_join",
    "group_bulletin_publish",
    "group_bulletin_delete",
    "group_file_folder_create",
    "group_file_folder_delete",
    "group_file_folder_rename",
    "group_file_delete",
    "group_file_rename",
    "group_file_move",
    "group_file_trans",
    "group_file_download",
    "group_file_upload",
    "group_settings",
    "group_kick",
    "group_mute",
    "group_transfer",
    "group_destroy",
    "group_msg_mask",
    "online_file_refuse",
    "typing",
    "mark_read",
    "mark_read_seq",
    "mark_all_read",
    "click_inline_keyboard",
    "reedit_recall",
    "long_nick",
    "nick",
    "avatar",
    "feed_publish",
    "friend_remark_set",
    "friend_category_add",
    "friend_category_delete",
    "friend_category_rename",
    "friend_category_set",
    "friend_category_set_batch",
    "friend_add",
    "profile_set",
    "online_status",
    "like",
    "friend_block",
    "session_top",
    "clean_cache",
    "restart",
];

fn name_in(list: &[&str], raw: &str, bare: &str) -> bool {
    list.iter().any(|item| *item == raw || *item == bare)
}

fn heuristic_read(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [
        "get",
        "list",
        "search",
        "query",
        "count",
        "info",
        "status",
        "version",
        "detail",
        "profile",
        "card",
        "summary",
        "abstract",
        "screenshot",
        "ocr",
        "capabilities",
        "compat",
        "stealth",
        "quota",
        "download",
        "export",
    ]
    .iter()
    .any(|hint| lower.contains(hint))
}

/// 把 Satori API 的两种寻址统一起来：标准方法走 `/v1/<method>`，适配器动作走
/// `/v1/internal/<action>`。能力目录（QQ 141 项）给出的是裸动作名，之前直接按标准方法
/// 路由导致平台专有动作全部 404/unsupported；这里按能力快照自动归一，并据目录的
/// `mutating`/`kind` 决定读写权限。
fn resolve_satori_method(
    cap: Option<&Capability>,
    raw: &str,
    args: &Value,
) -> Result<ResolvedSatoriMethod, ProtoError> {
    let raw = raw.trim();
    let forced_internal = raw.starts_with("internal/");
    let bare = raw.strip_prefix("internal/").unwrap_or(raw);
    if bare.is_empty() {
        return Err(ProtoError::new("bad_params", "method required"));
    }
    let catalog = cap.map(action_catalog).unwrap_or_default();
    let entry = catalog.iter().find(|e| {
        e.get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name == bare || name == raw)
    });
    let (effective, advertised) = match cap {
        Some(c) => {
            if c.is_unsupported(raw) || c.is_unsupported(bare) {
                return Err(ProtoError::new(
                    "unsupported",
                    format!(
                        "adapter {} explicitly marks {} unsupported",
                        c.platform_profile
                            .as_ref()
                            .and_then(|p| p.get("adapter"))
                            .and_then(Value::as_str)
                            .unwrap_or("adapter"),
                        raw
                    ),
                ));
            }
            let is_method = !forced_internal && (c.supports_method(raw) || c.supports_method(bare));
            let is_action = c.supports_action(bare) || c.supports_action(raw);
            if forced_internal {
                if is_action
                    || entry.is_some()
                    || name_in(SATORI_READ_METHODS, raw, bare)
                    || name_in(SATORI_WRITE_METHODS, raw, bare)
                {
                    (format!("internal/{bare}"), true)
                } else {
                    return Err(ProtoError::new(
                        "unsupported",
                        format!(
                            "adapter {} does not advertise action {} (use satori_api list to inspect capabilities)",
                            adapter_label(c),
                            bare
                        ),
                    ));
                }
            } else if is_method {
                (raw.to_string(), true)
            } else if is_action || entry.is_some() {
                (format!("internal/{bare}"), true)
            } else {
                return Err(ProtoError::new(
                    "unsupported",
                    format!(
                        "adapter {} does not advertise {} (use satori_api list to inspect {} methods / {} actions)",
                        adapter_label(c),
                        raw,
                        c.methods.len(),
                        catalog.len()
                    ),
                ));
            }
        }
        None => {
            if name_in(SATORI_READ_METHODS, raw, bare) || name_in(SATORI_WRITE_METHODS, raw, bare) {
                (raw.to_string(), false)
            } else {
                return Err(ProtoError::new(
                    "unsupported_method",
                    format!(
                        "satori_api method not allowed: {raw} (no capability snapshot for this login)"
                    ),
                ));
            }
        }
    };
    let kind = entry
        .and_then(|e| e.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut mutating = entry
        .and_then(|e| e.get("mutating"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if bare == "title_display" && (args.get("show").is_some() || args.get("enable").is_some()) {
        mutating = true;
    }
    let static_write = name_in(SATORI_WRITE_METHODS, raw, bare)
        && !(bare == "title_display" && !mutating)
        && !matches!(kind, "read" | "query");
    let class = if mutating
        || matches!(kind, "write" | "manage" | "destructive" | "mutating")
        || static_write
    {
        "write"
    } else if matches!(kind, "read" | "query") || name_in(SATORI_READ_METHODS, raw, bare) {
        "read"
    } else if heuristic_read(bare) {
        "read"
    } else if advertised {
        // 目录里未标 mutating 的扩展动作按保守策略视为写动作。
        "write"
    } else {
        "read"
    };
    Ok(ResolvedSatoriMethod { effective, class })
}

fn adapter_label(cap: &Capability) -> &str {
    cap.platform_profile
        .as_ref()
        .and_then(|p| p.get("adapter"))
        .and_then(Value::as_str)
        .unwrap_or("adapter")
}

pub(crate) fn record_satori_action(
    app: &Arc<App>,
    grant: &Grant,
    login_id: &str,
    method: &str,
    args: &Value,
) {
    let bare = method.strip_prefix("internal/").unwrap_or(method);
    let gid = args
        .get("guild_id")
        .or_else(|| args.get("group_id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let uid = args.get("user_id").and_then(Value::as_str).unwrap_or("");
    let mut scoped = grant.clone();
    scoped.login_id = login_id.to_string();
    match bare {
        "guild.member.kick" | "group_kick" => {
            let permanent = args
                .get("permanent")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            crate::eventlog::action(
                app,
                &scoped,
                gid,
                "action.kick",
                uid,
                "",
                json!({"permanent": permanent}),
            );
        }
        "guild.member.mute" | "group_mute" => {
            let ms = args.get("duration").and_then(Value::as_i64).unwrap_or(0);
            crate::eventlog::action(
                app,
                &scoped,
                gid,
                "action.mute",
                uid,
                "",
                json!({"duration_ms": ms}),
            );
        }
        "special_title" => {
            let title = args.get("title").and_then(Value::as_str).unwrap_or("");
            let topic = if title.trim().is_empty() {
                "action.title_clear"
            } else {
                "action.title"
            };
            crate::eventlog::action(app, &scoped, gid, topic, uid, title, json!({}));
        }
        "message.delete" => {
            let group = args.get("group_id").and_then(Value::as_str).unwrap_or(gid);
            let mid = args.get("message_id").cloned().unwrap_or(Value::Null);
            crate::eventlog::action(
                app,
                &scoped,
                group,
                "action.recall",
                "",
                "",
                json!({"message_id": mid}),
            );
        }
        "group_quit" => {
            crate::eventlog::action(app, &scoped, gid, "action.group_quit", "", "", json!({}));
        }
        "guild.member.approve" | "guild.approve" => {
            let approve = args.get("approve").and_then(Value::as_bool).unwrap_or(true);
            crate::eventlog::action(
                app,
                &scoped,
                gid,
                if approve {
                    "action.member_approve"
                } else {
                    "action.member_reject"
                },
                uid,
                "",
                json!({}),
            );
        }
        _ => {}
    }
}

fn action_catalog(cap: &Capability) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(items) = cap
        .platform_extension
        .as_ref()
        .and_then(|ext| ext.get("catalog"))
        .and_then(Value::as_array)
    {
        for item in items {
            let name = item.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            out.push(json!({
                "name": name,
                "kind": item.get("kind").and_then(Value::as_str).unwrap_or("read"),
                "params": item.get("params").and_then(Value::as_str).unwrap_or(""),
                "mutating": item.get("mutating").and_then(Value::as_bool).unwrap_or(false),
                "aliases": item.get("aliases").cloned().unwrap_or_else(|| json!([])),
                "note": item.get("note").and_then(Value::as_str).unwrap_or(""),
            }));
        }
        return out;
    }
    let standard_write = [
        "message.create",
        "message.delete",
        "message.update",
        "channel.update",
        "channel.mute",
        "guild.member.kick",
        "guild.member.mute",
        "guild.member.role.set",
        "guild.member.role.unset",
        "reaction.create",
        "reaction.delete",
        "reaction.clear",
        "friend.delete",
        "friend.approve",
        "guild.approve",
        "guild.member.approve",
    ];
    for method in &cap.methods {
        let mutating = standard_write.contains(&method.as_str());
        out.push(json!({
            "name": method, "kind": if mutating { "write" } else { "read" },
            "params": "", "mutating": mutating, "aliases": [], "note": "standard Satori method",
        }));
    }
    for action in &cap.actions {
        out.push(json!({
            "name": action, "kind": "action", "params": "", "mutating": false,
            "aliases": [], "note": "adapter capability action",
        }));
    }
    out
}

/// 插件只通过宿主读取能力快照与通用动作目录；平台私有扩展字段在这里剥离。
pub(crate) fn capabilities_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let grant = require_grant(app, worker, &params)?;
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&grant.platform);
    let req_adapter = params.get("adapter").and_then(Value::as_str).unwrap_or("");
    let login_id = req_login.unwrap_or(
        if req_platform == grant.platform && req_adapter.is_empty() {
            &grant.login_id
        } else {
            ""
        },
    );
    let cap = app
        .satori
        .capability_for(req_platform, req_adapter, login_id);
    let conn = if !login_id.is_empty() {
        app.satori.lookup_connection(login_id)
    } else {
        app.satori
            .resolve_connection(req_platform, req_adapter, "")
            .ok()
    };
    let effective_login = conn
        .as_ref()
        .map(|c| c.login_id.clone())
        .unwrap_or_else(|| login_id.to_string());
    let platform = conn
        .as_ref()
        .map(|c| c.platform.clone())
        .unwrap_or_else(|| app.platform_catalog().canonical_or_lower(req_platform));
    let adapter = conn.as_ref().map(|c| c.adapter.clone()).unwrap_or_default();
    let online = conn.as_ref().is_some_and(|c| c.available());
    let stale = conn
        .as_ref()
        .map(|c| c.capabilities_stale)
        .unwrap_or(cap.is_none());
    let Some(cap) = cap else {
        return Ok(json!({
            "login_id": effective_login,
            "platform": platform,
            "adapter": adapter,
            "online": online,
            "stale": stale,
            "available": false,
            "capabilities": null,
        }));
    };
    let mut capabilities =
        serde_json::to_value(&cap).map_err(|e| ProtoError::new("internal", e.to_string()))?;
    let catalog = action_catalog(&cap);
    if let Some(obj) = capabilities.as_object_mut() {
        obj.remove("platform_extension");
        obj.insert("action_catalog".into(), json!(catalog));
        obj.insert("summary".into(), json!(cap.summary()));
    }
    Ok(json!({
        "login_id": effective_login,
        "platform": platform,
        "adapter": adapter,
        "online": online,
        "stale": stale,
        "available": true,
        "capabilities": capabilities,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_cap() -> Capability {
        serde_json::from_value(json!({
            "methods": ["message.create", "message.list", "upload.create"],
            "events": ["message-created"],
            "elements": ["text"],
            "actions": ["message_search", "special_title", "title_display"],
            "unsupported": ["reaction.clear"],
            "limits": {
                "upload_bytes": 1024,
                "inline_media_bytes": 1024,
                "message_elements": 1,
                "messages_per_request": 1
            },
            "platform_extension": {
                "catalog": [
                    {"name": "message_search", "kind": "read", "mutating": false, "params": "keyword", "note": "搜索"},
                    {"name": "special_title", "kind": "manage", "mutating": true, "params": "guild_id, user_id, title", "note": "头衔"},
                    {"name": "title_display", "kind": "read", "mutating": false, "params": "guild_id, show?", "note": "显示"},
                    {"name": "message.list", "kind": "read", "mutating": false, "params": "channel_id", "note": "列表"}
                ]
            }
        }))
        .expect("capability fixture")
    }

    #[test]
    fn satori_api_normalizes_platform_action_and_classifies() {
        let cap = test_cap();
        let bare = resolve_satori_method(Some(&cap), "message_search", &json!({})).unwrap();
        assert_eq!(bare.effective, "internal/message_search");
        assert_eq!(bare.class, "read");

        let internal =
            resolve_satori_method(Some(&cap), "internal/message_search", &json!({})).unwrap();
        assert_eq!(internal.effective, "internal/message_search");
        assert_eq!(internal.class, "read");

        let manage = resolve_satori_method(Some(&cap), "special_title", &json!({})).unwrap();
        assert_eq!(manage.effective, "internal/special_title");
        assert_eq!(manage.class, "write");

        let method = resolve_satori_method(Some(&cap), "message.create", &json!({})).unwrap();
        assert_eq!(method.effective, "message.create");
        assert_eq!(method.class, "write");

        let upload = resolve_satori_method(Some(&cap), "upload.create", &json!({})).unwrap();
        assert_eq!(upload.effective, "upload.create");
        assert_eq!(upload.class, "read");

        let toggled =
            resolve_satori_method(Some(&cap), "title_display", &json!({"show": true})).unwrap();
        assert_eq!(toggled.class, "write");
        let read_only = resolve_satori_method(Some(&cap), "title_display", &json!({})).unwrap();
        assert_eq!(read_only.class, "read");
    }

    #[test]
    fn satori_api_rejects_unsupported_and_unknown() {
        let cap = test_cap();
        assert!(resolve_satori_method(Some(&cap), "reaction.clear", &json!({})).is_err());
        assert!(resolve_satori_method(Some(&cap), "definitely_unknown", &json!({})).is_err());
        assert!(resolve_satori_method(None, "some_unknown_action", &json!({})).is_err());
        let fallback = resolve_satori_method(None, "message.list", &json!({})).unwrap();
        assert_eq!(fallback.class, "read");
    }
}
