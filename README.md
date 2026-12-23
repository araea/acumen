# 知微 Acumen 3.4

群聊机器人。单仓 Rust 虚拟工作区：宿主负责 Satori 协议接入、身份与权限、路由、记录与查询、任务、回执、帮助与管理；业务功能是独立编译、单独签名、按功能选装的跨平台原生可执行包（默认工作区只构建宿主）。3.0 起宿主托管可恢复后台任务（同群慢模型不阻塞交互）、跨语言协议规范与 Go/Python 参考插件、M3E 控制台、离线路由回放、迁移与独立 v3 更新渠道；3.4 发送目标显式绑定平台/类型/会话/登录，调度与回执不再跨平台猜测；ai_news 卡片整页截图完整显示底部引用行；GLES 新单卡以纹样+字标区分黑色基础版与杠P；控制台补齐 ambient 角色/记录页、OAI 模型拉取/Ping、SSE 实时日志与启停确认。

## 维护范围

2026-12-23 起，唯一必须维护与验收的发布目标是 **Android Termux**（`android/aarch64/termux`）：生产 `~/dev/acumen3`、GLES/宿主测试和 TUF 的 Android 目标都要保持可用并上线验证。Linux / macOS / Windows 桌面宿主与插件是附带能力：能构建、能随缘发布即可，不要求每版跟随；桌面 CI 为非阻塞（workflow 中 continue-on-error）、失败/排队取消、缺少桌面目标或桌面目标停留在旧版本，都不阻塞 Android Termux 交付，需要时按需在本机或 CI 单独编译。新功能先保证 Android Termux 构建、`cargo test --locked --workspace`、`tests/v3_gles.py`、生产升级与 TUF Android 目标校验通过。

## 构建与开发

```sh
cargo build                                   # 只构建宿主 acumen2（默认工作区成员）
cargo build -p acumen-echo -p acumen-repeater -p acumen-ai-news
target/debug/acumen2 dev echo                 # 隔离实例 + 模拟 Satori + 热替换 + 实时控制台
```

`dev` 监听插件源码；保存后只检查、构建、签名并换载该包，宿主 PID、二进制与 Satori 连接不变，失败保留上一版。只改 manifest 的帮助/配置说明不触发 Rust 编译；控制台资源直接热加载。实例根与程序版本、工作目录无关（默认 `~/.local/share/acumen2`，可用 `--root` / `ACUMEN2_HOME`）。

## 主要命令

| 命令 | 说明 |
| --- | --- |
| `acumen2 serve --root <实例>` | 启动宿主、Satori 连接、调度器、自动更新与回环控制台 |
| `acumen2 status` / `doctor` / `list` | 运行状态、环境与依赖诊断、已装包 |
| `acumen2 install <包.apkg>` / `install --batch <目录|清单>` / `remove <包>` | 验签安装（支持一次批量安装，1000 包实测 5.6s）、卸载（配置与数据保留） |
| `acumen2 enable <功能>` / `disable <功能>` | 功能开关 |
| `acumen2 lock <包>` / `unlock <包>` / `rollback <包>` | 锁版、回滚 |
| `acumen2 repo init/publish --dir <目录>` | 发布 TUF 元数据与不可变目标 |
| `acumen2 update check/apply/catalog/settings` | 检查、确认更新、目录、自动更新与维护窗口 |
| `acumen2 assets pack/install` | 签名控制台资源包与验签安装 |
| `acumen2 migrate --from <旧实例> --plan` / `--apply <计划>` / `--verify` / `--rollback` | 1.x 与 2.x→3.0 迁移预览、备份切换、幂等校验与回退 |
| `acumen2 legacy status/query/import/verify` | 2.0 实例内对迁移快照 data/legacy/bot.db 的只读统计与按账号查询、幂等导入 messages、逐账号校验 |
| `acumen2 keygen` / `pack` | 生成信任与发布密钥、打包签名 |
| `acumen2 dev <功能> [--dir <项目>]` / `new-plugin <名> [--dir]` | 开发闭环与独立项目模板 |
| `acumen2 replay --events <文件> [--compare <实例>]` | 离线脱敏路由回放与升级前后差异 |

3.x 说明见 [进度](docs/v3/PROGRESS.md)、[GLES](docs/v3/GLES.md)、[视频解析](docs/v3/VIDEO_PARSE.md)、[控制台](docs/v3/CONSOLE.md)、[协议](docs/v3/PROTOCOL.md)、[SDK](docs/v3/SDK.md)、[性能](docs/v3/PERFORMANCE.md)、[迁移](docs/v3/MIGRATION.md)。

## 现状边界

- 已完成并验收：工作区/协议/SDK、按需进程与代次热替换、发送权与回执（失败重试与对账页）、SQLite 历史、Satori 重连与游标、TUF 仓与更新器、一次性定时器、验签控制台资源与 M3E 界面（含签名资源页）、迁移预览/备份/切换/回退、隔离端到端/故障注入与界面检查。
- 已迁移签名插件（28 个）：echo、repeater、ai_news、help、gles、welcome、keyword_guard、anti_recall、stats、channel_info、group_title、essence、sticker、recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot、video_parse、song、oai、ambient。
- 路由与调度：订阅可声明宿主路由条件（command_only、keywords_any/exclude_keywords、media_any、links_only、reply_only、mentions_self、platforms/logins、config_groups_key），宿主按 hook/topic 建原子替换索引；纯命令只投归属插件，观察订阅（observe）进每功能有界 FIFO 队列，慢插件不阻塞主链路。进程预算按内存与已装包数自适应，保留 ACUMEN2_MAX_WORKERS、ACUMEN2_IDLE_TTL_MS、ACUMEN2_OBSERVE_QUEUE、ACUMEN2_OBSERVE_TIMEOUT_MS、ACUMEN2_EVENT_TIMEOUT_MS；同插件并发冷启动合并，换载/禁用/升级/卸载先排空在途 RPC。/api/state 暴露 dispatch/routing/budget 指标。
- 1.x 业务已全部有 3.0 包；管理面 ctl/logger/recorder/restart/meta_filter 由宿主与控制台接管，phone 通知由宿主 notify 覆盖。oai 房间对话已改为宿主可恢复后台任务（打断/追加/取消/重启恢复），web/full 房间已接入联网搜索与网页读取工具（web_search/web_fetch）；ambient 已接高峰模型切换/休眠与确定性世界·心情状态；video_parse 的 B 站取片已支持原生 API（DASH + 安全重定向 + FFmpeg 合流）并保留 yt-dlp 回退；GLES 已在 3.2.0 按 1.x 全量恢复（卡片图/报告/纸单目录/打印包/App 状态联动/控制台面板）；终端/文件工具沙箱、语音视觉/媒体生成、ambient 群管/复盘/扫群、song 登录与更多音源等仍未补齐，清单见 [docs/v3/PROGRESS.md](docs/v3/PROGRESS.md)。3.3.0 起视频解析已按 1.x 全量恢复并修复 B 站链接/小程序卡被截图问题；统一配置入口（Web/CLI/config.toml）带深度脱敏/校验/自动备份/差异回滚，M3E 控制台补齐全部插件配置、设置、日志、审计、迁移核验与备份页；恢复 `acumen` CLI/别名、9 个快捷指令与 root 常驻守护。一键安装与 V1→V3 一键升级按用户要求推迟。生产运行在 ~/dev/acumen3（runit 服务 acumen3）；旧 1.x/2.x 部署已按用户要求清除，回退依靠迁移前备份与版本锁定。

验收脚本：`tests/v3_ai_news.py`、`tests/v3_gles.py`、`tests/v3_console.py`、`tests/v3_cli.py`、`tests/v3_update.py`、`tests/v3_jobs.py`、`tests/v3_protocol.py`、`tests/v3_faults.py`、`tests/v3_tools.py`、`tests/v3_ambient.py`、`tests/v3_migrate.py`、`tests/v3_replay.py`、`tests/v3_sdk_dev.py`、`tests/v3_video.py`、`tests/v3_video_native.py`、`tests/v3_e2e.py`、`tests/v3_features.py`、`tests/v3_page_size.py`、`tests/v3_plugins.py`、`tests/v3_routing.py`，界面验收 `scripts/v3/ui_audit.mjs`、`ui_console_e2e.mjs`、`ui_shots.mjs`；安装性能对比见 `scripts/v3/bench_install.py`、`bench_slow_baseline.py`，数据见 `docs/v3/PERFORMANCE.md`。
