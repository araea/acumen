//! `/research`（AI 行业数据月报）索引与正文 Markdown 解析。

#[derive(Clone, Debug, Default)]
pub struct ResearchStat {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct ResearchItem {
    pub text: String,
    pub url: String,
    pub meta: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ResearchSection {
    pub title: String,
    pub paragraphs: Vec<String>,
    pub stats: Vec<ResearchStat>,
    pub items: Vec<ResearchItem>,
    pub links: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct ResearchDoc {
    pub title: String,
    pub period: String,
    pub intro: String,
    pub page_url: String,
    pub csv_url: String,
    pub sections: Vec<ResearchSection>,
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct ResearchIndexEntry {
    pub label: String,
    pub key: String,
    pub url: String,
    pub md_url: String,
    pub summary: String,
}

fn parse_link(s: &str) -> Option<(String, String, String)> {
    let t = s.trim();
    let rest = t.strip_prefix('[')?;
    let (label, tail) = rest.split_once("](")?;
    let end = tail.find(')')?;
    let url = tail[..end].trim().to_string();
    let after = tail[end + 1..].to_string();
    Some((label.trim().to_string(), url, after))
}

pub fn parse_research_index(md: &str) -> Vec<ResearchIndexEntry> {
    let mut out = Vec::new();
    for line in md.lines() {
        let l = line.trim();
        if !l.starts_with("- [") {
            continue;
        }
        if let Some((label, url, after)) = parse_link(&l[2..]) {
            let key = url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string();
            let mut md_url = String::new();
            let mut probe = after.as_str();
            while let Some(pos) = probe.find('[') {
                if let Some((lbl, u, rest)) = parse_link(&probe[pos..]) {
                    if lbl.eq_ignore_ascii_case("markdown") {
                        md_url = u;
                    }
                    let consumed = probe.len() - rest.len();
                    probe = &probe[consumed..];
                } else {
                    break;
                }
            }
            let summary = after
                .split('[')
                .next()
                .unwrap_or("")
                .trim()
                .trim_start_matches('·')
                .trim()
                .to_string();
            out.push(ResearchIndexEntry {
                label,
                key,
                url,
                md_url,
                summary,
            });
        }
    }
    out
}

pub fn parse_research(md: &str) -> ResearchDoc {
    let mut doc = ResearchDoc::default();
    let mut sections: Vec<ResearchSection> = Vec::new();
    let mut cur: Option<ResearchSection> = None;
    let mut intro_lines: Vec<String> = Vec::new();
    let mut in_any_section = false;

    for raw in md.lines() {
        let line = raw.trim();
        if let Some(t) = line.strip_prefix("# ") {
            doc.title = t.trim().to_string();
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            if let Some(s) = cur.take() {
                sections.push(s);
            }
            cur = Some(ResearchSection {
                title: h.trim().to_string(),
                ..Default::default()
            });
            in_any_section = true;
            continue;
        }
        if !in_any_section {
            if line.is_empty() {
                continue;
            }
            if line.starts_with("https://aihot.news/research/") && doc.page_url.is_empty() {
                doc.page_url = line.to_string();
            } else if let Some((lbl, url, _)) = parse_link(line) {
                if lbl.eq_ignore_ascii_case("csv") && doc.csv_url.is_empty() {
                    doc.csv_url = url;
                }
            } else if !line.starts_with('[') {
                intro_lines.push(line.to_string());
            }
            continue;
        }
        let Some(sec) = cur.as_mut() else { continue };
        if let Some(rest) = line.strip_prefix("- ") {
            if let Some((label, url, after)) = parse_link(rest) {
                let meta: Vec<String> = after
                    .split(" · ")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                sec.items.push(ResearchItem {
                    text: label,
                    url,
                    meta,
                });
            } else if let Some((label, value)) = rest.split_once(" · ") {
                sec.stats.push(ResearchStat {
                    label: label.trim().to_string(),
                    value: value.trim().to_string(),
                });
            } else if !rest.trim().is_empty() {
                sec.paragraphs.push(rest.trim().to_string());
            }
            continue;
        }
        if line.starts_with("https://") {
            continue;
        }
        if let Some((label, url, _)) = parse_link(line) {
            sec.links.push((label, url));
            continue;
        }
        if line.is_empty() {
            continue;
        }
        sec.paragraphs.push(line.to_string());
    }
    if let Some(s) = cur.take() {
        sections.push(s);
    }
    doc.intro = intro_lines.join(" ");
    // 期间：从标题 "AIHOT · 2026-11 AI 行业数据月报" 提取
    doc.period = doc
        .title
        .split('·')
        .nth(1)
        .map(|s| s.trim().split_whitespace().next().unwrap_or("").to_string())
        .unwrap_or_default();
    doc.sections = sections;
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: &str = include_str!("../tests/fixtures/research_index.md");
    const DOC: &str = include_str!("../tests/fixtures/research_2026_11.md");

    #[test]
    fn parses_index() {
        let idx = parse_research_index(INDEX);
        assert_eq!(idx.len(), 1);
        assert_eq!(idx[0].key, "2026-11");
        assert_eq!(idx[0].md_url, "https://aihot.news/research/2026-11.md");
        assert!(idx[0].summary.contains("收录"));
        assert!(idx[0].label.contains("2026"));
    }

    #[test]
    fn parses_research_doc() {
        let d = parse_research(DOC);
        assert!(d.title.contains("AI 行业数据月报"));
        assert_eq!(d.period, "2026-11");
        assert!(d.page_url.contains("/research/2026-11"));
        assert!(d.csv_url.ends_with(".csv"));
        assert!(d.intro.contains("按北京时间统计"));
        let titles: Vec<&str> = d.sections.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"行业动态"));
        assert!(titles.contains(&"大模型发布"));
        assert!(titles.contains(&"API 报价"));
        assert!(titles.contains(&"免费额度"));
        let cov = d.sections.iter().find(|s| s.title == "行业动态").unwrap();
        assert!(
            cov.stats
                .iter()
                .any(|s| s.label == "公开动态" && s.value.contains("4954"))
        );
        let rel = d.sections.iter().find(|s| s.title == "大模型发布").unwrap();
        assert!(rel.stats.iter().any(|s| s.label == "型号"));
        assert!(
            rel.items
                .iter()
                .any(|i| i.text == "Claude Fable 5.2" && i.meta.len() >= 3)
        );
    }
}
