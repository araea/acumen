# 知微 6.1.0 设计说明：设置工作室、GLES 2.0 与筛选零闪烁

## 0. 反馈 → 根因 → 方案

| 反馈 | 根因 | 6.1.0 结果 |
| --- | --- | --- |
| GLES 配置界面仍带旧版兼容逻辑 | `Config.target` 旧版单目标、旧格式/主题/类型别名、旧 `wechat.json` 单对象迁移、`seen` 元组、`pdf_on`/`packed_deliveries`、PDF GET 回退、`gles_panel`/旧 action 别名与 `ACUMEN2_*` 环境变量散落在配置/状态/页面中 | GLES **2.1.0** 全部删除：只保留 `subscriptions` 显式平台目标与最新 Registry 格式；配置 schema 24→23 键；页面移除旧版单目标与旧格式归一；包体 6,078,168→4,656,828 B（**-23.4%**）；生产配置/状态已清理遗留 `target`/`print_sort_guides`/`pdf_on`。 |
| 任意插件配置改完后底部「放弃」点了没反应 | 吸底栏按钮写了 `data-action="pro-discard-all"`，但事件分发表 `PRO_ACTIONS` 未包含该 action，也没有处理分支 | 新增 `pro-discard-all`：恢复到最近保存基线、清除字段错误与脏标记、重绘并保留滚动位置；snackbar 提供「撤销」恢复刚放弃的草稿；空提交不再误提示。表单底部「放弃修改」共用同一逻辑。 |
| 未开启插件进入工作台报错 | 资源面板在功能停用时仍加载 iframe，页面内请求 `panel_get`/动作时失败；后端只返回英文 `feature is disabled or misconfigured` | 双击门禁：点击工作台时弹「尚未开启」对话框，三选 **启用并进入 / 去设置 / 暂不**，阻止打开面板；深链直接落到插件设置页；宿主 `panel_get`/`panel_action` 返回 **409 中文**，`/page` 返回带品牌样式的 409「插件尚未开启」门禁页。 |
| 配置页阅读效率低、散漫 | 每字段重复「保存即生效」、无搜索/无分区索引、宽屏前 270px 被 hero/重复开关占用、字段标签行列错位、移动端缺少筛选与定位 | 「设置工作室」：顶部单行分区导航、工具栏即时搜索 + 只看已修改（带数量）、左侧桌面分区索引/移动端分区开关、单层纸面分组、字段双列顶对齐、默认热生效不再重复标注、高级项单行折叠；搜索 0.3ms/次、单字段输入 0.3ms/次。 |
| 功能页点筛选时卡片闪烁突兀 | `section-filter/quick-filter/clear-filters/search` 都 `render(true)` 整页替换；`.filter-options[open] .filter-body` 静态动画在新 DOM 上每次重播，筛选体/详情/卡片全部重建 | 筛选原位更新：当前筛选状态缓存后只切换现有 `.plugin-card`/`.avail-row` 的 `hidden` 并更新分组计数与筛选面板状态；筛选面板、详情节点、卡片节点全部原样保留；`filter-body-in` 改为仅在用户手动首次展开时加 `.just-opened` 播放一次；保留 140ms 轻量结果淡入且尊重减少动效。 |

## 1. 规范与参考（2026 最新）

- **Material 3 Expressive**：使用 tonal 表面层级、44px 触控、分段控件/胶囊按钮、空间与效果动效曲线分离（位置 140–200ms、颜色 130ms 不回弹）、shape morph 按压回弹；参考 `https://m3.material.io/` 与 M3 Expressive motion/shape 指南。
- **Apple HIG**：底部 sheet 大尺寸 detent（移动端配置弹层 94dvh）、leading 导航、可中断手势、焦点可见与恢复、`prefers-reduced-motion` 全尊重、安全区 `env(safe-area-inset-*)`。
- **WCAG 2.2 AA**：正文/控件对比 ≥4.5:1、大字 ≥3:1；34 个渲染状态（新增配置工作室与 GLES 面板明暗）实测 0 违规；所有交互控件 ≥44px；焦点环 3px；`aria-pressed`/`aria-expanded`/`role=status` 与不依赖颜色的状态文字；360/390/1280 无横向溢出；22px 大字号回流通过。
- **工程约束**：零外部网络资源、控制台只监听回环、宿主官方资源 bundle 签名与 immutable 缓存、`res/console-src/` 单一前端源。

## 2. 关键设计 2–3 方案实测对比

完整数据见 `docs/console-design-options-6.1.0.json` 与 `docs/performance/console-6.1.0.json`。

### 2.1 配置页布局（390×844 / 1280×900 真实 Chromium，lurker 15 个顶级字段）

| 方案 | 移动端同屏字段 | 移动端滚动高度 | 桌面同屏字段 | 桌面滚动高度 | 结论 |
| --- | --- | --- | --- | --- | --- |
| A 旧版 6.0 分散表单 | 4 | 7,946 px | 4 | 6,661 px | 对照基线；无搜索/索引，重复标签噪音大 |
| **B 设置工作室（采用）** | **4** | **7,241 px（-8.9%）** | **4** | **6,292 px（-5.5%）** | **采用**：在同屏密度不降的前提下新增搜索、分区索引、脏筛选与更紧凑排版；桌面侧栏索引 + 双列分区，移动端分区开关节省高度 |
| C 单列无索引 | 4 | 7,241 px | 3 | 6,568 px（+4.4%） | 拒绝：桌面内容密度更低，且失去分区快速定位 |

### 2.2 功能页筛选交互

| 方案 | 同步耗时 | 节点/面板 | 动画重播 | 结论 |
| --- | --- | --- | --- | --- |
| A 旧版整页 `render(true)` | ~1.6 ms（冷启动可达 12–60ms） | 整页/筛选体/卡片全部重建 | `filter-body-in` 每次重播 → 闪烁 | 拒绝（反馈根因） |
| B 只替换结果区 innerHTML | ~1.1 ms | 筛选面板保留，卡片仍重建 | 结果区动画 | 可用但仍有 DOM 抖动 |
| **C 原位显隐 + 计数更新（采用）** | **~1.1 ms（稳定无长尾）** | **筛选面板/详情/现有卡片节点全部保留** | **无 `filter-body-in` 重播** | **采用**：DOM 引用相同（`samePanel/sameDetails/samePage` 全 true），无闪烁；分组计数/筛选摘要/排序原位更新 |

补充：旧版同步耗时随首屏/GC 波动（实测 12–62ms 中位 11.7ms 一次），新版稳定 ~1ms；关键体验收益是**不重建节点、不重播动画、不重置焦点/滚动**。

### 2.3 GLES 旧版兼容处理

| 方案 | 结果 |
| --- | --- |
| A 保留旧版兼容 | 旧目标/旧别名/旧状态继续误导用户，配置页出现历史键，包体更大 |
| **B 只保留最新口径（采用）** | 删除全部旧配置/状态/站点/面板兼容，严格显式目标与 canonical format/theme；包体 -23.4%，配置键 23 项且无旧版单目标；生产旧配置键与状态遗留字段已清理 |

## 3. 设置工作室交互与视觉细节

- **顶栏**：插件 hero 压缩，主操作与启用开关同一视觉带；顶部「配置 / 指令 / 面板 / 说明」单行可横滑 sticky。
- **工具栏**：`搜索设置名称、说明或键名`（NFKC + 多词 AND，搜索标签/说明/键名），`只看已修改 N` 按钮，结果计数；输入时仅更新 DOM `hidden` 与计数，保持焦点；清空按钮一键还原。
- **分区索引**：桌面左侧 sticky 纸面索引（分区名 + 字段数 + 脏点），点击滚动并高亮当前分区；移动端工具栏「分区」按钮展开/收起紧凑分区列表，选完自动收起并跳转。
- **分区纸面**：单层纸面 `.cfg-group`，头部显示分区名/计数/已改数量；字段统一网格（≥760px 双列，宽字段独占整行），`align-items: stretch` 保证同行分隔线对齐且布尔/主开关顶部对齐；移除了每字段重复的「保存即生效」标签（仅保留真正的「重启后生效」例外标签）。
- **字段控件**：数字带单位胶囊与口语化换算（`_days` <60 天不再重复显示「约合 N 天」，≥60 天约合月）；密钥带显示/隐藏/清除已存；枚举为胶囊分段；模板带变量插入与实时预览；列表/规则/目标/直播/按群覆盖继续沿用全中文专属控件并统一纸面与 44px 触控。
- **未保存状态**：字段标「已改」、分区头标「已改 N」、索引脏点、吸底栏「有 N 项修改未保存 + 字段摘要」；吸底栏「对比 / 放弃修改 / 保存全部」；放弃后 snackbar 可撤销；保存成功保留原有 8 秒撤销回滚。
- **移动端**：配置弹层高度 94dvh；分区索引折叠为「分区」按钮；工具栏单行（搜索 + 只看已修改）；22px 字号与 360/390/1280 全插件无横向溢出。

## 4. 未开启插件门禁

- 前端 `openPanel` 先检查包功能 `enabled`：未开启时不创建面板 sheet、不加载 iframe，弹出 M3 确认框「『潜水清理』尚未开启」：
  - 主按钮 **启用并进入**：调用 `/api/plugins/{feature}/enable`，刷新状态后打开工作台；
  - 次按钮 **去设置**：打开插件详情并定位配置（可直接拨动总开关）；
  - 取消 **暂不**：留在原页。
- 深链 `?plugin=…&panel=…` 拦截后直接打开插件设置页并同步 URL。
- 宿主 `panel_get_inner`/`panel_action_inner` 在停用时返回 **409** 中文原因；`panel_page_inner` 返回 409 的独立门禁 HTML（含明暗主题，不泄漏 token）。
- 插件详情功能开关补上真实 `toggle-feature` 处理（此前只有标记没有提交），切换即时保存并刷新状态。

## 5. GLES 2.1.0 推送台与兼容清理

- **后端删除**：`Config.target`、`groups()` 单目标回退、`valid_target`、旧格式/主题/类型别名、`ACUMEN2_ALLOW_PRIVATE_HTTP`、旧 `Registry` 单对象迁移、`seen_events` 旧元组解析、`legacy_pdf_on`/`packed_deliveries`、`legacy_copies`/缺失文件重发分支、PDF GET 回退、`gles_panel` 与旧 action 别名（`get/poll/test/claim/validate/...`）。
- **严格校验**：订阅组必须有接收人；组级 `target` 拒绝；每位接收人必须显式 `平台:group:ID` / `平台:private:ID`；`push_format`/`report_format` 仅 `image|text|both`；`summary_theme` 仅 `auto|light|dark`；`kinds` 仅 `board|delivery`。
- **页面重设计**（`res/gles/res/gles.html`）：与「墨韵」同源的石墨纸感 M3E 令牌（亮纸 `#f3f1ec` / 石墨 `#4b525b`，暗 `#121314` / `#c3c8d1`）；sticky 顶部、锚点分区跳转、运行状态卡、连接/报告/纸单子分区、订阅组卡片（显式目标占位符/平台提示、canonical board/delivery chips）、认领与接收人、预览试发；吸底栏显示「所有更改已保存 / 有 N 项修改未保存」，未修改时保存/放弃禁用，「放弃修改」恢复已保存配置并提示；移动端单行吸底栏与 44px 触控。
- **单页排序单自动两份**：新增 `print_single_page_two`（默认开启）；排序单 PDF 恰好 1 页时打印包、单份直发与附件自动补到至少 2 份，已配置 2 份以上以配置为准，多页排序单与配送单不变；包名/清单/回执同步标注，单测 61 项、`tests/gles.py` 131 项。
- **生产清理**：升级时备份后移除 `[plugins.gles]` 的 `target=""` 与 `print_sort_guides`；首次加载新 `Registry` 自动去除每条路由遗留 `pdf_on`。

## 6. 性能与验收

- 真实 Chromium 390/1280：配置搜索 0.3ms 中位（p95 0.6ms）、单字段输入 0.3ms 中位；移动端滚动高度 -8.9%、桌面 -5.5%，同屏字段数量不低于旧版；所有 10+ 插件配置页无横向溢出。
- 筛选原位更新：面板/详情/页面节点同一性全部保持、无 `filter-body-in` 重播；模块对比度 34 状态 0 违规 / 0 JS 异常。
- 测试：`cargo test -p acumen-gles` 60 passed / 5 ignored；`cargo test -p acumen-host` 21 passed / 6 ignored；`tests/console_pro.py` **86/86**（新增工作室搜索/脏筛选/放弃撤销、门禁三态、筛选原位零闪烁 17 项）；`tests/gles.py` **127/127**；`scripts/ui_v6_e2e.mjs` 27/27；`scripts/ui_contrast_v6.mjs` 34/34 状态；`ui_quality_3_23_e2e` 20/20；`ui_audit` 43/43；`ui_gles_touch` 12/12；生产只读 `ui_prod_check` 30/30。
- 证据：`docs/console-design-options-6.1.0.json`、`docs/performance/console-6.1.0.json`、`docs/contrast-6.1.0.json`、`docs/studio-bench-*.json`、`docs/console-pro-results-6.1.0.json`、`docs/gles-touch-6.1.0.json`、`docs/gles-results.json`、`docs/screenshots/v610/`、`docs/release-6.1.0.json`、`docs/production-6.1.0.json`。

## 7. 主要文件

- 宿主：`crates/host/src/console/plugins.rs`、`crates/host/Cargo.toml`、`res/console-src/app.js`、`res/console-src/studio.css`、`res/console-src/library.css`、`res/console-src/sw.js`、`scripts/build_console.mjs`。
- GLES：`crates/plugins/gles/src/{config,panel,state,engine,paper,site,report,main}.rs`、`crates/plugins/gles/manifest.json`、`crates/plugins/gles/res/gles.html`、`crates/plugins/gles/Cargo.toml`。
- 测试/工具：`tests/console_pro.py`、`tests/gles.py`、`tests/plugins.py`、`scripts/ui_contrast_v6.mjs`、`scripts/ui_gles_touch.mjs`、`scripts/ui_audit.mjs`、`scripts/ui_redesign_e2e.mjs`。
