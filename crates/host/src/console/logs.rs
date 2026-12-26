use super::*;

pub(crate) async fn api_logs(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return unauthorized().into_response();
    }
    let n = q
        .get("n")
        .or_else(|| q.get("limit"))
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(300)
        .clamp(1, 5000);
    let query = crate::configapi::LogsQuery {
        file: q.get("file").cloned(),
        limit: n,
        query: q.get("q").cloned().unwrap_or_default(),
        level: q.get("level").cloned().unwrap_or_default(),
    };
    let bytes = st.app.logs.query_bytes(&query);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes.as_ref().clone()))
        .unwrap_or_else(|_| {
            (StatusCode::INTERNAL_SERVER_ERROR, "logs encode failed").into_response()
        })
}

pub(crate) fn tail_new_logs(app: &App, offsets: &mut HashMap<String, u64>) -> Vec<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let dir = app.instance.logs_dir();
    let mut entries = Vec::new();
    let Ok(read) = std::fs::read_dir(&dir) else {
        return entries;
    };
    let mut files: Vec<(String, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?.to_string();
            (name.ends_with(".log") && !name.contains('/') && !name.contains('\\'))
                .then_some((name, path))
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path) in files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let len = meta.len();
        let off = offsets.entry(name.clone()).or_insert(0);
        if len < *off {
            *off = 0;
        }
        if len <= *off {
            continue;
        }
        let Ok(mut file) = std::fs::File::open(&path) else {
            continue;
        };
        if file.seek(SeekFrom::Start(*off)).is_err() {
            continue;
        }
        let mut bytes = Vec::new();
        let to_read = (len - *off).min(2 * 1024 * 1024) as usize;
        bytes.resize(to_read, 0);
        let Ok(n) = file.read(&mut bytes) else {
            continue;
        };
        bytes.truncate(n);
        let Some(last_nl) = bytes.iter().rposition(|b| *b == b'\n') else {
            continue;
        };
        let consumed = last_nl + 1;
        *off += consumed as u64;
        let text = String::from_utf8_lossy(&bytes[..consumed]);
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let clean = redact_log_line(line);
            let level = crate::configapi::line_level(&clean);
            entries.push(json!({"file": name, "level": level, "text": clean}));
            if entries.len() >= 500 {
                return entries;
            }
        }
    }
    entries
}

pub(crate) async fn api_logs_stream(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return unauthorized().into_response();
    }
    let app = st.app.clone();
    let mut offsets: HashMap<String, u64> = HashMap::new();
    if let Ok(read) = std::fs::read_dir(app.instance.logs_dir()) {
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.ends_with(".log") {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            offsets.insert(name, size);
        }
    }
    let state = (app, offsets, true, 0u64);
    let stream =
        futures_util::stream::unfold(state, |(app, mut offsets, first, tick)| async move {
            if !first {
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            }
            if app.shutdown.load(std::sync::atomic::Ordering::Relaxed) {
                return None;
            }
            let chunk = if first {
                "retry: 2000\n\nevent: ready\ndata: {\"ok\":true}\n\n".to_string()
            } else {
                let entries = tail_new_logs(&app, &mut offsets);
                if entries.is_empty() {
                    if tick % 15 == 14 {
                        ": keepalive\n\n".to_string()
                    } else {
                        String::new()
                    }
                } else {
                    format!("data: {}\n\n", json!({"entries": entries}))
                }
            };
            Some((
                Ok::<Bytes, std::io::Error>(Bytes::from(chunk)),
                (app, offsets, false, tick + 1),
            ))
        });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "stream failed").into_response())
}

pub(crate) async fn api_events(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let limit = q
        .get("n")
        .or_else(|| q.get("limit"))
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(1000)
        .clamp(1, 5000);
    let after_id = q.get("after_id").and_then(|v| v.parse::<u64>().ok());
    let query = crate::eventlog::EventsQuery {
        limit,
        after_id,
        kind: q.get("kind").cloned().unwrap_or_default(),
        q: q.get("q").cloned().unwrap_or_default(),
        platform: q.get("platform").cloned().unwrap_or_default(),
        group: q.get("group").cloned().unwrap_or_default(),
    };
    let catalog = st.app.platform_catalog();
    Ok(Json(st.app.events.query_with_catalog(&query, &catalog)))
}

pub(crate) async fn api_events_stream(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if !authorized(&st, &headers, &q) {
        return unauthorized().into_response();
    }
    let app = st.app.clone();
    let rx = app.events.subscribe();
    let cursor = q
        .get("after_id")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or_else(|| app.events.latest_id());
    let ready = format!(
        "retry: 2000\n\nevent: ready\ndata: {}\n\n",
        json!({"ok": true, "latest_id": cursor})
    );
    let state = (app, rx, cursor, Some(Bytes::from(ready)));
    let stream =
        futures_util::stream::unfold(state, |(app, mut rx, mut cursor, first)| async move {
            if let Some(ready) = first {
                return Some((Ok::<Bytes, std::io::Error>(ready), (app, rx, cursor, None)));
            }
            let mut chunk: Option<String> = None;
            loop {
                if app.shutdown.load(std::sync::atomic::Ordering::Relaxed) {
                    return None;
                }
                match tokio::time::timeout(std::time::Duration::from_secs(15), rx.recv()).await {
                    Ok(Ok(event)) => {
                        let id = event.get("id").and_then(Value::as_u64).unwrap_or(0);
                        if id <= cursor {
                            continue;
                        }
                        cursor = id;
                        chunk = Some(format!("data: {}\n\n", json!({"events": [event]})));
                        break;
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                        let catalog = app.platform_catalog();
                        let snap = app.events.query_with_catalog(&crate::eventlog::EventsQuery {
                            limit: 500,
                            after_id: Some(cursor),
                            kind: String::new(),
                            q: String::new(),
                            platform: String::new(),
                            group: String::new(),
                        }, &catalog);
                        let events = snap.get("events").cloned().unwrap_or_else(|| json!([]));
                        if let Some(id) = events
                            .as_array()
                            .and_then(|a| a.last())
                            .and_then(|e| e.get("id"))
                            .and_then(Value::as_u64)
                        {
                            cursor = id;
                        }
                        chunk = Some(format!("data: {}\n\n", json!({"events": events})));
                        break;
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => return None,
                    Err(_) => {
                        chunk = Some(": keepalive\n\n".to_string());
                        break;
                    }
                }
            }
            let bytes = Bytes::from(chunk.unwrap_or_default());
            Some((Ok::<Bytes, std::io::Error>(bytes), (app, rx, cursor, None)))
        });
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-accel-buffering", "no")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| (StatusCode::INTERNAL_SERVER_ERROR, "stream failed").into_response())
}

pub(crate) fn tail_logs(
    app: &App,
    cache: &std::sync::Mutex<HashMap<String, (u64, u128, Vec<(i64, String)>)>>,
    limit: usize,
) -> Vec<String> {
    // 增量尾部缓存：元数据（长度+mtime）未变的日志文件完全不打开；变更时只读末尾 64KB 并仅脱敏末尾 limit 行。
    let dir = app.instance.logs_dir();
    let limit = limit.clamp(1, 200);
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };
    let mut seen = std::collections::HashSet::new();
    let mut per_file: Vec<Vec<(i64, String)>> = Vec::new();
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("log") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let len = meta.len();
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let key = entry.file_name().to_string_lossy().to_string();
        seen.insert(key.clone());
        if let Some((clen, cmtime, lines)) = cache.get(&key) {
            if *clen == len && *cmtime == mtime_ns {
                per_file.push(lines.clone());
                continue;
            }
        }
        let chunk = (len.min(65536)) as usize;
        let mut parsed: Vec<(i64, String)> = Vec::new();
        if chunk > 0 {
            if let Ok(mut f) = std::fs::File::open(&path) {
                use std::io::{Read, Seek, SeekFrom};
                if f.seek(SeekFrom::End(-(chunk as i64))).is_ok() {
                    let mut buf = vec![0u8; chunk];
                    if let Ok(n) = f.read(&mut buf) {
                        let text = String::from_utf8_lossy(&buf[..n]);
                        let raw_lines: Vec<&str> =
                            text.lines().filter(|l| !l.trim().is_empty()).collect();
                        let start = raw_lines.len().saturating_sub(limit);
                        for l in &raw_lines[start..] {
                            let ts = l
                                .split_whitespace()
                                .next()
                                .filter(|t| t.len() >= 10 && t.bytes().all(|b| b.is_ascii_digit()))
                                .and_then(|t| t.parse::<i64>().ok())
                                .unwrap_or((mtime_ns / 1_000_000_000) as i64);
                            parsed.push((ts, redact_log_line(l)));
                        }
                    }
                }
            }
        }
        cache.insert(key, (len, mtime_ns, parsed.clone()));
        per_file.push(parsed);
    }
    cache.retain(|k, _| seen.contains(k));
    drop(cache);
    let mut all: Vec<(i64, String)> = Vec::new();
    for lines in per_file {
        all.extend(lines);
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let start = all.len().saturating_sub(limit);
    all[start..].iter().map(|(_, s)| s.clone()).collect()
}
