//! 控制台接口：插件配置仍统一走 `ctl` 的校验、串行化及原子保存。

use super::state::Console;

use crate::adapters::satori::Roster;
use crate::plugins::{Plugin, get_plugins, pending_startup};
use crate::storage::write_atomic_async;
use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use toml::Value as Toml;

pub(crate) fn routes(console: Arc<Console>) -> Router<Arc<Console>> {
    let router: Router<Arc<Console>> = Router::new()
        .route("/overview", get(overview))
        .route("/health", get(health))
        .route("/plugins", get(plugins))
        .route("/plugins/{name}", get(plugin_detail))
        .route("/plugins/{name}/enabled", post(set_enabled))
        .route("/plugins/{name}/config", post(set_config))
        .route("/plugins/{name}/config/insert", post(insert_config))
        .route("/plugins/{name}/config/remove", post(remove_config))
        .route("/plugins/{name}/reset", post(reset_config))
        .route("/plugins/{name}/test", post(test_plugin))
        // 本机图库：相册里选的配图从这里进来，页面再按缩略图取回。
        // 只有上传这一条放开 16 MB 的请求体上限，其余接口仍是默认的 2 MB。
        .route(
            "/plugins/{name}/asset",
            post(super::gallery::upload).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/plugins/{name}/asset/{file}", get(super::gallery::file))
        .route("/autoreply", get(autoreply))
        .route("/autoreply/rules", post(autoreply_save))
        .route("/autoreply/rules/{id}/delete", post(autoreply_delete))
        .route("/autoreply/restore", post(autoreply_restore))
        .route("/autoreply/test", post(autoreply_test))
        .route("/lurker", get(lurker))
        .route("/lurker/scan", post(lurker_scan))
        .route("/lurker/kick", post(lurker_kick))
        .route("/lurker/warn", post(lurker_warn))
        .route("/lurker/job", get(lurker_job))
        .route("/lurker/stop", post(lurker_stop))
        .route("/lurker/exempt", post(lurker_exempt))
        .route("/welcome/records", get(welcome_records))
        .route("/welcome/records/groups", get(welcome_record_groups))
        .route("/welcome/records/kick", post(welcome_record_kick))
        .route("/welcome/records/job", get(welcome_record_job))
        .route("/welcome/records/stop", post(welcome_record_stop))
        // 开播提醒：按群管理主播、查开播状态、试发，整份配置一次保存。
        .route("/live_remind", get(live_remind_panel))
        .route("/live_remind/save", post(live_remind_save))
        .route("/live_remind/check", post(live_remind_check))
        .route("/live_remind/test", post(live_remind_test))
        .route("/live_remind/test_phone", post(live_remind_test_phone))
        // GLES：收件人、筛选、报告时刻与卡片预览。整份配置一次保存，写入仍走 ctl。
        .route("/channel_info", get(async || Json(crate::plugins::channel_info::overview())))
        .route("/gles", get(gles_panel))
        .route("/gles/save", post(gles_save))
        .route("/gles/preview", post(gles_preview))
        .route("/gles/test", post(gles_test))
        .route("/gles/health", get(gles_health))
        .route("/gles/directory", get(gles_directory))
        .route("/gles/recent", get(gles_recent))
        .route("/gles/members", get(gles_members))
        .route("/gles/claim", post(gles_claim))
        .route("/gles/claims", get(gles_claims))
        .route("/gles/claim/cancel", post(gles_claim_cancel))
        // 智能对话的供应商与模型：弹窗里一次改完，写入仍走 ctl。
        .route("/oai", get(oai_panel))
        .route("/oai/provider", post(oai_save_provider))
        .route("/oai/provider/remove", post(oai_remove_provider))
        .route("/oai/models", post(oai_fetch_models))
        .route("/oai/ping", post(oai_ping))
        .route("/oai/default", post(oai_set_default))
        .route("/oai/endpoint", post(oai_save_endpoint))
        .route("/oai/room", post(oai_save_room))
        .route("/ambient", get(ambient))
        .route("/ambient/sticker/{id}", get(sticker_image))
        .route("/ambient/source", post(write_ambient_source))
        .route("/settings", get(settings))
        .route("/settings/bot", post(save_bot))
        .route("/settings/global", post(save_global))
        // 各插件的群聊范围：一整页读写 `[channels]`，一次可以为多个插件配同一批群。
        .route("/channels", get(channels).post(save_channels))
        .route("/groups", get(groups))
        .route("/friends", get(friends))
        .route("/theme", get(theme).post(save_theme))
        .route("/logs", get(log_history))
        .route("/logs/stream", get(log_stream))
        .route("/command", post(command))
        .route("/restart", post(restart))
        .route("/power", post(power))
        .route("/update", get(update_info).post(update_apply));
    router.layer(axum::middleware::from_fn_with_state(
        console,
        super::server::guard,
    ))
}

/// 一次不成功的调用：说清发生了什么与下一步。
fn bad(message: impl Into<String>) -> Response {
    super::server::fail(StatusCode::BAD_REQUEST, &message.into())
}

fn missing(what: &str) -> Response {
    super::server::fail(
        StatusCode::NOT_FOUND,
        &format!("这里没有「{what}」，请回上一页重新选一个"),
    )
}

// ==================== 总览 ====================

async fn overview(State(console): State<Arc<Console>>) -> Response {
    let ctx = console.ctx();
    let (today_start, now) = crate::db::utils::get_time_range("今日");
    let (week_start, _) = crate::db::utils::get_time_range("近7天");

    let today = crate::db::queries::get_message_count(&ctx.db, None, None, today_start, now)
        .await
        .unwrap_or(0);
    let week = crate::db::queries::get_message_count(&ctx.db, None, None, week_start, now)
        .await
        .unwrap_or(0);
    let today_people = crate::db::queries::get_active_user_count(&ctx.db, None, today_start, now)
        .await
        .unwrap_or(0);

    let (total, on, pending) = {
        let config = ctx.config.read().unwrap();
        let mut on = 0;
        let mut pending = 0;
        for plugin in get_plugins() {
            let running = crate::plugins::enabled(&config, plugin.name);
            if running {
                on += 1;
                if pending_startup(plugin.name) {
                    pending += 1;
                }
            }
        }
        (get_plugins().len(), on, pending)
    };

    let mut data = connection_status(&console);
    data["plugins"] = json!({ "total": total, "on": on, "pending": pending });
    data["messages"] = json!({ "today": today, "week": week, "people": today_people });
    data["console"] = json!({ "address": console.url.split("?t=").next().unwrap_or_default() });
    data["power"] = power_state(&console);
    Json(data).into_response()
}

/// 管理命令与总览共用即时状态。无需读消息库或发出新的 Satori 请求。
async fn health(State(console): State<Arc<Console>>) -> Json<Value> {
    Json(connection_status(&console))
}

fn connection_status(console: &Console) -> Value {
    let mut bots = Vec::new();
    let (pending, logins) = crate::adapters::satori::connection_snapshot();
    let mut offline: Vec<_> = pending
        .into_iter()
        .map(|id| json!({ "platform": if id == "satori_qq" { "red" } else { "wechat" }, "connected": false }))
        .collect();
    for (bot, writer) in logins {
        if !writer.online() {
            offline.push(json!({ "platform": bot.platform, "connected": writer.events_live() }));
            continue;
        }
        let login = bot.login_user.get();
        bots.push(json!({
            "adapter": bot.adapter,
            "platform": bot.platform,
            "id": login.id,
            "name": login.name,
            "nick": login.nick,
            "avatar": avatar_for(&bot.platform, &login.id, login.avatar.as_deref()),
        }));
    }
    json!({
        "app": {
            "name": super::assets::APP_NAME,
            "version": env!("CARGO_PKG_VERSION"),
            "started": console.started_at(),
            "pid": std::process::id(),
            "uptime": console.uptime_seconds(),
        },
        "bots": bots,
        "offline": offline,
    })
}

/// 总览里「这一页能不能把知微停下来」那一格。
///
/// 只认装好的那一份：`cargo run` 出来的进程不归管理命令管，给按钮只会停错东西。
/// 面板那一格带上完整地址（含口令）与「此刻答不答得出来」，页面据此决定停下来之后
/// 还能不能从这里再启动。
fn power_state(console: &Console) -> Value {
    let available = super::power::available();
    let panel = if available {
        let config: super::Config = crate::plugins::get_config_or_default(console.ctx());
        (config.panel_port > 0).then(|| {
            json!({
                "url": super::power::panel_url(&config.bind, config.panel_port, console.token()),
                "ready": super::power::panel_ready(),
            })
        })
    } else {
        None
    };
    json!({ "available": available, "panel": panel })
}

/// 连接列表里的头像：实现端给了就用它，没给时 QQ 还能用号码拼出公开头像。
///
/// 微信没有可推导的公开地址（实现端的登录快照里本来就不带头像），界面会退成首字。
/// 只收 http(s)：头像是一条外部内容，不接受其它协议。
fn avatar_for(platform: &str, id: &str, avatar: Option<&str>) -> Option<String> {
    if let Some(url) = avatar.map(str::trim).filter(|url| !url.is_empty())
        && (url.starts_with("http://") || url.starts_with("https://"))
    {
        return Some(url.to_string());
    }
    let qq = matches!(platform.to_ascii_lowercase().as_str(), "red" | "qq");
    let numeric = !id.is_empty() && id.chars().all(|c| c.is_ascii_digit());
    (qq && numeric).then(|| format!("https://q.qlogo.cn/headimg_dl?dst_uin={id}&spec=640"))
}

// ==================== 插件 ====================

#[cfg(test)]
mod command_entry_tests {
    use super::*;

    #[test]
    fn command_entries_keep_aliases_and_prefix() {
        let plugin = get_plugins()
            .iter()
            .find(|plugin| plugin.name == "channel_info")
            .expect("channel_info 已注册");
        let entries = command_entries(plugin, "/");
        assert_eq!(entries[0]["cmd"], "/频道ID");
        assert!(
            entries[0]["aliases"]
                .as_array()
                .unwrap()
                .iter()
                .any(|alias| alias == "/排序ID"),
            "控制台要能看到指令别名"
        );
        let gles = get_plugins()
            .iter()
            .find(|plugin| plugin.name == "gles")
            .expect("gles 已注册");
        let entries = command_entries(gles, "!");
        assert!(
            entries
                .iter()
                .any(|entry| entry["cmd"] == "!排序打印 未打印"),
            "GLES 各范围都应展示在控制台"
        );
    }
}

/// 列表与详情共用同一份指令文本：列表靠它支持按指令搜索，详情靠它显示完整清单。
/// 前缀取配置里的第一条，与机器人实际认的写法一致。
fn command_entries(plugin: &Plugin, prefix: &str) -> Vec<Value> {
    let full = |cmd: &str| {
        if crate::plugins::help::needs_prefix(cmd) {
            format!("{prefix}{cmd}")
        } else {
            cmd.to_string()
        }
    };
    plugin
        .commands
        .iter()
        .map(|cmd| {
            let mut parts = cmd.cmd.split(" / ").map(str::trim).filter(|part| !part.is_empty());
            let first = parts.next().unwrap_or(cmd.cmd);
            let aliases: Vec<String> = parts.map(full).collect();
            json!({
                "cmd": full(first),
                "note": cmd.note,
                "aliases": aliases,
            })
        })
        .collect()
}

async fn plugins(State(console): State<Arc<Console>>) -> Response {
    let config = console.ctx().config.read().unwrap();
    let sections: Vec<Value> = crate::plugins::help::sections()
        .iter()
        .map(|section| {
            json!({
                "code": section.code,
                "name": section.name,
                "short": section.short,
                "en": section.en,
                "icon": section.icon,
                "hint": section.hint,
            })
        })
        .collect();
    let prefix = config.command_prefix.first().map_or("", String::as_str);
    let list: Vec<Value> = get_plugins()
        .iter()
        .map(|plugin| {
            let on = crate::plugins::enabled(&config, plugin.name);
            json!({
                "name": plugin.name,
                "display": plugin.display_name,
                "section": plugin.section,
                "summary": plugin.summary,
                "rank": plugin.rank,
                "keywords": plugin.keywords,
                "on": on,
                "pending": on && pending_startup(plugin.name),
                "commands": command_entries(plugin, prefix),
                "configurable": plugin.name != "meta_filter",
            })
        })
        .collect();
    Json(json!({ "plugins": list, "sections": sections })).into_response()
}

async fn plugin_detail(
    State(console): State<Arc<Console>>,
    AxumPath(name): AxumPath<String>,
) -> Response {
    let Ok(plugin) = crate::plugins::ctl::resolve(&name) else {
        return missing(&name);
    };
    let (help, order) = field_reference(plugin.name);
    let config = console.ctx().config.read().unwrap();
    let Some(current) = config.plugins.get(plugin.name) else {
        return missing(&name);
    };
    let defaults = (plugin.default_config)();
    let mut diff = Vec::new();
    crate::plugins::ctl::differences(&defaults, current, "", &mut diff);
    let on = crate::plugins::enabled(&config, plugin.name);
    let prefix = config.command_prefix.first().map_or("", String::as_str);
    let commands = command_entries(plugin, prefix);

    Json(json!({
        "name": plugin.name,
        "display": plugin.display_name,
        "section": plugin.section,
        "summary": plugin.summary,
        "keywords": plugin.keywords,
        "on": on,
        "pending": on && pending_startup(plugin.name),
        "effect": crate::plugins::ctl::effect(plugin.name),
        "commands": commands,
        "config": crate::plugins::ctl::redacted(current),
        "channel": {
            "white": config.channel(plugin.name).map(|policy| policy.white.clone()).unwrap_or_default(),
            "black": config.channel(plugin.name).map(|policy| policy.black.clone()).unwrap_or_default(),
        },
        "scoped": plugin.scoped,
        "field_help": help,
        "field_order": order,
        "labels": labels(plugin.name),
        "depends": depends(plugin.name),
        "option_labels": option_labels(plugin.name),
        "templates": templates(plugin.name, current),
        "field_options": field_options(plugin.name, current),
        "maps": maps(plugin.name, current),
        "defaults": crate::plugins::ctl::redacted(&defaults),
        "diff": diff,
        "live": live(plugin.name, console.ctx()),
        "panel": panel(plugin.name),
    }))
    .into_response()
}

/// 配置表单之外、插件自己的一块面板（自动回复的规则）。界面按名字画，接口在下面各自的路由。
fn panel(name: &str) -> Value {
    match name {
        "autoreply" => json!("autoreply"),
        "lurker" => json!("lurker"),
        "welcome" => json!("welcome-records"),
        "oai" => json!("oai"),
        "live_remind" => json!("live_remind"),
        "channel_info" => json!("channel_info"),
        "gles" => json!("gles"),
        _ => Value::Null,
    }
}

// ---------- 智能对话的供应商与模型：一个弹窗里改完接入 ----------
//
// 读的是 `[oai.providers]` 与 `data/oai/config.json`，写的一律走 ctl；
// 唯一会出网的是「拉取模型列表」（只读 `/models`，不计费、不消耗对话额度）。

async fn oai_panel(State(console): State<Arc<Console>>) -> Response {
    Json(crate::plugins::oai::panel::overview(console.ctx()).await).into_response()
}

async fn oai_save_provider(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::oai::panel::SaveProvider>,
) -> Response {
    match crate::plugins::oai::panel::save(&console.local(), body).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct OaiName {
    name: String,
}

async fn oai_remove_provider(
    State(console): State<Arc<Console>>,
    Json(body): Json<OaiName>,
) -> Response {
    match crate::plugins::oai::panel::remove(&console.local(), &body.name).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

async fn oai_fetch_models(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::oai::panel::FetchModels>,
) -> Response {
    match crate::plugins::oai::panel::fetch(console.ctx(), body).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

async fn oai_ping(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::oai::panel::Ping>,
) -> Response {
    match crate::plugins::oai::panel::ping(console.ctx(), body).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

async fn oai_set_default(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::oai::panel::DefaultModel>,
) -> Response {
    match crate::plugins::oai::panel::set_default(&console.local(), &body.model).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

async fn oai_save_endpoint(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::oai::panel::Endpoint>,
) -> Response {
    match crate::plugins::oai::panel::save_endpoint(&console.local(), body).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

async fn oai_save_room(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::oai::panel::RoomUpdate>,
) -> Response {
    match crate::plugins::oai::panel::save_room(&console.local(), body).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

// ---------- 潜水清理的名单面板：查、勾、移出、看进度 ----------

use crate::plugins::welcome::moderation as welcome_review;

#[derive(Deserialize)]
struct WelcomeGroup {
    account: String,
    platform: String,
    group: String,
}

#[derive(Deserialize)]
struct WelcomePick {
    ticket: String,
    ids: Vec<String>,
}

#[derive(Deserialize)]
struct WelcomeStop {
    #[serde(flatten)]
    group: WelcomeGroup,
    id: i64,
}

async fn welcome_record_groups(State(console): State<Arc<Console>>) -> Json<Value> {
    Json(welcome_review::panel_overview(console.ctx()).await)
}

async fn welcome_records(State(console): State<Arc<Console>>, Query(q): Query<WelcomeGroup>) -> Json<Value> {
    Json(welcome_review::panel_records(console.ctx(), &q.account, &q.platform, &q.group).await)
}

async fn welcome_record_job(State(console): State<Arc<Console>>, Query(q): Query<WelcomeGroup>) -> Json<Value> {
    Json(welcome_review::panel_job(console.ctx(), &q.account, &q.platform, &q.group).await)
}

async fn welcome_record_kick(State(console): State<Arc<Console>>, Json(body): Json<WelcomePick>) -> Response {
    match welcome_review::panel_kick(console.ctx(), &body.ticket, &body.ids).await {
        Ok(job) => Json(job).into_response(),
        Err(error) => bad(error),
    }
}

async fn welcome_record_stop(Json(body): Json<WelcomeStop>) -> Response {
    let q = body.group;
    match welcome_review::panel_stop(&q.account, &q.platform, &q.group, body.id).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(error) => bad(error),
    }
}

async fn lurker(State(console): State<Arc<Console>>) -> Response {
    Json(crate::plugins::lurker::panel_overview(console.ctx()).await).into_response()
}

#[derive(Deserialize)]
struct LurkerScan {
    group: String,
    #[serde(default)]
    days: Option<u32>,
    #[serde(default)]
    again: bool,
}

async fn lurker_scan(State(console): State<Arc<Console>>, Json(body): Json<LurkerScan>) -> Response {
    if body.days.is_some_and(|days| !(1..=3650).contains(&days)) {
        return bad("天数要在 1 到 3650 之间");
    }
    match crate::plugins::lurker::panel_scan(console.ctx(), &body.group, body.days, body.again).await {
        Ok(reply) => Json(reply).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct LurkerPick {
    group: String,
    at: i64,
    ids: Vec<String>,
}

async fn lurker_kick(State(console): State<Arc<Console>>, Json(body): Json<LurkerPick>) -> Response {
    match crate::plugins::lurker::panel_kick(console.ctx(), &body.group, body.at, &body.ids).await {
        Ok(reply) => Json(reply).into_response(),
        Err(message) => bad(message),
    }
}

async fn lurker_warn(State(console): State<Arc<Console>>, Json(body): Json<LurkerPick>) -> Response {
    match crate::plugins::lurker::panel_warn(console.ctx(), &body.group, body.at, &body.ids).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct LurkerGroup {
    group: String,
}

async fn lurker_job(State(console): State<Arc<Console>>, Query(query): Query<LurkerGroup>) -> Response {
    Json(crate::plugins::lurker::panel_job(console.ctx(), &query.group).await).into_response()
}

async fn lurker_stop(Json(body): Json<LurkerGroup>) -> Response {
    match crate::plugins::lurker::panel_stop(&body.group).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct LurkerExempt {
    group: String,
    id: String,
    on: bool,
}

async fn lurker_exempt(State(console): State<Arc<Console>>, Json(body): Json<LurkerExempt>) -> Response {
    match crate::plugins::lurker::panel_exempt(console.ctx(), &body.group, &body.id, body.on).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

// ---------- 自动回复的规则面板：规则不在配置里，单独几条路由 ----------

async fn autoreply(State(console): State<Arc<Console>>) -> Response {
    Json(crate::plugins::autoreply::panel_overview(console.ctx()).await).into_response()
}

async fn autoreply_save(Json(body): Json<Value>) -> Response {
    match crate::plugins::autoreply::panel_save(body).await {
        Ok(reply) => Json(reply).into_response(),
        Err(message) => bad(message),
    }
}

async fn autoreply_delete(AxumPath(id): AxumPath<u32>) -> Response {
    match crate::plugins::autoreply::panel_delete(id).await {
        Ok(reply) => Json(reply).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct Restore {
    id: Option<u32>,
}

async fn autoreply_restore(Json(body): Json<Restore>) -> Response {
    match crate::plugins::autoreply::panel_restore(body.id).await {
        Ok(reply) => Json(reply).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct Trial {
    text: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    at: bool,
}

async fn autoreply_test(State(console): State<Arc<Console>>, Json(body): Json<Trial>) -> Response {
    let group = Some(body.group.as_str()).filter(|g| !g.is_empty());
    Json(crate::plugins::autoreply::panel_test(console.ctx(), &body.text, group, body.at).await).into_response()
}

/// 插件现在的情况（去处、计数之类），控制台插件页上方那张卡。只有少数插件有。
fn live(name: &str, ctx: &crate::event::Context) -> Value {
    match name {
        "anti_recall" => crate::plugins::anti_recall::live(ctx),
        "welcome" => crate::plugins::welcome::live(ctx),
        "autoreply" => crate::plugins::autoreply::live(ctx),
        "lurker" => crate::plugins::lurker::live(ctx),
        "keyword_guard" => crate::plugins::keyword_guard::live(ctx),
        "webshot" => crate::plugins::webshot::live(ctx),
        _ => Value::Null,
    }
}

/// 字段的中文名（键名照旧显示在旁边）。映射表里一项的字段写成 `表.*.字段`，按想要的先后排。
fn label_list(name: &str) -> &'static [(&'static str, &'static str)] {
    match name {
        "welcome" => crate::plugins::welcome::LABELS,
        "anti_recall" => crate::plugins::anti_recall::LABELS,
        "autoreply" => crate::plugins::autoreply::LABELS,
        "lurker" => crate::plugins::lurker::LABELS,
        "repeater" => crate::plugins::repeater::LABELS,
        "ambient" => crate::plugins::ambient::LABELS,
        "keyword_guard" => crate::plugins::keyword_guard::LABELS,
        "markdown" => &[
            ("width", "卡片宽度"),
            ("font_size", "正文字号"),
            ("image_scale", "出图倍率"),
            ("page_height", "目标页高"),
            ("max_pages", "最多页数"),
            ("max_chars", "最多字符数"),
            ("keep_line_breaks", "保留单次换行"),
            ("theme", "配色主题"),
        ],
        "video_parse" => &[
            ("interval_min_seconds", "最短取片间隔"),
            ("interval_max_seconds", "最长取片间隔"),
            ("cookie", "B 站 Cookie"),
            ("platforms", "启用平台"),
            ("prefer_quality", "目标画质"),
            ("max_size_mb", "体积上限（MiB）"),
            ("max_duration_seconds", "时长上限（秒，0 不限）"),
            ("max_videos_per_message", "单条消息取片上限"),
            ("timeout_seconds", "单片总超时（秒）"),
            ("allow_fake_ip_dns", "兼容可信本机代理的 Fake-IP DNS"),
            ("send", "发送方式"),
        ],
        "oai" => &[
            ("agent_default_model", "默认模型"),
            ("agent_default_thinking", "deepseek-flash 默认思考强度"),
            ("agent_owner_only", "全量工具仅限号主"),
            ("request_timeout_seconds", "回复超时"),
            ("request_stall_seconds", "无响应超时"),
            ("plain_text_max_chars", "短回复纯文本字数上限"),
            ("image_enabled", "使用回复卡片"),
            ("image_scale", "出图倍率"),
            ("show_trace_footer", "显示处理轨迹"),
            ("image_models", "图像模型"),
            ("music_models", "音乐模型"),
            ("music_version", "音乐模型版本"),
            ("video_models", "视频模型"),
            ("video_seconds", "视频时长"),
            ("media_timeout_seconds", "媒体生成超时"),
            ("media", "媒体服务"),
            ("media.image", "图像服务"),
            ("media.music", "音乐服务"),
            ("media.video", "视频服务"),
            ("chat", "房间与群聊"),
            ("chat.management_auto", "自动判断群管理权限"),
            ("chat.management_groups", "开放群管理的群"),
            ("chat.management_excluded", "禁用群管理的群"),
            ("chat.management_daily", "每群每日管理上限"),
            ("chat.messages_budget", "每轮消息上限"),
            ("chat.actions_budget", "每轮操作上限"),
            ("chat.memo_budget", "每轮记忆操作上限"),
            ("chat.draw_budget", "每轮绘图上限"),
            ("chat.music_budget", "每轮作曲上限"),
            ("chat.video_budget", "每轮视频上限"),
            ("chat.memory_enabled", "启用记忆"),
            ("chat.sticker_max", "表情包上限"),
            ("chat.context_turns", "上下文消息数"),
            ("chat.split_chars", "消息分段字数"),
            ("chat.long_text_chars", "长文转换字数"),
            ("chat.tools", "工具白名单"),
            ("chat.freshness_seconds", "消息有效期"),
            ("chat.qq_typing", "显示正在输入"),
            ("chat.qq_mark_read", "自动标记已读"),
            ("chat.media_deadline_seconds", "单次媒体生成超时"),
            ("providers", "模型供应商"),
            ("model_filter", "模型筛选"),
            ("model_filter.keep", "保留模型"),
            ("model_filter.drop", "排除模型"),
            ("search", "联网搜索"),
            ("search.enabled", "启用搜索"),
            ("search.providers", "搜索服务"),
            ("search.max_uses", "搜索次数上限"),
            ("search.timeout_seconds", "搜索超时"),
            ("search.results", "结果数量"),
            ("deepseek", "DeepSeek 官方服务"),
            ("deepseek.enabled", "启用官方服务"),
            ("deepseek.web_search", "联网搜索"),
            ("deepseek.read_url", "阅读链接"),
            ("deepseek.thinking", "深度思考"),
            ("deepseek.safety_check", "安全检查"),
            ("deepseek.title", "生成标题"),
            ("deepseek.location", "用户所在地"),
            ("deepseek.language", "语言"),
            ("deepseek.max_tokens", "单步输出上限（Token）"),
            ("deepseek.latest_reminder", "在最新消息中提醒"),
            ("deepseek.asr", "语音识别"),
            ("deepseek.tts", "语音合成方式"),
            ("deepseek.voice_id", "音色"),
            ("deepseek.tts_stream", "流式语音合成"),
            ("deepseek.files", "解析附件"),
            ("deepseek.file_purpose", "文档解析方式"),
            ("music_send", "音乐发送方式"),
            ("video_send", "视频发送方式"),
            ("providers.*.api_base", "接口地址"),
            ("providers.*.api_key", "密钥"),
            ("providers.*.models", "模型"),
        ],
        "ai_news" => &[
            ("groups", "推送群聊"),
            ("private_users", "私聊接收人"),
            ("limit", "单次条数上限"),
            ("min_items", "最少新事件数"),
            ("dedupe_days", "去重天数"),
            ("fold_same_event", "合并同一事件"),
            ("request_timeout_seconds", "请求超时"),
            ("summary_max_chars", "摘要字数上限"),
            ("show_reason", "显示推荐理由"),
            ("show_original_link", "附上原文链接"),
            ("daily_max_blocks", "日报条数上限"),
            ("period_max_items", "周报与月报条数上限"),
            ("image_enabled", "使用资讯卡片"),
            ("image_max_items", "卡片条数上限"),
            ("forward_threshold_chars", "合并转发字数阈值"),
            ("forward_node_chars", "每段转发字数"),
            ("image_scale", "出图倍率"),
            ("send_interval_seconds", "最短发送间隔"),
            ("send_interval_max_seconds", "最长发送间隔"),
            ("leaderboard_max_items", "模型榜条数上限"),
            ("leaderboard_cache_minutes", "模型榜缓存（分钟）"),
            ("realtime_enabled", "启用实时快报"),
            ("realtime_interval_seconds", "轮询间隔"),
            ("realtime_max_age_minutes", "资讯时效（分钟）"),
            ("realtime_max_items", "单次快报条数上限"),
            ("realtime_max_per_hour", "每小时推送上限"),
            ("realtime_quiet_start", "免打扰开始"),
            ("realtime_quiet_end", "免打扰结束"),
            ("resets_enabled", "额度重置提醒"),
            ("reset_check_minutes", "重置轮询（分钟）"),
            ("realtime_muted_groups", "暂停快报的群"),
            ("realtime_muted_private_users", "暂停快报的私聊"),
            ("brief_enabled", "精选速递"),
            ("brief_times", "速递时间"),
            ("daily_enabled", "日报"),
            ("daily_time", "日报时间"),
            ("weekly_enabled", "周报"),
            ("weekly_time", "周报时间"),
            ("monthly_enabled", "月报"),
            ("monthly_time", "月报时间"),
            ("hot_topics_enabled", "热点话题"),
            ("hot_topics_time", "热点推送时间"),
            ("group_preferences", "各群偏好"),
            ("mode", "资讯范围"),
            ("window", "时间窗"),
            ("category", "资讯分类"),
            ("card_theme", "卡片主题"),
            ("realtime_mode", "实时快报来源"),
        ],
        "ctl" => &[
            ("admins", "管理员账号"),
            ("agent_control", "允许智能体调整配置"),
            ("guest_control", "允许访客委托调整"),
            ("image_enabled", "使用卡片回复"),
            ("image_scale", "出图倍率"),
        ],
        "console" => &[
            ("bind", "监听地址"),
            ("port", "控制台端口"),
            ("panel_port", "管理面板端口"),
            ("token", "访问口令"),
            ("log_lines", "日志保留行数"),
        ],
        "logger" => &[
            ("debug", "调试日志"),
        ],
        "recorder" => &[
            ("record_self", "记录自己的消息"),
            ("retention_days", "保留天数"),
        ],
        "recall" => &[
            ("follow_recall", "跟随撤回回复"),
        ],
        "wordcloud" => &[
            ("width", "画布宽度"),
            ("height", "画布高度"),
            ("limit", "词数上限"),
            ("vertical", "允许竖排"),
            ("max_msg", "最多读取消息数"),
        ],
        "stats" => &[
            ("width", "画布宽度"),
            ("height", "画布高度"),
            ("font_family", "字体名称"),
            ("font_path", "字体路径"),
            ("ranking_grid_over_bars", "网格线覆盖柱形"),
            ("ranking_value_follows_bar", "数值紧跟柱形"),
            ("ranking_limit", "默认榜单人数"),
            ("ranking_max_limit", "榜单人数上限"),
            ("push_min_messages", "推送所需消息数"),
            ("push_text_enabled", "附带文字推送"),
            ("push_group_gap_min_seconds", "群间最短间隔"),
            ("push_group_gap_max_seconds", "群间最长间隔"),
            ("morning_recap_enabled", "晨间回顾"),
            ("morning_recap_time", "晨间回顾时间"),
            ("noon_brief_enabled", "午间简报"),
            ("noon_brief_time", "午间简报时间"),
            ("daily_push_enabled", "每日推送"),
            ("daily_push_time", "每日推送时间"),
            ("weekly_recap_enabled", "每周回顾"),
            ("weekly_recap_time", "每周回顾时间"),
            ("monthly_recap_enabled", "每月回顾"),
            ("monthly_recap_time", "每月回顾时间"),
        ],
        "image_split" => &[
            ("max_rows", "最大行数"),
            ("max_cols", "最大列数"),
        ],
        "qr_scan" => &[
            ("max_images", "最多识别图片数"),
            ("max_codes", "二维码数量上限"),
            ("annotate", "标注识别位置"),
            ("timeout_seconds", "识别超时"),
            ("generate", "允许生成二维码"),
        ],
        "song" => &[
            ("model", "选曲模型"),
            ("candidates", "候选歌曲数"),
            ("max_seconds", "歌曲时长上限"),
            ("timeout_seconds", "处理超时"),
        ],
        "webshot" => &[
            ("ignore_domains", "忽略域名"),
            ("allow_private_hosts", "允许访问内网"),
            ("block_walled_sites", "跳过受限站点"),
            ("skip_official_bots", "跳过官方机器人"),
            ("viewport_width", "视口宽度"),
            ("device_scale_factor", "设备像素比"),
            ("max_height", "截取高度上限"),
            ("slice_height", "每段高度"),
            ("max_image_kb", "单图大小上限（KB）"),
            ("fold_images", "合并转发图片阈值"),
            ("quality", "图片质量"),
            ("timeout_seconds", "截图超时"),
            ("manual_channels", "仅手动截图的群"),
            ("dedup_window_seconds", "同链接去重窗口（秒，0 关闭）"),
        ],
        "help" => &[
            ("private_only", "仅限私聊"),
            ("image_enabled", "使用帮助卡片"),
            ("image_scale", "出图倍率"),
        ],
        "restart" => &[
            ("times", "每日维护时刻"),
            ("auto_update", "自动更新"),
            ("check_interval_hours", "更新检查间隔（小时）"),
            ("mirrors", "下载镜像"),
            ("daily_restart", "每日重启"),
            ("quiet_seconds", "等待空闲时长"),
            ("max_wait_minutes", "最长等待（分钟）"),
            ("memory_threshold_mb", "内存阈值（MB）"),
            ("memory_check_interval_minutes", "内存检查间隔（分钟）"),
            ("allow_manual_restart", "允许手动重启"),
            ("restart_delay_seconds", "手动重启延迟"),
        ],
        _ => &[],
    }
}

fn labels(name: &str) -> Value {
    if name == "gles" {
        return json!({"target":"微信接收会话 ID", "site_url":"远天排序台地址", "access_token":"站点只读令牌", "reminders_enabled":"新单与明细提醒", "shift_report_enabled":"交班摘要", "pdf_attachments":"新单原版 PDF", "phone_notifications":"手机通知栏提醒"});
    }
    label_list(name)
        .iter()
        .map(|(path, label)| ((*path).to_string(), Value::from(*label)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// 只在某个取值下才用得到的项：`{ 路径: { on: 看哪一项, in: [那一项取这些值时才用得到] } }`。
fn depends(name: &str) -> Value {
    match name {
        "welcome" => crate::plugins::welcome::depends(),
        "lurker" => crate::plugins::lurker::depends(),
        "repeater" => crate::plugins::repeater::depends(),
        _ => json!({}),
    }
}

/// 选项里每个取值的说法：`{ 路径: { 取值: 说法 } }`。
fn option_labels(name: &str) -> Value {
    let mut base = match name {
        "welcome" => crate::plugins::welcome::option_labels(),
        "autoreply" => crate::plugins::autoreply::option_labels(),
        "lurker" => crate::plugins::lurker::option_labels(),
        "ambient" => crate::plugins::ambient::option_labels(),
        "repeater" => crate::plugins::repeater::option_labels(),
        "keyword_guard" => crate::plugins::keyword_guard::option_labels(),
        _ => json!({}),
    };
    let weekdays = json!({ "1": "周一", "2": "周二", "3": "周三", "4": "周四", "5": "周五", "6": "周六", "7": "周日" });
    let extra = match name {
        "markdown" => json!({ "theme": { "light": "浅色", "dark": "深色" } }),
        "video_parse" => json!({
            "prefer_quality": { "80": "1080P", "64": "720P", "32": "480P", "16": "360P" },
            "send": { "bubble": "视频气泡", "file": "群文件", "both": "气泡 + 文件" },
            "platforms": crate::plugins::video_parse::Platform::LABELS.iter().copied().collect::<std::collections::BTreeMap<_, _>>(),
        }),
        "oai" => json!({
            "music_send": { "voice": "语音气泡", "file": "群文件", "both": "语音 + 文件" },
            "video_send": { "bubble": "视频气泡", "file": "群文件", "both": "气泡 + 文件" },
        }),
        "ai_news" => json!({
            "mode": { "selected": "精选", "all": "全部" },
            "realtime_mode": { "selected": "精选", "all": "全部" },
            "window": { "24h": "近 24 小时", "7d": "近 7 天" },
            "category": { "": "全部类别", "ai-models": "模型", "ai-products": "产品", "industry": "行业", "paper": "论文", "tip": "教程", "opinion": "观点" },
            "card_theme": { "auto": "自动", "light": "浅色", "dark": "深色" },
        }),
        "lurker" => json!({ "auto.weekdays": weekdays }),
        "ambient" => json!({ "peak.weekdays": weekdays }),
        _ => json!({}),
    };
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        for (path, choices) in extra {
            base.insert(path.clone(), choices.clone());
        }
    }
    base
}

/// 哪些字段是带占位符的提示模板：界面换成文案编辑器（几种说法、插入占位符、预览）。
fn templates(name: &str, current: &Toml) -> Value {
    match name {
        "welcome" => crate::plugins::welcome::templates(current),
        "lurker" => crate::plugins::lurker::templates(),
        "keyword_guard" => crate::plugins::keyword_guard::templates(),
        _ => Value::Null,
    }
}

/// 「发一条试试」：让插件往它的去处真发一条，看那边收不收得到。
async fn test_plugin(State(console): State<Arc<Console>>, AxumPath(name): AxumPath<String>) -> Response {
    let result = match name.as_str() {
        "anti_recall" => crate::plugins::anti_recall::test(console.ctx()).await,
        _ => return missing(&name),
    };
    match result {
        Ok(message) => Json(json!({ "message": message, "live": live(&name, console.ctx()) })).into_response(),
        Err(message) => super::server::fail(StatusCode::BAD_GATEWAY, &message),
    }
}

#[derive(Deserialize)]
struct Toggle {
    on: bool,
}

async fn set_enabled(
    State(console): State<Arc<Console>>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Toggle>,
) -> Response {
    let Ok(plugin) = crate::plugins::ctl::resolve(&name) else {
        return missing(&name);
    };
    let verb = if body.on { "on" } else { "off" };
    match crate::plugins::ctl::execute(&console.local(), &format!("{verb} {}", plugin.name)).await {
        Ok(output) => Json(json!({ "message": output.text })).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct Edit {
    path: String,
    value: Value,
}

async fn set_config(
    State(console): State<Arc<Console>>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Edit>,
) -> Response {
    let Ok(plugin) = crate::plugins::ctl::resolve(&name) else {
        return missing(&name);
    };
    let value = match to_toml(&body.value) {
        Ok(value) => value,
        Err(message) => return bad(message),
    };
    match crate::plugins::ctl::set_value(&console.local(), plugin.name, &body.path, value).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

/// 往映射表里加一项（每群覆盖、供应商……），或给已有的一项补回一个字段。
async fn insert_config(
    State(console): State<Arc<Console>>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Edit>,
) -> Response {
    let Ok(plugin) = crate::plugins::ctl::resolve(&name) else {
        return missing(&name);
    };
    if let Err(message) = inside_map(plugin.name, &console, &body.path) {
        return bad(message);
    }
    let value = match to_toml(&body.value) {
        Ok(value) => value,
        Err(message) => return bad(message),
    };
    match crate::plugins::ctl::insert_value(&console.local(), plugin.name, &body.path, value).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct Remove {
    path: String,
}

/// 删掉映射表里的一项，或一项里的某个字段（删了就沿用上层的设置）。
async fn remove_config(
    State(console): State<Arc<Console>>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Remove>,
) -> Response {
    let Ok(plugin) = crate::plugins::ctl::resolve(&name) else {
        return missing(&name);
    };
    if let Err(message) = inside_map(plugin.name, &console, &body.path) {
        return bad(message);
    }
    match crate::plugins::ctl::remove_value(&console.local(), plugin.name, &body.path).await {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

/// 增删只开放给映射表：`表.键` 是一整项，`表.键.字段` 是项里的一个字段。
/// 其余的配置键是插件定死的，删了只会让校验报「缺少配置键」，干脆在门口拦下。
fn inside_map(plugin: &str, console: &Console, path: &str) -> Result<(), &'static str> {
    let config = console.ctx().config.read().unwrap();
    let current = config.plugins.get(plugin).ok_or("插件配置不存在")?;
    let maps = maps(plugin, current);
    let parts: Vec<&str> = path.split('.').collect();
    let ok = maps.iter().any(|(map, spec)| {
        // 表的路径里可以有 `*`（映射表里一项的某个字段本身又是一张映射表，如每群的自定义占位符）。
        let head: Vec<&str> = map.split('.').collect();
        if parts.len() <= head.len()
            || !head.iter().zip(&parts).all(|(want, got)| *want == "*" || want == got)
        {
            return false;
        }
        let rest = &parts[head.len()..];
        // 项里的字段只认模板里有的：插件的反序列化不拒绝陌生键，写进去也只是一条没人读的垃圾。
        let field_ok = |field: &str| spec["optional"] == true && spec["template"].get(field).is_some();
        !parts.iter().any(|part| part.is_empty())
            && (rest.len() == 1 || (rest.len() == 2 && field_ok(rest[1])))
    });
    if ok { Ok(()) } else { Err("这一项不能增删，只能修改") }
}

/// 「键由人定」的表：每群覆盖、供应商、搜索后端、推送目标偏好。
///
/// 默认配置里它们是空表，表单画不出任何东西、也加不进新项；这里告诉界面每张表的键是什么
/// （群号、推送目标还是自取的名字）、新的一项长什么样、各字段是什么意思。
/// `optional`：项里的字段可以单独删掉，删了就沿用上层的设置。模板取自当前的上层设置，
/// 所以新加一项时行为不变，改哪项才是给它单独定。`value = "template"` 的表每一项本身就是一条
/// 提示模板（自定义占位符），界面直接给文案编辑器；表的路径里的 `*` 匹配任意一个键。
fn maps(plugin: &str, current: &Toml) -> serde_json::Map<String, Value> {
    let at = |path: &str| -> Value {
        path.split('.')
            .try_fold(current, |value, key| value.get(key))
            .and_then(|value| serde_json::to_value(value).ok())
            .unwrap_or(Value::Null)
    };
    let mut out = serde_json::Map::new();
    match plugin {
        "welcome" => {
            out.insert("groups".into(), json!({
                "key": "group",
                "noun": "群",
                "add": "为一个群单独设置",
                "empty": "所有群都用上面的设置。要让某个群说不一样的欢迎词、单独开关验证，就在这里加上它。",
                "optional": true,
                "template": {
                    "join_enabled": at("join.enabled"),
                    "join_text": at("join.text"),
                    "images": at("join.images"),
                    "leave_enabled": at("leave.enabled"),
                    "leave_text": at("leave.text"),
                    "kicked_text": at("leave.kicked_text"),
                    "verify_enabled": at("verify.enabled"),
                    "verify_mode": at("verify.mode"),
                    "answers": at("verify.answers"),
                    "approve_enabled": at("approve.enabled"),
                    "keywords": at("approve.keywords"),
                    "custom": {},
                },
                "help": {
                    "join_enabled": "这个群发不发欢迎。",
                    "join_text": "这个群单独的欢迎词。",
                    "images": "这个群的欢迎配图：图片直链或 data/welcome/ 下的文件名。",
                    "leave_enabled": "这个群有人退群时说不说一声。",
                    "leave_text": "这个群有人自己退群时说的话。",
                    "kicked_text": "这个群有人被移出时说的话。",
                    "verify_enabled": "这个群的新人要不要先验证。",
                    "verify_mode": "这个群的验证方式。",
                    "answers": "这个群的口令（验证方式是「发出口令」时用）。",
                    "approve_enabled": "这个群的加群申请要不要自动审批。",
                    "keywords": "这个群审批看的附言关键词。",
                    "custom": "这个群自己的自定义占位符：同名的顶掉上面那份，没写的照用上面的。",
                },
            }));
            let custom = |empty: &str| {
                json!({
                    "key": "word",
                    "noun": "占位符",
                    "add": "新建占位符",
                    "empty": empty,
                    "value": "template",
                    "optional": false,
                    "template": [""],
                    "reserved": crate::plugins::welcome::reserved().collect::<Vec<_>>(),
                })
            };
            out.insert("custom".into(), custom("还没有自定义占位符。把群规、下载地址这类常用的话存成一个，各条提示里点一下就能插进去，改这里处处跟着变。"));
            out.insert("groups.*.custom".into(), custom("这个群没有自己的占位符，全部照用上面的。要让这个群的 {群规} 说别的，就在这里加一个同名的。"));
        }
        "lurker" => {
            out.insert("groups".into(), json!({
                "key": "group",
                "noun": "群",
                "add": "为一个群单独设置",
                "empty": "所有群都用上面的口径。群规不一样的群（比如要求两周说一次话）在这里单独设；群管理员在群里发「潜水 天数 14」「潜水 豁免 @某人」也会写到这里。",
                "optional": true,
                "template": {
                    "days": at("days"),
                    "min_messages": at("min_messages"),
                    "newcomer_days": at("newcomer_days"),
                    "exempt": [],
                },
                "help": {
                    "days": "这个群多少天没说话算潜水。",
                    "min_messages": "这个群在这段时间里至少说几句才算活跃（1 = 说过话就行）。",
                    "newcomer_days": "这个群的新人进群满几天还一句没说也算（0 = 不单独看新人）。",
                    "exempt": "这个群里永远不进名单的人（叠在全局豁免名单之上）。",
                },
            }));
        }
        "ai_news" => {
            out.insert("group_preferences".into(), json!({
                "key": "target",
                "noun": "推送目标",
                "add": "为一个推送目标单独设置",
                "empty": "所有推送目标都用全局的分类与静默时段。群里用 /ai分类、/ai静默 也会写到这里。",
                "optional": true,
                "template": {
                    "category": at("category"),
                    "quiet_start": at("realtime_quiet_start"),
                    "quiet_end": at("realtime_quiet_end"),
                },
                "help": {
                    "category": "只推这个分类：ai-models / ai-products / industry / paper / tip / opinion；留空 = 不限。",
                    "quiet_start": "静默时段起点（HH:MM）；起止都留空 = 这个目标不静默。",
                    "quiet_end": "静默时段终点（HH:MM），跨午夜按跨天算。",
                },
            }));
        }
        "oai" => {
            out.insert("providers".into(), json!({
                "key": "name",
                "noun": "供应商",
                "add": "添加供应商",
                "empty": "还没有供应商。填一把 DeepSeek 密钥管家大人就能用：点下面的 deepseek 加上，只填 api_key（地址留空用官方）；也可以由号主发「oai deepseek 密钥」。房间模型写成「供应商/模型」时按这里的名字找接口与密钥。",
                "suggest": crate::plugins::oai::catalog::KNOWN.iter().map(|known| known.id).collect::<Vec<_>>(),
                "optional": false,
                "template": { "api_base": "", "api_key": "", "models": [] },
                "help": {
                    "api_base": "OpenAI 兼容接口的基址。认得的供应商（建议名里那些）留空就用官方地址；中转站必填。",
                    "api_key": "这个供应商的密钥；认得的供应商留空时读环境变量（如 DEEPSEEK_API_KEY）。也可以私聊机器人发「oai 名字 密钥」，验过再存。",
                    "models": "这家要用的模型（裸 id）。留空跟随接口拉回的那份；写了就只认这几个。平时用上面的「供应商与模型」弹窗改。",
                },
            }));
            out.insert("search.backends".into(), json!({
                "key": "name",
                "noun": "搜索后端",
                "add": "添加搜索后端",
                "empty": "没有配密钥的后端。auto 会只用免密钥的抓取（以及借 deepseek 供应商的密钥）。",
                "suggest": ["tavily", "brave", "serper", "exa", "bocha", "searxng", "deepseek"],
                "optional": false,
                "template": { "api_key": "", "base_url": "" },
                "help": {
                    "api_key": "密钥；可以写多份（空白或逗号分隔），前一份额度用完就换下一份。",
                    "base_url": "searxng 必填（自建实例地址）；deepseek 可改写接口根；其余留空。",
                },
            }));
        }
        _ => {}
    }
    out
}

#[derive(Deserialize)]
struct Reset {
    path: Option<String>,
}

async fn reset_config(
    State(console): State<Arc<Console>>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Reset>,
) -> Response {
    let Ok(plugin) = crate::plugins::ctl::resolve(&name) else {
        return missing(&name);
    };
    let command = match body.path.as_deref().filter(|path| !path.is_empty()) {
        Some(path) => format!("reset {} {path} --confirm", plugin.name),
        None => format!("reset {} --confirm", plugin.name),
    };
    match crate::plugins::ctl::execute(&console.local(), &command).await {
        Ok(output) => Json(json!({ "message": output.text })).into_response(),
        Err(message) => bad(message),
    }
}

/// 页面传上来的 JSON 转成 TOML 值。
///
/// 数字只按整数或小数两分：配置里的数字不是 `u32` 就是 `f64`，页面上的输入框
/// 本来就分不出更细的类型，`set_value` 会按真实字段类型再校验一次。
fn to_toml(value: &Value) -> Result<Toml, String> {
    Ok(match value {
        Value::Bool(flag) => Toml::Boolean(*flag),
        // TOML 把整数与小数分成两种类型，JSON 只有一种数字：按能不能整除往下分，
        // 分不出来的（超出 i64）退回小数，`set_value` 那边还会按真实字段类型再判一次。
        Value::Number(number) => match number.as_i64() {
            Some(integer) => Toml::Integer(integer),
            None => Toml::Float(number.as_f64().ok_or("这个数字读不出来")?),
        },
        Value::String(text) => Toml::String(text.clone()),
        Value::Array(items) => {
            Toml::Array(items.iter().map(to_toml).collect::<Result<Vec<_>, _>>()?)
        }
        Value::Object(map) => {
            let mut table = toml::Table::new();
            for (key, child) in map {
                table.insert(key.clone(), to_toml(child)?);
            }
            Toml::Table(table)
        }
        Value::Null => return Err("这一项不能是空值；字符串写 \"\"，清空数组写 []".into()),
    })
}

// ==================== GLES 推送 ====================

async fn gles_panel(State(console): State<Arc<Console>>) -> Response {
    Json(crate::plugins::gles::panel_overview(console.ctx()).await).into_response()
}

async fn gles_save(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::gles::PanelSave>,
) -> Response {
    match crate::plugins::gles::panel_save(&console.local(), body).await {
        Ok(payload) => Json(json!({
            "message": "GLES 推送设置已保存",
            "data": payload,
        }))
        .into_response(),
        Err(message) => bad(message),
    }
}

async fn gles_preview(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::gles::PanelPreview>,
) -> Response {
    match crate::plugins::gles::panel_preview(console.ctx(), body).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => super::server::fail(StatusCode::BAD_GATEWAY, &message),
    }
}

async fn gles_test(
    State(console): State<Arc<Console>>,
    Json(body): Json<crate::plugins::gles::PanelTrial>,
) -> Response {
    match crate::plugins::gles::panel_test(console.ctx(), body).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => super::server::fail(StatusCode::BAD_GATEWAY, &message),
    }
}

#[derive(Deserialize, Default)]
struct GlesFind {
    q: Option<String>,
    group: Option<String>,
}

async fn gles_health(State(console): State<Arc<Console>>) -> Response {
    Json(crate::plugins::gles::panel_health(console.ctx()).await).into_response()
}

async fn gles_directory(Query(query): Query<GlesFind>) -> Response {
    match crate::plugins::gles::directory::search(query.q.as_deref().unwrap_or("")).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => super::server::fail(StatusCode::BAD_GATEWAY, &message),
    }
}

async fn gles_recent() -> Response {
    match crate::plugins::gles::directory::recent().await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => super::server::fail(StatusCode::BAD_GATEWAY, &message),
    }
}

async fn gles_members(Query(query): Query<GlesFind>) -> Response {
    match crate::plugins::gles::directory::members(
        query.group.as_deref().unwrap_or(""),
        query.q.as_deref().unwrap_or(""),
    )
    .await
    {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct GlesClaimBody {
    fresh: bool,
}

async fn gles_claim(Json(body): Json<GlesClaimBody>) -> Response {
    match crate::plugins::gles::directory::issue(body.fresh).await {
        Ok(payload) => Json(payload).into_response(),
        Err(message) => bad(message),
    }
}

async fn gles_claims() -> Response {
    Json(crate::plugins::gles::directory::list().await).into_response()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct GlesClaimCancel {
    code: String,
}

async fn gles_claim_cancel(Json(body): Json<GlesClaimCancel>) -> Response {
    Json(crate::plugins::gles::directory::cancel(&body.code).await).into_response()
}

// ==================== 开播提醒 ====================

/// 专用面板的读数：直接复用插件里那份配置与状态快照，不在控制台另存一份口径。
async fn live_remind_panel(State(console): State<Arc<Console>>) -> Response {
    Json(crate::plugins::live_remind::panel_data(console.ctx())).into_response()
}

#[derive(Deserialize)]
struct LrSave {
    phone_notifications: bool,
    poll_seconds: u64,
    start_text: String,
    end_text: String,
    #[serde(default)]
    targets: Vec<LrTarget>,
}

#[derive(Serialize, Deserialize, Clone)]
struct LrTarget {
    group: String,
    #[serde(default)]
    streamers: Vec<LrStreamer>,
}

#[derive(Serialize, Deserialize, Clone)]
struct LrStreamer {
    name: String,
    rid: String,
}

/// 整份草稿一次保存：手机通知、轮询间隔、文案和名单一起校验与落盘。
/// 之所以不复用逐字段的 set_config：一堆小改动各自存一次，中途有一条不合法就会留下半份配置。
async fn live_remind_save(
    State(console): State<Arc<Console>>,
    Json(body): Json<LrSave>,
) -> Response {
    let poll = match to_toml(&json!(body.poll_seconds)) {
        Ok(value) => value,
        Err(message) => return bad(message),
    };
    let start = match to_toml(&json!(body.start_text)) {
        Ok(value) => value,
        Err(message) => return bad(message),
    };
    let end = match to_toml(&json!(body.end_text)) {
        Ok(value) => value,
        Err(message) => return bad(message),
    };
    let targets_value = serde_json::to_value(&body.targets).unwrap_or(json!([]));
    let targets = match to_toml(&targets_value) {
        Ok(value) => value,
        Err(message) => return bad(message),
    };
    let local = console.local();
    let result = crate::plugins::ctl::change(&local, |cfg| {
        let table = cfg
            .plugins
            .get_mut("live_remind")
            .and_then(|v| v.as_table_mut())
            .ok_or("开播提醒配置不存在")?;
        table.insert("phone_notifications".into(), Toml::Boolean(body.phone_notifications));
        table.insert("poll_seconds".into(), poll);
        table.insert("start_text".into(), start);
        table.insert("end_text".into(), end);
        table.insert("targets".into(), targets);
        Ok("开播提醒已保存".to_string())
    })
    .await;
    match result {
        Ok(message) => Json(json!({
            "message": message,
            "data": crate::plugins::live_remind::panel_data(console.ctx()),
        }))
        .into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct LrCheck {
    #[serde(default)]
    rids: Vec<String>,
}

/// 真查一次抖音：给面板画每个直播间的在播状态，顺便带回主播昵称用于自动填名。
/// 只认数字直播间号，单次最多 24 个，免得一次点太多给抖音添麻烦。
async fn live_remind_check(
    State(_console): State<Arc<Console>>,
    Json(body): Json<LrCheck>,
) -> Response {
    let mut results = serde_json::Map::new();
    for rid in body.rids.into_iter().take(24) {
        let rid = rid.trim().to_string();
        if rid.is_empty() || !rid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let entry = match crate::plugins::live_remind::probe_room(&rid).await {
            Ok(info) => json!({
                "state": if info.live { "live" } else { "off" },
                "nickname": info.nickname,
                "title": info.title,
            }),
            Err(error) => json!({ "state": "error", "error": error.to_string() }),
        };
        results.insert(rid, entry);
    }
    Json(json!({ "results": results })).into_response()
}

#[derive(Deserialize)]
struct LrTest {
    group: String,
    text: String,
}

/// 「发条测试到本群」：往指定群真发一条，确认线路与文案都通。
async fn live_remind_test(
    State(console): State<Arc<Console>>,
    Json(body): Json<LrTest>,
) -> Response {
    let group = body.group.trim().to_string();
    if group.is_empty() {
        return bad("先选一个要试发的群");
    }
    if body.text.trim().is_empty() {
        return bad("测试内容不能是空的");
    }
    match crate::plugins::live_remind::send_to(console.ctx(), &group, body.text).await {
        Ok(()) => {
            Json(json!({ "message": format!("已往群 {group} 发了一条测试提醒") })).into_response()
        }
        Err(error) => super::server::fail(StatusCode::BAD_GATEWAY, &error.to_string()),
    }
}

/// 只试本机 Android 通知，不改配置、不发群消息。
async fn live_remind_test_phone() -> Response {
    match crate::plugins::live_remind::test_phone_notification().await {
        Ok(()) => Json(json!({ "message": "已请求发送，请查看手机通知栏" })).into_response(),
        Err(error) => super::server::fail(StatusCode::BAD_GATEWAY, &error.to_string()),
    }
}

// ==================== 搭话 ====================

async fn ambient(State(console): State<Arc<Console>>) -> Response {
    let Ok(dir) = crate::plugins::get_data_dir("ambient").await else {
        return Json(json!({ "ready": false })).into_response();
    };
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let persona = read("persona.md");
    let self_portrait = read("self.md");
    // 自动学习只落归纳后的短画像，没有原始聊天；这里原样交给控制台看一眼。
    let learning: Value = serde_json::from_str(&read("learning.json")).unwrap_or(Value::Null);

    let memory: Vec<Value> = crate::plugins::oai::chat::memory::snapshot()
        .into_iter()
        .map(|(group, memory)| {
            let mut people: Vec<Value> = memory
                .people
                .iter()
                .map(|(id, person)| {
                    json!({
                        "id": id.clone(),
                        "name": person.name,
                        "note": person.note,
                        "address": person.address,
                        "messages": person.messages,
                        "exchanges": person.exchanges,
                        "last_seen": person.last_seen,
                    })
                })
                .collect();
            // 有印象的排前面：这一页是拿来回顾「它记住了什么」，不是点名册。
            people.sort_by(|a, b| {
                let noted = |item: &Value| item["note"].as_str().is_some_and(|n| !n.is_empty());
                noted(b)
                    .cmp(&noted(a))
                    .then(b["messages"].as_u64().cmp(&a["messages"].as_u64()))
            });
            let notes: Vec<Value> = memory
                .notes
                .iter()
                .rev()
                .map(|note| json!({ "text": note.text, "at": note.at }))
                .collect();
            json!({ "group": group.clone(), "people": people, "notes": notes })
        })
        .collect();

    let stickers: Vec<Value> = crate::plugins::oai::chat::stickers::gallery()
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "label": entry.label,
                "from": entry.from,
                "group": entry.group.clone(),
                "uses": entry.uses,
                "added_at": entry.added_at,
                "image": crate::plugins::oai::chat::stickers::file_of(&entry).is_some(),
            })
        })
        .collect();

    Json(json!({
        "ready": true,
        "persona": persona,
        "self": self_portrait,
        "learning": learning,
        "world": crate::plugins::ambient::world::report(),
        "memory": memory,
        "stickers": stickers,
        "config": console
            .ctx()
            .config
            .read()
            .unwrap()
            .plugins
            .get("ambient")
            .map(crate::plugins::ctl::redacted)
            .and_then(|value| serde_json::to_value(value).ok())
            .unwrap_or(Value::Null),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct StickerPreview {
    #[serde(default)]
    play: bool,
}

async fn sticker_image(
    State(_console): State<Arc<Console>>,
    AxumPath(id): AxumPath<u32>,
    Query(preview): Query<StickerPreview>,
) -> Response {
    let entry = crate::plugins::oai::chat::stickers::by_id(id);
    let Some(entry) = entry else {
        return missing(&format!("#{id}"));
    };
    let Some(path) = crate::plugins::oai::chat::stickers::file_of(&entry) else {
        // 商城表情只存参数不存字节，本来就没有图可看。
        return super::server::fail(StatusCode::NOT_FOUND, "这张是商城表情，库里只存了参数");
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            if !preview.play {
                let decoded = crate::render::worker::run(move || -> Result<Vec<u8>, String> {
                    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                        .with_guessed_format()
                        .map_err(|e| e.to_string())?;
                    let mut limits = image::Limits::default();
                    limits.max_image_width = Some(8192);
                    limits.max_image_height = Some(8192);
                    limits.max_alloc = Some(64 * 1024 * 1024);
                    reader.limits(limits);
                    let image = reader
                        .decode()
                        .map_err(|e| e.to_string())?
                        .thumbnail(396, 396);
                    let mut out = std::io::Cursor::new(Vec::new());
                    image
                        .write_to(&mut out, image::ImageFormat::Png)
                        .map_err(|e| e.to_string())?;
                    Ok(out.into_inner())
                })
                .await;
                return match decoded {
                    Ok(Ok(bytes)) => (
                        [
                            (http::header::CONTENT_TYPE, "image/png"),
                            (http::header::CACHE_CONTROL, "private, max-age=86400"),
                        ],
                        bytes,
                    )
                        .into_response(),
                    _ => super::server::fail(StatusCode::UNPROCESSABLE_ENTITY, "无法生成静态预览"),
                };
            }
            let mime = match path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "png" => "image/png",
                "gif" => "image/gif",
                "webp" => "image/webp",
                _ => "image/jpeg",
            };
            // 文件名就是内容的 md5，同一张图永远是同一个地址，可以放心长缓存：
            // 画廊一屏几十张，每次回访重下一遍纯属浪费。
            (
                [
                    (http::header::CONTENT_TYPE, mime),
                    (
                        http::header::CACHE_CONTROL,
                        "public, max-age=31536000, immutable",
                    ),
                ],
                bytes,
            )
                .into_response()
        }
        Err(error) => super::server::fail(
            StatusCode::NOT_FOUND,
            &format!("这张图已经不在库目录里了（{error}）"),
        ),
    }
}

#[derive(Deserialize)]
struct Source {
    name: String,
    text: String,
}

/// 改写搭话的运行时文本：人格（`persona.md`）与本体档案（`self.md`）。
///
/// 这两个文件本来就有「手动覆盖运行时人设」这条维护路径，控制台把它做成一步：
/// 落盘前先按 `<名字>.md.backup-<日期>-<时分>` 存一份旧的，与手工做法一字不差。
/// 上限 64 KB——它们是提示词，不是日记，超过这个体积模型也读不完。
async fn write_ambient_source(
    State(_console): State<Arc<Console>>,
    Json(body): Json<Source>,
) -> Response {
    let file = match body.name.as_str() {
        "persona" => "persona.md",
        "self" => "self.md",
        other => {
            return bad(format!(
                "不认识的文本「{other}」；只有 persona 与 self 两份"
            ));
        }
    };
    if body.text.len() > 64 * 1024 {
        return bad("太长了；这两份是提示词，上限 64 KB");
    }
    let Ok(dir) = crate::plugins::get_data_dir("ambient").await else {
        return bad("读不到 data/ambient，搭话插件还没有初始化过");
    };
    let path = dir.join(file);
    if let Ok(previous) = tokio::fs::read_to_string(&path).await
        && !previous.is_empty()
    {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M");
        let backup = dir.join(format!("{file}.backup-{stamp}"));
        if let Err(error) = write_atomic_async(backup, previous.into_bytes()).await {
            return bad(format!("备份失败，没有覆盖原文件：{error}"));
        }
    }
    match write_atomic_async(path, body.text.into_bytes()).await {
        Ok(()) => Json(json!({
            "message": format!("已保存 {file}；下一轮对话生效，旧的那份留在同目录的 backup 里。")
        }))
        .into_response(),
        Err(error) => bad(format!("写入失败：{error}")),
    }
}

// ==================== 各插件的群聊范围 ====================

/// 参与群聊范围判定的插件，与它们现在的两张名单。
///
/// 只列 `scoped` 的插件：元事件过滤、日志、消息记录这类必须看到每条消息的，
/// 或控制台、ctl 这种不面向群聊的，摆进来只会让人以为给它们配名单有用。
async fn channels(State(console): State<Arc<Console>>) -> Response {
    let config = console.ctx().config.read().unwrap();
    let sections: Vec<Value> = crate::plugins::help::sections()
        .iter()
        .map(|section| {
            json!({
                "code": section.code,
                "name": section.name,
                "short": section.short,
                "en": section.en,
                "icon": section.icon,
                "hint": section.hint,
            })
        })
        .collect();
    let plugins: Vec<Value> = get_plugins()
        .iter()
        .filter(|plugin| plugin.scoped)
        .map(|plugin| {
            let policy = config.channel(plugin.name);
            json!({
                "name": plugin.name,
                "display": plugin.display_name,
                "section": plugin.section,
                "rank": plugin.rank,
                "summary": plugin.summary,
                "keywords": plugin.keywords,
                "on": crate::plugins::enabled(&config, plugin.name),
                "white": policy.map(|policy| policy.white.clone()).unwrap_or_default(),
                "black": policy.map(|policy| policy.black.clone()).unwrap_or_default(),
            })
        })
        .collect();
    Json(json!({
        "plugins": plugins,
        "sections": sections,
        "global": config.global_filter,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ChannelEdits {
    /// 一次要改的几段。只给 `white` 或只给 `black` 时，另一张名单保持原样。
    changes: Vec<ChannelEdit>,
}

#[derive(Deserialize)]
struct ChannelEdit {
    plugin: String,
    #[serde(default)]
    white: Option<Vec<String>>,
    #[serde(default)]
    black: Option<Vec<String>>,
}

/// 一张名单怎么收：归一化（全角、空格、引号、「群号：」标签都抹平）、去空、去重。
/// 上限 500 个：再多也读不完，只会让一次请求与每次判定都变慢。
fn tidy_channel_ids(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        let id = crate::plugins::normalize_id(id);
        if !id.is_empty() && !out.contains(&id) {
            out.push(id);
        }
        if out.len() >= 500 {
            break;
        }
    }
    out
}

/// 改一批插件的群聊范围。写入仍走 `ctl::change`：一次校验、一次落盘、失败不动内存，
/// 与群里敲 `/ctl scope` 是同一件事的两种按键。
async fn save_channels(
    State(console): State<Arc<Console>>,
    Json(body): Json<ChannelEdits>,
) -> Response {
    if body.changes.is_empty() {
        return bad("没有要改的内容");
    }
    if body.changes.len() > 200 {
        return bad("一次改太多了，最多 200 个插件");
    }
    // 先把每一项都核对、收成最终要写的样子：插件存不存在、参不参与判定、名单归一化。
    // 真正的合并放进 `ctl::change` 的闭包里做——那里拿着写锁，读到的就是最新的一份，
    // 不会把两次几乎同时的保存后写的那份覆盖掉先写的。
    let mut edits = Vec::new();
    let mut names = Vec::new();
    for change in &body.changes {
        let Ok(plugin) = crate::plugins::ctl::resolve(&change.plugin) else {
            return bad(format!("没有「{}」这个插件", change.plugin));
        };
        if !plugin.scoped {
            return bad(format!(
                "「{}」不参与群聊范围：它是框架或数据源插件，必须看到每条消息",
                plugin.display_name
            ));
        }
        edits.push((
            plugin.name.to_string(),
            change.white.as_deref().map(tidy_channel_ids),
            change.black.as_deref().map(tidy_channel_ids),
        ));
        names.push(plugin.display_name.to_string());
    }
    let message = if names.len() == 1 {
        format!("已保存「{}」的群聊范围", names[0])
    } else {
        format!("已保存 {} 个插件的群聊范围：{}", names.len(), names.join("、"))
    };
    let result = crate::plugins::ctl::change(&console.local(), |config| {
        for (name, white, black) in &edits {
            let before = config.channels.get(name).cloned().unwrap_or_default();
            let white = white.clone().unwrap_or(before.white);
            let black = black.clone().unwrap_or(before.black);
            if white.is_empty() && black.is_empty() {
                config.channels.remove(name);
            } else {
                config
                    .channels
                    .insert(name.clone(), crate::plugins::ChannelConfig { white, black });
            }
        }
        Ok(message.clone())
    })
    .await;
    match result {
        Ok(message) => {
            let config = console.ctx().config.read().unwrap();
            let plugins: Vec<Value> = get_plugins()
                .iter()
                .filter(|plugin| plugin.scoped)
                .map(|plugin| {
                    let policy = config.channel(plugin.name);
                    json!({
                        "name": plugin.name,
                        "white": policy.map(|policy| policy.white.clone()).unwrap_or_default(),
                        "black": policy.map(|policy| policy.black.clone()).unwrap_or_default(),
                    })
                })
                .collect();
            Json(json!({ "message": message, "plugins": plugins })).into_response()
        }
        Err(message) => bad(message),
    }
}

// ==================== 接入与全局 ====================

/// 框架级的几项：连哪几个实现端、指令前缀、全局群名单、浏览器路径。
///
/// 它们不在任何一个插件的配置里（`AppConfig` 的具名字段，不是 `plugins` 那棵
/// 展开的表），所以 `/ctl` 够不着——一个只带图形界面的设备上，够不着就等于
/// 装不起来。这一组接口补的就是这个缺口，写入照旧走 `ctl::change`。
async fn settings(State(console): State<Arc<Console>>) -> Response {
    let config = console.ctx().config.read().unwrap();
    let bots: Vec<Value> = config
        .bots
        .iter()
        .map(|bot| {
            json!({
                "enabled": bot.enabled,
                "protocol": bot.protocol,
                "url": bot.url.clone().unwrap_or_default(),
                "module": bot.module,
                "has_token": bot
                    .access_token
                    .as_deref()
                    .is_some_and(|token| !token.is_empty()),
            })
        })
        .collect();
    Json(json!({
        "command_prefix": config.command_prefix,
        "browser_path": config.browser_path.clone().unwrap_or_default(),
        "global_filter": config.global_filter,
        "bots": bots,
        "connections_pending": config.bots != console.startup_bots,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct BotEdit {
    /// 要改的是第几条；不给就是新增。
    index: Option<usize>,
    /// 新增连接时可选择跟随本机知弦或知言；编辑已有连接不改变其类型。
    module: Option<String>,
    /// 删掉这一条。
    #[serde(default)]
    remove: bool,
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    url: String,
    /// 不给（或只给空白）表示「不动原来那个」：页面上读到的永远是隐去后的样子，
    /// 「没写字」只能当「别动它」。
    #[serde(default)]
    access_token: Option<String>,
    /// 把已设的令牌清掉（改成不鉴权）。要明说，不能靠留空——留空是「不动」。
    #[serde(default)]
    clear_token: bool,
}

async fn save_bot(State(console): State<Arc<Console>>, Json(body): Json<BotEdit>) -> Response {
    let result = crate::plugins::ctl::change(&console.local(), |config| {
        if body.remove {
            let index = body.index.ok_or("要删哪一条？")?;
            if index >= config.bots.len() {
                return Err("这一条已经不在列表里了，刷新一次看看".into());
            }
            config.bots.remove(index);
            return Ok("已删掉这条连接；改动在下次启动后生效。".to_string());
        }

        let protocol = body.protocol.trim();
        if !["satori", "console"].contains(&protocol) {
            return Err(format!(
                "不认识的协议「{protocol}」；现在只有 satori 与 console"
            ));
        }
        let url = body.url.trim();
        // 跟随模块的那几条可以不写地址（端口与令牌从模块设置里现读）。
        let module = if let Some(index) = body.index {
            config.bots.get(index).and_then(|bot| bot.module.clone())
        } else if let Some(module) = body.module.as_deref() {
            if !matches!(module, "satori_qq" | "satori_wx") {
                return Err("本机模块只能选知弦（QQ）或知言（微信）".into());
            }
            if config.bots.iter().any(|bot| bot.module.as_deref() == Some(module)) {
                return Err("该本机模块已有连接，请展开原来的连接修改".into());
            }
            Some(module.to_string())
        } else {
            None
        };
        if module.is_some() && protocol != "satori" {
            return Err("本机知弦、知言连接必须使用 Satori 协议".into());
        }
        if protocol == "satori" && url.is_empty() && module.is_none() {
            return Err("Satori 要填实现端地址，例如 http://127.0.0.1:3001".into());
        }

        let token = body
            .access_token
            .as_ref()
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty());
        let entry = |previous: Option<&crate::config::BotConfig>| crate::config::BotConfig {
            enabled: body.enabled,
            protocol: protocol.to_string(),
            module: module.clone(),
            url: (!url.is_empty()).then(|| url.to_string()),
            // 页面读不到原来的令牌，所以「没写字」当「别动它」处理；清掉要明说。
            access_token: if body.clear_token {
                None
            } else {
                token
                    .clone()
                    .or_else(|| previous.and_then(|bot| bot.access_token.clone()))
            },
        };

        if let Some(index) = body.index {
            let previous = config.bots.get(index);
            if previous.is_none() {
                return Err("这一条已经不在列表里了，刷新一次看看".into());
            }
            let entry = entry(previous);
            config.bots[index] = entry;
            Ok("已保存这条连接；改动在下次启动后生效。".to_string())
        } else {
            config.bots.push(entry(None));
            Ok("已加一条连接；改动在下次启动后生效。".to_string())
        }
    })
    .await;
    match result {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

#[derive(Deserialize)]
struct GlobalEdit {
    command_prefix: Vec<String>,
    #[serde(default)]
    browser_path: String,
    global_filter: crate::config::GlobalFilterConfig,
}

async fn save_global(
    State(console): State<Arc<Console>>,
    Json(body): Json<GlobalEdit>,
) -> Response {
    if !body.command_prefix.is_empty()
        && body
            .command_prefix
            .iter()
            .all(|prefix| prefix.trim().is_empty())
    {
        // 空数组是合法的（无前缀），但一条空串只会在匹配时添乱。
        return bad("前缀写空串没有意义；不带前缀请用空数组 []");
    }
    let result = crate::plugins::ctl::change(&console.local(), |config| {
        config.command_prefix = body
            .command_prefix
            .iter()
            .map(|prefix| prefix.trim().to_string())
            .filter(|prefix| !prefix.is_empty())
            .collect();
        let path = body.browser_path.trim();
        config.browser_path = (!path.is_empty()).then(|| path.to_string());
        config.global_filter = crate::config::GlobalFilterConfig {
            blacklist: tidy_ids(&body.global_filter.blacklist),
            whitelist: tidy_ids(&body.global_filter.whitelist),
            ..body.global_filter.clone()
        };
        Ok("已保存全局设置；前缀与名单下一条消息生效，浏览器路径下次启动生效。".to_string())
    })
    .await;
    match result {
        Ok(message) => Json(json!({ "message": message })).into_response(),
        Err(message) => bad(message),
    }
}

/// 名单去掉首尾空白、空串与重复项，顺序照旧——页面之外（`curl`、脚本）也能写这个接口。
fn tidy_ids(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids.iter().map(|id| id.trim()).filter(|id| !id.is_empty()) {
        if !out.iter().any(|known| known == id) {
            out.push(id.to_string());
        }
    }
    out
}

#[derive(Deserialize, Default)]
struct RosterQuery {
    /// 带上它（值不拘）就绕过缓存，重新问一遍实现端。
    refresh: Option<String>,
}

// ==================== 外观 ====================

/// 控制台的主题：种子色、配色方案、明暗与对比度。存在 `data/console/theme.json`，
/// 换一台设备打开也是同一个样子；字号是各设备自己的，只在浏览器里记。
/// 配色由页面自己算（`res/console/theme.js`），这里只存四个选择、只认白名单里的值。
#[derive(Deserialize, serde::Serialize)]
struct Theme {
    seed: String,
    variant: String,
    mode: String,
    contrast: String,
}

const THEME_VARIANTS: [&str; 7] = [
    "fidelity",
    "tonal",
    "vibrant",
    "expressive",
    "content",
    "neutral",
    "monochrome",
];

impl Theme {
    fn check(&self) -> Result<(), &'static str> {
        let seed = self.seed.strip_prefix('#').unwrap_or("");
        if seed.len() != 6 || !seed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("主题色要写成 #RRGGBB 这样的六位十六进制");
        }
        if !THEME_VARIANTS.contains(&self.variant.as_str()) {
            return Err("没有这种配色方案");
        }
        if !["system", "light", "dark"].contains(&self.mode.as_str()) {
            return Err("明暗只能是跟随系统、浅色或深色");
        }
        if !["system", "standard", "medium", "high"].contains(&self.contrast.as_str()) {
            return Err("对比度只能是跟随系统、标准、中或高");
        }
        Ok(())
    }
}

async fn theme_path() -> Option<std::path::PathBuf> {
    crate::plugins::get_data_dir("console")
        .await
        .ok()
        .map(|dir| dir.join("theme.json"))
}

/// 没存过就是 `null`：页面按内置的默认主题画，不必知道默认值是什么。
async fn theme() -> Response {
    let Some(path) = theme_path().await else {
        return Json(Value::Null).into_response();
    };
    let saved = tokio::fs::read(&path)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Theme>(&bytes).ok())
        .filter(|theme| theme.check().is_ok());
    Json(json!(saved)).into_response()
}

async fn save_theme(Json(body): Json<Theme>) -> Response {
    if let Err(message) = body.check() {
        return bad(message);
    }
    let Some(path) = theme_path().await else {
        return bad("数据目录不可写，主题没能保存");
    };
    let mut theme = body;
    theme.seed = theme.seed.to_ascii_lowercase();
    match write_atomic_async(path, serde_json::to_vec_pretty(&theme).unwrap_or_default()).await {
        Ok(()) => Json(json!(theme)).into_response(),
        Err(error) => bad(format!("主题没能保存：{error}")),
    }
}

/// 已加入的群：给名单编辑器「从已加入的群里选」用，也用来把名单里的群号翻成群名。
async fn groups(Query(query): Query<RosterQuery>) -> Response {
    roster(Roster::Groups, query).await
}

/// 好友：给私聊对象的名单（资讯推送的私聊目标、管理员……）挑人、把账号翻成昵称用。
async fn friends(Query(query): Query<RosterQuery>) -> Response {
    roster(Roster::Friends, query).await
}

/// 名册现问实现端，所以只有连着的账号才看得到；30 秒内重复打开页面不再重问。
/// `items` 是 `{id, name, alias?, platform}`；`failed` 是没问成的连接数，大于 0 时页面要说明这张表可能不全。
async fn roster(kind: Roster, query: RosterQuery) -> Response {
    const FRESH: std::time::Duration = std::time::Duration::from_secs(30);
    type Cache = std::sync::Mutex<[Option<(std::time::Instant, Value)>; 2]>;
    static CACHE: Cache = std::sync::Mutex::new([None, None]);
    let slot = kind as usize;

    if query.refresh.is_none()
        && let Some((at, cached)) = &CACHE.lock().unwrap()[slot]
        && at.elapsed() < FRESH
    {
        return Json(cached.clone()).into_response();
    }
    let (items, failed) = crate::adapters::satori::list_roster(kind).await;
    let value = json!({ "items": items, "failed": failed });
    // 一条都没问到就不留：连接刚恢复时不该还顶着一张空表。
    if !items.is_empty() {
        CACHE.lock().unwrap()[slot] = Some((std::time::Instant::now(), value.clone()));
    }
    Json(value).into_response()
}

// ==================== 日志 ====================

#[derive(Deserialize, Default)]
struct LogQuery {
    limit: Option<usize>,
}

async fn log_history(
    State(console): State<Arc<Console>>,
    Query(query): Query<LogQuery>,
) -> Response {
    let limit = query
        .limit
        .unwrap_or(super::state::HISTORY_LIMIT)
        .min(super::state::HISTORY_LIMIT);
    Json(json!({ "lines": console.recent(limit) })).into_response()
}

async fn log_stream(State(console): State<Arc<Console>>) -> Response {
    use axum::response::sse::{Event, KeepAlive, Sse};
    use tokio::sync::broadcast::error::{RecvError, TryRecvError};

    // 持同一把日志锁订阅并取快照，避免历史请求与订阅之间漏行或重复。
    let (history, receiver) = console.snapshot();
    let first = futures_util::stream::once(async move {
        Ok::<_, std::convert::Infallible>(
            Event::default()
                .event("snapshot")
                .json_data(json!({ "lines": history }))
                .unwrap_or_default(),
        )
    });
    let stream =
        futures_util::stream::unfold((console, receiver), |(console, mut receiver)| async move {
            let event = match receiver.recv().await {
                Ok(entry) => {
                    // 手机上把高密度日志合成一批，减少网络唤醒与 JS message 事件。
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    let mut entries = vec![entry];
                    let mut snapshot = false;
                    let mut skipped = 0u64;
                    while entries.len() < 128 {
                        match receiver.try_recv() {
                            Ok(entry) => entries.push(entry),
                            Err(TryRecvError::Lagged(dropped)) => {
                                let (history, fresh) = console.snapshot();
                                receiver = fresh;
                                entries = history;
                                snapshot = true;
                                skipped = dropped;
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                    Event::default()
                        .event(if snapshot { "snapshot" } else { "batch" })
                        // 落后时把落下的行数一并报上去，页面在状态行上写明，
                        // 「不静默跳行」才是真的（缓冲本身只有 HISTORY_LIMIT 行）。
                        .json_data(json!({ "lines": entries, "dropped": skipped }))
                        .unwrap_or_default()
                }
                // 消费者跟不上时补一份有界快照，不能静默漏掉错误日志。
                Err(RecvError::Lagged(dropped)) => {
                    let (history, fresh) = console.snapshot();
                    receiver = fresh;
                    Event::default()
                        .event("snapshot")
                        .json_data(json!({ "lines": history, "dropped": dropped }))
                        .unwrap_or_default()
                }
                Err(RecvError::Closed) => return None,
            };
            Some((
                Ok::<_, std::convert::Infallible>(event),
                (console, receiver),
            ))
        });
    Sse::new(futures_util::StreamExt::chain(first, stream))
        .keep_alive(KeepAlive::new().interval(std::time::Duration::from_secs(20)))
        .into_response()
}

// ==================== 命令 ====================

#[derive(Deserialize)]
struct Command {
    input: String,
}

/// 把一行 `/ctl` 命令喂给同一套执行器，回执原样带回来。
///
/// 只走 `ctl`：它管的是本机配置，不往群里发消息。要触发别的东西请回群里或者用
/// agent 房间——这个面板不该长成第二个消息入口。
async fn command(State(console): State<Arc<Console>>, Json(body): Json<Command>) -> Response {
    let input = body.input.trim().trim_start_matches('/').to_string();
    if input.is_empty() {
        return bad("写点什么再回车；例如 list、show ambient、diff oai");
    }
    match crate::plugins::ctl::execute(&console.local(), &input).await {
        Ok(output) => Json(json!({ "message": output.text })).into_response(),
        Err(message) => bad(message),
    }
}

// ==================== 重启 ====================

/// 总览页那颗「重启」按钮。
///
/// 与 `/restart` 指令、每日定时重启共用同一条请求：防抖标记在这里只读，
/// 真正的置位与清理仍由 `restart::do_restart` 与主循环负责。延一小会儿
/// 再喊，好让这条回执先写回浏览器；页面随后会自己轮询到新进程。
async fn restart(State(console): State<Arc<Console>>) -> Response {
    let delay = std::time::Duration::from_millis(1200);
    match crate::plugins::restart::request_now(&console.local(), "控制台", delay) {
        Ok(()) => Json(json!({
            "message": "正在重启，本页会在就绪后自动恢复",
            "delay": delay.as_secs_f64(),
        }))
        .into_response(),
        Err(message) => bad(message),
    }
}

// ==================== 停止 ====================

#[derive(Deserialize)]
struct PowerRequest {
    /// `bot` = 只停机器人；`all` = 连管理面板与开机守护一起停。
    scope: String,
}

/// 总览页那颗「停止」。回执照写，动作交给管理命令（见 [`super::power`]）——它比回执
/// 晚一步动手，停的就是机器人自己也不会把这句话截断。
async fn power(Json(body): Json<PowerRequest>) -> Response {
    let action = match body.scope.as_str() {
        "bot" => super::power::Action::Stop,
        "all" => super::power::Action::Halt,
        _ => return bad("停法只有 bot（只停机器人）与 all（全面停止）两种"),
    };
    if !super::power::available() {
        return super::server::fail(
            StatusCode::CONFLICT,
            "这个进程不归管理命令管（cargo run 起来的），停它请回终端按 Ctrl+C",
        );
    }
    match super::power::spawn(action) {
        Ok(()) => (
            StatusCode::ACCEPTED,
            Json(json!({
                "message": action.message(),
                "scope": body.scope,
                "delay": super::power::GRACE_SECONDS,
            })),
        )
            .into_response(),
        Err(super::power::SpawnError::Busy) => {
            super::server::fail(StatusCode::CONFLICT, "上一个操作还没结束，稍等一下")
        }
        Err(super::power::SpawnError::Unavailable(why)) => {
            super::server::fail(StatusCode::INTERNAL_SERVER_ERROR, &why)
        }
    }
}

#[derive(Deserialize)]
struct UpdateQuery {
    #[serde(default)]
    force: bool,
}

/// 有没有新版本。查询结果缓存半小时（`?force=true` 立即再查），页面打开时问一下就够。
async fn update_info(Query(query): Query<UpdateQuery>) -> Response {
    let current = crate::release::VERSION;
    if !crate::release::managed() {
        return Json(json!({ "current": current, "managed": false, "latest": null })).into_response();
    }
    let age = if query.force {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_mins(30)
    };
    match crate::release::check_cached(age).await {
        Ok(latest) => Json(json!({
            "current": current,
            "managed": true,
            "latest": latest.map(|release| json!({ "version": release.version, "notes": release.notes })),
        }))
        .into_response(),
        Err(error) => Json(json!({
            "current": current,
            "managed": true,
            "latest": null,
            "error": format!("{error:#}"),
        }))
        .into_response(),
    }
}

/// 立即更新：下载、校验、换上，随后重启（页面按启动时间变了来判断回来了没有）。
async fn update_apply(State(console): State<Arc<Console>>) -> Response {
    match crate::plugins::restart::update_now(&console.local()).await {
        Ok(message) => Json(json!({ "message": message, "delay": 1.5 })).into_response(),
        Err(message) => bad(message),
    }
}

/// 同一遍读取参考文件里的说明与顺序。只给当前插件分配路径和说明，
/// 注释直接借用内嵌文本。表头前的注释属于即将开始的分组。
fn field_reference(plugin: &str) -> (std::collections::BTreeMap<String, String>, Vec<String>) {
    let mut help = std::collections::BTreeMap::new();
    let mut order = Vec::new();
    let mut push = |path: String| {
        if !order.contains(&path) {
            order.push(path);
        }
    };
    let mut section = None;
    let mut comments = Vec::new();
    for line in include_str!("../../../../config.example.toml").lines().map(str::trim) {
        if let Some(comment) = line.strip_prefix("# ") {
            if !comment.starts_with('=') {
                comments.push(comment);
            }
            continue;
        }
        let path = if line.starts_with('[') {
            section = line.trim_matches(['[', ']']).strip_prefix(plugin)
                .filter(|rest| rest.is_empty() || rest.starts_with('.'))
                .map(|rest| rest.trim_start_matches('.'));
            section.filter(|path| !path.is_empty()).map(str::to_owned)
        } else if let Some(prefix) = section
            && !line.starts_with('#')
            && let Some((key, _)) = line.split_once('=')
        {
            let key = key.trim();
            Some(if prefix.is_empty() { key.to_owned() } else { format!("{prefix}.{key}") })
        } else {
            None
        };
        if let Some(path) = path {
            if let Some(text) = tidy_help(&comments) {
                help.insert(path.clone(), text);
            }
            push(path);
        }
        comments.clear();
    }
    // 映射表里一项的字段（`表.*.字段`）配置参考里没有，按中文名表的先后排。
    for (path, _) in label_list(plugin) {
        if path.contains(".*.") {
            push((*path).to_string());
        }
    }
    (help, order)
}

/// 说明拼好以后的收尾：示例配置抽走了，留下的「例如……：」就没了下文，一并剪掉。
fn tidy_help(lines: &[&str]) -> Option<String> {
    let text = lines
        .iter()
        .filter(|line| !example_line(line))
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let text = match text.strip_suffix('：').or_else(|| text.strip_suffix(':')) {
        Some(head) => match head.rfind("例如") {
            Some(at) => format!("{}。", head[..at].trim_end_matches([' ', '，', ',', '。'])),
            None => text,
        },
        None => text,
    };
    let text = text.trim().to_string();
    (!text.is_empty() && text != "。").then_some(text)
}

/// 注释里的示例配置（`# [x.y]`、`# key = 值`），不是给人读的说明。
fn example_line(line: &str) -> bool {
    let line = line.trim_start_matches(['#', ' ']);
    line.starts_with('[')
        || line
            .split_once(" = ")
            .is_some_and(|(key, _)| {
                // 带引号的键（`"群规" = …`）也是示例；说明文字里的「留空 = 不发」不是。
                let quoted = key.len() > 2 && key.starts_with('"') && key.ends_with('"') && !key[1..key.len() - 1].contains('"');
                quoted || (!key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.'))
            })
}

/// 单选与多选共用的选项元数据。数字选项也走这里，前端不必按字段名猜画质或星期。
fn field_options(plugin: &str, value: &Toml) -> std::collections::BTreeMap<String, Vec<Value>> {
    fn visit(
        plugin: &str,
        value: &Toml,
        prefix: &str,
        out: &mut std::collections::BTreeMap<String, Vec<Value>>,
    ) {
        if let Some(table) = value.as_table() {
            for (key, value) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                let mut choices: Vec<Value> = match (plugin, path.as_str()) {
                    ("ambient", "talk") => ["quiet", "normal", "lively"].into_iter().map(Value::from).collect(),
                    ("ambient", "world.sex") => ["male", "female"].into_iter().map(Value::from).collect(),
                    ("video_parse", "prefer_quality") => [80, 64, 32, 16].into_iter().map(Value::from).collect(),
                    ("lurker", "auto.weekdays") | ("ambient", "peak.weekdays") => {
                        (1..=7).map(Value::from).collect()
                    }
                    _ => crate::plugins::ctl::options(plugin, &path)
                        .iter()
                        .map(|option| Value::from(*option))
                        .collect(),
                };
                // 卡片主题仍认得旧别名，但选择器只摆自动 / 浅色 / 深色三种含义不同的取值。
                if (plugin, path.as_str()) == ("ai_news", "card_theme") {
                    choices.retain(|choice| matches!(choice.as_str(), Some("auto" | "light" | "dark")));
                }
                if !choices.is_empty() {
                    out.insert(path.clone(), choices);
                }
                visit(plugin, value, &path, out);
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    visit(plugin, value, "", &mut out);
    out
}
