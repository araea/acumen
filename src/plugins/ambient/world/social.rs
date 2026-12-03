//! 社交：他在每个群里跟每个人是什么关系。
//!
//! 记忆里那句印象（`satori_memo`）是他自己写的；这里是他没写下来、但真打过的交道：
//! 有多熟、合不合得来、信不信得过、呛过几回、上次说话是什么时候、斗过几回图。
//! 全部由真实往来累出来——被人 @、被人接住话、自己回了谁、说了没人理——不花一分钱。
//!
//! 往提示词里只摆眼前这几个人的一句关系（「小渔：挺熟，聊得来，昨晚还戳过你」），
//! 以及想找人说话时该找谁。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 跟一个人的关系。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Bond {
    pub name: String,
    /// 合不合得来，−1 … +1。
    pub affinity: f32,
    /// 有多熟，0–1。
    pub familiarity: f32,
    /// 信不信得过，0–1。
    pub trust: f32,
    /// 呛过几回累积的不痛快，0–1，会慢慢散。
    pub friction: f32,
    pub exchanges: u32,
    pub ignored: u32,
    pub called_me: u32,
    pub first_seen: i64,
    pub last_seen: i64,
    pub last_talk: i64,
}

/// 怎么样的一下来。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    /// 他 @ 或引用了我。
    Called,
    /// 我说了话，九十秒内他接住了。
    Replied,
    /// 我回了他一句。
    Exchanged,
    /// 我说了话，五分钟没人理。
    Ignored,
    /// 露面。
    Seen,
}

/// 每个群 → 每个人 → 关系。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Social {
    pub groups: HashMap<String, HashMap<String, Bond>>,
}

impl Social {
    pub(crate) fn note(&mut self, group: &str, user: &str, name: &str, kind: Kind, at: i64) {
        if user.is_empty() {
            return;
        }
        let bond = self
            .groups
            .entry(group.to_string())
            .or_default()
            .entry(user.to_string())
            .or_insert_with(|| Bond {
                first_seen: at,
                ..Bond::default()
            });
        if !name.trim().is_empty() {
            bond.name = name.trim().chars().take(32).collect();
        }
        bond.last_seen = bond.last_seen.max(at);
        if bond.first_seen == 0 {
            bond.first_seen = at;
        }
        match kind {
            Kind::Called => {
                bond.called_me += 1;
                bond.affinity += 0.03;
                bond.familiarity += 0.04;
                bond.trust += 0.02;
                bond.last_talk = at;
            }
            Kind::Replied => {
                bond.exchanges += 1;
                bond.affinity += 0.06;
                bond.familiarity += 0.05;
                bond.trust += 0.03;
                bond.friction = (bond.friction - 0.08).max(0.0);
                bond.last_talk = at;
            }
            Kind::Exchanged => {
                bond.exchanges += 1;
                bond.familiarity += 0.03;
                bond.last_talk = at;
            }
            Kind::Ignored => {
                bond.ignored += 1;
                bond.friction = (bond.friction + 0.03).min(1.0);
                bond.affinity -= 0.01;
            }
            Kind::Seen => {}
        }
        bond.affinity = bond.affinity.clamp(-1.0, 1.0);
        bond.familiarity = bond.familiarity.min(1.0);
        bond.trust = bond.trust.min(1.0);
    }

    /// 摆进提示词的那几句：只说眼前开过口的人。
    pub(crate) fn brief(&self, group: &str, present: &[(String, String)], now: i64) -> String {
        let Some(people) = self.groups.get(group) else {
            return String::new();
        };
        let mut lines = Vec::new();
        for (user, name) in present {
            let Some(bond) = people.get(user) else {
                continue;
            };
            if bond.familiarity < 0.12 && bond.affinity <= 0.0 {
                continue;
            }
            let mut parts = vec![tier(bond).to_string()];
            if bond.affinity >= 0.7 {
                parts.push("关系很铁".to_string());
            } else if bond.affinity >= 0.4 {
                parts.push("合得来".to_string());
            } else if bond.affinity <= -0.3 {
                parts.push("有点看不惯他".to_string());
            }
            if bond.trust >= 0.6 {
                parts.push("信得过".to_string());
            }
            if bond.friction >= 0.3 {
                parts.push("最近呛过几句".to_string());
            }
            if bond.last_talk > 0 {
                let gap = now - bond.last_talk;
                if gap < 86_400 {
                    parts.push(format!(
                        "{}还说过话",
                        crate::plugins::oai::chat::memory::ago(gap)
                    ));
                }
            }
            lines.push(format!(
                "{}：{}",
                if name.is_empty() { &bond.name } else { name },
                parts.join("，")
            ));
            if lines.len() >= 4 {
                break;
            }
        }
        if lines.is_empty() {
            return String::new();
        }
        format!("你跟眼前这几个人的关系：{}\n", lines.join("；"))
    }

    /// 想找人说话时该找谁：最近一天里露过面、合得来的那一个。
    pub(crate) fn warmest(&self, group: &str, now: i64) -> Option<Bond> {
        let people = self.groups.get(group)?;
        people
            .iter()
            .filter(|(_, bond)| now - bond.last_seen < 86_400 && bond.familiarity >= 0.15)
            .max_by(|(_, a), (_, b)| {
                (a.affinity + a.familiarity * 0.5).total_cmp(&(b.affinity + b.familiarity * 0.5))
            })
            .map(|(_, bond)| bond.clone())
    }
}

fn tier(bond: &Bond) -> &'static str {
    match bond.familiarity {
        v if v < 0.15 => "还叫不上来",
        v if v < 0.35 => "眼熟",
        v if v < 0.6 => "熟人",
        _ => "老熟人",
    }
}
