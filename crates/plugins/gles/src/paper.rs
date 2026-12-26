//! 纸单目录、命名、待出库投影、下载补发与清理。
use crate::config::{Config, Meta, Subscription, kind_matches};
use crate::site::{Event, Pdf};
use crate::state::*;
use crate::util::*;
use acumen_sdk::PluginContext;
use anyhow::{Result, anyhow, ensure};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};

pub fn download_root() -> PathBuf {
    std::env::var_os("ACUMEN_DOWNLOAD_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("EXTERNAL_STORAGE").map(|value| PathBuf::from(value).join("Download"))
        })
        .unwrap_or_else(|| PathBuf::from("/storage/emulated/0/Download"))
}

pub fn paper_root() -> PathBuf {
    download_root().join("知微纸单")
}

pub fn pack_dir() -> PathBuf {
    paper_root().join("打印包")
}

pub fn beijing_day(created: i64) -> (String, String) {
    let at = chrono::DateTime::from_timestamp(created, 0)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch"))
        .with_timezone(&beijing());
    (
        at.format("%Y-%m").to_string(),
        at.format("%Y%m%d").to_string(),
    )
}

pub fn file_component(value: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in value.trim().chars() {
        let safe = ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.');
        if safe {
            if dash && !out.ends_with('-') {
                out.push('-');
            }
            out.push(ch);
            dash = false;
        } else if !out.is_empty() {
            dash = true;
        }
    }
    let out = out.trim_matches(['-', '.', '_']).to_string();
    if out.is_empty() {
        "未知单".into()
    } else {
        fit_stem(&out)
    }
}

pub fn fit_stem(stem: &str) -> String {
    const MAX: usize = 180;
    if stem.len() <= MAX {
        return stem.to_string();
    }
    let head_budget = MAX * 2 / 3;
    let tail_budget = MAX - head_budget - 1;
    let head_end = floor_char_boundary(stem, head_budget);
    let mut tail_start = stem.len() - tail_budget;
    while tail_start < stem.len() && !stem.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let head = stem[..head_end].trim_matches(['-', '.', '_']);
    let tail = stem[tail_start..].trim_matches(['-', '.', '_']);
    format!("{head}-{tail}")
}

pub fn floor_char_boundary(text: &str, limit: usize) -> usize {
    let mut index = limit.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

pub fn paper_rel_path(
    kind: &str,
    pdf: &Pdf,
    meta: &Meta,
    created: i64,
    ordinal: Option<usize>,
) -> String {
    let (month, _) = beijing_day(created);
    let mut stem = paper_stem(kind, pdf, meta);
    if let Some(ordinal) = ordinal {
        stem.push('-');
        stem.push_str(&ordinal.to_string());
    }
    format!("{month}/{}.pdf", fit_stem(&stem))
}

pub fn paper_stem(kind: &str, pdf: &Pdf, meta: &Meta) -> String {
    let site = pdf.name.trim();
    let site = site
        .get(..site.len().saturating_sub(4))
        .filter(|_| {
            site.get(site.len().saturating_sub(4)..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".pdf"))
        })
        .filter(|stem| !stem.trim().is_empty());
    match site {
        Some(stem) => file_component(stem),
        None => file_component(&compose_stem(kind, pdf, meta)),
    }
}

pub fn compose_stem(kind: &str, pdf: &Pdf, meta: &Meta) -> String {
    let supplier = meta
        .suppliers
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| meta.supplier.trim());
    let outbound = [pdf.outbound.trim(), meta.outbound.trim()]
        .into_iter()
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    let board = meta.board.trim();
    let mut bits: Vec<String> = Vec::new();
    if !supplier.is_empty() {
        bits.push(supplier.to_string());
    }
    if kind_matches("delivery", kind) {
        bits.push("看板件配送单".into());
        if !meta.part.trim().is_empty() {
            bits.push(meta.part.trim().to_string());
        }
        if !board.is_empty() {
            bits.push(format!("看板{board}"));
        }
        if !outbound.is_empty() && outbound != board {
            bits.push(outbound.to_string());
        }
    } else {
        if !meta.part.trim().is_empty() {
            bits.push(meta.part.trim().to_string());
        }
        if let Some(seq) = meta.seq {
            bits.push(format!("第{seq}序"));
        }
        if !board.is_empty() {
            bits.push(format!("看板{board}"));
        }
        if !outbound.is_empty() {
            bits.push(format!("出库单{outbound}"));
        }
    }
    if bits.is_empty() {
        bits.push(format!("纸单{}", pdf.id));
    }
    bits.join("-")
}

pub fn paper_summary(kind: &str, sequences: &[String]) -> String {
    let Some(text) = sequences.first() else {
        return String::new();
    };
    let tail = text.split("\n\n").nth(1).unwrap_or("");
    let delivery = kind_matches("delivery", kind);
    let mut lines: Vec<&str> = Vec::new();
    for line in tail.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if delivery {
            if line.starts_with("物料 ")
                || line.starts_with("合计")
                || line.starts_with("批次")
                || line.starts_with("原库位")
                || line.contains("库位 ")
            {
                lines.push(line);
            }
        } else if line.contains("种零件") || line.contains("种物料") {
            lines.push(line);
        }
        if lines.len() >= 3 {
            break;
        }
    }
    let joined = lines.join(" · ");
    if joined.chars().count() <= 120 {
        joined
    } else {
        joined.chars().take(119).collect::<String>() + "…"
    }
}

pub fn paper_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

pub async fn pdf_is_complete(path: &Path) -> bool {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return false;
    };
    if !metadata.is_file() || metadata.len() < 1024 {
        return false;
    }
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return false;
    };
    let mut head = [0u8; 5];
    if file.read_exact(&mut head).await.is_err() || &head != b"%PDF-" {
        return false;
    }
    let tail_len = metadata.len().min(4096) as usize;
    if file
        .seek(std::io::SeekFrom::End(-(tail_len as i64)))
        .await
        .is_err()
    {
        return false;
    }
    let mut tail = vec![0u8; tail_len];
    if file.read_exact(&mut tail).await.is_err() {
        return false;
    }
    tail.windows(5).any(|window| window == b"%%EOF")
}

pub async fn write_paper_file(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.starts_with(b"%PDF-"), "站点返回的不是 PDF");
    ensure!(
        bytes.len() >= 1024 && bytes.windows(5).any(|window| window == b"%%EOF"),
        "站点返回的 PDF 不完整"
    );
    let path = path.to_path_buf();
    let bytes = bytes.to_vec();
    tokio::task::spawn_blocking(move || write_atomic_public(&path, &bytes))
        .await
        .map_err(|error| anyhow!("纸单写盘被中断：{error}"))?
        .map_err(|error| anyhow!("纸单写盘失败（{}）：{error}", paper_root().display()))?;
    Ok(())
}

pub async fn write_paper_file_if_changed(path: &Path, bytes: &[u8]) -> Result<bool> {
    if let Ok(existing) = tokio::fs::read(path).await
        && existing == bytes
    {
        return Ok(false);
    }
    write_paper_file(path, bytes).await?;
    Ok(true)
}

fn paper_mtime_ms(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or_else(now_ms)
}

// ==================== 工作台投影 ====================

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkReport {
    pub orders: Vec<WorkOrder>,
    pub deliveries: Vec<WorkDelivery>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkOrder {
    pub head: WorkHead,
    pub pdf_sources: Vec<WorkSource>,
    #[serde(default)]
    pub part: String,
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub supplier_seqs: BTreeMap<String, i64>,
    #[serde(default)]
    pub rows: Vec<WorkRow>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkHead {
    pub id: String,
    pub board: String,
    pub outbound: String,
    pub created: i64,
    pub status: String,
    pub done: bool,
    pub success: bool,
    pub picked: i64,
    pub shipped: bool,
    pub suppliers: Vec<String>,
    pub pdf_supplier: String,
    pub part: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkSource {
    pub id: String,
    pub outbound: String,
    pub board: String,
    pub supplier: String,
    pub name: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkDelivery {
    pub head: WorkHead,
    pub pdf_sources: Vec<WorkSource>,
    pub part: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkRow {
    pub location: String,
    pub addresses: Vec<String>,
    pub units: Vec<WorkUnit>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct WorkUnit {
    pub unit: String,
    pub qty: f64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct WorkEnvelope {
    report: WorkReport,
}

pub async fn read_workbench(ctx: &PluginContext, c: &Config) -> Result<WorkReport> {
    ensure!(!c.access_token.is_empty(), "尚未配置只读令牌");
    let value = crate::site::read_json(
        ctx,
        c,
        "api/report",
        &[("format", "workbench".into()), ("wb", "2".into())],
    )
    .await?;
    let envelope: WorkEnvelope =
        serde_json::from_value(value).map_err(|error| anyhow!("排序站点响应不可读：{error}"))?;
    Ok(envelope.report)
}

pub fn work_order_pending(head: &WorkHead) -> bool {
    let status = head.status.trim();
    !(head.done || head.success || head.shipped || matches!(status, "2" | "3"))
}

pub fn supplier_name(code: &str) -> String {
    match code.trim() {
        "574452" => "物产".into(),
        "280088" => "乔路铭".into(),
        "576075" => "美辰".into(),
        other => other.to_string(),
    }
}

pub fn work_suppliers(head: &WorkHead, sources: &[WorkSource]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in &head.suppliers {
        let name = name.trim();
        if !name.is_empty() && !out.iter().any(|seen| seen == name) {
            out.push(name.to_string());
        }
    }
    if out.is_empty() {
        for source in sources {
            let name = supplier_name(&source.supplier);
            if !name.is_empty() && !out.iter().any(|seen| seen == &name) {
                out.push(name);
            }
        }
    }
    if out.is_empty() {
        let name = supplier_name(&head.pdf_supplier);
        if !name.is_empty() {
            out.push(name);
        }
    }
    out
}

pub fn source_supplier_name(source: &WorkSource, fallback: &[String]) -> String {
    let name = supplier_name(&source.supplier);
    if !name.is_empty() {
        return name;
    }
    fallback.first().cloned().unwrap_or_default()
}

pub fn work_summary(order: &WorkOrder) -> String {
    if order.rows.is_empty() {
        return String::new();
    }
    let mut addresses = HashSet::new();
    let mut locations: Vec<String> = Vec::new();
    let mut totals: BTreeMap<String, f64> = BTreeMap::new();
    for row in &order.rows {
        for address in &row.addresses {
            let address = address.trim();
            if !address.is_empty() {
                addresses.insert(address.to_string());
            }
        }
        let location = row.location.trim();
        if !location.is_empty() && !locations.iter().any(|seen| seen == location) {
            locations.push(location.to_string());
        }
        for unit in &row.units {
            let name = unit.unit.trim();
            if !name.is_empty() && unit.qty > 0.0 {
                *totals.entry(name.to_string()).or_default() += unit.qty;
            }
        }
    }
    let qty = totals
        .iter()
        .map(|(unit, qty)| {
            if (qty.fract()).abs() < f64::EPSILON {
                format!("{qty:.0} {unit}")
            } else {
                format!("{qty:.1} {unit}")
            }
        })
        .collect::<Vec<_>>()
        .join(" + ");
    let mut bits = vec![format!("{} 种零件", order.rows.len())];
    if !qty.is_empty() {
        bits.push(qty);
    }
    bits.push(format!("{} 个地址", addresses.len()));
    if locations.len() == 1 {
        bits.push(format!("库位 {}", locations[0]));
    }
    bits.join(" · ")
}

pub async fn paper_is_printed(
    root: &Path,
    state: Option<&PrintState>,
    name: &str,
    rel: &str,
    indexed: Option<&crate::paper_index::Entry>,
) -> bool {
    let Some(mark) = state.and_then(|state| state.files.get(name)) else {
        return false;
    };
    if mark.printed_at <= 0 || mark.manual_unprinted {
        return false;
    }
    let path = root.join(rel);
    if let Ok(metadata) = tokio::fs::metadata(&path).await
        && metadata.is_file()
    {
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        if mark.mtime == mtime && mark.size == metadata.len() {
            return true;
        }
        if !mark.sha256.is_empty()
            && let Ok(bytes) = tokio::fs::read(&path).await
        {
            return sha256_base64(&bytes) == mark.sha256;
        }
        return false;
    }
    !matches!(
        indexed,
        Some(entry) if (entry.mtime > 0 && entry.mtime != mark.mtime)
            || (entry.size > 0 && entry.size != mark.size)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMode {
    Unprinted,
    All,
    Unpacked,
    Printed,
}

pub struct PlannedItem {
    pub item: PackItem,
    pub printed: bool,
    pub packed: bool,
}

pub struct PlanContext<'a> {
    pub t: i64,
    pub apply_shift: bool,
    pub print_state: Option<&'a PrintState>,
    pub index: &'a BTreeMap<String, crate::paper_index::Entry>,
    pub root: &'a Path,
    pub packed: &'a BTreeMap<String, PackedMark>,
}

pub async fn plan_pending_states(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
    apply_shift: bool,
    t: i64,
) -> Result<Vec<PlannedItem>> {
    let report = read_workbench(ctx, c).await?;
    let root = paper_root();
    let print_state = read_print_state().await;
    let index = crate::paper_index::entries(&root).await.unwrap_or_default();
    let packed = peek(&route.key(), |s| s.packed_items.clone())
        .await
        .unwrap_or_default();
    let plan = PlanContext {
        t,
        apply_shift,
        print_state: print_state.as_ref(),
        index: &index,
        root: &root,
        packed: &packed,
    };
    collect_pending_items(&report, route, &plan).await
}

pub fn filter_planned(states: Vec<PlannedItem>, mode: SelectMode) -> Vec<PackItem> {
    states
        .into_iter()
        .filter(|state| match mode {
            SelectMode::All => true,
            SelectMode::Unprinted => !state.printed,
            SelectMode::Unpacked => !state.printed && !state.packed,
            SelectMode::Printed => state.printed,
        })
        .map(|state| state.item)
        .collect()
}

pub async fn paper_version(
    root: &Path,
    rel: &str,
    entry: Option<&crate::paper_index::Entry>,
) -> Option<(i64, u64)> {
    if let Ok(metadata) = tokio::fs::metadata(root.join(rel)).await
        && metadata.is_file()
    {
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        return Some((mtime, metadata.len()));
    }
    entry
        .filter(|entry| entry.mtime > 0 && entry.size > 0)
        .map(|entry| (entry.mtime, entry.size))
}

pub fn packed_mark_covers(mark: &PackedMark, item: &PackItem, version: Option<(i64, u64)>) -> bool {
    if mark.name.is_empty() && mark.mtime == 0 {
        return true;
    }
    if !mark.name.is_empty() && mark.name != item.name {
        return false;
    }
    if mark.mtime > 0 && mark.size > 0 {
        return match version {
            Some((mtime, size)) => mtime == mark.mtime && size == mark.size,
            None => true,
        };
    }
    if !mark.digest.is_empty() && !item.digest.is_empty() {
        return mark.digest == item.digest;
    }
    true
}

pub async fn collect_pending_items(
    report: &WorkReport,
    route: &Subscription,
    plan: &PlanContext<'_>,
) -> Result<Vec<PlannedItem>> {
    let PlanContext {
        t,
        apply_shift,
        print_state,
        index,
        root,
        packed,
    } = *plan;
    let mut items = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    for order in &report.orders {
        if !work_order_pending(&order.head) {
            continue;
        }
        let suppliers = work_suppliers(&order.head, &order.pdf_sources);
        let part = if order.part.trim().is_empty() {
            order.head.part.trim().to_string()
        } else {
            order.part.trim().to_string()
        };
        let created = if order.head.created > 0 {
            order.head.created
        } else {
            t
        };
        let meta = Meta {
            supplier: suppliers.first().cloned().unwrap_or_default(),
            suppliers: suppliers.clone(),
            part: part.clone(),
            seq: order.supplier_seqs.values().min().copied(),
            board: order.head.board.clone(),
            outbound: order.head.outbound.clone(),
            direction: order.direction.clone(),
            ..Default::default()
        };
        if !route.matches("board", &meta) {
            continue;
        }
        if apply_shift && !route.shift.accepts(created, t) {
            continue;
        }
        for source in &order.pdf_sources {
            if source.id.trim().is_empty() || !used.insert(source.id.clone()) {
                continue;
            }
            let supplier = source_supplier_name(source, &suppliers);
            let seq = order.supplier_seqs.get(&supplier).copied().or(meta.seq);
            let board = if source.board.trim().is_empty() {
                order.head.board.clone()
            } else {
                source.board.clone()
            };
            let outbound = if source.outbound.trim().is_empty() {
                order.head.outbound.clone()
            } else {
                source.outbound.clone()
            };
            let source_meta = Meta {
                supplier: supplier.clone(),
                suppliers: suppliers.clone(),
                part: part.clone(),
                seq,
                board: board.clone(),
                outbound: outbound.clone(),
                direction: order.direction.clone(),
                ..Default::default()
            };
            let pdf = Pdf {
                id: source.id.clone(),
                name: source.name.clone(),
                outbound: outbound.clone(),
            };
            let rel = paper_rel_path("board", &pdf, &source_meta, created, None);
            let name = paper_name(&rel).to_string();
            let entry = index.get(&name);
            let item = PackItem {
                id: source.id.clone(),
                name,
                path: rel,
                kind: "board".into(),
                supplier,
                suppliers: suppliers.clone(),
                part: part.clone(),
                seq,
                board,
                outbound,
                direction: order.direction.clone(),
                summary: entry
                    .map(|entry| entry.summary.clone())
                    .filter(|summary| !summary.trim().is_empty())
                    .unwrap_or_else(|| work_summary(order)),
                created,
                event: entry
                    .map(|entry| entry.event.clone())
                    .filter(|event| !event.trim().is_empty())
                    .unwrap_or_else(|| format!("board:{}", order.head.board)),
                digest: entry.map(|entry| entry.digest.clone()).unwrap_or_default(),
                mtime: 0,
                size: 0,
            };
            let printed = paper_is_printed(root, print_state, &item.name, &item.path, entry).await;
            let version = paper_version(root, &item.path, entry).await;
            let packed = packed
                .get(&item.id)
                .is_some_and(|mark| packed_mark_covers(mark, &item, version));
            items.push(PlannedItem {
                item,
                printed,
                packed,
            });
        }
    }
    for delivery in &report.deliveries {
        if delivery.head.shipped {
            continue;
        }
        let suppliers = work_suppliers(&delivery.head, &delivery.pdf_sources);
        let part = if delivery.part.trim().is_empty() {
            delivery.head.part.trim().to_string()
        } else {
            delivery.part.trim().to_string()
        };
        let created = if delivery.head.created > 0 {
            delivery.head.created
        } else {
            t
        };
        let meta = Meta {
            supplier: suppliers.first().cloned().unwrap_or_default(),
            suppliers: suppliers.clone(),
            part: part.clone(),
            board: delivery.head.board.clone(),
            outbound: delivery.head.outbound.clone(),
            ..Default::default()
        };
        if !route.matches("delivery", &meta) {
            continue;
        }
        if apply_shift && !route.shift.accepts(created, t) {
            continue;
        }
        for source in &delivery.pdf_sources {
            if source.id.trim().is_empty() || !used.insert(source.id.clone()) {
                continue;
            }
            let supplier = source_supplier_name(source, &suppliers);
            let board = if source.board.trim().is_empty() {
                delivery.head.board.clone()
            } else {
                source.board.clone()
            };
            let outbound = if source.outbound.trim().is_empty() {
                delivery.head.outbound.clone()
            } else {
                source.outbound.clone()
            };
            let source_meta = Meta {
                supplier: supplier.clone(),
                suppliers: suppliers.clone(),
                part: part.clone(),
                board: board.clone(),
                outbound: outbound.clone(),
                ..Default::default()
            };
            let pdf = Pdf {
                id: source.id.clone(),
                name: source.name.clone(),
                outbound: outbound.clone(),
            };
            let rel = paper_rel_path("delivery", &pdf, &source_meta, created, None);
            let name = paper_name(&rel).to_string();
            let entry = index.get(&name);
            let item = PackItem {
                id: source.id.clone(),
                name,
                path: rel,
                kind: "delivery".into(),
                supplier,
                suppliers: suppliers.clone(),
                part: part.clone(),
                seq: None,
                board,
                outbound,
                direction: String::new(),
                summary: entry.map(|entry| entry.summary.clone()).unwrap_or_default(),
                created,
                event: entry
                    .map(|entry| entry.event.clone())
                    .filter(|event| !event.trim().is_empty())
                    .unwrap_or_else(|| format!("delivery:{}", delivery.head.id)),
                digest: entry.map(|entry| entry.digest.clone()).unwrap_or_default(),
                mtime: 0,
                size: 0,
            };
            let printed = paper_is_printed(root, print_state, &item.name, &item.path, entry).await;
            let version = paper_version(root, &item.path, entry).await;
            let packed = packed
                .get(&item.id)
                .is_some_and(|mark| packed_mark_covers(mark, &item, version));
            items.push(PlannedItem {
                item,
                printed,
                packed,
            });
        }
    }
    items.sort_by(|left, right| {
        let a = &left.item;
        let b = &right.item;
        a.created
            .cmp(&b.created)
            .then_with(|| a.supplier.cmp(&b.supplier))
            .then_with(|| a.part.cmp(&b.part))
            .then_with(|| a.seq.cmp(&b.seq))
            .then_with(|| a.board.cmp(&b.board))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(items)
}

pub async fn load_pack_sources_split(
    ctx: &PluginContext,
    c: &Config,
    root: &Path,
    items: &[PackItem],
    tolerant: bool,
) -> Result<(Vec<Vec<u8>>, Vec<PackItem>, Vec<(String, String)>)> {
    let mut blobs = Vec::with_capacity(items.len());
    let mut loaded = Vec::with_capacity(items.len());
    let mut failed = Vec::new();
    let mut facts = Vec::with_capacity(items.len());
    let mut total = 0u64;
    for source in items {
        let mut item = source.clone();
        let path = root.join(&item.path);
        let fetched: Result<(Vec<u8>, u64, i64)> = async {
            let bytes = if pdf_is_complete(&path).await {
                tokio::fs::read(&path)
                    .await
                    .map_err(|error| anyhow!("纸单读不回来（{}）：{error}", path.display()))?
            } else {
                let mut bytes = crate::site::fetch_pdf(ctx, c, &item.id).await?;
                if kind_matches("delivery", &item.kind) {
                    match crate::pdf::a4_portrait(&bytes) {
                        Ok(a4) => bytes = a4,
                        Err(error) => {
                            eprintln!("[gles] warn: 看板件配送单转 A4 失败，先发原版：{error}")
                        }
                    }
                }
                write_paper_file_if_changed(&path, &bytes).await?;
                bytes
            };
            total = total.saturating_add(bytes.len() as u64);
            ensure!(total <= 128 * 1024 * 1024, "这一批纸单总量太大，无法合并");
            let metadata = tokio::fs::metadata(&path)
                .await
                .map_err(|error| anyhow!("纸单落盘后读不到：{error}"))?;
            ensure!(
                metadata.len() == bytes.len() as u64,
                "纸单在读取时发生变化，请稍后重试"
            );
            Ok((bytes, metadata.len(), paper_mtime_ms(&metadata)))
        }
        .await;
        let (bytes, size, mtime_ms) = match fetched {
            Ok(value) => value,
            Err(error) if tolerant && kind_matches("delivery", &item.kind) => {
                eprintln!("[gles] warn: 看板件配送单 PDF 暂不可用（{error}），先合其余纸单");
                failed.push((item.name.clone(), error.to_string()));
                continue;
            }
            Err(error) => return Err(error),
        };
        item.mtime = mtime_ms;
        item.size = size;
        item.digest = md5_hex(&bytes);
        facts.push((
            item.name.clone(),
            crate::paper_index::Entry {
                id: item.id.clone(),
                path: item.path.clone(),
                kind: item.kind.clone(),
                supplier: item.supplier.clone(),
                suppliers: item.suppliers.clone(),
                part: item.part.clone(),
                seq: item.seq,
                board: item.board.clone(),
                outbound: item.outbound.clone(),
                direction: item.direction.clone(),
                created: item.created,
                summary: item.summary.clone(),
                digest: item.digest.clone(),
                event: item.event.clone(),
                mtime: item.mtime,
                size: item.size,
                at: now(),
            },
        ));
        loaded.push(item);
        blobs.push(bytes);
    }
    if !facts.is_empty()
        && let Err(error) = crate::paper_index::remember_many(root, facts).await
    {
        eprintln!("[gles] warn: 纸单索引未更新：{error}");
    }
    Ok((blobs, loaded, failed))
}

pub async fn load_pack_sources(
    ctx: &PluginContext,
    c: &Config,
    root: &Path,
    items: &mut [PackItem],
) -> Result<Vec<Vec<u8>>> {
    let (blobs, loaded, _) = load_pack_sources_split(ctx, c, root, items, false).await?;
    for (dst, src) in items.iter_mut().zip(loaded) {
        *dst = src;
    }
    Ok(blobs)
}

pub fn is_delivery_item(item: &PackItem) -> bool {
    kind_matches("delivery", &item.kind)
        || item.name.contains("看板件配送单")
        || item.name.starts_with("配送单-")
        || item.path.contains("看板件配送单")
}

pub fn item_copies(item: &PackItem, copies: u32) -> u32 {
    if is_delivery_item(item) { 1 } else { copies }
}

pub fn copies_text(copies: u32, items: &[PackItem]) -> String {
    let delivery = items.iter().filter(|item| is_delivery_item(item)).count();
    let boards = items.len().saturating_sub(delivery);
    if copies <= 1 {
        "每份 1 份".into()
    } else if boards == 0 {
        "配送单固定 1 份".into()
    } else if delivery > 0 {
        format!("排序单每份 {copies} 份，配送单固定 1 份")
    } else {
        format!("每份 {copies} 份")
    }
}

pub fn should_push(prev: Option<&Seen>, digest: &str, rev: i64) -> bool {
    match prev {
        Some(seen) if seen.rev != rev => false,
        Some(seen) if seen.digest.is_empty() => false,
        Some(seen) => seen.digest != digest,
        None => true,
    }
}

pub fn sequence_chunks(parts: &[String], limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let blocks: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|p| !p.trim().is_empty() && seen.insert(*p))
        .collect();
    let mut chunks = Vec::new();
    let mut current = String::new();
    for block in &blocks {
        let size = current.len();
        if !current.is_empty() && size + 2 + block.len() > limit {
            chunks.push(current);
            current = String::new();
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(block);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    if chunks.len() > 1 {
        let n = chunks.len();
        let sorting = blocks.iter().filter(|b| b.starts_with('第')).count();
        let deliveries = blocks
            .iter()
            .filter(|b| b.starts_with("看板件配送单"))
            .count();
        let tail = if deliveries == 0 {
            format!("共 {sorting} 序")
        } else if sorting == 0 {
            format!("共 {deliveries} 张配送单")
        } else {
            format!(
                "共 {} 段（{} 序 · {} 张配送单）",
                blocks.len(),
                sorting,
                deliveries
            )
        };
        chunks[0] = format!("第 1/{n} 条\n{}", chunks[0]);
        if let Some(last) = chunks.last_mut() {
            last.push('\n');
            last.push_str(&tail);
        }
    }
    chunks
}

pub fn awaiting_summary(labels: &[String]) -> String {
    match labels {
        [] => String::new(),
        [one] => format!("{one} · 明细待齐，地址到齐后整单推送"),
        [first, ..] => format!(
            "{first} 等 {} 张 · 明细待齐，地址到齐后整单推送",
            labels.len()
        ),
    }
}

pub fn order_type(block: &str) -> Option<String> {
    let head = block.lines().next()?.trim();
    if let Some(rest) = head.strip_prefix("看板件配送单｜") {
        let supplier = rest.split('·').next()?.trim();
        return Some(if supplier.is_empty() {
            "看板件配送单".into()
        } else {
            format!("{supplier} · 配送单")
        });
    }
    let body = head.strip_prefix('第')?;
    let body = body.split_once('｜').map_or(body, |(_, rest)| rest);
    let mut kind = body.split('·').map(str::trim).filter(|s| !s.is_empty());
    let supplier = kind.next()?;
    Some(match kind.next() {
        Some(part) => format!("{supplier} · {part}"),
        None => supplier.to_string(),
    })
}

pub fn new_order_summary(blocks: &[String]) -> String {
    let mut seen = HashSet::new();
    let mut types = Vec::new();
    let mut orders = 0;
    for block in blocks {
        if !seen.insert(block.as_str()) {
            continue;
        }
        orders += 1;
        if let Some(kind) = order_type(block)
            && !types.contains(&kind)
        {
            types.push(kind);
        }
    }
    match types.split_first() {
        Some((first, [])) => format!("{first} · {orders} 单"),
        Some((first, rest)) => format!("{first} 等 {} 类 · {orders} 单", rest.len() + 1),
        None => format!("{orders} 单已推送到微信"),
    }
}

pub fn remember_meta(suppliers: &mut Vec<String>, parts: &mut Vec<String>, meta: &Meta) -> bool {
    let mut changed = false;
    let names: &[String] = if meta.suppliers.is_empty() {
        if meta.supplier.trim().is_empty() {
            &[]
        } else {
            std::slice::from_ref(&meta.supplier)
        }
    } else {
        &meta.suppliers
    };
    for name in names {
        let name = name.trim();
        if !name.is_empty() && !suppliers.iter().any(|seen| seen == name) && suppliers.len() < 30 {
            suppliers.push(name.to_string());
            changed = true;
        }
    }
    let part = meta.part.trim();
    if !part.is_empty() && !parts.iter().any(|seen| seen == part) && parts.len() < 30 {
        parts.push(part.to_string());
        changed = true;
    }
    changed
}

pub fn event_papers(e: &Event) -> Vec<EventPaper> {
    let summary = paper_summary(&e.kind, &e.sequences);
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(e.pdfs.len());
    for pdf in &e.pdfs {
        let mut ordinal = None;
        let mut rel = paper_rel_path(&e.kind, pdf, &e.meta, e.created, ordinal);
        let mut name = paper_name(&rel).to_string();
        while used.contains(&name) {
            ordinal = Some(ordinal.map_or(2, |value| value + 1));
            rel = paper_rel_path(&e.kind, pdf, &e.meta, e.created, ordinal);
            name = paper_name(&rel).to_string();
        }
        used.insert(name.clone());
        out.push(EventPaper {
            pdf: pdf.clone(),
            name,
            rel,
            summary: summary.clone(),
        });
    }
    out
}

pub struct EventPaper {
    pub pdf: Pdf,
    pub name: String,
    pub rel: String,
    pub summary: String,
}

pub fn pending_for(e: &Event, pdf: &Pdf, name: String, rel: String, summary: String) -> PendingPdf {
    PendingPdf {
        name,
        kind: e.kind.clone(),
        path: rel,
        digest: e.digest.clone(),
        send: true,
        created: e.created,
        next: 0,
        tries: 0,
        supplier: e.meta.supplier.clone(),
        suppliers: e.meta.suppliers.clone(),
        part: e.meta.part.clone(),
        seq: e.meta.seq,
        board: e.meta.board.clone(),
        outbound: if pdf.outbound.trim().is_empty() {
            e.meta.outbound.clone()
        } else {
            pdf.outbound.clone()
        },
        direction: e.meta.direction.clone(),
        summary,
        event: e.key.clone(),
    }
}

pub fn refresh_pending(pending: &mut PendingPdf, candidate: PendingPdf) -> (bool, bool) {
    let identity_changed = pending.name != candidate.name
        || pending.path != candidate.path
        || pending.kind != candidate.kind
        || pending.digest != candidate.digest
        || pending.created != candidate.created;
    let meta_changed = pending.supplier != candidate.supplier
        || pending.suppliers != candidate.suppliers
        || pending.part != candidate.part
        || pending.seq != candidate.seq
        || pending.board != candidate.board
        || pending.outbound != candidate.outbound
        || pending.direction != candidate.direction
        || pending.summary != candidate.summary
        || pending.event != candidate.event;
    if identity_changed || meta_changed {
        pending.name = candidate.name;
        pending.path = candidate.path;
        pending.kind = candidate.kind;
        pending.digest = candidate.digest;
        pending.created = candidate.created;
        pending.supplier = candidate.supplier;
        pending.suppliers = candidate.suppliers;
        pending.part = candidate.part;
        pending.seq = candidate.seq;
        pending.board = candidate.board;
        pending.outbound = candidate.outbound;
        pending.direction = candidate.direction;
        pending.summary = candidate.summary;
        pending.event = candidate.event;
    }
    (identity_changed, meta_changed)
}

pub fn legacy_copies(state: &Delivery, e: &Event) -> usize {
    let board = e.meta.board.trim();
    if board.is_empty() {
        return 0;
    }
    state
        .files
        .values()
        .filter(|file| {
            file.created == e.created
                && file.sent_at > 0
                && (file.path.contains(&format!("看板{board}"))
                    || file.path.contains(&format!("-{board}-"))
                    || file.path.contains(&format!("{board}.pdf")))
        })
        .count()
}

pub fn watch_pdfs(state: &mut Delivery, events: &[Event], t: i64) -> bool {
    let mut changed = false;
    let before_done = state.pdf_done.len();
    state.pdf_done.retain(|_, at| *at >= t - PDF_KEEP);
    changed |= state.pdf_done.len() != before_done;
    let before_want = state.want.len();
    state.want.retain(|_, created| *created >= t - PDF_KEEP);
    changed |= state.want.len() != before_want;
    let before_packed = state.packed_items.len();
    state.packed_items.retain(|_, mark| mark.at >= t - PDF_KEEP);
    changed |= state.packed_items.len() != before_packed;
    let before_files = state.files.len();
    state.files.retain(|_, file| file.created >= t - 30 * 86400);
    changed |= state.files.len() != before_files;
    for e in events {
        if !state.want.contains_key(&e.key) {
            continue;
        }
        let delivery_event = e.kind.eq_ignore_ascii_case("delivery");
        for EventPaper {
            pdf,
            name,
            rel,
            summary,
        } in event_papers(e)
        {
            let candidate = pending_for(e, &pdf, name, rel, summary);
            let stored = state.files.get(&candidate.name).cloned();
            let done = state.pdf_done.contains_key(&pdf.id);
            // 配送单只提醒一次：正文/状态或下载地址后续刷新（digest 变化）也只发首份，
            // 已送达过的同一张配送单不再推第二份 PDF。
            if delivery_event && done {
                continue;
            }
            let current = stored.as_ref().is_some_and(|file| {
                file.sent_at > 0
                    && (delivery_event || e.digest.is_empty() || file.digest == e.digest)
            });
            if current {
                if !done {
                    state.pdf_done.insert(pdf.id.clone(), t);
                    changed = true;
                }
                continue;
            }
            if done && stored.is_none() {
                if e.created < t - 3600 {
                    continue;
                }
                if legacy_copies(state, e) >= e.pdfs.len() {
                    continue;
                }
                if let Some(pending) = state.pdfs.get_mut(&pdf.id) {
                    let (_, meta_changed) = refresh_pending(pending, candidate);
                    changed |= meta_changed;
                    continue;
                }
                state.pdfs.insert(
                    pdf.id.clone(),
                    PendingPdf {
                        send: false,
                        ..candidate
                    },
                );
                changed = true;
                continue;
            }
            if let Some(pending) = state.pdfs.get_mut(&pdf.id) {
                let (identity_changed, meta_changed) = refresh_pending(pending, candidate);
                if identity_changed {
                    pending.send = true;
                    pending.next = 0;
                    pending.tries = 0;
                }
                changed |= identity_changed || meta_changed;
                continue;
            }
            state.pdfs.insert(pdf.id.clone(), candidate);
            changed = true;
        }
    }
    changed
}

pub async fn ensure_paper_file(
    ctx: &PluginContext,
    c: &Config,
    id: &str,
    pending: &PendingPdf,
    existing: Option<&StoredPdf>,
) -> Result<StoredPdf> {
    let rel = if pending.path.is_empty() {
        paper_rel_path(
            &pending.kind,
            &Pdf {
                id: id.to_string(),
                name: String::new(),
                outbound: pending.outbound.clone(),
            },
            &Meta {
                supplier: pending.supplier.clone(),
                suppliers: pending.suppliers.clone(),
                part: pending.part.clone(),
                seq: pending.seq,
                board: pending.board.clone(),
                outbound: pending.outbound.clone(),
                direction: pending.direction.clone(),
                ..Default::default()
            },
            pending.created,
            None,
        )
    } else {
        pending.path.clone()
    };
    let target = paper_root().join(&rel);
    let stale = existing.is_some_and(|file| {
        !pending.digest.is_empty() && !file.digest.is_empty() && file.digest != pending.digest
    });
    if !stale && pdf_is_complete(&target).await {
        return stored_pdf(&target, &rel, id, pending).await;
    }
    let mut bytes = crate::site::fetch_pdf(ctx, c, id).await?;
    let delivery = pending.kind.eq_ignore_ascii_case("delivery")
        || pending.kind == "配送单"
        || pending.name.starts_with("配送单-");
    if delivery {
        match crate::pdf::a4_portrait(&bytes) {
            Ok(a4) => bytes = a4,
            Err(error) => eprintln!("[gles] warn: 看板件配送单转 A4 失败，先发原版：{error}"),
        }
    }
    write_paper_file_if_changed(&target, &bytes).await?;
    stored_pdf(&target, &rel, id, pending).await
}

async fn stored_pdf(path: &Path, rel: &str, id: &str, pending: &PendingPdf) -> Result<StoredPdf> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|error| anyhow!("纸单落盘后读不到：{error}"))?;
    let mtime_ms = paper_mtime_ms(&metadata);
    Ok(StoredPdf {
        path: rel.to_string(),
        id: id.to_string(),
        created: pending.created,
        mtime_ms,
        size: metadata.len(),
        digest: pending.digest.clone(),
        sent_at: 0,
    })
}

fn pdf_op_id(target: &str, id: &str, pending: &PendingPdf) -> String {
    let seed = format!("{target}|{id}|{}|{}", pending.digest, pending.created);
    format!("gles:pdf:{}", md5_hex(seed.as_bytes()))
}

async fn note_pdf_failure(
    data_dir: &std::path::Path,
    key: &str,
    id: &str,
    tries: u32,
    route: &Subscription,
    message: &str,
) -> Result<()> {
    let tries = tries.saturating_add(1);
    let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
    eprintln!(
        "[gles] warn: {} 纸单 PDF {message}，{delay} 秒后再试",
        route.label()
    );
    update(data_dir, key, |s| {
        if let Some(p) = s.pdfs.get_mut(id) {
            p.tries = tries;
            p.next = now() + delay;
        }
    })
    .await?;
    Ok(())
}

pub async fn drain_pdfs(ctx: &PluginContext, c: &Config, route: &Subscription) -> Result<usize> {
    let data_dir = ctx.data_dir();
    let key = route.key();
    let due = peek(&key, |s| {
        let t = now();
        let mut due: Vec<(i64, String)> = s
            .pdfs
            .iter()
            .filter(|(_, p)| p.next <= t)
            .map(|(id, p)| (p.created, id.clone()))
            .collect();
        due.sort();
        due.truncate(PDF_BATCH);
        due.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    })
    .await?;
    if due.is_empty() {
        return Ok(0);
    }
    let mut done = 0;
    for id in due {
        let Some(pending) = peek(&key, |s| s.pdfs.get(&id).cloned()).await? else {
            continue;
        };
        if !route.shift.active(now()) {
            break;
        }
        let sender = if pending.send && route.shift.active(pending.created) {
            crate::wechat::Route::resolve(ctx, &route.target).await.ok()
        } else {
            None
        };
        let existing = peek(&key, |s| s.files.get(&pending.name).cloned()).await?;
        let stored = match ensure_paper_file(ctx, c, &id, &pending, existing.as_ref()).await {
            Ok(stored) => stored,
            Err(error) => {
                note_pdf_failure(
                    &data_dir,
                    &key,
                    &id,
                    pending.tries,
                    route,
                    &format!("暂不可用（{error}）"),
                )
                .await?;
                done += 1;
                continue;
            }
        };
        let path = paper_root().join(&stored.path);
        let fact = crate::paper_index::Entry {
            id: id.clone(),
            path: stored.path.clone(),
            kind: pending.kind.clone(),
            supplier: pending.supplier.clone(),
            suppliers: pending.suppliers.clone(),
            part: pending.part.clone(),
            seq: pending.seq,
            board: pending.board.clone(),
            outbound: pending.outbound.clone(),
            direction: pending.direction.clone(),
            created: pending.created,
            summary: pending.summary.clone(),
            digest: pending.digest.clone(),
            event: pending.event.clone(),
            mtime: stored.mtime_ms,
            size: stored.size,
            at: now(),
        };
        if let Err(error) = crate::paper_index::remember(&paper_root(), &pending.name, fact).await {
            eprintln!("[gles] warn: 纸单索引未更新：{error}");
        }
        if !route.shift.active(now()) {
            break;
        }
        let bytes = if sender.is_some() {
            match tokio::fs::read(&path).await {
                Ok(bytes) => {
                    let delivery = kind_matches("delivery", &pending.kind)
                        || pending.kind.eq_ignore_ascii_case("delivery")
                        || pending.kind == "配送单";
                    if let Some(door) = crate::watermark::door_label(&pending.part, delivery) {
                        match crate::merge_pdf::watermark_pdf(&bytes, door) {
                            Ok(marked) => Some(marked),
                            Err(error) => {
                                eprintln!("[gles] warn: 纸单门号水印生成失败，先发原版：{error}");
                                Some(bytes)
                            }
                        }
                    } else {
                        Some(bytes)
                    }
                }
                Err(error) => {
                    note_pdf_failure(
                        &data_dir,
                        &key,
                        &id,
                        pending.tries,
                        route,
                        &format!("文件读不回来（{error}）"),
                    )
                    .await?;
                    done += 1;
                    continue;
                }
            }
        } else {
            None
        };
        let t = now();
        let outcome: Result<()> = match bytes {
            Some(bytes) => {
                let sender = sender.ok_or_else(|| anyhow!("微信发送器缺失"))?;
                let op_id = pdf_op_id(&route.target, &id, &pending);
                match sender.send_file(&bytes, &pending.name, &op_id).await {
                    crate::wechat::Sent::Accepted => Ok(()),
                    crate::wechat::Sent::Uncertain => Err(anyhow!("未明确送达（等待幂等核对）")),
                    crate::wechat::Sent::Retry => Err(anyhow!("未发出")),
                }
            }
            None => Ok(()),
        };
        match outcome {
            Ok(()) => {
                update(&data_dir, &key, |s| {
                    s.pdfs.remove(&id);
                    s.pdf_done.insert(id.clone(), t);
                    s.files.insert(
                        pending.name.clone(),
                        StoredPdf {
                            sent_at: t,
                            ..stored.clone()
                        },
                    );
                })
                .await?;
            }
            Err(message) => {
                note_pdf_failure(
                    &data_dir,
                    &key,
                    &id,
                    pending.tries,
                    route,
                    &message.to_string(),
                )
                .await?;
            }
        }
        done += 1;
    }
    Ok(done)
}

// ==================== 清理 ====================

const CLEAN_EVERY: i64 = 6 * 3600;
static LAST_CLEAN: AtomicI64 = AtomicI64::new(0);
static LAST_KEEP_DAYS: AtomicI64 = AtomicI64::new(i64::MIN);
static LAST_KEEP_ATTEMPT: AtomicI64 = AtomicI64::new(0);

pub async fn maybe_cleanup(c: &Config) {
    let t = now();
    let days = c.pdf_keep_days;
    let changed = LAST_KEEP_DAYS.load(Ordering::Relaxed) != days;
    if changed || t - LAST_KEEP_ATTEMPT.load(Ordering::Relaxed) >= CLEAN_EVERY {
        LAST_KEEP_ATTEMPT.store(t, Ordering::Relaxed);
        if let Err(error) = crate::paper_index::remember_keep_days(&paper_root(), days).await {
            eprintln!("[gles] warn: 写纸单保留天数失败：{error}");
        }
        LAST_KEEP_DAYS.store(days, Ordering::Relaxed);
    }
    if days <= 0 {
        return;
    }
    let last = LAST_CLEAN.load(Ordering::Relaxed);
    if t - last < CLEAN_EVERY
        || LAST_CLEAN
            .compare_exchange(last, t, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    if let Err(error) = cleanup_paper_files(c).await {
        eprintln!("[gles] warn: 清理纸单目录失败：{error}");
    }
}

pub async fn cleanup_paper_files(c: &Config) -> Result<usize> {
    if c.pdf_keep_days <= 0 {
        return Ok(0);
    }
    let Some(state) = read_print_state().await else {
        return Ok(0);
    };
    let root = paper_root();
    let Ok(mut months) = tokio::fs::read_dir(&root).await else {
        return Ok(0);
    };
    let now = now_ms();
    let oldest = now.saturating_sub(c.pdf_keep_days.saturating_mul(86_400_000));
    let grace = now.saturating_sub(3_600_000);
    let mut deleted = 0usize;
    let mut dirs = Vec::new();
    while let Some(entry) = months.next_entry().await? {
        let path = entry.path();
        let Ok(metadata) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if metadata.is_dir() {
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy() == "打印包")
            {
                continue;
            }
            dirs.push(path);
        } else if metadata.is_file() && path.extension().is_some_and(|ext| ext == "pdf") {
            deleted += maybe_delete_paper(&path, &state, oldest, grace).await;
        }
    }
    deleted += cleanup_pack_files(&root, &state, oldest, grace).await;
    for dir in dirs {
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(metadata) = tokio::fs::symlink_metadata(&path).await else {
                continue;
            };
            if metadata.is_file() && name.contains(".tmp-") {
                if let Ok(modified) = metadata.modified()
                    && modified
                        .duration_since(std::time::UNIX_EPOCH)
                        .is_ok_and(|time| (time.as_millis() as i64) < now - 86_400_000)
                {
                    let _ = tokio::fs::remove_file(&path).await;
                }
                continue;
            }
            if metadata.is_file() && path.extension().is_some_and(|ext| ext == "pdf") {
                deleted += maybe_delete_paper(&path, &state, oldest, grace).await;
            }
        }
        if dir_is_empty(&dir).await {
            let _ = tokio::fs::remove_dir(&dir).await;
        }
    }
    if deleted > 0 {
        eprintln!(
            "[gles] info: 清理已打印纸单 {deleted} 份（保留 {} 天）",
            c.pdf_keep_days
        );
    }
    if let Err(error) = crate::paper_index::prune(&root).await {
        eprintln!("[gles] warn: 纸单索引清理失败：{error}");
    }
    Ok(deleted)
}

async fn cleanup_pack_files(root: &Path, state: &PrintState, oldest: i64, grace: i64) -> usize {
    let dir = pack_dir();
    let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
        return 0;
    };
    let manifests = match crate::paper_index::packs(root).await {
        Ok(manifests) => manifests,
        Err(error) => {
            eprintln!("[gles] warn: 打印包清单读不出来，本轮不清理打印包：{error}");
            return 0;
        }
    };
    let mut deleted = 0usize;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(metadata) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if name.contains(".tmp-") {
            if let Ok(modified) = metadata.modified()
                && modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|time| (time.as_millis() as i64) < now_ms() - 86_400_000)
            {
                let _ = tokio::fs::remove_file(&path).await;
            }
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "pdf") {
            continue;
        }
        if state
            .packs
            .get(&name)
            .is_some_and(|mark| mark.pinned_until > now_ms())
        {
            continue;
        }
        let Some(pack) = manifests.get(&name) else {
            if let Ok(modified) = metadata.modified()
                && modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|time| (time.as_millis() as i64) < oldest)
            {
                let _ = tokio::fs::remove_file(&path).await;
                deleted += 1;
            }
            continue;
        };
        if pack.items.len() < 2 {
            continue;
        }
        let mut all_printed = true;
        let mut printed_at = 0i64;
        let mut checked = 0usize;
        for item in &pack.items {
            if item.mtime <= 0 || item.size == 0 {
                continue;
            }
            checked += 1;
            let Some(mark) = state.files.get(&item.name) else {
                all_printed = false;
                break;
            };
            if mark.mtime != item.mtime
                || mark.size != item.size
                || mark.printed_at <= 0
                || mark.manual_unprinted
            {
                all_printed = false;
                break;
            }
            printed_at = printed_at.max(mark.printed_at);
        }
        if checked == 0 || !all_printed || printed_at > grace {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        let Ok(mtime) = modified.duration_since(std::time::UNIX_EPOCH) else {
            continue;
        };
        if (mtime.as_millis() as i64) > oldest {
            continue;
        }
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {
                deleted += 1;
                if let Err(error) = crate::paper_index::forget_pack(root, &name).await {
                    eprintln!("[gles] warn: 删除打印包索引 {name} 失败：{error}");
                }
            }
            Err(error) => eprintln!("[gles] warn: 删除打印包 {name} 失败：{error}"),
        }
    }
    deleted
}

async fn dir_is_empty(dir: &Path) -> bool {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return false;
    };
    matches!(entries.next_entry().await, Ok(None))
}

async fn maybe_delete_paper(path: &Path, state: &PrintState, oldest: i64, grace: i64) -> usize {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return 0;
    };
    let Ok(modified) = metadata.modified() else {
        return 0;
    };
    let Ok(mtime_ms) = modified.duration_since(std::time::UNIX_EPOCH) else {
        return 0;
    };
    let mtime_ms = mtime_ms.as_millis() as i64;
    if mtime_ms > oldest {
        return 0;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let Some(mark) = state.files.get(name) else {
        return 0;
    };
    if mark.mtime != mtime_ms
        || mark.size != metadata.len()
        || mark.printed_at <= 0
        || mark.manual_unprinted
        || mark.printed_at > grace
        || mark.pinned_until > now_ms()
    {
        return 0;
    }
    match tokio::fs::remove_file(path).await {
        Ok(()) => 1,
        Err(error) => {
            eprintln!("[gles] warn: 删除已打印纸单 {name} 失败：{error}");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Meta;
    use crate::site::Pdf;

    #[test]
    fn paper_names_use_site_name_and_fallback_fields() {
        let pdf = Pdf {
            id: "18437373".into(),
            name: "美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573.pdf".into(),
            outbound: "PDO1261210009573".into(),
        };
        let meta = Meta {
            supplier: "美辰".into(),
            suppliers: vec!["美辰".into()],
            part: "雾灯".into(),
            seq: Some(12),
            board: "RLN261210662376".into(),
            outbound: "PDO1261210009573".into(),
            ..Default::default()
        };
        assert_eq!(
            paper_rel_path("board", &pdf, &meta, 1796894843, None),
            "2026-12/美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573.pdf"
        );
        assert_eq!(
            paper_rel_path("board", &pdf, &meta, 1796894843, Some(2)),
            "2026-12/美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573-2.pdf"
        );
        let legacy = Pdf {
            name: String::new(),
            ..pdf
        };
        assert_eq!(
            paper_rel_path("board", &legacy, &meta, 1796894843, None),
            "2026-12/美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573.pdf"
        );
        let delivery = Pdf {
            id: "18400001".into(),
            name: "物产-看板件配送单-6608181454BD7-RLN261208607188.pdf".into(),
            outbound: "PDO1261208000000".into(),
        };
        let meta2 = Meta {
            supplier: "物产".into(),
            suppliers: vec!["物产".into()],
            part: "6608181454BD7".into(),
            board: "RLN261208607188".into(),
            ..Default::default()
        };
        assert_eq!(
            paper_rel_path("delivery", &delivery, &meta2, 1796812000, None),
            "2026-12/物产-看板件配送单-6608181454BD7-RLN261208607188.pdf"
        );
        assert_eq!(
            paper_rel_path(
                "delivery",
                &Pdf {
                    name: String::new(),
                    ..delivery
                },
                &meta2,
                1796812000,
                None
            ),
            "2026-12/物产-看板件配送单-6608181454BD7-看板RLN261208607188-PDO1261208000000.pdf"
        );
    }

    #[test]
    fn names_stay_within_fs_budget_and_keep_tail() {
        let pdf = Pdf {
            id: "7".into(),
            name: String::new(),
            outbound: "PDO1 / PDO2 \"x\"".into(),
        };
        let meta = Meta {
            supplier: "某供应商".into(),
            suppliers: vec!["某供应商".into()],
            part: "很长很长的部位名称".repeat(12),
            seq: Some(3),
            board: "RLN261210000001".into(),
            ..Default::default()
        };
        let rel = paper_rel_path("board", &pdf, &meta, 1796894843, None);
        let name = paper_name(&rel);
        assert!(!name.contains('/') && !name.contains('\\') && !name.contains('"'));
        assert!(name.len() <= 184, "{}", name.len());
        assert!(name.ends_with("出库单PDO1-PDO2-x.pdf"), "{name}");
    }

    #[test]
    fn summary_and_phone_text_helpers() {
        let brief = vec!["第 12 序｜美辰 · 雾灯\n看板 RLN1 · 12-10 17:27 出单\n\n8 种零件 · 48 EA · 48 个地址 · 库位 1P06\n地址与明细见随附纸单".to_string()];
        assert_eq!(
            paper_summary("board", &brief),
            "8 种零件 · 48 EA · 48 个地址 · 库位 1P06"
        );
        let delivery = vec!["看板件配送单｜物产 · 需发货\n配送编号 D1 · 看板 RLN1\n\n物料 6608181454BD7｜574452\n物料 6608181454SE9｜2\n批次 260727 · 原库位 Y01-01-01 → 目标库位 FR12\n\n出单 12-08".to_string()];
        assert_eq!(
            paper_summary("delivery", &delivery),
            "物料 6608181454BD7｜574452 · 物料 6608181454SE9｜2 · 批次 260727 · 原库位 Y01-01-01 → 目标库位 FR12"
        );
        let blocks = vec![
            "第 1 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9493J16｜1 个需求位".to_string(),
            "第 2 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9494J16｜1 个需求位".to_string(),
            "第 1 序｜物产 · 前轮眉前段 · 自然日 12-07 · 2 种物料\n\n1234｜1 个需求位".to_string(),
        ];
        assert_eq!(order_type(&blocks[0]).as_deref(), Some("美辰 · 雾灯"));
        assert_eq!(new_order_summary(&blocks), "美辰 · 雾灯 等 2 类 · 3 单");
        assert_eq!(new_order_summary(&blocks[..1]), "美辰 · 雾灯 · 1 单");
        assert_eq!(
            awaiting_summary(&["第 3 序｜美辰 · 雾灯".into()]),
            "第 3 序｜美辰 · 雾灯 · 明细待齐，地址到齐后整单推送"
        );
        let fog = "第 12 序｜美辰 · 雾灯".to_string();
        let fender = "第 1 序｜物产 · 前轮眉前段".to_string();
        let trim = "第 1 序｜乔路铭 · 门下装饰板".to_string();
        assert_eq!(
            sequence_chunks(
                &[fog.clone(), fender.clone(), fender.clone(), trim.clone()],
                2800
            ),
            [format!("{fog}\n\n{fender}\n\n{trim}")]
        );
    }

    #[test]
    fn push_rules_for_new_digest_and_rev() {
        let seen = |created, digest: &str, rev| Seen {
            created,
            digest: digest.into(),
            rev,
        };
        assert!(should_push(None, "a", 2));
        assert!(!should_push(Some(&seen(900, "a", 2)), "a", 2));
        assert!(should_push(Some(&seen(900, "a", 2)), "b", 2));
        assert!(!should_push(Some(&seen(900, "b", 2)), "b", 3));
        assert!(!should_push(Some(&seen(900, "", 2)), "b", 2));
    }
}
