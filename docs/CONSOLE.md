# 知微 Web 控制台（12.4.3 · Lumen 澄明）

# 知微 Web 控制台（12.7.0）

## 12.7.0 更新：筛选语义、GLES 面板卡片、供应商管理与 Cookie 双向联动

- **功能筛选重命名**：六类改为「AI 与模型 / 聊天玩法 / 群务管理 / 图片与视频 / 资讯与提醒 / 系统与工具」，移动端短标签同步；GLES 归入「资讯与提醒」。帮助分类、功能库分组、配置索引共用同一映射。
- **GLES 面板卡片修复**：面板页签的「配置与运行都在这里」状态标签不再被 `.row-title > span:first-child` 误裁切或压缩，说明可完整换行显示；390px 按钮独占整行；配置页卡片补齐图标与间距。
- **OAI 供应商管理**：参照 Magpie 工作流新增添加预置/自定义供应商、保存并拉取模型、编辑留空保留密钥、测试、模型标签设为默认、移除引用保护与配置文件项隐藏/恢复；密钥只写插件数据目录 0600 `config.json`，响应/DOM/审计不回显。
- **B 站 Cookie 双向联动**：`ConfigField.sync_group` 声明同组密钥字段；`POST /api/plugins/{id}/config/sync-field` 支持 `direction=pull|push|auto`（默认 pull 向后兼容）；配置字段下方恢复一键同步按钮，按两边配置状态显示「从视频解析同步」「同步到视频解析」「从点歌同步」「同步到点歌」。
- **验证**：`tests/config_truth.py` 25/25、`tests/cookie_sync.py` 23/23、`tests/ui_v13.py` 20/20、`tests/console.py`（浮层 89/89 + 综合审计 125/125）、`tests/ui_v12.py` 19/19；证据 `docs/design-12.7.0.md`、`docs/ui-v13-results.json`。

## 12.4.3 更新：自动重试失败原因可解释

- 失败回执 `receiptReason` 新增三类原因与处理建议：**自动重试未能完成**（`自动重试时文件已不存在 / 载荷损坏 / 缺少文件信息 / 路径越界 / 原文件为空 / 自动重试前保存文件失败`）、**自动重试上传失败**、**自动重试已用尽**（`自动重试 N 次后仍未发出`）；规则优先于 `session_stabilizing` 与 HTTP 5xx 兜底，旧记录升级后即刻按真实原因显示（不再把本地重试中断说成「平台明确返回了失败」）。
- 对应宿主改动：自动重试文件由宿主重试区保留并在终态回收、重试单飞，详见 `docs/design-12.4.3.md` 与 `docs/RELEASE.md`。
- **验证**：`tests/console.py` 全过（浮层 89/89 + 综合审计 125/125）；`tests/ui_v12.py` 19/19；生产只读巡检 **37/37**（`docs/prod-ui-results-12.4.3.json`）；云端核验 43/43。

## 12.4.2 更新：浮层布局居中、动效零残留、运行时清理回收

- **「忽略全部」确认弹窗居中**：修复 `.dialog` 以 `transform: translate(-50%,-50%)` 居中、却被 `popIn ... both` 结束帧 `transform:none` 永久覆盖导致偏右并被手机右缘裁切的问题（390px 中心误差 179.4px / 右侧裁切 163.8px → 0px）。确认框、选择器、命令面板（桌面）统一为四边约束 + `margin:auto` + `height:fit-content` 的布局居中，宽高考虑安全区与 `dvh` 回退，弹窗可滚动且 `overscroll-behavior: contain`。
- **同源浮层**：Toast（`.toast`）、批量操作栏（`.batch-bar`）、回到最新（`.log-jump`）改为布局居中，桌面按侧栏宽度 76/248px 在内容区居中；所有入场动画移除 `fill-mode: both`，`.page` 不再以 identity matrix 劫持 fixed 子元素；日志页无新行时不再重复显示「回到最新」。
- **运行时与焦点**：`runtime.js` 修复 `useEffect` 清理函数保存键（`job.hook.cleanup`），使所有清理函数真正执行；确认框首次焦点落在「取消」，Tab 循环，Esc/遮罩/取消关闭后焦点归还触发按钮，`aria-describedby` 仅在存在正文时输出；命令面板关闭恢复 `#app` 的 `inert`。
- **验证**：`scripts/ui_overlay_e2e.mjs` **89/89**（真实 Chromium：弹窗三端入场中/静止几何、语义、焦点、焦点陷阱、三种关闭与焦点归还、端到端全部忽略及 Toast；选择器/命令面板/Toast/批量栏/回到最新居中）；`tests/console.py` 全过（浮层 89/89 + 综合审计 125/125）；生产只读巡检 **37/37**（新增 `dialog_centered_mobile`）与生产弹窗几何实测（`docs/prod-dialog-geometry-12.4.2.json`，360×640 与 390×844 中心误差 ≤0.01px、左右边距 16px、`transform:none`）。设计记录 `docs/design-12.4.2.md`、三方案对比 `docs/design-12.4.2-compare.json`、截图 `docs/screenshots/v1242/`。

## 12.2.0 更新：零闪烁指令复制、全平铺筛选器、保留键清理与翡翠明眸 Logo

- **指令复制修复（运行时根因）**：`res/console-src/src/core/runtime.js` 的 `normKids` 现在对已挂载的 vnode 调用 `remount()` 克隆独立节点，避免函数组件重渲染透传 `props.children` 时 `patchVnode(old, new)` 遇到 `old === new` 把节点标死并在下一轮重复插入 DOM；点击指令/示例/别名复制后文本与节点数恒定，不再闪烁或叠加。`PluginSheet` 初始页签 effect 等待 `pkg` 就绪，消除深链空指针。
- **配置工作台**：删除 `ExtraKeys`「其他保留的配置键」JSON 展示与 `legacyHidden`；未知键原样保留。7 个插件 84 个废弃历史键经 `remove_keys` 清理。
- **功能页与全站筛选**：`.section-chips` 移动 4 列等宽网格（桌面带图标 wrap）＋ `.status-strip` 数字统计条（5 格，点选筛选，随用途/搜索联动）；排序移入 `.lib-count` 行；发现页空态隐藏筛选。`help-cats`、`ev-type-chips`、`scope-quick`、`fail-reasons` 全部 wrap；`cfg-locator` 桌面 wrap、移动端 `分区 ▾` 下拉；任务页删除重复状态行。`PageHead` 结构改为 `.page-head-top`（标题 + `.page-head-actions` 同行）与整行 `.page-sub`。
- **品牌资产**：`scripts/make-icons.py` 生成 `#007650` 翡翠底 + `#F7FEFA` 明眸 + `#A7F3D0` 瞳/芽的平涂图标家族（18 处产物含 sprite 与宿主 `FALLBACK_HTML` 自动同步，`--check` 18/18）。
- **验证**：`tests/ui_v12.py` 19/19、`scripts/ui_v12_audit.mjs` 124/124、`ui_prod_check.mjs` 见 RELEASE、`cargo test -p acumen-host` 28 passed / 6 ignored。设计记录 `docs/design-12.2.0.md`，对比数据 `docs/design-12.2.0-compare.json`，基准 `docs/performance/console-12.2.0.json`，截图 `docs/screenshots/v1220/`。

# 知微 Web 控制台（12.0.1 · Lumen 澄明精修）

## 12.0.1 更新：Logo/PWA 资产统一、回执与页头排版、长列表与后台轮询优化

- **统一品牌资产**：`scripts/make-icons.py` 重绘「明眸微芽」标志（深墨蓝渐变底 `#273443→#16232d→#0a1118`、径向翡翠光晕、种子叠加光晕与高光、双层嫩芽、右下微星），同一生成源同步导航内联 `#i-logo`、`icon.svg`、16px 像素网格 favicon、32/192/512 PNG、maskable 192/512 与 SVG、monochrome 512 与 SVG、Apple Touch Icon 及 `manifest.webmanifest` 内容哈希（`make-icons.py --check` 16/16）；`res/console-src/index.html`、`res/console-src/sprite.html` 与宿主兜底页 `FALLBACK_HTML` 同步新标志与配色。
- **未送达回执与页头排版**：`.rc-actions` 右对齐并以分隔线独立成区，移动端 2 列等宽网格（奇数末项整行），≤759px 判定操作行占满并对齐正文缩进；回执卡按警告/错误类别显示左侧 3px 状态色条；`.page-head` 操作行在 ≤520px 自动换行并右对齐，处理按钮不再偏左。
- **性能与移动体验**：记忆、任务、回执、事件四类长列表启用 `content-visibility: auto` 与 116px 占位高度，接近视口才参与布局绘制；`@media (hover: none)` 关闭桌面 hover 位移与阴影；`res/console-src/src/core/data.js` 状态轮询由 `setInterval` 改为可暂停的 `setTimeout` 链，页面进入后台停止唤醒，回到前台立即刷新并恢复节奏。
- **验证**：`tests/ui_v12.py` 19/19、`make-icons.py --check` 16/16、`make-console-tokens.py --check` 通过、生产只读巡检 `scripts/ui_prod_check.mjs` 36/36（`docs/prod-ui-results-12.0.1.json`）、`tests/ui_prod_check.py` 通过；包体 `console.css` 105,639 B（gzip 19,709 B）、`app.js` 408,466 B（gzip 120,903 B）、`theme.js` 9,398 B（gzip 4,373 B）。

# 归档：知微 Web 控制台（12.0.0 · Lumen 澄明）

## 12.0.0 更新：Lumen 澄明设计系统、零依赖运行时与 100× 级交互跃升

- **Lumen 澄明设计系统**（`res/console-src/theme.js` v6 + `styles/tokens.css` 生成段）：OKLCH 语义令牌引擎输出 3 张纸面（晨白/暖纸/雾蓝）× 3 档强调风格（鲜明/平衡/克制）× 6 枚预设种子（翡翠/玄墨/湛蓝/鸢尾/绯红/琥珀）+ 自选/图片取色 × 明暗 × 对比度（跟随系统/增强）。引擎内置多轮 `ensureContrast` 约束，360 个令牌组合 × 38 组前景背景配对（13,680 次断言）全部 ≥ 4.5:1（最低 4.55:1，`docs/theme-contrast-12.0.0.json`）；真实 Chromium 47 个页面/弹层状态、13,460 个文本节点 0 违规。排版令牌（UI/Display/Mono 字体栈、9 级字阶、4px 间隔、同心圆角 6→28px、四级层深、弹簧/缓出曲线）、字号三档、行距（1.5/1.62/1.8）、版心（980/1180/1340px）与 `?theme=light|dark` 临时预览（不污染持久化偏好）。首帧前内联脚本贴回缓存配色，切换主题走 View Transition 圆形揭示（减少动效直切）。
- **外壳与信息架构**：桌面 ≥1000px 248px 侧栏（导航 + 工具 + 版本页脚），760–999px 76px 图标轨，<760px 底部悬浮胶囊 Dock（5 项、跟手横滑预览与切换）；顶栏桌面把命令面板入口左置、页面标题只由各页 `PageHead` 承担（去除重复标题），移动端保留品牌与 44px 工具键；二级页统一返回键与 `Alt+←/→`、主页面横滑手势；`?tab= &plugin= &panel= &view=help &catalog= &sticker=` 全量深链，弹层入栈与返回键闭环，未保存草稿离开前拦截并给出变更摘要。
- **前端架构重写（零依赖）**：删除旧 15 层 CSS 与 739KB 单文件 `app.js`，改为 `res/console-src/src/` 模块化源码（core/runtime/store/router/api/appearance/data、domain/schema/events/actions/receipts、ui/primitives/overlays/palette/cmd/icons、pages/* 共 15 页与弹层）与 7 层 CSS（tokens/base/components/shell/overlay/pages/compat 合并为单文件 `console.css`）。自研极简运行时（约 480 行：`h`/Fragment/keyed diff/事件委托到元素级 store/hooks 全套/微任务批处理/memo/ref 对象支持/受控输入 lateProps）；`useStore` 切片订阅；命令面板、帮助、插件配置、目录、面板、选择器、确认/提示/灯箱均为统一弹层体系并带焦点陷阱。
- **页面与交互**：首页 Hero 在岗卡 + 待办提醒 + 2×2/4 列快捷入口 + 最近与常用 + 机器人账号（头像走宿主同源代理 `/api/avatar`，不直连外源）+ 实时动态；功能库 memo 行 + 预计算检索词 + 批量悬浮栏；插件配置工作台（schema 领域逻辑、全部专用控件、吸顶工具栏、分区索引、未保存/差异对比/放弃/保存撤销）；实时日志系统日志 800 行零重建筛选（DOM `hidden` 切换）+ 事件流人话化（分段式渐进渲染 36 行/帧、逐词高亮走 DOM 级改写不重建行）；记忆搜索、任务/恢复（回执解释与分组）、设置四分区与目录选择器、外观实时预览、OAI 专页、群聊搭话、更新与版本、审计、备份差异、帮助与指令速查、命令面板。全部列表筛选预缓存 NFKC WeakMap 检索串。
- **视觉与可访问性**：24px 卡片 / 12px 控件 / 胶囊 chip、无衬线字阶与等宽读数、发丝分隔线替代嵌套卡片；所有文本对比度经渲染态审计（47 状态 0 违规）；44px 触控目标、`:focus-visible` 可见环、`aria-current/selected/expanded/live`、焦点陷阱与焦点归还、`prefers-reduced-motion` 全局降级、跳过正文链接与语义地标（`header/nav/main/aside`）。
- **性能**：`console.css` 478,308→104,248 B（gzip 75,927→19,341 B，−74.5%）；`app.js` 550,928→408,291 B（gzip 157,328→120,862 B）+ 删除 `workspace.js`，`theme.js` 按需懒加载 9,398 B；冷传输 1,114→581 KB、请求 11→10；生产/夹具基准见 `docs/performance/console-12.0.0.json` 与 `docs/design-12.0.0.md`。
- **构建与清理**：`scripts/build_console.mjs` 重写（读 `crates/host/Cargo.toml` 版本 → esbuild IIFE ES2017 压缩、`--define:__VERSION__`、CSS 按层合并、样式/脚本注入版本、图标与 manifest 内容哈希、sprite 注入、SW 版本同步；`ACUMEN_CONSOLE_DEBUG=1` 可出未压缩剖析构建）；`scripts/make-console-tokens.py` 从 `theme.js` 生成 `styles/tokens.css`；`scripts/make-icons.py --check` 16/16；删除 17 个旧源文件与 29 个旧版 UI 测试脚本，新增 `scripts/ui_v12_audit.mjs`、`ui_v12_compare.mjs`、`ui_v12_shots.mjs`、`theme_contrast_v12.mjs`、`bench_ui.mjs`，重写 `ui_prod_check.mjs`（36 项只读巡检，私有管道 CDP、拦截非只读/跨源请求、仅输出布尔）。
- **验证**：`scripts/ui_v12_audit.mjs` **125/125**（60 个页面×端×主题组合零溢出/零异常、47 个对比度状态 13,460 文本节点 0 违规、17 项真实交互）；`scripts/ui_prod_check.mjs` 夹具 **36/36** 且 `tests/ui_prod_check.py`（合成夹具、写入拦截、异常脱敏、输出不泄漏私有值）通过；三方向实测对比 `docs/design-12.0.0-compare.json` 与 `docs/screenshots/v1200/`；详细设计与对比见 `docs/design-12.0.0.md`。

# 归档：知微 Web 控制台（11.0.1）

## 11.0.1 更新：指令速查/帮助重排、管理与高级信息、批量管理

- **指令平面列表**：配置页「指令速查」与「帮助与指令」去嵌套灰底代码块/示例块；命令三色层次（前缀翡翠/命令粗体/参数次级），示例以 `·` 分隔并可点按复制，右侧图标复制按钮原位显示「已复制」；搜索预缓存归一化索引；吸顶条补齐 12px 滚动间隙；焦点陷阱改为 `a[href]` 不再命中 SVG `<use>`。
- **管理与高级信息**：桌面双栏/移动单栏；能力清单逐条勾选图标（`perm-item` 保持兼容）、原始权限折叠；安装信息 chips、维护按钮 `auto-fit` 等宽网格；使用说明去灰底盒；`.plugin-manage` 仍默认折叠。
- **批量管理**：已安装/发现页 `批量管理` 入口 → 勾选行（`role=checkbox`/`aria-checked`）+ 底部悬浮栏（计数提示、全选/取消、取消、带数量主操作）+ 确认清单；选中切换仅局部更新 DOM（0.183 ms/次）；批量卸载/安装/更新统一走 `POST /api/plugins/batch`。
- **验证**：`scripts/ui_v11_e2e.mjs` 30/30、`ui_prod_check` 38/38、`ui_shadcn_e2e` 27/27、`ui_usability_67_e2e` 23/23、`ui_brand_home_e2e` 19/19、`ui_v69_e2e` 26/26、`ui_contrast_v6` 46 状态 0 违规、`ui_compat_legacy` 20/20；详见 `docs/design-11.0.1.md`。

# 归档：知微 Web 控制台（10.1.0）

## 9.0.0 更新：配置导航与回到顶部、OAI 专页修复、明眸微芽 Logo、Cookie 一键同步与图标居中

- **OAI 专页导航**：修复从插件配置弹层点击「打开 AI 供应商专页」无效（异步 `history.back()` + `popstate` 把页签切回旧页）；弹层直达页签改用 `replaceState`，返回键不再回到旧弹层。
- **配置定位系统**：移动端吸顶两行（搜索/只看已修改 + 横向分区定位条/顶部/进度线），桌面左侧 sticky 分区索引加顶部按钮；滚过 260px 出现 44px 浮动「顶部」；滚动高亮基于缓存偏移 + rAF，仅变化时写 DOM；筛选/展开高级设置/resize 自动重算偏移。
- **B 站 Cookie 一键同步**：`ConfigField.sync_from` 声明式来源；宿主 `POST /api/plugins/{id}/config/sync-field` 只在密钥字段间服务端同步并保存，响应/审计不回显密钥；点歌配置显示来源状态、一键同步、重复同步幂等与缺源「去配置视频解析」。
- **Logo 与 PWA**：Zinc + 单一翡翠「明眸微芽」新 Logo（眼睛 + 种子瞳孔 + 嫩芽），主体占 icon 59.1% / maskable 50.8%（旧 68.1% / 57.2%），16px 独立像素网格；`make-icons.py` 同步 16 项资产与 manifest/HTML 内容哈希，OAI 卡片同源（oai 2.2.0，卡片色板同步 Zinc + 翡翠）。
- **运行状态空态**：绿色状态图标与文案块垂直居中对齐（误差 0.01px）。
- **缓存与精简**：SW 升 `acumen-console-9.0.0` 与外壳 `?v=9.0.0`，移除未使用的 `sprout.svg` 与 `.home-lead` 死样式；`console.css` raw 443,546 B / gzip 70,736 B。
- **性能**：1200 段长配置滚动定位微基准 7.997→0.061 ms/帧（**131.5×**）；真实 OAI 配置筛选中位 1.5ms、跳转 3.2ms、回顶 handler 1.4–4.3ms。
- **验收**：`ui_v9_e2e` 19/19、`cookie_sync.py` 16/16、`ui_shadcn_e2e` 27/27、`ui_usability_67_e2e` 23/23、`ui_v69_e2e` 26/26、`ui_brand_home_e2e` 19/19、`ui_audit` 42/42、`ui_contrast_v6` 46 状态 0 违规、`tests/console_pro.py` 86/86、`tests/plugins.py` 306/306、`tests/redesign.py` 60/60。

## 6.9.0 更新：技术详情保活、微芽气泡 Logo、晨光在岗卡、紧凑徽标与放射灯主题开关

- **技术详情不再自动收起**：恢复页/任务页轮询更新改为 `data-mkey` keyed DOM morph，稳定 `data-dkey` 记录并恢复所有 `<details>` 展开状态（含已忽略历史/已停止核对、设置范围折叠、高级诊断）；同一回执/任务卡片节点、焦点、滚动位置与文本选择保持不变，失败区轮询子节点增删为 0。`tests/ui_v69_e2e.mjs` 覆盖跨轮询/收起保持/跨页面返回/历史折叠/任务详情。
- **微芽气泡 Logo 与 PWA 一致**：`scripts/make-icons.py` 新母题 = 紫靛渐变圆角砖 + 白色 -7° 对话气泡（双胶囊眼负形）+ 薄荷嫩芽，16px 独立整数像素网格；同步内联 `#i-logo`、favicon/192/512/maskable/monochrome/apple-touch/shortcut 与 `manifest.webmanifest`。图标与 manifest 链接全部内容哈希；宿主 manifest `private, no-cache`；SW 6.9.0 清理旧缓存且 manifest 网络优先。oai 1.15.0 卡片 Logo 与 WebUI 同源。
- **首页在岗卡**：浅色「晨光纸面」`#fbfbfa` + 暖琥珀/翡翠双柔光与极轻点阵；深色抬升石墨 `#17171b`，不再固定纯黑；按钮/指标/文字令牌化，对比度 16.26 / 6.97 / 16.26。
- **顶部徽标**：44px 透明按钮热区内置 24px 高胶囊（999px 圆角 + 状态点 + 语义错误/警告容器）；有徽标的非首页移动端品牌文字让位，Logo 仍 ≥44px 首页入口。
- **主题开关**：顶栏 `#btn-theme` 使用 Magic UI 百分比 `clip-path` 圆形 View Transition（修复 Chrome 高 DPR 首帧错位）+ Kokonut 日月形变；460ms 径向揭示，减少动效/无 API 瞬时切换；`appearance.setMode` 同步本地与宿主偏好。
- **验收**：`ui_v69_e2e` 26/26、`ui_shadcn_e2e` 27/27、`ui_brand_home_e2e` 19/19、`ui_usability_67_e2e` 23/23、`ui_contrast_v6` 46 状态 0 违规、生产 `ui_prod_check` 37/37、`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`update_assets.py` 22/22、`cargo test -p acumen-host` 21 passed/6 ignored、`acumen-oai` 18 passed、`make-icons.py --check` 16/16；`console.css.gz` 70,061 B、`app.js.gz` 155,733 B；证据 `docs/design-6.9.0.md`、`docs/console-design-options-6.9.0.json`、`docs/performance/details-morph-6.9.0.json`、`docs/screenshots/v690/`。


## 6.8.0 更新：Acumen A 品牌重构与左上角回首页

- **回首页入口**：`#brand-home` 补齐点击逻辑（图标/名称子元素点击、关闭弹层/脏检查、回顶、URL 同步、按下反馈）；桌面 ≥1080px 新增侧栏刊头 `#side-brand-home`（logo + 知微 + ACUMEN + 在线状态），顶栏重复品牌隐藏、`#topbar-title` 常显当前页名；平板与移动继续用顶栏品牌。
- **Acumen A · 种子 Logo**：几何 A + 翡翠种子圆点，3 个矢量元素 / 925–994 B；`make-icons.py` 同步 16 项图标（含 16px 像素网格 favicon、maskable 0.864 安全缩放、monochrome 透明底、apple 0.95），manifest 与 HTML 内容哈希自动更新；`scripts/make-icons.py --check` 16/16。
- **首页快照缓存**：home/installed/available/config/updates 离开时保存 `.page` 节点，返回 sig 一致即 `replaceChildren`；空闲/悬停/聚焦/触摸预热首页；`animatePageEnter`/导航胶囊/焦点迁移减少同步布局；`ui_brand_home_e2e` 19/19，生产点击 handler 6.5ms、冷直达 10.3ms。
- **密度修复**：在 `usability.css` 最终层恢复插件卡片 `.task-copy small` 两行截断，长摘要不再把卡片撑到 155px。
- **验收**：`ui_shadcn_e2e` 27/27、`ui_contrast_v6` 46 状态 0 违规、`ui_usability_67_e2e` 23/23、`ui_prod_check` 32/32、`tests/console.py` 111/111、`tests/console_pro.py` 86/86、`cargo test -p acumen-host` 21 passed/6 ignored；`console.css.gz` 68,905 B、`app.js.gz` 153,895 B；设计对比 `docs/design-6.8.0.md`、`docs/console-design-options-6.8.0.json`。


## 6.7.0 更新：排版精修与全站分页手势

- **功能页筛选**：`.filter-panel` 收口为 12px 卡片；移动端用途/快速筛选 3 列等宽 44px 网格（桌面两列 + 全宽底栏），摘要显示「全部用途 · 全部状态 · 排序方式」，排序/清除归位底栏；筛选原位显隐与节点保留不变。
- **最近使用**：补齐 2×2（移动）/ 4 等分（桌面）网格，卡片 44px、图标 28px、文本省略，标题与提示左右对齐。
- **后台任务**：删除「展开全部/收起任务」，改为 24 条渐进追加「再显示 24 条 · 剩余 N 条」（不跳滚动）；任务单列对齐行（状态/标题/时间），指标 3×2（桌面 6 列）、状态筛选 3×2 等宽带计数；移除错配 `content-visibility` 占位。
- **配置工作台**：新增 `res/console-src/usability.css` 最终层：总开关/布尔行强制横向对齐，嵌套对象字段卡片化（桌面双列/宽字段整行），去除固定对象重复标题与「添加子项」，隐藏键名标记；模板 textarea 自适应高度，说法卡片紧凑；配图空态横向压缩；保存栏移动端 ≤64px；重置按钮只随脏状态显示。
- **分页手势**：统一序列 `首页 → 已安装 → 发现新功能 → 记忆 → 任务 → 设置` 循环；已安装右滑=首页、左滑=发现，发现左滑=记忆、右滑=已安装；设置四分区左右滑切换（首尾接任务/首页）；跟手位移 + 预览（中途反向实时翻转，取消回弹），`Alt+←/→` 等价。
- **验收**：`ui_usability_67_e2e` 23/23、`ui_shadcn_e2e` 27/27、`ui_contrast_v6` 46 状态 0 违规、`ui_prod_check` 30/30、`console.py` 111/111、`console_pro.py` 86/86、`cargo test -p acumen-host` 21 passed/6 ignored；`console.css.gz` 67,977 B、`app.js.gz` 152,905 B。


## 6.6.0 更新：四项 WebUI 修复与配置工作台

- **命令面板**：移动端改为贴合内容的底部浮层（`top:auto` + `height:auto`，列表 `flex:0 1 auto` 内滚动），彻底移除列表下方大片空白；桌面/移动端共用 shadcn 浮层阴影与边框。
- **外观与主题**：删除页首「以 shadcn/ui 为底座」说明；明暗模式使用既有太阳/月亮图标。
- **首页在岗卡**：移除右侧小尺寸艺术 Logo，文案/操作/三列指标单列全宽；保留 Zinc 950 径向翡翠光与点阵纹理。
- **插件配置工作台**：`cfg-nav` 回归文档流，唯一 sticky 工具栏位于弹层滚动区顶部（全宽遮罩+模糊+底边线），与定位器零重叠；分区跳转按工具栏实测高度偏移；插件头部去重压缩、字段 34px 桌面密度、隐藏态重置不占位；嵌套对象字段桌面双列网格；模板变量 chips 与分段控件单行横滑；修复 `warn.mode` 枚举渲染。配置索引改紧凑双列卡片；`全部插件配置` 页同屏容纳更多功能。
- **性能与验收**：`ui_shadcn_e2e` 27/27、`ui_contrast_v6` 46 状态 0 违规、`ui_prod_check` 30/30、`console.py` 111/111、`console_pro.py` 86/86；首页就绪 146ms、主题切换 34ms、切页 430ms；`console.css.gz` 64,752 B。

# 知微 Web 控制台（6.5.0）

## 6.5.0 shadcn/ui 设计系统

- 最终视觉与组件层：`res/console-src/shadcn.css`（new-york 语义令牌、Radix 数据属性选择器、零 React/Tailwind 运行时依赖）；主题引擎 `theme.js` v5 与 `scripts/make-console-tokens.py` 生成 `tokens.css` 默认牌面（Neutral / 玄墨 / 平衡）。
- 壳：桌面 216px 侧栏（780–1079px 为 64px 图标轨）、56px 顶栏；移动 58px 纯图标浮层 Dock（primary 指示器、横滑预览/切换）；页面最大宽度仍由 `--zw-content-max` 控制。
- 组件：Card 12px / 控件 8px / 浮层 16px；Button（default/primary、outline、ghost、destructive，移动端 ≥44px）；Input/Select/Textarea（8px 描边 + 翡翠焦点环）；Tabs/Segmented 使用 muted 轨道 + card 滑块；Badge/Chip 6px 语义色；Switch 38×22；Dialog/Sheet/Command 使用统一遮罩、圆角与阴影。
- 首页：深色 Zinc 950 Hero（新芽芯片雷达艺术图 + 三列指标 + 细线分隔）、四枚中性快捷卡、最近功能/账号列表、终端式实时动态；登录态与状态色保持语义。
- 外观页：基底 Neutral/Stone/Slate、强调风格 鲜明/平衡/克制、强调色 玄墨/翡翠/湛蓝/鸢尾/绯红；宽屏 sticky 双栏预览；自定义与旧版默认迁移到 `#18181b`；`localStorage` 键与持久化保持兼容（engine 5）。
- 性能：CSS 构建顺序 `tokens/app/pro/workspace/library/editor/ui/logs/studio/shadcn`；已删除 `dock/expressive/polish/redesign/refine` 五层历史文件；`console.css` gzip 约 62 KB（62,338 B）；`theme.js` 仅外观页懒加载。构建 `node scripts/build_console.mjs`。
- 验收脚本：`scripts/ui_shadcn_e2e.mjs`（23 项）、`scripts/ui_audit.mjs`、`scripts/ui_contrast_v6.mjs`（46 状态）、`scripts/ui_prod_check.mjs`（30 项）；图标/令牌 `scripts/make-icons.py --check`、`scripts/make-console-tokens.py --check`。
- GLES 推送台（插件 gles 2.4.1）：`crates/plugins/gles/res/gles.html` 独立页面同步 shadcn 令牌与组件视觉；资源摘要随重新签名的 2.4.1 包发布。

# 知微 Web 控制台（6.4.0）

## 6.4.0 更新：无侧栏「克制」外壳、纯合成器底部导航与 GLES 令牌恢复

- **无侧栏外壳**：移除左侧抽屉、遮罩、顶栏菜单键与 Alt+M；Dock 的 5 个主页面成为唯一一级导航，首页右滑环绕到设置、其余主页面左右滑循环；设置内提供「工具与记录」7 项入口（更新与版本、运行状态与消息送达、实时日志、全部插件配置、审计记录、配置备份、安装本地插件包），设置页同时移除 `instance_name` 表单（后端字段保留）。
- **底部导航**：向下滚动只对整条 Dock 做 `scale(.9)` 合成器缩放，激活胶囊不再每帧读取布局；点击远跳按距离 200–320ms 单调位移无过冲，横滑拖动缓存几何指标、胶囊始终居中在激活项内。`prefers-reduced-motion` 下 Dock/筛选/工具入口过渡为 0s。
- **功能页筛选**：只保留顶部一个 `N 项` 总数徽标，移除页签/分组/每个 chip 的重复计数；用途与快速筛选胶囊自动换行，排序与清除筛选收进筛选面板底部；保留原位显隐不重建节点。
- **GLES 推送台**：恢复「只读令牌」密码输入（留空不修改、Bearer/api_token 提示、未设置错误态）与健康检查提示；令牌属于宿主 secret，只读接口不回显明文；`overview` 返回 `token_set`。
- **触控与无障碍**：`.recent-chip` 恢复 44px 最小高度；对比度 46 状态 0 违规；真实 Chromium `ui_refine_e2e` 28/28、`ui_v6_e2e` 19/19、`ui_settings_gles_e2e` 38/38、`ui_gles_touch` 20/20。

## 6.3.0 更新：指令前缀列表、GLES 单一配置面与推送台重做

- **指令前缀列表管理**：系统设置「名称与指令」由逗号分隔输入框升级为芯片列表——44px 删除键、主前缀标识与「设为主」、输入框+添加按钮、Enter 添加、常用前缀快捷添加、重复/超长/至少保留一个/上限 8 个的内联校验；数据仍直接写回 `command_prefix: string[]`；删除芯片中位 0.3ms。
- **GLES 配置单一入口**：manifest `panels[].manages_config = true`；插件详情不再渲染配置工具栏/23 个字段/吸底保存栏/「中文设置」，改为说明卡「配置与运行都在 GLES 推送台」；「全部插件配置」卡片显示「面板内配置」并直达面板；面板 sheet iframe 提升至 80dvh 作为唯一配置面。
- **GLES 2.2.0 推送台**（其中移除只读令牌已于 6.4.0 恢复）：无字段/无 Bearer/无门禁；5 标签页（总览/订阅与接收人/站点与推送/认领与查找/预览试发）；sticky appbar 合并标题行与标签栏（滚动重叠 0px，旧定位按钮取消）；订阅组可读摘要胶囊与接收人卡片（平台徽标/名/ID/启停/打印包/编辑/统计）；四来源接收人选择器底部弹层（最近/通讯录/群成员/手动）；折叠筛选摘要与内联自定义添加；周期时刻芯片；撤销 toast 与分段控件。
- **验收**：`tests/console_pro.py` 92/92、`tests/gles.py` 135/135、`tests/plugins.py` 306/306、`tests/features.py`/`tests/console.py`/`tests/host_apis.py`/`tests/config_truth.py` 通过；`scripts/ui_settings_gles_e2e.mjs` 38/38、`scripts/ui_gles_touch.mjs` 20/20、`ui_contrast_v6` 44 状态 0 违规；证据 `docs/design-6.3.0.md`、`docs/console-design-options-6.3.0.json`、`docs/performance/console-6.3.0.json`、`docs/contrast-6.3.0.json`、`docs/ui-settings-gles-6.3.0.json`、`docs/gles-touch-6.3.0.json`、`docs/screenshots/v630/`。

## 6.1.0 更新：设置工作室、放弃修改修复、插件门禁与筛选零闪烁

- **设置工作室**：插件配置弹层新增即时搜索（名称/说明/键名，多词）、「只看已修改」筛选、分区索引（桌面 sticky，移动端「分区」按钮）、未保存字段/分区/索引三层脏标记与结果计数；字段双列顶对齐、移除重复「保存即生效」标签、单层纸面分组、移动端弹层 94dvh。真实 Chromium：搜索 0.3ms/次、输入 0.3ms/次，移动端滚动高度 -8.9%、桌面 -5.5%，同屏字段数量不低于旧版。
- **放弃修改修复**：吸底「放弃修改」补齐 `pro-discard-all` 处理——恢复已保存配置、清理错误/脏标记、保持滚动位置，并支持 snackbar「撤销」恢复刚放弃的草稿；保存期继续乐观合并。
- **未开启插件门禁**：点击未开启插件的工作台不再报错，弹「启用并进入 / 去设置 / 暂不」；宿主 `panel_get`/`panel_action` 返回 409 中文，`panel_page` 返回 409 门禁页；插件详情功能开关补齐即时提交。
- **功能页筛选零闪烁**：筛选改为原位更新——保留筛选面板、详情与现有卡片节点，只切换 `hidden` 并更新计数；`filter-body-in` 仅在用户首次手动展开时播放一次；重复筛选/清除无整页重建、无节点闪烁。
- **GLES 2.1 推送台**：旧版兼容清除（单目标/旧格式别名/旧状态迁移/旧接口回退/旧面板别名），页面升级为石墨纸感 M3E 分区卡片 + 锚点导航 + 未保存状态与「放弃修改」恢复；详见 `docs/GLES.md`、`docs/design-6.1.0.md`。
- **GLES 2.1.0 单页排序单两份**：控制台「纸单与打印包」新增默认开启的 `print_single_page_two` 开关；只有 1 页的排序单在打印包、单份直发与原版附件中自动补到 2 份，包名/索引/回执同步；详见 `docs/GLES.md`。
- **验收**：`tests/console_pro.py` 86/86、`tests/gles.py` 131/131、`ui_v6_e2e` 27/27、`ui_contrast_v6` 34 状态 0 违规、`ui_quality` 20/20、`ui_audit` 43/43、`ui_gles_touch` 12/12、生产只读 `ui_prod_check` 30/30；证据 `docs/design-6.1.0.md`、`docs/contrast-6.1.0.json`、`docs/performance/console-6.1.0.json`、`docs/console-pro-results-6.1.0.json`、`docs/screenshots/v610/`。

## 6.0.0 更新：「墨韵」M3E 界面、抽屉手势根治与命令面板

- **抽屉左滑根治**：移除旧 `drawer-in … both` 关键帧对 transform 的覆盖；抽屉改为 GPU `translate3d` 状态机（open/dragging/settling）+ 非被动 `touchmove` 防 pointercancel + 阈值/回弹/取消/焦点归还/背景 inert。按钮开→手指左滑关、首页右滑开→再左滑关、小位移回弹、快扫、Esc/遮罩/Alt+M 与减少动效全部通过真实触摸验收。
- **墨韵设计系统**：`res/console-src/expressive.css` 最终层：Noto Serif CJK 衬线刊头 × 无衬线正文 × 等宽读数；纸面分组列表替代嵌套卡片；M3 按钮层级（filled/tonal/text/outline）；首页更紧凑（390px Hero 354px，4 快捷入口与 4 条最近功能同屏）；设置/外观分段控件与 ≥900px sticky 双栏预览；顶栏帮助图标化。
- **命令面板**：顶栏 `#btn-palette` / `Ctrl+K` / 无页内搜索页 `/` 打开；搜索页面、四类设置分区、28 功能与全部指令；NFKC 多词 AND、分组连续、`↑↓/Home/End/Enter/Esc/Tab` 键盘、`aria-activedescendant`、移动端底部 sheet，自动 `inert` 背景与焦点恢复。
- **资源与性能**：前端源在 `res/console-src/`，`node scripts/build_console.mjs` 产出 `res/console/console.css`（12 CSS 合并压缩）、`app.js`、`workspace.js`、`theme.js`、`sw.js`；宿主 `assets pack` 预压缩 gzip 并纳入 34 条签名资源；`serve_asset` 下发 gzip/ETag/304/immutable/Vary；`/api/state,/api/logs,/api/events,/api/help` gzip；Service Worker 外壳缓存（静态缓存优先，API/导航走网络）。冷传输 1400→312 KB（4.49×）、JS 4.42×、CSS 6.54×、请求 20→11、暖传输 311→81 KB（3.84×）。
- **验收**：`ui_v6_e2e` 27/27、`ui_prod_check` 30/30、`ui_contrast_v6` 30 状态 0 违规、`ui_quality` 20/20、`ui_audit` 43/43、`tests/ui_prod_check.py`、`tests/update_assets.py`、`cargo test -p acumen-host` 21 passed；证据 `docs/ui-v6-results.json`、`docs/contrast-6.0.0.json`、`docs/design-6.0.0.md`、`docs/console-design-options-6.0.0.json`、`docs/performance/console-6.0.0.json`、`docs/screenshots/v600/`。



## 3.23.0 更新：连接状态、日志最新在上与单层滚动、手势完整化、主题统一的在岗卡

- **连接状态**：宿主连接快照以 `events_live` 为存活权威并输出 `connected`；QQ/微信在线后 WebUI 顶栏、首页账号与抽屉页脚始终一致显示在线。前端 `connLive()` 兼容旧宿主快照。
- **实时日志**：「消息与事件 / 系统日志」均最新在上；日志页不再嵌套内层滚动容器，整页自然滚动，移动端首屏压缩标题工具条；进入日志自动跟随最新并停在顶部，向下滚动自动暂停并出现「N 条新消息 · 回到最新」胶囊；SSE 常驻；新增行增量前插（事件 55× / 系统日志 75.5×）；纯媒体消息不再显示 raw `<img .../>`。
- **视觉细节**：记忆搜索框焦点只保留 999px 胶囊焦点环（无内部矩形黑框）；侧栏「我的功能 / 更新」数字改为透明底静音 `.drawer-count`；首页在岗卡改为纸感令牌驱动的「晨光纸韵」并同步到外观页实时预览（白纸/米黄/雾灰 × 点缀色 × 明暗自动适配）；外观预览不再固定深色。
- **手势与历史栈**：主页面左右滑切换 Dock 页（左滑循环，首页右滑开抽屉）；二级页右滑返回（历史优先，否则回所属主页面）、左滑回所属主页面；日志/事件列表不再拦截横滑；关闭插件/帮助/目录弹层消费历史条目，返回不会再停留在重复页。
- **验收**：`scripts/ui_quality_3_23_e2e.mjs` 生产 20/20（`docs/ui-quality-3.23.0.json`）；`scripts/ui_prod_check.mjs` 生产 30/30（`docs/prod-ui-results-3.23.0.json`）；真实 Chromium 13 页 × 明暗对比度 0 违规（`docs/console-contrast-3.23.0.json`）；`docs/design-3.23.0.md`、`docs/console-design-options-3.23.0.json`、`docs/console-perf-3.23.0.json`、`docs/theme-contrast-3.23.0.json`、样张 `docs/screenshots/v323/`。

实现：`res/console/`（`index.html`、`tokens.css`、`app.css`、`pro.css`、`app.js`）与宿主 `crates/host/src/{console.rs,configapi.rs,app.rs,configcli.rs,ctl.rs}`。控制台只监听本机回环；带 `?t=` 首次访问由宿主下发 HttpOnly SameSite=Strict Cookie 并立刻从地址栏抹掉口令，不打印、不入日志。验收：`scripts/ui_audit.mjs`（43 项）、`scripts/ui_console_e2e.mjs`（11 项）、`scripts/ui_stability.mjs`（13 项）、`ui_receipts_e2e`、`ui_gallery_e2e`、`ui_oai_rooms_e2e`、`ui_plugin_lifecycle`，以及新增 `tests/console_pro.py`（69 项真实 Chromium 行为验收）。

## 3.21.0 更新：首页右滑抽屉、日志分轨与系统日志增量缓存

- **导航与手势**：顶栏菜单键移到最左侧 leading 位（44×44，紧邻品牌左侧），与左侧抽屉方位一致；首页内容区任意非交互位置向右滑直接跟手打开抽屉（距离/速度阈值、遮罩、焦点恢复与减少动效沿用既有手势系统）；其他页面左缘 24px 右滑开抽屉、主区左右滑切页、抽屉内左滑关闭全部保留。Alt+M / Esc 键盘等价不变。
- **实时日志分轨**：页面顶部 M3E 分段控件切换「消息与事件 / 系统日志」，默认系统日志。消息与事件使用纸面时间线（不是终端风格），每行显示类型徽标/图标、会话名、平台、来源插件、北京时间与正文/媒体段；群事件转成人话句子（进群/退群/被移出/邀进/禁言/解除/入群申请/好友/头衔更新/撤回等），机器人动作显示移出/禁言/头衔/撤回/审批与发出消息。支持关键词（多词）、会话、平台、四分类 chip 计数（全部/消息/事件/发出）、跟随最新、SSE 实时推送、复制/导出、最近 200 条 + 加载更早（最多 1200）、内容脱敏；事件单独落盘 `logs/events.jsonl`（8 MiB 轮转 + 重启恢复最近 5000 条）。
- **宿主 API**：`GET /api/events?limit=&after_id=&kind=&q=&platform=&group=` 返回 `events/total/returned/latest_id/counts`；`GET /api/events/stream` 为 SSE（鉴权、断点、Lagged 快照补偿、15s keepalive）。`GET /api/logs` 字段契约不变，改为日志增量缓存 + 序列化字节缓存（20×4000 行基准 140.3×）。
- **首页与入口**：快捷入口副标题改为「消息 · 事件 · 系统」，首页实时动态仍只显示系统日志；搜索与设置页入口更名「日志与事件」，关键词覆盖消息/群事件/调试。
- **验收**：`tests/logs_events.py` 29/29（含真实 Chromium 14 项）；`ui_redesign_e2e` 64/64；`ui_prod_check` 生产只读 30/30；全量 `scripts/run_suite.py` 40/40；样张 `docs/screenshots/v321/`；设计对比 `docs/design-3.21.0.md`。

## 3.19.0 更新：账号身份、范围选择与 M3E 配置

- **账号身份区**：首页机器人账号改为整宽三列 Grid（42px 平台色环头像、标题左侧对齐、状态右对齐），QQ 与微信行宽/右缘/状态右缘离散度均为 0px；宿主 `/api/avatar?login_id=` 提供内存 6h 缓存、ETag/304 与图片校验（QQ 数字号补 qlogo），加载失败回退首字母；连接快照新增 `name/nick/avatar`。设置页「连接」增加实时账号身份卡（头像/名称/ID/适配器/端点/在线·连接中·离线胶囊/重连全部），bot 配置卡纵向 flex 防窄屏内部溢出，≥860px 2 列。
- **范围编辑器与选择器**：设置「功能生效范围」与全局黑/白名单全部改为可删标签 + 三态筛选（全部/已限制/不限）+ 文本搜索 + 每功能独立编辑；选择器为 M3E bottom sheet：搜索当前列表、QQ/微信/全部平台分段、会话/群聊/好友/目标 tab、目录勾选与手动添加（先选适配器再选群聊/私聊，Enter 添加）、已选 chips 与取消不脏表单；`/api/directory` 预索引并缓存 120s、上限 2000；本地筛选 40ms 防抖。平台标签对比度修正为深底可读（QQ `#173f6a`、微信 `#0b4d33`）。
- **配置弹层**：`proSubSchema` 为 welcome/lurker 提供中文分组、枚举分段、列表/键值表与模板卡片（多说法编辑、变量插入 chips、实时预览）；schema 默认值并入草稿基线，打开 0 脏标记、保存往返持久化、旧平铺键隐藏且兼容。
- **验收**：`scripts/ui_accounts_scope_e2e.mjs` 夹具 20/20、生产 20/20；`scripts/ui_prod_check.mjs` 生产 28/28；`ui_experience_e2e` 25/25；`tests/console_pro.py` 69/69、`tests/console.py` 通过；真实 Chromium 13 页 × 明暗对比度 0 违规（`docs/console-contrast-3.19.0.json`）。设计对比 `docs/design-3.19.0.md`、`docs/console-design-options-3.19.0.json`，截图 `docs/screenshots/v319/`。

## 3.18.0 更新：单层 fade-through 切页、恢复页性能与细节修复

- **切页根治**：移除旧页 fixed 离场层、DOM 克隆/id 剥离与横向覆盖滑入；页面切换改为单层 M3 fade-through（`#content` 仅 opacity .45→1，180ms，`cubic-bezier(.2,0,0,1)`），不再出现旧首页气泡残留、双影、白闪或动画中途重绘跳动；`prefers-reduced-motion` 直接无动画切换。
- **数据编排**：页面首次进入无缓存时先取数再一次性渲染；已有缓存立即渲染，过渡结束后再静默刷新；首页存在未送达/核对中回执时在空闲时预取恢复页；首页点告警直达 `#failed-section`，在渲染后、淡入前同步滚动并聚焦区标题，顶栏同步收拢且禁用过渡避免标题重叠。
- **恢复页减负与排版**：「发送失败与处理」区头右侧计数胶囊/按钮自然换行，说明与按钮留 6px 间距，修复“忽略全部…”压字；定时任务默认 8 张（失败/报错优先，可展开全部 134 个）、后台任务默认 24 条（可展开全部）、已忽略/已停止核对历史折叠时才构造 DOM；回执/任务/任务卡启用 `content-visibility:auto`；恢复页 DOM 2353→411、高度 28875→5831px、内容可见 284→78ms。
- **状态点**：主页在线状态点光环不再被品牌文字 `overflow:hidden` 裁切（状态行预留 3px 槽位，裁切 3px→0px）。
- **图像底边**：GLES/OAI/AI 资讯/帮助卡片统一由 `body` 承担当前主题画布底色，修复整页截屏小数像素底部白边（含 OAI 深色底部浅色块）；`cdp_shot` 新增回归测试。
- **验证**：`ui_experience_e2e` 25/25、`ui_redesign_e2e` 62/62、`ui_prod_check` 生产只读 25/25、`tests/console.py`、`tests/redesign.py`、`tests/ui_prod_check.py` 通过；设计与实测见 `docs/design-3.18.0.md`、`docs/console-design-options-3.18.0.json`、`docs/console-perf-3.18.0.json`。

## 3.17.0 更新：「石墨 · 纸感」

- **纸感主题系统**：`theme.js` 重写为零依赖 OKLCH 引擎 v4（20.6KB，较旧 97.8KB 缩小 78.9%，配色计算约 137×），输出完整 M3 语义色与成对图标底板色（`--zw-tone-*`）。三张纸（白纸/米黄/雾灰）× 三种风格（原色/柔和/素雅）× 五枚点缀色（石墨/靛青/松绿/朱砂/海蓝），明暗/增强对比度自动适配；默认首页不加载配色引擎；180 组主题组合 3600 次对比度断言全部 ≥4.5:1（最低 6.29:1）。旧默认主题与旧缓存自动迁移。详见 `docs/design-3.17.0.md`。
- **外观与阅读做减法**：首屏保留纸感主题 3、风格 3、点缀色 5、明暗 3、字号 3（较旧 32 项减少 47%），对比度、行距、版心、自选色、从图片取色与恢复默认收进「更多自定义」并记住展开状态；切换纸色/风格/明暗/字号即时更新选中态、预览与摘要，不重绘整页。
- **首页一屏成篇**：石墨墨块 Hero（日期、状态、问候、三项读数与完整头像），机器人 SVG 重绘并保证 360/390/1280 与明暗/纸色下不裁切（实测右侧留白 16px）；提醒条、一行四格快捷入口、最近与常用、账号与实时动态同屏可见；顶栏紧凑、滚动后收起品牌文字让页名接管。
- **纯图标底栏与上浮提示**：移动端五格等宽仅留图标，54×44 激活胶囊居中于图标；按住横滑/长按时在底栏上方弹出石墨提示气泡（图标 + 含义），跟手拉伸并快速落定；桌面侧栏保留文字，全部目标 ≥44px 且带 `aria-label`/`title`。顶栏徽标改为合法 DOM 结构，避免嵌套按钮解析错位。
- **图标与品牌**：全部图标改为石墨渐变圆角块 + 米白气泡 + 薄荷绿芽，重生成 favicon/192/512/maskable/monochrome/apple-touch/快捷方式 16 项资产；manifest 与 meta 主题色更新为 `#f3f1ec` / `#121314`。
- **宿主 API**：`POST /api/theme` 增加 `paper` 校验与落盘（`white`/`cream`/`fog`），兼容旧客户端；主题偏好仍写 `state/console-theme.json`（0600）。
- **验收**：`scripts/ui_experience_e2e.mjs` 24/24（首屏完整、头像安全区、图标对比度、纯图标 Dock/滑动提示、纸感主题/风格/点缀色/阅读/持久化/旧缓存迁移、360/390/1280 × 明暗 × 9 页、减少动效、零 JS 异常）；`ui_prod_check.mjs` 22/22；`ui_audit.mjs` 43/43；`tests/console.py`、`tests/console_pro.py` 69/69、`tests/redesign.py`（`ui_redesign_e2e` 61/61）、`tests/ui_prod_check.py` 全过；性能 `docs/console-perf-3.17.0.json`，设计对比 `docs/console-design-options-3.17.0.json`，样张 `docs/screenshots/v317/`。

## 3.16.0 更新：「初芽 · 晨露」

- **设计系统**：`tokens.css` 由 `scripts/make-console-tokens.py` 从 `theme.js`（Material Color Utilities 0.4.0，spec 2025，seed #5346c7 · Fidelity）生成浅色/深色/增强对比度三套角色，并保留旧 V3 的 `--md-*` 别名兼容层；`ui.css` 统一纸面、卡片、按钮、输入、Dock、首页、外观页、日志、弹层、响应式与打印样式；`theme.js` 由运行时的外观页按需加载，首帧由 `index.html` 内联脚本读取 localStorage 缓存直接贴回。
- **外观与阅读**：`?tab=appearance`（底栏「设置」与抽屉「外观与阅读」进入）：实时预览、九枚种子色（靛青/海蓝/青碧/松绿/琥珀/朱砂/海棠/紫藤/石墨）、自选取色、从图片取色、六种配色风格、明暗（跟随系统/浅/深）、对比度（跟随系统/标准/中/高）、字号（小/标准/大/特大）、阅读行距（紧凑/标准/舒展）与版心宽度（窄/适中/宽）；主题偏好 POST `/api/theme` 同步 `state/console-theme.json`（0600），字号与阅读只属于当前设备；`?theme=light|dark` 作为临时覆盖不污染持久化配色。
- **导航与手势**：移动端悬浮玻璃 Dock（磨砂 + 内高光，激活项展开为图标+文字药丸，弹簧胶囊跟随，按住横滑跨项带预览与轻震动，向下滚动收起）；≥780px 侧轨、≥1080px 展开侧栏；顶栏滚动后变为磨砂并显示页名；切页采用固定离场层（严格裁剪到内容区且位于顶栏/Dock 之下）+ 不透明新页推入，无事件/ID 冲突、无文字残留，支持连续打断与减少动态直切；主内容横滑切页带方向预览胶囊。
- **首页 / 日志**：首页 Hero 状态领航、读数、回执提醒、快捷入口、最近与常用、机器人账号与实时动态；日志页三列时间线（时间/来源/消息）、级别与来源筛选、跟随最新开关、复制/导出、SSE 合批刷新、WeakMap 解析缓存。
- **PWA 图标**：`scripts/make-icons.py` 重排标记并留出普通/Android 自适应/monochrome/Apple touch 安全区；生成并校验 16 项资产；manifest 主题色更新为 `#fcf8ff` / 深色 `#13121a`；favicon 与内联 `i-logo` 同步。
- **宿主 API**：新增 `GET/POST /api/theme`（鉴权、枚举校验、0600 落盘），日志读取修正旧版并发写入粘连时间戳的解析与排序。
- **验收**：`scripts/ui_experience_e2e.mjs`（19 项：首页/Dock 几何、顶栏滚动态、外观种子/模式/字号/阅读/持久化/重置、记忆↔功能双向横滑无残留、日志、抽屉/帮助/插件弹层、Dock 拖动、360/390/1280 × 明暗 × 9 页无溢出、桌面布局、减少动效、零 JS 异常）；`scripts/ui_audit.mjs` 43/43；`scripts/ui_prod_check.mjs` 22/22；`tests/ui_prod_check.py`；样张 `docs/screenshots/v316/`；性能 `docs/console-perf-3.16.0.json`。

## 3.14.0 更新

- **功能库工作台**（`library.css` + `renderInstalled` / `renderAvailable`）：修复「功能」页折叠筛选条无样式导致的竖排错位与裸计数；筛选条改为 58px 一行（图标 + 摘要 + 数量胶囊 + 旋转箭头），展开后用途分类与快捷筛选居中平铺换行、每枚 ≥44px、无横滑，排序下拉独立；已安装页增加「我的功能」标题与状态统计，默认按用途分组为六张安静面板（色块图标/名称/数量/说明 + 行间细线 + 两行摘要 + 状态胶囊），1000px 起双栏平衡；按名称/问题优先/最近使用切为独立卡片并显示分类标签；最近使用条直达上次面板或专页；发现新功能页同步标题、分组面板、紧凑行与状态胶囊；推荐卡与空态保留。
- **玻璃 Dock 与横滑切换**（`dock.css` + 底部导航手势）：移动端底栏为悬浮磨砂玻璃胶囊（24px blur + 1.7 saturate、内高光描边、深色专用层、无滤镜回退）；激活项使用独立液体指示器居中。按住底栏横向滑动时指示器连续跟手并按离槽位距离拉伸，玻璃预览胶囊显示目标图标与名称，跨项轻震动与目标高亮，松手切换最近槽位并平滑落位；取消/失焦复位、点击误触抑制；点击、Alt+M、Alt+←/→ 等价；减少动效时关闭位移与过渡。
- **共享轴切页**：`enterTab` 在 Chromium 支持时启用同文档 View Transitions（`.page` 快照，下一项/上一项方向滑出滑入，260–300ms 无回弹），其余回退 `.page.enter` 淡入；过渡可打断且拒绝已兜底，不产生未捕获异常。
- **验收**：`ui_redesign_e2e.mjs` 55/55（新增分组布局、展开面板、玻璃 Dock、跟手预览、双向切换与方向清理）；`console_pro.py` 69/69；`ui_prod_check` 夹具（含新增 `dock_glass`、`installed_layout`）通过；其余回归按用户要求发布前停止。

## 3.13.0 更新

- **首页工作台**（`workspace.js` + `workspace.css`）：默认进入首页而不是功能列表。首页领航卡按状态给出主动作；回执提醒行；「最近与常用」用 localStorage 记录插件/面板/目标页上下文；机器人管理四行；搜索结果先显示 10 条并可加载更多。
- **目录页**：已安装 / 发现新功能合为两段切换；筛选与排序默认折叠为一行，展开为用途分类（7 个 chip）+ 快速筛选 + 排序下拉；可获取行两行摘要截断、状态胶囊、未安装项顶部推荐；行高 ≤190px。
- **设置页**（`editor.css`）：四分区（日常 / 账号 / 范围 / 维护）；分段控件、吸底保存栏、只发变更字段、字段校验定位、黑白名单互斥；账号卡片与连接状态。
- **品牌与 PWA**：`scripts/make-icons.py` 生成「初芽」全套图标（svg、16/32/192/512、maskable 192/512、monochrome svg/512、apple-touch 180、3 个 shortcut 192）；manifest 含 `id`、`color_scheme_dark`、`shortcuts`；页面资源引用带内容哈希 `?v=`。
- **主题**：浅色 `#F6F6FC` / 深色 `#12131D` / 主色 `#5346C7`（暗 `#C1BBFF`）；`setThemeButton` 通过切换两个 meta 的 `media` 跟随系统或手动覆盖。
- **验收**：`ui_prod_check.mjs` 19 项 + `tests/ui_prod_check.py`；`ui_redesign_e2e.mjs` 48 项、`ui_audit.mjs` 43 项、`ui_stability.mjs` 13 项、`ui_receipts_e2e.mjs` 12 项、`ui_plugin_lifecycle.mjs` 10 项、`ui_memory_e2e.mjs` 20 项；`tests/console_pro.py` 59 项。

## 3.12.0 更新

- **新品牌与图标**：深石墨圆角块内两段冷灰蓝圆弧环抱一粒暖金四芒光；`scripts/make-icons.py` 生成 icon.svg、icon-maskable.svg、icon-monochrome.svg、192/512、maskable 192/512、monochrome-512 与 apple-touch-icon；顶栏、抽屉、帮助、连接页、回退页与 manifest 统一使用，`python3 scripts/make-icons.py --check` 可校验。
- **任务场景分类**：AI 智能、群聊互动、群聊管理、图片与视频、资讯与提醒、系统与工具六类；28 个插件 manifest section 同步，前端 SECTION_ORDER/LABEL/DESC/BY_ID 单点映射，已安装、可获取、配置、帮助与面板一致。
- **筛选平铺**：筛选面板改为「按用途 + 快速筛选」两块等宽响应式网格（auto-fit/minmax），无横向滚动；帮助分类同样网格，详情快速跳转换行。
- **小白减负与折叠**：恢复页折叠高级诊断（连接、进程、调度、故障与退避、最近日志）；更新页折叠更新源/通道/窗口；任务技术详情折叠；插件详情改为主操作 hero 加可启用开关，锁版/回退/卸载/权限原文/说明/依赖收进管理折叠；抽屉把全部插件配置、系统设置、日志、审计、迁移、备份收进「高级与专业工具」；权限文案白话化。
- **恢复页**：概览卡主操作并入标题行（宽屏右对齐、≤620px 整行），原因汇总 chip，零失败时显示安心空态；点击仍滚到 #failed-section。
- **可获取状态感知详情**：catalogDetailHtml 统一渲染：未安装→安装此功能；已停用→重新启用；已锁版→解除锁版；可更新→更新到目标版本；有面板/专页→打开；有配置→打开配置；可回退→回退；已安装最新→打开或管理，不再出现「确认安装」。
- **手势与键盘**：左缘（≤24px）右滑开抽屉，抽屉内左滑关闭，带距离/速度阈值、跟手位移与遮罩渐变，尊重 prefers-reduced-motion；主内容横滑切换六个主页面（避开按钮/输入/代码等）；横滑后抑制误点击；Alt+M 开合抽屉，Alt+←/→ 切主页面；按钮等价路径保留。
- **最近使用与推荐**：localStorage 记录最近打开的 8 个插件，已安装页显示最近使用条与最近使用排序；可获取页无筛选时推荐 3 个未安装项。
- **更新体验**：更新页新增「页面与核心」卡片与自动更新状态；新增 /api/update/console、/api/update/core、/api/update/core/rollback 与 acumen update console|core|rollback-core。
- **验收**：scripts/ui_redesign_e2e.mjs 48 项、tests/redesign.py 7 项、tests/update_assets.py 22 项；ui_audit 43/43、console_pro 69/69、生产只读巡检 7/7；样张 docs/screenshots/redesign-*.png、prod-*.png。

## 3.11.0 更新

- **记忆搜索**：底栏新增「记忆」（第六项，图标沿用统一 SVG sprite），抽屉「记忆与检索 → 记忆搜索」；M3E 石墨搜索页含 16px 大搜索框、四个中文筛选（会话/成员/类型/时间，自定义日期按北京时间整天）、加载更多、命中高亮、原地展开上下文、键盘 `/` `↑` `↓` `Enter` `Esc`、索引整理进度与自动刷新、友好空态（普通无结果/全是虚词）、深色/浅色与 360–1280px 无溢出。真实 Chromium `scripts/ui_memory_e2e.mjs` 20 项；样张 `docs/screenshots/memory-*.png`。
- **失败回执可解释、可直达**：顶栏「未送达 N」改成真正按钮（aria-label/点击跳转恢复页）；恢复页顶部出现说明卡（多少条没送达、主要原因分组、不影响机器人继续运行），随后紧接「发送失败与处理」区：按原因筛选（连接短暂不稳定/媒体未上传/账号不在线/平台资源失效/尚未确认送达/平台 4xx/5xx/其他），每条卡片用人话解释、给处理建议、展示未送达的消息原文，原因 chip + 来源插件名 + 目标会话 + 北京时间；技术详情折叠保留回执号/op_id/尝试次数/原始错误；「重新对账」不会重发消息，「忽略」只隐藏记录，忽略全部仍有确认弹窗。原「回执对账」（待确认）仍在同一屏，定时任务与诊断紧随其后。
- **可获取列表更高效**：默认按分类分组（AI/消息/媒体/群管/订阅/系统/数据），每组紧凑行：38px 首字块、名称 + 状态（已安装 vX/未安装 vX/可更新 vX）、两行摘要、体积/面板/包内功能数小标签；已安装项不再塞禁用按钮，只保留「详情」，可安装/可更新才显示主按钮。标题右侧一眼显示共 N 项/已安装/未安装；搜索、分类/快捷筛选与排序（按分类/名称/体积）保留，720px 以上两列、1080px 以上三列。

## 设计语言

- 石墨 · 纸感 M3E（3.17 起）：白纸 `#f3f1ec` / 米黄 `#f2e9d4` / 雾灰 `#edf0f2` 三张纸，默认石墨 `#4b5563` · 柔和；纸面不随点缀色染色，卡片与页面靠 tonal 明度差与 1px 细线分层；首页石墨墨块 Hero 是唯一深色视觉锚点（配完整机器人头像），其余阅读层保持安静；深色对应 `#121314` / `#16130d` / `#0f1316`。旧 3.13–3.16 靛蓝薄荷方案作为历史保留在 `theme.js` 的旧值迁移与文档记录中。
- 交互：所有可见按钮/开关/标签移除 ≥44px 触控，输入框统一 16px 防缩放，触控与高密度信息并行；动效只用不反弹曲线 `cubic-bezier(.2,0,0,1)`，过渡可打断，尊重 `prefers-reduced-motion`；自适应 390px 手机、22px 大字号与 1280px 宽屏（弹层宽 1060px、帮助主从双栏、配置字段两列）。
- 专注与克制：帮助/指令/配置不倾倒原始数据；没有 JSON 表单、没有重复入口、没有假开关。

## 信息架构

底栏五格（3.17 起纯图标，按住横滑时在上方显示含义提示）：首页 / 功能 / 记忆 / 任务 / 设置；桌面侧栏保留图标+文字并固定 更新 / 运行状态；菜单抽屉列出全部页面（含我的功能、发现新功能、帮助与指令、搜索聊天记忆、设置与账号、AI 供应商与房间、角色与记录、后台任务、更新、运行状态与消息送达，以及高级工具里的全部插件配置、本地安装、实时日志、审计记录、配置备份）。浏览栈使用 `history.pushState/popstate`：打开弹层/切换页写入干净 URL（不带 `t=`），安卓返回键先关弹层或返回上一页而不是退出网页；有未保存修改时拦截并附变更对比摘要。

## 帮助与指令速读中心

顶部固定搜索（多关键词、NFKC 全角/大小写归一、无结果空态与清空）与分类标签（空分类自动隐藏）；宽屏主从双栏（左侧插件目录），手机折叠卡 + 下拉跳转。指令卡展示完整写法（`prefix:false` 标「免前缀发送」）、中文说明与 `<mark>` 命中高亮、别名芯片、示例点按复制、参数细节折叠；复制反馈即时。`help_text` 只提炼 3–4 条「使用要点速记」。键盘 `/` 或 `Ctrl+K` 聚焦搜索、方向键移动、`Enter` 复制、`Esc` 先清搜索。可切换显示已停用插件。

## 配置编辑（全中文专属控件）

- 字段按 manifest 自动分组（`section`）；高级字段收进「高级设置」折叠；未建模键在「其他保留的配置键」里按 JSON 值保留；单 feature 插件不重复显示大标题。
- **零 JSON 表单**：`list`/`table` 字段全部换成专属中文控件——bool 开关、数字带单位与口语化时长（约合 1 小时）、enum 分段按钮（常见值中文化）、secret 密码框带眼睛/清除已存密钥、时间选择（保留秒位）、模板字符串（只提供插件真实支持的占位符如 `{name}`，点按插入并实时显示示例预览）、Chips/URL 列表、群组/用户列表（标签显示真实群名/昵称）、推送目标列表（群/私聊徽标、平台、可达性检测）、违禁词规则结构化行（关键词、动作、禁言分钟数随动作显隐、提示语）、直播提醒专属编辑器（每群必须至少 1 个主播，否则保存拦截）、按群覆盖（`lurker.groups`/`welcome.groups` 可选项留空即继承全局，自定义文案三态）、嵌套对象/表递归子字段编辑（`days` 等数字/开关/列表沿用同套控件）。
- **挑群/挑人选择器**：真读宿主 `/api/directory`（QQ `guild.list/friend.list`、微信群/联系人与最近会话）；支持搜索、平台筛选、tab 切换并记住跨 tab 多选、已添加标记去重、返回规范目标串；也支持手填群号/`private:QQ号`/`平台:private:ID`。
- **可达性只读检测**：`/api/targets/validate` 校验群/用户存在与跨平台误配（如微信 `wxid_` 配到 QQ 连接），不发送任何消息。
- **联动与降级**：`depends` 不满足时**不隐藏**字段，只降级禁用并提示「当前不生效：需先开启 X」；总开关关闭时整组柔和降级并提示保留已生效配置。
- **保存与撤销**：弹层底部吸底栏实时显示未保存项数与字段摘要；「对比」查看字段级旧→新（bool 显示开启/关闭，密钥脱敏）；单字段「重置」恢复默认并可撤销；整表保存成功后 snackbar 带「撤销」（8 秒，悬停/聚焦暂停）可回滚本次保存；保存请求串行排队，保存/刷新期间继续编辑的字段做乐观合并，不被覆盖；保存时校验必填、范围、直播主播非空、违禁词空规则清理。修改弹层内容后关闭会弹确认框并展示变更摘要。
- **专用工作台**：防撤回专属面板（运行状态与统计、去处管理+一键添加自己的 QQ 私聊/微信文件传输助手、可达性检测、常用策略开关拨动即写配置生效、试发与清空最近记录确认）；AI 资讯面板（含 `poll_now`/`digest_now`/`reset_seen` 等发消息动作全部弹确认框，确认后自动携带 manifest 确认文案，不要求用户手敲长句）；资源面板（GLES 等）iframe 自动注入带 token 的 fetch 桥与正确 CSP/CORS；声明式面板只展示中文友好状态，不倾倒原始 JSON。

## 页面清单

| 页面 | 能力 |
| --- | --- |
| 已安装 | 总览指标、搜索、分类与快捷筛选（配置错误/已停用/有面板/可更新）、排序；卡片直进配置或专用工作台/面板 |
| 可获取 / 更新 | 目录条目、可更新状态、确认安装、兼容更新、锁版与回退 |
| 后台任务 | 状态摘要、筛选、取消、重试、载荷折叠 |
| 恢复与诊断 | 宿主/平台/健康、外部连接、worker、调度 p95、故障退避、回执对账（未决/失败，可忽略并折叠历史）、定时任务、最近日志 |
| 全部插件配置 | 所有插件配置入口与筛选；配置弹层支持单字段重置、对比、保存撤销、未保存拦截 |
| 角色与记录 | ambient persona/self/rules/voice 网页编辑保存与恢复模板、world 状态与搭话记录、共享表情墙（视觉自动补标签按钮/标签状态 chip/来源使用次数）与群友头像描述、机器人头像 |
| AI 供应商 | 供应商密钥状态、拉取模型、Ping 延迟、房间/私聊历史/收件箱管理 |
| 系统设置 | 全局（实例名、前缀、更新源与窗口、控制台、主题/字号）、范围（功能与全局黑白名单）、连接（Satori 账号增删改/重连）、系统（路径、诊断缓存、服务启停确认） |
| 实时日志 | 分轨「消息与事件 / 系统日志」：消息、群成员进出/禁言/撤回/头衔/申请与机器人发送/动作时间线（会话/平台/分类/关键词筛选、SSE 实时推送、复制导出、200 条窗口按需加载）；系统日志合并宿主与插件日志（关键词/级别/文件筛选、SSE 3 秒合批、脱敏、复制导出、增量缓存） |
| 审计记录 | 面板/配置/备份/恢复/设置动作记录与筛选 |
| 配置备份 | 保存自动备份（保留 40 份）、手动备份、脱敏差异、一键恢复（恢复前自动备份） |
| 帮助与指令 | 见上 |

## 系统设置与控制台运维

- 配置统一以 `config.toml` 为唯一真相（0600）；保存自动备份到 `backups/config-history/`；修改前缀/黑白名单等不再重启 Satori，只有涉及账号连接时按需要重连。
- `$PREFIX/bin/acumen` 提供 `start/stop/restart/console/logs/service`；`acumen service install` 生成 runit 运行脚本（`ACUMEN_HOME`、`ACUMEN_SERVICE`、`ACUMEN_POWER_RESTART_CMD/STOP_CMD` 与唤醒锁），`stop` 写 `down` 标记。
- 服务启停按钮走 `/api/power`（确认文本 + 审计 + `ACUMEN_POWER_*`）；未配置时给出明确 CLI 指引。

## 已知边界

- 控制台只监听回环地址，远程访问请用 SSH 端口转发或本机浏览器。
- 资源面板（GLES）完整交互仍在 iframe 内；Web 端不重复实现该工作台。
- OAI 终端/工具沙箱等仍在「AI 房间与供应商」专页内，逐条房间日志下载未提供。
