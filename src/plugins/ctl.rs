//! Unified plugin control. Registry-backed, typed, persisted before publication.
use crate::access::{DENIED, is_manager};
use crate::adapters::satori::{LockedWriter, send_msg};
use crate::command::{extract_text_arg, get_prefixes, match_word_command};
use crate::config::AppConfig;
use crate::event::Context;
use crate::message::Message;
use crate::plugins::{
    Plugin, PluginConfig, PluginError, get_config_or_default, get_plugins, needs_startup,
    pending_startup,
};

pub(crate) use crate::plugins::enabled;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use toml::Value;

pub mod card;

const LOG_TARGET: &str = "Plugin/Ctl";

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    enabled: bool,
    /// Global operators, not group administrators. Empty means console only.
    admins: Vec<String>,
    /// 允许内置智能体用 `acumen_plugins` 工具改插件开关与配置。关闭后它只能看，不能改。
    agent_control: bool,
    /// 号主以外的人（房间里的客人）提出时，智能体是否也可以动手改。默认开：这是部署者
    /// 的选择（「我相信大家」）；凭据、接口地址、管理员这几类入口无论谁问都不开放。
    guest_control: bool,
    /// 是否把用法、状态、配置与差异排版成卡片图；关掉或没有可用字体时退回纯文本。
    /// 短反馈（开关、设置、重置、报错）任何时候都走纯文本。
    image_enabled: bool,
    /// 卡片图渲染倍率（1.0—4.0）。3.0 在手机上放大也不糊
    image_scale: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            admins: vec![],
            agent_control: true,
            guest_control: true,
            image_enabled: true,
            image_scale: 3.0,
        }
    }
}
impl PluginConfig for Config {
    const NAME: &'static str = "ctl";
    const MISMATCH: &'static str = "admins 必须是用户 ID 字符串数组（如 [\"3373167460\"]），agent_control、guest_control、image_enabled 必须是布尔值，image_scale 必须是数字";
}

/// 把上下文换成维护者身份：本机控制台一向等同维护者，智能体的 `acumen_plugins` 工具走同一条
/// 身份，免得同一份命令在两处得到两种结果。谁能让智能体动手由工具自己把关（见
/// [`agent_may_change`]）；ctl 自己的保命规则（不能关掉 ctl、不能锁死管理入口）照旧生效。
pub(crate) fn maintainer(ctx: &Context) -> Context {
    let mut ctx = ctx.clone();
    ctx.bot = std::sync::Arc::new(crate::event::BotStatus {
        adapter: "console".to_string(),
        platform: "console".to_string(),
        login_user: ctx.bot.login_user.clone(),
    });
    ctx
}

/// 智能体能不能改配置：总开关，以及（对号主以外的人）客人开关。
pub(crate) fn agent_may_change(ctx: &Context, owner: bool) -> bool {
    let config = get_config_or_default::<Config>(ctx);
    config.agent_control && (owner || config.guest_control)
}

pub(crate) fn resolve(name: &str) -> Result<&'static Plugin, String> {
    let name = if name.eq_ignore_ascii_case("kanban_remind") || name == "排序单提醒" {
        "gles"
    } else {
        name
    };
    get_plugins()
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name) || p.display_name == name)
        .ok_or_else(|| format!("未找到插件「{name}」，请用 ctl list 查看名称"))
}
pub(crate) fn at<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(value);
    }
    path.split('.').try_fold(value, |v, key| match v {
        Value::Array(a) => a.get(key.parse::<usize>().ok()?),
        Value::Table(t) => t.get(key),
        _ => None,
    })
}
fn at_mut<'a>(value: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(value, |v, key| match v {
        Value::Array(a) => a.get_mut(key.parse::<usize>().ok()?),
        Value::Table(t) => t.get_mut(key),
        _ => None,
    })
}
pub(crate) fn sensitive(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "token",
        "secret",
        "password",
        "api_key",
        "apikey",
        "authorization",
        "credential",
        "cookie",
    ]
    .iter()
    .any(|s| key.contains(s))
}
pub(crate) fn redacted(value: &Value) -> Value {
    match value {
        Value::Table(t) => Value::Table(
            t.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        // 空的密钥照实给：「没设」与「设了但不给看」是两回事，界面要分得出来。
                        if sensitive(k) && v.as_str() != Some("") {
                            Value::String("<已隐藏>".into())
                        } else {
                            redacted(v)
                        },
                    )
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(redacted).collect()),
        v => v.clone(),
    }
}
fn display(value: &Value, path: &str) -> String {
    if sensitive(path) {
        return "<已隐藏>".into();
    }
    let value = redacted(value);
    if value.is_table() {
        toml::to_string_pretty(&value).unwrap_or_default()
    } else {
        value.to_string()
    }
}
fn parse(raw: &str, old: &Value) -> Result<Value, String> {
    if old.is_str() && !raw.starts_with(['"', '\'']) {
        return Ok(Value::String(raw.into()));
    }
    if old.is_bool() {
        match raw.to_ascii_lowercase().as_str() {
            "开" | "开启" | "true" | "on" | "1" => return Ok(Value::Boolean(true)),
            "关" | "关闭" | "false" | "off" | "0" => return Ok(Value::Boolean(false)),
            _ => {}
        }
    }
    let wrapper: Value = toml::from_str(&format!("value = {raw}")).map_err(|_| {
        "值格式错误；数组用 [1, 2]，表用 { key = \"值\" }，空字符串用 \"\"".to_string()
    })?;
    let table = wrapper.as_table().ok_or("值格式错误")?;
    if table.len() != 1 {
        return Err("一次只能修改一个配置项".into());
    }
    let mut value = table.get("value").ok_or("缺少值")?.clone();
    if old.is_float() && value.is_integer() {
        value = Value::Float(value.as_integer().unwrap() as f64);
    }
    Ok(value)
}
/// 把两层路径接起来，报错里要说清是哪个键。
fn under(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}
/// 对照默认值检查一次编辑的结果，只对「这一次」负责。
///
/// `before` 是编辑前的同一份配置，它本来就带着的出入一律放过——磁盘上的配置与注册表
/// 对不上是常态：手上的文件可能比二进制新（某个键改过名或被删掉，例如 `[webshot]`
/// `block_login_walls` 后来叫 `block_walled_sites`），也可能是手改过的（注册表要的键
/// 没写）。二进制读配置时本来就容忍这两种情况：缺的键按 serde 默认值补齐，不认识的键
/// 忽略，运行时与它们无关。旧写法把它们当成这一次写坏的值，于是「给黑名单加一个群」
/// 会被一句「未知配置键」拦下，而那个键在界面上删不掉也补不出来，只能停机手改配置。
/// 现在拦的只剩这次新造出来的错键与丢键：那才是管理员此刻写坏、也此刻能改回来的东西。
///
/// `before` 为 `None` 表示没有可比对的旧值（整段新写），此时两个方向都按严格处理。
///
/// `strict_types` 为假时只查键，不再对比标量类型。插件自己的反序列化可以比默认值宽松：
/// 例如欢迎词 `Template` 既收数组也收单个字符串；既然插件已经接受，就不能再拿默认值
/// 的数组形状把一次合法编辑挡回去。
fn shape(
    default: &Value,
    before: Option<&Value>,
    value: &Value,
    path: &str,
    strict_types: bool,
) -> Result<(), String> {
    match (default, value) {
        (Value::Table(d), Value::Table(v)) => {
            if !d.is_empty() {
                let old = before.and_then(Value::as_table);
                // 这次编辑之前，同一个表里有没有这个键。没有旧表可比（整段新写，或旧值
                // 根本不是表）时它一律为假，于是两个方向都按严格处理。
                let known = |key: &str| old.is_some_and(|t| t.contains_key(key));
                for (key, val) in v {
                    let child = under(path, key);
                    match d.get(key) {
                        Some(expected) => {
                            shape(expected, old.and_then(|t| t.get(key)), val, &child, strict_types)?;
                        }
                        // 注册表不认得的键，本来就躺在配置里的就放过：删不掉的东西拦人没道理。
                        None if known(key) => {}
                        None => return Err(format!("未知配置键：{child}")),
                    }
                }
                for key in d.keys() {
                    if !v.contains_key(key) && (old.is_none() || known(key)) {
                        return Err(format!("缺少配置键：{}", under(path, key)));
                    }
                }
            }
        }
        (Value::Array(d), Value::Array(v)) => {
            if let Some(first) = d.first() {
                let old = before.and_then(Value::as_array);
                for (index, val) in v.iter().enumerate() {
                    shape(
                        first,
                        old.and_then(|a| a.get(index)),
                        val,
                        &under(path, &index.to_string()),
                        strict_types,
                    )?;
                }
            }
        }
        (Value::Float(_), Value::Float(v)) if v.is_finite() => {}
        (Value::Boolean(_), Value::Boolean(_))
        | (Value::Integer(_), Value::Integer(_))
        | (Value::String(_), Value::String(_))
        | (Value::Datetime(_), Value::Datetime(_)) => {}
        _ if !strict_types => {}
        _ => {
            return Err(match path.is_empty() {
                true => format!("配置类型错误，需要 {}", default.type_str()),
                false => format!("{path} 类型错误，需要 {}", default.type_str()),
            });
        }
    }
    Ok(())
}
fn constraints(value: &Value, path: &str) -> Result<(), String> {
    if let Value::Table(t) = value {
        for (k, v) in t {
            constraints(
                v,
                &if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                },
            )?;
        }
    }
    let key = path.rsplit('.').next().unwrap_or(path);
    if key.contains("probability") && value.as_float().is_some_and(|n| !(0.0..=1.0).contains(&n)) {
        return Err(format!("{path} 应在 0 到 1 之间"));
    }
    if key == "image_scale" && value.as_float().is_some_and(|n| !(1.0..=4.0).contains(&n)) {
        return Err(format!("{path} 应在 1 到 4 之间"));
    }
    if (key == "time" || key.ends_with("_time"))
        && let Some(s) = value.as_str()
    {
        let parts: Vec<_> = s.split(':').map(str::parse::<u32>).collect();
        if !(2..=3).contains(&parts.len())
            || parts.iter().any(Result::is_err)
            || parts[0].as_ref().is_ok_and(|n| *n > 23)
            || parts[1..].iter().any(|p| p.as_ref().is_ok_and(|n| *n > 59))
        {
            return Err(format!("{path} 应为有效的 HH:MM 或 HH:MM:SS"));
        }
    }
    Ok(())
}
/// 只能取固定几个值的配置项。
///
/// `validate` 拿它拦下写错的值，避免用户把一个固定选项改成循环外的值。
pub(crate) fn options(plugin: &str, path: &str) -> &'static [&'static str] {
    match (plugin, path) {
        ("ai_news", "mode" | "realtime_mode") => &["selected", "all"],
        ("ai_news", "window") => &["24h", "7d"],
        ("ai_news", "category") => &["", "ai-models", "ai-products", "industry", "paper", "tip", "opinion"],
        ("markdown", "theme") => &["light", "dark"],
        ("bubble", "look.style") => &["soft", "pure", "sharp", "flat", "outline", "glass"],
        ("bubble", "look.tail") => &["right", "left", "none"],
        ("bubble", "look.theme") => &["jade", "indigo", "sky", "sakura", "sand", "ink", "mono", "auto"],
        ("bubble", "look.font") => &["sans", "serif", "hei", "fangsong", "mono"],
        ("bubble", "look.gradient") => &["off", "theme", "vivid"],
        ("bubble", "look.avatar") => &["none", "initial", "photo"],
        ("bubble", "image.format") => &["auto", "png", "jpeg"],
        ("video_parse", "send") => &["bubble", "file", "both"],
        ("video_parse", "platforms") => crate::plugins::video_parse::Platform::IDS,
        ("oai", "music_send") => &["voice", "file", "both"],
        ("oai", "video_send") => &["bubble", "file", "both"],
        ("welcome", "verify.action") => &["kick", "mute", "none"],
        ("welcome", "verify.mode") => &["any", "answer", "code", "math"],
        ("welcome", path) if path.starts_with("groups.") && path.ends_with(".verify_mode") => {
            &["any", "answer", "code", "math"]
        }
        ("autoreply" | "lurker" | "keyword_guard", "managers") => &["staff", "admin"],
        ("keyword_guard", "default_action") => &["alert", "recall", "mute", "recall_mute"],
        ("lurker", "warn.mode") => &["mention", "digest", "private", "mention_private", "digest_private"],
        ("repeater", "delay.mode") => &["off", "fixed", "random"],
        ("ambient", "peak.mode") => &["normal", "swap", "sleep", "pause"],
        ("ambient", "thinking" | "help_thinking") => &["off", "minimal", "low", "medium", "high"],
        ("ai_news", "card_theme") => &[
            "auto", "light", "dark", "day", "night", "白天", "日间", "夜晚", "夜间",
        ],
        _ => &[],
    }
}

/// 校验一次编辑的结果。`before` 是编辑前的同一份配置，见 [`shape`]。
pub(crate) fn validate(p: &Plugin, before: Option<&Value>, value: &Value) -> Result<(), String> {
    let mut expected = (p.default_config)();
    if p.name == "wordcloud" {
        for key in ["font_path", "font_family"] {
            if value.get(key).is_some() {
                expected
                    .as_table_mut()
                    .unwrap()
                    .insert(key.into(), Value::String(String::new()));
            }
        }
    }
    // 类型以插件自己的反序列化为准：它收得下的写法就合法（如单条字符串的欢迎词）。
    // 只有它拒收时才退回按默认值报出具体是哪一格、该是什么类型。
    match (p.validate_config)(value) {
        Ok(()) => shape(&expected, before, value, "", false)?,
        Err(message) => {
            shape(&expected, before, value, "", true)?;
            return Err(message);
        }
    }
    constraints(value, "")?;
    for key in ["mode", "realtime_mode", "card_theme"] {
        let allowed = options(p.name, key);
        if !allowed.is_empty()
            && value
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !allowed.contains(&s))
        {
            return Err(format!("{key} 只能是 {}", allowed.join("、")));
        }
    }
    Ok(())
}

/// 把当前已启用、却还没跑过初始化的插件补启动，让 ctl 的开关不必等重启。
///
/// 返回初始化失败的插件名，交由反馈文本提示「待重启」。
async fn activate_pending(ctx: &Context) -> Vec<&'static str> {
    let pending: Vec<&'static str> = {
        let cfg = ctx.config.read().unwrap();
        get_plugins()
            .iter()
            .filter(|p| enabled(&cfg, p.name) && pending_startup(p.name))
            .map(|p| p.name)
            .collect()
    };
    let mut failed = Vec::new();
    for name in pending {
        if let Err(error) = crate::plugins::start(ctx, name).await {
            warn!(target: LOG_TARGET, "插件 [{}] 运行时初始化失败，维持待重启：{}", name, error);
            failed.push(name);
        }
    }
    failed
}

/// Shared transaction for ctl edits. No in-memory changes on save failure.
pub async fn change<F>(ctx: &Context, edit: F) -> Result<String, String>
where
    F: FnOnce(&mut AppConfig) -> Result<String, String>,
{
    let _lock = ctx.config_save_lock.lock().await;
    // Recheck after acquiring the lock: another command may have revoked this operator.
    if !is_manager(ctx) {
        return Err(DENIED.into());
    }
    let before = ctx.config.read().unwrap().clone();
    let mut next = before.clone();
    let result = edit(&mut next)?;
    for p in get_plugins() {
        let (old, new) = (before.plugins.get(p.name), next.plugins.get(p.name));
        if new != old {
            validate(p, old, new.ok_or("缺少插件配置")?)?;
        }
    }
    let shift_on = |config: &AppConfig| {
        config
            .plugins
            .get("gles")
            .and_then(|table| table.get("shift_report_enabled"))
            .and_then(Value::as_bool)
            == Some(true)
    };
    if shift_on(&next)
        && (!shift_on(&before) || (enabled(&next, "gles") && !enabled(&before, "gles")))
    {
        super::gles::shift_report::require_authorized().await?;
    }
    if !enabled(&next, "ctl") {
        return Err("为保留管理入口，ctl 不能通过聊天停用；需要时请停机编辑配置".into());
    }
    let console = ctx.bot.adapter == "console" && ctx.bot.platform == "console";
    // 号主的权限不靠名单（见 [`is_owner`]），怎么改 admins 都锁不住他自己。
    let owner = ctx
        .as_message()
        .is_some_and(|msg| msg.user_id() == ctx.bot.self_id() && msg.is_manual_self());
    if !console && !owner && let Some(msg) = ctx.as_message() {
        let retained = next
            .plugins
            .get("ctl")
            .and_then(|v| v.get("admins"))
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(msg.user_id())));
        if !retained {
            return Err("不能移除自己的管理权限；请先交由另一位管理员操作或停机编辑配置".into());
        }
    }
    next.save(&ctx.config_path).await.map_err(|e| {
        error!(target: LOG_TARGET, "保存失败: {}", e);
        "保存失败，内存配置未改变；请检查磁盘权限及空间".to_string()
    })?;
    *ctx.config.write().unwrap() = next;
    // 释放保存锁后再补启动：初始化可能较慢，不必占着配置写锁。
    drop(_lock);
    let failed = activate_pending(ctx).await;
    if failed.is_empty() {
        return Ok(result);
    }
    Ok(format!(
        "{result}\n{} 初始化失败，维持待重启；将在下次启动时重试。",
        failed.join("、")
    ))
}
pub async fn set_value(
    ctx: &Context,
    plugin: &str,
    path: &str,
    value: Value,
) -> Result<String, String> {
    let p = resolve(plugin)?;
    change(ctx, |cfg| {
        let v = cfg.plugins.get_mut(p.name).ok_or("插件配置不存在")?;
        if p.name == "wordcloud" && ["font_path", "font_family"].contains(&path) {
            v.as_table_mut()
                .ok_or("配置不是表")?
                .insert(path.into(), value);
        } else {
            let slot = at_mut(v, path).ok_or("配置路径不存在；可用 ctl show 查看完整配置")?;
            *slot = as_written(slot, value);
        }
        Ok(format!("已保存 {}.{}。{}", p.name, path, effect(p.name)))
    })
    .await
}
/// 往一张「键由人定」的表里加一项或补一个字段（控制台的每群覆盖、供应商这类）。
///
/// 父表必须已经存在，末段键必须还没有：改已有的值走 [`set_value`]。
/// 写完照常过 [`change`] 的整套校验，所以插件不认得的形状会被原样拒掉。
pub async fn insert_value(
    ctx: &Context,
    plugin: &str,
    path: &str,
    value: Value,
) -> Result<String, String> {
    let p = resolve(plugin)?;
    let (parent, key) = path.rsplit_once('.').ok_or("配置路径不完整")?;
    if key.is_empty() {
        return Err("名字不能为空".into());
    }
    change(ctx, |cfg| {
        let v = cfg.plugins.get_mut(p.name).ok_or("插件配置不存在")?;
        let table = at_mut(v, parent)
            .and_then(Value::as_table_mut)
            .ok_or("配置路径不存在；可用 ctl show 查看完整配置")?;
        if table.contains_key(key) {
            return Err(format!("{key} 已经有了"));
        }
        table.insert(key.into(), value);
        Ok(format!("已添加 {}.{}。{}", p.name, path, effect(p.name)))
    })
    .await
}
/// `/ctl scope`：看或改某个插件的群聊范围（`[channels]` 里的一段）。
///
/// 与网页上的「群聊范围」写的是同一处配置、同一套语义：白名单非空时只放行名单内的群，
/// 黑名单优先；`clear` 把两张名单都清掉，等于对这个插件的所有群生效。
/// 加进一张名单时会先从另一张里拿走同一个群——两边都写着的时候黑名单赢，留着只会让人
/// 以为「明明加了白名单却不生效」。这里改的是整张名单，与 `ctl set` 一样是覆盖而不是追加。
async fn scope(ctx: &Context, prefix: &str, rest: &str) -> Result<Output, String> {
    let (name, rest) = word(rest);
    if name.is_empty() {
        return Err(format!(
            "没写插件名\n用法：{prefix}ctl scope <插件> [white|black|clear] [群号…]\n例如 {prefix}ctl scope song white 123456"
        ));
    }
    let p = resolve(name)?;
    if !p.scoped {
        return Err(format!(
            "「{}」不参与群聊范围：它是框架或数据源插件，必须看到每条消息。",
            p.display_name
        ));
    }
    let (list, groups) = word(rest);
    let current = {
        let cfg = ctx.config.read().unwrap();
        cfg.channel(p.name).cloned().unwrap_or_default()
    };
    let show = |policy: &crate::plugins::ChannelConfig| {
        let say = |label: &str, ids: &[String]| {
            if ids.is_empty() {
                format!("{label}：空")
            } else {
                format!("{label}：{}", ids.join("、"))
            }
        };
        let summary = if policy.black.is_empty() && policy.white.is_empty() {
            "现在对所有群生效。".to_string()
        } else if !policy.white.is_empty() {
            format!("现在只在白名单里的 {} 个群生效，黑名单优先。", policy.white.len())
        } else {
            format!("现在除了黑名单里的 {} 个群，其余群都生效。", policy.black.len())
        };
        format!(
            "{}\n{}\n{}\n{}",
            say("白名单", &policy.white),
            say("黑名单", &policy.black),
            summary,
            effect(p.name)
        )
    };
    if list.is_empty() || ["show", "看", "查看"].contains(&list) {
        return Ok(Output::from(format!(
            "「{}」的群聊范围\n{}",
            p.display_name,
            show(&current)
        )));
    }
    let ids: Vec<String> = groups
        .split(|c: char| c.is_whitespace() || [',', '，', '、', ';', '；'].contains(&c))
        .map(|id| {
            crate::plugins::normalize_id(
                id.trim_matches(['[', ']', '"', '\'', '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}']),
            )
        })
        .filter(|id| !id.is_empty())
        .collect();
    let clear = ["clear", "清空", "不限", "all"].contains(&list);
    let white = ["white", "白", "白名单", "allow"].contains(&list);
    let black = ["black", "黑", "黑名单", "deny"].contains(&list);
    if !clear && !white && !black {
        return Err(format!(
            "不认识的名单「{list}」\n写 white（白名单）、black（黑名单）或 clear（不限）"
        ));
    }
    if !clear && ids.is_empty() {
        return Err(format!("没写群号\n例如 {prefix}ctl scope song white 123456"));
    }
    let mut next = current.clone();
    if clear {
        next = crate::plugins::ChannelConfig::default();
    } else if white {
        next.white = ids.clone();
        next.black.retain(|id| !ids.contains(id));
    } else {
        next.black = ids.clone();
        next.white.retain(|id| !ids.contains(id));
    }
    change(ctx, |cfg| {
        if next.white.is_empty() && next.black.is_empty() {
            cfg.channels.remove(p.name);
        } else {
            cfg.channels.insert(p.name.to_string(), next.clone());
        }
        Ok(String::new())
    })
    .await?;
    let saved = {
        let cfg = ctx.config.read().unwrap();
        cfg.channel(p.name).cloned().unwrap_or_default()
    };
    Ok(Output::from(format!(
        "已保存「{}」的群聊范围\n{}",
        p.display_name,
        show(&saved)
    )))
}

/// 从表里删掉一项。删完的形状同样要过校验：插件必需的键删不掉。
pub async fn remove_value(ctx: &Context, plugin: &str, path: &str) -> Result<String, String> {
    let p = resolve(plugin)?;
    let (parent, key) = path.rsplit_once('.').ok_or("配置路径不完整")?;
    change(ctx, |cfg| {
        let v = cfg.plugins.get_mut(p.name).ok_or("插件配置不存在")?;
        at_mut(v, parent)
            .and_then(Value::as_table_mut)
            .and_then(|table| table.remove(key))
            .ok_or("配置路径不存在；可能已经删掉了")?;
        Ok(format!("已删除 {}.{}。{}", p.name, path, effect(p.name)))
    })
    .await
}
/// 写进来的值按落点的现有类型收一下。
///
/// 目前只收一件事：整数落进小数位。网页的数字输入框分不出 `1` 与 `1.0`，
/// `JSON.stringify(3.0)` 就是 `"3"`，服务端只收到整数，而配置里的 `image_scale`、
/// `probability` 这类字段必须是小数——照原样写回去会被自己的类型检查判成错误，
/// 于是「把它改成 3」这种最正常的改法在网页上永远改不成。`ctl set` 的 `parse` 早就
/// 这么收了，这条路径当时漏了。
fn as_written(slot: &Value, value: Value) -> Value {
    match (slot, value) {
        (Value::Float(_), Value::Integer(number)) => Value::Float(number as f64),
        (_, value) => value,
    }
}
pub(crate) fn effect(name: &str) -> &'static str {
    let plugin = get_plugins().iter().find(|p| p.name == name);
    match plugin {
        Some(p) if p.on_connected.is_some() => {
            "开关立即生效，初始化无需重启；连接时安排的任务在下一次连接后补上。"
        }
        Some(p) if p.on_init.is_some() => "开关立即生效，初始化无需重启。",
        _ => "下一条消息生效。",
    }
}
fn usage(prefix: &str) -> String {
    format!(
        "插件控制 ctl（别名：插件、控制）\n\
{prefix}ctl list [on|off|关键词] — 状态列表\n\
{prefix}ctl on <插件…> / off <插件…> — 批量开关\n\
{prefix}ctl show <插件> [路径] — 当前值（敏感项隐藏）\n\
{prefix}ctl scope <插件> [white|black|clear] [群号…] — 这个插件在哪些群生效\n\
{prefix}ctl defaults <插件> [路径] — 默认值\n\
{prefix}ctl set <插件> <路径> <值> — 修改并保存\n\
{prefix}ctl reset <插件> [路径] --confirm — 恢复默认\n\
{prefix}ctl diff <插件> — 与默认值比较\n\
中文操作：列表、开启、关闭、查看、范围、默认、设置、重置、差异\n\
插件名支持英文及中文显示名；多个名称以空格或逗号分隔。\n\
例：{prefix}ctl on 帮助中心 echo\n\
例：{prefix}ctl scope repeater white 123456 234567\n\
例：{prefix}ctl set oai plain_text_max_chars 120\n\
配置查看与修改仅限 ctl.admins；控制台可管理。全局开关影响全部群与私聊。\n\
ctl 保留管理入口；修改它的 admins 请在私聊或控制台执行。\n\
带初始化的插件在启用时补跑初始化，随即生效；只有连接期排期要等下一次连接。"
    )
}
fn word(text: &str) -> (&str, &str) {
    let text = text.trim();
    text.find(char::is_whitespace)
        .map_or((text, ""), |i| (&text[..i], text[i..].trim_start()))
}
/// 一次控制操作的结果：纯文本必备，卡片图可选。
///
/// 只有「要被读、要被翻回去看」的四种输出带卡片（用法、状态、配置、差异）；
/// 开关、设置、重置的确认与全部报错都只有文本——它们是一句话反馈，
/// 出图既慢又刷屏，还挡住了复制粘贴。
pub(crate) struct Output {
    pub text: String,
    pub card: Option<card::Card>,
}
impl From<String> for Output {
    fn from(text: String) -> Self {
        Output { text, card: None }
    }
}
impl Output {
    fn carded(text: String, card: card::Card) -> Self {
        Output {
            text,
            card: Some(card),
        }
    }
}

/// ctl 自己的指令清单，取自注册表——用法文本、用法卡与 `/help ctl` 同源
fn own_commands() -> &'static [crate::plugins::Cmd] {
    get_plugins()
        .iter()
        .find(|p| p.name == "ctl")
        .map(|p| p.commands)
        .unwrap_or(&[])
}

pub(crate) async fn execute(ctx: &Context, input: &str) -> Result<Output, String> {
    let (action, rest) = word(input);
    let prefix = get_prefixes(ctx).first().cloned().unwrap_or_default();
    if ["", "help", "帮助"].contains(&action) {
        return Ok(Output::carded(
            usage(&prefix),
            card::usage(&prefix, own_commands()),
        ));
    }
    if ["list", "ls", "status", "列表", "状态"].contains(&action) {
        let rows: Vec<card::Status> = {
            let cfg = ctx.config.read().unwrap();
            get_plugins()
                .iter()
                .filter(|p| match rest {
                    "on" | "开启" => enabled(&cfg, p.name),
                    "off" | "关闭" => !enabled(&cfg, p.name),
                    key => {
                        p.name.contains(&key.to_ascii_lowercase()) || p.display_name.contains(key)
                    }
                })
                .map(|p| card::Status {
                    name: p.name,
                    display: p.display_name,
                    on: enabled(&cfg, p.name),
                    pending: enabled(&cfg, p.name) && pending_startup(p.name),
                })
                .collect()
        };
        let text = format!(
            "插件状态（全局配置）\n{}\n操作帮助：{prefix}ctl",
            if rows.is_empty() {
                "无匹配插件".into()
            } else {
                rows.iter()
                    .map(|r| {
                        format!(
                            "{} {}（{}）{}",
                            if r.on { "开" } else { "关" },
                            r.name,
                            r.display,
                            if r.pending { " · 待重启" } else { "" }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        );
        return Ok(Output::carded(text, card::list(&prefix, rest, &rows)));
    }
    if !is_manager(ctx) {
        return Err(DENIED.into());
    }
    if ["on", "off", "开启", "关闭", "启用", "禁用"].contains(&action) {
        let names: Vec<_> = rest
            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
            .filter(|s| !s.is_empty())
            .map(resolve)
            .collect::<Result<_, _>>()?;
        if names.is_empty() {
            return Err(format!("没写插件名\n例如 {prefix}ctl on help echo"));
        }
        let on = ["on", "开启", "启用"].contains(&action);
        let text = change(ctx, |cfg| {
            for p in &names {
                *cfg.plugins
                    .get_mut(p.name)
                    .and_then(|v| at_mut(v, "enabled"))
                    .ok_or("缺少 enabled 配置")? = Value::Boolean(on);
            }
            Ok(format!(
                "已全部{}并保存：{}",
                if on { "启用" } else { "停用" },
                names.iter().map(|p| p.name).collect::<Vec<_>>().join("、")
            ))
        })
        .await?;
        // 关掉是即时的；打开时如果有带初始化的插件，init 已在 change 里补跑。
        let tail = if on {
            names
                .iter()
                .find(|p| needs_startup(p.name))
                .map_or("下一条消息生效。", |p| effect(p.name))
        } else {
            "下一条消息立即生效。"
        };
        return Ok(Output::from(format!("{text}{tail}")));
    }
    if ["scope", "范围", "名单"].contains(&action) {
        return scope(ctx, &prefix, rest).await;
    }
    let (name, rest) = word(rest);
    let p = resolve(name)?;
    let (path, tail) = word(rest);
    match action {
        "show" | "get" | "查看" | "defaults" | "默认" => {
            if !tail.is_empty() {
                return Err(format!("用法：{prefix}ctl show/defaults <插件> [路径]"));
            }
            let defaults = (p.default_config)();
            let cfg = ctx.config.read().unwrap();
            let source = if ["defaults", "默认"].contains(&action) {
                &defaults
            } else {
                cfg.plugins.get(p.name).ok_or("配置不存在")?
            };
            let value = at(source, path).ok_or("配置路径不存在；省略路径可查看完整配置")?;
            let body = display(value, path);
            let is_defaults = ["defaults", "默认"].contains(&action);
            let text = format!("{}.{}\n{}\n{}", p.name, path, body, effect(p.name));
            Ok(Output::carded(
                text,
                card::config(&prefix, p.name, path, is_defaults, &body, effect(p.name)),
            ))
        }
        "diff" | "差异" => {
            if !rest.is_empty() {
                return Err(format!("用法：{prefix}ctl diff <插件>"));
            }
            let cfg = ctx.config.read().unwrap();
            let current = cfg.plugins.get(p.name).ok_or("配置不存在")?;
            let defaults = (p.default_config)();
            let mut lines = Vec::new();
            differences(&defaults, current, "", &mut lines);
            let text = if lines.is_empty() {
                "配置与默认值一致".to_string()
            } else {
                lines.join("\n")
            };
            Ok(Output::carded(text, card::diff(&prefix, p.name, &lines)))
        }
        "set" | "设置" => {
            if path.is_empty() || tail.is_empty() {
                return Err(format!("用法：{prefix}ctl set <插件> <路径> <值>"));
            }
            if (sensitive(path)
                || (p.name == "ctl" && (path == "admins" || path.starts_with("admins."))))
                && ctx.as_message().is_some_and(|m| m.group_id().is_some())
            {
                return Err("此项请在私聊或本机控制台修改".into());
            }
            let old = {
                let cfg = ctx.config.read().unwrap();
                at(cfg.plugins.get(p.name).ok_or("配置不存在")?, path)
                    .cloned()
                    .or_else(|| {
                        (p.name == "wordcloud" && ["font_path", "font_family"].contains(&path))
                            .then(|| Value::String(String::new()))
                    })
                    .ok_or("配置路径不存在")?
            };
            set_value(ctx, p.name, path, parse(tail, &old)?)
                .await
                .map(Output::from)
        }
        "reset" | "重置" => {
            let path = if path == "--confirm" && tail.is_empty() {
                ""
            } else if tail == "--confirm" {
                path
            } else {
                // 这不是失败，是「先把后果看一眼」——按表用 💡，不走 ❌。
                return Ok(Output::from(format!(
                    "💡 重置会覆盖现有值\n先看 {prefix}ctl defaults，确认后追加 --confirm"
                )));
            };
            let defaults = (p.default_config)();
            if path.is_empty() {
                change(ctx, |cfg| {
                    // Whole-plugin reset restores options while preserving operational access/state.
                    let old = cfg.plugins.get(p.name).ok_or("配置不存在")?;
                    let mut value = defaults;
                    value["enabled"] = old.get("enabled").cloned().ok_or("缺少 enabled")?;
                    if p.name == "ctl" {
                        value["admins"] = old.get("admins").cloned().ok_or("缺少 admins")?;
                    }
                    cfg.plugins.insert(p.name.into(), value);
                    Ok(format!(
                        "已恢复 {} 的默认参数，保留开关及控制管理员。{}",
                        p.name,
                        effect(p.name)
                    ))
                })
                .await
                .map(Output::from)
            } else {
                set_value(
                    ctx,
                    p.name,
                    path,
                    at(&defaults, path).cloned().ok_or("该路径没有默认值")?,
                )
                .await
                .map(Output::from)
            }
        }
        _ => Err(format!("未知操作「{action}」，发送 {prefix}ctl 查看用法")),
    }
}
pub(crate) fn differences(default: &Value, current: &Value, path: &str, out: &mut Vec<String>) {
    if default == current {
        return;
    }
    if let (Value::Table(d), Value::Table(c)) = (default, current) {
        for (key, value) in c {
            let path = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            if let Some(old) = d.get(key) {
                differences(old, value, &path, out);
            } else {
                out.push(format!("{path} = {}（额外项）", display(value, &path)));
            }
        }
    } else {
        out.push(format!(
            "{path}：{} → {}",
            display(default, path),
            display(current, path)
        ));
    }
}

/// 群里一句话开关搭话：`/搭话 开`、`/搭话 关`（指令词跟着 `[ambient] summon_command`）。
///
/// 搭话会主动在群里说话，默认关着；从前要打开它，得去配置或控制台里打开总开关、再手填
/// 群号——新装的机器人只接了一把 DeepSeek 密钥，这一步就成了门槛。现在在想要的群里说一句就行。
/// 放在这里而不是搭话插件里，是因为插件关着时收不到消息；这里永远在。
///
/// 打开要号主（会顺手打开总开关）；关掉本群号主、群主和管理员都可以——关是收手，谁管这个群谁说了算。
/// 返回 `None` 表示这句不是开关，照常往下走（`/搭话 帮我看看` 仍是叫它说话）。
async fn ambient_switch(ctx: &Context, writer: &LockedWriter) -> Option<String> {
    let msg = ctx.as_message()?;
    let ambient = get_config_or_default::<crate::plugins::ambient::AmbientConfig>(ctx);
    let command = ambient.summon_command.trim();
    let command = if command.is_empty() { "/搭话" } else { command };
    let rest = msg.text().trim().strip_prefix(command)?.trim();
    let on = match rest {
        "开" | "开启" | "打开" | "on" => true,
        "关" | "关闭" | "off" => false,
        _ => return None,
    };
    let Some(group) = msg.group_id().map(str::to_string) else {
        return Some(format!("在想让我搭话的群里发「{command} 开」就行"));
    };
    let manager = is_manager(ctx);
    if on && !manager {
        return Some("这个得号主来开".to_string());
    }
    if !on && !manager && !crate::access::is_group_staff(ctx, writer, &group).await {
        return Some("这个得号主或群管理来关".to_string());
    }
    let already = enabled(&ctx.config.read().unwrap(), "ambient") && ambient.groups.contains(&group);
    if on && already {
        let prefix = get_prefixes(ctx).first().cloned().unwrap_or_default();
        return Some(format!("这个群已经开着了；想让我话少点或多点，号主发「{prefix}ctl set ambient talk quiet」（或 lively）"));
    }
    if !on && !ambient.groups.contains(&group) {
        return Some("这个群本来就没开".to_string());
    }
    let target = group.clone();
    // 群管理关自己的群也要能落盘：权限上面已经核过，这里换成控制台身份去写。
    let writer = maintainer(ctx);
    let result = change(&writer, move |cfg| {
        if on {
            let table = cfg
                .plugins
                .entry("ambient".to_string())
                .or_insert_with(|| Value::Table(Default::default()))
                .as_table_mut()
                .ok_or("ambient 配置不是表")?;
            table.insert("enabled".into(), Value::Boolean(true));
            let groups = table
                .entry("groups")
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or("ambient.groups 不是列表")?;
            if !groups.iter().any(|g| g.as_str() == Some(target.as_str())) {
                groups.push(Value::String(target.clone()));
            }
        } else if let Some(groups) = cfg
            .plugins
            .get_mut("ambient")
            .and_then(|table| table.get_mut("groups"))
            .and_then(Value::as_array_mut)
        {
            groups.retain(|g| g.as_str() != Some(target.as_str()));
        }
        Ok(String::new())
    })
    .await;
    Some(match result {
        Ok(_) if on => {
            info!(target: LOG_TARGET, "群 {group} 打开了搭话");
            // 第一次打开：初始化还没跑过，就地补跑，不必重启。
            let late = if pending_startup("ambient") {
                match crate::plugins::start(ctx, "ambient").await {
                    Ok(()) => String::new(),
                    Err(error) => format!("（初始化没跑成：{error}；重启一次就好）"),
                }
            } else {
                String::new()
            };
            format!("好，这个群开了{late}。平时我大多看着，有意思的才接一句；叫我就发「{command} 说点什么」，不想要了发「{command} 关」")
        }
        Ok(_) => {
            info!(target: LOG_TARGET, "群 {group} 关掉了搭话");
            "好，这个群不搭话了".to_string()
        }
        Err(error) => format!("❌ {error}"),
    })
}

pub fn handle(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        if let Some(reply) = ambient_switch(&ctx, &writer).await {
            if let Some(msg) = ctx.as_message() {
                send_msg(&ctx, writer, msg.group_id(), Some(msg.user_id()), Message::new().text(reply)).await?;
            }
            return Ok(None);
        }
        let Some(matched) = ["ctl", "控制", "插件"]
            .iter()
            .find_map(|name| match_word_command(&ctx, name))
        else {
            return Ok(Some(ctx));
        };
        let Some(msg) = ctx.as_message() else {
            return Ok(Some(ctx));
        };
        let input = extract_text_arg(&matched.args);
        let config = get_config_or_default::<Config>(&ctx);
        let response = execute(&ctx, &input)
            .await
            // 失败就是失败：不铺垫「操作未完成」，直接把事实与出路摆出来。
            .unwrap_or_else(|e| Output::from(format!("❌ {e}")));

        let browser_path = ctx.browser_path();
        if config.image_enabled
            && let Some(card) = &response.card
        {
            match card
                .render(config.image_scale, browser_path.as_deref())
                .await
            {
                Ok(b64) => {
                    send_msg(
                        &ctx,
                        writer,
                        msg.group_id(),
                        Some(msg.user_id()),
                        Message::new()
                            .image_described(format!("base64://{b64}"), "控制卡片"),
                    )
                    .await?;
                    return Ok(None);
                }
                Err(e) => warn!(target: LOG_TARGET, "控制网页卡片出图失败，改发纯文本：{e}"),
            }
        }

        // Bound each message so a large array/config does not exceed adapter limits.
        let chars: Vec<char> = response.text.chars().collect();
        for part in chars.chunks(2800) {
            send_msg(
                &ctx,
                writer.clone(),
                msg.group_id(),
                Some(msg.user_id()),
                Message::new().text(part.iter().collect::<String>()),
            )
            .await?;
        }
        Ok(None)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn welcome_with_string_template() -> (&'static Plugin, Value) {
        let plugin = resolve("welcome").expect("welcome 插件应已注册");
        let mut config = (plugin.default_config)();
        config
            .get_mut("leave")
            .and_then(Value::as_table_mut)
            .expect("welcome.leave 应是表")
            .insert("kicked_text".into(), Value::String("{name} 被移出了群聊。".into()));
        (plugin, config)
    }

    #[test]
    fn a_template_written_as_one_string_can_be_edited() {
        let (plugin, before) = welcome_with_string_template();
        let mut after = before.clone();
        after
            .get_mut("leave")
            .and_then(Value::as_table_mut)
            .unwrap()
            .insert("enabled".into(), Value::Boolean(true));
        validate(plugin, Some(&before), &after)
            .expect("单条字符串的欢迎词是插件接受的写法，不能拿默认值的数组形状拦住");
    }

    #[test]
    fn a_notice_written_as_one_string_can_be_saved_as_variants() {
        let plugin = resolve("keyword_guard").expect("keyword_guard 插件应已注册");
        let before = (plugin.default_config)();
        assert!(before["notice"].is_str(), "默认的单句提示是字符串");
        let mut after = before.clone();
        after["notice"] = Value::Array(vec![Value::String("别发广告。".into())]);
        validate(plugin, Some(&before), &after)
            .expect("控制台把单句提示存成多说法数组，插件接受就应保存");
    }

    #[test]
    fn relaxed_types_do_not_let_unknown_keys_through() {
        let (plugin, before) = welcome_with_string_template();
        let mut after = before.clone();
        after
            .get_mut("leave")
            .and_then(Value::as_table_mut)
            .unwrap()
            .insert("bogus".into(), Value::Boolean(true));
        assert!(validate(plugin, Some(&before), &after).is_err());
    }
}
