//! Agent context accounting and empty-reply recovery policy shared by room chat,
//! service agent loops and delegated subagents.
//!
//! Design contract:
//! - Context budgets are measured without allocating serialized copies of messages.
//! - A turn with no visible text and no tool calls is incomplete; recovery nudges the
//!   model with more output budget before giving up, and never exposes reasoning text.
use serde_json::Value;

/// Approximate serialized size (bytes) of a JSON value without allocating a string.
/// Used for context-window budgeting on multi-megabyte tool results.
///
/// Performance contract: string lengths come from `str::len()` (O(1)); budget accounting
/// never scans the bytes of tool output, so cost is proportional to the number of JSON
/// nodes, not the size of the conversation.  Budgets are byte-based instead of char-based,
/// which also matches the serialized request size more closely.
pub fn json_chars(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(_) => 4,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                if i == 0 { 1 } else { let mut v = i.unsigned_abs(); let mut n = 0; while v > 0 { n += 1; v /= 10; } n }
            } else {
                n.to_string().len()
            }
        }
        Value::String(s) => s.len() + 2,
        Value::Array(items) => {
            2 + items
                .iter()
                .map(json_chars)
                .sum::<usize>()
                .saturating_add(items.len().saturating_sub(1))
        }
        Value::Object(map) => {
            let entries: usize = map
                .iter()
                .map(|(k, v)| k.len() + 4 + json_chars(v))
                .sum();
            2 + entries.saturating_add(map.len().saturating_sub(1))
        }
    }
}

/// Approximate serialized size of a message list.  Only the message content (string or
/// multimodal text parts) is scanned; each message adds a fixed overhead for role, ids and
/// JSON punctuation.  `content_chars` is O(1) per string via `len()`, so this is O(messages)
/// regardless of tool-output size — budget checks never walk multi-megabyte payloads.
pub fn messages_chars(messages: &[Value]) -> usize {
    let mut total = 0usize;
    for message in messages {
        total = total
            .saturating_add(content_chars(message))
            .saturating_add(128);
        if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                total = total.saturating_add(json_chars(call));
            }
        }
    }
    total
}

/// Byte size of a message's `content` (string or multimodal parts) without allocating or
/// scanning string bytes (O(1) per part).
pub fn content_chars(message: &Value) -> usize {
    match message.get("content") {
        Some(Value::String(s)) => s.len(),
        Some(Value::Array(parts)) => parts
            .iter()
            .map(|p| match p {
                Value::String(s) => s.len(),
                _ => p
                    .get("text")
                    .and_then(Value::as_str)
                    .map_or(0, |s| s.len()),
            })
            .sum(),
        _ => 0,
    }
}

/// Borrow a prefix of at most `max` characters without allocating.
pub fn truncate_chars_slice(text: &str, max: usize) -> &str {
    if max == 0 {
        return "";
    }
    match text.char_indices().nth(max) {
        Some((idx, _)) => &text[..idx],
        None => text,
    }
}

/// Appended once when a model answers with reasoning only; asks for the user-visible answer.
pub const EMPTY_REPLY_NUDGE: &str = "[系统] 刚才只输出了内部思考，没有给出最终答复。请直接输出给用户的最终答复；如果还需要调用工具，请立即发起工具调用。";
pub const EMPTY_RECOVERY_LIMIT: u32 = 3;

/// Bounded recovery state for reasoning-only / empty model turns.
///
/// Each recovery raises the output budget; the second also lowers reasoning effort and
/// the third turns thinking off so the answer has room to be emitted.
#[derive(Debug, Clone)]
pub struct EmptyReplyRecovery {
    attempts: u32,
    pub max_tokens: Option<u64>,
    pub thinking: Option<String>,
    nudged: bool,
}

impl EmptyReplyRecovery {
    pub fn new(max_tokens: Option<u64>, thinking: Option<String>) -> Self {
        Self {
            attempts: 0,
            max_tokens,
            thinking,
            nudged: false,
        }
    }

    /// Reset the attempt counter after a productive turn (tool call or visible text).
    pub fn reset(&mut self) {
        self.attempts = 0;
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    /// Advance recovery after an empty final turn; false when no attempts remain.
    pub fn recover(&mut self) -> bool {
        if self.attempts >= EMPTY_RECOVERY_LIMIT {
            return false;
        }
        self.attempts += 1;
        self.max_tokens = Some(match self.max_tokens {
            None => 8192,
            Some(n) => n.saturating_mul(2).clamp(256, 32768),
        });
        if self.attempts == 2 {
            self.lower_thinking();
        } else if self.attempts >= 3 {
            self.thinking = Some("off".into());
        }
        true
    }

    /// Returns true exactly once: when the caller should append `EMPTY_REPLY_NUDGE`.
    pub fn take_nudge(&mut self) -> bool {
        if self.nudged {
            false
        } else {
            self.nudged = true;
            true
        }
    }

    fn lower_thinking(&mut self) {
        let Some(current) = self.thinking.as_deref() else {
            return;
        };
        let next = match crate::state::normalize_thinking(current).as_deref() {
            Some("max") | Some("xhigh") | Some("high") => "medium",
            Some("medium") => "low",
            Some("low") | Some("minimal") => "off",
            _ => return,
        };
        self.thinking = Some(next.to_string());
    }
}

#[cfg(test)]
mod bench_tests {
    use super::*;
    use serde_json::json;
    use std::time::Instant;

    /// Run with: cargo test --locked --offline -p acumen-oai bench_context -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench_context_budget_accounting() {
        let cn = "聊天记录数据测试".repeat(200_000); // ~2.4 MB Chinese text
        let value = json!({"role": "tool", "tool_call_id": "t1", "content": cn});
        let started = Instant::now();
        let mut total = 0usize;
        for _ in 0..20 {
            total += json_chars(&value);
        }
        let json_us = started.elapsed().as_micros() as f64 / 20.0;
        let messages: Vec<Value> = (0..200)
            .map(|i| json!({"role": if i % 2 == 0 {"user"} else {"assistant"}, "content": "历史消息内容".repeat(1_000)}))
            .collect();
        let started = Instant::now();
        let mut sum = 0usize;
        for _ in 0..20 {
            sum += messages_chars(&messages);
        }
        let ms_us = started.elapsed().as_micros() as f64 / 20.0;
        println!("BENCH json_chars(2.4MB cn)={json_us:.1}us/op sum={total}");
        println!("BENCH messages_chars(200 msgs)={ms_us:.1}us/op sum={sum}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_chars_tracks_large_strings_without_allocating_copies() {
        let big = json!({"role": "tool", "content": "x".repeat(500_000)});
        let size = json_chars(&big);
        assert!(size >= 500_000, "{size}");
        assert!(size < 500_100, "{size}");
        // O(1) per string: a 4 MB Chinese string must not be scanned by budget accounting.
        let cn = json!({"content": "数据".repeat(1_000_000)});
        let started = std::time::Instant::now();
        let mut total = 0usize;
        for _ in 0..10_000 {
            total += content_chars(&cn);
        }
        assert_eq!(total, 6_000_000 * 10_000);
        assert!(
            started.elapsed() < std::time::Duration::from_millis(250),
            "content_chars must be O(1), took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn truncate_chars_slice_respects_char_boundaries() {
        let text = "知微测试abcd";
        assert_eq!(truncate_chars_slice(text, 2), "知微");
        assert_eq!(truncate_chars_slice(text, 100), text);
        assert_eq!(truncate_chars_slice(text, 0), "");
    }

    #[test]
    fn recovery_raises_budget_and_eventually_disables_thinking() {
        let mut r = EmptyReplyRecovery::new(None, Some("max".into()));
        assert!(r.recover());
        assert_eq!(r.max_tokens, Some(8192));
        assert_eq!(r.thinking.as_deref(), Some("max"));
        assert!(r.recover());
        assert_eq!(r.max_tokens, Some(16384));
        assert_eq!(r.thinking.as_deref(), Some("medium"));
        assert!(r.recover());
        assert_eq!(r.max_tokens, Some(32768));
        assert_eq!(r.thinking.as_deref(), Some("off"));
        assert!(!r.recover());
        assert_eq!(r.attempts(), EMPTY_RECOVERY_LIMIT);
    }

    #[test]
    fn recovery_doubles_small_caller_budget_and_nudges_once() {
        let mut r = EmptyReplyRecovery::new(Some(600), Some("low".into()));
        assert!(r.take_nudge());
        assert!(!r.take_nudge());
        assert!(r.recover());
        assert_eq!(r.max_tokens, Some(1200));
        assert_eq!(r.thinking.as_deref(), Some("low"));
        assert!(r.recover());
        assert_eq!(r.max_tokens, Some(2400));
        assert_eq!(r.thinking.as_deref(), Some("off"));
        assert!(r.recover());
        assert_eq!(r.max_tokens, Some(4800));
        r.reset();
        assert_eq!(r.attempts(), 0);
        assert!(!r.take_nudge());
    }
}
