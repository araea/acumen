pub mod host;
pub mod runtime;
pub mod types;

use acumen_proto::{Manifest, ProtoError};
use serde_json::Value;

pub use host::{HostClient, PluginContext};
pub use runtime::run;
pub use types::*;

/// 从 `ctx.instance_info()["prefixes"]` 读取全局指令前缀，并剥掉命中的那一个。
///
/// 与宿主 `Index::parse_command_once` 同口径：半角前缀同时接受同形全角写法，
/// 也会越过消息开头的 `@机器人` 显示名。返回剥掉前缀并去掉前导空白后的
/// 剩余文本，未命中返回 `None`。
pub fn strip_command_prefix<'a>(text: &'a str, prefixes: &[String]) -> Option<&'a str> {
    let trimmed = strip_leading_mentions(text);
    for prefix in prefixes {
        let Some(matched_len) = prefix_match_len(trimmed, prefix) else {
            continue;
        };
        return Some(trimmed[matched_len..].trim_start());
    }
    None
}

/// 跳过平台消息中由 @ 提及机器人生成的显示名。
///
/// Satori 适配器会把这段显示名放进文本前面，而命令前缀仍然是正文的一部分。
/// 只处理有限段连续提及，避免把普通的 `@name` 聊天文本误当成命令正文。
fn strip_leading_mentions(text: &str) -> &str {
    let trimmed = text.trim_start();
    if !trimmed.starts_with('@') {
        return trimmed;
    }
    let mut tail = trimmed.trim_start_matches('@').trim_start();
    for _ in 0..6 {
        if tail.is_empty() {
            return trimmed;
        }
        match tail.split_once(char::is_whitespace) {
            Some((_, next)) => tail = next.trim_start(),
            None => return trimmed,
        }
        if !tail.starts_with('@') {
            return tail;
        }
        tail = tail.trim_start_matches('@').trim_start();
    }
    trimmed
}

/// 返回文本命中前缀的字节长度，同时接受 ASCII 前缀对应的全角写法。
///
/// 直接比较命中时不分配临时字符串。只有全角变体逐字符匹配成功才返回其
/// 实际字节长度，因此调用方可以安全地切片原始 UTF-8 文本。
fn prefix_match_len(text: &str, prefix: &str) -> Option<usize> {
    if prefix.is_empty() {
        return None;
    }
    if text.starts_with(prefix) {
        return Some(prefix.len());
    }
    let mut chars = text.char_indices();
    let mut end = 0;
    for expected in prefix.chars() {
        let (start, actual) = chars.next()?;
        let expected = if ('!'..='~').contains(&expected) {
            char::from_u32(expected as u32 + 0xFEE0).unwrap_or(expected)
        } else {
            expected
        };
        if actual != expected {
            return None;
        }
        end = start + actual.len_utf8();
    }
    Some(end)
}

/// 消息是否命中任一全局指令前缀（含同形全角写法）。
pub fn has_command_prefix(text: &str, prefixes: &[String]) -> bool {
    strip_command_prefix(text, prefixes).is_some()
}

/// 从插件上下文的 instance_info 读取全局指令前缀列表。
pub fn configured_prefixes(ctx: &PluginContext) -> Vec<String> {
    ctx.instance_info()
        .get("prefixes")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[async_trait::async_trait]
pub trait Plugin: Send + Sync + 'static {
    fn manifest(&self) -> Manifest;

    async fn on_init(&self, _ctx: &PluginContext) -> Result<(), ProtoError> {
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult;

    async fn on_notify(&self, _ctx: &PluginContext, _event: &str, _data: Value) {}

    /// 宿主热更新插件配置后调用（可选）：用于重新登记定时任务等。
    async fn on_config_changed(&self, _ctx: &PluginContext, _config: Value) {}

    /// 后台任务进入终态（done/failed/cancelled/expired）后的收尾回调。
    ///
    /// 宿主以同一会话范围、但不再绑定 job_id 的短时 token 调用，参数是任务的精简快照
    /// （id/job_id/kind/status/platform/login_id/channel_id/group_id/trigger_message_id）。
    /// 用于撤销任务运行期间的临时状态（例如 oai 的「正在处理」表情）。宿主会等本回调返回后
    /// 才回收正在排空的旧 worker；默认空实现。
    async fn on_job_finished(&self, _ctx: &PluginContext, _job: Value) {}
    /// 后台任务（宿主已明确接收并持久化）；返回 { "ok": true, "result": ... } 或错误。
    async fn on_job(&self, _ctx: &PluginContext, _job: JobEnvelope) -> Result<Value, ProtoError> {
        Err(ProtoError::new(
            "unsupported",
            "background jobs not supported",
        ))
    }

    async fn on_panel_action(
        &self,
        _ctx: &PluginContext,
        _panel: &str,
        _action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Err(ProtoError::new(
            "unsupported",
            "panel actions not supported",
        ))
    }

    async fn on_panel_view(
        &self,
        _ctx: &PluginContext,
        _panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Ok(serde_json::json!({}))
    }

    async fn on_service(
        &self,
        _ctx: &PluginContext,
        service: &str,
        method: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Err(ProtoError::new(
            "unsupported",
            format!("service {service}.{method} not supported"),
        ))
    }
}

#[cfg(test)]
mod prefix_tests {
    use super::*;

    #[test]
    fn strip_command_prefix_handles_multiple_and_fullwidth() {
        let prefixes = vec!["!".to_string(), "#".to_string()];
        assert_eq!(
            strip_command_prefix("!本群今日发言排行榜", &prefixes),
            Some("本群今日发言排行榜")
        );
        assert_eq!(
            strip_command_prefix("！今日词云", &prefixes),
            Some("今日词云")
        );
        assert_eq!(
            strip_command_prefix("# 本群近7天发言走势", &prefixes),
            Some("本群近7天发言走势")
        );
        assert_eq!(
            strip_command_prefix("@知微 !今日词云", &prefixes),
            Some("今日词云")
        );
        assert_eq!(
            strip_command_prefix("@知微 @小助手 ！今日词云", &prefixes),
            Some("今日词云")
        );
        assert_eq!(strip_command_prefix("本群今日发言排行榜", &prefixes), None);
        assert_eq!(strip_command_prefix("今日词云", &[]), None);
        assert!(has_command_prefix("  !词云", &prefixes));
        assert!(has_command_prefix("@知微 !词云", &prefixes));
    }
}
