# 知微（acumen）

群聊机器人。经 Satori 接入 QQ 和微信，用插件提供 AI 对话、群管与媒体处理。

## 安装

一台已 root（KernelSU）的安卓手机，装好[知弦（satori-qq）](https://github.com/araea/satori-qq)模块并登录 QQ。在 Termux 里运行：

```sh
curl -fsSL https://120.26.241.127/bot-updates/acumen/latest/install.sh | bash
```

国内网络优先走阿里云镜像；镜像不可达时安装脚本会回退到 GitHub 与内置加速站。也可以从 [GitHub 发布页](https://github.com/araea/acumen/releases/latest) 取得原版 `install.sh`。默认装到 `~/acumen`，换目录加 `ACUMEN_HOME`（例如 `curl … | ACUMEN_HOME=$HOME/dev/acumen bash`）。校验、依赖、升级与状态查看见[安装与运行](docs/install.md)。

装了[知言（satori-wx）](https://github.com/araea/satori-wx)的，同时接入微信。端口与令牌不用填，跟随知弦模块的设置。要在手机上把纸单整批送华为打印，另装[知微打印](https://github.com/araea/zhimei-print/releases/latest)。

## 使用

| 命令 | 用途 |
| --- | --- |
| `acumen` | 启动并打开控制台；已在运行就只打开控制台 |
| `acumen stop` | 停止机器人（管理面板留着，随时能再启动） |
| `acumen stop --all` | 连管理面板与开机守护一起停 |
| `acumen restart` | 重启 |
| `acumen status` | 运行状态与连接情况 |
| `acumen log` | 实时日志，`Ctrl+C` 退出 |
| `acumen update` | 更新到最新版本 |
| `acumen help` | 全部命令 |

控制台默认在 `http://127.0.0.1:7800`（`acumen ui` 打开），知微停着时也能启动、停止、重启与更新。插件配置、搜索与「只看已改」见[控制台](docs/console.md)。

每个插件在哪些群生效，去「设置 → 范围」配置；群里的 `/ctl scope <插件> white 群号` 改的是同一处。QQ 里发 `/help` 看插件总览卡片，`/help <插件名>` 看详情，`/help 指令` 查全部指令索引，`/help <关键词>` 直接搜指令；`/ctl` 看插件状态、开关与配置。要让群管理员也能改配置，在插件页把 QQ 号加进 `admins`。

## 功能

- AI 对话与群聊搭话：默认模型 `deepseek/deepseek-flash`、默认思考强度拉满 `max`（`房间%思考 max` 可逐间改，控制台「智能对话 → 管理」也能选，详见[智能体房间](docs/agent.md)）；内置房间「管家大人」会用终端与联网，自建房间默认只聊天、按需开工具；全量档房间能用 `satori_context` 看现场，能翻本机与协议实现端整段聊天记录（QQ 本地全文索引 / 微信消息库），并通过 `satori_api` 查目录调用实现端声明的全部标准与扩展接口（群文件、成员、好友、收藏表情、截图、语音转文字等）；搭话默认关着，号主在群里发 `/搭话 开` / `/搭话 关`，人设、沙盒世界与判定见[群聊搭话](docs/ambient.md)，费用与封顶见[搭话的成本](docs/ambient-cost.md)。
- AI 资讯：AIHOT 实时快报、热点事件、日报 / 周报 / 月报、模型榜与关键词检索；引用资讯卡片回序号提取链接。
- 群管：违禁词、自动回复、潜水清理、入群欢迎、验证留档复核（[说明](docs/welcome-review.md)）、群精华、群头衔。
- 媒体：多平台视频解析（[支持平台与依赖](docs/video-parse.md)）、点歌、二维码识别与生成、Markdown 转图、网页截图（同一会话重复链接自动去重，见[网页截图](docs/webshot.md)）。
- 直播：抖音开播、下播提醒，可另推手机通知栏（[设置](docs/stream-alert.md)）。
- 群统计与词云。
- [GLES 远天排序台](docs/gles.md)：待办看板、定向推送、拼码与新单提醒、交班，以及与[知微打印](docs/print.md)配合的纸单、打印包与新单通知。

AI 功能要自备模型服务密钥。默认预设 DeepSeek 官方：在任意对话里发 `oai deepseek sk-…` 接上，判定、发言、联网与点歌就能跑；其它供应商在控制台的「插件 → 智能对话 → 供应商与模型」里配置。

频道 ID 查询与定向推送见[频道与推送](docs/channels.md)。完整配置在控制台内。

## 卸载

```sh
acumen uninstall          # 保留配置与数据
acumen uninstall --purge  # 一起删除
```

## 限制

只提供安卓 Termux（arm64）的发布版。全量档房间的终端工具不是沙箱，有 Termux 账户的权限。AI 生图、生歌和生视频依赖外部服务，可能产生费用。

更新记录见 [CHANGELOG.md](CHANGELOG.md)。
