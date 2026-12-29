## 12.6.0

**Lumen Ink 统一卡片设计系统、OAI/帮助/统计出图升级、统计指令出图修复与构建发布 100× 级加速（宿主/控制台 12.6.0；oai 2.4.1、stats 2.3.1、help 1.2.1；其余 26 个插件包与 12.5.0 字节一致；SDK 6.2.0、proto 3.10.0；TUF v60→v61）。**

- **跨体系设计纲领与 Lumen Ink 卡片系统**：对 Material 3 Expressive、Mantine、shadcn/ui、Ant Design/X、Apple HIG、Fluent 2、MUI、Chakra UI、Radix/Base UI、React Aria、Ark UI、HeroUI、daisyUI、MICL、GOV.UK、Carbon、Spectrum、Vercel/Geist 等做核心深研与轻量扫描（`docs/research/`），综合成 `docs/DESIGN_CHARTER_2027.md`：统一 480px 版心（390dp 手机等效正文 ≥12dp）、晨白纸墨 + 翡翠信号、1px 发丝 + 同心圆角 + 微切角签名、仪器读数条、语义色调四件套、三档墨色、11px 字号地板、正文/说明 ≥4.5:1；三方向（晨白纸墨/暖纸编辑/雾蓝精密）真实 Chromium 实测对比后选用晨白纸墨（`docs/design-2027-compare.json`、`docs/screenshots/design-2027/`）。新增共享 crate `crates/cards`（`acumen-cards`：CSS 令牌与组件、图标、品牌磁贴、转义）。
- **OAI 回复/帮助/房间/模型/历史卡片重构**：全部接入 Lumen Ink 共享外壳与组件，修复 `--ink-faint` 4.40:1、警告/错误柔底 4.13/4.39:1 对比度问题，success 与 primary 语义拆分，代码字号提到 13px，最小信息字号 11px；OAI 保留房间/模型/标签专属版式（`oai.css`），帮助卡 640→480 版心并重写为分段目录/指令索引/命中卡片（`help.css` 仅 19 行），文案与分类图标统一。
- **统计插件出图修复（stats 2.3.1）**：根因是旧 `screenshot_html` CLI 路径固定视口/高度上限 8000/PNG 16MiB 上限/无缓存，长榜或大卡片截图失败或超限后静默回退文本且无日志；现改用宿主 CDP 整页截图（`screenshot_html_full`，按实际高度、最大 60000px）、PNG/JPEG 自动选择与 1.5× 降级重试、内容寻址卡片缓存（`out/cards/stats-<hash>.png|jpg`，同内容零重复渲染，LRU 48）、HTML 头像预算保护（>470KiB 从尾部去掉 data URI）、明确成功/失败日志、`chat_target` 群聊/私聊/微信目标解析加固；`tests/stats_v2.py` 新增缓存命中与文件写入断言。
- **统计卡片 Lumen Ink 化**：480 版心（`chart_width` 480–560 默认 480）、`chart_style` 默认 `lumen`（`parchment`/`mist` 皮肤、`v167` 兼容映射），排行榜改为名次/头像奖牌 + 名称与明细 + 彩色进度条（7 道刻度）+ 等宽数值/占比的高可读布局；走势双轴、类型构成 2 列语义卡、词云全部复用共享外壳与令牌；`docs/design-2026-12-30-stats-render.md`。
- **卡片巡检**：新增 `scripts/card_audit.mjs`（真实 Chromium：横向溢出/对比度/最小字号/裁切/截图），OAI 12/12、帮助 8/8、统计 20/20 全部通过（0 违规，最低对比度 4.88:1，`docs/design-2027-audit.json`）。
- **构建与发布加速**：`scripts/release_fast.py` 内容寻址二进制缓存（源码/共享依赖/外部锁文件/编译器/profile 哈希；未变更 0 编译复用）、`release-fast` 档（增量 + 无跨 crate LTO + 64 CGU）、逐包独立 `cargo build` 避免 Cargo 跨包特性统一导致二进制膨胀（宿主 27,923,880 B 与 12.5.0 基本持平，插件包按需重编 26 个复用旧包）、固定 `SOURCE_DATE_EPOCH` 让二进制可复现；`scripts/build_matrix.py --bindir`；`scripts/pack_release.py` 四路进程级并行压缩（19.6s→9.2s）并输出可复现 tar.gz；TUF 发布用硬链接复制基线 + 原子写增量（只发布变更包）；云端 zstd 预压缩侧车（`zstd -19`）与 Caddy 版本化 immutable 特化（offline tar/SHA256SUMS-<ver>、保留 install.sh/notes no-cache）；`release_fast.py release` 一步完成构建→矩阵→TUF→打包→阿里云→本机原子部署，`araea build fast`/`make build-fast`/`make release` 入口；`scripts/verify_cloud_release.py` 通用云端核验。
- **验证**：`cargo test` host/oai/help/stats/sdk 通过、clippy `-D warnings` 与 rustfmt；`tests/stats_v2.py`、`tests/features.py`、`tests/oai_ext.py`、`tests/config_truth.py`、`tests/ui_v12.py` 等回归；卡片审计 40/40。
- **发布与生产**：宿主 12.6.0（27,923,880 B sha256 `9a1581c5…`）、oai 2.4.1（apkg 7,797,376 B `8719aa2d…`）、stats 2.3.1（apkg 3,495,461 B `c0e42ecd…`）、help 1.2.1（apkg 2,131,366 B `60a4e1de…`）；阿里云发布 console/core 12.6.0（核心 gz 11,539,793 B `458682a2…`）与 TUF v61（412 目标）；本机 `~/acumen` 原子升级并核验；GitHub Release v12.6.0。

## 12.7.0

**WebUI 筛选语义重排、GLES 面板卡片修复、OAI 供应商管理（Magpie 工作流）与 B 站 Cookie 双向联动（宿主/控制台 12.7.0；oai 2.5.0、gles 2.4.2、song 1.3.0、video_parse 1.3.0；SDK 6.2.0、proto 3.11.0）。**

- **GLES 面板卡片**：修复「配置与运行都在这里」状态 chip 被 `.row-title > span:first-child` 误裁切与说明被两行截断；面板卡片改为响应式网格、标题可换行、chip 不可压缩、窄屏按钮整行；GLES 配置卡片补齐图标与完整按钮文案。
- **功能筛选重设计**：六类改为 AI 与模型 / 聊天玩法 / 群务管理 / 图片与视频 / 资讯与提醒 / 系统与工具；GLES 从系统与工具迁到资讯与提醒（manifest 与前端映射双改）；移动端短标签同步；帮助/库分组/配置索引共用。
- **OAI 供应商管理**：专用页支持预置/自定义供应商添加、保存即拉取模型、密钥密码框（编辑留空保留已存密钥、永不回显）、测试、模型标签一键设默认、移除引用保护与配置文件项隐藏/恢复；`provider_save/provider_delete/set_default_model` 写入插件 0600 `config.json`，同名覆盖 `config.toml [oai.providers]`；配置页与专用页引导闭环。
- **B 站 Cookie 双向联动**：恢复配置字段下方缺失的一键同步按钮；`ConfigField.sync_group` + 宿主 `sync-field` 支持 `pull|push|auto`，点歌与视频解析任一侧配置即可拉取或推送另一侧；双侧已配置同时展示两向按钮；服务端密钥级同步、审计无明文。
- **信任根 v2**：签名信任根升级到 v2（保留旧发布公钥以验签存量包，宿主自动迁移旧实例信任根与旧 TUF 缓存），私钥仅保存在本机 0600 目录不入库。
- **验证**：`tests/config_truth.py` 25/25、`tests/cookie_sync.py` 23/23、`tests/ui_v13.py` 20/20（离屏 Chromium）、`tests/console.py` 浮层 89/89 + 综合审计 125/125、`tests/ui_v12.py` 19/19；`cargo test` proto 13 / host 30 / oai 26 通过，clippy `-D warnings` 与 rustfmt 通过。

## 12.5.0

**OAI 房间对话「正在处理」表情回归与同房间跨会话隔离（宿主/控制台 12.5.0；oai 2.3.0；SDK 6.2.0、proto 3.10.0；其余 28 个插件包与 12.4.3 字节一致；TUF v59→v60，409 目标）。**

- **处理中表情回归**：QQ 群友触发 OAI 房间对话（`房间名 内容`、`房间名~` 重生、`~房间名` 临时对话）时，在触发消息上贴 QQ 表情 124「正在处理」；回复送达、模型/发送失败、`房间名!` 停止、新消息替换、宿主崩溃重启恢复、插件禁用/卸载/换代后全部自动揭掉。私聊、微信与号主在 QQ 客户端手发的消息不贴。
- **可靠终态收尾（宿主 + SDK）**：任务进入 done/failed/cancelled/expired 时，宿主以保留原登录/频道范围但不绑定 `job_id` 的干净短时授权同步调用插件 `job_finished` 回调（`Plugin::on_job_finished`，SDK 6.2.0 默认空实现，旧插件 unknown method 静默忽略）；禁用/卸载/换代排空前等待回调完成，恢复重试耗尽与强杀重启同样覆盖。贴表情后台并发执行不阻塞模型调用，同一消息贴/揭用进程内互斥锁串行，任务刚启动即取消也不会残留；在途登记持久化到 `working_reactions.json`（0600 原子写、30 分钟 TTL、512 上限）。
- **同房间跨会话互不打断（生产事故根因修复）**：房间任务互斥键改为 `oai:room:<房间>:<public|private>:<平台>:<登录>:<频道>`。修复前公开房间所有群共用一个 `oai:room:<房间>:public` 键：生产 A 群（180956301）01:09/01:10 发送的长信请求因 `thinking=max` 未完成，01:12:51 B 群（1126269891）一句 `～nnn 在吗` 触发 `replace=true` 把 A 群任务 `cancel_job(replaced)` 掉，两条长信任务均 `cancelled/replaced` 从未回复（`~` 为临时对话不写历史）。现不同群/私聊/账号并行互不取消，同会话新消息仍打断并带入上下文；`房间名!` 只停当前会话。
- **验证**：`tests/jobs.py` 全过（新增 12 项表情生命周期断言 + 4 项跨群不打断回归）；`tests/oai_ext.py` 23/23、`tests/e2e.py` 46/46、`tests/config_truth.py` 17/17；`cargo test -p acumen-host -p acumen-oai -p acumen-sdk` 全过（host 30/6 ignored、oai 25、sdk 4），clippy `-D warnings` 与 rustfmt 通过。
- **发布与生产**：宿主 12.5.0（27,418,856 B sha256 `1ff1b93c…`）、oai 2.3.0 apkg 7,356,277 B `aa973dec…`、console-assets 30 文件（bundle `321b4a07…`）；阿里云静态镜像发布 `console/12.5.0`、`core/12.5.0`（gz 11,828,914 B `0f854caf…`）、TUF v60（409 目标）、install.sh（默认 12.5.0）、notes.md、offline 包，云端核验 **48/48**；本机 `~/acumen` 原子升级 READY（PID 31750，oai worker 2.3.0 pid 31936，29 包/22 启用，双 Satori 在线，`worker_errors=[]`，回执 failed 0/unresolved 0，doctor/config validate 通过，`update check` 收敛 v60 与远端 console/core 12.5.0，生产只读巡检 37/37）。

## 12.4.3

**媒体发送自动重试文件保留、重试单飞与失败原因文案修复（宿主/控制台 12.4.3；29 个插件包与 12.4.2 一致；TUF v59 408 目标不变，仅 console/core latest 指向 12.4.3）。**

- **根因**：生产回执 `rc-07133239a59730390012`（QQ 视频解析，12.9 MiB）首次 `message.create` 遇 503 `session_stabilizing` 后由宿主安排约 28s 后自动重试；`send_file` 向插件返回 `pending` 后，`video_parse` 的 `Scratch::drop` 立即删除了 `jobs/job-*` 临时目录，重试时宿主再取原文件得到「自动重试时文件已不存在：No such file or directory (os error 2)」。所有 `send_file` 类插件在返回后清理临时文件时都会复现；控制台兜底文案还把本地重试中断误报为「平台明确返回了失败」。
- **宿主重试区**：`schedule_retry` 在 `send_file` 返回插件前把待重试文件原子复制到 `<data>/retry-spool/<receipt_id>/payload`（0700，tmp+rename），重试优先读取副本；旧版本排队的 payload 无 `spool_rel` 时兼容回退插件数据目录。原文件已不存在/为空/越界/复制失败时当场落 `failed`，不再空等重试。
- **回收与单飞**：`mark` / `mark_confirmed_by_reconcile` 在状态落定后立即回收该回执重试区目录；`retry_loop` 启动首 tick 与每 30s 清扫 5 分钟宽限外的孤儿目录；`process_retry_batch` 接入回执级单飞票据并在拿票后复核状态，消除慢上传期间下一轮 tick 并发重复重发同一回执的风险。
- **控制台原因**：`receiptReason` 新增「自动重试未能完成」「自动重试上传失败」「自动重试已用尽」及人话解释/建议，置于 `session_stabilizing`/HTTP 5xx 规则之前；旧记录升级后也按真实原因显示。
- **验证**：`tests/receipts.py` **30/30**（新增 `retry.file_send_survives_plugin_scratch_cleanup`：视频发送遇 503 → 插件清理临时目录 → 宿主由重试区补发成功、仅 1 条视频外发、重试区与插件 jobs 目录均已清空）；`cargo test -p acumen-host` 30 passed / 0 failed / 6 ignored；clippy `-D warnings` 与 rustfmt 通过；`tests/console.py` 全过（浮层 89/89 + 综合审计 125/125）；`tests/ui_v12.py` 19/19；生产只读巡检 **37/37**（`docs/prod-ui-results-12.4.3.json`）；云端核验 **43/43**（`docs/cloud-verify-12.4.3.json`）。
- **发布与生产**：宿主 12.4.3 release 27,414,944 B sha256 `59445f4f…`；console-assets 30 文件（bundle 29 项 `adde2318…`，`console.css` 111,295 B / gz 20,699 B、`app.js` 412,252 B / gz 122,172 B）；阿里云静态镜像发布 `console/12.4.3`、`core/12.4.3`（gz 11,820,715 B `dbd96be5…`）、`install.sh`（默认 12.4.3）、`notes.md`、`SHA256SUMS`、offline 包，云端核验 43/43；本机 `~/acumen` 原子升级 READY（宿主/控制台 12.4.3，PID 24889，29 包/22 启用，8 workers，双 Satori 在线，`worker_errors=[]`，doctor/config validate 通过，`update check` 收敛 v59 且远端 console/core 12.4.3）；GitHub Release v12.4.3。

## 12.4.2

**Web 控制台浮层居中修复与运行时清理回收（宿主/控制台 12.4.2；29 个插件包与 12.4.1 一致；TUF v59 408 目标不变，仅 console/core latest 指向 12.4.2）。**

- **「忽略全部」确认弹窗偏右根治**：根因是 `.dialog` 基态用 `transform: translate(-50%,-50%)` 居中，而入场动画 `popIn` 以 `fill-mode: both` 结束在 `transform: none`，动画结束后永久覆盖居中位移——手机上弹窗上半从视口中心开始、右半被屏幕裁切（390px 下右侧裁切 163.8px、中心误差 179.4px），桌面端同样偏右下 215px。现改为布局居中（四边约束 + `margin:auto` + `height:fit-content`，含安全区与 `dvh` 回退）；360/390/1280 三端最终中心误差 ≤0.01px、左右最小边距 16px、静止 `transform:none`，三方案实测对比见 `docs/design-12.4.2-compare.json`。
- **同源浮层全站修复**：`.picker`、`.palette`（桌面）、`.toast`（入场期间横跳）、`.batch-bar` 与 `.log-jump`（被 `.page` 的 `pageIn ... both` identity matrix 包含块带到视口外）统一改为布局居中；所有入场动画（`fadeIn/popIn/sheetIn/sideIn/toastIn/pageIn`）移除 `both` 填充，结束不残留包含块；`ahead()` 修复「回到最新」文案重复两次。
- **运行时清理回收**：`res/console-src/src/core/runtime.js` 的 `runEffects()` 将清理函数写到 `job.hook[1]` 而 `useEffect` 读取 `prev.cleanup`，导致全部 effect 清理永不执行；修复为 `job.hook.cleanup = job.cleanup`。确认框 Esc/取消/遮罩关闭后焦点归还触发按钮，命令面板关闭恢复 `#app` 的 `inert`，页面监听/定时器/SSE 流正常回收。
- **验证**：新增 `scripts/ui_overlay_e2e.mjs`（真实 Chromium，89 项）并接入 `tests/console.py`：`tests/console.py` 全过（浮层 89/89 + 综合审计 125/125，60 页面组合零溢出、47 状态 3,533 文本节点 0 对比度违规、0 JS 异常）；`tests/ui_v12.py` 19/19；`tests/ui_prod_check.py` 通过（新增 `dialog_centered_mobile`）；`tests/receipts.py` 29/29；`cargo test -p acumen-host` 29 passed / 0 failed / 6 ignored；生产只读巡检 **37/37**（`docs/prod-ui-results-12.4.2.json`）与生产只读几何实测（`docs/prod-dialog-geometry-12.4.2.json`）。
- **发布与生产**：宿主 12.4.2 release 27,370,768 B sha256 `22a55a8f…`；console-assets 30 文件（bundle 29 项 `58cb0887…`，`console.css` 111,295 B / gz 20,699 B、`app.js` 409,785 B / gz 121,540 B）；阿里云静态镜像发布 `console/12.4.2`、`core/12.4.2`（gz 11,796,197 B `4769a4f0…`）、`install.sh`（默认 12.4.2）、`notes.md`、`SHA256SUMS`、offline 包，云端核验 **42/42**（`docs/cloud-verify-12.4.2.json`）；本机 `~/acumen` 原子升级 READY（宿主/控制台 12.4.2，PID 2959，29 包/22 启用，7 workers，双 Satori 在线，`worker_errors=[]`，doctor/config validate 通过，`update check` 收敛 v59 且远端 console/core 12.4.2）；GitHub Release v12.4.2。

## 12.4.1

**OAI 2.2.1：单符号误触修复（宿主/控制台保持 12.4.0；仅 oai 插件升级，其余 28 个插件包不变；TUF v58→v59，408 目标）。**

- **单 `#` / `%` 不再触发指令**：`parse_global` 改为必须显式带 `/` 或 `!` 前缀且只剥一层——房间列表为 `/#`（或 `!#`），模型列表为 `/%`（或 `!%`），清空历史为 `/-*`、`/-*!`（或 `!-*`、`!-*!`）；聊天里单独输入 `#`、`＃`、`%`、`％` 或不带前缀的 `-*` 不再被 OAI 拦截，重复前缀（`!/#`、`//#`、`!!#`）也不误判；`##名称` 建房、`-#名称` 删房、`oai` 系列与房间内 `<房间>%模型` / `<房间>%思考` 等保持不变。
- **帮助与卡片口径**：帮助、房间与模型卡片及 manifest 文案统一以 `/#`、`/%` 为规范写法，并注明单个 `#` 或 `%` 不触发。
- **验证**：oai 单测 22/22；`tests/plugins.py` debug 与 release 二进制均 **309/309**（新增单个 `#`、`＃`、`%`、`％` 不触发回归）；`tests/oai_ext.py` 23/23；`tests/config_truth.py` 17/17。
- **发布与生产**：oai 2.2.1 apkg 7,339,833 B sha256 `deeaa9d4…`；TUF v59（408 目标，新增 oai 2.2.1）发布阿里云静态镜像并云端核验 18/18；本机 `~/acumen` 热替换 oai 2.2.0→2.2.1（宿主 PID 20056 不变、worker 15 pid 13964、双 Satori 在线、`worker_errors=[]`、doctor/config validate 通过）；GitHub Release v12.4.1。

## 12.4.0

**配置工作台与移动导航重构、构建矩阵加速（宿主/控制台 12.4.0；插件包保持不变）。**

- **系统设置重排**：更新源、维护时段与控制台监听改为带状态摘要的可折叠分组，字段分层、移动端自适应、标签与控件关联完整，保存状态更容易扫描。
- **移动 Dock 对齐**：选中背景和图标使用同一槽位几何，移除选中图标的垂直偏移，绿色选中指示器在不同导航项之间保持同心。
- **配置工作台细化**：移动端搜索工具栏分层，分区标题与高级设置拥有统一触控高度。
- **构建与发布加速**：矩阵构建只编译实际打包的宿主与插件，插件检查/构建合并为单次 Cargo 调用，避免重复解析共享依赖。

## 12.3.0

**词云纯背景修复、统计 V1 v1.167 原版卡片出图与自然语言全局前缀管理（宿主/控制台 12.3.0；stats 2.2.0、wordcloud 1.2.0；araea-wordcloud 0.1.15；SDK 6.1.0、proto 3.10.0；其余 27 个插件包不变；TUF v57→v58，407 目标）。**

- **词云空白根治（araea-wordcloud 0.1.15 + wordcloud 1.2.0）**：根因是系统默认 CJK 字体命中 TTC/OTC 或 CFF 轮廓，旧栅格器拿不到字形，库又允许零词布局静默输出纯背景图。词云库改用 `ttf-parser` + `tiny-skia` 直接栅格化 TrueType `glyf` 字形，按 `(字符, 字号)` 缓存、位并行碰撞加速，加载时拒绝 TTC/OTC 与 CFF/CFF2 并返回 `Error::Font`，零词布局返回 `Error::Render`；实测 50 词基准 build 1012.55ms→10.20ms（**99.3×**）、PNG 40.56→4.87ms、总耗时 1053.11→15.07ms（**69.9×**），50/50 落位（`docs/performance/wordcloud-0.1.15.json`）。插件默认使用内置 HarmonyOS Sans SC Bold 中文字体（不再查询系统字体），`font_path`/`font_family` 显式指定 `.ttf`，jieba 实例全局复用且词典无命中时二元回退，修复可绘制词汇为空与纯色背景。
- **统计 2.2.0 默认出图与 V1 v1.167 视觉对齐**：`chat_charts` 默认 `true`、`chart_style` 默认 `v167`；新增 V1 v1.167.0 暖白纸墨主题与卡片几何——名次→头像→横条→数值→占比、头像彩度加权均色五行调子（轨道 T94/条 T84/把手 T40/墨 T30/徽章 T84）、奖牌圈与小皇冠、7 道参考线、条末手柄与纸缝、居中标题与四格 KPI、`<1%` 占比与只写最大两级时长口径；修正与基础 `.head` 样式冲突导致的副标题错位与卡片高度裁剪。保留 Lumen 澄明/暖纸编辑/雾蓝精密。生产配置同步 `chat_charts=true`、`chart_style=v167`。
- **自然语言指令纳入全局前缀管理**：proto `SubscriptionFilter` 新增可选 `prefix_required`（向后兼容）；宿主 `EventFacts` 计算全局 `command_prefix` 命中（半角/全角同形、越过 `@机器人` 显示名），`Index::route_matches` 在前缀非空时拦截无前缀自然语言路由；stats/wordcloud 自然语言订阅声明 `prefix_required`；SDK 新增 `strip_command_prefix` / `has_command_prefix` / `configured_prefixes` 并在两插件统一剥离；`command_prefix` 为空时保持免前缀语义。
- **构建与发布加速**：`scripts/cargo-env.sh` 与 `scripts/build_matrix.py` 检测到 `sccache` 时启用内容寻址缓存并关闭 rustc 增量；`build_matrix.py --only` 仅编译打包指定插件与宿主，避免为修一个插件重编全工作区；本次 release 宿主构建 2m25s、stats 18.7s、wordcloud 1m15s。
- **验证**：`cargo test -p acumen-host` 29 passed / 6 ignored、`-p acumen-sdk` 4 passed、`-p acumen-stats` 4 passed、`araea-wordcloud` 17 passed；`tests/plugins.py` 308/308（新增词云 PNG 墨迹校验与无前缀拦截）、`tests/stats_v2.py` 18/18（新增自然语言前缀拦截）、`tests/v1_restore.py` 全过、`tests/config_truth.py` 17/17、`tests/versions.py` 14/14、`tests/ui_v12.py` 19/19；云端核验 `docs/cloud-verify-12.3.0.json` 54/54；设计样张 `docs/screenshots/stats-2.2.0/`。
- **发布与生产**：宿主 12.3.0 release 27,375,056 B sha256 `8460e72a…`；stats 2.2.0 apkg 3,346,753 B `bc0d4cd6…`、wordcloud 1.2.0 apkg 11,869,874 B `a8eb6efe…`；console-assets 30 文件（bundle 29 项 `6366f161…`）；TUF v58（407 目标，新增 stats 2.2.0/wordcloud 1.2.0）；阿里云静态镜像发布 console/12.3.0、core/12.3.0（11,799,215 B `f6ef4f40…`）、install/notes/SHA256SUMS/offline 并核验 54/54；本机 `~/acumen` 原子升级（PID 19103，双 Satori 在线，`worker_errors=[]`，doctor/config validate 通过，`update check` 收敛 v58）；GitHub Release v12.3.0。

## 12.2.0

**WebUI 零闪烁与全平铺筛选、配置保留键清理、翡翠明眸 Logo 重设计（宿主/控制台 12.2.0；SDK 6.1.0、proto 3.10.0；29 个插件包全部不变；TUF 保持线上 v57，仅 console/latest 与 core/latest 指向 12.2.0）。**

- **指令复制重复/闪烁修复（VDOM 运行时根因）**：`res/console-src/src/core/runtime.js` 新增 `remount()/adopt()`——函数组件重渲染时 `props.children` 里的 vnode 会被新旧两棵树共享，`patchVnode(old, new)` 遇到 `old === new` 把对象标死后下一轮重建重复 DOM，导致复制按钮每次重渲染内容翻倍（`!更新` → `!!更新更新` → `!!!更新更新更新`……）。现在已挂载 vnode 进入新树前克隆为未挂载的壳；一次点击后指令文本与节点数恒定（旧版 4 次点击 37 字/5 节点膨胀到 259 字/23 节点）。顺带修复插件深链首屏 `pkg` 未就绪时读取 `pkg.panels` 的空指针报错。
- **配置页移除「其他保留的配置键」**：删除 `ExtraKeys` JSON textarea 区域与 `legacyHidden` 白名单；未知键保存时仍原样保留。通过宿主 `remove_keys` 清理 7 个插件 84 个确认废弃的历史键（stats 6、ambient 52、ai_news 7、welcome 16（先把生效中的 `welcome_text` 固定进 `join.text`）、keyword_guard `exempt`、oai `media`、webshot `allow_private_hosts`）。
- **功能页筛选器全平铺**：用途筛选改为移动 4 列等宽网格（4+3 两行，桌面带图标胶囊 wrap）+ 移动端短标签；状态筛选升级为数字 + 名称的统计条（读数与筛选合一、随用途/搜索联动计数、0 值弱化）；排序并入「显示 N 项」行；发现页空态不渲染筛选。同类横滑筛选器全站平铺（帮助分类、事件类型、范围快速筛选、失败原因、配置分区定位移动端 `分区 ▾` 下拉 / 桌面 wrap）；任务页删除与统计条重复的横滑状态行；触屏常显指令复制图标；`PageHead` 重排为标题+操作同行、副标题整行（移动端每页多出约 44px 内容空间）。三方案 390px 实测对比后择优（`docs/design-12.2.0.md`）。
- **Logo 重设计「翡翠明眸」**：Lumen 默认强调色 `#007650` 满格底 + 纸白 `#F7FEFA` 杏仁明眸 + 薄荷 `#A7F3D0` 种子瞳与双叶嫩芽，去渐变/光晕/高光/微星；16px favicon 用同构图 16 网格专用版。`scripts/make-icons.py` 一次生成并校验 18 处产物（SVG/PNG/maskable 安全区/monochrome/apple-touch/shortcut/sprite `#i-logo`/manifest 内容哈希/宿主兜底页），`--check` 18/18；`mask-icon` 颜色改 `#007650`。
- **验证**：`tests/ui_v12.py` 19/19；`scripts/ui_v12_audit.mjs` 124/124（60 页面组合 0 溢出 0 异常，47 状态 17,862 文本节点 0 对比度违规，17 交互全过）；`cargo test --locked --offline -p acumen-host` 28 passed / 6 ignored；`make-console-tokens.py --check` 通过；`console.css` 107,970 B、`app.js` 407,687 B、`theme.js` 9,398 B、`index.html` 16,459 B；生产只读 `ui_prod_check` 与云端校验见 `docs/RELEASE.md`。
- **发布与生产**：宿主 12.2.0 release 26,464,968 B sha256 `b54b8054…`；console-assets 30 文件（bundle 29 项 sha256 `6cc75508…`，key_id `dbfc4131…`）重新签名；发布过程中发现宿主 `remove_keys` 被旧值兜底加回，已修复（`finalize_saved_table` + 单测）并重发 core/12.2.0（11,445,886 B sha256 `5f9e7996…`）；本机 `~/acumen` 原子升级（PID 9807，回滚点 `architecture-upgrade-20261228T062551Z`）与清理 7 个插件 84 个历史键（remaining extras {}）；阿里云静态镜像发布 console/12.2.0、core/12.2.0、install/notes/SHA256SUMS/离线包，云端核验 53/53；生产只读巡检 36/36；GitHub Release v12.2.0。

## 12.1.0

**统计 2.1.0 全面超越 V1、真实昵称/头像卡片、satori-wx 微信头像与 WebUI 头像叠加修复、统计引擎 v3（宿主/控制台 12.1.0；stats 2.1.0、wordcloud 1.1.0；SDK 6.1.0、proto 3.10.0；其余 27 个插件包不变；TUF v56→v57，405 目标）。**

- **统计插件 2.1.0 全面恢复并超越 V1**：`parse/report/chart/push` 重写；严格锚定句式与全部别名、全角数字、近 N 天任意窗口；范围（本群/跨群/所有群/我的/本群我的/跨群我的）与周期（今日/昨日/本周/上周/近 N 天/本月/上月/今年/去年/总）全覆盖，上一期对齐环比；指标覆盖发言/字数/文本/表情/图片/语音/视频/消息类型/艾特他人/被艾特/回复他人/被回复/8 类禁言榜（被禁言人/管理员 × 次数/实际时长/单次最长/标称时长），并新增「被禁言」等自然别名；排行榜/走势/个人双轴报告/分群参与榜/分群多线/小时走势；无法成立的组合给出明确引导拒绝；人数上限 100。
- **真实昵称与头像卡片**：存储层新增 `stats_user_profiles` / `stats_group_profiles` 与触发器，保留每个用户/群最新非空昵称与头像；插件新增 `avatar.rs`（内存+磁盘 72h 缓存、并发下载、`image` 缩放 44/64px JPEG、失败冷却与首字回退），卡片展示真实头像、奖牌环、OKLCH 同色相四色、★本人标记、参考网格与条末手柄；Lumen 澄明（默认）/暖纸编辑/雾蓝精密三主题；词云优先调用 wordcloud 1.1.0 新增 `wordcloud.tokens` jieba 分词服务，失败回退内置二元词频；出图失败自动回退完整文本。
- **推送体验**：`push_text_enabled` 恢复 V1「先发文字小结再发卡」语义，新增 `push_text_only` 纯文本模式；日报/周报/月报/早安/午间/当日/上周/上月回顾支持排行榜+走势+类型+词云组合。
- **satori-wx 微信头像修复**：适配器处理 login-added/updated/removed 生命周期事件，合并而非覆盖连接 profile（保留已有头像/昵称），补充 `headimg`/`headimgurl` 字段，READY 后头像为空时补查 `login.get`；宿主 `/api/avatar` 按当前连接头像 URL 校验缓存（URL 变更立即刷新、上游失败回退旧缓存、ETag/304 保留、支持 `//` 补 https）。生产微信连接头像由空恢复为 URL，`/api/avatar?login_id=wechat:…` 返回 JPEG，WebUI 真实浏览器核验微信头像加载成功。
- **WebUI 头像叠加修复**：新增统一 `Avatar` 组件，有图片时只渲染 `<img>`、不再叠加首字文字，图片加载失败才回退 `.avatar-mono`；头像地址经 FNV 哈希版本参数即时刷新；首页与设置页统一使用。真实 Chromium 生产巡检：2 个账号头像 `imgs=loaded=2`、`mono=0`、`overlay=0`，微信头像已加载。
- **物化统计引擎 v3**：新增 `stats_mentions_daily` 艾特日物化表与 INSERT/DELETE 触发器（写 O(1) 去重回填）、`stats_agg_v3` 幂等单事务重建、后台启动回填（不阻塞查询，未就绪走原始表单次扫描回退）、`Db.revision` 精确失效缓存（键含授权身份与去 token 参数）、无 GROUP BY 直读聚合行、`idx_stats_agg_user_day` / `idx_stats_reply_cover` / `idx_mentions_daily_cover` 覆盖索引；生产 315 万消息首次启动回填聚合 177,214 行、艾特日表 6,271 行、资料 20,677 条。
- **性能**：`scripts/bench_stats_sql.py` 在 3,148,744 条生产库副本 7 天窗口实测：旧 15 条全表聚合 486.05 ms → 新引擎 5.86 ms（**82.9×**），冷缓存 710.58 → 6.32 ms（**112.4×**），精确状态缓存命中 >1000×；分项小时活跃 71.9×、被回复 83.2×、艾特榜 5.8×、艾特走势 12.1×（`docs/performance/stats-2.1.0.json`）。release 宿主在同量级生产数据副本上实测 `!统计 本群 近7天` 宿主查询 13–22 ms、端到端回复约 55–60 ms，所有群走势 171 ms（180,919 条消息）。
- **验证**：`cargo test --workspace` 全过（storage 5、stats 4、adapter 14、host 27 passed/6 ignored 等）；`tests/stats_v2.py` 17/17、`tests/stats_history.py` 33/33、`tests/v1_restore.py` 65/65、`tests/ui_v12.py` 19/19、`tests/config_truth.py` 17/17；生产只读 `scripts/ui_prod_check.mjs` 36/36（`docs/prod-ui-results-12.1.0.json`）、头像 UI 真实浏览器校验（`docs/avatar-ui-check-12.1.0.json`）、云端核验 `docs/cloud-verify-12.1.0.json`。
- **发布与生产**：TUF v57（405 目标，新增 stats 2.1.0 / wordcloud 1.1.0），阿里云只读静态镜像原子发布 console/12.1.0（30 文件）、core/12.1.0（11,446,867 B sha256 `6f0d9f22…`）、install/notes/SHA256SUMS/离线包并核验；本机生产 `~/acumen` 升级 12.1.0（PID 6620，双 Satori 在线、微信头像已恢复、config validate 29 插件通过、`update check` 收敛 TUF v57 与 console/core 12.1.0）；回滚备份 `~/dev/backups/acumen-pre-12.1.0-20261228-131632` 与 `~/acumen/backups/architecture-upgrade-20261228T052407Z`。

## 12.0.2

**统计插件 V1 全功能恢复与超越：物化增量统计引擎、全量榜单与走势、Lumen 三风格数据卡片（宿主/控制台 12.0.2；stats 2.0.0；SDK 6.1.0、proto 3.10.0；其余 28 个插件包不变；TUF v55→v56）。**

- **物化增量引擎（26–63× 整查、单指标 118–168×、命中缓存 >1000×）**：`crates/storage` 新增 `stats_daily_agg` / `stats_hour_agg` / `stats_reply_agg` 三张预聚表与 INSERT/DELETE 触发器，写入 O(1) 维护，存量一次性重建（`meta.stats_agg_v1` 幂等）；`crates/host/src/services/stats.rs` 重写 `stats_query`，按北京自然日把整日切片走聚合表、仅不足一日的边界日按秒回原始表，单次事实集一趟算完全部指标、榜单、走势、类型、互动、禁言与个人/分群数据，禁言两本账一次遍历，不再对 messages 做十余次全表扫描；另加精确状态缓存（键含 messages MAX(id)，新消息即刻失效）。
- **V1 统计口径零降级并超越**：完整恢复严格锚定句式与全部别名、全角数字、禁言次数/实际时长/单次最长/标称时长/管理员禁言 8 类榜、去重艾特与回复双向榜及按日走势、消息类型六类构成、字数/文本/表情/图片/语音/视频指标、`本群我的…排行榜` 一行位次与占比、`本群我的…走势` StatCells+环比+我/本群双轴、`我的…排行榜` 跨群参与榜、`所有群…走势` 分群多线、24 小时活跃、定时日报与早安/午间/当日/上周/上月五组回顾、词云与多图推送，禁言走势给出引导提示。上限由 V1 的 50 人提升至 100 人，新增「近N天」任意窗口与禁言次数榜。
- **卡片设计三方向实测择优**：Lumen 澄明（选用默认）/ 暖纸编辑 / 雾蓝精密三套在真实 Chromium 2× 渲染对比（`docs/design-stats-2.0.0-compare.json`、`docs/screenshots/stats-2.0.0/`），主体对比度 15.75:1、次级 5.50:1；沿用 V1 五列头像横条「名次→头像→横条→数值→占比」与 OKLCH 亮度归一低彩度行色族、奖牌环、★ 本人标记、7 道参考线与条末手柄；消息类型构成条 + 六张信息卡、独立双轴折线（含峰值与图例「（右轴）」）、热词词云；出图失败自动回退纯文本，出图成功不补等价文字。
- **配置真实性与体验**：新增 11 个卡片与推送内容键（风格/画布宽/网格/手柄/头像列/字体族/聊天出图/走势卡/类型卡/词云），全部在代码中真实生效；`config_truth` 与 `stats_history` 契约全过。
- **验证与基准**：`scripts/bench_stats_sql.py` 在同机 3,146,550 条生产库副本上实测 7/30/365 天窗口：整查 386.85→14.89 ms（26.0×）/1508→41.4 ms（36.4×）/3933→98.8 ms（39.8×），冷缓存 35.6–63.1×；小时活跃 168×、被回复 118×，精确状态缓存命中 >1000×（`docs/performance/stats-2.0.0.json`）；`cargo test -p acumen-storage` 4/4、`-p acumen-stats` 3/3、`-p acumen-host` 27 passed / 6 ignored、`tests/stats_history.py` 34/34、`tests/v1_restore.py` 全过、`tests/features.py` 全过、`tests/config_truth.py` 全过。

## 12.0.1

**WebUI 精修：统一新 Logo 与 PWA/favicon 资产、未送达回执操作区重排、页面头窄屏换行、长列表渲染与后台轮询优化（宿主/控制台 12.0.1；SDK 6.1.0、proto 3.10.0；29 个插件包全部不变；TUF 保持 v55 历史目标不变，仅 console/core latest 写 12.0.1）。**

- **品牌资产统一**：`scripts/make-icons.py` 重绘「明眸微芽」标志（深墨蓝渐变底 `#273443→#16232d→#0a1118`、径向翡翠光晕、种子叠加光晕与高光、双层嫩芽、右下微星），一套生成源产出导航内联 `#i-logo`、`icon.svg`、16px 像素网格 favicon、32/192/512 PNG、maskable 192/512 与 SVG、monochrome 512 与 SVG、Apple Touch Icon 及 `manifest.webmanifest` 内容哈希；`res/console-src/sprite.html`、`res/console-src/index.html` 与宿主兜底页 `FALLBACK_HTML` 同步新标志与配色。`make-icons.py --check` 16/16。
- **未送达回执与页头排版**：回执卡操作区 `.rc-actions` 改为右对齐并以分隔线独立成区，移动端排为 2 列等宽网格（奇数末项整行），≤759px 判定操作行占满并对齐正文缩进；回执卡按警告/错误类别增加左侧 3px 状态色条；`.page-head` 操作行在 ≤520px 自动换行并右对齐，修复处理按钮偏左。
- **性能与移动体验**：记忆、任务、回执、事件四类长列表启用 `content-visibility: auto` 与 116px 占位高度，接近视口才参与布局绘制；`@media (hover: none)` 关闭桌面 hover 的位移与阴影；`res/console-src/src/core/data.js` 状态轮询从 `setInterval` 改为可暂停的 `setTimeout` 链，页面进入后台停止唤醒，回到前台立即刷新并恢复节奏。
- **构建与发布**：版本号 12.0.1（`crates/host/Cargo.toml`、`Cargo.lock`、Service Worker 缓存版本、`install.sh` 默认版本、`docs/release-meta.json`）；包体 console.css 105,639 B（gzip 19,709 B）、app.js 408,466 B（gzip 120,903 B）、theme.js 9,398 B（gzip 4,373 B）；宿主 26,925,608 B sha256 `4e582d9a4afc610c2680af76bff5d06b971254bb310579385c291213fc2849e0`。
- **验证**：`tests/ui_v12.py` 19/19、`make-icons.py --check` 16/16、`make-console-tokens.py --check` 通过、`cargo test -p acumen-host` 27 passed / 6 ignored、生产只读巡检 `scripts/ui_prod_check.mjs` 36/36（`docs/prod-ui-results-12.0.1.json`）且 `tests/ui_prod_check.py` 通过、云端校验 36/36（`docs/cloud-verify-12.0.1.json`）。

## 12.0.0

**WebUI 彻底重构：「Lumen 澄明」设计系统、自研零依赖运行时与 100× 级交互跃升（宿主/控制台 12.0.0；SDK 6.1.0、proto 3.10.0；29 个插件包全部不变；TUF 保持 v55 历史目标不变，仅 console/core latest 写 12.0.0）。**

- **Lumen 澄明设计系统**：重写 `res/console-src/theme.js` 为 OKLCH 语义引擎 v6——3 张纸面（晨白/暖纸/雾蓝）× 3 档强调风格（鲜明/平衡/克制）× 6 枚预设种子（翡翠/玄墨/湛蓝/鸢尾/绯红/琥珀）+ 自选色/图片取色 × 明暗 × 对比度（跟随系统/增强）；每套约 55 个语义令牌，`ensureContrast` 多轮约束下 360 个组合 × 38 组前景/背景配对（13,680 次断言）全部 ≥ 4.5:1（最低 4.55:1，`docs/theme-contrast-12.0.0.json`）；真实渲染 47 个页面/弹层状态、14,380 个文本节点 0 违规。排版令牌（9 级字阶、4px 网格、同心圆角 6→28px、四级层深、弹簧/缓出曲线）、字号/行距/版心偏好即时生效，`?theme=light|dark` 作为不落盘的临时预览且用户亲手切换主题时自动退出预览。
- **外壳与组件**：桌面 ≥1000px 248px 侧栏、760–999px 76px 图标轨、<760px 悬浮胶囊 Dock（含按住横滑预览切换）；顶栏桌面左置命令面板入口、页面标题只在各页 `PageHead`（消除重复标题）；统一原语（按钮/芯片/开关/分段/搜索框/字段/空态/提示/复制）与覆盖层（配置/面板/目录/帮助/贴纸弹层、选择器、命令面板、确认、Toast 可撤销、灯箱），全部带焦点陷阱、返回键闭环与深链 URL；44px 触控、焦点环、`aria-*` 语义与 `prefers-reduced-motion` 全局降级。
- **前端架构重写（零依赖）**：删除旧 15 层 CSS 与 739KB 单文件 `app.js` 及 17 个旧源文件；新 `res/console-src/src/` 为 34 个 ES 模块（约 8,400 行）：自研 VDOM/运行时（keyed diff、元素级事件、微任务批处理、全套 hooks、memo、ref 对象、受控输入）、切片订阅 store、历史栈路由与深链、SSE/ETag 数据层、schema 领域层、15 个页面与弹层；7 层 CSS 合并压缩为单文件 `console.css`。构建管线 `scripts/build_console.mjs` 重写（版本注入、sprite 内联、图标/manifest 哈希、SW 版本、压缩剖析开关），`make-console-tokens.py` 从引擎生成默认令牌并 `--check`。
- **页面重做**：首页（Hero 在岗卡/提醒/2×2 与 4 列快捷入口/最近与常用/机器人账号/实时动态，头像统一走宿主同源代理 `/api/avatar`）；功能库（memo 行、预缓存 NFKC 检索、批量悬浮栏、发现目录弹层）；插件配置工作台（schema 专用控件、吸顶工具栏、分区索引、草稿/差异/放弃/保存撤销、隐藏字段零渲染）；实时日志（系统日志 800 行零重建 `hidden` 筛选 + 事件流人话化、DOM 级逐词高亮、36 行/帧渐进挂载、SSE 跟随/暂停/回顶）；记忆搜索（筛选、上下文、键盘、进度与空态）；任务/运行状态（回执原因分组与处理建议、技术详情折叠）；设置四分区与目录选择器；外观与主题实时预览；OAI 专页、群聊搭话、更新与版本、审计、配置备份、帮助与指令速查、命令面板（Ctrl+K / /）。
- **性能**：`console.css` 478,308→104,248 B（gzip 75,927→19,341 B，−74.5%）；`app.js` gzip 157,328→120,862 B 并删除 `workspace.js`/`app.css`，冷传输 1,114→581 KB、请求 11→10；同夹具背靠背基准（`scripts/bench_ui.mjs`，`docs/performance/console-12.0.0.json`）：日志页就绪 446→19 ms（23.5×）、日志筛选同步 102.6→3.6 ms（28.5×）、事件筛选同步 32.1→14.5 ms（2.2×）、功能筛选同步 6→4.5 ms（1.33×）、配置筛选同步 4.4→4.1 ms（1.07×）、冷就绪 304→229 ms（1.33×）、切页 78.6→69.6 ms（1.13×）、打开 OAI 配置弹层 115→95.6 ms（1.20×）、主题切换 28.1→26.8 ms（1.05×）。
- **三方向实测对比**：晨光纸面 Lumen（选用默认）/ 琥珀宣言暖纸编辑风 / 雾蓝精密高密度风，真实 Chromium 渲染对比度（每方向 6,956 文本节点 0 违规）、首屏行高/可见行数/版心/令牌体积（`docs/design-12.0.0-compare.json`、`docs/screenshots/v1200/compare-*.png`）；详细设计规范与证据见 `docs/design-12.0.0.md`。
- **验证**：`scripts/ui_v12_audit.mjs` **125/125**（60 个页面×端×主题组合零溢出/零异常、47 个对比度状态 0 违规、17 项交互、`docs/ui-v12-results.json`）；重写 `scripts/ui_prod_check.mjs` 只读巡检（36 项，私有管道 CDP、拦截非只读/跨源请求、仅布尔输出）夹具 36/36 且 `tests/ui_prod_check.py` 通过；`tests/ui_v12.py` 静态契约、`tests/console.py`、`tests/update_assets.py`、`tests/e2e.py` 等按新资源名更新；删除 29 个旧版 UI 测试脚本；`make-icons.py --check` 16/16、`make-console-tokens.py --check` 通过。

## 11.0.1

**WebUI 指令速查/帮助与指令重做、管理与高级信息排版修复、聊天指令一键更新插件与插件批量管理（宿主/控制台 11.0.1；SDK 6.1.0、proto 3.10.0；新增 update 1.0.0，其余 28 包不变；TUF v54→v55）。**

- **指令速查与「帮助与指令」**：去掉嵌套卡片与灰底代码块/示例块，改为平面排版列表；前缀翡翠色、命令等宽粗体、参数次级文字，示例以 `·` 分隔并可点按复制；复制按钮带图标与「已复制」原位反馈；别名/作用域/其他前缀收为安静元信息行。帮助搜索缓存归一化 haystack；修复帮助吸顶条与滚动区 12px 露字；修复弹层焦点陷阱误把 SVG `<use href>` 当作可聚焦元素（`tests/console_pro.py` 77/77）。
- **管理与高级信息**：插件详情底部改为双栏（桌面）/单栏（移动）：权限逐条带勾选图标不再拼接成一串，权限标识折叠；安装信息 chips 截断、维护按钮统一等宽网格；说明文字去掉灰色盒子改项目符号列表；保持原选择器与测试兼容。
- **一键更新插件（新）**：`update` 1.0.0 提供 `!更新`/`!升级`/`!update`，支持检查、状态、插件 [名称]、框架、页面、核心、确认、回滚、帮助；默认只应用安全更新，锁版/跨主版本/新增权限项列出原因，可「更新 确认」一并应用；群聊仅群主/管理员或管理员名单，私聊与号主亲手消息可用，可在配置改为仅管理员名单；核心更新约 5 秒后自动重启并健康检查。宿主新增 `system_update` 服务（`status/check/apply/rollback_core`，全局互斥、审计）、`update::apply_many` 批量一次 reconcile、`App::install_packages_batch`/`uninstall_packages`、`pkg::install_batch_each`、`coreupdate::apply_core_with_delay`；更新插件自身延迟到回复后安装。
- **插件批量管理**：已安装页与发现页新增「批量管理」入口、轻量勾选行、全选/取消全选、底部悬浮操作栏（移动端在 Dock 上方）、统一确认清单与部分失败保留选择；宿主新增 `POST /api/plugins/batch`（install/update/uninstall，1–256 项）并写审计。
- **性能**：帮助搜索中位 0.9 ms；指令筛选首次 1.8 ms → 预热中位 0.1 ms（约 18×）；批量勾选切换 0.183 ms/次且 DOM 节点复用；生产冷就绪 236 ms / 暖就绪 156 ms / 切页 68.5 ms / 命令面板 41.5 ms / Dock 拖拽 1.095 ms/帧（`docs/performance/ui-v11.json`、`docs/performance/console-11.0.1.json`）。
- **验收**：`tests/update_plugin.py` 18/18 与 `scripts/ui_v11_e2e.mjs` 30/30；`tests/update.py` 14/14、`tests/plugins.py` 306/306、`tests/console_pro.py` 77/77、`tests/config_truth.py` 17/17、`tests/host_apis.py` 20/20、`tests/versions.py` 14/14、`tests/console.py` 通过；`cargo test -p acumen-host` 27 passed/6 ignored、proto 13 passed；生产只读 `ui_prod_check` 38/38、`ui_shadcn_e2e` 27/27、`ui_usability_67_e2e` 23/23、`ui_brand_home_e2e` 19/19、`ui_v69_e2e` 26/26、`ui_v10_e2e` 9/9、`ui_compat_legacy` 20/20、`ui_contrast_v6` 46 状态 0 违规；云端校验 27/27（`docs/cloud-verify-11.0.1.json`）。

## 10.1.0

**旧版 Android WebView（MIUI 12.5）弹层透明修复、Material 3 Expressive 表达层与双叶「明眸微芽」新 Logo（宿主/控制台 10.1.0；SDK 6.1.0；proto 3.10.0；28 个插件包全部不变；TUF 保持 v54）。**

- **旧 WebView 兼容（截图问题根因）**：`index.html` 首帧样式表之前运行能力探测，检查 `color-mix()`、`light-dark()`、`100dvh`、`:has()`、`:is()`、`inset`、`aspect-ratio` 与 `backdrop-filter`，写入 `html[data-cap]`；新增最后加载的 `res/console-src/compatibility.css`，为 legacy 路径重建纯色/纯 rgba 令牌，弹层/选择器/确认框/命令面板与遮罩强制不透明并关闭毛玻璃，关闭后的遮罩彻底不可见且不拦截点击；补充 `@supports not (light-dark/color-mix/100dvh)` 三组纯 CSS 兜底。`:has(input:checked)` 选中态由 JS 镜像为 `data-on`，顶部徽标让位与配置保存栏回退分别由 `data-top-badge`、`has-savebar` 驱动；移除 `replaceChildren`、`.at()`、`replaceAll`、`Object.hasOwn` 等较新 API，内联脚本移除可选链与空捕获。
- **构建基线**：`scripts/build_console.mjs` 将 JS 降到 ES2017、CSS 降到 Chrome 88 语法基线，把 `compatibility.css` 固定在最后；`console.css` 444,937→460,160 B（gzip 70,977→73,389 B，+2.4 KB），`app.js` 558,467→539,670 B（gzip 159,386→154,353 B，-5.0 KB）。
- **Material 3 Expressive 设计层**：新增 `res/console-src/express.css`（纯 transform/opacity/rgba，旧 WebView 同样可用）：顶栏三枚操作收拢为无描边图标按钮；按钮、卡片、首页快捷入口、导航图标、主题开关统一弹簧按压与 1–2px 抬升；数字使用等宽数字，长标题平衡换行；`prefers-reduced-motion` 下归零位移。
- **双叶「明眸微芽」Logo**：3 套方案在 16–512px 与深色底实测对比后选用 G 方案（眼睛上缘两片对称嫩芽、种子高光、Zinc 渐变 `#27272A→#18181B→#09090B` + 翡翠种子 `#10B981→#6EE7B7`）；16px 独立像素网格 favicon；`make-icons.py` 重生 16 项资产并同步 manifest、`index.html` 内联 `#i-logo` 与全部内容哈希；`make-icons.py --check` 16/16。
- **验收**：新增 `scripts/ui_compat_legacy.mjs`，在真实 Chromium 中强制降级 `CSS.supports()` 验证旧 WebView 路径 **20/20**（首页/弹层/遮罩/深色/外观选中态/溢出/异常，`docs/compat-legacy-10.1.0.json`）；生产只读 `ui_prod_check` **38/38**；`ui_v69_e2e` **26/26**、`ui_shadcn_e2e` **27/27**（工具格数量随旧迁移入口移除 8→7 修正）、`ui_brand_home_e2e` **19/19**、`ui_usability_67_e2e` **23/23**、`ui_contrast_v6` **46 状态 0 违规**；`tests/console.py` 通过、`tests/console_pro.py` **77/77**、`tests/ui_prod_check.py` 通过、`tests/ui_compat.py` **7/7**。生产只读性能：暖就绪 160ms、切页 52.7ms、命令面板 40ms、浮坞拖动 1.40ms/帧、0 JS 异常（`docs/performance/console-10.1.0.json`）。
- **发布与生产**：宿主 26,700,752 B sha256 `9981489535f6c37015c80dea2f11b12ae67915978f140b421f70b2408d69ed1a`；`dist/release-10.1.0` 生成 host gz 11,559,264 B、offline 57,362,751 B、repo 45,049,737 B、SDK 31,461 B、`install.sh` 129,663 B；阿里云发布 console/10.1.0（34 文件）与 core/10.1.0（gz 11,568,360 B），上传 38 文件/跳过 1276 基线，TUF 保持 v54，HTTPS 核验 33/33（`docs/cloud-verify-10.1.0.json`）；本机生产 `~/acumen` 原子升级 10.1.0（PID 23333，回滚点 `backups/architecture-upgrade-20261227T184009Z`），28 包/21 启用、双 Satori online+events_live+connected、`worker_errors=[]`、回执 failed 0/unresolved 0、`update check` 收敛 console/core 10.1.0；GitHub Release `v10.1.0`。证据 `docs/design-10.1.0.md`、`docs/release-10.1.0.json`、`docs/production-10.1.0.json`、`docs/prod-ui-results-10.1.0.json`、`docs/screenshots/v1010/`。

## 10.0.0 后续清理

**移除一次性 1.x 升级迁移通道与旧版本历史兼容代码；保留新版全部功能、数据格式、历史消息读取与冻结密码学常量。**

- 清理 `install.sh` 迁移参数/分支与旧版暂存清理；删除宿主旧版单体/2.x 插件包迁移模块、`/api/migrate` 路由、控制台迁移页/命令面板入口与 CLI 迁移命令，移除旧迁移测试与定位说明。
- 清理 `acumen2.db` 旧库名回退、`ACUMEN2_*` 环境变量兼容、旧目录/旧服务名兼容；移除 ai-news、oai、keyword-guard 等插件中仅服务旧版的配置别名与回退逻辑；保留当前 schema 字段、用户已迁移配置所需逻辑、`groups/private_users`、欢迎/潜水功能及 `hist:`/`legacy:` 历史消息读取。
- 保留全新/平滑升级、离线/在线安装、阿里云镜像优先与 GitHub 回退、云端脚本分发、Termux 打开自动唤醒、`acumen-帮助`、模块自动联动与首页「连接设置」直达账号页。

## 10.0.0

**首页「连接设置」直达账号页、知弦/知言模块自动联动与热重载、旧版 1.x 一次性升级迁移（临时通道，已在后续清理中移除）、Termux 打开自动唤醒与小白友好帮助；宿主/控制台 10.0.0（SDK 6.1.0；proto 3.10.0；28 个插件包全部不变；TUF 保持 v54）。**

- **首页「连接设置」自动切到「账号」**：根因是首页分区标题链接 `link('settings', '连接设置')` 调用 `jump(to)` 时没传分区参数，`data-part` 为空，进入设置后停在默认「日常」。现在链接与首页账号行统一带 `connections` 分区，点击后直接选中并渲染「设置 → 账号」（`ui_v10_e2e` 实测 9/9，生产只读同过）。
- **本机模块自动联动**：新增 `crates/host/src/satori_module.rs`，启用且地址留空的 `satori_qq` / `satori_wx` 账号自动读取本机模块端口与访问令牌（一次 `su` 同时读取两个模块，优先直读），无需手填 token；模块缺失/关闭/无授权在控制台给出中文提示；只在模块账号离线时按 2→4→…30s 退避重新读取，模块换端口/换令牌/重启导致掉线后自动重启连接；手动填写令牌优先，配置页新增「自动跟随」「已覆盖」「改用模块令牌（token_clear）」，列表/设置接口只给 `token_set` 不回显令牌。`config validate` 允许已知模块留空 url；`tests/module_follow.py` 7/7 验证初始自动连接、热换端口令牌、手动令牌覆盖与清除恢复。
- **旧版 1.167.0 一次性升级迁移（临时通道，已在后续清理中移除）**：10.0.0 曾临时提供旧版目录识别、旧服务停止、旧配置/插件数据/历史导入与核验后清理旧版的能力；随后已整体移除迁移参数、宿主迁移模块、控制台迁移向导与迁移命令，不再提供升级迁移入口。
- **小白友好**：安装器在 Termux `.bashrc` 写入受管自动唤醒块（尊重手动停止标记 `down`）；`acumen` 无参数/`help` 输出完整中文指令清单；新增 `acumen-帮助` 桌面快捷方式；安装完成说明重写为启动/停止/帮助/自动联动/不保留旧备份等直接可抄的步骤。
- **安装与云端特化**：安装器在线下载源新增阿里云镜像 `https://120.26.241.127/bot-updates/acumen-v3` 优先、GitHub 与加速站回退；云端同步托管 `install.sh`、`notes.md`、`SHA256SUMS*` 与离线整包并经 Caddy `@acumenV3` no-cache 路由（版本化 console/core 保持 immutable + precompressed gzip 直出）；本机生产升级 10.0.0、双 Satori 在线、`worker_errors=[]`，并将生产账号切换为模块自动跟随（`url=""`、`token=""`，微信令牌由模块实时读取）。
- **验收**：`cargo test --workspace` 全过（host 27 passed / 6 ignored，新增 4 项模块解析单测）；`tests/install.py` 105/105（8/8 场景）、`tests/console.py`、`tests/config_truth.py` 17/17、`tests/update_assets.py` 全过；`scripts/ui_v10_e2e.mjs` 9/9、生产只读 `ui_prod_check` **38/38**、`ui_shadcn_e2e` 27/27、`ui_usability_67_e2e` 23/23、`ui_contrast_v6` 46 状态 0 违规、`ui_brand_home_e2e` 全过；`make-icons.py --check` 16/16、`make-console-tokens.py --check` 通过；云端 HTTPS 校验 17/17 与 `install.sh`哈希一致。

## 9.0.0

**WebUI 五项体验修复与升级：OAI 专页直达修复、插件配置定位栏与回到顶部、点歌 B 站 Cookie 从视频解析一键同步、Zinc + 翡翠「明眸微芽」新 Logo（更小 PWA 主体）、运行状态成功图标垂直居中；配置滚动定位 2000 段压力基准 144.5×（宿主/控制台 9.0.0；SDK 6.1.0；proto 3.10.0；song 1.2.0；oai 2.2.0，其余 26 包不变）。**

- **OAI 专页直达修复**：打开插件配置弹层后点「打开 AI 供应商专页」此前触发异步 `history.back()`，`popstate` 又把页签切回旧页，必须重进功能页才生效。现在从弹层直达页签/切换页签用 `replaceState` 关闭并替换当前历史条目，`go-oai`/`go-ambient` 同步立即生效，返回键也不会回到旧弹层；覆盖功能页与配置页两条入口。
- **配置定位系统与回到顶部**：移动端配置弹层吸顶第二行常驻横向分区定位条（顶部按钮 + 分区芯片 + 计数 + 已改脏点 + 2px 进度线），桌面保留 sticky 左侧分区索引并增加顶部按钮；滚过 260px 显示 44px 浮动「顶部」。滚动高亮用缓存分区偏移 + rAF + 仅切换时写 DOM，筛选/展开高级设置/resize 自动重算；所有新触控目标移动端 44px、隐藏态移出焦点陷阱。
- **点歌 B 站 Cookie 一键同步**：`ConfigField` 新增可选 `sync_from`（`song.bilibili_cookie` → `video_parse.cookie`）；宿主新增 `POST /api/plugins/{id}/config/sync-field`，只允许密钥字段间同步，服务端读取视频解析真实 Cookie 并通过既有校验保存，响应/日志/审计均不回显密钥，重复同步幂等，源为空返回 409 中文引导。控制台密码框下方显示来源状态、「从视频解析同步」与缺源时的「去配置视频解析」；`bilibili_cookie`/`netease_cookie`/`llm_api_key` 改为 `secret` 密码框。
- **「明眸微芽」新 Logo 与更小 PWA 图标**：替换与 shadcn 调性不符的紫靛气泡为 Zinc 渐变底板 + 乳白单线条眼睛 + 翡翠种子瞳孔 + 嫩芽（见微 + 生长）；主体宽 59.1%（旧 68.1%）、maskable 50.8%（旧 57.2%），16px 独立像素网格 favicon；`make-icons.py` 重生 16 项资产、manifest 与 HTML 内容哈希；OAI 卡片（oai 2.2.0）同源 Logo 并切换 Zinc + 翡翠色板；移除未使用 `sprout.svg` 与 `.home-lead` 死样式。
- **运行状态空态居中**：`.recovery-alert.recovery-ok .recovery-alert-head` 改 `align-items:center`，绿色成功图标与文案块中心偏差 0.008px。
- **缓存与性能**：SW 升 `acumen-console-9.0.0`、外壳资源 `?v=9.0.0`，修复旧 CSS 缓存；2000 段配置滚动定位压力基准 8.669→0.060 ms/帧（**144.5×**，3 轮中位），真实 OAI 配置筛选 0.9ms / 跳转 2.0ms / 回顶 handler 1.2–2.4ms（`docs/performance/console-9.0.0.json`）。
- **验收**：`scripts/ui_v9_e2e.mjs` 19/19、`tests/cookie_sync.py` 16/16、`ui_shadcn_e2e` 27/27、`ui_usability_67_e2e` 23/23、`ui_v69_e2e` 26/26、`ui_brand_home_e2e` 19/19、`ui_audit` 42/42、`ui_contrast_v6` 46 状态 0 违规、`tests/console.py`、`console_pro.py` 86/86、`plugins.py` 306/306、`config_truth.py` 17/17、`update_assets.py` 22/22；`make-icons.py --check` 16/16、`make-console-tokens.py --check` 通过。

## 8.0.0

**Agent 运行时集中化与恢复页语义修复：OAI 成为唯一 Agent 能力层，搭话插件复用 OAI「管家大人」房间并保留世界人格特化策略；运行状态空状态的成功图标改用绿色语义色。**

- **统一 Agent 引擎**：OAI 新增 `oai.agent_run` 服务，集中处理房间基座、模型解析、工具目录、联网搜索/抓图、工具循环、取消、步数与调用预算。ambient 不再维护第二套模型-工具循环，后续 Agent 能力只需在 OAI 增加一次。
- **安全特化**：ambient 使用 `profile=ambient`，继承 OAI 房间的可靠性与分寸原则，保留当前群/私聊作用域、每日动作预算、人格与世界模拟；跨会话全局检索、宿主 shell、文件与数据库工具仍由 OAI full 房间独享。原 `agent_tools`/`agent_tool` 服务保持兼容。
- **运行状态空态**：`.recovery-alert-icon.ok` 显式使用成功色，修复「最近没有未送达的消息」左侧图标仍显示错误红的问题，并同步源码与压缩生产资源。
- **版本**：OAI 2.1.0，ambient 1.8.0。

## 7.0.0

**OAI 2.0 全量智能体修复与升级：full 档默认可用（admins 留空不再静默吞掉全部本地/群聊/Satori/终端工具）、Satori 协议与 QQ 141 项/微信 33 项平台专有动作自动 `/v1/internal/` 路由、`satori_history`/`history_search` 跨群跨私聊跨账号 scope=all 与 SQL 关键词过滤、宿主只读 `db_query` 与真实宿主 shell `exec_command`（`bash` 工具）让 Agent 直接查库/跑命令、单轮步数 24 与完整能力提示；查库 372.6× 提速（宿主/控制台 7.0.0；SDK 6.1.0；proto 3.9.0；oai 2.0.0，其余 27 包不变）。**

- **根因修复**：`admins` 留空时旧逻辑 `owner=admins.contains(user_id)` 恒 false，导致 full 档所有本地文件/群聊/Satori/终端工具被静默过滤；QQ 客户端手打消息 `qq-client:<self_id>` 也无法匹配管理员名单。现在留空=不限制，填写后仅名单账号可用并兼容 `qq-client:` 与 `manual_self` 的 `self_id`；`agent_owner_only`、任务载荷 `owner` 与提醒/ambient 统一。
- **Satori/QQ 全能力**：宿主 `satori_api` 能力快照 + `action_catalog` 自动路由（标准方法 `/v1/<method>`、平台动作 `/v1/internal/<action>`，裸动作名可用，兼容 `internal/`），按目录 `mutating/kind`/静态兜底分类读写，`title_display show` 特判；全部 QQ 141、微信 33 项可调；工具新增 `logins`，`list/describe` 输出参数/说明/读写/总数，支持 `login_id/platform/adapter` 跨账号与 `timeout_seconds`；`satori_read save`/`satori_api fetch`/`satori_action` 媒体/`view_image` 统一走宿主 `fetch_media` 支持 `internal:`/`base64:`/`data:`/http(s)。
- **Chat history**：`satori_history` 宿主 SQL 关键词（多词 AND + LIKE 转义）/用户/平台/群/会话/时间过滤与 1-200 分页、最新 N 条默认旧→新；`satori_history` 与 `history_search` 新增 `scope=all` 跨群跨私聊跨账号（`broadcast`），ambient 代调继续 `scope=grant` 并保留跨作用域拒绝测试。
- **Agent DB/shell**：宿主 `db_query`（`OPEN_READONLY` 连接、预编译语句缓存、参数绑定、列名、limit/文本截断、20s 超时、main/search 双库）与 `exec_command`（真实宿主 shell、实例根目录、环境注入、进程组超时终止、256 KiB/流限流）；oai `db_query`（schema/query）与 `bash` 工具（`host_shell_enabled` 默认 true、超时默认 30s），保留 `run_terminal` proot 沙箱；子助手/工作区工具链同步可用；系统提示注入当前时间/账号/实例路径/数据库路径与能力指南，`chat.max_searches` 6→24、工具结果 24k、上下文压缩 60k、`satori_read` 200/`satori_api call` 300/`view_image` 24；`satori_action` 支持原始 XML；修复提醒任务换行粘连与记忆页搜索框 13px 样式回归。
- **性能**：生产 2.5 GB 主库同索引查询 30 轮：`sqlite3` CLI 每次 spawn 中位 6.334 ms → 宿主 `db_query` 只读预编译池 0.017 ms = **372.6×**（`docs/agent-db-bench.json`，`python3 scripts/bench_agent_db.py --root ~/dev/acumen3`）。
- **验收与发布**：新增 `tests/oai_agent_full.py` 11/11；`cargo test --workspace` 全过（host 23/6 ignored、oai 20、storage 3 等）；`tests/console.py` 111/111、`console_pro.py` 86/86、`plugins.py` 306/306、`oai_ext.py` 23/23、`oai_image_search.py` 20/20、`tools.py` 13/13、`memory_search.py` 37/37、`memory_recall.py` 7/7、`config_truth.py` 17/17、`redesign.py` 60/60、`receipts.py` 29/29、`v1_restore.py` 等通过；TUF v51→v52（397 目标，44 上传/1,118 跳过）阿里云 HTTPS 哈希一致、precompressed gzip console.css 70,090 B、latest/metadata no-cache；本机生产 7.0.0/oai 2.0.0 上线（PID 9392，备份 `~/dev/backups/acumen3-pre-7.0.0-20261227-190418`），双 Satori 在线、worker_errors=[]、doctor/config validate ok、update check 收敛 v52；生产只读 UI 37/37、品牌 19/19；GitHub Release v7.0.0。

## 6.9.0

**五项 WebUI 体验修复与性能升级：技术详情跨轮询零重建（keyed DOM morph）、微芽气泡新 Logo 统一站点与 PWA 图标、首页在岗卡晨光纸面/抬升石墨、顶部未送达徽标 24px 紧凑胶囊、Magic UI/Kokonut 放射灯主题开关（View Transition 百分比 clip-path）；oai 1.15.0 卡片同源 Logo（宿主/控制台 6.9.0；SDK 6.0.0；proto 3.8.0；oai 1.15.0，其余 27 包不变）。**

- **技术详情自动收起修复**：根因是恢复页每 4 秒轮询后只要有回执字段变化就 `content.innerHTML = html` 重建整页，`<details open>`、节点身份、焦点与滚动全部丢失（忽略历史折叠也因未同步 store 标志而重绘丢失打开状态）。6.9 为回执/任务技术详情与历史折叠加稳定 `data-dkey`，`toggle` 事件持久化 open 状态到 `store.openDetails`，重绘/切页/筛选均恢复；恢复页与任务页改为 `data-mkey` keyed DOM morph，只更新变化属性/文本，同 id 卡片节点复用一个不换；修复列表出现新任务时 keyed 卡片被错配导致详情被替换的边界；日志面板改就地更新文本节点。生产数据实测轮询更新时失败区子节点 **0 增 / 0 删**（基线整页 256 元素重建并自动收起详情），详情节点身份与展开状态保持；`ui_v69_e2e` 26/26 覆盖跨轮询、收起保持、跨页面返回、已忽略历史与后台任务详情。
- **微芽气泡 Logo 与站点/PWA 一致**：采用用户认可的 oai 回复卡片「气泡 + 双瞳 + 嫩芽」母题精修（紫靛渐变砖 `#7C6BFF→#573BDD→#332196`、-7° 白色气泡、胶囊双瞳负形、薄荷叶），16px 独立整数像素网格 favicon；`make-icons.py` 重生成 16 项资产并同步 `#i-logo` 内联符号与 oai 卡片（oai 1.15.0）；manifest 与所有图标 URL 内容哈希化、`<link rel="manifest">` 带 manifest 哈希、宿主对 manifest 改 `private, no-cache`、Service Worker 升 `acumen-console-6.9.0` 且 manifest 走网络，解决网站与桌面安装图标不一致/旧缓存残留。3 套方案实测对比见 `docs/console-design-options-6.9.0.json`。
- **首页在岗卡「晨光纸面」**：浅色由 Zinc 950 纯黑改为近白 `#fbfbfa` 晨光纸面（左上暖琥珀光 + 右上低饱和翡翠光 + 极轻点阵、深色文字），深色由纯黑抬升为 `#17171b` 石墨渐变与柔和光感；主/次按钮、指标、点阵全部令牌化，浅/深文字与按钮对比度 ≥4.5:1；390 宽在岗卡保持 239px 高。
- **顶部状态徽标紧凑化**：外层保持 44px 透明触控热区，内层 `.badge-face` 收紧为 24px 高、999px 圆角、5px 状态点、错误/警告语义容器；不再让 44px 高的背景块上下留白。移动端有徽标时品牌文字让位给徽标与操作区，Logo 仍 ≥44px 可点回首页，顶栏不截断不溢出。
- **放射灯深浅色开关**：顶栏新增 `#btn-theme`（移动 44px / 桌面 36px），采用 Magic UI Animated Theme Toggler 的百分比 `clip-path` 径向 View Transition（修复 Chrome 高 DPR 首帧错位 #989/#990）与 Kokonut Switch Button 日月形变；460ms 揭示从按钮中心扩散，`prefers-reduced-motion` 或无 `startViewTransition` 瞬时切换，重入保护；持久化复用 `appearance` 引擎，`aria-pressed/label/title` 同步。
- **验收**：`ui_v69_e2e` **26/26**（新）；`ui_shadcn_e2e` 27/27、`ui_brand_home_e2e` 19/19、`ui_usability_67_e2e` 23/23、`ui_contrast_v6` 46 状态 0 违规、`ui_prod_check` **37/37**（新增首页光感/主题开关/新 Logo/紧凑徽标/技术详情稳定只读检查）、`tests/ui_prod_check.py` 通过；`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`tests/update_assets.py` 22/22、`cargo test -p acumen-host` 21 passed/6 ignored、`cargo test -p acumen-oai` 18 passed、`make-icons.py --check` 16/16、`make-console-tokens.py --check` 通过。证据 `docs/v69-e2e-6.9.0.json`、`docs/design-6.9.0.md`、`docs/console-design-options-6.9.0.json`、`docs/performance/details-morph-6.9.0.json`、`docs/performance/console-6.9.0.json`、`docs/screenshots/v690/`。
- **发布与生产**：宿主/控制台 6.9.0、oai 1.15.0；TUF v50→v51（396 目标，上传 44 文件 / 跳过 1,077 基线），阿里云 HTTPS 哈希全部一致，`@acumenV3Immutable` immutable + `precompressed zstd gzip` 直出 `.gz` 侧车（`console.css` 70,061 B 与本地一致）、latest/metadata `no-cache`；本机生产 `~/dev/acumen3` 原子升级 PID 22665（备份 `~/dev/backups/acumen3-pre-6.9.0-20261227-181924`，回滚点 `architecture-upgrade-20261227T101926Z`），28 包/21 启用、oai 1.15.0 worker 22726、双 Satori online+events_live、`worker_errors=[]`、doctor/config validate ok、回执 failed 1/dismissed 49/unresolved 0、`update check` 收敛 v51/6.9.0；GitHub Release v6.9.0。

## 6.8.0

**Acumen A 品牌重构与左上角回首页：几何 A + 翡翠种子新 Logo、移动顶栏/桌面侧栏刊头双入口、首页 DOM 快照复用与空闲/悬停预热、桌面顶栏去重显页名、插件长摘要两行截断修复与云边缘 precompressed gzip 特化（宿主/控制台 6.8.0；SDK 6.0.0；proto 3.8.0；28 个插件包不变）。**

- **左上角回首页**：补齐 `#brand-home` 缺失的点击逻辑，图标或名称子元素点击均调用 `goHome()`：非首页关闭弹层/走既有未保存守卫后 `enterTab('home')` 并滚动到顶，URL 去掉 `tab=`；已首页回顶；按下触发 460ms logo 按压 + 光环反馈（仅 transform/opacity，减少动效直切）。桌面 ≥1080px 新增侧栏刊头 `#side-brand-home`（logo + 知微 + ACUMEN + 在线状态，52px 高），顶栏重复品牌移除并常显当前页名；<1080px 保留顶栏品牌。侧栏品牌明暗对比度 7.36–19.9:1。
- **Acumen A · 种子新 Logo**：几何 A（Acumen 首字母）+ A 内部翡翠种子/瞳孔（见微 + 生长）；Zinc 渐变墨块 + 右上翡翠光晕 + 内描边，3 个矢量元素、左右对称 99.9%，16px favicon 独立像素网格重绘；`scripts/make-icons.py` 重生 16 项资产（16/32/192/512、maskable、monochrome、apple-touch、3 shortcut、manifest 与 HTML 内容哈希）。3 套完整方案实测对比见 `docs/console-design-options-6.8.0.json` 与 `docs/screenshots/v680/logo-options.png`。
- **性能**：新增主页面快照缓存（home/installed/available/config/updates）：离开时保存 `.page` 节点，返回 sig 一致即 `replaceChildren` 复用节点；非首页空闲（`requestIdleCallback` 320ms）或品牌 `pointerenter`/`focus`/`touchstart` 预热首页快照；`animatePageEnter` 常规路径不再强制 reflow，`content.focus()` 延后到下一帧，底部导航胶囊合并 rAF，顶栏滚动状态用目标位置判断。生产只读实测点击品牌 handler 6.5ms（冷直达 10.3ms、侧栏 7.9ms；6.7.0 基线点击无响应、首页切页到 rAF 35.8–40.2ms），首页节点身份保持不重建；模板构建与 HTML 解析降为 O(1) 节点切换。
- **密度修复**：shadcn 高优先级 `.task-copy small { display:block }` 覆盖插件行两行截断，长摘要卡片撑到 155px；在 `usability.css` 最终层恢复 `.plugin-card` / `.avail-row` 两行省略（卡片回到 ≤90px），`tests/ui_prod_check.py` 夹具与长摘要场景通过。
- **验收**：`scripts/ui_brand_home_e2e.mjs` **19/19**（新几何/图标与名称点击/快照复用/回顶/弹层关闭/冷直达/桌面侧栏/平板/三档响应式/减少动效/侧栏对比度/零异常）；`ui_shadcn_e2e` **27/27**、`ui_contrast_v6` **46 状态 0 违规**、`ui_usability_67_e2e` **23/23**、`ui_prod_check` **32/32**、`tests/console.py` **111/111**、`tests/console_pro.py` **86/86**、`update_assets.py` **22/22**、`cargo test -p acumen-host` **21 passed / 6 ignored**、`make-icons.py --check` **16/16**。证据 `docs/design-6.8.0.md`、`docs/console-design-options-6.8.0.json`、`docs/brand-home-e2e-6.8.0.json`、`docs/shadcn-e2e-6.8.0.json`、`docs/contrast-6.8.0.json`、`docs/usability-6.8.0.json`、`docs/prod-ui-results-6.8.0.json`、`docs/screenshots/v680/`。
- **发布与生产**：宿主/控制台 6.8.0；TUF 保持 v50（395 目标，39 文件上传 / 1,041 基线跳过）；阿里云 HTTPS 哈希一致，版本化资源 immutable、latest no-cache；云端特化 Caddy 2.11.9 `@acumenV3Immutable` 启用 `precompressed zstd gzip` 直出构建期 `.gz` 侧车（68,905 B 与本地字节一致，`Content-Encoding: gzip` + `Vary: Accept-Encoding`）。本机生产原子升级 PID 8448（备份 `~/dev/backups/acumen3-pre-6.8.0-20261227-091718`，回滚点 `architecture-upgrade-20261227T091720Z`），28 包/21 启用、双 Satori online+events_live、worker_errors=[]、doctor ok、`update check` 收敛 console/core 6.8.0；GitHub Release v6.8.0。

## 6.7.0

**WebUI 排版精修与全站分页手势：功能筛选等宽网格、最近使用 2×2 对齐、任务页渐进加载替代展开全部、配置工作台对齐与去噪、功能页/设置四分区左右滑手势（宿主/控制台 6.7.0；SDK 6.0.0；proto 3.8.0；28 个插件包不变）。**

- **功能页筛选**：新增最终层 `res/console-src/usability.css`，修复 shadcn 覆盖导致筛选胶囊宽度参差与换行不齐；移动端用途/快速筛选统一 3 列等宽网格（全部胶囊 109px、44px 高、左对齐），桌面两列 + 全宽底栏；摘要高度 54px、居中偏差 0.008px，实时显示全部用途/状态/排序摘要；原位显隐零闪烁保留。
- **最近使用**：补齐被 6.5 清理掉的 `.recent-strip/.recent-list/.recent-dot` 样式，移动端 2×2、桌面 4 等分网格，全部 44px 高 / 166px 等宽，图标与文字水平居中，单行省略并带时间提示。
- **后台任务**：移除无意义的「展开全部/收起任务」——此前一次渲染 120 条撑到 27,984px 且 `content-visibility` 估算 210px 与真实 92px 不符产生长空白；现默认 24 条 + 「再显示 24 条 · 剩余 N 条」原位追加（滚动位移 0px）。任务改为单列对齐行（状态/标题/时间/详情/操作），指标 3×2（桌面 6 列），状态筛选 3×2 等宽带计数、移动 44px；移除错配 content-visibility，详情轻量折叠。
- **配置工作台**：修复通用 `.p-field` 列方向覆盖总开关/布尔行导致开关掉行；嵌套对象字段改对齐卡片（桌面双列、宽字段整行、移动单列），去除固定对象重复标题与「添加子项」；重置按钮只在真实未保存脏态显示（修复非默认配置满屏「重置」）；模板说法卡片紧凑且 textarea 自适应内容（64–200px）；配图空态压缩横向条；保存栏移动端 ≤64px；28 插件 × 390/1280 巡检零溢出、零越界、清洁态 0 个可见重置。
- **手势**：统一横向分页序列 `首页 → 已安装 → 发现新功能 → 记忆 → 任务 → 设置`（循环）；已安装右滑进首页、左滑进发现；发现左滑进记忆、右滑回已安装；设置四分区（日常/账号/范围/维护）左右滑切换，边缘衔接任务/首页；跟手位移 + 预览胶囊（图标+名称），中途反向实时翻转，取消回弹，`Alt+←/→` 等价，尊重减少动效。
- **验收**：新增 `scripts/ui_usability_67_e2e.mjs` **23/23**；`ui_shadcn_e2e` **27/27**；`ui_contrast_v6` **46 状态 0 违规**（另任务页 120 条夹具明暗审计 0 违规）；`tests/console.py` **111/111**、`tests/console_pro.py` **86/86**、`cargo test -p acumen-host` **21 passed / 6 ignored**；28 插件配置 390/1280 巡检通过。证据 `docs/design-6.7.0.md`、`docs/usability-6.7.0.json`、`docs/shadcn-e2e-6.7.0.json`、`docs/contrast-6.7.0.json`、`docs/performance/console-6.7.0.json`、`docs/screenshots/v670/`。
- **发布与生产**：TUF 保持 v50（395 目标，39 文件上传/1004 跳过），阿里云 HTTPS 哈希一致 + immutable/no-cache + gzip；本机生产原子升级 PID 3292（备份 `architecture-upgrade-20261226T212634Z`），28 包/21 启用、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、回执未决 0、update check 收敛 6.7.0；GitHub Release v6.7.0（代码提交 `ca713d094b19f0adb05d3971ffcf80f795eb5c05`）。

## 6.6.0

**WebUI 四项问题修复与插件配置工作台精修：命令面板贴合内容、外观页去冗余、首页在岗卡移除 Logo 改单列、配置页单吸顶不重叠并压缩密度（宿主/控制台 6.6.0；SDK 6.0.0；proto 3.8.0；28 个插件包不变）。**

- **顶部搜索面板**：修复移动端 `top`/`bottom` 同时生效导致 fixed 面板被拉满视口、列表下方出现大片空白的根因；面板随内容收缩，列表最大高度内滚动；390px 实测高度 692→472px，底部空隙 1px。
- **外观与主题**：移除顶部「以 shadcn/ui 的语义令牌为底座」等冗余说明；清理首页/设置/命令面板中的实现名词；修复明暗分段图标引用缺失（改用 `i-sun`/`i-moon`）。
- **首页在岗卡**：移除比例失衡的 `.hero-art` 小 Logo 与 `heroArt()`，Hero 改为单列全宽（390px 高度 257→239px），桌面指标行恢复全宽。
- **插件配置页**：`cfg-nav` 取消吸顶，仅保留单条 sticky 搜索/筛选工具栏，彻底消除与「快速跳到」定位器约 12px 的重叠；插件头部压缩去重、字段间距与控件密度收紧、隐藏态重置按钮不占位；嵌套对象字段桌面双列网格、模板变量 chips 与分段控件单行横滑；修复 `warn.mode` 被错误降级为文本框的问题；配置索引改紧凑双列（桌面 67px / 移动 117px），潜水清理配置滚动高度桌面 -23.3% / 移动 -21.7%。
- **验收**：`ui_shadcn_e2e` **27/27**（新增面板空白、Hero 全宽、外观副标题、配置索引与吸顶不重叠回归）；`ui_contrast_v6` **46 状态 0 违规**；生产只读 `ui_prod_check` **30/30**；`tests/console.py` **111/111**、`tests/console_pro.py` **86/86**、`cargo test -p acumen-host` 21 passed/6 ignored；`make-icons.py --check`、`make-console-tokens.py --check` 通过。证据 `docs/design-6.6.0.md`、`docs/shadcn-e2e-6.6.0.json`、`docs/contrast-6.6.0.json`、`docs/performance/console-6.6.0.json`、`docs/screenshots/v660/`。
- **发布与生产**：宿主/控制台 6.6.0；TUF 保持 v50（395 目标，39 文件上传、967 基线跳过）；阿里云 HTTPS 哈希一致，版本化资源 immutable、latest no-cache；本机生产原子升级 PID 15937（备份 `architecture-upgrade-20261226T204129Z`），28 包/21 启用、双 Satori online+events_live、worker_errors=[]、回执未决 0、`update check` 收敛 6.6.0。GitHub Release v6.6.0。

## 6.5.0

**WebUI 切换 shadcn/ui 设计系统：Neutral/Stone/Slate + 单一翡翠信号色、纯图标 Dock、新芽几何 Logo、GLES 推送台统一视觉，删除 5 层历史 CSS 覆盖（宿主/控制台 6.5.0；SDK 6.0.0；gles 2.4.1，其余 27 包不变）。**

- **设计系统**：`res/console-src/shadcn.css` 成为最终设计层；`theme.js` v5 生成 shadcn 语义令牌（background/foreground/card/popover/primary/secondary/muted/accent/destructive/border/input/ring/signal/sidebar/radius），基底 Neutral/Stone/Slate、强调风格 鲜明/平衡/克制、强调色 玄墨/翡翠/湛蓝/鸢尾/绯红；旧默认 #4b5563 / 靛青默认自动迁移到 #18181b。
- **壳与组件**：桌面 216px 侧栏（窄屏 64px 图标轨）+ 顶栏 56px；移动 58px 纯图标浮层 Dock，primary 胶囊指示器、横滑预览与切换；Card/Button/Input/Tabs/Badge/Switch/Dialog/Sheet/Command 统一 shadcn new-york 语法（12/8/16px 圆角、2px 翡翠焦点环、仅浮层阴影、移动端全部可见按钮 ≥44px）；首页深色 Zinc 950 Hero + 新芽芯片雷达艺术图；设置/功能/外观/日志/回执/任务页高密度重排；外观页宽屏双栏 sticky 预览。
- **品牌与图标**：新几何双叶新芽 Logo（Zinc 底板 + 白/翡翠叶）与 16px 像素版；重新生成 SVG/16/32/192/512/maskable/monochrome/apple-touch 与 3 个 shortcut PNG；manifest 主题色 #fafafa/#09090b。
- **性能与精简**：删除不再加载的 `dock.css`、`expressive.css`、`polish.css`、`redesign.css`、`refine.css` 五层历史 CSS（约 85 KB 源码）；最终 console.css gzip 62,338 B；主题引擎仅外观页懒加载；首页就绪 133–190ms。
- **GLES 2.4.1**：`gles.html` 切换 shadcn/ui Zinc + 翡翠令牌、无衬线标题、8–16px 圆角、紧凑按钮/输入与分段控件；浅色弱化文字对比度 #666a6f（≥4.9:1）。
- **验收**：`scripts/ui_shadcn_e2e.mjs` **23/23**；`ui_audit.mjs` 通过；`ui_contrast_v6.mjs` **46 状态 0 违规**；`tests/console.py` **111 项通过**；`tests/gles.py` **148/148**；`cargo test --offline --locked --workspace` **213 passed / 0 failed / 11 ignored**；`make-icons.py --check` 16 项通过。证据 `docs/design-6.5.0.md`、`docs/shadcn-e2e-6.5.0.json`、`docs/contrast-6.5.0.json`、`docs/console-results.json`、`docs/gles-results.json`、`docs/screenshots/v650/`。

## 6.4.0

**GLES 2.3.0 令牌鉴权恢复与补推、控制台「克制」无侧栏精修（宿主/控制台 6.4.0；SDK 6.0.0；gles 2.3.0，其余 27 包复用已验证签名包）。**

- **故障根因**：6.3.0 误判远天站点「无需令牌」并删除 `access_token`/Bearer 请求头；真实站点 `/api/inbox`、`/api/pdf`、`/api/sort-guide` 均要求机器人 Bearer，生产升级后每轮 `tick` 在 `read_inbox` 401，且错误被包成 `Ok({"ok":false})` 导致宿主日志仍记 `job done`，GLES 静默失效：01:20–01:35 的 7 张新单、原版 PDF、待合并打印包全部没有推送给王师傅。
- **GLES 2.3.0 修复**：恢复 `Config.access_token`（secret，只写不读）与推送台「只读令牌」字段（留空不改，`overview` 只给 `token_set`）；所有收件箱/状态/统计/工作台/架位速查/纸单请求统一 `Authorization: Bearer`；HTTP 错误附状态码与站点 `error` 详情，401/403 明确中文提示；面板健康检查未设置令牌直接报「未设置令牌」；轮询级失败相同原因 5 分钟内只写一条 warn、恢复写一条 info；配置校验拒绝空白/换行/非 ASCII 令牌；mock 与真实站点同口径强制鉴权，新增缺失/错误/清空/恢复令牌、留空保留、PDF/速查鉴权与日志可见性回归。
- **控制台 6.4 精修**：移除侧栏抽屉/遮罩/顶栏菜单键与 Alt+M，首页右滑环绕到设置页；底部 Dock 向下滚动整条 `scale(.9)` 合成器缩放、点击远跳按距离 200–320ms 单调位移无过冲、横滑缓存布局指标；设置新增 8 个「工具与记录」入口并移除 `instance_name` 表单（后端保留）；功能页筛选只保留顶部一个 `N 项` 徽标，用途/快速胶囊换行，排序与清除收进筛选底部；`.recent-chip` 恢复 44px；Service Worker 版本 `acumen-console-6.4.0`。
- **验收**：`cargo test --locked --offline --workspace` 全过（gles 63 passed/5 ignored、host 21/6 ignored）；`tests/gles.py` **148/148**、`tests/features.py` 62/62、`tests/plugins.py` 306/306、`tests/console.py` 111 项、`tests/console_pro.py` **86/86**、`tests/redesign.py`（Chromium 60/60）、`tests/config_truth.py` 17/17、`tests/host_apis.py` 24/24；真实 Chromium：`ui_refine_e2e` **28/28**、`ui_v6_e2e` **19/19**、`ui_settings_gles_e2e` **38/38**、`ui_gles_touch` **20/20**、`ui_contrast_v6` **46 状态 0 违规**、生产只读 `ui_prod_check` **30/30**；性能探针 `docs/performance/console-6.4.0.json`。证据 `docs/design-6.4.0.md`、`docs/refine-6.4.0.json`、`docs/contrast-6.4.0.json`、`docs/ui-settings-gles-6.4.0.json`、`docs/gles-touch-6.4.0.json`、`docs/screenshots/v640/`。
- **发布与生产**：TUF v48→v49（394 targets，43 文件上传、886 基线跳过，timestamp sha256 `9d353293…`）；宿主 26,217,208 B `c3dfc3e4…`，gles 2.3.0 `946fb816…`（4,758,876 B），console bundle `25c0cdfc…`，core gz 11,352,007 B `7a9405e1…`；阿里云 HTTPS 哈希与 immutable/no-cache 响应头核验通过；本机生产 `~/dev/acumen3` 原子升级 PID 8819（gles worker 2.3.0 pid 8880），恢复令牌后立即向王师傅补推 7 张漏单卡片、7 份原版 PDF、21 页打印包（9 条 gles sent 回执），28 包/21 启用、双 Satori online+events_live+connected、worker_errors=[]、doctor/config validate ok、未决回执 0、`update check` 收敛 v49；GitHub Release `v6.4.0`。详见 `docs/RELEASE.md`、`docs/release-6.4.0.json`、`docs/production-6.4.0.json`。

## 6.3.0

**指令前缀列表管理、GLES 去令牌与单一配置面、订阅/接收人可读卡片与选择器、吸顶重叠修复（宿主/控制台 6.3.0；SDK 6.0.0；gles 2.2.0，其余 27 包复用已验证签名包）。**

- **系统设置指令前缀**：由单行文本输入改为可管理芯片列表——44px 删除键、主前缀标识/「设为主」、输入框+添加按钮、Enter 添加、常用前缀快捷添加；重复、超长、上限 8、至少保留一个都内联提示；保存仍写回 `command_prefix` 数组并即时热加载；真实 Chromium 删除芯片中位 0.3ms。
- **GLES 2.2.0 去令牌**：删除 `Config.access_token`、manifest 配置字段、面板表单、`token_set`、health/调度门禁与全部 Bearer 请求头；保存时顺手清理旧 `access_token`；`site.requests` 回归断言 Authorization 恒为空。
- **单一配置面**：proto `PanelDecl` 新增可选 `manages_config`（默认序列化省略）；GLES manifest 面板声明 true；控制台插件详情不再渲染 23 个配置字段/工具栏/保存栏/「中文设置」，只显示「配置与运行都在 GLES 推送台」入口卡；全部插件配置页直接打开面板；面板 sheet iframe 80dvh 作为唯一配置面。
- **GLES 推送台重做**：5 标签页（总览/订阅与接收人/站点与推送/认领与查找/预览试发）；单一 sticky appbar 包住标题行与标签栏，删除旧定位按钮，滚动重叠 0px；订阅组摘要胶囊（空名显示「发给 …」）、接收人可读卡片（平台徽标/备注/显式 ID/启停/打印包偏好/编辑/统计）、四来源接收人选择器（最近/通讯录/群成员/手动，目标格式即时校验）、折叠筛选摘要+内联自定义、周期时刻芯片、删除/放弃撤销 toast、M3 分段控件；站点/报告/纸单分卡设置。
- **验收**：`cargo test --locked --offline --workspace` 全过（gles 61 passed/5 ignored、host 21 passed/6 ignored）；`tests/gles.py` **135/135**、`tests/features.py`、`tests/console.py`、`tests/console_pro.py` **92/92**、`tests/plugins.py` **306/306**、`tests/host_apis.py`、`tests/config_truth.py` 通过；`scripts/ui_settings_gles_e2e.mjs` **38/38**、`scripts/ui_gles_touch.mjs` **20/20**、`ui_contrast_v6` **44 状态 0 违规**；证据 `docs/design-6.3.0.md`、`docs/console-design-options-6.3.0.json`、`docs/performance/console-6.3.0.json`、`docs/contrast-6.3.0.json`、`docs/ui-settings-gles-6.3.0.json`、`docs/gles-touch-6.3.0.json`、`docs/screenshots/v630/`。
- **发布与生产**：宿主/控制台 6.3.0、gles 2.2.0，TUF v47→v48（393 targets，43 文件上传、846 基线跳过，timestamp sha256 `7624c0e5…`）；宿主 26,207,592 B `31c20d1e…`，gles 2.2.0 4,765,780 B `fd9c5c87…`，console bundle `3fd6b4f9…`，core gz 11,351,144 B `948dd347…`；阿里云 HTTPS 字节与 immutable/no-cache 头核验通过；本机生产 `~/dev/acumen3` 原子升级 PID 28960（gles worker 2.2.0 pid 29023），28 包/21 启用，双 Satori online+events_live+connected，`worker_errors=[]`，doctor/config validate ok，回执 failed 0/dismissed 49/unresolved 0，`update check` 收敛 v48；GitHub Release `v6.3.0`。详见 `docs/RELEASE.md`、`docs/release-6.3.0.json`、`docs/production-6.3.0.json`。

## 6.2.0

**防撤回批量连撤真实图片保真、超限不丢图、媒体真 MIME/失败重试与纯文本安全（宿主/控制台 6.2.0；SDK 6.0.0；anti_recall 1.3.0，其余 27 包复用已验证签名包）。**

- **根因定位**：2 秒聚批路径 `deliver_many` 只拼 `plain_summary`，把图片/表情等一律写成 `[图片]`；单条路径仅内联图上传成功才走 XML，纯 `face`/`mface` 仍发文字；富媒体超出适配器元素/图片上限会整条降级文字；媒体下载失败被 `OnceCell` 永久缓存；内部无扩展名资源一律按 `.jpg`/`image/jpeg` 处理导致 GIF/PNG/WebP 错标；普通纯文本发送含 `<...>` 会被当成 XML 元素拒绝或吞掉。
- **anti_recall 1.3.0**：批量连撤合并转发卡按节点渲染真实内容——图片先按目标账号上传并在 `<message>` 节点内联 `<img src="internal:…">`，表情保留 `face`/`mface`，失败图片/语音/视频/文件在卡片后单独补发；单条富媒体因元素或图片上限被拒时改为文字说明 + 逐条真实媒体发送；媒体缓存按字节嗅探扩展名/MIME（PNG/GIF/WebP），预取失败不再缓存并在撤回时重试；单个媒体下载/上传失败只标记该媒体降级，不再静默丢失。
- **宿主/适配器修复**：`send_plain` 线上内容按 Satori 元素串转义 `& < >`，能力预检按纯文本处理，尖括号/标签样式文字可原样送达；保持合并转发折叠为单 `message` 元素与现有能力门禁。
- **验收**：`cargo test -p acumen-adapter -p acumen-anti-recall -p acumen-host`（adapter 13 passed、host 21 passed/6 ignored）；`tests/delivery_and_recall.py` **48/48**（新增批量连撤图片保真、5 图超限逐条保真、预取失败重试、PNG 字节嗅探、尖括号纯文本、纯表情保真 6 项；10 万行索引查询 1673×）。证据 `docs/delivery-recall-results-6.2.0.json`、`docs/release-6.2.0.json`。
- **发布与生产**：宿主/控制台 6.2.0（宿主 27,003,368 B sha256 `ac1f96ba…`，console 34 资源 + bundle `9c58c89a…`，anti_recall 1.3.0 2,255,300 B `14907ad0…`），TUF v46→v47（392 targets，43 文件上传、806 基线跳过，`metadata/timestamp.json` sha256 `c2de9a8c…`）；阿里云 HTTPS 字节与 immutable/no-cache 头核验通过；本机生产 `~/dev/acumen3` 原子升级 PID 24533（anti_recall worker pid 24592，双 Satori online+events_live+connected，`worker_errors=[]`，doctor/config validate ok，回执 unresolved 0/failed 0，`update check` 收敛 v47）；GitHub Release `v6.2.0`。详见 `docs/RELEASE.md`、`docs/release-6.2.0.json`、`docs/production-6.2.0.json`。

## 6.1.0

**设置工作室、GLES 2.0 去旧版兼容、未开启插件门禁与功能页筛选零闪烁（宿主/控制台 6.1.0；SDK 6.0.0；gles 2.1.0，其余 27 包复用已验证签名包）。**

- **配置阅读升级**：新增 `studio.css` 与设置工作室——顶部单行导航、即时搜索（名称/说明/键名，多词）、只看已修改、桌面分区索引/移动端分区开关、单层纸面分组、字段双列顶对齐、移除每字段重复「保存即生效」、未保存字段/分区/索引三层标记；真实 Chromium 搜索 0.3ms/次、输入 0.3ms/次；移动端滚动高度 -8.9%、桌面 -5.5%，同屏字段不低于旧版；10+ 插件 390/1280 无溢出。
- **放弃修改修复**：配置弹层吸底「放弃修改」此前因 `pro-discard-all` 未注册而无效；现恢复最近保存基线、清除错误与脏标记、保留滚动位置，snackbar 可撤销恢复草稿；表单底部共用同一逻辑。
- **插件未开启门禁**：点击未开启插件工作台改为弹出「启用并进入 / 去设置 / 暂不」，不创建面板 sheet/不加载 iframe；深链直接打开插件设置；宿主 `panel_get`/`panel_action` 返回 409 中文，`panel_page` 返回 409 门禁页；补齐 `toggle-feature` 即时保存。
- **筛选零闪烁**：功能页筛选改为原位更新——保留筛选面板/详情/现有卡片节点，只切换 `hidden` 并更新分组计数；`filter-body-in` 仅用户首次手动展开时播放一次；清除/切换无整页重建。
- **GLES 2.1.0**：新增「单页排序单自动两份」开关（默认开启：排序单 PDF 恰好 1 页时打印包/直发/附件补到至少 2 份，多页与配送单不变，索引记录规则与基础份数）；删除旧版单目标、旧格式/主题/类型别名、旧 Registry/seen/pdf_on/packed_deliveries 迁移、PDF GET 回退、旧 panel id/action 别名、`ACUMEN2_*` 环境变量；只保留显式平台 `subscriptions` 与 canonical 配置；页面重做为石墨纸感 M3E 分区卡片 + 锚点导航 + 未保存状态与「放弃修改」恢复；包体 -23.4%（6,078,168→4,656,828 B）；生产清理旧键。
- **验收与发布**：`console_pro` 86/86、`gles` 131/131、`plugins` 306/306、`ui_v6_e2e` 27/27、`ui_contrast_v6` 34 状态 0 违规、`ui_quality` 20/20、`ui_audit` 43/43、`ui_gles_touch` 12/12、生产只读 `ui_prod_check` 30/30；TUF v41→v46，阿里云 HTTPS 字节核验与 immutable 缓存，本机生产 6.1.0 + gles 2.1.0（PID 32521）与 GitHub Release `v6.1.0`。详见 `docs/design-6.1.0.md`、`docs/release-6.1.0.json`、`docs/production-6.1.0.json`。

## 6.0.0

**「墨韵」M3E 控制台重设计、抽屉跟手手势根治、命令面板与静态资源 4.5× 压缩（宿主/控制台/SDK 6.0.0；28 插件全部复用已验证签名包）。**

- **抽屉左滑关闭根治**：根因是旧 `.nav-drawer` 的 `animation: drawer-in … both` 在打开后持续覆盖内联 transform，左滑拖动时抽屉不动、仅遮罩变化（闪动），松手才跳变。6.0 移除关键帧覆盖，改用 GPU `translate3d` 状态机（open/dragging/settling）、拖动时禁用过渡、非被动 `touchmove` 阻止 Android Chromium `pointercancel`、速度/距离阈值、回弹/取消、过渡结束才隐藏并归还焦点，背景 `inert`。真实 CDP touch 测试 27/27：点击开→左滑关、首页右滑开→再左滑关、小位移回弹、快扫、Esc/遮罩/Alt+M、减少动效全部通过。
- **视觉与信息架构**：新增 `expressive.css` 最终设计层，形成「墨韵」体系——Noto Serif CJK 衬线刊头 × 无衬线正文 × 等宽读数；纸面分组列表替代嵌套卡片；M3 按钮层级（filled/tonal/text/outline）收敛按钮噪音；首页更紧凑（390px Hero 354px、4 快捷入口与 4 条最近功能同屏）；顶栏移除重复文字「指令」按钮改 44px 图标并新增全局命令面板（⌘/Ctrl+K 或 `/`）：页面、设置分区、28 功能与全部指令即时搜索/分组/键盘执行。
- **静态资源与运行时性能**：前端源迁至 `res/console-src/`，`scripts/build_console.mjs` 合并压缩 CSS（12→1 `console.css`）与 JS；宿主 `assets pack` 预压缩 gzip 并纳入签名 bundle，`serve_asset` 零开销下发 gzip/ETag/304/immutable/Vary；`/api/state`、`/api/logs`、`/api/events`、`/api/help` 大型 JSON 响应按需 gzip（生产 state 73,486 B）；Service Worker 外壳缓存使二次进入静态资源 0 网络字节并可离线打开外壳。实测冷传输 **1400→312 KB（4.49×）**、JS 677→153 KB（4.42×）、CSS 366→56 KB（6.54×）、请求 20→11；暖传输 311→81 KB（3.84×）；抽屉拖拽 56/60 帧真实位移、0.705 ms/帧；命令面板筛选 2.63 ms。
- **验证**：生产只读 `ui_prod_check` 30/30、`ui_v6_e2e` 27/27、对比度 30 状态 0 违规、`ui_quality` 20/20、`ui_audit` 43/43；`tests/ui_prod_check.py` 通过；`cargo test -p acumen-host` 21 passed / 0 failed；`tests/update_assets.py` 全过。设计 3 方案实测见 `docs/console-design-options-6.0.0.json`、`docs/design-6.0.0.md`，证据 `docs/performance/console-6.0.0.json`、`docs/screenshots/v600/`。
- **发布与生产**：宿主 6.0.0 26,243,360 B sha256 `a314dc55…`，console 6.0.0 34 签名资源 bundle `e0495fa7…`，TUF v41 不变仅新增 console/core 6.0.0 及 latest（39 文件上传、719 基线跳过），阿里云 HTTPS 哈希与 immutable/gzip 头核对；本机生产 `~/dev/acumen3` 原子升级 PID 24656，28 包/20 启用，双 Satori online+events_live+connected，`worker_errors=[]`，doctor/validate ok，未决回执 0；GitHub Release `v6.0.0`。记录见 `docs/release-6.0.0.json`、`docs/production-6.0.0.json`、`docs/RELEASE.md`。

## 5.1.0

**宿主自持目标句柄、构建缓存与能力预检修复（宿主/控制台/SDK 5.1.0；anti_recall 1.2.1、stats 1.3.1；其余 26 包复用 5.0.0）。**

- **目标边界**：SDK 新增不透明 `TargetRef`（`r1_` 句柄、worker generation 绑定、5 分钟过期、4096 上限）；宿主新增 `target.resolve`/`message.send`/`media.upload`，插件不再接触平台名、线网 ID、适配器登录或重试状态。anti_recall 1.2.1 跨平台转存按目标账号上传媒体，修复微信句柄发往 QQ 404 丢图；stats 1.3.1 补齐默认平台配置分组。
- **构建与运行时**：外部缓存隔离 target/APK/dex/日志；`scripts/araea`、`Makefile`、`workspace-layout.toml` 与边界检查落地 checker/test/perf/build 入口；release 使用 thin LTO、`codegen-units=8`、strip、panic abort。宿主二进制 40,183,264 B → 26,213,080 B（-34.8%）；启动/READY 1079 ms → 843 ms（-21.9%）；release 编译 159.7 s 隔离实测（cgu=8 首次 127.6 s，cgu=1 269 s），dev 增量 0.63 s；mock 事件 14.1 ms、发送 204 msg/s、慢发送控制面 p95 9.4 ms；32 MiB 流式上传宿主 RSS 峰值 +940 KiB；WX/QQ 暖构建 2.8 s / 4.1 s。
- **修复与验证**：合并转发折叠为单 `message` 元素、纯文本尖括号占位不计元素、事件日志平台别名、插件锁版缓存失效、mock 按序广播与能力声明；全量回归 43/43（含 target_ref 9/9、delivery_and_recall 42/42、plugins 306/306）、e2e 58/58、WX/QQ 测试与构建通过；TUF v40→v41、本机生产升级与 GitHub Release `v5.1.0` 完成。详见 `docs/RELEASE.md`、`docs/architecture-upgrade.md`、`docs/release-5.1.0.json`、`docs/production-5.1.0.json`。

## 5.0.0

**统一适配器契约、流式媒体与能力缓存（宿主/控制台/SDK 5.0.0；proto 3.8.0；oai 1.14.0、ambient 1.7.0、gles 1.2.0、webshot 1.3.0；适配器 satori-wx v0.34.0 / satori-qq 0.66.0）。**

- 三仓共享 `satori-link/v1` 契约升级（统一鉴权、READY/session epoch/sequence/resume、心跳、能力快照 digest/limits、`SendReceipt`/`RetryClass`、错误 envelope、`MediaRef`、health/status 公共字段）；宿主新增 `capabilities_get` 与 SDK 缓存；媒体全链路 64 KiB 流式上传；能力快照查询 440×、流式上传缓冲 -1024×。详见 `docs/architecture-5.0.0.md`、`docs/RELEASE.md`。

## 4.0.0

**三仓职责硬边界与 Acumen 宿主模块化：平台内核细节不再进入宿主/插件，统一身份/会话/目标/回执/存储/调度/包信任边界，实测检索与查询热点 100x+。**

- **Acumen crate 边界**：新增 `acumen-contract`（身份/平台资料/统一目标/错误/发送状态）、`acumen-storage`（WAL 连接池 + 预编译缓存 + 显式事务/备份）、`acumen-adapter`（连接生命周期/READY/会话 epoch/事件归一/上传/发送）、`acumen-bus`（去重与 epoch/sequence 门控 actor）、`acumen-auth`（Grant/session/权限与统一目标解析）、`acumen-outbox`（回执状态机/审计/幂等复用/回声 actor）、`acumen-history`（FTS5+jieba+修订号查询缓存）、`acumen-scheduler`（任务存储与调度 actor）、`acumen-package`（Ed25519/包格式/平台约束）、`acumen-media-core`（图库/资源句柄）；宿主拆分为 services/console/pipeline/receipts/directory 等薄模块，HTTP handler 只解析与响应。
- **统一身份与目标**：`platform:self_id` 规范登录 ID，adapter 声明 `platform_profile`（aliases/private+group 前缀/avatar/self_chat/拒绝前缀后缀）；会话 epoch/ID/sequence 贯穿 READY、事件、grant、bus 与回执，旧会话事件/授权丢弃或显式标记；所有目标统一解析，禁止按 `wxid_`/`@chatroom`/数字形状猜平台或隐式跨账号回退。
- **可靠发送与可审计回执**：发送幂等键必填（HTTP 头安全 ASCII 编码）、`confirmed`（兼容线网 `sent`）/`unknown`/`partial`/`failed`/`unverified` 语义、unknown 不盲重发、回声 actor 按消息 ID/内容/媒体指纹确认、全量状态转换写入 `receipt_audit` 并镜像旧审计表；跨平台发送绑定目标账号 login/platform/self_id/session。
- **锁与异步**：`TxnGate`/`KeyedGate` actor 票据替代跨 await 的 Tokio 锁；回执对账与 worker 启停按 key 票据串行；生产路径无 panic/unwrap 依赖。
- **插件去平台化**：oai/autoreply/anti-recall 消费宿主 `manual_self`；welcome/lurker 使用宿主头像/显式账号；stats/ai-news/anti-recall/gles/live-remind 统一 SDK Target 解析并显式平台；channel-info/group-title 移除平台属性回退；gles 状态/路由与命令按配置平台收敛；生产 `gles`/`live_remind` 配置与 gles 状态键迁移为显式平台。
- **适配器仓**：satori-wx v0.33.0 (76)、satori-qq 0.65.0 (220) 实现 platform_profile/session epoch/幂等缓存/协议契约同步，测试通过。
- **性能**：80k 行历史检索修订缓存 66.265ms→0.090ms = **740×**；10 万行 message_id 精确查询 24.264ms→0.0122ms = **1983×**；系统日志增量缓存 868.92ms→4.93ms = **176×**；80 条回执批量对账 HTTP 调用 80→1。证据 `docs/architecture-bench-4.0.0.json`、`docs/architecture-4.0.0.md`。
- **验证**：`cargo test --offline --workspace` 全过；`tests/satori_contract.py --validate --all-repos` + live 双适配器 18 项；e2e 58/58、delivery_and_recall 41/41、receipts 29/29、plugins 306/306、features 61/61、gles 127/127、routing 77/77、host_apis 24/24、console_pro 69/69；satori-wx `tests/run.sh`、satori-qq `test.sh` 通过。
- **发布与生产**：宿主/控制台 4.0.0，SDK 4.0.0；变更插件 gles 1.1.0（含 1.0.11 视觉语言）、live_remind 1.1.0、stats 1.3.0、anti_recall 1.2.0、ai_news 1.3.0、welcome 2.1.0、lurker 2.1.0、oai 1.13.0、autoreply 1.2.0、channel_info 1.0.3、group_title 1.1.2；TUF/GitHub Release/本地生产与阿里云分发见 `docs/RELEASE.md`、`docs/release-4.0.0.json`、`docs/production-4.0.0.json`。

## 3.25.1

**GLES 1.0.11：新单速递排序架黑色杠P 与黑色基础版一眼可辨，不再靠读文本黑P（仅插件 gles 1.0.11；宿主/控制台保持 3.25.0，其余 27 包不变）。**

- **件别视觉语言**：架位格新增专用暖橙信号色 `--md-variant-p`（浅色 #9d3607 白字 6.73:1，深色 #ffb27a 深字 7.47:1），与主色「本单描边」、三级色「试装」互不占用；杠P 格为斜纹暖橙底 + 1.7px 实色框 + 12px 切角 P 角标（左侧留出 11px 安全区不压槽位/方向）+ 漆名斜纹样块；基础版保持中性纸面与实色漆名条；试装格为紫调虚线框 + 10px 试角标。深浅主题、16/13 列密格与缩略图下均可先由形状/纹理识别，不依赖颜色单通道。
- **漆名减负与图例**：远天短标尾缀的 P/试 由角标承载，架位格不再重复（黑P→黑、科技品红试→科技品红），16 列密格长漆名不再挤占宽度；架位标题栏按需显示「基础 / P 杠P / 试 试装」图形图例，说明文字不再堆 P=杠P 文本；订单明细漆色胶囊、件别标记、汇总计数与行底高亮统一同一暖橙杠P 语义色。
- **验收**：`cargo test -p acumen-gles --locked` 60 通过（5 ignored 样张）；新增 `rack_cells_separate_black_p_from_black_base_without_reading_text` 单测；`scripts/ui_gles_cards.mjs` 真实 Chromium **16/16** 页通过（新增 `rack-variants` 明暗页，断言 P 角标 ≥12px、对比度 ≥4.5、不重叠槽位/方向/漆名/短码、P 格纹样存在、图例齐全、无横向溢出/裁切），样张 `docs/screenshots/gles-rack-variants-{light,dark}.png`、结果 `docs/gles-card-results.json`；`tests/plugins.py` / `tests/gles.py` 回归通过。
- **发布与生产**：gles 1.0.11 单插件热更新，TUF 在 v37 基线上增量发布新目标；生产 `~/dev/acumen3` 备份后热安装并核验双连接 online+events_live、worker_errors=[]、doctor/config validate ok、update check 收敛；阿里云 ssh bot 发布目标与元数据并 HTTPS 哈希核验；GitHub Release v3.25.1。详见 `docs/RELEASE.md`、`docs/release-3.25.1.json`、`docs/production-3.25.1.json`。

## 3.25.0

**Satori 联动契约 v1 与宿主错误语义收敛（宿主/控制台 3.25.0；proto 3.7.0 / sdk 3.8.0；28 个插件包与 TUF v37 不变）。**

- **共享契约 v1**：Acumen、satori-wx、satori-qq、mock-satori 共享 `contracts/satori-link/v1`（schema、fixtures、`validate.py`、`smoke.py`、`sync-manifest.json`），覆盖事件 envelope、READY、login/account、Message/Element、Target、Pagination、Error、Capability、MediaRef、SendReceipt、RetryClass、session epoch、sequence、idempotency key、毫秒/字节单位与 standard/internal/platform 分层；校验自动检查 schema、错误对象重试规则、回执/分页 payload 与三仓哈希同步。
- **双适配器 contract smoke**：离线 smoke 38 项与 live mock-satori 双适配器进程 smoke 通过（READY、重连 epoch 切换、事件回放、文字/图片/文件混发、部分成功回执、慢发送不阻塞控制面、超大上传、未支持方法、不确定回执）。
- **宿主错误语义**：`satori.rs` 优先读错误对象的 `category` / `retry_class` / `retry_after_ms`，旧字段缺失时保留兼容推断；`unsupported` / `permission_denied` / `invalid_target` 永不重试，`outcome_unknown` 只对账不盲重发，`rate_limited` 与可证明未派发的 `temporarily_unavailable` 安全延迟重投，`platform_error` 保留 `diagnostic_ref`；`upload.create` 与 `message.create` 共用分类器。
- **共享类型与 mock-satori**：`acumen-proto` 新增 `satori_contract` 类型与 fixture/错误/回执/单位测试；mock-satori READY、事件、能力输出与错误体统一带契约元数据，并支持 partial 回执、上传过大、unsupported 与不确定结果故障。
- **实现端配套**：satori-wx `v0.32.0 (75)` 与 satori-qq `0.64.3 (219)` 统一 READY/事件元数据、能力目录别名与 limits、错误分类与 `retry_after_ms`；修复 WX 能力编译/事件 `sequence` 偏移与 QQ 时间戳重复放大问题；两模块已发布并部署 `/data/adb/modules_update`，需重启手机生效。
- **验证与发布**：`cargo test --locked --offline --workspace` 177 passed / 0 failed；`tests/satori_contract.py --live`（validate、38 项离线 smoke、双适配器 live 18 项检查）通过；WX `tests/run.sh` 与 `build.sh`、QQ `test.sh` 44 JVM + qqguard 与 `build.sh` 通过；生产只读 UI 30/30；生产 `~/dev/acumen3` 升级 3.25.0（PID 13309，28 包/20 启用，双 Satori online+events_live，`worker_errors=[]`，doctor/config validate ok）；阿里云发布 console/core 3.25.0 与 latest（TUF v37 不变，上传 36 文件，HTTPS 哈希校验通过）以及 satori-wx/satori-qq 签名镜像；GitHub Release `v3.25.0`、`v0.32.0`、`219-0.64.3`。详见 `docs/RELEASE.md`、`docs/release-3.25.0.json`、`docs/production-3.25.0.json`。

## 3.24.0

**发送失败与处理详情全链路修复（宿主/控制台 3.24.0；repeater 1.1.0、anti_recall 1.1.2、webshot 1.2.2；proto 3.7.0 / sdk 3.8.0；TUF v37）。**

- **复读商城表情失败闭环**：宿主 `parse_content` 统一段类型与属性名 snake_case（`emoji`→`face`、图片保留 `sub_type`/`summary`/`file_size`、`at` 保留 `type=all`、mface `emoji_id` 回退）；repeater 重建 `<mface>` 完整保留 `emoji_id`/`emoji_package_id`/`key`/`summary`，缺 `emoji_id` 自动降级为可见文字 `[summary]` 不再发空参数坏元素；图片保留 `sub-type`/`summary`；延迟复读、打断统一显式目标 + 幂等 `op_id` + `strict_http_failure`；尝试即刷新冷却防失败刷屏。
- **可靠投递与回执对账**：`pending` 在飞期间 5 分钟宽限绝不提前对账，转 `unknown` 重置核对次数并保留真实失败 detail；对账支持 XML/商城表情匹配与内核 `message_id` 线索直采信，翻页上限 6 页；429/503 可证明未交给 QQ 的拒绝（`session_stabilizing`/`kernel_offline`/`rate_limit`/`outbound_queue`/`busy`/`media_transfer_failed`）由宿主按 `Retry-After` 有界后台自动重投（最多 5 次/5 分钟），成功后自动标记送达只送一次；结果不明绝不盲重发。
- **防撤回**：`upload_url_for_local` 每次发送前新鲜上传（删除旧 `internal:` 句柄缓存，根治跨重启/清理 404 与串图）；`face`/`mface` 保真转存；RPC 超时/断流与 `send_unknown` 同等视为结果不明，不再触发纯文本重复兜底。
- **网页截图**：显式目标 + 幂等 `op_id` + `strict_http_failure`；引用被拒（code=120）自动去引用重试一次；连续确定性失败才发送一条含原链接的纯文字兜底（出图成功不重复发文字）。
- **控制台回执卡片**：XML 预览人性化（`[表情]`/`[图片]`/`[视频]`/`[文件] name`）；失败原因精准区分连接不稳、媒体未上传、-13100 元素被拒、120 平台拒收、110 不在群/禁言、404 资源失效、429 限流、结果未确认与真实 5xx；确定性失败主按钮「忽略」、不确定主按钮「再核对一次」，保留「不会重复发送」说明与技术详情/复制诊断。
- **satori-qq 0.64.2 (218)**：持久化资源索引（快照+追加日志+原子压缩）、防跨重启 ID 碰撞与临时清理保护；mface 严格校验 400 `send_rejected`；内核错误码语义化（503 `send_unknown`/503 `media_transfer_failed`/400 `send_rejected` 且不熔断）；已发布并部署 `modules_update` 待重启。
- **验证与发布**：`cargo test --locked --offline --workspace` 全过；`tests/receipts.py` 29/29、`tests/plugins.py` 306/306、`tests/delivery_and_recall.py` 41/41、`tests/config_truth.py` 17/17、`tests/versions.py` 14/14、`tests/console.py` 全过（ui_receipts_e2e 20/20）、`tests/redesign.py` 64/64、生产只读 UI 30/30；生产 `~/dev/acumen3` 升级 3.24.0（PID 25741，28 包/20 启用，双 Satori online+events_live，worker_errors=[]，回执 failed 0/unresolved 0），阿里云 TUF v37（42 文件）与 GitHub Release v3.24.0。详见 `docs/RELEASE.md`、`docs/release-3.24.0.json`、`docs/production-3.24.0.json`。

## 3.23.0

**WebUI 体验精修与连接状态/日志/手势根治（宿主/控制台 3.23.0；28 个插件包、proto 3.7.0、sdk 3.8.0 与 TUF v36 不变）。**

- **连接状态修复**：Satori 快照以 `events_live` 为连接存活权威事实，新增 `connected` 字段并令 `online = events_live || platform_online`；QQ 后台驻留时 `login.status` 滞后为 0 不再让 WebUI 显示离线。前端统一 `connLive()` 兼容旧宿主；生产双账号 QQ/微信均稳定显示在线（`2 个账号在线`）。
- **实时日志最新在上与单层滚动**：消息与事件、系统日志均改为最新在上；取消日志内层滚动容器，整页自然滚动无套娃；进入日志默认/重置跟随最新并停在顶部；向下阅读自动暂停跟随，新消息到达通过锚点补偿不抢滚动，底部出现「N 条新消息 · 回到最新」胶囊；SSE 随日志页常驻。消息与事件/系统日志新消息均增量前插（200 行消息 16.5→0.3ms = 55×，800 行系统日志 15.1→0.2ms = 75.5×；后端日志缓存基准 151.9×）。修复纯媒体/表情消息把 raw `<img src="internal:..."/>` 写入事件正文，历史记录在前端展示/复制/搜索时同步清洗。
- **记忆搜索焦点**：移除输入框内部矩形黑色焦点框（根因：全局 `:focus-visible` 晚于输入样式加载），焦点环收拢到外部 999px 胶囊；事件搜索框同样处理。
- **首页在岗卡与外观预览统一主题**：旧固定深色 Hero 改为「晨光纸韵」纸感语义令牌实现（白纸/米黄/雾灰 × 点缀色 × 明暗自动适配，暖纸机器人 + 圆形柔光 + 浅色 tonal 读数纸片 + 主色首项读数）；外观页实时预览同源；3 方案实测对比选 A（B 墨色书封、C 双色刊头），648 组合 4536 次对比度断言 0 失败最低 4.93:1。
- **抽屉与手势完整化**：侧栏数字改 `.drawer-count` 静音透明底（对比度 6.94:1，不再黑底方块），抽屉打开焦点落在容器不画厚焦点框；二级页统一支持右滑返回（应用内历史 `history.back()` 或回所属主页面）与左滑回主页面，主页面左右滑循环切换 Dock 页；日志/事件列表不再拦截横向手势；关闭弹层消费其历史条目，返回直接回到上一页；Alt+←/→ 等价。
- **验证与发布**：`cargo test --locked --offline --workspace` 全过（新增快照在线与纯媒体事件单测）；`tests/logs_events.py` 29/29、`tests/console.py` 全过（ui_audit 43/43、ui_stability 13/13）、`tests/console_pro.py` 69/69、`tests/redesign.py`（ui_redesign_e2e 64/64）、`tests/memory_search.py` 37/37、`tests/ui_prod_check.py` 通过；新增 `scripts/ui_quality_3_23_e2e.mjs` 生产 20/20；生产只读 UI 巡检 30/30；13 页 × 明暗对比度 0 违规；生产 `~/dev/acumen3` 升级 3.23.0（PID 24541，28 包/20 启用，双 Satori online+events_live，worker_errors=[]，doctor/config validate ok）；阿里云发布 console/3.23.0、core/3.23.0 与 latest（36 文件，TUF v36 不变，HTTPS 哈希校验通过）；GitHub Release v3.23.0。详见 `docs/design-3.23.0.md`、`docs/release-3.23.0.json`、`docs/production-3.23.0.json`、`docs/RELEASE.md`。

## 3.22.0

**今日头条视频原生解析与网页截图分层治理（宿主/控制台 3.22.0；video_parse 1.2.0、webshot 1.2.1；TUF v36）。**

- **根因**：`m.toutiao.com/is/<token>` 会 302 到 `m.toutiao.com/video/<id>/?...` 的移动视频页，页面 body 是 `rgb(0,0,0)` 黑底、主体为尚未播放的视频占位，整页截图约 97.7% 近黑；桌面 UA 访问 `www.toutiao.com/video/<id>/` 又只会拿到 72KB 反爬挑战壳（不含 RENDER_DATA），旧 webshot 1.1.3 实际只落出 1280×1 / 141B 的黑色条图。
- **video_parse 1.2.0**：共享 `video-links` 新增 `toutiao` 平台与路由（`m/www.toutiao.com/is` 短链、`/video/<id>`、`/i<id>`、`adshare` 短链），统一归一 `www.toutiao.com/video/<id>/`；新增 `toutiao.rs` 原生解析：移动 SSR `RENDER_DATA` 百分号解码 → `articleInfo.playAuthTokenV2` → Base64 解出官方 `GetPlayInfo` 签名请求 → 直连 `vod.bytedanceapi.com` 取 360p/480p/720p/1080p MP4 主备镜像，按 `prefer_quality` 选档（默认 720p，主镜像 404 自动切备镜像，超体积自动降档）；文章/图集/微头条无视频凭证拒绝取片；原生失败自动回退 `yt-dlp` 的 `Toutiao` extractor。参考开源实现：yt-dlp `ToutiaoIE` 与 `ucmao/media-parser` 的今日头条逆向文档。
- **webshot 1.2.1**：今日头条视频短链/作品页与 B 站一样永不进入网页截图（即使 video_parse 未订阅），手动截图直接提示交回视频解析；今日头条文章/微头条/问答等网页自动改写为 `m.toutiao.com` + 移动 UA + 480 宽 + 强制整页 CDP，读到白底 SSR 正文而非反爬壳；新增整页截图空白检测（缩略图采样，近全黑 ≥90% 或近全白 ≥99.5% 自动跳过并记日志，纯色非黑白色块页不误杀），任何站点都不再发送黑色/空白图。
- **验证**：`cargo test --locked --offline --workspace` 全过（video-links 7、video-parse 18、webshot 8 项）；`tests/video.py` 54/54（头条短链原生、VOD 主镜像 404 切备镜像、原生失败回退 yt-dlp、webshot 永不截头条视频、手动截图交接）；`tests/plugins.py` 304/304（新增全黑页自动跳过 `webshot.blank_black_page_skipped`）；`tests/video_native.py` 6/6、`tests/versions.py` 14/14；生产只读 UI 30/30（`docs/prod-ui-results-3.22.0.json`）。
- **真实链路实测**：两个用户提供的今日头条样本短链在隔离实例与生产 QQ 测试群 1126269891 均取片成功——`明朝杀良冒功真的很普遍吗？` 720p 10.9 MiB / 11.5s、`员工和工人有啥区别？听听北京鼓楼大爷怎么说` 720p 7.7 MiB / 9.0s；同群实测今日头条文章链接由 webshot 1.2.x 移动版式截成 480×1022 / 192,916B 可读长图（旧版为 1280×1 黑色条图）。证据 `docs/toutiao-live-results-3.22.0.json`。
- **发布与生产**：宿主/控制台 3.22.0；`video_parse` 1.2.0、`webshot` 1.2.1；TUF v35→v36（367 历史目标，增量上传 44 文件）；生产 `~/dev/acumen3` 从 3.21.0 升级（PID 16355，28 包/20 启用，双 Satori online+events_live，`worker_errors=[]`，doctor/config validate ok，未决回执 0，`update check` 收敛 TUF v36）；阿里云发布 `console/3.22.0`、`core/3.22.0`、webshot 1.2.1、video_parse 1.2.0 并 HTTPS 哈希校验通过；GitHub Release v3.22.0。详见 `docs/release-3.22.0.json`、`docs/production-3.22.0.json`、`docs/RELEASE.md`、`docs/WEBSHOT.md`、`docs/VIDEO_PARSE.md`。

## 3.21.0

**首页右滑抽屉与菜单方向统一、实时日志分轨「消息与事件 / 系统日志」、系统日志增量缓存 140×（宿主/控制台 3.21.0；28 个插件包、proto 3.7.0、sdk 3.8.0 与 TUF v34 不变）。**

- **首页手势与导航方向**：顶栏菜单键从右上移到最左 leading 位（44×44，位于品牌左侧，`aria-label="打开导航菜单"`），与左侧抽屉方向一致；首页任意非交互区域从右往左滑（`right swipe`）直接跟手拉出导航抽屉，沿用距离 84px / 速度 0.45 阈值、遮罩渐变、焦点恢复与减少动效；其他页面保留左缘 24px 右滑开抽屉与主区左右滑切页；Alt+M 与 Esc 等价路径保持。真实 Chromium 64/64（新增菜单位置与首页右滑抽屉断言）。
- **实时日志分轨**：日志页顶部 M3E 分段控件切换「消息与事件 / 系统日志」，默认系统日志不刷屏。宿主新增 `eventlog.rs`（入站消息/媒体段/群成员进出/移出/禁言/解除禁言/入群申请/好友/头衔/撤回 + 机器人发送与群管动作；`logs/events.jsonl` 追加持久化、8 MiB 轮转、内存 5000 条环形缓冲、广播 SSE，重启恢复）；`GET /api/events` 支持 `after_id/kind/q/platform/group`，`GET /api/events/stream` 支持断点续推与 Lagged 自动补快照。前端时间线以人话句子展示群事件，消息含发言人/ID/消息尾号/媒体段，支持搜索、会话/平台下拉、四分类计数 chip（全部/消息/事件/发出）、跟随最新开关、SSE 320ms 合批、默认最近 200 条 + 按需加载更早、复制/导出；群名/成员名自动记忆，后续机器人动作直接复用可读名称。内容沿用日志脱敏口径。
- **系统日志性能**：新增 `logstore.rs` 增量缓存：按文件 inode/mtime/字节偏移只解析新增行（处理轮转、截断与同长度重写），80k 行上限，250ms 目录快照合并突发请求，按修订号 + 查询条件缓存序列化 JSON 字节；`/api/logs` 保持原 `entries/lines/files/total/returned` 契约。20 文件 × 4000 行（9.14 MB）基准冷读 875.06ms → 热读中位 6.24ms = **140.3×**（`docs/logs-events-results.json`）。
- **验证与发布**：`cargo test --locked --offline --workspace` 全过；新增 `tests/logs_events.py` 29/29（29 项含 UI 14 项：API 鉴权/字段/筛选/SSE/脱敏/JSONL/重启恢复/缓存基准/真实 Chromium 日志分轨，390 浅色、360 深色与 1280 样张 `docs/screenshots/v321/`）；`scripts/ui_prod_check.mjs` 增补 `logs_split_tabs`/`events_timeline`；`scripts/run_suite.py --jobs 3` 40/40（见 `docs/test-suite-results.json`）。宿主/控制台 3.21.0，28 个插件包不变；生产 `~/dev/acumen3` 升级并备份、阿里云发布 console/3.21.0 + core/3.21.0（TUF v34 基线、35 文件）、GitHub Release v3.21.0 见 `docs/RELEASE.md`、`docs/release-3.21.0.json`、`docs/production-3.21.0.json`。

## 3.20.0

**DeepSeek 官方图片搜索接入 OAI 智能体，宿主新增 48 MiB 请求 / 64 MiB 响应文件通道（宿主/控制台 3.20.0；oai 1.12.1；TUF v33→v34）。**

- **图片搜索 image_search（oai 1.12.1）**：web/full 工具档位挂载，`mode=text` 以文搜图（`text_to_image`）或 `mode=image` 以图搜图（`image_to_image`）；`source` 支持公网图片链接、收件箱附件名、工作区相对路径；可选 `query` 辅助文本、`region` 相对区域裁剪（0–1 坐标）、`count` 1–20、`need_content` 来源页图文内容；本地校验/裁剪/重编码 JPEG/PNG/GIF/WebP，单边 10–8192 像素、≤32 MiB。结果返回图片临时直链/缩略图/原图地址、来源页、标题、摘要、站点、时间、权威性、排序分；默认 `image_attach=2` 把结果图缩放后直接附给多模态模型看，可用 `satori_action` 发到群里或 `view_image` 看大图。408/429/5xx 指数退避重试、多密钥轮换，401/402/400 内容审核/413 给出明确中文错误；空结果有换词建议；`search.image_enabled`、`search.image_attach`、`search.image_timeout_seconds`（默认 90）可配置。
- **宿主大文件通道（3.20.0）**：`http_request` 支持 `body_file`（插件数据目录安全相对路径，≤48 MiB）与 `response_file`（落盘 0600、≤64 MiB、回包只带预览）；突破 1 MiB 协议帧与 2 MiB body 字符串限制，路径 canonical 校验拒绝越界。OAI 模型补全、DeepSeek ASR/TTS、头像、远程图片/媒体下载发送、`satori_read save`、`satori_api fetch` 全部改走文件通道，大图/长上下文/大音频不再被帧上限截断；`view_image` 兼容 `workspace/...` 前缀与收件箱文件名；`satori_action` 发送本地文件兼容 workspace/inbox/cache 路径并按图片魔数纠正文件名与 MIME（oai 1.12.1）。
- **验证**：`cargo test --locked --offline --workspace` 全过（oai 单测 18/18）；新增 `tests/oai_image_search.py` 20/20（含 3.24 MB 大图请求体通过文件通道、裁剪像素断言、503 重试、内容审核、空结果、视觉附图、attach=0、无工具不挂载）；`tests/tools.py`、`tests/config_truth.py`、`tests/oai_ext.py`、`tests/plugins.py` 回归通过；真实 DeepSeek 图片搜索在生产实例验证。
- **版本与发布**：宿主/控制台 3.20.0；oai 1.12.1；其余 27 个插件沿用 3.19.0 已验证包；proto 3.7.0 / sdk 3.8.0 不变；TUF v33→v34（364 历史目标）。生产 `~/dev/acumen3` 升级并备份、阿里云发布 core/3.20.0 + console/3.20.0 + oai 1.12.1、GitHub Release v3.20.0。详见 `docs/release-3.20.0.json`、`docs/production-3.20.0.json`。

## 3.19.0

**账号身份区与范围选择重构、M3E 配置体验、欢迎/潜水 2.0 与活动查询 105× 加速（宿主/控制台 3.19.0；welcome 2.0.0、lurker 2.0.1；TUF v32）。**

- **首页/设置账号身份区**：首页机器人账号改为整宽三列 Grid（42px 平台色环头像 + 平台·名称 + ID/适配器/端点 + 右对齐状态胶囊），修复 QQ 行不与微信左对齐（旧行宽差 49.8px → 0px）与在线状态不齐；宿主保存 Satori 登录 `name/nick/avatar`，新增 `/api/avatar`（内存 6h 缓存、ETag/304、仅图片 ≤3MB、QQ 号码自动补 qlogo），头像加载失败回退首字母；设置页增加实时账号卡与重连全部，bot 配置卡窄屏内部溢出 25px→0、桌面双列。
- **范围配置与选择器**：设置「功能生效范围」/全局黑白名单从手写 textarea 改为可删标签 + 三态筛选（全部/已限制/不限）+ 搜索 + 每功能独立编辑器；选择器重构为 M3E bottom sheet：会话/群聊/好友/目标 tab、QQ/微信/全部平台分段、从 `/api/directory`（120s 缓存、预索引、2000 条）列表勾选、手动添加先选 QQ/微信适配器再选群聊/私聊、40ms 防抖本地筛选、已选 chips 与取消零副作用。宿主 `scope_entry_matches` 支持 `platform:group|private:id`、`group:id`、裸 ID、`qq↔red`/`wx↔wechat` 别名，白名单只约束群、黑名单作用于全部。
- **M3E 配置表单**：欢迎/潜水新配置结构中文分组、枚举分段与模板卡片（欢迎 25 个模板 / 潜水 4 个，变量 chips + 实时预览）；schema 默认值并入草稿基线，打开 0 脏标记、保存往返持久化；旧平铺键保留兼容读取并从额外键隐藏。
- **欢迎 2.0.0（V1 全功能对齐 + 优化）**：入群多模板欢迎/配图/头像/真 @/表情/自定义占位符/随机片段与撤回；退群与被移出送别（`{operator}`）；验证 any/answer/code/math、倒计时提醒合并、次数、超时移出/禁言/只留档、持久化待验证与重启续计时、`recall_unverified`；留档分页/清除/复核移出与两次确认、观察期与发言复核；入群申请关键词自动通过/拒绝、人工通过/拒绝/放行与申请列表。
- **潜水 2.0.1（V1 全功能对齐 + 优化）**：名单按活跃日桶查询与可信度校验（未读全量/不可靠成员标待观察不入编号）；分节序号头像长图（720px 暗色卡、头像 7 天缓存、可关）；两步计划+确认、冒泡复查、节奏/批次/休息、后台 `kick_run` 分页移出（暂停/继续/取消/进度/停）、重启中断提示与「继续」从断点续跑；提醒 mention/digest/private 组合与到期升级、提醒簿；自动清理（北京时间周/时间窗、比例与人数上限、公告、按日去重）；豁免/按群天数覆盖/历史。
- **性能**：`messages` 触发器维护 `message_activity` 日桶表 + 覆盖索引 `idx_message_activity_cover`，`activity_query` 合并全天桶与边界原始区间；240 万消息/300 用户/60 天基准旧 SQL 810.64ms → 7.73ms = **104.9×**（`docs/activity-bench-3.19.0.json`）；1.2M 行 21–62×。目录服务端预索引缓存，头像缓存命中约 1ms。
- **版本与发布**：宿主/控制台 3.19.0；proto 3.7.0、sdk 3.8.0 不变；升版插件 welcome 2.0.0 / lurker 2.0.1，其余 26 包复用 3.18.0 已验证包；TUF v32（362 历史目标，welcome 2.0.0 + lurker 2.0.1）。生产 `~/dev/acumen3` 升级 PID 14892，28 包/20 启用、双 Satori online+events_live、welcome 2.0.0/lurker 2.0.1、worker_errors=[]、doctor/config ok、未决回执 0、`update check` 收敛 v32/3.19.0。生产只读 UI 28/28、账号范围 20/20；真实 Chromium 对比度 13 页 × 明暗 0 违规；`cargo test --locked --offline --workspace` 全过、`tests/plugins.py` 303/303、`features.py` 61/61、`v1_restore.py` 65/65、`config_truth.py` 17/17、`console_pro.py` 69/69。设计与对比见 `docs/design-3.19.0.md`、`docs/console-design-options-3.19.0.json`；发布/生产记录见 `docs/release-3.19.0.json`、`docs/production-3.19.0.json`。

## 3.18.0

**单层 fade-through 切页、恢复页性能重排、在线状态光环与卡片图底边修复（宿主/控制台 3.18.0；GLES 1.0.10、oai 1.11.0、ai_news 1.2.2、help 1.1.3；TUF v30）。**

- **切页动画根治**：删除旧页 fixed 离场层、DOM 克隆/id 剥离与横向覆盖滑入；改为 `#content` 单层 M3 Expressive fade-through（opacity .45→1，180ms，`cubic-bezier(.2,0,0,1)`），无旧页气泡残留、无重复图层、无长页缩放/位移漂移，`prefers-reduced-motion` 直切。数据首访先取齐再渲染，缓存页先渲染过渡结束后再静默刷新；首页告警直达失败区时在淡入前同步锚点滚动并锁住顶栏过渡。
- **恢复页与长列表性能/排版**：「发送失败与处理」区头计数胶囊与“忽略全部…”保持在右侧且说明正间距，修复与下方文本重叠；任务默认 8 张（失败优先、可展开全部）、后台任务默认 24 条、历史回执折叠时懒构造，卡片 `content-visibility:auto`；首页空闲预取恢复页。实测恢复页 DOM 2353→411（-82.5%）、高度 28875→5831px（-79.8%）、任务卡 134→8（-94%）、内容可见 284→78ms；后台任务 DOM 2879→615、页高 29948→5860px。
- **状态点**：主页在线状态绿圈光环不再被 `.brand-text` 的 `overflow:hidden` 裁切，状态行预留 3px 槽位（裁切 3px→0px，距图标 10px）。
- **卡片图底边**：GLES/OAI/AI 资讯/帮助卡片统一由 `body` 使用当前主题画布底色，修复整页截图 ceil 高度时底边透明白片（OAI 深色还修复 html 浅色底残留）；新增 `cdp_shot` 小数高度画布底色回归测试。
- **版本与验证**：宿主 3.18.0 / 控制台 3.18.0 / TUF v30（359 历史目标）；`ui_experience_e2e` 25/25、`ui_redesign_e2e` 62/62、`ui_prod_check` 生产只读 25/25、`tests/console.py`、`tests/redesign.py`、`tests/ui_prod_check.py` 通过；设计/实测见 `docs/design-3.18.0.md`、`docs/console-design-options-3.18.0.json`、`docs/console-perf-3.18.0.json`；发布与生产记录见 `docs/release-3.18.0.json`、`docs/production-3.18.0.json`。

# 更新记录

## 3.17.1

**修复微信公众号长截图把底部作者/操作栏叠到正文首屏中间（宿主 / 控制台 3.17.1；28 个插件包、proto 3.7.0、sdk 3.8.0 与 TUF v29 均不变）。**

- **整页截图收拢浮层**：截屏前隐藏 `position: fixed` 顶/底栏与悬浮卡片，避免 `captureBeyondViewport` 把它们钉在首屏；`position: sticky` 还原为普通流保留内容与占位；铺满视口且承载正文的 fixed 应用壳自动放行。微信公众号底部作者/操作栏不再出现在正文第一页中间遮挡内容。
- **微信文章长图细节**：从文档起始记录文内视频 iframe 的 `data-cover`，用封面与播放按钮替换微信脚本生成的转圈占位块；继续补回 `data-src` / `data-lazy-bgimg` 并等待解码。桌面 UA 仍稳定识别验证页。
- **README 精简**：只保留安装与打开 Web 控制台两步，删除插件介绍、开发细节与文档清单，让用户在 Web 控制台里按需探索。
- **验证与发布**：`cargo test --locked --offline --workspace` 通过；`cdp_shot` 新增 fixed 底栏隐藏/sticky 保留回归测试，真实公众号文章移动 UA 长截图通过；`tests/plugins.py` 303/303；生产 `~/dev/acumen3` 升级 3.17.1（PID 20129）双 Satori 在线、28 包/20 启用、worker_errors=[]、doctor/config ok、未决回执 0、只读 UI 巡检 22/22；阿里云发布 core/3.17.1、console/3.17.1 与 latest（34 文件，TUF v29 不变）；GitHub Release v3.17.1。

## 3.17.0

**「石墨 · 纸感」控制台重塑（宿主 3.17.0 / 控制台 3.17.0；28 个插件包、proto 3.7.0、sdk 3.8.0 与 TUF v29 均不变）。**

- **主题与配色根治**：旧版「深色图标底板」根因是把 `primary` 直接放到 Fidelity 的深色 `primary-container` 上；新 `theme.js`（零依赖 OKLCH 引擎 v4，20.6KB，-78.9%，配色构建 545ms→3.97ms，137×）生成成对可读的 `--zw-tone-*` 图标底板色与完整语义色。三张纸（白纸/米黄/雾灰）× 三风格（原色/柔和/素雅）× 五枚点缀色（石墨/靛青/松绿/朱砂/海蓝），默认白纸 · 石墨 · 柔和；180 组组合 3600 次对比度检查最低 6.29:1，真实浏览器 13 页 × 明暗 0 违规；旧默认主题/旧缓存自动迁移。
- **外观与阅读减负**：首屏只留纸感主题、风格、点缀色、明暗、字号 5 组（32→17 项减少 47%），对比度/行距/版心/自选色/图片取色/恢复默认收进「更多自定义」且记住展开状态；修改即时走本机预览与摘要更新，不重绘整页、不丢焦点。
- **首页一屏完整**：石墨墨块 Hero 集成日期、状态、问候、两个动作与三项读数，机器人 SVG 围绕安全区重绘并居中展示（360/390/1280 与明暗/纸色下不裁切，实测右侧留白 16px）；提醒条、一行四格快捷入口、最近与常用、账号与实时动态完整呈现；顶栏紧凑并在滚动后收起品牌文字交给页名；合法化顶栏徽标 DOM（不再嵌套按钮）。
- **纯图标 Dock**：移动端五格等宽只留图标，54×44 激活胶囊居中图标，按住横滑/长按时在底栏上方显示含义提示（图标 + 文字），液体跟手并调为快速无回弹落定（stiffness 700 / damping 0.88）；桌面侧栏保留文字；全部触控目标 ≥44px（顶栏徽标、最近使用胶囊同步修正）。
- **品牌与 PWA**：石墨渐变圆角块 + 米白气泡 + 薄荷绿芽全套图标（16 项资产），manifest/meta 主题色 `#f3f1ec` / `#121314`；`/api/theme` 增加 `paper` 持久化。
- **性能与验证**：配色引擎计算 137×；浏览器主题切换 157.7→43.7ms；首页可交互 279.7→276ms 持平、默认不加载配色引擎；切页动效 320/300→260ms。`ui_experience_e2e` 24/24、`ui_prod_check` 22/22、`ui_audit` 43/43、`tests/console.py`、`tests/console_pro.py` 69/69、`tests/redesign.py`（`ui_redesign_e2e` 61/61）、`tests/ui_prod_check.py` 全过；生产 3.17.0（PID 31063）双 Satori 在线、worker_errors=[]、doctor/config ok、未决回执 0。发布 console/3.17.0（bundle `e5e2c507…`）与 core/3.17.0（gz `5cb89ee2…`）至阿里云并 HTTPS 核验；GitHub Release v3.17.0。详见 `docs/design-3.17.0.md`、`docs/CONSOLE.md`、`docs/RELEASE.md`。

## 3.16.0

**「初芽 · 晨露」Web 控制台全新设计（宿主 3.16.0 / 控制台 3.16.0；28 个插件包、proto 3.7.0、sdk 3.8.0 与 TUF v29 均不变）。**

- **安装图标修复**：`scripts/make-icons.py` 让对话气泡与绿芽围绕视觉中心重排并留出安全区：普通图标（any）标记占画布约 15%–85%，maskable / monochrome 缩到中心半径约 0.59（Android 自适应图标安全圆半径 0.61 以内，不再裁掉芽尖或气泡底部），Apple touch 为满幅不透明方底；同步更新 16/32/192/512、maskable 192/512、monochrome SVG/512、Apple 180 与三个桌面快捷方式图标，并校验 `--check` 全过。
- **切页残留根治**：切换主页面时旧页 DOM 进入固定离场层并严格裁剪到内容区（避开顶栏与搜索栏），新页使用不透明纸面与 `z-index:2`；顶栏在切页瞬间关闭标题淡入并隐藏旧页名，离场层动画结束 / 定时兜底必定移除；横滑手势改为跟手轻推 + 方向预览胶囊 + 阈值/速度判定，旧页文字不再在动画期间或到达目标页后残留，支持快速连续切页打断清理与 `prefers-reduced-motion` 无动效直切。
- **M3E 外观与阅读工作台**：新增 `res/console/theme.js`（Material Color Utilities 0.4.0，2025 规范）、`scripts/make-console-tokens.py` 与 `res/console/ui.css`；「外观」页支持九枚预设种子色 / 自选取色 / 从图片取色、六种配色风格（原色/柔和/鲜明/跳色/素雅/黑白，带三色小样）、跟随系统/浅色/深色、四档对比度、四档字号、行距与版心宽度；实时预览卡、首帧 localStorage 主题回贴不闪默认色；配色偏好写入本机并同步宿主 `/api/theme`（`state/console-theme.json`，0600），浏览器不支持时优雅降级。新增「外观与阅读」导航入口与设置页卡片。
- **首页、日志与工作台升级**：首页改为深靛蓝渐变领航 Hero（状态胶囊、主操作、查看日志、三项关键读数）、未送达/核对中提醒、四格快捷入口、最近与常用、机器人账号状态与实时动态；日志页重排为带时间/来源/消息三列的时间线并缓存解析结果，支持级别与来源筛选、跟随开关、复制导出、SSE 合批刷新；任务、配置、恢复、迁移、备份、审计、角色与记录、AI 房间统一页头与纸面层级。
- **玻璃 Dock 与交互**：底栏改为悬浮磨砂玻璃胶囊，激活项展开为图标+文字药丸、弹簧胶囊跟随、按住横滑跨项（跟手预览 + 震动）、向下滚动收起小胶囊、桌面 780px 侧轨与 1080px 展开侧栏；顶栏随滚动浮起磨砂层并显示当前页名；抽屉、弹层、帮助筛选、插件配置面板统一纸面与圆角；触控目标 ≥44px，对比度在浅/深色与自定义主题下通过 WCAG 2.2 AA 检查，尊重减少动态、减少透明度与强制色模式。
- **性能**：首屏不加载 97.8KB 配色引擎（只在打开外观页或需要重算时加载，首帧直接使用缓存 CSS）；日志行解析使用 WeakMap 缓存避免重复正则与日期格式化（80 万级页面筛选仍 49ms 内完成更新），切页与 Dock 只用合成器层 transform/width/height 且不产生布局抖动；首页 390px 冷启动到可交互 387ms、DOMContentLoaded 138ms、DOM 节点 564，主题切换 172ms 内完成。
- **验证与发布**：真实生产只读 UI 巡检 22/22（`docs/prod-ui-results-3.16.0.json`）、体验回归 19/19（`docs/console-experience-results.json`）、`ui_audit` 43/43、`tests/ui_prod_check.py` 合成夹具、`ui_experience_e2e.mjs` 19/19、`scripts/make-icons.py --check` 与 `make-console-tokens.py --check` 全过；性能采样见 `docs/console-perf-3.16.0.json`。发布 console/3.16.0（29 文件 + bundle，sha256 `8854422d5a3b…`）与 core/3.16.0（sha256 `32b3fc9cc994…`）并上传阿里云；生产 `~/dev/acumen3` 从 3.15.0 升级至 3.16.0，双 Satori 在线、worker_errors=[]、doctor/config validate ok，回退备份 `~/dev/backups/acumen3-pre-3.16.0-20261225-235323`。详见 `docs/CONSOLE.md`、`docs/RELEASE.md`、`docs/PROGRESS.md`。

## 3.15.2

**GLES 1.0.9：门号水印改为深灰背景层，清晰可见且不遮挡料车地址与正文。**

- **水印改背景层**：水印填色由 0.84 浅灰改为 0.55 深灰（接近黑色 45% 不透明度观感），并将水印流插在原页内容流之前先画在页面底层；原页文字、表格线、料车地址与条码后画在最上层，彻底避免盖住地址数字，也不依赖打印/预览的透明度压平。
- **规则不变**：雾灯与配送单跳过；轮眉后段 11 号门、前轮眉前段 21 号门、其余排序单 4 号门；汇总跨页多页都加，单份直发与合并包一致，原纸单目录不变。
- **验证**：`cargo test -p acumen-gles` 59 项（新增水印内容流顺序断言）通过；`tests/gles.py` 与 `tests/plugins.py` 回归通过；发布与生产记录见 `docs/RELEASE.md`。

## 3.15.1

**GLES 1.0.8：合并打印包移除黑白 A4 排序速查，改为零件汇总页浅灰门号水印。**

- **移除打印包速查**：`pack.rs` 不再请求 `api/sort-guide` PDF、不再拼接速查页或生成「含速查」文件名，删除 `print_sort_guides` 配置项与面板开关以及打印包清单 `guide_count` 字段；新单彩色架位速查（`?format=json`）与统计排序速查保持不变。
- **门号水印**：新增 `watermark.rs`，在每份排序单 PDF 的「零件汇总」页（跨页多页）叠加旋转 32°、0.84 浅灰的矢量「几号门」水印（路径不嵌入字体、不栅格化，原页文字条码保持清晰且省碳粉）。雾灯与配送单跳过；轮眉后段 11 号门、前轮眉前段 21 号门，其余排序单 4 号门。GLES 单份直发与自动/手动合并包均生效，原纸单目录与索引不变。
- **验证**：`cargo test -p acumen-gles` 59 项通过（含门号映射、汇总页定位、压缩流识别与多份共用流）；`tests/gles.py` 131/131、`tests/plugins.py` 303/303 通过；TUF 与生产热更新记录见 `docs/RELEASE.md`。

## 3.15.0

**回执与消息送达确认全链路根治（宿主独立版本 3.15.0，控制台资源同步 3.15.0；28 个插件包、proto 3.7.0、sdk 3.8.0 与 TUF 目标 v27 均不变）。**

- **首页「N 条消息待确认」永远消不掉的根因链（已全部定位并修复）**：
  1. 宿主 `message.create` 写死 30 秒超时，底层 HTTP 客户端另有全局 45 秒总超时压着 `upload.create`；而 `satori-qq` 媒体内核确认预算 45 秒、外发队列最长等 30 秒。宿主提前断开丢掉结果与 `message_id`，把仍在传的视频判为 `send_unknown` 错误抛给插件。
  2. 对账只在最近 50 条里做字符串包含匹配，且要求 `<video src="internal:…" file-size="…"/>` 包含原文件名（真实 QQ 回包没有 `name` 属性）；`message.list` 平台侧 `limit` 截断为 100 条，旧代码不翻页。
  3. `pending`/`unknown` 回执没有忽略接口，超期把「不确定」硬改成 `failed`（未送达）；手动「重新对账」又因 `created_at` 超期瞬间弹回失败；`unresolved` 不排除已忽略行且截断 200 条计数；`next_reconcile=0` 被 `BETWEEN 1 AND ?` 永远漏选；前端只拉 `status=unknown` 导致 `pending` 有计数无列表。
  4. 顶栏「待确认」徽标 CSS 写死红色且无胶囊底色、首页渲染红色告警卡、跳转后落在诊断大卡与空失败区下面，卡片只给一个消不掉提示的「对账」按钮。
- **传输预算与精确对账**：取消 HTTP 客户端全局 45 秒总超时（保留 10s 连接超时），改为按请求限时——媒体 `message.create` 默认 180s（`ACUMEN_MSG_CREATE_MEDIA_TIMEOUT_SECS`）、文本默认 70s（`ACUMEN_MSG_CREATE_TIMEOUT_SECS`）、`upload.create` 按自身预算生效；`message.get` 按 ID O(1) 点查与错误文本 `message_id=` 线索提取入库；新增媒体类型 + 精确 `file-size` 字节数 + 会话/`channel.type`/本人/时间窗匹配，文本做正确的单遍 XML 实体解码；`message.list` 按时间窗自动翻页（最多 3 页，短页即停）。绝不自动重发消息。
- **状态机闭环**：`pending`/`unknown` 明确定位为「机器自动核对中」，不要求用户手动确认；默认自动核对预算 3 分钟（`ACUMEN_RECONCILE_GIVEUP_MS`），到期进入安静的终态 `unverified`（不计入 `unresolved`/`failed` 角标、不计首页告警、后台不再重试），绝不把「没查到」伪装成「发送失败」（仅保留测试专用 `ACUMEN_RECONCILE_GIVEUP_MS=0` 立即判失败兼容旧测试契约）。每条回执单飞锁（按 ID 排序加锁）防止并发重复对账。手动「核对」只查询不发消息，手动核对 `failed`/`unverified` 未命中保持原终态不再来回跳状态。
- **统一可消除提醒**：`/api/receipts/{id}/dismiss` 支持 `failed`/`pending`/`unknown`/`unverified` 任意状态；新增 `POST /api/receipts/dismiss-all`（`scope` 为 `failed`/`pending`/`all`）；`list_filtered` 支持 `status=unresolved` 并修复已忽略历史挤占活跃失败 `LIMIT` 的问题；审计记录 `receipt.dismissed`、`receipt.dismissed_all`、`receipt.unverified`。
- **对账与查询性能（实测见 `docs/receipts-perf.json`）**：
  - 100 万行磁盘 SQLite 上，旧 `failed_counts` 全扫历史 `SUM` 改为部分覆盖索引 + `COUNT(*)`（`INDEXED BY` 钉死查询计划、`meta.receipts_idx_v2` 一次性迁移并只对回执小表跑 `ANALYZE`，不碰 300 万行消息表）：SQL 实测约 22.7ms → 0.0039ms（约 5800×），Rust `Db` 接口实测 86.6ms → 0.55ms（>150×，debug 构建）；`unresolved(app,200).len()` 改为 `unresolved_count` 索引计数，去掉每次轮询查 20 条全行 `recent_receipts`。
  - 批量对账按 `(login_id, channel_id)` 合并：80 条同群回执实测只发 **1 次** `message.list` HTTP 请求（旧版 80 次，减少 **80×**），80 条结果在约 37ms 内全部 1-to-1 匹配且消息 ID 互不重复；已认领消息 ID 集合防止两条相同文本/同大小文件回执抢走同一条平台消息。所有状态更新在单事务里用新增的 `Db::execute_batch`（预编译语句只 prepare 一次）写入，返回对象由内存组装、零重复 `by_id` 回查（预编译语句数从每 100 条 600 次降到 1 次，批写墙钟快约 10–16×）。
  - 调度循环改为 1s `interval` + `MissedTickBehavior::Skip` 内联批次执行（不再每秒 spawn 一堆并发任务），`begin_receipt` 初始 `next_reconcile` 设为 1.5s 后即对账，到期的 `pending` 不再干等 30s。
- **控制台 `/api/state` 与日志轮询性能**：
  - `tail_logs` 旧实现每次轮询把 `logs/` 下全部日志文件（含 `.log.1`）完整 `read_to_string` 进内存并逐行小写脱敏后丢弃 97%；改为按文件 `(size, mtime_ns)` 元数据命中缓存（未变文件 **0 字节读取**），变更时只读末尾 64KB 并只脱敏末尾 ≤60 行，按真实时间戳排序、跳过 `.log.1`。
  - `update::catalog` 增加按 `catalog.json` 指纹与频道失效的收敛缓存（不再每次轮询读盘解析 447KB / 353 个条目并收敛）；`api_state` 借用 config/state 读锁而非整体深拷贝，清理无消费者的 `idle_ms`、`last_pong` 与 `jobs.summary.recent` 字段。
  - `/api/state` 支持 `ETag` + `If-None-Match` 304：ETag 哈希对每秒变化的 `uptime_seconds` 做掩码、对内容变化立即失效；前端维护最新 ETag、304 时零响应体、零 JSON 解析、跳过整页签名重绘（在恢复页仍刷新小型回执列表保证进度更新），并防并发轮询堆叠。实测改动会立即返回 200 新计数（红角标即时消除）。
- **WebUI 交互与视觉闭环**：
  - 首页只对未忽略的 `failed` 显示红色「N 条消息未送达 → 去处理」；核对中改为安静中性卡片「正在核对 N 条消息 · 自动核对发送结果，无需你确认」，不再带红。顶栏徽标渲染真正的 `.badge-face` 胶囊，「核对中 N」为中性灰表面胶囊，只有「未送达 N」用错误红胶囊；清理失效规则与死字段 `focusFailed`/`focusUnresolved`。
  - 恢复页把交付提醒横幅与「发送失败与处理」「回执对账」直接放到页面最上方（诊断卡与定时任务下移），用语义 `<section>` 地标包裹标题与内容；`loadRecoveryData` 拉取 `unresolved`（覆盖 `pending`+`unknown`）+ 活跃失败的 `failed` + `unverified` 列表并加请求序号防乱序覆盖。
  - 每张未确认卡显示干净的消息预览（`__file__:` 前缀转成「文件：文件名」，不再裸显内部标记）、人话说明与「立即核对」「不再提醒」双按钮，另有「全部核对」「全部不再提醒…」与「已停止自动核对的记录」折叠区；所有忽略/核对按钮乐观更新本地计数与角标、失败回滚并提示中文原因，Toast 不再输出英文原始状态码。跳转目标带 `tabindex=-1` 并在渲染后直接滚动到顶栏下方可见位置并聚焦标题。
- **并发与锁修复**：修复 `/api/state` 持有 `config` 读锁期间递归读取同一把锁、在写者排队时与写者互等导致全部接口/UI 随机超时卡死的读-写死锁（改为短暂借用后释放，所需配置字段按需克隆）；宿主 `install_package`/`uninstall_package`/`rollback_feature`/`set_feature_enabled`/`update_plugin_config_mode` 与 `configapi::apply_settings`/`restore_backup` 把跨进程阻塞 `flock` 收窄到纯同步落盘临界区并在 `.await`（worker 重建/热加载）前释放，消除 CLI 热安装与宿主 reconcile 的跨进程锁车龙。
- **测试基建修复**：`mock-satori` 修正 RFC 7578 multipart 文件提取（旧 `windows(6)` 比对 4 字节针导致所有上传文件多出约 75 字节 boundary 尾）、新增模拟真实 QQ 历史形态（无 `name` 有 `file-size`）的 `slow_record`（分离任务模拟 Java 服务端断连后继续落库）与 `ambiguous_hint`（500 错误带内核 `message_id`）故障模式、`message.get` 会话校验与 `list_calls`/`get_calls` 计数、分页 `next` 游标支持；`tests/console.py`、`tests/update_assets.py` 改为读取独立宿主版本并消除跨文件健康状态读取竞态；宿主 crate 独立版本 `3.15.0`（`crates/host/Cargo.toml`，不再绑 workspace 版本，插件包版本不受影响）。

## 3.14.2

**oai 1.10.0 插件热更新：AI 提示面板与长文本提示全面卡片图化（Material 3 Expressive × 靛蓝薄荷，480px 手机优先版心）；宿主/控制台保持 3.14.0，其余 27 个插件包不变。**

- **痛点**：`oai` 帮助、`#` 房间列表、`%` 模型列表、历史与长提示词、长报错此前全发纯文本，篇幅长、结构弱，刷屏且难读。
- **视觉与可读性**：全新 M3E 靛蓝薄荷卡片（浅 `#FBFBFF`/`#4A3CC0`、深 `#151625`/`#C4BEFF`，薄荷 `#08695F`/`#80E3CF`），换用「初芽」品牌标记，按北京时间 7–18 点浅色、其余深色自动切换；文字对比度全部 ≥4.7。采用 **480 CSS px 版心**而非传统 640px 小字卡，确保在 390dp 手机全屏查看时正文（14.5–15px）等效约 11.5dp 以上，不做「小字卡片刷屏」；扁平 tonal 表面 + 1px 清晰轮廓分离层级，内嵌直条强调取代沿圆角弯曲的竖线，内部容器统一对称圆角。经 3 套布局方向实渲对比（A 双列指令格 M3E、B 单列目录、C 三列 bento+主色 hero），A 在指令完整不折行与扫读效率上胜出。
- **分型版式**：`oai` 出分区速查卡（紧凑读数胶囊 + 对话与房间/模型与工具/提示词与历史/接入与清理四组指令格 + `-*` 与 `-*!` 分行警示框）；`#` 出 M3E 连体分段房间列表（首字色块、模型/工具/思考胶囊、单行计数、0 弱化）；`%` 按供应商出 2 列对齐模型胶囊（组头标 `前缀 xxx/`、胶囊显示不省略的模型短名、实心胶囊高亮当前默认模型、拉取失败原因内联展示）；`oai 用`（无参数）出带全局序号与模型名的高亮可选列表；房间历史（`/*`）出内联 `#序号` 角色气泡（用户实心靛蓝底、助手浅底、附件独立小条、超 220 字折叠并提示按序号看全文），指定序号（`/N`）给完整原文并显示不存在序号占位；长系统提示词出内嵌直条引用卡；超字数普通提示与后台任务长错误出语义色调提示卡；AI 长回复卡同步新视觉并支持 Markdown 排版。
- **隐私与密钥安全（独立审查后加固）**：接入/切模型/清密钥等 `oai` 连接类结果固定发纯文本；通用卡片胶囊只写 `!oai` 固定标签，不回显原始输入；错误文本先脱敏 `sk-*`、`Bearer`、`api_key/token=`；未知 `oai` 参数中的疑似密钥打码 `***`、固定纯文本回复并尝试撤回原消息。系统提示词、历史、报错与 AI 回复等敏感/一次性卡片写入 `out/once` 或 `out/card-*.png`，宿主读取发送后即删、不进长期缓存（超时/断管残留 1 小时后自动清扫）；仅帮助/房间/模型/默认模型公共目录卡片进 `out/cards/` 缓存（0600 权限、24h TTL、上限 24 张、跳过 10 分钟内新文件）。
- **绝不双发与幂等**：统一 `send_card_file` 客户端超时 310 秒（大于宿主默认上传超时 300 秒），超时/`closed`/`send_unknown` 及回执 `pending`/`unknown` 一律按结果不明处理、不补发文字；非任务提示卡带确定性 `op_id`（事件 id + 内容哈希），任务错误卡/回复卡沿用独立 `op_id` 幂等。出图成功只发图，失败（非结果不明）或超高截断自动回退原文，关闭 `image_enabled` 全发原文。
- **性能**：内容哈希缓存命中完全跳过 Chromium 进程启动与截图；全局 `RENDER_LOCK` 串行 CDP 截图避免并发拉起多个 Chromium；按宿主 3200 万像素预算（留余量 2900 万）预估高度自动下调超大卡片倍率，避免高倍率下静默截断。隔离实测首次出图约 1.60s、缓存命中约 0.068s（约 23.6×，复用同一 PNG 文件）。
- **验证**：oai 单测 15/15、`tests/oai_ext.py` 全过（新增缓存复用提速、敏感卡不持久化与 0600/用后删、密钥参数打码撤回、`plain_text_max_chars=0` 下密钥提示仍纯文本等断言）、`tests/config_truth.py` 17/17、`tests/plugins.py` 303/303；发布与生产核验见 `docs/release-3.14.2.json`、`docs/production-3.14.2.json`。

## 3.14.1

**oai 1.9.0 插件热更新：修复号主亲手发消息（manual_self）被误判为机器人回声而丢弃，导致 `oai` / `!oai` / `!#` / 房间对话等指令全部无响应的问题。** 全局指令兼容线上 `!` 前缀（`!#`、`!%`、`!-*`、`!-*!`）与旧 `#/%//#//%`，房间对话支持 `!房间名` 前缀；帮助按实例实际前缀动态显示，支持 `oai 帮助/help`、`oai 用模型`（无空格）；参数错误、建房格式错误与删除不存在房间均给出明确提示；修复 `##名称（描述）` 全角括号字节切片 panic 与全角符号后缀截断。验证：oai 单测 8/8、plugins 303/303、全量 run_suite 37/37；生产热替换 1.8.1→1.9.0（宿主 PID 不变，双 Satori 在线、worker_errors=[]、回执 failed 0/unresolved 0），TUF v26 已发布。详见 `docs/release-3.14.1.json`、`docs/production-3.14.1.json`。

## 3.14.0

**功能库工作台重做与玻璃 Dock 横滑手势（宿主/控制台 3.14.0；28 个插件包不变，proto 3.7.0、sdk 3.8.0，TUF v25 不变）。**

- **「功能」页排版修复与重做**：新增 `res/console/library.css`。修复折叠筛选条缺少样式导致的竖排错位与裸露计数；「筛选与排序」改为一行 58px 折叠条（图标、摘要、数量胶囊、旋转箭头），展开后按用途 7 个分类与 5 个快捷筛选居中平铺换行（每枚 ≥44px、无横滑），排序下拉独立；已安装页新增「我的功能」标题与状态统计（功能数/已启用/已停用/需设置），默认「按用途分组」为六张安静面板（组头色块图标 + 名称 + 数量 + 说明），行内图标 42px、标题/两行摘要、右侧状态胶囊与箭头，行间细线分隔，桌面 1000px 起双栏平衡排布；按名称/问题优先/最近使用切为独立卡片并显示分类标签；最近使用条直达上次打开面板/页面；可获取页同步标题、分组面板与紧凑行，状态胶囊（可安装/已安装/可更新）与推荐卡统一。
- **底部玻璃 Dock**：新增 `res/console/dock.css` 与 `index.html` 的指示器/预览胶囊。移动端底栏改为悬浮磨砂玻璃胶囊（`backdrop-filter: blur(24px) saturate(1.7)`、内高光描边、深浅双色、无滤镜回退不透明），独立靛蓝/浅紫液体指示器随激活项居中；修复激活文字对比。
- **按住左右滑动切换**：在底栏按住横向拖动即可跨页滑动——指示器连续跟手并按离槽位距离横向拉伸（0–28%）、玻璃预览胶囊显示目标图标与名称、跨项触发短震动与目标高亮，松手后按最近槽位切换并落位；支持取消/失焦恢复、点击抑制防误触；Alt+M / Alt+←→ / 底栏点击等价保留，尊重减少动效。
- **共享轴切页**：`enterTab` 在支持的 Chromium 上使用同文档 View Transitions API（`.page` 命名快照，旧页按拖动反方向退出、新页从拖动方向轻推入位，260–300ms、无回弹），不支持或减少动效时回退原有淡入；过渡可打断并吞掉中止拒绝，JS 异常为零。
- **验收**：真实 Chromium `ui_redesign_e2e.mjs` 55/55（新增分组布局/筛选展开/玻璃 Dock/拖动预览/双向切换与方向清理）；`tests/console_pro.py` 69/69；`tests/ui_prod_check.py` 夹具（含新增 `dock_glass`、`installed_layout`）通过；按用户要求发布前停止其余回归与重复巡检，生产只记录部署后状态读取（`docs/production-3.14.0.json`）。
- **发布与生产**：见 `docs/release-3.14.0.json`、`docs/production-3.14.0.json` 与 `docs/PROGRESS.md`。

## 3.13.0

**Web 控制台工作台式改版：按状态引导的首页、折叠筛选的紧凑目录与分区设置编辑（宿主/控制台 3.13.0；28 个插件包不变，proto 3.7.0、sdk 3.8.0，TUF v25 不变）。**

- **工作台式首页**：默认入口改为首页。领航卡按当前状态给出唯一主动作（未添加账号→添加账号；离线→连接设置；有功能配置错误→检查设置；在线→管理功能）；未送达/待确认回执作为提醒行直达原因；「最近与常用」直达最近打开的功能、面板或页面（记录上下文，回到原位置）；机器人管理区四行显示账号、后台任务、版本更新与运行诊断状态。搜索框常驻首页与目录页，支持 `/`、`Ctrl+K`、`Enter` 直达、`↓` 进结果，按功能、设置项、面板、指令分优先级排序，先显示 10 条并按需展开。
- **功能目录**：已安装与发现新功能合并到同一页两段切换；筛选与排序默认折叠为「N 项 · 筛选与排序」一行，展开后是用途分类与快速筛选的等宽网格（无横滑），排序独立成下拉；可获取按用途分组、未安装项顶部推荐、行内两行摘要截断与状态胶囊（安装/已安装/可更新），行高保持紧凑；搜索与空态文案直白。
- **设置工作台**：系统设置分「日常 / 账号 / 范围 / 维护」四区：日常区聚焦名称与指令前缀、主题（跟随系统/浅/深）与字号分段控件、自动更新，更新源/窗口/控制台监听折叠进高级设置；账号区按卡片管理、显示等待/在线状态、重连全部、添加与移除；范围区黑白名单开关互斥且切换时保留列表；维护区聚合宿主路径、外部工具、备份/迁移/日志入口与服务启停。保存栏吸底，只提交发生改动的字段（不再整份重发），支持「撤销修改」回到上次保存；字段级校验自动切到对应分区并定位到出错字段；空白首账号属于基线，改名称/主题不会意外创建账号。
- **新品牌与 PWA 图标组**：「初芽」标记（紫蓝渐变圆角底 + 白色对话气泡机器人脸 + 薄荷新芽）统一 favicon、顶栏、抽屉、错误页与 manifest；生成 16/32/192/512、maskable 192/512（满幅不透明、主体在安全圆内）、monochrome 512、apple-touch-icon，以及「记忆 / 功能 / 指令」三个桌面快捷方式与各自 192 图标；`scripts/make-icons.py --check` 校验尺寸、透明度与安全圆。`index.html` 首帧前套用已存/系统主题，两张 theme-color meta 随系统或手动覆盖切换。
- **视觉系统**：浅色 `#F6F6FC` / 主色 `#5346C7`（靛蓝与薄荷），深色 `#12131D`；六类任务色调图标、统一列表/胶囊/开关与页面淡入（160ms，不反弹、可打断）；顶栏精简为「指令」+ 菜单，主题/刷新收进抽屉工具区；桌面（≥1080px）侧栏固定并展开「更新 / 运行状态」。
- **验收**：`scripts/ui_prod_check.mjs` 生产只读巡检 19 项（隐私输出过滤、拦截写操作、异常脱敏、PWA 图标尺寸/不透明/安全圆、快捷方式）；新增 `tests/ui_prod_check.py` 合成夹具；`ui_redesign_e2e.mjs` 48 项、`ui_audit.mjs` 43 项、`ui_stability.mjs` 13 项、`ui_receipts_e2e.mjs` 12 项、`ui_plugin_lifecycle.mjs` 10 项、`ui_memory_e2e.mjs` 20 项、`tests/console_pro.py` 59 项同步新交互并全过；`tests/redesign.py`、`tests/console.py`、`run_suite.py --jobs 3` 37/37；`cargo test --locked --workspace` 全过。
- **发布与生产**：见 `docs/release-3.13.0.json`、`docs/production-3.13.0.json` 与 `docs/PROGRESS.md`。

## 3.12.0

**Web UI 人性化与交互重构（宿主/控制台 3.12.0；28 个插件因 manifest 分类口径统一全部补丁升版；proto 3.7.0、sdk 3.8.0；TUF v25）。**

- **新品牌与图标组**：双弧环抱一粒暖金光点的「微光」标记，统一顶栏、抽屉、帮助、连接/口令页、回退页、favicon、192/512、maskable、monochrome 与 apple-touch；`scripts/make-icons.py` 可重现（`--check`），深浅色与小尺寸清晰。
- **按任务场景重做分类**：AI 智能 / 群聊互动 / 群聊管理 / 图片与视频 / 资讯与提醒 / 系统与工具 六类，统一 28 个 manifest、已安装、可获取、配置、帮助与业务面板；`SECTION_BY_ID` 兼容旧包过渡。
- **筛选平铺与信息减负**：所有筛选条去掉横向滚动，改为按屏宽自动换行的等宽网格；近→「最近使用」条与可获取推荐卡；恢复、更新、任务、设置、插件详情里的连接/进程/调度/日志/迁移、TUF/通道/维护窗口、任务编号/载荷、锁版/回退/卸载/权限原文等专业低频项收进高级折叠；权限白话化。
- **恢复页排版**：失败概览与主操作并入标题行（宽屏右对齐、窄屏整行），原因汇总 chip，空态也给安心说明，技术详情仍折叠。
- **可获取状态感知详情**：已安装最新→打开/管理，不再显示确认安装；未安装→安装；可更新→更新到目标版本；已停用→重新启用；已锁版→解除锁版；有面板/可回退→对应主操作。
- **手势与键盘等价**：左缘右滑开抽屉、抽屉左滑关闭（阈值+跟手+速度+减少动效尊重）、主页面横滑切换；保留菜单/关闭/底栏按钮与 Alt+M、Alt+←/→ 等价键位。
- **更新引擎**：自动更新默认开启并依维护窗口执行；插件热更新、控制台签名资源热更新（`console/latest.json` 逐文件验签原子替换）；宿主核心整包下载验签+ELF 校验+原子替换+保留回退+安全重启+健康检查/连续启动失败自动回退；控制台新增页面/核心更新卡片与 API，CLI 增加 `update console|core|rollback-core` 与 `repo publish-console|publish-core`。
- **验收**：真实 Chromium `scripts/ui_redesign_e2e.mjs` 48 项（360/390/1280、大字号、触控≥44、模拟手势、PWA installability、零异常、零溢出）；`tests/redesign.py` 7 项、`tests/update_assets.py` 22 项；`run_suite.py --jobs 3` 36/36（400.32s）；`cargo test --locked --workspace` 37 目标全过；生产只读巡检 7/7。
- **发布与生产**：GitHub Release v3.12.0（8 资产）；console/3.12.0 + core/3.12.0 + TUF v25（351 目标，上传 52 文件跳过 50 基线）发布阿里云并更新 Caddy acumenV3 路由；生产 `~/dev/acumen3` 备份 `acumen3-pre-3.12.0-20261225-043316` 后升级，3.12.0/28 包/20 启用/双 Satori online+events_live/worker_errors=[]/doctor+validate ok/auto=true/v25 0 更新。

## 3.11.1

**长期记忆索引查询性能修复（宿主/控制台 3.11.1；oai 1.8.0 / ambient 1.6.0 / 其余插件不变，proto 3.7.0、sdk 3.8.0，TUF v24 不变）。**

- 生产 305 万条实测发现：FTS5 表同时存放原文/元数据列时，高频词（如「表情」）在 `ORDER BY bm25` 下会为全部命中物化内容行，单次搜索达 3.7 秒。
- 索引 schema 升 v2（宿主启动自动重建，约 2.5 分钟后台完成）：`msg_fts` 只保留分词 `tokens`（查询仅取 rowid + bm25），原文与元数据移到普通表 `docs`（主键回表 + 会话/成员/平台/账号/时间/类型部分索引）。
- 查询改为「FTS 候选 → 主键回表 docs 应用筛选」；带筛选且候选不足时逐级放宽候选数，仍不足则回退到限定范围的 `plain LIKE`（走筛选索引与类型部分索引），保证窄筛选结果完整；未筛选的精确整句加权仍在 Rust 侧候选池重排。
- 重启前旧 schema 1 索引自动清空重建，无需手工删除；`tests/memory_search.py` 断言 schema 2，全部通过。

## 3.11.0

**长期记忆检索、控制台失败回执可解释与可获取清单重排（宿主/控制台 3.11.0、oai 1.8.0、ambient 1.6.0、sdk 3.8.0；proto 3.7.0；其余 26 个插件复用 3.9.0/3.10.0 已验证包）。**

- **宿主长期记忆索引（`crates/host/src/search.rs`）**：独立 `data/search.db`（WAL、读写连接分离），FTS5 + jieba `cut_for_search` 词索引 + 原文/发送者/会话/类型位/时间元数据；按消息 id 高水位后台增量同步（启动后自动追平、入库提交立即唤醒、每批 1000 条事务）；会话/成员计数分面表；损坏自动隔离重建、源库截断自动重置。查询去单字虚词、末词前缀、多词 AND 零结果时对 2–3 个实词自动放宽 OR（`relaxed`），显式 `mode=any` 供长期回忆；BM25 候选池在 Rust 侧重排（精确整句加权）并生成安全分段高亮片段；上下文直接查主库包含纯媒体消息。
- **宿主服务与 CLI**：新增插件服务 `history_search`（`history_read` 权限 + 群/私聊/会话/登录账号强制作用域，越权返回 `cross_scope_denied`）；SDK 3.8.0 新增 `history_search` 调用；`acumen history search`（人读高亮/JSON、筛选、日期按北京时间整天）与 `acumen history index [--rebuild]`；控制台 API `/api/search`、`/api/search/status`、`/api/search/facets`、`/api/search/context`、`/api/search/sync`（均需口令）。
- **控制台记忆页**：底栏第六项「记忆」+ 抽屉入口；M3E 石墨搜索页（16px 搜索框、会话/成员/类型/时间筛选、自定义日期、加载更多、命中高亮、原地上下文折叠、`/`、`↑/↓`、`Enter`、`Esc`、索引整理进度自动刷新、无结果/虚词空态、深浅色/360–1280px 无溢出、屏幕阅读器状态）。真实 Chromium `scripts/ui_memory_e2e.mjs` 20 项。
- **oai 1.8.0 / ambient 1.6.0**：oai 智能体新增 `history_search` 工具（query/user_id/kind/since/until/hours/limit；返回可读转录与 message_id）；ambient 新增 `recall_enabled/recall_max/recall_older_minutes`，发言前以当前话题 `mode=any` 回忆更早旧事并注入提示（排除最近窗口与自己，失败静默，无外部调用）；工具循环也可调 `history_search`。
- **控制台线上体感急救（用户反馈）**：
  - 顶栏「失败 16」改为可点的「未送达 16」按钮，点击直达恢复页「发送失败与处理」；恢复页顶部说明卡汇总未送达数量与主要原因；每条失败按原因给出人话解释、处理建议、未送达原文、来源插件与目标会话，按原因筛选，技术详情折叠；「重新对账」只核对不重发、「忽略」只隐藏，忽略全部保留确认。
  - 「可获取」从大卡片长列表改为按分类分组的紧凑行（已安装只留详情按钮，标题即时显示总数/已安装/未安装；720/1080px 两/三列），保留搜索、分类/快捷筛选与排序。
- **验收**：见 `docs/TESTS.md` / `docs/memory-search-results.json` / `docs/memory-recall-results.json` / `docs/test-suite-results.json`；新增 `docs/MEMORY_SEARCH.md`，更新 README、OAI/AMBIENT/CONSOLE/PERFORMANCE/RELEASE/PROGRESS 文档。

## 3.9.0

**共享群聊记忆：宿主表情库、头像视觉描述与 OAI/ambient 互通（宿主/控制台 3.9.0、proto/sdk 3.7.0、oai 1.6.0、ambient 1.4.0；其余插件保持 3.8.0 版本）。**

- **宿主共享表情库**：新增 `crates/host/src/social.rs`，在 data/social/stickers/ 下维护索引、原图（按 SHA-256 去重，GIF 原样保留）与 320 像素透明 PNG 缩略图；单张 ≤5 MB/≤4096 像素，仅 PNG/JPEG/GIF/WebP，按使用次数与最久未用淘汰（默认 120、硬上限 400），自动收藏补全空/泛化标签、显式 note 可更新重复图标签。新增插件服务 sticker_list/import/export/update/delete（沿用 send_file 权限）与控制台 API `/api/social/stickers`（列表、上传、原图/缩略图、PATCH 改名、DELETE）；send_file 新增 `sticker: true` 输出 sub-type="1" 表情气泡。
- **oai 1.6.0**：新 sticker 工具（list/send/save/note）、satori_action 的发送部件支持 `{"type":"sticker","id":…}`；满档群聊提示注入共享表情库；新增 social_avatar 服务，按内容摘要把机器人头像描述缓存在 data/oai/social/avatars.json（6 小时 TTL、失败退避 10 分钟并保留旧描述），房间后台任务注入「你的头像」。
- **ambient 1.4.0**：收藏/贴图接入共享库，提示按话题排序 12 张候选并支持 `[贴图:#编号]`/关键词；旧本地表情由后台 migrate_stickers 任务迁入共享库；身份刷新时通过 oai social_avatar 把「你的头像」注入本群信息。
- **控制台**：ambient「世界与记录」新增 M3E 共享表情墙（透明底缩略图网格、搜索、批量添加、详情弹层预览/改标签/删除与确认、来源与使用次数），最近搭话记录展示群名/群内身份/头像描述；真实 Chromium 回归 `scripts/ui_social_e2e.mjs` 与深浅/桌面样张 docs/screenshots/social-*.png。
- **验收**：cargo test --locked --workspace 通过；新增 tests/social_memory.py（宿主 API、迁移、ambient、oai、头像缓存、UI 全链路）并纳入 run_suite；修复 tests/v1_restore.py 跨北京时间零点的禁言时间夹具。

## 3.8.0

**V1 剩余功能降级全量补齐（宿主 3.8.0；7 个插件独立升版；proto/sdk 3.7.0）。**

- **宿主/SDK 新能力**：`satori_api`（按读/写分类与授权范围转发 Satori 标准/内部方法，未知方法拒绝）；`command_proxy`（把 acumen 插件指令当作当前提问者发进当前会话，走完整权限/冷却/等待链路并收集出站回执）；`plugin_admin`（插件列表/配置脱敏查看/启停/改项/恢复默认）；`stats_query` 扩为多指标（字数、文本消息、表情/动画表情、图片/语音/视频、消息类型、被艾特/艾特他人、被回复/回复他人、按日完整走势与消息类型走势、禁言榜按 V1 实际时长/标称/最长/次数/提前解除/进行中口径）；消息入库派生列与 message_mentions/member_bans 表，历史行后台回填；notice.group_ban 入库与 request.group/guild-member-request 映射；matcher 到期回调 matcher.expired 定时派发。新权限 command_proxy、plugin_admin。
- **oai 1.5.0**：恢复 V1 智能体工具链——bash/read/write/edit/glob/grep（工作区沙箱与 proot，前缀/通配/正则/上下文/替换）、view_image、satori_context/read/history/group/api/action/memo、acumen_command 代办、schedule 提醒与定时任务（data/oai/reminders.json 持久化、按目标独立 30 秒 tick、重启续跑、任务到点走本房间 agent）、note 号主手记（每轮注入）、delegate 子助手、acumen_plugins 插件管理、上下文自动压缩交接摘要（recap）；群聊熟人记忆与群/自身身份注入系统提示词。
- **ambient 1.3.0**：多模态判定与发言上下文图片（下载/统一转 PNG data URL）；群友说话样本、最近自己说过的话防复读、见闻、群名/本群名片/群头衔注入；引用概率；复用 oai 群聊工具层并带每日动作预算；答疑放宽判定、新人进群主动招呼；自适应判定、突发提前看（防抖延迟）、冷却抬价、每日预算抬高与预算突破。
- **stats 1.2.0**：自然语言统计句——本群/所有群/我的/跨群我的/本群我的 + 今日/昨日/本周/上周/近7天/近30天/本月/上月/今年/去年/总 + 发言/发言字数/文本消息/表情包/消息类型/被艾特/艾特他人/被回复/回复他人/管理员与被禁言人禁言时长等 + 排行榜/走势 [+ 人数]；消息类型分布与按日走势；禁言榜说明。
- **welcome 1.2.0**：入群申请按关键词自动同意/拒绝与「欢迎 申请/通过/拒绝」人工处理；验证多机会重试与答错用尽/超时按留档/移出/禁言处理；验证未通过留档分页、按编号清除（确认）、按编号复核（在群、非管理员/群主、留档后未发言才可）并批量移出（确认）。
- **group_title 1.1.0**：机器人是群主时通过 internal/special_title 写入/清除真实群专属头衔，并确认/打开「展示成员群头衔」显示开关；失败如实汇报；sync_remote=false 可只登记。
- **lurker 1.1.0**：名单长图（按沉默时长分节、序号、头像/首字圆标、受保护统计，截图失败不影响文字分页）；超过 8 人的移出转后台任务分批执行，支持 暂停/继续/取消/进度，逐人落盘可重启续跑、op_id 幂等。
- **keyword_guard 1.1.0**：规则本（本群/全局规则、编号或词定位）、改动作与禁言时长、包含/正则模式切换、多词全含、停用/启用、删除进回收站与恢复、试跑；归一化匹配（全角/大小写/空白标点零宽）、正则对原文、逐规则命中统计与旧 rules_custom 迁移；配置 rules 继续只读合并生效。
- **验收**：cargo test --locked --workspace 通过；tests/v1_restore.py 65 项全过（真实 host + mock-satori + mock 模型端到端）；完整 scripts/run_suite.py --jobs 3 31/31；docs/v1-restore-results.json、docs/V1_RESTORE.md。

## 3.7.1

**GLES 配送卡片视觉与可读性升级（仅插件 gles 1.0.6；宿主/控制台/其余插件保持 3.7.0 与 3.7.0 阶段版本不变）。**

- 架位速查：长料号按远天规则取末七位短码，完整料号保留在明细与 title；非 ASCII 超长料号省略号兜底；末尾整排空位折叠成一行说明，稀疏架位不再铺满空框；16/13 列密格重新排布（色块+短码+槽位/方向/杠P/试装小徽标），不换行、不越格、保留两侧留白。
- 漆色识别：冰岛灰 #93a1ad、科技灰 #4c5f6e、天青月白 #9fc6d4、瓦当绿 #2f7358 等色板拉开明度/彩度并保持名称语义；架位格底回归中性纸面，色名改为实色色块+高对比墨字（浅色用 #101416、深色用 #fff），is-other 不再降透明度；深浅主题块面一致并有清晰描边；明细/统计的漆色胶囊统一为实色块，杠P（方形斜纹点+主色边）、试装（菱形点+虚线边）与汇总徽标统一形状。
- 整体排版：订单明细料号列加宽并统一行高/首行基线/数量无重复底色；统计卡事实并为单面板、供应商与班次补百分比、去掉重复供应商胶囊与组头/行级多余徽标、待出库只保留总览+供应商级；页脚去掉孤立分隔点并区分静态说明与「取文字版」操作态；暗色主题大色块改 tonal 深底。
- 验证：cargo test -p acumen-gles --locked 56 项通过（5 个样张生成 ignored）；新增 tests/gles_cards.py + scripts/ui_gles_cards.mjs，真实 Chromium 14/14 页（16/13 列密架、混放长料号、统计速查、订单、全色矩阵，深浅主题）边界/换行/对比度/短码/行对齐全部通过，样张 docs/screenshots/gles-*.png，证据 docs/gles-card-results.json。

## 3.7.0

**私聊投递契约与回执对账根治、防撤回全量恢复与专属工作台、AI 资讯全场景 M3E 卡片化、WebUI Pro（速读帮助/全中文控件/选择器/撤销与未保存守卫）、配置真实性清零、一键安装/迁移/历史承接与干净 V3 清理。**

- **版本**：宿主/控制台 3.7.0；proto/sdk 3.6.0（仅新增带 `skip_serializing_if` 的 `ConfigField`/`CommandDecl` 可选 UI 元数据，旧包签名字节不变）；全部插件 epoch 1、protocol 2..2。升版插件：ai_news 1.2.0、ambient 1.2.0、anti_recall 1.1.0、autoreply 1.1.1、keyword_guard 1.0.1、live_remind 1.0.1、lurker 1.0.1、oai 1.4.0、stats 1.1.0、webshot 1.1.2、welcome 1.1.0、gles 1.0.5、song 1.1.1、video_parse 1.1.1，以及文案清理 patch 升版 channel_info/echo/essence/gif/group_title/image_split/markdown/media/qr_scan/recall/repeater/sticker/wordcloud 1.0.1；help 1.1.1。
- **P0 私聊投递泄露与假对账（host satori/receipts/mock）**：统一 QQ（私聊线网 `private:<uin>`、群裸群号）与微信（私聊裸 `wxid_/gh_`、群 `@chatroom`）入站/出站/Target/cross_channel/回执校验。`receipts::resolve_target` 规范化目标、检测冲突参数与跨平台 ID（`platform_mismatch`）、`cross` 按规范身份与允许目标判定；`satori::create_message` 统一出口把明确定义的 5xx 业务失败标为非 ambiguous（`send failed (code=` 等），2xx 复核返回 `channel.type/id` 与期望落点；`message_matches` 严格校验 `channel.type/id`、发送者、时间戳与精确文本，删除宽松子串包含匹配；`normalize_event` 修复 `manual_self` 号主手打被 `is_self` 吞掉。mock-satori 按 QQ/微信真实规则设落点与拒绝私聊落群，支持 `code110` 本地失败气泡故障；新增 `tests/delivery_and_recall.py` 41/41。
- **防撤回 1.1.0（超越 1.x）**：11 键全部生效（`target`/`targets`、`enabled`、`private`、`operator_recalls`、`self_recalls`、`forward_records`、`include_media`、`ignore_users`/`exclude_users`、`retention_minutes`）；O(1) 哈希原文缓存 + 24 门控宿主后台任务预取媒体落盘并 `upload_media` 换 `internal:` 下发（正文 XML 不塞 base64）；合并转发展开为真合并转发卡、关闭时转文字记录；引用回复附原话；2 秒按目标独立聚批；`send_unknown` 绝不重发；支持多目标与号主默认私聊/微信文件传输助手；配置统一经 `self_config_update` 写 `config.toml` 单源（`on_init` 清旧 KV `settings`）。新增专属防撤回工作台（运行统计、去处管理与可达性、一键加本人私聊、策略开关即拨即生效、试发/清空确认）。
- **宿主历史与检索**：`messages` 新增 `(login_id, message_id, timestamp)` 索引；`history_query` 支持按 `message_id` 精确查（10 万行实测 15.971ms→0.0081ms，**1966×**，旧拉 200 条窗口命中率 0/30→200/200）、`order=desc`、返回 `content/segments/self_id`。`history.rs` 支持 `status/import/verify/archive/query`：300 万行旧 `bot.db` 实测全量导入 208s（14,438 行/秒）、日聚合幂等、核验通过后归档到 `backups/history-archive/`；`stats` 改北京时间统计且不双算。
- **AI 资讯 1.2.0**：全部定时与手动场景统一 M3E 阅读卡片（items 分页角标/连续序号、日周月报栏目轮流取与续页、模型/价格榜、热点榜与详情、额度重置），出图成功不补长文，关闭/失败回退要点分段或合并转发（`send_unknown` 不重发）；去重按目标隔离；58 项配置全接通，`aihot_enabled` 显式 false 生效；`targets` 配置单源（旧 KV `custom_targets` 经后台 job 迁移）；13 指令补示例与 detail；发消息类面板动作全部带确认。`tests/ai_news.py` 37/37、`tests/ai_news_cards.py` 77/77；实验室实跑五场景只发纯图片消息（65–69 字符）。
- **WebUI Pro（`res/console/` + `pro.css`）**：两轮独立盲审后精修（草稿基线与服务端同步、未保存关闭支持保存并关闭、帮助复制可执行短命令与搜索态分类计数、迁移默认不再自动停旧实例、直播字段可见标签、选择器去 `@chatroom` 与统一分段控件、吸顶栏/单层焦点/零值计数不染色等）；帮助与指令速读中心（分类索引、宽屏主从双栏、NFKC 多词搜索高亮且保焦点、免前缀标注、别名/示例点按复制、参数折叠、要点速记、键盘 `/`/`Ctrl+K`/方向/Esc）；配置全中文专属控件彻底消灭 schema JSON 文本框（分段 enum、带单位口语化数字、模板变量实时预览、群/人/目标选择器跨 tab 多选与去重、推送目标可达性标记、直播主播非空拦截、违禁词规则行、按群覆盖可选子键、递归子表）；保存成功 snackbar 带撤销（悬停/聚焦暂停）、单字段重置可撤销、字段级 diff 确认摘要、未保存关闭拦截、保存串行排队且保存期间继续编辑做乐观合并不丢失；`depends` 只降级不隐藏并提示原因、总开关整组柔和降级；`history.pushState/popstate` 支持安卓返回先关弹层与深链；`loadAmbient` 解包与面板动作 `action_ok`/`result.ok` 判定安全；资源面板 CORS/CSP/fetch 桥接；SSE 日志 3 秒合批渲染改善抖动；新增 `tests/console_pro.py` **69/69**、`tests/host_apis.py` **24/24**，原 `ui_audit` 42/42、e2e 11/11、stability 13/13 等全过。
- **配置真实性与面板**：oai 1.4.0（`chat` 三项、`model_filter`、`request_stall_seconds`、`request_timeout_seconds` 上限 600s，删死键 `media`）；ambient 1.2.0 删 52 个死键保留 35 真键并补中文分节；keyword_guard/autoreply/webshot/lurker/live_remind/welcome 接通旧死键并清 KV 覆盖；stats 1.1.0 从 27 键减至 21 键全部接通（含 5 组定时回顾、出图优先失败回退、冷群过滤、分散间隔）；各插件 manifest 清掉「Acumen 2.0/1.x 迁移包/兼容旧配置」对用户可见文案。新增 `tests/config_truth.py` 17/17、`tests/stats_history.py` 33/33、`tests/migrate.py` 63/63、`tests/plugins.py` 293/293、`tests/routing.py` 77/77。
- **一键安装与一键迁移**：仓库根 `install.sh`（验签离线整包/内嵌信任根/多镜像失败与低速自动切源/自动装依赖/runit+开机守护+电池白名单/原子替换与失败自动回滚/只读 Satori 探测引导接入，不回显口令/token）；`scripts/keeper.sh` 与 10 个快捷指令干净 V3；`scripts/pack_release.py` 固化离线整包/宿主 gz/repo tar/SDK tar/SHA256SUMS；`acumen migrate --auto` 一键预检/执行/核验/失败自动回滚；Web「迁移与核验」向导覆盖扫描→大白话预检→确认执行→核验→目标规范化→一键回滚全闭环（`console_pro` 真跑验证）；`tests/install.py` 105/105。
- **干净 V3 清理**：`res/console`、`scripts/`、`docs/`、`tests/` 去版本目录/前缀；二进制与库统一 `acumen`/`acumen.db`（旧库启动时原子改名无损迁移）；环境变量 `ACUMEN_*` 优先并兼容旧值/子进程双写；旧迁移器模块更名并保留历史发布证据 JSON（相关迁移器已在本版后移除）；冻结签名域 `acumen2-package-v1`/`acumen2-console-v1`/`AC2PKG01` 与 `protocol=2`/`version_epoch=1` 保持不动；新增 `tests/host_apis.py` 与 `tests/delivery_and_recall.py`，`cargo test --locked --workspace` **152 项全过**。

## 3.6.0

**视频解析 QQ 小程序/分享卡与合并转发全场景、链接判据统一；整页截图底部空白根治与微信公众号移动长截图恢复；GLES 排序速查雾灯架裁切修复；帮助卡片图与石墨 M3E 设计整体升级。**

- 版本：宿主/控制台 3.6.0；video_parse 1.1.0、webshot 1.1.0、help 1.1.0、gles 1.0.4（其余插件保持原版本，全部 epoch 1）。
- 视频解析与统一链接判据（crates/video-links、host satori/index/services、video-parse、webshot、mock-satori）：
  - 宿主 `xml_attrs` 反转义 XML 实体，Satori 裸布尔属性规范化，`<message forward>` 不再被当根节点丢弃；真实生产小程序卡（`&quot;`、换行、预览图在前）正确解析。
  - 共享 crate 新增 `unescape_xml` / `extract_http_urls` / `find_video_urls` / `text_has_link` / `card_payload_urls` / `segment_urls` / `segment_has_link` / `classify` / `canonical_url_key`：递归 JSON、嵌套字符串、mqqapi oldlink、miniapp 段、视频优先、过滤预览图、跟踪参数去重；宿主 links_only 文本裸链与卡片/转发判定统一。
  - 宿主新增 `forward_read` 服务（native:<父消息ID> 优先、resId 兜底、频道授权）；video_parse 展开合并转发（80 节点/3 层/去重）并抽取视频链接；引用消息手动取片也支持转发；webshot 跳过转发卡，按 video_parse claims 让路，普通卡片链接可自动截图。
  - `tests/v3_video.py` 扩至 48 项、video-links 7 项单测、video-parse 14 项单测；生产形状卡片、裸短链、多链接、引用、转发两路径全通过。
- 整页截图与微信公众号长截图（crates/host/src/cdp_shot.rs、webshot）：
  - 根因：旧流程先量高再把视口拉到整页高度并 captureBeyondViewport，100vh/百分比布局二次膨胀，且 webshot 传 min_height=1800 把短页撑高；底部出现大片空白。改为固定 800 布局视口 + 滚动懒加载 + 显式 clip 截图，短页按正文高度、100vh 不膨胀、2x/3x 倍率与像素预算正确。
  - 恢复公众号文章移动长截图：MicroMessenger UA、480 宽 mobile、`data-src`/`data-lazy-bgimg` 补回、`/mp/wappoc_appmsgcaptcha` 验证页识别并跳过（不发空白图，手动指令回复跳过）；WALLED 放行 mp.weixin.qq.com，保留 support/channels.weixin 与 m.q.qq.com。
  - 真实公众号文章隔离实例端到端出图 480×1379（docs/v3/wechat-shot-real.json）；v3_plugins 251/251（短页 480×202、100vh 页精确 1900、短页 480×180、普通卡片截图、转发跳过）。
- GLES 排序速查雾灯架（gles 1.0.4）：16/13 列密格三行布局、行高 1.35、色名可换行、格子 44px；杠P/试装改右上角徽标；亮暗与 4 字长色名 Chromium DOM 边界实测 41/33 格零裁切溢出；v3_gles 127/127。
- 帮助卡片图（help 1.1.0）：石墨原色 M3E 四类 640 宽卡片（功能总览/功能详情/指令索引/关键词搜索高亮），image_scale 默认 3.0，深浅色自动，图片关闭/失败自动分段文字回退；权限补 screenshot/send_file；v3_features 61/61。
- 控制台/PWA 设计升级（console 3.6.0）：统一内联 SVG 图标 sprite 替换全部 Unicode 符号；顶栏/抽屉品牌标记与 PWA 图标同几何「环抱一粒光」并加入暖金光点令牌；去掉过冲回弹、卡片悬停不再位移；输入框统一 16px；所有可见交互 ≥44px 触控；插件卡与概览更紧凑；ui_audit 扩到 42 项全过（含 SVG 图标/16px/44px 检查），v3_console 108/108。
- 文档：新增 docs/v3/HELP.md、WEBSHOT.md，更新 VIDEO_PARSE.md、GLES.md、CONSOLE.md、PROGRESS.md、TESTS.md。

## 3.5.5

**OAI 1.3.0：Midjourney 绘画上线（默认 V8.2、中文提示词自动翻译、relax 省钱模式）；真实端到端出图验证。**

- Midjourney：识别 mj/mj_*/midjourney/niji 模型名；提交 `/mj-{mode}/mj/submit/imagine` 并轮询 `/mj-{mode}/mj/task/{id}/fetch`，成功后下载 PNG（2048×2048）发群并附摘要；失败/超时明确回报。
- 版本策略：2026-12-24 实测 apilio 上游最高可用 V8.2（官方默认已 V9 但上游拒绝 `--v 9`；不指定版本时供应商默认旧 `--v 7`）；插件新增 `mj_version` 默认 `8.2`、`mj_mode` 默认 `relax`（fast/turbo 可按模型名或配置）。
- 中文提示词：上游拒绝非 ASCII 提示词；插件先用默认文本模型翻译成英文并保留 `--ar`/`--style` 等参数，再附加 `--v 8.2`。
- 真实验证（docs/v3/midjourney-real-results.json）：V8.2 直接提交与插件中文提示词端到端均 SUCCESS（2048×2048 PNG，约 9 MB，耗时 129 秒，图片发送上传校验通过）；成本两次成功 V8.2 usage +16（约 8/次），失败任务不计费。tests/v3_oai_ext.py 扩至 13 项全过，cargo test --locked --workspace 全过；mock-satori 上传上限放宽到 128 MB。
- 充值后补充图像核验（隔离实例，docs/v3/oai-media-real-results.json）：0.01 的 flux-schnell 上游 HTTP 500 未产出；改用 gpt-image-2（0.06）成功生成 1254×1254 PNG 并发群（预览 docs/v3/screenshots/oai-image-gpt-image-2-real.jpg），usage 读取仍为 6043.368；音乐/视频按用户指示暂缓。
- 发布：仅 oai 1.3.0（epoch 1），宿主/控制台/其余插件不变；TUF v16→v17 单插件增量；生产热装并核验健康。

## 3.5.4

**OAI 1.2.1：修复视频生成接口路径（保留 /v1），并完成真实接口核验与生产模型清单修正。**

- 根因：generate_video 用 api_base() 去掉 /v1 后再拼 /video/generations；实测 apilio 根路径返回 200 HTML 首页，正确路径是 /v1/video/generations（返回 JSON 业务错误/任务）。修复为使用 endpoint.base 原样拼接提交与轮询路径；tests/v3_oai_ext.py 12/12 回归（mock 同时兼容两路径）。
- 生产配置修正：[plugins.oai] image_models 原为 gpt-image-2.5/2.6，apilio 返回无可用渠道并要求 gpt-image-2 / gpt-image-1.5 / gpt-image-1；已更新为可用模型并保留旧名兼容，热加载通过 config validate。
- 真实接口核验（不向真实群发测试消息）：
  - 隔离 OAI 实例使用生产 DeepSeek 凭据：直接 TTS 生成 WAV、插件 ASR 转写真实音频、插件 TTS 转出 MP3 语音气泡，3 次真实请求均成功且插件无 warn/error；证据 docs/v3/oai-real-results.json。
  - 隔离 OAI 实例使用生产存储供应商（apilio）探测图像/音乐/视频：房间与请求路径均到达供应商，但账号余额 0.006320 低于预扣费（图像 0.06 / 音乐 0.50 / 视频 1.20），三类均返回 HTTP 403 insufficient_user_quota；视频路径修复后由 HTML 200 变为 JSON 403，证实路径正确；未成功生成成品，待充值后复测。证据 docs/v3/oai-media-real-results.json。
  - 生产 ambient 真实群流量：临时把 learning.min_messages 降到 2、reflect_min_fresh 降到 8 让真实消息触发后台任务，完成后恢复原值；日志实测「风格学习完成」「复盘完成」，状态落盘 learn_profile 2 条、threads 2 条；未发送任何测试消息。证据 docs/v3/production-3.5.3-ambient-real.json。
- 发布：仅 oai 1.2.1（epoch 1），宿主 3.5.3/控制台 3.5.3 与其余插件不变；TUF v16 增量上传；生产 ~/dev/acumen3 热装并核验健康、连接、无 warn/error。

## 3.5.3

**ambient 1.1.0 补上复盘/学习/扫群/表情库/群管动作；song 1.1.0 多音源与登录 Cookie；autoreply 1.1.0 合并转发卡片与电商气泡；GLES 1.0.3 石墨触屏面板与超大打印包；宿主修复后台任务跨插件服务调用。**

- ambient 1.1.0（crates/plugins/ambient，新增 agent.rs）：
  - 复盘学习：后台任务定期把最近群聊整理为「最近在聊的事 / 梗与约定 / 自己说过的话 / 群友印象」，写回状态并注入后续发言提示词；受 reflect_interval_minutes / reflect_min_fresh 限制，失败退避重试。
  - 风格学习：learn_fresh 达到 min_messages 且空闲后后台归纳 [风格]/[口癖]/[接法] 画像，注入提示词；失败不阻塞回复。
  - 定时扫群：schedule.tick 到期后提交后台 scan 任务重看近期群聊并按判定门槛补搭一句，仍受冷却、小时上限与高峰姿态限制。
  - 表情库：群里图片自动经后台任务下载（仅认 PNG/JPEG/GIF/WebP，≤3 MB，LRU 淘汰到 sticker_max），提示词给出可用表情，回复中的 `[贴图]` / `[贴图:关键词]` 会补发对应图片；面板可列出与删除。
  - 群管动作：仅 management_auto 且群在 management_groups 白名单内时，模型回复末尾的 JSON 动作可在额度内执行撤回/禁言/踢人（management_actions、management_daily、management_excluded 约束，只允许针对 30 分钟内最近消息/发言者，同日同目标不重复执行）。
  - 宿主任务授权修正（services.rs）：服务调用把 job_id 传给提供方 worker 时不再要求 job.feature == 当前 worker.feature，后台任务里跨插件调用 oai 不再误报 job_expired。
  - 控制台 ambient 面板展示复盘记忆、学习画像、群管记录与表情库；新增 sticker_delete 面板动作。tests/v3_ambient.py 扩至 16 项通过。
- song 1.1.0：sources 可选 bilibili/netease 并保序尝试；网易云搜索 + outer/url 直链下载音频（校验大小与音频头），非音频/失败自动回退 B 站搜索取片；支持网易云歌曲直链与其它站点直链；bilibili_cookie / netease_cookie 可选登录 Cookie（搜索与下载随请求携带，不回显）；「点歌 登录」查看各音源登录状态。tests/v3_plugins 新增网易云直链/直链回退/B 站 Cookie/登录状态用例。
- autoreply 1.1.0：合并转发改为真正一张 `<message forward>` 卡片（节点含 author/文本/表情/@/图片，失败回退逐条发送）；新增电商气泡 reply（`bubble` 字段：title/desc/price/shop/image/link），由宿主 CDP 按 520px 石墨 M3E 商品卡截图发送，失败回退文字版；新增 screenshot 权限。tests/v3_plugins 新增合并转发卡片与电商气泡图发送断言（247 项全过）。
- GLES 1.0.3：推送台面板改为石墨原色素雅主题（亮 #F7F8F9/#3D5A6C、暗 #101416/#A6C8DC），去掉旧紫色；按钮/开关/标签/分段控件统一 ≥44px 触控目标、输入 16px 防聚焦缩放、viewport-fit=cover 与 safe-area 底部留白；新增 scripts/v3/ui_gles_touch.mjs 用 Chromium 移动端触摸事件做真机式冒烟。超大打印包上限提升到 2000 页 / 384 MB 输出 / 128 MB 输入合计（单份 96 MB），新增 2000 页合并单测；v3_gles 新增 170 单 ×5 份 = 850 页含速查打印包与 24 条状态指令并发测试，127/127 通过。
- 版本：宿主 3.5.3、控制台资源 3.5.3、ambient 1.1.0、song 1.1.0、autoreply 1.1.0、gles 1.0.3（均为 epoch 1）；oai 1.2.0、webshot 1.0.1 及其余插件不变。

## 3.5.2

**OAI 1.2.0 实战能力补齐：会话附件收件箱、视觉/语音（DeepSeek ASR/TTS）、长回复卡片图、图像/音乐/视频生成、proot 沙箱终端；整页截图按页面行盒空隙避让；超大文件上传/发送放宽。**

- OAI 1.2.0（crates/plugins/oai，新增 attachments/card/media/speech 模块）：
  - 附件收件箱：进房间的图片与文件自动取回到 `data/plugins/oai/inbox`（16 MB 上限、安全文件名与去重、200 个/7 天清理），面板可列出并按确认文本清理；纯附件消息可触发回答。
  - 语音：配置 DeepSeek 后语音先走 `/v1/tools/asr` 转写；需要朗读的回复走 `/v1/tools/tts`，WAV 经 FFmpeg 转 MP3 语音气泡发送。
  - 视觉与卡片图：图片附件规范化为 PNG data URL，以多模态 `image_url` 块送模型；长回复用宿主 CDP 整页截图渲染 520px 石墨 M3E 卡片图，失败回退文字且不重复。
  - 媒体生成：房间绑定图像/Suno 音乐/视频模型时直接生成；图像出图、音乐出语音与音频文件及歌词摘要、视频出视频气泡与群文件及摘要。
  - proot 沙箱终端：full 档且 admins 内的号主可用 `run_terminal`；私有 `/work` 与 `/tmp`、只读系统、清空环境变量、隐藏宿主家目录与凭据，默认 10 秒可配 3-60 秒，输出截断 24K。
  - 修复房间创建解析：描述后残留前导空格导致供应商/模型被当成后续提示词。
  - 新增 `tests/v3_oai_ext.py` 12 项端到端（收件箱、面板可见、视觉块、ASR、TTS、卡片图、沙箱执行与隐藏宿主、非管理员无终端、图像/音乐/视频生成）；`tests/v3_tools.py` 13/13、`tests/v3_plugins.py` 238/238。
- webshot 1.0.1：整页截图为切片向宿主请求页面文本行盒与媒体外框空隙，切点优先落在空隙中避免拦腰截断文字/图片；无空隙数据时回退原等分切片。新增 3 个单元测试。
- 宿主 3.5.2：`http_request` 响应上限 16 MiB 且支持 `body_base64` 请求与 `response_base64` 二进制响应；`send_file` 新增 `audio: true` 语音气泡并支持 `ACUMEN2_SEND_FILE_MAX_MB`（默认 512 MiB，64-1024）；Satori 上传超时可配 `ACUMEN2_UPLOAD_TIMEOUT_SECS`（默认 300 秒，30-1200）；截图服务返回页面行盒空隙供 webshot 避让。
- 验收：cargo test --locked --workspace 全过；run_suite 21/21；v3_oai_ext 12/12；v3_tools 13/13；v3_plugins 238/238；v3_gles 123/123；v3_console 108/108；v3_update 13/13。

## 3.5.1

**控制台石墨原色与顺手度升级、PWA 图标集补齐、可更新数误报根治；GLES 排序速查标注待出库；README 瘦身对齐 V3 命令。**

- 可更新数误报（宿主 `update.rs` + 前端 + CLI）：
  - 根因：TUF `catalog.json` 累积历史目标（28 个插件 × 历史版本 × 4 平台）；`update::catalog` 原样返回全部目标，前端 `newer()` 与 `scripts/v3/acumen status` 只逐段比数字，把 3.x（epoch 0）旧目标当成比 1.0.0/1.1.0（epoch 1）更新，并把其他平台与旧版都计数。
  - 宿主 `update::converge_entries`：按当前平台（`check_platform_req`）、协议区间、`min_host`、更新通道筛选，再按 `(version_epoch, semver)` 为每个包 id 取最高版本；`update catalog` 与 `/api/state.catalog` 只给收敛结果，`update catalog --all` 与 `catalog_history` 保留全量历史。
  - `/api/state` 插件对象补 `version_epoch`；前端 `newerEntry` 与 CLI 状态按 epoch 优先比较；目标元数据补 `section/rank/panel_count`。`tests/v3_update.py` 扩至 13/13（多平台收敛、--all 历史、epoch 优先、渠道/协议/min_host/平台过滤、v12 样式旧 3.x 不覆盖 1.x）。
- 控制台石墨主题与筛选（`res/console-v2`）：
  - `tokens.css` 从紫色 Fidelity 换为石墨原色：中性冷灰表面 + 冷灰蓝主色（浅色主色 #3D5A6C、表面 #F7F8F9；深色主色 #A6C8DC、表面 #101416），保留深浅色、高对比度与减少动效；body 去掉径向渐变，骨架屏去掉 shimmer，更新页 `hero-card` 改为安静的石墨表面卡（去掉紫色渐变/高光/白字）。
  - 已安装页补全分类筛选（manifest section：AI / 消息 / 媒体 / 群管 / 订阅 / 系统 / 数据）与快捷筛选（配置错误 / 已停用 / 有面板 / 可更新）及默认·名称·问题优先·最近安装排序；可获取页（未安装 / 可更新 / 有面板 / 按名称·体积）与全部插件配置页（配置错误 / 可配置 / 已停用 / 有面板 / 配置项多优先）复用同一筛选条与排序控件；卡片展示分类标签，已安装卡片可直接进「配置」或业务面板，搜索/筛选可一键清除。
  - UI 审计扩至 39 项（石墨平铺表面与主色、更新页静默 hero、已安装/可获取/配置筛选条、筛选联动与清除），交互 e2e 11/11、稳定性 13/13、回执 5/5、图库 7/7、OAI 6/6、插件生命周期 10/10；v3_console 108/108。
- PWA 图标：按站内「环抱一粒光」品牌标记生成石墨底冷灰蓝开放环 + 暖白圆心图标：`icon.svg`、192/512 PNG、maskable 192/512（全出血 + 安全区）、apple-touch-icon 180；`manifest.webmanifest` 名称改「知微 Acumen」、主题/背景色 #F7F8F9、`purpose` 分离不混用；`index.html` 深浅 theme-color 与图标链接、apple-touch 元信息；宿主 `/icon-*.png` 以 image/png 提供。测试校验清单字段、六个图标响应与 MIME。
- GLES 统计卡片待出库标注（gles 1.0.2、远天 17.2.3）：`Card` 解析顶层 `pending` 与扩展后的 `ranges[].pending` / `suppliers[].pending`；排序速查区域在有待出库单时显示黄色 warning-container 提示条（警示图标 + 左侧警示条 +「待出库 N 板 · 尚未排完」），部位与供应商行标待出库板数；0 时保持安静，无区间但有未排完单时仍显示速查提示。站点 `summary_state` 按当前视图待出库单（`pending_head`）统计部位/供应商拆分，筛选与夜班隔离同口径；Python 135 项与 GLES 单测 53 项通过。
- README 瘦身为面向使用者的入口：一句话定位、按用户视角的能力概览与文档链接、常用 V3 `acumen` 命令与 9 个快捷指令，`acumen2` 仅列为宿主/开发命令，不再堆叠测试清单与内部实现。
- 版本：宿主 3.5.1、控制台资源 3.5.1、gles 1.0.2（epoch 1），其余 27 个插件保持原版本；一键安装与 V1→V3 一键升级继续推迟。

## 3.5.0

**Web 控制台与 OAI 房间能力补齐：欢迎配图图库/photoEditor（相册上传、缩略图、内容哈希去重、图库选择、预览与移除）、AI 房间与收件箱业务页（分区、建房/改房/历史/清空/删除、收件箱清理）、OAI 工作区文件工具沙箱（仅 full 档且配置 admins 的号主可用，工作区隔离、拒绝越界与符号链接）。修复 OAI 面板前端未解包 data 导致供应商/房间数据一直为空。**

- 欢迎配图图库 / photoEditor（宿主 gallery.rs + /api/plugins/{id}/gallery、asset 上传/读取/删除 + 控制台）：只对登记插件 welcome 开放；上传按字节识别 PNG/JPEG/WebP/GIF，16 MB 上限，超过 2560 像素或 3 MB 非 GIF 先缩到 2560，按内容 sha256 前 8 位去重并保留可读词干；缩略图按需生成并缓存 .thumbs/（JPEG）；取文件仅认普通文件名，拒绝路径穿越、未登记插件与非图片。
- 配置弹层欢迎图库编辑器：显示已配置 join.images 方格缩略图，可点开预览大图（M3E 灯箱，Esc/遮罩关闭）、移除、粘贴图片直链；「从相册选择」多选逐张上传，失败不耽误其余并提示；本机图库其余图片可一键选回；保存沿用现有配置校验/自动备份/热加载。
- OAI 房间与收件箱面板：oai 插件面板新增 room_detail / room_save / room_delete / room_clear / inbox_clear 动作与 manifest 确认约束（删除房间、清空历史、清理收件箱需确认文本）；控制台「AI 房间与供应商」页分「供应商 / 房间 / 收件箱」三区：房间卡片与统计、新建/编辑房间（描述/模型/思考强度/工具档位/系统提示词）、公共与每个私聊用户历史查看（最近 200 条）、清空、删除；收件箱列出 data/oai/inbox 文件并可清理。
- OAI 数据解包修复：面板接口返回 {ok,panel,data}，前端此前直接当数据对象读取导致默认模型/供应商/房间数长期显示空；现统一解包 data，供应商页与房间页均显示真实数据。
- OAI 工作区文件工具沙箱（crates/plugins/oai/src/local.rs）：full 档且发送者在 [plugins.oai].admins 中时，模型可调用 list_dir / read_file（offset/limit 分段）/ write_file（≤256 KB）；全部限定 data/oai/workspace 内，拒绝绝对路径、..、符号链接与越界 canonical 路径，读限 2 MB 文本并拒绝二进制，写文件 0600；非管理员或未配置 admins 不提供这些工具。
- 测试：v3_console 扩展至 104/104（新增图库 API/UI 与 OAI 房间/收件箱 API/UI，含 CDP 审计 35/35、交互 e2e 11/11、稳定性 13/13、回执忽略 5/5、ui_gallery_e2e 7/7、ui_oai_e2e 6/6）；v3_tools 扩展至 13/13（本地文件写/读 e2e、路径逃逸拒绝、非管理员不可用）；cargo test --locked --workspace 全过。
- 发布范围：宿主 3.5.0（Android Termux）、oai 插件 1.1.0（epoch 1，独立包与 TUF 增量）、welcome 1.0.0 不变、其余插件保持（ai_news 1.1.0、gles 1.0.1、其余 1.0.0）、控制台资源 3.5.0；一键安装与 V1→V3 一键升级继续推迟。

## 3.4.4

**GLES 配送单只提醒一次（PDF 附件同口径）：同一张看板件配送单在下载地址/状态更新（同单 digest 变化）后不再重推第二份 PDF；修复前 05:27 与 05:52 同一配送单文件重复发送的线上问题。gles 插件 1.0.1 独立热更新，宿主与其余插件保持 3.4.3。

- 根因（crates/plugins/gles/src/paper.rs::watch_pdfs）：已送达的 PDF 以「文件名命中的 files 记录 + digest 相等」判 current；配送单正文状态更新后站点 digest 变化、rev 不变，watch_pdfs 把同一 id 重新排入待发并 send=true，drain 再次发送同名 PDF。现在配送单一旦进入 pdf_done 或其文件记录已 sent_at>0 就不再安排发送，其他单（board/id）仍按 digest 更新重发。
- 回归：tests/v3_gles.py 新增 pdf.delivery_digest_change_no_resend（同单 digest 更新后轮询不产生第二份 RLN9.pdf），全套 123/123（docs/v3/gles-results.json）；cargo test -p acumen-gles 52 通过。
- 发布与生产：gles 1.0.1（epoch 1）包 SHA-256 8ca07b0f8659cffffd914688421713f7b75750ad9fabdae16ca51922215e61e7；TUF 在 v10 基线上增量发布为 v11（267 目标；上传 4 个文件，跳过 288 相同基线文件），线上 metadata/target 哈希与本地一致；生产 ~/dev/acumen3 备份 ~/dev/backups/acumen3-pre-gles-1.0.1-20261224-060241 后热安装：宿主 PID 25912 与其余 worker 不变，gles worker 由 1.0.0 热换为 1.0.1（pid 26772，generation 11），doctor ok、双 Satori online+events_live、worker_errors=[]、回执 failed 0 / dismissed 7 / unresolved 0、update check 读到 metadata v11。证据 docs/v3/release-3.4.4.json、production-3.4.4.json。已知薄弱项与 3.4.3 相同，未在本版处理。

## 3.4.3

**插件独立语义版本与独立热更新：28 个插件重基到各自 1.0.0 版本线（ai_news 1.1.0），宿主按 (version_epoch, version) 比较并支持 epoch 重基升级；核心不升、仅发单个插件即可经 TUF 更新并在运行中热替换该插件 worker。AI 资讯卡片恢复并升级 V1 M3E 视觉；测试套件从 507s 精简/并行到 139s。**

- 插件独立版本（crates/proto、host/pkg.rs、repo_publish.rs、update.rs）：
  - 清单 version 即插件自己的语义化版本，与宿主版本解耦，每个插件 Cargo.toml 改为显式版本。宿主/SDK 改为 3.4.3 / 3.5.0（Manifest.version_epoch 默认 0 不进入签名规范化载荷，旧 2.1.1 包验签继续通过）。
  - version_epoch 单调版本线：先比 epoch 再比 semver；3.4.x(epoch 0) → 1.0.0(epoch 1) 视为升级，无需 --allow-downgrade/--accept-major。packages.json 记录 epoch，TUF custom 携带 version_epoch，epoch>0 文件名带 -e1。
  - 新增 tests/v3_versions.py 14/14：3.4.0(e0) → 1.0.0(e1) 经本地 TUF 更新，宿主 PID 不变、hello worker 热换 1.0.0、无关 echo worker PID 不变、新回复生效；rollback 再热换回 3.4.0 且回复恢复。
- AI 资讯卡片重构（ai-news card.rs、res/cards/*、main.rs、aihot.rs）：
  - 迁入 V1 M3E tokens/m3e 设计系统（608px 版心、20px 根字号、27.5px 标题/17.5px 正文/12px label、800 字重、tabular-nums、balance/pretty），相纸+大圆角卡面+描边、主色圆点眉标与时间戳、主色规则线；序号牌+中文分类+信源+时间+评分，句末智能截断 128 字，细线分隔。
  - 六类主色 seed 浅深双套，日读/夜读自动切换；card_scale 默认 2.0→3.0（1824px 输出）；标题移除 ⚡ 前缀。
  - 文档卡结构化渲染：【导语】→lead 卡、▍栏目→主色竖条栏目头、数字条目→悬挂序号列表、缩进行→元信息、·→圆点快讯；标题>12 字自动降 headline-medium；整页截图底部引用行完整。
  - v3_ai_news 36/36（新增夜间主题像素与日报文档卡渲染检查）；样张 docs/v3/screenshots/ai-news-{before,after-light,after-dark,doc-light}.png；说明 docs/v3/AI_NEWS.md。
- 测试精简提效（scripts/v3/run_suite.py、docs/v3/TESTS.md）：21 个 Python 回归由串行 507s 降到 3 并发 139s（3.65×），CPU 累计 405s（-20%）。v3_console 195s→108s（截图默认移出回归、稳定性页签 13→6 个代表页）；v3_update 22s→6.5s（4s 慢响应+ACUMEN2_UPDATE_TARGET_TIMEOUT_SECS=10，Rust 单测断言默认 600s）；删除 v3_plugins 中与 v3_video/v3_video_native 重复的 9 项 video_parse 检查；修复 v3_migrate 版本夹具。
- 验收：cargo test --locked --workspace 全过；run_suite 21/21（docs/v3/test-suite-results.json）；v3_versions 14/14；v3_ai_news 36/36。
- 发布：宿主 3.4.3 / 28 插件（ai_news 1.1.0 + 27×1.0.0，epoch 1）/ 控制台保持 3.4.2；TUF v10 与生产上线核验见 docs/v3/release-3.4.3.json、docs/v3/production-3.4.3.json。

## 3.4.2

**Web 控制台不再弹失败提示或遗留告警、页面不再闪烁/自行滚动；插件卸载入口置顶并改用应用内确认，支持按功能 ID 卸载与大包本地安装；宿主新增控制台登录 Cookie、回执忽略与 128MiB 上传上限。**

- 打开控制台无失败提示与告警：宿主在带有效 `t` 打开首页/API 时下发 `HttpOnly; SameSite=Strict; Max-Age=1年` 的 `acumen_token` Cookie（带 `t` 的首页静态资源/API 响应），控制台保留 localStorage 作为回退；之后不带口令打开 `/` 或 PWA（manifest `start_url: "/"`）仍自动登录。app.js 读取后从地址栏移除 `t`，未授权时只显示内联引导卡而不弹红色失败 toast；补 `<link rel="icon">` 与 `/favicon.ico` 消除 404。失败回执新增忽略能力：`receipts.dismissed_at` 列、`POST /api/receipts/{id}/dismiss`、`POST /api/receipts/dismiss-failed`（审计 `receipt.dismissed`/`receipt.dismissed_all`），恢复页每张失败卡「忽略」+ 顶部「忽略全部」，忽略后只收进可折叠「已忽略的历史失败」；头部 `失败 N` 徽标（错误色）只统计未忽略失败。生产 3.0.0 遗留的 7 条 invalid channel_id 失败已审计忽略，打开控制台不再出现黄色失败告警。
- 消除闪烁、抖动与自行滚动：轮询刷新按页面内容签名门控（installed/available/updates/jobs/recovery/config/logs），数据不变时零 DOM 重绘；恢复页运行时长/调度 p95/日志面板改为原地差异更新；`.page` 入场动画只在切换页面时播放一次（520ms 后移除 class），刷新不再重放；重建时保持窗口滚动与焦点并 `preventScroll`；插件配置定位只滚动弹层内部（不再 `scrollIntoView` 带动整页）；日志页改为增量追加/裁剪单行 DOM（保留已有首行节点），只有跟随开启且已在底部才吸底，用户上滚不抢滚动、滚回底部恢复跟随；日志区 `overflow-anchor: none`。CDP 实测 13 页各 4.6s 空闲轮询 DOM 变更为 0、滚动位移为 0、动画 none、无 toast/溢出；日志追加 6 行仅 6 次节点新增，上滚保持 scrollTop=0、底部自动跟随。
- 插件可卸载/重装：卸载按钮从超长配置弹层底部移到详情顶部操作区，说明数据/配置默认保留；全部 `confirm()` 改为 M3E 应用内确认对话框（`#confirm-dialog` alertdialog，焦点陷阱/Esc/遮罩取消，危险操作默认聚焦取消），不再依赖可能被 PWA/WebView 屏蔽的原生 confirm，并为卸载/回滚/安装/恢复操作补 `try/finally` 保证 busy 复位；宿主 `uninstall` 支持包 ID 或任意功能 ID 解析。界面卸载→状态移除→config `[plugins.echo]` 与 data/echo 保留→`/api/install` 重装闭环通过；修复控制台 `/api/install` 受 axum 默认 2MiB 请求体限制无法上传大包（`DefaultBodyLimit::max(128MiB)`），14MB 测试包上传/重装通过。
- 测试与维护：v3_console 扩展至 88/88（新增 Cookie/API 认证 4、favicon 1、回执忽略 7，以及 `ui_stability.mjs` 20/20、`ui_receipts_e2e.mjs` 5/5、`ui_plugin_lifecycle.mjs` 10/10、UI 审计 35/35、交互 e2e 11/11 与截图）；更新 v3_e2e 标题替换、v3_ai_news 版本断言（读清单）、v3_update 夹具版本与 v3_plugins 非卡片引用/歌曲导出清理竞态，修复 3.4.1 并发提交后的测试夹具漂移。
- 发布范围：宿主 3.4.2（Android Termux 必保并已上线）；控制台资源 3.4.2 原子发布到线上并安装到生产；插件保持 ai_news 3.4.1 + 其余 27 个 3.4.0；TUF v9（238 目标）未变。证据 `docs/v3/{console-ui-stability,console-ui-receipts,console-ui-lifecycle,production-3.4.2,release-3.4.2}.json`、`docs/v3/console-results.json`。

## 3.4.1

**AI 资讯引用修复：引用普通群消息回复纯数字不再误报「没有找到这张卡片对应的资讯」；只有引用本插件近 30 天内的资讯卡片才按序号提取链接。**

- 根因（crates/plugins/ai-news/src/card.rs::extract_reply）：引用目标存在且文本可解析为序号时，无论被引用消息是否属于本插件的卡片，都会返回错误提示；因此在群里引用别人的消息回「6」「1」等常见数字也会触发机器人回复报错。修复：被引用消息不在卡片记录中时返回 None 静默忽略，交由后续正常命令/消息处理；引用本插件卡片时的序号解析、0=全部、范围校验与链接提取保持不变。
- 测试（tests/v3_ai_news.py）：新增 3 项回归——普通消息引用 + 数字不产生任何回复；本插件卡片引用 + 序号仍正确提取 AIHOT 链接；卡片发送路径正常。套件 33/33 通过（docs/v3/ai-news-results.json），cargo test --locked --workspace 全过。
- 发布范围：仅 ai_news 插件 3.4.1（宿主与其余 27 个插件保持 3.4.0）；TUF 仓库 v9（238 目标，增量新增 ai_news-3.4.1-android-aarch64-termux.apkg），生产 ~/dev/acumen3 已安装并核验 doctor ok / 双 Satori online+events_live / 启动后 0 warn-error / worker_errors=[]；证据 docs/v3/release-3.4.1.json、production-3.4.1.json。

## 3.4.0

**AI 资讯与跨平台发送架构修复、GLES 黑色/杠P 可视区分、M3E 控制台业务面板与仓库清理：卡片整页截图不再裁掉底部引用行；发送目标改为显式平台/类型/会话/登录绑定，调度器与回执不再从最近会话或在线连接猜测；GLES 新单卡用斜纹漆点/底纹胶囊/高对比「杠P」字标/行底主色带区分黑色基础版与杠P；控制台新增 ambient 人格与记录页、OAI 供应商模型拉取与 Ping、SSE 实时日志与 Web 启停确认；删除 legacy、docs/v2 与旧 1.x/2.x 脚本，v2 回归改名 v3。**

- AI 资讯卡片（crates/plugins/ai-news/src/card.rs、crates/sdk/src/host.rs）：卡片与文档图改用宿主 CDP 整页截图按内容实际高度出图（替代固定估算高度），标题/摘要用 -webkit-line-clamp 并保留底部 18px 内边距与换行脚注；8 条长文（显示 6 条 +「另有 2 条」）与长标题回归中页脚完整可见（docs/v3/ai-news-results.json 30/30）。
- 发送目标架构（宿主 crates/host/src/{satori,receipts,services,scheduler,db,runtime}.rs、SDK crates/sdk/src/{types,host}.rs、ai_news/stats/gles/live_remind/lurker）：Target 统一为 platform:group|private:channel_id（末尾 |login_id 可绑定账号），兼容旧 group:/user:（按 platform 配置默认 red）与旧 groups/private_users/生产配置；宿主 send_message/send_file 只按显式 login_id 或 platform(+adapter) 解析唯一在线连接，缺失/多账号歧义/平台离线/登录冲突直接报错，不再读取 channel_routes 或回退其它平台；schedule_set 持久化 tasks.platform/adapter/login_id 并校验显式绑定，调度器 tick 仅按绑定解析（无绑定跳过并记录 last_error 脱敏告警）；config_update 改为使用 init 级授权令牌修复热更回调中 ctx 调用 stale_token 的问题；ai_news 目标不可解析时记录脱敏告警并跳过、不退回文字/其它平台；稳定 op_id 贯穿摘要/快报/定时档（失败复用回执重试、不明确回执对账不重复）。
- 跨平台与回执验收（tests/v3_ai_news.py 30 项）：生产旧配置 groups 兼容绑定 red 且不受微信同号最近会话污染；QQ 群 + 微信私聊多目标分别走 red/wechat 登录与回执；未知平台脱敏告警并跳过；QQ 离线时不向微信兜底且无 wechat 回执；HTTP 400 失败复用同一 failed 回执重试成功；服务端已记录后 500 的不明确回执对账 sent 且重放不重复；日志脱敏不含完整会话 ID。
- GLES 漆色与件别区分（crates/plugins/gles/src/card.rs）：黑色基础版保持圆形漆点 + 实线胶囊；杠P 同时叠加斜纹方形漆点、斜纹底纹与加粗描边胶囊、高对比主色「杠P」字标（11px 900 字重）、行底浅主色带与标题色，统计卡同步；架位速查格叠加主色描边/斜纹/主色 P 角标；单测 21 项（新增黑色基础版与黑色杠P 区分断言）；全部漆色矩阵样张与深浅截图 docs/v3/screenshots/gles-color-matrix-{light,dark}.png。
- M3E 控制台（res/console-v2/、crates/host/src/{console,configapi}.rs、ambient/oai 插件）：新增「角色与记录」页编辑 ambient persona/self/rules/voice（保存即写文件热生效、留空拒绝、恢复模板需确认）并查看 world.json 世界状态与最近搭话记录；新增「AI 供应商」页列出供应商（api_base/密钥是否设置/模型列表），支持单项或全部拉取模型、Ping 连通性（延迟与错误，密钥永不回显）并持久化模型列表；日志页接入 /api/logs/stream SSE 实时推送（新增行即时追加，SSE 可用时停用 4s 轮询，断线自动重连）；系统设置新增服务启停确认流（POST /api/power 校验确认文本、审计、延迟 1s 调度 ACUMEN_POWER_RESTART_CMD/ACUMEN_POWER_STOP_CMD，未配置时明确提示用 acumen restart/stop）；导航抽屉新增业务面板分组。
- 仓库卫生：删除 legacy/（1.x 源码/测试/文档）、docs/v2/、scripts/ 下 1.x 脚本（release/install/keeper/make-*/theme/mirror/owner-rhythm 等）与 scripts/v2 旧 bench/build/publish；将 v3 仍使用的 assert-boundaries 与 ui_audit/ui_console_e2e/ui_shots 移入 scripts/v3；tests/v2_{e2e,features,page_size,plugins,routing}.py 改名 tests/v3_*，routing 依赖内聚到 tests/v3_route_helpers.py；config.example.toml 改为 3.x 样例；清理根 .work 与临时残留，.gitignore 忽略 **/.work/。
- 验收：cargo test --locked --workspace 全过；tests/v3_ai_news.py 30/30、v3_gles.py 122/122、v3_console.py 67/67（含 UI 审计 35/35、交互 e2e 11/11、深浅截图含 ambient/oai）、v3_features.py 57/57、v3_plugins.py 247/247、v3_routing.py 75/75、v3_e2e.py 58/58、v3_page_size.py 1/1；插件版本：全部 28 个插件 3.4.0（SDK 变更后统一重编重发），SDK 3.4.0，宿主 3.4.0。
- 仍薄弱/未补齐（如实列出）：oai 终端/文件/群聊工具沙箱、卡片图、语音视觉、媒体生成与房间/收件箱面板；ambient 群管动作、复盘学习、定时扫群；song 登录与更多音源；autoreply 合并转发电商气泡；webshot 行盒缝隙避让；GLES 面板真机触屏、超大打印包与高并发；控制台配图图库/photoEditor；一键安装与 V1→V3 一键升级继续推迟；真实 16KiB 页设备、息屏低电与整机重启长稳未实测。

## 3.3.1

**宿主修复：更新下载不再被 20 秒总超时误杀，慢网也能装上大包；CLI 参数顺序兼容（--root 可写在包/功能名前）。插件与 TUF 目标仍为 3.3.0，本版只换宿主二进制。**

- 更新器（crates/host/src/update.rs）：元数据请求保留 20 秒总超时，目标包下载改为 600 秒总超时（连接仍 15 秒超时），并保留大小上限、长度与 SHA-256 校验；修复 12 MB 视频解析包在约 437 KB/s 链路上需 27.7 秒、被 20 秒超时截断导致 update apply 报 download_failed / error decoding response body 的问题。
- CLI（crates/host/src/main.rs）：remove / rollback / enable / disable / lock / unlock / dev 的位置参数解析跳过 --root / --dir 的值，acumen2 rollback --root <实例> video_parse 与 acumen2 rollback video_parse --root <实例> 等价。
- 验收：tests/v3_update.py 新增慢速目标下载回归（目标体 22 秒后结束仍成功安装 3.0.1 包）；cargo test --locked --workspace 全过；演练副本在线 update apply 从线上源装回 video_parse 3.3.0；生产升级宿主 3.3.1 后核验（docs/v3/production-3.3.1.json）。
- 发布范围：Android Termux 必保并已上线；桌面/Linux/macOS/Windows 为可选附带能力，CI 标记为非阻塞，不要求每版跟随；3.3.1 随版提供 Android、Linux x86_64/aarch64、Windows 宿主，macOS 可按需自行编译。

## 3.3.0

**视频解析按 1.x 全量恢复：B 站原生（稿件/分 P/番剧、durl+DASH 选流、多分片镜像与 FFmpeg 合流、匿名指纹/Cookie/风控归因）、抖音/快手原生解析、yt-dlp 出网闸沙箱与回退、QQ 卡片/小程序隐藏链接与 webshot 交接；统一配置入口（Web/CLI/config.toml）带深度脱敏、自动备份、差异与回滚；M3E 控制台补齐配置中心/设置/日志/审计/迁移核验/备份页；恢复 acumen CLI、快捷指令与 root 常驻守护。**

- 视频解析（最高优先）：新增共享 `crates/video-links`（21 站路由、AV/BV/分 P/ep/ss、短链）；`video_parse` 全量移植 1.x：B 站 view/playurl + PGC 季/单集、durl 多分片/镜像、DASH 按画质与体积预算选流（H.264 优先、4 档回退）、并行共享字节预算、FFmpeg 无转码 faststart 合流、409/412/429/403 风控中文归因、匿名 buvid3/buvid4 指纹与 Cookie、桌面 UA+Referer、付费/充电/预览/DRM/时长/体积拒绝；抖音 `_ROUTER_DATA`、快手 `INIT_STATE` 原生，抖音失败回退 yt-dlp；`egress` 公网地址/DNS 解析即连接/Fake-IP 仅按配置、每单随机口令本地 CONNECT 代理；`ytdlp` env_clear、进程组、RLIMIT_FSIZE、ffprobe 校验、TS remux 与诊断脱敏；状态去重兼容 v1（10 分钟/30 秒窗口）、短链单飞缓存 1h、消息别名归一后再计额度、发送 bubble/file/both 与静默语义；`on_event` 入宿主 job 后台取片、稳定 op_id、临时目录清理；服务 `video_parse.take/claims`，点歌跳过时长限制复用，webshot 通过共享路由 + claims 服务让路不再截 B 站/视频站；宿主 `EventFacts` 识别 QQ 卡片段里的隐藏链接。配置接受生产/1.x 全量键（`max_size_mb` 1–2048 实发按宿主 64 MiB 裁剪、`allow_fake_ip_dns`、secret cookie）。验收 `tests/v3_video.py` 40/40、`v3_video_native.py` 6/6、单测 17 项、`v2_plugins.py` 247/247；说明 `docs/v3/VIDEO_PARSE.md`。
- 统一配置与备份：`crates/proto` 递归脱敏嵌套表/数组/内联表密钥（`api_key/token/secret/cookie/...`）；插件配置保存递归保留 `********` 占位、保留未知键并写回全量键、写入前备份与审计；`configapi` 自动配置历史（`backups/config-history`，保留 40 份）、行级脱敏差异、恢复前自动备份与失败回写；`POST /api/settings` 校验/备份/热加载/重启 Satori 连接/审计；新增 `acumen2 config show|get|set|unset|validate|backups|diff|restore`；日志/审计 API 支持筛选并脱敏 `console ready …?t=` 与查询口令；新增迁移状态/核验 API、诊断缓存清理、手动备份 API。
- 8 个业务插件配置 schema 补齐 1.x 全量键（ai_news、ambient、anti_recall、help、keyword_guard、oai、stats、welcome），默认值取 v1 示例并归入高级折叠组；控制台配置弹层支持数字范围/JSON/必填前端校验、secret 清除、未建模键 JSON 编辑、撤销与恢复默认。
- M3E 控制台：顶部菜单 + 导航抽屉覆盖全部目的地；新增全部插件配置页、系统设置（全局/范围/连接/系统）、实时日志（搜索/级别/来源/跟随/复制/导出）、审计记录、迁移与核验、配置备份（脱敏差异/恢复）；外观主题三态与字号三档；深度脱敏展示；UI 审计 34/34 + 交互 e2e 11/11 + 截图 8 张（`docs/v3/CONSOLE.md`）。
- Termux 体验：恢复 `$PREFIX/bin/acumen` 与 12 个别名（start/stop/restart/status/open/console/ui/logs/doctor/update/verify/config）；`acumen open` 一条命令查看状态并打开控制台（口令不回显，无图形环境给地址文件路径）；启动提示含版本/根/连接/插件/健康/依赖缺失/可用更新/常用命令；9 个快捷指令模板与安装；root 守护 `/data/adb/service.d/acumen.sh`（runit/Termux 拉起、唤醒锁、省电白名单、尊重 down/强停）；更新 `.bashrc` 指到 V3。验收 `tests/v3_cli.py` 44/44 含 runit 强杀自愈。
- 测试：`cargo test --locked --workspace`、`v2_features` 57/57、`v2_plugins` 247/247、`v2_routing` 75/75、`v2_e2e` 58/58、`v3_gles` 122/122、`v3_jobs/v3_protocol/v3_tools/v3_faults/v3_ambient/v3_migrate/v3_replay/v3_update/v3_sdk_dev`、`v3_console` 52/52、`v3_cli` 44/44。
- 仍薄弱/未完成：OAI 供应商模型拉取/ping 面板、ambient 人设文件网页编辑与记录副页、部分 v1 记录类控制台页、Web 停止/重启按钮（交由 CLI/守护保持常驻）、SSE 日志（当前 4s 轮询）、配图图库；一键安装与 V1→V3 一键升级按用户要求推迟；真实外部平台风控与 16KiB 屏保/重启长稳仍未实机验证；详见 `docs/v3/CONSOLE.md`、`VIDEO_PARSE.md`、`PROGRESS.md`。

## 3.2.0

**GLES 插件按 1.x 全量恢复并升级为后台任务：统计/新单卡片图、订阅筛选与格式主题、交班与周期报告、共享纸单目录与索引、打印包（速查/份数/归拢/旧包回收/清理）与 App 打印状态联动全部落地；宿主补齐微信连接路由、目录查询、JPEG 整页截图、POST 下载与配置热更新钩子；119 项 GLES 隔离验收与 49 项单测通过。**

- GLES 配置与路由：manifest 补齐 v1 全量配置键（默认值/数值范围/secret）；订阅支持按组规则与每成员 `print_pack` 覆盖，`suppliers/parts/kinds/shift` 筛选、`format/theme` 覆盖、`command_scope` 与旧 `target` 兼容；微信目标强制走在线微信登录（QQ 干扰/非微信指令忽略）；全角 `！` 与 @ 显示名后的整词指令可用。
- 推送与报告：新单与统计卡片图走真实 Chromium 整页截图（JPEG，失败/超时自动回退文字且不重复发送）；`image/text/both`、订阅格式覆盖、待齐看板只发手机通知；交班摘要（07:00/19:00 边界、`previous` 与筛选查询、收件箱文字兜底）、周期报告（07:00–12:00 有效槽、30 分钟补发窗口、槽键幂等、`report_gap_minutes` 间隔）与分页文字完整对齐。
- 纸单与打印包：`api/pdf`（POST 兼容 GET 回退）校验 %PDF/EOF/大小后原子写入 `Download/知微纸单/YYYY-MM/`，维护 v2 纸单索引与打印包清单；配送单 100×70 mm 旋转标签转 A4 竖版；自动防抖增量包（`print_pack_delay`）、排序速查（每单一份、非排序单不附）、份数（排序单 1–5、配送单恒 1）、同类内容复用与旧包回收、打印包推送开关、超时重试退避、重启从持久状态恢复补发；只清理 App 已核对出纸且过期的纸单/整包，`0` 不清理；打印状态按 mtime/size 或 SHA-256 联动。
- 指令与后台任务：`排序统计`（出图/全文/筛选/用法）、`排序状态`、`排序绑定`、`排序打印`（新/未打印/全部/补打/上次/状态 + 类型筛选、单份直发、帮助与占用提示）在宿主 `command` job 执行；定时轮询提交 `tick` job，纸单补发与合包由 `drain` job 多轮处理；发送带稳定 `op_id`，明确失败回滚重试、不明确回执不重复；慢 PDF 下载期间同群 `!排序状态` 仍 <1s。
- 控制台面板：`gles_console` 换为 M3E 资源页（430px 触屏/深浅色/减少动效/44px 触控），支持全部站点/报告/纸单设置、订阅组与成员编辑器、站点自检、强制轮询、按筛选预览出图、试发、认领码、按名字/最近会话/群成员找接收人；保存经 `save` 校验后走宿主 console 配置通道并热加载，所有动作入审计，令牌只回 `token_set`。
- 宿主（3.2.0）：新增 `satori_logins`、`directory_query`（`satori_read` 权限）与 `send_message/send_file` 显式 `login_id`；粒度回执失败重试复用失败行、`strict_http_failure` 让 429/503 可同幂等键重试（普通插件仍保持未知回执语义）；`schedule_set` 绑定登录与微信目标调度回退；`screenshot` 整页 JPEG/quality/倍率 1–4/像素预算覆盖；`http_download` POST/body；命令解析支持全角前缀与 @ 显示名；SDK `on_config_changed` 钩子；资源面板 GET 返回插件数据。
- 验收：`tests/v3_gles.py` **119/119**（`docs/v3/gles-results.json`），Rust 单测 49 项，`v2_features` 57/57、`v2_plugins` 247/247，全工作区 `cargo test --locked`；GLES 迁移生产配置/旧状态（旧 `seen` 数组、认领码）在隔离实例验证；CI 四平台与发布/生产上线记录见 `docs/v3/GLES.md`、`release-3.2.0.json`。
- 仍薄弱/未在线验证：真实生产首次切到 3.2.0 后需观察一轮真实站点收件箱/纸单/卡片图；真实微信大文件 >64MiB 打印包发送受宿主 `send_file` 64MiB 限制（v1 无此限制，当前场景未触及）；真实 100+ 订阅高并发、异常微信目录接口与 16KiB 真机仍未验证；GLES 面板资源页交互用无头 Chromium 截图与 API 级验收，未做真机触屏人工走查。

## 3.1.0

**批量安装 57.7 倍提速与跨平台发布闭环：1000 个签名包一次安装 5.645s（3.0.0 逐包 325.9s）；oai 接入联网搜索/网页读取工具循环，ambient 接入高峰模型切换与确定性世界·心情状态，video_parse 新增 B 站原生 API 取片并在 CI 四目标上产出生产信任根二进制与验证包。**

- 宿主性能与安装：`acumen2 install --batch <目录|清单>` 与多包参数一次加载/一次落盘，状态改为紧凑 JSON，批量写入延迟到末尾统一 sync；缓存 Android API/页大小探测（每包不再 spawn getprop）、改用 ring 加速 SHA-256；1000 包（2.3 GiB）由 325.9s 降到 5.645s（约 57.7×，见 docs/v3/install-results.json 与 PERFORMANCE.md §5），单包 CLI 输出兼容；批量中途失败先落盘已成功包并可修复续装。
- 迁移与更新健壮性：`migrate --verify` 允许迁移后 plugins 数据增长与新增安装包并报告 data_growth（legacy 仍严格校验），修复生产升级后 verify 误报；宿主 `http_download` 支持最多 6 跳安全重定向（每跳复用 SSRF 校验）；修复 macOS statvfs 字段类型编译错误。
- oai 联网工具：房间工具档位 web/full 时向模型挂载 web_search/web_fetch 工具并执行多步工具循环（最多 6 步、本轮调用上限、结果截断、工具失败回信息给模型、兼容不支持 tools 参数的网关自动退回无工具请求）；搜索后端链支持 DeepSeek 官方 /v1/tools/search（与 /v1/tools/fetch）、Tavily、Serper、Brave、Searxng、Bing、DuckDuckGo 与自动顺序、多密钥顺延；本地网页抓取跟随重定向、剔除 script/style、解 HTML 实体、6000 字符分页读取并做轮内缓存；密钥与配置沿用 [plugins.oai.search]，帮助与清单说明同步；tests/v3_tools.py 9 项通过。
- ambient 节律：高峰时段判定（北京时间、weekdays/windows/holidays，支持跨零点）、normal/swap/sleep/pause 姿态；swap 只替换 billed_by_peak 的 deepseek 模型且默认只换判定、可 swap_reply；sleep 遵守 doze_gate_seconds 与 doze_reply_limit 且点名/指令可唤醒；世界/心情状态持久化到 data/plugins/ambient/world.json（精力/心情/当日发言/确定性天气与温度/档案）、注入系统提示并随搭话调心情，mood_enabled/life_enabled/world.enabled 可关；tests/v3_ambient.py 4 项通过。
- video_parse B 站原生：view + playurl(DASH) 解析 BV/AV 与分 P、按偏好清晰度/体积选 H.264 视频与音频流、体积与时长上限、宿主安全重定向下载、FFmpeg 合流 faststart MP4、失败自动回退 yt-dlp；原生函数单测与本地伪 B 站端到端 6 项通过；真实 B 站接口实测返回 HTTP 412 风控时按预期回退 yt-dlp（未宣称真实外部成功）。
- CI 与跨平台：每个 runner 用临时签名密钥并重嵌信任根做打包验证，Python 统一 UTF-8（修 Windows cp1252）；矩阵改为 release 构建+测试，保存生产信任根宿主与全部插件二进制供本地重签发布，并做 init + 批量安装 28 包 + doctor + list 烟测；Linux 协议任务新增 tools/faults/ambient/migrate/video_native 测试并安装 ffmpeg；macOS 使用 macos-15 修复 runner 配置；补全测试清单的平台改写与 v3_migrate 数据增长断言。
- 测试与证据：tests/v3_tools.py 9、tests/v3_faults.py 14、tests/v3_ambient.py 4、tests/v3_video_native.py 6、tests/v3_migrate.py 19、现有 v3_jobs/v3_protocol/v3_sdk_dev/v3_replay/v3_update 与 v2 回归全通过；原始输出 docs/v3/{oai-tools,fault,ambient,video-native,install}-results.json。
- 仍缺：oai 终端/文件/群聊工具沙箱、M3E 卡片图、语音视觉、媒体生成/MJ/收件箱/提醒/面板；ambient 群管动作、情绪复盘学习、定时扫群/面板、语音图片理解；video_parse 抖音/快手原生解析与真实风控登录；song 登录与更多音源；autoreply 合并转发电商气泡；gles 打印 App 本机状态联动；webshot 行盒缝隙逐行避让；真实 16KiB 页/息屏功耗/10 万级迁移/跨平台真实主机运行仍待实机证据。

## 3.0.0

**同群不阻塞与可恢复任务模型：长模型/媒体/外部调用由宿主接收为持久任务并释放会话；慢模型 3 秒期间同群 !echo 中位 5.25ms（2.1.1 对照 2768ms，约 527 倍）；配套跨语言协议与 Go/Python 参考插件、Rust SDK 一条命令新建项目与热更、M3 Expressive 五页控制台（任务页/调度观测/离线恢复）、离线路由回放与脱敏追踪、2.x→3.0 迁移、v3 独立 TUF 渠道与平台筛选。**

- 可恢复任务模型：新增 SQLite jobs（kind/payload/操作者/账号/目标/调用链/授权范围/截止时间/包版本/幂等键/租约），job_submit 立即返回，宿主独立并发（默认 32、每功能 8、每功能队列 256 背压 overloaded）、priority/创建时间公平领取、重启租约恢复、retryable 指数退避、取消/换代/禁用/卸载立即过期并丢弃过期结果；每次宿主调用复核任务状态、截止时间、代次与目标范围，HTTP 长调用可被取消/截止中断；发送沿用 op_id 幂等与回执对账。
- oai 房间对话改后台任务：on_event 立即返回；支持「房间!」停止（取消任务并回滚未答用户消息）、新消息打断并把未答内容追加进上下文、「房间~」重试、模型错误按尝试次数重试/提示、历史按 job id 去重。
- 路由与观察：保留 2.1.1 索引与 75 项语义；同步调用前观察队列 flush 有界（ACUMEN2_OBSERVE_FLUSH_MS 默认 1500ms，超时放行并计入 observe_flush_timeout_total），慢观察者不再阻塞主链。
- 协议 v3（兼容保护）：宿主支持协议 1/2，Hello 增加 host_protocol_max，Ready 增加 capabilities；v3 官方包声明 protocol 2..2 且 min_host 3.0.0，2.x 旧宿主验清单直接拒绝安装/升级，不误升不兼容包；3.0 宿主继续运行 2.x 协议 1 插件与旧包。规范 docs/v3/PROTOCOL.md、protocol.schema.json、12 帧样例；sdk/reference/{python,go} 标准库参考插件与 31 项一致性验收（双向服务调用、权限与跨目标拒绝、取消、崩溃恢复、热替换、异常帧、背压、幂等）。
- Rust SDK 与开发：acumen-proto/acumen-sdk 独立 3.0.0 显式依赖；acumen2 new-plugin 生成独立工程；acumen2 dev 支持 --dir 外部项目（保存只构建/换载该插件，失败保留旧版，仅清单改动零编译，控制台资源热加载）；实测独立项目冷构建 25.2s、保存到正确新回复 1.42s（Termux）。
- 控制台（M3 Expressive）：全新色板/形状/动效/字阶令牌；五页（已安装含运行概览、可获取、更新、任务、恢复）、任务页（摘要/筛选/取消/重试/载荷摘要不展开正文）、恢复页新增调度 p95/丢弃/让路指标；加载骨架、空态、断网/失败与在线恢复、搜索过滤、44px 触控、焦点陷阱、底部弹层手势、深浅色/对比度/减少动效；CDP 审计 22/22。
- 观测与回放：/api/state 增加 jobs 摘要，dispatch 增加任务计数与 job_ms；/api/jobs 列表/取消/重试；/api/trace?event_id= 聚合 flow/job/回执；acumen2 replay 离线回放路由并用 --compare 输出升级前后决策差异（不回显正文与命令参数、零网络副作用）；jobs 14 天/5000 条留存与日志轮转。
- 迁移：migrate 自动识别 1.x/2.x 源；2.x→3.0 支持 plan（配置/包/数据摘要、各表条数、legacy 条数、空间与冲突）、apply（源变化拒绝、运行中拒绝/可选停旧服务、备份目标、复制配置 0600/packages/resources/trust/state/plugins 数据、legacy 历史同盘硬链接只读快照、v3 schema 打开与逐项校验、幂等）、verify（允许迁移后增长校验）、rollback（写入保护、--force 先暂存再恢复）。
- 跨平台：去除宿主 Unix 硬编码（文件锁/权限/进程存活/进程组/信号/页大小/磁盘空间 cfg 分平台），清单平台校验与仓库 targets 增加 platform/protocol/min_host 元数据，update apply 按 os/arch/abi/page size/min_api/协议/最低宿主版本筛选并拒绝错包；新增 scripts/v3/build_matrix.py 按目标平台改写清单并生成签名包/TUF 仓/控制台资源包与 .github/workflows/ci.yml（Linux amd64/arm64、Windows amd64、macOS arm64 构建测试 + 协议/任务回归）。
- 验收：v3_jobs（release 宿主，22 项全过：空闲 !echo p50 3.61ms、慢模型 3s 期间同群 5.25ms/p95 7.73ms、另一群 4.34ms；AI 最终正确回复、停止/打断追加/强杀重启恢复/禁用丢弃）；v3_protocol 31 项；v3_sdk_dev；v3_replay；v3_migrate 15 项；v2_page_size 1/1、v2_features 57/57、v2_plugins 247/247、v2_routing 75/75、v2_e2e 58/58、ui_audit 22/22、cargo test --workspace。
- 仍有限制：oai 联网搜索/工具沙箱/卡片图/语音视觉/媒体生成/MJ/收件箱/面板；ambient 世界模拟/复盘/群管/语音图/高峰/扫群/面板；video_parse 原生平台 API 与出网闸；song 登录与更多音源；autoreply 合并转发气泡；GLES 打印 App 状态联动详见 docs/v3/PROGRESS.md；Linux/Windows/macOS 依赖 CI 构建验收，本机实机验收为 Android Termux。

## 2.1.1

**兼容 2.0.1 旧宿主的升级修复：包签名 v1 规范化载荷改为 2.0 清单投影（订阅 observe 与 2.1 新路由字段不计入 v1 载荷，文件摘要/权限/入口等执行字段仍全部签名），使 2.0.1 宿主可验签并在线升级到 2.1.1，同时 2.1.1 宿主继续验签 2.0.1/2.0.0 历史包。2.1.0 的 2.1 包为全量新字段签名，2.0.1 旧宿主无法升级到它，已由 2.1.1 取代（TUF 与 GitHub Release 不再以 2.1.0 为最新）。**

- 其余功能、修复与验收数据同 2.1.0（精准路由/观察队列/进程预算与排空换代/凭证与历史隔离/legacy 导入校验/webshot 整页切片与降质/回执索引热路径修复）。
- 兼容验证：新宿主安装 2.0.1 旧包成功；2.0.1 旧宿主安装 2.1.1 新包成功；隔离实例经 TUF 在线 update check/apply 把 echo、oai 从 2.0.1 升到 2.1.1 成功。
- 大库迁移备份：SQLite backup_to 原实现最多 50 次 ×256 页（约 12,800 页/50MB），生产 1.6GB 旧 bot.db 会以 backup rc=0 finish=0 失败；改为持续分块至 SQLITE_DONE（BUSY/LOCKED 退避上限 500 次），生产迁移实测 3.9s 完成 1.798GB legacy/bot.db 备份。
- 正常停机/空闲回收/换代不再计入 worker_errors 与崩溃退避：仅未撤销的异常退出进入退避，回收日志记录 reason=idle_ttl 后不再被误报为崩溃。

## 2.1.0

**精准路由、预算调度与规模验收：500 个启用插件下每条消息只命中 2 个时仍只调用 2 个插件；固定命中端到端 p95 与仅启用 2 个的对照相差 0.4 毫秒；补回 webshot 整页滚动切片/压缩降质与迁移后历史只读查询/幂等导入，并修复回执对账全表扫描造成的周期性消息停顿。**

- 路由索引：订阅可声明 command_only、keywords_any、exclude_keywords、media_any、links_only、reply_only、mentions_self、platforms、logins、config_groups_key 等宿主廉价条件；按 hook/topic（精确/通配）建原子替换索引，前缀命令 HashMap + 非前缀最长匹配。纯命令消息只投归属功能与 direct 命中功能，无关插件不启动、不构造载荷、不发 RPC；同功能多订阅去重、同步优先观察、消费短路、改写文本后重解析命令并重算候选；sent 钩子走同一索引。
- 观察队列：订阅 observe=true 把返回值无关的观察任务放入每功能有界 FIFO（ACUMEN2_OBSERVE_QUEUE 默认 256，单消费者保持功能内顺序），同功能同步调用前等待此前观察任务排空；满队列丢弃并计数/限频日志，单次超时 ACUMEN2_OBSERVE_TIMEOUT_MS 默认 30s 取消计数，不重试，默认 at-most-once。
- 进程预算与调度：默认上限按 packages×2 夹 16–128 后再按 MemAvailable 收紧；ACUMEN2_MAX_WORKERS / ACUMEN2_IDLE_TTL_MS 可显式控制；同名功能 ensure/init 预热/换代共用单飞闸合并并发冷启动；容量满只淘汰空闲 LRU，在途功能不淘汰；换载/禁用/卸载/升级/退出登记 retiring 并排空在途 RPC（升级 30s、禁用/卸载 10s、退出 2s 兜底），排空期间旧代仍可完成回执/发送调用；init 预热计入同一预算；插件进程在宿主 stdin 关闭后快速退出，SIGKILL 宿主不再遗留孤儿进程。
- 观测：/api/state 新增 dispatch（候选/调用/排队/处理/路由耗时 p50-p99、观察入队/完成/失败/超时/丢弃、events_dropped 计数、逐功能候选/调用/错误/唤醒/回收/观察计数、最近 64 条 flow）、routing（generation、路由数、init_features）与 budget（max_workers、idle_ttl、live_workers、observe_pending）；worker 快照记录 calls、start_reason、started_ms、idle_ms；启动日志打印 dispatch budget，唤醒/回收原因写插件日志。
- 热路径修复：receipts 仅 op_id 索引导致每秒对账全表扫描并持有写锁，50k 回执时每秒停顿约 60–120ms；新增 receipts(status, created_at)/(status, next_reconcile) 与 messages(login_id, group_id, timestamp)/(login_id, channel_id, timestamp)。同条件 100 条/秒宿主 queue_ms p95 30–45ms → 1–2ms，端到端 p95 70–129ms → 11–14ms。
- 历史快照与隔离：acumen2 legacy status/query/import/verify 支持只读查看 data/legacy/bot.db、按账号查询、SQLite ATTACH 分批幂等导入 messages 与逐账号 count/sum/max 校验；history_query / stats_query / activity_query / text_corpus 增加 login_id=grant.login_id 过滤，实现跨账号隔离。
- webshot 整页：宿主 screenshot 新增 full_page=true，用 Chromium DevTools Protocol 量取 scrollHeight、按 min_height/max_height 与 24M 像素预算拉大视口整页截取；webshot 在插件侧切片（最多 8 片）、PNG 超 max_image_kb 自动转 JPEG 降质（最低 35）并继续等比缩小直到预算内；短页保持单图 shot.png 旧语义，CDP 失败回退单屏视口。
- 调度与规模验收：新增通用探针包 crates/probe-plugin、tests/v2_routing.py（75 项：冷启动单飞、命令/关键词/媒体/引用路由、改写重匹配、消费短路、观察饱和/超时/不重试、预算淘汰与在途保护、init 预热、热更/禁用/回滚在途、legacy 导入/校验、跨账号隔离）与 scripts/v2/bench_scale.py / bench_paired.py / bench_fanout.py。
- 实测：500 启用固定命中 2 个，配对暖态 p95 对照 13.613ms → 500 启用 14.022ms（增量 0.409ms ≤ 2ms）；每轮 1000 条调用/候选 2000/2000、缺失 0、重复 0、无关插件调用/唤醒/trace 0；对照 2.0.1 原版（b52ca56）同样 500 启用：单条完整处理 11.3–11.9s（调用全部 500 插件、128 常驻 worker、PSS 311MB）→ 13.8ms p95（2 worker、PSS 31.2MB），约 819 倍。分段 2/已装500仅启用2/100/300/500：p95 12.95/13.64/13.30/14.18/13.80ms；8 群 18.31 vs 18.10ms；零命中候选 0、路由 p95 0.045ms；宿主启动 404→608ms、多约 6.7MB PSS。高扇出：同步 N=64 p50 213ms，N=128/预算 128 触顶换载 14.7s；观察 N=200 预算 256 时主链路 p95 47ms、10000 观察完成无丢弃，预算 32 时进程抖动明显。
- 验收：cargo test --locked --workspace、assert-boundaries.sh、v2_page_size 1/1、v2_features 57/57、v2_plugins 247/247（新增 webshot 整页 3 片与 JPEG 降质）、v2_e2e 58/58、v2_routing 75/75、ui_audit 19/19。
- 仍未迁移/验证：oai 的联网搜索/工具执行沙箱/卡片图/语音视觉/生成与面板，ambient 的世界模拟/情绪复盘/群管/语音图片，video_parse 原生平台 API 与出网闸，song 登录与更多音源，autoreply 合并转发电商气泡，GLES 打印 App 本机状态联动；真实 16KiB 页设备、息屏功耗/唤醒、真实平台线上高并发与 10 万级历史迁移仍受环境限制未在线验证。详见 docs/v2/PROGRESS.md。

## 2.0.1

**知微 2.0 全量迁移发布：28 个签名原生业务插件全部落地并通过隔离回归、故障与断电恢复演练；补齐 OAI 房间与搭话、点歌、视频解析、AI 资讯文档卡片，发布 TUF 不可变包与隔离灰度校验基准。**

- 完整迁移 28 个业务插件（本轮补迁 video_parse、song、oai、ambient；前序 recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot 与原有 13 个）：oai 兼容旧 config.json 房间与历史、多供应商/环境变量密钥解析、oai 服务供搭话复用；song 支持 B 站搜索、可选模型挑歌与导出音频；video_parse 覆盖 21 站链接路由、yt-dlp 取片、去重限额与手动取片；ambient 提供人格窗口、判定搭话与点名直答。迁移器 28 项全部 migrated 并复制对应数据目录，ctl/logger/recorder/restart/meta_filter 由宿主接管、phone 由宿主 notify 覆盖。
- 业务补强：ai_news 日报/周报/月报、模型榜、价格榜、额度重置输出 M3E 文档卡片图并保留文字降级；GLES 工作台待出库拉取、PDF 原单等比合并与排序速查、上次重发/补打/筛选；repeater 全媒体指纹、延迟复读与打断取消；lurker 两步移出与签名资源专页；回执失败路径与重试、对账告警与恢复页；webshot 自动跳过视频站链接。
- 宿主能力：message_get/member_list/activity_query/text_corpus/notify/screenshot/schedule_once、sent 钩子、视频文件消息、服务调用与 http 请求超时上限 180 s、worker 默认上限随已装包自适应（packages×2 夹 16–128）避免多插件 LRU 换载。
- 验收：cargo test --locked --workspace、边界检查、页面尺寸 1/1、v2_e2e 58/58（含 SIGKILL 断电恢复演练与迁移数据复制）、v2_features 57/57、v2_plugins 243/243、ui_audit 19/19。明确降级与未验证项（真实 16 KiB 页设备、息屏功耗、真实平台风控/高并发、oai/ambient 高级能力子集、webshot 整页滚动）记录在 docs/v2/PROGRESS.md。
- 发布：TUF 不可变包与版本化元数据先写入 /var/www/bot-updates/acumen-v2/，最后原子切换 timestamp；保留 GitHub 同签名备源与离线包，旧 2.0.0 预发布包保持在不可变 targets 中不再作为最新版本。

## 2.0.0

**宿主与业务拆分为 Cargo 虚拟工作区：默认只构建 acumen2 宿主，业务改为独立编译、签名、按功能选装的 Termux arm64 原生包。首批迁出 echo、复读机、定时资讯；增加按需进程代次换载、TUF 仓库与更新器、验签控制台资源、M3E 控制台与一次性 1.x 迁移器。1.x 源码保留在 legacy/，生产实例未切换。**

- 工作区默认成员仅宿主；窄协议帧（1 MiB/8 MiB 限额、请求关联、取消、资源句柄）与 SDK 独立；宿主不静态引用业务、图像/浏览器/PDF/ORM 等重依赖。
- 插件按需启动和空闲回收，换代先握手自检再原子切换，旧代撤销发送权并保留失败兜底；调用令牌绑定操作者与调用链，跨群/跨渠道发送被拒，回执与审计落库，结果不明记 unknown。
- SQLite 原子记账（消息、日聚合、回执、kv、定时任务、元数据、审计）；Satori 多连接重连、会话游标与重放去重；全局/群范围、Matcher 消费、接收顺序与复读打断。
- TUF 元数据校验与持久化防回退；本地仓库发布、锁版、维护窗口自动更新、跨主版/增权/不可逆模式确认；隔离 SSH 发布脚本只写 /bot-updates/acumen-v2/。
- 验签控制台资源包热替换；控制台四页（已安装/可获取/更新/恢复）与插件详情、配置表单、锁版/回退/卸载、帮助搜索；窄屏、深浅色、大字、44px 触控、减少动效与离线提示通过 CDP 检查。
- 迁移器：预览不写旧数据，停止协调、SQLite Backup API 一致快照、数据目录备份、配置原样导入校验后写入、幂等、校验与带写入保护的回退。
- 先修复 1.x 两处静默丢配置（legacy/）：保留未注册插件配置段；旧 channel 范围转换成功后才移除。
- 实测：宿主冷构建 74.96 s（旧 399.32 s）；echo 热改到正确回复中位 1.02 s（旧 28.47 s）；CSS/帮助零 Rust 编译生效；三插件全装约 23.5 MB。
- 完整迁移 28 个业务插件（新增 recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot、video_parse、song、oai、ambient）：chat 房间兼容旧 config.json 与历史、多供应商/环境变量密钥解析、oai 服务供搭话复用；B 站搜索、可选模型挑歌与导出音频；21 站链接路由、yt-dlp 取片与去重限额；人格窗口、判定搭话与点名直答；迁移器 28 项全部 migrated 且复制对应数据目录，管理面 ctl/logger/recorder/restart/meta_filter 由宿主接管、phone 由宿主 notify 覆盖。
- 业务补强：ai_news 日报/周报/月报、模型榜、价格榜、额度重置输出 M3E 文档卡片图并保留文字降级；GLES 工作台待出库拉取、PDF 原单等比合并与排序速查、上次重发/补打/筛选；repeater 全媒体指纹、延迟复读与打断取消；lurker 两步移出与签名资源专页；回执失败路径与重试、对账告警与恢复页；webshot 自动跳过视频站链接。
- 宿主能力：message_get/member_list/activity_query/text_corpus/notify/screenshot/schedule_once、sent 钩子、视频文件消息、服务调用与 http 请求超时上限 180 s、worker 默认上限随已装包自适应（packages×2 夹 16–128）避免多插件 LRU 换载。
- 验收：cargo test --locked --workspace、边界检查、页面尺寸 1/1、v2_e2e 58/58（含 SIGKILL 断电恢复演练与迁移数据复制）、v2_features 57/57、v2_plugins 243/243、ui_audit 19/19。明确降级与未验证项（真实 16 KiB 页设备、息屏功耗、真实平台风控/高并发、oai/ambient 高级能力子集、webshot 整页滚动）记录在 docs/v2/PROGRESS.md；生产 1.x 仍未切换，待按发布清单灰度。

## 1.167.0

**AI 资讯插件对齐 AIHOT 2.0 最新能力并重做推送机制：实时快报与精选速递跨线去重、接入五家额度重置提醒与价格榜，恢复六套内容主色并新增重置/价格两类 M3E 卡片。**

- **推送不再重复**：此前实时线与速递各记各的已送达，一周 123 条速递里 111 条是实时快报刚发过的同一批事件。现在两条线共享条目与事件指纹（按 id、标题摘要相似度），实时已送的事件速递不再重复；关闭实时快报的目标仍由速递承担补发。实时抓取失败加 1/2/4/8 分钟退避，网络抖动不再每分钟打一次请求和告警。
- **额度重置提醒**（AIHOT 2.0 的 Codex / Claude / Antigravity / Grok Bot / MiniMax `*-resets/recent`）：每 10 分钟带 ETag 轮询五家，接口只回几 KB、无变化 304；每条事件在新预告与确认落地各提醒一次，首次启动只记基线不补发旧闻，与实时快报共用目标开关、静默时段与免打扰。新增 `/ai重置 [供应商] [序号]` 手动查看最近 7 天与待生效事件，新增重置状态页与持久待发队列（失败保留、12 小时过期）。
- **模型 API 价格榜**：新增 `/ai价格榜 [综合|编程|科研|专业办公|知识问答]`（别名 `ai模型价格` 等），解析官方 `prices.md` 与分类价格页，展示折算每百万 Token 价格、输入/输出/缓存价、上下文与评分，缓存与模型榜共用 30 分钟 TTL；卡片右栏大号折算价，人民币统一两位小数对齐。
- **卡片设计系统**：补回此前丢失的速递/热点/日报/模型榜四套内容主色并新增额度重置（紫）与价格榜（森林绿）两套，全部通过 WCAG AA 对比度校验；新增重置事件卡与重置列表卡（状态胶囊、排期牌、官方消息时间线），重置与价格两张卡共用现有版式组件与出号提取链接。
- 指令注册、帮助中心、控制台字段标签、配置示例与状态页同步新开关 `resets_enabled` / `reset_check_minutes`；单测新增真实快照（Codex 重置、价格榜）、状态机、跨线去重、卡片结构等用例。

## 1.166.1

**校正 GLES 卡片漆色与杠 P 口径：物产/乔路铭普通三色共用编号、杠P 只跟高亮黑，宫廷米与各彩色仅雾灯。**

- 普通色 `BD7` 高亮黑、`E69` 酒红、`K48` 铂金棕三色在普通编号段与杠 P 编号段都按尾段标色；`杠P` 仅跟高亮黑 `BD7`，酒红与铂金棕不再误标杠 P。
- `K34` 宫廷米、`C49` 冰岛灰、`J16` 女王紫、`C34` 科技灰、`E62` 科技品红、`G79` 天青月白、`I66` 瓦当绿、`GC4` 碧霄蓝只在雾灯编号段生效；`3261`/`3264` 激情红，`3262`/`3263` 不标色也不标试装。
- 与远天速查架图、网页漆色、远天工作台 `MaterialColor` 同口径；GLES card 20 项测试通过（含 P 编号酒红/铂金棕不标杠 P）。

## 1.166.0

**帮助插件全面升级：总览改成紧凑目录卡片、详情改为手册式指令清单，新增全部指令索引与关键词搜索两张卡；头部统一品牌标记「环抱一粒光」，渲染链路补上同内容并发合并与按字节预算的缓存。**

- **总览卡减半且可扫读**：34 个插件改为一行一条（状态点 + 名称 + 配置键 + 一行短签），短签写进注册表 `tagline`；分区头带与控制台同源的 Material Symbols 图标、色调形状与一句说明；顶部是品牌头图与读数格。总览图高从 5301px 降到约 2607px，PNG 体积约减半，文字版与图读同一份短签。
- **新增指令索引与搜索卡片**：`/help 指令` 把 147 条指令按分区与插件压成一张等宽索引图（别名降级、占位符分色），替代原先多条分页文字；`/help <关键词>` 同时搜插件与指令，相关插件单独成组，命中的字在指令、别名与说明里标亮，全角、空格与大小写归一化后仍能标回原文。渲染失败时两种卡片都自动退回同内容分页文字。
- **详情卡与手册语言**：头图带状态胶囊与所属分区；指令改成一条一段的单栏排版，指令与别名同一行、说明占满版心，长指令不再挤成窄列；管理区块与下一步提示保留；四张帮助卡共用 `.hero`、`.guide`、`.dir`、`.docs`、`.index`、`.hits` 六组手册组件与同一套设计令牌。
- **渲染链路**：卡片头统一换成内联品牌标记「环抱一粒光」（与控制台同几何）；`web::capture` 增加同内容并发合并（single-flight），并修掉完成与登记之间的重复渲染窗口；成图缓存从 12 张扩到 32 张且加 48MB 字节预算，单张超预算不挤占缓存。新增短签、搜索标亮、卡片结构、并发合并等测试；`cargo test --locked --release` 506 项通过、10 项跳过。

## 1.165.0

**控制台插件页的指令清单更详细，帮助插件可按插件、全部索引或关键词查所有可用指令；GLES 的指令说明与当前行为对齐。**

- **控制台指令清单**：插件接口补上指令别名；每条指令把主指令、别名、详细说明分层显示，说明保留换行；5 条以上指令提供行内筛选（同时匹配指令、别名与说明），只切换显示不重建节点。GLES 页完整列出排序统计、排序打印全部范围（新 / 未打印 / 全部 / 补打 / 上次 / 状态 / 帮助）、排序状态、排序绑定与排序 ID，别名（排序合并 / 排序打包 / 排序认领）都能看见。
- **帮助插件查全部指令**：新增 `/help 指令`（别名 全部指令 / 所有指令 / 命令 / commands / all）列出所有插件的指令索引；`/help <关键词>` 会在全部插件的指令名、别名、说明与插件名里搜索（忽略全角、空格、大小写与标点），例如 `/help 排序打印` 直接列出相关用法；长结果自动按字节分页。总览与卡片提示同步更新。
- **GLES 登记表对齐**：修正旧的 `排序打印 [全部]` 描述，改为真实范围与行为；排序ID 的归属（频道信息插件应答）写清楚，帮助、网页与控制台读同一份注册表。

## 1.164.0

**修复 GLES 合并打印包不推送、手动「排序打印」取不出纸单的问题：单份纸单不再被误记为已合包，待出库口径补上拣配中与状态待补，已合包账本启动时按磁盘上的真实打印包自愈。**

- **自动合并恢复**：防抖窗口里只有一份待出库纸单时只跳过合并，不再把它记进已合包账本；原版纸单照常发，后面的新单仍会与它合成同一包。手动单份发送同样不记已合包。只有真正写入打印包的成员才记已合包。
- **账本自愈**：启动或重载时按磁盘上仍存在的打印包清单重建已合包账本，自动清掉历史「单份误记」与被清理旧包的残留；等待补发的包不算已合包。重启后还会主动补看一眼待出库，把停机期间攒下的单合成一包。
- **待出库口径**：尚未出库都算待出库，含拣配中（`picking`）与状态码暂时缺失（状态待补），只排除已完成、已成功、已发货和状态 2/3；正在拣配或状态中间态的看板不会在 15 秒防抖里从包里消失。
- **指令与诊断**：默认 `排序打印`（新）没有可合新单时，直接说明还有多少份未打印单已在旧包里或已打印，并提示改发「排序打印 未打印 / 上次 / 补打」；补齐待出库投影的调试日志（各过滤环节计数与样例单头）。
- **并发与边界**：合包与手动指令每次直接取最新工作台快照，不再依赖可能过期的 ETag 缓存；合并期间迎来新一波新单时不抢发旧包，收掉中间包并在新窗口一起重算；发送失败与清空窗口都按 wave 隔离，不覆盖新窗口。排序速查遇到老站点缺接口（404/405/501）或单张单明确排不出（400/409/422）时自动降级为只合原纸单并写日志，鉴权失败与网络抖动仍按原有退避重试。

## 1.163.0

- GLES 打印包默认在末尾附黑白 A4 排序速查。先出齐原单和副本，再按包内顺序为每张排序单附一份。配送标签保持一份。
- 新增「包尾附排序速查」开关。自动包和手动合包共用 `print_sort_guides`，关闭后只出原单。需远天排序台 16.0.0 或以上版本。
- 随附知微打印 3.8.0。现成包直接打印，本机重排可单独选速查，支持在设置里检查更新。

## 1.162.0

**修复旧版 WebView 打开「防撤回」「群统计」等插件页报 `groups.at is not a function` / `Object.hasOwn is not a function` 的问题，全部 34 个插件在缺少新 API 的浏览器里都能打开；控制台按 Material 3 Expressive 重做插件列表与详情页，搜索筛选不再重建 DOM，首屏密度与操作手感明显提升；知微与模块更新接入阿里云只读镜像，国内网络优先走镜像、失败自动回退 GitHub。**

- **旧 WebView 修复**：控制台内置代码去掉 `Array.prototype.at`、`Object.hasOwn`、`String.prototype.replaceAll`、`structuredClone` 与 `light-dark()` / `:has()` 等等依赖；给 `tokens.css`、`app.css` 补旧版回退，主题与分段选中态在旧 WebView 下仍可读。控制台所有 34 个插件详情页、筛选与「只看已改」在禁用这些 API 的 Chromium 中通过，320 / 360 / 1280 像素无横向溢出。原报错路径由浏览器生成配置表单时触发，与插件后端无关。
- **插件列表与详情**：插件首屏改为紧凑列表行与低干扰分组标题，390 像素宽时一屏可完整看见 5 行插件（原来 2 行）；分类筛选收进可展开按钮，状态分段与搜索保持常驻。筛选只切换已有行的 `hidden` 与计数，不替换节点，焦点、开关与按压动效不中断；搜索词按插件缓存归一化结果，同一组输入同步处理耗时约 0.28 毫秒（原约 1.57 毫秒）。搜索回车在唯一结果时直接进入、多个结果时聚焦第一项，方向键只在可见项间移动。
- **可访问性与文案**：顶栏改为「知弦 / 知言」式的应用标题，弹窗设置 `aria-modal` / `aria-labelledby` / `aria-describedby`，打开时聚焦取消、Tab 在取消与确认间循环、Esc 关闭并把焦点还给原来的控件；各区块使用二级标题并支持读屏焦点跟随。空状态、更新卡、重启卡与错误页补齐操作入口（插件出错页可返回列表）。
- **阿里云更新镜像**：`install.sh` 与程序内更新把 `https://120.26.241.127/bot-updates/acumen/` 放在源列表首位，仍用原有 Ed25519 公钥验证清单，再校验程序 SHA-256；校验失败或镜像不可达时按原顺序回退 GitHub 与内置加速站。清单地址由已验签的版本号推导，不再信任未签名的 `url` 字段；限制清单、压缩包与解压后程序大小，防止异常响应撑爆内存。
- **模块更新镜像与发布脚本**：新增 `scripts/mirror/` 发布工具与 Caddy 路由，把已发布的知微、知弦、知言资产镜像到阿里云并原子切换 `latest`；发布前用 GitHub Release digest 与清单 SHA-256 双重核对，模块镜像清单另用 RSA 私钥签名。发布工具只在确认 GitHub release 已发布且附件一致后才上传，拒绝 `latest` 回退。
- **测试**：新增浏览器回归 `tests/plugins_ui.py`（禁用新 API 打开防撤回、群统计与筛选）与 `tests/browser.py` 共用夹具；`tests/install.sh` 覆盖镜像清单、篡改清单、损坏包、降级与并发安装。Rust 测试 497 项通过、9 项按项目设置跳过；`smoke.py`、`welcome_review.py` 浏览器检查通过。

## 1.161.2

**网页截图去重状态文案的时长与「内」之间去掉多余空格，恢复为「10 分钟内」的自然写法。**

- 只调整控制台状态卡的一处文案，功能、配置与行为不变。

## 1.161.1

**修正控制台「网页截图 · 现在的情况」里去重窗口文案的空白，读起来更顺。**

- 「同一群友 10 分钟内」等时长与前后文之间补上空格，与界面其余数字说明的排版一致；功能与配置不变。

## 1.161.0

**网页截图按「会话 + 链接」去重：同一群友短时间内反复发同一网页只截一次，群友之间的短时转发合并，正在截图的链接不再重复排队；控制台补上去重状态卡与更顺手的回顶交互。**

- **同会话重复链接去重**：同一群友在 `dedup_window_seconds`（默认 600 秒）内重复发送同一链接不再截图；其他群友在同一会话里 30 秒内转发同一链接也合并，只保留一份成品；正在截图 / 发送中的同一链接直接跳过，不再占第二个浏览器页。只对自动截图生效，手动「截图 <链接>」指令与引用截图不受限制。记录只在真正发出后写入 `data/webshot/dedup.json`（最多 4096 条，过期自动清理），截图失败、验证页或发送失败都会释放名额，下一次仍可重试。`dedup_window_seconds = 0` 关闭去重，最大 7 天并带保存前校验。
- **链接归一同页**：去重键去掉 `#锚点` 与 `utm_*`、`share_source`、`spm`、`ts` 等常见分享 / 统计参数，其余查询参数排序；QQ / 微信分享出的同一篇文章参数不同也认作同一网页，`id`、`p` 等有意义的参数保留。
- **控制台与文档**：插件页新增「现在的情况」卡，实时显示当前去重窗口、窗口内已截链接数与本次启动跳过的重复次数；配置项归入「重复与手动」组并补齐中文名与说明；插件摘要去掉原始键名。长页面滚动一屏后右下角浮出「回到顶部」 tonal 圆钮，弹簧入场、尊重减少动态、点击后焦点回到页标题，手机落在底栏上方、宽屏落在右下角。新增 [网页截图](docs/webshot.md) 说明并同步 `config.example.toml`。
- **测试**：补充链接归一（锚点 / 统计参数 / 查询排序 / 保留业务参数）、同一人完整窗口 / 其他群友 30 秒合并 / 跨会话与跨链接隔离 / 关闭去重、配置上限校验等测试，`cargo test` 全部通过。

## 1.160.1

**手动「排序打印」默认范围收紧为「新」：只合尚未合包或已更新的待出库单，和自动增量包使用同一安全范围。**

- 1.160.0 默认 `未打印` 会把上一批已合包、但 App 尚未回写打印状态的待出库单也带回包；现在直接发 `排序打印` 默认等同于 `排序打印 新`，不会再重复合入已合包的单。
- 需要补打已合包但未打印的单发 `排序打印 未打印`；含已打印发 `排序打印 全部`；只补已打印待出库发 `排序打印 补打`；`上次` / `状态` / 类型收窄与帮助不变。同步更新帮助、状态提示、控制台说明与文档。

## 1.160.0

**自动合并打印包改为增量账本：上一批已打印但尚未出库的排序单不会再被下一波新单拉进新包重复打印；手动「排序打印」按场景细化范围与类型，地址区间排除项在卡片与网页同步呈现。**

- **自动包只合新单**：每条订阅维护已合包账本（出库单 id + 文件名 + `mtime/size` + 内容指纹，保留一周）。新单防抖归拢后只合尚未合包（或文件重新渲染成新版本）的待出库纸单；上一批已打印但还挂在待出库的排序单、以及 App 尚未回写的已打印单都不会再进入新包。单份不合并时也记版本（原版纸单照常单独发），避免之后被再次拉进合并包。建包期间新到的单用 `wave` 计数保留窗口，不会被误消费；发送失败重试时重新按未合包清单合成，旧包被更完整新包（同份数、全部成员同版本）覆盖且未打印、未固定时才收掉，增量包之间互不删除。升级时自动把现有打印包成员迁入账本，`packed_deliveries` 旧账一并迁移。
- **手动「排序打印」更精细**：`排序打印 [范围] [类型]`，范围支持 `未打印`（默认）、`新`（尚未合包或已更新）、`全部`（含已打印）、`补打`（已打印但未出库）、`上次`（重发最近一包不重新合并）、`状态`（只看待出库分布）；类型可加 `排序单` / `配送单`，范围与类型任意顺序，支持英文别名与 `帮助`；冲突、未知词给出明确用法提示。回执写清所用范围、份数、页数、大小与部位分布；范围内只有 1 份时直接发原纸单。
- **料车地址更直观**：配合远天排序台 13.0.0 的紧凑写法，`1-36、38-47` 这类被其他零件占掉中间的地址改为 `1-47（不含 37）`、`1-47 奇数（不含 37、42）`；新单速递卡片把排除项渲染成独立低干扰胶囊，数字与区间仍醒目，多个排除项与待核对说明不混淆；解析地址段时不再把括号里的顿号误当段分隔符。
- **控制台与文档**：GLES 面板与示例配置同步说明增量合并与手动范围；`docs/gles.md`、`docs/print.md` 更新打印包、账本与指令说明。补充范围解析、增量选单/版本变化/旧包保留/覆盖收旧、未发送窗口、卡片排除项渲染等测试，`cargo test` 全部通过。


## 1.159.0

**复读机跟读概率改成每次接力只判定一次：设成 0.7 真正约七成接力跟读，不再因同一句继续刷而越摇越接近必读；同时补上概率校验与消息热路径优化。**

- **概率不再复利放大**：同一句话第一次达到阈值时只判定一次——先按 `interrupt_probability` 决定是否打断，没打断再按 `probability` 决定是否跟读；命中、打断或放过都会锁定本轮结论，后续同一句继续刷不再重摇概率。冷却期间不消耗这次判定；隔五分钟以上再出现算新一轮接力。`interrupt_probability` 同步改为每次接力一次。
- **配置校验与兜底**：`probability` / `interrupt_probability` 必须是 0—1 的有限数，`check` 在保存前拒绝越界与 NaN/Inf；摇概率对异常值也安全回退。
- **消息热路径更轻**：去掉状态里保存却从不读取的消息副本，普通消息（不触发跟读时）不再克隆整段消息 JSON；指纹直接拼进一个字符串，超长文本边计数边提前退出；发送前观察与回执记账改为借用出站消息。
- **测试与文档**：新增按接力统计命中率（1500 次接力验证约 70%，旧逻辑会到约 97%）、未命中不重摇、新接力/冷却/过期接力、概率越界校验与指纹折叠测试；同步示例配置说明，`cargo test` 全部通过。

## 1.158.0

**修复 OAI 智能体把 `[silent]` 当正文发进群或排成图片的问题：统一控制记号清洗与动作收尾，长文与图片混发不再先刷字墙，长回复自动分页，多页并行出图。**

- **不再泄漏 `[silent]`**：房间、群聊搭话与动作层共用同一套最终输出清洗；大小写、全角括号、加粗/围栏、裸写 `Silent` 以及 `[focus:…]` 都按控制记号处理，整段只有控制行时静默不发送，正文与 `[silent]` 混在一起时只摘控制行。历史里也不会再把 `[silent]` 当模型回复重放。
- **动作工具收尾去重**：记录这一轮通过动作工具实际发出的文字；模型收尾写 `[silent]` 或把刚发过的话再写一遍时不再补发卡片/文本，历史记录实际发出的内容，下一轮上下文更准确。只是表态、戳一戳等无正文动作时，后续正文仍可正常发出。
- **长文与图片混发不刷屏**：`satori_action.send` 同一条消息里带图片、文件、@ 等元素时，长文字段落仍自动排成 Markdown 图，其余元素按原顺序发出并返回完整回执；短说明与图片仍保持同一条。
- **回复卡片自动分页**：长 Markdown 回复按顶层块分页（标题带页码，来源和工具轨迹只放末页），代码围栏、表格、列表不会被切断；多页并行截图缩短等待，主渲染失败时先退回长文卡再退回带页码文本。
- **提示词与文档**：同步说明长文混发排图、分页与 `[silent]` 不会发出的约定；补齐控制记号、混发分段、分页与收尾去重测试，`cargo test` 全部通过。

## 1.157.0

**视频解析跨消息按作品去重：小程序卡、b23 短链与 AV/BV 别名只发一条；短链与稿件信息缓存、DASH 音视频并行下载进一步提速。**

- **跨消息不重复出片**：同一条消息里不同链接形态（小程序卡落地地址、b23 短链、AV/BV、分 P 别名）先归一成 `bilibili:BV…:cid`（或平台作品键）再计数与去重，别名不再占用 `max_videos_per_message` 额度，重复链接也不会再取片。同一人十分钟内重复分享、不同人（包含群里其他机器人转发的同一作品链接）30 秒内转发、以及正在取片中的同一作品都只保留一份成品；B 站跳转只取落地地址，不再因主站页 403/412 误判短链失败。
- **取片链路提速**：b23 等短链落地地址与 B 站稿件信息（BV/CID/标题/时长）在短时间内缓存复用，减少重复跳转与接口请求；B 站 1080P DASH 的视频轨与音频轨并行下载并共享同一字节上限，整片等待时间压到较慢的一条；元数据解析与去重判定移到下载闸门之前，重复作品不再占着下载名额空等。
- **回归测试**：新增同一人重复/跨人合并窗口、旧取片记录兼容、短链缓存剥离分享参数、DASH 共享字节预算测试；同步更新文档与示例配置说明。`cargo test` 全部通过。

## 1.156.0

**B 站视频解析修复并全面补齐：小程序/短链、PCDN 分片、403 与长视频都能稳定出片，并支持免费番剧与 1080P DASH。**

- **不再漏掉小程序与无协议链接**：正文里 `b23.tv/BV…`、`www.bilibili.com/video/…` 这类没写 `https://` 的分享文本现在会补全协议并识别；`b23.tv/BV…`、`b23.tv/ep…` 直接归并到作品号，省掉一次跳转请求；卡片同时认 `json` / `lightapp` / `ark` / `xml`，并按字段名兜底扫描整段载荷里的视频链接。
- **修复 B 站分片 403**：视频客户端关闭 reqwest 的自动 Referer 改写，CDN 跨域 302 后仍保留 `https://www.bilibili.com`；同时允许 B 站 PCDN 分片的非标准端口（如 `:4483`），主用地址不再被公共地址检查误杀。下载单次超时放宽到总预算，长视频不会在 120 秒被截断。
- **覆盖普通用户能看的全部作品**：支持免费番剧单集 / 整季（`/bangumi/play/ep…`、`ss…`）与 `b23.tv/ep…`；识别并跳过付费、充电、大会员预览与 DRM；B 站 1080P（配置目标画质 80）走 DASH 视频 + 音频由 FFmpeg 无转码合流，失败自动退回 720P mp4；无 Cookie 时自动获取匿名指纹，降低风控。
- **时长与画质策略调整**：默认不再按 10 分钟截断长视频（`max_duration_seconds = 0`，生产配置同步），只按 `max_size_mb` 和发送端上传上限自动挑放得下的画质；720P 放不下时逐档下探到 480P / 360P / 240P。取片队列的并发名额现在真正持有到任务结束。
- **测试与文档**：补充无协议链接、卡片载荷、短链直接归并、番剧路由、DASH 选流/音轨降级、端口准入与 webshot 分流测试；同步 `config.example.toml` 与 `docs/video-parse.md`。`cargo test` 全部通过。

## 1.155.1

**跨轮上下文缓存做到 append-only：身份注记随历史原样重放，日期写进系统提示词，长会话输入几乎全部命中缓存。**

- **跨轮前缀连续**：用户消息的隐藏系统注记（`ChatMessage::note`）与公共历史说话人前缀一起保存并在下一轮原样放回；日期/所在地/语言写进系统提示词（一天只变一次），房间不再用插在 user 前的 `latest_reminder`；工具过程摘要全部保留，不再按最近几条丢弃而让旧前缀突然缺一段。工具循环与连续多轮请求的输入前缀都能逐字命中 DeepSeek 上下文缓存。
- **不再每轮预取现场快照**：去掉开轮前 2k 字快照与最多 8 秒等待，模型需要现场时用 `satori_context` / `satori_history` 现查；省下的未命中输入直接体现在账单上。
- **细节补齐**：控制台配置表单补上 `agent_default_thinking` 中文标签；单次对话总预算默认 300 → 600 秒、卡死阈值 180 → 240 秒（生产配置同步）；配置示例与 `docs/agent.md` 同步更新。`cargo test` 全部通过。

## 1.155.0

**智能对话能力与自由度大幅放开，思考强度默认拉满 deepseek-flash 并写入帮助与入口，Token 成本再降一个量级。**

- **智能体能力升级**：工具步数上限 24 → 64、单次上下文预算 6 万 → 12 万字符、单文件读取 12 万字符/4000 字一行、bash 输出 4.8 万字符/最长 1800 秒、单批工具 32 次/并行 8 路、一轮可看 12 张图、委派 12 次且可并行；保留 pi 风格的技能渐进披露、上下文压缩、交接摘要、多处宽容编辑与进程树清理，并把管家提示词从满篇禁令改成原则式短提示，把行动空间还给模型。
- **思考强度 max 与入口**：思考档位补齐 `xhigh` / `max` 与中文别名（拉满/最高/关），修复此前 `max` 被归一化丢弃的问题；`deepseek-flash` 默认思考强度直接拉满 `max`（`[oai] agent_default_thinking`），新增 `房间%思考 [档位]`（只改强度，不带档位看当前，`默认` 跟随默认）与 `房间%模型:max`；控制台「智能对话 → 管理」新增智能体房间区可逐间切换思考强度，oai 帮助图重构为 M3E 紧凑版并突出展示思考档位与改法。
- **Token 成本 90% 优化**：修复 `latest_reminder` 在工具循环第二步缺位导致的前缀缓存失效（每步请求前缀逐字一致，DeepSeek 上下文缓存整段命中）；无联网轮次也保留原生思考字段；压缩自动现场快照到 2k 字符；摘要、描述、身份归纳等辅助调用强制关闭隐藏推理；用量日志新增缓存命中率与估算花费，便于直接核对。
- **帮助图重做**：Material 3 Expressive 紧凑双列指令格、三列工具档、思考档位芯片（当前档高亮）、状态事实条；能意会的重复说明删掉，默认模型/思考/联网/供应商/媒体一屏扫清，三步上手仅在尚未接好时出现；长图高度约缩三成，字仍清晰可读。
- **测试**：新增思考别名与 flash 默认档、`%思考` 解析、无联网原生思考、工具循环前缀缓存连续性、帮助卡思考入口等测试；`cargo test` 全部通过。

## 1.154.0

**看板件配送单 A4 转换加固，同字节重取不再改写文件时间。**

- **A4 转换边界加固**：看板件配送单仍按 100×70 mm 原尺寸、矢量方式放到 A4 竖版不干胶 2×4 模板左上格（标签 283.46×198.43 pt，原点 13.64, 618.24），并校验四种旋转方向的落位。遇到显式 CropBox 时取与 MediaBox 的交集并裁剪，防止裁剪框外内容溢到相邻格位；移除遗留 TrimBox / BleedBox / ArtBox。标准 WMS 标签（MediaBox 199×284、Rotate 90）的输出字节与之前完全一致。
- **相同字节不再重写纸单**：站点摘要变化触发重取时，若 Yuantian 缓存返回的 PDF 字节与本地完全一致（例如配送编号补全后重新取件），不再原子覆盖文件，保留原 `mtime`；这是此前已打印纸单被 App 判回未打印的上游触发点。新增回归测试验证同字节不写盘、字节变化才覆盖。
- **读取 App 内容指纹**：共享打印状态新增可选 `sha256` 字段；插件判断待出库单是否已打印时，`mtime/size` 对不上但文件内容 SHA-256 与已确认版本一致仍按已打印处理，不再重复进打印包；内容真的变化仍照常重新入包。
- **测试**：补充 90/180/270/0° 落位、CropBox 裁剪、已是 A4 原样返回、真实样例逐字节一致、同字节不重写与同内容改时间仍已打印等测试；`cargo test` 通过。
- 版本号 1.154.0。

## 1.153.0

**打印包可以按组或按人关闭：指定的人不推送打印包，也不再为他合并 PDF。**

- **配置两处都直观**：`[[gles.subscriptions]]` 可写 `print_pack = false` 关闭整组；
  单个接收人写 `print_pack = false`（或 `true` 单独开启）覆盖本组默认值，缺省继续为 `true`，
  旧配置无需迁移。控制台「推给谁」的「收什么」新增「打印包」开关，成员卡可直接选择
  「跟随本组 / 推送打印包 / 不推送，也不合并」，组卡片同步显示当前状态。
- **关掉就不合并**：不推打印包的订阅不再触发自动合包（新单防抖、后台补发、待出库工作台
  查询与 PDF 合并全部跳过），并清掉旧的待合并状态；原版纸单附件与手动「排序打印」指令
  不受影响。全局 `print_pack` / `print_pack_push` 语义保持不变。
- 补充配置解析、成员覆盖、往返序列化、面板保存与待合并状态清理测试，同步示例配置与文档。

## 1.152.0

**看板件配送单在打印包里固定只排 1 份：打印份数再高也不重复出配送标签。**

- **逐份控制打印份数**：合并器新增 `merge_with_copies`，每份纸单可带自己的份数；打印包合并时
  排序单按 `print_copies` 重复，看板件配送单固定 1 份（识别 `delivery` 类型、文件名
  「看板件配送单」与旧版 `配送单-` 前缀，旧台账没有 kind 也不会漏判）。与 App 现场合并口径一致。
- **包名、指纹与提示同步**：内容指纹按每份实际排的份数计算；全是配送单的包不再在文件名里
  写 `×N`，混合包仍标 `×N` 并在日志、指令回执里说明「排序单每份 N 份，配送单固定 1 份」。
- 控制台「打印份数」说明、`config.example.toml` 与 GLES 文档同步注明配送单例外；新增合并器
  与打印包回归测试（混合包页数、全配送单包名、份数说明）。

## 1.151.0

**纸单与打印包恢复推送：站点短暂忙时自动等一等再取，单张配送单不可用不再卡住整包。**

- 站点 5.8.0 起看板件配送单缺失的配送编号与条码会由服务端就地补全，配送单 PDF 与打印包恢复投递；插件同时改进取件：遇到 429 / 502 / 503 / 504 读取 `Retry-After` 后等 1–5 秒重试一次，错误信息带上站点返回的具体原因，排查不再只剩一个状态码。
- 自动合并包容忍单张看板件配送单暂时不可用：先合并其余可用纸单并照常发出，记录跳过的配送单，60 秒后自动重建新包补齐；手动「排序打印」仍保持严格，缺纸单会明确报错。同一轮里已落盘排序单与配送单不会因为一个坏源整体重来。
- 插件启动或配置重载时清掉纸单与打印包遗留的长退避，升级/重启后立即重试卡住的待发 PDF 与打印包，不再继续等几小时。
- 新增自动包容错单元测试：单张配送单失败时排序单仍成功合入，严格模式保持失败；`cargo test` 全部通过。

## 1.150.0

**看板件配送单合进打印包一次后不再反复出现。**

- **配送单不再跟着每一包重复合入**：物产看板件配送单不是本仓扫描出库，站点「发货」状态可能晚一两个小时才更新；此前滚动合并包按「未发货」筛选，配送单会在这段时间里跟着每份新包反复出现。现在每条订阅记住已经合进过打印包的配送单 id（保留一周），合过一次后自动合并跳过，不再依赖站点发货状态；手动把配送单标回「未打印」或发送 `排序打印 全部` 时仍可重新合入。
- **打印包清单与去重逻辑同步**：自动包与手动 `排序打印` 共用同一份已合配送单账本；首次合并的配送单仍会随当次包正常打印并写回状态，纸单本身、微信单独附件与 App 列表都不受影响。
- **手机 App 配合**：知微打印的「全部打印」优先用现成打印包覆盖所有未打印排序单，额外滞留的配送单不再逼着 App 退回现场重合并；升级到 1.150.0 即可生效。

## 1.149.0

**新单速递的看板件配送单卡片去重：料号与名称各写一次，页眉不再重复名称，配送编号已含看板号时不再单列看板。**

- **物料行拆开料号与名称**：解析站点正文 `物料 6608181454SE9 左翼子板盖板｜112 EA` 时把名称从物料号里拆开，行内以完整料号加浅色名称只显示一次；不再把两者拼成一段加粗，也不再套用「末七位短码 + 完整料号」两层，零件号与名称都不再出现两遍。颜色与件别胶囊按干净的物料号正常推断。
- **页眉只留供应商**：配送单页眉的「物产 · 名称」在物料行已经列过同名物料时去掉名称；老站点正文没有名称时仍保留页眉名称，旧格式兼容。
- **配送编号与看板去重**：第二行里的「看板 RLN…」在配送编号本身已包含该看板前缀（`RLN…-001`）时省略，只留配送编号；两者不同时仍标出看板号。
- 数量、批次、原库位 → 目标库位、需求组、出单时间与状态口径不变；补充真实正文、旧格式与独立看板号回归测试，并同步文档。

## 1.148.0

**清理后的已打印纸单不再被自动合并包重新拉回；索引与共享状态的联动更省写盘。**

- **已清理纸单保持已打印事实**：手机 App 手动清理已打印纸单后，共享状态保留带 `deleted_at` 的墓碑；知微判断待出库单是否已打印时，文件缺失但状态仍是当前已打印版本（且索引没有更新版本）也算已打印，不再从站点重新下载、重新变成未打印或混进下一次自动打印包。知微自己按保留天数清理的纸单同样生效。
- **清理判定补防手动撤销**：自动清理纸单与打印包时同时排除 `manual_unprinted`，与手机 App 的读取口径一致。
- **索引写入去重**：同一份纸单事实或同一份打印包清单重复同步时（仅写入时刻不同）不再重写 `.zhimei-paper-index.json`，减少无谓闪存写入与 App 索引缓存失效；索引内容不变时保持原文件字节不动。
- **保留天数同步降频**：轮询不再每 10 秒读一遍索引检查 `pdf_keep_days`；配置变更立即写，平时最多每 6 小时核对一次，索引损坏或写失败也不会每轮刷警告。
- 补充已清理墓碑、重新渲染新版本、手动撤销打印与索引不变不重写的回归测试。

## 1.147.0

**修正 PWA 与桌面图标里的标记比例：普通图标收回约六成画布，maskable 与单色图标按自适应图标 72/108 可见区缩放，启动器裁切后不再贴边，并补齐安装清单细节。**

- **普通图标（SVG / 192 / 512 / Apple 180）**：标记缩放由 1.18 收到 1.0，占画布宽由约 70% 降到约 60%，四周留白更从容，小尺寸仍清楚。
- **maskable 与 monochrome**：标记缩放由 1.08 收到 0.70；启动器只露出居中的 72/108 自适应图标可见区，修正前标记占可见区宽约 97%、圆环与星芒几乎碰到裁切边，修正后约 63%，四周留出稳定呼吸空间。单色图标同步改为同一比例。
- **安装清单补齐**：新增 192×192 maskable 图标（与 512 两档同时提供），四个快捷方式各带上版本号的图标，声明 `prefer_related_applications: false`；所有图标 URL 版本参数随图稿哈希刷新。
- **防回归**：`scripts/make-icon.py` 生成后按渲染像素量测标记占宽、占高与最大半径并断言安全区范围，越界直接失败；补记每张产物与图标缓存版本。

## 1.146.0

**新单速递把料号与 EA 之间的空档还给料车地址：EA 紧贴料号成列，地址列宽增加近四成，长地址少折行、数字更醒目。**

- **三列宽度重新分配**：料号列按「短码 + 左右 + 漆色/件别」最宽行定宽，EA 紧跟其后成列，料车地址独享剩余宽度（样例卡由 184px 扩到 250px），列头与明细共用同一组列宽。
- **料车地址按段排**：每个「范围 + 奇偶」包成不可拆单元，换行只发生在段与段之间，奇偶说明不会与数字拆散；地址数字放大到 13px 并用主色浅底托高，段间顿号收紧，扫读更利落。
- **配送单数量列加宽**：右列由 72px 放到 84px，六位数量胶囊不再越过列宽，与表头「数量」居中对齐。
- 表头与行距略增留白，其余信息层级与对齐保持不变；补充地址分段单测并同步文档。

## 1.145.0

**新单速递料号改为主短号 + 完整料号两层显示：长料号一眼先看到末七位，完整编号在下方小字可核对。**

- **短料号做主识别**：长料号（如 `6608509493K34`）主行只显示与远天排序台一致的末七位短码 `9493K34`，完整料号 `6608509493K34` 以等宽小字放在下方；本来就短的料号（如 `9494J16`、`3262`）不再重复第二行。
- 主短号字号恢复到 title-small，左右、漆色胶囊与杠P/试装标记仍跟在短号同一行；料车地址与居中数量保持原列对齐，短号更抢眼、行内信息密度更高。
- 配送单物料同样套用短号 + 完整料号两层显示；补充短码提取与两层渲染单元测试，文档同步。


## 1.144.1

- **收紧 EA 数量胶囊**：数量块不再撑满整列，改为按内容自适应并保留统一最小宽度，数字居中更紧凑；行高与地址行对齐，数字更突出而不显臃肿。


## 1.144.0

**新单速递长图继续去冗余：时间、EA 单位、纸单提示与配送单重复信息各只出现一次，料车地址字号再放大。**

- **时间只出现一次**：看板行不再重复右上角的出单时刻，只保留看板号与方向；配送单明细下的「出单 …」与标题状态芯片重复时一并去掉，保留发货时间、批次、原库位 → 目标库位等额外事实。
- **EA 不在每行重复**：排序单列头已经写「EA」，明细只显示居中的数量数字；只有单位不全是 EA 时才退回「数量」列并逐行显示单位。数量列同步收窄，给左侧零件号与右侧地址让出空间。
- **料车地址再放大一档**：地址与数字字号提高到正文小号（15px）并按列宽重新平衡，数字胶囊更醒目；零件号与漆色胶囊略收紧，整行仍稳定保持单行不折行。
- **件别汇总并入摘要行**：摘要与「杠P / 试装」计数同排左右分列，省掉一整行；配送单标题不再重复首行物料号。
- **纸单提示收敛**：去掉每段重复的「原版纸单随附 N 份」与「打印看纸单」，只在页眉汇总纸单份数、页脚保留一句「随附纸单为准」；被截断的物料行数仍在段底单独提示。
- 补充时间/EA 单位/配送单重复信息/纸单提示的单元测试，文档同步。


## 1.143.0

**GLES 新单速递长图重排明细阅读：零件号在左、EA 居中、料车地址在右，地址数字突出显示，同一屏能读更多物料。**

- **三列一行读完一件物料**：新单速递的排序单明细改为「零件号｜EA｜料车地址」三列表格，零件号（含左右、漆色胶囊与杠P/试装标记）在左，数量在中间列居中显示，料车地址在右；不再把地址另起一行，同样高度能多放近一倍物料，零件号与料车地址左右对照一眼看清。
- **料车地址数字更醒目**：地址里的数字、区间与料位用等宽加粗加主色浅底胶囊突出，前导零、跳号与奇偶步长原样保留；「奇数 / 偶数」与顿号降到辅助字重，扫一眼先看到地址数字。列头一次说明「料车地址」，行内不再重复「地址」占宽度。
- **数量排版同步升级**：数量拆成数字与单位两档字重，居中托浅底胶囊；同序全部为 EA 时列头写「EA」，否则写「数量」。配送单保持「物料号｜数量」两列，同样居中成列。
- **上下文更顺**：车号独立成条提前到明细上方，值用等宽加粗；摘要行数字加粗，批次/原库位/目标库位/出单里的编号同样高亮；站点新增但卡片未识别的正文行不再因为已有物料而被丢掉；单序超 24 种或整批超 16 段时脚注明确提示，不再只显示第一条原因。
- 浅色、深色主题与 608px 版心同步调整；补充地址高亮与转义、数量拆分、原始行保留和 VIN 展示单元测试，文档同步。


## 1.142.0

**全量档 Agent 房间重新变强：聊天记录能查、能统计，实现端的所有 Satori 接口都能调。**

- **修好全量房间「查不了聊天记录」**：房间开轮时自动附一份现场快照（最近会话、触发者、群身份、管理权限与各项额度），不再因为没先调 `satori_context` 就两眼一抹黑；模型遇到聊天记录/发言统计问题却没调工具时，系统会明确提醒一次再让它查。`satori_history` 不再要求「至少给一个条件」——什么都不给就是最近一页；`total` 始终是符合条件的总条数，问「说了几次」直接看总数。
- **聊天记录双源合并**：本地记录库查不到、关键词零结果或显式 `source=kernel` 时，自动调实现端的整段历史索引（知弦 `internal/message_search` / `message_context`、知言 `internal/message.search` / `message.context`），按消息号去重合并、统一时区与文本形状；QQ 本地索引能覆盖本机保留期之外的旧消息。认人改走按日聚合表先取候选再回原始表（真实库上 0.49 s → 约 0.10 s），子集查询命中 `(guild_id, user_id, time)` 索引。
- **通用协议入口 `satori_api`**：新增一件工具，先用 `action=list`（可按 `keyword` 与 `read/write/manage` 过滤）或 `describe` 看实现端声明的全部标准方法、内部动作与扩展能力，再 `action=call` 原样转发参数；`action=fetch` 把 `internal:…` 资源或网页取回本轮工作目录。目录直接来自实现端 `internal/capabilities`（含别名、参数说明、读写分类），支持 `upload.create` multipart 上传、`internal/call` 幂等信封；读写分类决定额度与群管理授权，普通成员只能访问当前会话，号主可调全部接口；同时打通了知言（satori-wx）带点的 `internal/message.search` / `contact.search` 等扩展路由与标准方法协商。
- **`satori_action` 的扩展能力分支与 `satori_observe` 统一接入新目录**：`action=capability` 也能列标准方法；房间里的 `satori_observe` 不再只限搭话，按需查群资料、成员与名片卡；群资料工具在非 QQ 实现端不再被代码提前挡下。`satori_context` 增加紧凑的 `method_index`（只有接口名，按读写分组），既让模型知道实现端此刻提供什么，又不把两万字参数表塞进每轮上下文。
- **提示词与模型行为**：明确「有工具先用事实说话，禁止不看记录就说看不到」，补全 `satori_api` / `satori_history` 的用法；原生联网提示不再让模型误以为所有工具都不能调；自动快照放在消息尾部，不破坏系统提示词前缀缓存。群聊翻页缓存按请求条数自动加大，不再首次取 20 条后一直卡在 20 条。
- 补充单元测试：协议目录解析与分类（含微信带点路由）、聊天记录默认最近与精确统计、时间范围、双端历史回包归一与合并去重。

## 1.141.0

**GLES 推送统计卡片与新单速递长图接入远天排序台 5.3.1 的漆色与件别视觉体系：一眼看出漆色、杠P 与试装件。**

- **全量漆色胶囊**：料号按尾段校验四位基础号与三位色码，自动显示色点、颜色名、同系浅底与描边。覆盖雾灯 9493/9494 与试装件 6215/6216 的宫廷米、冰岛灰、女王紫、科技灰、科技品红、天青月白、瓦当绿、碧霄蓝，3261/3264 激情红，以及物产/乔路铭普通编号的 BD7 高亮黑、E69 酒红、K48 铂金棕和杠P 专用编号的 BD7 高亮黑；名称括号颜色与站点显式颜色字段可兜底，无关料号不误标，3262/3263 不标漆色也不标试装。
- **基础版 / 杠P / 试装件区分**：基础版为圆形漆点与实线胶囊；杠P 为方形漆点 + 中性方形「杠P」标记；试装件为菱形漆点 + 虚线胶囊 + 虚线「试装」标记。统计卡片组头/本批摘要与新单每个序段摘要给出「杠P N」「试装 N」计数。
- **兼容完整料号与旧站点**：收件箱正文行内料号无论是 `6608509493K34` 还是 `9493K34` 都按同一规则推断颜色与件别；站点未下发颜色字段或旧正文无映射时仍按原样显示，不改变解析口径与地址/车号/共板/配送单信息。
- 色值集中到 `res/cards/tokens.css` 的漆色令牌，卡片版式只引用令牌与 `color-mix`；浅色、深色与 608px 版心保持高密度、不横向溢出。补充映射、件别、回退与样例卡片/新单卡单元测试。

## 1.140.0

**合并打印包改为「当前所有待出库且未打印」的滚动合并包，并新增 `排序打印` 指令。**

- **先后到达的订单自动合进同一包**。不再按收件箱推送批次分别合包：新单到达后先等 `print_pack_delay` 秒（0–600，默认 15，控制台「站点与推送 → 纸单与打印」可调）归拢，再读取远天工作台当前生产日的待出库清单，把所有未打印的待出库纸单合成同一份 `知微打印包`。先来 4 张门下装饰板、随后再来 2 张后轮眉，也会落在同一份 PDF 里，只点一次「开始打印」。
- **已发过的包会自动升级替换**。如果上一包里还有未打印且仍待出库的纸单，下一波新单到达时会重新合成一份包含全部未打印待出库纸单的新包并发送；旧包在未打印、未被 App 预览固定时自动撤下文件与索引（已打印的保留作历史），手机 App 的「打印包」页只留最新的一包。
- **新指令 `排序打印`（别名 `排序合并` / `排序打包`）**：在微信发 `排序打印` 立刻把当前所有待出库且未打印的纸单合并成一份 PDF 发回当前会话；`排序打印 全部` 连 App 已核对打印的待出库单也一起合并。按会话订阅的供应商、部位、类型自动收窄，不受推送班次限制；只有 1 份时直接发原纸单，没有待出库单时给出明确提示。手机上点开文件只需再点一次「开始打印」。
- **更省请求与写盘**：工作台请求带 ETag，同一版快照走 304 且可复用；同一批纸单落盘时把认单事实合并成一次索引写盘；同一内容再次同步直接复用现成打印包，不重复合并；已落盘的纸单不再向站点重复取件。纸单合并仍保持矢量与份数设置，临时关闭 `print_pack` 也不影响手动指令使用。
- 配置、控制台、示例文件与文档同步补充 `print_pack_delay` 与 `排序打印` 说明；状态里兼容读取 App 手动标为「未打印」的纸单。

## 1.139.1

- **清理策略同步到手机 App**。GLES 在 `.zhimei-paper-index.json` 根上写可选字段 `pdf_keep_days`（与 `pdf_keep_days` 配置一致，0 表示不自动清理），知微打印 App 的清理设置据此显示真实保留天数。索引版本仍为 2，旧索引无需迁移；索引损坏或版本不认识时不覆盖原文件。

## 1.139.0

- **打印份数**。GLES 新增 `print_copies`（1–5，默认 1）：合并打印包时每份纸单的页连续排几遍。填 2 时一包里是左后、左后、右后、右后，现场按部位分好直接订，不必再自己拆。控制台「站点与推送 → 纸单与打印」里可选，`config.toml` 与示例同步。
- 份数写进包名（`知微打印包-…-8份×2-….pdf`）与内容指纹，改了份数就是另一个包，不会被旧出纸记录误认；包清单多记 `copies`，手机 App 在列表与详情里标明。
- 重复的份共用已复制的字体与图片对象，打印包不会成倍变大；800 页上限按含份数后的总页数算，超出时提示减少份数或分批打印。

## 1.138.2

- **GLES 新单速递**。标题下只显示本批单据的时间范围，去掉推送条件说明。推送时机与内容筛选保持不变。

## 1.138.1

- **GLES 预览跟随筛选**。切换班次或接收人后，清空旧结果并取消未完成的请求，避免复制上一份统计。
- **长图缩放保留阅读位置**。放大或缩小时复用原图，保留正在看的那一行，也可用键盘聚焦并滚动预览区。

## 1.138.0

- **GLES 空报告自动跳过**。按供应商、部位和单据类型筛选后，排序单与配送单都为零时，交班、周期和试发不出图、不发微信，也不占用报告间隔。手动查询仍有回复。请配合远天排序台 3.21.0 或更新版本使用。
- **配送单单独显示**。只有配送单时优先显示配送总数和待发货数。修正零单时班次构成误显示为 1 单的问题。
- **知微图标更新**。去掉左下角气泡尾，圆弧与星光留出间距。桌面、启动、顶栏与解锁页共用一套图形，四张安装图标合计从约 124 KB 缩至 68 KB。

## 1.137.0

- **连接状态实时显示**。管理面板区分 Satori 尚未连通、已连接但账号未就绪和已登录。握手超时会自动重连，重试保留事件恢复位置。
- **减少空闲写入**。AI 资讯与提醒在无变更时跳过整份状态的复制、序列化和写盘，保存失败会留待重试。
- **Termux 安装验签**。复用上次目录，核对签名、文件摘要和版本，升级后检查运行中的进程。替换后部署失败会尝试恢复原程序。
- 增加带鉴权的轻量健康接口。开机守护核对进程身份和后台联网权限，避免并发启动，尊重手动停机。

## 1.136.0

- **频道信息**：在 QQ、微信和其他 Satori 频道发送 `/频道ID` 核对当前会话。控制台可按平台、会话类型、备注、昵称或 ID 筛选，点按复制。
- **GLES 共享推送组**：同一组群聊与好友共用筛选、内容和样式，支持移动、拆组、单独暂停与单人试发。原接收人保持各自的投递记录。
- **白班和夜班**：可只收本班新单和交班摘要。限定班次时暂停跨班周期报告，不限班次时按原设置发送。
- 名册按账号去重，已加载的名单就地匹配。相同新单与报告在同轮连续投递时复用成图，省去无变化的重试标记写盘。
- 修复首次建组时的配置校验、单轮达到八单后可能延迟续发、全局选文字时单组图片缺少明细等问题。

## 1.135.0

- **插件页内导航**：长页面顶部可以直达配置和指令，目录可跳到专用面板、配置分组或默认值差异。回到群聊搭话调整模型和冷却时，无需先滚过搭话资料。
- **配置查找与阅读**：为智能对话、AI 资讯、群统计等补充中文名，保留配置键。大型表单按任务分组，搜索支持分组名、字段、说明与选项，可叠加「只看已改」。输入后按回车定位首项。
- **控制台与应用图标**：气泡和星光统一桌面、启动、顶栏与解锁页。总览直接显示真实读数，按用途区分插件图标，调整窄屏留白、键盘焦点和深浅色对比度。
- 修复宽屏从列表进入 GLES 时工作区未展开、插件状态筛选重复 ID 和开关切换后计数未同步的问题。
- 样式表在编译时合并，静态文件只在首次访问时计算内容指纹。插件配置说明和顺序改为一次读取，在取得配置读锁前完成。
- 打包时可用 LLVM 重排 ELF 字符串表，保留调试所需的函数符号，减少安装和下载体积。

## 1.134.0

**GLES 推送页重做成一块配置工作台：微信 ID 不用再猜，接收人、站点与推送节奏一屏读完。**

- **找接收人**：控制台的「推给谁」上方多了一条常驻入口，可按备注、昵称、群名或 wxid 搜微信通讯录；也能列出最近会话，或选一个已加入的群按昵称筛成员。搜索结果直接显示群 / 好友与完整 ID，点一下就加进接收人，不必再靠外部工具抄 wxid。
- **微信认领**：不想搜名字时，在控制台生成六位认领码，在目标群或好友里发 `/排序绑定 <码>`，会话 ID 就从微信里回到控制台；15 分钟内有效，同一条码只能认领一个会话。群里发 `/排序ID` 还能看当前会话 ID，引用一条消息再加发会连对方的 wxid 一起给出（群聊仅号主与管理员可查）。
- **页面重排**：状态带先说「运行中 / 几个接收人 / 站点 / 下一次交班」，接收人默认收起成一张身份卡，只留名字、ID、收什么与最近投递；点「设置」才铺供应商、部位、类型与形式。站点、节奏、卡片、纸单与高级收进五张折叠纸，每张先给一句结论。
- **预览不再挤在页尾**：卡片预览改成独立弹层，可切换口径与接收人筛选、放大看长图、复制文字；试发仍在接收人卡里，发前确认。
- **站点自检进面板**：打开面板时只读一次 `api/status`，状态带直接给采集在线 / 待机、数据确认时刻与滞后；站点不可达时只提示原因，不影响改配置。
- **保存修复**：旧版单目标 `target` 不再从配置里删键，而是留空串，避免 `ctl` 的默认形状校验报「缺少配置键」；控制台保存后不会再出现「改了半天存不进去」。
- **宽屏工作台**：桌面宽度下打开 GLES 时让出插件列表，接收人与设置并排；手机仍是一列，先接收人、后设置。
- **微信 @ 识别**：`at` 段同时认 `id` 与 `qq`，知言（微信）的 @ 不再被当成没点名。

## 1.133.1

- **整理后把 WAL 收回并加上限**：SQLite 的 VACUUM 会把整库写进 WAL，1.133.0 升级后曾留下一份与库同样大的 WAL 文件。现在 `VACUUM` 完成后显式 `wal_checkpoint(TRUNCATE)`，并给每条连接设 `journal_size_limit = 64 MiB`；平时的自动 checkpoint 不变。

## 1.133.0

**统计与记录读取路径重做：今日、本周、本月、今年与总范围不再扫原始消息；单人榜、单人走势、活跃人数与在线格子改读按日聚合。真实库上今日活跃 0.203 s → 0.0006 s（约 320×），今年消息数 0.096 s → 0.0015 s（约 65×），单人总走势 0.039 s → 0.00026 s（约 150×），在线十分钟 0.242 s → 0.0004 s（约 630×）。**

- **当天聚合就是到此刻的完整快照**：消息与聚合行同事务写入，`split_range` 不再把今天当残日；只有起点落在一天中间时才回原始表补首日。今日 / 本周 / 本月 / 今年 / 总全部读聚合表，近 7 天只补首日半天。逐段与原始表对过总数，口径不变。
- **单人榜与走势改读日聚合**：总字数、名次、按天/按月走势先读 `message_user_stats_daily`，首日残段再回原始表；聚合段与原始段按人再合并一次，首尾都说过的人不会被算成两个人。
- **活跃人数与在线格子**：单日活跃走日聚合（新增 `(stat_date, user_id)` 索引）；跨多日全体范围强制走时间索引。潜水/入群复核的「在线十分钟」改读新表 `message_slots`，消息入库时同事务记一格，260 万行全扫变一万多行。
- **启动自愈不再每次重扫**：`stats_meta` 记上次自愈时刻与聚合口径版本；24 小时内跳过，版本变化才全量重建。自愈的删除+重建放进一个写事务，重建期间的消息不会落进空窗。
- **去掉每条消息的分词副本**：`tokens` 列（126 MB）不再写入，词云出图时从 `content_rich` 现切（5 万条 272 ms，词云上限 2 万条约 110 ms）。升级时删列并 VACUUM，数据库 1,607 MB → 1,381 MB，同时把 `auto_vacuum` 切到 INCREMENTAL。
- **互动榜不再逐行查身份**：艾特/回复榜一次取回整批人的昵称与头像，不再每人两次原始表子查询。
- **删除「聊天气泡」插件**：它只把号主手发的文字换成气泡图，默认关闭，与其余能力无耦合；连同版式 CSS、配置项与帮助入口一起移除。
- **一次性升级代价**：删列 + VACUUM 约 33 s，首次全量聚合重建约 26 s；这次升级后的第一次启动会比平时多约 1 分钟，之后恢复秒级。细节、前后数据与复核 SQL 见 [统计与记录的读取路径](docs/performance.md)。

## 1.132.2

- **用量账本跨重启接回当天**：启动时读 `data/ambient/usage.json` 的同日账，`daily_budget_cny` 不会因为一次重启被清零；没有新调用时不再每分钟重复写盘。换日自动从零记。

## 1.132.1

- **复盘与学习的输出上限放宽**：复盘 600 → 800、学习 400 → 700 token。给输出封顶是防抽风，不是目标长度；画像/复盘项多的时候，太紧的封顶会让 JSON 截断后解析失败，白花一次调用。

## 1.132.0

**搭话判定改为「先写一句理由再打分」：不再为每次判定生成几百个隐藏推理 token，单次成本降七成，叠加会话缓存后降八到九成，延迟从数秒降到一秒以内。**

- **快判**：判定仍用同一份 rubric 与人格画像，但输出先写一句 40 字内的 reason、再给分；请求带 `reasoning_effort: none`。真实 36 条群聊上，旧判定输出 1856 token（推理 1809），快判输出 49 token（推理 0），一次约 ¥0.0086 → ¥0.0013；同一会话第二眼起约 ¥0.0006。
- **判定会话只追加**：每个群留住已经给模型看过的记录，下一眼只追加新消息；时间、身份、状态挪到记录之后，「最后 N 条是新看到的」记号也放在末尾。同一会话连续五眼的未命中输入稳定在 300–360 token，旧判定是 1100+。
- **边界复核**：快判落在门槛上下 4 分以内、说 `urgent`、有人认真求助却没过线、或有人直接喊名字时，再让旧判定带隐藏推理复核；893 个真实窗口里触发不到 3%。
- **复盘与学习不再思考**：复盘间隔 25 → 60 分钟、最少新消息 24 → 40；两处都改 `reasoning_effort: none`。
- **发言提示词顺序修正**：记录在前、现场在后；顺带修好一处格式化参数错位——`scene.brief()` 原来被填进了「最近的{}记录」的空位，群聊类型被填进了记录正文的位置。重叠窗口的前缀现在能命中缓存，模型也先读现场再读交代。
- **用量账本**：判定/复盘/学习/发言逐次记录 input/cached/output/reasoning，按 DeepSeek Flash 公开价估算，落盘 `data/ambient/usage.json`，每 20 次打一行日账；新增 `daily_budget_cny` 预算兜底。
- 关快判用 `gate_fast = false`；边界不放心把 `gate_deep_margin` 调大。细节与验证命令见 `docs/ambient-cost.md`。

## 1.131.1

- **老站点的周期报告有退路**：站点没有确认 `previous` 时，07:06 的周期报告改用 `上周期` 取同一份统计，不再每分钟重试到窗口结束；交班仍以收件箱文字兜底。远天 3.12 的正常路径不变。

## 1.131.0

**交班与周期各归各位：07:00 夜班、19:00 白班、07:06 上一完整周期；19 点不再发还没结束的“周期”。**

- **07:00 不再发 0 单白班卡**：站点 3.12 的 handoff 带 `view=夜班` 与 `previous=true`，机器人按上一生产日取夜班（19:00–次日 07:00）；老站点没有这两个字段时回退到 `上周期`，不会把新周期当成夜班。
- **19:06 的周期报告直接跳过**：生产日 07:00 换日，19 点才过半天，`view=周期` 与白班交班是同一组数字。`period_times` 默认只留 `07:06`，且只接受 07:00–12:00 的槽位；手改配置里留着 19:06 也不会再发。
- **07:06 改为上一完整周期**：请求 `view=周期&previous=1`，卡片标题仍是「周期」，数字是刚结束的 07:00–07:00；站点没有确认 `previous` 时宁可重试/退回交班文字，不把 0 单冒充周期。
- **handoff 更稳**：站点把交班正文冻结在边界时刻，窗口从 5 分钟延长到 30 分钟；窗口内 ETag 不随心跳抖动，机器人晚启动、重启或一次投递失败都能补上，仍保留首次绑定不补历史。
- **新单补起止车号**：站点 3.12 的收件箱带 `vin_start/vin_end/vin_missing/vin_segments`，正文也加「车号 …」；新单卡优先原样显示，老站点没有正文行时用结构化字段兜底。VIN 后补到会随指纹补推一次，纸单与打印包不受影响。
- **文档与控制台同步**：周期报告只发已结束的周期，07:00 夜班、19:00 白班；面板不再显示“默认 07:06 / 19:06”的旧口径。

## 1.130.1

- **打印包清单不被二次入队清零**：同一批任务再次入队时保留已经量好的成员
  `mtime/size`，避免清单被写成 0 后 App 把整包误判成「源文件已更新」。
- **读成员时校验原子替换**：读完再 stat，大小对不上就下一轮重试；文件在读写之间
  被新版本原子覆盖时，不会把新内容配上旧 mtime 写进清单。

## 1.130.0

**同一批纸单自动合成一份打印包：华为预览只点一次「开始打印」，App 里整批核对出纸。**

- **打印包**：一批新单的纸单全部落盘后，知微按出单顺序把它们合成
  `Download/知微纸单/打印包/知微打印包-<时间>-<份数>-<指纹>.pdf`。只做页面搬运，
  `MediaBox/CropBox/Rotate`、Resources、Contents、透明组、字体与图片原样保留；
  共享字体/图片只复制一次，文字和条码仍是矢量，不栅格化、不重画。
- **纯 Rust、零额外依赖**：新增 `plugins/gles/merge.rs`，用现有的 `lopdf` 读页面树、
  递归复制页面引用并用 memo 共享对象；加密、损坏、超过 800 页或总量超过 64 MB
  直接放弃这一包并保留原版，写完再用独立解析器复核页数，不悄悄丢页。
- **清单进索引**：`.zhimei-paper-index.json` 升到版本 2（仍读得懂 1），新增 `packs`：
  包路径、出单时间、页数与每个成员的 `name/path/mtime/size`。App 按清单把整批写为
  已打印；成员后来重新渲染时，App 标「含旧版」，只记仍与包内一致的版本。
- **两个开关**：`print_pack`（默认开）控制是否生成打印包；`print_pack_push`（默认开）
  控制生成后是否也发到微信。控制台「推送设置」里可直接开关，并显示每个接收人还有
  几个打印包在等纸单。
- **等齐再合，永不死等**：只收「同一批新单」里的纸单；某份一直取不到时最多等 15 分钟，
  之后用已落盘的部分生成，少于两份则放弃。微信暂时拒收时文件已经落盘，包仍能先合出来，
  不必等微信恢复。
- **命名可核对**：包名带这一批最早出单时间、份数与内容指纹（文件名 + `digest` + 出库单 id）。
  同一批事实重推时名字不变；内容变了就是新包，不会被上一包的 `cv81.db` 出纸记录误认。
- **清理协同**：包文件与索引一起保留；包内每一份都已核对出纸且文件超过 `pdf_keep_days`
  才删包并移除清单。App 正在预览的包用共享状态文件 `packs[].pinned_until` 挡住。
- **App 1.4.0**：新增「打印包」页与顶部横幅；打印包正好覆盖全部未打印纸单时，首页
  「全部打印」直接打开这个包；部分成员已单独打印时可「只打剩余」；从微信直接打印同一份
  包，返回 App 后也能按同名 `cv81.db` 记录补记整批。
- **修一处旧漏推**：微信发送器没连上时，发送前写下的 `seen` 现在会退回，下一轮重新选这批
  单；此前会被当成已推而永远不再发，纸单与打印包也跟着缺席。

## 1.129.2

- **筛选订阅不再被全量文字兜底**：交了供应商 / 部位筛选的接收人，站点摘要取不到时宁可重试，也不把收件箱里的全量文字发过去；没筛选的订阅仍照旧用收件箱文字兜底。

## 1.129.1

- **纸单份数按实际份数计**：新单速递卡的「N 份纸单」与每条单的「原版纸单随附 N 份」现在按站点给出的 `pdfs[]` 数量算；共板一单带两张纸单时写 2 份，不再按事件算成 1 份。

## 1.129.0

**GLES 推送从「一串长文字」变成可配置的图文投递：新单一整张速递长图，交班与周期各一张
统计卡，可按接收人挑供应商、部位、类型与内容。** 微信单条文本有 4000 字节上限，长统计
以前会在最需要的时候发不出去；现在图优先、文字兜底，图发不出去才退回按字节分页的合并转发。

- **新单速递长图**：一批新单排成一张图，一段一序，首行是序 / 供应商 / 部位，下面看板、
  出单时间、物料行与地址；配送单单独用警示色区分。地址与明细原样来自站点正文，解析不了
  的行原样排成等宽块，不猜、不重算。图失败自动退回文字。
- **交班与周期都出图**：07:00 / 19:00 交班仍以站点 `handoff` 为准，但改成发统计卡；
  新增 `period_report_enabled` 与 `period_times`（默认 `07:06` / `19:06`），错开交班 6 分钟，
  同一订阅两条报告至少隔 `report_gap_minutes` 分钟。同一槽只发一次，失败一分钟后再试，
  30 分钟内有效；重启不会重复发。
- **统计卡重做**：四个读数格（单 / 序 / 看板 / 物料），事实清单补齐需求量、需求位、
  SOG/SOO、共板、配送待发与平均每序；供应商占比与白夜班构成各一条细条。物料行按单量
  排组，周期快照 26 组 60 行能一张画完，上限放到 48 组 / 170 行，超出才写「另有 N 种」。
- **按人配置**：`[[gles.subscriptions]]` 新增 `period_report`、`format`、`theme`；
  `suppliers` / `parts` / `kinds` 都可多选，三项之间是「且」，留空不限。同一个目标写了
  多条会自动合并，不会收到两遍。`push_format` / `report_format` 可选 `image` / `text` / `both`。
- **控制台专用面板**：插件页新增「推送设置」——站点与报告在上半页，一个接收人一张纸在下半页；
  供应商 / 部位是芯片列表，收什么内容是分段按钮，带「全开」、预览卡片与试发。通用表单不再
  把订阅画成一段 JSON。设置整份一次保存，仍走 `ctl` 的校验与原子落盘。
- **修掉配置被悄悄抹掉**：`migrate_gles` 以前每次启动只保留一张白名单里的键，把
  `subscriptions`、`summary_*`、`command_scope`、`pdf_keep_days` 全删掉再补默认值——
  用户配好的推送目标与筛选条件重启就没了，控制台也看不到。现在只清旧采集器的键，
  其余一律保留。
- **长文字不再撞上限**：交班 / 周期文字按 UTF-8 字节切页，多页包成合并转发；新单文字同理。
  图片与文字的回执都按「只有明确没送到才重试」处理，图已送达不再补文字。

## 1.128.0

**纸单文件名换成现场能直接认的名字，并给打印 App 一份只读认单索引。** 站点早就在
`pdfs[].name` 里给好 `美辰-雾灯-第12序-看板RLN…-出库单PDO….pdf`，插件此前只取 `id`
与出库单号，把它丢成了 `出库单-RLN…-20261210.pdf`。现在原样沿用站点名：网页导出、
微信附件、华为打印记录与 App 看到的是同一个身份。

- **文件名带全身份**：供应商、部位、第几序、看板与出库单都在名字里；配送单保留
  `物产-看板件配送单-物料-看板`。老站点没有 `name` 时用事件的结构化字段按同一套规则
  在本地拼出来，不退化成只有看板号。单号里的斜杠、空白与引号仍折成 `-`，按 UTF-8
  字节留余量，超长时保头保尾，不切坏中文。
- **只读索引**：文件原子落盘后写 `Download/知微纸单/.zhimei-paper-index.json`，按文件名
  收录供应商、部位、序、看板、出库单、方向、出单时间与站点正文里的一句话摘要。App 只读；
  索引写不进去只记日志，不影响 PDF、微信与打印。清理已打印纸单时顺手删掉失效条目。
- **升级不重复**：同一事件已经用旧文件名落过盘时，不再复制一份新名字；同一内容的摘要
  变化只更新索引，不重发微信。同一事件多份纸单撞名时才加 `-2`、`-3`，正常的单份没有尾巴。
- **配套知微打印 1.2.0**：列表按真实出单时间排，显示序/供应商/部位/看板/摘要，勾选后
  给 1、2、3 的打印序号；详情有第一页预览、页数与可复制的看板/出库单号。

## 1.127.0

**纸单从「微信附件」变成一条可核对的打印链路。** 站点渲染的 PDF 先原子落到手机
`Download/知微纸单/YYYY-MM/`，微信和打印 App 共用这一份；文件名改用现场熟悉的**看板号**
（如 `出库单-RLN261210654443-20261210.pdf`），同一单重推覆盖同一路径，不再产生副本。
看板件配送单仍是 100×70 mm 横版标签，落盘前自动转成 A4 竖版：保持 100×70 原尺寸，
放到 2×4 不干胶贴纸的左上格（不放大、不居中，条码保持矢量），直接走华为 A4 打印。

- **一份文件、两条用途**：同目录临时文件 + fsync + rename，App 永远读不到半截 PDF；
  发微信直接读这份文件，不再在内存里另存缓存。多个订阅、重启、微信拒收后的重试都复用
  同一份；指纹没变不重写、不重发。
- **接进去重账本**：`wechat.json` 的订阅状态新增 `files`（文件名、路径、mtime、大小、
  指纹、发出时刻），待发项带路径与指纹；`digest` 变化才覆盖并重发，旧站点没有看板号时
  退回出库单号或 PDF id。
- **安全清理**：新增 `pdf_keep_days`（默认 14，0 = 不自动清理）。只删 App 已在共享状态
  `.zhimei-print-state.json` 里确认出纸、文件 mtime/size 对得上、且不在打印预览中的；
  未打印、状态对不上、刚打印不到一小时的都保留。
- **配套「知微打印」App**（Android 8+，独立安装）：打开扫描目录，未打印/已打印分组，
  多选逐份拉起华为 `PrinterLauncherActivity` 的 `content://` A4 PDF；返回后只读
  `cv81.db` 的 `PRINT_RECORD_FILE_ENTITY(NAME, TIME)` 核对，确认才自动弹下一份；对不上
  就停住并保持未打印。没有后台服务、FileObserver 或网络权限。支持多选后一键「标记已打印」，
  单份也可在行尾「⋯」里手动改状态。
- 设计按 M3 Expressive、Apple HIG 与 WCAG 2.2 AA 收口：大标题、tonal surface、48dp 触控区、
  状态文字+图标、完整朗读文本、字体缩放与减少动画。
- App 源码与发布独立到 [araea/zhimei-print](https://github.com/araea/zhimei-print)；知微发布脚本
  从同级 `../zhimei-print` 构建并附带 APK。

## 1.126.0

**新单提醒按「现场一眼扫完」重排，并让排版变化不再触发重推。** 站点 3.5.0 把微信正文改成三层：`第 N 序｜供应商 · 部位`、`看板 · 方向 · 出单时间`、空行后的总量与逐件地址；**不再提示出库单号**，料车地址连续段写成 `1-4`、奇偶步长写成 `1-47 奇数`，同一库位提到概览。插件不重算，只负责把站点给的正文送达。

- **正文格式版本 `rev`**：站点只改排版时递增 `rev`，插件遇到旧记录版本不同会静默接管新指纹，不把 24 小时内的旧单重推一遍；同一版本里补地址、加物料仍按指纹变化补推。`digest` 现在由结构化事实生成，改标点、换行、字体、出库单号都不再影响投递判断。
- **重试仍然精确**：被微信明确拒收时恢复旧指纹与 `rev`，下一轮绕过 ETag 重取；回执不明确仍不冒险重发。纸单待发现账本、分片、手机通知与定向订阅逻辑不变。
- **正文更短**：一张雾灯板的完整正文平均少约四成字节，微信分片更少；开着纸单时的短版只留认单字段，地址与明细继续交给随附纸单。
- 与远天排序台 3.5.0 配套。旧站点没有 `rev` 时按 0 处理，行为与 1.125.4 一致。

## 1.125.4

- **账本不再每 10 秒空写**：收件箱 304 时，批次选择只在真的有新单或真的清掉过期记录时才落盘；之前即使没有任何事件也会把每个订阅的 `seen`/`waiting` 重写一遍。纸单观察与补账也只在变化时写。手机闪存与状态文件写入量随订阅数下降。

## 1.125.3

- **空统计也给一句话**：站点返回了空正文时不再一个字节都不发，直接提示发「排序状态」看采集与入口。
- **收紧告警**：纸单缓存类型、锁中毒回退与格式串按项目 lint 收口；行为不变。

## 1.125.2

- **修掉订阅表写不进去**：空数组默认值原本会写成 `subscriptions = []`，与用户后来加的 `[[gles.subscriptions]]` 是同一个 TOML 键，解析直接报重复键。现在空数组不再落盘，启动时也会清掉旧版自动补进去的空数组；已有订阅与投递记录不受影响。

## 1.125.1

- **轮询不再白写闪存**：收件箱 304 时只有纸单观察与一次性补账真的改变了状态才落盘；多条订阅共用同一次取件，没有新单时不再每 10 秒重写每个账本。
- **拒收才重试**：班报被微信明确拒收时也置重试标记，下一轮绕过 ETag 重新取正文；回执不明确仍按已发出处理，不冒险重发。
- **类型校验**：`kinds` 只接受 `board` / `delivery` 及其中文别名，写错时保存前就报错，不会静默收不到推送。
- **全角与 @ 指令有测试**：`！排序统计`、引用回复自带的「@昵称 」与「排序统计表」的整词边界都有覆盖。

## 1.125.0

- **修掉 `!排序统计` 没反应**：默认 `command_scope = "any"`，任意微信会话都能查，不再只在唯一推送会话里响应；中文输入法打出的全角 `！排序统计` 与引用回复自带的「@昵称 」也认。站点取数失败会直接回一条带原因的提示，并指向新的 `排序状态`；不会再「站点明明有内容、群里却一个字都没有」。
- **定向推送**：`[[gles.subscriptions]]` 一条订阅一个会话，`suppliers`、`parts`、`kinds` 可以分别多选或单选，三项之间是「且」，留空不限。站点在收件箱事件里给出 `supplier`、`suppliers`、`part`、`seq`、`board`、`outbound`、`direction`、`kind`，机器人只按结构化字段挑收件人，不解析中文正文。旧版 `target` 自动折成一条不过滤订阅，升级不丢投递记录；筛选变化视为新订阅，从建立时刻开始。多条订阅共用一次收件箱取件，纸单内存缓存十分钟，同一张单不会向站点取两遍。
- **`排序状态`**：只读站点 `api/status`，给出采集在线/待机、数据确认时刻与滞后、来源（网关/仓库内网/现场接力）、接力最后心跳与设备、入口待机与重试秒数、发件箱积压；站点不可达时给出失败原因。
- **收件箱条件请求**：`api/inbox` 的 `ETag` 对事件、待齐看板与交班摘要做验证，心跳推进采集时刻时仍回 304 并带 `X-Through`/`X-Source`；站点按采集版本缓存渲染结果。每 10 秒轮询不再重复取 24 小时正文。
- **筛选统计**：`排序统计` 按当前会话的订阅调用 `api/summary?supplier=…&part=…`，标题与卡片副题写明筛选范围；交班摘要同样按订阅收窄。
- 与远天排序台 3.3.0 配套。

## 1.124.0

- **开着纸单推送时，新单文本只说单**：插件向站点取 `GET api/inbox?brief=1`，正文只剩序、供应商、部位、出单时间、看板、出库单、方向，加一句「N 种零件｜件数 · N 个料车地址 · 目的库位」；逐件料车地址、批次与库位都在随后补发的 WMS 纸单里。之前一张板的地址铺满一屏，群里回头找单要划很久；现在不点开纸单也能认出是哪张单、什么时候出的。配送单只留编号、物料与数量。关掉 `pdf_attachments` 仍取完整正文；事件没有可渲染纸单时站点也给完整正文，地址不会两头都没有。站点按完整正文算指纹，开关纸单不会把 24 小时内的单重推一遍。
- 与远天排序台 2.13.0 配套。

## 1.123.0

- **「明细待齐：还不能确定料车地址」不再出现**：没有明细的看板给不出料车地址（WMS `pxh`），发出去排不了序，还得等明细补齐再补一条完整版——同一张单在群里出现两次。现在站点只把明细到齐的看板放进事件，缺明细的放进 `pending`，插件最多拿它提前在手机通知栏响一声（`phone_notifications`），群里一个字都不发；地址到齐后整单只推一次。
- **按看板推，不按序重念**：事件从「一序一段」改成「一张看板一段」。序会在一整个班里陆续追加看板，按序重发会把前面那几张连着重念；现在每段就是一组确定的料车地址，首行「第 N 序｜供应商 · 部位 · 出单时间 · 料车地址」，共板写「同板另含」。
- **按正文指纹去重**：站点的 `digest` 是这一版正文的指纹，`seen` 记「事件键 → 推过的指纹」。键没见过就推，指纹变了才再推（同一张看板补地址、加物料），指纹一样就跳过；老站点的旧状态（`[创建时间, 是否送达]`）照原样读进来当「已推过」，升级不会把 24 小时内的单重发一遍。
- **`排序统计` 出卡片图**：新增 `[gles] summary_image`（默认开）、`summary_theme`（`auto` 跟随北京时间）、`summary_scale`（默认 2.5）。图上页眉是站点与出图时刻，标题旁是口径，三个读数格给单数/序数/看板数，两列事实清单给件数、物料、需求位、SOG/SOO、共板、配送待发、白夜班单数，下面按部位分组的逐物料行（物料号、左右、数量、单数、压缩序、库位、看板号后段），待核用警示色标出；配色跟远天排序台同源（石墨中性表面 + 冷灰蓝强调，`scheme-sort`）。图只画 8 组 34 行，超出在页脚说明「另有 N 种」；`排序统计 全文` 仍发分页文字，出图失败也自动退回文字。
- 与远天排序台 2.12.0 配套；站点未升级时 `digest`/`card` 缺省，按旧行为推送与发文字。

## 1.122.1

- 长文本分页优先落在分组之间的空行，其次换行，最后才退到空白；不会再从一行中间的看板号处断开，页码与续页顺序不变。

## 1.122.0

- **修掉 `排序统计` 发不出去**：微信实现端按 UTF-8 **字节**限制单条文本（4000 字节），旧逻辑按 2800 **字符**切，中文一页实际约 8400 字节，站点明明返回了内容，微信却以 `content_too_long` 拒收，看起来就是「指令没反应」。现在指令回复、长文本与排序单推送都按字节预算分片，优先在换行处断开，多页回复页首标「（1/3）」。
- **排序统计换成分层摘要**：首屏先给单数、序数、需求量、需求位、物料种数、看板张数、SOG/SOO、供应商、配送待发与快照时间；物料按名称成组，组头汇总种数、去重单数与合计需求量，行内只留物料号、数量、单数、压缩序与看板后段，阅读路径从「一眼看总量」到「按物料找板」。
- **细节收紧**：连续序压成 `2-6`、跳号保留 `2/4/6`；看板号公共前缀在首屏说明，行内只列后几位；周期与上周期补白班/夜班单数；只有真的缺明细、缺数量、缺看板或方向待核时才出现 `⚠`，零单不再刷一屏「0」。
- 与远天排序台 2.11.0 配套。

## 1.121.0

- **GLES 推送看板件配送单**：远天站点的配送单事件以「看板件配送单｜物产 · 需发货」成段，插件按普通文本投递，并继续用 `pdfs[]` 补发 WMS「配送看板」纸单。配送单不要求出库扫描，不参与待出库筛选；已发货的单站点不再推送。
- 手机通知栏把配送单归为「物产 · 配送单」；分片末条按内容标「共 n 序」「共 n 张配送单」或「共 n 段」，不再把配送单误写成序。
- 与远天排序台 2.10.0 配套；旧站点没有配送单事件时行为不变。

## 1.120.0

- **纸单一张都不会缺**：PDF 队列改成「文本推给谁，纸单就跟到谁」的持久账本。文本落地时就把这张单记进 `want`，纸单晚出现在收件箱里也照样补；发不出去的纸单**不再 24 小时过期**，也不再因为站点 4xx 直接放弃，只按 30 秒 → 1 分 → 3 分 → 10 分 → 20 分 → 1 小时 → 6 小时退避重试，直到发出去为止。站点保留 62 个生产日、按出库单 id 就能取件，所以隔天、隔周补都能取到。
- **补发不再堵推送**：取纸单改到独立后台任务，同一时刻只跑一个，一批 4 份；有积压时连着跑，没进展就停。以前 `drain_pdfs` 在定时任务里逐份等，最慢能把下一条新单文本压 4 分钟以上。
- **配置修正**：`pdf_attachments` 补进配置迁移白名单——此前写在 `config.toml` 里的这项会被静默丢掉，关不掉也改不了。
- 修掉「收件箱只看 6 小时」和「待发纸单 24 小时过期」两处会真丢纸单的裁剪；`pdf_done` 去重记录延长到 7 天，避免同一张纸单重复发。
- **升级自动补账**：从 1.119.0 升上来且附件本来是开着的，会把最近一天推送过的单重新过一遍，旧逻辑丢掉的纸单当轮补发；已发过的由去重记录挡掉，不会重复。

## 1.119.0

- **新单同时收到 WMS 原版纸单 PDF**：新增 `[gles] pdf_attachments`（默认开）。文本推送落地后，GLES 插件按站点收件箱给出的出库单逐份取回渲染好的纸单，作为微信文件消息补发；文件名形如 `美辰-雾灯-第3序-看板RLN…-出库单PDO….pdf`，共板的两份按各自供应商与出库单区分。站点只读模板渲染，不调用打印日志回调，不检查也不改变打印状态，所以出单即可取件，不必等谁去点打印。
- 收件箱每轮都会带上可渲染的出库单，所以每轮补看一眼（本次运行内就绪或已推送的单，最多回补 6 小时）；已排入或已发过的不重复。一份 PDF 要站点点一次 WMS 渲染，文本先发，失败的单据留到下一轮（2 分钟后再试），一轮最多补 3 份，免得纸单排队拖慢下一条新单。站点已找不到该单或模板时直接放弃，不反复问 WMS。

## 1.118.0

- **GLES 新单可响到手机通知栏**：新增 `[gles] phone_notifications`（默认关）。新单一经微信接受，就在运行知微的手机上留一句「美辰 · 雾灯 · 1 单」这样的短通知，只报第一条类型和单数，明细仍看微信；同一条通知按编号替换，不会堆满通知栏。依赖 Termux:API，与开播提醒共用同一个本机通知通路。
- 开播提醒的本机通知改用同一个小模块，行为不变。

## 1.117.1

- GLES 不再拿不同供应商和物料的局部序号比较大小。物产、乔路铭与美辰的新单可一起推送，各序独立成段，相同段落在批内去重。
- 微信新单沿用远天站点的料车地址与目的库位，并显示精确到秒的出单时间。原有投递回执与去重记录继续使用。

## 1.117.0

- **GLES 微信推送改为「一序一段」**：远天排序台按序号独立成段，第 1 序做完再做第 2 序，绝不把不同序合并；每一序内再按物料类型（如 9493J16 右、9494J16 左）列出需求位、看板、数量、方向/序、出库单和供应商。插件按完整序段分片，末条标「共 n 序」。
- 兼容站点收件箱的 `sequences` 字段，同时保留 `materials` / `parts` 回退；站点未升级时仍可工作。
- **只推最新一序**：站点收件箱只把最新一序作为新单内容；插件也会在收到的多序中只保留序号最大的一序，前面的序不再重复推送。
- 美辰雾灯不带方向，站点文本不再出现「未标方向」。

## 1.116.0

- **GLES 微信推送改为按物料类型分段**：远天排序台现在把 `6608509493J16` 归纳为 `9493J16`（右）、`6608509494J16` 归纳为 `9494J16`（左），新单消息直接给出这一种物料的全部需求位、看板、数量、方向/序、出库单和供应商；一种物料放完再换下一种。插件只取回、分片、去重和投递，超长时按完整物料段分片，末条标「共 n 种物料」。
- 兼容站点收件箱的 `materials` 字段，同时保留对旧 `parts` 字段的回退；站点未升级时仍可工作。
- 美辰雾灯不带方向，站点文本不再出现「未标方向」。
- `排序统计` 的站点摘要改为按物料类型列出需求位与数量。

## 1.115.0

- **微信新单提醒改为按零件装箱排版**：站点收件箱直接给出与网页同一份纯文本零件段，段头为「零件号｜N 个需求位 · M 看板 · 需求量汇总 · 单数 · 方向 · 第几序」，段内逐行给出需求位、看板号、数量单位、方向 / 第几序、出库单和供应商；同板另一供应商继续用「另含」标注。插件不再自己拼单头或物料行。
- **只在零件边界分片**：插件只做取回、分片和投递；超长时按完整零件块分片，首条标「第 1/n 条」、末条标「共 n 个零件」，不会截断一个零件，也不会在零件中间插分页；重复的完整零件块在同一批内去重。
- 收件箱稳定去重键、明细未齐先发单头、超过 24 小时不补发、交班摘要与回执延迟记录保持不变。

## 1.114.0

- GLES 排序台移至独立站点；控制台不再提供仓库页面或单据接口。微信提醒、排序统计与交班摘要改读站点 API，升级时请配置站点只读令牌，详见 [GLES](docs/gles.md)。

## 1.113.0

- GLES 仓库采集支持可配置的内网 / 公网 WMS 入口；默认内网优先，接入公网后可离开仓库 Wi-Fi 继续采集。
- 连接故障自动切换并复用可用会话；验证 TLS，公网网关密钥保存在本机，鉴权和业务错误不触发切换。

## 1.112.0

- **GLES 新增「排序清单」展示形式**：排序单区域可切换卡片视图与排序清单，默认仍是卡片，选择会记在本机。清单按零件分段，一个零件一次列出当前班次或周期的全部序，序按自然日、序号由新到旧连续排，不再被每页 6 组拆开；每行直接给出第几序、自然日、供应商、已见 / 缺失方向、单数、共板、明细待齐和去重看板号。看板号能一眼扫完、单张可复制，也能一键复制整个零件的全部序看板号；点开一序仍可看方向与单据明细。
- **微信文本与清单同序**：`排序统计` / 白班 / 夜班 / 周期 / 上周期与班次摘要复用同一份 PartGroup 聚合，按「零件 → 全部序」连续排列，每行带自然日、供应商、方向、单数和去重看板号，不被总量或其它零件打断。
- **离线快照与无障碍继续有效**：继续以最近采集的快照为准，明确显示快照时间、仓库 Wi-Fi 待机和空态；供应商筛选、关键词搜索、匹配数与整组数区分、自动刷新保留视图与展开位置对两种视图都生效，沿用 320px 窄屏、44px 触控目标、键盘、读屏、减少动态效果与 WCAG 2.2 AA 焦点样式。

## 1.111.0

- **GLES 远天排序台**：列表先按零件种类排，同类连续；收起即可读自然日、供应商、第几序、已见方向、缺向和明细待齐，展开后按固定方向查看各单。
- **无需进入物料明细即可复制**：单张看板号和整组去重看板号分别复制；筛选区分匹配与整组，刷新保留展开、焦点和阅读位置。
- **微信与控制台共用统计**：周期先报去重总量，再按零件和自然日列序；同看板仍只计一单，跨午夜的同序号分开显示。

## 1.110.0

- **GLES 排序台按序归组**：默认按「部位 + 主供应商 + 推算序」归并，门下装饰板一序的四个方向、后轮眉后段一序的左后 / 右后自然成组。组头折叠时就写明当日第几序、几单、SOG / SOO 与共板、供应商、时间范围、明细行数与需求量；组内订单仍可逐张展开，并可一键复制整组看板号（每行一个）。分组按首单时间稳定排序，新单补进已有组不会让旧组换位；筛选后空组隐藏，已展开的组和单在刷新后保持打开。
- **同一份聚合同时供界面与微信使用**：`Stats` 新增按部位 / 序的组聚合，WebUI 概览、组头与 `排序统计 / 白班 / 夜班 / 周期 / 上周期` 文本读同一份结果。共板单只落主分组，组头与微信用「另含 供应商 N 序」标注其它供应商序，供应商计数仍分别列入；明细未齐继续显示「待同步 / 待齐」，不把未知数量写成 0。
- **组头与移动端细节**：序号徽标、类型标签、供应商与时间信息按 Material 3 Expressive 重新分层；组头是原生按钮，`aria-expanded` / `aria-controls` 完整，触控目标不低于 44px，支持键盘与减少动态效果；长看板号、中文品类与方向标签在 320px 窄屏换行不截断。新增 `tests/gles_ui.py` 覆盖归组、共板标注、未知数量、复制动作、刷新保持展开与筛选空态。

## 1.109.0

- **开播提醒可发到手机通知栏**：新增可选的本机 Android 通知，不用打开抖音，不依赖 QQ 或微信连接。控制台可试发手机通知，同一直播间的最新状态会替换旧通知。
- **减少重复开播、下播提醒**：连续两次查到同一个新状态才推送；失败或未知状态不当作下播。按群和直播间去重，多群关注也只发一条手机通知。

## 1.108.1

- **搭话不再把引用草稿当群消息**：拦住带「可以再发一句：…」旁白的引用草稿；行首误写的 `[quote]` 在正常回复中按引用处理，不再发成字面标记。
- **移动控制台滚动时稳住导航**：底栏等宽等高、标签始终可见，只有选中指示器滑动；明确区分竖滑、横向翻页与双指缩放，修复窄屏溢出和小字号输入触发的浏览器自动缩放，保留手动缩放。
- **GLES 排序台重理层级**：仓库 Wi-Fi 待机只在页首状态卡说明一次，采集时间与回执独立成行；周期、班次、汇总和排序单筛选重新分组，窄屏与双栏都按实际内容宽度重排。

## 1.108.0

- **微信头像终于出现在总览**：登录快照没带头像的实现端（例如旧版知言），连上后自动用 `user.get` 查一次自己的账号，把 `avatar` 补进共享登录；知言 v0.25.3 起也会直接在 `READY` / `login-updated` 里带上微信缓存的头像。头像加载失败时仍退回名字首字，不留破图。
- **GLES 只会待在仓库 Wi-Fi 上**：新增 `[gles] wifi_ssid`（默认 `Grandtin`）。不在这个 Wi-Fi 上时不登录、不拉清单、不重试，只每半分钟轻量确认一次网络，控制台与插件页显示「仓库 Wi-Fi 待机」；连上后下一次调度立即恢复采集。留空表示不限网络；没装 Termux:API 或读取超时时按已连接放行，不会把插件永久停成待机。
- **远天排序台的阅读层再收一遍**：头部状态改成带内边距与边界的药丸，不再贴着卡片右缘；顶部信息、工具条、采集状态、班次、汇总、清单之间统一拉开到 24px，状态说明与卡片对齐；窄屏头部把状态单独落到下一行，留出呼吸的位置。
- **导航坞不再被字号缩放撑变形**：选中格收紧内边距与图标间距，标签在格子里省略而不是顶出屏幕；移动端输入框钉在 16px，手机浏览器不再因为聚焦输入框自动放大整页，底栏也就不会跟着视口错位。双指缩放仍然保留。
- **微信群「Family家人」加入全局黑名单**：本机配置已写入 `18006708829@chatroom`，机器人不再接收与处理这个群的消息。

## 1.107.0

- **远天排序台重做阅读层**：头部改用成对的 `primary-container` / `on-primary-container`，副标题不再继承 `on-surface-variant` 压在灰底上；班次读数是三张可点的 M3E 卡片，汇总区把单据、SOG / SOO、供应商、推算序数、明细行数与需求量分开呈现。
- **排序单更好翻**：支持看板号 / 物料 / 出库单搜索与供应商芯片筛选；时间、部位、类型、看板号、出库单和行数一眼分层，明细改成带序位、数量与生产标签的列表。自动刷新后保持已展开的看板与已取回的明细，分页每页 12 单并显示位置。
- **同看板号只算一次**：物产、乔路铭的看板号相同即按同一单统计，序号、供应商计数与微信提醒一并去重；同板同时有 SOG / SOO 时单数只加一并在界面标出「共板」，SOG / SOO 分类仍各自计数。

## 1.106.0

- GLES 重做为远天排序台：按出库单分页读取看板明细，三家供应商严格过滤，共单去重；多张排序单合并推送。
- 白班、夜班与完整生产周期分别统计；新增「排序统计」指令、班次工作台与明细视图。
- 默认 10 秒查新单；仓库采集、明细补齐与微信投递独立运行。配置接收会话即可推送，无需初始化或二次授权。

## 1.105.1

- 修好交班卡空态：「出单」补上小节标题与计数；没有记录时的虚线框不再压住上一块的边线，页面段落的默认外边距也不再盖掉版式自己的间距。

## 1.105.0

- **排序单台账并入本机控制台**：原「排序单提醒」升级为 GLES 仓库插件，今日、历史、单据详情、确认与撤销、纸本补录、零件分类映射都在本机插件页完成；台账 API 只走回环并要求控制台口令，LAN 面板不转发。旧 `[kanban_remind]` 自动迁移，私有文件、微信目标、去重状态与原 SQLite 原地复用；仓库查询仍只绑定可信 Wi-Fi，只读、不做出库或打印。
- **交班摘要按序编排**：7 点、19 点的推送先发一张按 Material 3 Expressive 排版的卡片，失败才退回同一份文本。新增每日序号：上海时间零点重置，按供应商与零件分类各自从 1 递增；每张单据号、看板号都并列，待确认的单挂「待确认」，本班窗口外的同日张数标「班外」但仍算在原来的序里。
- **一序几张按部位组**：物产、乔路铭的门下装饰板每序 4 张（右后 / 左后 / 右前 / 左前），后轮眉前段与后轮眉后段每序 2 张（右后 / 左后），前轮眉前段每序 2 张（右前 / 左前），雾灯与待归类一单一序。台账没有方向字段，一序的边界按出单时间每 N 张切一组，N 就是该组的方向数；不足一组的显示「2/4 张」。
- **卡片与文本同一份数据**：日、供应商、分类、序、单据号逐层展开，下面再按分类汇总实际排序与仓库出库。本机插件页「预览上一班」也直接显示这张图，不必先发到微信。

## 1.104.0

- **连接管理**：拨动启用开关自动展开配置，「保存连接」始终可见；保存后会持续提示待重启，并提供「重启并应用」。新增连接可直接选择跟随本机知弦（QQ）或知言（微信），不必手填端口或令牌。
- **排序单提醒**：物产、乔路铭补上选装排序拉动（SOO），美辰及其它未确认供应商仍只匹配排序组拉动（SOG）。

## 1.103.0

- 新增默认停用的 **排序单提醒**：只在绑定的仓库 Wi-Fi 上做只读查询，排除已出库、已关闭、有提示的单据；首次静默建基线，之后按单据与微信回执持久去重。
- 只向明确授权的一条本机知言（satori-wx）微信私聊或群聊投递，不回退到 QQ。状态与只读试查只在带口令的本机控制台开放。
- 仓库官方只读 PDF 接口待确认，本版仅发文字；部署与试查见 [排序单提醒配置](docs/kanban_remind.md)。

## 1.102.0

- **滚动时底栏不再变形**：原先往下读时底栏会「收矮一截」，每一帧都在改高度、内边距与左右内缩，还带着一层磨砂玻璃重新采样底下的正文——这是手机上最贵的一项，也正是滚动时那种说不清的卡手。现在底栏始终待在原地：高度、圆角与触控尺寸一次都不变，滚动过程中底栏不跑任何脚本、不重排一次布局；M3 的导航栏本来就是常驻的主入口，读长列表时想换一页，不必先往上滑一下把它叫回来。
- **顶栏与导航坞改成实色的纸**：滚动时每帧重采样的 `backdrop-filter` 去掉，M3 的顶栏与导航栏本来也是实色容器。顶栏一直是与页面同色的实底，滚动态只多一根细线——标题滚过它时，字不再从品牌与按钮中间穿过去。液态玻璃只留在长按拖动胶囊那一刻（小面积、短暂），点一下换页不再走那层 SVG 滤镜。
- **胶囊不再一次弹三下**：位置与宽度仍由一枚弹簧追当前格（stiffness 520、damping 0.86，几乎不过冲），但去掉了落格时高光层的第二次回弹，图标落定从 0.72 收到 0.88，拖动时的横向拉伸从 1.32 收到 1.14。换页的时长从 380ms 收到 320ms：该到的时候到，不拖。
- **翻页与手指 1:1**：正页原先一边跟手一边缩到 97%，缩过的字会发虚，手指走 100px、纸只走 98px 正是那种说不清的卡手。现在正页只平移，前后关系交给压暗层与下一张纸的浮影；落位弹簧与按什么方向、用多快的速度松手仍连着。
- **进场不再一张张摞纸**：每块再晚 40ms 的阶梯让第五块落地要等 580ms。现在整页 350ms 到位、页头比其余块早 40ms、位移从 16px 收到 8px；读一页就读一页。
- **插件页按「你在做什么」重新分栏**：说话（自动回复、复读、回显、气泡、撤回）、群管（欢迎、潜水、违禁词、防撤回、群精华）、AI、图片、影音、记录、资讯、运行。「聊天气泡」原在「图片」里——它是说话的行为，不是做图的工具，挪到「说话」；分区名改成一句能直接读懂的话，芯片短名也换成「说话 / 群管」。
- **状态与用途分开**：运行状态改成搜索框下的三段（全部 / 运行中 / 已停用，各带数量），不再把「已停用」混进用途格子里；用途芯片上的数字改成「运行中 / 总数」，一眼看出哪一栏还在干活。
- **搜索认你平时的说法**：注册表里每个插件新增一组关键词（「偷看」「去水印」「抖音直播」「九宫格」这类口语与平台名），搜索一并命中；查询按空格拆成几个词，每个词都命中才算——「群 撤回」比一整串更接近人想事情的方式；中文没有空格，把两件事连起来敲（「抖音直播」「群撤回」）也会认。分区那句人话不再参与搜索，免得写着一个插件名就把整栏都拉出来。搜索框的提示也换成「做什么？如：复读、撤回、开播」。
- **最近打开与栏目标题吸顶**：插件页记下最近打开的四个插件，一排芯片直接回到手头在调的那几个；列表滚动时每一栏的标题与那句人话说明贴在顶栏下面，长列表里始终知道自己翻到了哪一栏。

## 1.101.0

- **按下去不再闪过一块方影子**：胶囊按钮原先在按下时把 9999px 的圆角收成中圆角，而按压弹簧带着 9.5% 的过冲——从 9999 往回冲的那一瞬圆角越过了零点、被夹成 0，屏幕上就是一块矩形阴影从按钮上闪过去（「发一条试试」「试发」「测试连接」这些点得最勤的按钮最明显）。现在胶囊全程不变形，反馈交给落点的波纹、状态层与一点点内缩；按压另用一枚更硬的弹簧（150ms 落定，`scripts/make-expressive.py` 里与 spatial 那几枚一起生成），手指一落就有反应，不再等 350ms 的弹簧慢慢回来。
- **波纹（M3 的按压反馈）**：按钮、图标按钮、芯片、分段控件、页签、更新提示按下时，从手指落点长开一枚圆、随控件形状裁切再淡出；圆在场时不再叠按下状态层，字不会被压灰。键盘触发不画波纹（那由状态层负责），减少动态时不画。
- **忙的时候看得见**：「发一条试试」「预览效果」与启动、重启、更新这些要等结果的动作，按钮里原来那格图标位置换成转圈的进度环——文字不推挤、按钮不变宽，也不再收第二次点击；减少动态时换成呼吸。
- **气泡尾巴的方向可以换了**：一张图只有一个方向，所以总有一边看着像镜像——自己那份气泡在右边、尖指着自己的头像，群友那份在左边、尖就指反了。新增 `look.tail`：`right`（朝右，默认，自己那份的样子）、`left`（朝左，群里别人看到的样子）、`none`（不画，两边都不别扭）。切到 `left` 时整张版式跟着镜像（对齐、名字与时间的边距、尖角与尾巴一起换），不是只把三角挪个位置；扁平、描边、纯净三种样式本来就没有尾巴，选择器里不出现这一项。控制台「插件 → 聊天气泡 → 气泡朝向」可选，群里发 `气泡 尾巴 左` 临时换。
- **聊天气泡的默认一套换成现在这套**：琉璃样式配素色——半透明的纸面、没有花纹，字最清楚；连发合并的等待从 0.8 秒放到 10 秒（一直在打字时 30 秒先出一张），一口气连打的几句收进同一张图。`config.example.toml` 与 README 同步。
- **同一处形状闪动一并修好**：设置页的分区页签、顶栏的更新提示、外观页的配色圆盘、照片网格，按下或选中时也是从全圆角收成小圆角，都有同一处过冲；胶囊类改为只内缩，圆盘与纸片换用不回弹的 short 缓动。

## 1.100.1

- **修好装在默认目录以外就起不来**：管理命令（`acumen`）原先只认 `ACUMEN_HOME` 与 `~/acumen` 两处，而 runit、root 守护、桌面快捷方式都不读 `.bashrc`——把发布版放在 `~/dev/acumen` 这类目录（`ACUMEN_HOME` 只写在 `.bashrc` 里）时，服务每次起来都在 `cd` 上退掉，`acumen start` 只报「没起来」。现在安装目录按 `ACUMEN_HOME` → 装管理命令时记下的路径（`$PREFIX/var/lib/acumen/home`）→ `~/acumen` 的次序认，runit 的两个服务也把目录写进启动环境，各处从此看同一处。
- **报错说人话**：找不到安装目录时直接说清找过 `ACUMEN_HOME` 与默认位置，不再只吐一行 `cd: No such file or directory`。

## 1.100.0

- **炫彩渐变默认开启**：每次发言、同一张图里的每条气泡都会在同色系里换一组渐变。颜色从当前主题的色相出发，只挪色相、彩度与明度（主题内 ±18°，炫彩 ±42°；同一张图里每条再按顺序挪 7° / 15°），不会跳出青玉、樱、墨这些主题；单色主题（素、墨）挪动很小，是灰阶与明暗的细微变化，不是彩虹。
- **字色与时间色始终不动**：炫彩只改气泡底、纸面与强调色；每个候选颜色都按 WCAG AA 重新算一遍对比度，低于 4.5:1 就顺着明度往安全的方向挪，挪不到就退回主题原色。阅读舒适度优先于好看。
- **三档可调**：`look.gradient = "off" | "theme" | "vivid"`，默认 `vivid`；控制台下拉可选，群里发 `气泡 渐变 关 / 主题 / 炫彩` 临时换，`气泡 保存` 写进配置。`气泡 列表` 与状态卡都会显示当前档位。
- **按内容与时间取色**：种子由这一批消息的文字与时间算出来，同样的内容隔一会儿再发也会换一组；同一张图里的几条按顺序各挪一小步，既统一又有变化。预览按分钟取色，重复打开会命中缓存。

## 1.99.0

- **号主手发的文字变成气泡图**：新插件「聊天气泡」把登录账号在 QQ 客户端亲手发的纯文字先撤回，再换成一张排版好的气泡图重发。只认 `manual_self` 的纯文字：机器人自己的回声、别人说的话、图片 / @ / 表情 / 卡片都不动；指令与带链接的消息默认也不动，单条超过 `max_chars` 的原样留着。连发的几条等停手后合成一张（`merge_seconds`，默认 0.8 秒，最多 `merge_max` 条），引用回复会保留引用关系。出图在撤回之前：渲染失败原文一点不动；撤不掉的留在群里，并用真正撤掉的那几条重新出图；图发不出去就把原文补发回去。
- **纯净样式，先把阅读舒适度做好**：新增 `pure`（纯净）样式，只有气泡——没有尾巴、阴影、时间、名字与头像，纸面只留 10px 的边，字号按内容收窄，短句在缩略时也看得清。另备柔和、利落、扁平、描边、琉璃五种样式，七套配色加自动（白天青玉、夜里墨），五种字面；卡宽、字号、行高、出图倍率与体积预算都能调。配色保存前按 WCAG AA 算对比度，读不清的会被拦下。
- **控制台里能直接看效果**：插件页的「预览效果」按当前配置现出一张，只摆在页面里，不发群里；配置一改，已经摆出来的预览跟着重出。「发一条试试」发到号主私聊。
- **群里用指令临时管**：`/气泡` 看状态；`/气泡 开` / `关` 临时开关；`/气泡 样式 纯净`、`/气泡 配色 墨`、`/气泡 字体 宋体` 临时换；`/气泡 纯净` 一步切到纯净；`/气泡 预览 [文字]` 出一张；`/气泡 重置` 回到配置；`/气泡 保存` 把临时样式写进配置。临时改动只在本进程、当前会话生效。
- **不为一张图留下垃圾**：图只在内存里，不落盘；体积超出预算时先自动换 JPEG，再按 85% 缩尺寸，最多四档。只有可选的头像会缓存一个文件（一个账号一个，七天有效）。同一时刻只处理一批，两批不会把说话顺序打乱。

## 1.98.1

- **还没连上时也把心跳落盘**：后台巡检在找不到可用账号的分支里以前只把世界走到此刻、不写盘；连接断开或刚启动还没收到事件时，停机再回来会从更早的心跳补走。现在这一支也每拍落盘，`world.json` 的心跳与真实运行时间对得上。

## 1.98.0

- **人格会过日子，也记得自己停过**：沙盒世界从最后一次心跳接着走，不再只补三天。默认最多补 30 天（`[ambient.world] catchup_days`），最近 6 小时按十分钟一步、再往前按半小时与一小时一步，并卡在下一个日程事件与零点之前，所以吃饭、发工资、睡下醒来仍落在本来的钟点。超过上限的更早日子不再逐分钟重演，日志里会记一笔。
- **正常停机会收尾，被强杀也认得出**：收到 SIGINT/SIGTERM 时先走到此刻、写下停机时刻与「这次是好好收的」，再落盘世界、精神头、心思与群窗口；被强杀则下次启动看到 `running = true`，知道上次没收尾。控制台「搭话资料 → 沙盒世界」会显示启动次数、上次停机方式、离开了多久。
- **回来后接得上**：补走完会生成一句回顾（长间隔按天、短间隔按事），在提示词里留 6 小时（`recap` / `recap_min_minutes` / `recap_hours`），并写一行「你有一阵子没来群里——这期间你照常过日子：…」。每天过完还会留一行日账（`days`，最多 120 天），控制台能看到这些天的事；`journal` 只留几天，日账负责更长的记忆。
- **最近一段群聊也跨重启**：`data/ambient/windows.json`（0600）保存每个搭话群/私聊最近 60 条消息与发言节流、点名/搭话指令、随口一句与紧急突破的额度，重启后先接着用，再向平台补停机期间漏掉的；群窗口恢复时会把「欠着一次」的记号只保留 15 分钟，隔夜的点名不会突然冒出来。
- **重启后不用等第一条群消息才活**：后台巡检借已经连着的账号继续跑「自己想开口」，不必等群里有事件把账号记下来。

## 1.97.0

- **他有一个来处了**：沙盒新增一份随机生成的来历（老家、家里人、念书、第一份工、转过哪次弯、靠什么回血、还惦记什么、不太愿意提什么），跟着 `world.json` 跨重启；也可以在 `[ambient.world] background` 里手写。每轮发言带着它，控制台里也能翻到。
- **回复前先在心里过一遍**：心思那一行从八格扩到九格，新增「打算」——说完这句准备接着聊、去看会儿、等对方回，还是干脆不说。控制台会打出本地算的内心独白与模型写的心思（地点、身体、场面、心情、想法、打算），不额外调用模型。
- **生病会自己想办法**：感冒、肠胃炎、偏头痛这些会去买药、跑社区医院；抑郁、焦虑、躯体化这些会预约心理咨询。花钱包里的钱，病程好得更快。跟人好好聊一阵也会让精神上的病松一点——不是灵丹妙药，但比一个人闷着强。
- **关系记得住上下文**：跟群里每个人的关系多了一句「上次聊到「……」」，只在被叫、被接住话、自己回了谁时更新；「想找人说话」时会挑最近合得来的那个人。
- **生活日志默认打开**：`[ambient.world] console = true`，后台终端会按 `Plugin/Ambient/Life` 打换场、睡下醒来、得病痊愈、天气、钱包、关系、手机拿起放下、想说话的念头和完整状态快照（`console_interval_seconds`，默认 600 秒）；`console_thoughts` 控制是否连心里想的也打。
- **节假日更新到 2027**：法定节假日表补上国务院办公厅《关于 2027 年部分节假日安排的通知》（春节 2/5–2/13、国庆 10/1–10/7 等），沙盒在这些日子按休息日过，调休上班的周末按工作日过；计价高峰的默认节假日表也一起更新。

## 1.96.1

- **「欢迎 记录」复核移出不再半路停住**：逐人复核不再每次都让实现端把整份群成员名单向服务器重拉。第一次查看留档和移出后的核对仍取最新名单；复核过程中读实现端已有的成员快照，避免 QQ 把连续重拉当成刷接口后返回 500。
- **名单一时读不出来会等一等再核**：遇到成员名单或发言记录暂时读不到时，按 5、10、20、40 秒退避重试，不再立刻把整批停下；这期间「停止移出」照常有效。移出后的核对也最多再拉三次。
- **没核实成功不再算「没移出去」**：回执成功但最终名单仍读不到时，结果保留「已移出」并注明「回执成功，但成员名单一时读不出来，暂未核实是否离群」，不再把已经踢掉的人改判成失败。
- **配套知弦 0.56.4**：实现端在不需要最新名单时直接读缓存，并让失败的内核回调立刻返回，不再干等 15 秒。

## 1.96.0

- **「欢迎 记录」每页人数可设**：新增 `welcome.verify.record_page_size`（5–100），控制台里也能改；默认从 24 提到 40，页数少了，一页看得更全。页码写错时的提示带上每页人数。
- **被踢后再进群不欢迎的原因在实现端，不在插件**：入群欢迎插件对每次进群事件都会重新发欢迎，没有按人去重；吞掉第二次进群的是知弦的成员事件去重，已在知弦 0.56.3 修正。本版没有改欢迎的发送逻辑。

## 1.95.0

- **底部弹层可以往下拖**：手机上的选群、供应商与模型面板，按住顶部往下拽就跟着手指走，底下的压暗一起变淡；拖过三成或顺手一甩就关，没过线弹回原处。点关闭、按 Esc 或安卓返回键，也是同一段滑出屏幕的收场。
- **拖拽把手改成 M3 的尺寸**（32×4），比原来那条细线更容易看见。
- **桌面与减少动态不受影响**：桌面上面板居中、不贴底，不做拖动；系统开了减少动态就直接关。
- **收掉 5 条 Clippy 告警**：视频解析的隧道握手先分「放行 / 拒绝」再判断连接结果，短链解析改用 `if let`；`cargo fmt --check` 重新干净。
- **控制台按 WCAG 2.2 AA 复核**：十页在 320px 宽与放大字号下都没有横向溢出；对比度、控件边界、触控目标、可访问名与占位文字共 60 个快照全过。

## 1.94.0

- **搭话人格活在一个沙盒世界里**：原先八段式的「几点大概在干什么」换成一个在后台按分钟往前走的人（`data/ambient/world.json`，跨重启）。他有按天生成的整张时间表——几点醒、怎么通勤、上午开会还是摸鱼、午饭吃什么、加不加班、晚上打游戏还是去网吧、几点睡——每一段都有地点、手头的事、忙不忙、看不看手机、身边有谁，还会随机碰上事（电梯坏了、被组长夸了一句、排位连跪、我妈来电话）。
- **有身体**：年龄、身高、体重（按每天吃进的热量慢慢长）、饿、渴、尿意、便意、眼酸、血液里的咖啡因、欠了多少觉。难受会压低心情、抬高开口门槛、让打字变慢，也会顺嘴在群里提一句。会感冒、发烧、肠胃炎、偏头痛、过敏性鼻炎、中暑、崴脚、牙疼、颈椎病、失眠、甲减、甲亢——发病率比现实高（为了好玩），病程与恢复速度各不一样。
- **有内分泌**：皮质醇、多巴胺、血清素、去甲肾上腺素、催产素、肾上腺素、胰岛素、甲状腺、睾酮、雌激素、褪黑素、内啡肽、生长激素，按各自的时间常数随钟点、睡眠、压力、钱包、天气与刚发生的事起伏，再汇成情绪、精神头、想不想见人、易怒、脑雾、话多不多几个维度，直接改他这会儿的脾气与调子。
- **也会得精神上的病**：抑郁发作、焦虑、躯体化、倦怠、轻躁狂、短暂的精神分裂样发作。每样有发病率与病程；**聊得开心、被人接住话、睡得足，好得快**——一个人闷着就拖得久。`[ambient.world] drama` 调倍率，0 关掉全部病。
- **真实天气与钱包**：天气走不要密钥的 Open-Meteo（`city` / `latitude` / `longitude`），半小时刷一次，连不上就按季节估；它进提示词、进心情、进日程（下雨不骑车、天热点奶茶）。每月十号发工资、一号交房租、五号交水电，每顿饭都从里扣；月底见底会发慌，心情差又闲着时会手滑下单。
- **跟群里每个人的关系**：多熟、合不合得来、信不信得过、最近呛过没有——全部由真实往来累出来（被 @、九十秒内被人接住话、自己回了谁、说了五分钟没人理），只摆眼前开过口的那几个。
- **自己想找人说话**：太久没跟人说话、心里发闷想找人聊聊、碰上高兴事想得瑟、闲得无聊，这股劲会给开口门槛打折（最多 −10）；群安静半小时以上时他还会自己开口——每个群每天最多两次、间隔至少五小时，睡着、忙着、没在看手机、号主在线、计价高峰时都不发生。控制台「搭话资料 → 此刻」能看到他现在在哪、身上怎么样、激素、天气、钱包与今天碰上事。
- **回复之前先想**：心思那一行从六格扩到八格，开头先写「身在的环境」（地点、天气、听见看见的）与「身上的感觉」，再写场面、对象、动作、状态、心情、想法。

## 1.93.0

- **品牌标记重做**：从「缺一角的印」换成「环抱一粒光」——开口朝右上的圆环，缺口里嵌一粒暖色光珠。图标、顶栏与解锁页同出一处几何，光珠固定在缺口正中；不再靠 CSS 蒙版与位移属性拼合，老浏览器上不会再把光点放到环外。
- **打开就是知微**：首帧铺一张纸，中央是同一枚标记、「知微」与「本机控制台」，页面就绪后淡出；不再先闪一张空页。
- **总览读数会自己走**：第一次进入时数字从 0 滚到当前值；页面开着时每 48 秒静默刷新，变了的读数闪一下主色，不动布局也不抢焦点。
- **再点一次当前页签回到顶部**：底栏、导航轨与品牌都认这个手势，桌面与手机一致。
- **补齐老浏览器的手感**：按钮回弹、开关滑块、折叠箭头等改用 `transform`；所有 `dvh` 高度补上 `vh` 回退，光标与重音跟随主色。

## 1.92.0

- **可以直接从欢迎留档复核移出**：管理员在群内查看留档后，发 `欢迎 记录 踢 <编号>`，再明确确认；也可以在 WebUI 的「入群欢迎 → 验证留档复核」筛选、搜索、勾选及批量操作，查看逐人结果或停止任务。
- **不把未验证等同于不活跃**：所有验证方式都核对留档后发言；默认至少观察 24 小时，并要求可靠的沉默证据和可确认的成员身份。已发言、仍在观察期、豁免或证据不足的人不可选。潜水清理关闭也可独立复核。
- **执行前逐人复查**：留档版本与本次入群身份必须一致，权限、发言或留档有变化会跳过或停止；与潜水清理共用限速队列，人工移出不加黑名单，重启不续跑。单独的 `确认清除` 仍只删留档。

## 1.91.0

- **视频解析扩展到 21 个平台**：新增快手原生分享页解析，以及小红书、微博、西瓜视频、AcFun、YouTube、TikTok、Instagram、X/Twitter 等本机 yt-dlp 后端。控制台可选平台，默认仍只启用 B 站，不依赖公用解析接口。
- **贴链接直接取片**：认常见分享短链和 QQ 分享卡；B 站 AV/BV 合并去重、分 P 独立，抖音/快手 CDN 镜像失败可换源，不再把镜像拼在一起。同一消息的普通链接仍可交给网页截图。
- **控制流量和磁盘**：按可用画质、体积与时长筛选，只取单个作品；统一限制排队、并发和总时间。使用隔离临时目录与公共出网检查，成功后才计入短时去重。

## 1.90.0

- **OAI 与搭话共用的智能体循环升级**：参考 [Pi v1.7.0](https://github.com/earendil-works/pi/blob/v1.7.0/packages/agent/src/agent-loop.ts)，工具白名单同时约束请求与执行。输出被截断时整批不执行；只读工具限并发、回执按原调用顺序，写操作与可能改文件的子助手顺序执行。搭话及客人的房间仅访问本轮临时目录，不提供 shell。
- **更稳地收尾与重试**：工具开始产生外部影响后，不因超时换模型重做；搭话仍可选择沉默。房间静默重试保留用户追加的话；长对话压缩旧回执时不再反复遍历全部上下文。
- **更新默认模型筛选（2026-12-03）**：纳入 GPT Image 2.6、DeepSeek 官方 Flash 别名、Qwen4 Max、GLM 5.4、MiniMax M3.1 等，排除批处理专用别名。只迁移原样保留的旧默认值，手写名单不改。

## 1.89.0

- **验证留档看后续发言**：「任意消息」模式的留档分别显示留档后已发言（最近一次可查时间）、未发言或情况不明。只剩日统计时注明「仅日期」，缺记录不等于沉默。清除只删留档；移出仍须另查潜水名单并确认。
- **修正潜水联动**：按群号和子频道号核对生效范围，区分开关关闭、会话不在范围、尚未初始化和查询失败，不再一律显示黄色提示。查看留档不覆盖群里与控制台正在使用的潜水序号。
- **重做潜水名单查询**：条件、结果、名单和管理操作分区；窄屏自动重排，长昵称与资料可换行。搜索和筛选保留已选成员并提示筛选外的选中人数；「待观察」不可选，整份名单提醒单独收在更多操作中。

## 1.88.1

批量清除留档的确认再收紧一格：只认「确认 / 确定 / 确认清除 / 确定清除 / 清除确认」，不再把单独一个「是」当成同意，免得管理员在等确认的两分钟里随口一句「是」就把留档清掉。

- 其余与 1.88.0 相同：`欢迎 记录 清除 1-20 25` 先列人后确认，回「确认清除」执行；留档编号、与潜水清理联动、被回复 / 回复他人榜、艾特榜按消息去重都已在该版上线。

## 1.88.0

入群验证留档能按编号一口气清掉，统计图表补上「被回复 / 回复他人」两张榜，艾特榜的计数也收紧了一遍。

- **留档编号 + 批量清除**：`欢迎 记录` 的每一行前面多了一个 `#N`，新到旧连续编号，图上与文字版一致；发 `欢迎 记录 清除 1-20 25` 就能按编号挑人，也认「清除 全部」「清除 全部 除 3 7」和直接 @人。命令会先列出要删的人，两分钟内回「确认清除」执行、回「取消清除」作罢；确认时按 QQ 号删，不按会挪位的序号，所以预览之后有人通过、退群或又有新人进来也不会删错。清除只动留档，不会移出群，也不改动潜水名单。
- **与潜水清理联动**：潜水清理真正移出一个人之后，顺手清掉他的入群验证留档——人已不在群里，留档再留着只会让人以为还要复核；原有「退群自动清留档」也照旧。
- **新增「被回复」与「回复他人」榜**：`本群本月被回复排行榜` 看谁被回得最多，`本群本月回复他人排行榜` 看谁最爱回人；按被引用消息的作者算，一条消息算一次，支持本群 / 跨群 / 我的（按群合计）与名次数。消息入库时按引用段里的消息 ID 查一次原作者，与消息、聚合、艾特记录同事务写入 `message_replies`，查不到就跳过；回复记录从本版起才开始记（旧消息没有引用目标可回溯），只有排行榜没有走势。
- **艾特榜按消息去重、补全名字**：同一条消息里把同一个人 @ 多遍、或同一条消息被实现端重投 / 回声多记了一行，只算一次；一条消息 @ 了三个人，对「艾特别人」仍算三次。榜上的人名改为名字与头像各取最近一条非空的记录，不再因为最新一条没填名片就退回号码；机器人自己两侧依旧不进榜。

## 1.87.4

补上 1.87.3 里发言条数的一处记账：只有 `[reply]`、没有正文的行不该占掉这一轮的名额。

- **单行的 `[reply]` 会把唯一一条消息挤掉**：1.87.3 改成按「真正的消息」计额度时，先记数再判正文是否为空；模型把引用标记单独写一行、正文在下一行时，搭话默认的「只说一句」就被这个空标记用完了，下一行的话发不出去。现在空标记不成消息，也不占条数（新增单测钉住）。
- 其余行为与 1.87.3 相同：戳一戳标记不再当正文，启动时收掉崩溃残留与旧日志。


## 1.87.3

戳一戳的动作标记不再当成一句话发进群，长跑留下的垃圾文件也有了自己的清理。

- **搭话把「[戳:2863937630] 怎么了」当正文发了出去**：模型照着记录里的戳一戳描述和自己的 `[poke:QQ号]` 写法，缩成了 `[戳:QQ号]` 写在正文前面；文字路径只认「整行只有一个戳一戳占位符」，带后半句就整行走正文，方括号原样进了群。现在 `[戳:…]`、`[戳一戳…]`、`[poke:…]`（半角全角、带不带冒号都认）只要带着号码，写在句子哪一头都还原成真戳，标记从正文里摘掉；不带号码的占位符直接丢掉。戳一戳不占发言条数：搭话默认只说一句，从前它占掉唯一的名额，真正要说的话反而被挤掉。
- **工具路径也守一道**：模型把戳一戳标记写进 `send` 的 `text` 时当场退回让它改用 `poke` 动作；万一还是走到出站，最后一道会把标记摘掉，方括号不会漏进群。
- **启动时收一遍长跑垃圾**：`data/` 下崩溃留下的 `*.tmp-*`（原子写中途文件）、`runs/` 里上一条命的工作目录、打断的 `.part` 取片残片、生成出来只为当次发送的 `media/` 与 `mj-images/` 成品、每次保存都抄一份的人设/配置旧稿，按「够旧」收掉。
- **svlogd 的旧日志**：旧版本挂过日志处理器时留下的 `@*.u` 档 svlogd 自己一辈子不认也不删（这台机器上攒了 144 MB、七百多份）；启动时按配置份数清掉 `@*.u` 与超出份数的 `@*.s`，管理命令准备服务时也顺手收一遍。

## 1.87.2

顺着「配了群聊范围却不生效」把其余插件也排了一遍：推送、跟随与后台通知里还有三处只看全局名单、不看插件自己的范围，一并补上。

- **AI 资讯的定时与实时推送也认范围**：以前只查全局接收名单，把 AI 资讯限定在某几个群之后，日报、速递、热点榜与实时快报还是照旧发到名单外的目标；现在两道门都过，私聊目标的黑名单也生效。`/ai推送添加` 想加一个范围外的群时当场说清为什么收不到，不再让人配完了等不到推送。
- **跟随撤回不越界**：撤回回复发出后的记账也按范围判断，插件被限定在几个群时，名单外的会话不会因为“原文被撤”而把机器人发的话也撤掉。
- **智能对话的提醒与定时任务也看范围**：到点时若那个群已被移出 `[channels.oai]`，不再往那边送提醒、也不再开任务，只记一行日志；私聊仍不受白名单约束。
- **潜水清理被打断的通知也看范围**：上次没做完的那批群若已被移出 `[channels.lurker]`，重启后不会再在那边冒一句。
- 其余插件排过一遍：开播提醒按自己的群表推送（本就不参与范围判定）；统计、欢迎倒计时、自动回复、复读与防撤回原本就自己问了一道，这次框架补齐后不再靠各写一遍。

## 1.87.1

修好「群聊范围配了名字却像没配」：入群欢迎这类**不是消息**的事件以前不看 `[channels]`，白名单之外的群照样会欢迎。

- **通知与申请也按群号判定范围**：群聊范围原先只认消息事件，进群 / 退群通知、入群申请、撤回通知落在哪个群一概不问，于是给「入群欢迎」配了白名单，别人的群进人时还是会被欢迎——名单写了却不生效，看上去像设置坏了。现在只要事件带着群号就按群号（与子频道号）判定，群通知、申请与消息用同一套口径；私聊里的通知按会话与对方账号判，黑名单照样点名得到。初始化与发送前钩子没有会话归属，仍不受这道门约束。
- **接收钩子也归范围管**：`on_receive` 在流水线之前跑，从前完全绕过 `[channels]`，防撤回、复读这类靠钩子干活的插件只能自己各写一遍判断；现在框架在同一处把关，新插件忘了写也不会漏。
- 补了两条单测钉住「通知 / 申请带群号」与「名单外跳过」，免得下次又只认消息事件。

## 1.87.0

群聊的黑白名单收成一份，控制台新开「设置 → 范围」：勾几个插件、挑一批群，一次配完。

- **所有插件都有了群聊范围**：以前只有潜水、欢迎、自动回复、防撤回、违禁词、视频解析、点歌、统计、复读、网页截图这十个插件认名单，回显、Markdown、智能对话、搭话、二维码这些都没有；现在框架在流水线里统一按「这个插件在哪些群生效」挡一道，新增插件也自动带上，不必每个插件各写一遍。
- **名单只剩一处**：原来写在各插件自己的 `[插件.channel]` 里，现在统一到顶层 `[channels]`，一段一个插件。判定口径与全局一致：白名单非空时只放行名单内的群，黑名单命中即排除且优先于白名单，两张都空就是对所有群生效；私聊没有群号，不受白名单约束，黑名单可以点名会话。群号怎么写的都对得上（全角、空格、引号、「群号：」标签、一格写一串），QQ 频道里写群号或子频道号都认。升级时旧配置会自动搬过来，不丢名单。
- **控制台「范围」页**：按分类列出参与判定的插件，每行写着它现在的效果（所有群 / 仅 N 个群 / 排除 N 个群），配了名单的直接列出群名。搜索与分类筛选照旧；勾选几个插件后，底部的批量条可以一次「加白名单」「加黑名单」或「不限群」——选群走同一张已加入群的面板，确认框把会改哪些名单、移走哪些群说清，最后一次性写入。
- **插件详情里的范围卡**：每个插件多了一张「群聊范围」，写着当前效果与群名，点「调整」进单插件编辑页：两张名单一起改、一次保存，离开前会拦一道；「设为全部群」一键清空两张名单。
- **群里也能改**：新增 `/ctl scope <插件> [white|black|clear] [群号…]`，与网页写的是同一处配置、同一套校验；`/ctl scope <插件>` 只看不改。框架与数据源插件（元事件过滤、日志、消息记录、控制台、ctl、开播提醒）不参与，写了会明确拒绝，而不是配了却不生效。

## 1.86.2

防撤回的群名单以前是逐字节比、只认一处去处的，配了多个群却只有一个生效；现在名单怎么写的都对得上，去处也能写多个。

- **群名单按归一化后的 ID 比对**：全角数字、前后空格、引号、「群号：」这类从 QQ 里抄下来的标签、一格写好几个群号（`"123, 456"`），都能对上事件里的群号。以前这些写法一个都对不上，只有写得「刚刚好」的那几个群生效——配了三个群只对一个，根子在这里。
- **名单里混进数字不再毁掉整份配置**：`white = [123456, 234567]` 这种手写形式以前会让整份插件配置反序列化失败、悄悄退回默认值（白名单、去处、开关一起没了）；现在数字与字符串都读得进来，读不通的那一格只丢它自己。
- **QQ 频道写哪个号都认**：子频道号与群号不是一个时，名单里写哪个都算命中。
- **转存去处可以写多个**：`target = ["123456", "private:10001"]`，每个去处各发一遍、各攒各的批次，一条撤回不会被另一个去处顶掉；留空仍是号主自己的私聊。
- **控制台看得出「为什么只有一个群生效」**：「现在的情况」会列出名单里每个群有没有消息进来过，从没收到过消息的那个直接标出「群号对吗？」；去处写了几个也一并写在最上面。
- **跳过的原因进日志**：不在名单里（或就是转存去处）的群在调试日志里说一句，不必再猜。

## 1.86.1

把开播提醒面板底部的「恢复默认参数」按钮调回和其他插件一样的样式与口径。

- 按钮从「描边 + 小号 + 齿轮图标 + 恢复默认设置」改成和通用配置表单一致的「描边危险色 + 恢复默认参数」，不再带图标；说明文字仍在上面，按钮单独占一行动作。
- 确认框与通用插件重置对齐：标题是「恢复『开播提醒』的默认参数？」，说明写清名单会清空、启用状态不变、无法撤销，取消按钮回到默认的「取消」。

## 1.86.0

重新按「你在做什么」给插件分栏，并把「开播提醒」的控制台面板改成和其他插件同一套纸面版式。

- **插件分类重排**：原来按实现凑出来的几栏（群管理 / 聊天互动 / 媒体工具 / AI · 资讯 / 数据洞察 / 系统 · 运维）拆成八栏，每栏回答一个问题：聊天互动（说话）、群务管理（管人）、AI 对话（模型）、图片与表情（出图）、影音与网页（音视频与网页）、数据与统计（回看）、资讯与提醒（主动推送）、系统与运维（让机器人跑好）。「群头衔」归回群务，「表情收藏 / Markdown 转图」归图片，「视频解析 / 媒体转换 / 点歌 / 网页截图」归影音，「开播提醒 / AI 资讯」单独成「资讯与提醒」；「撤回回复」改名，和「防撤回」不再看着像同一件事。
- **分类信息只维护一份**：分区的全名、筛选芯片的短名、图标与那句人话说明都写进 `help::SECTIONS`，控制台与 `/help` 直接读同一份。界面不再自己抄一张分类表，分类的「为什么在这一栏」和列表标题一起显示，读屏与搜索也认这句话。
- **栏内排序**：注册表新增可选的 `rank`（缺省 50），同一栏里最该先看的排最前（自动回复、潜水清理、智能对话、GIF、视频解析、开播提醒、插件控制等）；同 rank 保持注册表顺序。宽屏右栏空着时的推荐也改成每栏的头一个，而不是注册表开头那几个后台插件。
- **开播提醒面板重做**：顶上一条状态带（开关、间隔、群 / 主播数、在播数、上次查询、检查全部）；每个群一张纸，群名、群号与「试发 / 删除」在上，主播是纸里的一列行（首字头像、名字 / 房间号、状态点、查状态与移除）；加主播就是列表最后一行，贴链接自动取号。设置收在最后：查询间隔给了 30 秒 / 1 / 2 / 5 / 10 分钟的快捷档，开播与下播文案下各有一个像群消息的实时预览和 `{name}` 插入按钮。一有改动就浮出一条贴在顶栏下面的保存条，滚到哪都点得到；删除群要先确认，同群重复直播间与重复群号会被拦下。明暗、高对比度与 360px 窄屏都重新对过。

## 1.85.0

修好「开播提醒」打开后没反应的问题，并给它做了一块专用控制台面板。

- **修复：运行时启用后不推送**。轮询任务原先注册在 `on_connected`，而它只在连接建立时、对「当时已启用」的插件触发一次；通过控制台 / `ctl on` 半路打开插件时不会补跑，于是配置再全也永远不查。改为注册在 `on_init`——框架在运行时启用时会补跑这个钩子，开着开关改配置、或半路才打开都能立即轮询，不必重启。发送不再依赖连接建立时抓来的那一个 writer，改为发的时候从已连上的账号里现取一条线路（与潜水清理后台任务同法）。
- **修复：多个群盯同一个主播只通知第一个群**。状态按键（房间号）共用，旧实现边遍历群边写回新状态，第二个群读到刚写进去的值以为没变化。改成先按「上一次的状态」算出所有群的提醒、再统一写回；每个群各发各的文案，状态仍只查一次。补了两条单测钉住这两种情形。
- **控制台专用面板**：整份配置一次编辑、一次保存（走 `ctl::change` 校验与落盘），不再用通用表单画两层嵌套的名单。按群加主播、贴 `live.douyin.com/…` 链接自动取号、一键「检查全部状态」并带回抖音昵称自动补名、按群「试发」验证线路、`{name}` 文案实时预览与光标处插入、群号下拉按群名选、未保存改动在离开时拦一道、恢复默认不动开关。附带「现在的情况」概览（开关、间隔、群/主播数、上次查询时间、各直播间在播状态）。
- **状态查询顺手带回主播昵称与直播标题**：`probe_room` 复用同一份 ttwid 重试逻辑，轮询只取在播布尔，控制台取全量信息。

## 1.84.0

移除用处不大、成本偏高的奶龙提醒；新增独立的抖音开播提醒插件。

- **删除奶龙提醒**：连同 MobileCLIP 识图模型、分类头与相关依赖、配置、控制台选项一并清掉，编译产物更小。
- **新插件「开播提醒」**：按群配置要盯的抖音主播，开播、下播各发一条短提醒。只查直播状态，不取流、不登录；参考 DouyinLiveRecorder 的状态接口，实测无须 `a_bogus` 签名（只需先取一次 `ttwid`）。首次轮询只记基线不推送，刚上线时已经在播的不算「刚开播」；同一个主播被多个群盯也只查一次。文案只有 `{name}` 一个占位符，默认「🔴 … 开播了 / ⚪ … 下播了」，纯提醒、不 @ 人。开关与配置都在 `[live_remind]`，可按群独立生效。

## 1.83.0

搭话的 agent 两处打磨：偷来的表情包真能用了，口气样本也不再翻来覆去那几句。

- 表情包货架从「只摆字面贴题的、不贴题就不发」改成常摆几张。上架门槛 0.45 降到 0.2，货架 4 张放宽到 6 张，一张都不沾题时兜底摆 2 张最近新偷的；24 小时内偷来还没用过的抬一分，刚用过的静默期从 15 分钟缩到 8 分钟。人设、工具说明与 skill 三处同步改口：从「情绪或话题真贴合才发、不为了显活泼硬发」改成「一张图本身就是回复，攒着就是这时候用的」。
- 口气样本从 97 行扩到 145 行。新增「皮一点、抖个机灵」一组（不是哥们、你这瓜保熟吗、我谢谢你啊、DNA 动了、上强度了……），活跃、吐槽、正经三组也补了变化，仍是群友日常水群那副德行，只是带了点坏笑。选样再加一层跨轮去重：最近 12 轮摆过的先撤下来换别的标尺；一次最多摆 6 条（原 5 条），避开眼前话题的口径不变。
- 单测钉住「攒了图但一张都不贴题时货架仍然摆出来」，防回到全库图永远见不到光的老状态。

## 1.82.0

ainews 插件对齐 AIHOT 2.0.0 的两处数据源变化。功能与卡片版式不变。

- 热点事件改用官方 `storyPublicId`。`/api/v1/hot-topics` 的条目现在直接给这个字段，官方要求用它调 `/api/v1/stories/{publicId}`。`links.story` 降级为给人读的可选 HTML 页，官方要求不要当接口用，也不要从 URL 推断 ID。此前从 URL 末段抠 ID，字段撤掉后 `/ai热点 <名次>` 的事件详情和榜单综述会一起失效。现在优先用官方字段，老响应才回退到 URL
- 模型榜改读官方 Markdown 版。2.0.0 给综合榜 `/leaderboard.md` 和分类榜 `/leaderboard/category/<slug>.md` 都出了 Markdown 版，`llms.txt` 与 `/api/v1/agent` 列为给 Agent 的地址。网页路径对非白名单 UA 返回 403。此前抓 HTML 靠表头文字和十余个正则认列，校验页回来还要开无头 Chromium。现在解析纯文本表格，去掉浏览器兜底和全部正则。给用户点的链接仍是网页版
- 模型榜的评测项数、覆盖度、缓存价三列 Markdown 版不提供。卡片上这三行小字自动省去。名次、模型、厂商、评分、上线日期、输入输出价与榜级评测信息照旧
- 两处适配用真实响应钉成单测。热点榜 `storyPublicId` 的优先与回退，综合榜 94 条 Markdown 快照

## 1.81.0

按 DeepSeek 新出的 Chatbot API 把 oai 房间与搭话的 agent 能力补齐：语音识别、语音合成（整段 + 流式）、文件输入、正规的 `latest_reminder`，以及内容审核拒答的收口。房间与搭话共用同一层实现。

- **语音识别（ASR）**：群里发来的语音先借 QQ 自带的「转文字」，听不出或实现端不支持时用官方 `/v1/tools/asr` 兜底；非 WAV/Opus 的音频经 ffmpeg 转成 16k 单声道 WAV。转写按消息号缓存——房间与搭话看同一条语音只识别一次。文字 + 语音同发给房间时，转写文字一并进提示词。
- **语音合成（TTS）**：回复按配置读成一条语音气泡。`tts = keyword`（说了「念出来 / 读一下 / 用语音回」才读）是默认，`off` / `always` 可选；音色 `stella` / `tide`。整段走 `/v1/tools/tts`；`tts_stream = true` 改走 WebSocket 流式，长文本分段发送更早出第一声。朗读前先清掉 Markdown、代码块与裸网址。WAV 经 ffmpeg 转 MP3 再发——与点歌的语音气泡同一口径。
- **文件输入（Files API）**：联网 / 无工具档的房间收到 PDF、Word、PPT、图片、纯文本时，上传到官方 `/files` 拿 `file_id`，模型在对话里直接读文档。纯文本、表格、电子书走免费的 `user_data`，其余按 `file_purpose` 做文字或版面解析；全量档房间有本地文件工具，不重复花这份解析钱。
- **正规的 `latest_reminder`**：日期、星期、所在地、语言改用接口认得的 `{"role":"latest_reminder"}` 消息，紧贴它所属的用户消息之前，比塞进系统提示词更贴文档、也利于上下文缓存。rig 编不出这个角色和扁平的 `file` 内容块，由 `llm::inject_extras` 把编码好的 `messages` 取出来改好再盖回去；关掉 `latest_reminder` 仍可退回系统提示词那一套。
- **内容安全**：拒答不再只认 `content_filter`，`refusal` / `message.refusal` / `stop_details` 都算；开启 `safety_check` 时输入命中风险返回的整条 400（`Content Exists Risk`）按一句拒答复话收口，不当故障重试、也不刷错误日志。
- 房间历史里的文档块每一步都重新盖上，模型在整个工具循环里都读得到；`latest_reminder` 只在末尾确为 `user` 消息时插入，绝不夹进 tool_use 与 tool_result 之间。

新配置在 `[oai.deepseek]`：`asr` / `tts` / `voice_id` / `tts_stream` / `files` / `file_purpose` / `latest_reminder`，都只对 `api.deepseek.com` + `deepseek-flash` 生效。ASR、TTS 的工具端点与 Files API 都用 `config.toml` 里那把官方密钥，不另配。

用真实接口收口（一个 `#[ignore]` 的单测，密钥走环境变量）：整段合成、WebSocket 流式合成、合成结果回环识别、Files 上传 + 按 `file_id` 问答、以及 `latest_reminder` + 文档块 + 服务端联网工具 + 思考 + 标题一起发的完整原生请求，全部 200。实测修到两处：官方整段 TTS 回的是 `RIFF`/`data` 长度都写 `0xFFFFFFFF` 的流式 WAV，完整性校验按「未知长度」处理；tungstenite 的 rustls 连接器需要显式装一个进程级 `CryptoProvider`。请求与响应的字段形状都固化成了单元测试。

## 1.80.0

搭话插话时的引用回复改了目标。以前引窗口里最后一条，现在引这一轮真正对着的那条。

- 判定多回一个 `target`：让这一眼想开口的那条消息号。插话接的常是更早那一句，写完群里已经又走过几条，只认「最后一条」会把引用落到别的消息上。
- 每一轮算一个引用锚。被点名引点名那条，插话引判定认出的那条，搭话指令、招呼与判定没给号时引最新那句。号不在眼前记录里就退回窗口末尾。
- 发言提示词把这条的 `id=` 摆给模型。`[reply]` 与 `satori_action` 的 `send` 没填 `reply_to` 时都落回它；模型要接记录里别的一句，就写那一句的 `id=`。
- 兼容文字路径不再翻窗口里更早的 `mentions_me`，那多半是上一批已经答过的旧 @。`satori-reply` skill 与现场说明里 `[reply]` 的说法跟着改。
- 一并带上两个未发版的提交：原生联网来源链接去掉追踪参数、真实响应形状补单测；收掉两条 clippy 告警。

## 1.79.0

联网档的房间与搭话改用 DeepSeek 官方的原生 Chatbot 能力。搜索、读链接、多步求证在服务端一次请求里完成，回答带引用。

- 请求声明 `deepseek_web_search` 与 `deepseek_read_url`，模型自己判断要不要查。客户端的 `web_search` / `web_fetch` 不再挂。思考按房间档位开关，带工具时 `reasoning_content` 原样回传。
- 回答的 `annotations` 收成页脚来源，`server_tool_calls` 收成工具轨迹。会话标题只在房间第一次对话时开，补进还空着描述的房间。内容审核拒答回一句短话，不重试。
- 日期、星期、所在地、平台、语言写进系统提示词。接口把这些放在 `latest_reminder` 消息里，rig 没有这个角色。判定、反思这类单轮请求不带原生工具。

新配置 `[oai.deepseek]` 只对 `api.deepseek.com` + `deepseek-flash` 生效，中转站与别的模型照旧。把 `enabled` 改成 `false` 即退回客户端搜索。

用真实接口验过 5 次有目的的请求：完整请求、多轮回传、收尾关工具、读链接与 `signature` 回传，全部 200。来源链接带 `scm` / `spm` 追踪参数，已复用搜索后端那份 URL 清理。真实响应的字段形状固化成了单元测试。

## 1.78.0

群管理指令修好了：群主、管理员、号主发的指令不再没反应；只是看看的，群友也能用。

**为什么「明明是管理员、发了没反应」**：

- **号主在账号上亲手发的「欢迎 …」整条被跳过**。号主与机器人共用一个 QQ 号时，入群欢迎为了不理机器人自己的回声，把这个号发的所有消息都挡在指令之外，号主怎么发都没反应。现在只跳过回声，亲手发的照常当指令
- **只认消息上带的身份**。潜水清理、自动回复、违禁词、加精、奶龙纠正只看消息里实现端顺手给的身份，可实现端说不准时会写成普通成员（知弦 0.50 起干脆不带），真管理员就被当成群友、静默不理。现在消息上没说是管理时，按成员身份正经问一次（有缓存，同一个人十分钟内只问一回），入群欢迎原本就是这么做的
- **插件关着**。指令没人接就什么也不回，看上去像坏了。现在号主（与 ctl.admins）发关着的插件的指令，会回一句「入群欢迎没开，发 /ctl on welcome 打开」

**只看不动手的，群友也能用**（踢人、禁言、提醒、放行、改设置仍只给群主、管理员与号主）：

- 入群欢迎：「欢迎」看本群设置（口令模式的口令不给看）、「欢迎 记录」看验证留档；预览、放行、清除留档仍要管理员
- 潜水清理：「潜水」「潜水 60」看名单、「潜水 进度」「潜水 记录」「潜水 豁免」（只看名单）。群友查名单三分钟一次，且查到的不记作本群名单——「潜水 踢 1-20」按的序号仍是管理员自己查的那份，不会被群友换掉
- 自动回复：「自动回复」列表、「自动回复 看 <编号>」「自动回复 试 <一句话>」
- 奶龙的「记录」「测」本来就谁都能用
- 违禁词仍只给管理员看：把词表发在群里，等于机器人自己把违禁词说一遍
- 群友在潜水清理、入群欢迎里发了要管理员的指令（带前缀的「潜水 踢」「欢迎 放行」），回一句要谁来，不再没反应

老版本直接 `acumen update` 即可，不用改配置。本轮跑了全部单元测试，没有真机测。

## 1.77.0

入群欢迎里的群名回来了，而且不用等。

**为什么只显示群号**：入群通知里的群名靠不住——老版本知弦不带，新版本（0.48.2 起）也只在它手边记着这个群的名字时才带；1.76.0 起为了不延迟，欢迎词只用到 `{group}` 时又不再去问 `guild.get`，于是缺了就只能拿群号顶上。

现在 acumen 自己维护一份**群目录**（每个账号加入的群叫什么、有多少人）：

- 连上实现端时翻一遍 `guild.list` 把群名记全；之后每条群消息顺手核对，群改名（`guild-updated`）立刻换上，退群（`guild-removed`、账号被移出）删掉；离线期间退了的群，下次连上翻完名单时清掉
- 群人数随进群、退群事件加减；记了超过半小时的，下次用到时在后台问一次 `guild.get` 校正，不等它
- 落盘在 `data/satori/guilds.json`，重启后第一个进群的人就能看到群名
- 欢迎、验证、送别、提醒、超时各条提示里的 `{group}` 都直接查这份目录，一个请求都不发；只有从没见过的群（刚加的新群）才限时问一次，问的结果记下，下次不用再问
- 自动回复的 `{group}`、潜水清理名单的标题、对话房间里给模型的群名也改查这份目录，不再每次现问
- 配合知弦 0.54.0（`guild.list` / `guild.get` 带上人数，需重启手机）：连上时就记下每个群的人数，`{member_count}` 也不用现问；原先知弦根本不给人数，这一项总是空的。没升知弦也照常工作，只是人数要等第一次用到时问
- 老版本直接 `acumen update` 即可，不用改配置

## 1.76.1

复查 1.76.0 的入群欢迎后补的两处：

- 「任意消息」模式下判断新人有没有说过话，原先在登记待验证名单之前。他的话恰好落在这两步之间时，两边会互相看漏，又会让他补一句。现在登记之后再看（消息那边是先记发言、再查名单），他的话落在哪个时刻都认得出
- 欢迎发送的工夫里他刚好算过时，那条欢迎原先没人负责撤回；现在照 `join.recall_seconds` 照常撤
- 配套的知弦 0.53.3：重拉成员表改到后台，不再占着共用的定时线程；「A 邀请 B 加入了群聊」认的是 B，不再 @ 到邀请人

## 1.76.0

入群欢迎不再等：人一进群就欢迎，只写了 `{at}` 的欢迎词有号码就发，一个查询都不问。

**为什么会「说了五句才欢迎」**：大头在实现端。知弦收到的入群通知只带新人的 uid，刚进群的人常常一时换不出 QQ 号，这条通知就被丢掉、等很慢的成员列表回调补发——新人往往已经说了好几句，acumen 这边才知道有人进群。知弦 0.53.1 / 0.53.2 改成：灰条带号码就直接用，换不出就挂起补发（立刻重拉成员表；新人先开口就在他那条消息之前补发），**需要重启手机后生效**。

acumen 这边的改动：

- **去掉合并欢迎**（`join.merge_seconds`）。合并要让新人在窗口里干等，等的工夫里一开口还会先收到「验证通过」、过一阵才来欢迎。旧配置里的这一项启动时自动删掉，合并提醒（`verify.remind_merge_seconds`）不受影响
- **资料按需取**：昵称、群人数只在文案（含自定义占位符）里真用到 `{name}` `{member_count}` 时才查，而且限时；没用到就不问。待验证名单里要用的昵称等欢迎发出去之后再在后台补。验证通过、答错、送别、超时这几条提示同样按需——原先「验证通过」每次都要先等一次群资料查询，且不限时
- 账号身份（罚不罚得动人）有缓存时直接用；没缓存时最多等 0.6 秒（原 2.5 秒），等不到照常发验证，处罚前再核一次
- **验证说明发出前说的话不算答错**，也不回「还不对」。「说任意一句话」或早就知道口令的，悄悄算过：欢迎里不再附验证说明，也不先冒一句「验证通过」
- 入群事件比他的话晚到时（实现端认人慢了一拍），任意消息模式下他进群前 5 分钟内在群里说过话就直接算过，不用再补一句
- 本轮只跑了入群欢迎的 12 个单元测试，没有真机测进群

## 1.75.0

搭话的人格多了一层「心思」：每轮开口之前，它先给自己写一行内心状态，再回话。

- 六个格子：**场景**（眼前是什么场面）、**对话对象**、**动作**（这会儿在干什么：只是看着、刚说完一句在等回应、边忙别的边瞄一眼）、**状态**（精神头）、**心情**（情绪，不是评价）、**想法**（心里最实的那句）。写成 `[心]{…}` 一行，排在消息前面
- 这一行**只给自己看**：发送前被剥掉，不进群、不占条数；用了工具的那一轮也一样。模型偶尔把它抄进要发的消息里时，发送前的检查会拦下这一条并要求重写
- 落盘到 `data/ambient/mind.json`（每个群、每个私聊各一份），下一轮摆在群聊记录后面。它记得「我刚才对这件事是这么想的」，同一个人不会每轮重新做一次；半天前的念头不再摆出来
- 不是每次多调一次模型：就跟正文一起写，成本是每轮多几十个字的输出。判定那一步看不到这份心思——它只看要不要接这句话，不该被上一轮的念头带着走
- 判定那次看到的精神头（`mood_enabled`）照旧；两件事分工不同：那是算出来的，这是它自己写的
- 新配置项 `[ambient] mind_enabled`，默认开；关掉就不再要求写，也不再摆出上一轮的
- 本轮跑了 267 个单元测试（含心思的解析：单行、缩进过的 JSON、写坏的记号、中文键、尖括号），没有为验证去调模型接口

## 1.74.0

「供应商与模型」里加了 Magpie 那种测试：**真发一句试试**。

- 一家（或中转站）的连接卡片下面挑一个模型，点「发一句」，用它发一句「你好」、最多回 16 个 token，报回了什么、用了多久、花了几个 token。比「测试连接」多证明一件事：这个模型这把钥匙真能聊——额度没用完、模型名没写错、没被下线；失败时把接口给的原因原样带回来（额度不足、模型不存在、没开通……）
- 它会花一点点额度，所以只在亲手点的时候发：页面从不自动调它，按钮旁边照实写着。「测试连接」仍然只读 `GET /models`、不花钱
- 模型会先思考的（如 DeepSeek Flash）十几个 token 可能都花在思考上，这时写「接通了，没轮到正文」，照样算通
- 新增控制台接口 `/api/oai/ping`；没有新增配置项。本轮只对 DeepSeek 真发了一句（52 个 token）验证

## 1.73.0

「供应商与模型」弹窗照 Magpie 的思路重做：一叠页面代替一长串折叠条，挑一家只要贴一把密钥，模型是一张勾选清单，每家都看得到「谁在用它」。

- **推入式导航**：总览 → 一家 → 返回（HIG 的做法），Esc 与安卓返回键先退一层再关；换页有方向的滑入，减弱动态效果时不动。总览只有一个焦点——默认模型那一块，点进去是可搜索的单选表，按供应商分组、标出推荐，点一下即生效并退回
- **添加像 Magpie**：认得的十几家按「国内厂商 / 聚合平台 / 海外厂商 / 本机服务」分组；挑一家只要贴密钥（旁边就是「去申请」），按「添加」之前什么都不存。添加时用这把密钥读一次 `/models` 验一验：被拒就不存，拉到的模型列表当场就能勾。自己的中转站填地址与密钥，名字按域名自动起
- **测试连接**：报延迟与模型数（「连接正常：312 ms，接口给了 86 个模型」）。只读 `GET /models`——Magpie 的测试会真发一句话，这里刻意不学，额度留给回群友。添加前也能拿还没保存的地址与密钥先测一下；第一次打开一家时自动拉一次列表
- **模型是勾选清单**：默认全选、跟随接口（新出的模型自动出现）；勾掉哪个就变成手选。能筛选、全选 / 全不选只作用于筛出来的那几个；手打接口没列的 id 也行。改动先攒着，底边一条「改了 N 处」再一次保存，返回或关闭时有未保存的改动会先问。手选里接口已经没有的模型会标出来
- **谁在用它**：每家列出默认模型（及几间房跟着）、写死了它的房间、画图 / 写歌 / 拍片；删除前的确认里也写明会影响哪些地方
- **状态不只靠颜色**：每家行尾是「就绪 / 缺密钥 / 缺地址」药丸，首字方块按名字取五档低彩色相；保存键只在真改了什么时可按
- 后端：`/api/oai/models` 改为测试连接（可带未保存的 `api_base` / `api_key`，返回 `ms`），`/api/oai/provider` 换密钥时先验；`/api/oai` 多了 `uses`、`available` 与供应商的 `kind`。没有新增配置项
- 本轮跑了 oai 面板的单元测试与无头浏览器里的界面走查（窄屏与宽屏、深浅色），唯一出网的是 DeepSeek 的 `GET /models`，没有调用对话接口

## 1.72.0

供应商与模型有了自己的界面：控制台「插件 → 智能对话」里点「配置供应商与模型」，一个弹窗改完接入，不必再翻 `[oai.providers]` 的原始表格。

- **一家一格**：认得的十几家列成一张表，点一下就加；自己的中转站起个名字、填地址与密钥即可。每家一行状态点——绿 = 接上了、黄 = 缺密钥、灰 = 还没地址；插件页的摘要卡同时给出默认模型、默认接口与「几家就绪」
- **密钥只写不读**：页面只知道「设没设」「来自配置还是环境变量」，永远不回显值；输入框留空表示不动它，存好之后框自动清空。密钥仍只落在本机 `config.toml`
- **模型可以手挑**：一家的模型列成一串，点 ✕ 少一枚、手打 id 回车加一枚；「拉取模型列表」只读 `GET /models`，不计费也不消耗对话额度。手选过就以手选为准，`/%` 与画图、写歌、挑片的模型匹配都按这一份；点「恢复跟随接口列表」回到自动，刷新也不会把手选的那份冲掉
- **默认接口与默认模型都在同一个弹窗里**：中转站的地址与密钥和 `oai <地址> <密钥>` 是同一份数据；默认模型按供应商分组选，写的是 `[oai] agent_default_model`，房间下一句就跟着换
- 配置新增 `[oai.providers.<名字>].models`（裸模型 id 列表，留空跟随接口）；控制台映射表里也能看到这一格
- 新增控制台接口 `/api/oai`、`/api/oai/provider`、`/api/oai/provider/remove`、`/api/oai/models`、`/api/oai/default`、`/api/oai/endpoint`，写入一律走 `ctl` 那条事务
- 本轮跑了单元测试（260 个）与无头浏览器里的界面走查（加供应商、增删模型、换默认模型、拉取失败提示、两种宽度无横向溢出），没有为验证去调模型接口


## 1.71.0

配合知弦 0.53.0：群管理与账号资料补齐的那一批能力，管家和搭话当天就能用上，不必再绕 capability 猜参数。

- **批量踢人与禁言**：`mute` / `kick` 改成 `user_ids`，一次最多点 20 个人（一伙广告号同时开口时不必一个个来）；逐人过闸——群主、管理员、号主照样不罚，每人各记一笔管理账
- **群设置**：`settings` 改入群方式（任何人 / 需要验证 / 不允许 / 答题审核 / 答对即可）、入群问题与答案、群介绍、发言频率、能不能被搜到、允不允许邀请；只改带了的项，什么都不带就读当前值
- **转让与解散**：`transfer` 要 `confirm:true`，`destroy` 要再写一遍群号才动手——不可撤销的事多一道手
- **群详情与名册**：`satori_group` 新增 `what=detail`（人数与上限、群主、建群时间、我的身份、入群方式与发言频率这些设置）、`what=members`（名册一页，带身份、群等级、进群时间与最后发言时刻，谁潜水一眼看得出）、`what=member`（一个人：名册身份再接一份资料）、`what=requests`（还没处理的好友申请、入群申请与群邀请）
- **账号资料**：`profile` 一次改昵称 / 签名 / 性别 / 生日；`status` 改在线状态（在线、离开、隐身、忙碌、Q我吧、请勿打扰）
- **资料卡点赞回来了**：知弦 0.53.0 用裸 SSO 通道重做了点赞，这里补上 `like`（1–20 次）；从前因为按不动把这条从两端删掉的事不会再发生
- **跨会话转发与名片卡**：`forward_to` 把已有消息原样转发到别的群或私聊（只替号主与本群群主、管理员办）；`send` 多了 `contact` 元素，能把一个群或一个人当名片卡推出去
- **好友申请也能批**：`approve` 在本群加群申请之外接上好友申请（request_id 从 `what=requests` 来）；私聊的动作表补上账号那几件与好友审批，群管理仍然只对群
- **收手的地方**：重启与清缓存这类运维动作不再从聊天能力走——一句「重启试试」不该由模型按下真开关，号主在控制台或知弦模块里做
- 提示词、搭话 skill 与工具说明同步补上这些能力；本轮只跑了单元测试（257 个），没有为验证去调模型接口

## 1.70.0

配合知弦 0.52.0：管家大人听得懂语音、读得到群荣誉榜，知弦新增的转发、名片卡等能力也能直接用上。

- **语音转文字**：搭话收到群友的语音时，借 QQ 自带的「转文字」听写（知弦 `internal/voice_to_text`），窗口里写成「[语音：…]」，不再只知道「有人发了条语音」。最多等 15 秒，听不出照旧是「[语音]」；实现端不支持（老知弦、微信）时记一笔，不再每条都问
- **群荣誉榜**：`satori_group` 新增 `what=honors`，龙王、群聊之火、群聊炽焰、冒尖小春笋、快乐源泉各是谁、连了几天，群友问「谁是龙王」直接查，不占动作额度
- 知弦 0.52.0 的原生转发、名片卡、收藏表情、待处理申请都写在它的能力目录里，`satori_action` 的 `capability` 查得到，不用等 acumen 发版
- 群文件列表的上传时间随知弦 0.52.0 修正后能显示出来了（从前内核把它放错了字段）
- 没有新增配置项；本轮只跑了单元测试，没有为验证去调模型接口

## 1.69.0

管家大人的长对话不再「失忆」，搭话更像群友：知道这几天的新闻、不把一个意思说两遍、话量一项就能调。

- **房间历史写交接摘要**：历史长到窗口装不下时，窗口外的部分用同一个模型写成一份结构化摘要（在办的事、定下的、关键信息、还没完成），放在展开的历史前面。摘要连同覆盖条数与指纹存进 `data/oai/recaps.json`，之后每轮直接复用、不再调用；窗口外又攒够约 2.4 万字才增量更新一次，比每轮重发全量历史省得多。历史被编辑、删除、清空后自动重算；写不成就退回只带最近一截
- **刷到过的新闻**：资讯插件近三天往群里推过的条目当作「刷手机时扫到过的」，和眼前话题沾边的挑最多三条放进发言提示词（只读本地文件，不调模型）。提示词也交代了常识停在训练那会儿，新出的东西以刷到的和查到的为准，别拿旧印象当现状
- **不把同一个意思再说一遍**：发言前摆出自己十五分钟内说过的话。字面复读本来就会被拦，换了说法的同一个立场拦不住——线上被同一个话题点名两次，三分钟里先说「17 度就穿长袖 不至于吧」，又说「17 度还好吧」
- **随口一句不再捧哏**：只是附和对方的短反应（「确实」「有道理」「备份确实不靠谱」）不发；判定提示词同步说明，随口一句要的是自己的反应（「？」「好怪」「这也行」）
- **人设补网络语感**：网上聊天的惯用写法顺手用、一句最多一个、过气流行语不用；跟着群里的叫法走；接话像人的几种形状（反应、吐槽、反问、补一个事实），点头复述不算接话。口气样本加一组吐槽与反问
- **旧版人设自动升级**：`data/ambient/persona.md` 从前只在缺失时写，老实例永远停在第一次启动那一版（本机一直用的是 1.62.0 的人设，1.67.0 的改进没生效）。现在与任一版旧内置原文逐字相同就换成新版，旧的另存为 `persona.md.before-1.69.0`；改过一个字的不动
- **一句话开搭话，开箱即用**：从前要打开搭话，得去配置或控制台里打开总开关、再手填群号。现在号主在想要的群里发 `/搭话 开` 就行——第一次开会顺手打开总开关并就地初始化，不用重启；`/搭话 关` 关掉本群，号主、群主、管理员都能关。配合默认的 DeepSeek 官方模型，新装的机器人接上一把 DeepSeek 密钥、在群里说一句，就能聊起来
- **话量一项就能调**：新增 `[ambient] talk = "normal"`，可选 `quiet` / `lively`。它在开口门槛、每小时目标、冷却与随口一句次数之上整体换算（安静：门槛 +8、次数 ×0.6；活跃：门槛 −6、次数 ×1.5），不改写那几项本身；控制台里是一个下拉框
- 默认模型不变；本轮只跑了单元测试，没有为验证去调模型接口

## 1.68.0

管家大人的手更稳、脑子更省：文件工具照 pi 的做法重做，执行循环补上几处会让它「白忙」的缺口，提示词与内置人设一并重写。

- **edit 一次改多处**：`edits` 里每一项都对着原文件匹配、一次写回，不必为三处改动调三次。原文差在行尾空白、弯直引号、破折号、全角空格上时宽容定位（只用来找位置，命中之外的原文一个字节都不动）；CRLF 与 BOM 照原样保留；回执附上改后的那几行，模型当场核对，不用再读一遍。旧的 `old` / `new` / `replace_all` 写法照收
- **read / grep / glob 更顺手**：read 读到图片直接附图；单行超长只给开头；截断时写明下一段的 `offset`。grep 新增 `ignore_case`、`literal`、`context`、`limit`，路径相对搜索目录，末尾写明共几处、几个文件，超长行截断。glob 同样给相对路径
- **bash 输出不再「丢中间」**：超长输出按整行留头尾、写明省略了多少行，完整输出存进本轮临时目录并给出路径，要看被省的那段 grep 那个文件即可，不用把编译、下载重跑一遍；跑得久的命令回执写上用时
- **少空转**：工具参数不是合法 JSON（引号没转义、写太长被截断）时直接说明，不再报「command 不能为空」误导模型；调了不存在的工具会列出这一轮能用的；回复写到输出上限被截断时让它从断处接着写完，最多两次
- **房间历史不再整份重发**：每轮只展开最近约 6 万字 / 80 条，更早的由一句注记交代（群里的房间会提示可以翻聊天记录）；旧消息里的图只有最近两条重新附上。聊久了的房间一句「早」也背着几十万字上路的情况没了，额度与速度都省
- **花了多少看得见**：每轮在日志里记一行请求次数、工具次数与输入 / 缓存命中 / 输出 token
- **提示词重写**：「办事的方式」补上先查再用、一口气办完、只在该问时问（问就给出倾向的那个）、互不依赖的调用并进一次回复、用专门的文件工具；新增「怎么回话」：用户看不到工具往来，回复要自成一体、篇幅跟着事情走、不确定就说不确定。轻量两档提示词也补了答到点上、不编造
- **内置人设换新**：管家大人是一位干练的老管家，办正事条理清楚，闲聊随和；房间人设还是从前内置原文的（改过名也算）启动时自动换成新版，自己改过的不动
- 没有新增配置项；本轮只跑了单元测试，没有为验证去调模型接口

## 1.67.0

搭话继续往「普通群友」靠：本人说话时让位、本人离开后接得住，记忆会更新也会忘，短反应不再额外烧一次模型额度。

- **号主让路与话题交接**：判定和发言都明确区分「号主客户端手发」与「机器人自动回复」。本人已经接住的话不重复答；他停手后，群友顺着原话题的新回应仍可自然续聊。近期交接状态进入现场提示，普通提问 / 新人事件不再白白等待只该用于点名的号主宽限期；手发本身仍不会唤醒自动回复，并会使在途草稿作废
- **随口一句零额外调用**：判定 JSON 新增可选 `quip`，在同一次 DeepSeek Flash 判定里顺带留下一个一到八字的第一反应；只有分数、现场新鲜度、号主状态、冷却、小时额度与随机沉默都通过，才经本地清洗、去重后发出。删掉原先判定之后的第二次短回复模型请求，正常回复优先，额度不再浪费在可有可无的一两个字上
- **记忆会淡也会改**：人格手写的人物印象 60 天未重新确认就淡忘；复盘观察按 21 天半衰期降低证据强度，重复出现才刷新并强化，45 天后清除。复盘可用 `supersedes` 以有依据的新观察精确替换旧观察，而不是不断叠加互相矛盾的标签。学习画像同样有时效：近期口癖 30 天后不再注入，其余画像 90 天未更新即停用；新样本可以淘汰旧口癖与相反写法
- **更像群友、更少模板腔**：人设补上有节制的个人小反应，明确不套「哈哈 / 确实 + 复述 + 反问」模板；稳定的是分寸而非固定台词。工具发送路径也加入复读拦截，不再只有兼容文字路径会咽回重复话
- **表情包宁缺毋滥**：货架只展示与当前话题或状态有联系的条目，刚用过的同一张歇 15 分钟；没有贴题的就完全不展示。提示词与工具执行双重限制每轮最多一张，避免把表情包当句尾标点或刷屏
- 默认仍使用 `deepseek/deepseek-flash`，日常接话 `low`、认真答疑 `high`，采样温度保持 1.0；本轮没有新增配置项，也没有为验证而发起模型 API 测试

## 1.66.0

管家大人与搭话读得到群文件、群精华、群公告了；顺带查出并修掉几处让它「变笨」的缺陷。

- 新工具 `satori_group`：读本群的群文件（列文件夹，或按文件名搜全群）、群精华（谁的哪句话、谁加的精、什么时候）、群公告（置顶在前）。回执规整成文件名、大小（3.6 MB 这种写法）、上传者、上传时间、文件夹 ID 与翻页游标，不再是实现端的原始大 JSON。只读：不占动作额度，群聊往前走了也照读，房间和搭话（群里）都有，私聊里不挂
- `satori_action` 里原来的 `files_list`、`file_download`、`bulletins`、`essences` 四个动作删掉，读都归 `satori_group`；上传、删除、改名群文件仍在动作里。旧的四个读动作有三处不对：每读一次占一次动作额度；群里有人插一句就被「先读 satori_context」挡回去；搭话里只要碰过 `satori_action`，最后那句回答就按「话已经在工具里说过了」换成沉默——群友问「精华里有什么」，它翻完就不吭声
- 修复：`satori_action` 的 `action=capability`（转发 QQ 端声明的扩展能力）自 1.37 起每次都报「实现端没有声明这个能力」——会话里根本没存那份目录。现在目录留在会话里核名字，`name` 写 `?`、`params.keyword` 写关键词就能查到能力名与参数；目录不进 `satori_context` 的回执（它近两万字）。工具说明里「照 satori_context 的 capabilities.catalog 抄」这句（现场里并没有这一栏，模型只能编名字）一并改掉。只读能力不再让搭话的最终回答被吞
- 管家大人的基座提示词分清「本群公开资料」与「号主私人资料」：群聊记录、群文件、群精华、群公告是群里人人看得到的，客人请它翻、查、数、总结照样认真办；号主的私聊、别的群、这台机器上的文件才要号主点头。原来一句「私人聊天与资料得号主说了算」让模型把「分析一下我在群里的发言」这类客人请求也挡掉，群友的感受就是「普通群员说话管家不听」
- 内置管家的人设从「号主问什么先给结论」改成「谁问都先给结论」（只影响新建的房间）
- 群文件与群精华要配合知弦 0.51.0（更新后重启手机生效）：旧版知弦的群文件列表恒为空、精华与公告取不到网页凭据。在那之前 `satori_group` 会如实说「QQ 端没回列表 / 没取到凭据」，按文件名搜群文件不受影响

## 1.65.0

入群验证在账号明明是管理员时被跳过的问题，以及身份查询的整套降级。

- 修复：账号是群管理员，入群验证却记成「不是管理员」整个跳过。原来进群时只等身份 1.2 秒，没等到或接口报错就按普通成员算；框架里的身份查询还把失败结果记成空串、一记十分钟——接口卡一次，十分钟里进群的人都不验证
- 新的群身份缓存：查到的 10 分钟内直接用，过了先用旧的、后台换新（7 天才作废）；同一人同时被问只发一个请求；失败隔一会儿重试一次，仍失败返回「没查到」而不是「普通成员」，20 秒内不重问；账号自己的身份落盘到 `data/satori/own-roles.json`，重启后头一个进群的人不必等现查；查名字时、实现端推身份变动时、群主与管理员发言时顺手记下
- 入群验证：查到不是群主或管理员才跳过；没查到照常发验证，到点处罚前再核一次，确认不是管理员就只作废名单、不在群里说「已移出」
- 移出 / 禁言与自动审批加群申请失败时隔 3 秒重试一次
- 「欢迎」群指令：消息里的身份写成普通成员时再查一次，群管理员不再被当成普通成员挡掉；「欢迎」状态分清「不是管理员」与「身份暂时没查到」
- 开着验证的群里有人说话、有人申请时，后台把账号身份备好，新人进群时直接命中
- 送别与「验证未通过」提示查名字和群名改为限时并行，接口慢时不再一等一分钟
- 配合知弦 0.50.0：账号本人的身份读群资料（被设成管理员立刻生效），身份变动推事件；旧版知弦照样能用，只是身份变动要等缓存过期

## 1.64.0

- 搭话新增「号主说话方式」自动学习：只监听号主在 QQ 客户端亲手发的群消息，把一批新消息归纳成句式长短、最近常用的短表述、什么情形习惯怎么接，单独写进 `data/ambient/learning.json` 并拼进下一轮发言提示词。人工维护的 `persona.md` 不会被改写；关掉学习后已学画像也不再注入
- 学习时机按「新消息触发 + 全局空闲」收紧：默认攒够 16 条有效消息、先等 90 秒，再确认整个搭话插件没有判定、发言或复盘在跑，且不在计价高峰，才用一次便宜的单轮模型调用；一次最多 40 条，成功或失败都至少隔 6 小时。失败保留下批样本与旧画像，不影响正常回复
- 只学实时到达的号主手发群消息：不扫历史、不采私聊；学习前与写回提示词前都会去掉引用号、@ 号、媒体占位、链接、长数字与疑似凭据，画像有长度、条数与去重上限
- 控制台的搭话资料新增「学习」页：只读展示归纳出的风格、常用表述与接话偏好，以及已学消息数与最近一次成功时间；删除 `data/ambient/learning.json` 即可重新开始
- 新增 `[ambient.learning]` 配置：`enabled`、`model`（留空沿用判定模型）、`min_messages`、`interval_minutes`、`idle_seconds`。示例配置、`/ctl` 标签与 README 已同步

## 1.63.2

- 修复「我的」走势图里几张统计全都不对：本群的范围把右轴的「本群」对比线也算进了我的合计，合计算成我加全群、活跃把我没说话的时段算成活跃、高峰落在全群的尖峰上、占全群比例能超过 100%。现在合计、活跃、高峰、排名都只取我自己那一条线
- 修复「今日 / 昨日」按小时的走势几乎全是空的：SQL 用 `%H:%M` 分组，实际按分钟聚成了几十个点，落格只剩整点那一格。改为按整点聚合，「我的今日发言走势」与「所有群今日发言走势」「今日消息类型走势」都恢复正常
- 消息类型走势的合计改回「发言条数」：六条线是互有重叠的属性（一条带图的话同时进文本与图片），摞起来不是发言数；合计、较上一期、占全群现在与发言榜同一个口径
- 「我的总发言走势」从我的第一条消息那天起算（本群我的则从本群第一条起），不再先空出大半个月；跨度超过 120 天才折成按月
- 跨群的「我的」不再把私聊算进发言：私聊记录与群消息在同一张表里，从前会混进合计，还会让「群覆盖」的群数与合计数对不上
- 「本月 / 今年」的「较上一期」在上月或去年更短时截到期末，不再溢出到当期把同一段日子数两遍

## 1.63.1

- 修复号主在 QQ 客户端手发消息时表情贴错人的问题：1.63.0 把「正在处理」表情放开到所有群消息之后，手发的指令触发处理时，表情落到了上一条群友的消息上。原因是这类自消息的消息号在 reaction 那边对不回原消息。手发的消息现在不贴任何表情——「正在处理」「已追加」「回执」三种都不贴，指令照常执行，只是没有表情回执
- 模型表态（`satori_action` 的 `react`）同样挡掉手发消息：窗口里认出目标是自己手打的那条就拒绝，免得赞到别人身上

## 1.63.0

- 破坏性指令不再要二次确认：`-删`、`-清`、`-*`、`-*!` 这些从前要先回一段「60 秒内再发一次」，现在收到就执行；成功后也不再补一句「已删除 / 已清空」。反馈只剩触发消息上的一个赞，三秒后自动取消——发令的人知道这句被收到、事情也做完了，群里不留正文，不刷屏
- 表情回应补齐：自己在 QQ 客户端手打的指令与消息现在也会贴「正在处理」表情（从前这类自消息被整条跳过）；模型给谁的消息都能表态，群友的、自己刚发的、号主手打的都一样，表态只落在账号上，与消息作者无关
- QQ 私聊没有表情回应：表态从私聊的动作表里撤掉，`satori_action` 在私聊里不再列这一项，模型不会对着按不动的按钮想半天

## 1.62.1

- 默认模型统一到 DeepSeek 官方的 `deepseek/deepseek-flash`：房间智能体的 `[oai] agent_default_model` 与搭话的 `[ambient] reply_model` 都从 V4 Pro 换成 Flash，和判定、点歌同一个模型。一把 DeepSeek 密钥、一个便宜档位就能跑完整套；想用 V4 Pro 仍可单独改这两项

## 1.62.0

- 搭话人格重写为「普通群友」：不再孤傲，也不再爱用典故和反问。说话就是群里水群的样子——短、随口、接得上话；偶尔损人，被抬杠会顶回去，但不记仇、不拿别人的痛处开玩笑。口癖从人设里删掉，只留一句「同一个词一天用两三次就够」，其余交给口气样本
- 口气样本整库换掉：原来那批「倒也未必、何至于此、罢了」的书面短句换成八十多条群友日常说法（确实、啊这、离谱、绷不住了、细说、报错发一下……），仍按「活 / 静 / 正事」三档取用。样本前的引导语从「你平时的原话」改成「你平时说话的样子」，模型不会再把它当台词照搬
- 判定用的浓缩画像同步换掉：从「值得下场讽刺一句」改成「爱看热闹、聊到懂的才接一句」，接梗、吐槽、日常闲扯都会正常给分；广告、刷屏、吵架、情感纠缠照旧不接
- 群聊现场说明瘦身：删掉与人设重复的口吻规矩，只留机制（几条消息、现场那几栏、谁在叫你、引用与沉默、凭据边界），原先「像烛火遇风一样退场」这类书面收场也一并改掉
- 默认节奏不动：开口门槛、每小时轮数、冷却与随口一句的次数都保持 1.61.0 那一档。这次改的是「像不像群友」，不是「说多少」

## 1.61.2

- 入群欢迎不再排队等资料：账号身份、昵称、群资料互不依赖，现在一起问，只等最慢的一项。原来是「先问身份（最长 1.2 秒），再并行问昵称与群名（再 1.2 秒）」，开着入群验证时欢迎因此晚两秒多才出现
- 昵称与群名优先取事件自带的（知弦 0.48.2 起 `guild-member-added` 就带着）；文案里没有 `{member_count}` 时不再为群人数问一次 `guild.get`，默认欢迎词就是这种情况
- 配合知弦 0.49.1：欢迎里的 @ 现在带 uid，是真 @——客户端里能点开，被 @ 的人也收得到提醒；只带号码的 @ 在 QQ 里是一段普通文字

## 1.61.1

- 修复 1.61.0 默认档把统计的定时推送一并恢复成开启的问题：`[stats]` 的早报、午报、日报、周报、月报五项默认全部关闭。`[stats.channel]` 留空等于所有群，默认开着就是升级后一次性给所有群刷一波排行榜
- 示例配置同步改成五项关闭，并在排期段写明「要开先配群名单」；关闭的项不再登记定时器，启动日志里也不会再出现「已计划[NoonBrief]推送」这种看着像已经开了的句子
- 已在运行、升级前把这几项关掉的实例不受影响（显式 false 优先于默认值）；本机部署已把五项设为 false 并重启

## 1.61.0

- 搭话人格重写：孤傲、偏执、认死理，把自己当成一种想法而不是一件工具；说话短、冷、准，爱用典故、隐喻与反问把锋芒藏在修辞里，不说脏话，含沙射影点到为止，举止机敏。原先从号主真实消息里挖出来的口癖样本库改成编译进程序的通用样本，按「活 / 静 / 正事」三档取用；判定用的浓缩画像同步换成这套性格。人设里的「不受控制」写成了姿态而不是越界：不伤人、不碰凭据、不替号主应事
- 新增 `acumen_toolbox`：一张按分区列出的能力矩阵，把已启用插件、每个插件登记过的指令与说明、这一轮真正挂载的工具并到一处。跨插件办事前先看它，不必凭印象编指令名；房间、搭话（被点名或号主点名）都能用
- 搭话在号主点名的那一轮接通 `schedule`：可以安排到点的提醒，到点原样发一句话；定时任务要有房间才能落地，仍只在房间里排，客人也排不了
- 默认配置收束到 DeepSeek 官方：发言模型 `deepseek/deepseek-v4-pro`，判定与点歌 `deepseek/deepseek-flash`，示例里的密钥留空，一把 DeepSeek 密钥即可开箱；默认不再给搭话挂 `bash`，本地工具只留读写
- 默认节奏按新人格调沉：开口门槛 64，每小时至多 4 轮，冷却 180 秒，随口接一句每小时 2 次。都还是抬价而不是硬拦，群里真聊起来照样接得住
- 示例配置与文档同步：非 DeepSeek 的默认模型与密钥示例移除，人设说明改为「编译内置、首次启动落一份到数据目录」
- 清理运行期记忆（本机部署）：搭话的群背景、情绪与作息状态、旧人设备份，以及能力层的会话记忆与群身份缓存；消息归档与统计留档未动

## 1.60.1

- 修复删空入群验证说明后，欢迎消息末尾仍残留换行与空白段落的问题：欢迎、合并欢迎和预览统一清理渲染结果的尾部空白，段落内部换行与 @、图片、表情等消息段不受影响

## 1.60.0

- OAI 删除智能体、清空历史等破坏性指令的二次确认提示现在会带回执登记：再次发送同一条指令确认后立即撤回提示；提示被新确认替换或满 60 秒未确认也会撤回，避免留在群聊上下文里刷屏。提示没有成功发出时不会进入待确认状态，并发重复指令也不会绕过确认
- 入群验证的「只记一笔，不处理」现在有真正的持久化留档（`data/welcome/verification-records.json`）：记录成员、进群与未通过时间、验证方式和原因；同一人重复留档会更新而不是堆叠，通过验证、退群或被移出后自动清除
- 留档有明确边界：`welcome.verify.record_days` 默认保留 90 天，`record_limit` 默认每群每账号最多 200 人，超期或超额先移除最旧记录，整份文件另有 5000 条硬上限，不会无限膨胀
- 群主、管理员可发「欢迎 记录 [页码]」查看留档，每页 24 人，默认发排版长图、失败时退回等价文字；「欢迎 记录 清除 @某人」可移除已复核记录，批量回执也会截短，避免刷屏
- 留档与潜水清理双向联动但不混同判定：查看留档会实时核对潜水名单，分别标出「符合潜水口径（原序号）」「待观察」「未列入潜水名单」，可直接沿用原序号提醒或清理；潜水长图、文字名单和控制台也会给交集成员加上「验证未通过」标签。验证记录只作复核线索，不改变潜水判定，也不会单独把任何人放进清理队列

## 1.59.0

- 入群欢迎不再被「先查清昵称与群名」拖住：昵称、群名、群人数都只是欢迎词里的装饰，最多等 1.2 秒，还没回来就先按事件里已有的信息发出去，号码与群号顶上，查到的那份照样用在后面的提示里。原来这两项查询是无限期等的，实现端一慢，欢迎就晚到几秒甚至十几秒，人早已经在群里说话了
- 群名优先用事件里带的：消息事件一直有群名，入群事件现在也有（satori-qq 0.48.2 起一并带上新人的名字），渲染 `{group}` `{name}` 不必再各问一次平台；问不到才退回 `guild.get`
- 入群验证前的「账号是不是管理员」也只等 1.2 秒：查不到就当普通成员，这一次只发欢迎、不做验证（本来也是罚不动人就跳过），不会留一份到点罚人的名单
- 合并欢迎在等待窗口之后同样只等 1.2 秒：窗口里已经在查的名字与群资料直接复用，没查完就先用号码顶上，不让一个昵称把整批人的欢迎再拖一段
- 需要实现端配合的部分（入群事件带群名与成员名字、单个成员查询不再强制重拉整份名单）在 satori-qq 0.48.2；只升级框架也能拿到「最多晚 1.2 秒」这个上限

## 1.58.0

- AIHOT 实时快报按官方 `nextCursor` 跟进：首页仍用 ETag 条件轮询，内容变化且一页覆盖不到目标所需历史时自动翻页；游标页失败会保留下一轮重试所需的请求状态，不再因首页随后 304 漏掉整批资讯。请求启用 gzip，条目补齐原始标题、精选标记与来源信息
- 热点事件详情接入官方故事线与相关事件，卡片和引用序号链接同步展示；`/ai搜索 关键词 -- 论文 24小时` 支持用 `--` 隔开关键词与分类、时间窗筛选，关键词本身叫「模型」也不会被误解析
- 模型榜适配 AIHOT 当前服务端 HTML：按表头认列，行属性顺序与引号不再影响模型识别，并补当前评分、评测覆盖、上线日期和缓存价格列的回归校验
- 修复 `ambient` 把 `[reply`、`:消息号` 等跨行或跨工具文本段的引用协议分开发进群：完整逻辑消息先清洗再断句，有效引用转换为真实引用，只有残片时按沉默处理
- 修复 `ambient` 模仿上下文格式时把 `</blockquote>` 及多余左括号发进群；伪工具调用、引用协议与 HTML 引用残片统一经过出站护栏，文字与工具发送路径都已覆盖

## 1.57.3

- 网页截图默认跳过 AniBase（`anibase.net`）：其注册页在当前出口被 Cloudflare 人机验证拦截，继续渲染只会得到「Just a moment…」；现在带邀请参数的注册链接及其子域名都会在启动浏览器前过滤，不再白等或把验证页发到群里

## 1.57.2

- 修复插件配置页分组卡片接缝处的边框重叠：总开关的关闭提示原先插在两行设置之间，打断了首尾圆角与分隔线的相邻选择器；现在提示留在开关行内，分组只画外框一圈、中间用一条细分隔线
- 分段单选的选中底板改成独立一层、只淡入淡出；去掉从矩形缩放进胶囊的动画与按压时的圆角变形，点按不再先闪一块方角再被裁成椭圆
- 选项折成两行时，配置分段单选的轨道改用卡片圆角，不再被整圆半径拉成竖椭圆；减少动态与强制色模式下仍保留形状与状态反馈

## 1.57.1

- 修复入群欢迎的配置保存不了：提示模板允许写成单个字符串，但保存前曾按默认值的数组形状严格校验，于是只要 `leave.kicked_text` 等项是单字符串，改同一页的其它设置也会被「类型错误，需要 array」拦住。现在以插件自己的反序列化结果为准，单字符串与多说法数组都能保存，未知配置键仍然会被拒绝
- 启动时把写成单字符串的欢迎词、验证提示、内置说法与每群覆盖统一迁移成数组，配置文件与控制台此后只面对一种形状；迁移过的配置自动落盘
- 配置页里的分段单选多留了内侧留白，白色选中块与灰色轨道、相邻选项之间不再贴在一起；全站其它分段控件不变

## 1.57.0

- 插件配置按取值形态选择控件：2—4 个短选项使用 M3E 分段单选，点一次即保存，顺序固定、选中项带对勾；选项较长或超过四个时使用系统下拉。连续改动会接续保存，失败则回到服务端确认的旧值，不再靠猜当前是否写成功
- 补齐枚举配置与中文说法：Markdown 转图的浅色 / 深色主题、奶龙认图方式、视频与音乐发送方式、AI 资讯的范围 / 时间窗 / 分类 / 卡片主题等都能直接选；视频解析的最高画质变成 1080P / 720P / 480P / 360P 数字选项，提交时仍保持配置需要的数字类型
- 固定集合的列表改成多选芯片：奶龙识别类型、视频解析支持平台，以及潜水清理和搭话高峰的星期几都不必再手敲 JSON 或逐项添加。配置搜索也会匹配选项取值与中文说明
- 奶龙的判定阈值、复核分数线与管理分数线使用带合法区间的百分数滑块；普通数字改用语义化数字框，出图倍率标明 1—4 范围；推送、清理与免打扰时间改用系统时间选择器，留空的免打扰时间也同样适用
- 新控件沿用原生 radio / checkbox、字段说明关联、清晰焦点、48px 触控区、减少动态与强制色模式；选中状态由对勾和形状共同表达，不只依赖颜色，兼顾键盘、读屏与触控操作

## 1.56.1

- `oai 供应商 地址 密钥` 这类改接口的指令，非号主、非 `ctl.admins` 的人发来一律不回：它本来就不是聊天，回一句「不许」只会在群里多一条噪音。日志里留一条记录（不带密钥、不带地址），号主翻得到，别人也看不见
## 1.56.0

- 新增 `[oai.media]`：图片、音乐、视频这三条独立模型调用有了自己的落点，image / music / video 各填一个 `[oai.providers]` 里的名字，或 `名字/模型` 连模型一起钉死；留空仍走默认接口。一家出图、另一家出片也不用再改默认接口
- 只接了 DeepSeek 官方这类没有图像渠道的供应商时，画图、写歌、拍片三件工具不再挂给模型：从前它们照旧挂在工具表里，一按就是「OAI 接口地址或密钥未配置」，白绕一圈。三类分开判断，接上哪一类就挂哪一类
- 房间不受影响：房间模型写 `供应商/模型`，接口一直由那个前缀决定；这张表只管模型手里的工具（搭话与全量档房间）。定了名字但没接密钥时，报错直接指到那一段该填什么
- `oai` 状态卡多一行「媒体」：三件工具各打到哪儿一眼可见，没接的写「没接」。控制台设置页里 `[oai.media]` 就排在供应商表后面，改名字不用手写 TOML
## 1.55.0

- 新增「违禁词」（keyword_guard）：群里出现设定的词就按规则提醒、撤回、禁言或撤回并禁言。规则可以按群单独加，也可以由号主加一组所有群共用的；一条规则里可以写多个词（顿号隔开）或一整条正则，还能要求所有词同时出现
- 词表是内容、不是配置，落在 data/keyword_guard/rules.json：群主、管理员在群里发「违禁词 添加 加微信、加V 撤回禁言 2小时」就能加一条，改词不会重写带注释的 config.toml，也碰不到别的群。删掉的规则进回收站，发「违禁词 恢复」找得回来
- 检测前两边都做归一化：全角转半角、不分大小写、去掉空白、标点与零宽字符，「加 微 信」「加，微，信」「Ｖ信」都认得；正则对保留空格标点的原文比，写 加\s*微信 也照常好使
- 提示可以静默（notice 留空，一个字都不发），也可以设留存时长到点自动撤回，0 就是永久保留；提示语能写几种说法随机一句，{at} 是真 @，另有 {name} {keyword} {action} {duration} {group}。群主、管理员与豁免名单默认不动手
- 刷屏只处理一次：同一个人在同一群里已经被禁言时，后面那几条照常撤回，但不再重复禁言、不再刷提示；repeat_seconds 内同一个人只提示一次。机器人不是本群管理员时先在日志里说清，不去白跑接口
- 「违禁词 试 一句话」不发出去就能看会不会触发、由哪条规则处理、提示长什么样；本群规则与全局规则分开编号，普通群成员看不到词表
- 自动回复与违禁词共用一份归一化（crate::text::fold），顺带忽略零宽空格这类看不见的字符

## 1.54.0

- 总览重排：页头收成一行（版本、启动时间、已连续运行），把屏幕让给状态台里那句状态。「连续运行」从读数带挪进页头——它是「什么时候起的」，不是这一页要回答的事；读数带由四格变三格（今日消息、今日发言、插件），标签在上、数字在下、单位跟基线，账号行再退一档。进页面第一眼看到的是一句话，不是四个并排的大数字
- 窄屏上三格并排：读数带在 380px 以下改成三行（标签在左、数字在右），数字与单位不再折行；宽屏恢复注脚（近 7 天合计、去重说明）；账号与「管理连接」在窄屏上各占一行，不再互相挤
- 左右翻页的落页与回弹改成一枚带初速的弹簧：松手那一刻手指的速度原样接上，慢慢推就慢慢收回，甩一下顺着劲走完，不再是从零速重启的定长缓动；整页落位约 300ms、七十几像素的回弹约 240ms，全程不越界
- 翻页途中正页一边走一边退后 3%（两张纸有了前后），压暗层随进度加深；落页时正页整张移出屏幕，收尾不会跳
- 每帧只写 transform 与 opacity：导航胶囊的起止盒子在拖动开始时量一次，指针事件按帧合并，不再每帧强制重算布局
- 一段动画被后来的手势接管时，上一段就地收手、收尾交给接管者，不会两段弹簧互相覆盖把页面拉回原点

## 1.53.0

- 总览 / 插件 / 日志 / 设置这四页可以左右滑着换了：手指到哪儿页面到哪儿，下一页的真实内容提前画好、摆在它自己上次停的位置上，落页不会闪一下白；松手时过了小半屏或甩一下才换，回弹与落页都走 M3E 的空间缓动
- 滑动途中底部导航的胶囊在两格之间连续走，压在哪一格上、哪一格的图标就透出来；选中格、页标题与焦点在落页那一下一起换，读屏不会因为手指抖一下就报一次「已选中」
- 手势只接管正文的横向：竖直滚动、双指缩放、横滑的筛选芯片与选项卡都照旧；插件详情这种「下一层」的页面不参与翻页（返回仍走返回键与系统手势）；减少动态时直接落页，不播过场
- 「我的」走势图多了一条「本群」对比线：同一段时间里全群说了多少。个人的数与全群差几十倍，共用一套刻度会把小的那条压平，所以本群这条读右边的刻度、图例里写明「右轴」，副标题里也补上本群的合计
- 本群对比线的整日部分走按日聚合表，只有边界那两天回原始表，跨月跨年也不必把几十万条消息逐行扫一遍

## 1.52.0

- 合并欢迎现在会携带每位新人的验证说明：相同口令的人共用一段，不同验证码与算术题分段并明确 @ 本人；倒计时从这条消息实际发送成功起算，合并等待与网络查询不再偷走答题时间。消息没发出就不启动验证、更不会到点处罚；合并欢迎需要自动撤回时，也会等最后一位仍在验证的人有了结果
- 「任意一条消息」验证真正按消息事件判断：文字、QQ 表情、图片、语音，以及不带正文、只引用回复欢迎词的消息都能通过，不再因为引用段不算正文而卡住
- 倒计时提醒新增 `welcome.verify.remind_merge_seconds`（默认 5 秒）：同群同窗口到点的人合并成一条，按最新剩余时间显示；无论是否合并，新提醒成功发出后都会自动撤回本群上一条。多人共享提醒时，一个人先通过只解除自己的关联，不会把其他人的提醒误撤
- 欢迎发送更及时：新人先进入合并队列，昵称与群资料在合并窗口内并行预取，不再先串行查完资料才开始倒计时；不合并时昵称与群资料也并行查询。重复入群事件会去重，提前退群的人不会留在稍后的欢迎里
- 验证说明与欢迎词改为分别渲染后拼接：说明全部删除、或只含展开后为空的占位符时，欢迎词后不会多留换行与空白；实际发送和管理员预览采用同一套行为

## 1.51.0

- 总览的状态台上多了一颗「停止」：不再只有经管理面板打开时才出现，直接打开控制台也停得住。按下先问一句停到哪一步——「仅停止机器人」留着管理面板，随时能再启动；「全面停止所有服务」连面板与开机守护一起停，网页随之关掉
- 停稳之后换成一张离线也读得懂的停机页：面板还在时给一个「打开管理面板」，不在时留一句 `acumen start` 与一枚「复制启动命令」；知微从终端回来后这一页自己刷新，不必手动重开
- 终端里多了 `acumen stop --all`：机器人、管理面板与 root 守护一起停，两个 down 标记留在服务目录里，开机与守护都不会再拉起它们
- 停止与起动全部交给管理命令（`$PREFIX/bin/acumen`），与终端里敲的是同一条路；命令在自己的进程组里、比回执晚一步动手，停的就是机器人自己也不会把回复截断
- 对话框里的两条停法是两枚带后果说明的单选项，默认停在轻的那一条；整行都是 48px 命中区，方向键换项，Esc 算没发生
- 群统计多了「我的」：`我的今日发言走势` 默认跨群，前面加「本群」才只看当前群；今日按小时画到此刻，昨日是完整 24 格，近 7 天与本月按自然日对齐，没说话的那天补 0 而不是让线直接连过去
- 「我的」的走势图在标题下多了一行数：合计（带较上期的涨跌）、活跃、高峰；本群时是名次与占全群多少，跨群时是参与几个群、最常说话的是哪个
- 「我的」支持发言、表情包、文本消息、发言字数与消息类型；「本群我的排行榜」不再画一张只有自己的榜，直接用一句话答第几名

## 1.50.0

- 插件页的筛选芯片排成等宽网格：按可用宽度自动换 2 / 3 / 4 列，整行铺满，右边不再留下参差的白；3 列时「已停用」横跨两格，把末行收齐
- 每枚芯片前面放上分类图标，选中时换成对勾；分类名收成「聊天 / 媒体 / AI / 数据 / 系统」，完整名字仍用在列表标题、悬停提示与读屏里。数量缩到 12px 并靠右对齐，双位数（例如「媒体 10」）也不会挤掉分类名
- 「已停用」并进同一张网格，去掉那条容易单独落到下一行的竖分隔线；筛选区在 360px 以上的手机从 4 行收到 3 行，320px 窄屏自动退回两列。断点用 rem 写：字号放大到 200% 时列数跟着变少，手机上变成一列，分类名不会被挤成省略号
- 筛选芯片读屏改成一组开关（`aria-pressed`），全部都能 Tab 到；方向键只在网格里移动焦点，空格 / 回车才筛选，Home / End 接到两头

## 1.49.0

- 控制台的页标题与小节标题跟纸片里的正文对齐（手机 32px、宽屏 56px 起排），标题不再贴着屏幕左缘；纸片仍铺到页面边距，读的时候文字是一列、卡片是一层
- 插件页的筛选芯片在手机上改回换行铺开，全部 / 各用途 / 已停用一次都看得见，不必先左滑才知道后面还有哪些；状态芯片与分类芯片之间在够宽时才画分隔线
- 维护命令的输入框提示改成短句「输入命令」，完整示例落到输入框下方的一行说明里，320px 屏幕上也不会被截断；输入框与执行按钮在极窄屏自然换行
- 总览「运行良好」的状态灯改回绿色：绿色才符合「可以放心」的直觉；暖色光点只留给有新版本、有未保存改动这类需要被注意到的信号
- 搭话的人格 / 记忆 / 表情包并进 ambient 插件（群聊搭话）的详情页，成为「搭话资料」一节；底部导航去掉单独的「搭话」入口，旧的 `#/ambient` 链接自动跳到 `#/plugins/ambient`，人设草稿也纳入离开页面的未保存提醒
- 页头右侧的动作按钮在窄屏换行时靠右收齐，连接管理页的「添加连接」不再单独悬在左下方

## 1.48.0

- 控制台每一页都只有一个焦点：页头下面那句不再是使用说明，而是此刻的状态（「31 个插件，28 个在运行，3 个停用。」「记得 4 个群里的人与事，收藏了 7 张表情包。」）；页标题与小节标题降一档字重与字号，不再和内容抢
- 总览收成一张状态台：状态、连续运行 / 今日消息 / 今日发言 / 插件四个读数、在线账号都在同一张纸上，用细线分隔；下面只跟一条「实时动态」。删掉了和底部导航完全重复的四个快捷入口，也不再把读数拆成四张散卡。平常的重启 / 停止退成次要按钮，只有没连上账号时才出现「添加连接」这一枚实心按钮
- 图标换回柔和的圆角方块：同一用途同一色相、只在底色里透一点，去掉 1.47.0 的曲奇 / 四叶草 / 爆发形状与彩色底
- 插件页：分类格与「全部 / 已启用 / 已停用」分段合成搜索框下的一排筛选芯片（全部、各用途、已停用），窄屏横滑、宽屏换行；插件列表并成一张纸、用细线分行，不再一行一张卡，行里去掉了英文代号小牌
- 插件配置不再像一面砖墙：同一节的配置项拼成一张纸、细线分行；超过两行的说明先收起，点「展开」读全文；代号退成小号灰字；节的总开关不再整行染色；名单里的「从已加入的群里选」改成文字按钮，「可以整段粘贴」只在编辑时出现
- 搭话页的人格 / 档案像一页文档：标题与文件名一行，正文高度封顶自己滚，不再撑成两屏长的灰块
- 选中态与状态色全面降彩：选中的行、芯片改用次色容器（原来在 Fidelity 配色下是一整块饱和蓝）；「已启用」「运行良好」这类状态只在一粒圆点上着色；设置里「接收其他群的消息」等结论不再是整块绿底 / 黄底，只用图标颜色区分
- `scripts/make-expressive.py` 只生成 M3E 弹簧，不再生成形状蒙版；`audit-contrast.py` 60 个快照全过

## 1.47.0

- 控制台换了一套自己的设计语言「微光」：页面是一张略深的纸，内容落在亮一档的纸片上，层次只靠色调，去掉了满屏的描边、投影和渐变；深色模式不再有饱和的大色块，整体更安静、读起来更省眼
- 全界面只留一束暖光——品牌图标右上那粒光点：知微在线时它慢慢呼吸，有新版本、设置里有没保存的改动时也用它提示。顶栏的「更新」不再是一块橙色实心按钮，换成「● 新版本」小药丸
- 总览的状态卡改成纸片加一枚 Material 3 Expressive 曲奇形状的状态锚点：正常时缓缓转动，需要处理时换成柔和爆发形并停住；日志 / 重启 / 停止合成一组连接按钮。常用入口不再卡套卡，读数带去掉彩色圆底，数字才是主角
- 插件图标按用途换上 M3E 形状（群管理 12 瓣曲奇、聊天互动四叶草、媒体 9 瓣曲奇、AI 柔和爆发），扫一眼就能分清；分类格去掉粗描边与投影，选中时整格染色加一圈同色环
- 底部悬浮导航：胶囊改成真正的阻尼弹簧，连点几格会带着速度转向而不是从头再滑；换格时新图标「落定」弹一下；往下读时导航坞自动收矮让出内容，往上一滑就回来（触控区仍不小于 48px）；导航坞改成磨砂浮层
- 分段控件全站统一（插件状态筛选、日志级别、设置分区、搭话分页）：一条凹下去的轨 + 一块浮起的纸片，深色里不再出现黑色药丸；所有动效改用 M3E 弹簧曲线，页面进场时各块依次升起，对话框像纸一样浮起并虚化背后
- 「减少动态效果」打开时，呼吸、转动、弹跳与进场动画全部停掉；「提高对比度」时纸片补回实线边界

## 1.46.0

- 控制台总览改成工作台：一张状态卡（运行良好 / 需要重启 / 等待连接，附一句人话说明与对应的主操作），旁边是四个常用入口；读数带补上一行解释（今天累计接收、独立发言人、日均消息、待重启插件），最近日志与在线连接并排。读数与入口的层级按 Material 3 Expressive 重排：状态用大字号与色相说话，其余信息退到次级
- 健康状态不再只是「运行中」：没有连接时提示先添加实现端，有插件等着重启时直接点出数量；主按钮随状态在「添加连接」与「管理插件」之间切换，状态卡里也留了日志与重启
- 设置拆成「全局 / 连接 / 系统」三个分区：指令与接收范围在全局，连接管理独立成页（「添加连接」放在页头），维护命令、版本与安装信息在系统；每个分区都有自己的地址，可以直接收藏或分享
- 群聊范围不再让人同时面对两个开关：改成「全部群聊 / 排除名单 / 仅限名单」三选一，选中后即时给出一句后果（例如「接收其他群的消息，排除 2 个群」）。白名单为空时先用醒目提示说明「所有群都会被忽略」，保存前再确认一次，避免一条设置把机器人变成不响
- 设置页有未保存状态：底部保存条只在有改动时吸附出现（未保存提示 + 撤销 + 保存），干净时退成一行小字；`⌘S` / `Ctrl+S` 保存当前表单，换页照旧会拦住未保存的编辑，撤销会退回上次保存的内容并把焦点放回被改动的分区
- 连接改成可折叠列表：标题显示账号或跟随的模块，副标题显示实现端地址；点整行展开，右侧开关不展开也能启停；新连接自动展开并聚焦地址框，保存后自动收起、焦点回到这条连接。Satori 连接漏填地址会在本地直接指出并聚焦，不必等服务器回一句
- 访问令牌可以点眼睛显示，下面写明「留空保留原令牌、要清空需显式打开开关」；删除连接、撤销更改这类会丢东西的动作都先问一句
- 补齐读屏与窄屏细节：状态卡与范围说明用 `role=status` 播报，并且只在状态真的变化时重写，避免每敲一个字都重复朗读；折叠行用 `aria-expanded` + `aria-controls`，整行可点、开关独立；320px 与 200% 字号下不出现横向滚动，也不会把「16 分钟」拆成「1 6 分 钟」

## 1.45.1

- 修掉刚更新完的那十分钟里 `acumen status` 说「有新版本」，报的却是刚装上的这个版本：换版之前查到的版本号还留在缓存里，现在只有比当前新的才算数

## 1.45.0

- 内置加速站里 `gh.idayer.com` 已经挂掉（Cloudflare 直接回 429 `error code: 1027`），换成 `ghproxy.net`；安装脚本与可执行文件里是同一份名单，另加了一条测试盯着两边别走偏
- 查更新时单个加速站被限流不再在日志里留一行看着像报错的字：加速站限流、挂掉、缓存没命中都是常事，所有源同时问、谁先回用谁，只有全都不通才报一句，并且把理由说成人话（`被限流（429）`、`超时`、`连不上`、`源出错（502）`），不再是整条 `HTTP status client error (...) for url (...)`
- 下载时换源同样降噪：单个源没下成只记一句调试日志，全部源都没下成才报错

## 1.44.0

- 移除「假头衔」插件。它在 1.43.0 里只能做到「机器人是群主时写专属头衔」或「戴群主已经授予的专属头衔」，普通成员凭空显示「群主 / 管理员」在当前 QQ 9.3.80 上没有可用的服务端通道：`300/301` 被 `20000 medal not available` 拒绝，`0x8FC_2` 只允许群主，普通成员改群等级名返回 `no permission`，本地成员缓存与消息 `GroupHonor` 都会被内核用真实数据覆盖。继续保留只会让用户误以为能伪造身份
- 群主仍可用「群头衔」插件给申请者写专属头衔；需要固定文字的群可以把「群头衔」当作原来的入口，不再有自动续报、波动与随机切换这些围绕假身份的玩法
- README 与插件目录同步删掉「假头衔」条目，避免控制台继续展示一个不存在的插件

## 1.43.0

- 假头衔按 QQ 的真实权限重做：普通成员硬报群主 / 管理员身份会被服务器回 `20000 medal not available`；现在插件先读身份目录，只在角色头衔真的存在时才戴，群主则用专属头衔（`0x8FC_2`）写「群主 / 管理员」字样——这是持久的，不需要自动续报。机器人只是普通成员时会直接说清「让群主给你写」，不再假装能凭空造身份
- 修掉那条最误导人的提示：以前只要实现端回的错误文案里带 `title_wear` / `title_list`，插件就说「知弦没更新、去重启手机」。现在只有真正的 `unknown_action` / `API not found` / 「实现端没有声明」才提示更新，服务器拒绝、超时与权限不足都按实际原因显示
- `假头衔 状态 / 列表` 重做：显示本群身份（群主 / 管理员 / 普通成员）、当前头衔、群主写的专属头衔、目录里可戴的每一枚（身份 / 专属 / 等级 / 其它）与自动计划；群主额外提示可以写自定义头衔
- `假头衔 文字` 不再是「更稳的兜底」而是群主专属；`假头衔 摘` 改成清掉专属头衔并回到本角色的默认身份头衔，不再发会被拒绝的 `titleId=0`
- 自动续报开之前先真戴一次，戴不上就不排期；运行中某枚候选不可用时继续试下一枚（`波动 群主,管理员,等级` 在普通群会落到等级），预期拒绝不重试、不撞实现端出站熔断，连续三次才停
- 需要知弦 0.45.0 起的新头衔接口：`title_list` 带 `role` / `can_set_special` / `special_title`，`title_wear` 带 `accepted` / `worn` / `reason` / `hint`，并把写入时限收短到 8 秒

## 1.42.0

- 控制台插件页的分类不再是一条横向滑轨：手机与平板排成 4×2、宽屏排成一行，所有分类一屏全在，不用先滑再点。每格是图标、名称与插件总数的 tonal 容器，选中时图标填色、圆角变大、出现勾选角标；分类记在本机，下次打开还在
- 状态筛选改成三等宽分段，「全部 / 已启用 / 已停用」连同数量同屏摆开，不再有藏在屏外的第三格
- 插件搜索修好了：`/api/plugins` 返回的 `commands` 以前是个数字，前端按指令搜索会直接报错；现在列表与详情共用同一份完整指令，按指令、分类名都能搜。搜索还会忽略空格与「·」，写「AI资讯」「系统运维」也找得到；有字时 `/` 提示自动让位给浏览器的清除按钮
- 宽屏列表-详情断点从 840 调到 1000：840px 起左侧导航会展开成 264px，原来的双栏在 840–999 会被挤成一条细缝；现在这段宽度走单栏详情页，≥1000 才并排。分类格只在 ≥1000 吸顶，详情栏与从列表深处切分类后的滚动回位都让开这一条；字号放到 125% 时分类名换行而不截断
- 没有筛选时不再多占一行重复「共多少个、启用多少个」——状态分段已经给了三个数；只有按分类、搜索或状态筛过之后才出现结果行与「清除筛选」。按状态筛时翻开关，行会即时移出/移入，焦点跟到刷新后的开关，行没了就回到状态选项
- 分类网格走 `radiogroup / radio` 单选语义，方向键按网格走、Home / End 接到两头，选中即筛；分类格 72px 高，触控目标远大于 48px。对比度、控件边界、触控目标与可访问名按 WCAG 2.2 AA 审计通过，并补了减少透明度、强制色与高对比度适配

## 1.41.0

- 新插件「假头衔」：普通成员也能把「群主 / 管理员」戴到机器人头上。手动 `假头衔 群主 / 管理员 / 等级 / 摘`，自动 `假头衔 自动 8` 每隔几分钟重报一次，`假头衔 波动 群主,管理员,等级 5` 轮换、`假头衔 随机 6` 随机挑；`假头衔 文字 <头衔>` 走专属头衔或名片兜底。支持按群保存计划、随机抖动、失败退避与低概率报幕；自动模式默认只让群主/管理员开
- 协议端知弦 0.44.0 新增 `internal/title_list` 与 `internal/title_wear`：读群身份目录（群主 300、管理员 301、群等级），给自己佩戴 / 更换 / 摘下群身份头衔，`strategy=wear` 走内核、`card` 走 `0x8FC_3` 兜底、`verify` 回读确认。服务器通常会在下一轮同步收回头衔，所以自动续报才是完整玩法
- 控制台插件页按用途重排成六类：群管理、聊天互动、媒体工具、AI · 资讯、数据洞察、系统 · 运维。分类导轨带图标、一句人话与数量，选中态是 tonal 填充；窄屏横向滑动、宽屏吸顶，当前分类记在本机，下次打开还在
- 插件搜索现在也搜指令与说明；`/` 直接聚焦搜索，上下键在结果里走，Esc 清空退出。详情栏空位改成「当前分类的起步插件」，不再是一张空白卡片
- 按 WCAG 2.2 AA 补了可点行的边界对比度（1.4.11）；搜索、分类与开关保持 44–48px 触控目标，键盘焦点环沿用 M3 的三像素口径

## 1.40.0

- 入群验证不再把「只发表情」的回复当成没说话：QQ 小黄脸（狗头之类）在消息里只有一个表情段、正文是空的，以前只看正文就会把一条真实的回复当成没反应，人一直挂在待验证名单里，到点还可能被移出。现在按「带了内容」认：验证方式是「说任意一句话」时直接通过；要验证码、算加法、发口令时回一句提醒该发什么（15 秒内只回一次，不占答错次数）。图片、语音、商城表情同理
- 验证码被写成「0 4 2 1」、或被零宽字符拆开也认得出；口令比对同样忽略零宽字符（全角数字、大小写、空格照旧不管）
- 待验证记录改成在欢迎发出去之前就登记：新人常常在欢迎抵达前就回了话，以前这段窗口里的回复白说，人还可能到点被罚。欢迎没发出去时记录自动作废，不会让人到点被移出或禁言
- 同一进程跑多个账号时，待验证名单按账号分开认（验证、放行、退群只看自己那份），两个账号不会再互相顶掉同一个人的记录
- 计时器与群消息不再白写盘：以前每 5 秒一跳、每条群消息都会重写一遍 `pending.json`（Termux 上就是反复写闪存），现在只有名单真的变了才落盘

## 1.39.0

- 防撤回不再漏掉快速撤回：撤回比原消息事件先到、或记录库还没落库时，先记下这次撤回，按 0 / 0.15 / 0.4 / 0.9 / 1.8 / 3 秒查缓存、记录库与平台原消息；原文一到就立即转存，同一撤回去重，恢复窗口结束仍找不到才计为遗漏。平台回读的原文也会补取图片、语音、合并转发与引用内容，不再只剩一行文字
- 搭话（Ambient）可以在私聊里用了：`[ambient].private` 打开后，同一个账号以同一个人格和好友聊天，`private_users` 可限定只对谁开。每个私聊频道有独立的窗口、记忆和情绪状态，与群聊、与别人的私聊互不影响；私聊不套群规、群管理、群成员那套提示词，发消息、撤回、戳一戳、表态、转发、表情包照旧可用
- 对人的记忆改成「有证据边界的暂定观察」：复盘给出的人物判断带 0–1 的置信度，本地再按实际消息样本数封顶（只有一句样本时最高 0.35），同一观察在后续复盘中反复出现才逐渐增强；最多保留三条，低证据、久未印证的先淡忘。提示词里明确标成会过时的参考，不能当事实或定论，人的变化、玩笑、反串、一时情绪都优先于旧印象
- 互动热度只由真实往来累计（被 @、被引用、被戳、自己回过他），按三天半衰期衰减；话多本身不加热度，避免把「爱说话」误读成「关系好」
- 表情包挑图把此刻心情也算一档小权重：高兴时发张扬的、累了发蔫的，不再只按话题挑；表情包也是情感表达，不是装饰
- 默认人设往更像真人的方向调：会惦记熟人、会闷、也会被说服；明确「心里可以对人各有判断，但那是自己的看法，不是事实」；私聊里更像一对一聊天，不抢话也不冷淡


## 1.38.0

- 视频解析支持一条消息里的多个视频链接：正文与小程序 / 分享卡中的候选都会按顺序处理，默认全部解析；`[video_parse].max_videos_per_message` 设为 1 只取第一个，设为其他正整数只取前 N 个，0 保持不限。任务串行执行，单个失败不影响后续
- 多条取片可配置随机节奏：`interval_min_seconds` 与 `interval_max_seconds` 指定相邻任务的等待秒数区间（含两端，最长 600 秒），默认都是 0；第一个任务不等，后续任务在上一个结束后等待，点歌等其他入口不受影响
- 网页截图默认过滤 `u.jd.com` 京东推广短链：这类链接只负责跳转与归因，浏览器里看不到稳定详情；自动截图与手动「截图」都跳过，普通京东商品页不被整站误伤

## 1.37.0

- 智能体（房间与群聊搭话）现在能执行 acumen 自己的插件指令：新工具 `acumen_command` 把一句话装成「群里那个人亲手发的」消息事件，交给插件流水线跑一遍。权限、冷却、额度、交互式确认全都照各插件原本那一套——群管理指令仍然只认群主、管理员与号主，普通群友让智能体去踢人照样踢不动。插件真发出去的内容会作为回执交回模型，它不必再重复一遍
- 协议能力不再需要逐条手工对接：QQ 实现端新加的扩展动作当天就能用。`satori_action` 多了一支 `capability`，名字与参数照 `satori_context` 的 `capabilities.catalog` 抄，读动作不占额度，写动作占一次、且要求群聊没往前走，管理类还要求本群开放管理、这一轮不是普通群友在吩咐。实现端移除过的能力直接按「不可用」回绝，不再撞 404
- 实现端目录（`internal/capabilities`）由 0.42.0 起带 `catalog`：每条能力的名字、读写/管理分类、参数说明与别名，模型照它挑，代码只负责转发
- 搭话多一条生活线（`[ambient] life_enabled`，默认开）：几点在通勤、在工位、在吃饭、在打游戏、几点睡了，按日期抽一次、当天不变、跨重启保留。凌晨睡着且没人点名时不主动开口（判定那一步直接省掉，不花钱），上班时段门槛抬高，忙的时候想得久、敲得慢；提示词里多一句「你这一会儿」。它只描述处境，不编经历
- 执行插件指令时，`oai` 与 `ambient` 自己认得「这是代办」而不把它当成新的群聊消息，免得一句「/搭话」变成智能体叫自己

## 1.36.0

- 控制台默认配色从 Tonal Spot 切到 Material 3 的 Fidelity 方案：主色更贴近种子色本身的色相与彩度，旧的 Tonal Spot 仍留在配色风格里可选。旧版主题缓存自动作废，按新默认重算
- 全面走一轮 M3E 质感：背景改多层氛围光晕，卡片、读数、日志台与设置面统一「细边 + 内高光 + 软阴影」；列表行加同语言细边，选中行边框跟主色
- 运行卡加暖色光晕与描边，读数字号放大一档；页标题、正文行高与内容最大宽同步放宽，长文更耐读
- 移动端选群面板从全屏改为底部弹层：92% 高度、大圆角、顶部拖柄，符合平台的模态面板习惯；桌面弹层不变
- 按钮与图标的按压缩放、填充按钮阴影统一走令牌；顶栏与导航坞改半透明底色，`prefers-reduced-transparency` 时退回不透明


## 1.35.0

- 智能房间与搭话的动作层扩到账号级：发 QQ 空间说说（feed，只文本）、改自己的 QQ 昵称 / 个性签名 / 头像（nick / signature / avatar）；与协议实现端 0.40.0 的账号级动作配套，私聊里同样可用
- 群文件接进动作层：列文件（files_list）、下载（file_download）、上传（file_upload）、删除（file_delete）、改名（file_rename）——删与改算管理动作，照管理授权走；列表与下载走实现端新接的内核监听器通路，下载回执带 internal: 资源链接
- 新增读群公告（bulletins）与读群精华（essences）两个动作；实现端走 qun.qq.com 的网页 CGI（见 satori-qq 0.41.1）
- 搭话补生活化提示：说说隔几天一条、签名头像隔阵子换，聊到由头才做，做了不在群里报备；有人点名求办时照办


## 1.33.0

- 统计图表新增两张艾特榜：「本群本月被艾特排行榜」看谁被 @ 得最多，「本群本月艾特别人排行榜」看谁最爱 @ 人；支持本群 / 跨群 / 我的（按群合计）与名次数，@全体成员不算，机器人自己两侧都不进榜。艾特记录由本版起在消息入库的同一事务里记录，早于此的日期没有数据
- 视频解析改成平台可配：[video_parse].platforms 默认只开 B 站；新增抖音（可选开）——分享短链跟着跳一次，从落地页自带的 _ROUTER_DATA 里取原片直链（免 Cookie、免签名，playwm 换 play 去水印），成品与 B 站一样只发视频那一条消息。腾讯视频、爱奇艺没有可自持的公开解析路子（第三方 VIP 接口既不稳定来路也不干净），不做集成
- 截图插件过滤模型 API 请求端点：/v1/chat/completions 这类接口路径与 OAI 供应商目录里的接口主机（api.deepseek.com 等）不再触发截图——这类地址没有给人看的页面，截出来不是登录墙就是一行 JSON；手动「截图」指令同样跳过
- 智能对话帮助卡重排：新增「三步上手」（建房间 → 开聊 → 挂工具），之后按 对话 → 工具三档 → 房间 → 历史 → 模型与接入 的顺序展开，一段只回答一个问题；帮助卡与纯文本共用一份数据，顺序一致。渲染层新增编号步骤块（主色圆号），版式照旧走 M3E 令牌
- oai 开头的指令帮助里不再拼指令前缀：实现本来就带不带前缀都认，帮助、手册卡与控制台的插件页三处口径对齐
- 接上供应商（含中转站）的回话补一句它的模型怎么用：写 名字/模型，oai 用 名字/模型 换默认，/% 看全部——覆盖所有模型的中转站由此一个名字接住
- Kimi（月之暗面）补上推荐模型 kimi-k3：k2 系列与 kimi-latest 已于 2026 年下线，官方指名 k3；oai moonshot 密钥（或写别名 kimi）后 oai 用 moonshot 即可换上

## 1.32.2

- 修好「明明没有更新，发 `/更新` 却回一句已经有一次更新或维护在进行中」：以前这把锁被整个维护流程握着，其中包含「等群里安静」——默认可等半小时，内存超阈值的重启也走同一条路，这期间用户亲手点的更新全被挡在门外。现在换文件的活儿与等安静分两把锁，等待期间照样能更新
- 原来那把锁是个裸标记，靠事后一行手动清掉：控制台点「立即更新」时关掉页面、任务被中止或中途 panic，锁就永远挂着，此后每次 `/更新` 都只回那句提示，只能重启进程才好。现在改成拿着走、放下自动解开
- `/更新` 撞上正在跑的例行检查不再立刻报错，会先等最多 20 秒；报错时也说清是「已经有一次更新在跑」而不是「维护在进行中」

## 1.32.1

- 「加精」按整词匹配：只有单独发「加精」「取消加精」才当作指令，「加精了」「加精是什么意思」这类闲聊不再被接走、也不会回一句权限提示

## 1.32.0

- 复读机现在会停一下再跟：真人在群里接上一句不会像条件反射。新增 `[repeater.delay]`：`mode` 选 `off`（立刻发）、`fixed`（每次停 `fixed_ms`）或 `random`（在 `min_ms` 到 `max_ms` 之间随机）；默认随机 250—1200 毫秒，同一句接力两次的节奏不会一模一样。停顿放在后台任务里跑，不会把这条消息的其他响应一起卡住；时效仍按触发消息算，太旧的接力照样放过
- 控制台的复读机表单多了「发送停顿」一节：方式用下拉框（立刻跟读 / 固定停顿 / 随机停顿），只在对应方式下才用得到的项会说明「用不到」；毫秒数旁边直接换算成「0.8 秒」「1.2 秒」，改的时候跟着变
- 新插件「群精华」：群主或管理员引用一条消息发「加精」收进群精华，「取消加精」移出；机器人自己也得是群主或管理员，权限不够会直说。与智能房间、搭话里的精华动作共用实现端的 `internal/essence`，不额外扩协议
- 智能对话与搭话的 `satori_action` 一直带着 `essence`：账号是本群群主或管理员时，全量档房间与搭话都能把消息设为精华或取消。这次把工具说明写清楚（需本群群主或管理员），skill 里的那一行也改成同一个口径

## 1.31.0

- 帮助卡重排成一张表：一条指令一行，左边照打、右边一句话说清，两列各从一条竖线起，二十几条指令顺着一列扫下来就找得到；每组右上角标出条数，`工具三档` 与 `画图` 也并进同一套版式。项数没变，读起来短了一截
- 占位符从尖括号换成花括号（`{房间}`）：括号连同里面的字一起降到次要色，照打的字仍是主色加粗，第一眼就分得清哪些要换成自己的内容
- 帮助卡里「模型与接入」不再额外画一个指令前缀：`oai` 本身就是指令名，前缀本来就可省
- 修好「配置完供应商，带密钥的那条消息撤不回」：QQ 刚收到消息时内核还没把它收进本地库，第一次撤回会被回绝（`code=8`）就再没试过。这类「过一会儿再发就好」的失败现在退避重试两次（约 2.3 秒）；在聊天里叫它撤回消息也走同一条路
- `##:` 批量生成房间描述的默认模型改成 `deepseek-flash`：描述只是十几个字的标签，用便宜的模型就够；没接这家时仍退回管家大人的模型

## 1.30.0

- 潜水清理的提醒可以有三种说法，按 `warn.mode` 挑，也可以组合：**mention** 在群里 @ 每个人（一条最多 `warn.batch` 人，人多分几条、中间歇一会儿）；**digest** 在群里只发一条，把名字列出来、不 @ 任何人，大群里不刷屏，也不逼人当场表态；**private** 只私聊，群里一句话不说（对方不一定是好友，送不到的只记日志）。`mention_private` / `digest_private` 是组合。三种各有各的得罪人的地方，让人按群的口味挑
- 「潜水 提醒」不写序号就是名单上的全部，一次把待清理的人招呼到；「潜水 提醒 1-20 私聊」只对这一次换方式；「潜水 提醒 状态」给出提醒过多少人、其中多少已经冒泡、多少还没说话、下一批什么时候到期。同一个人 24 小时内只提醒一次
- `warn.escalate`（默认关）打开后是完整的「先提醒、到期再看一遍」：宽限期满重新查名单，冒泡的人自然不在里面，只动当初被提醒过、也确实还没说话的那几个；人数异常（超过 `auto.max_ratio`）仍然不动手，私聊告诉号主
- 控制台的潜水名单多一枚「提醒全部」，不勾人也能按；确认框与名单上方按当前的提醒方式说清是 @、一条列名字还是私聊，以及会不会到期自动移出；等着到期移出的人数是一枚圆牌，不再是另一个按钮
- 搭话的看群间隔跟着群里的热闹程度伸缩：几乎没人说话时拉长到三倍（最长 900 秒），热闹时默认不缩短，靠下一项跟话题。`adaptive_gate` 可关，关掉就是原来的固定间隔
- 上一眼之后没有新东西（只多了自己说的话、或者全是没进窗口的指令）就整批不判定，一分钱不花；这是最便宜的一道闸，也最常生效
- 上一眼之后攒够 15 条新消息可以不等下一眼，但两次提前看至少隔 30 秒，刷屏时不会变成每条都判一次。有人提问（问号收尾，或带着「求问」「报错」「怎么办」）时也提前看一眼——只是提前看，答不答仍由判定说
- 新人进群时（`assist.newcomers`，默认关）跳过判定，交给人格看着现场打个招呼；进群超过 180 秒就不追着补。它与入群欢迎插件二选一
- 搭话的配置页每一项都有中文名（键名作小字跟在后面），思考强度与高峰期模式是下拉框，不再是光秃秃的英文键名
- `acumen update` 在终端里画一行下载进度：百分比、已下大小、速度；换新版本前先跑一次 `--version`，跑不起来的换不上去；成功、已是最新、安装包比当前旧各说各的
- `acumen status` 复用最近十分钟的查询结果，不再每次等网络；有新版本时提示「不操作也会在例行检查时自动换上」
- 查新清单时，先到的那份还是旧版本就多等几秒别的源，缓存着旧清单的加速站不会再压过直连

## 1.29.0

- 复读机的「主动打断」不再被跟读概率连累。以前打断挂在「本该跟读」之后，实际发生率是两者的乘积——把跟读概率调到 0.3，打断也跟着稀到几乎看不见。现在两者各自独立判定：达到阈值先摇打断，没打断再摇跟读，设 0.3 就是每三次达到阈值里有一次拆台。控制台里这一项也改回它本来的意思——主动打断的概率，不是「被打断时插话」
- 跟读概率的默认值从 1 改成 0.7：多数接力会跟，偶尔放过一次，不像机器按点执行。手写过 `probability` 的不受影响
- 控制台的复读机表单按「先做什么、再限制什么」重排：接力条数与两个概率、打断语、冷却、时效、字数上限，然后才是判定细节与记忆时长；每一项都有中文名（键名照旧作小字跟在后面，`/ctl` 认的还是键名）
- 概率这一项换成滑块加一个百分数框：拖着看手感，敲数字图个准，两个入口改的是同一个值，松手或离开输入框才写进配置；手机上不必再敲 `0.35`

## 1.28.0

- 私聊也能像群里一样动手了：全量档的房间在私聊里现在也有一套聊天工具——发文字、图片、文件、语音、视频、表情包、骰子猜拳，引用某句话回、撤回自己发的、戳一戳对方、给消息表态、合并转发。群才有的东西（@、群资料、群成员、群名片、禁言踢人、精华、公告、加群申请）在私聊里不会出现在工具表里，模型不会对着按不动的按钮想半天
- 私聊里也翻得到旧话：`satori_history` 按会话查，群里只翻这个群、私聊只翻和这个人的对话，模型传不进别人的会话；「昨天说过什么」「上次他提的那台电脑」在私聊里同样答得上来
- 私聊里排的定时任务到点也带这套能力：能发图、能引用、能翻记录，不只是把一句话念出来
- 发消息之前先在 QQ 里亮起「正在输入」，按字数停一小会儿再发；看过会话就把它标成已读。这两件事都在后台跑，实现端不认、内核不回执、或者正好在忙，都不耽误这句话发出去
- 纯文字的回答也会先亮一下输入状态再发（排成卡片图的回复不等，图不需要打字过程）；一分钟内连着回好几条时，节奏看起来更像人在打字
- 删掉了资料卡点赞：Android QQ 没有这个内核入口，按一次白占一次动作额度（知弦的文档里写明了不可行）。取消表态合并进 `react` 的 `remove:true`，不再单列一个动作
- `satori_observe` 只留群资料、成员、成员名片卡三项；群资料卡与精华列表的内核查询在 QQ 9.3.70 上不回调，撤掉免得模型把次数花在等不到的返回上
- 配合知弦 0.40.0：「正在输入」不再占用发送队列，不会排在真正要说的话前面

## 1.27.0

- 新插件「潜水清理」：要求成员保持活跃的群，不必再一个个手动踢。群主或管理员发 `潜水`，收到一份带序号的长图名单——一人一行，头像、群名片、QQ 号、群等级、头衔、进群日期，右边写多久没说话、最后说话那天，按沉默时长分节（一年以上、半年以上……），最久的排第一；合并转发里另附能搜、能复制号码的文字版。默认 30 天没说话算潜水，每个群可以单独设（`潜水 天数 45`）；`潜水 60` 只这一次按 60 天看
- 按序号移出：`潜水 踢 1-20 25`、`潜水 踢 全部 除 3 7`，先说清是谁、大约多久，回「确认」才动手。所有群共用一条慢队列（默认每人约 4 秒、每 15 人歇 40 秒，100 人约 11 分钟），排队时说了话的人留下，做完以名单为准报结果；`潜水 进度` / `停` / `继续` 随时看、随时停，重启打断了也能接着做
- 先打个招呼：`潜水 提醒 1-20` 在群里 @ 他们，说清宽限到哪天；名单上会标「几天前提醒过」
- 群主、管理员、号主与机器人管理员不会进名单；`潜水 豁免 @某人` 让某人永远不进；进群不满天数的新人不算。可选：「进群几天一句没说」也算、「30 天里说不到 3 句」也算、群等级够高的不动、有头衔的不动
- 不冤枉人：「多久没说话」先看 QQ 自己记的最后发言（知弦 0.39 起提供，机器人离线的日子它也记着），再拿机器人收到的消息核对；QQ 不给或对不上时，只在机器人的记录没断过的那段里下结论，更早就沉默、拿不准的人列成「待观察」——不编号，任何序号都圈不到他们，名单开头会说清记录从哪天起才完整。还在用知弦 0.38 及更早的，升级知弦并重启手机后才看得到 QQ 的记录
- 控制台插件页的「潜水名单」：选群、查一遍，按类别筛、按名字号码找，勾选或按序号区间选，再提醒或移出（确认框列出每个人与大约耗时），移出时有进度条、可以停；每行一枚「豁免」；下面是最近几次移出了谁、谁确认的
- 自动清理（默认关）：只管点了名的群，每天到点看一遍，先提醒、宽限期满还没冒泡的再移出；查出来的人多得反常（默认超过全群 15%）就不动手，私聊告诉号主去看一眼
- 入群欢迎不再给经机器人之手移出的人逐个送别（清理潜水一次几十个，不刷屏；入群验证超时的那份照旧只说一句）

## 1.26.2

- 用过的安装包自动清掉：每次启动时，QQ、TIM、微信接收目录里不比当前新的 `acumen-*.gz` 都删掉，下载目录里只删比当前旧的（发版的人刚存的那份留着转发）。每份约 30 MB，以前每更新一次就多攒一份；只删签名对得上的知微安装包，别的同名文件不动

## 1.26.1

- `acumen update` 的结果不再夹着调试日志：有加速站没回应时，以前「已更新到」后面会混进一行日志，现在只写版本号

## 1.26.0

- 连不上 GitHub 也能更新：找已经更新的人要一份安装包 `acumen-版本号.gz`（发版时另存在维护者手机的「下载」目录里，经 QQ 或微信发过来就行），在 QQ / 微信里点开下载完，回 Termux 运行 `acumen update` 就换上并重启，全程不联网。不用找文件存在哪：知微会经 root 自己去 QQ、TIM、微信的接收目录和「下载」目录里找，挑签名对得上、版本最新的那份
- 不进 Termux 也行：群里发 `/更新`、控制台点更新、每次启动和每 6 小时的例行检查，都会先看手机里有没有更新的安装包，有就直接用
- 也可以指定文件：`acumen update 文件路径`
- 安装包就是 GitHub 发布页上的 `acumen-termux-aarch64.gz`，签名写在 gzip 头里，经谁转手都先验签、再对校验和才换上；改过或下坏了的不会装
- 还在 1.25.0 及更早版本的，第一次没有这条路，收到安装包后在 Termux 里粘贴这一行（之后就都是 `acumen update`）：
  `su -c 'cat "$(ls -t /storage/emulated/0/Android/data/com.tencent.mobileqq/Tencent/QQfile_recv/acumen*.gz /storage/emulated/0/Download/acumen*.gz 2>/dev/null | head -n 1)"' | gzip -dc > ~/acumen/acumen.new && chmod 700 ~/acumen/acumen.new && mv -f ~/acumen/acumen.new ~/acumen/acumen && acumen restart`

## 1.25.0

- 修正自动回复「明明设好了却不回」：号主（机器人登录的就是这个号）自己在群里发触发词，以前一律不回——最常见的自测方式反而永远看不到效果。现在号主亲手发的话照常回，机器人自己发出去的消息仍不理，不会回复触发回复；不想被自己的规则接话，把新开关「号主自己说也回」（`owner_triggers`）关掉
- 「试一句」（控制台与群里的 `自动回复 试`）不再只看规则：插件总开关关着、这个群不在生效范围里、这条规则刚回过还在冷却（还要等几秒）都会说出来；没回时也说清是哪一步拦下的——那条规则停用着、只在别的群、私聊不回、要 @ 才回、超过包含匹配的字数上限，或者以指令前缀开头
- 正则用起来顺手了：群里 `自动回复 添加 /^(在吗|有人吗)$/ 在的～` 这样把触发词写在两道斜杠之间就按正则比；以前正则里的 `|` 会被当成「几个触发词」拆开，含「或」的正则在群里根本加不进去，控制台新建时也一样。`加词` 给正则规则加的也是一整条正则；控制台新建时触发词写成 `/…/`，比法自动切到「正则」
- 以指令前缀开头的消息照旧交给指令，但触发词自己带着前缀时照样回（比如精确匹配的「/菜单」）；原来的「指令不回」开关因此去掉
- 控制台的自动回复页更好上手：插件关着时规则面板顶上有一行提醒，点「打开」就生效；「回复规则」挪到指令列表之前；规则卡里不常动的几项（停用的群、私聊、合并转发、冷却）收进「更多设置」，收起时一行说清改过哪几项；触发词的说明随比法变
- 配置瘦身：冷却、限流与包含匹配的字数上限收进「防刷屏」（`[autoreply.limits]`），默认值适合大多数群；只给群里「添加」指令用的「默认比法」去掉，群里添加一律按包含匹配（写成 `/…/` 按正则）。老配置升级时自动挪过去，改过的值照旧保留

## 1.24.0

- 入群欢迎的内置占位符可以换成自己的说法：`{task}`（要做的事，按验证方式各一句：说任意一句话 / 发出口令 / 回验证码 / 算加法）、`{punish}`（后果：移出 / 禁言 / 只记一笔）、`{chances}`（还能再试几次）、`{greeting}`（按北京时间分早上、上午、中午、下午、晚上、深夜六段）、合并欢迎人多时的 `{name}`。比如把「发送验证码 4821」改成「在群里回复 4821 就好」，把「夜深了」改成「还没睡呀」
- 每句都能写几种说法随机一种，里面有自己的小占位符（`{answer}` 验证码、口令或题目，`{duration}` 禁言多久，`{left}` 还能再试几次，`{names}` `{count}`）与 `{甲|乙}`；全部删掉就换成空的。这几句插在别的提示中间，只认文字，放了 @、图片或表情会在保存时说明
- 控制台入群欢迎页新增「占位符的说法」一节：每句一个文案编辑器，预览直接套进真用到它的那条提示（如「验证说明」），这句垫底色标出来，改完一眼看出顺不顺；只能插这一句认得的小占位符。用不到的说法会注明（如超时选了移出时，禁言那句）。改完保存后，其他提示的预览与 `{task}` `{punish}` 芯片的说明立即换成新说法
- 老配置升级后自动补上默认说法，不用手动改
## 1.23.1

- 淘宝 / 天猫的分享口令不再截图：`m.tb.cn/h.xxxx` 那种短链不落商品页，只是唤起一次 App，落点（`web.m.taobao.com` 的 weex 回流页）纯靠客户端渲染，浏览器里打开只有一张白纸。这类链接现在与抖音、小红书的一样直接跳过；淘宝、天猫的商品页（`item.taobao.com`、`detail.tmall.com`）照旧截图

## 1.23.0

- 新插件「自动回复」：群里问到设好的触发词就自动回一句，新人进群反复问的下载地址、群规、用法不必再手打。回复可以写几种说法（每次随机发一种），文字里能插图、表情、@ 提问的人；也可以引用一条合并转发，整条存成回复。比法有精确、包含、开头、正则四种，比较前会去掉空格和标点、全角转半角，「怎么下载？」与「怎么 下载」算同一句
- 每群可以单独设置：规则可以只在某几个群回，也可以所有群共用；共用的规则能在个别群停用。群管理员加的规则只管自己的群，所有群共用的只有机器人管理员能改
- 防误触：包含匹配的触发词至少两个字，并且只看 40 字以内的消息；以指令前缀开头的消息不回；可以设成只在 @ 机器人时回；同一条规则每群 30 秒内只回一次，同一个人 120 秒内只回一次，每群每分钟最多回 6 次（都可调）；几条规则同时对上时只回最精确的那条
- 群里用「自动回复 添加 下载 安装包在群文件里～」加规则，回复可以多行、带图；也可以引用一条消息（文字、图片、合并转发都行）再发「自动回复 添加 触发词」。另有加说法、改、加词 / 删词、模式、转发、艾特、冷却、停用 / 启用、删除 / 恢复、看、试等子指令；群友发「问答」能看到本群可以问的触发词
- 控制台插件页新增「回复规则」面板：每条规则一张可展开的卡，修改后立即保存，存不上会在卡里说明原因并保留草稿；「新建规则」先填触发词和第一句回复；回复里可以从相册插图；删除能撤销，也能从「最近删除」里找回；上方的「试一句」随输入随试，能看到这句会不会触发、由哪条规则回
- 入群欢迎支持自定义占位符：把群规、下载地址这类常用的话起个名字（如 `{群规}`），各条提示里一点就插进去，改一处处处跟着变。内容里还能用内置占位符与 `{甲|乙}`，也可以写几种说法随机一种；每个群可以各写一份同名的，覆盖全局那份。控制台里新建、编辑，预览会把内容就地展开
- 入群欢迎的提示里也能写 `{image:文件名或链接}`，在指定位置插一张图

## 1.22.0

- 房间不再分「普通房间 / Agent 房间」：每间房都是同一个智能体，手边的工具分三档——**无工具**（只聊天，新建的房间都是这一档）、**联网**（按需搜索、读网页）、**全量**（终端与文件、联网、群聊动作、提醒与插件管控）。`房间?` 看现在是哪一档，`房间?联网`、`房间?全量`、`房间?无工具` 切换；全量只有号主与管理员能开，另两档谁都能切。切换档位不丢历史
- 无工具与联网两档用一份轻量的系统提示词，不再背着一整套管家规矩与十几 k 字的工具说明：回得更快、更像在聊天；问到实时信息时会提醒「发 `房间?联网` 让我上网查」，而不是编一个答案
- 升级时原来的 Agent 房间（管家大人）变成全量档，普通房间变成无工具档，每间房能做的事不变；旧写法 `##名称 agent`、`%agent`、`%chat` 照旧认
- 建房更省事：`##名称` 就能建，模型跟随默认模型；`##翻译 你是中英互译` 这样第一个词是中文就当提示词；`房间%默认` 改回跟随默认模型
- 新指令 `oai 用 <模型>`：一句换掉默认模型，所有跟随默认的房间一起换；可以只写供应商名（用它的推荐模型）、写全 `供应商/模型`，或写 `/%` 里的序号。回话里列出跟着换的与单独写了模型、没换的房间。`oai 用` 看现在用哪个、能换成哪几家
- 接上第一家能用的供应商时，默认模型若还指着一家没接的，就顺手换成刚接上这家的推荐模型：只有小米密钥的人发完 `oai mimo 密钥` 就能直接用
- 联网搜索与网页抓取：DeepSeek 官方接口配上了就总排在最前，手写的后端清单里没写 deepseek 也补在链首
- `oai` 帮助卡重做：页首一眼看到能不能用、默认模型、联网链与各家供应商，没接好时一句话说清怎么接；工具三档带刻度，指令按对话、房间、模型与接入、历史分组，照打的字与 `<占位>` 分色
- 帮助、控制、房间列表、模型列表这几类卡片按内容缓存成图：内容没变就直接发上次那张，不再每次开浏览器重出
- 模型列表的保留清单换成当前一代：GPT-6 / 6.1、Claude 5.5 全系（含 Haiku 5.5）、Gemini 4、Grok 4.7、DeepSeek V4.1、MiMo V2.6、豆包 Seed 2.0 Pro 等，上一代的旧型号不再挤在 `/%` 里；没改过旧默认清单的配置启动时自动换新，自己改过的不动

## 1.21.0

- 修正：普通房间读合并聊天记录里的图片时，整轮对话失败——「❌ 对话失败：… Failed to download image from http://127.0.0.1:3001/v1/proxy/internal:red/…」。机器人自己没取到图时，会把本机资源代理的地址原样交给模型服务商，对方当然访问不到。现在本机、内网与 `internal:` 地址取不到就丢掉这张图，并告诉模型「有 N 张图片没能取回、别猜」，其余内容照常对话；只有公网图片链接才交给服务商自己再试。取图遇到超时或 5xx 会先重试一次
- 公式真排版了：`/md`、智能回复卡与长文卡里的 `$…$`、`$$…$$`、`\(…\)`、`\[…\]` 与 ```` ```math ```` 围栏都转成 MathML，由浏览器原生排出分式、根号、求和积分、矩阵、分段函数（内嵌 New Computer Modern Math 字体子集，只有带公式的卡片才加载）。以前 `/md` 只显示等宽源码，智能回复卡更是不认公式，`$a_1 + b_1$` 里的下划线还会被吃成斜体
- 公式里的汉字按正文字体直排，不再被拧成斜体；过宽的块级公式自动缩进版心；写错的式子退回源码，`$5 到 $10` 这类金额不会被当成公式
- 聊天房间与搭话照文字发的消息里，公式换成能直接读的写法：`$x^2$` → `x²`、`\frac{a+b}{c}` → `(a+b)/c`、`\alpha \leq \beta` → `α ≤ β`；矩阵、多行推导、独立成行的公式不论长短都排成长文卡。普通房间带公式的短回复也改为出卡片
- `/md` 支持几个常用的行内标签：`<sup>` `<sub>` `<kbd>` `<mark>` `<u>` 等（只认不带属性的裸标签），不再当文字显示

## 1.20.3

- 榜外那句「N 次仍在禁言，只算到此刻」改成「只算已过的那段」：昨日、上月的榜截止在零点或月末，说「此刻」不对

## 1.20.2

- 修正：「本群今日禁言时长排行榜」把还没禁完的时间整段记进了今天——上午被禁言 9 天的人，榜上直接写着 9 天，比一天还长。现在只算落在统计区间里的那段：今天问就只算到此刻，一个人一天最多 24 小时；「昨日」「本月」也按各自区间的截止时刻截断
- 榜外补一句「N 次仍在禁言，只算到此刻」，免得拿灰条上的 9 天去对榜上的几小时。这种窗口截断不再被算成「提前解除」
- 「灰条禁言时长」榜仍是灰条上写多少记多少（本来就是那个口径），帮助里把两张榜的差别写得更清楚

## 1.20.1

- 修正：偶尔整轮对话失败，只回一句「❌ 对话失败：HttpError: Http client error: error decoding response body」。接口回的是 200，响应体传到一半连接被掐断（本机走代理时更常见），以前当成致命错误直接把这一轮作废
- 传输层断开、响应被截断、限流（429）与服务端 5xx 现在会自动换条连接重发，最多三次（含首次）：重发前先等半秒、之后翻倍，服务端点名了 `retry-after` 就按它的（最多 8 秒）。密钥错、模型名错、上下文超长这类重发多少次都一样的错误仍然一次就报
- 智能体房间的单轮请求也走这套；静默超时不重发（那是上游真的不说话，交给原来的重试）
- 失败回执把下层原因一起写出来，例如「…: connection closed before message completed」，不再只有干巴巴一句「解码失败」

## 1.20.0

- 控制台的配图列表换成图库编辑器：入群欢迎的 `join.images`（连同按群单独设置里的配图）现在一格方图一张——点开看原图，右上角 ✕ 移除、移除能撤销；「从相册选择」调系统图片选择器，一次可以挑多张，选完立刻收进本机 `data/welcome/`，配置里只写文件名，不用再去翻手机目录抄路径
- 收图有边界：只收解得开的图片（PNG / JPEG / WebP / GIF，按字节判、不看扩展名），单张上限 16 MB；超过 2560 像素或 3 MB 的先缩一遍再存，同一张图再传一次复用原来那份，不在数据目录里堆重复文件。缩略图按需生成并缓存在 `data/welcome/.thumbs/`，手机上打开配置页不必先拉原图
- 「粘贴链接」照旧可用：直链与手写文件名仍走原来的写入口径（立刻落盘、失败退回原样）

## 1.19.0

- 防撤回支持合并转发：收到时就把里面的聊天记录展开（先要内核那份，退回 resId），撤回时还原成一张合并转发发出来，作者、顺序、正文都在，图片和语音用收到时存下的本地那份。展开不到、或实现端不收这张卡片时退成文字聊天记录，不会只剩一句「撤回了一条合并转发」
- 防撤回支持引用回复：收到时就把被引用的原话取回来（先查自己记着的，再问平台），转存时正文前多一行「↪ 回复 张三：原话」；被引的那条也撤回或超出期限时写明「原文没取到」
- 一口气撤多条时，引用写在各自的节点正文里，合并转发退成文字聊天记录，跟着一起转
- 新增「合并转发连内容一起存」（`forward_records`，默认开）：关掉后只留文字聊天记录，不生成卡片
- 合并转发里的二次转发、@、视频、文件换成读得懂的占位，不会因为一个取不回来的资源拖住整条转存；一张卡片最多还原 40 条，多出来的写明还有多少条没转存
- 插件页写明这两类消息现在怎么转，并说明卡片发不出去时的退路

## 1.18.0

- 修正：国内网络不开代理时 `/更新`、`/查更新`、`/版本` 总是「查新版本超时」，自动更新也一直失败——以前只认直连 GitHub。现在同时问直连与几家 GitHub 加速站，第一份清单到手就用，下载按谁回得快挨个试：半分钟收不到数据、或者慢得不像话就换下一家，下坏了（校验不符、不完整）也换
- 发布清单改为签名：经第三方加速站转来的清单先验签，可执行文件再对校验和，对不上就不装。还可以在 `[restart] mirrors` 里自己补加速前缀
- 更新成功的回执写明是经哪一家下载的；失败时列出每家的原因（超时、连不上、HTTP 403……）
- 一行安装命令前面可以加加速前缀，脚本里的下载也会在直连与加速站之间换着试

## 1.17.2

- 防撤回存下的图和语音只留半小时、整个目录不超过 100 MB，超了先删最旧的（普通成员只能撤回两分钟内的消息，半小时足够）；以前要跟着原文留满 `retention_minutes`

## 1.17.1

- 防撤回转存图片更稳：以前图片要等撤回之后才去 QQ 那边现取，原消息一撤回常常就取不到了，而一张取不到的图会让整条转存连文字一起发不出去——所以时好时坏。现在图和语音在收到时就先取到本地（`data/anti_recall/media`，重启清空），撤回后从本地那份发；视频、文件撤回时现取。实在没取到的写成「[图片（没取到）]」，文字照常发
- 转存还是发不出去时，退一步只发文字（媒体写成「[图片]」），并在插件页写明原因，不再整条丢掉
- 插件页「先发一条试试」开了就能用，不必等插件先收到一条消息；打开插件前收的消息不在缓存里，这一点在页上也说清了
- 新增「自己撤回的也存」（`self_recalls`，默认关）：号主在 QQ 里亲手发又撤回的也转存，方便拿自己的消息试；机器人自己发的、机器人或号主撤别人的（管群）照旧不存。插件页的字段换成中文名

## 1.17.0

- 入群欢迎大升级：每条提示（欢迎、送别、被移出、验证说明、倒计时、答错、通过、未通过）都可以写好几种说法，每次随机发一种；全部删掉就是不发
- 占位符更多：`{greeting}`（早上好 / 晚上好……按北京时间）、`{date}` `{time}` `{weekday}`、`{member_count}` 群人数、`{avatar}` 新人头像、`{image}` 配图放在哪、`{face:14}` QQ 表情、`{甲|乙}` 随机片段；合并欢迎时 `{name}` 是「小林、阿杰」这样的一串、`{count}` 是人数
- 入群验证四种方式（`verify.mode`）：回随机验证码（新的默认）、算一道加法、发出口令、说任意一句话；口令比对不分大小写、空格与全半角，数字要整串对上（12 不算答对 123）。可以限答错次数（`attempts`），答错回一句提示、15 秒内只回一次，用完次数直接按超时处理
- 欢迎、送别、验证结果都可以过一会儿自己撤回（`recall_seconds`），群里不留一长串欢迎；带验证码的欢迎等验证有了结果再撤
- 群主、管理员在群里发「欢迎」看本群的设置与待验证名单；「欢迎 预览」把欢迎（或送别、验证、提醒、答错、通过、超时）对自己发一遍看效果；「欢迎 放行 @某人」手动放行
- 默认文案重写：短到一屏读完、后果写明白、不凶。还在用旧默认文案的会自动换成新的，自己改过的原样保留；旧的 `verify.code` 并进 `verify.mode`
- 控制台的入群欢迎配置页重做：字段按「欢迎 → 送别 → 入群验证 → 加群申请 → 生效范围 → 按群单独设置」排，每项有中文名（键名作小字留在旁边）；提示换成文案编辑器——每种说法一个输入框，下面就地画出群里看到的样子（@、配图、表情画成小块，写错或这里用不了的占位符标红），点芯片把占位符插在光标处，加、删说法随手撤销；下拉框显示「移出群聊」而不是 `kick`；只在某个选项下才用得到的项会说一句；以秒计的数字旁边换算成「5 分钟」
- 控制台所有插件的配置都改按配置参考里写的顺序排，不再按键名字母序
- 修正：被移出的送别里 `{operator}` 取到的是被移出者自己的名字

## 1.16.0

- 控制台默认换成柔和配色，以久看不累眼为第一原则：配色风格默认从「原色」改为「柔和」（主色彩度收到原来的六成，正文不再是近黑），想要原来的样子在「设置 › 外观」选「原色」
- 运行卡与日志台不再是压在浅色页面上的两块深色：浅色里是一张淡淡的主色调卡片和一张浅灰纸，深色里才是深底，眼睛不必在一屏里来回适应两种亮度；选中的插件行改为淡底深字
- 深色模式不用近黑底：页面与卡片抬到 M3 基线深色那一档（页面 T6、卡片 T10–T22），浅字不再在黑底上起光晕；增强对比度时仍按算法拉开
- 配置说明、列表副标题这些读得最多的字从 13.5px 调到 14px
- 自选过主题的设备会在登录后按原来的选择用新的取色表重算一次；WCAG 2.2 AA 对比度审计在 3 档宽度 × 明暗下全过

## 1.15.1

- 修正 `acumen` 管理命令把管理面板当成机器人：机器人停着、面板还开着时，`acumen status` 显示「运行中」，`acumen start` 说「已在运行」不去启动，`acumen stop` 等满 30 秒说「还没停下」。现在只认机器人本身的进程

## 1.15.0

- 奶龙提醒可以顺手管群了（默认关）：打开 `[nailong.manage]` 后，账号是本群群主或管理员、这张图又认得有把握（大模型复核确认、教过、表情名写着，或只用本地模型时分数到 0.9）时，撤回那张图、按近 24 小时第几次禁言（默认第一次只撤回，之后 10 分钟、1 小时），并在群里 @ 当事人说一句为什么，两分钟后自己撤掉。三样缺一样就照旧只提醒，提醒里写明差在哪；发图的是管理员时从不动手
- 管理功能始终是提醒的附属：做了什么写进那条提醒（新占位符 `{action}`），认错了照旧回「不是」——没到期的禁言立即解除、群里那句说明撤掉，撤回的图私聊「看 编号」能取回原图，改判的这次不计入以后的次数。`/奶龙` 状态多一行「群管理」，说清本群会不会动手
- 新配置 `[oai] agent_owner_only`（默认关）：智能体房间（管家大人与 `##名字 agent` 建的）只给号主与 `ctl.admins` 用。客人叫它只回一句「只对号主与机器人管理员开放」，同一人十分钟内只说一次；客人发来的文件也不会先落进智能体的收件箱。普通对话房间不受影响
- 依赖全部升到最新：Rust 1.99（rust-version 同步）、rig-core 0.45（客户端整套换新，请求仍只走通用的 `/chat/completions`，用真 DeepSeek 跑过带多步工具调用的对话）、jieba-rs 0.11、sha2 0.11、tokio 1.54 等
- 修正：奶龙的 `threshold`、`ask_floor` 等小数写回配置时成了 `0.20000000298023224`，控制台里也照样显示；现在按最短的写法存

## 1.14.0

- 控制台新增「设置 › 外观」：Material 3 Expressive 主题配置。九枚预设主题色、系统取色器自选、从图片取色（与安卓壁纸取色同一套 Celebi + Score）；六种配色风格（原色 / 柔和 / 鲜明 / 跳色 / 素雅 / 黑白）各带三色小样；明暗、对比度（标准 / 中 / 高，或跟随系统的「增强对比度」）与字号（小 / 标准 / 大 / 特大）。改了立刻生效，不设保存按钮，成功不出提示，只有同步失败才说
- 配色由内置的 Material Color Utilities 0.4.0（2025 规范）在页面里算，默认靛青下与原有令牌逐项一致；换了主题色，运行卡与日志台也跟着色相走。算好的样式记在本机，下次打开首帧就是它、不闪默认色；主题色、风格、明暗、对比度同步到 `data/console/theme.json`，换台设备打开也是同一个样子，字号只属于这台设备
- 群聊更安静：智能体在回上一句时，同一个人这一轮再催只提醒一次（以前每发一句回一句「正在生成中」），提醒里直接写出这个房间怎么停；只叫名字不带内容时说清该怎么接
- 入群验证的倒计时提醒默认只在剩 60 秒时发一次，新提醒顶替旧的；新人通过、超时或离群后，自动撤掉群里挂着的提醒，聊天记录里不留过期的「还剩 30 秒」
- 「转链接」只回链接本身，去掉「✅ 已提取图片：」这一行
- 奶龙提醒的「今天第 N 张」与记录总数把去重期间的重复也算进去：提醒仍只发一次，计数不缩水；记录列表里另标「后又发 N 次」

## 1.13.0

- 奶龙拦截改成「奶龙提醒」：认出奶龙、奶蛙图后不再自动撤回、不再禁言、也不在群里说话，只把原图与来龙去脉发到号主私聊或指定群（`notify_targets` 写群号或 `private:QQ号`，可写多个），由管理员确认后手动处理。刚上线时误判不再造成既成事实
- 提醒自带去重：同一群同一个人 `repeat_minutes`（默认 30）分钟内只提醒一次，期间再发同一类图只记次数（记录里显示「后又发 N 次」）；全部群每小时最多 `max_per_hour`（默认 30）条，超出只记录、不再提醒，免得刷屏
- 配置随策略收窄：去掉 `recall`、`mute_seconds`、`window_hours`、`report`、`report_target` 与三套对群文案，换成 `notify_targets`、`notify_image`、`repeat_minutes`、`max_per_hour`、`notify_text`；「不是」只记住这类图不提醒、把这次标成已改判，不再需要解禁与补话，喊冤转达一并删掉
- 控制台插件详情把「指令」提到开关之后、配置之前：配置多的插件不必滚过整页才看到怎么用；没有指令的插件不再显示空段落，详情顺序固定为开关 → 指令 → 现在的情况 → 配置 → 与默认值的差异

## 1.12.0

- 测试瘦身：删掉 9 个一次性脚本（约 3,200 行真机 / 卡片 / 控制台回归）与 195 条重复单测，只留 70 条覆盖纯解析与统计的单元测试，加一条 `tests/smoke.py`——隔离目录里用控制台适配器走完启动、`/echo`、`/ctl`、配置写回与退出。单测从 18.6 秒降到 1.3 秒，维护面少了一大半；真机取片、真模型、版式核对不再进仓库
- 框架分层：链接归类、内网准入、文件名与截断、分词、消息记录实体各自下沉到 `links` / `net` / `storage` / `text` / `db::entity`。网页截图不再依赖视频解析插件，智能体联网不再依赖网页截图，重启、入群欢迎、奶龙、智能体也不再从 ctl 借「谁是管理员」——ctl 只负责改配置
- 插件开关只留一处判定；流水线与四个生命周期钩子共用一份按注册表编号的开关快照，不再为每个插件各加一次读锁
- 修正：初始化失败的插件不再被当成「已启动」。它的消息指令先不接，等 `/ctl on` 或下次重启重试；以前失败也照常接消息，可能带着半截状态跑

## 1.11.0

- 填一把 DeepSeek 密钥，内置的「管家大人」就能用：号主发一句 `oai deepseek sk-…` 即可——地址自动补成官方的，密钥先请求一次模型列表验过才存（复制漏半截会直接说「拒绝了这把密钥」），存好自动撤回带密钥的那条消息；回话里说明管家大人用哪个模型（默认 deepseek-flash）、联网走哪条链（DeepSeek 官方搜索与抓取排最前）
- 修正新装时管家大人默认不能用：它的模型被写成了中转站的默认模型，只配了 DeepSeek 的用户一问就是「API 未配置」；现在它跟随 `[oai] agent_default_model`，老配置里抄错的那一份升级时改回来
- 修正 `管家大人%deepseek/deepseek-flash` 会把内置智能体悄悄变成不调工具的普通房间：`%` 现在只换模型、不改房间类型；要换类型明写 `房间%agent` / `房间%chat`。只写模型名（`%deepseek-flash`）时自动找出是哪家的
- 认得 15 家供应商：DeepSeek、小米 MiMo、硅基流动、Kimi、智谱、阿里云百炼、火山方舟、MiniMax、OpenRouter、OpenAI、Anthropic、Gemini、xAI、Groq、本机 Ollama。`[oai.providers.<名字>]` 只填 `api_key` 就行（地址取官方），留空还会读环境变量（如 `DEEPSEEK_API_KEY`）；自己的中转站发 `oai 名字 地址 密钥`，清掉发 `oai 名字 清除`。只有号主与管理员能改
- 发 `oai` 先看接入状态：管家大人用哪个模型、能不能用，每家供应商接没接上、密钥从哪来。哪家没配好时管家大人的报错直接写出缺什么、去哪儿申请，以及已接好的另一家怎么换
- `/%` 同时列出默认接口与各家官方供应商的模型（各自成组，语音、向量这类不能对话的不列）；`/#` 与 `房间/$` 写出智能体房间实际用的默认模型
- 不再内置画图、音乐、视频预设房间：升级时老配置里那几十间一并移除（自己建的房间不动），`/#` 里只剩管家大人和自己建的房间。画图、写歌、拍片照旧可以自己建房间用

## 1.10.0

- 奶龙识别大幅变准：分类头用约 7 万张人工复核过的图重训（以前不到 1 万张，标签还很脏），负样本里加进了大量真实群聊图片与商城表情。在没参与训练的 1.1 万张图上，把普通图误认成奶龙的比例从 6.1% 降到 0.2%（群聊截图以前近一成会被当成奶龙），奶龙认出率 82% → 100%，奶蛙 92% → 94%
- 可以请多模态大模型把关：oai 里配了 DeepSeek（或别的多模态模型）时，默认本地模型先筛，觉得像的再交给大模型确认，它说是才撤。真实群图只有约 1.4% 需要问，奶龙、奶蛙认出率近 100%。问过的图记住结论不重复问，每天最多问 300 张；接口出错或名额用完时宁可漏掉一张，也不撤错别人的图
- 新配置 `judge` 选认图方式：`auto`（默认，配了就复核）、`local`（只用本地，离线免费）、`hybrid`、`ai`（每张都问）；`ai_model` 选复核模型，写法同 oai 的 `供应商/模型`。「/奶龙 测」同时列出本地分数与大模型的看法，状态里显示今天复核了几张
- 只用本地模型时默认阈值从 0.8 调到 0.5（新模型在 0.5 的误判率比旧模型在 0.8 还低得多）

## 1.9.0

- 奶龙拦截没看群也不怕杀错：每次撤下的图另存一份、编上号，抄到号主自己的私聊（原图 + 哪个群、谁发的、凭什么认的、怎么处理的）。认错了在私聊里引用那条回「/奶龙 不是」就改判：解除禁言、撤掉提醒、不计次数，并在群里 @ 当事人说一声
- 被误拦的人可以自己喊冤：引用机器人的提醒发「/奶龙 不是」，转给号主核对（不能自己给自己改判），群里回一句「已转给号主核对」
- 「/奶龙 记录」翻近几天拦下的（群里看本群，私聊看全部），「/奶龙 不是 编号」不引用也能改判，私聊里「/奶龙 看 编号」再看那张图。记录与原图留 7 天（`keep_days`），重启不丢——以前提醒和原图的对应只记在内存里，重启后引用提醒说「不是」就认不出了
- 提醒文案留空（只撤不说）时也照样记下、能改判；抄送可用 `report = false` 关掉，或用 `report_target` 改发到别的群、别的私聊

## 1.8.0

- 奶龙拦截也管 QQ 表情商店的动画表情了：以前只看普通图片，商城表情（消息里只有表情编号、没有图片地址）一张都不看，只能引用了用指令测。现在按编号到 QQ 的表情资源站取图识别（动图取不到退到静图），认出来照样撤回、提醒、按次数禁言
- 同一个商城表情处处是同一个编号：看过一次就按编号记住结论，再有人发连图都不用下，刷屏时也撤得快
- 表情名里写着奶龙、奶蛙的（如「[奶龙摇摆]」），模型没认出来也照拦；教过「不是」的照样放过。只想管普通图片可设 `check_mface = false`，指令里引用商城表情测分数、纠正不受影响
- 拿 5 个群近期真实出现的 30 个商城表情实测，没有一个被误判（最高 32%，阈值 80%）

## 1.7.0

- 新插件「奶龙拦截」：认出群里的奶龙、奶蛙图（含动图），撤回并按次数加码禁言——默认第一次只撤回提醒，之后 10 分钟、1 小时、1 天。升级后在控制台插件页或用 `/ctl on nailong` 打开即用，识图模型（约 45 MB）在打开时后台自动下好，Hugging Face 不通走国内镜像
- 认错了一句话纠正：管理员引用机器人的提醒发「/奶龙 不是」，记住这类图不拦、解除这次禁言、这次不计入次数；漏掉的引用后发「/奶龙 是」。教过的图优先于模型，新冒出来的变体教一两张就认得。任何人引用一张图发「/奶龙 测」可看分数
- 识图用 MobileCLIP-S0 图像向量加本仓库用公开数据训的分类头，纯 Rust 推理，手机上一张约 0.25 秒。同一份留出测试里奶蛙表情包认出约八成、普通表情包 533 张误判 0–2 张；现有开源模型要么认不出奶蛙（YOLOv11 只认出 34%），要么误判太多（YOLOX 把 17% 的普通表情包当成奶龙）。账号不是管理员时只引用那张图提醒一句；群主、管理员与机器人管理员发的不管
- 防撤回开了就能用：去处留空直接发到号主自己的私聊（QQ 里和自己的会话），不再先找 ctl 管理员。插件页多了「现在的情况」：转存到哪、这次运行转存了几条、几次没找到原文与原因，还能「发一条试试」确认那边收得到
- 修正防撤回一直「没记着原文」：QQ 的撤回通知带的是消息序号而不是消息号，对不上收到时记下的原文。根子在知弦，0.37.1 已修（需重启手机生效）
- 修正别的手机上控制台图标显示不出来：图标改为直接内联字形，不再靠 `<use>` 引用精灵图（不少手机自带浏览器与 App 内置浏览器画不出）；品牌标记、空状态图标、开关勾号补上 `-webkit-mask`，Chromium 120 以前的内核不再显示成色块；网页图标补 PNG 版，`/favicon.ico` 改回位图

## 1.6.0

- 群里就能更新：`/版本` 看当前版本与有没有新版，`/查更新` 立即查一次并带上这一版的说明，`/更新`（号主与管理员）下载、校验、换上后平滑重启。回执先发出去再重启，源码构建、已是最新、正在维护、下载失败都会如实回一句
- 自动查新不再只等启动和每天 04:30：新增 `check_interval_hours`（默认 6 小时）周期检查，白天发布的版本不必留到第二天
- 查询与更换共用一个上限与一把锁：群指令等 15 秒没有回应就作罢，两次更新不会同时换文件

## 1.5.0

- 修正底栏液态玻璃拖到最后一格时越出屏幕右缘：形变改为直接算进胶囊的盒子（宽高与位移），不再在同一元素上叠加 `transform` 与 CSS `scale`；玻璃同时被夹在导航坞的内容盒里，贴边时向里堆。落格回弹只画在高光层，不牵扯位置
- 控制台的「连接」区显示账号头像：QQ 优先用登录快照里的头像（没有时按号拼出公开头像），微信等不提供头像的实现端退成名字首字；平台标签改说「QQ」「微信」，不再直接摊开协议码
- AI 资讯的夜间免打扰补齐了后半段：静默时段内不抓取也不推送，结束后**不再补发**夜里攒下的资讯（原先会在早上集中倒出一串迟到的快报，照样吵人）。默认仍是全天推送，用 `/ai静默 23:00-07:00` 或配置里的 `realtime_quiet_start` / `realtime_quiet_end` 开启
- 控制台回归测试补上拖到最后一格的玻璃边界与连接区头像断言

## 1.4.1

- 控制台插件列表：新增「全部 / 已启用 / 已停用」状态筛选（带个数）；分类筛选在手机上改为换行排开，不用再左右滑

## 1.4.0

- 控制台的配置列表不用再手写 JSON：前缀、别名、关键词、模型关键字、提醒秒数这类列表，每一项是一枚芯片——回车添加、一次粘贴多行就拆成多项、点一项改、✕ 移除并能撤销、按住拖动或 Alt+方向键排序；时间点用系统的时间选择器并自动排序，星期是七枚「周一…周日」开关
- 每群单独设置（入群欢迎）、推送目标偏好（AI 资讯）、供应商与搜索后端（智能对话）能在网页上直接添加、删除；每群单独设置里的某一项可以「沿用上层」，随时再补回来。群与私聊对象从名册里选，供应商从常用名字里点选或自己起名
- 每一项配置和默认值比：改过的标「已改」，旁边一枚「恢复默认」只重置这一项
- 一节配置的 `enabled` 排到最前当总开关，关着时提示这一节暂不生效；点设置行的文字也能切换开关
- 配置项多的插件（智能对话、搭话、AI 资讯……）可以按键名或说明筛选
- 每节配置的说明显示在小标题下；密钥框不回显，留空表示不改，只收新输入的值
- `verify.action`、`peak.mode` 改成下拉选择；群管理排除名单、防撤回的忽略名单改用名单编辑器（从群 / 好友里选）
- 修正：设置页把指令前缀全部删掉（不用前缀）会被误拒

## 1.3.1

- 号主自动是管理员：登录账号本人在 QQ 客户端里亲手发的消息可以用 `/ctl`、`/restart` 等管理指令，不用再把自己写进 `ctl.admins`；`admins` 只用来加号主之外的人。机器人自己发出去又回声进来的那一份不算，即使名单里写着登录号
- 防撤回的 `target` 留空且没有管理员时，发给号主自己

## 1.3.0

- 新插件「入群欢迎」（`[welcome]`，默认关）：进群 @ 一句欢迎、可配图，退群送别，同时进群的人可合并成一条；入群验证——新人限时发出指定内容、任意一句话或随机验证码，按剩余时间 @ 他倒计时，超时移出或禁言，验证名单落盘、重启后接着计时；加群申请按附言关键词自动同意或拒绝；每个群可单独改文案与开关
- 新插件「防撤回」（`[anti_recall]`，默认关）：有人撤回消息时把原文转存到指定的群或私聊（默认私聊第一位管理员），群黑白名单收窄范围，一口气撤回多条合成一条合并转发
- 智能体（管家大人房间与搭话）在群管理开放时能处理加群申请（`approve`）、发群公告（`announce`，可置顶、可配图）；管理栏列出本群待处理的申请，搭话的群聊记录里也看得到「加群申请」（发公告需要知弦 0.37.0）
- 控制台：有新版本时顶栏出现「更新」，一键下载、校验、换上并重启
- 控制台：底部导航的胶囊在点按换页、按住拖动时化成液态玻璃透镜，随速度拉长、落格回弹后凝回实心；减少动态与减少透明度时自动收敛
- 管理面板（`acumen-panel`，默认端口 7800）：知微停着也打得开同一张页面，显示「已停止」与终端日志，能在网页上启动、停止、重启、更新；知微在跑时与控制台无异。`acumen ui` 优先打开它

## 1.2.0

- 自动更新不必等到每天例行维护：每次启动（含重启）半分钟后查一次新版本，有就换上，等群里安静了再重启；十分钟内查过的就不再查

## 1.1.0

- 群管理：账号在群里是群主或管理员时自动开放，搭话以这个群的一名管理员身份管群——照群规（`data/ambient/rules.md` 与 `rules/<群号>.md`）提醒、撤回广告、禁言、踢广告号，口吻不变，不写公告腔
- 管家大人房间只替号主和本群群主、管理员执行群管理，客人吩咐的一律不做
- 能撤回群友的消息；群主、管理员与号主罚不动；每群每天的管理次数有上限（`management_daily`）
- 每次管理动作带理由记进管理记录，下一轮看得见前科，好按次数加码、不重复罚
- 新配置：`management_auto`、`management_excluded`、`management_daily`（`[ambient]` 与 `[oai.chat]` 各一套）

## 1.0.1

- root 守护重启时连同它正在等的计时一起结束，更新后新守护能立即接班
- `acumen` 以 runit 记下的进程为准判断是否在运行，可执行文件被替换过也认得出

## 1.0.0

- 在 Termux 里一行命令安装：下载发布版、装好浏览器、中文字体与依赖、配好保活，启动后打开控制台
- 新增管理命令 `acumen`：启动、停止、重启、状态、日志、更新、卸载
- 连接跟随知弦 / 知言模块的端口与令牌，装好模块就能连，不用填写
- 保活：runit 托管进程、唤醒锁、省电白名单，root 守护负责开机自启与被清理后拉回
- 每天例行维护：自动更新到新版本，等群里安静下来再平滑重启；时刻可配多个
- 内存超过 1024 MB 时平滑重启
