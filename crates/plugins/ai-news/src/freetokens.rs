//! `/free-tokens.md`（Token 羊毛 / 免费额度）结构化解析。

#[derive(Clone, Debug, Default)]
pub struct Deal {
    pub cadence: String,
    pub title: String,
    pub provider: String,
    pub amount: String,
    pub amount_note: String,
    pub api: String,
    pub how: String,
    pub models: String,
    pub threshold: String,
    pub validity: String,
    pub deadline: String,
    pub verified: String,
    pub claim_url: String,
    pub detail_url: String,
}

impl Deal {
    pub fn api_supported(&self) -> bool {
        self.api.trim() == "支持"
    }
}

#[derive(Clone, Debug, Default)]
pub struct FreeTokensDoc {
    pub title: String,
    pub updated_at: String,
    pub note: String,
    pub page_url: String,
    pub deals: Vec<Deal>,
    /// 各活动分区的声明数量：(cadence, 分区名, 原始标题)
    pub sections: Vec<(String, String, String)>,
}

fn cadence_of(section_heading: &str) -> Option<&'static str> {
    let h = section_heading.trim();
    if h.starts_with("每天") {
        Some("daily")
    } else if h.starts_with("每周") {
        Some("weekly")
    } else if h.starts_with("每月") {
        Some("monthly")
    } else if h.starts_with("其他") {
        Some("other")
    } else {
        None
    }
}

pub fn cadence_label(cadence: &str) -> &'static str {
    match cadence {
        "daily" => "每天",
        "weekly" => "每周",
        "monthly" => "每月",
        _ => "其他福利",
    }
}

fn split_bullet(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("- ")?;
    let (k, v) = rest.split_once(['：', ':'])?;
    Some((k.trim().to_string(), v.trim().to_string()))
}

fn split_amount(raw: &str) -> (String, String) {
    if let Some(pos) = raw.find(['（', '(']) {
        let amount = raw[..pos].trim().to_string();
        let mut note = raw[pos..].trim().to_string();
        note = note
            .trim_start_matches(['（', '('])
            .trim_end_matches(['）', ')'])
            .trim()
            .to_string();
        (amount, note)
    } else {
        (raw.trim().to_string(), String::new())
    }
}

pub fn parse_free_tokens(md: &str) -> FreeTokensDoc {
    let mut doc = FreeTokensDoc::default();
    let mut section = String::new();
    let mut cadence: Option<&'static str> = None;
    let mut cur: Option<Deal> = None;
    let mut in_deals = false;

    let flush = |cur: &mut Option<Deal>, doc: &mut FreeTokensDoc| {
        if let Some(d) = cur.take()
            && !d.title.is_empty()
        {
            doc.deals.push(d);
        }
    };

    for raw in md.lines() {
        let line = raw.trim();
        if let Some(t) = line.strip_prefix("# ") {
            doc.title = t.trim().to_string();
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            flush(&mut cur, &mut doc);
            let h = h.trim().to_string();
            section = h.clone();
            cadence = cadence_of(&h);
            in_deals = cadence.is_some();
            if in_deals && let Some(c) = cadence {
                doc.sections.push((c.to_string(), h.clone(), h));
            }
            continue;
        }
        if !in_deals {
            if let Some((k, v)) = split_bullet(line) {
                match k.as_str() {
                    "更新" => doc.updated_at = v,
                    "网页版" => doc.page_url = v,
                    "折价" => doc.note = v,
                    _ => {}
                }
            }
            continue;
        }
        if let Some(t) = line.strip_prefix("### ") {
            flush(&mut cur, &mut doc);
            let Some(c) = cadence else { continue };
            let _ = &section;
            cur = Some(Deal {
                cadence: c.to_string(),
                title: t.trim().to_string(),
                ..Default::default()
            });
            continue;
        }
        let Some(deal) = cur.as_mut() else { continue };
        let Some((k, v)) = split_bullet(line) else {
            continue;
        };
        match k.as_str() {
            "提供方" => deal.provider = v,
            "能领多少" => {
                let (a, n) = split_amount(&v);
                deal.amount = a;
                deal.amount_note = n;
            }
            "API 调用" => deal.api = v,
            "怎么领" => deal.how = v,
            "能用在" => deal.models = v,
            "门槛" => deal.threshold = v,
            "有效期" => deal.validity = v,
            "截止" => deal.deadline = v,
            "核实" => deal.verified = v,
            "去领" => deal.claim_url = v,
            "活动详情" => deal.detail_url = v,
            _ => {}
        }
    }
    flush(&mut cur, &mut doc);
    doc
}

/// 关键词匹配（标题 / 提供方 / 模型 / 门槛 / 怎么领）。
pub fn deal_matches(deal: &Deal, keyword: &str) -> bool {
    let k = keyword.trim().to_lowercase();
    if k.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {} {} {} {}",
        deal.title, deal.provider, deal.models, deal.threshold, deal.how, deal.amount
    )
    .to_lowercase();
    k.split_whitespace().all(|w| hay.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MD: &str = include_str!("../tests/fixtures/free_tokens.md");

    #[test]
    fn parses_sections_and_deals() {
        let doc = parse_free_tokens(MD);
        assert!(doc.title.contains("Token 羊毛"));
        assert!(doc.updated_at.contains("北京时间"));
        assert!(!doc.note.is_empty());
        let daily = doc.deals.iter().filter(|d| d.cadence == "daily").count();
        let weekly = doc.deals.iter().filter(|d| d.cadence == "weekly").count();
        let monthly = doc.deals.iter().filter(|d| d.cadence == "monthly").count();
        let other = doc.deals.iter().filter(|d| d.cadence == "other").count();
        assert_eq!(daily, 9);
        assert_eq!(weekly, 1);
        assert_eq!(monthly, 7);
        assert!(other >= 6);
        let first = &doc.deals[0];
        assert!(first.title.contains("华为云码道"));
        assert_eq!(first.provider, "华为云码道");
        assert_eq!(first.amount, "50 积分");
        assert!(first.amount_note.contains("每天"));
        assert_eq!(first.api, "不支持");
        assert!(first.claim_url.starts_with("https://"));
        assert!(first.detail_url.contains("/free-tokens#deal-"));
        assert!(doc.deals.iter().any(|d| d.api_supported()));
        let monthly_with_value = doc
            .deals
            .iter()
            .find(|d| d.cadence == "monthly" && d.amount.contains('¥'))
            .unwrap();
        assert!(monthly_with_value.amount_note.contains("每月"));
    }

    #[test]
    fn keyword_filter_matches_provider_and_api() {
        let doc = parse_free_tokens(MD);
        let hits: Vec<&Deal> = doc
            .deals
            .iter()
            .filter(|d| deal_matches(d, "魔搭"))
            .collect();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].title.contains("魔搭"));
        let api_hits = doc.deals.iter().filter(|d| deal_matches(d, "实名")).count();
        assert!(api_hits >= 1);
    }
}
