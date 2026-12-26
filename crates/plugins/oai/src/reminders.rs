//! 房间里的提醒与定时任务：持久化在 data/oai/reminders.json，宿主 30 秒 tick 检查到期项。
use acumen_sdk::{JobEnvelope, PluginContext, Target};
use chrono::{
    Datelike, Duration as ChronoDuration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime,
    TimeZone,
};
use serde_json::{Value, json};
use std::path::PathBuf;

pub const MAX_JOBS: usize = 60;
pub const MAX_PER_GUEST: usize = 5;
const TICK_ID: &str = "reminder_tick";

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
fn beijing() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}
fn store_path(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir().join("reminders.json")
}

pub fn load(ctx: &PluginContext) -> Vec<Value> {
    std::fs::read_to_string(store_path(ctx))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
        .unwrap_or_default()
}
fn save(ctx: &PluginContext, items: &[Value]) -> Result<(), String> {
    let dir = ctx.data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = store_path(ctx);
    let tmp = dir.join("reminders.json.tmp");
    let body = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn clock_text(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| {
            d.with_timezone(&beijing())
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| ts.to_string())
}

pub fn parse_when(raw: &str, now_ts: i64) -> Result<i64, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("at 不能为空".into());
    }
    let now_dt = chrono::DateTime::from_timestamp(now_ts, 0)
        .unwrap()
        .with_timezone(&beijing());
    let today = now_dt.date_naive();
    let parse_hm = |s: &str| -> Result<NaiveTime, String> {
        NaiveTime::parse_from_str(s.trim(), "%H:%M")
            .or_else(|_| NaiveTime::parse_from_str(s.trim(), "%H:%M:%S"))
            .map_err(|_| format!("看不懂的时间：{raw}（示例：2026-10-19 08:30 或 08:30）"))
    };
    let (date, time_part) = if let Some(rest) = raw.strip_prefix("今天") {
        (today, rest.trim())
    } else if let Some(rest) = raw.strip_prefix("明天") {
        (today + ChronoDuration::days(1), rest.trim())
    } else if let Some(rest) = raw.strip_prefix("后天") {
        (today + ChronoDuration::days(2), rest.trim())
    } else if raw.contains('-') && raw.contains(' ') {
        let (d, t) = raw.split_once(' ').unwrap();
        let d = d.trim();
        let date = if d.matches('-').count() == 2 {
            NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| format!("看不懂的日期：{d}"))?
        } else if d.matches('-').count() == 1 {
            let md = NaiveDate::parse_from_str(&format!("{}-{}", now_dt.year(), d), "%Y-%m-%d")
                .map_err(|_| format!("看不懂的日期：{d}"))?;
            if md < today {
                NaiveDate::from_ymd_opt(now_dt.year() + 1, md.month(), md.day()).unwrap_or(md)
            } else {
                md
            }
        } else {
            return Err(format!("看不懂的日期：{d}"));
        };
        (date, t.trim())
    } else if raw.contains('-') && raw.matches('-').count() == 1 {
        // 裸 MM-DD 默认 09:00
        let (d, t) = (raw, "09:00");
        let md = NaiveDate::parse_from_str(&format!("{}-{}", now_dt.year(), d), "%Y-%m-%d")
            .map_err(|_| format!("看不懂的日期：{d}"))?;
        let date = if md < today {
            NaiveDate::from_ymd_opt(now_dt.year() + 1, md.month(), md.day()).unwrap_or(md)
        } else {
            md
        };
        (date, t)
    } else {
        (today, raw)
    };
    let time = parse_hm(time_part)?;
    let naive = NaiveDateTime::new(date, time);
    let ts = beijing()
        .from_local_datetime(&naive)
        .single()
        .map(|d| d.timestamp())
        .ok_or("时间无效")?;
    if ts <= now_ts + 20 && raw.chars().all(|c| c.is_ascii_digit() || c == ':') {
        let next_day = NaiveDateTime::new(today + ChronoDuration::days(1), time);
        return Ok(beijing()
            .from_local_datetime(&next_day)
            .single()
            .map(|d| d.timestamp())
            .unwrap_or(ts));
    }
    Ok(ts)
}

fn repeat_describe(v: &Value) -> String {
    match v.get("type").and_then(Value::as_str).unwrap_or("once") {
        "every" => {
            let m = v.get("minutes").and_then(Value::as_u64).unwrap_or(10);
            if m % 60 == 0 {
                format!("每 {} 小时", m / 60)
            } else {
                format!("每 {m} 分钟")
            }
        }
        "daily" => "每天".into(),
        "weekly" => "每周".into(),
        "monthly" => format!(
            "每月 {} 号",
            v.get("day").and_then(Value::as_u64).unwrap_or(1)
        ),
        _ => "一次".into(),
    }
}

fn next_after(prev: i64, repeat: &Value, now_ts: i64) -> i64 {
    match repeat.get("type").and_then(Value::as_str).unwrap_or("once") {
        "every" => {
            let step = repeat
                .get("minutes")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .max(1) as i64
                * 60;
            let mut next = prev + step;
            while next <= now_ts {
                next += step;
            }
            next
        }
        "daily" => {
            let mut next = prev + 86400;
            while next <= now_ts {
                next += 86400;
            }
            next
        }
        "weekly" => {
            let mut next = prev + 7 * 86400;
            while next <= now_ts {
                next += 7 * 86400;
            }
            next
        }
        "monthly" => {
            let day = repeat.get("day").and_then(Value::as_u64).unwrap_or(1) as u32;
            let base = chrono::DateTime::from_timestamp(prev, 0)
                .unwrap()
                .with_timezone(&beijing());
            let time = base.time();
            let mut year = base.year();
            let mut month = base.month();
            loop {
                if month == 12 {
                    year += 1;
                    month = 1;
                } else {
                    month += 1;
                }
                let first_next = if month == 12 {
                    NaiveDate::from_ymd_opt(year + 1, 1, 1).unwrap()
                } else {
                    NaiveDate::from_ymd_opt(year, month + 1, 1).unwrap()
                };
                let last = first_next - ChronoDuration::days(1);
                let date =
                    NaiveDate::from_ymd_opt(year, month, day.min(last.day())).unwrap_or(last);
                let naive = NaiveDateTime::new(date, time);
                let ts = beijing()
                    .from_local_datetime(&naive)
                    .single()
                    .map(|d| d.timestamp())
                    .unwrap_or(prev);
                if ts > now_ts {
                    return ts;
                }
            }
        }
        _ => 0,
    }
}

fn resolve_target(rem: &Value) -> Option<Target> {
    let platform = rem.get("platform").and_then(Value::as_str).unwrap_or("");
    if platform.trim().is_empty() {
        return None;
    }
    let kind = rem
        .get("target_kind")
        .and_then(Value::as_str)
        .unwrap_or("group");
    let channel = rem
        .get("target_channel")
        .and_then(Value::as_str)
        .unwrap_or("");
    let login = rem.get("login_id").and_then(Value::as_str).unwrap_or("");
    let mut target = Target::new(platform, kind, channel).ok()?;
    if !login.is_empty() {
        target = target.with_login(login);
    }
    Some(target)
}

pub(crate) fn key_hash(text: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in text.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

async fn ensure_tick(ctx: &PluginContext, target: &Target, key: &str) -> Result<(), String> {
    let id = format!("{}:{}", TICK_ID, key_hash(key));
    ctx.schedule_set_target(
        &id,
        30,
        target,
        json!({"kind": "oai_reminder_tick", "target_key": key}),
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("{} {}", e.code, e.message))
}

pub async fn tool(
    ctx: &PluginContext,
    job: &JobEnvelope,
    args: &Value,
    owner: bool,
    room: &str,
) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    match action {
        "add" => {
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let task = args
                .get("task")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let (kind, body) = match (text.is_empty(), task.is_empty()) {
                (false, true) => ("text", text),
                (true, false) => ("task", task),
                (true, true) => return Err("参数错误：text（提醒）和 task（任务）要写一个".into()),
                (false, false) => return Err("参数错误：text 和 task 只能写一个".into()),
            };
            if kind == "task" && !owner {
                return Err("定时任务只替号主安排；可以帮你排一条提醒（text）".into());
            }
            if body.chars().count() > 1000 {
                return Err("内容太长了（上限 1000 字），精简后再排".into());
            }
            let now_ts = now();
            let at_raw = args
                .get("at")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let in_min = args.get("in_minutes").and_then(Value::as_i64);
            let first = match (at_raw, in_min) {
                (Some(at), None) => parse_when(at, now_ts)?,
                (None, Some(m)) if m >= 1 => now_ts + m * 60,
                (None, Some(_)) => return Err("in_minutes 至少 1".into()),
                (None, None) => return Err("at 和 in_minutes 要写一个".into()),
                (Some(_), Some(_)) => return Err("at 和 in_minutes 只能写一个".into()),
            };
            if first <= now_ts + 20 {
                return Err(format!(
                    "这个时刻已经过去了（现在是 {}），重新算一下",
                    clock_text(now_ts)
                ));
            }
            let repeat_type = args
                .get("repeat")
                .and_then(Value::as_str)
                .unwrap_or("once")
                .trim();
            let repeat = match repeat_type {
                "" | "once" => json!({"type": "once"}),
                "daily" => json!({"type": "daily"}),
                "weekly" => json!({"type": "weekly"}),
                "monthly" => {
                    let day = chrono::DateTime::from_timestamp(first, 0)
                        .unwrap()
                        .with_timezone(&beijing())
                        .day();
                    json!({"type": "monthly", "day": day})
                }
                "minutes" => {
                    let every = args
                        .get("every_minutes")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as i64;
                    if every < 10 {
                        return Err("每隔多少分钟要用 every_minutes 写明，且至少 10 分钟".into());
                    }
                    if kind == "task" && every < 60 {
                        return Err("任务每次都是一整轮模型调用，重复间隔至少 60 分钟".into());
                    }
                    json!({"type": "every", "minutes": every})
                }
                other => return Err(format!("未知的 repeat：{other}")),
            };
            let platform = job.platform.clone();
            let login_id = job.login_id.clone();
            let self_id = job.self_id.clone();
            let group = job.group_id.clone().filter(|g| !g.is_empty());
            let channel = job.channel_id.clone();
            let (target_kind, target_channel) = if let Some(g) = &group {
                ("group".to_string(), g.clone())
            } else {
                (
                    "private".to_string(),
                    crate::reminders::private_peer(&channel, &job.user_id),
                )
            };
            let user = args
                .get("_user_id")
                .and_then(Value::as_str)
                .unwrap_or(&job.user_id)
                .to_string();
            let name = args
                .get("_user_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut items = load(ctx);
            if items.len() >= MAX_JOBS {
                return Err(format!("待办已经有 {MAX_JOBS} 条，先取消几条再排"));
            }
            if !owner
                && items
                    .iter()
                    .filter(|r| r.get("user").and_then(Value::as_str) == Some(user.as_str()))
                    .count()
                    >= MAX_PER_GUEST
            {
                return Err(format!("每人最多同时排 {MAX_PER_GUEST} 条提醒"));
            }
            let id = items
                .iter()
                .filter_map(|r| r.get("id").and_then(Value::as_u64))
                .max()
                .unwrap_or(0) as u32
                + 1;
            let rem = json!({
                "id": id, "kind": kind, "body": body, "next": first, "repeat": repeat,
                "room": room, "private": job.group_id.is_none(), "platform": platform, "login_id": login_id,
                "self_id": self_id, "group": group, "channel_id": channel, "target_kind": target_kind,
                "target_channel": target_channel, "user": user, "name": name, "owner": owner,
                "created": now_ts, "fired": 0, "attempts": 0,
            });
            let target = resolve_target(&rem).ok_or("无法解析提醒目标")?;
            let tkey = target.key();
            let rem = {
                let mut r = rem;
                r["target_key"] = json!(tkey);
                r
            };
            ensure_tick(ctx, &target, &tkey).await?;
            items.push(rem);
            save(ctx, &items)?;
            Ok(format!(
                "已排好 [{}]：{}，{}{}，内容：{}",
                id,
                if kind == "text" { "提醒" } else { "任务" },
                clock_text(first),
                if repeat_type == "once" || repeat_type.is_empty() {
                    String::new()
                } else {
                    format!("，{}", repeat_describe(&repeat))
                },
                body
            ))
        }
        "list" => {
            let items = load(ctx);
            let group = job.group_id.clone().unwrap_or_default();
            let user = job.user_id.clone();
            let list: Vec<&Value> = items
                .iter()
                .filter(|r| {
                    if owner {
                        true
                    } else {
                        let same_user =
                            r.get("user").and_then(Value::as_str) == Some(user.as_str());
                        let same_group =
                            r.get("group").and_then(Value::as_str).unwrap_or("") == group;
                        same_user && same_group
                    }
                })
                .collect();
            if list.is_empty() {
                return Ok("现在没有排着的提醒或任务".into());
            }
            Ok(list
                .iter()
                .map(|r| {
                    let id = r.get("id").and_then(Value::as_u64).unwrap_or(0);
                    let kind = if r.get("kind").and_then(Value::as_str) == Some("task") {
                        "任务"
                    } else {
                        "提醒"
                    };
                    let next = r.get("next").and_then(Value::as_i64).unwrap_or(0);
                    let repeat = r.get("repeat").cloned().unwrap_or(json!({"type":"once"}));
                    let repeat_txt = if repeat.get("type").and_then(Value::as_str) == Some("once") {
                        String::new()
                    } else {
                        format!(" · {}", repeat_describe(&repeat))
                    };
                    format!(
                        "[{}] {} · {}{} · {}{}{}",
                        id,
                        kind,
                        clock_text(next),
                        repeat_txt,
                        r.get("body").and_then(Value::as_str).unwrap_or(""),
                        if owner {
                            format!(" · {}", r.get("name").and_then(Value::as_str).unwrap_or(""))
                        } else {
                            String::new()
                        },
                        if owner && !group.is_empty() {
                            format!(
                                " @群{}",
                                r.get("group").and_then(Value::as_str).unwrap_or("")
                            )
                        } else {
                            String::new()
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        "cancel" => {
            let id = args.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
            let mut items = load(ctx);
            let user = job.user_id.clone();
            let pos = items.iter().position(|r| {
                r.get("id").and_then(Value::as_u64) == Some(id as u64)
                    && (owner || r.get("user").and_then(Value::as_str) == Some(user.as_str()))
            });
            let Some(pos) = pos else {
                return Err(format!("没有找到编号 [{id}] 的待办"));
            };
            let removed = items.remove(pos);
            save(ctx, &items)?;
            Ok(format!(
                "已取消 [{}]：{}",
                id,
                removed.get("body").and_then(Value::as_str).unwrap_or("")
            ))
        }
        other => Err(format!("未知操作：{other}")),
    }
}

pub fn private_peer(channel: &str, user_id: &str) -> String {
    if !user_id.is_empty() {
        return user_id.to_string();
    }
    channel.trim_start_matches("private:").to_string()
}

pub async fn tick(
    ctx: &PluginContext,
    filter_key: Option<&str>,
) -> Result<Value, acumen_proto::ProtoError> {
    let now_ts = now();
    let mut items = load(ctx);
    let mut fired = 0usize;
    let mut i = 0usize;
    while i < items.len() {
        if let Some(want) = filter_key {
            if items[i].get("target_key").and_then(Value::as_str) != Some(want) {
                i += 1;
                continue;
            }
        }
        let due = items[i]
            .get("next")
            .and_then(Value::as_i64)
            .unwrap_or(i64::MAX)
            <= now_ts;
        if !due {
            i += 1;
            continue;
        }
        let is_once = items[i]
            .get("repeat")
            .and_then(|r| r.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("once")
            == "once";
        let next_prev = items[i]
            .get("next")
            .and_then(Value::as_i64)
            .unwrap_or(now_ts);
        if is_once && now_ts - next_prev > 48 * 3600 {
            ctx.log(
                "info",
                &format!(
                    "reminder {} expired beyond 48h, dropped",
                    items[i].get("id").and_then(Value::as_u64).unwrap_or(0)
                ),
            );
            items.remove(i);
            continue;
        }
        if !is_once && now_ts - next_prev > 30 * 60 {
            let repeat = items[i]
                .get("repeat")
                .cloned()
                .unwrap_or(json!({"type":"once"}));
            let next = next_after(next_prev, &repeat, now_ts);
            items[i]["next"] = json!(next);
            i += 1;
            continue;
        }
        let kind = items[i]
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("text")
            .to_string();
        let body = items[i]
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let id = items[i].get("id").and_then(Value::as_u64).unwrap_or(0);
        let user = items[i]
            .get("user")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let target = resolve_target(&items[i]);
        let mut sent = false;
        if kind == "task" {
            let payload = json!({
                "agent": items[i].get("room").and_then(Value::as_str).unwrap_or(""),
                "private": items[i].get("private").and_then(Value::as_bool).unwrap_or(false),
                "user_id": user, "prompt": body, "name": items[i].get("name").and_then(Value::as_str).unwrap_or(""),
                "owner": items[i].get("owner").and_then(Value::as_bool).unwrap_or(false),
                "room_target": items[i].get("target_kind").and_then(Value::as_str).unwrap_or("group"),
                "target_channel": items[i].get("target_channel").and_then(Value::as_str).unwrap_or(""),
                "platform": items[i].get("platform").and_then(Value::as_str).unwrap_or(""),
                "login_id": items[i].get("login_id").and_then(Value::as_str).unwrap_or(""),
            });
            let opts = json!({"max_attempts": 2, "deadline_ms": 600_000u64, "priority": 5,
                "op_key": format!("remind-task:{}:{}", id, next_prev)});
            match ctx.submit_job("reminder_task", payload, opts).await {
                Ok(_) => {
                    sent = true;
                }
                Err(error) => ctx.log(
                    "warn",
                    &format!("reminder task {id} submit failed: {error}"),
                ),
            }
        } else if let Some(target) = target {
            let group = target.kind == "group";
            let content = if group && !user.is_empty() {
                format!("<at id=\"{user}\"/>\n{body}")
            } else {
                body.clone()
            };
            let mut params = Value::Object(target.params());
            if let Some(obj) = params.as_object_mut() {
                obj.insert("text".into(), json!(""));
                obj.insert("content".into(), json!(content));
                obj.insert(
                    "op_id".into(),
                    json!(format!("remind:{}:{}", id, next_prev)),
                );
            }
            match ctx.call_timeout("send_message", params, 25_000).await {
                Ok(_) => {
                    sent = true;
                }
                Err(error) => ctx.log("warn", &format!("reminder {id} send failed: {error}")),
            }
        }
        if !sent && is_once {
            let attempts = items[i]
                .get("attempts")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                + 1;
            items[i]["attempts"] = json!(attempts);
            if attempts < 3 {
                items[i]["next"] = json!(now_ts + 60);
                i += 1;
            } else {
                items.remove(i);
            }
            continue;
        }
        fired += 1;
        if is_once {
            items.remove(i);
        } else {
            let repeat = items[i]
                .get("repeat")
                .cloned()
                .unwrap_or(json!({"type":"once"}));
            let next = next_after(next_prev, &repeat, now_ts);
            items[i]["next"] = json!(next);
            items[i]["attempts"] = json!(0);
            let fired_n = items[i].get("fired").and_then(Value::as_u64).unwrap_or(0) + 1;
            items[i]["fired"] = json!(fired_n);
            i += 1;
        }
    }
    save(ctx, &items).map_err(|e| acumen_proto::ProtoError::new("io", e))?;
    Ok(json!({"fired": fired, "remaining": items.len()}))
}
