//! 微信会话 ID 的查找与认领。
//!
//! 微信 App 里看不到群号与 `wxid_…`，而推送目标偏偏只认这两个。这里把三条路并成一条：
//!
//! 1. **按名字搜**：知言（satori-wx）的 `internal/contact.search` 同时搜备注、昵称、
//!    群名与 wxid，结果里群和人都带真实 ID；搜不到时退回好友 / 已加入群的名册。
//! 2. **按群找人**：`guild.member.list` 把一个群的成员列全，适合只记得对方微信昵称、
//!    但对方不在好友列表里的情况。
//! 3. **在微信里认领**：控制台生成一枚六位认领码，在目标会话里发
//!    `!排序绑定 <码>`；消息从哪个会话来，目标 ID 就是哪个，用户一个字都不用复制。
//!
//! 认领码落盘在 `data/gles/claims.json`，15 分钟有效；同一条码被另一个会话抢先使用
//! 时会拒绝，控制台里也能看到认领到的是谁，确认后才加进订阅。

use crate::adapters::satori::{self, LockedWriter, Roster};
use crate::event::BotStatus;
use crate::storage::JsonState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::LazyLock,
    time::Duration,
};
use tokio::time::timeout;

const LOG_TARGET: &str = "Plugin/GLES";
const CLAIM_TTL: i64 = 15 * 60;
const CLAIM_MAX: usize = 40;
const RESULT_MAX: usize = 30;
const API_TIMEOUT: Duration = Duration::from_secs(8);

/// 认领码字母表：去掉 0/O、1/I/L 这些看错的，剩 32 个，六位约 10 亿种。
const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

fn now() -> i64 {
    crate::clock::beijing_now().timestamp()
}

/// 微信连接。只认事件还活着的连接：断线后目录里的旧线路发不出消息，也不该拿它查 ID。
fn wechat() -> Result<(std::sync::Arc<BotStatus>, LockedWriter), String> {
    let mut routes = satori::logins()
        .into_iter()
        .filter(|(bot, writer)| bot.platform == "wechat" && writer.events_live());
    let (bot, writer) = routes
        .next()
        .ok_or("微信暂未连接；连上后这里就能按名字找人和群")?;
    if routes.next().is_some() {
        crate::warn!(target: LOG_TARGET, "登录了多个微信账号，查询 ID 只用先连上的那一个");
    }
    Ok((bot, writer))
}

async fn ask(
    bot: &std::sync::Arc<BotStatus>,
    writer: &LockedWriter,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    timeout(API_TIMEOUT, writer.post(bot, method, params))
        .await
        .map_err(|_| format!("微信 8 秒没有回应（{method}）"))?
        .map_err(|error| format!("微信接口失败：{error}"))
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn first_text(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| text(value, key))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// 能不能作为推送目标。公众号、服务号、微信团队这类 ID 发出去没人收，
/// 与其让用户挑错，不如在搜索时就藏掉。
fn usable(id: &str) -> bool {
    let id = id.trim();
    if id.is_empty() || id.len() > 128 {
        return false;
    }
    let lower = id.to_ascii_lowercase();
    if lower.starts_with("gh_")
        || lower.ends_with("@app")
        || lower.contains("officialaccounts")
        || matches!(
            lower.as_str(),
            "filehelper"
                | "weixin"
                | "fmessage"
                | "medianote"
                | "newsapp"
                | "notifymessage"
                | "qqmail"
                | "qqsafe"
                | "weibo"
        )
    {
        return false;
    }
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"@_-.".contains(&b))
}

fn kind_of(id: &str) -> &'static str {
    if id.ends_with("@chatroom") {
        "group"
    } else {
        "user"
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nick: String,
    pub kind: &'static str,
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
}

fn note(
    out: &mut Vec<Candidate>,
    seen: &mut HashSet<String>,
    id: &str,
    name: &str,
    nick: &str,
    source: &'static str,
    at: Option<i64>,
) {
    let id = id.trim();
    if !usable(id) {
        return;
    }
    let mut name = name.trim().to_string();
    let mut nick = nick.trim().to_string();
    if name.is_empty() {
        name.clone_from(&nick);
    }
    if nick == name {
        nick.clear();
    }
    if name.is_empty() {
        name = id.to_string();
    }
    if !seen.insert(id.to_string()) {
        // 同一个 ID 从两条路出现（例如既是好友又在最近会话里）：保留先到的那条，
        // 但把「最近会话」的时间补上，排序时能按活跃度靠前。
        if at.is_some()
            && let Some(existing) = out.iter_mut().find(|item| item.id == id)
            && existing.at.is_none()
        {
            existing.at = at;
        }
        return;
    }
    out.push(Candidate {
        id: id.to_string(),
        name,
        nick,
        kind: kind_of(id),
        source,
        at,
    });
}

fn candidate_score(item: &Candidate, query: &str) -> (u8, usize, i64) {
    let q = query.trim().to_lowercase();
    let name = item.name.to_lowercase();
    let nick = item.nick.to_lowercase();
    let id = item.id.to_lowercase();
    let exact = name == q || nick == q || id == q;
    let prefix = name.starts_with(&q) || nick.starts_with(&q) || id.starts_with(&q);
    // 群名通常更长，同等匹配时把人排在群前面：私聊推送更多是找一个具体的人。
    let kind_bias = if item.kind == "group" { 1 } else { 0 };
    let match_rank = if exact {
        0
    } else if prefix {
        1
    } else if name.contains(&q) || nick.contains(&q) {
        2
    } else if id.contains(&q) {
        3
    } else {
        9
    };
    (match_rank + kind_bias, name.chars().count(), -(item.at.unwrap_or(0)))
}

fn parse_contact(value: &Value, out: &mut Vec<Candidate>, seen: &mut HashSet<String>) {
    for item in value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let user = item.get("user").unwrap_or(item);
        let id = text(user, "id");
        if id.is_empty() {
            continue;
        }
        let remark = text(user, "name");
        let nick = first_text(user, &["nick"]);
        let display = if id.ends_with("@chatroom") {
            // 群在微信的字段里也只有 nick 放着群名。
            first_text(user, &["name", "nick"])
        } else {
            first_text(user, &["name", "nick"])
        };
        note(
            out,
            seen,
            &id,
            &display,
            if remark.is_empty() { "" } else { &nick },
            "微信通讯录",
            None,
        );
    }
}

fn parse_conversations(value: &Value) -> Vec<Candidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = text(item, "id");
        if id.is_empty() {
            continue;
        }
        let kind = item.get("type").and_then(Value::as_i64).unwrap_or(1);
        // 0 是群，1 是单聊；公众号与服务号在 usable 里已经挡掉。
        if kind != 0 && kind != 1 {
            continue;
        }
        let updated = item
            .get("updated_at")
            .and_then(Value::as_i64)
            .map(|ms| ms / 1000);
        note(
            &mut out,
            &mut seen,
            &id,
            &text(item, "name"),
            "",
            "最近会话",
            updated,
        );
    }
    out.sort_by(|a, b| b.at.unwrap_or(0).cmp(&a.at.unwrap_or(0)));
    out
}

/// 按名字搜索微信通讯录里的群与人。
pub async fn search(query: &str) -> Result<Value, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(json!({ "items": [], "note": "输入名字、备注或 wxid 开始搜" }));
    }
    let (bot, writer) = wechat()?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut warning = String::new();
    match ask(
        &bot,
        &writer,
        "internal/contact.search",
        json!({ "query": q }),
    )
    .await
    {
        Ok(value) => parse_contact(&value, &mut items, &mut seen),
        Err(error) => {
            crate::warn!(target: LOG_TARGET, "微信通讯录搜索失败，退回好友与群名册：{error}");
            warning = "微信通讯录搜索没成功，下面是好友与已加入的群。".into();
        }
    }
    // 通讯录搜不到（或实现端不提供这个扩展）时，用标准名册再搜一遍。
    // 名册要翻页，只在必要时才付这份代价。
    if items.is_empty() {
        for kind in [Roster::Friends, Roster::Groups] {
            let (list, _) = satori::list_roster(kind).await;
            for entry in list.iter().filter(|entry| entry.platform == "wechat") {
                let haystack = format!("{} {} {}", entry.name, entry.alias, entry.id).to_lowercase();
                if haystack.contains(&q.to_lowercase()) {
                    note(
                        &mut items,
                        &mut seen,
                        &entry.id,
                        &entry.name,
                        &entry.alias,
                        match kind {
                            Roster::Groups => "已加入的群",
                            Roster::Friends => "好友",
                        },
                        None,
                    );
                }
            }
        }
    }
    // 用户直接粘贴了一个 ID：即使通讯录搜不到，也让他能用。
    // 别把「abc」这种短词也当成 ID——它更像名字，点进去会存下一个发不出去的会话。
    let looks_like_id = usable(q)
        && !q.contains(char::is_whitespace)
        && (q.contains('@') || q.contains('_') || q.chars().count() >= 6);
    if looks_like_id {
        note(&mut items, &mut seen, q, "使用这个 ID", "", "手动输入", None);
    }
    items.sort_by(|a, b| candidate_score(a, q).cmp(&candidate_score(b, q)));
    items.truncate(RESULT_MAX);
    Ok(json!({ "items": items, "note": warning }))
}

/// 最近会话：面板一打开就能点到「排序单通知」，不必先想名字。
pub async fn recent() -> Result<Value, String> {
    let (bot, writer) = wechat()?;
    let value = ask(
        &bot,
        &writer,
        "internal/conversation.list",
        json!({}),
    )
    .await?;
    let items = parse_conversations(&value);
    Ok(json!({ "items": items }))
}

/// 一个群的成员。返回全部（分页最多八页），页面再按输入的词过滤。
pub async fn members(group: &str, query: &str) -> Result<Value, String> {
    let group = group.trim();
    if group.is_empty() || !group.ends_with("@chatroom") || !usable(group) {
        return Err("先选一个微信群".into());
    }
    let (bot, writer) = wechat()?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor: Option<String> = None;
    let mut cursors = HashSet::new();
    for _ in 0..8 {
        let params = match &cursor {
            Some(next) => json!({ "guild_id": group, "next": next }),
            None => json!({ "guild_id": group }),
        };
        let value = ask(&bot, &writer, "guild.member.list", params).await?;
        for item in value
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let user = item.get("user").unwrap_or(item);
            let id = text(user, "id");
            if id.is_empty() {
                continue;
            }
            let name = first_text(user, &["name", "nick"]);
            let nick = first_text(item, &["nick"]);
            note(
                &mut items,
                &mut seen,
                &id,
                &name,
                &nick,
                "群成员",
                None,
            );
        }
        cursor = value
            .get("next")
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty())
            .map(str::to_string);
        match &cursor {
            None => break,
            Some(next) if !cursors.insert(next.clone()) => break,
            Some(_) => {}
        }
        if items.len() >= 500 {
            break;
        }
    }
    let needle = query.trim().to_lowercase();
    if !needle.is_empty() {
        items.retain(|item| {
            format!("{} {} {}", item.name, item.nick, item.id)
                .to_lowercase()
                .contains(&needle)
        });
    }
    items.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(json!({ "items": items, "group": group }))
}

// ==================== 认领码 ====================

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Claim {
    code: String,
    #[serde(default)]
    created: i64,
    #[serde(default)]
    expires: i64,
    #[serde(default)]
    target: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
    /// 在微信里发认领码的人，出错时能看出是谁。
    #[serde(default)]
    who: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Claims {
    claims: Vec<Claim>,
}

static CLAIMS: LazyLock<JsonState<Claims>> = LazyLock::new(|| {
    JsonState::new(
        LOG_TARGET,
        "gles",
        "claims.json",
        "接收人认领",
    )
});

fn prune(claims: &mut Vec<Claim>) {
    let now = now();
    claims.retain(|claim| claim.expires > now);
    if claims.len() > CLAIM_MAX {
        claims.sort_by_key(|claim| claim.created);
        let drop = claims.len() - CLAIM_MAX;
        claims.drain(..drop);
    }
}

fn normalize_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn new_code(taken: &HashSet<String>) -> String {
    loop {
        let code: String = (0..6)
            .map(|_| {
                let index = rand::random_range(0..CODE_ALPHABET.len());
                CODE_ALPHABET[index] as char
            })
            .collect();
        if !taken.contains(&code) {
            return code;
        }
    }
}

fn view(claim: &Claim) -> Value {
    json!({
        "code": claim.code,
        "claimed": !claim.target.is_empty(),
        "target": claim.target,
        "name": claim.name,
        "kind": if claim.kind.is_empty() { kind_of(&claim.target) } else { &claim.kind },
        "who": claim.who,
        "created": claim.created,
        "expires": claim.expires,
        "ttl": (claim.expires - now()).max(0),
    })
}

/// 生成（或复用）一枚认领码。`fresh` 为真时换一枚新的，旧的留在列表里自然过期。
pub async fn issue(fresh: bool) -> Result<Value, String> {
    CLAIMS
        .update(|state| {
            prune(&mut state.claims);
            if !fresh
                && let Some(claim) = state
                    .claims
                    .iter()
                    .rev()
                    .find(|claim| claim.target.is_empty())
            {
                return (Ok::<Value, String>(view(claim)), false);
            }
            let taken: HashSet<String> = state.claims.iter().map(|claim| claim.code.clone()).collect();
            let code = new_code(&taken);
            let created = now();
            let claim = Claim {
                code,
                created,
                expires: created + CLAIM_TTL,
                ..Default::default()
            };
            let payload = view(&claim);
            state.claims.push(claim);
            (Ok::<Value, String>(payload), true)
        })
        .await
}

/// 当前所有未过期的认领码（含已经认领、等着加进订阅的）。
pub async fn list() -> Value {
    CLAIMS
        .update(|state| {
            let before = state.claims.len();
            prune(&mut state.claims);
            let changed = before != state.claims.len();
            (
                json!({
                    "items": state.claims.iter().rev().map(view).collect::<Vec<_>>(),
                    "ttl": CLAIM_TTL,
                }),
                changed,
            )
        })
        .await
}

/// 在微信里发码：把当前会话记到这枚码上。
pub async fn redeem(
    raw_code: &str,
    target: &str,
    name: &str,
    who: &str,
) -> Result<Value, String> {
    let code = normalize_code(raw_code);
    if code.len() != 6 {
        return Err("认领码是 6 位，例如 7K3M9Q".into());
    }
    let target = target.trim();
    if !usable(target) || target.ends_with("@app") || target.starts_with("gh_") {
        return Err("这个会话不能作为推送目标".into());
    }
    CLAIMS
        .update(|state| {
            prune(&mut state.claims);
            let Some(claim) = state.claims.iter_mut().find(|claim| claim.code == code) else {
                return (Err("认领码不对或已过期（15 分钟）。回控制台重新生成一个".to_string()), false);
            };
            if !claim.target.is_empty() {
                if claim.target == target {
                    return (Ok(view(claim)), false);
                }
                return (Err("这枚认领码已经被另一个会话用了，回控制台换一枚".to_string()), false);
            }
            claim.target = target.to_string();
            claim.name = name.trim().to_string();
            claim.kind = kind_of(target).to_string();
            claim.who = who.trim().to_string();
            (Ok::<Value, String>(view(claim)), true)
        })
        .await
}

/// 控制台放弃一枚码。
pub async fn cancel(raw_code: &str) -> Value {
    let code = normalize_code(raw_code);
    CLAIMS
        .update(|state| {
            let before = state.claims.len();
            state.claims.retain(|claim| claim.code != code);
            (json!({ "cancelled": before != state.claims.len() }), before != state.claims.len())
        })
        .await
}

/// 一条订阅认领到的目标是否真的可用；面板保存前也用它挡一下。
pub fn target_ok(target: &str) -> bool {
    usable(target)
}

/// 把候选按「先名字、再 ID」排成聊天里的一句话，给 `/排序ID` 用。
pub fn id_lines(items: &[(String, String)]) -> String {
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    for (name, id) in items {
        if id.is_empty() {
            continue;
        }
        let line = if name.is_empty() {
            format!("ID：{id}")
        } else {
            format!("{name}（{id}）")
        };
        if seen.insert(line.clone()) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

/// 聊天里认领成功后回一句；不把整段订阅写进聊天，只把 ID 和下一步说清。
pub fn claim_text(claim: &Value) -> String {
    let name = claim.get("name").and_then(Value::as_str).unwrap_or("");
    let id = claim.get("target").and_then(Value::as_str).unwrap_or("");
    let kind = claim.get("kind").and_then(Value::as_str).unwrap_or("user");
    let what = if kind == "group" { "群" } else { "好友" };
    let title = if name.is_empty() { id.to_string() } else { format!("{what}「{name}」") };
    format!(
        "已认领这个会话：{title}\nID：{id}\n回控制台「推给谁 · 找接收人」里点「添加为接收人」即可；15 分钟内有效。"
    )
}

#[cfg(test)]
mod tests {
    use super::{Candidate, candidate_score, normalize_code, usable};
    use serde_json::Value;

    #[test]
    fn codes_ignore_people_typing_spaces_and_lowercase() {
        assert_eq!(normalize_code(" 7k3-m9q "), "7K3M9Q");
        assert_eq!(normalize_code("234567"), "234567");
        assert_eq!(normalize_code("0O1I"), "0O1I");
    }

    #[test]
    fn official_accounts_are_not_targets() {
        assert!(usable("51821155070@chatroom"));
        assert!(usable("wxid_ud8fwsjl4kf322"));
        assert!(!usable("gh_8301471a8c0c"));
        assert!(!usable("wxid_x@app"));
        assert!(!usable("filehelper"));
        assert!(!usable("weixin"));
        assert!(!usable(""));
        assert!(!usable("有空格"));
    }

    #[tokio::test]
    async fn a_claim_code_can_be_redeemed_once() {
        let issued = super::issue(true).await.expect("生成认领码");
        let code = issued.get("code").and_then(Value::as_str).expect("有码").to_string();
        let claimed = super::redeem(&code, "51821155070@chatroom", "排序单通知", "测试").await.expect("认领");
        assert_eq!(claimed.get("target").and_then(Value::as_str), Some("51821155070@chatroom"));
        assert_eq!(claimed.get("kind").and_then(Value::as_str), Some("group"));
        assert!(super::redeem(&code, "wxid_other", "别人", "测试").await.is_err(), "同一枚码不能换一个会话");
        super::cancel(&code).await;
        assert!(super::redeem(&code, "wxid_other", "别人", "测试").await.is_err(), "取消后不能再用");
    }

    #[test]
    fn exact_names_beat_longer_substrings() {
        let exact = Candidate {
            id: "wxid_a".into(),
            name: "王师傅".into(),
            nick: String::new(),
            kind: "user",
            source: "好友",
            at: None,
        };
        let partial = Candidate {
            id: "wxid_b".into(),
            name: "王师傅的同事".into(),
            nick: String::new(),
            kind: "user",
            source: "好友",
            at: None,
        };
        assert!(candidate_score(&exact, "王师傅") < candidate_score(&partial, "王师傅"));
    }
}
