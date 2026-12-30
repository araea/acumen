//! Append-only Agent session state.  The format is deliberately JSONL so a damaged tail can be
//! ignored and older sessions remain inspectable without a database migration.
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;

fn safe_id(raw: &str) -> String {
    let id: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(96)
        .collect();
    if id.is_empty() { "session".into() } else { id }
}

fn dir(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir().join("agent").join("sessions")
}
fn path(ctx: &PluginContext, id: &str) -> PathBuf {
    dir(ctx).join(format!("{}.jsonl", safe_id(id)))
}

pub fn session_id(params: &Value) -> String {
    params
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(safe_id)
        .unwrap_or_else(|| {
            format!(
                "agent-{}",
                chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
            )
        })
}

pub fn append(ctx: &PluginContext, id: &str, kind: &str, data: Value) {
    let record = json!({"v": 1, "ts": chrono::Utc::now().to_rfc3339(), "kind": kind, "data": data});
    let file_path = path(ctx, id);
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file_path)
        .or_else(|_| {
            fs::create_dir_all(dir(ctx))?;
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&file_path)
        });
    if let Ok(mut f) = file {
        let _ = writeln!(f, "{}", record);
    }
}

pub fn messages(ctx: &PluginContext, id: &str) -> Vec<Value> {
    let Ok(f) = fs::File::open(path(ctx, id)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if record.get("kind").and_then(Value::as_str) == Some("message")
            && let Some(message) = record.pointer("/data/message").cloned()
        {
            out.push(message);
        }
    }
    out
}

pub fn branch(ctx: &PluginContext, from: &str, to: &str) -> usize {
    let msgs = messages(ctx, from);
    append(
        ctx,
        to,
        "branch",
        json!({"from": safe_id(from), "messages": msgs.len()}),
    );
    for message in &msgs {
        append(
            ctx,
            to,
            "message",
            json!({"message": message, "source": "branch"}),
        );
    }
    msgs.len()
}

pub fn steer_path(ctx: &PluginContext, id: &str) -> PathBuf {
    dir(ctx).join(format!("{}.steer", safe_id(id)))
}

pub fn take_steering(ctx: &PluginContext, id: &str) -> Option<String> {
    let p = steer_path(ctx, id);
    let text = fs::read_to_string(&p).ok()?.trim().to_string();
    let _ = fs::remove_file(p);
    (!text.is_empty()).then_some(text)
}

pub fn write_steering(ctx: &PluginContext, id: &str, text: &str) -> Result<(), String> {
    fs::create_dir_all(dir(ctx)).map_err(|e| e.to_string())?;
    fs::write(steer_path(ctx, id), text.trim()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_path_safe() {
        assert_eq!(super::safe_id("a/../b"), "ab");
    }
}
