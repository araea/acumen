//! 消息与禁言记录：事务写入、提及与日统计，以及消息特征分类。

use super::*;

impl App {
    pub(super) fn record_message(&self, event: &InboundEvent) -> Result<bool, String> {
        if event.event_id.is_empty() || event.event_id.starts_with("proxy:") {
            return Ok(true);
        }
        let payload: String = event.raw.to_string().chars().take(16000).collect();
        let feat = classify_message(event);
        let reply_user = if let Some(reply_id) = feat.reply_id.as_deref() {
            let rows = if let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) {
                self.db.query(
                    "SELECT user_id FROM messages WHERE message_id = ? AND group_id = ? ORDER BY timestamp DESC, id DESC LIMIT 1",
                    &[SqlVal::Text(reply_id.to_string()), SqlVal::Text(group.to_string())],
                )
            } else {
                self.db.query(
                    "SELECT user_id FROM messages WHERE message_id = ? AND channel_id = ? ORDER BY timestamp DESC, id DESC LIMIT 1",
                    &[SqlVal::Text(reply_id.to_string()), SqlVal::Text(event.channel_id.clone())],
                )
            };
            rows.ok()
                .and_then(|r| {
                    r.first()
                        .and_then(|row| row.first())
                        .map(|v| v.as_str().to_string())
                })
                .filter(|u| !u.is_empty())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let day = chrono::DateTime::from_timestamp(event.timestamp.saturating_add(8 * 3600), 0)
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "1970-01-01".to_string());
        let inserted = self.db.transaction(|tx| {
            let changes = tx.execute(
                "INSERT OR IGNORE INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at, msg_chars, image_count, is_anim, is_voice, is_video, face_count, mention_count, reply_user, session_id, session_epoch, sequence, echo_of) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    SqlVal::Text(event.event_id.clone()), SqlVal::Text(event.platform.clone()),
                    SqlVal::Text(event.adapter.clone()), SqlVal::Text(event.login_id.clone()),
                    SqlVal::Text(event.self_id.clone()), SqlVal::Text(event.channel_id.clone()),
                    SqlVal::Text(event.group_id.clone().unwrap_or_default()), SqlVal::Text(event.user_id.clone()),
                    SqlVal::Text(event.message_id.clone()), SqlVal::Text(event.text.clone()),
                    SqlVal::Text(payload), SqlVal::Int(event.timestamp), SqlVal::Int(event.received_at as i64),
                    SqlVal::Int(feat.chars), SqlVal::Int(feat.images), SqlVal::Int(feat.anim),
                    SqlVal::Int(feat.voice), SqlVal::Int(feat.video), SqlVal::Int(feat.face),
                    SqlVal::Int(feat.mentions.len() as i64), SqlVal::Text(reply_user.clone()),
                    SqlVal::Text(event.session_id.clone()), SqlVal::Int(event.session_epoch as i64),
                    SqlVal::Int(event.sequence as i64), SqlVal::Text(event.echo_of.clone().unwrap_or_default()),
                ],
            )?;
            if changes > 0 && !event.is_self {
                for (to_user, to_name) in &feat.mentions {
                    tx.execute(
                        "INSERT INTO message_mentions(ts, platform, login_id, group_id, channel_id, message_id, from_user, to_user, to_name) VALUES(?,?,?,?,?,?,?,?,?)",
                        &[SqlVal::Int(event.timestamp), SqlVal::Text(event.platform.clone()), SqlVal::Text(event.login_id.clone()),
                          SqlVal::Text(event.group_id.clone().unwrap_or_default()), SqlVal::Text(event.channel_id.clone()),
                          SqlVal::Text(event.message_id.clone()), SqlVal::Text(event.user_id.clone()),
                          SqlVal::Text(to_user.clone()), SqlVal::Text(to_name.clone())],
                    )?;
                }
                tx.execute(
                    "INSERT INTO daily_stats(day, platform, channel_id, group_id, user_id, count) VALUES(?,?,?,?,?,1) ON CONFLICT(day, platform, channel_id, user_id) DO UPDATE SET count = count + 1",
                    &[
                        SqlVal::Text(day), SqlVal::Text(event.platform.clone()), SqlVal::Text(event.channel_id.clone()),
                        SqlVal::Text(event.group_id.clone().unwrap_or_default()), SqlVal::Text(event.user_id.clone()),
                    ],
                )?;
            }
            Ok(changes > 0)
        })?;
        if inserted {
            self.search.notify();
        }
        Ok(inserted)
    }

    pub(super) fn record_ban_notice(&self, event: &InboundEvent) {
        if event.topic != "notice.group_ban" {
            return;
        }
        let raw = &event.raw;
        let guild = event
            .group_id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| raw.pointer("/guild/id").map(scalar_id).unwrap_or_default());
        let user = if event.user_id.is_empty() {
            raw.pointer("/user/id").map(scalar_id).unwrap_or_default()
        } else {
            event.user_id.clone()
        };
        if guild.is_empty() || user.is_empty() || user == "0" {
            return;
        }
        let lift = raw.get("sub_type").and_then(Value::as_str) == Some("lift_ban")
            || raw.pointer("/_data/duration").and_then(Value::as_i64) == Some(0);
        let unknown = raw
            .pointer("/_data/duration_unknown")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dur_ms = raw
            .pointer("/_data/duration")
            .and_then(Value::as_i64)
            .or_else(|| raw.get("duration").and_then(Value::as_i64));
        let duration = if lift {
            0
        } else if unknown || dur_ms.is_none() {
            -1
        } else {
            let secs = dur_ms.unwrap_or(0) / 1000;
            if secs <= 1 { -1 } else { secs }
        };
        let operator = raw
            .pointer("/operator/id")
            .map(scalar_id)
            .or_else(|| raw.get("operator_id").map(scalar_id))
            .unwrap_or_default();
        let time = if event.timestamp > 0 {
            event.timestamp
        } else {
            crate::util::now_secs()
        };
        let _ = self.db.transaction(|tx| {
            let rows = tx.query(
                "SELECT 1 FROM member_bans WHERE guild_id = ? AND user_id = ? AND duration = ? AND time BETWEEN ? AND ? LIMIT 1",
                &[SqlVal::Text(guild.clone()), SqlVal::Text(user.clone()), SqlVal::Int(duration), SqlVal::Int(time - 3), SqlVal::Int(time + 3)],
            )?;
            if rows.is_empty() {
                tx.execute(
                    "INSERT INTO member_bans(guild_id, user_id, operator_id, duration, time) VALUES(?,?,?,?,?)",
                    &[SqlVal::Text(guild), SqlVal::Text(user), SqlVal::Text(operator), SqlVal::Int(duration), SqlVal::Int(time)],
                )?;
            }
            Ok(())
        });
    }
}

fn scalar_id(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

struct MsgFeatures {
    chars: i64,
    images: i64,
    anim: i64,
    voice: i64,
    video: i64,
    face: i64,
    mentions: Vec<(String, String)>,
    reply_id: Option<String>,
}

fn classify_message(event: &InboundEvent) -> MsgFeatures {
    let mut out = MsgFeatures {
        chars: 0,
        images: 0,
        anim: 0,
        voice: 0,
        video: 0,
        face: 0,
        mentions: Vec::new(),
        reply_id: event.reply_to.clone(),
    };
    let mut saw_text = false;
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data").cloned().unwrap_or(Value::Null);
            match kind {
                "text" => {
                    if let Some(t) = data.get("text").and_then(Value::as_str) {
                        saw_text = true;
                        out.chars += t.chars().count() as i64;
                    }
                }
                "at" => {
                    let id = data.get("id").map(scalar_id).unwrap_or_default();
                    let name = data
                        .get("name")
                        .or_else(|| data.get("nick"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !id.is_empty()
                        && !id.eq_ignore_ascii_case("all")
                        && !out.mentions.iter().any(|(seen, _)| *seen == id)
                    {
                        out.mentions.push((id, name));
                    }
                }
                "face" | "emoji" => {
                    out.face += 1;
                }
                "mface" => {
                    out.images += 1;
                    out.anim = 1;
                }
                "image" | "img" => {
                    out.images += 1;
                    let summary = data.get("summary").and_then(Value::as_str).unwrap_or("");
                    let sub_type = data
                        .get("sub_type")
                        .and_then(|v| {
                            v.as_i64()
                                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                        })
                        .unwrap_or(0);
                    if summary == "[动画表情]" || sub_type == 1 {
                        out.anim = 1;
                    }
                }
                "record" | "audio" => {
                    out.voice = 1;
                }
                "video" => {
                    out.video = 1;
                }
                "quote" | "reply" => {
                    let id = data.get("id").map(scalar_id).unwrap_or_default();
                    if !id.is_empty() && out.reply_id.is_none() {
                        out.reply_id = Some(id);
                    }
                }
                _ => {}
            }
        }
    }
    if !saw_text && out.chars == 0 {
        out.chars = event.text.chars().count() as i64;
    }
    out
}
