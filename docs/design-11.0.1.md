# 知微 11.0.1 设计记录：指令速查、帮助与指令、管理与高级信息、批量管理

## 1. 第一性原理：指令页的问题不是信息不足，而是容器噪声

10.1 的指令速查/帮助中心里，每条指令同时叠了四层容器：外层插件卡片、指令卡片、灰底等宽代码块、灰底示例块。真正需要用户一眼抓住的三件事——**命令写法、说明、示例**——反而被重复的背景与描边切碎；示例连在一起时甚至难以分辨边界。管理面板则把权限文本拼成一个没有分隔的段落，维护按钮换行后宽度参差，说明文字又被拆成一个个灰色盒子。

设计目标按优先级排序：

1. **一眼读到命令**：命令写法是第一视觉层，说明第二层，别名/作用域/示例是安静的辅助信息。
2. **去掉不承载信息的容器**：不再有嵌套灰底代码块；表面只保留一层插件分组卡片，指令之间用 1px 细分隔线。
3. **移动端 390px 与桌面 1280px 都稳定**：长参数、长示例、长路径必须可换行/截断，无横向溢出。
4. **操作即所得**：点指令或示例复制短命令，复制后按钮原位变为「已复制」；批量操作统一在底部悬浮栏确认，避免误触。

## 2. 方案对比与实测选择

### 2.1 指令展示

| 方案 | 做法 | 真实 Chromium 观感 | 信息密度 | 结论 |
|---|---|---|---|---|
| A · 旧版嵌套卡片（基线） | 指令卡 + 灰底代码块 + 灰底示例块 | 每条指令像一块粘贴的代码片段，视觉重心落在灰色背景上；帮助卡片内再套卡片 | 低：每条指令占 150–230px | 复现截图 `docs/screenshots/v1100/before-*.png`，修复 |
| **B · 平面排版列表（选用）** | 单层表面 + 细分隔线；命令为等宽粗体、前缀翡翠色、参数次级色；示例无底色、以圆点分隔；别名/作用域为文字元信息；右侧安静复制按钮（图标+文字） | 命令成为第一视觉层，行高 70–120px，长参数在任意位置换行；帮助/配置两处完全一致 | **高**：390px 同屏可见 3–4 条指令 | **选用**，截图 `help-mobile-light.png`、`plugin-commands-mobile-light.png` |
| C · 终端代码块 | 保留深色/浅灰代码块，用等宽块展示命令 | 命令行氛围强，但长中文参数在 390px 断行后像破碎的色块，与纸面 shadcn 体系冲突 | 中 | 放弃 |

落地细节：

- `proRenderCmdItem` 统一输出「前缀 / 命令名 / 参数」三个内联 span，复制按钮使用 `copy` 图标 + `[data-copy-label]` 文案；`proCopyText` 支持保留图标并切换 `.is-copied`。
- 示例按钮无背景、无圆角填充，`hover` 改为翡翠色文字 + 下划线；示例间用 `·` 分隔（`aria-hidden` 装饰文本）。移动端把文字型按钮收紧到 32px，同时保留复制主按钮 40px 与全行可点。
- 帮助与指令复用同一组件；插件头和搜索/分类响应保持不变。帮助搜索预计算并缓存每条指令/插件的归一化 haystack（`WeakMap`），输入时只重建结果区。
- 修正弹层焦点陷阱选择器：`[href]` 会命中 SVG `<use href>` 导致 Tab 循环失效，改为 `a[href]`（同时更新 `ui_audit.mjs`）。
- 顺带修复帮助页吸顶条与滚动区 12px 顶部间隙露字：`top: -12px` 覆盖滚动容器 padding，实测吸顶条顶部与滚动视口顶部对齐（135.72px → 135.72px）。

### 2.2 管理与高级信息

| 方案 | 做法 | 问题/效果 | 结论 |
|---|---|---|---|
| A · 旧版纵向堆叠 | 权限白话直接 `join('')`、原始权限 chips、来源/体积 chips、三个按钮、灰盒说明 | 权限文本粘连无分隔；按钮换行不齐；说明每条都是灰底块 | 修复，见 `before-plugin-manage-*.png` |
| **B · 双栏信息面板（选用）** | 桌面两栏（能力清单 / 安装与维护），移动单栏；权限逐条带勾选图标，权限标识折叠进 `<details>`；安装元信息 chips 截断；维护按钮 `auto-fit` 等宽网格；说明去背景盒改项目符号列表 | 对齐、易扫读，按钮等宽等高；`ui_redesign_e2e` 与 `ui_v11_e2e` 选择器保持兼容 | **选用** |
| C · 表格化键值 | 全部字段表格展示 | 对齐但过重，与插件详情的轻量纸面不一致 | 放弃 |

### 2.3 批量管理

- 入口放在「我的功能」「发现新功能」标题右侧，普通状态不改变原有卡片行为，避免长按误触。
- 进入后每行左侧出现 22px 勾选框（整行可点，`role=checkbox` + `aria-checked`），已选行使用翡翠淡底；不可操作行（已安装且已最新/已锁版）降低透明度并保留点击解释。
- 底部悬浮操作栏固定在 Dock 上方（桌面底部居中），避免与列表滚动位置耦合；包含计数与提示、全选/取消全选、取消、主操作按钮（带数量，如「卸载所选（3）」）。
- 批量卸载/安装统一使用确认对话框与清单摘要，完成后原位刷新并退出批量模式；部分失败时保留失败项选中并提示原因。
- 选中态切换只做局部 DOM 更新（`syncBatchDom`），不重建列表节点；实测 100 次连续勾选共 18.3ms（**0.183 ms/次**），列表节点身份保持不变。

## 3. 性能与兼容实测

| 指标 | 实测 | 证据 |
|---|---:|---|
| 帮助指令搜索（40 次输入事件） | 中位 **0.9 ms**，P95 5.2 ms | `docs/performance/ui-v11.json` |
| 插件指令筛选（13 条指令，首次 → 预热后） | 首次 1.8 ms → 预热中位 **0.1 ms**（约 18×） | `docs/performance/ui-v11.json` |
| 批量勾选切换（100 次连续点击） | **0.183 ms/次**，DOM 节点复用 | `docs/performance/ui-v11.json` |
| 生产控制台冷就绪 / 暖就绪 | 236 ms / 156 ms | `docs/performance/console-11.0.1.json` |
| 生产切页 / 命令面板打开 / Dock 拖拽 | 68.5 ms / 41.5 ms / 1.095 ms/帧 | `docs/performance/console-11.0.1.json` |
| 对比度（46 状态） | **0 违规** | `docs/contrast-11.0.1.json` |
| 旧 WebView 兼容探测 | **20/20** | `docs/compat-legacy-11.0.1.json` |

新样式只使用语义令牌与纯 rgba 阴影，旧版 WebView 兼容层可继续接管颜色；`prefers-reduced-motion` 下批量栏入场与勾选过渡关闭。

## 4. 后端设计与性能

- **插件面向宿主的唯一更新入口**：新增 `system_update` 服务（需新权限 `system_update`，加入 proto `PERMISSIONS`）。动作 `status`（本地无网络）、`check`（TUF 刷新 + 远程 console/core）、`apply`（范围 `all/plugins/plugin/framework/console/core`，可选 `id`、`accept_major`、`include_console/include_core`、`restart_delay_ms`、`defer_self_secs`）、`rollback_core`；全局互斥锁串行，写审计 `system.update.apply`。
- **批量更新一次事务一次 reconcile**：`update::apply_many` 复用原有平台/协议/min_host/锁版/确认规则，先下载候选包，再通过 `pkg::install_batch_each` + `App::install_packages_batch` 共用一次文件锁、一次 config/state 落盘与一次 `rebuild_and_reconcile`，逐项返回成功/失败/跳过与原因；单包兼容路径 `update::apply` 直接委托。
- **更新插件自身**：`defer_id` 命中当前调用方包时先下载验签，回复发出后延迟 2 秒安装；若同时更新宿主核心，核心重启安排在约 5 秒后，给回复与自身更新留出窗口。
- **批量卸载**：`App::uninstall_packages` 在同一实例锁内逐项调用 `pkg::uninstall`，逐项记录失败，成功项共用一次 reconcile；HTTP `POST /api/plugins/batch`（`install|update|uninstall`，限制 1–256 项）统一审计。
- **核心更新延迟重启**：`coreupdate::apply_core_with_delay` 替换固定 1.2 秒，聊天指令触发时延迟 5 秒重启，保留健康检查与自动回滚。

## 5. 验收与证据

- `tests/update_plugin.py` **18/18**：聊天指令状态/检查/帮助、群成员拒绝、管理员名单与号主亲手消息放行、`!更新 插件 gif` 目录安装、未知插件提示、回滚报错、批量安装/卸载 API 与异常参数，以及 `scripts/ui_v11_e2e.mjs` **30/30**。
- `scripts/ui_v11_e2e.mjs` **30/30**：帮助/指令/管理信息/批量管理的真实 Chromium 校验（平面样式计算值、复制、搜索、双栏与等宽按钮、批量选择/全选/取消确认/卸载/安装/退出、零 JS 异常）。
- 回归：`tests/update.py` 14/14、`tests/plugins.py` 306/306、`tests/console_pro.py` 77/77、`tests/config_truth.py` 17/17、`tests/host_apis.py` 20/20、`tests/versions.py` 14/14、`tests/console.py` 通过、`cargo test -p acumen-host` 27 passed/6 ignored、proto 13 passed。
- 生产只读：`ui_prod_check` **38/38**、`ui_shadcn_e2e` **27/27**、`ui_usability_67_e2e` **23/23**、`ui_brand_home_e2e` **19/19**、`ui_v69_e2e` **26/26**、`ui_v10_e2e` **9/9**、`ui_compat_legacy` **20/20**、`ui_contrast_v6` **46 状态 0 违规**。
- 截图：`docs/screenshots/v1100/`（before-* 为 10.1.0 原版，其余为 11.0.1 最终样张）。
