use crate::model::{
    MAX_KEYWORD_CHARS, MAX_KEYWORDS, MAX_NODES, MAX_REPLIES, MAX_REPLY_CHARS, Reply, Rule,
};
use regex::{Regex, RegexBuilder};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub fn width(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

fn punctuation(c: char) -> bool {
    const MARKS: &str = "，。、；：？！“”‘’（）【】《》〈〉「」『』…—～·〜・｡､";
    c.is_ascii_punctuation() || MARKS.contains(c)
}

fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' | '\u{00AD}'
    )
}

pub fn fold(text: &str) -> String {
    text.chars()
        .map(width)
        .filter(|c| !c.is_whitespace() && !punctuation(*c) && !invisible(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn unslash(keyword: &str) -> Option<&str> {
    let inner = keyword.trim().strip_prefix('/')?.strip_suffix('/')?;
    (!inner.trim().is_empty()).then_some(inner)
}

fn build_regex(pattern: &str) -> Result<Regex, regex::Error> {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
}

pub fn regex(pattern: &str) -> Option<Regex> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Regex>>>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if cache.len() > 512 {
        cache.clear();
    }
    cache
        .entry(pattern.to_string())
        .or_insert_with(|| build_regex(pattern).ok())
        .clone()
}

fn carries(keyword: &str, mode: &str, prefix: &str) -> bool {
    let keyword = keyword.trim();
    let keyword = if mode == "regex" {
        keyword.trim_start_matches('^')
    } else {
        keyword
    };
    keyword.starts_with(prefix)
        || (mode == "regex"
            && keyword
                .strip_prefix('\\')
                .is_some_and(|k| k.starts_with(prefix)))
}

pub struct Asked<'a> {
    pub raw: &'a str,
    pub folded: String,
    pub at_bot: bool,
    pub group: Option<&'a str>,
    pub command: Option<&'a str>,
}

impl<'a> Asked<'a> {
    pub fn new(
        raw: &'a str,
        at_bot: bool,
        group: Option<&'a str>,
        command: Option<&'a str>,
    ) -> Self {
        let raw = raw.trim();
        Self {
            raw,
            folded: fold(raw),
            at_bot,
            group,
            command,
        }
    }
}

pub fn mode_rank(mode: &str) -> u8 {
    match mode {
        "exact" => 0,
        "prefix" => 1,
        "contains" => 2,
        _ => 3,
    }
}

pub fn mode_label(mode: &str) -> &'static str {
    match mode {
        "exact" => "精确",
        "prefix" => "开头",
        "contains" => "包含",
        "regex" => "正则",
        _ => "包含",
    }
}

pub fn mode_parse(raw: &str) -> Option<String> {
    match raw.trim().to_lowercase().as_str() {
        "精确" | "完全" | "全句" | "整句" | "exact" => Some("exact".into()),
        "包含" | "含" | "模糊" | "contains" => Some("contains".into()),
        "开头" | "前缀" | "prefix" => Some("prefix".into()),
        "正则" | "regex" => Some("regex".into()),
        _ => None,
    }
}

impl Rule {
    pub fn covers(&self, group: Option<&str>) -> bool {
        match group {
            Some(g) => {
                (self.groups.is_empty() || self.groups.iter().any(|x| x == g))
                    && !self.exclude.iter().any(|x| x == g)
            }
            None => self.private && self.groups.is_empty(),
        }
    }

    pub fn scoped(&self) -> bool {
        !self.groups.is_empty()
    }

    pub fn title(&self) -> String {
        if self.keywords.is_empty() {
            return String::new();
        }
        let mut shown: Vec<String> = Vec::new();
        for k in self.keywords.iter().take(3) {
            shown.push(format!("「{}」", k));
        }
        if self.keywords.len() > 3 {
            format!("{} 等 {} 个", shown.join(""), self.keywords.len())
        } else {
            shown.join("")
        }
    }

    pub fn hit(&self, asked: &Asked, max_chars: u32) -> Option<String> {
        if self.at_only && !asked.at_bot {
            return None;
        }
        for keyword in &self.keywords {
            if let Some(p) = asked.command {
                if !carries(keyword, &self.mode, p) {
                    continue;
                }
            }
            let key = fold(keyword);
            let matched = match self.mode.as_str() {
                "regex" => regex(keyword).is_some_and(|re| re.is_match(asked.raw)),
                _ if key.is_empty() => {
                    let k = keyword.trim();
                    !k.is_empty() && asked.raw == k
                }
                "exact" => asked.folded == key,
                "prefix" => asked.folded.starts_with(&key),
                _ => {
                    (max_chars == 0 || asked.folded.chars().count() <= max_chars as usize)
                        && asked.folded.contains(&key)
                }
            };
            if matched {
                return Some(keyword.clone());
            }
        }
        None
    }

    pub fn problem(&self) -> Option<String> {
        let keywords: Vec<&String> = self
            .keywords
            .iter()
            .filter(|k| !k.trim().is_empty())
            .collect();
        if keywords.is_empty() {
            return Some("至少写一个触发词".into());
        }
        if keywords.len() > MAX_KEYWORDS {
            return Some(format!("触发词最多 {} 个", MAX_KEYWORDS));
        }
        for keyword in &keywords {
            if keyword.chars().count() > MAX_KEYWORD_CHARS {
                return Some(format!("触发词「{}」太长了", keyword));
            }
            if self.mode == "regex" {
                if let Err(error) = build_regex(keyword) {
                    return Some(format!("正则「{}」写得不对：{}", keyword, error));
                }
                if regex(keyword).is_some_and(|re| re.is_match("")) {
                    return Some(format!("正则「{}」连空消息都能对上", keyword));
                }
            } else if self.mode == "contains" && fold(keyword).chars().count() < 2 {
                return Some(format!(
                    "「{}」太短：包含匹配至少两个字，单字请改为精确",
                    keyword
                ));
            }
        }
        let replies: Vec<&Reply> = self.replies.iter().filter(|r| !r.blank()).collect();
        if replies.is_empty() {
            return Some("至少写一种回复".into());
        }
        if replies.len() > MAX_REPLIES {
            return Some(format!("回复最多 {} 种", MAX_REPLIES));
        }
        for reply in &replies {
            match reply {
                Reply::Text { text } if text.chars().count() > MAX_REPLY_CHARS => {
                    return Some("有一种回复太长".into());
                }
                Reply::Forward { forward } if forward.len() > MAX_NODES => {
                    return Some("合并转发条数太多".into());
                }
                Reply::Bubble { bubble } => {
                    if bubble.title.trim().is_empty() {
                        return Some("电商气泡缺少标题".into());
                    }
                    if bubble.title.chars().count() > 80
                        || bubble.desc.chars().count() > 400
                        || bubble.price.chars().count() > 40
                        || bubble.shop.chars().count() > 40
                    {
                        return Some("电商气泡字段过长".into());
                    }
                    if !bubble.link.is_empty()
                        && !(bubble.link.starts_with("http://")
                            || bubble.link.starts_with("https://"))
                    {
                        return Some("电商气泡链接只支持 http(s)".into());
                    }
                    if !bubble.image.is_empty()
                        && !(bubble.image.starts_with("http://")
                            || bubble.image.starts_with("https://"))
                        && (bubble.image.starts_with('/')
                            || bubble.image.contains("..")
                            || bubble.image.contains('\\'))
                    {
                        return Some("电商气泡图片路径不安全".into());
                    }
                }
                _ => {}
            }
        }
        for id in self.groups.iter().chain(&self.exclude) {
            if id.trim().is_empty() || id.len() > 128 || id.chars().any(char::is_whitespace) {
                return Some(format!("「{}」不像一个群号", id));
            }
        }
        if self.cooldown_seconds.is_some_and(|s| s > 86400) {
            return Some("冷却最多 86400 秒".into());
        }
        None
    }

    pub fn tidy(&mut self) {
        let mut seen: Vec<String> = Vec::new();
        let mut kept: Vec<String> = Vec::new();
        for k in &self.keywords {
            if k.trim().is_empty() {
                continue;
            }
            let folded = fold(k);
            if seen.contains(&folded) {
                continue;
            }
            seen.push(folded);
            kept.push(k.trim().to_string());
        }
        for k in &mut kept {
            if self.mode == "regex" {
                if let Some(inner) = unslash(k) {
                    *k = inner.to_string();
                }
            }
        }
        self.keywords = kept;
        self.replies.retain(|r| !r.blank());
        let clean = |list: &mut Vec<String>| {
            let mut out: Vec<String> = Vec::new();
            for id in list.iter() {
                let id = id.trim().to_string();
                if !id.is_empty() && !out.contains(&id) {
                    out.push(id);
                }
            }
            *list = out;
        };
        clean(&mut self.groups);
        clean(&mut self.exclude);
        if !self.groups.is_empty() {
            self.exclude.clear();
            self.private = false;
        }
    }
}

pub fn best<'r>(rules: &'r [Rule], asked: &Asked, max_chars: u32) -> Option<(&'r Rule, String)> {
    rules
        .iter()
        .filter(|rule| rule.enabled && rule.covers(asked.group))
        .filter_map(|rule| rule.hit(asked, max_chars).map(|kw| (rule, kw)))
        .min_by_key(|(rule, kw)| {
            (
                mode_rank(&rule.mode),
                !rule.scoped(),
                Reverse(kw.chars().count()),
                rule.id,
            )
        })
}

pub fn near_miss(rules: &[Rule], asked: &Asked, max_chars: u32) -> Option<String> {
    let rule = rules.iter().find(|r| r.hit(asked, max_chars).is_some())?;
    let name = format!("#{}{}", rule.id, rule.title());
    if !rule.enabled {
        return Some(format!("{} 对得上，但它停用着。", name));
    }
    match asked.group {
        Some(g) if rule.exclude.iter().any(|x| x == g) => {
            Some(format!("{} 对得上，但它在这个群停用了。", name))
        }
        Some(_) => Some(format!("{} 对得上，但它只在别的群回。", name)),
        None if rule.scoped() => Some(format!("{} 对得上，但它只在指定群回，私聊不回。", name)),
        None => Some(format!("{} 对得上，但私聊没打开。", name)),
    }
}
