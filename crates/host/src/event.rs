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
}

impl InboundEvent {
    pub fn is_group(&self) -> bool {
        self.group_id.as_deref().is_some_and(|g| !g.is_empty())
    }
    pub fn has_link(&self) -> bool {
        self.segments.to_string().contains("link")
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
