use crate::config::HostConfig;
use crate::event::InboundEvent;
use crate::index::Index;
use crate::instance::Instance;
use crate::pkg::InstalledState;
use serde_json::{Value, json};
use std::path::Path;

fn load_events(path: &str) -> Result<Vec<InboundEvent>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read events {path}: {e}"))?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    if trimmed.starts_with('[') {
        let values: Vec<Value> =
            serde_json::from_str(trimmed).map_err(|e| format!("parse events array: {e}"))?;
        for value in values {
            out.push(
                serde_json::from_value::<InboundEvent>(value)
                    .map_err(|e| format!("event parse: {e}"))?,
            );
        }
    } else {
        for (idx, line) in trimmed.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let value: Value =
                serde_json::from_str(line).map_err(|e| format!("line {}: {e}", idx + 1))?;
            out.push(
                serde_json::from_value::<InboundEvent>(value)
                    .map_err(|e| format!("line {}: {e}", idx + 1))?,
            );
        }
    }
    Ok(out)
}

fn build_index(root: &str) -> Result<(Instance, Index), String> {
    let inst = Instance::resolve(Some(root))?;
    let cfg = HostConfig::load(&inst.config_path())?;
    let state = InstalledState::load(&inst)?;
    let index = Index::build(&inst, &state, &cfg);
    Ok((inst, index))
}

fn decision(index: &Index, event: &InboundEvent) -> Value {
    let command = if event.topic == "message.created" {
        index.parse_command(&event.text)
    } else {
        None
    };
    let mut hooks = serde_json::Map::new();
    for hook in ["receive", "pipeline"] {
        let list: Vec<Value> = index
            .candidates(hook, event, command.as_ref())
            .into_iter()
            .map(|c| json!({"feature": c.feature, "observe": c.observe}))
            .collect();
        hooks.insert(hook.to_string(), Value::Array(list));
    }
    // 输出不含消息正文与命令参数，避免回放日志泄露密钥/私密内容。
    json!({
        "event_id": event.event_id,
        "topic": event.topic,
        "channel_id": event.channel_id,
        "command": command.map(|c| json!({"name": c.name, "feature": c.feature})),
        "hooks": hooks,
    })
}

pub fn cmd(rest: &[String]) -> Result<u32, String> {
    let value = |name: &str| {
        rest.iter()
            .position(|a| a == name)
            .and_then(|i| rest.get(i + 1))
            .cloned()
    };
    let events_path = value("--events").ok_or("replay 需要 --events <事件 JSON/JSONL>")?;
    let root = value("--root");
    let compare = value("--compare");
    let events = load_events(&events_path)?;
    let (inst, index) = match root.as_deref() {
        Some(root) => build_index(root)?,
        None => {
            let inst = Instance::resolve(None)?;
            let cfg = HostConfig::load(&inst.config_path())?;
            let state = InstalledState::load(&inst)?;
            let index = Index::build(&inst, &state, &cfg);
            (inst, index)
        }
    };
    let other = if let Some(other_root) = compare.as_deref() {
        let (_other_inst, other_index) = build_index(other_root)?;
        Some(other_index)
    } else {
        None
    };
    let mut decisions = Vec::new();
    let mut differences = Vec::new();
    for event in &events {
        let after = decision(&index, event);
        if let Some(other_index) = &other {
            let before = decision(other_index, event);
            if before != after {
                differences
                    .push(json!({"event_id": event.event_id, "before": before, "after": after}));
            }
        }
        decisions.push(after);
    }
    let report = json!({
        "ok": true,
        "dry_run": true,
        "network": "disabled",
        "instance": inst.root,
        "events": events.len(),
        "differences": differences.len(),
        "diff": differences,
        "decisions": decisions,
    });
    if let Some(out) = value("--out") {
        std::fs::write(
            Path::new(&out),
            serde_json::to_string_pretty(&report).unwrap_or_default(),
        )
        .map_err(|e| format!("write out: {e}"))?;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    Ok(0)
}
