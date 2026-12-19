//! 模型最终输出里的控制记号：`[silent]` 与 `[focus:…]`。
//!
//! 这些记号是给框架看的，不是要说给群友听的话。以前只有搭话路径认识 `[silent]`，
//! 房间路径把它当正文渲染，结果群友收到一张写着 `[silent]` 的图片或一句纯文本；
//! 模型大小写、全角括号、加粗写法稍微变一点，也会漏过去。这里把「控制行」的识别
//! 收成一份，所有最终出口都用它：先洗净协议残片，再摘掉控制行，剩下的才是正文。
//!
//! 只有整行（或行末）是控制记号时才摘。句子里正常提到 `[silent]` 这个词、
//! 群友本来就会打的 `[笑]` 都原样保留。

use super::{attention, protocol};
use regex::Regex;
use std::borrow::Cow;
use std::sync::OnceLock;

/// 最终回复经过控制记号清洗后的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Filtered {
    /// 可以发出去的正文（保留原有段落与换行）。
    pub text: String,
    /// 整段最终输出只有控制记号、没有正文。
    pub silent: bool,
}

/// 去掉模型偶尔给控制行套上的列表符号、引用符号、标题符号或强调标记。
fn undecorate(line: &str) -> &str {
    let mut value = line.trim();
    loop {
        let before = value;
        value = value.trim();
        for marker in ["- ", "* ", "> ", "# "] {
            if let Some(rest) = value.strip_prefix(marker) {
                value = rest.trim_start();
            }
        }
        value = value.trim_matches('`').trim();
        if value.len() >= 4
            && ((value.starts_with("**") && value.ends_with("**"))
                || (value.starts_with("__") && value.ends_with("__")))
        {
            value = value[2..value.len() - 2].trim();
        } else if value.len() >= 2
            && ((value.starts_with('*') && value.ends_with('*'))
                || (value.starts_with('_') && value.ends_with('_')))
        {
            value = value[1..value.len() - 1].trim();
        }
        if value == before {
            return value;
        }
    }
}

/// 这一行是不是沉默记号：`[silent]`、`［SILENT］`、`【silent】`、`<silent>`，
/// 以及模型偶尔只写一个 `Silent` 的情况。允许尾随的句号 / 感叹号 / 波浪号。
pub(crate) fn is_silent_line(line: &str) -> bool {
    let clean = undecorate(line);
    let clean = clean.trim_end_matches(['.', '。', '!', '！', '~', '～']).trim();
    if clean.eq_ignore_ascii_case("silent") || clean.eq_ignore_ascii_case("silence") {
        return true;
    }
    const PAIRS: [(char, char); 6] = [
        ('[', ']'),
        ('［', '］'),
        ('【', '】'),
        ('(', ')'),
        ('（', '）'),
        ('<', '>'),
    ];
    for (open, close) in PAIRS {
        let Some(inner) = clean
            .strip_prefix(open)
            .and_then(|value| value.strip_suffix(close))
        else {
            continue;
        };
        let inner = inner
            .trim()
            .trim_end_matches(['.', '。', '!', '！', '~', '～'])
            .trim();
        if inner.eq_ignore_ascii_case("silent") || inner.eq_ignore_ascii_case("silence") {
            return true;
        }
    }
    false
}

/// 逐行清洗时用：控制行返回 `None`，普通行去掉行末附着的沉默记号后原样返回。
pub(crate) fn clean_spoken_line(line: &str) -> Option<Cow<'_, str>> {
    if attention::is_control(line) || is_silent_line(line) {
        return None;
    }
    let cleaned = strip_trailing_silent(line);
    (!cleaned.trim().is_empty()).then_some(cleaned)
}

/// 比较两段话是否相同：忽略空白与常见排版空白。
pub(crate) fn normalize(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 模型最后又写了一遍动作工具刚发出去的话？短句只认完全一致，长文允许包含关系。
pub(crate) fn duplicates_sent(text: &str, sent: &[String]) -> bool {
    let norm = normalize(text);
    if norm.is_empty() {
        return false;
    }
    sent.iter().any(|out| {
        let out = normalize(out);
        out == norm
            || (norm.chars().count() >= 12
                && !out.is_empty()
                && (out.contains(&norm) || norm.contains(&out)))
    })
}

/// 整段文字是不是只有沉默记号。
pub(crate) fn is_silence(text: &str) -> bool {
    let mut saw = false;
    for line in text.lines() {
        if line.trim().is_empty() || attention::is_control(line) {
            continue;
        }
        if is_silent_line(line) {
            saw = true;
            continue;
        }
        return false;
    }
    saw
}

/// 行末附带的 `[silent]`（正文与记号写在同一行时）摘掉；句中的记号不动。
fn strip_trailing_silent(line: &str) -> Cow<'_, str> {
    static TRAILING: OnceLock<Regex> = OnceLock::new();
    let re = TRAILING.get_or_init(|| {
        Regex::new(r"(?i)\s*(?:[\[［【(（<]\s*silen(?:t|ce)\s*[\]］】)）>])\s*$").unwrap()
    });
    match re.find(line) {
        Some(found) if found.start() > 0 => Cow::Owned(line[..found.start()].trim_end().to_string()),
        // 整行都是记号的情况交给 is_silent_line，这里不把它变成空串。
        _ => Cow::Borrowed(line),
    }
}

/// 逐行摘掉控制行（沉默与关注），只保留真正要发出去的正文。
fn filter_lines(raw: &str) -> Filtered {
    let mut lines = Vec::new();
    for line in raw.lines() {
        if attention::is_control(line) || is_silent_line(line) {
            continue;
        }
        let cleaned = strip_trailing_silent(line);
        if cleaned.trim().is_empty() {
            if line.trim().is_empty() && lines.last().is_some_and(|last: &String| !last.is_empty()) {
                lines.push(String::new());
            }
            continue;
        }
        lines.push(cleaned.into_owned());
    }
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    // 模型偶尔把 [silent] 包在代码围栏里；围栏里什么都不剩时也按沉默处理。
    if lines.iter().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty() || trimmed.starts_with("```") || trimmed.starts_with("~~~")
    }) {
        lines.clear();
    }
    let text = lines.join("\n");
    let silent = text.trim().is_empty();
    Filtered { text, silent }
}

/// 发出去的最终正文：先洗掉伪工具调用、引用标签与行首 `[reply]`，再摘控制行。
///
/// `[focus:…]` 在房间路径没有对应的关注状态，同样是给框架看的记号，一起摘掉；
/// 搭话路径在进入 [`super::pace::parse`] 之前已经先提取过关注更新，这里只负责正文。
pub(crate) fn strip_final(raw: &str) -> Filtered {
    let cleaned = protocol::clean(raw);
    let (without_reply, _) = protocol::take_reply_markers(&cleaned);
    filter_lines(&without_reply)
}

/// 只清洗一段普通文本（工具参数的 text 字段）：摘掉控制行，但不碰引用头。
pub(crate) fn strip_silent(raw: &str) -> Filtered {
    filter_lines(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_markers_are_never_spoken() {
        for raw in [
            "[silent]",
            "[Silent]",
            " [ SILENT ] ",
            "［silent］",
            "【Silent】",
            "<silent>",
            "(silent)",
            "Silent",
            "silent。",
            "**［silent］**",
            "```\n[silent]\n```",
            "[silent]\n[focus:{\"seconds\":0}]",
        ] {
            let filtered = strip_final(raw);
            assert!(filtered.silent, "{raw:?} 应判为沉默：{filtered:?}");
            assert!(filtered.text.is_empty(), "{raw:?}");
        }
    }

    #[test]
    fn body_survives_trailing_silence_and_reply_markers() {
        let filtered = strip_final("[reply:42] 这里是正文。\n[silent]");
        assert!(!filtered.silent);
        assert_eq!(filtered.text, "这里是正文。");

        let filtered = strip_final("只有一句话 [silent]");
        assert_eq!(filtered.text, "只有一句话");

        let filtered = strip_final("第一段\n\n[silent]\n\n第二段");
        assert_eq!(filtered.text, "第一段\n\n第二段");
    }

    #[test]
    fn ordinary_brackets_and_mentions_are_kept() {
        let filtered = strip_final("他说[笑]了，[silent] 这个词不是控制行");
        assert!(!filtered.silent);
        assert_eq!(filtered.text, "他说[笑]了，[silent] 这个词不是控制行");
    }

    #[test]
    fn silence_text_in_tool_part_is_dropped() {
        assert!(strip_silent("[silent]").silent);
        assert_eq!(strip_silent("正文\n[silent]").text, "正文");
    }
}
