# 测试与验收（7.0.0）

## 7.0.0（OAI 2.0 全量智能体修复、Satori/QQ 全能力与数据库/命令通道）

- Rust：`cargo test --locked --offline --workspace` 全过；`acumen-host` 23 passed / 0 failed / 6 ignored（新增 `satori_api_normalizes_platform_action_and_classifies`、`satori_api_rejects_unsupported_and_unknown`）；`acumen-oai` 20 passed（新增管理员空名单/qq-client/manual_self 身份与 host shell 默认值）；`acumen-storage` 3 passed（只读查询列名/截断/拒写与 PRAGMA 后仍拒写）。
- **新增 `tests/oai_agent_full.py` 11/11**：`admins` 完全留空时 full 档挂载完整工具（satori_history/history_search/satori_api/db_query/bash/run_terminal/读写/群聊/子助手）；本群聊天记录读取与关键词 SQL 过滤；`history_search scope=all` 跨群与私聊命中；`satori_api` list/describe/logins、QQ 原生 `message_search` 裸动作自动 internal 路由、QQ 专有 `special_title` 写动作落到 mock 模拟器；`db_query` 只读 SQL 返回列名/row_count/read_only；`bash` 真实宿主 shell 查到 `data/acumen.db` 消息数。
- 回归：`tests/tools.py` 13/13、`tests/oai_ext.py` 23/23、`tests/oai_image_search.py` 20/20、`tests/memory_recall.py` 7/7、`tests/memory_search.py` 37/37、`tests/config_truth.py` 17/17、`tests/plugins.py` 306/306、`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`tests/receipts.py` 29/29、`tests/redesign.py` 60/60 UI + host 检查（同步更新 6.9 设计基线的旧断言）、`tests/faults.py`、`tests/delivery_and_recall.py`、`tests/e2e.py`、`tests/features.py`、`tests/gles.py`、`tests/host_apis.py`、`tests/install.py`、`tests/memory_recall.py`、`tests/migrate.py`、`tests/protocol.py`、`tests/routing.py`、`tests/satori_contract.py`、`tests/satori_contract_live.py`、`tests/sdk_dev.py`、`tests/social_memory.py`、`tests/stats_history.py`、`tests/target_ref.py`、`tests/update.py`、`tests/update_assets.py`、`tests/v1_restore.py`、`tests/versions.py`、`tests/video*.py` 全部通过。
- 生产只读：`scripts/ui_prod_check.mjs` **37/37**（`docs/prod-ui-results-7.0.0.json`）、`scripts/ui_brand_home_e2e.mjs` **19/19**（`docs/brand-home-e2e-7.0.0-prod.json`）、`scripts/ui_perf_v6.mjs` 冷就绪 354ms / 暖 144ms / FCP 156ms（`docs/performance/console-7.0.0.json`）；云端 HTTPS 13 项哈希/缓存头校验通过（`docs/cloud-verify-7.0.0.json`）。
- 性能：`docs/agent-db-bench.json`：同库同索引 30 轮，`sqlite3` CLI 中位 6.334 ms → 宿主只读预编译池 0.017 ms（372.6×）。
- 证据：`docs/oai-agent-full-results.json`、`docs/agent-db-bench.json`、`docs/release-7.0.0.json`、`docs/production-7.0.0.json`、`docs/cloud-verify-7.0.0.json`。

## 6.4.0（GLES 2.3.0 令牌鉴权恢复与控制台克制精修）

- Rust：`cargo test --locked --offline --workspace` 全过（gles 63 passed / 5 ignored；host 21 passed / 6 ignored）；`cargo test -p acumen-gles` 覆盖令牌校验、缺失/错误/恢复与面板配置归一。
- `tests/gles.py` **148/148**：新增真实站点同口径 Bearer 强制、缺失令牌/错误令牌/清空与恢复、留空保留宿主 secret、overview 不回显明文、日志与健康检查明确报错、所有收件箱/统计/状态/报告/PDF/架位速查请求鉴权；保留原打印包/PDF/清理/大包/并发回归。`tests/features.py` 62/62、`tests/plugins.py` 306/306。
- 控制台：`tests/console_pro.py` **86/86**、`tests/console.py`（`ui_audit` 42/42、`ui_stability` 13/13、交互 11/11、回执 20/20、图库 7/7、OAI 6/6、生命周期 10/10 等 111 项全过）、`tests/redesign.py`（Chromium **60/60** + host 项）、`tests/config_truth.py` 17/17、`tests/host_apis.py` 24/24、`tests/update_assets.py`、`tests/cli.py`。
- 真实 Chromium：`scripts/ui_refine_e2e.mjs` **28/28**（无侧栏/工具入口/单点筛选/Dock 胶囊/手势/零异常）；`scripts/ui_v6_e2e.mjs` **19/19**；`scripts/ui_settings_gles_e2e.mjs` **38/38**（含只读令牌字段与认证提示）；`scripts/ui_gles_touch.mjs` **20/20**；`scripts/ui_contrast_v6.mjs` **46 状态 0 违规**；生产只读 `scripts/ui_prod_check.mjs` **30/30**。
- 性能：`docs/performance/console-6.4.0.json`（暖启动 189ms、暖传输 74KB、切页 96ms、命令面板筛选 2.8ms、Dock 拖动帧更新 1.225ms、0 JS 异常）。
- 证据：`docs/design-6.4.0.md`、`docs/gles-results.json`、`docs/refine-6.4.0.json`、`docs/v6-6.4.0.json`、`docs/contrast-6.4.0.json`、`docs/ui-settings-gles-6.4.0.json`、`docs/gles-touch-6.4.0.json`、`docs/prod-ui-results-6.4.0.json`、`docs/release-6.4.0.json`、`docs/production-6.4.0.json`、`docs/screenshots/v640/`。

## 6.3.0（指令前缀列表、GLES 无令牌/单一配置面/推送台重做）

- Rust：`cargo test --locked --offline --workspace` 全过（gles 61 passed / 5 ignored；host 21 passed / 6 ignored；proto 新增 `manages_config` 可选字段序列化单测）。
- `tests/gles.py` **135/135**：新增 `panel.resource_no_token_field`、`panel.resource_tabs_and_picker`、`panel.manifest_manages_config`、`gles.site_requests_no_authorization`、`config.no_token_key_saved`、`config.reloaded_without_token` 等；原 131 项全保留。
- `tests/features.py`、`tests/plugins.py` **306/306**、`tests/console.py`（含 `ui_audit` 43/43、`ui_stability`、交互/回执/图库/OAI/生命周期）、`tests/console_pro.py` **92/92**、`tests/host_apis.py`、`tests/config_truth.py` 通过；`tests/gles_cards.py` 卡片视觉回归保持。
- 真实 Chromium：`scripts/ui_settings_gles_e2e.mjs` **38/38**（前缀列表增删/设主/重复/保存/撤销；GLES 配置去重与面板唯一入口；选择器/手动校验/新增接收人/筛选摘要/自定义筛选/新建删除撤销/周期时刻/分段/预览/放弃修改/桌面暗色/零 JS 异常）；`scripts/ui_gles_touch.mjs` **20/20**；`scripts/ui_contrast_v6.mjs` **44 状态 0 违规**（新增 GLES 5 标签 × 明暗 + 选择器 × 明暗）。
- 性能/设计：`docs/performance/console-6.3.0.json`、`docs/console-design-options-6.3.0.json`、`docs/design-6.3.0.md`；样张 `docs/screenshots/v630/`。
- 产物：`docs/gles-results.json`、`docs/ui-settings-gles-6.3.0.json`、`docs/gles-touch-6.3.0.json`、`docs/contrast-6.3.0.json`、`docs/release-6.3.0.json`、`docs/production-6.3.0.json`。

## 6.2.0（防撤回批量连撤真实图片、超限不丢图、媒体真 MIME/失败重试）

- Rust：`cargo test --locked --offline -p acumen-adapter -p acumen-anti-recall -p acumen-host` → adapter **13 passed**（新增 `escape_plain_text_keeps_literal_markup_as_text`）、host **21 passed / 0 failed / 6 ignored**、anti_recall 0 failed。
- `tests/delivery_and_recall.py` **48/48**：新增 `feature.burst_recall_card_keeps_real_image`（复现两条撤回聚批合并转发卡内联真实 `<img>` 而非 `[图片]`）、`media.overflow_fallback_keeps_text_and_real_images`（5 图超适配器 4 图上限时文字说明 + 5 张真实图逐条送达）、`media.prefetch_failure_retried_at_delivery`（预取 503 失败不缓存，撤回时重试成功）、`cfg.media_local_cache_png_magic_ext`（PNG 字节嗅探 `.png` 而非误标 `.jpg`）、`media.plain_text_angle_brackets_escaped_and_delivered`（纯文本 `<b>`/`<$特殊>` 按字面安全转义送达）、`media.face_element_preserved_without_image`（纯 `<face id="14"/>` 不再降级 `[表情]`）；10 万行索引查询 1673×。
- 证据/产物：`docs/delivery-recall-results-6.2.0.json`、`docs/release-6.2.0.json`、`docs/production-6.2.0.json`。

## 6.1.0（设置工作室、GLES 2.1、门禁与筛选零闪烁）

- 宿主/GLES Rust：`cargo test --offline -p acumen-gles` **61 passed / 0 failed / 5 ignored**；`cargo test --offline -p acumen-host` **21 passed / 0 failed / 6 ignored**。
- `tests/console_pro.py` **86/86**：新增配置工作室（即时搜索/清空恢复/分区跳转/脏筛选/三层脏标记/放弃恢复/撤销放弃/放弃后关闭不弹守卫）、未开启插件门禁（API 关闭/409 panel_get/409 panel_page 中文与门禁 HTML/点击弹三选/取消留在设置/启用并进入打开 iframe）、功能页筛选（同页/同筛选面板/同详情节点/无 filter-body-in 重播/卡片显隐恢复）。
- `tests/gles.py` **131/131**：改用当前 Registry 状态与显式平台订阅配置；校验新石墨纸感页面令牌与无旧版单目标；新增单页排序单自动两份（4 页/`单页×2`/清单 `single_page_two`/面板开关关闭与恢复）。
- `tests/plugins.py` **306/306**、`tests/console_pro.py` **86/86**。
- 真实 Chromium：`ui_v6_e2e` 27/27；`ui_contrast_v6` **34 状态 0 违规**（新增配置工作室明暗与 GLES 面板明暗）；`ui_quality_3_23_e2e` 20/20；`ui_audit` 43/43；`ui_gles_touch` 12/12；生产只读 `ui_prod_check` 30/30。
- 性能/设计对比：`docs/performance/console-6.1.0.json`、`docs/console-design-options-6.1.0.json`、`docs/studio-bench-6.1.0-local.json`、`docs/studio-bench-gles-6.1.0-local.json`；样张 `docs/screenshots/v610/`。
- 产物：`docs/release-6.1.0.json`、`docs/production-6.1.0.json`、`docs/console-pro-results-6.1.0.json`、`docs/contrast-6.1.0.json`、`docs/gles-touch-6.1.0.json`、`docs/prod-ui-results-6.1.0.json`。

## 3.23.0（连接状态、日志最新在上、手势与主题精修）

- 宿主：`cargo test --locked --offline --workspace` 全过（host 24 passed/7 ignored，新增 `snapshot_keeps_live_session_online_when_platform_status_is_stale` 与 `image_only_message_does_not_leak_raw_satori_xml`）。
- 回归：`tests/logs_events.py` 29/29（含真实 Chromium 14 项与日志缓存 151.9×）；`tests/console.py` 全过（`ui_audit` 43/43、`ui_stability` 13/13、交互/回执/图库/OAI/生命周期）；`tests/console_pro.py` 69/69；`tests/redesign.py`（`ui_redesign_e2e` 64/64）；`tests/memory_search.py` 37/37（`ui_memory_e2e` 20/20）；`tests/ui_prod_check.py` 通过。
- 新增 `scripts/ui_quality_3_23_e2e.mjs`（只读生产/夹具 20 项）：在线状态与 API 一致、Hero 主题令牌与对比度、抽屉计数透明底与焦点、记忆搜索焦点胶囊、系统/事件日志最新在上+单层滚动+SSE+跟随/暂停/回到最新、二级页返回/切页、主页面横滑、关闭弹层历史栈、暗色首页、零 JS 异常 → **20/20**（`docs/ui-quality-3.23.0.json`）。
- 生产只读 UI 巡检 `scripts/ui_prod_check.mjs` **30/30**（`docs/prod-ui-results-3.23.0.json`）；真实 Chromium 13 页 × 明暗对比度 0 违规（`docs/console-contrast-3.23.0.json`）；主题引擎 648 组合 4536 断言 0 失败（`docs/theme-contrast-3.23.0.json`）；DOM 增量更新基准事件 55×、系统日志 75.5×（`docs/console-perf-3.23.0.json`）。

回归由 `scripts/run_suite.py` 并行调度：每个脚本独立临时目录与随机端口；改 Rust 后先 `cargo build --locked --workspace`。默认 `ACUMEN_SKIP_SHOTS=1`（不重拍截图），`ACUMEN_UI_SHOTS=1` 时重出控制台深浅截图。

```sh
cargo build --locked --workspace
cargo test --locked --workspace       # 37 个测试目标，121 passed / 9 ignored
python3 scripts/run_suite.py --jobs 3 # 36/36 全量回归（3.12.0 实测 400.32s，CPU 1131.15s）
python3 tests/console_pro.py          # WebUI Pro 真实 Chromium 行为验收（69 项）
```


## 3.22.0（今日头条视频解析与截图黑图治理）

- `cargo test --locked --offline --workspace`：全过（video-links 7、video-parse 18、webshot 8 项，其余历史目标 0 失败）。
- `tests/video.py` 54/54：头条短链 302→移动 SSR RENDER_DATA→官方 VOD GetPlayInfo（主镜像 404 切备镜像）、无数据页回退 yt-dlp `Toutiao`、webshot 永不截头条视频、手动截图交回、视频站与普通网页回归。
- `tests/plugins.py` 304/304（新增 `webshot.blank_black_page_skipped`：全黑/全白页跳过且不落图；原有短页/整页/切片/压缩/折叠/卡片回归保持）。
- `tests/video_native.py` 6/6、`tests/versions.py` 14/14；生产只读 UI 巡检 30/30（`docs/prod-ui-results-3.22.0.json`）；真实头条链接生产 QQ 测试群与隔离实例实测记录 `docs/toutiao-live-results-3.22.0.json`。

## 3.21.0（首页右滑抽屉与日志分轨）

- `cargo test --locked --offline --workspace`：全部通过（新增 `eventlog` 持久化/过滤单测与 `logstore` 增量读取单测）。
- 新增 `tests/logs_events.py` 29/29（含真实 Chromium 14 项）：事件 API 鉴权与形状、消息元数据/媒体段、进群/退群/被移出/禁言/头衔/申请捕获、机器人头衔动作与发出消息、kind/q/group/platform/after_id 过滤、SSE 推送与断点增量、脱敏（`?t=`/密钥不入事件流）、`logs/events.jsonl` 落盘与重启恢复；日志缓存基准 20 文件 × 4000 行（9.14 MB）冷读 875.06ms → 热读 6.24ms = **140.3×**；UI 默认系统日志、切换事件时间线、四分类筛选、搜索保持焦点、按会话筛选、SSE 实时新消息、切回系统日志无消息混入、再切回缓存、360 深色无溢出、1280 桌面布局与零 JS 异常；样张 `docs/screenshots/v321/`。
- `scripts/ui_redesign_e2e.mjs` 64/64（新增 `nav.menu_button_leading_left`、`gesture.home_swipe_right_opens_drawer`）；`scripts/ui_prod_check.mjs` + `tests/ui_prod_check.py` 增补 `logs_split_tabs`、`events_timeline`（夹具通过，只读边界与私有输出边界保持）；`tests/console.py` 与 `tests/redesign.py` 通过。
- 全量 `scripts/run_suite.py --jobs 3` 40/40；证据 `docs/logs-events-results.json`、`docs/test-suite-results.json`。

## 3.20.0（DeepSeek 图片搜索与大文件通道）

- `cargo test --locked --offline --workspace`：全部通过；oai 单测 18/18（新增 `image_search` 的 region 校验、裁剪重编码、请求体 schema 3 项）。
- 新增 `tests/oai_image_search.py` 20/20：以文搜图请求 schema/need_content/视觉附图、收件箱附件以图搜图、region 裁剪 120×80→60×80、3.24 MB 大图请求体 >1 MiB 经 `body_file` 上传、URL 下载转 base64、503 自动重试、400 内容审核、空结果、attach=0 不附图、无工具档位不挂载；结果 `docs/oai-image-search-results.json`。
- 回归：`tests/tools.py`、`tests/config_truth.py`、`tests/oai_ext.py`、`tests/plugins.py` 全过；真实生产验证记录 `docs/production-3.20.0.json`。

## 3.19.0（账号身份、范围选择与 M3E 配置）

- `cargo test --locked --offline --workspace`：全部通过（host 59、welcome 6、lurker 7，其余历史目标 0 失败；ignored 为历史标记）。
- `tests/plugins.py` 303/303、`tests/features.py` 61/61、`tests/v1_restore.py` 65/65、`tests/config_truth.py` 17/17、`tests/console.py` 通过、`tests/console_pro.py` 69/69（depends 用例改测 ai_news 实时总控→实时模式联动，新增模板/配置基线/模板保存路径保护）。
- `scripts/ui_accounts_scope_e2e.mjs`（新建，20 项真实 Chromium）：首页账号行等宽/左对齐/状态右缘/真实头像加载/高度；设置实时账号卡对齐与头像、bot 卡片 390px 零内部溢出、桌面 2 列；范围编辑器结构、三态筛选、选择器适配器切换/手动添加/本地筛选/取消零副作用/触控目标 ≥44；深色无溢出；欢迎/潜水配置模板与默认不脏；零 JS 异常。夹具 20/20、生产只读 20/20（`docs/prod-accounts-scope-results-3.19.0.json`）。
- `scripts/ui_prod_check.mjs` 扩展首页账号对齐/头像与范围选择器只读检查，生产 28/28（`docs/prod-ui-results-3.19.0.json`）；`ui_experience_e2e.mjs` 夹具 25/25。
- 对比度：`docs/console-contrast-3.19.0.json` 真实 Chromium 13 页 × 浅/深色 0 违规；设计三方案对比 `docs/console-design-options-3.19.0.json`、样张 `docs/screenshots/v319/`。
- 夹具实测：欢迎分组覆盖/自定义占位符/math 验证/答错留档/记录分页；潜水长图 `.work/lurker-card.jpg`；活动查询基准 `docs/activity-bench-3.19.0.json` 104.9×；生产头像缓存 `docs/avatar-cache-prod-3.19.0.json`。

## 3.16.0（「初芽 · 晨露」控制台外观、图标与切页体验）

- `scripts/ui_experience_e2e.mjs`（19 项，真实 Chromium，390/360/1280 × 明暗 × 9 页）：Dock 胶囊几何与标签可见、顶栏滚动态、外观种子/风格/明暗/对比度/字号/行距/版心切换与重载持久化/恢复默认、记忆↔功能双向横滑无离场残留与顶栏文字闪现、日志时间线、抽屉/帮助/插件弹层、Dock 拖动、无横向溢出、桌面侧栏、减少动效、零 JS 异常。生产实测 19/19，记录 `docs/console-experience-results.json`。
- `scripts/ui_audit.mjs` 43/43（更新主题令牌期望：浅色画布 `#F6F2FD`、主色 `#3B2AAF`，首页 `.home-hero`，44px 触控）；`tests/ui_prod_check.py` 真实合成夹具通过；生产只读巡检 `scripts/ui_prod_check.mjs` 22/22（`docs/prod-ui-results-3.16.0.json`）。
- 图标与令牌：`python3 scripts/make-icons.py --check` 16 项通过（maskable/monochrome 标记最大半径约 0.59，落在 Android 自适应安全圆内）；`python3 scripts/make-console-tokens.py --check` 通过。
- 性能采样（390px DPR2，生产实例）：首页可交互 387ms、DOMContentLoaded 138ms、16 个请求 / 1114KB、首屏不加载 theme.js、DOM 节点 564；日志页 800 行渲染 479ms、筛选更新 49ms；外观页首次加载 96KB 主题引擎后切换主题 172ms；切页 499ms 内清理离场层。`docs/console-perf-3.16.0.json`。
- 全量宿主单元测试与历史回归沿用上版基线；本次仅变更宿主控制台路由/日志解析与前端资源，生产升级后 doctor、config validate、双 Satori online+events_live、worker_errors=[] 均通过。

## 3.12.0（Web UI 人性化与交互重构）

- **tests/redesign.py（7 项，新建）**：28 个 manifest 分类口径一致；真实 Chromium `scripts/ui_redesign_e2e.mjs` 48 项（360/390/1280、22px 大字、触控≥44、平铺筛选零横滑、统一分类、状态感知详情安装/更新/停用/锁版/面板/未安装、恢复页失败概览主操作位置与滚动、插件管理与权限折叠、最近使用/推荐、抽屉高级折叠、左缘右滑/左滑关闭/阈值/主页面横滑、Alt+M 与 Alt+←→、帮助分类、设置与更新折叠、PWA manifest/installability/图标文件、零 JS 异常）；接口核对自动更新默认开与远程资产探测。
- **tests/update_assets.py（22 项，新建）**：`repo publish-console`/`publish-core` 布局；控制台资源篡改拒绝且旧资源不动、修复后热更新并即刻服务新页面；核心篡改拒绝且程序不变、验签原子替换、保留 `.prev`、pending 状态、手动回滚、启动健康检查窗口通过、连续两次未通过自动回退旧版恢复可执行文件。
- **现有回归更新**：`ui_plugin_lifecycle.mjs` 先展开管理折叠再卸载；`ui_prod_check.mjs` 7 项（空失败态/新筛选与新品牌）；`tests/ui_audit.mjs` 43/43、`console_pro.py` 69/69、`memory_search.py` 37/37、`memory_recall.py` 7/7 保持；版本断言同步 3.12.0 与补丁升版。
- 结果：`cargo test --locked --workspace` 37 目标全过；`scripts/run_suite.py --jobs 3` **36/36**（400.32s，CPU 1131.15s）；生产只读巡检 7/7（`docs/prod-ui-results.json`）；样张 `docs/screenshots/redesign-*.png` 与 `prod-*.png`；证据 `docs/redesign-ui-results.json`、`docs/redesign-results.json`、`docs/update-assets-results.json`、`docs/test-suite-results.json`、`docs/production-3.12.0.json`、`docs/release-3.12.0.json`。

## 3.11.1（FTS schema v2 高频词性能修复）

- 宿主索引改为 `msg_fts` 仅存 tokens + `docs` 表回表/筛选/延迟建索引/窄筛选 LIKE 回退；`tests/memory_search.py` 断言 `schema == "2"`，其余 37 项与 `tests/memory_recall.py` 7 项全过；`tests/console.py` 的 ui_audit 43/43 维护 `available_compact_layout` 断言。
- 结果：cargo test --locked --workspace 37 目标 121 passed / 9 ignored；`scripts/run_suite.py --jobs 3` **34/34**（347.83s，CPU 1008.77s）；生产实测见 `docs/memory-bench.json`（中位 12.56 ms vs LIKE 3,762.2 ms，299.5×）与 `docs/production-3.11.1.json`；真实 Chromium 生产只读巡检 `scripts/ui_prod_check.mjs` 6/6（`docs/prod-ui-results.json`）。

## 3.11.0（长期记忆检索、失败回执可解释、可获取清单重排）

- **tests/memory_search.py（37 项，新建）**：控制台 API 鉴权（无口令 401）、后台索引就绪与状态字段、搜索片段/字段/AND/OR 自动放宽/大小写/前缀、channel/user/kind（图片/语音/回复/@）/platform/日期筛选、分页与空态、bad kind 400、上下文邻居排序与纯图片消息占位、会话/成员分面、进程内热查询延迟上限、CLI search JSON 筛选/人读输出/增量 index 无操作、真实 Chromium 记忆页 20 项、宿主停止后离线 `history index --rebuild`。证据 `docs/memory-search-results.json`、`docs/memory-ui-results.json`、`docs/screenshots/memory-*.png`。
- **tests/memory_recall.py（7 项，新建）**：ambient 发言前自动检索并注入旧事回忆、本群内容命中且不泄漏其他群/私聊；oai `history_search` 工具经 ambient 工具循环返回本群旧事；显式传其他群参数被宿主拒绝（`outside grant group`）且不泄漏。证据 `docs/memory-recall-results.json`。
- **scripts/ui_memory_e2e.mjs（20 项，新建）**：真实 Chromium 390px 打开记忆页、6 格底栏、初态欢迎与索引状态、搜索 20 条/高亮/摘要、会话→成员联动、类型图片筛选、筛选摘要与清除、上下文展开/命中样式/收起、键盘 ArrowDown/Enter/Esc、加载更多、空态与清空、自定义日期显示、深色/桌面 4 列/360px 无溢出、零 JS 异常；样张 `docs/screenshots/memory-{welcome-light,results-light,context-light,results-dark,desktop-light}.png`。
- **smoke/回归调整**：`tests/console.py` seed 失败回执改为 503 session_stabilizing / 400 media_unresolved 并校验 `feature`/`text`/`detail`；`scripts/ui_receipts_e2e.mjs` 扩到 12 项（可点按钮、直达失败区、人话原因与建议、未送达原文、技术详情、原因筛选与恢复、忽略确认/历史折叠）；`scripts/ui_audit.mjs` 43 项（新增可获取紧凑行/分类断言）；`tests/config_truth.py` 更新 oai 1.8.0 / ambient 1.6.0 与配置键 61；`tests/install.py` 默认版本 3.11.0；`tests/ambient.py`、`tests/console_pro.py`、`tests/install.py` 等沿用。
- **结果**：cargo test --locked --workspace 37 目标 121 passed / 9 ignored / 0 失败；`scripts/run_suite.py --jobs 3` **34/34**（351.23s，CPU 1035.34s）；`tests/social_memory.py` 57/57；`tests/v1_restore.py` 65/65；`tests/console.py` 内 ui_audit 43/43、e2e 11/11、stability 13/13、receipts 12/12、gallery 7/7、oai_rooms 6/6、lifecycle 10/10；`tests/console_pro.py` 69/69。证据 `docs/test-suite-results.json`、`docs/console-results.json`、`docs/memory-*-results.json`。

## 3.10.0（自动表情视觉标签、群友头像与视觉预算）

- **tests/social_memory.py（57 项，含真实 Chromium 14 项）**：在 3.9.0 基础上新增旧库迁移自动视觉标签、ambient 收藏自动打标与同图摘要缓存（重复图不重复调用）、OAI 不写 note 自动标签、control 上传 generic label 待标 + 面板手动补标签、重复补标签为 0、人工改名保护（label_auto=false 不再覆盖）、视觉每日额度耗尽保留旧标签且不调用模型、OAI 定时扫表情任务登记与到期触发 `social_enrich` 后台 job 打标；新增 2 条宿主 Rust 单测（label_auto/人工锁定/摘要 force/stage 不计使用次数）。
- **scripts/ui_social_e2e.mjs（14 项）**：新增「自动补标签」按钮 44px 存在性与真实点击反馈检查、表情详情标签来源 chip（手势/视觉自动/待自动/手动）；样张 docs/screenshots/social-*.png（深浅/桌面）。
- **tests/ambient.py（新增 7 项）**：群友头像（member_get → oai social_avatar → ChatState.members → 发言提示「群友头像」注入、缓存二次不重调、缓存键 member:platform:uid、面板 members 返回）；ambient 收藏自动视觉标签；工具动作预算在「调了工具但本轮未开口/模型报错」时仍落盘，额度用尽后下一次只回退文字不执行工具；mock 模型夹具加入表情视觉 rubric 与工具调用。
- **tests/config_truth.py（17 项）**：版本断言更新为 oai 1.7.0 / ambient 1.5.0；oai 校验 vision_enabled/vision_daily_limit/vision_ttl_hours/vision_model 存在；ambient 配置键 55→58（members_enabled/member_limit/member_refresh_hours）且全部接线。
- **并发与跨进程修复**：OAI 同一时刻多个群 sweep tick 会撞出两个 `social_enrich` 任务；宿主 submit_job 的 op_key 检查非事务，光靠 op_key 仍会并发。因此 oai 视觉调用（表情标签 + 头像描述 + 预算/缓存读写）统一加跨进程文件锁 `data/oai/social/locks/vision.lock`（15 秒排队、120 秒陈旧清理），二次进入先重读共享库/摘要缓存再决定是否调模型；`social_enrich` 同时用 op_key 去重减少重复任务，并在测试中连续 3 次复跑 social_memory 验证稳定。
- **结果**：cargo test --locked --workspace 37 目标 121 passed / 9 ignored / 0 失败；scripts/run_suite.py --jobs 3 32/32（339.15s，CPU 982.1s）；证据 docs/social-memory-results.json（57 项）、docs/test-suite-results.json、docs/ambient-results.json、docs/screenshots/social-*.png。

## 测试组合（3.7.0）

本轮新增或更新的重点：

- **`tests/delivery_and_recall.py`**（41 项，新建）：QQ `private:<uin>` vs 微信裸 talker 契约、私聊不落群、回执按 `channel.type/id` 严格校验、`code110` 本地失败气泡不误对账、防撤回 11 键语义（本人/管理员/私聊/忽略/保留期/媒体/合并转发/连撤聚批/多目标/微信跨平台/默认号主私聊），含 10 万行性能对比（见 PERFORMANCE）。
- **`tests/console_pro.py`**（69 项，新建）：帮助速读中心（多词 NFKC 高亮/焦点保持/免前缀/复制、点击指令体复制可执行短命令、搜索态分类计数重算并隐藏零值分类、非零分类/无原段 help_text）、10 插件配置零 JSON textarea 与零溢出（含 22px 大字号全插件高级区）、选择器跨 tab 多选与规范目标保存/撤销、`@chatroom` 显示清理与平台 chip 统一、单字段重置与撤销、保存栏无改动灰态已保存/有改动保存全部、未保存拦截三选（取消保留/放弃/保存并关闭、变更摘要中文）、草稿基线重基、`depends` 降级、直播主播可见字段标签与空主播拦截、违禁词结构化规则、`lurker.groups` 可选子键、保存期间编辑乐观合并、防撤回工作台即时开关、面板确认取消零执行/确认后携带 manifest confirm 执行、浏览器返回先关弹层、Web 迁移向导默认不自动停旧实例/中文插件名/确认拦截→apply→verify→目标规范化→rollback→原核验兼容。
- **`tests/host_apis.py`**（24 项，新建）：`/api/directory` 跨平台目录与目标建议、`/api/targets/validate` 只读校验（含跨平台拒绝）、配置保存 `replace_keys`/`remove_keys`/单字段重置、非账号设置修改不重连 Satori、资源面板 CORS/CSP/桥接、迁移向导 API 保护（拒绝覆盖当前实例、确认文本必填）。
- **`tests/config_truth.py`**（17 项，新建）：oai/ambient 死键清零、所有保留键真实生效（模型过滤、上下文条数、超时/静默、ambient 门槛与冷却）。
- **`tests/stats_history.py`**（33 项，新建）：统计北京时间口径、历史导入/聚合幂等、真实出图。
- **`tests/ai_news.py`**（37）、**`tests/ai_news_cards.py`**（77，新建）：全场景卡片化、分页角标、兜底不刷屏、配置全接线、目标跨平台。
- **`tests/migrate.py`**（63）：V1/V2 目标规范化、SQLite 备份/导入/归档、applying/apply_failed 失败回滚、source 变更拒绝、TUF 不复制。
- **`tests/install.py`**（105 项/8 场景，新建）：`install.sh` 验签离线整包与在线镜像回退、自动装依赖、runit、原子替换与失败回滚、快捷指令、Satori 只读配对探测、不回显 token。
- **`tests/routing.py`**（77）：命令/权限/黑白名单路由与 history CLI。
- **`tests/plugins.py`**（293）、`tests/features.py`、`tests/console.py`（含 7 个 Chromium UI 脚本：audit 42、e2e 11、stability 13、receipts 5、gallery 7、oai_rooms 6、lifecycle 10）、`tests/gles.py`、`tests/video*.py`、`tests/oai_ext.py`、`tests/tools.py`、`tests/ambient.py`、`tests/jobs.py`、`tests/faults.py`、`tests/e2e.py`、`tests/versions.py`、`tests/update.py`、`tests/protocol.py`、`tests/sdk_dev.py`、`tests/cli.py`、`tests/page_size.py`、`tests/replay.py` 等全部保留并同步到 3.7.0。

## 真实 Chromium 与隔离

- 所有 UI/截图脚本用真实 Chromium headless + CDP；隔离实例使用随机端口、独立实例目录与 `dev_assets` 直读工作区 `res/console`。
- 实景实验室双 mock（QQ `red` 3373167460 + 微信 `wechat` wxid_…），真实群/好友目录与可达性；截图 `ViewImage` 走查 + 独立盲审子代理点评后精修。
- 用户明确豁免不重跑：16KiB 真机页（本地 `page_size.py` 用环境变量模拟仍跑）、唤醒/整机重启长测、ambient 真实群触发、打印 App 物理触控、音乐/视频付费复测。

## 3.9.0（共享群聊记忆）

- **tests/social_memory.py（45 项，新建）**：宿主共享表情库与控制台 API（鉴权 401、上传、透明 PNG 缩略图、原图字节、去重、GIF 保留、非图片 400、改名、删除后 404）；旧版 ambient 本地表情后台迁移；ambient 收藏入库（标签/来源/群/发言人）、[贴图:#编号] 与关键词标签匹配贴图、sub-type=1 表情气泡与使用计数、头像描述注入与 6 小时缓存只触发一次视觉调用；oai 房间共享库提示与头像注入、sticker list/send/save/note 四个动作、satori_action 表情部件；ambient 面板共享列表与头像字段；真实 Chromium 子脚本并入。
- **scripts/ui_social_e2e.mjs（12 项）**：真实 Chromium 打开控制台「角色与记录」→ 表情墙 12 张缩略图加载、44px 触控与 0 溢出、搜索过滤、详情弹层（标题/图片/两动作）、界面改名、深色主题截图、上传、删除确认框（默认焦点取消）、删除后列表消失、桌面 1100px 密度与溢出；样张 docs/screenshots/social-{gallery-light,gallery-dark,gallery-desktop,detail-light}.png。
- **同步更新**：tests/ambient.py 改为共享库路径/格式与索引就绪等待，模型夹具加入头像描述；tests/config_truth.py 版本断言 1.6.0/1.4.0；tests/install.py 默认版本 3.9.0；tests/v1_restore.py 禁言事件时间改按北京时间当日锚定（修复 00:00–00:20 跑测必挂的跨零点夹具，并已复验 65/65）。
- **结果**：cargo test --locked --workspace 119 passed / 9 ignored（37 个测试目标，0 失败）；scripts/run_suite.py --jobs 3 32/32（341.73s，CPU 1005.78s）；证据 docs/social-memory-results.json、docs/screenshots/social-*.png。
