#![allow(clippy::too_many_arguments)]
use crate::parser::{Action, Global, RoomCmd};
use crate::state::{Agent, ChatMessage, OaiCfg, StoredConfig};
use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{
    EventAction, EventEnvelope, EventResult, Plugin, PluginContext, configured_prefixes,
    strip_command_prefix,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Mutex as StdMutex, OnceLock as StdOnceLock, Weak};

fn social_sweep_marks() -> &'static std::sync::Mutex<std::collections::HashMap<String, i64>> {
    static MARKS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, i64>>> =
        std::sync::OnceLock::new();
    MARKS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

mod agent;
mod attachments;
mod card;
mod context;
mod fetch;
mod harness;
mod image_search;
mod image_refs;
mod local;
mod media;
mod parser;
mod reminders;
mod search;
mod social;
mod speech;
mod state;
mod transcript;

async fn reply_text(ctx: &PluginContext, event: &EventEnvelope, text: &str) {
    let quote = if event.message_id.is_empty() {
        None
    } else {
        Some(event.message_id.clone())
    };
    if let Err(error) = ctx
        .call_timeout(
            "send_message",
            json!({ "text": text, "reply_to": quote }),
            25_000,
        )
        .await
    {
        ctx.log("warn", &format!("oai reply failed: {error}"));
    }
}

fn safe_file_label(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .take(28)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "提示".to_string()
    } else {
        trimmed.to_string()
    }
}

enum CardSendOutcome {
    Sent,
    Failed,
    Unknown,
    Cancelled,
}

/// 统一发送卡片文件：
/// - 客户端超时调到大于宿主上传超时（300s）的余量，超时/断管/send_unknown 一律视为结果不明、绝不补发文字，避免「先发图失败又发全文、随后图又发出」双刷屏；
/// - 非持久一次性 PNG 在确认宿主已读完文件后删除，超时/断管时留待 1 小时孤儿清理，绝不删在途文件；
/// - 检查宿主回执 status（sent/failed/unknown/pending），未定状态按 unknown 处理。
async fn send_card_file(
    ctx: &PluginContext,
    rel: &str,
    name: &str,
    quote: Option<&str>,
    op_id: Option<&str>,
    persistent_file: bool,
) -> CardSendOutcome {
    let mut body =
        json!({ "path": rel, "name": name, "mime": "image/png", "image": true, "reply_to": quote });
    if let Some(op) = op_id.filter(|s| !s.is_empty()) {
        body["op_id"] = json!(op);
    }
    let send = ctx.call_timeout("send_file", body, 310_000).await;
    let safe_to_remove_local = match &send {
        Ok(_) => true,
        Err(e) => e.code != "timeout" && e.code != "closed",
    };
    if safe_to_remove_local && !persistent_file {
        let _ = std::fs::remove_file(ctx.data_dir().join(rel));
    }
    match send {
        Ok(v) => match v.get("status").and_then(Value::as_str).unwrap_or("sent") {
            "sent" | "" => CardSendOutcome::Sent,
            "failed" => CardSendOutcome::Failed,
            _ => CardSendOutcome::Unknown,
        },
        Err(e) if e.code == "send_unknown" || e.code == "timeout" || e.code == "closed" => {
            CardSendOutcome::Unknown
        }
        Err(e)
            if e.code == "job_cancelled" || e.code == "job_expired" || e.code == "stale_token" =>
        {
            CardSendOutcome::Cancelled
        }
        Err(_) => CardSendOutcome::Failed,
    }
}

/// 尝试把提示渲染成 Lumen Folio 2030 刊本卡片图（原生直绘）发送；成功或结果不明（避免补发重复内容）返回 true，其余回退纯文本。
async fn deliver_notice(
    ctx: &PluginContext,
    event: &EventEnvelope,
    notice: &card::Notice,
    fallback: &str,
    force: bool,
) -> bool {
    let cfg = OaiCfg::from_value(&ctx.config());
    if !cfg.image_enabled {
        return false;
    }
    if !force && !card::should_render_notice_text(true, fallback, cfg.plain_text_max_chars) {
        return false;
    }
    if fallback.chars().count() > 24_000 {
        return false;
    }
    let (rel, persistent) = match card::render_notice(ctx, notice, cfg.image_scale, false).await {
        Ok(ok) => ok,
        Err(error) => {
            ctx.log(
                "warn",
                &format!("oai notice card render failed, fallback text: {error}"),
            );
            return false;
        }
    };
    let quote = if event.message_id.is_empty() {
        None
    } else {
        Some(event.message_id.clone())
    };
    let name = format!("知微-{}.png", safe_file_label(&notice.file_label));
    let ev_key = if !event.event_id.is_empty() {
        event.event_id.as_str()
    } else {
        event.message_id.as_str()
    };
    let ev_clean: String = ev_key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(36)
        .collect();
    let h = hex::encode(Sha256::digest(fallback.as_bytes()));
    let op_id = format!(
        "oai-notice-{}-{}",
        if ev_clean.is_empty() {
            "m"
        } else {
            ev_clean.as_str()
        },
        &h[..10]
    );
    match send_card_file(ctx, &rel, &name, quote.as_deref(), Some(&op_id), persistent).await {
        CardSendOutcome::Sent | CardSendOutcome::Unknown => true,
        CardSendOutcome::Cancelled => true,
        CardSendOutcome::Failed => {
            ctx.log("warn", "oai notice card send failed, fallback text");
            false
        }
    }
}

async fn reply_notice(
    ctx: &PluginContext,
    event: &EventEnvelope,
    notice: &card::Notice,
    fallback: &str,
    force: bool,
) {
    if deliver_notice(ctx, event, notice, fallback, force).await {
        return;
    }
    reply_text(ctx, event, fallback).await;
}

/// 普通文本提示入口：短确认/短报错保持纯文本，长文本自动渲染成提示卡片（卡片内错误串脱敏，胶囊不回显原始输入）。
async fn reply(ctx: &PluginContext, event: &EventEnvelope, text: &str) {
    let cfg = OaiCfg::from_value(&ctx.config());
    if card::should_render_notice_text(cfg.image_enabled, text, cfg.plain_text_max_chars) {
        let mut notice = card::Notice::from_plain(text);
        let prefix = command_prefix(ctx);
        notice.command = format!("{prefix}oai");
        notice.hint = format!("发 {prefix}oai 查看帮助");
        if deliver_notice(ctx, event, &notice, text, false).await {
            return;
        }
    }
    reply_text(ctx, event, text).await;
}

fn looks_like_secret(token: &str) -> bool {
    if token.starts_with("http://") || token.starts_with("https://") {
        return false;
    }
    token.starts_with("sk-")
        || token.starts_with("ghp_")
        || token.starts_with("xoxb-")
        || (token.chars().count() >= 36
            && token.is_ascii()
            && !token.chars().any(char::is_whitespace))
}

fn history_item(
    index: usize,
    m: &ChatMessage,
    preview_chars: Option<usize>,
) -> (card::HistoryItem, bool) {
    let mut atts: Vec<String> = Vec::new();
    let mut body_lines: Vec<&str> = Vec::new();
    for line in m.content.lines() {
        let t = line.trim();
        if t.starts_with('[')
            && t.ends_with(']')
            && (t.contains("附件：") || t.contains("语音转写："))
        {
            atts.push(t[1..t.len() - 1].to_string());
        } else {
            body_lines.push(line);
        }
    }
    let mut body = body_lines.join("\n");
    let mut folded = false;
    if let Some(lim) = preview_chars
        && body.chars().count() > lim
    {
        body = body.chars().take(lim).collect::<String>() + "…";
        folded = true;
    }
    let mut extras: Vec<String> = Vec::new();
    if !m.images.is_empty() {
        extras.push(format!("图 {}", m.images.len()));
    }
    if !m.files.is_empty() {
        extras.push(format!("文件 {}", m.files.len()));
    }
    (
        card::HistoryItem {
            index,
            role: match m.role.as_str() {
                "user" => "用户".into(),
                "assistant" => "助手".into(),
                other => other.to_string(),
            },
            content: body,
            meta: extras.join(" "),
            atts,
            missing: false,
        },
        folded,
    )
}

/// 号主在客户端亲手发的消息由宿主统一归一为 manual_self，插件不再识别平台扩展字段。
fn is_manual_self(event: &EventEnvelope) -> bool {
    event.manual_self
}

fn command_prefix(ctx: &PluginContext) -> String {
    configured_prefixes(ctx)
        .into_iter()
        .next()
        .unwrap_or_else(|| "/".to_string())
}

/// 给需要兼容房间语法的解析器准备候选正文。
///
/// 全局指令使用 `parse_global_with_prefixes` 严格按配置解析。房间创建、删除与
/// 房间名前缀是历史上的扩展语法，先尝试原文再尝试剥掉配置前缀，既保留 `##房间`
/// 这类无前缀写法，也让自定义前缀（例如 `#房间`）与宿主设置一致。
fn parser_candidates(ctx: &PluginContext, raw: &str) -> Vec<String> {
    let mut out = vec![raw.to_string()];
    let mut prefixes = configured_prefixes(ctx);
    prefixes.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    for prefix in prefixes {
        let one = [prefix];
        if let Some(rest) = strip_command_prefix(raw, &one)
            && !rest.eq_ignore_ascii_case(raw.trim())
            && !out.iter().any(|candidate| candidate == rest)
        {
            out.push(rest.to_string());
        }
    }
    out
}

fn all_models(cfg: &OaiCfg, stored: &StoredConfig) -> Vec<String> {
    let mut out = stored.models.clone();
    for (name, models) in &stored.provider_models {
        if !state::is_supported_provider(name) {
            continue;
        }
        for m in models {
            out.push(format!("{name}/{m}"));
        }
    }
    for name in cfg.providers.keys() {
        if !state::is_supported_provider(name) || stored.provider_hidden(name) {
            continue;
        }
        if !stored.provider_models.contains_key(name)
            && let Some(entry) = cfg.providers.get(name)
        {
            for m in &entry.models {
                out.push(format!("{name}/{m}"));
            }
        }
    }
    for (name, local) in &stored.local_providers {
        if !state::is_supported_provider(name) || stored.provider_hidden(name) {
            continue;
        }
        for m in &local.models {
            out.push(format!("{name}/{m}"));
        }
    }
    out.sort();
    out.dedup();
    out
}

async fn handle_help(ctx: &PluginContext, event: &EventEnvelope) {
    let cfg = OaiCfg::from_value(&ctx.config());
    let (stored, default_model) = {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let stored = state::load(ctx);
        let default = state::effective_default_model(&cfg, &stored);
        (stored, default)
    };
    let p = command_prefix(ctx);
    let prefixes = configured_prefixes(ctx);
    let prefix_list = if prefixes.is_empty() {
        "未设置（可不带前缀）".to_string()
    } else {
        prefixes.join("、")
    };
    let mut lines = vec![
        "知微 AI 房间".to_string(),
        format!("默认模型：{default_model}"),
        format!(
            "房间 {} 间；全局前缀：{prefix_list}；房间列表 前缀+#（示例 {p}#）；模型列表 前缀+%（示例 {p}%）",
            stored.agents.len()
        ),
        format!("房间对话：<房间名> <内容>（也可 {p}房间名 <内容>）；<房间名>~ 重生；<房间名>%模型 换模型；<房间名>%思考 <off|low|medium|high|max>；<房间名>? [off|web|full]；<房间名>$ [提示词]；<房间名>/* 看历史；<房间名>_* 导出历史；<房间名>-* 清空历史"),
        "建房：##名称 (描述) [模型] [提示词]；删房：-#名称".into(),
        format!("接入：{p}oai <地址> <密钥>（默认接口）；{p}oai <供应商> <密钥>；{p}oai <供应商> <地址> <密钥>；{p}oai <供应商> 清除；{p}oai 用 <模型>"),
        format!("清空：{p}-* 清空公共历史；{p}-*! 清空全部历史"),
        "说明：off 无工具；web 联网搜索与网页读取；full 全量智能体（pi 风格 Agent Harness v2）：联网 + 完整 Satori/QQ 平台能力 + 聊天历史检索 + 只读数据库 db_query + 真实宿主 shell（bash/run_terminal，无默认超时、无命令长度上限、输出不截断）+ 任意路径文件工具 read/write/edit/list_dir/glob/grep（流式读取、并行搜索）+ 技能 Skills、AGENTS.md 项目上下文与 CLI 扩展工具（bin/tools 入 PATH，放置 <name>.tool.json 即注册为模型工具）+ 群聊动作/提醒/手记/表情/子助手（完整工具、可继续委派）/插件管理；admins 留空表示不限制，填写后仅名单账号可用全量工具。图片视觉、语音转写、长回复卡片图与 Qwen Image 3.5 图像生成按配置生效；模型供应商仅支持 DeepSeek 与 Qwen。".into(),
    ];
    if !cfg.providers.is_empty() {
        let names: Vec<String> = cfg.providers.keys().cloned().collect();
        lines.push(format!("已配置供应商：{}", names.join("、")));
    }
    if !stored.local_providers.is_empty() {
        let names: Vec<String> = stored.local_providers.keys().cloned().collect();
        lines.push(format!("指令接入供应商：{}", names.join("、")));
    }
    let text = lines.join("\n");
    let notice = card::help_notice(&cfg, &stored, &default_model, &p);
    reply_notice(ctx, event, &notice, &text, true).await;
}

async fn handle_list(ctx: &PluginContext, event: &EventEnvelope) {
    {
        let cfg = OaiCfg::from_value(&ctx.config());
        let stored = {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state::load(ctx)
        };
        if stored.agents.is_empty() {
            let p = command_prefix(ctx);
            reply(
                ctx,
                event,
                &format!("还没有房间。发 ##名称 (描述) 模型 提示词 建一间，或发 {p}oai 看帮助。"),
            )
            .await;
            return;
        }
        let default = state::effective_default_model(&cfg, &stored);
        let mut lines = vec![format!("房间列表（默认模型 {default}）")];
        for a in &stored.agents {
            let model = if a.model.trim().is_empty() {
                format!("默认({default})")
            } else {
                a.model.clone()
            };
            let desc = if a.description.trim().is_empty() {
                "无描述"
            } else {
                a.description.trim()
            };
            let priv_total: usize = a.private_histories.values().map(Vec::len).sum();
            lines.push(format!(
                "- {}｜{}｜{}｜工具 {}｜公共 {} 条/私聊 {} 条",
                a.name,
                desc,
                model,
                a.tools,
                a.public_history.len(),
                priv_total
            ));
        }
        let text = lines.join("\n");
        let notice = card::rooms_notice(&stored.agents, &default, &command_prefix(ctx));
        reply_notice(ctx, event, &notice, &text, true).await;
    }
}

async fn handle_models(ctx: &PluginContext, event: &EventEnvelope) {
    let cfg = OaiCfg::from_value(&ctx.config());
    let stored = {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::load(ctx)
    };
    let mut targets: Vec<(String, String, String)> = Vec::new();
    if !stored.api_base.trim().is_empty() && !stored.api_key.trim().is_empty() {
        targets.push((
            "默认接口".into(),
            stored.api_base.clone(),
            stored.api_key.clone(),
        ));
    }
    let mut provider_names: Vec<String> = cfg
        .providers
        .keys()
        .filter(|n| !stored.provider_hidden(n))
        .cloned()
        .collect();
    for name in stored.local_providers.keys() {
        if !stored.provider_hidden(name) && !provider_names.contains(name) {
            provider_names.push(name.clone());
        }
    }
    provider_names.sort();
    for name in provider_names {
        if let Some((base, key)) = stored.provider_credentials(&cfg, &name)
            && !base.trim().is_empty()
            && !key.trim().is_empty()
        {
            targets.push((name, base, key));
        }
    }
    if targets.is_empty() {
        let p = command_prefix(ctx);
        reply(ctx, event, &format!("还没有配模型接口。发 {p}oai <地址> <密钥> 或 {p}oai deepseek <密钥> 接上，再发 {p}%。")).await;
        return;
    }
    let default_model = state::effective_default_model(&cfg, &stored);
    let prefix = command_prefix(ctx);
    let mut lines = Vec::new();
    let mut groups: Vec<card::ProviderGroup> = Vec::new();
    let mut fetched: Vec<(String, Vec<String>)> = Vec::new();
    for (name, base, key) in targets {
        match state::list_models_for(ctx, &base, &key).await {
            Ok(models) => {
                let models = cfg.model_filter.filter(models);
                lines.push(format!(
                    "{name}（{} 个）：{}",
                    models.len(),
                    if models.is_empty() {
                        "(无)".into()
                    } else {
                        models
                            .iter()
                            .take(40)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("、")
                    }
                ));
                let is_default_iface = name == "默认接口";
                let self_prefix = format!("{name}/");
                let bare = |m: &str| m.strip_prefix(&self_prefix).unwrap_or(m).to_string();
                let shown: Vec<String> = models.iter().take(60).map(|m| bare(m)).collect();
                let highlight: Vec<String> = models
                    .iter()
                    .take(60)
                    .filter_map(|m| {
                        let b = bare(m);
                        let full = if is_default_iface {
                            b.clone()
                        } else {
                            format!("{name}/{b}")
                        };
                        if full.eq_ignore_ascii_case(&default_model) {
                            Some(b)
                        } else {
                            None
                        }
                    })
                    .collect();
                groups.push(card::ProviderGroup {
                    name: name.clone(),
                    models: shown,
                    error: None,
                    default_badge: is_default_iface || !highlight.is_empty(),
                    highlight,
                    more: models.len().saturating_sub(60),
                    prefix_hint: if is_default_iface {
                        String::new()
                    } else {
                        format!("前缀 {name}/")
                    },
                });
                fetched.push((name, models));
            }
            Err(error) => {
                lines.push(format!("{name}：拉取失败（{error}）"));
                groups.push(card::ProviderGroup {
                    name: name.clone(),
                    models: Vec::new(),
                    error: Some(error),
                    default_badge: false,
                    highlight: Vec::new(),
                    more: 0,
                    prefix_hint: String::new(),
                });
            }
        }
    }
    if !fetched.is_empty() {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut stored = state::load(ctx);
        for (name, models) in fetched {
            if name == "默认接口" {
                stored.models = models;
            } else {
                stored.provider_models.insert(name, models);
            }
        }
        let _ = state::save(ctx, &stored);
    }
    let text = format!("模型列表\n{}", lines.join("\n"));
    let ok_count = groups.iter().filter(|g| g.error.is_none()).count();
    let notice = card::models_notice(groups, &default_model, ok_count, &prefix);
    reply_notice(ctx, event, &notice, &text, true).await;
}

async fn handle_connect(
    ctx: &PluginContext,
    event: &EventEnvelope,
    name: Option<String>,
    base: Option<String>,
    key: Option<String>,
    clear: bool,
    use_spec: Option<String>,
) {
    let cfg = OaiCfg::from_value(&ctx.config());
    if !cfg.is_admin(&event.user_id) {
        ctx.log(
            "info",
            &format!("非管理员 {} 尝试修改模型接口，已忽略", event.user_id),
        );
        return;
    }
    if let Some(spec) = use_spec {
        let spec = spec.trim().to_string();
        if let (Some(provider), _) = crate::parser::split_provider(&spec)
            && !state::is_supported_provider(&provider)
        {
            reply_text(
                ctx,
                event,
                &format!("当前仅支持 DeepSeek 与 Qwen 供应商，不能切换到 {provider}/ 模型。"),
            )
            .await;
            return;
        }
        if spec.is_empty() {
            let (stored, default) = {
                let _g = state::store_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let stored = state::load(ctx);
                let default = state::effective_default_model(&cfg, &stored);
                (stored, default)
            };
            let models = all_models(&cfg, &stored);
            let hint = if models.is_empty() {
                String::new()
            } else {
                format!(
                    "\n可选：{}",
                    models
                        .iter()
                        .take(60)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("、")
                )
            };
            let text = format!("当前默认模型：{default}{hint}");
            if models.is_empty() {
                reply_text(ctx, event, &text).await;
            } else {
                let notice = card::default_model_notice(&default, &models, &command_prefix(ctx));
                reply_notice(ctx, event, &notice, &text, true).await;
            }
            return;
        }
        let chosen = {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut stored = state::load(ctx);
            let models = all_models(&cfg, &stored);
            let chosen = if let Ok(idx) = spec.parse::<usize>() {
                if idx > 0 && idx <= models.len() {
                    models[idx - 1].clone()
                } else {
                    spec.clone()
                }
            } else {
                spec.clone()
            };
            stored.use_model =
                if chosen == "默认" || chosen.eq_ignore_ascii_case("default") || chosen.is_empty()
                {
                    String::new()
                } else {
                    chosen.clone()
                };
            let _ = state::save(ctx, &stored);
            chosen
        };
        let default = if chosen.trim().is_empty()
            || chosen == "默认"
            || chosen.eq_ignore_ascii_case("default")
        {
            state::effective_default_model(&cfg, &{
                let _g = state::store_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                state::load(ctx)
            })
        } else {
            chosen
        };
        reply_text(ctx, event, &format!("默认模型已切换为：{default}")).await;
        return;
    }
    if clear {
        let Some(name) = name else {
            return;
        };
        if !state::is_supported_provider(&name) {
            reply_text(
                ctx,
                event,
                &format!("当前仅支持 DeepSeek（deepseek）与 Qwen（qwen）供应商，已忽略 {name}。"),
            )
            .await;
            return;
        }
        {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut stored = state::load(ctx);
            stored.local_providers.remove(&name);
            let _ = state::save(ctx, &stored);
        }
        reply_text(
            ctx,
            event,
            &format!("已清除供应商 {name} 的指令密钥；[oai.providers] 里的配置未改动。"),
        )
        .await;
        return;
    }
    let Some(key) = key else {
        return;
    };
    let key = key.trim().to_string();
    let (resolved_name, base, is_default) = match name {
        None => {
            let Some(base) = base else {
                return;
            };
            (String::new(), state::openai_api_base(&base), true)
        }
        Some(name) => {
            if !state::is_supported_provider(&name) {
                reply_text(
                    ctx,
                    event,
                    &format!(
                        "当前仅支持 DeepSeek（deepseek）与 Qwen（qwen）供应商：请写成 oai {name} <地址> <密钥>，或改用 deepseek / qwen。"
                    ),
                )
                .await;
                return;
            }
            let existing_base = {
                let _g = state::store_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let stored = state::load(ctx);
                stored
                    .local_providers
                    .get(&name)
                    .map(|p| p.api_base.clone())
                    .or_else(|| cfg.providers.get(&name).map(|p| p.api_base.clone()))
                    .unwrap_or_default()
            };
            let mut chosen = base.unwrap_or_default();
            if chosen.trim().is_empty() {
                chosen = existing_base;
            }
            if chosen.trim().is_empty()
                && let Some((official, _)) = state::known_official(&name)
            {
                chosen = official.to_string();
            }
            if chosen.trim().is_empty() {
                reply_text(
                    ctx,
                    event,
                    &format!("缺少供应商 {name} 的接口地址：请写成 oai {name} <地址> <密钥>。"),
                )
                .await;
                return;
            }
            (name, state::openai_api_base(&chosen), false)
        }
    };
    let listed = state::list_models_for(ctx, &base, &key)
        .await
        .map(|m| cfg.model_filter.filter(m));
    if let Err(error) = &listed
        && error.starts_with("密钥无效")
    {
        reply_text(ctx, event, &format!("❌ {error}，没有保存。")).await;
        return;
    }
    let model_count = match &listed {
        Ok(models) => Some(models.len()),
        Err(_) => None,
    };
    {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut stored = state::load(ctx);
        if is_default {
            stored.api_base = base.clone();
            stored.api_key = key.clone();
            if let Ok(models) = &listed {
                stored.models = models.clone();
            }
        } else {
            let entry = stored
                .local_providers
                .entry(resolved_name.clone())
                .or_default();
            entry.api_base = base.clone();
            entry.api_key = key.clone();
            if let Ok(models) = &listed {
                entry.models = models.clone();
            }
            stored
                .hidden_providers
                .retain(|n| !n.eq_ignore_ascii_case(&resolved_name));
        }
        let _ = state::save(ctx, &stored);
    }
    let label = if is_default {
        format!("默认接口 {base}")
    } else {
        format!("供应商 {resolved_name}（{base}）")
    };
    let count_note = model_count
        .map(|n| format!("{n} 个模型"))
        .unwrap_or_else(|| "暂未拉到模型列表，先存下了".into());
    let mut text =
        format!("✅ 已接上{label}（{count_note}）。密钥只保存在插件数据目录的 0600 config.json。");
    if let Err(error) = ctx.recall_message(&event.message_id).await {
        text.push_str(&format!(
            "\n⚠️ 带密钥的消息撤回失败（{error}），请尽快在群里手动删除。"
        ));
    } else {
        text.push_str("\n带密钥的那条消息已撤回。");
    }
    reply_text(ctx, event, &text).await;
}

fn sorted_agent_names(stored: &StoredConfig) -> Vec<String> {
    stored.agents.iter().map(|a| a.name.clone()).collect()
}

/// 「正在处理」状态表情（QQ 小黄脸 124）：群友触发房间对话时贴在触发消息上，回复结束（含失败/取消）后揭掉。
const WORKING_EMOJI: &str = "124";
const WORKING_REACTIONS_FILE: &str = "working_reactions.json";
/// 超过这个时长的登记视为宿主异常退出遗留（任务最长 10 分钟），等待清理时顺手淘汰。
const WORKING_REACTION_TTL_MS: i64 = 30 * 60 * 1000;
const WORKING_REACTIONS_MAX: usize = 512;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct WorkingReaction {
    channel_id: String,
    message_id: String,
    emoji_id: String,
    /// 登记时间（毫秒时间戳），仅用于淘汰过期条目。
    at: i64,
}

fn is_qq_platform(platform: &str) -> bool {
    matches!(platform.trim().to_ascii_lowercase().as_str(), "red" | "qq")
}

/// 触发消息能不能贴表情：仅 QQ 群聊，且不是号主在客户端手发的消息（旧实现端对不回它的原消息号）。
fn reactable(event: &EventEnvelope) -> bool {
    is_qq_platform(&event.platform)
        && event
            .group_id
            .as_deref()
            .is_some_and(|g| !g.trim().is_empty())
        && !is_manual_self(event)
        && !event.message_id.trim().is_empty()
        && !event.channel_id.trim().is_empty()
}

fn working_reaction_from_payload(payload: &Value) -> Option<WorkingReaction> {
    let obj = payload.get("working_reaction")?;
    if !obj.is_object() {
        return None;
    }
    let channel_id = obj.get("channel_id")?.as_str()?.trim().to_string();
    let message_id = obj.get("message_id")?.as_str()?.trim().to_string();
    if channel_id.is_empty() || message_id.is_empty() {
        return None;
    }
    let emoji_id = obj
        .get("emoji_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(WORKING_EMOJI)
        .to_string();
    Some(WorkingReaction {
        channel_id,
        message_id,
        emoji_id,
        at: 0,
    })
}

fn working_reactions_file_lock() -> &'static StdMutex<()> {
    static LOCK: StdOnceLock<StdMutex<()>> = StdOnceLock::new();
    LOCK.get_or_init(|| StdMutex::new(()))
}

fn load_working_reactions(ctx: &PluginContext) -> HashMap<String, WorkingReaction> {
    let raw =
        std::fs::read_to_string(ctx.data_dir().join(WORKING_REACTIONS_FILE)).unwrap_or_default();
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_working_reactions(ctx: &PluginContext, map: &HashMap<String, WorkingReaction>) {
    let dir = ctx.data_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(text) = serde_json::to_string(map) else {
        return;
    };
    let tmp = dir.join(format!(
        "{WORKING_REACTIONS_FILE}.tmp-{}",
        std::process::id()
    ));
    if std::fs::write(&tmp, text).is_err() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    let _ = std::fs::rename(&tmp, dir.join(WORKING_REACTIONS_FILE));
}

fn prune_working_reactions(map: &mut HashMap<String, WorkingReaction>) {
    let now = chrono::Utc::now().timestamp_millis();
    map.retain(|_, r| r.at > 0 && now.saturating_sub(r.at) < WORKING_REACTION_TTL_MS);
}

fn remember_working_reaction(ctx: &PluginContext, job_id: &str, reaction: &WorkingReaction) {
    if job_id.is_empty() {
        return;
    }
    let _guard = working_reactions_file_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut map = load_working_reactions(ctx);
    prune_working_reactions(&mut map);
    let mut entry = reaction.clone();
    entry.at = chrono::Utc::now().timestamp_millis();
    map.insert(job_id.to_string(), entry);
    if map.len() > WORKING_REACTIONS_MAX {
        let mut items: Vec<(i64, String, WorkingReaction)> =
            map.into_iter().map(|(k, v)| (v.at, k, v)).collect();
        items.sort_by_key(|(at, _, _)| *at);
        let keep = items.len().saturating_sub(WORKING_REACTIONS_MAX);
        map = items
            .into_iter()
            .skip(keep)
            .map(|(_, k, v)| (k, v))
            .collect();
    }
    save_working_reactions(ctx, &map);
}

fn peek_working_reaction(ctx: &PluginContext, job_id: &str) -> Option<WorkingReaction> {
    if job_id.is_empty() {
        return None;
    }
    let _guard = working_reactions_file_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut map = load_working_reactions(ctx);
    let before = map.len();
    prune_working_reactions(&mut map);
    if map.len() != before {
        save_working_reactions(ctx, &map);
    }
    map.get(job_id).cloned()
}

fn take_working_reaction(ctx: &PluginContext, job_id: &str) -> Option<WorkingReaction> {
    if job_id.is_empty() {
        return None;
    }
    let _guard = working_reactions_file_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut map = load_working_reactions(ctx);
    let before = map.len();
    prune_working_reactions(&mut map);
    let out = map.remove(job_id);
    if out.is_some() || map.len() != before {
        save_working_reactions(ctx, &map);
    }
    out
}

fn forget_working_reaction(ctx: &PluginContext, job_id: &str) {
    if job_id.is_empty() {
        return;
    }
    let _guard = working_reactions_file_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut map = load_working_reactions(ctx);
    if map.remove(job_id).is_some() {
        prune_working_reactions(&mut map);
        save_working_reactions(ctx, &map);
    }
}

fn reaction_key(reaction: &WorkingReaction) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}",
        reaction.channel_id, reaction.message_id, reaction.emoji_id
    )
}

fn reaction_locks() -> &'static StdMutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>> {
    static LOCKS: StdOnceLock<StdMutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>> =
        StdOnceLock::new();
    LOCKS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn reaction_lock(key: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    let mut map = reaction_locks().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = map.get(key).and_then(Weak::upgrade) {
        return existing;
    }
    if map.len() > 256 {
        map.retain(|_, weak| weak.strong_count() > 0);
    }
    let lock = std::sync::Arc::new(tokio::sync::Mutex::new(()));
    map.insert(key.to_string(), std::sync::Arc::downgrade(&lock));
    lock
}

async fn set_working_reaction(ctx: &PluginContext, reaction: &WorkingReaction, on: bool) -> bool {
    let method = if on {
        "reaction.create"
    } else {
        "reaction.delete"
    };
    let params = json!({
        "channel_id": reaction.channel_id,
        "message_id": reaction.message_id,
        "emoji_id": reaction.emoji_id,
    });
    match ctx.satori_api(method, params).await {
        Ok(_) => true,
        Err(error) => {
            // QQ 65003「未设置过该表情」：创建本就失败或已被平台清掉，视为已揭开，避免无效重试。
            if !on && (error.message.contains("65003") || error.message.contains("未设置过该表情"))
            {
                return true;
            }
            ctx.log(
                "debug",
                &format!(
                    "oai working reaction {method} failed for {}: {error}",
                    reaction.message_id
                ),
            );
            false
        }
    }
}

/// 同一消息的贴/揭表情串行执行：即使任务刚开始就被取消，也保证「贴」先完成再「揭」，
/// 不会出现揭完才贴上的残留表情。
async fn apply_working_reaction(ctx: &PluginContext, reaction: &WorkingReaction, on: bool) -> bool {
    let _guard = reaction_lock(&reaction_key(reaction)).lock_owned().await;
    set_working_reaction(ctx, reaction, on).await
}

/// 任务正常结束或不会重试时在任务内清理；清理失败时保留登记，交给宿主 job.finished 回调重试。
async fn clear_working_reaction(ctx: &PluginContext, job_id: &str) {
    let Some(reaction) = peek_working_reaction(ctx, job_id) else {
        return;
    };
    if apply_working_reaction(ctx, &reaction, false).await {
        forget_working_reaction(ctx, job_id);
    }
}

/// 房间任务的互斥键：同一会话（账号 + 平台 + 频道）里新消息替换正在处理的旧回复，
/// 但不同群/私聊/账号互不打断。公开房间历史虽然是房间级共享的，运营中的任务却必须
/// 按会话隔离——否则 A 群的长回答会被 B 群同一房间的一句「在吗」直接取消（生产事故根因）。
fn room_job_key(agent: &str, private: bool, user_id: &str, event: &EventEnvelope) -> String {
    let login = if event.login_id.is_empty() {
        event.self_id.as_str()
    } else {
        event.login_id.as_str()
    };
    let scope = if event.channel_id.trim().is_empty() {
        user_id
    } else {
        event.channel_id.trim()
    };
    format!(
        "oai:room:{}:{}:{}:{}:{}",
        agent.to_ascii_lowercase(),
        if private { "private" } else { "public" },
        event.platform.trim().to_ascii_lowercase(),
        login,
        scope
    )
}

fn has_attachment_segments(event: &EventEnvelope) -> bool {
    event.segments.as_array().is_some_and(|items| {
        items.iter().any(|seg| {
            matches!(
                seg.get("type").and_then(Value::as_str),
                Some("image" | "mface" | "record" | "audio" | "file" | "video")
            )
        })
    })
}

async fn handle_room(ctx: &PluginContext, event: &EventEnvelope, cmd: RoomCmd) {
    let cfg = OaiCfg::from_value(&ctx.config());
    let user_id = event.user_id.clone();
    if matches!(cmd.action, Action::Stop) {
        let room_key = room_job_key(&cmd.agent, cmd.private_reply, &user_id, event);
        let cancelled = ctx
            .cancel_job_op(&room_key, "user_stop")
            .await
            .unwrap_or_else(|_| json!({"cancelled": []}));
        let ids: Vec<String> = cancelled
            .get("cancelled")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut stored = state::load(ctx);
            if let Some(target) = stored
                .agents
                .iter_mut()
                .find(|a| a.name.eq_ignore_ascii_case(&cmd.agent))
            {
                let hist = target.history_mut(cmd.private_reply, &user_id);
                for id in &ids {
                    if hist
                        .last()
                        .is_some_and(|m| m.role == "user" && &m.note == id)
                    {
                        hist.pop();
                    }
                }
                let _ = state::save(ctx, &stored);
            }
        }
        let text = if ids.is_empty() {
            "当前没有可以停止的回复。"
        } else {
            "已停止当前回复。"
        };
        reply(ctx, event, text).await;
        return;
    }

    // Sync actions first (lock; no await inside)
    enum Next {
        Done(String),
        Notice {
            notice: card::Notice,
            text: String,
            always: bool,
        },
        Chat {
            agent: Agent,
            prompt: String,
            temp_mode: bool,
        },
    }
    let private = cmd.private_reply;
    let next: Next = {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut stored = state::load(ctx);
        let Some(idx) = stored
            .agents
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(&cmd.agent))
        else {
            return;
        };
        let agent = stored.agents[idx].clone();
        let mut result_text: Option<String> = None;
        let mut notice_out: Option<(card::Notice, String, bool)> = None;
        let mut chat_prompt: Option<String> = None;
        match &cmd.action {
            Action::Chat => {
                if cmd.args.trim().is_empty() && !has_attachment_segments(event) {
                    result_text = Some(format!(
                        "用法：{} <内容>（当前模型：{}）",
                        agent.name,
                        if agent.model.is_empty() {
                            "默认".to_string()
                        } else {
                            agent.model.clone()
                        }
                    ));
                } else {
                    chat_prompt = Some(cmd.args.trim().to_string());
                }
            }
            Action::Stop => result_text = Some("当前没有进行中的回复。".into()),
            Action::Copy => {
                let new_name = cmd.args.trim();
                if !parser::valid_agent_name(new_name) {
                    result_text = Some("房间名不合法：1-7 个字，不含空格、符号、短横线。".into());
                } else if stored
                    .agents
                    .iter()
                    .any(|a| a.name.eq_ignore_ascii_case(new_name))
                {
                    result_text = Some(format!("房间 {new_name} 已存在。"));
                } else {
                    let mut copy = agent.clone();
                    copy.name = new_name.to_string();
                    stored.agents.push(copy);
                    result_text = Some(format!("已复制 {} → {new_name}", agent.name));
                }
            }
            Action::Rename => {
                let new_name = cmd.args.trim();
                if !parser::valid_agent_name(new_name) {
                    result_text = Some("房间名不合法：1-7 个字，不含空格、符号、短横线。".into());
                } else if stored
                    .agents
                    .iter()
                    .any(|a| a.name.eq_ignore_ascii_case(new_name))
                {
                    result_text = Some(format!("房间 {new_name} 已存在。"));
                } else {
                    stored.agents[idx].name = new_name.to_string();
                    result_text = Some(format!("已重命名 {} → {new_name}", cmd.agent));
                }
            }
            Action::SetDesc => {
                let desc = cmd.args.trim();
                stored.agents[idx].description = desc.to_string();
                result_text = Some(if desc.is_empty() {
                    "已清空描述。".into()
                } else {
                    format!("描述已设为：{desc}")
                });
            }
            Action::SetModel => {
                let arg = cmd.args.trim();
                if arg.is_empty() {
                    let shown = if agent.model.trim().is_empty() {
                        format!(
                            "默认（当前默认模型 {}）",
                            state::effective_default_model(&cfg, &stored)
                        )
                    } else {
                        agent.model.clone()
                    };
                    result_text = Some(format!("{} 当前模型：{shown}", agent.name));
                } else if ["默认", "default", "清空", "重置"].contains(&arg) {
                    stored.agents[idx].model.clear();
                    result_text = Some(format!("{} 已改回跟随默认模型。", agent.name));
                } else {
                    stored.agents[idx].model = arg.to_string();
                    result_text = Some(format!("{} 的模型已设为：{arg}", agent.name));
                }
            }
            Action::SetThinking => {
                let arg = cmd.args.trim();
                if arg.is_empty() {
                    let eff = agent.effective_thinking(
                        &state::effective_default_model(&cfg, &stored),
                        &cfg.agent_default_thinking,
                    );
                    result_text = Some(format!(
                        "{} 当前思考强度：{}",
                        agent.name,
                        eff.unwrap_or_else(|| "(跟随接口默认)".into())
                    ));
                } else if let Some(level) = state::normalize_thinking(arg) {
                    stored.agents[idx].thinking = level.clone();
                    if agent.model.contains(':') {
                        let (bare, _) = parser::split_thinking(&agent.model);
                        stored.agents[idx].model = bare;
                    }
                    result_text = Some(format!("{} 的思考强度已设为：{level}", agent.name));
                } else {
                    result_text = Some("思考强度只认 off/minimal/low/medium/high/xhigh/max（或 关/低/中/高/拉满）。".into());
                }
            }
            Action::SetTools => {
                let arg = cmd.args.trim().to_ascii_lowercase();
                if arg.is_empty() {
                    result_text = Some(format!(
                        "{} 当前工具档位：{}（off 无工具 / web 联网搜索与网页读取 / full 全量）",
                        agent.name, agent.tools
                    ));
                } else {
                    let level = match arg.as_str() {
                        "off" | "无工具" | "无" | "关" | "关闭" | "聊天" | "0" => "off",
                        "web" | "联网" | "搜索" | "开" | "1" => "web",
                        "full" | "全量" | "全部" | "全能" | "满血" | "2" => "full",
                        _ => "",
                    };
                    if level.is_empty() {
                        result_text =
                            Some("工具档位只认 off（无工具）/ web（联网）/ full（全量）。".into());
                    } else {
                        stored.agents[idx].tools = level.to_string();
                        result_text = Some(format!("{} 的工具档位已设为：{level}", agent.name));
                    }
                }
            }
            Action::SetPrompt => {
                stored.agents[idx].system_prompt = cmd.args.clone();
                result_text = Some(if cmd.args.trim().is_empty() {
                    "已清空系统提示词。".into()
                } else {
                    format!("系统提示词已更新（{} 字）。", cmd.args.chars().count())
                });
            }
            Action::ViewPrompt => {
                let p = stored.agents[idx].system_prompt.trim();
                if p.is_empty() {
                    result_text = Some("(系统提示词为空)".into());
                } else {
                    let text = p.to_string();
                    notice_out = Some((card::prompt_notice(&agent.name, &text), text, false));
                }
            }
            Action::ViewAll(is_private) => {
                let hist = stored.agents[idx].history(*is_private, &user_id);
                let scope = if *is_private { "私聊" } else { "公共" };
                let text = format!(
                    "{} 的{}历史（{} 条）\n{}",
                    agent.name,
                    scope,
                    hist.len(),
                    parser::format_history(hist, 0)
                );
                let mut folded_any = false;
                let items: Vec<card::HistoryItem> = hist
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        let (it, f) = history_item(i + 1, m, Some(220));
                        folded_any |= f;
                        it
                    })
                    .collect();
                let cmd_label = if *is_private {
                    format!("&{}/*", agent.name)
                } else {
                    format!("{}/*", agent.name)
                };
                let subtitle = if folded_any {
                    format!(
                        "共 {} 条 · 长消息已折叠，发 {}/序号 看全文",
                        hist.len(),
                        agent.name
                    )
                } else {
                    format!("共 {} 条记录", hist.len())
                };
                notice_out = Some((
                    card::history_notice(&agent.name, scope, items, &cmd_label, &subtitle),
                    text,
                    false,
                ));
            }
            Action::ViewAt(is_private) => {
                let hist = stored.agents[idx].history(*is_private, &user_id);
                let mut lines = Vec::new();
                let mut items: Vec<card::HistoryItem> = Vec::new();
                for i in &cmd.indices {
                    if *i > 0 && *i <= hist.len() {
                        let m = &hist[*i - 1];
                        lines.push(format!(
                            "{}. [{}] {}",
                            i,
                            if m.role == "user" { "用户" } else { "助手" },
                            m.content
                        ));
                        items.push(history_item(*i, m, None).0);
                    } else {
                        lines.push(format!("{i}. (不存在)"));
                        items.push(card::HistoryItem {
                            index: *i,
                            role: String::new(),
                            content: String::new(),
                            meta: String::new(),
                            atts: Vec::new(),
                            missing: true,
                        });
                    }
                }
                let text = if lines.is_empty() {
                    "没有指定条目。".into()
                } else {
                    lines.join("\n")
                };
                let scope = if *is_private { "私聊" } else { "公共" };
                if !items.is_empty() {
                    let cmd_label = cmd
                        .indices
                        .iter()
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>()
                        .join(",");
                    let subtitle = format!("指定序号完整内容 · 房间历史共 {} 条", hist.len());
                    notice_out = Some((
                        card::history_notice(
                            &agent.name,
                            scope,
                            items,
                            &format!(
                                "{}{}/{}",
                                if *is_private { "&" } else { "" },
                                agent.name,
                                cmd_label
                            ),
                            &subtitle,
                        ),
                        text,
                        false,
                    ));
                } else {
                    result_text = Some(text);
                }
            }
            Action::Export(is_private) => {
                let hist = stored.agents[idx].history(*is_private, &user_id);
                let dir = ctx.data_dir().join("exports");
                let _ = std::fs::create_dir_all(&dir);
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let filename = format!(
                    "{}-{}-{:x}.json",
                    agent.name,
                    if *is_private { "private" } else { "public" },
                    stamp
                );
                let rel = format!("exports/{filename}");
                let body = serde_json::to_string_pretty(hist).unwrap_or_else(|_| "[]".into());
                match std::fs::write(dir.join(&filename), body) {
                    Ok(()) => {
                        // 发送文件是异步的，先在锁外做；这里先记下路径，用特殊前缀带回
                        result_text =
                            Some(format!("__EXPORT__{}|{}|{}", rel, filename, hist.len()));
                    }
                    Err(error) => result_text = Some(format!("导出失败：{error}")),
                }
            }
            Action::EditAt(is_private) => {
                let indices = &cmd.indices;
                let hist = stored.agents[idx].history_mut(*is_private, &user_id);
                let mut changed = 0;
                for i in indices {
                    if *i > 0 && *i <= hist.len() {
                        hist[*i - 1].content = cmd.args.clone();
                        changed += 1;
                    }
                }
                result_text = Some(if changed == 0 {
                    "没有可编辑的条目。".into()
                } else {
                    format!("已修改 {changed} 条历史内容。")
                });
            }
            Action::DeleteAt(is_private) => {
                let hist = stored.agents[idx].history_mut(*is_private, &user_id);
                let mut sorted = cmd.indices.clone();
                sorted.sort_unstable_by(|a, b| b.cmp(a));
                sorted.dedup();
                let mut removed = 0;
                for i in sorted {
                    if i > 0 && i <= hist.len() {
                        hist.remove(i - 1);
                        removed += 1;
                    }
                }
                result_text = Some(if removed == 0 {
                    "没有可删除的条目。".into()
                } else {
                    format!("已删除 {removed} 条历史。")
                });
            }
            Action::ClearHistory(is_private) => {
                stored.agents[idx].clear_history(*is_private, &user_id);
                result_text = Some(format!(
                    "已清空 {} 的{}历史。",
                    agent.name,
                    if *is_private { "私聊" } else { "公共" }
                ));
            }
            Action::Regenerate => {
                if stored.agents[idx].history(private, &user_id).is_empty() {
                    result_text = Some("还没有可重生的对话。".into());
                } else {
                    chat_prompt = Some("__REGENERATE__".into());
                }
            }
        }
        if let Some((notice, text, always)) = notice_out {
            let _ = state::save(ctx, &stored);
            Next::Notice {
                notice,
                text,
                always,
            }
        } else if let Some(text) = result_text {
            let _ = state::save(ctx, &stored);
            Next::Done(text)
        } else {
            let _ = state::save(ctx, &stored);
            let agent = stored.agents[idx].clone();
            let prompt = chat_prompt.unwrap_or_default();
            Next::Chat {
                agent,
                prompt,
                temp_mode: cmd.temp_mode,
            }
        }
    };
    match next {
        Next::Notice {
            notice,
            text,
            always,
        } => {
            reply_notice(ctx, event, &notice, &text, always).await;
        }
        Next::Done(text) => {
            if let Some(rest) = text.strip_prefix("__EXPORT__") {
                let mut parts = rest.splitn(3, '|');
                let rel = parts.next().unwrap_or("");
                let filename = parts.next().unwrap_or("history.json");
                let count = parts.next().unwrap_or("0");
                match ctx
                    .send_file(rel, filename, "application/json", None, None)
                    .await
                {
                    Ok(_) => reply(ctx, event, &format!("已导出 {count} 条历史：{filename}")).await,
                    Err(error) => {
                        reply(ctx, event, &format!("导出文件已生成但发送失败：{error}")).await
                    }
                }
            } else {
                reply(ctx, event, &text).await;
            }
        }
        Next::Chat {
            agent,
            prompt,
            temp_mode,
        } => {
            submit_chat(
                ctx, event, &cfg, &agent, private, &prompt, &user_id, temp_mode,
            )
            .await;
        }
    }
}

static CHAT_SUBMIT_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();

fn chat_submit_lock() -> &'static tokio::sync::Mutex<()> {
    CHAT_SUBMIT_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn full_agent_prompt_block(
    ctx: &PluginContext,
    platform: &str,
    login_id: &str,
    group_id: Option<&str>,
    channel_id: &str,
) -> String {
    harness::full_prompt_block(ctx, platform, login_id, group_id, channel_id)
}

async fn submit_chat(
    ctx: &PluginContext,
    event: &EventEnvelope,
    cfg: &OaiCfg,
    agent_snapshot: &Agent,
    private: bool,
    prompt: &str,
    user_id: &str,
    temp_mode: bool,
) {
    let regenerate = prompt == "__REGENERATE__";
    let captured = if regenerate {
        attachments::Captured::default()
    } else {
        attachments::capture(ctx, event, cfg.attachment_inbox, Some(&agent_snapshot.name)).await
    };
    let _guard = chat_submit_lock().lock().await;
    let owner = cfg.is_admin_identity(user_id, &event.self_id, event.manual_self);
    if cfg.agent_owner_only && agent_snapshot.tools == "full" && !owner {
        reply(ctx, event, "这间房是全量档，只对管理员账号开放。").await;
        return;
    }
    let (agent, stored_now) = {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let stored = state::load(ctx);
        match stored
            .agents
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&agent_snapshot.name))
        {
            Some(a) => (a.clone(), stored),
            None => (agent_snapshot.clone(), stored),
        }
    };
    let mut effective_prompt = prompt.to_string();
    if !regenerate
        && let Some(reply_id) = event.reply_to.as_deref().filter(|s| !s.is_empty())
    {
        let mut quoted_text = ctx
            .message_get(reply_id, Some(&event.channel_id))
            .await
            .ok()
            .and_then(|quoted| {
                quoted
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            });
        // 适配器 message.get 不可用时，从宿主历史库补取引用文本（与引用图片兜底一致）。
        if quoted_text.is_none()
            && let Ok(history) = ctx
                .history_query(json!({
                    "message_id": reply_id,
                    "channel_id": event.channel_id,
                    "limit": 1,
                }))
                .await
        {
            quoted_text = history
                .pointer("/messages/0/text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        if let Some(q) = quoted_text {
            effective_prompt = format!("引用消息：{q}\n{effective_prompt}");
        }
    }
    let default_model = state::effective_default_model(cfg, &stored_now);
    if !captured.is_empty() {
        let mut extra = captured.describe();
        for name in &captured.records {
            match speech::transcribe_file(ctx, cfg, &stored_now, name).await {
                Ok(text) => extra.push_str(&format!("\n[语音转写：{text}]")),
                Err(error) => ctx.log("info", &format!("oai asr skipped {name}: {error}")),
            }
        }
        if !extra.trim().is_empty() {
            if effective_prompt.trim().is_empty() {
                effective_prompt = extra.trim_start_matches('\n').to_string();
            } else {
                effective_prompt.push_str(&extra);
            }
        }
    }
    let effective_model = if agent.model.trim().is_empty() {
        default_model.clone()
    } else {
        agent.model.clone()
    };
    let thinking = agent.effective_thinking(&default_model, &cfg.agent_default_thinking);
    let history = agent.history(private, user_id).to_vec();
    let current_user = if regenerate {
        history
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .map(|m| m.content.clone())
            .unwrap_or_default()
    } else {
        effective_prompt.clone()
    };
    if current_user.trim().is_empty() {
        reply(ctx, event, "用法：房间名 <内容>，内容不能为空。").await;
        return;
    }
    let mut context: Vec<ChatMessage> = history;
    if regenerate {
        while context.last().is_some_and(|m| m.role == "assistant") {
            context.pop();
        }
        if context
            .last()
            .is_some_and(|m| m.role == "user" && m.content == current_user)
        {
            context.pop();
        }
    }
    let mut messages: Vec<Value> = Vec::new();
    let mut system_block = agent.system_prompt.trim().to_string();
    let local_tools = agent.tools == "full" && owner;
    let mut self_avatar_url = String::new();
    let self_avatar_key = if event.self_id.is_empty() {
        String::new()
    } else if !event.platform.is_empty() {
        format!("{}:{}", event.platform, event.self_id)
    } else {
        event.self_id.clone()
    };
    if owner {
        let notes = agent::owner_notes_prompt(ctx).await;
        if !notes.trim().is_empty() {
            if !system_block.is_empty() {
                system_block.push_str("\n\n");
            }
            system_block.push_str(&notes);
        }
    }
    if let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) {
        let memo = agent::memo_prompt(ctx, group).await;
        if !memo.trim().is_empty() {
            if !system_block.is_empty() {
                system_block.push_str("\n\n");
            }
            system_block.push_str(&memo);
        }
        let gname: String;
        if let Ok(v) = ctx
            .satori_api("guild.get", json!({"guild_id": group}))
            .await
        {
            let root = v.get("result").unwrap_or(&v);
            gname = root
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let count = root.get("member_count").and_then(Value::as_u64);
            if !gname.is_empty() || count.is_some() {
                if !system_block.is_empty() {
                    system_block.push_str("\n\n");
                }
                system_block.push_str(&format!(
                    "## 当前群聊\n群名：{}{}",
                    if gname.is_empty() { group } else { &gname },
                    count.map(|c| format!("；成员数：{c}")).unwrap_or_default()
                ));
            }
        }
        if !event.self_id.is_empty()
            && let Ok(m) = ctx.member_get(group, &event.self_id).await
        {
            let mem = m.get("member").unwrap_or(&m);
            let card = mem
                .get("nick")
                .or_else(|| mem.get("name"))
                .or_else(|| mem.pointer("/user/name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let title = mem.get("title").and_then(Value::as_str).unwrap_or("");
            if let Some(avatar) = mem
                .pointer("/user/avatar")
                .or_else(|| mem.get("avatar"))
                .and_then(Value::as_str)
                && (avatar.starts_with("http://") || avatar.starts_with("https://"))
            {
                self_avatar_url = avatar.to_string();
            }
            if !card.is_empty() || !title.is_empty() {
                if !system_block.is_empty() {
                    system_block.push_str("\n\n");
                }
                system_block.push_str(&format!(
                    "## 你在本群的身份\n名片：{}；群头衔：{}",
                    if card.is_empty() {
                        "（未知）"
                    } else {
                        card
                    },
                    if title.is_empty() { "（无）" } else { title }
                ));
            }
        }
    }
    if local_tools {
        let brief = crate::social::sticker_brief(ctx, 10).await;
        if !brief.trim().is_empty() {
            if !system_block.is_empty() {
                system_block.push_str("\n\n");
            }
            system_block.push_str(&brief);
        }
        let block = full_agent_prompt_block(
            ctx,
            &event.platform,
            &event.login_id,
            event.group_id.as_deref(),
            &event.channel_id,
        );
        if !system_block.is_empty() {
            system_block.push_str("\n\n");
        }
        system_block.push_str(&block);
    }
    if !system_block.trim().is_empty() {
        messages.push(json!({ "role": "system", "content": system_block }));
    }
    let start = context.len().saturating_sub(cfg.chat_max_messages as usize);
    for m in &context[start..] {
        if m.role == "assistant" || m.role == "user" {
            messages.push(json!({ "role": m.role, "content": m.content }));
        }
    }
    messages.push(json!({ "role": "user", "content": current_user }));
    let room_key = room_job_key(&agent.name, private, user_id, event);
    let payload = json!({
        "agent": agent.name,
        "private": private,
        "user_id": user_id,
        "messages": messages,
        "model": effective_model,
        "thinking": thinking,
        "current_user": current_user,
        "images": captured.images.clone(),
        "image_labels": captured.image_labels.clone(),
        "image_refs": captured.avatars.clone(),
        "image_ref_names": captured.avatar_names.clone(),
        "attachment_files": captured.files.clone(),
        "attachment_records": captured.records.clone(),
        "attachment_issues": captured.issues.clone(),
        "regenerate": regenerate,
        "temp_mode": temp_mode,
        "event_id": event.event_id,
        "message_id": event.message_id,
        "reply_to": if event.message_id.is_empty() { Value::Null } else { json!(event.message_id) },
        "channel_id": event.channel_id,
        "group_id": event.group_id,
        "login_id": event.login_id,
        "event_text": event.text,
        "tools": agent.tools,
        "local_tools": local_tools,
        "owner": owner,
        "self_id": event.self_id,
        "platform": event.platform,
        "self_avatar_url": self_avatar_url,
        "self_avatar_key": self_avatar_key,
        "working_reaction": if reactable(event) {
            json!({
                "channel_id": event.channel_id,
                "message_id": event.message_id,
                "emoji_id": WORKING_EMOJI,
            })
        } else {
            Value::Null
        },
    });
    let opts = json!({
        "deadline_ms": 86_400_000,
        "max_attempts": 2,
        "priority": 5,
        "op_key": room_key,
        "replace": true,
        "dedupe_key": format!("{}:{}", event.event_id, if regenerate { "regen" } else { "chat" }),
    });
    match ctx.submit_job("chat", payload, opts).await {
        Ok(value) => {
            let job_id = value
                .get("job_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if job_id.is_empty() {
                reply(ctx, event, "❌ 任务提交失败：宿主未返回任务编号。").await;
                return;
            }
            if temp_mode {
                return;
            }
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut current = state::load(ctx);
            if let Some(target) = current
                .agents
                .iter_mut()
                .find(|a| a.name.eq_ignore_ascii_case(&agent.name))
            {
                if !regenerate {
                    let hist = target.history_mut(private, user_id);
                    let already = hist.iter().any(|m| m.role == "user" && m.note == job_id);
                    if !already {
                        let mut msg = ChatMessage::new("user", &current_user, user_id);
                        msg.note = job_id.clone();
                        msg.work = job_id;
                        msg.images = captured.images.clone();
                        msg.files = captured
                            .files
                            .iter()
                            .chain(captured.records.iter())
                            .cloned()
                            .collect();
                        hist.push(msg);
                        if hist.len() > 100 {
                            let drain = hist.len() - 100;
                            hist.drain(0..drain);
                        }
                    }
                }
                let _ = state::save(ctx, &current);
            }
        }
        Err(error) => {
            reply(ctx, event, &format!("❌ 任务提交失败：{error}")).await;
        }
    }
}

fn job_str<'a>(payload: &'a Value, key: &str) -> &'a str {
    payload.get(key).and_then(Value::as_str).unwrap_or("")
}

fn save_assistant_history(
    ctx: &PluginContext,
    agent_name: &str,
    private: bool,
    user_id: &str,
    job_id: &str,
    regenerate: bool,
    text: &str,
) {
    let _g = state::store_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut current = state::load(ctx);
    if let Some(target) = current
        .agents
        .iter_mut()
        .find(|a| a.name.eq_ignore_ascii_case(agent_name))
    {
        let hist = target.history_mut(private, user_id);
        if regenerate {
            while hist.last().is_some_and(|m| m.role == "assistant") {
                hist.pop();
            }
        }
        if !hist
            .iter()
            .any(|m| m.role == "assistant" && m.note == job_id)
        {
            let mut msg = ChatMessage::new("assistant", text, "");
            msg.note = job_id.to_string();
            msg.work = job_id.to_string();
            hist.push(msg);
            if hist.len() > 100 {
                let drain = hist.len() - 100;
                hist.drain(0..drain);
            }
        }
        let _ = state::save(ctx, &current);
    }
}

/// 后台任务的长错误信息尝试出提示卡片；独立 op_id 保证任务重试幂等，内容脱敏且不持久缓存。
async fn try_job_error_card(
    ctx: &PluginContext,
    job: &acumen_sdk::JobEnvelope,
    reply_to: Option<&str>,
    text: &str,
) -> Result<Option<&'static str>, ProtoError> {
    let cfg = OaiCfg::from_value(&ctx.config());
    if !card::should_render_notice_text(cfg.image_enabled, text, cfg.plain_text_max_chars) {
        return Ok(None);
    }
    let mut notice = card::Notice::from_plain(text);
    notice.file_label = "运行提示".into();
    let p = command_prefix(ctx);
    notice.hint = format!("{p}# 检查房间 · {p}oai 速查");
    let (rel, persistent) = match card::render_notice(ctx, &notice, cfg.image_scale, false).await {
        Ok(v) => v,
        Err(err) => {
            ctx.log(
                "warn",
                &format!("oai job error card render failed, fallback text: {err}"),
            );
            return Ok(None);
        }
    };
    let op = format!("job:{}:error-card", job.id);
    match send_card_file(
        ctx,
        &rel,
        "知微-运行提示.png",
        reply_to,
        Some(&op),
        persistent,
    )
    .await
    {
        CardSendOutcome::Sent => Ok(Some("sent")),
        CardSendOutcome::Unknown => Ok(Some("unknown")),
        CardSendOutcome::Cancelled => Err(ProtoError::new(
            "cancelled",
            "job error card send cancelled",
        )),
        CardSendOutcome::Failed => {
            ctx.log("warn", "oai job error card send failed, fallback text");
            Ok(None)
        }
    }
}

async fn deliver_job_error(
    ctx: &PluginContext,
    job: &acumen_sdk::JobEnvelope,
    reply_to: Option<&str>,
    error: String,
) -> Result<Value, ProtoError> {
    if let Some(state) = try_job_error_card(ctx, job, reply_to, &format!("❌ {error}")).await? {
        return Ok(
            json!({"error": error, "delivery": if state == "unknown" { "unknown" } else { "card" }}),
        );
    }
    let delivery = ctx
        .call_timeout(
            "send_message",
            json!({
                "text": format!("❌ {error}"),
                "reply_to": reply_to,
                "op_id": format!("job:{}:error", job.id),
            }),
            25_000,
        )
        .await;
    match delivery {
        Ok(_) => Ok(json!({"error": error})),
        Err(err) if err.code == "send_unknown" => {
            Ok(json!({"error": error, "delivery": "unknown"}))
        }
        Err(err)
            if err.code == "job_cancelled"
                || err.code == "job_expired"
                || err.code == "stale_token" =>
        {
            Err(ProtoError::new("cancelled", err.to_string()))
        }
        Err(err) => Err(ProtoError::retryable("send_failed", err.to_string())),
    }
}

/// 上下文压缩 / 交接摘要（recap）：较早对话总字数超过阈值时调用模型压缩成一段摘要，
/// 保留系统提示与最近消息；模型压缩失败时退回截断摘要，不让长任务把自己拖垮。
async fn compact_conversation(
    ctx: &PluginContext,
    model: &str,
    conversation: Vec<Value>,
    thinking: Option<&str>,
) -> Vec<Value> {
    let total_chars: usize = conversation.iter().map(context::content_chars).sum();
    if total_chars < 2_000_000 || conversation.len() <= 8 {
        return conversation;
    }
    let system: Vec<Value> = conversation
        .iter()
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("system"))
        .cloned()
        .collect();
    let rest: Vec<Value> = conversation
        .iter()
        .filter(|m| m.get("role").and_then(Value::as_str) != Some("system"))
        .cloned()
        .collect();
    if rest.len() <= 6 {
        return conversation;
    }
    // 从后往前保留最近约 1,000,000 字（含最近几轮工具调用），其余较早内容才压缩。
    let mut keep = 0usize;
    let mut kept_chars = 0usize;
    for m in rest.iter().rev() {
        let chars = context::content_chars(m);
        if keep >= 4 && kept_chars + chars > 1_000_000 {
            break;
        }
        kept_chars += chars;
        keep += 1;
    }
    let split = rest.len().saturating_sub(keep);
    if split < 2 {
        return conversation;
    }
    let older = &rest[..split];
    let recent = &rest[split..];
    let mut transcript = String::new();
    let mut transcript_chars = 0usize;
    for m in older {
        let role = m.get("role").and_then(Value::as_str).unwrap_or("");
        let owned;
        let text: &str = match m.get("content") {
            Some(Value::String(s)) => s.as_str(),
            Some(Value::Array(_)) | Some(Value::Object(_)) => {
                owned = m
                    .get("content")
                    .map(|c| {
                        c.as_array()
                            .map(|parts| {
                                parts
                                    .iter()
                                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join("")
                            })
                            .unwrap_or_else(|| c.to_string())
                    })
                    .unwrap_or_default();
                owned.as_str()
            }
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        let label = match role {
            "assistant" => "助手",
            "tool" => "工具结果",
            "user" => "用户",
            _ => role,
        };
        let clipped = context::truncate_chars_slice(text, 16_000);
        transcript.push('[');
        transcript.push_str(label);
        transcript.push_str("] ");
        transcript.push_str(clipped);
        transcript.push('\n');
        transcript_chars += label.chars().count() + clipped.chars().count() + 4;
        if transcript_chars > 2_000_000 {
            break;
        }
    }
    let mut summary = String::new();
    let compact_params = json!({
        "model": model,
        "thinking": thinking.unwrap_or("off"),
        "max_tokens": 8192,
        "messages": [
            {"role": "system", "content": "你是对话压缩助手。把较早的对话压缩成一份紧凑、可继续执行的交接摘要：保留已确认的事实、用户偏好与要求、做过的操作与结果、未完成事项与关键文件路径；不要编造，不要客套。用简短分段或要点输出。"},
            {"role": "user", "content": format!("请压缩以下较早对话：\n{}", transcript)}
        ]
    });
    if let Ok(value) = state::complete(ctx, compact_params).await {
        summary = value
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .chars()
            .take(64_000)
            .collect();
    }
    if summary.is_empty() {
        summary = format!(
            "（较早 {} 条对话因长度已省略，摘要生成失败；最近对话与工具结果仍保留。）",
            older.len()
        );
    }
    let mut out = system;
    out.push(json!({"role": "system", "content": format!("## 较早对话的交接摘要（recap，已自动压缩；后续据此继续）\n{summary}")}));
    out.extend(recent.iter().cloned());
    ctx.log(
        "info",
        &format!(
            "oai compacted {} older messages into recap ({} chars)",
            older.len(),
            summary.chars().count()
        ),
    );
    out
}

pub(crate) async fn run_chat_job(
    ctx: &PluginContext,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, ProtoError> {
    let payload = &job.payload;
    let agent_name = job_str(payload, "agent").to_string();
    let private = payload
        .get("private")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let user_id = job_str(payload, "user_id").to_string();
    let oai_config_value = ctx.config();
    let cfg = OaiCfg::from_value(&oai_config_value);
    let stored = {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::load(ctx)
    };
    let model = {
        let raw = job_str(payload, "model").trim().to_string();
        if raw.is_empty() {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let latest = state::load(ctx);
            state::effective_default_model(&cfg, &latest)
        } else {
            raw
        }
    };
    let thinking = payload
        .get("thinking")
        .and_then(Value::as_str)
        .map(str::to_string);
    let regenerate = payload
        .get("regenerate")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let temp_mode = payload
        .get("temp_mode")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let current_user = job_str(payload, "current_user").to_string();
    let messages = payload
        .get("messages")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let reply_to = payload
        .get("reply_to")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let tools_level = job_str(payload, "tools").to_string();
    let trigger_text = payload
        .get("event_text")
        .and_then(Value::as_str)
        .unwrap_or(&current_user)
        .to_string();
    let image_names: Vec<String> = payload
        .get("images")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let image_refs: Vec<String> = payload
        .get("image_refs")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let is_image = media::is_image_model(&model);
    if is_image {
        // 图像房间的提示词只带房间人格（system_prompt）与用户画图指令；
        // 运行时系统块里的群资料/身份/表情库等上下文不应混入绘图提示词。
        let system_prompt = stored
            .agents
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&agent_name))
            .map(|a| a.system_prompt.trim().to_string())
            .unwrap_or_default();
        let mut full_prompt = String::new();
        if !system_prompt.trim().is_empty() {
            full_prompt.push_str(system_prompt.trim());
            full_prompt.push('\n');
        }
        full_prompt.push_str(&current_user);
        let _ = (&image_names, &image_refs);
        let request = media::ImageRequest {
            model_spec: model.clone(),
            prompts: vec![full_prompt],
            base_options: media::ImageOptions::default(),
            refs: image_refs::payload_refs(payload),
            fallback_refs: Vec::new(),
            reply_to: reply_to.clone(),
            job_id: job.id.clone(),
            agent_name: agent_name.clone(),
            allow_size_fallback: false,
            attachment_issues: image_refs::payload_attachment_issues(payload),
            extra_notes: Vec::new(),
        };
        let result = media::generate_images(ctx, &cfg, &stored, request).await;
        return match result {
            Ok(outcome) => {
                let history_text = outcome.history_text;
                if !temp_mode {
                    save_assistant_history(
                        ctx,
                        &agent_name,
                        private,
                        &user_id,
                        &job.id,
                        regenerate,
                        &history_text,
                    );
                }
                Ok(json!({"media": "image", "text_chars": history_text.chars().count()}))
            }
            Err(error) => {
                if ctx.is_cancelled() {
                    return Err(ProtoError::new(
                        "cancelled",
                        "cancelled during media generation",
                    ));
                }
                deliver_job_error(ctx, job, reply_to.as_deref(), error).await
            }
        };
    }
    let search_cfg = search::SearchConfig::from_ctx(ctx);
    let use_web = search_cfg.enabled
        && matches!(tools_level.as_str(), "web" | "full")
        && ctx.has_permission("network");
    let owner = payload
        .get("owner")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| cfg.is_admin_identity(&user_id, &job.self_id, false));
    let local_tools = payload
        .get("local_tools")
        .and_then(Value::as_bool)
        .unwrap_or(owner)
        && tools_level == "full";
    let use_tools = use_web || local_tools;
    let mut conversation = messages.as_array().cloned().unwrap_or_default();
    if !image_names.is_empty() {
        let mut parts: Vec<Value> = vec![json!({"type": "text", "text": current_user.clone()})];
        for name in image_names.iter().take(cfg.chat_max_images as usize) {
            match speech::normalize_image_to_data_url(ctx, name) {
                Ok(data_url) => {
                    parts.push(json!({"type": "image_url", "image_url": {"url": data_url}}))
                }
                Err(error) => ctx.log("info", &format!("oai image not decodable: {name}: {error}")),
            }
        }
        if parts.len() > 1
            && let Some(last) = conversation
                .iter_mut()
                .rev()
                .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        {
            last["content"] = json!(parts);
        }
    }
    conversation = compact_conversation(ctx, &model, conversation, thinking.as_deref()).await;
    // 头像描述：按账号缓存，内容没变不重复看；第一次或换头像时才调用视觉模型。
    let self_avatar_url = payload
        .get("self_avatar_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let self_avatar_key = payload
        .get("self_avatar_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if !self_avatar_url.is_empty() && !self_avatar_key.is_empty() {
        let avatar_model = crate::social::resolve_vision_model(ctx, &cfg, "");
        match crate::social::avatar_note(ctx, &cfg, self_avatar_key, self_avatar_url, &avatar_model)
            .await
        {
            Ok(note) => {
                if let Some(warning) = note.warning.filter(|w| !w.contains("稍后重试")) {
                    ctx.log("debug", &format!("头像描述沿用旧记录：{warning}"));
                }
                let note_text = note.note.trim().trim_end_matches(['。', '.']);
                if !note_text.is_empty() {
                    let block = format!(
                        "你的头像：{note_text}。有人夸头像或问你头像是什么，说的就是这张。"
                    );
                    if let Some(sys) = conversation
                        .iter_mut()
                        .find(|m| m.get("role").and_then(Value::as_str) == Some("system"))
                    {
                        let old = sys
                            .get("content")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        sys["content"] = json!(format!("{old}\n\n## 你的头像\n{block}"));
                    } else {
                        conversation.insert(
                            0,
                            json!({"role": "system", "content": format!("## 你的头像\n{block}")}),
                        );
                    }
                }
            }
            Err(error) => {
                if !error.contains("稍后重试") {
                    ctx.log("debug", &format!("头像描述暂不可用：{error}"));
                }
            }
        }
    }
    let mut tool_session = search::Session::new(&search_cfg);
    let mut tool_state = agent::ToolState::default();
    let mut final_text: Option<String>;
    let mut first_error: Option<String> = None;
    let mut base_tool_defs: Vec<Value> = Vec::new();
    if use_web && let Some(arr) = search::tool_definitions().as_array() {
        base_tool_defs.extend(arr.iter().cloned());
    }
    if local_tools {
        if let Some(arr) = local::definitions(cfg.host_shell_enabled).as_array() {
            base_tool_defs.extend(arr.iter().cloned());
        }
        base_tool_defs.extend(agent::definitions());
    }
    let mut tool_rounds = 0u32;
    let mut tools_degraded = false;
    let mut image_delivery_summary: Option<String> = None;
    let mut image_failure: Option<String> = None;
    let mut empty_recovery = context::EmptyReplyRecovery::new(None, thinking.clone());
    loop {
        if ctx.is_cancelled() {
            return Err(ProtoError::new("cancelled", "cancelled before model call"));
        }
        // 每轮刷新工具目录：模型在任务中途用 bash 新建的 CLI 扩展工具下一轮即可直接调用。
        let mut tool_defs = base_tool_defs.clone();
        if local_tools {
            tool_defs.extend(harness::cli_definitions(ctx));
        }
        let mut opts = state::CompleteOptions {
            model: &model,
            messages: &conversation,
            tools: (use_tools && !tools_degraded).then_some(tool_defs.as_slice()),
            thinking: empty_recovery.thinking.as_deref(),
            temperature: None,
            max_tokens: empty_recovery.max_tokens,
            timeout_ms: None,
        };
        let mut attempt = 0u32;
        let mut retried_without_tools = false;
        let turn = loop {
            match state::complete_request(ctx, &opts).await {
                Ok(turn) => {
                    if retried_without_tools {
                        tools_degraded = true;
                    }
                    break Ok(turn);
                }
                Err(error) => {
                    // 部分兼容网关不支持 tools 参数：带工具失败时退回无工具再试并记住降级。
                    if opts.tools.is_some()
                        && attempt == 0
                        && (error.contains("400") || error.to_lowercase().contains("tool"))
                    {
                        opts.tools = None;
                        retried_without_tools = true;
                        attempt += 1;
                        continue;
                    }
                    if attempt < 2 && state::is_retryable_model_error(&error) {
                        let delay = 150u64 << attempt;
                        attempt += 1;
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                        if ctx.is_cancelled() {
                            return Err(ProtoError::new(
                                "cancelled",
                                "cancelled during model call",
                            ));
                        }
                        continue;
                    }
                    break Err(error);
                }
            }
        };
        if ctx.is_cancelled() {
            return Err(ProtoError::new("cancelled", "cancelled during model call"));
        }
        let turn = match turn {
            Ok(turn) => turn,
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error.clone());
                }
                if tool_rounds > 0 {
                    // Qwen 已经把图片发出。后置总结请求失败不能把成功的图片任务
                    // 伪装成失败，否则用户会同时看到图片和一条误导性的错误消息。
                    if let Some(summary) = image_delivery_summary.clone() {
                        ctx.log(
                            "warn",
                            &format!("image delivered but post-tool summary failed: {error}"),
                        );
                        final_text = Some(summary);
                    } else {
                        // 工具轮后模型失败：用清晰提示收尾，绝不泄露内部过程。
                        final_text = Some(format!("❌ 工具已执行，但模型总结失败：{error}"));
                    }
                    break;
                }
                let final_attempt = job.attempts >= job.max_attempts;
                if !final_attempt {
                    return Err(ProtoError::retryable("oai_model", error));
                }
                if let Some(state) =
                    try_job_error_card(ctx, job, reply_to.as_deref(), &format!("❌ {error}"))
                        .await?
                {
                    if state == "unknown" {
                        return Ok(json!({"error": error, "delivery": "unknown"}));
                    }
                    return Ok(json!({"error": error, "card": true}));
                }
                let delivery = ctx
                    .call_timeout(
                        "send_message",
                        json!({
                            "text": format!("❌ {error}"),
                            "reply_to": reply_to,
                            "op_id": format!("job:{}:error", job.id),
                        }),
                        25_000,
                    )
                    .await;
                if let Err(err) = delivery {
                    if err.code == "send_unknown" {
                        return Ok(json!({"error": error, "delivery": "unknown"}));
                    }
                    return Err(ProtoError::new("send_failed", err.to_string()));
                }
                return Ok(json!({"error": error}));
            }
        };
        let text = turn.text.trim().to_string();
        if turn.tool_calls.is_empty() {
            if text.is_empty() {
                // 思考模型只输出 reasoning_content（例如输出预算被思考耗尽）时绝不把过程当答复。
                let incomplete =
                    !turn.reasoning.trim().is_empty() || turn.finish_reason == "length";
                if incomplete && empty_recovery.recover() {
                    if empty_recovery.take_nudge() {
                        conversation.push(json!({
                            "role": "user",
                            "content": context::EMPTY_REPLY_NUDGE
                        }));
                    }
                    ctx.log(
                        "info",
                        &format!(
                            "oai empty model reply recovered (attempt {}/{}, finish_reason={}, thinking={})",
                            empty_recovery.attempts(),
                            context::EMPTY_RECOVERY_LIMIT,
                            if turn.finish_reason.is_empty() {
                                "unknown"
                            } else {
                                &turn.finish_reason
                            },
                            empty_recovery.thinking.as_deref().unwrap_or("default"),
                        ),
                    );
                    continue;
                }
                final_text = Some(if let Some(summary) = image_delivery_summary.clone() {
                    summary
                } else if tool_rounds > 0 {
                    "❌ 工具已执行，但模型没有返回最终结果，请稍后重试。".into()
                } else {
                    "❌ 模型没有返回最终结果，请稍后重试。".into()
                });
                break;
            }
            final_text = Some(text);
            break;
        }
        if !use_tools || tools_degraded {
            // 工具不可用却返回工具调用：绝不把过程文字当答复；有正文才作为兜底。
            final_text = Some(if text.is_empty() {
                "❌ 模型请求了工具调用，但当前房间未启用工具。".into()
            } else {
                text
            });
            break;
        }
        conversation.push(state::assistant_tool_message(&turn, &turn.tool_calls));
        for call in &turn.tool_calls {
            if ctx.is_cancelled() {
                return Err(ProtoError::new(
                    "cancelled",
                    "cancelled during tool execution",
                ));
            }
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = agent::canonical_tool_name(
                call.pointer("/function/name")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            );
            let args: Value = match agent::parse_tool_arguments(call) {
                Ok(args) => args,
                Err(error) => {
                    let content = format!(
                        "参数解析失败：{error}。请重新调用 {name} 并提供合法 JSON 参数。"
                    );
                    conversation.push(json!({
                        "role": "tool",
                        "tool_call_id": id,
                        "content": content,
                    }));
                    continue;
                }
            };
            let result = match name.as_str() {
                "web_search" if use_web => {
                    let query = args.get("query").and_then(Value::as_str).unwrap_or("");
                    let site = args.get("site").and_then(Value::as_str);
                    let count = args
                        .get("count")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    search::web_search(
                        ctx,
                        &oai_config_value,
                        &mut tool_session,
                        query,
                        site,
                        count,
                    )
                    .await
                }
                "web_fetch" if use_web => {
                    let url = args.get("url").and_then(Value::as_str).unwrap_or("");
                    let offset = args
                        .get("offset")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    search::web_fetch(ctx, &oai_config_value, &mut tool_session, url, offset).await
                }
                "image_search" if use_web => {
                    let ori_question = if current_user.trim().is_empty() {
                        trigger_text.as_str()
                    } else {
                        current_user.as_str()
                    };
                    match image_search::run(
                        ctx,
                        &search_cfg,
                        &mut tool_session,
                        &args,
                        ori_question,
                    )
                    .await
                    {
                        Ok(outcome) => {
                            tool_state.pending_images.extend(outcome.images);
                            Ok(outcome.text)
                        }
                        Err(error) => Err(error),
                    }
                }
                other if local_tools && local::is_local_tool(other) => {
                    local::execute(ctx, other, &args).await
                }
                other
                    if local_tools
                        && other != "web_search"
                        && other != "web_fetch"
                        && other != "image_search" =>
                {
                    if harness::discover_cli_tools(ctx)
                        .iter()
                        .any(|t| t.name == other)
                    {
                        harness::execute_cli_tool(ctx, other, &args).await
                    } else {
                        agent::execute(ctx, &cfg, job, other, &args, &mut tool_state).await
                    }
                }
                other => Err(format!(
                    "未知工具：{other}。可用工具见工具列表；画图请调用 image_generate。"
                )),
            };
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
            conversation.push(json!({
                "role": "tool",
                "tool_call_id": id,
                "content": content,
            }));
            if !tool_state.pending_images.is_empty() {
                let mut parts: Vec<Value> =
                    vec![json!({"type": "text", "text": "（下面是工具附上的图片，直接查看即可）"})];
                for url in tool_state.pending_images.drain(..) {
                    parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                }
                conversation.push(json!({"role": "user", "content": parts}));
            }
        }
        tool_rounds = tool_rounds.saturating_add(1);
        empty_recovery.reset();
    }
    if let Some(error) = first_error {
        let text_now = final_text.clone().unwrap_or_default();
        if text_now.is_empty() {
            final_text = Some(format!("❌ {error}"));
        }
    }
    let text = agent::sanitize_final_reply(
        &final_text.unwrap_or_default(),
        image_delivery_summary.is_some(),
        image_failure.as_deref(),
        image_delivery_summary.as_deref(),
    );
    if text.is_empty() {
        let delivery = ctx
            .call_timeout(
                "send_message",
                json!({
                    "text": "❌ 模型没有返回内容。",
                    "reply_to": reply_to,
                    "op_id": format!("job:{}:error", job.id),
                }),
                25_000,
            )
            .await;
        if let Err(err) = delivery {
            if err.code == "send_unknown" {
                return Ok(json!({"delivery": "unknown"}));
            }
            return Err(ProtoError::new("send_failed", err.to_string()));
        }
        return Ok(json!({"empty": true}));
    }
    // 发送前保存历史（以 job id 去重，重试/恢复不重复写入）；紧接着用同一 op_id 发送，宿主保证至多一次副作用。
    if !temp_mode {
        save_assistant_history(
            ctx,
            &agent_name,
            private,
            &user_id,
            &job.id,
            regenerate,
            &text,
        );
    }
    // 长回复按配置渲染成卡片图；出图成功只发图不补等价文本，失败回退文字。
    let mut card_sent = false;
    if card::should_render(cfg.image_enabled, &text, cfg.plain_text_max_chars) {
        let footer = if cfg.show_trace_footer {
            let elapsed = (chrono::Utc::now().timestamp_millis() - job.created_at as i64).max(0);
            format!("模型 {} · {} ms", model, elapsed)
        } else {
            String::new()
        };
        match card::render(ctx, &agent_name, &text, &footer, cfg.image_scale, &job.id).await {
            Ok(rel) => {
                let name = format!("{}.png", agent_name.chars().take(20).collect::<String>());
                let op = format!("job:{}:card", job.id);
                match send_card_file(ctx, &rel, &name, reply_to.as_deref(), Some(&op), false).await
                {
                    CardSendOutcome::Sent => {
                        card_sent = true;
                    }
                    CardSendOutcome::Unknown => {
                        return Ok(json!({"delivery": "unknown", "card": true}));
                    }
                    CardSendOutcome::Cancelled => {
                        return Err(ProtoError::new("cancelled", "card send cancelled"));
                    }
                    CardSendOutcome::Failed => {
                        ctx.log("warn", "oai card send failed, fallback text")
                    }
                }
            }
            Err(error) => ctx.log(
                "warn",
                &format!("oai card render failed, fallback text: {error}"),
            ),
        }
    }
    if !card_sent {
        match ctx
            .call_timeout(
                "send_message",
                json!({
                    "text": text,
                    "reply_to": reply_to,
                    "op_id": format!("job:{}", job.id),
                }),
                25_000,
            )
            .await
        {
            Ok(_) => {}
            Err(error) if error.code == "send_unknown" => {
                return Ok(json!({"delivery": "unknown"}));
            }
            Err(error)
                if error.code == "job_cancelled"
                    || error.code == "job_expired"
                    || error.code == "stale_token" =>
            {
                return Err(ProtoError::new("cancelled", error.to_string()));
            }
            Err(error) => return Err(ProtoError::retryable("send_failed", error.to_string())),
        }
    }
    // 语音回复（keyword/always）：合成 WAV → 转 MP3 → 以语音气泡单独发一条。
    if speech::wants_tts(&cfg.deepseek, &trigger_text) {
        match speech::synthesize_wav(ctx, &cfg, &stored, &text).await {
            Ok(wav) => match speech::wav_to_mp3(ctx, &wav, &job.id).await {
                Ok((rel, bytes)) => {
                    let dest = ctx.data_dir().join(&rel);
                    if let Some(parent) = dest.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match std::fs::write(&dest, &bytes) {
                        Ok(()) => {
                            let send = ctx.call_timeout("send_file", json!({
                                "path": rel, "name": "voice.mp3", "mime": "audio/mpeg", "audio": true,
                                "op_id": format!("job:{}:tts", job.id),
                            }), 30_000).await;
                            let _ = std::fs::remove_file(&dest);
                            match send {
                                Ok(_) => {}
                                Err(error) if error.code == "send_unknown" => {
                                    return Ok(json!({"delivery": "unknown"}));
                                }
                                Err(error)
                                    if error.code == "job_cancelled"
                                        || error.code == "job_expired"
                                        || error.code == "stale_token" =>
                                {
                                    return Err(ProtoError::new("cancelled", error.to_string()));
                                }
                                Err(error) => ctx.log(
                                    "warn",
                                    &format!("oai tts send failed: {}", error.message),
                                ),
                            }
                        }
                        Err(error) => ctx.log("warn", &format!("oai tts write failed: {error}")),
                    }
                }
                Err(error) => ctx.log("warn", &format!("oai tts convert failed: {error}")),
            },
            Err(error) => ctx.log("info", &format!("oai tts skipped: {error}")),
        }
    }
    Ok(json!({"text_chars": text.chars().count(), "card": card_sent}))
}

async fn run_reminder_task(
    ctx: &PluginContext,
    job: &acumen_sdk::JobEnvelope,
) -> Result<Value, ProtoError> {
    let payload = &job.payload;
    let agent_name = job_str(payload, "agent").to_string();
    let private = payload
        .get("private")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let user_id = job_str(payload, "user_id").to_string();
    let prompt = job_str(payload, "prompt").to_string();
    let owner_flag = payload
        .get("owner")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cfg = OaiCfg::from_value(&ctx.config());
    let stored = {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::load(ctx)
    };
    let Some(agent) = stored
        .agents
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&agent_name))
        .cloned()
    else {
        let _ = ctx
            .send_text(&format!("❌ 定时任务找不到房间「{agent_name}」，已跳过。"))
            .await;
        return Ok(json!({"skipped": true, "reason": "room missing"}));
    };
    let model = if agent.model.trim().is_empty() {
        state::effective_default_model(&cfg, &stored)
    } else {
        agent.model.clone()
    };
    let thinking = agent.effective_thinking(&model, &cfg.agent_default_thinking);
    let history = agent.history(private, &user_id).to_vec();
    let owner = owner_flag || cfg.is_admin_identity(&user_id, &job.self_id, false);
    let mut system_block = agent.system_prompt.trim().to_string();
    if owner {
        let notes = agent::owner_notes_prompt(ctx).await;
        if !notes.trim().is_empty() {
            if !system_block.is_empty() {
                system_block.push_str("\n\n");
            }
            system_block.push_str(&notes);
        }
    }
    if let Some(group) = job.group_id.as_deref().filter(|g| !g.is_empty()) {
        let memo = agent::memo_prompt(ctx, group).await;
        if !memo.trim().is_empty() {
            if !system_block.is_empty() {
                system_block.push_str("\n\n");
            }
            system_block.push_str(&memo);
        }
    }
    if agent.tools == "full" && owner {
        if !system_block.is_empty() {
            system_block.push_str("\n\n");
        }
        system_block.push_str(&full_agent_prompt_block(
            ctx,
            &job.platform,
            &job.login_id,
            job.group_id.as_deref(),
            &job.channel_id,
        ));
    }
    let mut messages: Vec<Value> = Vec::new();
    if !system_block.trim().is_empty() {
        messages.push(json!({"role": "system", "content": system_block}));
    }
    let start = history.len().saturating_sub(cfg.chat_max_messages as usize);
    for m in &history[start..] {
        if m.role == "assistant" || m.role == "user" {
            messages.push(json!({"role": m.role, "content": m.content}));
        }
    }
    messages.push(json!({"role": "user", "content": prompt}));
    let local_tools = agent.tools == "full" && owner;
    let chat_job = acumen_sdk::JobEnvelope {
        kind: "chat".into(),
        payload: json!({
            "agent": agent.name, "private": private, "user_id": user_id, "messages": messages,
            "model": model, "thinking": thinking, "current_user": prompt, "images": [],
            "regenerate": false, "temp_mode": false, "event_text": prompt, "tools": agent.tools,
            "local_tools": local_tools, "owner": owner, "reminder": true,
            "self_id": job.self_id, "platform": job.platform,
        }),
        ..job.clone()
    };
    ctx.log(
        "info",
        &format!(
            "oai reminder task running for room {} ({})",
            agent.name, job.id
        ),
    );
    run_chat_job(ctx, &chat_job).await
}

fn room_summary(a: &Agent, default_model: &str) -> Value {
    let mut priv_users: Vec<Value> = a.private_histories.iter().map(|(uid, hist)| {
        json!({ "user_id": uid, "count": hist.len(), "last_at": hist.last().map(|m| m.timestamp).unwrap_or(0) })
    }).collect();
    priv_users.sort_by(|x, y| y["last_at"].as_i64().cmp(&x["last_at"].as_i64()));
    let priv_total: usize = a.private_histories.values().map(Vec::len).sum();
    let model = if a.model.trim().is_empty() {
        default_model.to_string()
    } else {
        a.model.clone()
    };
    json!({
        "name": a.name,
        "description": a.description,
        "model": model,
        "model_custom": !a.model.trim().is_empty(),
        "thinking": a.thinking,
        "tools": if a.tools.trim().is_empty() { "off" } else { a.tools.as_str() },
        "system_prompt_chars": a.system_prompt.chars().count(),
        "public_count": a.public_history.len(),
        "public_last_at": a.public_history.last().map(|m| m.timestamp).unwrap_or(0),
        "private_total": priv_total,
        "private_users": priv_users,
        "created_at": a.created_at,
    })
}

fn inbox_files(ctx: &PluginContext) -> Vec<Value> {
    let dir = ctx.data_dir().join("inbox");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty()
            || name.starts_with('.')
            || name.len() > 160
            || name.contains(['/', '\\', '\0'])
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        out.push(json!({ "name": name, "size": meta.len(), "mtime": mtime }));
    }
    out.sort_by(|x, y| y["mtime"].as_i64().cmp(&x["mtime"].as_i64()));
    out.truncate(100);
    out
}

fn provider_used_by(cfg: &OaiCfg, stored: &StoredConfig, name: &str) -> Vec<String> {
    let mut used = Vec::new();
    let default = state::effective_default_model(cfg, stored);
    let (provider, _) = crate::parser::split_provider(&default);
    if provider
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case(name))
    {
        used.push(format!("默认模型（{default}）"));
    }
    for room in &stored.agents {
        let (provider, _) = crate::parser::split_provider(&room.model);
        if provider
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(name))
        {
            used.push(format!("房间「{}」", room.name));
        }
    }
    used
}

fn normalize_provider_name(raw: &str) -> Result<String, String> {
    let name = raw.trim().to_ascii_lowercase();
    if name.is_empty() {
        return Err("请填写供应商标识".into());
    }
    if name == "默认接口" || name == "default" {
        return Err("「默认接口」由指令接入单独管理，请另取一个供应商标识".into());
    }
    if name.len() > 32
        || !name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(
            "供应商标识需为 1-32 位小写字母、数字、短横线、下划线或点，且以字母或数字开头".into(),
        );
    }
    Ok(name)
}

fn normalize_models_param(params: &Value, key: &str) -> Option<Vec<String>> {
    let arr = params.get(key).and_then(Value::as_array)?;
    let mut out: Vec<String> = Vec::new();
    for item in arr {
        let Some(text) = item.as_str() else { continue };
        let trimmed = text.trim();
        if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) && out.len() < 4000 {
            out.push(trimmed.to_string());
        }
    }
    Some(out)
}

fn message_value(m: &ChatMessage) -> Value {
    json!({
        "role": m.role, "content": m.content, "images": m.images, "files": m.files,
        "timestamp": m.timestamp, "from": m.from, "note": m.note, "work": m.work,
    })
}
async fn oai_panel_room_action(
    ctx: &PluginContext,
    action: &str,
    params: &Value,
) -> Result<Option<Value>, ProtoError> {
    let text = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string()
    };
    match action {
        "room_detail" => {
            let name = text("name");
            let scope = {
                let s = text("scope");
                if s.is_empty() {
                    "public".to_string()
                } else {
                    s
                }
            };
            let uid = text("user_id");
            let cfg = OaiCfg::from_value(&ctx.config());
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let stored = state::load(ctx);
            let default_model = state::effective_default_model(&cfg, &stored);
            let Some(agent) = stored
                .agents
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(&name))
            else {
                return Err(ProtoError::new("not_found", format!("房间 {name} 不存在")));
            };
            let hist: &[ChatMessage] = match scope.as_str() {
                "private" => agent
                    .private_histories
                    .get(&uid)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                _ => agent.public_history.as_slice(),
            };
            let total = hist.len();
            let start = total.saturating_sub(200);
            let messages: Vec<Value> = hist[start..].iter().map(message_value).collect();
            let mut summary = room_summary(agent, &default_model);
            if let Some(obj) = summary.as_object_mut() {
                obj.insert("system_prompt".into(), json!(agent.system_prompt));
            }
            Ok(Some(json!({
                "ok": true, "room": summary, "scope": scope, "user_id": uid,
                "messages": messages, "total": total, "truncated": start > 0,
            })))
        }
        "room_save" => {
            let name = text("name");
            let original = text("original_name");
            if !parser::valid_agent_name(&name) {
                return Err(ProtoError::new(
                    "bad_request",
                    "房间名不合法：1-7 个字，不含空格、符号、短横线",
                ));
            }
            let description = text("description");
            if description.chars().count() > 160 {
                return Err(ProtoError::new("bad_request", "描述最多 160 字"));
            }
            let model = text("model");
            if model.chars().count() > 120 {
                return Err(ProtoError::new("bad_request", "模型名最多 120 字"));
            }
            let thinking_raw = text("thinking");
            let thinking = if thinking_raw.is_empty() {
                String::new()
            } else {
                state::normalize_thinking(&thinking_raw).ok_or_else(|| {
                    ProtoError::new(
                        "bad_request",
                        "思考强度只认 off/minimal/low/medium/high/xhigh/max",
                    )
                })?
            };
            let tools_raw = text("tools").to_ascii_lowercase();
            let tools = match tools_raw.as_str() {
                "" => "off".to_string(),
                "off" | "web" | "full" => tools_raw,
                _ => {
                    return Err(ProtoError::new(
                        "bad_request",
                        "工具档位只认 off / web / full",
                    ));
                }
            };
            let system_prompt = params
                .get("system_prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if system_prompt.chars().count() > 20000 {
                return Err(ProtoError::new("bad_request", "系统提示词最多 20000 字"));
            }
            let cfg = OaiCfg::from_value(&ctx.config());
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut stored = state::load(ctx);
            let existing = if original.is_empty() {
                None
            } else {
                let found = stored
                    .agents
                    .iter()
                    .position(|a| a.name.eq_ignore_ascii_case(&original));
                if found.is_none() {
                    return Err(ProtoError::new(
                        "not_found",
                        format!("房间 {original} 不存在"),
                    ));
                }
                found
            };
            if stored
                .agents
                .iter()
                .enumerate()
                .any(|(i, a)| Some(i) != existing && a.name.eq_ignore_ascii_case(&name))
            {
                return Err(ProtoError::new("conflict", format!("房间 {name} 已存在")));
            }
            let created;
            let summary;
            if let Some(idx) = existing {
                {
                    let a = &mut stored.agents[idx];
                    a.name = name.clone();
                    a.description = description;
                    a.model = model;
                    a.thinking = thinking;
                    a.tools = tools;
                    a.system_prompt = system_prompt;
                }
                created = false;
                summary = room_summary(
                    &stored.agents[idx],
                    &state::effective_default_model(&cfg, &stored),
                );
            } else {
                if stored.agents.len() >= 100 {
                    return Err(ProtoError::new("bad_request", "房间数量已达上限 100"));
                }
                let mut room = Agent::new(&name, &model, &system_prompt, &description);
                room.thinking = thinking;
                room.tools = tools;
                stored.agents.push(room);
                created = true;
                summary = room_summary(
                    stored.agents.last().expect("room"),
                    &state::effective_default_model(&cfg, &stored),
                );
            }
            state::save(ctx, &stored).map_err(|e| ProtoError::new("io", e.to_string()))?;
            ctx.log(
                "info",
                &format!("oai panel room_save name={name} created={created}"),
            );
            Ok(Some(
                json!({ "ok": true, "created": created, "room": summary }),
            ))
        }
        "room_delete" => {
            let name = text("name");
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut stored = state::load(ctx);
            let before = stored.agents.len();
            stored
                .agents
                .retain(|a| !a.name.eq_ignore_ascii_case(&name));
            if stored.agents.len() == before {
                return Err(ProtoError::new("not_found", format!("房间 {name} 不存在")));
            }
            state::save(ctx, &stored).map_err(|e| ProtoError::new("io", e.to_string()))?;
            ctx.log("info", &format!("oai panel room_delete name={name}"));
            Ok(Some(json!({ "ok": true, "deleted": name })))
        }
        "room_clear" => {
            let name = text("name");
            let scope = {
                let s = text("scope");
                if s.is_empty() {
                    "public".to_string()
                } else {
                    s
                }
            };
            let uid = text("user_id");
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut stored = state::load(ctx);
            let Some(idx) = stored
                .agents
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(&name))
            else {
                return Err(ProtoError::new("not_found", format!("房间 {name} 不存在")));
            };
            let removed;
            match scope.as_str() {
                "public" => {
                    removed = stored.agents[idx].public_history.len();
                    stored.agents[idx].public_history.clear();
                }
                "private" => {
                    if uid.is_empty() {
                        return Err(ProtoError::new("bad_request", "清空私聊历史需要 user_id"));
                    }
                    removed = stored.agents[idx]
                        .private_histories
                        .remove(&uid)
                        .map(|h| h.len())
                        .unwrap_or(0);
                }
                "all" => {
                    let a = &mut stored.agents[idx];
                    removed = a.public_history.len()
                        + a.private_histories.values().map(Vec::len).sum::<usize>();
                    a.public_history.clear();
                    a.private_histories.clear();
                }
                _ => {
                    return Err(ProtoError::new(
                        "bad_request",
                        "scope 只认 public / private / all",
                    ));
                }
            }
            state::save(ctx, &stored).map_err(|e| ProtoError::new("io", e.to_string()))?;
            ctx.log(
                "info",
                &format!("oai panel room_clear name={name} scope={scope} removed={removed}"),
            );
            Ok(Some(
                json!({ "ok": true, "removed": removed, "scope": scope }),
            ))
        }
        "inbox_clear" => {
            let dir = ctx.data_dir().join("inbox");
            let mut removed = 0usize;
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if entry.file_type().map(|t| t.is_file()).unwrap_or(false)
                        && std::fs::remove_file(entry.path()).is_ok()
                    {
                        removed += 1;
                    }
                }
            }
            ctx.log("info", &format!("oai panel inbox_clear removed={removed}"));
            Ok(Some(json!({ "ok": true, "removed": removed })))
        }
        _ => Ok(None),
    }
}

struct Oai;

#[async_trait::async_trait]
impl Plugin for Oai {
    fn manifest(&self) -> Manifest {
        // 运行时优先读取宿主投放的 manifest.json（改版本/文案/配置 schema 零编译）；
        // 单测与开发态回退到编译期 crate 目录路径。
        if let Ok(dir) = std::env::var("ACUMEN_PACKAGE_DIR")
            && let Ok(text) =
                std::fs::read_to_string(std::path::Path::new(&dir).join("manifest.json"))
            && let Ok(manifest) = serde_json::from_str::<Manifest>(&text)
        {
            return manifest;
        }
        let fallback = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("manifest.json");
        std::fs::read_to_string(fallback)
            .ok()
            .and_then(|text| serde_json::from_str::<Manifest>(&text).ok())
            .expect("oai manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let _g = state::store_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = state::load(ctx);
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic == "schedule.tick" {
            if event.payload.get("kind").and_then(Value::as_str) == Some("oai_reminder_tick") {
                let filter = event.payload.get("target_key").and_then(Value::as_str);
                match reminders::tick(ctx, filter).await {
                    Ok(v) => {
                        if v.get("fired").and_then(Value::as_u64).unwrap_or(0) > 0 {
                            ctx.log("info", &format!("oai reminders tick: {v}"));
                        }
                    }
                    Err(error) => ctx.log("warn", &format!("oai reminders tick failed: {error}")),
                }
            } else if event.payload.get("kind").and_then(Value::as_str) == Some("social_sweep") {
                let cfg = OaiCfg::from_value(&ctx.config());
                if cfg.enabled && cfg.vision_enabled {
                    // 同一时刻多个群的扫表情 tick 合并成一个运行中的任务，避免并发重复调用视觉模型。
                    let opts = json!({ "deadline_ms": 180_000, "max_attempts": 1, "op_key": "oai_social_sweep" });
                    if let Err(error) = ctx
                        .submit_job("social_enrich", json!({ "limit": 3 }), opts)
                        .await
                    {
                        ctx.log("debug", &format!("提交表情补标签任务失败：{error}"));
                    }
                }
            }
            return EventResult::default();
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        if !event.self_id.is_empty() && event.user_id == event.self_id && !is_manual_self(&event) {
            return EventResult::default();
        }
        let cfg = OaiCfg::from_value(&ctx.config());
        if !cfg.enabled {
            return EventResult::default();
        }
        // 有了群消息就确保有一条低频扫表情的定时任务（用于补全控制台上传或旧库里的自动标签）。
        if cfg.vision_enabled && !event.channel_id.is_empty() {
            let key = format!("{}:{}:{}", event.platform, event.login_id, event.channel_id);
            let now = chrono::Utc::now().timestamp();
            let due = {
                let mut marks = social_sweep_marks()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if marks.get(&key).is_some_and(|last| now - *last < 600) {
                    false
                } else {
                    marks.insert(key.clone(), now);
                    if marks.len() > 64 {
                        marks.retain(|_, at| now - *at < 3600);
                    }
                    true
                }
            };
            if due {
                let id = format!("oai_social_sweep_{}", reminders::key_hash(&key));
                if let Err(error) = ctx
                    .schedule_set_for(
                        &id,
                        300,
                        &event.channel_id,
                        event.group_id.as_deref(),
                        json!({"kind": "social_sweep"}),
                    )
                    .await
                {
                    ctx.log("debug", &format!("登记表情自动补标签任务失败：{error}"));
                }
            }
        }
        let raw = event.text.trim().to_string();
        if raw.is_empty() {
            return EventResult::default();
        }
        let prefixes = configured_prefixes(ctx);
        if let Some(global) = parser::parse_global_with_prefixes(&raw, &prefixes) {
            match global {
                Global::Help => handle_help(ctx, &event).await,
                Global::List => handle_list(ctx, &event).await,
                Global::ListModels => handle_models(ctx, &event).await,
                Global::ClearAllPublic => {
                    let n = state::with_store(ctx, |s| {
                        let mut n = 0;
                        for a in &mut s.agents {
                            n += a.public_history.len();
                            a.public_history.clear();
                        }
                        n
                    });
                    reply(ctx, &event, &format!("已清空所有公共历史（共 {n} 条）。")).await;
                }
                Global::ClearEverything => {
                    let n = state::with_store(ctx, |s| {
                        let mut n = 0;
                        for a in &mut s.agents {
                            n += a.public_history.len();
                            for h in a.private_histories.values() {
                                n += h.len();
                            }
                            a.public_history.clear();
                            a.private_histories.clear();
                        }
                        n
                    });
                    reply(ctx, &event, &format!("已清空全部历史（共 {n} 条）。")).await;
                }
                Global::AutoFill => {
                    let n = state::with_store(ctx, |s| {
                        let mut n = 0;
                        for a in &mut s.agents {
                            if a.description.trim().is_empty() {
                                let snippet: String =
                                    a.system_prompt.trim().chars().take(20).collect();
                                a.description = if snippet.is_empty() {
                                    "AI 房间".into()
                                } else {
                                    snippet
                                };
                                n += 1;
                            }
                        }
                        n
                    });
                    reply(ctx, &event, &format!("已为 {n} 间房补全描述。")).await;
                }
                Global::Connect {
                    name,
                    base,
                    key,
                    clear,
                    use_spec,
                } => {
                    handle_connect(ctx, &event, name, base, key, clear, use_spec).await;
                }
                Global::Unknown(input) => {
                    let p = command_prefix(ctx);
                    let suspect = input.split_whitespace().any(looks_like_secret);
                    if suspect {
                        let _ = ctx.recall_message(&event.message_id).await;
                    }
                    let masked: Vec<&str> = input
                        .split_whitespace()
                        .map(|t| if looks_like_secret(t) { "***" } else { t })
                        .collect();
                    let shown: String = masked.join(" ").chars().take(60).collect();
                    let mut text = format!(
                        "没看懂 oai 指令「{shown}」。发 {p}oai 看用法，例如 {p}oai deepseek <密钥> 或 {p}oai 用 <供应商/模型>。"
                    );
                    if suspect {
                        text.push_str("\n疑似密钥参数已打码，并尝试撤回原消息。");
                    }
                    reply_text(ctx, &event, &text).await;
                }
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let agents = {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            sorted_agent_names(&state::load(ctx))
        };
        let parser_inputs = parser_candidates(ctx, &raw);
        if let Some((name, desc, model, prompt)) = parser_inputs
            .iter()
            .find_map(|candidate| parser::parse_create(candidate))
        {
            let model = if model.trim().is_empty() || model.trim() == "默认" || model.trim() == "-"
            {
                String::new()
            } else {
                model
            };
            let result = state::with_store(ctx, |s| {
                if s.agents.iter().any(|a| a.name.eq_ignore_ascii_case(&name)) {
                    return format!("❌ 房间 {name} 已存在");
                }
                let mut room = Agent::new(&name, &model, &prompt, &desc);
                room.tools = "off".into();
                s.agents.push(room);
                format!(
                    "已创建房间 {name}（模型：{}）",
                    if model.is_empty() {
                        "跟随默认".into()
                    } else {
                        model
                    }
                )
            });
            reply(ctx, &event, &result).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if let Some(name) = parser_inputs
            .iter()
            .find_map(|candidate| parser::parse_delete(candidate, &agents))
        {
            let result = state::with_store(ctx, |s| {
                s.agents.retain(|a| !a.name.eq_ignore_ascii_case(&name));
                format!("已删除房间 {name}。")
            });
            reply(ctx, &event, &result).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if let Some(cmd) = parser_inputs
            .iter()
            .find_map(|candidate| parser::parse_agent_cmd(candidate, &agents))
        {
            handle_room(ctx, &event, cmd).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let head = parser_inputs
            .iter()
            .filter_map(|candidate| {
                let norm = parser::normalize(candidate.trim());
                let head = norm.trim_start_matches(['!', '/']).trim_start();
                (head.starts_with("##") || head.starts_with("-#"))
                    .then(|| head.to_string())
            })
            .next()
            .unwrap_or_else(|| {
                let norm = parser::normalize(&raw);
                norm.trim_start_matches(['!', '/']).trim_start().to_string()
            });
        let p = command_prefix(ctx);
        if let Some(after) = head.strip_prefix("##") {
            let markdown_heading = after.starts_with(char::is_whitespace);
            if markdown_heading {
                return EventResult::default();
            }
            reply(ctx, &event, &format!("建房格式：##名称 (描述) [模型] [提示词]（房间名 1-7 字，不含空格和符号，括号可省略）；发 {p}oai 看完整帮助。")).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if let Some(name) = head.strip_prefix("-#") {
            let name = name.trim();
            let text = if name.is_empty() {
                format!("删房格式：-#房间名；发 {p}# 查看房间列表。")
            } else {
                format!("没有找到房间「{name}」。发 {p}# 查看已有房间，或 ##{name} (描述) 新建。")
            };
            reply(ctx, &event, &text).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        EventResult::default()
    }

    async fn on_job_finished(&self, ctx: &PluginContext, job: Value) {
        let job_id = job
            .get("id")
            .or_else(|| job.get("job_id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(reaction) = take_working_reaction(ctx, job_id) {
            apply_working_reaction(ctx, &reaction, false).await;
        }
    }

    async fn on_job(
        &self,
        ctx: &PluginContext,
        job: acumen_sdk::JobEnvelope,
    ) -> Result<Value, ProtoError> {
        if job.kind == "chat" {
            let job_id = if job.id.is_empty() {
                job.job_id.clone()
            } else {
                job.id.clone()
            };
            let working = working_reaction_from_payload(&job.payload);
            if let Some(reaction) = working {
                remember_working_reaction(ctx, &job_id, &reaction);
                // 先占住这条消息的操作锁再异步贴表情：模型调用零等待，同时保证随后任何揭表情
                //（任务内清理或宿主终态回调）一定排在贴完之后。
                let guard = reaction_lock(&reaction_key(&reaction)).lock_owned().await;
                let add_ctx = ctx.clone();
                tokio::spawn(async move {
                    let _guard = guard;
                    set_working_reaction(&add_ctx, &reaction, true).await;
                });
            }
            let result = run_chat_job(ctx, &job).await;
            let final_attempt = match &result {
                Ok(_) => true,
                Err(error) => !error.retryable || job.attempts >= job.max_attempts,
            };
            if final_attempt {
                clear_working_reaction(ctx, &job_id).await;
            }
            return result;
        }
        if job.kind == "reminder_task" {
            return run_reminder_task(ctx, &job).await;
        }
        if job.kind == "social_enrich" {
            return crate::social::run_social_enrich_job(ctx, &job).await;
        }
        Err(ProtoError::new(
            "unsupported",
            format!("oai job kind {} not supported", job.kind),
        ))
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "oai_console" {
            return Ok(json!({}));
        }
        let cfg = OaiCfg::from_value(&ctx.config());
        let stored = {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state::load(ctx)
        };
        let default_model = state::effective_default_model(&cfg, &stored);
        let (default_provider, _) = crate::parser::split_provider(&default_model);
        let mut names: std::collections::BTreeMap<String, (bool, bool)> =
            std::collections::BTreeMap::new();
        if !stored.api_base.trim().is_empty()
            || !stored.api_key.trim().is_empty()
            || !stored.models.is_empty()
        {
            names.insert("默认接口".into(), (false, true));
        }
        for name in cfg.providers.keys() {
            if !stored.provider_hidden(name) {
                names
                    .entry(name.to_ascii_lowercase())
                    .or_insert((true, false));
            }
        }
        for name in stored.local_providers.keys() {
            if !stored.provider_hidden(name) {
                let e = names
                    .entry(name.to_ascii_lowercase())
                    .or_insert((false, false));
                e.1 = true;
            }
        }
        let mut listed: Vec<(String, bool, bool)> = names
            .into_iter()
            .map(|(name, (from_cfg, from_local))| (name, from_cfg, from_local))
            .collect();
        listed.sort_by(|a, b| {
            let da = a.0 == "默认接口";
            let db = b.0 == "默认接口";
            db.cmp(&da).then_with(|| a.0.cmp(&b.0))
        });
        let mut providers: Vec<Value> = Vec::new();
        for (name, from_cfg, from_local) in listed {
            if name == "默认接口" {
                let raw = if !stored.models.is_empty() {
                    stored.models.clone()
                } else {
                    stored
                        .provider_models
                        .get("默认接口")
                        .cloned()
                        .unwrap_or_default()
                };
                let models = cfg.model_filter.filter(raw);
                let is_default = default_provider.is_none() && !default_model.trim().is_empty();
                providers.push(json!({
                    "name": name,
                    "source": "默认接口",
                    "source_kind": "default",
                    "api_base": stored.api_base,
                    "key_set": !stored.api_key.trim().is_empty(),
                    "models_count": models.len(),
                    "models_total": models.len(),
                    "models": models.iter().take(60).cloned().collect::<Vec<_>>(),
                    "models_all": models.iter().take(60).cloned().collect::<Vec<_>>(),
                    "is_default": is_default,
                    "used_by": provider_used_by(&cfg, &stored, "默认接口"),
                    "editable": false,
                }));
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let local = stored.local_providers.get(&lower);
            let configured = cfg.providers.get(&lower);
            let (base, key) = stored
                .provider_credentials(&cfg, &lower)
                .unwrap_or_else(|| (String::new(), String::new()));
            let cached = stored.provider_models.get(&lower).cloned();
            let raw_models = local
                .and_then(|l| (!l.models.is_empty()).then(|| l.models.clone()))
                .or(cached)
                .or_else(|| configured.map(|p| p.models.clone()))
                .unwrap_or_default();
            let models = cfg.model_filter.filter(raw_models);
            let (source_kind, source) = match (from_cfg, from_local) {
                (true, true) => ("override", "配置 + 面板"),
                (true, false) => ("config", "配置文件"),
                _ => ("panel", "面板配置"),
            };
            let is_default = default_provider
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&lower));
            providers.push(json!({
                "name": lower,
                "source": source,
                "source_kind": source_kind,
                "api_base": base,
                "key_set": !key.trim().is_empty(),
                "models_count": models.len(),
                "models_total": models.len(),
                "models": models.iter().take(60).cloned().collect::<Vec<_>>(),
                "models_all": models.iter().take(60).cloned().collect::<Vec<_>>(),
                "is_default": is_default,
                "used_by": provider_used_by(&cfg, &stored, &lower),
                "editable": true,
            }));
        }
        let room_list: Vec<Value> = stored
            .agents
            .iter()
            .map(|a| room_summary(a, &default_model))
            .collect();
        let inbox = inbox_files(ctx);
        Ok(json!({
            "providers": providers,
            "default_model": stored.default_model,
            "config_default_model": cfg.agent_default_model,
            "use_model": stored.use_model,
            "effective_default_model": default_model,
            "hidden_providers": stored.hidden_providers.len(),
            "configured": !providers.is_empty(),
            "rooms": stored.agents.len(),
            "room_names": stored.agents.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
            "room_list": room_list,
            "inbox": inbox,
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "oai_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        if let Some(value) = oai_panel_room_action(ctx, action, &params).await? {
            return Ok(value);
        }
        let text = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string()
        };
        if action == "provider_save" {
            let name = normalize_provider_name(&text("name"))
                .map_err(|e| ProtoError::new("bad_request", e))?;
            let original_raw = text("original_name").to_ascii_lowercase();
            let original = if original_raw.is_empty() {
                name.clone()
            } else {
                normalize_provider_name(&original_raw)
                    .map_err(|e| ProtoError::new("bad_request", e))?
            };
            if !state::is_supported_provider(&name) {
                return Err(ProtoError::new(
                    "bad_request",
                    format!(
                        "当前仅支持 DeepSeek（deepseek）与 Qwen（qwen）供应商，不能保存 {name}；其它供应商适配已移除"
                    ),
                ));
            }
            let cfg = OaiCfg::from_value(&ctx.config());
            let stored = {
                let _g = state::store_lock()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                state::load(ctx)
            };
            let renaming = original != name;
            if renaming
                && (stored.local_providers.contains_key(&name)
                    || (cfg.providers.contains_key(&name) && !stored.provider_hidden(&name)))
            {
                return Err(ProtoError::new(
                    "conflict",
                    format!("供应商 {name} 已存在，请换一个标识"),
                ));
            }
            let old_exists = original == name
                || stored.local_providers.contains_key(&original)
                || cfg.providers.contains_key(&original)
                || stored.provider_hidden(&original);
            if renaming && !old_exists {
                return Err(ProtoError::new(
                    "not_found",
                    format!("要重命名的供应商 {original} 不存在"),
                ));
            }
            let existing_key = if stored.provider_hidden(&original) {
                String::new()
            } else {
                stored
                    .provider_credentials(&cfg, &original)
                    .map(|(_, k)| k)
                    .unwrap_or_default()
            };
            let key_input = text("api_key");
            let api_key = if key_input.is_empty() || key_input == "********" {
                existing_key
            } else {
                if key_input.len() > 4096 {
                    return Err(ProtoError::new("bad_request", "密钥过长"));
                }
                key_input
            };
            if api_key.trim().is_empty() {
                return Err(ProtoError::new(
                    "bad_request",
                    "请填写 API 密钥（或先在群里用 oai 指令接入；已保存的密钥留空可保持不变）",
                ));
            }
            let base_input = text("api_base");
            let mut api_base = if base_input.is_empty() {
                stored
                    .provider_credentials(&cfg, &original)
                    .map(|(b, _)| b)
                    .unwrap_or_default()
            } else {
                base_input
            };
            if api_base.trim().is_empty()
                && let Some((official, _)) = state::known_official(&name)
            {
                api_base = official.to_string();
            }
            if api_base.trim().is_empty() {
                return Err(ProtoError::new("bad_request", "请填写接口地址 api_base"));
            }
            if api_base.len() > 512 {
                return Err(ProtoError::new("bad_request", "接口地址过长"));
            }
            let parsed = url::Url::parse(api_base.trim())
                .map_err(|_| ProtoError::new("bad_request", "接口地址不是有效的 URL"))?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(ProtoError::new(
                    "bad_request",
                    "接口地址需以 http:// 或 https:// 开头并包含主机名",
                ));
            }
            let api_base = state::openai_api_base(&api_base);
            let existing_models = if stored.provider_hidden(&original) {
                Vec::new()
            } else {
                stored
                    .local_providers
                    .get(&original)
                    .map(|l| l.models.clone())
                    .filter(|m| !m.is_empty())
                    .or_else(|| stored.provider_models.get(&original).cloned())
                    .or_else(|| cfg.providers.get(&original).map(|p| p.models.clone()))
                    .unwrap_or_default()
            };
            let fetch = params
                .get("fetch")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut fetched: Option<Vec<String>> = None;
            let mut fetch_error = String::new();
            let mut latency_ms = 0u64;
            if fetch {
                let started = std::time::Instant::now();
                match state::list_models_for(ctx, &api_base, &api_key).await {
                    Ok(models) => {
                        latency_ms = started.elapsed().as_millis() as u64;
                        fetched = Some(cfg.model_filter.filter(models));
                    }
                    Err(error) if error.starts_with("密钥无效") => {
                        return Err(ProtoError::new("bad_request", error));
                    }
                    Err(error) => {
                        latency_ms = started.elapsed().as_millis() as u64;
                        fetch_error = error;
                    }
                }
            }
            let models_param = normalize_models_param(&params, "models");
            let has_models_param = models_param.is_some();
            let models = models_param
                .or_else(|| fetched.clone())
                .unwrap_or(existing_models);
            let key_set = !api_key.trim().is_empty();
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut latest = state::load(ctx);
            if renaming {
                latest.local_providers.remove(&original);
                if cfg.providers.contains_key(&original)
                    && !latest
                        .hidden_providers
                        .iter()
                        .any(|n| n.eq_ignore_ascii_case(&original))
                {
                    latest.hidden_providers.push(original.clone());
                }
                let old_prefix = format!("{original}/");
                if let Some(rest) = latest.use_model.strip_prefix(&old_prefix) {
                    latest.use_model = format!("{name}/{rest}");
                }
                for room in &mut latest.agents {
                    if let Some(rest) = room.model.strip_prefix(&old_prefix) {
                        room.model = format!("{name}/{rest}");
                    }
                }
            }
            latest.local_providers.insert(
                name.clone(),
                state::LocalProvider {
                    api_base: api_base.clone(),
                    api_key,
                    models: models.clone(),
                },
            );
            latest
                .hidden_providers
                .retain(|n| !n.eq_ignore_ascii_case(&name));
            if has_models_param || fetched.is_some() || !models.is_empty() {
                latest.provider_models.insert(name.clone(), models.clone());
            } else {
                latest.provider_models.remove(&name);
            }
            state::save(ctx, &latest).map_err(|e| ProtoError::new("io", e))?;
            ctx.log(
                "info",
                &format!(
                    "oai panel provider_save name={name} renamed={renaming} models={} fetch={}",
                    models.len(),
                    fetch
                ),
            );
            let filtered = cfg.model_filter.filter(models);
            return Ok(json!({
                "ok": true,
                "name": name,
                "renamed_from": if renaming { json!(original) } else { Value::Null },
                "api_base": api_base,
                "key_set": key_set,
                "models": filtered.iter().take(80).cloned().collect::<Vec<_>>(),
                "models_count": filtered.len(),
                "fetch_attempted": fetch,
                "fetch_ok": fetch_error.is_empty() && (fetched.is_some() || !fetch),
                "fetch_error": fetch_error,
                "latency_ms": latency_ms,
            }));
        }
        if action == "provider_delete" {
            let raw = text("name");
            let force = params
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cfg = OaiCfg::from_value(&ctx.config());
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut latest = state::load(ctx);
            if raw == "默认接口" || raw.eq_ignore_ascii_case("default") {
                latest.api_base.clear();
                latest.api_key.clear();
                latest.models.clear();
                latest.provider_models.remove("默认接口");
                state::save(ctx, &latest).map_err(|e| ProtoError::new("io", e))?;
                ctx.log("info", "oai panel provider_delete name=默认接口");
                return Ok(json!({
                    "ok": true, "deleted": "默认接口", "hidden": false,
                    "cleared_default": false, "cleared_rooms": [],
                }));
            }
            let name =
                normalize_provider_name(&raw).map_err(|e| ProtoError::new("bad_request", e))?;
            let has_local = latest.local_providers.contains_key(&name);
            let has_cfg = cfg.providers.contains_key(&name);
            let was_hidden = latest.provider_hidden(&name);
            if !has_local && !(has_cfg && !was_hidden) && !(was_hidden && has_local) {
                return Err(ProtoError::new(
                    "not_found",
                    format!("供应商 {name} 不存在"),
                ));
            }
            let used_by = provider_used_by(&cfg, &latest, &name);
            if !used_by.is_empty() && !force {
                return Err(ProtoError::new(
                    "conflict",
                    format!(
                        "供应商 {name} 仍在使用：{}；确认后请带 force 强制移除",
                        used_by.join("、")
                    ),
                ));
            }
            latest.local_providers.remove(&name);
            latest.provider_models.remove(&name);
            if has_cfg {
                if !latest
                    .hidden_providers
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&name))
                {
                    latest.hidden_providers.push(name.clone());
                }
            } else {
                latest
                    .hidden_providers
                    .retain(|n| !n.eq_ignore_ascii_case(&name));
            }
            let (def_provider, _) =
                crate::parser::split_provider(&state::effective_default_model(&cfg, &latest));
            let mut cleared_default = false;
            if def_provider
                .as_deref()
                .is_some_and(|p| p.eq_ignore_ascii_case(&name))
            {
                latest.use_model.clear();
                cleared_default = true;
            }
            let prefix = format!("{name}/");
            let mut cleared_rooms: Vec<String> = Vec::new();
            for room in &mut latest.agents {
                if room.model.to_ascii_lowercase().starts_with(&prefix) {
                    room.model.clear();
                    cleared_rooms.push(room.name.clone());
                }
            }
            state::save(ctx, &latest).map_err(|e| ProtoError::new("io", e))?;
            ctx.log(
                "info",
                &format!(
                    "oai panel provider_delete name={name} force={force} hidden={has_cfg} cleared_default={cleared_default}"
                ),
            );
            return Ok(json!({
                "ok": true,
                "deleted": name,
                "hidden": has_cfg,
                "cleared_default": cleared_default,
                "cleared_rooms": cleared_rooms,
            }));
        }
        if action == "set_default_model" {
            let model = text("model");
            if model.chars().count() > 120 || model.chars().any(|c| c.is_control()) {
                return Err(ProtoError::new("bad_request", "模型名不合法或过长"));
            }
            let cfg = OaiCfg::from_value(&ctx.config());
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut latest = state::load(ctx);
            latest.use_model = model.clone();
            state::save(ctx, &latest).map_err(|e| ProtoError::new("io", e))?;
            let effective = state::effective_default_model(&cfg, &latest);
            ctx.log(
                "info",
                &format!(
                    "oai panel set_default_model model={}",
                    if model.is_empty() { "(reset)" } else { &model }
                ),
            );
            return Ok(json!({
                "ok": true,
                "use_model": latest.use_model,
                "effective_default_model": effective,
                "config_default_model": cfg.agent_default_model,
            }));
        }
        if action != "refresh_models" && action != "ping" {
            return Err(ProtoError::new(
                "unknown_action",
                format!("unknown action {action}"),
            ));
        }
        let only = text("name");
        let cfg = OaiCfg::from_value(&ctx.config());
        let stored = {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state::load(ctx)
        };
        let mut targets: std::collections::BTreeMap<String, (String, String)> =
            std::collections::BTreeMap::new();
        if !stored.api_base.trim().is_empty() && !stored.api_key.trim().is_empty() {
            targets.insert(
                "默认接口".into(),
                (stored.api_base.clone(), stored.api_key.clone()),
            );
        }
        let mut provider_names: Vec<String> = cfg
            .providers
            .keys()
            .filter(|n| !stored.provider_hidden(n))
            .cloned()
            .collect();
        for name in stored.local_providers.keys() {
            if !stored.provider_hidden(name) && !provider_names.contains(name) {
                provider_names.push(name.clone());
            }
        }
        provider_names.sort();
        for name in provider_names {
            if let Some((base, key)) = stored.provider_credentials(&cfg, &name)
                && !base.trim().is_empty()
                && !key.trim().is_empty()
            {
                targets.insert(name.to_ascii_lowercase(), (base, key));
            }
        }
        let selected: Vec<(String, String, String)> = targets
            .into_iter()
            .filter(|(name, _)| only.is_empty() || name.eq_ignore_ascii_case(&only))
            .map(|(name, (base, key))| (name, base, key))
            .collect();
        if selected.is_empty() {
            return Ok(
                json!({"ok": false, "action": action, "error": if only.is_empty() { "尚未配置任何模型接口".to_string() } else { format!("未找到供应商 {only} 或缺少地址/密钥") }, "providers": []}),
            );
        }
        let mut results: Vec<Value> = Vec::new();
        let mut fetched: Vec<(String, Vec<String>)> = Vec::new();
        let mut all_ok = true;
        for (name, base, key) in selected {
            let started = std::time::Instant::now();
            match state::list_models_for(ctx, &base, &key).await {
                Ok(models) => {
                    let models = if action == "refresh_models" {
                        cfg.model_filter.filter(models)
                    } else {
                        models
                    };
                    let latency = started.elapsed().as_millis() as u64;
                    results.push(json!({
                        "name": name, "ok": true, "latency_ms": latency, "count": models.len(),
                        "models": models.iter().take(80).cloned().collect::<Vec<_>>(),
                        "preview": if models.is_empty() { "（无模型）".to_string() } else { models.iter().take(12).cloned().collect::<Vec<_>>().join("、") },
                    }));
                    fetched.push((name, models));
                }
                Err(error) => {
                    all_ok = false;
                    results.push(json!({"name": name, "ok": false, "latency_ms": started.elapsed().as_millis() as u64, "error": error}));
                }
            }
        }
        if action == "refresh_models" && !fetched.is_empty() {
            let _g = state::store_lock()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let mut latest = state::load(ctx);
            for (name, models) in fetched {
                if name == "默认接口" {
                    latest.models = models;
                } else {
                    latest.provider_models.insert(name.clone(), models.clone());
                    if let Some(local) = latest.local_providers.get_mut(&name) {
                        local.models = models;
                    }
                }
            }
            let _ = state::save(ctx, &latest);
        }
        if action == "refresh_models" || action == "ping" {
            ctx.log(
                "info",
                &format!(
                    "oai panel {action} checked {} provider(s), ok={all_ok}",
                    results.len()
                ),
            );
        }
        Ok(
            json!({"ok": all_ok, "action": action, "checked_at": chrono::Utc::now().timestamp(), "providers": results}),
        )
    }

    async fn on_service(
        &self,
        ctx: &PluginContext,
        service: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if service != "oai" {
            return Err(ProtoError::new(
                "unsupported",
                format!("service {service} not supported"),
            ));
        }
        match method {
            "complete" => state::complete(ctx, params)
                .await
                .map_err(|e| ProtoError::new("llm_failed", e)),
            "social_avatar" => {
                crate::social::service_avatar(ctx, &OaiCfg::from_value(&ctx.config()), params).await
            }
            "social_vision" => {
                crate::social::service_vision(ctx, &OaiCfg::from_value(&ctx.config()), params).await
            }
            "status" => {
                let cfg = OaiCfg::from_value(&ctx.config());
                let stored = {
                    let _g = state::store_lock()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    state::load(ctx)
                };
                Ok(json!({
                    "default_model": state::effective_default_model(&cfg, &stored),
                    "rooms": stored.agents.len(),
                    "providers": cfg.providers.keys().cloned().collect::<Vec<_>>(),
                    "configured": !stored.api_base.trim().is_empty() || !stored.local_providers.is_empty() || !cfg.providers.is_empty(),
                }))
            }
            "agent_tools" => {
                let profile = params
                    .get("profile")
                    .and_then(Value::as_str)
                    .unwrap_or("full");
                let tools = if profile == "ambient" || profile == "safe" {
                    let mut defs = agent::definitions_for_profile(profile);
                    if profile.eq_ignore_ascii_case("ambient")
                        && params
                            .get("image_generation_enabled")
                            .and_then(Value::as_bool)
                            != Some(true)
                    {
                        defs.retain(|tool| {
                            tool.pointer("/function/name").and_then(Value::as_str)
                                != Some("image_generate")
                        });
                    }
                    defs
                } else {
                    let cfg = OaiCfg::from_value(&ctx.config());
                    let mut defs = agent::definitions();
                    if let Some(arr) = local::definitions(cfg.host_shell_enabled).as_array() {
                        defs.extend(arr.iter().cloned());
                    }
                    if ctx.has_permission("network")
                        && search::SearchConfig::from_oai_config(&ctx.config()).enabled
                        && let Some(arr) = search::tool_definitions().as_array()
                    {
                        defs.extend(arr.iter().cloned());
                    }
                    defs.extend(harness::cli_definitions(ctx));
                    defs
                };
                Ok(json!({"tools": tools, "profile": profile}))
            }
            "agent_steer" => {
                let id = params
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let text = params.get("text").and_then(Value::as_str).unwrap_or("");
                if id.trim().is_empty() || text.trim().is_empty() {
                    return Err(ProtoError::new(
                        "invalid_params",
                        "session_id 和 text 不能为空",
                    ));
                }
                transcript::write_steering(ctx, id, text)
                    .map_err(|e| ProtoError::new("write_failed", e))?;
                Ok(json!({"ok": true, "session_id": id}))
            }
            "agent_transcript" => {
                let id = params
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if id.trim().is_empty() {
                    return Err(ProtoError::new("invalid_params", "session_id 不能为空"));
                }
                Ok(json!({"session_id": id, "messages": transcript::messages(ctx, id)}))
            }
            "agent_branch" => {
                let from = params
                    .get("from_session_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let to = params
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if from.trim().is_empty() || to.trim().is_empty() {
                    return Err(ProtoError::new(
                        "invalid_params",
                        "from_session_id 和 session_id 不能为空",
                    ));
                }
                let count = transcript::branch(ctx, from, to);
                Ok(
                    json!({"ok": true, "from_session_id": from, "session_id": to, "messages": count}),
                )
            }
            "agent_run" => agent::run_service(ctx, &params)
                .await
                .map_err(|e| ProtoError::new("agent_failed", e)),
            "agent_tool" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let allowed = [
                    "satori_context",
                    "satori_read",
                    "satori_history",
                    "history_search",
                    "satori_group",
                    "satori_api",
                    "satori_action",
                    "satori_memo",
                    "view_image",
                    "acumen_command",
                ];
                if !allowed.contains(&name) {
                    return Err(ProtoError::new(
                        "permission_denied",
                        format!("ambient 不能使用工具 {name}"),
                    ));
                }
                let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
                let cfg = OaiCfg::from_value(&ctx.config());
                let synthetic = acumen_sdk::JobEnvelope {
                    id: "ambient-tool".into(),
                    job_id: "ambient-tool".into(),
                    feature: "oai".into(),
                    kind: "ambient_tool".into(),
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
                    payload: json!({"model": params.get("model").and_then(Value::as_str).unwrap_or(""), "name": params.get("user_name").and_then(Value::as_str).unwrap_or(""), "agent": "ambient", "owner": false}),
                    ..Default::default()
                };
                let mut st = agent::ToolState {
                    restricted_scope: true,
                    ..Default::default()
                };
                match agent::execute(ctx, &cfg, &synthetic, name, &args, &mut st).await {
                    Ok(result) => {
                        Ok(json!({"ok": true, "result": result, "images": st.pending_images}))
                    }
                    Err(error) => Ok(json!({"ok": false, "error": error})),
                }
            }
            other => Err(ProtoError::new(
                "unsupported",
                format!("oai.{other} not supported"),
            )),
        }
    }
}

fn main() {
    acumen_sdk::run(Oai);
}

#[cfg(test)]
mod working_reaction_tests {
    use super::*;

    fn event(platform: &str, group: Option<&str>, manual_self: bool) -> EventEnvelope {
        EventEnvelope {
            platform: platform.into(),
            channel_id: group.unwrap_or("private:u2").into(),
            group_id: group.map(str::to_string),
            message_id: "m1".into(),
            user_id: "u1".into(),
            manual_self,
            ..Default::default()
        }
    }

    #[test]
    fn reactable_only_for_qq_group_non_manual_messages() {
        assert!(reactable(&event("red", Some("100"), false)));
        assert!(reactable(&event("qq", Some("100"), false)));
        assert!(!reactable(&event("red", Some("100"), true)));
        assert!(!reactable(&event("red", None, false)));
        assert!(!reactable(&event("wechat", Some("100"), false)));
        let mut blank = event("red", Some("100"), false);
        blank.message_id.clear();
        assert!(!reactable(&blank));
    }

    #[test]
    fn payload_round_trip_preserves_reaction() {
        let payload = json!({
            "working_reaction": {"channel_id": "100", "message_id": "m9", "emoji_id": "124"}
        });
        let parsed = working_reaction_from_payload(&payload).expect("reaction");
        assert_eq!(parsed.channel_id, "100");
        assert_eq!(parsed.message_id, "m9");
        assert_eq!(parsed.emoji_id, "124");
        assert!(working_reaction_from_payload(&json!({"working_reaction": null})).is_none());
        assert!(working_reaction_from_payload(&json!({})).is_none());
    }

    #[test]
    fn room_job_key_is_scoped_to_conversation() {
        let mut a = event("red", Some("g1"), false);
        a.login_id = "red:1".into();
        let mut b = event("red", Some("g2"), false);
        b.login_id = "red:1".into();
        let mut c = event("red", Some("g1"), false);
        c.login_id = "red:2".into();
        let k = |e: &EventEnvelope| room_job_key("nnn", false, "u1", e);
        assert_eq!(k(&a), room_job_key("NNN", false, "u1", &a));
        assert_ne!(k(&a), k(&b));
        assert_ne!(k(&a), k(&c));
        assert_ne!(
            room_job_key("nnn", true, "u1", &a),
            room_job_key("nnn", false, "u1", &a)
        );
    }

    #[test]
    fn reaction_key_and_lock_are_stable_per_message() {
        let a = WorkingReaction {
            channel_id: "100".into(),
            message_id: "m1".into(),
            emoji_id: "124".into(),
            at: 0,
        };
        let b = WorkingReaction {
            channel_id: "100".into(),
            message_id: "m2".into(),
            emoji_id: "124".into(),
            at: 0,
        };
        assert_eq!(reaction_key(&a), reaction_key(&a.clone()));
        assert_ne!(reaction_key(&a), reaction_key(&b));
        let l1 = reaction_lock(&reaction_key(&a));
        let l2 = reaction_lock(&reaction_key(&a));
        assert!(std::sync::Arc::ptr_eq(&l1, &l2));
    }
}
