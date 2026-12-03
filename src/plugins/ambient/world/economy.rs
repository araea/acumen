//! 钱包：钱从哪来、往哪去、紧不紧。
//!
//! 每月十号发工资，一号交房租，五号交水电；每一顿饭、每一杯奶茶都从这里扣。
//! 余额越少，皮质醇越高（见 [`super::endo`]），心情越往下压；月底空了会真的发慌。
//! 心情差到一定程度、人又闲着的时候，会手滑下单一笔「零售疗法」——当下爽一下，
//! 第二天有点后悔。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Wallet {
    /// 现在有多少。
    pub balance: i32,
    pub salary: i32,
    pub rent: i32,
    pub bills: i32,
    /// 几号发工资。
    pub payday: u8,
    /// 今天花了多少。
    pub spent_today: i32,
    /// 这个月花了多少。
    pub spent_month: i32,
    pub day: String,
    /// 上一次手滑是哪天（一天最多一回）。
    pub last_impulse: String,
}

impl Default for Wallet {
    fn default() -> Self {
        Self {
            balance: 3_200,
            salary: 8_500,
            rent: 1_800,
            bills: 220,
            payday: 10,
            spent_today: 0,
            spent_month: 0,
            day: String::new(),
            last_impulse: String::new(),
        }
    }
}

impl Wallet {
    /// 换了一天：看看今天是不是发工资、交房租、交水电。返回要不要写进经历。
    pub(crate) fn new_day(&mut self, date: &str, day: u32) -> Vec<(String, i32)> {
        if self.day == date {
            return Vec::new();
        }
        self.day = date.to_string();
        self.spent_today = 0;
        let mut out = Vec::new();
        if day == u32::from(self.payday) {
            self.balance += self.salary;
            out.push((format!("发工资了，{}", self.salary), self.salary));
        }
        if day == 1 {
            self.balance -= self.rent;
            out.push((format!("交了房租 {}", self.rent), -self.rent));
        }
        if day == 5 {
            self.balance -= self.bills;
            out.push((format!("交了水电煤 {}", self.bills), -self.bills));
        }
        out
    }

    pub(crate) fn spend(&mut self, amount: i32) {
        self.balance -= amount;
        self.spent_today += amount;
        self.spent_month += amount;
    }

    pub(crate) fn earn(&mut self, amount: i32) {
        self.balance += amount;
    }

    /// 钱包有多紧，0–1。
    pub(crate) fn worry(&self) -> f32 {
        match self.balance {
            b if b < 0 => 1.0,
            b if b < 400 => 0.8,
            b if b < 1_200 => 0.45,
            b if b < 2_500 => 0.2,
            _ => 0.0,
        }
    }

    /// 一句话：这个月手里还宽裕不宽裕。
    pub(crate) fn describe(&self) -> String {
        let mood = match self.worry() {
            w if w >= 0.8 => "见底了，心里发慌",
            w if w >= 0.45 => "有点紧",
            w if w >= 0.2 => "还凑合",
            _ => "宽裕",
        };
        format!(
            "卡里还剩 {}，这个月花出去 {}，{}",
            self.balance, self.spent_month, mood
        )
    }
}
