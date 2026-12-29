# 04 · 设计体系扫描：daisyUI、MICL、GOV.UK、Carbon、Spectrum、Vercel/Geist 与前沿参考

> 扫描时间 2026-12-29。对象：Acumen 聊天长图卡片系统——480–760 CSS px 宽、中文、QQ/微信群图片，覆盖 OAI 回复 / 帮助 / 统计 / AI 资讯四类卡；Chromium 截图为 PNG/JPEG，按北京时间切深浅色。
> 取材：官方文档、发布记录与 2026 年公开资料；数值未另注者来自官方页面。**“采用结论”只针对卡片系统，不替控制台 WebUI 做决定。**

## 0. 一页结论

| 体系 | 一句话 | 对卡片 | 只偷一件 |
|---|---|---|---|
| daisyUI 5 | Tailwind 原生组件类库，把主题当商品 | 部分采用 | 语义色成对 `x`/`x-content` + 形状令牌集中 |
| MICL / Fluent 2 / M3E | 原生 HTML 的 M3 Expressive + 微软公开体系 | 部分采用 | 三档对比度方案；表达性形状只留给“回复”一类 |
| GOV.UK Design System 6 | 公共服务的证据型系统 | 部分采用 | 功能色命名、可读文案、语义标题层级 |
| IBM Carbon 11 | 企业高密度 + AI 内容一等公民 | 部分采用 | productive/expressive 双密度开关 + provenance 语义 |
| Adobe Spectrum 2 | token 契约 + React Aria 行为底座 | 组件不采用，架构部分采用 | 三层 token（global→alias→component）与意图命名 |
| Vercel Geist + UI SDK | 开发者极简 + 给 agent 的行为层 | 部分采用 | “颜色只做状态”、shadow-as-border、双面卡片 |
| 前沿五家 | Linear / Stripe / Raycast / Notion 3.0 / Arc→Dia×Rams | 参考 | 三输入主题生成；`tnum`；单一标点色；Rams 删减审计 |

## 1. 体系扫描

### 1.1 daisyUI 5｜把主题当商品

**定位与哲学**：Tailwind 原生组件类库，CSS-only、零运行时 JS；35 个内置主题加 Theme Builder，把“换肤”做成消费者功能。**度量与排版**：不自建字阶与间距，直接吃 Tailwind 默认（14px 正文、4/8px 步进）；只治理形状与尺寸：`--radius-selector/field/box`、`--size-selector/field`、`--border`、`--depth`、`--noise`。**组件语法**：语义类加修饰子（`btn btn-primary btn-soft`、`card`、`badge`、`alert`、`stat`、`chat`、`timeline`）；5.x 新增 List、Status、Fieldset、Filter、Validator、Dock，下拉用 popover API。**颜色**：角色成对 `--color-x` / `--color-x-content`，`base-100/200/300`；v5 一个变量存完整色值，内置主题写 OKLCH，透明用 `color-mix()`，主题声明 `color-scheme`。**动效与密度**：无动效语言；无密度模式，仅 table 多尺寸。**可访问性**：HTML 责任在用户，`color-scheme` 帮 UA 画对控件，对比度由主题作者自担。**反模式**：自定义等于覆盖变量，迅速变 class 汤；35 套主题的测试矩阵不可维护；默认观感甜，放进信息卡显轻浮。**工程代价**：极低（按需发 CSS，5.0 体积降约 61%），但锁 Tailwind 4；卡片 HTML 是自包含字符串，引入构建链不划算。**审美**：SaaS 友好，糖水感。

> **采用结论｜部分采用**：只借三条契约——(1) 角色与前景成对命名（给 `--primary`、`--mint` 补 `-on-*`）；(2) 形状令牌集中（OAI 的 28/20/16/14/12/10/5/999px 散落，收成 4 档）；(3) 每个主题显式 `color-scheme`。不采用：类名体系、35 主题、depth/noise，以及把 Tailwind 构建引入卡片渲染的任何路径。

### 1.2 MICL、M3 Expressive 与微软 Fluent 2｜平台语言落到 Web

**先校正名字**：公开检索里 MICL 不是微软——是 `material-inspired-component-library`（npm，2026 年 v10），纯 Web 的 Material 3 Expressive 实现，自称 `material-web` 的继任者；微软的公开实践叫 Fluent 2。**MICL**：原生 HTML 加现代 CSS，无自定义元素、近零 JS（约 14 kB gzip）：`<dialog>` 即对话框、popover 即菜单、`<progress>` 即进度条；31 个组件、11 套主题（每套 light/dark 加 medium/high contrast 四方案）、默认 Google Sans；押注 container style queries、typed `attr()`、`clip-path: shape()`、anchor positioning，Chromium 最优。**M3 Expressive（底座）**：46 项研究、18,000+ 参与者；shape scale 4→48dp 加 35 个非矩形形状；spring 动效分 spatial（位置/尺寸可 overshoot）与 effects（颜色/透明度 must be critically damped）；15 个字体角色加 emphasized 变体，Roboto Flex 可变轴；官方称关键元素识别快至 4×。**Fluent 2**：三层 token、type ramp 12→68px、4px 网格、radius 4/8；真正的资产是 Inclusive Design 原则与每控件必配的 a11y 检查。**反模式**：表达性形状与弹性动效入侵密集内容；M3 的 tonal 槽（surface-container-lowest…highest）让主题作者背 30+ 槽；依赖新 CSS；默认字体无中文。**工程代价**：MICL 极小无构建；Fluent 2 与 M3 组件层重。**审美**：圆润、乐观、高饱和可玩；Fluent 更“办公”。

> **采用结论｜部分采用**：Acumen 已在用 M3E 命名（OAI 卡 v2 的 28/12 不对称圆角、AI 资讯的 m3e.css），保留但收口——表达性形状只留在“回复卡头像/气泡”和 callout 直条，不扩散到 35 形状；M3E 的 spatial/effects 二分给控制台过渡，不进 PNG。借 MICL 的“原生元素加无 JS 状态”给未来的 HTML 卡预览；借其 medium/high contrast 方案，为深色卡加一档 `contrast=high`。不采用 Google Sans、tonal 槽扩张、35 形状。

### 1.3 GOV.UK Design System（govuk-frontend 6.x）｜公共服务的证据型系统

**定位**：为公共服务而非品牌；“do the hard work to make it simple”，每个组件挂用户研究证据；one thing per page。**度量与排版**：GDS Transport（授权字体，回退 Arial，无中文）；2026 年 v6 把新 type scale 设为默认、砍掉 14px 档、最小 16px；行高 1.25/1.3、行宽约 66 字符、黄底黑字 focus 样式、5px 基数间距。**组件语法**：Nunjucks macro 加 `govuk-*` BEM，components / patterns 二分；error summary 锚点跳转、summary list、task list、warning text、panel；2026 年新增 Interruption panel（6.4）、Feedback 与 Language navigation（6.5，Trial）、Generic header（6.3）。**颜色**：v6 把 applied colours 改名 functional colours 并暴露为 CSS 自定义属性（`govuk-functional-colour(text)`），采用品牌调色板 v1.0；不提供官方深色模式，就是一套高对比主题。**动效与密度**：几乎不动；低—中密度，面向低阅读年龄。**可访问性**：行业基准——WCAG 2.2 AA 审计、读屏实测、每组件 accessibility 说明、accessibility statement 模式。**反模式**：卡片仪表盘、行话、一页多问、placeholder 当 label、纯图标按钮、超出 token 的“美化”。**工程代价**：Dart Sass 加 Nunjucks、框架无关；v6 破坏性升级（Sass 版本、type scale、颜色改名）是真的疼。**审美**：朴素、权威、可审计，克制的政府黄。

> **采用结论｜部分采用**：借纪律不借尺寸。① Acumen 的 `--ink/--surface/--line` 已是功能色思路，再把 `--primary` 拆成 action 与 success 两个语义；② 帮助卡借 error summary 模式，顶部“速查要点”可锚点；③ 卡 HTML 守 h1→h2 层级与 `<article>`，供读屏与 AI 浏览器；④ 页脚写生成时间与版本；⑤ 文案一条一事。不采用：16px 起跳与宽松留白（480px 群图要 12.5–15px 正文）、GDS Transport、取消深浅切换。

### 1.4 IBM Carbon 11（+ Carbon for AI）｜高密度与 AI 内容的一等公民

**定位**：企业数据产品的系统化答案，2x Grid 的开放实现；Carbon for AI 把“哪些内容是 AI 生成的”做成组件级语义。**度量与排版**：IBM Plex Sans/Mono/Serif；两套 type set：productive（body 14px，紧）与 expressive（body 16px，松、标题更大）；2x Grid（8px mini-unit、2px 细粒度）；间距 `$spacing-01..13`（2→160px）；控件高 32/40/48。**组件语法**：80+ 组件，用 tile 而非 card；每组件 sm→xl 与 fluid 变体；data table 是招牌。AI label（2026 稳定）默认 16→64px，inline 16/18/22px 分别配 12/14/16px 字；explainability popover；用户改写后撤掉 AI 样式换 revert 按钮。2026 年：DTCG JSON 成为 token 真源、MCP server 公开预览、`@carbon/ai-chat` 1.x。**颜色**：四主题 White/Gray 10/Gray 90/Gray 100；约 234 个主题色 token（含 21 个 AI aura）；interactive blue-60 #0f62fe（白）/ blue-50 #4589ff（深）；AI 以 “light as metaphor”：`ai-aura-*` 渐变与内阴影。**动效**：productive（快，70–240ms）与 expressive（到 400ms 级）两套曲线，带 reduced-motion。**密度**：企业系统里最高，productive 即密集默认。**可访问性**：WCAG AA，每组件有 Accessibility 专页、键盘模型、2px focus ring。**反模式**：卡片墙；密集表格用 expressive；用 aura 做装饰；同屏混用两套 type set；tile 套 tile。**工程代价**：重（Sass、234 token、DTCG、React/Web Components 双栈）。**审美**：冷、工程化、瑞士网格、IBM 蓝，可信里带工业感。

> **采用结论｜部分采用**：(1) 把 productive/expressive 双密度当作内容类型开关——OAI 回复卡已是 expressive（15px/1.68），帮助/房间/模型卡应为 productive（12.5–13.5px），显式化成两套 token 而非散落字号；(2) 偷 AI label 的**语义**不要外观：回复卡页脚加 provenance 行（模型·工具·时间·可复核），明确禁 aura/glow（QQ 压缩与深色会脏）；(3) 2px 基线网格。不采用：Plex（无中文）、234 token、Carbon 动效（静图无关）。

### 1.5 Adobe Spectrum 2｜token 是契约，行为是底座

**定位**：Adobe 全产品线的统一语言；S2 于 2024 发布，`@react-spectrum/s2` 2025-12-16 到 1.0，`@adobe/spectrum-tokens` 15.x；三层 token（global → alias → component，约 2,495 个），light/dark/wireframe 三主题。**度量与排版**：Adobe Clean Spectrum VF（可变）加 Source Code Pro；20 色相 × 16 阶（100–1600）、灰 25–1000；尺寸/间距用百进制刻度（spacing-100…）；控件 32/40/48。**组件语法**：100+ 组件；底座是 React Aria Components（键盘/焦点/读屏行为在最底层）加 style macro（构建期编译成类，免 Provider）；2026 年配 codemod、Agent Skill（`npx skills add … migrate-react-spectrum-v3-to-s2`）、MCP server。**颜色**：按用途命名 accent/informative/negative/positive/notice/neutral，94 个语义色 token；主蓝偏靛（light blue-900 = rgb(59,99,251)）；wireframe 主题。**动效与密度**：token 化时长曲线、尊重 reduced motion；密度用 size 加 desktop/mobile scale 表达，中高。**可访问性**：最强项——行为即规范（焦点环、forced-colors、高对比、读屏），不是“文档建议”。**反模式**：按色相取 token、S1/S2 混用、`UNSAFE_overrides`、wireframe 上生产、macro 需要支持 macro 的 bundler。**工程代价**：高（2,500 token、91 个组件 token 文件、macro 编译、React 19）。**审美**：克制、精致、印刷级排版。

> **采用结论｜不采用组件层，部分采用 token 架构**：Acumen 卡片 token 现在是用途名与写死值混用，且 `--success` 与 `--primary` 同为 #047857——照 Spectrum 补三层：global（zinc/emerald 色阶）→ alias（surface-base/text-muted/accent/success）→ component（card-bg/stat-value），四类卡才能共用一份色阶、一键换肤；`.callout.warn/error/success` 的意图命名已对，保留。不采用：style macro、React Aria、2,500 token、Adobe Clean（无中文）。

### 1.6 Vercel Geist + Vercel UI SDK｜开发者极简与“给 agent 的行为层”

**定位**：Geist 是 Vercel 的设计系统（72 个组件、4 套字体、高对比色板），审美是“开发者工具极简”：白底 #171717 墨色、发丝线、`--ds-shadow-border: 0 0 0 1px rgba(0,0,0,.08)` 以阴影当边。2026-11 的新变量是 **Vercel UI SDK**（vercel-labs/ui，Apache-2.0，0.1.0-beta）：不是组件库，而是给 AI coding agent 的 headless 行为层——50+ 行为原语（`createPopup`、`createSelection`、`createRovingFocus`、`createListbox`、`createVirtualizer`…），一次定义，React 19 / Vue 3.5 / Svelte 5.33 / Solid 2 / Web Components 共用；带 agent bridge（`snapshot/act/query`，动作标 `details.source === "agent"` 且可取消）和 `ui-sdk` skill；官方自报工具调用少 69%、耗时少 61%。**度量与排版**：Geist Sans/Mono/Serif/Pixel 四套同度量（UPM 1000、cap 710、x-height 530）；2026-04 Geist Serif 带 ELSH 轴（点的形状：Regular/Square/Triangle/Heart）；显示级负字距 −2.4 到 −3.84px；UI 14px、按钮 32px 高/6px 圆角（large 40/8/16）、弹层行 36px。**组件语法与颜色**：color prop 只收 token（`var(--ds-blue-700)`）；分段式 Switch；深色 primary `rgb(237,237,237)` on `rgb(10,10,10)`；工作流色只做状态（ship #ff5b4f、preview #de1d8d、ready #0a72ef）。**动效与密度**：动效极少；高密度（32px 控件、36px 行），用 1px 线而非盒子分组。**可访问性**：色板自称高对比可访问；行为层沿用 Radix/Base UI/React Aria 的键盘/焦点约定；agent bridge 把状态暴露给机器。**反模式**：全黑白同质；32px 控件低于移动 44px 触达；12px mono 标签；beta API 会变；ELSH 对中文无意义。**工程代价**：Geist 中等；UI SDK 是 beta 但 headless、耦合低。**审美**：冷、精确、留白加发丝线。

> **采用结论｜部分采用**：(1) 浅色卡已是“1px 线加极浅阴影”（`--card-shadow: 0 2px 8px rgba(9,9,11,.06)`），可再借内描边提亮；(2) “颜色只做状态”照出 Acumen 的问题——emerald 一色兼任 primary/success/mint，且 `--success == --primary`，应拆开或用形状/图标分担；(3) 借 `source === agent` 做“双面卡”：页脚 provenance，HTML 用 `<article data-card>`、`<time datetime>`，人读图、机读 HTML；(4) UI SDK 不用于 PNG 卡，留给控制台。不采用：Geist 字体、32px 触达、像素字体。

### 1.7 前沿参考（5 家）

**Linear**｜2026-03 的 “calmer interface”，两条原则 “Don't compete for attention you haven't earned”“Structure should be felt, not seen”。冷蓝灰转向更暖、更低饱和的灰；主题从 3 个输入（base color / accent / contrast）在 LCH 里生成，取代每主题约 98 个手写变量（100+ 色变量）；Inter Display 加 Inter，行高 1.25–1.4；chrome 松、内容密；无彩色 UI 加单点缀 #7170ff。→ 偷“三输入主题生成”（六类 seed 主题正合适），不偷深色优先与 GPU 玻璃。

**Stripe**｜字体驱动：Söhne 可变，展示级 weight 300 加随字号加深的负字距、ss01 单层 a、金额 `tnum`；墨色 #061b31、紫 #533afd、橙紫渐变网格；2025 年重做官网时公开承认渐变波难缩放而退役。→ 偷 `tnum`（已有）与 ID 用 mono；不偷 300 细体（中文小字会虚）与渐变网格（压缩出色带）。

**Raycast v2**｜2026 年随 macOS Tahoe 重做，“每个像素都是新的”，吸收 Liquid Glass；近黑偏蓝 #07080a、分层阴影加发丝线、Raycast Red #FF6363 只作标点。→ 偷“单一标点色”与深色微蓝调；不偷玻璃。

**Notion 3.0**｜2025-09-18：反星芒图标的 AI 语言——手绘线条小人（Rive 状态机）表达 thinking/error/confirm，暖调 easing；第三方拆解的 Notion Sans 展示级 80→18px/600、正文 16/400/1.55；粉彩分类卡。→ 偷“AI 状态用一套自绘字形”；分类浅底 8–12% 已用 color-mix 实现；不偷奶白暖调（Zinc 加翡翠的冷是身份）。

**Arc → Dia × Rams**｜Arc 2025-05-27 停止开发，复盘的 “novelty tax”：太不同、学习成本高、回报低；Dia 转向 “simplicity first”。Rams 的 “Weniger, aber besser / as little design as possible” 是静默 UI 回潮的底。→ 图片卡没有 hover、没有 tooltip、没有教程，所有新意在一瞥里付税：用 Rams 做删减审计（480px 上已有 12px 外边距 + 18px 内边距 + 28/12 圆角 + 边框 + 阴影 + 品牌行 + 命令胶囊 + 时间胶囊 + 页脚，chrome 占比偏高）。不偷 Arc 式实验。

## 2. 2027 前沿变量（七条）

1. **可变字体**：西文已默认（Roboto Flex、Adobe Clean Spectrum VF、Geist Serif 的 ELSH 轴）；中文 VF 体积大（MiSans VF、HarmonyOS Sans SC VF），要按约 3500 常用字 subset；一个 VF 多轴替代四个静态文件。卡片层面：`opsz` 加 `clamp()` 让 480 与 760 宽共用字阶。
2. **OKLCH**：Tailwind 4、daisyUI 5、Linear 的 LCH 生成把它推成事实标准；`color-mix(in oklch, …)` 已是 OAI CSS 的日常。2027 的规范做法 = OKLCH 存源 + 构建期算 WCAG 比值 + sRGB 交付（Spectrum 仍输出 rgb()，即“感知空间设计、sRGB 交付”）。注意 OKLCH 对比度不等于 WCAG 比值，APCA 仍非规范。
3. **容器查询**：基线能力；`@container` 加 `cqw` 加 `clamp()`；样式查询（`@container style(--x: y)`）Chromium 可用（MICL 在用）。对卡片：一份样式服务 480/608/640/760 四档。
4. **glass 收敛**：Liquid Glass（iOS 26）把玻璃推上台也暴露了它——实测 1.5:1 对比度、54 个首页仅 4 个尊重 `prefers-reduced-transparency`、55% SaaS 首页用 blur 已不是工艺信号；共识是玻璃只上导航/浮层，正文层禁入。progressive blur 是 3–8 层带 mask 的 backdrop-filter 叠层（CSSWG #13288 在讨论 `filter-mask`，尚无原生）；渲染约束大面 ≤24px blur、每边 ≤4–6 条、每屏约 3 个玻璃面。对卡片等于 0 玻璃。
5. **AI-native 卡片**：从“AI 徽标”转向 provenance / confidence / undo / approval 四件套（Carbon AI label 加 explainability、`@carbon/ai-chat`、Notion 自绘状态）；“two readers”——页面要同时给人读和被 AI 浏览器读（语义 HTML、明确 label）。设计系统开始分发 agent 资产：Carbon MCP（预览）、Spectrum MCP 加 Agent Skills、daisyUI `llms.txt`、Vercel `ui-sdk` skill、DTCG JSON 作真源。
6. **密度回归**：Linear、Raycast、Carbon productive 说明信息密度重新成为卖点；统计卡从大数字块退回紧凑读数胶囊（OAI 的 `.stat` 胶囊条已走对）。但图片卡是像素预算问题：QQ 缩略图里 12px 字只剩 3–6 个物理像素，密度必须靠字重与对比度兜底，不能只靠缩小字号。
7. **可访问性法规**：EAA 自 2025-06-28 生效、成员国各自执法（德国 BFSG 最高 €10 万），既有服务过渡到 2030-06-28；EN 301 549 v4.1.1（对齐 WCAG 2.2）2026-09 发布、OJ 引用待定；法律锚点仍是 WCAG 2.2 AA。WCAG 3.0 工作草案（2026-09-10）改为 Bronze/Silver/Gold 分级评分、assertions、纳入 AI 偏见与可解释性；W3C 承诺 3 不取代 2；CR 约 2027、REC 2028–29。落地：target-size 24px（2.2 AA）、focus-appearance、不靠颜色单一编码；群图不受 EAA 直接管，但“图必有文回退”应是纪律（Acumen 的 `to_text()` 已具备）。

## 3. 汇总映射：Acumen 卡片现在做什么

现状数字：OAI 480px（2×）、帮助 640px、AI 资讯 608px（默认 scale 3.0）、统计 760px（`chart_width`，clamp 600–960）。四套宽度、四套字号、两套 token 命名（Zinc 与 M3E）。

| 维度 | 现状（2026-12） | 借自 | 动作（级别） |
|---|---|---|---|
| 令牌 | 用途名与写死值混用；`--success` = `--primary` = #047857；`--ink-faint` 在 surface 上 4.83/5.25 刚过 AA，落到 surface-mid 仅 4.40/4.41 | Spectrum 三层 + GOV.UK 功能色 + daisyUI x-content | 三层化；拆 success；规则禁止 ink-faint 上 surface-mid（P0） |
| 排版 | OAI 27/15/13.5/12.5/11.5；资讯 20 根/27.5/17.5；帮助另一套 | Carbon 双密度 + CJK VF | 两档密度 token + 一条 clamp 字阶（P1） |
| 宽度 | 480/608/640/760 四份样式 | 容器查询 | 一份 card.css + `@container`（P1） |
| 形状 | 28/20/16/14/12/10/5/999px | daisyUI radius 令牌 + M3E shape | 收成 4–5 档（P2） |
| AI 语义 | 无 provenance | Carbon AI label + Vercel source=agent | 页脚来源行 + `<time>` + `data-card`（P1） |
| 可访问性 | `to_text()` 回退、对比度 JSON 回归已有 | GOV.UK + WCAG 2.2 | 加 `contrast=high` 档；给图片消息补 alt/summary（P2） |

P0（本周可做）：拆 `--success`、锁死 ink-faint 使用面、把现有 token 生成一张 WCAG 比值表进测试。
P1（一个版本内）：双密度 token、provenance 页脚、`@container` 合并、OKLCH 源。
P2（观察）：CJK VF 子集试点（MiSans VF 3500 字，比像素差与字节）、`contrast=high`、形状收敛。

明确不采用（一票否决）：daisyUI 类库与 Tailwind 构建、M3E 35 形状与弹性动效、Carbon aura、Spectrum style macro 与 React Aria、Geist 字体与像素字体、一切玻璃与渐变网格、300 细体大标题。

## 4. 2030–2040：从风格周期到“预算制设计”

我的判断：下一个十年的设计语言不再由风格词定义，而由三份预算定义——注意力预算、可读性预算、能耗/带宽预算。玻璃之后还会有新的表面材质，但那是周期；沉淀下来的是记账方式。风格会继续换皮，账本不会。

**会沉淀的五件事。** 第一，语义令牌加 DTCG 这类机器可读规范加法规化的对比度/触达校验，从评审意见变成编译期约束；设计系统的竞争力从“组件数量”转为“约束强度”，谁能把 EAA 与 WCAG 2.2 变成 CI 里的红叉，谁就能被采用。第二，人机双读者的结构：同一内容既有给人看的栅格形态，也有给 agent 读的语义形态；静态卡片不会消失，但会变成双面件——一张 PNG 加一段 JSON/HTML（来源、时间、模型、工具、置信、可复核链接）。第三，感知均匀色彩空间（OKLCH 及后继）作为唯一色源，明暗与高对比从“主题”降级为“派生参数”，Linear 的三输入生成已是雏形。第四，中文可读性工程：按字集子集化的 CJK 可变字体、光学尺寸、汉字字重—字号—对比的联合校准——这会是中文设计系统区别于西方体系的主战场。第五，“密度即尊重”：群聊与截图场景里注意力以毫秒计，回到“一屏结论加折叠证据”的两级信息架构。

**会消失的五件事。** 装饰性的玻璃与液态材质、AI 星芒图标、渐变网格的炫技——不是审美问题，是对比度法规、reduce-transparency 和压缩传输把它们一起挤出正文层。主题商店（35 套主题那种）与每主题手写近百个变量的手工艺，会退化成 2–4 个参数。作为设计系统主要交付物的“组件库”，会被 headless 行为原语加 agent 可调用接口取代（Vercel UI SDK、React Aria、agent skills 与 MCP 是 2026 年的前奏）。15 档字阶、三层以上 elevation、大圆角加大阴影的“卡片感”作为默认，会留给真正需要分组的场景。设计稿评审会本身，则被可执行的 constraint check 与截图像素回归取代——Acumen 的卡片截图回归已经是提前下注。

**对静态信息卡片的具体影响。** 其一，双面卡片成为默认：PNG 负责群传播，HTML/JSON 负责机器读；`data-card` schema、页脚 provenance、`to_text()` 回退这三件套应在 2027 年前固化。其二，宽度收敛到 480/608/760 三档，一份 `@container` 样式，配 CJK 可变字体子集、opsz 与 productive/expressive 两档密度。其三，对比度预算入 CI：每对新 token 自动算 WCAG 2.2 比值并带一档高对比；像 `--ink-faint` 这样“差 0.1 就不过”的颜色要么淘汰，要么限定表面层级。其四，来源行会像食品配料表一样成为默认——模型、时间、工具、数据取数时间、可复核链接；“AI 生成”徽标本身会过时，因为 2030 年代所有卡片都是 AI 生成的。其五，“每人生成不同版式”的个性化卡片会失败：群聊是公共空间，同一请求必须对所有人同一版本；可复现、可审核、可截图传播胜过个性化。

所以 2030–2040 的“好看”不由风格定义，而由省下来的注意力与攒下来的信任定义。对 Acumen，现在最该下注的不是再换一次皮肤，而是把卡片做成“双面、可验证、两档密度、一份样式”的东西——这四件事到 2035 年都不会过时。

## 5. 来源

- daisyUI 5 release notes / roadmap：https://daisyui.com/docs/v5/ ；https://daisyui.com/docs/roadmap/
- MICL（material-inspired-component-library）：https://www.npmjs.com/package/material-inspired-component-library ；https://github.com/henkpb/micl
- Material 3 Expressive：https://developer.android.com/develop/ui/compose/designsystems/material3
- Fluent 2：https://fluent2.microsoft.design/
- GOV.UK Design System What's new / Roadmap：https://design-system.service.gov.uk/community/whats-new/ ；https://github.com/alphagov/govuk-frontend
- IBM Carbon for AI：https://www.carbondesignsystem.com/building-blocks/foundations/carbon-for-ai ；AI label：https://www.carbondesignsystem.com/building-blocks/core/components/ai-label/guidelines
- Adobe Spectrum 2：https://react-spectrum.adobe.com/migrating ；https://react-spectrum.adobe.com/releases/v1-0-0.md
- Vercel Geist：https://vercel.com/geist ；Vercel UI SDK：https://www.infoq.com/news/2026/11/vercel-ui-sdk/ ；https://ui-sdk.dev
- Linear design refresh：https://linear.app/now/behind-the-latest-design-refresh ；Linear Liquid Glass：https://linear.app/now/linear-liquid-glass
- Stripe：https://www.ycombinator.com/library/Nz-how-stripe-built-their-new-website
- Raycast v2：https://www.raycast.com/blog/the-new-raycast ；https://manual.raycast.com/new-in-v2
- Notion 3.0：https://launchscene.app/v/notion-3-0-agents
- Arc 停止开发 / Dia：https://www.zdnet.com/article/arc-reinvented-browsing-for-the-better-and-that-was-apparently-the-problem/
- WCAG 3.0 现状：https://www.w3.org/TR/wcag-3.0/ ；EAA / EN 301 549：https://eaacompliance.com/blog-news-en301549-v410-wcag22.html
- Progressive blur / CSSWG：https://lists.w3.org/Archives/Public/public-css-archive/2026Jan/0015.html
- 2027 趋势综述：https://www.tremoloo.com/blog/ui-design-trends-2027 ；https://stockio.com/blog/web-design-trends-2027
