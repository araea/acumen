use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext};
use chrono::{FixedOffset, TimeZone};
use serde_json::{Value, json};

struct UpdatePlugin;

#[derive(Clone, Debug)]
struct Config {
    enabled: bool,
    managers: String,
    admins: Vec<String>,
    accept_major: bool,
    update_console: bool,
    update_core: bool,
    reply_mode: String,
}

impl Config {
    fn from_value(v: &Value) -> Self {
        let admins = v
            .get("admins")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            managers: v
                .get("managers")
                .and_then(Value::as_str)
                .unwrap_or("staff")
                .to_string(),
            admins,
            accept_major: v
                .get("accept_major")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            update_console: v
                .get("update_console")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            update_core: v
                .get("update_core")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            reply_mode: v
                .get("reply_mode")
                .and_then(Value::as_str)
                .unwrap_or("summary")
                .to_string(),
        }
    }
}

fn prefix(ctx: &PluginContext) -> String {
    ctx.instance_info()
        .get("prefixes")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("!")
        .to_string()
}

fn err_text(error: &ProtoError) -> String {
    let raw = error.to_string();
    raw.split_once(": ")
        .map(|(_, message)| message.to_string())
        .unwrap_or(raw)
}

fn short(raw: &str, max: usize) -> String {
    let text: String = raw.chars().take(max).collect();
    if raw.chars().count() > max {
        format!("{text}…")
    } else {
        text
    }
}

fn role_is_staff(role: &Value) -> bool {
    for key in ["id", "name", "role"] {
        if let Some(name) = role.get(key).and_then(Value::as_str) {
            let lower = name.to_ascii_lowercase();
            if lower.contains("owner")
                || lower.contains("admin")
                || name == "群主"
                || name == "管理员"
            {
                return true;
            }
        }
    }
    if let Some(name) = role.as_str() {
        let lower = name.to_ascii_lowercase();
        return lower.contains("owner")
            || lower.contains("admin")
            || name == "群主"
            || name == "管理员";
    }
    false
}

fn roles_staff(roles: &[Value]) -> bool {
    roles.iter().any(role_is_staff)
}

fn payload_is_staff(event: &EventEnvelope) -> bool {
    for ptr in ["/member/roles", "/roles"] {
        if let Some(roles) = event.payload.pointer(ptr).and_then(Value::as_array)
            && roles_staff(roles)
        {
            return true;
        }
    }
    false
}

fn admin_identity(cfg: &Config, event: &EventEnvelope) -> bool {
    if cfg.admins.is_empty() {
        return false;
    }
    let raw = event.user_id.trim();
    let mut ids: Vec<String> = Vec::new();
    if !raw.is_empty() {
        ids.push(raw.to_string());
        if let Some(stripped) = raw.strip_prefix("qq-client:")
            && !stripped.is_empty()
        {
            ids.push(stripped.to_string());
        }
    }
    if event.manual_self && !event.self_id.is_empty() {
        ids.push(event.self_id.clone());
        ids.push(format!("qq-client:{}", event.self_id));
    }
    cfg.admins
        .iter()
        .any(|admin| ids.iter().any(|id| id == admin))
}

async fn is_allowed(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) -> bool {
    if event.manual_self {
        return true;
    }
    if admin_identity(cfg, event) {
        return true;
    }
    match cfg.managers.as_str() {
        "open" => true,
        "admin" => false,
        _ => {
            let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
                return true;
            };
            if payload_is_staff(event) {
                return true;
            }
            let Ok(value) = ctx.member_get(group, &event.user_id).await else {
                return false;
            };
            let member = value.get("member").unwrap_or(&value);
            member
                .get("roles")
                .and_then(Value::as_array)
                .map(|roles| roles_staff(roles))
                .unwrap_or(false)
        }
    }
}

fn bj_time(ts: i64) -> String {
    if ts <= 0 {
        return "尚未检查".into();
    }
    FixedOffset::east_opt(8 * 3600)
        .and_then(|off| off.timestamp_opt(ts, 0).single())
        .map(|d| d.format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "尚未检查".into())
}

fn reason_label(code: &str) -> &'static str {
    match code {
        "major_upgrade_requires_confirmation" => "跨主版本，需确认",
        "permission_change_requires_confirmation" => "新增权限，需确认",
        "pinned" => "已锁版",
        "up_to_date" => "已是最新",
        "not_installed" => "未安装",
        "not_in_catalog" => "目录里没有",
        "channel_mismatch" => "更新通道不匹配",
        "platform_mismatch" => "平台不兼容",
        "protocol_incompatible" => "协议不兼容",
        "host_too_old" => "需要先更新宿主",
        "schema_irreversible" => "数据结构不可回退",
        "install_failed" => "安装失败",
        "download_failed" => "下载失败",
        "bad_target_version" => "版本号无效",
        _ => "已跳过",
    }
}

fn item_confirm_note(item: &Value) -> String {
    if item.get("pinned").and_then(Value::as_bool) == Some(true) {
        return "（已锁版，跳过）".into();
    }
    if item.get("needs_confirm").and_then(Value::as_bool) != Some(true) {
        return String::new();
    }
    let added: Vec<String> = item
        .get("added_permissions")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut bits: Vec<String> = Vec::new();
    if let Some(reasons) = item.get("reasons").and_then(Value::as_array) {
        for reason in reasons.iter().filter_map(Value::as_str) {
            if reason == "major_upgrade_requires_confirmation" {
                bits.push("跨主版本".into());
            } else if reason == "permission_change_requires_confirmation" {
                bits.push(if added.is_empty() {
                    "新增权限".into()
                } else {
                    format!("新增权限 {}", added.join("、"))
                });
            }
        }
    }
    if bits.is_empty() {
        bits.push("需要确认".into());
    }
    format!("（需确认：{}）", bits.join("；"))
}

fn plugin_update_items(res: &Value) -> Vec<Value> {
    res.pointer("/plugins/updates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn format_status(res: &Value) -> String {
    let host = res
        .get("host_version")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let console_cur = res
        .pointer("/console/current")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let installed = res
        .pointer("/plugins/installed")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let enabled = res
        .pointer("/plugins/enabled")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let updates = plugin_update_items(res);
    let safe = res
        .pointer("/plugins/safe_updates")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let confirm = res
        .pointer("/plugins/needs_confirm")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let console_remote = res
        .pointer("/console/remote")
        .and_then(Value::as_str)
        .unwrap_or("");
    let console_avail = res
        .pointer("/console/update_available")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let core_cur = res
        .pointer("/core/current")
        .and_then(Value::as_str)
        .unwrap_or(host);
    let core_remote = res
        .pointer("/core/remote")
        .and_then(Value::as_str)
        .unwrap_or("");
    let core_avail = res
        .pointer("/core/update_available")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let core_pending = res
        .pointer("/core/pending")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let core_pending_version = res
        .pointer("/core/pending_version")
        .and_then(Value::as_str)
        .unwrap_or("");
    let checked = res
        .get("last_check_at")
        .and_then(Value::as_i64)
        .or_else(|| res.get("checked_at").and_then(Value::as_i64))
        .unwrap_or(0);
    let mut lines = Vec::new();
    lines.push(format!(
        "知微 v{host} · 控制台 v{console_cur} · 插件 {installed} 个（已启用 {enabled}）"
    ));
    if updates.is_empty() {
        lines.push("插件更新：已是最新".into());
    } else {
        let names: Vec<String> = updates
            .iter()
            .take(4)
            .map(|item| {
                format!(
                    "{} {}→{}{}",
                    item.get("name").and_then(Value::as_str).unwrap_or("插件"),
                    item.get("from").and_then(Value::as_str).unwrap_or(""),
                    item.get("to").and_then(Value::as_str).unwrap_or(""),
                    item_confirm_note(item)
                )
            })
            .collect();
        let more = if updates.len() > 4 {
            format!(" 等 {} 项", updates.len())
        } else {
            String::new()
        };
        lines.push(format!(
            "插件更新：{} 个可更新（安全 {}，需确认 {}）· {}{}",
            updates.len(),
            safe,
            confirm,
            names.join("、"),
            more
        ));
    }
    if core_pending {
        lines.push(format!(
            "宿主核心：v{core_pending_version} 已下载，等待重启生效"
        ));
    } else if core_avail {
        lines.push(format!("宿主核心：v{core_cur} → v{core_remote} 可更新"));
    } else if core_remote.is_empty() {
        lines.push(format!("宿主核心：v{core_cur}"));
    } else {
        lines.push(format!("宿主核心：v{core_cur} 已是最新"));
    }
    if console_avail {
        lines.push(format!(
            "控制台页面：v{console_cur} → v{console_remote} 可更新"
        ));
    } else if console_remote.is_empty() {
        lines.push(format!("控制台页面：v{console_cur}"));
    } else {
        lines.push(format!("控制台页面：v{console_cur} 已是最新"));
    }
    lines.push(format!("最近检查：{}", bj_time(checked)));
    if let Some(error) = res.get("check_error").and_then(Value::as_str) {
        lines.push(format!("检查更新遇到问题：{}", short(error, 160)));
    }
    lines.join("\n")
}

fn format_check(res: &Value, prefix: &str) -> String {
    let host = res
        .get("host_version")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let console_cur = res
        .pointer("/console/current")
        .and_then(Value::as_str)
        .unwrap_or("?");
    let installed = res
        .pointer("/plugins/installed")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let updates = plugin_update_items(res);
    let console_remote = res
        .pointer("/console/remote")
        .and_then(Value::as_str)
        .unwrap_or("");
    let console_avail = res
        .pointer("/console/update_available")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let core_cur = res
        .pointer("/core/current")
        .and_then(Value::as_str)
        .unwrap_or(host);
    let core_remote = res
        .pointer("/core/remote")
        .and_then(Value::as_str)
        .unwrap_or("");
    let core_avail = res
        .pointer("/core/update_available")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let total = res
        .get("updates_available")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut lines = Vec::new();
    if let Some(error) = res.get("check_error").and_then(Value::as_str) {
        lines.push(format!("检查更新遇到问题：{}", short(error, 160)));
    }
    if total == 0 {
        lines.push("已是最新：没有可用的插件、控制台页面或宿主核心更新。".into());
        lines.push(format!(
            "当前：知微 v{host} · 控制台 v{console_cur} · 插件 {installed} 个"
        ));
        return lines.join("\n");
    }
    lines.push(format!("发现 {total} 项可用更新："));
    for item in updates.iter().take(8) {
        lines.push(format!(
            "· 插件 {} {} → {}{}",
            item.get("name").and_then(Value::as_str).unwrap_or("插件"),
            item.get("from").and_then(Value::as_str).unwrap_or(""),
            item.get("to").and_then(Value::as_str).unwrap_or(""),
            item_confirm_note(item)
        ));
    }
    if updates.len() > 8 {
        lines.push(format!("· 另有 {} 个插件可更新", updates.len() - 8));
    }
    if console_avail {
        lines.push(format!("· 控制台页面 v{console_cur} → v{console_remote}"));
    }
    if core_avail {
        lines.push(format!("· 宿主核心 v{core_cur} → v{core_remote}"));
    }
    let safe = res
        .pointer("/plugins/safe_updates")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let confirm = res
        .pointer("/plugins/needs_confirm")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if safe > 0 || console_avail || core_avail {
        lines.push(format!("发送「{prefix}更新」安装可安全应用的更新。"));
    }
    if confirm > 0 {
        lines.push(format!(
            "有 {confirm} 个插件需确认（跨主版本或新增权限），发送「{prefix}更新 确认」一并应用。"
        ));
    }
    lines.join("\n")
}

fn join_applied(items: &[Value]) -> String {
    items
        .iter()
        .take(6)
        .map(|item| {
            let name = item.get("name").and_then(Value::as_str).unwrap_or("插件");
            let from = item.get("previous").and_then(Value::as_str);
            let to = item.get("version").and_then(Value::as_str).unwrap_or("?");
            match from {
                Some(prev) if !prev.is_empty() && prev != to => format!("{name} {prev}→{to}"),
                _ => format!("{name} {to}"),
            }
        })
        .collect::<Vec<_>>()
        .join("、")
}

fn join_skipped(items: &[Value]) -> String {
    items
        .iter()
        .take(5)
        .map(|item| {
            let name = item.get("name").and_then(Value::as_str).unwrap_or("插件");
            let reason = item
                .get("reason")
                .and_then(Value::as_str)
                .map(reason_label)
                .unwrap_or("已跳过");
            format!("{name}（{reason}）")
        })
        .collect::<Vec<_>>()
        .join("、")
}

fn format_apply(res: &Value, prefix: &str, minimal: bool) -> String {
    let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(true);
    let scope = res.get("scope").and_then(Value::as_str).unwrap_or("all");
    let plugins = res.get("plugins").cloned().unwrap_or(Value::Null);
    let applied = plugins
        .get("applied")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let skipped = plugins
        .get("skipped")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let deferred = plugins
        .get("deferred")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let plugin_error = plugins.get("error").and_then(Value::as_str);
    let up_to_date = skipped
        .iter()
        .filter(|item| item.get("reason").and_then(Value::as_str) == Some("up_to_date"))
        .count();
    let interesting: Vec<Value> = skipped
        .iter()
        .filter(|item| {
            !matches!(
                item.get("reason").and_then(Value::as_str),
                Some("up_to_date" | "not_installed")
            )
        })
        .cloned()
        .collect();
    let needs_confirm = interesting.iter().any(|item| {
        matches!(
            item.get("reason").and_then(Value::as_str),
            Some("major_upgrade_requires_confirmation" | "permission_change_requires_confirmation")
        )
    });
    let console = res.get("console").cloned().unwrap_or(Value::Null);
    let console_updated = console.get("updated").and_then(Value::as_bool) == Some(true);
    let console_version = console.get("version").and_then(Value::as_str).unwrap_or("");
    let core = res.get("core").cloned().unwrap_or(Value::Null);
    let core_updated = core.get("updated").and_then(Value::as_bool) == Some(true);
    let core_version = core.get("version").and_then(Value::as_str).unwrap_or("");
    let core_restarting = core.get("restarting").and_then(Value::as_bool) == Some(true);
    let core_pending = core.get("pending").and_then(Value::as_bool) == Some(true);
    let has_console = scope == "all" || scope == "framework" || scope == "console";
    let has_core = scope == "all" || scope == "framework" || scope == "core";
    let has_plugins = scope == "all" || scope == "plugins" || scope == "plugin";
    let console_error = console.get("error").and_then(Value::as_str);
    let core_error = core.get("error").and_then(Value::as_str);

    if minimal {
        let mut bits: Vec<String> = Vec::new();
        if !applied.is_empty() {
            bits.push(format!("插件 {} 项已更新", applied.len()));
        } else if let Some(err) = plugin_error {
            bits.push(format!("插件更新失败（{}）", short(err, 48)));
        } else if has_plugins && !deferred.is_empty() {
            bits.push("插件已是最新".into());
        }
        if !deferred.is_empty() {
            bits.push("更新插件自身回复后自动安装".into());
        }
        if console_updated {
            bits.push(format!("控制台已更新到 v{console_version}"));
        } else if let Some(err) = console_error {
            bits.push(format!("控制台更新失败（{}）", short(err, 48)));
        } else if has_console && console.get("disabled").and_then(Value::as_bool) == Some(true) {
            // 配置已关闭，不占结论长度
        } else if has_console && console.get("up_to_date").and_then(Value::as_bool) == Some(true) {
            bits.push("控制台已是最新".into());
        }
        if core_updated {
            bits.push(if core_restarting {
                format!("核心 v{core_version} 待重启")
            } else {
                format!("核心 v{core_version} 待手动重启")
            });
        } else if core_pending {
            bits.push(format!("核心 v{core_version} 等待重启"));
        } else if let Some(err) = core_error {
            bits.push(format!("核心更新失败（{}）", short(err, 48)));
        } else if has_core && core.get("disabled").and_then(Value::as_bool) == Some(true) {
            // 配置已关闭
        } else if has_core && core.get("up_to_date").and_then(Value::as_bool) == Some(true) {
            bits.push("核心已是最新".into());
        }
        if !interesting.is_empty() {
            bits.push(format!("跳过 {} 项", interesting.len()));
        }
        let head = if ok {
            "更新完成"
        } else {
            "更新未全部完成"
        };
        let body = if bits.is_empty() {
            "没有需要应用的更新".to_string()
        } else {
            bits.join("，")
        };
        let mut line = format!("{head}：{body}。");
        if needs_confirm {
            line.push_str(&format!("发「{prefix}更新 确认」可一并应用需确认的插件。"));
        }
        if plugin_error.is_none()
            && console_error.is_none()
            && core_error.is_none()
            && let Some(error) = res.get("refresh_error").and_then(Value::as_str)
        {
            line.push_str(&format!("刷新目录失败：{}。", short(error, 80)));
        }
        return line;
    }

    let mut lines = Vec::new();
    lines.push(if ok {
        "更新完成".to_string()
    } else {
        "更新未全部完成".to_string()
    });
    if let Some(error) = res.get("refresh_error").and_then(Value::as_str) {
        lines.push(format!("· 刷新更新目录失败：{}", short(error, 160)));
    }
    if has_plugins {
        if let Some(error) = plugin_error {
            lines.push(format!("· 插件：更新失败：{}", short(error, 160)));
        } else if !applied.is_empty() {
            lines.push(format!(
                "· 插件：已更新 {} 项：{}",
                applied.len(),
                join_applied(&applied)
            ));
            if up_to_date > 0 {
                lines.push(format!("· 其余 {up_to_date} 个插件已是最新"));
            }
        } else if up_to_date > 0 {
            lines.push(format!("· 插件：已是最新（{up_to_date} 个）"));
        } else {
            lines.push("· 插件：没有可应用的更新".into());
        }
    }
    if !deferred.is_empty() {
        let parts: Vec<String> = deferred
            .iter()
            .map(|item| {
                format!(
                    "{} {} → {}",
                    item.get("id").and_then(Value::as_str).unwrap_or("插件"),
                    item.get("previous").and_then(Value::as_str).unwrap_or(""),
                    item.get("version").and_then(Value::as_str).unwrap_or("")
                )
            })
            .collect();
        lines.push(format!(
            "· 更新插件自身：{}，回复发出后自动安装",
            parts.join("、")
        ));
    }
    if !interesting.is_empty() {
        lines.push(format!(
            "· 跳过 {} 项：{}",
            interesting.len(),
            join_skipped(&interesting)
        ));
        if needs_confirm {
            lines.push(format!(
                "  发送「{prefix}更新 确认」可将需确认的插件一并更新。"
            ));
        }
    }
    if has_console {
        if let Some(error) = console_error {
            lines.push(format!("· 控制台页面：更新失败：{}", short(error, 160)));
        } else if console_updated {
            lines.push(format!("· 控制台页面：已更新到 v{console_version}"));
        } else if console.get("disabled").and_then(Value::as_bool) == Some(true) {
            lines.push("· 控制台页面：已在配置中关闭自动更新".into());
        } else if console.get("up_to_date").and_then(Value::as_bool) == Some(true) {
            lines.push("· 控制台页面：已是最新".into());
        } else {
            lines.push("· 控制台页面：没有可应用的更新".into());
        }
    }
    if has_core {
        if let Some(error) = core_error {
            lines.push(format!("· 宿主核心：更新失败：{}", short(error, 160)));
        } else if core.get("disabled").and_then(Value::as_bool) == Some(true) {
            lines.push("· 宿主核心：已在配置中关闭自动更新".into());
        } else if core_updated {
            if core_restarting {
                lines.push(format!(
                    "· 宿主核心：已下载 v{core_version}，稍后自动安全重启（失败会自动回滚）"
                ));
            } else {
                lines.push(format!(
                    "· 宿主核心：已下载 v{core_version}，请手动重启后生效"
                ));
            }
        } else if core_pending {
            lines.push(format!("· 宿主核心：v{core_version} 已下载，等待重启生效"));
        } else if core.get("up_to_date").and_then(Value::as_bool) == Some(true) {
            lines.push("· 宿主核心：已是最新".into());
        } else {
            lines.push("· 宿主核心：没有可应用的更新".into());
        }
    }
    lines.join("\n")
}

fn usage(prefix: &str) -> String {
    format!(
        "用法：{prefix}更新 [检查|状态|插件 [名称]|框架|页面|核心|确认|回滚|帮助]\n\
         · {prefix}更新：检查并应用安全更新（插件、控制台页面、宿主核心）\n\
         · {prefix}更新 检查：只查看可用更新\n\
         · {prefix}更新 插件 [名称]：更新全部或指定插件\n\
         · {prefix}更新 框架：更新控制台页面与宿主核心\n\
         · {prefix}更新 确认：连同跨主版本或新增权限的插件一并应用\n\
         · {prefix}更新 回滚：把宿主核心回退到上一版本\n\
         群聊仅群主、管理员或管理员名单可用；私聊可直接使用。"
    )
}

async fn submit_job(
    ctx: &PluginContext,
    event: &EventEnvelope,
    payload: Value,
    ack: &str,
) -> Result<(), ProtoError> {
    let op_key = if event.message_id.is_empty() {
        format!("update:{}", chrono::Utc::now().timestamp_millis())
    } else {
        format!("update:{}", event.message_id)
    };
    let opts = json!({
        "max_attempts": 1,
        "deadline_ms": 900_000u64,
        "priority": 20,
        "op_key": op_key,
    });
    let result = ctx.submit_job("system_update", payload, opts).await?;
    if result.get("existing").and_then(Value::as_bool) == Some(true) {
        let _ = ctx.send_text("上一次更新任务还在执行中，请稍候。").await;
        return Ok(());
    }
    let _ = ctx.send_text(ack).await;
    Ok(())
}

#[async_trait::async_trait]
impl Plugin for UpdatePlugin {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("update manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        let matched = cmd.name == "更新"
            || cmd.used.eq_ignore_ascii_case("升级")
            || cmd.used.eq_ignore_ascii_case("update");
        if !matched {
            return EventResult::default();
        }
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled {
            return EventResult::default();
        }
        let prefix = prefix(ctx);
        if !is_allowed(ctx, &cfg, &event).await {
            let _ = ctx
                .send_text("更新指令仅限群主、管理员或管理员名单使用；可在控制台「一键更新」的配置里添加管理员。")
                .await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let raw = cmd.args.trim();
        let mut force = false;
        let mut words: Vec<&str> = Vec::new();
        for word in raw.split_whitespace() {
            if matches!(word, "确认" | "强制")
                || word.eq_ignore_ascii_case("force")
                || word.eq_ignore_ascii_case("confirm")
            {
                force = true;
            } else {
                words.push(word);
            }
        }
        let head = words.first().copied().unwrap_or("");
        let rest = words.get(1..).map(|w| w.join(" ")).unwrap_or_default();
        let lower = head.to_lowercase();
        let mut reply: Option<String> = None;
        match lower.as_str() {
            "" | "全部" | "all" => {
                let payload = json!({
                    "action": "apply", "scope": "all",
                    "accept_major": force || cfg.accept_major,
                    "include_console": cfg.update_console,
                    "include_core": cfg.update_core,
                });
                if let Err(error) =
                    submit_job(ctx, &event, payload, "正在检查并更新，完成后回报结果。").await
                {
                    reply = Some(format!(
                        "无法启动更新任务：{}",
                        short(&err_text(&error), 120)
                    ));
                }
            }
            "检查" | "check" | "查" | "查看" => {
                let payload = json!({"action": "check"});
                if let Err(error) =
                    submit_job(ctx, &event, payload, "正在检查更新，完成后回报结果。").await
                {
                    reply = Some(format!(
                        "无法启动检查任务：{}",
                        short(&err_text(&error), 120)
                    ));
                }
            }
            "状态" | "status" | "版本" | "version" => {
                match ctx
                    .call_timeout("system_update", json!({"action": "status"}), 15_000)
                    .await
                {
                    Ok(res) => reply = Some(format_status(&res)),
                    Err(error) => {
                        reply = Some(format!(
                            "读取更新状态失败：{}",
                            short(&err_text(&error), 120)
                        ))
                    }
                }
            }
            "插件" | "plugins" | "plugin" => {
                let (scope, id) = if rest.trim().is_empty() {
                    ("plugins", Value::Null)
                } else {
                    ("plugin", json!(rest.trim()))
                };
                let payload = json!({
                    "action": "apply", "scope": scope, "id": id,
                    "accept_major": force || cfg.accept_major,
                });
                let ack = if rest.trim().is_empty() {
                    "正在更新插件，完成后回报结果。".to_string()
                } else {
                    format!(
                        "正在更新插件「{}」，完成后回报结果。",
                        short(rest.trim(), 30)
                    )
                };
                if let Err(error) = submit_job(ctx, &event, payload, &ack).await {
                    reply = Some(format!(
                        "无法启动插件更新：{}",
                        short(&err_text(&error), 120)
                    ));
                }
            }
            "框架" | "framework" | "系统" => {
                if !cfg.update_console && !cfg.update_core {
                    reply = Some(format!(
                        "控制台页面与宿主核心更新都已在配置中关闭；可用「{prefix}更新 页面」或「{prefix}更新 核心」单独更新。"
                    ));
                } else {
                    let payload = json!({
                        "action": "apply", "scope": "framework",
                        "include_console": cfg.update_console,
                        "include_core": cfg.update_core,
                        "accept_major": force || cfg.accept_major,
                    });
                    if let Err(error) =
                        submit_job(ctx, &event, payload, "正在更新框架，完成后回报结果。").await
                    {
                        reply = Some(format!(
                            "无法启动框架更新：{}",
                            short(&err_text(&error), 120)
                        ));
                    }
                }
            }
            "页面" | "控制台" | "console" => {
                let payload = json!({"action": "apply", "scope": "console"});
                if let Err(error) = submit_job(ctx, &event, payload, "正在更新控制台页面…").await
                {
                    reply = Some(format!(
                        "无法启动控制台更新：{}",
                        short(&err_text(&error), 120)
                    ));
                }
            }
            "核心" | "宿主" | "core" => {
                let payload = json!({"action": "apply", "scope": "core"});
                if let Err(error) = submit_job(
                    ctx,
                    &event,
                    payload,
                    "正在更新宿主核心，稍后会自动安全重启。",
                )
                .await
                {
                    reply = Some(format!(
                        "无法启动核心更新：{}",
                        short(&err_text(&error), 120)
                    ));
                }
            }
            "回滚" | "回滚核心" | "rollback" => {
                match ctx
                    .call_timeout("system_update", json!({"action": "rollback_core"}), 20_000)
                    .await
                {
                    Ok(res) => {
                        let core = res.get("core").cloned().unwrap_or(Value::Null);
                        let from = core.get("from").and_then(Value::as_str).unwrap_or("");
                        let to = core.get("to").and_then(Value::as_str).unwrap_or("上一版");
                        let restarting = core
                            .get("restarting")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        reply = Some(if restarting {
                            format!("核心回滚完成：v{from} → v{to}，约 1 秒后自动重启生效。")
                        } else {
                            format!("核心回滚完成：v{from} → v{to}，请手动重启知微后生效。")
                        });
                    }
                    Err(error) => {
                        reply = Some(format!("核心回滚失败：{}", short(&err_text(&error), 140)))
                    }
                }
            }
            "帮助" | "help" | "?" | "-h" | "--help" => reply = Some(usage(&prefix)),
            _ => {
                reply = Some(format!(
                    "无法识别「{}」。\n{}",
                    short(head, 24),
                    usage(&prefix)
                ))
            }
        }
        if let Some(text) = reply
            && !text.trim().is_empty()
            && let Err(error) = ctx.send_text(&text).await
        {
            ctx.log("warn", &format!("update command reply failed: {}", error));
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }

    async fn on_job(&self, ctx: &PluginContext, job: JobEnvelope) -> Result<Value, ProtoError> {
        if job.kind != "system_update" {
            return Err(ProtoError::new(
                "unsupported",
                format!("unknown update job kind {}", job.kind),
            ));
        }
        let payload = &job.payload;
        let action = payload
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("check");
        let mut service = json!({"action": action});
        for key in [
            "scope",
            "id",
            "accept_major",
            "include_console",
            "include_core",
            "refresh",
        ] {
            if let Some(value) = payload.get(key)
                && !value.is_null()
            {
                service[key] = value.clone();
            }
        }
        if action == "apply" {
            service["restart_delay_ms"] = json!(5000);
            service["defer_self_secs"] = json!(2);
        }
        let cfg = Config::from_value(&ctx.config());
        let prefix = prefix(ctx);
        match ctx.call_timeout("system_update", service, 900_000).await {
            Ok(res) => {
                let text = if action == "check" {
                    format_check(&res, &prefix)
                } else {
                    format_apply(&res, &prefix, cfg.reply_mode == "minimal")
                };
                if !text.trim().is_empty()
                    && let Err(error) = ctx.send_text(&text).await
                {
                    ctx.log("warn", &format!("send update result failed: {}", error));
                }
                Ok(json!({"ok": true, "reply": short(&text, 400)}))
            }
            Err(error) => {
                let text = format!("更新执行失败：{}", short(&err_text(&error), 200));
                let _ = ctx.send_text(&text).await;
                ctx.log("error", &format!("system_update {action} failed: {error}"));
                Ok(json!({"ok": false, "error": error.code}))
            }
        }
    }
}

fn main() {
    acumen_sdk::run(UpdatePlugin);
}
