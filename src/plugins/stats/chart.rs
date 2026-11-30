pub mod avatar;
pub mod data_loader;
pub mod medal;
pub mod mine;
pub mod renderer;
pub mod utils;

use crate::event::Context;
use crate::plugins::get_config_or_default;
use crate::plugins::stats::StatsConfig;

use self::avatar::prepare_avatars;
use self::data_loader::{
    BanBoard, BarData, Rank, SeriesData, TextBoard, fetch_ban_bars, fetch_bar_data,
    fetch_interaction_bars, fetch_line_data,
};
use crate::db::interactions;
use self::renderer::{BarUnit, draw_bar_chart, draw_line_chart, draw_message_type_ranking};
use sea_orm::DatabaseConnection;

/// 图表生成不出来的原因。分两类是因为对用户来说这是两件事：
/// 「这段区间没数据」是空态（📭，谁也不怪），其余才是故障（❌）。
#[derive(Debug)]
pub enum ChartError {
    /// 区间内没有任何数据可画。
    NoData,
    /// 真的失败了，附带原因。
    Failed(String),
}

impl std::fmt::Display for ChartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoData => write!(f, "区间内没有数据"),
            Self::Failed(reason) => write!(f, "{reason}"),
        }
    }
}

// 图层内部的失败原因都是人写的句子，一路 `?` 上来即可，不必每处包一层。
impl From<String> for ChartError {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

impl From<&str> for ChartError {
    fn from(reason: &str) -> Self {
        Self::Failed(reason.to_string())
    }
}

/// Guard against plotters panics when font glyphs are missing (e.g. CJK text with Latin-only font).
fn draw_with_font_panic_guard<F>(config: &StatsConfig, f: F) -> Result<String, ChartError>
where
    F: FnOnce() -> Result<String, ChartError>,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(e) => {
            let msg = e
                .downcast_ref::<&str>()
                .map(ToString::to_string)
                .or_else(|| e.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown rendering error".to_string());
            Err(ChartError::Failed(format!(
                "图表渲染失败（当前字体可能不支持中文渲染。font_path='{}', font_family='{}'。请通过 font_path 指定字体文件，或安装并配置 font_family）：{}",
                config.font_path, config.font_family, msg
            )))
        }
    }
}

/// 禁言榜：排被禁言的人（`禁言` 按次数、`禁言时长` 按累计的实际时长、`单次最长禁言` 按最长的一次、`灰条禁言时长` 按灰条所写时长相加），
/// 或排动手的管理员（`管理员禁言`、`管理员禁言时长`、`管理员单次最长禁言`）。
pub fn is_ban_ranking(data_type: &str) -> bool {
    BanBoard::parse(data_type).is_some()
}

/// 互动榜：艾特、被艾特、回复、被回复。
pub fn is_interaction_ranking(data_type: &str) -> bool {
    InteractionBoard::parse(data_type).is_some()
}

/// 文字类榜：按纯文本消息条数或文本字数排。
pub fn is_text_ranking(data_type: &str) -> bool {
    TextBoard::parse(data_type).is_some()
}

/// 榜名里数据类型那一段：禁言时长榜写明「累计」，别名（总时长）也统一成这个写法；
/// 文字类榜把「字数」「纯文本」这类顺口说法统一成「发言字数」「文本消息」；其余原样。
pub fn ranking_name(data_type: &str) -> &str {
    if let Some(board) = TextBoard::parse(data_type) {
        return board.name();
    }
    if let Some(board) = InteractionBoard::parse(data_type) {
        return board.name();
    }
    BanBoard::parse(data_type).map_or(data_type, |board| board.name())
}

#[allow(clippy::too_many_arguments)]
pub async fn generate(
    ctx: &Context,
    is_all_groups: bool,
    data_type: &str,
    chart_type: &str,
    query_group: Option<&str>,
    query_user: Option<&str>,
    sender_id: &str,
    start_time: i64,
    end_time: i64,
    limit: usize,
    title: &str,
) -> Result<String, ChartError> {
    let db = &ctx.db;
    let config: StatsConfig = get_config_or_default(ctx);

    let title = title.to_owned();

    // 1. 走势图
    if chart_type == "走势" {
        let chart_data: Vec<SeriesData> = fetch_line_data(
            db,
            is_all_groups,
            data_type,
            query_group,
            query_user,
            start_time,
            end_time,
        )
        .await?;

        let image = crate::render::worker::run(move || {
            draw_with_font_panic_guard(&config, || {
                draw_line_chart(&config, &title, None, &[], chart_data)
            })
        })
        .await
        .map_err(|e| ChartError::Failed(format!("图表任务失败：{e}")))??;
        return Ok(image);
    }

    // 2. 柱状图 / 排行榜
    let (mut bar_data, unit, notes): (Vec<BarData>, BarUnit, Vec<String>) =
        if let Some(board) = InteractionBoard::parse(data_type) {
            let bars = fetch_interaction_bars(
                db,
                board.kind,
                query_group,
                query_user,
                sender_id,
                start_time,
                end_time,
                limit,
                board.direction,
            )
            .await?;
            (bars, BarUnit::Count, Vec::new())
        } else if let Some(board) = BanBoard::parse(data_type) {
            let guild = query_group.ok_or("禁言榜只统计群里的")?;
            let (bars, notes) =
                fetch_ban_bars(db, guild, start_time, end_time, limit, sender_id, board).await?;
            let unit = match board.rank {
                Rank::Times => BarUnit::Count,
                Rank::Total | Rank::Declared => BarUnit::Duration,
                Rank::Longest => BarUnit::Record,
            };
            (bars, unit, notes)
        } else {
            let unit = match TextBoard::parse(data_type) {
                Some(TextBoard::Chars) => BarUnit::Chars,
                _ => BarUnit::Count,
            };
            let bars = fetch_bar_data(
                db,
                is_all_groups,
                data_type,
                query_group,
                query_user,
                sender_id,
                start_time,
                end_time,
                limit,
            )
            .await?;
            (bars, unit, Vec::new())
        };

    // 3. 准备头像
    prepare_avatars(&mut bar_data).await;

    // 4. 绘图：消息类型用竖排信息卡，其余沿用头像条形榜
    let message_types = data_type == "消息类型";
    let image = crate::render::worker::run(move || {
        draw_with_font_panic_guard(&config, || {
            if message_types {
                draw_message_type_ranking(&config, &title, bar_data)
            } else {
                draw_bar_chart(&config, &title, bar_data, unit, &notes)
            }
        })
    })
    .await
    .map_err(|e| format!("图表任务失败：{e}"))??;
    Ok(image)
}

/// 「我的」：一个人的发言报表。
///
/// 与榜单走不同的入口，是因为它要的东西不一样：榜单要一张排好序的名次表，它要一段
/// 按自然日对齐、缺口补 0 的走势，外加合计 / 活跃 / 高峰 / 名次那几个数。数据侧的
/// 区间与分桶都在 [`mine`] 里定，这里只负责画。
pub async fn generate_mine(
    ctx: &Context,
    group_id: Option<&str>,
    user_id: &str,
    data_type: &str,
    time_str: &str,
    title: &str,
) -> Result<String, ChartError> {
    let config: StatsConfig = get_config_or_default(ctx);
    let report = mine::build(&ctx.db, group_id, user_id, data_type, time_str).await?;
    let title = title.to_owned();

    crate::render::worker::run(move || {
        draw_with_font_panic_guard(&config, || {
            draw_line_chart(
                &config,
                &title,
                Some(&report.meta),
                &report.cells,
                report.series,
            )
        })
    })
    .await
    .map_err(|e| ChartError::Failed(format!("图表任务失败：{e}")))?
}

/// 我的日报区间：与「我的」走势图同一套自然日口径。
pub async fn mine_range(
    db: &DatabaseConnection,
    user_id: &str,
    time_str: &str,
) -> Result<(i64, i64), ChartError> {
    mine::range_for(db, user_id, time_str).await
}

/// 互动榜：艾特与被回复，各自分「发起」与「被动」两个方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractionBoard {
    pub kind: interactions::Kind,
    pub direction: interactions::Direction,
}

impl InteractionBoard {
    /// 指令里的数据类型 → 榜的种类；不是互动榜返回 None。
    ///
    /// 单说「艾特」「回复」指动手的那一方——跟「禁言」与「管理员禁言」的关系一样，
    /// 被动的一方有「被」字打头，不会混。
    pub fn parse(data_type: &str) -> Option<Self> {
        let (kind, direction) = match data_type {
            "被艾特" | "被提及" => (interactions::Kind::Mention, interactions::Direction::Received),
            "艾特" | "艾特别人" | "艾特他人" | "艾特别人次数" => {
                (interactions::Kind::Mention, interactions::Direction::Given)
            }
            "被回复" | "被回复次数" => (interactions::Kind::Reply, interactions::Direction::Received),
            "回复" | "回复他人" | "回复他人次数" => {
                (interactions::Kind::Reply, interactions::Direction::Given)
            }
            _ => return None,
        };
        Some(Self { kind, direction })
    }

    /// 榜名里数据类型那一段。
    pub fn name(self) -> &'static str {
        match (self.kind, self.direction) {
            (interactions::Kind::Mention, interactions::Direction::Received) => "被艾特",
            (interactions::Kind::Mention, interactions::Direction::Given) => "艾特别人",
            (interactions::Kind::Reply, interactions::Direction::Received) => "被回复",
            (interactions::Kind::Reply, interactions::Direction::Given) => "回复他人",
        }
    }
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use crate::db::interactions;

    #[test]
    fn parses_both_directions_of_both_boards() {
        let board = InteractionBoard::parse("被回复次数").unwrap();
        assert_eq!((board.kind, board.direction, board.name()), (interactions::Kind::Reply, interactions::Direction::Received, "被回复"));
        let board = InteractionBoard::parse("回复").unwrap();
        assert_eq!((board.kind, board.direction, board.name()), (interactions::Kind::Reply, interactions::Direction::Given, "回复他人"));
        let board = InteractionBoard::parse("艾特别人次数").unwrap();
        assert_eq!((board.kind, board.direction, board.name()), (interactions::Kind::Mention, interactions::Direction::Given, "艾特别人"));
        assert!(InteractionBoard::parse("发言").is_none());
    }
}
