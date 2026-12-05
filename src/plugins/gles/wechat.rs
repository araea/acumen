//! A single explicit satori-wx login and conversation. Never call the cross-platform router here.
use super::{Failure, Result, Wechat};
use crate::adapters::satori::{self, LockedWriter, SatoriApiError};
use crate::event::BotStatus;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::time::Duration;

const OFFLINE: Failure = Failure("指定的本机微信账号未连接或未登录");
const NOT_READY: Failure = Failure("微信发送未就绪（也可能是当前版本不兼容）");
const TARGET: Failure = Failure("微信目标未核实；未发送");

pub(super) struct Route {
    writer: LockedWriter,
    bot: BotStatus,
    channel: String,
    kind: i64,
}

pub(super) enum Sent {
    Receipt(String),
    Retry,
    Uncertain,
}

fn is_login(bot: &BotStatus, sender: &str) -> bool {
    bot.adapter == "satori-wx" && bot.platform == "wechat" && bot.login_user.get().id == sender
}

fn channel_matches(channel: &Value, expected: &str, kind: i64) -> bool {
    channel["id"].as_str() == Some(expected) && channel["type"].as_i64() == Some(kind)
}

impl Route {
    pub(super) async fn resolve(config: &Wechat) -> Result<Self> {
        let mut candidates = satori::logins().into_iter().filter(|(bot, writer)| {
            writer.events_live()
                && satori::is_loopback_http(writer.connection_key())
                && is_login(bot, &config.sender_id)
        });
        let (bot, writer) = candidates.next().ok_or(OFFLINE)?;
        if candidates.next().is_some() {
            return Err(Failure("有多条匹配的微信线路；只允许一条"));
        }
        let identity = bot.login_user.get();
        if identity.id != config.sender_id {
            return Err(OFFLINE);
        }
        let mut route = Self {
            writer,
            // Pin the header identity even if a later WS login event changes the live slot.
            bot: BotStatus {
                login_user: identity.as_ref().clone().into(),
                ..bot.as_ref().clone()
            },
            channel: String::new(),
            kind: -1,
        };
        let login = route.read("login.get", json!({}), OFFLINE).await?;
        if login["platform"].as_str() != Some("wechat")
            || login["status"].as_i64() != Some(1)
            || login.pointer("/user/id").and_then(Value::as_str) != Some(&config.sender_id)
        {
            return Err(OFFLINE);
        }
        let cap = route
            .read("internal/capabilities", json!({}), NOT_READY)
            .await?;
        if cap["adapter"].as_str() != Some("satori-wx")
            || cap["platform"].as_str() != Some("wechat")
            || cap.pointer("/send/ready").and_then(Value::as_bool) != Some(true)
            || cap.pointer("/send/state").and_then(Value::as_str) != Some("ready")
        {
            return Err(NOT_READY);
        }
        let (id, kind) = if config.channel_id.is_empty() {
            let id = &config.recipient_id;
            // satori-wx's user.channel.create can synthesize an unknown DM. Verify the contact first.
            let user = route
                .read("user.get", json!({"user_id": id}), TARGET)
                .await?;
            if user["id"].as_str() != Some(id) {
                return Err(TARGET);
            }
            let channel = route
                .read("user.channel.create", json!({"user_id": id}), TARGET)
                .await?;
            if !channel_matches(&channel, id, 1) {
                return Err(TARGET);
            }
            (id, 1)
        } else {
            let id = &config.channel_id;
            // channel.get alone echoes unknown @chatroom IDs. Verify the sender is a member.
            let member = route
                .read(
                    "guild.member.get",
                    json!({"guild_id": id, "user_id": config.sender_id}),
                    TARGET,
                )
                .await?;
            if member.pointer("/user/id").and_then(Value::as_str) != Some(&config.sender_id) {
                return Err(TARGET);
            }
            let channel = route
                .read("channel.get", json!({"channel_id": id}), TARGET)
                .await?;
            if !channel_matches(&channel, id, 0) {
                return Err(TARGET);
            }
            (id, 0)
        };
        route.channel = id.clone();
        route.kind = kind;
        Ok(route)
    }

    async fn read(&self, method: &str, params: Value, reason: Failure) -> Result<Value> {
        if !self.writer.events_live() {
            return Err(OFFLINE);
        }
        tokio::time::timeout(
            Duration::from_secs(6),
            self.writer.post_once(&self.bot, method, params),
        )
        .await
        .map_err(|_| reason)?
        .map_err(|_| reason)
    }

    pub(super) async fn send(&self, text: &str) -> Sent {
        self.create(quick_xml::escape::partial_escape(text).to_string())
            .await
    }

    /// 有卡片图就先发图；图做不出来、上传失败且超出内联上限时退回同一份文字。
    /// 回执不明仍然算一次已尝试，不再补发文本——那可能重复。
    pub(super) async fn send_delivery(&self, image: Option<&str>, text: &str) -> Sent {
        if let Some(image) = image {
            match self.send_image(image).await {
                Ok(sent) => return sent,
                Err(()) => {
                    crate::warn!(target: super::LOG, "交班卡片无法发送，改发文本");
                }
            }
        }
        self.send(text).await
    }

    async fn send_image(&self, image: &str) -> std::result::Result<Sent, ()> {
        if !self.writer.events_live() {
            return Ok(Sent::Retry);
        }
        let bytes = STANDARD.decode(image).map_err(|_| ())?;
        if bytes.is_empty() {
            return Err(());
        }
        // satori-wx 的内联图片上限 8 MiB。上传走 internal: 链接，绕开内联体积。
        let inline = (bytes.len() <= 8 * 1024 * 1024 && image.len() <= 11_000_000)
            .then(|| format!("<img src=\"base64://{image}\"/>"));
        let content = match self
            .writer
            .upload_as(&self.bot, bytes, "shift-report.png", "image/png")
            .await
        {
            Ok(uploaded) => uploaded
                .get("file")
                .and_then(Value::as_str)
                .map(|file| {
                    format!(
                        "<img src=\"{}\"/>",
                        quick_xml::escape::escape(file)
                    )
                })
                .or(inline),
            Err(_) => inline,
        }
        .ok_or(())?;
        Ok(self.create(content).await)
    }

    async fn create(&self, content: String) -> Sent {
        if !self.writer.events_live() {
            return Sent::Retry;
        }
        let params = json!({"channel_id": self.channel, "content": content});
        match tokio::time::timeout(
            Duration::from_secs(18),
            self.writer.post_once(&self.bot, "message.create", params),
        )
        .await
        {
            Ok(Ok(reply)) => receipt(&reply, &self.channel, self.kind, &self.bot.self_id())
                .map_or(Sent::Uncertain, Sent::Receipt),
            Ok(Err(error))
                if error
                    .downcast_ref::<reqwest::Error>()
                    .is_some_and(reqwest::Error::is_connect)
                    || error.downcast_ref::<SatoriApiError>().is_some_and(|error| {
                        matches!(error.status, 400 | 401 | 403 | 404 | 405 | 413 | 429 | 503)
                    }) =>
            {
                Sent::Retry
            }
            // Timeout, invalid response or backend failure after submission: don't assume it didn't send.
            _ => Sent::Uncertain,
        }
    }
}

fn receipt(reply: &Value, channel: &str, kind: i64, sender: &str) -> Option<String> {
    let [message] = reply.as_array()?.as_slice() else {
        return None;
    };
    if !channel_matches(&message["channel"], channel, kind)
        || message.pointer("/user/id").and_then(Value::as_str) != Some(sender)
    {
        return None;
    }
    message["id"]
        .as_str()
        .filter(|id| id.parse::<u64>().is_ok_and(|n| n > 0))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::LoginUser;

    #[test]
    fn qq_and_another_wechat_login_never_match() {
        let mut bot = BotStatus {
            adapter: "satori-qq".into(),
            platform: "red".into(),
            login_user: LoginUser {
                id: "test".into(),
                ..Default::default()
            }
            .into(),
        };
        assert!(!is_login(&bot, "test"));
        bot.adapter = "satori-wx".into();
        bot.platform = "wechat".into();
        assert!(!is_login(&bot, "other"));
        assert!(is_login(&bot, "test"));
    }

    #[test]
    fn receipt_must_match_account_channel_and_chat_type() {
        for (id, kind) in [("test@chatroom", 0), ("wxid_test", 1)] {
            let reply =
                json!([{"id":"42", "channel":{"id":id, "type":kind}, "user":{"id":"sender"}}]);
            assert_eq!(receipt(&reply, id, kind, "sender").as_deref(), Some("42"));
            assert!(receipt(&reply, id, 1 - kind, "sender").is_none());
            assert!(receipt(&reply, "different", kind, "sender").is_none());
            assert!(receipt(&reply, id, kind, "different").is_none());
        }
        assert!(receipt(&json!([]), "wxid_test", 1, "sender").is_none());
    }
}
