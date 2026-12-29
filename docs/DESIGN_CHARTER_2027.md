# 知微跨体系设计纲领：Lumen Ink（2027）

> 适用对象：所有由知微渲染为图片的界面输出（OAI 回复卡、帮助卡、统计卡、资讯/工作台卡片，以及未来的新卡片），并作为 Web 控制台 Lumen 体系的延续与补充。
> 研究方法：核心体系由子代理深研（`docs/research/01`–`03`），其余体系轻量扫描（`docs/research/04`），再做跨体系综合；关键取舍由真实 Chromium 实测对比决定，不凭个人偏好。
> 唯一标尺：**手机屏幕上的阅读效率、信息密度、视觉秩序、可访问性与工程可维护性同时成立**；不为风格牺牲可读性，不为历史兼容牺牲一致性。

---

## 1. 第一性原理

卡片不是网页，也不是海报。它是一张被 QQ/微信群压成 390dp 宽的**静态长图**，读者通常只花 1–3 秒决定是否细看。由此得到六条硬约束：

1. **等效字号先于一切**：CSS 版心宽度决定手机上的等效大小。480px 版心的 15px 正文在 390dp 屏上 ≈ 12.2dp；640/760px 版的 14px 正文只有 8.5/7.2dp。**所有聊天卡片统一 480px 版心**，正文 15px，代码 13px，最小信息字号 11px；装饰性英文眉标 11px 起。
2. **一屏给结论，往下给证据**：页眉 → 标题/副标题 → 仪器读数条 → 分节内容 → 页脚。首屏就能读到核心数字与结论；细节依次展开，不用嵌套卡片制造层级。
3. **纸面 + 发丝 + 单一信号色**：大面积晨白纸面与墨色文字承担信息；翡翠只用于主操作、强调命令与状态信号，面积 ≤15%。暗色是重新排过的墨夜纸面，不是反色滤镜。
4. **同一套组件语法**：OAI、帮助、统计、目录、搜索、空闲态共用同一组卡片外壳、读数条、分节头、指令卡、键值面板、提示块、表格式数据行与页脚。新增卡片只写内容与版式 CSS，不重复造令牌与基础组件。
5. **静态图没有交互，只有终态与冗余通道**：不使用 hover-only 信息；状态 = 颜色 + 文案 + 形状/位置至少两通道；不写 `animation-fill-mode: both` 这类会覆盖终态的动效。
6. **可访问性是硬门槛**：正文与说明 ≥4.5:1（目标 ≥7:1），大字 ≥3:1；打印/截图无滚动条、无横向溢出、无裁切、无重叠；颜色语义与品牌强调分离。

## 2. 分层研究结论

### 2.1 核心体系深研（子代理）

| 体系 | 关键吸收 | 明确不采用 | 结论 |
|---|---|---|---|
| **Material 3 Expressive** | 语义色彩角色与成对容器色；形状阶梯（4/8/12/16/20/28/full）；emphasized 字重原则；spatial/effects 动效分离（仅活界面）；连体分段列表 | 大面积 tonal 彩色表面；夸张形状变形与回弹（静态卡片与高频工具都不需要） | 部分采用 |
| **Mantine** | 5 档间距刻度、三层阴影、`light` 柔底公式、autoContrast 思想；`radius` 倍率推导同心圆角 | 组件库运行时与 JS 主题 Provider | 部分采用 |
| **shadcn/ui** | 语义 CSS 变量成对出现（`--x` 与 `--on-x`）；`data-slot`/`data-state` 契约；可复制拥有源码而非引入依赖 | Tailwind 工具类堆叠与 React 运行时 | 部分采用 |
| **Ant Design 6 / X 2.0** | Descriptions/Statistic/Alert 的读数与状态语法；X 的 RICH 范式、Bubble 双型（用户填充 / 助手描边）、ThoughtChain 时间线、Sources 来源层 | 企业后台重组件；React 组件模型 | 部分采用 |
| **Apple HIG（含 Liquid Glass）** | 清晰性/层次/负空间；同心圆角；44pt 触控（活界面）；系统字体；减少动效 | Liquid Glass 材质进入内容层（静态图无信息收益且对比度不稳） | 部分采用 |
| **Fluent 2** | 4px 阶梯、圆角节奏、elevation 两档；暗色顶光描边；开发者工具密度 | Mica/Acrylic 背景；Windows 专属材质 | 部分采用 |
| **MUI / Material UI** | Alert 4 severity × 2 variant；`colorSchemes` 防闪思路 | 6 列小卡式指标墙（在 480 宽下会造成超小字号）；主题 Provider | 部分采用 |
| **Chakra UI v3** | 八角色 colorPalette（solid/contrast/fg/muted/subtle/emphasized/border/focusRing）；`bg/fg/border` 语义层 | 现代 CSS-in-JS 运行时 | 部分采用 |
| **Radix UI** | `data-state` 状态轴；Presence 延迟卸载思想（映射为静态卡片的“终态即默认”） | JS 原语运行时 | 部分采用 |
| **Base UI** | `data-open/closed`、`data-starting-style` 的布尔状态词表；`render` 组合思想 → 生成器 block 组合 | React API | 部分采用 |
| **React Aria** | 无障碍状态词表（selected/pressed/focus-visible）；键盘模型与集合选择（活界面复用） | Hooks 运行时 | 部分采用 |
| **Ark UI（Zag）** | `data-scope`/`data-part`/`data-state` 正交状态；状态机枚举 → Rust `enum` + 唯一 CSS 规则 | 依赖 JS 状态机 | 部分采用 |
| **HeroUI v3** | 1px 环 + 耳语阴影；`--radius` 倍率；`color-mix` 柔底（改用预计算令牌）；`scale(.97)` 按压（活界面） | React Aria/Tailwind 运行时 | 视觉部分采用 |

### 2.2 轻量扫描与前沿参考

| 体系 | 最值得借鉴的一点 | 结论与落地 |
|---|---|---|
| **daisyUI 5** | 把主题当商品的数据化思路 | 不采用组件类；其“主题=令牌集合”思想映射为 `data-skin` 三皮肤 |
| **MICL**（material-inspired-component-library） | 原生 HTML 的 M3E 实现与高对比主题（注：非微软产品） | 部分采用：高对比状态与原生 HTML 轻量实现 |
| **GOV.UK Design System** | 证据型系统、错误信息 = 原因 + 下一步、不靠装饰传达状态 | 采用：Callout 两行语义、空态三段式、写作口径 |
| **IBM Carbon 11 / Carbon for AI** | 高密度表格/列表语法与 AI 内容溯源（AI label） | 部分采用：表格语义、页脚 provenance（口径/模型名/结果版本）；不采用其重型主题体系 |
| **Adobe Spectrum 2** | token 是契约、行为是底座；语义别名两层 | 部分采用：令牌三层结构（原始 → 语义 → 组件别名） |
| **Vercel Geist / UI SDK** | 开发者级克制排字与等宽元信息；行为层与视觉层分离 | 部分采用：等宽眉标/读数/代码、生成器与视觉分离 |
| **Linear** | 极高秩序感的密度、克制渐变与精细 1px 边界 | 部分采用：边界与间距秩序；不采用暗色营销视觉 |
| **Stripe** | 信息层级与数字排版（tabular-nums） | 采用：数字全部等宽，读数对齐 |
| **Raycast v2** | 命令面板/快捷键的“可抄走”语法 | 采用：静态卡片用命令块代替按钮；命令一律可抄写 |
| **Notion / Arc/Dia** | 编辑排版与内容优先 | 参考：正文行长 30–38 字、标题平衡换行 |

### 2.3 明确“不采用”清单

- 不在 480 版心内使用 6 列指标墙、9px 说明字、纯胶囊堆叠、嵌套阴影卡片。
- 不把 Liquid Glass/毛玻璃放进正文层（对比度与性能均无收益）。
- 不引入 React/Tailwind/CSS-in-JS/Web 字体；所有卡片仍是**纯 HTML+CSS+SVG、零外部资源、离线可渲染**。
- 不以 `filter: invert`、半透明叠半透明文字、或仅靠颜色区分状态。
- 不为历史 760/640 版式与旧 `v167` 像素几何保留一条并行代码路径（`v167` 仅作为映射别名）。

## 3. 统一设计纲领（Lumen Ink v1）

### 3.1 令牌契约

所有令牌定义在 `crates/cards/assets/lumen-card.css`，明暗两套各自完整，组件层只许引用语义变量。

- **纸面**（亮）：`--bg #efeee9` · `--surface #fffefb` · `--surface-low #f7f5f0` · `--surface-mid #eeebe4` · `--surface-high #e5e1d8`。
- **墨色**：`--ink #15171b`（17.8:1 on surface）· `--ink-muted #4b5260`（7.8:1）· `--ink-faint #5e6572`（≥5.2:1 on surface/low/bg）。
- **信号**：`--accent #0a7a5a` · `--accent-strong #065f46`（7.6:1）· `--accent-soft #e4f4ee` · `--accent-container #c9ebdf` · `--on-accent-container #053f30`（9.3:1）。
- **语义四件套**（每个色调：`--t-x` / `--t-x-fg` / `--t-x-bg` / `--t-x-line`）：info / success / warn / danger；正文语义与 accent 分离（success 不再等于 primary）。
- **暗色墨夜**：`--bg #0e1014` · `--surface #161a21` · `--surface-low #1c212a` · `--surface-mid #252b36` · `--ink #f4f6f9` · `--ink-muted #b4bcc9` · `--ink-faint #929baa` · `--accent #45d69c` · `--accent-strong #7ee8bb`；暗色卡片顶部加 1px 顶光描边。
- **皮肤**：`data-skin="editorial"`（暖纸编辑）/ `data-skin="graphite"`（雾蓝精密）仅覆盖令牌，不改结构；默认无 skin = 晨白纸墨。

### 3.2 度量与排字（480px 版心）

- **字阶**：标题 28/1.20/800（长标题 25，特短 22）· 分节 15.5/1.35/800 · 正文 15/1.68 · 明细 14/1.6 · 命令/标签 13–13.5/1.5 · 元信息 12/1.45 · 微标 11/1.35/650（唯一大写拉丁眉标 `kicker-en` 11px/0.14em）。
- **基线**：4px 网格；卡片内边距 20px（外纸面 12px）；分节间距 20px；块间距 8–12px；正文行宽 ≤ 30 汉字。
- **换行**：标题 `text-wrap: balance`，正文 `text-wrap: pretty`；`overflow-wrap: anywhere`；数字全站 `tabular-nums`；试验性启用 `text-autospace: normal` / `text-spacing-trim: trim-start`（`@supports` 包裹）。
- **字号地板**：任何承载信息的文字 ≥11px；正文/标题禁止省略号，元信息可换行不用截断；行内代码 0.86em。
- **形状**：卡片 28px 圆角 + 右下 12px 微切角（品牌签名）；内块 16；控件/指令卡 14；芯片 8/full；Callout 16/16/16/4。同心圆角，不混用任意值。
- **层深**：外卡唯一阴影 `0 10px 28px rgba(21,23,27,.07) + 0 1px 2px`；内块 0 阴影，只用 1px `--line`；暗色单独加深阴影。

### 3.3 组件语法

| 组件 | 规则 | 状态/变体 |
|---|---|---|
| **外壳 `.card`** | 顶栏（32px 品牌磁贴 + 知微 + EN 眉标 + 命令胶囊/时间章）→ Hero → 内容 → 页脚 | 明暗、三皮肤 |
| **读数条 `.gauge`** | 单容器 + 1px 外框 + 发丝分隔的 2–4 格；标签 11px/650、值 15px/800；标签可换行不省略 | 3/4 格自适应 |
| **分节头 `.sec-head`** | 26px 图标瓦 + 标题 + 可选小号 EN + 右侧计数胶囊；一屏最多两种强调色 | 图标来自共享 `acumen_cards::icon` |
| **指令卡 `.cmd-grid` / `.cmd-card`** | 2 列等宽；命令等宽粗体强调色 + 说明 13px 次级墨色；`code.ic` 内联代码用 `--surface-mid` 底 | 高亮/普通 |
| **行列表 `.srow` / `.panel-row` / `.feat-row`** | 发丝分隔；主列 700 墨色 + 次列 muted；尾部读数右对齐等宽；无底纹斑马、无嵌套阴影 | 单行 / 两行 / 榜单行 |
| **键值 `.kv-panel/.kv`** | 左右两列，末行去线；数值右对齐可换行；mono 值用强调色 | — |
| **提示 `.callout`** | 4px 左直条 + 8% 柔底 + 1px 边 + 右下切角；`data-tone="accent|info|success|warn|danger"`；标题 800 + 正文 13.5/1.62 | 5 色调 |
| **空态 `.empty`** | 虚线框 + 图标 + 主文案 14.5/800 + 解释 13 + 可执行动作 | — |
| **Markdown `.md`** | h2 19.5 / h3 17 / h4 15.5；列表缩进 21px 标记强调色；引用块 accent-soft + 左 3px；代码块 `--inverse` 深底 + 11px 大写语言标签 | — |
| **对话气泡 `.msg`** | 助手 = surface-low 描边 + 左下 4px 角；用户 = accent-container 实底 + 右下 4px 角；max-width 100%、fit-content | 附件/缺失态 |
| **芯片/标签 `.tag/.chip/.badge`** | 标签 = 分类/元信息；徽章 = 状态（颜色 + 文案 + 实/空心点）；模型/命令等宽；同轴互斥 | tone 5 种 |
| **页脚 `.foot`** | 左：品牌磁贴 + 知微 Acumen；右：命令/口径/版本/页码，可换行且 `text-wrap: balance` | — |
| **统计图元** | 排行榜行 `srk + avatar/medal + name/detail + bar + value/share`；走势 SVG 双轴 + 峰值标签；类型构成条 + 2 列语义卡；词云椭圆螺旋无重叠 | 三皮肤 |

### 3.4 品牌签名（只保留三个锚点）

1. **顶栏**：32px「翡翠明眸」品牌磁贴 + 知微 15/800 + 唯一大写 EN 眉标。
2. **外卡微切角**：`28 28 28 12`（暖纸/雾蓝皮肤分别改为 22/6 切角以保持辨识）。
3. **页脚**：16px 品牌磁贴 + 「知微 Acumen · 模块」+ 右侧口径/版本；不在正文重复 logo 水印。

### 3.5 静态渲染确定性

- 终态即默认；卡片不写 `animation-fill-mode: both`；截图不依赖字体加载时间（系统字体栈，零网络字体）。
- 所有输出由真实 Chromium CDP 整页截图，按内容实际高度出图（不再用固定视口裁剪）；排行榜超过 3400px 自动切换 JPEG q92 控制体积。
- 生成器输出只使用共享类名与枚举变体，禁止在版式层写 `style=""`（除数据驱动的宽度/颜色），新增卡片不得向共享 CSS 追加特判规则。

### 3.6 可访问性与写作

- WCAG 2.2 AA 为底线：正文/说明 ≥4.5:1，目标 AAA（≥7:1）；大字 ≥3:1；不靠颜色单独表意。
- 错误/警告信息遵循 GOV.UK 语法：**发生了什么 + 下一步怎么办**；空态给出一个可执行命令。
- 文案克制：标题短句、说明一句话、命令用「前缀+命令名 + 参数」规范写法；不在卡片里堆叠同义说明。
- 合规路线：EU EAA 2025 生效（过渡至 2030）、EN 301 549 v4.1.1 对齐 WCAG 2.2、WCAG 3.0 仍为草案；本系统以 WCAG 2.2 AA 为可验证锚点。

## 4. 三个设计方向实测对比

同一套 HTML 生成器、同一 480 版心、同一 6 张 OAI 卡片（聊天/错误/目录/历史/模型/房间），只切换皮肤令牌；真实 Chromium 2× 渲染（`scripts/card_audit.mjs`）。

| 方向 | 最低对比度 | 最小字号 | 平均高度 | 6 图体积 | 溢出/裁切 | 评价 |
|---|---:|---:|---:|---:|---|---|
| **A 晨白纸墨 · Lumen Ink（选用默认）** | 4.89:1 | 11px | 796px | 1,047,965 B | 0 / 0 | 与品牌/控制台一致，翡翠信号清晰，久看不累 |
| B 暖纸编辑 · Editorial | 5.03:1 | 11px | 796px | 1,059,881 B | 0 / 0 | 编辑感强，但暖色与警示色相接近，作为可选皮肤 |
| C 雾蓝精密 · Graphite | 5.16:1 | 11px | 796px | 1,036,097 B | 0 / 0 | 冷静精密，蓝色弱化品牌识别，作为可选皮肤 |

结论：**选用 A 为默认**；三方向均通过全部巡检。证据：`docs/design-2027-compare.json`、`docs/design-2027-audit.json`、`docs/screenshots/design-2027/`。
全量巡检：OAI 12/12、帮助 8/8、统计 20/20（480px，0 横向溢出、0 对比度违规、0 裁切，最低 4.88:1，最小信息字号 11px）。

## 5. 工程落地映射

- **共享 crate**：`crates/cards`（`acumen-cards`）提供 `CARD_CSS`、`esc`、`icon`、`brand_defs`、`brand_tile`；OAI/帮助/统计均以 `include_str!` 只追加各自版式层：
  - `crates/plugins/oai/res/cards/oai.css`（房间/模型/标签等 OAI 专属）；
  - `crates/plugins/help/res/cards/help.css`（目录/索引行对齐，19 行）；
  - `crates/plugins/stats/src/chart.rs`（排行榜/走势/类型/词云全部改用共享令牌与外壳，480 版心）。
- **统一宽度**：OAI 480、帮助 480（原 640）、统计默认 480（原 760；`chart_width` 480–560）。
- **统计配置**：`chart_style` 默认 `lumen`（`parchment`/`mist` 对应两款皮肤；`v167` 映射到默认）；`chart_width` 默认 480。
- **对比度修复**：`--ink-faint` 4.40→≥5.2；警告/错误柔底 4.13/4.39→≥6.6；success 与 primary 拆分；代码字号 12→13/13.5。
- **统计出图修复**（见 `docs/design-2026-12-30-stats-render.md`）：改用 CDP 整页截图（`screenshot_html_full`）+ 缓存 + 失败重试/日志，修复大卡片/高卡片/CLI 截图失败导致回退文本；自然语言与指令路径共用。
- **验证脚本**：`node scripts/card_audit.mjs --dir <fixtures> --json <out> --shots <dir>`；样张生成：OAI `OAI_CARD_PREVIEW_DIR`、帮助 `HELP_CARD_PREVIEW_DIR`、统计 `STATS_DUMP_DESIGN=1 STATS_DUMP_DIR=...`。

## 6. 2030–2040 设计语言预判

1. **会沉淀**：语义令牌与对比度约束成为法规与工程基础设施；OKLCH/广色域成为默认色彩空间；容器查询与内在排版（`text-wrap`、`text-autospace`）让“一套内容自适应任意宽度”；静态图与活界面的生成器彻底同源；无障碍状态机词汇统一（data-* 属性）。
2. **会消失**：大面积玻璃拟态与装饰性渐变（对比度与法规双重淘汰）；重型 CSS-in-JS 运行时；以固定像素稿堆积的多套设计令牌；纯靠颜色/悬停表达的状态。
3. **对静态信息卡片的影响**：版心不再绑定设备，而是按“等效字号预算”生成（480 基准 → k=W/480 缩放）；信息密度由内容预算（每屏结论数、行长、层级差）约束；AI 生成内容自带 provenance/置信度徽章；跨模态（图/文/语音摘要）共享同一套语义块；品牌辨识来自节奏、排字与一两个可复现签名（微切角、信号色、读数条），而非装饰元素。
