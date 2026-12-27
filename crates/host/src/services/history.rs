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

pub(crate) fn stats_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let now = crate::util::now_secs();
    let since = params
        .get("since")
        .and_then(Value::as_i64)
        .unwrap_or(now - 7 * 86400);
    let before = params
        .get("before")
        .and_then(Value::as_i64)
        .unwrap_or(now + 1);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 100) as i64;
    let detail = params
        .get("detail")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let broadcast = worker.manifest.requires_permission("broadcast");
    let scope_param = params.get("scope").and_then(Value::as_str).unwrap_or("");
    let scope_all = scope_param == "all";
    let scope_user = scope_param == "user";
    if scope_all && !broadcast {
        return Err(ProtoError::new(
            "permission_denied",
            "all-group stats requires broadcast permission",
        ));
    }
    let mut req_user = params
        .get("user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if scope_user && req_user.is_none() {
        req_user = Some(grant.actor.user_id.clone());
    }
    if let Some(user) = &req_user
        && !broadcast
        && user != &grant.actor.user_id
    {
        return Err(ProtoError::new(
            "permission_denied",
            "stats for another user requires broadcast",
        ));
    }
    let cross_scope = scope_all || scope_user;
    let catalog = app.platform_catalog();
    let peer_channel: Option<String> = match (
        params
            .get("peer_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        params.get("target_kind").and_then(Value::as_str),
    ) {
        (Some(peer), Some(kind)) => {
            let kind = ConversationKind::parse(kind).unwrap_or(ConversationKind::Group);
            let platform_raw = params
                .get("platform")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&grant.platform);
            let platform = catalog.canonical_or_lower(platform_raw);
            Some(match catalog.profile(&platform) {
                Some(profile) => profile.wire_channel(kind, peer),
                None => match kind {
                    ConversationKind::Group => peer.to_string(),
                    ConversationKind::Private => strip_private_prefix(peer).to_string(),
                },
            })
        }
        _ => None,
    };
    if let Some(ch) = peer_channel.as_deref()
        && !broadcast
    {
        let same = ch == grant.channel_id
            || grant.group_id.as_deref() == Some(ch)
            || (grant.group_id.is_none()
                && strip_private_prefix(ch) == strip_private_prefix(&grant.channel_id));
        if !same {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "stats query outside grant channel",
            ));
        }
    }
    let login_filter = if broadcast {
        params
            .get("login_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| grant.login_id.clone())
    } else {
        grant.login_id.clone()
    };
    let mut where_sql = String::from("WHERE timestamp >= ? AND timestamp < ?");
    let mut args = vec![SqlVal::Int(since), SqlVal::Int(before)];
    if !login_filter.is_empty() {
        where_sql.push_str(" AND login_id = ?");
        args.push(SqlVal::Text(login_filter.clone()));
    }
    let mut scope_group: Option<String> = None;
    if let Some(channel) = peer_channel.as_deref() {
        where_sql.push_str(" AND channel_id = ?");
        args.push(SqlVal::Text(channel.to_string()));
        scope_group = params
            .get("group_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                if params
                    .get("target_kind")
                    .and_then(Value::as_str)
                    .and_then(ConversationKind::parse)
                    == Some(ConversationKind::Group)
                {
                    Some(channel.to_string())
                } else {
                    None
                }
            });
    } else if cross_scope {
        // 跨群：只看本登录账号下的群消息，不再限定当前群。
        where_sql.push_str(" AND group_id != ''");
        if scope_all
            && let Some(group) = params
                .get("group_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        {
            where_sql.push_str(" AND group_id = ?");
            args.push(SqlVal::Text(group.to_string()));
            scope_group = Some(group.to_string());
        }
    } else if let Some(group) = &grant.group_id {
        if let Some(req) = params.get("group_id").and_then(Value::as_str)
            && req != group
        {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "stats query outside grant group",
            ));
        }
        where_sql.push_str(" AND group_id = ?");
        args.push(SqlVal::Text(group.clone()));
        scope_group = Some(group.clone());
    } else {
        let req = params
            .get("channel_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let channel = req.unwrap_or(&grant.channel_id);
        if !grant.channel_id.is_empty() && channel != grant.channel_id {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "stats query outside grant channel",
            ));
        }
        where_sql.push_str(" AND channel_id = ?");
        args.push(SqlVal::Text(channel.to_string()));
    }
    if !grant.self_id.is_empty() {
        where_sql.push_str(" AND user_id != ?");
        args.push(SqlVal::Text(grant.self_id.clone()));
    }
    if let Some(user) = &req_user {
        where_sql.push_str(" AND user_id = ?");
        args.push(SqlVal::Text(user.clone()));
    }
    let total = app
        .db
        .query(&format!("SELECT COUNT(*) FROM messages {where_sql}"), &args)
        .map_err(|e| ProtoError::new("db", e))?
        .first()
        .and_then(|r| r.first())
        .map(|v| v.as_i64())
        .unwrap_or(0);
    let mut user_args = args.clone();
    user_args.push(SqlVal::Int(limit));
    let by_user_rows = app.db.query(&format!("SELECT user_id, COUNT(*) AS c FROM messages {where_sql} GROUP BY user_id ORDER BY c DESC LIMIT ?"), &user_args)
        .map_err(|e| ProtoError::new("db", e))?;
    let by_user: Vec<Value> = by_user_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let by_day_rows = app.db.query(&format!("SELECT date(timestamp, 'unixepoch', '+8 hours') AS day, COUNT(*) AS c FROM messages {where_sql} GROUP BY day ORDER BY day ASC"), &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let by_day: Vec<Value> = by_day_rows
        .iter()
        .map(|r| json!({"day": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let hour_rows = app.db.query(&format!("SELECT strftime('%H', timestamp, 'unixepoch', '+8 hours') AS hour, COUNT(*) AS c FROM messages {where_sql} GROUP BY hour ORDER BY hour ASC"), &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let by_hour: Vec<Value> = hour_rows
        .iter()
        .map(|r| json!({"hour": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let mut out = json!({"since": since, "before": before, "total": total, "by_user": by_user, "by_day": by_day, "by_hour": by_hour});
    if !detail {
        return Ok(out);
    }

    // ---------- 详细指标（V1 对齐） ----------
    let backfilled = app.db.stats_backfill_done();
    let chars_expr = if backfilled {
        "msg_chars"
    } else {
        "CASE WHEN msg_chars > 0 THEN msg_chars ELSE LENGTH(COALESCE(text,'')) END"
    };
    let pure_expr = if backfilled {
        "CASE WHEN image_count = 0 AND is_anim = 0 AND msg_chars > 0 THEN 1 ELSE 0 END"
    } else {
        "CASE WHEN image_count = 0 AND is_anim = 0 AND (msg_chars > 0 OR LENGTH(COALESCE(text,'')) > 0) THEN 1 ELSE 0 END"
    };
    // 用户明细（rank_by 决定排行列，避免先按消息数截断漏掉高字数/高表情用户）
    let rank_expr = match params
        .get("rank_by")
        .and_then(Value::as_str)
        .unwrap_or("count")
    {
        "chars" => format!("SUM({chars_expr})"),
        "text_count" => format!("SUM({pure_expr})"),
        "emoji" => "SUM(face_count + is_anim)".to_string(),
        "reply_given" => "SUM(CASE WHEN reply_user != '' THEN 1 ELSE 0 END)".to_string(),
        _ => "COUNT(*)".to_string(),
    };
    let mut dargs = args.clone();
    dargs.push(SqlVal::Int(limit));
    let rows = app.db.query(&format!(
        "SELECT user_id, COUNT(*), COALESCE(SUM({chars_expr}),0), COALESCE(SUM({pure_expr}),0), COALESCE(SUM(face_count + is_anim),0), COALESCE(SUM(CASE WHEN reply_user != '' THEN 1 ELSE 0 END),0) FROM messages {where_sql} GROUP BY user_id ORDER BY {rank_expr} DESC LIMIT ?"
    ), &dargs).map_err(|e| ProtoError::new("db", e))?;
    let mut users: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "user_id": r[0].as_str(), "count": r[1].as_i64(), "chars": r[2].as_i64(),
                "text_count": r[3].as_i64(), "emoji": r[4].as_i64(), "reply_given": r[5].as_i64(),
            })
        })
        .collect();
    // 艾特表
    let mlog = if login_filter.is_empty() {
        String::new()
    } else {
        " AND login_id = ?".to_string()
    };
    let mut margs = vec![SqlVal::Int(since), SqlVal::Int(before)];
    if !login_filter.is_empty() {
        margs.push(SqlVal::Text(login_filter.clone()));
    }
    let mut mwhere = format!("WHERE ts >= ? AND ts < ?{mlog}");
    if let Some(group) = &scope_group {
        mwhere.push_str(" AND group_id = ?");
        margs.push(SqlVal::Text(group.clone()));
    } else if cross_scope {
        // 跨群不加群限制
    } else {
        mwhere.push_str(" AND channel_id = ?");
        margs.push(SqlVal::Text(grant.channel_id.clone()));
    }
    let self_id = grant.self_id.clone();
    if !self_id.is_empty() {
        mwhere.push_str(" AND from_user != ?");
        margs.push(SqlVal::Text(self_id.clone()));
    }
    let mention_given_rows = app.db.query(&format!("SELECT from_user, COUNT(*) FROM message_mentions {mwhere} GROUP BY from_user ORDER BY 2 DESC LIMIT ?"), &{ let mut a = margs.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let mention_given: Vec<Value> = mention_given_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let mut mrecv_where = mwhere.clone();
    if !self_id.is_empty() {
        mrecv_where.push_str(" AND to_user != ?");
        margs.push(SqlVal::Text(self_id.clone()));
    }
    let mention_received_rows = app.db.query(&format!("SELECT to_user, COUNT(*) FROM message_mentions {mrecv_where} GROUP BY to_user ORDER BY 2 DESC LIMIT ?"), &{ let mut a = margs.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let mention_received: Vec<Value> = mention_received_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    // 回复榜
    let reply_given_rows = app.db.query(&format!("SELECT user_id, COUNT(*) FROM messages {where_sql} AND reply_user != '' GROUP BY user_id ORDER BY 2 DESC LIMIT ?"), &{ let mut a = args.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let reply_given: Vec<Value> = reply_given_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let reply_received_rows = app.db.query(&format!("SELECT reply_user, COUNT(*) FROM messages {where_sql} AND reply_user != '' GROUP BY reply_user ORDER BY 2 DESC LIMIT ?"), &{ let mut a = args.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let reply_received: Vec<Value> = reply_received_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    // 合并进用户明细
    let mut gmap: std::collections::HashMap<String, i64> = mention_given
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    let mut rmap: std::collections::HashMap<String, i64> = mention_received
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    let mut g2map: std::collections::HashMap<String, i64> = reply_given
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    let mut r2map: std::collections::HashMap<String, i64> = reply_received
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    for u in users.iter_mut() {
        let uid = u
            .get("user_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        u["mention_given"] = json!(gmap.remove(&uid).unwrap_or(0));
        u["mention_received"] = json!(rmap.remove(&uid).unwrap_or(0));
        u["reply_given"] = json!(g2map.remove(&uid).unwrap_or(0));
        u["reply_received"] = json!(r2map.remove(&uid).unwrap_or(0));
    }
    // 消息类型
    let type_rows = app.db.query(&format!(
        "SELECT COALESCE(SUM({pure_expr}),0), COALESCE(SUM(image_count - is_anim),0), COALESCE(SUM(is_voice),0), COALESCE(SUM(is_video),0), COALESCE(SUM(is_anim),0), COALESCE(SUM(face_count),0) FROM messages {where_sql}"
    ), &args).map_err(|e| ProtoError::new("db", e))?;
    let types = type_rows
        .first()
        .map(|r| {
            json!({
                "text": r[0].as_i64(), "image": r[1].as_i64(), "voice": r[2].as_i64(),
                "video": r[3].as_i64(), "anim_emoji": r[4].as_i64(), "face": r[5].as_i64(),
            })
        })
        .unwrap_or_else(|| json!({"text":0,"image":0,"voice":0,"video":0,"anim_emoji":0,"face":0}));
    // 按日趋势（完整指标）
    let trend_rows = app.db.query(&format!(
        "SELECT date(timestamp, 'unixepoch', '+8 hours') d, COUNT(*), COALESCE(SUM({chars_expr}),0), COALESCE(SUM({pure_expr}),0), COALESCE(SUM(face_count + is_anim),0), COALESCE(SUM(CASE WHEN reply_user != '' THEN 1 ELSE 0 END),0) FROM messages {where_sql} GROUP BY d ORDER BY d"
    ), &args).unwrap_or_default();
    let mut trend: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    for r in &trend_rows {
        trend.insert(r[0].as_str().to_string(), json!({
            "day": r[0].as_str(), "count": r[1].as_i64(), "chars": r[2].as_i64(), "text_count": r[3].as_i64(),
            "emoji": r[4].as_i64(), "reply_given": r[5].as_i64(), "mention_given": 0, "mention_received": 0, "reply_received": 0,
        }));
    }
    for (key, query, extra_args) in [
        (
            "mention_given",
            format!(
                "SELECT date(ts, 'unixepoch', '+8 hours') d, COUNT(*) FROM message_mentions {mwhere} GROUP BY d"
            ),
            margs.clone(),
        ),
        (
            "mention_received",
            format!(
                "SELECT date(ts, 'unixepoch', '+8 hours') d, COUNT(*) FROM message_mentions {mrecv_where} GROUP BY d"
            ),
            margs.clone(),
        ),
    ] {
        if let Ok(rows) = app.db.query(&query, &extra_args) {
            for r in rows {
                let day = r[0].as_str().to_string();
                let entry = trend.entry(day.clone()).or_insert_with(|| json!({"day": day, "count": 0, "chars": 0, "text_count": 0, "emoji": 0, "reply_given": 0, "mention_given": 0, "mention_received": 0, "reply_received": 0}));
                entry[key] = json!(r[1].as_i64());
            }
        }
    }
    if let Ok(rows) = app.db.query(&format!("SELECT date(timestamp, 'unixepoch', '+8 hours') d, COUNT(*) FROM messages {where_sql} AND reply_user != '' GROUP BY d"), &args) {
        for r in rows {
            let day = r[0].as_str().to_string();
            let entry = trend.entry(day.clone()).or_insert_with(|| json!({"day": day, "count": 0, "chars": 0, "text_count": 0, "emoji": 0, "reply_given": 0, "mention_given": 0, "mention_received": 0, "reply_received": 0}));
            entry["reply_received"] = json!(r[1].as_i64());
        }
    }
    let trend: Vec<Value> = trend.into_values().collect();
    let trend_type_rows = app.db.query(&format!(
        "SELECT date(timestamp, 'unixepoch', '+8 hours') d, COALESCE(SUM({pure_expr}),0), COALESCE(SUM(image_count - is_anim),0), COALESCE(SUM(is_voice),0), COALESCE(SUM(is_video),0), COALESCE(SUM(is_anim),0), COALESCE(SUM(face_count),0) FROM messages {where_sql} GROUP BY d ORDER BY d"
    ), &args).unwrap_or_default();
    let trend_types: Vec<Value> = trend_type_rows.iter().map(|r| json!({
        "day": r[0].as_str(), "text": r[1].as_i64(), "image": r[2].as_i64(), "voice": r[3].as_i64(),
        "video": r[4].as_i64(), "anim_emoji": r[5].as_i64(), "face": r[6].as_i64(),
    })).collect();
    // 禁言榜
    let bans = if let Some(group) = scope_group.as_ref().filter(|_| !cross_scope) {
        let rows = app.db.query(
            "SELECT user_id, operator_id, time, duration FROM member_bans WHERE guild_id = ? AND time >= ? ORDER BY user_id, time LIMIT 20000",
            &[SqlVal::Text(group.clone()), SqlVal::Int(since)],
        ).unwrap_or_default();
        let events: Vec<BanEvent> = rows
            .iter()
            .map(|r| BanEvent {
                user_id: r[0].as_str().to_string(),
                operator_id: r[1].as_str().to_string(),
                time: r[2].as_i64(),
                duration: r[3].as_i64(),
            })
            .collect();
        json!({
            "by_member": bans_tally(&events, since, before, true).rows.iter().map(|t| t.to_json()).collect::<Vec<_>>(),
            "by_operator": bans_tally(&events, since, before, false).rows.iter().map(|t| t.to_json()).collect::<Vec<_>>(),
            "unattributed": bans_tally(&events, since, before, false).unattributed,
            "cut_short": bans_tally(&events, since, before, true).cut_short,
            "ongoing": bans_tally(&events, since, before, true).ongoing,
        })
    } else {
        json!({"by_member": [], "by_operator": [], "unattributed": 0, "cut_short": 0, "ongoing": 0})
    };
    out["detail"] = json!({
        "users": users, "types": types, "trend": trend, "trend_types": trend_types,
        "mention_given": mention_given, "mention_received": mention_received,
        "reply_given": reply_given, "reply_received": reply_received,
        "bans": bans,
    });
    Ok(out)
}

#[derive(Clone)]
pub(crate) struct BanEvent {
    user_id: String,
    operator_id: String,
    time: i64,
    duration: i64,
}

#[derive(Clone, Default)]
pub(crate) struct BanTally {
    person_id: String,
    times: i64,
    secs: i64,
    longest: i64,
    declared: i64,
    undeclared: i64,
    unknown: i64,
}

impl BanTally {
    fn to_json(&self) -> Value {
        json!({"user_id": self.person_id, "times": self.times, "secs": self.secs, "longest": self.longest,
            "declared": self.declared, "undeclared": self.undeclared, "unknown": self.unknown})
    }
}

pub(crate) struct BanBoard {
    rows: Vec<BanTally>,
    unattributed: i64,
    cut_short: i64,
    ongoing: i64,
}

pub(crate) fn bans_tally(events: &[BanEvent], start: i64, end: i64, by_member: bool) -> BanBoard {
    let mut rows: std::collections::BTreeMap<String, BanTally> = std::collections::BTreeMap::new();
    let mut unattributed = 0i64;
    let mut cut_short = 0i64;
    let mut ongoing = 0i64;
    let mut i = 0usize;
    while i < events.len() {
        let mut j = i + 1;
        while j < events.len() && events[j].user_id == events[i].user_id {
            j += 1;
        }
        for k in i..j {
            let event = &events[k];
            if event.duration == 0 || event.time < start || event.time >= end {
                continue;
            }
            let next = if k + 1 < j {
                Some(&events[k + 1])
            } else {
                None
            };
            let real_end: Option<i64> = match event.duration {
                -1 => next.filter(|n| n.duration == 0).map(|n| n.time),
                declared => {
                    let expires = event.time.saturating_add(declared);
                    Some(next.map_or(expires, |n| n.time.min(expires)))
                }
            };
            let served = real_end.map(|re| (re.min(end) - event.time).max(0));
            let cut = match (event.duration, real_end) {
                (-1, _) | (_, None) => false,
                (declared, Some(re)) => re < event.time.saturating_add(declared),
            };
            let person = if by_member {
                event.user_id.clone()
            } else {
                if event.operator_id.is_empty()
                    || event.operator_id == "0"
                    || event.operator_id == event.user_id
                {
                    unattributed += 1;
                    continue;
                }
                event.operator_id.clone()
            };
            let row = rows.entry(person.clone()).or_insert_with(|| BanTally {
                person_id: person,
                ..Default::default()
            });
            row.times += 1;
            if cut {
                cut_short += 1;
            }
            if real_end.is_some_and(|re| re > end) {
                ongoing += 1;
            }
            if event.duration > 0 {
                row.declared += event.duration;
            } else {
                row.undeclared += 1;
            }
            match served {
                Some(secs) => {
                    row.secs += secs;
                    row.longest = row.longest.max(secs);
                }
                None => row.unknown += 1,
            }
        }
        i = j;
    }
    let mut rows: Vec<BanTally> = rows.into_values().collect();
    rows.sort_by(|a, b| b.times.cmp(&a.times).then_with(|| b.secs.cmp(&a.secs)));
    BanBoard {
        rows,
        unattributed,
        cut_short,
        ongoing,
    }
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
