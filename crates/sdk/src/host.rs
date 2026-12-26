use crate::types::{Receipt, TargetRef};
use acumen_proto::{Frame, MAX_QUEUE_BYTES, Manifest, ProtoError};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

pub struct PendingCall {
    pub tx: oneshot::Sender<Result<Value, ProtoError>>,
    pub cancel: Arc<AtomicBool>,
}

pub struct HostClient {
    writer: mpsc::Sender<Vec<u8>>,
    pending: Mutex<HashMap<u64, PendingCall>>,
    next_id: AtomicU64,
    queued_bytes: AtomicU64,
}

impl HostClient {
    pub fn new(writer: mpsc::Sender<Vec<u8>>) -> Self {
        Self {
            writer,
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            queued_bytes: AtomicU64::new(0),
        }
    }

    pub fn queue_bytes(&self) -> u64 {
        self.queued_bytes.load(Ordering::Relaxed)
    }

    pub fn next_request_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        let id = self.next_request_id();
        let (tx, rx) = oneshot::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending.lock().unwrap().insert(
            id,
            PendingCall {
                tx,
                cancel: cancel.clone(),
            },
        );
        let frame = Frame::Request {
            id,
            method: method.to_string(),
            params,
            deadline_ms: timeout_ms,
        };
        let bytes = acumen_proto::encode_frame(&frame)
            .map_err(|e| ProtoError::new("encode", e.to_string()))?;
        if self.queued_bytes.load(Ordering::Relaxed) + bytes.len() as u64 > MAX_QUEUE_BYTES as u64 {
            self.pending.lock().unwrap().remove(&id);
            return Err(ProtoError::retryable("backpressure", "host queue is full"));
        }
        let byte_len = bytes.len() as u64;
        self.queued_bytes.fetch_add(byte_len, Ordering::Relaxed);
        if self.writer.send(bytes).await.is_err() {
            self.release_bytes(byte_len);
            self.pending.lock().unwrap().remove(&id);
            return Err(ProtoError::new("closed", "host pipe closed"));
        }
        let result = tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), rx).await;
        match result {
            Ok(Ok(value)) => value,
            Ok(Err(_)) => Err(ProtoError::new("closed", "pending call dropped")),
            Err(_) => {
                cancel.store(true, Ordering::Relaxed);
                self.pending.lock().unwrap().remove(&id);
                let _ = self.writer.try_send(
                    acumen_proto::encode_frame(&Frame::Cancel {
                        id,
                        reason: Some("timeout".into()),
                    })
                    .unwrap_or_default(),
                );
                Err(ProtoError::retryable("timeout", "host call timed out"))
            }
        }
    }

    pub fn resolve(&self, id: u64, value: Result<Value, ProtoError>) {
        if let Some(p) = self.pending.lock().unwrap().remove(&id) {
            let _ = p.tx.send(value);
        }
    }

    pub fn cancel_pending(&self, id: u64) {
        if let Some(p) = self.pending.lock().unwrap().remove(&id) {
            p.cancel.store(true, Ordering::Relaxed);
            let _ = p.tx.send(Err(ProtoError::new(
                "cancelled",
                "request cancelled by host",
            )));
        }
    }

    pub fn release_bytes(&self, n: u64) {
        let _ = self.queued_bytes.try_update(
            Ordering::AcqRel,
            Ordering::Acquire,
            |current| Some(current.saturating_sub(n)),
        );
    }
}

#[derive(Clone)]
pub struct PluginContext {
    client: Arc<HostClient>,
    manifest: Arc<Manifest>,
    config: Arc<std::sync::RwLock<Value>>,
    feature: String,
    generation: u64,
    permissions: Vec<String>,
    instance: Value,
    token: Option<String>,
    cancel: Arc<AtomicBool>,
    capability_cache: Arc<Mutex<HashMap<String, (std::time::Instant, Value)>>>,
}

impl PluginContext {
    pub fn new(
        client: Arc<HostClient>,
        manifest: Arc<Manifest>,
        config: Arc<std::sync::RwLock<Value>>,
        feature: String,
        generation: u64,
        permissions: Vec<String>,
        instance: Value,
    ) -> Self {
        Self {
            client,
            manifest,
            config,
            feature,
            generation,
            permissions,
            instance,
            token: None,
            cancel: Arc::new(AtomicBool::new(false)),
            capability_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn scoped(&self, token: String) -> Self {
        let mut next = self.clone_for_request();
        next.token = Some(token);
        next
    }

    fn clone_for_request(&self) -> Self {
        Self {
            client: self.client.clone(),
            manifest: self.manifest.clone(),
            config: self.config.clone(),
            feature: self.feature.clone(),
            generation: self.generation,
            permissions: self.permissions.clone(),
            instance: self.instance.clone(),
            token: self.token.clone(),
            cancel: self.cancel.clone(),
            capability_cache: self.capability_cache.clone(),
        }
    }

    pub fn config(&self) -> Value {
        self.config.read().unwrap().clone()
    }

    pub fn has_permission(&self, perm: &str) -> bool {
        self.permissions.iter().any(|p| p == perm)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// 插件自己的持久数据目录；文件与下载都只能放在这里。
    pub fn data_dir(&self) -> std::path::PathBuf {
        self.instance
            .get("data_dir")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                self.instance
                    .get("root")
                    .and_then(Value::as_str)
                    .map(|r| {
                        std::path::PathBuf::from(r)
                            .join("data/plugins")
                            .join(&self.feature)
                    })
                    .unwrap_or_default()
            })
    }

    pub async fn call(&self, method: &str, mut params: Value) -> Result<Value, ProtoError> {
        if let Some(token) = &self.token {
            if let Some(obj) = params.as_object_mut() {
                obj.insert("token".to_string(), json!(token));
            }
        }
        self.client.request(method, params, 30_000).await
    }

    pub async fn call_timeout(
        &self,
        method: &str,
        mut params: Value,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        if let Some(token) = &self.token {
            if let Some(obj) = params.as_object_mut() {
                obj.insert("token".to_string(), json!(token));
            }
        }
        self.client.request(method, params, timeout_ms).await
    }

    pub async fn send_text(&self, text: &str) -> Result<Receipt, ProtoError> {
        let value = self.call("send_message", json!({ "text": text })).await?;
        serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
    }

    /// Resolve a user-facing target through the host. The returned handle is deliberately opaque
    /// and is the only target representation new plugins should retain.
    pub async fn resolve_target(&self, spec: &str, kind: &str) -> Result<TargetRef, ProtoError> {
        let value = self
            .call("target.resolve", json!({"spec": spec, "kind": kind}))
            .await?;
        let target: TargetRef = serde_json::from_value(value)
            .map_err(|e| ProtoError::new("bad_result", format!("invalid target ref: {e}")))?;
        if !target.is_valid() {
            return Err(ProtoError::new("bad_result", "host returned an invalid target ref"));
        }
        Ok(target)
    }

    /// Send through a host-owned route. Delivery, retries, receipts, permissions, and backpressure
    /// stay in Acumen's host.
    pub async fn send_target(
        &self,
        target: &TargetRef,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<Receipt, ProtoError> {
        if !target.is_valid() {
            return Err(ProtoError::new("bad_params", "invalid target ref"));
        }
        let value = self
            .call(
                "message.send",
                json!({"target_ref": target, "text": text, "reply_to": reply_to}),
            )
            .await?;
        serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
    }

    /// Upload media for a route-selected account. The host streams and bounds the file, so a
    /// plugin never needs an adapter-specific media URI.
    pub async fn upload_media_to(
        &self,
        target: &TargetRef,
        path: &str,
        name: Option<&str>,
        mime: Option<&str>,
    ) -> Result<Value, ProtoError> {
        if !target.is_valid() {
            return Err(ProtoError::new("bad_params", "invalid target ref"));
        }
        self.call(
            "media.upload",
            json!({"target_ref": target, "path": path, "name": name, "mime": mime}),
        )
        .await
    }

    pub async fn send_to(
        &self,
        channel_id: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<Receipt, ProtoError> {
        let value = self
            .call(
                "send_message",
                json!({ "channel_id": channel_id, "text": text, "reply_to": reply_to }),
            )
            .await?;
        serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
    }

    pub async fn avatar_url(
        &self,
        platform: &str,
        user_id: &str,
        known_url: Option<&str>,
    ) -> Result<Option<String>, ProtoError> {
        let v = self
            .call(
                "avatar_url",
                json!({"platform": platform, "user_id": user_id, "known_url": known_url}),
            )
            .await?;
        Ok(v.get("url").and_then(Value::as_str).map(str::to_string))
    }

    pub async fn platform_info(&self) -> Result<Value, ProtoError> {
        self.call("platform_info", json!({})).await
    }

    /// 当前（或显式指定）登录账号的标准化能力快照与 limits。宿主缓存并持久化，
    /// 插件按能力选择动作，不读取平台扩展、不按平台名称猜能力。
    pub async fn capabilities(&self, login_id: Option<&str>, platform: Option<&str>) -> Result<Value, ProtoError> {
        let key = format!(
            "{}|{}",
            login_id.unwrap_or(""),
            platform.unwrap_or("")
        );
        const TTL: std::time::Duration = std::time::Duration::from_secs(30);
        if let Ok(cache) = self.capability_cache.lock() {
            if let Some((at, value)) = cache.get(&key) {
                if at.elapsed() < TTL {
                    return Ok(value.clone());
                }
            }
        }
        let mut params = json!({});
        if let Some(login_id) = login_id.filter(|s| !s.is_empty()) {
            params["login_id"] = json!(login_id);
        }
        if let Some(platform) = platform.filter(|s| !s.is_empty()) {
            params["platform"] = json!(platform);
        }
        let value = self.call("capabilities_get", params).await?;
        if value.get("available").and_then(Value::as_bool) == Some(true) {
            if let Ok(mut cache) = self.capability_cache.lock() {
                cache.insert(key, (std::time::Instant::now(), value.clone()));
            }
        }
        Ok(value)
    }

    /// Force the next capability lookup to hit the host cache instead of the local SDK cache.
    pub fn invalidate_capabilities(&self) {
        if let Ok(mut cache) = self.capability_cache.lock() {
            cache.clear();
        }
    }

    pub async fn limits(&self) -> Result<Value, ProtoError> {
        Ok(self
            .capabilities(None, None)
            .await?
            .pointer("/capabilities/limits")
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// 查询当前账号是否支持某个标准方法、内部动作或元素。
    pub async fn supports(&self, name: &str) -> Result<bool, ProtoError> {
        let value = self.capabilities(None, None).await?;
        let Some(cap) = value.get("capabilities") else {
            return Ok(false);
        };
        let bare = name.trim_start_matches("internal/");
        let has = |key: &str| {
            cap.get(key)
                .and_then(Value::as_array)
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        item.as_str().is_some_and(|s| {
                            s == name || s.trim_start_matches("internal/") == bare
                        })
                    })
                })
        };
        let unsupported = has("unsupported");
        Ok(!unsupported && (has("methods") || has("actions") || has("elements")))
    }

    pub async fn kv_get(&self, key: &str) -> Result<Option<Value>, ProtoError> {
        let v = self.call("kv_get", json!({ "key": key })).await?;
        Ok(v.get("value").cloned().filter(|x| !x.is_null()))
    }

    pub async fn kv_set(&self, key: &str, value: Value) -> Result<(), ProtoError> {
        self.call("kv_set", json!({ "key": key, "value": value }))
            .await?;
        Ok(())
    }

    pub async fn kv_del(&self, key: &str) -> Result<(), ProtoError> {
        self.call("kv_del", json!({ "key": key })).await?;
        Ok(())
    }

    pub async fn http_get(&self, url: &str, max_bytes: usize) -> Result<Value, ProtoError> {
        self.call_timeout(
            "http_get",
            json!({ "url": url, "max_bytes": max_bytes }),
            25_000,
        )
        .await
    }

    pub async fn schedule_set(
        &self,
        id: &str,
        every_seconds: u64,
        payload: Value,
    ) -> Result<Value, ProtoError> {
        self.call(
            "schedule_set",
            json!({ "id": id, "every_seconds": every_seconds, "payload": payload }),
        )
        .await
    }

    pub async fn schedule_set_for(
        &self,
        id: &str,
        every_seconds: u64,
        channel_id: &str,
        group_id: Option<&str>,
        payload: Value,
    ) -> Result<Value, ProtoError> {
        self.call("schedule_set", json!({ "id": id, "every_seconds": every_seconds, "channel_id": channel_id, "group_id": group_id, "payload": payload })).await
    }

    /// 按显式目标登记定时任务：持久化平台/类型/会话与可选登录绑定，后台 tick 不再猜账号。
    pub async fn schedule_set_target(
        &self,
        id: &str,
        every_seconds: u64,
        target: &crate::types::Target,
        payload: Value,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({ "id": id, "every_seconds": every_seconds, "payload": payload });
        if let Some(obj) = params.as_object_mut() {
            for (key, value) in target.params() {
                if key != "target_type" {
                    obj.insert(key, value);
                }
            }
        }
        self.call("schedule_set", params).await
    }

    pub async fn schedule_once(
        &self,
        id: &str,
        delay_ms: u64,
        payload: Value,
    ) -> Result<Value, ProtoError> {
        self.call(
            "schedule_once",
            json!({ "id": id, "delay_ms": delay_ms, "payload": payload }),
        )
        .await
    }

    pub async fn schedule_cancel(&self, id: &str) -> Result<(), ProtoError> {
        self.call("schedule_cancel", json!({ "id": id })).await?;
        Ok(())
    }

    pub async fn history_query(&self, params: Value) -> Result<Value, ProtoError> {
        self.call("history_query", params).await
    }

    pub async fn history_search(&self, params: Value) -> Result<Value, ProtoError> {
        self.call("history_search", params).await
    }

    pub async fn matcher_wait(
        &self,
        group_id: Option<&str>,
        user_id: Option<&str>,
        timeout_ms: u64,
    ) -> Result<Option<Value>, ProtoError> {
        let v = self
            .call_timeout(
                "matcher_wait",
                json!({ "group_id": group_id, "user_id": user_id, "timeout_ms": timeout_ms }),
                timeout_ms + 2000,
            )
            .await?;
        Ok(v.get("event").cloned().filter(|x| !x.is_null()))
    }

    pub async fn send_file(
        &self,
        path: &str,
        name: &str,
        mime: &str,
        channel_id: Option<&str>,
        reply_to: Option<&str>,
    ) -> Result<Receipt, ProtoError> {
        let value = self.call("send_file", json!({ "path": path, "name": name, "mime": mime, "channel_id": channel_id, "reply_to": reply_to })).await?;
        serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
    }

    pub async fn http_request(
        &self,
        method: &str,
        url: &str,
        headers: Value,
        body: Option<&str>,
        max_bytes: usize,
    ) -> Result<Value, ProtoError> {
        let mut params =
            json!({ "method": method, "url": url, "headers": headers, "max_bytes": max_bytes });
        if let Some(body) = body {
            params["body"] = json!(body);
        }
        self.call_timeout("http_request", params, 30_000).await
    }

    pub async fn http_download(
        &self,
        url: &str,
        path: &str,
        headers: Value,
        max_bytes: usize,
    ) -> Result<Value, ProtoError> {
        self.call_timeout(
            "http_download",
            json!({ "url": url, "path": path, "headers": headers, "max_bytes": max_bytes }),
            120_000,
        )
        .await
    }

    pub async fn matcher_submit(&self, params: Value) -> Result<Value, ProtoError> {
        self.call("matcher_submit", params).await
    }

    pub async fn matcher_cancel(&self, wait_id: &str) -> Result<(), ProtoError> {
        self.call("matcher_cancel", json!({ "wait_id": wait_id }))
            .await?;
        Ok(())
    }

    pub async fn service_call(
        &self,
        service: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        self.call_timeout(
            "service_call",
            json!({ "service": service, "method": method, "params": params }),
            20_000,
        )
        .await
    }

    pub async fn service_call_with_timeout(
        &self,
        service: &str,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        self.call_timeout(
            "service_call",
            json!({
                "service": service, "method": method, "params": params, "timeout_ms": timeout_ms
            }),
            timeout_ms + 2500,
        )
        .await
    }

    pub async fn receipt_get(
        &self,
        op_id: Option<&str>,
        receipt_id: Option<&str>,
    ) -> Result<Option<Value>, ProtoError> {
        let value = self
            .call(
                "receipt_get",
                json!({ "op_id": op_id, "receipt_id": receipt_id }),
            )
            .await?;
        Ok(value.get("receipt").cloned().filter(|v| !v.is_null()))
    }

    pub async fn receipt_reconcile(
        &self,
        op_id: Option<&str>,
        receipt_id: Option<&str>,
    ) -> Result<Value, ProtoError> {
        self.call(
            "receipt_reconcile",
            json!({ "op_id": op_id, "receipt_id": receipt_id }),
        )
        .await
    }

    /// 把长任务交给宿主持久化接收，立即返回 job_id；之后宿主以独立授权调用 on_job。
    pub async fn submit_job(
        &self,
        kind: &str,
        payload: Value,
        opts: Value,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({ "kind": kind, "payload": payload });
        if let Some(obj) = opts.as_object() {
            for (k, v) in obj {
                params[k] = v.clone();
            }
        }
        self.call("job_submit", params).await
    }

    pub async fn cancel_job(&self, job_id: &str) -> Result<Value, ProtoError> {
        self.call("job_cancel", json!({ "job_id": job_id })).await
    }

    pub async fn cancel_job_op(&self, op_key: &str, reason: &str) -> Result<Value, ProtoError> {
        self.call(
            "job_cancel_op",
            json!({ "op_key": op_key, "reason": reason }),
        )
        .await
    }

    pub async fn job_get(&self, job_id: &str) -> Result<Value, ProtoError> {
        self.call("job_get", json!({ "job_id": job_id })).await
    }

    pub async fn job_update(&self, job_id: &str, progress: Value) -> Result<Value, ProtoError> {
        self.call(
            "job_update",
            json!({ "job_id": job_id, "progress": progress }),
        )
        .await
    }

    pub async fn help_catalog(&self) -> Result<Value, ProtoError> {
        self.call("help_catalog", json!({})).await
    }

    pub async fn features_list(&self) -> Result<Value, ProtoError> {
        self.call("features_list", json!({})).await
    }

    pub async fn stats_query(&self, params: Value) -> Result<Value, ProtoError> {
        self.call("stats_query", params).await
    }

    pub async fn member_get(&self, group_id: &str, user_id: &str) -> Result<Value, ProtoError> {
        self.call(
            "member_get",
            json!({ "group_id": group_id, "user_id": user_id }),
        )
        .await
    }

    /// 按显式目标发送文字（跨平台/后台推送统一走这里）。
    pub async fn send_to_explicit(
        &self,
        target: &crate::types::Target,
        text: &str,
        reply_to: Option<&str>,
        op_id: &str,
    ) -> Result<Value, ProtoError> {
        let mut params = Value::Object(target.params());
        if let Some(obj) = params.as_object_mut() {
            obj.insert("text".into(), json!(text));
            if let Some(reply_to) = reply_to {
                obj.insert("reply_to".into(), json!(reply_to));
            }
            if !op_id.is_empty() {
                obj.insert("op_id".into(), json!(op_id));
            }
        }
        self.call_timeout("send_message", params, 45_000).await
    }

    /// 按显式目标发送文件/图片。
    pub async fn send_file_explicit(
        &self,
        target: &crate::types::Target,
        path: &str,
        name: &str,
        mime: &str,
        image: bool,
        reply_to: Option<&str>,
        op_id: &str,
    ) -> Result<Value, ProtoError> {
        let mut params = Value::Object(target.params());
        if let Some(obj) = params.as_object_mut() {
            obj.insert("path".into(), json!(path));
            obj.insert("name".into(), json!(name));
            obj.insert("mime".into(), json!(mime));
            if image {
                obj.insert("image".into(), json!(true));
            }
            if let Some(reply_to) = reply_to {
                obj.insert("reply_to".into(), json!(reply_to));
            }
            if !op_id.is_empty() {
                obj.insert("op_id".into(), json!(op_id));
            }
        }
        self.call_timeout("send_file", params, 60_000).await
    }

    pub async fn send_content(&self, content: &str) -> Result<Receipt, ProtoError> {
        let value = self
            .call("send_message", json!({ "text": "", "content": content }))
            .await?;
        serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
    }

    pub async fn send_content_to(
        &self,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        content: &str,
        reply_to: Option<&str>,
        op_id: &str,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({
            "channel_id": channel_id, "text": "", "content": content,
            "reply_to": reply_to, "op_id": op_id,
        });
        if let Some(group_id) = group_id {
            params["group_id"] = json!(group_id);
        }
        if let Some(user_id) = user_id {
            params["user_id"] = json!(user_id);
        }
        self.call_timeout("send_message", params, 45_000).await
    }

    pub async fn send_to_target(
        &self,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
        op_id: &str,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({
            "channel_id": channel_id, "text": text,
            "reply_to": reply_to, "op_id": op_id,
        });
        if let Some(group_id) = group_id {
            params["group_id"] = json!(group_id);
        }
        if let Some(user_id) = user_id {
            params["user_id"] = json!(user_id);
        }
        self.call_timeout("send_message", params, 45_000).await
    }

    pub async fn send_image(
        &self,
        path: &str,
        name: &str,
        mime: &str,
        channel_id: Option<&str>,
        reply_to: Option<&str>,
    ) -> Result<Receipt, ProtoError> {
        let mut params = json!({
            "path": path, "name": name, "mime": mime, "image": true,
            "channel_id": channel_id, "reply_to": reply_to,
        });
        if let Some(channel_id) = channel_id {
            params["channel_id"] = json!(channel_id);
        }
        let value = self.call_timeout("send_file", params, 45_000).await?;
        serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
    }

    pub async fn send_video(
        &self,
        path: &str,
        name: &str,
        mime: &str,
        channel_id: Option<&str>,
        reply_to: Option<&str>,
    ) -> Result<Receipt, ProtoError> {
        let mut params = json!({
            "path": path, "name": name, "mime": mime, "video": true,
            "channel_id": channel_id, "reply_to": reply_to,
        });
        if let Some(channel_id) = channel_id {
            params["channel_id"] = json!(channel_id);
        }
        let value = self.call_timeout("send_file", params, 45_000).await?;
        serde_json::from_value(value).map_err(|e| ProtoError::new("bad_result", e.to_string()))
    }

    pub async fn recall_message(&self, message_id: &str) -> Result<Value, ProtoError> {
        self.call("recall_message", json!({ "message_id": message_id }))
            .await
    }

    pub async fn group_action(
        &self,
        action: &str,
        group_id: &str,
        user_id: &str,
        minutes: Option<u64>,
        op_id: &str,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({
            "action": action, "group_id": group_id, "user_id": user_id, "op_id": op_id,
        });
        if let Some(minutes) = minutes {
            params["minutes"] = json!(minutes);
        }
        self.call_timeout("group_action", params, 20_000).await
    }

    pub async fn message_get(
        &self,
        message_id: &str,
        channel_id: Option<&str>,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({ "message_id": message_id });
        if let Some(channel_id) = channel_id {
            params["channel_id"] = json!(channel_id);
        }
        self.call("message_get", params).await
    }

    pub async fn text_corpus(&self, params: Value) -> Result<Value, ProtoError> {
        self.call_timeout("text_corpus", params, 25_000).await
    }

    pub async fn activity_query(&self, params: Value) -> Result<Value, ProtoError> {
        self.call("activity_query", params).await
    }

    pub async fn member_list(
        &self,
        group_id: &str,
        next: Option<&str>,
        refresh: bool,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({ "group_id": group_id, "refresh": refresh });
        if let Some(next) = next {
            params["next"] = json!(next);
        }
        self.call_timeout("member_list", params, 25_000).await
    }

    pub async fn screenshot_url(
        &self,
        url: &str,
        width: u32,
        height: u32,
        scale: f64,
        path: &str,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        self.call_timeout(
            "screenshot",
            json!({
                "url": url, "width": width, "height": height, "scale": scale,
                "path": path, "timeout_ms": timeout_ms,
            }),
            timeout_ms + 5000,
        )
        .await
    }

    pub async fn screenshot_html(
        &self,
        html: &str,
        width: u32,
        height: u32,
        scale: f64,
        path: &str,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        self.call_timeout(
            "screenshot",
            json!({
                "html": html, "width": width, "height": height, "scale": scale,
                "path": path, "timeout_ms": timeout_ms,
            }),
            timeout_ms + 5000,
        )
        .await
    }

    /// 整页截图：宿主用 CDP 按内容实际高度取图，返回 `raw_path`（插件数据目录下的相对路径）。
    /// 调用方读完原始文件后自行移动到目标位置并清理。
    pub async fn screenshot_html_full(
        &self,
        html: &str,
        width: u32,
        min_height: u32,
        max_height: u32,
        scale: f64,
        format: &str,
        quality: u8,
        path: &str,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        self.call_timeout(
            "screenshot",
            json!({
                "html": html, "width": width, "min_height": min_height, "max_height": max_height,
                "scale": scale, "full_page": true, "format": format, "quality": quality,
                "path": path, "timeout_ms": timeout_ms,
            }),
            timeout_ms + 5000,
        )
        .await
    }

    pub async fn notify(&self, id: &str, title: &str, content: &str) -> Result<Value, ProtoError> {
        self.call(
            "notify",
            json!({"id": id, "title": title, "content": content}),
        )
        .await
    }

    pub async fn http_request_with_timeout(
        &self,
        method: &str,
        url: &str,
        headers: Value,
        body: Option<&str>,
        max_bytes: usize,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({
            "method": method, "url": url, "headers": headers, "max_bytes": max_bytes, "timeout_ms": timeout_ms,
        });
        if let Some(body) = body {
            params["body"] = json!(body);
        }
        self.call_timeout("http_request", params, timeout_ms + 2500)
            .await
    }

    /// 调用实现端 Satori 方法（读方法需 satori_read，写/管理需 group_action；越权会由宿主拒绝）。
    pub async fn satori_api(&self, method: &str, params: Value) -> Result<Value, ProtoError> {
        self.call_timeout(
            "satori_api",
            json!({ "method": method, "params": params }),
            25_000,
        )
        .await
    }

    /// 把一条 acumen 插件指令当作当前提问者亲手发进当前会话，返回插件真正发出的内容。
    pub async fn command_proxy(
        &self,
        command: &str,
        reply_to: Option<&str>,
        as_user_id: Option<&str>,
    ) -> Result<Value, ProtoError> {
        let mut params = json!({ "command": command });
        if let Some(reply_to) = reply_to {
            params["reply_to"] = json!(reply_to);
        }
        if let Some(user) = as_user_id {
            params["as_user_id"] = json!(user);
        }
        self.call_timeout("command_proxy", params, 35_000).await
    }

    pub fn log(&self, level: &str, message: &str) {
        let _ = self.client.notify_log(level, message);
    }
}

impl HostClient {
    pub fn notify_log(&self, level: &str, message: &str) -> Result<(), ProtoError> {
        let frame = Frame::Log {
            level: level.to_string(),
            message: message.to_string(),
        };
        let bytes = acumen_proto::encode_frame(&frame)
            .map_err(|e| ProtoError::new("encode", e.to_string()))?;
        self.writer
            .try_send(bytes)
            .map_err(|_| ProtoError::retryable("backpressure", "log queue full"))
    }
}

impl PluginContext {
    pub(crate) fn with_config(&self, config: Arc<std::sync::RwLock<Value>>) -> Self {
        let mut next = self.clone_for_request();
        next.config = config;
        next
    }

    pub(crate) fn for_request(&self, token: String) -> Self {
        let mut next = self.clone_for_request();
        next.token = Some(token);
        next.cancel = Arc::new(AtomicBool::new(false));
        next
    }

    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }
}

impl HostClient {
    pub async fn send_frame(&self, frame: &Frame) -> Result<(), ProtoError> {
        let bytes = acumen_proto::encode_frame(frame)
            .map_err(|e| ProtoError::new("encode", e.to_string()))?;
        if bytes.len() > MAX_QUEUE_BYTES {
            return Err(ProtoError::new("too_large", "frame exceeds queue budget"));
        }
        self.writer
            .send(bytes)
            .await
            .map_err(|_| ProtoError::new("closed", "host pipe closed"))
    }
}

impl PluginContext {
    pub(crate) fn set_cancel(&mut self, flag: Arc<AtomicBool>) {
        self.cancel = flag;
    }

    pub(crate) fn set_config_value(&self, value: Value) {
        *self.config.write().unwrap() = value;
    }
}

impl PluginContext {
    pub fn manifest_id(&self) -> &str {
        &self.manifest.id
    }

    pub fn feature(&self) -> &str {
        &self.feature
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn instance_info(&self) -> &Value {
        &self.instance
    }
}
