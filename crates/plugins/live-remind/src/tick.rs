#![allow(clippy::type_complexity)]
use crate::config::Config;
use crate::probe;
use crate::state::{self, MIN_POLL_SECONDS, Notice, RoomState, State};
use acumen_sdk::PluginContext;
use serde_json::{Value, json};

pub async fn deliver_notices(ctx: &PluginContext, _cfg: &Config, state: &mut State) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    let mut kept: Vec<Notice> = Vec::new();
    for mut notice in state.notices.drain(..) {
        if notice.phone && !notice.phone_done {
            let notify_id = format!("acumen-live-{}", notice.rid);
            match ctx
                .notify(&notify_id, "知微 · 开播提醒", &notice.text)
                .await
            {
                Ok(_) => notes.push(format!("phone:{}", notice.rid)),
                Err(error) => ctx.log("warn", &format!("phone notify failed: {error}")),
            }
            notice.phone_done = true;
        }
        for group in notice.groups.clone() {
            if notice.sent_groups.iter().any(|g| g == &group) {
                continue;
            }
            let op_id = format!("live:{}:{}", notice.id, group);
            let target = match crate::config::live_target(&group, "") {
                Ok(t) => t,
                Err(error) => {
                    ctx.log("warn", &format!("push target {group} invalid: {error}"));
                    continue;
                }
            };
            match ctx
                .send_to_explicit(&target, &notice.text, None, &op_id)
                .await
            {
                Ok(_) => {
                    notice.sent_groups.push(group.clone());
                    notes.push(format!("group:{}:{}", group, notice.rid));
                }
                Err(error) => ctx.log("warn", &format!("push to {group} failed: {error}")),
            }
        }
        let all_groups = notice
            .groups
            .iter()
            .all(|g| notice.sent_groups.iter().any(|s| s == g));
        if !all_groups || !notice.phone_done {
            kept.push(notice);
        }
    }
    state.notices = kept;
    state::save_state(ctx, state).await;
    notes
}

fn build_notice(
    cfg: &Config,
    rid: &str,
    live: bool,
    nickname: Option<&str>,
    now: i64,
    seq: u64,
) -> Option<Notice> {
    let mut groups: Vec<String> = Vec::new();
    let mut display = String::new();
    for target in &cfg.targets {
        for streamer in &target.streamers {
            if streamer.rid.trim() != rid {
                continue;
            }
            if display.is_empty() {
                display = cfg.rendered(
                    if live { &cfg.start_text } else { &cfg.end_text },
                    &streamer.name,
                    rid,
                );
            }
            let g = target.group.trim().to_string();
            if !g.is_empty() && !groups.contains(&g) {
                groups.push(g);
            }
        }
    }
    let text = if display.is_empty() {
        cfg.rendered(
            if live { &cfg.start_text } else { &cfg.end_text },
            nickname.unwrap_or(rid),
            rid,
        )
    } else {
        display
    };
    if text.trim().is_empty() || (groups.is_empty() && !cfg.phone_notifications) {
        return None;
    }
    let state_word = if live { "on" } else { "off" };
    Some(Notice {
        id: format!("{}:{}:{}:{}", rid, state_word, now, seq),
        rid: rid.to_string(),
        live,
        text,
        groups,
        phone: cfg.phone_notifications,
        sent_groups: Vec::new(),
        phone_done: !cfg.phone_notifications,
    })
}

pub async fn run_tick(ctx: &PluginContext, cfg: &Config, force: bool) -> Value {
    let mut state = state::load_state(ctx).await;
    let delivered = deliver_notices(ctx, cfg, &mut state).await;
    let rids = state::unique_rids(cfg);
    if !cfg.enabled || rids.is_empty() {
        state.rooms.clear();
        state::save_state(ctx, &state).await;
        return json!({"ok": true, "skipped": true, "reason": "disabled or no targets", "delivered": delivered});
    }
    let now = state::now_secs();
    let interval = cfg.poll_seconds.max(MIN_POLL_SECONDS) as i64;
    if !force && state.last_poll > 0 && now - state.last_poll < interval {
        return json!({"ok": true, "skipped": true, "next_in": interval - (now - state.last_poll), "delivered": delivered});
    }
    state.last_poll = now;
    let mut results: Vec<(String, Option<bool>, Option<String>, Option<String>)> = Vec::new();
    for rid in &rids {
        match probe::probe_room(ctx, cfg, rid).await {
            Ok(info) => results.push((rid.clone(), Some(info.live), info.nickname, info.title)),
            Err(error) => {
                ctx.log("warn", &format!("probe {rid} failed: {error}"));
                results.push((rid.clone(), None, None, None));
            }
        }
    }
    state.rooms.retain(|rid, _| rids.contains(rid));
    let mut changes: Vec<String> = Vec::new();
    for (rid, live, nickname, title) in &results {
        if let Some(nick) = nickname {
            state.rooms.entry(rid.clone()).or_default().nickname = Some(nick.clone());
        }
        if let Some(t) = title {
            state.rooms.entry(rid.clone()).or_default().title = Some(t.clone());
        }
        match live {
            None => {
                if let Some(room) = state.rooms.get_mut(rid) {
                    room.pending = None;
                }
            }
            Some(value) => {
                if !state.rooms.contains_key(rid) {
                    state.rooms.insert(
                        rid.clone(),
                        RoomState {
                            confirmed: *value,
                            pending: None,
                            at: now,
                            nickname: nickname.clone(),
                            title: title.clone(),
                        },
                    );
                } else {
                    let room = state.rooms.get_mut(rid).unwrap();
                    if *value == room.confirmed {
                        room.pending = None;
                    } else if room.pending == Some(*value) {
                        room.confirmed = *value;
                        room.pending = None;
                        room.at = now;
                        let word = if *value { "on" } else { "off" };
                        changes.push(format!("{}:{}", rid, word));
                        state.seq += 1;
                        if let Some(notice) =
                            build_notice(cfg, rid, *value, nickname.as_deref(), now, state.seq)
                        {
                            state.notices.push(notice);
                        }
                    } else {
                        room.pending = Some(*value);
                    }
                }
            }
        }
    }
    state::save_state(ctx, &state).await;
    let pushed = deliver_notices(ctx, cfg, &mut state).await;
    json!({"ok": true, "polled": results.len(), "changes": changes, "delivered": pushed, "rooms": state.rooms.len()})
}
