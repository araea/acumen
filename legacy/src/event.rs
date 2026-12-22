#![allow(dead_code)]

use crate::config::AppConfig;
use crate::matcher::Matcher;
use crate::scheduler::Scheduler;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use simd_json::OwnedValue;
use simd_json::derived::{ValueObjectAccess, ValueObjectAccessAsArray, ValueObjectAccessAsScalar};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;

pub type Event = OwnedValue;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LoginUser {
    pub id: String,
    pub name: Option<String>,
    pub nick: Option<String>,
    pub avatar: Option<String>,
}

/// 登录账号的共享单元。
///
/// 实现端在连接期间可以用 `login-updated` 重新认定账号，而插件各处都按它判断「这条是不是
/// 自己发的」，所以账号不能是 `READY` 时定死的快照。`Clone` 共享同一把锁，读到的一直是当前值。
#[derive(Debug, Clone)]
pub struct SharedLogin(Arc<RwLock<Arc<LoginUser>>>);

impl SharedLogin {
    pub fn new(user: LoginUser) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(user))))
    }

    /// 取当前账号。返回 `Arc` 是为了让调用方在解锁之后继续用，避免读锁跨过 await。
    pub fn get(&self) -> Arc<LoginUser> {
        self.0.read().unwrap().clone()
    }

    pub fn set(&self, user: LoginUser) {
        *self.0.write().unwrap() = Arc::new(user);
    }
}

impl Default for SharedLogin {
    fn default() -> Self {
        Self::new(LoginUser::default())
    }
}

impl From<LoginUser> for SharedLogin {
    fn from(user: LoginUser) -> Self {
        Self::new(user)
    }
}

#[derive(Debug, Clone, Default)]
pub struct BotStatus {
    pub adapter: String,
    pub platform: String,
    pub login_user: SharedLogin,
}

impl BotStatus {
    /// 自己的账号 ID（Satori `login.user.id`），和事件里的 `user_id` 可以直接比较。
    pub fn self_id(&self) -> String {
        self.login_user.get().id.clone()
    }
}

/// 统一的上下文，包含事件数据、可变配置和任务调度器
/// 注意：event 字段直接持有 EventType，支持在插件链中移交所有权从而实现修改。
/// Context 实现了 Clone（因为 EventType 包含的 simd_json::OwnedValue 实现了 Clone），
/// 但在插件流水线中通常通过 Move 传递，避免了 Deep Copy。
///
/// 优化：`config_path` 与 `bot` 改为 Arc 共享，避免每事件克隆字符串与 BotStatus 内部多个 String。
#[derive(Clone)]
pub struct Context {
    pub event: EventType, // 直接持有，不再使用 Arc
    pub config: Arc<RwLock<AppConfig>>,
    pub config_save_lock: Arc<AsyncMutex<()>>,
    pub db: DatabaseConnection,
    pub scheduler: Arc<Scheduler>,
    pub matcher: Arc<Matcher>,
    pub config_path: Arc<str>,
    pub bot: Arc<BotStatus>,
    /// 这条事件是智能体替人按下的一条指令，群里并没有人真的发出它。
    ///
    /// 执行链（[`crate::plugins::run`]）照原样跑一遍：权限、冷却、额度、回执都
    /// 由各插件自己按「谁发的、在哪个群」判断——事件里带的是提要求那个人的号，
    /// 所以管理指令仍然只对群主管理员生效。标上这一位是为了让会自己接话的插件
    /// （`oai` / `ambient`）认出「这不是新的一条聊天消息」，别把代办变成一轮自问自答。
    pub agent_command: bool,
}

impl Context {
    /// 尝试将当前事件视为规范化后的 Satori 消息事件
    pub fn as_message(&self) -> Option<MessageEvent<'_>> {
        if let EventType::Satori(event) = &self.event {
            let view = GeneralEventView(event);
            if view.post_type() == Some("message") {
                return Some(MessageEvent(event));
            }
        }
        None
    }

    /// 全局配置里的浏览器路径；`None` 表示自动查找。
    pub fn browser_path(&self) -> Option<String> {
        self.config.read().unwrap().browser()
    }

    /// 这个群是否通过全局黑白名单。收到的事件、定时推送、资讯推送共用这一个口径
    /// （见 [`GlobalFilterConfig::allows`](crate::config::GlobalFilterConfig::allows)）。
    pub fn group_allowed(&self, group_id: &str) -> bool {
        self.config.read().unwrap().global_filter.allows(group_id)
    }

    /// 这个插件在这几个 ID 对应的会话里是否生效（`[channels]`，见
    /// [`AppConfig::channel_allows_any`]）。流水线里的插件由框架统一拦，
    /// 这个入口给在 `on_receive` 或后台任务里自己把关的插件用。
    pub fn scope_allows<'a>(&self, plugin: &str, ids: impl IntoIterator<Item = &'a str>) -> bool {
        self.config.read().unwrap().channel_allows_any(plugin, ids)
    }

    /// 私聊侧的范围判定：没有群号，不受白名单约束；黑名单可以点名频道或账号。
    pub fn scope_allows_direct(&self, plugin: &str, ids: &[&str]) -> bool {
        self.config
            .read()
            .unwrap()
            .channel_allows_direct(plugin, ids)
    }

    /// 获取规范化事件的 post_type
    pub fn post_type(&self) -> Option<&str> {
        if let EventType::Satori(event) = &self.event {
            GeneralEventView(event).post_type()
        } else {
            None
        }
    }

    /// 等待特定条件的用户输入 (交互式操作)
    pub async fn wait_input(
        &self,
        group_id: Option<&str>,
        user_id: Option<&str>,
        timeout: Duration,
    ) -> Option<Event> {
        self.matcher.wait(group_id, user_id, timeout).await
    }
}

// ================== 事件封装工具 ==================

/// 通用事件视图，用于快速访问基础字段
pub struct GeneralEventView<'a>(&'a Event);

impl<'a> GeneralEventView<'a> {
    /// 获取 post_type，返回的引用生命周期绑定到原始 Event ('a)
    pub fn post_type(&self) -> Option<&'a str> {
        self.0.get_str("post_type")
    }
}

/// 消息事件封装，提供便捷的强类型访问
pub struct MessageEvent<'a>(pub &'a Event);

impl<'a> MessageEvent<'a> {
    /// 群号（群消息才有）。与 Satori 一致，ID 一律是字符串。
    pub fn group_id(&self) -> Option<&'a str> {
        self.0.get_str("group_id").filter(|id| !id.is_empty())
    }

    /// 群名（事件顺手带的才有）。微信与 QQ 的群消息通常都带；私聊没有。
    pub fn group_name(&self) -> Option<&'a str> {
        self.0
            .get_str("group_name")
            .filter(|name| !name.trim().is_empty())
    }

    /// 发送者 ID。
    pub fn user_id(&self) -> &'a str {
        self.0.get_str("user_id").unwrap_or("")
    }

    /// 消息 ID。
    pub fn message_id(&self) -> &'a str {
        self.0.get_str("message_id").unwrap_or("")
    }

    /// 获取纯文本内容 (raw_message)
    pub fn text(&self) -> &'a str {
        self.0.get_str("raw_message").unwrap_or("")
    }

    /// 这条消息除了引用之外还带了点东西没有：文字、QQ 表情、图片、语音、卡片都算。
    ///
    /// `text()` 只认纯文字，而 QQ 的小黄脸（狗头之类）在消息里只有一个 `face` 段——
    /// 只发一个表情时正文是空的。拿 `text()` 判断「人说话了没有」会把这种回复当成没说话，
    /// 入群验证因此要认这一位。
    pub fn has_body(&self) -> bool {
        let Some(segments) = self.0.get_array("message") else {
            return !self.text().trim().is_empty();
        };
        segments
            .iter()
            .any(|segment| match segment.get_str("type").unwrap_or("") {
                // 引用本身不是说的话。
                "reply" => false,
                // 空白的文字段也不算（有的实现端会补一个换行或空格）。
                "text" => segment
                    .get("data")
                    .and_then(|data| data.get_str("text"))
                    .is_some_and(|text| !text.trim().is_empty()),
                _ => true,
            })
    }

    /// 这条消息 @ 了谁，以及有没有 @全体成员。
    pub fn mentions(&self) -> crate::message::Mentions {
        self.0
            .get("message")
            .map(crate::message::Mentions::of)
            .unwrap_or_default()
    }

    /// 是否为群消息
    pub fn is_group(&self) -> bool {
        self.0.get_str("message_type") == Some("group")
    }

    /// 获取发送者昵称
    pub fn sender_nickname(&self) -> Option<&'a str> {
        self.0.get("sender").and_then(|s| s.get_str("nickname"))
    }

    /// 获取发送者群名片 (如果为空则返回 None)
    pub fn sender_card(&self) -> Option<&'a str> {
        self.0
            .get("sender")
            .and_then(|s| s.get_str("card"))
            .filter(|s| !s.is_empty())
    }

    /// 获取发送者显示名称 (优先名片，其次昵称)
    pub fn sender_name(&self) -> &'a str {
        self.sender_card()
            .or_else(|| self.sender_nickname())
            .unwrap_or("Unknown")
    }

    /// 获取发送者角色 (owner, admin, member)
    pub fn sender_role(&self) -> Option<&'a str> {
        self.0.get("sender").and_then(|s| s.get_str("role"))
    }

    /// 频道 ID（Satori `channel.id`）。私聊里它是对方的会话，不是自己的号。
    pub fn channel_id(&self) -> &'a str {
        self.0.get_str("channel_id").unwrap_or("")
    }

    /// 是否为号主自己手发的消息（与机器人自己发出去的回声相对）。
    ///
    /// satori-qq 为 QQ 客户端手发的消息补发自发事件，satori-wx 给微信里手发的消息打
    /// 同样的标记。这类事件仍然允许进入插件流水线（便于机器人账号本人调用指令），但不能对其
    /// 执行 reaction API；satori-qq 使用的虚拟 `qq-client:*` 作者会让表情落错目标。
    pub fn is_manual_self(&self) -> bool {
        self.0.get_bool("manual_self").unwrap_or(false)
            || ["satori_qq", "satori_wx"].into_iter().any(|extension| {
                self.0
                    .get("_satori")
                    .and_then(|value| value.get(extension))
                    .and_then(|value| value.get("manual_self"))
                    .and_then(simd_json::prelude::ValueAsScalar::as_bool)
                    .unwrap_or(false)
            })
    }
}

// ================== 基础结构定义 ==================

/// 事件类型
#[derive(Debug, Clone)]
pub enum EventType {
    /// 来自 Satori 的规范化事件
    Satori(Event),
    /// 插件准备发送消息前的拦截事件
    BeforeSend(SendPacket),
    /// 系统初始化事件 (用于插件 on_init 生命周期)
    Init,
}

/// 发送前的最后一道闸：发送包过完 `BeforeSend` 之后、真正交给实现端之前再问一次。
///
/// 「条件发送」的插件（复读：接力断了就不再跟读）给发送包挂一个，适配器只认这个接口，
/// 不认具体是哪个插件。发出之后要补的记账由该插件的 `on_sent` 钩子做，用 [`as_any`]
/// 取回自己的具体类型。
///
/// [`as_any`]: SendGuard::as_any
pub trait SendGuard: std::fmt::Debug + Send + Sync + 'static {
    /// 此刻这条消息还该不该发
    fn is_current(&self) -> bool;
    /// 交给实现端一并判断的时效条件：排队期间群里又说了话，同样不落地
    fn freshness(&self) -> Option<crate::adapters::satori::Freshness>;
    /// 取回具体类型
    fn as_any(&self) -> &dyn std::any::Any;
}

/// 发送包结构，用于在 BeforeSend 中传递
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SendPacket {
    pub action: String,
    /// 条件发送的闸，见 [`SendGuard`]
    #[serde(skip)]
    pub guard: Option<Arc<dyn SendGuard>>,
    /// 可选的消息时效条件：群聊已经往前走了就干脆不发。见
    /// [`crate::adapters::satori::Freshness`]。
    #[serde(skip)]
    pub freshness: Option<crate::adapters::satori::Freshness>,
    pub params: OwnedValue,
    /// 原始触发事件（不参与序列化发送给 Bot）
    #[serde(skip)]
    pub original_event: Option<Event>,
    /// `message.create` 成功后由适配器写入实际消息 ID，供需要建立引用关系的
    /// 调用方读取。使用共享容器是因为发送包会经过多个插件并被克隆。
    #[serde(skip)]
    pub receipt_message_ids: Arc<Mutex<Vec<String>>>,
}

impl SendPacket {
    /// 目标群号
    pub fn group_id(&self) -> Option<&str> {
        self.params.get_str("group_id").filter(|id| !id.is_empty())
    }

    /// 目标用户（私聊）
    pub fn user_id(&self) -> Option<&str> {
        self.params.get_str("user_id").filter(|id| !id.is_empty())
    }

    /// 获取 message 字段的 Value
    pub fn message(&self) -> Option<&OwnedValue> {
        self.params.get("message")
    }

    /// 获取消息类型字符串，返回 Option，若不存在则返回 None
    pub fn message_type(&self) -> Option<&str> {
        self.params.get_str("message_type")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(event: OwnedValue) -> bool {
        MessageEvent(&event).has_body()
    }

    #[test]
    fn face_only_messages_still_count_as_saying_something() {
        use simd_json::json;
        // QQ 狗头：消息里只有一个表情段，正文 raw_message 是空的。
        assert!(body(
            json!({"post_type": "message", "raw_message": "", "message": [{"type": "face", "data": {"id": "14"}}]})
        ));
        assert!(body(
            json!({"post_type": "message", "raw_message": "", "message": [{"type": "image", "data": {"file": "a.png"}}]})
        ));
        assert!(body(
            json!({"post_type": "message", "raw_message": "在的", "message": [{"type": "text", "data": {"text": "在的"}}]})
        ));
        // 引用、空白文字不算说了话。
        assert!(!body(
            json!({"post_type": "message", "raw_message": "", "message": [{"type": "reply", "data": {"id": "1"}}]})
        ));
        assert!(!body(
            json!({"post_type": "message", "raw_message": " ", "message": [{"type": "text", "data": {"text": " "}}]})
        ));
        // 没有消息段时退回正文。
        assert!(body(json!({"post_type": "message", "raw_message": "你好"})));
        assert!(!body(json!({"post_type": "message", "raw_message": "  "})));
    }
}
