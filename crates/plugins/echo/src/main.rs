use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};

struct Echo;

#[async_trait::async_trait]
impl Plugin for Echo {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("echo manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        if cmd.name != "echo" {
            return EventResult::default();
        }
        let args = cmd.args.trim();
        if !args.is_empty() {
            match ctx.send_text(args).await {
                Ok(receipt) => ctx.log(
                    "info",
                    &format!("echo sent {}", receipt.message_ids.join(",")),
                ),
                Err(error) => ctx.log("error", &format!("echo send failed: {error}")),
            }
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }
}

fn main() {
    acumen_sdk::run(Echo);
}
