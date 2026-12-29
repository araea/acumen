#![allow(clippy::too_many_arguments, dead_code)]
use crate::app::App;
use crate::dispatch::Metrics;
use acumen_proto::{
    Frame, MAX_FRAME_BYTES, MAX_QUEUE_BYTES, Manifest, PROTOCOL_MIN, ProtoError, decode_frame,
    encode_frame,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};

pub struct Worker {
    pub worker_id: u64,
    pub feature: String,
    pub package_id: String,
    pub version: String,
    pub generation: u64,
    pub pid: u32,
    pub manifest: Arc<Manifest>,
    pub config: Arc<RwLock<Value>>,
    pub tx: mpsc::Sender<Vec<u8>>,
    pub pending: Mutex<HashMap<u64, PendingHostCall>>,
    pub next_id: AtomicU64,
    pub alive: Arc<AtomicBool>,
    pub queued_bytes: Arc<AtomicUsize>,
    pub last_used: AtomicU64,
    pub started_at: u64,
    pub child: Mutex<Option<Child>>,
    pub inflight: AtomicU64,
    pub revoked: AtomicBool,
    pub dir: PathBuf,
    pub calls: AtomicU64,
    pub start_reason: String,
    pub started_ms: u64,
    pub capabilities: RwLock<Vec<String>>,
}

pub struct PendingHostCall {
    pub tx: oneshot::Sender<Result<Value, ProtoError>>,
    pub deadline: Instant,
    pub cancelled: Arc<AtomicBool>,
}

impl Worker {
    pub async fn write_frame(&self, frame: &Frame) -> Result<(), ProtoError> {
        let bytes = encode_frame(frame).map_err(|e| ProtoError::new("encode", e.to_string()))?;
        let len = bytes.len();
        let queued = self.queued_bytes.fetch_add(len, Ordering::Relaxed) + len;
        if queued > MAX_QUEUE_BYTES {
            self.queued_bytes.fetch_sub(len, Ordering::Relaxed);
            return Err(ProtoError::retryable("backpressure", "plugin queue full"));
        }
        if self.tx.send(bytes).await.is_err() {
            self.queued_bytes.fetch_sub(len, Ordering::Relaxed);
            return Err(ProtoError::new("closed", "plugin process closed"));
        }
        Ok(())
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        self.call_tracked(method, params, timeout_ms, None).await
    }

    pub async fn call_tracked(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
        rpc_slot: Option<Arc<AtomicU64>>,
    ) -> Result<Value, ProtoError> {
        if !self.alive.load(Ordering::Relaxed) {
            return Err(ProtoError::new("dead", "plugin process is not running"));
        }
        self.calls.fetch_add(1, Ordering::Relaxed);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Some(slot) = &rpc_slot {
            slot.store(id, Ordering::SeqCst);
        }
        let (tx, rx) = oneshot::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                id,
                PendingHostCall {
                    tx,
                    deadline: Instant::now() + Duration::from_millis(timeout_ms),
                    cancelled: cancelled.clone(),
                },
            );
        self.inflight.fetch_add(1, Ordering::Relaxed);
        self.last_used
            .store(crate::util::now_ms(), Ordering::Relaxed);
        let frame = Frame::Request {
            id,
            method: method.to_string(),
            params,
            deadline_ms: timeout_ms,
        };
        if let Err(error) = self.write_frame(&frame).await {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            self.inflight.fetch_sub(1, Ordering::Relaxed);
            return Err(error);
        }
        let result = tokio::time::timeout(Duration::from_millis(timeout_ms + 250), rx).await;
        self.inflight.fetch_sub(1, Ordering::Relaxed);
        match result {
            Ok(Ok(value)) => value,
            Ok(Err(_)) => Err(ProtoError::new("closed", "plugin response dropped")),
            Err(_) => {
                cancelled.store(true, Ordering::Relaxed);
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                let _ = self
                    .write_frame(&Frame::Cancel {
                        id,
                        reason: Some("timeout".into()),
                    })
                    .await;
                Err(ProtoError::retryable("timeout", "plugin call timed out"))
            }
        }
    }

    /// 主动取消一个在途 RPC：立即移除等待并通知插件取消（任务取消/超时使用）。
    pub fn cancel_rpc(&self, id: u64, reason: &str) {
        if let Some(p) = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id)
        {
            p.cancelled.store(true, Ordering::Relaxed);
            let _ =
                p.tx.send(Err(ProtoError::new("cancelled", reason.to_string())));
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let frame = Frame::Cancel {
                id,
                reason: Some(reason.to_string()),
            };
            let tx = self.tx.clone();
            handle.spawn(async move {
                if let Ok(bytes) = encode_frame(&frame) {
                    let _ = tx.send(bytes).await;
                }
            });
        }
    }
}

fn spawn_service_request(
    app: Arc<App>,
    worker: Arc<Worker>,
    id: u64,
    method: String,
    params: Value,
    deadline_ms: u64,
    log_dir: PathBuf,
    feature: String,
) {
    tokio::spawn(async move {
        let result =
            crate::services::handle_plugin_request(&app, &worker, &method, params, deadline_ms)
                .await;
        if let Err(error) = &result {
            append_log(
                &log_dir,
                &feature,
                &format!("service {method} failed: {error}"),
            );
        }
        let frame = match result {
            Ok(value) => Frame::response_ok(id, value),
            Err(error) => Frame::response_err(id, error),
        };
        let _ = worker.write_frame(&frame).await;
    });
}

async fn read_frame_from<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Frame, String> {
    let mut head = [0u8; 4];
    reader
        .read_exact(&mut head)
        .await
        .map_err(|e| format!("read frame head: {e}"))?;
    let len = u32::from_be_bytes(head) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(format!("plugin frame too large: {len}"));
    }
    let mut body = vec![0u8; len];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("read frame body: {e}"))?;
    decode_frame(&body).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Default)]
struct CrashState {
    failures: u32,
    backoff_until: u64,
    last_error: String,
    last_exit: u64,
}

pub struct Supervisor {
    workers: Mutex<HashMap<String, Arc<Worker>>>,
    next_worker_id: AtomicU64,
    next_generation: AtomicU64,
    crash: Mutex<HashMap<String, CrashState>>,
    max_workers: usize,
    idle_ttl_ms: u64,
    pub log_dir: PathBuf,
    metrics: Arc<Metrics>,
    spawn_gate: crate::gate::KeyedGate,
    capacity: std::sync::Mutex<()>,
    starting: AtomicUsize,
    /// 在途的 job_finished 收尾回调数；禁用/换代/卸载排空旧 worker 前等它们全部完成。
    hooks_inflight: AtomicUsize,
    retiring: Mutex<HashMap<u64, Arc<Worker>>>,
}

impl Supervisor {
    pub fn new(
        log_dir: PathBuf,
        max_workers: usize,
        idle_ttl_ms: u64,
        metrics: Arc<Metrics>,
    ) -> Arc<Self> {
        Arc::new(Self {
            workers: Mutex::new(HashMap::new()),
            next_worker_id: AtomicU64::new(1),
            next_generation: AtomicU64::new(1),
            crash: Mutex::new(HashMap::new()),
            max_workers: max_workers.max(1),
            idle_ttl_ms,
            log_dir,
            metrics,
            spawn_gate: crate::gate::KeyedGate::start(),
            capacity: std::sync::Mutex::new(()),
            starting: AtomicUsize::new(0),
            hooks_inflight: AtomicUsize::new(0),
            retiring: Mutex::new(HashMap::new()),
        })
    }

    pub fn hook_begin(&self) {
        self.hooks_inflight.fetch_add(1, Ordering::SeqCst);
    }

    pub fn hook_end(&self) {
        self.hooks_inflight.fetch_sub(1, Ordering::SeqCst);
    }

    async fn wait_hooks(&self, timeout_ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        while self.hooks_inflight.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    pub fn max_workers(&self) -> usize {
        self.max_workers
    }

    pub fn idle_ttl_ms(&self) -> u64 {
        self.idle_ttl_ms
    }

    pub fn live_count(&self) -> usize {
        self.workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|w| w.alive.load(Ordering::Relaxed) && !w.revoked.load(Ordering::Relaxed))
            .count()
    }

    fn live_worker(&self, feature: &str) -> Option<Arc<Worker>> {
        let worker = self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(feature)
            .cloned()?;
        if worker.alive.load(Ordering::Relaxed) && !worker.revoked.load(Ordering::Relaxed) {
            Some(worker)
        } else {
            None
        }
    }

    /// 供任务终态收尾回调使用的 worker：优先当前路由中的存活 worker，其次正在排空/换代的旧代。
    pub fn worker_for_feature(&self, feature: &str) -> Option<Arc<Worker>> {
        if let Some(worker) = self.live_worker(feature) {
            return Some(worker);
        }
        self.retiring
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .find(|w| {
                w.feature == feature
                    && w.alive.load(Ordering::Relaxed)
                    && !w.revoked.load(Ordering::Relaxed)
            })
            .cloned()
    }

    pub fn is_active(&self, feature: &str, worker_id: u64) -> bool {
        {
            let map = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(w) = map.get(feature)
                && w.worker_id == worker_id
            {
                return w.alive.load(Ordering::Relaxed) && !w.revoked.load(Ordering::Relaxed);
            }
        }
        // 已退出路由但仍存活排空的旧代：允许其在途 RPC 完成回执/发送等宿主调用。
        let retiring = self.retiring.lock().unwrap_or_else(|e| e.into_inner());
        retiring.get(&worker_id).is_some_and(|w| {
            w.feature == feature
                && w.alive.load(Ordering::Relaxed)
                && !w.revoked.load(Ordering::Relaxed)
        })
    }

    pub fn begin_drain(&self, worker: &Arc<Worker>) {
        self.retiring
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(worker.worker_id, worker.clone());
    }

    pub fn snapshot(&self) -> Vec<Value> {
        let map = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        map.values().map(|w| json!({
            "feature": w.feature, "worker_id": w.worker_id, "pid": w.pid,
            "version": w.version, "generation": w.generation,
            "alive": w.alive.load(Ordering::Relaxed), "inflight": w.inflight.load(Ordering::Relaxed),
            "calls": w.calls.load(Ordering::Relaxed), "start_reason": w.start_reason,
            "started_ms": w.started_ms, "last_used_ms": w.last_used.load(Ordering::Relaxed),
        })).collect()
    }

    pub fn status_for(&self, feature: &str) -> Value {
        let map = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        match map.get(feature) {
            Some(w) => {
                json!({"running": w.alive.load(Ordering::Relaxed), "pid": w.pid, "version": w.version, "generation": w.generation})
            }
            None => json!({"running": false}),
        }
    }
}

pub fn append_log(dir: &std::path::Path, feature: &str, line: &str) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join(format!("plugin-{feature}.log"));
    if let Ok(meta) = std::fs::metadata(&path)
        && meta.len() > 2 * 1024 * 1024
    {
        let _ = std::fs::rename(&path, dir.join(format!("plugin-{feature}.log.1")));
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let _ = writeln!(file, "{} {}", crate::util::now_secs(), line);
    }
}

impl Supervisor {
    /// 启动/握手/自检/init 失败也纳入 worker_errors 与退避，便于 doctor 与控制台诊断。
    pub fn note_failure(&self, feature: &str, reason: &str) {
        let now = crate::util::now_secs() as u64;
        let mut crash = self.crash.lock().unwrap_or_else(|e| e.into_inner());
        let state = crash.entry(feature.to_string()).or_default();
        state.failures = state.failures.saturating_add(1);
        state.last_error = reason.to_string();
        state.last_exit = now;
        state.backoff_until = crate::util::now_ms()
            + (500u64.saturating_mul(1u64 << state.failures.min(4))).min(15_000);
        append_log(
            &self.log_dir,
            feature,
            &format!("worker start failed: {reason}"),
        );
    }

    pub fn note_exit(&self, feature: &str, worker_id: u64, started_at: u64, reason: &str) {
        let mut map = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(feature).is_some_and(|w| w.worker_id == worker_id) {
            map.remove(feature);
        }
        drop(map);
        let now = crate::util::now_secs() as u64;
        let mut crash = self.crash.lock().unwrap_or_else(|e| e.into_inner());
        let state = crash.entry(feature.to_string()).or_default();
        state.last_error = reason.to_string();
        state.last_exit = now;
        if now.saturating_sub(started_at) < 10 {
            state.failures = state.failures.saturating_add(1);
            let backoff = (500u64.saturating_mul(1u64 << state.failures.min(6))).min(30_000);
            state.backoff_until = crate::util::now_ms() + backoff;
        } else {
            state.failures = 1;
            state.backoff_until = crate::util::now_ms() + 500;
        }
        let line = format!("worker {worker_id} exited: {reason}");
        append_log(&self.log_dir, feature, &line);
    }

    pub async fn stop_worker(&self, worker: &Arc<Worker>, graceful: bool) {
        worker.revoked.store(true, Ordering::Relaxed);
        if graceful && worker.alive.load(Ordering::Relaxed) {
            let _ = tokio::time::timeout(
                Duration::from_millis(900),
                worker.call("shutdown", json!({}), 700),
            )
            .await;
        }
        worker.alive.store(false, Ordering::Relaxed);
        let child = {
            worker
                .child
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
        };
        if let Some(mut child) = child {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        }
        let pending: Vec<PendingHostCall> = worker
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, p)| p)
            .collect();
        for call in pending {
            let _ = call
                .tx
                .send(Err(ProtoError::new("shutdown", "worker stopped")));
        }
    }

    /// 等待在途 RPC 完成再停进程（超时兜底），用于热替换/禁用/回滚，避免杀在途任务。
    pub async fn drain_and_stop(&self, worker: Arc<Worker>, reason: &str, timeout_ms: u64) {
        // 先让任务终态收尾回调（例如撤销触发消息上的「正在处理」表情）在旧 worker 上跑完。
        self.wait_hooks(8_000).await;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let initial = worker.inflight.load(Ordering::Relaxed);
        if initial > 0 {
            append_log(
                &self.log_dir,
                &worker.feature,
                &format!(
                    "draining worker {} pid={} reason={} inflight={initial}",
                    worker.worker_id, worker.pid, reason
                ),
            );
        }
        while worker.alive.load(Ordering::Relaxed)
            && worker.inflight.load(Ordering::Relaxed) > 0
            && Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let left = worker.inflight.load(Ordering::Relaxed);
        if initial > 0 {
            append_log(
                &self.log_dir,
                &worker.feature,
                &format!(
                    "drain finished worker {} reason={} remaining={left}",
                    worker.worker_id, reason
                ),
            );
        }
        if left > 0 {
            append_log(
                &self.log_dir,
                &worker.feature,
                &format!(
                    "drain timeout for worker {} reason={} inflight={left}",
                    worker.worker_id, reason
                ),
            );
        }
        self.retiring
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&worker.worker_id);
        self.stop_worker(&worker, true).await;
    }

    pub fn start_reaper(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Some(sup) = weak.upgrade() else {
                    break;
                };
                let now = crate::util::now_ms();
                let idle: Vec<Arc<Worker>> = sup
                    .workers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .values()
                    .filter(|w| {
                        w.alive.load(Ordering::Relaxed)
                            && w.inflight.load(Ordering::Relaxed) == 0
                            && now.saturating_sub(w.last_used.load(Ordering::Relaxed))
                                > sup.idle_ttl_ms
                    })
                    .cloned()
                    .collect();
                for worker in idle {
                    sup.workers
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&worker.feature);
                    let idle_ms = now.saturating_sub(worker.last_used.load(Ordering::Relaxed));
                    let line = format!(
                        "reaping idle worker {} pid={} reason=idle_ttl idle_ms={} ttl_ms={}",
                        worker.worker_id, worker.pid, idle_ms, sup.idle_ttl_ms
                    );
                    append_log(&sup.log_dir, &worker.feature, &line);
                    sup.metrics.note_eviction(&worker.feature);
                    sup.stop_worker(&worker, true).await;
                }
            }
        });
    }
}

impl Supervisor {
    async fn spawn_inner(
        self: &Arc<Self>,
        app: &Arc<App>,
        feature: &str,
        reason: &str,
    ) -> Result<Arc<Worker>, ProtoError> {
        let spawn_started = Instant::now();
        let entry = app.index().features.get(feature).cloned().ok_or_else(|| {
            ProtoError::new(
                "not_installed",
                format!("feature {feature} is not installed"),
            )
        })?;
        if !entry.enabled {
            return Err(ProtoError::new(
                "disabled",
                format!("feature {feature} is disabled"),
            ));
        }
        let manifest = entry.manifest.clone();
        let binary = entry.dir.join(&manifest.entry);
        let decl = manifest
            .files
            .iter()
            .find(|f| f.path == manifest.entry)
            .ok_or_else(|| ProtoError::new("bad_package", "entry missing from manifest"))?;
        let data = std::fs::read(&binary)
            .map_err(|e| ProtoError::new("io", format!("read entry: {e}")))?;
        if crate::util::sha256_hex(&data) != decl.sha256 {
            return Err(ProtoError::new(
                "tampered",
                "plugin binary digest does not match manifest",
            ));
        }
        let worker_id = self.next_worker_id.fetch_add(1, Ordering::Relaxed);
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let data_dir = app.instance.plugin_data_dir(feature);
        let _ = std::fs::create_dir_all(&data_dir);
        let _ = std::fs::create_dir_all(&self.log_dir);
        let mut cmd = Command::new(&binary);
        cmd.current_dir(&data_dir)
            .env("ACUMEN_INSTANCE", app.instance.root.clone())
            .env("ACUMEN_FEATURE", feature)
            .env("ACUMEN_GENERATION", generation.to_string())
            .env("ACUMEN_PACKAGE_DIR", entry.dir.clone())
            .env("ACUMEN_PACKAGE_ID", entry.package_id.clone())
            .env("ACUMEN_PACKAGE_VERSION", entry.version.clone())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(false);
        #[cfg(unix)]
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| ProtoError::new("spawn", format!("spawn {}: {e}", binary.display())))?;
        let pid = child.id().unwrap_or(0);
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| ProtoError::new("spawn", "no stdin"))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| ProtoError::new("spawn", "no stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| ProtoError::new("spawn", "no stderr"))?;
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64);
        let queued_bytes = Arc::new(AtomicUsize::new(0));
        let queued_writer = queued_bytes.clone();
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(bytes) = rx.recv().await {
                let len = bytes.len();
                if stdin.write_all(&bytes).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
                let _ = queued_writer.try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                    Some(current.saturating_sub(len))
                });
            }
            let _ = stdin.shutdown().await;
        });
        let log_dir = self.log_dir.clone();
        let feature_owned = feature.to_string();
        tokio::spawn(async move {
            let mut stderr = stderr;
            let mut buf = [0u8; 2048];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let text = String::from_utf8_lossy(&buf[..n]).trim().to_string();
                        if !text.is_empty() {
                            append_log(&log_dir, &feature_owned, &format!("stderr: {text}"));
                        }
                    }
                }
            }
        });
        let alive = Arc::new(AtomicBool::new(true));
        let worker = Arc::new(Worker {
            worker_id,
            feature: feature.to_string(),
            package_id: entry.package_id.clone(),
            version: entry.version.clone(),
            generation,
            pid,
            manifest: manifest.clone(),
            config: Arc::new(RwLock::new(entry.config.clone())),
            tx,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            alive: alive.clone(),
            queued_bytes,
            last_used: AtomicU64::new(crate::util::now_ms()),
            started_at: crate::util::now_secs() as u64,
            child: Mutex::new(Some(child)),
            inflight: AtomicU64::new(0),
            revoked: AtomicBool::new(false),
            dir: entry.dir.clone(),
            calls: AtomicU64::new(0),
            start_reason: reason.to_string(),
            started_ms: crate::util::now_ms(),
            capabilities: RwLock::new(Vec::new()),
        });
        let hello = Frame::Hello {
            protocol: PROTOCOL_MIN,
            host_version: env!("CARGO_PKG_VERSION").to_string(),
            plugin_id: manifest.id.clone(),
            plugin_version: manifest.version.clone(),
            generation,
            permissions: manifest.permissions.clone(),
            config: entry.config.clone(),
            instance: json!({"root": app.instance.root, "feature": feature, "data_dir": data_dir, "package_dir": entry.dir, "dev": app.instance.dev, "instance_id": app.instance.instance_id(), "prefixes": app.config.read().unwrap_or_else(|e| e.into_inner()).command_prefix.clone()}),
            max_frame: MAX_FRAME_BYTES as u32,
            host_protocol_max: acumen_proto::PROTOCOL_MAX,
        };
        if let Err(error) = worker.write_frame(&hello).await {
            self.stop_worker(&worker, false).await;
            return Err(error);
        }
        let ready = match tokio::time::timeout(Duration::from_secs(8), read_frame_from(&mut stdout))
            .await
        {
            Ok(Ok(frame)) => frame,
            Ok(Err(e)) => {
                self.stop_worker(&worker, false).await;
                return Err(ProtoError::new("handshake", e));
            }
            Err(_) => {
                self.stop_worker(&worker, false).await;
                return Err(ProtoError::new("handshake", "plugin ready timeout"));
            }
        };
        match ready {
            Frame::Ready {
                protocol,
                plugin_id,
                plugin_version,
                config_ok,
                config_error,
                capabilities,
                ..
            } => {
                let version_ok = plugin_version == manifest.version
                    || acumen_proto::Semver::parse(&plugin_version)
                        == acumen_proto::Semver::parse(&manifest.version);
                if !(PROTOCOL_MIN..=acumen_proto::PROTOCOL_MAX).contains(&protocol)
                    || protocol < manifest.protocol.min
                    || protocol > manifest.protocol.max
                    || plugin_id != manifest.id
                    || !version_ok
                    || !config_ok
                {
                    self.stop_worker(&worker, false).await;
                    return Err(ProtoError::new(
                        "handshake",
                        format!(
                            "bad ready: protocol={protocol} id={plugin_id} version={plugin_version} config_ok={config_ok} err={config_error:?}"
                        ),
                    ));
                }
                *worker
                    .capabilities
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = capabilities;
            }
            other => {
                self.stop_worker(&worker, false).await;
                return Err(ProtoError::new(
                    "handshake",
                    format!("expected ready, got {other:?}"),
                ));
            }
        }
        let worker_r = worker.clone();
        let app_r = app.clone();
        let sup_r = self.clone();
        let feature_r = feature.to_string();
        let log_r = self.log_dir.clone();
        tokio::spawn(async move {
            let mut stdout = stdout;
            let reason;
            loop {
                match read_frame_from(&mut stdout).await {
                    Ok(Frame::Response {
                        id,
                        ok,
                        result,
                        error,
                    }) => {
                        if let Some(p) = worker_r
                            .pending
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&id)
                        {
                            let value = if ok {
                                Ok(result.unwrap_or(Value::Null))
                            } else {
                                Err(error
                                    .unwrap_or_else(|| ProtoError::new("error", "plugin error")))
                            };
                            let _ = p.tx.send(value);
                        }
                    }
                    Ok(Frame::Request {
                        id,
                        method,
                        params,
                        deadline_ms,
                    }) => {
                        spawn_service_request(
                            app_r.clone(),
                            worker_r.clone(),
                            id,
                            method,
                            params,
                            deadline_ms,
                            log_r.clone(),
                            feature_r.clone(),
                        );
                    }
                    Ok(Frame::Log { level, message }) => {
                        append_log(&log_r, &feature_r, &format!("{level}: {message}"));
                    }
                    Ok(Frame::Cancel { id, .. }) => {
                        if let Some(p) = worker_r
                            .pending
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&id)
                        {
                            p.cancelled.store(true, Ordering::Relaxed);
                            let _ =
                                p.tx.send(Err(ProtoError::new("cancelled", "cancelled by plugin")));
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        reason = e;
                        break;
                    }
                }
            }
            worker_r.alive.store(false, Ordering::Relaxed);
            let pending: Vec<PendingHostCall> = worker_r
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain()
                .map(|(_, p)| p)
                .collect();
            for call in pending {
                let _ = call
                    .tx
                    .send(Err(ProtoError::new("exited", "plugin process exited")));
            }
            let child = {
                worker_r
                    .child
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
            };
            if let Some(mut child) = child {
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
            if worker_r.revoked.load(Ordering::Relaxed) {
                // 正常回收/换代/禁用/停止：不计入崩溃退避与 worker_errors
                append_log(
                    &sup_r.log_dir,
                    &worker_r.feature,
                    &format!("worker {} stopped ({reason})", worker_r.worker_id),
                );
            } else {
                sup_r.note_exit(
                    &worker_r.feature,
                    worker_r.worker_id,
                    worker_r.started_at,
                    &reason,
                );
            }
        });
        match worker.call("self_test", json!({}), 3000).await {
            Ok(value) if value.get("ok").and_then(Value::as_bool) == Some(true) => {}
            Ok(value) => {
                self.stop_worker(&worker, false).await;
                return Err(ProtoError::new(
                    "selftest",
                    format!("self_test failed: {value}"),
                ));
            }
            Err(error) => {
                self.stop_worker(&worker, false).await;
                return Err(ProtoError::new(
                    "selftest",
                    format!("self_test error: {error}"),
                ));
            }
        }
        self.crash
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(feature);
        let previous = {
            let mut map = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            let prev = map.get(feature).cloned();
            map.insert(feature.to_string(), worker.clone());
            prev
        };
        let init = init_worker(app, &worker).await;
        if let Err(error) = init {
            if let Some(prev) = previous {
                self.workers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(feature.to_string(), prev);
            } else {
                self.workers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(feature);
            }
            self.stop_worker(&worker, false).await;
            return Err(ProtoError::new(
                "init",
                format!("plugin init failed: {error}"),
            ));
        }
        self.metrics.note_wake(feature);
        append_log(
            &self.log_dir,
            feature,
            &format!(
                "started worker {} pid={} version={} generation={} reason={} in {} ms",
                worker.worker_id,
                worker.pid,
                worker.version,
                worker.generation,
                reason,
                spawn_started.elapsed().as_millis()
            ),
        );
        Ok(worker)
    }

    pub async fn ensure(
        self: &Arc<Self>,
        app: &Arc<App>,
        feature: &str,
    ) -> Result<Arc<Worker>, ProtoError> {
        self.ensure_with_reason(app, feature, "demand", true).await
    }

    /// 单飞冷启动：同名功能的并发 ensure/预热/换代在同一把功能闸上合并，只拉起一个进程。
    pub async fn ensure_with_reason(
        self: &Arc<Self>,
        app: &Arc<App>,
        feature: &str,
        reason: &str,
        allow_evict: bool,
    ) -> Result<Arc<Worker>, ProtoError> {
        if let Some(worker) = self.live_worker(feature) {
            return Ok(worker);
        }
        let _ticket = self.spawn_gate.acquire_many(&[feature.to_string()]).await;
        if let Some(worker) = self.live_worker(feature) {
            return Ok(worker);
        }
        let now = crate::util::now_ms();
        let backoff = {
            let crash = self.crash.lock().unwrap_or_else(|e| e.into_inner());
            crash.get(feature).and_then(|s| {
                if s.backoff_until > now {
                    Some((s.backoff_until - now, s.last_error.clone()))
                } else {
                    None
                }
            })
        };
        if let Some((wait, last_error)) = backoff {
            if wait <= 2500 {
                tokio::time::sleep(Duration::from_millis(wait)).await;
            } else {
                return Err(ProtoError::retryable(
                    "backoff",
                    format!("worker unavailable: {last_error}"),
                ));
            }
        }
        let stale = self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(feature);
        if let Some(stale) = stale
            && stale.alive.load(Ordering::Relaxed)
        {
            self.stop_worker(&stale, false).await;
        }
        let result = self.spawn_budgeted(app, feature, reason, allow_evict).await;
        if let Err(error) = &result
            && !matches!(
                error.code.as_str(),
                "overloaded" | "disabled" | "not_installed"
            )
        {
            self.note_failure(feature, &error.to_string());
        }
        result
    }

    async fn spawn_budgeted(
        self: &Arc<Self>,
        app: &Arc<App>,
        feature: &str,
        reason: &str,
        allow_evict: bool,
    ) -> Result<Arc<Worker>, ProtoError> {
        let victim = {
            let _cap = self.capacity.lock().unwrap_or_else(|e| e.into_inner());
            let active = self
                .workers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .filter(|w| w.alive.load(Ordering::Relaxed) && !w.revoked.load(Ordering::Relaxed))
                .count()
                + self.starting.load(Ordering::SeqCst);
            if active >= self.max_workers {
                if !allow_evict {
                    return Err(ProtoError::retryable("overloaded", "worker budget full"));
                }
                let now = crate::util::now_ms();
                let victim = self
                    .workers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .values()
                    .filter(|w| {
                        w.feature != feature
                            && w.alive.load(Ordering::Relaxed)
                            && !w.revoked.load(Ordering::Relaxed)
                            && w.inflight.load(Ordering::Relaxed) == 0
                    })
                    .min_by_key(|w| {
                        let age = now.saturating_sub(w.last_used.load(Ordering::Relaxed));
                        let hot = age < 10_000;
                        (hot, age)
                    })
                    .cloned();
                let Some(victim) = victim else {
                    return Err(ProtoError::retryable(
                        "overloaded",
                        "all plugin workers are busy",
                    ));
                };
                self.workers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&victim.feature);
                self.starting.fetch_add(1, Ordering::SeqCst);
                Some(victim)
            } else {
                self.starting.fetch_add(1, Ordering::SeqCst);
                None
            }
        };
        if let Some(victim) = victim {
            let age =
                crate::util::now_ms().saturating_sub(victim.last_used.load(Ordering::Relaxed));
            self.metrics.note_eviction(&victim.feature);
            append_log(
                &self.log_dir,
                &victim.feature,
                &format!(
                    "evicting worker {} pid={} reason=capacity_budget max_workers={} idle_ms={}",
                    victim.worker_id, victim.pid, self.max_workers, age
                ),
            );
            self.stop_worker(&victim, true).await;
        }
        let result = self.spawn_inner(app, feature, reason).await;
        self.starting.fetch_sub(1, Ordering::SeqCst);
        result
    }

    pub async fn invoke(
        self: &Arc<Self>,
        app: &Arc<App>,
        feature: &str,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        let worker = self.ensure(app, feature).await?;
        worker.call(method, params, timeout_ms).await
    }

    pub async fn stop_feature(&self, feature: &str, graceful: bool) {
        let worker = self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(feature);
        if let Some(worker) = worker {
            self.stop_worker(&worker, graceful).await;
        }
    }

    pub fn errors(&self) -> Vec<Value> {
        let crash = self.crash.lock().unwrap_or_else(|e| e.into_inner());
        crash.iter().filter(|(_, s)| s.failures > 0).map(|(f, s)| json!({
            "feature": f, "failures": s.failures, "last_error": s.last_error, "backoff_until": s.backoff_until,
        })).collect()
    }
}

impl Supervisor {
    pub fn notify(&self, feature: &str, event: &str, data: Value) {
        let worker = self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(feature)
            .cloned();
        if let Some(worker) = worker {
            let frame = Frame::Event {
                event: event.to_string(),
                data,
            };
            tokio::spawn(async move {
                let _ = worker.write_frame(&frame).await;
            });
        }
    }

    pub fn notify_for_event(
        &self,
        app: &Arc<App>,
        feature: &str,
        event: &str,
        mut data: Value,
        source: &crate::event::InboundEvent,
    ) {
        let worker = self
            .workers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(feature)
            .cloned();
        if let Some(worker) = worker {
            let actor = acumen_sdk::Actor {
                user_id: source.user_id.clone(),
                login_id: source.login_id.clone(),
                platform: source.platform.clone(),
                channel_id: source.channel_id.clone(),
                group_id: source.group_id.clone(),
                on_behalf_of: None,
                call_chain: vec![format!("event:{}", source.event_id)],
            };
            let token = app.create_grant(crate::app::Grant {
                feature: worker.feature.clone(),
                package_id: worker.package_id.clone(),
                worker_id: worker.worker_id,
                generation: worker.generation,
                login_id: source.login_id.clone(),
                platform: source.platform.clone(),
                adapter: source.adapter.clone(),
                self_id: source.self_id.clone(),
                channel_id: source.channel_id.clone(),
                group_id: source.group_id.clone(),
                actor,
                event_id: source.event_id.clone(),
                topic: source.topic.clone(),
                trigger_message_id: source.message_id.clone(),
                allowed_targets: Vec::new(),
                created_at: crate::util::now_secs() as u64,
                job_id: None,
                deadline_at_ms: 0,
                session_id: source.session_id.clone(),
                session_epoch: source.session_epoch,
            });
            if let Some(obj) = data.as_object_mut() {
                obj.insert("__acumen_token".into(), json!(token.clone()));
            }
            let app2 = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(30)).await;
                app2.revoke_grant(&token);
            });
            let frame = Frame::Event {
                event: event.to_string(),
                data,
            };
            tokio::spawn(async move {
                let _ = worker.write_frame(&frame).await;
            });
        }
    }

    /// 像 notify_for_event，但目标插件不在内存时先按需拉起；用于回执发送后的 sent 钩子。
    pub async fn notify_ensured(
        self: &Arc<Self>,
        app: &Arc<App>,
        feature: &str,
        event: &str,
        mut data: Value,
        source: &crate::event::InboundEvent,
    ) -> bool {
        let worker = match self.ensure(app, feature).await {
            Ok(worker) => worker,
            Err(_) => return false,
        };
        let actor = acumen_sdk::Actor {
            user_id: source.user_id.clone(),
            login_id: source.login_id.clone(),
            platform: source.platform.clone(),
            channel_id: source.channel_id.clone(),
            group_id: source.group_id.clone(),
            on_behalf_of: None,
            call_chain: vec![format!("event:{}", source.event_id)],
        };
        let token = app.create_grant(crate::app::Grant {
            feature: worker.feature.clone(),
            package_id: worker.package_id.clone(),
            worker_id: worker.worker_id,
            generation: worker.generation,
            login_id: source.login_id.clone(),
            platform: source.platform.clone(),
            adapter: source.adapter.clone(),
            self_id: source.self_id.clone(),
            channel_id: source.channel_id.clone(),
            group_id: source.group_id.clone(),
            actor,
            event_id: source.event_id.clone(),
            topic: source.topic.clone(),
            trigger_message_id: source.message_id.clone(),
            allowed_targets: Vec::new(),
            created_at: crate::util::now_secs() as u64,
            job_id: None,
            deadline_at_ms: 0,
            session_id: source.session_id.clone(),
            session_epoch: source.session_epoch,
        });
        if let Some(obj) = data.as_object_mut() {
            obj.insert("__acumen_token".into(), json!(token.clone()));
        }
        let app2 = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            app2.revoke_grant(&token);
        });
        let frame = Frame::Event {
            event: event.to_string(),
            data,
        };
        let _ = worker.write_frame(&frame).await;
        true
    }
}

impl Supervisor {
    pub async fn reconcile(
        self: &Arc<Self>,
        app: &Arc<App>,
        index: &Arc<crate::index::Index>,
    ) -> Result<(), String> {
        let existing: Vec<(String, Arc<Worker>)> = {
            let map = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        for (feature, worker) in existing {
            let Some(entry) = index.features.get(&feature).cloned() else {
                self.workers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&feature);
                self.begin_drain(&worker);
                crate::jobs::expire_feature_jobs(app, &feature, "plugin_removed");
                let sup = self.clone();
                let old = worker.clone();
                tokio::spawn(async move {
                    sup.drain_and_stop(old, "removed", 10_000).await;
                });
                continue;
            };
            if !entry.enabled {
                self.workers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&feature);
                self.begin_drain(&worker);
                crate::jobs::expire_feature_jobs(app, &feature, "plugin_disabled");
                let sup = self.clone();
                let old = worker.clone();
                tokio::spawn(async move {
                    sup.drain_and_stop(old, "disabled", 10_000).await;
                });
                let _ = app.db.execute(
                    "UPDATE tasks SET active = 0 WHERE feature = ?",
                    &[crate::db::SqlVal::Text(feature.clone())],
                );
                continue;
            }
            if worker.version == entry.version && worker.dir == entry.dir {
                let changed =
                    *worker.config.read().unwrap_or_else(|e| e.into_inner()) != entry.config;
                if changed {
                    let token = app.create_grant(crate::app::Grant {
                        feature: worker.feature.clone(),
                        package_id: worker.package_id.clone(),
                        worker_id: worker.worker_id,
                        generation: worker.generation,
                        login_id: String::new(),
                        platform: String::new(),
                        adapter: String::new(),
                        self_id: String::new(),
                        channel_id: String::new(),
                        group_id: None,
                        actor: acumen_sdk::Actor::default(),
                        event_id: "config_update".into(),
                        topic: "init".into(),
                        trigger_message_id: String::new(),
                        allowed_targets: Vec::new(),
                        created_at: crate::util::now_secs() as u64,
                        job_id: None,
                        deadline_at_ms: 0,
                        session_id: String::new(),
                        session_epoch: 0,
                    });
                    let update_result = worker
                        .call(
                            "config_update",
                            json!({"token": token, "config": entry.config}),
                            5000,
                        )
                        .await;
                    app.revoke_grant(&token);
                    match update_result {
                        Ok(_) => {
                            *worker.config.write().unwrap_or_else(|e| e.into_inner()) =
                                entry.config.clone();
                            append_log(&self.log_dir, &feature, "config updated in place");
                            if let Err(error) = init_worker(app, &worker).await {
                                append_log(
                                    &self.log_dir,
                                    &feature,
                                    &format!("re-init after config change failed: {error}"),
                                );
                            }
                        }
                        Err(error) => {
                            append_log(
                                &self.log_dir,
                                &feature,
                                &format!("config update failed, keeping old config: {error}"),
                            );
                        }
                    }
                }
                continue;
            }
            let _ticket = self
                .spawn_gate
                .acquire_many(std::slice::from_ref(&feature))
                .await;
            match self.spawn_budgeted(app, &feature, "reload", true).await {
                Ok(new_worker) => {
                    self.begin_drain(&worker);
                    crate::jobs::expire_feature_jobs(app, &feature, "plugin_generation_changed");
                    let sup = self.clone();
                    let old = worker.clone();
                    tokio::spawn(async move {
                        sup.drain_and_stop(old, "upgrade", 30_000).await;
                    });
                    let _ = app.db.execute(
                        "UPDATE tasks SET active = 0 WHERE feature = ? AND generation != ?",
                        &[
                            crate::db::SqlVal::Text(feature.clone()),
                            crate::db::SqlVal::Int(new_worker.generation as i64),
                        ],
                    );
                    append_log(
                        &self.log_dir,
                        &feature,
                        &format!(
                            "swapped {} -> {} (worker {})",
                            worker.version, entry.version, new_worker.worker_id
                        ),
                    );
                }
                Err(error) => {
                    append_log(
                        &self.log_dir,
                        &feature,
                        &format!(
                            "new version {} failed, keeping old {}: {error}",
                            entry.version, worker.version
                        ),
                    );
                }
            }
        }
        let prewarm: Vec<String> = index
            .init_features()
            .iter()
            .filter(|feature| self.live_worker(feature).is_none())
            .cloned()
            .collect();
        for feature in prewarm {
            match self.ensure_with_reason(app, &feature, "init", false).await {
                Ok(_) => {}
                Err(error) if error.code == "overloaded" => {
                    append_log(
                        &self.log_dir,
                        &feature,
                        &format!("prewarm skipped: {error}"),
                    );
                    break;
                }
                Err(error) => append_log(
                    &self.log_dir,
                    &feature,
                    &format!("prewarm init failed: {error}"),
                ),
            }
        }
        Ok(())
    }
}

impl Supervisor {
    pub async fn shutdown_all(&self) {
        let workers: Vec<Arc<Worker>> = {
            let mut map = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            map.drain().map(|(_, w)| w).collect()
        };
        for worker in &workers {
            self.begin_drain(worker);
        }
        for worker in workers {
            self.drain_and_stop(worker, "shutdown", 2_000).await;
        }
    }
}

async fn init_worker(app: &Arc<App>, worker: &Arc<Worker>) -> Result<(), ProtoError> {
    let token = app.create_grant(crate::app::Grant {
        feature: worker.feature.clone(),
        package_id: worker.package_id.clone(),
        worker_id: worker.worker_id,
        generation: worker.generation,
        login_id: String::new(),
        platform: String::new(),
        adapter: String::new(),
        self_id: String::new(),
        channel_id: String::new(),
        group_id: None,
        actor: acumen_sdk::Actor::default(),
        event_id: "init".into(),
        topic: "init".into(),
        trigger_message_id: String::new(),
        allowed_targets: Vec::new(),
        created_at: crate::util::now_secs() as u64,
        job_id: None,
        deadline_at_ms: 0,
        session_id: String::new(),
        session_epoch: 0,
    });
    let result = worker.call("init", json!({"token": token}), 8000).await;
    app.revoke_grant(&token);
    result.map(|_| ())
}
