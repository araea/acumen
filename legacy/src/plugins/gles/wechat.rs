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
#[derive(Clone, Copy, PartialEq, Eq)]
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
                    submitted = true;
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
    /// 发一段可能超过微信单条上限的文字：按 UTF-8 字节切成几页。
    /// 多页时 [`send`] 会包成一条合并转发，群里不会刷出一串长消息。
    pub async fn send_text_pages(&self, text: &str) -> Sent {
        let chunks = satori::readable_chunks(text, 2800);
        if chunks.is_empty() {
            return Sent::Retry;
        }
        self.send(&chunks).await
    }

    /// 发一张图片（统计卡片）：先上传换 `internal:` 链接，再作图片消息发出。
    ///
    /// 与文本走同一套回执判据：只有「确定没送到」才返回 [`Sent::Retry`]，
    /// 调用方据此决定要不要补一条文字版——已经发出去（或说不清）的不再补，
    /// 否则群里同一份统计会出现两遍。
    pub async fn send_image(&self, data: impl Into<axum::body::Bytes>, name: &str) -> Sent {
        let uploaded = match self
            .writer
            .upload_as(&self.bot, data, name, "image/jpeg")
            .await
        {
            Ok(uploaded) => uploaded,
            Err(error) => {
                crate::warn!(target: "Plugin/GLES", "卡片上传失败：{error}");
                return Sent::Retry;
            }
        };
        let Some(resource) = uploaded
            .get("file")
            .and_then(|v| v.as_str())
            .filter(|f| !f.is_empty())
        else {
            crate::warn!(target: "Plugin/GLES", "卡片上传没有返回 file 资源");
            return Sent::Retry;
        };
        let content = format!(
            "<img src=\"{}\" summary=\"排序统计\"/>",
            quick_xml::escape::escape(resource)
        );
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
                Sent::Accepted
            }
            Ok(Err(e))
                if e.downcast_ref::<reqwest::Error>()
                    .is_some_and(reqwest::Error::is_connect)
                    || e.downcast_ref::<SatoriApiError>().is_some_and(|e| {
                        matches!(e.status, 400 | 401 | 403 | 404 | 405 | 413 | 429 | 503)
                    }) =>
            {
                Sent::Retry
            }
            _ => Sent::Uncertain,
        }
    }

    /// 发一份本地文件（纸单 PDF）：先上传换 `internal:` 链接，再作文件消息发出。
    /// 微信把文件单独成一条，与前面的文字互不影响。
    pub async fn send_file(&self, data: Vec<u8>, name: &str) -> Result<()> {
        let uploaded = self
            .writer
            .upload_as(&self.bot, data, name, "application/pdf")
            .await
            .map_err(|e| anyhow!("{e}"))?;
        let resource = uploaded
            .get("file")
            .and_then(|v| v.as_str())
            .filter(|f| !f.is_empty())
            .ok_or_else(|| anyhow!("上传接口未返回文件资源"))?;
        let content = format!(
            "<file src=\"{}\" title=\"{}\"/>",
            quick_xml::escape::escape(resource),
            quick_xml::escape::escape(name)
        );
        let receipt: serde_json::Value = self
            .writer
            .post_once(
                &self.bot,
                "message.create",
                json!({"channel_id": self.target, "content": content}),
            )
            .await
            .map_err(|e| anyhow!("{e}"))?;
        ensure!(
            receipt.as_array().is_some_and(|sent| {
                !sent.is_empty()
                    && sent
                        .iter()
                        .all(|m| m["id"].as_str().is_some_and(|id| !id.is_empty()))
            }),
            "文件消息未被接受"
        );
        Ok(())
    }
}
