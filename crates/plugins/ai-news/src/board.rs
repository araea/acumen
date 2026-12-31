//! AIHOT 模型榜 / 价格榜 / 性价比榜 / 开源榜 / 国产榜 / 厂商索引 / 型号详情 / 厂商详情 Markdown 解析。
//!
//! 站点会持续扩充榜单列（例如从「输入 / 输出」合并列到「斩杀线」「上下文」「开源权重」），
//! 解析器按表头语义识别列用途而不是依赖固定列序，并保留原始表头用于生成简洁列名。

#[derive(Clone, Debug)]
pub struct BoardCol {
    pub label: String,
    pub numeric: bool,
    pub kind: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct BoardRow {
    pub rank: u64,
    pub rank_label: String,
    pub name: String,
    pub provider: String,
    pub link: String,
    pub cells: Vec<String>,
    pub cutoff: bool,
    pub note: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct BoardTable {
    pub cols: Vec<BoardCol>,
    pub rows: Vec<BoardRow>,
    pub updated_at: String,
    pub note: String,
    pub has_cutoff: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BoardKind {
    Models,
    Prices,
    Value,
    Providers,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum ColKind {
    Rank,
    Model,
    Provider,
    Score,
    Price,
    Input,
    Output,
    Cache,
    Blended,
    Context,
    Release,
    OpenWeights,
    Cutoff,
    Other,
}

fn col_kind(header: &str) -> ColKind {
    let h = header.trim();
    if h.contains("名次") || h.contains("排名") {
        ColKind::Rank
    } else if h.contains("模型") {
        ColKind::Model
    } else if h.contains("厂商") || h.contains("开发方") || h.contains("开发商") {
        ColKind::Provider
    } else if h.contains("评分") {
        ColKind::Score
    } else if h.contains("斩杀线") {
        ColKind::Cutoff
    } else if h.contains("缓存") {
        ColKind::Cache
    } else if h.contains("折算") || h.contains("用量") {
        ColKind::Blended
    } else if h.contains("上下文") {
        ColKind::Context
    } else if h.contains("开源") {
        ColKind::OpenWeights
    } else if h.contains("输入") && h.contains("输出") {
        // 合并列：官方 API 价格（输入 / 输出）或 输入 / 输出（每百万 Token）
        ColKind::Price
    } else if h.contains("输入") {
        ColKind::Input
    } else if h.contains("输出") {
        ColKind::Output
    } else if h.contains("价格") {
        ColKind::Price
    } else if h.contains("上线") || h.contains("发布") || h.contains("日期") {
        ColKind::Release
    } else {
        ColKind::Other
    }
}

fn split_row(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .split('|')
        .map(|s| s.trim().to_string())
        .collect()
}

fn is_separator_row(line: &str) -> bool {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    !inner.trim().is_empty()
        && inner.split('|').all(|cell| {
            cell.trim()
                .chars()
                .all(|c| c == '-' || c == ':' || c.is_whitespace())
        })
}

fn clean_md_cell(cell: &str) -> String {
    cell.replace("**", "")
        .replace('\u{60}', "")
        .trim()
        .to_string()
}

/// `[文本](url)` → (文本, url)；也接受裸单元格。
fn parse_md_link(cell: &str) -> (String, String) {
    let trimmed = cell.trim();
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((label, tail)) = rest.split_once("](")
    {
        let name = clean_md_cell(label);
        let url = tail.split(')').next().unwrap_or("").trim().to_string();
        if !name.is_empty() {
            return (name, url);
        }
    }
    (clean_md_cell(trimmed), String::new())
}

/// 单元格里 markdown 链接外的尾注（如「（历史记录，2026-12-15 起停用）」）。
fn cell_tail_note(cell: &str) -> String {
    let trimmed = cell.trim();
    if let Some((_, after)) = trimmed.split_once(')') {
        let tail = after.trim();
        if !tail.is_empty() {
            return tail
                .trim_matches(|c| c == '（' || c == '）')
                .trim()
                .to_string();
        }
    }
    String::new()
}

fn strip_md_links(cell: &str) -> String {
    let mut out = String::new();
    let mut rest = cell.trim();
    while let Some(pos) = rest.find('[') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if let Some(close) = tail.find("](") {
            if let Some(end) = tail[close + 2..].find(')') {
                out.push_str(&clean_md_cell(&tail[1..close]));
                rest = &tail[close + 2 + end + 1..];
                continue;
            }
        }
        out.push_str(tail);
        rest = "";
        break;
    }
    out.push_str(rest);
    out.replace("**", "").trim().to_string()
}

fn clean_cell(raw: &str) -> String {
    let s = strip_md_links(&clean_md_cell(raw));
    if s.is_empty() || s == "—" || s == "-" {
        String::new()
    } else {
        s
    }
}

fn strip_parens(raw: &str) -> String {
    let head = raw.split(['（', '(']).next().unwrap_or(raw).trim();
    head.to_string()
}

fn compact_price(raw: &str) -> String {
    let s = strip_parens(&clean_cell(raw));
    if s.is_empty() { "—".into() } else { s }
}

fn compact_pair_price(raw: &str) -> String {
    let head = strip_parens(&clean_cell(raw));
    let joined = head
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        "—".into()
    } else {
        joined
    }
}

fn first_int(text: &str) -> Option<u64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// 从 Markdown 中提取 `- 键：值` 列表（截止到第一个 `## ` 之前）。
pub fn md_bullets(md: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in md.lines() {
        let l = line.trim();
        if l.starts_with("## ") {
            break;
        }
        if let Some(rest) = l.strip_prefix("- ")
            && let Some((k, v)) = rest.split_once(['：', ':'])
        {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            if !key.is_empty() && !val.is_empty() {
                out.push((key, val));
            }
        }
    }
    out
}

/// 首个 `# ` 标题与首段正文。
pub fn md_title_intro(md: &str) -> (String, String) {
    let mut title = String::new();
    let mut intro = String::new();
    let mut lines = md.lines();
    for line in lines.by_ref() {
        let l = line.trim();
        if let Some(t) = l.strip_prefix("# ") {
            title = t.trim().to_string();
            break;
        }
    }
    for line in lines {
        let l = line.trim();
        if l.is_empty() {
            if !intro.is_empty() {
                break;
            }
            continue;
        }
        if l.starts_with('#') || l.starts_with('-') || l.starts_with('|') || l.starts_with('[') {
            if !intro.is_empty() {
                break;
            }
            if l.starts_with('#') || l.starts_with('|') {
                continue;
            }
            if l.starts_with("- ") {
                break;
            }
        }
        if l.starts_with("http") && intro.is_empty() {
            continue;
        }
        if !intro.is_empty() {
            intro.push(' ');
        }
        intro.push_str(l);
        if intro.chars().count() > 400 {
            break;
        }
    }
    // 连接行内 markdown 链接/加粗
    (title, strip_md_links(&intro))
}

fn parse_updated_at(md: &str) -> String {
    for line in md.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("- 更新：") {
            return rest.trim().to_string();
        }
    }
    String::new()
}

fn parse_note_line(md: &str, prefix: &str) -> String {
    for line in md.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
    }
    String::new()
}

/// 解析 `## ` 分节中的表格：返回 (heading, header, rows)。
pub fn md_tables(md: &str) -> Vec<(String, Vec<String>, Vec<Vec<String>>)> {
    let mut out: Vec<(String, Vec<String>, Vec<Vec<String>>)> = Vec::new();
    let mut heading = String::new();
    let mut cur: Option<(Vec<String>, Vec<Vec<String>>)> = None;
    let mut h3 = String::new();
    for raw in md.lines() {
        let line = raw.trim();
        if let Some(h) = line.strip_prefix("### ") {
            if let Some((hdr, rows)) = cur.take() {
                out.push((select_heading(&heading, &h3), hdr, rows));
            }
            h3 = h.trim().to_string();
            continue;
        }
        if let Some(h) = line.strip_prefix("## ") {
            if let Some((hdr, rows)) = cur.take() {
                out.push((select_heading(&heading, &h3), hdr, rows));
            }
            heading = h.trim().to_string();
            h3.clear();
            continue;
        }
        if line.starts_with('|') {
            if is_separator_row(line) {
                continue;
            }
            let cells = split_row(line);
            match &mut cur {
                Some((hdr, rows)) => {
                    if cells.len() == hdr.len() {
                        rows.push(cells);
                    }
                }
                None => {
                    cur = Some((cells, Vec::new()));
                }
            }
        } else if let Some((hdr, rows)) = cur.take() {
            out.push((select_heading(&heading, &h3), hdr, rows));
        }
    }
    if let Some((hdr, rows)) = cur {
        out.push((select_heading(&heading, &h3), hdr, rows));
    }
    out
}

fn select_heading(h2: &str, h3: &str) -> String {
    if !h3.is_empty() {
        h3.to_string()
    } else {
        h2.to_string()
    }
}

fn is_rank_heading(h: &str) -> bool {
    h.starts_with("排名")
        || h.starts_with("价格")
        || h.starts_with("性价比")
        || h.starts_with("全部型号")
}

fn board_col_label(kind: ColKind, header: &str) -> String {
    match kind {
        ColKind::Score => "评分".into(),
        ColKind::Price => "输入 / 输出".into(),
        ColKind::Input => {
            if header.contains("区间") {
                "输入价".into()
            } else {
                "输入".into()
            }
        }
        ColKind::Output => "输出".into(),
        ColKind::Blended => {
            if header.contains("编程") {
                "编程折算".into()
            } else if header.contains("科研") {
                "科研折算".into()
            } else if header.contains("专业") {
                "办公折算".into()
            } else if header.contains("知识") {
                "问答折算".into()
            } else {
                "折算价".into()
            }
        }
        ColKind::Release => "上线".into(),
        ColKind::Context => "上下文".into(),
        ColKind::Cache => "缓存".into(),
        ColKind::OpenWeights => "权重".into(),
        ColKind::Cutoff => "斩杀线".into(),
        _ => "数值".into(),
    }
}

fn board_col_style(kind: ColKind) -> (&'static str, bool) {
    match kind {
        ColKind::Score => ("score", true),
        ColKind::Price => ("pair", false),
        ColKind::Input | ColKind::Output | ColKind::Blended => ("price", true),
        ColKind::Release => ("date", false),
        ColKind::Context => ("text", false),
        ColKind::Cache => ("price", true),
        ColKind::OpenWeights => ("text", false),
        _ => ("text", false),
    }
}

/// 模型榜 / 价格榜 / 性价比榜 表格解析。
pub fn parse_board_md(md: &str, kind: BoardKind, limit: usize) -> Option<BoardTable> {
    let updated_at = parse_updated_at(md);
    if kind == BoardKind::Providers {
        return parse_providers(md, limit, updated_at);
    }
    let tables = md_tables(md);
    // 优先取「排名 / 价格 / 性价比 / 全部型号」分节里的表格，其次任意带模型列的表格
    let pick = tables
        .iter()
        .find(|(h, hdr, rows)| {
            !rows.is_empty()
                && is_rank_heading(h)
                && hdr.iter().any(|c| col_kind(c) == ColKind::Model)
        })
        .or_else(|| {
            tables.iter().find(|(_, hdr, rows)| {
                !rows.is_empty() && hdr.iter().any(|c| col_kind(c) == ColKind::Model)
            })
        })?;
    let (_, header, raw_rows) = pick;
    let kinds: Vec<ColKind> = header.iter().map(|c| col_kind(c)).collect();
    if raw_rows.is_empty() {
        return None;
    }
    let model_idx = kinds.iter().position(|k| *k == ColKind::Model)?;
    let rank_idx = kinds.iter().position(|k| *k == ColKind::Rank);
    let prov_idx = kinds.iter().position(|k| *k == ColKind::Provider);
    let has_cutoff = kinds.contains(&ColKind::Cutoff);

    let mut wanted: Vec<ColKind> = match kind {
        BoardKind::Prices => vec![ColKind::Input, ColKind::Output, ColKind::Blended],
        BoardKind::Value => vec![ColKind::Blended, ColKind::Input, ColKind::Output],
        _ => {
            let has_price = kinds.contains(&ColKind::Price);
            let has_score = kinds.contains(&ColKind::Score);
            if has_price && has_score {
                vec![ColKind::Score, ColKind::Price]
            } else if has_price {
                vec![ColKind::Price, ColKind::Context, ColKind::Release]
            } else {
                vec![ColKind::Score, ColKind::Context, ColKind::Release]
            }
        }
    };
    let max_extra = if matches!(kind, BoardKind::Prices | BoardKind::Value) {
        3
    } else {
        2
    };
    let mut chosen: Vec<(usize, ColKind)> = Vec::new();
    for w in wanted.drain(..) {
        if chosen.len() >= max_extra {
            break;
        }
        if let Some(idx) = kinds.iter().position(|k| *k == w)
            && !chosen.iter().any(|(_, k)| *k == w)
        {
            chosen.push((idx, w));
        }
    }
    if chosen.is_empty() {
        for (i, k) in kinds.iter().enumerate() {
            if !matches!(
                k,
                ColKind::Rank
                    | ColKind::Model
                    | ColKind::Provider
                    | ColKind::Other
                    | ColKind::Cutoff
            ) {
                chosen.push((i, *k));
                if chosen.len() >= max_extra {
                    break;
                }
            }
        }
    }
    let cols: Vec<BoardCol> = chosen
        .iter()
        .map(|(idx, k)| {
            let (style, numeric) = board_col_style(*k);
            BoardCol {
                label: board_col_label(*k, &header[*idx]),
                numeric,
                kind: style.into(),
            }
        })
        .collect();

    let mut rows: Vec<BoardRow> = Vec::new();
    for cells in raw_rows.iter().take(limit.max(1)) {
        if cells.len() != kinds.len() {
            continue;
        }
        let (name, link) = parse_md_link(&cells[model_idx]);
        if name.is_empty() {
            continue;
        }
        let (rank_num, rank_label) = match rank_idx {
            Some(i) => {
                let raw = clean_cell(&cells[i]);
                match first_int(&raw) {
                    Some(n) => (n, raw),
                    None => (
                        (rows.len() + 1) as u64,
                        if raw.is_empty() { "—".into() } else { raw },
                    ),
                }
            }
            None => ((rows.len() + 1) as u64, (rows.len() + 1).to_string()),
        };
        let provider = prov_idx.map(|i| clean_cell(&cells[i])).unwrap_or_default();
        let cutoff = if let Some(ci) = kinds.iter().position(|k| *k == ColKind::Cutoff) {
            !clean_cell(&cells[ci]).is_empty()
        } else {
            false
        };
        let note = cell_tail_note(&cells[model_idx]);
        let out_cells: Vec<String> = chosen
            .iter()
            .map(|(idx, k)| match k {
                ColKind::Price => compact_pair_price(&cells[*idx]),
                ColKind::Input | ColKind::Output | ColKind::Blended | ColKind::Score => {
                    compact_price(&cells[*idx])
                }
                ColKind::Release => {
                    let v = clean_cell(&cells[*idx]);
                    if v.len() >= 10 {
                        v[5..10].to_string()
                    } else {
                        v
                    }
                }
                _ => clean_cell(&cells[*idx]),
            })
            .collect();
        rows.push(BoardRow {
            rank: rank_num,
            rank_label,
            name,
            provider,
            link,
            cells: out_cells,
            cutoff,
            note,
        });
    }
    if rows.is_empty() {
        return None;
    }
    let note = parse_note_line(md, "- 汇率：");
    Some(BoardTable {
        cols,
        rows,
        updated_at,
        note,
        has_cutoff,
    })
}

/// 厂商索引：厂商 / 代表模型 / 最佳综合名次 / AIHOT 评分 / 上榜型号 / 开源型号 / 有官方价 / 输入价区间
fn parse_providers(md: &str, limit: usize, updated_at: String) -> Option<BoardTable> {
    let tables = md_tables(md);
    let (_, header, raw_rows) = tables.iter().find(|(_, hdr, rows)| {
        !rows.is_empty()
            && hdr.iter().any(|c| c.contains("厂商"))
            && hdr.iter().any(|c| c.contains("评分"))
    })?;
    let idx_of = |pred: &dyn Fn(&str) -> bool| header.iter().position(|c| pred(c));
    let i_provider = idx_of(&|c| c.contains("厂商"))?;
    let i_rep = idx_of(&|c| c.contains("代表模型"));
    let i_rank = idx_of(&|c| c.contains("名次"));
    let i_score = idx_of(&|c| c.contains("评分"));
    let i_count = idx_of(&|c| c.contains("上榜型号"));
    let i_price = idx_of(&|c| c.contains("输入价") || c.contains("价格区间"));
    let cols = vec![
        BoardCol {
            label: "评分".into(),
            numeric: true,
            kind: "score".into(),
        },
        BoardCol {
            label: "输入价区间".into(),
            numeric: false,
            kind: "pair".into(),
        },
    ];
    let mut rows = Vec::new();
    for cells in raw_rows.iter().take(limit.max(1)) {
        if cells.len() != header.len() {
            continue;
        }
        let (name, link) = parse_md_link(&cells[i_provider]);
        if name.is_empty() {
            continue;
        }
        let rep = i_rep
            .map(|i| parse_md_link(&cells[i]).0)
            .unwrap_or_default();
        let rank_raw = i_rank.map(|i| clean_cell(&cells[i])).unwrap_or_default();
        let rank_num = first_int(&rank_raw).unwrap_or(0);
        let rank_label = if rank_raw.is_empty() {
            "—".into()
        } else {
            rank_raw
        };
        let score = i_score
            .map(|i| compact_price(&cells[i]))
            .unwrap_or_default();
        let count = i_count.map(|i| clean_cell(&cells[i])).unwrap_or_default();
        let price = i_price.map(|i| clean_cell(&cells[i])).unwrap_or_default();
        let mut sub = String::new();
        if !rep.is_empty() {
            sub.push_str(&format!("代表：{rep}"));
        }
        if !count.is_empty() && count != "0" {
            if !sub.is_empty() {
                sub.push_str(" · ");
            }
            sub.push_str(&format!("{count} 个型号"));
        }
        rows.push(BoardRow {
            rank: rank_num,
            rank_label,
            name,
            provider: sub,
            link,
            cells: vec![
                if score.is_empty() {
                    "—".into()
                } else {
                    score
                },
                if price.is_empty() {
                    "—".into()
                } else {
                    price
                },
            ],
            cutoff: false,
            note: String::new(),
        });
    }
    if rows.is_empty() {
        return None;
    }
    Some(BoardTable {
        cols,
        rows,
        updated_at,
        note: String::new(),
        has_cutoff: false,
    })
}

// ===================== 单个模型详情 =====================

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct ModelDetail {
    pub title: String,
    pub intro: String,
    pub meta: Vec<(String, String)>,
    pub prices: Vec<(String, String)>,
    pub ranks: Vec<(String, String, String, String)>,
    pub domains: Vec<(String, String)>, // 领域 -> 领域分
    pub benchmarks: Vec<BenchmarkRow>,
    pub link: String,
}

#[derive(Clone, Debug, Default)]
pub struct BenchmarkRow {
    pub domain: String,
    pub name: String,
    pub org: String,
    pub score: String,
    pub converted: String,
    pub rank: String,
}

pub fn clean_bullet_value(raw: &str) -> String {
    // "- 网页版：https://..." 这类纯链接值去掉 Markdown 链接尾注
    let v = raw.trim();
    if let Some(rest) = v.strip_prefix("http") {
        return v.split_whitespace().next().unwrap_or(rest).to_string();
    }
    strip_md_links(v)
}

pub fn parse_model_detail(md: &str) -> Option<ModelDetail> {
    let (title, intro) = md_title_intro(md);
    if title.is_empty() {
        return None;
    }
    let meta: Vec<(String, String)> = md_bullets(md)
        .into_iter()
        .filter(|(k, _)| {
            matches!(
                k.as_str(),
                "网页版"
                    | "更新"
                    | "厂商"
                    | "发布日期"
                    | "上下文"
                    | "开源权重"
                    | "汇率"
                    | "厂商动态主题页"
            )
        })
        .map(|(k, v)| (k, clean_bullet_value(&v)))
        .collect();
    let link = meta
        .iter()
        .find(|(k, _)| k == "网页版")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();

    let mut prices: Vec<(String, String)> = Vec::new();
    let mut ranks: Vec<(String, String, String, String)> = Vec::new();
    let mut domains: Vec<(String, String)> = Vec::new();
    let mut benchmarks: Vec<BenchmarkRow> = Vec::new();

    // 价格区段：`- 输入：¥26.65（$4）`
    let mut section = String::new();
    for line in md.lines() {
        let l = line.trim();
        if let Some(h) = l.strip_prefix("## ") {
            section = h.trim().to_string();
            continue;
        }
        if section.contains("官方 API 价格")
            && let Some(rest) = l.strip_prefix("- ")
            && let Some((k, v)) = rest.split_once(['：', ':'])
        {
            let key = k.trim().to_string();
            if matches!(key.as_str(), "输入" | "输出" | "缓存命中" | "一般用量折算") {
                prices.push((key, v.trim().to_string()));
            }
        }
        if let Some(h) = l.strip_prefix("### ") {
            if let Some((dom, rest)) = h.split_once("（领域分 ") {
                let score = rest.trim_end_matches('）').trim().to_string();
                domains.push((dom.trim().to_string(), score));
            }
        }
    }

    for (heading, hdr, rows) in md_tables(md) {
        if heading.contains("名次") {
            let i_list = hdr.iter().position(|c| c.contains("榜单"));
            let i_rank = hdr.iter().position(|c| c.contains("名次"));
            let i_score = hdr.iter().position(|c| c.contains("评分"));
            let i_cnt = hdr.iter().position(|c| c.contains("评测数"));
            if let (Some(a), Some(b), Some(c), Some(d)) = (i_list, i_rank, i_score, i_cnt) {
                for r in rows {
                    if r.len() > a.max(b).max(c).max(d) {
                        ranks.push((
                            clean_cell(&r[a]),
                            clean_cell(&r[b]),
                            clean_cell(&r[c]),
                            clean_cell(&r[d]),
                        ));
                    }
                }
            }
        } else if hdr.iter().any(|c| c.contains("评测")) {
            let domain = heading
                .split('（')
                .next()
                .unwrap_or(&heading)
                .trim()
                .to_string();
            let i_name = hdr.iter().position(|c| c.trim() == "评测").unwrap_or(0);
            let i_org = hdr.iter().position(|c| c.contains("机构")).unwrap_or(1);
            let i_score = hdr
                .iter()
                .position(|c| c.contains("公布的成绩"))
                .unwrap_or(3);
            let i_conv = hdr.iter().position(|c| c.contains("折算分")).unwrap_or(4);
            let i_rank = hdr.iter().position(|c| c.contains("名次")).unwrap_or(5);
            for r in rows {
                if r.len() <= i_name.max(i_org).max(i_score).max(i_conv).max(i_rank) {
                    continue;
                }
                benchmarks.push(BenchmarkRow {
                    domain: domain.clone(),
                    name: strip_md_links(&r[i_name]),
                    org: clean_cell(&r[i_org]),
                    score: clean_cell(&r[i_score]),
                    converted: clean_cell(&r[i_conv]),
                    rank: clean_cell(&r[i_rank]),
                });
            }
        }
    }

    Some(ModelDetail {
        title,
        intro,
        meta,
        prices,
        ranks,
        domains,
        benchmarks,
        link,
    })
}

// ===================== 厂商详情 =====================

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct ProviderDetail {
    pub title: String,
    pub intro: String,
    pub meta: Vec<(String, String)>,
    pub table: Option<BoardTable>,
}

pub fn parse_provider_detail(md: &str, limit: usize) -> Option<ProviderDetail> {
    let (title, intro) = md_title_intro(md);
    if title.is_empty() {
        return None;
    }
    let meta: Vec<(String, String)> = md_bullets(md)
        .into_iter()
        .filter(|(k, _)| {
            matches!(
                k.as_str(),
                "网页版" | "更新" | "汇率" | "厂商动态主题页" | "历史最高排名"
            )
        })
        .map(|(k, v)| (k, clean_bullet_value(&v)))
        .collect();
    let table = parse_board_md(md, BoardKind::Models, limit);
    Some(ProviderDetail {
        title,
        intro,
        meta,
        table,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LB_MAIN: &str = include_str!("../tests/fixtures/leaderboard.md");
    const LB_PRICES: &str = include_str!("../tests/fixtures/leaderboard_prices.md");
    const LB_VALUE: &str = include_str!("../tests/fixtures/leaderboard_value.md");
    const LB_OPEN: &str = include_str!("../tests/fixtures/leaderboard_open_weights.md");
    const LB_DOMESTIC: &str = include_str!("../tests/fixtures/leaderboard_domestic.md");
    const LB_PROVIDERS: &str = include_str!("../tests/fixtures/leaderboard_providers.md");
    const LB_PROVIDER: &str = include_str!("../tests/fixtures/leaderboard_provider_anthropic.md");
    const LB_MODEL: &str = include_str!("../tests/fixtures/leaderboard_model_claude_opus_5_6.md");
    const LB_CAT_CODING_PRICES: &str =
        include_str!("../tests/fixtures/leaderboard_category_coding_prices.md");
    const LB_CAT_CODING_VALUE: &str =
        include_str!("../tests/fixtures/leaderboard_category_coding_value.md");
    const LB_CAT_CODING_OPEN: &str =
        include_str!("../tests/fixtures/leaderboard_category_coding_open_weights.md");

    #[test]
    fn main_board_parses_score_and_price_pair() {
        let t = parse_board_md(LB_MAIN, BoardKind::Models, 5).unwrap();
        assert_eq!(t.cols.len(), 2);
        assert_eq!(t.cols[0].label, "评分");
        assert_eq!(t.cols[1].label, "输入 / 输出");
        assert_eq!(t.rows.len(), 5);
        assert_eq!(t.rows[0].name, "Claude Opus 5.6");
        assert_eq!(t.rows[0].provider, "Anthropic");
        assert_eq!(t.rows[0].rank_label, "1");
        assert!(t.rows[0].link.contains("/leaderboard/claude-opus-5-6"));
        assert_eq!(t.rows[0].cells[0], "79.1");
        assert!(t.rows[0].cells[1].contains("¥26.65"));
        assert!(t.updated_at.contains("2026-12-31"));
    }

    #[test]
    fn price_board_parses_input_output_blended() {
        let t = parse_board_md(LB_PRICES, BoardKind::Prices, 5).unwrap();
        let labels: Vec<&str> = t.cols.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["输入", "输出", "折算价"]);
        assert_eq!(t.rows[0].cells[0], "¥26.65");
        assert_eq!(t.rows[0].cells[1], "¥133.24");
        assert_eq!(t.rows[0].cells[2], "¥19.59");
        let c = parse_board_md(LB_CAT_CODING_PRICES, BoardKind::Prices, 3).unwrap();
        assert_eq!(c.cols[2].label, "编程折算");
    }

    #[test]
    fn value_board_marks_cutoff_rows() {
        let t = parse_board_md(LB_VALUE, BoardKind::Value, 5).unwrap();
        let labels: Vec<&str> = t.cols.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["折算价", "输入", "输出"]);
        assert!(t.has_cutoff);
        assert!(t.rows[0].cutoff);
        assert!(!t.rows[1].cutoff);
        let c = parse_board_md(LB_CAT_CODING_VALUE, BoardKind::Value, 5).unwrap();
        assert_eq!(c.cols[0].label, "编程折算");
        assert!(c.has_cutoff);
    }

    #[test]
    fn open_weights_and_domestic_boards_parse() {
        for (md, expect_first) in [
            (LB_OPEN, "DeepSeek V4.1 Flash 1214"),
            (LB_DOMESTIC, "DeepSeek V4.1 Flash 1214"),
        ] {
            let t = parse_board_md(md, BoardKind::Models, 5).unwrap();
            assert_eq!(t.rows[0].name, expect_first);
            assert_eq!(t.cols[0].label, "评分");
            assert_eq!(t.cols[1].label, "输入 / 输出");
        }
        let c = parse_board_md(LB_CAT_CODING_OPEN, BoardKind::Models, 3).unwrap();
        assert_eq!(c.cols[0].label, "评分");
    }

    #[test]
    fn providers_index_parses() {
        let t = parse_board_md(LB_PROVIDERS, BoardKind::Providers, 6).unwrap();
        assert_eq!(t.cols.len(), 2);
        assert_eq!(t.cols[1].label, "输入价区间");
        assert_eq!(t.rows[0].name, "Anthropic");
        assert!(t.rows[0].link.ends_with("/leaderboard/providers/anthropic"));
        assert_eq!(t.rows[0].rank_label, "1");
        assert_eq!(t.rows[0].cells[0], "79.1");
        assert_eq!(t.rows[0].cells[1], "¥0.67–¥66.62");
        assert!(t.rows[0].provider.contains("Claude Opus 5.6"));
        assert!(t.rows[0].provider.contains("12 个型号"));
    }

    #[test]
    fn provider_detail_parses_models_table() {
        let p = parse_provider_detail(LB_PROVIDER, 6).unwrap();
        assert!(p.title.starts_with("Anthropic"));
        assert!(p.intro.contains("21 个型号"));
        let t = p.table.unwrap();
        assert_eq!(t.rows[0].name, "Claude Opus 5.6");
        assert_eq!(t.cols[0].label, "评分");
        assert!(t.rows.iter().all(|r| !r.rank_label.is_empty()));
        // 非数字名次保留为标签
        let md = "## 全部型号\n\n| 综合名次 | 模型 | AIHOT 评分 | 上线日期 | 上下文 | 输入 / 输出（每百万 Token） | 缓存命中 | 开源 |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n| 暂不排名 | [Old Model](https://aihot.news/leaderboard/old) | 60.1 | 2026-04-16 | 100万 | ¥1 / ¥2 | ¥0.1 | 否 |\n| 历史 | [Ancient](https://aihot.news/leaderboard/ancient) | — | 2025-01-01 | — | — | — | 否 |\n";
        let tt = parse_board_md(md, BoardKind::Models, 5).unwrap();
        assert_eq!(tt.rows[0].rank_label, "暂不排名");
        assert_eq!(tt.rows[1].rank_label, "历史");
    }

    #[test]
    fn model_detail_parses_prices_ranks_benchmarks() {
        let m = parse_model_detail(LB_MODEL).unwrap();
        assert!(m.title.contains("Claude Opus 5.6"));
        assert!(m.intro.contains("综合排第 1 名"));
        assert!(
            m.prices
                .iter()
                .any(|(k, v)| k == "输入" && v.contains("26.65"))
        );
        assert_eq!(m.ranks.len(), 5);
        assert_eq!(m.ranks[0].0, "综合");
        assert_eq!(m.ranks[1].0, "编程");
        assert!(m.domains.len() >= 4);
        assert!(m.domains.iter().any(|(d, _)| d == "编程"));
        assert!(!m.benchmarks.is_empty());
        assert_eq!(m.benchmarks[0].domain, "编程");
        assert!(!m.benchmarks[0].name.is_empty());
        assert!(!m.link.is_empty());
    }

    #[test]
    fn cell_helpers_strip_links() {
        assert_eq!(strip_md_links("[权重](https://h.com)"), "权重");
        assert_eq!(parse_md_link("[Claude](https://a/b)").0, "Claude");
        assert_eq!(
            cell_tail_note("[X](https://a)（历史记录，2026-12-15 起停用）"),
            "历史记录，2026-12-15 起停用"
        );
    }
}
