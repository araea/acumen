#![allow(dead_code)]
use crate::config::HostConfig;
use crate::crypto::TrustEnvelope;
use crate::db::Db;
use crate::event::InboundEvent;
use crate::gate::{TxnGate, TxnTicket};
use crate::index::Index;
use crate::instance::Instance;
use crate::matcher::Matcher;
use crate::pkg::InstalledState;
use crate::runtime::Supervisor;
use crate::satori::SatoriManager;
use crate::util::{now_secs, sha256_hex};
use acumen_auth::GrantStore;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

pub use acumen_auth::Grant;

#[derive(Debug, Clone)]
pub struct OutboundRecord {
    pub event_id: String,
    pub ts_ms: u64,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub kind: String,
    pub text: String,
    pub message_ids: Vec<String>,
    pub feature: String,
}

/// A short-lived host-owned route handle.  Plugins only see the opaque handle and conversation
/// kind.  Platform names, wire IDs, login selection, and adapter details stay in the host.
#[derive(Clone)]
struct RouteBinding {
    feature: String,
    worker_id: u64,
    generation: u64,
    issued_at_ms: u64,
    target: crate::receipts::Target,
}

pub struct App {
    pub instance: Instance,
    pub db: Arc<Db>,
    /// 只读库连接：Agent 数据库工具使用，SQLite OPEN_READONLY 从存储层保证不可写。
    pub db_readonly: Arc<Db>,
    pub search_readonly: Arc<Db>,
    pub config: RwLock<HostConfig>,
    pub state: RwLock<InstalledState>,
    pub index: RwLock<Arc<Index>>,
    pub trust: TrustEnvelope,
    pub grants: Arc<GrantStore>,
    pub outbound: Mutex<VecDeque<OutboundRecord>>,
    pub supervisor: Arc<Supervisor>,
    pub matcher: Arc<Matcher>,
    pub satori: Arc<SatoriManager>,
    /// 配置/插件变更串行化闸门（actor 票据，不持有锁跨 await）。
    pub txn: TxnGate,
    pub started_at: u64,
    pub host_sha256: String,
    pub shutdown: Arc<AtomicBool>,
    pub event_bus: Mutex<Option<acumen_bus::EventBus<InboundEvent>>>,
    pub config_sig: Mutex<(u64, u64)>,
    state_revision: AtomicU64,
    pub resources: Arc<acumen_media_core::ResourceStore>,
    pub outbox: Arc<acumen_outbox::OutboxStore>,
    pub echo: acumen_outbox::EchoHandle,
    pub metrics: Arc<crate::dispatch::Metrics>,
    pub observer: Arc<crate::dispatch::ObserverPool>,
    pub jobs: Arc<crate::jobs::JobRuntime>,
    pub search: Arc<acumen_history::SearchIndex>,
    pub events: Arc<crate::eventlog::EventLog>,
    pub logs: Arc<crate::logstore::LogStore>,
    routes: Mutex<HashMap<String, RouteBinding>>,
    pub max_workers: usize,
    pub idle_ttl_ms: u64,
}

/// 未显式设置 ACUMEN_MAX_WORKERS 时的进程预算：按已装包数给 2 倍、夹在 16–128，
/// 再按 /proc/meminfo 的 MemAvailable 收紧（每进程估 10 MiB，预留 96 MiB）。
pub fn default_worker_budget(packages: usize) -> usize {
    let base = (packages.saturating_mul(2)).clamp(16, 128);
    let avail_kb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("MemAvailable:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse::<u64>().ok())
        });
    match avail_kb {
        Some(kb) => {
            let usable_mb = kb / 1024;
            let mem_cap = ((usable_mb.saturating_sub(96)) / 10).max(8) as usize;
            base.min(mem_cap)
        }
        None => base,
    }
}

pub fn file_sig(path: &std::path::Path) -> (u64, u64) {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| {
            let mtime = m
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_millis() as u64;
            Some((mtime, m.len()))
        })
        .unwrap_or((0, 0))
}

impl App {
    pub fn new(instance: Instance) -> Result<Arc<Self>, String> {
        instance.init()?;
        let config_path = instance.config_path();
        if !config_path.exists() {
            HostConfig::default().save(&config_path)?;
        }
        let config = HostConfig::load(&config_path)?;
        let state = InstalledState::load(&instance)?;
        let db = Arc::new(Db::open(&instance.db_path())?);
        let trust = crate::trust::load_trust(&instance)?;
        let index = Arc::new(Index::build(&instance, &state, &config));
        let default_workers = default_worker_budget(state.packages.len());
        let max_workers = crate::util::env_var("ACUMEN_MAX_WORKERS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(default_workers);
        let idle_ttl = crate::util::env_var("ACUMEN_IDLE_TTL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(120_000u64);
        let metrics = crate::dispatch::Metrics::new();
        let observer = crate::dispatch::ObserverPool::from_env();
        let jobs = crate::jobs::JobRuntime::from_env();
        let search = acumen_history::SearchIndex::open_at(&instance.data_dir().join("search.db"))?;
        let db_readonly = Arc::new(Db::open_readonly(&instance.db_path())?);
        let search_readonly = Arc::new(Db::open_readonly(&instance.data_dir().join("search.db"))?);
        let supervisor =
            Supervisor::new(instance.logs_dir(), max_workers, idle_ttl, metrics.clone());
        let events = Arc::new(crate::eventlog::EventLog::new(&instance.logs_dir()));
        let logs = Arc::new(crate::logstore::LogStore::new(&instance.logs_dir()));
        let host_sha256 = std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| sha256_hex(&b))
            .unwrap_or_default();
        let sig = file_sig(&config_path);
        let state_sig = file_sig(&instance.state_dir().join("packages.json"));
        let logs_dir = instance.logs_dir();
        let satori = Arc::new(SatoriManager::with_log(Arc::new(move |line: String| {
            crate::runtime::append_log(&logs_dir, "host", &line);
        })));
        satori.configure_state(&instance.state_dir());
        let outbox = Arc::new(acumen_outbox::OutboxStore::new(db.clone()));
        let echo = acumen_outbox::EchoHandle::start(1024);
        let app = Arc::new(Self {
            instance: instance.clone(),
            db,
            db_readonly,
            search_readonly,
            config: RwLock::new(config),
            state: RwLock::new(state),
            index: RwLock::new(index),
            trust,
            grants: Arc::new(GrantStore::new()),
            outbound: Mutex::new(VecDeque::new()),
            supervisor,
            matcher: Arc::new(Matcher::new()),
            satori,
            txn: TxnGate::start(),
            started_at: now_secs() as u64,
            host_sha256,
            shutdown: Arc::new(AtomicBool::new(false)),
            event_bus: Mutex::new(None),
            config_sig: Mutex::new((sig.0 ^ state_sig.0, sig.1 ^ state_sig.1)),
            state_revision: AtomicU64::new(0),
            resources: Arc::new(acumen_media_core::ResourceStore::new(256, 64 * 1024 * 1024)),
            outbox,
            echo,
            metrics,
            observer,
            jobs,
            search,
            events,
            logs,
            routes: Mutex::new(HashMap::new()),
            max_workers,
            idle_ttl_ms: idle_ttl,
        });
        app.log_line(&format!(
            "dispatch budget: max_workers={} idle_ttl_ms={} packages={} observer_queue={} at {}",
            max_workers,
            idle_ttl,
            app.state
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .packages
                .len(),
            crate::util::env_var("ACUMEN_OBSERVE_QUEUE").unwrap_or_else(|_| "256".into()),
            crate::util::now_secs()
        ));
        app.supervisor.start_reaper();
        // 启动时把近期回执回填到回声去重 actor，重启后仍能识别回声与确认 unknown。
        let since = crate::util::now_secs() - 24 * 3600;
        for rec in app.outbox.recent_echo_candidates(since, 2048) {
            let echo = app.echo.clone();
            tokio::spawn(async move {
                echo.record(rec).await;
            });
        }
        Ok(app)
    }

    pub fn index(&self) -> Arc<Index> {
        self.index.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn create_grant(&self, grant: Grant) -> String {
        let token = crate::util::random_hex(16);
        self.grants.issue(grant, token.clone())
    }

    pub fn grant(&self, token: &str) -> Option<Grant> {
        self.grants.get(token)
    }

    pub fn revoke_grant(&self, token: &str) {
        self.grants.revoke(token);
    }

    pub fn revoke_all_grants(&self) {
        self.grants.revoke_all();
        self.routes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Issue a process-local route handle.  Handles expire quickly and are scoped to the plugin
    /// worker generation, so a stale plugin cannot replay a route after reload or cancellation.
    pub fn issue_route(
        &self,
        feature: &str,
        worker_id: u64,
        generation: u64,
        target: crate::receipts::Target,
    ) -> String {
        let handle = format!("r1_{}", crate::util::random_hex(18));
        let mut routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        let now = crate::util::now_ms();
        routes.retain(|_, value| now.saturating_sub(value.issued_at_ms) < 5 * 60 * 1000);
        if routes.len() >= 4096
            && let Some(oldest) = routes
                .iter()
                .min_by_key(|(_, value)| value.issued_at_ms)
                .map(|(key, _)| key.clone())
        {
            routes.remove(&oldest);
        }
        routes.insert(
            handle.clone(),
            RouteBinding {
                feature: feature.to_string(),
                worker_id,
                generation,
                issued_at_ms: now,
                target,
            },
        );
        handle
    }

    pub fn route_for_worker(
        &self,
        handle: &str,
        feature: &str,
        worker_id: u64,
        generation: u64,
    ) -> Option<crate::receipts::Target> {
        let mut routes = self.routes.lock().unwrap_or_else(|e| e.into_inner());
        let now = crate::util::now_ms();
        routes.retain(|_, value| now.saturating_sub(value.issued_at_ms) < 5 * 60 * 1000);
        let value = routes.get(handle)?;
        if value.feature == feature
            && value.worker_id == worker_id
            && value.generation == generation
        {
            Some(value.target.clone())
        } else {
            None
        }
    }

    pub fn record_outbound(&self, record: OutboundRecord) {
        let mut ring = self.outbound.lock().unwrap_or_else(|e| e.into_inner());
        ring.push_back(record);
        while ring.len() > 2000 {
            ring.pop_front();
        }
    }

    pub fn outbound_for_event(&self, event_id: &str) -> Vec<OutboundRecord> {
        let ring = self.outbound.lock().unwrap_or_else(|e| e.into_inner());
        ring.iter()
            .filter(|r| r.event_id == event_id)
            .cloned()
            .collect()
    }

    pub fn set_event_bus(&self, bus: acumen_bus::EventBus<InboundEvent>) {
        *self.event_bus.lock().unwrap_or_else(|e| e.into_inner()) = Some(bus);
    }

    pub fn submit_event(&self, event: InboundEvent) -> bool {
        let bus = self
            .event_bus
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match bus {
            Some(bus) => bus.try_submit(event),
            None => false,
        }
    }

    pub fn platform_catalog(&self) -> acumen_contract::PlatformCatalog {
        let mut catalog = self.satori.catalog();
        for conn in self.satori.connections() {
            if let Some(profile) = conn.platform_profile {
                catalog.register(profile);
            }
        }
        catalog
    }

    pub async fn rebuild_and_reconcile(
        self: &Arc<Self>,
        config: HostConfig,
        state: InstalledState,
    ) -> Result<(), String> {
        let new_index = Arc::new(Index::build(&self.instance, &state, &config));
        {
            *self.config.write().unwrap_or_else(|e| e.into_inner()) = config;
            *self.state.write().unwrap_or_else(|e| e.into_inner()) = state;
            *self.index.write().unwrap_or_else(|e| e.into_inner()) = new_index.clone();
            *self.config_sig.lock().unwrap_or_else(|e| e.into_inner()) =
                file_sig(&self.instance.config_path());
        }
        self.supervisor.reconcile(self, &new_index).await
    }

    pub async fn reload_from_disk(self: &Arc<Self>, force: bool) -> Result<bool, String> {
        let config_path = self.instance.config_path();
        let state_path = self.instance.state_dir().join("packages.json");
        let sig = file_sig(&config_path);
        let state_sig = file_sig(&state_path);
        {
            let current = *self.config_sig.lock().unwrap_or_else(|e| e.into_inner());
            if !force && current == (sig.0 ^ state_sig.0, sig.1 ^ state_sig.1) {
                return Ok(false);
            }
        }
        let _guard: TxnTicket = self.txn.enter().await;
        let config = HostConfig::load(&config_path)?;
        let state = InstalledState::load(&self.instance)?;
        let new_index = Arc::new(Index::build(&self.instance, &state, &config));
        {
            *self.config.write().unwrap_or_else(|e| e.into_inner()) = config;
            *self.state.write().unwrap_or_else(|e| e.into_inner()) = state;
            *self.index.write().unwrap_or_else(|e| e.into_inner()) = new_index.clone();
            *self.config_sig.lock().unwrap_or_else(|e| e.into_inner()) =
                (sig.0 ^ state_sig.0, sig.1 ^ state_sig.1);
        }
        self.supervisor.reconcile(self, &new_index).await?;
        Ok(true)
    }

    pub async fn persist_config(&self, cfg: &HostConfig) -> Result<(), String> {
        cfg.save(&self.instance.config_path())?;
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = cfg.clone();
        let csig = file_sig(&self.instance.config_path());
        let ssig = file_sig(&self.instance.state_dir().join("packages.json"));
        *self.config_sig.lock().unwrap_or_else(|e| e.into_inner()) =
            (csig.0 ^ ssig.0, csig.1 ^ ssig.1);
        Ok(())
    }

    pub fn log_line(&self, line: &str) {
        crate::runtime::append_log(&self.instance.logs_dir(), "host", line);
    }

    pub async fn install_package(
        self: &Arc<Self>,
        bytes: &[u8],
        source: &str,
        allow_downgrade: bool,
    ) -> Result<crate::pkg::InstallOutcome, String> {
        let _txn: TxnTicket = self.txn.enter().await;
        // 跨进程 flock 只保护纯同步磁盘临界区；进入 .await（worker 重启/热加载）前必须释放，
        // 否则 CLI 的阻塞 flock 会被整个 reconcile 期间卡住，造成跨进程锁车龙。
        let (outcome, cfg, state) = {
            let _file_lock = self.instance.lock()?;
            let mut cfg = HostConfig::load(&self.instance.config_path())?;
            let mut state = InstalledState::load(&self.instance)?;
            let outcome = crate::pkg::install_bytes(
                &self.instance,
                &mut state,
                &mut cfg,
                bytes,
                &self.trust,
                source,
                allow_downgrade,
            )?;
            if let Some(pkg) = state.packages.get(&outcome.id) {
                for feature in pkg.manifest.feature_ids() {
                    let _ = self.db.execute(
                        "INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = MAX(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER))",
                        &[crate::db::SqlVal::Text(format!("schema:{feature}")), crate::db::SqlVal::Text(pkg.manifest.state_schema.to_string())],
                    );
                }
            }
            (outcome, cfg, state)
        };
        self.rebuild_and_reconcile(cfg, state).await?;
        self.log_line(&format!(
            "installed {} {} ({})",
            outcome.id, outcome.version, source
        ));
        Ok(outcome)
    }

    /// 批量安装/更新插件：一次事务锁、一次文件锁、一次 reconcile，逐项返回结果。
    pub async fn install_packages_batch(
        self: &Arc<Self>,
        packages: &[(String, Vec<u8>)],
        allow_downgrade: bool,
    ) -> Result<Vec<Result<crate::pkg::InstallOutcome, String>>, String> {
        if packages.is_empty() {
            return Ok(Vec::new());
        }
        let _txn: TxnTicket = self.txn.enter().await;
        let (results, cfg, state) = {
            let _file_lock = self.instance.lock()?;
            let mut cfg = HostConfig::load(&self.instance.config_path())?;
            let mut state = InstalledState::load(&self.instance)?;
            let (results, _changed) = crate::pkg::install_batch_each(
                &self.instance,
                &mut state,
                &mut cfg,
                packages,
                &self.trust,
                allow_downgrade,
            )?;
            for outcome in results.iter().filter_map(|r| r.as_ref().ok()) {
                if let Some(pkg) = state.packages.get(&outcome.id) {
                    for feature in pkg.manifest.feature_ids() {
                        let _ = self.db.execute(
                            "INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = MAX(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER))",
                            &[
                                crate::db::SqlVal::Text(format!("schema:{feature}")),
                                crate::db::SqlVal::Text(pkg.manifest.state_schema.to_string()),
                            ],
                        );
                    }
                }
            }
            (results, cfg, state)
        };
        let changed = results.iter().any(|r| matches!(r, Ok(o) if o.changed));
        if changed {
            self.rebuild_and_reconcile(cfg, state).await?;
            for outcome in results
                .iter()
                .filter_map(|r| r.as_ref().ok())
                .filter(|o| o.changed)
            {
                self.log_line(&format!(
                    "installed {} {} (batch)",
                    outcome.id, outcome.version
                ));
            }
        }
        Ok(results)
    }

    pub async fn start_watcher(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last_error = String::new();
            loop {
                tokio::time::sleep(Duration::from_millis(150)).await;
                let Some(app) = weak.upgrade() else {
                    break;
                };
                if app.shutdown.load(Ordering::Relaxed) {
                    break;
                }
                match app.reload_from_disk(false).await {
                    Ok(_) => {
                        last_error.clear();
                    }
                    Err(error) => {
                        if last_error != error {
                            app.log_line(&format!(
                                "reload failed (keeping current index): {error}"
                            ));
                            last_error = error;
                        }
                    }
                }
            }
        });
    }
}

/// 合成写回 TOML 的最终表：未建模的历史键默认保留（避免普通保存丢失非 schema 键），
/// 但显式列入 `remove_keys` 的键必须真正删除，不能被旧值兜底加回。
/// 生成持久化表：只保留用户显式覆盖项（与 schema 默认值不同的字段）与未知扩展键；
/// 默认值继续由 manifest 提供，未来调整默认值无需迁移已落盘的旧默认。
pub(crate) fn compact_plugin_config(
    fields: &[acumen_proto::ConfigField],
    full: &serde_json::Value,
) -> serde_json::Value {
    let Some(obj) = full.as_object() else {
        return full.clone();
    };
    let schema: std::collections::HashMap<&str, &serde_json::Value> = fields
        .iter()
        .map(|f| (f.key.as_str(), &f.default))
        .collect();
    let mut out = serde_json::Map::new();
    for (k, v) in obj {
        if let Some(default) = schema.get(k.as_str()) {
            if !default.is_null() && v == *default {
                continue;
            }
            if v.is_null() {
                continue;
            }
        }
        out.insert(k.clone(), v.clone());
    }
    serde_json::Value::Object(out)
}

fn merge_plugin_json(
    existing: &serde_json::Value,
    incoming: &serde_json::Value,
) -> serde_json::Value {
    let Some(obj) = incoming.as_object() else {
        return existing.clone();
    };
    let mut out = existing.as_object().cloned().unwrap_or_default();
    for (key, value) in obj {
        let merged = merge_json_value(out.get(key), value, key);
        if let Some(slot) = merged {
            out.insert(key.clone(), slot);
        }
    }
    serde_json::Value::Object(out)
}

fn merge_json_value(
    existing: Option<&serde_json::Value>,
    incoming: &serde_json::Value,
    key: &str,
) -> Option<serde_json::Value> {
    if incoming.as_str() == Some("********") {
        return Some(existing.cloned().unwrap_or_else(|| {
            if acumen_proto::secret_like_key(key) {
                serde_json::json!("")
            } else {
                incoming.clone()
            }
        }));
    }
    match incoming {
        serde_json::Value::Object(map) => {
            let mut out = existing
                .and_then(|v| v.as_object())
                .cloned()
                .unwrap_or_default();
            for (k, v) in map {
                let merged = merge_json_value(out.get(k), v, k);
                if let Some(slot) = merged {
                    out.insert(k.clone(), slot);
                }
            }
            Some(serde_json::Value::Object(out))
        }
        serde_json::Value::Array(items) if items.iter().all(|it| !it.is_object()) => {
            // 基本类型数组（字符串/数字/布尔列表）直接整体替换：避免按索引合并导致删中间项错位或改错元素。
            let _ = items;
            Some(incoming.clone())
        }
        serde_json::Value::Array(items) => {
            let old_items = existing.and_then(|v| v.as_array());
            let mut out = Vec::with_capacity(items.len());
            for (idx, item) in items.iter().enumerate() {
                let matched = old_items.and_then(|old| {
                    let identity = item
                        .as_object()
                        .and_then(|o| o.get("id").or_else(|| o.get("name")));
                    if let Some(identity) = identity {
                        old.iter().find(|ev| {
                            ev.get("id") == Some(identity) || ev.get("name") == Some(identity)
                        })
                    } else {
                        old.get(idx)
                    }
                });
                out.push(merge_json_value(matched, item, "").unwrap_or(serde_json::Value::Null));
            }
            Some(serde_json::Value::Array(out))
        }
        serde_json::Value::Null => existing.cloned().or(Some(serde_json::Value::Null)),
        other => Some(other.clone()),
    }
}

/// 对象整体替换但保留 secret 占位解析：deleted subkeys 从结果中消失，"********" 仍取回原 secret。
fn merge_json_replace(
    existing: Option<&serde_json::Value>,
    incoming: &serde_json::Value,
    key: &str,
) -> Option<serde_json::Value> {
    if incoming.as_str() == Some("********") {
        return merge_json_value(existing, incoming, key);
    }
    match incoming {
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if let Some(slot) = merge_json_replace(existing.and_then(|e| e.get(k)), v, k) {
                    out.insert(k.clone(), slot);
                }
            }
            Some(serde_json::Value::Object(out))
        }
        _ => merge_json_value(existing, incoming, key),
    }
}

fn json_to_toml_value(value: &serde_json::Value) -> Option<toml::Value> {
    Some(match value {
        serde_json::Value::Null => return None,
        serde_json::Value::Bool(b) => toml::Value::Boolean(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                toml::Value::Integer(i)
            } else {
                toml::Value::Float(n.as_f64()?)
            }
        }
        serde_json::Value::String(s) => toml::Value::String(s.clone()),
        serde_json::Value::Array(items) => {
            toml::Value::Array(items.iter().filter_map(json_to_toml_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut table = toml::Table::new();
            for (k, v) in map {
                if let Some(t) = json_to_toml_value(v) {
                    table.insert(k.clone(), t);
                }
            }
            toml::Value::Table(table)
        }
    })
}

impl App {
    pub async fn uninstall_package(self: &Arc<Self>, id: &str) -> Result<String, String> {
        let _txn: TxnTicket = self.txn.enter().await;
        let (msg, cfg, state) = {
            let _file_lock = self.instance.lock()?;
            let mut cfg = HostConfig::load(&self.instance.config_path())?;
            let mut state = InstalledState::load(&self.instance)?;
            let msg = crate::pkg::uninstall(&self.instance, &mut state, &mut cfg, id)?;
            (msg, cfg, state)
        };
        self.rebuild_and_reconcile(cfg, state).await?;
        self.log_line(&format!("uninstalled {id} (data kept)"));
        Ok(msg)
    }

    /// 批量卸载插件：逐项保留失败信息，成功项共用一次 rebuild/reconcile。
    pub async fn uninstall_packages(
        self: &Arc<Self>,
        ids: &[String],
    ) -> Vec<(String, Result<String, String>)> {
        let mut unique: Vec<String> = Vec::new();
        for id in ids {
            let id = id.trim();
            if !id.is_empty() && !unique.iter().any(|x| x == id) {
                unique.push(id.to_string());
            }
        }
        if unique.is_empty() {
            return Vec::new();
        }
        let _txn: TxnTicket = self.txn.enter().await;
        let (results, cfg, state) = {
            let _file_lock = match self.instance.lock() {
                Ok(lock) => lock,
                Err(e) => return unique.into_iter().map(|id| (id, Err(e.clone()))).collect(),
            };
            let mut cfg = match HostConfig::load(&self.instance.config_path()) {
                Ok(v) => v,
                Err(e) => return unique.into_iter().map(|id| (id, Err(e.clone()))).collect(),
            };
            let mut state = match InstalledState::load(&self.instance) {
                Ok(v) => v,
                Err(e) => return unique.into_iter().map(|id| (id, Err(e.clone()))).collect(),
            };
            match crate::pkg::uninstall_batch(&self.instance, &mut state, &mut cfg, &unique) {
                Ok(batch) => (batch, cfg, state),
                Err(e) => return unique.into_iter().map(|id| (id, Err(e.clone()))).collect(),
            }
        };
        let any = results.iter().any(|(_, r)| r.is_ok());
        if any {
            if let Err(e) = self.rebuild_and_reconcile(cfg, state).await {
                return results
                    .into_iter()
                    .map(|(id, r)| match r {
                        Ok(_) => (id, Err(format!("卸载已完成但热加载失败：{e}"))),
                        Err(err) => (id, Err(err)),
                    })
                    .collect();
            }
            let removed: Vec<&str> = results
                .iter()
                .filter_map(|(id, r)| r.as_ref().ok().map(|_| id.as_str()))
                .collect();
            self.log_line(&format!(
                "uninstalled batch: {} (data kept)",
                removed.join(",")
            ));
        }
        results
    }

    pub async fn rollback_feature(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<crate::pkg::InstallOutcome, String> {
        let _txn: TxnTicket = self.txn.enter().await;
        let (outcome, cfg, state) = {
            let _file_lock = self.instance.lock()?;
            let mut state = InstalledState::load(&self.instance)?;
            let mut recorded = 0u32;
            if let Some(pkg) = state.packages.get(id) {
                for feature in pkg.manifest.feature_ids() {
                    let rows = self
                        .db
                        .query(
                            "SELECT value FROM meta WHERE key = ?",
                            &[crate::db::SqlVal::Text(format!("schema:{feature}"))],
                        )
                        .unwrap_or_default();
                    if let Some(v) = rows
                        .first()
                        .and_then(|r| r.first())
                        .map(|v| v.as_str().parse::<u32>().unwrap_or(0))
                    {
                        recorded = recorded.max(v);
                    }
                }
            }
            let outcome = crate::pkg::rollback_package(&self.instance, &mut state, id, recorded)?;
            let cfg = HostConfig::load(&self.instance.config_path())?;
            (outcome, cfg, state)
        };
        self.rebuild_and_reconcile(cfg, state).await?;
        self.log_line(&format!("rolled back {id} to {}", outcome.version));
        Ok(outcome)
    }

    pub async fn set_feature_enabled(
        self: &Arc<Self>,
        feature: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let _txn: TxnTicket = self.txn.enter().await;
        let (cfg, state) = {
            let _file_lock = self.instance.lock()?;
            let mut cfg = HostConfig::load(&self.instance.config_path())?;
            cfg.set_plugin_enabled(feature, enabled);
            cfg.save(&self.instance.config_path())?;
            let state = InstalledState::load(&self.instance)?;
            (cfg, state)
        };
        self.rebuild_and_reconcile(cfg, state).await
    }

    pub async fn update_plugin_config(
        self: &Arc<Self>,
        feature: &str,
        input: serde_json::Value,
    ) -> Result<acumen_proto::ConfigReport, String> {
        self.update_plugin_config_mode(feature, input, &[], &[])
            .await
    }

    /// 支持整体替换指定顶层键（mapEditor 删除子键不残留）与删除指定键（恢复 schema 默认值）。
    pub async fn update_plugin_config_mode(
        self: &Arc<Self>,
        feature: &str,
        input: serde_json::Value,
        replace_keys: &[String],
        remove_keys: &[String],
    ) -> Result<acumen_proto::ConfigReport, String> {
        let entry = self
            .index()
            .features
            .get(feature)
            .cloned()
            .ok_or_else(|| format!("feature {feature} is not installed"))?;
        let _txn: TxnTicket = self.txn.enter().await;
        let (report, cfg, state) = {
            let _file_lock = self.instance.lock()?;
            let mut cfg = HostConfig::load(&self.instance.config_path())?;
            let existing_table = cfg.plugin_table(feature);
            let existing = crate::index::toml_to_json(&toml::Value::Table(existing_table));
            // 先对既有配置做容错规范化，避免历史遗留的越界/失效值阻断本次保存。
            let normalized = acumen_proto::normalize_config(&entry.manifest.config, &existing);
            let base = normalized.config;
            let mut merged = merge_plugin_json(&base, &input);
            if let Some(m) = merged.as_object_mut() {
                for k in replace_keys {
                    if let Some(v) = input.get(k)
                        && let Some(slot) = merge_json_replace(base.get(k), v, k)
                    {
                        m.insert(k.clone(), slot);
                    }
                }
                for k in remove_keys {
                    m.remove(k);
                }
            }
            let mut report = acumen_proto::validate_config(&entry.manifest.config, &merged);
            report.warnings.extend(normalized.warnings.iter().cloned());
            if !report.ok {
                return Ok(report);
            }
            let _ = crate::configapi::backup_config(&self.instance, &format!("plugin-{feature}"));
            let saved = compact_plugin_config(&entry.manifest.config, &report.config);
            let Some(toml_value) = json_to_toml_value(&saved) else {
                return Err("配置无法写入 TOML".into());
            };
            let table = toml_value.as_table().cloned().unwrap_or_default();
            cfg.set_plugin_config(feature, table);
            cfg.save(&self.instance.config_path())?;
            let state = InstalledState::load(&self.instance)?;
            (report, cfg, state)
        };
        self.rebuild_and_reconcile(cfg, state).await?;
        self.log_line(&format!("config updated for {feature}"));
        Ok(report)
    }

    pub fn state_revision(&self) -> u64 {
        self.state_revision.load(Ordering::Relaxed)
    }

    pub async fn pin_package(&self, id: &str, pinned: bool) -> Result<(), String> {
        let _txn: TxnTicket = self.txn.enter().await;
        let _file_lock = self.instance.lock()?;
        let mut state = InstalledState::load(&self.instance)?;
        let Some(pkg) = state.packages.get_mut(id) else {
            return Err(format!("package {id} is not installed"));
        };
        pkg.pinned = pinned;
        state.save(&self.instance)?;
        *self.state.write().unwrap_or_else(|e| e.into_inner()) = state;
        self.state_revision.fetch_add(1, Ordering::Relaxed);
        self.log_line(&format!("package {id} pinned={pinned}"));
        Ok(())
    }
}

#[cfg(test)]
mod saved_table_tests {
    use super::compact_plugin_config;
    use acumen_proto::ConfigField;
    use serde_json::json;

    fn fields() -> Vec<ConfigField> {
        vec![
            ConfigField {
                key: "width".into(),
                kind: "int".into(),
                default: json!(480),
                ..Default::default()
            },
            ConfigField {
                key: "style".into(),
                kind: "enum".into(),
                default: json!("v167"),
                ..Default::default()
            },
            ConfigField {
                key: "targets".into(),
                kind: "list".into(),
                default: json!([]),
                ..Default::default()
            },
            ConfigField {
                key: "custom_required".into(),
                kind: "string".into(),
                default: serde_json::Value::Null,
                ..Default::default()
            },
        ]
    }

    #[test]
    fn compact_keeps_only_explicit_overrides_and_unknown_keys() {
        let full = json!({
            "width": 480,
            "style": "v167",
            "targets": [],
            "custom_required": "",
            "enabled": true,
            "legacy_extra": 7
        });
        let saved = compact_plugin_config(&fields(), &full);
        let obj = saved.as_object().unwrap();
        assert!(
            !obj.contains_key("width"),
            "default should not be persisted"
        );
        assert!(
            !obj.contains_key("style"),
            "default should not be persisted"
        );
        assert!(!obj.contains_key("targets"), "empty list equals default");
        assert_eq!(obj.get("custom_required"), Some(&json!("")));
        assert_eq!(obj.get("enabled"), Some(&json!(true)));
        assert_eq!(obj.get("legacy_extra"), Some(&json!(7)));
        let changed = compact_plugin_config(&fields(), &json!({"width": 640, "style": "mist"}));
        assert_eq!(changed.get("width"), Some(&json!(640)));
        assert_eq!(changed.get("style"), Some(&json!("mist")));
        let back = compact_plugin_config(&fields(), &json!({"width": 480, "style": "v167"}));
        assert!(back.as_object().unwrap().is_empty());
    }
}
