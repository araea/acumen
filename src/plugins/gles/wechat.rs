use crate::{
    adapters::satori::{self, LockedWriter, SatoriApiError},
    event::BotStatus,
};
use anyhow::{Result, anyhow, ensure};
use serde_json::json;
use std::{sync::Arc, time::Duration};

pub struct Route {
    bot: Arc<BotStatus>,
    writer: LockedWriter,
    target: String,
}
pub enum Sent {
    Accepted,
    Retry,
    Uncertain,
}
impl Route {
    pub fn resolve(target: &str) -> Result<Self> {
        let mut routes = satori::logins().into_iter().filter(|(bot, w)| {
            bot.adapter == "satori-wx" && bot.platform == "wechat" && w.events_live()
        });
        let (bot, writer) = routes.next().ok_or(anyhow!("微信暂未连接"))?;
        ensure!(
            routes.next().is_none(),
            "登录了多个微信账号，无法确定发送账号"
        );
        Ok(Self {
            bot,
            writer,
            target: target.into(),
        })
    }
    pub async fn send(&self, parts: &[String]) -> Sent {
        let escape = |s: &str| quick_xml::escape::partial_escape(s).to_string();
        let batches = parts.chunks(100);
        let mut submitted = false;
        for batch in batches {
            let content = if batch.len() == 1 {
                escape(&batch[0])
            } else {
                let entries = batch
                    .iter()
                    .map(|s| {
                        format!(
                            "<message><author name=\"GLES 排序台\"/>{}</message>",
                            escape(s)
                        )
                    })
                    .collect::<String>();
                format!("<message forward title=\"GLES 排序看板\">{entries}</message>")
            };
            let result = tokio::time::timeout(
                Duration::from_secs(18),
                self.writer.post_once(
                    &self.bot,
                    "message.create",
                    json!({"channel_id":self.target,"content":content}),
                ),
            )
            .await;
            match result {
                Ok(Ok(r))
                    if r.as_array().is_some_and(|a| {
                        a.len() == 1
                            && a[0]["id"].as_str().is_some_and(|id| !id.is_empty())
                            && a[0]["channel"]["id"] == self.target
                    }) =>
                {
                    submitted = true
                }
                Ok(Err(e))
                    if !submitted
                        && (e
                            .downcast_ref::<reqwest::Error>()
                            .is_some_and(reqwest::Error::is_connect)
                            || e.downcast_ref::<SatoriApiError>().is_some_and(|e| {
                                matches!(e.status, 400 | 401 | 403 | 404 | 405 | 413 | 429 | 503)
                            })) =>
                {
                    return Sent::Retry;
                }
                _ => return Sent::Uncertain,
            }
        }
        Sent::Accepted
    }
}
