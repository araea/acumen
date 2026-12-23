use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Actor {
    pub user_id: String,
    pub login_id: String,
    pub platform: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub on_behalf_of: Option<String>,
    pub call_chain: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ParsedCommand {
    pub name: String,
    pub args: String,
    pub used: String,
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EventEnvelope {
    pub event_id: String,
    pub token: String,
    pub topic: String,
    pub plugin_id: String,
    pub feature: String,
    pub hook: String,
    pub generation: u64,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub login_id: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub user_id: String,
    pub message_id: String,
    pub text: String,
    pub reply_to: Option<String>,
    pub segments: Value,
    pub payload: Value,
    pub command: Option<ParsedCommand>,
    pub actor: Option<Actor>,
    pub timestamp: i64,
    pub received_at: u64,
    pub invoked_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EventAction {
    #[default]
    Continue,
    Consume,
    Stop,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct EventResult {
    pub action: EventAction,
    pub rewrite_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct JobEnvelope {
    pub id: String,
    pub job_id: String,
    pub plugin_id: String,
    pub feature: String,
    pub generation: u64,
    pub kind: String,
    pub payload: Value,
    pub status: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub priority: i64,
    pub deadline_at: u64,
    pub created_at: u64,
    pub started_at: u64,
    pub login_id: String,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub channel_id: String,
    pub group_id: Option<String>,
    pub user_id: String,
    pub actor: Option<Actor>,
    pub call_chain: Vec<String>,
    pub event_id: String,
    pub topic: String,
    pub trigger_message_id: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Receipt {
    pub receipt_id: String,
    pub op_id: String,
    pub status: String,
    pub channel_id: String,
    pub login_id: String,
    pub platform: String,
    pub message_ids: Vec<String>,
    pub detail: String,
}
