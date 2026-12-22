//! 搭话的模型账本。
//!
//! 判定、复盘、学习都是无人触发的按次调用，省没省钱不能靠感觉。这里把接口回的
//! `usage` 统一记成一份：缓存命中、未命中、输出（含推理）分开算，落盘到
//! `data/ambient/usage.json`。价格按 DeepSeek 官方 Flash 的公开价估算，
//! 只用来比较优化前后，不当作账单；换供应商时数字仍是同一把尺子。
//!
//! 写盘由 [`super::flush_windows`] 每分钟顺手做一次：判定很密，不能每调一次
//! 模型就写一遍闪存。

use rig_core::completion::Usage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// DeepSeek Flash 官方价（元 / 百万 token，空闲时段）。高峰翻倍。
const CACHE_HIT: f64 = 0.02;
const CACHE_MISS: f64 = 1.0;
const OUTPUT: f64 = 4.0;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Totals {
    pub calls: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub reasoning: u64,
    /// 估算花费（元）。
    pub cost: f64,
}

impl Totals {
    fn add(&mut self, usage: &Usage, peak: bool) {
        self.calls += 1;
        let input = usage.input_tokens.unwrap_or(0);
        let cached = usage.cached_input_tokens.unwrap_or(0).min(input);
        self.input += input;
        self.cached += cached;
        self.output += usage.output_tokens.unwrap_or(0);
        self.reasoning += usage.reasoning_tokens.unwrap_or(0);
        let miss = input.saturating_sub(cached);
        let factor = if peak { 2.0 } else { 1.0 };
        self.cost += (cached as f64 * CACHE_HIT
            + miss as f64 * CACHE_MISS
            + self_saturated_output(usage) * OUTPUT)
            / 1_000_000.0
            * factor;
    }

    /// 一条能直接读的账。
    pub(crate) fn line(&self) -> String {
        format!(
            "{} 次、输入 {}（缓存 {}）、输出 {}（推理 {}）、约 ¥{:.4}",
            self.calls, self.input, self.cached, self.output, self.reasoning, self.cost
        )
    }
}

/// 输出只算一次；`add` 里不能重复加累计值。
fn self_saturated_output(usage: &Usage) -> f64 {
    usage.output_tokens.unwrap_or(0) as f64
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Ledger {
    date: String,
    total: Totals,
    kinds: BTreeMap<String, Totals>,
    saved_at: i64,
    /// 上次落盘时已经记下的调用数：没有新调用就不重复写盘。
    written: u64,
}

impl Ledger {
    fn roll(&mut self, today: &str) {
        if self.date != today {
            self.date = today.to_string();
            self.total = Totals::default();
            self.kinds.clear();
            self.written = 0;
        }
    }
}

fn ledger() -> &'static Mutex<Ledger> {
    static LEDGER: OnceLock<Mutex<Ledger>> = OnceLock::new();
    LEDGER.get_or_init(|| Mutex::new(Ledger::default()))
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// 记一次调用。`kind` 用固定的几个词：gate-fast / gate-deep / reply / reflect / learn。
pub(crate) fn record(kind: &str, model: &str, usage: &Usage, peak: bool) {
    if !usage.is_reported() {
        return;
    }
    let (total, one) = {
        let mut guard = ledger().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let today = today();
        guard.roll(&today);
        guard.total.add(usage, peak);
        let total = guard.total.clone();
        let one = guard.kinds.entry(kind.to_string()).or_default();
        one.add(usage, peak);
        (total, one.clone())
    };
    // 判定很密，逐条写进 info 会把真正的群聊日志淹掉；其余几项本来就稀。
    if kind == "gate-fast" {
        crate::debug!(
            target: "Plugin/Ambient/Cost",
            "{kind} {model}：{}；今日累计 {}",
            one.line(),
            total.line()
        );
    } else {
        crate::info!(
            target: "Plugin/Ambient/Cost",
            "{kind} {model}：{}；今日累计 {}",
            one.line(),
            total.line()
        );
    }
    // 每 20 次给一行不随 debug 开关消失的日账，方便直接 grep 优化前后的曲线。
    if total.calls.is_multiple_of(20) {
        crate::info!(
            target: "Plugin/Ambient/Cost",
            "今日搭话账：{}",
            total.line()
        );
    }
}

/// 启动时接回今天的账本。
///
/// 只接同一天的：换了日期就从头记，跟上一次进程的日账没有关系。不接的话，
/// 每次重启都会把「今日已花」清零，预算兜底形同虚设，日账也只剩最后一段。
pub(crate) async fn load(base: &Path) {
    let Ok(raw) = tokio::fs::read_to_string(base.join("usage.json")).await else {
        return;
    };
    let Ok(mut saved) = serde_json::from_str::<Ledger>(&raw) else {
        crate::warn!(target: "Plugin/Ambient/Cost", "用量账本读不出来，从零开始");
        return;
    };
    saved.roll(&today());
    // 上次进程写下的那份已经落盘；这次有新增才再写。
    saved.written = saved.total.calls;
    let mut guard = ledger().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = saved;
}

/// 今天到目前为止的合计，给日志与报表用。
pub(crate) fn today_total() -> Totals {
    let mut guard = ledger().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let today = today();
    guard.roll(&today);
    guard.total.clone()
}

/// 估算的今日花费（元）。
pub(crate) fn today_cost() -> f64 {
    today_total().cost
}

/// 把账本写出去。只在与上次不同的日期或调用次数增加时写。
pub(crate) async fn flush(base: &Path) {
    let (json, _calls) = {
        let mut guard = ledger().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let today = today();
        guard.roll(&today);
        if guard.total.calls == 0 || guard.total.calls == guard.written {
            return;
        }
        guard.written = guard.total.calls;
        guard.saved_at = chrono::Local::now().timestamp();
        (serde_json::to_vec_pretty(&*guard).ok(), guard.total.calls)
    };
    if let Some(json) = json
        && let Err(error) =
            crate::storage::write_atomic_private_async(base.join("usage.json"), json).await
    {
        crate::warn!(target: "Plugin/Ambient/Cost", "写入用量账本失败：{error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: u64, cached: u64, output: u64, reasoning: u64) -> Usage {
        let mut usage = Usage::new();
        usage.input_tokens = Some(input);
        usage.cached_input_tokens = Some(cached);
        usage.output_tokens = Some(output);
        usage.reasoning_tokens = Some(reasoning);
        usage
    }

    #[test]
    fn cached_input_is_priced_like_the_provider_prices_it() {
        let mut totals = Totals::default();
        totals.add(&usage(1_000_000, 500_000, 100_000, 0), false);
        // 50 万未命中 × 1 元 + 50 万命中 × 0.02 元 + 10 万输出 × 4 元。
        assert!((totals.cost - 0.91).abs() < 1e-9);
        assert_eq!(totals.calls, 1);
        assert_eq!(totals.input, 1_000_000);
        assert_eq!(totals.cached, 500_000);
    }

    #[test]
    fn peak_doubles_the_estimate() {
        let mut off = Totals::default();
        off.add(&usage(1_000_000, 0, 0, 0), false);
        let mut peak = Totals::default();
        peak.add(&usage(1_000_000, 0, 0, 0), true);
        assert!((peak.cost - off.cost * 2.0).abs() < 1e-9);
    }
}
