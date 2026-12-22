//! 进程内共用的文本处理：中文分词，以及比对之前把一句话收拾成统一的样子。
//!
//! Jieba 首次使用会载入词典，构造一次就够了。分词不再随每条消息落盘：
//! 词云要图时从 `message_records.content_rich` 现切，AI 资讯的关键词也现切。
//! 这样每条消息少一次 jieba、少一次阻塞线程往返，库里也少一列百来 MB 的中间结果。
//!
//! 放在框架层而不是某个插件里：AI 资讯也在切词，自动回复与违禁词也在用同一套
//! 归一化，插件之间不必为了一个只读函数互相 import。

use jieba_rs::Jieba;
use std::sync::OnceLock;

/// 全局分词器。
pub fn jieba() -> &'static Jieba {
    static JIEBA: OnceLock<Jieba> = OnceLock::new();
    JIEBA.get_or_init(Jieba::new)
}

/// 切成以空格分隔的词串；空白文本给空串。
pub fn words(text: &str) -> String {
    jieba()
        .cut(text, false)
        .into_iter()
        .map(|token| token.word)
        .collect::<Vec<_>>()
        .join(" ")
}

/// 富文本摘要里的占位段：[图片]、[@12345]、[动画表情] 这类不是用户说的话。
///
/// 词云在 `content_rich` 上现切词，先把这些段换成空格，切出来的词才与从前
/// 从纯文本段得到的一致；用户自己打的方括号（例如 `[笑]`）不在名单里，照常保留。
fn is_rich_marker(inner: &str) -> bool {
    inner.starts_with('@')
        || matches!(
            inner,
            "图片"
                | "动画表情"
                | "表情"
                | "语音"
                | "视频"
                | "音乐"
                | "戳一戳"
                | "猜拳"
                | "骰子"
                | "合并转发"
                | "回复"
                | "卡片"
                | "文件"
        )
}

/// 从 `content_rich` 还原纯文本并切词；空白文本给空串。
pub fn words_of_rich(rich: &str) -> String {
    let mut clean = String::with_capacity(rich.len());
    let mut rest = rich;
    while let Some(start) = rest.find('[') {
        clean.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else {
            clean.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inner = &after[..end];
        if is_rich_marker(inner) {
            clean.push(' ');
        } else {
            clean.push('[');
            clean.push_str(inner);
            clean.push(']');
        }
        rest = &after[end + 1..];
    }
    clean.push_str(rest);
    words(&clean).trim().to_string()
}

/// 比对用的归一化：全角转半角、不分大小写、去掉空白、标点与零宽字符。
///
/// 群里绕着词说话的办法就那么几种——「加 微 信」「加，微，信」「Ｖ信」、夹几个看不见的
/// 零宽空格。把两边都收拾成同一个样子再比，这些写法才对得上；代价是英文单词之间也不再有
/// 空格（`free money` 与 `freemoney` 同形），对中文群聊是划算的。
pub fn fold(text: &str) -> String {
    text.chars()
        .map(width)
        .filter(|c| !c.is_whitespace() && !punctuation(*c) && !invisible(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// 与 [`fold`] 同一套归一化，但保留每个折叠字符对应的原文字节区间。
/// 高亮命中时用它把折叠后的匹配位置映射回原文。
pub fn fold_map(text: &str) -> Vec<(char, usize, usize)> {
    let mut out = Vec::new();
    for (index, ch) in text.char_indices() {
        let end = index + ch.len_utf8();
        let ch = width(ch);
        if ch.is_whitespace() || punctuation(ch) || invisible(ch) {
            continue;
        }
        for lower in ch.to_lowercase() {
            out.push((lower, index, end));
        }
    }
    out
}

/// 正则比对用的归一化：全角转半角、不分大小写、去掉零宽字符，但保留空白与标点——
/// 正则里的 `\s*`、`[，,]` 还得对得上。想连空白一起忽略就写折叠后的文本。
pub fn plain(text: &str) -> String {
    text.chars()
        .map(width)
        .filter(|c| !invisible(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// 全角 ASCII 转半角；其余原样。
fn width(c: char) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// 句子里的标点（中英文都算）。折叠时丢掉，只留下「说了什么」。
fn punctuation(c: char) -> bool {
    const MARKS: &str = "，。、；：？！“”‘’（）【】《》〈〉「」『』…—～·〜・｡､";
    c.is_ascii_punctuation() || MARKS.contains(c)
}

/// 看不见、也不该参与比对的字符：零宽空格、零宽连接符、软连字符之类。
fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}' | '\u{00AD}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_cloud_text_drops_rich_markers_but_keeps_user_brackets() {
        let rich = "今天[图片]好热[@12345]啊[笑][动画表情]";
        let words = words_of_rich(rich);
        assert!(words.contains("今天"));
        assert!(words.contains("笑"));
        assert!(!words.contains("图片"));
        assert!(!words.contains("@12345"));
        assert!(!words.contains("动画表情"));
        assert_eq!(words_of_rich("   "), "");
    }

    #[test]
    fn folding_ignores_spaces_punctuation_width_and_invisible_marks() {
        assert_eq!(fold("怎么 下载？？"), "怎么下载");
        assert_eq!(fold("ＱＱ群！"), "qq群");
        assert_eq!(fold("  Hello, World. "), "helloworld");
        assert_eq!(fold("加\u{200B}微\u{200B}信"), "加微信");
        assert_eq!(fold("加，微，信"), "加微信");
    }
}
