//! Shanghai handoff: a completed window, a local snapshot, and at most one attempted send.
use super::{
    CANCELLED, Config, Failure, Profile, Result, UNCONFIRMED, card, data, digest,
    ledger_view::{CATEGORIES, READ, ViewError, decimal, local, quantity, stmt, text, val},
    private_toml, profile,
    register::{Register, utc},
    sequence::{self, SCOPE},
    wechat,
};
use crate::{event::Context, plugins::get_config_or_default};
use chrono::{DateTime, Duration, Timelike, Utc};
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const GRACE: Duration = Duration::minutes(5);
const PERIOD: Duration = Duration::hours(12);
const AUTH_FILE: &str = "shift-authority.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Window {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

impl Window {
    fn closed(now: DateTime<Utc>) -> Self {
        let today = now.with_timezone(&local());
        let hour = match today.hour() {
            0..=6 => 19,
            7..=18 => 7,
            _ => 19,
        };
        let date = if today.hour() < 7 {
            today.date_naive().pred_opt().unwrap()
        } else {
            today.date_naive()
        };
        let end = date
            .and_hms_opt(hour, 0, 0)
            .unwrap()
            .and_local_timezone(local())
            .unwrap()
            .to_utc();
        Self {
            start: end - PERIOD,
            end,
        }
    }

    fn timely(self, now: DateTime<Utc>) -> bool {
        self.end <= now && now < self.end + GRACE
    }
}

#[derive(Default)]
pub(super) struct Schedule(Option<DateTime<Utc>>);

impl Schedule {
    pub const fn new() -> Self {
        Self(None)
    }

    // Arm only future boundaries. A restart or a newly enabled switch never picks up
    // the already ended shift, even if still inside the grace period.
    pub fn tick(&mut self, enabled: bool, now: DateTime<Utc>) -> Option<Window> {
        if !enabled {
            self.0 = None;
            return None;
        }
        let closed = Window::closed(now);
        match self.0 {
            Some(next) if now < next => None,
            Some(next) => {
                self.0 = Some(closed.end + PERIOD);
                (next == closed.end && closed.timely(now)).then_some(closed)
            }
            None => {
                self.0 = Some(closed.end + PERIOD);
                None
            }
        }
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Authority {
    target: String,
    authorized_at: DateTime<Utc>,
}

fn target(profile: &Profile) -> Result<String> {
    profile.wechat.validate()?;
    let wx = &profile.wechat;
    Ok(digest(
        &json!([
            "gles-shift",
            profile.state_name()?,
            wx.sender_id,
            wx.channel_id,
            wx.recipient_id
        ])
        .to_string(),
    ))
}

async fn authority(profile: &Profile) -> Result<Authority> {
    let saved: Authority = private_toml(data(AUTH_FILE)?, UNCONFIRMED).await?;
    if saved.target != target(profile)? || saved.authorized_at > Utc::now() {
        return Err(UNCONFIRMED);
    }
    Ok(saved)
}

pub(crate) async fn require_authorized() -> std::result::Result<(), String> {
    async { authority(&profile().await?).await.map(|_| ()) }
        .await
        .map_err(|_: Failure| {
            "请先在 GLES 本机配置页核对并确认当前微信目标的班报接收授权".to_owned()
        })
}

pub(crate) async fn authorize(confirmed: bool) -> std::result::Result<Value, ViewError> {
    if confirmed {
        let saved = Authority {
            target: target(&profile().await?)?,
            authorized_at: Utc::now(),
        };
        let bytes = toml::to_string(&saved)
            .map_err(|_| super::STATE_ERROR)?
            .into_bytes();
        crate::storage::write_atomic_private_async(data(AUTH_FILE)?, bytes)
            .await
            .map_err(|_| super::STATE_ERROR)?;
    } else if let Err(error) = tokio::fs::remove_file(data(AUTH_FILE)?).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(super::STATE_ERROR.into());
    }
    Ok(json!({"authorized":confirmed}))
}

async fn authorize_send(ctx: &Context, original: &Profile, window: Window) -> Result<Authority> {
    let config = get_config_or_default::<Config>(ctx);
    if !config.sends_shift() || !window.timely(Utc::now()) || &profile().await? != original {
        return Err(CANCELLED);
    }
    let saved = authority(original).await?;
    if saved.authorized_at >= window.end {
        return Err(UNCONFIRMED);
    }
    Ok(saved)
}

pub(super) async fn deliver(
    ctx: &Context,
    db: &Register,
    profile: &Profile,
    window: Window,
    sync_ok: bool,
) {
    let attempt = async {
        let saved = authorize_send(ctx, profile, window).await?;
        if !db.claim_shift(window.end, &saved.target).await? {
            return Ok(());
        }
        let prepare = async {
            let report = snapshot(&db.0, window, Some(sync_ok)).await?;
            // 出图失败只退回文本；两种都是同一条消息，班次只尝试发送一次。
            let image = match card::render(&report, ctx.browser_path().as_deref()).await {
                Ok(image) => Some(image),
                Err(error) => {
                    crate::warn!(target: super::LOG, "交班卡片出图失败，改发文本：{error:#}");
                    None
                }
            };
            let route = wechat::Route::resolve(&profile.wechat).await?;
            if authorize_send(ctx, profile, window).await? != saved {
                return Err(CANCELLED);
            }
            Ok((report, image, route))
        }
        .await;
        match prepare {
            Ok((report, image, route)) => {
                match route.send_delivery(image.as_deref(), &report.text()).await {
                    wechat::Sent::Receipt(_) => {
                        db.finish_shift(window.end, &saved.target, true).await
                    }
                    wechat::Sent::Retry => {
                        db.finish_shift(window.end, &saved.target, false).await?;
                        Err(Failure("微信未接受班报"))
                    }
                    wechat::Sent::Uncertain => Err(Failure("班报回执不明确")),
                }
            }
            Err(reason) => {
                db.finish_shift(window.end, &saved.target, false).await?;
                Err(reason)
            }
        }
    }
    .await;
    if let Err(reason) = attempt {
        crate::warn!(target: super::LOG, "{}；本班不会自动补发", reason.0);
    }
}

pub(crate) async fn preview(ctx: &Context) -> std::result::Result<Value, ViewError> {
    let now = Utc::now();
    let window = Window::closed(now);
    let authorized = match profile().await {
        Ok(profile) => authority(&profile).await.is_ok(),
        Err(_) => false,
    };
    let db = Register::read(&data("register/ledger.sqlite3")?).await?;
    let report = snapshot(&db, window, None).await?;
    let image = card::render(&report, ctx.browser_path().as_deref())
        .await
        .ok()
        .map(|image| format!("data:image/png;base64,{image}"));
    let extension = db
        .query_one_raw(stmt(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='gles_shift_outbox'",
            vec![],
        ))
        .await
        .map_err(|_| READ)?
        .is_some();
    let outcome = if extension {
        db.query_one_raw(stmt(
            "SELECT outcome FROM gles_shift_outbox WHERE shift_end=?",
            vec![utc(window.end).into()],
        ))
        .await
        .map_err(|_| READ)?
        .as_ref()
        .map(|row| text(row, "outcome"))
        .transpose()?
        .flatten()
    } else {
        None
    };
    Ok(json!({"authorized":authorized, "text":report.text(), "image":image, "outcome":outcome}))
}

#[derive(Default)]
pub(super) struct Group {
    pub(super) docs: BTreeSet<i64>,
    pub(super) units: BTreeMap<String, i128>,
    pub(super) missing: bool,
}

#[derive(Default)]
pub(super) struct Totals {
    pub(super) docs: BTreeSet<i64>,
    pub(super) pending: BTreeSet<i64>,
    pub(super) groups: BTreeMap<String, Group>,
}

// Manual entries must have a supplier and allowed type explicitly identified. Source rows
// already passed the scope filter; their manual supplier/type overlays cannot expand it.
async fn tally(db: &impl ConnectionTrait, col: &str, window: Window) -> Result<Totals> {
    let sql = format!(
        "SELECT d.id,d.confirmed_at,l.category,l.qty,l.unit FROM effective_docs d \
        LEFT JOIN effective_lines l ON l.doc_id=d.id WHERE {SCOPE} AND {col}>=? AND {col}<?"
    );
    let rows = db
        .query_all_raw(stmt(
            sql,
            vec![utc(window.start).into(), utc(window.end).into()],
        ))
        .await
        .map_err(|_| READ)?;
    let mut total = Totals::default();
    for row in rows {
        let doc = val(&row, "id")?;
        total.docs.insert(doc);
        if text(&row, "confirmed_at")?.is_none() {
            total.pending.insert(doc);
        }
        let category = text(&row, "category")?.unwrap_or_else(|| "unknown".into());
        let group = total.groups.entry(category).or_default();
        group.docs.insert(doc);
        match (
            text(&row, "qty")?.as_deref().and_then(decimal),
            text(&row, "unit")?,
        ) {
            (Some(n), Some(unit))
                if !unit.is_empty()
                    && unit.chars().count() <= 24
                    && !unit.contains(char::is_control) =>
            {
                *group.units.entry(unit).or_default() += n;
            }
            _ => group.missing = true,
        }
    }
    Ok(total)
}

impl Totals {
    fn render(&self, heading: &str, report: &mut String) {
        use std::fmt::Write;
        if self.docs.is_empty() {
            let _ = write!(report, "\n\n{heading}：台账暂无记录，不代表零单");
            return;
        }
        let _ = write!(
            report,
            "\n\n{heading}：已记录 {} 单（去重）",
            self.docs.len()
        );
        for (id, label) in CATEGORIES {
            let Some(group) = self.groups.get(id) else {
                continue;
            };
            let _ = write!(report, "\n· {label} {} 单｜数量：", group.docs.len());
            let units = group
                .units
                .iter()
                .map(|(unit, n)| format!("{} {unit}", quantity(*n)))
                .collect::<Vec<_>>();
            report.push_str(&if units.is_empty() {
                "未提供".into()
            } else {
                units.join("、")
            });
            if group.missing && !units.is_empty() {
                report.push_str("（部分数量或单位未提供）");
            }
        }
    }
}

fn local_time(at: DateTime<Utc>) -> String {
    at.with_timezone(&local())
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

pub(super) struct Report {
    pub(super) window: Window,
    /// 按上海自然日切好的每日序号；只含本班窗口内有单的日与序。
    pub(super) days: Vec<sequence::Day>,
    pub(super) created: Totals,
    pub(super) sorted: Totals,
    pub(super) shipped: Totals,
    pub(super) success: Option<DateTime<Utc>>,
    pub(super) checked: bool,
    pub(super) skipped: i64,
    pub(super) undated: i64,
    pub(super) undated_ship: i64,
    pub(super) generated: DateTime<Utc>,
}

impl Report {
    pub(super) fn sequences(&self) -> usize {
        self.days.iter().map(|day| day.sequences).sum()
    }

    pub(super) fn text(&self) -> String {
        use std::fmt::Write;
        let mut report = format!(
            "GLES 仓库｜交班摘要\n上海时间 [{}，{})\n最后成功同步：{}\n{}\n仅统计台账已记录；源站为待出库列表，不代表全量历史。跨类单可在多类出现，总单数去重。",
            local_time(self.window.start),
            local_time(self.window.end),
            self.success.map_or_else(|| "未提供".into(), local_time),
            if self.checked {
                "班次截点后已有成功同步"
            } else {
                "同步未完成或数据滞后（可能离线、分页失败）；不可判断零单"
            }
        );
        if self.skipped > 0 {
            let _ = write!(
                report,
                "\n最近成功轮次有 {} 条缺 ID 或冲突，未入账。",
                self.skipped
            );
        }
        let _ = write!(
            report,
            "\n\n交接重点：本班已记录出单中，待确认排序 {}；待归类 {}。",
            if self.created.docs.is_empty() {
                "未提供".into()
            } else {
                format!("{} 单", self.created.pending.len())
            },
            if self.created.docs.is_empty() {
                "未提供".into()
            } else {
                format!(
                    "{} 单",
                    self.created.groups.get("unknown").map_or(0, |g| g.docs.len())
                )
            }
        );
        if self.undated > 0 || self.undated_ship > 0 {
            let _ = write!(
                report,
                "\n另有创建时间未提供 {} 单、已出库但核实时间未提供 {} 单；未分入本班。",
                self.undated, self.undated_ship
            );
        }
        self.render_created(&mut report);
        self.sorted.render("实际排序（按确认时间）", &mut report);
        self.shipped.render(
            "仓库出库（按首次核实为已出库的时间，实际出库时间未提供）",
            &mut report,
        );
        report
    }

    fn render_created(&self, report: &mut String) {
        use std::fmt::Write;
        if self.created.docs.is_empty() {
            report.push_str("\n\n出单（按创建时间）：台账暂无记录，不代表零单");
            return;
        }
        let _ = write!(
            report,
            "\n\n出单（按创建时间）：已记录 {} 单（去重），{} 序",
            self.created.docs.len(),
            self.sequences()
        );
        for day in &self.days {
            let _ = write!(
                report,
                "\n{}（{} 单 · {} 序）",
                day.date.format("%m-%d"),
                day.docs,
                day.sequences
            );
            for supplier in &day.suppliers {
                let _ = write!(report, "\n{}｜{} 单", supplier.name, supplier.docs);
                for category in &supplier.categories {
                    if category.expected > 1 {
                        let _ = write!(
                            report,
                            "\n  {}（每序 {} 张：{}）｜{} 单",
                            category.label,
                            category.expected,
                            category.directions.join(" / "),
                            category.docs
                        );
                    } else {
                        let _ = write!(
                            report,
                            "\n  {}｜{} 单",
                            category.label, category.docs
                        );
                    }
                    for sequence in &category.sequences {
                        let clock = sequence
                            .at
                            .with_timezone(&local())
                            .format("%H:%M")
                            .to_string();
                        let sheets = sequence
                            .sheets
                            .iter()
                            .map(|sheet| {
                                if sheet.shown {
                                    sheet.label.clone()
                                } else {
                                    format!("{}（班外）", sheet.label)
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("、");
                        let _ = write!(
                            report,
                            "\n    第 {} 序 · {}/{} 张 · {}｜{}",
                            sequence.no,
                            sequence.sheets.len(),
                            sequence.expected,
                            clock,
                            sheets
                        );
                    }
                }
            }
        }
    }
}

pub(super) async fn snapshot(
    db: &sea_orm::DatabaseConnection,
    window: Window,
    sync_ok: Option<bool>,
) -> Result<Report> {
    let tx = db.begin().await.map_err(|_| READ)?;
    let sync = tx
        .query_one_raw(stmt(
            "SELECT success_at,through,issue,skipped FROM sync WHERE id=1",
            vec![],
        ))
        .await
        .map_err(|_| READ)?
        .ok_or(READ)?;
    let success = text(&sync, "success_at")?.and_then(|s| s.parse().ok());
    let through = text(&sync, "through")?.and_then(|s| s.parse::<DateTime<Utc>>().ok());
    let checked = sync_ok != Some(false)
        && text(&sync, "issue")?.is_none()
        && success.is_some()
        && through.is_some_and(|at| at >= window.end);
    let skipped: i64 = val(&sync, "skipped")?;
    let created = tally(&tx, "d.shown_created_at", window).await?;
    let sorted = tally(&tx, "d.confirmed_at", window).await?;
    let shipped_at = "(CASE WHEN d.source='warehouse' AND d.warehouse_state='shipped' THEN \
        (SELECT min(a.at) FROM audit a WHERE a.doc_id=d.id AND a.action='warehouse_shipped') END)";
    let shipped = tally(&tx, shipped_at, window).await?;
    let days = sequence::daily(&tx, window.start, window.end).await?;
    let exceptions = tx.query_one_raw(stmt(format!("SELECT \
        count(CASE WHEN d.shown_created_at IS NULL THEN 1 END) AS undated,\
        count(CASE WHEN d.source='warehouse' AND d.warehouse_state='shipped' AND {shipped_at} IS NULL THEN 1 END) AS undated_ship \
        FROM effective_docs d WHERE {SCOPE}"), vec![])).await.map_err(|_| READ)?.ok_or(READ)?;
    tx.commit().await.map_err(|_| READ)?;
    Ok(Report {
        window,
        days,
        created,
        sorted,
        shipped,
        success,
        checked,
        skipped,
        undated: val(&exceptions, "undated")?,
        undated_ship: val(&exceptions, "undated_ship")?,
        generated: Utc::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::Database;

    fn at(value: &str) -> DateTime<Utc> {
        value.parse().unwrap()
    }

    #[test]
    fn shanghai_boundaries_and_only_future_shifts_after_restart() {
        let pre = at("2026-11-23T22:59:59Z"); // 06:59:59 Shanghai
        let end = pre + Duration::seconds(1);
        let night = Window::closed(end);
        assert_eq!(local_time(night.start), "2026-11-23 19:00:00");
        assert_eq!(local_time(night.end), "2026-11-24 07:00:00");
        let day = Window::closed(end + PERIOD);
        assert_eq!(local_time(day.start), "2026-11-24 07:00:00");
        assert_eq!(local_time(day.end), "2026-11-24 19:00:00");
        let mut s = Schedule::new();
        assert_eq!(s.tick(true, pre), None);
        assert_eq!(s.tick(true, end), Some(night));
        assert_eq!(s.tick(true, end + Duration::seconds(10)), None);
        assert_eq!(
            Schedule::new().tick(true, end + Duration::seconds(10)),
            None
        );
        assert_eq!(s.tick(true, day.end + GRACE), None); // no missed shift replay
        assert_eq!(s.tick(false, day.end + GRACE), None);
        assert_eq!(s.tick(true, day.end + GRACE), None);
    }

    #[tokio::test]
    async fn separate_bases_dedup_units_and_no_fake_zeros_on_partial_scan() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_unprepared(include_str!("../../../ledger/schema.sql"))
            .await
            .unwrap();
        db.execute_unprepared("INSERT INTO docs(id,source,source_key,supplier,kind,created_at,first_seen_at,warehouse_state,confirmed_at,confirmed_by) VALUES \
            (1,'warehouse','demo1','物产','SOG','2026-11-23T11:00:00Z','2026-11-23T11:00:01Z','shipped',NULL,NULL),\
            (2,'warehouse','demo2','美辰','SOG','2026-11-23T23:00:00Z','2026-11-23T23:00:01Z','unverified',NULL,NULL),\
            (3,'warehouse','demo3','乔路铭','SOO','2026-11-23T10:59:59Z','2026-11-23T11:00:01Z','shipped','2026-11-23T22:59:59Z','test'),\
            (4,'manual','demo4','美辰','SOO','2026-11-23T11:00:00Z','2026-11-23T11:00:01Z',NULL,NULL,NULL),\
            (5,'warehouse','demo5','美辰','SOG','2026-11-23T12:00:00Z','2026-11-23T12:01:00Z','pending','2026-11-23T23:00:00Z','test');\
            INSERT INTO lines VALUES (1,'a','manual','DEMO-A',NULL,'1.2','件','door'),\
            (1,'b','manual','DEMO-B',NULL,'0.005','件','door'),(1,'c','manual','DEMO-C',NULL,'2','套','fog'),\
            (1,'d','manual','DEMO-D',NULL,NULL,'件','fog'),(1,'e','manual','DEMO-E',NULL,'7',NULL,'fog');\
            INSERT INTO audit(doc_id,at,actor,action) VALUES(1,'2026-11-23T22:59:59Z','GLES','warehouse_shipped');\
            UPDATE sync SET through='2026-11-23T20:00:00Z',success_at='2026-11-23T20:00:01Z',issue='pagination' WHERE id=1;")
            .await.unwrap();
        let w = Window::closed(at("2026-11-23T23:00:01Z"));
        let t = tally(&db, "d.shown_created_at", w).await.unwrap();
        assert_eq!(t.docs, BTreeSet::from([1, 5]));
        assert_eq!(t.groups["fog"].docs.len(), 1);
        let report = snapshot(&db, w, Some(false)).await.unwrap();
        let text = report.text();
        assert!(text.contains("出单（按创建时间）：已记录 2 单（去重），3 序"));
        assert!(text.contains("11-23（2 单 · 3 序）"));
        assert!(text.contains("物产｜1 单"));
        assert!(text.contains("门下装饰板（每序 4 张：右后 / 左后 / 右前 / 左前）｜1 单"));
        assert!(text.contains("第 1 序 · 1/4 张 · 19:00｜单据号未提供"));
        assert!(text.contains("雾灯｜1 单"));
        assert!(text.contains("实际排序（按确认时间）：已记录 1 单"));
        assert!(text.contains("实际出库时间未提供）：已记录 1 单"));
        assert!(text.contains("1.205 件"));
        assert!(text.contains("雾灯 1 单｜数量：2 套（部分数量或单位未提供）"));
        assert!(text.contains("待归类 1 单"));
        assert!(text.contains("不可判断零单"));
        assert!(text.contains("2026-11-24 04:00:01"));
        let empty = snapshot(&db, Window::closed(w.end - PERIOD), Some(false))
            .await
            .unwrap();
        assert!(empty.text().contains("实际排序（按确认时间）：台账暂无记录，不代表零单"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claimed_shift_is_not_replayed_after_reopen_even_for_new_target() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let dir = std::env::temp_dir().join(format!(
            "gles-outbox-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("ledger.sqlite3");
        Register::init(&path).await.unwrap();
        let end = at("2026-11-23T23:00:00Z");
        assert!(
            Register::open(&path)
                .await
                .unwrap()
                .claim_shift(end, "demo-target")
                .await
                .unwrap()
        );
        let restarted = Register::open(&path).await.unwrap();
        assert!(!restarted.claim_shift(end, "demo-target").await.unwrap());
        assert!(!restarted.claim_shift(end, "another-target").await.unwrap());
        assert!(
            restarted
                .claim_shift(end + PERIOD, "demo-target")
                .await
                .unwrap()
        );
        drop(restarted);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
