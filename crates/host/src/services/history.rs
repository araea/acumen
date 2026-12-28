use super::*;

pub(crate) fn history_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let broadcast = worker.manifest.requires_permission("broadcast");
    let all_scope = broadcast
        && (params.get("scope").and_then(Value::as_str) == Some("all")
            || params.get("all").and_then(Value::as_bool) == Some(true));
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 200);
    let desc = params
        .get("order")
        .and_then(Value::as_str)
        .is_some_and(|o| o.eq_ignore_ascii_case("desc"));
    let msg_id_filter = params
        .get("message_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut sql = String::from(
        "SELECT event_id, platform, login_id, channel_id, group_id, user_id, message_id, text, timestamp, received_at, self_id, payload FROM messages WHERE 1=1",
    );
    let mut args: Vec<SqlVal> = Vec::new();
    if all_scope {
        if let Some(group) = params
            .get("group_id")
            .or_else(|| params.get("group"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            sql.push_str(" AND group_id = ?");
            args.push(SqlVal::Text(group.to_string()));
        }
        if let Some(ch) = params
            .get("channel_id")
            .or_else(|| params.get("channel"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if ch.starts_with("private:") {
                let bare = crate::receipts::strip_private_prefix(ch);
                sql.push_str(" AND (channel_id = ? OR channel_id = ?)");
                args.push(SqlVal::Text(ch.to_string()));
                args.push(SqlVal::Text(bare.to_string()));
            } else {
                sql.push_str(" AND channel_id = ?");
                args.push(SqlVal::Text(ch.to_string()));
            }
        }
        if let Some(platform) = params
            .get("platform")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            sql.push_str(" AND platform = ?");
            args.push(SqlVal::Text(platform.to_ascii_lowercase()));
        }
        if let Some(login) = params
            .get("login_id")
            .or_else(|| params.get("login"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            sql.push_str(" AND login_id = ?");
            args.push(SqlVal::Text(login.to_string()));
        }
    } else if let Some(group) = grant.group_id.as_deref().filter(|g| !g.is_empty()) {
        if let Some(req) = params.get("group_id").and_then(Value::as_str)
            && !req.is_empty()
            && req != group
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "history query outside grant group",
            ));
        }
        if let Some(req_ch) = params
            .get("channel_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            && req_ch != group
            && req_ch != grant.channel_id
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "history query outside grant channel",
            ));
        }
        sql.push_str(" AND group_id = ?");
        args.push(SqlVal::Text(group.to_string()));
    } else {
        let req_ch = params
            .get("channel_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(req) = req_ch {
            let grant_peer = crate::receipts::strip_private_prefix(&grant.channel_id);
            let req_peer = crate::receipts::strip_private_prefix(req);
            let same_conv = req == grant.channel_id
                || (!grant.channel_id.is_empty()
                    && grant.group_id.is_none()
                    && req_peer == grant_peer);
            if !same_conv && !(grant.topic == "init" && grant.channel_id.is_empty()) {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history query outside grant channel",
                ));
            }
        }
        let effective_ch = req_ch.unwrap_or(&grant.channel_id);
        if !effective_ch.is_empty() {
            if effective_ch.starts_with("private:") {
                let bare = crate::receipts::strip_private_prefix(effective_ch);
                sql.push_str(" AND (channel_id = ? OR channel_id = ?)");
                args.push(SqlVal::Text(effective_ch.to_string()));
                args.push(SqlVal::Text(bare.to_string()));
            } else {
                sql.push_str(" AND channel_id = ?");
                args.push(SqlVal::Text(effective_ch.to_string()));
            }
        } else if msg_id_filter.is_none() {
            return Err(ProtoError::new(
                "bad_params",
                "history query needs channel context or message_id",
            ));
        }
    }
    if !all_scope && !grant.login_id.is_empty() {
        sql.push_str(" AND login_id = ?");
        args.push(SqlVal::Text(grant.login_id.clone()));
    }
    if let Some(mid) = &msg_id_filter {
        sql.push_str(" AND message_id = ?");
        args.push(SqlVal::Text(mid.clone()));
    }
    if let Some(user) = params
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        sql.push_str(" AND user_id = ?");
        args.push(SqlVal::Text(user.to_string()));
    }
    if let Some(keyword) = params
        .get("keyword")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        for term in keyword.split_whitespace().take(8) {
            let escaped = term
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            sql.push_str(" AND text LIKE ? ESCAPE '\\'");
            args.push(SqlVal::Text(format!("%{escaped}%")));
        }
    }
    if let Some(since) = params.get("since").and_then(Value::as_i64) {
        sql.push_str(" AND timestamp >= ?");
        args.push(SqlVal::Int(since));
    }
    if let Some(after) = params.get("after").and_then(Value::as_i64) {
        sql.push_str(" AND timestamp > ?");
        args.push(SqlVal::Int(after));
    }
    if let Some(before) = params.get("before").and_then(Value::as_i64) {
        sql.push_str(" AND timestamp < ?");
        args.push(SqlVal::Int(before));
    }
    if let Some(until) = params.get("until").and_then(Value::as_i64) {
        sql.push_str(" AND timestamp < ?");
        args.push(SqlVal::Int(until));
    }
    sql.push_str(if desc {
        " ORDER BY timestamp DESC, id DESC LIMIT ?"
    } else {
        " ORDER BY timestamp ASC, id ASC LIMIT ?"
    });
    args.push(SqlVal::Int(limit as i64));
    let rows = app
        .db
        .query(&sql, &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let messages: Vec<Value> = rows.iter().map(|r| {
        let raw: Value = serde_json::from_str(r[11].as_str()).unwrap_or(Value::Null);
        let raw_content = raw.pointer("/message/content").and_then(Value::as_str)
            .or_else(|| raw.get("content").and_then(Value::as_str)).unwrap_or("");
        let text = r[7].as_str();
        let content = if raw_content.is_empty() { text } else { raw_content };
        let segments = if !content.is_empty() {
            crate::satori::parse_content(content).1
        } else {
            Value::Array(Vec::new())
        };
        json!({
            "event_id": r[0].as_str(), "platform": r[1].as_str(), "login_id": r[2].as_str(),
            "channel_id": r[3].as_str(), "group_id": r[4].as_str(), "user_id": r[5].as_str(),
            "message_id": r[6].as_str(), "text": text, "timestamp": r[8].as_i64(), "received_at": r[9].as_i64(),
            "self_id": r[10].as_str(), "content": content, "segments": segments,
        })
    }).collect();
    Ok(json!({
        "messages": messages,
        "count": messages.len(),
        "scope": if all_scope { "all" } else if grant.group_id.is_some() { "group" } else { "conversation" },
    }))
}

/// 长期记忆全文检索（插件服务）：权限 history_read；作用域强制绑定授权——群聊只能搜本群，
/// 私聊只能搜本对话，并绑定调用账号 login_id；无范围的 init 授权才允许全局检索。
pub(crate) async fn history_search(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let broadcast = worker.manifest.requires_permission("broadcast");
    let all_scope = broadcast
        && (params.get("scope").and_then(Value::as_str) == Some("all")
            || params.get("all").and_then(Value::as_bool) == Some(true));
    let mut sp = crate::search::SearchParams::from_value(&params);
    if all_scope {
        // 全量模式显式开启（需 broadcast 权限）：允许跨群/私聊/账号检索，
        // 仍支持 group_id/channel_id/platform/login_id 等筛选。
    } else if let Some(group) = grant.group_id.as_deref().filter(|g| !g.is_empty()) {
        if let Some(req) = sp.group_id.as_deref().filter(|g| !g.is_empty())
            && req != group
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "history search outside grant group",
            ));
        }
        if let Some(req_ch) = sp.channel_id.as_deref().filter(|s| !s.is_empty())
            && req_ch != group
            && req_ch != grant.channel_id
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "history search outside grant channel",
            ));
        }
        sp.group_id = Some(group.to_string());
        sp.channel_id = None;
    } else {
        let req_ch = sp.channel_id.clone().filter(|s| !s.is_empty());
        if let Some(req) = &req_ch {
            let grant_peer = crate::receipts::strip_private_prefix(&grant.channel_id);
            let req_peer = crate::receipts::strip_private_prefix(req);
            let same_conv = req == &grant.channel_id
                || (!grant.channel_id.is_empty()
                    && grant.group_id.is_none()
                    && req_peer == grant_peer);
            if !same_conv && !(grant.topic == "init" && grant.channel_id.is_empty()) {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history search outside grant channel",
                ));
            }
        }
        if grant.channel_id.is_empty() {
            if grant.topic != "init" {
                return Err(ProtoError::new(
                    "bad_params",
                    "history search needs channel context",
                ));
            }
            sp.channel_id = req_ch;
        } else {
            let mut chans = vec![grant.channel_id.clone()];
            if grant.channel_id.starts_with("private:") {
                let bare = crate::receipts::strip_private_prefix(&grant.channel_id).to_string();
                if !bare.is_empty() && bare != grant.channel_id {
                    chans.push(bare);
                }
            }
            sp.channel_ids = chans;
            sp.channel_id = None;
        }
    }
    if !all_scope && !grant.login_id.is_empty() {
        if let Some(req) = sp.login_id.as_deref().filter(|s| !s.is_empty())
            && req != grant.login_id
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "history search outside grant login",
            ));
        }
        sp.login_id = Some(grant.login_id.clone());
    }
    if let Some(platform) = sp.platform.take() {
        sp.platform = Some(platform.to_ascii_lowercase());
    }
    sp.limit = sp.limit.clamp(1, 50);
    sp.offset = sp.offset.min(300);
    let index = app.search.clone();
    let out = tokio::task::spawn_blocking(move || index.search(&sp))
        .await
        .map_err(|e| ProtoError::new("search_failed", format!("search task failed: {e}")))?
        .map_err(|e| ProtoError::new("bad_params", e))?;
    Ok(out)
}

pub(crate) fn text_corpus(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let broadcast = worker.manifest.requires_permission("broadcast");
    let since = params.get("since").and_then(Value::as_i64).unwrap_or(0);
    let until = params
        .get("until")
        .and_then(Value::as_i64)
        .unwrap_or(crate::util::now_secs() + 1);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20000)
        .clamp(1, 50000) as i64;
    let req_group = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_user = params
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut sql = String::from(
        "SELECT text FROM messages WHERE timestamp >= ? AND timestamp < ? AND user_id != ? AND text != ''",
    );
    let mut args = vec![
        SqlVal::Int(since),
        SqlVal::Int(until),
        SqlVal::Text(grant.self_id.clone()),
    ];
    if !grant.login_id.is_empty() {
        sql.push_str(" AND login_id = ?");
        args.push(SqlVal::Text(grant.login_id.clone()));
    }
    if broadcast {
        if let Some(group) = &req_group {
            sql.push_str(" AND group_id = ?");
            args.push(SqlVal::Text(group.clone()));
        }
    } else if let Some(group) = &grant.group_id {
        if let Some(req) = &req_group
            && req != group
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "corpus query outside grant group",
            ));
        }
        sql.push_str(" AND group_id = ?");
        args.push(SqlVal::Text(group.clone()));
    } else {
        if req_group.is_some() {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "corpus query outside grant channel",
            ));
        }
        sql.push_str(" AND channel_id = ?");
        args.push(SqlVal::Text(grant.channel_id.clone()));
    }
    if let Some(user) = &req_user {
        sql.push_str(" AND user_id = ?");
        args.push(SqlVal::Text(user.clone()));
    }
    sql.push_str(" ORDER BY timestamp DESC LIMIT ?");
    args.push(SqlVal::Int(limit));
    let rows = app
        .db
        .query(&sql, &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let mut texts: Vec<String> = Vec::new();
    let mut bytes = 0usize;
    let mut truncated = false;
    for row in rows {
        let text = row
            .first()
            .map(|v| v.as_str().to_string())
            .unwrap_or_default();
        if text.is_empty() {
            continue;
        }
        if bytes + text.len() > 512 * 1024 {
            truncated = true;
            break;
        }
        bytes += text.len();
        texts.push(text);
    }
    Ok(serde_json::json!({"texts": texts, "count": texts.len(), "truncated": truncated}))
}

pub(crate) fn activity_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let group_id = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| grant.group_id.clone())
        .ok_or_else(|| ProtoError::new("bad_params", "group_id required"))?;
    let allowed = grant.group_id.as_deref() == Some(group_id.as_str())
        || grant.allowed_targets.iter().any(|t| t == &group_id)
        || worker.manifest.requires_permission("broadcast");
    if !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "activity query outside grant group",
        ));
    }
    let since = params
        .get("since")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let until = params
        .get("until")
        .and_then(Value::as_i64)
        .unwrap_or(crate::util::now_secs() + 1)
        .max(since);
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let broadcast = worker.manifest.requires_permission("broadcast");
    let query_login = if let Some(login) = req_login {
        if !grant.login_id.is_empty() && login != grant.login_id && !broadcast {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "activity query login outside grant",
            ));
        }
        login.to_string()
    } else {
        grant.login_id.clone()
    };
    let query_self = params
        .get("self_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| grant.self_id.clone());
    const DAY: i64 = 86_400;
    let mut merged: std::collections::BTreeMap<String, (i64, i64)> =
        std::collections::BTreeMap::new();
    let merge_row = |merged: &mut std::collections::BTreeMap<String, (i64, i64)>,
                     user: &str,
                     count: i64,
                     last: i64| {
        let entry = merged.entry(user.to_string()).or_insert((0, 0));
        entry.0 += count;
        if last > entry.1 {
            entry.1 = last;
        }
    };
    let full_lo = ((since + DAY - 1) / DAY) * DAY;
    let now = crate::util::now_secs();
    // 直到「此刻」或更晚时，当前天的日桶天然完整覆盖 [day_start, until)，无需再扫原表。
    let bucket_until = if until > now {
        until.max(now + 1)
    } else {
        until
    };
    let full_hi = if bucket_until > now {
        ((bucket_until + DAY - 1) / DAY) * DAY
    } else {
        (bucket_until / DAY) * DAY
    };
    let mut raw_ranges: Vec<(i64, i64)> = Vec::new();
    if full_lo < full_hi && since <= full_lo {
        let rows = app.db.query(
            "SELECT user_id, SUM(count), MAX(last_ts) FROM message_activity INDEXED BY idx_message_activity_cover
             WHERE login_id = ? AND group_id = ? AND user_id != ? AND day >= ? AND day < ?
             GROUP BY user_id",
            &[SqlVal::Text(query_login.clone()), SqlVal::Text(group_id.clone()), SqlVal::Text(query_self.clone()),
              SqlVal::Int(full_lo / DAY), SqlVal::Int(full_hi / DAY)],
        ).map_err(|e| ProtoError::new("db", e))?;
        for r in rows {
            merge_row(&mut merged, r[0].as_str(), r[1].as_i64(), r[2].as_i64());
        }
        if since < full_lo {
            raw_ranges.push((since, full_lo));
        }
        // 未来时间戳不在当前天之前的桶里，保持与原始查询一致的边界处理
        if full_hi < until {
            raw_ranges.push((full_hi, until));
        }
    } else if since < until {
        raw_ranges.push((since, until));
    }
    for (lo, hi) in raw_ranges {
        if lo >= hi {
            continue;
        }
        let mut args = vec![
            SqlVal::Text(group_id.clone()),
            SqlVal::Int(lo),
            SqlVal::Int(hi),
            SqlVal::Text(query_self.clone()),
        ];
        let mut sql = String::from(
            "SELECT user_id, COUNT(*), MAX(timestamp) FROM messages WHERE group_id = ? AND timestamp >= ? AND timestamp < ? AND user_id != ?",
        );
        if !query_login.is_empty() {
            sql.push_str(" AND login_id = ?");
            args.push(SqlVal::Text(query_login.clone()));
        }
        sql.push_str(" GROUP BY user_id");
        let rows = app
            .db
            .query(&sql, &args)
            .map_err(|e| ProtoError::new("db", e))?;
        for r in rows {
            merge_row(&mut merged, r[0].as_str(), r[1].as_i64(), r[2].as_i64());
        }
    }
    let activity: Vec<Value> = merged
        .into_iter()
        .map(|(user, (count, last))| {
            serde_json::json!({
                "user_id": user, "count": count, "last": last,
            })
        })
        .collect();
    let mut result = serde_json::json!({"group_id": group_id, "since": since, "until": until, "activity": activity});
    if params.get("slots").and_then(Value::as_bool) == Some(true) {
        let mut args = vec![
            SqlVal::Text(group_id.clone()),
            SqlVal::Int(since),
            SqlVal::Int(until),
            SqlVal::Text(query_self.clone()),
        ];
        let mut sql = String::from(
            "SELECT DISTINCT timestamp / 600 FROM messages WHERE group_id = ? AND timestamp >= ? AND timestamp < ? AND user_id != ?",
        );
        if !query_login.is_empty() {
            sql.push_str(" AND login_id = ?");
            args.push(SqlVal::Text(query_login.clone()));
        }
        sql.push_str(" ORDER BY 1");
        let rows = app
            .db
            .query(&sql, &args)
            .map_err(|e| ProtoError::new("db", e))?;
        let slots: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.first().map(|v| v.as_i64() * 600))
            .collect();
        if let Some(obj) = result.as_object_mut() {
            obj.insert("slots".into(), serde_json::json!(slots));
        }
    }
    Ok(result)
}
pub(crate) async fn forward_read(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "message_read")?;
    let grant = require_grant(app, worker, &params)?;
    let forward_id = params
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let message_id = params
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if forward_id.is_empty() && message_id.is_empty() {
        return Err(ProtoError::new("bad_params", "id or message_id required"));
    }
    let channel = params
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&grant.channel_id)
        .to_string();
    if grant.topic != "init"
        && !grant.channel_id.is_empty()
        && channel != grant.channel_id
        && !grant.allowed_targets.iter().any(|t| t == &channel)
        && !worker.manifest.requires_permission("broadcast")
    {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "forward lookup outside grant channel",
        ));
    }
    let mut attempts: Vec<String> = Vec::new();
    if !message_id.is_empty() {
        attempts.push(format!("native:{message_id}"));
    }
    if !forward_id.is_empty() {
        attempts.push(forward_id.clone());
    }
    let mut last_error = String::new();
    let mut value: Option<Value> = None;
    for id in attempts {
        let mut body = json!({ "id": id });
        if !channel.is_empty() {
            body["channel_id"] = json!(channel);
        }
        match app
            .satori
            .call_api(&grant.login_id, "internal/get_forward", body)
            .await
        {
            Ok(found) => {
                value = Some(found);
                break;
            }
            Err(error) => last_error = error.message,
        }
    }
    let Some(value) = value else {
        return Err(ProtoError::new(
            "action_failed",
            if last_error.is_empty() {
                "forward read failed".into()
            } else {
                last_error
            },
        ));
    };
    let mut nodes = Vec::new();
    for item in value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let raw_content = item.get("content").and_then(Value::as_str).unwrap_or("");
        let (text, segments, reply_to) = crate::satori::parse_content(raw_content);
        if text.is_empty() && !segments.as_array().is_some_and(|items| !items.is_empty()) {
            continue;
        }
        let id = item
            .get("id")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let user = item
            .get("user")
            .cloned()
            .or_else(|| item.get("author").cloned())
            .unwrap_or(Value::Null);
        let created = item
            .get("created_at")
            .and_then(Value::as_i64)
            .or_else(|| item.get("time").and_then(Value::as_i64))
            .unwrap_or(0);
        nodes.push(json!({
            "message_id": id,
            "user": user,
            "time": created,
            "text": text,
            "segments": segments,
            "reply_to": reply_to,
        }));
    }
    Ok(json!({ "ok": true, "nodes": nodes }))
}

pub(crate) async fn message_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "message_read")?;
    let grant = require_grant(app, worker, &params)?;
    let message_id = params
        .get("message_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "message_id required"))?;
    let channel = params
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&grant.channel_id);
    if grant.topic != "init"
        && !grant.channel_id.is_empty()
        && channel != grant.channel_id
        && !grant.allowed_targets.iter().any(|t| t == channel)
        && !worker.manifest.requires_permission("broadcast")
    {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "message lookup outside grant channel",
        ));
    }
    let mut body = json!({"message_id": message_id});
    if !channel.is_empty() {
        body["channel_id"] = json!(channel);
    }
    match app
        .satori
        .call_api(&grant.login_id, "message.get", body)
        .await
    {
        Ok(value) => {
            let message = if let Some(arr) = value.as_array() {
                arr.first().cloned().unwrap_or(Value::Null)
            } else {
                value.clone()
            };
            let content = message.get("content").and_then(Value::as_str).unwrap_or("");
            let (text, segments, reply_to) = crate::satori::parse_content(content);
            Ok(
                json!({"message": message, "text": text, "segments": segments, "reply_to": reply_to}),
            )
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}
