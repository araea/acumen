#![allow(dead_code)]
use serde_json::Value;

pub fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！' => '!',
            '＠' => '@',
            '＃' => '#',
            '＄' => '$',
            '％' => '%',
            '＊' => '*',
            '（' => '(',
            '）' => ')',
            '－' => '-',
            '＋' => '+',
            '：' => ':',
            '；' => ';',
            '“' | '”' => '"',
            '‘' | '’' => '\'',
            '，' => ',',
            '。' => '.',
            '？' => '?',
            '～' => '~',
            '＿' => '_',
            '＆' => '&',
            '／' => '/',
            '＝' => '=',
            '　' => ' ',
            '０' => '0',
            '１' => '1',
            '２' => '2',
            '３' => '3',
            '４' => '4',
            '５' => '5',
            '６' => '6',
            '７' => '7',
            '８' => '8',
            '９' => '9',
            _ => c,
        })
        .collect()
}

/// 取 raw 去掉前 n 个字符后的切片；raw 可能含全角标点（多字节），不能按字节偏移直接切。
fn tail_chars(raw: &str, n: usize) -> &str {
    let byte: usize = raw.chars().take(n).map(char::len_utf8).sum();
    raw.get(byte..).unwrap_or("")
}

pub fn split_thinking(model: &str) -> (String, Option<String>) {
    let trimmed = model.trim();
    match trimmed.rsplit_once(':') {
        Some((head, tail)) => match super::state::normalize_thinking(tail) {
            Some(level) => (head.trim().to_string(), Some(level)),
            None => (trimmed.to_string(), None),
        },
        None => (trimmed.to_string(), None),
    }
}

pub fn split_provider(model: &str) -> (Option<String>, String) {
    let trimmed = model.trim();
    match trimmed.split_once('/') {
        Some((provider, rest))
            if !provider.is_empty() && !rest.is_empty() && !provider.contains(':') =>
        {
            if provider == "http" || provider == "https" {
                (None, trimmed.to_string())
            } else {
                (Some(provider.to_string()), rest.to_string())
            }
        }
        _ => (None, trimmed.to_string()),
    }
}

pub fn parse_indices(s: &str) -> Vec<usize> {
    let s = s.replace('，', ",");
    let mut out = Vec::new();
    for token in s.split(|c: char| !(c.is_ascii_digit() || c == '-')) {
        let token = token.trim_matches('-');
        if token.is_empty() {
            continue;
        }
        let pieces: Vec<&str> = token.split('-').filter(|p| !p.is_empty()).collect();
        if pieces.len() == 2 {
            if let (Ok(a), Ok(b)) = (pieces[0].parse::<usize>(), pieces[1].parse::<usize>())
                && a <= b
                && b - a < 500
            {
                out.extend(a..=b);
            }
        } else if pieces.len() == 1
            && let Ok(a) = pieces[0].parse::<usize>()
        {
            out.push(a);
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn valid_agent_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 7
        && !name
            .chars()
            .any(|c| c.is_whitespace() || "&\"#~/ _'!@$%:*".contains(c))
        && !name.contains('-')
}

#[derive(Debug, Clone, PartialEq)]
pub enum Global {
    Help,
    List,
    ListModels,
    ClearAllPublic,
    ClearEverything,
    AutoFill,
    Connect {
        name: Option<String>,
        base: Option<String>,
        key: Option<String>,
        clear: bool,
        use_spec: Option<String>,
    },
    /// 看起来是 oai 指令但参数没看懂：明确报错，不再静默吞掉。
    Unknown(String),
}

fn is_url(t: &str) -> bool {
    t.starts_with("http://") || t.starts_with("https://")
}
fn is_key(t: &str) -> bool {
    t.len() >= 8 && t.is_ascii() && !t.contains(char::is_whitespace) && !is_url(t)
}
fn is_name(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= 32
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !is_url(t)
}

fn parse_global_head(head: &str, prefixed: bool) -> Option<Global> {
    let head = head.trim();
    // 单个 #、% 或 -* 在聊天里很容易误触，不再作为全局指令；房间列表是
    // “全局前缀+#”，模型列表是“全局前缀+%”。
    if prefixed {
        match head {
            "#" => return Some(Global::List),
            "%" => return Some(Global::ListModels),
            "-*" => return Some(Global::ClearAllPublic),
            "-*!" => return Some(Global::ClearEverything),
            _ => {}
        }
    }
    if head.starts_with("##:") {
        return Some(Global::AutoFill);
    }
    // oai 是主指令，必须显式使用全局指令前缀。无前缀的自然语言
    // 只应交给 ambient/其他插件，避免 oai 抢占普通聊天。
    if prefixed && head == "oai" {
        return Some(Global::Help);
    }
    if prefixed && let Some(rest) = head.strip_prefix("oai") {
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.is_empty() {
            return Some(Global::Help);
        }
        let first_low = tokens[0].to_ascii_lowercase();
        if tokens.len() == 1
            && matches!(first_low.as_str(), "帮助" | "help" | "?" | "用法" | "说明")
        {
            return Some(Global::Help);
        }
        let use_word = |w: &str| matches!(w, "用" | "默认" | "换" | "use" | "default");
        if use_word(&first_low) && tokens.len() <= 2 {
            let spec = tokens.get(1).copied().unwrap_or("").to_string();
            return Some(Global::Connect {
                name: None,
                base: None,
                key: None,
                clear: false,
                use_spec: Some(spec),
            });
        }
        // 无空格写法：oai 用deepseek/deepseek-flash、oai 换模型
        if let Some(spec) = tokens[0]
            .strip_prefix('用')
            .or_else(|| tokens[0].strip_prefix('换'))
            && !spec.is_empty()
            && tokens.len() <= 2
        {
            let joined = if tokens.len() == 2 {
                format!("{spec} {}", tokens[1])
            } else {
                spec.to_string()
            };
            return Some(Global::Connect {
                name: None,
                base: None,
                key: None,
                clear: false,
                use_spec: Some(joined),
            });
        }
        let clear_word = |w: &str| {
            matches!(
                w,
                "清除" | "删除" | "移除" | "取消" | "clear" | "remove" | "-"
            )
        };
        if tokens.len() == 2 {
            if is_name(tokens[0]) && clear_word(&tokens[1].to_ascii_lowercase()) {
                return Some(Global::Connect {
                    name: Some(tokens[0].to_ascii_lowercase()),
                    base: None,
                    key: None,
                    clear: true,
                    use_spec: None,
                });
            }
            if clear_word(&tokens[0].to_ascii_lowercase()) && is_name(tokens[1]) {
                return Some(Global::Connect {
                    name: Some(tokens[1].to_ascii_lowercase()),
                    base: None,
                    key: None,
                    clear: true,
                    use_spec: None,
                });
            }
        }
        match tokens.as_slice() {
            [a, b] if is_url(a) && is_key(b) => {
                return Some(Global::Connect {
                    name: None,
                    base: Some((*a).into()),
                    key: Some((*b).into()),
                    clear: false,
                    use_spec: None,
                });
            }
            [a, b] if is_key(a) && is_url(b) => {
                return Some(Global::Connect {
                    name: None,
                    base: Some((*b).into()),
                    key: Some((*a).into()),
                    clear: false,
                    use_spec: None,
                });
            }
            [name, key] if is_name(name) && is_key(key) => {
                return Some(Global::Connect {
                    name: Some(name.to_ascii_lowercase()),
                    base: None,
                    key: Some((*key).into()),
                    clear: false,
                    use_spec: None,
                });
            }
            [name, a, b] if is_name(name) && is_url(a) && is_key(b) => {
                return Some(Global::Connect {
                    name: Some(name.to_ascii_lowercase()),
                    base: Some((*a).into()),
                    key: Some((*b).into()),
                    clear: false,
                    use_spec: None,
                });
            }
            [name, a, b] if is_name(name) && is_key(a) && is_url(b) => {
                return Some(Global::Connect {
                    name: Some(name.to_ascii_lowercase()),
                    base: Some((*b).into()),
                    key: Some((*a).into()),
                    clear: false,
                    use_spec: None,
                });
            }
            _ => {}
        }
        return Some(Global::Unknown(tokens.join(" ")));
    }
    None
}

/// 解析仍保留 `!` / `/` 作为显式前缀的纯函数入口，供解析器单测与历史调用使用。
/// 生产消息入口应使用 [`parse_global_with_prefixes`]，让全局设置成为唯一前缀来源。
pub fn parse_global(raw: &str) -> Option<Global> {
    let norm = normalize(raw.trim());
    let trimmed = norm.trim();
    let (prefixed, head) = match trimmed.strip_prefix(['!', '/']) {
        Some(rest) => (true, rest.trim()),
        None => (false, trimmed),
    };
    parse_global_head(head, prefixed)
}

/// 按宿主全局设置解析 OAI 的全局指令。
///
/// 不能把 `!`、`/` 写死在插件里。宿主允许配置任意一个或多个前缀，也会接受
/// ASCII 前缀对应的全角写法。这里按最长前缀优先尝试，避免配置了 `!` 与 `!!`
/// 时短前缀抢先剥离导致长前缀失效。
pub fn parse_global_with_prefixes(raw: &str, prefixes: &[String]) -> Option<Global> {
    let norm = normalize(raw.trim());
    let trimmed = norm.trim();
    // ##: 是房间描述补全的独立语法，历史上允许不带前缀，继续保持兼容。
    if trimmed.starts_with("##:") {
        return Some(Global::AutoFill);
    }
    if prefixes.is_empty() {
        // 空前缀表示宿主关闭前缀门控，按无前缀全局指令处理。
        return parse_global_head(trimmed, true);
    }
    let mut ordered = prefixes
        .iter()
        .filter(|prefix| !prefix.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>();
    ordered.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    for prefix in ordered {
        let Some(rest) = acumen_sdk::strip_command_prefix(trimmed, &[prefix]) else {
            continue;
        };
        let rest = normalize(rest.trim());
        if let Some(parsed) = parse_global_head(rest.trim(), true) {
            return Some(parsed);
        }
    }
    None
}

pub fn parse_create(raw: &str) -> Option<(String, String, String, String)> {
    let norm = normalize(raw.trim());
    let norm = norm.trim();
    let norm = norm.trim_start_matches(['!', '/']).trim_start();
    if !norm.starts_with("##") {
        return None;
    }
    let after = &norm[2..];
    let name_end = after
        .find(|c: char| c.is_whitespace() || c == '(' || c == '（')
        .unwrap_or(after.len());
    let name = after[..name_end].trim();
    if !valid_agent_name(name) {
        return None;
    }
    let rest = after[name_end..].trim_start();
    let (desc, after_desc) =
        if let Some(rest_stripped) = rest.strip_prefix('(').or_else(|| rest.strip_prefix('（')) {
            if let Some(pos) = rest_stripped.find(')').or_else(|| rest_stripped.find('）')) {
                let close_len = rest_stripped[pos..]
                    .chars()
                    .next()
                    .map(char::len_utf8)
                    .unwrap_or(1);
                (
                    rest_stripped[..pos].to_string(),
                    &rest_stripped[pos + close_len..],
                )
            } else {
                (String::new(), rest)
            }
        } else {
            (String::new(), rest)
        };
    let mut parts: Vec<&str> = after_desc.split_whitespace().collect();
    if parts
        .first()
        .is_some_and(|first| !first.is_ascii() && *first != "默认")
    {
        parts.insert(0, "");
    }
    let model = parts.first().unwrap_or(&"").to_string();
    if model.chars().count() > 50 {
        return None;
    }
    let prompt = if parts.len() > 1 {
        parts[1..].join(" ")
    } else {
        String::new()
    };
    Some((name.to_string(), desc, model, prompt))
}

pub fn parse_delete(raw: &str, agents: &[String]) -> Option<String> {
    let norm = normalize(raw.trim());
    let head = norm.trim_start_matches(['!', '/']);
    if !head.starts_with("-#") {
        return None;
    }
    let name = head[2..].trim();
    agents
        .iter()
        .find(|a| a.eq_ignore_ascii_case(name))
        .cloned()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Chat,
    Regenerate,
    Stop,
    Copy,
    Rename,
    SetDesc,
    SetModel,
    SetThinking,
    SetTools,
    SetPrompt,
    ViewPrompt,
    ViewAll(bool),
    ViewAt(bool),
    Export(bool),
    EditAt(bool),
    DeleteAt(bool),
    ClearHistory(bool),
}

#[derive(Debug, Clone)]
pub struct RoomCmd {
    pub agent: String,
    pub action: Action,
    pub args: String,
    pub indices: Vec<usize>,
    pub private_reply: bool,
    pub text_mode: bool,
    pub temp_mode: bool,
}

fn thinking_command(arg: &str) -> Option<&str> {
    const WORDS: [&str; 6] = ["思考", "thinking", "think", "强度", "reasoning", "推理"];
    let trimmed = arg.trim();
    let lower = trimmed.to_ascii_lowercase();
    for word in WORDS {
        let Some(head) = lower.get(..word.len()) else {
            continue;
        };
        if head != word {
            continue;
        }
        let rest = &trimmed[word.len()..];
        let first = rest.chars().next();
        if first.is_none()
            || first.is_some_and(|c| c.is_whitespace() || matches!(c, ':' | '=' | '：' | '＝'))
        {
            return Some(
                rest.trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ':' | '=' | '：' | '＝')
                })
                .trim(),
            );
        }
    }
    None
}

fn parse_suffix(norm_s: &str, raw: &str, has_priv_prefix: bool) -> (Action, String, Vec<usize>) {
    let s = norm_s.trim();
    let r = raw.trim();
    if s.is_empty() {
        return (Action::Chat, r.to_string(), vec![]);
    }
    if s == "!" {
        return (Action::Stop, String::new(), vec![]);
    }
    if s.starts_with("~#") {
        return (Action::Copy, tail_chars(r, 2).trim().to_string(), vec![]);
    }
    if s.starts_with("~=") {
        return (Action::Rename, tail_chars(r, 2).trim().to_string(), vec![]);
    }
    if s.starts_with('~') {
        return (
            Action::Regenerate,
            tail_chars(r, 1).trim().to_string(),
            vec![],
        );
    }
    if s.starts_with(':') && !s.starts_with(":/") {
        return (Action::SetDesc, tail_chars(r, 1).trim().to_string(), vec![]);
    }
    if s.starts_with('%') {
        let arg = tail_chars(r, 1).trim();
        if let Some(rest) = thinking_command(arg) {
            return (Action::SetThinking, rest.to_string(), vec![]);
        }
        let arg = if let Some(rest) = arg.strip_prefix("模型") {
            rest.trim()
        } else {
            arg
        };
        let arg = if arg.len() >= 5 && arg.as_bytes()[..5].eq_ignore_ascii_case(b"model") {
            arg[5..].trim()
        } else {
            arg
        };
        return (Action::SetModel, arg.to_string(), vec![]);
    }
    if s.starts_with('?') {
        return (
            Action::SetTools,
            tail_chars(r, 1).trim().to_string(),
            vec![],
        );
    }
    if s == "/$" {
        return (Action::ViewPrompt, String::new(), vec![]);
    }
    if s.starts_with('$') {
        return (
            Action::SetPrompt,
            tail_chars(r, 1).trim().to_string(),
            vec![],
        );
    }
    let (has_local_priv, clean, clean_raw) = if let Some(stripped) = s.strip_prefix('&') {
        (true, stripped, tail_chars(r, 1).trim())
    } else {
        (false, s, r)
    };
    let private = has_priv_prefix || has_local_priv;
    if clean == "/*" {
        return (Action::ViewAll(private), String::new(), vec![]);
    }
    if clean.starts_with('/') && clean.len() > 1 {
        let indices = parse_indices(&clean[1..]);
        if !indices.is_empty() {
            return (Action::ViewAt(private), String::new(), indices);
        }
    }
    if clean == "_*" {
        return (Action::Export(private), String::new(), vec![]);
    }
    if clean.starts_with('\'') {
        let parts: Vec<&str> = clean_raw
            .strip_prefix('\'')
            .unwrap_or("")
            .splitn(2, ' ')
            .collect();
        if !parts.is_empty() {
            let indices = parse_indices(parts[0]);
            let content = parts.get(1).unwrap_or(&"").to_string();
            if !indices.is_empty() {
                return (Action::EditAt(private), content, indices);
            }
        }
    }
    if clean == "-*" {
        return (Action::ClearHistory(private), String::new(), vec![]);
    }
    if clean.starts_with('-') && clean.len() > 1 {
        let indices = parse_indices(&clean[1..]);
        if !indices.is_empty() {
            return (Action::DeleteAt(private), String::new(), indices);
        }
    }
    (Action::Chat, r.to_string(), vec![])
}

pub fn parse_agent_cmd(raw: &str, agents: &[String]) -> Option<RoomCmd> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let norm = normalize(raw);
    let chars: Vec<char> = norm.chars().collect();
    let mut idx = 0usize;
    let (mut private_reply, mut text_mode, mut temp_mode) = (false, false, false);
    while idx < chars.len() {
        match chars[idx] {
            '&' => private_reply = true,
            '"' => text_mode = true,
            '~' => temp_mode = true,
            // 允许在房间名前带命令前缀（!房间 内容 / /房间 内容），不影响房间名匹配
            '!' | '/' => {}
            _ => break,
        }
        idx += 1;
    }
    let byte_idx: usize = chars.iter().take(idx).map(|c| c.len_utf8()).sum();
    let content = &norm[byte_idx..];
    let mut sorted = agents.to_vec();
    sorted.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));
    let mut agent_name = String::new();
    for name in &sorted {
        if content.to_lowercase().starts_with(&name.to_lowercase()) {
            agent_name = name.clone();
            break;
        }
    }
    if agent_name.is_empty() {
        return None;
    }
    let match_chars = agent_name.chars().count();
    let suffix_byte_len: usize = content.chars().take(match_chars).map(char::len_utf8).sum();
    let suffix = content[suffix_byte_len..].trim();
    let raw_prefix_bytes: usize = raw.chars().take(idx).map(char::len_utf8).sum();
    let raw_after_prefix = raw.get(raw_prefix_bytes..).unwrap_or(raw);
    let raw_agent_bytes: usize = raw_after_prefix
        .chars()
        .take(match_chars)
        .map(char::len_utf8)
        .sum();
    let raw_suffix = raw_after_prefix.get(raw_agent_bytes..).unwrap_or("").trim();
    let (action, args, indices) = parse_suffix(suffix, raw_suffix, private_reply);
    Some(RoomCmd {
        agent: agent_name,
        action,
        args,
        indices,
        private_reply,
        text_mode,
        temp_mode,
    })
}

pub fn format_history(history: &[super::state::ChatMessage], start: usize) -> String {
    if history.is_empty() {
        return "(空)".into();
    }
    history
        .iter()
        .enumerate()
        .skip(start)
        .map(|(i, m)| {
            let label = match m.role.as_str() {
                "user" => "用户",
                "assistant" => "助手",
                other => other,
            };
            format!("{}. [{}] {}", i + 1, label, m.content)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[allow(dead_code)]
fn _unused(_: Option<Value>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_commands_accept_online_prefix_and_legacy_slash() {
        assert_eq!(parse_global("oai"), None);
        assert_eq!(parse_global("!oai"), Some(Global::Help));
        assert_eq!(parse_global("oai 帮助"), None);
        assert_eq!(parse_global("!oai help"), Some(Global::Help));
        assert_eq!(
            parse_global("！oai　用　默认"),
            Some(Global::Connect {
                name: None,
                base: None,
                key: None,
                clear: false,
                use_spec: Some("默认".into())
            })
        );
        assert_eq!(parse_global("!#"), Some(Global::List));
        assert_eq!(parse_global("/#"), Some(Global::List));
        assert_eq!(parse_global("！＃"), Some(Global::List));
        // 单个 # / % 以及不带前缀的 -* 一律不触发指令，避免误触
        assert_eq!(parse_global("#"), None);
        assert_eq!(parse_global("＃"), None);
        assert_eq!(parse_global("# 标题"), None);
        assert_eq!(parse_global("%"), None);
        assert_eq!(parse_global("％"), None);
        assert_eq!(parse_global("!/#"), None);
        assert_eq!(parse_global("-*"), None);
        assert_eq!(parse_global("-*!"), None);
        assert_eq!(parse_global("!%"), Some(Global::ListModels));
        assert_eq!(parse_global("/%"), Some(Global::ListModels));
        assert_eq!(parse_global("!-*"), Some(Global::ClearAllPublic));
        assert_eq!(parse_global("!-*!"), Some(Global::ClearEverything));
        assert_eq!(
            parse_global("!oai 用mock/mock-chat"),
            Some(Global::Connect {
                name: None,
                base: None,
                key: None,
                clear: false,
                use_spec: Some("mock/mock-chat".into())
            })
        );
        assert_eq!(
            parse_global("!oai 清除 mock"),
            Some(Global::Connect {
                name: Some("mock".into()),
                base: None,
                key: None,
                clear: true,
                use_spec: None
            })
        );
        assert!(matches!(
            parse_global("!oai 乱七八糟"),
            Some(Global::Unknown(_))
        ));
        assert_eq!(parse_global("oai是什么"), None);
    }

    #[test]
    fn global_commands_follow_configured_prefixes() {
        let prefixes = vec![".".to_string(), "#".to_string()];
        assert_eq!(
            parse_global_with_prefixes(".oai 用 deepseek/deepseek-flash", &prefixes),
            Some(Global::Connect {
                name: None,
                base: None,
                key: None,
                clear: false,
                use_spec: Some("deepseek/deepseek-flash".into())
            })
        );
        assert_eq!(parse_global_with_prefixes("．oai", &prefixes), Some(Global::Help));
        assert_eq!(parse_global_with_prefixes(".#", &prefixes), Some(Global::List));
        // 仅把 manifest 的 prefix 改成 true 仍无法让旧解析器识别自定义前缀。
        assert_eq!(parse_global(".oai"), None);
        assert_eq!(parse_global_with_prefixes("!oai", &prefixes), None);

        // 重叠前缀按最长优先，且长前缀解析失败时仍会尝试短前缀。
        let overlapping = vec!["!".to_string(), "!!".to_string()];
        assert_eq!(parse_global_with_prefixes("!!oai", &overlapping), Some(Global::Help));
        assert_eq!(parse_global_with_prefixes("!oai", &overlapping), Some(Global::Help));

        // 空列表沿用宿主“关闭前缀门控”的语义。
        assert_eq!(parse_global_with_prefixes("oai", &[]), Some(Global::Help));
    }

    #[test]
    fn create_accepts_fullwidth_parens_and_prefix_without_panicking() {
        let (name, desc, model, prompt) = parse_create("!##测试（描述） 默认 你好").unwrap();
        assert_eq!(
            (
                name.as_str(),
                desc.as_str(),
                model.as_str(),
                prompt.as_str()
            ),
            ("测试", "描述", "默认", "你好")
        );
        let (name, desc, model, _) =
            parse_create("##房间 (中文描述) mock/mock-chat 提示词").unwrap();
        assert_eq!(
            (name.as_str(), desc.as_str(), model.as_str()),
            ("房间", "中文描述", "mock/mock-chat")
        );
    }

    #[test]
    fn room_commands_accept_prefix_and_fullwidth_suffix() {
        let agents = vec!["测试".to_string(), "管家大人".to_string()];
        let cmd = parse_agent_cmd("!测试 你好", &agents).unwrap();
        assert_eq!(
            (cmd.agent.as_str(), cmd.action, cmd.args.as_str()),
            ("测试", Action::Chat, "你好")
        );
        let cmd = parse_agent_cmd("管家大人％思考 高", &agents).unwrap();
        assert_eq!(
            (cmd.agent.as_str(), cmd.action.clone(), cmd.args.as_str()),
            ("管家大人", Action::SetThinking, "高")
        );
        let cmd = parse_agent_cmd("测试：描述", &agents).unwrap();
        assert_eq!((cmd.action, cmd.args.as_str()), (Action::SetDesc, "描述"));
        let cmd = parse_agent_cmd("测试!", &agents).unwrap();
        assert_eq!(cmd.action, Action::Stop);
        assert_eq!(parse_delete("!-#测试", &agents), Some("测试".to_string()));
    }
}
