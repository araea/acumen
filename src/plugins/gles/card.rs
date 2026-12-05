//! 交班卡：把每日序号排成一张可存档的图。
//!
//! 版式只摆位置，色值、字阶、圆角、间距全部取 `render::web::DESIGN_SYSTEM`
//! 的 M3E 令牌；本文件没有一处色值字面量。

use super::{
    ledger_view::{CATEGORIES, local, quantity},
    sequence::Sheet,
    shift_report::{Report, Totals},
};
use crate::render::web::{self, Shot, esc};
use chrono::{DateTime, Datelike, Utc};

const WIDTH: u32 = 680;
const CSS: &str = include_str!("../../../res/cards/gles.css");

/// 渲染成 base64 PNG。失败由调用方退回完整文本。
pub(super) async fn render(report: &Report, browser: Option<&str>) -> anyhow::Result<String> {
    web::shoot(
        Shot::new(&html(report), WIDTH)
            .scale(2.0)
            .max_height(24_000.0)
            .browser(browser),
    )
    .await
}

fn clock(at: DateTime<Utc>) -> String {
    at.with_timezone(&local())
        .format("%m-%d %H:%M")
        .to_string()
}

fn weekday(at: DateTime<Utc>) -> &'static str {
    match at.with_timezone(&local()).weekday() {
        chrono::Weekday::Mon => "周一",
        chrono::Weekday::Tue => "周二",
        chrono::Weekday::Wed => "周三",
        chrono::Weekday::Thu => "周四",
        chrono::Weekday::Fri => "周五",
        chrono::Weekday::Sat => "周六",
        chrono::Weekday::Sun => "周日",
    }
}

fn html(report: &Report) -> String {
    let mut body = String::new();
    let (tone, status) = if report.checked {
        ("on", "班次截点后已有成功同步")
    } else {
        ("pending", "同步未完成或数据滞后")
    };
    body.push_str(&format!(
        r#"<header class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>GLES 仓库<span class="md-kicker-en">SORTING · SHIFT</span></div><span class="md-stamp">{}</span></header>"#,
        esc(&clock(report.generated))
    ));
    body.push_str(&format!(
        r#"<div class="gk-title"><h1 class="md-title md-type-headline-large md-balance">交班摘要</h1><span class="md-badge md-badge-{tone}"><i></i>{status}</span></div>"#
    ));
    body.push_str(&format!(
        r#"<p class="md-subtitle md-type-title-small gk-window">上海时间 {} — {}</p>"#,
        esc(&clock(report.window.start)),
        esc(&clock(report.window.end))
    ));

    body.push_str(r#"<div class="md-tiles gk-tiles">"#);
    for (value, label) in [
        (report.created.docs.len(), "出单 · 去重"),
        (report.created.pending.len(), "待确认排序"),
        (report.sorted.docs.len(), "实际排序"),
        (report.shipped.docs.len(), "仓库出库"),
    ] {
        body.push_str(&format!(
            r#"<div class="md-tile tile-plain"><b>{value}</b><span>{}</span></div>"#,
            esc(label)
        ));
    }
    body.push_str("</div>");

    body.push_str(&format!(
        r#"<aside class="gk-sync gk-sync-{tone}"><p><b>最后成功同步</b><span>{}</span></p><p>{status}</p>{}{}</aside>"#,
        esc(&report.success.map_or_else(|| "未提供".into(), clock)),
        if report.skipped > 0 {
            format!(
                "<p>最近成功轮次有 {} 条缺 ID 或冲突，未入账。</p>",
                report.skipped
            )
        } else {
            String::new()
        },
        if report.undated > 0 || report.undated_ship > 0 {
            format!(
                "<p>另有创建时间未提供 {} 单、已出库但核实时间未提供 {} 单；未分入本班。</p>",
                report.undated, report.undated_ship
            )
        } else {
            String::new()
        }
    ));

    body.push_str(&format!(
        r#"<div class="md-section gk-created-head"><h2 class="md-title md-type-title-medium">出单</h2><span class="md-count">{} 单 · {} 序</span></div>"#,
        report.created.docs.len(),
        report.sequences()
    ));
    if report.days.is_empty() {
        body.push_str(r#"<p class="gk-empty">本班台账暂无记录，不代表零单。</p>"#);
    }
    for day in &report.days {
        body.push_str(&format!(
            r#"<section class="gk-day"><div class="md-section gk-day-head"><h2 class="md-title md-type-title-medium">{} <span class="gk-week">{}</span></h2><span class="md-count">{} 单 · {} 序</span></div>"#,
            esc(&day.date.format("%m月%d日").to_string()),
            weekday(
                day.date
                    .and_hms_opt(12, 0, 0)
                    .unwrap()
                    .and_local_timezone(local())
                    .single()
                    .unwrap()
                    .to_utc()
            ),
            day.docs,
            day.sequences
        ));
        for supplier in &day.suppliers {
            body.push_str(&format!(
                r#"<div class="gk-supplier"><div class="gk-supplier-head"><h3>{}</h3><span>{} 单</span></div>"#,
                esc(&supplier.name),
                supplier.docs
            ));
            for category in &supplier.categories {
                body.push_str(&format!(
                    r#"<div class="gk-cat"><div class="gk-cat-head"><h4>{}</h4>{}{}<span class="gk-cat-meta">{} 单 · {} 序</span></div><ol class="gk-seqs">"#,
                    esc(category.label),
                    if category.expected > 1 {
                        format!(
                            r#"<span class="gk-per">每序 {} 张</span>"#,
                            category.expected
                        )
                    } else {
                        r#"<span class="gk-per">每序 1 张</span>"#.to_string()
                    },
                    if category.directions.is_empty() {
                        String::new()
                    } else {
                        format!(
                            r#"<span class="gk-dirs">{}</span>"#,
                            category
                                .directions
                                .iter()
                                .map(|dir| format!(r"<i>{}</i>", esc(dir)))
                                .collect::<String>()
                        )
                    },
                    category.docs,
                    category.sequences.len()
                ));
                for sequence in &category.sequences {
                    body.push_str(&format!(
                        r#"<li class="gk-seq"><div class="gk-seq-head"><span class="gk-seq-no">第 {} 序</span><time>{}</time><span class="gk-seq-count{partial}">{}/{} 张</span></div><ul class="gk-sheets">"#,
                        sequence.no,
                        esc(&sequence.at.with_timezone(&local()).format("%H:%M").to_string()),
                        sequence.sheets.len(),
                        sequence.expected,
                        partial = if sequence.sheets.len() < sequence.expected {
                            " gk-partial"
                        } else {
                            ""
                        },
                    ));
                    for sheet in &sequence.sheets {
                        body.push_str(&sheet_html(sheet));
                    }
                    body.push_str("</ul></li>");
                }
                body.push_str("</ol></div>");
            }
            body.push_str("</div>");
        }
        body.push_str("</section>");
    }

    body.push_str(&totals_html(
        &report.sorted,
        "实际排序",
        "按确认时间；跨类单可在多类出现，同分类去重。",
    ));
    body.push_str(&totals_html(
        &report.shipped,
        "仓库出库",
        "按列表首次核实为已出库的时间，不是实际出库时间。",
    ));

    body.push_str(r#"<footer class="md-foot"><p>序号按上海时间零点重置，每个供应商、每个零件分类各自从 1 开始；一序的张数按纸本方向数（门下 4 张，轮眉前段·后／轮眉后段各 2 张，轮眉前段·前 2 张，雾灯单张）。</p><p>仅统计台账已记录；源站是待出库列表，不代表全量历史。未采到的单不当作零单，「班外」表示该张落在本班窗口之外，仍属当天同一序。</p></footer>"#);

    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:">
<style>{SYSTEM}{CSS}</style></head>
<body class="scheme-shift md-text"><div class="shot"><div class="card md-card gk-card">{body}</div></div></body></html>"#,
        SYSTEM = web::DESIGN_SYSTEM,
    )
}

fn sheet_html(sheet: &Sheet) -> String {
    let main = sheet
        .doc_no
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&sheet.label);
    let sub = if sheet.doc_no.is_some() {
        sheet
            .kanban
            .as_deref()
            .map(|kanban| format!(r#"<span class="gk-sheet-sub">看板 {}</span>"#, esc(kanban)))
            .unwrap_or_default()
    } else {
        String::new()
    };
    format!(
        r#"<li class="gk-sheet{}"><span class="gk-sheet-main">{}</span>{}{}{}</li>"#,
        if sheet.shown { "" } else { " gk-away" },
        esc(main),
        sub,
        if sheet.shown {
            String::new()
        } else {
            r#"<span class="gk-away-tag">班外</span>"#.to_string()
        },
        if sheet.confirmed {
            String::new()
        } else {
            r#"<span class="gk-sheet-tag">待确认</span>"#.to_string()
        }
    )
}

fn totals_html(totals: &Totals, heading: &str, note: &str) -> String {
    let mut out = format!(
        r#"<section class="gk-total"><div class="md-section"><h2 class="md-title md-type-title-medium">{heading}</h2><span class="md-count">{} 单</span></div>"#,
        totals.docs.len()
    );
    if totals.docs.is_empty() {
        out.push_str(r#"<p class="gk-empty">台账暂无记录，不代表零单。</p>"#);
    } else {
        out.push_str(r#"<ul class="gk-sum-list">"#);
        for (id, label) in CATEGORIES {
            let Some(group) = totals.groups.get(id) else {
                continue;
            };
            let units = group
                .units
                .iter()
                .map(|(unit, n)| format!("{} {}", quantity(*n), unit))
                .collect::<Vec<_>>()
                .join("、");
            let units = if units.is_empty() {
                "数量未提供".to_string()
            } else if group.missing {
                format!("{units}（部分数量或单位未提供）")
            } else {
                units
            };
            out.push_str(&format!(
                r#"<li><span class="gk-sum-name">{}</span><b>{} 单</b><span class="gk-sum-units">{}</span></li>"#,
                esc(label),
                group.docs.len(),
                esc(&units)
            ));
        }
        out.push_str("</ul>");
    }
    out.push_str(&format!(r#"<p class="gk-note">{}</p></section>"#, esc(note)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::gles::shift_report::{Window, snapshot};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use sea_orm::{ConnectionTrait, Database};

    #[tokio::test]
    #[ignore = "需要本机 Chromium；只用于人工看成图"]
    async fn renders_the_shift_card_for_visual_review() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        db.execute_unprepared(include_str!("../../../ledger/schema.sql"))
            .await
            .unwrap();
        let mut docs = String::new();
        let mut lines = String::new();
        let mut id = 0;
        let mut add = |supplier: &str, at: &str, doc_no: &str, states: &[&str]| {
            for (i, state) in states.iter().enumerate() {
                id += 1;
                let confirmed = (i % 2 == 0) || *state == "door";
                docs.push_str(&format!(
                    "({id},'warehouse','k{id}','{doc_no}-{i}','KB2026112{id:04}','{supplier}','SOG','{at}','{at}','pending',{},{}),",
                    if confirmed { "'2026-11-23T20:00:00Z'" } else { "NULL" },
                    if confirmed { "'demo'" } else { "NULL" },
                ));
                lines.push_str(&format!(
                    "({id},'{i}','manual','C{id}',NULL,'1.2','件','{state}'),"
                ));
            }
        };
        add("物产", "2026-11-23T15:30:00Z", "D-231", &["door"; 4]);
        add("物产", "2026-11-23T16:05:00Z", "D-001", &["door"; 4]);
        add("物产", "2026-11-23T16:20:00Z", "D-005", &["door"; 4]);
        add("物产", "2026-11-23T16:30:00Z", "D-101", &["rear-front"; 2]);
        add("物产", "2026-11-23T16:40:00Z", "D-201", &["rear-rear"; 2]);
        add("物产", "2026-11-23T16:50:00Z", "D-301", &["front-front"; 2]);
        add("乔路铭", "2026-11-23T17:00:00Z", "Q-001", &["door"; 4]);
        add("美辰", "2026-11-23T17:10:00Z", "M-001", &["fog"]);
        docs.pop();
        lines.pop();
        db.execute_unprepared(&format!(
            "INSERT INTO docs(id,source,source_key,doc_no,kanban,supplier,kind,created_at,first_seen_at,warehouse_state,confirmed_at,confirmed_by) VALUES {docs}; \
             INSERT INTO lines(doc_id,line_id,source,code,name,qty,unit,category_override) VALUES {lines}; \
             UPDATE sync SET through='2026-11-23T23:00:00Z',success_at='2026-11-23T23:00:20Z',issue=NULL,skipped=2 WHERE id=1;"
        ))
        .await
        .unwrap();
        let report = snapshot(
            &db,
            Window {
                start: "2026-11-23T11:00:00Z".parse().unwrap(),
                end: "2026-11-23T23:00:00Z".parse().unwrap(),
            },
            Some(true),
        )
        .await
        .unwrap();
        let png = render(&report, None).await.unwrap();
        let bytes = STANDARD.decode(&png).unwrap();
        let out = std::env::var("HOME").unwrap() + "/gles-shift.png";
        std::fs::write(out, bytes).unwrap();
        assert!(!png.is_empty());
        // Chromium 的全局实例会挂住测试进程；这是人工出图的辅助用例，写完就退。
        std::process::exit(0);
    }

    #[test]
    fn card_keeps_sequence_numbers_doc_numbers_and_partial_marks() {
        use crate::plugins::gles::sequence::{Category, Day, Sequence, Sheet, Supplier};
        use crate::plugins::gles::shift_report::{Totals, Window};
        let at = "2026-11-24T16:05:00Z".parse().unwrap();
        let report = Report {
            window: Window {
                start: "2026-11-23T11:00:00Z".parse().unwrap(),
                end: "2026-11-23T23:00:00Z".parse().unwrap(),
            },
            days: vec![Day {
                date: "2026-11-24".parse().unwrap(),
                docs: 2,
                sequences: 1,
                suppliers: vec![Supplier {
                    name: "物产".into(),
                    docs: 2,
                    categories: vec![Category {
                        label: "门下装饰板",
                        directions: super::super::sequence::directions("door"),
                        expected: 4,
                        docs: 2,
                        sequences: vec![Sequence {
                            no: 7,
                            at,
                            expected: 4,
                            sheets: vec![
                                Sheet {
                                    doc: 1,
                                    label: "D-001<&>".into(),
                                    doc_no: Some("D-001<&>".into()),
                                    kanban: Some("KB1".into()),
                                    at,
                                    shown: true,
                                    confirmed: false,
                                },
                                Sheet {
                                    doc: 2,
                                    label: "D-002".into(),
                                    doc_no: Some("D-002".into()),
                                    kanban: None,
                                    at,
                                    shown: false,
                                    confirmed: true,
                                },
                            ],
                        }],
                    }],
                }],
            }],
            created: Totals::default(),
            sorted: Totals::default(),
            shipped: Totals::default(),
            success: None,
            checked: false,
            skipped: 0,
            undated: 0,
            undated_ship: 0,
            generated: at,
        };
        let html = html(&report);
        assert!(html.contains("第 7 序"));
        assert!(html.contains("每序 4 张"));
        assert!(html.contains("D-001&lt;&amp;&gt;"));
        assert!(html.contains("KB1"));
        assert!(html.contains("2/4 张"));
        assert!(html.contains("gk-partial"));
        assert!(html.contains("班外"));
        assert!(html.contains("待确认"));
        assert!(html.contains("数据滞后"));
    }
}
