#![allow(clippy::too_many_arguments, clippy::type_complexity, dead_code)]
use super::*;

#[derive(Debug, Clone)]
pub struct Target {
    pub channel: String,
    pub group_id: Option<String>,
    pub user_id: Option<String>,
    pub cross: bool,
    pub platform: String,
    pub login_id: String,
    pub kind: ConversationKind,
    pub peer: String,
}

impl Target {
    pub fn is_group(&self) -> bool {
        self.kind == ConversationKind::Group
    }
}

/// 解析目标并绑定显式发送账号：不跨账号隐式兜底；跨平台目标必须显式指定且唯一在线。
pub fn resolve_target(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    grant: &Grant,
    params: &Value,
) -> Result<Target, ProtoError> {
    let catalog = app.platform_catalog();
    let ctx = acumen_auth::ResolveContext {
        manifest_permissions: &worker.manifest.permissions,
        grant,
        catalog: &catalog,
    };
    let resolved = acumen_auth::resolve_target(&ctx, params)?;
    let mut login_id = resolved.login_id.clone();
    // 目标平台/账号与授权账号不同（显式跨平台或 allowed_targets）：只按目标平台/账号解析唯一在线连接。
    let same_as_grant = resolved.platform == grant.platform && login_id == grant.login_id;
    if !same_as_grant {
        if !login_id.is_empty() {
            let conn = app
                .satori
                .resolve_connection(&resolved.platform, "", &login_id)
                .map_err(|(code, msg)| ProtoError::new(code, msg))?;
            login_id = conn.login_id;
        } else {
            let conn = app
                .satori
                .resolve_connection(&resolved.platform, "", "")
                .map_err(|(code, msg)| ProtoError::new(code, msg))?;
            login_id = conn.login_id;
        }
    }
    Ok(Target {
        channel: resolved.channel,
        group_id: resolved.group_id,
        user_id: resolved.user_id,
        cross: resolved.cross,
        platform: resolved.platform,
        login_id,
        kind: resolved.kind,
        peer: resolved.peer,
    })
}

pub fn check_broadcast_scope(app: &App, grant: &Grant, target: &Target) -> Result<(), ProtoError> {
    if target.cross {
        if let Some(group) = &target.group_id
            && !app
                .config
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .global_filter
                .allows_target(&target.platform, group)
        {
            return Err(ProtoError::new(
                "scope_denied",
                "target group is blocked by global filter",
            ));
        }
        let _ = grant;
    }
    Ok(())
}

fn bind_grant_to_target(app: &App, grant: &Grant, target: &Target) -> Grant {
    let mut bound = grant.clone();
    if !target.login_id.is_empty() {
        bound.login_id = target.login_id.clone();
    }
    if !target.platform.is_empty() {
        bound.platform = target.platform.clone();
    }
    if let Some(conn) = app.satori.lookup_connection(&bound.login_id) {
        bound.adapter = conn.adapter;
        bound.self_id = conn.self_id;
        bound.session_id = conn.session_id;
        bound.session_epoch = conn.session_epoch;
    }
    bound
}

pub(crate) fn register_echo(
    app: &Arc<App>,
    receipt_id: &str,
    grant: &Grant,
    target: &Target,
    ids: &[String],
    text: &str,
    media_kind: &str,
) {
    let rec = acumen_outbox::EchoRecord {
        receipt_id: receipt_id.to_string(),
        login_id: grant.login_id.clone(),
        channel_id: target.channel.clone(),
        group_id: target.group_id.clone().unwrap_or_default(),
        message_ids: ids.to_vec(),
        text: text.to_string(),
        media_kind: media_kind.to_string(),
        ts_ms: now_ms() as i64,
        status: "sent".into(),
    };
    let echo = app.echo.clone();
    tokio::spawn(async move {
        echo.record(rec).await;
    });
}

pub fn idem_key(worker: &Arc<Worker>, grant: &Grant, target: &Target, op_id: &str) -> String {
    if op_id.is_empty() {
        String::new()
    } else {
        format!(
            "{}|{}|{}|{}",
            worker.package_id,
            if target.login_id.is_empty() {
                &grant.login_id
            } else {
                &target.login_id
            },
            target.channel,
            op_id
        )
    }
}

pub(crate) const IN_FLIGHT_RECONCILE_GRACE_MS: i64 = 300_000;

pub fn begin_receipt(
    app: &App,
    worker: &Arc<Worker>,
    grant: &Grant,
    target: &Target,
    text: &str,
    reply_to: Option<&str>,
    op_id: &str,
    idem: &str,
    media_kind: &str,
    media_size: i64,
) -> Result<(String, Option<Value>), ProtoError> {
    let req = BeginReceipt {
        receipt_id: acumen_outbox::new_receipt_id(),
        op_id: op_id.to_string(),
        idem_key: idem.to_string(),
        plugin_id: worker.package_id.clone(),
        feature: worker.feature.clone(),
        generation: worker.generation,
        channel_id: target.channel.clone(),
        group_id: target.group_id.clone().unwrap_or_default(),
        login_id: if target.login_id.is_empty() {
            grant.login_id.clone()
        } else {
            target.login_id.clone()
        },
        platform: target.platform.clone(),
        self_id: grant.self_id.clone(),
        actor_json: serde_json::to_string(&grant.actor).unwrap_or_default(),
        call_chain_json: serde_json::to_string(&grant.actor.call_chain).unwrap_or_default(),
        text: text.to_string(),
        reply_to: reply_to.unwrap_or("").to_string(),
        media_kind: media_kind.to_string(),
        media_size,
        session_id: grant.session_id.clone(),
        session_epoch: grant.session_epoch,
        track_since_ms: now_ms() as i64,
    };
    match app
        .outbox
        .begin_receipt(&req)
        .map_err(|e| ProtoError::new("db", e))?
    {
        BeginOutcome::New(id) => Ok((id, None)),
        BeginOutcome::Existing(existing) => {
            let id = existing
                .get("receipt_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Ok((id, Some(existing)))
        }
    }
}

pub(crate) fn mark(
    app: &App,
    receipt_id: &str,
    status: &str,
    ids: &[String],
    detail: &str,
    resolved: bool,
    next_reconcile: i64,
) -> Result<Option<Value>, ProtoError> {
    let parsed = SendStatus::parse(status).unwrap_or(SendStatus::Unknown);
    let action = match parsed {
        SendStatus::Confirmed => ReceiptAuditAction::Confirmed,
        SendStatus::Failed => ReceiptAuditAction::Failed,
        SendStatus::Partial => ReceiptAuditAction::Partial,
        SendStatus::Unknown => ReceiptAuditAction::Unknown,
        SendStatus::Unverified => ReceiptAuditAction::ReconcileAttempt,
        SendStatus::Pending => ReceiptAuditAction::Dispatched,
    };
    let out = app
        .outbox
        .mark_status(
            receipt_id,
            parsed,
            ids,
            detail,
            action,
            resolved,
            next_reconcile,
            "host",
        )
        .map_err(|e| ProtoError::new("db", e))?;
    // 任何状态落定都会清空 retry_payload，对应重试文件副本可立即回收。
    remove_retry_spool_entry(app, receipt_id);
    // 兼容旧控制台审计查询：新 receipt_audit 是全量审计源，同时镜像关键状态到 audit 表。
    if parsed == SendStatus::Failed {
        let _ = app.db.execute(
            "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
            &[
                SqlVal::Int(crate::util::now_secs()),
                SqlVal::Text("host".into()),
                SqlVal::Text("receipt.failed".into()),
                SqlVal::Text(format!("receipt_id={receipt_id} detail={detail}")),
            ],
        );
    }
    Ok(out)
}

pub fn mark_confirmed_by_reconcile(
    app: &App,
    receipt_id: &str,
    ids: &[String],
    detail: &str,
) -> Result<Option<Value>, ProtoError> {
    let out = app
        .outbox
        .mark_status(
            receipt_id,
            SendStatus::Confirmed,
            ids,
            detail,
            ReceiptAuditAction::ConfirmedByReconcile,
            true,
            0,
            "reconcile",
        )
        .map_err(|e| ProtoError::new("db", e))?;
    remove_retry_spool_entry(app, receipt_id);
    let _ = app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            SqlVal::Int(crate::util::now_secs()),
            SqlVal::Text("reconcile".into()),
            SqlVal::Text("receipt.reconciled".into()),
            SqlVal::Text(format!("receipt_id={receipt_id} detail={detail}")),
        ],
    );
    Ok(out)
}

pub(crate) fn reconcile_gate() -> &'static crate::gate::KeyedGate {
    static GATE: OnceLock<crate::gate::KeyedGate> = OnceLock::new();
    GATE.get_or_init(crate::gate::KeyedGate::start)
}

pub async fn reconcile(app: &Arc<App>, receipt_id: &str) -> Result<Value, String> {
    let Some(existing) = by_id(app, receipt_id) else {
        return Err(format!("receipt {receipt_id} not found"));
    };
    if existing.get("status").and_then(Value::as_str) == Some("sent") {
        return Ok(existing);
    }
    let rows = reconcile_many(app, &[receipt_id.to_string()], true).await?;
    rows.into_iter()
        .find(|r| r.get("receipt_id").and_then(Value::as_str) == Some(receipt_id))
        .or_else(|| by_id(app, receipt_id))
        .ok_or_else(|| format!("receipt {receipt_id} not found"))
}

pub async fn retry_failed(app: &Arc<App>, receipt_id: &str) -> Result<Value, String> {
    // 与手动核对一致：只查询、绝不重发；找不到保持原状态，不再把 failed 来回改成 unknown 造成闪烁与假失败循环。
    reconcile(app, receipt_id).await
}

pub(crate) struct Patch {
    receipt_id: String,
    status: String,
    ids_json: String,
    detail: String,
    attempts: i64,
    next_reconcile: i64,
    resolved_at: i64,
    dismissed_at: i64,
}

pub(crate) fn apply_patch_to_json(v: &mut Value, p: &Patch) {
    v["status"] = json!(p.status);
    v["message_ids"] = serde_json::from_str::<Value>(&p.ids_json).unwrap_or_else(|_| json!([]));
    v["detail"] = json!(p.detail);
    v["reconcile_attempts"] = json!(p.attempts);
    v["next_reconcile"] = json!(p.next_reconcile);
    v["resolved_at"] = json!(p.resolved_at);
    v["dismissed_at"] = json!(p.dismissed_at);
}

pub async fn reconcile_many(
    app: &Arc<App>,
    ids: &[String],
    manual: bool,
) -> Result<Vec<Value>, String> {
    let mut sorted_ids: Vec<String> = ids.iter().filter(|s| !s.is_empty()).cloned().collect();
    sorted_ids.sort();
    sorted_ids.dedup();
    if sorted_ids.is_empty() {
        return Ok(Vec::new());
    }

    // 每条回执单飞票据由 actor 排队发放（按 ID 排序避免死锁），不持有锁守卫跨 await。
    let _ticket = reconcile_gate().acquire_many(&sorted_ids).await;
    reconcile_many_locked(app, &sorted_ids, manual).await
}

pub(crate) async fn reconcile_many_locked(
    app: &Arc<App>,
    sorted_ids: &[String],
    manual: bool,
) -> Result<Vec<Value>, String> {
    let placeholders = sorted_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let params: Vec<SqlVal> = sorted_ids.iter().map(|s| SqlVal::Text(s.clone())).collect();
    let raw = app
        .db
        .query(
            &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE receipt_id IN ({placeholders})"),
            &params,
        )
        .map_err(|e| e.to_string())?;
    let mut all_by_id: HashMap<String, Value> = HashMap::with_capacity(raw.len());
    for row in &raw {
        if let Some(v) = row_to_json(row)
            && let Some(id) = v.get("receipt_id").and_then(Value::as_str)
        {
            all_by_id.insert(id.to_string(), v);
        }
    }

    let mut targets: Vec<Value> = Vec::new();
    for id in sorted_ids {
        let Some(v) = all_by_id.get(id) else { continue };
        let status = v.get("status").and_then(Value::as_str).unwrap_or("");
        let dismissed = v.get("dismissed_at").and_then(Value::as_i64).unwrap_or(0) > 0;
        if status == "sent" {
            continue;
        }
        // 宿主后台重投队列拥有的 pending 记录绝不能由对账改写状态或当成 unknown 核对。
        if v.get("retry_pending")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        if !manual && (dismissed || !matches!(status, "pending" | "unknown")) {
            continue;
        }
        if !manual && status == "pending" {
            let due = v.get("next_reconcile").and_then(Value::as_i64).unwrap_or(0);
            if due > now_ms() as i64 {
                continue;
            }
        }
        targets.push(v.clone());
    }

    let mut resolved: HashMap<String, String> = HashMap::new();

    // 1) 已有 message_id 线索（如 satori-qq 超时错误里带出的内核 msgId）：优先 O(1) message.get 精确点查。
    let mut hint_tasks: Vec<(String, String, String, String)> = Vec::new();
    for t in &targets {
        let rid = t
            .get("receipt_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let lid = t
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cid = t
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if lid.is_empty() || cid.is_empty() {
            continue;
        }
        if let Some(ids) = t.get("message_ids").and_then(Value::as_array) {
            for mid in ids
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .take(4)
            {
                hint_tasks.push((rid.clone(), lid.clone(), cid.clone(), mid.to_string()));
            }
        }
    }
    if !hint_tasks.is_empty() {
        let hint_results =
            futures_util::stream::iter(hint_tasks.into_iter().map(|(rid, lid, cid, mid)| {
                let app = app.clone();
                async move {
                    let found = app
                        .satori
                        .get_message(&lid, &cid, &mid)
                        .await
                        .ok()
                        .flatten();
                    (rid, mid, found)
                }
            }))
            .buffer_unordered(6)
            .collect::<Vec<_>>()
            .await;
        for (rid, _mid, found) in hint_results {
            if resolved.contains_key(&rid) {
                continue;
            }
            let Some(msg) = found else { continue };
            let Some(cand) = Candidate::from_value(&msg) else {
                continue;
            };
            let Some(t) = targets
                .iter()
                .find(|t| t.get("receipt_id").and_then(Value::as_str) == Some(rid.as_str()))
            else {
                continue;
            };
            if candidate_matches(&cand, t, true) {
                resolved.insert(rid, cand.id);
            }
        }
    }

    // 2) 其余按 (login_id, channel_id) 分组：每个群/私聊只拉一次窗口（必要时翻页），不再 N 条回执打 N 次 HTTP。
    let mut groups: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for t in &targets {
        let rid = t.get("receipt_id").and_then(Value::as_str).unwrap_or("");
        if resolved.contains_key(rid) {
            continue;
        }
        let lid = t
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cid = t
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        groups.entry((lid, cid)).or_default().push(t.clone());
    }

    let group_results =
        futures_util::stream::iter(groups.into_iter().map(|((lid, cid), mut rows)| {
            let app = app.clone();
            async move {
                rows.sort_by_key(|r| {
                    (
                        r.get("sent_after_ms").and_then(Value::as_i64).unwrap_or(0),
                        r.get("created_at").and_then(Value::as_i64).unwrap_or(0),
                    )
                });
                let (items, online, fetch_err) =
                    fetch_channel_window(&app, &lid, &cid, &rows).await;
                (lid, cid, rows, items, online, fetch_err)
            }
        }))
        .buffer_unordered(6)
        .collect::<Vec<_>>()
        .await;

    let mut group_meta: HashMap<(String, String), (bool, Option<String>)> = HashMap::new();
    let mut group_candidates: Vec<(
        String,
        String,
        Vec<Value>,
        Vec<Candidate>,
        bool,
        Option<String>,
    )> = Vec::new();
    for (lid, cid, rows, items, online, fetch_err) in group_results {
        let mut cands: Vec<Candidate> = items.iter().filter_map(Candidate::from_value).collect();
        cands.sort_by(|a, b| (a.ts_ms, &a.id).cmp(&(b.ts_ms, &b.id)));
        group_meta.insert((lid.clone(), cid.clone()), (online, fetch_err.clone()));
        group_candidates.push((lid, cid, rows, cands, online, fetch_err));
    }
    group_candidates.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));

    // 已确认归属其它已送达回执的消息不可重复认领。
    let mut claimed: HashSet<String> = HashSet::new();
    if let Ok(rows) = app.db.query(
        "SELECT message_ids FROM receipts WHERE status = 'sent' AND updated_at >= ? LIMIT 4000",
        &[SqlVal::Int(now_secs() - 86400)],
    ) {
        for r in rows {
            if let Ok(arr) =
                serde_json::from_str::<Vec<String>>(r.first().map(SqlVal::as_str).unwrap_or("[]"))
            {
                for id in arr {
                    if !id.is_empty() {
                        claimed.insert(id);
                    }
                }
            }
        }
    }
    for mid in resolved.values() {
        claimed.insert(mid.clone());
    }

    for (_lid, _cid, rows, cands, online, _fetch_err) in &group_candidates {
        if !online {
            continue;
        }
        let mut used = vec![false; cands.len()];
        for receipt in rows {
            let rid = receipt
                .get("receipt_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            if resolved.contains_key(rid) {
                continue;
            }
            let own_ids: HashSet<&str> = receipt
                .get("message_ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let found = cands.iter().enumerate().position(|(i, c)| {
                !used[i]
                    && (!claimed.contains(&c.id) || own_ids.contains(c.id.as_str()))
                    && candidate_matches(c, receipt, false)
            });
            if let Some(idx) = found {
                used[idx] = true;
                claimed.insert(cands[idx].id.clone());
                resolved.insert(rid.to_string(), cands[idx].id.clone());
            }
        }
    }

    let now = now_secs();
    let now_ms_value = now_ms() as i64;
    let giveup = crate::util::env_var("ACUMEN_RECONCILE_GIVEUP_MS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(180_000);
    let mut patches: Vec<Patch> = Vec::new();
    let mut audits: Vec<Vec<SqlVal>> = Vec::new();

    for t in &targets {
        let rid = t
            .get("receipt_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if rid.is_empty() {
            continue;
        }
        let status = t
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let dismissed = t.get("dismissed_at").and_then(Value::as_i64).unwrap_or(0);
        let prev_attempts = t
            .get("reconcile_attempts")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if let Some(mid) = resolved.get(&rid) {
            let ids_json =
                serde_json::to_string(&vec![mid.clone()]).unwrap_or_else(|_| "[]".into());
            patches.push(Patch {
                receipt_id: rid.clone(),
                status: "sent".into(),
                ids_json,
                detail: "reconciled".into(),
                attempts: prev_attempts,
                next_reconcile: 0,
                resolved_at: now_ms_value,
                dismissed_at: 0,
            });
            audits.push(vec![
                SqlVal::Int(now),
                SqlVal::Text("host".into()),
                SqlVal::Text("receipt.reconciled".into()),
                SqlVal::Text(format!("receipt_id={rid}")),
            ]);
            continue;
        }

        let lid = t.get("login_id").and_then(Value::as_str).unwrap_or("");
        let cid = t.get("channel_id").and_then(Value::as_str).unwrap_or("");
        let touch_detail = match group_meta.get(&(lid.to_string(), cid.to_string())) {
            Some((false, _)) => "connection offline; retry later".to_string(),
            Some((true, Some(err))) => err.clone(),
            _ => "not observed yet; reconcile retry".to_string(),
        };
        let attempts = prev_attempts + 1;
        let orig_detail = t
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        if manual && (status == "failed" || status == "unverified") {
            // 手动核对未找到：保持原终态与忽略标记，绝不制造状态抖动或红角标。
            patches.push(Patch {
                receipt_id: rid,
                status: status.clone(),
                ids_json: "[]".into(),
                detail: t
                    .get("detail")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                attempts,
                next_reconcile: 0,
                resolved_at: t.get("resolved_at").and_then(Value::as_i64).unwrap_or(0),
                dismissed_at: dismissed,
            });
            continue;
        }

        let track_since = t.get("track_since_ms").and_then(Value::as_i64).unwrap_or(0);
        let sent_after = t.get("sent_after_ms").and_then(Value::as_i64).unwrap_or(0);
        let created_ms = t.get("created_at").and_then(Value::as_i64).unwrap_or(now) * 1000;
        let base_ms = if track_since > 0 {
            track_since
        } else if sent_after > 0 {
            sent_after
        } else {
            created_ms
        };

        if giveup == 0 {
            // 显式测试开关（ACUMEN_RECONCILE_GIVEUP_MS=0）：保留旧版立即判失败契约，默认生产不启用。
            patches.push(Patch {
                receipt_id: rid.clone(),
                status: "failed".into(),
                ids_json: "[]".into(),
                detail: touch_detail.clone(),
                attempts,
                next_reconcile: 0,
                resolved_at: now_ms_value,
                dismissed_at: dismissed,
            });
            audits.push(vec![
                SqlVal::Int(now),
                SqlVal::Text("host".into()),
                SqlVal::Text("receipt.failed".into()),
                SqlVal::Text(format!(
                    "receipt_id={rid} attempts={attempts} detail={touch_detail}"
                )),
            ]);
        } else if now_ms_value.saturating_sub(base_ms) > giveup && attempts >= 3 {
            // 默认超期：进入安静的 unverified 终态，绝不把「不确定」伪装成「发送失败」，也永不计入红提示。
            let unverified_detail = if orig_detail.is_empty() {
                format!("reconcile unconfirmed; auto check stopped after {attempts} attempts")
            } else {
                format!("{orig_detail} | reconcile unconfirmed after {attempts} attempts")
            };
            patches.push(Patch {
                receipt_id: rid.clone(),
                status: "unverified".into(),
                ids_json: "[]".into(),
                detail: unverified_detail,
                attempts,
                next_reconcile: 0,
                resolved_at: now_ms_value,
                dismissed_at: dismissed,
            });
            audits.push(vec![
                SqlVal::Int(now),
                SqlVal::Text("host".into()),
                SqlVal::Text("receipt.unverified".into()),
                SqlVal::Text(format!("receipt_id={rid} attempts={attempts}")),
            ]);
        } else {
            let backoff_secs: i64 = match attempts {
                i64::MIN..=1 => 2,
                2 => 4,
                3 => 8,
                4 => 15,
                5 => 30,
                _ => 60,
            };
            let kept_detail = if orig_detail.is_empty() {
                touch_detail
            } else {
                orig_detail.clone()
            };
            patches.push(Patch {
                receipt_id: rid,
                status: "unknown".into(),
                ids_json: "[]".into(),
                detail: kept_detail,
                attempts,
                next_reconcile: now_ms_value + backoff_secs * 1000,
                resolved_at: 0,
                dismissed_at: dismissed,
            });
        }
    }

    if !patches.is_empty() || !audits.is_empty() {
        let rows: Vec<(String, String, String, i64, i64, i64, i64)> = patches
            .iter()
            .map(|p| {
                (
                    p.receipt_id.clone(),
                    p.status.clone(),
                    p.ids_json.clone(),
                    p.attempts,
                    p.next_reconcile,
                    p.resolved_at,
                    p.dismissed_at,
                )
            })
            .collect();
        app.outbox
            .apply_reconcile_patches(&rows, &audits)
            .map_err(|e| e.to_string())?;
        // 补丁里的 detail 由 outbox 外单独更新，保持与旧行为一致。
        for p in &patches {
            let _ = app.db.execute(
                "UPDATE receipts SET detail=? WHERE receipt_id=?",
                &[
                    SqlVal::Text(p.detail.clone()),
                    SqlVal::Text(p.receipt_id.clone()),
                ],
            );
            if let Some(v) = all_by_id.get_mut(&p.receipt_id) {
                apply_patch_to_json(v, p);
            }
        }
    }

    let mut out = Vec::new();
    let mut seen_out = HashSet::new();
    for id in sorted_ids {
        if seen_out.insert(id)
            && let Some(v) = all_by_id.get(id)
        {
            out.push(v.clone());
        }
    }
    Ok(out)
}

pub(crate) async fn fetch_channel_window(
    app: &Arc<App>,
    login_id: &str,
    channel_id: &str,
    rows: &[Value],
) -> (Vec<Value>, bool, Option<String>) {
    if channel_id.trim().is_empty() {
        return (
            Vec::new(),
            true,
            Some("reconcile failed: empty channel_id".into()),
        );
    }
    let online = app.satori.lookup_connection(login_id).is_some();
    if !online {
        return (Vec::new(), false, None);
    }
    let oldest_ms = rows
        .iter()
        .map(|r| {
            let s = r.get("sent_after_ms").and_then(Value::as_i64).unwrap_or(0);
            if s > 0 {
                s
            } else {
                r.get("created_at").and_then(Value::as_i64).unwrap_or(0) * 1000
            }
        })
        .min()
        .unwrap_or(0);
    let max_pages = crate::util::env_var("ACUMEN_RECONCILE_MAX_PAGES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(6)
        .clamp(1, 12);
    let mut items: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut cursor: Option<String> = None;
    for _page in 0..max_pages {
        match app
            .satori
            .list_messages_page(login_id, channel_id, 100, cursor.as_deref(), 10)
            .await
        {
            Ok((page_items, next)) => {
                let page_len = page_items.len();
                if page_len == 0 {
                    break;
                }
                let mut min_ts = i64::MAX;
                let before_len = items.len();
                for m in page_items {
                    let ts = value_ts_ms(&m);
                    if ts > 0 {
                        min_ts = min_ts.min(ts);
                    }
                    let mid = m.get("id").map(id_string).unwrap_or_default();
                    if mid.is_empty() || seen.insert(mid) {
                        items.push(m);
                    }
                }
                if items.len() == before_len || page_len < 100 {
                    break;
                }
                let cur = next.unwrap_or_default();
                if cur.is_empty() || cursor.as_deref() == Some(cur.as_str()) {
                    break;
                }
                cursor = Some(cur);
                if oldest_ms > 0 && min_ts != i64::MAX && min_ts <= oldest_ms - 5000 {
                    break;
                }
            }
            Err(e) => {
                if items.is_empty() {
                    return (
                        Vec::new(),
                        true,
                        Some(format!("reconcile failed: {}", e.message)),
                    );
                }
                break;
            }
        }
    }
    (items, true, None)
}

pub(crate) fn id_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// 单遍 XML 实体解码（&amp; 不会二次解码成标签，&quot; 正确还原为双引号）。
pub(crate) fn xml_unescape(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            let tail = &bytes[i..];
            let entity: Option<(&[u8], char)> = if tail.starts_with(b"&amp;") {
                Some((b"&amp;", '&'))
            } else if tail.starts_with(b"&lt;") {
                Some((b"&lt;", '<'))
            } else if tail.starts_with(b"&gt;") {
                Some((b"&gt;", '>'))
            } else if tail.starts_with(b"&quot;") {
                Some((b"&quot;", '"'))
            } else if tail.starts_with(b"&#39;") {
                Some((b"&#39;", '\''))
            } else if tail.starts_with(b"&apos;") {
                Some((b"&apos;", '\''))
            } else {
                None
            };
            if let Some((pat, ch)) = entity {
                out.push_str(&input[last..i]);
                out.push(ch);
                i += pat.len();
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&input[last..]);
    out
}

pub(crate) fn strip_xml(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut last = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some(end) = content[i..].find('>')
        {
            out.push_str(&content[last..i]);
            i += end + 1;
            last = i;
            continue;
        }
        i += 1;
    }
    out.push_str(&content[last..]);
    xml_unescape(&out)
}

pub(crate) fn value_ts_ms(msg: &Value) -> i64 {
    for key in ["timestamp", "created_at", "time"] {
        if let Some(v) = msg.get(key) {
            let n = v
                .as_i64()
                .or_else(|| v.as_f64().map(|f| f as i64))
                .unwrap_or(0);
            if n > 0 {
                return if n > 1_000_000_000_000 { n } else { n * 1000 };
            }
        }
    }
    0
}

#[derive(Debug, Clone)]
pub(crate) struct MediaEl {
    kind: String,
    file_size: i64,
    name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Candidate {
    id: String,
    ts_ms: i64,
    channel_id: String,
    channel_type: Option<i64>,
    sender: String,
    raw_trim: String,
    plain: String,
    media: Vec<MediaEl>,
}

pub(crate) fn parse_media_elements(content: &str) -> Vec<MediaEl> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let Some(rel_end) = content[i..].find('>') else {
            break;
        };
        let inner = content[i + 1..i + rel_end].trim();
        i += rel_end + 1;
        if inner.starts_with('/') || inner.starts_with('!') || inner.starts_with('?') {
            continue;
        }
        let name_end = inner
            .bytes()
            .position(|b| !(b.is_ascii_alphanumeric()))
            .unwrap_or(inner.len());
        let tag = &inner[..name_end];
        let kind = match tag {
            "video" => "video",
            "img" | "image" => "img",
            "file" => "file",
            "audio" | "record" => "audio",
            _ => continue,
        };
        let mut file_size = 0i64;
        let mut name = String::new();
        let rest = &inner[name_end..];
        let rb = rest.as_bytes();
        let mut j = 0usize;
        while j < rb.len() {
            while j < rb.len() && (rb[j].is_ascii_whitespace() || rb[j] == b'/') {
                j += 1;
            }
            let ks = j;
            while j < rb.len() && (rb[j].is_ascii_alphanumeric() || rb[j] == b'-' || rb[j] == b'_')
            {
                j += 1;
            }
            if j == ks {
                j += 1;
                continue;
            }
            let key = &rest[ks..j];
            while j < rb.len() && rb[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= rb.len() || rb[j] != b'=' {
                continue;
            }
            j += 1;
            while j < rb.len() && rb[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= rb.len() || (rb[j] != b'"' && rb[j] != b'\'') {
                continue;
            }
            let quote = rb[j];
            j += 1;
            let vs = j;
            while j < rb.len() && rb[j] != quote {
                j += 1;
            }
            if j > rb.len() {
                break;
            }
            let val = xml_unescape(&rest[vs..j]);
            if j < rb.len() {
                j += 1;
            }
            match key {
                "file-size" | "file_size" => {
                    file_size = val.parse::<i64>().unwrap_or(0);
                }
                "name" => {
                    name = val;
                }
                _ => {}
            }
        }
        out.push(MediaEl {
            kind: kind.to_string(),
            file_size,
            name,
        });
    }
    out
}

impl Candidate {
    fn from_value(msg: &Value) -> Option<Self> {
        if msg.get("local_only").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let id = msg.get("id").map(id_string).unwrap_or_default();
        if id.is_empty() {
            return None;
        }
        let content = msg.get("content").and_then(Value::as_str).unwrap_or("");
        let sender = [
            msg.pointer("/user/id").map(id_string),
            msg.get("self_id").map(id_string),
            msg.get("user_id").map(id_string),
        ]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
        let channel_type = msg.pointer("/channel/type").and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        });
        Some(Self {
            id,
            ts_ms: value_ts_ms(msg),
            channel_id: msg_channel_id(msg),
            channel_type,
            sender,
            raw_trim: content.trim().to_string(),
            plain: strip_xml(content).trim().to_string(),
            media: parse_media_elements(content),
        })
    }
}

pub(crate) fn msg_channel_id(msg: &Value) -> String {
    msg.pointer("/channel/id")
        .map(id_string)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            msg.get("channel_id")
                .map(id_string)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default()
}

pub(crate) fn same_wire_channel(a: &str, b: &str, is_group: bool) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    if is_group {
        strip_group_prefix(a) == strip_group_prefix(b)
    } else {
        strip_private_prefix(a) == strip_private_prefix(b)
            && (a.starts_with("private:")) == (b.starts_with("private:"))
    }
}

pub(crate) fn media_kind_compatible(want: &str, actual: &str) -> bool {
    want == actual || (want == "video" && actual == "file") || (want == "file" && actual == "video")
}

pub(crate) fn expected_media_kind(receipt: &Value, text: &str) -> String {
    let mk = receipt
        .get("media_kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !mk.is_empty() {
        return mk.to_string();
    }
    if !text.starts_with("__file__:") {
        return String::new();
    }
    let lower = text.to_ascii_lowercase();
    if lower.ends_with(".mp4")
        || lower.ends_with(".mov")
        || lower.ends_with(".webm")
        || lower.ends_with(".mkv")
    {
        "video".into()
    } else if lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
    {
        "img".into()
    } else if lower.ends_with(".mp3")
        || lower.ends_with(".wav")
        || lower.ends_with(".m4a")
        || lower.ends_with(".ogg")
        || lower.ends_with(".flac")
    {
        "audio".into()
    } else {
        "file".into()
    }
}

pub(crate) fn candidate_matches(c: &Candidate, receipt: &Value, hint_trusted: bool) -> bool {
    let channel_id = receipt
        .get("channel_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let group_id = receipt
        .get("group_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let self_id = receipt.get("self_id").and_then(Value::as_str).unwrap_or("");
    let text = receipt.get("text").and_then(Value::as_str).unwrap_or("");
    let sent_after_ms = receipt
        .get("sent_after_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let is_group = !group_id.is_empty()
        || channel_id.starts_with("group:")
        || receipt.get("kind").and_then(Value::as_str) == Some("group");

    // 1) 落点严格校验：channel.type 与 channel.id 必须与目标会话一致。
    if let Some(ct) = c.channel_type {
        let want_type = if is_group { 0 } else { 1 };
        if ct != want_type {
            return false;
        }
    }
    if !same_wire_channel(&c.channel_id, channel_id, is_group) {
        return false;
    }

    // 2) 发送者必须是机器人自己。
    if !self_id.is_empty() && c.sender != self_id {
        return false;
    }

    // 3) 时间戳必须存在且不早于发送起点（容许 5s 时钟/秒截断误差）。
    if c.ts_ms <= 0 {
        return false;
    }
    if sent_after_ms > 0 && c.ts_ms + 5000 < sent_after_ms {
        return false;
    }
    if hint_trusted {
        return true;
    }

    // 4) 内容/媒体精确匹配。
    let expected_kind = expected_media_kind(receipt, text);
    if text.starts_with("__file__:") || !expected_kind.is_empty() {
        if c.media.is_empty() {
            return false;
        }
        let expected_size = receipt
            .get("media_size")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let expected_name = text.strip_prefix("__file__:").unwrap_or("").trim();
        return c.media.iter().any(|el| {
            if !media_kind_compatible(&expected_kind, &el.kind) {
                return false;
            }
            if expected_size > 0 && el.file_size > 0 {
                return el.file_size == expected_size;
            }
            if !el.name.is_empty() && !expected_name.is_empty() {
                return el.name == expected_name;
            }
            if !expected_name.is_empty() && c.raw_trim.contains(expected_name) {
                return true;
            }
            hint_trusted
        });
    }
    let trimmed_text = text.trim();
    if !trimmed_text.is_empty()
        && (c.raw_trim == text || c.raw_trim == trimmed_text || c.plain == trimmed_text)
    {
        return true;
    }
    if text.contains('<') {
        let receipt_plain = strip_xml(text).trim().to_string();
        if !receipt_plain.is_empty() && c.plain == receipt_plain {
            return true;
        }
        if let (Some(a), Some(b)) = (
            xml_tag_attr(&c.raw_trim, "emoji_id"),
            xml_tag_attr(text, "emoji_id"),
        ) && !a.is_empty()
            && a == b
        {
            return true;
        }
    }
    false
}

pub(crate) fn xml_tag_attr(content: &str, want: &str) -> Option<String> {
    for alias in [want, &want.replace('_', "-")] {
        let needle = format!("{alias}=");
        let mut rest = content;
        while let Some(pos) = rest.find(&needle) {
            let after = &rest[pos + needle.len()..];
            let after = after.trim_start();
            let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                rest = &rest[pos + needle.len()..];
                continue;
            };
            let body = &after[q.len_utf8()..];
            if let Some(end) = body.find(q) {
                let val = xml_unescape(&body[..end]);
                if !val.is_empty() {
                    return Some(val);
                }
            }
            rest = &rest[pos + needle.len()..];
        }
    }
    None
}

/// 从平台返回的错误文本里提取 message_id 线索（satori-qq 超时时会写 message_id=<内核 msgId>）。
pub fn extract_message_id_hints(message: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bytes = message.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(rel) = message[pos..].find("message_id") else {
            break;
        };
        let mut j = pos + rel + "message_id".len();
        while j < bytes.len()
            && (bytes[j].is_ascii_whitespace() || matches!(bytes[j], b':' | b'=' | b'"' | b'\''))
        {
            j += 1;
        }
        let start = j;
        while j < bytes.len()
            && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'_')
        {
            j += 1;
        }
        if j > start {
            let token = &message[start..j];
            if token.len() >= 2 && !token.starts_with("message") && !out.iter().any(|s| s == token)
            {
                out.push(token.to_string());
                if out.len() >= 4 {
                    break;
                }
            }
        }
        pos = j.max(pos + rel + 10);
    }
    out
}

pub(crate) async fn finish_retry_failure(
    app: &Arc<App>,
    receipt_id: &str,
    attempts_after: i64,
    sent_after: i64,
    created_at: i64,
    error: &crate::satori::SatoriError,
) {
    let now_ms_value = now_ms() as i64;
    if let Some(delay) = error.retry_unsent_ms {
        let base_ms = if sent_after > 0 {
            sent_after
        } else {
            created_at * 1000
        };
        let elapsed = now_ms_value - base_ms;
        if attempts_after < RETRY_MAX_ATTEMPTS && elapsed < RETRY_WINDOW_MS {
            let remaining = RETRY_WINDOW_MS - elapsed;
            let wait = (delay as i64).clamp(500, 60_000).min(remaining.max(500));
            let _ = app.db.execute(
                "UPDATE receipts SET retry_attempts=?, detail=?, next_reconcile=?, updated_at=? WHERE receipt_id=? AND status='pending' AND dismissed_at=0",
                &[SqlVal::Int(attempts_after), SqlVal::Text(error.message.clone()), SqlVal::Int(now_ms_value + wait), SqlVal::Int(now_secs()), SqlVal::Text(receipt_id.to_string())],
            );
            let _ = app.outbox.audit_action(
                receipt_id,
                ReceiptAuditAction::RetryAttempted,
                &format!("attempt={attempts_after} wait_ms={wait} {}", error.message),
                "retry",
                &[],
            );
            return;
        }
        let detail = format!(
            "自动重试 {} 次后仍未发出：{}",
            attempts_after, error.message
        );
        let _ = mark(app, receipt_id, "failed", &[], &detail, true, 0);
        return;
    }
    if error.ambiguous {
        let hint_ids = extract_message_id_hints(&error.message);
        let _ = mark(
            app,
            receipt_id,
            "unknown",
            &hint_ids,
            &error.message,
            false,
            now_ms_value + 1200,
        );
    } else {
        let _ = mark(app, receipt_id, "failed", &[], &error.message, true, 0);
    }
}

pub(crate) async fn process_retry_batch(
    app: &Arc<App>,
    rid: String,
    payload_json: String,
    attempts: i64,
    sent_after: i64,
    created_at: i64,
) {
    // 慢上传期间下一轮 tick 仍会扫到同一条到期记录；用单飞票据串行化，拿到票据后再复核状态，
    // 避免并发重复重发同一条消息。
    let _ticket = reconcile_gate()
        .acquire_many(std::slice::from_ref(&rid))
        .await;
    let Some(current) = by_id(app, &rid) else {
        return;
    };
    if current.get("status").and_then(Value::as_str) != Some("pending") {
        return;
    }
    if current
        .get("dismissed_at")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        > 0
    {
        return;
    }
    if current.get("retry_pending").and_then(Value::as_bool) != Some(true) {
        return;
    }
    let payload: RetryPayload = match serde_json::from_str(&payload_json) {
        Ok(p) => p,
        Err(e) => {
            let _ = mark(
                app,
                &rid,
                "failed",
                &[],
                &format!("自动重试载荷损坏：{e}"),
                true,
                0,
            );
            return;
        }
    };
    let grant = payload.grant.clone();
    let target_platform = if payload.target.platform.is_empty() {
        grant.platform.clone()
    } else {
        payload.target.platform.clone()
    };
    let target_login = if payload.target.login_id.is_empty() {
        grant.login_id.clone()
    } else {
        payload.target.login_id.clone()
    };
    let target_kind = match payload.target.kind.as_str() {
        "group" => ConversationKind::Group,
        "private" => ConversationKind::Private,
        _ => {
            if payload.target.group_id.is_some() {
                ConversationKind::Group
            } else {
                ConversationKind::Private
            }
        }
    };
    let target_peer = if !payload.target.peer.is_empty() {
        payload.target.peer.clone()
    } else if target_kind == ConversationKind::Group {
        strip_group_prefix(payload.target.channel.as_str()).to_string()
    } else {
        strip_private_prefix(payload.target.channel.as_str()).to_string()
    };
    let target = Target {
        channel: payload.target.channel.clone(),
        group_id: payload.target.group_id.clone(),
        user_id: payload.target.user_id.clone(),
        cross: payload.target.cross,
        platform: target_platform,
        login_id: target_login,
        kind: target_kind,
        peer: target_peer,
    };
    let attempts_after = attempts + 1;
    let stored_idem = current
        .get("idem_key")
        .and_then(Value::as_str)
        .unwrap_or("");
    let retry_idem = if !payload.idem_key.is_empty() {
        payload.idem_key.clone()
    } else if !stored_idem.is_empty() {
        stored_idem.to_string()
    } else {
        format!(
            "acumen:{}:{}:{}:{}",
            payload.feature, grant.login_id, target.channel, rid
        )
    };
    let send_result: Result<(Vec<String>, String), crate::satori::SatoriError> =
        match payload.kind.as_str() {
            "file" => {
                let Some(file) = payload.file.as_ref() else {
                    let _ = mark(app, &rid, "failed", &[], "自动重试缺少文件信息", true, 0);
                    return;
                };
                let canonical = match resolve_retry_file(app, &payload.feature, file) {
                    Ok(path) => path,
                    Err(detail) => {
                        let _ = mark(app, &rid, "failed", &[], &detail, true, 0);
                        return;
                    }
                };
                let uploaded = match app
                    .satori
                    .upload_media_file(&grant.login_id, &canonical, &file.name, &file.mime)
                    .await
                {
                    Ok(media) => media.uri,
                    Err(error) => {
                        let _ = mark(
                            app,
                            &rid,
                            "failed",
                            &[],
                            &format!("自动重试上传文件失败：{}", error.message),
                            true,
                            0,
                        );
                        return;
                    }
                };
                let content = build_file_content(
                    &uploaded,
                    &file.name,
                    file.as_image,
                    file.as_sticker,
                    file.as_video,
                    file.as_audio,
                );
                match app
                    .satori
                    .send_content(
                        &grant.login_id,
                        &target.channel,
                        target.group_id.as_deref(),
                        target.user_id.as_deref(),
                        &content,
                        payload.reply_to.as_deref(),
                        &retry_idem,
                    )
                    .await
                {
                    Ok(ids) => Ok((ids, file.marker.clone())),
                    Err(error) => Err(error),
                }
            }
            "content" => {
                let login_id = if target.login_id.is_empty() {
                    grant.login_id.as_str()
                } else {
                    target.login_id.as_str()
                };
                match crate::outbound_media::materialize_content(app, login_id, &payload.text).await
                {
                    Ok(rendered) => match app
                        .satori
                        .send_content(
                            login_id,
                            &target.channel,
                            target.group_id.as_deref(),
                            target.user_id.as_deref(),
                            &rendered,
                            payload.reply_to.as_deref(),
                            &retry_idem,
                        )
                        .await
                    {
                        Ok(ids) => Ok((ids, payload.text.clone())),
                        Err(error) => Err(error),
                    },
                    Err(error) => Err(crate::satori::SatoriError::new(
                        acumen_contract::ErrorCategory::PlatformError,
                        if error.code.is_empty() {
                            "media_materialize_failed"
                        } else {
                            error.code.as_str()
                        },
                        error.message,
                    )),
                }
            }
            _ => match app
                .satori
                .send(
                    &grant,
                    &target.channel,
                    target.group_id.as_deref(),
                    target.user_id.as_deref(),
                    &payload.text,
                    payload.reply_to.as_deref(),
                    &retry_idem,
                )
                .await
            {
                Ok(ids) => Ok((ids, payload.text.clone())),
                Err(error) => Err(error),
            },
        };
    match send_result {
        Ok((ids, log_text)) => {
            let _ = mark(app, &rid, "sent", &ids, "", true, 0);
            let _ = app.db.execute(
                "UPDATE receipts SET retry_attempts=? WHERE receipt_id=?",
                &[SqlVal::Int(attempts_after), SqlVal::Text(rid.clone())],
            );
            let is_file = payload.kind == "file";
            let out_kind = payload
                .file
                .as_ref()
                .map(|f| f.outbound_kind.as_str())
                .unwrap_or("text");
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(),
                ts_ms: crate::util::now_ms(),
                channel_id: target.channel.clone(),
                group_id: target.group_id.clone(),
                kind: out_kind.to_string(),
                text: log_text.clone(),
                message_ids: ids.clone(),
                feature: payload.feature.clone(),
            });
            crate::eventlog::outbound(
                app,
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &log_text,
                &payload.feature,
                out_kind,
                &ids,
                payload.reply_to.as_deref(),
            );
            register_echo(app, &rid, &grant, &target, &ids, &log_text, out_kind);
            dispatch_sent(
                app,
                &payload.feature,
                &grant,
                &rid,
                &ids,
                &log_text,
                &target,
                payload.reply_to.as_deref(),
            );
            let _ = is_file;
        }
        Err(error) => {
            finish_retry_failure(app, &rid, attempts_after, sent_after, created_at, &error).await
        }
    }
}

pub async fn retry_loop(app: Arc<App>) {
    tokio::time::sleep(Duration::from_millis(900)).await;
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut ticks: u64 = 0;
    loop {
        ticker.tick().await;
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        ticks = ticks.wrapping_add(1);
        if ticks == 1 || ticks.is_multiple_of(30) {
            sweep_retry_spool(&app);
        }
        let now_ms_value = now_ms() as i64;
        let due = app.db.query(
            "SELECT receipt_id, retry_payload, retry_attempts, sent_after_ms, created_at FROM receipts WHERE status='pending' AND dismissed_at=0 AND next_reconcile <= ? AND COALESCE(retry_payload, '') != '' ORDER BY next_reconcile ASC LIMIT 16",
            &[SqlVal::Int(now_ms_value)],
        ).unwrap_or_default();
        if due.is_empty() {
            continue;
        }
        let jobs: Vec<_> = due
            .into_iter()
            .map(|row| {
                let rid = row_str(&row, 0).to_string();
                let payload = row_str(&row, 1).to_string();
                let attempts = row_int(&row, 2);
                let sent_after = row_int(&row, 3);
                let created_at = row_int(&row, 4);
                let app = app.clone();
                async move {
                    process_retry_batch(&app, rid, payload, attempts, sent_after, created_at).await
                }
            })
            .collect();
        futures_util::stream::iter(jobs)
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
    }
}

pub async fn reconcile_loop(app: Arc<App>) {
    // 启动后先给发送链路 1s 稳定窗口；interval Skip 保证慢批次不堆积、不并发重入。
    tokio::time::sleep(Duration::from_secs(1)).await;
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let now_ms_value = now_ms() as i64;
        let due = app.db.query(
            "SELECT receipt_id FROM receipts INDEXED BY idx_receipts_due_reconcile WHERE status IN ('pending', 'unknown') AND dismissed_at = 0 AND next_reconcile <= ? AND COALESCE(retry_payload, '') = '' ORDER BY next_reconcile ASC LIMIT 32",
            &[SqlVal::Int(now_ms_value)],
        ).unwrap_or_default();
        if due.is_empty() {
            continue;
        }
        let ids: Vec<String> = due
            .iter()
            .map(|r| r.first().map(SqlVal::as_str).unwrap_or("").to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if ids.is_empty() {
            continue;
        }
        if let Err(error) = reconcile_many(&app, &ids, false).await {
            app.log_line(&format!("receipt reconcile batch failed: {error}"));
        }
    }
}

/// 解析发送账号：只接受显式绑定（login_id 或 platform+adapter），或沿用当前事件上下文的登录。
/// 后台授权没有上下文登录时必须显式给出平台/账号；解析不到或多账号歧义直接报错，绝不猜。
pub fn effective_grant(
    app: &App,
    worker: &Arc<Worker>,
    grant: &Grant,
    params: &Value,
) -> Result<Grant, ProtoError> {
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let req_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let req_adapter = params
        .get("adapter")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    if req_login.is_empty() && req_platform.is_empty() {
        if grant.login_id.is_empty() {
            return Err(ProtoError::new(
                "target_platform_required",
                "background send requires explicit platform or login_id",
            ));
        }
        return Ok(grant.clone());
    }
    if !req_login.is_empty()
        && req_login == grant.login_id
        && (req_platform.is_empty() || req_platform == grant.platform)
        && !grant.login_id.is_empty()
    {
        return Ok(grant.clone());
    }
    let conn = app
        .satori
        .resolve_connection(req_platform, req_adapter, req_login)
        .map_err(|(code, message)| ProtoError::new(code, message))?;
    if !grant.login_id.is_empty()
        && conn.login_id != grant.login_id
        && !worker.manifest.requires_permission("broadcast")
    {
        return Err(ProtoError::new(
            "permission_denied",
            "explicit target login requires broadcast permission",
        ));
    }
    let mut next = grant.clone();
    next.login_id = conn.login_id.clone();
    next.platform = conn.platform.clone();
    next.adapter = conn.adapter.clone();
    next.self_id = conn.self_id.clone();
    Ok(next)
}

fn normalized_element(raw: &str) -> &str {
    match raw {
        "image" => "img",
        "face" | "mface" => "emoji",
        "record" => "audio",
        "link" | "url" => "a",
        // Satori's merge-forward container is advertised as the `message` element; the parser
        // keeps the more explicit `forward` tag name, so normalize it before capability checks.
        "forward" => "message",
        other => other,
    }
}

/// 上传前按适配器能力快照与 limits 预检；未缓存能力时由适配器做最终判定。
pub fn check_upload_capability(app: &App, login_id: &str, size: u64) -> Result<(), ProtoError> {
    let Some(cap) = app.satori.capability(login_id) else {
        return Ok(());
    };
    if !cap.supports_method("upload.create") {
        return Err(ProtoError::new(
            "unsupported",
            "adapter does not advertise upload.create",
        ));
    }
    let max = cap.limits.effective_media_max_bytes();
    if size > max {
        return Err(ProtoError::new(
            "too_large",
            format!("upload size {size} exceeds adapter limit {max}"),
        ));
    }
    Ok(())
}

/// 发送前按能力快照检查方法与元素支持，并检查元素/图片上限。
pub fn check_message_capability(
    app: &App,
    login_id: &str,
    content: &str,
) -> Result<(), ProtoError> {
    let Some(cap) = app.satori.capability(login_id) else {
        return Ok(());
    };
    if !cap.supports_method("message.create") {
        return Err(ProtoError::new(
            "unsupported",
            "adapter does not advertise message.create",
        ));
    }
    let (_, segments, _) = acumen_adapter::parse_content(content);
    let items = segments.as_array().cloned().unwrap_or_default();
    let mut images = 0u32;
    let mut counted = 0usize;
    let mut has_text = false;
    for seg in &items {
        let raw = seg.get("type").and_then(Value::as_str).unwrap_or("text");
        if raw == "text" || raw == "unknown" || !acumen_adapter::is_known_element(raw) {
            // Literal angle-bracket placeholders in plain text are not Satori elements and must
            // not be counted against the adapter's element budget.
            has_text = true;
            continue;
        }
        counted += 1;
        let normalized = normalized_element(raw);
        if normalized == "img" {
            images += 1;
        }
        if normalized != "text"
            && !cap.supports_element(normalized)
            && !cap.is_unsupported(normalized)
        {
            return Err(ProtoError::new(
                "unsupported",
                format!("adapter does not support element {raw}"),
            ));
        }
    }
    if has_text {
        counted += 1;
    }
    if counted > cap.limits.message_elements as usize {
        return Err(ProtoError::new(
            "bad_params",
            format!(
                "message has {counted} elements; adapter limit {}",
                cap.limits.message_elements
            ),
        ));
    }
    if let Some(max_images) = cap.limits.images_per_message
        && images > max_images
    {
        return Err(ProtoError::new(
            "bad_params",
            format!("message has {images} images; adapter limit {max_images}"),
        ));
    }
    Ok(())
}

pub fn check_element_capability(
    app: &App,
    login_id: &str,
    element: &str,
) -> Result<(), ProtoError> {
    let Some(cap) = app.satori.capability(login_id) else {
        return Ok(());
    };
    if !cap.supports_method("message.create") {
        return Err(ProtoError::new(
            "unsupported",
            "adapter does not advertise message.create",
        ));
    }
    if !cap.supports_element(element) && !cap.is_unsupported(element) {
        return Err(ProtoError::new(
            "unsupported",
            format!("adapter does not support element {element}"),
        ));
    }
    Ok(())
}

pub(crate) const RETRY_MAX_ATTEMPTS: i64 = 5;
pub(crate) const RETRY_WINDOW_MS: i64 = 300_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RetryTarget {
    channel: String,
    group_id: Option<String>,
    user_id: Option<String>,
    cross: bool,
    #[serde(default)]
    platform: String,
    #[serde(default)]
    login_id: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    peer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RetryFile {
    rel: String,
    name: String,
    mime: String,
    as_image: bool,
    as_sticker: bool,
    as_video: bool,
    as_audio: bool,
    marker: String,
    media_kind: String,
    outbound_kind: String,
    /// 宿主重试区内的相对路径（相对 `<data>/retry-spool`）。旧版本排队的重试为空，
    /// 回退到插件数据目录读取原路径。
    #[serde(default)]
    spool_rel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RetryPayload {
    kind: String,
    grant: Grant,
    target: RetryTarget,
    text: String,
    reply_to: Option<String>,
    feature: String,
    file: Option<RetryFile>,
    #[serde(default)]
    idem_key: String,
}

pub(crate) fn build_file_content(
    uploaded: &str,
    name: &str,
    as_image: bool,
    as_sticker: bool,
    as_video: bool,
    as_audio: bool,
) -> String {
    if as_sticker {
        // satori-qq 认 sub-type=1 为收藏/自定义表情：群里显示为一张小表情，而不是大图。
        format!(
            "<img src=\"{}\" name=\"{}\" sub-type=\"1\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else if as_image {
        format!(
            "<img src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else if as_video {
        format!(
            "<video src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else if as_audio {
        format!(
            "<audio src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else {
        format!(
            "<file src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    }
}

const RETRY_SPOOL_DIR: &str = "retry-spool";
/// 清理孤儿重试文件时的宽限：刚写入或可能仍有上传读取的目录先保留。
const RETRY_SPOOL_GRACE_MS: i64 = 300_000;

fn retry_spool_root(app: &App) -> std::path::PathBuf {
    app.instance.data_dir().join(RETRY_SPOOL_DIR)
}

fn safe_spool_entry(receipt_id: &str) -> Option<&str> {
    (!receipt_id.is_empty()
        && receipt_id.len() <= 128
        && receipt_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    .then_some(receipt_id)
}

async fn ensure_private_dir(path: &std::path::Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(path).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).await;
    }
    Ok(())
}

/// 把自动重试要用的文件复制到宿主自己的重试区。
///
/// 插件在 `send_file` 返回后通常会立刻清理自己的临时目录（例如 video_parse 的 Scratch），
/// 若重试时再去插件目录找文件就会得到「自动重试时文件已不存在」。复制的发生在 `send_file`
/// 返回给插件之前，因此没有竞态；复制完成后即使插件删除原文件，宿主仍能重发。
async fn spool_retry_file(
    app: &Arc<App>,
    receipt_id: &str,
    payload: &mut RetryPayload,
) -> Result<(), String> {
    let Some(file) = payload.file.as_mut() else {
        return Ok(());
    };
    if !file.spool_rel.is_empty() {
        return Ok(());
    }
    let entry = safe_spool_entry(receipt_id).ok_or_else(|| "自动重试回执编号不安全".to_string())?;
    let base = app.instance.plugin_data_dir(&payload.feature);
    let candidate = base.join(&file.rel);
    let canonical = candidate
        .canonicalize()
        .map_err(|e| format!("自动重试时文件已不存在：{e}"))?;
    let base_canon = base.canonicalize().unwrap_or(base);
    if !canonical.starts_with(&base_canon) {
        return Err("自动重试文件路径越界".into());
    }
    let meta = tokio::fs::metadata(&canonical)
        .await
        .map_err(|e| format!("自动重试时文件已不存在：{e}"))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("自动重试时原文件为空或不是普通文件".into());
    }
    let root = retry_spool_root(app);
    let dir = root.join(entry);
    ensure_private_dir(&root)
        .await
        .map_err(|e| format!("自动重试前保存文件失败：{e}"))?;
    ensure_private_dir(&dir)
        .await
        .map_err(|e| format!("自动重试前保存文件失败：{e}"))?;
    let tmp = dir.join(format!("payload.tmp-{}-{}", std::process::id(), now_ms()));
    let dest = dir.join("payload");
    let copied = async {
        tokio::fs::copy(&canonical, &tmp).await?;
        tokio::fs::rename(&tmp, &dest).await?;
        Ok::<(), std::io::Error>(())
    }
    .await;
    if let Err(e) = copied {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(format!("自动重试前保存文件失败：{e}"));
    }
    file.spool_rel = format!("{entry}/payload");
    Ok(())
}

/// 解析自动重试要上传的本地文件：优先宿主重试区，旧版本排队的重试回退到插件数据目录。
fn resolve_retry_file(
    app: &App,
    feature: &str,
    file: &RetryFile,
) -> Result<std::path::PathBuf, String> {
    if !file.spool_rel.is_empty() {
        if !acumen_proto::safe_relative_path(&file.spool_rel) {
            return Err("自动重试文件路径越界".into());
        }
        let root = retry_spool_root(app);
        let root_canon = root
            .canonicalize()
            .map_err(|e| format!("自动重试时文件已不存在：{e}"))?;
        let canonical = root
            .join(&file.spool_rel)
            .canonicalize()
            .map_err(|e| format!("自动重试时文件已不存在：{e}"))?;
        if !canonical.starts_with(&root_canon) {
            return Err("自动重试文件路径越界".into());
        }
        if !canonical.is_file() {
            return Err("自动重试时文件已不存在：不是普通文件".into());
        }
        return Ok(canonical);
    }
    let base = app.instance.plugin_data_dir(feature);
    let canonical = base
        .join(&file.rel)
        .canonicalize()
        .map_err(|e| format!("自动重试时文件已不存在：{e}"))?;
    let base_canon = base.canonicalize().unwrap_or(base);
    if !canonical.starts_with(&base_canon) {
        return Err("自动重试文件路径越界".into());
    }
    Ok(canonical)
}

fn remove_retry_spool_entry(app: &App, receipt_id: &str) {
    let Some(entry) = safe_spool_entry(receipt_id) else {
        return;
    };
    let dir = retry_spool_root(app).join(entry);
    if dir.exists() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// 回收已不再等待重试的宿主重试文件（成功、失败、忽略、对账终态或历史孤儿）。
pub(crate) fn sweep_retry_spool(app: &App) {
    let root = retry_spool_root(app);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return;
    };
    let now = now_ms() as i64;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let age_ms = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| now - d.as_millis() as i64)
            .unwrap_or(0);
        if age_ms < RETRY_SPOOL_GRACE_MS {
            continue;
        }
        if !path.is_dir() {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        let keep = app
            .db
            .query(
                "SELECT 1 FROM receipts WHERE receipt_id=? AND status='pending' AND dismissed_at=0 AND COALESCE(retry_payload,'') != ''",
                &[SqlVal::Text(name)],
            )
            .map(|rows| !rows.is_empty())
            .unwrap_or(true);
        if !keep {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

pub(crate) async fn schedule_retry(
    app: &Arc<App>,
    receipt_id: &str,
    payload: &RetryPayload,
    delay_ms: u64,
    detail: &str,
) -> Result<Option<Value>, ProtoError> {
    let mut payload = payload.clone();
    if payload.kind == "file"
        && let Err(spool_error) = spool_retry_file(app, receipt_id, &mut payload).await
    {
        // 原文件此刻就已不可用，稍后重试也注定失败：直接落为失败，理由保持可解释。
        let _ = mark(app, receipt_id, "failed", &[], &spool_error, true, 0)?;
        return Ok(by_id(app, receipt_id));
    }
    let now_ms_value = now_ms() as i64;
    let delay = delay_ms.clamp(500, 60_000) as i64;
    let payload_json =
        serde_json::to_string(&payload).map_err(|e| ProtoError::new("internal", e.to_string()))?;
    app.outbox
        .mark_scheduled_retry(receipt_id, &payload_json, now_ms_value + delay, detail)
        .map_err(|e| ProtoError::new("db", e))
}

pub(crate) async fn settle_send_error(
    app: &Arc<App>,
    params: &Value,
    receipt_id: &str,
    error: &crate::satori::SatoriError,
    payload: Option<RetryPayload>,
) -> Result<Value, ProtoError> {
    // 部分成功：保留已送达 ID 与真实错误，不自动重发剩余分段（避免重复）。
    if !error.sent_ids.is_empty() && !error.ambiguous {
        let detail = format!("partial: {} sent; {}", error.sent_ids.len(), error.message);
        let _ = mark(
            app,
            receipt_id,
            "partial",
            &error.sent_ids,
            &detail,
            true,
            0,
        );
        return Err(ProtoError::new("send_partial", detail));
    }
    if error.retry_unsent_ms.is_some()
        && let Some(delay) = error.retry_unsent_ms
        && let Some(payload) = payload.as_ref()
        && let Some(value) = schedule_retry(app, receipt_id, payload, delay, &error.message).await?
    {
        return Ok(value);
    }
    if error.ambiguous
        && error.category == acumen_contract::ErrorCategory::OutcomeUnknown
        && !strict_http_failed(params, &error.message)
    {
        let next = now_ms() as i64 + 1200;
        let mut hint_ids = error.sent_ids.clone();
        for id in extract_message_id_hints(&error.message) {
            if !hint_ids.contains(&id) {
                hint_ids.push(id);
            }
        }
        let _ = mark(
            app,
            receipt_id,
            "unknown",
            &hint_ids,
            &error.message,
            false,
            next,
        );
        Err(ProtoError::new(
            "send_unknown",
            format!("{} (receipt {receipt_id})", error.message),
        ))
    } else {
        let _ = mark(
            app,
            receipt_id,
            "failed",
            &error.sent_ids,
            &error.message,
            true,
            0,
        );
        Err(ProtoError::new("send_failed", error.message.clone()))
    }
}

pub async fn send_message(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    crate::services::require_perm(worker, "send_message")?;
    let grant = crate::services::require_grant(app, worker, &params)?;
    let grant = effective_grant(app, worker, &grant, &params)?;
    let raw_text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let content = params
        .get("content")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let text = if content.is_some() {
        content.clone().unwrap_or_default()
    } else {
        raw_text.clone()
    };
    if text.trim().is_empty() || text.chars().count() > 20_000 {
        return Err(ProtoError::new(
            "bad_params",
            "text must be 1..=20000 chars",
        ));
    }
    let target = resolve_target(app, worker, &grant, &params)?;
    check_broadcast_scope(app, &grant, &target)?;
    let grant = bind_grant_to_target(app, &grant, &target);
    let capability_text = if content.is_some() {
        text.clone()
    } else {
        // Plain text is escaped by the adapter on the wire; check it as one text element here.
        acumen_adapter::escape_plain_text(&text)
    };
    check_message_capability(app, &grant.login_id, &capability_text)?;
    let reply_to = params
        .get("reply_to")
        .and_then(Value::as_str)
        .map(str::to_string);
    let op_id = params
        .get("op_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let idem = idem_key(worker, &grant, &target, &op_id);
    let (receipt_id_tmp, existing) = begin_receipt(
        app,
        worker,
        &grant,
        &target,
        &text,
        reply_to.as_deref(),
        &op_id,
        &idem,
        "",
        0,
    )?;
    if let Some(existing) = existing {
        let status = existing.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "unknown" || status == "pending" {
            let _ = reconcile(app, &receipt_id_tmp).await;
            if let Some(updated) = by_id(app, &receipt_id_tmp) {
                return Ok(updated);
            }
        }
        return Ok(existing);
    }
    let receipt_id = receipt_id_tmp;
    let wire_text = if content.is_some() {
        match crate::outbound_media::materialize_content(app, &grant.login_id, &text).await {
            Ok(rendered) => rendered,
            Err(error) => {
                let detail = if error.message.starts_with("媒体转存失败") {
                    error.message
                } else {
                    format!("媒体转存失败: {}", error.message)
                };
                let _ = mark(app, &receipt_id, "failed", &[], &detail, true, 0);
                return Err(ProtoError::new("send_failed", detail));
            }
        }
    } else {
        text.clone()
    };
    let send_started = now_ms() as i64;
    app.outbox
        .mark_dispatch_started(&receipt_id, send_started)
        .map_err(|e| ProtoError::new("db", e))?;
    let send_idem = if idem.is_empty() {
        format!(
            "acumen:{}:{}:{}:{}",
            worker.package_id,
            if target.login_id.is_empty() {
                &grant.login_id
            } else {
                &target.login_id
            },
            target.channel,
            receipt_id
        )
    } else {
        idem.clone()
    };
    let retry_payload = RetryPayload {
        kind: if content.is_some() {
            "content".into()
        } else {
            "text".into()
        },
        grant: grant.clone(),
        target: RetryTarget {
            channel: target.channel.clone(),
            group_id: target.group_id.clone(),
            user_id: target.user_id.clone(),
            cross: target.cross,
            platform: target.platform.clone(),
            login_id: target.login_id.clone(),
            kind: target.kind.as_str().to_string(),
            peer: target.peer.clone(),
        },
        text: text.clone(),
        reply_to: reply_to.clone(),
        feature: worker.feature.clone(),
        file: None,
        idem_key: send_idem.clone(),
    };
    let send_result = if content.is_some() {
        app.satori
            .send_content(
                &grant.login_id,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &wire_text,
                reply_to.as_deref(),
                &send_idem,
            )
            .await
    } else {
        app.satori
            .send(
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &text,
                reply_to.as_deref(),
                &send_idem,
            )
            .await
    };
    match send_result {
        Ok(ids) => {
            let value = mark(app, &receipt_id, "sent", &ids, "", true, 0)?
                .unwrap_or_else(|| json!({"receipt_id": receipt_id, "status": "sent"}));
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(),
                ts_ms: crate::util::now_ms(),
                channel_id: target.channel.clone(),
                group_id: target.group_id.clone(),
                kind: "text".into(),
                text: text.clone(),
                message_ids: ids.clone(),
                feature: worker.feature.clone(),
            });
            crate::eventlog::outbound(
                app,
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &text,
                &worker.feature,
                "text",
                &ids,
                reply_to.as_deref(),
            );
            register_echo(app, &receipt_id, &grant, &target, &ids, &text, "text");
            dispatch_sent(
                app,
                &worker.feature,
                &grant,
                &receipt_id,
                &ids,
                &text,
                &target,
                reply_to.as_deref(),
            );
            Ok(value)
        }
        Err(error) => {
            settle_send_error(app, &params, &receipt_id, &error, Some(retry_payload)).await
        }
    }
}

pub(crate) fn dispatch_sent(
    app: &Arc<App>,
    feature: &str,
    grant: &Grant,
    receipt_id: &str,
    ids: &[String],
    text: &str,
    target: &Target,
    reply_to: Option<&str>,
) {
    if grant.trigger_message_id.is_empty() {
        return;
    }
    let index = app.index();
    let data = json!({
        "receipt_id": receipt_id, "message_ids": ids, "trigger_message_id": grant.trigger_message_id,
        "channel_id": target.channel, "group_id": target.group_id, "login_id": grant.login_id,
        "platform": grant.platform, "sender_feature": feature, "text": text,
        "reply_to": reply_to, "target_user_id": target.user_id, "cross": target.cross,
    });
    let source = crate::event::InboundEvent {
        topic: "message.sent".into(),
        event_id: format!("sent:{receipt_id}"),
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        login_id: grant.login_id.clone(),
        self_id: grant.self_id.clone(),
        channel_id: target.channel.clone(),
        group_id: target.group_id.clone(),
        user_id: grant.actor.user_id.clone(),
        message_id: grant.trigger_message_id.clone(),
        text: text.to_string(),
        reply_to: reply_to.map(str::to_string),
        segments: Value::Null,
        raw: data.clone(),
        timestamp: now_secs(),
        received_at: now_ms(),
        is_self: false,
        manual_self: false,
        actor: Some(grant.actor.clone()),
        call_chain: Vec::new(),
        skip_features: Vec::new(),
        session_id: grant.session_id.clone(),
        session_epoch: grant.session_epoch,
        sequence: 0,
        echo_of: None,
        late_session: false,
        user_official: false,
    };
    let targets = index.hook_features("sent", "message.sent", &source);
    if targets.is_empty() {
        return;
    }
    for feature in targets {
        let app2 = app.clone();
        let source2 = source.clone();
        let data2 = data.clone();
        tokio::spawn(async move {
            app2.supervisor
                .notify_ensured(&app2, &feature, "message.sent", data2, &source2)
                .await;
        });
    }
}

/// 明确拒收的 HTTP 状态（429/503）：插件显式声明 strict_http_failure 时按失败处理，
/// 可马上用同幂等键重试；未声明的调用仍按回执不明确处理，绝不冒重复发送风险。
pub(crate) fn strict_http_failed(params: &Value, message: &str) -> bool {
    params
        .get("strict_http_failure")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && (message.contains("HTTP 503") || message.contains("HTTP 429"))
}

pub(crate) fn xml_attr_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub async fn send_file(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    crate::services::require_perm(worker, "send_file")?;
    let grant = crate::services::require_grant(app, worker, &params)?;
    let grant = effective_grant(app, worker, &grant, &params)?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe file path"));
    }
    let base = app.instance.plugin_data_dir(&worker.feature);
    let candidate = base.join(rel);
    let canonical = candidate
        .canonicalize()
        .map_err(|e| ProtoError::new("not_found", format!("file not found: {e}")))?;
    let base_canon = base.canonicalize().unwrap_or(base.clone());
    if !canonical.starts_with(&base_canon) {
        return Err(ProtoError::new(
            "bad_params",
            "file path escapes plugin data directory",
        ));
    }
    let max_bytes = crate::util::env_var("ACUMEN_SEND_FILE_MAX_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(|mb| mb.clamp(64, 1024) as usize * 1024 * 1024)
        .unwrap_or(512 * 1024 * 1024);
    let meta_len = std::fs::metadata(&canonical)
        .map_err(|e| ProtoError::new("io", format!("stat file: {e}")))?
        .len() as usize;
    if meta_len == 0 {
        return Err(ProtoError::new("bad_params", "file is empty"));
    }
    if meta_len > max_bytes {
        return Err(ProtoError::new(
            "too_large",
            format!("file exceeds {} MiB", max_bytes / (1024 * 1024)),
        ));
    }
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            canonical
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "file.bin".into());
    let mime = params
        .get("mime")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| acumen_media_core::mime_for_name(&name).to_string());
    let target = resolve_target(app, worker, &grant, &params)?;
    check_broadcast_scope(app, &grant, &target)?;
    let grant = bind_grant_to_target(app, &grant, &target);
    let need_element = if params
        .get("video")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "video"
    } else if params
        .get("audio")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "audio"
    } else if params
        .get("image")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        "img"
    } else {
        "file"
    };
    check_upload_capability(app, &grant.login_id, meta_len as u64)?;
    check_element_capability(app, &grant.login_id, need_element)?;
    let reply_to = params
        .get("reply_to")
        .and_then(Value::as_str)
        .map(str::to_string);
    let op_id = params
        .get("op_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let idem = idem_key(worker, &grant, &target, &op_id);
    let as_image = params
        .get("image")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let as_sticker = as_image
        && params
            .get("sticker")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let as_video = params
        .get("video")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let as_audio = params
        .get("audio")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let marker = format!("__file__:{name}");
    let media_kind = if as_video {
        "video"
    } else if as_image {
        "img"
    } else if as_audio {
        "audio"
    } else {
        "file"
    };
    let file_size = meta_len as i64;
    let (receipt_id_tmp, existing) = begin_receipt(
        app,
        worker,
        &grant,
        &target,
        &marker,
        reply_to.as_deref(),
        &op_id,
        &idem,
        media_kind,
        file_size,
    )?;
    if let Some(existing) = existing {
        let status = existing.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "unknown" || status == "pending" {
            let _ = reconcile(app, &receipt_id_tmp).await;
            if let Some(updated) = by_id(app, &receipt_id_tmp) {
                return Ok(updated);
            }
        }
        return Ok(existing);
    }
    let receipt_id = receipt_id_tmp;
    let send_idem = if idem.is_empty() {
        format!(
            "acumen:{}:{}:{}:{}",
            worker.package_id,
            if target.login_id.is_empty() {
                &grant.login_id
            } else {
                &target.login_id
            },
            target.channel,
            receipt_id
        )
    } else {
        idem.clone()
    };
    let outbound_kind = if as_sticker {
        "sticker"
    } else if as_image {
        "image"
    } else if as_video {
        "video"
    } else if as_audio {
        "audio"
    } else {
        "file"
    };
    let retry_payload = RetryPayload {
        kind: "file".into(),
        grant: grant.clone(),
        target: RetryTarget {
            channel: target.channel.clone(),
            group_id: target.group_id.clone(),
            user_id: target.user_id.clone(),
            cross: target.cross,
            platform: target.platform.clone(),
            login_id: target.login_id.clone(),
            kind: target.kind.as_str().to_string(),
            peer: target.peer.clone(),
        },
        text: marker.clone(),
        reply_to: reply_to.clone(),
        feature: worker.feature.clone(),
        idem_key: send_idem.clone(),
        file: Some(RetryFile {
            rel: rel.to_string(),
            name: name.clone(),
            mime: mime.clone(),
            as_image,
            as_sticker,
            as_video,
            as_audio,
            marker: marker.clone(),
            media_kind: media_kind.to_string(),
            outbound_kind: outbound_kind.to_string(),
            spool_rel: String::new(),
        }),
    };
    let uploaded = match app
        .satori
        .upload_media_file(&grant.login_id, &canonical, &name, &mime)
        .await
    {
        Ok(media) => media.uri,
        Err(error) => {
            let mut wrapped = crate::satori::SatoriError::new(
                error.category,
                &error.code,
                format!("upload failed: {}", error.message),
            );
            wrapped.retry_class = error.retry_class;
            wrapped.retry_after_ms = error.retry_after_ms;
            wrapped.retry_unsent_ms = error.retry_unsent_ms.or_else(|| {
                matches!(
                    error.category,
                    acumen_contract::ErrorCategory::TemporarilyUnavailable
                        | acumen_contract::ErrorCategory::RateLimited
                )
                .then_some(error.retry_after_ms.unwrap_or(2000))
            });
            wrapped.ambiguous = false;
            return settle_send_error(app, &params, &receipt_id, &wrapped, Some(retry_payload))
                .await;
        }
    };
    let content = build_file_content(&uploaded, &name, as_image, as_sticker, as_video, as_audio);
    let send_started = now_ms() as i64;
    app.outbox
        .mark_dispatch_started(&receipt_id, send_started)
        .map_err(|e| ProtoError::new("db", e))?;
    match app
        .satori
        .send_content(
            &grant.login_id,
            &target.channel,
            target.group_id.as_deref(),
            target.user_id.as_deref(),
            &content,
            reply_to.as_deref(),
            &send_idem,
        )
        .await
    {
        Ok(ids) => {
            let value = mark(app, &receipt_id, "sent", &ids, "", true, 0)?
                .unwrap_or_else(|| json!({"receipt_id": receipt_id, "status": "sent"}));
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(),
                ts_ms: crate::util::now_ms(),
                channel_id: target.channel.clone(),
                group_id: target.group_id.clone(),
                kind: outbound_kind.to_string(),
                text: marker.clone(),
                message_ids: ids.clone(),
                feature: worker.feature.clone(),
            });
            let media = if as_sticker {
                "sticker"
            } else if as_image {
                "image"
            } else if as_video {
                "video"
            } else if as_audio {
                "audio"
            } else {
                "file"
            };
            crate::eventlog::outbound(
                app,
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &marker,
                &worker.feature,
                media,
                &ids,
                reply_to.as_deref(),
            );
            register_echo(app, &receipt_id, &grant, &target, &ids, &marker, media);
            dispatch_sent(
                app,
                &worker.feature,
                &grant,
                &receipt_id,
                &ids,
                &marker,
                &target,
                reply_to.as_deref(),
            );
            Ok(value)
        }
        Err(error) => {
            settle_send_error(app, &params, &receipt_id, &error, Some(retry_payload)).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_receipt() -> Value {
        json!({
            "receipt_id": "rc-1", "status": "unknown",
            "channel_id": "282381753", "group_id": "282381753", "self_id": "3373167460",
            "text": "__file__:我从神经病院逃出来玩了两分钟绝地潜兵.mp4",
            "media_kind": "video", "media_size": 20337802, "sent_after_ms": 1798191269335i64
        })
    }

    #[test]
    fn xml_entities_decode_once_and_attrs_parse() {
        assert_eq!(xml_unescape("&quot;a&amp;b&quot;&amp;lt;"), "\"a&b\"&lt;");
        assert_eq!(strip_xml("你好&lt;世界&gt;<br/>尾"), "你好<世界>尾");
        let els = parse_media_elements(
            "<video src=\"internal:red/1/_tmp/opaque\" file-size=\"20337802\"/>好一个<img src=\"u\" name=\"a&amp;b.png\" file-size=\"123\"/>",
        );
        assert_eq!(els.len(), 2);
        assert_eq!(els[0].kind, "video");
        assert_eq!(els[0].file_size, 20337802);
        assert_eq!(els[0].name, "");
        assert_eq!(els[1].name, "a&b.png");
        assert_eq!(els[1].file_size, 123);
    }

    #[test]
    fn media_match_uses_file_size_without_filename() {
        let r = video_receipt();
        let mk_msg = |id: &str, size: i64, ct: i64, sender: &str, ts: i64| {
            json!({
                "id": id, "content": format!("<video src=\"internal:red/3373167460/_tmp/opaque{size}\" file-size=\"{size}\"/>"),
                "channel": {"id": "282381753", "type": ct}, "user": {"id": sender}, "created_at": ts
            })
        };
        // 真实 QQ 形态：content 不含文件名，只有 file-size
        let good = Candidate::from_value(&mk_msg(
            "m-good",
            20337802,
            0,
            "3373167460",
            1798191269335 + 30000,
        ))
        .unwrap();
        assert!(
            candidate_matches(&good, &r, false),
            "file-size exact match must succeed without name attr"
        );

        // 123 秒后才出现的其它大小视频不能张冠李戴
        let other = Candidate::from_value(&mk_msg(
            "m-other",
            29693877,
            0,
            "3373167460",
            1798191269335 + 122700,
        ))
        .unwrap();
        assert!(!candidate_matches(&other, &r, false));

        // 群 type 错误、他人发送、早于发送时间都必须拒绝
        assert!(!candidate_matches(
            &Candidate::from_value(&mk_msg(
                "x1",
                20337802,
                1,
                "3373167460",
                1798191269335 + 30000
            ))
            .unwrap(),
            &r,
            false
        ));
        assert!(!candidate_matches(
            &Candidate::from_value(&mk_msg("x2", 20337802, 0, "999", 1798191269335 + 30000))
                .unwrap(),
            &r,
            false
        ));
        assert!(!candidate_matches(
            &Candidate::from_value(&mk_msg(
                "x3",
                20337802,
                0,
                "3373167460",
                1798191269335 - 60000
            ))
            .unwrap(),
            &r,
            false
        ));

        // 私聊 private: 前缀与 type=1 匹配
        let rp = json!({"channel_id": "private:222333", "group_id": "", "self_id": "3373167460", "text": "私聊原文", "sent_after_ms": 1798191269335i64});
        let mp = Candidate::from_value(&json!({
            "id": "p1", "content": "私聊原文", "channel": {"id": "private:222333", "type": 1},
            "user": {"id": "3373167460"}, "created_at": 1798191269335i64
        }))
        .unwrap();
        assert!(candidate_matches(&mp, &rp, false));
    }

    #[test]
    fn xml_and_mface_receipts_match_platform_history() {
        let mk_receipt = |text: &str| {
            json!({
                "channel_id": "130892139", "group_id": "130892139", "self_id": "3373167460",
                "text": text, "sent_after_ms": 1798191269335i64
            })
        };
        let cand = Candidate::from_value(&json!({
            "id": "m-xml", "content": "<img src=\"https://x/a.png\"/>你好", "channel": {"id": "130892139", "type": 0},
            "user": {"id": "3373167460"}, "created_at": 1798191269335i64 + 1000
        })).unwrap();
        assert!(candidate_matches(
            &cand,
            &mk_receipt("<img src=\"https://x/a.png\"/>你好"),
            false
        ));
        let mface = Candidate::from_value(&json!({
            "id": "m-mf", "content": "<satori-qq:mface emoji-id=\"abc\" emoji-package-id=\"1\" summary=\"[跳舞]\"/>",
            "channel": {"id": "130892139", "type": 0}, "user": {"id": "3373167460"}, "created_at": 1798191269335i64 + 1000
        })).unwrap();
        assert!(candidate_matches(
            &mface,
            &mk_receipt("<mface emoji_id=\"abc\" summary=\"[跳舞]\"/>"),
            false
        ));
        // hint_trusted (内核给出的精确 message_id) 在落点/发送者/时间均正确时直接采信，不再被 XML 差异卡住。
        let hint_rec = json!({
            "channel_id": "130892139", "group_id": "130892139", "self_id": "3373167460",
            "text": "<mface emoji_id=\"other\" summary=\"[x]\"/>", "sent_after_ms": 1798191269335i64
        });
        assert!(candidate_matches(&mface, &hint_rec, true));
    }

    #[test]
    fn forward_element_normalizes_to_message_for_capability_checks() {
        assert_eq!(normalized_element("forward"), "message");
        assert_eq!(normalized_element("image"), "img");
        assert_eq!(normalized_element("mface"), "emoji");
    }

    #[test]
    fn retry_file_deserializes_legacy_payload_without_spool_rel() {
        let legacy = r#"{"rel":"jobs/x/a.mp4","name":"a.mp4","mime":"video/mp4","as_image":false,"as_sticker":false,"as_video":true,"as_audio":false,"marker":"__file__:a.mp4","media_kind":"video","outbound_kind":"video"}"#;
        let file: RetryFile = serde_json::from_str(legacy).unwrap();
        assert_eq!(file.spool_rel, "");
        assert_eq!(file.rel, "jobs/x/a.mp4");
        assert!(safe_spool_entry("rc-07133239a59730390012").is_some());
        assert!(safe_spool_entry("../escape").is_none());
        assert!(safe_spool_entry("").is_none());
    }

    #[test]
    fn hint_extraction_from_qq_error() {
        let m = "send failed (code=-2): send outcome unknown; confirmation timeout; do not retry; message_id=7797389727592682009";
        assert_eq!(
            extract_message_id_hints(m),
            vec!["7797389727592682009".to_string()]
        );
        let m2 = "{\"code\":\"internal_error\",\"message\":\"send outcome unknown message_id= 12345678\"}";
        assert!(extract_message_id_hints(m2).contains(&"12345678".to_string()));
    }
}
