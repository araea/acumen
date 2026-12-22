use super::utils::normalize;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope {
    Public,
    Private,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Action {
    Chat,
    Regenerate,
    Stop,
    #[default]
    Create,
    Copy,
    Rename,
    SetDesc,
    Delete,
    List,
    SetModel,
    /// `房间%思考 <档位>`：只改思考强度，不动模型。
    SetThinking,
    /// `房间?`：看或切换工具档位。
    SetTools,
    SetPrompt,
    ViewPrompt,
    ListModels,
    ViewAll(Scope),
    ViewAt(Scope),
    Export(Scope),
    EditAt(Scope),
    DeleteAt(Scope),
    ClearHistory(Scope),
    ClearAllPublic,
    ClearEverything,
    Help,
    AutoFillDescriptions(String),
    /// `oai 供应商 密钥` 这一类：接入模型接口（见 [`super::setup`]）。
    Connect(super::setup::Connect),
}

#[derive(Debug, Clone)]
pub struct Command {
    pub agent: String,
    pub action: Action,
    pub args: String,
    pub indices: Vec<usize>,
    pub private_reply: bool,
    pub text_mode: bool,
    pub temp_mode: bool,
}

impl Command {
    pub fn new(agent: &str, action: Action) -> Self {
        Self {
            agent: agent.to_string(),
            action,
            args: String::new(),
            indices: Vec::new(),
            private_reply: false,
            text_mode: false,
            temp_mode: false,
        }
    }
}

pub fn parse_global(raw: &str, prefixes: &[String]) -> Option<Command> {
    let norm = normalize(raw.trim());

    // `oai` 是词指令而非符号指令，帮助里显示为带前缀的写法（默认 `/oai`）。
    // 这里同时接受带前缀与裸写法，避免「帮助说 /oai、实现只认 oai」。
    let worded = prefixes
        .iter()
        .filter(|prefix| !prefix.is_empty())
        .find_map(|prefix| norm.strip_prefix(prefix.as_str()))
        .unwrap_or(norm.as_str());

    if worded.starts_with("oai") {
        let rest = worded.get(3..).unwrap_or("").trim();
        if rest.is_empty() {
            return Some(Command::new("", Action::Help));
        }
        if let Some(request) = super::setup::parse(rest) {
            return Some(Command::new("", Action::Connect(request)));
        }
    }
    if norm == "/#" {
        return Some(Command::new("", Action::List));
    }
    if norm == "/%" {
        return Some(Command::new("", Action::ListModels));
    }
    if norm == "-*" {
        return Some(Command::new("", Action::ClearAllPublic));
    }
    if norm == "-*!" {
        return Some(Command::new("", Action::ClearEverything));
    }
    if norm.starts_with("##:") {
        let args = norm.get(3..).unwrap_or("").trim().to_string();
        return Some(Command::new("", Action::AutoFillDescriptions(args)));
    }
    None
}

/// `-` 在房间指令里是删除第 N 条的写法（`助手-1`），所以名字里不能出现。
pub(crate) fn valid_agent_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 7
        && !name
            .chars()
            .any(|c| c.is_whitespace() || "&\"#~/ _'!@$%:*".contains(c))
        && !name.contains('-')
}

pub fn parse_create(raw: &str) -> Option<(String, String, String, String)> {
    let norm = normalize(raw.trim());
    if !norm.starts_with("##") {
        return None;
    }

    let start_pos = norm.find("##").unwrap() + "##".len();
    let after = &raw.trim()[start_pos..];
    let name_end = after
        .find(|c: char| c.is_whitespace() || c == '(' || c == '（')
        .unwrap_or(after.len());
    let name = after[..name_end].trim().to_string();

    if !valid_agent_name(&name) {
        return None;
    }

    let rest = &after[name_end..];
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
    // 模型名都是 ASCII：第一个词带中文（又不是 `默认`）就是直接写了提示词，模型跟随默认。
    // `##翻译 你是翻译官` 不该建出一间模型叫「你是翻译官」的房间。
    if parts.first().is_some_and(|first| !first.is_ascii() && *first != "默认") {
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

    Some((name, desc, model, prompt))
}

pub fn parse_delete_agent(raw: &str, agents: &[String]) -> Option<String> {
    let norm = normalize(raw.trim());
    if !norm.starts_with("-#") {
        return None;
    }
    let name = norm[2..].trim();
    agents
        .iter()
        .find(|a| a.eq_ignore_ascii_case(name))
        .cloned()
}

pub fn parse_agent_cmd(raw: &str, agents: &[String]) -> Option<Command> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }

    let norm = normalize(raw);
    let chars: Vec<char> = norm.chars().collect();

    let mut char_idx = 0;
    let mut private_reply = false;
    let mut text_mode = false;
    let mut temp_mode = false;

    while char_idx < chars.len() {
        match chars[char_idx] {
            '&' => {
                private_reply = true;
                char_idx += 1;
            }
            '"' => {
                text_mode = true;
                char_idx += 1;
            }
            '~' => {
                temp_mode = true;
                char_idx += 1;
            }
            _ => break,
        }
    }

    let byte_idx: usize = chars.iter().take(char_idx).map(|c| c.len_utf8()).sum();
    let content = &norm[byte_idx..];

    let mut agent_name = String::new();
    let mut match_char_len = 0;
    let mut sorted = agents.to_vec();
    sorted.sort_by_key(|b| std::cmp::Reverse(b.chars().count()));

    for name in &sorted {
        let name_lower = name.to_lowercase();
        let content_lower = content.to_lowercase();
        if content_lower.starts_with(&name_lower) {
            agent_name = name.clone();
            match_char_len = name.chars().count();
            break;
        }
    }

    if agent_name.is_empty() {
        return None;
    }

    let match_byte_len: usize = content
        .chars()
        .take(match_char_len)
        .map(char::len_utf8)
        .sum();
    let suffix = content[match_byte_len..].trim();

    let raw_suffix = {
        let prefix_bytes: usize = raw.chars().take(char_idx).map(char::len_utf8).sum();
        let agent_bytes: usize = raw[prefix_bytes..]
            .chars()
            .take(match_char_len)
            .map(char::len_utf8)
            .sum();
        raw[prefix_bytes + agent_bytes..].trim()
    };

    let (action, args, indices) = parse_suffix(suffix, raw_suffix, private_reply);

    Some(Command {
        agent: agent_name,
        action,
        args,
        indices,
        private_reply,
        text_mode,
        temp_mode,
    })
}

/// `房间%思考 …` / `房间%thinking …` / `房间%强度 …` 的前半截拆出来。
///
/// 认这些词开头，后面直接跟档位或留空（留空就是查看当前值）。返回后半截。
fn thinking_command(arg: &str) -> Option<&str> {
    const WORDS: [&str; 6] = ["思考", "thinking", "think", "强度", "reasoning", "推理"];
    let trimmed = arg.trim();
    let lower = trimmed.to_ascii_lowercase();
    for word in WORDS {
        let Some(head) = lower.get(..word.len()) else { continue };
        if head != word {
            continue;
        }
        let rest = &trimmed[word.len()..];
        let first = rest.chars().next();
        if first.is_none() || first.is_some_and(|c| c.is_whitespace() || matches!(c, ':' | '=' | '：' | '＝')) {
            return Some(rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '：' | '＝')).trim());
        }
    }
    None
}

fn parse_suffix(norm: &str, raw: &str, has_priv_prefix: bool) -> (Action, String, Vec<usize>) {
    let s = norm.trim();
    let r = raw.trim();

    if s.is_empty() {
        return (Action::Chat, r.to_string(), vec![]);
    }
    if s == "!" {
        return (Action::Stop, String::new(), vec![]);
    }

    if s.starts_with("~#") {
        let skip_len = if r.starts_with("～＃") {
            "～＃".len()
        } else if r.starts_with("～#") {
            "～#".len()
        } else if r.starts_with("~＃") {
            "~＃".len()
        } else {
            "~#".len()
        };
        let arg = r.get(skip_len..).unwrap_or("").trim();
        return (Action::Copy, arg.to_string(), vec![]);
    }

    if s.starts_with("~=") {
        let skip_len = if r.starts_with("～＝") {
            "～＝".len()
        } else if r.starts_with("～=") {
            "～=".len()
        } else if r.starts_with("~＝") {
            "~＝".len()
        } else {
            "~=".len()
        };
        let arg = r.get(skip_len..).unwrap_or("").trim();
        return (Action::Rename, arg.to_string(), vec![]);
    }

    if s.starts_with('~') {
        let skip_len = if r.starts_with('～') {
            '～'.len_utf8()
        } else {
            '~'.len_utf8()
        };
        let arg = r.get(skip_len..).unwrap_or("").trim();
        return (Action::Regenerate, arg.to_string(), vec![]);
    }

    if s.starts_with(':') && !s.starts_with(":/") {
        let skip_len = if r.starts_with('：') {
            '：'.len_utf8()
        } else {
            ':'.len_utf8()
        };
        let arg = r.get(skip_len..).unwrap_or("").trim();
        return (Action::SetDesc, arg.to_string(), vec![]);
    }

    if s.starts_with('%') {
        let skip = r.chars().next().map_or(0, char::len_utf8);
        let arg = r.get(skip..).unwrap_or("").trim();
        if let Some(rest) = thinking_command(arg) {
            return (Action::SetThinking, rest.to_string(), vec![]);
        }
        return (Action::SetModel, arg.to_string(), vec![]);
    }

    // `?` 管工具档位：问号是在问「你手边有什么」，后面跟档位名就是切换（见 [`super::types::Tools::parse`]）。
    if s.starts_with('?') {
        let skip_len = if r.starts_with('？') {
            '？'.len_utf8()
        } else {
            '?'.len_utf8()
        };
        let arg = r.get(skip_len..).unwrap_or("").trim();
        return (Action::SetTools, arg.to_string(), vec![]);
    }

    if s == "/$" {
        return (Action::ViewPrompt, String::new(), vec![]);
    }
    if s.starts_with('$') {
        let arg = r.get(1..).unwrap_or("").trim();
        return (Action::SetPrompt, arg.to_string(), vec![]);
    }

    let (has_local_priv, clean, clean_raw) = if let Some(stripped) = s.strip_prefix('&') {
        (true, stripped, r.strip_prefix('&').unwrap_or("").trim())
    } else {
        (false, s, r)
    };

    let scope = if has_priv_prefix || has_local_priv {
        Scope::Private
    } else {
        Scope::Public
    };

    if clean == "/*" {
        return (Action::ViewAll(scope), String::new(), vec![]);
    }

    if clean.starts_with('/') && clean.len() > 1 {
        let idx_part = &clean[1..];
        let indices = super::utils::parse_indices(idx_part);
        if !indices.is_empty() {
            return (Action::ViewAt(scope), String::new(), indices);
        }
    }

    if clean == "_*" {
        return (Action::Export(scope), String::new(), vec![]);
    }

    if clean.starts_with('\'') {
        let parts: Vec<&str> = clean_raw.get(1..).unwrap_or("").splitn(2, ' ').collect();
        if !parts.is_empty() {
            let indices = super::utils::parse_indices(parts[0]);
            let content = parts.get(1).unwrap_or(&"").to_string();
            return (Action::EditAt(scope), content, indices);
        }
    }

    if clean == "-*" {
        return (Action::ClearHistory(scope), String::new(), vec![]);
    }

    if clean.starts_with('-') && clean.len() > 1 {
        let idx_part = &clean[1..];
        let indices = super::utils::parse_indices(idx_part);
        if !indices.is_empty() {
            return (Action::DeleteAt(scope), String::new(), indices);
        }
    }

    (Action::Chat, r.to_string(), vec![])
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_thinking_commands_are_recognised() {
        let agents = vec!["小助理".to_string()];
        let parse = |raw: &str| parse_agent_cmd(raw, &agents).expect("应当解析成房间指令");
        let cmd = parse("小助理%思考 max");
        assert!(matches!(cmd.action, Action::SetThinking));
        assert_eq!(cmd.args, "max");
        let cmd = parse("小助理%thinking：拉满");
        assert!(matches!(cmd.action, Action::SetThinking));
        assert_eq!(cmd.args, "拉满");
        let cmd = parse("小助理%思考");
        assert!(matches!(cmd.action, Action::SetThinking));
        assert!(cmd.args.is_empty());
        // 模型名里带 thinking 字样的仍走换模型。
        let cmd = parse("小助理%deepseek-flash:max");
        assert!(matches!(cmd.action, Action::SetModel));
        assert_eq!(cmd.args, "deepseek-flash:max");
    }
}
