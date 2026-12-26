use crate::util::{clip_text, md5_hex, readable_chunks, xml_escape};
use acumen_proto::ProtoError;
use acumen_sdk::PluginContext;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sent {
    Accepted,
    Retry,
    Uncertain,
}

fn classify(result: Result<Value, ProtoError>) -> Sent {
    match result {
        Ok(value) => match value.get("status").and_then(Value::as_str).unwrap_or("") {
            "sent" | "confirmed" => Sent::Accepted,
            "unknown" | "pending" => Sent::Uncertain,
            "failed" => Sent::Retry,
            _ => Sent::Uncertain,
        },
        Err(error) => match error.code.as_str() {
            "send_unknown" | "timeout" | "cancelled" => Sent::Uncertain,
            _ => Sent::Retry,
        },
    }
}

#[derive(Clone)]
pub struct Route {
    pub ctx: PluginContext,
    pub target: String,
    pub login_id: Option<String>,
}

impl Route {
    pub async fn resolve(ctx: &PluginContext, target: &str) -> Result<Self, String> {
        Ok(Self {
            ctx: ctx.clone(),
            target: target.trim().to_string(),
            login_id: None,
        })
    }

    async fn call_send(&self, mut params: serde_json::Map<String, Value>, op_id: &str) -> Sent {
        params
            .entry("target".to_string())
            .or_insert_with(|| json!(self.target));
        if let Some(login_id) = &self.login_id {
            params
                .entry("login_id".to_string())
                .or_insert_with(|| json!(login_id));
        }
        if !op_id.is_empty() {
            params.insert("op_id".into(), json!(op_id));
        }
        params.insert("strict_http_failure".into(), json!(true));
        let result = self
            .ctx
            .call_timeout("send_message", Value::Object(params), 25_000)
            .await;
        classify(result)
    }

    /// 发一段可能超过单条上限的文字。多页包成一条合并转发；超长时再在主机
    /// 单条上限内分批，每批独立 op_id，重试时已成功批次由宿主幂等回执直接认领。
    pub async fn send(&self, parts: &[String], op_id: &str) -> Sent {
        if parts.is_empty() {
            return Sent::Retry;
        }
        let batches = build_batches(parts);
        let total = batches.len();
        let mut last = Sent::Accepted;
        for (index, batch) in batches.into_iter().enumerate() {
            let batch_op = if total == 1 {
                op_id.to_string()
            } else {
                format!("{op_id}:{index}")
            };
            let mut params = serde_json::Map::new();
            if batch.len() == 1 {
                params.insert("text".into(), json!(clip_text(&batch[0], 19_000)));
            } else {
                let entries = batch
                    .iter()
                    .map(|text| {
                        format!(
                            "<message><author name=\"GLES 排序台\"/>{}</message>",
                            xml_escape(text)
                        )
                    })
                    .collect::<String>();
                let content =
                    format!("<message forward title=\"GLES 排序看板\">{entries}</message>");
                params.insert("text".into(), json!("排序看板"));
                params.insert("content".into(), json!(content));
            }
            let sent = self.call_send(params, &batch_op).await;
            match sent {
                Sent::Accepted => {}
                Sent::Uncertain => return Sent::Uncertain,
                Sent::Retry => return Sent::Retry,
            }
            last = Sent::Accepted;
        }
        last
    }

    pub async fn send_text_pages(&self, text: &str, op_id: &str) -> Sent {
        let chunks = readable_chunks(text, 2800);
        if chunks.is_empty() {
            return Sent::Retry;
        }
        self.send(&chunks, op_id).await
    }

    /// 指令回复：按字节分页，多条时每页加「（i/n）」，逐条发（与 1.x 的 send_text_pages 一致）。
    pub async fn send_text_pages_separate(&self, text: &str, op_id: &str) -> Sent {
        let chunks = readable_chunks(text, 3576);
        if chunks.is_empty() {
            return Sent::Retry;
        }
        let total = chunks.len();
        for (index, chunk) in chunks.into_iter().enumerate() {
            let body = if total > 1 {
                format!("（{}/{total}）\n{chunk}", index + 1)
            } else {
                chunk
            };
            let page_op = if total == 1 {
                op_id.to_string()
            } else {
                format!("{op_id}:{index}")
            };
            match self.send(&[body], &page_op).await {
                Sent::Accepted => {}
                other => return other,
            }
        }
        Sent::Accepted
    }

    async fn send_document(
        &self,
        bytes: &[u8],
        name: &str,
        mime: &str,
        image: bool,
        op_id: &str,
    ) -> Sent {
        let data_dir = self.ctx.data_dir();
        let ext = if image { "jpg" } else { "pdf" };
        let rel = format!(
            "out/send/{}-{}.{}",
            md5_hex(op_id.as_bytes()),
            md5_hex(bytes),
            ext
        );
        let path = data_dir.join(&rel);
        if let Err(error) = crate::util::write_atomic_private(&path, bytes) {
            let _ = error;
            return Sent::Retry;
        }
        let mut params = serde_json::Map::new();
        params.insert("path".into(), json!(rel));
        params.insert("name".into(), json!(name));
        params.insert("mime".into(), json!(mime));
        if image {
            params.insert("image".into(), json!(true));
        }
        params.insert("target".into(), json!(self.target));
        if !op_id.is_empty() {
            params.insert("op_id".into(), json!(op_id));
        }
        params.insert("strict_http_failure".into(), json!(true));
        let result = self
            .ctx
            .call_timeout("send_file", Value::Object(params), 30_000)
            .await;
        let sent = classify(result);
        let _ = std::fs::remove_file(&path);
        sent
    }

    pub async fn send_image(&self, bytes: &[u8], name: &str, op_id: &str) -> Sent {
        self.send_document(bytes, name, "image/jpeg", true, op_id)
            .await
    }

    pub async fn send_file(&self, bytes: &[u8], name: &str, op_id: &str) -> Sent {
        self.send_document(bytes, name, "application/pdf", false, op_id)
            .await
    }
}

fn build_batches(parts: &[String]) -> Vec<Vec<String>> {
    const MAX_PARTS: usize = 100;
    const MAX_XML: usize = 17_000;
    let mut batches: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut size = 0usize;
    for part in parts {
        let escaped_len = xml_escape(part).len() + 64;
        if escaped_len > MAX_XML {
            if !current.is_empty() {
                batches.push(std::mem::take(&mut current));
                size = 0;
            }
            for chunk in readable_chunks(part, 2400) {
                batches.push(vec![chunk]);
            }
            continue;
        }
        if !current.is_empty() && (current.len() >= MAX_PARTS || size + escaped_len > MAX_XML) {
            batches.push(std::mem::take(&mut current));
            size = 0;
        }
        current.push(part.clone());
        size += escaped_len;
    }
    if !current.is_empty() {
        batches.push(current);
    }
    if batches.is_empty() {
        batches.push(Vec::new());
    }
    batches
}
