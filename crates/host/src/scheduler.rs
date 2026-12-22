use crate::app::App;
use crate::db::SqlVal;
use crate::event::InboundEvent;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub async fn run_scheduler(app: Arc<App>) {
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
            let _ = app.db.execute(
                "UPDATE tasks SET next_run = ?, updated_at = ? WHERE id = ? AND active = 1",
                &[SqlVal::Int(next), SqlVal::Int(now), SqlVal::Text(id.clone())],
            );
            let app2 = app.clone();
            let payload2 = payload.clone();
            tokio::spawn(async move {
                let index = app2.index();
                if !index.features.get(&feature).is_some_and(|f| f.enabled) {
                    return;
                }
                let mut login_id = login_id;
                if login_id.is_empty() {
                    login_id = app2.satori.channel_routes.read().unwrap().get(&channel_id).cloned().unwrap_or_default();
                }
                let conn = app2.satori.connections.read().unwrap().get(&login_id).cloned();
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
                let index = app2.index();
                for candidate in index.candidates("pipeline", &event, None) {
                    if let Err(error) = app2.invoke_feature(&candidate.feature, "pipeline", &event, None).await {
                        app2.log_line(&format!("schedule task {id} for {} failed: {error}", candidate.feature));
                    }
                }
            });
        }
    }
}
