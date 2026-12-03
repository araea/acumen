//! 天气：他所在的城市此刻是什么天。
//!
//! 走 Open-Meteo（不要密钥、不要钱），半小时刷一次；刷不到就按月份与钟点编一个
//! 像样的出来——宁可天气大致对，也不能因为网断了整段没有天气。
//!
//! 天气进三处：提示词里那一句「外面 12°C 小雨」（他会抱怨、会带着伞、会因为晴天
//! 多出门走走）、心情（晴天 +、连阴雨 −）、日程（下雨不骑车、天热点奶茶）。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Weather {
    /// 上次刷新的时刻（Unix 秒）。
    pub at: i64,
    pub temp: f32,
    pub feels: f32,
    /// 相对湿度 0–100。
    pub humidity: u8,
    /// WMO 天气码。
    pub code: u8,
    /// 风速 km/h。
    pub wind: f32,
    /// 降水量 mm。
    pub rain: f32,
    pub high: f32,
    pub low: f32,
    /// 降水概率 0–100。
    pub pop: u8,
    pub city: String,
    /// 是不是编的。
    pub synthetic: bool,
}

impl Weather {
    pub(crate) fn rainy(&self) -> bool {
        matches!(self.code, 51..=67 | 80..=82 | 95..=99) || self.rain >= 0.2
    }

    pub(crate) fn sunny(&self) -> bool {
        self.code <= 1 && self.temp >= 14.0
    }

    pub(crate) fn text(&self) -> &'static str {
        match self.code {
            0 => "晴",
            1 => "基本晴",
            2 => "多云",
            3 => "阴",
            45 | 48 => "雾",
            51..=57 => "毛毛雨",
            61..=65 => "雨",
            66 | 67 => "冻雨",
            71..=77 => "雪",
            80..=82 => "阵雨",
            85 | 86 => "阵雪",
            95..=99 => "雷阵雨",
            _ => "说不上",
        }
    }

    /// 心情上的那一下，−0.15 … +0.15。
    pub(crate) fn valence(&self) -> f32 {
        let mut value = 0.0;
        if self.sunny() {
            value += 0.12;
        }
        if self.code == 3 {
            value -= 0.05;
        }
        if self.rainy() {
            value -= 0.08;
        }
        if self.temp >= 34.0 || self.feels <= -2.0 {
            value -= 0.1;
        }
        if self.humidity >= 90 && self.temp >= 26.0 {
            value -= 0.05;
        }
        value
    }

    pub(crate) fn sunshine(&self) -> f32 {
        if self.sunny() {
            1.0
        } else if self.code <= 2 {
            0.6
        } else if self.code == 3 {
            0.25
        } else {
            0.0
        }
    }

    /// 一句话：「12°C 小雨，体感 9°C，空气潮，有点风」。
    pub(crate) fn describe(&self) -> String {
        let mut parts = vec![format!("{}° {}", self.temp.round() as i32, self.text())];
        if (self.feels - self.temp).abs() >= 3.0 {
            parts.push(format!("体感 {}°", self.feels.round() as i32));
        }
        if self.humidity >= 85 {
            parts.push("空气潮".to_string());
        } else if self.humidity <= 30 {
            parts.push("干".to_string());
        }
        if self.wind >= 25.0 {
            parts.push("风大".to_string());
        } else if self.wind >= 12.0 {
            parts.push("有点风".to_string());
        }
        if self.pop >= 60 && !self.rainy() {
            parts.push("说不定要下".to_string());
        }
        let city = self.city.trim();
        if city.is_empty() {
            parts.join("，")
        } else {
            format!("{} {}", city, parts.join("，"))
        }
    }

    /// 刷一次 Open-Meteo。失败就编一个。
    pub(crate) async fn fetch(city: &str, latitude: f32, longitude: f32, now: i64) -> Weather {
        let url = format!(
            "https://api.open-meteo.com/v1/forecast?latitude={latitude}&longitude={longitude}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m,precipitation&daily=temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=1"
        );
        let fetched = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            let response = crate::http::get(&url).await.ok()?;
            response.json::<serde_json::Value>().await.ok()
        })
        .await
        .unwrap_or(None);
        let Some(value) = fetched else {
            let mut fallback = synthetic(now);
            fallback.city = city.to_string();
            return fallback;
        };
        let current = |key: &str| value["current"][key].as_f64().map(|n| n as f32);
        let daily = |key: &str| value["daily"][key][0].as_f64().map(|n| n as f32);
        Weather {
            at: now,
            temp: current("temperature_2m").unwrap_or(20.0),
            feels: current("apparent_temperature").unwrap_or(20.0),
            humidity: current("relative_humidity_2m").unwrap_or(60.0) as u8,
            code: current("weather_code").unwrap_or(3.0) as u8,
            wind: current("wind_speed_10m").unwrap_or(8.0),
            rain: current("precipitation").unwrap_or(0.0),
            high: daily("temperature_2m_max").unwrap_or(24.0),
            low: daily("temperature_2m_min").unwrap_or(16.0),
            pop: daily("precipitation_probability_max").unwrap_or(20.0) as u8,
            city: city.to_string(),
            synthetic: false,
        }
    }
}

/// 编一个像样的：按月份定基准温度，按钟点做日变化，随机挑个天。
pub(crate) fn synthetic(now: i64) -> Weather {
    use chrono::{Datelike as _, TimeZone as _, Timelike as _};
    let time = chrono::Local
        .timestamp_opt(now, 0)
        .single()
        .unwrap_or_else(chrono::Local::now);
    let month = time.month() as f32;
    let hour = time.hour() as f32;
    let season = 16.0 - 14.0 * ((month - 7.5) * std::f32::consts::TAU / 12.0).cos();
    let diurnal = -4.0 + 8.0 * (-((hour - 14.0).powi(2)) / 30.0).exp();
    let temp = season + diurnal + super::between(-2.0, 2.0);
    let roll = super::roll();
    let (code, humidity, rain) = if roll < 0.38 {
        (0u8, 55u8, 0.0)
    } else if roll < 0.62 {
        (2, 65, 0.0)
    } else if roll < 0.78 {
        (3, 78, 0.0)
    } else if roll < 0.94 {
        (61, 88, super::between(0.2, 4.0))
    } else {
        (95, 85, super::between(1.0, 8.0))
    };
    Weather {
        at: now,
        temp,
        feels: temp - 1.5,
        humidity,
        code,
        wind: super::between(2.0, 22.0),
        rain,
        high: season + 4.0,
        low: season - 5.0,
        pop: if rain > 0.0 { 80 } else { 15 },
        city: String::new(),
        synthetic: true,
    }
}
