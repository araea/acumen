# 知微 6.3.0 设计说明：指令前缀列表、GLES 推送台重做与单一配置面

## 0. 反馈 → 根因 → 方案

| 反馈 | 根因 | 6.3.0 结果 |
| --- | --- | --- |
| 系统设置「指令前缀」只能空格/逗号分隔手输，增删不便 | 数据模型在表单里被压成单个字符串，`settingsPayload` 再拆分；没有可点按的前缀实体、主前缀概念与即时校验 | 前缀升级为可管理列表：`prefix-list` 芯片 + 44px 删除键 + 「设为主」+ 输入框/添加按钮 + Enter 添加 + 常用前缀快捷添加 + 重复/超长/至少保留一个/上限 8 个的内联校验；保存仍写回 `command_prefix: string[]`。真实 Chromium：删除芯片中位 **0.3ms**（p95 0.6ms）。 |
| GLES 站点当时被误判为不需要令牌，却仍要求填写「只读令牌」（该判断错误，6.4.0 已恢复 Bearer 鉴权） | 早期站点鉴权逻辑遗留在 `Config.access_token`、`site.rs` 三个请求函数、`health` 门禁、`main` 调度门禁和两处表单里 | 彻底移除令牌字段、校验、Bearer 请求头、`token_set` 输出与文档/示例；面板 `normalize_draft` 顺手清理旧 `access_token` 键；`site.requests` 回归断言所有请求 `Authorization` 为空。 |
| GLES 订阅组/接收人配置可读性差、填写麻烦 | 每组把原始 target 文本、备注、启停、打印包、筛选 chips、开关全部平铺；新增筛选自定义用 `prompt()`；空组名只显示「订阅组 N」；入口没有视觉层级 | 推送台重做为 5 个标签页（总览/订阅与接收人/站点与推送/认领与查找/预览试发）+ 订阅组纸面卡片：组摘要胶囊（空组名自动显示「发给 王师傅」）、高可读接收人卡片（平台/群聊/私聊徽标 + 备注 + 显式 ID + 单独启停/打印包偏好/编辑）、M3 分段班次与形式、折叠筛选摘要、内联自定义添加、周期时刻芯片、删除与放弃的撤销 toast。新增接收人选择器底部弹层：最近会话/通讯录/群成员/手动填写四来源，打开即用。 |
| 面板里已能设置，配置页又重复显示一份，心智负担大 | GLES manifest 的 `config` 字段被控制台通用 `renderPluginSheet` 全量渲染，同一份设置在「插件详情 → 配置」和「GLES 推送台」出现两遍；面板资源页里还提供「中文设置」跳回重复表单 | manifest `panels[].manages_config = true`；控制台识别后不再渲染配置表单/配置工具栏/吸底保存栏/中文设置按钮，只保留单入口「配置与运行都在 GLES 推送台」卡片与打开按钮；「全部插件配置」卡片改为「面板内配置」并直达面板；面板 sheet 内 iframe 提升到 80dvh，作为唯一配置面。实测重复字段 **23 → 0**。 |
| 向下滑动 GLES 页面时，顶部区块与定位按钮重叠 | `.top` 是 sticky + 半透明毛玻璃，`.jump` 定位按钮仍是普通流，滚动时从 sticky 标题下方穿过并透出文字/按钮 | 移除独立 `.jump`，把标题栏与标签栏放进同一个 `.appbar` sticky 容器（94% 纸面 + 22px 毛玻璃，滚动后加分隔线与阴影），标签栏本身是水平可滑的 M3 标签；内容只在当前标签渲染。滚动 600px 实测：header top=0、tabs top=55=top bottom、重叠 **0px**，`elementFromPoint` 命中 `subs` 标签。 |

## 1. 规范与参考

- **Material 3 Expressive**：标签栏 segmented pill、纸面 tonal 层级、44px 触控/大圆角/状态层、空间动效曲线 `cubic-bezier(.2,0,0,1)` + 按压弹性；卡片与表单使用 tonal 表面而非重阴影堆叠。
- **Apple HIG**：底部 sheet 选择器（移动端 88dvh、桌面居中 84dvh）、返回/关闭与焦点恢复、`prefers-reduced-motion` 全尊重、安全区 `env(safe-area-inset-*)`、触控 44pt。
- **WCAG 2.2 AA**：正文/控件对比 ≥4.5:1、大字 ≥3:1；新增/改动的 44 个渲染状态（含 GLES 5 个标签、明暗、选择器弹层与展开筛选）实测 **0 违规**；所有新增按钮/输入/标签 ≥44px；焦点环 3px；语义 `role=tablist/tab/dialog`、`aria-selected`、`aria-pressed`、`aria-expanded`、`role=status/alert`；不依赖颜色单通道（徽标/文字/勾选/边框共同表达）。
- **工程约束**：零外部网络资源；控制台只监听回环；`res/console-src/` 单一前端源；GLES 资源页仍是单文件零依赖，无外部字体/脚本。

## 2. 关键设计 2–3 方案对比

完整可机读数据见 `docs/console-design-options-6.3.0.json`、`docs/performance/console-6.3.0.json`。

### 2.1 指令前缀管理

| 方案 | 交互 | 结论 |
| --- | --- | --- |
| A 保持单输入框逗号分隔 | 增删靠手改文本，重复/非法值只能保存时发现 | 拒绝：反馈根因 |
| B 标签芯片 + 添加输入框 + 删除/设为主 + 快捷添加（采用） | 点击/Enter 添加、一键删除、可设主前缀、内联校验、保存仍写回同一数组契约 | **采用**：真实 Chromium 删除芯片 0.3ms 中位/0.6ms p95；所有按钮/输入 ≥44px；与后端 `command_prefix` 数组完全同构，无需新 API |
| C 拖拽排序列表 | 可排序但实现重、移动端拖拽与滚动冲突 | 拒绝：主前缀已满足「第一种写法」需求，排序不是高频任务 |

### 2.2 GLES 订阅与接收人

| 方案 | 信息密度/可读性 | 结论 |
| --- | --- | --- |
| A 旧版单页平铺 | 所有字段和原始 target 同时可见，空组名不可识别，`prompt()` 添加筛选 | 拒绝：正是反馈根因 |
| B 标签页 + 订阅组卡片 + 可读接收人卡片 + 底部选择器（采用） | 顶部 5 标签一眼看到「总览/订阅/站点/认领/预览」；组摘要胶囊概括接收人/班次/内容/形式/筛选；接收人用平台徽标+名+ID 呈现，详情按需展开编辑；筛选折叠并给摘要；选择器支持最近/通讯录/群成员/手动 | **采用**：3 组/3 接收人/44 个 chip 在 390px 无横向溢出；picker 打开 18ms 可见；chip 切换 0.5ms 中位；38/38 真实 Chromium 交互断言通过 |
| C 每组一个多步向导 | 首次配置有引导，但日常改一个开关要进向导，路径深 | 拒绝：高频操作变成多步，违背高效 |

### 2.3 配置面去重

| 方案 | 重复配置 | 结论 |
| --- | --- | --- |
| A 配置表单与 GLES 面板并存（旧） | 23 个字段在两处可改，容易版本漂移 | 拒绝 |
| B `manages_config` 标记专用面板为唯一配置面（采用） | 控制台只显示说明卡与「打开 GLES 推送台」；面板 sheet 直接嵌入完整工作台；全部插件配置页直达面板 | **采用**：host 配置页 GLES 字段 0、无配置吸底栏、无「中文设置」；状态 API 同时暴露 `manages_config` 与完整 schema 供校验/CLI |
| C 把面板折叠进通用配置表单 | 需在通用 schema 重建分组/选择器/预览，重复实现 | 拒绝：维护两份 UI 与逻辑，违背第一性原理 |

### 2.4 吸顶布局

| 方案 | 重叠风险 | 结论 |
| --- | --- | --- |
| A sticky 标题 + 流式定位按钮（旧） | 定位条从半透明标题下穿过，观感重叠 | 拒绝 |
| B 标题与定位条都 sticky 但各自独立 | 高度/层叠需手工同步，内容滚入仍可能在缝里透出 | 拒绝 |
| C 单一 sticky `.appbar` 包住标题行 + 标签栏（采用） | 一个不透明层，标签栏不再是流式内容；内容从整体下方滚过，永不在层内重叠 | **采用**：滚动 600px 重叠 0px、按钮命中正确；旧 `.jump` 0 个 |

## 3. 细节与无障碍

- **前缀编辑器**：主前缀 chip 使用 primary-container 并带「主前缀」；其余可点「设为主」；删除最后一个时阻止并提示；无 `prompt()`/`confirm()` 的原生弹窗噪音（仅试发真实发送保留系统确认）。
- **订阅卡片**：组头包含可编辑组名、启用开关、删除按钮；摘要胶囊实时更新（空组名显示「发给 …」）；接收人卡片独立启停与打印包偏好，编辑态显示平台/格式即时解析；统计行显示已推/最近/待补/待合/延迟；删除组/接收人、放弃修改均有撤销 toast。
- **筛选**：折叠摘要显示「筛选：美辰 · 雾灯 · 排序单」；已选 chip 带勾选图标；清除链接、输入框+添加按钮完全替代 `prompt()`；`kinds` 仅排序单/配送单。
- **周期报告时刻**：隐藏字符串数组改为 time 输入 + 芯片删改，客户端先拦截 07:00–12:00 范围与重复/上限，后端仍做最终校验。
- **设置页全局表单**：连接（站点地址/轮询/指令范围）、提醒与报告、纸单与打印包分卡；布尔项改为带说明的整行开关卡片；形式/主题/范围使用分段控件；站点明确标注无需令牌。
- **移动端**：390px 无横向溢出；接收人控制区改为四列网格避免删除键孤立换行；底部保存栏只保留状态+两键；选择器为底部 sheet；标签栏可横滑且不遮挡标题。
- **动效**：标签切换 `panel-in` 200ms、sheet `sheet-in` 220ms、按压 scale(.97/.94)；减少动效时全部关闭。

## 4. 实测证据

- 真实 Chromium 交互：`docs/ui-settings-gles-6.3.0.json` **38/38**（前缀增删/设主/重复校验/保存持久化/撤销；GLES 配置去重与 iframe 唯一配置面；选择器/筛选/新建/删除撤销/周期时刻/分段/预览/放弃修改/桌面暗色/零 JS 异常）。
- 触摸回归：`docs/gles-touch-6.3.0.json` **20/20**（390px 44px 目标、吸顶不重叠、选择器开合、chip/开关触摸切换、自检、暗色）。
- 对比度：`docs/contrast-6.3.0.json` **44 状态 0 违规**（控制台 13+ 页面 × 明暗 + GLES 5 标签/选择器 × 明暗 + 配置弹层）。
- 性能：`docs/performance/console-6.3.0.json`（前缀删除 0.3ms 中位；GLES chip 0.5ms 中位；标签切换 2.7ms 中位；picker 18.3ms 可见；滚动重叠 0px；重复配置字段 23→0；schema 令牌字段 0）。
- 功能回归：`cargo test --locked --offline --workspace` 全过（gles 61、host 21 等）；`tests/gles.py` **135/135**；`tests/features.py`、`tests/console.py`、`tests/console_pro.py` 92/92、`tests/plugins.py` 306/306、`tests/host_apis.py`、`tests/config_truth.py` 全过；`tests/gles_cards.py` 卡片视觉回归保持。
- 样张：`docs/screenshots/v630/`。

## 5. 主要文件

- 宿主/控制台：`res/console-src/app.js`、`res/console-src/studio.css`、`res/console-src/sw.js`、`res/console/index.html`、`res/console/`（构建产物）、`crates/proto/src/manifest_types.rs`、`crates/host/Cargo.toml`。
- GLES：`crates/plugins/gles/src/{config,site,panel,paper,main,commands}.rs`、`crates/plugins/gles/manifest.json`、`crates/plugins/gles/res/gles.html`、`crates/plugins/gles/Cargo.toml`。
- 测试/工具：`tests/gles.py`、`tests/features.py`、`tests/plugins.py`、`scripts/ui_gles_touch.mjs`、`scripts/ui_settings_gles_e2e.mjs`、`scripts/ui_contrast_v6.mjs`、`scripts/ui_v6_e2e.mjs`。
