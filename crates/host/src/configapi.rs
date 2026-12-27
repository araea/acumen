//! 控制台配置/备份/设置/迁移/日志辅助：统一配置写入路径、自动备份、脱敏与差异。

use crate::app::App;
use crate::config::{BotConfig, ChannelPolicy, ConsoleConfig, HostConfig, UpdateConfig};
use crate::instance::Instance;
use crate::util::{atomic_write, now_secs};
use acumen_proto::secret_like_key;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const KEEP_BACKUPS: usize = 40;
const MAX_BACKUP_BYTES: u64 = 8 * 1024 * 1024;

fn history_dir(instance: &Instance) -> PathBuf {
    instance.backups_dir().join("config-history")
}

fn sanitize_reason(reason: &str) -> String {
    let clean: String = reason
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if clean.is_empty() {
        "manual".into()
    } else {
        clean
    }
}

fn valid_backup_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains("..")
        && id.ends_with(".toml")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// 把当前 config.toml 原样备份到 backups/config-history/<ms>-<reason>.toml，保留最近 40 份。
pub fn backup_config(instance: &Instance, reason: &str) -> Result<Option<String>, String> {
    let path = instance.config_path();
    let Ok(meta) = std::fs::metadata(&path) else {
        return Ok(None);
    };
    if meta.len() == 0 || meta.len() > MAX_BACKUP_BYTES {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("read config: {e}"))?;
    let dir = history_dir(instance);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create backups dir: {e}"))?;
    let mut stamp = crate::util::now_ms();
    let reason_clean = sanitize_reason(reason);
    let mut name = format!("{:013}-{reason_clean}.toml", stamp);
    while dir.join(&name).exists() {
        stamp += 1;
        name = format!("{:013}-{reason_clean}.toml", stamp);
    }
    atomic_write(&dir.join(&name), &bytes, 0o600).map_err(|e| format!("write backup: {e}"))?;
    prune_backups(&dir);
    Ok(Some(name))
}

fn prune_backups(dir: &Path) {
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.ends_with(".toml").then(|| (name, e.path()))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files.into_iter().skip(KEEP_BACKUPS) {
        let _ = std::fs::remove_file(path);
    }
}

fn backup_meta(file: &str, path: &Path) -> Value {
    let meta = std::fs::metadata(path).ok();
    let created_at: i64 = file
        .split('-')
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let reason = file
        .split_once('-')
        .map(|x| x.1)
        .unwrap_or("")
        .trim_end_matches(".toml");
    json!({
        "id": file,
        "created_at": created_at,
        "reason": reason,
        "size": meta.as_ref().map(|m| m.len()).unwrap_or(0),
    })
}

pub fn list_backups(instance: &Instance) -> Vec<Value> {
    let dir = history_dir(instance);
    let mut files: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            valid_backup_id(&name).then(|| (name, e.path()))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files
        .into_iter()
        .map(|(name, path)| backup_meta(&name, &path))
        .collect()
}

fn read_backup(instance: &Instance, id: &str) -> Result<String, String> {
    if !valid_backup_id(id) {
        return Err("非法备份编号".into());
    }
    let path = history_dir(instance).join(id);
    if !path.is_file() {
        return Err("备份不存在".into());
    }
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_BACKUP_BYTES {
        return Err("备份过大".into());
    }
    std::fs::read_to_string(&path).map_err(|e| format!("read backup: {e}"))
}

/// 行级脱敏：配置行与已知密钥键名（含嵌套表/表头内联）的字符串值替换为 ********。
pub fn redact_toml_text(text: &str) -> String {
    text.lines()
        .map(redact_toml_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn redact_segment(seg: &str) -> String {
    if let Some((key, value)) = seg.split_once('=') {
        let key_clean = key.trim().trim_matches('"').trim_matches('\'');
        let last = key_clean.rsplit('.').next().unwrap_or(key_clean);
        if secret_like_key(last) && !value.trim().is_empty() {
            return format!("{} = \"********\"", key.trim_end());
        }
    }
    seg.to_string()
}

fn redact_toml_line(line: &str) -> String {
    let mut out = String::new();
    let mut seg = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in line.chars() {
        if quoted {
            seg.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
            continue;
        }
        if ch == '"' {
            quoted = true;
            seg.push(ch);
            continue;
        }
        if matches!(ch, ',' | '{' | '}') {
            out.push_str(&redact_segment(&seg));
            out.push(ch);
            seg.clear();
        } else {
            seg.push(ch);
        }
    }
    out.push_str(&redact_segment(&seg));
    out
}
fn lcs_diff(old: &[String], new: &[String], max_cells: usize) -> Vec<(&'static str, String)> {
    let n = old.len();
    let m = new.len();
    if n.saturating_mul(m) > max_cells {
        // 超大文件退化为集合差：只报新增/删除行，不保证顺序对齐。
        use std::collections::HashMap;
        let mut counts: HashMap<&str, i32> = HashMap::new();
        for l in old {
            *counts.entry(l.as_str()).or_default() -= 1;
        }
        for l in new {
            *counts.entry(l.as_str()).or_default() += 1;
        }
        let mut out = Vec::new();
        for l in new {
            let c = counts.get(l.as_str()).copied().unwrap_or(0);
            if c > 0 {
                out.push(("add", l.clone()));
            } else {
                out.push(("same", l.clone()));
            }
        }
        for l in old {
            let c = counts.get(l.as_str()).copied().unwrap_or(0);
            if c < 0 {
                out.push(("del", l.clone()));
            }
        }
        return out;
    }
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if old[i] == new[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if old[i] == new[j] {
            out.push(("same", old[i].clone()));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            out.push(("del", old[i].clone()));
            i += 1;
        } else {
            out.push(("add", new[j].clone()));
            j += 1;
        }
    }
    while i < n {
        out.push(("del", old[i].clone()));
        i += 1;
    }
    while j < m {
        out.push(("add", new[j].clone()));
        j += 1;
    }
    out
}

pub fn backup_detail(instance: &Instance, id: &str) -> Result<Value, String> {
    let backup = read_backup(instance, id)?;
    let current = std::fs::read_to_string(instance.config_path()).unwrap_or_default();
    let old_red = redact_toml_text(&backup);
    let cur_red = redact_toml_text(&current);
    let old_lines: Vec<String> = old_red.lines().map(str::to_string).collect();
    let cur_lines: Vec<String> = cur_red.lines().map(str::to_string).collect();
    let ops: Vec<Value> = lcs_diff(&old_lines, &cur_lines, 3_000_000)
        .into_iter()
        .map(|(op, text)| json!({"op": op, "text": text}))
        .collect();
    let meta = backup_meta(id, &history_dir(instance).join(id));
    Ok(json!({
        "ok": true, "id": id, "meta": meta,
        "backup_text": old_red, "current_text": cur_red,
        "diff": ops, "truncated": false,
    }))
}

pub async fn restore_backup(app: &Arc<App>, id: &str) -> Result<Value, String> {
    let text = read_backup(&app.instance, id)?;
    if text.trim().is_empty() {
        return Err("备份为空".into());
    }
    let cfg: HostConfig = toml::from_str(&text).map_err(|e| format!("备份配置解析失败：{e}"))?;
    let _txn: crate::gate::TxnTicket = app.txn.enter().await;
    // 跨进程 flock 只覆盖同步落盘临界区，进入 .await 前释放，避免阻塞 CLI 的 flock。
    let (previous, state) = {
        let _flock = app.instance.lock()?;
        let _ = backup_config(&app.instance, "pre-restore");
        let previous = std::fs::read_to_string(app.instance.config_path()).unwrap_or_default();
        atomic_write(&app.instance.config_path(), text.as_bytes(), 0o600)
            .map_err(|e| format!("restore config: {e}"))?;
        let state = crate::pkg::InstalledState::load(&app.instance)?;
        (previous, state)
    };
    if let Err(error) = app.rebuild_and_reconcile(cfg.clone(), state).await {
        {
            let _flock = app.instance.lock()?;
            let _ = atomic_write(&app.instance.config_path(), previous.as_bytes(), 0o600);
        }
        if let Ok(old_cfg) = HostConfig::load(&app.instance.config_path())
            && let Ok(old_state) = crate::pkg::InstalledState::load(&app.instance)
        {
            let _ = app.rebuild_and_reconcile(old_cfg, old_state).await;
        }
        return Err(format!("恢复后重建失败，已自动写回原配置：{error}"));
    }
    app.satori.restart(app).await;
    app.log_line(&format!("config restored from backup {id}"));
    let _ = app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("config:restore".into()),
            crate::db::SqlVal::Text(json!({"backup": id}).to_string()),
        ],
    );
    Ok(json!({"ok": true, "restored": id, "reason": "pre-restore backup created"}))
}

fn string_list(value: Option<&Value>, field: &str) -> Result<Option<Vec<String>>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let arr = value
        .as_array()
        .ok_or_else(|| format!("{field} 必须是字符串数组"))?;
    let mut out: Vec<String> = Vec::new();
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| format!("{field} 只能包含字符串"))?
            .trim();
        if s.is_empty() {
            continue;
        }
        if s.len() > 120 {
            return Err(format!("{field} 元素过长"));
        }
        if !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    }
    Ok(Some(out))
}

fn valid_hhmm(s: &str) -> bool {
    let Some((h, m)) = s.trim().split_once(':') else {
        return false;
    };
    if let (Ok(h), Ok(m)) = (h.parse::<u32>(), m.parse::<u32>()) {
        h <= 23 && m <= 59
    } else {
        false
    }
}

fn validate_bind(bind: &str) -> Result<String, String> {
    let b = bind.trim();
    let b = if b.is_empty() || b == "localhost" {
        "127.0.0.1"
    } else {
        b
    };
    if b.starts_with("127.") || b == "::1" || b == "[::1]" {
        Ok(b.to_string())
    } else {
        Err("console.bind 只允许回环地址（127.0.0.1 / ::1）".into())
    }
}

fn apply_update_fields(update: &mut UpdateConfig, body: &Value) -> Result<bool, String> {
    let mut changed = false;
    if let Some(v) = body.get("auto").and_then(Value::as_bool)
        && update.auto != v
    {
        update.auto = v;
        changed = true;
    }
    if let Some(v) = body.get("channel").and_then(Value::as_str) {
        let v = v.trim();
        if v.is_empty()
            || v.len() > 32
            || !v
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err("update.channel 不合法".into());
        }
        if update.channel != v {
            update.channel = v.to_string();
            changed = true;
        }
    }
    if let Some(list) = string_list(body.get("repositories"), "update.repositories")? {
        for repo in &list {
            if !(repo.starts_with("https://") || repo.starts_with("http://")) || repo.len() > 512 {
                return Err(format!("更新源必须是 http(s) 地址：{repo}"));
            }
        }
        if update.repositories != list {
            update.repositories = list;
            changed = true;
        }
    }
    if let Some(v) = body.get("window_start").and_then(Value::as_str) {
        if !valid_hhmm(v) {
            return Err("window_start 需要 HH:MM".into());
        }
        let v = v.trim();
        if update.window_start != v {
            update.window_start = v.to_string();
            changed = true;
        }
    }
    if let Some(v) = body.get("window_end").and_then(Value::as_str) {
        if !valid_hhmm(v) {
            return Err("window_end 需要 HH:MM".into());
        }
        let v = v.trim();
        if update.window_end != v {
            update.window_end = v.to_string();
            changed = true;
        }
    }
    if let Some(v) = body.get("jitter_seconds").and_then(Value::as_u64) {
        let v = v.min(86_400);
        if update.jitter_seconds != v {
            update.jitter_seconds = v;
            changed = true;
        }
    }
    if let Some(v) = body.get("check_interval_minutes").and_then(Value::as_u64) {
        let v = v.clamp(5, 10_080);
        if update.check_interval_minutes != v {
            update.check_interval_minutes = v;
            changed = true;
        }
    }
    Ok(changed)
}

/// 统一设置视图：全部脱敏，凭据只回 token_set/占位。
pub fn settings_view(app: &App) -> Value {
    let cfg = app.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let modules = app.satori.module_snapshots();
    let bots: Vec<Value> = cfg
        .bots
        .iter()
        .map(|b| {
            let spec = b
                .module
                .as_deref()
                .and_then(crate::satori_module::known_module);
            let module_status = spec.and_then(|spec| modules.iter().find(|m| m.id == spec.id));
            json!({
                "id": b.id, "enabled": b.enabled, "protocol": b.protocol, "url": b.url,
                "module": b.module, "token_set": !b.token.trim().is_empty(),
                "follows_module": spec.is_some() && b.url.trim().is_empty(),
                "module_status": module_status,
            })
        })
        .collect();
    let channels: BTreeMap<String, Value> = cfg
        .channels
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                json!({
                    "white": v.white, "black": v.black,
                }),
            )
        })
        .collect();
    let console_token_set = !cfg.console.token.trim().is_empty()
        || app.instance.state_dir().join("console-token").exists();
    json!({
        "ok": true,
        "settings": {
            "instance_name": cfg.instance_name,
            "command_prefix": cfg.command_prefix,
            "bots": bots,
            "global_filter": cfg.global_filter,
            "channels": channels,
            "update": cfg.update,
            "console": {
                "enabled": cfg.console.enabled, "bind": cfg.console.bind, "port": cfg.console.port,
                "dev_assets": cfg.console.dev_assets, "token_set": console_token_set,
            },
            "paths": {
                "root": app.instance.root, "config": app.instance.config_path(),
                "data": app.instance.data_dir(), "logs": app.instance.logs_dir(),
                "backups": app.instance.backups_dir(),
            },
        },
        "modules": modules,
        "module_error": app.satori.module_probe_error(),
        "backups": list_backups(&app.instance),
    })
}

pub async fn apply_settings(
    app: &Arc<App>,
    body: &Value,
    audit_action: &str,
) -> Result<Value, String> {
    let _txn: crate::gate::TxnTicket = app.txn.enter().await;
    // 跨进程 flock 只覆盖同步落盘临界区，进入 .await（worker 重建）前释放。
    let (cfg, state, changed, backup) = {
        let _flock = app.instance.lock()?;
        let mut cfg = HostConfig::load(&app.instance.config_path())?;
        let original = cfg.clone();
        let mut changed = Vec::new();
        if let Some(v) = body.get("instance_name").and_then(Value::as_str) {
            let v = v.trim();
            if v.is_empty() || v.chars().count() > 80 {
                return Err("instance_name 需为 1–80 个字符".into());
            }
            if cfg.instance_name != v {
                cfg.instance_name = v.to_string();
                changed.push("instance_name");
            }
        }
        if let Some(list) = string_list(body.get("command_prefix"), "command_prefix")? {
            if list.is_empty() {
                return Err("command_prefix 至少保留一个前缀".into());
            }
            if list.len() > 8 || list.iter().any(|p| p.chars().count() > 8) {
                return Err("command_prefix 最多 8 个且每个不超过 8 字符".into());
            }
            if cfg.command_prefix != list {
                cfg.command_prefix = list;
                changed.push("command_prefix");
            }
        }
        if let Some(gf) = body.get("global_filter").and_then(Value::as_object) {
            let mut next = cfg.global_filter.clone();
            if let Some(v) = gf.get("enable_blacklist").and_then(Value::as_bool) {
                next.enable_blacklist = v;
            }
            if let Some(v) = gf.get("enable_whitelist").and_then(Value::as_bool) {
                next.enable_whitelist = v;
            }
            if let Some(v) = string_list(gf.get("blacklist"), "global_filter.blacklist")? {
                next.blacklist = v;
            }
            if let Some(v) = string_list(gf.get("whitelist"), "global_filter.whitelist")? {
                next.whitelist = v;
            }
            if next.enable_whitelist && next.enable_blacklist {
                return Err("全局过滤不能同时开启白名单与黑名单".into());
            }
            if serde_json::to_value(&next).ok() != serde_json::to_value(&cfg.global_filter).ok() {
                cfg.global_filter = next;
                changed.push("global_filter");
            }
        }
        if let Some(channels) = body.get("channels").and_then(Value::as_object) {
            let mut next: std::collections::HashMap<String, ChannelPolicy> = cfg.channels.clone();
            for (feature, val) in channels {
                if feature.is_empty()
                    || feature.len() > 64
                    || !feature.chars().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-'
                    })
                {
                    return Err(format!("非法功能名：{feature}"));
                }
                let obj = val
                    .as_object()
                    .ok_or_else(|| format!("channels.{feature} 必须是对象"))?;
                let mut policy = next.get(feature).cloned().unwrap_or_default();
                if let Some(v) =
                    string_list(obj.get("white"), &format!("channels.{feature}.white"))?
                {
                    policy.white = v;
                }
                if let Some(v) =
                    string_list(obj.get("black"), &format!("channels.{feature}.black"))?
                {
                    policy.black = v;
                }
                if obj.get("remove").and_then(Value::as_bool) == Some(true)
                    && policy.white.is_empty()
                    && policy.black.is_empty()
                {
                    next.remove(feature);
                } else {
                    next.insert(feature.clone(), policy);
                }
            }
            if serde_json::to_value(&next).ok() != serde_json::to_value(&cfg.channels).ok() {
                cfg.channels = next;
                changed.push("channels");
            }
        }
        if let Some(update) = body.get("update")
            && apply_update_fields(&mut cfg.update, update)?
        {
            changed.push("update");
        }
        if let Some(obj) = body.get("update_settings").and_then(Value::as_object)
            && apply_update_fields(&mut cfg.update, &Value::Object(obj.clone()))?
        {
            changed.push("update");
        }
        if apply_update_fields(&mut cfg.update, body)? {
            changed.push("update");
        }
        changed.sort();
        changed.dedup();
        if let Some(console) = body.get("console").and_then(Value::as_object) {
            let mut next: ConsoleConfig = cfg.console.clone();
            if let Some(v) = console.get("enabled").and_then(Value::as_bool) {
                next.enabled = v;
            }
            if let Some(v) = console.get("bind").and_then(Value::as_str) {
                next.bind = validate_bind(v)?;
            }
            if let Some(v) = console.get("port").and_then(Value::as_u64) {
                if !(1..=65535).contains(&v) {
                    return Err("console.port 超出范围".into());
                }
                next.port = v as u16;
            }
            if let Some(v) = console.get("dev_assets") {
                if v.is_null() {
                    next.dev_assets = None;
                } else if let Some(s) = v.as_str() {
                    let s = s.trim();
                    if s.len() > 512 {
                        return Err("dev_assets 路径过长".into());
                    }
                    next.dev_assets = if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    };
                }
            }
            if serde_json::to_value(&next).ok() != serde_json::to_value(&cfg.console).ok() {
                cfg.console = next;
                changed.push("console");
            }
        }
        if let Some(bots) = body.get("bots").and_then(Value::as_array) {
            let old: BTreeMap<String, BotConfig> = cfg
                .bots
                .iter()
                .cloned()
                .map(|b| (b.id.clone(), b))
                .collect();
            let old_by_pos: Vec<BotConfig> = cfg.bots.clone();
            let mut next: Vec<BotConfig> = Vec::new();
            for (idx, item) in bots.iter().enumerate() {
                let obj = item
                    .as_object()
                    .ok_or_else(|| "bots 元素必须是对象".to_string())?;
                let id = obj
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if id.is_empty()
                    || id.len() > 32
                    || !id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                {
                    return Err(format!("bot id 不合法：{id}"));
                }
                if next.iter().any(|b| b.id == id) {
                    return Err(format!("bot id 重复：{id}"));
                }
                let prev = old
                    .get(&id)
                    .cloned()
                    .or_else(|| old_by_pos.get(idx).cloned().filter(|b| b.id == id))
                    .unwrap_or_default();
                let mut bot = prev.clone();
                bot.id = id.clone();
                if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
                    bot.enabled = v;
                }
                if let Some(v) = obj.get("protocol").and_then(Value::as_str) {
                    let p = v.trim().to_ascii_lowercase();
                    if !matches!(p.as_str(), "satori" | "console") {
                        return Err(format!("bot {id} protocol 不支持：{v}"));
                    }
                    bot.protocol = p;
                }
                if let Some(v) = obj.get("url").and_then(Value::as_str) {
                    let url = v.trim();
                    if url.len() > 512 {
                        return Err(format!("bot {id} url 过长"));
                    }
                    if !url.is_empty()
                        && !(url.starts_with("http://")
                            || url.starts_with("https://")
                            || url.starts_with("ws://")
                            || url.starts_with("wss://"))
                    {
                        return Err(format!("bot {id} url 必须是 http(s) 地址"));
                    }
                    bot.url = url.to_string();
                }
                if let Some(v) = obj.get("module") {
                    let s = v.as_str().unwrap_or("").trim();
                    bot.module = if s.is_empty() {
                        None
                    } else {
                        Some(s.to_string())
                    };
                }
                if obj.get("token_clear").and_then(Value::as_bool) == Some(true) {
                    bot.token.clear();
                }
                if let Some(v) = obj.get("token").and_then(Value::as_str) {
                    let t = v.trim();
                    if t != "********" && !t.is_empty() {
                        bot.token = t.to_string();
                    } else if t.is_empty() && prev.id.is_empty() {
                        bot.token = String::new();
                    }
                }
                next.push(bot);
            }
            if cfg.bots.len() != next.len()
                || cfg.bots.iter().zip(next.iter()).any(|(a, b)| {
                    a.id != b.id
                        || a.enabled != b.enabled
                        || a.protocol != b.protocol
                        || a.url != b.url
                        || a.module != b.module
                        || a.token != b.token
                })
            {
                cfg.bots = next;
                changed.push("bots");
            }
        }
        let reconnect_only = body
            .get("reconnect")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if changed.is_empty() {
            if reconnect_only {
                app.satori.restart(app).await;
                app.log_line("satori connections restart requested from console");
                let _ = app.db.execute(
                    "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                    &[
                        crate::db::SqlVal::Int(now_secs()),
                        crate::db::SqlVal::Text("console".into()),
                        crate::db::SqlVal::Text("settings:reconnect".into()),
                        crate::db::SqlVal::Text("{}".into()),
                    ],
                );
            }
            let mut view = settings_view(app);
            view["changed"] = json!([]);
            view["satori_restarted"] = json!(reconnect_only);
            view["restart_required"] = json!(false);
            if reconnect_only {
                view["reconnected"] = json!(true);
            }
            return Ok(view);
        }
        // 序列化回环校验（失败不落盘）
        let text = toml::to_string_pretty(&cfg).map_err(|e| format!("serialize config: {e}"))?;
        toml::from_str::<HostConfig>(&text)
            .map_err(|e| format!("config round-trip validation failed: {e}"))?;
        let _ = original;
        let backup = backup_config(&app.instance, audit_action)?;
        atomic_write(&app.instance.config_path(), text.as_bytes(), 0o600)
            .map_err(|e| format!("write config: {e}"))?;
        let state = crate::pkg::InstalledState::load(&app.instance)?;
        (cfg, state, changed, backup)
    };
    app.rebuild_and_reconcile(cfg.clone(), state).await?;
    // 只有连接配置（bots）变化才重启 Satori 连接：改前缀、黑白名单、主题、更新源不应导致 QQ/微信掉线重连。
    let satori_changed = changed.contains(&"bots");
    if satori_changed {
        app.satori.restart(app).await;
    }
    let restart_required = changed.contains(&"console");
    app.log_line(&format!("settings updated: {}", changed.join(",")));
    let _ = app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text(format!("settings:{audit_action}")),
            crate::db::SqlVal::Text(json!({"changed": changed, "backup": backup}).to_string()),
        ],
    );
    let mut view = settings_view(app);
    view["changed"] = json!(changed);
    view["satori_restarted"] = json!(satori_changed);
    view["restart_required"] = json!(restart_required);
    view["backup"] = json!(backup);
    Ok(view)
}

/// 迁移状态与只读核验：优先 2.x 迁移记录，其次 1.x 迁移记录。
pub fn migration_status(instance: &Instance) -> Value {
    let v2_path = instance.state_dir().join("migration2.json");
    let v1_path = instance.state_dir().join("migration.json");
    let v2 = std::fs::read_to_string(&v2_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let v1 = std::fs::read_to_string(&v1_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    json!({
        "ok": true,
        "v2": v2, "v2_present": v2_path.exists(),
        "v1": v1, "v1_present": v1_path.exists(),
        "plans_dir": instance.migration_dir().join("plans").to_string_lossy(),
        "rollback_requires_stop": true,
    })
}

pub fn migration_verify(instance: &Instance) -> Value {
    if instance.state_dir().join("migration2.json").exists() {
        match crate::migrate_packages::verify(instance) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "kind": "v2", "error": e}),
        }
    } else if instance.state_dir().join("migration.json").exists() {
        match crate::migrate_monolith::verify(instance) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "kind": "v1", "error": e}),
        }
    } else {
        json!({"ok": false, "error": "该实例没有迁移记录（全新安装）"})
    }
}

pub struct LogsQuery {
    pub file: Option<String>,
    pub limit: usize,
    pub query: String,
    pub level: String,
}

pub fn line_level(line: &str) -> &'static str {
    let lower = line.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("failed") || lower.contains("panic") {
        "error"
    } else if lower.contains("warn") {
        "warn"
    } else if lower.contains("debug") {
        "debug"
    } else {
        "info"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_redaction_covers_secret_keys_and_keeps_other_values() {
        let text = "[plugins.oai.providers.deepseek]\napi_base = \"https://api.deepseek.com\"\napi_key = \"sk-live\"\nmax_tokens = 4096\n[console]\ntoken = \"secret-token\"\nport = 7802\nextra = { api_key = \"sk-inline\", cookie = \"a=1,b=2\", marker = \"keep\" }\n";
        let red = redact_toml_text(text);
        assert!(red.contains("api_base = \"https://api.deepseek.com\""));
        assert!(red.contains("api_key = \"********\""));
        assert!(red.contains("max_tokens = 4096"));
        assert!(red.contains("token = \"********\""));
        assert!(red.contains("port = 7802"));
        assert!(red.contains("marker = \"keep\""));
        assert!(
            !red.contains("sk-live")
                && !red.contains("secret-token")
                && !red.contains("sk-inline")
                && !red.contains("b=2")
        );
        assert!(red.contains("extra = { api_key = \"********\""));
        assert!(red.contains("cookie = \"********\""));
        // 普通含逗号的字符串不被拆坏
        let plain = redact_toml_text("notice = \"hello, world, ok\"\n");
        assert_eq!(plain, "notice = \"hello, world, ok\"");
    }

    #[test]
    fn diff_reports_added_and_removed_lines() {
        let old: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let new: Vec<String> = ["a", "x", "c", "d"].iter().map(|s| s.to_string()).collect();
        let ops = lcs_diff(&old, &new, 100);
        assert!(ops.iter().any(|(op, t)| *op == "del" && t == "b"));
        assert!(ops.iter().any(|(op, t)| *op == "add" && t == "x"));
        assert!(ops.iter().any(|(op, t)| *op == "add" && t == "d"));
        assert!(ops.iter().any(|(op, t)| *op == "same" && t == "a"));
    }
}
