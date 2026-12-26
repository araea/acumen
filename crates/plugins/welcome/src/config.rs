use crate::template::Template;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MODES: [&str; 4] = ["any", "answer", "code", "math"];

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct JoinConfig {
    pub enabled: bool,
    pub text: Template,
    pub images: Vec<String>,
    pub recall_seconds: u64,
}
impl Default for JoinConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            text: Template::of(&[
                "欢迎 {at} 加入{group}～\n群公告里有群规和常用信息，有问题直接问就好。",
                "{greeting}，{at}！欢迎来到{group}。\n先看看群公告，有什么想问的随时开口～",
                "{at} 来啦，欢迎～\n群公告里写着群规和常用信息，先看一眼，有问题直接问。",
            ]),
            images: Vec::new(),
            recall_seconds: 0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct LeaveConfig {
    pub enabled: bool,
    pub text: Template,
    pub kicked_text: Template,
    pub recall_seconds: u64,
}
impl Default for LeaveConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            text: Template::of(&["{name}（{user_id}）离开了群聊。"]),
            kicked_text: Template::of(&["{name}（{user_id}）已被 {operator} 移出群聊。"]),
            recall_seconds: 0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct VerifyConfig {
    pub enabled: bool,
    pub mode: String,
    pub answers: Vec<String>,
    pub timeout_seconds: u64,
    pub attempts: u32,
    pub remind_seconds: Vec<u64>,
    pub remind_merge_seconds: u64,
    pub action: String,
    pub record_days: u32,
    pub record_limit: u32,
    pub record_page_size: u32,
    pub record_review_hours: u32,
    pub mute_seconds: u64,
    pub kick_permanent: bool,
    pub recall_unverified: bool,
    pub prompt_text: Template,
    pub remind_text: Template,
    pub wrong_text: Template,
    pub pass_text: Template,
    pub fail_text: Template,
    pub recall_seconds: u64,
}
impl Default for VerifyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: "code".into(),
            answers: Vec::new(),
            timeout_seconds: 300,
            attempts: 3,
            remind_seconds: vec![60],
            remind_merge_seconds: 5,
            action: "record".into(),
            record_days: 7,
            record_limit: 200,
            record_page_size: 40,
            record_review_hours: 0,
            mute_seconds: 86400,
            kick_permanent: false,
            recall_unverified: false,
            prompt_text: Template::of(&["请在 {timeout}内{task}，完成验证；超时会被{punish}。"]),
            remind_text: Template::of(&["{at} 验证还剩 {remaining}：请{task}，超时会被{punish}。"]),
            wrong_text: Template::of(&["{at} 验证答案不正确，请{task}{chances}。"]),
            pass_text: Template::of(&["{at} 验证通过，欢迎正式加入～"]),
            fail_text: Template::of(&["{name} 未能完成入群验证，已{punish}。"]),
            recall_seconds: 0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ApproveConfig {
    pub enabled: bool,
    pub keywords: Vec<String>,
    pub reject: bool,
    pub reject_message: String,
}
impl ApproveConfig {
    pub fn defaults() -> Self {
        Self {
            enabled: false,
            keywords: Vec::new(),
            reject: false,
            reject_message: "附言没有对上入群问题，看清问题再来申请吧～".into(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Phrases {
    pub task_any: Template,
    pub task_answer: Template,
    pub task_code: Template,
    pub task_math: Template,
    pub punish_kick: Template,
    pub punish_mute: Template,
    pub punish_none: Template,
    pub chances: Template,
    pub greeting_morning: Template,
    pub greeting_forenoon: Template,
    pub greeting_noon: Template,
    pub greeting_afternoon: Template,
    pub greeting_evening: Template,
    pub greeting_night: Template,
    pub crowd: Template,
}
impl Default for Phrases {
    fn default() -> Self {
        Self {
            task_any: Template::of(&["随便说一句话"]),
            task_answer: Template::of(&["发送「{answer}」"]),
            task_code: Template::of(&["发送验证码 {answer}"]),
            task_math: Template::of(&["发出 {answer} 的答案"]),
            punish_kick: Template::of(&["移出群聊"]),
            punish_mute: Template::of(&["禁言 {duration}"]),
            punish_none: Template::of(&["记录在案"]),
            chances: Template::of(&["（还能再试 {left} 次）"]),
            greeting_morning: Template::of(&["早上好"]),
            greeting_forenoon: Template::of(&["上午好"]),
            greeting_noon: Template::of(&["中午好"]),
            greeting_afternoon: Template::of(&["下午好"]),
            greeting_evening: Template::of(&["晚上好"]),
            greeting_night: Template::of(&["夜深了"]),
            crowd: Template::of(&["{names} 等 {count} 人"]),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct GroupOverride {
    pub join_enabled: Option<bool>,
    pub join_text: Option<Template>,
    pub images: Option<Vec<String>>,
    pub leave_enabled: Option<bool>,
    pub leave_text: Option<Template>,
    pub kicked_text: Option<Template>,
    pub verify_enabled: Option<bool>,
    pub verify_mode: Option<String>,
    pub answers: Option<Vec<String>>,
    pub approve_enabled: Option<bool>,
    pub keywords: Option<Vec<String>>,
    pub custom: Option<BTreeMap<String, Template>>,
    // 兼容 3.x 早期按群覆盖字段
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Template>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub join: JoinConfig,
    pub leave: LeaveConfig,
    pub verify: VerifyConfig,
    pub approve: ApproveConfig,
    pub custom: BTreeMap<String, Template>,
    #[serde(default)]
    pub phrases_map: Phrases,
    pub groups: BTreeMap<String, GroupOverride>,
    pub admins: Vec<String>,
    // 3.x 扁平字段兼容（只在新值偏离旧默认时生效，避免覆盖 V1 嵌套配置）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub welcome_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub farewell_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrases: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_question: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_timeout_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_timeout_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_max_attempts: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_record_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_record_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_review_hours: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_timeout_mute_minutes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve_keywords: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve_reject: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve_reject_message: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            join: JoinConfig::default(),
            leave: LeaveConfig::default(),
            verify: VerifyConfig::default(),
            approve: ApproveConfig::defaults(),
            custom: BTreeMap::new(),
            phrases_map: Phrases::default(),
            groups: BTreeMap::new(),
            admins: Vec::new(),
            welcome_text: None,
            farewell_text: None,
            phrases: None,
            verify_enabled: None,
            verify_question: None,
            verify_answer: None,
            verify_timeout_seconds: None,
            verify_timeout_action: None,
            verify_max_attempts: None,
            verify_record_days: None,
            verify_record_limit: None,
            verify_review_hours: None,
            verify_timeout_mute_minutes: None,
            approve_enabled: None,
            approve_keywords: None,
            approve_reject: None,
            approve_reject_message: None,
        }
    }
}

impl Config {
    pub fn effective(mut self) -> Self {
        // 扁平字段兼容：只在偏离旧版 manifest 默认值时覆盖嵌套配置。
        if let Some(text) = self.welcome_text.take() {
            if !text.trim().is_empty() && self.join.text == JoinConfig::default().text {
                self.join.text = Template::one(&text);
            }
        }
        if let Some(text) = self.farewell_text.take() {
            if !text.trim().is_empty()
                && text != "{name} 已退出本群。"
                && self.leave.text == LeaveConfig::default().text
            {
                self.leave.enabled = true;
                self.leave.text = Template::one(&text);
            }
        }
        if let Some(list) = self.phrases.take() {
            let items: Vec<String> = list.into_iter().filter(|s| !s.trim().is_empty()).collect();
            if !items.is_empty() {
                self.join.text = Template(items);
            }
        }
        if let Some(v) = self.verify_enabled.take() {
            if v {
                self.verify.enabled = true;
            }
        }
        if let Some(answer) = self.verify_answer.take() {
            if !answer.trim().is_empty() {
                self.verify.mode = "answer".into();
                self.verify.answers = vec![answer];
                if let Some(q) = self.verify_question.take().filter(|q| !q.trim().is_empty()) {
                    self.verify.prompt_text = Template::of(&[&format!("{{at}} {q}")]);
                }
            }
        }
        if let Some(v) = self.verify_timeout_seconds.take() {
            if v != 60 {
                self.verify.timeout_seconds = v;
            }
        }
        if let Some(v) = self.verify_timeout_action.take() {
            if v != "record" {
                self.verify.action = v;
            }
        }
        if let Some(v) = self.verify_max_attempts.take() {
            if v != 3 {
                self.verify.attempts = v;
            }
        }
        if let Some(v) = self.verify_record_days.take() {
            if v != 7 {
                self.verify.record_days = v;
            }
        }
        if let Some(v) = self.verify_record_limit.take() {
            if v != 200 {
                self.verify.record_limit = v;
            }
        }
        if let Some(v) = self.verify_review_hours.take() {
            if v != 0 {
                self.verify.record_review_hours = v;
            }
        }
        if let Some(v) = self.verify_timeout_mute_minutes.take() {
            if v != 1440 {
                self.verify.mute_seconds = v * 60;
            }
        }
        if let Some(v) = self.approve_enabled.take() {
            if v {
                self.approve.enabled = true;
            }
        }
        if let Some(v) = self.approve_keywords.take() {
            if !v.is_empty() {
                self.approve.keywords = v;
            }
        }
        if let Some(v) = self.approve_reject.take() {
            if v {
                self.approve.reject = true;
            }
        }
        if let Some(v) = self.approve_reject_message.take() {
            if !v.trim().is_empty() && v != "附言没有对上入群问题，看清问题再来申请吧～"
            {
                self.approve.reject_message = v;
            }
        }
        // 规范化与边界收口
        if !MODES.contains(&self.verify.mode.as_str()) {
            self.verify.mode = "code".into();
        }
        if !matches!(self.verify.action.as_str(), "kick" | "mute" | "none") {
            self.verify.action = "record".into();
        }
        self.verify.timeout_seconds = self.verify.timeout_seconds.clamp(5, 86400);
        self.verify.mute_seconds = self.verify.mute_seconds.clamp(60, 30 * 86400);
        self.verify.record_days = self.verify.record_days.clamp(1, 3650);
        self.verify.record_limit = self.verify.record_limit.clamp(10, 2000);
        self.verify.record_page_size = self.verify.record_page_size.clamp(5, 100);
        self.verify.record_review_hours = self.verify.record_review_hours.min(168);
        self.verify.attempts = self.verify.attempts.min(20);
        self.verify.remind_merge_seconds = self.verify.remind_merge_seconds.min(120);
        self.join.recall_seconds = self.join.recall_seconds.min(86400);
        self.leave.recall_seconds = self.leave.recall_seconds.min(86400);
        self.verify.recall_seconds = self.verify.recall_seconds.min(86400);
        if self.approve.reject_message.trim().is_empty() {
            self.approve.reject_message = ApproveConfig::defaults().reject_message;
        }
        self
    }

    pub fn for_group(&self, group: &str) -> Effective {
        let o = self.groups.get(group).cloned().unwrap_or_default();
        let mut custom = self.custom.clone();
        if let Some(extra) = o.custom.clone() {
            custom.extend(extra);
        }
        let join_enabled = o.join_enabled.or(o.enabled).unwrap_or(self.join.enabled);
        let join_text = o
            .join_text
            .or(o.text)
            .unwrap_or_else(|| self.join.text.clone());
        let drop_images = o.images.is_none() && o.image == Some(false);
        let mut images = o.images.unwrap_or_else(|| self.join.images.clone());
        if drop_images {
            images.clear();
        }
        Effective {
            join: join_enabled,
            join_text,
            images,
            leave: o.leave_enabled.unwrap_or(self.leave.enabled),
            leave_text: o.leave_text.unwrap_or_else(|| self.leave.text.clone()),
            kicked_text: o
                .kicked_text
                .unwrap_or_else(|| self.leave.kicked_text.clone()),
            verify: o.verify_enabled.unwrap_or(self.verify.enabled),
            mode: o.verify_mode.unwrap_or_else(|| self.verify.mode.clone()),
            answers: o.answers.unwrap_or_else(|| self.verify.answers.clone()),
            approve: o.approve_enabled.unwrap_or(self.approve.enabled),
            keywords: o.keywords.unwrap_or_else(|| self.approve.keywords.clone()),
            custom,
        }
    }

    pub fn vars(&self, group: &str) -> crate::template::Vars {
        let mut vars = crate::template::Vars::new();
        let now =
            chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap());
        use chrono::{Datelike, Timelike};
        let hour = now.hour();
        let greeting = match hour {
            5..=8 => "morning",
            9..=10 => "forenoon",
            11..=12 => "noon",
            13..=17 => "afternoon",
            18..=22 => "evening",
            _ => "night",
        };
        let greet_tpl = match greeting {
            "morning" => &self.phrases_map.greeting_morning,
            "forenoon" => &self.phrases_map.greeting_forenoon,
            "noon" => &self.phrases_map.greeting_noon,
            "afternoon" => &self.phrases_map.greeting_afternoon,
            "evening" => &self.phrases_map.greeting_evening,
            _ => &self.phrases_map.greeting_night,
        };
        let weekdays = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];
        vars.set_mut("greeting", pick_plain(greet_tpl, &[]));
        vars.set_mut("time", format!("{:02}:{:02}", hour, now.minute()));
        vars.set_mut("date", format!("{} 月 {} 日", now.month(), now.day()));
        vars.set_mut(
            "weekday",
            weekdays[now.weekday().num_days_from_monday() as usize],
        );
        vars.custom = self.for_group(group).custom;
        vars
    }
}

pub struct Effective {
    pub join: bool,
    pub join_text: Template,
    pub images: Vec<String>,
    pub leave: bool,
    pub leave_text: Template,
    pub kicked_text: Template,
    pub verify: bool,
    pub mode: String,
    pub answers: Vec<String>,
    pub approve: bool,
    pub keywords: Vec<String>,
    pub custom: BTreeMap<String, Template>,
}

pub fn pick_plain(template: &Template, locals: &[(&str, String)]) -> String {
    let Some(choice) = template.pick() else {
        return String::new();
    };
    let mut vars = crate::template::Vars::new();
    for (k, v) in locals {
        vars.set_mut(k, v.clone());
    }
    // 保留随机片段、丢弃媒体；只展开文本
    let mut text = String::new();
    for piece in crate::template::parse_pieces(&choice, &vars, false) {
        if let crate::template::Piece::Text(t) = piece {
            text.push_str(&t);
        }
    }
    text
}

pub fn task_text(cfg: &Config, mode: &str, answers: &[String], question: &str) -> String {
    match mode {
        "math" => pick_plain(
            &cfg.phrases_map.task_math,
            &[("answer", question.to_string())],
        ),
        "code" => pick_plain(
            &cfg.phrases_map.task_code,
            &[("answer", answers.first().cloned().unwrap_or_default())],
        ),
        "answer" => pick_plain(
            &cfg.phrases_map.task_answer,
            &[("answer", answers.first().cloned().unwrap_or_default())],
        ),
        _ => pick_plain(&cfg.phrases_map.task_any, &[]),
    }
}

pub fn punish_text(cfg: &Config, action: &str, mute_seconds: u64) -> String {
    match action {
        "kick" => pick_plain(&cfg.phrases_map.punish_kick, &[]),
        "mute" => pick_plain(
            &cfg.phrases_map.punish_mute,
            &[("duration", duration_text(mute_seconds))],
        ),
        _ => pick_plain(&cfg.phrases_map.punish_none, &[]),
    }
}

pub fn chances_text(cfg: &Config, left: Option<u32>) -> String {
    left.map(|left| pick_plain(&cfg.phrases_map.chances, &[("left", left.to_string())]))
        .unwrap_or_default()
}

pub fn duration_text(seconds: u64) -> String {
    if seconds >= 86400 {
        let d = seconds / 86400;
        let h = (seconds % 86400) / 3600;
        if h > 0 {
            format!("{d} 天 {h} 小时")
        } else {
            format!("{d} 天")
        }
    } else if seconds >= 3600 {
        let h = seconds / 3600;
        let m = (seconds % 3600) / 60;
        if m > 0 {
            format!("{h} 小时 {m} 分钟")
        } else {
            format!("{h} 小时")
        }
    } else if seconds >= 60 {
        format!("{} 分钟", seconds / 60)
    } else {
        format!("{seconds} 秒")
    }
}

pub fn date_text(at: i64) -> String {
    use chrono::TimeZone;
    let tz = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    tz.timestamp_opt(at, 0)
        .single()
        .map_or_else(String::new, |t| {
            use chrono::{Datelike, TimeZone as _};
            let this_year = chrono::Utc::now().with_timezone(&tz).year();
            if t.year() == this_year {
                t.format("%m 月 %d 日").to_string()
            } else {
                t.format("%Y 年 %m 月 %d 日").to_string()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_flat_fields_map_only_when_explicit() {
        let cfg: Config = serde_json::from_value::<Config>(json!({
            "enabled": true,
            "welcome_text": "图文欢迎 {name}",
            "phrases": ["候选 {name}"],
            "farewell_text": "送别 {name}",
            "verify_enabled": true,
            "verify_question": "问题",
            "verify_answer": "答案",
            "verify_timeout_seconds": 5,
            "approve_enabled": true,
            "approve_keywords": ["暗号"],
            "approve_reject": true,
            "approve_reject_message": "不对"
        }))
        .unwrap()
        .effective();
        assert_eq!(cfg.join.text.0, vec!["候选 {name}"]);
        assert!(cfg.leave.enabled);
        assert_eq!(cfg.leave.text.0, vec!["送别 {name}"]);
        assert!(cfg.verify.enabled);
        assert_eq!(cfg.verify.mode, "answer");
        assert_eq!(cfg.verify.answers, vec!["答案"]);
        assert!(cfg.verify.prompt_text.0[0].contains("问题"));
        assert_eq!(cfg.verify.timeout_seconds, 5);
        assert!(cfg.approve.enabled);
        assert_eq!(cfg.approve.keywords, vec!["暗号"]);
        assert!(cfg.approve.reject);
        assert_eq!(cfg.approve.reject_message, "不对");
    }

    #[test]
    fn group_overrides_merge_legacy_and_v1_keys() {
        let cfg: Config = serde_json::from_value::<Config>(json!({
            "groups": {
                "100": {"join_enabled": false, "join_text": ["一群专属"], "verify_mode": "math", "images": ["a.png"]},
                "200": {"enabled": false, "text": "旧版覆盖", "image": false}
            }
        })).unwrap().effective();
        let a = cfg.for_group("100");
        assert!(!a.join);
        assert_eq!(a.join_text.0, vec!["一群专属"]);
        assert_eq!(a.mode, "math");
        assert_eq!(a.images, vec!["a.png"]);
        let b = cfg.for_group("200");
        assert!(!b.join);
        assert_eq!(b.join_text.0, vec!["旧版覆盖"]);
        assert!(b.images.is_empty());
    }
}
