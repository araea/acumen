# 知微（acumen）

群聊机器人。经 Satori 接入 QQ，用插件提供 AI 对话、群管与媒体处理。

## 安装

一台已 root（KernelSU）的安卓手机，装好[知弦（satori-qq）](https://github.com/araea/satori-qq)模块并登录 QQ。在 Termux 里运行：

```sh
curl -fsSL https://github.com/araea/acumen/releases/latest/download/install.sh | bash
```

连不上 GitHub 时加一个加速前缀：

```sh
curl -fsSL https://gh-proxy.com/https://github.com/araea/acumen/releases/latest/download/install.sh | bash
```

脚本把最新版本装到 `~/acumen`，装好依赖、浏览器与中文字体，然后启动并打开控制台。第一次要下载几百 MB。Termux 从 F-Droid 或 GitHub 安装，并在 KernelSU 里给 Termux 授予 root。

要在手机上把纸单整批送华为打印，另装 [知微打印](https://github.com/araea/zhimei-print/releases/latest)（Android 8+，独立仓库），按应用内提示授予「所有文件访问」，并在 root 管理器里允许「知微打印」；不需要连 WiFi，详情见[纸单自动打印](docs/print.md)。

端口与令牌不用填，跟随知弦模块的设置。装了[知言（satori-wx）](https://github.com/araea/satori-wx)的，同时接入微信。

要装到别的目录就带上 `ACUMEN_HOME`（例如 `curl … | ACUMEN_HOME=$HOME/dev/acumen bash`）。装完管理命令会把这个目录记下来，runit、root 守护与快捷方式都照它启动，不必每次都在环境里带上。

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

控制台默认在 `http://127.0.0.1:7800`（`acumen ui` 打开）。知微停着时也能打开，可以在页面上启动、停止、重启、更新；总览上的「停止」会先问一句是只停机器人，还是连面板与守护一起停。添加到主屏幕后像一个应用：除了点底部导航，也可以左右滑着换页。

每个插件在哪些群生效，去「设置 → 范围」：勾几个插件、挑一批群，白名单、黑名单与「不限群」一次配完，不必逐个打开插件页；群里的 `/ctl scope <插件> white 群号` 改的是同一处。

QQ 里发 `/help` 看指令，`/ctl` 看插件状态、开关与配置。要让群管理员也能改配置，在控制台的插件页把 QQ 号加进 `admins`。

## 功能

- AI 对话与群聊搭话：内置房间「管家大人」，会用终端与联网；自建房间默认只聊天，按需开工具。
- AI 资讯：AIHOT 实时快报、热点事件、日报 / 周报 / 月报、模型榜与关键词检索；`/ai搜索 OpenAI -- 论文 24小时` 可组合筛选，引用资讯卡片回序号提取链接。
- 群管：违禁词、自动回复、潜水清理、入群欢迎、群精华、群头衔（给申请者设置专属头衔，需要机器人是群主）。
- 媒体：多平台视频解析、点歌、二维码识别与生成、Markdown 转图。
- 其它：群统计、词云、抖音开播提醒、[GLES 远天排序台](docs/gles.md)（只读站点、按看板推送且明细到齐才发的新单提醒、按供应商/部位/类型定向订阅、按名字搜微信会话或用六位认领码取回 wxid / 群号、新单速递长图（含起止车号）、排序统计卡片图、物产看板件配送单的发货提醒、随新单补发的 WMS 原版纸单 PDF、可选的手机新单通知、07:00 夜班与 19:00 白班交班、07:06 上一完整周期、站点自检）。纸单会落到手机 `Download/知微纸单`，文件名沿用站点的规范名（供应商-部位-第几序-看板-出库单），配送单自动转 A4 竖版，并另写一份只读索引给 App 认单；同一批新单还会合成一份打印包放到 `知微纸单/打印包/`，手机 App 里点一次就能整批出纸，也可以选择把打印包一并发到微信。配套的[知微打印](docs/print.md) App 负责扫描、核对华为出纸记录并拉起打印预览。

AI 功能要自备模型服务的密钥。默认只预设 DeepSeek 官方：在任意对话里发 `oai deepseek sk-…` 接上这一把，判定、发言、联网与点歌就都能跑；其它供应商按需再接。控制台的「插件 → 智能对话 → 供应商与模型」一个弹窗管完全部供应商、密钥、模型勾选与默认模型；「测试连接」只读模型列表，不消耗对话额度。

群聊搭话默认关着（它会主动在群里说话）：号主在想要的群里发 `/搭话 开` 就打开，`/搭话 关` 关掉（群主、管理员也能关），不用改配置。人设与口气样本编译在内置资源里，首次启动落一份到 `data/ambient/`，想改口吻改那一份即可，不用重新编译；没改过的那份会随版本自动换成新版。想让它整体话多点或少点，只改 `[ambient] talk`（`quiet` / `normal` / `lively`）。号主在 QQ 客户端亲手发的新消息也会被小批量归纳成说话习惯（`data/ambient/learning.json`），只在插件空闲时学、默认六小时最多一次，学到的画像单独拼进发言提示词，不改写 `persona.md`；近期口癖与旧画像会随时间和新样本退场。号主手发时自动搭话让位，本人停手后仍可沿群友的新回应自然续聊。记忆按话题少量注入并带证据衰减，表情包只挑贴题的一张；判定顺带生成可选短反应，不再为「随口一句」多调用一次模型。它还一直活在一个沙盒世界里（`data/ambient/world.json`）：按天生成的时间表、会饿会困的身体、十来种激素、会得的病、真实天气、每月十号发的工资，以及跟群里每个人的关系；心情差会闷、高兴会得瑟，群安静的时候偶尔自己开口找人聊两句（`[ambient.world]`，每个群每天有限额）。这些状态都落盘：世界从最后一次心跳接着走（默认最多补 30 天，饭点、发工资仍落在本来的钟点），精神头、心思、学习画像、最近一段群聊与发言额度也一起跨重启；正常停止会记下停机时刻，被强杀则下次启动认得出「上次没收尾」。回来后的头几轮，提示词里会带一句「你有一阵子没来群里——这期间你照常过日子：…」，控制台与生活日志里有逐日的一行 `days` 日账，停机再久也接得上自己在过什么日子。每轮开口之前它先给自己写一行心思：身在的环境、身上的感觉、眼前的场面、在对着谁、这会在干什么、精神状态、心情与心里那句想法；这行只落盘、不发进群，下一轮摆在记录旁边，话才接得上自己上一轮的念头（[ambient] mind_enabled）。资讯插件近几天推过的新闻会当作「刷到过的」，聊到相关话题时自然想起来。

判定默认走「先写一句理由再打分」的快判：不再为每次判定生成几百个隐藏推理 token，同一段群聊只追加新消息、前缀能命中缓存，单次成本降到旧判定的十分之一上下；分数落在门槛附近或真有人求助时，再让旧判定带推理复核。每次判定/复盘/学习/发言的用量都记在 `data/ambient/usage.json`，日志里看 `Plugin/Ambient/Cost`；设 `[ambient] daily_budget_cny` 可给每日花费封顶。细节与验证方法见 [搭话的成本](docs/ambient-cost.md)。

## 抖音开播提醒

在「插件 → 开播提醒」按群添加主播，开启「手机通知栏提醒」并保存后，运行知微的安卓手机也会收到开播、下播通知，不用打开抖音。需安装与 Termux 同源的 Termux:API 应用、运行 `pkg install termux-api`，并在系统中允许 Termux:API 发送通知。可以点「试发手机通知」检查，不会发到群里。

首次查询只记录当前状态，之后连续两次查到相同的新状态才提醒；默认每分钟查一次。同一直播间被多个群关注时，各群仍各收一条，手机只收一条。

## 验证留档复核

入群验证的失败处理设为「只记录」后，管理员可在 **插件 → 入群欢迎 → 验证留档复核** 查看和搜索留档、挑选成员、确认批量移出，并看每个人的处理结果。群内可发 `欢迎 记录 [页码]`，从本人刚查看的一页挑选标有「可复核移出」的人，例如 `欢迎 记录 踢 2-4`，再在两分钟内发 `欢迎 记录 确认移出`（有前缀时各条指令都加前缀）。`欢迎 记录 进度` 查看任务，`欢迎 记录 停止移出` 停止尚未执行的操作。`欢迎 记录 清除` 仍只删留档。

默认在留档后观察 24 小时（`welcome.verify.record_review_hours`）。有可靠证据表明此后未发言、身份和本次入群可核实、且不受保护的普通成员才可选。执行前逐人再查；如果实现端不给最后发言或进群时间，或者发言记录不足，不猜测、不移出。此功能不依赖潜水清理启用，潜水结果只供对照；两者共用移出队列和限速，不加黑名单，重启后未执行的项目须重新确认。

## 多平台视频解析

群里直接贴作品链接、分享文案或 QQ 分享卡。成功时只发成品（默认是可播放的视频气泡），不报进度或失败。默认启用 B 站；到「插件 → 视频解析 → 启用平台」按群需求勾选，再到「设置 → 范围」选择生效的群。

| 后端 | 平台 |
| --- | --- |
| 原生 | B 站（BV/AV、分 P）、抖音、快手 |
| 本机 yt-dlp + FFmpeg | 小红书、微博、西瓜视频、AcFun、YouTube、TikTok、Instagram、X/Twitter、Facebook、Vimeo、Dailymotion、Reddit、Bluesky、Twitch（片段和回放）、Niconico、Streamable、Loom、Snapchat Spotlight；也作为抖音的备选 |

要启用扩展后端，在 Termux 安装依赖（官方安装脚本已安装 FFmpeg；Node.js 和 EJS 供 YouTube 使用）：

```sh
pkg install python ffmpeg nodejs
python -m pip install -U yt-dlp yt-dlp-ejs pycryptodomex
```

无需配置第三方解析服务，也不会把 B 站 Cookie 交给下载器。只有确认本机可信的 VPN/TUN 使用 `198.18.0.0/15` Fake-IP DNS 池时，才打开 `allow_fake_ip_dns`。只取单个公开作品，不批量下载列表、不下载直播、图集或 DRM 内容。登录、地区限制、平台风控及版本变化仍可能导致失败，遇到问题先更新 yt-dlp，再看 `acumen log` 的 `Plugin/VideoParse`。默认每条消息解析最多 3 个不同作品，每片最多 80 MiB 和 10 分钟；发送方式、目标画质、超时和限制都能配置。

实现参考：[yt-dlp](https://github.com/yt-dlp/yt-dlp)、[Cobalt](https://github.com/imputnet/cobalt)、[AstrBot 多平台解析器](https://github.com/Qfxaile/astrbot_plugin_multi_parser)、[NoneBot ParseHub](https://pypi.org/project/nonebot-plugin-parsehub/) 和 [parse-video-py](https://github.com/wujunwei928/parse-video-py)。

## 卸载

```sh
acumen uninstall          # 保留配置与数据
acumen uninstall --purge  # 一起删除
```

## 限制

只提供安卓 Termux（arm64）的发布版。

AI 生图、生歌和生视频依赖外部服务，可能产生费用。

全量档房间的终端工具不是沙箱，有 Termux 账户的权限。

更新记录见 [CHANGELOG.md](CHANGELOG.md)。
