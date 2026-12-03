//! 内分泌：十来种激素在血里起伏，把身体和经历上的事翻译成「这会儿是什么脾气」。
//!
//! 皮质醇跟着钟点走，也跟着欠觉、赶活、钱包紧、身上难受往上走；多巴胺是尝到
//! 甜头那一下（聊得开心、排位赢了、发工资）；催产素是有人接住你话的那一下，也是
//! 半夜想找人说话的那股劲；血清素看太阳、看锻炼、看吃得正不正；甲状腺定的是
//! 整个人的转速——它偏了，人就从根子上换了副脾气。褪黑素管睡不睡得着，夜里刷手机
//! 会把它压下去；胰岛素在饭后蹿一下，饿了掉下来人就开始没耐心。
//!
//! 每一样都是一个 0–2 的量（1 是平常），按各自的时间常数向目标值靠拢；目标值由
//! 钟点、身体、这一段日程、天气、钱包和刚发生的事一起算。[`Endocrine::shape`] 把它们
//! 汇成几个能直接用的维度：情绪、精神头、想不想见人、易怒、脑雾、话多不多。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use super::body::Profile;

/// 血里的激素。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Endocrine {
    pub cortisol: f32,
    pub dopamine: f32,
    pub serotonin: f32,
    pub noradrenaline: f32,
    pub oxytocin: f32,
    pub adrenaline: f32,
    pub insulin: f32,
    pub thyroid: f32,
    pub testosterone: f32,
    pub oestrogen: f32,
    pub melatonin: f32,
    pub endorphin: f32,
    pub gh: f32,
    /// 甲状腺的设定值（1 正常）。
    pub thyroid_set: f32,
    /// 刚发生的事留下的一下（名字 → 强度），十几分钟散掉。
    pub stim: HashMap<String, f32>,
}

impl Default for Endocrine {
    fn default() -> Self {
        Self {
            cortisol: 1.0,
            dopamine: 1.0,
            serotonin: 1.0,
            noradrenaline: 1.0,
            oxytocin: 0.9,
            adrenaline: 0.0,
            insulin: 0.3,
            thyroid: 1.0,
            testosterone: 1.0,
            oestrogen: 0.5,
            melatonin: 0.3,
            endorphin: 0.3,
            gh: 0.2,
            thyroid_set: 1.0,
            stim: HashMap::new(),
        }
    }
}

/// 算激素目标值时要知道的外部情况。
#[derive(Debug, Clone, Default)]
pub(crate) struct Input {
    pub sleeping: bool,
    pub hour: f32,
    /// 这段日程的压力。
    pub stress: f32,
    pub discomfort: f32,
    pub sleep_debt_h: f32,
    /// 钱包紧不紧，0–1。
    pub money_worry: f32,
    /// 睡前几小时还在看屏幕。
    pub night_screen: bool,
    /// 太阳好不好，0–1。
    pub sunshine: f32,
    /// 今天有没有活动过。
    pub exercised: bool,
    /// 刚吃过东西。
    pub fed: bool,
    pub hungry: f32,
    pub caffeine: f32,
    /// 精神上的病：抑郁、焦虑、轻躁狂各多重。
    pub depression: f32,
    pub anxiety: f32,
    pub hypomania: f32,
}

/// 激素汇出来的样子。
#[derive(Debug, Clone, Default)]
pub(crate) struct Shape {
    /// 情绪的底色，−1 很差 … +1 很好。
    pub valence: f32,
    /// 精神头，−1 很低 … +1 很高。
    pub arousal: f32,
    /// 想不想见人，−1 想一个人待着 … +1 想找人。
    pub social: f32,
    /// 易怒，0–1。
    pub irritability: f32,
    /// 脑雾，0–1。
    pub fog: f32,
    /// 话多不多，−1 比平时闷 … +1 比平时话痨。
    pub talkative: f32,
}

impl Endocrine {
    pub(crate) fn poke(&mut self, name: &str, amount: f32) {
        let entry = self.stim.entry(name.to_string()).or_insert(0.0);
        *entry = (*entry + amount).clamp(0.0, 2.0);
    }

    fn boost(&self, name: &str) -> f32 {
        self.stim.get(name).copied().unwrap_or(0.0)
    }

    /// 往前走 `dt` 秒。
    pub(crate) fn step(&mut self, dt: f32, profile: &Profile, input: &Input, cycle_day: u32) {
        // 一下子的事：十五分钟散一半。
        for value in self.stim.values_mut() {
            *value *= 0.5_f32.powf(dt / 900.0);
        }
        let k = |tau: f32| 1.0 - (-dt / tau).exp();
        let female = profile.female();

        // 褪黑素：黑了就上来，夜里盯着屏幕会被压下去。
        let dark = input.sleeping || input.hour >= 22.5 || input.hour < 6.0;
        let melatonin_target = if dark {
            1.5 - if input.night_screen { 0.5 } else { 0.0 }
        } else {
            0.25
        };
        self.melatonin += (melatonin_target - self.melatonin) * k(2_700.0);

        // 皮质醇：早八点最高，半夜最低；欠觉、赶活、缺钱、身上难受都往上顶。
        let circadian = 0.65
            + 0.85 * (-((input.hour - 8.0).powi(2)) / 18.0).exp()
            + 0.25 * (-((input.hour - 18.0).powi(2)) / 6.0).exp();
        let cortisol_target = circadian
            * (1.0
                + input.sleep_debt_h * 0.09
                + input.stress * 0.55
                + input.money_worry * 0.45
                + input.discomfort * 0.35
                + self.boost("threat") * 0.6
                + input.anxiety * 0.3)
            - if input.exercised { 0.15 } else { 0.0 };
        self.cortisol += (cortisol_target.clamp(0.3, 2.0) - self.cortisol) * k(7_200.0);

        // 多巴胺：尝到甜头那一下，平时回到基线；抑郁时整个基线往下掉。
        let dopamine_target = 1.0 + self.boost("reward") * 0.9 + self.boost("fun") * 0.5
            - input.depression * 0.5
            + input.hypomania * 0.6
            - self.boost("bored") * 0.3
            + (self.thyroid - 1.0) * 0.3;
        self.dopamine += (dopamine_target.clamp(0.2, 2.0) - self.dopamine) * k(1_500.0);

        // 血清素：太阳、锻炼、睡得好把它托住；下雨、挨饿、抑郁把它压下去。
        let serotonin_target = 1.0 + input.sunshine * 0.3 + if input.exercised { 0.2 } else { 0.0 }
            - if input.sleep_debt_h > 3.0 { 0.2 } else { 0.0 }
            - input.hungry * 0.3
            - input.depression * 0.4
            - self.boost("hurt") * 0.4;
        self.serotonin += (serotonin_target.clamp(0.3, 1.8) - self.serotonin) * k(21_600.0);

        // 去甲肾上腺素：警觉；咖啡因、肾上腺素、甲状腺把它顶上去，褪黑素压下去。
        let noradrenaline_target =
            1.0 + input.caffeine * 0.7 + self.adrenaline * 0.8 + (self.thyroid - 1.0) * 0.5
                - (self.melatonin - 0.3) * 0.4
                + self.boost("threat") * 0.5;
        self.noradrenaline +=
            (noradrenaline_target.clamp(0.3, 2.0) - self.noradrenaline) * k(1_200.0);

        // 催产素：有人接住你的话、跟朋友开黑、家里来电话；抑郁时往下掉，但掉得越多越想找人。
        let oxytocin_target =
            0.9 + self.boost("bond") * 0.7 - input.depression * 0.35 - input.anxiety * 0.1;
        self.oxytocin += (oxytocin_target.clamp(0.2, 1.8) - self.oxytocin) * k(10_800.0);

        // 肾上腺素：一下就上去，一两分钟就下来。
        self.adrenaline += (self.boost("threat") * 0.9 - self.adrenaline) * k(90.0);

        // 胰岛素：饭后蹿，四十分钱落回来。
        let insulin_target = if input.fed { 1.4 } else { 0.3 };
        self.insulin += (insulin_target - self.insulin) * k(2_400.0);

        // 甲状腺：慢变量，跟着设定值走。
        self.thyroid += (self.thyroid_set - self.thyroid) * k(43_200.0);

        // 性激素：男生早上高、晚上低，欠觉压一点；女生按月走一遍。
        if female {
            let phase = cycle_day % 28;
            let target = match phase {
                0..=5 => 0.5,
                6..=12 => 0.5 + (phase - 6) as f32 * 0.18,
                13..=15 => 1.6,
                16..=24 => 0.9,
                _ => 0.4,
            };
            self.oestrogen += (target - self.oestrogen) * k(86_400.0);
            self.testosterone += (0.45 - self.testosterone) * k(86_400.0);
        } else {
            let morning = (-((input.hour - 8.0).powi(2)) / 24.0).exp();
            let target = 0.9 + morning * 0.4 - input.sleep_debt_h * 0.04;
            self.testosterone += (target - self.testosterone) * k(14_400.0);
            self.oestrogen += (0.5 - self.oestrogen) * k(86_400.0);
        }

        // 内啡肽：锻炼和大笑。
        let endorphin_target =
            0.3 + self.boost("laugh") * 0.8 + if input.exercised { 0.3 } else { 0.0 };
        self.endorphin += (endorphin_target - self.endorphin) * k(1_800.0);

        // 生长激素：只在深睡里出，病好得快不快看它。
        let gh_target = if input.sleeping { 1.5 } else { 0.2 };
        self.gh += (gh_target - self.gh) * k(3_600.0);
    }

    /// 汇成几个能用的维度。
    pub(crate) fn shape(&self, profile: &Profile) -> Shape {
        let dopamine = self.dopamine - 1.0;
        let serotonin = self.serotonin - 1.0;
        let cortisol = self.cortisol - 1.0;
        let thyroid = self.thyroid - 1.0;
        let noradrenaline = self.noradrenaline - 1.0;
        let testosterone = self.testosterone - 1.0;
        Shape {
            valence: (dopamine * 0.45 + serotonin * 0.5 - cortisol * 0.35
                + (self.endorphin - 0.3) * 0.2
                + thyroid * 0.1
                + (self.oestrogen - 0.5) * 0.15)
                .clamp(-1.0, 1.0),
            arousal: (noradrenaline * 0.6 + self.adrenaline * 0.5 + thyroid * 0.5
                - (self.melatonin - 0.3) * 0.5
                + (self.insulin - 0.3) * 0.15)
                .clamp(-1.0, 1.0),
            social: ((self.oxytocin - 0.9) * 0.6 + dopamine * 0.4).clamp(-1.0, 1.0),
            irritability: (0.3
                + cortisol * 0.6
                + (0.3 - self.insulin) * 0.3
                + (self.oestrogen - 0.5) * 0.25
                - serotonin * 0.4
                - (self.endorphin - 0.3) * 0.3)
                .clamp(0.0, 1.0),
            fog: ((self.melatonin - 0.3) * 0.5 - dopamine * 0.2 - thyroid * 0.3
                + cortisol * 0.2
                + 0.15)
                .clamp(0.0, 1.0),
            talkative: (dopamine * 0.4
                + testosterone * 0.3
                + thyroid * 0.5
                + (profile.traits.extraversion - 0.5) * 0.4
                + (self.oxytocin - 0.9) * 0.3)
                .clamp(-1.0, 1.0),
        }
    }

    /// 明显偏了的那几样，一句一样；都正常就是空。
    pub(crate) fn notes(&self) -> Vec<String> {
        let mut out = Vec::new();
        let note = |name: &str, level: f32, high: &str, low: &str, out: &mut Vec<String>| {
            if level >= 1.35 {
                out.push(format!("{name}偏高：{high}"));
            } else if level <= 0.65 {
                out.push(format!("{name}偏低：{low}"));
            }
        };
        note(
            "皮质醇",
            self.cortisol,
            "有点紧绷，耐心差",
            "松下来了，什么都不想管",
            &mut out,
        );
        note(
            "多巴胺",
            self.dopamine,
            "正来劲，看什么都想插一句",
            "提不起劲",
            &mut out,
        );
        note("血清素", self.serotonin, "心里踏实", "心里发闷", &mut out);
        note(
            "催产素",
            self.oxytocin,
            "想找人贴贴",
            "有点想一个人待着",
            &mut out,
        );
        note(
            "甲状腺",
            self.thyroid,
            "代谢快，坐不住、话多",
            "代谢慢，人懒、话少、发胖",
            &mut out,
        );
        note(
            "睾酮",
            self.testosterone,
            "嘴更冲、更自信",
            " 今天软绵绵的",
            &mut out,
        );
        note("褪黑素", self.melatonin, "犯困", "精神着呢", &mut out);
        out
    }
}
