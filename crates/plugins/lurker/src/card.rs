//! 知微 · 群务刊本 2030「潜水清理名录」原生直绘。
//!
//! 沿用 `acumen_cards::folio`（晨纸/夜墨、翡翠信号、朱砂印、右下微切角、宋体刊头），
//! 把「群务处理」做成可核对的**治理簿册**：
//! - 顶栏品牌锁定位 + 语境标签「潜水清理」+ 页序/时间胶囊；
//! - 宋体群名 Hero + 口径副题 + 单容器四格仪表带（全群/名单/待观察/口径）；
//! - 分节卷号（朱砂 01）+ 名录行（序号 · 首字名章 · 姓名/元信息/标签 · 时长读数）；
//! - 提示块（记录说明 / 下一步）+ 来源 strip 页脚 + 朱砂印「微」。
//! 不启动浏览器、不依赖宿主 screenshot 服务；每页出图前跑排版审计。

#![allow(clippy::too_many_arguments)]

use acumen_cards::folio::kit::{
    FolioShell, GaugeStat, LedgerRow, LedgerTag, TextStyle, callout, empty_state, ledger_rows,
    ledger_seed,
};
use acumen_cards::folio::mirror::{MirrorOpts, page_html};
use acumen_cards::folio::paint::Page;
use acumen_cards::folio::text::{Align, StyledSpan};
use acumen_cards::folio::tokens::{self as tok, Palette, Rgba, Role, Theme, ToneRole, fs};
use acumen_cards::folio::{audit_page, fonts, render_png};
use acumen_sdk::PluginContext;

use crate::core::{self, Config, DAY, Entry, Scan};

/// 设计系统版本（缓存/验收签名）。
#[allow(dead_code)]
pub const DESIGN_VERSION: &str = "lurker-folio-2030.1";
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

fn day_text(at: i64) -> String {
    use chrono::TimeZone;
    chrono::FixedOffset::east_opt(8 * 3600)
        .unwrap()
        .timestamp_opt(at, 0)
        .single()
        .map(|t| t.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn initial_of(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "?".into())
}

fn part_title(e: &Entry, now: i64) -> String {
    match e.kind.as_str() {
        "quiet" => "说得太少".into(),
        "unsure" => "待观察（记录不全，不编号）".into(),
        "never" => "进群后没说过话".into(),
        _ => {
            let days = ((now - e.since) / DAY).max(0);
            if days >= 365 {
                "一年以上没说话"
            } else if days >= 180 {
                "半年以上没说话"
            } else if days >= 90 {
                "三个月以上没说话"
            } else if days >= 60 {
                "两个月以上没说话"
            } else if days >= 30 {
                "一个月以上没说话"
            } else if days >= 14 {
                "两周以上没说话"
            } else if days >= 7 {
                "一周以上没说话"
            } else {
                "不到一周没说话"
            }
            .into()
        }
    }
}

fn section_icon(title: &str) -> &'static str {
    if title.contains("没说") && title.contains("进群") {
        "clock"
    } else if title.contains("太少") {
        "chat"
    } else if title.contains("待观察") {
        "search"
    } else {
        "clock"
    }
}

fn spans(pal: Palette, text: &str, size: f32, weight: u16, color: Rgba) -> Vec<StyledSpan> {
    let _ = pal;
    vec![StyledSpan::new(
        text.to_string(),
        Role::Sans,
        size,
        weight,
        color,
    )]
}

fn row_for(e: &Entry, scan: &Scan) -> LedgerRow {
    let now = scan.at;
    let name = if e.name.trim().is_empty() {
        e.id.clone()
    } else {
        e.name.clone()
    };
    let mut meta_bits = Vec::new();
    if !e.nick.trim().is_empty() && e.nick != e.name {
        meta_bits.push(e.nick.trim().to_string());
    }
    if !e.id.trim().is_empty() {
        meta_bits.push(e.id.trim().to_string());
    }
    if e.level > 0 {
        meta_bits.push(format!("LV{}", e.level));
    }
    if !e.title.trim().is_empty() {
        meta_bits.push(format!("「{}」", e.title.trim()));
    }
    if e.joined > 0 {
        meta_bits.push(format!("{} 进群", day_text(e.joined)));
    }
    let days = ((now - e.since) / DAY).max(0);
    let (big, unit, right_sub) = match e.kind.as_str() {
        "never" => (
            format!("{days}"),
            "天".to_string(),
            "进群后未发言".to_string(),
        ),
        "quiet" => (
            format!("{}", e.said),
            "句".to_string(),
            format!("{} 天窗口", scan.days),
        ),
        "unsure" => (
            format!("{days}+"),
            "天".to_string(),
            if e.last > 0 {
                format!("见过 {}", day_text(e.last))
            } else {
                "无发言记录".to_string()
            },
        ),
        _ => (
            format!("{days}"),
            "天".to_string(),
            if e.last > 0 {
                format!("最后 {}", day_text(e.last))
            } else {
                "无发言记录".to_string()
            },
        ),
    };
    let mut tags = Vec::new();
    if e.verify_failed > 0 {
        tags.push(LedgerTag {
            text: "验证未通过".into(),
            tone: ToneRole::Warn,
        });
    }
    if e.warned > 0 {
        tags.push(LedgerTag {
            text: "提醒过".into(),
            tone: ToneRole::Info,
        });
    }
    if e.kind == "unsure" {
        tags.push(LedgerTag {
            text: "记录不全".into(),
            tone: ToneRole::Neutral,
        });
    }
    LedgerRow {
        index: if e.no > 0 {
            format!("{:02}", e.no)
        } else {
            "—".into()
        },
        initial: initial_of(&name),
        seed: ledger_seed(&e.id),
        name,
        meta: meta_bits.join(" · "),
        big,
        unit,
        right_sub,
        tags,
        dim: e.no == 0,
    }
}

fn protected_summary(scan: &Scan) -> String {
    let mut parts: Vec<String> = scan
        .protected
        .iter()
        .map(|(label, n)| format!("{} {n}", label))
        .collect();
    if scan.newcomers > 0 {
        parts.push(format!(
            "进群不满 {} 天的新人 {}",
            scan.days, scan.newcomers
        ));
    }
    parts.join(" · ")
}

fn page_subtitle(scan: &Scan, page_idx: usize) -> String {
    if page_idx == 0 {
        let mut s = format!(
            "全群 {} 人 · 口径「{}」· 名单 {} 人",
            scan.total,
            scan.rule_text,
            scan.entries.len()
        );
        if !scan.unsure.is_empty() {
            s.push_str(&format!(" · 待观察 {} 人", scan.unsure.len()));
        }
        s.push_str(&format!(" · {} · 群 {}", stamp(scan.at), scan.group));
        s
    } else {
        format!("{} · 群 {}", stamp(scan.at), scan.group)
    }
}

/// 把一份扫描结果排成 1..N 页名录刊本（每页不超过 rows_per 行）。
pub fn layout_scan_pages(
    scan: &Scan,
    prefix: &str,
    rows_per: u32,
    dark: bool,
) -> Result<Vec<Page>, String> {
    layout_scan_pages_display(scan, prefix, rows_per, dark, Role::Serif)
}

/// 指定展示字族的排版权重（设计对比：宋体刊本 / 无衬线 / 等宽标签）。
pub fn layout_scan_pages_display(
    scan: &Scan,
    prefix: &str,
    rows_per: u32,
    dark: bool,
    display: Role,
) -> Result<Vec<Page>, String> {
    let book = fonts()?;
    let pal = Theme::by(dark).pal;
    let per = rows_per.clamp(1, 200) as usize;
    // 先按分节归并（保持首次出现顺序与节内顺序），再按行数分页；
    // 这样同一节不会被其他分节穿插成重复卷号。
    let mut grouped: Vec<(String, Vec<Entry>)> = Vec::new();
    let mut push_entry = |title: String, e: &Entry| {
        if let Some((_, list)) = grouped.iter_mut().find(|(t, _)| *t == title) {
            list.push(e.clone());
        } else {
            grouped.push((title, vec![e.clone()]));
        }
    };
    for e in &scan.entries {
        push_entry(part_title(e, scan.at), e);
    }
    for e in &scan.unsure {
        push_entry("待观察（记录不全，不编号）".into(), e);
    }
    let mut all: Vec<(String, Entry)> = Vec::new();
    for (title, list) in grouped {
        for e in list {
            all.push((title.clone(), e));
        }
    }
    let chunks: Vec<Vec<(String, Entry)>> = if all.is_empty() {
        vec![Vec::new()]
    } else {
        all.chunks(per).map(|c| c.to_vec()).collect()
    };
    let total_pages = chunks.len();
    let mut pages = Vec::with_capacity(total_pages);
    for (page_idx, chunk) in chunks.iter().enumerate() {
        let mut sh = FolioShell::new(book, pal, display);
        let page_pill = if total_pages > 1 {
            format!("第 {}/{} 页", page_idx + 1, total_pages)
        } else {
            stamp(scan.at)
        };
        sh.masthead("潜水清理", &page_pill, total_pages > 1);
        let title = if scan.group_name.trim().is_empty() {
            scan.group.as_str()
        } else {
            scan.group_name.as_str()
        };
        sh.hero(title, &page_subtitle(scan, page_idx));

        if page_idx == 0 {
            let protected_total: usize = scan.protected.iter().map(|(_, n)| *n).sum();
            let v_total = scan.total.to_string();
            let v_entries = scan.entries.len().to_string();
            let v_unsure = scan.unsure.len().to_string();
            let v_days = format!("{} 天", scan.days);
            let stats = vec![
                GaugeStat {
                    label: "全群",
                    value: &v_total,
                    mono: false,
                },
                GaugeStat {
                    label: "在册名单",
                    value: &v_entries,
                    mono: false,
                },
                GaugeStat {
                    label: "待观察",
                    value: &v_unsure,
                    mono: false,
                },
                GaugeStat {
                    label: "口径",
                    value: &v_days,
                    mono: true,
                },
            ];
            sh.gauge(&stats, 2);
            let _ = protected_total;
        }

        let is_last = page_idx + 1 == total_pages;
        if chunk.is_empty() && page_idx == 0 {
            sh.y += 14.0;
            let detail = spans(
                pal,
                &format!(
                    "全群 {} 人，按「{}」核对后没有要清理的成员。",
                    scan.total, scan.rule_text
                ),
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
                "没有符合条件的潜水成员",
                &detail,
                2,
            );
        } else {
            // 按连续同标题分节
            let mut idx = 0usize;
            let mut first_section = true;
            while idx < chunk.len() {
                let title = chunk[idx].0.clone();
                let mut end = idx + 1;
                while end < chunk.len() && chunk[end].0 == title {
                    end += 1;
                }
                let group = &chunk[idx..end];
                if !first_section {
                    sh.y += 14.0;
                }
                first_section = false;
                sh.y += 10.0;
                let count = format!("{} 人", group.len());
                sh.section(&title, Some(&count), Some(section_icon(&title)), 2);
                sh.y += 6.0;
                let rows: Vec<LedgerRow> = group.iter().map(|(_, e)| row_for(e, scan)).collect();
                let h = ledger_rows(&mut sh.doc, tok::CONTENT_X, sh.y, tok::CONTENT_W, &rows, 2);
                sh.y += h;
                idx = end;
            }
        }

        if is_last {
            let kept = protected_summary(scan);
            if !kept.is_empty() {
                sh.y += 10.0;
                let st = TextStyle::new(Role::Sans, fs::NOTE_SM, 500, pal.ink_muted);
                let text = format!("不在名单上：{kept}");
                let h = sh.doc.paragraph(
                    acumen_cards::folio::paint::Tag::Section,
                    tok::CONTENT_X,
                    sh.y,
                    tok::CONTENT_W,
                    &[st.to_span(text)],
                    18.5,
                    Align::Left,
                    "kept-note",
                    pal.well_strong,
                    3,
                );
                sh.y += h;
            }
            if let Some(note) = core::source_note(scan) {
                sh.y += 10.0;
                let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.info.fg);
                let h = callout(
                    &mut sh.doc,
                    tok::CONTENT_X,
                    sh.y,
                    tok::CONTENT_W,
                    pal.tone(ToneRole::Info),
                    Some("info"),
                    Some("记录说明"),
                    &[st.to_span(note)],
                    3,
                );
                sh.y += h;
            }
            if chunk.is_empty() && page_idx == 0 {
                if !scan.can_kick {
                    sh.y += 10.0;
                    let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.warn.fg);
                    let h =
                        callout(
                            &mut sh.doc,
                            tok::CONTENT_X,
                            sh.y,
                            tok::CONTENT_W,
                            pal.tone(ToneRole::Warn),
                            Some("warn"),
                            Some("只能查看"),
                            &[st.to_span(
                                "机器人在本群不是管理员，只能看名单，移不出人。".to_string(),
                            )],
                            3,
                        );
                    sh.y += h;
                }
            } else if !scan.can_kick {
                sh.y += 10.0;
                let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.warn.fg);
                let h = callout(
                    &mut sh.doc,
                    tok::CONTENT_X,
                    sh.y,
                    tok::CONTENT_W,
                    pal.tone(ToneRole::Warn),
                    Some("warn"),
                    Some("只能查看"),
                    &[st.to_span("机器人在本群不是管理员，只能看名单，移不出人。".to_string())],
                    3,
                );
                sh.y += h;
            } else {
                sh.y += 10.0;
                let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.success.fg);
                let body = format!(
                    "发「{p}潜水 踢 1-{n}」先看移出计划，2 分钟内回「{p}潜水 确认」才执行；先提醒可发「{p}潜水 提醒 1-{n}」。移出前会再核一遍，期间冒过泡的自动留下。",
                    p = prefix,
                    n = scan.entries.len()
                );
                let h = callout(
                    &mut sh.doc,
                    tok::CONTENT_X,
                    sh.y,
                    tok::CONTENT_W,
                    pal.tone(ToneRole::Success),
                    Some("shield"),
                    Some("下一步"),
                    &[st.to_span(body)],
                    3,
                );
                sh.y += h;
            }
        }

        let footer_meta = format!("{} · 群 {}", stamp(scan.at), scan.group);
        let footer_hint = if is_last {
            if scan.entries.is_empty() {
                format!("发「{}潜水 天数 N」调整口径后重查", prefix)
            } else {
                "序号 24 小时内有效 · 移出前复核冒泡".to_string()
            }
        } else {
            "接下页 · 序号 24 小时内有效".to_string()
        };
        sh.footer(&footer_meta, &footer_hint, 5);
        pages.push(sh.finish(dark, CARD_MAX_HEIGHT)?);
    }
    Ok(pages)
}

// ===================== 移出计划卡 =====================

pub struct PlanTargetView {
    pub no: u32,
    pub name: String,
    pub id: String,
}

pub struct PlanCard<'a> {
    pub group_name: &'a str,
    pub group: &'a str,
    pub stamp: &'a str,
    pub prefix: &'a str,
    pub targets: &'a [PlanTargetView],
    pub total: usize,
    pub permanent: bool,
}

pub fn layout_plan_card(card: &PlanCard<'_>, dark: bool) -> Result<Page, String> {
    let book = fonts()?;
    let pal = Theme::by(dark).pal;
    let mut sh = FolioShell::new(book, pal, Role::Serif);
    sh.masthead("潜水清理", "待确认", true);
    let title = if card.group_name.trim().is_empty() {
        card.group
    } else {
        card.group_name
    };
    sh.hero(title, "移出计划 · 2 分钟内确认，执行前逐人复核是否冒泡");

    let count = card.targets.len();
    let pct = if card.total > 0 {
        ((count as f64 * 100.0 / card.total as f64).round()) as i64
    } else {
        0
    };
    let v_count = count.to_string();
    let v_total = card.total.to_string();
    let v_pct = format!("{pct}%");
    let stats = vec![
        GaugeStat {
            label: "计划移出",
            value: &v_count,
            mono: false,
        },
        GaugeStat {
            label: "全群人数",
            value: &v_total,
            mono: false,
        },
        GaugeStat {
            label: "占全群比例",
            value: &v_pct,
            mono: true,
        },
        GaugeStat {
            label: "确认有效期",
            value: "2 分钟",
            mono: true,
        },
    ];
    sh.gauge(&stats, 2);

    sh.y += 14.0;
    let cnt_label = format!("{} 人", count);
    sh.section("待移出名单", Some(&cnt_label), Some("shield"), 2);
    sh.y += 6.0;
    let rows: Vec<LedgerRow> = card
        .targets
        .iter()
        .map(|t| {
            let name = if t.name.trim().is_empty() {
                t.id.clone()
            } else {
                t.name.clone()
            };
            let mut tags = Vec::new();
            if card.permanent {
                tags.push(LedgerTag {
                    text: "禁止再次加群".into(),
                    tone: ToneRole::Danger,
                });
            }
            LedgerRow {
                index: format!("{:02}", t.no),
                initial: initial_of(&name),
                seed: ledger_seed(&t.id),
                name,
                meta: t.id.clone(),
                big: "移出".into(),
                unit: String::new(),
                right_sub: "冒泡自动留下".into(),
                tags,
                dim: false,
            }
        })
        .collect();
    sh.y += ledger_rows(&mut sh.doc, tok::CONTENT_X, sh.y, tok::CONTENT_W, &rows, 2);

    if count * 2 > card.total && card.total > 0 {
        sh.y += 12.0;
        let body = format!(
            "本次计划移出 {} 人，超过全群 {} 人的一半。确认前请再看一眼名单，避免误伤。",
            count, card.total
        );
        let st = TextStyle::new(Role::Sans, fs::NOTE, 450, pal.warn.fg);
        sh.y += callout(
            &mut sh.doc,
            tok::CONTENT_X,
            sh.y,
            tok::CONTENT_W,
            pal.tone(ToneRole::Warn),
            Some("warn"),
            Some("范围提醒"),
            &[st.to_span(body)],
            3,
        );
    }

    sh.y += 12.0;
    let body = format!(
        "2 分钟内发「{}潜水 确认」执行，或发「{}潜水 取消」放弃。有人刚冒泡会自动留下；超过 8 人转后台分批，可暂停、继续或取消。{}",
        card.prefix,
        card.prefix,
        if card.permanent {
            "本次移出后禁止他们再次申请加群。"
        } else {
            ""
        }
    );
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
    let hint = format!(
        "回复「{}潜水 确认」执行 · 「{}潜水 取消」放弃",
        card.prefix, card.prefix
    );
    sh.footer(&meta, &hint, 5);
    sh.finish(dark, CARD_MAX_HEIGHT)
}

pub async fn send_plan_card(
    ctx: &PluginContext,
    scan: &Scan,
    targets: &[core::Target],
    prefix: &str,
    login_id: &str,
    platform: &str,
    reply_to: Option<&str>,
    permanent: bool,
) -> bool {
    let group_name = if scan.group_name.trim().is_empty() {
        scan.group.clone()
    } else {
        scan.group_name.clone()
    };
    let views: Vec<PlanTargetView> = targets
        .iter()
        .map(|t| PlanTargetView {
            no: t.no,
            name: t.name.clone(),
            id: t.id.clone(),
        })
        .collect();
    let card = PlanCard {
        group_name: &group_name,
        group: &scan.group,
        stamp: &stamp(core::now_secs()),
        prefix,
        targets: &views,
        total: scan.total,
        permanent,
    };
    let dark = is_night();
    let page = match layout_plan_card(&card, dark) {
        Ok(p) => p,
        Err(e) => {
            ctx.log("warn", &format!("lurker plan card layout failed: {e}"));
            return false;
        }
    };
    let violations = audit_page(&page);
    if !violations.is_empty() {
        ctx.log(
            "warn",
            &format!(
                "lurker plan card audit: {} violation(s), first={:?}",
                violations.len(),
                violations[0]
            ),
        );
        return false;
    }
    let target = match acumen_sdk::Target::group(platform, &scan.group) {
        Ok(t) => t.with_login(login_id),
        Err(_) => return false,
    };
    let scale = page_scale(&page);
    let png = match render_page_png(&page, scale) {
        Ok(p) => p,
        Err(_) => return false,
    };
    let rel = format!(
        "out/cards/lurker-plan-{}-{}.png",
        scan.group,
        unique_stamp()
    );
    if write_png(ctx, &rel, &png).is_err() {
        return false;
    }
    let op = format!("lurker-plan:{}:{}", scan.group, unique_stamp());
    let res = ctx
        .send_file_explicit(
            &target,
            &rel,
            &format!("lurker-plan-{}.png", scan.group),
            "image/png",
            true,
            reply_to,
            &op,
        )
        .await;
    let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    res.is_ok()
}

pub fn page_scale(page: &Page) -> f64 {
    let est_h = (page.height as f64).max(400.0);
    let max_s = (PIXEL_BUDGET / (tok::CARD_WIDTH as f64 * est_h)).sqrt();
    // 名录卡默认 2×（960px 宽）：群聊长图清晰且体积可控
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
            kicker_en: "LURKER",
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

pub fn should_render_cards(cfg: &Config) -> bool {
    cfg.list.image && cfg.list.rows_per_image >= 10
}

/// 出图并逐页发送到群；返回成功发送的页数，失败返回错误由调用方回退纯文本。
pub async fn send_scan_cards(
    ctx: &PluginContext,
    cfg: &Config,
    scan: &Scan,
    prefix: &str,
    login_id: &str,
    platform: &str,
) -> Result<usize, String> {
    let dark = is_night();
    let pages = layout_scan_pages(scan, prefix, cfg.list.rows_per_image, dark)?;
    let target = acumen_sdk::Target::group(platform, &scan.group)
        .map_err(|e| e)?
        .with_login(login_id);
    let mut sent = 0usize;
    for (i, page) in pages.iter().enumerate() {
        let violations = audit_page(page);
        if !violations.is_empty() {
            ctx.log(
                "warn",
                &format!(
                    "lurker card layout audit: {} violation(s), first={:?}",
                    violations.len(),
                    violations[0]
                ),
            );
            return Err(format!("排版审计未通过：{:?}", violations[0].rule));
        }
        let scale = page_scale(page);
        let png = render_page_png(page, scale)?;
        let rel = format!(
            "out/cards/lurker-{}-{}-{}-{}.png",
            scan.group,
            scan.at,
            i,
            unique_stamp()
        );
        write_png(ctx, &rel, &png)?;
        let name = format!("lurker-{}-{}.png", scan.group, i + 1);
        let op = format!("lurker-card:{}:{}:{}", scan.group, scan.at, i);
        let receipt = ctx
            .send_file_explicit(&target, &rel, &name, "image/png", true, None, &op)
            .await;
        let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
        receipt.map_err(|e| format!("发送名单卡片失败：{e}"))?;
        sent += 1;
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(no: u32, name: &str, kind: &str, since_days: i64) -> Entry {
        Entry {
            no,
            id: format!("1{}", 100000 + no as i64 * 7919),
            name: name.to_string(),
            nick: if no % 2 == 0 {
                format!("{name}_nick")
            } else {
                String::new()
            },
            joined: 1_700_000_000,
            last: if kind == "never" { 0 } else { 1_790_000_000 },
            since: 1_800_000_000 - since_days * DAY,
            kind: kind.to_string(),
            said: if kind == "quiet" { 0 } else { 3 },
            level: 12 + no,
            title: if no % 5 == 0 {
                "话痨".into()
            } else {
                String::new()
            },
            warned: if no % 4 == 0 { 1_799_000_000 } else { 0 },
            verify_failed: if no % 7 == 0 { 1_798_000_000 } else { 0 },
            avatar: String::new(),
        }
    }

    fn sample_scan(n: u32) -> Scan {
        let mut entries = Vec::new();
        for i in 1..=n {
            let kind = match i % 5 {
                0 => "never",
                3 => "quiet",
                _ => "silent",
            };
            entries.push(sample_entry(
                i,
                &format!("成员{i}号·很长的名字测试"),
                kind,
                30 + i as i64 * 3,
            ));
        }
        let mut unsure = Vec::new();
        if n > 0 {
            unsure.push(sample_entry(0, "记录不全的某人", "unsure", 10));
        }
        Scan {
            group: "123456789".into(),
            group_name: "知微测试群 · 排版验收".into(),
            at: 1_800_000_000,
            days: 30,
            min_messages: 1,
            newcomer_days: 0,
            rule_text: "30 天没说话".into(),
            total: n as usize + 35,
            entries,
            unsure,
            newcomers: 3,
            protected: vec![("群主与管理员".into(), 2), ("豁免名单".into(), 4)],
            source: "trusted".into(),
            heard_from: 1_760_000_000,
            can_kick: true,
            verification_records: 2,
        }
    }

    #[test]
    fn fixtures_pass_layout_audit_and_pagination() {
        for dark in [false, true] {
            for n in [0u32, 1, 8, 55] {
                let scan = sample_scan(n);
                let pages = layout_scan_pages(&scan, "!", 20, dark).expect("layout");
                assert!(pages.len() >= 1);
                for (i, page) in pages.iter().enumerate() {
                    let v = audit_page(page);
                    assert!(v.is_empty(), "dark={dark} n={n} page={i} violations: {v:?}");
                    let html = page_mirror_html(page, dark);
                    assert_eq!(html.matches("brand-name").count(), 1);
                    assert!(html.contains("潜水清理"));
                    assert!(!html.contains("<script"));
                }
            }
        }
    }

    #[test]
    fn pagination_keeps_every_entry_and_section() {
        let scan = sample_scan(55);
        let pages = layout_scan_pages(&scan, "!", 20, false).unwrap();
        let total_rows: usize = scan.entries.len() + scan.unsure.len();
        assert_eq!(pages.len(), total_rows.div_ceil(20));
        let last = page_mirror_html(pages.last().unwrap(), false);
        assert!(last.contains("下一步"));
        assert!(last.contains("!潜水 踢 1-55"));
    }

    #[test]
    fn plan_card_passes_layout_audit() {
        let targets = vec![
            PlanTargetView {
                no: 1,
                name: "待移出的成员甲·超长名字测试测试测试测试测试".into(),
                id: "10001".into(),
            },
            PlanTargetView {
                no: 15,
                name: "待移出的成员乙".into(),
                id: "10002".into(),
            },
        ];
        for dark in [false, true] {
            let card = PlanCard {
                group_name: "知微测试群 · 排版验收",
                group: "123456789",
                stamp: "12-31 20:00",
                prefix: "!",
                targets: &targets,
                total: 2,
                permanent: true,
            };
            let page = layout_plan_card(&card, dark).unwrap();
            let v = audit_page(&page);
            assert!(v.is_empty(), "dark={dark}: {v:?}");
            let html = page_mirror_html(&page, dark);
            assert_eq!(html.matches("brand-name").count(), 1);
            assert!(html.contains("待确认"));
            assert!(html.contains("禁止再次加群"));
        }
    }

    #[test]
    fn long_unbroken_names_wrap_without_violation() {
        let mut scan = sample_scan(2);
        scan.entries[0].name = "超长名字".repeat(20);
        scan.entries[0].nick = "A".repeat(120);
        scan.entries[0].title = "头衔".repeat(30);
        let pages = layout_scan_pages(&scan, "!", 50, false).unwrap();
        for page in &pages {
            let v = audit_page(page);
            assert!(v.is_empty(), "{v:?}");
        }
    }
    #[test]
    fn write_preview_fixtures_when_requested() {
        let Ok(dir) = std::env::var("LURKER_CARD_PREVIEW_DIR") else {
            return;
        };
        let out = std::path::PathBuf::from(&dir);
        let _ = std::fs::create_dir_all(&out);
        let mut manifest: Vec<serde_json::Value> = Vec::new();
        for (name, n, rows) in [("empty", 0u32, 50u32), ("small", 6, 20), ("full", 46, 20)] {
            let scan = sample_scan(n);
            for dark in [false, true] {
                let theme = if dark { "dark" } else { "light" };
                let pages = layout_scan_pages(&scan, "!", rows, dark).expect("layout");
                for (i, page) in pages.iter().enumerate() {
                    let suffix = if pages.len() > 1 {
                        format!("-p{}", i + 1)
                    } else {
                        String::new()
                    };
                    let stem = format!("{name}-{theme}{suffix}");
                    let scale = page_scale(page);
                    let png =
                        render_page_png(page, scale).unwrap_or_else(|e| panic!("{stem}: {e}"));
                    std::fs::write(out.join(format!("{stem}.png")), &png).unwrap();
                    std::fs::write(
                        out.join(format!("{stem}.html")),
                        page_mirror_html(page, dark),
                    )
                    .unwrap();
                    manifest.push(serde_json::json!({
                        "name": name, "theme": theme, "page": i + 1, "pages": pages.len(),
                        "width": (page.width * scale as f32).round() as u32,
                        "height": (page.height * scale as f32).round() as u32,
                        "logical_height": page.height, "scale": scale,
                        "png": format!("{stem}.png"), "html": format!("{stem}.html"),
                        "png_bytes": png.len(), "audit_violations": audit_page(page).len(),
                        "design_version": DESIGN_VERSION,
                    }));
                }
            }
        }
        std::fs::write(
            out.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn write_variants_when_requested() {
        let Ok(dir) = std::env::var("LURKER_CARD_VARIANTS") else {
            return;
        };
        let out = std::path::PathBuf::from(&dir);
        let _ = std::fs::create_dir_all(&out);
        let scan = sample_scan(6);
        let mut rows = Vec::new();
        for (name, display) in [
            ("serif", Role::Serif),
            ("sans", Role::Sans),
            ("mono", Role::Mono),
        ] {
            let pages = layout_scan_pages_display(&scan, "!", 20, false, display).unwrap();
            let page = &pages[0];
            let scale = page_scale(page);
            let png = render_page_png(page, scale).unwrap();
            std::fs::write(out.join(format!("variant-{name}.png")), &png).unwrap();
            std::fs::write(
                out.join(format!("variant-{name}.html")),
                page_mirror_html(page, false),
            )
            .unwrap();
            rows.push(serde_json::json!({
                "variant": name, "logical_height": page.height, "png_bytes": png.len(),
                "audit_violations": audit_page(page).len(),
            }));
        }
        std::fs::write(
            out.join("variants.json"),
            serde_json::to_string_pretty(&rows).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn bench_render_speed_when_requested() {
        if std::env::var("LURKER_CARD_BENCH").is_err() {
            return;
        }
        let scan = sample_scan(6);
        let pages = layout_scan_pages(&scan, "!", 20, false).unwrap();
        let page = &pages[0];
        let scale = page_scale(page);
        // warm up
        let _ = render_page_png(page, scale).unwrap();
        let n = 20;
        let start = std::time::Instant::now();
        let mut bytes = 0usize;
        for _ in 0..n {
            bytes = render_page_png(page, scale).unwrap().len();
        }
        let mean_ms = start.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let t0 = std::time::Instant::now();
        let layout_ms = {
            let mut total = 0.0;
            for _ in 0..n {
                let s = std::time::Instant::now();
                let _ = layout_scan_pages(&scan, "!", 20, false).unwrap();
                total += s.elapsed().as_secs_f64() * 1000.0;
            }
            total / n as f64
        };
        let _ = t0;
        // 4 线程并行吞吐
        let tp = std::time::Instant::now();
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let scan = scan.clone();
                std::thread::spawn(move || {
                    for _ in 0..6 {
                        let pages = layout_scan_pages(&scan, "!", 20, false).unwrap();
                        let _ = render_page_png(&pages[0], page_scale(&pages[0])).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let parallel_secs = tp.elapsed().as_secs_f64();
        let throughput = 24.0 / parallel_secs;
        println!(
            "LURKER_CARD_BENCH {{\"mean_ms\":{:.2},\"layout_ms\":{:.2},\"png_bytes\":{},\"throughput_per_s\":{:.1},\"logical_height\":{}}}",
            mean_ms, layout_ms, bytes, throughput, page.height
        );
    }
}
