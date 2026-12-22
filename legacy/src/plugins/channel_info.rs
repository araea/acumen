//! 在发出指令的频道核对身份。只保留显式查询过的会话，不收集聊天正文。
use crate::{
    adapters::satori::{self, LockedWriter, send_text_pages},
    event::Context,
    plugins::{PluginConfig, PluginError},
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use simd_json::derived::{ValueObjectAccess, ValueObjectAccessAsArray, ValueObjectAccessAsScalar};
use std::{
    collections::{HashSet, VecDeque},
    sync::Mutex,
    time::Duration,
};

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    enabled: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self { enabled: true }
    }
}
impl PluginConfig for Config {
    const NAME: &'static str = "channel_info";
}

static LOOKUPS: Mutex<VecDeque<Value>> = Mutex::new(VecDeque::new());

pub fn overview() -> Value {
    let accounts: Vec<_> = satori::logins()
        .into_iter()
        .filter(|(bot, w)| bot.adapter != "console" && w.events_live())
        .map(|(bot, _)| json!({"platform":bot.platform, "id":bot.self_id()}))
        .collect();
    json!({"accounts":accounts, "items": *LOOKUPS.lock().unwrap()})
}

fn requested(ctx: &Context, text: &str) -> bool {
    if !text.contains("频道")
        && !text.contains("会话")
        && !text.contains("排序")
        && !text.contains("微信")
    {
        return false;
    }
    crate::command::spoken_bodies(text).into_iter().any(|body| {
        let Some(arg) = crate::command::strip_prefix(ctx, body)
            .or_else(|| body.strip_prefix(['!', '！']).map(str::trim_start))
        else {
            return false;
        };
        let word = arg.split_whitespace().next().unwrap_or("");
        ["频道ID", "频道信息", "会话ID", "排序ID", "微信ID"]
            .iter()
            .any(|cmd| word.eq_ignore_ascii_case(cmd))
    })
}

pub fn handle(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        let Some(msg) = ctx.as_message() else {
            return Ok(Some(ctx));
        };
        if !requested(&ctx, msg.text()) {
            return Ok(Some(ctx));
        }
        let group = msg.group_id();
        let channel = msg.channel_id();
        let text = if group.is_some() && !crate::access::is_manager(&ctx) {
            "仅号主和全局管理员可在群内查询。私聊可查看自己的 ID。".into()
        } else {
            let channel_name = msg
                .0
                .get("_satori")
                .and_then(|v| v.get("channel"))
                .and_then(|v| v.get_str("name"))
                .filter(|name| !name.is_empty());
            let name = channel_name
                .or_else(|| msg.group_name())
                .or_else(|| msg.sender_nickname())
                .unwrap_or("");
            let account = ctx.bot.self_id();
            let id = if channel.is_empty() {
                group.unwrap_or(msg.user_id())
            } else {
                channel
            };
            {
                let mut list = LOOKUPS.lock().unwrap();
                list.retain(|v| {
                    v["platform"] != ctx.bot.platform || v["account"] != account || v["id"] != id
                });
                list.push_front(json!({
                    "platform":ctx.bot.platform, "account":account, "name":name, "id":id,
                    "channel":channel, "group":group, "alias":msg.group_name().unwrap_or(""),
                    "user":msg.user_id(), "kind":if group.is_some() {"group"}else{"user"}
                }));
                list.truncate(20);
            }
            id_text(&ctx, writer.clone()).await
        };
        // 有子频道时 guild.id 不是回话的目标。
        let destination = group.map(|g| if channel.is_empty() { g } else { channel });
        send_text_pages(&ctx, writer, destination, Some(msg.user_id()), &text).await?;
        Ok(None)
    })
}

async fn id_text(ctx: &Context, writer: LockedWriter) -> String {
    let msg = ctx.as_message().unwrap();
    let group = msg.group_id();
    let mut items = vec![
        ("频道 ID".into(), msg.channel_id().to_owned()),
        (
            format!("群组 {}", msg.group_name().unwrap_or("")),
            group.unwrap_or("").to_owned(),
        ),
        (
            format!("发送人 {}", msg.sender_nickname().unwrap_or("")),
            msg.user_id().to_owned(),
        ),
        ("消息 ID".into(), msg.message_id().to_owned()),
    ];
    if crate::access::is_manager(ctx) {
        items.push(("登录账号".into(), ctx.bot.self_id()));
    }
    // 引用一条消息再发指令：被引用那条的发送者也要能查到。
    if let Some(quoted) = crate::command::message_reply_id(ctx) {
        let called = tokio::time::timeout(
            Duration::from_secs(6),
            writer.post::<Value>(
                &ctx.bot,
                "message.get",
                json!({"channel_id": msg.channel_id(), "message_id": quoted}),
            ),
        )
        .await;
        if let Ok(Ok(value)) = called {
            let user = value.get("user").unwrap_or(&value);
            let id = user
                .get("id")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let name = user
                .get("name")
                .and_then(|value| value.as_str())
                .filter(|name| !name.trim().is_empty())
                .or_else(|| {
                    user.get("nick")
                        .and_then(|value| value.as_str())
                        .filter(|name| !name.trim().is_empty())
                })
                .unwrap_or("");
            if !id.is_empty() {
                items.push((format!("被引用：{name}"), id.to_string()));
            }
        }
    }
    // @ 段里已经有 ID 与显示名，直接收下，不额外问接口。
    if let crate::event::EventType::Satori(event) = &ctx.event
        && let Some(segments) = event.get_array("message")
    {
        for segment in segments {
            if segment.get_str("type") != Some("at") {
                continue;
            }
            let Some(data) = segment.get("data") else {
                continue;
            };
            let id = data
                .get_str("id")
                .or_else(|| data.get_str("qq"))
                .map(str::to_string)
                .or_else(|| data.get_i64("id").map(|id| id.to_string()))
                .or_else(|| data.get_u64("qq").map(|id| id.to_string()))
                .unwrap_or_default();
            if id.is_empty() || id.eq_ignore_ascii_case("all") {
                continue;
            }
            let name = data.get_str("name").unwrap_or("");
            items.push((format!("被 @：{name}"), id));
        }
    }
    format!(
        "{} · {} · {}\n{}",
        ctx.bot.platform,
        ctx.bot.adapter,
        if group.is_some() { "群聊" } else { "私聊" },
        id_lines(&items)
    )
}

fn id_lines(items: &[(String, String)]) -> String {
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    for (name, id) in items {
        if id.is_empty() {
            continue;
        }
        let line = if name.is_empty() {
            format!("ID：{id}")
        } else {
            format!("{name}（{id}）")
        };
        if seen.insert(line.clone()) {
            lines.push(line);
        }
    }
    lines.join("\n")
}
