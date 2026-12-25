# 知微 Acumen

知微是常驻 Android Termux 的群聊机器人：通过 Satori 接入 QQ / 微信，把插件、AI 房间、订阅推送、后台任务与本机 Web 控制台装进一个可恢复、可热更新的单实例。日常用一个 `acumen` 命令管理。当前版本 3.17.0（宿主 / 控制台 3.17.0 / 28 个独立签名插件，epoch 1，protocol 2）。

## 一键安装与一键迁移

```sh
# 全新安装（Termux，自动装依赖、验签离线整包、TUF 信任根、runit 常驻、开机守护与快捷方式）
curl -fsSL https://github.com/araea/acumen/releases/latest/download/install.sh | bash

# 指定版本或离线整包（先下载 acumen-v3-3.17.0-offline.tar.gz）
bash install.sh --version 3.17.0 --yes
bash install.sh --offline-tar /path/acumen-v3-3.17.0-offline.tar.gz --yes

# 旧实例（单体旧版或上一代插件版）一条命令迁移并自动核验，失败自动回滚
acumen migrate --from ~/dev/acumen2 --auto
acumen migrate --from <旧实例目录> --dry-run     # 先只读预检
```

Web 控制台「迁移与核验」页内置同一套向导：扫描旧实例 → 大白话预检 → 输入「开始迁移」确认执行与核验 → 一键回滚。为保护运行中的实例，网页向导迁移到新目录并给出切换命令。详见 [docs/MIGRATION.md](docs/MIGRATION.md)。

## 日常使用

| 命令 | 作用 |
| --- | --- |
| `acumen open` | 查看状态并打开 Web 控制台（首次自动记住登录，不回显口令） |
| `acumen start` · `stop` · `restart` · `status` · `service install\|status\|uninstall` | runit 常驻启停、状态与后台服务安装 |
| `acumen console` · `logs` | 打开控制台、查看脱敏日志 |
| `acumen doctor` · `history status\|import\|verify\|archive\|query\|search\|index` | 诊断、历史消息承接、全文检索（`history search 关键词`）与索引维护（`history index [--rebuild]`） |
| `acumen migrate --auto` / `--plan\|--apply\|--verify\|--rollback` | 旧实例一键迁移与核验回滚 |
| `acumen update [check\|apply]` | 从 TUF 更新源检查并应用插件更新 |
| `acumen config show\|set\|unset\|validate\|backups\|diff\|restore` | 与 Web、`config.toml` 同源的统一配置 |

桌面快捷指令（`~/.shortcuts`）：启动、停止、重启、状态、打开控制台、日志、Doctor、检查更新与 acumen-控制台。安装器与开机守护在 `install.sh`、`scripts/keeper.sh`、`scripts/shortcuts/`。

## 能做什么

- **群聊与群管**：关键词防护（规则本/正则/多词全含/停用恢复/试跑/本群与全局规则）、防撤回（原文/媒体/合并转发缓存、保留期、本人与管理员撤回、多目标与专属工作台）、自动回复、真实群头衔（机器人群主写入与显示开关）、潜水清理（分节头像长图与后台分批暂停续跑）、入群欢迎（图库配图与编辑器、入群申请审批与验证留档复核）、统计多指标排行/走势/禁言榜。
- **长期记忆检索**：宿主为全部群聊/私聊历史（百万级消息）建本地 FTS5 + jieba 索引，新消息秒级增量、后台整理不阻塞聊天；控制台「记忆」页即时搜索、按会话/成员/类型/时间筛选、命中高亮与原地展开上下文；CLI `acumen history search`；oai 智能体 `history_search` 工具与 ambient 发言前自动回忆旧事，严格按群/私聊作用域隔离，全程零外部调用与费用。
- **AI 与资讯**：多模型供应商、Midjourney 绘画、AI 房间与后台任务、联网搜索、全量智能体工具链（本地文件/沙箱/群聊查询与动作/长期历史检索/指令代办/定时提醒/手记/委派/插件管理）、共享表情库与头像视觉描述（oai 与 ambient 共用，控制台表情墙可搜索、上传、改标签与删除，贴图按收藏表情子类型发送）、群聊搭话（多模态看图、工具与预算、答疑/新人、自适应与节奏保护、长期回忆注入）、AI 资讯全场景 M3E 卡片图（实时速报、日报/周报/月报、热点榜、模型/价格榜、额度重置；失败回退要点分段，不刷文字墙）。
- **仓库与打印**：GLES 排序单、看板件配送单、纸单目录与打印包、统计速查卡片图。
- **内容与媒体**：视频解析（B 站等原生链路）、点歌、GIF / 表情 / 切图 / 词云 / 二维码、Markdown 转图与网页截图。
- **控制台（WebUI 3.17「石墨 · 纸感」）**：白纸 / 米黄 / 雾灰三张纸与石墨墨色，原色 / 柔和 / 素雅三种克制风格、五枚点缀色；外观与阅读页做减法（纸感主题、风格、点缀色、明暗、字号 upfront，对比度/行距/版心/自选色/图片取色收进「更多自定义」），实时预览、首帧缓存无闪白、主题同步宿主 `state/console-theme.json`。首页石墨墨块 Hero 一屏完整呈现（日期、状态、读数、账号与动态），机器人头像居中安全展示不裁切；顶部图标底板统一高对比语义色（WCAG AA 以上）；移动端底栏只留图标，按住横滑时在底栏上方显示含义提示，不挤压布局；日志、帮助、配置、迁移、回滚、图标（石墨品牌）与 PWA 全面统一。

详细文档：[长期记忆检索](docs/MEMORY_SEARCH.md)、[控制台](docs/CONSOLE.md)、[迁移](docs/MIGRATION.md)、[AI 资讯](docs/AI_NEWS.md)、[帮助](docs/HELP.md)、[GLES](docs/GLES.md)、[视频解析](docs/VIDEO_PARSE.md)、[网页截图](docs/WEBSHOT.md)、[OAI](docs/OAI.md)、[群聊搭话](docs/AMBIENT.md)、[共享群聊记忆](docs/SOCIAL_MEMORY.md)、[自动回复](docs/AUTOREPLY.md)、[点歌](docs/SONG.md)、[性能](docs/PERFORMANCE.md)、[发布](docs/RELEASE.md)、[协议](docs/PROTOCOL.md)、[SDK](docs/SDK.md)、[测试](docs/TESTS.md)、[进度与边界](docs/PROGRESS.md)、[更新记录](CHANGELOG.md)。

## 开发

```sh
cargo build --locked --workspace
cargo test --locked --workspace
python3 scripts/run_suite.py --jobs 3
python3 scripts/build_matrix.py --profile release --no-build
python3 scripts/pack_release.py
```

宿主与开发命令：`serve --root <实例>`、`install` / `remove` / `enable` / `lock` / `rollback`、`update check|apply`、`repo init|publish`、`assets pack|install`、`pack`、`dev` / `new-plugin`、`replay`。唯一必须维护与验收的平台是 **Android Termux**（`android/aarch64/termux`）；Linux / macOS / Windows 按需本机编译，不设云端 CI。
