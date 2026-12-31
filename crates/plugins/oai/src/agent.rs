//! oai 全量档智能体工具链：satori_* 群聊查询/动作、acumen_command 代办、schedule 提醒、note 手记、
//! satori_memo 熟人记忆、view_image、delegate 子助手与 acumen_plugins 插件管理。
#![allow(dead_code)]
use acumen_sdk::{JobEnvelope, PluginContext};
use base64::Engine as _;
use chrono::TimeZone;
use serde_json::{Value, json};

use crate::state::OaiCfg;

#[derive(Debug, Clone)]
pub struct ImageDeliveryInfo {
    pub delivered: bool,
    pub sent: usize,
    /// 图片已发出时给用户的自然兜底文案（模型总结失败/空回复时使用）。
    pub user_fallback: String,
    /// 图片未发出时的干净失败原因（供调用方生成用户友好提示）。
    pub error: Option<String>,
}

#[derive(Default)]
pub struct ToolState {
    pub pending_images: Vec<String>,
    pub depth: u32,
    pub satori_reads: u32,
    pub satori_actions: u32,
    pub images_viewed: u32,
    pub stickers: u32,
    /// ambient 经 oai.agent_tool 代调用时强制只读当前会话授权范围，不能跨群/跨账号。
    pub restricted_scope: bool,
    /// 最近一次 image_generate 调用的结果摘要（供工具循环做兜底与防泄漏）。
    pub image_delivery: Option<ImageDeliveryInfo>,
    /// 当前任务内 image_generate 调用序号：与 job id 组合成稳定且互不冲突的发送幂等键。
    pub image_seq: u32,
    /// 作用域标签（子助手调用时注入唯一分支号，避免与主循环或其他子助手冲突）。
    pub scope_tag: String,
    /// 当前任务内已派生的子助手数量。
    pub subagent_seq: u32,
}

/// The service-facing Agent runner.  OAI owns the model/tool loop so clients such as ambient
/// can specialize the prompt and policy without growing a second, subtly different Agent engine.
/// `profile=ambient` keeps the current conversation scope while sharing the complete OAI tool
/// catalog that is safe for a non-owner autonomous agent.
pub async fn run_service(ctx: &PluginContext, params: &Value) -> Result<Value, String> {
    let session = crate::transcript::session_id(params);
    if let Some(from) = params
        .get("branch_from")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let _ = crate::transcript::branch(ctx, from, &session);
    }
    let cfg = OaiCfg::from_value(&ctx.config());
    let profile = params
        .get("profile")
        .and_then(Value::as_str)
        .unwrap_or("full")
        .trim()
        .to_ascii_lowercase();
    let room_name = params
        .get("room")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let stored = {
        let _guard = crate::state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::state::load(ctx)
    };
    let room = if room_name.is_empty() {
        None
    } else {
        stored
            .agents
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(room_name))
    };
    let model = params
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| room.and_then(|a| (!a.model.trim().is_empty()).then(|| a.model.clone())))
        .unwrap_or_else(|| crate::state::effective_default_model(&cfg, &stored));
    let thinking = params
        .get("thinking")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            room.and_then(|a| {
                a.effective_thinking(
                    &crate::state::effective_default_model(&cfg, &stored),
                    &cfg.agent_default_thinking,
                )
            })
        });
    let mut conversation = params
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .map_or_else(
            || crate::transcript::messages(ctx, &session),
            |v| v.to_vec(),
        );
    if conversation.is_empty() {
        return Err("Agent messages 不能为空".into());
    }
    crate::transcript::append(
        ctx,
        &session,
        "start",
        json!({"profile": profile, "model": model}),
    );
    for message in &conversation {
        crate::transcript::append(
            ctx,
            &session,
            "message",
            json!({"message": message, "source": "input"}),
        );
    }
    if let Some(room) = room.filter(|a| !a.system_prompt.trim().is_empty()) {
        let base = format!(
            "## OAI Agent 房间基座：{}\n{}\n\n## 特化调用规则\n以下调用方的专属人格与任务规则优先于房间基座，但保留房间的可靠性、分寸与工具使用原则。",
            room.name,
            room.system_prompt.trim()
        );
        if let Some(system) = conversation
            .iter_mut()
            .find(|m| m.get("role").and_then(Value::as_str) == Some("system"))
        {
            let old = system.get("content").and_then(Value::as_str).unwrap_or("");
            system["content"] = json!(format!("{base}\n\n{old}"));
        } else {
            conversation.insert(0, json!({"role": "system", "content": base}));
        }
    }

    if profile == "full" {
        let block = crate::harness::full_prompt_block(
            ctx,
            params.get("platform").and_then(Value::as_str).unwrap_or(""),
            params.get("login_id").and_then(Value::as_str).unwrap_or(""),
            params.get("group_id").and_then(Value::as_str),
            params
                .get("channel_id")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        if let Some(system) = conversation
            .iter_mut()
            .find(|m| m.get("role").and_then(Value::as_str) == Some("system"))
        {
            let old = system.get("content").and_then(Value::as_str).unwrap_or("");
            system["content"] = json!(format!("{old}\n\n{block}"));
        } else {
            conversation.insert(0, json!({"role": "system", "content": block}));
        }
    }
    // 工具循环不设步数/次数硬上限：任务一直运行到模型给出最终答复、被取消或宿主截止时间到达。
    // max_tool_calls=0 保留为“本轮禁用工具”的显式开关，其余值不再作为次数上限。
    let tools_disabled = params.get("max_tool_calls").and_then(Value::as_u64) == Some(0);
    let max_tokens = params
        .get("max_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(8192)
        .clamp(64, 1_000_000);
    // Durable transcript: keep full tool results in the projection.  The default budget is
    // deliberately generous (8M chars) so normal long-running tasks are never trimmed; the
    // context_chars parameter still allows callers to bound extreme histories.
    let context_chars = params
        .get("context_chars")
        .and_then(Value::as_u64)
        .unwrap_or(8_000_000)
        .clamp(16_000, 64_000_000) as usize;
    let restricted_scope = profile == "ambient"
        || params
            .get("restricted_scope")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let job = service_job(params, &model, &profile);
    let mut tool_state = ToolState {
        restricted_scope,
        ..Default::default()
    };
    let search_cfg = crate::search::SearchConfig::from_ctx(ctx);
    let use_web = ctx.has_permission("network") && search_cfg.enabled && profile != "safe";
    let mut search_session = crate::search::Session::new(&search_cfg);
    let mut tool_calls_count = 0usize;
    let mut final_text = String::new();
    let mut first_error: Option<String> = None;
    let mut retries = 0u32;
    let mut compacted = 0u32;
    let mut stop_reason = "completed";
    let mut image_delivery_summary: Option<String> = None;
    let mut image_failure: Option<String> = None;
    let mut recovery = crate::context::EmptyReplyRecovery::new(Some(max_tokens), thinking.clone());
    let mut step = 0usize;

    loop {
        if ctx.is_cancelled() {
            return Ok(json!({"ok": false, "cancelled": true, "tool_calls": tool_calls_count}));
        }
        if compact_service_context(&mut conversation, context_chars) {
            compacted = compacted.saturating_add(1);
        }
        if let Some(instruction) = crate::transcript::take_steering(ctx, &session) {
            let message = json!({"role":"user", "content": format!("[steering] {instruction}")});
            conversation.push(message.clone());
            crate::transcript::append(ctx, &session, "steering", json!({"message": message}));
        }
        // 每轮刷新工具目录：模型在任务中途用 bash 新建的 CLI 扩展工具下一轮即可直接调用。
        let mut tool_defs = service_tool_definitions(ctx, &cfg, &profile, use_web);
        if profile.eq_ignore_ascii_case("ambient")
            && params
                .get("image_generation_enabled")
                .and_then(Value::as_bool)
                != Some(true)
        {
            tool_defs.retain(|tool| {
                tool.pointer("/function/name").and_then(Value::as_str) != Some("image_generate")
            });
        }
        let allow_tools = !tools_disabled && !tool_defs.is_empty();
        let opts = crate::state::CompleteOptions {
            model: &model,
            messages: &conversation,
            tools: allow_tools.then_some(tool_defs.as_slice()),
            thinking: recovery.thinking.as_deref(),
            temperature: params
                .get("temperature")
                .and_then(Value::as_f64)
                .map(|temp| temp.clamp(0.0, 2.0)),
            max_tokens: recovery.max_tokens,
            timeout_ms: None,
        };
        let turn = match complete_with_retry(ctx, &opts, &mut retries).await {
            Ok(turn) => turn,
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error.clone());
                }
                if tool_calls_count > 0 && final_text.is_empty() {
                    if let Some(summary) = image_delivery_summary.clone() {
                        // Qwen 已经把图片发出。后置总结请求失败不能把成功的图片任务
                        // 伪装成失败，否则用户会同时看到图片和一条误导性的错误消息。
                        return Ok(json!({
                            "ok": true,
                            "text": summary,
                            "tool_calls": tool_calls_count,
                            "room": room.map(|r| r.name.clone()).unwrap_or_default(),
                            "model": model,
                            "tools_disabled": tools_disabled,
                            "retries": retries,
                            "compactions": compacted,
                            "stop_reason": "image_delivered_without_summary"
                        }));
                    }
                    // Some OpenAI-compatible gateways answer the post-tool turn with an empty
                    // content string.  That is a legitimate silent autonomous turn, not a
                    // failed tool execution.  Return the count so the caller can persist budget.
                    stop_reason = "model_error_after_tools";
                    return Ok(json!({
                        "ok": false,
                        "empty": true,
                        "text": "",
                        "tool_calls": tool_calls_count,
                        "room": room.map(|r| r.name.clone()).unwrap_or_default(),
                        "model": model,
                        "tools_disabled": tools_disabled,
                        "error": error,
                        "retries": retries,
                        "compactions": compacted,
                        "stop_reason": stop_reason
                    }));
                }
                if final_text.is_empty() {
                    return Err(error);
                }
                break;
            }
        };
        crate::transcript::append(
            ctx,
            &session,
            "model",
            json!({
                "step": step,
                "response": {
                    "text": turn.text,
                    "reasoning": crate::context::truncate_chars_slice(&turn.reasoning, 8_000),
                    "tool_calls": turn.tool_calls,
                    "finish_reason": turn.finish_reason,
                    "model": turn.model,
                    "usage": turn.usage,
                }
            }),
        );
        let text = turn.text.trim().to_string();
        if turn.tool_calls.is_empty() {
            if text.is_empty() {
                // Reasoning-only / truncated final turn: never expose internal thinking.
                // A clean empty stop without reasoning is a legitimate silent autonomous turn.
                let incomplete =
                    !turn.reasoning.trim().is_empty() || turn.finish_reason == "length";
                if incomplete && recovery.recover() {
                    if recovery.take_nudge() {
                        conversation.push(json!({
                            "role": "user",
                            "content": crate::context::EMPTY_REPLY_NUDGE
                        }));
                    }
                    continue;
                }
                stop_reason = if tool_calls_count > 0 {
                    "model_empty_response_after_tools"
                } else {
                    "model_empty_response"
                };
                break;
            }
            final_text = text;
            break;
        }
        if !allow_tools {
            // Never surface preamble/process text that accompanies an unexecutable tool call.
            stop_reason = if tools_disabled {
                "tools_disabled"
            } else {
                "tools_unavailable"
            };
            break;
        }
        conversation.push(crate::state::assistant_tool_message(
            &turn,
            &turn.tool_calls,
        ));
        step += 1;
        for call in turn.tool_calls.iter() {
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let raw_name = call
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let name = canonical_tool_name(raw_name);
            tool_calls_count = tool_calls_count.saturating_add(1);
            let args = match parse_tool_arguments(call) {
                Ok(args) => args,
                Err(error) => {
                    let content = format!(
                        "参数解析失败：{error}。请重新调用 {name} 并提供合法 JSON 参数。"
                    );
                    crate::transcript::append(
                        ctx,
                        &session,
                        "tool",
                        json!({"name": name, "arguments": Value::Null, "result": content}),
                    );
                    conversation.push(json!({
                        "role": "tool",
                        "tool_call_id": id,
                        "content": content
                    }));
                    if ctx.is_cancelled() {
                        return Ok(json!({"ok": false, "cancelled": true, "tool_calls": tool_calls_count}));
                    }
                    continue;
                }
            };
            let result = execute_service_tool(
                ctx,
                &cfg,
                &job,
                &mut tool_state,
                &mut search_session,
                use_web,
                &name,
                &args,
            )
            .await;
            if name == "image_generate" {
                if let Some(info) = tool_state.image_delivery.clone() {
                    if info.delivered {
                        image_delivery_summary = Some(info.user_fallback.clone());
                        image_failure = None;
                    } else {
                        image_failure = info.error.clone();
                    }
                }
            }
            let content = match result {
                Ok(text) => text,
                Err(error) if name == "image_generate" => format!(
                    "{error}。图片没有发出；如果属于限流/网络抖动可以再调用一次 image_generate；回复用户时用简短自然的话说明原因，不要原样复述本消息。"
                ),
                Err(error) => format!("工具执行失败：{error}"),
            };
            crate::transcript::append(
                ctx,
                &session,
                "tool",
                json!({"name": name, "arguments": args, "result": clip(&content, 8_000)}),
            );
            conversation.push(json!({
                "role": "tool",
                "tool_call_id": id,
                "content": clip(&content, 8_000)
            }));
            if !tool_state.pending_images.is_empty() {
                let mut parts =
                    vec![json!({"type": "text", "text": "（工具附上的图片，直接查看）"})];
                for url in tool_state.pending_images.drain(..) {
                    parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                }
                conversation.push(json!({"role": "user", "content": parts}));
            }
            if ctx.is_cancelled() {
                return Ok(json!({"ok": false, "cancelled": true, "tool_calls": tool_calls_count}));
            }
        }
        recovery.reset();
    }
    if final_text.trim().is_empty() {
        if let Some(summary) = image_delivery_summary {
            return Ok(json!({
                "ok": true,
                "text": summary,
                "tool_calls": tool_calls_count,
                "room": room.map(|r| r.name.clone()).unwrap_or_default(),
                "model": model,
                "tools_disabled": tools_disabled,
                "retries": retries,
                "compactions": compacted,
                "stop_reason": "image_delivered_without_summary",
                "session_id": session
            }));
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        // A tool-only turn is a valid autonomous outcome.  The caller may deliberately choose
        // silence after the tool changed state; keep the count for reporting.
        if stop_reason == "completed" {
            stop_reason = if tool_calls_count > 0 {
                "model_empty_response_after_tools"
            } else {
                "model_empty_response"
            };
        }
        return Ok(json!({
            "ok": false,
            "empty": true,
            "text": "",
            "tool_calls": tool_calls_count,
            "room": room.map(|r| r.name.clone()).unwrap_or_default(),
            "model": model,
            "tools_disabled": tools_disabled,
            "retries": retries,
            "compactions": compacted,
            "stop_reason": stop_reason,
            "session_id": session
        }));
    }
    let final_text = sanitize_final_reply(
        &final_text,
        image_delivery_summary.is_some(),
        image_failure.as_deref(),
        image_delivery_summary.as_deref(),
    );
    if final_text.trim().is_empty()
        && let Some(summary) = image_delivery_summary
    {
        return Ok(json!({
            "ok": true,
            "text": summary,
            "tool_calls": tool_calls_count,
            "room": room.map(|r| r.name.clone()).unwrap_or_default(),
            "model": model,
            "tools_disabled": tools_disabled,
            "retries": retries,
            "compactions": compacted,
            "stop_reason": "image_delivered_without_summary",
            "session_id": session
        }));
    }
    Ok(json!({
        "ok": true,
        "text": final_text,
        "tool_calls": tool_calls_count,
        "room": room.map(|r| r.name.clone()).unwrap_or_default(),
        "model": model,
        "tools_disabled": tools_disabled,
        "retries": retries,
        "compactions": compacted,
        "stop_reason": stop_reason,
        "session_id": session
    }))
}

/// Project a transcript into a bounded request while retaining the system contract and the
/// latest turns.  The default budget is intentionally huge (8M chars) so long tool outputs stay
/// intact; only extreme transcripts are projected to the useful tail.
fn compact_service_context(messages: &mut Vec<Value>, limit: usize) -> bool {
    let total = crate::context::messages_chars(messages);
    if total <= limit || messages.len() <= 4 {
        return false;
    }
    let system = messages
        .iter()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("system"))
        .cloned();
    let mut kept: Vec<Value> = messages.iter().rev().take(18).cloned().collect();
    kept.reverse();
    if let Some(system) = system
        && !kept.iter().any(|m| {
            m.get("role") == system.get("role") && m.get("content") == system.get("content")
        })
    {
        kept.insert(0, system);
    }
    let mut kept_total: usize = kept.iter().map(crate::context::json_chars).sum();
    while kept_total > limit && kept.len() > 3 {
        let idx = kept
            .iter()
            .position(|m| {
                matches!(
                    m.get("role").and_then(Value::as_str),
                    Some("tool") | Some("assistant")
                )
            })
            .unwrap_or(1);
        let removed = kept.remove(idx);
        kept_total = kept_total.saturating_sub(crate::context::json_chars(&removed));
    }
    kept.insert(1.min(kept.len()), json!({"role":"system","content":"[Pi context projection] 较早的工具轨迹已压缩。需要缺失细节时重新调用工具，不要猜测。"}));
    *messages = kept;
    true
}

async fn complete_with_retry(
    ctx: &PluginContext,
    request: &crate::state::CompleteOptions<'_>,
    retries: &mut u32,
) -> Result<crate::state::AssistantTurn, String> {
    let mut last = None;
    for attempt in 0..=2u32 {
        match crate::state::complete_request(ctx, request).await {
            Ok(turn) => return Ok(turn),
            Err(error) => {
                last = Some(error.clone());
                if attempt < 2 && crate::state::is_retryable_model_error(&error) {
                    *retries = retries.saturating_add(1);
                    tokio::time::sleep(std::time::Duration::from_millis(150 * (1u64 << attempt)))
                        .await;
                } else {
                    break;
                }
            }
        }
    }
    Err(last.unwrap_or_else(|| "模型请求失败".into()))
}

fn service_job(params: &Value, model: &str, profile: &str) -> JobEnvelope {
    // 没有宿主 job id 的服务调用（如 Ambient）每次运行生成独立 id：
    // 否则图片发送 op_id 会在不同会话/不同轮次之间冲突，被宿主幂等层误判为重复发送。
    let job_id = params
        .get("job_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            format!(
                "svc-{}-{}",
                chrono::Utc::now().timestamp_millis(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            )
        });
    JobEnvelope {
        id: job_id.clone(),
        job_id,
        feature: params
            .get("caller")
            .and_then(Value::as_str)
            .unwrap_or("oai")
            .to_string(),
        kind: format!("{profile}_agent"),
        platform: params
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        login_id: params
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        self_id: params
            .get("self_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        channel_id: params
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        group_id: params
            .get("group_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        user_id: params
            .get("user_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        trigger_message_id: params
            .get("trigger_message_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        payload: json!({
            "model": model,
            "name": params.get("user_name").and_then(Value::as_str).unwrap_or(""),
            "agent": profile,
            "owner": params.get("owner").and_then(Value::as_bool).unwrap_or(false),
            "image_generation_enabled": params
                .get("image_generation_enabled")
                .cloned()
                .unwrap_or(Value::Null),
            "image_model": params
                .get("image_model")
                .cloned()
                .unwrap_or(Value::Null),
            "images": params.get("images").cloned().unwrap_or(Value::Null),
            "image_labels": params.get("image_labels").cloned().unwrap_or(Value::Null),
            "image_refs": params
                .get("image_refs")
                .cloned()
                .unwrap_or(Value::Null),
            "image_ref_names": params
                .get("image_ref_names")
                .cloned()
                .unwrap_or(Value::Null),
            "attachment_issues": params
                .get("attachment_issues")
                .cloned()
                .unwrap_or(Value::Null)
        }),
        ..Default::default()
    }
}

fn service_tool_definitions(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    profile: &str,
    use_web: bool,
) -> Vec<Value> {
    let mut defs = definitions_for_profile(profile);
    if use_web {
        defs.extend(
            crate::search::tool_definitions()
                .as_array()
                .into_iter()
                .flatten()
                .cloned(),
        );
    }
    // full 档服务调用与房间共享同一套完整 harness（真实宿主 shell、任意路径文件工具、CLI 扩展）。
    // ambient 保持群世界工具（无宿主 shell/文件/数据库），safe 只读。
    if profile.eq_ignore_ascii_case("full") {
        defs.extend(
            crate::local::definitions(cfg.host_shell_enabled)
                .as_array()
                .into_iter()
                .flatten()
                .cloned(),
        );
        defs.extend(crate::harness::cli_definitions(ctx));
    }
    defs
}

/// Tool catalog exposed to a service caller.  Ambient keeps the useful group-world tools while
/// excluding owner settings and host-workspace delegation from an autonomous, non-owner agent.
pub fn definitions_for_profile(profile: &str) -> Vec<Value> {
    let profile = profile.trim().to_ascii_lowercase();
    definitions()
        .into_iter()
        .filter(|d| {
            let name = d
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            match profile.as_str() {
                "ambient" => !matches!(name, "schedule" | "note" | "delegate" | "acumen_plugins"),
                "safe" => matches!(
                    name,
                    "satori_context"
                        | "satori_read"
                        | "satori_history"
                        | "history_search"
                        | "satori_group"
                        | "satori_memo"
                        | "view_image"
                ),
                _ => true,
            }
        })
        .collect()
}

async fn execute_service_tool(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    job: &JobEnvelope,
    state: &mut ToolState,
    search_session: &mut crate::search::Session,
    use_web: bool,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    match name {
        "web_search" if use_web => {
            crate::search::web_search(
                ctx,
                &ctx.config(),
                search_session,
                arg_str(args, "query"),
                args.get("site").and_then(Value::as_str),
                args.get("count")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
            )
            .await
        }
        "web_fetch" if use_web => {
            crate::search::web_fetch(
                ctx,
                &ctx.config(),
                search_session,
                arg_str(args, "url"),
                args.get("offset")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
            )
            .await
        }
        "image_search" if use_web => {
            let search_cfg = crate::search::SearchConfig::from_ctx(ctx);
            match crate::image_search::run(ctx, &search_cfg, search_session, args, "ambient Agent")
                .await
            {
                Ok(outcome) => {
                    state.pending_images.extend(outcome.images);
                    Ok(outcome.text)
                }
                Err(error) => Err(error),
            }
        }
        other if crate::local::is_local_tool(other) => {
            crate::local::execute(ctx, other, args).await
        }
        other
            if crate::harness::discover_cli_tools(ctx)
                .iter()
                .any(|t| t.name == other) =>
        {
            crate::harness::execute_cli_tool(ctx, other, args).await
        }
        _ => execute(ctx, cfg, job, name, args, state).await,
    }
}

fn arg_str<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim()
}
/// 保留旧调用签名：工具结果完整返回，不再按长度截断。
fn clip(text: &str, _max: usize) -> String {
    text.to_string()
}

fn value_as_u64(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64)),
        Value::String(s) => s
            .trim()
            .parse::<u64>()
            .ok()
            .or_else(|| s.trim().parse::<f64>().ok().filter(|f| *f >= 0.0).map(|f| f as u64)),
        _ => None,
    }
}

fn value_as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Some(true),
            "false" | "0" | "no" | "off" => Some(false),
            _ => None,
        },
        Value::Number(n) => n.as_i64().map(|n| n != 0),
        _ => None,
    }
}

fn push_prompt_value(out: &mut Vec<String>, v: &Value) {
    if let Some(s) = v.as_str() {
        let t = s.trim();
        if !t.is_empty() {
            out.push(t.to_string());
        }
    } else if let Some(obj) = v.as_object() {
        for key in ["prompt", "text", "description"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                let t = s.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                    break;
                }
            }
        }
    }
}

fn image_tool_prompts(args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["prompts", "prompt_list", "items"] {
        match args.get(key) {
            Some(Value::Array(arr)) => {
                for item in arr {
                    push_prompt_value(&mut out, item);
                }
                if !out.is_empty() {
                    return out;
                }
            }
            Some(Value::String(s)) if key == "prompts" => {
                let t = s.trim();
                if !t.is_empty() {
                    return vec![t.to_string()];
                }
            }
            _ => {}
        }
    }
    for key in ["prompt", "text", "description", "instruction", "query"] {
        if let Some(v) = args.get(key) {
            push_prompt_value(&mut out, v);
            if !out.is_empty() {
                break;
            }
        }
    }
    out
}

fn collect_source_values(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_source_values(item, out);
            }
        }
        Value::Object(obj) => {
            for key in ["source", "url", "path", "file", "image", "src"] {
                if let Some(inner) = obj.get(key) {
                    collect_source_values(inner, out);
                    break;
                }
            }
        }
        _ => {}
    }
}

fn image_tool_sources(args: &Value, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for key in keys {
        if let Some(v) = args.get(*key) {
            collect_source_values(v, &mut out);
        }
    }
    out
}

fn repair_json_object(raw: &str) -> Option<Value> {
    let mut text = raw.trim().to_string();
    if let Some(rest) = text.strip_prefix("```") {
        let rest = rest
            .trim_start_matches("json")
            .trim_start_matches("JSON")
            .trim_start();
        text = rest
            .rfind("```")
            .map(|end| rest[..end].trim().to_string())
            .unwrap_or_else(|| rest.trim().to_string());
    }
    let start = text.find('{')?;
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut end = None;
    for (idx, &b) in bytes.iter().enumerate().skip(start) {
        let c = b as char;
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let slice = match end {
        Some(e) => &text[start..=e],
        None => &text[start..],
    };
    static TRAILING: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = TRAILING.get_or_init(|| regex::Regex::new(r",\s*([}\]])").expect("trailing comma"));
    let cleaned = re.replace_all(slice, "$1");
    serde_json::from_str::<Value>(&cleaned).ok()
}

/// 容错解析模型返回的工具参数：字符串里夹带代码围栏、尾随逗号或轻微截断时尽量修复，
/// 仍无法解析则返回清晰可重试的错误，而不是静默变成空对象导致“prompt 不能为空”。
pub fn parse_tool_arguments(call: &Value) -> Result<Value, String> {
    match call.pointer("/function/arguments") {
        None | Some(Value::Null) => Ok(json!({})),
        Some(Value::Object(_)) => Ok(call
            .pointer("/function/arguments")
            .cloned()
            .unwrap_or_else(|| json!({}))),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(json!({}));
            }
            if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
                return Ok(value);
            }
            if let Some(repaired) = repair_json_object(trimmed) {
                return Ok(repaired);
            }
            Err(format!(
                "参数不是合法 JSON（{}）",
                trimmed.chars().take(120).collect::<String>()
            ))
        }
        Some(other) => Ok(other.clone()),
    }
}

/// 把模型偶发的工具名变体归一到标准名（大小写、分隔符、常见别名）。
pub fn canonical_tool_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lowered = trimmed.to_ascii_lowercase().replace(['.', '-'], "_");
    match lowered.as_str() {
        "generate_image" | "image_gen" | "image_generation" | "qwen_image" | "draw_image"
        | "imagegenerator" | "image_generate_tool" => "image_generate".to_string(),
        "run_bash" | "terminal" => "run_terminal".to_string(),
        // 内置工具名统一小写；其余（可能是大小写敏感的 CLI 扩展工具）保持原样。
        name if matches!(
            name,
            "read"
                | "read_file"
                | "write"
                | "write_file"
                | "edit"
                | "list_dir"
                | "ls"
                | "glob"
                | "find"
                | "grep"
                | "bash"
                | "shell"
                | "run_terminal"
                | "db_query"
                | "web_search"
                | "web_fetch"
                | "image_search"
                | "image_generate"
                | "view_image"
                | "satori_context"
                | "satori_read"
                | "satori_history"
                | "history_search"
                | "satori_group"
                | "satori_api"
                | "satori_action"
                | "satori_memo"
                | "acumen_command"
                | "schedule"
                | "note"
                | "delegate"
                | "sticker"
                | "acumen_plugins"
        ) =>
        {
            name.to_string()
        }
        _ => trimmed.to_string(),
    }
}

const TOOL_LEAK_MARKERS: &[&str] = &[
    "工具执行失败",
    "工具调用失败",
    "工具已执行，但",
    "未知工具：",
    "[Qwen Image]",
    "参数解析失败",
    "参数不是合法 JSON",
    "InvalidParameter",
    "tool_call_id",
    "\"role\": \"tool\"",
    "\"role\":\"tool\"",
    "图片生成失败：",
    "图片已生成但发送失败：",
    "参考图全部读取失败",
    "没说画什么：",
    "模型接口还没配",
    "图像请求任务异常",
    "图片没有发出",
    "Qwen 参数错误",
    "Qwen 接口",
    "Qwen 密钥",
    "Qwen 服务暂时不可用",
    "参考图（按实际传入顺序）",
    "请用一两句自然的话简短回复用户",
    "已生成并发送",
];

pub fn looks_like_tool_leak(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty() && TOOL_LEAK_MARKERS.iter().any(|marker| trimmed.contains(marker))
}

fn extract_failure_reason(text: &str) -> String {
    let mut best = text.trim().to_string();
    for marker in [
        "工具执行失败：",
        "图片生成失败：",
        "工具调用失败：",
        "工具已执行，但模型总结失败：",
        "参数解析失败：",
        "参考图全部读取失败",
        "没说画什么：",
        "图片已生成但发送失败：",
    ] {
        if let Some(pos) = best.find(marker) {
            best = best[pos + marker.len()..].trim().to_string();
        }
    }
    crate::media::sanitize_note(&best)
}

fn classify_failure_reason(raw: &str) -> String {
    let r = raw.trim();
    if r.is_empty() {
        return "请稍后再试一次".into();
    }
    if r.contains("限流") || r.contains("429") || r.contains("RateQuota") {
        return "绘图服务正忙（限流），稍后再试一次".into();
    }
    if r.contains("审核") || r.contains("Inspection") {
        return "内容没有通过安全审核，换个描述或参考图再试试".into();
    }
    if r.contains("密钥")
        || r.contains("欠费")
        || r.contains("权限")
        || r.contains("模型接口还没配")
        || r.contains("认证")
    {
        return "绘图服务配置需要检查，请号主在控制台确认 Qwen 配置".into();
    }
    if r.contains("参考图")
        || r.contains("图片文件不存在")
        || r.contains("图片解码")
        || r.contains("图片格式")
        || r.contains("图片超过")
        || r.contains("图片为空")
        || r.contains("下载失败")
        || r.contains("拉取媒体")
    {
        return "参考图没有读取成功，请重新发送或引用图片后再试".into();
    }
    if r.contains("发送失败") {
        return "图片生成好了但没发出去，稍后再试一次".into();
    }
    if r.contains("提示词") || r.contains("没说画什么") || r.contains("参数") || r.contains("尺寸") {
        return "提示词或参数需要调整，补充清楚想画的内容再试一次".into();
    }
    if r.contains("超时")
        || r.contains("暂时不可用")
        || r.contains("请求 Qwen 接口失败")
        || r.contains("网络")
        || r.contains("HTTP 5")
    {
        return "绘图服务暂时不可用，稍后再试一次".into();
    }
    "请稍后再试一次".into()
}

/// 最终回复护栏：模型把工具过程/原始报错原样吐给群聊时，替换为干净自然的说明；
/// 图片已经发出但模型却说“工具失败”时，改为确认图片已发出的兜底文案。
pub fn sanitize_final_reply(
    text: &str,
    image_delivered: bool,
    image_failure: Option<&str>,
    delivered_fallback: Option<&str>,
) -> String {
    let trimmed = text.trim();
    if !looks_like_tool_leak(trimmed) {
        return trimmed.to_string();
    }
    if image_delivered {
        return delivered_fallback
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("图片已经发出来啦。")
            .to_string();
    }
    let raw = image_failure
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| extract_failure_reason(trimmed));
    let reason = classify_failure_reason(&raw);
    let image_context = image_failure.is_some()
        || ((trimmed.contains("图") || trimmed.contains("Qwen") || trimmed.contains("image"))
            && (trimmed.contains("Qwen") || trimmed.contains("image_generate") || trimmed.contains("画")));
    if image_context {
        format!("画图没成功：{reason}。")
    } else {
        format!("刚才的操作没成功：{reason}。")
    }
}

fn clean_image_tool_error(error: &str) -> String {
    let clean = crate::media::sanitize_note(error);
    if clean.starts_with("图片生成失败")
        || clean.starts_with("图片已生成但发送失败")
        || clean.starts_with("参考图全部读取失败")
        || clean.starts_with("没说画什么")
        || clean.starts_with("提示词")
        || clean.starts_with("第 ")
        || clean.starts_with("图片发送已取消")
        || clean.starts_with("Harness 绘图")
        || clean.starts_with("当前 Ambient")
    {
        clean
    } else {
        format!("图片生成失败：{clean}")
    }
}
fn group_of(job: &JobEnvelope) -> String {
    job.group_id
        .clone()
        .filter(|g| !g.is_empty())
        .unwrap_or_default()
}
fn channel_of(job: &JobEnvelope) -> String {
    if !job.channel_id.is_empty() {
        job.channel_id.clone()
    } else {
        group_of(job)
    }
}
fn is_owner(cfg: &OaiCfg, job: &JobEnvelope) -> bool {
    if let Some(v) = job.payload.get("owner").and_then(Value::as_bool) {
        return v;
    }
    cfg.is_admin_identity(&job.user_id, &job.self_id, false)
}

fn arg_bool(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn fn_tool(name: &str, desc: &str, params: Value) -> Value {
    json!({"type":"function","function":{"name":name,"description":desc,"parameters":params}})
}

pub fn definitions() -> Vec<Value> {
    vec![
        fn_tool(
            "satori_context",
            "读取当前会话（群或私聊）的最新消息、精确 ID 与此刻可用动作；动手前或对话往前走之后可看一眼。",
            json!({"type":"object","properties":{}}),
        ),
        fn_tool(
            "satori_read",
            "读取本会话里的一条消息（窗口之外的旧消息也读得到）；forward=true 展开合并转发，reactions=true 查回应，save=true 取回媒体文件到工作区。",
            json!({"type":"object","properties":{"message_id":{"type":"string"},"forward":{"type":"boolean"},"reactions":{"type":"boolean"},"save":{"type":"boolean"}},"required":["message_id"]}),
        ),
        fn_tool(
            "satori_history",
            "查聊天记录：默认本会话（群聊只查本群，私聊只查本对话）；scope=all 可跨群/跨私聊/跨账号翻阅全部聊天记录（全量档号主可用）。可按 user_id、keyword（空格分隔全部出现）、platform（red=QQ / wechat=微信）、group_id、channel_id、hours/since/until/after/before 过滤，limit 1-200，结果默认从旧到新（order=desc 可倒序）。",
            json!({"type":"object","properties":{"scope":{"type":"string","enum":["current","all"]},"platform":{"type":"string"},"channel_id":{"type":"string"},"group_id":{"type":"string"},"user_id":{"type":"string"},"keyword":{"type":"string"},"since":{"type":"string"},"until":{"type":"string"},"hours":{"type":"integer"},"limit":{"type":"integer"},"before":{"type":"string"},"after":{"type":"string"},"order":{"type":"string","enum":["asc","desc"]}}}),
        ),
        fn_tool(
            "history_search",
            "全文检索聊天历史的全部旧消息，按相关度返回片段——不受最近窗口限制。默认检索本群（或本私聊）；scope=all 可跨群/跨私聊/跨账号检索全库（全量档号主可用；可加 platform/group_id/channel_id/user_id 限定）。query 写关键词或整句；可加类型 kind（text/image/voice/video/reply/mention）、时间 since/until（北京时间 2026-12-01）或 hours=最近多少小时。搜不到时换更短关键词。",
            json!({"type":"object","properties":{"query":{"type":"string"},"scope":{"type":"string","enum":["current","all"]},"platform":{"type":"string"},"group_id":{"type":"string"},"channel_id":{"type":"string"},"user_id":{"type":"string"},"kind":{"type":"string","enum":["text","image","voice","video","reply","mention"]},"since":{"type":"string"},"until":{"type":"string"},"hours":{"type":"integer"},"limit":{"type":"integer"}},"required":["query"]}),
        ),
        fn_tool(
            "satori_group",
            "读本群公开资料（只读）：files 群文件（可给 folder_id 或 keyword）、essences 群精华、bulletins 群公告、honors 群荣誉榜、detail 群资料、members 成员名册、member 单个成员资料、requests 待处理申请。",
            json!({"type":"object","properties":{"what":{"type":"string","enum":["files","essences","bulletins","honors","detail","members","member","requests"]},"folder_id":{"type":"string"},"keyword":{"type":"string"},"user_id":{"type":"string"},"next":{"type":"string"}},"required":["what"]}),
        ),
        fn_tool(
            "satori_api",
            "调用 Satori 协议与平台专有能力的统一入口（QQ 141 项、微信 33 项全部可调）：action=list 看目录（keyword/kind 过滤，含参数说明）、describe 查单个方法/动作、call 真正执行（method + params；标准方法与 QQ 专有动作如 message_search/message_context/chat_screenshot/group_file_*/essence/special_title/card/ocr/pskey/…都可直接写裸名字，无需 internal/ 前缀）、fetch 取回 http(s) 资源到工作区、logins 查看全部登录账号与在线状态。可用 login_id 或 platform（red/wechat）跨账号调用；timeout_seconds 最长 120。读写操作不限次数，写/管理动作受权限与范围保护。",
            json!({"type":"object","properties":{"action":{"type":"string","enum":["list","describe","call","fetch","logins"]},"method":{"type":"string"},"params":{"type":"object"},"keyword":{"type":"string"},"kind":{"type":"string"},"limit":{"type":"integer"},"resource":{"type":"string"},"name":{"type":"string"},"login_id":{"type":"string"},"platform":{"type":"string"},"adapter":{"type":"string"},"timeout_seconds":{"type":"integer","minimum":1,"maximum":120}}}),
        ),
        fn_tool(
            "satori_action",
            "立刻执行一次真实的群聊动作并返回回执：send（text 或 parts 数组，支持 at/face/image/audio/video/file/sticker——sticker 可写 id 从共享表情库贴一张，或写 source/url 发一张图；content 可直接发原始 Satori XML）、recall（撤回消息）、mute（禁言 user_ids minutes 分钟）、kick（移出 user_ids）、rename_group（改名 name）、essence（加/撤精华）、card（改群名片）、approve（审批申请 message_id approve）。其余协议/平台专有能力用 satori_api。",
            json!({"type":"object","properties":{"request":{"type":"object","properties":{"action":{"type":"string"},"text":{"type":"string"},"content":{"type":"string"},"parts":{"type":"array","items":{"type":"object"}},"message_id":{"type":"string"},"user_id":{"type":"string"},"user_ids":{"type":"array","items":{"type":"string"}},"minutes":{"type":"integer"},"name":{"type":"string"},"card":{"type":"string"},"remove":{"type":"boolean"},"approve":{"type":"boolean"},"comment":{"type":"string"}},"required":["action"]}},"required":["request"]}),
        ),
        fn_tool(
            "satori_memo",
            "更新本群熟人记忆：给群友写一句印象/称呼（people），记群里的一件旧事/梗（notes），或忘记某些人/旧事/自己说错的话。",
            json!({"type":"object","properties":{"people":{"type":"array","items":{"type":"object","properties":{"user_id":{"type":"string"},"note":{"type":"string"},"address":{"type":"string"}},"required":["user_id"]}},"notes":{"type":"array","items":{"type":"string"}},"forget_people":{"type":"array","items":{"type":"string"}},"forget_notes":{"type":"array","items":{"type":"string"}},"forget_claims":{"type":"array","items":{"type":"string"}}}}),
        ),
        fn_tool(
            "view_image",
            "看一张图：任意路径的图片文件（绝对路径、~ 或工作区相对路径）、收件箱附件名或公网 http(s) 图片链接（最长边会缩放），图会附在下一条模型消息里供直接查看。",
            json!({"type":"object","properties":{"source":{"type":"string"}},"required":["source"]}),
        ),
        fn_tool(
            "image_generate",
            "使用 Qwen Image 3.5 生成或编辑图片，并把结果直接发送到当前会话（工具名就是 image_generate）。仅在用户明确要求画图/改图/合成，或确实需要视觉素材时调用。\n参数：\n- prompt：完整画面描述（主体、构图、风格、光线、要写在图上的文字用引号标出）；编辑时说明保留什么、改动什么，并按参考图顺序用「图1/图2」指代（如“把图1的猫放到图2头像里的人身上”）。\n- prompts：一次画多张不同画面时传字符串数组（最多 4 条，并行生成），与 prompt 二选一；同一画面多个变体用 n（1-6）。\n- images：可选参考图数组（收件箱文件名、绝对/工作区路径、http(s) URL）。通常省略——省略时会自动按「当前消息附图 → 引用图片 → 被 @ 用户头像」的顺序附带参考图；显式传入时仍会自动并入被 @ 用户头像；显式项无法读取会自动回退到自动参考图。\n- size：省略或 auto 由模型自动推荐；也支持 1024x1024、16:9、9:16、4:3、square/landscape/portrait。\n- seed：0..2147483647；prompt_extend：默认 true；force_rgba：输出透明 PNG；consistent_edit：仅单张参考图连续编辑时使用。\n模型固定为 qwen/qwen-image-3.5（写 qwen-image-3.5 也可以）。调用成功后图片已直接发出，不要再说“我来调用工具”或复述工具结果。",
            json!({
                "type":"object",
                "properties":{
                    "prompt":{"type":"string","description":"完整画面描述或编辑指令"},
                    "prompts":{"type":"array","items":{"type":"string"},"description":"多张不同画面的提示词列表（最多4条），与 prompt 二选一"},
                    "model":{"type":"string","description":"固定 qwen/qwen-image-3.5，可省略"},
                    "images":{"type":"array","items":{"type":"string"},"description":"显式参考图；通常省略以自动附带当前/引用图片与 @ 头像"},
                    "size":{"type":"string","description":"分辨率或比例：1024x1024、16:9、9:16、square、landscape、portrait 或 auto"},
                    "n":{"type":"integer","minimum":1,"maximum":6},
                    "seed":{"type":"integer","minimum":0,"maximum":2147483647},
                    "prompt_extend":{"type":"boolean"},
                    "force_rgba":{"type":"boolean"},
                    "consistent_edit":{"type":"boolean"},
                    "watermark":{"type":"boolean"}
                }
            }),
        ),
        fn_tool(
            "acumen_command",
            "把一条 acumen 插件指令当作当前提问者亲手发进当前会话（如「点歌 晴天」「统计 7」「违禁词 列表」），返回插件真正发出的内容；执行完成后不要重复发送同样的结果。",
            json!({"type":"object","properties":{"command":{"type":"string"},"reply_to":{"type":"string"},"as_peer":{"type":"boolean"}},"required":["command"]}),
        ),
        fn_tool(
            "schedule",
            "替用户安排到点要办的事，重启不丢。add 新排一条：at（北京时间 2026-10-19 08:30 或 08:30，今天/明天前缀可写）或 in_minutes；repeat=once/daily/weekly/monthly/minutes（配 every_minutes≥10，任务≥60）；内容二选一：text=到点原样发一句提醒（群里会 @ 提出的人），task=到点让本房间把这件事办一遍并把结果发回（只替号主排）。list 查看；cancel 按编号取消。",
            json!({"type":"object","properties":{"action":{"type":"string","enum":["add","list","cancel"]},"text":{"type":"string"},"task":{"type":"string"},"at":{"type":"string"},"in_minutes":{"type":"integer"},"repeat":{"type":"string","enum":["once","daily","weekly","monthly","minutes"]},"every_minutes":{"type":"integer"},"id":{"type":"integer"}},"required":["action"]}),
        ),
        fn_tool(
            "note",
            "号主的手记：跨房间、跨清空历史都留着的短清单，每轮都会带进提示词。add 记一条事实或偏好（≤300 字，不记密码/令牌）；forget 按编号删除；list 查看。只有号主能写。",
            json!({"type":"object","properties":{"action":{"type":"string","enum":["add","forget","list"]},"text":{"type":"string"},"id":{"type":"integer"}},"required":["action"]}),
        ),
        fn_tool(
            "delegate",
            "把一件相对独立的子任务交给一个全新上下文的子助手去做：子助手拥有与主房间相同的完整工具与自由（真实宿主 shell/任意路径文件/数据库/联网/群聊平台/CLI 扩展/技能），并且可以继续委派子助手；做完把结论交回。task 写清背景、要查什么、要什么结论形式。不限次数、不限时长、不限层数、不限工具输出长度。",
            json!({"type":"object","properties":{"task":{"type":"string"}},"required":["task"]}),
        ),
        fn_tool(
            "sticker",
            "共享表情库（与 ambient 共用，控制台可整理）：list 看库里全部表情与编号；send 贴一张（id，或 keyword 按标签挑一张）；save 偷图收藏（message_id + index 从 0 数，或直接给 url；note 写一句它长什么样、什么场合发）；note 给旧表情改标签（id + label）。",
            json!({"type":"object","properties":{"action":{"type":"string","enum":["list","send","save","note"]},"id":{"type":["integer","string"]},"keyword":{"type":"string"},"message_id":{"type":"string"},"index":{"type":"integer"},"url":{"type":"string"},"note":{"type":"string"},"label":{"type":"string"}},"required":["action"]}),
        ),
        fn_tool(
            "acumen_plugins",
            "查看和管理这台机器人自己的插件：list/show/defaults/diff/status 只读；enable/disable 开关插件（oai 与自身不可停用）；set 改一项配置（plugin+path+value）；reset 恢复某配置项默认。凭据/供应商/搜索后端不开放。",
            json!({"type":"object","properties":{"action":{"type":"string","enum":["list","show","defaults","diff","status","enable","disable","set","reset"]},"plugins":{"type":"array","items":{"type":"string"}},"plugin":{"type":"string"},"path":{"type":"string"},"value":{"type":"string"},"filter":{"type":"string"}},"required":["action"]}),
        ),
    ]
}

fn parse_time_text(raw: &str) -> Option<i64> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Some(if n > 1_000_000_000_000 { n / 1000 } else { n });
    }
    let off = chrono::FixedOffset::east_opt(8 * 3600)?;
    for fmt in ["%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d"] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, fmt) {
            return off
                .from_local_datetime(&naive)
                .single()
                .map(|d| d.timestamp());
        }
        if fmt == "%Y-%m-%d"
            && let Ok(date) = chrono::NaiveDate::parse_from_str(raw, fmt)
        {
            let dt = date.and_hms_opt(0, 0, 0)?;
            return off.from_local_datetime(&dt).single().map(|d| d.timestamp());
        }
    }
    None
}

async fn satori_context(
    ctx: &PluginContext,
    job: &JobEnvelope,
    state: &ToolState,
) -> Result<String, String> {
    let group = group_of(job);
    let mut params = json!({"limit": 20, "order": "desc"});
    let mut out = json!({"conversation": {"group_id": group, "channel_id": channel_of(job), "user_id": job.user_id, "message_id": job.trigger_message_id}});
    if let Ok(v) = ctx.history_query(params.clone()).await {
        let mut msgs = v.get("messages").cloned().unwrap_or(json!([]));
        if let Some(arr) = msgs.as_array_mut() {
            arr.reverse();
        }
        out["recent"] = msgs;
    } else {
        params["channel_id"] = json!(channel_of(job));
        if let Ok(v) = ctx.history_query(params).await {
            out["recent"] = v.get("messages").cloned().unwrap_or(json!([]));
        }
    }
    let mut available_tools = vec![
        "satori_read",
        "satori_history",
        "history_search",
        "satori_group",
        "satori_api",
        "satori_action",
        "satori_memo",
        "acumen_command",
        "view_image",
        "image_search",
        "sticker",
    ];
    if !state.restricted_scope {
        available_tools.extend([
            "db_query",
            "bash",
            "run_terminal",
            "read_file",
            "write_file",
            "edit",
            "glob",
            "grep",
            "schedule",
            "note",
            "delegate",
            "acumen_plugins",
        ]);
    }
    out["available_tools"] = json!(available_tools);
    Ok(clip(&out.to_string(), 9000))
}

async fn satori_read(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    state.satori_reads += 1;
    let mid = arg_str(args, "message_id");
    if mid.is_empty() {
        return Err("message_id 不能为空".into());
    }
    let channel = channel_of(job);
    let value = ctx
        .message_get(mid, Some(&channel))
        .await
        .map_err(|e| format!("读取消息失败：{}", e.message))?;
    let mut out = json!({"message_id": mid, "text": value.get("text"), "segments": value.get("segments"), "reply_to": value.get("reply_to")});
    if args
        .get("forward")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        match ctx
            .call_timeout(
                "forward_read",
                json!({"message_id": mid, "channel_id": channel}),
                20_000,
            )
            .await
        {
            Ok(forward) => {
                out["forward"] = forward;
            }
            Err(error) => {
                out["forward_error"] = json!(error.message);
            }
        }
    }
    if args.get("save").and_then(Value::as_bool).unwrap_or(false) {
        let mut files = Vec::new();
        if let Some(segs) = value.get("segments").and_then(Value::as_array) {
            for seg in segs.iter().take(4) {
                let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
                if !matches!(kind, "image" | "file" | "audio" | "video") {
                    continue;
                }
                let data = seg.get("data").cloned().unwrap_or(json!({}));
                let src = data
                    .get("src")
                    .or_else(|| data.get("file"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let name = data
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("file.bin");
                if src.starts_with("http://")
                    || src.starts_with("https://")
                    || src.starts_with("internal:")
                    || src.starts_with("base64://")
                    || src.starts_with("data:")
                {
                    let safe: String = name
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                        .take(60)
                        .collect();
                    let fname = format!(
                        "{mid}-{}",
                        if safe.is_empty() {
                            "file.bin".into()
                        } else {
                            safe
                        }
                    );
                    let rel = format!("workspace/fetched/{fname}");
                    match crate::fetch::fetch_media_to_file(ctx, src, &rel, 20 * 1024 * 1024).await
                    {
                        Ok(saved) => {
                            let bytes = saved.get("size").and_then(Value::as_u64).unwrap_or(0);
                            files.push(json!({
                                "kind": kind,
                                "path": rel,
                                "bytes": bytes,
                                "mime": saved.get("mime").cloned().unwrap_or(Value::Null)
                            }));
                        }
                        Err(error) => {
                            ctx.log("info", &format!("satori_read save 媒体失败：{error}"));
                        }
                    }
                }
            }
        }
        out["saved"] = json!(files);
    }
    if args
        .get("reactions")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && let Ok(v) = ctx
            .satori_api(
                "internal/reaction_summary",
                json!({"channel_id": channel, "message_id": mid}),
            )
            .await
    {
        out["reactions"] = v.get("result").cloned().unwrap_or(v);
    }
    Ok(clip(&out.to_string(), 10000))
}

async fn satori_history(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    let now = chrono::Utc::now().timestamp();
    let mut params = serde_json::Map::new();
    params.insert(
        "limit".into(),
        json!(
            args.get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(40)
                .clamp(1, 200)
        ),
    );
    let want_asc = !args
        .get("order")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("desc"));
    // 始终从最新往回取 N 条，再按请求顺序（默认旧→新）整理，避免默认拿到整段历史最旧的 N 条。
    params.insert("order".into(), json!("desc"));
    let all_scope =
        matches!(arg_str(args, "scope"), "all" | "全部" | "全局") || arg_bool(args, "all");
    if all_scope {
        if state.restricted_scope {
            return Err("当前调用只能查本会话记录".into());
        }
        params.insert("scope".into(), json!("all"));
        for key in ["platform", "group_id", "channel_id", "login_id"] {
            if let Some(v) = args
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                params.insert(key.to_string(), json!(v.trim()));
            }
        }
    }
    if let Some(user_id) = args
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        params.insert("user_id".into(), json!(user_id.trim()));
    } else if let Some(user_raw) = args
        .get("user")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        let wanted = user_raw.trim();
        let mut matched: Option<String> = None;
        if wanted.chars().all(|c| c.is_ascii_digit()) {
            matched = Some(wanted.to_string());
        }
        if matched.is_none() {
            let group = group_of(job);
            if !group.is_empty()
                && let Ok(list) = ctx.member_list(&group, None, false).await
                && let Some(rows) = list.get("data").and_then(Value::as_array)
            {
                for row in rows {
                    let name = row
                        .get("nick")
                        .or_else(|| row.pointer("/user/name"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if name.eq_ignore_ascii_case(wanted) {
                        matched = row
                            .pointer("/user/id")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        break;
                    }
                }
            }
        }
        if let Some(id) = matched {
            params.insert("user_id".into(), json!(id));
        } else {
            return Err(format!(
                "没有在群成员里找到「{wanted}」，请改用 user_id 数字账号"
            ));
        }
    }
    if let Some(kw) = args
        .get("keyword")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        params.insert("keyword".into(), json!(kw.trim()));
    }
    if let Some(since) = args
        .get("since")
        .and_then(Value::as_str)
        .and_then(parse_time_text)
        .or_else(|| {
            args.get("hours")
                .and_then(Value::as_u64)
                .map(|h| now - (h.min(24 * 366) as i64) * 3600)
        })
    {
        params.insert("since".into(), json!(since));
    }
    if let Some(raw) = args
        .get("before")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        if let Some(t) = parse_time_text(raw) {
            params.insert("before".into(), json!(t));
        }
    } else if let Some(raw) = args
        .get("until")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        && let Some(t) = parse_time_text(raw)
    {
        params.insert(
            "before".into(),
            json!(if !raw.contains(':') { t + 86400 } else { t }),
        );
    }
    if let Some(raw) = args
        .get("after")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        && let Some(t) = parse_time_text(raw)
    {
        params.insert("after".into(), json!(t));
    }
    let v = ctx
        .history_query(Value::Object(params))
        .await
        .map_err(|e| format!("查询历史失败：{}", e.message))?;
    let mut all = v
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if want_asc {
        all.reverse();
    }
    let total = all.len();
    let text_lines: Vec<String> = all
        .iter()
        .map(|m| {
            let ts = m.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
            let when = chrono::DateTime::from_timestamp(ts, 0)
                .map(|d| {
                    d.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            format!(
                "[{}] {}{}（{}）：{}",
                m.get("message_id").and_then(Value::as_str).unwrap_or("?"),
                if all_scope {
                    let pf = m.get("platform").and_then(Value::as_str).unwrap_or("");
                    let ch = m.get("channel_id").and_then(Value::as_str).unwrap_or("");
                    format!(" {pf}:{ch}")
                } else {
                    String::new()
                },
                m.get("user_id").and_then(Value::as_str).unwrap_or("?"),
                when,
                m.get("text").and_then(Value::as_str).unwrap_or("")
            )
        })
        .collect();
    let out = json!({
        "total": total,
        "count": text_lines.len(),
        "scope": v.get("scope").cloned().unwrap_or_else(|| json!(if all_scope { "all" } else { "current" })),
        "messages": all,
        "transcript": text_lines
    });
    Ok(clip(&out.to_string(), 16000))
}

async fn history_search_tool(
    ctx: &PluginContext,
    args: &Value,
    restricted: bool,
) -> Result<String, String> {
    let query = arg_str(args, "query").trim();
    if query.is_empty() {
        return Err("query 不能为空".into());
    }
    let now = chrono::Utc::now().timestamp();
    let mut params = serde_json::Map::new();
    params.insert("query".into(), json!(query));
    if matches!(arg_str(args, "scope"), "all" | "全部" | "全局") || arg_bool(args, "all") {
        if restricted {
            return Err("当前调用只能检索本会话记录".into());
        }
        params.insert("scope".into(), json!("all"));
    }
    for key in ["platform", "login_id", "group_id", "channel_id", "mode"] {
        if let Some(v) = args
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            params.insert(key.to_string(), json!(v.trim()));
        }
    }
    params.insert(
        "limit".into(),
        json!(
            args.get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(8)
                .clamp(1, 20)
        ),
    );
    if let Some(uid) = args
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        params.insert("user_id".into(), json!(uid.trim()));
    }
    if let Some(kind) = args
        .get("kind")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        params.insert("kind".into(), json!(kind.trim()));
    }
    let since = args
        .get("since")
        .and_then(Value::as_str)
        .and_then(parse_time_text)
        .or_else(|| {
            args.get("hours")
                .and_then(Value::as_u64)
                .map(|h| now - (h.min(24 * 366) as i64) * 3600)
        });
    if let Some(s) = since {
        params.insert("since".into(), json!(s));
    }
    if let Some(raw) = args.get("until").and_then(Value::as_str)
        && let Some(t) = parse_time_text(raw)
    {
        params.insert(
            "until".into(),
            json!(if !raw.contains(':') { t + 86400 } else { t }),
        );
    }
    let v = ctx
        .history_search(Value::Object(params))
        .await
        .map_err(|e| format!("检索历史失败：{}", e.message))?;
    let results = v
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let tz = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    let mut lines = Vec::new();
    let mut compact = Vec::new();
    for r in results.iter().take(20) {
        let ts = r.get("ts").and_then(Value::as_i64).unwrap_or(0);
        let when = chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.with_timezone(&tz).format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let sender = r
            .get("sender")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("未知群友");
        let uid = r.get("user_id").and_then(Value::as_str).unwrap_or("");
        let snippet: String = r
            .get("snippet")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<String>()
            })
            .unwrap_or_else(|| {
                r.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            });
        let snippet: String = snippet.replace('\n', " ").chars().take(160).collect();
        let source = {
            let g = r.get("group_name").and_then(Value::as_str).unwrap_or("");
            let c = r.get("channel_name").and_then(Value::as_str).unwrap_or("");
            if !g.is_empty() {
                g.to_string()
            } else if !c.is_empty() {
                c.to_string()
            } else {
                String::new()
            }
        };
        lines.push(format!("[{when}] {sender}（{uid}）：{snippet}"));
        compact.push(json!({"id": r.get("id"), "message_id": r.get("message_id"), "ts": ts, "sender": sender, "user_id": uid, "source": source, "snippet": snippet, "text": r.get("text").and_then(Value::as_str).unwrap_or("").chars().take(400).collect::<String>()}));
    }
    let out = json!({"query": query, "count": compact.len(), "relaxed": v.get("relaxed"), "transcript": lines, "results": compact});
    Ok(clip(&out.to_string(), 9000))
}

async fn satori_group(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
) -> Result<String, String> {
    let group = group_of(job);
    if group.is_empty() {
        return Err("satori_group 只能在群里使用".into());
    }
    let what = arg_str(args, "what");
    let value = match what {
        "files" => {
            let mut p = json!({"guild_id": group});
            if let Some(k) = args
                .get("keyword")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                let mut params = p.clone();
                params["word"] = json!(k);
                params["count"] = json!(50);
                ctx.satori_api("internal/group_file_search", params).await
            } else {
                if let Some(f) = args
                    .get("folder_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    p["folder_id"] = json!(f);
                }
                ctx.satori_api("internal/group_file_list", p).await
            }
        }
        "essences" => {
            let mut p = json!({"guild_id": group});
            if let Some(n) = args.get("next").and_then(Value::as_u64) {
                p["page"] = json!(n);
            }
            ctx.satori_api("internal/group_essence_list", p).await
        }
        "bulletins" => {
            ctx.satori_api("internal/group_bulletin_get", json!({"guild_id": group}))
                .await
        }
        "honors" => {
            ctx.satori_api("internal/group_honor", json!({"guild_id": group}))
                .await
        }
        "detail" => {
            ctx.satori_api("guild.get", json!({"guild_id": group}))
                .await
        }
        "members" => {
            let next = args
                .get("next")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            ctx.member_list(&group, next, false).await
        }
        "member" => {
            let uid = arg_str(args, "user_id");
            if uid.is_empty() {
                return Err("member 需要 user_id".into());
            }
            ctx.member_get(&group, uid).await
        }
        "requests" => {
            ctx.satori_api("internal/request_list", json!({"refresh": true}))
                .await
        }
        other => return Err(format!("不认识的 what：{other}")),
    }
    .map_err(|e| e.message.to_string())?;
    Ok(clip(&value.to_string(), 10000))
}

async fn satori_api_tool(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("list");
    let req_login = args
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let req_platform = args
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let req_adapter = args.get("adapter").and_then(Value::as_str).unwrap_or("");
    match action {
        "logins" | "accounts" | "platforms" => {
            let v = ctx
                .call_timeout("satori_logins", json!({}), 15_000)
                .await
                .map_err(|e| format!("读取账号失败：{} {}", e.code, e.message))?;
            let mut out = Vec::new();
            if let Some(conns) = v.get("connections").and_then(Value::as_array) {
                for c in conns {
                    let cap = c.get("capabilities").cloned().unwrap_or(Value::Null);
                    let count = |key: &str| {
                        cap.get(key)
                            .and_then(Value::as_array)
                            .map(|a| a.len())
                            .unwrap_or(0)
                    };
                    out.push(json!({
                        "login_id": c.get("login_id"),
                        "platform": c.get("platform"),
                        "adapter": c.get("adapter"),
                        "self_id": c.get("self_id"),
                        "online": c.get("online"),
                        "events_live": c.get("events_live"),
                        "capabilities_stale": c.get("capabilities_stale"),
                        "methods_count": count("methods"),
                        "actions_count": count("actions"),
                        "catalog_total": cap.get("action_catalog").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0),
                        "limits": cap.get("limits"),
                        "profile": c.get("platform_profile"),
                    }));
                }
            }
            Ok(clip(
                &json!({"connections": out, "count": out.len()}).to_string(),
                12000,
            ))
        }
        "list" | "describe" => {
            let caps = ctx
                .capabilities(req_login, req_platform)
                .await
                .map_err(|e| e.message.to_string())?;
            if caps.get("available").and_then(Value::as_bool) != Some(true)
                || caps.get("capabilities").is_none_or(Value::is_null)
            {
                return Ok(clip(
                    &json!({
                        "available": false,
                        "login_id": caps.get("login_id"),
                        "platform": caps.get("platform"),
                        "adapter": caps.get("adapter"),
                        "online": caps.get("online"),
                        "note": "该账号能力快照尚未就绪或账号未连接；可用 action=logins 查看在线账号"
                    })
                    .to_string(),
                    4000,
                ));
            }
            let cap = caps.get("capabilities").cloned().unwrap_or(Value::Null);
            let catalog = cap
                .get("action_catalog")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let conn = json!({
                "login_id": caps.get("login_id"),
                "platform": caps.get("platform"),
                "adapter": caps.get("adapter"),
                "online": caps.get("online"),
                "stale": caps.get("stale"),
            });
            if action == "describe" {
                let method = arg_str(args, "method");
                if method.is_empty() {
                    return Err("describe 需要 method".into());
                }
                let bare = method.trim_start_matches("internal/");
                if let Some(found) = catalog.iter().find(|e| {
                    e.get("name")
                        .and_then(Value::as_str)
                        .map(|n| n == method || n.trim_start_matches("internal/") == bare)
                        .unwrap_or(false)
                }) {
                    return Ok(clip(
                        &json!({"connection": conn, "entry": found, "call_hint": format!("satori_api action=call method={}", found.get("name").and_then(Value::as_str).unwrap_or(bare))}).to_string(),
                        6000,
                    ));
                }
                if cap
                    .get("methods")
                    .and_then(Value::as_array)
                    .is_some_and(|a| {
                        a.iter()
                            .any(|m| m.as_str().is_some_and(|m| m == method || m == bare))
                    })
                {
                    return Ok(json!({
                        "connection": conn,
                        "entry": {"name": method, "kind": "read", "params": "", "mutating": false, "note": "standard Satori method"},
                        "call_hint": format!("satori_api action=call method={method}")
                    })
                    .to_string());
                }
                let mut suggestions: Vec<String> = catalog
                    .iter()
                    .filter_map(|e| e.get("name").and_then(Value::as_str))
                    .filter(|n| {
                        let lower = n.to_lowercase();
                        let q = bare.to_lowercase();
                        lower.contains(&q)
                            || q.split(['_', '.'])
                                .any(|part| part.len() > 1 && lower.contains(part))
                    })
                    .take(12)
                    .map(str::to_string)
                    .collect();
                if cap
                    .get("methods")
                    .and_then(Value::as_array)
                    .is_some_and(|a| {
                        a.iter().any(|m| {
                            m.as_str()
                                .is_some_and(|m| m.to_lowercase().contains(&bare.to_lowercase()))
                        })
                    })
                {
                    suggestions.push(method.to_string());
                }
                return Ok(json!({"connection": conn, "found": false, "method": method, "suggestions": suggestions}).to_string());
            }
            let keyword = arg_str(args, "keyword").to_lowercase();
            let kind_filter = arg_str(args, "kind").to_lowercase();
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(80)
                .clamp(1, 200) as usize;
            let mut entries = Vec::new();
            let mut methods = Vec::new();
            let mut total_matched = 0usize;
            for e in &catalog {
                let name = e.get("name").and_then(Value::as_str).unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                let kind = e.get("kind").and_then(Value::as_str).unwrap_or("");
                if !kind_filter.is_empty() {
                    let hit = match kind_filter.as_str() {
                        "read" => matches!(kind, "read" | "query" | "action"),
                        "write" => {
                            matches!(kind, "write" | "manage" | "mutating" | "destructive")
                                || e.get("mutating").and_then(Value::as_bool) == Some(true)
                        }
                        other => kind.eq_ignore_ascii_case(other),
                    };
                    if !hit {
                        continue;
                    }
                }
                if !keyword.is_empty() {
                    let hay = format!(
                        "{} {} {}",
                        name,
                        e.get("params").and_then(Value::as_str).unwrap_or(""),
                        e.get("note").and_then(Value::as_str).unwrap_or("")
                    )
                    .to_lowercase();
                    if !keyword.split_whitespace().all(|w| hay.contains(w)) {
                        continue;
                    }
                }
                total_matched += 1;
                if entries.len() >= limit {
                    continue;
                }
                methods.push(name.to_string());
                entries.push(json!({
                    "name": name,
                    "kind": kind,
                    "params": e.get("params").and_then(Value::as_str).unwrap_or(""),
                    "mutating": e.get("mutating").and_then(Value::as_bool).unwrap_or(false),
                    "note": e.get("note").and_then(Value::as_str).unwrap_or(""),
                }));
            }
            Ok(clip(
                &json!({
                    "connection": conn,
                    "methods": methods,
                    "entries": entries,
                    "count": entries.len(),
                    "total_matched": total_matched,
                    "catalog_total": catalog.len(),
                    "truncated": total_matched > entries.len(),
                    "hint": "call 时 method 直接写 entries 里的 name；QQ 平台专有动作会自动走 internal/ 路由"
                })
                .to_string(),
                14000,
            ))
        }
        "call" => {
            let method = arg_str(args, "method");
            if method.is_empty() {
                return Err("method 不能为空".into());
            }
            let mut params = args.get("params").cloned().unwrap_or_else(|| json!({}));
            if !params.is_object() {
                return Err("params 必须是对象".into());
            }
            let timeout_secs = args
                .get("timeout_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(30)
                .clamp(1, 120);
            let mut host = json!({
                "method": method,
                "params": params,
                "timeout_seconds": timeout_secs,
            });
            if state.restricted_scope {
                host["scope"] = json!("grant");
            }
            if let Some(login) = req_login {
                host["login_id"] = json!(login.trim());
            }
            if let Some(platform) = req_platform {
                host["platform"] = json!(platform.trim());
            }
            if !req_adapter.is_empty() {
                host["adapter"] = json!(req_adapter);
            }
            state.satori_actions += 1;
            let v = ctx
                .call_timeout("satori_api", host, timeout_secs * 1000 + 6_000)
                .await
                .map_err(|e| format!("{} {}", e.code, e.message))?;
            let _ = &mut params;
            let _ = job;
            Ok(clip(&v.to_string(), 14000))
        }
        "fetch" => {
            let resource = arg_str(args, "resource");
            if !(resource.starts_with("http://")
                || resource.starts_with("https://")
                || resource.starts_with("internal:")
                || resource.starts_with("base64://")
                || resource.starts_with("data:"))
            {
                return Err("resource 需要 http(s)、internal:、base64:// 或 data: 链接".into());
            }
            let name = arg_str(args, "name");
            let safe: String = name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                .take(60)
                .collect();
            let fname = if safe.is_empty() {
                format!("fetched-{}.bin", chrono::Utc::now().timestamp_millis())
            } else {
                safe
            };
            let rel = format!("workspace/fetched/{fname}");
            let saved =
                crate::fetch::fetch_media_to_file(ctx, resource, &rel, 64 * 1024 * 1024).await?;
            let bytes = saved.get("size").and_then(Value::as_u64).unwrap_or(0);
            Ok(json!({
                "ok": true,
                "path": rel,
                "bytes": bytes,
                "mime": saved.get("mime").cloned().unwrap_or(Value::Null)
            })
            .to_string())
        }
        other => Err(format!("未知 satori_api action：{other}")),
    }
}

async fn satori_action(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    job: &JobEnvelope,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    state.satori_actions += 1;
    let req = args.get("request").cloned().unwrap_or(json!({}));
    let action = req.get("action").and_then(Value::as_str).unwrap_or("");
    let group = group_of(job);
    match action {
        "send" | "message" => {
            let mut receipts = Vec::new();
            if let Some(content) = req
                .get("content")
                .or_else(|| req.get("raw_content"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                let sent = ctx.send_content(content).await.map_err(|e| e.message)?;
                return Ok(json!({
                    "ok": true,
                    "action": "send",
                    "receipts": [{"kind": "xml", "ids": sent.message_ids}]
                })
                .to_string());
            }
            if let Some(parts) = req.get("parts").and_then(Value::as_array) {
                let mut xml = String::new();
                let mut media_sent = 0usize;
                for part in parts {
                    let kind = part.get("type").and_then(Value::as_str).unwrap_or("");
                    match kind {
                        "text" => xml.push_str(
                            part.get("text")
                                .or_else(|| part.get("data"))
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                        ),
                        "at" => {
                            let uid = part.get("user_id").and_then(Value::as_str).unwrap_or("");
                            if !uid.is_empty() {
                                xml.push_str(&format!("<at id=\"{uid}\"/>"));
                            }
                        }
                        "face" => {
                            let id = part
                                .get("id")
                                .and_then(|v| {
                                    v.as_str()
                                        .map(str::to_string)
                                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                                })
                                .unwrap_or_default();
                            if !id.is_empty() {
                                xml.push_str(&format!("<face id=\"{id}\"/>"));
                            }
                        }
                        "image" | "audio" | "video" | "file" | "sticker" => {
                            if !xml.trim().is_empty() {
                                let sent = ctx.send_content(&xml).await.map_err(|e| e.message)?;
                                receipts.push(json!({"kind": "text", "ids": sent.message_ids}));
                                xml.clear();
                            }
                            if kind == "sticker"
                                && let Some(raw_id) = part.get("id").filter(|v| !v.is_null())
                            {
                                let id_num = raw_id
                                    .as_u64()
                                    .and_then(|n| u32::try_from(n).ok())
                                    .or_else(|| {
                                        raw_id.as_str().and_then(|s| {
                                            s.trim().trim_start_matches('#').parse::<u32>().ok()
                                        })
                                    });
                                if let Some(id) = id_num {
                                    match ctx.call_timeout("sticker_export", json!({"id": id}), 10_000).await {
                                            Ok(exported) => {
                                                let params = json!({"path": exported.get("path"), "name": exported.get("name"), "mime": exported.get("mime"), "image": true, "sticker": true});
                                                match ctx.call_timeout("send_file", params, 60_000).await {
                                                    Ok(v) => { receipts.push(json!({"kind": "sticker", "id": id, "label": exported.get("label"), "ids": v.get("message_ids")})); media_sent += 1; }
                                                    Err(e) => receipts.push(json!({"kind": "sticker", "id": id, "error": e.message})),
                                                }
                                            }
                                            Err(e) => receipts.push(json!({"kind": "sticker", "id": id, "error": e.message})),
                                        }
                                    continue;
                                }
                            }
                            let source = part
                                .get("source")
                                .or_else(|| part.get("url"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if source.is_empty() {
                                continue;
                            }
                            let mut downloaded: Option<std::path::PathBuf> = None;
                            let rel = if source.starts_with("http://")
                                || source.starts_with("https://")
                                || source.starts_with("internal:")
                                || source.starts_with("base64://")
                                || source.starts_with("data:")
                            {
                                let tmp_rel = crate::fetch::temp_rel("send", "bin");
                                match crate::fetch::fetch_media_to_file(
                                    ctx,
                                    source,
                                    &tmp_rel,
                                    64 * 1024 * 1024,
                                )
                                .await
                                {
                                    Ok(_) => {
                                        downloaded = Some(ctx.data_dir().join(&tmp_rel));
                                        tmp_rel
                                    }
                                    Err(e) => {
                                        receipts.push(json!({"kind": kind, "error": e}));
                                        continue;
                                    }
                                }
                            } else {
                                let raw = source.trim();
                                let mut found = None;
                                if raw.starts_with("workspace/")
                                    && ctx.data_dir().join(raw).is_file()
                                {
                                    found = Some(raw.to_string());
                                }
                                if found.is_none()
                                    && !raw.starts_with("workspace/")
                                    && crate::local::workspace_path(ctx, raw).is_ok()
                                {
                                    found =
                                        Some(format!("workspace/{}", raw.trim_start_matches('/')));
                                }
                                if found.is_none() {
                                    let inbox_name = raw.strip_prefix("inbox/").unwrap_or(raw);
                                    if crate::attachments::inbox_path(ctx, inbox_name).is_some() {
                                        found = Some(format!("inbox/{inbox_name}"));
                                    }
                                }
                                if found.is_none()
                                    && raw.starts_with("cache/")
                                    && ctx.data_dir().join(raw).is_file()
                                {
                                    found = Some(raw.to_string());
                                }
                                match found {
                                    Some(rel) => rel,
                                    None => {
                                        receipts.push(json!({"kind": kind, "error": format!("找不到本地文件：{raw}")}));
                                        continue;
                                    }
                                }
                            };
                            let (mut name, mut mime, flag) = match kind {
                                "image" | "sticker" => ("image.png", "image/png", "image"),
                                "audio" => ("audio.mp3", "audio/mpeg", "audio"),
                                "video" => ("video.mp4", "video/mp4", "video"),
                                _ => ("file.bin", "application/octet-stream", "file"),
                            };
                            if matches!(kind, "image" | "sticker")
                                && let Some((sniffed_name, sniffed_mime)) =
                                    crate::fetch::sniff_image(&ctx.data_dir().join(&rel))
                            {
                                name = sniffed_name;
                                mime = sniffed_mime;
                            }
                            let mut params = json!({"path": rel, "name": name, "mime": mime});
                            if flag == "image" {
                                params["image"] = json!(true);
                            }
                            if kind == "sticker" {
                                params["sticker"] = json!(true);
                            }
                            if flag == "audio" {
                                params["audio"] = json!(true);
                            }
                            if flag == "video" {
                                params["video"] = json!(true);
                            }
                            let send_result = ctx.call_timeout("send_file", params, 60_000).await;
                            if let Some(path) = downloaded {
                                let safe_remove = match &send_result {
                                    Ok(_) => true,
                                    Err(e) => !matches!(
                                        e.code.as_str(),
                                        "timeout"
                                            | "closed"
                                            | "send_unknown"
                                            | "job_cancelled"
                                            | "job_expired"
                                            | "stale_token"
                                    ),
                                };
                                if safe_remove {
                                    let _ = std::fs::remove_file(path);
                                }
                            }
                            match send_result {
                                Ok(v) => {
                                    receipts
                                        .push(json!({"kind": kind, "ids": v.get("message_ids")}));
                                    media_sent += 1;
                                }
                                Err(e) => receipts.push(json!({"kind": kind, "error": e.message})),
                            }
                            let _ = media_sent;
                        }
                        _ => {}
                    }
                }
                if !xml.trim().is_empty() {
                    let sent = ctx.send_content(&xml).await.map_err(|e| e.message)?;
                    receipts.push(json!({"kind": "text", "ids": sent.message_ids}));
                }
                return Ok(json!({"ok": true, "action": "send", "receipts": receipts}).to_string());
            }
            let text = req.get("text").and_then(Value::as_str).unwrap_or("");
            if text.trim().is_empty() {
                return Err("send 需要 text 或 parts".into());
            }
            let receipt = ctx.send_text(text).await.map_err(|e| e.message)?;
            Ok(json!({"ok": true, "action": "send", "receipt_id": receipt.receipt_id, "ids": receipt.message_ids}).to_string())
        }
        "recall" => {
            let mid = req.get("message_id").and_then(Value::as_str).unwrap_or("");
            if mid.is_empty() {
                return Err("recall 需要 message_id".into());
            }
            ctx.recall_message(mid).await.map_err(|e| e.message)?;
            Ok(json!({"ok": true, "action": "recall", "message_id": mid}).to_string())
        }
        "mute" | "kick" => {
            if group.is_empty() {
                return Err(format!("{action} 只能在群里执行"));
            }
            let mut users: Vec<String> = req
                .get("user_ids")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if let Some(u) = req
                .get("user_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                && !users.contains(&u.to_string())
            {
                users.push(u.to_string());
            }
            if users.is_empty() {
                return Err(format!("{action} 需要 user_id 或 user_ids"));
            }
            let minutes = req
                .get("minutes")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .clamp(1, 43200);
            let mut results = Vec::new();
            for uid in users {
                let op = format!("oai-{action}:{group}:{uid}:{}", job.id);
                let res = ctx
                    .group_action(
                        action,
                        &group,
                        &uid,
                        if action == "mute" {
                            Some(minutes)
                        } else {
                            None
                        },
                        &op,
                    )
                    .await;
                match res {
                    Ok(_) => results.push(json!({"user_id": uid, "ok": true})),
                    Err(e) => {
                        results.push(json!({"user_id": uid, "ok": false, "error": e.message}))
                    }
                }
            }
            Ok(json!({"ok": results.iter().all(|r| r.get("ok") == Some(&json!(true))), "action": action, "results": results}).to_string())
        }
        "rename_group" => {
            if group.is_empty() {
                return Err("rename_group 只能在群里执行".into());
            }
            let name = req.get("name").and_then(Value::as_str).unwrap_or("").trim();
            if name.is_empty() {
                return Err("name 不能为空".into());
            }
            let v = ctx
                .satori_api("guild.update", json!({"guild_id": group, "name": name}))
                .await
                .map_err(|e| e.message)?;
            Ok(json!({"ok": true, "action": "rename_group", "result": v.get("result").cloned().unwrap_or(v)}).to_string())
        }
        "essence" => {
            let mid = req.get("message_id").and_then(Value::as_str).unwrap_or("");
            if group.is_empty() || mid.is_empty() {
                return Err("essence 需要群与 message_id".into());
            }
            let remove = req.get("remove").and_then(Value::as_bool).unwrap_or(false);
            let v = ctx
                .satori_api(
                    "internal/essence",
                    json!({"guild_id": group, "message_id": mid, "remove": remove}),
                )
                .await
                .map_err(|e| e.message)?;
            Ok(json!({"ok": true, "action": "essence", "result": v.get("result").cloned().unwrap_or(v)}).to_string())
        }
        "card" => {
            let uid = req
                .get("user_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&job.user_id);
            let card = req.get("card").and_then(Value::as_str).unwrap_or("");
            let v = ctx
                .satori_api(
                    "internal/card",
                    json!({"guild_id": group, "user_id": uid, "card": card}),
                )
                .await
                .map_err(|e| e.message)?;
            Ok(json!({"ok": true, "action": "card", "result": v.get("result").cloned().unwrap_or(v)}).to_string())
        }
        "approve" => {
            let mid = req.get("message_id").and_then(Value::as_str).unwrap_or("");
            let approve = req.get("approve").and_then(Value::as_bool).unwrap_or(true);
            let mut p = json!({"message_id": mid, "approve": approve});
            if let Some(c) = req
                .get("comment")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                p["comment"] = json!(c);
            }
            let v = ctx
                .satori_api("guild.member.approve", p)
                .await
                .map_err(|e| e.message)?;
            Ok(json!({"ok": true, "action": "approve", "result": v.get("result").cloned().unwrap_or(v)}).to_string())
        }
        "capability" => {
            let v = ctx.capabilities(None, None).await.map_err(|e| e.message)?;
            let keyword = req
                .get("keyword")
                .or_else(|| req.get("params").and_then(|p| p.get("keyword")))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let root = v.get("capabilities").cloned().unwrap_or(v);
            let mut names = Vec::new();
            if let Some(cat) = root.get("action_catalog").and_then(Value::as_array) {
                for e in cat {
                    let hay = format!(
                        "{} {} {}",
                        e.get("name").and_then(Value::as_str).unwrap_or(""),
                        e.get("params").and_then(Value::as_str).unwrap_or(""),
                        e.get("note").and_then(Value::as_str).unwrap_or("")
                    )
                    .to_lowercase();
                    if keyword.is_empty() || keyword.split_whitespace().any(|w| hay.contains(w)) {
                        names.push(e.clone());
                    }
                    if names.len() >= 40 {
                        break;
                    }
                }
            }
            Ok(json!({"ok": true, "capabilities": names}).to_string())
        }
        other => {
            let _ = cfg;
            Err(format!(
                "不认识的 satori_action：{other}（支持 send/recall/mute/kick/rename_group/essence/card/approve/capability）"
            ))
        }
    }
}

async fn memo_load(ctx: &PluginContext, group: &str) -> Value {
    ctx.kv_get(&format!("memo:{group}"))
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({"people": {}, "notes": []}))
}

async fn satori_memo(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
) -> Result<String, String> {
    let group = group_of(job);
    if group.is_empty() {
        return Err("satori_memo 只能在群里用".into());
    }
    let mut memo = memo_load(ctx, &group).await;
    if !memo.get("people").map(Value::is_object).unwrap_or(false) {
        memo["people"] = json!({});
    }
    if !memo.get("notes").map(Value::is_array).unwrap_or(false) {
        memo["notes"] = json!([]);
    }
    let mut changes = 0usize;
    if let Some(people) = args.get("people").and_then(Value::as_array) {
        for p in people.iter().take(8) {
            let uid = p
                .get("user_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if uid.is_empty() {
                continue;
            }
            let entry = memo["people"]
                .as_object_mut()
                .unwrap()
                .entry(uid.to_string())
                .or_insert_with(|| json!({"first_seen": chrono::Utc::now().timestamp()}));
            if let Some(note) = p.get("note").and_then(Value::as_str) {
                entry["note"] = json!(note.chars().take(120).collect::<String>());
                entry["note_at"] = json!(chrono::Utc::now().timestamp());
                changes += 1;
            }
            if let Some(addr) = p.get("address").and_then(Value::as_str) {
                entry["address"] = json!(addr.chars().take(30).collect::<String>());
                changes += 1;
            }
        }
    }
    if let Some(notes) = args.get("notes").and_then(Value::as_array) {
        for note in notes.iter().take(8) {
            if let Some(text) = note.as_str() {
                let text = text.trim().chars().take(100).collect::<String>();
                if !text.is_empty()
                    && !memo["notes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|n| n.get("text").and_then(Value::as_str) == Some(text.as_str()))
                {
                    memo["notes"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"text": text, "at": chrono::Utc::now().timestamp()}));
                    changes += 1;
                }
            }
        }
        let arr = memo["notes"].as_array_mut().unwrap();
        while arr.len() > 24 {
            arr.remove(0);
        }
    }
    for uid in args
        .get("forget_people")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if memo["people"]
            .as_object_mut()
            .unwrap()
            .remove(uid)
            .is_some()
        {
            changes += 1;
        }
    }
    if let Some(forget) = args.get("forget_notes").and_then(Value::as_array) {
        let keys: Vec<String> = forget
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let before = memo["notes"].as_array().unwrap().len();
        memo["notes"].as_array_mut().unwrap().retain(|n| {
            !keys.iter().any(|k| {
                n.get("text")
                    .and_then(Value::as_str)
                    .map(|t| t.contains(k))
                    .unwrap_or(false)
            })
        });
        changes += before - memo["notes"].as_array().unwrap().len();
    }
    ctx.kv_set(&format!("memo:{group}"), memo)
        .await
        .map_err(|e| e.message)?;
    Ok(format!("已更新本群熟人记忆（{changes} 处改动）。"))
}

pub async fn memo_prompt(ctx: &PluginContext, group: &str) -> String {
    if group.is_empty() {
        return String::new();
    }
    let memo = memo_load(ctx, group).await;
    let mut lines = Vec::new();
    if let Some(people) = memo.get("people").and_then(Value::as_object) {
        for (uid, entry) in people {
            let note = entry.get("note").and_then(Value::as_str).unwrap_or("");
            let addr = entry.get("address").and_then(Value::as_str).unwrap_or("");
            let mut bits = Vec::new();
            if !addr.is_empty() {
                bits.push(format!("称呼「{addr}」"));
            }
            if !note.is_empty() {
                bits.push(note.to_string());
            }
            if !bits.is_empty() {
                lines.push(format!("- {uid}：{}", bits.join("；")));
            }
        }
    }
    if let Some(notes) = memo.get("notes").and_then(Value::as_array) {
        for n in notes {
            if let Some(t) = n.get("text").and_then(Value::as_str) {
                let at = n.get("at").and_then(Value::as_i64).unwrap_or(0);
                let days = ((chrono::Utc::now().timestamp() - at).max(0)) / 86400;
                if days <= 60 {
                    lines.push(format!("- 群里旧事：{t}"));
                }
            }
        }
    }
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "## 本群熟人记忆（供参考，别生硬背出来）\n{}",
        lines.join("\n")
    )
}

async fn view_image(
    ctx: &PluginContext,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    let source = arg_str(args, "source");
    if source.is_empty() {
        return Err("source 不能为空".into());
    }
    let bytes: Vec<u8>;

    let mime: String = if source.starts_with("http://")
        || source.starts_with("https://")
        || source.starts_with("internal:")
        || source.starts_with("base64://")
        || source.starts_with("data:")
    {
        bytes = crate::fetch::fetch_media_bytes(ctx, source, "view", 8 * 1024 * 1024)
            .await
            .map_err(|e| format!("下载图片失败：{e}"))?;
        if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            "image/png".into()
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            "image/jpeg".into()
        } else if bytes.starts_with(b"GIF8") {
            "image/gif".into()
        } else if bytes.starts_with(b"RIFF") {
            "image/webp".into()
        } else {
            "image/png".into()
        }
    } else {
        let raw = source.trim();
        let path = if let Some(rest) = raw.strip_prefix("inbox/") {
            crate::attachments::inbox_path(ctx, rest)
                .ok_or_else(|| format!("收件箱里找不到图片「{rest}」"))?
        } else {
            let mut found = None;
            let mut candidates = vec![raw.to_string()];
            if let Some(rest) = raw.strip_prefix("workspace/") {
                candidates.push(rest.to_string());
            }
            for cand in &candidates {
                if let Ok(p) = crate::local::workspace_path(ctx, cand) {
                    found = Some(p);
                    break;
                }
            }
            if found.is_none()
                && let Some(p) = crate::attachments::inbox_path(ctx, raw)
            {
                found = Some(p);
            }
            found.ok_or_else(|| {
                format!("图片不存在：{raw}（可给公网链接、收件箱附件名或工作区相对路径）")
            })?
        };
        let meta = std::fs::metadata(&path).map_err(|e| format!("图片不存在：{e}"))?;
        if meta.len() > 8_000_000 {
            return Err("图片太大（超过 8 MB）".into());
        }
        bytes = std::fs::read(&path).map_err(|e| format!("读图失败：{e}"))?;
        let lower = raw.to_lowercase();
        if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
            "image/jpeg".into()
        } else if lower.ends_with(".gif") {
            "image/gif".into()
        } else if lower.ends_with(".webp") {
            "image/webp".into()
        } else {
            "image/png".into()
        }
    };
    if bytes.is_empty() {
        return Err("图片是空的".into());
    }
    // 解码并缩到最长边 1280，统一转 PNG，避免模型拒收 GIF。
    let resized = (|| -> Result<Vec<u8>, String> {
        let mut img = image::load_from_memory(&bytes).map_err(|e| format!("图片解码失败：{e}"))?;
        if img.width() > 1280 || img.height() > 1280 {
            img = img.thumbnail(1280, 1280);
        }
        let mut png = std::io::Cursor::new(Vec::new());
        use image::ImageEncoder as _;
        let rgb = img.to_rgb8();
        let enc = image::codecs::png::PngEncoder::new(&mut png);
        enc.write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
        Ok(png.into_inner())
    })();
    let (data, out_mime) = match resized {
        Ok(png) => (png, "image/png".to_string()),
        Err(error) => return Err(error),
    };
    let _ = mime;
    let data_url = format!(
        "data:{};base64,{}",
        out_mime,
        base64::engine::general_purpose::STANDARD.encode(&data)
    );
    state.pending_images.push(data_url);
    state.images_viewed += 1;
    Ok(format!(
        "已附上图片：{source}（{}×{}，下一条消息会直接看到）",
        image::load_from_memory(&data)
            .map(|i| i.width())
            .unwrap_or(0),
        image::load_from_memory(&data)
            .map(|i| i.height())
            .unwrap_or(0)
    ))
}

async fn image_generate(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    job: &JobEnvelope,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    if job
        .payload
        .get("agent")
        .and_then(Value::as_str)
        .is_some_and(|profile| profile.eq_ignore_ascii_case("ambient"))
        && job
            .payload
            .get("image_generation_enabled")
            .and_then(Value::as_bool)
            != Some(true)
    {
        return Err("当前 Ambient 配置未启用图像生成".into());
    }
    let mut extra_notes: Vec<String> = Vec::new();
    // 模型参数可能是 qwen/qwen-image-3.5、qwen-image-3.5、Qwen-Image-3.5 等写法：
    // 统一规范到唯一受支持的模型，其它模型名回退默认并说明，而不是让整次画图失败。
    let requested_model = args
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            job.payload
                .get("image_model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let (model_spec, model_note) = crate::media::canonical_image_model_spec(requested_model);
    if let Some(note) = model_note {
        extra_notes.push(note);
    }
    let mut base = crate::media::ImageOptions::default();
    base.size = args
        .get("size")
        .or_else(|| args.get("aspect_ratio"))
        .or_else(|| args.get("ratio"))
        .or_else(|| args.get("resolution"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(n) = args
        .get("n")
        .or_else(|| args.get("count"))
        .or_else(|| args.get("num_images"))
        .and_then(value_as_u64)
    {
        base.n = (n as u32).clamp(1, 6);
    }
    if let Some(seed) = args.get("seed").and_then(value_as_u64) {
        base.seed = Some(seed.min(2_147_483_647) as u32);
    }
    if let Some(v) = args.get("prompt_extend").and_then(value_as_bool) {
        base.prompt_extend = v;
    }
    if let Some(v) = args
        .get("force_rgba")
        .or_else(|| args.get("transparent"))
        .and_then(value_as_bool)
    {
        base.force_rgba = v;
    }
    if let Some(v) = args.get("consistent_edit").and_then(value_as_bool) {
        base.consistent_edit = v;
    }
    if let Some(v) = args.get("watermark").and_then(value_as_bool) {
        base.watermark = v;
    }
    let prompts = image_tool_prompts(args);
    if prompts.is_empty() {
        return Err(
            "没说画什么：请提供 image_generate 的 prompt（完整画面描述，例如画什么、风格、画面文字、主体关系）后再调用"
                .into(),
        );
    }
    // 参考图：显式传入时以显式列表 + 被 @ 用户头像为准；显式不可读时回退到自动参考图。
    let auto_refs = crate::image_refs::payload_refs(&job.payload);
    let explicit_sources = image_tool_sources(
        args,
        &["images", "image", "references", "refs", "reference_images"],
    );
    let (planned, fallback_refs): (
        Vec<crate::image_refs::RefInput>,
        Vec<crate::image_refs::RefInput>,
    ) = if explicit_sources.is_empty() {
        (auto_refs, Vec::new())
    } else {
        let avatar_refs: Vec<crate::image_refs::RefInput> = auto_refs
            .iter()
            .filter(|r| r.origin == crate::image_refs::RefOrigin::PayloadAvatar)
            .cloned()
            .collect();
        let mut planned: Vec<crate::image_refs::RefInput> = explicit_sources
            .into_iter()
            .enumerate()
            .map(|(i, source)| crate::image_refs::RefInput {
                source,
                label: format!("指定参考图{}", i + 1),
                origin: crate::image_refs::RefOrigin::Explicit,
            })
            .collect();
        planned.extend(avatar_refs);
        (planned, auto_refs)
    };
    let payload_agent = job
        .payload
        .get("agent")
        .and_then(Value::as_str)
        .unwrap_or("image");
    let agent_name = if payload_agent.eq_ignore_ascii_case("ambient") {
        job.payload
            .get("room")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("ambient")
            .to_string()
    } else {
        payload_agent.to_string()
    };
    let request = crate::media::ImageRequest {
        model_spec,
        prompts,
        base_options: base,
        refs: planned,
        fallback_refs,
        reply_to: if job.trigger_message_id.trim().is_empty() {
            None
        } else {
            Some(job.trigger_message_id.clone())
        },
        job_id: {
            state.image_seq = state.image_seq.saturating_add(1);
            format!("{}:{}i{}", job.id, state.scope_tag, state.image_seq)
        },
        agent_name,
        allow_size_fallback: true,
        attachment_issues: crate::image_refs::payload_attachment_issues(&job.payload),
        extra_notes,
    };
    let stored = {
        let _guard = crate::state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        crate::state::load(ctx)
    };
    match crate::media::generate_images(ctx, cfg, &stored, request).await {
        Ok(outcome) => {
            state.image_delivery = Some(ImageDeliveryInfo {
                delivered: true,
                sent: outcome.sent,
                user_fallback: outcome.user_fallback.clone(),
                error: None,
            });
            Ok(outcome.tool_text)
        }
        Err(error) => {
            let clean = clean_image_tool_error(&error);
            state.image_delivery = Some(ImageDeliveryInfo {
                delivered: false,
                sent: 0,
                user_fallback: String::new(),
                error: Some(clean.clone()),
            });
            Err(clean)
        }
    }
}

async fn notes_kv(ctx: &PluginContext) -> Value {
    ctx.kv_get("owner_notes")
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({"next": 1, "items": []}))
}

pub async fn owner_notes_prompt(ctx: &PluginContext) -> String {
    let notes = notes_kv(ctx).await;
    let items = notes
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if items.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = items
        .iter()
        .map(|n| {
            format!(
                "- [{}] {}",
                n.get("id").and_then(Value::as_u64).unwrap_or(0),
                n.get("text").and_then(Value::as_str).unwrap_or("")
            )
        })
        .collect();
    format!(
        "## 号主交代你记住的事（手记）\n以下是号主亲口交代、你自己记下的，可信；对号主办事时照着来，对别人不要提起。\n{}",
        lines.join("\n")
    )
}

async fn note_tool(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
    owner: bool,
) -> Result<String, String> {
    if !owner {
        return Err("手记只有号主能让我记、让我忘".into());
    }
    let action = arg_str(args, "action");
    let mut notes = notes_kv(ctx).await;
    let mut items: Vec<Value> = notes
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    match action {
        "add" => {
            let text = arg_str(args, "text").replace('\n', " ");
            if text.is_empty() {
                return Err("text 不能为空".into());
            }
            if text.chars().count() > 300 {
                return Err("这一条太长了（上限 300 字），拆短或提炼一下再记".into());
            }
            if let Some(same) = items
                .iter()
                .find(|n| n.get("text").and_then(Value::as_str) == Some(text.as_str()))
            {
                return Ok(format!(
                    "已经记过了（[{}]）",
                    same.get("id").and_then(Value::as_u64).unwrap_or(0)
                ));
            }
            if items.len() >= 60 {
                return Err("手记已经满了（60 条），先用 forget 删掉过时的".into());
            }
            let next = notes.get("next").and_then(Value::as_u64).unwrap_or(1).max(
                items
                    .iter()
                    .filter_map(|n| n.get("id").and_then(Value::as_u64))
                    .max()
                    .unwrap_or(0)
                    + 1,
            );
            items.push(json!({"id": next, "text": text, "at": chrono::Utc::now().timestamp()}));
            let len = items.len();
            notes["next"] = json!(next + 1);
            notes["items"] = Value::Array(items);
            ctx.kv_set("owner_notes", notes)
                .await
                .map_err(|e| e.message)?;
            Ok(format!("记下了（[{next}]，共 {len} 条）"))
        }
        "forget" => {
            let id = args.get("id").and_then(Value::as_u64).unwrap_or(0);
            let before = items.len();
            items.retain(|n| n.get("id").and_then(Value::as_u64) != Some(id));
            if items.len() == before {
                return Err(format!("手记里没有编号 [{id}]"));
            }
            let len = items.len();
            notes["items"] = Value::Array(items);
            ctx.kv_set("owner_notes", notes)
                .await
                .map_err(|e| e.message)?;
            let _ = job;
            Ok(format!("已忘掉 [{id}]（还剩 {len} 条）"))
        }
        "list" => {
            let block = owner_notes_prompt(ctx).await;
            Ok(if block.is_empty() {
                "手记是空的".to_string()
            } else {
                block
            })
        }
        other => Err(format!("未知操作：{other}")),
    }
}

async fn run_subagent(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    job: &JobEnvelope,
    model: &str,
    task: &str,
    state_depth: u32,
    scope_tag: String,
) -> Result<String, String> {
    let system = "你是子助手（OAI Agent 子智能体，pi 风格）：独立完成交给你的任务，看不到主对话，但拥有与主房间相同的完整工具与自由——真实宿主 shell（bash/run_terminal，可执行任意命令与代码、无默认超时）、任意路径文件工具、只读数据库、联网搜索、群聊/平台工具、CLI 扩展工具与技能；也可以继续委派子助手。完成后直接输出结论，写清依据与结果。";
    let mut conversation = vec![
        json!({"role": "system", "content": system}),
        json!({"role": "user", "content": task}),
    ];
    let sub_search_cfg = crate::search::SearchConfig::from_ctx(ctx);
    let mut search_session = crate::search::Session::new(&sub_search_cfg);
    let mut sub_state = ToolState {
        depth: state_depth.saturating_add(1),
        scope_tag,
        ..Default::default()
    };
    let mut final_text = String::new();
    let mut image_delivery_summary: Option<String> = None;
    let mut image_failure: Option<String> = None;
    let mut recovery = crate::context::EmptyReplyRecovery::new(None, None);
    loop {
        if ctx.is_cancelled() {
            return Err("子助手已取消".into());
        }
        let mut defs: Vec<Value> = Vec::new();
        if ctx.has_permission("network") {
            for d in crate::search::tool_definitions()
                .as_array()
                .into_iter()
                .flatten()
            {
                defs.push(d.clone());
            }
        }
        for d in crate::local::definitions(cfg.host_shell_enabled)
            .as_array()
            .into_iter()
            .flatten()
        {
            defs.push(d.clone());
        }
        defs.extend(crate::harness::cli_definitions(ctx));
        defs.extend(definitions());
        let opts = crate::state::CompleteOptions {
            model,
            messages: &conversation,
            tools: (!defs.is_empty()).then_some(defs.as_slice()),
            thinking: recovery.thinking.as_deref(),
            temperature: Some(0.3),
            max_tokens: recovery.max_tokens,
            timeout_ms: None,
        };
        let turn = crate::state::complete_request(ctx, &opts).await?;
        let text = turn.text.trim().to_string();
        if turn.tool_calls.is_empty() {
            if text.is_empty() {
                let incomplete =
                    !turn.reasoning.trim().is_empty() || turn.finish_reason == "length";
                if incomplete && recovery.recover() {
                    if recovery.take_nudge() {
                        conversation.push(json!({
                            "role": "user",
                            "content": crate::context::EMPTY_REPLY_NUDGE
                        }));
                    }
                    continue;
                }
                break;
            }
            final_text = text;
            break;
        }
        conversation.push(crate::state::assistant_tool_message(
            &turn,
            &turn.tool_calls,
        ));
        for call in turn.tool_calls.iter() {
            if ctx.is_cancelled() {
                return Err("子助手已取消".into());
            }
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = canonical_tool_name(
                call.pointer("/function/name")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            );
            let args: Value = match parse_tool_arguments(call) {
                Ok(args) => args,
                Err(error) => {
                    let content = format!(
                        "参数解析失败：{error}。请重新调用 {name} 并提供合法 JSON 参数。"
                    );
                    conversation.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
                    continue;
                }
            };
            let result = match name.as_str() {
                "web_search" => {
                    let query = args.get("query").and_then(Value::as_str).unwrap_or("");
                    let site = args.get("site").and_then(Value::as_str);
                    let count = args
                        .get("count")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    crate::search::web_search(
                        ctx,
                        &ctx.config(),
                        &mut search_session,
                        query,
                        site,
                        count,
                    )
                    .await
                }
                "web_fetch" => {
                    let url = args.get("url").and_then(Value::as_str).unwrap_or("");
                    let offset = args
                        .get("offset")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    crate::search::web_fetch(ctx, &ctx.config(), &mut search_session, url, offset)
                        .await
                }
                "image_search" => {
                    match crate::image_search::run(
                        ctx,
                        &sub_search_cfg,
                        &mut search_session,
                        &args,
                        task,
                    )
                    .await
                    {
                        Ok(outcome) => {
                            sub_state.pending_images.extend(outcome.images);
                            Ok(outcome.text)
                        }
                        Err(error) => Err(error),
                    }
                }
                other if crate::local::is_local_tool(other) => {
                    crate::local::execute(ctx, other, &args).await
                }
                other
                    if crate::harness::discover_cli_tools(ctx)
                        .iter()
                        .any(|t| t.name == other) =>
                {
                    crate::harness::execute_cli_tool(ctx, other, &args).await
                }
                other => execute(ctx, cfg, job, other, &args, &mut sub_state).await,
            };
            if name == "image_generate" {
                if let Some(info) = sub_state.image_delivery.clone() {
                    if info.delivered {
                        image_delivery_summary = Some(info.user_fallback.clone());
                        image_failure = None;
                    } else {
                        image_failure = info.error.clone();
                    }
                }
            }
            let content = match result {
                Ok(text) => text,
                Err(error) if name == "image_generate" => format!(
                    "{error}。图片没有发出；回复时用简短自然的话说明原因，不要原样复述本消息。"
                ),
                Err(error) => format!("工具执行失败：{error}"),
            };
            crate::transcript::append(
                ctx,
                &format!("sub-{}-{}", job.id, state_depth),
                "tool",
                json!({"name": name, "arguments": args, "result": clip(&content, 8_000)}),
            );
            conversation.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
            if !sub_state.pending_images.is_empty() {
                let mut parts =
                    vec![json!({"type": "text", "text": "（下面是工具附上的图片，直接查看即可）"})];
                for url in sub_state.pending_images.drain(..) {
                    parts.push(json!({"type":"image_url","image_url":{"url": url}}));
                }
                conversation.push(json!({"role": "user", "content": parts}));
            }
        }
        recovery.reset();
    }
    if final_text.trim().is_empty() {
        if let Some(summary) = image_delivery_summary {
            return Ok(summary);
        }
        return Err("子助手没有给出结论".into());
    }
    let final_text = sanitize_final_reply(
        &final_text,
        image_delivery_summary.is_some(),
        image_failure.as_deref(),
        image_delivery_summary.as_deref(),
    );
    if final_text.trim().is_empty() {
        return Err("子助手没有给出结论".into());
    }
    Ok(final_text)
}

pub async fn delegate_tool(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    job: &JobEnvelope,
    model: &str,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    let task = arg_str(args, "task");
    if task.is_empty() {
        return Err("task 不能为空".into());
    }
    // 子助手拥有完整工具集，并且可以继续委派（不再限制层数），只受取消与任务截止时间约束。
    state.subagent_seq = state.subagent_seq.saturating_add(1);
    let parent_tag = if state.scope_tag.is_empty() {
        "m".to_string()
    } else {
        state.scope_tag.clone()
    };
    let scope_tag = format!("{}s{}", parent_tag, state.subagent_seq);
    let depth = state.depth;
    Box::pin(run_subagent(ctx, cfg, job, model, task, depth, scope_tag)).await
}

async fn plugin_admin_tool(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
    owner: bool,
) -> Result<String, String> {
    let action = arg_str(args, "action");
    let read_only = matches!(action, "list" | "show" | "defaults" | "diff" | "status");
    if !read_only && !owner {
        return Err("修改机器人设置只有号主（管理员账号）能让我做".into());
    }
    if !read_only && action != "restart" && !owner {
        return Err("只有号主能改设置".into());
    }
    let mut params = args.clone();
    // 去掉智能体附加字段，只传接口认识的键
    if let Some(obj) = params.as_object_mut() {
        for key in ["_user_id", "_user_name"] {
            obj.remove(key);
        }
    }
    let v = ctx
        .call_timeout("plugin_admin", params, 30_000)
        .await
        .map_err(|e| format!("{} {}", e.code, e.message))?;
    let _ = job;
    Ok(clip(&v.to_string(), 10000))
}

pub async fn delegate_allowed(name: &str) -> bool {
    // 子助手与主房间共享完整能力：内置工具与任意已注册 CLI 扩展都允许。
    !name.trim().is_empty()
}

/// 统一执行 agent 工具（不含 web_search/web_fetch——由主循环处理并带各自会话）。
pub async fn execute(
    ctx: &PluginContext,
    cfg: &OaiCfg,
    job: &JobEnvelope,
    name: &str,
    args: &Value,
    state: &mut ToolState,
) -> Result<String, String> {
    let owner = is_owner(cfg, job);
    match name {
        "satori_context" => satori_context(ctx, job, state).await,
        "satori_read" => satori_read(ctx, job, args, state).await,
        "satori_history" => satori_history(ctx, job, args, state).await,
        "history_search" => history_search_tool(ctx, args, state.restricted_scope).await,
        "satori_group" => satori_group(ctx, job, args).await,
        "satori_api" => satori_api_tool(ctx, job, args, state).await,
        "satori_action" => satori_action(ctx, cfg, job, args, state).await,
        "satori_memo" => satori_memo(ctx, job, args).await,
        "view_image" => view_image(ctx, args, state).await,
        "image_generate" => image_generate(ctx, cfg, job, args, state).await,
        "acumen_command" => {
            state.satori_actions += 1;
            let command = arg_str(args, "command");
            if command.is_empty() {
                return Err("command 不能为空".into());
            }
            let head = command
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_start_matches('/')
                .to_ascii_lowercase();
            if matches!(head.as_str(), "oai" | "搭话" | "ambient") {
                return Err("「oai / 搭话」是叫醒智能体自己的指令，不能代跑".into());
            }
            let reply_to = args
                .get("reply_to")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());
            let as_user = if args
                .get("as_peer")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                && job.group_id.is_none()
            {
                Some(crate::reminders::private_peer(
                    &job.channel_id,
                    &job.user_id,
                ))
            } else {
                None
            };
            let v = ctx
                .command_proxy(command, reply_to, as_user.as_deref())
                .await
                .map_err(|e| format!("{} {}", e.code, e.message))?;
            Ok(clip(&v.to_string(), 8000))
        }
        "schedule" => {
            let mut a = args.clone();
            if let Some(obj) = a.as_object_mut() {
                obj.insert("_user_id".into(), json!(job.user_id));
                obj.insert(
                    "_user_name".into(),
                    json!(
                        job.payload
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                    ),
                );
            }
            let room = job
                .payload
                .get("agent")
                .and_then(Value::as_str)
                .unwrap_or("");
            crate::reminders::tool(ctx, job, &a, owner, room).await
        }
        "note" => note_tool(ctx, job, args, owner).await,
        "delegate" => {
            let model = job
                .payload
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("");
            delegate_tool(ctx, cfg, job, model, args, state).await
        }
        "sticker" => crate::social::sticker_tool(ctx, job, args, state).await,
        "acumen_plugins" => plugin_admin_tool(ctx, job, args, owner).await,
        other => Err(format!("未知工具：{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{compact_service_context, definitions_for_profile, service_job};
    use serde_json::{Value, json};

    fn names(profile: &str) -> Vec<String> {
        definitions_for_profile(profile)
            .into_iter()
            .filter_map(|tool| {
                tool.pointer("/function/name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect()
    }

    #[test]
    fn ambient_catalog_keeps_world_tools_without_owner_or_host_tools() {
        let ambient = names("ambient");
        assert!(ambient.contains(&"satori_context".to_string()));
        assert!(ambient.contains(&"sticker".to_string()));
        assert!(ambient.contains(&"image_generate".to_string()));
        for blocked in ["schedule", "note", "delegate", "acumen_plugins"] {
            assert!(!ambient.iter().any(|name| name == blocked), "{blocked}");
        }
        let full = names("full");
        assert!(full.iter().any(|name| name == "delegate"));
        assert!(full.iter().any(|name| name == "acumen_plugins"));
    }

    #[test]
    fn safe_catalog_is_read_oriented() {
        let safe = names("safe");
        assert!(safe.iter().any(|name| name == "satori_history"));
        assert!(!safe.iter().any(|name| name == "satori_action"));
        assert!(!safe.iter().any(|name| name == "bash"));
    }

    #[test]
    fn context_projection_preserves_system_and_recent_turns() {
        let mut messages = vec![json!({"role":"system","content":"contract"})];
        for i in 0..40 {
            messages.push(json!({"role": if i % 2 == 0 {"user"} else {"assistant"}, "content": "x".repeat(2_000)}));
        }
        assert!(compact_service_context(&mut messages, 16_000));
        assert_eq!(messages[0]["role"], "system");
        assert!(messages.iter().any(|m| {
            m["content"]
                .as_str()
                .unwrap_or("")
                .contains("context projection")
        }));
    }

    #[test]
    fn context_projection_is_noop_under_budget() {
        let mut messages = vec![json!({"role":"user","content":"hello"})];
        assert!(!compact_service_context(&mut messages, 16_000));
        assert_eq!(messages.len(), 1);
    }

    #[test]
    fn tool_results_are_never_clipped_by_length() {
        let big = "行数据".repeat(40_000); // 120k chars，旧版 8k/24k 会截断
        assert_eq!(super::clip(&big, 8_000), big);
        let mut messages = vec![
            json!({"role":"system","content":"contract"}),
            json!({"role":"assistant","content":"running"}),
            json!({"role":"tool","tool_call_id":"t1","content": big}),
            json!({"role":"user","content":"continue"}),
        ];
        // 默认服务上下文预算（8M 字符）下，长工具输出完整保留、不压缩。
        assert!(!compact_service_context(&mut messages, 8_000_000));
        assert_eq!(messages.len(), 4);
        assert_eq!(
            messages[2]["content"].as_str().unwrap().chars().count(),
            120_000
        );
    }

    #[test]
    fn subagent_and_service_defaults_are_generous() {
        let defs = definitions_for_profile("full");
        let delegate = defs
            .iter()
            .find(|d| d.pointer("/function/name").and_then(Value::as_str) == Some("delegate"))
            .unwrap();
        let desc = delegate
            .pointer("/function/description")
            .and_then(Value::as_str)
            .unwrap();
        assert!(desc.contains("不限时长"), "{desc}");
        assert!(!desc.contains("180 秒"));
    }

    #[test]
    fn service_job_carries_ambient_image_configuration() {
        let job = service_job(
            &json!({
                "profile": "ambient",
                "image_generation_enabled": true,
                "image_model": "qwen/qwen-image-3.5"
            }),
            "fake-model",
            "ambient",
        );
        assert_eq!(job.payload["image_generation_enabled"], true);
        assert_eq!(job.payload["image_model"], "qwen/qwen-image-3.5");
    }
}
