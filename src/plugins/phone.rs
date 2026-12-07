//! 本机 Android 通知：借 Termux:API 的 `termux-notification` 把一句话放进通知栏。
//!
//! 不经过任何聊天连接，群聊掉线也照发。同一个 `id` 的通知互相替换，所以反复更新的
//! 状态（直播间、最新一批单子）只会在通知栏留一条，不会堆成一串。

use crate::plugins::PluginError;
use std::time::Duration;

/// 发一条通知；`id` 相同的会替换上一条。
/// Termux:API 没装或没许可时返回一句能照着做的说明。
pub async fn notify(id: &str, title: &str, content: &str) -> Result<(), PluginError> {
    let mut command = tokio::process::Command::new("termux-notification");
    command
        .args(["--id", id, "--title", title, "--content", content])
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(4), command.output())
        .await
        .map_err(|_| "Termux:API 没有响应，请确认已安装同源的 Termux:API 应用并允许通知")?
        .map_err(|error| {
            format!("无法运行 termux-notification（请先 pkg install termux-api）：{error}")
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() || !stdout.trim().is_empty() || !stderr.trim().is_empty() {
        return Err(format!(
            "Termux 通知失败（{}）：{} {}",
            output.status,
            stdout.trim(),
            stderr.trim()
        )
        .into());
    }
    Ok(())
}
