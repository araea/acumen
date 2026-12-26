use crate::model::Rule;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Gate {
    rules: HashMap<(String, u32), Instant>,
    users: HashMap<(String, String, u32), Instant>,
    minute: HashMap<String, VecDeque<Instant>>,
}

fn wait_text(secs: u64) -> String {
    if secs >= 60 {
        return format!("{} 分 {} 秒", secs / 60, secs % 60);
    }
    format!("{} 秒", secs)
}

impl Gate {
    pub fn hold(
        &mut self,
        place: &str,
        user: &str,
        rule: &Rule,
        cfg: &crate::Config,
    ) -> Option<String> {
        let limits = &cfg.limits;
        let cooldown =
            Duration::from_secs(rule.cooldown_seconds.unwrap_or(limits.cooldown_seconds));
        let key = (place.to_string(), rule.id);
        if let Some(at) = self.rules.get(&key) {
            if let Some(left) = cooldown.checked_sub(at.elapsed()) {
                if !left.is_zero() {
                    return Some(format!(
                        "这条规则在这里刚回过，{}后才会再回",
                        wait_text(left.as_secs().max(1))
                    ));
                }
            }
        }
        let ukey = (place.to_string(), user.to_string(), rule.id);
        let ugap = Duration::from_secs(limits.user_cooldown_seconds);
        if let Some(at) = self.users.get(&ukey) {
            if let Some(left) = ugap.checked_sub(at.elapsed()) {
                if !left.is_zero() {
                    return Some(format!(
                        "同一个人刚问过，{}后才会再回他",
                        wait_text(left.as_secs().max(1))
                    ));
                }
            }
        }
        let window = self.minute.entry(place.to_string()).or_default();
        window.retain(|at| at.elapsed() < Duration::from_secs(60));
        if limits.per_minute > 0 && window.len() >= limits.per_minute as usize {
            let left = window
                .front()
                .map(|at| Duration::from_secs(60).saturating_sub(at.elapsed()))
                .unwrap_or_default();
            return Some(format!(
                "这一分钟回得够多了，{}后再回",
                wait_text(left.as_secs().max(1))
            ));
        }
        None
    }

    pub fn pass(&mut self, place: &str, user: &str, rule: &Rule, cfg: &crate::Config) {
        let limits = &cfg.limits;
        let longest = Duration::from_secs(
            limits
                .cooldown_seconds
                .max(limits.user_cooldown_seconds)
                .max(rule.cooldown_seconds.unwrap_or(0))
                .max(60),
        );
        if self.rules.len() + self.users.len() > 4096 {
            self.rules.retain(|_, at| at.elapsed() < longest);
            self.users.retain(|_, at| at.elapsed() < longest);
            self.minute.retain(|_, window| {
                window
                    .back()
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
            });
        }
        let now = Instant::now();
        self.minute
            .entry(place.to_string())
            .or_default()
            .push_back(now);
        self.rules.insert((place.to_string(), rule.id), now);
        self.users
            .insert((place.to_string(), user.to_string(), rule.id), now);
    }
}

pub fn gate() -> std::sync::MutexGuard<'static, Gate> {
    static GATE: OnceLock<Mutex<Gate>> = OnceLock::new();
    GATE.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
