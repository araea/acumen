use crate::config::{Config, Shift, Subscription};
use crate::util::now;
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use tokio::sync::Mutex;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Delivery {
    pub target: String,
    pub site: String,
    pub since: i64,
    pub paused: bool,
    pub shift: Shift,
    pub handoff: i64,
    pub sent_at: Option<i64>,
    pub latency: Option<i64>,
    #[serde(default, deserialize_with = "seen_events")]
    pub seen: BTreeMap<String, Seen>,
    pub waiting: BTreeMap<String, i64>,
    pub want: BTreeMap<String, i64>,
    pub pdfs: BTreeMap<String, PendingPdf>,
    pub pdf_done: BTreeMap<String, i64>,
    pub files: BTreeMap<String, StoredPdf>,
    #[serde(default, rename = "pdf_on")]
    pub legacy_pdf_on: Option<bool>,
    pub seeded: bool,
    #[serde(default)]
    pub retry: bool,
    #[serde(default)]
    pub reports: BTreeMap<String, ReportMark>,
    #[serde(default)]
    pub last_report_at: i64,
    #[serde(default)]
    pub observed_suppliers: Vec<String>,
    #[serde(default)]
    pub observed_parts: Vec<String>,
    #[serde(default)]
    pub pending_pack: PendingPack,
    #[serde(default)]
    pub packed_items: BTreeMap<String, PackedMark>,
    #[serde(default, skip_serializing)]
    pub packed_deliveries: BTreeMap<String, i64>,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
pub struct PackedMark {
    #[serde(default)]
    pub at: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub mtime: i64,
    #[serde(default)]
    pub size: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct PendingPack {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub sent: String,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub due: i64,
    #[serde(default)]
    pub next: i64,
    #[serde(default)]
    pub tries: u32,
    #[serde(default)]
    pub wave: u64,
}

impl PendingPack {
    pub fn clear(&mut self) -> bool {
        let changed = !self.name.is_empty()
            || !self.sent.is_empty()
            || self.dirty
            || self.due != 0
            || self.next != 0
            || self.tries != 0
            || self.wave != 0;
        *self = Self::default();
        changed
    }

    pub fn schedule(&mut self, t: i64, delay: i64) -> bool {
        let due = t.saturating_add(delay.max(0));
        let changed = !self.dirty || self.due != due || self.next != 0 || self.tries != 0;
        self.dirty = true;
        self.due = due;
        self.next = 0;
        self.tries = 0;
        self.wave = self.wave.wrapping_add(1);
        changed
    }

    pub fn settle_wave(&mut self, wave: u64) -> bool {
        if self.wave != wave {
            return false;
        }
        self.settle_cleared()
    }

    pub fn settle_cleared(&mut self) -> bool {
        let changed = self.dirty
            || self.due != 0
            || self.next != 0
            || self.tries != 0
            || (!self.name.is_empty() && self.name != self.sent);
        self.dirty = false;
        self.due = 0;
        self.next = 0;
        self.tries = 0;
        self.name = self.sent.clone();
        changed
    }

    pub fn needs_send(&self) -> bool {
        !self.name.is_empty() && self.name != self.sent
    }

    pub fn due_now(&self, t: i64) -> bool {
        if !self.dirty && !self.needs_send() {
            return false;
        }
        t >= self.next && (!self.dirty || t >= self.due)
    }
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct PackItem {
    pub id: String,
    pub name: String,
    pub path: String,
    pub kind: String,
    pub supplier: String,
    pub suppliers: Vec<String>,
    pub part: String,
    pub seq: Option<i64>,
    pub board: String,
    pub outbound: String,
    pub direction: String,
    pub summary: String,
    pub created: i64,
    pub event: String,
    pub digest: String,
    pub mtime: i64,
    pub size: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct ReportMark {
    #[serde(default)]
    pub sent_at: i64,
    #[serde(default)]
    pub skipped_at: i64,
    #[serde(default)]
    pub next: i64,
    #[serde(default)]
    pub tries: u32,
}

impl ReportMark {
    pub fn completed_at(&self) -> i64 {
        self.sent_at.max(self.skipped_at)
    }
}

impl Delivery {
    pub fn finish_period(&mut self, key: String, at: i64, skipped: bool) {
        let mark = self.reports.entry(key).or_default();
        mark.next = 0;
        if skipped {
            mark.skipped_at = at;
        } else {
            mark.sent_at = at;
            self.last_report_at = at;
        }
        self.reports
            .retain(|_, m| m.completed_at().max(m.next) >= at - 30 * 86400);
    }

    pub fn fresh(target: &str, site: &str) -> Self {
        Self {
            target: target.to_string(),
            site: site.to_string(),
            since: now(),
            seeded: true,
            ..Default::default()
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Registry {
    pub site: String,
    pub routes: BTreeMap<String, Delivery>,
}

impl Registry {
    pub fn path(data_dir: &std::path::Path) -> PathBuf {
        data_dir.join("wechat.json")
    }

    pub async fn load(data_dir: &std::path::Path, c: &Config) -> Result<Self> {
        let mut old: Option<Delivery> = None;
        let mut registry = match tokio::fs::read(Self::path(data_dir)).await {
            Ok(raw) => {
                let value: serde_json::Value = serde_json::from_slice(&raw)?;
                if value.get("routes").is_some() {
                    serde_json::from_value::<Self>(value)?
                } else {
                    old = Some(serde_json::from_value::<Delivery>(value)?);
                    Self::default()
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        if registry.site != c.site_url {
            registry = Self {
                site: c.site_url.clone(),
                ..Default::default()
            };
        }
        registry.site = c.site_url.clone();
        let routes = c.all_routes();
        if let Some(legacy) = old.take()
            && let Some(route) = routes.iter().find(|r| r.target == legacy.target)
        {
            let mut legacy = legacy;
            legacy.target = route.target.clone();
            legacy.site = c.site_url.clone();
            registry.routes.insert(route.key(), legacy);
        }
        let root = crate::paper::paper_root();
        let mut existing_packs = crate::paper_index::packs(&root).await.unwrap_or_default();
        let mut gone = Vec::new();
        for name in existing_packs.keys() {
            if !tokio::fs::metadata(crate::paper::pack_dir().join(name))
                .await
                .is_ok_and(|meta| meta.is_file())
            {
                gone.push(name.clone());
            }
        }
        for name in gone {
            existing_packs.remove(&name);
        }
        let mut next = BTreeMap::new();
        for route in &routes {
            let key = route.key();
            let existing = registry.routes.remove(&key).or_else(|| {
                let target = route.target.clone();
                let found = registry
                    .routes
                    .iter()
                    .find(|(_, state)| state.target == target)
                    .map(|(key, _)| key.clone())?;
                registry.routes.remove(&found)
            });
            let existed = existing.is_some();
            let mut state = existing.unwrap_or_else(|| Delivery::fresh(&route.target, &c.site_url));
            if state.paused && route.enabled {
                state.since = now();
            }
            state.paused = !route.enabled;
            state.shift = route.shift;
            state.target = route.target.clone();
            state.site = c.site_url.clone();
            if !state.packed_deliveries.is_empty() {
                let legacy = std::mem::take(&mut state.packed_deliveries);
                for (id, at) in legacy {
                    state.packed_items.entry(id).or_insert(PackedMark {
                        at,
                        ..Default::default()
                    });
                }
            }
            if existed {
                state.packed_items = packed_marks_from_packs(&state, route, &existing_packs);
            } else {
                state.packed_items.clear();
            }
            state
                .packed_items
                .retain(|_, mark| mark.at >= now() - PDF_KEEP);
            if existed
                && route.enabled
                && c.print_pack
                && route.print_pack
                && c.pdf_attachments
                && !state.pending_pack.dirty
                && !state.pending_pack.needs_send()
            {
                state
                    .pending_pack
                    .schedule(now(), c.print_pack_delay.max(0));
            }
            next.insert(key, state);
        }
        let t = now();
        for state in registry.routes.values_mut() {
            for pending in state.pdfs.values_mut() {
                pending.next = pending.next.min(t);
                pending.tries = 0;
            }
            if state.pending_pack.dirty || state.pending_pack.needs_send() {
                state.pending_pack.next = state.pending_pack.next.min(t);
                state.pending_pack.tries = 0;
            }
        }
        registry.routes = next;
        registry.save(data_dir).await?;
        Ok(registry)
    }

    pub async fn save(&self, data_dir: &std::path::Path) -> Result<()> {
        crate::util::write_atomic_private_async(Self::path(data_dir), serde_json::to_vec(self)?)
            .await
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Seen {
    pub created: i64,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub rev: i64,
}

fn seen_events<'de, D>(de: D) -> Result<BTreeMap<String, Seen>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Any {
        Seen(Seen),
        Legacy((i64, bool)),
    }
    let raw = BTreeMap::<String, Any>::deserialize(de)?;
    Ok(raw
        .into_iter()
        .map(|(key, value)| {
            let seen = match value {
                Any::Seen(seen) => seen,
                Any::Legacy((created, _)) => Seen {
                    created,
                    digest: String::new(),
                    rev: 0,
                },
            };
            (key, seen)
        })
        .collect())
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct PendingPdf {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub digest: String,
    #[serde(default = "yes")]
    pub send: bool,
    pub created: i64,
    pub next: i64,
    pub tries: u32,
    #[serde(default)]
    pub supplier: String,
    #[serde(default)]
    pub suppliers: Vec<String>,
    #[serde(default)]
    pub part: String,
    #[serde(default)]
    pub seq: Option<i64>,
    #[serde(default)]
    pub board: String,
    #[serde(default)]
    pub outbound: String,
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub event: String,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Default, Deserialize, Serialize)]
pub struct StoredPdf {
    pub path: String,
    #[serde(default)]
    pub id: String,
    pub created: i64,
    pub mtime_ms: i64,
    pub size: u64,
    pub digest: String,
    pub sent_at: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct PrintState {
    pub version: i64,
    pub files: BTreeMap<String, PrintMark>,
    pub packs: BTreeMap<String, PrintMark>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct PrintMark {
    pub mtime: i64,
    pub size: u64,
    pub printed_at: i64,
    pub pinned_until: i64,
    #[serde(default)]
    pub manual_unprinted: bool,
    pub source: String,
    #[serde(default)]
    pub sha256: String,
}

pub const PDF_KEEP: i64 = 7 * 86400;
pub const PDF_BATCH: usize = 4;
pub const PDF_BACKOFF: [i64; 8] = [30, 60, 180, 600, 1200, 3600, 21600, 21600];

static STATE: Mutex<Option<Registry>> = Mutex::const_new(None);

pub async fn ensure_state(
    data_dir: &std::path::Path,
    c: &Config,
    routes: &[Subscription],
) -> Result<()> {
    let mut seen = HashSet::with_capacity(routes.len());
    for route in routes {
        anyhow::ensure!(
            crate::directory::target_ok(&route.target),
            "微信会话 ID 无效"
        );
        anyhow::ensure!(seen.insert(&route.target), "同一微信会话不能重复加入推送组");
    }
    let mut state = STATE.lock().await;
    let stale = state.as_ref().is_none_or(|registry| {
        registry.site != c.site_url
            || registry.routes.len() != routes.len()
            || routes.iter().any(|r| {
                registry
                    .routes
                    .get(&r.key())
                    .is_none_or(|s| s.paused == r.enabled || s.shift != r.shift)
            })
            || registry
                .routes
                .keys()
                .any(|key| !routes.iter().any(|r| &r.key() == key))
    });
    if stale {
        *state = Some(Registry::load(data_dir, c).await?);
        crate::site::inbox_tags_reset();
    }
    Ok(())
}

pub async fn update<T>(
    data_dir: &std::path::Path,
    key: &str,
    f: impl FnOnce(&mut Delivery) -> T,
) -> Result<T> {
    let mut state = STATE.lock().await;
    let registry = state.as_mut().ok_or_else(|| anyhow!("GLES 状态未就绪"))?;
    let out = {
        let route = registry
            .routes
            .get_mut(key)
            .ok_or_else(|| anyhow!("GLES 订阅状态缺失"))?;
        f(route)
    };
    registry.save(data_dir).await?;
    Ok(out)
}

pub async fn update_if<T>(
    data_dir: &std::path::Path,
    key: &str,
    f: impl FnOnce(&mut Delivery) -> (T, bool),
) -> Result<T> {
    let mut state = STATE.lock().await;
    let registry = state.as_mut().ok_or_else(|| anyhow!("GLES 状态未就绪"))?;
    let (out, changed) = {
        let route = registry
            .routes
            .get_mut(key)
            .ok_or_else(|| anyhow!("GLES 订阅状态缺失"))?;
        f(route)
    };
    if changed {
        registry.save(data_dir).await?;
    }
    Ok(out)
}

pub async fn peek<T>(key: &str, f: impl FnOnce(&Delivery) -> T) -> Result<T> {
    let state = STATE.lock().await;
    state
        .as_ref()
        .and_then(|registry| registry.routes.get(key))
        .map(f)
        .ok_or_else(|| anyhow!("GLES 订阅状态缺失"))
}

pub async fn read_print_state() -> Option<PrintState> {
    let path = crate::paper::paper_root().join(".zhimei-print-state.json");
    let raw = tokio::fs::read(path).await.ok()?;
    let state: PrintState = serde_json::from_slice(&raw).ok()?;
    (state.version == 1).then_some(state)
}

fn pack_entry_matches_route(
    route: &Subscription,
    item: &crate::paper_index::PackItemEntry,
) -> bool {
    let meta = crate::config::Meta {
        supplier: item.supplier.clone(),
        suppliers: item.suppliers.clone(),
        part: item.part.clone(),
        seq: item.seq,
        board: item.board.clone(),
        outbound: item.outbound.clone(),
        direction: item.direction.clone(),
        ..Default::default()
    };
    route.matches(&item.kind, &meta)
}

pub fn packed_marks_from_packs(
    state: &Delivery,
    route: &Subscription,
    packs: &BTreeMap<String, crate::paper_index::PackEntry>,
) -> BTreeMap<String, PackedMark> {
    let unsent = state
        .pending_pack
        .needs_send()
        .then(|| state.pending_pack.name.clone());
    let mut marks: BTreeMap<String, PackedMark> = BTreeMap::new();
    for (name, pack) in packs {
        if unsent.as_deref() == Some(name.as_str()) {
            continue;
        }
        for item in &pack.items {
            if item.id.trim().is_empty() || !pack_entry_matches_route(route, item) {
                continue;
            }
            let mark = PackedMark {
                at: pack.at,
                name: item.name.clone(),
                digest: item.digest.clone(),
                mtime: item.mtime,
                size: item.size,
            };
            match marks.get(&item.id) {
                Some(old) if old.at >= mark.at => {}
                _ => {
                    marks.insert(item.id.clone(), mark);
                }
            }
        }
    }
    for (id, mark) in &state.packed_items {
        if mark.name.is_empty() && mark.mtime == 0 && mark.size == 0 {
            marks.entry(id.clone()).or_insert_with(|| mark.clone());
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::{Delivery, PackedMark, PendingPack, ReportMark, packed_marks_from_packs};
    use crate::config::Subscription;
    use crate::paper_index::{PackEntry, PackItemEntry};
    use std::collections::BTreeMap;

    #[test]
    fn pending_pack_wave_is_not_consumed_by_newer_arrival() {
        let mut pack = PendingPack::default();
        assert!(pack.schedule(100, 15));
        assert_eq!(pack.wave, 1);
        assert!(pack.schedule(110, 15));
        assert_eq!(pack.wave, 2);
        assert!(pack.due_now(125));
        pack.name = "P2.pdf".into();
        pack.sent = "P1.pdf".into();
        pack.dirty = false;
        pack.due = 0;
        assert!(pack.needs_send());
        assert!(pack.settle_cleared());
        assert_eq!(pack.name, "P1.pdf");
        assert!(!pack.needs_send());
        assert!(!pack.due_now(999));
        let mut wave = PendingPack::default();
        wave.schedule(100, 15);
        let first = wave.wave;
        wave.schedule(105, 15);
        assert!(!wave.settle_wave(first));
        assert!(wave.dirty && wave.due_now(120));
        assert!(wave.settle_wave(wave.wave));
        assert!(!wave.dirty);
    }

    #[test]
    fn finish_period_tracks_sent_skipped_and_gap_baseline() {
        let mut d = Delivery::default();
        d.finish_period("empty".into(), 100, true);
        assert_eq!(d.reports["empty"].completed_at(), 100);
        assert_eq!(d.last_report_at, 0);
        d.finish_period("real".into(), 101, false);
        assert_eq!(d.last_report_at, 101);
        let _ = ReportMark::default();
    }

    #[test]
    fn packed_ledger_rebuilds_from_live_packs_and_drops_bogus_marks() {
        let mut state = Delivery::default();
        state.packed_items.insert(
            "101".into(),
            PackedMark {
                at: 100,
                name: "旧名字".into(),
                mtime: 1,
                ..Default::default()
            },
        );
        state.packed_items.insert(
            "102".into(),
            PackedMark {
                at: 100,
                name: "已被误记的单份".into(),
                mtime: 1,
                ..Default::default()
            },
        );
        state.packed_items.insert(
            "legacy".into(),
            PackedMark {
                at: 90,
                ..Default::default()
            },
        );
        state.pending_pack.name = "unsent.pdf".into();
        state.pending_pack.sent = "sent.pdf".into();
        let item = |id: &str, mtime: i64| PackItemEntry {
            id: id.into(),
            name: format!("物产-门下装饰板-第1序-看板{id}-出库单PDO{id}.pdf"),
            kind: "board".into(),
            supplier: "物产".into(),
            suppliers: vec!["物产".into()],
            part: "门下装饰板".into(),
            board: format!("RLN{id}"),
            outbound: format!("PDO{id}"),
            mtime,
            size: 1234,
            ..Default::default()
        };
        let mut packs = BTreeMap::new();
        let mut sent = PackEntry::default();
        sent.at = 200;
        sent.items = vec![item("101", 777)];
        packs.insert("sent.pdf".into(), sent);
        let mut unsent = PackEntry::default();
        unsent.at = 210;
        unsent.items = vec![item("103", 888)];
        packs.insert("unsent.pdf".into(), unsent);
        let route = Subscription::default();
        let marks = packed_marks_from_packs(&state, &route, &packs);
        assert_eq!(marks["101"].mtime, 777);
        assert_eq!(marks["101"].at, 200);
        assert!(marks.contains_key("legacy"));
        assert!(!marks.contains_key("102"));
        assert!(!marks.contains_key("103"));
    }
}
