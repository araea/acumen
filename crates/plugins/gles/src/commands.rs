//! 指令处理：排序统计 / 排序状态 / 排序绑定 / 排序打印（在后台任务里执行，可重试与幂等）。
use crate::config::{Config, Subscription};
use crate::paper::*;
use crate::state::*;
use crate::util::*;
use crate::wechat::{Route, Sent};
use acumen_proto::ProtoError;
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::time::Duration;

fn session_target(payload: &Value) -> String {
    if let Some(group) = payload
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return group.to_string();
    }
    if let Some(channel) = payload
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return channel.to_string();
    }
    payload
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn reply_target(payload: &Value) -> String {
    if let Some(group) = payload
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return format!("group:{group}");
    }
    if let Some(channel) = payload
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return channel.to_string();
    }
    if let Some(user) = payload
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return format!("user:{user}");
    }
    String::new()
}

fn cmd_seed(payload: &Value) -> String {
    payload
        .get("message_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            payload
                .get("event_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}", now_ms()))
}

async fn reply_text(ctx: &PluginContext, payload: &Value, text: &str, op_id: &str) {
    match Route::resolve(ctx, &reply_target(payload)).await {
        Ok(sender) => match sender.send_text_pages_separate(text, op_id).await {
            Sent::Accepted => {}
            Sent::Uncertain => eprintln!("[gles] warn: 指令回复回执不明确"),
            Sent::Retry => eprintln!("[gles] warn: 指令回复未被接受"),
        },
        Err(error) => eprintln!("[gles] warn: 指令回复失败：{error}"),
    }
}

fn route_for_session(cfg: &Config, payload: &Value) -> Subscription {
    let session = session_target(payload);
    let session_peer = session
        .strip_prefix("private:")
        .or_else(|| session.strip_prefix("user:"))
        .unwrap_or(&session);
    let platform = cfg.platform_hint();
    cfg.routes()
        .into_iter()
        .find(|route| {
            let parsed = acumen_sdk::Target::parse(route.target.trim(), "", "group");
            match parsed {
                Ok(parsed) => parsed.channel_id == session_peer || route.target == session,
                Err(_) => route.target == session,
            }
        })
        .or_else(|| {
            // 未匹配配置时使用事件/任务携带的显式类型与平台，不按 ID 形状猜群聊/私聊。
            let is_group = payload
                .get("group_id")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
                || session.starts_with("group:");
            let peer = payload
                .get("group_id")
                .or_else(|| payload.get("user_id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(session_peer);
            let target = match platform {
                Some(platform) if !peer.is_empty() => {
                    let kind = if is_group { "group" } else { "private" };
                    format!("{platform}:{kind}:{peer}")
                }
                _ => session.clone(),
            };
            Some(Subscription {
                target,
                ..Default::default()
            })
        })
        .unwrap_or_else(|| Subscription::default())
}

pub async fn run_command_job(ctx: &PluginContext, payload: &Value) -> Result<Value, ProtoError> {
    let cfg = Config::from_value(&ctx.config());
    let name = payload.get("name").and_then(Value::as_str).unwrap_or("");
    let args = payload
        .get("args")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let seed = cmd_seed(payload);
    let op_base = format!("gles:cmd:{}", md5_hex(seed.as_bytes()));
    if let Err(error) = crate::state::ensure_state(&ctx.data_dir(), &cfg, &cfg.all_routes()).await {
        eprintln!("[gles] warn: 指令执行前状态初始化失败：{error}");
    }
    let route = route_for_session(&cfg, payload);
    let result = match name {
        "排序绑定" | "排序认领" => run_bind(ctx, payload, args).await,
        "排序统计" | "排序汇总" => {
            run_summary(ctx, &cfg, &route, payload, args, &op_base).await
        }
        "排序状态" | "排序自检" => run_status(ctx, &cfg, payload, &op_base).await,
        "排序打印" | "排序合并" | "排序打包" => {
            run_print(ctx, &cfg, &route, payload, args, &op_base).await
        }
        _ => return Ok(json!({"ok": true, "ignored": true})),
    };
    match result {
        Ok(value) => Ok(value),
        Err(error) => {
            eprintln!("[gles] warn: {error}");
            Ok(json!({"ok": false, "error": error}))
        }
    }
}

async fn run_bind(ctx: &PluginContext, payload: &Value, args: &str) -> Result<Value, String> {
    let code = args.trim();
    let text = if code.is_empty() {
        let prefix = ctx
            .instance_info()
            .get("prefixes")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .unwrap_or("!");
        format!(
            "用法：先在本机控制台「推给谁 · 找接收人 · 微信认领」生成一枚六位码，\n再在要推送的群里发：{prefix}排序绑定 ABC123"
        )
    } else {
        let target = session_target(payload);
        let who = payload
            .get("actor")
            .and_then(|a| a.get("user_id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        match crate::directory::redeem(ctx, code, &target, "", who).await {
            Ok(claim) => crate::directory::claim_text(&claim),
            Err(error) => error,
        }
    };
    let op_id = format!("gles:cmd:{}:bind", md5_hex(cmd_seed(payload).as_bytes()));
    reply_text(ctx, payload, &text, &op_id).await;
    Ok(json!({"ok": true, "command": "bind"}))
}

async fn run_summary(
    ctx: &PluginContext,
    cfg: &Config,
    route: &Subscription,
    payload: &Value,
    args: &str,
    op_base: &str,
) -> Result<Value, String> {
    let mut view = "本班";
    let mut as_text = false;
    let mut unknown = false;
    for token in args.split_whitespace() {
        match token {
            "本班" | "白班" | "夜班" | "周期" | "上周期" => view = token,
            "全文" | "文字" | "text" => as_text = true,
            _ => unknown = true,
        }
    }
    if unknown {
        let mut tip = "用法：排序统计 [本班 / 白班 / 夜班 / 周期 / 上周期] [全文]".to_string();
        if !route.summary_scope().is_empty() {
            tip.push_str(&format!("\n本会话筛选：{}", route.summary_scope()));
        }
        reply_text(ctx, payload, &tip, &format!("{op_base}:usage")).await;
        return Ok(json!({"ok": true, "command": "summary", "usage": true}));
    }
    let mut params: Vec<(&str, String)> = vec![("view", view.to_string())];
    params.extend(route.summary_query());
    let summary: crate::site::Summary = match crate::site::read(ctx, cfg, "api/summary", &params)
        .await
    {
        Ok(summary) => summary,
        Err(error) => {
            let text = format!(
                "排序站点暂不可用（{error}）。请核对站点地址、只读令牌与采集状态；发「排序状态」可看站点自检。"
            );
            reply_text(ctx, payload, &text, &format!("{op_base}:err")).await;
            return Ok(json!({"ok": false, "command": "summary", "error": error.to_string()}));
        }
    };
    if !as_text
        && cfg.summary_image
        && let Some(card_data) = summary.card.as_ref()
    {
        let page = crate::card::html(card_data, crate::card::resolve_theme(&cfg.summary_theme));
        match tokio::time::timeout(
            Duration::from_secs(20),
            crate::card::capture(ctx, &page, cfg.summary_scale),
        )
        .await
        {
            Ok(Ok(image)) => {
                let suffix = if route.summary_scope().is_empty() {
                    String::new()
                } else {
                    format!("-{}", route.summary_scope().replace([' ', '·'], "-"))
                };
                let name = format!(
                    "排序统计-{}-{}{suffix}.jpg",
                    if card_data.date.is_empty() {
                        "今日"
                    } else {
                        &card_data.date
                    },
                    if card_data.label.is_empty() {
                        view
                    } else {
                        &card_data.label
                    }
                );
                match Route::resolve(ctx, &reply_target(payload)).await {
                    Ok(sender) => match sender
                        .send_image(&image, &name, &format!("{op_base}:img"))
                        .await
                    {
                        Sent::Accepted | Sent::Uncertain => {
                            return Ok(json!({"ok": true, "command": "summary", "image": true}));
                        }
                        Sent::Retry => eprintln!("[gles] warn: 排序统计卡片未被接受，改发文字"),
                    },
                    Err(error) => {
                        eprintln!("[gles] warn: 排序统计卡片发不出去（{error}），改发文字")
                    }
                }
            }
            Ok(Err(error)) => eprintln!("[gles] warn: 排序统计出图失败，改发文字：{error}"),
            Err(_) => eprintln!("[gles] warn: 排序统计出图超时，改发文字"),
        }
    }
    let text = if summary.text.trim().is_empty() {
        "排序统计这次没有返回内容。发「排序状态」看采集与入口是否正常。".to_string()
    } else {
        summary.text
    };
    reply_text(ctx, payload, &text, &format!("{op_base}:txt")).await;
    Ok(json!({"ok": true, "command": "summary"}))
}

async fn run_status(
    ctx: &PluginContext,
    cfg: &Config,
    payload: &Value,
    op_base: &str,
) -> Result<Value, String> {
    let text = match crate::site::read::<crate::site::Status>(ctx, cfg, "api/status", &[]).await {
        Ok(status) => crate::status::status_text(&status),
        Err(error) => format!("排序站点状态读取失败（{error}）。请核对站点地址与只读令牌。"),
    };
    reply_text(ctx, payload, &text, &format!("{op_base}:status")).await;
    Ok(json!({"ok": true, "command": "status"}))
}

// ==================== 排序打印 ====================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrintScope {
    Unprinted,
    New,
    All,
    Printed,
    Last,
    Status,
}

impl PrintScope {
    fn label(self) -> &'static str {
        match self {
            Self::Unprinted => "未打印",
            Self::New => "新单",
            Self::All => "全部",
            Self::Printed => "补打",
            Self::Last => "上次",
            Self::Status => "状态",
        }
    }

    fn mode(self) -> SelectMode {
        match self {
            Self::Unprinted | Self::Last | Self::Status => SelectMode::Unprinted,
            Self::New => SelectMode::Unpacked,
            Self::All => SelectMode::All,
            Self::Printed => SelectMode::Printed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PrintQuery {
    scope: PrintScope,
    kind: Option<&'static str>,
}

#[derive(Debug, PartialEq, Eq)]
enum PrintArg {
    Query(PrintQuery),
    Help,
    Error(String),
}

fn parse_print_arg(arg: &str) -> PrintArg {
    let mut scope: Option<PrintScope> = None;
    let mut kind: Option<&'static str> = None;
    let mut unknown: Vec<String> = Vec::new();
    for raw in arg.split_whitespace() {
        let token = raw.trim_matches(|ch| matches!(ch, ',' | '，' | '。' | ';' | '；'));
        if token.is_empty() {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        let next_scope = match lower.as_str() {
            "未打印" | "待打印" | "未打" | "unprinted" | "pending" => {
                Some(PrintScope::Unprinted)
            }
            "新" | "新单" | "未打包" | "未合并" | "增量" | "new" | "unpacked" => {
                Some(PrintScope::New)
            }
            "全部" | "所有" | "含已打印" | "包括已打印" | "all" => {
                Some(PrintScope::All)
            }
            "补打" | "重打" | "已打印" | "已打" | "printed" | "reprint" => {
                Some(PrintScope::Printed)
            }
            "上次" | "上一包" | "最近" | "最近一包" | "last" => Some(PrintScope::Last),
            "状态" | "概览" | "概况" | "清单" | "status" | "list" => {
                Some(PrintScope::Status)
            }
            _ => None,
        };
        if let Some(next) = next_scope {
            if let Some(prev) = scope
                && prev != next
            {
                return PrintArg::Error(format!(
                    "范围「{}」和「{}」只能选一个。",
                    prev.label(),
                    next.label()
                ));
            }
            scope = Some(next);
            continue;
        }
        if matches!(lower.as_str(), "帮助" | "用法" | "help" | "?") {
            return PrintArg::Help;
        }
        let next_kind = match lower.as_str() {
            "排序" | "排序单" | "板" | "board" | "boards" => Some("board"),
            "配送" | "配送单" | "发货" | "delivery" | "deliveries" => Some("delivery"),
            _ => None,
        };
        if let Some(next) = next_kind {
            if let Some(prev) = kind
                && prev != next
            {
                return PrintArg::Error("类型只能选「排序单」或「配送单」其中一种。".into());
            }
            kind = Some(next);
            continue;
        }
        unknown.push(token.to_string());
    }
    if !unknown.is_empty() {
        return PrintArg::Error(format!("不认识「{}」。", unknown.join("、")));
    }
    let scope = scope.unwrap_or(PrintScope::New);
    if kind.is_some() && matches!(scope, PrintScope::Last | PrintScope::Status) {
        return PrintArg::Error(format!("「{}」不需要再指定类型。", scope.label()));
    }
    PrintArg::Query(PrintQuery { scope, kind })
}

fn print_help_text(prefix: &str, route: &Subscription) -> String {
    let mut text = format!(
        "用法：{prefix}排序打印 [范围] [类型]\n\
范围：\n\
  新      尚未合入过打印包的待出库单（默认；自动打印包也只合这一范围）\n\
  未打印  待出库里 App 还没确认打印的（含已合包待补，不含已打印）\n\
  全部    所有待出库单，含已打印\n\
  补打    已打印但还没出库的单，用于丢单重打\n\
  上次    重发最近一份打印包，不重新合并\n\
  状态    只看待出库分布，不出包\n\
类型：排序单 / 配送单（可省略，默认全部）\n\
例子：{prefix}排序打印 未打印 排序单 · {prefix}排序打印 全部 · {prefix}排序打印 上次"
    );
    if !route.summary_scope().is_empty() {
        text.push_str(&format!("\n本会话筛选：{}", route.summary_scope()));
    }
    text
}

async fn print_status_text(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
    t: i64,
) -> Result<String, String> {
    let states = plan_pending_states(ctx, c, route, false, t)
        .await
        .map_err(|e| e.to_string())?;
    let boards = states
        .iter()
        .filter(|state| !is_delivery_item(&state.item))
        .count();
    let deliveries = states.len().saturating_sub(boards);
    let unprinted = states.iter().filter(|state| !state.printed).count();
    let fresh = states
        .iter()
        .filter(|state| !state.printed && !state.packed)
        .count();
    let printed = states.iter().filter(|state| state.printed).count();
    let packed_unprinted = unprinted.saturating_sub(fresh);
    let preferred = peek(&route.key(), |s| s.pending_pack.name.clone())
        .await
        .unwrap_or_default();
    let latest = crate::pack::latest_pack_for_route(route, &preferred).await;
    let mut lines = vec![
        format!(
            "待出库 {} 份：排序单 {} · 配送单 {}",
            states.len(),
            boards,
            deliveries
        ),
        format!(
            "未打印 {}（未合包 {} · 已合包 {}）· 已打印待出库 {}",
            unprinted, fresh, packed_unprinted, printed
        ),
    ];
    match latest {
        Some((name, pack)) => {
            let size = tokio::fs::metadata(pack_dir().join(&name))
                .await
                .map(|meta| meta.len() / 1024)
                .unwrap_or(0);
            lines.push(format!(
                "最近打印包：{name}（{} 份 · {} 页 · {} KB）",
                pack.items.len(),
                pack.pages,
                size
            ));
        }
        None => lines.push("最近打印包：还没有".into()),
    }
    if !route.summary_scope().is_empty() {
        lines.push(format!("本会话筛选：{}", route.summary_scope()));
    }
    lines.push("范围：新（默认）· 未打印 · 全部 · 补打 · 上次 · 状态；可加 排序单 / 配送单".into());
    Ok(lines.join("\n"))
}

fn empty_scope_text(
    scope: PrintScope,
    kind: Option<&'static str>,
    packed_unprinted: usize,
    printed: usize,
) -> String {
    let what = match kind {
        Some("board") => "排序单",
        Some("delivery") => "配送单",
        _ => "纸单",
    };
    match scope {
        PrintScope::Unprinted => format!(
            "当前没有待出库且未打印的{what}。可发「排序打印 状态」看分布；已打印的可发「排序打印 全部」。"
        ),
        PrintScope::New if packed_unprinted > 0 => format!(
            "当前没有尚未合包的待出库{what}；另有 {packed_unprinted} 份待出库且未打印的{what}已在之前的打印包里。\n可发「排序打印 未打印」重新合并，或「排序打印 上次」重发最近一包。"
        ),
        PrintScope::New if printed > 0 => format!(
            "当前没有尚未合包的待出库{what}；{printed} 份待出库{what}已打印。\n要补打可发「排序打印 补打」或「排序打印 全部」。"
        ),
        PrintScope::New => {
            format!("没有尚未合入打印包的待出库{what}。已有打印包可用「排序打印 上次」重发。")
        }
        PrintScope::All => format!("当前没有待出库{what}。"),
        PrintScope::Printed => format!("当前没有「已打印但还没出库」的待出库{what}。"),
        PrintScope::Last | PrintScope::Status => "当前没有可用的打印包。".into(),
    }
}

fn pack_command_text(pack: &crate::pack::BuiltPack, copies: u32, scope_label: &str) -> String {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for item in &pack.items {
        let label = if item.part.trim().is_empty() {
            item.kind.as_str()
        } else {
            item.part.as_str()
        };
        *counts.entry(label).or_default() += 1;
    }
    let parts = counts
        .iter()
        .map(|(part, count)| format!("{part} {count} 份"))
        .collect::<Vec<_>>()
        .join("、");
    format!(
        "已按「{scope_label}」合并 {} 份待出库纸单（{} 页 · {} · {} KB）。\n包含：{}\n已发到本会话，点开只按一次「开始打印」。",
        pack.items.len(),
        pack.pages,
        copies_text(copies, pack.single_page_two, pack.auto_two, &pack.items),
        pack.size / 1024,
        parts
    )
}

async fn run_print(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
    payload: &Value,
    arg: &str,
    op_base: &str,
) -> Result<Value, String> {
    let prefix = ctx
        .instance_info()
        .get("prefixes")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .unwrap_or("!");
    let query = match parse_print_arg(arg) {
        PrintArg::Query(query) => query,
        PrintArg::Help => {
            reply_text(
                ctx,
                payload,
                &print_help_text(prefix, route),
                &format!("{op_base}:help"),
            )
            .await;
            return Ok(json!({"ok": true, "command": "print", "help": true}));
        }
        PrintArg::Error(message) => {
            let text = format!("{message}\n\n{}", print_help_text(prefix, route));
            reply_text(ctx, payload, &text, &format!("{op_base}:bad")).await;
            return Ok(json!({"ok": true, "command": "print", "error": message}));
        }
    };
    let t = now();
    let key = route.key();
    let sender = match Route::resolve(ctx, &reply_target(payload)).await {
        Ok(sender) => sender,
        Err(error) => {
            eprintln!("[gles] warn: 微信发送器未就绪：{error}");
            return Ok(json!({"ok": false, "error": error}));
        }
    };
    if query.scope == PrintScope::Status {
        match print_status_text(ctx, c, route, t).await {
            Ok(text) => reply_text(ctx, payload, &text, &format!("{op_base}:status")).await,
            Err(error) => {
                let text = format!(
                    "待出库清单读取失败（{error}）。请核对站点地址、只读令牌与采集状态；发「排序状态」可看自检。"
                );
                reply_text(ctx, payload, &text, &format!("{op_base}:status")).await;
            }
        }
        return Ok(json!({"ok": true, "command": "print", "scope": "status"}));
    }
    if query.scope == PrintScope::Last {
        let preferred = peek(&key, |s| s.pending_pack.name.clone())
            .await
            .unwrap_or_default();
        let Some((name, pack)) = crate::pack::latest_pack_for_route(route, &preferred).await else {
            reply_text(
                ctx,
                payload,
                "还没有可重发的打印包。可发「排序打印」按当前未打印待出库单新合并一份。",
                &format!("{op_base}:last"),
            )
            .await;
            return Ok(json!({"ok": true, "command": "print", "scope": "last"}));
        };
        let file = pack_dir().join(&name);
        let bytes = match tokio::fs::read(&file).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let text = format!("最近打印包读取失败（{error}），请重新合并一份。");
                reply_text(ctx, payload, &text, &format!("{op_base}:last")).await;
                return Ok(json!({"ok": false, "command": "print", "error": error.to_string()}));
            }
        };
        let sent = sender
            .send_file(&bytes, &name, &format!("{op_base}:lastfile"))
            .await;
        let text = match sent {
            Sent::Accepted | Sent::Uncertain => format!(
                "已重发最近的打印包：{name}（{} 份 · {} 页）。没有重新合并，内容与上次一致。",
                pack.items.len(),
                pack.pages
            ),
            Sent::Retry => format!("最近打印包未能发送。\n文件：{name}"),
        };
        reply_text(ctx, payload, &text, &format!("{op_base}:lastok")).await;
        return Ok(json!({"ok": true, "command": "print", "scope": "last"}));
    }
    let states = match plan_pending_states(ctx, c, route, false, t).await {
        Ok(states) => states,
        Err(error) => {
            let text = format!(
                "待出库清单读取失败（{error}）。请核对站点地址、只读令牌与采集状态；发「排序状态」可看自检。"
            );
            reply_text(ctx, payload, &text, &format!("{op_base}:status")).await;
            return Ok(json!({"ok": false, "command": "print", "error": error.to_string()}));
        }
    };
    let kind_ok = |item: &PackItem| match query.kind {
        Some("delivery") => is_delivery_item(item),
        Some("board") => !is_delivery_item(item),
        _ => true,
    };
    let packed_unprinted = states
        .iter()
        .filter(|state| !state.printed && state.packed && kind_ok(&state.item))
        .count();
    let printed = states
        .iter()
        .filter(|state| state.printed && kind_ok(&state.item))
        .count();
    let mut items = filter_planned(states, query.scope.mode());
    if let Some(kind) = query.kind {
        items.retain(|item| {
            if kind == "delivery" {
                is_delivery_item(item)
            } else {
                !is_delivery_item(item)
            }
        });
    }
    if items.is_empty() {
        let text = empty_scope_text(query.scope, query.kind, packed_unprinted, printed);
        reply_text(ctx, payload, &text, &format!("{op_base}:empty")).await;
        return Ok(json!({"ok": true, "command": "print", "empty": true}));
    }
    let root = paper_root();
    if items.len() == 1 {
        if let Err(error) = load_pack_sources(ctx, c, &root, &mut items).await {
            let text = format!("纸单还没准备好（{error}），稍后再试。");
            reply_text(ctx, payload, &text, &format!("{op_base}:single")).await;
            return Ok(json!({"ok": false, "command": "print", "error": error.to_string()}));
        }
        let item = &items[0];
        let mut bytes = match tokio::fs::read(root.join(&item.path)).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let text = format!("纸单读取失败（{error}），稍后再试。");
                reply_text(ctx, payload, &text, &format!("{op_base}:single")).await;
                return Ok(json!({"ok": false, "command": "print", "error": error.to_string()}));
            }
        };
        let delivery = is_delivery_item(item);
        let door = crate::watermark::door_label(&item.part, delivery);
        let single_page_two = c.print_single_page_two && !delivery;
        let mut auto_two = 0usize;
        if door.is_some() || single_page_two {
            match crate::merge_pdf::prepare_single_pdf(
                &bytes,
                1,
                door.as_deref(),
                single_page_two,
            ) {
                Ok(prepared) => {
                    auto_two = prepared.auto_two;
                    bytes = prepared.bytes;
                }
                Err(error) => {
                    eprintln!("[gles] warn: 单份纸单打印稿生成失败，先发原版：{error}");
                    if let Some(door) = door
                        && let Ok(marked) = crate::merge_pdf::watermark_pdf(&bytes, door)
                    {
                        bytes = marked;
                    }
                }
            }
        }
        let sent = sender
            .send_file(&bytes, &item.name, &format!("{op_base}:singlefile"))
            .await;
        let mode = if auto_two > 0 {
            "单页排序单自动两份"
        } else {
            "单份不合并"
        };
        let text = match sent {
            Sent::Accepted | Sent::Uncertain => format!(
                "已按「{}」发送 1 份纸单（{mode}）：\n{}",
                query.scope.label(),
                item.name
            ),
            Sent::Retry => format!("纸单发送失败，文件仍在手机 App：\n{}", item.name),
        };
        reply_text(ctx, payload, &text, &format!("{op_base}:singledone")).await;
        return Ok(json!({"ok": true, "command": "print", "single": true}));
    }
    let blobs = match load_pack_sources(ctx, c, &root, &mut items).await {
        Ok(blobs) => blobs,
        Err(error) => {
            let text = format!("纸单还没准备好（{error}），稍后再试。");
            reply_text(ctx, payload, &text, &format!("{op_base}:prep")).await;
            return Ok(json!({"ok": false, "command": "print", "error": error.to_string()}));
        }
    };
    let print_state = read_print_state().await;
    let pack = match crate::pack::build_pack(ctx, c, &root, &items, blobs, t, print_state.as_ref())
        .await
    {
        Ok(pack) => pack,
        Err(error) => {
            let text = format!("合并打印包失败（{error}）。原版纸单不受影响，可稍后重试。");
            reply_text(ctx, payload, &text, &format!("{op_base}:build")).await;
            return Ok(json!({"ok": false, "command": "print", "error": error.to_string()}));
        }
    };
    let file = root.join("打印包").join(&pack.name);
    let bytes = match tokio::fs::read(&file).await {
        Ok(bytes) => bytes,
        Err(error) => {
            let text = format!("打印包写入后读取失败（{error}），稍后再试。");
            reply_text(ctx, payload, &text, &format!("{op_base}:build")).await;
            return Ok(json!({"ok": false, "command": "print", "error": error.to_string()}));
        }
    };
    let sent = sender
        .send_file(
            &bytes,
            &pack.name,
            &format!("{op_base}:pack:{}", md5_hex(pack.name.as_bytes())),
        )
        .await;
    let accepted = matches!(sent, Sent::Accepted | Sent::Uncertain);
    let mut summary = pack_command_text(&pack, c.copies(), query.scope.label());
    if sent == Sent::Retry {
        summary = format!(
            "打印包已生成在手机 App，但微信发送失败。可发「排序打印 上次」重发。\n文件：{}",
            pack.name
        );
    }
    let data_dir = ctx.data_dir();
    let _ = update_if(&data_dir, &key, |s| {
        let mut changed = crate::pack::mark_items_packed(s, &pack.items, t);
        let p = &mut s.pending_pack;
        if p.name != pack.name {
            p.name = pack.name.clone();
            changed = true;
        }
        if accepted && p.sent != pack.name {
            p.sent = pack.name.clone();
            changed = true;
        }
        ((), changed)
    })
    .await;
    reply_text(ctx, payload, &summary, &format!("{op_base}:packdone")).await;
    Ok(json!({"ok": true, "command": "print", "pack": pack.name, "pages": pack.pages}))
}

#[cfg(test)]
mod tests {
    use super::{PrintArg, PrintQuery, PrintScope, parse_print_arg};

    fn query(arg: &str) -> PrintQuery {
        match parse_print_arg(arg) {
            PrintArg::Query(q) => q,
            other => panic!("expected query for {arg:?}, got {other:?}"),
        }
    }

    #[test]
    fn print_command_parses_scopes_types_and_rejects_conflicts() {
        assert_eq!(
            query(""),
            PrintQuery {
                scope: PrintScope::New,
                kind: None
            }
        );
        assert_eq!(
            query("新 配送单"),
            PrintQuery {
                scope: PrintScope::New,
                kind: Some("delivery")
            }
        );
        assert_eq!(
            query("全部 排序"),
            PrintQuery {
                scope: PrintScope::All,
                kind: Some("board")
            }
        );
        assert_eq!(
            query("未打印"),
            PrintQuery {
                scope: PrintScope::Unprinted,
                kind: None
            }
        );
        assert_eq!(
            query("补打"),
            PrintQuery {
                scope: PrintScope::Printed,
                kind: None
            }
        );
        assert_eq!(
            query("last"),
            PrintQuery {
                scope: PrintScope::Last,
                kind: None
            }
        );
        assert_eq!(
            query("状态"),
            PrintQuery {
                scope: PrintScope::Status,
                kind: None
            }
        );
        assert_eq!(parse_print_arg("帮助"), PrintArg::Help);
        assert!(matches!(parse_print_arg("未打印 全部"), PrintArg::Error(_)));
        assert!(matches!(parse_print_arg("排序 配送"), PrintArg::Error(_)));
        assert!(matches!(parse_print_arg("上次 排序"), PrintArg::Error(_)));
        assert!(matches!(parse_print_arg("瞎写"), PrintArg::Error(_)));
    }
}
