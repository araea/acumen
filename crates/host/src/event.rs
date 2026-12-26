use acumen_sdk::Actor;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InboundEvent {
    pub topic: String,
    pub event_id: String,
    pub platform: String,
    pub adapter: String,
    pub login_id: String,
    pub self_id: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub user_id: String,
    pub message_id: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub segments: Value,
    pub raw: Value,
    pub timestamp: i64,
    pub received_at: u64,
    pub is_self: bool,
    pub actor: Option<Actor>,
    pub call_chain: Vec<String>,
    /// 代理执行（acumen_command）时，跳过调用方自身，避免智能体自问自答。
    #[serde(default)]
    pub skip_features: Vec<String>,
}

impl InboundEvent {
    pub fn is_group(&self) -> bool {
        self.group_id.as_deref().is_some_and(|g| !g.is_empty())
    }
    pub fn has_link(&self) -> bool {
        acumen_video_links::text_has_link(&self.text)
            || self.segments.as_array().is_some_and(|items| {
                items.iter().any(|seg| {
                    let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
                    matches!(kind, "link" | "url")
                        || acumen_video_links::is_card_segment_type(kind)
                        || (kind == "forward"
                            && seg
                                .pointer("/data/id")
                                .and_then(Value::as_str)
                                .is_some_and(|id| !id.is_empty()))
                })
            })
    }
    pub fn scope_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        if let Some(group) = &self.group_id {
            ids.push(group.clone());
        }
        if !self.channel_id.is_empty() && !ids.contains(&self.channel_id) {
            ids.push(self.channel_id.clone());
        }
        if !self.is_group() && !self.user_id.is_empty() {
            ids.push(self.user_id.clone());
        }
        ids
    }
}
