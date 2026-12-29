# Acumen 设计系统研究 01：Material 3 Expressive、Mantine、shadcn/ui 与 Ant Design

> 研究日期 2026-12-29。版本基线：Material 3 Expressive（2025-05 随 Android 16 发布）、Mantine 9.x（9.0 于 2026-03）、shadcn/ui（CLI v4 于 2026-03；Base UI 于 2026-07 成为默认原语）、Ant Design 6.0 与 Ant Design X 2.0（2025-11-22，SEE Conf 2025）。数值未另注者取自官方文档/源码，二手整理值单独标注。
>
> Acumen 现状基线（后文“落地映射”的对照物）：`crates/plugins/*/res/cards/tokens.css`（`scripts/make-tokens.py` 生成，764 行）提供 M3 字阶、形状、颜色角色与 `--zw-*` 外壳 token；`m3e.css`（608 行）提供 `.md-card` / `.md-eyebrow` / `.md-callout` / `.md-seg` / `.md-pre` 等卡片基元；`oai.css` v3 走“shadcn/ui Zinc + 单一翡翠信号 × M3 Expressive 圆角”。版心宽度：OAI 480px、ai-news 608px、help 640px、GLES 608px；2× 出图，`effective_scale` 按 3200 万像素预算自动降倍率；暗色按北京时间切换。

## 1. Material 3 Expressive（Google）

### 1.1 设计哲学
M3 把颜色从“色值”提升为“角色”：任意 seed 经 HCT 生成 0–100 的 tonal palette，组件只引用 `primary` / `on-primary` / `primary-container` / `surface-container-*` 等角色，换色只换 seed，不碰版式。M3 Expressive（2025-05，Android 16）是 2014 年以来最大的一次更新：Google 称做了 46 项研究、18,000+ 名参与者、历时三年；眼动实验中关键元素被找到的速度最高快 4 倍，18–24 岁人群对 expressive 设计的偏好最高 87%。它把 color / shape / size / motion / containment 并列为表达手段：35 个形状与 shape morph、弹簧物理动效、emphasized 字阶，以及 button group、split button、floating toolbar、FAB menu、loading indicator 等新组件。核心是“表达强度可调”：同一套 token 分 standard 与 expressive 两档方案，工具型界面用 standard，hero 时刻用 expressive。

### 1.2 度量体系
- **字阶**：5 角色 × 3 尺寸 = 15 个基础档，Expressive 再加 15 个 emphasized 档；emphasized 要求尺寸与行高不变，只改字重与字距（Display / Headline / Title-L / Body 400→500，Title-M / S 与 Label 500→700）。基础 px：Display 57/64、45/52、36/44；Headline 32/40、28/36、24/32；Title 22/28、16/24、14/20；Body 16/24、14/20、12/16；Label 14/20、12/16、11/16。
- **形状**：none 0 / xs 4 / sm 8 / md 12 / lg 16 / lg-increased 20 / xl 28 / xl-increased 32 / xxl 48 / full。形状就是强调等级：越“时刻性”的元素圆角越大；35 个预设形状（cookie、clover、scallop 等）只用于选中、导航指示等强调位。
- **间距与栅格**：4dp 基线（2dp 只做组内缝隙）；窗口宽度类 compact <600、medium 600–839、expanded 840–1199、large 1200–1599、x-large ≥1600；compact 边距 16dp、medium 24dp；栅格 4/8/12 列，gutter 16/24dp。
- **高度与状态**：elevation 0–5，但 M3 以 `surface-container-lowest → highest` 的色调层级代替阴影，阴影只留给浮动层；状态层 hover 8% / focus 10% / pressed 10%；禁用文字 38%、容器 12%。
- **动效**：两族 token——spatial（位移、尺寸、旋转、圆角，可过冲）与 effects（颜色、透明度，临界阻尼不回弹）；expressive 方案 spatial 350/500/750ms、effects 150/200/300ms。公开整理的空间弹簧参数（damping / stiffness）：expressive fast 0.6/800、default 0.8/380、slow 0.8/200；standard 0.9/1400、0.9/700、0.9/300。Web 无 `spring()`，Acumen 已换算为三次贝塞尔（spatial-fast 350ms `cubic-bezier(0.42,1.67,0.21,0.9)`，spatial-default 500ms `cubic-bezier(0.38,1.21,0.22,1)`）。

### 1.3 组件语法
- 卡片三态 filled / elevated / outlined；基础圆角 12dp，Expressive 语境 16–28；内边距 16；标题 title-medium / title-large。
- 列表：单行 56、双行 72、三行 88dp，leading / trailing 图标 24dp。Expressive 的 segmented list 是一组共用轮廓：组外 20、组内 4、条目缝 2–3px，不画分隔线，“同组”由形状说出（`.md-seg` 已按此实现）。
- 按钮 40dp 高、full 圆角、label-large 14/20；button group 外 20 内 4；FAB 56；floating toolbar 64dp；chip 32dp；badge 6 / 16dp；divider 1dp `outline-variant`；snackbar 用 `inverse-surface`。
- 颜色角色成对出现：`primary / on-primary / primary-container / on-primary-container`，`surface-container-{lowest…highest} / on-surface / on-surface-variant / outline / outline-variant / inverse-surface`。文字只用 on-surface 三档与各容器配对的 on-*。
- 一个常被忽略的签名：非对称切角（`L L L xs`）。它比图标更便宜地传达“这块内容有始有终”；`.md-callout` 用它，OAI 卡用 `28 28 28 12`。

### 1.4 动效规律
弹簧可中断；空间类可过冲、效果类不回弹；expressive 只给 hero / 导航；shape morph 归 spatial。编排用 stagger（30–50ms）与“容器先扩张、内容后淡入”。静态图只借三条：一卡一个 hero；分组靠 containment；切角与点环充当状态签名。

### 1.5 信息密度
偏舒适：最小触控 48dp，列表 56dp 起，Expressive 进一步放大控件与留白；高密度只见于 data table 等局部。480px 卡面 16px 内边距约等于手机的 13dp，适合少条目、强层级的速报/封面，不适合 30 行清单。

### 1.6 可访问性与对比度
角色配对由 HCT tone 保证 AA：浅色 primary tone 40、container 90 / on-container 10；深色 primary tone 80、container 30 / on-container 90。触控 48dp；label-small 11sp 只做辅助；状态不只靠颜色；`prefers-reduced-motion` 下 spatial 归零、effects 缩短。注意 M3 没有 `on-surface-faint` 角色，Acumen 里它是自造层（多个 scheme 直接等于 `on-surface-variant`），必须单独验对比度。

### 1.7 典型反模式
把一切做成胶囊/大圆角（rounded-rectangle soup），层级消失；给颜色、透明度做过冲或 morph；在密集数据区用 expressive 弹簧与大控件；把动态取色当默认（同卡随壁纸变色——Acumen 用 seed 固定色相是对的）；切换 emphasized 导致重排；用阴影堆高度；可点区域小于 48dp。

### 1.8 工程代价
Compose 一等公民：`MotionScheme` 在 material3 1.4 稳定，`MaterialShapes` 与 morph 仍在 1.5 预发布（2026-10 进入 beta）；Views MDC 1.14 有 spring token 但未接入组件；Web 端 m3-web 处于维护模式，没有形状库与 morph。HTML/CSS 复刻要自建：spring→bezier 换算、几十个颜色角色 × 明暗 × 多个 seed。`tokens.css` 已 764 行，主要维护成本是角色配对与对比度校验。

### 1.9 审美取向
大胆、友好、有情绪：大圆角、强主色、非对称切角、点环记号、弹性动效；用 containment 把内容装进浅色容器，用量大却不吵。属于“温暖、乐观、表现力强”的一极。

### 1.10 采用结论与落地映射

| 判断 | 内容 | 落到 Acumen |
|---|---|---|
| 采用 | 形状阶梯、色调表面层级、segmented list、三档 ink、emphasized“只改字重”原则 | `--md-shape-*`、`.md-seg`、`.md-card`、`.md-type-*`；标题用 700/800 是对 PNG 缩放的补偿，保留 |
| 部分采用 | 4dp 间距（补 2px 组缝）；label-small 11–12px 仅限眉标/角标；inverse-surface 做代码块；点/环记号代替 35 形状 | `--md-space-1…8`、`.md-kicker .md-dot`、`.md-pre`、`.md-reading` |
| 不采用 | 动态取色、35 形状与 morph、48dp 触控、expressive 大过冲 | 静态图无交互，SVG 成本高、收益为零 |

## 2. Mantine

### 2.1 设计哲学
Mantine 是“开箱即用的合理默认 + 全部可用 CSS 变量改写”的 React 组件库。v7（2023-05）弃用 Emotion，改为 CSS Modules + CSS 变量，主题对象被编译成 `--mantine-*`；v8（2025-05）把全局样式拆成 `baseline.css` / `default-css-variables.css` / `global.css` 三个入口；v9（2026-03，要求 React 19.2）把字重变成变量（400 / 600 / 700），新增 `@mantine/schedule`、Scroller、Marquee 等组件与 `@mantine/mcp-server`。它不是宣言型系统，而是“可预测的五档刻度 + 组件级 CSS 变量（Styles API）”。

### 2.2 度量体系
- **五档刻度**（1rem=16px）：spacing xs 10 / sm 12 / md 16 / lg 20 / xl 32；radius xs 2 / sm 4 / md 8 / lg 16 / xl 32（defaultRadius md）；fontSizes 12 / 14 / 16 / 18 / 20；lineHeights 1.4 / 1.45 / 1.55 / 1.6 / 1.65。
- **标题**：h1 34/1.3、h2 26/1.35、h3 22/1.4、h4 18/1.45、h5 16/1.5、h6 14/1.5。
- **阴影** xs–xl 三层叠加，如 sm：`0 1px 3px rgba(0,0,0,.05), 0 10px 15px -5px rgba(0,0,0,.05), 0 7px 7px -5px rgba(0,0,0,.04)`。
- **尺寸与栅格**：控件高度 xs 30 / sm 36 / md 42 / lg 50 / xl 60；断点 36 / 48 / 62 / 75 / 88em（576–1408px）；Container xs 540 → xl 1320；Grid 12 列（gutter、span、offset）、SimpleGrid（cols、spacing、minColWidth）。
- **颜色**：每色 10 阶（0 最浅 → 9 最深）；`primaryShade { light: 6, dark: 8 }`（默认 blue-6 `#228be6`，深色 blue-8 `#1971c2`）；`autoContrast: false`、`luminanceThreshold: 0.3`（开启后按亮度阈值自动选黑/白字）；`focusRing: 'auto'`；`--mantine-scale` 控制整体 rem 缩放。

### 2.3 组件语法
- Paper：`padding` / `radius`（默认 md=8）/ `shadow`（xs–xl）/ `withBorder`（1px `--mantine-color-default-border`）；Card = Paper + `Card.Section`（`inheritPadding` 可让区块贴边），默认 radius md。
- Badge / Pill / Chip：Badge 高 16 / 20 / 24 / 28 / 32，`variant`: filled / light / outline / dot / default / white。`light` = 10% 同色底 + 同色字（`--mantine-primary-color-light`），`dot` 表状态——用“浅底同色字”代替实色块，是 Mantine 最有辨识度的语法。
- ThemeIcon、Text（`size` / `fw` / `dimmed` / `lineClamp`）、Table（`striped`、`withTableBorder`、`withRowBorders`、`verticalSpacing`、`Table.ScrollContainer`）、List、Divider、Alert（light / filled / outline / default + color + title + icon）等组件。
- 布局：Group / Stack / Flex（gap 走 spacing 档）、Grid / SimpleGrid / Container / Box。
- **Styles API**：`classNames` / `styles` / `vars` + 组件级 CSS 变量（`--paper-radius`、`--button-height`）；内部元素暴露 `data-variant`、`data-position`、`data-disabled`、`data-orientation` 等属性；`light-dark(a, b)` 由 postcss-preset-mantine 编译；`TypographyStylesProvider` 提供整段 prose 规则（h1–h6、p、列表、引用、code、pre、table）。

### 2.4 动效规律
没有物理弹簧：Transition（fade / scale / slide 等，250ms 级）、Collapse、Skeleton 闪烁、Progress；`theme.respectReducedMotion` 默认 true，reduced-motion 时禁用位移过渡。静态图可借的只有“字号—行高配对表”与 `light-dark()` 双值写法。

### 2.5 信息密度
默认中密度：md 控件 42px、md padding 16、正文 16/1.55；可降到 xs（30px 控件）。比 shadcn 松、比 M3 紧、比 AntD 默认松；Table 用 verticalSpacing 单独控行距。五档刻度覆盖所有属性，是四个系统里刻度最统一的。

### 2.6 可访问性与对比度
`:focus-visible` 自动焦点环（2px）；`autoContrast` + luminanceThreshold 0.3 给实色底自动选字色；`VisuallyHidden`、`useReducedMotion`、完整键盘与 aria。陷阱：light 主题 `dimmed` = gray-6 `#868e96`，白底仅约 3.3:1，只能做占位/提示，不能当说明正文；`light` variant 的 blue-6 白底约 3.0:1，也不适合小字。Acumen 用 `#047857`（白底约 5.9:1）做 primary 避开了这两个坑。

### 2.7 典型反模式
满屏 `variant="light"` → 浅彩色海洋、层级消失；用 `dimmed` 写说明正文；同一卡混用 md 42 与 xs 30 控件；`xl` 间距 32 在 480px 卡上过大；覆盖 `.m_xxx` 哈希类而不是用 Styles API / 变量；默认蓝 + 圆角 = 一眼 Mantine 模板；Paper 套 Paper 且 border + shadow + radius 三件套全上。

### 2.8 工程代价
运行时极小（CSS Modules + CSS 变量，无 CSS-in-JS），但需要 PostCSS preset 才有 `light-dark()` / mixin；`styles` / `classNames` 依赖内部 DOM，跨大版本可能变；v9 要求 React 19.2。纯 CSS 可移植的是刻度值、light 公式、阴影公式与 autoContrast 思路。

### 2.9 审美取向
中性、干净、圆润的 SaaS 风：默认蓝、8px 圆角、柔和多层阴影、浅色 variant、42px 控件；友好、实用，换掉 primary 后仍是“Mantine 骨架”。

### 2.10 采用结论与落地映射

| 判断 | 内容 | 落到 Acumen |
|---|---|---|
| 采用 | 五档刻度；light variant 10% 公式；三层叠加阴影；autoContrast 阈值法；Badge / Alert 的 variant 语义；prose 规则清单 | `--md-space-*`（section 间距取 20–24 而非 xl 32）；`--md-sys-color-primary-tint` 7% / 15% 与 light 10% 同源；`.md-chip` / `.md-badge` / `.md-callout`；AI 回复卡 Markdown 检查表 |
| 部分采用 | radius 2/4/8/16/32（Acumen 另加 12/20/28）；Table 的 verticalSpacing；prose 的 h / p / 列表边距 | `--md-shape-s/m/l`；`.tbl td` padding 8px；`.md-note` / `.md-hint` |
| 不采用 | 42px 控件、默认蓝、`dimmed` 作正文、五档命名（Acumen 的 4dp 10 档更细）、JS 侧 Styles API | 静态 HTML 无交互 |

## 3. shadcn/ui

### 3.1 设计哲学
“不是组件库，而是你构建自己组件库的方法”：源码拷进项目（open code），基于无样式原语（Radix；2026-07 起新项目默认 Base UI，`shadcn init -b radix` 可回退，React Aria 为第三底座），Tailwind v4 + CSS 变量，组合优于配置。2026 年节点：CLI v4（2026-03）；Base UI 成为默认原语（2026-07，Radix 仍并行支持）；多套 style（Nova、Vega、Maia、Lyra、Mira、Luma、Rhea、Sera）；注册表与私有 GitHub 源；`@shadcn/react` headless；聊天组件（2026-06：MessageScroller、Message、Bubble、Attachment、Marker）与 2026-10 的 Trace、Code Block、21 个 AI Elements；`cn` 独立包（2026-09）。

### 3.2 度量体系
- 不拥有自己的刻度，吃 Tailwind v4 默认：4px 基准（0.25rem）；字阶 xs 12/16、sm 14/20、base 16/24、lg 18/28、xl 20/28、2xl 24/32；字重 400 / 500 / 600 / 700；断点 sm 640 / md 768 / lg 1024 / xl 1280 / 2xl 1536；12 列 grid，常用 `gap-4`（16px）。
- 组件尺寸：Card `rounded-xl border shadow-sm`、`px-6`（24px）；Button default `h-9`(36) `px-4`、sm `h-8`(32)、lg `h-10`(40)、icon `size-9`；Input `h-9`；Badge `px-2 py-0.5 text-xs`；TableHead `h-10`、单元格 `p-2`。
- 圆角：`--radius: 0.625rem`（10px），派生 `--radius-sm: calc(var(--radius) - 4px)`=6、`-md`=8、`-lg`=10、`-xl`=14；focus ring 3px `ring-ring/50`。
- 颜色角色（Tailwind v4 + OKLCH，Neutral）：light `--background: oklch(1 0 0)`、`--foreground: oklch(0.145 0 0)`、`--card: 1 0 0`、`--muted: 0.97 0 0`、`--muted-foreground: 0.556 0 0`、`--primary: 0.205 0 0`（近黑）、`--primary-foreground: 0.985 0 0`、`--destructive: oklch(0.577 0.245 27.3)`、`--border: 0.922 0 0`；dark `--background: 0.145`、`--card: 0.205`、`--muted: 0.269`、`--muted-foreground: 0.708`、`--border: oklch(1 0 0 / 10%)`、`--input: oklch(1 0 0 / 15%)`、`--primary: 0.922`。通过 `@theme inline` 把 `--color-background: var(--background)` 映射给 Tailwind，`.dark` 切主题。

### 3.3 组件语法
- **Card 解剖**：`CardHeader` 用 `grid auto-rows-min` + `has-data-[slot=card-action]:grid-cols-[1fr_auto]`；`CardTitle`、`CardDescription`（`text-sm text-muted-foreground`）、`CardAction`、`CardFooter`（可选 `border-t bg-muted/50`）。
- 每个部件带 `data-slot="card-header"`、`data-variant`、`data-size`；状态属性：Base UI 用 `data-open / closed / starting-style / ending-style`、`data-checked`，Radix 用 `data-state="open"`；父级可写 `*:data-[slot=card]:shadow-none` 覆盖。样式契约是“属性”而不是类名。
- Badge（default / secondary / destructive / outline）；Alert（default / destructive，icon 网格，AlertTitle `font-medium` + AlertDescription `text-sm muted`）；Separator（`h-px bg-border`）；Empty（Header / Media / Title / Description / Content）；Item（Group / Item / Media / Content / Title / Description / Actions / Separator，variant default | outline | muted，size default | sm）；Field / InputGroup（`aria-invalid:border-destructive`）；Sidebar（`data-variant=sidebar|floating|inset`、`data-state=expanded|collapsed`）；Chart（`--chart-1…5`）。
- **聊天组件**：Message（avatar / alignment / header / content / footer）、Bubble（variants、alignment、reactions）、Attachment（media / metadata / upload state / actions）、Marker（状态 / 日期分隔）、MessageScroller（锚定、流式、跳转）；工具类 `shimmer`、`scroll-fade`。

### 3.4 动效规律
`tw-animate-css` + data 属性驱动 enter / exit（`data-[state=open]:animate-in fade-in-0 zoom-in-95`）；150–300ms ease-out；Accordion 用 `--radix-accordion-content-height`；`motion-reduce:` 变体；`shimmer` 只给“Thinking…”。没有弹簧。静态图借“状态即属性”：用 `data-tone="success|warn|error|info"` 驱动整块配色，DOM 本身可读；借 `muted` 底承载内嵌代码与次级块。

### 3.5 信息密度
紧凑（dashboard 密度）：正文 16、辅助 14、元信息 12；控件 36；卡片 padding 24；表格行 40px 级；gap 8/16/24。同样面积能比 Mantine 塞更多，适合索引/目录/表格型卡，不像 M3 那样靠留白。

### 3.6 可访问性与对比度
原语自带焦点管理（focus trap、aria-expanded / selected、roving tabindex、键盘导航），`focus-visible` 3px ring，`aria-invalid` 有属性变体样式，disabled opacity 50，`sr-only`。对比度：`muted-foreground`（0.556）在白底约 4.7:1 过 AA，但压在 `--muted`（0.97）上约 4.4:1 不过；dark 的 border 是 10% 白（约 1.2:1，纯装饰，经 JPEG 压缩后几乎不可见——Acumen 暗色描边用 14% 是必要的）；Neutral 的 primary 是近黑，彩色只出现在 destructive 与 chart，语义非常克制。

### 3.7 典型反模式
“shadcn 脸”：zinc 中性 + rounded-xl + border + shadow-sm + size-4 图标 + `text-sm text-muted-foreground`，所有产品长一样；把全部辅助文字都写成 `text-sm muted`，层级被压平且对比度掉到 4.4:1；每层都 border + shadow + radius；样式依赖 Radix `data-state`，迁到 Base UI 全部失效（`asChild` → `render`）；源码拷入后 token 各自漂移、没有升级通道；CVA 变体爆炸；中文上使用 `leading-none` / `tracking-tight` 造成截字、挤压。

### 3.8 工程代价
运行时零成本（Tailwind 编译期 + CSS 变量），但绑定 Tailwind v4 与 React；源码归你 → 升级靠 CLI diff，容易分叉；2026-07 的 Base UI 迁移是逐组件的（`asChild`→`render`、data 属性变化）；注册表、命名空间、私有源需要额外基建；非 React 项目几乎不可直接用。对 Acumen 只借 token 角色模型与 `data-slot / data-variant / data-tone` 的 CSS 契约。

### 3.9 审美取向
安静、中性、开发者工具感：近黑主色、发丝边、轻阴影、冷灰 OKLCH、卡片 14px 圆角、控件 8px 圆角、Lucide 16px 线性图标、彩色只做语义。是“克制、现代、不抢内容”的一极——Acumen OAI 卡的 Zinc + 翡翠正来自这里。

### 3.10 采用结论与落地映射

| 判断 | 内容 | 落到 Acumen |
|---|---|---|
| 采用（已在用） | 语义角色对（background / foreground、card、muted、border、muted-foreground）；Card 的 header / title / description / action 解剖；`data-slot` 式契约 | `--surface-low` / `--surface-mid` / `--line` / `--ink-muted` 与 Zinc 色板（oai.css）；给 `.md-card` / `.md-callout` / `.md-badge` 增补 `data-tone` / `data-variant` |
| 部分采用 | `--radius` 推导（10 ± 2/4）；24px 卡片 padding（480 卡用 20）；Empty / Item / Attachment / Marker 语法；Bubble 的 alignment 方向语义 | `.md-empty`、`.md-code-panel`、附件行、多行消息分组；`.msg.user` 用主色容器（`--primary-container`） |
| 不采用 | Tailwind / React / Radix 栈、36px 控件、`text-sm` 默认辅助字、`leading-none`、`data-state` 状态机 | 静态长图无交互 |

## 4. Ant Design 6 与 Ant Design X 2.0

### 4.1 设计哲学
Ant Design 是“企业级中后台设计语言”：设计价值观为自然、确定、意义、生长，追求效率与可预期；三层 token——seed（`colorPrimary #1677ff`、`fontSize 14`、`borderRadius 6`、`controlHeight 32`、`lineWidth 1`…）→ map（`colorBgLayout #f5f5f5`、`colorText` .88 / .65 / .45、`colorBorder #d9d9d9`、`padding 16 / 24`…）→ alias / 组件 token，配 default / dark / compact 算法。v6（2025-11-22，SEE Conf 2025 与 X 2.0 同发）：CSS variables 默认开启、不再支持 IE、React ≥18、可选 `zeroRuntime`、组件 DOM 语义化（`classNames` / `styles` prop）、size 枚举统一为 `small | medium | large`，v5 进入 1 年维护。Ant Design X 2.0 提出 RICH 范式（Role 角色、Intention 意图、Conversation 会话、Hybrid UI 混合界面），把 AI 交互分成四阶段——唤醒 → 表达 → 确认 → 反馈（组件见 4.3）——并拆成 `@ant-design/x`、`@ant-design/x-markdown`、`@ant-design/x-sdk` 三个包，删除 `useXAgent`，改用 `useXChat`。

### 4.2 度量体系
- 4px 基准（sizeUnit 4 / sizeStep 4）：4 / 8 / 12 / 16 / 20 / 24 / 32 / 48；padding 16、paddingLG 24、paddingSM 12、paddingXS 8、margin 16、marginLG 24。
- 字号：fontSizeSM 12 / fontSize 14 / fontSizeLG 16 / fontSizeXL 20；标题 H1 38、H2 30、H3 24、H4 20、H5 16；lineHeight 1.5714（22/14）、LG 1.5、SM 1.6667。
- 圆角：borderRadius 6、LG 8、SM 4、XS 2；控件高度 32 / SM 24 / LG 40（v6 称 medium）。
- 栅格 24 列、gutter 16；断点 xs 480 / sm 576 / md 768 / lg 992 / xl 1200 / xxl 1600。
- 颜色语义：primary `#1677ff`、success `#52c41a`、warning `#faad14`、error `#ff4d4f`；`colorText` .88 / secondary .65 / tertiary .45 / quaternary .25；`colorSplit rgba(5,5,5,.06)`；阴影 secondary 三层（`0 6px 16px` /.08、`0 3px 6px -4px` /.12、`0 9px 28px 8px` /.05）。
- 动效：Fast 0.1s / Mid 0.2s / Slow 0.3s；easeInOut `cubic-bezier(0.645,0.045,0.355,1)`、easeOut `cubic-bezier(0.215,0.61,0.355,1)`；`token.motion=false` 可全局关闭。

### 4.3 组件语法
- Card：title 16/600、extra 14；`size=small` padding 12；`bordered` 默认；`cover`、`actions`、`Card.Meta`、`variant="borderless"`；hoverable 抬升。
- Descriptions（键值卡）：`column`、`bordered`、`size`、`labelStyle`；label 用 `colorTextTertiary`、content `colorText`。
- List：`List.Item` + `List.Item.Meta`（avatar / title / description）、`split`、`size` small / default / large、`actions`。
- Tag：10 个预设色 + 自定义色 + `bordered`；v6 去掉默认右外边距。Table：`size` small 单元格 8px、middle 12、large 16；表头 `colorFillAlter`；`rowSelection`、`summary`、`scroll.x`。
- Alert：`type` success / info / warning / error × `banner`（无边框）/ `showIcon` / `description` / `action`，圆角 8、淡色底，message + description 两层。
- Statistic：title / value / precision / prefix / suffix。Typography：Title / Text（type、strong、code、copyable、ellipsis）/ Paragraph；Space（8 / 16 / 24，split、wrap）；Flex。
- **Ant Design X**：Bubble（`placement` start / end；`variant` filled / outlined / shadow / borderless；`shape` default / round / corner；`typing`、`streaming`、`header / footer`、`editable`；`Bubble.System` 默认 shadow）；Sender（header / footer、actions、loading、Sender.Switch）；ThoughtChain（items：title / description / status pending | success | error / icon / content / collapsible）；Welcome + Prompts；Actions；Attachments / FileCard / Sources / CodeHighlighter / Mermaid / Folder；Conversations；XProvider。X 的“AI 回复卡”理念：回答不是一个文本块，而是“气泡壳 + 头部（角色/元信息）+ 内容（Markdown/代码/图表）+ 尾部（Actions/来源）+ 状态（Think/ThoughtChain）”。

### 4.4 动效规律
短而功能：0.1 / 0.2 / 0.3s；modal zoom、message slide、collapse height。X 的 typing 默认 `fade-in`、step 6、interval 100ms；ThoughtChain 可折叠。静态图借“状态显式化”：三态配图标与文案；对话双方用 placement / 对齐 / 底色区分；“过程 → 结果”用 ThoughtChain 式竖线步骤列表。

### 4.5 信息密度
默认偏密：14px 正文、32px 控件、16px 单元格 padding（表格行约 55px，small 约 39px）；`compactAlgorithm` 一键变密；Card padding 24 / small 12。480px 图片卡上 14px 正文偏小、24 列栅格无意义。

### 4.6 可访问性与对比度
focus 用 4px `colorPrimaryBorder` 外轮廓（`lineWidthFocus: 4`）；Alert 用 icon + 文案表状态；键盘与 aria 全面；dark 算法。对比陷阱：`#1677ff` 白底约 4.0:1（不到 AA 4.5，主色小字/链接慎用）；`colorTextTertiary`（rgba(0,0,0,.45)）白底约 3.4:1，Descriptions 的 label 照搬会偏淡；success `#52c41a` 白底约 2.2:1，只能做图形/大块。这正是“企业蓝”不能直接搬进小尺寸长图的原因。

### 4.7 典型反模式
“后台味”：14px 正文 + 32px 控件 + `#1677ff` + `#d9d9d9` 1px 边 + 6px 圆角，像管理系统截图而非读物；Tag 彩虹（五六个预设色混用，颜色失去语义）；Card 内连续 Divider + bordered Descriptions 在 480px 溢出；用 tertiary 或 primary 蓝做小字；用选择器覆盖组件内部（v6 DOM 语义化后易碎）；Bubble 的 4 variant × 3 shape × 2 placement 滥用；typing 拖慢阅读；ThoughtChain 默认折叠藏结论。

### 4.8 工程代价
v5 的 cssinjs 运行时重；v6 以 CSS 变量 + zeroRuntime 解决大半；DOM 结构变更令旧覆盖失效；三层 token 学习曲线高；X 2.0 包拆分有迁移成本。对 Acumen：“seed → map → alias”正好对应 `scripts/make-tokens.py`（一个 seed 生成六个资讯种子色）。

### 4.9 审美取向
理性、秩序、企业级：方、稳、蓝、密、网格对齐、阴影克制；X 让 AI 界面保持同样的克制，只多了气泡与槽位。是“可信、专业、略显工具化”的一极。

### 4.10 采用结论与落地映射

| 判断 | 内容 | 落到 Acumen |
|---|---|---|
| 采用 | 三层 token 模型；Descriptions 键值语法；Statistic 读数语法；Alert 四语义 + 标题/描述双层；X 的 RICH 四阶段 → OAI 回复卡信息架构；ThoughtChain → 任务/步骤列表；Bubble 的 placement + variant + shape 三轴 | 扩展 `make-tokens.py`（seed → 角色）；`.md-code-panel`；`.md-reading`；`.md-callout` 补 `info` 并保留 title/body 两层；`.md-seg` 承载步骤/状态行；`.msg.user` 对应 placement=end |
| 部分采用 | 4/8 间距刻度；24 栅格仅作两列等宽参考；Table small 8px 单元格 | 与 `--md-space-*` 重合；`.tbl` 的紧凑档 |
| 不采用 | `#1677ff`、14px 正文、32px 控件、6px 圆角、bordered Descriptions 的表格化形态、CSS-in-JS、4px focus 环 | 对比度与小尺寸阅读不达标 |

## 5. 跨系统对比

| 维度 | M3 Expressive | Mantine 9 | shadcn/ui | Ant Design 6 + X |
|---|---|---|---|---|
| 一句话 | 用形状/弹簧表达情绪，表达强度可调 | 五档刻度 + CSS 变量，开箱即用 | 源码归你 + 属性契约，中性克制 | 企业级三层 token + AI 交互生命周期 |
| 基准与间距 | 4dp；16/24 边距 | xs10…xl32；4px 网格 | 4px（Tailwind）；常用 8/16/24 | 4px；4/8/12/16/24 |
| 正文/行高 | body-m 14/20，body-l 16/24 | md 16/1.55 | base 16/1.5，sm 14/20 | 14/1.5714 |
| 圆角 | 0→48 + full（+35 形状） | 2/4/8/16/32 | 6/8/10/14（`--radius` 推导） | 2/4/6/8 |
| 颜色模型 | 角色 + HCT tonal palette | 10 阶色板 + light variant | OKLCH 角色对（foreground） | seed→map→alias 语义色 |
| 默认密度 | 舒适（列表 56dp） | 中（控件 42） | 紧凑（控件 36） | 偏密（控件 32，正文 14） |
| 动效 | 弹簧（spatial / effects） | 短过渡 250ms 级 | data 属性驱动 150–300ms | 0.1/0.2/0.3s + 曲线 |
| 主题实现 | HCT + 明暗角色 | `--mantine-*` + `data-mantine-color-scheme` | CSS 变量 + `.dark` + `@theme inline` | CSS 变量 + 算法（dark / compact） |
| 2026 动向 | Compose 1.5 beta 形状库；Web 维护模式 | 9.0：字重变量、schedule、MCP | CLI v4、Base UI 默认、聊天组件 | v6 CSS 变量默认；X 2.0 RICH |
| 可访问性基线 | 角色配对保证 AA；48dp | focus-visible + autoContrast | 原语 a11y + 3px ring | 4px focus + 语义色 icon |
| 最大陷阱 | 大圆角/动态色滥用 | light variant 泛滥、dimmed 过淡 | “shadcn 脸”、muted 叠 muted | 后台味、主色蓝对比不足 |

## 6. 面向 Acumen 图片卡片的横向结论

### 6.1 卡片层级：三层表面 + 一条边界
两种分层法：M3 的 tonal surface 与 shadcn / AntD 的 border + shadow。静态长图取“M3 的底 + shadcn 的线”：相纸 → 卡面 → 内块 → 反色面四层，内块零阴影，只有卡面浮起。`m3e.css` 已如此，缺“内块零阴影”的硬约束。

### 6.2 标题与元信息：四件套，三种文字色，一个时间点
卡头都遵循“归属 → 是什么 → 细节 → 何时”（M3 eyebrow + title + subtitle、shadcn CardHeader、AntD title/extra、X Bubble header）。`.md-eyebrow` 已完整。只守一条：文字色最多三档（ink / muted / faint），其余用字号与字重表达；数值见启示 4。

### 6.3 列表 / 排行 / 键值 / 代码 / 提示块语法
列表用 M3 segmented list（`.md-seg`）；键值取 AntD Descriptions / shadcn Item 的“label 淡、value 深、两列网格、发丝线”；代码只用一种块形态（`inverse-surface`）加一种行内形态；提示块用淡底 + 左条 + 非对称角 + 四语义 + 标题/描述两层（shadcn Alert、AntD Alert 一致）；空态只用虚线 + muted。数值见启示 6–8。

### 6.4 颜色语义：一个 seed 一个主色，语义色不随 seed 变
共识：容器色与 on-* 成对，状态色不随主题主色变。`body.seed-*` 只覆写 primary 四角色是对的；补三条：主色面积 ≤15%；淡层只用 7% / 15% 两档；禁用态用空心点 + muted 容器而非降透明度。浅色 OAI 卡里 `--success` 与 `--primary` 同为 `#047857`，应拆开。

### 6.5 明暗主题：不是反色，是重排 tone
暗色是重排 tone 而非反色：primary 取高 tone、container 取低 tone（`body.dark` 已如此：`#bfc4ee` / `#0d0e12` / `#121318 → #24252e`）。守四条：不用纯黑底；容器越靠上越亮；暗色描边 14–16% 白（shadcn 的 10% 会被 JPEG 吃掉）；代码块用 `inverse-surface` 翻转。两套都要脚本验对比度。

### 6.6 排版细节：字重、行高、字距、等宽数字、断行
- **行高**：正文 14–15/1.5–1.6、标题 24–28/1.25–1.3；中文行高 <1.4 挤、>1.75 散（M3 1.5、Mantine 1.55、AntD 1.5714 一致）。
- **字重与字距**：每卡最多两个强调字重（标题 800 + 节标题 700）；中文正文 0 字距、标题不负字距，大写拉丁眉标 0.06–0.2em。
- **数字与断行**：全局 `tabular-nums`；标题 `balance`（≤3 行）、正文 `pretty`、`overflow-wrap:anywhere; word-break:normal`；不用 `word-break:break-all` 与 `leading-none`；表格 `colgroup` 百分比列宽。
- **最小字号**：480px 版心正文 ≥13、说明 ≥12，11–11.5 只给加粗角标/单位（守住 oai.css 的“等效 ≥11.5dp”底线）。

### 6.7 动效在静态图里不适用，但节奏可以借
节奏 = 顺序 + 层级。静态图用三样东西替代时间：间距（节 24–28、块 12–16、块内 4–8）、尺寸差（hero 与次要素 ≥1.6×）、一处非对称（切角、点环、左条）。状态用显式 chip（进行中 / 完成 / 失败 + 图标，ThoughtChain 的 status 语法）；分组用 containment；强调只给一个 hero。

## 7. 对 Acumen 卡片的 10 条最关键启示

1. **四层表面、两条边界、一层阴影。** `.shot`（`--surface-dim`，padding 12/16/20）→ `.md-card`（`--surface`，`border-radius: 28px`，`border: 1px solid var(--md-sys-color-outline-variant)`，仅此一层 `box-shadow: var(--md-elevation-2)`）→ 内块（`--surface-container-low`，`border-radius: 16px`，1px 边，零阴影）→ `.md-pre`（`--inverse-surface`）。暗色描边用 `rgba(250,250,250,.14)`，不要用阴影补边界。
2. **圆角阶梯 4/8/12/16/20/28 + 一处微切角。** 卡 28；块 16；行/输入式芯片 8–12；徽章 `9999px`；`--md-corner-notched`（`16 16 16 4`）只给 callout 与 OAI 卡（`28 28 28 12`）；把 oai.css 里散落的 28/20/16/14/12/10/5/999 收成这 6 档 + full；同屏 full 圆角最多两类（徽章 + 眉标点环），禁止“全胶囊”。
3. **字阶收敛为 5 档、字重 4 档。** 28/34 @800（标题）· 18/26 @700（节标题）· 15/22 @400–500（正文）· 13/20 @500（说明）· 11.5/16 @600（元信息）。现有 `--md-type-*` 15 档对单张卡过细，单卡超出 5 档即在制造噪音；标题 `text-wrap: balance`、最多 2 行；800 字重是对 2× PNG 缩到手机屏的补偿（M3E 规范为 500–700），不要连副题一起加粗。
4. **标题块四件套 + 唯一大字距。** `.md-eyebrow`（12/16 600 主色 + 8px 点 + 5px 淡环；EN 11/0.2em faint；`.md-stamp` 12/16 500 `tabular-nums`）→ 12px → 标题 → 8px → 副题（14/1.5 muted，≤2 行）→ 16px → 内容。时间只出现一次；全卡唯一 `letter-spacing > 0.05em` 的位置是 EN 眉标。
5. **三档 ink + 对比度硬门槛。** 只用 `on-surface` / `on-surface-variant` / `on-surface-faint`；正文与 muted 在 surface 与 surface-container-low 上都 ≥4.5:1（`#41484c` on `#f6f7f8` ≈8.8:1）；faint 只用于 ≤12px 的角标、单位与 EN 眉标且 ≥3.2:1，不用于句子；不要在 `.md-ink-faint` 上再叠 `opacity`；浅色下 `--success` 与 `--primary` 同值（`#047857`），要拆开。
6. **键值与读数：两列网格、右列可换行、数字等宽。** `dl.kv { display:grid; grid-template-columns:minmax(72px,auto) 1fr; column-gap:16px }`，行 `padding:8px 0; border-bottom:1px solid var(--outline-variant)`，末行去线；label 12.5/1.4 700 muted；value 13/1.5 600 ink + `overflow-wrap:anywhere`；短数值右对齐，多行文本左对齐；mono 值 12/1.45 500 `primary-strong`；`.md-reading` 的值比键大两档、单位跟键同色同号。
7. **排行与列表：序号牌 + 两行结构 + 分段容器。** 序号牌 `24×24; border-radius:8px; font-variant-numeric:tabular-nums`，前三 `primary-container`、其余 `surface-container`；行高 44–48（480 宽）/ 48–52（608 宽）；主列 15/700、副列 12.5/1.45 muted、尾部读数 13/700；行间 1px `outline-variant`；容器用 `.md-seg`（外 20 / 内 4 / gap 2–3px），不描外框。
8. **代码、命令、提示块各只保留一种主形态。** 行内：`secondary-container` 底、0.86em、600、radius 4、`padding: 0 5px`；块：`.md-pre`（`inverse-surface`，radius 12，padding 12 16，13.5–14/1.7，`white-space: pre-wrap; overflow-wrap: anywhere`，`data-lang` 10.5/700/0.06em）；命令：`.md-command`（mono 13/1.45 700 primary，`1px solid var(--primary-line)`，radius 8）；callout：左条 4px + 8–10% 底 + `border-radius: 16px 16px 16px 4px`，四语义 `info / success / warning / error`，标题 13.5/800 + 正文 13/1.58，底色饱和度 ≤12%。
9. **颜色语义与明暗：seed 只换 primary；暗色是重排 tone。** `body.seed-*` 只覆盖 primary / on-primary / primary-container / on-primary-container，success / warning / error 永不随 seed 变；主色面积 ≤15%；容器色必配 `on-*`；状态一律“点/图标 + 文字”，禁用用空心点。暗色：surface `#0d0e12`、容器 `#121318 → #24252e` 逐级变亮、primary 取高 tone（`#bfc4ee`）、代码块 `inverse-surface` 翻转；禁止 `filter: invert` 与纯黑底。
10. **用间距、尺寸差与断行预算替代动效。** 节间距 24–28、块间距 12–16、块内 4–8；每卡一个 hero，hero 与次要素字号差 ≥1.6×（28 vs 15）；480px 宽 15px 正文每行约 26 个汉字，正文段落超过 8 行即应拆块或折叠；标题 ≤2 行、描述 `-webkit-line-clamp: 2`、键值不截断；`text-wrap: balance`（标题）/ `pretty`（正文）、`overflow-wrap: anywhere`、`word-break: normal`、`line-break: strict`；出图前用 `effective_scale` 校验总像素不超过 3200 万。

## 8. 参考来源

- Material 3 Expressive：https://m3.material.io/blog/building-with-m3-expressive ；https://m3.material.io/styles/typography/type-scale-tokens ；Android Developers `MotionScheme` / `MaterialShapes` 文档；Google I/O 2025 报道（Android Authority、Dezeen、Android Central）。
- Mantine：https://mantine.dev/changelog/8-0-0/ ；https://mantine.dev/changelog/9-0-0/ ；`default-theme.ts`（GitHub `mantinedev/mantine`）。
- shadcn/ui：https://ui.shadcn.com/docs/changelog ；https://ui.shadcn.com/docs/changelog/2026-07-base-ui-default ；https://ui.shadcn.com/docs/changelog/2026-06-chat-components 。
- Ant Design：https://ant.design/docs/react/customize-theme ；https://ant.design/docs/react/migration-v6-cn ；https://github.com/ant-design/ant-design/issues/55804 ；https://x.ant.design/components/introduce ；https://x.ant.design/components/bubble 。
- Acumen 内部：`crates/plugins/ai-news/res/cards/tokens.css`、`m3e.css`、`news.css`；`crates/plugins/oai/res/cards/oai.css`；`crates/plugins/help/res/cards/help.css`；`docs/OAI.md`。
