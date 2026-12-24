# 知微 V3 Web 控制台、统一配置与日常运维

更新：2026-12-24（3.6.0）。实现：`res/console-v2/`、`crates/host/src/console.rs`、`configapi.rs`、`configcli.rs`、`scripts/v3/{acumen,keeper.sh,shortcuts/}`。

3.6.0 设计整体升级：
- **统一 SVG 图标系统**：index.html 内置隐藏 sprite（menu/search/help/refresh/moon/sun/grid/compass/update/clock/pulse/close/plug/gear/terminal/history/swap/archive/sparkle/chat），顶栏、五格导航、抽屉、弹层关闭、配图移除与主题切换全部改为 22px 1.8 描边 `currentColor` 图标，替代各端字体不一致的 Unicode 符号；主题按钮随深浅切换太阳/月亮图标并同步 aria-label/title。
- **品牌标记对齐 PWA**：顶栏与抽屉改用与 `icon.svg` 同几何的「环抱一粒光」（r146 圆环 dasharray 697 220、暖金中心光点 `--zw-glimmer` 亮 #B07A16 / 暗 #E7B563），不再与桌面图标两套观感。
- **动效与反馈**：去掉过冲回弹（`--m3-ease-expressive` 改标准 cubic-bezier(.2,0,0,1)）；页面入场 180ms 三项位移；卡片悬停只改表面/描边/阴影不再上下抖动；按压 scale .994 一步到位；折叠箭头改细描边 chevron 旋转。
- **密度与顺手**：插件卡 padding 13→12/14，图标底 46→40，元信息/操作间距收紧；metric/hero/列表同步紧凑；输入框与搜索框统一 16px 防移动端聚焦缩放；所有可见按钮/筛选 chip/排序/分段/卡片操作统一 ≥44px 触控（ui_audit 触控断言标准由 40 提到 44）。
- **面板/帮助卡/截图/打印一体**：帮助插件新增石墨原色 M3E 卡片图（总览/详情/指令索引/搜索高亮，640 宽 × image_scale，独立帮助卡样式表）；webshot 整页截图底部空白修复与公众号移动长截图；GLES 排序速查雾灯架颜色裁切修复。

3.5.1 新增：石墨原色主题（中性冷灰表面 #F7F8F9/#101416 + 冷灰蓝主色 #3D5A6C/#A6C8DC，body 平铺无径向渐变、无 shimmer，更新页 hero 改安静表面卡）；已安装页分类筛选（manifest section：AI/消息/媒体/群管/订阅/系统/数据）+ 快捷筛选（配置错误/已停用/有面板/可更新）+ 排序，可获取与配置页共用筛选条与排序口径，已安装卡片直达配置或面板；PWA 图标集（icon.svg、192/512、maskable 192/512、apple-touch 180，石墨底「环抱一粒光」），manifest 名称「知微 Acumen」与主题色 #F7F8F9，HTML 深浅 theme-color/apple-touch；全部插件目录按当前平台/渠道/协议/min_host 收敛并按 (version_epoch, semver) 取每 id 最新，前端/CLI epoch-aware 比较。UI 审计 39/39、v3_console 108/108。

3.5.0 新增：欢迎插件配置弹层内置「入群欢迎配图」图库/photoEditor（相册多选上传、内容哈希去重、缩略图缓存、预览灯箱、移除、粘贴直链、本机图库选回，后端只对登记插件开放 `GET /api/plugins/{id}/gallery`、`POST /api/plugins/{id}/asset`、`GET/DELETE /api/plugins/{id}/asset/{name}`）；「AI 房间与供应商」页改为三区（供应商 / 房间 / 收件箱），可建房/改房/看公共与私聊历史/清空/删除/清理收件箱，详见 `docs/v3/OAI.md`；修复 OAI 面板前端未解包 `data` 导致数据为空。

3.4.2 体验基线：打开控制台不再弹失败提示或遗留黄色告警（带口令首次打开下发 HttpOnly Cookie，之后裸域/PWA 自动登录；未授权时仅内联引导；标题 3.4 + favicon）；轮询改为内容签名门控、数据不变零 DOM 重绘，页面切换才播入场动画，日志增量追加且不抢滚动；卸载按钮置顶、所有确认改用应用内 M3E 确认框；失败回执可单条/全部忽略并留历史折叠；`/api/install` 上传上限 128MiB。验收脚本 `ui_stability.mjs`、`ui_receipts_e2e.mjs`、`ui_plugin_lifecycle.mjs`。

## 一、信息架构与页面

底部五格主导航（已安装 / 可获取 / 更新 / 任务 / 恢复）保持 M3E 紧凑外壳；左上菜单按钮打开导航抽屉，列出全部目的地（含系统设置、实时日志、审计、迁移核验、配置备份、帮助）。深/浅色、字号三档、减少动效、44px 触控、焦点陷阱与 Esc/下滑关闭（`scripts/v3/ui_audit.mjs` 39 项）。

| 目的地 | 能力 |
| --- | --- |
| 已安装 | 运行总览（插件/常驻进程/进行中任务/连接在线）、插件卡片搜索、详情弹层 |
| 可获取 | 目录条目、已装/可更新状态、确认安装、详情 |
| 更新 | 更新源/通道/维护窗口、检查更新、兼容更新一键应用、锁版、跨主版本与新权限确认 |
| 后台任务 | 状态摘要、筛选、取消、重新排队、载荷折叠 |
| 恢复与诊断 | 宿主/平台/健康、外部连接、worker 进程、调度 p95/丢弃/让路、故障退避、未决/失败回执对账、定时任务、最近日志、迁移命令 |
| 全部插件配置 | 所有插件配置卡片与错误筛选；一键进入带定位的配置弹层 |
| 角色与记录 | ambient persona/self/rules/voice 文件网页编辑（保存热生效、留空拒绝、恢复模板确认）；world.json 世界/身体状态与最近搭话记录 |
| AI 供应商 | OAI 已配置供应商（api_base/密钥是否设置/模型列表，密钥不回显）；单项或全部拉取模型、Ping 连通性与延迟，模型列表持久化；跳转 OAI 配置编辑 |
| 系统设置 · 全局 | 实例名、指令前缀、TUF 更新源列表/通道/维护窗口/间隔/自动更新、控制台监听与开发资源、主题（跟随系统/浅/深）、字号（标准/大/特大） |
| 系统设置 · 范围 | 既有 `[channels.*]` 功能黑白名单（每行一个 ID）与全局黑白名单；清空保存会移除功能单独范围 |
| 系统设置 · 连接 | Satori 连接实时状态、账号增删改（协议/URL/模块/令牌留空保持/启停）、立即重连；保存即重启连接任务 |
| 系统设置 · 系统 | 实例/配置/数据/日志/备份路径、平台与外部工具诊断、worker 故障、清理诊断缓存、快捷跳转、服务启停（确认文本 + /api/power 调度 ACUMEN_POWER_{RESTART,STOP}_CMD 并审计，未配置时提示 CLI） |
| 实时日志 | 合并宿主与插件日志、关键词/级别/来源筛选、跟随开关（SSE 实时推送 /api/logs/stream，断线重连并在 SSE 不可用时回退轮询）、复制、导出；展示前脱敏 |
| 审计记录 | 最近 300 条控制面板/配置/备份/恢复/设置动作，本地筛选 |
| 迁移与核验 | 2.x/1.x 迁移记录摘要、只读核验 checks（运行核验）、CLI 命令与复制、回退注意 |
| 配置备份 | 每次保存自动备份（保留 40 份）、手动备份、脱敏差异（变更行 +/-）、一键恢复（恢复前自动备份） |
| 帮助与指令 | 帮助目录/功能说明/指令索引与搜索（沿用 `/api/help`） |

## 二、配置编辑

- 插件配置弹层按 manifest schema 渲染：bool 开关、数字（min/max 前端预检）、enum 下拉、文本/文本域、JSON 列表/对象（即时 JSON 校验）、secret（永不回显，留空保持，支持「清除已保存值」且保存后生效）。
- 1.x 全量键：对 ai_news、ambient、anti_recall、help、keyword_guard、oai、stats、welcome 补齐 1.x 示例与生产配置出现的全部顶层键（共 151 项，默认值来自 v1 示例，标记为高级折叠组）；视频解析接受 `max_size_mb` 1–2048、`allow_fake_ip_dns` 等 v1 键。
- 未知/未建模键保留并可编辑（JSON 值），保存时原样写回。
- 每字段显示中文说明、默认/范围提示、已修改标记与字段级错误；支持「撤销修改」「恢复默认字段」「配置备份」。
- 服务端 `/api/plugins/{feature}/config` 用统一校验（schema + 类型/范围）并在写入前自动备份；配置监视热加载插件与路由，控制台监听和账号连接由设置保存直接热重启 Satori。
- 密钥/令牌：`redact_value` 递归脱敏（含嵌套表、数组对象、内联表与 `api_key/token/cookie/secret/password/authorization/key` 等键）；保存时递归保留 `********` 占位对应的原值；日志 API/CLI 对 `console ready at …?t=` 与 URL `t=` 参数脱敏。

## 三、配置备份与回滚

- 备份目录：`<实例>/backups/config-history/<毫秒时间戳>-<原因>.toml`（0600，自动裁剪到最近 40 份）。触发：Web 设置保存、插件配置保存、Web/CLI 恢复前、CLI set/unset/restore。
- API：`GET /api/settings`、`POST /api/settings`（校验→备份→原子写→重建索引→Satori 重连→审计）、`GET/POST /api/config/backups`、`GET /api/config/backups/{id}`（脱敏差异）、`POST /api/config/backups/{id}/restore`（先备份当前；写盘后重建失败自动写回原配置）。
- CLI：`acumen config show [路径] | get | set <路径> <值> | unset <路径> | validate | backups | diff <编号> | restore <编号>`，与 Web 共用同一校验/备份/脱敏口径；支持裸值或 JSON 值，非法值与 schema 错误拒绝并给字段级中文报错。
- 恢复备份后账号连接/控制台监听需 `acumen restart`，其余字段由配置监视热加载。

## 四、Termux 日常命令、快捷指令与 root 守护

- `$PREFIX/bin/acumen` 与同名别名 `acumen-{start,stop,restart,status,open,console,ui,logs,doctor,update,verify,config}`（符号链接按命令名映射子命令）。
- 命令：`acumen open`（查看状态并打开控制台）、`console`（打开；`console path` 只给地址文件路径）、`start/stop/restart`、`status`、`logs [功能] [-f]`、`doctor`、`verify`、`update [check|apply]`、`config …`、`wake`（root 守护调用）、`help`。
- 输出永不打印控制台 URL 中的口令；`start/restart` 输出启动提示（版本、实例根、运行状态、连接、插件与健康、控制台入口文件、常用命令、缺失工具与可用更新提示）。`stop` 写入 `服务目录/down`，守护与 `wake` 尊重该标记。
- 快捷指令（`~/.shortcuts`）：`acumen-启动`、`acumen-停止`、`acumen-重启`、`acumen-状态`、`acumen-状态并打开`、`acumen-打开控制台`、`acumen-日志`、`acumen-doctor`、`acumen-检查更新`（模板在 `scripts/v3/shortcuts/`）。
- root 守护 `scripts/v3/keeper.sh` → `/data/adb/service.d/acumen.sh`：开机等解锁后循环检查 runsvdir；Termux 被清掉时经 `RunCommandService` 调用 `acumen wake`（无外部应用禁止时回退打开 Termux 界面）、补唤醒锁（termux:service-wakelock）、电池优化白名单/后台运行/待机桶；尊重 `down` 标记与系统「强行停止」。状态文件 `/data/local/tmp/acumen3-keeper.status`，CLI 状态会显示在岗/唤醒锁/白名单。避免与既有 `/data/adb/service.d/99-no-doze.sh`、Termux 唤醒锁重复叠加。

## 五、验收与证据

- `tests/v3_console.py`：108/108（`docs/v3/console-results.json`；含 PWA 清单/图标、插件 epoch、图库 7 项、OAI 房间 6 项、`ui_stability.mjs` 13 项、`ui_receipts_e2e.mjs` 5 项、`ui_plugin_lifecycle.mjs` 10 项与对应证据 `console-ui-*.json`）——设置视图脱敏、非法设置拒绝且无备份、保存/自动备份/热加载/账号重连、备份脱敏与 diff、路径穿越拒绝、恢复与恢复前备份、插件嵌套密钥脱敏/占位保留/未知键/非法类型拒绝、日志与审计筛选、迁移状态/核验、诊断缓存清理；含 CDP `ui_audit` 42/42（`console-ui-audit.json`，含石墨主题、更新页静默卡、三页筛选条与筛选联动、SVG 图标统一/16px 输入/44px 触控）与交互 `ui_console_e2e.mjs` 11/11（`console-ui-e2e.json`：配置弹层保存未知键/撤销/恢复默认、设置保存与脏状态、备份差异与 UI 恢复、日志筛选、核验按钮、审计筛选），并生成深浅色截图 `docs/v3/screenshots/console-{config,settings,logs,backups,ambient,oai}-{light,dark}.png`。
- `tests/v3_cli.py`：44/44（`docs/v3/cli-results.json`）——隔离 runit 服务上启动提示、状态/别名、console path/open、日志脱敏、配置 set/show/get/validate/非法拒绝/备份/diff/restore、doctor/verify、wake、重启、runit 强杀后自愈、9 个快捷指令与无内嵌口令检查。
- root 守护实测：`su -c 'sh /data/adb/service.d/acumen.sh status'` 在岗；`acumen status` 显示 `root 守护：在岗（runit=在 · 唤醒锁=有 · 省电白名单=有）`。

## 六、仍未补齐（如实记录）

- v1 控制台的部分记录类副页（入群欢迎记录/踢人、潜水记录页的自定义图表等）尚未逐一复刻；对应核心动作已由插件声明式面板提供。
- ambient 面板（3.5.3）：世界状态、最近搭话记录、复盘记忆（最近在聊/梗与约定/自己说过/群友印象）、风格学习画像、群管记录与表情库名单已展示；表情库仍为列表/删除，无缩略图网格。
- OAI 1.2.0 已覆盖会话附件取回收件箱（展示 data/oai/inbox 并确认清理）、语音视觉、卡片图、图像/音乐/视频生成与 full+admins proot 沙箱终端；面板仍不提供逐条房间日志下载。
- Web 启停需在服务环境配置 `ACUMEN_POWER_RESTART_CMD` / `ACUMEN_POWER_STOP_CMD`（生产 runit run 脚本应设为 `acumen restart` / `acumen stop`），未配置时按钮给出明确指引；停止后由用户手动 `acumen start` 恢复。
- 一键安装与 V1→V3 一键升级按用户要求推迟到全部业务与体验对齐后实施。
