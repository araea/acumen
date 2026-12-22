//! 心思情绪：激素、身体、经历、天气一起落在两个数上——心情好不好的「效价」与精神头
//! 高不高的「唤醒」——再从这两个数里认出此刻叫什么情绪。
//!
//! 精神上的病也在这里：抑郁发作、焦虑、躯体化、倦怠、短暂的精神分裂样发作、轻躁狂。
//! 每样有每天的发病率（按 `drama` 倍率放缩，为了好玩它比现实里高）、病程，和一条
//! 会因为「有人陪着说话」而加快的恢复曲线——聊得开心、被人接住话、睡得足，就自己
//! 好得快；一个人闷着不说话，就拖得久。
//!
//! 最后是「想不想找人说话」那股劲（[`Urge`]）：太久没跟人说话、心里发闷想找人说两句、
//! 刚碰上高兴的事想得瑟一下、手头闲得无聊——都是人真的会自己开口的理由。

use serde::{Deserialize, Serialize};

use super::Happening;
use super::body::roll_ailments;
use super::body::{Ailment, Body, Condition, Profile};
use super::endo::{Endocrine, Shape};
use super::schedule::Block;

/// 精神上的病谱。
pub(crate) const MENTAL: &[Ailment] = &[
    Ailment {
        key: "depression",
        name: "抑郁发作",
        days: (5.0, 21.0),
        severity: 0.8,
        per_day: 0.0035,
        symptoms: &["提不起劲", "对什么都没兴趣", "话少", "想一个人待着"],
    },
    Ailment {
        key: "anxiety",
        name: "焦虑",
        days: (2.0, 10.0),
        severity: 0.5,
        per_day: 0.004,
        symptoms: &["心慌", "想得多", "坐不住"],
    },
    Ailment {
        key: "somatization",
        name: "躯体化",
        days: (1.0, 5.0),
        severity: 0.4,
        per_day: 0.005,
        symptoms: &["头疼", "心口发闷", "胃里翻"],
    },
    Ailment {
        key: "burnout",
        name: "倦怠",
        days: (3.0, 14.0),
        severity: 0.5,
        per_day: 0.003,
        symptoms: &["啥都不想干", "看工作就烦", "没了劲头"],
    },
    Ailment {
        key: "psychosis",
        name: "短暂的精神分裂样发作",
        days: (1.0, 4.0),
        severity: 0.9,
        per_day: 0.0012,
        symptoms: &["念头散", "说话跳", "像听见有人回话"],
    },
    Ailment {
        key: "hypomania",
        name: "轻躁狂",
        days: (1.0, 3.0),
        severity: 0.6,
        per_day: 0.001,
        symptoms: &["亢奋", "话多", "睡得少却精神"],
    },
];

/// 此刻的心思。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Psyche {
    /// −1 很糟 … +1 很好。
    pub valence: f32,
    /// 0 睡着 … 1 亢奋。
    pub arousal: f32,
    /// 刚碰上的好事坏事留下的那一下（会散掉）。
    pub impulse_v: f32,
    pub impulse_a: f32,
    pub conditions: Vec<Condition>,
    /// 最近被人好好接住话的时刻：病好得快不快看它。
    pub positives: Vec<i64>,
    /// 上一次自己开口的时刻。
    pub last_talk: i64,
}

impl Default for Psyche {
    fn default() -> Self {
        Self {
            valence: 0.1,
            arousal: 0.55,
            impulse_v: 0.0,
            impulse_a: 0.0,
            conditions: Vec::new(),
            positives: Vec::new(),
            last_talk: 0,
        }
    }
}

impl Psyche {
    /// 这会儿情绪叫什么。
    pub(crate) fn emotion(&self) -> String {
        if let Some(condition) = self.conditions.first() {
            return match condition.kind.as_str() {
                "depression" => "低落，心里空落落的".into(),
                "anxiety" => "心烦意乱，有点慌".into(),
                "somatization" => "说不清的难受，浑身不自在".into(),
                "psychosis" => "恍惚，念头飘来飘去".into(),
                "hypomania" => "亢奋，停不下来".into(),
                "burnout" => "倦，啥都不想干".into(),
                _ => "一般".into(),
            };
        }
        let (v, a) = (self.valence, self.arousal);
        match v {
            v if v < -0.5 => {
                if a > 0.65 {
                    "又糟又烦".into()
                } else {
                    "很差".into()
                }
            }
            v if v < -0.2 => {
                if a > 0.65 {
                    "有点烦躁".into()
                } else {
                    "有点低落".into()
                }
            }
            v if v < 0.15 => {
                if a > 0.7 {
                    "有点紧绷".into()
                } else {
                    "平平".into()
                }
            }
            v if v < 0.45 => {
                if a > 0.7 {
                    "挺高兴，来劲".into()
                } else {
                    "不错".into()
                }
            }
            _ => {
                if a > 0.75 {
                    "兴奋".into()
                } else {
                    "很开心".into()
                }
            }
        }
    }

    /// 精神上的病此刻多重，按种类取。
    pub(crate) fn level(&self, kind: &str) -> f32 {
        self.conditions
            .iter()
            .filter(|condition| condition.kind == kind)
            .map(|condition| condition.severity * (1.0 - condition.progress * 0.5))
            .sum::<f32>()
            .min(1.0)
    }

    /// 有没有哪种精神上的病。
    pub(crate) fn has(&self, kind: &str) -> bool {
        self.conditions
            .iter()
            .any(|condition| condition.kind == kind)
    }

    /// 往前走 `dt` 秒。`support`（0–1）是有没有人陪着：病好得快不快看它。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn step(
        &mut self,
        dt: f32,
        at: i64,
        profile: &Profile,
        body: &Body,
        shape: &Shape,
        block: &Block,
        weather_valence: f32,
        money_worry: f32,
        support: f32,
    ) {
        let ill: f32 = body
            .conditions
            .iter()
            .map(|condition| condition.severity)
            .sum::<f32>()
            .min(1.0);
        let (depressed, anxious, somatic, burnout, psychosis, hypomania) = (
            self.level("depression"),
            self.level("anxiety"),
            self.level("somatization"),
            self.level("burnout"),
            self.level("psychosis"),
            self.level("hypomania"),
        );
        let mut target_v =
            0.08 + shape.valence * 0.6 - body.discomfort * 0.5 - ill * 0.35 - money_worry * 0.3
                + weather_valence
                - depressed * 1.1
                - anxious * 0.35
                - somatic * 0.2
                - burnout * 0.4
                + hypomania * 0.8
                + psychosis * 0.1;
        let mut target_a = 0.55 + shape.arousal * 0.5 - ill * 0.15 - depressed * 0.25
            + anxious * 0.2
            + hypomania * 0.3
            + block.busy * 0.08;
        // 一下子的事直接叠在目标值上，散掉就没了。
        target_v += self.impulse_v;
        target_a += self.impulse_a;
        let k_v = 1.0 - (-dt / 5_400.0).exp();
        let k_a = 1.0 - (-dt / 900.0).exp();
        self.valence =
            (self.valence + (target_v.clamp(-1.0, 1.0) - self.valence) * k_v).clamp(-1.0, 1.0);
        self.arousal =
            (self.arousal + (target_a.clamp(0.05, 1.0) - self.arousal) * k_a).clamp(0.0, 1.0);
        self.impulse_v *= 0.5_f32.powf(dt / 1_200.0);
        self.impulse_a *= 0.5_f32.powf(dt / 240.0);
        self.positives.retain(|stamp| at - *stamp < 86_400);
        let boost = 1.0 + support.clamp(0.0, 1.0) * 1.1;
        self.conditions.retain_mut(|condition| {
            let care = if condition.medicated { 1.6 } else { 1.0 };
            condition.progress += dt / (condition.days * 86_400.0) * boost * care;
            condition.progress < 1.0
        });
        let _ = profile;
    }

    /// 这会儿说话的调子：激素与病怎么改他的脾气，一句一条，直接摆进提示词。
    pub(crate) fn style(&self, shape: &Shape, body: &Body) -> Vec<String> {
        let mut out = Vec::new();
        match shape.irritability {
            v if v >= 0.65 => out.push("这会儿耐心差，回话更冲，不顺眼会直接怼".into()),
            v if v <= 0.28 => out.push("这会儿耐心好，别人犯蠢也懒得计较".into()),
            _ => {}
        }
        match shape.talkative {
            v if v >= 0.45 => out.push("比平时话多，爱接梗，一句能扯出两句".into()),
            v if v <= -0.45 => out.push("比平时闷，一句就够，懒得解释".into()),
            _ => {}
        }
        if shape.fog >= 0.55 {
            out.push("脑子有点糊，回话短，偶尔接岔了也正常".into());
        }
        if self.has("depression") {
            out.push("提不起劲：想说就说一句，不想说就 [silent]，别人问起就说有点累".into());
        }
        if self.has("anxiety") {
            out.push("心里有点慌，想得多，回话会反复改主意".into());
        }
        if self.has("somatization") {
            out.push("身上说不清的难受（头疼、心口闷），跟人聊起来可能会提一句".into());
        }
        if self.has("burnout") {
            out.push("对工作上的事一点劲头都没有，聊到就烦".into());
        }
        if self.has("hypomania") {
            out.push("有点亢奋：话多、点子多、睡意少，容易夸下海口".into());
        }
        if self.has("psychosis") {
            out.push("念头有点散：说话可能跳，偶尔冒出一句只有自己懂的话，或者像在回脑子里的声音；一两句就停，不解释".into());
        }
        if body.discomfort >= 0.6 {
            out.push("身上难受，话比平时少，可能会顺嘴提一句".into());
        }
        out
    }

    /// 这会儿想不想找人说话。
    pub(crate) fn urge(
        &self,
        profile: &Profile,
        endo: &Endocrine,
        social: f32,
        hours_since_talk: f32,
        block: &Block,
        latest_good: Option<&Happening>,
    ) -> Urge {
        let mut urge = Urge::default();
        let depressed = self.level("depression");
        let hypomania = self.level("hypomania");
        let leisure = block.busy < 0.4;
        // 太久没跟人说话。
        if hours_since_talk >= 4.0 {
            // 十个钟头没跟人说话就到顶；越外向、催产素越低越想找人间。
            let lonely = ((hours_since_talk - 4.0) / 6.0).min(1.0)
                * (0.55 + profile.traits.extraversion * 0.5)
                * (0.6 + (1.2 - endo.oxytocin).clamp(0.0, 1.0) * 0.6 + social * 0.2)
                * if leisure { 1.0 } else { 0.5 };
            if lonely > urge.want {
                urge.want = lonely.clamp(0.0, 1.0);
                urge.kind = "lonely".into();
                urge.reason = if hours_since_talk > 12.0 {
                    "大半天没跟人说话了，想找人聊两句".into()
                } else {
                    "好几个小时没跟人说话了，嘴里淡出个鸟来".into()
                };
            }
        }
        // 心里发闷，想找人说说。
        let comfort = (depressed * 0.8 + self.level("anxiety") * 0.5)
            * if self.valence < -0.2 { 1.0 } else { 0.3 };
        if comfort > urge.want {
            urge.want = comfort.min(1.0);
            urge.kind = "comfort".into();
            urge.reason = "这两天心里发闷，想找个人随便说两句".into();
        }
        // 碰上好事，想得瑟。
        if let Some(good) = latest_good {
            let share = 0.2 + good.valence + hypomania * 0.4;
            if share > urge.want {
                urge.want = share.min(1.0);
                urge.kind = "share".into();
                urge.reason = format!("刚才{}，想找人得瑟一下", good.text);
            }
        }
        // 闲得无聊。
        let bored = if leisure && endo.dopamine < 0.85 {
            0.35 + (0.85 - endo.dopamine) * 0.4
        } else {
            0.0
        };
        if bored > urge.want {
            urge.want = bored.min(1.0);
            urge.kind = "bored".into();
            urge.reason = "手头闲着，刷手机刷得有点无聊".into();
        }
        if hypomania > 0.4 && urge.want < 0.6 {
            urge.want = 0.6;
            urge.kind = "share".into();
            urge.reason = "这会儿脑子转得飞快，憋着一肚子话想说".into();
        }
        urge
    }
}

/// 想找人说话的那股劲。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Urge {
    /// 0–1。
    pub want: f32,
    pub kind: String,
    pub reason: String,
    /// 想找的那个人（名字）。
    pub target: String,
}

/// 每天掷一次精神上的病。
pub(crate) fn roll_mental(
    drama: f32,
    neuroticism: f32,
) -> Vec<super::body::Onset> {
    roll_ailments(MENTAL, drama, |ailment| {
        0.6 + neuroticism * 0.8 + if ailment.key == "psychosis" { 0.4 } else { 0.0 }
    })
}
