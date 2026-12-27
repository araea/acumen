## 9.0.0（2026-12-27）WebUI 五项体验修复、配置导航、明眸微芽 Logo 与 Cookie 一键同步

- 宿主/控制台 9.0.0；SDK 6.1.0；proto 3.10.0；song 1.2.0、oai 2.2.0，其余 26 个插件包不变。
- 修复与体验：① OAI 插件配置弹层点「打开 AI 供应商专页」无效（异步 `history.back()`/`popstate` 回退）→ 弹层直达页签改 `replaceState`，返回键不回到旧弹层；② 插件配置定位系统：移动吸顶定位条（顶部/分区/计数/脏点/进度线）、桌面左侧 sticky 索引 + 顶部按钮、滚动 260px 浮动「顶部」；缓存偏移 + rAF 滚动高亮，筛选/高级设置/resize 自动重算；③ 点歌 B 站 Cookie 从视频解析一键同步（`ConfigField.sync_from` + 宿主 `/api/plugins/{id}/config/sync-field`，只同步密钥字段、不回显、幂等、源空 409 引导；Cookie/API 密钥改密码框）；④ Zinc + 翡翠「明眸微芽」新 Logo（59.1% / maskable 50.8%，16px 像素网格；站点/PWA/OAI 卡片同源，oai 卡片色板同步）；⑤ 运行状态空态绿色图标垂直居中（偏差 0.01px）；SW 升 9.0.0 修复旧 CSS 缓存；移除 `sprout.svg` 与 `.home-lead` 死样式。
- 性能：2000 段配置滚动定位压力基准 8.669→0.060 ms/帧（**144.5×**，3 轮中位）；真实 OAI 配置筛选 0.9ms / 跳转 2.0ms / 回顶 handler 1.2–2.4ms；生产首屏冷 361ms / 暖 123ms / FCP 160ms。
- 验收：`cargo test --locked --offline --workspace` **220 passed / 0 failed / 11 ignored**；新增 `scripts/ui_v9_e2e.mjs` **19/19**、`tests/cookie_sync.py` **16/16**；`ui_prod_check` 38/38、`ui_shadcn` 27/27、`ui_usability` 23/23、`ui_v69` 26/26、`ui_brand_home` 19/19、`ui_audit` 42/42、`ui_contrast` 46 状态 0 违规、`tests/console.py` 112/112、`console_pro.py` 86/86、`plugins.py` 306/306、`redesign.py` 60/60、`config_truth.py` 17/17、`update_assets.py` 22/22；`scripts/run_suite.py --jobs 2` 44/45（唯一失败 `plugins.py` 为并行时序抖动，单独重跑 **306/306**）；`make-icons.py --check` 16/16。
- 发布与生产：TUF v53→v54（401 目标，42 文件上传/1,201 基线跳过，song 1.2.0 2,097,082 B / oai 2.2.0 8,575,993 B）；阿里云 HTTPS 哈希一致（17/17）、immutable + precompressed gzip（console.css 70,736 B 字节一致）；本机生产 `~/dev/acumen3` 原子升级 PID 1081（备份 `~/dev/backups/acumen3-pre-9.0.0-20261227-224512`，回滚点 `architecture-upgrade-20261227T144516Z`），28 包/21 启用、双 Satori online+events_live+connected、worker_errors=[]、doctor/config validate ok、回执 failed 0/dismissed 51/unresolved 0、`update check` 收敛 v54/9.0.0；GitHub Release v9.0.0（代码提交 `0342ffd57ce7ef9270d3ec40961312b90c2ea575`）。证据 `docs/design-9.0.0.md`、`docs/console-design-options-9.0.0.json`、`docs/release-9.0.0.json`、`docs/production-9.0.0.json`、`docs/cloud-verify-9.0.0.json`、`docs/prod-ui-results-9.0.0.json`、`docs/v9-e2e-9.0.0.json`、`docs/cookie-sync-results.json`、`docs/screenshots/v900/`。


## 6.9.0（2026-12-27）五项体验修复、微芽气泡品牌与轮询零重建

- 宿主/控制台 6.9.0；SDK 6.0.0；proto 3.8.0；oai 1.15.0（卡片 Logo 同源），其余 27 个插件包不变。
- 五项修复：① 技术详情/历史折叠用 `data-dkey` 持久化展开状态 + 恢复/任务页 keyed DOM morph，轮询只更新文本/属性、同卡片节点复用，失败区 0 增删（基线整页 256 元素重建并自动收起）；② 微芽气泡新 Logo（16 项资产 + 内联符号 + oai 卡片），manifest/图标全内容哈希 + 宿主 manifest no-cache + SW 6.9.0，修复站点与 PWA 图标不一致；③ 首页在岗卡浅色晨光纸面 `#fbfbfa`、深色抬升 `#17171b` 与柔光；④ 顶部徽标 44px 热区 + 24px 紧凑胶囊；⑤ 顶栏放射灯主题开关（Magic UI 百分比 View Transition clip-path + Kokonut 日月形变，减少动效/无 API 回退）。
- 验收：`ui_v69_e2e` 26/26、`ui_shadcn_e2e` 27/27、`ui_brand_home_e2e` 19/19、`ui_usability_67_e2e` 23/23、`ui_contrast_v6` 46 状态 0 违规、`ui_prod_check` 37/37、`tests/ui_prod_check.py`、`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`update_assets.py` 22/22、`cargo test -p acumen-host` 21 passed/6 ignored、`acumen-oai` 18 passed、`make-icons.py --check` 16/16、`make-console-tokens.py --check`。
- 发布与生产：TUF v50→v51（396 目标，上传 44 文件/跳过 1,077 基线，oai 1.15.0 7,005,807 B）；阿里云 HTTPS 哈希一致，immutable + precompressed gzip（console.css 70,061 B 字节一致）+ latest/metadata no-cache；本机生产原子升级 PID 22665（备份 `~/dev/backups/acumen3-pre-6.9.0-20261227-181924`，回滚点 `architecture-upgrade-20261227T101926Z`），28 包/21 启用、oai 1.15.0 worker 22726、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、回执 failed 1/dismissed 49/unresolved 0、`update check` 收敛 v51/6.9.0；GitHub Release v6.9.0（代码提交 `2d2cc113b4cfb0e65c6869775e93e2c090068d84`）。证据 `docs/design-6.9.0.md`、`docs/release-6.9.0.json`、`docs/production-6.9.0.json`、`docs/screenshots/v690/`。

## 6.8.0（2026-12-27）Acumen A 品牌重构与左上角回首页

- 宿主/控制台 6.8.0；SDK 6.0.0；proto 3.8.0；28 个插件包不变（gles 2.4.1）。
- 品牌与交互：补齐 `#brand-home` 点击回首页（图标/名称、弹层关闭、回顶、URL 同步、按压/光环反馈）；桌面 ≥1080px 侧栏刊头 `#side-brand-home` 承担品牌与在线状态，顶栏移除重复品牌改显当前页名；新 Acumen A + 翡翠种子 logo，3 套方案真实渲染对比择优，`make-icons.py` 重生 16 项资产并同步 manifest/HTML 哈希（16/16）。
- 性能：main tabs 快照 DOM 复用 + 空闲/悬停/触摸首页预热 + 首帧焦点迁移 + 导航胶囊 rAF + 动画不再强制 reflow；生产只读点击 handler 6.5ms、冷直达 10.3ms、侧栏 7.9ms（6.7.0 基线点击无响应、首页切页 35.8–40.2ms），首页模板构建/HTML 解析降为 O(1) 节点切换。修复 shadcn 覆盖造成插件长摘要卡片 155px（最终层恢复两行截断）。
- 验收：新增 `ui_brand_home_e2e` 19/19；`ui_shadcn_e2e` 27/27；`ui_contrast_v6` 46 状态 0 违规；`ui_usability_67_e2e` 23/23；`ui_prod_check` 32/32；`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`update_assets.py` 22/22、`cargo test -p acumen-host` 21 passed/6 ignored。
- 发布与生产：TUF 保持 v50（395 目标，39 文件上传/1041 跳过）；阿里云 Caddy 2.11.9 `@acumenV3Immutable` 启用 `precompressed zstd gzip` 直出 `.gz` 侧车（68,905 B 字节一致，immutable + Vary），HTTPS 哈希全部一致；本机生产原子升级 PID 8448（备份 `~/dev/backups/acumen3-pre-6.8.0-20261227-091718`，回滚点 `architecture-upgrade-20261227T091720Z`），28 包/21 启用、双 Satori online+events_live、worker_errors=[]、doctor ok、回执 failed 1（升级前 video_parse 历史）/dismissed 49/unresolved 0、`update check` 收敛 console/core 6.8.0；GitHub Release v6.8.0（代码提交 `bccdf32d0d8385df56873716f24e6441d008e6ba`）。证据 `docs/design-6.8.0.md`、`docs/release-6.8.0.json`、`docs/production-6.8.0.json`、`docs/brand-home-e2e-6.8.0.json`、`docs/shadcn-e2e-6.8.0.json`、`docs/contrast-6.8.0.json`、`docs/usability-6.8.0.json`、`docs/prod-ui-results-6.8.0.json`、`docs/screenshots/v680/`。

## 6.7.0（2026-12-27）WebUI 排版精修与全站分页手势

- 宿主/控制台 6.7.0；SDK 6.0.0；proto 3.8.0；28 个插件包不变（gles 2.4.1）。
- 功能页筛选：3 列等宽 44px 网格（桌面两列 + 全宽底栏）、摘要显示全部用途/状态/排序、原位显隐零闪烁保留；最近使用补齐 2×2（移动）/4 等分（桌面）44px 对齐网格；后台任务移除「展开全部/收起任务」，改 24 条渐进追加（滚动 0 位移）+ 对齐单列任务行、3×2 指标与带计数状态筛选，移除错配 content-visibility 占位；插件配置修复总开关/布尔行方向覆盖、嵌套对象卡片、清洁态隐藏重置、固定对象去「添加子项」、模板自适应高度、配图空态压缩与保存栏紧凑；统一全站分页手势：首页→已安装→发现新功能→记忆→任务→设置循环，功能页双向切换、设置四分区左右滑（边缘接任务/首页），跟手位移/目标预览/反向翻转/取消回弹/Alt+方向键。
- 验收：新增 `ui_usability_67_e2e` 23/23；`ui_shadcn_e2e` 27/27（生产首页 133ms、切页 422ms、主题 43ms）；`ui_contrast_v6` 46 状态 0 违规；生产只读 `ui_prod_check` 30/30；`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`cargo test -p acumen-host` 21 passed/6 ignored；28 插件配置 390/1280 巡检零溢出。
- 发布与生产：TUF 保持 v50（395 目标，39 文件上传/1004 跳过）；阿里云 HTTPS 哈希一致 + immutable/no-cache + gzip；本机生产原子升级 PID 3292（回滚点 `architecture-upgrade-20261226T212634Z`），28 包/21 启用、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、回执 failed 0/dismissed 49/unresolved 0、`update check` 收敛 console/core 6.7.0；GitHub Release v6.7.0（代码提交 `ca713d094b19f0adb05d3971ffcf80f795eb5c05`）。证据 `docs/design-6.7.0.md`、`docs/release-6.7.0.json`、`docs/production-6.7.0.json`、`docs/usability-6.7.0.json`、`docs/shadcn-e2e-6.7.0.json`、`docs/contrast-6.7.0.json`、`docs/screenshots/v670/`。

## 6.6.0（2026-12-27）WebUI 四项修复与配置工作台精修

- 宿主/控制台 6.6.0；SDK 6.0.0；proto 3.8.0；28 个插件包不变。
- 修复：命令面板移动端 `top`/`bottom` 冲突导致的大片空白（692→472px，贴合内容）；外观页移除底座介绍并修复明暗图标；首页在岗卡移除失衡小 Logo，Hero 单列全宽；插件配置页单吸顶（定位器回归文档流）彻底消除 12px 重叠，Nested 双列/模板与 chips 横滑/头部与字段压缩/配置索引双列紧凑，`warn.mode` 恢复中文枚举；潜水清理配置滚动高度桌面 -23.3%、移动 -21.7%。
- 验收：生产 `ui_shadcn_e2e` 27/27、`ui_contrast_v6` 46 状态 0 违规、`ui_prod_check` 30/30、`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`cargo test -p acumen-host` 21 passed/6 ignored；首页就绪 146ms、主题切换 34ms。
- 发布与生产：TUF 保持 v50（395 目标，39 文件上传/967 跳过）；阿里云 HTTPS 哈希一致 + immutable/no-cache + gzip；本机生产原子升级 PID 15937，28 包/21 启用、双 Satori online+events_live、worker_errors=[]、未决回执 0；GitHub Release v6.6.0（代码提交 `b83081b8d05fcd56a0f9f84bfbdc13ae7553fa61`）。证据 `docs/design-6.6.0.md`、`docs/release-6.6.0.json`、`docs/production-6.6.0.json`、`docs/screenshots/v660/`。

## 6.5.0（2026-12-26）：WebUI 切换 shadcn/ui、性能精简与 GLES 2.4.1

- 用户要求停止 M3E，改以 shadcn/ui 为核心设计系统。完成 `res/console-src/shadcn.css` 最终设计层、`theme.js` v5 语义令牌引擎与 3 基底 × 3 强调风格 × 5 强调色 × 明暗/字号/行距/版心配置；主控制台、外观页、功能库、设置、日志、回执/任务与 GLES 推送台统一为 Zinc 中性表面 + 单一翡翠信号色。
- 新几何双叶新芽 Logo 与像素版、maskable/monochrome/shortcut 图标重生成；首页深色 Hero + 新芽芯片雷达艺术图；移动 Dock primary 胶囊；移动端所有可见按钮与表单控件 ≥44px。
- 删除不再加载的 `dock.css`、`expressive.css`、`polish.css`、`redesign.css`、`refine.css` 五层历史 CSS；console.css gzip 约 61.5 KB，主题引擎懒加载，首页就绪 133–190ms。
- 验收：`ui_shadcn_e2e` 23/23、`ui_audit` 通过、`ui_contrast_v6` 46 状态 0 违规、`tests/console.py` 111 项、`tests/gles.py` 148/148、`cargo test --workspace` 213 passed/11 ignored、生产 `ui_prod_check` 30/30；`make-icons.py --check` 与 `make-console-tokens.py --check` 通过。
- 发布：宿主/控制台 6.5.0 + gles 2.4.1；TUF v49→v50（395 目标，43 文件上传、926 跳过），线上哈希与本地一致；本机生产原子升级（备份 `architecture-upgrade-20261226T195736Z`，PID 16357，双 Satori 在线、worker_errors=[]、回执未决 0）；GitHub Release v6.5.0。详见 `docs/design-6.5.0.md`、`docs/RELEASE.md`、`docs/release-6.5.0.json`、`docs/production-6.5.0.json`。

# 知微 Acumen 进展

## 8.0.0（2026-12-27）Agent 运行时集中化、搭话复用 OAI 房间与恢复页空态语义修复

- 宿主/控制台 8.0.0；SDK 6.1.0；proto 3.9.0；oai 2.1.0、ambient 1.8.0，其余 26 个插件包不变。
- 重构：OAI 新增 `oai.agent_run` 作为唯一 Agent 运行时（房间基座、模型解析、工具目录、联网工具、工具循环、取消、步数与调用预算，兼容旧 `agent_tools`/`agent_tool`）；ambient 删除重复工具循环，复用 OAI「管家大人」房间（`profile=ambient`）并保留人格、世界模拟、情绪、群身份、回忆、复盘学习、受控群管与每日工具预算。
- 安全边界与预算：ambient 保持当前群/私聊作用域，可使用群聊、历史、Satori、共享表情、看图与联网能力，但不暴露跨会话全局历史、宿主 shell、工作区、数据库、提醒、手记、子助手与插件管理，`satori_context` 能力清单与实际一致；关闭工具时仍复用同一房间人格，仅将本轮 `max_tool_calls` 设为 0；每日预算持久化，耗尽时使用模型适配层语义稳定回退文字。
- 体验修复：运行状态空态 `.recovery-alert-icon.ok` 显式使用成功语义色，修复「最近没有未送达的消息」左侧图标仍为错误红的问题；源码与压缩生产资源同步，生产浅/深色 DOM 校验均命中 `--md-success` 且不同于 `--md-error`。
- 测试：`cargo test --locked --offline --workspace` 220 passed / 0 failed / 11 ignored（oai 22、ambient 7、host 23/6 ignored、gles 63/5 ignored）；`tests/ambient.py` 25/25、`tests/oai_agent_full.py` 11/11、`tests/memory_recall.py` 7/7、`tests/tools.py` 13/13、`tests/config_truth.py` 17/17；生产 `ui_prod_check` 37/37、`docs/recovery-icon-8.0.0.json` 通过。
- 发布与生产：TUF v52→v53（399 目标，45 文件上传/1,159 基线跳过，oai 2.1.0 8,579,841 B / ambient 1.8.0 4,761,108 B）；阿里云 HTTPS 哈希一致（16/16）、immutable + precompressed gzip（console.css 70,092 B 字节一致）；本机生产原子升级 PID 31720（备份 `~/dev/backups/acumen3-pre-8.0.0-20261227-211900`，回滚点 `architecture-upgrade-20261227T131902Z`），28 包/21 启用、oai 2.1.0 worker 31832、ambient 1.8.0 worker 31805、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、回执 failed 1（历史）/dismissed 50/unresolved 0、`update check` 收敛 v53/8.0.0；GitHub Release v8.0.0（代码提交 `b1033cff0d49922d91ddab2ca253984a81bf1c65`）。证据 `docs/release-8.0.0.json`、`docs/production-8.0.0.json`、`docs/cloud-verify-8.0.0.json`、`docs/prod-ui-results-8.0.0.json`、`docs/recovery-icon-8.0.0.json`、`docs/OAI.md`、`docs/AMBIENT.md`。

## 7.0.0（2026-12-27）OAI 2.0 全量智能体修复、Satori/QQ 全能力、数据库/命令通道与 372× 查库

- 宿主/控制台 7.0.0；SDK 6.1.0；proto 3.9.0；oai 2.0.0，其余 27 个插件包不变。
- 根因修复：`admins` 留空时 `owner=false` 导致 full 档所有本地/群聊/Satori/终端工具被过滤；QQ 手打消息 `qq-client:<self_id>` 无法匹配名单。现空名单=不限制、填写后仅名单可用并兼容 `qq-client:`/`manual_self`；任务携带 owner，提醒/ambient 统一口径。
- 能力修复与升级：宿主 `satori_api` 自动归一标准方法与平台动作（裸动作走 `/v1/internal/`，QQ 141 项/微信 33 项全可调，按目录 mutating/kind 分类读写，`list/describe/logins`、跨账号、超时与媒体 `fetch_media`）；`satori_history`/`history_search` 支持 `scope=all` 跨群跨私聊跨账号与 SQL 关键词/时间过滤；新增宿主只读 `db_query` 与真实宿主 shell `exec_command`，oai 新增 `db_query`/`bash` 工具并保留 `run_terminal` 沙箱；系统提示完整能力指南、单轮步数 6→24、工具输出 24k、上下文压缩 60k；记忆页搜索框 13px→16px 修复。
- 性能：生产 2.5 GB 主库同索引查询，`sqlite3` CLI 6.334 ms → 宿主只读预编译池 0.017 ms（**372.6×**，`docs/agent-db-bench.json`）。
- 测试：新增 `tests/oai_agent_full.py` 11/11；oai 20、host 23、storage 3 单测；storage 只读拒写/列名/截断；`tests/console.py` 111/111、`console_pro.py` 86/86、`plugins.py` 306/306、`oai_ext.py`、`oai_image_search.py` 20/20、`tools.py` 13/13、`memory_search.py` 37/37、`memory_recall.py` 7/7、`config_truth.py` 17/17、`redesign.py` 60/60、`receipts.py` 29/29、`v1_restore.py` 等全部通过；`scripts/run_suite.py` 结果见 `docs/test-suite-results.json`。
- 发布与生产：TUF v51→v52（397 目标，44 文件上传/1,118 基线跳过，oai 2.0.0 7,165,249 B）；阿里云 HTTPS 哈希一致、immutable + precompressed gzip（console.css 70,090 B 字节一致）；本机生产原子升级 PID 9392（备份 `~/dev/backups/acumen3-pre-7.0.0-20261227-190418`，回滚点 `architecture-upgrade-20261227T110420Z`），28 包/21 启用、oai 2.0.0 worker 10326、admins 空且 full 全量工具生效、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、回执 failed 0/dismissed 50/unresolved 0、`update check` 收敛 v52/7.0.0；生产只读 UI 37/37、品牌 19/19、perf 冷 354ms/暖 144ms；GitHub Release v7.0.0（代码提交 `b492eaaec39f0ef1a7593e809fe63ef327f85766`）。证据 `docs/release-7.0.0.json`、`docs/production-7.0.0.json`、`docs/cloud-verify-7.0.0.json`、`docs/OAI.md`、`docs/PERFORMANCE.md`。

## 6.4.0（2026-12-27）GLES 令牌鉴权恢复、漏单/PDF/打印包补推与控制台「克制」精修

- 宿主/控制台 6.4.0；SDK 6.0.0；proto 3.8.0；插件仅升版 `gles 2.3.0`（其余 27 包复用已验证签名包）。
- 根因：6.3.0 的 GLES 2.2.0 误删只读令牌，真实远天站点 `/api/inbox`、`/api/pdf`、`/api/sort-guide` 均要求机器人 Bearer；生产 01:15 升级后 `tick` 401 且被 `Ok({"ok":false})` 吞成 `job done`，7 张新单与 PDF/打印包完全没推。
- GLES 2.3.0：恢复 `access_token` secret 与面板字段（留空不改、`token_set` only）、所有请求 `Authorization: Bearer`、401/403 中文详情、健康检查与轮询日志（同错误 5 分钟一条、恢复 info 一条）、token 校验；mock 强化鉴权并新增缺失/错误/清空恢复、留空保留、PDF/速查鉴权回归。
- 控制台 6.4：移除侧栏抽屉与菜单键（首页右滑环绕设置）、Dock 纯合成器位移 + 滚动整条缩放、设置 8 项工具入口、移除实例名称表单、筛选单点计数/胶囊换行/底部排序清除、`.recent-chip` 44px、SW 版本 6.4.0。
- 验收：`cargo test --locked --offline --workspace` 全过（gles 63/5 ignored）；`tests/gles.py` 148/148、`features.py` 62/62、`plugins.py` 306/306、`console.py` 111 项、`console_pro.py` 86/86、`redesign.py` 60/60、`config_truth.py` 17/17、`host_apis.py` 24/24；`ui_refine_e2e` 28/28、`ui_v6_e2e` 19/19、`ui_settings_gles_e2e` 38/38、`ui_gles_touch` 20/20、`ui_contrast_v6` 46 状态 0 违规、生产只读 UI 30/30；证据 `docs/design-6.4.0.md`、`docs/refine-6.4.0.json`、`docs/contrast-6.4.0.json`、`docs/v6-6.4.0.json`、`docs/ui-settings-gles-6.4.0.json`、`docs/gles-touch-6.4.0.json`、`docs/performance/console-6.4.0.json`、`docs/screenshots/v640/`。
- 发布与生产：TUF v48→v49（394 targets，43 文件上传、886 基线跳过，timestamp `9d353293…`）；宿主 26,217,208 B `c3dfc3e4…`，gles 2.3.0 `946fb816…`，console bundle `25c0cdfc…`，core gz `7a9405e1…`；阿里云 HTTPS 字节一致 + immutable/no-cache；本机生产 `~/dev/acumen3` 升级 PID 8819（gles worker 2.3.0 pid 8880），恢复令牌后立即补推 7 张漏单卡片/7 份原版 PDF/21 页打印包给王师傅（9 条 sent 回执），28 包/21 启用、双连接 online+events_live+connected、worker_errors=[]、doctor/config validate ok、未决回执 0、`update check` 收敛 v49；GitHub Release v6.4.0（代码提交 `2b6125a`）。证据 `docs/release-6.4.0.json`、`docs/production-6.4.0.json`。

## 6.3.0（2026-12-27）指令前缀列表、GLES 推送台重做与单一配置面

- 宿主/控制台 6.3.0；SDK 6.0.0；proto 3.8.0；插件仅升版 `gles 2.2.0`（其余 27 包复用已验证签名包）。
- 指令前缀：设置页改为可管理芯片列表（44px 删除/设为主/输入添加/Enter/快捷添加/内联校验/至少保留一个），真实 Chromium 删除 0.3ms 中位；保存仍写回 `command_prefix` 数组。
- GLES 2.2.0：彻底移除只读令牌（字段/请求头/门禁/表单/文档/旧键）；manifest `manages_config: true` 让控制台不再重复渲染 23 个字段，只留单入口与 80dvh 面板 iframe；推送台重做 5 标签页 + 单一 sticky appbar（滚动重叠 0px）+ 可读订阅组摘要/接收人卡片 + 四来源选择器 + 折叠筛选/内联自定义 + 周期时刻芯片 + 撤销 toast + 分段控件。
- 验收：`cargo test --locked --offline --workspace` 全过（gles 61/host 21）；`tests/gles.py` 135/135、`features.py`、`console.py`、`console_pro.py` 92/92、`plugins.py` 306/306、`host_apis.py`、`config_truth.py` 通过；`ui_settings_gles_e2e` 38/38、`ui_gles_touch` 20/20、`ui_contrast_v6` 44 状态 0 违规。证据 `docs/design-6.3.0.md`、`docs/console-design-options-6.3.0.json`、`docs/performance/console-6.3.0.json`、`docs/contrast-6.3.0.json`、`docs/ui-settings-gles-6.3.0.json`、`docs/gles-touch-6.3.0.json`、`docs/screenshots/v630/`。
- 发布与生产：TUF v47→v48（393 targets，43 文件上传、846 基线跳过，timestamp `7624c0e5…`）；宿主 26,207,592 B `31c20d1e…`，gles 2.2.0 `fd9c5c87…`（4,765,780 B），console bundle `3fd6b4f9…`，core gz 11,351,144 B `948dd347…`；阿里云 HTTPS 字节一致 + immutable/no-cache；本机生产 PID 28960（gles worker 2.2.0 pid 29023），28 包/21 启用，双连接 online+events_live+connected，worker_errors=[]，doctor/validate ok，未决回执 0；GitHub Release v6.3.0。证据 `docs/release-6.3.0.json`、`docs/production-6.3.0.json`。

## 6.2.0（2026-12-27）防撤回批量连撤真实图片与媒体保真、超限不丢图

- 宿主/控制台 6.2.0；SDK 6.0.0；proto 3.8.0；插件仅升版 `anti_recall 1.3.0`（其余 27 包复用已验证签名包）。
- 根因：线上 `23:51` 两条消息同时撤回触发 2 秒聚批，`deliver_many` 仅使用 `plain_summary`，把真实图片降级为 `[图片]` 文本；另修纯 `face`/`mface` 未走 XML、富媒体超元素/图片上限整条降级、媒体失败被 `OnceCell` 永久缓存、内部资源无扩展名一律按 JPEG、纯文本 `<...>` 被当 XML 元素。
- 修复：批量合并转发按节点内联真实 `<img>`（按目标账号上传）并保留表情，卡片后补发语音/视频/文件/失败图片；单条超限确定性失败改为文字说明 + 逐条发送真实媒体；媒体按字节嗅探真实扩展名/MIME（PNG/GIF/WebP），失败不缓存、撤回时重试；`send_plain` 与能力预检安全转义 `& < >`。
- 验收：`cargo test -p acumen-adapter -p acumen-anti-recall -p acumen-host`（adapter 13、host 21/6 ignored）；`tests/delivery_and_recall.py` 48/48（新增 6 项防撤回保真/重试/安全测试，10 万行查询 1673×）。证据 `docs/delivery-recall-results-6.2.0.json`。
- 发布与生产：TUF v46→v47（392 targets，43 文件上传、806 基线跳过，timestamp `c2de9a8c…`）；宿主 27,003,368 B `ac1f96ba…`，anti_recall 1.3.0 `14907ad0…`，console bundle `9c58c89a…`，core gz 11,675,932 B `ff0c5842…`；阿里云 HTTPS 字节一致 + immutable；本机生产 PID 24533（anti_recall worker 1.3.0 pid 24592），28 包/21 启用，双连接 online+events_live+connected，worker_errors=[]，doctor/validate ok，未决回执 0；GitHub Release v6.2.0。证据 `docs/release-6.2.0.json`、`docs/production-6.2.0.json`。

## 6.1.0（2026-12-27）设置工作室、GLES 2.1 去兼容与单页两份、插件门禁与筛选零闪烁

- 宿主/控制台 6.1.0；SDK 6.0.0；proto 3.8.0；插件仅升版 gles 2.1.0（其余 27 包复用已验证签名包）。
- 配置页：设置工作室（搜索 0.3ms / 输入 0.3ms / 只看已修改 / 分区索引 / 桌面双列纸面 / 移动端分区开关 / 未保存三层标记 / 放弃修改+撤销）；移动端滚动高度 7946→7241（-8.9%），桌面 6661→6292（-5.5%），同屏字段数量不低于旧版。
- 修复：吸底「放弃」补齐 `pro-discard-all` 处理并可撤销；未开启插件进入工作台改为门禁对话框「启用并进入/去设置/暂不」+ 宿主 409 中文 + 门禁页；插件功能开关补上真实提交。
- 功能页筛选：原位切换 hidden 并更新计数，保留筛选面板/详情/卡片节点，无 `filter-body-in` 重播；无闪烁。
- GLES 2.1.0：删除旧版单目标/旧格式别名/旧状态迁移/旧站点 GET 回退/旧面板 action/id/旧环境变量兼容；严格显式平台目标与 canonical 配置；重做石墨纸感 M3E 推送台（分区导航/未保存状态/放弃修改恢复）；新增「单页排序单自动两份」`print_single_page_two`（默认开，单页排序单打印包/直发/附件自动至少 2 份，2–5 份不叠加，多页与配送单不变）；包体 6,078,168→4,656,828 B（-23.4%）；生产清理 `target`/`print_sort_guides`/`pdf_on`。
- 验收：`console_pro` 86/86、`gles` 131/131、`plugins` 306/306、`ui_v6_e2e` 27/27、`ui_contrast_v6` 34 状态 0 违规、`ui_quality` 20/20、`ui_audit` 43/43、`ui_gles_touch` 12/12、生产只读 `ui_prod_check` 30/30；证据 `docs/design-6.1.0.md`、`docs/console-design-options-6.1.0.json`、`docs/performance/console-6.1.0.json`、`docs/contrast-6.1.0.json`、`docs/screenshots/v610/`。
- 发布与生产：TUF v41→v46（391 targets；最终 v46 以 gles 2.1.0 收尾，timestamp sha256 `2665bd21…`）；宿主流 26,217,288 B `448060ab…`，gles 2.1.0 `31d0ed24…`（4,656,828 B），console bundle `7411d183…`，core gz 11,351,763 B `32136df6…`；阿里云 HTTPS 全部字节一致 + immutable；本机生产 PID 32521，gles worker 2.1.0（worker 23 pid 7936），28 包，双连接 online+events_live+connected，worker_errors=[]，doctor/validate ok，未决回执 0；GitHub Release v6.1.0。证据 `docs/release-6.1.0.json`、`docs/production-6.1.0.json`。

## 6.0.0（2026-12-26）「墨韵」M3E 控制台、抽屉手势根治与 4.5× 首屏压缩

- 宿主/控制台/SDK 6.0.0；proto 3.8.0；28 插件全部复用已验证签名包（无变更）。
- 抽屉 bug：旧 `.nav-drawer` 的 `animation: drawer-in … both` 覆盖内联 transform，左滑只改遮罩 → 闪动且无法关闭；改为 `translate3d` 状态机 + `.dragging` 禁过渡 + 非被动 `touchmove` 防 pointercancel + 阈值/回弹/焦点恢复/`inert`。真实触摸 CDP `ui_v6_e2e` 27/27。
- 设计：「墨韵」衬线刊头 + 纸面分组列表 + M3 按钮层级；首页 390px 首屏更紧凑；顶栏帮助图标化 + 命令面板（⌘K/`/`，页面/设置/功能/指令搜索与执行）。三方案实测对比 `docs/console-design-options-6.0.0.json`；13 页×明暗+抽屉+面板 30 状态对比度 0 违规。
- 性能：`res/console-src` → `scripts/build_console.mjs`（CSS 12→1 合并压缩、JS 压缩）；宿主 `assets pack` gzip 预压缩签入 bundle + `serve_asset` gzip/ETag/304/immutable；JSON API gzip；Service Worker 外壳缓存。冷传输 1400→312 KB（4.49×）、JS 4.42×、CSS 6.54×、请求 20→11；暖传输 311→81 KB（3.84×，静态资源 0 字节）；拖拽 56/60 帧位移/0.705ms 每帧。
- 验收：生产 `ui_prod_check` 30/30、`ui_quality` 20/20、`ui_audit` 43/43、`ui_v6_e2e` 27/27、对比度 0 违规；`cargo test -p acumen-host` 21 passed；`tests/update_assets.py` 全过；`tests/ui_prod_check.py` 通过。
- 发布与生产：宿主 6.0.0（26,243,360 B sha256 `a314dc55…`）、console 6.0.0（34 资源 + bundle = 35 文件，bundle `e0495fa7…`）、core 6.0.0（gz 11,354,843 B `22324fcd…`）；TUF v41 保持不变（39 文件上传、719 跳过）；阿里云 HTTPS 校验通过；本机生产 PID 24656，28 包/20 启用，双 Satori online+events_live+connected，worker_errors=[]，doctor/config ok，未决回执 0；GitHub Release v6.0.0。证据 `docs/release-6.0.0.json`、`docs/production-6.0.0.json`、`docs/performance/console-6.0.0.json`、`docs/design-6.0.0.md`、`docs/screenshots/v600/`。


## 5.1.0（2026-12-26）宿主目标句柄、构建缓存与能力预检修复

- 宿主/控制台/SDK 5.1.0；proto 3.8.0；插件 anti_recall 1.2.1（跨平台转存按目标账号上传媒体，修复微信→QQ 404 丢图）、stats 1.3.1（默认平台配置分组）；其余 26 包复用 5.0.0。适配器仅构建脚本提交：satori-wx `e50ad3c`、satori-qq `86674af`。
- 架构：SDK `TargetRef` 不透明`r1_`句柄（worker generation 绑定、5 分钟过期、4096 上限）+ 宿主 `target.resolve`/`message.send`/`media.upload`，平台名/线网 ID/账号/重试状态留在宿主；`scripts/araea`+`Makefile`+`workspace-layout.toml` 统一 check/test/perf/build；外部缓存、sccache 可选、`SOURCE_DATE_EPOCH`、thin LTO cgu=8 strip abort panic；WX 原生对象缓存、QQ javac/D8/native 缓存。
- 性能：宿主 40,183,264 B→26,213,080 B（-34.8%）；启动/READY 1079→843 ms（-21.9%）；release 隔离 159.7 s（cgu=8 首次 127.6 s，cgu=1 269 s）；dev 增量 0.63 s；mock 事件 14.1 ms / 发送 204 msg/s / 慢发送控制面 p95 9.4 ms；32 MiB 流式上传宿主 RSS +940 KiB；WX/QQ 暖构建 2.8/4.1 s。证据 `docs/performance/`。
- 修复与验收：合并转发折叠为单 `message` 元素、纯文本尖括号占位不计元素/上限、事件日志平台别名、插件锁版缓存失效、mock 事件按序广播与实际能力声明；check host/contract/plugin、smoke、e2e 58/58、全量回归 43/43（target_ref 9/9、delivery_and_recall 42/42、plugins 306/306）、WX/QQ 测试+构建通过。
- 发布与生产：TUF v40→v41（388 targets，41 文件上传、680 基线跳过，timestamp sha256 `77fa6959…`）；console/core 5.1.0 上线阿里云并 HTTPS 哈希核验；生产 `~/dev/acumen3` 备份 `~/dev/backups/acumen3-pre-5.1.0-20261226-141748` 后原子升级（pid 15155，host sha256 `135a4ecb…`，28 包/20 启用，双连接 online+events_live，worker_errors=[]，doctor/config validate ok，unresolved 0，update check 收敛 v41）；GitHub Release `v5.1.0`。证据 `docs/RELEASE.md`、`docs/release-5.1.0.json`、`docs/production-5.1.0.json`、`docs/architecture-upgrade.md`。

## 5.0.0（2026-12-26）统一适配器契约、流式媒体与能力缓存

- 宿主/控制台/SDK 5.0.0；proto 3.8.0；变更插件 oai 1.14.0、ambient 1.7.0、gles 1.2.0、webshot 1.3.0（其余 24 包复用 4.0.0）；适配器 satori-wx v0.34.0、satori-qq 0.66.0。
- 三仓共享 `satori-link/v1` 契约（鉴权/READY/session epoch/sequence/resume replay/心跳/能力快照 digest+limits/SendReceipt+RetryClass/错误 envelope/MediaRef/health+status）；媒体 64 KiB 流式上传；能力快照 0.8413ms→0.0019ms（440×）；TUF v39→v40（386 targets，上传 43 文件）；生产与 GitHub Release 完成。详见 `docs/RELEASE.md`、`docs/architecture-5.0.0.md`。

## 4.0.0（2026-12-26）三仓职责硬边界、宿主模块化与 100x+ 热点优化

- 宿主/控制台 4.0.0；SDK 4.0.0；`gles 1.1.0`（含 1.0.11 排序架件别视觉）、`live_remind 1.1.0`、`stats 1.3.0`、`anti_recall 1.2.0`、`ai_news 1.3.0`、`welcome 2.1.0`、`lurker 2.1.0`、`oai 1.13.0`、`autoreply 1.2.0`、`channel_info 1.0.3`、`group_title 1.1.2`；其余 17 包不变；proto 3.7.0。
- 架构边界：新增 `acumen-contract`/`storage`/`adapter`/`bus`/`auth`/`outbox`/`history`/`scheduler`/`package`/`media-core` 十个 crate；宿主拆分为 `services/*`、`console/*`、`pipeline/*`、`receipts/*`、`directory.rs`、`gate.rs`；统一 `platform:self_id` 身份、`TargetSpec` 显式平台目标与 `platform_profile`；会话 epoch/ID/sequence 贯穿 READY/事件/grant/bus/回执；发送幂等键必填、`confirmed/unknown/partial/failed/unverified` 状态机 + `receipt_audit` + 回声 actor；`TxnGate`/`KeyedGate` 票据替代跨 await 锁；生产路径无 panic/unwrap 依赖。GLES 与 live_remind 配置/状态路由迁移为显式平台，禁止按形状猜平台。
- 性能：80k 行历史检索修订缓存 66.265ms→0.090ms（**740×**）；10 万行 message_id 精确查询 24.264ms→0.0122ms（**1983×**）；系统日志增量缓存 868.92ms→4.93ms（**176×**）；80 条回执批量对账 HTTP 80→1。证据 `docs/architecture-bench-4.0.0.json`、`docs/architecture-4.0.0.md`。
- 验证与发布：`cargo test --offline --workspace` 203 passed / 0 failed / 11 ignored；e2e 58/58、delivery_and_recall 41/41、receipts 29/29、plugins 306/306、features 61/61、gles 127/127、routing 77/77、host_apis 24/24、console_pro 69/69；TUF v39（382 目标，上传 50 文件）；生产 `~/dev/acumen3` 备份 `/data/data/com.termux/files/home/dev/backups/acumen3-pre-4.0.0-20261226-182519` 后升级 4.0.0（PID 32178，28 包/20 启用，双 Satori online+events_live，`worker_errors=[]`，doctor/config validate ok）；阿里云 Caddy 边缘 immutable 缓存规则已上线并 HTTPS 校验；GitHub Release v4.0.0 + satori-wx v0.33.0 + satori-qq 220-0.65.0。证据 `docs/release-4.0.0.json`、`docs/production-4.0.0.json`、`docs/RELEASE.md`。

## 3.25.1（2026-12-26）GLES 1.0.11 排序架件别视觉升级（黑色杠P vs 黑色基础版）

- 仅 gles 1.0.11 热更新；宿主/控制台 3.25.0、其余 27 包与 TUF 基线 v37 不变，增量发布 TUF v38（371 目标，4 文件）。
- 现象：新单速递彩色架位速查里黑色杠P 与黑色基础版都显示黑底色名块，只能读「黑P」文本区分，扫图效率低。
- 设计（三方案实测对比）：A 暖橙粗框+斜纹底+实色切角 P；B 容器浅橙底+不对称圆角+切角 P+漆名样块；C 单色斜纹+黑切角。实拍对比选 B 为底、融合 A 的斜纹底与 C 的纹理语言：以 M3E tonal 语义新增 `--md-variant-p`（浅 #9d3607 6.73:1、深 #ffb27a 7.47:1），与主色（本单描边）和三级色（试装虚线）互不抢占；杠P 格为斜纹暖橙底 + 1.7px 实色框 + 12px 切角 P 标 + 漆名斜纹样块，基础版保持中性格底与实色漆名条，试装为紫调虚线框 + 试标；去掉漆名后缀 P/试 与重复文本，标题栏按需显示图例。
- 验收：`cargo test -p acumen-gles --locked` 60 passed / 5 ignored；真实 Chromium `ui_gles_cards.mjs` **16/16** 页（新增 `rack-variants` 明暗对照，P 标尺寸/对比度/不重叠/纹样/图例/DOM 边界与行对齐），`docs/gles-card-results.json` 与 `docs/screenshots/gles-rack-variants-{light,dark}.png`；`tests/gles.py` 131/131、`tests/plugins.py` 306/306。
- 发布与生产：TUF v38 线上 timestamp sha256 `1a2661613a2fad1c89ac1c3f88afc36becc2ec685835a38e85933a8fda594c2a`，目标包 `b9e9a31c…` 5,989,399 B；阿里云 `/var/www/bot-updates/acumen-v3` 4 文件发布并 HTTPS 哈希核验，Caddy active，ssh bot 仅作静态发布通道；生产 `~/dev/acumen3` 备份 `/data/data/com.termux/files/home/dev/backups/acumen3-pre-gles-1.0.11-20261226-181409` 后热切换 1.0.10→1.0.11（generation 236，worker 29 pid 5967），双 Satori online+events_live、`worker_errors=[]`、doctor/config validate ok、未决回执 0。证据 `docs/release-3.25.1.json`、`docs/production-3.25.1.json`。

## 3.23.0（2026-12-26）连接状态与 WebUI 体验精修（日志最新在上、手势完整化、主题统一）

- 宿主/控制台 3.23.0；28 个插件包、proto 3.7.0、sdk 3.8.0 与 TUF v36 不变。
- 连接状态：`satori.rs` 以 `events_live` 判断连接存活，快照输出 `connected` 且 `online = events_live || platform_online`；修复 QQ 已连接但 WebUI 显示未连接/离线；前端统一 `connLive()`。
- 日志：消息与事件/系统日志最新在上；取消内层滚动改整页单层滚动，行级 `content-visibility:auto`；进入日志跟随最新、向下阅读自动暂停并显示「N 条新消息 · 回到最新」胶囊；SSE 常驻；新增行增量前插（事件 55×、系统日志 75.5×；后端 151.9×）；纯媒体消息不再输出 raw `<img>` 文本。
- 视觉与交互：记忆搜索焦点移除内部黑框只保留胶囊焦点环；首页在岗卡改为纸感主题自适应「晨光纸韵」（3 方案实测选 A，648 组合 4536 断言 0 失败最低 4.93:1），外观预览同源；侧栏数字改静音 `.drawer-count`（无黑底方块）；二级页手势支持右滑返回/左滑回主页面，主页面左右滑循环切页；关闭弹层清理重复历史。
- 验收：cargo 测试全过；`logs_events.py` 29/29、`console.py` 全过、`console_pro.py` 69/69、`redesign.py`（ui_redesign 64/64）、`memory_search.py` 37/37、`ui_prod_check.py` 通过；`ui_quality_3_23_e2e.mjs` 生产 20/20；`ui_prod_check.mjs` 生产 30/30；13 页 × 明暗对比度 0 违规；样张 `docs/screenshots/v323/`。
- 发布与生产：生产 `~/dev/acumen3` 备份 `~/dev/backups/acumen3-pre-3.23.0-20261226-082715` 后升级 3.23.0（PID 24541，双 Satori online+events_live，28 包/20 启用，worker_errors=[]，doctor/config validate ok，unresolved 0）；阿里云发布 console/3.23.0 + core/3.23.0 + latest（36 文件，跳过 484 基线，HTTPS 哈希一致，TUF v36 保持）；GitHub Release v3.23.0（代码提交 `c6630f8`）。记录见 `docs/release-3.23.0.json`、`docs/production-3.23.0.json`、`docs/design-3.23.0.md`。

## 3.22.0（2026-12-26）今日头条视频原生解析与截图黑图根治

- 宿主/控制台 3.22.0；`video_parse` 1.2.0、`webshot` 1.2.1；proto 3.7.0 / sdk 3.8.0；TUF v36（367 历史目标、28 可见包，增量上传 44 文件）。
- 根因：头条视频短链落到移动端黑底视频占位页（整页 97.7% 近黑），桌面 UA 访问 `www.toutiao.com` 又是 72KB 反爬挑战壳；旧 webshot 实际只产出 1280×1 / 141B 黑色条图。
- `acumen-video-links` 新增 `toutiao` 平台路由（`m/www.toutiao.com/is`、`/video/<id>`、`/i<id>`、`adshare`）；`video_parse` 新增 `toutiao.rs`：移动 SSR `RENDER_DATA` → `playAuthTokenV2` → 官方 VOD `GetPlayInfo`（360p/480p/720p/1080p 主备镜像，`prefer_quality` 选档默认 720p、主镜像失败切备镜像、超体积降档），文章/图集拒绝，失败回退 yt-dlp `Toutiao`；参考 yt-dlp `ToutiaoIE` 与 `ucmao/media-parser`。
- `webshot`：今日头条视频路由永不进入网页截图（即使 video_parse 未订阅，手动截图交回视频解析）；文章/微头条/问答改写 `m.toutiao.com` + 移动 UA + 480 宽 + 强制整页 CDP 读取白底 SSR 正文；整页空白检测跳过全黑/全白图（纯色非黑白色块页不误杀），旧 1280×1 黑条不再发送。
- 验收：`cargo test --locked --offline --workspace` 全过（video-links 7、video-parse 18、webshot 8 项）；`tests/video.py` 54/54、`tests/plugins.py` 304/304、`tests/video_native.py` 6/6、`tests/versions.py` 14/14；生产只读 UI 30/30（`docs/prod-ui-results-3.22.0.json`）。
- 真实链路：两个头条样本短链在隔离实例与生产 QQ 测试群 1126269891 均取片成功（720p 10.9 MiB/11.5s、720p 7.7 MiB/9.0s）；头条文章实测 480×1022/192,916B 可读长图。证据 `docs/toutiao-live-results-3.22.0.json`。
- 发布与生产：生产 `~/dev/acumen3` 备份 `~/dev/backups/acumen3-pre-3.22.0-20261226-064732` 后升级 3.22.0（PID 16355，28 包/20 启用，webshot 1.2.1、video_parse 1.2.0，双 Satori online+events_live，`worker_errors=[]`，doctor/config validate ok，回执 unresolved 0，TUF v36 无待更新）；阿里云发布 console/3.22.0、core/3.22.0、webshot 1.2.1、video_parse 1.2.0 并 HTTPS 校验；GitHub Release v3.22.0。记录见 `docs/release-3.22.0.json`、`docs/production-3.22.0.json`。

## 3.21.0（2026-12-26）首页右滑抽屉与日志分轨、系统日志缓存 140×

- 宿主/控制台 3.21.0；28 个插件包、proto 3.7.0、sdk 3.8.0 不变；TUF 保持线上 v34（仅新增 console/3.21.0 与 core/3.21.0 及 latest）。
- 顶栏菜单键移到最左 leading 位；首页内容区右滑直接跟手拉出左侧导航抽屉（阈值/速度/遮罩/焦点/减少动效完整），其他页面左缘右滑与主区横滑切页保持。
- 实时日志分轨：新增宿主内置事件时间线（消息/媒体段/群成员进出/被移出/禁言/解除/入群申请/好友/头衔/撤回/机器人动作与发出消息），`logs/events.jsonl` 落盘 8MiB 轮转 + 内存 5000 条 + SSE 断点推送；日志页 M3E 分段控件「消息与事件 / 系统日志」，默认系统日志不刷屏；时间线支持搜索/会话/平台/四分类 chip/跟随/复制导出/200 条窗口按需加载，群名成员名自动记忆，内容脱敏。
- 系统日志新增增量 `LogStore`（inode/mtime/偏移只解析新增行、80k 行、250ms 目录快照合并、修订号+查询序列化缓存）：20 文件 × 4000 行（9.14 MB）冷读 875.06ms → 热读 6.24ms = 140.3×。
- 验收与发布：`tests/logs_events.py` 29/29（含 UI 14 项）、`ui_redesign_e2e` 64/64、`ui_prod_check` 30/30、全量回归 40/40（`docs/test-suite-results.json`）；生产 `~/dev/acumen3` 备份 `/data/data/com.termux/files/home/dev/backups/acumen3-pre-3.21.0-20261226-063826` 后升级宿主/控制台 3.21.0（PID 32686，28 包/20 启用、双 Satori online+events_live、`worker_errors=[]`、doctor/config validate ok、回执未决 0、TUF v34 364 目标、`/api/logs` 热读中位 4.28ms、只读 UI 30/30）；阿里云发布 console/3.21.0 + core/3.21.0 + latest（35 文件、跳过 411 基线，HTTPS 哈希一致）；GitHub Release v3.21.0（代码提交 `1702ff2`，https://github.com/araea/acumen/releases/tag/v3.21.0）。记录见 `docs/release-3.21.0.json`、`docs/production-3.21.0.json`、`docs/logs-events-results.json`、`docs/design-3.21.0.md`。


## 3.20.0（2026-12-26）DeepSeek 官方图片搜索 image_search 与大文件文件通道

- 宿主/控制台 3.20.0；oai 1.12.1；其余 27 个插件与 proto 3.7.0 / sdk 3.8.0 不变；TUF v33→v34（364 历史目标）。
- OAI 智能体：web/full 档新增 `image_search`，支持 `text_to_image` 以文搜图与 `image_to_image` 以图搜图（公网 URL / 收件箱附件 / 工作区路径、辅助 query、region 相对裁剪、need_content），本地校验重编码 ≤32 MiB / 10–8192px，结果含图片临时直链/缩略图/来源页/摘要/权威性/排序分；默认把前 2 张结果图缩放后附给多模态模型看（0–4 可调），可用 `satori_action` 发群或 `view_image` 看大图；408/429/5xx 退避重试、多密钥轮换、402/401/400 内容审核/413 明确提示；空结果换词建议。
- 宿主：`http_request` 新增 `body_file`（≤48 MiB，canonical 校验）与 `response_file`（≤64 MiB 原子落盘 0600，回包仅 4000 字预览），突破 1 MiB 协议帧和 2 MiB body 上限；OAI 模型补全、ASR/TTS、头像、远程媒体下载/发送、satori_read save、satori_api fetch 全部改走文件通道，大图与长上下文不再截断。
- 验收与发布：`cargo test --locked --offline --workspace` 全过（oai 18/18）；新增 `tests/oai_image_search.py` 20/20（含 3.24 MB 大图请求体 >1 MiB 文件通道、裁剪 120×80→60×80、503 重试、内容审核、空结果、视觉附图、attach=0、工具档位关闭不挂载）；修复 3.19.0 `message_activity_v1` 写 meta 导致 `tests/migrate.py` 失败（改用 PRAGMA user_version），并补齐 `tests/ui_prod_check.py` 夹具设置/目录数据；真实 DeepSeek API `text_to_image`/`image_to_image` 实测 200，正式 3.20.0 包（oai 1.12.1）+ 真实密钥隔离端到端 5/5。生产 `~/dev/acumen3` 备份 `~/dev/backups/acumen3-pre-3.20.0-20261226-051655` 后升级宿主/控制台 3.20.0 与 oai 1.11.0→1.12.0→1.12.1（PID 20958，28 包/20 启用、双 Satori online+events_live、worker_errors=[]、doctor/config ok、回执未决 0、TUF v34 364 目标、只读 UI 28/28）；阿里云发布 console/3.20.0 + core/3.20.0 + oai 1.12.1 + TUF v33→v34（共 42 文件、跳过 372/409 基线，HTTPS 校验通过）；GitHub Release v3.20.0（代码提交 `4c60a98`，https://github.com/araea/acumen/releases/tag/v3.20.0）。记录见 `docs/release-3.20.0.json`、`docs/production-3.20.0.json`、`docs/oai-image-search-results.json`、`docs/deepseek-image-search-live-3.20.0.json`、`docs/deepseek-image-search-e2e-3.20.0.json`。


## 3.19.0（2026-12-26）账号身份区/范围选择与 M3E 配置、欢迎/潜水 2.0、活动查询 105× 加速

- 宿主/控制台 3.19.0；welcome 2.0.0、lurker 2.0.1；proto 3.7.0、sdk 3.8.0；TUF v32（362 历史目标）。
- 控制台：首页账号整宽三列 Grid + 平台头像 + 状态胶囊；`/api/avatar` 内存 6h 缓存/ETag/304；设置实时账号卡与窄屏修复；范围编辑器改为可删标签/三态筛选/搜索；选择器 M3E sheet（目录勾选、平台分段、适配器+群聊/私聊手动添加、chips、40ms 本地筛选、取消零副作用）；欢迎/潜水配置中文化+模板卡片+实时预览+默认值基线（打开不脏）；对比度 13 页 × 明暗 0 违规；生产只读 UI 28/28、账号范围 20/20、夹具 20/20。
- 欢迎 2.0.0 / 潜水 2.0.1：V1 全功能对齐（验证 any/answer/code/math、提醒合并、超时动作、留档分页/清除/复核移出、入群审批；潜水长图/后台移出暂停继续取消续跑/提醒升级/自动清理/豁免/历史），新增重启中断提示与续跑、模板/自定义占位符、按群覆盖、`message_activity` 日桶与覆盖索引（2.4M 消息 810.64ms→7.73ms=104.9×）。
- 验收：`cargo test --locked --offline --workspace` 全过；`config_truth` 17/17、`plugins` 303/303、`features` 61/61、`v1_restore` 65/65、`console_pro` 69/69、`console` 通过、`ui_experience` 25/25、`ui_accounts_scope` 20/20、`ui_prod_check` 28/28；生产 `~/dev/acumen3` PID 14892，28 包/20 启用，双 Satori online+events_live，worker_errors=[]，doctor/config ok，update check v32，welcome 2.0.0/lurker 2.0.1。



# 知微 Acumen 进展

## 6.3.0（2026-12-27）指令前缀列表、GLES 推送台重做与单一配置面

- 宿主/控制台 6.3.0；SDK 6.0.0；proto 3.8.0；插件仅升版 `gles 2.2.0`（其余 27 包复用已验证签名包）。
- 指令前缀：设置页改为可管理芯片列表（44px 删除/设为主/输入添加/Enter/快捷添加/内联校验/至少保留一个），真实 Chromium 删除 0.3ms 中位；保存仍写回 `command_prefix` 数组。
- GLES 2.2.0：彻底移除只读令牌（字段/请求头/门禁/表单/文档/旧键）；manifest `manages_config: true` 让控制台不再重复渲染 23 个字段，只留单入口与 80dvh 面板 iframe；推送台重做 5 标签页 + 单一 sticky appbar（滚动重叠 0px）+ 可读订阅组摘要/接收人卡片 + 四来源选择器 + 折叠筛选/内联自定义 + 周期时刻芯片 + 撤销 toast + 分段控件。
- 验收：`cargo test --locked --offline --workspace` 全过（gles 61/host 21）；`tests/gles.py` 135/135、`features.py`、`console.py`、`console_pro.py` 92/92、`plugins.py` 306/306、`host_apis.py`、`config_truth.py` 通过；`ui_settings_gles_e2e` 38/38、`ui_gles_touch` 20/20、`ui_contrast_v6` 44 状态 0 违规。证据 `docs/design-6.3.0.md`、`docs/console-design-options-6.3.0.json`、`docs/performance/console-6.3.0.json`、`docs/contrast-6.3.0.json`、`docs/ui-settings-gles-6.3.0.json`、`docs/gles-touch-6.3.0.json`、`docs/screenshots/v630/`。
- 发布与生产：TUF v47→v48（393 targets，43 文件上传、846 基线跳过，timestamp `7624c0e5…`）；宿主 26,207,592 B `31c20d1e…`，gles 2.2.0 `fd9c5c87…`（4,765,780 B），console bundle `3fd6b4f9…`，core gz 11,351,144 B `948dd347…`；阿里云 HTTPS 字节一致 + immutable/no-cache；本机生产 PID 28960（gles worker 2.2.0 pid 29023），28 包/21 启用，双连接 online+events_live+connected，worker_errors=[]，doctor/validate ok，未决回执 0；GitHub Release v6.3.0。证据 `docs/release-6.3.0.json`、`docs/production-6.3.0.json`。

## 4.0.0（2026-12-26）三仓职责硬边界、宿主模块化与 100x+ 热点优化

- 宿主/控制台 4.0.0；SDK 4.0.0；`gles 1.1.0`（含 1.0.11 排序架件别视觉）、`live_remind 1.1.0`、`stats 1.3.0`、`anti_recall 1.2.0`、`ai_news 1.3.0`、`welcome 2.1.0`、`lurker 2.1.0`、`oai 1.13.0`、`autoreply 1.2.0`、`channel_info 1.0.3`、`group_title 1.1.2`；其余 17 包不变；proto 3.7.0。
- 架构边界：新增 `acumen-contract`/`storage`/`adapter`/`bus`/`auth`/`outbox`/`history`/`scheduler`/`package`/`media-core` 十个 crate；宿主拆分为 `services/*`、`console/*`、`pipeline/*`、`receipts/*`、`directory.rs`、`gate.rs`；统一 `platform:self_id` 身份、`TargetSpec` 显式平台目标与 `platform_profile`；会话 epoch/ID/sequence 贯穿 READY/事件/grant/bus/回执；发送幂等键必填、`confirmed/unknown/partial/failed/unverified` 状态机 + `receipt_audit` + 回声 actor；`TxnGate`/`KeyedGate` 票据替代跨 await 锁；生产路径无 panic/unwrap 依赖。GLES 与 live_remind 配置/状态路由迁移为显式平台，禁止按形状猜平台。
- 性能：80k 行历史检索修订缓存 66.265ms→0.090ms（**740×**）；10 万行 message_id 精确查询 24.264ms→0.0122ms（**1983×**）；系统日志增量缓存 868.92ms→4.93ms（**176×**）；80 条回执批量对账 HTTP 80→1。证据 `docs/architecture-bench-4.0.0.json`、`docs/architecture-4.0.0.md`。
- 验证与发布：`cargo test --offline --workspace` 203 passed / 0 failed / 11 ignored；e2e 58/58、delivery_and_recall 41/41、receipts 29/29、plugins 306/306、features 61/61、gles 127/127、routing 77/77、host_apis 24/24、console_pro 69/69；TUF v39（382 目标，上传 50 文件）；生产 `~/dev/acumen3` 备份 `/data/data/com.termux/files/home/dev/backups/acumen3-pre-4.0.0-20261226-182519` 后升级 4.0.0（PID 32178，28 包/20 启用，双 Satori online+events_live，`worker_errors=[]`，doctor/config validate ok）；阿里云 Caddy 边缘 immutable 缓存规则已上线并 HTTPS 校验；GitHub Release v4.0.0 + satori-wx v0.33.0 + satori-qq 220-0.65.0。证据 `docs/release-4.0.0.json`、`docs/production-4.0.0.json`、`docs/RELEASE.md`。

## 3.17.1（2026-12-26）微信公众号长截图浮层修复与 README 精简

- 宿主/控制台 3.17.1；28 个插件包、proto 3.7.0、sdk 3.8.0、TUF v29 不变。
- 整页截图：截屏前隐藏 fixed 顶/底栏与悬浮卡片，sticky 还原普通流保留内容，fixed 正文应用壳放行；微信文章底部作者/操作栏不再叠在正文第一页中间；视频 iframe 通过起始脚本记录 `data-cover`，以封面与播放按钮替换转圈占位。
- README 精简为安装与打开 Web 控制台两步，移除插件列表、开发细节与文档目录。
- 验收：`cargo test --locked --offline --workspace` 通过；真实公众号移动 UA 长截图通过（作者栏消失、视频封面正常、桌面 UA 验证页识别）；`tests/plugins.py` 303/303；生产 3.17.1（PID 20129）双 Satori online+events_live、28 包/20 启用、worker_errors=[]、doctor/config ok、未决回执 0、`ui_prod_check` 22/22；阿里云发布 console/3.17.1 + core/3.17.1（34 文件，TUF v29 不变）。

## 3.17.0（2026-12-26）「石墨 · 纸感」控制台与配色引擎重构

- 宿主/控制台 3.17.0；28 个插件包、proto 3.7.0、sdk 3.8.0、TUF v29 不变。
- 设计系统：`theme.js` 重写为 20.6KB 零依赖 OKLCH 纸感引擎 v4（旧 97.8KB，配色构建 545.4→3.97ms = 137×）；`scripts/make-console-tokens.py` 从新引擎生成默认白纸·石墨·柔和令牌；`ui.css` 纸感层统一纸面/卡片/图标底板/Dock/首页/外观页/响应式。
- 体验：三张纸 × 三风格 × 五点缀色（180 组合 3600 次对比度断言最低 6.29:1）；外观页 32→17 项首屏选择，进阶项折叠并记忆展开；首页石墨墨块 Hero 一屏完整、头像安全区不裁切；移动端纯图标 Dock + 滑动上方提示气泡；图标底板全部对比度达标；石墨品牌图标与 PWA 资产更新；`/api/theme` 支持 `paper`。
- 性能/无障碍：默认首页不加载配色引擎；主题切换 157.7→43.7ms；首页可交互 276ms；13 页 × 明暗渲染对比度 0 违规；360/390/1280 无溢出、44px 触控、大字号重排、减少动态。
- 验收：`ui_experience_e2e` 24/24、`ui_prod_check` 22/22、`ui_audit` 43/43、`tests/console.py`、`tests/console_pro.py` 69/69、`tests/redesign.py`（`ui_redesign_e2e` 61/61）、`tests/ui_prod_check.py` 全过；`make-icons.py --check`、`make-console-tokens.py --check` 通过；设计对比 `docs/console-design-options-3.17.0.json`、性能 `docs/console-perf-3.17.0.json`、对比度 `docs/theme-contrast-3.17.0.json`、样张 `docs/screenshots/v317/`。
- 生产：备份 `~/dev/backups/acumen3-pre-3.17.0-20261226-003916` → 宿主 3.17.0（PID 31063）→ 控制台资源 3.17.0（bundle `e5e2c507…`）；双 Satori online+events_live、28 包/20 启用、worker_errors=[]、doctor/config ok、未决回执 0；阿里云发布 console/3.17.0 + core/3.17.0 + latest（34 文件，TUF timestamp v29 不变），HTTPS 校验通过；GitHub Release v3.17.0。

## 3.12.0（2026-12-25）Web UI 人性化与交互重构

- 宿主/控制台 3.12.0；28 个插件因 manifest 分类统一全部补丁升版，epoch 1；proto 3.7.0 / sdk 3.8.0 不变；TUF v25。
- 新品牌：双弧环抱暖金光点图标，scripts/make-icons.py 生成 SVG/192/512/maskable/monochrome/apple-touch，统一顶栏、抽屉、帮助、连接页与回退页。
- 六类任务分类：AI 智能、群聊互动、群聊管理、图片与视频、资讯与提醒、系统与工具；已安装、可获取、配置、帮助、面板共用同一映射。
- 筛选平铺无横滑；恢复页概览主操作并入标题行；可获取详情按状态给出安装/更新/重新启用/解除锁版/打开面板/打开配置/回退/管理主操作；权限白话化；专业低频项收进折叠。
- 手势：左缘右滑开抽屉、抽屉左滑关闭、主页面横滑切换，带阈值/跟手/减少动效；Alt+M、Alt+←/→ 与按钮等价。
- 最近使用与推荐；更新页页面/核心卡片；自动更新默认开启；控制台资源热更新；宿主核心整包验签、原子替换、安全重启、健康检查与自动回退（tests/update_assets.py 22 项）。
- 验收：cargo test --locked --workspace 全过；run_suite 36/36（400.32s，CPU 1131.15s）；redesign.py 7 项（Chromium 48 项）；生产 UI 只读巡检 7/7；证据 docs/production-3.12.0.json、docs/release-3.12.0.json、docs/redesign-ui-results.json、docs/redesign-results.json、docs/update-assets-results.json、docs/test-suite-results.json。
- 发布与生产：GitHub Release v3.12.0；console/3.12.0、core/3.12.0、TUF v25（351 目标，上传 52 文件跳过 50 基线）；Caddy acumenV3 路由更新；生产备份 acumen3-pre-3.12.0-20261225-043316 后升级到 3.12.0，双 Satori online+events_live、worker_errors=[]、doctor/validate ok、auto=true、0 更新、search.db 复用无重建。

## 3.11.1（2026-12-25）长期记忆检索生产性能修复（宿主/控制台 3.11.1）

- 问题：3.11.0 上线后生产 305 万条实测发现 FTS5 表同时存放原文/元数据列时，高频词（`表情` 84,274 条命中）在 BM25 排序下连带物化全部内容，单查 3.7 秒；窄筛选也可能因只看全局候选而漏结果。
- 修复：index schema v2（启动自动重建）——`msg_fts` 只存 jieba 分词 tokens，原文与元数据移到普通 `docs` 表（主键回表 + 会话/成员/时间与图片/回复/语音/视频/@ 部分索引）；首建追平后再一次性建立二级索引；查询「FTS 候选 → docs 回表筛选」，筛选候选不足时逐级放宽到 2500，仍不足回退到限定范围 `plain LIKE`（结果与 SQLite 全量计数一致）；会话下拉上限从 300 提升到 500（生产 388 个会话全部可选）。
- 验收：cargo test --locked --workspace 37 目标 121 passed / 9 ignored；tests/memory_search.py 37/37（schema 2）、memory_recall.py 7/7；3.11.1 全量 run_suite 见下；隔离离线安装 3.11.1/28 包/doctor/config validate/console 3.11.1 通过且真实 shortcuts 未变；生产 3.11.1 重启复用索引无重建、doctor/config ok、双 Satori online+events_live、worker_errors=[]、启动后 0 warn/error、回执旧 failed 16/dismissed 9/unresolved 0/新增 failed 0、update check v24（323 目标/0 更新）、388 会话分面；生产 UI 只读巡检 6/6。
- 性能：生产 3,057,262 条消息、索引 3,017,594 条有文字记录（1.17 GiB）；全量首建约 4 分 40 秒后台完成；热查询中位 12.56 ms vs LIKE 取最新 20 条中位 3,762.2 ms → **299.5×**；`表情` 94.9 ms（最慢 259 ms）、`今天` 26.7 ms、`服务器 迁移` 2.8 ms、空结果 1.1 ms；筛选 `会话 1097295981 + 猫猫` 161 ms 返回完整 6 条。证据 docs/memory-bench.json、docs/production-3.11.1.json、docs/prod-ui-results.json、docs/screenshots/prod-*.png。
- 发布：GitHub Release v3.11.1 + console/3.11.1；TUF 保持 v24（无插件变更）；3.11.0 的 TUF v24 / Release v3.11.0 作为插件基线保留。

## 3.11.0（2026-12-25）长期记忆检索 + 控制台失败回执与可获取清单重排

- 交付：宿主 `crates/host/src/search.rs`（独立 data/search.db FTS5 + jieba 后台增量索引、分面、作用域服务 history_search、CLI history search/index、控制台搜索 API）；控制台底栏第六项「记忆」M3E 搜索页（会话/成员/类型/时间筛选、自定义日期、加载更多、命中高亮、原地上下文、键盘 `/ ↑ ↓ Enter Esc`、索引进度自动刷新、360–1280px 无溢出、真实 Chromium 20 项）；oai 1.8.0 `history_search` 工具；ambient 1.6.0 `recall_enabled/recall_max/recall_older_minutes` 长期回忆注入（排除最近窗口与自己，失败静默，无外部调用）；控制台失败回执可解释可直达（顶栏「未送达 N」按钮、恢复页顶部说明卡、按原因筛选/建议/未送达原文/技术详情/重新对账不重发/忽略确认）与「可获取」分类紧凑清单（28 项 7 组、行高 122–128px、已安装只留详情）。
- 验收：cargo 121 passed/9 ignored；新增 memory_search.py 37/37、memory_recall.py 7/7；console.py ui_audit 43/43、receipts 12/12、e2e 11/11、stability 13/13；social_memory 57/57、v1_restore 65/65、console_pro 69/69；全量 run_suite 34/34（351.23s，CPU 1035.34s）；隔离离线安装 3.11.0/28 包通过；生产 3.11.0 UI 只读巡检 6/6（`docs/prod-ui-results.json`）。
- 发布：GitHub Release v3.11.0（8 资产）；TUF 在 v23 上增量 v24（323 目标，上传 5 文件跳过 48 基线，线上哈希一致）；console/3.11.0 原子发布；生产升级备份 `~/dev/backups/acumen3-pre-3.11.0-20261225-023804`；3.11.0 首次索引 156 秒完成但高频词慢（见 3.11.1 修复）。

## 3.10.0（2026-12-25）共享群聊记忆 2.0：自动视觉标签、群友头像与视觉预算

- 交付：宿主 3.10.0（共享表情 Sticker 增 digest/label_auto/vision_at；旧索引补算摘要；`sticker_stage` 与 `sticker_auto_label` 服务；人工改名锁定、自动标签条件更新）；oai 1.7.0（`sticker save` 无 note 自动视觉补标签、`social_vision` 单张/pending、`social_enrich` 后台任务与 300s `oai_social_sweep` 定时补给、视觉缓存 `data/oai/social/vision.json` 按内容摘要 168h、每日额度 `usage.json` 40 次北京零点重置、`vision_enabled/vision_daily_limit/vision_ttl_hours/vision_model` 配置、跨 worker 文件锁 `locks/vision.lock` 单飞）；ambient 1.5.0（收藏/迁移自动视觉标签、群友头像后台描述与 12h 刷新、`members_enabled/member_limit/member_refresh_hours` 配置、提示注入「群友头像」、面板 members、图片 URL 缓存 1h + 仅附 10 分钟内图片、工具预算落盘修复与额度用尽关闭工具收尾）；控制台资源 3.10.0（表情墙「自动补标签」按钮真实点击 + 详情标签来源 chip + ambient 记录页群友头像）；proto/sdk 3.7.0 未变，其余 26 个插件复用 3.9.0 已验证包。
- 关键修复与设计：发现 ambient 工具循环在「调了工具但本轮没开口/被取消/模型报错」时不落盘 tool_actions 计数，导致 tool_action_budget 形同虚设，已改为调用后立刻持久化并在额度耗尽后下一轮关闭 tools 让模型正常收尾；发现多个群 sweep tick 并发会重复触发 `social_enrich` 且宿主 op_key 检查非事务，改为视觉调用统一跨进程文件锁（重读共享库/摘要缓存后再决定是否调用模型，15 秒排队、120 秒陈旧清理）+ job op_key 合并，连续 3 次复跑 social_memory 验证稳定；图片重复下载与多轮重复视觉上下文按 URL 缓存和 10 分钟窗口收敛。
- 验收：cargo test --locked --workspace 37 目标 121 passed / 9 ignored / 0 失败；tests/social_memory.py 57/57（含真实 Chromium 14 项与定时兜底/预算/人工锁定）；tests/ambient.py 新增 7 项；tests/config_truth.py 17/17；scripts/run_suite.py --jobs 3 32/32（339.15s，CPU 982.1s）；样张 docs/screenshots/social-*.png；离线整包 ACUMEN_SANDBOX_BASE 隔离安装 3.10.0/28 包/doctor ok/config validate ok 且真实 ~/.shortcuts 未改动。
- 发布与生产：GitHub Release v3.10.0（host gz、offline tar、repo tar、SDK 3.7.0 tar、notes、SHA256SUMS、install.sh）；TUF 在线上 v22 基线上增量 v23（321 目标，拉回 metadata 基线 46 文件，上传 5 文件＝oai 1.7.0/ambient 1.5.0 两个新包 + 23.targets/23.snapshot/timestamp，跳过 46 相同基线，线上哈希一致）；console/3.10.0 原子发布并保留旧版本。生产 ~/dev/acumen3 备份 ~/dev/backups/acumen3-pre-3.10.0-20261225-013809 后停服替换宿主 3.10.0 + 安装 oai 1.7.0/ambient 1.5.0 + 控制台 3.10.0 并启动：28 包/20 启用、doctor/config validate 通过、双 Satori online+events_live、worker_errors=[]、回执 failed 16/dismissed 9/unresolved 0/升级后新增 failed 0、update check 读 v23（28 项/历史 321 无更新）；新配置 7 个键自动写入默认值（其余配置值不变）；启动后插件日志仅见一条真实群防撤回读取已删除消息的 service 404（非插件错误，worker_errors=[]），共享表情 API 200/未鉴权 401、ambient/oai 面板 200（members_enabled=true/member_limit=4）。证据 docs/release-3.10.0.json、docs/production-3.10.0.json。
- 生产观察与边界：升级前实测生产 ambient 1 个群 40 条近期消息、tool_actions_count=0、共享表情库与 oai 社交缓存目录均不存在（真实启用群流量以纯文本为主，未出现图片/表情，也没有工具调用），因此自动视觉标签/群友头像/视觉额度只在隔离端到端与真实 Chromium 验收中验证，未在真实群主动发写动作触发；下一步观察真实群有图/工具流量时的标签质量与视觉成本，再考虑是否把视觉标签扩展为 tags/搜索结果与更多视觉模型路由。

## 3.9.0（2026-12-25）共享群聊记忆：表情库与头像视觉描述

- 交付：宿主 3.9.0（共享表情库 data/social/stickers + 索引/去重/裁剪/透明 PNG 缩略图 + 插件服务 sticker_list/import/export/update/delete + 控制台 /api/social/stickers API + send_file sticker 子类型）；控制台资源 3.9.0（共享表情墙）；oai 1.6.0（sticker 工具 list/send/save/note、satori_action sticker 部件、满档群聊共享库提示、social_avatar 服务与 6h 头像缓存/失败退避、房间头像注入）；ambient 1.4.0（收藏/贴图接入共享库、话题排序 12 候选与 #编号/关键词贴图、旧本地表情后台迁移、头像描述注入与 1h/6h 重试策略）。proto/sdk 3.7.0 未变，其余 26 个插件保持原版本。
- 验收：cargo test --locked --workspace 119 passed / 9 ignored（0 失败）；tests/social_memory.py 45/45（含真实 Chromium 12 项，表情墙/搜索/详情改名/上传/删除确认/深浅色与桌面样张 docs/screenshots/social-*.png）；scripts/run_suite.py --jobs 3 32/32（341.73s，CPU 1005.78s）；tests/v1_restore.py 65/65；docs/SOCIAL_MEMORY.md、docs/social-memory-results.json。
- 设计要点：缩略图保留透明通道（PNG）避免透明表情包黑底；重复图自动收藏不覆盖已有标签、显式 note 可改名；头像描述缓存按账号内容摘要，ambient 与 oai 共用一份；视觉失败不记为服务错误、1 小时/10 分钟退避，不刷 warn。
- 发布与生产：GitHub Release v3.9.0（Android host gz、offline tar、repo tar、SDK 3.7.0 tar、SHA256SUMS、install.sh）；TUF 在线上 v21 基线上增量 v22（319 目标，拉回 44 个 metadata 基线文件，上传 5 文件＝oai 1.6.0/ambient 1.4.0 两个新包 + 22.targets/22.snapshot/timestamp，跳过 44 相同基线文件，线上哈希与本地一致）；console/3.9.0 原子发布并保留旧版；其余 26 个插件复用 3.8.0 已验证包（未重发）。生产 ~/dev/acumen3 备份 ~/dev/backups/acumen3-pre-3.9.0-20261225-005242 后停服替换宿主 3.9.0（sha256 17c5f84d…）+ 控制台 3.9.0 + oai 1.6.0/ambient 1.4.0 并启动：28 包/20 功能启用、config 与备份一致、doctor/config validate 通过、双 Satori online+events_live、worker_errors=[]、启动后插件与宿主 0 warn/error、update check 读 v22（28 项/历史 319）、共享表情库 API 200（读，未鉴权 401）、ambient/oai 面板 200、回执 unresolved=0 且升级后新增失败 0（历史 failed 16/dismissed 9）、快捷方式 10 个与 Termux:Boot 均指向生产；离线整包经 ACUMEN_SANDBOX_BASE 隔离安装验证 3.9.0/28 包/doctor ok 且真实快捷方式未改动。证据 docs/release-3.9.0.json、docs/production-3.9.0.json。


## 3.8.0（2026-12-24）V1 功能降级全量补齐

- 交付：宿主 3.8.0（satori_api/command_proxy/plugin_admin、stats_query 多指标与禁言榜/消息派生列后台回填、禁言事件入库、request 事件映射、matcher 到期回调）、proto/sdk 3.7.0；oai 1.5.0（完整智能体工具链、提醒与定时任务、号主手记、委派、上下文压缩、群身份与熟人记忆）、ambient 1.3.0（多模态看图、说话样本/防复读/见闻/引用概率、工具与动作预算、答疑与新人、自适应/突发/抬价/预算）、stats 1.2.0（自然语言多指标排行与走势、禁言榜）、welcome 1.2.0（入群申请审批、验证多机会/超时动作、留档分页/清除/复核批量移出）、group_title 1.1.0（真实群头衔写入/清除与显示开关）、lurker 1.1.0（名单长图、长批后台移出与暂停/继续/取消/续跑）、keyword_guard 1.1.0（规则本、改动作时长、模式/全含、停用启用、删除恢复、试跑、全局规则）。详见 docs/V1_RESTORE.md、CHANGELOG.md。
- 验收：cargo test --locked --workspace 通过；tests/v1_restore.py 65/65；scripts/run_suite.py --jobs 3 31/31；配置真实性/统计历史/安装/插件/控制台回归全部更新并通过。证据 docs/v1-restore-results.json、docs/test-suite-results.json。
- 发布与生产：GitHub Release v3.8.0（host gz、offline tar、repo tar、SDK 3.7.0 tar、SHA256SUMS、install.sh）；TUF 在 v20 基线上增量 v21（317 目标，上传 10 文件、跳过 42 相同基线文件，线上 timestamp/targets/snapshot 哈希一致）；console/3.8.0 原子发布。生产 ~/dev/acumen3 备份 ~/dev/backups/acumen3-pre-3.8.0-20261224-232708 后停服升级：宿主 3.8.0（PID 23784）、28 包/20 启用、7 个插件新版本，doctor/config validate 通过，双 Satori online+events_live，worker_errors=[]，启动后插件日志 0 warn/error，stats 历史回填 done、新表/派生列就位；证据 docs/release-3.8.0.json、docs/production-3.8.0.json。

## 3.7.1（2026-12-24，仅 gles 1.0.6）

- 交付：GLES 推送卡片视觉与可读性升级——架位格长料号取末七位短码（全码留明细/title）、非 ASCII 省略号兜底、末尾空排折叠；漆色名改实色色块+高对比墨字并调整冰岛灰/科技灰/瓦当绿等色板，格底中性、深浅主题一致；明细/统计漆色胶囊统一实色，杠P/试装与方向徽标统一；订单列宽/行高/首行基线对齐，统计事实并卡、构成百分比、去掉重复供应商胶囊/组头徽标/行级待出库药丸，页脚去孤立分隔点。
- 验收：cargo test --locked --workspace 全过；cargo test -p acumen-gles --locked 56 通过（5 个样张生成 ignored）；新增 tests/gles_cards.py + scripts/ui_gles_cards.mjs 真实 Chromium 14/14 页（16/13 列密架、混放长料号、统计速查、订单、全色矩阵，深浅主题）边界/换行/对比度/行对齐全过，样张 docs/screenshots/gles-*.png、docs/gles-card-results.json；scripts/run_suite.py --jobs 3 30/30（331.75s）；tests/gles.py 127/127。
- 发布与生产：包 gles-1.0.6-e1-android-aarch64-termux.apkg（sha256 47e7a19e…，5,959,433 B）；TUF v20（310 目标，增量上传 4 文件、跳过 40 相同基线，线上哈希一致）；GitHub Release v3.7.1（apkg + SHA256SUMS-3.7.1.txt + notes.md）；生产备份 ~/dev/backups/acumen3-pre-gles-1.0.6-20261224-215319 后热安装，宿主 PID 17128 与其它 worker 不变、gles worker 1.0.5→1.0.6（pid 8808，reload），doctor/config validate/update check v20 通过，双连接 online+events_live，worker_errors=[]，回执 failed 1/dismissed 9/unresolved 0，启动后日志 0 warn/error，纸单 827 文件/825 PDF（打印包 41）全合法。证据 docs/release-3.7.1.json、docs/production-3.7.1.json。

当前基线（2026-12-24）：线上 3.7.1（仅插件 gles 1.0.6；宿主/控制台仍 3.7.0）—— 宿主 3.7.0、签名控制台资源 3.7.0、proto/sdk 3.6.0，28 个插件（全部 epoch 1 / protocol 2..2）：ai_news 1.2.0、ambient 1.2.0、anti_recall 1.1.0、autoreply 1.1.1、gles 1.0.6、help 1.1.1、keyword_guard 1.0.1、live_remind 1.0.1、lurker 1.0.1、oai 1.4.0、song 1.1.1、stats 1.1.0、video_parse 1.1.1、webshot 1.1.2、welcome 1.1.0，以及仅文案清理而补丁升版的 channel_info/echo/essence/gif/group_title/image_split/markdown/media/qr_scan/recall/repeater/sticker/wordcloud 1.0.1；TUF targets/snapshot/timestamp v20（3.7.1 增量上传 4 文件、跳过 40 相同基线；3.7.0 基线 v19），控制台发布 `/console/3.7.0/`。生产 `~/dev/acumen3`：28 个插件 20 个启用，双 Satori online+events_live，`config validate` 与 `doctor` 通过，`worker_errors=[]`，回执 failed=1/dismissed=9/unresolved=0，生产只读 UI audit 42/42 全过；防撤回 1.1.0 启用，去处已规范为 `red:private:3373167460`。历史承接：`data/legacy/bot.db`（3,006,997 行、1.6GB）经 `history import --archive-after` 全量导入并归档到 `backups/history-archive/bot.db`；`history verify` 两账号行数一致、overlap 0、`private_group_mismatches=0`，`daily_stats` 169,843 行合计 3,032,589。3.7.0 完成：① P0 私聊投递与回执契约（QQ `private:<uin>` 与微信裸 `wxid_`/`gh_`、`@chatroom`，统一 Host Target/线网/回执校验，mock 拒绝私聊落群）与防撤回 1.1.0 全量恢复（媒体/合并转发/引用/保留期/本人与管理员撤回/多目标/2 秒聚批/管理员默认号主私聊）；② ai_news 1.2.0 全场景石墨 M3E 卡片图（定时/手动/日报周报月报/热点榜/模型价格榜/额度重置）、出图成功不补长文、失败要点回退与配置全接线；③ 控制台 WebUI Pro 重写并两轮盲审精修（帮助速读中心/全中文专属配置控件/目标选择器跨 tab 多选/未保存三选拦截含保存并关闭/单字段重置与撤销/吸底保存栏/迁移向导/专用工作台不进通用表单/石墨素雅主题与单层焦点），`tests/console_pro.py` 69/69，Chromium `ui.audit_all` 42/42，全量回归 `scripts/run_suite.py --jobs 3` 29/29（319s）；④ 干净 V3 清理（移除 v2 资源/旧迁移脚本副本/`acumen2` 命名与旧二进制，`migration*` 重命名，冻结密码学域常量与历史发布证据 JSON 原样保留）；⑤ 一键全新安装/升级 `install.sh`（验签、镜像回退、失败自动回滚、runit/root 守护/桌面快捷方式、只读 Satori 配对）与 `acumen migrate --auto` + Web 迁移向导闭环；⑥ 真实生产通过 `install.sh --offline-tar` 完成 3.6.0→3.7.0 平滑升级（过程中发现并修正 `help` 同版本重建冲突升为 1.1.1、旧配置遗留 `welcome.phrases` 对象归一为 `[]`），备份保留在 `~/dev/backups/acumen3-pre-3.7.0-*`。

仍缺/未完成（如实记录）：用户 2026-12-24 明确将 16KiB 设备、唤醒与重启测试移出范围，不再执行；apilio 已充值 5 港币，剩余预算优先保住 Midjourney 验证，音乐/视频按用户指示不迫切、暂未重新验证成品（Suno 提交扣 0.50 后轮询 401、便宜视频模型路径不支持；gpt-image-2 真实出图成功）；ambient 表情库/扫群/群管未在真实群触发；GLES 独立打印 App 人工物理触控未做；盲审指出的 ai_news 608 宽小字与六类种子配色、迁移预检细节等作为后续视觉优化项记录，未改动既有 114 项卡片测试契约。

---

以下为 3.0 阶段进展记录（历史基线）：
---

以下为 3.0 阶段进展记录（历史基线）：

更新时间：2026-12-23。基线：acumen 2.1.1（2ee2263）与生产 ~/dev/acumen2；本轮工作区 ~/dev/araea/acumen（master，向 3.0.0 推进）。

## 总体进度：约 84%（核心架构/SDK/协议/界面/迁移/发布与生产切换已完成；剩余主要是 1.x 遗留高级业务能力补齐与桌面按需编译）

| 范围 | 验收条件 | 进度 | 证据 |
| --- | --- | --- | --- |
| 同群不阻塞与可恢复任务模型 | 慢模型 3s 期间同群 !echo 中位 <30ms；AI 最终正确回复；打断/追加/取消；强杀恢复；换代丢弃过期结果 | 完成 | tests/jobs.py、docs/slow-model-results.json |
| 路由与观察队列 | 保留 75 项路由回归；observe 饱和/超时/顺序不变；flush 有界不再阻塞主链 | 完成（回归通过；flush 默认 1500ms 可配） | tests/routing.py 75/75、dispatch.observe_flush_timeout_total |
| 协议规范与跨语言 | 独立于 Rust 的协议文档/机器契约/样例；Go+Python 参考插件；异常输入与兼容保护 | 完成 | docs/PROTOCOL.md、protocol.schema.json、protocol-samples/*、tests/protocol.py、protocol-results.json |
| Rust SDK 与开发体验 | scaffold 一条命令；独立项目构建；dev --dir 热更；SDK 可独立引用 | 完成 | docs/SDK.md、tests/sdk_dev.py；独立 hello 冷构建 9.4s（Termux） |
| 控制台 M3E | 五页（安装/可获取/更新/任务/恢复）+ 弹层；加载/空态/断网/失败/大字/深色/减少动效；44px 触控 | 完成首轮+复检 | res/console、ui_audit.mjs 22/22、docs/screenshots |
| 可观测与回放 | dispatch/jobs/trace；离线路由 replay + 升级 diff；日志/任务留存上限；不记密钥正文 | 完成 | /api/trace、acumen replay、tests/replay.py、jobs 14 天/5000 条留存 |
| 跨平台与发布 | Android Termux 必保；桌面平台按需本机编译；平台声明/签名包/TUF 平台筛选 | 完成（Termux 实机验收；GitHub Actions CI 已移除，桌面不随版保证） | scripts/build_matrix.py、tests/update.py、release-meta.json、docs/PROGRESS.md |
| 规模与性能 | 100/300/500 启用、1000 安装；固定命中 p95 增量 ≤max(10%,2ms)；无关零调用/唤醒 | 进行中（复用 bench_scale，新增 --probes 1000/installed；待跑正式数据） | docs/PERFORMANCE.md、docs/PERFORMANCE.md |
| 功能补齐 | oai 搜索/工具/卡片/语音视觉/生成/面板；ambient 世界/群管/面板；video_parse/song/autoreply/gles 缺口 | 部分（oai 房间对话已改后台任务，支持打断/追加/取消/恢复；其余高级业务仍缺） | 早期 2.x 缺口清单（其中多数已在 3.1–3.3 补齐；仍缺项见本文件末尾） |
| 2.x→3.0 迁移 | 预览/备份/幂等/校验/回退、源保护、写入后回退保护 | 完成（合成测试 + 生产副本演练 + 生产迁移 2.25s） | tests/migrate.py、migrate-results.json、生产 state/migration2.json |
| 发布与生产切换 | v3 Release、TUF v3 独立渠道、~/dev/acumen3 + runit acumen3、隔离演练后切换、保留回退 | 完成 | GitHub Release v3.0.0、阿里云 acumen-v3 TUF/console、runit acumen3 在线 |

## 已完成细节

### 一、可恢复任务模型（宿主持久化）
- SQLite `jobs` 表：kind/payload/status/priority/attempts/max_attempts/deadline_at/next_run_at/lease_until + 操作者/账号/目标/调用链/授权范围/触发消息/包版本/去重键；索引 (status,next_run_at,priority)、(feature,status)、(feature,op_key,status) 与 (feature,dedupe_key) 唯一活动幂等键。
- 插件 API：`job_submit`（立即返回；`op_key` 活动去重或 `replace` 取消旧任务；`dedupe_key` 跨重启幂等；每功能排队上限默认 256 超限返回可重试 overloaded）、`job_get/job_update/job_cancel/job_cancel_op`。
- 调度器：全局并发默认 32、每功能默认 8；按 priority 降序、创建时间先来先服务原子 claim；租约恢复：宿主重启把 running 重新排队（attempts<max 且未过期），否则 failed；指数退避重试；取消即时生效（取消 DB 状态 + 任务令牌失效 + Cancel 帧 + 中止任务授权下 HTTP）。
- 授权复核：每次宿主调用校验任务仍 running、未取消、未过期、worker 代次存活、目标在原始范围；插件换代/禁用/卸载立即过期本功能在途与排队任务（`expired/cancelled`，迟到结果拒绝）。
- 副作用至多一次：发送按 `包|账号|目标|op_id` 幂等；未知回执进入既有 receipts 对账。
- oai 房间对话改造：`on_event` 只做解析/历史快照并提交 chat job；`handle_job` 调用模型并以 `op_id=job:<id>` 发送；`<房间>!` 取消当前回复并回滚未答用户消息；新消息 replace 打断并把前一条未答消息追加进上下文；`<房间>~` 重生同样取消旧任务；模型错误按尝试次数决定重试或最终提示；历史以 job id 去重。
- 观测：/api/state.dispatch 增加 jobs_submitted/done/failed/cancelled/expired/retried 与 job_ms；/api/jobs 列表/摘要；控制台新增「任务」页与取消/重试操作；/api/trace?event_id= 聚合 flow、关联 jobs 与回执。

### 二、协议与跨语言
- docs/PROTOCOL.md（分帧/握手/capabilities/请求方法/宿主服务/取消超时错误/后台任务语义/包签名兼容/平台）+ protocol.schema.json + 12 份样本帧。
- sdk/reference/python/pyref.py 与 sdk/reference/go/main.go：无 Rust 依赖，完整实现帧协议；支持 echo、slow 后台任务、双向 service_call（pyref↔goref）、权限拒绝、跨目标拒绝、幂等 dupjob、队列背压 flood、crash 崩溃恢复、热替换版本读取环境变量。
- tests/protocol.py 31 项：Go 编译、Python 语法、schema/samples、跨语言收发与任务、双向服务、拒绝、幂等、取消、崩溃、热替换、坏版本/超限帧/坏 JSON、清单协议越界、flood 背压与指标。
- 兼容策略：维持 protocol 1；v3 仅新增可选 Ready.capabilities 与 job 方法，旧宿主忽略新字段，旧插件仍可运行；包签名 v1 投影不变；不兼容变更需新协议版本与新渠道。

### 三、SDK 与开发闭环
- crates/proto、crates/sdk 改为独立 3.0.0 + 显式依赖，可独立引用/发版。
- acumen new-plugin <name> [--dir] 生成独立工程（manifest、Cargo.toml、src/main.rs、README），`acumen dev <名称> --dir <目录>` 支持任意外部项目。
- 独立 hello 项目冷构建 9.41s（Termux aarch64 debug）；dev 保存热更实测见 tests/sdk_dev.py 与 PERFORMANCE。

### 四、控制台（M3 Expressive）
- 全新 tokens.css/app.css：M3 Expressive baseline 色板、形状/动效/字阶变量、深浅色、对比度与减少动效；Stagger/spring 过渡、可打断底部弹层/桌面居中弹层。
- 五页：已安装（运行概览 + 插件卡片）、可获取、更新（hero 卡）、任务（摘要/筛选/取消/重试/载荷摘要不展开正文）、恢复（调度指标 p95/丢弃/让路、故障退避、回执对账、定时任务、脱敏日志、迁移命令）。
- 加载骨架、空态、断网/失败提示（在线恢复）、搜索过滤、44px 触控、焦点陷阱、Esc/下滑关闭、连接状态指示灯；CDP 审计 22/22；已截图目检 4 画面。
- 修复：oai jobs 状态/结果展示；修复已安装徽标常规色。

### 五、观测、回放与留存
- acumen replay --events <JSON/JSONL> --root <实例> [--compare <另一实例>] [--out <文件>]：纯离线构建路由索引，输出候选/命令决策；--compare 输出升级前后差异；不输出消息正文/命令参数，禁用网络与副作用。
- jobs 留存清理：终态任务 14 天（ACUMEN2_JOB_RETENTION_DAYS）与最多 5000 条；日志 2MB 轮转；flows 内存 64 条/指标 ring 2048。

### 六、迁移（1.x 与 2.x → 3.0）
- migrate 自动识别 2.x 源（存在 state/packages.json 或 data/acumen2.db）：plan 记录配置/包摘要、数据目录摘要、SQLite 各表条数、legacy message_records 条数、空间估算与运行进程冲突；apply 校验源未变化、拒绝运行中源（--stop-old 可 sv down acumen2）、备份目标现有内容、复制配置(0600)/packages/resources/trust/state(packages,catalog,tuf)/data（legacy/bot.db* 同文件系统硬链接直读快照，否则复制）、以 v3 schema 打开目标库、逐项校验配置/包入口摘要/各表条数/integrity_check/legacy 条数/数据目录文件数；state/migration2.json 幂等；verify 允许迁移后增长并验证源仍完整；rollback 拒绝覆盖迁移后新数据（--force 先暂存 post-rollback2-* 再恢复 pre-migration2-*）。
- tests/migrate.py 15 项全部通过。

## 待完成 / 风险
- 高级业务缺口（2026-12-23 记录，后续已按 3.1–3.3 逐项推进）：oai 搜索/工具沙箱/卡片图/语音视觉/媒体生成/MJ/收件箱/面板；ambient 世界模拟/复盘/群管/语音图/高峰/扫群/面板；video_parse 原生 API 与出网闸；song 登录与音源；autoreply 合并转发气泡；gles 打印 App 状态联动。
- 跨平台：本机仅 Android Termux aarch64 实机；Linux amd64/arm64、Windows amd64、macOS arm64 依赖 GitHub Actions 构建，尚未取得本机以外运行验收证据。
- 1000 安装与 100/300/500/1000 启用正式规模数据、release 宿主慢模型数据待跑；生产 v3 切换、TUF v3 渠道与 GitHub Release 待发布后更新。
- 真实 16 KiB 页设备、息屏功耗、真实 QQ/微信高并发风控仍受环境限制。


## 七、v3.0.0 发布、生产切换与回退（2026-12-23 完成）

- GitHub：master e95e277 已推送；Release https://github.com/araea/acumen/releases/tag/v3.0.0 资产：acumen2-3.0.0-termux-aarch64.gz、acumen-v3-3.0.0-offline.tar.gz（宿主+28 包+控制台资源+文档+CHANGELOG+SHA256SUMS）、acumen-v3-3.0.0-repo.tar.gz（28 不可变 targets + TUF 元数据）、acumen-sdk-3.0.0.tar.gz（独立协议/SDK/参考插件源码+文档）、notes.md、SHA256SUMS-3.0.0.txt。
- TUF v3 独立渠道：阿里云 /var/www/bot-updates/acumen-v3（Caddy 新增隔离静态路由 @acumenV3，未改 acumen-v1/acumen-v2；旧渠道与根目录保持原样）；timestamp version=2、2.targets.json 28 个不可变 *-3.0.0-android-aarch64-termux.apkg；console/3.0.0 已上线；线上隔离实例 update check/apply 已验证新装 echo 3.0.0 成功；2.1.1 旧宿主尝试 3.0 包被清单协议 2..2 拒绝并保留旧版（tests/update.py 同时覆盖同仓多平台包过滤与错平台拒绝）。
- 生产副本演练：从运行中的 ~/dev/acumen2 生成 SQLite 备份一致的副本与 ~/dev/acumen3-rehearsal，执行 plan/apply/verify（28 包、legacy 2,992,591+14,406=3,006,997、integrity ok、28→28 安装 3.0.0、20 启用功能）；用 mock Satori 启动 v3 宿主验证连接/命令回显/legacy 查询/无 worker 错误后清理。
- 生产切换：sv down acumen2 + down 标记并确认无进程；migrate --from ~/dev/acumen2 --plan/--apply --root ~/dev/acumen3 耗时 2.25s，verify 全过；安装 28 个 3.0.0 包与 console 3.0.0 资源，更新源切到 https://120.26.241.127/bot-updates/acumen-v3；新建 runit 服务 acumen3（ACUMEN_HOME=~/dev/acumen3，exec release acumen serve --root ~/dev/acumen3）。
- 上线后实测：两条 Satori 连接 wechat:wxid_8zxjsghrk8vz41、red:3373167460 均 online=true/events_live=true；28 包版本全部 3.0.0、20 启用功能；worker_errors=[]；真实事件持续增长（27→30 /5s，期间消息库 2130 条、回执 56）；legacy 只读查询返回 3,006,997 条（red 2,992,591 / wx 14,406）；doctor ok；console 资源版本 3.0.0（6 文件）；旧 ~/dev/acumen2 目录与 1.6GB 数据未修改。
- 回退：sv down acumen3 并确认无 acumen3 进程；rm -f /data/data/com.termux/files/usr/var/service/acumen2/down && sv up acumen2 即回到 2.1.1（数据保留原根）；旧 1.x 回退仍是 /data/data/com.termux/files/usr/bin/acumen start（先停 acumen3/acumen2）。v3 根内 acumen migrate --rollback [--force] --root ~/dev/acumen3 亦可用（写入新数据后需 --force，先暂存）。

## 八、3.1.0：批量安装、联网工具、ambient 节律、B 站原生与跨平台产线（2026-12-23）

- 宿主与性能：`install --batch <目录|清单>` 一次加载/一次落盘，紧凑 packages.json，缓存 Android API/页大小探测，ring SHA-256，批量延迟 sync；1000 包（2.3 GiB）**325.9s → 5.645s（57.7×）**，证据 `docs/install-results.json`、`docs/PERFORMANCE.md §5`。`tests/faults.py` 14 项覆盖批量/幂等/损坏包/截断/错魔数/不可信签名/更新中断与恢复。
- 迁移 verify 修复：允许迁移后 plugins 数据增长与新增安装包并报告 data_growth（legacy 严格一致），生产 verify 恢复 ok；`tests/migrate.py` 19 项。
- 宿主下载：`http_download` 最多 6 跳重定向，每跳重建 URL 校验（SSRF 防护保持）；上游 B 站 CDN 302 可下载。
- oai：web/full 档接入 `web_search`/`web_fetch` 工具循环（6 步上限、轮内调用上限、分页缓存、工具失败回给模型、400/tool 网关自动退回无工具）；后端链 DeepSeek 官方 tools/search+fetch、Tavily、Serper、Brave、Searxng、Bing、DuckDuckGo；`tests/tools.py` 9 项通过。
- ambient：高峰时段（北京时间窗口/星期/节假日/跨零点）normal/swap/sleep/pause；swap 只换 deepseek 计费模型且可选 swap_reply；sleep 遵守 doze 间隔与小时发言上限、点名可唤醒；世界/心情持久化（精力/心情/天气/档案/发言数）注入提示并按搭话调心情；`tests/ambient.py` 4 项 + 3 个单测通过。
- video_parse：B 站 view/playurl DASH 原生取片（BV/AV、分 P、按质量/体积/时长选流、H.264 优先、宿主重定向下载、FFmpeg faststart 合流、失败回退 yt-dlp）；`tests/video_native.py` 6 项 + 单测通过。真实 B 站接口在实测时返回 HTTP 412 风控，按预期回退 yt-dlp，未宣称真实外部成功。
- 跨平台 CI：临时密钥嵌入信任根完成验证打包；release-only 矩阵构建/测试；上传内嵌生产信任根的宿主与全部插件二进制（供本地官方密钥重签，私钥不进 CI）；每平台对 28 包做 init + batch install + doctor + list 烟测；协议任务新增 tools/faults/ambient/migrate/video_native 并安装 ffmpeg；macOS 修正 statvfs 类型后四目标编译/测试全部通过（GitHub Actions run 51319590164 attempt 2，5/5 jobs），平台明细与产物哈希见 docs/release-3.1.0.json。
- 生产与分发：3.1.0 宿主（最终二进制含 Windows --file 修复）与 oai/ambient/video_parse 3.1.0 包、console 3.1.0 已部署到 ~/dev/acumen3（runit acumen3）；线上 acumen-v3 TUF 已合并 4 平台 143 targets（timestamp/targets v3），console/3.1.0 已发布；在线隔离实例 update check/apply --id oai 成功装到 3.1.0 并按平台跳过其余 4 个平台包，先在生产副本演练 batch 安装/doctor/verify 全过；上线后 28 包、doctor ok、migrate verify ok、legacy 3,006,997 条、双 Satori online/events_live、worker_errors=[]、消息持续增长。回退：`sv down acumen3` 后改回 3.0.0 包/宿主或按既有 2.1.1/1.x 回退流程。
- 仍缺：oai 终端/文件/群聊工具沙箱、M3E 卡片图、语音视觉、媒体生成/MJ/收件箱/提醒/面板；ambient 群管动作、复盘学习、定时扫群/面板、语音图片理解（回复仍在事件内同步调用模型）；video_parse 抖音/快手原生解析与真实风控登录；song 登录与更多音源；autoreply 合并转发电商气泡；gles 打印 App 本机状态联动；webshot 行盒缝隙逐行避让；真实 16KiB 页设备/息屏长时功耗/10 万级迁移/非 Android 实机运行仍未验证。

## 九、3.2.0：GLES 按 1.x 全量恢复与宿主能力补齐（2026-12-23）

- 目标：把 1.x 版 GLES（13.8k 行）全部业务迁移到 v3 插件模型；不保留降级/占位，宿主缺能力就补宿主（协议权限/服务/测试/文档）。
- 业务：配置全量兼容（`period_report_enabled/period_times/report_gap_minutes/print_pack_delay/phone_notifications/push_format/report_format/summary_theme/summary_scale` 等全部生效）；订阅组/成员 `print_pack` 覆盖与筛选；新单与统计卡片图（真实 Chromium JPEG，失败回退文字不重复）；新单手机通知与待齐通知；交班/周期报告（北京时间有效槽、30 分钟补发、槽键幂等、间隔）；纸单下载校验原子写盘、品牌索引 v2、配送单 A4、失败退避与重启恢复；打印包自动/手动全链路（归拢防抖、速查、份数、复用、旧包回收、推送开关、单份直发、App 打印状态联动补打）；清理（仅已打印过期、pin/未打印/manual 保留、0 不清理）；认领码/找接收人/状态/帮助。
- 后台任务化：`schedule.tick → tick job → drain job/command job`；所有发送带稳定 op_id；明确失败重试、不明确回执不重发；慢 PDF 下载期间同群指令 <1s（实测见 gles-results.json）。
- 宿主 3.2.0：`satori_logins`、`directory_query`（`satori_read`）、显式 `login_id` 发送、`strict_http_failure`、失败回执行复用重试、调度绑定登录/微信回退、整页 JPEG/scale4/像素预算、`http_download` POST、全角/@ 命令解析、`on_config_changed`、资源面板 GET 数据。
- 面板：`res/gles.html` M3E 资源页（设置/订阅/认领/找接收人/预览/试发/健康/轮询），配置写入走 console 通道并审计；深浅色截图 `docs/screenshots/gles-panel-{light,dark}.png`。
- 验收：`tests/gles.py` 119/119（`docs/gles-results.json`）、`cargo test -p acumen-gles` 49（含 2 ignored 手工出图）、全工作区测试、`v3_features` 57/57、`v3_plugins` 247/247；生产副本升级演练 28/28（`docs/gles-rehearsal.json`：gles 3.0.0→3.2.0 后双连接 live、无 worker 错误、面板/资源页可用、空轮询成功、纸单目录 715 纸单+32 包与索引/打印状态 SHA-256 全部不变、状态文件一致）。
- 生产（`docs/production-3.2.0.json`，最终核验 34/34）：备份于 `~/dev/backups/acumen3-pre-3.2.0-20261223-211717`；停服务安装 gles 3.2.0 + console 3.2.0 后重启，宿主/插件 3.2.0、doctor ok、worker_errors=[]、双连接 online+events_live、面板与资源页正常；真实轮询 12 job done、17 条 gles 回执 sent、0 条升级后失败、无插件 warn；真实新单落盘 715→724 纸单 / 747→756 文件，打印状态 SHA-256 不变；旧 3.0.0 的 7 条 failed 回执留在历史。发布：CI run 51341123522 attempt 2 5/5 全过；TUF v4 发布 148 targets（Android 32/Linux 58/macOS 29/Windows 29；5 个 gles-3.2.0 新目标 + 108 个非 Android 目标重编替换），console/3.2.0 上线，线上 metadata/新目标字节一致；GitHub Release v3.2.0 上传 5 宿主 gz、离线/仓库/SDK tar、notes.md、SHA256SUMS-3.2.0.txt（`docs/release-3.2.0.json`）。在线 TUF 实测：演练副本回滚 gles 3.0.0 并清迁移遗留 v2 更新缓存后 update check 取到 v4、apply --accept-major 装回 3.2.0；生产旧 v2 缓存（version 7）移至备份目录 state-tuf-v2-cache，CLI/控制台 update check 返回 v4。

## 十、3.3.0：video_parse 全量恢复、统一配置/备份、M3E 控制台补全与 Termux 常驻（2026-12-24）

- 视频解析：共享 `video-links`；B 站原生/PGC/分 P/durl+DASH/镜像/FFmpeg 合流/匿名指纹/Cookie/风控归因；抖音/快手原生；yt-dlp 出网闸与沙箱；卡片隐藏链接与 webshot claims 交接；后台 job；配置 v1 兼容（80MB/allow_fake_ip_dns）。验收 `tests/video.py` 40/40、`video_native.py` 6/6、`plugins.py` 247/247、单测 17 项；说明 `docs/VIDEO_PARSE.md`。
- 配置与备份：proto 深度脱敏；插件配置递归占位保留/未知键/全键写回/备份/审计；`configapi` 历史备份/diff/恢复/设置热加载与 Satori 重连；CLI `acumen config`；日志/审计筛选与口令脱敏；迁移状态/核验/清缓存/手动备份 API。8 个插件 schema 补齐 1.x 全量键（151 项，高级折叠）。
- 控制台（M3E）：导航抽屉 + 配置中心 + 设置四分区 + 实时日志 + 审计 + 迁移核验 + 配置备份（差异/恢复）+ 插件配置高级/未知键/撤销/默认/secret 清除。验收 `tests/console.py` 52/52（含 CDP `ui_audit` 34/34、交互 e2e 11/11、深浅截图 8 张），说明 `docs/CONSOLE.md`。
- Termux：`$PREFIX/bin/acumen` + 12 别名；9 个快捷指令；root 守护 `/data/adb/service.d/acumen.sh`（runit/Termux 拉起、唤醒锁、省电白名单、down/强停尊重）；启动提示与无口令输出；`.bashrc` 更新。验收 `tests/cli.py` 44/44（含 runit 强杀自愈）；root 守护实测在岗（runit/唤醒锁/白名单）。
- 回归：cargo test --locked --workspace；v3_features 57、v3_plugins 247、v3_routing 75、v3_e2e 58、v3_gles 122（当前计数）、v3_jobs/protocol/tools/faults/ambient/migrate/replay/update/sdk_dev 全过。
- 未完成/后续：OAI 模型拉取/ping 面板、ambient 文件编辑/记录副页、部分 v1 记录页、Web 启停（保持常驻用 CLI/守护）、SSE 日志、图库；一键安装与 V1→V3 一键迁移仍推迟；真实外部平台风控、真机重启/息屏/低电（reboot 待用户确认）与 16KiB 页证据未做；发布/生产上线记录见后续 release/production JSON。

- 发布与上线（3.3.0）：CI run 51387565686 5/5 jobs 全过；TUF 仓库版本 v7，209 条目标（Android 45 / Linux 82 / macOS 41 / Windows 41），本次上传 125 文件 487.7 MB，含 123 个新目标（55 个 3.3.0 插件目标 + 68 个非 Android 旧版本因子宿主/协议重编替换）；console/3.3.0 独立原子发布并保留 3.0.0/3.1.0/3.2.0；线上 timestamp/targets/snapshot SHA-256 与本地一致。GitHub Release v3.3.0 已发布（5 宿主 gz、离线包、TUF 仓库 tar、SDK tar、notes 正文、assemble-report、SHA256SUMS）。生产备份 `~/dev/backups/acumen3-pre-3.3.0-20261224-005040` 与 `~/dev/backups/acumen3-pre-upgrade-3.3.0-20261224-012921`；停服务批量安装 11 个 3.3.0 包 + console 3.3.0 后上线：宿主 3.3.0、video_parse enabled 且 config_errors=[]（max_size_mb=80、allow_fake_ip_dns=true、cookie 显示 ********）、双 Satori online+events_live、doctor ok、migrate verify ok（源已清理仅 warning）、worker_errors=[]、UI 审计 35/35、纸单 766 个 PDF 全部合法、消息/任务/回执持续增长、无新增 warn/error 与口令泄漏。在线演练发现 3.3.0 宿主更新下载 12 MB 包被 20 秒总超时截断（详见 3.3.1）。

## 十一、3.3.1：宿主更新下载超时与 CLI 参数顺序修复（2026-12-24）

- 根因：`update.rs::fetch_from` 对元数据与目标包共用 20 秒总超时；线上目标实测约 437 KB/s，12.1 MB 的 video_parse 包需 27.7 秒，导致 `update apply` 报 `download_failed` / `error decoding response body`。修复：元数据保留 20 秒总超时，目标下载 600 秒（连接超时仍 15 秒），大小上限/长度/SHA-256 校验不变。
- CLI：`remove/rollback/enable/disable/lock/unlock/dev` 的位置参数跳过 `--root`/`--dir` 的值，两种参数顺序等价；`rollback --root <实例> video_parse` 回归可用。
- 测试：`cargo test --locked --workspace` 全过；`tests/update.py` 9/9，新增慢速目标下载回归（22.3 秒目标体仍成功装 3.0.1）；隔离演练实例从线上 v7 源 `update apply` 将 video_parse 3.1.0 装回 3.3.0（28.2 秒，4 个非 Android 平台目标 skipped），旧 3.3.0 宿主同一路径稳定复现超时失败。
- 生产：备份 3.3.0 宿主后重启为 3.3.1（宿主 3.3.1/插件 3.3.0），28 包、20 启用、video_parse 配置与运行状态不变，doctor ok、config validate ok、migrate verify ok、双连接 online+events_live、worker_errors=[]、UI 审计 35/35、启动后日志 0 warn/error、无口令/cookie 泄漏；任务 1479 done、回执 200 sent / 7 条 3.0.0 历史 failed（unresolved=0）、纸单目录 769 文件 / 767 PDF 全部合法、GLES orders 99；`acumen` CLI/9 个快捷指令/root 守护在岗。证据：`docs/production-3.3.1.json`、`docs/release-3.3.1.json`、`docs/update-results.json`。


## 十二、3.4.0：ai_news 显示与目标架构、GLES 漆色区分、控制台面板与仓库清理（2026-12-24）

- ai_news 卡片：固定估算高度会让底部「引用本图回复序号提取链接」被裁掉；改为宿主 CDP 整页截图按内容实际高度出图（卡片与 doc 卡共用），标题/摘要 line-clamp 省略，底部留 18px 边距；8 条长文（显示 6 + 另有 2）+ 长标题截图像素级断言页脚完整可见（`tests/ai_news.py` 30/30、`docs/ai-news-results.json`）。
- 目标与频道架构：宿主/SDK 新增显式 Target（platform + group|private + channel_id + 可选 login 绑定），发送与调度只接受显式绑定或当前事件授权；删除 channel_routes 猜测路径与在线连接兜底；tasks 表新增 platform/adapter 列；schedule_set 严格绑定，调度 tick 解析失败跳过并记录脱敏 last_error；修复 config_update 回调无授权令牌导致热更里 ctx 调用 stale_token；ai_news 支持 平台:类型:ID[|登录]、兼容旧 groups/private_users/targets 并默认 red，所有推送带稳定 op_id（失败复用 failed 回执重试、不明确回执对账不重复）；stats/gles/live_remind/lurker 调度同步显式平台绑定。验证：跨平台路由、微信同号污染、未知平台脱敏跳过、QQ 离线不向微信兜底、HTTP 400 重试、500 after-record 对账、日志脱敏。
- GLES 颜色：黑色基础版保持实线圆点胶囊；杠P 叠加斜纹方形漆点、斜纹底纹加粗描边胶囊、高对比主色「杠P」字标、行底浅主色带与标题色，统计卡与架位速查格同步；新增单测与全色矩阵样张截图 `docs/screenshots/gles-color-matrix-{light,dark}.png`，GLES 单测 52 项 + v3_gles 122/122；全 28 插件统一 3.4.0（SDK 3.4.0），TUF v8 237 目标（新增 28 个 Android 3.4.0 目标）。
- 控制台与宿主：新增 ambient「角色与记录」页（persona/self/rules/voice 网页编辑保存/恢复模板 + world/最近搭话记录）、OAI「AI 供应商」页（模型拉取/Ping/持久化/密钥不回显）、SSE /api/logs/stream 实时日志（回退轮询）、/api/power 启停确认与审计并接入系统设置（外部命令环境变量），导航抽屉新增业务面板；v3_console 67/67（UI 审计 35/35、e2e 11/11、12 张深浅截图）。
- 仓库清理：删除 legacy/（1.x 源码/测试/文档）、docs/v2/、1.x scripts（release/install/keeper/make-*/theme/mirror/owner-rhythm 等）与 scripts/v2 旧 bench/build/publish；保留并迁移 assert-boundaries 与三个 UI 验收脚本到 scripts；tests/v2_* 改名 tests/v3_*，routing 辅助内聚到 tests/route_helpers.py；config.example.toml 改为 3.x 样例；清理根临时产物并忽略 **/.work/。
- 回归：cargo test --locked --workspace；v3_ai_news 30、v3_gles 122、v3_console 67、v3_features 57、v3_plugins 247、v3_routing 75、v3_e2e 58、v3_page_size 1。
- 仍缺：oai 终端/文件/群聊工具沙箱、卡片图、语音视觉、媒体生成/面板；ambient 群管/复盘/扫群/表情库；song 登录与音源；autoreply 合并转发气泡；webshot 行盒避让；GLES 面板真机触屏/超大打印包/高并发；控制台配图图库；真实 16KiB/息屏低电/重启长稳未实测；一键安装与 V1→V3 一键升级继续推迟。

- 发布与上线（3.4.0）：全部 28 插件 3.4.0 + 宿主 3.4.0 + SDK 3.4.0 + console 3.4.0；TUF 仓库 v8（237 目标，Android 73/Linux 82/macOS 41/Windows 41；新增 28 个 Android 3.4.0 目标，上传 31 文件，跳过基线 397 相同文件），线上 metadata 与本地 SHA-256 一致；console/3.4.0 原子发布并保留 3.0.0–3.3.0；GitHub Release v3.4.0 已发布（Android 宿主 gz、离线包、TUF 仓库 tar、SDK tar、notes、SHA256SUMS）；生产 `~/dev/acumen3` 备份后停服批量安装 28 包 + console 并启动，runit run 加入 `ACUMEN_POWER_RESTART_CMD/STOP_CMD`；线上核验 host 3.4.0 / 28 包 / 20 启用 / 双 Satori online+events_live / doctor ok / migrate verify ok / config validate ok / worker_errors=[] / 日志 warn-error 0 / 回执 sent 217 failed 7 unresolved 0 / 纸单 773 文件 771 PDF 全合法 / GLES orders 99 / UI 审计 35/35 / tasks 显式绑定（ai_news red:3373167460→175131947，gles wechat:...）；证据 `docs/production-3.4.0.json`、`release-3.4.0.json`、`production-3.4.0-ui-audit.json`。升级前 7 分钟旧版本 ai_news 仍把 175131947 发到微信登录并成功，升级后任务平台已显式绑定 red。

## 十三、3.4.1：AI 资讯引用误报修复（2026-12-24）

- 根因：crates/plugins/ai-news/src/card.rs::extract_reply 在存在引用且文本被解析为纯数字时，如果被引用消息不在本插件卡片记录里就返回「❌ 没有找到这张卡片对应的资讯…」。因此群里引用任意普通消息回「6」等数字也会触发机器人报错。修复为卡片记录缺失时返回 None 静默忽略；引用本插件卡片时仍提取序号对应标题/AIHOT/原文/摘要，0=全部与越界提示不变。
- 测试：tests/ai_news.py 新增非卡片引用数字静默、卡片引用数字提取链接、卡片正常发送 3 项，33/33 通过；cargo test --locked --workspace 全过。
- 发布与生产：仅 ai_news 升 3.4.1（宿主/其余 27 包保持 3.4.0）。备份 ~/dev/backups/acumen3-pre-ai-news-3.4.1-20261224-033350；停服 acumen install ai_news.apkg --root ~/dev/acumen3 并启动；doctor 显示 ai_news 3.4.1，28 包，宿主 3.4.0，双 Satori online+events_live，worker_errors=[]，启动后日志 0 warn/error，ai_news worker 3.4.1 ready，回执历史 failed 7 均为旧版本，unresolved=0。TUF 增量 v9（238 目标，上传 4 文件），线上 metadata/target 哈希与本地一致；生产 update check 读 v9。证据：docs/release-3.4.1.json、docs/production-3.4.1.json。

## 十四、3.4.2：控制台无告警/零抖动、卸载闭环与大包上传（2026-12-24）

- 控制台稳定性：轮询按内容签名门控，13 页空闲 4.6s DOM 变更 0 / 滚动位移 0 / 动画 none / 无 toast（`ui_stability.mjs` 20/20，含 Cookie 免口令、裸域重载、未授权内联引导、控制台 0 error/无 404）；`.page` 入场仅在切页播放一次；恢复页运行时长与 p95 原地更新；日志增量追加并保持用户滚动位置（上滚保持 0、底部跟随、首行节点保留）；配置定位只滚弹层内部。
- 打开无失败提示/告警：首次带 `t` 下发 `HttpOnly; SameSite=Strict` 的 `acumen_token` Cookie，之后裸域或 PWA 启动自动登录，地址栏移除 `t`；未授权只显示内联引导卡（无红色 toast）；标题 3.4 + `favicon.ico`。失败回执新增 `dismissed_at` 与 `POST /api/receipts/{id}/dismiss`、`/api/receipts/dismiss-failed`（审计），恢复页可单条/全部忽略并折叠历史；生产 7 条 3.0.0 历史失败已忽略，徽标归零。
- 插件卸载闭环：卸载按钮置顶；全部原生 `confirm()` 换为应用内 M3E alertdialog（焦点陷阱/Esc/遮罩/危险默认取消）并补 `try/finally`；宿主卸载解析包 ID 或功能 ID；控制台 `/api/install` 放宽到 128MiB。UI 卸载→状态/配置/数据保留→API 重装闭环 10/10（`ui_plugin_lifecycle.mjs`）。
- 测试与发布：v3_console 扩展、`ui_receipts_e2e.mjs` 5/5；修复 3.4.1 后的 v3_e2e 标题/v3_ai_news 版本/v3_update 夹具/v3_plugins 非卡片引用旧预期。宿主 3.4.2（Android Termux 上线），console 3.4.2 原子发布并安装到生产；插件保持 ai_news 3.4.1 + 27×3.4.0，TUF v9 未变。证据 `docs/{production-3.4.2,release-3.4.2,console-ui-stability,console-ui-receipts,console-ui-lifecycle}.json`。

## 十五、3.4.3：插件独立版本/热更新、AI 资讯卡片 V1 视觉与测试精简（2026-12-24）

- 插件独立语义版本：清单 version 与宿主解耦，28 个官方插件统一重基为 version_epoch=1（ai_news 1.1.0，其余 27 个 1.0.0），Cargo.toml 改显式版本；宿主/SDK/proto 3.4.3/3.5.0。Manifest 新增 version_epoch（0 不进签名规范化载荷，旧 2.1.1 包验签保持通过）；packages.json 与 TUF custom 记录 epoch，epoch>0 目标名带 -e1；update apply/install 按 (epoch, semver) 比较，3.4.x(e0) 到 1.0.0(e1) 自动视为升级。运行中宿主 watcher 热替换受影响的单个插件 worker，宿主 PID/连接/无关插件不变；rollback 同样热换。验收 tests/versions.py 14/14（docs/versions-results.json）。
- AI 资讯卡片：迁入 V1 M3E tokens/m3e.css，608px 版心/20px 根字号/27.5px 标题/17.5px 正文，相纸+圆角卡面+主色眉标与规则线；条目序号牌/中文分类/信源/时间/评分/句末截断 128 字/细线分隔；六类 seed 浅深主题；文档卡解析【导语】/▍栏目/序号条目/缩进信息/·快讯；card_scale 默认 3.0；生产同步 3.0；标题去 ⚡。tests/ai_news.py 36/36（新增夜间主题像素与日报文档卡），样张 docs/screenshots/ai-news-*.png，说明 docs/AI_NEWS.md。
- 测试精简提效：新增 scripts/run_suite.py 并行调度；21 个回归串行 507s 到 3 并发 138.9s（3.65×），CPU 405s；v3_console 195 到 108s（截图默认移出、稳定性 6 代表页），v3_update 22 到 6.5s（env target 超时 + Rust 单测默认 600s），删除 v3_plugins 9 项与 v3_video 重复的 video_parse 检查，修复 migrate 版本夹具。说明 docs/TESTS.md，数据 docs/test-suite-results.json。
- 验收与生产：cargo test --locked --workspace 全过；run_suite 21/21；生产 ~/dev/acumen3 备份 acumen3-pre-3.4.3-20261224-054529 后停服装宿主 3.4.3 + 28 包 epoch1，ai_news card_scale=3.0，上线后双 Satori online+events_live、doctor/validate/verify ok、worker_errors=[]、启动后 warn/error 0、回执 failed 0/dismissed 7/unresolved 0、纸单 785 文件 783 PDF 全合法、UI 审计 35/35、update check v10。TUF v10（266 目标，上传 31 文件，线上哈希一致）；GitHub Release v3.4.3。证据 docs/{production-3.4.3,release-3.4.3,production-3.4.3-ui-audit,versions-results,ai-news-results,test-suite-results}.json。

## 十六、3.4.4：GLES 配送单 PDF 去重（2026-12-24，仅 gles 1.0.1）

- 现象与根因：线上同一张看板件配送单 delivery:18891773 在 05:27:08 与 05:52:06 各发一份同名 PDF（消息 39006/39007）。站点补充状态后 digest 变化（rev 仍 3），GLES paper.rs::watch_pdfs 的 current 要求 digest 相等，已送达记录失效并重新入队发送；引擎层 delivery 只首次提醒的规则只拦卡片不拦 PDF。
- 修复：配送单（kind=delivery）一旦进入 pdf_done 或已有 sent_at>0 文件记录即跳过，不再补推；board/id 订单维持 digest 更新重发语义。新增回归 v3_gles.pdf.delivery_digest_change_no_resend，v3_gles 123/123、acumen-gles 单测 52 通过。
- 发布：gles 1.0.1（epoch 1，包 5.9 MB，sha256 8ca07b0f…）；TUF v11（267 目标，上传 4 文件，跳过 288 相同基线文件），线上 metadata/target 哈希一致；生产备份 acumen3-pre-gles-1.0.1-20261224-060241 后热安装，宿主 PID/其它 worker 不变，gles worker 1.0.0→1.0.1，doctor ok、双连接 online+events_live、worker_errors=[]、update check v11。单插件增量发布流程写入 docs/RELEASE.md。证据 docs/release-3.4.4.json、docs/production-3.4.4.json。

## 十七、3.5.0：欢迎图库/photoEditor、OAI 房间与收件箱面板、OAI 文件工具沙箱（2026-12-24）

- 欢迎图库/photoEditor：宿主新增 `crates/host/src/gallery.rs`（登记插件 welcome；16 MB、2560 像素/3 MB 采样、内容 sha256 去重、`data/welcome/<词干>-<hash8>.<ext>`、`.thumbs` 缩略图、路径穿越/未登记插件拒绝）；控制台配置弹层加入欢迎配图编辑器（上传/预览灯箱/移除/直链/图库选回）。
- OAI 房间与收件箱：oai 面板新增 room_detail/room_save/room_delete/room_clear/inbox_clear 与 manifest 动作；控制台「AI 房间与供应商」页三区，房间列表/新建编辑/历史查看（公共与各私聊用户最近 200 条）/清空/删除/收件箱清理；修复 OAI 面板前端未解包 data 的数据显示 bug。
- OAI 文件工具沙箱：`crates/plugins/oai/src/local.rs` 提供 list_dir/read_file/write_file；仅 full 档且 user_id 在 admins 列表中启用；工作区限定 `data/oai/workspace`，拒绝绝对路径/.. /符号链接/canonical 越界，读限 2 MB 文本、写限 256 KB、权限 0600。终端执行未提供（同用户权限无法真正沙箱），如实列为缺口。
- 验收：`cargo test --locked --workspace` 全过；`scripts/run_suite.py` 21/21（142.3s，CPU 423.6s）；v3_console 104/104、v3_tools 13/13、v3_gles 123/123；同步修复 v3_features 真实时段触发 07:06 周期报告导致的不稳定（测试关闭 period_report_enabled）与 probe-plugin 并发写 notify.log 行交错（单缓冲 write_all）。
- 发布与生产：宿主 3.5.0（sha256 f7e7d92f…）、oai 1.1.0（epoch 1，TUF v12 268 目标，增量上传 4 文件、跳过 291 相同文件）、控制台资源 3.5.0（console/3.5.0 已发布并保留旧版）；备份 `~/dev/backups/acumen3-pre-3.5.0-20261224-070512` 后停服安装 oai/控制台并重启，再核验 host 3.5.0/oai 1.1.0/28 包/doctor ok/config validate ok/migrate verify ok/双连接 online+events_live/worker_errors=[]/回执 failed 0 dismissed 7 unresolved 0/启动后 warn-error 0/纸单 793 文件 791 PDF 全合法/update check v12/gallery 生产探针上传-列表-缩略图-删除全 200 且配置未改。证据 `docs/{release-3.5.0,production-3.5.0}.json`、`OAI.md`、`CONSOLE.md`、`PROGRESS.md`、`test-suite-results.json`。

## 3.12.0（2026-12-25）：Web UI 人性化重构与更新引擎

- 任务化分类、筛选平铺、状态感知目录详情、恢复页概览、折叠专业项、抽屉/横滑手势与键盘等价、最近/推荐、新品牌图标；自动更新默认开启、控制台签名热更新与核心验签/替换/健康检查/回退；TUF v25（28 包升版+console/core 3.12.0）。详见 CHANGELOG 3.12.0、docs/CONSOLE.md、docs/RELEASE.md。GitHub Release v3.12.0 当时未创建，后续统一以 3.13.0 发布。

## 3.13.0（2026-12-25）：Web 控制台工作台式改版

- 首页工作台：领航卡按状态给主动作、回执提醒、最近与常用（记住面板/页面上下文）、机器人管理状态行；搜索支持 `/`、Ctrl+K、Enter、↓ 并分优先级。
- 功能目录：已安装/发现新功能两段切换；筛选与排序默认折叠、展开为等宽网格；可获取分组、未安装推荐、两行摘要与状态胶囊、行高紧凑。
- 设置工作台：日常/账号/范围/维护四区；分段控件、吸底保存栏、只提交变更字段、撤销修改、字段级校验定位、黑白名单互斥、账号卡片与连接状态。
- 新品牌「初芽」图标组（SVG、16/32/192/512、maskable、monochrome、apple-touch、3 个 shortcut 192）与 PWA manifest 字段；浅色 `#F6F6FC`/主色 `#5346C7`、深色 `#12131D`；顶栏精简与桌面侧栏。
- 验收：`ui_redesign_e2e` 48、`ui_audit` 43、`ui_stability` 13、`ui_receipts_e2e` 12、`ui_plugin_lifecycle` 10、`ui_memory_e2e` 20、`console_pro` 59、`ui_prod_check` 19 + 夹具；全量回归 37/37；cargo workspace 全过；离线整包沙箱安装 3.13.0/28 包/doctor ok 且 shortcuts 未变。
- 发布与生产：console/3.13.0、core/3.13.0、latest.json 已发布且 HTTPS 校验一致；生产备份 `acumen3-pre-3.13.0-20261225-054832` 后升级，双 Satori 在线、worker_errors=[]、回执 failed 0、doctor/config ok、生产巡检 19/19。证据 `docs/{release-3.13.0,production-3.13.0}.json`、`docs/prod-ui-results.json`。

## 3.14.0（2026-12-25）：功能库重做与玻璃 Dock 横滑切换

- 「功能」页修复折叠筛选条缺失样式导致的竖排错位，重做为 58px 折叠条 + 居中平铺分类/快捷筛选；已安装页新增标题统计、六类分组面板（桌面双栏）、紧凑功能行、独立卡片排序平铺与最近使用上下文；发现新功能页同步标题、分组面板、紧凑行与状态胶囊。
- 移动端底栏改为悬浮磨砂玻璃 Dock（24px blur、高光描边、深浅双色）；按住横滑时液体指示器跟手拉伸、玻璃预览胶囊显示目标、跨项轻震动、松手切换最近槽位；新增共享轴 View Transitions 切页与减少动效回退。
- 验收（已实际执行）：真实 Chromium `ui_redesign_e2e.mjs` 55/55、`console_pro.py` 69/69、`ui_prod_check.py` 夹具通过；其余全量回归与重复巡检按用户要求停止。
- 发布与生产：console/3.14.0（28 文件）与 core/3.14.0 已发布阿里云（32 文件，跳过 128 基线）；生产备份 `acumen3-pre-3.14.0-20261225-081053` 后升级，双 Satori 在线、worker_errors=[]、回执未决 0、remote console/core 3.14.0。证据 `docs/{release-3.14.0,production-3.14.0}.json`。


## 3.16.0（2026-12-25）：Web 控制台「初芽 · 晨露」体验重构与发布

- 完成安装图标安全区修复（maskable/monochrome 标记半径约 0.59，普通/Apple touch 重排居中），`scripts/make-icons.py --check` 16 项通过。
- 完成 M3E 动态外观与阅读配置（`theme.js`、`make-console-tokens.py`、`ui.css`、`/api/theme`、`state/console-theme.json`）：种子色/图片取色/六种风格/明暗/对比度/字号/行距/版心，首帧缓存与实时预览；新增「外观与阅读」页。
- 完成首页 Hero/读数/账号/实时动态、三列日志时间线与 WeakMap 解析缓存、玻璃 Dock 弹簧胶囊与按住横滑、切页离场层裁剪与无残留过渡、顶栏滚动磨砂与页名、统一纸面/弹层/帮助/配置样式、360/390/1280 × 明暗响应式与 WCAG 2.2 AA 对比度检查（脚本检查无失败）。
- 验收：生产只读 `ui_prod_check` 22/22、`ui_experience_e2e` 19/19、`ui_audit` 43/43、`tests/ui_prod_check.py` 通过；性能采样 `docs/console-perf-3.16.0.json`；样张 `docs/screenshots/v316/`。
- 发布：console/3.16.0 + core/3.16.0 经 ssh bot 上传阿里云（34 文件，线上哈希核对一致，TUF v29 不动）；生产 `~/dev/acumen3` 升级至 3.16.0（PID 19516），双 Satori 在线、worker_errors=[]、doctor/config ok；GitHub Release v3.16.0。证据 `docs/release-3.16.0.json`、`docs/production-3.16.0.json`。
