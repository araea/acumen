use crate::Plugin;
use crate::host::{HostClient, PluginContext};
use crate::types::EventEnvelope;
use acumen_proto::{
    Frame, MAX_FRAME_BYTES, Manifest, PROTOCOL_MAX, PROTOCOL_MIN, ProtoError, decode_frame,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock as StdRwLock};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

pub fn run<P: Plugin>(plugin: P) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    if let Err(error) = runtime.block_on(run_async(plugin)) {
        eprintln!("[acumen-sdk] fatal: {error}");
        std::process::exit(1);
    }
}

pub async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Frame, String> {
    let mut head = [0u8; 4];
    reader
        .read_exact(&mut head)
        .await
        .map_err(|e| format!("read head: {e}"))?;
    let len = u32::from_be_bytes(head) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(format!("frame too large: {len}"));
    }
    let mut body = vec![0u8; len];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("read body: {e}"))?;
    decode_frame(&body).map_err(|e| e.to_string())
}

async fn run_async<P: Plugin>(plugin: P) -> Result<(), String> {
    let plugin = Arc::new(plugin);
    let manifest: Manifest = plugin.manifest();
    manifest.validate_declaration().map_err(|e| e.join("; "))?;
    let mut input = tokio::io::stdin();
    let hello = read_frame(&mut input).await?;
    let (
        protocol,
        host_protocol_max,
        plugin_id,
        plugin_version,
        generation,
        permissions,
        config,
        instance,
    ) = match hello {
        Frame::Hello {
            protocol,
            host_protocol_max,
            plugin_id,
            plugin_version,
            generation,
            permissions,
            config,
            instance,
            ..
        } => (
            protocol,
            if host_protocol_max == 0 {
                protocol
            } else {
                host_protocol_max
            },
            plugin_id,
            plugin_version,
            generation,
            permissions,
            config,
            instance,
        ),
        other => return Err(format!("expected hello, got {other:?}")),
    };
    if !(PROTOCOL_MIN..=PROTOCOL_MAX).contains(&protocol)
        || host_protocol_max < manifest.protocol.min
        || manifest.protocol.max < PROTOCOL_MIN
    {
        return Err(format!(
            "unsupported protocol host={protocol} host_max={host_protocol_max} plugin={}..{}",
            manifest.protocol.min, manifest.protocol.max
        ));
    }
    let negotiated_protocol = manifest.protocol.max.min(host_protocol_max).max(protocol);
    if plugin_id != manifest.id {
        return Err(format!(
            "hello plugin id {plugin_id} does not match manifest id {}",
            manifest.id
        ));
    }
    if plugin_version != manifest.version
        && acumen_proto::Semver::parse(&plugin_version)
            != acumen_proto::Semver::parse(&manifest.version)
    {
        return Err(format!(
            "hello version {plugin_version} does not match manifest {}",
            manifest.version
        ));
    }
    let report = acumen_proto::validate_config(&manifest.config, &config);
    let config_ok = report.ok;
    let config_error = if report.ok {
        None
    } else {
        Some(
            report
                .errors
                .iter()
                .map(|e| format!("{}: {}", e.key, e.message))
                .collect::<Vec<_>>()
                .join("; "),
        )
    };
    let config_value = report.config.clone();
    let manifest = Arc::new(manifest);
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64);
    let client = Arc::new(HostClient::new(tx));
    let client_writer = client.clone();
    let writer_task = tokio::spawn(async move {
        let mut out = tokio::io::stdout();
        while let Some(bytes) = rx.recv().await {
            if out.write_all(&bytes).await.is_err() || out.flush().await.is_err() {
                break;
            }
            client_writer.release_bytes(bytes.len() as u64);
        }
        let _ = out.shutdown().await;
    });
    let config_lock = Arc::new(StdRwLock::new(config_value));
    let base_ctx = PluginContext::new(
        client.clone(),
        manifest.clone(),
        config_lock.clone(),
        manifest
            .feature_ids()
            .first()
            .cloned()
            .unwrap_or_else(|| manifest.id.clone()),
        generation,
        permissions,
        instance,
    );
    let mut commands = Vec::new();
    for cmd in &manifest.commands {
        commands.push(cmd.name.clone());
        commands.extend(cmd.aliases.iter().cloned());
    }
    let subscriptions: Vec<String> = manifest
        .subscriptions
        .iter()
        .map(|s| format!("{}:{}", s.hook, s.topics.join(",")))
        .collect();
    let ready = Frame::Ready {
        protocol: negotiated_protocol,
        plugin_id: manifest.id.clone(),
        plugin_version: manifest.version.clone(),
        pid: std::process::id(),
        commands,
        subscriptions,
        config_ok,
        config_error,
        capabilities: vec!["events".into(), "jobs".into()],
    };
    client.send_frame(&ready).await.map_err(|e| e.to_string())?;
    let inflight: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>> = Arc::new(Mutex::new(HashMap::new()));
    loop {
        let frame = match read_frame(&mut input).await {
            Ok(frame) => frame,
            Err(_) => break,
        };
        match frame {
            Frame::Request {
                id,
                method,
                params,
                deadline_ms,
            } => {
                if method == "shutdown" {
                    let _ = client
                        .send_frame(&Frame::response_ok(id, json!({"ok": true})))
                        .await;
                    break;
                }
                if method == "ping" {
                    let _ = client
                        .send_frame(&Frame::response_ok(id, json!({"pong": true})))
                        .await;
                    continue;
                }
                let flag = Arc::new(AtomicBool::new(false));
                inflight.lock().unwrap().insert(id, flag.clone());
                let plugin = plugin.clone();
                let client2 = client.clone();
                let inflight2 = inflight.clone();
                let mut ctx = base_ctx.clone();
                let token = params
                    .get("token")
                    .and_then(Value::as_str)
                    .or_else(|| params.pointer("/event/token").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_string();
                ctx = ctx.for_request(token);
                ctx.set_cancel(flag);
                tokio::spawn(async move {
                    let result =
                        handle_request(plugin.as_ref(), &ctx, &method, params, deadline_ms).await;
                    inflight2.lock().unwrap().remove(&id);
                    let response = match result {
                        Ok(value) => Frame::response_ok(id, value),
                        Err(error) => Frame::response_err(id, error),
                    };
                    let _ = client2.send_frame(&response).await;
                });
            }
            Frame::Response {
                id,
                ok,
                result,
                error,
            } => {
                let value = if ok {
                    Ok(result.unwrap_or(Value::Null))
                } else {
                    Err(error.unwrap_or_else(|| ProtoError::new("error", "plugin returned error")))
                };
                client.resolve(id, value);
            }
            Frame::Cancel { id, .. } => {
                if let Some(flag) = inflight.lock().unwrap().get(&id) {
                    flag.store(true, Ordering::Relaxed);
                }
                client.cancel_pending(id);
            }
            Frame::Event { event, mut data } => {
                let plugin = plugin.clone();
                let token = data
                    .get("__acumen_token")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(obj) = data.as_object_mut() {
                    obj.remove("__acumen_token");
                }
                let ctx = if token.is_empty() {
                    base_ctx.clone()
                } else {
                    base_ctx.for_request(token)
                };
                tokio::spawn(async move {
                    plugin.as_ref().on_notify(&ctx, &event, data).await;
                });
            }
            _ => {}
        }
    }
    for (_, flag) in inflight.lock().unwrap().drain() {
        flag.store(true, Ordering::Relaxed);
    }
    // 宿主关闭 stdin（正常停握或宿主进程被杀）后立即退出：不再等待可能仍被请求上下文持有的 stdout 写任务。
    drop(base_ctx);
    drop(client);
    let _ = tokio::time::timeout(std::time::Duration::from_millis(100), writer_task).await;
    Ok(())
}

async fn handle_request<P: Plugin>(
    plugin: &P,
    ctx: &PluginContext,
    method: &str,
    params: Value,
    deadline_ms: u64,
) -> Result<Value, ProtoError> {
    match method {
        "init" => {
            plugin.on_init(ctx).await?;
            Ok(json!({ "ok": true }))
        }
        "handle_event" => {
            let raw = params.get("event").cloned().unwrap_or(params);
            let event: EventEnvelope = serde_json::from_value(raw)
                .map_err(|e| ProtoError::new("bad_params", e.to_string()))?;
            let limit = if deadline_ms == 0 {
                30_000
            } else {
                deadline_ms
            };
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(limit),
                plugin.on_event(ctx, event),
            )
            .await
            .map_err(|_| ProtoError::retryable("timeout", "plugin handler timed out"))?;
            let result = serde_json::to_value(result).unwrap_or(Value::Null);
            Ok(json!({ "result": result }))
        }
        "handle_job" => {
            let raw = params.get("job").cloned().unwrap_or(params);
            let job: crate::types::JobEnvelope = serde_json::from_value(raw)
                .map_err(|e| ProtoError::new("bad_params", e.to_string()))?;
            let limit = if deadline_ms == 0 {
                120_000
            } else {
                deadline_ms
            };
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(limit),
                plugin.on_job(ctx, job),
            )
            .await
            .map_err(|_| ProtoError::retryable("timeout", "job handler timed out"))??;
            Ok(json!({ "ok": true, "result": result }))
        }
        "job_finished" => {
            let job = params.get("job").cloned().unwrap_or(Value::Null);
            plugin.on_job_finished(ctx, job).await;
            Ok(json!({"ok": true}))
        }
        "config_update" => {
            let config = params.get("config").cloned().unwrap_or_else(|| json!({}));
            ctx.set_config_value(config.clone());
            plugin.on_config_changed(ctx, config).await;
            Ok(json!({ "ok": true }))
        }
        "self_test" => Ok(json!({
            "ok": true,
            "plugin_id": ctx.manifest_id(),
            "pid": std::process::id(),
        })),
        "panel_action" => {
            let panel = params.get("panel").and_then(Value::as_str).unwrap_or("");
            let action = params.get("action").and_then(Value::as_str).unwrap_or("");
            let inner = params.get("params").cloned().unwrap_or_else(|| json!({}));
            plugin.on_panel_action(ctx, panel, action, inner).await
        }
        "panel_get" => {
            let panel = params.get("panel").and_then(Value::as_str).unwrap_or("");
            let inner = params.get("params").cloned().unwrap_or_else(|| json!({}));
            plugin.on_panel_view(ctx, panel, inner).await
        }
        "service_call" => {
            let service = params.get("service").and_then(Value::as_str).unwrap_or("");
            let method = params.get("method").and_then(Value::as_str).unwrap_or("");
            let inner = params.get("params").cloned().unwrap_or_else(|| json!({}));
            plugin.on_service(ctx, service, method, inner).await
        }
        other => Err(ProtoError::new(
            "unknown_method",
            format!("unknown method {other}"),
        )),
    }
}
