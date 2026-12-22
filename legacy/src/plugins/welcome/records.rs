//! 未通过验证的限期留档。发言复核与潜水判定分别展示，查询不会覆盖潜水名单。

use super::{Config, LOG_TARGET, Pending, VerifyConfig, moderation};
use crate::adapters::satori::{LockedWriter, send_msg};
use crate::event::Context;
use crate::message::Message;
use crate::db::activity;
use crate::plugins::lurker::{self, ReviewAccess};
use crate::plugins::{PluginError, get_config_or_default};
use crate::render::web::esc;
use crate::storage::JsonState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;

const DAY: i64 = 86_400;
const WIDTH: u32 = 704;
/// 除了每群的可配上限，再给整份文件一个硬上限，避免群很多时总量失控。
const MAX_TOTAL: usize = 5_000;
const CSS: &str = include_str!("../../../res/cards/lurker.css");
const RECORD_CSS: &str = include_str!("../../../res/cards/welcome-records.css");

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Record {
    pub(super) self_id: String,
    pub(super) group: String,
    #[serde(default)]
    pub(super) revision: String,
    pub(super) user_id: String,
    pub(super) name: String,
    /// 进群时刻；旧数据或实现端没给时为 0。
    pub(super) joined_at: i64,
    pub(super) failed_at: i64,
    pub(super) mode: String,
    /// timeout / attempts。
    pub(super) reason: String,
    pub(super) attempts: u32,
}

impl Record {
    pub(super) fn matches_pick(&self, pick: &moderation::Pick) -> bool {
        self.user_id == pick.id && self.revision() == pick.revision
    }

    pub(super) fn revision(&self) -> String {
        if self.revision.is_empty() {
            format!("{}:{}", self.failed_at, self.joined_at)
        } else {
            self.revision.clone()
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Archive {
    entries: Vec<Record>,
}

static ARCHIVE: JsonState<Archive> = JsonState::new(
    LOG_TARGET,
    "welcome",
    "verification-records.json",
    "入群验证留档",
);

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 时间、每群人数与总量三重收口。全局按新到旧排，超过任何一条线都先丢最旧的。
fn prune(archive: &mut Archive, verify: &VerifyConfig, at: i64) -> bool {
    let before = archive.entries.len();
    let oldest = at - i64::from(verify.record_days) * DAY;
    archive.entries.retain(|record| record.failed_at >= oldest);
    archive.entries.sort_by(|a, b| {
        (b.failed_at, &a.group, &a.self_id, &a.user_id).cmp(&(
            a.failed_at,
            &b.group,
            &b.self_id,
            &b.user_id,
        ))
    });
    let limit = verify.record_limit as usize;
    let mut counts: HashMap<(String, String), usize> = HashMap::new();
    archive.entries.retain(|record| {
        let count = counts
            .entry((record.self_id.clone(), record.group.clone()))
            .or_default();
        *count += 1;
        *count <= limit
    });
    archive.entries.truncate(MAX_TOTAL);
    archive.entries.len() != before
}

/// 一次未通过：同一个人只留最新一笔，重复入群不会把目录越攒越长。
pub(super) async fn remember(p: &Pending, reason: &str, verify: &VerifyConfig) {
    let record = Record {
        self_id: p.self_id.clone(),
        group: p.group.clone(),
        user_id: p.user_id.clone(),
        revision: format!("{:032x}", rand::random::<u128>()),
        name: p.name.clone(),
        joined_at: p.joined_at,
        failed_at: now(),
        mode: p.mode.clone(),
        reason: reason.to_string(),
        attempts: p.wrong,
    };
    ARCHIVE
        .with(|archive| {
            archive.entries.retain(|old| {
                !(old.self_id == record.self_id
                    && old.group == record.group
                    && old.user_id == record.user_id)
            });
            archive.entries.push(record);
            prune(archive, verify, now());
        })
        .await;
}

/// 通过、退群或被移出后，留档不再代表一个待复核的在群成员。
pub(crate) async fn forget(self_id: &str, group: &str, user_id: &str) {
    ARCHIVE
        .update(|archive| {
            let before = archive.entries.len();
            archive.entries.retain(|old| {
                !(old.self_id == self_id && old.group == group && old.user_id == user_id)
            });
            ((), before != archive.entries.len())
        })
        .await;
}

/// 确认之后按人一次性移除；返回真正删掉的记录（可能有人在这期间已经通过、退群或过期）。
pub(super) async fn clear(self_id: &str, group: &str, user_ids: &[String]) -> Vec<Record> {
    let wanted: std::collections::HashSet<&str> = user_ids.iter().map(String::as_str).collect();
    ARCHIVE
        .update(|archive| {
            let mut removed = Vec::new();
            archive.entries.retain(|record| {
                let hit = record.self_id == self_id
                    && record.group == group
                    && wanted.contains(record.user_id.as_str());
                if hit {
                    removed.push(record.clone());
                }
                !hit
            });
            let changed = !removed.is_empty();
            (removed, changed)
        })
        .await
}

pub(super) async fn list(config: &Config, self_id: &str, group: &str) -> Vec<Record> {
    ARCHIVE
        .update(|archive| {
            let changed = prune(archive, &config.verify, now());
            let records = archive
                .entries
                .iter()
                .filter(|record| record.self_id == self_id && record.group == group)
                .cloned()
                .collect();
            (records, changed)
        })
        .await
}

pub(super) async fn all(config: &Config) -> Vec<Record> {
    ARCHIVE.update(|archive| {
        let changed = prune(archive, &config.verify, now());
        (archive.entries.clone(), changed)
    }).await
}

pub(super) async fn forget_matching(account: &str, group: &str, picks: &[&moderation::Pick]) {
    ARCHIVE.update(|archive| {
        let before = archive.entries.len();
        archive.entries.retain(|record| !(record.self_id == account && record.group == group
            && picks.iter().any(|pick| record.matches_pick(pick))));
        ((), archive.entries.len() != before)
    }).await;
}

/// 给潜水判定贴标签用的只读视图。即使欢迎插件后来关了，仍在保留期内的留档也不会突然消失。
pub(crate) async fn verification_marks(ctx: &Context, group: &str) -> HashMap<String, i64> {
    let config = get_config_or_default::<Config>(ctx);
    list(&config, &ctx.bot.self_id(), group)
        .await
        .into_iter()
        .map(|record| (record.user_id, record.failed_at))
        .collect()
}

pub(super) async fn preload(ctx: &Context) {
    ARCHIVE.preload().await;
    let config = get_config_or_default::<Config>(ctx);
    ARCHIVE
        .update(|archive| ((), prune(archive, &config.verify, now())))
        .await;
}

#[derive(Clone, Copy, Debug)]
enum Mark {
    Lurking,
    Unsure,
    NotListed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Speech {
    Spoke(i64),
    SpokeOn(i64),
    Silent,
    Unknown,
}

pub(super) fn speech_after(failed: i64, local: Option<i64>, platform: Option<i64>, local_day: Option<i64>) -> Speech {
    let exact = local.into_iter().chain(platform).max().unwrap_or(0);
    if let Some(day) = local_day.and_then(activity::day_first)
        && day > failed.max(exact)
    {
        // 原始消息可能已过保留期，统计只剩日期，不能把日末当成发言时间。
        return Speech::SpokeOn(day);
    }
    if exact > failed {
        Speech::Spoke(exact)
    } else if exact == failed || local_day.is_some_and(|end| end >= failed) {
        // 同秒或同日统计无法区分留档前后的发言。
        Speech::Unknown
    } else if platform.is_some() {
        Speech::Silent
    } else {
        Speech::Unknown
    }
}

pub(super) fn speech_label(speech: Speech) -> (&'static str, String) {
    match speech {
        Speech::Spoke(at) => ("spoken", format!("留档后已发言 · 最近 {}", stamp(at))),
        Speech::SpokeOn(day) => {
            use chrono::TimeZone;
            let date = chrono::Local.timestamp_opt(day, 0).single()
                .map(|time| time.format("%Y-%m-%d").to_string()).unwrap_or_default();
            ("spoken", format!("留档后已发言 · 最近 {date}（仅日期）"))
        }
        Speech::Silent => ("not-listed", "留档后未发言".into()),
        Speech::Unknown => ("not-listed", "留档后发言情况不明".into()),
    }
}

pub(super) struct Review {
    pub(super) group_name: String,
    marks: HashMap<String, Mark>,
    pub(super) speech: HashMap<String, Speech>,
    pub(super) checks: HashMap<String, moderation::Check>,
    pub(super) note: Option<String>,
    pub(super) blocked: Option<String>,
}

impl Review {
    pub(super) fn lurker_label(&self, id: &str) -> Option<&'static str> {
        self.marks.get(id).map(|mark| mark_label(mark).1)
    }
}

pub(super) async fn review(ctx: &Context, writer: &LockedWriter, group: &str, records: &[Record], page: &[Record]) -> Review {
    let access = lurker::review_access(ctx, group);
    let users = page.iter().map(|r| (r.user_id.as_str(), r.failed_at)).collect::<Vec<_>>();
    let (local, group_review) = tokio::join!(
        activity::last_messages(&ctx.db, group, &users, now()),
        async {
            if access == ReviewAccess::Ready || !users.is_empty() {
                lurker::review_group(ctx, writer, group, access).await.map(Some)
            } else {
                Ok(None)
            }
        },
    );
    let has_local = local.is_ok();
    let local = local.unwrap_or_else(|error| {
        warn!(target: LOG_TARGET, "群 {group} 的留档不能读取原始发言：{error}");
        HashMap::new()
    });
    let mut note = match access {
        ReviewAccess::Off => Some("潜水清理开关已关闭；不核对潜水名单。"),
        ReviewAccess::OutsideScope => Some("潜水清理已开启，但当前会话不在它的群聊范围内。"),
        ReviewAccess::Starting => Some("潜水清理已开启，尚未完成初始化；暂不核对潜水名单。"),
        ReviewAccess::Ready => None,
    }.map(str::to_owned);
    let (activity, scan) = match group_review {
        Ok(Some((activity, scan))) => (Some(activity), scan),
        Ok(None) => (None, None),
        Err(error) => {
            if access == ReviewAccess::Ready {
                note = Some("暂未取得潜水名单，发言状态仅依据现有消息记录。稍后可再查。".into());
            }
            warn!(target: LOG_TARGET, "群 {group} 的验证留档没能核对成员快照：{error}");
            (None, None)
        }
    };
    let speech: HashMap<_, _> = users.into_iter().map(|(id, failed)| {
        let local = local.get(id).copied();
        let status = match activity.as_ref().map(|a| a.member_times(id, failed)) {
            Some(None) => Speech::Unknown, // 不在当前成员名单，或已经是另一次入群。
            Some(Some((platform, day))) => speech_after(failed, local, platform, day),
            None => speech_after(failed, local, None, None),
        };
        (id.to_owned(), status)
    }).collect();
    let policy = moderation::Policy::new(ctx, group);
    let blocked = policy.available(ctx, group, moderation::channel(ctx, group)).err().or_else(|| {
        if !has_local || activity.is_none() {
            Some("暂未核实成员与发言记录，刷新后再试。".into())
        } else if !activity.as_ref().is_some_and(|members| policy.can_kick(members)) {
            Some("登录账号不是本群群主或管理员，暂不可移出。".into())
        } else {
            None
        }
    });
    let checks = page.iter().map(|record| {
        let check = policy.check(record, activity.as_ref(), speech[&record.user_id]);
        (record.user_id.clone(), check)
    }).collect();
    let mut marks = HashMap::new();
    let group_name = if let Some(scan) = scan {
        let lurking: std::collections::HashSet<_> = scan.entries.iter().map(|e| e.id.as_str()).collect();
        let unsure: std::collections::HashSet<_> = scan.unsure.iter().map(|e| e.id.as_str()).collect();
        for record in records {
            let mark = if lurking.contains(record.user_id.as_str()) {
                Mark::Lurking
            } else if unsure.contains(record.user_id.as_str()) {
                Mark::Unsure
            } else {
                Mark::NotListed
            };
            marks.insert(record.user_id.clone(), mark);
        }
        scan.group_name
    } else {
        super::group_info(ctx, writer, group).await.name
    };
    Review { group_name, marks, speech, checks, note, blocked }
}

fn mark_label(mark: &Mark) -> (&'static str, &'static str) {
    match mark {
        Mark::Lurking => ("needs-review", "符合潜水口径"),
        Mark::Unsure => ("watch", "潜水待观察"),
        Mark::NotListed => ("not-listed", "未列入潜水名单"),
    }
}

pub(super) fn mode_label(mode: &str) -> &str {
    match mode {
        "code" => "验证码",
        "math" => "加法题",
        "answer" => "口令",
        _ => "任意消息",
    }
}

pub(super) fn reason_label(record: &Record) -> String {
    if record.reason == "attempts" {
        format!("答错 {} 次", record.attempts)
    } else {
        "超时未完成".into()
    }
}

fn date(at: i64) -> String {
    use chrono::{Datelike, TimeZone};
    crate::clock::beijing()
        .timestamp_opt(at, 0)
        .single()
        .map_or_else(String::new, |time| {
            if time.year() == crate::clock::beijing_now().year() {
                time.format("%m 月 %d 日").to_string()
            } else {
                time.format("%Y 年 %m 月 %d 日").to_string()
            }
        })
}

fn stamp(at: i64) -> String {
    use chrono::TimeZone;
    crate::clock::beijing()
        .timestamp_opt(at, 0)
        .single()
        .map_or_else(String::new, |time| time.format("%m-%d %H:%M").to_string())
}

fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".into(), |c| c.to_uppercase().collect())
}

fn row(record: &Record, review: &Review, no: usize) -> String {
    let mut meta = vec![esc(&record.user_id), mode_label(&record.mode).to_string()];
    if record.joined_at > 0 {
        meta.push(format!("{}进群", date(record.joined_at)));
    }
    let mut tags = String::new();
    if let Some(&speech) = review.speech.get(&record.user_id) {
        let (class, label) = speech_label(speech);
        let _ = write!(tags, r#"<span class="tag review {class}">{}</span>"#, esc(&label));
    }
    if review.blocked.is_none() && review.checks.get(&record.user_id).is_some_and(moderation::Check::selectable) {
        tags.push_str(r#"<span class="tag review needs-review">可复核移出</span>"#);
    }
    if let Some(mark) = review.marks.get(&record.user_id) {
        let (class, label) = mark_label(mark);
        let _ = write!(tags, r#"<span class="tag review {class}">{label}</span>"#);
    }
    format!(
        r#"<div class="row record-row"><span class="no">#{no}</span><span class="av">{}</span><div class="who"><div class="name">{}</div><div class="meta">{}</div><div class="record-tags">{tags}</div></div><div class="when"><div class="gone">{}</div><div class="meta">{}</div></div></div>"#,
        esc(&initial(&record.name)),
        esc(&record.name),
        meta.join(" · "),
        stamp(record.failed_at),
        esc(&reason_label(record)),
    )
}

#[allow(clippy::too_many_arguments)]
fn page_html(
    group_name: &str,
    records: &[Record],
    start: usize,
    page: usize,
    pages: usize,
    total: usize,
    review: &Review,
    verify: &VerifyConfig,
    prefix: &str,
) -> String {
    let lurking = review
        .marks
        .values()
        .filter(|mark| matches!(mark, Mark::Lurking))
        .count();
    let unsure = review
        .marks
        .values()
        .filter(|mark| matches!(mark, Mark::Unsure))
        .count();
    let reviewed = !review.marks.is_empty();
    let rows = records
        .iter()
        .enumerate()
        .map(|(index, record)| row(record, review, start + index + 1))
        .collect::<String>();
    let mut tally = format!("<span>当前留档<b>{total}</b></span>");
    if reviewed {
        let _ = write!(
            tally,
            "<span>符合潜水口径<b>{lurking}</b></span><span>待观察<b>{unsure}</b></span>"
        );
    }
    let note = review
        .note
        .as_ref()
        .map(|note| {
            format!(
                r#"<div class="record-note">{}</div>"#,
                esc(note)
            )
        })
        .unwrap_or_default();
    let mut footer = format!(
        "<p><b>留存边界：</b>未通过后保留 {} 天，每群最多 {} 人；超期、超额都自动移除最旧记录。</p>\
         <p><b>批量清除：</b>按上面的编号发「<span class=\"cmd\">{}欢迎 记录 清除 1-20 25</span>」，也可以「<span class=\"cmd\">清除 全部</span>」「<span class=\"cmd\">清除 全部 除 3 7</span>」；回「确认清除」才删，留档只用于复核，不会移出群，也不改动潜水名单。</p>",
        verify.record_days,
        verify.record_limit,
        esc(prefix),
    );
    let _ = write!(footer, "<p><b>复核移出：</b>观察满 {} 小时、且有可靠证据表明留档后未发言的在群普通成员才可选。已发言不等于补通过验证。</p>", verify.record_review_hours);
    let _ = write!(footer, "<p>{}</p>", esc(&removal_hint(review, prefix)));
    if pages > 1 {
        let _ = write!(
            footer,
            "<p><b>第 {page} / {pages} 页：</b>显示第 {}–{} 人。翻页发「<span class=\"cmd\">{}欢迎 记录 {}</span>」。</p>",
            start + 1,
            start + records.len(),
            esc(prefix),
            if page < pages { page + 1 } else { 1 },
        );
    }
    let body = format!(
        r#"<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>入群验证留档<span class="md-kicker-en">VERIFICATION</span></div><span class="md-stamp">{}</span></div>
<h1 class="sheet-title md-type-headline-small md-balance">{}</h1>
<div class="sheet-sub">「不处理，仅记录在案」的待复核成员；按最近留档排序。</div>
<div class="tally">{tally}</div>
<div class="caveat record-distinction"><b>验证 ≠ 潜水</b><span>验证结果和后续发言是两件事。是否潜水仍按发言记录、进群时间与保护规则独立判定。</span></div>{note}
<hr class="rule md-rule"><div class="part"><h2>复核目录</h2><span class="n">第 {page} / {pages} 页</span><span class="hint">最近未通过在前</span></div><div class="rows">{rows}</div>
<div class="foot">{footer}</div>"#,
        stamp(now()),
        esc(group_name),
    );
    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:"><style>{}{CSS}{RECORD_CSS}</style></head><body class="md-text"><div class="shot"><div class="card md-card sheet records">{body}</div></div></body></html>"#,
        crate::render::web::DESIGN_SYSTEM,
    )
}

#[allow(clippy::too_many_arguments)]
fn text_page(
    group_name: &str,
    records: &[Record],
    start: usize,
    page: usize,
    pages: usize,
    total: usize,
    review: &Review,
    prefix: &str,
) -> String {
    let mut lines = vec![
        format!("入群验证留档｜{group_name}（共 {total} 人，第 {page}/{pages} 页）"),
        "未通过验证不等于潜水。清除只删留档，不移出成员。".into(),
        removal_hint(review, prefix),
    ];
    if let Some(note) = &review.note {
        lines.push(note.clone());
    }
    for (index, record) in records.iter().enumerate() {
        let mut line = format!(
            "#{}. {}（{}）｜{}｜{}｜{}",
            start + index + 1,
            record.name,
            record.user_id,
            mode_label(&record.mode),
            reason_label(record),
            stamp(record.failed_at),
        );
        if let Some(&speech) = review.speech.get(&record.user_id) {
            let _ = write!(line, "｜{}", speech_label(speech).1);
        }
        if review.blocked.is_none() && review.checks.get(&record.user_id).is_some_and(moderation::Check::selectable) {
            line.push_str("｜可复核移出");
        }
        if let Some(mark) = review.marks.get(&record.user_id) {
            let _ = write!(line, "｜{}", mark_label(mark).1);
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn removal_hint(review: &Review, prefix: &str) -> String {
    review.blocked.clone().unwrap_or_else(|| format!(
        "管理员可用「{prefix}欢迎 记录 踢 序号」选择本人刚查看页面中标有「可复核移出」的人；再发「{prefix}欢迎 记录 确认移出」才执行。"
    ))
}

/// 发一页留档。出图失败时退回内容完全等价的文字，不多发一张摘要造成刷屏。
pub(super) async fn show(
    ctx: &Context,
    writer: &LockedWriter,
    config: &Config,
    group: &str,
    page: usize,
    reply_to: &str,
    staff: bool,
) -> Result<(), PluginError> {
    if staff {
        moderation::page_begin(ctx, group, reply_to);
    }
    let me = ctx.bot.self_id();
    let all = list(config, &me, group).await;
    if all.is_empty() {
        send_msg(
            ctx,
            writer.clone(),
            Some(group),
            None,
            Message::new()
                .reply(reply_to)
                .text("本群没有仍在保留期内的入群验证留档。"),
        )
        .await?;
        return Ok(());
    }
    let per_page = config.verify.record_page_size as usize;
    let pages = all.len().div_ceil(per_page);
    if page == 0 || page > pages {
        send_msg(
            ctx,
            writer.clone(),
            Some(group),
            None,
            Message::new().reply(reply_to).text(format!(
                "页码写 1 到 {pages}；本群共 {} 条留档，每页 {per_page} 人。",
                all.len()
            )),
        )
        .await?;
        return Ok(());
    }
    let start = (page - 1) * per_page;
    let records = &all[start..(start + per_page).min(all.len())];
    let review = review(ctx, writer, group, &all, records).await;
    let prefix = crate::command::get_prefixes(ctx)
        .into_iter()
        .next()
        .unwrap_or_default();
    let html = page_html(
        &review.group_name,
        records,
        start,
        page,
        pages,
        all.len(),
        &review,
        &config.verify,
        &prefix,
    );
    let description = format!(
        "入群验证留档：共 {} 人，第 {page}/{pages} 页；未通过验证不等于潜水",
        all.len()
    );
    let shot = crate::render::web::shoot(
        crate::render::web::Shot::new(&html, WIDTH + 24)
            .scale(2.5)
            .jpeg(91)
            .max_height(15_000.0)
            .browser(ctx.browser_path().as_deref()),
    )
    .await;
    match shot {
        Ok(image) => {
            send_msg(
                ctx,
                writer.clone(),
                Some(group),
                None,
                Message::new()
                    .reply(reply_to)
                    .image_described(format!("base64://{image}"), description),
            )
            .await?;
        }
        Err(error) => {
            warn!(target: LOG_TARGET, "群 {group} 的验证留档没出成图，改发文字：{error}");
            let text = text_page(&review.group_name, records, start, page, pages, all.len(), &review, &prefix);
            send_msg(
                ctx,
                writer.clone(),
                Some(group),
                None,
                Message::new().reply(reply_to).text(text),
            )
            .await?;
        }
    }
    if staff {
        moderation::page_ready(ctx, group, reply_to, start, all.len(), records, &review);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(group: &str, user: &str, failed_at: i64) -> Record {
        Record {
            self_id: "bot".into(),
            revision: String::new(),
            group: group.into(),
            user_id: user.into(),
            name: user.into(),
            joined_at: 0,
            failed_at,
            mode: "code".into(),
            reason: "timeout".into(),
            attempts: 0,
        }
    }

    #[test]
    fn speech_does_not_turn_missing_or_same_second_evidence_into_silence() {
        let failed = 1_800_000_000;
        assert_eq!(speech_after(failed, Some(failed + 10), Some(0), None), Speech::Spoke(failed + 10));
        assert_eq!(speech_after(failed, Some(failed + 10), Some(failed + 20), None), Speech::Spoke(failed + 20));
        assert_eq!(speech_after(failed, Some(failed), Some(0), None), Speech::Unknown);
        assert_eq!(speech_after(failed, None, None, None), Speech::Unknown);
        assert_eq!(speech_after(failed, None, Some(0), None), Speech::Silent);
        assert_eq!(speech_after(failed, None, Some(0), Some(failed + 1)), Speech::Unknown);
        let day = activity::day_first(failed + DAY * 2).unwrap();
        assert_eq!(speech_after(failed, None, Some(failed - 1), Some(day)), Speech::SpokeOn(day));
    }

    #[test]
    fn archive_is_bounded_by_age_group_and_total() {
        let verify = VerifyConfig {
            record_days: 30,
            record_limit: 10,
            ..Default::default()
        };
        let at = 1_800_000_000;
        let mut archive = Archive {
            entries: (0..30)
                .map(|n| record("a", &n.to_string(), at - n))
                .chain([
                    record("a", "expired", at - 31 * DAY),
                    record("b", "other-group", at),
                ])
                .collect(),
        };
        assert!(prune(&mut archive, &verify, at));
        assert_eq!(
            archive
                .entries
                .iter()
                .filter(|record| record.group == "a")
                .count(),
            10
        );
        assert_eq!(archive.entries.len(), 11);
        assert!(
            archive
                .entries
                .iter()
                .all(|record| record.failed_at >= at - 30 * DAY)
        );

        let mut archive = Archive {
            entries: (0..MAX_TOTAL + 7)
                .map(|n| record(&format!("group-{n}"), "member", at - n as i64))
                .collect(),
        };
        assert!(prune(&mut archive, &verify, at));
        assert_eq!(archive.entries.len(), MAX_TOTAL);
        assert_eq!(archive.entries.first().map(|record| record.failed_at), Some(at));
        assert!(archive.entries.iter().all(|record| record.failed_at >= at - (MAX_TOTAL - 1) as i64));
    }
}
