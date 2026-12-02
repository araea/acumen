use crate::adapters::satori::{LockedWriter, api, forward};
use crate::event::Context;
use regex::Regex;
use simd_json::base::ValueAsScalar;
use std::sync::OnceLock;

pub static RE_IDX: OnceLock<Regex> = OnceLock::new();

/// 默认保留的模型关键字：中转站一次吐出近千个 id，其中绝大多数是历史快照、
/// 小参数量档位和语音/视频等与聊天无关的条目。这里只列当前仍值得用的旗舰对话
/// 与图像模型；关键字按不区分大小写的子串匹配，因此写到"系列"粒度即可。
///
/// 站点上新时改 `[oai] model_filter.keep` 即可，不必改代码。
pub const DEFAULT_MODEL_KEEP: &[&str] = &[
    // OpenAI
    "gpt-6",
    "gpt-5.6",
    "gpt-image-2.6",
    "gpt-image-2.5",
    // Anthropic（`claude-opus-5` 同时命中 5 与 5-5）
    "claude-opus-5",
    "claude-sonnet-5",
    "claude-fable-5",
    "claude-haiku-5",
    // Google
    "gemini-4",
    "gemini-3.8-flash",
    "gemini-3-pro-image",
    "gemini-3.1-flash-image",
    // xAI
    "grok-4.7",
    "grok-4.6",
    // 国内
    "deepseek-flash",
    "deepseek-v4.1",
    "deepseek-v4-pro",
    "kimi-k3",
    "qwen4-max",
    "qwen3.8-max",
    "glm-5.4",
    "glm-5.3",
    "minimax-m3.1",
    "mimo-v2.6",
    "step-5",
    "hy4",
    "doubao-seed-2-0-pro",
    "doubao-seedream-5-0",
];

/// 从前几版的默认保留清单。配置里原样留着其中一份的，说明号主没动过它：
/// 升级时换成 [`DEFAULT_MODEL_KEEP`]（见 `OaiConfig::migrate`），自己改过的不碰。
pub(crate) const RETIRED_MODEL_KEEP: &[&[&str]] = &[
    &[
        "gpt-6", "gpt-5.6", "gpt-image-2.5", "claude-opus-5", "claude-sonnet-5", "claude-fable-5",
        "claude-haiku-5", "gemini-4", "gemini-3.8-flash", "gemini-3-pro-image", "gemini-3.1-flash-image",
        "grok-4.7", "grok-4.6", "deepseek-v4.1", "deepseek-v4-pro", "kimi-k3", "qwen3.8-max", "glm-5.3",
        "minimax-m2.7", "mimo-v2.6", "doubao-seed-2-0-pro", "doubao-seedream-5-0",
    ],
    &[
    "gpt-5.6", "gpt-5.5", "gpt-image-2.5", "claude-opus-5", "claude-fable-5", "claude-sonnet-5",
    "claude-opus-4-8", "gemini-3.8-flash", "gemini-3.7-flash", "gemini-3.1-pro-preview",
    "gemini-3-pro-image", "gemini-3.1-flash-image", "grok-4.6", "grok-4.5", "deepseek-v4-pro",
    "deepseek-v4-flash", "kimi-k3", "kimi-k2.6", "qwen3.8-max", "glm-5.3", "minimax-m2.7",
    "mimo-v2.5", "doubao-seedream-5-0",
    ],
];

/// 默认剔除的模型关键字，优先于 `DEFAULT_MODEL_KEEP`。
/// 命中的多是同一模型的重复投影：带发布日期的快照、低算力/低分辨率档位，
/// 以及中转站自己加的 `-all` / `thinking-*` 之类的聚合别名。
pub const DEFAULT_MODEL_DROP: &[&str] = &[
    "-2025-",
    "-2026-",
    "-thinking-low",
    "-thinking-minimal",
    "-lite",
    "-512px",
    "-2k",
    "-4k",
    "-all",
    "-beta",
    "customtools",
    "highspeed",
    "lightning",
    "-image-preview",
    "-vision-exp",
    // 同一个模型的日期快照（`deepseek-v4.1-flash-0910`）
    "-flash-0",
    ":batch",
    "gpt-6-cyber",
];

pub(crate) const RETIRED_MODEL_DROP: &[&[&str]] = &[
    &[
        "-2025-", "-2026-", "-thinking-low", "-thinking-minimal", "thinking-*", "-lite", "-512px",
        "-2k", "-4k", "-all", "-beta", "customtools", "highspeed", "lightning", "-image-preview",
        "-vision-exp", "-flash-0",
    ],
];

/// 模型列表过滤规则。两份关键字都不区分大小写、按子串匹配。
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ModelFilterConfig {
    /// 保留：只留下命中任一关键字的模型。留空表示不筛选，接受站点返回的全部模型。
    pub keep: Vec<String>,
    /// 剔除：命中任一关键字的模型一律去掉，优先于 `keep`。
    pub drop: Vec<String>,
}

impl Default for ModelFilterConfig {
    fn default() -> Self {
        Self {
            keep: DEFAULT_MODEL_KEEP.iter().map(ToString::to_string).collect(),
            drop: DEFAULT_MODEL_DROP.iter().map(ToString::to_string).collect(),
        }
    }
}

impl ModelFilterConfig {
    /// 单个模型 id 是否留下。
    pub fn accepts(&self, model: &str) -> bool {
        let lower = model.to_lowercase();
        !self.drops(&lower)
            && (self.keep.iter().all(|kw| kw.trim().is_empty()) || Self::matches(&lower, &self.keep))
    }

    pub(super) fn drops(&self, lower: &str) -> bool {
        Self::matches(lower, &self.drop)
    }

    fn matches(lower: &str, list: &[String]) -> bool {
        list.iter().map(|kw| kw.trim()).any(|kw| !kw.is_empty() && lower.contains(&kw.to_lowercase()))
    }
}

/// async-openai 会在 API 基址后拼接 `/chat/completions`。管理员只填写服务裸域名时，
/// 自动补齐 OpenAI 兼容接口通用的 `/v1`，已有自定义路径则原样保留。
pub fn openai_api_base(configured: &str) -> String {
    let configured = configured.trim().trim_end_matches('/');
    let Ok(mut parsed) = url::Url::parse(configured) else {
        return configured.to_string();
    };
    if parsed.path().is_empty() || parsed.path() == "/" {
        parsed.set_path("/v1");
    }
    parsed.to_string().trim_end_matches('/').to_string()
}

/// 拆出模型尾部的 `:强度` 后缀。
///
/// 只在后缀确实是合法档位时才认它，避免把模型 id 里偶然出现的冒号（如
/// `foo:bar`）当成思考强度。返回 `(去掉后缀的模型, 强度)`。
pub fn split_thinking(model: &str) -> (String, Option<String>) {
    let trimmed = model.trim();
    match trimmed.rsplit_once(':') {
        Some((head, tail)) => match super::types::normalize_thinking(tail) {
            Some(level) => (head.trim().to_string(), Some(level)),
            None => (trimmed.to_string(), None),
        },
        None => (trimmed.to_string(), None),
    }
}

/// 拆出 `供应商/模型` 里的供应商前缀。
///
/// 只在第一个 `/` 两侧都非空时才认，裸模型 id 与以 `/` 结尾的写法都原样返回。
pub fn split_provider(model: &str) -> (Option<String>, String) {
    let trimmed = model.trim();
    match trimmed.split_once('/') {
        Some((provider, rest)) if !provider.is_empty() && !rest.is_empty() => {
            (Some(provider.to_string()), rest.to_string())
        }
        _ => (None, trimmed.to_string()),
    }
}

/// 词法归一一个路径：消掉 `.` 与 `..`，不碰文件系统。
///
/// `canonicalize` 要求目标真实存在，而工具经常要写一个还不存在的文件；这里只做
/// 字符串层面的归并，让日志与错误信息里的路径是人能读的那一份。
pub(crate) fn lexical_path(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                // 已经在根上就忽略，否则回退一层。
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        std::path::PathBuf::from(".")
    } else {
        out
    }
}

pub fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！' => '!',
            '＠' => '@',
            '＃' => '#',
            '＄' => '$',
            '％' => '%',
            '＊' => '*',
            '（' => '(',
            '）' => ')',
            '－' => '-',
            '＋' => '+',
            '：' => ':',
            '；' => ';',
            '“' | '”' => '"',
            '‘' | '’' => '\'',
            '，' => ',',
            '。' => '.',
            '？' => '?',
            '～' => '~',
            '＿' => '_',
            '＆' => '&',
            '／' => '/',
            '＝' => '=',
            '０' => '0',
            '１' => '1',
            '２' => '2',
            '３' => '3',
            '４' => '4',
            '５' => '5',
            '６' => '6',
            '７' => '7',
            '８' => '8',
            '９' => '9',
            _ => c,
        })
        .collect()
}

pub fn parse_indices(s: &str) -> Vec<usize> {
    let s = s.replace('，', ",");
    let re = RE_IDX.get_or_init(|| Regex::new(r"(\d+)(?:-(\d+))?").unwrap());
    let mut v = Vec::new();
    for c in re.captures_iter(&s) {
        if let Some(start) = c.get(1).and_then(|m| m.as_str().parse().ok()) {
            if let Some(end) = c.get(2).and_then(|m| m.as_str().parse().ok()) {
                v.extend(start..=end);
            } else {
                v.push(start);
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

pub fn filter_models(models: &[String], filter: &ModelFilterConfig) -> Vec<String> {
    models
        .iter()
        .filter(|m| filter.accepts(m))
        .cloned()
        .collect()
}

/// 模型 id 归属的厂商分组名，用于模型列表分区展示。
///
/// 分组不跟着过滤关键字走：关键字可由管理员随意增删，拿它当标题会拆出
/// 「Gpt-5.6 Series」这类碎片；厂商前缀稳定得多，也更接近用户的心智。
pub fn model_vendor(model: &str) -> &'static str {
    let lower = model.to_lowercase();
    const VENDORS: &[(&str, &str)] = &[
        ("gpt-", "OpenAI"),
        ("o1", "OpenAI"),
        ("o3", "OpenAI"),
        ("o4", "OpenAI"),
        ("chatgpt", "OpenAI"),
        ("claude", "Anthropic"),
        ("gemini", "Google"),
        ("grok", "xAI"),
        ("deepseek", "DeepSeek"),
        ("kimi", "Moonshot"),
        ("moonshot", "Moonshot"),
        ("qwen", "Qwen"),
        ("qwq", "Qwen"),
        ("glm", "智谱 GLM"),
        ("minimax", "MiniMax"),
        ("mimo", "MiMo"),
        ("doubao", "豆包"),
        ("hunyuan", "混元"),
        ("hy4", "混元"),
        ("step-", "阶跃星辰"),
        ("mj", "Midjourney"),
    ];
    VENDORS
        .iter()
        .find(|(prefix, _)| lower.starts_with(prefix))
        .map_or("其他", |(_, name)| *name)
}

pub fn escape_markdown_special(s: &str) -> String {
    match serde_json::to_string(s) {
        Ok(escaped) => {
            let trimmed = escaped.trim_matches('"');
            trimmed.replace("\\n", "\n").replace("\\t", "\t")
        }
        Err(_) => s.to_string(),
    }
}

/// 一条转发不该把视觉预算吃光。
const MAX_FORWARD_IMAGES: usize = 4;

/// 展开一条合并转发，按引用块并进提示词，顺带把转发里的图片交给视觉输入。
async fn append_forward(
    ctx: &Context,
    writer: &LockedWriter,
    source: forward::Source,
    label: &str,
    quote_text: &mut String,
    imgs: &mut Vec<String>,
) {
    let source = match api::channel_id(ctx) {
        Ok(channel) => source.in_channel(channel),
        Err(_) => source,
    };
    let view = forward::expand(ctx, writer, source).await;
    let body = view.transcript();
    if body.trim().is_empty() {
        return;
    }
    quote_text.push_str(label);
    quote_text.push('\n');
    for line in body.lines() {
        quote_text.push_str("> ");
        quote_text.push_str(line);
        quote_text.push('\n');
    }
    quote_text.push('\n');
    for url in view.images().into_iter().take(MAX_FORWARD_IMAGES) {
        if !imgs.contains(&url) {
            imgs.push(url);
        }
    }
}

pub async fn get_full_content(
    ctx: &Context,
    writer: &LockedWriter,
    trigger_name: Option<&str>,
) -> (String, Vec<String>, Vec<super::inbox::Attachment>) {
    use simd_json::derived::{
        ValueObjectAccess, ValueObjectAccessAsArray, ValueObjectAccessAsScalar,
    };

    let mut quote_text = String::new();
    let mut imgs = Vec::new();
    // 当前消息与被引用的消息里带的文件：智能体房间会把它们取回本机（见 [`super::inbox`]）。
    let mut files: Vec<super::inbox::Attachment> = Vec::new();

    let crate::event::EventType::Satori(event) = &ctx.event else { return (quote_text, imgs, files) };

    let Some(message_arr) = event.get_array("message") else { return (quote_text, imgs, files) };

    // 1. 处理引用消息
    if let Some(reply) = message_arr
        .iter()
        .find(|s| s.get_str("type") == Some("reply"))
        && let Some(data) = reply.get("data")
    {
        let id_str_opt: Option<String> = match data.get_str("id") {
            Some(s) => Some(s.to_string()),
            None => data.get_i64("id").map(|i| i.to_string()),
        };
        if let Some(id_str) = id_str_opt
            && let Ok(ret) = api::get_msg(ctx, writer.clone(), &id_str).await
        {
            let mut temp_text = String::new();
            // 这里 Message 结构体内部也是 Segment 列表
            for seg in &ret.message.0 {
                match seg.type_.as_str() {
                    "text" => {
                        if let Some(t) = seg.data.get("text").and_then(|v| v.as_str()) {
                            temp_text.push_str(t);
                        }
                    }
                    "image" => {
                        if let Some(u) = seg
                            .data
                            .get("url")
                            .or_else(|| seg.data.get("file"))
                            .and_then(|v| v.as_str())
                        {
                            imgs.push(u.to_string());
                        }
                    }
                    "video" => {
                        let url = seg
                            .data
                            .get("url")
                            .or(seg.data.get("file"))
                            .and_then(|v| v.as_str());
                        if let Some(u) = url {
                            imgs.push(u.to_string());
                        }
                    }
                    "file" => {
                        if let Some(url) = seg.data.get("url").and_then(|v| v.as_str()) {
                            files.push(super::inbox::Attachment {
                                name: seg.data.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                                url: url.to_string(),
                                size: seg
                                    .data
                                    .get("file_size")
                                    .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())),
                            });
                        }
                    }
                    _ => {}
                }
            }

            let trimmed = temp_text.trim();
            if !trimmed.is_empty() {
                for line in trimmed.lines() {
                    quote_text.push_str("> ");
                    quote_text.push_str(line);
                    quote_text.push('\n');
                }
                quote_text.push('\n');
            }

            // 引用一条合并转发时，正文本身是空的：不展开等于什么都没引用。
            if let Some(source) = forward::source_of(&ret.message, Some(ret.message_id)) {
                append_forward(ctx, writer, source, "引用的合并转发：", &mut quote_text, &mut imgs)
                    .await;
            }
        }
    }

    // 2. 当前消息自带的合并转发同样要展开，否则只剩一个占位符。
    if let Some(source) = message_arr
        .iter()
        .find(|seg| seg.get_str("type") == Some("forward"))
        .and_then(|seg| seg.get("data"))
        .and_then(|data| data.get_str("id"))
        .map(|id| forward::Source::new(Some(id.to_string()), Some(crate::event::MessageEvent(event).message_id().to_string())))
    {
        append_forward(
            ctx,
            writer,
            source,
            "本条消息里的合并转发：",
            &mut quote_text,
            &mut imgs,
        )
        .await;
    }

    // 3. 提取当前消息内容
    let mut found_trigger = false;

    for seg in message_arr {
        let type_ = seg.get_str("type").unwrap_or("");
        let data = seg.get("data");

        if type_ == "image" {
            if let Some(u) = data.and_then(|d| d.get_str("url").or_else(|| d.get_str("file"))) {
                imgs.push(u.to_string());
            }
        } else if type_ == "video" {
            if let Some(d) = data {
                let url = d.get_str("url").or(d.get_str("file"));
                if let Some(u) = url {
                    imgs.push(u.to_string());
                }
            }
        } else if type_ == "file" {
            if let Some(d) = data
                && let Some(url) = d.get_str("url")
            {
                files.push(super::inbox::Attachment {
                    name: d.get_str("name").unwrap_or("").to_string(),
                    url: url.to_string(),
                    size: d
                        .get_u64("file_size")
                        .or_else(|| d.get_str("file_size").and_then(|v| v.parse().ok())),
                });
            }
        } else if type_ == "text" {
            if let Some(name) = trigger_name
                && !found_trigger
            {
                let text = data.and_then(|d| d.get_str("text")).unwrap_or("");
                let norm_text = normalize(text).to_lowercase();
                let norm_name = normalize(name).to_lowercase();
                if norm_text.contains(&norm_name) {
                    found_trigger = true;
                }
            }
        } else if type_ == "at"
            && found_trigger
            && let Some(d) = data
        {
            let qq = d
                .get_str("qq")
                .map(ToString::to_string)
                .or_else(|| d.get_i64("qq").map(|i| i.to_string()))
                .or_else(|| d.get_u64("qq").map(|i| i.to_string()));

            if let Some(id) = qq
                && id != "all"
            {
                imgs.push(format!("https://q.qlogo.cn/g?b=qq&nk={id}&s=640"));
            }
        }
    }

    (quote_text, imgs, files)
}

pub fn format_history(
    hist: &[super::types::ChatMessage],
    offset: usize,
    text_mode: bool,
) -> String {
    let re = Regex::new(r"!\[.*?\]\((data:image/[^\s\)]+)\)").unwrap();

    hist.iter()
        .enumerate()
        .map(|(i, m)| {
            let role_label = match m.role.as_str() {
                "user" => "用户",
                "assistant" => "助手",
                "system" => "系统",
                _ => "未知",
            };
            let time = chrono::DateTime::from_timestamp(m.timestamp, 0)
                .map(|dt| {
                    use chrono::TimeZone;
                    chrono::Local
                        .from_utc_datetime(&dt.naive_utc())
                        .format("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();

            let mut body = m.content.clone();
            if text_mode {
                body = re.replace_all(&body, "[图片]").to_string();
            }

            if !m.images.is_empty() {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                if text_mode {
                    let links = m
                        .images
                        .iter()
                        .map(|u| {
                            if u.starts_with("data:") {
                                "- [Base64 Image]".to_string()
                            } else {
                                format!("- [图片] {u}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                    body.push_str(&links);
                } else {
                    let imgs = m
                        .images
                        .iter()
                        .map(|u| format!("![image]({u})"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    body.push_str(&imgs);
                }
            }

            if body.trim().is_empty() {
                body = "(无内容)".to_string();
            }
            format!("**#{} {} {}**\n{}", offset + i + 1, role_label, time, body)
        })
        .collect::<Vec<_>>()
        .join("\n\n---\n\n")
}


pub fn format_export_txt(
    agent_name: &str,
    model: &str,
    scope: &str,
    hist: &[super::types::ChatMessage],
) -> String {
    let re = Regex::new(r"!\[.*?\]\((data:image/[^\s\)]+)\)").unwrap();
    let mut content = String::new();
    let separator = "─".repeat(40);
    let thin_sep = "┄".repeat(40);

    content.push_str(&format!("┏{}┓\n", "━".repeat(40)));
    content.push_str(&format!("┃  智能体: {agent_name:<32}┃\n"));
    content.push_str(&format!("┃  模  型: {model:<32}┃\n"));
    content.push_str(&format!("┃  类  型: {scope:<32}┃\n"));
    content.push_str(&format!(
        "┃  导  出: {:<32}┃\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
    ));
    content.push_str(&format!("┃  记录数: {:<32}┃\n", hist.len()));
    content.push_str(&format!("┗{}┛\n\n", "━".repeat(40)));

    for (i, m) in hist.iter().enumerate() {
        let time = chrono::DateTime::from_timestamp(m.timestamp, 0).map_or_else(|| "未知时间".to_string(), |t| {
                use chrono::TimeZone;
                chrono::Local
                    .from_utc_datetime(&t.naive_utc())
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            });

        let role_name = match m.role.as_str() {
            "user" => "用户",
            "assistant" => "助手",
            "system" => "系统",
            _ => &m.role,
        };

        content.push_str(&format!("【#{} {} | {}】\n", i + 1, role_name, time));
        content.push_str(&format!("{thin_sep}\n"));

        let clean_content = re.replace_all(&m.content, "[图片数据]");
        content.push_str(&clean_content);
        content.push('\n');

        if !m.images.is_empty() {
            content.push_str(&format!("\n附图 ({} 张):\n", m.images.len()));
            for (j, url) in m.images.iter().enumerate() {
                if url.starts_with("data:") {
                    content.push_str(&format!("   {}. [Base64 Image Data]\n", j + 1));
                } else {
                    content.push_str(&format!("   {}. {}\n", j + 1, url));
                }
            }
        }
        content.push_str(&format!("\n{separator}\n\n"));
    }
    content
}


pub(crate) fn format_elapsed(started: std::time::Instant) -> String {
    let seconds = started.elapsed().as_secs_f32();
    if seconds >= 60.0 {
        format!("{}分{:.0}秒", (seconds / 60.0) as u32, seconds % 60.0)
    } else {
        format!("{seconds:.1}秒")
    }
}

/// 超长文本的中间省略：两端各留一半，省略号落在中间。
///
/// 尾部截断会把 shell 命令的参数、URL 的路径这类关键信息整段吃掉，而它们恰恰
/// 是判断「这次工具调用做了什么」的依据。
pub(crate) fn truncate_middle(value: &str, max_chars: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max_chars || max_chars < 8 {
        return value.to_string();
    }
    let keep = max_chars - 1;
    let head = keep.div_ceil(2);
    let tail = keep - head;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(chars[chars.len() - tail..].iter());
    out
}

// ================= 第三方接口响应的通用处理（图片、视频、音乐、MJ 共用） =================

/// serde 的 `deserialize_with`：字段是 `null` 时按类型默认值取（接口常把空数组、空串写成 null）。
pub(crate) fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    use serde::Deserialize as _;
    Option::<T>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// 取 JSON 里的字符串或整数，统一成字符串（任务 ID 有的接口给数字、有的给字符串）。
pub(crate) fn scalar_string(value: Option<&serde_json::Value>) -> Option<String> {
    let value = value?;
    if let Some(text) = value.as_str() {
        Some(text.to_string())
    } else if let Some(number) = value.as_i64() {
        Some(number.to_string())
    } else {
        value.as_u64().map(|number| number.to_string())
    }
}

/// 响应体的开头一截（按字节截、容忍非 UTF-8），放进错误信息里让人看一眼对端说了什么。
pub(crate) fn excerpt(bytes: &[u8], limit: usize) -> String {
    String::from_utf8_lossy(&bytes[..bytes.len().min(limit)]).into_owned()
}

/// 空白折成单个空格，换行与连续空格不进卡片的单行说明。
pub(crate) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
