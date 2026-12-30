//! Markdown 解析（Folio 版）：标题 / 段落 / 列表（含任务与一层嵌套）/ 引用 /
//! 围栏代码（带语言标签与轻量高亮）/ GFM 表格 / 分隔线，以及内联样式。

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: Option<String>,
}

impl Inline {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Default::default()
        }
    }
    fn same_style(&self, o: &Inline) -> bool {
        self.bold == o.bold
            && self.italic == o.italic
            && self.code == o.code
            && self.strike == o.strike
            && self.link == o.link
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug)]
pub struct MdListItem {
    pub inlines: Vec<Inline>,
    pub checked: Option<bool>,
    pub depth: u8,
}

#[derive(Clone, Debug)]
pub enum MdBlock {
    Heading {
        level: u8,
        inlines: Vec<Inline>,
    },
    Paragraph {
        inlines: Vec<Inline>,
    },
    List {
        ordered: bool,
        start: u32,
        items: Vec<MdListItem>,
    },
    Quote {
        inlines: Vec<Inline>,
    },
    Code {
        lang: String,
        code: String,
    },
    Table {
        aligns: Vec<MdAlign>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
}

fn push_inline(out: &mut Vec<Inline>, item: Inline) {
    if item.text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.same_style(&item) {
            last.text.push_str(&item.text);
            return;
        }
    }
    out.push(item);
}

/// 解析内联样式（粗体 / 斜体 / 删除线 / 行内代码 / 链接 / 反斜杠转义）。
pub fn parse_inline(text: &str) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    parse_inline_into(text, &Inline::default(), &mut out);
    out
}

fn parse_inline_into(text: &str, style: &Inline, out: &mut Vec<Inline>) {
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut buf = String::new();
    let flush = |buf: &mut String, out: &mut Vec<Inline>| {
        if !buf.is_empty() {
            let mut it = style.clone();
            it.text = std::mem::take(buf);
            push_inline(out, it);
        }
    };
    while i < n {
        let ch = text[i..].chars().next().unwrap();
        // 转义
        if ch == '\\' && i + 1 < n {
            let nx = text[i + 1..].chars().next().unwrap();
            if nx.is_ascii_punctuation() {
                buf.push(nx);
                i += 1 + nx.len_utf8();
                continue;
            }
        }
        // 行内代码
        if ch == '`' {
            let run = bytes[i..].iter().take_while(|b| **b == b'`').count();
            let fence = "`".repeat(run);
            if let Some(rel) = text[i + run..].find(&fence) {
                let inner = &text[i + run..i + run + rel];
                flush(&mut buf, out);
                let mut it = style.clone();
                it.code = true;
                let trimmed = inner.trim_matches(' ');
                // 仅当两端各有一个空格时才去空格（CommonMark）
                let content = if inner.starts_with(' ') && inner.ends_with(' ') && inner.len() >= 2 && !trimmed.is_empty() {
                    trimmed
                } else {
                    inner
                };
                it.text = content.to_string();
                push_inline(out, it);
                i += run + rel + run;
                continue;
            }
        }
        // 链接 [text](url)
        if ch == '[' {
            if let Some(close_rel) = text[i + 1..].find("](") {
                let close = i + 1 + close_rel;
                if let Some(end_rel) = text[close + 2..].find(')') {
                    let end = close + 2 + end_rel;
                    let label = &text[i + 1..close];
                    let url = text[close + 2..end].trim();
                    if !label.is_empty() && !url.is_empty() && !url.contains([' ', '\n']) {
                        flush(&mut buf, out);
                        let mut st = style.clone();
                        st.link = Some(url.to_string());
                        parse_inline_into(label, &st, out);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        // 粗体 / 斜体 / 删除线
        if ch == '*' || ch == '_' || ch == '~' {
            let run = bytes[i..].iter().take_while(|b| **b == ch as u8).count();
            let prev_alnum = text[..i].chars().next_back().map(|c| c.is_alphanumeric()).unwrap_or(false);
            let next_alnum = text[i + run..].chars().next().map(|c| c.is_alphanumeric()).unwrap_or(false);
            // '_' 在词内不当作强调
            let usable = (ch != '_' || (!prev_alnum && !next_alnum)) && run <= 2;
            if usable {
                let marker = &text[i..i + run];
                let mut search = i + run;
                let mut found = None;
                while let Some(rel) = text[search..].find(marker) {
                    let pos = search + rel;
                    // 跳过被反斜杠转义的闭合符
                    if pos > 0 && bytes[pos - 1] == b'\\' {
                        search = pos + 1;
                        continue;
                    }
                    if pos == i + run {
                        search = pos + 1;
                        continue;
                    }
                    found = Some(pos);
                    break;
                }
                if let Some(pos) = found {
                    let inner = &text[i + run..pos];
                    if !inner.trim().is_empty() && !inner.contains('\n') {
                        flush(&mut buf, out);
                        let mut st = style.clone();
                        match (ch, run) {
                            ('~', 2) => st.strike = true,
                            ('*', 2) | ('_', 2) => st.bold = true,
                            ('*', 1) | ('_', 1) => st.italic = true,
                            _ => {}
                        }
                        parse_inline_into(inner, &st, out);
                        i = pos + run;
                        continue;
                    }
                }
            }
        }
        buf.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut buf, out);
}

fn unordered_prefix(line: &str) -> Option<&str> {
    let t = line.trim_start();
    for p in ["- ", "* ", "+ ", "• ", "· "] {
        if let Some(rest) = t.strip_prefix(p) {
            return Some(rest);
        }
    }
    None
}

fn ordered_prefix(line: &str) -> Option<(u32, &str)> {
    let t = line.trim_start();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 4 {
        return None;
    }
    let rest = &t[digits.len()..];
    for sep in [". ", "、", ") ", "）"] {
        if let Some(r) = rest.strip_prefix(sep) {
            let num = digits.parse::<u32>().ok()?;
            return Some((num, r));
        }
    }
    None
}

fn is_hr(line: &str) -> bool {
    let t = line.trim();
    if t.len() < 3 {
        return false;
    }
    (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_'))
        && !t.contains(' ')
}

fn split_table_row(line: &str) -> Vec<String> {
    let t = line.trim().trim_matches('|');
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut esc = false;
    for ch in t.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            continue;
        }
        match ch {
            '\\' => esc = true,
            '|' => {
                cells.push(cur.trim().to_string());
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn parse_table_align(line: &str) -> Option<Vec<MdAlign>> {
    let t = line.trim();
    if !t.contains('-') {
        return None;
    }
    let cells = split_table_row(t);
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::new();
    for c in &cells {
        let s = c.trim();
        let left = s.starts_with(':');
        let right = s.ends_with(':');
        let core = s.trim_matches(':');
        if core.is_empty() || !core.chars().all(|ch| ch == '-') {
            return None;
        }
        aligns.push(match (left, right) {
            (true, true) => MdAlign::Center,
            (_, true) => MdAlign::Right,
            _ => MdAlign::Left,
        });
    }
    Some(aligns)
}

fn fence_open(line: &str) -> Option<(usize, String)> {
    let t = line.trim_start();
    if !t.starts_with("```") && !t.starts_with("~~~") {
        return None;
    }
    let ch = t.chars().next()?;
    let len = t.chars().take_while(|c| *c == ch).count();
    if len < 3 {
        return None;
    }
    let lang = t[len..].trim().chars().take(24).collect::<String>();
    Some((len, lang))
}

fn is_fence_close(line: &str, open_char: char, open_len: usize) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| c == open_char) && t.chars().count() >= open_len
}

/// 判断一行是否是块起始（用于段落终止）。
fn starts_block(lines: &[&str], i: usize) -> bool {
    let line = lines[i];
    let t = line.trim_start();
    if t.is_empty() {
        return true;
    }
    if fence_open(line).is_some() || t.starts_with('>') || is_hr(line) {
        return true;
    }
    if t.starts_with("#### ") || t.starts_with("### ") || t.starts_with("## ") || t.starts_with("# ") {
        return true;
    }
    if unordered_prefix(line).is_some() || ordered_prefix(line).is_some() {
        return true;
    }
    // 表格：当前行含 | 且下一行是分隔行
    if line.contains('|') && i + 1 < lines.len() && parse_table_align(lines[i + 1]).is_some() {
        return true;
    }
    false
}

pub fn parse_markdown(text: &str) -> Vec<MdBlock> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut blocks: Vec<MdBlock> = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim_start();
        if t.trim().is_empty() {
            i += 1;
            continue;
        }
        // 围栏代码
        if let Some((fence_len, lang)) = fence_open(line) {
            let open_char = t.chars().next().unwrap_or('`');
            let mut code_lines: Vec<String> = Vec::new();
            i += 1;
            while i < lines.len() && !is_fence_close(lines[i], open_char, fence_len) {
                code_lines.push(lines[i].to_string());
                i += 1;
            }
            if i < lines.len() {
                i += 1; // 跳过闭合围栏
            }
            blocks.push(MdBlock::Code {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }
        // 标题
        let heading = ["#### ", "### ", "## ", "# "]
            .iter()
            .position(|p| t.starts_with(p))
            .map(|idx| (idx, &t[["#### ", "### ", "## ", "# "][idx].len()..]));
        if let Some((idx, rest)) = heading {
            let level = match idx {
                0 => 4,
                1 => 3,
                2 => 2,
                _ => 2,
            };
            let text = rest.trim_end().trim_end_matches('#').trim();
            blocks.push(MdBlock::Heading {
                level,
                inlines: parse_inline(text),
            });
            i += 1;
            continue;
        }
        // 分隔线
        if is_hr(line) {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }
        // 引用
        if t.starts_with('>') {
            let mut qlines: Vec<String> = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim_start();
                if let Some(q) = qt.strip_prefix('>') {
                    qlines.push(q.strip_prefix(' ').unwrap_or(q).to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            let joined = qlines.join("\n");
            blocks.push(MdBlock::Quote {
                inlines: parse_inline(&joined),
            });
            continue;
        }
        // 表格
        if line.contains('|') && i + 1 < lines.len() {
            if let Some(aligns) = parse_table_align(lines[i + 1]) {
                let head_cells = split_table_row(line);
                let ncols = aligns.len().max(head_cells.len());
                let head: Vec<Vec<Inline>> = (0..ncols)
                    .map(|c| parse_inline(head_cells.get(c).map(|s| s.as_str()).unwrap_or("")))
                    .collect();
                let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
                i += 2;
                while i < lines.len() {
                    let rl = lines[i];
                    if rl.trim().is_empty() || !rl.contains('|') {
                        break;
                    }
                    let cells = split_table_row(rl);
                    let row: Vec<Vec<Inline>> = (0..ncols)
                        .map(|c| parse_inline(cells.get(c).map(|s| s.as_str()).unwrap_or("")))
                        .collect();
                    rows.push(row);
                    i += 1;
                }
                blocks.push(MdBlock::Table { aligns, head, rows });
                continue;
            }
        }
        // 列表
        if unordered_prefix(line).is_some() || ordered_prefix(line).is_some() {
            let ordered = ordered_prefix(line).is_some();
            let start = ordered_prefix(line).map(|(n, _)| n).unwrap_or(1);
            let mut items: Vec<MdListItem> = Vec::new();
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() {
                    if i + 1 < lines.len()
                        && (if ordered { ordered_prefix(lines[i + 1]).is_some() } else { unordered_prefix(lines[i + 1]).is_some() })
                    {
                        i += 1;
                        continue;
                    }
                    break;
                }
                let indent = l.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                let depth: u8 = if indent >= 2 { 1 } else { 0 };
                let (body, is_ordered_item) = if let Some(rest) = unordered_prefix(l) {
                    (Some(rest), false)
                } else if let Some((_, rest)) = ordered_prefix(l) {
                    (Some(rest), true)
                } else {
                    (None, false)
                };
                if let Some(body) = body {
                    if is_ordered_item != ordered && depth == 0 {
                        break;
                    }
                    let (checked, body) = if !ordered {
                        let b = body.trim_start();
                        if let Some(r) = b.strip_prefix("[ ] ") {
                            (Some(false), r)
                        } else if let Some(r) = b.strip_prefix("[x] ").or_else(|| b.strip_prefix("[X] ")) {
                            (Some(true), r)
                        } else {
                            (None, body)
                        }
                    } else {
                        (None, body)
                    };
                    items.push(MdListItem {
                        inlines: parse_inline(body.trim_end()),
                        checked,
                        depth,
                    });
                    i += 1;
                } else if let Some(last) = items.last_mut() {
                    let cont = l.trim();
                    if !cont.is_empty() && !starts_block(&lines, i) {
                        let mut extra = vec![Inline::plain("\n")];
                        extra.extend(parse_inline(cont));
                        last.inlines.extend(extra);
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            if !items.is_empty() {
                blocks.push(MdBlock::List { ordered, start, items });
                continue;
            }
        }
        // 段落
        let mut para: Vec<&str> = Vec::new();
        while i < lines.len() {
            if !para.is_empty() && starts_block(&lines, i) {
                break;
            }
            if lines[i].trim().is_empty() {
                break;
            }
            para.push(lines[i].trim_end());
            i += 1;
        }
        let joined = para.join("\n");
        blocks.push(MdBlock::Paragraph {
            inlines: parse_inline(&joined),
        });
    }
    blocks
}

// ---------------------------------------------------------------------------
// 轻量代码高亮（JSON / TOML / YAML / SHELL / RUST / PYTHON / JS / SQL / 通用）
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
    Plain,
    Keyword,
    Str,
    Num,
    Com,
    Punct,
    Key,
}

pub fn highlight_line(lang: &str, line: &str) -> Vec<(Tok, String)> {
    let l = lang.to_ascii_lowercase();
    let kind = if l.contains("json") {
        1
    } else if l.contains("toml") || l.contains("ini") || l.contains("conf") {
        2
    } else if l.contains("yaml") || l.contains("yml") {
        3
    } else if l.contains("sh") || l.contains("bash") || l.contains("zsh") || l.contains("shell") || l.contains("console") {
        4
    } else if l.contains("rust") {
        5
    } else if l.contains("py") {
        6
    } else if l.contains("js") || l.contains("ts") || l.contains("javascript") || l.contains("typescript") {
        7
    } else if l.contains("sql") {
        8
    } else {
        9
    };
    let keywords: &[&str] = match kind {
        4 => &["if", "then", "else", "elif", "fi", "for", "do", "done", "while", "case", "esac", "function", "in", "export", "local", "return", "echo", "sudo", "cd", "set", "source"],
        5 => &["fn", "let", "mut", "pub", "use", "mod", "impl", "struct", "enum", "trait", "match", "if", "else", "for", "while", "loop", "return", "async", "await", "move", "ref", "self", "Self", "const", "static", "type", "where", "crate", "super", "dyn", "as", "in"],
        6 => &["def", "class", "import", "from", "return", "if", "elif", "else", "for", "while", "in", "not", "and", "or", "with", "as", "try", "except", "finally", "raise", "lambda", "yield", "async", "await", "pass", "None", "True", "False"],
        7 => &["function", "const", "let", "var", "return", "if", "else", "for", "while", "of", "in", "new", "class", "import", "export", "from", "async", "await", "try", "catch", "throw", "typeof", "null", "undefined", "true", "false", "interface", "type"],
        8 => &["SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "JOIN", "LEFT", "RIGHT", "ON", "GROUP", "BY", "ORDER", "LIMIT", "AS", "AND", "OR", "CREATE", "TABLE", "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "join", "on", "group", "by", "order", "limit", "as", "and", "or", "create", "table"],
        1 => &["true", "false", "null"],
        2 => &["true", "false"],
        3 => &["true", "false", "null", "yes", "no"],
        _ => &[],
    };
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut out: Vec<(Tok, String)> = Vec::new();
    let push = |out: &mut Vec<(Tok, String)>, k: Tok, s: &str| {
        if s.is_empty() {
            return;
        }
        if let Some((lk, ls)) = out.last_mut() {
            if *lk == k {
                ls.push_str(s);
                return;
            }
        }
        out.push((k, s.to_string()));
    };
    let mut i = 0usize;
    while i < n {
        let c = chars[i];
        if c == ' ' || c == '\t' {
            let mut j = i + 1;
            while j < n && (chars[j] == ' ' || chars[j] == '\t') {
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            push(&mut out, Tok::Plain, &s);
            i = j;
            continue;
        }
        // 注释
        let comment_start = match kind {
            4 | 6 | 2 | 3 => c == '#' && (i == 0 || chars[i - 1] == ' ' || chars[i - 1] == '\t'),
            5 | 7 => c == '/' && i + 1 < n && chars[i + 1] == '/',
            8 => c == '-' && i + 1 < n && chars[i + 1] == '-',
            _ => false,
        };
        if comment_start {
            let s: String = chars[i..].iter().collect();
            push(&mut out, Tok::Com, &s);
            break;
        }
        // 字符串
        if c == '"' || c == '\'' || c == '`' {
            let quote = c;
            let mut j = i + 1;
            while j < n {
                if chars[j] == '\\' && j + 1 < n {
                    j += 2;
                    continue;
                }
                if chars[j] == quote {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            let mut k = j;
            while k < n && chars[k] == ' ' {
                k += 1;
            }
            let is_key = (kind == 1 || kind == 2 || kind == 3) && k < n && chars[k] == ':';
            push(&mut out, if is_key { Tok::Key } else { Tok::Str }, &s);
            i = j;
            continue;
        }
        // 数字
        if c.is_ascii_digit() && !(i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_')) {
            let mut j = i + 1;
            while j < n
                && (chars[j].is_ascii_alphanumeric()
                    || chars[j] == '.'
                    || chars[j] == '_'
                    || ((chars[j] == '+' || chars[j] == '-') && (chars[j - 1] == 'e' || chars[j - 1] == 'E')))
            {
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            push(&mut out, Tok::Num, &s);
            i = j;
            continue;
        }
        // 标识符 / 关键字 / 键
        if c.is_alphabetic() || c == '_' || c == '$' || c == '-' || c == '@' {
            let mut j = i + 1;
            while j < n && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '-' || chars[j] == '$') {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let mut k = j;
            while k < n && chars[k] == ' ' {
                k += 1;
            }
            let next_is_colon = k < n && chars[k] == ':' && !(k + 1 < n && chars[k + 1] == ':');
            let next_is_eq = k < n && chars[k] == '=' && !(k + 1 < n && chars[k + 1] == '=');
            let line_prefix: String = chars[..i].iter().collect();
            let is_key = ((kind == 1 || kind == 2 || kind == 3) && next_is_colon)
                || ((kind == 2 || kind == 3) && (next_is_eq || next_is_colon) && line_prefix.trim().is_empty());
            let tok = if is_key {
                Tok::Key
            } else if keywords.iter().any(|kw| *kw == word) {
                Tok::Keyword
            } else {
                Tok::Plain
            };
            push(&mut out, tok, &word);
            i = j;
            continue;
        }
        // 标点
        if "{}[]()<>,;:=+-*/%&|!?.".contains(c) {
            let mut j = i + 1;
            while j < n && "{}[]()<>,;:=+-*/%&|!?.".contains(chars[j]) {
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            push(&mut out, Tok::Punct, &s);
            i = j;
            continue;
        }
        push(&mut out, Tok::Plain, &c.to_string());
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks_and_inline() {
        let md = "## 标题\n**重点** 与 `code<1>` 未闭合 `尾\n\n- 第一项\n- 第二项\n  - 子项\n\n> 引用行\n\n```bash\necho hi # c\n```\n<script>x</script>";
        let blocks = parse_markdown(md);
        assert!(matches!(&blocks[0], MdBlock::Heading { level: 2, inlines } if inlines[0].text == "标题"));
        let MdBlock::Paragraph { inlines } = &blocks[1] else { panic!("para") };
        assert!(inlines.iter().any(|i| i.bold && i.text == "重点"));
        assert!(inlines.iter().any(|i| i.code && i.text == "code<1>"));
        assert!(inlines.iter().any(|i| i.text.contains("`尾")));
        let MdBlock::List { items, ordered: false, .. } = &blocks[2] else { panic!("list") };
        assert_eq!(items.len(), 3);
        assert_eq!(items[2].depth, 1);
        let MdBlock::Code { lang, code } = &blocks[4] else { panic!("code") };
        assert_eq!(lang, "bash");
        assert_eq!(code, "echo hi # c");
        let MdBlock::Paragraph { inlines } = &blocks[5] else { panic!("tail") };
        assert!(inlines[0].text.contains("<script>"));
    }

    #[test]
    fn parses_tables_tasks_and_links() {
        let md = "| 名称 | 值 |\n| :--- | ---: |\n| **甲** | 1 |\n| 乙 | 2 |\n\n- [x] 完成\n- [ ] 待办\n\n见 [文档](https://example.com) 与 ~~删除~~";
        let blocks = parse_markdown(md);
        let MdBlock::Table { aligns, head, rows } = &blocks[0] else { panic!("table") };
        assert_eq!(head.len(), 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(aligns[1], MdAlign::Right);
        let MdBlock::List { items, .. } = &blocks[1] else { panic!("tasks") };
        assert_eq!(items[0].checked, Some(true));
        assert_eq!(items[1].checked, Some(false));
        let MdBlock::Paragraph { inlines } = &blocks[2] else { panic!("p") };
        assert!(inlines.iter().any(|i| i.link.as_deref() == Some("https://example.com")));
        assert!(inlines.iter().any(|i| i.strike));
    }

    #[test]
    fn highlights_json_and_shell() {
        let toks = highlight_line("json", r#"{"key": "value", "n": 12, "ok": true}"#);
        assert!(toks.iter().any(|(k, _)| *k == Tok::Key));
        assert!(toks.iter().any(|(k, _)| *k == Tok::Str));
        assert!(toks.iter().any(|(k, _)| *k == Tok::Num));
        let toks = highlight_line("bash", "echo hi # note");
        assert!(toks.iter().any(|(k, s)| *k == Tok::Com && s.contains("note")));
    }
}
