use crate::app::App;
use crate::db::SqlVal;
use crate::event::InboundEvent;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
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
            "SELECT id, plugin_id, feature, generation, login_id, platform, adapter, channel_id, payload, every_seconds, next_run FROM tasks WHERE active = 1 AND next_run <= ? ORDER BY next_run ASC LIMIT 20",
            &[SqlVal::Int(now)],
        ) {
            Ok(rows) => rows,
            Err(error) => {
                app.log_line(&format!("scheduler query failed: {error}"));
                continue;
            }
        };
        for row in rows {
            if row.len() < 11 {
                continue;
            }
            let id = row[0].as_str().to_string();
            let feature = row[2].as_str().to_string();
            let login_id = row[4].as_str().to_string();
            let platform = row[5].as_str().to_string();
            let adapter = row[6].as_str().to_string();
            let channel_id = row[7].as_str().to_string();
            let payload: Value = serde_json::from_str(row[8].as_str()).unwrap_or(Value::Null);
            let every = row[9].as_i64().max(5);
            let prev_run = row[10].as_i64();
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
                    app.log_line(&format!(
                        "schedule task {id} still running; skipped overlapping tick"
                    ));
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
                    let _ = app2.db.execute(
                        "UPDATE tasks SET active = 0, last_error = ? WHERE id = ?",
                        &[
                            SqlVal::Text("feature not installed".into()),
                            SqlVal::Text(id2.clone()),
                        ],
                    );
                    running2.lock().unwrap().remove(&id2);
                    return;
                };
                if !entry.enabled {
                    running2.lock().unwrap().remove(&id2);
                    return;
                }
                // 只按任务显式绑定的 login_id / platform 解析连接；禁止跨平台兜底或从最近会话猜测。
                let resolved = if !login_id.is_empty() {
                    match app2.satori.lookup_connection(&login_id) {
                        Some(conn) => {
                            if !platform.is_empty() && conn.platform != platform {
                                Err(format!(
                                    "login {login_id} belongs to platform {}, not {platform}",
                                    conn.platform
                                ))
                            } else if conn.online.load(Ordering::Relaxed)
                                || conn.events_live.load(Ordering::Relaxed)
                            {
                                Ok(conn)
                            } else {
                                Err(format!("login {login_id} is offline"))
                            }
                        }
                        None => Err(format!("login {login_id} is not connected")),
                    }
                } else if !platform.is_empty() {
                    app2.satori
                        .resolve_connection(&platform, &adapter, "")
                        .map_err(|(_, message)| message)
                } else {
                    Err("task has no bound platform or login".to_string())
                };
                let conn = match resolved {
                    Ok(conn) => conn,
                    Err(reason) => {
                        let finished = crate::util::now_secs();
                        app2.log_line(&format!(
                            "schedule task {id2} for {feature} skipped: {reason}"
                        ));
                        let _ = app2.db.execute(
                            "UPDATE tasks SET last_run = ?, failures = failures + 1, last_error = ? WHERE id = ?",
                            &[SqlVal::Int(finished), SqlVal::Text(reason), SqlVal::Text(id2.clone())],
                        );
                        running2.lock().unwrap().remove(&id2);
                        return;
                    }
                };
                let event = InboundEvent {
                    topic: "schedule.tick".into(),
                    event_id: format!("schedule:{id}:{prev_run}"),
                    platform: conn.platform.clone(),
                    adapter: conn.adapter.clone(),
                    login_id: conn.login_id.clone(),
                    self_id: conn.self_id.clone(),
                    channel_id,
                    group_id: payload2
                        .get("__group_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                    user_id: "scheduler".into(),
                    message_id: String::new(),
                    text: String::new(),
                    reply_to: None,
                    segments: Value::Null,
                    raw: payload2,
                    timestamp: now,
                    received_at: crate::util::now_ms(),
                    is_self: false,
                    actor: None,
                    call_chain: vec![format!("task:{id}")],
                    skip_features: Vec::new(),
                };
                let result = app2
                    .invoke_feature(
                        &feature,
                        "pipeline",
                        &event,
                        None,
                        crate::pipeline::event_timeout_ms(),
                    )
                    .await;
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
