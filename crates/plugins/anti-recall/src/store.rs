use crate::model::{CacheEntry, Kept, normalize_id};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, OnceLock};

pub const CACHE_LIMIT: usize = 6000;

pub struct CacheStore {
    pub map: HashMap<String, Arc<CacheEntry>>,
    pub order: VecDeque<String>,
}

static CACHE: OnceLock<Mutex<CacheStore>> = OnceLock::new();
fn cache() -> &'static Mutex<CacheStore> {
    CACHE.get_or_init(|| Mutex::new(CacheStore { map: HashMap::new(), order: VecDeque::new() }))
}

pub fn conv_key(login_id: &str, channel_id: &str, message_id: &str) -> String {
    format!("{login_id}|{channel_id}|{message_id}")
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn insert_kept(kept: Kept, retention_minutes: i64) -> Option<Arc<CacheEntry>> {
    if kept.message_id.is_empty() { return None; }
    let now = crate::now_secs();
    let horizon = now - retention_minutes.clamp(1, 1440) * 60;
    // 入队即已超过保留期的消息不进缓存（避免时间乱序时旧消息挂在队尾被误命中）
    if kept.at < horizon { return None; }
    let key = conv_key(&kept.login_id, &kept.channel_id, &kept.message_id);
    let entry = Arc::new(CacheEntry {
        kept,
        forward: tokio::sync::OnceCell::new(),
        quote: tokio::sync::OnceCell::new(),
    });
    let mut c = lock_unpoison(cache());
    if c.map.insert(key.clone(), entry.clone()).is_none() {
        c.order.push_back(key);
    }
    while let Some(front_key) = c.order.front().cloned() {
        let expired = c.map.get(&front_key).map(|e| e.kept.at < horizon).unwrap_or(true);
        if expired {
            c.order.pop_front();
            c.map.remove(&front_key);
            continue;
        }
        break;
    }
    while c.map.len() > CACHE_LIMIT {
        if let Some(old) = c.order.pop_front() {
            c.map.remove(&old);
        } else {
            break;
        }
    }
    Some(entry)
}

pub fn get_entry_by_key(key: &str) -> Option<Arc<CacheEntry>> {
    lock_unpoison(cache()).map.get(key).cloned()
}

pub fn get_cached(login_id: &str, channel_id: &str, message_id: &str, retention_minutes: i64) -> Option<Arc<CacheEntry>> {
    let now = crate::now_secs();
    let horizon = now - retention_minutes.clamp(1, 1440) * 60;
    let key = conv_key(login_id, channel_id, message_id);
    let mut c = lock_unpoison(cache());
    let expired = match c.map.get(&key) {
        Some(e) if e.kept.at >= horizon => false,
        Some(_) => true,
        None => return None,
    };
    if expired {
        c.map.remove(&key);
        return None;
    }
    c.map.get(&key).cloned()
}

pub fn find_cached_message(login_id: &str, channel_id: &str, message_id: &str) -> Option<Kept> {
    if let Some(e) = lock_unpoison(cache()).map.get(&conv_key(login_id, channel_id, message_id)).cloned() {
        return Some(e.kept.clone());
    }
    // 平台回读或跨会话引用时放宽 channel 匹配（同一登录下消息号唯一）
    let c = lock_unpoison(cache());
    c.map.values().find(|e| e.kept.login_id == login_id && e.kept.message_id == message_id).map(|e| e.kept.clone())
}

pub struct BatchSlot {
    pub id: String,
    pub items: Vec<PendingItem>,
}

pub struct PendingItem {
    pub entry: Arc<CacheEntry>,
    pub operator: String,
    pub recalled_at: i64,
    pub forward_records: bool,
    pub include_media: bool,
}

static BATCHES: OnceLock<Mutex<HashMap<String, BatchSlot>>> = OnceLock::new();
pub fn batches() -> &'static Mutex<HashMap<String, BatchSlot>> {
    BATCHES.get_or_init(|| Mutex::new(HashMap::new()))
}

static SEEN_GROUPS: OnceLock<Mutex<HashMap<String, (String, i64, u64)>>> = OnceLock::new();
pub fn note_seen(group: &str, name: &str) {
    if group.trim().is_empty() { return; }
    let id = normalize_id(group);
    if id.is_empty() { return; }
    let now = crate::now_secs();
    let mut all = lock_unpoison(SEEN_GROUPS.get_or_init(|| Mutex::new(HashMap::new())));
    if all.len() >= 512 && !all.contains_key(&id) {
        all.retain(|_, v| now - v.1 < 86_400);
    }
    let entry = all.entry(id).or_insert((name.to_string(), now, 0));
    if !name.is_empty() { entry.0 = name.to_string(); }
    entry.1 = now;
    entry.2 = entry.2.saturating_add(1);
}

pub fn seen_group_list() -> Vec<Value> {
    let all = lock_unpoison(SEEN_GROUPS.get_or_init(|| Mutex::new(HashMap::new())));
    let mut rows: Vec<_> = all.iter().collect();
    rows.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    rows.into_iter().take(30).map(|(id, (name, at, count))| {
        json!({"group": id, "name": name, "last_seen": at, "count": count})
    }).collect()
}

#[derive(Default)]
pub struct Tally {
    pub forwarded: u64,
    pub missed: u64,
    pub batches: u64,
    pub last_at: i64,
    pub last_headline: String,
    pub last_error: String,
}

static TALLY: OnceLock<Mutex<Tally>> = OnceLock::new();
pub fn tally() -> std::sync::MutexGuard<'static, Tally> {
    lock_unpoison(TALLY.get_or_init(|| Mutex::new(Tally::default())))
}

static MEDIA_SLOTS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::OnceCell<Option<String>>>>>> = OnceLock::new();
pub fn media_slot(key: &str) -> Arc<tokio::sync::OnceCell<Option<String>>> {
    let mut all = lock_unpoison(MEDIA_SLOTS.get_or_init(|| Mutex::new(HashMap::new())));
    if all.len() > 20_000 { all.retain(|_, c| c.initialized()); }
    all.entry(key.to_string()).or_insert_with(|| Arc::new(tokio::sync::OnceCell::new())).clone()
}

static UPLOADED: OnceLock<Mutex<HashMap<String, (String, i64)>>> = OnceLock::new();
pub fn cached_upload(rel_path: &str) -> Option<String> {
    let all = lock_unpoison(UPLOADED.get_or_init(|| Mutex::new(HashMap::new())));
    all.get(rel_path).and_then(|(url, at)| {
        if crate::now_secs() - at < 600 { Some(url.clone()) } else { None }
    })
}

pub fn remember_upload(rel_path: &str, url: &str) {
    let mut all = lock_unpoison(UPLOADED.get_or_init(|| Mutex::new(HashMap::new())));
    if all.len() > 2000 {
        let cutoff = crate::now_secs() - 600;
        all.retain(|_, v| v.1 >= cutoff);
    }
    all.insert(rel_path.to_string(), (url.to_string(), crate::now_secs()));
}

pub static PENDING_PREFETCH: AtomicUsize = AtomicUsize::new(0);
pub const MAX_PENDING_PREFETCH: usize = 24;
