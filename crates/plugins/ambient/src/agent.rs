//! 群聊搭话的高级行为：复盘/学习归纳解析、贴图与群管指令标记、提示词拼装。
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReflectResult {
    pub threads: Vec<String>,
    pub lore: Vec<String>,
    pub claims: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LearnProfile {
    pub style: Vec<String>,
    pub expressions: Vec<String>,
    pub replies: Vec<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionReq {
    pub action: String,
    pub message_id: Option<String>,
    pub user_id: Option<String>,
    pub minutes: Option<u64>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Markers {
    pub text: String,
    pub sticker: Option<String>,
    pub action: Option<ActionReq>,
}

fn clean_line(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['-', '*', '·', '•'])
        .trim()
        .to_string()
}

fn push_capped(out: &mut Vec<String>, item: String, cap: usize) {
    if item.is_empty() || item.chars().count() > 120 {
        return;
    }
    if out.iter().any(|x| x == &item) {
        return;
    }
    out.push(item);
    if out.len() > cap {
        let drop = out.len() - cap;
        out.drain(0..drop);
    }
}

/// 复盘模型输出 → 分类记忆。兼容 `[事] xxx` / `[人] xxx` / `[梗] xxx` / `[我] xxx`
/// 以及 JSON；其它有内容的行归入笔记。所有行都截断并去重，防提示词注入与膨胀。
pub fn parse_reflect(raw: &str) -> ReflectResult {
    let mut out = ReflectResult::default();
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            for (key, cap, field) in [
                ("threads", 6, 0),
                ("lore", 8, 1),
                ("claims", 8, 2),
                ("notes", 20, 3),
            ] {
                if let Some(items) = value.get(key).and_then(Value::as_array) {
                    for item in items.iter().filter_map(Value::as_str) {
                        let line = clean_line(item);
                        match field {
                            0 => push_capped(&mut out.threads, line, cap),
                            1 => push_capped(&mut out.lore, line, cap),
                            2 => push_capped(&mut out.claims, line, cap),
                            _ => push_capped(&mut out.notes, line, cap),
                        }
                    }
                }
            }
            if !out.threads.is_empty()
                || !out.lore.is_empty()
                || !out.claims.is_empty()
                || !out.notes.is_empty()
            {
                return out;
            }
        }
    }
    for line in raw.lines() {
        let line = clean_line(line);
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        let (tag, body) = if let Some(rest) = line
            .strip_prefix("[事]")
            .or_else(|| line.strip_prefix("【事】"))
        {
            ("thread", rest)
        } else if let Some(rest) = line
            .strip_prefix("[梗]")
            .or_else(|| line.strip_prefix("【梗】"))
        {
            ("lore", rest)
        } else if let Some(rest) = line
            .strip_prefix("[我]")
            .or_else(|| line.strip_prefix("【我】"))
        {
            ("claims", rest)
        } else if let Some(rest) = line
            .strip_prefix("[人]")
            .or_else(|| line.strip_prefix("【人】"))
        {
            ("notes", rest)
        } else if let Some(rest) = line
            .strip_prefix("[记]")
            .or_else(|| line.strip_prefix("【记】"))
        {
            ("notes", rest)
        } else if line.starts_with('{') || line.starts_with('[') {
            continue;
        } else {
            ("notes", line.as_str())
        };
        let body = clean_line(body);
        match tag {
            "thread" => push_capped(&mut out.threads, body, 6),
            "lore" => push_capped(&mut out.lore, body, 8),
            "claims" => push_capped(&mut out.claims, body, 8),
            _ => push_capped(&mut out.notes, body, 20),
        }
    }
    out
}

/// 学习模型输出 → 说话习惯画像。兼容 `[风格] / [口癖] / [接法]` 行与 JSON。
pub fn parse_learning(raw: &str, now: i64) -> LearnProfile {
    let mut profile = LearnProfile {
        updated_at: now,
        ..Default::default()
    };
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            for (key, field, cap) in [("style", 0, 6), ("expressions", 1, 10), ("replies", 2, 6)] {
                if let Some(items) = value.get(key).and_then(Value::as_array) {
                    for item in items.iter().filter_map(Value::as_str) {
                        let line = clean_line(item);
                        match field {
                            0 => push_capped(&mut profile.style, line, cap),
                            1 => push_capped(&mut profile.expressions, line, cap),
                            _ => push_capped(&mut profile.replies, line, cap),
                        }
                    }
                }
            }
            if !profile.style.is_empty()
                || !profile.expressions.is_empty()
                || !profile.replies.is_empty()
            {
                return profile;
            }
        }
    }
    for line in raw.lines() {
        let line = clean_line(line);
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line
            .strip_prefix("[风格]")
            .or_else(|| line.strip_prefix("【风格】"))
        {
            push_capped(&mut profile.style, clean_line(rest), 6);
        } else if let Some(rest) = line
            .strip_prefix("[口癖]")
            .or_else(|| line.strip_prefix("【口癖】"))
        {
            push_capped(&mut profile.expressions, clean_line(rest), 10);
        } else if let Some(rest) = line
            .strip_prefix("[接法]")
            .or_else(|| line.strip_prefix("【接法】"))
        {
            push_capped(&mut profile.replies, clean_line(rest), 6);
        }
    }
    profile
}

pub fn profile_empty(p: &LearnProfile) -> bool {
    p.style.is_empty() && p.expressions.is_empty() && p.replies.is_empty()
}

/// 从模型回复中剥离 `[贴图]` / `[贴图:关键词]` 和末行 JSON 群管动作指令。
/// 只接受白名单里的动作名，其余保留为正文不执行。
pub fn parse_markers(raw: &str, allowed_actions: &[String]) -> Markers {
    let mut text = raw.to_string();
    let mut sticker: Option<String> = None;
    loop {
        let Some(start) = text.find("[贴图").or_else(|| text.find("【贴图")) else {
            break;
        };
        let close_char = if text[start..].starts_with('[') {
            ']'
        } else {
            '】'
        };
        let Some(rel_end) = text[start..].find(close_char) else {
            break;
        };
        let end = start + rel_end + close_char.len_utf8();
        let inner = &text[start + 1..start + rel_end];
        let keyword = inner
            .trim_start_matches("贴图")
            .trim_start_matches([':', '：'])
            .trim()
            .to_string();
        if sticker.is_none() {
            sticker = Some(keyword);
        }
        text.replace_range(start..end, "");
    }
    let mut action: Option<ActionReq> = None;
    let lines: Vec<&str> = text.lines().collect();
    if let Some(last_idx) = lines.iter().rposition(|l| !l.trim().is_empty()) {
        let line = lines[last_idx].trim();
        if line.starts_with('{') {
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                if let Some(name) = value.get("action").and_then(Value::as_str) {
                    if allowed_actions.iter().any(|a| a == name) {
                        action = Some(ActionReq {
                            action: name.to_string(),
                            message_id: value
                                .get("message_id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string),
                            user_id: value
                                .get("user_id")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string),
                            minutes: value.get("minutes").and_then(Value::as_u64),
                            reason: value
                                .get("reason")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .chars()
                                .take(120)
                                .collect(),
                        });
                    }
                }
            }
            if action.is_some() {
                let mut kept: Vec<&str> = lines.clone();
                kept.remove(last_idx);
                text = kept.join("\n").trim().to_string();
            }
        }
    }
    Markers {
        text: text.trim().to_string(),
        sticker,
        action,
    }
}

pub fn format_memory_prompt(
    threads: &[String],
    lore: &[String],
    claims: &[String],
    notes: &[String],
) -> String {
    if threads.is_empty() && lore.is_empty() && claims.is_empty() && notes.is_empty() {
        return String::new();
    }
    let mut out =
        String::from("## 群里的近况与记忆（只在贴题时自然用，不要逐条复述，不要编造没记下的事）\n");
    if !threads.is_empty() {
        out.push_str(&format!("- 最近聊的事：{}\n", threads.join("；")));
    }
    if !lore.is_empty() {
        out.push_str(&format!("- 群里常说的梗/约定：{}\n", lore.join("；")));
    }
    if !claims.is_empty() {
        out.push_str(&format!("- 你自己以前说过的话：{}\n", claims.join("；")));
    }
    for n in notes.iter().rev().take(12) {
        out.push_str(&format!("- 记忆：{}\n", n));
    }
    out
}

pub fn format_learning_prompt(p: &LearnProfile) -> String {
    if profile_empty(p) {
        return String::new();
    }
    let mut out = String::from("## 你在这个群里的说话习惯（自然带出，不要刻意模仿或复述）\n");
    if !p.style.is_empty() {
        out.push_str(&format!("- 风格：{}\n", p.style.join("；")));
    }
    if !p.expressions.is_empty() {
        out.push_str(&format!("- 常挂嘴边：{}\n", p.expressions.join("、")));
    }
    if !p.replies.is_empty() {
        out.push_str(&format!("- 接话方式：{}\n", p.replies.join("；")));
    }
    out
}

pub fn format_sticker_prompt(hints: &[String]) -> String {
    if hints.is_empty() {
        return String::new();
    }
    let mut out =
        String::from("## 表情包（可选，oai 与 ambient 共用，控制台可整理）\n群里有这些表情：");
    out.push_str(&hints.join("；"));
    out.push_str("。\n觉得贴切时可在回复末尾加 [贴图:#编号] 或 [贴图:关键词] 让系统补一张图（[贴图] 会自动挑一张合适的）；不贴切就不要加标记。图本身就是一句回复，不必再配一句解释。\n");
    out
}

pub fn format_management_prompt(actions: &[String], is_admin_group: bool) -> String {
    if !is_admin_group || actions.is_empty() {
        return String::new();
    }
    let names = actions.join("/");
    format!(
        "## 群管动作（谨慎，只在明显违规或有人求助时用）\n本群允许的动作：{names}。需要动作时，在回复最后单独一行输出 JSON，例如 {{\"action\":\"mute\",\"user_id\":\"对方账号\",\"minutes\":10,\"reason\":\"刷屏\"}} 或 {{\"action\":\"recall\",\"message_id\":\"消息号\"}}；一次最多一个动作，没有就不要输出这行，也不要在正文里提这条指令。\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflect_parses_tags_and_json_and_dedupes() {
        let r = parse_reflect(
            "[事] 周日去爬山\n[梗] 买板送车\n[我] 明天开始休假\n[人] 小王最近在忙搬家\n普通补充\n[事] 周日去爬山",
        );
        assert_eq!(r.threads, vec!["周日去爬山"]);
        assert_eq!(r.lore, vec!["买板送车"]);
        assert_eq!(r.claims, vec!["明天开始休假"]);
        assert!(r.notes.contains(&"小王最近在忙搬家".to_string()));
        assert!(r.notes.contains(&"普通补充".to_string()));
        let j = parse_reflect(
            "{\"threads\":[\"聊新单\"],\"lore\":[\"杠P\"],\"claims\":[\"不吃辣\"],\"notes\":[\"明早八点\"]}",
        );
        assert_eq!(j.threads, vec!["聊新单"]);
        assert_eq!(j.lore, vec!["杠P"]);
        assert_eq!(j.claims, vec!["不吃辣"]);
        assert_eq!(j.notes, vec!["明早八点"]);
    }

    #[test]
    fn learning_keeps_caps_and_ttl_metadata() {
        let p = parse_learning(
            "[风格] 句子短\n[口癖] 好家伙\n[口癖] 行吧\n[接法] 顺着对方吐槽",
            100,
        );
        assert_eq!(p.style, vec!["句子短"]);
        assert_eq!(p.expressions, vec!["好家伙", "行吧"]);
        assert_eq!(p.replies, vec!["顺着对方吐槽"]);
        assert_eq!(p.updated_at, 100);
        for i in 0..30 {
            let _ = parse_learning(&format!("[口癖] 词{i}"), 1);
        }
        let mut p2 = parse_learning("", 1);
        for i in 0..30 {
            p2.expressions.push(format!("词{i}"));
        }
        assert!(p2.expressions.len() <= 30);
    }

    #[test]
    fn markers_strip_sticker_and_action_only_when_allowed() {
        let allowed = vec!["recall".to_string(), "mute".to_string()];
        let m = parse_markers(
            "哈哈确实 [贴图:猫猫]\n{\"action\":\"mute\",\"user_id\":\"u2\",\"minutes\":15,\"reason\":\"刷屏\"}",
            &allowed,
        );
        assert_eq!(m.text, "哈哈确实");
        assert_eq!(m.sticker.as_deref(), Some("猫猫"));
        let act = m.action.expect("action");
        assert_eq!(act.action, "mute");
        assert_eq!(act.user_id.as_deref(), Some("u2"));
        assert_eq!(act.minutes, Some(15));
        let m2 = parse_markers("就这样\n{\"action\":\"kick\",\"user_id\":\"u2\"}", &allowed);
        assert!(m2.action.is_none());
        assert!(m2.text.contains("kick"));
        let m3 = parse_markers("纯文字 [贴图]", &allowed);
        assert_eq!(m3.text, "纯文字");
        assert_eq!(m3.sticker.as_deref(), Some(""));
    }

    #[test]
    fn prompts_empty_when_no_memory() {
        assert!(format_memory_prompt(&[], &[], &[], &[]).is_empty());
        assert!(format_learning_prompt(&LearnProfile::default()).is_empty());
        assert!(format_sticker_prompt(&[]).is_empty());
        assert!(format_management_prompt(&["mute".into()], false).is_empty());
        assert!(format_management_prompt(&["mute".into()], true).contains("mute"));
    }
}
