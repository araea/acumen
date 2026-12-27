# 知微 6.9.0 设计记录：五项体验修复、微芽气泡品牌、放射灯主题开关与轮询零重建

## 1. 问题与第一性原理

本版同时处理五个用户可见问题，并把它们落到可复用的界面机制上，而不是逐点打补丁：

1. **技术详情自己收起**：恢复页每 4 秒轮询 `state/receipts/tasks`；只要回执字段（核对次数、原始错误等）有变化，旧实现用 `content.innerHTML = html` 重建整页，`<details open>` 状态、节点身份与焦点随之丢失。第一性原理是把「折叠状态」视为用户拥有的 UI 状态，把「数据刷新」做成局部 keyed morph，而非重装页面。
2. **Logo 网站与桌面安装不一致**：旧 WebUI 用几何 A 图标，而 oai 回复卡片左上角是紫色对话气泡 + 双瞳 + 嫩芽；同时旧 `manifest.webmanifest` 只有 1 小时缓存、未带内容哈希、Service Worker 缓存了旧 `manifest` 与图标，安装后的 PWA 很容易停留在旧图标。第一性原理是单一品牌源文件生出全部尺寸/用途，所有 URL 内容哈希化，manifest 与 Service Worker 版本同步失效。
3. **首页在岗卡太黑**：旧 `.home-hero` 在明暗两种主题都固定 Zinc 950 `#09090b`，在浅色页面里像一块突兀的黑砖。第一性原理是在岗卡是「秩序与光」的锚点，不是黑块：浅色应是朴实的晨光纸面，深色应是抬升的石墨而非纯黑。
4. **顶部未送达徽标背景块太大**：旧外层 `<button>` 为了 44px 触控热区直接承担了背景色（高 44px），内部 `.badge-face` 只有 22px，于是文字上下多出 22px 的色块。第一性原理是「触控热区」与「视觉胶囊」分离：热区仍为 44px，视觉块收紧到 24px。
5. **顶部缺少快捷深浅色开关**：不手写一套主题逻辑，直接采用社区成熟案例的交互与实现模式——Magic UI **Animated Theme Toggler** 的 View Transitions 百分比 `clip-path` 圆形揭示（含 Chrome 高 DPR 首帧错位修复 #989/#990），以及 Kokonut UI **Switch Button** 的日→月形变。持久化仍复用现有 `appearance` 引擎，不引入 React/外部依赖/网络请求。

## 2. 参考与设计系统

- **shadcn/ui v4 / new-york 语义令牌**（当前控制台底座）：Zinc 中性表面 + 单一翡翠信号色；新增组件继续使用 `--card/--border/--foreground/--signal/--ring` 令牌与 8/12/16px 圆角。
- **Material 3 Expressive**：状态是第一公民；动效只服务反馈（按压、主题揭示、日月形变）；尊重 `prefers-reduced-motion`。
- **Magic UI Animated Theme Toggler**（https://magicui.design/docs/components/animated-theme-toggler，2025-08 起社区活跃组件）：View Transitions API 圆形剪裁揭示；按 #989 的结论把圆心与半径全部写成视口百分比（`circle(0% at x% y%)` → `circle(r% at x% y%)`），避免 Chrome 150 在 150% 缩放下首帧像素坐标被再次缩放。本版在原生 JS 中复刻同一逻辑，不引入 React 运行时。
- **Kokonut UI Switch Button**（https://kokonutui.com/docs/buttons/switch-button）：太阳光线依次收束、圆盘吞入缺口成月牙，用 WAAPI 从旧计算值过渡到新主题状态；不支持 View Transitions 或减少动效时瞬时切换。
- **Logo 构造原则**：1–3 色、几何正负形、先单色可读再上色、16px 仍能读出轮廓；maskable 主体落在中心安全圆内。

## 3. Logo：三套方案实测对比

以 oai 卡片左上角的气泡 + 双瞳 + 嫩芽为母题，在 `64×64` 网格、相同紫色渐变底板上比较 3 个完整方案（真实 `rsvg-convert` 16/32/40/64/128/512 渲染与明暗顶栏样张，见 `docs/screenshots/v690/logo-options.png`）：

| 方案 | 概念 | 16px 表现 | SVG | 结论 |
|---|---|---|---:|---|
| **A · 微芽气泡（选中）** | oai 母题精修：紫靛渐变圆角块 + 微倾 -7° 白色气泡 + 胶囊双瞳负形 + 薄荷嫩芽 | 16px 独立整数像素网格，气泡/双瞳/嫩芽仍可分辨 | 1,418 B（图标 SVG） | 保留用户认可的 oai 识别度，同时更居中、圆润、成体系；与 oai 回复卡片统一为同一几何 |
| B · 正向气泡 | 同母题不倾斜、眼睛更大、叶更大 | 稳定但少了 oai 的灵动倾斜 | 1,308 B | 更保守，但和旧 oai 卡片拉开差异，失去「改进原 Logo」的连续性 |
| C · Zinc 气泡 | 同几何换成 Zinc 墨色底板 + 翡翠叶 | 与 shadcn 基底更一体化 | 1,365 B | 丢掉品牌紫色记忆点，和 oai 卡片不一致；对比度差异也不如 A 明快 |

**最终几何（64 网格）**：底板 `rx=15`，渐变 `#7C6BFF → #573BDD → #332196` + 右上 `#7CFFD9` 26% 径向光晕 + 白色 18% 内描边；标记组 `rotate(-7 32 32)`，气泡 `M10.2 34.2…` 用 `fill-rule=evenodd` 挖出两个胶囊眼，嫩芽 `M31 18.3…` 用 `#2BD7A2 → #9BFFE4` 线性渐变。实测：气泡白对底板 `#573BDD` 对比度 **6.83:1**；maskable 主体最大半径 **0.408 × 边长**（落在中心安全区内），四角全不透明；favicon 16px 独立整数网格（`#5B43E0` 底、白气泡、2×3 像素双瞳、薄荷叶）。`scripts/make-icons.py` 重生成 16 项资产（svg/16/32/192/512/maskable 192/512/monochrome svg+512/apple-touch 180/3 shortcuts/manifest/index），并同步 oai 卡片 `crates/plugins/oai/src/card.rs`（oai 1.15.0）。

**一致性与缓存失效**：manifest 的每个图标 URL 带内容哈希 `?v=`；`<link rel="manifest">` 本身也带 manifest 内容哈希；宿主对 `manifest.webmanifest` 从 `max-age=3600` 改为 `private, no-cache`；Service Worker 升到 `acumen-console-6.9.0`，激活清理旧缓存，并让 manifest 永远走网络。网站顶栏/侧栏/启动页/连接页共用同一个 `<symbol id="i-logo">`，与 `icon.svg`、PNG 资产来自同一 `drawing()` 源。

## 4. 首页在岗卡：三套方案实测对比

在真实 Chromium 390×844 明暗两套截图中比较（`hero-option-a/b/c-light.png`、`hero-option-a-dark.png`）：

| 方案 | 浅色 | 深色 | 结论 |
|---|---|---|---|
| **A · 晨光纸面（选中）** | 近白 `#fbfbfa` 底 + 左上暖琥珀光 + 右上低饱和翡翠光 + 极轻点阵，深色文字 | 抬升石墨 `#17171b` 渐变 + 柔和翡翠/暖光，非纯黑 | 「朴实的光感」：有温度但不花哨，浅色不再是突兀黑块；明暗对比实测 16.26 / 6.97 / 16.26（标题/副文/主按钮） |
| B · 柔光玻璃 | 纯白 `#ffffff` + 蓝绿大径向光，去掉点阵 | `#17171b` + 蓝绿光 | 干净但偏冷、缺少「在岗」的暖意；与普通卡片区分度弱 |
| C · 雾银中性 | `#f3f4f6` 冷灰 + 白高光，点阵更明显 | `#1b1b20` | 灰感偏重，和页面底色对比弱；光感更像科技面板而非朴实晨光 |

**落地**：`shadcn.css` 中 `--hero-*` 令牌按明暗重写（浅 `#fbfbfa` / 深 `#17171b`，文字 `#09090b` / `#f4f4f5`），`.home-page .home-hero` 用两组低饱和径向光 + 线性渐变 + 内高光；主按钮用 `--hero-foreground/--hero-bg` 自动反相，ghost 按钮用令牌混色；点阵用 `color-mix(in oklab, var(--hero-foreground) 9%, transparent)` 自适应明暗。`home_hero_plain_glow` 生产只读检查确认浅色不再是 `rgb(9,9,11)`。

## 5. 顶部状态徽标与主题开关

- **徽标**：`.top-badges .status-badge.badge-action` 外层保持 `44×44px` 透明触控热区（`background: transparent`、`margin:0`），内层 `.badge-face` 是 `24px` 高、`999px` 圆角、带 5px 状态点的紧凑胶囊；失败用 `--error-container / --on-error-container`，核对中用 `--warning-container`。修复字号/内边距被旧层级覆盖的问题，并加 `:focus-visible` 胶囊焦点环。移动端超窄屏有徽标时品牌文字让位给徽标与操作区，但 Logo 仍是 `≥44px` 可点回首页的按钮，顶栏不再裁切「知微」。
- **主题开关**：`#btn-theme` 位于顶栏操作区（桌面 36px 方形、移动 44px 触控），图标是内联 SVG 的日/月共用形（mask 咬合缺口 + 8 条光线）。悬停/聚焦时按钮背后有柔和径向「放射灯」光晕。点击调用 `toggleTheme(btn)`：在 `document.startViewTransition(apply)` 中用 `appearance.setMode()` 同步写入并应用主题，`transition.ready` 后对 `::view-transition-new(root)` 执行 `clipPath` 动画（460ms，`cubic-bezier(.4,0,.2,1)`）；`::view-transition-old/new(root)` 关闭默认交叉淡入。`prefers-reduced-motion` 或无 `startViewTransition` 时直接切换；支持点击时正在过渡的重入保护；aria-pressed / aria-label / title 随主题同步（「切换到深色模式」/「切换到浅色模式」）。

## 6. 技术详情与恢复/任务页：keyed DOM morph

旧路径：任何 `contentSignature()` 变化 → `content.innerHTML = html`。新路径（仅 `recovery` / `jobs` 页）：

1. 每个稳定折叠项带 `data-dkey`（`receipt-tech:<回执号>`、`job-tech:<任务号>`、`history:failed`、`history:unverified`、`adv:recovery-*`、`scope:<功能>`），`toggle` 事件把 open 状态记入 `store.openDetails`；渲染 HTML 时直接输出 `open` 属性，跨轮询、跨页面、跨筛选保留。
2. 回执卡/任务卡/任务行带 `data-mkey`；`render()` 在旧 `.page` 存在时把新 HTML 解析进 `<template>`，按 key 复用节点，只更新变化的属性与文本节点，移除消失节点、插入新节点。列表出现新任务/新回执时不会把旧卡片错配成新卡片（这是实测中发现并修复的 key fallback 问题）。
3. 滚动位置、聚焦元素、文本选择、CSS 动画与 `<details>` 原生行为保持不变；日志面板也改为就地更新文本节点，避免每 4 秒替换整段文本节点。

**实测对比（生产数据 → 本机只读代理 + 篡改回执字段触发轮询，`docs/performance/details-morph-6.9.0.json`）**：

| 指标 | 6.8.0 基线 | 6.9.0 |
|---|---|---|
| 页面根节点 | 被替换（`samePage=false`） | 复用（`samePage=true`） |
| 回执卡/技术详情节点 | 重建（`sameNode=false`） | 同一节点（`sameNode=true`） |
| 轮询后技术详情 | 自动收起（`open=false`） | 保持展开（`open=true`） |
| 轮询时失败区子节点增删 | 整页 256 元素重建 | **0 增 / 0 删**，仅 2 处文本更新 |
| 生产只读回归 `ui_v69_e2e` | — | 26/26，`detailsPollMutation={added:0,removed:0,text:2}` |

## 7. 性能与验证

- 首页快照复用/预热、既有主题引擎保持不变：生产 `ui_perf_v6` 冷就绪 300ms（FCP 144ms）、暖就绪 131ms（SW 接管，传输 200KB）；`ui_shadcn_e2e` 主题切换 26ms；生产 `console.css.gz` 70,061 B、`app.js.gz` 155,733 B。
- 新增/更新测试全部实测通过：
  - `scripts/ui_v69_e2e.mjs` **26/26**（Logo/图标 hash/首页光感对比度/徽标几何/技术详情跨轮询、跨页面、历史折叠/任务详情/主题径向 View Transition/减少动效/无 API 回退/12 组响应式/零异常）。
  - `scripts/ui_shadcn_e2e.mjs` **27/27**、`scripts/ui_brand_home_e2e.mjs` **19/19**、`scripts/ui_usability_67_e2e.mjs` **23/23**、`scripts/ui_contrast_v6.mjs` **46 状态 0 违规**、生产只读 `scripts/ui_prod_check.mjs` **37/37**、`tests/ui_prod_check.py` 通过。
  - `tests/console.py` **111/111**、`tests/console_pro.py` **86/86**、`tests/update_assets.py` **22/22**、`cargo test -p acumen-host` **21 passed / 6 ignored**、`cargo test -p acumen-oai` **18 passed**、`make-icons.py --check` **16/16**、`make-console-tokens.py --check` 通过。
- 证据：`docs/v69-e2e-6.9.0.json`、`docs/brand-home-e2e-6.9.0.json`、`docs/shadcn-e2e-6.9.0.json`、`docs/usability-6.9.0.json`、`docs/contrast-6.9.0.json`、`docs/prod-ui-results-6.9.0.json`、`docs/performance/console-6.9.0.json`、`docs/performance/details-morph-6.9.0.json`、`docs/screenshots/v690/`。

## 8. 发布、云端与生产

- 宿主/控制台 6.9.0；oai 1.15.0（卡片 Logo 与新品牌同源）；SDK 6.0.0、proto 3.8.0；其余 27 个插件包不变。
- TUF v50 → v51（396 目标）：`oai-1.15.0-e1-android-aarch64-termux.apkg` 7,005,807 B；`console/6.9.0` 36 文件；`core/6.9.0` gz 11,363,281 B。通过 `ssh bot` 原子发布 44 个新文件（跳过 1,077 个相同基线文件），线上 `console/latest.json` / `core/latest.json` / `metadata/timestamp.json` 与本地哈希一致。
- 云服务器特化：沿用 Debian 13 x86_64 + Caddy 2.11.9 只读静态分发边界；`@acumenV3Immutable` 对新版本化资源继续返回 `public, max-age=31536000, immutable`，`console/latest.json`、`core/latest.json`、`metadata/timestamp.json` 保持 `no-cache`；构建期 `.gz` 侧车由 `precompressed zstd gzip` 直出（实测 `console.css` 70,061 B、`Content-Encoding: gzip`、`Vary: Accept-Encoding`，与本地 `.gz` 字节一致），不占边缘压缩 CPU。`ssh bot` 仅作原子发布与校验通道，云端不运行机器人进程（QQ/微信内核仅在 Android/Termux 上运行）。
- 本机生产 `~/dev/acumen3` 通过 `scripts/deploy_local.sh` 原子升级至 6.9.0（PID 22665；备份 `~/dev/backups/acumen3-pre-6.9.0-20261227-181924`；回滚点 `~/dev/acumen3/backups/architecture-upgrade-20261227T101926Z`），同时 oai 热更新到 1.15.0（worker pid 22726）；28 包/21 启用，双 Satori `online+events_live+connected`，`worker_errors=[]`，doctor/config validate 通过，回执 failed 1（升级前历史记录）/dismissed 49/unresolved 0，`update check` 收敛 v51 与 console/core 6.9.0。
