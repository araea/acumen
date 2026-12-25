# 知微 3.21.0 设计说明：首页右滑抽屉与日志分轨

## 0. 最终结果（问题 → 根因 → 方案）

| 反馈 | 根因判断 | 3.21.0 结果 |
| --- | --- | --- |
| 首页从左往右滑想直接打开侧边栏，但侧边栏按钮在右上角，方向不一致 | M3 Navigation Drawer / Apple HIG 都把抽屉定义为「从左侧进入」的空间，触发图标应位于 leading（左上）位置；旧版只在屏幕左缘 24px 内可拉出抽屉，首页右滑被当作「没有上一页」而静默失效，右上角菜单键与手势方向相反 | 菜单键移到顶栏最左侧（44×44，`aria-label="打开导航菜单"`，与抽屉/品牌同一 leading 序列）；首页任意非交互区域向右滑直接跟手拉出抽屉（阈值 84px 或速度 0.45，与左缘手势共用同一物理动画/遮罩/焦点恢复）；其他页面保留左缘右滑开抽屉 + 主区左右滑切换页面，不冲突 |
| 实时日志看不到群聊消息/群事件；又怕它们刷屏看不到系统日志 | 入站消息、成员进出、禁言、请求等事件从未进入统一日志流，旧日志页只合并宿主与插件运行日志；单独写插件需要安装/单独进程/额外延迟，还拿不到宿主侧的全部通知与动作 | 宿主内置「消息与事件」时间线（`logs/events.jsonl` + 内存 5000 条环形缓冲 + SSE），与系统日志分轨；日志页顶部 M3E 分段控件切换「消息与事件 / 系统日志」，默认仍是系统日志不刷屏，需要时一键查看 |
| 系统日志读取/刷新偏慢 | 旧 `/api/logs` 每次请求都重新读取目录下全部 `.log` 文件、逐行脱敏并排序 | 增量 `LogStore`：按文件 inode/mtime/字节偏移只解析新增行，常驻最近 80000 行；250ms 目录快照合并突发请求；按目录修订 + 查询条件缓存序列化 JSON 字节；20 文件 × 4000 行基准 686ms → 6.24ms 中位（**140.3×**，`docs/logs-events-results.json`） |

## 1. 规范与参考

- **Material 3 Expressive（Navigation Drawer / Navigation Rail / Segmented Button / Motion）**：抽屉由 leading navigation icon 触发，宽度不超过 360dp；分段控件圆角胶囊 + 选中态纸面抬升；动效使用无反弹 `cubic-bezier(.2,0,0,1)`，手势跟手、松手按距离/速度判定；触控目标 ≥44px。参考 <https://m3.material.io/components/navigation-drawer/overview>、<https://m3.material.io/components/segmented-buttons/overview>。
- **Apple HIG**：抽屉/列表遵循 leading 触发与空间一致性；直接操作（手指拖动即预览位移与遮罩），可中断；所有按钮至少 44×44pt；尊重 Reduce Motion。
- **WCAG 2.2 AA**：分段控件与筛选 chip 使用 `aria-selected`/`aria-pressed`，事件类型同时有图标 + 中文徽标 + 颜色（不只靠颜色）；焦点在搜索时更新列表不丢焦点；深浅主题文字对比度 ≥4.5:1；360/390/1280 无横向溢出。
- **项目约束**：沿用 3.17–3.19 的「石墨 · 纸感」令牌与纸面层级；消息时间线使用纸面（与系统日志终端深底区分），不新增散落色值；不改插件包，宿主即插即用。

## 2. 方案对比与实测

### 2.1 侧边栏入口与首页右滑

| 方案 | 结构 | 体验/实测 | 结论 |
| --- | --- | --- | --- |
| A 保留右上角菜单 + 仅左缘 24px 拉开 | 菜单在 `.top-actions` 右侧 | 面板从左侧出现、图标在右侧，方向相反；首页右滑无反馈；左缘热区仅 24px，普通手指从页面中部右滑完全无响应 | 否；认知与空间方向不一致 |
| **B 菜单移到左上 + 首页全表面右滑（采用）** | 顶栏顺序：导航键（44×44，距左 12px）→ 品牌（左 62px）→ … → 指令；首页 `#content` 内非交互区域右滑 → `drawer-open` 手势，持续跟手位移 + 遮罩渐变，松手按 84px/0.24w 或速度 0.45 吸附开关；其他页右滑仍是上一页，左缘仍在所有页可用 | 真实 Chromium 360px：菜单键 44×44、位于品牌左侧且 `left=12`；首页中段右滑 190px 抽屉打开、遮罩显示、`transform` 清空归位焦点；42px 小滑动不误触；原左缘手势、抽屉左滑关闭、Alt+M 全部保持 | **采用**；符合 M3 leading icon 与抽屉方位，手势与按钮同向，可发现性与直觉一致 |
| C 仅品牌 Logo 长按/点击开抽屉 | 不增加顶栏按钮 | 与「回到首页」语义冲突；长按不可发现；无键盘等价 | 否；违反直接性与可发现性 |

### 2.2 日志分类

| 方案 | 数据来源 | 优点/代价 | 结论 |
| --- | --- | --- | --- |
| A 保持合并日志，把消息直接写进 `plugin-host.log` | 宿主/插件日志文件 | 消息与报错混在一起，刷屏掩盖关键日志；搜索过滤只能靠文本，无法按群/类型/方向结构化 | 否；正是用户痛点 |
| B 写一个独立日志插件订阅事件 | 插件进程 + 宿主路由 | 要安装启用；额外进程与 IPC 延迟；全局过滤在路由前就截断，收不到被过滤消息；无法记录宿主自己发送/群管动作；插件崩溃就丢事件 | 否；架构位置不对 |
| **C 宿主内置「消息与事件」时间线 + 系统日志保持独立（采用）** | 宿主 `eventlog.rs` 在入站处理入口、发送成功点与群管 API 成功点采集；`logs/events.jsonl` 追加 + 8MiB 轮转 + 内存 5000 条环形缓冲；`GET /api/events` 支持 `after_id/kind/q/platform/group`，`GET /api/events/stream` SSE | 零插件零延迟；覆盖消息（含媒体段）、撤回、进群/退群/被移出、禁言/解除、入群申请、好友事件、头衔变更、机器人改头衔/移出/禁言/撤回/审批与发出消息；群名/成员名自动记忆，后续动作直接显示人类可读名称；重启从 JSONL 恢复；与系统日志互不污染 | **采用**；功能完整且与现有宿主事件流水线同源 |

### 2.3 日志页信息架构

- **分段控件**：左侧「消息与事件」/右侧「系统日志」，默认系统日志（保持旧习惯、避免消息刷屏）。两个 tab 各自缓存数据与筛选状态；切换不丢筛选，SSE 连接按当前轨切换。
- **消息与事件**：搜索框 + 会话下拉（按消息量排序，群名/私聊去前缀）+ 平台下拉（QQ/微信）+ 四枚分类 chip（全部/消息/事件/发出，带计数）+ 跟随最新开关 + 实时推送状态。时间线每行：类型色块图标 + 徽标 + 会话名 + 平台/来源插件 + 时间；消息显示发言人/ID/消息尾号/正文/媒体段（图片、表情、视频、语音、文件、合并转发、@、引用）；事件显示人话句子（如「u-admin 将 被移出的人 移出了群聊」「机器人将 号主 的群头衔设为『永久摸鱼王』」「新同学 加入了群聊」）与成员 ID/原因/引用原文。
- **长列表性能**：默认只渲染最近 200 条（`content-visibility:auto` 虚拟占位），顶部「显示更早的 200 条」按需追加到 1200，避免几千行一次性建 DOM；SSE 新事件 320ms 合批追加，不打断输入焦点。
- **系统日志**：保留原三列终端时间线、级别/来源/关键词筛选、SSE 3 秒合批与复制导出；后端切换为增量缓存后 UI 无感、返回内容字段完全兼容。
- **首页入口**：快捷入口文案更新为「实时日志 · 消息 · 事件 · 系统」；首页「实时动态」仍只显示系统日志，避免首页被消息淹没；搜索「运行日志」改为「日志与事件」，关键词补充消息/群事件。

## 3. 实现要点

- **宿主** `crates/host/src/eventlog.rs`：`EventLog`（环形缓冲 + JSONL 持久化 + 广播通道）；`inbound_record` 从 `InboundEvent.raw` 提取群名、成员昵称、操作人、头衔、禁言时长、申请附言、消息段；`outbound` 在 `receipts.rs` 成功发送处记录文本/文件/图片/视频/语音/表情；`action` 在 `services.rs` 的 `group_action`、`recall_message`、`satori_api` 成功处记录移出/禁言/头衔/撤回/审批等；正文沿用 `redact_log_line` 脱敏（`?t=` 与 token/api_key 等）。
- **宿主** `crates/host/src/logstore.rs`：`LogStore` 增量读取（inode 变化/截断/同长度重写自动重置）、`LogEntry` 时间戳解析与级别分类、250ms 目录快照 TTL、80k 行上限、修订号 + 查询键缓存 JSON 字节；`api_logs` 直接返回缓存字节；保留 `/api/logs` 既有字段 `entries/lines/files/total/returned`。
- **宿主路由** `console.rs`：新增 `/api/events`、`/api/events/stream`（鉴权、`after_id` 断点续推、broadcast Lagged 自动补 500 条快照、15s keepalive）。
- **前端** `res/console/{index.html,app.js,ui.css,logs.css,workspace.js,workspace.css}`：顶栏 leading 菜单键；抽屉手势从左缘扩展到首页内容面；日志页分轨 UI 与 SSE；新增 `logs.css` 纸面时间线样式、深色/减少动态/强制色适配。
- **测试** `tests/logs_events.py`（29 项：API 鉴权/形状/字段/过滤/SSE/脱敏/JSONL 落盘/重启恢复/缓存 140.3×/UI 14 项）与 `scripts/ui_logs_events_e2e.mjs`；`scripts/ui_redesign_e2e.mjs` 增补 `nav.menu_button_leading_left` 和 `gesture.home_swipe_right_opens_drawer`；`scripts/ui_prod_check.mjs` 增补 `logs_split_tabs` / `events_timeline`。

## 4. 验收证据

- `docs/logs-events-results.json`：29/29 通过（含 UI 14 项）；系统日志缓存基准 20 文件 × 4000 行（9,137,800 B）冷读 875.06ms → 热读中位 6.24ms = **140.3×**；事件时间线 API/SSE/持久化全部通过。
- `docs/redesign-ui-results.json`：`scripts/ui_redesign_e2e.mjs` 64/64（新增菜单位置与首页右滑抽屉）；`docs/screenshots/v321/` 提供日志分轨 390 浅色 / 360 深色 / 1280 浅色与系统日志样张。
- `scripts/ui_prod_check.mjs` + `tests/ui_prod_check.py`：夹具通过（新增 `logs_split_tabs`、`events_timeline`，只读边界与私有输出边界保持）。
- 全量回归 `scripts/run_suite.py --jobs 3`、`cargo test --locked --offline --workspace` 结果见 `docs/test-suite-results.json` 与 `docs/RELEASE.md`。
