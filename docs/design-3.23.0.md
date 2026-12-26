# 知微 3.23.0 设计说明：主题一致性、日志直觉、手势完整性与细节精修

## 0. 最终结果（反馈 → 根因 → 方案）

| 反馈 | 根因 | 3.23.0 结果 |
| --- | --- | --- |
| 明明已连接 QQ，WebUI 却显示未连接 / 离线 | 宿主把 Satori `login.status` 的一次上报值当作连接在线状态；QQ 内核在后台驻留时该值可能滞后为 `0`，但宿主 WebSocket 事件流仍然活着（`events_live=true`）。旧版前端又要求 `online && events_live` 同时为真，于是把在线连接误判为离线。 | `satori.rs` 的 `/api/state` 快照以 `events_live` 为连接存活的权威事实，输出 `connected` 且 `online = events_live \|\| platform_online`；前端统一用 `connLive()`（兼容旧宿主仅 `online=true` 的响应）。生产实测 QQ 与微信均 `online=true / events_live=true / connected=true`，顶栏与首页稳定显示「2 个账号在线」。 |
| 实时日志里新消息应在最上面，进入日志直接跟随最新；手机上滚动日志页与日志正文很不方便 | 消息/事件时间线旧版按时间正序、新消息追加在底部并依赖内层滚动容器 `overflow:auto` + `scrollTop=scrollHeight`；日志页本身还可以整页滚动，形成「页滚动 + 日志框滚动」双滚动套娃，手势也常在 `.log-view` 上被拦截。 | 消息与事件、系统日志都改为**最新在上**；日志容器取消内层限高滚动（`height:auto; overflow:visible`），整页自然滚动并由 `content-visibility:auto` 保性能。进入日志页总是重置 `follow=true` 并在顶部展示最新；滚动离开最新自动暂停跟随并出现「N 条新消息 · 回到最新」悬浮胶囊，点按平滑回到顶部；SSE 始终在线，不再由跟随开关断开。新消息采用增量前插，避免整表重建。 |
| 记忆页点击搜索框出现矩形黑色边框，和胶囊搜索框不匹配 | 全局 `:focus-visible`（位于 `ui.css`）与 `pro.css` 的 `.mem-input { outline:0 }` 同特异性但加载更晚，导致输入框内部套了一层方形焦点环；焦点本应在外部圆角胶囊上。 | `polish.css` 明确移除 `.mem-input` 的 `outline/box-shadow/border`（`!important`），把焦点反馈收拢到 `.mem-search-field:focus-within` 的 999px 胶囊描边 + 4px 柔光环；事件搜索框同样处理。真实 Chromium 计算样式断言 `outline:none / box-shadow:none`，外层胶囊拥有焦点环。 |
| 主页「知微在岗」卡片主题调性和全页不统一 | 旧版 Hero 固定为深色石墨块（`#20242a` 等硬编码），不随白纸/米黄/雾灰、点缀色和明暗变化；外观页实时预览也是固定深色，和实际主题割裂。 | 采用 3 方案实测对比后选 **A 晨光纸韵**：Hero 完全走 M3 语义令牌——纸面 + primary/tertiary container 柔和晨光、细线边框、浅色 tonal 读数纸片、主色首项读数、暖纸机器人圆形轨道；外观页预览同步同源。648 组主题组合 × 7 项对比度断言 0 失败（最低 4.93:1）。 |
| 从侧栏进入某些页面后无法手势返回/切换页面 | 手势只识别 5 个底部 Dock 主页（`MAIN_TABS`），其余 11 个二级页 `neighborTab()` 返回 `null`，左右滑都没有目标；`.log-view/pre/code` 被整体跳过；二级页也没有「返回上一页」语义；关闭弹层还留下重复历史记录。 | 统一手势模型：主页面左右滑循环切换 Dock 页（首页右滑仍拉出左侧抽屉）；二级页**右滑返回**（优先 `history.back()`，无应用内历史则回到所属主页面），**左滑回到所属主页面**；`.log-view/.event-view` 等只在确实可横向滚动时才跳过；键盘 Alt+←/→ 等价。关闭插件/帮助/目录弹层改为消费其历史记录，返回键直接回到上一页而非重复同页。 |
| 侧栏「我的功能」右侧数字是黑色矩形，像无障碍标记，不美观 | `#badge-installed` 使用了 `background: var(--md-primary)`（浅色主题为深石墨）且缺少内边距/圆角；`.drawer-link span { color: primary; margin-left:auto }` 又覆盖文本样式，最终变成黑底白字方块。 | 重做 `.drawer-count`：透明底、`on-surface-variant` 静音数字、等宽数字对齐、无阴影无边框；有更新时用主题主色强调。抽屉打开时焦点落在抽屉容器本身，不再给当前行套上厚重焦点框。 |

## 1. 规范与参考

- **Material 3 Expressive**：Navigation Drawer / Segmented Buttons / Motion 物理曲线（`cubic-bezier(.2,0,0,1)`）、tonal 表面层级与 state layer；状态色固定、纸面只做纸。参考 <https://m3.material.io/components/navigation-drawer/overview>、<https://m3.material.io/components/segmented-buttons/overview>、<https://m3.material.io/styles/motion/overview>。
- **Apple HIG**：leading 导航入口与抽屉方向一致；所有可触控目标 ≥44×44pt；跟手手势可中断、带距离/速度阈值与焦点恢复；尊重 `prefers-reduced-motion`。
- **WCAG 2.2 AA**：正文/控件文字对比度 ≥4.5:1，大字号 ≥3:1；焦点可见且不丢失；日志/筛选状态有图标 + 文字不只靠颜色；360 / 390 / 1280 无横向溢出。
- **项目约束**：延续 3.17「石墨 · 纸感」令牌体系与 `theme.js` v4 OKLCH 引擎；沿用 `res/console/` 零构建、无外部网络资源的前端架构；插件包零改动，独立新增 `polish.css` 作为最终视觉层。

## 2. 首页在岗卡 2–3 方案实测对比

三个方案都使用同一份 `theme.js` 令牌与相同 DOM/尺寸（390×844，四类主题：白纸浅色、白纸深色、米黄 + 海蓝、雾灰 + 松绿深色）；对比度取渐变最深处作为背景的保守值（详见 `docs/console-design-options-3.23.0.json`）。

| 方案 | 结构/视觉 | 四场景最低对比度 | 优点 | 代价/结论 |
| --- | --- | --- | --- | --- |
| **A 晨光纸韵**（采用） | 纸面渐变底 + primary/tertiary container 晨光；暖纸机器人 + 圆形柔光；tonal 读数纸片；首项读数用主色 | **5.39:1**（标题 ≥11.95，副文 ≥5.39） | 与全页纸感同源，明暗/纸色/种子自动适配；品牌机器人延续；安静有呼吸感 | 冲击力克制，依靠点缀色表达个性 |
| B 墨色书封 | 保留深色书封对比，但改用 `inverse-surface` + 种子色光晕 | 6.01:1 | 首页视觉锚点最强 | 浅色纸面下仍是一块异质深色区域，正是用户指出的割裂感来源 |
| C 双色刊头 | 整卡 `primary-container`，机器人浅色圆角插画砖，读数回浅底 | 6.19:1 | 主题色存在感强，M3E 跳色表达明显 | 像强调横幅，首页长期观看偏重；不同种子色下机器人与背景关系变化大 |

**结论**：选 A。它同时满足主题一致性、WCAG AA 与「懂你」的克制感；B 的对比度虽然更高，但重新引入了割裂；C 过于强调。方案样张见 `docs/screenshots/v323/hero-option-{a,b,c}-*.png`，最终生产样张 `home-light-390.png` / `home-dark-390.png`。

在 A 的基础上补充了细节：首项读数（在线账号）用主色描边与主色数字强调状态；状态点有 3s 轻呼吸光环（减少动效时关闭）；读数/按钮全部保持 ≥4.5:1；360/390 首屏仍能完整看到 Hero、四项快捷入口与最近列表。

## 3. 实时日志：最新在上、单层滚动、返回最新

- **排序**：`/api/events` 仍返回 id 升序（兼容 SSE `after_id` 与既有 API 契约）；前端展示层统一 `slice(-limit).reverse()` 最新在上。系统日志同样对当前筛选结果逆序展示，默认渲染最近 800 行。
- **布局**：源码层的日志页不再固定高度，`.event-view` / `.log-view` 取消 `overflow:auto` 与 `max-height`，整页滚动只有一层；移动端页面副标题隐藏、标题与 刷新/复制/导出 同一行、分段控件等宽，首屏就能看到最新消息；长列表行 `content-visibility:auto` 跳过屏外布局。
- **跟随最新**：进入日志（包括从抽屉/底部导航/URL 直接进入）时 `eventsFollow/logFollow=true`、滚动位置回到顶部；手动向下阅读时自动暂停跟随并勾选状态同步取消；新消息到达时不抢滚动位置，而是通过锚点补偿保持正在阅读的行不动，并累计未读数到「N 条新消息 · 回到最新」悬浮胶囊；点按胶囊或重新开启开关会平滑回到最新并清零未读。
- **实时推送**：SSE 连接在日志页打开期间始终在线（切换跟随开关不再断开）；切换「消息与事件 / 系统日志」才切换对应流；系统日志 700ms 合批，消息与事件 240ms 合批。
- **增量更新**：消息与事件新增消息时只向 `.event-rows` 前插新行并裁剪到展示上限；系统日志新增日志时只前插新增行并裁剪到 800 行；均保留行锚点，避免整表 innerHTML 重建。真实 Chromium 390px 实测：200 行消息整表重建中位 16.5ms → 增量 0.3ms（**55×**）；800 行系统日志 15.1ms → 0.2ms（**75.5×**）；后端 `/api/logs` 增量缓存基准 20 文件 × 4000 行仍为 **151.9×**（本次运行）。证据 `docs/console-perf-3.23.0.json`、`docs/logs-events-results.json`。
- **内容清洗**：修复宿主 `eventlog.rs` 纯媒体/表情消息的错误回退——正文为空时不再把 raw `<img src="internal:..."/>` 写入 `text`；历史旧记录在前端展示/复制/搜索时也剥离原始 XML 标签，只保留媒体段 chip。

## 4. 焦点、抽屉与手势

- **记忆搜索**：移除输入框内部矩形焦点框（根因是 `ui.css` 全局 `:focus-visible` 晚于 `pro.css` 加载），焦点环只出现在 999px 外胶囊；`event-search` 同步。
- **抽屉**：`#badge-installed` / `#badge-updates` 改为 `.drawer-count` 静音数字（透明底、无阴影、对比度 6.94:1，不再有黑色矩形）；打开抽屉时焦点落在 `tabindex="-1"` 的抽屉容器，Tab 焦点陷阱保持；当前行不再出现厚重矩形焦点框。
- **手势模型**：
  - 主页面（首页/功能/记忆/任务/设置）：左右滑按 Dock 顺序切换（左滑循环；首页右滑拉出左侧抽屉，其他主页面右滑回上一页）。
  - 二级页面（发现新功能/全部配置/AI 供应商/角色与记录/外观/更新/恢复/日志/审计/迁移/备份）：**右滑返回**——有应用内历史时 `history.back()` 并带 280ms 兜底；无历史时回到所属主页面（功能组 → 我的功能；设置组 → 系统设置）。**左滑**回到所属主页面。
  - 手势跟手：页面 0.2× 阻尼位移、方向预览胶囊（返回用 ← 与「返回」文案）、松手按 20% 宽度或 0.45 速度阈值判定，误触点击抑制 260–340ms。
  - 历史栈：关闭插件/帮助/目录弹层时消费其 `acuSheet` 历史条目，按一次返回直接落到上一页，不再出现「返回没反应/退回重复页」。
- **键盘等价**：Alt+M 抽屉；Alt+←/→ 在主页面对应 Dock 前后页，在二级页对应返回/回所属主页面。

## 5. 可访问性与性能验证

- 真实 Chromium 13 页 × 浅/深色对比度审计 **0 违规**（`docs/console-contrast-3.23.0.json`）。
- 主题引擎 648 组合（9 种子 × 3 纸色 × 6 风格 × 2 明暗 × 2 对比度）× 7 项 Hero/抽屉断言 = **4536 次断言 0 失败**，最低 4.93:1（`docs/theme-contrast-3.23.0.json`）。
- 生产只读 UI 巡检 **30/30**（`docs/prod-ui-results-3.23.0.json`）；专项体验验收 **20/20**（`docs/ui-quality-3.23.0.json`）。
- 回归：`cargo test --locked --offline --workspace` 全过；`tests/logs_events.py` 29/29、`tests/console.py` 全过（含 `ui_audit` 43/43、`ui_stability` 13/13）、`tests/console_pro.py` 69/69、`tests/redesign.py`（`ui_redesign_e2e` 64/64）、`tests/memory_search.py` 37/37、`tests/ui_prod_check.py` 通过。

## 6. 关键文件

- 宿主：`crates/host/src/satori.rs`（连接在线判定 + 单测）、`crates/host/src/eventlog.rs`（纯媒体消息 text 清洗 + 单测）。
- 前端：`res/console/polish.css`（新增最终视觉层）、`res/console/app.js`（日志/手势/历史/焦点）、`res/console/workspace.js`（Hero SVG 变量化）、`res/console/index.html`（抽屉计数类、返回图标、全局回到最新按钮、版本资源）。
- 验收：`scripts/ui_quality_3_23_e2e.mjs`（新增，20 项只读验收）、`scripts/ui_experience_e2e.mjs`（Hero 对比度改按实际纸面/主题色计算）、`scripts/ui_prod_check.mjs`。
- 证据：`docs/console-design-options-3.23.0.json`、`docs/console-contrast-3.23.0.json`、`docs/theme-contrast-3.23.0.json`、`docs/console-perf-3.23.0.json`、`docs/ui-quality-3.23.0.json`、`docs/prod-ui-results-3.23.0.json`、`docs/screenshots/v323/`。
