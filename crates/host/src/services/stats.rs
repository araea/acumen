//! 统计查询引擎（物化增量层）。
//!
//! 所有消息量/字数/消息类型/回复/小时活跃度均从 `stats_daily_agg`、`stats_hour_agg`、
//! `stats_reply_agg` 读取，只对不足一整天的窗口边界回原始表；艾特与禁言走各自的窄表。
//! 单次查询在一小块事实集上趟一遍算完全部榜单、走势与个人指标，不再对 messages 做十余次全表扫。

use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::Worker;
use crate::services::{require_grant, require_perm};
use acumen_contract::{ConversationKind, strip_private_prefix};
use acumen_proto::ProtoError;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

const BJ_OFFSET: i64 = 8 * 3600;

/// 精确状态缓存：键包含 messages 的 MAX(id)，任何新消息立即失效，零陈旧读。
static STATS_CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<String, (std::time::Instant, Value)>>> =
    std::sync::OnceLock::new();
const CACHE_TTL_MS: u64 = 20_000;
const CACHE_MAX: usize = 64;
const DAY: i64 = 86400;

fn bj_day(ts: i64) -> i64 {
    (ts + BJ_OFFSET).div_euclid(DAY)
}

fn bj_hour(ts: i64) -> i64 {
    (ts + BJ_OFFSET).div_euclid(3600)
}

fn day_start(day: i64) -> i64 {
    day * DAY - BJ_OFFSET
}

fn day_end(day: i64) -> i64 {
    day_start(day + 1)
}

fn hour_start(hour: i64) -> i64 {
    hour * 3600 - BJ_OFFSET
}

fn hour_end(hour: i64) -> i64 {
    hour_start(hour + 1)
}

/// Howard Hinnant civil-from-days，无 chrono 依赖。
fn day_to_str(days: i64) -> String {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn month_key(days: i64) -> String {
    day_to_str(days)[..7].to_string()
}

#[derive(Clone, Default)]
struct Fact {
    group: String,
    user: String,
    day: i64,
    cnt: i64,
    chars: i64,
    text_cnt: i64,
    image_cnt: i64,
    voice_cnt: i64,
    video_cnt: i64,
    anim_cnt: i64,
    face_cnt: i64,
    reply_cnt: i64,
}

#[derive(Clone, Default)]
struct Totals {
    cnt: i64,
    chars: i64,
    text_cnt: i64,
    image_cnt: i64,
    voice_cnt: i64,
    video_cnt: i64,
    anim_cnt: i64,
    face_cnt: i64,
    reply_cnt: i64,
    active_days: HashSet<i64>,
}

impl Totals {
    fn add(&mut self, f: &Fact) {
        self.cnt += f.cnt;
        self.chars += f.chars;
        self.text_cnt += f.text_cnt;
        self.image_cnt += f.image_cnt;
        self.voice_cnt += f.voice_cnt;
        self.video_cnt += f.video_cnt;
        self.anim_cnt += f.anim_cnt;
        self.face_cnt += f.face_cnt;
        self.reply_cnt += f.reply_cnt;
        if f.cnt > 0 {
            self.active_days.insert(f.day);
        }
    }
    fn to_types(&self) -> Value {
        json!({
            "text": self.text_cnt, "image": self.image_cnt, "voice": self.voice_cnt,
            "video": self.video_cnt, "anim_emoji": self.anim_cnt, "face": self.face_cnt,
        })
    }
}

fn agg_scope(
    login_filter: &str,
    peer_channel: Option<&str>,
    scope_group: Option<&str>,
    cross_scope: bool,
    grant: &Grant,
    self_id: &str,
    req_user: Option<&str>,
    prefix: &str,
) -> (String, Vec<SqlVal>) {
    let mut w = String::new();
    let mut a: Vec<SqlVal> = Vec::new();
    let col = |name: &str| {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}.{name}")
        }
    };
    if !login_filter.is_empty() {
        w.push_str(&format!(" AND {}login_id = ?", col("")));
        a.push(SqlVal::Text(login_filter.to_string()));
    }
    if let Some(channel) = peer_channel {
        w.push_str(&format!(" AND {}channel_id = ?", col("")));
        a.push(SqlVal::Text(channel.to_string()));
        if let Some(group) = scope_group {
            w.push_str(&format!(" AND {}group_id = ?", col("")));
            a.push(SqlVal::Text(group.to_string()));
        }
    } else if cross_scope {
        w.push_str(&format!(" AND {}group_id != ''", col("")));
        if let Some(group) = scope_group {
            w.push_str(&format!(" AND {}group_id = ?", col("")));
            a.push(SqlVal::Text(group.to_string()));
        }
    } else if let Some(group) = grant.group_id.as_deref() {
        w.push_str(&format!(" AND {}group_id = ?", col("")));
        a.push(SqlVal::Text(group.to_string()));
    } else {
        w.push_str(&format!(" AND {}channel_id = ?", col("")));
        a.push(SqlVal::Text(grant.channel_id.clone()));
    }
    if !self_id.is_empty() {
        w.push_str(&format!(" AND {}user_id != ?", col("")));
        a.push(SqlVal::Text(self_id.to_string()));
    }
    if let Some(user) = req_user {
        w.push_str(&format!(" AND {}user_id = ?", col("")));
        a.push(SqlVal::Text(user.to_string()));
    }
    (w, a)
}

fn mention_scope(
    login_filter: &str,
    grant: &Grant,
    scope_group: Option<&str>,
    cross_scope: bool,
    self_id: &str,
) -> (String, Vec<SqlVal>) {
    let mut w = String::from(" WHERE ts >= ? AND ts < ?");
    let mut a = vec![SqlVal::Int(0), SqlVal::Int(0)]; // 调用方替换前两位
    if !login_filter.is_empty() {
        w.push_str(" AND login_id = ?");
        a.push(SqlVal::Text(login_filter.to_string()));
    }
    if let Some(group) = scope_group {
        w.push_str(" AND group_id = ?");
        a.push(SqlVal::Text(group.to_string()));
    } else if !cross_scope {
        w.push_str(" AND channel_id = ?");
        a.push(SqlVal::Text(grant.channel_id.clone()));
    }
    if !self_id.is_empty() {
        w.push_str(" AND from_user != ? AND to_user != ?");
        a.push(SqlVal::Text(self_id.to_string()));
        a.push(SqlVal::Text(self_id.to_string()));
    }
    (w, a)
}

fn facts_for_range(
    app: &App,
    since: i64,
    before: i64,
    agg_where: &str,
    agg_args: &[SqlVal],
    raw_where: &str,
    raw_args: &[SqlVal],
) -> (Vec<Fact>, usize, usize) {
    let d0 = bj_day(since);
    let d1 = bj_day(before - 1);
    if d1 < d0 {
        return (Vec::new(), 0, 0);
    }
    let mut full_days: Vec<i64> = Vec::new();
    let mut partial_days: Vec<i64> = Vec::new();
    for d in d0..=d1.max(d0).min(d0 + 4000) {
        if day_start(d) >= since && day_end(d) <= before {
            full_days.push(d);
        } else {
            partial_days.push(d);
        }
    }
    let mut facts: Vec<Fact> = Vec::new();
    let mut agg_rows = 0usize;
    let mut raw_rows = 0usize;
    if !full_days.is_empty() {
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Int(d0));
        args.push(SqlVal::Int(d1));
        let sql = format!(
            "SELECT COALESCE(group_id,''), COALESCE(user_id,''), day,
                    SUM(cnt), SUM(chars), SUM(text_cnt), SUM(image_cnt), SUM(voice_cnt),
                    SUM(video_cnt), SUM(anim_cnt), SUM(face_cnt), SUM(reply_cnt)
             FROM stats_daily_agg {agg_where} AND day >= ? AND day <= ?
             GROUP BY COALESCE(group_id,''), COALESCE(user_id,''), day"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                let day = r[2].as_i64();
                if !full_days.contains(&day) {
                    continue;
                }
                facts.push(Fact {
                    group: r[0].as_str().to_string(),
                    user: r[1].as_str().to_string(),
                    day,
                    cnt: r[3].as_i64(),
                    chars: r[4].as_i64(),
                    text_cnt: r[5].as_i64(),
                    image_cnt: r[6].as_i64(),
                    voice_cnt: r[7].as_i64(),
                    video_cnt: r[8].as_i64(),
                    anim_cnt: r[9].as_i64(),
                    face_cnt: r[10].as_i64(),
                    reply_cnt: r[11].as_i64(),
                });
                agg_rows += 1;
            }
        }
    }
    if !partial_days.is_empty() {
        // 最多两个边界日：逐日走时间索引，精确按秒裁剪，绝不扫整个区间。
        let sql = format!(
            "SELECT COALESCE(group_id,''), COALESCE(user_id,''), CAST((timestamp + {BJ_OFFSET}) / {DAY} AS INTEGER),
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN COALESCE(msg_chars,0) > 0 THEN msg_chars ELSE LENGTH(COALESCE(text,'')) END),0),
                    COALESCE(SUM(CASE WHEN COALESCE(image_count,0) = 0 AND COALESCE(is_anim,0) = 0
                        AND CASE WHEN COALESCE(msg_chars,0) > 0 THEN msg_chars ELSE LENGTH(COALESCE(text,'')) END > 0
                        THEN 1 ELSE 0 END),0),
                    COALESCE(SUM(MAX(0, COALESCE(image_count,0) - COALESCE(is_anim,0))),0),
                    COALESCE(SUM(COALESCE(is_voice,0)),0),
                    COALESCE(SUM(COALESCE(is_video,0)),0),
                    COALESCE(SUM(COALESCE(is_anim,0)),0),
                    COALESCE(SUM(COALESCE(face_count,0)),0),
                    COALESCE(SUM(CASE WHEN COALESCE(reply_user,'') != '' THEN 1 ELSE 0 END),0)
             FROM messages {raw_where} AND timestamp >= ? AND timestamp < ?
             GROUP BY COALESCE(group_id,''), COALESCE(user_id,''), CAST((timestamp + {BJ_OFFSET}) / {DAY} AS INTEGER)"
        );
        for d in &partial_days {
            let lo = since.max(day_start(*d));
            let hi = before.min(day_end(*d));
            if lo >= hi { continue; }
            let mut args = raw_args.to_vec();
            args.push(SqlVal::Int(lo));
            args.push(SqlVal::Int(hi));
            if let Ok(rows) = app.db.query(&sql, &args) {
                for r in rows {
                    facts.push(Fact {
                        group: r[0].as_str().to_string(),
                        user: r[1].as_str().to_string(),
                        day: r[2].as_i64(),
                        cnt: r[3].as_i64(),
                        chars: r[4].as_i64(),
                        text_cnt: r[5].as_i64(),
                        image_cnt: r[6].as_i64(),
                        voice_cnt: r[7].as_i64(),
                        video_cnt: r[8].as_i64(),
                        anim_cnt: r[9].as_i64(),
                        face_cnt: r[10].as_i64(),
                        reply_cnt: r[11].as_i64(),
                    });
                    raw_rows += 1;
                }
            }
        }
    }
    (facts, agg_rows, raw_rows)
}

fn hourly_counts(
    app: &App,
    since: i64,
    before: i64,
    agg_where: &str,
    agg_args: &[SqlVal],
    raw_where: &str,
    raw_args: &[SqlVal],
) -> Vec<i64> {
    let mut out = vec![0i64; 24];
    let h0 = bj_hour(since);
    let h1 = bj_hour(before - 1);
    if h1 < h0 {
        return out;
    }
    let mut partial_hours: Vec<i64> = Vec::new();
    for h in h0..=h1.min(h0 + 10000) {
        if hour_start(h) < since || hour_end(h) > before {
            partial_hours.push(h);
        }
    }
    if h1 - h0 + 1 > partial_hours.len() as i64 {
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Int(h0));
        args.push(SqlVal::Int(h1));
        let sql = format!(
            "SELECT hour, SUM(cnt) FROM stats_hour_agg {agg_where} AND hour >= ? AND hour <= ? GROUP BY hour"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                if !partial_hours.contains(&r[0].as_i64()) {
                    let slot = r[0].as_i64().rem_euclid(24) as usize;
                    out[slot] += r[1].as_i64();
                }
            }
        }
    }
    for (lo, hi) in [(since, before.min(hour_end(h0))), (hour_start(h1).max(since), before)] {
        if lo >= hi {
            continue;
        }
        let mut args = raw_args.to_vec();
        args.push(SqlVal::Int(lo));
        args.push(SqlVal::Int(hi));
        let sql = format!(
            "SELECT CAST((timestamp + {BJ_OFFSET}) / 3600 AS INTEGER), COUNT(*)
             FROM messages {raw_where} AND timestamp >= ? AND timestamp < ?
             GROUP BY CAST((timestamp + {BJ_OFFSET}) / 3600 AS INTEGER)"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                out[r[0].as_i64().rem_euclid(24) as usize] += r[1].as_i64();
            }
        }
    }
    out
}

fn reply_counts(
    app: &App,
    since: i64,
    before: i64,
    agg_where: &str,
    agg_args: &[SqlVal],
    raw_where: &str,
    raw_args: &[SqlVal],
    self_id: &str,
) -> (BTreeMap<String, i64>, BTreeMap<String, i64>) {
    // 被回复：stats_reply_agg + 边界日 raw
    let d0 = bj_day(since);
    let d1 = bj_day(before - 1);
    let mut full_days: Vec<i64> = Vec::new();
    let mut partial_days: Vec<i64> = Vec::new();
    for d in d0..=d1.max(d0).min(d0 + 4000) {
        if day_start(d) >= since && day_end(d) <= before {
            full_days.push(d);
        } else {
            partial_days.push(d);
        }
    }
    let mut received: BTreeMap<String, i64> = BTreeMap::new();
    if !full_days.is_empty() {
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Int(d0));
        args.push(SqlVal::Int(d1));
        if !self_id.is_empty() {
            args.push(SqlVal::Text(self_id.to_string()));
        }
        let extra = if self_id.is_empty() {
            String::new()
        } else {
            " AND user_id != ?".to_string()
        };
        let sql = format!(
            "SELECT COALESCE(user_id,''), SUM(cnt) FROM stats_reply_agg {agg_where}{extra}
             AND day >= ? AND day <= ? GROUP BY COALESCE(user_id,'')"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                if r[0].as_str().is_empty() {
                    continue;
                }
                *received.entry(r[0].as_str().to_string()).or_default() += r[1].as_i64();
            }
        }
    }
    if !partial_days.is_empty() {
        let extra = if self_id.is_empty() {
            String::new()
        } else {
            " AND reply_user != ?".to_string()
        };
        let sql = format!(
            "SELECT reply_user, COUNT(*) FROM messages {raw_where} AND reply_user != ''
             AND reply_user != COALESCE(user_id, ''){extra} AND timestamp >= ? AND timestamp < ?
             GROUP BY reply_user"
        );
        for d in &partial_days {
            let lo = since.max(day_start(*d));
            let hi = before.min(day_end(*d));
            if lo >= hi { continue; }
            let mut args = raw_args.to_vec();
            if !self_id.is_empty() {
                args.push(SqlVal::Text(self_id.to_string()));
            }
            args.push(SqlVal::Int(lo));
            args.push(SqlVal::Int(hi));
            if let Ok(rows) = app.db.query(&sql, &args) {
                for r in rows {
                    if r[0].as_str().is_empty() { continue; }
                    *received.entry(r[0].as_str().to_string()).or_default() += r[1].as_i64();
                }
            }
        }
    }
    let given: BTreeMap<String, i64> = BTreeMap::new();
    (given, received)
}

fn rank_vec(map: &BTreeMap<String, i64>, limit: usize) -> Vec<Value> {
    let mut rows: Vec<(String, i64)> = map.iter().map(|(k, v)| (k.clone(), *v)).collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(limit);
    rows.into_iter()
        .map(|(user_id, count)| json!({"user_id": user_id, "count": count}))
        .collect()
}

#[derive(Clone)]
pub(crate) struct BanEvent {
    pub(crate) user_id: String,
    pub(crate) operator_id: String,
    pub(crate) time: i64,
    pub(crate) duration: i64,
}

#[derive(Clone, Default)]
pub(crate) struct BanTally {
    person_id: String,
    times: i64,
    secs: i64,
    longest: i64,
    declared: i64,
    undeclared: i64,
    unknown: i64,
}

impl BanTally {
    fn to_json(&self) -> Value {
        json!({"user_id": self.person_id, "times": self.times, "secs": self.secs,
            "longest": self.longest, "declared": self.declared,
            "undeclared": self.undeclared, "unknown": self.unknown})
    }
}

pub(crate) struct BanBoard {
    pub(crate) rows: Vec<BanTally>,
    pub(crate) unattributed: i64,
    pub(crate) cut_short: i64,
    pub(crate) ongoing: i64,
    pub(crate) unknown_duration: i64,
}

/// 一次遍历同时得到「被禁言」与「管理员」两本账（V1 terms() 口径）。
pub(crate) fn bans_tally(events: &[BanEvent], start: i64, end: i64) -> (BanBoard, BanBoard) {
    fn tally(events: &[BanEvent], start: i64, end: i64, by_member: bool) -> BanBoard {
        let mut rows: BTreeMap<String, BanTally> = BTreeMap::new();
        let mut unattributed = 0i64;
        let mut cut_short = 0i64;
        let mut ongoing = 0i64;
        let mut unknown_duration = 0i64;
        let mut i = 0usize;
        while i < events.len() {
            let mut j = i + 1;
            while j < events.len() && events[j].user_id == events[i].user_id {
                j += 1;
            }
            for k in i..j {
                let event = &events[k];
                if event.duration == 0 || event.time < start || event.time >= end {
                    continue;
                }
                let next = if k + 1 < j { Some(&events[k + 1]) } else { None };
                let real_end: Option<i64> = match event.duration {
                    -1 => next.filter(|n| n.duration == 0).map(|n| n.time),
                    declared => {
                        let expires = event.time.saturating_add(declared);
                        Some(next.map_or(expires, |n| n.time.min(expires)))
                    }
                };
                let served = real_end.map(|re| (re.min(end) - event.time).max(0));
                let cut = match (event.duration, real_end) {
                    (-1, _) | (_, None) => false,
                    (declared, Some(re)) => re < event.time.saturating_add(declared),
                };
                let person = if by_member {
                    event.user_id.clone()
                } else {
                    if event.operator_id.is_empty()
                        || event.operator_id == "0"
                        || event.operator_id == event.user_id
                    {
                        unattributed += 1;
                        continue;
                    }
                    event.operator_id.clone()
                };
                let row = rows.entry(person.clone()).or_insert_with(|| BanTally {
                    person_id: person,
                    ..Default::default()
                });
                row.times += 1;
                if cut {
                    cut_short += 1;
                }
                if real_end.is_some_and(|re| re > end) {
                    ongoing += 1;
                }
                if event.duration > 0 {
                    row.declared += event.duration;
                } else {
                    row.undeclared += 1;
                    unknown_duration += 1;
                }
                match served {
                    Some(secs) => {
                        row.secs += secs;
                        row.longest = row.longest.max(secs);
                    }
                    None => row.unknown += 1,
                }
            }
            i = j;
        }
        let mut rows: Vec<BanTally> = rows.into_values().collect();
        rows.sort_by(|a, b| b.times.cmp(&a.times).then_with(|| b.secs.cmp(&a.secs)));
        BanBoard { rows, unattributed, cut_short, ongoing, unknown_duration }
    }
    (tally(events, start, end, true), tally(events, start, end, false))
}

fn sort_bans(rows: Vec<BanTally>, key: &str) -> Vec<Value> {
    let mut rows = rows;
    match key {
        "secs" => rows.sort_by(|a, b| b.secs.cmp(&a.secs).then_with(|| b.times.cmp(&a.times))),
        "longest" => rows.sort_by(|a, b| b.longest.cmp(&a.longest).then_with(|| b.secs.cmp(&a.secs))),
        "declared" => rows.sort_by(|a, b| b.declared.cmp(&a.declared).then_with(|| b.secs.cmp(&a.secs))),
        _ => rows.sort_by(|a, b| b.times.cmp(&a.times).then_with(|| b.secs.cmp(&a.secs))),
    }
    rows.iter().map(BanTally::to_json).collect()
}

fn day_buckets(facts: &[Fact]) -> BTreeMap<i64, Totals> {
    let mut out: BTreeMap<i64, Totals> = BTreeMap::new();
    for f in facts {
        out.entry(f.day).or_default().add(f);
    }
    out
}

fn day_label(days: i64, monthly: bool) -> String {
    if monthly { month_key(days) } else { day_to_str(days) }
}

pub(crate) async fn stats_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let started = Instant::now();
    require_perm(worker, "history_read")?;
    let cache = STATS_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let max_id = app.db.query("SELECT COALESCE(MAX(id), 0) FROM messages", &[])
        .ok().and_then(|r| r.first().and_then(|v| v.first()).map(|v| v.as_i64())).unwrap_or(0);
    let cache_key = format!("{}|{}|{}|{}|{}", max_id,
        worker.manifest.id, params, worker.feature, app.db.path().display());
    if let Ok(guard) = cache.lock()
        && let Some((ts, hit)) = guard.get(&cache_key)
        && ts.elapsed().as_millis() < CACHE_TTL_MS as u128
    {
        return Ok(hit.clone());
    }
    let _ = app.db.ensure_stats_agg();
    let grant = require_grant(app, worker, &params)?;
    let now = crate::util::now_secs();
    let since = params.get("since").and_then(Value::as_i64).unwrap_or(now - 7 * DAY);
    let before = params.get("before").and_then(Value::as_i64).unwrap_or(now + 1);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 100) as i64;
    let detail = params.get("detail").and_then(Value::as_bool).unwrap_or(false);
    let include_prev = params.get("include_prev").and_then(Value::as_bool).unwrap_or(false);
    let include_mine = params.get("include_mine").and_then(Value::as_bool).unwrap_or(false);
    let include_guilds = params.get("include_guilds").and_then(Value::as_bool).unwrap_or(false);
    let monthly = params.get("bucket").and_then(Value::as_str) == Some("month");
    let ban_sort = params.get("ban_sort").and_then(Value::as_str).unwrap_or("times");
    let broadcast = worker.manifest.requires_permission("broadcast");
    let scope_param = params.get("scope").and_then(Value::as_str).unwrap_or("");
    let scope_all = scope_param == "all";
    let scope_user = scope_param == "user";
    if scope_all && !broadcast {
        return Err(ProtoError::new("permission_denied", "all-group stats requires broadcast permission"));
    }
    let mut req_user = params
        .get("user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if scope_user && req_user.is_none() {
        req_user = Some(grant.actor.user_id.clone());
    }
    if let Some(user) = &req_user
        && !broadcast
        && user != &grant.actor.user_id
    {
        return Err(ProtoError::new("permission_denied", "stats for another user requires broadcast"));
    }
    let cross_scope = scope_all || scope_user;
    let catalog = app.platform_catalog();
    let peer_channel: Option<String> = match (
        params.get("peer_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()),
        params.get("target_kind").and_then(Value::as_str),
    ) {
        (Some(peer), Some(kind)) => {
            let kind = ConversationKind::parse(kind).unwrap_or(ConversationKind::Group);
            let platform_raw = params
                .get("platform")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&grant.platform);
            let platform = catalog.canonical_or_lower(platform_raw);
            Some(match catalog.profile(&platform) {
                Some(profile) => profile.wire_channel(kind, peer),
                None => match kind {
                    ConversationKind::Group => peer.to_string(),
                    ConversationKind::Private => strip_private_prefix(peer).to_string(),
                },
            })
        }
        _ => None,
    };
    if let Some(ch) = peer_channel.as_deref()
        && !broadcast
    {
        let same = ch == grant.channel_id
            || grant.group_id.as_deref() == Some(ch)
            || (grant.group_id.is_none()
                && strip_private_prefix(ch) == strip_private_prefix(&grant.channel_id));
        if !same {
            return Err(ProtoError::new("cross_scope_denied", "stats query outside grant channel"));
        }
    }
    let login_filter = if broadcast {
        params.get("login_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
            .map(str::to_string).unwrap_or_else(|| grant.login_id.clone())
    } else {
        grant.login_id.clone()
    };
    let mut scope_group: Option<String> = None;
    if let Some(channel) = peer_channel.as_deref() {
        scope_group = params.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty())
            .map(str::to_string).or_else(|| {
                if params.get("target_kind").and_then(Value::as_str).and_then(ConversationKind::parse)
                    == Some(ConversationKind::Group)
                {
                    Some(channel.to_string())
                } else { None }
            });
    } else if cross_scope {
        if scope_all
            && let Some(group) = params.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty())
        {
            scope_group = Some(group.to_string());
        }
    } else if let Some(group) = &grant.group_id {
        if let Some(req) = params.get("group_id").and_then(Value::as_str)
            && req != group
        {
            return Err(ProtoError::new("cross_scope_denied", "stats query outside grant group"));
        }
        scope_group = Some(group.clone());
    } else {
        let req = params.get("channel_id").and_then(Value::as_str).filter(|s| !s.is_empty());
        let channel = req.unwrap_or(&grant.channel_id);
        if !grant.channel_id.is_empty() && channel != grant.channel_id {
            return Err(ProtoError::new("cross_scope_denied", "stats query outside grant channel"));
        }
    }
    let self_id = grant.self_id.clone();
    let (mut scope_sql, agg_args) = agg_scope(
        &login_filter, peer_channel.as_deref(), scope_group.as_deref(), cross_scope,
        &grant, &self_id, req_user.as_deref(), "",
    );
    scope_sql.insert_str(0, " WHERE 1=1");
    let agg_where = scope_sql.clone();
    let raw_where = agg_where.clone();
    let prof = std::env::var("ACUMEN_STATS_PROFILE").is_ok();
    let pt = Instant::now();
    let (facts, agg_rows, raw_rows) = facts_for_range(
        app, since, before, &agg_where, &agg_args, &raw_where, &agg_args,
    );
    if prof { eprintln!("PROF facts {}ms agg={} raw={}", pt.elapsed().as_millis(), agg_rows, raw_rows); }
    let pt = Instant::now();
    let mut user_totals: BTreeMap<String, Totals> = BTreeMap::new();
    let mut all = Totals::default();
    for f in &facts {
        all.add(f);
        user_totals.entry(f.user.clone()).or_default().add(f);
    }
    let mut by_user: Vec<Value> = user_totals.iter()
        .map(|(u, t)| json!({"user_id": u, "count": t.cnt}))
        .collect();
    by_user.sort_by(|a, b| b["count"].as_i64().cmp(&a["count"].as_i64()).then_with(|| a["user_id"].as_str().cmp(&b["user_id"].as_str())));
    by_user.truncate(limit as usize);
    let daily = day_buckets(&facts);
    let d0 = bj_day(since);
    let d1 = bj_day(before - 1);
    let span_days = (d1 - d0 + 1).max(0).min(4000);
    let mut by_day: Vec<Value> = Vec::new();
    let mut trend: Vec<Value> = Vec::new();
    let mut trend_types: Vec<Value> = Vec::new();
    if span_days > 0 {
        let monthly = monthly || span_days > 120;
        let mut buckets: BTreeMap<String, Value> = BTreeMap::new();
        for d in d0..=d1.min(d0 + 3999) {
            let key = day_label(d, monthly);
            let t = daily.get(&d).cloned().unwrap_or_default();
            buckets.entry(key.clone()).or_insert_with(|| json!({
                "day": key, "count": 0, "chars": 0, "text_count": 0, "emoji": 0,
                "reply_given": 0, "mention_given": 0, "mention_received": 0, "reply_received": 0,
                "image": 0, "voice": 0, "video": 0, "anim_emoji": 0, "face": 0,
            }));
            let e = buckets.get_mut(&key).unwrap();
            for (k, v) in [
                ("count", t.cnt), ("chars", t.chars), ("text_count", t.text_cnt),
                ("emoji", t.face_cnt + t.anim_cnt), ("reply_given", t.reply_cnt),
                ("image", t.image_cnt), ("voice", t.voice_cnt), ("video", t.video_cnt),
                ("anim_emoji", t.anim_cnt), ("face", t.face_cnt),
            ] {
                e[k] = json!(e[k].as_i64().unwrap_or(0) + v);
            }
        }
        for e in buckets.into_values() {
            by_day.push(json!({"day": e["day"], "count": e["count"]}));
            trend.push(e.clone());
            trend_types.push(json!({
                "day": e["day"], "text": e["text_count"], "image": e["image"],
                "voice": e["voice"], "video": e["video"], "anim_emoji": e["anim_emoji"], "face": e["face"],
            }));
        }
    }
    let hourly = hourly_counts(app, since, before, &agg_where, &agg_args, &raw_where, &agg_args);
    let by_hour: Vec<Value> = hourly.iter().enumerate()
        .map(|(h, c)| json!({"hour": format!("{h:02}"), "count": c})).collect();
    let mut out = json!({
        "since": since, "before": before, "total": all.cnt,
        "by_user": by_user, "by_day": by_day, "by_hour": by_hour,
    });
    if prof { eprintln!("PROF trend+hourly {}ms", pt.elapsed().as_millis()); }
    let pt = Instant::now();
    if !detail {
        out["meta"] = json!({"engine": "stats_agg_v1", "elapsed_ms": started.elapsed().as_millis() as u64,
            "agg_rows": agg_rows, "raw_rows": raw_rows});
        if let Ok(mut guard) = cache.lock() {
            if guard.len() >= CACHE_MAX { guard.clear(); }
            guard.insert(cache_key, (Instant::now(), out.clone()));
        }
        return Ok(out);
    }

    let rank_by = params.get("rank_by").and_then(Value::as_str).unwrap_or("count");
    let mut users: Vec<Value> = user_totals.iter().map(|(u, t)| json!({
        "user_id": u, "count": t.cnt, "chars": t.chars, "text_count": t.text_cnt,
        "emoji": t.face_cnt + t.anim_cnt, "reply_given": t.reply_cnt,
        "image": t.image_cnt, "voice": t.voice_cnt, "video": t.video_cnt,
        "anim_emoji": t.anim_cnt, "face": t.face_cnt,
        "active_days": t.active_days.len() as i64,
    })).collect();
    users.sort_by(|a, b| {
        let av = a.get(rank_by).and_then(Value::as_i64).unwrap_or(a["count"].as_i64().unwrap_or(0));
        let bv = b.get(rank_by).and_then(Value::as_i64).unwrap_or(b["count"].as_i64().unwrap_or(0));
        bv.cmp(&av).then_with(|| a["user_id"].as_str().cmp(&b["user_id"].as_str()))
    });
    users.truncate(limit as usize);

    // 艾特窄表：按 V1 去重口径 COUNT(DISTINCT message_id:person:other)
    let (mw, mut ma) = mention_scope(&login_filter, &grant, scope_group.as_deref(), cross_scope, &self_id);
    ma[0] = SqlVal::Int(since);
    ma[1] = SqlVal::Int(before);
    let mut mentioned: HashMap<String, HashSet<String>> = HashMap::new();
    let mut mentioner: HashMap<String, HashSet<String>> = HashMap::new();
    let mut mention_guilds: BTreeMap<String, i64> = BTreeMap::new();
    let mut mention_trend_given: BTreeMap<String, i64> = BTreeMap::new();
    let mut mention_trend_received: BTreeMap<String, i64> = BTreeMap::new();
    if let Ok(rows) = app.db.query(
        &format!("SELECT ts, COALESCE(group_id,''), COALESCE(message_id,''), from_user, to_user FROM message_mentions {mw}"),
        &ma,
    ) {
        for r in rows {
            let ts = r[0].as_i64();
            let group = r[1].as_str();
            let mid = r[2].as_str();
            let from = r[3].as_str();
            let to = r[4].as_str();
            if from.is_empty() || to.is_empty() {
                continue;
            }
            let key = format!("{mid}:{from}:{to}");
            mentioned.entry(to.to_string()).or_default().insert(key.clone());
            mentioner.entry(from.to_string()).or_default().insert(key);
            if cross_scope && !group.is_empty() {
                *mention_guilds.entry(group.to_string()).or_default() += 1;
            }
            let dk = day_label(bj_day(ts), monthly || span_days > 120);
            *mention_trend_given.entry(dk.clone()).or_default() += 1;
            *mention_trend_received.entry(dk).or_default() += 1;
        }
    }
    let mention_given_map: BTreeMap<String, i64> = mentioner.into_iter()
        .map(|(k, v)| (k, v.len() as i64)).collect();
    let mention_received_map: BTreeMap<String, i64> = mentioned.into_iter()
        .map(|(k, v)| (k, v.len() as i64)).collect();

    if prof { eprintln!("PROF mentions {}ms", pt.elapsed().as_millis()); }
    let pt = Instant::now();
    let (mut reply_given_map, reply_received_map) = reply_counts(
        app, since, before, &agg_where, &agg_args, &raw_where, &agg_args, &self_id,
    );
    for f in &facts {
        if !f.user.is_empty() && f.reply_cnt > 0 {
            *reply_given_map.entry(f.user.clone()).or_default() += f.reply_cnt;
        }
    }
    for (key, val) in &mention_trend_given {
        if let Some(e) = trend.iter_mut().find(|e| e["day"].as_str() == Some(key.as_str())) {
            e["mention_given"] = json!(val);
        }
    }
    for (key, val) in &mention_trend_received {
        if let Some(e) = trend.iter_mut().find(|e| e["day"].as_str() == Some(key.as_str())) {
            e["mention_received"] = json!(val);
        }
    }
    // 按日回复走势（窄表）
    let mut reply_trend_received: BTreeMap<String, i64> = BTreeMap::new();
    {
        let mut args = agg_args.clone();
        args.push(SqlVal::Int(d0));
        args.push(SqlVal::Int(d1));
        let sql = format!(
            "SELECT day, SUM(cnt) FROM stats_reply_agg {agg_where} AND day >= ? AND day <= ? GROUP BY day"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                *reply_trend_received.entry(day_label(r[0].as_i64(), monthly || span_days > 120)).or_default() += r[1].as_i64();
            }
        }
    }
    for (key, val) in reply_trend_received {
        if let Some(e) = trend.iter_mut().find(|e| e["day"].as_str() == Some(key.as_str())) {
            e["reply_received"] = json!(val);
        }
    }
    let mut reply_trend_given: BTreeMap<String, i64> = BTreeMap::new();
    for f in &facts {
        *reply_trend_given.entry(day_label(f.day, monthly || span_days > 120)).or_default() += f.reply_cnt;
    }
    for e in trend.iter_mut() {
        let dk = e["day"].as_str().unwrap_or("");
        e["reply_given"] = json!(reply_trend_given.get(dk).copied().unwrap_or(0));
    }

    if prof { eprintln!("PROF reply+trend {}ms", pt.elapsed().as_millis()); }
    let pt = Instant::now();
    // 禁言：两本账一次遍历
    let bans = if let Some(group) = scope_group.as_deref().filter(|_| !cross_scope) {
        let rows = app.db.query(
            "SELECT user_id, operator_id, time, duration FROM member_bans
             WHERE guild_id = ? AND time >= ? AND time < ? ORDER BY user_id, time LIMIT 20000",
            &[SqlVal::Text(group.to_string()), SqlVal::Int(since.saturating_sub(7 * DAY)), SqlVal::Int(before)],
        ).unwrap_or_default();
        let events: Vec<BanEvent> = rows.iter().map(|r| BanEvent {
            user_id: r[0].as_str().to_string(),
            operator_id: r[1].as_str().to_string(),
            time: r[2].as_i64(),
            duration: r[3].as_i64(),
        }).collect();
        let (by_member, by_operator) = bans_tally(&events, since, before);
        let notes: Vec<String> = Vec::new();
        json!({
            "by_member": sort_bans(by_member.rows.clone(), ban_sort),
            "by_operator": sort_bans(by_operator.rows.clone(), ban_sort),
            "by_times": sort_bans(by_member.rows.clone(), "times"),
            "operator_times": sort_bans(by_operator.rows.clone(), "times"),
            "unattributed": by_operator.unattributed,
            "cut_short": by_member.cut_short,
            "ongoing": by_member.ongoing,
            "unknown_duration": by_member.unknown_duration,
            "declared_basis": true,
            "notes": notes,
        })
    } else {
        json!({"by_member": [], "by_operator": [], "by_times": [], "operator_times": [],
            "unattributed": 0, "cut_short": 0, "ongoing": 0, "unknown_duration": 0,
            "declared_basis": true, "notes": []})
    };

    let mut detail = json!({
        "users": users, "types": all.to_types(), "trend": trend, "trend_types": trend_types,
        "hourly": by_hour,
        "mention_given": rank_vec(&mention_given_map, limit as usize),
        "mention_received": rank_vec(&mention_received_map, limit as usize),
        "reply_given": rank_vec(&reply_given_map, limit as usize),
        "reply_received": rank_vec(&reply_received_map, limit as usize),
        "mention_trend_given": mention_trend_given,
        "mention_trend_received": mention_trend_received,
        "bans": bans,
    });

    if include_guilds || cross_scope {
        let mut gmap: BTreeMap<String, Totals> = BTreeMap::new();
        let mut gtrend: BTreeMap<(String, i64), i64> = BTreeMap::new();
        for f in &facts {
            if f.group.is_empty() { continue; }
            gmap.entry(f.group.clone()).or_default().add(f);
            *gtrend.entry((f.group.clone(), f.day)).or_default() += f.cnt;
        }
        let mut guilds: Vec<Value> = gmap.iter().map(|(g, t)| json!({
            "group_id": g, "count": t.cnt, "users": t.active_days.len() as i64,
            "chars": t.chars, "text_count": t.text_cnt,
        })).collect();
        guilds.sort_by(|a, b| b["count"].as_i64().cmp(&a["count"].as_i64()));
        let top_guilds: Vec<String> = guilds.iter().take(10)
            .filter_map(|g| g["group_id"].as_str().map(str::to_string)).collect();
        let mut guild_trend: Vec<Value> = Vec::new();
        for ((g, d), c) in gtrend {
            if top_guilds.contains(&g) {
                guild_trend.push(json!({"group_id": g, "day": day_label(d, monthly || span_days > 120), "count": c}));
            }
        }
        detail["guilds"] = json!(guilds);
        detail["guild_trend"] = json!(guild_trend);
        detail["mention_guilds"] = json!(rank_vec(&mention_guilds, limit as usize));
    }

    if include_prev {
        let span = (before - since).max(0);
        let (pfacts, _, _) = facts_for_range(
            app, since - span, since, &agg_where, &agg_args, &raw_where, &agg_args,
        );
        let mut pt = Totals::default();
        let mut pu: BTreeMap<String, i64> = BTreeMap::new();
        for f in &pfacts {
            pt.add(f);
            *pu.entry(f.user.clone()).or_default() += f.cnt;
        }
        let prev_users: Vec<Value> = rank_vec(&pu, limit as usize);
        detail["prev"] = json!({"total": pt.cnt, "types": pt.to_types(), "by_user": prev_users});
    }

    if include_mine || (scope_user && req_user.is_some()) {
        if let Some(uid) = req_user.as_deref() {
            let mut mine_t = Totals::default();
            let mut per_day: BTreeMap<i64, i64> = BTreeMap::new();
            for f in &facts {
                if f.user == uid {
                    mine_t.add(f);
                    *per_day.entry(f.day).or_default() += f.cnt;
                }
            }
            let group_total = all.cnt;
            let people = user_totals.iter().filter(|(_, t)| t.cnt > 0).count() as i64;
            let rank = user_totals.values().filter(|t| t.cnt > mine_t.cnt).count() as i64 + 1;
            let (peak_day, peak_count) = per_day.iter().max_by_key(|(_, c)| *c)
                .map(|(d, c)| (day_to_str(*d), *c)).unwrap_or((String::new(), 0));
            let mut comparison: Vec<Value> = Vec::new();
            for d in d0..=d1.min(d0 + 3999) {
                let key = day_label(d, monthly || span_days > 120);
                let mine = per_day.get(&d).copied().unwrap_or(0);
                let group = daily.get(&d).map(|t| t.cnt).unwrap_or(0);
                comparison.push(json!({"day": key, "mine": mine, "group": group}));
            }
            // V1 跨群我的：按群给出该用户的参与量与全群占比。
            let mut mine_guilds: BTreeMap<String, i64> = BTreeMap::new();
            let mut guild_totals: BTreeMap<String, i64> = BTreeMap::new();
            for f in &facts {
                if f.group.is_empty() { continue; }
                *guild_totals.entry(f.group.clone()).or_default() += f.cnt;
                if f.user == uid {
                    *mine_guilds.entry(f.group.clone()).or_default() += f.cnt;
                }
            }
            let mut guild_rows: Vec<Value> = mine_guilds.iter().map(|(g, c)| {
                let total = guild_totals.get(g).copied().unwrap_or(0);
                json!({"group_id": g, "count": c, "group_total": total,
                    "share": if total > 0 { (*c as f64 * 10000.0 / total as f64).round() / 100.0 } else { 0.0 }})
            }).collect();
            guild_rows.sort_by(|a, b| b["count"].as_i64().cmp(&a["count"].as_i64()));
            let prev_total = detail.get("prev").and_then(|p| p.get("total")).and_then(Value::as_i64).unwrap_or(0);
            detail["mine"] = json!({
                "user_id": uid, "count": mine_t.cnt, "chars": mine_t.chars,
                "text_count": mine_t.text_cnt, "emoji": mine_t.face_cnt + mine_t.anim_cnt,
                "rank": if mine_t.cnt > 0 { rank } else { 0 }, "people": people,
                "share": if group_total > 0 { (mine_t.cnt as f64 * 10000.0 / group_total as f64).round() / 100.0 } else { 0.0 },
                "active_days": mine_t.active_days.len() as i64,
                "peak_day": peak_day, "peak_count": peak_count,
                "prev_total": prev_total,
                "types": mine_t.to_types(), "comparison": comparison, "guilds": guild_rows,
            });
        }
    }
    if prof { eprintln!("PROF bans+guilds+prev+mine {}ms", pt.elapsed().as_millis()); }
    out["detail"] = detail;
    out["meta"] = json!({
        "engine": "stats_agg_v1", "elapsed_ms": started.elapsed().as_millis() as u64,
        "agg_rows": agg_rows, "raw_rows": raw_rows, "fact_rows": facts.len(),
    });
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= CACHE_MAX {
            let now = Instant::now();
            guard.retain(|_, (ts, _)| now.duration_since(*ts).as_millis() < CACHE_TTL_MS as u128);
            if guard.len() >= CACHE_MAX {
                guard.clear();
            }
        }
        guard.insert(cache_key, (Instant::now(), out.clone()));
    }
    Ok(out)
}
