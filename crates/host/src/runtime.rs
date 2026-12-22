use crate::app::App;
use acumen_proto::{
    decode_frame, encode_frame, Frame, Manifest, ProtoError, MAX_FRAME_BYTES, MAX_QUEUE_BYTES, PROTOCOL_MIN,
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

    pub async fn call(&self, method: &str, params: Value, timeout_ms: u64) -> Result<Value, ProtoError> {
        if !self.alive.load(Ordering::Relaxed) {
            return Err(ProtoError::new("dead", "plugin process is not running"));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.pending.lock().unwrap().insert(id, PendingHostCall {
            tx,
            deadline: Instant::now() + Duration::from_millis(timeout_ms),
            cancelled: cancelled.clone(),
        });
        self.inflight.fetch_add(1, Ordering::Relaxed);
        self.last_used.store(crate::util::now_ms(), Ordering::Relaxed);
        let frame = Frame::Request { id, method: method.to_string(), params, deadline_ms: timeout_ms };
        if let Err(error) = self.write_frame(&frame).await {
            self.pending.lock().unwrap().remove(&id);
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
                self.pending.lock().unwrap().remove(&id);
                let _ = self.write_frame(&Frame::Cancel { id, reason: Some("timeout".into()) }).await;
                Err(ProtoError::retryable("timeout", "plugin call timed out"))
            }
        }
    }
}

fn spawn_service_request(app: Arc<App>, worker: Arc<Worker>, id: u64, method: String, params: Value, deadline_ms: u64, log_dir: PathBuf, feature: String) {
    tokio::spawn(async move {
        let result = crate::services::handle_plugin_request(&app, &worker, &method, params, deadline_ms).await;
        if let Err(error) = &result {
            append_log(&log_dir, &feature, &format!("service {method} failed: {error}"));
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
    reader.read_exact(&mut head).await.map_err(|e| format!("read frame head: {e}"))?;
    let len = u32::from_be_bytes(head) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(format!("plugin frame too large: {len}"));
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await.map_err(|e| format!("read frame body: {e}"))?;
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
}

impl Supervisor {
    pub fn new(log_dir: PathBuf, max_workers: usize, idle_ttl_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            workers: Mutex::new(HashMap::new()),
            next_worker_id: AtomicU64::new(1),
            next_generation: AtomicU64::new(1),
            crash: Mutex::new(HashMap::new()),
            max_workers: max_workers.max(1),
            idle_ttl_ms,
            log_dir,
        })
    }

    pub fn is_active(&self, feature: &str, worker_id: u64) -> bool {
        let map = self.workers.lock().unwrap();
        map.get(feature).is_some_and(|w| w.worker_id == worker_id && w.alive.load(Ordering::Relaxed) && !w.revoked.load(Ordering::Relaxed))
    }

    pub fn snapshot(&self) -> Vec<Value> {
        let map = self.workers.lock().unwrap();
        map.values().map(|w| json!({
            "feature": w.feature, "worker_id": w.worker_id, "pid": w.pid,
            "version": w.version, "generation": w.generation,
            "alive": w.alive.load(Ordering::Relaxed), "inflight": w.inflight.load(Ordering::Relaxed),
        })).collect()
    }

    pub fn status_for(&self, feature: &str) -> Value {
        let map = self.workers.lock().unwrap();
        match map.get(feature) {
            Some(w) => json!({"running": w.alive.load(Ordering::Relaxed), "pid": w.pid, "version": w.version, "generation": w.generation}),
            None => json!({"running": false}),
        }
    }
}

pub fn append_log(dir: &std::path::Path, feature: &str, line: &str) {
    let _ = std::fs::create_dir_all(dir);
    let path = dir.join(format!("plugin-{feature}.log"));
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 2 * 1024 * 1024 {
            let _ = std::fs::rename(&path, dir.join(format!("plugin-{feature}.log.1")));
        }
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(file, "{} {}", crate::util::now_secs(), line);
    }
}

impl Supervisor {
    pub fn note_exit(&self, feature: &str, worker_id: u64, started_at: u64, reason: &str) {
        let mut map = self.workers.lock().unwrap();
        if map.get(feature).is_some_and(|w| w.worker_id == worker_id) {
            map.remove(feature);
        }
        drop(map);
        let now = crate::util::now_secs() as u64;
        let mut crash = self.crash.lock().unwrap();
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
            let _ = tokio::time::timeout(Duration::from_millis(900), worker.call("shutdown", json!({}), 700)).await;
        }
        worker.alive.store(false, Ordering::Relaxed);
        let child = { worker.child.lock().unwrap().take() };
        if let Some(mut child) = child {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        }
        let pending: Vec<PendingHostCall> = worker.pending.lock().unwrap().drain().map(|(_, p)| p).collect();
        for call in pending {
            let _ = call.tx.send(Err(ProtoError::new("shutdown", "worker stopped")));
        }
    }

    pub fn start_reaper(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let Some(sup) = weak.upgrade() else { break; };
                let now = crate::util::now_ms();
                let idle: Vec<Arc<Worker>> = sup.workers.lock().unwrap().values()
                    .filter(|w| w.alive.load(Ordering::Relaxed) && w.inflight.load(Ordering::Relaxed) == 0
                        && now.saturating_sub(w.last_used.load(Ordering::Relaxed)) > sup.idle_ttl_ms)
                    .cloned().collect();
                for worker in idle {
                    sup.workers.lock().unwrap().remove(&worker.feature);
                    let line = format!("reaping idle worker {} pid={}", worker.worker_id, worker.pid);
                    append_log(&sup.log_dir, &worker.feature, &line);
                    sup.stop_worker(&worker, true).await;
                }
            }
        });
    }
}

impl Supervisor {
    pub async fn spawn(self: &Arc<Self>, app: &Arc<App>, feature: &str) -> Result<Arc<Worker>, ProtoError> {
        let entry = app.index().features.get(feature).cloned()
            .ok_or_else(|| ProtoError::new("not_installed", format!("feature {feature} is not installed")))?;
        if !entry.enabled {
            return Err(ProtoError::new("disabled", format!("feature {feature} is disabled")));
        }
        let manifest = entry.manifest.clone();
        let binary = entry.dir.join(&manifest.entry);
        let decl = manifest.files.iter().find(|f| f.path == manifest.entry)
            .ok_or_else(|| ProtoError::new("bad_package", "entry missing from manifest"))?;
        let data = std::fs::read(&binary).map_err(|e| ProtoError::new("io", format!("read entry: {e}")))?;
        if crate::util::sha256_hex(&data) != decl.sha256 {
            return Err(ProtoError::new("tampered", "plugin binary digest does not match manifest"));
        }
        let worker_id = self.next_worker_id.fetch_add(1, Ordering::Relaxed);
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let data_dir = app.instance.plugin_data_dir(feature);
        let _ = std::fs::create_dir_all(&data_dir);
        let _ = std::fs::create_dir_all(&self.log_dir);
        let mut cmd = Command::new(&binary);
        cmd.current_dir(&data_dir)
            .env("ACUMEN2_INSTANCE", app.instance.root.clone())
            .env("ACUMEN2_FEATURE", feature)
            .env("ACUMEN2_GENERATION", generation.to_string())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .kill_on_drop(false);
        unsafe {
            cmd.pre_exec(|| { libc::setpgid(0, 0); Ok(()) });
        }
        let mut child = cmd.spawn().map_err(|e| ProtoError::new("spawn", format!("spawn {}: {e}", binary.display())))?;
        let pid = child.id().unwrap_or(0);
        let stdin = child.stdin.take().ok_or_else(|| ProtoError::new("spawn", "no stdin"))?;
        let mut stdout = child.stdout.take().ok_or_else(|| ProtoError::new("spawn", "no stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| ProtoError::new("spawn", "no stderr"))?;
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
                let cur = queued_writer.load(Ordering::Relaxed);
                queued_writer.store(cur.saturating_sub(len), Ordering::Relaxed);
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
            worker_id, feature: feature.to_string(), package_id: entry.package_id.clone(),
            version: entry.version.clone(), generation, pid, manifest: manifest.clone(),
            config: Arc::new(RwLock::new(entry.config.clone())), tx,
            pending: Mutex::new(HashMap::new()), next_id: AtomicU64::new(1), alive: alive.clone(),
            queued_bytes, last_used: AtomicU64::new(crate::util::now_ms()), started_at: crate::util::now_secs() as u64,
            child: Mutex::new(Some(child)), inflight: AtomicU64::new(0), revoked: AtomicBool::new(false), dir: entry.dir.clone(),
        });
        let hello = Frame::Hello {
            protocol: PROTOCOL_MIN, host_version: env!("CARGO_PKG_VERSION").to_string(),
            plugin_id: manifest.id.clone(), plugin_version: manifest.version.clone(), generation,
            permissions: manifest.permissions.clone(), config: entry.config.clone(),
            instance: json!({"root": app.instance.root, "feature": feature, "data_dir": data_dir, "package_dir": entry.dir, "dev": app.instance.dev, "instance_id": app.instance.instance_id(), "prefixes": app.config.read().unwrap().command_prefix.clone()}),
            max_frame: MAX_FRAME_BYTES as u32,
        };
        if let Err(error) = worker.write_frame(&hello).await {
            self.stop_worker(&worker, false).await;
            return Err(error);
        }
        let ready = match tokio::time::timeout(Duration::from_secs(8), read_frame_from(&mut stdout)).await {
            Ok(Ok(frame)) => frame,
            Ok(Err(e)) => { self.stop_worker(&worker, false).await; return Err(ProtoError::new("handshake", e)); }
            Err(_) => { self.stop_worker(&worker, false).await; return Err(ProtoError::new("handshake", "plugin ready timeout")); }
        };
        match ready {
            Frame::Ready { protocol, plugin_id, plugin_version, config_ok, config_error, .. } => {
                let version_ok = plugin_version == manifest.version || acumen_proto::Semver::parse(&plugin_version) == acumen_proto::Semver::parse(&manifest.version);
                if protocol < PROTOCOL_MIN || protocol > 1 || plugin_id != manifest.id || !version_ok || !config_ok {
                    self.stop_worker(&worker, false).await;
                    return Err(ProtoError::new("handshake", format!("bad ready: protocol={protocol} id={plugin_id} version={plugin_version} config_ok={config_ok} err={config_error:?}")));
                }
            }
            other => { self.stop_worker(&worker, false).await; return Err(ProtoError::new("handshake", format!("expected ready, got {other:?}"))); }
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
                    Ok(Frame::Response { id, ok, result, error }) => {
                        if let Some(p) = worker_r.pending.lock().unwrap().remove(&id) {
                            let value = if ok { Ok(result.unwrap_or(Value::Null)) } else { Err(error.unwrap_or_else(|| ProtoError::new("error", "plugin error"))) };
                            let _ = p.tx.send(value);
                        }
                    }
                    Ok(Frame::Request { id, method, params, deadline_ms }) => {
                        spawn_service_request(app_r.clone(), worker_r.clone(), id, method, params, deadline_ms, log_r.clone(), feature_r.clone());
                    }
                    Ok(Frame::Log { level, message }) => {
                        append_log(&log_r, &feature_r, &format!("{level}: {message}"));
                    }
                    Ok(Frame::Cancel { id, .. }) => {
                        if let Some(p) = worker_r.pending.lock().unwrap().remove(&id) {
                            p.cancelled.store(true, Ordering::Relaxed);
                            let _ = p.tx.send(Err(ProtoError::new("cancelled", "cancelled by plugin")));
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
            let pending: Vec<PendingHostCall> = worker_r.pending.lock().unwrap().drain().map(|(_, p)| p).collect();
            for call in pending {
                let _ = call.tx.send(Err(ProtoError::new("exited", "plugin process exited")));
            }
            let child = { worker_r.child.lock().unwrap().take() };
            if let Some(mut child) = child {
                let _ = child.start_kill();
                let _ = child.wait().await;
            }
            sup_r.note_exit(&worker_r.feature, worker_r.worker_id, worker_r.started_at, &reason);
        });
        match worker.call("self_test", json!({}), 3000).await {
            Ok(value) if value.get("ok").and_then(Value::as_bool) == Some(true) => {}
            Ok(value) => {
                self.stop_worker(&worker, false).await;
                return Err(ProtoError::new("selftest", format!("self_test failed: {value}")));
            }
            Err(error) => {
                self.stop_worker(&worker, false).await;
                return Err(ProtoError::new("selftest", format!("self_test error: {error}")));
            }
        }
        self.crash.lock().unwrap().remove(feature);
        let previous = {
            let mut map = self.workers.lock().unwrap();
            let prev = map.get(feature).cloned();
            map.insert(feature.to_string(), worker.clone());
            prev
        };
        let init = init_worker(app, &worker).await;
        if let Err(error) = init {
            if let Some(prev) = previous {
                self.workers.lock().unwrap().insert(feature.to_string(), prev);
            } else {
                self.workers.lock().unwrap().remove(feature);
            }
            self.stop_worker(&worker, false).await;
            return Err(ProtoError::new("init", format!("plugin init failed: {error}")));
        }
        append_log(&self.log_dir, feature, &format!("started worker {} pid={} version={} generation={}", worker.worker_id, worker.pid, worker.version, worker.generation));
        Ok(worker)
    }

    pub async fn ensure(self: &Arc<Self>, app: &Arc<App>, feature: &str) -> Result<Arc<Worker>, ProtoError> {
        if let Some(worker) = self.workers.lock().unwrap().get(feature).cloned() {
            if worker.alive.load(Ordering::Relaxed) && !worker.revoked.load(Ordering::Relaxed) {
                return Ok(worker);
            }
        }
        let now = crate::util::now_ms();
        let backoff = {
            let crash = self.crash.lock().unwrap();
            crash.get(feature).and_then(|s| if s.backoff_until > now { Some((s.backoff_until - now, s.last_error.clone())) } else { None })
        };
        if let Some((wait, last_error)) = backoff {
            if wait <= 2500 {
                tokio::time::sleep(Duration::from_millis(wait)).await;
            } else {
                return Err(ProtoError::retryable("backoff", format!("worker unavailable: {last_error}")));
            }
        }
        let stale = self.workers.lock().unwrap().remove(feature);
        if let Some(stale) = stale {
            if stale.alive.load(Ordering::Relaxed) {
                self.stop_worker(&stale, false).await;
            }
        }
        let alive: Vec<Arc<Worker>> = self.workers.lock().unwrap().values()
            .filter(|w| w.alive.load(Ordering::Relaxed)).cloned().collect();
        if alive.len() >= self.max_workers {
            let victim = alive.into_iter().filter(|w| w.inflight.load(Ordering::Relaxed) == 0)
                .min_by_key(|w| w.last_used.load(Ordering::Relaxed));
            let Some(victim) = victim else {
                return Err(ProtoError::retryable("overloaded", "all plugin workers are busy"));
            };
            self.workers.lock().unwrap().remove(&victim.feature);
            self.stop_worker(&victim, true).await;
        }
        self.spawn(app, feature).await
    }

    pub async fn invoke(self: &Arc<Self>, app: &Arc<App>, feature: &str, method: &str, params: Value, timeout_ms: u64) -> Result<Value, ProtoError> {
        let worker = self.ensure(app, feature).await?;
        worker.call(method, params, timeout_ms).await
    }

    pub async fn stop_feature(&self, feature: &str, graceful: bool) {
        let worker = self.workers.lock().unwrap().remove(feature);
        if let Some(worker) = worker {
            self.stop_worker(&worker, graceful).await;
        }
    }

    pub fn errors(&self) -> Vec<Value> {
        let crash = self.crash.lock().unwrap();
        crash.iter().filter(|(_, s)| s.failures > 0).map(|(f, s)| json!({
            "feature": f, "failures": s.failures, "last_error": s.last_error, "backoff_until": s.backoff_until,
        })).collect()
    }
}

impl Supervisor {
    pub fn notify(&self, feature: &str, event: &str, data: Value) {
        let worker = self.workers.lock().unwrap().get(feature).cloned();
        if let Some(worker) = worker {
            let frame = Frame::Event { event: event.to_string(), data };
            tokio::spawn(async move {
                let _ = worker.write_frame(&frame).await;
            });
        }
    }

    pub fn notify_for_event(&self, app: &Arc<App>, feature: &str, event: &str, mut data: Value, source: &crate::event::InboundEvent) {
        let worker = self.workers.lock().unwrap().get(feature).cloned();
        if let Some(worker) = worker {
            let actor = acumen_sdk::Actor {
                user_id: source.user_id.clone(), login_id: source.login_id.clone(), platform: source.platform.clone(),
                channel_id: source.channel_id.clone(), group_id: source.group_id.clone(), on_behalf_of: None,
                call_chain: vec![format!("event:{}", source.event_id)],
            };
            let token = app.create_grant(crate::app::Grant {
                feature: worker.feature.clone(), package_id: worker.package_id.clone(),
                worker_id: worker.worker_id, generation: worker.generation,
                login_id: source.login_id.clone(), platform: source.platform.clone(), adapter: source.adapter.clone(),
                self_id: source.self_id.clone(), channel_id: source.channel_id.clone(), group_id: source.group_id.clone(),
                actor, event_id: source.event_id.clone(), topic: source.topic.clone(), trigger_message_id: source.message_id.clone(), allowed_targets: Vec::new(),
                created_at: crate::util::now_secs() as u64,
            });
            if let Some(obj) = data.as_object_mut() {
                obj.insert("__acumen_token".into(), json!(token.clone()));
            }
            let app2 = app.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(30)).await;
                app2.revoke_grant(&token);
            });
            let frame = Frame::Event { event: event.to_string(), data };
            tokio::spawn(async move {
                let _ = worker.write_frame(&frame).await;
            });
        }
    }

    /// 像 notify_for_event，但目标插件不在内存时先按需拉起；用于回执发送后的 sent 钩子。
    pub async fn notify_ensured(self: &Arc<Self>, app: &Arc<App>, feature: &str, event: &str, mut data: Value, source: &crate::event::InboundEvent) -> bool {
        let worker = match self.ensure(app, feature).await {
            Ok(worker) => worker,
            Err(_) => return false,
        };
        let actor = acumen_sdk::Actor {
            user_id: source.user_id.clone(), login_id: source.login_id.clone(), platform: source.platform.clone(),
            channel_id: source.channel_id.clone(), group_id: source.group_id.clone(), on_behalf_of: None,
            call_chain: vec![format!("event:{}", source.event_id)],
        };
        let token = app.create_grant(crate::app::Grant {
            feature: worker.feature.clone(), package_id: worker.package_id.clone(),
            worker_id: worker.worker_id, generation: worker.generation,
            login_id: source.login_id.clone(), platform: source.platform.clone(), adapter: source.adapter.clone(),
            self_id: source.self_id.clone(), channel_id: source.channel_id.clone(), group_id: source.group_id.clone(),
            actor, event_id: source.event_id.clone(), topic: source.topic.clone(),
            trigger_message_id: source.message_id.clone(), allowed_targets: Vec::new(),
            created_at: crate::util::now_secs() as u64,
        });
        if let Some(obj) = data.as_object_mut() {
            obj.insert("__acumen_token".into(), json!(token.clone()));
        }
        let app2 = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            app2.revoke_grant(&token);
        });
        let frame = Frame::Event { event: event.to_string(), data };
        let _ = worker.write_frame(&frame).await;
        true
    }
}

impl Supervisor {
    pub async fn reconcile(self: &Arc<Self>, app: &Arc<App>, index: &Arc<crate::index::Index>) -> Result<(), String> {
        let existing: Vec<(String, Arc<Worker>)> = {
            let map = self.workers.lock().unwrap();
            map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        for (feature, worker) in existing {
            let Some(entry) = index.features.get(&feature).cloned() else {
                self.workers.lock().unwrap().remove(&feature);
                self.stop_worker(&worker, false).await;
                continue;
            };
            if !entry.enabled {
                self.workers.lock().unwrap().remove(&feature);
                self.stop_worker(&worker, true).await;
                let _ = app.db.execute("UPDATE tasks SET active = 0 WHERE feature = ?", &[crate::db::SqlVal::Text(feature.clone())]);
                continue;
            }
            if worker.version == entry.version && worker.dir == entry.dir {
                let changed = *worker.config.read().unwrap() != entry.config;
                if changed {
                    match worker.call("config_update", json!({"config": entry.config}), 5000).await {
                        Ok(_) => {
                            *worker.config.write().unwrap() = entry.config.clone();
                            append_log(&self.log_dir, &feature, "config updated in place");
                            if let Err(error) = init_worker(app, &worker).await {
                                append_log(&self.log_dir, &feature, &format!("re-init after config change failed: {error}"));
                            }
                        }
                        Err(error) => {
                            append_log(&self.log_dir, &feature, &format!("config update failed, keeping old config: {error}"));
                        }
                    }
                }
                continue;
            }
            match self.spawn(app, &feature).await {
                Ok(new_worker) => {
                    worker.revoked.store(true, Ordering::Relaxed);
                    self.stop_worker(&worker, true).await;
                    let _ = app.db.execute("UPDATE tasks SET active = 0 WHERE feature = ? AND generation != ?", &[crate::db::SqlVal::Text(feature.clone()), crate::db::SqlVal::Int(new_worker.generation as i64)]);
                    append_log(&self.log_dir, &feature, &format!("swapped {} -> {} (worker {})", worker.version, entry.version, new_worker.worker_id));
                }
                Err(error) => {
                    append_log(&self.log_dir, &feature, &format!("new version {} failed, keeping old {}: {error}", entry.version, worker.version));
                }
            }
        }
        let prewarm: Vec<String> = index.features.values()
            .filter(|e| e.enabled && e.manifest.subscriptions.iter().any(|s| s.hook == "init"))
            .filter(|e| !self.workers.lock().unwrap().contains_key(&e.feature))
            .map(|e| e.feature.clone())
            .collect();
        for feature in prewarm {
            if let Err(error) = self.spawn(app, &feature).await {
                append_log(&self.log_dir, &feature, &format!("prewarm init failed: {error}"));
            }
        }
        Ok(())
    }
}

impl Supervisor {
    pub async fn shutdown_all(&self) {
        let workers: Vec<Arc<Worker>> = {
            let mut map = self.workers.lock().unwrap();
            map.drain().map(|(_, w)| w).collect()
        };
        for worker in workers {
            self.stop_worker(&worker, true).await;
        }
    }
}

async fn init_worker(app: &Arc<App>, worker: &Arc<Worker>) -> Result<(), ProtoError> {
    let token = app.create_grant(crate::app::Grant {
        feature: worker.feature.clone(), package_id: worker.package_id.clone(), worker_id: worker.worker_id,
        generation: worker.generation, login_id: String::new(), platform: String::new(), adapter: String::new(),
        self_id: String::new(), channel_id: String::new(), group_id: None, actor: acumen_sdk::Actor::default(),
        event_id: "init".into(), topic: "init".into(), trigger_message_id: String::new(), allowed_targets: Vec::new(),
        created_at: crate::util::now_secs() as u64,
    });
    let result = worker.call("init", json!({"token": token}), 8000).await;
    app.revoke_grant(&token);
    result.map(|_| ())
}
