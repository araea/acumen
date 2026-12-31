//! 知微 · 群务刊本 2030「入群欢迎 / 验证留档」原生直绘。
//!
//! 与潜水清理共用 `acumen_cards::folio` 与 `ledger_rows` 名录语法，形成统一的群务簿册：
//! - 配置状态卡：封面 Hero + 四格仪表带 + 入群设置键值板 + 待验证名录 + 留档提示块；
//! - 验证留档卡：分页页序胶囊 + 仪表带 + 留档名录（编号/名章/原因/时间/可复核标签）+ 操作提示；
//! - 复核移出计划卡：待确认计划名录 + 跳过原因提示块 + 二次确认指引。

#![allow(clippy::too_many_arguments)]

use acumen_cards::folio::kit::{
    FolioShell, GaugeStat, LedgerRow, LedgerTag, TextStyle, callout, empty_state, kv_panel,
    ledger_rows, ledger_seed,
};
use acumen_cards::folio::mirror::{MirrorOpts, page_html};
use acumen_cards::folio::paint::Page;
use acumen_cards::folio::text::StyledSpan;
use acumen_cards::folio::tokens::{self as tok, Rgba, Role, Theme, ToneRole, fs};
use acumen_cards::folio::{audit_page, fonts, render_png};
use acumen_sdk::{EventEnvelope, PluginContext, Target};

use crate::{Config, Record};

#[allow(dead_code)]
pub const DESIGN_VERSION: &str = "welcome-folio-2030.1";
const CARD_MAX_HEIGHT: f32 = 18_000.0;
const PIXEL_BUDGET: f64 = 29_000_000.0;

fn now_beijing() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

pub fn is_night() -> bool {
    use chrono::Timelike;
    !(7..19).contains(&now_beijing().hour())
}

fn stamp(at: i64) -> String {
    use chrono::TimeZone;
    chrono::FixedOffset::east_opt(8 * 3600)
        .unwrap()
        .timestamp_opt(at, 0)
        .single()
        .map(|t| t.format("%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn now_ms() -> i64 {
    crate::now_ms()
}

fn now_secs() -> i64 {
    crate::now_secs()
}

fn initial_of(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".into())
}

fn verify_mode_label(mode: &str) -> &'static str {
    match mode {
        "code" => "回验证码",
        "math" => "算一道加法",
        "answer" => "发口令",
        _ => "任意消息",
    }
}

fn spans(text: &str, size: f32, weight: u16, color: Rgba) -> Vec<StyledSpan> {
    vec![StyledSpan::new(
        text.to_string(),
        Role::Sans,
        size,
        weight,
        color,
    )]
}

// ===================== 状态卡 =====================

pub struct PendingView {
    pub user_id: String,
    pub name: String,
    pub started: bool,
    pub joined_at: i64,
    pub remaining_secs: i64,
}

pub struct StatusCard<'a> {
    pub group_name: &'a str,
    pub group: &'a str,
    pub stamp: &'a str,
    pub join_on: bool,
    pub join_detail: String,
    pub leave_on: bool,
    pub verify_on: bool,
    pub verify_detail: String,
    pub approve_on: bool,
    pub approve_detail: String,
    pub pending: Vec<PendingView>,
    pub archived: usize,
}

fn layout_status(card: &StatusCard<'_>, dark: bool) -> Result<Page, String> {
    let book = fonts()?;
    let pal = Theme::by(dark).pal;
    let mut sh = FolioShell::new(book, pal, Role::Serif);
    sh.masthead("入群欢迎", card.stamp, false);
    let title = if card.group_name.trim().is_empty() {
        card.group
    } else {
        card.group_name
    };
    sh.hero(title, "本群入群欢迎、入群验证与入群申请设置");

    let v_join = if card.join_on { "开启" } else { "关闭" };
    let v_verify = if card.verify_on { "开启" } else { "关闭" };
    let v_pending = card.pending.len().to_string();
    let v_archived = card.archived.to_string();
    let stats = vec![
        GaugeStat {
            label: "入群欢迎",
            value: v_join,
            mono: false,
        },
        GaugeStat {
            label: "入群验证",
            value: v_verify,
            mono: false,
        },
        GaugeStat {
            label: "待验证",
            value: &v_pending,
            mono: false,
        },
        GaugeStat {
            label: "验证留档",
            value: &v_archived,
            mono: false,
        },
    ];
    sh.gauge(&stats, 2);

    sh.y += 14.0;
    sh.section("入群设置", Some("4 项"), Some("spark"), 2);
    sh.y += 8.0;
    let rows: Vec<(String, String, bool)> = vec![
        ("入群欢迎".into(), card.join_detail.clone(), false),
        (
            "退群送别".into(),
            if card.leave_on {
                "开启".into()
            } else {
                "关闭".into()
            },
            false,
        ),
        ("入群验证".into(), card.verify_detail.clone(), false),
        ("申请审批".into(), card.approve_detail.clone(), false),
    ];
    sh.y += kv_panel(&mut sh.doc, tok::CONTENT_X, sh.y, tok::CONTENT_W, &rows, 2);

    if !card.pending.is_empty() {
        sh.y += 14.0;
        let count = format!("{} 人", card.pending.len());
        sh.section("待验证名单", Some(&count), Some("clock"), 3);
        sh.y += 6.0;
        let ledger: Vec<LedgerRow> = card
            .pending
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let name = if p.name.trim().is_empty() {
                    p.user_id.clone()
                } else {
                    p.name.clone()
                };
                let mins = (p.remaining_secs.max(0) + 59) / 60;
                LedgerRow {
                    index: format!("{:02}", i + 1),
                    initial: initial_of(&name),
                    seed: ledger_seed(&p.user_id),
                    name,
                    meta: format!("{} · 加入于 {}", p.user_id, stamp(p.joined_at)),
                    big: if p.started {
                        mins.to_string()
                    } else {
                        "待发".into()
                    },
                    unit: if p.started {
                        "分".into()
                    } else {
                        String::new()
                    },
                    right_sub: if p.started {
                        "剩余验证".into()
                    } else {
                        "等待欢迎".into()
                    },
                    tags: vec![LedgerTag {
                        text: if p.started {
                            "验证中"
                        } else {
                            "待发欢迎"
                        }
                        .into(),
                        tone: if p.started {
                            ToneRole::Info
                        } else {
                            ToneRole::Neutral
                        },
                    }],
                    dim: !p.started,
                }
            })
            .collect();
        sh.y += ledger_rows(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            &ledger,
            3,
        );
    }

    if card.archived > 0 {
        sh.y += 12.0;
        let body = format!(
            "本群保留 {} 条验证未通过留档；发「欢迎 记录」分页查看。未通过验证不等于潜水，是否清理需另行复核。",
            card.archived
        );
        let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.info.fg);
        sh.y += callout(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            pal.tone(ToneRole::Info),
            Some("book"),
            Some("验证留档"),
            &[st.to_span(body)],
            3,
        );
    }

    let meta = format!("{} · 群 {}", card.stamp, card.group);
    sh.footer(&meta, "发「欢迎 预览」看看新人会收到什么", 5);
    sh.finish(dark, CARD_MAX_HEIGHT)
}

/// 发送状态卡；成功返回 true，失败由调用方回退纯文本。
pub async fn send_status_card(ctx: &PluginContext, cfg: &Config, event: &EventEnvelope) -> bool {
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
        return false;
    };
    let eff = cfg.for_group(group);
    let join_on = eff.join && !eff.join_text.silent();
    let join_detail = if join_on {
        let mut bits = vec![format!("{} 种说法随机发", eff.join_text.count())];
        if !eff.images.is_empty() {
            bits.push(format!("配图 {} 张", eff.images.len()));
        }
        if cfg.join.recall_seconds > 0 {
            bits.push(format!(
                "{}后撤回",
                crate::duration_text(cfg.join.recall_seconds)
            ));
        }
        bits.join(" · ")
    } else {
        "关闭".into()
    };
    let verify_detail = if eff.verify {
        format!(
            "{} · {}内完成 · 超时{}",
            verify_mode_label(&eff.mode),
            crate::duration_text(cfg.verify.timeout_seconds),
            crate::punish_text(cfg, &cfg.verify.action, cfg.verify.mute_seconds)
        )
    } else {
        "关闭".into()
    };
    let approve_detail = if eff.approve {
        if eff.keywords.is_empty() {
            "开启 · 不设关键词".into()
        } else {
            format!("开启 · 关键词 {} 个", eff.keywords.len())
        }
    } else {
        "关闭".into()
    };
    let (group_name, _) =
        crate::group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
    let pending: Vec<PendingView> = {
        let st = crate::STATE.lock().await;
        st.pending
            .iter()
            .filter(|p| p.group == group && p.self_id == event.self_id)
            .map(|p| PendingView {
                user_id: p.user_id.clone(),
                name: p.name.clone(),
                started: p.started,
                joined_at: p.joined_at,
                remaining_secs: p.deadline - now_secs(),
            })
            .collect()
    };
    crate::ensure_records(ctx).await;
    let archived = crate::RECORDS
        .lock()
        .await
        .iter()
        .filter(|r| r.group == group && r.self_id == event.self_id)
        .count();
    let card = StatusCard {
        group_name: &group_name,
        group,
        stamp: &stamp(now_secs()),
        join_on,
        join_detail,
        leave_on: eff.leave,
        verify_on: eff.verify,
        verify_detail,
        approve_on: eff.approve,
        approve_detail,
        pending,
        archived,
    };
    let dark = is_night();
    let page = match layout_status(&card, dark) {
        Ok(p) => p,
        Err(e) => {
            ctx.log("warn", &format!("welcome status card layout failed: {e}"));
            return false;
        }
    };
    send_page(
        ctx,
        event,
        group,
        &page,
        dark,
        "welcome-status",
        "welcome-status.png",
    )
    .await
}

// ===================== 验证留档卡 =====================

pub struct RecordView {
    pub no: usize,
    pub name: String,
    pub user_id: String,
    pub reason: String,
    pub failed_at: i64,
    pub attempts: u32,
    pub can_review: bool,
}

pub struct RecordsCard<'a> {
    pub group_name: &'a str,
    pub group: &'a str,
    pub stamp: &'a str,
    pub page: usize,
    pub pages: usize,
    pub total: usize,
    pub per: usize,
    pub record_days: u32,
    pub staff: bool,
    pub rows: Vec<RecordView>,
}

fn layout_records(card: &RecordsCard<'_>, dark: bool) -> Result<Page, String> {
    let book = fonts()?;
    let pal = Theme::by(dark).pal;
    let mut sh = FolioShell::new(book, pal, Role::Serif);
    let pill = if card.pages > 1 {
        format!("第 {}/{} 页", card.page, card.pages)
    } else {
        card.stamp.to_string()
    };
    sh.masthead("入群欢迎", &pill, card.pages > 1);
    let title = if card.group_name.trim().is_empty() {
        card.group
    } else {
        card.group_name
    };
    let subtitle = format!(
        "验证未通过留档 · 本群共 {} 条 · 每页 {} 人 · 保留 {} 天",
        card.total, card.per, card.record_days
    );
    sh.hero(title, &subtitle);

    let reviewable = card.rows.iter().filter(|r| r.can_review).count();
    let v_page = format!("{}/{}", card.page, card.pages);
    let v_total = card.total.to_string();
    let v_rows = card.rows.len().to_string();
    let v_review = reviewable.to_string();
    let stats = vec![
        GaugeStat {
            label: "本页",
            value: &v_rows,
            mono: false,
        },
        GaugeStat {
            label: "累计留档",
            value: &v_total,
            mono: false,
        },
        GaugeStat {
            label: "可复核",
            value: &v_review,
            mono: false,
        },
        GaugeStat {
            label: "页序",
            value: &v_page,
            mono: true,
        },
    ];
    sh.gauge(&stats, 2);

    if card.rows.is_empty() {
        sh.y += 14.0;
        let detail = spans(
            "本群当前没有仍在保留期内的入群验证留档。",
            fs::NOTE,
            450,
            pal.ink_muted,
        );
        sh.y += empty_state(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            "check",
            "没有验证未通过留档",
            &detail,
            2,
        );
    } else {
        sh.y += 14.0;
        let count = format!("{} 条", card.rows.len());
        sh.section("验证未通过留档", Some(&count), Some("history"), 2);
        sh.y += 6.0;
        let ledger: Vec<LedgerRow> = card
            .rows
            .iter()
            .map(|r| {
                let name = if r.name.trim().is_empty() {
                    r.user_id.clone()
                } else {
                    r.name.clone()
                };
                let mut tags = Vec::new();
                if r.can_review {
                    tags.push(LedgerTag {
                        text: "可复核移出".into(),
                        tone: ToneRole::Success,
                    });
                }
                let (big, unit) = if r.reason == "attempts" {
                    (r.attempts.to_string(), "次".to_string())
                } else {
                    ("超时".to_string(), String::new())
                };
                LedgerRow {
                    index: format!("{:02}", r.no),
                    initial: initial_of(&name),
                    seed: ledger_seed(&r.user_id),
                    name,
                    meta: format!(
                        "{} · {}",
                        r.user_id,
                        record_reason_text_from(&r.reason, r.attempts)
                    ),
                    big,
                    unit,
                    right_sub: stamp(r.failed_at),
                    tags,
                    dim: !r.can_review,
                }
            })
            .collect();
        sh.y += ledger_rows(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            &ledger,
            2,
        );
    }

    sh.y += 12.0;
    if card.rows.is_empty() {
        let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.info.fg);
        sh.y += callout(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            pal.tone(ToneRole::Info),
            Some("info"),
            Some("说明"),
            &[st.to_span("未通过验证不等于潜水。新人重新入群完成验证后会自动通过。".to_string())],
            3,
        );
    } else if card.staff {
        let body = format!(
            "清除留档：发「欢迎 记录 清除 1-{n}」；复核移出：发「欢迎 记录 移出 1-{n}」。两项都需要再次确认，执行前会逐人复核留档与冒泡记录；未通过验证不等于潜水。",
            n = card.rows.len()
        );
        let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.info.fg);
        sh.y += callout(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            pal.tone(ToneRole::Info),
            Some("shield"),
            Some("下一步"),
            &[st.to_span(body)],
            3,
        );
    } else {
        let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.info.fg);
        sh.y += callout(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            pal.tone(ToneRole::Info),
            Some("info"),
            Some("说明"),
            &[st.to_span(
                "未通过验证不等于潜水；群主或管理员可按编号清除留档或复核移出。".to_string(),
            )],
            3,
        );
    }

    let meta = format!("{} · 群 {}", card.stamp, card.group);
    let hint = if card.pages > 1 {
        format!(
            "翻页：欢迎 记录 <页码>（当前 {}/{}）· 每页 {} 人",
            card.page, card.pages, card.per
        )
    } else {
        format!("每页 {} 人 · 新留档会自动加入列表", card.per)
    };
    sh.footer(&meta, &hint, 5);
    sh.finish(dark, CARD_MAX_HEIGHT)
}

fn record_reason_text_from(reason: &str, attempts: u32) -> String {
    if reason == "attempts" {
        format!("答错 {} 次", attempts)
    } else {
        "验证超时".into()
    }
}

pub async fn send_records_card(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    group: &str,
    page: usize,
    pages: usize,
    total: usize,
    per: usize,
    rows: &[(usize, Record)],
    staff: bool,
) -> bool {
    let (group_name, _) =
        crate::group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
    let mut views = Vec::with_capacity(rows.len());
    for (no, r) in rows.iter() {
        let can_review = if staff && cfg.verify.record_review_hours == 0 {
            crate::member_role(ctx, &event.login_id, &event.platform, group, &r.user_id)
                .await
                .as_deref()
                == Some("member")
        } else {
            false
        };
        views.push(RecordView {
            no: *no,
            name: r.name.clone(),
            user_id: r.user_id.clone(),
            reason: r.reason.clone(),
            failed_at: r.failed_at,
            attempts: r.attempts,
            can_review,
        });
    }
    let card = RecordsCard {
        group_name: &group_name,
        group,
        stamp: &stamp(now_secs()),
        page,
        pages,
        total,
        per,
        record_days: cfg.verify.record_days,
        staff,
        rows: views,
    };
    let dark = is_night();
    let page = match layout_records(&card, dark) {
        Ok(p) => p,
        Err(e) => {
            ctx.log("warn", &format!("welcome records card layout failed: {e}"));
            return false;
        }
    };
    send_page(
        ctx,
        event,
        group,
        &page,
        dark,
        &format!("welcome-records-p{}", card.page),
        &format!("welcome-records-p{}.png", card.page),
    )
    .await
}

// ===================== 复核移出计划卡 =====================

pub struct PlanTargetView {
    pub no: usize,
    pub name: String,
    pub user_id: String,
}

pub struct ReviewPlanCard<'a> {
    pub group_name: &'a str,
    pub group: &'a str,
    pub stamp: &'a str,
    pub targets: &'a [PlanTargetView],
    pub skipped: &'a [String],
    pub review_hours: u32,
}

fn layout_review_plan(card: &ReviewPlanCard<'_>, dark: bool) -> Result<Page, String> {
    let book = fonts()?;
    let pal = Theme::by(dark).pal;
    let mut sh = FolioShell::new(book, pal, Role::Serif);
    sh.masthead("入群欢迎", "待确认", true);
    let title = if card.group_name.trim().is_empty() {
        card.group
    } else {
        card.group_name
    };
    sh.hero(title, "复核移出计划 · 2 分钟内确认，确认前请核对名单");

    let v_plan = card.targets.len().to_string();
    let v_skip = card.skipped.len().to_string();
    let stats = vec![
        GaugeStat {
            label: "计划移出",
            value: &v_plan,
            mono: false,
        },
        GaugeStat {
            label: "已跳过",
            value: &v_skip,
            mono: false,
        },
        GaugeStat {
            label: "确认有效期",
            value: "2 分钟",
            mono: true,
        },
    ];
    sh.gauge(&stats, 2);

    sh.y += 14.0;
    let count = format!("{} 人", card.targets.len());
    sh.section("待复核移出", Some(&count), Some("shield"), 2);
    sh.y += 6.0;
    let ledger: Vec<LedgerRow> = card
        .targets
        .iter()
        .map(|t| {
            let name = if t.name.trim().is_empty() {
                t.user_id.clone()
            } else {
                t.name.clone()
            };
            LedgerRow {
                index: format!("{:02}", t.no),
                initial: initial_of(&name),
                seed: ledger_seed(&t.user_id),
                name,
                meta: format!(
                    "{}{}",
                    t.user_id,
                    if card.review_hours > 0 {
                        format!(" · 留档满 {} 小时", card.review_hours)
                    } else {
                        String::new()
                    }
                ),
                big: "移出".into(),
                unit: String::new(),
                right_sub: "确认前逐人复核".into(),
                tags: vec![LedgerTag {
                    text: "复核移出".into(),
                    tone: ToneRole::Warn,
                }],
                dim: false,
            }
        })
        .collect();
    sh.y += ledger_rows(
        &mut sh.doc,
        tok::CONTENT_X,
        sh.y,
        tok::CONTENT_W,
        &ledger,
        2,
    );

    if !card.skipped.is_empty() {
        sh.y += 12.0;
        let body = card.skipped.join("；");
        let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.warn.fg);
        sh.y += callout(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            pal.tone(ToneRole::Warn),
            Some("warn"),
            Some("已跳过"),
            &[st.to_span(body)],
            3,
        );
    }

    sh.y += 12.0;
    let body = "2 分钟内发「确认移出」执行，或发「取消移出」放弃。执行时会逐人再核留档、角色与留档后是否冒泡，期间冒过泡或已不在群里的会自动跳过。";
    let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.success.fg);
    sh.y += callout(
        &mut sh.doc,
        tok::CONTENT_X,
        sh.y,
        tok::CONTENT_W,
        pal.tone(ToneRole::Success),
        Some("check"),
        Some("确认方式"),
        &[st.to_span(body)],
        3,
    );

    let meta = format!("{} · 群 {}", card.stamp, card.group);
    sh.footer(&meta, "回复「确认移出」执行 · 「取消移出」放弃", 5);
    sh.finish(dark, CARD_MAX_HEIGHT)
}

pub async fn send_review_plan_card(
    ctx: &PluginContext,
    cfg: &Config,
    event: &EventEnvelope,
    group: &str,
    targets: &[crate::PendingTarget],
    skipped: &[String],
) -> bool {
    let (group_name, _) =
        crate::group_info(ctx, &event.login_id, &event.platform, group, &event.payload).await;
    let views: Vec<PlanTargetView> = targets
        .iter()
        .map(|t| PlanTargetView {
            no: t.no,
            name: t.name.clone(),
            user_id: t.user_id.clone(),
        })
        .collect();
    let card = ReviewPlanCard {
        group_name: &group_name,
        group,
        stamp: &stamp(now_secs()),
        targets: &views,
        skipped,
        review_hours: cfg.verify.record_review_hours,
    };
    let dark = is_night();
    let page = match layout_review_plan(&card, dark) {
        Ok(p) => p,
        Err(e) => {
            ctx.log("warn", &format!("welcome plan card layout failed: {e}"));
            return false;
        }
    };
    send_page(
        ctx,
        event,
        group,
        &page,
        dark,
        "welcome-review-plan",
        "welcome-review-plan.png",
    )
    .await
}

// ===================== 渲染 / 审计 / 发送 =====================

pub fn page_scale(page: &Page) -> f64 {
    let est_h = (page.height as f64).max(400.0);
    let max_s = (PIXEL_BUDGET / (tok::CARD_WIDTH as f64 * est_h)).sqrt();
    let s = 2.0f64.min(max_s).clamp(1.0, 2.0);
    ((s * 100.0).floor() / 100.0).max(1.0)
}

pub fn render_page_png(page: &Page, scale: f64) -> Result<Vec<u8>, String> {
    let book = fonts()?;
    render_png(page, book, scale as f32)
}

#[allow(dead_code)]
pub fn page_mirror_html(page: &Page, dark: bool) -> String {
    let pal = Theme::by(dark).pal;
    page_html(
        page,
        &pal,
        &MirrorOpts {
            dark,
            kicker_en: "WELCOME",
            animate: false,
        },
    )
}

fn unique_stamp() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}

fn write_png(ctx: &PluginContext, rel: &str, png: &[u8]) -> Result<(), String> {
    let dest = ctx.data_dir().join(rel);
    let parent = dest.parent().ok_or("卡片路径无父目录")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("创建卡片目录失败：{e}"))?;
    std::fs::write(&dest, png).map_err(|e| format!("写入卡片失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

async fn send_page(
    ctx: &PluginContext,
    event: &EventEnvelope,
    group: &str,
    page: &Page,
    dark: bool,
    prefix: &str,
    file_name: &str,
) -> bool {
    let violations = audit_page(page);
    if !violations.is_empty() {
        ctx.log(
            "warn",
            &format!(
                "welcome card layout audit: {} violation(s), first={:?}",
                violations.len(),
                violations[0]
            ),
        );
        return false;
    }
    let target = match Target::group(&event.platform, group) {
        Ok(t) => t.with_login(&event.login_id),
        Err(e) => {
            ctx.log("warn", &format!("welcome card target invalid: {e}"));
            return false;
        }
    };
    let scale = page_scale(page);
    let png = match render_page_png(page, scale) {
        Ok(p) => p,
        Err(e) => {
            ctx.log("warn", &format!("welcome card render failed: {e}"));
            return false;
        }
    };
    let rel = format!("out/cards/{}-{}.png", prefix, unique_stamp());
    if let Err(e) = write_png(ctx, &rel, &png) {
        ctx.log("warn", &format!("welcome card write failed: {e}"));
        return false;
    }
    let reply_to = if event.message_id.is_empty() {
        None
    } else {
        Some(event.message_id.as_str())
    };
    let op = format!("welcome-card:{group}:{}:{}", now_ms(), unique_stamp());
    let res = ctx
        .send_file_explicit(&target, &rel, file_name, "image/png", true, reply_to, &op)
        .await;
    let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    if let Err(e) = res {
        ctx.log("warn", &format!("welcome card send failed: {e}"));
        return false;
    }
    let _ = dark;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_status() -> StatusCard<'static> {
        StatusCard {
            group_name: "知微测试群 · 入群欢迎与验证",
            group: "123456789",
            stamp: "12-31 20:00",
            join_on: true,
            join_detail: "3 种说法随机发 · 配图 2 张 · 5 分钟后撤回".into(),
            leave_on: true,
            verify_on: true,
            verify_detail: "回验证码 · 5 分钟内完成 · 超时移出群聊".into(),
            approve_on: true,
            approve_detail: "开启 · 关键词 2 个".into(),
            pending: vec![
                PendingView {
                    user_id: "10001".into(),
                    name: "等待验证的新人".into(),
                    started: true,
                    joined_at: 1_799_999_000,
                    remaining_secs: 185,
                },
                PendingView {
                    user_id: "10002".into(),
                    name: "刚进群还没发欢迎的人".into(),
                    started: false,
                    joined_at: 1_799_999_500,
                    remaining_secs: 300,
                },
            ],
            archived: 12,
        }
    }

    fn sample_records(staff: bool) -> RecordsCard<'static> {
        RecordsCard {
            group_name: "知微测试群 · 入群欢迎与验证",
            group: "123456789",
            stamp: "12-31 20:00",
            page: 1,
            pages: 2,
            total: 37,
            per: 20,
            record_days: 7,
            staff,
            rows: (1..=6)
                .map(|i| RecordView {
                    no: i,
                    name: format!("未通过验证的成员{i}号·超长昵称排版校验"),
                    user_id: format!("{}", 20000 + i * 7919),
                    reason: if i % 2 == 0 {
                        "timeout".into()
                    } else {
                        "attempts".into()
                    },
                    failed_at: 1_800_000_000 - i as i64 * 3600,
                    attempts: 3,
                    can_review: i % 3 == 0,
                })
                .collect(),
        }
    }

    fn sample_plan() -> ReviewPlanCard<'static> {
        ReviewPlanCard {
            group_name: "知微测试群 · 入群欢迎与验证",
            group: "123456789",
            stamp: "12-31 20:00",
            targets: &[],
            skipped: &[],
            review_hours: 24,
        }
    }

    #[test]
    fn all_cards_pass_layout_audit_day_and_night() {
        let status = sample_status();
        let records = sample_records(true);
        let records_plain = sample_records(false);
        let empty_records = RecordsCard {
            rows: Vec::new(),
            total: 0,
            ..sample_records(false)
        };
        let targets = vec![
            PlanTargetView {
                no: 3,
                name: "待复核移出的成员甲".into(),
                user_id: "30001".into(),
            },
            PlanTargetView {
                no: 8,
                name: "待复核移出的成员乙·超长名字测试测试测试".into(),
                user_id: "30002".into(),
            },
        ];
        let skipped = vec![
            "#4 某甲：观察期未满".to_string(),
            "#5 某乙：留档后已有发言".to_string(),
        ];
        let plan = ReviewPlanCard {
            targets: &targets,
            skipped: &skipped,
            ..sample_plan()
        };
        for dark in [false, true] {
            let pages = [
                ("status", layout_status(&status, dark).unwrap()),
                ("records", layout_records(&records, dark).unwrap()),
                (
                    "records-plain",
                    layout_records(&records_plain, dark).unwrap(),
                ),
                (
                    "records-empty",
                    layout_records(&empty_records, dark).unwrap(),
                ),
                ("plan", layout_review_plan(&plan, dark).unwrap()),
            ];
            for (name, page) in pages {
                let v = audit_page(&page);
                assert!(v.is_empty(), "dark={dark} {name}: {v:?}");
                let html = page_mirror_html(&page, dark);
                assert_eq!(html.matches("brand-name").count(), 1, "{name}");
                assert!(html.contains("入群欢迎"));
                assert!(!html.contains("<script"));
            }
        }
    }

    #[test]
    fn write_preview_fixtures_when_requested() {
        let Ok(dir) = std::env::var("WELCOME_CARD_PREVIEW_DIR") else {
            return;
        };
        let out = std::path::PathBuf::from(&dir);
        let _ = std::fs::create_dir_all(&out);
        let targets = vec![
            PlanTargetView {
                no: 3,
                name: "待复核移出的成员甲".into(),
                user_id: "30001".into(),
            },
            PlanTargetView {
                no: 8,
                name: "待复核移出的成员乙".into(),
                user_id: "30002".into(),
            },
        ];
        let skipped = vec!["#4 某甲：观察期未满".to_string()];
        for dark in [false, true] {
            let theme = if dark { "dark" } else { "light" };
            let status = sample_status();
            let records = sample_records(true);
            let plan = ReviewPlanCard {
                targets: &targets,
                skipped: &skipped,
                ..sample_plan()
            };
            let pages = [
                ("status", layout_status(&status, dark).unwrap()),
                ("records", layout_records(&records, dark).unwrap()),
                ("plan", layout_review_plan(&plan, dark).unwrap()),
            ];
            for (name, page) in pages {
                let stem = format!("{name}-{theme}");
                let scale = page_scale(&page);
                let png = render_page_png(&page, scale).unwrap();
                std::fs::write(out.join(format!("{stem}.png")), &png).unwrap();
                std::fs::write(
                    out.join(format!("{stem}.html")),
                    page_mirror_html(&page, dark),
                )
                .unwrap();
            }
        }
    }
}
