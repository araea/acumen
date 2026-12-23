use crate::app::App;
use crate::db::SqlVal;
use crate::event::InboundEvent;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::sync::atomic::Ordering;
use std::time::Duration;

pub async fn run_scheduler(app: Arc<App>) {
    let running: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let now = crate::util::now_secs();
        let rows = match app.db.query(
            "SELECT id, plugin_id, feature, generation, login_id, channel_id, payload, every_seconds, next_run FROM tasks WHERE active = 1 AND next_run <= ? ORDER BY next_run ASC LIMIT 20",
            &[SqlVal::Int(now)],
        ) {
            Ok(rows) => rows,
            Err(error) => {
                app.log_line(&format!("scheduler query failed: {error}"));
                continue;
            }
        };
        for row in rows {
            if row.len() < 9 {
                continue;
            }
            let id = row[0].as_str().to_string();
            let feature = row[2].as_str().to_string();
            let login_id = row[4].as_str().to_string();
            let channel_id = row[5].as_str().to_string();
            let payload: Value = serde_json::from_str(row[6].as_str()).unwrap_or(Value::Null);
            let every = row[7].as_i64().max(5);
            let prev_run = row[8].as_i64();
            let mut next = prev_run + every;
            if next <= now {
                next = now + every;
            }
            let claimed = app.db.execute(
                "UPDATE tasks SET next_run = ?, updated_at = ? WHERE id = ? AND active = 1 AND next_run = ?",
                &[SqlVal::Int(next), SqlVal::Int(now), SqlVal::Text(id.clone()), SqlVal::Int(prev_run)],
            ).unwrap_or(0);
            if claimed == 0 {
                continue;
            }
            {
                let mut guard = running.lock().unwrap();
                if guard.contains(&id) {
                    app.log_line(&format!("schedule task {id} still running; skipped overlapping tick"));
                    continue;
                }
                guard.insert(id.clone());
            }
            let app2 = app.clone();
            let running2 = running.clone();
            let id2 = id.clone();
            let payload2 = payload.clone();
            tokio::spawn(async move {
                let index = app2.index();
                let Some(entry) = index.features.get(&feature) else {
                    let _ = app2.db.execute("UPDATE tasks SET active = 0, last_error = ? WHERE id = ?", &[SqlVal::Text("feature not installed".into()), SqlVal::Text(id2.clone())]);
                    running2.lock().unwrap().remove(&id2);
                    return;
                };
                if !entry.enabled {
                    running2.lock().unwrap().remove(&id2);
                    return;
                }
                let mut login_id = login_id;
                if login_id.is_empty() {
                    login_id = app2.satori.channel_routes.read().unwrap().get(&channel_id).cloned().unwrap_or_default();
                }
                let mut conn = app2.satori.connections.read().unwrap().get(&login_id).cloned();
                if conn.is_none() {
                    // 后台任务绑定的登录可能还没连上或任务在 init 时登记；微信目标优先落到微信在线连接。
                    let looks_wechat = channel_id.starts_with("wxid_") || channel_id.ends_with("@chatroom");
                    let fallback = {
                        let connections = app2.satori.connections.read().unwrap();
                        let prefer = || connections.values().filter(|c| c.platform == "wechat" && c.online.load(Ordering::Relaxed))
                            .max_by_key(|c| c.adapter.contains("wx")).cloned();
                        if looks_wechat {
                            prefer().or_else(|| connections.values().find(|c| c.online.load(Ordering::Relaxed)).cloned())
                        } else {
                            connections.values().find(|c| c.online.load(Ordering::Relaxed)).cloned().or_else(prefer)
                        }
                    };
                    if let Some(c) = fallback {
                        login_id = c.login_id.clone();
                        conn = Some(c);
                    }
                }
                let platform = payload2.get("__platform").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
                    .or_else(|| conn.as_ref().map(|c| c.platform.clone())).unwrap_or_else(|| "red".into());
                let adapter = payload2.get("__adapter").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
                    .or_else(|| conn.as_ref().map(|c| c.adapter.clone())).unwrap_or_else(|| "satori".into());
                let self_id = payload2.get("__self_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
                    .or_else(|| conn.as_ref().map(|c| c.self_id.clone())).unwrap_or_default();
                let group_id = payload2.get("__group_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
                let event = InboundEvent {
                    topic: "schedule.tick".into(),
                    event_id: format!("schedule:{id}:{prev_run}"),
                    platform, adapter, login_id, self_id, channel_id, group_id,
                    user_id: "scheduler".into(), message_id: String::new(), text: String::new(),
                    reply_to: None, segments: Value::Null, raw: payload2, timestamp: now,
                    received_at: crate::util::now_ms(), is_self: false, actor: None,
                    call_chain: vec![format!("task:{id}")],
                };
                let result = app2.invoke_feature(&feature, "pipeline", &event, None, crate::pipeline::event_timeout_ms()).await;
                let finished = crate::util::now_secs();
                match &result {
                    Ok(_) => {
                        let _ = app2.db.execute("UPDATE tasks SET last_run = ?, failures = 0, last_error = '' WHERE id = ?", &[SqlVal::Int(finished), SqlVal::Text(id2.clone())]);
                    }
                    Err(error) => {
                        app2.log_line(&format!("schedule task {id} for {feature} failed: {error}"));
                        let _ = app2.db.execute("UPDATE tasks SET last_run = ?, failures = failures + 1, last_error = ? WHERE id = ?", &[SqlVal::Int(finished), SqlVal::Text(error.to_string()), SqlVal::Text(id2.clone())]);
                    }
                }
                running2.lock().unwrap().remove(&id2);
            });
        }
    }
}
