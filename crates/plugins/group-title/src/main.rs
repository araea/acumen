use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, ParsedCommand, Plugin, PluginContext};
use serde_json::{Map, Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn cfg_list(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn payload_str(payload: &Value, pointers: &[&str]) -> String {
    for pointer in pointers {
        if let Some(text) = payload.pointer(pointer).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return text.to_string();
            }
        }
    }
    String::new()
}

fn sender_name(event: &EventEnvelope) -> String {
    payload_str(
        &event.payload,
        &["/member/nick", "/member/user/name", "/user/name"],
    )
}

fn mention_list(event: &EventEnvelope) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(segments) = event.segments.as_array() {
        for segment in segments {
            if segment.get("type").and_then(Value::as_str) != Some("at") {
                continue;
            }
            let data = segment.get("data").unwrap_or(&Value::Null);
            let id = data
                .get("id")
                .or_else(|| data.get("qq"))
                .and_then(|value| match value {
                    Value::String(text) => Some(text.clone()),
                    Value::Number(number) => Some(number.to_string()),
                    _ => None,
                })
                .unwrap_or_default();
            if id.is_empty() || id.eq_ignore_ascii_case("all") {
                continue;
            }
            let name = data
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !out.iter().any(|(_, seen)| seen == &id) {
                out.push((name, id));
            }
        }
    }
    out
}

fn role_is_staff(value: &Value) -> bool {
    let check = |name: &str| {
        name.eq_ignore_ascii_case("OWNER")
            || name.eq_ignore_ascii_case("ADMIN")
            || name == "群主"
            || name == "管理员"
    };
    if let Some(name) = value.as_str() {
        return check(name);
    }
    for key in ["id", "name", "role"] {
        if let Some(name) = value.get(key).and_then(Value::as_str) {
            if check(name) {
                return true;
            }
        }
    }
    false
}

fn payload_staff(event: &EventEnvelope) -> bool {
    for pointer in ["/member/roles", "/roles"] {
        if let Some(roles) = event.payload.pointer(pointer).and_then(Value::as_array) {
            if roles.iter().any(role_is_staff) {
                return true;
            }
        }
    }
    for pointer in ["/member/role", "/guild/member/role"] {
        if let Some(role) = event.payload.pointer(pointer) {
            if role_is_staff(role) {
                return true;
            }
        }
    }
    false
}

fn is_admin(cfg: &Value, event: &EventEnvelope) -> bool {
    if cfg_list(cfg, "admins")
        .iter()
        .any(|id| id == &event.user_id)
    {
        return true;
    }
    payload_staff(event)
}

async fn load_titles(ctx: &PluginContext) -> Map<String, Value> {
    match ctx.kv_get("titles").await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    }
}

async fn save_titles(ctx: &PluginContext, titles: &Map<String, Value>) -> Result<(), ProtoError> {
    ctx.kv_set("titles", Value::Object(titles.clone())).await
}

fn target_label(name: &str, id: &str) -> String {
    if name.trim().is_empty() {
        id.to_string()
    } else {
        format!("{name}（{id}）")
    }
}

fn split_verb(raw: &str) -> (&str, &str) {
    match raw.split_once(|c: char| c.is_whitespace()) {
        Some((head, tail)) => (head.trim(), tail.trim()),
        None => (raw.trim(), ""),
    }
}

fn role_label(roles: &[Value]) -> String {
    for role in roles {
        for key in ["id", "name", "role"] {
            if let Some(name) = role.get(key).and_then(Value::as_str) {
                let lower = name.to_ascii_lowercase();
                if lower.contains("owner") || name == "群主" {
                    return "owner".into();
                }
                if lower.contains("admin") || name == "管理员" {
                    return "admin".into();
                }
            }
        }
        if let Some(name) = role.as_str() {
            let lower = name.to_ascii_lowercase();
            if lower.contains("owner") || name == "群主" {
                return "owner".into();
            }
            if lower.contains("admin") || name == "管理员" {
                return "admin".into();
            }
        }
    }
    "member".into()
}

async fn bot_role(ctx: &PluginContext, group_id: &str, self_id: &str) -> Option<String> {
    let value = ctx.member_get(group_id, self_id).await.ok()?;
    let member = value.get("member").unwrap_or(&value);
    let roles = member
        .get("roles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Some(role_label(&roles))
}

fn result_of(value: &Value) -> &Value {
    value.get("result").unwrap_or(value)
}

/// 写入真实群专属头衔，并在需要时打开「展示成员群头衔」开关。
async fn remote_set_title(
    ctx: &PluginContext,
    group_id: &str,
    target_id: &str,
    title: &str,
) -> Result<(), String> {
    let mut first: Result<Value, String> = ctx
        .satori_api(
            "internal/special_title",
            json!({
                "guild_id": group_id, "user_id": target_id, "title": title,
            }),
        )
        .await
        .map(|v| result_of(&v).clone())
        .map_err(|e| e.message);
    // 确认显示开关；没开就打开（开关关着时写头衔不会显示）。
    let display = ctx
        .satori_api("internal/title_display", json!({ "guild_id": group_id }))
        .await;
    let open = display.as_ref().ok().map(|v| {
        result_of(v)
            .get("title_open")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    });
    if open == Some(false) {
        match ctx
            .satori_api(
                "internal/title_display",
                json!({ "guild_id": group_id, "show": true }),
            )
            .await
        {
            Ok(_) => {
                if first.is_err() {
                    // 开关原本关着又正好写失败：打开后补一次。
                    first = ctx
                        .satori_api(
                            "internal/special_title",
                            json!({
                                "guild_id": group_id, "user_id": target_id, "title": title,
                            }),
                        )
                        .await
                        .map(|v| result_of(&v).clone())
                        .map_err(|e| e.message);
                }
            }
            Err(error) => ctx.log(
                "warn",
                &format!("group_title enable display failed: {}", error.message),
            ),
        }
    } else if let Err(error) = &display {
        ctx.log(
            "warn",
            &format!("group_title read display failed: {}", error.message),
        );
    }
    match first {
        Ok(value) => {
            if value.get("ok").and_then(Value::as_bool) == Some(false) {
                return Err(value.to_string());
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}

async fn set_title(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    group_id: &str,
    target_id: &str,
    target_name: &str,
    title: &str,
) -> String {
    let title = title.trim();
    if title.is_empty() {
        return "用法：群头衔 设置 <头衔>".to_string();
    }
    if title.chars().count() > 32 {
        return "头衔最多 32 个字符。".to_string();
    }
    if target_id != event.user_id && !is_admin(cfg, event) {
        return "只有群主、管理员或配置中的管理员可以设置他人的头衔。".to_string();
    }
    let sync_remote = cfg
        .get("sync_remote")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if sync_remote {
        match bot_role(ctx, group_id, &event.self_id).await {
            Some(role) if role == "owner" => {}
            Some(role) => {
                return format!(
                    "无法设置头衔：机器人需要群主权限（当前身份：{role}）。请由群主调整权限后重试。"
                );
            }
            None => {
                return "暂时无法查询机器人群权限。请稍后重试；详细原因已记录在日志中。"
                    .to_string();
            }
        }
        if let Err(error) = remote_set_title(ctx, group_id, target_id, title).await {
            ctx.log(
                "error",
                &format!("group_title set failed group={group_id} user={target_id}: {error}"),
            );
            return "头衔未设置成功。请检查群权限与头衔长度后重试；详细原因已记录在日志中。"
                .to_string();
        }
    }
    let mut titles = load_titles(ctx).await;
    let group_entry = titles
        .entry(group_id.to_string())
        .or_insert_with(|| json!({}));
    if !group_entry.is_object() {
        *group_entry = json!({});
    }
    if let Some(users) = group_entry.as_object_mut() {
        users.insert(
            target_id.to_string(),
            json!({
                "title": title, "user_name": target_name, "updated_at": now_secs(),
                "updated_by": event.user_id, "synced": sync_remote,
            }),
        );
    }
    if let Err(error) = save_titles(ctx, &titles).await {
        return format!("保存群头衔失败：{error}");
    }
    ctx.log("info", &format!("group_title set group={group_id} user={target_id} title={title} by={} remote={sync_remote}", event.user_id));
    format!(
        "已设置 {} 的群头衔：{title}",
        target_label(target_name, target_id)
    )
}

async fn clear_title(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    group_id: &str,
    target_id: &str,
    target_name: &str,
) -> String {
    if target_id != event.user_id && !is_admin(cfg, event) {
        return "只有群主、管理员或配置中的管理员可以清除他人的头衔。".to_string();
    }
    let sync_remote = cfg
        .get("sync_remote")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if sync_remote {
        match bot_role(ctx, group_id, &event.self_id).await {
            Some(role) if role == "owner" => {}
            Some(role) => return format!("无法清除头衔：机器人需要群主权限（当前身份：{role}）。"),
            None => return "暂时无法查询机器人群权限。请稍后重试。".to_string(),
        }
        if let Err(error) = remote_set_title(ctx, group_id, target_id, "").await {
            ctx.log(
                "error",
                &format!("group_title clear failed group={group_id} user={target_id}: {error}"),
            );
            return format!("清除头衔未成功：{error}");
        }
    }
    let mut titles = load_titles(ctx).await;
    let mut removed = false;
    if let Some(group_entry) = titles.get_mut(group_id).and_then(Value::as_object_mut) {
        removed = group_entry.remove(target_id).is_some();
        if group_entry.is_empty() {
            titles.remove(group_id);
        }
    }
    if removed {
        if let Err(error) = save_titles(ctx, &titles).await {
            return format!("清除群头衔失败：{error}");
        }
        ctx.log(
            "info",
            &format!(
                "group_title cleared group={group_id} user={target_id} by={}",
                event.user_id
            ),
        );
        format!("已清除 {} 的群头衔。", target_label(target_name, target_id))
    } else {
        format!("已清除 {} 的群头衔。", target_label(target_name, target_id))
    }
}

async fn view_title(
    ctx: &PluginContext,
    group_id: &str,
    target_id: &str,
    target_name: &str,
) -> String {
    let titles = load_titles(ctx).await;
    let title = titles
        .get(group_id)
        .and_then(Value::as_object)
        .and_then(|users| users.get(target_id))
        .and_then(|entry| entry.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if title.is_empty() {
        format!(
            "群 {group_id} · {} 还没有群头衔。",
            target_label(target_name, target_id)
        )
    } else {
        format!(
            "群 {group_id} · {} 的群头衔：{title}",
            target_label(target_name, target_id)
        )
    }
}

async fn list_titles(ctx: &PluginContext, group_id: &str) -> String {
    let titles = load_titles(ctx).await;
    let users = titles.get(group_id).and_then(Value::as_object);
    let Some(users) = users else {
        return "本群还没有任何群头衔记录。".to_string();
    };
    if users.is_empty() {
        return "本群还没有任何群头衔记录。".to_string();
    }
    let mut lines = vec![format!("本群群头衔（{} 个）：", users.len())];
    for (index, (user_id, entry)) in users.iter().take(50).enumerate() {
        let name = entry.get("user_name").and_then(Value::as_str).unwrap_or("");
        let title = entry.get("title").and_then(Value::as_str).unwrap_or("");
        let who = target_label(name, user_id);
        lines.push(format!("{}. {who} — {title}", index + 1));
    }
    lines.join("\n")
}

async fn run_command(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    cmd: &ParsedCommand,
) -> String {
    let Some(group_id) = event.group_id.clone().filter(|group| !group.is_empty()) else {
        return "群头衔只能在群里使用。".to_string();
    };
    let alias = !cmd.used.eq_ignore_ascii_case("群头衔");
    let raw = cmd.args.trim();
    let mention = mention_list(event)
        .into_iter()
        .find(|(_, id)| id != &event.self_id && id != &event.user_id);
    let target_id = mention
        .as_ref()
        .map(|(_, id)| id.clone())
        .unwrap_or_else(|| event.user_id.clone());
    let target_name = if target_id == event.user_id {
        sender_name(event)
    } else {
        mention
            .as_ref()
            .map(|(name, _)| name.clone())
            .unwrap_or_default()
    };
    let action = if alias {
        if raw.is_empty() { "view" } else { "set" }
    } else {
        let (verb, rest) = split_verb(raw);
        let _ = rest;
        match verb {
            "" | "查看" | "status" | "show" => "view",
            "列表" | "list" => "list",
            "设置" | "设" | "set" => "set",
            "清除" | "删除" | "取消" | "clear" | "del" => "clear",
            _ => "set",
        }
    };
    match action {
        "view" => view_title(ctx, &group_id, &target_id, &target_name).await,
        "list" => list_titles(ctx, &group_id).await,
        "set" => {
            let title = if alias {
                raw
            } else {
                let (verb, rest) = split_verb(raw);
                if matches!(verb, "设置" | "设" | "set") {
                    rest
                } else {
                    raw
                }
            };
            set_title(ctx, cfg, event, &group_id, &target_id, &target_name, title).await
        }
        "clear" => clear_title(ctx, cfg, event, &group_id, &target_id, &target_name).await,
        _ => "用法：群头衔 [查看|列表|设置 <头衔>|清除] [@成员]".to_string(),
    }
}

struct GroupTitle;

#[async_trait::async_trait]
impl Plugin for GroupTitle {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("group_title manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if cmd.name != "群头衔" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        let reply = run_command(ctx, &cfg, &event, cmd).await;
        if let Err(error) = ctx.send_text(&reply).await {
            ctx.log("error", &format!("group_title send failed: {error}"));
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "group_title_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let titles = load_titles(ctx).await;
        let groups = titles.len();
        let total: usize = titles
            .values()
            .filter_map(Value::as_object)
            .map(|users| users.len())
            .sum();
        Ok(json!({
            "panel": "group_title_console",
            "enabled": cfg_bool(&cfg, "enabled", true),
            "admins": cfg_list(&cfg, "admins"),
            "groups": groups,
            "total": total,
            "titles": Value::Object(titles),
            "summary": format!("{} 个群共 {} 条头衔记录", groups, total),
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "group_title_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        if action == "clear_all" {
            ctx.kv_del("titles").await?;
            ctx.log("info", "group_title cleared all titles via panel");
            return Ok(json!({ "ok": true, "cleared": "titles" }));
        }
        Err(ProtoError::new(
            "unknown_action",
            format!("unknown action {action}"),
        ))
    }
}

fn main() {
    acumen_sdk::run(GroupTitle);
}
