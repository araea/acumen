//! 人与人互动记录的共用查询：艾特（`message_mentions`）与被回复（`message_replies`）。
//!
//! 两张表形状一致，都是「谁在什么时候对谁做了一次什么」：`atter_id` 是发起者，
//! `atte_id` 是对象，`time` 是发生时刻。榜只差一个方向与表名，所以查询收在这里一份，
//! 免得两个 `Direction`、两套 SQL 各改各的、慢慢长出两套口径。
//!
//! 计数按**消息**去重，不按行：一条消息里把同一个人 @ 两遍只算一次；
//! 同一条消息被实现端重投、或机器人与自己发出的回声各记了一行，也不会翻倍。
//! `message_id` 为空的旧记录退回按行计数（用自增 `id` 当键）。

use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Statement};
use std::collections::HashMap;

/// 哪一张互动表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 艾特：`message_mentions`。附带 `atte_name`（实现端给的名字，常为空）。
    Mention,
    /// 回复：`message_replies`。对象是原消息的作者，名字只在 `message_records` 里。
    Reply,
}

impl Kind {
    fn table(self) -> &'static str {
        match self {
            Self::Mention => "message_mentions",
            Self::Reply => "message_replies",
        }
    }

    /// 表里有没有现成的对象名字段。没有就走最近发言补名。
    fn name_column(self) -> Option<&'static str> {
        match self {
            Self::Mention => Some("atte_name"),
            Self::Reply => None,
        }
    }
}

/// 榜排谁：动手的人，还是被动的人。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// 发起：艾特别人 / 回复他人。
    Given,
    /// 被发起：被艾特 / 被回复。
    Received,
}

impl Direction {
    /// 主角是哪一列。
    fn person(self) -> &'static str {
        match self {
            Self::Given => "atter_id",
            Self::Received => "atte_id",
        }
    }

    /// 另一侧是哪一列：机器人参与的那次互动不算「人与人」。
    fn other(self) -> &'static str {
        match self {
            Self::Given => "atte_id",
            Self::Received => "atter_id",
        }
    }
}

/// 排行榜的一行：一个人（或一个群）与它的次数。`name` 可能是空的，交给调用方补。
pub struct Rank {
    pub id: String,
    pub name: String,
    pub count: i64,
}

/// 计数键：一条消息 × 一个互动对象算一次。
///
/// - 同一条消息里把同一个人 @ 两遍、或同一条消息被重投 / 回声多记一行：只算一次；
/// - 一条消息 @ 了三个人：对「艾特别人」是三次，对「被艾特」的三个人各一次；
/// - `message_id` 为空的旧记录退回按自增 `id` 当键，不会全挤成一条。
fn count_expr(direction: Direction) -> String {
    format!(
        "COUNT(DISTINCT CASE WHEN message_id = '' THEN 'r' || id \
         ELSE message_id || ':' || {} || ':' || {} END)",
        direction.person(),
        direction.other()
    )
}

fn sql_quote(text: &str) -> String {
    text.replace('\'', "''")
}

/// 本群（或跨群）的互动榜。机器人两侧都不进榜。
pub async fn ranking(
    db: &DatabaseConnection,
    kind: Kind,
    guild_id: Option<&str>,
    start_time: i64,
    end_time: i64,
    limit: u64,
    direction: Direction,
) -> Result<Vec<Rank>, DbErr> {
    let guild = guild_id
        .map(|g| format!(" AND guild_id = '{}'", sql_quote(g)))
        .unwrap_or_default();
    let name = kind
        .name_column()
        .map_or_else(|| "''".to_string(), |column| format!("MAX({column})"));
    let sql = format!(
        "SELECT {person} AS id, {name} AS name, {count} AS count \
         FROM {table} \
         WHERE time >= {start_time} AND time < {end_time} \
           AND {person} != '' AND {person} != self_id AND {other} != self_id{guild} \
         GROUP BY {person} ORDER BY count DESC, id LIMIT {limit}",
        table = kind.table(),
        person = direction.person(),
        other = direction.other(),
        count = count_expr(direction),
    );
    query_ranks(db, sql).await
}

/// 「我的」视角：一个人名下（发起或被发起）按群合计，看自己在哪些群被 @ / 被回复得多。
pub async fn ranking_in_guilds(
    db: &DatabaseConnection,
    kind: Kind,
    user_id: &str,
    start_time: i64,
    end_time: i64,
    limit: u64,
    direction: Direction,
) -> Result<Vec<Rank>, DbErr> {
    let user = sql_quote(user_id);
    let sql = format!(
        "SELECT guild_id AS id, MAX(guild_name) AS name, {count} AS count \
         FROM {table} \
         WHERE time >= {start_time} AND time < {end_time} \
           AND {person} = '{user}' AND {person} != self_id AND {other} != self_id \
         GROUP BY guild_id ORDER BY count DESC, id LIMIT {limit}",
        table = kind.table(),
        person = direction.person(),
        other = direction.other(),
        count = count_expr(direction),
    );
    query_ranks(db, sql).await
}

async fn query_ranks(db: &DatabaseConnection, sql: String) -> Result<Vec<Rank>, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(Rank {
            id: row.try_get("", "id")?,
            name: row.try_get("", "name").unwrap_or_default(),
            count: row.try_get("", "count")?,
        });
    }
    Ok(out)
}

/// 榜上这个人的昵称与头像：取他在本群（或全局）最近一条**有名字或头像**的发言。
///
/// 只看最近一条不够：有些实现端的最近一条可能没填名片，名字明明在更早的记录里。
/// 跳过空名字，榜上就少一串号码。
pub async fn latest_identity(
    db: &DatabaseConnection,
    guild_id: Option<&str>,
    user_id: &str,
) -> Option<(String, String)> {
    let guild = guild_id
        .map(|g| format!(" AND guild_id = '{}'", sql_quote(g)))
        .unwrap_or_default();
    // 名字与头像各取最近一次非空的那条：最近一条恰好没填名片，也不该把名字让给号码。
    let sql = format!(
        "SELECT \
           (SELECT member_nick FROM message_records WHERE user_id = '{user}' AND member_nick != ''{guild} ORDER BY time DESC LIMIT 1) AS member_nick, \
           (SELECT user_avatar FROM message_records WHERE user_id = '{user}' AND user_avatar != ''{guild} ORDER BY time DESC LIMIT 1) AS user_avatar",
        user = sql_quote(user_id),
    );
    let rows = db
        .query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .ok()?;
    let row = rows.first()?;
    let nick: String = row.try_get("", "member_nick").unwrap_or_default();
    let avatar: String = row.try_get("", "user_avatar").unwrap_or_default();
    Some((nick, avatar))
}

/// 一次取回一批人的昵称与头像。
///
/// 榜单上每一行都要显示名字和头像，逐行查一次 `latest_identity` 会变成几十次
/// 对 1.6 GB 原始表的子查询。按日聚合表里本来就有每个人最近的昵称与头像，
/// 一次 `IN` 查询足够；聚合表里缺的（极老的数据）再退回原始表补。
pub async fn latest_identities(
    db: &DatabaseConnection,
    guild_id: Option<&str>,
    ids: &[String],
) -> HashMap<String, (String, String)> {
    let ids: Vec<&String> = ids.iter().filter(|id| !id.is_empty()).take(200).collect();
    if ids.is_empty() {
        return HashMap::new();
    }
    let marks = vec!["?"; ids.len()].join(",");
    let guild = guild_id
        .map(|g| format!(" AND guild_id = '{}'", sql_quote(g)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT user_id, member_nick, user_avatar FROM message_user_stats_daily \
         WHERE user_id IN ({marks}){guild} ORDER BY stat_date DESC"
    );
    let mut out: HashMap<String, (String, String)> = HashMap::new();
    let Ok(rows) = db
        .query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
    else {
        return out;
    };
    for row in &rows {
        let Ok(id) = row.try_get::<String>("", "user_id") else {
            continue;
        };
        let nick: String = row.try_get("", "member_nick").unwrap_or_default();
        let avatar: String = row.try_get("", "user_avatar").unwrap_or_default();
        let entry = out.entry(id).or_default();
        if entry.0.is_empty() && !nick.is_empty() {
            entry.0 = nick;
        }
        if entry.1.is_empty() && !avatar.is_empty() {
            entry.1 = avatar;
        }
    }

    // 聚合表里没有（或两列都空）的，退回原始表；正常榜单不会走到这里。
    for id in ids {
        if out
            .get(id)
            .is_some_and(|(nick, avatar)| !nick.is_empty() || !avatar.is_empty())
        {
            continue;
        }
        if let Some(found) = latest_identity(db, guild_id, id).await
            && (!found.0.is_empty() || !found.1.is_empty())
        {
            out.insert(id.clone(), found);
        }
    }
    out
}

/// 一个人名下的总次数（榜外补位用）。
pub async fn total_for(
    db: &DatabaseConnection,
    kind: Kind,
    guild_id: Option<&str>,
    user_id: &str,
    start_time: i64,
    end_time: i64,
    direction: Direction,
) -> Result<i64, DbErr> {
    let guild = guild_id
        .map(|g| format!(" AND guild_id = '{}'", sql_quote(g)))
        .unwrap_or_default();
    let sql = format!(
        "SELECT {count} AS count FROM {table} \
         WHERE time >= {start_time} AND time < {end_time} \
           AND {person} = '{user}' AND {person} != self_id AND {other} != self_id{guild}",
        table = kind.table(),
        person = direction.person(),
        other = direction.other(),
        count = count_expr(direction),
        user = sql_quote(user_id),
    );
    let rows = db
        .query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await?;
    Ok(rows
        .first()
        .and_then(|row| row.try_get::<i64>("", "count").ok())
        .unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sea_orm::Database;

    async fn memory() -> DatabaseConnection {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        crate::db::mentions::init(&db).await.unwrap();
        crate::db::replies::init(&db).await.unwrap();
        db
    }

    async fn mention(db: &DatabaseConnection, message: &str, atter: &str, atte: &str) {
        crate::db::mentions::insert(
            db,
            "red",
            "bot",
            &[crate::db::mentions::MentionRow {
                guild_id: "g".into(),
                guild_name: "群".into(),
                message_id: message.into(),
                atter_id: atter.into(),
                atte_id: atte.into(),
                atte_name: String::new(),
                time: 100,
            }],
        )
        .await
        .unwrap();
    }

    async fn reply(db: &DatabaseConnection, message: &str, atter: &str, atte: &str) {
        crate::db::replies::insert(
            db,
            "red",
            "bot",
            Some(&crate::db::replies::ReplyRow {
                guild_id: "g".into(),
                guild_name: "群".into(),
                message_id: message.into(),
                atter_id: atter.into(),
                atte_id: atte.into(),
                time: 100,
            }),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn counts_messages_once_and_keeps_bot_out() {
        let db = memory().await;
        mention(&db, "m1", "u1", "u2").await;
        // 同一条消息被重投 / 回声，多记了一行：只算一次。
        mention(&db, "m1", "u1", "u2").await;
        mention(&db, "m2", "u1", "u2").await;
        // 同一条消息 @ 了两个人：对「艾特别人」算两次。
        mention(&db, "m2", "u1", "u4").await;
        mention(&db, "m3", "bot", "u2").await;
        mention(&db, "m4", "u1", "bot").await;
        reply(&db, "m1", "u1", "u3").await;
        reply(&db, "m2", "u1", "u3").await;
        reply(&db, "m3", "bot", "u3").await;
        reply(&db, "m4", "u1", "bot").await;

        let received = ranking(
            &db,
            Kind::Mention,
            Some("g"),
            0,
            200,
            10,
            Direction::Received,
        )
        .await
        .unwrap();
        assert_eq!((received[0].id.as_str(), received[0].count), ("u2", 2));
        let given = ranking(&db, Kind::Mention, Some("g"), 0, 200, 10, Direction::Given)
            .await
            .unwrap();
        assert_eq!((given[0].id.as_str(), given[0].count), ("u1", 3));
        assert!(given.iter().all(|row| row.id != "bot"));
        let received_u4 = ranking(
            &db,
            Kind::Mention,
            Some("g"),
            0,
            200,
            10,
            Direction::Received,
        )
        .await
        .unwrap();
        assert_eq!(
            received_u4
                .iter()
                .find(|row| row.id == "u4")
                .map(|row| row.count),
            Some(1)
        );

        let replies = ranking(&db, Kind::Reply, Some("g"), 0, 200, 10, Direction::Received)
            .await
            .unwrap();
        assert_eq!((replies[0].id.as_str(), replies[0].count), ("u3", 2));
        let given = ranking(&db, Kind::Reply, Some("g"), 0, 200, 10, Direction::Given)
            .await
            .unwrap();
        assert_eq!((given[0].id.as_str(), given[0].count), ("u1", 2));
    }
}
