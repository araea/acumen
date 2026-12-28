//! acumen config：与 Web/控制台同一份 config.toml 与校验规则的命令行配置入口。
//! 写入前统一校验、自动备份、原子落盘；不打印密钥正文。

use crate::config::HostConfig;
use crate::instance::Instance;
use crate::util::atomic_write;
use acumen_proto::{ConfigReport, validate_config};
use serde_json::Value as Json;
use std::path::PathBuf;

fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn positionals(rest: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for item in rest {
        if skip {
            skip = false;
            continue;
        }
        if item == "--root" {
            skip = true;
            continue;
        }
        if item.starts_with("--") {
            continue;
        }
        out.push(item.clone());
    }
    out
}

fn toml_to_json(value: &toml::Value) -> Json {
    match value {
        toml::Value::String(s) => Json::String(s.clone()),
        toml::Value::Integer(i) => Json::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        toml::Value::Boolean(b) => Json::Bool(*b),
        toml::Value::Datetime(d) => Json::String(d.to_string()),
        toml::Value::Array(items) => Json::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Json::Object(
            table
                .iter()
                .map(|(k, v)| (k.clone(), toml_to_json(v)))
                .collect(),
        ),
    }
}

fn json_to_toml(value: &Json) -> Option<toml::Value> {
    Some(match value {
        Json::Null => return None,
        Json::Bool(b) => toml::Value::Boolean(*b),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                toml::Value::Integer(i)
            } else {
                toml::Value::Float(n.as_f64()?)
            }
        }
        Json::String(s) => toml::Value::String(s.clone()),
        Json::Array(items) => toml::Value::Array(items.iter().filter_map(json_to_toml).collect()),
        Json::Object(map) => toml::Value::Table(
            map.iter()
                .filter_map(|(k, v)| json_to_toml(v).map(|t| (k.clone(), t)))
                .collect(),
        ),
    })
}

fn parse_cli_value(raw: &str) -> Result<toml::Value, String> {
    match serde_json::from_str::<Json>(raw) {
        Ok(Json::Null) => Err("不能写入 null；删除键请用 config unset".into()),
        Ok(j) => json_to_toml(&j).ok_or_else(|| "无法转换为 TOML 值".into()),
        Err(_) => Ok(toml::Value::String(raw.to_string())),
    }
}

fn navigate<'a>(root: &'a toml::Value, path: &[&str]) -> Option<&'a toml::Value> {
    let mut cur = root;
    for seg in path {
        cur = match cur {
            toml::Value::Table(t) => t.get(*seg)?,
            toml::Value::Array(a) => a.get(seg.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn set_at(root: &mut toml::Value, path: &[&str], new_value: toml::Value) -> Result<(), String> {
    if path.is_empty() {
        return Err("配置路径为空".into());
    }
    if path.len() == 1 {
        return match root {
            toml::Value::Table(t) => {
                t.insert(path[0].to_string(), new_value);
                Ok(())
            }
            _ => Err("目标父级不是表".into()),
        };
    }
    let head = path[0];
    match root {
        toml::Value::Table(t) => {
            if !t.contains_key(head) {
                t.insert(head.to_string(), toml::Value::Table(toml::Table::new()));
            }
            let Some(child) = t.get_mut(head) else {
                return Err("目标父级不是表".into());
            };
            set_at(child, &path[1..], new_value)
        }
        toml::Value::Array(a) => {
            let idx = head
                .parse::<usize>()
                .map_err(|_| format!("数组下标无效：{head}"))?;
            let Some(child) = a.get_mut(idx) else {
                return Err(format!("数组下标越界：{idx}"));
            };
            set_at(child, &path[1..], new_value)
        }
        _ => Err(format!("路径 {head} 的父级不是表或数组")),
    }
}

fn unset_at(root: &mut toml::Value, path: &[&str]) -> Result<bool, String> {
    if path.is_empty() {
        return Err("配置路径为空".into());
    }
    if path.len() == 1 {
        return match root {
            toml::Value::Table(t) => Ok(t.remove(path[0]).is_some()),
            _ => Err("目标父级不是表".into()),
        };
    }
    let head = path[0];
    match root {
        toml::Value::Table(t) => match t.get_mut(head) {
            Some(child) => unset_at(child, &path[1..]),
            None => Ok(false),
        },
        toml::Value::Array(a) => {
            let idx = head
                .parse::<usize>()
                .map_err(|_| format!("数组下标无效：{head}"))?;
            match a.get_mut(idx) {
                Some(child) => unset_at(child, &path[1..]),
                None => Ok(false),
            }
        }
        _ => Err("路径父级不是表".into()),
    }
}

fn validate_host_semantics(cfg: &HostConfig) -> Vec<String> {
    let mut errors = Vec::new();
    if cfg.instance_name.trim().is_empty() {
        errors.push("instance_name 不能为空".into());
    }
    if cfg.command_prefix.is_empty() || cfg.command_prefix.iter().any(|p| p.trim().is_empty()) {
        errors.push("command_prefix 至少一个非空前缀".into());
    }
    if cfg.console.bind != "localhost"
        && !cfg.console.bind.is_empty()
        && !(cfg.console.bind.starts_with("127.")
            || cfg.console.bind == "::1"
            || cfg.console.bind == "[::1]")
    {
        errors.push(format!(
            "console.bind 只允许回环地址（当前 {}）",
            cfg.console.bind
        ));
    }
    let hhmm = |s: &str| {
        s.split_once(':')
            .map(|(h, m)| {
                h.parse::<u32>()
                    .ok()
                    .zip(m.parse::<u32>().ok())
                    .is_some_and(|(h, m)| h <= 23 && m <= 59)
            })
            .unwrap_or(false)
    };
    if !hhmm(&cfg.update.window_start) {
        errors.push(format!(
            "update.window_start 需要 HH:MM（当前 {}）",
            cfg.update.window_start
        ));
    }
    if !hhmm(&cfg.update.window_end) {
        errors.push(format!(
            "update.window_end 需要 HH:MM（当前 {}）",
            cfg.update.window_end
        ));
    }
    for repo in &cfg.update.repositories {
        if !(repo.starts_with("https://") || repo.starts_with("http://")) {
            errors.push(format!("update.repositories 含非 http(s) 地址：{repo}"));
        }
    }
    for bot in &cfg.bots {
        if bot.enabled && bot.protocol == "satori" && bot.url.trim().is_empty() {
            match bot
                .module
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
            {
                None => errors.push(format!("bot {} 已启用但缺少 url 或 module", bot.id)),
                Some(module) if crate::satori_module::known_module(module).is_none() => {
                    errors.push(format!(
                        "bot {} 使用未知模块 {module}（支持 satori_qq、satori_wx）",
                        bot.id
                    ));
                }
                Some(_) => {}
            }
        }
    }
    errors
}

struct Validation {
    errors: Vec<String>,
    warnings: Vec<String>,
    features: usize,
}

fn validate_all(inst: &Instance, cfg: &HostConfig) -> Validation {
    let mut errors = validate_host_semantics(cfg);
    let mut warnings = Vec::new();
    let mut features = 0usize;
    match crate::pkg::InstalledState::load(inst) {
        Ok(state) => {
            for pkg in state.packages.values() {
                for feature in pkg.manifest.feature_ids() {
                    let table = cfg.plugin_table(&feature);
                    let raw = toml_to_json(&toml::Value::Table(table));
                    let report: ConfigReport = validate_config(&pkg.manifest.config, &raw);
                    features += 1;
                    for e in report.errors {
                        errors.push(format!("{feature}.{}: {}", e.key, e.message));
                    }
                    for w in report.warnings {
                        warnings.push(format!("{feature}: {w}"));
                    }
                }
            }
        }
        Err(error) => errors.push(format!("读取已安装包失败：{error}")),
    }
    Validation {
        errors,
        warnings,
        features,
    }
}

fn parse_config_text(text: &str) -> Result<toml::Value, String> {
    let value: toml::Value =
        toml::from_str(text).map_err(|e| format!("config.toml 解析失败：{e}"))?;
    if !value.is_table() {
        return Err("config.toml 顶层必须是表".into());
    }
    // 用 HostConfig 再做结构回环校验
    let _: HostConfig = toml::from_str(text).map_err(|e| format!("config.toml 结构无效：{e}"))?;
    Ok(value)
}

fn save_validated(inst: &Instance, text: &str, reason: &str) -> Result<Option<String>, String> {
    let cfg: HostConfig = toml::from_str(text).map_err(|e| format!("配置结构校验失败：{e}"))?;
    let v = validate_all(inst, &cfg);
    if !v.errors.is_empty() {
        return Err(format!("配置校验失败，未写入：\n{}", v.errors.join("\n")));
    }
    let backup = crate::configapi::backup_config(inst, reason)?;
    atomic_write(&inst.config_path(), text.as_bytes(), 0o600)
        .map_err(|e| format!("写入 config.toml 失败：{e}"))?;
    Ok(backup)
}

fn print_toml_value(value: &toml::Value, path: &[&str]) -> String {
    let is_secret = path
        .last()
        .is_some_and(|k| acumen_proto::secret_like_key(k));
    if is_secret {
        return match value {
            toml::Value::String(s) if s.is_empty() => "\"\"".into(),
            _ => "\"********\"".into(),
        };
    }
    let json = toml_to_json(value);
    let redacted = acumen_proto::redact_value(&[], &json);
    match &redacted {
        Json::String(s) => s.clone(),
        Json::Bool(b) => b.to_string(),
        Json::Number(n) => n.to_string(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}

pub fn cmd(rest: &[String]) -> Result<u32, String> {
    let inst = Instance::resolve(flag_value(rest, "--root").as_deref())?;
    inst.init()?;
    let pos = positionals(rest);
    let sub = pos.first().map(String::as_str).unwrap_or("show");
    let cfg_path: PathBuf = inst.config_path();
    let text = std::fs::read_to_string(&cfg_path).unwrap_or_default();
    match sub {
        "show" | "get" => {
            let path = pos.get(1).map(|s| s.as_str());
            if let Some(path) = path {
                let segs: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
                let root = parse_config_text(&text)?;
                let Some(value) = navigate(&root, &segs) else {
                    return Err(format!("找不到配置键：{path}"));
                };
                println!("{}", print_toml_value(value, &segs));
            } else {
                println!("{}", crate::configapi::redact_toml_text(&text));
            }
            Ok(0)
        }
        "validate" => {
            let cfg: HostConfig =
                toml::from_str(&text).map_err(|e| format!("config.toml 解析失败：{e}"))?;
            let v = validate_all(&inst, &cfg);
            for w in &v.warnings {
                println!("warning: {w}");
            }
            if v.errors.is_empty() {
                println!("ok：宿主设置与 {} 个插件功能配置校验通过", v.features);
                Ok(0)
            } else {
                for e in &v.errors {
                    eprintln!("error: {e}");
                }
                println!("校验失败：{} 项错误", v.errors.len());
                Ok(1)
            }
        }
        "set" => {
            let path = pos
                .get(1)
                .ok_or("用法：acumen config set <路径> <TOML/JSON 值>")?;
            let raw = pos
                .get(2)
                .ok_or("用法：acumen config set <路径> <值>（多个词请加引号）")?;
            let segs: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
            let mut root = parse_config_text(&text)?;
            let value = parse_cli_value(raw)?;
            set_at(&mut root, &segs, value)?;
            let out = toml::to_string_pretty(&root).map_err(|e| format!("序列化配置失败：{e}"))?;
            let backup = save_validated(&inst, &out, "cli-set")?;
            println!(
                "已更新 {path}（备份：{}）",
                backup.clone().unwrap_or_else(|| "无".into())
            );
            if path == "bots" || path.starts_with("bots.") || path.starts_with("console") {
                println!(
                    "提示：控制台监听与账号连接改动需要 acumen restart 后生效；其余字段已热加载"
                );
            } else {
                println!("提示：配置监视会自动热加载插件与路由");
            }
            Ok(0)
        }
        "unset" => {
            let path = pos.get(1).ok_or("用法：acumen config unset <路径>")?;
            let segs: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
            let mut root = parse_config_text(&text)?;
            let removed = unset_at(&mut root, &segs)?;
            if !removed {
                return Err(format!("配置键不存在：{path}"));
            }
            let out = toml::to_string_pretty(&root).map_err(|e| format!("序列化配置失败：{e}"))?;
            let backup = save_validated(&inst, &out, "cli-unset")?;
            println!(
                "已删除 {path}（备份：{}）",
                backup.clone().unwrap_or_else(|| "无".into())
            );
            Ok(0)
        }
        "backups" | "list-backups" => {
            let backups = crate::configapi::list_backups(&inst);
            if backups.is_empty() {
                println!("暂无配置备份");
                return Ok(0);
            }
            for b in backups {
                let ts = b.get("created_at").and_then(Json::as_i64).unwrap_or(0);
                println!(
                    "{}  {:<16}  {:>8} B",
                    b.get("id").and_then(Json::as_str).unwrap_or(""),
                    b.get("reason").and_then(Json::as_str).unwrap_or(""),
                    b.get("size").and_then(Json::as_u64).unwrap_or(0)
                );
                let _ = ts;
            }
            Ok(0)
        }
        "restore" | "rollback" => {
            let id = pos.get(1).ok_or("用法：acumen config restore <备份编号>")?;
            let _detail = crate::configapi::backup_detail(&inst, id)
                .map_err(|e| format!("读取备份失败：{e}"))?;
            let raw_backup = {
                let dir = inst.backups_dir().join("config-history");
                std::fs::read_to_string(dir.join(id))
                    .map_err(|e| format!("读取备份文件失败：{e}"))?
            };
            let _ = backup_config_validate(&raw_backup)?;
            let prev_backup = save_validated(&inst, &raw_backup, "pre-restore")?;
            println!(
                "已恢复备份 {id}（恢复前已备份当前配置：{}）",
                prev_backup.clone().unwrap_or_else(|| "无".into())
            );
            println!("提示：账号连接与控制台监听改动需要 acumen restart 后生效");
            Ok(0)
        }
        "diff" => {
            let id = pos.get(1).ok_or("用法：acumen config diff <备份编号>")?;
            let detail = crate::configapi::backup_detail(&inst, id)
                .map_err(|e| format!("读取备份失败：{e}"))?;
            for op in detail
                .get("diff")
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let kind = op.get("op").and_then(Json::as_str).unwrap_or("same");
                let text = op.get("text").and_then(Json::as_str).unwrap_or("");
                let mark = match kind {
                    "add" => '+',
                    "del" => '-',
                    _ => ' ',
                };
                println!("{mark} {text}");
            }
            Ok(0)
        }
        "path" => {
            println!("{}", cfg_path.display());
            Ok(0)
        }
        "help" | "--help" | "-h" => {
            println!(
                "用法：acumen config [--root <实例>] <子命令>\n  show [路径]            打印脱敏配置或某个键\n  set <路径> <值>        校验后写入（值按 JSON 解析，失败按字符串）\n  unset <路径>           删除键\n  validate               宿主 + 全部已安装插件 schema 校验\n  backups                列出配置备份\n  diff <编号>            查看脱敏差异\n  restore <编号>         恢复备份（先自动备份当前）"
            );
            Ok(0)
        }
        other => Err(format!("unknown config subcommand: {other}")),
    }
}

fn backup_config_validate(text: &str) -> Result<HostConfig, String> {
    toml::from_str::<HostConfig>(text).map_err(|e| format!("备份内容无法解析为配置：{e}"))
}
