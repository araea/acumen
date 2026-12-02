//! Runtime tool preflight and ordered execution. The request's declarations are also the
//! execution allowlist; a provider returning a tool call does not grant that tool access.

use super::{AgentRun, RunEffects, tools};
use futures_util::future::join_all;
use rig_core::completion::message::ToolCall;
use rig_core::completion::{FinishReason, ToolDefinition};
use std::collections::{HashMap, HashSet};

const PARALLEL_READS: usize = 4;
const MAX_CALLS: usize = 16;
const MAX_SAME_CALL: usize = 4;

pub(super) struct Batch<'a> {
    allowed: &'a [ToolDefinition],
    repeats: HashMap<String, usize>,
}

pub(super) struct Outcome {
    pub output: tools::ToolOutput,
    pub started: bool,
}

impl Outcome {
    fn blocked(reason: String) -> Self {
        Self {
            output: reason.into(),
            started: false,
        }
    }
}

impl<'a> Batch<'a> {
    pub fn new(allowed: &'a [ToolDefinition]) -> Self {
        Self {
            allowed,
            repeats: HashMap::new(),
        }
    }

    fn check(&mut self, call: &ToolCall, seen_ids: &mut HashSet<String>) -> Result<(), String> {
        let name = call.function.name.as_str();
        let Some(tool) = self.allowed.iter().find(|tool| tool.name.as_str() == name) else {
            return Err(format!(
                "这一轮没有开放 {name}，未执行。请用已提供的工具，或直接作答。"
            ));
        };
        if !seen_ids.insert(call.id.to_string()) {
            return Err(format!("{name} 的调用 ID 在这一批内重复，这次未执行。"));
        }
        if call.function.invalid_arguments.is_some() {
            return Err(format!(
                "{name} 的参数不是完整的 JSON 对象，未执行。请用完整参数重发。"
            ));
        }
        if let Some(required) = tool.parameters.get("required").and_then(|r| r.as_array())
            && let Some(field) = required
                .iter()
                .filter_map(|field| field.as_str())
                .find(|field| {
                    call.function
                        .arguments
                        .get(*field)
                        .is_none_or(serde_json::Value::is_null)
                })
        {
            return Err(format!("{name} 缺少必填参数 {field}，未执行。"));
        }
        // 先拦住顶层类型错误；不能让 write 把错误类型默认为空串后覆盖文件。
        for (field, value) in &call.function.arguments {
            let kind = tool
                .parameters
                .get("properties")
                .and_then(|p| p.get(field))
                .and_then(|p| p.get("type"))
                .and_then(|kind| kind.as_str());
            let matches = match kind {
                Some("string") => value.is_string(),
                Some("integer") => value.is_i64() || value.is_u64(),
                Some("number") => value.is_number(),
                Some("boolean") => value.is_boolean(),
                Some("array") => value.is_array(),
                Some("object") => value.is_object(),
                _ => true,
            };
            if !matches {
                return Err(format!(
                    "{name} 的参数 {field} 必须是 {} 类型，未执行。",
                    kind.unwrap_or_default()
                ));
            }
        }
        // 场景类调用的相同参数可读出新状态；动作的去重仍由聊天界面负责。
        if !name.starts_with("satori_") {
            let seen = self
                .repeats
                .entry(format!("{name}\0{}", call.function.arguments_json()))
                .or_default();
            if *seen >= MAX_SAME_CALL {
                return Err(format!(
                    "已用相同参数调用 {name} {MAX_SAME_CALL} 次，这次未执行。请换个做法或作答。"
                ));
            }
            *seen += 1;
        }
        Ok(())
    }

    /// 每条调用都有一条回执。读操作限并发，写操作作为顺序屏障，不与前后调用重叠。
    /// 所有 future 都随本轮取消而 drop，不派生后台任务。
    pub async fn execute(
        &mut self,
        run: &AgentRun<'_>,
        calls: &[ToolCall],
        finish: Option<FinishReason>,
        closing: bool,
        effects: &RunEffects,
    ) -> Vec<Outcome> {
        let blocked = if closing {
            Some("已进入收尾，不再执行工具；请直接给最终回复。")
        } else if finish == Some(FinishReason::Length) {
            // 即使 JSON 可以解析，也可能是供应商容错修复的半份参数。
            Some("模型输出被截断，这一批工具均未执行。请用更短、完整的参数重新调用。")
        } else {
            None
        };
        if let Some(reason) = blocked {
            return calls
                .iter()
                .map(|_| Outcome::blocked(reason.to_owned()))
                .collect();
        }
        let mut seen_ids = HashSet::new();
        let ready: Vec<_> = calls
            .iter()
            .enumerate()
            .map(|(index, call)| {
                if index >= MAX_CALLS {
                    return Err(format!("单批最多处理 {MAX_CALLS} 次调用，这次未执行。"));
                }
                self.check(call, &mut seen_ids)
            })
            .collect();
        let mut results = Vec::with_capacity(calls.len());
        let mut index = 0;
        while index < calls.len() {
            let end = (index..calls.len())
                .find(|&i| {
                    ready[i].is_err() || !tools::parallel_safe(calls[i].function.name.as_str())
                })
                .unwrap_or(calls.len());
            if end > index {
                for chunk in calls[index..end].chunks(PARALLEL_READS) {
                    let mut reads = Vec::with_capacity(chunk.len());
                    for call in chunk {
                        reads.push(invoke(run, call, effects));
                    }
                    results.extend(join_all(reads).await);
                }
                index = end;
            } else {
                results.push(match &ready[index] {
                    Ok(()) => invoke(run, &calls[index], effects).await,
                    Err(reason) => Outcome::blocked(reason.clone()),
                });
                index += 1;
            }
        }
        results
    }
}

async fn invoke(run: &AgentRun<'_>, call: &ToolCall, effects: &RunEffects) -> Outcome {
    if super::run::deadline_reached(run) {
        return Outcome::blocked("这一轮的工具时间已用完，本次未执行。".into());
    }
    let name = call.function.name.as_str();
    if tools::is_side_effecting(name) {
        effects.mark();
    }
    let output = tools::execute(
        name,
        &call.function.arguments_value(),
        run,
        &call.id.to_string(),
    )
    .await;
    Outcome {
        output,
        started: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rig_core::completion::message::{ToolFunction, ToolName};
    use serde_json::json;

    fn call(id: &str, name: &str, args: serde_json::Value) -> ToolCall {
        ToolCall::from_wire(id, ToolFunction::new(ToolName::new(name).unwrap(), args))
    }

    #[tokio::test]
    async fn blocked_calls_do_not_run_or_count_as_effects() {
        let run = AgentRun::new();
        let effects = RunEffects::default();
        let calls = [call(
            "write",
            "write",
            json!({"path":".", "content":"unused"}),
        )];
        let defs = tools::definitions(Some("write"), run.kit());
        for (allowed, finish, closing) in [
            (&[][..], None, false),
            (&defs[..], Some(FinishReason::Length), false),
            (&defs[..], None, true),
        ] {
            let results = Batch::new(allowed)
                .execute(&run, &calls, finish, closing, &effects)
                .await;
            assert_eq!(results.len(), 1);
            assert!(!results[0].started);
            assert!(!effects.started());
        }
    }

    #[tokio::test]
    async fn receipts_stay_ordered_and_writes_are_barriers() {
        let base = super::super::ScratchDir::new(&std::env::temp_dir()).unwrap();
        let run = AgentRun {
            dir: base.path(),
            ..AgentRun::new()
        };
        let defs = tools::definitions(Some("write,read"), run.kit());
        let calls = [
            call("w", "write", json!({"path":"test.txt", "content":"before"})),
            call("r1", "read", json!({"path":"test.txt"})),
            call("unknown", "no_such_tool", json!({})),
            call("r2", "read", json!({"path":"test.txt"})),
            call("w2", "write", json!({"path":"test.txt", "content":"after"})),
            call("r3", "read", json!({"path":"test.txt"})),
            call("missing", "write", json!({"path":"test.txt"})),
            call(
                "bad_type",
                "write",
                json!({"path":"test.txt", "content":42}),
            ),
        ];
        let effects = RunEffects::default();
        let results = Batch::new(&defs)
            .execute(&run, &calls, None, false, &effects)
            .await;
        assert_eq!(results.len(), calls.len());
        assert!(results[1].output.text.contains("before"));
        assert!(!results[2].started);
        assert!(results[3].output.text.contains("before"));
        assert!(results[5].output.text.contains("after"));
        assert!(!results[6].started);
        assert!(!results[7].started);
        assert_eq!(
            std::fs::read_to_string(base.path().join("test.txt")).unwrap(),
            "after"
        );
        assert!(effects.started());
    }
}
