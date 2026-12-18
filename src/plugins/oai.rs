use crate::adapters::satori::LockedWriter;
use crate::event::Context;
use crate::plugins::{PluginConfig, PluginError, get_config_or_default, get_data_dir};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use simd_json::derived::{ValueObjectAccess, ValueObjectAccessAsArray, ValueObjectAccessAsScalar};

use std::collections::HashMap;
use std::sync::Arc;

pub(crate) mod catalog;
pub mod data;
pub mod images;
pub mod inbox;
pub mod remind;
pub(crate) mod lists;
pub(crate) mod llm;
pub(crate) mod media;
pub mod logic;
pub(crate) mod manual;
pub mod mj;
pub(crate) mod panel;
pub mod music;
pub(crate) mod native;
pub(crate) mod speech;
pub(crate) mod files;
pub mod parser;
pub(crate) mod agent;
pub(crate) mod chat;
pub mod render;
pub(crate) mod retry;
pub(crate) mod search;
pub(crate) mod setup;
pub mod types;
pub mod utils;
pub mod video;

use data::MANAGER;

const LOG_TARGET: &str = "Plugin/OAI";

/// 一个模型供应商的接入点与密钥。
///
/// 房间模型、判定模型写成 `供应商/模型` 时，就按这里的名字取接口；
/// 不带前缀的仍走 `oai` 自己那份默认接口（`oai <地址> <密钥>` 配的那个，多半是中转站）。
/// 名字是 [`catalog::KNOWN`] 里认得的那几家时，`api_base` 可以留空（取官方地址），
/// `api_key` 也可以留空改用环境变量（如 `DEEPSEEK_API_KEY`）。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub(crate) struct ProviderConfig {
    /// OpenAI 兼容接口基址，例如 `https://api.deepseek.com/v1`；认得的供应商可留空。
    pub api_base: String,
    /// 该供应商的 APIKEY。
    pub api_key: String,
    /// 这家供应商要用的模型（裸模型 id）。留空表示跟随接口拉回的那份；
    /// 写了就只认这几个——控制台的「供应商与模型」弹窗改的就是它，`/%` 也按它列。
    #[serde(default)]
    pub models: Vec<String>,
}

/// 图片、音乐、视频这三条独立模型调用走哪家：`[oai.media]`。
///
/// 只管模型手里的三件工具（`satori_draw` / `satori_music` / `satori_video`）；
/// 房间里的画图、写歌、拍片看房间模型自己的 `供应商/模型` 前缀。
/// 每项写 `[oai.providers]` 里的名字，或 `名字/模型` 把模型也钉死；留空走默认接口。
/// 解不出「有地址、有密钥」的那一类，对应的工具就不挂给模型（见 [`media::Slots`]）。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct MediaConfig {
    /// 画图（`satori_draw`）走哪家。
    pub image: String,
    /// 写歌（`satori_music`，Suno 那套接口）走哪家。
    pub music: String,
    /// 拍片（`satori_video`）走哪家。
    pub video: String,
}

/// 解析一次请求要用的接口地址与密钥。
///
/// - `provider` 为空：用默认接口（`oai` 数据配置，保持既有房间行为不变）；
/// - 指定名字：按 [`catalog::resolve`] 取（配置优先，认得的供应商补官方地址与环境变量里的密钥）；
/// - 指定 `apilio` 但没单独配置：回退到默认接口（它就是历史默认，避免重复填写）；
/// - 其他未知名字：返回 `None`，宁可报错也不悄悄打到别的站点。
///
/// 密钥可能是空的（认得的供应商还没填）：调用方据此回 [`catalog::missing_key_hint`]。
pub(crate) fn resolve_endpoint(
    providers: &HashMap<String, ProviderConfig>,
    default_base: &str,
    default_key: &str,
    provider: Option<&str>,
) -> Option<(String, String)> {
    let name = provider.map(str::trim).filter(|name| !name.is_empty());
    match name {
        None => Some((default_base.to_string(), default_key.to_string())),
        Some(name) => {
            if let Some(found) = catalog::resolve(providers, name) {
                return Some((found.base, found.key));
            }
            name.eq_ignore_ascii_case("apilio")
                .then(|| (default_base.to_string(), default_key.to_string()))
        }
    }
}

/// 模型写法 `供应商/模型` → (接口地址, 密钥, 模型 id)。别的插件借 oai 的模型配置时用：
/// 供应商没配（`[oai.providers]` 里没有，也不是默认接口），返回 `None`；oai 插件本身不必开着。
pub(crate) async fn model_endpoint(ctx: &Context, model: &str) -> Option<(String, String, String)> {
    let (provider, model_id) = utils::split_provider(model);
    let oai_config = get_config_or_default::<OaiConfig>(ctx);
    let manager = ensure_manager().await.ok()?;
    let (default_base, default_key) = {
        let stored = manager.config.read().await;
        (stored.api_base.clone(), stored.api_key.clone())
    };
    let (base, key) = resolve_endpoint(&oai_config.providers, &default_base, &default_key, provider.as_deref())?;
    Some((base, key, model_id))
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct OaiConfig {
    enabled: bool,
    /// 房间没指定模型（留空）时用哪个模型，`oai 用 <模型>` 改的就是它。
    /// 写 `供应商/模型` 时按 `[oai.providers]` 取接口；留空则用 oai 的默认模型。
    pub(crate) agent_default_model: String,
    /// 默认模型是 `deepseek-flash` 且房间没单独设思考强度时用哪一档；默认拉满 `max`。
    pub(crate) agent_default_thinking: String,
    /// 全量档的房间（管家大人，以及 `房间?全量` 打开的）只给号主与机器人管理员（`[ctl] admins`）用。
    /// 全量档能读写文件、跑命令、发消息、管群，权限比联网、无工具两档高得多；开了以后别人叫它
    /// 只回一句说明（同一人十分钟内只说一次），另两档不受影响。
    pub(crate) agent_owner_only: bool,
    /// 单次回复的总时间预算。
    request_timeout_seconds: u64,
    /// 单次模型请求静默多少秒算卡死（内置 agent 一次性拿完整回复，
    /// 没有中间事件可看，所以这是单次请求的上限）；卡住且还没动过工具时自动重来一次。
    /// 置 0 关闭。
    request_stall_seconds: u64,
    /// 短回复直接以文本发送而不渲染图片的字符上限；置 0 表示始终渲染图片。
    /// 一句话的答复走文本既快又便于复制。
    plain_text_max_chars: usize,
    /// 是否把回复排版成卡片图；关掉后一律发纯文本（渲染失败本来也退回纯文本）。
    image_enabled: bool,
    /// 出图倍率（1—4）。版心 520 CSS px，2 倍即 1040px 位图，最省体积又不糊。
    image_scale: f64,
    /// 在回复卡片页脚展示模型、耗时与工具调用轨迹。
    show_trace_footer: bool,
    /// 模型列表过滤：中转站返回的上千个 id 里只留下当下值得用的那些。
    /// 站点上新或下架时改这里即可，`/%` 会按新规则重新拉取。
    pub(crate) model_filter: utils::ModelFilterConfig,
    /// 走 `/v1/images/generations` 的图像模型关键字（不区分大小写、子串匹配）。
    /// 命中的房间把提示词交给专用图像接口，其余房间仍走聊天补全。
    pub(crate) image_models: Vec<String>,
    /// 走 Suno 文生歌的房间模型关键字（同样是不区分大小写的子串匹配）。
    pub(crate) music_models: Vec<String>,
    /// Suno 版本（提交时的 `mv` 字段）。站点接入更新的版本时改这里。
    pub(crate) music_version: String,
    /// 生成的歌怎么发进群：`file`（群文件）、`voice`（语音气泡）、`both`（先文件再语音）。
    pub(crate) music_send: String,
    /// 走 OpenAI 视频任务接口的房间模型关键字。
    pub(crate) video_models: Vec<String>,
    /// 没写 `--秒数` 时的默认时长。视频按秒计费，短一点更省。
    pub(crate) video_seconds: u32,
    /// 拍好的片子怎么发进群：`file`（群文件）、`video`（视频气泡）、`both`。
    pub(crate) video_send: String,
    /// 音乐、视频这类异步任务房间的等待上限；它们出成品常常要几分钟。
    pub(crate) media_timeout_seconds: u64,
    /// 可选供应商表：模型写 `供应商/模型` 时按名字取这里的接口与密钥。
    /// 不配也不影响既有房间——不带前缀的仍走 `oai` 默认接口。
    pub(crate) providers: HashMap<String, ProviderConfig>,
    /// 图片、音乐、视频这三条独立模型调用落在哪家；留空走默认接口。
    pub(crate) media: MediaConfig,
    /// 联网搜索：联网、全量两档房间的 `web_search` / `web_fetch`；`enabled` 是房间这边的总闸。
    /// 默认开启（填了 DeepSeek 官方密钥就优先走它的搜索与抓取），群聊搭话另有 `[ambient] search_enabled`，两者互不影响。
    pub(crate) search: search::SearchConfig,
    /// DeepSeek 官方接口的原生 Chatbot 能力：服务端联网工具、深度思考、内容安全、
    /// 会话标题与用户元信息。只对官方地址 + `deepseek-flash` 生效，见 [`native`]。
    pub(crate) deepseek: native::DeepSeekConfig,
    /// 群聊那一层：房间里能发的消息条数、能查几次资料、能画几张图，以及
    /// 哪些群允许管理动作。搭话有自己的一份节奏（见 `[ambient]`），这张表只管房间。
    pub(crate) chat: chat::ChatConfig,
}

impl OaiConfig {
    /// 运行时真正用的联网配置：`[oai.search]` 再加上从 `[oai.providers.deepseek]`
    /// 借来的官方搜索密钥（见 [`search::SearchConfig::adopt_deepseek`]）。
    /// 所有要联网的调用方都从这里取，别直接拿 `self.search`，否则 DeepSeek 后端不会出现在链上。
    pub(crate) fn search_config(&self) -> search::SearchConfig {
        self.search.clone().adopt_deepseek(&self.providers)
    }
}

impl Default for OaiConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            agent_default_model: "deepseek/deepseek-flash".to_string(),
            agent_default_thinking: types::DEFAULT_FLASH_THINKING.to_string(),
            agent_owner_only: false,
            request_timeout_seconds: 300,
            request_stall_seconds: 180,
            plain_text_max_chars: 120,
            image_enabled: true,
            image_scale: render::DEVICE_SCALE,
            show_trace_footer: true,
            model_filter: utils::ModelFilterConfig::default(),
            image_models: images::DEFAULT_IMAGE_MODELS
                .iter()
                .map(|keyword| (*keyword).to_string())
                .collect(),
            music_models: music::DEFAULT_MUSIC_MODELS
                .iter()
                .map(|keyword| (*keyword).to_string())
                .collect(),
            music_version: music::DEFAULT_VERSION.to_string(),
            music_send: "both".to_string(),
            video_models: video::DEFAULT_VIDEO_MODELS
                .iter()
                .map(|keyword| (*keyword).to_string())
                .collect(),
            video_seconds: 5,
            video_send: "both".to_string(),
            media_timeout_seconds: 900,
            // 映射表在默认配置里必须是空表：ctl 的形状校验把非空的默认表当成固定字段，
            // 摆一格 deepseek 进去，往后谁都加不了别的供应商。新用户靠控制台的建议名与
            // `oai deepseek 密钥` 一句话接入（见 `setup`）。
            providers: HashMap::new(),
            media: MediaConfig::default(),
            search: search::SearchConfig::default(),
            deepseek: native::DeepSeekConfig::default(),
            chat: chat::ChatConfig::default(),
        }
    }
}

impl OaiConfig {
    pub(crate) fn request_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.request_timeout_seconds.clamp(30, 1_800))
    }

    /// 单次模型请求静默多久算卡死；`None` 表示不看。
    pub(crate) fn request_stall(&self) -> Option<std::time::Duration> {
        (self.request_stall_seconds > 0)
            .then(|| std::time::Duration::from_secs(self.request_stall_seconds.max(20)))
    }

    /// 内置 agent 房间没写模型时用的默认模型；留空返回 `None`，由调用方退到
    /// oai config.json 里的 `default_model`。
    pub(crate) fn agent_default_model(&self) -> Option<&str> {
        let model = self.agent_default_model.trim();
        (!model.is_empty()).then_some(model)
    }

    /// `deepseek-flash` 房间没单独写思考强度时的默认档位；写错或留空回到 `max`。
    pub(crate) fn agent_default_thinking(&self) -> String {
        types::normalize_thinking(&self.agent_default_thinking)
            .unwrap_or_else(|| types::DEFAULT_FLASH_THINKING.to_string())
    }

    pub(crate) fn plain_text_max_chars(&self) -> usize {
        self.plain_text_max_chars
    }

    /// 是否出回复卡片图；关掉后一律发纯文本。
    pub(crate) fn image_enabled(&self) -> bool {
        self.image_enabled
    }

    /// 出图倍率，限制在 1—4 倍；非法值回到内置默认。
    pub(crate) fn image_scale(&self) -> f64 {
        if self.image_scale.is_finite() && (1.0..=4.0).contains(&self.image_scale) {
            self.image_scale
        } else {
            render::DEVICE_SCALE
        }
    }

    /// 音乐、视频这类异步任务的等待上限；太短会白等一场，太长又占着会话不放。
    pub(crate) fn media_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.media_timeout_seconds.clamp(60, 3_600))
    }

    /// 提交 Suno 时用的版本；留空回落到内置默认值。
    pub(crate) fn music_version(&self) -> String {
        let version = self.music_version.trim();
        if version.is_empty() {
            music::DEFAULT_VERSION.to_string()
        } else {
            version.to_string()
        }
    }

    pub(crate) fn music_send(&self) -> music::SendMode {
        music::SendMode::parse(&self.music_send)
    }

    /// 视频默认时长：只收 1..=30 秒，越界或为 0 时回到内置默认值。
    pub(crate) fn video_seconds(&self) -> u32 {
        match self.video_seconds {
            1..=30 => self.video_seconds,
            _ => 5,
        }
    }

    pub(crate) fn video_send(&self) -> crate::message::SendMode {
        crate::message::SendMode::parse(&self.video_send)
    }

    pub(crate) fn show_trace_footer(&self) -> bool {
        self.show_trace_footer
    }
}

impl PluginConfig for OaiConfig {
    const NAME: &'static str = "oai";

    /// 逐份更新仍是旧默认值的清单，不覆盖手写名单。
    fn migrate(table: &mut toml::Table) -> bool {
        fn refresh(table: &mut toml::Table, key: &str, old: &[&[&str]], new: &[&str]) -> bool {
            let Some(list) = table.get_mut(key).and_then(toml::Value::as_array_mut) else {
                return false;
            };
            if !old.iter().any(|old| {
                list.len() == old.len() && list.iter().zip(*old).all(|(a, b)| a.as_str() == Some(*b))
            }) {
                return false;
            }
            *list = new.iter().map(|entry| toml::Value::from(*entry)).collect();
            true
        }

        let mut changed = refresh(table, "image_models", &[&["gpt-image-2.5"]], images::DEFAULT_IMAGE_MODELS);
        if let Some(toml::Value::Table(filter)) = table.get_mut("model_filter") {
            changed |= refresh(filter, "keep", utils::RETIRED_MODEL_KEEP, utils::DEFAULT_MODEL_KEEP);
            changed |= refresh(filter, "drop", utils::RETIRED_MODEL_DROP, utils::DEFAULT_MODEL_DROP);
        }
        changed
    }
}

/// 确保模型接口配置（`data/oai/config.json`）已加载。
///
/// 房间插件与群聊搭话插件共用这一份配置，任一插件启动时都可以先把管理器建好；
/// 已经建好就原样返回。密钥与接口地址只存在这里，两边不会各存一份。
pub(crate) async fn ensure_manager() -> Result<Arc<data::Manager>, PluginError> {
    if let Some(mgr) = MANAGER.get() {
        return Ok(mgr.clone());
    }
    let dir = get_data_dir("oai").await?;
    let mgr = Arc::new(data::Manager::new(dir));
    let _ = MANAGER.set(mgr);
    Ok(MANAGER.get().expect("刚刚 set 过").clone())
}

pub fn init(ctx: Context) -> BoxFuture<'static, Result<(), PluginError>> {
    Box::pin(async move {
        let mgr = ensure_manager().await?;

        // 群聊能力层的数据（记忆、表情包库、群身份）挂在 `data/oai/chat/` 下。
        if let Some(dir) = mgr.path.parent()
            && let Err(error) = chat::attach(dir).await
        {
            warn!(target: LOG_TARGET, "群聊能力层的数据目录初始化失败：{error}");
        }

        // 尝试预加载模型列表
        let oai = get_config_or_default::<OaiConfig>(&ctx);
        tokio::spawn(async move {
            if let Err(e) = mgr.fetch_models(&oai.model_filter, &oai.providers).await {
                // 新装好、一家都没接的时候本来就拉不到，不算故障。
                if e.to_string().starts_with("还没配") {
                    info!(target: LOG_TARGET, "还没接模型供应商：发 `oai deepseek 密钥` 接上");
                    return;
                }
                warn!(target: LOG_TARGET, "初始化获取模型列表失败: {}", e);
            } else {
                info!(target: LOG_TARGET, "初始化获取模型列表成功");
            }
        });

        Ok(())
    })
}

/// 机器人连上时：登记这个连接，提醒与定时任务的循环靠它发消息（见 [`remind`]）。
pub fn on_connected(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        remind::connected(&ctx, &writer);
        Ok(Some(ctx))
    })
}

// 提取纯文本内容，自动忽略头部的 At 和 Reply 消息段
fn extract_clean_text(ctx: &Context) -> Option<String> {
    let crate::event::EventType::Satori(event) = &ctx.event else { return None };

    if event.get_str("post_type")? != "message" {
        return None;
    }

    let arr = event.get_array("message")?;
    let mut text_acc = String::new();
    let mut found_start = false;

    for seg in arr {
        let type_ = seg.get_str("type")?;

        if !found_start {
            // 跳过头部的 at 和 reply
            if type_ == "at" || type_ == "reply" {
                continue;
            }
            // 如果是文本，检查是否为空白
            if type_ == "text" {
                let data = seg.get("data")?;
                let t = data.get_str("text").unwrap_or("");
                let trimmed = t.trim_start();
                if trimmed.is_empty() {
                    continue;
                }
                // 找到有效文本起点
                found_start = true;
                text_acc.push_str(trimmed);
            } else {
                // 遇到非文本（如图片），视为内容开始，停止跳过
                found_start = true;
            }
        } else if type_ == "text" {
            let t = seg.get("data")?.get_str("text").unwrap_or("");
            text_acc.push_str(t);
        }
    }

    if text_acc.is_empty() {
        None
    } else {
        Some(text_acc)
    }
}

pub fn handle(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        // 确保 Manager 已初始化
        let Some(mgr) = MANAGER.get() else {
            error!(target: LOG_TARGET, "插件尚未初始化");
            return Ok(Some(ctx));
        };

        // 智能体代办的一条插件指令（见 oai::agent::command）：它要的是别的插件的功能，
        // 不是再开一间房。自己只是路过，别把「/点歌 晴天」当成对这个房间说的话。
        if ctx.agent_command {
            return Ok(Some(ctx));
        }

        // MJ 的放大交互只依赖被引用的机器人消息，不要求再次写房间名。
        // 因此必须先于普通文本/指令解析处理，也能兼容只发送数字的回复。
        if mj::try_handle_upscale_reply(&ctx, &writer, mgr).await {
            return Ok(None);
        }

        // 获取纯文本内容。没有文字的消息（纯图片、纯表情）不可能是指令，
        // 要留给随后的群聊搭话插件观察，事件继续往后传。
        let Some(raw_text) = extract_clean_text(&ctx) else { return Ok(Some(ctx)) };

        // 1. 全局指令解析
        if let Some(cmd) = parser::parse_global(&raw_text, &crate::command::get_prefixes(&ctx)) {
            logic::execute(cmd, String::new(), vec![], vec![], &ctx, &writer, mgr).await;
            return Ok(None); // 指令被消费，不再传递
        }

        // 2. 创建指令解析
        if let Some((name, desc, model, prompt)) = parser::parse_create(&raw_text) {
            logic::handle_create(&name, &desc, &model, &prompt, &ctx, &writer, mgr).await;
            return Ok(None);
        }

        // 3. 删除指令解析
        let agents = mgr.agent_names().await;
        if let Some(name) = parser::parse_delete_agent(&raw_text, &agents) {
            let cmd = parser::Command::new(&name, parser::Action::Delete);
            logic::execute(cmd, String::new(), vec![], vec![], &ctx, &writer, mgr).await;
            return Ok(None);
        }

        // 4. 智能体指令/对话解析
        if let Some(cmd) = parser::parse_agent_cmd(&raw_text, &agents) {
            if logic::owner_only_denied(&ctx, &writer, &cmd.agent, mgr).await {
                return Ok(None);
            }
            let (quote, imgs, files) = utils::get_full_content(&ctx, &writer, Some(&cmd.agent)).await;

            // 拼接提示词：引用 + 用户输入参数
            let mut prompt = if matches!(
                cmd.action,
                parser::Action::Chat | parser::Action::Regenerate
            ) {
                format!("{}{}", quote, cmd.args).trim().to_string()
            } else {
                cmd.args.clone()
            };
            // 号主的全量房间可以用持久收件箱；客人的全量房间在本轮临时目录取附件。
            // 联网/无工具档的原生接口改走官方 Files API（见 [`files`]）。
            if !files.is_empty()
                && matches!(cmd.action, parser::Action::Chat)
                && ctx.as_message().is_some_and(|event| {
                    crate::access::is_owner(&ctx, event.user_id(), event.is_manual_self())
                })
                && mgr
                    .config
                    .read()
                    .await
                    .agents
                    .iter()
                    .any(|a| a.name == cmd.agent && a.tools == types::Tools::Full)
            {
                prompt.push_str(&inbox::receive(&files).await);
            }
            // 文字 + 语音同发：把语音转写成文字一并给房间。纯语音消息没有正文，不进这里，
            // 由搭话那边的 `[语音]` 兜底转写（见 [`speech::transcribe_message`]）。
            if matches!(cmd.action, parser::Action::Chat)
                && let Some(heard) = speech::transcribe_message(&ctx, &get_config_or_default::<OaiConfig>(&ctx)).await
            {
                prompt.push_str(&format!("\n[语音：{heard}]"));
            }

            logic::execute(cmd, prompt, imgs, files, &ctx, &writer, mgr).await;
            return Ok(None);
        }

        // 不属于任何指令的普通群聊：事件继续向后传递，交给随后的搭话插件观察。
        Ok(Some(ctx))
    })
}

#[cfg(test)]
mod model_filter_tests {
    use super::*;

    #[test]
    fn migrate_defaults_without_overwriting_custom_rules() {
        let old_keep = utils::RETIRED_MODEL_KEEP[0];
        let mut table = toml::Table::new();
        let mut filters = toml::Table::new();
        filters.insert(
            "keep".into(),
            toml::Value::Array(old_keep.iter().map(|k| toml::Value::from(*k)).collect()),
        );
        filters.insert(
            "drop".into(),
            toml::Value::Array(vec!["my-custom-rule".into()]),
        );
        table.insert("model_filter".into(), toml::Value::Table(filters));
        assert!(OaiConfig::migrate(&mut table));
        assert!(!OaiConfig::migrate(&mut table));
        let filters: utils::ModelFilterConfig =
            table.remove("model_filter").unwrap().try_into().unwrap();
        assert_eq!(filters.keep, utils::DEFAULT_MODEL_KEEP);
        assert_eq!(filters.drop, ["my-custom-rule"]);
    }

    #[test]
    fn refreshed_catalog_accepts_available_models_but_not_batch_aliases() {
        let filter = utils::ModelFilterConfig::default();
        for id in [
            "openai/gpt-6.2-astra",
            "gpt-image-2.6-flare",
            "claude-fable-5-2",
            "google/gemini-4-neon",
            "deepseek-flash",
            "deepseek-v4.1-flash-1017",
            "qwen/qwen4-max",
            "z-ai/glm-5.4",
            "minimax-m3.1-flash",
        ] {
            assert!(filter.accepts(id), "{id}");
        }
        let batch = "openai/gpt-6.2-astra:batch".to_owned();
        assert!(!filter.accepts(&batch));
        assert!(data::chat_models_only(vec![batch], &filter).is_empty());
    }
}

