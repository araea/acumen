//! 序号选择：把「1-20 25」「全部 除 3 7」这类写法折成一组序号。
//!
//! 潜水名单与入群验证留档都按序号挑人，写法与回显共用这一份，免得两处各认一套、
//! 一个是「1~5」另一个不认。序号从 1 开始，越界即报错，空选择也报错。

/// 序号区间：「1-20 25」「1~5，8、10到12」「全部」「全部 除 3 7」「1-30 !5」。
pub fn picks(text: &str, max: usize) -> Result<Vec<u32>, String> {
    let max = u32::try_from(max).unwrap_or(u32::MAX);
    if max == 0 {
        return Err("名单上没有人".into());
    }
    let text: String = text
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            '～' | '~' | '—' | '–' | '－' | '到' | '至' => '-',
            '，' | ',' | '、' | '；' | ';' => ' ',
            '！' => '!',
            _ => c,
        })
        .collect();
    let mut chosen: Vec<u32> = Vec::new();
    let mut dropped: Vec<u32> = Vec::new();
    let mut excluding = false;
    let parse = |n: &str| -> Result<u32, String> {
        let n: u32 = n
            .trim()
            .parse()
            .map_err(|_| format!("「{n}」不是序号；写法如「1-20 25」「全部 除 3 7」"))?;
        if n == 0 || n > max {
            return Err(format!("序号 {n} 不在名单上（1-{max}）"));
        }
        Ok(n)
    };
    for token in text.split_whitespace() {
        let (token, negate) = match token.strip_prefix('!') {
            Some(rest) => (rest, true),
            None => (token, false),
        };
        if matches!(token, "除" | "除了" | "不要" | "排除" | "不含") {
            excluding = true;
            continue;
        }
        let range: Vec<u32> = match token {
            "全部" | "所有" | "全" | "all" => (1..=max).collect(),
            "" => continue,
            _ => match token.split_once('-') {
                Some((a, b)) => {
                    let (a, b) = (parse(a)?, parse(b)?);
                    (a.min(b)..=a.max(b)).collect()
                }
                None => vec![parse(token)?],
            },
        };
        if excluding || negate {
            dropped.extend(range);
        } else {
            chosen.extend(range);
        }
    }
    if chosen.is_empty() && !dropped.is_empty() {
        chosen = (1..=max).collect();
    }
    chosen.retain(|n| !dropped.contains(n));
    chosen.sort_unstable();
    chosen.dedup();
    if chosen.is_empty() {
        return Err("要选哪几个？写序号，比如「1-20 25」，或「全部」".into());
    }
    Ok(chosen)
}

/// 把序号写回「1-20、25」。
pub fn ranges(picks: &[u32]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut iter = picks.iter().copied().peekable();
    while let Some(start) = iter.next() {
        let mut end = start;
        while iter.peek() == Some(&(end + 1)) {
            end = iter.next().unwrap_or(end);
        }
        out.push(if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
    }
    out.join("、")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_understand_ranges_lists_and_exclusions() {
        assert_eq!(picks("1-3 5", 10).unwrap(), vec![1, 2, 3, 5]);
        assert_eq!(
            picks("３～１，8、10到10", 10).unwrap(),
            vec![1, 2, 3, 8, 10]
        );
        assert_eq!(picks("全部 除 2 4-9", 10).unwrap(), vec![1, 3, 10]);
        assert_eq!(picks("1-5 !3", 10).unwrap(), vec![1, 2, 4, 5]);
        assert_eq!(picks("!1", 3).unwrap(), vec![2, 3]);
        assert!(picks("11", 10).unwrap_err().contains("不在名单上"));
        assert!(picks("", 10).is_err());
        assert!(picks("abc", 10).is_err());
    }

    #[test]
    fn ranges_fold_back() {
        assert_eq!(ranges(&[1, 2, 3, 5, 7, 8]), "1-3、5、7-8");
        assert_eq!(ranges(&[4]), "4");
    }
}
