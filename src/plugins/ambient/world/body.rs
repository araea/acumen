//! 身体：这个人有多高多重、多大，饿了渴了憋了困了，身上带着什么病。
//!
//! 一个「真实存在的人」先得有一副身体。这里给他人头一份档案（身高、体重、年龄、
//! 性格底色、几个体质上的 predisposition）和一套会随时间走的生理量：饿、渴、
//! 尿意、便意、眼酸、血液里的咖啡因、欠了多少觉、今天吃了多少热量。每一项都在
//! 按分钟往上爬，爬过线就变成「难受」，难受会压低心情、抬高开口门槛、让打字变慢。
//!
//! 病也是身体的事：感冒、发烧、肠胃炎、偏头痛、颈椎 flare、甲状腺——每一样有
//! 每天的发病率（按 `drama` 倍率放缩，为了好玩）、病程和恢复速度；聊得开心、睡得
//! 足、有人陪着，恢复得就快（见 [`Body::step`] 的 `support`）。

use chrono::{Datelike as _, NaiveDate};
use serde::{Deserialize, Serialize};

use super::schedule::Block;

/// 性格底色：大五人格，0–1。它们定的是「平时」的样子；激素与状态在它上下起伏。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Traits {
    pub openness: f32,
    pub conscientiousness: f32,
    pub extraversion: f32,
    pub agreeableness: f32,
    pub neuroticism: f32,
}

impl Default for Traits {
    fn default() -> Self {
        Self {
            openness: 0.62,
            conscientiousness: 0.48,
            extraversion: 0.52,
            agreeableness: 0.55,
            neuroticism: 0.47,
        }
    }
}

/// 一份人头档案。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Profile {
    pub sex: String,
    pub birth_year: i32,
    pub birth_month: u32,
    pub birth_day: u32,
    pub height_cm: f32,
    pub job: String,
    pub traits: Traits,
    /// 平时喝不喝咖啡/奶茶（0–1）。
    pub coffee: f32,
    /// 一周锻炼的劲头（0–1）。
    pub exercise: f32,
    /// 偏头痛的底子（0–1）。
    pub migraine: f32,
    /// 过敏性鼻炎的底子（0–1）。
    pub allergy: f32,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            sex: "male".into(),
            birth_year: 2000,
            birth_month: 6,
            birth_day: 14,
            height_cm: 174.0,
            job: "上班族，坐办公室，双休".into(),
            traits: Traits::default(),
            coffee: 0.6,
            exercise: 0.35,
            migraine: 0.5,
            allergy: 0.3,
        }
    }
}

impl Profile {
    pub(crate) fn age(&self, today: NaiveDate) -> u8 {
        let mut age = today.year() - self.birth_year;
        if (today.month(), today.day()) < (self.birth_month, self.birth_day) {
            age -= 1;
        }
        age.max(0) as u8
    }

    pub(crate) fn female(&self) -> bool {
        self.sex.eq_ignore_ascii_case("female")
    }
}

/// 身上带着的一个病。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Condition {
    pub kind: String,
    pub name: String,
    pub since: i64,
    /// 病程走到哪了，0–1；到 1 就好了。
    pub progress: f32,
    /// 这一场大约几天。
    pub days: f32,
    /// 对人的影响多重，0–1。
    pub severity: f32,
    pub symptoms: Vec<String>,
    /// 已经买过药 / 看过医生 / 在做心理咨询：好得更快。
    pub medicated: bool,
}

impl Condition {
    /// 一句话：什么病、第几天、什么感觉。
    pub(crate) fn describe(&self, now: i64) -> String {
        let days = (now - self.since).max(0) as f32 / 86_400.0;
        let stage = if self.progress < 0.25 {
            "刚起头"
        } else if self.progress >= 0.7 {
            "快好了"
        } else {
            ""
        };
        let nth = if days < 1.0 {
            "今天刚开始".to_string()
        } else {
            format!("第 {} 天", days.floor() as i32 + 1)
        };
        let symptoms = self.symptoms.join("、");
        let mut text = format!("{}（{}，{}", self.name, nth, symptoms);
        if !stage.is_empty() {
            text.push_str(&format!("，{stage}"));
        }
        text.push(')');
        text
    }
}

/// 病谱：一样病的底细。
pub(crate) struct Ailment {
    pub key: &'static str,
    pub name: &'static str,
    pub days: (f32, f32),
    pub severity: f32,
    /// 每天的底子发病率。
    pub per_day: f32,
    pub symptoms: &'static [&'static str],
}

/// 身体上的病。
pub(crate) const AILMENTS: &[Ailment] = &[
    Ailment {
        key: "cold",
        name: "感冒",
        days: (3.0, 7.0),
        severity: 0.35,
        per_day: 0.022,
        symptoms: &["鼻子塞", "偶尔打喷嚏", "嗓子有点疼"],
    },
    Ailment {
        key: "flu",
        name: "发烧",
        days: (2.0, 5.0),
        severity: 0.7,
        per_day: 0.005,
        symptoms: &["浑身发烫", "酸得没劲", "脑子晕乎乎"],
    },
    Ailment {
        key: "gastro",
        name: "急性肠胃炎",
        days: (1.0, 3.0),
        severity: 0.6,
        per_day: 0.011,
        symptoms: &["胃里翻", "一阵阵地绞着疼", "老往厕所跑"],
    },
    Ailment {
        key: "migraine",
        name: "偏头痛",
        days: (0.5, 2.0),
        severity: 0.65,
        per_day: 0.012,
        symptoms: &["太阳穴一跳一跳地疼", "看屏幕刺眼", "有点想吐"],
    },
    Ailment {
        key: "allergy",
        name: "过敏性鼻炎",
        days: (1.0, 4.0),
        severity: 0.25,
        per_day: 0.012,
        symptoms: &["鼻子痒", "连着打喷嚏", "眼睛痒"],
    },
    Ailment {
        key: "heat",
        name: "中暑",
        days: (0.5, 1.5),
        severity: 0.5,
        per_day: 0.004,
        symptoms: &["头发晕", "恶心", "没胃口"],
    },
    Ailment {
        key: "sprain",
        name: "脚崴了",
        days: (3.0, 10.0),
        severity: 0.35,
        per_day: 0.002,
        symptoms: &["脚踝一踩就疼", "走路一瘸一拐"],
    },
    Ailment {
        key: "tooth",
        name: "牙疼",
        days: (1.0, 3.0),
        severity: 0.45,
        per_day: 0.003,
        symptoms: &["牙一阵阵地跳着疼", "不敢嚼东西"],
    },
    Ailment {
        key: "neck",
        name: "颈椎病犯了",
        days: (1.0, 3.0),
        severity: 0.3,
        per_day: 0.009,
        symptoms: &["脖子僵", "后脑勺发紧", "肩膀酸"],
    },
    Ailment {
        key: "insomnia",
        name: "失眠",
        days: (1.0, 7.0),
        severity: 0.3,
        per_day: 0.009,
        symptoms: &["躺下睡不着", "脑子停不下来"],
    },
    Ailment {
        key: "hypothyroid",
        name: "甲减",
        days: (45.0, 180.0),
        severity: 0.45,
        per_day: 0.0004,
        symptoms: &["代谢慢了", "人发懒", "怕冷", "体重往上走"],
    },
    Ailment {
        key: "hyperthyroid",
        name: "甲亢",
        days: (45.0, 180.0),
        severity: 0.45,
        per_day: 0.0004,
        symptoms: &["心跳快", "手抖", "吃得多却瘦", "坐不住"],
    },
];

/// 掷中了一个病：键、名字、病程几天、多重、什么感觉。
pub(crate) type Onset = (&'static str, &'static str, (f32, f32), f32, &'static [&'static str]);

/// 按每天的底子发病率掷一次：每样病各掷各的，`extra` 给某样病额外的倍率
/// （淋过雨之后感冒更容易中，春天过敏更容易犯）。
pub(crate) fn roll_ailments(
    list: &[Ailment],
    drama: f32,
    extra: impl Fn(&Ailment) -> f32,
) -> Vec<Onset> {
    let mut caught = Vec::new();
    for ailment in list {
        let odds = ailment.per_day * drama * extra(ailment);
        if super::chance(odds) {
            caught.push((
                ailment.key,
                ailment.name,
                ailment.days,
                ailment.severity,
                ailment.symptoms,
            ));
        }
    }
    caught
}

/// 身体此刻的样子。全部会随时间走，见 [`Body::step`]。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Body {
    /// 0 刚吃饱 … 1 饿得发慌。
    pub hunger: f32,
    pub thirst: f32,
    pub bladder: f32,
    pub bowel: f32,
    /// 欠了多少觉（小时）。
    pub sleep_debt_h: f32,
    /// 血液里的咖啡因，0–1。
    pub caffeine: f32,
    pub eye_strain: f32,
    /// 现在的体重（会在一天一天里慢慢动）。
    pub weight_kg: f32,
    pub calories_today: i32,
    pub steps_today: u32,
    pub last_meal_at: i64,
    pub woke_at: i64,
    pub last_exercise_at: i64,
    /// 淋过几回雨、吹过几回风：第二天感冒更容易中。
    pub chills: u32,
    /// 此刻的综合难受程度，0–1。
    pub discomfort: f32,
    pub conditions: Vec<Condition>,
}

impl Body {
    /// 往前走 `dt` 秒。`support`（0–1）是有没有人陪着、睡得好不好：病好得快不快看它。
    pub(crate) fn step(
        &mut self,
        dt: f32,
        at: i64,
        profile: &Profile,
        block: &Block,
        support: f32,
    ) {
        let hours = dt / 3_600.0;
        if block.sleep {
            self.eye_strain = (self.eye_strain - hours / 3.0).max(0.0);
            self.sleep_debt_h = (self.sleep_debt_h - hours * 1.1).max(0.0);
            self.hunger = (self.hunger + hours / 12.0).min(1.0);
            self.bladder = (self.bladder + hours / 9.0).min(1.0);
        } else {
            // 九个钟头从刚吃饱饿到发慌：午饭到晚饭正好是「有点饿」。
            self.hunger = (self.hunger + hours / 9.0).min(1.0);
            self.thirst = (self.thirst + hours / 7.0).min(1.0);
            self.bladder = (self.bladder + hours / 3.6 * (1.0 + self.caffeine * 0.5)).min(1.0);
            self.eye_strain = (self.eye_strain + hours / 11.0 * (0.4 + block.phone)).min(1.0);
        }
        self.bowel = (self.bowel + hours / 26.0).min(1.0);
        // 能去厕所就去：腾得出手，或者就在家。
        if block.busy < 0.95 || block.place == "家" {
            if self.bladder >= 0.8 {
                self.bladder = 0.05;
            }
            if self.bowel >= 0.85 {
                self.bowel = 0.1;
            }
        }
        // 在公司、在家随手就倒水喝：渴不到哪里去；在路上、在外面才会真渴着。
        if self.thirst >= 0.45 && matches!(block.place.as_str(), "公司" | "家") && block.busy < 0.95 {
            self.thirst = 0.12;
        }
        self.caffeine *= 0.5_f32.powf(dt / (5.0 * 3_600.0));
        let boost = 1.0 + support.clamp(0.0, 1.0) * 0.9;
        self.conditions.retain_mut(|condition| {
            let care = if condition.medicated { 1.6 } else { 1.0 };
            condition.progress += dt / (condition.days * 86_400.0) * boost * care;
            condition.progress < 1.0
        });
        self.discomfort = self.compute_discomfort(profile, at);
    }

    fn compute_discomfort(&self, profile: &Profile, _at: i64) -> f32 {
        let mut points = 0.0;
        points += (self.hunger - 0.7).max(0.0) * 1.0;
        points += (self.thirst - 0.6).max(0.0) * 0.8;
        points += (self.bladder - 0.7).max(0.0) * 1.4;
        points += (self.bowel - 0.7).max(0.0) * 1.2;
        points += (self.sleep_debt_h / 7.0).min(0.6);
        points += (self.eye_strain - 0.8).max(0.0) * 0.5;
        if profile.coffee > 0.4
            && self.caffeine < 0.08
            && (self.woke_at > 0 && at_hour(_at) >= 10 && at_hour(_at) <= 23)
        {
            points += 0.25;
        }
        for condition in &self.conditions {
            points += condition.severity * 0.8;
        }
        points.min(1.0)
    }

    /// 换了一天：体重按昨天的热量结账，计数清零。
    pub(crate) fn new_day(&mut self) {
        let delta = (self.calories_today - 2_400) as f32 / 7_700.0;
        self.weight_kg = (self.weight_kg + delta).max(40.0);
        self.calories_today = 0;
        self.steps_today = 0;
        self.chills = self.chills.saturating_sub(1);
    }

    /// 身体上的感觉，挑说得出嘴的几条。
    pub(crate) fn feelings(&self, profile: &Profile, now: i64) -> Vec<String> {
        let mut out = Vec::new();
        match self.hunger {
            v if v >= 0.85 => out.push("饿得前胸贴后背".to_string()),
            v if v >= 0.6 => out.push("有点饿".to_string()),
            _ => {}
        }
        if self.thirst >= 0.6 {
            out.push("口干".to_string());
        }
        if self.bladder >= 0.85 {
            out.push("憋着尿".to_string());
        } else if self.bladder >= 0.7 {
            out.push("想去趟厕所".to_string());
        }
        if self.bowel >= 0.8 {
            out.push("肚子胀".to_string());
        }
        if self.sleep_debt_h >= 5.0 {
            out.push("欠了好几觉，眼皮沉".to_string());
        } else if self.sleep_debt_h >= 3.0 {
            out.push("没睡够，脑子有点钝".to_string());
        }
        if self.eye_strain >= 0.75 {
            out.push("眼睛酸".to_string());
        }
        if self.caffeine >= 0.6 {
            out.push("咖啡因上头，手有点抖".to_string());
        } else if profile.coffee > 0.4 && self.caffeine < 0.08 && at_hour(now) >= 10 {
            out.push("今天没喝咖啡，太阳穴发胀".to_string());
        }
        out
    }

    /// 身上的病，一句话一样。
    pub(crate) fn ailments(&self, now: i64) -> Vec<String> {
        self.conditions
            .iter()
            .map(|condition| condition.describe(now))
            .collect()
    }

    /// 没有哪种病。
    pub(crate) fn has(&self, kind: &str) -> bool {
        self.conditions
            .iter()
            .any(|condition| condition.kind == kind)
    }

    /// 甲状腺的设定值：甲减偏低，甲亢偏高，没病是 1。
    pub(crate) fn thyroid_set(&self) -> f32 {
        if self.has("hypothyroid") {
            0.6
        } else if self.has("hyperthyroid") {
            1.55
        } else {
            1.0
        }
    }
}

fn at_hour(at: i64) -> u32 {
    use chrono::{TimeZone as _, Timelike as _};
    chrono::Local
        .timestamp_opt(at, 0)
        .single()
        .map_or(12, |time| time.hour())
}
