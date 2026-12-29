# 核心设计系统深研：Apple HIG（Liquid Glass）· Fluent 2 · Ant Design X · MUI · Chakra UI

> 对象：知微 Acumen 的聊天长图卡片（Chromium 整页截图，2× 出图，`image_scale` 默认 2.0，宿主像素预算约 3200 万，480–760 CSS px 宽，中文为主，`oai` 480、`ai-news` 608、`help` 640、`lurker` 720 并存）。
> 判据：每个系统拆九项——设计哲学、度量体系、组件语法、动效规律、信息密度、可访问性、反模式、工程代价、审美取向；再落到八个卡片子问题——材质与层级、排字（中拉混排/数字/标点）、色彩语义与明暗、密度节奏、长内容（Markdown/代码/历史消息/排行榜）、消息气泡/卡片形态、提示与状态语法、页眉页脚与品牌签名。每节给出「采用 / 部分采用 / 不采用」与落地映射。
> 换算口径：长图在 390dp 手机全宽显示时，等效 dp = px × 390 / W。480 版正文 15px → 12.2dp；608 版 14px → 9.0dp；640 版 14px → 8.5dp；760 版 15px → 7.7dp。**要守住 11.5dp，W=480 / 608 / 640 / 760 时正文最小 px 分别是 14.2 / 17.9 / 18.9 / 22.4。**

---

## 1. Apple Human Interface Guidelines（含 Liquid Glass，2025–2027）

### 1.1 设计哲学

HIG 的主线一直是 Clarity、Consistency、Depth。WWDC25（2025-06）的「新设计系统」把 Depth 收束成一条硬规则：**内容层（content layer）与导航/控制层（navigation layer）分开，Liquid Glass 只做导航层的动态材质**，不用于卡片、列表行、内容底色；层级优先用「版式与分组」表达，而不是背景色；用同心几何（concentricity）让圆角嵌套；强调「最小可行改动」，不推倒重来。2025-09 随 iOS 26 / macOS 26 落地后一路收敛：26.1 加入 Tinted 选项，WWDC26（2026-06，iOS 27）改为系统级不透明度滑杆（极清 ↔ 全染色）、改善复杂背景的扩散、加深边缘并提高镜面高光——方向是「把玻璃调稳」，不是发明新语言。

### 1.2 度量体系

语义字阶 11 档：Large Title 34、Title 1 28、Title 2 22、Title 3 20、Headline 17 Semibold、Body 17/22、Callout 16、Subheadline 15、Footnote 13、Caption 1 12、Caption 2 11。Dynamic Type 共 12 档（7 个标准档 + AX1–AX5 五个无障碍档），默认 Large；**最小可读 11pt**；字距随字号变化（Body −0.41pt、Large Title +0.37pt），行高约 1.2–1.3×；行长 50–75 个拉丁字符（含空格）；SF Pro Text <20pt、SF Pro Display ≥20pt，代码用 SF Mono。触控目标 44×44pt。圆角三种：fixed、capsule（= 高度一半）、concentric（子半径 = 父半径 − 间距）。间距沿 4/8pt 节奏。

### 1.3 组件语法

控件的「形」服从内容：列表用 inset grouped 分组，不给每行套独立卡片；导航控件用胶囊；多个玻璃控件放进 `GlassEffectContainer` 并按 `spacing` 合并；滚动边缘用 scroll edge effect（soft 轻模糊 / hard 明确边界）；tint 只表示主操作或语义；系统材料五种厚度（ultraThin → ultraThick），玻璃只分 regular（默认可读）与 clear（仅适合媒体背景，亮背景上需约 35% 压暗）。

### 1.4 动效规律

可打断的弹簧、控件在区段间的形变与融合、转场；Reduce Motion 下退化为淡入/瞬切。长图卡片没有动效，可借的只有「状态切换用形变而非跳变」这一思路，留给控制台与未来交互版。

### 1.5 信息密度

中低。负空间是主要的分层工具：同组靠拢、跨组拉开；次要信息降为 Footnote/Caption；一屏一个主任务。对卡片的含义是：**密可以，乱不行**，用留白和分组替代通篇分割线。

### 1.6 可访问性

Dynamic Type（放大时换行、改单列，禁止缩字截断）、Bold Text、Increase Contrast、Reduce Transparency（自动把材料变不透明或换纯色）、Reduce Motion、VoiceOver；11pt 下限；4.5:1 正文 / 3:1 大字；不以颜色为唯一编码；图标必须带文字标签。

### 1.7 反模式

玻璃叠玻璃；把玻璃放进内容区或滚动区；用不透明灰替代有活力的颜色；过度定制 bar；用缩字/截断掩盖排版失败；小字配 Light/Thin；长段全大写；长文本居中或两端对齐；在材料上硬编码颜色。

### 1.8 工程代价

原生 SwiftUI 几乎零成本；Web 复刻玻璃要 `backdrop-filter` + 多层描边高光，GPU 与电量代价高，背景不可控导致对比度不稳，截图时还引入渲染差异；SF 字体不可随包分发，只能系统栈回退。对静态 PNG 卡片，玻璃收益为零（背景就是自己的卡面），还要额外写不透明 fallback。

### 1.9 审美取向

克制、精确、光学对齐、平静；「chrome 半透，内容不透明」。

### 1.10 采用结论与落地映射

**结论：部分采用。**
- 采用：清晰性/层级/负空间；同心圆角；语义字阶与最小字号；11pt、4.5:1 门槛；「材料只属于导航层」；按宽度等比缩放字号（Dynamic Type 的静态等价物）。
- 不采用：Liquid Glass 实体（regular/clear、折射高光、模糊）、玻璃叠层、纯图标导航。
- 落地映射：`--r-card: 28px; --r-panel: 12px`（28 − 16 光学间距 ≈ 同心）；`--r-tile: 8px; --r-pill: 999px`；`--k: calc(var(--card-w) / 480)`，全部字号与间距乘 k；`.card` 永远不透明 `--surface`，只有 `.top` 页眉可加一层 `linear-gradient(180deg, var(--surface-top), var(--surface))` + 底部 1px `--line` 当「chrome 带」；最小字号：正文 15k、caption 12.5k、装饰 11k；文字只换行不缩字（现有 `overflow-wrap: anywhere` 正确，禁止加 `text-overflow: ellipsis` 到正文）。

---

## 2. Microsoft Fluent 2

### 2.1 设计哲学

跨平台一致、冷静自信；以设计令牌为共同语言，采用 **global → alias（semantic）两层令牌**；五要素是深度、材质、光、动效、可访问性；主张「信息密集但有序」：密度不靠压字号，靠尺寸语义（controlSize）和 4px 网格对齐。

### 2.2 度量体系

间距阶梯（4px 基线）：0, 2, 4, 6, 8, 10, 12, 16, 20, 24, 28, 32, 36, 40, 48, 52, 56（2/6/10 用于图标光学对齐）；Web 字阶：Caption 2 10/14、Caption 1 12/16、**Body 1 14/20（默认）**、Subtitle 2 16/22、Subtitle 1 20/26、Title 3 24/32、Title 2 28/36、Title 1 32/40、Large Title 40/52、Display 68/92；字重 Regular / Medium / Semibold / Bold，标题以 Semibold 为主。控件尺寸 small 24 / medium 32（默认）/ large 40。形状：0 / 2（小徽章、**小于 32px 的元素**）/ 4（按钮、下拉）/ 8（大按钮）/ 12（面板、浮层）/ 50%。断点 320–479 / 480–639 / 640–1023 / 1024–1365 / 1366–1919 / 1920+。触控 44×44（Web/iOS）、48×48（Android）。对比度 4.5:1 正文、3:1 大字（粗体 >18.5px 或常规 >24px）。焦点为双环（2px 外描边 + 1px 内环）。

### 2.3 组件语法

层级靠 elevation 六档：shadow2（无边防卡片、FAB 按下）、shadow4（无边防卡片）、shadow8（FAB、浮起卡片、浮起栏）、shadow16（callout、hover card）、shadow28（bottom sheet、侧栏、浮起 tab）、shadow64（弹窗）；每档由 key（边缘锐影）+ ambient（距离柔影）两层组成，Windows 上用 1px 描边代替 key shadow。**彩色表面不用主阴影阶梯**，改用品牌阴影并按表面亮度计算透明度（`Round(42 − 0.116 × luminosity)`、`Round(34 − 0.09 × luminosity)`）。圆角规则：屏幕边缘不圆角；同组元素（如 split button 两半）之间不留圆角缝。材质：Mica（不透明、取壁纸色调，作窗口底）、Acrylic（模糊 20–30px + saturate + 噪点，只用于临时浮层）、Smoke（模态压暗），Web 默认 Solid。

### 2.4 动效规律

功能导向、快：控件状态约 80–150ms，面板 200–300ms，强调缓出；尊重 reduced motion；材质视差留给系统层。静态卡片不取。

### 2.5 信息密度

中偏高。Body 14/20、控件 32 高是默认；没有全局 density 开关，靠 size + spacing 令牌组合出 compact/comfortable/WinUI 的 compact 模式（行高 32 vs 40）。密集的前提是严格对齐。

### 2.6 可访问性

4.5:1 / 3:1；44/48 触控；双环焦点；高对比/强制色模式；文本 200% 缩放；不以颜色为唯一编码；Caption 2（10px）不能承载关键信息。

### 2.7 反模式

圆角不落档；屏幕边缘圆角；同组元素之间造圆角缝隙；彩色表面用主阴影；为装饰加模糊（Web 上 `backdrop-filter` 代价高）；把 Mica 搬上 Web；复杂背景上放小字；文档与代码圆角档不一致（设计页 Large=8，Fluent UI v9 是 Large=6 / XLarge=8，落地以代码令牌为准）。

### 2.8 工程代价

令牌面大（尺寸 × 密度 × 品牌阴影），组件库体量大；Acrylic 在 Web 需要 `backdrop-filter: blur(20–30px) saturate(...)` + 噪点 + 不透明 fallback（solidAcrylic），渲染与降级成本都在使用方。对卡片只借令牌结构与层级阶梯，成本近乎零。

### 2.9 审美取向

冷静、有序、轻微桌面感；中性灰 + 单一品牌强调色；1px 描边与柔和阴影并用，比 Apple 更「工程」。

### 2.10 采用结论与落地映射

**结论：部分采用。**
- 采用：4px 间距阶梯；4/8/12 圆角档与「小于 32px → 2px」；elevation 只取两档（外卡 1 档阴影，内嵌面板 0 阴影 + 1px 线）；暗色「顶光描边」；两层层级（现状已是）；屏幕边缘/同组元素不圆角。
- 不采用：Mica / Acrylic / Smoke 模糊材质；shadow28/64；Segoe 优先字栈（中文仍用 MiSans / HarmonyOS Sans / Noto Sans CJK）；Display 68px 展示字阶。
- 落地映射：`--r-sm: 2px; --r-md: 4px; --r-lg: 8px; --r-xl: 12px`；小方徽章（名次、页码、等级）统一 2px，胶囊保持 999；`.prov / .cmd-card / .kv-panel / .seg > .seg-item` 全部 `box-shadow: none`；暗色 `.card { border-top-color: rgba(250, 250, 250, .16) }`；卡片纵向节奏用 4/8/12/16/20/24（现有 15px 分节改 16px、组内 8px）。

---

## 3. Ant Design X（与 Ant Design 6 底座）

### 3.1 设计哲学

Ant Design 讲「自然、确定、意义、生长」；X 面向 AI 提出 **RICH 范式**——Role 角色（真实一致、流畅自然、有人情味）、Intention 意图（明确意图类型、提供意图预期、引导意图表达）、Conversation 会话（开始/追问/提示/确认/错误/结束六阶段）、Hybrid UI 混合界面（唤醒/表达/确认/反馈四段）。2025-11-22，Ant Design 6 与 Ant Design X 2.0 同日发布：AntD 6 改为**纯 CSS 变量架构**并给全部组件补齐语义 DOM；X 2.0 拆成 `@ant-design/x`、`@ant-design/x-markdown`、`@ant-design/x-sdk` 三包。

### 3.2 度量体系

AntD 令牌三层：seed → map → alias。`fontSize 14`（SM 12 / LG 16 / XL 20）、`lineHeight 1.5714`、`borderRadius 6`（XS 2 / SM 4 / LG 8）、`controlHeight 32`（SM 24 / LG 40 / XS 16）、padding 16 / SM 12 / XS 8；文本四阶 `rgba(0,0,0,.88 / .65 / .45 / .25)`；边框 `#d9d9d9` / `#f0f0f0`；背景 layout `#f5f5f5` / container `#fff` / elevated `#fff`；主色 `#1677ff`，成功 `#52c41a`、警告 `#faad14`、错误 `#ff4d4f`；暗色由算法派生（default / dark / compact）。注意 tertiary（.45）在白底上仅 3.36:1，不是可读正文色。

### 3.3 组件语法

X 2.0 的语法对卡片最有参考价值：
- **Bubble**：`variant` filled / outlined / shadow / borderless；`shape` default / round / corner；`placement` start / end；槽位 header / content / footer / avatar / extra，`footerPlacement` 可外置或内置；`typing` 默认 fade-in（`step 6`、`interval 100ms`、`keepPrefix`），`streaming` 时完成回调延后；可编辑。`Bubble.List` 内置 role ai / user / system / divider，消息状态 `local / loading / updating / success / error / abort`；`Bubble.System` 与 `Bubble.Divider` 承担系统提示与分隔。
- **Sender**：槽位化（header / footer / prefix / suffix），配 Attachments（`multiple`、`maxCount`）与 FileCard。
- **ThoughtChain / Think**：思维链与工具调用时间线；节点 `status` loading / success / error / abort；`line` solid / dashed / dotted / false；`iconSize 14`、`itemBorderRadius 6`；`collapsible` 默认 false、`destroyOnHidden` 默认 true；`variant` solid / outlined / text；`ThoughtChain.Item` 是单行简化版。
- **Sources**：可折叠来源列表（默认展开）+ inline 模式（句内编号 + 悬浮卡，浮层宽 300）。
- **Actions**（Copy / Feedback / Audio）、Notification、Conversations（分组、快捷新增）、Welcome、Prompts、Suggestion；X Markdown 做流式缓冲与 LaTeX / Mermaid / 代码高亮插件；X SDK 提供 `useXChat`、`useXConversations` 与 Default / OpenAI / DeepSeek provider。

### 3.4 动效规律

Bubble 打字机默认淡入（每 100ms 6 字）、光标闪烁 0.8s、流式动画、Actions 生成动画；AntD 动效时长 0.1 / 0.2 / 0.3s。静态图只取「生成中 → 完成 / 失败」的状态替换语义。

### 3.5 信息密度

中高：14px 基准、32px 控件，气泡列表靠间距分组，ThoughtChain 纵向紧凑。

### 3.6 可访问性

AntD 有完整 ARIA/键盘体系，X 新组件仍在补齐；tertiary/.25 文本不可承载信息；Bubble 主要靠方位（start/end）与形状区分角色，静态图必须同时给 role 文案；Sources 的 inline 弹卡依赖 hover，PNG 里不可用。

### 3.7 反模式

4 变体 × 3 形状 × 2 方位 = 24 种气泡全上；思维链默认全展开把长图淹没（`collapsible` 默认 false，须手动开）；把 hover 弹卡当引用呈现；用打字机动画表达状态；气泡不设 max-width；把默认蓝绿红直接搬进品牌色场。

### 3.8 工程代价

React 19 + CSS-in-JS（v6 转纯 CSS 变量，`zeroRuntime` 需静态提取）；X 2.0 破坏性变更（Sender 删除 `actions`、移除 `useXAgent`、ThoughtChain 重构）；三个包 + SDK 体量；对「Rust 拼 HTML + Chromium 截图」零可复用——**只能借组件语法与状态枚举**。

### 3.9 审美取向

企业级干净，圆角 6–12，蓝主色、浅灰底白卡，工具感强于杂志感。

### 3.10 采用结论与落地映射

**结论：部分采用（语法与状态模型），不采用其运行时与默认配色。**
- 消息：`.msg[data-role=user]` = filled + end + corner（`--primary-container` 底、无边框、14px 圆角 + 贴身一角 4px）；助手 = outlined（`--surface-low` + `--line`）；系统 = 无气泡、12.5px `--ink-muted`、上下 1px `--line-soft`（即 Bubble.Divider）；缺失消息保留 `.msg.missing` 虚线；`max-width: 88%`；同角色连续 gap 6px、跨角色 12px。
- 新增 `Block::Steps`（ThoughtChain 语法）：2px 竖线（已完成 `--line` 实线、进行中 `--mint` 虚线），节点 14px 状态图标，标题 14/700，描述 12.5/500 `--ink-muted`，节点圆角 12；超过 2 步默认折叠为「展开 N 步」；四态 loading / success / error / abort 映射 `--primary / --success / --error / --ink-faint`。
- 引用：正文 `[n]` 上标 10px 等宽 `--primary-strong`，文末 `sources` 列表（标题 13px，域名 11.5px 等宽 `--ink-faint`），不用 hover。
- 令牌：不引入 `--ant-*`；把现有 Zinc 变量视为 alias 层，新增组件令牌 `--bubble-bg / --bubble-border / --bubble-user-bg / --callout-tone`。

---

## 4. MUI / Material UI

### 4.1 设计哲学

MUI 是「Material Design 的 React 实现 + 可主题化平台」：`theme` 单一事实源，`sx` 作逃生口，v7 统一 `slots`/`slotProps`。必须区分两件事：**MUI 默认观感至今仍是 Material Design 2 式**（Roboto、4px 圆角、投影、全大写按钮），而 Google 2025-05 发布的 **Material 3 Expressive**（15+15 字阶：Emphasized 只改字重与字距、不改字号行高；圆角扩到 4–48 档；弹簧动效 spatial fast 350ms / default 500ms、effects fast 150ms / default 200ms）MUI 尚未跟进。

### 4.2 度量体系

MUI 默认主题：`spacing` 单位 8px（`theme.spacing(n) = 8n`）；`shape.borderRadius 4`；断点 0 / 600 / 900 / 1200 / 1536；`htmlFontSize 16`、`typography.fontSize 14` 为基准；body1 `1rem`（16px）、body2 `.875rem`（14px）、button `.875rem/500` 全大写 `letter-spacing .02857em`、caption `.75rem`（12px）、overline `.75rem` 全大写、h6 `1.25rem/500`、h4 `2.125rem`、h1 `6rem/300`；行高 1.5；字体 Roboto；`shadows[1..24]`；zIndex modal 1300 / snackbar 1400 / tooltip 1500；transitions 150 / 200 / 250 / 300 / 375 / 225 / 195ms，标准缓动 `cubic-bezier(.4, 0, .2, 1)`。

### 4.3 组件语法

palette 角色（primary / secondary / error / warning / info / success，text.primary / .secondary / .disabled，background.default / .paper，divider，action）；v7 的主题能力：`colorSchemes` + `cssVariables: true` + `useColorScheme()` + `InitColorSchemeScript` 防闪烁，`theme.applyStyles('dark', …)` 取代 `mode === 'dark'` 分支；`slots`/`slotProps` 统一（`componentsProps` 弃用）；CSS layers（`enableCssLayer`）；v7.3 的 `nativeColor` 用 `color-mix()`。组件里可直接借的是 **Alert**（severity success / info / warning / error × variant filled / outlined / standard）、Chip、Card（variant elevation / outlined + CardHeader / CardContent / CardActions）、Typography 13 变体、List/ListItem（dense）、Stack、Divider、Skeleton、Snackbar。

### 4.4 动效规律

Ripple、Collapse、Fade、Grow、Skeleton wave / pulse、Snackbar slide，时长走 transitions 阶梯。静态图不取，阶梯留给控制台。

### 4.5 信息密度

中等：body1 16 / body2 14，Card 内边距 16，ListItem 需 dense 才收紧；比 AntD 松、比 HIG 紧。

### 4.6 可访问性

组件层 ARIA、焦点陷阱、键盘齐全；风险在默认值：button 的 `.02857em` 字距对汉字偏松，全大写规则对中文无意义；`text.disabled` 对比不足；Roboto 无 CJK，回退字体度量不一致，必须自建字体栈（现有 MiSans 栈正确）。

### 4.7 反模式

每层卡片都叠 elevation（「浮起一切」的 MUI 味）；`sx` 里写死颜色绕过主题；用 `palette.mode` 分支造成水合闪烁；把 13 个 typography 变体原样搬进 480px 卡；全大写 + 字距规范用于中文；12px caption 在中文下偏小。

### 4.8 工程代价

Emotion 运行时 CSS-in-JS；零运行的 Pigment CSS 仍在迁移期（`styleOverrides` 不能用 `ownerState`，需改 `variants`）；`cssVariables` 降低切换成本；包体大。对 Acumen 只能借主题模型与 Alert 语法。

### 4.9 审美取向

熟悉、材料感、投影 + 标准蓝，略显 2018；M3 Expressive 更活泼（大圆角、弹簧、tonal 色阶），但 MUI 未实现。

### 4.10 采用结论与落地映射

**结论：部分采用。**
- 采用：Alert 的四级 severity × 三 variant 语法；outlined 卡片 + 单档 elevation；M3E「强调只改字重/字距」；圆角档 4/8/12/16/24；CSS 变量主题 + `data-theme`/`body.dark` 防闪；8px 节奏。
- 不采用：Roboto 优先字栈、全大写按钮规范、24 档投影、Emotion 运行时、13 变体字阶。
- 落地映射：`.callout[data-tone="info|success|warning|error"][data-variant="soft|outline"]`——soft = 10% tone 底 + 30% tone 边框 + 4px 直条；outline = 透明底 + 30% 边框、无直条；`.empty / .kv-panel / .prompt-box` 视作 outlined 卡（保持 `box-shadow: none`）；`.card` 只留 1 档阴影；主题切换继续 `body.dark` + CSS 变量，不新增 `prefers-color-scheme` 分支（截图引擎不受系统主题影响）。

---

## 5. Chakra UI（v3）

### 5.1 设计哲学

可访问性优先 + 可组合。v3（2024-10）重写为 Ark UI（无头行为与 a11y）+ Panda CSS 风格样式引擎（CSS 变量）+ Park UI 默认主题；核心主张：**语义令牌让明暗自适应，recipe 让变体可声明**。审美上它与 Acumen 现有的 shadcn Zinc 味最接近，迁移成本最低。

### 5.2 度量体系

间距 1 = 0.25rem（4px）；字号 xs 12 / sm 14 / md 16 / lg 18 / xl 20 / 2xl 24 / 3xl 30 / 4xl 36 / 5xl 48；圆角 2xs 2 / xs 4 / sm 6 / md 8 / lg 12 / xl 16 / 2xl 24 / 3xl 30 / 4xl 36 / full；断点 sm 480 / md 768 / lg 992 / xl 1280 / 2xl 1536；gray 调色板扩到 11 阶。语义令牌三组：`bg / bg.subtle / bg.muted / bg.emphasized / bg.inverted / bg.panel`，`fg / fg.muted / fg.subtle / fg.inverted`，`border / border.muted / border.subtle / border.emphasized / border.inverted`，另有 `bg.error|warning|success|info`、`fg.*`、`border.*` 同名族。`colorPalette` 八角色：solid / contrast / fg / muted / subtle / emphasized / focusRing（3.30 起加 border）。CSS 变量前缀 `--chakra-`。

### 5.3 组件语法

`createSystem(defaultConfig, …)` / `defineConfig`，token 值必须包成 `{ value }`；`defineRecipe`（单元素）与 `defineSlotRecipe`（多槽位，如 Card / Table）+ `createSlotRecipeContext`；textStyles / layerStyles / animationStyles；conditions（`_light` / `_dark`、容器查询 `_cqSm`）；color mode 交给 next-themes（`className="light|dark"`），`useColorModeValue` 已删。组件：Button（solid / subtle / surface / outline / ghost / plain）、Badge、Alert（status info / warning / success / error，可带 indicator）、Card（header / body / footer）、Stat（label / value / help）、Table、Tag、Skeleton、Tabs、Dialog、Drawer、Popover。

### 5.4 动效规律

`transition` 属性 + keyframes + animationStyles，无强制动效令牌，reduced-motion 需自做；静态图零依赖。

### 5.5 信息密度

中等偏松（md 16px 基准，默认 padding 大方），4px 基线。

### 5.6 可访问性

Ark UI 给足焦点管理、键盘、ARIA；`focusRing` 令牌让焦点环成为统一角色；对比度不自动保证：亮色 `fg.subtle` 是 gray.400，白底约 2.6:1，只能做装饰；`fg.muted`（gray.600，约 5.7:1）才是可读下限；`border.subtle` 不能当分隔线。

### 5.7 反模式

用 `fg.subtle` / `border.subtle` 承载正文与关键边界；写 `_dark={{…}}` 绕过语义令牌；`colorPalette` 只定义 tokens 不定义 semanticTokens（变体失效）；在 recipe 里写运行时函数；`variant="surface"` + 阴影堆成软糖 UI；浅色模式硬编码 hex。

### 5.8 工程代价

Emotion 运行时 + Ark/Zag 依赖；v3 迁移破坏性大（`useColorMode`、`styleConfig` 移除）；`createSystem` + snippet CLI 有学习成本。对 Acumen 不可直接用，但语义令牌与 recipe 思想可直接抄。

### 5.9 审美取向

干净、现代 SaaS，柔和圆角（8/12/16/24）、中性灰、细边框、清晰焦点，与 Zinc + emerald 同源。

### 5.10 采用结论与落地映射

**结论：部分采用（语义令牌角色与 recipe 语法最值得抄）。**
- 采用：`bg / fg / border` 三层语义 + `colorPalette` 八角色；recipe 变体（tone × variant × size）；textStyles 语义类；`_dark` 条件命名；4px 基线。
- 不采用：Emotion / Ark 运行时、next-themes、默认 gray 调色板、`fg.subtle` 级别的可读性。
- 落地映射：
  - Alias（四个卡片插件共用）：`--bg: var(--page-bg); --bg-panel: var(--surface); --bg-subtle: var(--surface-low); --bg-muted: var(--surface-mid); --fg: var(--ink); --fg-muted: var(--ink-muted); --fg-subtle: var(--ink-faint); --border: var(--line); --border-subtle: var(--line-soft)`。
  - 每色八角色：`--{emerald,success,warn,error,info,neutral}-{solid,contrast,fg,subtle,muted,emphasized,border,focus-ring}`；现有 `--primary-soft / --primary-container / --on-primary-container` 映射为 subtle / muted / contrast。
  - Recipe 属性：`.callout[data-tone][data-variant]`、`.tag[data-tone][data-size]`、`.msg[data-role]`、`.mchip[data-state="current|idle"]`。
  - 文本样式：`--text-body: 15k/1.68`、`--text-body-sm: 13k/1.58`、`--text-caption: 12.5k/1.5`、`--text-label: 12k/1.45/700`、`--text-title-1..3`。
  - 读性修正：亮色 `--ink-faint #71717a` 在 `--page-bg #f4f4f5` 上仅 4.40:1，改 `#6b6b74`（page-bg 4.80、surface-low 5.05、白底 5.28）。

---

## 6. 跨系统对比

### 6.1 量化对照

| 项 | Apple HIG | Fluent 2 | Ant Design X / AntD 6 | MUI v7 | Chakra v3 |
|---|---|---|---|---|---|
| 间距基准 | 4/8pt 节奏 | 4px 阶梯 0–56（含 2/6/10） | 4px 基线、8px 节奏 | 8px 单位 | 4px 单位 |
| 默认正文 | 17/22pt | 14/20 | 14/1.571 | body1 16 / body2 14 | md 16 |
| 最小字阶 | 11pt | 10（Caption 2） | 12 | 12（caption） | 12（xs） |
| 圆角 | 固定 / 胶囊 / 同心 | 0/2/4/8/12/full；<32px→2 | 2/4/6/8/full | 4 默认 | 2/4/6/8/12/16/24/full |
| 层级/材质 | Liquid Glass 仅导航层 + 5 档材料 | shadow2–64 + Mica/Acrylic + 1px 描边 | bgElevated + 投影 | shadows[1..24] | xs–2xl 阴影 |
| 断点 | size class | 320/480/640/1024/1366/1920 | 576/768/992/1200/1600 | 600/900/1200/1536 | 480/768/992/1280/1536 |
| 主题机制 | 语义样式 + Dynamic Type | global → alias | seed → map → alias + CSS 变量 | palette + colorSchemes + CSS 变量 | tokens / semanticTokens + recipes |
| 运行时 | 原生 | Fluent UI React v9 | React + cssinjs（v6 纯 CSS 变量） | React + Emotion | React + Emotion + Ark |
| 默认密度 | 松 | 中偏紧 | 紧 | 中 | 中偏松 |
| 卡片结论 | 部分采用 | 部分采用 | 部分采用 | 部分采用 | 部分采用 |

### 6.2 卡片八问判定

图例：✓ 采用　◐ 部分采用　✗ 不采用。

| 卡片维度 | HIG | Fluent 2 | Ant Design X | MUI | Chakra | Acumen 取向 |
|---|---|---|---|---|---|---|
| 材质与层级 | ◐ 层/同心，不用玻璃 | ✓ elevation 阶梯 + 描边 | ◐ elevated≈投影 | ✗ 投影过重 | ◐ 细边框 | 3 层表面 + 1px 线 + 1 档阴影 |
| 排字 | ✓ 最小字号 + 缩放 | ◐ 4px 阶梯 | ◐ 14px 基准 | ◐ 14/16 | ◐ 16 基准 | 15k/1.68、tabular-nums、显式 autospace |
| 色彩与明暗 | ◐ 语义色 | ◐ 中性 + 强调 | ◐ alias token | ◐ colorSchemes | ✓ 语义角色 | bg/fg/border + 6 色 8 角色 |
| 密度节奏 | ✓ 负空间 | ✓ 4px 阶梯/尺寸 | ◐ 14px 紧凑 | ◐ 8px | ◐ 4px | 组内 8、跨组 16、列表行 44 |
| 长内容 | ◐ 行长 | ◐ 信息密集 | ✓ Bubble / ThoughtChain / Markdown | ◐ List dense | ◐ textStyles | 分节 16、代码 13.5k/1.6、来源静态化 |
| 消息形态 | ✗ 无气泡模型 | ✗ | ✓ variant × shape × placement | ◐ Card outlined | ◐ Card slots | 两种气泡 + 一条系统分隔 |
| 状态语法 | ◐ 色彩 + 图标 + 文案 | ✓ 描边与焦点 | ✓ 六态 status | ✓ Alert 4×3 | ✓ Alert status | callout 4×2 + 六态徽标 |
| 页眉页脚/品牌 | ✓ 负空间/分层 | ◐ 1px 顶光描边 | ◐ Bubble.System | ◐ CardHeader | ◐ slot recipe | 3 个锚点 + 页码 |

---

## 7. 对 Acumen 卡片的 10 条最关键启示

1. **先修宽度与字号的换算：`k = W / 480`。** 390dp 全宽显示时 480 版正文 15px = 12.2dp 达标，608/640 版正文 14px 只有 9.0/8.5dp；help 的 h1 36px 恰好等于 27 × 640/480，标题放大了、正文没跟上。规则：`--k: calc(var(--card-w) / 480)`，字号、间距、圆角、阴影一律乘 k；W 取 480 / 560 / 640 / 720 / 760 五档，正文 = 15k（640 → 20px，760 → 24px），等效低于 11.5dp 不出图。单页高度 ≤ 8W（480 → 3840px，760 → 6080px，约 4 屏，2× 下 ≤ 18.5MP，仍在 3200 万预算内），超出拆页并在页脚标 `2/3`。

2. **中文行长 30–38 字，正文列宽上限 `--measure: 38em`。** HIG 的 50–75 拉丁字符对应中文 30–38 字（手机长文 28–35 字、行高 1.6–1.8）。480 卡内容宽 418px（15px 下 27.8 字）可接受；640 卡正文 20k 时 566px 内容宽 = 28.3 字/行刚好；760 卡必须 `max-width: 620px` 居中或加左右留白，禁止通栏。行高 15px 用 1.68、≥20px 用 1.7；段距 0.55em（现 8px/15 ≈ 0.53em 可保留）。

3. **把中文混排三件套写进全局样式。** `font-variant-numeric: tabular-nums`（已有）覆盖所有数字、时间、名次；`text-autospace: normal` 显式写（Chrome 140+/2025-11 Baseline，初始值仍是 `no-autospace`，用 `@supports` 包裹）给汉字与拉丁/数字加约 1/8 em 间隙；`text-spacing-trim: trim-start`（Chromium 专属，需接受引擎差异）压缩全角标点前导空白。正文 `letter-spacing: 0`，仅大写拉丁 kicker 用 0.08em；禁止在代码以外用等宽字体排数字。

4. **字号地板：只换行，不缩字。** 480 版：正文 15、代码 13.5（现 12.5 / 12 → 等效 10.2 / 9.75dp，低于自定的 11.5dp 门槛）、caption 12.5、label 12、纯装饰 ≥11；更宽的卡一律 ×k。正文与标题禁用 `text-overflow: ellipsis`；`.room-desc` 的 2 行 clamp 保留但须有全文出口；`.kicker-en` 10px 只是装饰，承载信息时 ≥11k。

5. **对比度修三处硬伤。** 亮色 `--ink-faint #71717a` 在 `--page-bg #f4f4f5` 上 4.40:1 → 改 `#6b6b74`（4.80 / 5.05 / 5.28）；`--error #dc2626` 在 10% 软底上仅 4.13:1、`--warn #b45309` 在 10% 软底上仅 4.39:1 → 新增 `--error-strong #b91c1c`（软底 5.54）与 `--warn-strong #92400e`（软底 6.20），`.callout` 标题/正文用 `--tone-fg` 而非 `--tone`；深色现状全部 ≥4.8（ink-faint/surface 5.25、warn 10.6、error 6.4）保留。颜色只用于状态与主操作，正文永远 `--ink`。

6. **三层表面、一档阴影、暗色顶光。** 只用 `--surface`（卡面）/ `--surface-low`（内嵌面板）/ `--surface-mid`（chip、内联代码）三层 + `--line` 1px 线；外卡唯一阴影保持 `0 2px 8px rgba(9,9,11,.06)`；`.prov / .cmd-card / .kv-panel / .seg > .seg-item` 全部 `box-shadow: none`；暗色 `.card` 加 `border-top-color: rgba(250,250,250,.16)` 当 Fluent 式顶光描边。卡内禁止再套带阴影的卡。

7. **Liquid Glass 不进内容层，chrome 只留一条渐变带。** 卡片是 content layer：正文面不透明、无 blur；`.top` 页眉可用 `linear-gradient(180deg, var(--surface-top), var(--surface))` + 底部 1px `--line` 代替玻璃；任何半透明只限 `--mint-tint`、`--primary-soft` 这类已验证的 soft 底，并保证有不透明 fallback（纯色等价）。静态截图里玻璃没有信息收益，只有对比度与渲染风险。

8. **气泡只留两型 + 一条系统分隔；思维链用四态时间线。** 用户 = filled + end + corner（`--primary-container`、无边框、14px 圆角、贴身角 4px）；助手 = outlined（`--surface-low` + `--line`）；系统 = 无气泡 12.5px `--ink-muted` + 上下 1px `--line-soft`。`max-width: 88%`；同角色连续 gap 6px、跨角色 12px；时间戳/序号 11.5px 等宽只出现一次。`Block::Steps`：2px 竖线、14px 状态图标、14/700 标题、12.5/500 描述、超过 2 步默认折叠，状态 loading / success / error / abort 四态。

9. **状态语法收敛为 4 severity × 2 variant，并写死「原因 + 下一步」。** `.callout[data-tone=info|success|warning|error][data-variant=soft|outline]`：soft = 10% tone 底 + 30% tone 边 + 4px 直条；outline = 透明底 + 30% 边、无直条；标题 13.5/800、正文 13/1.58。错误/警告必须两行：`原因：…` + `下一步：…`；空态固定三段（主文案 14.5/800、解释 13、一个可执行动作），不加插画；`.empty` 虚线框与 `.msg.missing` 保留。

10. **令牌分两层并跨插件统一；品牌签名只留 3 个锚点。** alias 层 `--bg / --bg-panel / --bg-subtle / --bg-muted / --fg / --fg-muted / --fg-subtle / --border / --border-subtle` 映射现有 Zinc 值，oai / help / ai-news / gles 四套卡共用同一份 alias 与 textStyles；每个语义色八角色（solid / contrast / fg / subtle / muted / emphasized / border / focus-ring），`.callout / .tag / .mchip / .msg` 全走 data 属性变体。品牌签名固定 3 个锚点：顶栏（32px tile + 知微 14.5/800 + 11k 等宽 kicker）、外卡 28/12 微切角、页脚（15px mark + 「知微 Acumen」12px + 右侧命令/提示/`2/3` 页码）；正文内不再重复 logo 水印；顺手修掉 `.md .code-lang` 的旧靛蓝 `#b9b5e8`（改 `--ink-faint` 或 `--mint`）。

---

## 参考来源

- Apple HIG · Materials / Typography：https://developer.apple.com/design/human-interface-guidelines/materials ，https://developer.apple.com/design/human-interface-guidelines/typography
- Apple WWDC25 Session 356 *Get to know the new design system*：https://developer.apple.com/videos/play/wwdc2025/356/ ；WWDC25 Group Lab – Design 记录：https://developer.apple.com/forums/thread/791070
- Fluent 2 · Typography / Layout / Shapes / Elevation：https://fluent2.microsoft.design/typography ，https://fluent2.microsoft.design/layout ，https://fluent2.microsoft.design/shapes/ ，https://fluent2.microsoft.design/elevation
- Ant Design X 2.0 发布说明：https://github.com/ant-design/x/issues/1357 ；Bubble / ThoughtChain / Sources 文档：https://x.ant.design/components/bubble ，https://x.ant.design/components/thought-chain ，https://x.ant.design/components/sources ；RICH 范式：https://x.ant.design/docs/spec/introduce
- Ant Design 6.0 发布：https://github.com/ant-design/ant-design/issues/55804 ；CSS in v6：https://ant.design/docs/blog/css-tricks
- MUI 默认主题与迁移：https://mui.com/material-ui/customization/default-theme/ ，https://mui.com/material-ui/customization/typography/ ，https://mui.com/material-ui/migration/migrating-to-pigment-css/
- Chakra UI v3 主题与语义色：https://chakra-ui.com/docs/theming/overview ，https://chakra-ui.com/docs/theming/colors ，https://chakra-ui.com/llms-v3-migration.txt
- Chrome for Developers · Four new international CSS features（text-autospace / text-spacing-trim）：https://developer.chrome.com/blog/css-i18n-features
