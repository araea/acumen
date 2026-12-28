use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use araea_wordcloud::{WordCloudBuilder, WordInput};
use chrono::{Datelike, FixedOffset, TimeZone};
use jieba_rs::Jieba;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const SURFACE: &str = "#fbf8ff";
const COLORS: [&str; 5] = ["#24389c", "#565c84", "#6c3400", "#006951", "#845000"];

fn stop_words() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| {
        [
            "我",
            "你",
            "他",
            "她",
            "它",
            "我们",
            "你们",
            "他们",
            "咱们",
            "大家",
            "自己",
            "别人",
            "人家",
            "这里",
            "那里",
            "哪里",
            "谁",
            "各位",
            "群友",
            "群主",
            "管理员",
            "某人",
            "这个",
            "那个",
            "这种",
            "那种",
            "这样",
            "那样",
            "这些",
            "那些",
            "什么",
            "怎么",
            "为什么",
            "因为",
            "所以",
            "但是",
            "可是",
            "然后",
            "还是",
            "就是",
            "不是",
            "没有",
            "可以",
            "一个",
            "一下",
            "一起",
            "已经",
            "现在",
            "今天",
            "昨天",
            "明天",
            "时候",
            "知道",
            "觉得",
            "应该",
            "可能",
            "如果",
            "虽然",
            "而且",
            "或者",
            "以及",
            "还有",
            "只是",
            "真的",
            "其实",
            "这样",
            "那样",
            "哈哈",
            "哈哈哈",
            "hhh",
            "http",
            "https",
            "www",
            "com",
            "的",
            "了",
            "吗",
            "呢",
            "啊",
            "吧",
            "呀",
            "词云",
            "本群",
            "跨群",
            "我的",
            "今日",
            "昨日",
            "本周",
            "上周",
            "近7天",
            "近30天",
            "本月",
            "上月",
            "今年",
            "去年",
        ]
        .into_iter()
        .collect()
    })
}

fn is_rich_marker(inner: &str) -> bool {
    inner.starts_with('@')
        || matches!(
            inner,
            "图片"
                | "动画表情"
                | "表情"
                | "语音"
                | "视频"
                | "音乐"
                | "戳一戳"
                | "猜拳"
                | "骰子"
                | "合并转发"
                | "回复"
                | "卡片"
                | "文件"
        )
}

fn clean_rich(rich: &str) -> String {
    let mut clean = String::with_capacity(rich.len());
    let mut rest = rich;
    while let Some(start) = rest.find('[') {
        clean.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else {
            clean.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inner = &after[..end];
        if is_rich_marker(inner) {
            clean.push(' ');
        } else {
            clean.push('[');
            clean.push_str(inner);
            clean.push(']');
        }
        rest = &after[end + 1..];
    }
    clean.push_str(rest);
    clean
}

fn beijing() -> chrono::DateTime<FixedOffset> {
    chrono::Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
}

fn day_start(dt: chrono::DateTime<FixedOffset>) -> i64 {
    let offset = FixedOffset::east_opt(8 * 3600).unwrap();
    offset
        .from_local_datetime(&dt.date_naive().and_hms_opt(0, 0, 0).unwrap())
        .single()
        .map(|d| d.timestamp())
        .unwrap_or(dt.timestamp())
}

pub fn time_range(token: &str) -> Option<(i64, i64)> {
    let now = beijing();
    let ts = now.timestamp();
    let today = day_start(now);
    let weekday = now.weekday().num_days_from_monday() as i64;
    let week = today - weekday * 86400;
    let month_start = chrono::FixedOffset::east_opt(8 * 3600)
        .unwrap()
        .from_local_datetime(
            &now.date_naive()
                .with_day(1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap(),
        )
        .single()
        .map(|d| d.timestamp())
        .unwrap_or(today);
    let year_start = chrono::FixedOffset::east_opt(8 * 3600)
        .unwrap()
        .from_local_datetime(
            &chrono::NaiveDate::from_ymd_opt(now.year(), 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap(),
        )
        .single()
        .map(|d| d.timestamp())
        .unwrap_or(today);
    match token {
        "今日" => Some((today, ts + 1)),
        "昨日" => Some((today - 86400, today)),
        "本周" => Some((week, ts + 1)),
        "上周" => Some((week - 7 * 86400, week)),
        "近7天" => Some((ts - 7 * 86400, ts + 1)),
        "近30天" => Some((ts - 30 * 86400, ts + 1)),
        "本月" => Some((month_start, ts + 1)),
        "上月" => {
            let prev = month_start - 1;
            let dt = FixedOffset::east_opt(8 * 3600)
                .unwrap()
                .timestamp_opt(prev, 0)
                .single()?;
            let prev_month = FixedOffset::east_opt(8 * 3600)
                .unwrap()
                .from_local_datetime(
                    &dt.date_naive()
                        .with_day(1)
                        .unwrap()
                        .and_hms_opt(0, 0, 0)
                        .unwrap(),
                )
                .single()
                .map(|d| d.timestamp())?;
            Some((prev_month, month_start))
        }
        "今年" => Some((year_start, ts + 1)),
        "去年" => Some((year_start - 365 * 86400, year_start)),
        "总" => Some((0, ts + 1)),
        _ => None,
    }
}

const SCOPES: [&str; 3] = ["本群", "跨群", "我的"];
const TIMES: [&str; 11] = [
    "今日", "昨日", "本周", "上周", "近7天", "近30天", "本月", "上月", "今年", "去年", "总",
];

fn parse_request(ctx: &PluginContext, event: &EventEnvelope) -> Option<(String, String)> {
    let raw = if let Some(cmd) = event.command.as_ref() {
        if cmd.name != "词云" {
            return None;
        }
        cmd.args.trim().to_string()
    } else {
        let mut text = event.text.trim().to_string();
        let prefixes = ctx
            .instance_info()
            .get("prefixes")
            .and_then(Value::as_array);
        if let Some(prefixes) = prefixes {
            for p in prefixes.iter().filter_map(Value::as_str) {
                if !p.is_empty() && text.starts_with(p) {
                    text = text[p.len()..].trim_start().to_string();
                    break;
                }
            }
        }
        if !text.ends_with("词云") {
            return None;
        }
        let head = text[..text.len() - "词云".len()].trim().to_string();
        if head.is_empty() {
            return None;
        }
        head
    };
    let compact = raw.replace(' ', "");
    let (mut scope, mut time) = (None, None);
    for s in SCOPES {
        if compact.starts_with(s) {
            scope = Some(s.to_string());
            break;
        }
    }
    let after_scope = match &scope {
        Some(s) => &compact[s.len()..],
        None => compact.as_str(),
    };
    for t in TIMES {
        if after_scope.starts_with(t) {
            time = Some(t.to_string());
            break;
        }
    }
    if scope.is_none() && time.is_none() {
        if compact == "词云" || compact.is_empty() {
            return Some(("本群".into(), "今日".into()));
        }
        // 也接受现代写法：词云 我的 近7天（空格已去除，与上面同理）；不认识就忽略
        for s in SCOPES {
            if let Some(rest) = compact.strip_prefix(s)
                && let Some(t) = TIMES.iter().find(|t| rest == **t)
            {
                return Some((s.to_string(), t.to_string()));
            }
        }
        for t in TIMES {
            if compact == t {
                return Some(("本群".into(), t.into()));
            }
        }
        return None;
    }
    let rest = match &time {
        Some(t) => &after_scope[t.len()..],
        None => after_scope,
    };
    if !rest.is_empty() {
        return None;
    }
    Some((
        scope.unwrap_or_else(|| "本群".into()),
        time.unwrap_or_else(|| "今日".into()),
    ))
}


fn extract_word_counts(texts: &[String]) -> Vec<(String, i64)> {
    let jieba = Jieba::new();
    let stops = stop_words();
    let mut freq: HashMap<String, i64> = HashMap::new();
    for line in texts {
        let clean = clean_rich(line);
        for token in jieba.cut(&clean, false) {
            let w = token.word.trim();
            if w.chars().count() <= 1 || stops.contains(w) {
                continue;
            }
            if w.chars().all(|c| c.is_numeric() || c.is_ascii_punctuation()) {
                continue;
            }
            *freq.entry(w.to_string()).or_insert(0) += 1;
        }
    }
    let mut words: Vec<(String, i64)> = freq.into_iter().collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    words
}

fn tokenize_texts(texts: &[String], limit: usize) -> Result<(Vec<WordInput>, String), String> {
    let jieba = Jieba::new();
    let stops = stop_words();
    let mut freq: HashMap<String, f64> = HashMap::new();
    for line in texts {
        let clean = clean_rich(line);
        for token in jieba.cut(&clean, false) {
            let w = token.word.trim();
            if w.chars().count() <= 1 || stops.contains(w) {
                continue;
            }
            if w.chars()
                .all(|c| c.is_numeric() || c.is_ascii_punctuation())
            {
                continue;
            }
            *freq.entry(w.to_string()).or_insert(0.0) += 1.0;
        }
    }
    if freq.is_empty() {
        return Err("有效词汇为空（可能被过滤）".into());
    }
    let mut words: Vec<(String, f64)> = freq.into_iter().collect();
    words.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    words.truncate(limit.clamp(1, 200));
    let list: Vec<WordInput> = words
        .iter()
        .map(|(text, size)| WordInput::new(text.clone(), *size as f32))
        .collect();
    let top: Vec<String> = words.iter().take(8).map(|(w, _)| w.clone()).collect();
    Ok((list, top.join("、")))
}

fn font_db() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        for dir in [
            "/system/fonts",
            "/system/font",
            "/data/fonts",
            "/product/fonts",
            "/system/product/fonts",
        ] {
            if std::path::Path::new(dir).is_dir() {
                db.load_fonts_dir(dir);
            }
        }
        if let Ok(prefix) = std::env::var("PREFIX") {
            db.load_fonts_dir(std::path::Path::new(&prefix).join("share/fonts"));
        }
        db
    })
}

fn load_font(path: &str, family: &str) -> Result<Vec<u8>, String> {
    if !path.trim().is_empty() {
        return std::fs::read(path.trim()).map_err(|e| format!("加载字体文件失败：{path}（{e}）"));
    }
    let db = font_db();
    let families: Vec<fontdb::Family> = if family.trim().is_empty() {
        vec![
            fontdb::Family::Name("Noto Sans CJK SC"),
            fontdb::Family::Name("Noto Sans SC"),
            fontdb::Family::SansSerif,
        ]
    } else {
        vec![
            fontdb::Family::Name(family.trim()),
            fontdb::Family::SansSerif,
        ]
    };
    let query = fontdb::Query {
        families: &families,
        weight: fontdb::Weight::NORMAL,
        ..Default::default()
    };
    if let Some(id) = db.query(&query)
        && let Some(data) = db.with_face_data(id, |data, _| data.to_vec())
    {
        return Ok(data);
    }
    for file in [
        "/system/fonts/NotoSansCJK-Regular.ttc",
        "/system/fonts/DroidSansFallbackFull.ttf",
        "/system/fonts/DroidSansFallback.ttf",
    ] {
        if std::path::Path::new(file).is_file()
            && let Ok(data) = std::fs::read(file)
        {
            return Ok(data);
        }
    }
    Err("找不到可用 CJK 字体，请在配置里填写 font_path".into())
}

fn build_cloud(
    words: Vec<WordInput>,
    font: Vec<u8>,
    width: u32,
    height: u32,
    vertical: bool,
    seed: u64,
) -> Result<Vec<u8>, String> {
    if !(64..=2048).contains(&width)
        || !(64..=2048).contains(&height)
        || u64::from(width) * u64::from(height) > 4_000_000
    {
        return Err("词云尺寸须在 64—2048 像素之间，总面积不超过 400 万像素".into());
    }
    let angles = if vertical {
        vec![0.0, 0.0, -90.0]
    } else {
        vec![0.0]
    };
    let builder = WordCloudBuilder::new()
        .size(width, height)
        .seed(seed)
        .background(SURFACE)
        .colors(COLORS.iter().map(|c| c.to_string()))
        .padding(4)
        .trim(true)
        .trim_margin(8)
        .font(font);
    let cloud = builder
        .angles(angles)
        .vertical_writing(vertical)
        .build(&words)
        .map_err(|e| format!("词云布局失败：{e}"))?;
    cloud.to_png(2.0).map_err(|e| format!("PNG 编码失败：{e}"))
}

async fn reply(ctx: &PluginContext, text: &str, quote: Option<&str>) {
    let _ = ctx
        .call_timeout(
            "send_message",
            json!({"text": text, "reply_to": quote}),
            25_000,
        )
        .await;
}

fn prune_dirs(out: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(out) else {
        return;
    };
    let mut dirs: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| {
            e.metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| (t, e.path()))
        })
        .collect();
    dirs.sort_by_key(|(t, _)| *t);
    while dirs.len() > 3 {
        let (_, p) = dirs.remove(0);
        let _ = std::fs::remove_dir_all(p);
    }
}

struct Wordcloud;

#[async_trait::async_trait]
impl Plugin for Wordcloud {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("wordcloud manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if cfg.get("enabled").and_then(Value::as_bool) == Some(false) {
            return EventResult::default();
        }
        let Some((scope, time_word)) = parse_request(ctx, &event) else {
            return EventResult::default();
        };
        let Some((since, until)) = time_range(&time_word) else {
            return EventResult::default();
        };
        let quote = if event.message_id.is_empty() {
            None
        } else {
            Some(event.message_id.as_str())
        };
        let mut params = json!({"since": since, "until": until, "limit": cfg.get("max_msg").and_then(Value::as_u64).unwrap_or(50000)});
        match scope.as_str() {
            "本群" => {
                let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else {
                    reply(
                        ctx,
                        "这个范围只在群里有效。用「本群」查群里的词云，或用「我的」查个人的。",
                        quote,
                    )
                    .await;
                    return EventResult {
                        action: EventAction::Consume,
                        rewrite_text: None,
                    };
                };
                params["group_id"] = json!(group);
            }
            "跨群" => {}
            "我的" => {
                params["user_id"] = json!(event.user_id);
            }
            _ => return EventResult::default(),
        }
        let corpus = match ctx.text_corpus(params).await {
            Ok(value) => value,
            Err(error) => {
                reply(ctx, &format!("❌ 读取聊天记录失败：{error}"), quote).await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
        };
        let texts: Vec<String> = corpus
            .get("texts")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if texts.is_empty() {
            reply(
                ctx,
                "📭 这段时间没有聊天记录\n换一个时间范围，或先让群里聊几句。",
                quote,
            )
            .await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let limit = cfg
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(50)
            .clamp(1, 200) as usize;
        let width = cfg.get("width").and_then(Value::as_u64).unwrap_or(800) as u32;
        let height = cfg.get("height").and_then(Value::as_u64).unwrap_or(600) as u32;
        let vertical = cfg.get("vertical").and_then(Value::as_bool).unwrap_or(true);
        let font_path = cfg
            .get("font_path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let font_family = cfg
            .get("font_family")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seed = (stamp % 1_000_000_007) as u64;
        let task_texts = texts.clone();
        let result = tokio::task::spawn_blocking(move || {
            let (words, top) = tokenize_texts(&task_texts, limit)?;
            let font = load_font(&font_path, &font_family)?;
            let png = build_cloud(words, font, width, height, vertical, seed)?;
            Ok::<_, String>((png, top))
        })
        .await;
        let (png, top) = match result {
            Ok(Ok((png, top))) => (png, top),
            Ok(Err(error)) => {
                ctx.log("warn", &format!("wordcloud failed: {error}"));
                reply(ctx, &format!("❌ 生成失败：{error}"), quote).await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            Err(error) => {
                reply(ctx, &format!("❌ 生成任务中断：{error}"), quote).await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
        };
        let data_dir = ctx.data_dir();
        let out_root = data_dir.join("out");
        let _ = std::fs::create_dir_all(&out_root);
        prune_dirs(&out_root);
        let rel_dir = format!("out/wc-{}", stamp);
        let abs_dir = data_dir.join(&rel_dir);
        if let Err(error) = std::fs::create_dir_all(&abs_dir) {
            reply(ctx, &format!("❌ 保存失败：{error}"), quote).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let rel = format!("{}/wordcloud.png", rel_dir);
        if let Err(error) = std::fs::write(data_dir.join(&rel), &png) {
            reply(ctx, &format!("❌ 保存失败：{error}"), quote).await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        match ctx
            .send_image(&rel, "wordcloud.png", "image/png", None, quote)
            .await
        {
            Ok(_) => ctx.log(
                "info",
                &format!(
                    "wordcloud {scope} {time_word}: {} texts, top {top}",
                    texts.len()
                ),
            ),
            Err(error) => {
                ctx.log("error", &format!("wordcloud send failed: {error}"));
                reply(ctx, &format!("❌ 发送失败：{error}"), quote).await;
            }
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }
    async fn on_service(
        &self,
        ctx: &PluginContext,
        service: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if service != "wordcloud.tokens" {
            return Err(ProtoError::new("unsupported", "unknown service"));
        }
        if method != "extract" {
            return Err(ProtoError::new("unsupported", "unknown method"));
        }
        let since = params.get("since").and_then(Value::as_i64).unwrap_or(0);
        let until = params
            .get("until")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| beijing().timestamp() + 1);
        let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(20000).clamp(1, 50000);
        let max_words = params
            .get("max_words")
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .clamp(5, 200) as usize;
        let mut corpus_params = json!({"since": since, "until": until, "limit": limit});
        if let Some(g) = params.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            corpus_params["group_id"] = json!(g);
        }
        if let Some(u) = params.get("user_id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            corpus_params["user_id"] = json!(u);
        }
        let corpus = ctx.text_corpus(corpus_params).await?;
        let texts: Vec<String> = corpus
            .get("texts")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        if texts.is_empty() {
            return Ok(json!({"words": [], "count": 0}));
        }
        let mut words = tokio::task::spawn_blocking(move || extract_word_counts(&texts))
            .await
            .map_err(|e| ProtoError::new("io", format!("tokenize task: {e}")))?;
        words.truncate(max_words);
        let pairs: Vec<Value> = words
            .iter()
            .map(|(w, c)| json!([w, c]))
            .collect();
        Ok(json!({"words": pairs, "count": pairs.len()}))
    }
}

fn main() {
    acumen_sdk::run(Wordcloud);
}
