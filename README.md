# 知微 Acumen

知微是常驻 Android Termux 的群聊机器人：通过 Satori 接入 QQ / 微信，把插件、AI 房间、订阅推送、后台任务与本机 Web 控制台装进一个可恢复、可热更新的单实例。日常用一个 `acumen` 命令管理。

## 日常使用

| 命令 | 作用 |
| --- | --- |
| `acumen open` | 查看状态并打开 Web 控制台 |
| `acumen status` · `start` · `stop` · `restart` | 运行状态、启停与重启 |
| `acumen logs [功能] [-f]` | 查看宿主/插件日志（自动脱敏） |
| `acumen doctor` · `verify` | 环境诊断、迁移数据只读核验 |
| `acumen update [check\|apply]` | 检查并应用兼容更新 |
| `acumen config show\|set\|unset\|validate\|backups\|restore\|diff` | 统一配置（与 Web、`config.toml` 同源） |
| `acumen console [path]` | 打开控制台 / 查看地址文件路径（口令不回显） |

桌面快捷指令（`~/.shortcuts`，Termux:Widget）：知微 启动、停止、重启、状态、状态并打开控制台、打开控制台、日志、检查更新、Doctor。

生产实例位于 `~/dev/acumen3`（runit 服务 `acumen3`，配置 `~/dev/acumen3/config.toml`）。Web 控制台只监听本机回环地址，完整地址与口令保存在 `state/console-url.txt`，由 `acumen open` 直接打开。

## 能做什么

- **群聊与群管**：关键词防护、防撤回与撤回跟随、自动回复、精华与头衔、潜水清理、入群欢迎（含配图图库与编辑器）。
- **AI 房间**：多模型供应商、默认模型与高峰切换、房间对话与后台任务、联网搜索、AI 资讯卡片与 OAI 房间/收件箱面板。
- **仓库与打印**：GLES 排序单、看板件配送单、纸单目录与打印包，统计与排序速查卡片图。
- **内容与媒体**：视频解析（B 站等原生链路）、点歌、GIF / 表情 / 切图 / 词云 / 二维码、Markdown 转图与网页截图。
- **运行与维护**：统一配置中心、实时日志、审计、配置备份与恢复、迁移核验、插件独立版本与热更新、后台任务。

逐插件能力与已知边界见 [进度与边界](docs/v3/PROGRESS.md)、[GLES](docs/v3/GLES.md)、[视频解析](docs/v3/VIDEO_PARSE.md)、[控制台](docs/v3/CONSOLE.md)、[OAI](docs/v3/OAI.md)、[群聊搭话](docs/v3/AMBIENT.md)、[点歌](docs/v3/SONG.md)、[自动回复](docs/v3/AUTOREPLY.md)。

## 开发

仓库是 Rust 虚拟工作区：默认只构建宿主 `acumen2`，业务插件是独立的签名原生可执行包。

```sh
cargo build --locked --workspace
cargo test --locked --workspace
python3 scripts/v3/run_suite.py            # 并行回归验收
target/debug/acumen2 dev <功能>            # 隔离实例 + 热更 + 模拟 Satori
```

宿主与开发命令（`acumen2`）：`serve --root <实例>`、`install <包.apkg>` / `remove` / `enable` / `lock` / `rollback`、`update check|apply|catalog|settings`、`repo init|publish`、`assets pack|install`、`migrate --plan|--apply|--verify|--rollback`、`dev <功能>` / `new-plugin <名>`、`replay`。完整说明见 [发布与 TUF](docs/v3/RELEASE.md)、[协议](docs/v3/PROTOCOL.md)、[SDK](docs/v3/SDK.md)、[测试](docs/v3/TESTS.md)。

唯一必须维护与验收的平台是 **Android Termux**（`android/aarch64/termux`）；Linux / macOS / Windows 按需本机编译，不设云端 CI。

## 文档

[进度与边界](docs/v3/PROGRESS.md) · [控制台](docs/v3/CONSOLE.md) · [GLES](docs/v3/GLES.md) · [AI 资讯](docs/v3/AI_NEWS.md) · [OAI](docs/v3/OAI.md) · [视频解析](docs/v3/VIDEO_PARSE.md) · [网页截图](docs/v3/WEBSHOT.md) · [帮助](docs/v3/HELP.md) · [性能](docs/v3/PERFORMANCE.md) · [迁移](docs/v3/MIGRATION.md) · [发布](docs/v3/RELEASE.md) · [协议](docs/v3/PROTOCOL.md) · [SDK](docs/v3/SDK.md) · [测试](docs/v3/TESTS.md) · [变更记录](CHANGELOG.md)
