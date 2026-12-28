//! 统计查询引擎（物化增量层 + 身份资料层 + 精确状态缓存）。
//!
//! - 消息量/字数/类型/回复/小时活跃度走 `stats_daily_agg`、`stats_hour_agg`、
//!   `stats_reply_agg`；当天与当前小时由同事务触发器实时累计，窗口末尾落在「此刻」
//!   时直接读聚合表，不再回扫当天原始消息。
//! - 艾特走 `message_mentions` 窄表，去重口径在 SQL 内完成；禁言走 `member_bans`。
//! - 昵称/头像从 `stats_user_profiles`、`stats_group_profiles` 批量补齐，不再只显示号码。
//! - 结果缓存以「写版本号 + 授权范围 + 规范化参数」为键：任何写入立即失效，零陈旧读，
//!   同时不会跨群/跨用户复用结果。

use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::Worker;
use crate::services::{require_grant, require_perm};
use acumen_contract::{ConversationKind, strip_private_prefix};
use acumen_proto::ProtoError;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const BJ_OFFSET: i64 = 8 * 3600;
const DAY: i64 = 86_400;
const HOUR: i64 = 3_600;

/// 末尾距离「此刻」不超过该秒数时，聚合表的当日/当前小时行已完整覆盖窗口末尾。
const NOW_SLACK: i64 = 5;

static STATS_CACHE: std::sync::OnceLock<
    std::sync::Mutex<HashMap<String, (std::time::Instant, Value)>>,
> = std::sync::OnceLock::new();
const CACHE_TTL_MS: u64 = 20_000;
const CACHE_MAX: usize = 96;

fn bj_day(ts: i64) -> i64 {
    (ts + BJ_OFFSET).div_euclid(DAY)
}

fn bj_hour(ts: i64) -> i64 {
    (ts + BJ_OFFSET).div_euclid(HOUR)
}

fn day_start(day: i64) -> i64 {
    day * DAY - BJ_OFFSET
}

fn day_end(day: i64) -> i64 {
    day_start(day + 1)
}

fn hour_start(hour: i64) -> i64 {
    hour * HOUR - BJ_OFFSET
}

fn hour_end(hour: i64) -> i64 {
    hour_start(hour + 1)
}

/// Howard Hinnant civil-from-days，无 chrono 依赖。
fn day_to_str(days: i64) -> String {
    let z = days + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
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

fn civil_to_days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + (d as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

fn month_start_day(day: i64) -> i64 {
    let s = day_to_str(day);
    let y = s[0..4].parse::<i64>().unwrap_or(1970);
    let m = s[5..7].parse::<u32>().unwrap_or(1);
    civil_to_days(y, m, 1)
}

fn month_key(days: i64) -> String {
    day_to_str(days)[..7].to_string()
}

fn bj_today_day(now: i64) -> i64 {
    bj_day(now)
}

fn bj_today_ts(now: i64) -> i64 {
    day_start(bj_today_day(now))
}

// =====================================================================
// 事实集与聚合查询
// =====================================================================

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

impl Fact {
    fn to_totals(&self) -> Totals {
        let mut t = Totals::default();
        t.add(self);
        t
    }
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

    fn merge(&mut self, other: &Totals) {
        self.cnt += other.cnt;
        self.chars += other.chars;
        self.text_cnt += other.text_cnt;
        self.image_cnt += other.image_cnt;
        self.voice_cnt += other.voice_cnt;
        self.video_cnt += other.video_cnt;
        self.anim_cnt += other.anim_cnt;
        self.face_cnt += other.face_cnt;
        self.reply_cnt += other.reply_cnt;
        self.active_days.extend(other.active_days.iter().copied());
    }

    fn to_types(&self) -> Value {
        json!({
            "text": self.text_cnt, "image": self.image_cnt, "voice": self.voice_cnt,
            "video": self.video_cnt, "anim_emoji": self.anim_cnt, "face": self.face_cnt,
        })
    }

    fn metric(&self, metric: &str) -> i64 {
        match metric {
            "chars" => self.chars,
            "text_count" | "text" => self.text_cnt,
            "emoji" => self.face_cnt + self.anim_cnt,
            "image" => self.image_cnt,
            "voice" => self.voice_cnt,
            "video" => self.video_cnt,
            "anim_emoji" | "anim" => self.anim_cnt,
            "face" => self.face_cnt,
            "reply_given" => self.reply_cnt,
            _ => self.cnt,
        }
    }
}

const RAW_CHARS: &str =
    "CASE WHEN COALESCE(msg_chars, 0) > 0 THEN msg_chars ELSE LENGTH(COALESCE(text, '')) END";
const RAW_TEXT: &str = "CASE WHEN COALESCE(image_count, 0) = 0 AND COALESCE(is_anim, 0) = 0 AND CASE WHEN COALESCE(msg_chars, 0) > 0 THEN msg_chars ELSE LENGTH(COALESCE(text, '')) END > 0 THEN 1 ELSE 0 END";
const RAW_IMAGE: &str = "MAX(0, COALESCE(image_count, 0) - COALESCE(is_anim, 0))";
const RAW_REPLY: &str = "CASE WHEN COALESCE(reply_user, '') != '' AND reply_user != COALESCE(user_id, '') THEN 1 ELSE 0 END";

fn agg_scope(
    login_filter: &str,
    peer_channel: Option<&str>,
    scope_group: Option<&str>,
    cross_scope: bool,
    grant: &Grant,
    self_id: &str,
) -> (String, Vec<SqlVal>) {
    let mut w = String::new();
    let mut a: Vec<SqlVal> = Vec::new();
    if !login_filter.is_empty() {
        w.push_str(" AND login_id = ?");
        a.push(SqlVal::Text(login_filter.to_string()));
    }
    if let Some(channel) = peer_channel {
        w.push_str(" AND channel_id = ?");
        a.push(SqlVal::Text(channel.to_string()));
        if let Some(group) = scope_group {
            w.push_str(" AND group_id = ?");
            a.push(SqlVal::Text(group.to_string()));
        }
    } else if cross_scope {
        w.push_str(" AND COALESCE(group_id, '') != ''");
        if let Some(group) = scope_group {
            w.push_str(" AND group_id = ?");
            a.push(SqlVal::Text(group.to_string()));
        }
    } else if let Some(group) = grant.group_id.as_deref() {
        w.push_str(" AND group_id = ?");
        a.push(SqlVal::Text(group.to_string()));
    } else {
        w.push_str(" AND channel_id = ?");
        a.push(SqlVal::Text(grant.channel_id.clone()));
    }
    if !self_id.is_empty() {
        w.push_str(" AND user_id != ?");
        a.push(SqlVal::Text(self_id.to_string()));
    }
    (w, a)
}

/// 完整聚合区间与边界原始区间。
type FullPartialBounds = (Option<(i64, i64)>, Vec<(i64, i64)>);

/// 把 [since, before) 切成「可由聚合表完整覆盖的整日」与「最多两段边界原始区间」。
/// 末尾落在此刻（含 5 秒松弛）时，当天由同事务触发器实时累计的聚合行已经覆盖到此刻。
fn full_partial_days(since: i64, before: i64, now: i64) -> FullPartialBounds {
    if before <= since {
        return (None, Vec::new());
    }
    let d0 = bj_day(since);
    let d1 = bj_day(before - 1);
    let covered = before >= now.saturating_sub(NOW_SLACK);
    let full_from = if since <= day_start(d0) { d0 } else { d0 + 1 };
    let end_complete = covered || day_end(d1) <= before;
    let full_to = if end_complete { d1 } else { d1 - 1 };
    if full_from <= full_to {
        let mut partials = Vec::new();
        if since > day_start(d0) {
            partials.push((since, day_end(d0).min(before)));
        }
        if !end_complete {
            partials.push((day_start(d1).max(since), before));
        }
        (Some((full_from, full_to)), partials)
    } else {
        (None, vec![(since, before)])
    }
}

fn full_partial_hours(since: i64, before: i64, now: i64) -> FullPartialBounds {
    if before <= since {
        return (None, Vec::new());
    }
    let h0 = bj_hour(since);
    let h1 = bj_hour(before - 1);
    let covered = before >= now.saturating_sub(NOW_SLACK);
    let full_from = if since <= hour_start(h0) { h0 } else { h0 + 1 };
    let end_complete = covered || hour_end(h1) <= before;
    let full_to = if end_complete { h1 } else { h1 - 1 };
    if full_from <= full_to {
        let mut partials = Vec::new();
        if since > hour_start(h0) {
            partials.push((since, hour_end(h0).min(before)));
        }
        if !end_complete {
            partials.push((hour_start(h1).max(since), before));
        }
        (Some((full_from, full_to)), partials)
    } else {
        (None, vec![(since, before)])
    }
}

fn raw_facts_query(
    app: &Arc<App>,
    agg_where: &str,
    agg_args: &[SqlVal],
    lo: i64,
    hi: i64,
    out: &mut Vec<Fact>,
) -> usize {
    let sql = format!(
        "SELECT COALESCE(group_id, ''), COALESCE(user_id, ''), CAST((timestamp + {BJ_OFFSET}) / {DAY} AS INTEGER),
                COUNT(*), COALESCE(SUM({RAW_CHARS}), 0), COALESCE(SUM({RAW_TEXT}), 0),
                COALESCE(SUM({RAW_IMAGE}), 0), COALESCE(SUM(COALESCE(is_voice, 0)), 0),
                COALESCE(SUM(COALESCE(is_video, 0)), 0), COALESCE(SUM(COALESCE(is_anim, 0)), 0),
                COALESCE(SUM(COALESCE(face_count, 0)), 0), COALESCE(SUM({RAW_REPLY}), 0)
         FROM messages WHERE 1=1 {agg_where} AND timestamp >= ? AND timestamp < ?
         GROUP BY COALESCE(group_id, ''), COALESCE(user_id, ''),
                  CAST((timestamp + {BJ_OFFSET}) / {DAY} AS INTEGER)"
    );
    let mut args = agg_args.to_vec();
    args.push(SqlVal::Int(lo));
    args.push(SqlVal::Int(hi));
    let mut rows_n = 0usize;
    if let Ok(rows) = app.db.query(&sql, &args) {
        rows_n = rows.len();
        for r in rows {
            out.push(Fact {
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
        }
    }
    rows_n
}

fn facts_for_range(
    app: &Arc<App>,
    since: i64,
    before: i64,
    now: i64,
    agg_where: &str,
    agg_args: &[SqlVal],
    use_agg: bool,
) -> (Vec<Fact>, usize, usize) {
    if !use_agg {
        let mut facts = Vec::new();
        let n = raw_facts_query(app, agg_where, agg_args, since, before, &mut facts);
        return (facts, 0, n);
    }
    let (full, partials) = full_partial_days(since, before, now);
    let mut facts: Vec<Fact> = Vec::new();
    let mut agg_rows = 0usize;
    let mut raw_rows = 0usize;
    if let Some((full_from, full_to)) = full {
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Int(full_from));
        args.push(SqlVal::Int(full_to));
        // 直接读聚合行，分组/求和交给下游 Rust 汇总：SQLite 对已按主键前缀
        // 索引扫描的结果再做 GROUP BY 是纯额外开销（实测快约 40%）。
        let sql = format!(
            "SELECT COALESCE(group_id, ''), COALESCE(user_id, ''), day,
                    cnt, chars, text_cnt, image_cnt, voice_cnt,
                    video_cnt, anim_cnt, face_cnt, reply_cnt
             FROM stats_daily_agg WHERE 1=1 {agg_where} AND day >= ? AND day <= ?"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            agg_rows = rows.len();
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
            }
        }
    }
    for (lo, hi) in partials {
        if lo < hi {
            raw_rows += raw_facts_query(app, agg_where, agg_args, lo, hi, &mut facts);
        }
    }
    (facts, agg_rows, raw_rows)
}

/// 逐小时（绝对小时槽）汇总，供个人小时走势与对比线使用；区间通常 ≤ 1 天。
fn range_hour_totals(
    app: &Arc<App>,
    agg_where: &str,
    agg_args: &[SqlVal],
    since: i64,
    before: i64,
    user_filter: Option<&str>,
) -> BTreeMap<i64, Totals> {
    let mut out: BTreeMap<i64, Totals> = BTreeMap::new();
    if before <= since {
        return out;
    }
    let extra = if user_filter.is_some() {
        " AND COALESCE(user_id, '') = ?"
    } else {
        ""
    };
    let sql = format!(
        "SELECT CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER),
                COUNT(*), COALESCE(SUM({RAW_CHARS}), 0), COALESCE(SUM({RAW_TEXT}), 0),
                COALESCE(SUM({RAW_IMAGE}), 0), COALESCE(SUM(COALESCE(is_voice, 0)), 0),
                COALESCE(SUM(COALESCE(is_video, 0)), 0), COALESCE(SUM(COALESCE(is_anim, 0)), 0),
                COALESCE(SUM(COALESCE(face_count, 0)), 0), COALESCE(SUM({RAW_REPLY}), 0)
         FROM messages WHERE 1=1 {agg_where} AND timestamp >= ? AND timestamp < ?{extra}
         GROUP BY CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER)"
    );
    let mut args = agg_args.to_vec();
    args.push(SqlVal::Int(since));
    args.push(SqlVal::Int(before));
    if let Some(uid) = user_filter {
        args.push(SqlVal::Text(uid.to_string()));
    }
    if let Ok(rows) = app.db.query(&sql, &args) {
        for r in rows {
            let key = r[0].as_i64();
            let t = Totals {
                cnt: r[1].as_i64(),
                chars: r[2].as_i64(),
                text_cnt: r[3].as_i64(),
                image_cnt: r[4].as_i64(),
                voice_cnt: r[5].as_i64(),
                video_cnt: r[6].as_i64(),
                anim_cnt: r[7].as_i64(),
                face_cnt: r[8].as_i64(),
                reply_cnt: r[9].as_i64(),
                active_days: (if r[1].as_i64() > 0 {
                    [key].into_iter().collect()
                } else {
                    HashSet::new()
                }),
            };
            out.entry(key).or_default().merge(&t);
        }
    }
    out
}

fn hourly_counts(
    app: &Arc<App>,
    since: i64,
    before: i64,
    now: i64,
    agg_where: &str,
    agg_args: &[SqlVal],
    use_agg: bool,
) -> Vec<i64> {
    let mut out = vec![0i64; 24];
    if before <= since {
        return out;
    }
    if !use_agg {
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Int(since));
        args.push(SqlVal::Int(before));
        let sql = format!(
            "SELECT CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER), COUNT(*)
             FROM messages WHERE 1=1 {agg_where} AND timestamp >= ? AND timestamp < ?
             GROUP BY CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER)"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                out[r[0].as_i64().rem_euclid(24) as usize] += r[1].as_i64();
            }
        }
        return out;
    }
    let (full, partials) = full_partial_hours(since, before, now);
    if let Some((full_from, full_to)) = full {
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Int(full_from));
        args.push(SqlVal::Int(full_to));
        let sql = format!(
            "SELECT hour, SUM(cnt) FROM stats_hour_agg WHERE 1=1 {agg_where} AND hour >= ? AND hour <= ? GROUP BY hour"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                out[r[0].as_i64().rem_euclid(24) as usize] += r[1].as_i64();
            }
        }
    }
    for (lo, hi) in partials {
        if lo >= hi {
            continue;
        }
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Int(lo));
        args.push(SqlVal::Int(hi));
        let sql = format!(
            "SELECT CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER), COUNT(*)
             FROM messages WHERE 1=1 {agg_where} AND timestamp >= ? AND timestamp < ?
             GROUP BY CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER)"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                out[r[0].as_i64().rem_euclid(24) as usize] += r[1].as_i64();
            }
        }
    }
    out
}

// =====================================================================
// 回复 / 艾特 / 禁言
// =====================================================================

/// 被回复：返回（按用户合计, 按北京自然日合计）。完整日走聚合表，边界日回原始表精确裁剪。
#[allow(clippy::too_many_arguments)]
fn reply_counts(
    app: &Arc<App>,
    since: i64,
    before: i64,
    now: i64,
    agg_where: &str,
    agg_args: &[SqlVal],
    self_id: &str,
    use_agg: bool,
) -> (BTreeMap<String, i64>, BTreeMap<i64, i64>) {
    let mut received: BTreeMap<String, i64> = BTreeMap::new();
    let mut by_day: BTreeMap<i64, i64> = BTreeMap::new();
    let (full, partials) = if use_agg {
        full_partial_days(since, before, now)
    } else {
        (None, vec![(since, before)])
    };
    let self_agg = if self_id.is_empty() {
        ""
    } else {
        " AND user_id != ?"
    };
    let self_raw = if self_id.is_empty() {
        ""
    } else {
        " AND reply_user != ?"
    };
    if let Some((full_from, full_to)) = full {
        let mut args = agg_args.to_vec();
        if !self_id.is_empty() {
            args.push(SqlVal::Text(self_id.to_string()));
        }
        args.push(SqlVal::Int(full_from));
        args.push(SqlVal::Int(full_to));
        let sql = format!(
            "SELECT COALESCE(user_id, ''), day, SUM(cnt) FROM stats_reply_agg
             WHERE 1=1 {agg_where} AND COALESCE(user_id, '') != ''{self_agg}
               AND day >= ? AND day <= ? GROUP BY COALESCE(user_id, ''), day"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                let uid = r[0].as_str();
                if uid.is_empty() {
                    continue;
                }
                let n = r[2].as_i64();
                *received.entry(uid.to_string()).or_default() += n;
                *by_day.entry(r[1].as_i64()).or_default() += n;
            }
        }
    }
    for (lo, hi) in partials {
        if lo >= hi {
            continue;
        }
        let mut args = agg_args.to_vec();
        if !self_id.is_empty() {
            args.push(SqlVal::Text(self_id.to_string()));
        }
        args.push(SqlVal::Int(lo));
        args.push(SqlVal::Int(hi));
        let sql = format!(
            "SELECT reply_user, CAST((timestamp + {BJ_OFFSET}) / {DAY} AS INTEGER), COUNT(*)
             FROM messages WHERE 1=1 {agg_where} AND COALESCE(reply_user, '') != ''
               AND reply_user != COALESCE(user_id, ''){self_raw}
               AND timestamp >= ? AND timestamp < ?
             GROUP BY reply_user, CAST((timestamp + {BJ_OFFSET}) / {DAY} AS INTEGER)"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                let uid = r[0].as_str();
                if uid.is_empty() {
                    continue;
                }
                let n = r[2].as_i64();
                *received.entry(uid.to_string()).or_default() += n;
                *by_day.entry(r[1].as_i64()).or_default() += n;
            }
        }
    }
    (received, by_day)
}

/// 指定用户被回复的按日（或按小时）合计。
#[allow(clippy::too_many_arguments)]
fn reply_received_user_map(
    app: &Arc<App>,
    agg_where: &str,
    agg_args: &[SqlVal],
    self_id: &str,
    uid: &str,
    since: i64,
    before: i64,
    now: i64,
    unit: i64,
    use_agg: bool,
) -> BTreeMap<i64, i64> {
    let mut out: BTreeMap<i64, i64> = BTreeMap::new();
    if before <= since || uid.is_empty() {
        return out;
    }
    let (full, partials) = if use_agg {
        full_partial_days(since, before, now)
    } else {
        (None, vec![(since, before)])
    };
    if unit == DAY
        && let Some((full_from, full_to)) = full
    {
        let self_agg = if self_id.is_empty() {
            ""
        } else {
            " AND user_id != ?"
        };
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Text(uid.to_string()));
        if !self_id.is_empty() {
            args.push(SqlVal::Text(self_id.to_string()));
        }
        args.push(SqlVal::Int(full_from));
        args.push(SqlVal::Int(full_to));
        let sql = format!(
            "SELECT day, SUM(cnt) FROM stats_reply_agg
             WHERE 1=1 {agg_where} AND COALESCE(user_id, '') = ?{self_agg}
               AND day >= ? AND day <= ? GROUP BY day"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                *out.entry(r[0].as_i64()).or_default() += r[1].as_i64();
            }
        }
    }
    let ranges: Vec<(i64, i64)> = if unit == DAY && full.is_some() {
        partials
    } else {
        vec![(since, before)]
    };
    let div = if unit == HOUR { HOUR } else { DAY };
    for (lo, hi) in ranges {
        if lo >= hi {
            continue;
        }
        let self_raw = if self_id.is_empty() {
            ""
        } else {
            " AND reply_user != ?"
        };
        let mut args = agg_args.to_vec();
        args.push(SqlVal::Text(uid.to_string()));
        if !self_id.is_empty() {
            args.push(SqlVal::Text(self_id.to_string()));
        }
        args.push(SqlVal::Int(lo));
        args.push(SqlVal::Int(hi));
        let sql = format!(
            "SELECT CAST((timestamp + {BJ_OFFSET}) / {div} AS INTEGER), COUNT(*)
             FROM messages WHERE 1=1 {agg_where} AND COALESCE(reply_user, '') = ?
               AND reply_user != COALESCE(user_id, ''){self_raw}
               AND timestamp >= ? AND timestamp < ?
             GROUP BY CAST((timestamp + {BJ_OFFSET}) / {div} AS INTEGER)"
        );
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                *out.entry(r[0].as_i64()).or_default() += r[1].as_i64();
            }
        }
    }
    out
}

fn mention_key_expr() -> &'static str {
    "CASE WHEN COALESCE(message_id, '') != '' THEN message_id || ':' || from_user || ':' || to_user ELSE '#' || id END"
}

fn mention_scope(
    login_filter: &str,
    grant: &Grant,
    scope_group: Option<&str>,
    cross_scope: bool,
    self_id: &str,
    since: i64,
    before: i64,
) -> (String, Vec<SqlVal>) {
    let mut w = String::from("WHERE ts >= ? AND ts < ?");
    let mut a = vec![SqlVal::Int(since), SqlVal::Int(before)];
    if !login_filter.is_empty() {
        w.push_str(" AND login_id = ?");
        a.push(SqlVal::Text(login_filter.to_string()));
    }
    if let Some(group) = scope_group {
        w.push_str(" AND group_id = ?");
        a.push(SqlVal::Text(group.to_string()));
    } else if cross_scope {
        w.push_str(" AND COALESCE(group_id, '') != ''");
    } else {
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

struct MentionData {
    given: BTreeMap<String, i64>,
    received: BTreeMap<String, i64>,
    day: BTreeMap<i64, i64>,
    guilds: BTreeMap<String, i64>,
}

fn mention_daily_filter(
    login_filter: &str,
    grant: &Grant,
    scope_group: Option<&str>,
    cross_scope: bool,
    self_id: &str,
) -> (String, Vec<SqlVal>) {
    let mut w = String::new();
    let mut a = Vec::new();
    if !login_filter.is_empty() {
        w.push_str(" AND login_id = ?");
        a.push(SqlVal::Text(login_filter.to_string()));
    }
    if let Some(group) = scope_group {
        w.push_str(" AND group_id = ?");
        a.push(SqlVal::Text(group.to_string()));
    } else if cross_scope {
        w.push_str(" AND group_id != ''");
    } else {
        w.push_str(" AND channel_id = ?");
        a.push(SqlVal::Text(grant.channel_id.clone()));
    }
    if !self_id.is_empty() {
        w.push_str(" AND from_user != ? AND to_user != ?");
        a.push(SqlVal::Text(self_id.to_string()));
        a.push(SqlVal::Text(self_id.to_string()));
    }
    w.push_str(" AND from_user != '' AND to_user != ''");
    (w, a)
}

impl MentionData {
    fn merge(&mut self, other: MentionData) {
        for (k, v) in other.given {
            *self.given.entry(k).or_default() += v;
        }
        for (k, v) in other.received {
            *self.received.entry(k).or_default() += v;
        }
        for (k, v) in other.day {
            *self.day.entry(k).or_default() += v;
        }
        for (k, v) in other.guilds {
            *self.guilds.entry(k).or_default() += v;
        }
    }
}

#[inline]
fn fnv1a_parts(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for b in part.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 原始窄表单次扫描 + Rust 端去重：区间边界/未就绪回退时替代 3~4 条
/// `COUNT(DISTINCT ...) GROUP BY` 查询，避免同一批行被反复读取与排序。
fn raw_mention_data(
    app: &Arc<App>,
    mw: &str,
    mw_args: &[SqlVal],
    cross_scope: bool,
) -> MentionData {
    let mut out = MentionData {
        given: BTreeMap::new(),
        received: BTreeMap::new(),
        day: BTreeMap::new(),
        guilds: BTreeMap::new(),
    };
    let sql = format!(
        "SELECT ts, COALESCE(group_id, ''), COALESCE(message_id, ''), id, from_user, to_user
         FROM message_mentions {mw} AND from_user != '' AND to_user != ''"
    );
    let Ok(rows) = app.db.query(&sql, mw_args) else {
        return out;
    };
    let mut seen: HashSet<u64> = HashSet::with_capacity(rows.len());
    for r in rows {
        let mid = r[2].as_str();
        let from = r[4].as_str();
        let to = r[5].as_str();
        let key = if !mid.is_empty() {
            fnv1a_parts(&[mid, from, to])
        } else {
            fnv1a_parts(&[&format!("#{}", r[3].as_i64())])
        };
        if !seen.insert(key) {
            continue;
        }
        let ts = r[0].as_i64();
        let group = r[1].as_str();
        let d = (ts + BJ_OFFSET).div_euclid(DAY);
        *out.day.entry(d).or_default() += 1;
        if !from.is_empty() {
            *out.given.entry(from.to_string()).or_default() += 1;
        }
        if !to.is_empty() {
            *out.received.entry(to.to_string()).or_default() += 1;
        }
        if cross_scope && !group.is_empty() {
            *out.guilds.entry(group.to_string()).or_default() += 1;
        }
    }
    out
}

fn mention_data_daily(
    app: &Arc<App>,
    filter: &str,
    filter_args: &[SqlVal],
    day_lo: i64,
    day_hi: i64,
    cross_scope: bool,
) -> MentionData {
    let mut out = MentionData {
        given: BTreeMap::new(),
        received: BTreeMap::new(),
        day: BTreeMap::new(),
        guilds: BTreeMap::new(),
    };
    let mut args = filter_args.to_vec();
    args.push(SqlVal::Int(day_lo));
    args.push(SqlVal::Int(day_hi));
    let base = format!("WHERE 1=1 {filter} AND day >= ? AND day <= ?");
    if let Ok(rows) = app.db.query(
        &format!("SELECT from_user, SUM(cnt) FROM stats_mentions_daily {base} GROUP BY from_user"),
        &args,
    ) {
        for r in rows {
            let u = r[0].as_str();
            if !u.is_empty() {
                out.given.insert(u.to_string(), r[1].as_i64());
            }
        }
    }
    if let Ok(rows) = app.db.query(
        &format!("SELECT to_user, SUM(cnt) FROM stats_mentions_daily {base} GROUP BY to_user"),
        &args,
    ) {
        for r in rows {
            let u = r[0].as_str();
            if !u.is_empty() {
                out.received.insert(u.to_string(), r[1].as_i64());
            }
        }
    }
    if let Ok(rows) = app.db.query(
        &format!("SELECT day, SUM(cnt) FROM stats_mentions_daily {base} GROUP BY day"),
        &args,
    ) {
        for r in rows {
            out.day.insert(r[0].as_i64(), r[1].as_i64());
        }
    }
    if cross_scope
        && let Ok(rows) = app.db.query(
            &format!(
                "SELECT group_id, SUM(cnt) FROM stats_mentions_daily {base} AND group_id != '' GROUP BY group_id"
            ),
            &args,
        )
    {
        for r in rows {
            let g = r[0].as_str();
            if !g.is_empty() {
                out.guilds.insert(g.to_string(), r[1].as_i64());
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn mention_data(
    app: &Arc<App>,
    login_filter: &str,
    grant: &Grant,
    scope_group: Option<&str>,
    cross_scope: bool,
    self_id: &str,
    since: i64,
    before: i64,
    now: i64,
    use_agg: bool,
) -> MentionData {
    if !use_agg {
        let (mw, mw_args) = mention_scope(
            login_filter,
            grant,
            scope_group,
            cross_scope,
            self_id,
            since,
            before,
        );
        return raw_mention_data(app, &mw, &mw_args, cross_scope);
    }
    let (full, partials) = full_partial_days(since, before, now);
    let (filter, filter_args) =
        mention_daily_filter(login_filter, grant, scope_group, cross_scope, self_id);
    let mut out = MentionData {
        given: BTreeMap::new(),
        received: BTreeMap::new(),
        day: BTreeMap::new(),
        guilds: BTreeMap::new(),
    };
    if let Some((full_from, full_to)) = full {
        out = mention_data_daily(app, &filter, &filter_args, full_from, full_to, cross_scope);
    }
    for (lo, hi) in partials {
        if lo < hi {
            let (mw, mw_args) = mention_scope(
                login_filter,
                grant,
                scope_group,
                cross_scope,
                self_id,
                lo,
                hi,
            );
            out.merge(raw_mention_data(app, &mw, &mw_args, cross_scope));
        }
    }
    out
}

fn mention_grouped(
    app: &Arc<App>,
    mw: &str,
    mw_args: &[SqlVal],
    filter_sql: &str,
    filter_args: &[SqlVal],
    unit: i64,
) -> BTreeMap<i64, i64> {
    let key = mention_key_expr();
    let mut out = BTreeMap::new();
    let mut args = mw_args.to_vec();
    args.extend_from_slice(filter_args);
    let sql = format!(
        "SELECT CAST((ts + {BJ_OFFSET}) / {unit} AS INTEGER), COUNT(DISTINCT {key})
         FROM message_mentions {mw} AND from_user != '' AND to_user != ''{filter_sql}
         GROUP BY CAST((ts + {BJ_OFFSET}) / {unit} AS INTEGER)"
    );
    if let Ok(rows) = app.db.query(&sql, &args) {
        for r in rows {
            out.insert(r[0].as_i64(), r[1].as_i64());
        }
    }
    out
}

fn mention_total(
    app: &Arc<App>,
    mw: &str,
    mw_args: &[SqlVal],
    filter_sql: &str,
    filter_args: &[SqlVal],
) -> i64 {
    let key = mention_key_expr();
    let mut args = mw_args.to_vec();
    args.extend_from_slice(filter_args);
    app.db
        .query(
            &format!(
                "SELECT COUNT(DISTINCT {key}) FROM message_mentions {mw}
                 AND from_user != '' AND to_user != ''{filter_sql}"
            ),
            &args,
        )
        .ok()
        .and_then(|r| r.first().map(|row| row[0].as_i64()))
        .unwrap_or(0)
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

impl BanBoard {
    fn unknown_total(&self) -> i64 {
        self.rows.iter().map(|r| r.unknown).sum()
    }
    fn undeclared_total(&self) -> i64 {
        self.rows.iter().map(|r| r.undeclared).sum()
    }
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
                let next = if k + 1 < j {
                    Some(&events[k + 1])
                } else {
                    None
                };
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
        BanBoard {
            rows,
            unattributed,
            cut_short,
            ongoing,
            unknown_duration,
        }
    }
    (
        tally(events, start, end, true),
        tally(events, start, end, false),
    )
}

fn sort_bans(rows: Vec<BanTally>, key: &str) -> Vec<Value> {
    let mut rows = rows;
    match key {
        "secs" => {
            rows.retain(|r| r.secs > 0);
            rows.sort_by(|a, b| {
                b.secs
                    .cmp(&a.secs)
                    .then_with(|| b.times.cmp(&a.times))
                    .then_with(|| a.person_id.cmp(&b.person_id))
            });
        }
        "longest" => {
            rows.retain(|r| r.longest > 0);
            rows.sort_by(|a, b| {
                b.longest
                    .cmp(&a.longest)
                    .then_with(|| b.secs.cmp(&a.secs))
                    .then_with(|| a.person_id.cmp(&b.person_id))
            });
        }
        "declared" => {
            rows.retain(|r| r.declared > 0);
            rows.sort_by(|a, b| {
                b.declared
                    .cmp(&a.declared)
                    .then_with(|| b.times.cmp(&a.times))
                    .then_with(|| a.person_id.cmp(&b.person_id))
            });
        }
        _ => {
            rows.sort_by(|a, b| {
                b.times
                    .cmp(&a.times)
                    .then_with(|| b.secs.cmp(&a.secs))
                    .then_with(|| a.person_id.cmp(&b.person_id))
            });
        }
    }
    rows.iter().map(BanTally::to_json).collect()
}

// =====================================================================
// 个人报告（我的）：分桶对齐、指标、对比与群参与排行
// =====================================================================

#[derive(Clone)]
struct Bucket {
    label: String,
    key: i64,
}

fn make_buckets(kind: &str, since: i64, before: i64) -> Vec<Bucket> {
    let mut out = Vec::new();
    if before <= since {
        return out;
    }
    match kind {
        "hour" => {
            let h0 = bj_hour(since);
            let h1 = bj_hour(before - 1);
            for h in h0..=h1.min(h0 + 400) {
                out.push(Bucket {
                    label: format!("{:02}:00", h.rem_euclid(24)),
                    key: h,
                });
            }
        }
        "month" => {
            let d0 = bj_day(since);
            let d1 = bj_day(before - 1);
            let s = day_to_str(d0);
            let e = day_to_str(d1);
            let mut y = s[0..4].parse::<i64>().unwrap_or(1970);
            let mut m = s[5..7].parse::<u32>().unwrap_or(1);
            let ey = e[0..4].parse::<i64>().unwrap_or(1970);
            let em = e[5..7].parse::<u32>().unwrap_or(1);
            for _ in 0..480 {
                let first = civil_to_days(y, m, 1);
                let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                let next = civil_to_days(ny, nm, 1);
                let _ = next;
                out.push(Bucket {
                    label: format!("{y:04}-{m:02}"),
                    key: first,
                });
                if y == ey && m == em {
                    break;
                }
                y = ny;
                m = nm;
            }
        }
        _ => {
            let d0 = bj_day(since);
            let d1 = bj_day(before - 1);
            for d in d0..=d1.min(d0 + 800) {
                out.push(Bucket {
                    label: day_to_str(d),
                    key: d,
                });
            }
        }
    }
    out
}

fn fold_map(map: &BTreeMap<i64, i64>, kind: &str) -> BTreeMap<i64, i64> {
    if kind != "month" {
        return map.clone();
    }
    let mut out = BTreeMap::new();
    for (k, v) in map {
        *out.entry(month_start_day(*k)).or_default() += *v;
    }
    out
}

fn totals_by_bucket(
    facts: &[Fact],
    kind: &str,
    user_filter: Option<&str>,
    hour_maps: Option<&BTreeMap<i64, Totals>>,
) -> BTreeMap<i64, Totals> {
    if kind == "hour" {
        return hour_maps.cloned().unwrap_or_default();
    }
    let mut out: BTreeMap<i64, Totals> = BTreeMap::new();
    for f in facts {
        if let Some(uid) = user_filter
            && f.user != uid
        {
            continue;
        }
        let key = if kind == "month" {
            month_start_day(f.day)
        } else {
            f.day
        };
        out.entry(key).or_default().add(f);
    }
    out
}

// =====================================================================
// 身份资料与分群资料
// =====================================================================

fn load_user_profiles(
    app: &Arc<App>,
    login_filter: &str,
    ids: &[String],
) -> HashMap<String, (String, String)> {
    let mut out: HashMap<String, (String, String)> = HashMap::new();
    for chunk in ids.chunks(240) {
        let marks = vec!["?"; chunk.len()].join(",");
        let (sql, mut args) = if login_filter.is_empty() {
            (
                format!(
                    "SELECT user_id, name, avatar FROM stats_user_profiles WHERE user_id IN ({marks})"
                ),
                Vec::new(),
            )
        } else {
            (
                format!(
                    "SELECT user_id, name, avatar FROM stats_user_profiles WHERE login_id = ? AND user_id IN ({marks})"
                ),
                vec![SqlVal::Text(login_filter.to_string())],
            )
        };
        for id in chunk {
            args.push(SqlVal::Text(id.clone()));
        }
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                let uid = r[0].as_str().to_string();
                let name = r[1].as_str().to_string();
                let avatar = r[2].as_str().to_string();
                let entry = out.entry(uid).or_default();
                if entry.0.is_empty() && !name.is_empty() {
                    entry.0 = name;
                }
                if entry.1.is_empty() && !avatar.is_empty() {
                    entry.1 = avatar;
                }
            }
        }
    }
    out
}

fn load_group_profiles(
    app: &Arc<App>,
    login_filter: &str,
    ids: &[String],
) -> HashMap<String, (String, String)> {
    let mut out: HashMap<String, (String, String)> = HashMap::new();
    for chunk in ids.chunks(240) {
        let marks = vec!["?"; chunk.len()].join(",");
        let (sql, mut args) = if login_filter.is_empty() {
            (
                format!(
                    "SELECT group_id, name, avatar FROM stats_group_profiles WHERE group_id IN ({marks})"
                ),
                Vec::new(),
            )
        } else {
            (
                format!(
                    "SELECT group_id, name, avatar FROM stats_group_profiles WHERE login_id = ? AND group_id IN ({marks})"
                ),
                vec![SqlVal::Text(login_filter.to_string())],
            )
        };
        for id in chunk {
            args.push(SqlVal::Text(id.clone()));
        }
        if let Ok(rows) = app.db.query(&sql, &args) {
            for r in rows {
                let gid = r[0].as_str().to_string();
                let name = r[1].as_str().to_string();
                let avatar = r[2].as_str().to_string();
                let entry = out.entry(gid).or_default();
                if entry.0.is_empty() && !name.is_empty() {
                    entry.0 = name;
                }
                if entry.1.is_empty() && !avatar.is_empty() {
                    entry.1 = avatar;
                }
            }
        }
    }
    out
}

fn attach_people(obj: &mut Value, profiles: &HashMap<String, (String, String)>) {
    let Some(map) = obj.as_object_mut() else {
        return;
    };
    let uid = map
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if uid.is_empty() {
        return;
    }
    let (name, avatar) = profiles.get(&uid).cloned().unwrap_or_default();
    map.insert("name".into(), json!(name));
    map.insert("avatar".into(), json!(avatar));
}

fn attach_groups(obj: &mut Value, profiles: &HashMap<String, (String, String)>) {
    let Some(map) = obj.as_object_mut() else {
        return;
    };
    let gid = map
        .get("group_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if gid.is_empty() {
        return;
    }
    let (name, avatar) = profiles.get(&gid).cloned().unwrap_or_default();
    map.insert("name".into(), json!(name));
    map.insert("avatar".into(), json!(avatar));
}

fn enrich_people(detail: &mut Value, login_filter: &str, app: &Arc<App>) {
    let mut ids: HashSet<String> = HashSet::new();
    let add_from_array = |arr: Option<&Vec<Value>>, ids: &mut HashSet<String>| {
        if let Some(arr) = arr {
            for item in arr {
                if let Some(uid) = item.get("user_id").and_then(Value::as_str)
                    && !uid.is_empty()
                {
                    ids.insert(uid.to_string());
                }
            }
        }
    };
    add_from_array(detail.get("users").and_then(Value::as_array), &mut ids);
    for key in [
        "mention_given",
        "mention_received",
        "reply_given",
        "reply_received",
    ] {
        add_from_array(detail.get(key).and_then(Value::as_array), &mut ids);
    }
    if let Some(bans) = detail.get("bans") {
        for key in ["by_member", "by_operator", "by_times", "operator_times"] {
            add_from_array(bans.get(key).and_then(Value::as_array), &mut ids);
        }
    }
    if let Some(uid) = detail.pointer("/mine/user_id").and_then(Value::as_str)
        && !uid.is_empty()
    {
        ids.insert(uid.to_string());
    }
    if let Some(arr) = detail.pointer("/mine/guilds").and_then(Value::as_array) {
        for item in arr {
            if let Some(uid) = item.get("user_id").and_then(Value::as_str)
                && !uid.is_empty()
            {
                ids.insert(uid.to_string());
            }
        }
    }
    let id_list: Vec<String> = ids.into_iter().collect();
    let profiles = load_user_profiles(app, login_filter, &id_list);

    let mut group_ids: HashSet<String> = HashSet::new();
    for key in ["guilds"] {
        if let Some(arr) = detail.get(key).and_then(Value::as_array) {
            for item in arr {
                if let Some(gid) = item.get("group_id").and_then(Value::as_str)
                    && !gid.is_empty()
                {
                    group_ids.insert(gid.to_string());
                }
            }
        }
    }
    if let Some(arr) = detail.pointer("/mine/guilds").and_then(Value::as_array) {
        for item in arr {
            if let Some(gid) = item.get("group_id").and_then(Value::as_str)
                && !gid.is_empty()
            {
                group_ids.insert(gid.to_string());
            }
        }
    }
    let gid_list: Vec<String> = group_ids.into_iter().collect();
    let groups = load_group_profiles(app, login_filter, &gid_list);

    if let Some(obj) = detail.as_object_mut() {
        if let Some(Value::Array(arr)) = obj.get_mut("users") {
            for item in arr.iter_mut() {
                attach_people(item, &profiles);
            }
        }
        for key in [
            "mention_given",
            "mention_received",
            "reply_given",
            "reply_received",
        ] {
            if let Some(Value::Array(arr)) = obj.get_mut(key) {
                for item in arr.iter_mut() {
                    attach_people(item, &profiles);
                }
            }
        }
        if let Some(Value::Object(bans)) = obj.get_mut("bans") {
            for key in ["by_member", "by_operator", "by_times", "operator_times"] {
                if let Some(Value::Array(arr)) = bans.get_mut(key) {
                    for item in arr.iter_mut() {
                        attach_people(item, &profiles);
                    }
                }
            }
        }
        if let Some(Value::Array(arr)) = obj.get_mut("guilds") {
            for item in arr.iter_mut() {
                attach_groups(item, &groups);
            }
        }
    }
    if let Some(mine) = detail.get_mut("mine").and_then(Value::as_object_mut) {
        let uid = mine
            .get("user_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !uid.is_empty() {
            let (name, avatar) = profiles.get(&uid).cloned().unwrap_or_default();
            mine.insert("name".into(), json!(name));
            mine.insert("avatar".into(), json!(avatar));
        }
        if let Some(Value::Array(arr)) = mine.get_mut("guilds") {
            for item in arr.iter_mut() {
                attach_groups(item, &groups);
            }
        }
    }
}

// =====================================================================
// 主入口
// =====================================================================

fn canonical_params_for_cache(params: &Value) -> String {
    let mut clean = params.clone();
    if let Some(obj) = clean.as_object_mut() {
        obj.remove("token");
    }
    clean.to_string()
}

fn min_day_for_scope(
    app: &Arc<App>,
    agg_where: &str,
    agg_args: &[SqlVal],
    user: Option<&str>,
    use_agg: bool,
) -> Option<i64> {
    let mut args = agg_args.to_vec();
    if use_agg {
        let mut sql =
            format!("SELECT MIN(day) FROM stats_daily_agg WHERE 1=1 {agg_where} AND cnt > 0");
        if let Some(uid) = user {
            // user_id 为 NOT NULL 列；直接等值可命中 idx_stats_agg_user_day，避免全范围扫描。
            sql.push_str(" AND user_id = ?");
            args.push(SqlVal::Text(uid.to_string()));
        }
        app.db
            .query(&sql, &args)
            .ok()
            .and_then(|r| r.first().map(|row| row[0].as_i64()))
            .filter(|d| *d > 0)
    } else {
        let mut sql =
            format!("SELECT MIN(timestamp) FROM messages WHERE 1=1 {agg_where} AND timestamp > 0");
        if let Some(uid) = user {
            sql.push_str(" AND COALESCE(user_id, '') = ?");
            args.push(SqlVal::Text(uid.to_string()));
        }
        app.db
            .query(&sql, &args)
            .ok()
            .and_then(|r| r.first().map(|row| row[0].as_i64()))
            .filter(|ts| *ts > 0)
            .map(bj_day)
    }
}

fn trend_entry(label: &str, t: &Totals) -> Value {
    json!({
        "day": label,
        "count": t.cnt, "chars": t.chars, "text_count": t.text_cnt,
        "emoji": t.face_cnt + t.anim_cnt, "reply_given": t.reply_cnt,
        "mention_given": 0, "mention_received": 0, "reply_received": 0,
        "image": t.image_cnt, "voice": t.voice_cnt, "video": t.video_cnt,
        "anim_emoji": t.anim_cnt, "face": t.face_cnt,
    })
}

fn reply_received_hourly(
    app: &Arc<App>,
    agg_where: &str,
    agg_args: &[SqlVal],
    self_id: &str,
    since: i64,
    before: i64,
) -> BTreeMap<i64, i64> {
    let mut out = BTreeMap::new();
    let self_raw = if self_id.is_empty() {
        ""
    } else {
        " AND reply_user != ?"
    };
    let mut args = agg_args.to_vec();
    if !self_id.is_empty() {
        args.push(SqlVal::Text(self_id.to_string()));
    }
    args.push(SqlVal::Int(since));
    args.push(SqlVal::Int(before));
    let sql = format!(
        "SELECT CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER), COUNT(*)
         FROM messages WHERE 1=1 {agg_where} AND COALESCE(reply_user, '') != ''
           AND reply_user != COALESCE(user_id, ''){self_raw}
           AND timestamp >= ? AND timestamp < ? GROUP BY 1"
    );
    if let Ok(rows) = app.db.query(&sql, &args) {
        for r in rows {
            out.insert(r[0].as_i64(), r[1].as_i64());
        }
    }
    out
}

fn rank_entries(map: &BTreeMap<String, i64>, limit: usize) -> Vec<Value> {
    let mut rows: Vec<(String, i64)> = map
        .iter()
        .filter(|(_, v)| **v > 0)
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(limit);
    rows.into_iter()
        .map(|(user_id, count)| json!({"user_id": user_id, "count": count}))
        .collect()
}

fn metric_name(metric: &str) -> &'static str {
    match metric {
        "chars" => "chars",
        "text" | "text_count" => "text_count",
        "emoji" => "emoji",
        "image" => "image",
        "voice" => "voice",
        "video" => "video",
        "anim_emoji" | "anim" => "anim_emoji",
        "face" => "face",
        "reply_given" => "reply_given",
        "reply_received" => "reply_received",
        "mention_given" => "mention_given",
        "mention_received" => "mention_received",
        _ => "count",
    }
}

pub(crate) async fn stats_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let started = Instant::now();
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let use_agg = app.db.stats_agg_ready();
    if !use_agg {
        // 存量物化层在后台建立；此时查询走原始表回退，立即可用且不阻塞事件处理。
        static ENSURE_STARTED: std::sync::OnceLock<AtomicBool> = std::sync::OnceLock::new();
        let flag = ENSURE_STARTED.get_or_init(|| AtomicBool::new(false));
        if !flag.swap(true, Ordering::AcqRel) {
            let db = app.db.clone();
            tokio::spawn(async move {
                let result = tokio::task::spawn_blocking(move || db.ensure_stats_agg()).await;
                if !matches!(result, Ok(Ok(_))) {
                    flag.store(false, Ordering::Release);
                }
            });
        }
    }
    let now = crate::util::now_secs();
    let since = params
        .get("since")
        .and_then(Value::as_i64)
        .unwrap_or(now - 7 * DAY);
    let before = params
        .get("before")
        .and_then(Value::as_i64)
        .unwrap_or(now + 1);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 100) as usize;
    let detail = params
        .get("detail")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_prev = params
        .get("include_prev")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_mine = params
        .get("include_mine")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_guilds = params
        .get("include_guilds")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let monthly = params.get("bucket").and_then(Value::as_str) == Some("month");
    let ban_sort = params
        .get("ban_sort")
        .and_then(Value::as_str)
        .unwrap_or("times");
    let broadcast = worker.manifest.requires_permission("broadcast");
    let scope_param = params.get("scope").and_then(Value::as_str).unwrap_or("");
    let scope_all = scope_param == "all";
    let scope_user = scope_param == "user";
    if scope_all && !broadcast {
        return Err(ProtoError::new(
            "permission_denied",
            "all-group stats requires broadcast permission",
        ));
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
        return Err(ProtoError::new(
            "permission_denied",
            "stats for another user requires broadcast",
        ));
    }
    let cross_scope = scope_all || scope_user;
    let catalog = app.platform_catalog();
    let peer_channel: Option<String> = match (
        params
            .get("peer_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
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
            return Err(ProtoError::new(
                "cross_scope_denied",
                "stats query outside grant channel",
            ));
        }
    }
    let login_filter = if broadcast {
        params
            .get("login_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| grant.login_id.clone())
    } else {
        grant.login_id.clone()
    };
    let mut scope_group: Option<String> = None;
    if let Some(channel) = peer_channel.as_deref() {
        scope_group = params
            .get("group_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                if params
                    .get("target_kind")
                    .and_then(Value::as_str)
                    .and_then(ConversationKind::parse)
                    == Some(ConversationKind::Group)
                {
                    Some(channel.to_string())
                } else {
                    None
                }
            });
    } else if cross_scope {
        if scope_all
            && let Some(group) = params
                .get("group_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            scope_group = Some(group.to_string());
        }
    } else if let Some(group) = &grant.group_id {
        if let Some(req) = params.get("group_id").and_then(Value::as_str)
            && req != group
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "stats query outside grant group",
            ));
        }
        scope_group = Some(group.clone());
    } else {
        let req = params
            .get("channel_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let channel = req.unwrap_or(grant.channel_id.as_str());
        if !grant.channel_id.is_empty() && channel != grant.channel_id.as_str() {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "stats query outside grant channel",
            ));
        }
    }

    // 精确结果缓存：写版本号 + 授权身份 + 规范化参数（不含一次性 token）。
    let cache = STATS_CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let cache_key = format!(
        "r{}|f={}|pkg={}|l={}|p={}|c={}|g={}|s={}|u={}|a={}|{}",
        app.db.revision(),
        worker.feature,
        worker.manifest.id,
        grant.login_id,
        grant.platform,
        grant.channel_id,
        grant.group_id.clone().unwrap_or_default(),
        grant.self_id,
        req_user.clone().unwrap_or_default(),
        grant.actor.user_id,
        canonical_params_for_cache(&params),
    );
    if let Ok(guard) = cache.lock()
        && let Some((ts, hit)) = guard.get(&cache_key)
        && ts.elapsed().as_millis() < CACHE_TTL_MS as u128
    {
        return Ok(hit.clone());
    }

    let self_id = grant.self_id.clone();
    let (scope_sql, agg_args) = agg_scope(
        &login_filter,
        peer_channel.as_deref(),
        scope_group.as_deref(),
        cross_scope,
        &grant,
        &self_id,
    );
    let agg_where = scope_sql.clone();
    let prof = std::env::var("ACUMEN_STATS_PROFILE").is_ok();
    let pt = Instant::now();
    let (facts, agg_rows, raw_rows) =
        facts_for_range(app, since, before, now, &agg_where, &agg_args, use_agg);
    if prof {
        eprintln!(
            "PROF facts {}ms agg={} raw={}",
            pt.elapsed().as_millis(),
            agg_rows,
            raw_rows
        );
    }
    let mut user_totals: BTreeMap<String, Totals> = BTreeMap::new();
    let mut all = Totals::default();
    for f in &facts {
        all.add(f);
        if !f.user.is_empty() {
            user_totals.entry(f.user.clone()).or_default().add(f);
        }
    }
    let mut by_user: Vec<Value> = user_totals
        .iter()
        .map(|(u, t)| json!({"user_id": u, "count": t.cnt}))
        .collect();
    by_user.sort_by(|a, b| {
        b["count"]
            .as_i64()
            .cmp(&a["count"].as_i64())
            .then_with(|| a["user_id"].as_str().cmp(&b["user_id"].as_str()))
    });
    by_user.truncate(limit);

    let daily = {
        let mut out: BTreeMap<i64, Totals> = BTreeMap::new();
        for f in &facts {
            out.entry(f.day).or_default().add(f);
        }
        out
    };
    let d0 = bj_day(since);
    let d1 = bj_day(before - 1);
    let bucket_param = params.get("bucket").and_then(Value::as_str).unwrap_or("");
    let mut trend_d0 = d0;
    if since <= 0 {
        trend_d0 = min_day_for_scope(app, &agg_where, &agg_args, None, use_agg).unwrap_or(d1 + 1);
    }
    let span_days = (d1 - trend_d0 + 1).clamp(0, 4000);
    let monthly_trend = monthly
        || bucket_param == "month"
        || (bucket_param != "day" && bucket_param != "hour" && span_days > 120);

    // 互动数据（艾特 / 回复 / 禁言）在 detail 时才计算。
    let detail_requested = detail;

    let mut by_day: Vec<Value> = Vec::new();
    let mut trend: Vec<Value> = Vec::new();
    let mut trend_types: Vec<Value> = Vec::new();
    let mut hour_totals: Option<BTreeMap<i64, Totals>> = None;
    if bucket_param == "hour" && before > since && before - since <= 2 * DAY {
        let ht = range_hour_totals(app, &agg_where, &agg_args, since, before, None);
        let h0 = bj_hour(since);
        let h1 = bj_hour(before - 1);
        for h in h0..=h1.min(h0 + 48) {
            let t = ht.get(&h).cloned().unwrap_or_default();
            let label = format!("{:02}:00", h.rem_euclid(24));
            let e = trend_entry(&label, &t);
            by_day.push(json!({"day": label, "count": t.cnt}));
            trend_types.push(json!({
                "day": label, "text": t.text_cnt, "image": t.image_cnt,
                "voice": t.voice_cnt, "video": t.video_cnt, "anim_emoji": t.anim_cnt, "face": t.face_cnt,
            }));
            trend.push(e);
        }
        hour_totals = Some(ht);
    } else if span_days > 0 && d1 >= trend_d0 {
        if monthly_trend {
            let totals_m = totals_by_bucket(&facts, "month", None, None);
            for b in make_buckets("month", day_start(trend_d0), before) {
                let t = totals_m.get(&b.key).cloned().unwrap_or_default();
                let e = trend_entry(&b.label, &t);
                by_day.push(json!({"day": b.label, "count": t.cnt}));
                trend_types.push(json!({
                    "day": b.label, "text": t.text_cnt, "image": t.image_cnt,
                    "voice": t.voice_cnt, "video": t.video_cnt, "anim_emoji": t.anim_cnt, "face": t.face_cnt,
                }));
                trend.push(e);
            }
        } else {
            for d in trend_d0..=d1.min(trend_d0 + 800) {
                let t = daily.get(&d).cloned().unwrap_or_default();
                let label = day_to_str(d);
                let e = trend_entry(&label, &t);
                by_day.push(json!({"day": label, "count": t.cnt}));
                trend_types.push(json!({
                    "day": label, "text": t.text_cnt, "image": t.image_cnt,
                    "voice": t.voice_cnt, "video": t.video_cnt, "anim_emoji": t.anim_cnt, "face": t.face_cnt,
                }));
                trend.push(e);
            }
        }
    }
    let hourly = hourly_counts(app, since, before, now, &agg_where, &agg_args, use_agg);
    let by_hour: Vec<Value> = hourly
        .iter()
        .enumerate()
        .map(|(h, c)| json!({"hour": format!("{h:02}"), "count": c}))
        .collect();

    let mut out = json!({
        "since": since, "before": before, "total": all.cnt,
        "by_user": by_user, "by_day": by_day, "by_hour": by_hour,
    });
    if !detail_requested {
        out["meta"] = json!({"engine": "stats_agg_v2", "elapsed_ms": started.elapsed().as_millis() as u64,
            "agg_rows": agg_rows, "raw_rows": raw_rows});
        if let Ok(mut guard) = cache.lock() {
            if guard.len() >= CACHE_MAX {
                let now_i = Instant::now();
                guard.retain(|_, (ts, _)| {
                    now_i.duration_since(*ts).as_millis() < CACHE_TTL_MS as u128
                });
                if guard.len() >= CACHE_MAX {
                    guard.clear();
                }
            }
            guard.insert(cache_key, (Instant::now(), out.clone()));
        }
        return Ok(out);
    }

    // -----------------------------------------------------------------
    // 详细榜单
    // -----------------------------------------------------------------
    let rank_by_raw = params
        .get("rank_by")
        .and_then(Value::as_str)
        .unwrap_or("count");
    let rank_by = metric_name(rank_by_raw);
    let mut users: Vec<Value> = user_totals
        .iter()
        .map(|(u, t)| {
            let mut v = t.to_types();
            v["user_id"] = json!(u);
            v["count"] = json!(t.cnt);
            v["chars"] = json!(t.chars);
            v["text_count"] = json!(t.text_cnt);
            v["emoji"] = json!(t.face_cnt + t.anim_cnt);
            v["reply_given"] = json!(t.reply_cnt);
            v["image"] = json!(t.image_cnt);
            v["voice"] = json!(t.voice_cnt);
            v["video"] = json!(t.video_cnt);
            v["face"] = json!(t.face_cnt);
            v["active_days"] = json!(t.active_days.len() as i64);
            v
        })
        .collect();
    users.sort_by(|a, b| {
        let av = a.get(rank_by).and_then(Value::as_i64).unwrap_or(0);
        let bv = b.get(rank_by).and_then(Value::as_i64).unwrap_or(0);
        bv.cmp(&av)
            .then_with(|| a["user_id"].as_str().cmp(&b["user_id"].as_str()))
    });
    users.truncate(limit);

    // 艾特窄表（日物化层优先；小时/边界走原始表单次扫描）
    let (mw, mw_args) = mention_scope(
        &login_filter,
        &grant,
        scope_group.as_deref(),
        cross_scope,
        &self_id,
        since,
        before,
    );
    let mdata = mention_data(
        app,
        &login_filter,
        &grant,
        scope_group.as_deref(),
        cross_scope,
        &self_id,
        since,
        before,
        now,
        use_agg,
    );
    let mention_given_map = mdata.given.clone();
    let mention_received_map = mdata.received.clone();
    let mention_day_map = mdata.day.clone();
    let mention_guilds_map = mdata.guilds.clone();

    let (reply_received_map, reply_received_day) = reply_counts(
        app, since, before, now, &agg_where, &agg_args, &self_id, use_agg,
    );

    // 回复他人（发起）来自事实集
    let mut reply_given_map: BTreeMap<String, i64> = BTreeMap::new();
    for (u, t) in &user_totals {
        if t.reply_cnt > 0 {
            reply_given_map.insert(u.clone(), t.reply_cnt);
        }
    }

    // 填充趋势：艾特与回复
    let label_for_day = |d: i64| -> String {
        if monthly_trend {
            month_key(d)
        } else {
            day_to_str(d)
        }
    };
    let mut mention_trend_given_map: BTreeMap<String, i64> = BTreeMap::new();
    let mut reply_received_trend: BTreeMap<String, i64> = BTreeMap::new();
    let mut reply_given_trend: BTreeMap<String, i64> = BTreeMap::new();
    if bucket_param == "hour" {
        for (h, v) in mention_grouped(app, &mw, &mw_args, "", &[], HOUR) {
            mention_trend_given_map.insert(format!("{:02}:00", h.rem_euclid(24)), v);
        }
        for (h, v) in reply_received_hourly(app, &agg_where, &agg_args, &self_id, since, before) {
            reply_received_trend.insert(format!("{:02}:00", h.rem_euclid(24)), v);
        }
        if let Some(ht) = &hour_totals {
            for (h, t) in ht {
                reply_given_trend.insert(format!("{:02}:00", h.rem_euclid(24)), t.reply_cnt);
            }
        }
    } else {
        for (d, v) in &mention_day_map {
            *mention_trend_given_map
                .entry(label_for_day(*d))
                .or_default() += *v;
        }
        for (d, v) in &reply_received_day {
            *reply_received_trend.entry(label_for_day(*d)).or_default() += *v;
        }
        for f in &facts {
            *reply_given_trend.entry(label_for_day(f.day)).or_default() += f.reply_cnt;
        }
    }
    for e in trend.iter_mut() {
        let dk = e["day"].as_str().unwrap_or("").to_string();
        e["mention_given"] = json!(mention_trend_given_map.get(&dk).copied().unwrap_or(0));
        e["mention_received"] = json!(mention_trend_given_map.get(&dk).copied().unwrap_or(0));
        e["reply_received"] = json!(reply_received_trend.get(&dk).copied().unwrap_or(0));
        e["reply_given"] = json!(reply_given_trend.get(&dk).copied().unwrap_or(0));
    }

    // 禁言两本账
    let bans = if let Some(group) = scope_group.as_deref().filter(|_| !cross_scope) {
        let rows = app
            .db
            .query(
                "SELECT user_id, operator_id, time, duration FROM member_bans
                 WHERE guild_id = ? AND time >= ? AND time < ? ORDER BY user_id, time LIMIT 20000",
                &[
                    SqlVal::Text(group.to_string()),
                    SqlVal::Int(since.saturating_sub(7 * DAY)),
                    SqlVal::Int(before),
                ],
            )
            .unwrap_or_default();
        let events: Vec<BanEvent> = rows
            .iter()
            .map(|r| BanEvent {
                user_id: r[0].as_str().to_string(),
                operator_id: r[1].as_str().to_string(),
                time: r[2].as_i64(),
                duration: r[3].as_i64(),
            })
            .collect();
        let (by_member, by_operator) = bans_tally(&events, since, before);
        json!({
            "by_member": sort_bans(by_member.rows.clone(), ban_sort),
            "by_operator": sort_bans(by_operator.rows.clone(), ban_sort),
            "by_times": sort_bans(by_member.rows.clone(), "times"),
            "operator_times": sort_bans(by_operator.rows.clone(), "times"),
            "unattributed": by_operator.unattributed,
            "cut_short": by_member.cut_short,
            "ongoing": by_member.ongoing,
            "unknown_duration": by_member.unknown_duration,
            "unknown_total": by_member.unknown_total(),
            "undeclared_total": by_member.undeclared_total(),
            "operator_unknown_total": by_operator.unknown_total(),
            "operator_undeclared_total": by_operator.undeclared_total(),
            "declared_basis": true,
            "notes": Vec::<String>::new(),
        })
    } else {
        json!({"by_member": [], "by_operator": [], "by_times": [], "operator_times": [],
            "unattributed": 0, "cut_short": 0, "ongoing": 0, "unknown_duration": 0,
            "unknown_total": 0, "undeclared_total": 0,
            "operator_unknown_total": 0, "operator_undeclared_total": 0,
            "declared_basis": true, "notes": Vec::<String>::new()})
    };

    let active_users = user_totals.values().filter(|t| t.cnt > 0).count() as i64;
    let mut detail = json!({
        "users": users,
        "active_users": active_users,
        "summary": {
            "count": all.cnt, "chars": all.chars, "text_count": all.text_cnt,
            "emoji": all.face_cnt + all.anim_cnt, "image": all.image_cnt,
            "voice": all.voice_cnt, "video": all.video_cnt,
            "anim_emoji": all.anim_cnt, "face": all.face_cnt,
            "reply_given": all.reply_cnt, "active_users": active_users,
            "active_days": all.active_days.len() as i64,
            "mention_given_total": mention_given_map.values().sum::<i64>(),
            "mention_received_total": mention_received_map.values().sum::<i64>(),
            "reply_given_total": reply_given_map.values().sum::<i64>(),
            "reply_received_total": reply_received_map.values().sum::<i64>(),
            "mention_given_people": mention_given_map.values().filter(|v| **v > 0).count() as i64,
            "mention_received_people": mention_received_map.values().filter(|v| **v > 0).count() as i64,
            "reply_given_people": reply_given_map.values().filter(|v| **v > 0).count() as i64,
            "reply_received_people": reply_received_map.values().filter(|v| **v > 0).count() as i64,
        },
        "types": all.to_types(),
        "trend": trend,
        "trend_types": trend_types,
        "hourly": by_hour,
        "mention_given": rank_entries(&mention_given_map, limit),
        "mention_received": rank_entries(&mention_received_map, limit),
        "reply_given": rank_entries(&reply_given_map, limit),
        "reply_received": rank_entries(&reply_received_map, limit),
        "mention_trend_given": mention_trend_given_map,
        "mention_trend_received": mention_trend_given_map,
        "bans": bans,
    });
    if prof {
        eprintln!("PROF boards {}ms", pt.elapsed().as_millis());
    }

    // 分群榜与分群走势（所有群 / 跨群 / 我的）
    if include_guilds || cross_scope {
        let mut gmap: BTreeMap<String, Totals> = BTreeMap::new();
        let mut gusers: BTreeMap<String, HashSet<String>> = BTreeMap::new();
        let mut gtrend: BTreeMap<(String, i64), i64> = BTreeMap::new();
        for f in &facts {
            if f.group.is_empty() {
                continue;
            }
            gmap.entry(f.group.clone()).or_default().add(f);
            if !f.user.is_empty() && f.cnt > 0 {
                gusers
                    .entry(f.group.clone())
                    .or_default()
                    .insert(f.user.clone());
            }
            *gtrend.entry((f.group.clone(), f.day)).or_default() += f.cnt;
        }
        let mut guilds: Vec<Value> = gmap
            .iter()
            .map(|(g, t)| {
                json!({
                    "group_id": g, "count": t.cnt,
                    "users": gusers.get(g).map(|s| s.len()).unwrap_or(0) as i64,
                    "chars": t.chars, "text_count": t.text_cnt,
                    "emoji": t.face_cnt + t.anim_cnt, "image": t.image_cnt,
                    "voice": t.voice_cnt, "video": t.video_cnt,
                    "anim_emoji": t.anim_cnt, "face": t.face_cnt,
                    "reply_given": t.reply_cnt,
                })
            })
            .collect();
        guilds.sort_by(|a, b| {
            b["count"]
                .as_i64()
                .cmp(&a["count"].as_i64())
                .then_with(|| a["group_id"].as_str().cmp(&b["group_id"].as_str()))
        });
        let top_guilds: Vec<String> = guilds
            .iter()
            .take(10)
            .filter_map(|g| g["group_id"].as_str().map(str::to_string))
            .collect();
        let mut guild_trend: Vec<Value> = Vec::new();
        if bucket_param == "hour" && before > since && before - since <= 2 * DAY {
            let mut args = agg_args.to_vec();
            args.push(SqlVal::Int(since));
            args.push(SqlVal::Int(before));
            let sql = format!(
                "SELECT COALESCE(group_id, ''), CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER), COUNT(*)
                 FROM messages WHERE 1=1 {agg_where} AND timestamp >= ? AND timestamp < ?
                   AND COALESCE(group_id, '') != ''
                 GROUP BY COALESCE(group_id, ''), CAST((timestamp + {BJ_OFFSET}) / {HOUR} AS INTEGER)"
            );
            if let Ok(rows) = app.db.query(&sql, &args) {
                for r in rows {
                    let g = r[0].as_str().to_string();
                    if top_guilds.contains(&g) {
                        guild_trend.push(json!({
                            "group_id": g,
                            "day": format!("{:02}:00", r[1].as_i64().rem_euclid(24)),
                            "count": r[2].as_i64(),
                        }));
                    }
                }
            }
        } else {
            for ((g, d), c) in gtrend {
                if top_guilds.contains(&g) {
                    guild_trend.push(json!({"group_id": g, "day": label_for_day(d), "count": c}));
                }
            }
        }
        detail["guilds"] = json!(guilds);
        detail["guild_trend"] = json!(guild_trend);
        detail["mention_guilds"] = json!(rank_entries(&mention_guilds_map, limit));
    }

    if include_prev {
        let span = (before - since).max(0);
        let (pfacts, _, _) = facts_for_range(
            app,
            since - span,
            since,
            now,
            &agg_where,
            &agg_args,
            use_agg,
        );
        let mut pt = Totals::default();
        let mut pu: BTreeMap<String, i64> = BTreeMap::new();
        for f in &pfacts {
            pt.add(f);
            if !f.user.is_empty() {
                *pu.entry(f.user.clone()).or_default() += f.cnt;
            }
        }
        let prev_users: Vec<Value> = rank_entries(&pu, limit);
        detail["prev"] = json!({"total": pt.cnt, "types": pt.to_types(), "by_user": prev_users});
    }

    // -----------------------------------------------------------------
    // 个人报告（我的）
    // -----------------------------------------------------------------
    let need_mine = include_mine || (scope_user && req_user.is_some());
    if need_mine && let Some(uid) = req_user.as_deref() {
        let mine_metric = params
            .get("mine_metric")
            .and_then(Value::as_str)
            .map(metric_name)
            .unwrap_or(rank_by);
        let mine_min_day = if since <= 0 {
            min_day_for_scope(app, &agg_where, &agg_args, Some(uid), use_agg)
        } else {
            None
        };
        let first_seen_val = mine_min_day.map(day_start).unwrap_or(0);
        let eff_since = if since <= 0 {
            mine_min_day
                .map(day_start)
                .unwrap_or_else(|| bj_today_ts(now))
        } else {
            since
        };
        let bucket_kind = match params.get("bucket").and_then(Value::as_str) {
            Some("hour") => "hour",
            Some("month") => "month",
            Some("day") => "day",
            _ => {
                if since > 0 && before - since <= DAY {
                    "hour"
                } else if (bj_day(before - 1) - bj_day(eff_since) + 1) > 120 {
                    "month"
                } else {
                    "day"
                }
            }
        };
        let buckets = make_buckets(bucket_kind, eff_since, before);
        let mine_t = facts
            .iter()
            .filter(|f| f.user == uid)
            .fold(Totals::default(), |mut t, f| {
                t.add(f);
                t
            });

        // 小时槽 Totals（来自原始消息，区间 ≤1 天，按用户/全群分别统计）
        let mine_hour_map = if bucket_kind == "hour" {
            Some(range_hour_totals(
                app,
                &agg_where,
                &agg_args,
                since,
                before,
                Some(uid),
            ))
        } else {
            None
        };
        let group_compare = scope_group.is_some();
        let group_hour_map = if bucket_kind == "hour" && group_compare {
            Some(range_hour_totals(
                app, &agg_where, &agg_args, since, before, None,
            ))
        } else {
            None
        };
        let mine_by_bucket =
            totals_by_bucket(&facts, bucket_kind, Some(uid), mine_hour_map.as_ref());
        let group_by_bucket = totals_by_bucket(&facts, bucket_kind, None, group_hour_map.as_ref());

        // 指标排名地图（全量用户）：支持事实指标与互动指标
        let metric_rank_map: BTreeMap<String, i64> = match mine_metric {
            "mention_given" => mention_given_map.clone(),
            "mention_received" => mention_received_map.clone(),
            "reply_received" => reply_received_map.clone(),
            other => user_totals
                .iter()
                .map(|(u, t)| (u.clone(), t.metric(other)))
                .collect(),
        };
        let mine_val = metric_rank_map.get(uid).copied().unwrap_or(0);
        let people = metric_rank_map.values().filter(|v| **v > 0).count() as i64;
        let rank = if mine_val > 0 {
            metric_rank_map.values().filter(|v| **v > mine_val).count() as i64 + 1
        } else {
            0
        };
        let total_metric: i64 = metric_rank_map.values().sum();
        let share = if total_metric > 0 {
            (mine_val as f64 * 10000.0 / total_metric as f64).round() / 100.0
        } else {
            0.0
        };

        // 互动指标分桶（日/月；小时桶直接查原始表）
        let unit = if bucket_kind == "hour" { HOUR } else { DAY };
        let mut mine_bucket_override: Option<BTreeMap<i64, i64>> = None;
        let mut group_bucket_override: Option<BTreeMap<i64, i64>> = None;
        match mine_metric {
            "mention_given" | "mention_received" => {
                let (is_given, col) = if mine_metric == "mention_given" {
                    (true, "from_user")
                } else {
                    (false, "to_user")
                };
                let mine_map = mention_grouped(
                    app,
                    &mw,
                    &mw_args,
                    &format!(" AND {col} = ?"),
                    &[SqlVal::Text(uid.to_string())],
                    unit,
                );
                mine_bucket_override = Some(fold_map(&mine_map, bucket_kind));
                if group_compare {
                    let gmap = mention_grouped(app, &mw, &mw_args, "", &[], unit);
                    group_bucket_override = Some(fold_map(&gmap, bucket_kind));
                }
                let _ = is_given;
            }
            "reply_received" => {
                let mine_map = reply_received_user_map(
                    app, &agg_where, &agg_args, &self_id, uid, since, before, now, unit, use_agg,
                );
                mine_bucket_override = Some(fold_map(&mine_map, bucket_kind));
                if group_compare {
                    // 全群被回复需按日汇总所有目标，不能按单个 user_id 过滤
                    let mut all_map: BTreeMap<i64, i64> = BTreeMap::new();
                    if bucket_kind != "hour" {
                        for (d, v) in &reply_received_day {
                            *all_map.entry(*d).or_default() += *v;
                        }
                    } else {
                        all_map = reply_received_hourly(
                            app, &agg_where, &agg_args, &self_id, since, before,
                        );
                    }
                    group_bucket_override = Some(fold_map(&all_map, bucket_kind));
                }
            }
            _ => {}
        }

        let mut comparison: Vec<Value> = Vec::new();
        let mut type_series: Vec<Value> = Vec::new();
        let mut active_buckets = 0i64;
        let mut peak_label = String::new();
        let mut peak_count = 0i64;
        for b in &buckets {
            let (mine_v, group_v, mine_tot, group_tot) = match mine_metric {
                "mention_given" | "mention_received" | "reply_received" => (
                    mine_bucket_override
                        .as_ref()
                        .and_then(|m| m.get(&b.key).copied())
                        .unwrap_or(0),
                    group_bucket_override
                        .as_ref()
                        .and_then(|m| m.get(&b.key).copied())
                        .unwrap_or(0),
                    mine_by_bucket.get(&b.key).cloned().unwrap_or_default(),
                    group_by_bucket.get(&b.key).cloned().unwrap_or_default(),
                ),
                _ => {
                    let mt = mine_by_bucket.get(&b.key).cloned().unwrap_or_default();
                    let gt = group_by_bucket.get(&b.key).cloned().unwrap_or_default();
                    if mine_metric == "types" {
                        (mt.cnt, gt.cnt, mt, gt)
                    } else {
                        (mt.metric(mine_metric), gt.metric(mine_metric), mt, gt)
                    }
                }
            };
            if mine_v > 0 {
                active_buckets += 1;
            }
            if mine_v > peak_count {
                peak_count = mine_v;
                peak_label = b.label.clone();
            }
            let _ = group_tot;
            comparison.push(json!({"day": b.label, "mine": mine_v, "group": group_v}));
            type_series.push(json!({
                "day": b.label,
                "text": mine_tot.text_cnt, "image": mine_tot.image_cnt,
                "voice": mine_tot.voice_cnt, "video": mine_tot.video_cnt,
                "anim_emoji": mine_tot.anim_cnt, "face": mine_tot.face_cnt,
            }));
        }
        let _ = &buckets;

        // 上一期合计（同为对齐后的等长/同口径区间，由插件传入）
        let prev_total = match (
            params.get("prev_since").and_then(Value::as_i64),
            params.get("prev_before").and_then(Value::as_i64),
        ) {
            (Some(ps), Some(pb)) if pb > ps => match mine_metric {
                "mention_given" | "mention_received" => {
                    let (pmw, pmw_args) = mention_scope(
                        &login_filter,
                        &grant,
                        scope_group.as_deref(),
                        cross_scope,
                        &self_id,
                        ps,
                        pb,
                    );
                    let col = if mine_metric == "mention_given" {
                        "from_user"
                    } else {
                        "to_user"
                    };
                    mention_total(
                        app,
                        &pmw,
                        &pmw_args,
                        &format!(" AND {col} = ?"),
                        &[SqlVal::Text(uid.to_string())],
                    )
                }
                "reply_received" => {
                    let m = reply_received_user_map(
                        app, &agg_where, &agg_args, &self_id, uid, ps, pb, now, DAY, use_agg,
                    );
                    m.values().sum()
                }
                other => {
                    let (pfacts, _, _) =
                        facts_for_range(app, ps, pb, now, &agg_where, &agg_args, use_agg);
                    pfacts
                        .iter()
                        .filter(|f| f.user == uid)
                        .fold(Totals::default(), |mut t, f| {
                            t.add(f);
                            t
                        })
                        .metric(other)
                }
            },
            _ => 0,
        };

        // 我的群参与排行（跨群我的）：按所选指标逐群统计
        let mut guild_rows: Vec<Value> = Vec::new();
        match mine_metric {
            "mention_given" | "mention_received" => {
                let col = if mine_metric == "mention_given" {
                    "from_user"
                } else {
                    "to_user"
                };
                let mine_g = app
                    .db
                    .query(
                        &format!(
                            "SELECT COALESCE(group_id, ''), COUNT(DISTINCT {}) FROM message_mentions {mw}
                             AND from_user != '' AND to_user != '' AND {col} = ?
                               AND COALESCE(group_id, '') != '' GROUP BY COALESCE(group_id, '')",
                            mention_key_expr()
                        ),
                        &{
                            let mut a = mw_args.clone();
                            a.push(SqlVal::Text(uid.to_string()));
                            a
                        },
                    )
                    .unwrap_or_default();
                let totals_g = app
                    .db
                    .query(
                        &format!(
                            "SELECT COALESCE(group_id, ''), COUNT(DISTINCT {}) FROM message_mentions {mw}
                             AND from_user != '' AND to_user != ''
                               AND COALESCE(group_id, '') != '' GROUP BY COALESCE(group_id, '')",
                            mention_key_expr()
                        ),
                        &mw_args,
                    )
                    .unwrap_or_default();
                let gtotal: HashMap<String, i64> = totals_g
                    .iter()
                    .map(|r| (r[0].as_str().to_string(), r[1].as_i64()))
                    .collect();
                for r in mine_g {
                    let g = r[0].as_str().to_string();
                    let c = r[1].as_i64();
                    if g.is_empty() || c <= 0 {
                        continue;
                    }
                    let total = gtotal.get(&g).copied().unwrap_or(0);
                    guild_rows.push(json!({
                        "group_id": g, "count": c, "group_total": total,
                        "share": if total > 0 { (c as f64 * 10000.0 / total as f64).round() / 100.0 } else { 0.0 }
                    }));
                }
            }
            "reply_received" => {
                let mut mine_g: BTreeMap<String, i64> = BTreeMap::new();
                if let Ok(rows) = app.db.query(
                    &format!(
                        "SELECT COALESCE(group_id, ''), COUNT(*) FROM messages
                         WHERE 1=1 {agg_where} AND COALESCE(reply_user, '') = ?
                           AND reply_user != COALESCE(user_id, '') AND timestamp >= ? AND timestamp < ?
                           AND COALESCE(group_id, '') != '' GROUP BY COALESCE(group_id, '')"
                    ),
                    &{
                        let mut a = agg_args.clone();
                        a.push(SqlVal::Text(uid.to_string()));
                        a.push(SqlVal::Int(since));
                        a.push(SqlVal::Int(before));
                        a
                    },
                ) {
                    for r in rows {
                        mine_g.insert(r[0].as_str().to_string(), r[1].as_i64());
                    }
                }
                let mut totals_g: BTreeMap<String, i64> = BTreeMap::new();
                let self_raw = if self_id.is_empty() {
                    ""
                } else {
                    " AND reply_user != ?"
                };
                if let Ok(rows) = app.db.query(
                    &format!(
                        "SELECT COALESCE(group_id, ''), COUNT(*) FROM messages
                         WHERE 1=1 {agg_where} AND COALESCE(reply_user, '') != ''
                           AND reply_user != COALESCE(user_id, ''){self_raw} AND timestamp >= ? AND timestamp < ?
                           AND COALESCE(group_id, '') != '' GROUP BY COALESCE(group_id, '')"
                    ),
                    &{
                        let mut a = agg_args.clone();
                        if !self_id.is_empty() {
                            a.push(SqlVal::Text(self_id.to_string()));
                        }
                        a.push(SqlVal::Int(since));
                        a.push(SqlVal::Int(before));
                        a
                    },
                ) {
                    for r in rows {
                        totals_g.insert(r[0].as_str().to_string(), r[1].as_i64());
                    }
                }
                for (g, c) in mine_g {
                    if c <= 0 {
                        continue;
                    }
                    let total = totals_g.get(&g).copied().unwrap_or(0);
                    guild_rows.push(json!({
                        "group_id": g, "count": c, "group_total": total,
                        "share": if total > 0 { (c as f64 * 10000.0 / total as f64).round() / 100.0 } else { 0.0 }
                    }));
                }
            }
            other => {
                let mut mine_g: BTreeMap<String, i64> = BTreeMap::new();
                let mut totals_g: BTreeMap<String, i64> = BTreeMap::new();
                for f in &facts {
                    if f.group.is_empty() {
                        continue;
                    }
                    if f.user == uid {
                        *mine_g.entry(f.group.clone()).or_default() += f.to_totals().metric(other);
                    }
                    *totals_g.entry(f.group.clone()).or_default() += f.to_totals().metric(other);
                }
                for (g, c) in mine_g {
                    if c <= 0 {
                        continue;
                    }
                    let total = totals_g.get(&g).copied().unwrap_or(0);
                    guild_rows.push(json!({
                        "group_id": g, "count": c, "group_total": total,
                        "share": if total > 0 { (c as f64 * 10000.0 / total as f64).round() / 100.0 } else { 0.0 }
                    }));
                }
            }
        }
        guild_rows.sort_by(|a, b| b["count"].as_i64().cmp(&a["count"].as_i64()));

        detail["mine"] = json!({
            "user_id": uid,
            "metric": mine_metric,
            "metric_value": mine_val,
            "count": mine_t.cnt,
            "chars": mine_t.chars,
            "text_count": mine_t.text_cnt,
            "emoji": mine_t.face_cnt + mine_t.anim_cnt,
            "image": mine_t.image_cnt,
            "voice": mine_t.voice_cnt,
            "video": mine_t.video_cnt,
            "anim_emoji": mine_t.anim_cnt,
            "face": mine_t.face_cnt,
            "reply_given": mine_t.reply_cnt,
            "rank": rank,
            "people": people,
            "share": share,
            "total": total_metric,
            "active_days": active_buckets,
            "peak_day": peak_label,
            "peak_label": peak_label,
            "peak_count": peak_count,
            "prev_total": prev_total,
            "types": mine_t.to_types(),
            "comparison": comparison,
            "type_series": type_series,
            "guilds": guild_rows,
            "first_seen": first_seen_val,
            "bucket": bucket_kind,
        });
    }

    enrich_people(&mut detail, &login_filter, app);
    out["detail"] = detail;
    out["meta"] = json!({
        "engine": "stats_agg_v2", "elapsed_ms": started.elapsed().as_millis() as u64,
        "agg_rows": agg_rows, "raw_rows": raw_rows, "fact_rows": facts.len(),
    });
    if prof {
        eprintln!("PROF total {}ms", pt.elapsed().as_millis());
    }
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= CACHE_MAX {
            let now_i = Instant::now();
            guard.retain(|_, (ts, _)| now_i.duration_since(*ts).as_millis() < CACHE_TTL_MS as u128);
            if guard.len() >= CACHE_MAX {
                guard.clear();
            }
        }
        guard.insert(cache_key, (Instant::now(), out.clone()));
    }
    Ok(out)
}
