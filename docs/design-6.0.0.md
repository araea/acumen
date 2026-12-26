# 知微 6.0.0 设计说明：「墨韵」M3E 控制台与抽屉手势根治

## 0. 反馈 → 根因 → 方案

| 反馈 | 根因 | 6.0.0 结果 |
| --- | --- | --- |
| 首页侧栏右滑能打开，打开后手指从右往左滑却关不掉，只有闪动 | `app.css` 给 `.nav-drawer` 设置了 `animation: drawer-in var(--zw-dur) var(--zw-ease) both`。`both` 填充态在打开后持续以动画值 `transform: none` 覆盖 JS 内联 `transform`；拖动阶段 `drawer-close` 分支没有加 `.dragging` 取消动画，于是抽屉本体不动，只有 `#drawer-scrim` 的 opacity 在变 → 视觉“闪动”，松手判定用隐藏位移却与视觉不同步。 | 移除 drawer 关键帧覆盖（最终层 `animation: none !important`），抽屉完全由 `translate3d` 状态机驱动（`.open` / `.dragging` / `.settling`）；拖动开始立即加 `.dragging` 禁用过渡；关闭过渡结束才 `hidden` 并归还焦点；Android Chromium 真实触摸额外用非被动 `touchmove` 阻止默认滚动，避免 pointer 序列被 `pointercancel` 打断。 |
| 界面卡片/按钮过重、信息密度低、重复入口多 | 历史叠加 12 层 CSS 覆盖，大量独立圆角卡片、800 字重中文标题、重复的「指令」文字按钮、首页 2×2 大快捷卡与列表卡片层层嵌套 | 单层 `expressive.css` 最终设计层：衬线刊头 + 纸面分组列表 + 统一 M3 按钮层级（filled/tonal/text/outline）；顶栏帮助改为 44px 图标按钮，新增全局命令面板（⌘/Ctrl+K）承担页面/功能/设置/指令检索与执行；首页 Hero 390px 高 354px，快捷入口四格一行、最近功能四条同屏。 |
| 静态资源体积大、加载请求多 | 文本资源未压缩：首屏 1.4 MB / 20 请求，CSS 12 个文件、JS 668 KB | `res/console-src/` 单一源 + `scripts/build_console.mjs`（esbuild）合并压缩为 1 个 `console.css` 与精简 JS；宿主 `assets pack` 预压缩 gzip 并签入 bundle，`serve_asset` 零开销下发 gzip + ETag/304 + immutable；大型 JSON API gzip；Service Worker 外壳缓存使二次进入静态资源 0 网络字节。 |

## 1. 规范与参考（2026 最新）

- **Material 3 Expressive**（m3.material.io，Material I/O 2026 / Compose Material 3 1.5.0 stable）：spatial spring 用于位置/尺寸（允许轻微回弹），effects 曲线用于颜色/透明度（不回弹）；形状层级 chips/cards/drawer/sheets；tonal 层替代重投影；导航抽屉、命令搜索、segmented buttons、状态色固定。参考 `https://m3.material.io/`、`https://m3.material.io/blog/building-with-m3-expressive`、`https://m3.material.io/blog/m3-expressive-motion-theming`。
- **Apple HIG**：leading 导航入口与抽屉方向一致；触控目标 ≥44×44pt；手势可中断、带距离/速度阈值；跟手位移仅改 transform/opacity；焦点恢复与 `inert` 背景；尊重 `prefers-reduced-motion`；安全区 `env(safe-area-inset-*)`。
- **WCAG 2.2 AA**：正文/控件对比 ≥4.5:1、大字 ≥3:1；焦点环 3px 可见；不靠颜色单独传达状态；360/390/1280 无横向溢出；`prefers-contrast` / `forced-colors` 支持；触控目标不因密集排版缩小。
- **项目约束**：零外部网络资源、零构建即可由宿主直接服务、旧 `tests/ui_prod_check` 夹具兼容；控制台继续只监听回环。

## 2. 关键设计 2–3 方案实测对比

完整数据见 `docs/console-design-options-6.0.0.json`。

### 2.1 抽屉手势实现（根因方案对比）

| 方案 | 实测 | 结论 |
| --- | --- | --- |
| A 旧 `drawer-in … both` 关键帧 | 60 帧拖动中 **0 帧**产生真实位移；transform 始终 `matrix(1,0,0,1,0,0)`；仅遮罩变化 | 拒绝（bug 根因） |
| **B translate3d 状态机 + 非被动 touchmove（采用）** | 真实 CDP touch 事件下 **56/60 帧**跟手位移，单帧读取 0.705 ms；左滑关闭后 `hidden=true`、`aria-expanded=false`、背景 `inert=false`、焦点回到菜单；支持小位移回弹、快速轻扫、取消手势、减少动效即时开关 | **采用** |
| C Web Animations API 固定时长补间 | 能做结束动画，但跟手插值需要每帧 cancel/recreate，额外抽象且无法复用浏览器合成器 | 拒绝 |

### 2.2 视觉排版方向（390×844 实测）

| 方案 | 首页 Hero 底边 | 可视最近功能行 | 对比度审计 | 结论 |
| --- | --- | --- | --- | --- |
| **A 墨韵 · 编辑部纸感（采用）** | 354 px | 4 行 | 30 状态 0 违规 | **采用**：衬线刊头辨识度、分组纸面密度高、主题自适应完整 |
| B 纯 M3E 无衬线粗黑（页题 system-ui 800/26px） | 356 px | 4 行 | 同结构 | 拒绝：中文 800 字重视觉噪、缺少品牌气质，高度无收益 |
| C 数据密集无 Hero/快捷入口 | 347 px（文档高度 1159 vs 1267） | 4 行 | 同结构 | 拒绝：少 108px 却丢失在岗状态领航与快捷入口，且仍需底部导航/最近列表 |

### 2.3 字体与组件层级

- 页题/Hero/设置分节标题：`Noto Serif CJK SC`（回退 Source Han Serif / Songti / Georgia），字重 700、略紧字距；正文 `system-ui`/平台中文无衬线 400–600；数字/时间/计数等宽。
- 按钮：主操作 filled primary；次级动作改为无边框 text/tonal 样式（默认透明底，hover 仅轻 tonal 状态层），危险操作 error-container；同排按钮减少描边噪音。胶囊按压时圆角向 16px 形变（M3E shape morph）并在 160ms 回弹。
- 列表：`.work-list` / 首页最近 / 分类面板为单张纸面，行间 1px hairline，行高 58–64px；图标底板 34–38px 圆角 11–12px；避免多层嵌套圆角卡片。
- 首页：Hero 采用纸面晨光渐变 + 点阵纹理 + 机器人轨道；读数三列以 hairline 分隔（不再三张独立小卡）；快捷入口合并为四等分单条；机器人账号与实时动态保持纸面分组。
- 外观页 ≥900px 双栏：实时预览 sticky 左栏、配置右栏；移动端单栏紧凑。设置页四分段 M3 segmented。

## 3. 抽屉手势状态机细节

- 状态：`closed(hidden)` → `.open`（CSS transition `translate3d(0)`） ↔ `.dragging`（transition none，`translate3d(dx)`，遮罩 opacity = progress） ↔ `.settling`（关闭 220ms cubic-bezier(.2,0,0,1) → 结束隐藏）。
- 方向判定：移动 >10px 且纵向位移 ≤1.15×横向；左滑进入关闭拖拽；右滑进入打开；取消/纵向滚动不激活。
- 判定：关闭满足 `dx < -min(68, 22%w)` 或 `dx < -min(48, 14%w) && vx < -0.45`；打开对称；松手后 suppressClick 260ms 防误触导航项。
- Android 真实触摸：`touchmove` 捕获非被动监听在已激活横向拖拽时 `preventDefault()`，阻止 Chromium 触发 `pointercancel`。
- 可访问性：打开时 `.app-shell[inert]`、焦点移入 drawer、`aria-expanded=true`、焦点陷阱、Esc / 遮罩点击 / Alt+M；关闭后焦点恢复到打开者；`prefers-reduced-motion` 立即完成。
- 原有首页右滑抽屉、左缘 24px 右滑、主页面左右滑切 Dock 页、二级页右滑返回等手势保留。

## 4. 命令面板（M3 Expressive search / command palette）

- 入口：顶栏胶囊按钮 `#btn-palette`（移动端 44px 图标，桌面「搜索 ⌘K」）或 `Ctrl/Cmd+K`；在无页内搜索框的页面按 `/` 也可打开；有页内搜索框的页面 `/` 保持聚焦页内搜索。
- 索引：页面、四类设置分区、28 个功能、全部插件指令（带前缀，跳帮助并附带搜索词）、快捷操作（切换深浅色/刷新/离线安装）。
- 交互：输入同步筛选（实测 2.63ms/次），NFKC + 多词 AND；结果按组连续分组（不重复组头）、最多 40 条；`↑↓/Home/End/Enter/Esc/Tab` 完整键盘、`aria-activedescendant`、点击/悬停高亮；移动端底部 sheet，桌面居中搜索浮层；打开时 `inert` 背景，关闭恢复焦点。

## 5. 静态资源、压缩与 PWA

- 源码 `res/console-src/`；构建 `node scripts/build_console.mjs`（esbuild 0.28.2，可用本地 `ESBUILD_BIN`）输出 `res/console/{console.css,app.css,app.js,workspace.js,theme.js,sw.js}`，`index.html` 仅加载 `console.css`、`workspace.js`、`app.js`。
- 宿主 `assets pack`：文本 ≥512B 预压缩 `.gz` 并纳入同一签名 `bundle.json`（34 条签名资源）；`assets install` 全量验签；启动加载内存缓存并关联 gz 变体。
- 宿主 `serve_asset`：Accept-Encoding 含 gzip 时下发 `.gz`，`Content-Encoding: gzip`、`Vary: Accept-Encoding`、`ETag`、`If-None-Match → 304`；签名资源 `private, max-age=31536000, immutable`，manifest 1h，index no-store。
- 宿主 API：`/api/state`、`/api/logs`、`/api/events`、`/api/help` 在 >1KB 且支持 gzip 时压缩（level 4）；生产 `/api/state` 311KB→73,486B。
- Service Worker `sw.js`：版本 `acumen-console-6.0.0`，安装预缓存 shell 静态资源；仅同源静态 GET 缓存优先，导航与 `/api/` 永远走网络；activate 清理旧 cache 并 `clients.claim()`；注册延迟到 load 后空闲回调。
- 实测（真实 Chromium 390×844，3 次中位，`docs/performance/console-6.0.0.json`）：冷传输 1400→312 KB（**4.49×**）、JS 677→153 KB（**4.42×**）、CSS 366→56 KB（**6.54×**）、请求 20→11；暖传输 311→81 KB（**3.84×**，静态资源 0 字节）；拖拽更新 0.705 ms/帧且 56/60 帧真实移动；命令面板首开 33.4 ms、筛选 2.63 ms；冷启动 FCP 中位 84 ms、DCL 106 ms。

## 6. 验证

- `scripts/ui_v6_e2e.mjs` 生产 **27/27**：真实触摸 CDP Input（点击开→左滑关、首页右滑开→再左滑关、小位移回弹、快扫、取消、Esc/遮罩/Alt+M、减少动效）、命令面板搜索/分组/键盘/Enter 执行/焦点、衬线页题、首屏密度、44px 目标、360/390/1280 无溢出、PWA 外壳缓存、零 JS 异常。结果 `docs/ui-v6-results.json`。
- `scripts/ui_contrast_v6.mjs` 30 个状态（13 页 × 浅深 + 抽屉 + 命令面板 × 浅深）**0 违规 / 0 JS 错误**：`docs/contrast-6.0.0.json`。
- `scripts/ui_prod_check.mjs` 生产只读 **30/30**：`docs/prod-ui-results-6.0.0.json`；`tests/ui_prod_check.py` 夹具通过。
- 既有 `scripts/ui_quality_3_23_e2e.mjs` 生产 **20/20**（`docs/ui-quality-6.0.0.json`）；`scripts/ui_audit.mjs` 生产 **43/43**（`docs/console-ui-audit-6.0.0.json`）。
- 宿主：`cargo test --locked --offline -p acumen-host` **21 passed / 0 failed / 6 ignored**；`tests/update_assets.py` 全过（签名热更 34 文件、篡改拒绝、核心回滚/健康）。

## 7. 文件

- 宿主：`crates/host/src/console/mod.rs`、`console/state.rs`、`console/logs.rs`、`console/config.rs`、`repo_publish.rs`。
- 前端源：`res/console-src/`；构建：`scripts/build_console.mjs`；输出：`res/console/`。
- 测试/证据：`scripts/ui_v6_e2e.mjs`、`scripts/ui_contrast_v6.mjs`、`scripts/ui_perf_v6.mjs`、`docs/ui-v6-results.json`、`docs/contrast-6.0.0.json`、`docs/performance/console-6.0.0.json`、`docs/console-design-options-6.0.0.json`、`docs/screenshots/v600/`、`docs/release-6.0.0.json`、`docs/production-6.0.0.json`。
