//! 按 DeepSeek 的计价时段决定这会儿值不值得开口。
//!
//! DeepSeek 官方接口把「北京时间周一至周五 9:00–12:00、14:00–18:00」定为高峰，
//! 其余时间——午休、傍晚、整夜、整个周末——都是空闲时段，价格是高峰的一半。
//!
//! 搭话是这个 bot 里唯一一个无人触发、跟着群消息频率自动跑的付费功能，所以它
//! 也是最值得挑时段的那个：把它压回空闲时段，账单直接对折，而群里最热闹的晚上
//! 本来就落在空闲时段里，几乎不损失什么。高峰时段有三种做法：彻底不出声、
//! 睡着（不跟着消息频率一直判定，只隔一段时间看一眼，被点名或搭话指令则立刻
//! 醒一次），或者换一家全天同价的便宜模型照常跑（见 [`Mode::Swap`]）。
//!
//! 睡着时的自主接话由两条本地闸门控住成本：`doze_gate_seconds` 限制主动判定的
//! 频率（判定是最频繁的那次调用），`doze_reply_limit` 给真正花钱的开口一个每小时
//! 硬上限。两条都只读内存里的时间戳，不产生费用。
//!
//! 时段写在配置里而不是写死：定价规则会变，改一行配置比改一次编译便宜。
//!
//! 峰谷价是 DeepSeek 一家的事，所以这一层只对走 DeepSeek 接口的模型生效
//! （见 [`billed_by_peak`]）：换成全天一个价的供应商，时段管理直接让路，
//! 配置留着不改，换回 DeepSeek 那天立刻又是原来那套作息。
//!
//! 替补模型那条路（`model`）：换一家就没有高峰这回事，账单不再翻倍。成本既已
//! 压下来，最省事的做法是 `mode = "swap"`——节奏、联网、看图、绘图都跟平时一样，
//! 只是高峰这几段换成替补；想更保守就仍用 `mode = "sleep"`（睡着，连上下文一起
//! 省），或 `mode = "pause"` 整段不出声。`model` 留空则以上都不发生，沿主模型。
//! 替补默认只接手判定（`swap_reply = false`）：判定量大、在后台，发言少而有人在等。

use serde::{Deserialize, Serialize};
use std::time::Duration;

use super::LOG_TARGET;

/// DeepSeek 在 `[oai.providers]` 里的供应商名。
const DEEPSEEK: &str = "deepseek";

/// 这个模型走的是不是 DeepSeek 官方那条分峰谷价的接口。
///
/// 按供应商前缀认，不认别名：配置里写成 `另一名字/…` 指的是另一个接口，
/// 那家怎么计价代码不知道，宁可当它全天一个价。
pub(crate) fn billed_by_peak(model: &str) -> bool {
    crate::plugins::oai::utils::split_provider(model)
        .0
        .is_some_and(|provider| provider.eq_ignore_ascii_case(DEEPSEEK))
}

/// 高峰时段的行为。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    /// 不理会时段，照常（高峰也用主模型）。
    Normal,
    /// 照常跑，只是高峰这几段把模型换成 `model` 的替补。成本已经压下来了，
    /// 就不必再靠睡或不说话来省；节奏、联网、看图、绘图都跟平时一样。
    Swap,
    /// 睡着：不跟着消息频率一直判定，只按 `doze_gate_seconds` 偶尔看一眼；
    /// 被 @ / 引用 / 戳一戳时立刻醒一次，且用最省的上下文。
    Sleep,
    /// 停用：高峰时段一句话都不说。
    Pause,
}

/// 这会儿该以什么姿态待着。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stance {
    /// 空闲时段（或关掉了时段管理）：照常。
    Awake,
    /// 高峰时段，照常节奏，只是模型换成替补。
    Swapped,
    /// 高峰时段，睡着：偶尔主动接一句，被点名时立刻回应。
    Dozing,
    /// 高峰时段，停用。
    Asleep,
}

impl Stance {
    /// 这一次调用是否按高峰价计。`Swapped` 用的是别家的模型，价格未必翻倍；
    /// 账本只是同一把尺子，按「高峰时段」记，方便和空闲日子对照。
    pub(crate) fn is_peak(self) -> bool {
        !matches!(self, Stance::Awake)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PeakConfig {
    /// 高峰时段怎么办。
    pub mode: Mode,
    /// 高峰时段，`HH:MM-HH:MM`，按北京时间，可跨零点；空列表等于没有高峰。
    pub windows: Vec<String>,
    /// 算作高峰的星期几，1=周一 … 7=周日；空列表等于每天都算。
    pub weekdays: Vec<u8>,
    /// 中国法定节假日，`YYYY-MM-DD` 或 `YYYY-MM-DD..YYYY-MM-DD`（含两端），按北京时间。
    ///
    /// DeepSeek 的规则是「周一至周五（**不含**中国法定节假日）」才是高峰，节假日全天与周末一样
    /// 是空闲时段。只看星期几的话，国庆那几天会被当成高峰：2026-10-02（周五，国庆第二天）
    /// 它就按高峰换上了替补模型。调休的周末上班日不用写——周末本来就不是高峰。
    /// 国务院每年十一月公布下一年的安排，到时候照抄进来；列表非空却没有今年的条目时，
    /// 启动后第一次判断时段会在日志里提醒一次。空列表等于不排除任何日子。
    pub holidays: Vec<String>,
    /// 高峰时段顶上来的模型（`供应商/模型`）。峰谷价把 DeepSeek 的高峰抬成一倍，
    /// 与其为这两段多付一倍，不如把它们交给一家全天同价的便宜模型：`mode = "swap"`
    /// 就照常跑、只换这一个模型，`mode = "sleep"` 则连上下文一起省着来。
    /// 空字符串（默认）表示不换，仍用 `gate_model` / `reply_model`。
    pub model: String,
    /// 高峰时段发言模型也换成 `model`（默认不换，只换判定）。
    ///
    /// 判定是量最大的调用（一个晚上几百次）又在后台，慢一点没人看得见，换成便宜模型最划算；
    /// 发言一天只有几十次、有人在等，省不了几个钱，却最怕慢——2026-10-02 对着日志量过，替补
    /// 模型 mimo 判定中位 14 秒（DeepSeek 4 秒）、发言中位 52 秒（DeepSeek 12 秒），发言
    /// 11 次里有 2 次耗满整轮预算，其中一次是有人 @ 它。要把发言也交给替补就写 `true`。
    pub swap_reply: bool,
    /// 睡着时两次主动判定之间的最短间隔（秒）。高峰价格翻倍，但群里该接的话
    /// 隔一会儿看一眼仍接得住；这个间隔把「跟着消息频率一直在判定」压成
    /// 「隔一段时间看一眼」。写 0 表示完全睡着，只有被点名才醒（旧行为）；
    /// 其余夹到 30 秒起步，免得写成 1 秒又把账单拉回高峰水平。
    pub doze_gate_seconds: u64,
    /// 睡着时每小时最多主动开口几次，不含被点名与搭话指令。判定便宜、开口贵，
    /// 这条给高峰时段的自主发言一个硬上限。写 0 表示不额外限制。
    pub doze_reply_limit: usize,
}

impl Default for PeakConfig {
    fn default() -> Self {
        Self {
            mode: Mode::Sleep,
            windows: vec!["09:00-12:00".to_string(), "14:00-18:00".to_string()],
            weekdays: vec![1, 2, 3, 4, 5],
            // 国务院办公厅《关于 2026 年部分节假日安排的通知》（2025-11-04）与
            // 《关于 2027 年部分节假日安排的通知》（国办发明电〔2026〕10 号，2026-11-05）。
            holidays: [
                "2026-01-01..2026-01-03",
                "2026-02-15..2026-02-23",
                "2026-04-04..2026-04-06",
                "2026-05-01..2026-05-05",
                "2026-06-19..2026-06-21",
                "2026-09-25..2026-09-27",
                "2026-10-01..2026-10-07",
                "2027-01-01..2027-01-03",
                "2027-02-05..2027-02-13",
                "2027-04-03..2027-04-05",
                "2027-05-01..2027-05-05",
                "2027-06-09",
                "2027-09-15",
                "2027-10-01..2027-10-07",
            ]
            .map(str::to_string)
            .to_vec(),
            model: String::new(),
            swap_reply: false,
            doze_gate_seconds: 0,
            doze_reply_limit: 2,
        }
    }
}

/// `HH:MM-HH:MM` → 一天中的起止分钟数。写坏的时段当作不存在，不去猜它想表达什么。
fn parse_window(window: &str) -> Option<(u32, u32)> {
    let (start, end) = window.split_once('-')?;
    Some((parse_clock(start)?, parse_clock(end)?))
}

fn parse_clock(clock: &str) -> Option<u32> {
    use chrono::Timelike;
    let time = crate::clock::parse_clock(clock)?;
    Some(time.hour() * 60 + time.minute())
}

/// `YYYY-MM-DD` 或 `YYYY-MM-DD..YYYY-MM-DD` → 起止日期（含两端）。写坏的当作不存在。
fn parse_holiday(entry: &str) -> Option<(chrono::NaiveDate, chrono::NaiveDate)> {
    let date = |text: &str| chrono::NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").ok();
    match entry.split_once("..") {
        Some((from, to)) => Some((date(from)?, date(to)?)),
        None => date(entry).map(|day| (day, day)),
    }
}

/// 节假日表里没有今年的条目时只提醒一次（按年记）：表过期了，节假日会被悄悄当成高峰。
fn warn_if_stale(holidays: &[String], year: i32) {
    use chrono::Datelike as _;
    use std::sync::atomic::{AtomicI32, Ordering};
    static WARNED: AtomicI32 = AtomicI32::new(0);
    if holidays.is_empty()
        || holidays
            .iter()
            .filter_map(|entry| parse_holiday(entry))
            .any(|(from, to)| from.year() == year || to.year() == year)
        || WARNED.swap(year, Ordering::Relaxed) == year
    {
        return;
    }
    warn!(
        target: LOG_TARGET,
        "[ambient.peak].holidays 里没有 {year} 年的法定节假日：节假日会被当成高峰（国务院每年十一月公布下一年的安排，照抄进来）"
    );
}

impl PeakConfig {
    /// 这一天是不是（表里写的）法定节假日。
    fn is_holiday(&self, day: chrono::NaiveDate) -> bool {
        self.holidays
            .iter()
            .filter_map(|entry| parse_holiday(entry))
            .any(|(from, to)| from <= day && day <= to)
    }

    /// 这个时刻算不算高峰。跨零点的时段按当时那一刻的星期几与日期判断；
    /// 法定节假日全天不是高峰。
    pub(crate) fn is_peak_at<Tz: chrono::TimeZone>(&self, at: chrono::DateTime<Tz>) -> bool {
        use chrono::{Datelike as _, Timelike as _};
        let at = at.with_timezone(&crate::clock::beijing());
        let weekday = at.weekday().number_from_monday() as u8;
        if !self.weekdays.is_empty() && !self.weekdays.contains(&weekday) {
            return false;
        }
        warn_if_stale(&self.holidays, at.year());
        if self.is_holiday(at.date_naive()) {
            return false;
        }
        let minutes = at.hour() * 60 + at.minute();
        self.windows
            .iter()
            .filter_map(|window| parse_window(window))
            .any(|(start, end)| {
                if start <= end {
                    minutes >= start && minutes < end
                } else {
                    minutes >= start || minutes < end
                }
            })
    }

    pub(crate) fn stance_at<Tz: chrono::TimeZone>(&self, at: chrono::DateTime<Tz>) -> Stance {
        if !self.is_peak_at(at) {
            return Stance::Awake;
        }
        match self.mode {
            Mode::Normal => Stance::Awake,
            Mode::Swap => Stance::Swapped,
            Mode::Sleep => Stance::Dozing,
            Mode::Pause => Stance::Asleep,
        }
    }

    /// 高峰时段这一轮实际用哪个模型：配了替补就用它，没配（空字符串）沿用主模型。
    pub(crate) fn model_or<'a>(&'a self, primary: &'a str) -> &'a str {
        let substitution = self.model.trim();
        if substitution.is_empty() {
            primary
        } else {
            substitution
        }
    }

    /// 睡着时两次主动判定之间要隔多久。写 0 关闭自主判定；其余夹到 30 秒起步，
    /// 免得配置写成 1 秒又把判定频率拉回空闲时段的样子。
    pub(crate) fn doze_gate(&self) -> Duration {
        if self.doze_gate_seconds == 0 {
            Duration::ZERO
        } else {
            Duration::from_secs(self.doze_gate_seconds.clamp(30, 3_600))
        }
    }

    /// 这一小时还能不能再自主开一次口。
    pub(crate) fn doze_allows_reply(&self, spoken_last_hour: usize) -> bool {
        self.doze_reply_limit == 0 || spoken_last_hour < self.doze_reply_limit
    }
}
