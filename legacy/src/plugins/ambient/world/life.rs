//! 生活日志：让他过的日子在终端里看得见。
//!
//! 沙盒里的状态一直往前走，但从前只有打开网页控制台才看得到。这里把它接到
//! `Plugin/Ambient/Life` 这条日志上：换场、睡下、醒来、得病、痊愈、天气变了、
//! 钱进钱出、跟谁聊上了、心里转着什么念头，都会在后台按拍子打一行。
//!
//! 默认开着（见 `[ambient.world] console`）。它只读已经算好的状态，不额外调用模型，
//! 也不改任何数值；合上终端时它仍然照常运行，只是那几行没人看。

use std::sync::{Mutex, OnceLock};

use super::*;

const TARGET: &str = "Plugin/Ambient/Life";

/// 上一次打日志时的样子：只用来认出「变了什么」。
#[derive(Debug, Clone, Default, PartialEq)]
struct Seen {
    date: String,
    block: String,
    asleep: bool,
    attentive: bool,
    weather: String,
    conditions: Vec<String>,
    wallet: String,
    urge: String,
    journal_at: i64,
    printed_at: i64,
}

fn seen() -> &'static Mutex<Option<Seen>> {
    static SEEN: OnceLock<Mutex<Option<Seen>>> = OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(None))
}

fn condition_names(world: &World) -> Vec<String> {
    world
        .body
        .conditions
        .iter()
        .chain(world.psyche.conditions.iter())
        .map(|condition| condition.name.clone())
        .collect()
}

fn snapshot(world: &World, at: i64, view: &View) -> Seen {
    Seen {
        date: schedule::date_of(at),
        block: if view.asleep {
            "睡着".to_string()
        } else {
            view.block.label()
        },
        asleep: view.asleep,
        attentive: view.attentive,
        weather: world.weather.describe(),
        conditions: condition_names(world),
        wallet: world.wallet.describe(),
        urge: if view.urge.want >= 0.35 {
            view.urge.kind.clone()
        } else {
            String::new()
        },
        journal_at: world.journal.last().map_or(0, |entry| entry.at),
        printed_at: at,
    }
}

fn body_line(world: &World, at: i64) -> String {
    let age = world.profile.age(schedule::date(at));
    let mut out = format!(
        "{} 岁，{}cm，{:.1}kg",
        age, world.profile.height_cm as i32, world.body.weight_kg
    );
    let mut bits = world.body.feelings(&world.profile, at);
    bits.extend(world.body.ailments(at));
    bits.extend(world.psyche.conditions.iter().map(|c| c.describe(at)));
    if !bits.is_empty() {
        out.push('；');
        out.push_str(&bits.join("，"));
    }
    out
}

fn hormone_line(world: &World) -> String {
    let endo = &world.endo;
    let mut marked: Vec<String> = [
        ("皮质醇", endo.cortisol),
        ("多巴胺", endo.dopamine),
        ("血清素", endo.serotonin),
        ("催产素", endo.oxytocin),
        ("甲状腺", endo.thyroid),
        ("褪黑素", endo.melatonin),
        ("肾上腺素", endo.adrenaline),
    ]
    .into_iter()
    .filter(|(_, level)| *level >= 1.3 || *level <= 0.7)
    .map(|(name, level)| format!("{name}{level:.2}"))
    .collect();
    if marked.is_empty() {
        marked.push("都在平常范围".into());
    }
    marked.join(" ")
}

fn social_line(world: &World, at: i64) -> String {
    let mut rows: Vec<(f32, String)> = world
        .social
        .groups
        .values()
        .flat_map(|people| {
            people.values().filter_map(|bond| {
                if bond.name.is_empty() || at - bond.last_seen > 7 * 86_400 {
                    return None;
                }
                let mut text = format!("{}（{}", bond.name, social::tier(bond));
                if bond.affinity >= 0.4 {
                    text.push_str("，合得来");
                } else if bond.affinity <= -0.2 {
                    text.push_str("，有点别扭");
                }
                if !bond.last_moment.is_empty() {
                    text.push_str(&format!("，上次聊到「{}」", bond.last_moment));
                }
                text.push('）');
                Some((bond.affinity + bond.familiarity, text))
            })
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    rows.into_iter()
        .take(4)
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("；")
}

/// 启动时先交代一句：是第一次来，还是接上停了一阵的日子，上一次是怎么停的。
pub(crate) fn hello() {
    let (world, config) = {
        let mut store = lock();
        let at = now();
        tick(&mut store, at);
        (store.world.clone(), store.config.clone())
    };
    if !config.console {
        return;
    }
    let session = &world.session;
    if session.starts <= 1 && session.last_offline == 0 {
        return;
    }
    let how = match session.last_exit.as_str() {
        "unclean" => "上次没来得及收尾（被强杀或掉电）",
        "graceful" => "上次是正常停的",
        _ => "上一次停机的记录还空着",
    };
    if session.last_offline > 0 {
        info!(
            target: TARGET,
            "〔回来〕第 {} 次启动，{}；离开了 {}（{} {} → {} {}）",
            session.starts,
            how,
            human_span(session.last_offline),
            schedule::date_of(session.last_offline_from)
                .chars()
                .skip(5)
                .collect::<String>(),
            schedule::clock(schedule::minute_of(session.last_offline_from)),
            schedule::date_of(session.last_offline_to)
                .chars()
                .skip(5)
                .collect::<String>(),
            schedule::clock(schedule::minute_of(session.last_offline_to)),
        );
        if !session.recap.is_empty() {
            info!(target: TARGET, "〔这阵子〕{}", session.recap);
        }
        if session.lost > 0 {
            info!(
                target: TARGET,
                "〔补走〕有 {} 超出了单次补走上限，没有逐分钟重演",
                human_span(session.lost)
            );
        }
    } else {
        info!(target: TARGET, "〔开机〕第 {} 次启动，{}。", session.starts, how);
    }
}

fn full_report(world: &World, config: &WorldConfig, at: i64, view: &View) -> String {
    let minute = schedule::minute_of(at);
    let mut out = format!(
        "〔状态〕{} {} {}｜{}",
        weekday(at),
        schedule::clock(minute),
        schedule::date_of(at),
        view.block.label()
    );
    if view.asleep {
        out.push_str("（睡着）");
    } else if !view.attentive {
        out.push_str("（没在看手机）");
    }
    out.push('\n');
    out.push_str(&format!("  身体：{}\n", body_line(world, at)));
    out.push_str(&format!(
        "  心情：{}（效价 {:.2}，精神头 {:.2}）\n",
        view.emotion, world.psyche.valence, world.psyche.arousal
    ));
    out.push_str(&format!("  激素：{}\n", hormone_line(world)));
    out.push_str(&format!("  天气：{}\n", world.weather.describe()));
    out.push_str(&format!("  钱包：{}\n", world.wallet.describe()));
    let story = if config.background.trim().is_empty() {
        world.story.line()
    } else {
        config.background.trim().chars().take(80).collect()
    };
    if !story.is_empty() {
        out.push_str(&format!("  来历：{story}\n"));
    }
    let social = social_line(world, at);
    if !social.is_empty() {
        out.push_str(&format!("  关系：{social}\n"));
    }
    if let Some(next) = world.plan.upcoming(minute) {
        out.push_str(&format!(
            "  待会儿：{} {}\n",
            schedule::clock(next.at),
            next.text
        ));
    }
    if config.console_thoughts {
        out.push_str(&format!("  心里：{}\n", inner_voice(world, at, view)));
    }
    out.trim_end().to_string()
}

/// 后台巡检每拍调用一次。按 `console` / `console_interval_seconds` 决定打多少。
pub(crate) fn pulse() {
    let (world, config, at) = {
        let mut store = lock();
        let at = now();
        tick(&mut store, at);
        (store.world.clone(), store.config.clone(), at)
    };
    if !config.console {
        return;
    }
    let view = view(&world, at);
    let current = snapshot(&world, at, &view);
    let mut slot = seen()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous = slot.clone();
    let first = previous.is_none();
    let changed = previous
        .as_ref()
        .is_none_or(|old| old.date != current.date || old.block != current.block);
    if first {
        let opening = if world.session.starts > 1 {
            "他把今天的日子接上了"
        } else {
            "他开始今天的日子了"
        };
        info!(target: TARGET, "〔生活〕{opening}。{}", full_report(&world, &config, at, &view));
        if !config.background.trim().is_empty() {
            info!(target: TARGET, "〔来历〕{}", config.background.trim());
        } else if !world.story.brief().is_empty() {
            info!(target: TARGET, "〔来历〕{}", world.story.brief());
        }
        let recent: Vec<&Happening> = world.journal.iter().rev().take(3).collect();
        for entry in recent.into_iter().rev() {
            info!(
                target: TARGET,
                "〔事情〕{}{} {}",
                schedule::date_of(entry.at).chars().skip(5).collect::<String>(),
                schedule::clock(schedule::minute_of(entry.at)),
                entry.text
            );
        }
    } else if changed {
        let old = previous.as_ref().unwrap();
        if old.asleep != current.asleep {
            if current.asleep {
                info!(target: TARGET, "〔睡下〕{} {}", schedule::clock(schedule::minute_of(at)), current.block);
            } else {
                info!(
                    target: TARGET,
                    "〔醒来〕{} {}｜{}｜{}",
                    schedule::clock(schedule::minute_of(at)),
                    current.block,
                    view.emotion,
                    view.feelings.first().cloned().unwrap_or_else(|| "身上还行".into())
                );
            }
        } else {
            info!(
                target: TARGET,
                "〔换场〕{} {}｜{}｜{}",
                schedule::clock(schedule::minute_of(at)),
                current.block,
                view.emotion,
                world.weather.describe()
            );
        }
        if config.console_thoughts {
            info!(target: TARGET, "〔心里〕{}", inner_voice(&world, at, &view));
        }
    }
    if let Some(old) = previous.as_ref() {
        // 新发生的事，一件一行。
        let mut fresh: Vec<&Happening> = world
            .journal
            .iter()
            .filter(|entry| entry.at > old.journal_at)
            .collect();
        if fresh.len() > 6 {
            fresh = fresh.split_off(fresh.len() - 6);
        }
        for entry in fresh {
            info!(
                target: TARGET,
                "〔事情〕{} {}",
                schedule::clock(schedule::minute_of(entry.at)),
                entry.text
            );
        }
        // 得病、痊愈。
        for name in &current.conditions {
            if !old.conditions.contains(name) {
                info!(target: TARGET, "〔身体〕得上了：{name}");
            }
        }
        for name in &old.conditions {
            if !current.conditions.contains(name) {
                info!(target: TARGET, "〔身体〕好了：{name}");
            }
        }
        if old.weather != current.weather {
            info!(target: TARGET, "〔天气〕{}", current.weather);
        }
        if old.attentive != current.attentive {
            if current.attentive {
                info!(target: TARGET, "〔手机〕他掏出了手机，看了一眼群");
            } else {
                info!(target: TARGET, "〔手机〕他把手机放下了");
            }
        }
        if old.wallet != current.wallet {
            info!(target: TARGET, "〔钱包〕{}", current.wallet);
        }
        if old.urge.is_empty() && !current.urge.is_empty() {
            info!(
                target: TARGET,
                "〔念头〕想找人说话了：{}（{}）",
                view.urge.reason,
                current.urge
            );
        }
        // 隔一阵打一份完整的。事情多的时候不重复，省得日志淹掉；写 0 就只在事情发生时打。
        let interval = config.console_interval_seconds;
        if interval > 0 && at - old.printed_at >= interval as i64 {
            info!(target: TARGET, "{}", full_report(&world, &config, at, &view));
        }
    }
    *slot = Some(current);
}

/// 关系上的变化也打一行：被谁叫了、被谁接住了、跟谁聊上了。
pub(crate) fn social_note(group: &str, name: &str, kind: Bond, moment: &str) {
    if !lock().config.console || name.trim().is_empty() {
        return;
    }
    let what = match kind {
        Bond::Called => "叫了他",
        Bond::Replied => "接住了他的话",
        Bond::Exchanged => "跟他聊上了",
        Bond::Ignored => "没理他",
        Bond::Seen => return,
    };
    if moment.trim().is_empty() {
        info!(target: TARGET, "〔关系〕{name} {what}（{group}）");
    } else {
        info!(
            target: TARGET,
            "〔关系〕{name} {what}（{group}）：{}",
            moment.trim().chars().take(30).collect::<String>()
        );
    }
}
