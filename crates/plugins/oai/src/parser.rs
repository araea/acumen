use serde_json::Value;

pub fn normalize(s: &str) -> String {
    s.chars().map(|c| match c {
        '！' => '!', '＠' => '@', '＃' => '#', '＄' => '$', '％' => '%', '＊' => '*',
        '（' => '(', '）' => ')', '－' => '-', '＋' => '+', '：' => ':', '；' => ';',
        '“' | '”' => '"', '‘' | '’' => '\'', '，' => ',', '。' => '.', '？' => '?',
        '～' => '~', '＿' => '_', '＆' => '&', '／' => '/', '＝' => '=',
        '０' => '0', '１' => '1', '２' => '2', '３' => '3', '４' => '4',
        '５' => '5', '６' => '6', '７' => '7', '８' => '8', '９' => '9',
        _ => c,
    }).collect()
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
        Some((provider, rest)) if !provider.is_empty() && !rest.is_empty() && !provider.contains(':') => {
            if provider == "http" || provider == "https" { (None, trimmed.to_string()) }
            else { (Some(provider.to_string()), rest.to_string()) }
        }
        _ => (None, trimmed.to_string()),
    }
}

pub fn parse_indices(s: &str) -> Vec<usize> {
    let s = s.replace('，', ",");
    let mut out = Vec::new();
    for token in s.split(|c: char| !(c.is_ascii_digit() || c == '-')) {
        let token = token.trim_matches('-');
        if token.is_empty() { continue; }
        let pieces: Vec<&str> = token.split('-').filter(|p| !p.is_empty()).collect();
        if pieces.len() == 2 {
            if let (Ok(a), Ok(b)) = (pieces[0].parse::<usize>(), pieces[1].parse::<usize>()) {
                if a <= b && b - a < 500 { out.extend(a..=b); }
            }
        } else if pieces.len() == 1 {
            if let Ok(a) = pieces[0].parse::<usize>() { out.push(a); }
        }
    }
    out.sort();
    out.dedup();
    out
}

pub fn valid_agent_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 7
        && !name.chars().any(|c| c.is_whitespace() || "&\"#~/ _'!@$%:*".contains(c))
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
    Connect { name: Option<String>, base: Option<String>, key: Option<String>, clear: bool, use_spec: Option<String> },
}

pub fn parse_global(raw: &str) -> Option<Global> {
    let norm = normalize(raw.trim());
    if norm == "/#" || norm == "#" || norm == "!/#" { return Some(Global::List); }
    if norm == "/%" || norm == "%" || norm == "!/%" { return Some(Global::ListModels); }
    if norm == "-*" || norm == "!-*" { return Some(Global::ClearAllPublic); }
    if norm == "-*!" || norm == "!-*!" { return Some(Global::ClearEverything); }
    if norm.starts_with("##:") { return Some(Global::AutoFill); }
    let compact = norm.trim_start_matches(['!', '/']).trim();
    if compact == "oai" { return Some(Global::Help); }
    if let Some(rest) = compact.strip_prefix("oai") {
        if !rest.starts_with(char::is_whitespace) { return None; }
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.is_empty() { return Some(Global::Help); }
        fn is_url(t: &str) -> bool { t.starts_with("http://") || t.starts_with("https://") }
        fn is_key(t: &str) -> bool { t.len() >= 8 && t.is_ascii() && !t.contains(char::is_whitespace) && !is_url(t) }
        fn is_name(t: &str) -> bool { !t.is_empty() && t.len() <= 32 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !is_url(t) }
        match tokens.as_slice() {
            [word, spec @ ..] if ["用", "默认", "换", "use"].contains(&word.to_ascii_lowercase().as_str()) && spec.len() <= 1 => {
                return Some(Global::Connect { name: None, base: None, key: None, clear: false, use_spec: Some(spec.first().map(|s| s.to_string()).unwrap_or_default()) });
            }
            [name, word] if is_name(name) && ["清除", "删除", "clear", "-"].contains(word) => {
                return Some(Global::Connect { name: Some(name.to_ascii_lowercase()), base: None, key: None, clear: true, use_spec: None });
            }
            [a, b] if is_url(a) && is_key(b) => {
                return Some(Global::Connect { name: None, base: Some((*a).into()), key: Some((*b).into()), clear: false, use_spec: None });
            }
            [a, b] if is_key(a) && is_url(b) => {
                return Some(Global::Connect { name: None, base: Some((*b).into()), key: Some((*a).into()), clear: false, use_spec: None });
            }
            [name, key] if is_name(name) && is_key(key) => {
                return Some(Global::Connect { name: Some(name.to_ascii_lowercase()), base: None, key: Some((*key).into()), clear: false, use_spec: None });
            }
            [name, a, b] if is_name(name) && is_url(a) && is_key(b) => {
                return Some(Global::Connect { name: Some(name.to_ascii_lowercase()), base: Some((*a).into()), key: Some((*b).into()), clear: false, use_spec: None });
            }
            [name, a, b] if is_name(name) && is_key(a) && is_url(b) => {
                return Some(Global::Connect { name: Some(name.to_ascii_lowercase()), base: Some((*b).into()), key: Some((*a).into()), clear: false, use_spec: None });
            }
            _ => {}
        }
    }
    None
}

pub fn parse_create(raw: &str) -> Option<(String, String, String, String)> {
    let norm = normalize(raw.trim());
    if !norm.starts_with("##") { return None; }
    let raw_trim = raw.trim();
    let start = raw_trim.find("##").map(|i| i + 2)?;
    let after = &raw_trim[start..];
    let name_end = after.find(|c: char| c.is_whitespace() || c == '(' || c == '（').unwrap_or(after.len());
    let name = after[..name_end].trim();
    if !valid_agent_name(name) { return None; }
    let rest = after[name_end..].trim_start();
    let (desc, after_desc) = if rest.starts_with('(') || rest.starts_with('（') {
        if let Some(pos) = rest.find(')').or_else(|| rest.find('）')) {
            (rest[1..pos].to_string(), &rest[pos + 1..])
        } else {
            (String::new(), rest)
        }
    } else {
        (String::new(), rest)
    };
    let mut parts: Vec<&str> = after_desc.split_whitespace().collect();
    if parts.first().is_some_and(|first| !first.is_ascii() && *first != "默认") {
        parts.insert(0, "");
    }
    let model = parts.first().unwrap_or(&"").to_string();
    if model.chars().count() > 50 { return None; }
    let prompt = if parts.len() > 1 { parts[1..].join(" ") } else { String::new() };
    Some((name.to_string(), desc, model, prompt))
}

pub fn parse_delete(raw: &str, agents: &[String]) -> Option<String> {
    let norm = normalize(raw.trim());
    if !norm.starts_with("-#") { return None; }
    let name = norm[2..].trim();
    agents.iter().find(|a| a.eq_ignore_ascii_case(name)).cloned()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Chat, Regenerate, Stop, Copy, Rename, SetDesc, SetModel, SetThinking, SetTools,
    SetPrompt, ViewPrompt, ViewAll(bool), ViewAt(bool), Export(bool), EditAt(bool),
    DeleteAt(bool), ClearHistory(bool),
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
        let Some(head) = lower.get(..word.len()) else { continue; };
        if head != word { continue; }
        let rest = &trimmed[word.len()..];
        let first = rest.chars().next();
        if first.is_none() || first.is_some_and(|c| c.is_whitespace() || matches!(c, ':' | '=' | '：' | '＝')) {
            return Some(rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '：' | '＝')).trim());
        }
    }
    None
}

fn parse_suffix(norm_s: &str, raw: &str, has_priv_prefix: bool) -> (Action, String, Vec<usize>) {
    let s = norm_s.trim();
    let r = raw.trim();
    if s.is_empty() { return (Action::Chat, r.to_string(), vec![]); }
    if s == "!" { return (Action::Stop, String::new(), vec![]); }
    if s.starts_with("~#") { return (Action::Copy, r.get(2..).unwrap_or("").trim().to_string(), vec![]); }
    if s.starts_with("~=") { return (Action::Rename, r.get(2..).unwrap_or("").trim().to_string(), vec![]); }
    if s.starts_with('~') { return (Action::Regenerate, r.get(1..).unwrap_or("").trim().to_string(), vec![]); }
    if s.starts_with(':') && !s.starts_with(":/") { return (Action::SetDesc, r.get(1..).unwrap_or("").trim().to_string(), vec![]); }
    if s.starts_with('%') {
        let arg = r.get(1..).unwrap_or("").trim();
        if let Some(rest) = thinking_command(arg) { return (Action::SetThinking, rest.to_string(), vec![]); }
        let arg = if let Some(rest) = arg.strip_prefix("模型") { rest.trim() } else { arg };
        let arg = if arg.len() >= 5 && arg.as_bytes()[..5].eq_ignore_ascii_case(b"model") { arg[5..].trim() } else { arg };
        return (Action::SetModel, arg.to_string(), vec![]);
    }
    if s.starts_with('?') { return (Action::SetTools, r.get(1..).unwrap_or("").trim().to_string(), vec![]); }
    if s == "/$" { return (Action::ViewPrompt, String::new(), vec![]); }
    if s.starts_with('$') { return (Action::SetPrompt, r.get(1..).unwrap_or("").trim().to_string(), vec![]); }
    let (has_local_priv, clean, clean_raw) = if let Some(stripped) = s.strip_prefix('&') {
        (true, stripped, r.strip_prefix('&').unwrap_or("").trim())
    } else { (false, s, r) };
    let private = has_priv_prefix || has_local_priv;
    if clean == "/*" { return (Action::ViewAll(private), String::new(), vec![]); }
    if clean.starts_with('/') && clean.len() > 1 {
        let indices = parse_indices(&clean[1..]);
        if !indices.is_empty() { return (Action::ViewAt(private), String::new(), indices); }
    }
    if clean == "_*" { return (Action::Export(private), String::new(), vec![]); }
    if clean.starts_with('\'') {
        let parts: Vec<&str> = clean_raw.strip_prefix('\'').unwrap_or("").splitn(2, ' ').collect();
        if !parts.is_empty() {
            let indices = parse_indices(parts[0]);
            let content = parts.get(1).unwrap_or(&"").to_string();
            if !indices.is_empty() { return (Action::EditAt(private), content, indices); }
        }
    }
    if clean == "-*" { return (Action::ClearHistory(private), String::new(), vec![]); }
    if clean.starts_with('-') && clean.len() > 1 {
        let indices = parse_indices(&clean[1..]);
        if !indices.is_empty() { return (Action::DeleteAt(private), String::new(), indices); }
    }
    (Action::Chat, r.to_string(), vec![])
}

pub fn parse_agent_cmd(raw: &str, agents: &[String]) -> Option<RoomCmd> {
    let raw = raw.trim();
    if raw.is_empty() { return None; }
    let norm = normalize(raw);
    let chars: Vec<char> = norm.chars().collect();
    let mut idx = 0usize;
    let (mut private_reply, mut text_mode, mut temp_mode) = (false, false, false);
    while idx < chars.len() {
        match chars[idx] {
            '&' => private_reply = true,
            '"' => text_mode = true,
            '~' => temp_mode = true,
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
    if agent_name.is_empty() { return None; }
    let match_chars = agent_name.chars().count();
    let suffix_byte_len: usize = content.chars().take(match_chars).map(char::len_utf8).sum();
    let suffix = content[suffix_byte_len..].trim();
    let raw_prefix_bytes: usize = raw.chars().take(idx).map(char::len_utf8).sum();
    let raw_after_prefix = raw.get(raw_prefix_bytes..).unwrap_or(raw);
    let raw_agent_bytes: usize = raw_after_prefix.chars().take(match_chars).map(char::len_utf8).sum();
    let raw_suffix = raw_after_prefix.get(raw_agent_bytes..).unwrap_or("").trim();
    let (action, args, indices) = parse_suffix(suffix, raw_suffix, private_reply);
    Some(RoomCmd { agent: agent_name, action, args, indices, private_reply, text_mode, temp_mode })
}

pub fn format_history(history: &[super::state::ChatMessage], start: usize) -> String {
    if history.is_empty() { return "(空)".into(); }
    history.iter().enumerate().skip(start).map(|(i, m)| {
        let label = match m.role.as_str() { "user" => "用户", "assistant" => "助手", other => other };
        format!("{}. [{}] {}", i + 1, label, m.content)
    }).collect::<Vec<_>>().join("\n")
}

#[allow(dead_code)]
fn _unused(_: Option<Value>) {}
