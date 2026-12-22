mod access;
mod adapters;
mod clock;
mod command;
mod config;
mod db;
mod departures;
mod event;
#[macro_use]
mod log;
mod http;
mod links;
mod maintenance;
mod matcher;
mod message;
mod net;
mod plugins;
mod release;
mod render;
mod requests;
mod scheduler;
mod selection;
mod storage;
mod template;
mod text;

use crate::config::AppConfig;
use crate::event::{BotStatus, Context, EventType};
use crate::matcher::Matcher;
use crate::scheduler::Scheduler;
use cdp_html_shot::Browser;
use futures_util::FutureExt;
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::{Arc, RwLock};
use tokio::fs;
use tokio::signal;
use tokio::sync::Mutex as AsyncMutex;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut console = false;
    let mut options = plugins::console::Options {
        ui: true,
        port: None,
    };
    if let Some(arg) = std::env::args().nth(1)
        && let Some(code) = release::command(&arg).await
    {
        std::process::exit(code);
    }
    // 管理面板：同一个可执行文件的另一种跑法，不连 QQ、不载插件（见 console::panel）。
    if std::env::args().nth(1).as_deref() == Some("--panel") {
        std::process::exit(plugins::console::panel::run().await);
    }
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--console" => console = true,
            // 无图形环境下跑：控制台服务整块不启动，其余一切照旧。
            "--no-ui" => options.ui = false,
            // 临时换一个端口跑，不动 config.toml（端口被占时最省事的一条路）。
            "--ui" => {
                let Some(port) = args.next().and_then(|raw| raw.parse::<u16>().ok()) else {
                    return Err("--ui 后面要跟一个端口号，例如 --ui 7802".into());
                };
                options.port = Some(port);
            }
            "--help" | "-h" => {
                println!(
                    "知微（Acumen） [--console] [--no-ui] [--ui <端口>]\n\
                     --console 临时启用前台控制台，不修改 config.toml；输入 /ctl 查看用法，Ctrl+C 停止。\n\
                     --no-ui   本次启动不开放本机控制台服务（无图形环境用）。\n\
                     --ui      本机控制台换一个端口，只影响本次启动。"
                );
                return Ok(());
            }
            _ => return Err(format!("未知参数：{arg}；使用 --help 查看用法").into()),
        }
    }
    let ui_requested = options.ui;
    plugins::console::set_options(options);
    let config_path = "config.toml";
    release::refresh().await;
    // 先把上一次没来得及收的垃圾扫掉，再开始写新的。
    maintenance::sweep();

    let db = db::init().await.expect("数据库初始化失败");

    // 加载或创建基础配置
    let mut app_config = if Path::new(config_path).exists() {
        let content = fs::read_to_string(config_path).await?;
        match toml::from_str::<AppConfig>(&content) {
            Ok(cfg) => cfg,
            Err(e) => {
                // 如果文件存在但内容为空，使用默认配置
                if content.trim().is_empty() {
                    warn!("配置文件为空，将使用默认配置并重新生成。");
                    AppConfig::default()
                } else {
                    // 如果解析失败（如类型错误），直接报错退出，防止覆盖源文件
                    error!("配置文件 [{}] 解析失败: {}", config_path, e);
                    error!(
                        "请检查配置文件格式是否正确（例如字段类型是否匹配）。程序已停止以保护配置不被覆盖。"
                    );
                    // 显式指定错误类型，帮助编译器推断 main 函数的返回类型
                    let err: Box<dyn std::error::Error + Send + Sync> = Box::new(e);
                    return Err(err);
                }
            }
        }
    } else {
        // 文件不存在，使用默认配置
        AppConfig::default()
    };

    // 动态合并插件默认配置
    let registered_plugins = plugins::get_plugins();
    let original_config = app_config.clone();
    let mut config_dirty = config::migrate_gles(&mut app_config);
    if config_dirty {
        info!("配置迁移：[gles] 已规范为微信消息配置");
    }

    // 旧版把名单写在每个插件自己的表里；搬到顶层 [channels]，控制台才有一处可管。
    if config::migrate_channels(&mut app_config) {
        info!("配置迁移：各插件的 channel 已搬进 [channels]");
        config_dirty = true;
    }

    // 未注册的配置段属于用户数据：保留原文与未知字段，只记录提示，绝不静默删除。
    let valid_plugin_names: HashSet<&str> = registered_plugins.iter().map(|p| p.name).collect();
    let unknown_keys: Vec<String> = app_config
        .plugins
        .keys()
        .filter(|k| !valid_plugin_names.contains(k.as_str()))
        .cloned()
        .collect();

    for key in unknown_keys {
        info!("保留未注册配置段: [{}]（原样保留，不参与本次运行）", key);
    }

    for plugin in registered_plugins {
        let default_config = (plugin.default_config)();

        if let Some(existing_config) = app_config.plugins.get_mut(plugin.name) {
            // 配置已存在：把默认值里新增的字段补进来，嵌套表里的也补。
            if let toml::Value::Table(existing_table) = existing_config {
                if (plugin.migrate_config)(existing_table) {
                    info!("配置迁移：[{}] 换成了新版的写法", plugin.name);
                    config_dirty = true;
                }
                config_dirty |= config::fill_missing(existing_table, default_config, plugin.name);
            }
        } else {
            info!("检测到新插件 [{}]，写入默认配置...", plugin.name);
            app_config
                .plugins
                .insert(plugin.name.to_string(), default_config);
            config_dirty = true;
        }
    }

    if config_dirty || !Path::new(config_path).exists() {
        // 先在副本上序列化并重新解析校验，全部通过后才写入磁盘；失败则回退整份配置。
        let rendered = toml::to_string_pretty(&app_config);
        let valid = rendered
            .as_ref()
            .ok()
            .and_then(|text| toml::from_str::<AppConfig>(text).ok())
            .is_some();
        if valid {
            if let Ok(text) = rendered {
                crate::storage::write_atomic_private_async(
                    Path::new(config_path).to_path_buf(),
                    text.into_bytes(),
                )
                .await?;
            }
            if config_dirty {
                info!("配置文件已更新。");
            }
        } else {
            error!("配置迁移结果校验失败，保留原配置不写入磁盘。");
            app_config = original_config;
        }
    }

    // The screenshot dependency panics when Chromium is absent. Browser availability
    // must not prevent text commands, recording and control from starting.
    let browser_init = async {
        match app_config.browser() {
            Some(path) => {
                let _ = Browser::instance_with_path(&path).await;
            }
            None => {
                let _ = Browser::instance().await;
            }
        }
    };
    if !matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(15),
            AssertUnwindSafe(browser_init).catch_unwind()
        )
        .await,
        Ok(Ok(()))
    ) {
        warn!("浏览器不可用，继续启动；帮助可退回文字，截图功能需安装 Chrome/Chromium。");
    }

    // 构建运行时组件
    let shared_config = Arc::new(RwLock::new(app_config.clone()));
    // 初始化调度器
    let scheduler = Arc::new(Scheduler::new());
    // 初始化文件写入锁
    let save_lock = Arc::new(AsyncMutex::new(()));

    // === 触发插件初始化钩子 (生命周期: init) ===
    let shared_config_path: Arc<str> = Arc::from(config_path);
    let system_bot: Arc<BotStatus> = Arc::new(BotStatus {
        adapter: "system".to_string(),
        platform: "internal".to_string(),
        login_user: Default::default(),
    });
    let init_ctx = Context {
        event: EventType::Init,
        config: shared_config.clone(),
        config_save_lock: save_lock.clone(),
        db: db.clone(),
        scheduler: scheduler.clone(),
        matcher: Arc::new(Matcher::new()),
        config_path: shared_config_path.clone(),
        bot: system_bot.clone(),
        agent_command: false,
    };
    plugins::do_init(init_ctx).await?;
    // ==========================================

    // 启动 Bots
    let mut active_bots = 0;
    let headless = !ui_requested || !plugins::enabled(&app_config, "console");
    let mut bot_configs = app_config.bots;
    if console {
        if let Some(bot) = bot_configs.iter_mut().find(|b| b.protocol == "console") {
            bot.enabled = true;
        } else {
            bot_configs.push(config::BotConfig {
                protocol: "console".into(),
                ..Default::default()
            });
        }
    }
    let mut adapter_tasks = Vec::new();
    for bot_conf in bot_configs {
        // 1. 检查是否启用
        if !bot_conf.enabled {
            if bot_conf.protocol == "satori" {
                info!("Bot (Satori) 已禁用。若需启用请在配置文件中设置 enabled = true。");
            }
            continue;
        }

        // Satori 要么写明实现端地址，要么跟随本机模块；token 可留空（取决于实现端配置）
        if bot_conf.protocol == "satori"
            && bot_conf.url.as_deref().is_none_or(str::is_empty)
            && bot_conf.module.is_none()
        {
            error!("Bot 配置错误: Satori 连接要写 url，或用 module 跟随本机模块");
            continue;
        }

        let Some(adapter) = adapters::find_adapter(&bot_conf.protocol) else {
            error!("Bot 配置了未知的协议 '{}'，跳过。", bot_conf.protocol);
            continue;
        };

        active_bots += 1;
        let bot_shared_cfg = shared_config.clone();
        let bot_scheduler = scheduler.clone();
        let bot_save_lock = save_lock.clone();
        let bot_config_path = shared_config_path.clone();
        let bot_db = db.clone();
        let handler = adapter.handler;
        let protocol_name = bot_conf.protocol.clone();

        let bot_url = bot_conf
            .url
            .clone()
            .filter(|url| !url.is_empty())
            .or_else(|| bot_conf.module.as_ref().map(|m| format!("模块 {m}")))
            .unwrap_or_else(|| "Internal".to_string());

        adapter_tasks.push(tokio::spawn(async move {
            info!("启动适配器 [{}] -> {}", protocol_name, bot_url);
            handler(
                bot_conf,
                bot_shared_cfg,
                bot_db,
                bot_scheduler,
                bot_save_lock,
                bot_config_path,
            )
            .await;
        }));
    }

    info!("激活 Bot 数量: {}。按 Ctrl+C 退出。", active_bots);

    // 显式关闭控制台的部署也能向管理命令报告本次启动成功。
    if headless
        && release::managed()
        && let Ok(dir) = storage::data_path("console")
    {
        let pid = std::process::id().to_string().into_bytes();
        if let Err(error) = storage::write_atomic_private_async(dir.join("headless"), pid).await {
            warn!("写入就绪标记失败：{error}");
        }
    }

    // 等待退出信号 (优雅关闭): 同时监听 SIGINT (Ctrl+C) 与 SIGTERM (kill/systemd stop)
    #[cfg(unix)]
    let restarting = {
        use tokio::signal::unix::{SignalKind, signal as unix_signal};
        let mut sigterm = unix_signal(SignalKind::terminate())?;
        tokio::select! {
            _ = signal::ctrl_c() => {
                info!("收到退出信号 (Ctrl+C)，正在清理资源...");
                false
            }
            _ = sigterm.recv() => {
                info!("收到退出信号 (SIGTERM)，正在清理资源...");
                false
            }
            _ = plugins::restart::wait_request() => true,
        }
    };
    #[cfg(not(unix))]
    let restarting = tokio::select! {
        _ = signal::ctrl_c() => false,
        _ = plugins::restart::wait_request() => true,
    };

    // 执行清理工作 (带超时保护，避免浏览器销毁等操作卡死导致进程挂起)
    let cleanup = async {
        for task in adapter_tasks {
            task.abort();
            let _ = task.await;
        }
        scheduler.shutdown();
        // 沙盒人格、精神头、心思与群窗口先收好，下一次启动从停机的那一刻接着走。
        plugins::ambient::shutdown().await;
        // 先把控制台的监听松掉，让下一次启动立刻能抢到同一个端口。
        plugins::console::shutdown().await;
        let _ = db.close().await;
        Browser::shutdown_global().await;
    };
    if tokio::time::timeout(std::time::Duration::from_secs(25), cleanup)
        .await
        .is_err()
    {
        error!("清理超时 (25s)，强制退出。");
        std::process::exit(1);
    }

    // 退出前强制再保存一次配置，确保万无一失
    let _save_guard = save_lock.lock().await;
    let config_snapshot = if let Ok(guard) = shared_config.read() {
        Some(guard.clone())
    } else {
        error!("无法获取配置锁，跳过保存。");
        None
    };

    if let Some(ref cfg) = config_snapshot {
        if let Err(e) = cfg.save(config_path).await {
            error!("退出前保存配置失败: {}", e);
            if restarting {
                return Err(e);
            }
        } else {
            info!("配置已保存。");
        }
    }

    drop(_save_guard);
    if restarting {
        config_snapshot.ok_or("无法读取配置，重启已取消")?;
        plugins::restart::relaunch()?;
    }

    info!("Bye!");
    Ok(())
}
