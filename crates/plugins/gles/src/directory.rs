//! 微信会话 ID 查找与认领码。
use acumen_sdk::PluginContext;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;
use tokio::sync::Mutex;

const CLAIM_TTL: i64 = 15 * 60;
const CLAIM_MAX: usize = 40;
const RESULT_MAX: usize = 30;
const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

static CLAIMS_LOCK: Mutex<()> = Mutex::const_new(());

fn now() -> i64 {
    crate::util::now()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Claim {
    code: String,
    created: i64,
    expires: i64,
    target: String,
    name: String,
    kind: String,
    who: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Claims {
    claims: Vec<Claim>,
}

fn claims_path(ctx: &PluginContext) -> std::path::PathBuf {
    ctx.data_dir().join("claims.json")
}

async fn load_claims(ctx: &PluginContext) -> Claims {
    let path = claims_path(ctx);
    match tokio::fs::read(&path).await {
        Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|_| Claims::default()),
        Err(_) => Claims::default(),
    }
}

async fn save_claims(ctx: &PluginContext, claims: &Claims) -> Result<(), String> {
    let raw = serde_json::to_vec(claims).map_err(|e| e.to_string())?;
    crate::util::write_atomic_private_async(claims_path(ctx), raw)
        .await
        .map_err(|e| e.to_string())
}

fn prune(claims: &mut Vec<Claim>) {
    let now = now();
    claims.retain(|claim| claim.expires > now);
    if claims.len() > CLAIM_MAX {
        claims.sort_by_key(|claim| claim.created);
        let drop = claims.len() - CLAIM_MAX;
        claims.drain(..drop);
    }
}

pub fn normalize_code(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn new_code(taken: &HashSet<String>) -> String {
    loop {
        let mut seed = (crate::util::now_ms() as u64).wrapping_mul(0x9E3779B97F4A7C15)
            ^ (std::process::id() as u64).wrapping_mul(0xBF58476D1CE4E5B9);
        let mut code = String::new();
        for _ in 0..6 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let index = ((seed >> 33) as usize) % CODE_ALPHABET.len();
            code.push(CODE_ALPHABET[index] as char);
        }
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

pub async fn issue(ctx: &PluginContext, fresh: bool) -> Result<Value, String> {
    let _guard = CLAIMS_LOCK.lock().await;
    let mut state = load_claims(ctx).await;
    prune(&mut state.claims);
    if !fresh
        && let Some(claim) = state
            .claims
            .iter()
            .rev()
            .find(|claim| claim.target.is_empty())
    {
        return Ok(view(claim));
    }
    let taken: HashSet<String> = state
        .claims
        .iter()
        .map(|claim| claim.code.clone())
        .collect();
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
    save_claims(ctx, &state).await?;
    Ok(payload)
}

pub async fn list(ctx: &PluginContext) -> Value {
    let _guard = CLAIMS_LOCK.lock().await;
    let mut state = load_claims(ctx).await;
    let before = state.claims.len();
    prune(&mut state.claims);
    if before != state.claims.len() {
        let _ = save_claims(ctx, &state).await;
    }
    json!({
        "items": state.claims.iter().rev().map(view).collect::<Vec<_>>(),
        "ttl": CLAIM_TTL,
    })
}

pub async fn redeem(
    ctx: &PluginContext,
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
    let _guard = CLAIMS_LOCK.lock().await;
    let mut state = load_claims(ctx).await;
    prune(&mut state.claims);
    let Some(claim) = state.claims.iter_mut().find(|claim| claim.code == code) else {
        return Err("认领码不对或已过期（15 分钟）。回控制台重新生成一个".to_string());
    };
    if !claim.target.is_empty() {
        if claim.target == target {
            return Ok(view(claim));
        }
        return Err("这枚认领码已经被另一个会话用了，回控制台换一枚".to_string());
    }
    claim.target = target.to_string();
    claim.name = name.trim().to_string();
    claim.kind = kind_of(target).to_string();
    claim.who = who.trim().to_string();
    let payload = view(claim);
    save_claims(ctx, &state).await?;
    Ok(payload)
}

pub async fn cancel(ctx: &PluginContext, raw_code: &str) -> Value {
    let code = normalize_code(raw_code);
    let _guard = CLAIMS_LOCK.lock().await;
    let mut state = load_claims(ctx).await;
    let before = state.claims.len();
    state.claims.retain(|claim| claim.code != code);
    let cancelled = before != state.claims.len();
    if cancelled {
        let _ = save_claims(ctx, &state).await;
    }
    json!({ "cancelled": cancelled })
}

pub fn usable(id: &str) -> bool {
    let id = id.trim();
    let id = id
        .strip_prefix("group:")
        .or_else(|| id.strip_prefix("user:"))
        .unwrap_or(id);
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

pub fn target_ok(target: &str) -> bool {
    usable(target)
}

fn kind_of(id: &str) -> &'static str {
    if id.ends_with("@chatroom") {
        "group"
    } else {
        "user"
    }
}

pub fn claim_text(claim: &Value) -> String {
    let name = claim.get("name").and_then(Value::as_str).unwrap_or("");
    let id = claim.get("target").and_then(Value::as_str).unwrap_or("");
    let kind = claim.get("kind").and_then(Value::as_str).unwrap_or("user");
    let what = if kind == "group" { "群" } else { "好友" };
    let title = if name.is_empty() {
        id.to_string()
    } else {
        format!("{what}「{name}」")
    };
    format!(
        "已认领这个会话：{title}\nID：{id}\n回控制台「推给谁 · 找接收人」里点「添加为接收人」即可；15 分钟内有效。"
    )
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
    (match_rank, name.chars().count(), -(item.at.unwrap_or(0)))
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
        note(out, seen, &id, &remark, &nick, "微信通讯录", None);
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
    out.sort_by_key(|item| std::cmp::Reverse(item.at.unwrap_or(0)));
    out
}

async fn directory_call(ctx: &PluginContext, action: &str, extra: Value) -> Result<Value, String> {
    let mut params = json!({"action": action});
    if let Some(obj) = params.as_object_mut()
        && let Some(src) = extra.as_object()
    {
        for (key, value) in src {
            obj.insert(key.clone(), value.clone());
        }
    }
    match tokio::time::timeout(
        Duration::from_secs(10),
        ctx.call_timeout("directory_query", params, 10_000),
    )
    .await
    {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(format!("微信接口失败：{}", error.message)),
        Err(_) => Err("微信 10 秒没有回应".into()),
    }
}

pub async fn search(ctx: &PluginContext, query: &str) -> Result<Value, String> {
    let q = query.trim();
    if q.is_empty() {
        return Ok(json!({"items": [], "note": "输入名字、备注或 wxid 开始搜"}));
    }
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut warning = String::new();
    match directory_call(ctx, "contacts", json!({"query": q})).await {
        Ok(value) => parse_contact(&value, &mut items, &mut seen),
        Err(error) => {
            eprintln!("[gles] warn: 微信通讯录搜索失败，保留本地名册匹配：{error}");
            warning = "微信通讯录搜索没成功，下面是好友与已加入的群。".into();
        }
    }
    items.sort_by_cached_key(|item| candidate_score(item, q));
    items.truncate(RESULT_MAX);
    Ok(json!({"items": items, "note": warning}))
}

pub async fn recent(ctx: &PluginContext) -> Result<Value, String> {
    let value = directory_call(ctx, "recent", json!({})).await?;
    let items = parse_conversations(&value);
    Ok(json!({"items": items}))
}

pub async fn members(ctx: &PluginContext, group: &str, query: &str) -> Result<Value, String> {
    let group = group.trim();
    if group.is_empty() || !group.ends_with("@chatroom") || !usable(group) {
        return Err("先选一个微信群".into());
    }
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor: Option<String> = None;
    let mut cursors = HashSet::new();
    for _ in 0..8 {
        let mut extra = json!({"group": group});
        if let Some(next) = &cursor {
            extra["next"] = json!(next);
        }
        let value = directory_call(ctx, "members", extra).await?;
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
            note(&mut items, &mut seen, &id, &name, &nick, "群成员", None);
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
    Ok(json!({"items": items, "group": group}))
}

#[cfg(test)]
mod tests {
    use super::{Candidate, candidate_score, normalize_code, usable};

    #[test]
    fn codes_ignore_people_typing_spaces_and_lowercase() {
        assert_eq!(normalize_code(" 7k3-m9q "), "7K3M9Q");
        assert_eq!(normalize_code("234567"), "234567");
    }

    #[test]
    fn official_accounts_are_not_targets() {
        assert!(usable("51821155070@chatroom"));
        assert!(usable("wxid_ud8fwsjl4kf322"));
        assert!(!usable("gh_8301471a8c0c"));
        assert!(!usable("wxid_x@app"));
        assert!(!usable("filehelper"));
        assert!(!usable(""));
        assert!(!usable("有空格"));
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
