//! 本机 Satori 模块（知弦 satori-qq / 知言 satori-wx）联动。
//!
//! 两个模块把端口与令牌保存在 root 才可读的模块目录里；用户只需要启用账号，
//! Acumen 在连接前自动读取当前端口与令牌，用户手动改过令牌时仍以配置为准。

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub struct ModuleSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    pub default_port: u16,
    pub json: bool,
}

pub const SPECS: [ModuleSpec; 2] = [
    ModuleSpec {
        id: "satori_qq",
        label: "知弦 · QQ",
        file: "config.json",
        default_port: 3001,
        json: true,
    },
    ModuleSpec {
        id: "satori_wx",
        label: "知言 · 微信",
        file: "satori-wx.conf",
        default_port: 5601,
        json: false,
    },
];

pub fn known_module(id: &str) -> Option<&'static ModuleSpec> {
    let id = id.trim();
    SPECS.iter().find(|spec| spec.id == id)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModuleState {
    pub installed: bool,
    pub disabled: bool,
    pub readable: bool,
    pub port: Option<u16>,
    pub token: Option<String>,
}

impl ModuleState {
    pub fn effective_port(&self, default_port: u16) -> u16 {
        self.port.unwrap_or(default_port)
    }

    pub fn endpoint(&self, spec: &ModuleSpec) -> String {
        format!(
            "http://127.0.0.1:{}",
            self.effective_port(spec.default_port)
        )
    }

    pub fn available(&self) -> bool {
        self.installed && !self.disabled && self.readable
    }

    pub fn snapshot(&self, spec: &ModuleSpec, probe_error: Option<&str>) -> ModuleSnapshot {
        ModuleSnapshot {
            id: spec.id.to_string(),
            label: spec.label.to_string(),
            installed: self.installed,
            disabled: self.disabled,
            readable: self.readable,
            port: self.effective_port(spec.default_port),
            endpoint: self.endpoint(spec),
            token_set: self.token.as_deref().is_some_and(|t| !t.is_empty()),
            detail: if !self.readable {
                probe_error
                    .map(str::to_string)
                    .unwrap_or_else(|| "无法读取模块设置，请检查 root 授权".into())
            } else if !self.installed {
                "未检测到模块".into()
            } else if self.disabled {
                "模块已在 root 管理器中关闭".into()
            } else {
                "自动读取模块端口与令牌".into()
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleSnapshot {
    pub id: String,
    pub label: String,
    pub installed: bool,
    pub disabled: bool,
    pub readable: bool,
    pub port: u16,
    pub endpoint: String,
    pub token_set: bool,
    pub detail: String,
}

pub fn module_root() -> PathBuf {
    std::env::var("ACUMEN_SATORI_MODULE_ROOT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/adb/modules"))
}

fn read_optional(path: &Path) -> Result<Option<String>, std::io::Error> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn direct_state(root: &Path, spec: &ModuleSpec) -> Result<ModuleState, std::io::Error> {
    let dir = root.join(spec.id);
    let meta = match std::fs::metadata(&dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ModuleState::default());
        }
        Err(error) => return Err(error),
    };
    if !meta.is_dir() {
        return Ok(ModuleState::default());
    }
    let disabled = dir.join("disable").exists();
    let text = read_optional(&dir.join(spec.file))?;
    Ok(parse_state(spec, true, disabled, text.as_deref()))
}

fn parse_state(
    spec: &ModuleSpec,
    installed: bool,
    disabled: bool,
    text: Option<&str>,
) -> ModuleState {
    let mut state = ModuleState {
        installed,
        disabled,
        readable: true,
        port: None,
        token: None,
    };
    let Some(text) = text else {
        return state;
    };
    if spec.json {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
            state.port = value
                .get("port")
                .and_then(serde_json::Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p > 0);
            state.token = value
                .get("token")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string);
        } else {
            state.readable = false;
        }
    } else {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "port" => {
                    state.port = value.parse::<u16>().ok().filter(|p| *p > 0);
                }
                "token" if !value.is_empty() => state.token = Some(value.to_string()),
                _ => {}
            }
        }
    }
    state
}

fn shell_quote(raw: &str) -> String {
    let mut out = String::from("'");
    for ch in raw.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn su_script(root: &Path) -> String {
    let root = shell_quote(&root.to_string_lossy());
    let specs = SPECS
        .iter()
        .map(|spec| {
            let id = shell_quote(spec.id);
            let file = shell_quote(spec.file);
            format!(
                "printf '<<<ID:%s>>>\\n' {id}
d={root}/{id}
if [ ! -d \"$d\" ]; then printf '<<<MISSING>>>\\n'; continue; fi
printf '<<<INSTALLED>>>\\n'
[ -f \"$d/disable\" ] && printf '<<<DISABLED>>>\\n'
f=\"$d\"/{file}
if [ -f \"$f\" ]; then printf '<<<CONFIG>>>\\n'; cat \"$f\" 2>/dev/null; printf '\\n<<<END>>>\\n'; else printf '<<<NOCONFIG>>>\\n'; fi"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("{specs}\nexit 0")
}

fn parse_su_output(text: &str) -> HashMap<String, ModuleState> {
    let mut out = HashMap::new();
    let mut current: Option<String> = None;
    let mut state = ModuleState::default();
    let mut in_config = false;
    let mut config = String::new();
    let mut saw_installed = false;
    let mut saw_config = false;
    let mut saw_disabled = false;
    let mut finish = |id: &str,
                      state: &mut ModuleState,
                      config: &mut String,
                      saw_installed: &mut bool,
                      saw_config: &mut bool,
                      saw_disabled: &mut bool| {
        if let Some(spec) = known_module(id) {
            let text = if *saw_config {
                Some(config.as_str())
            } else {
                None
            };
            out.insert(
                spec.id.to_string(),
                parse_state(spec, *saw_installed, *saw_disabled, text),
            );
        }
        *state = ModuleState::default();
        config.clear();
        *saw_installed = false;
        *saw_config = false;
        *saw_disabled = false;
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(id) = trimmed
            .strip_prefix("<<<ID:")
            .and_then(|s| s.strip_suffix(">>>"))
        {
            if let Some(prev) = current.take() {
                finish(
                    &prev,
                    &mut state,
                    &mut config,
                    &mut saw_installed,
                    &mut saw_config,
                    &mut saw_disabled,
                );
            }
            current = Some(id.to_string());
            continue;
        }
        if current.is_none() {
            continue;
        }
        match trimmed {
            "<<<MISSING>>>" => {
                // installed 保持 false
            }
            "<<<INSTALLED>>>" => saw_installed = true,
            "<<<DISABLED>>>" => saw_disabled = true,
            "<<<NOCONFIG>>>" => {}
            "<<<CONFIG>>>" => {
                in_config = true;
                config.clear();
                saw_config = true;
            }
            "<<<END>>>" => {
                in_config = false;
            }
            _ => {
                if in_config {
                    config.push_str(line);
                    config.push('\n');
                }
            }
        }
    }
    if let Some(prev) = current.take() {
        finish(
            &prev,
            &mut state,
            &mut config,
            &mut saw_installed,
            &mut saw_config,
            &mut saw_disabled,
        );
    }
    out
}

async fn probe_via_su(root: &Path) -> Result<HashMap<String, ModuleState>, String> {
    let script = su_script(root);
    let run = tokio::process::Command::new("su")
        .args(["-c", &script])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(8), run)
        .await
        .map_err(|_| "读取模块设置超时，请检查 root 授权".to_string())?
        .map_err(|error| format!("读取模块设置失败：{error}"))?;
    if !output.status.success() {
        return Err("读取模块设置失败，请检查 Termux 的 root 授权".into());
    }
    Ok(parse_su_output(&String::from_utf8_lossy(&output.stdout)))
}

/// 读取两个模块的当前设置。优先直接读（root 身份或测试夹具）；无权限时经一次 su 读完两个模块。
pub async fn probe_all() -> (HashMap<String, ModuleState>, Option<String>) {
    let root = module_root();
    let mut map = HashMap::new();
    let mut need_su = false;
    match std::fs::metadata(&root) {
        Ok(_) => {
            for spec in &SPECS {
                match direct_state(&root, spec) {
                    Ok(state) => {
                        map.insert(spec.id.to_string(), state);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                        need_su = true;
                        break;
                    }
                    Err(_) => {
                        map.insert(spec.id.to_string(), ModuleState::default());
                    }
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => need_su = true,
        Err(_) => {
            for spec in &SPECS {
                map.insert(spec.id.to_string(), ModuleState::default());
            }
        }
    }
    if need_su {
        match probe_via_su(&root).await {
            Ok(states) => {
                for spec in &SPECS {
                    map.entry(spec.id.to_string())
                        .or_insert_with(|| states.get(spec.id).cloned().unwrap_or_default());
                }
                return (map, None);
            }
            Err(error) => {
                for spec in &SPECS {
                    map.insert(
                        spec.id.to_string(),
                        ModuleState {
                            installed: false,
                            disabled: false,
                            readable: false,
                            port: None,
                            token: None,
                        },
                    );
                }
                return (map, Some(error));
            }
        }
    }
    for spec in &SPECS {
        map.entry(spec.id.to_string()).or_default();
    }
    (map, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str) -> &'static ModuleSpec {
        known_module(id).unwrap()
    }

    #[test]
    fn parses_both_module_formats() {
        let qq = parse_state(
            spec("satori_qq"),
            true,
            false,
            Some("{\"port\": 3005, \"token\": \"abc\", \"host\": \"127.0.0.1\"}\n"),
        );
        assert_eq!(qq.effective_port(3001), 3005);
        assert_eq!(qq.token.as_deref(), Some("abc"));
        assert!(qq.available());

        let wx = parse_state(
            spec("satori_wx"),
            true,
            true,
            Some("# comment\nport=5602\ntoken=xyz\nsend=on\n"),
        );
        assert!(wx.disabled);
        assert_eq!(wx.effective_port(5601), 5602);
        assert_eq!(wx.token.as_deref(), Some("xyz"));
        assert!(!wx.available());
    }

    #[test]
    fn empty_or_missing_token_and_defaults() {
        let qq = parse_state(
            spec("satori_qq"),
            true,
            false,
            Some("{\"port\": 3001, \"token\": \"\"}"),
        );
        assert_eq!(qq.token, None);
        assert_eq!(qq.endpoint(spec("satori_qq")), "http://127.0.0.1:3001");
        let none = parse_state(spec("satori_wx"), false, false, None);
        assert!(!none.installed);
        assert!(!none.available());
    }

    #[test]
    fn parses_single_su_payload_without_cross_talk() {
        let text = "\
<<<ID:satori_qq>>>
<<<MISSING>>>
<<<ID:satori_wx>>>
<<<INSTALLED>>>
<<<DISABLED>>>
<<<CONFIG>>>
port=5601
token=tok_123
<<<END>>>
";
        let states = parse_su_output(text);
        assert!(!states["satori_qq"].installed);
        let wx = &states["satori_wx"];
        assert!(wx.installed && wx.disabled && wx.readable);
        assert_eq!(wx.port, Some(5601));
        assert_eq!(wx.token.as_deref(), Some("tok_123"));
    }

    #[test]
    fn unreadable_probe_reports_root_hint() {
        let state = ModuleState {
            readable: false,
            ..Default::default()
        };
        let snap = state.snapshot(spec("satori_wx"), Some("请检查 root 授权"));
        assert!(!snap.readable && !snap.token_set && snap.detail.contains("root"));
    }
}
