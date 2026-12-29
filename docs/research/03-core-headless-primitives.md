# 03 · 核心无头原语与组件体系深度研究：Radix UI、Base UI、React Aria、Ark UI、HeroUI

> 核验时间 2026-12。对象：Acumen 的两套自研界面——① 截图卡片（`crates/plugins/*/res/cards/*.css` + `src/card.rs` 生成的自包含 HTML，Chromium 截图为 PNG）；② 零依赖 Web 控制台（`res/console-src/`）。数值未另注者来自官方文档或本仓库令牌。
> 一句话结论：**五个系统已在“data-* 表达状态、行为与视觉分层”上合流；Acumen 吸收其属性词汇、合成思想、过渡模型与 HeroUI 的表面数值，不引任何运行时。**

## 1. Radix UI｜data-state 的开创者，稳定但放缓

**定位与哲学**：WorkOS 维护的“unstyled, accessible primitives”。原则是“行为归原语、皮肤归你”：原语只承诺 ARIA 语义、键盘/焦点/指针交互、可控与非可控状态，不带任何视觉。合成靠 `asChild`（内部 `Slot`）把行为 props/ref/事件合并到你的子元素上，不需要为“链接样式的按钮”再造组件。2026 现状：仍可用，但提交速度明显放缓、集中在单一维护者，缺 Combobox；2026-07 起 shadcn/ui 把 Base UI 设为新项目默认（仍支持 Radix），它退为“稳定但冻结”的选项。

**API 与状态模型**：复合组件（`Accordion.Root/Item/Trigger/Content`）；`open/defaultOpen/onOpenChange`、`value/defaultValue/onValueChange` 成对（可控=值+回调）。样式钩子全在 DOM 属性：`data-state`（`open|closed`、`checked|unchecked|indeterminate`、`on|off`、`active|inactive`）、`data-disabled`、`data-highlighted`、`data-orientation`、`data-side/align`、`data-placeholder`；浮层暴露几何变量 `--radix-accordion-content-height`、`--radix-select-trigger-width`、`--radix-popper-available-width`。底层积木是 `Slot`、`Portal`、`FocusScope`、`DismissableLayer`、`RovingFocusGroup`、`Presence`、`useControllableState`。

**可访问性**：逐组件对齐 WAI-ARIA APG：`aria-expanded/controls/labelledby`、`aria-selected`、`aria-checked="mixed"`、`aria-pressed`；RovingFocusGroup 做“组内单一 tab stop + 方向键/Home/End/typeahead”；FocusScope 圈禁并归还焦点；DismissableLayer 统一 Esc、外部 pointerdown、外部 focus 与嵌套层；模态时 `aria-hidden` 其余 DOM 并锁滚动。

**样式与 token**：Primitives 零样式零 token。Radix Themes 另起一层：12 步灰阶/强调色、`--radius-1..6`、`--space-1..9`、`--shadow-1..6`、`--scaling: 90%–110%`——用全局缩放因子调密度，而不是给每个组件加 size。

**动效**：`data-state` + `Presence`（等 `animationend` 再卸载，配 `forceMount` 兼容 Motion 等 JS 库）；Accordion 高度过渡靠 `--radix-accordion-content-height` 写 keyframes。**信息密度**：Primitives 不主张；Themes 中等密度、4px 网格。**工程代价**：React-only；`asChild` 要求子组件 `forwardRef` 且只能一个子元素；`forceMount` 后隐藏内容里的可聚焦节点不会自动退出 Tab 序；无 Combobox/多选原语。

**反模式 / 审美**：自定义子组件不转发 ref；只写 `[data-state=checked]` 漏掉 `indeterminate`；依赖内部 `data-radix-*` 属性；Themes 之上狂改 token 造成双轨；`forceMount` 配 `display:none` 仍留可聚焦点。审美上 Primitives 中立，Themes 是“干净、克制、专业”的高对比办公风：发丝线、1–6 级轻阴影、圆角阶梯。

> **采用结论｜部分采用**：不引运行时，只取三条——(1) `data-state` 只放组件级双态，正交状态另用 `data-disabled`；(2) `asChild` 的合成思想是“行为叠加到已有元素”：给 `<h2>`/`<li>` 直接加 class 与 `data-*`，不加 wrapper；(3) 可控/非可控成对与 `Presence` 的“先延迟卸载、再删 DOM”。落地：`.md-badge`、`.md-chip`、`.md-callout` 的色调全走 `data-tone`，禁止 `.md-badge-on` 式修饰类。

## 2. Base UI｜Radix 的修正版：布尔状态属性 + render prop

**定位与哲学**：MUI 主导，作者含 Radix 联合创始人 Colm Tuite、Floating UI 作者 James Nelson 等。1.0.0 于 2025-12-11 发布（35 个组件），此后按月发 minor；2026-07 成为 shadcn/ui 新项目默认底座。原则是“无样式、正确性优先”：无 Provider、无主题系统、尽量少包一层。包名 `@base-ui/react`（旧名已废）。

**API 与状态模型**：部件直白（`Switch.Root/Thumb`、`Dialog.Root/Trigger/Portal/Backdrop/Viewport/Popup/Title/Description/Close`、`Field.Root/Control/Label/Description/Error`）。三种样式钩子：`className={(state)=>…}`、`style={(state)=>…}`、data 属性。命名刻意区别于 Radix：`data-open`/`data-closed`（不是 `data-state`）、`data-popup-open`（触发器）、`data-pressed`、`data-panel-open`、`data-selected`、`data-checked`/`data-unchecked`、`data-highlighted`、`data-side`/`data-align`、`data-starting-style`/`data-ending-style`（出入场首末帧）；Field 给 `data-valid/invalid`、`data-dirty/touched/filled`。Floating UI 提供 `--anchor-width`、`--available-height`、`--transform-origin`。

**合成机制**：`render` prop 取代 `asChild`：`render={<a href="/x" />}` 或 `render={(props, state) => <a {...props} />}`，把默认元素换成你的元素并合并 props/ref；自定义组件必须转发 ref 并展开 props；换成非 `<button>` 要 `nativeButton={false}` 保留语义。自写原语用 `useRender`，合并处理器用 `mergeProps`。

**可访问性**：FloatingFocusManager 默认模态——焦点困在 popup、外部 `inert`/aria-hidden、关闭归还触发元素；菜单/选择器有方向键、Home/End、typeahead、Enter、Esc、Tab 移出；Field 用 `aria-describedby` 连描述与错误；ToggleGroup 用 `aria-pressed`，Tabs 用 roving focus。

**样式与 token**：无样式无 token，只给状态与几何变量。**动画模型是关键贡献**：隐藏态写在 `[data-starting-style]` / `[data-ending-style]`，正常态写可见值，CSS transition 可被中途反向取消（开到一半就关不会跳）；keyframes 挂 `data-open`/`data-closed`。JS 动画库用 `keepMounted` + `AnimatePresence` + `render` 换 `motion.div`，或 `preventUnmountOnClose()` 配 `actionsRef.current.unmount()`。

**信息密度 / 工程代价**：无主张；组件树清晰、样板少于 Radix。代价：生态较新；1.x 仍在补功能与小破坏；`render` 对 ref 约束严格；从 Radix 迁移不是换标签，而是重写全部状态选择器（`data-state`、`asChild`、`AnimatePresence` 习惯静默失效）。

**反模式 / 审美**：把 Radix 习惯带进来写 `[data-state=open]`——不报错、永远不命中；自定义组件不转 ref；链接按钮忘 `nativeButton={false}`；写死 `transform-origin`；用布尔 `open` 硬做离场。审美：无视觉主张，属“正确性优先”的工程审美，经 shadcn 的 base-vega 主题才呈现为中性、紧凑、细边框的现代默认风。

> **采用结论｜部分采用（状态词汇、render 思想、过渡模型三项全收）**：(1) 布尔属性优先：`data-open`/`data-closed` 只给折叠，`data-selected`、`data-disabled` 用存在性属性，少用 `data-state` 字符串——与 React Aria/HeroUI 一致；(2) `render` 思想 → 生成器的“元素覆盖”，`md-command` 可落在 `<code>`/`<a>`/`<button>` 上不复制 CSS；(3) 过渡模型 → 终态写默认规则，入场只写 `[data-starting-style]`，出场只写 `[data-ending-style]`。

## 3. React Aria（Adobe）｜交互归一化与集合模型的教科书

**定位与哲学**：React Aria Components 1.0 发布于 2023-12-20，2026-12 已到 1.23.x（HeroUI v3 直接依赖）。Adobe 立场：“行为与无障碍难、样式简单，前者我们给，后者全归你。” 核心是**设备无关的交互归一化**：鼠标、触摸、键盘、读屏、RTL、30+ 语言环境行为一致；`@internationalized/*` 处理日期、数字、排序、复数。四层：React Stately（状态与集合模型）→ React Aria hooks（行为）→ React Aria Components（无样式组件）→ Spectrum（Adobe 成品设计系统）。

**API 与状态模型**：hooks（`useButton/useSelect/useComboBox/useListBox/useTable/useDialog/usePopover/useMenu/useFocusRing/useHover/usePress` 等）与组件（`Button`、`Select`、`ComboBox`、`ListBox`、`Popover`、`Dialog`、`Tabs`、`Table`、`GridList`、`Tree`、`Disclosure`、`Tooltip`、`Toast`、`DropZone`…）。状态用 Stately 的 `useListState/useTableState/useSelectState/useOverlayTriggerState/useToggleState`；集合用 `ListCollection/TreeCollection`；**选择是 Key 集合**：`selectionMode="single|multiple"`、`selectedKeys`（`Iterable<Key>` 或 `"all"`）、`onSelectionChange`、`disallowEmptySelection`。样式靠 `data-selected`、`data-hovered`、`data-pressed`、`data-focused`、`data-focus-visible`、`data-disabled`、`data-invalid`、`data-placeholder`、`data-open`、`data-entering`、`data-exiting`、`data-placement`，外加 `data-rac` 防与其他库撞属性。`className/style` 可传函数收到 `isHovered/isPressed/isSelected/isFocusVisible/isDisabled/isOpen`，`composeRenderProps` 合并默认类。

**可访问性**：五套原语必记——`usePress`（多输入统一为 press，处理指针捕获、文本选择、禁用）、`useHover`（按指针类型判定，避免触屏“粘滞 hover”）、`useFocusRing`（焦点环只给键盘）、`FocusScope`（自动聚焦、圈禁、归还）、`ariaHideOutside` + `usePreventScroll` + `useOverlay`（弹层语义、滚动锁、外部 aria-hidden）。虚拟列表用 `aria-activedescendant` 把 DOM 焦点留在容器；`useTypeSelect` 做 typeahead；`VisuallyHidden` 与 live region 播报；拖放有 `useDragAndDrop`。键盘模型逐组件对照 APG。

**样式、token 与动效**：无视觉、无 token；默认类名 `react-aria-Button`、`react-aria-ListBoxItem`，Tailwind 插件把 `data-selected/data-pressed/data-focus-visible` 映射成 `selected:`/`pressed:` 等短变体（v4 用 `@plugin`）。`data-entering/data-exiting` 写 CSS 过渡，`data-placement` 决定 `transform-origin`，`usePrefersReducedMotion` 读系统偏好。Spectrum 2 用 `--spectrum-*` 示范官方审美。

**信息密度 / 工程代价**：默认零密度；集合、表格、虚拟化扎实，最适合高密度数据界面。代价是五家里 API 面积最大：hooks 要自己接 id/ref/state/事件，学习曲线陡、文档浩繁、迭代快；只有 React；包体中等可摇树。

**反模式 / 审美**：用 `:hover`/`:focus` 代替 `data-hovered`/`data-focus-visible`（触屏粘滞、鼠标点击也亮环）；自写焦点陷阱不用 FocusScope/ariaHideOutside；虚拟列表仍要求 DOM 焦点；用 `onMouseDown` 绕过 `usePress`；直接覆盖 `className` 丢掉默认类；data 属性与 ARIA 属性混写（样式只写 data-*）。自身零审美；Spectrum 2 是“平静、信息优先、密集而不拥挤”的 Adobe 风。

> **采用结论｜部分采用（规范层全收，代码层不收）**：(1) 把布尔状态词表搬进生成器与控制台 CSS：`data-selected`、`data-pressed`、`data-disabled`、`data-focus-visible`、`data-open`——控制台 Segmented/Picker/命令面板已有 `aria-selected`，补同名 data 属性，样式只依赖一个维度；(2) 键盘模型按其规则验收（↑↓/Home/End/typeahead/`aria-activedescendant`/Esc 归还焦点）；(3) 选项组用“选择 = Key 集合”，不用布尔数组；(4) 卡片根加 `data-acumen` 命名空间属性防样式泄漏。

## 4. Ark UI（Zag.js）｜把有限状态机做成样式契约

**定位与哲学**：Chakra UI 团队维护的 headless 库，逻辑全部来自 **Zag.js 状态机**（`@zag-js/core` 的 `createMachine/connect`），同一套机器经适配器跑在 React、Vue、Solid、Svelte 上。v5.0 发布于 2025-03-06（用各框架原生响应式替换外部 store，1 万组件压力测试快 1.5–4 倍），2026 年 5.x 继续迭代，同年底已有 6.0.0-next 预发布。关键词是 **anatomy（解剖）**：先定义组件“有哪些部件”，部件用 `data-scope` + `data-part` 标识，状态用 `data-state`；任何节点无类名也可被 CSS 寻址。状态机负责的不只是开关，而是嵌套弹层、焦点、指针、键盘、拖拽这些边界。

**API 与状态模型**：复合组件（`Accordion.Root/Item/Trigger/Content`、`Dialog.Root/Trigger/Backdrop/Positioner/Content`…）；每部件支持 `asChild`（单子元素），`ids` 属性协调 SSR 与多实例 id。Props 成对：`open/defaultOpen/onOpenChange`、`value/defaultValue/onValueChange`、`disabled`、`readOnly`、`invalid`、`required`。属性：`data-scope="accordion"`、`data-part="item"`、`data-state="open|closed"`（或 `checked|unchecked`、`on|off`），正交的 `data-focus`、`data-focus-visible`、`data-hover`、`data-disabled`、`data-selected`、`data-invalid`、`data-highlighted`、`data-dragging`、`data-nested`、`data-has-nested`、`data-side`。CSS 变量：`--layer-index`（从共享基准偏移的层号）、`--z-index`、`--nested-layer-count`、`--drawer-swipe-progress`。v6.0.0-next 方向（2026-10 预发布）：`data-scope` + `data-part` 合并成单个 `data-popover-trigger` 式属性，`asChild` 改 `render`，`data-state="on"` 改 `data-pressed`，迁到 Zag v2。

**可访问性**：机器为每个部件产出 ARIA 属性与 id，焦点陷阱/归还、Esc 与外部点击、嵌套层栈都由机器处理；Tabs/Accordion/Menu 的方向键、Home/End、typeahead、`activationMode` 是标准配置；DatePicker 有完整日历网格语义与多历法；`--layer-index` 让嵌套模态 z-index 可预测。

**样式、token 与动效**：零样式，样式契约就是那三个属性——官方示例 `[data-scope='accordion'][data-part='item'][data-state='open']`。z-index 的“基准 + `--layer-index`”写法 `calc(1000 + var(--layer-index, 0))` 特别适合连弹层。`Presence` 负责离场后卸载；拖拽类把进度写进 CSS 变量（`--drawer-swipe-progress`）直接驱动位移与遮罩；`data-has-nested` 可做父层缩放。Chakra UI v3 是 Ark 之上的 token 层示范。

**信息密度 / 工程代价**：无样式无密度；40+ 组件，含 Tour、Splitter、Carousel、SignaturePad、TreeView、DatePicker 等 Radix/Base UI 没有的件。代价：`@zag-js/*` 包多、体积偏大；机器 API（`api.send/api.context`）学习成本高；`asChild` 同样单子元素；v6 预发布带来命名级破坏（scope/part 合并、asChild→render），现在跟进有迁移成本。

**反模式 / 审美**：用类名或 `!important` 覆盖内部部件而不用 `[data-scope][data-part]`；自己维护一份 `open` 与机器双写；`asChild` 传多个子节点；SSR 不传 `ids` 导致 id 冲突；z-index 写死 9999；“只有 data-state”而漏掉 `data-disabled`/`data-readonly`。审美是“系统工程师的审美”：显式、可枚举的有限状态。

> **采用结论｜部分采用**：(1) 用 `scope + part` 双属性作为卡片块的机器可读骨架——生成器给块输出 `data-scope="acumen"` + `data-part="badge|chip|seg|callout|command|table"`，与 `class="md-badge"` 并存（类名给人，scope/part 给工具与 E2E）；(2) 正交状态属性：`data-state` 只放双态，其余用存在性属性；(3) 把有限状态机当验收工具：为每个交互块列合法状态集合（如 option ∈ {selected, unselected, disabled}），Rust 用枚举穷举、CSS 每态一条规则；(4) 不采用 Zag 运行时与 `--layer-index`（卡片无浮层）。

## 5. HeroUI（原 NextUI）｜现代视觉取向的参考样本

**定位与哲学**：NextUI 2024 年更名 HeroUI；v2 用 Tailwind + React Aria hooks + Framer Motion 做出“开箱即好看”。**v3 是 2026-03 发布的彻底重写**（当前 3.2.9，2026-12-08）：React Aria Components 1.23 + Tailwind CSS v4 + CSS 变量 + OKLCH；`@heroui/styles`（纯 CSS，可脱离 React 用于任何 HTML）与 `@heroui/react`（行为）拆开，去掉样式导入即退化为 headless 库；无 Provider、无 JS 主题对象，主题就是一个 `data-theme` 属性。组件全部复合式（`Card.Header/Title/Description/Body/Footer`），同时保留 `<Button>提交</Button>` 的渐进披露写法；v2 与 v3 不共存。

**API 与状态模型**：变体（`variant`、`size`）由 tailwind-variants 4.1 生成；交互状态沿用 React Aria 的 data 属性（`data-pressed`、`data-selected`、`data-focus-visible` 等）；自定义覆盖用 BEM 类名（`.button`、`.button--primary`）放进 `@layer components`。主题：`<html class="dark" data-theme="dark">` 或 `[data-theme="ocean"]`；`data-vibrant-palette="true"` 把 soft 前景从淡调切到 92% 色。

**可访问性**：完全委托 React Aria Components；HeroUI 只补视觉层：2px offset 的 focus ring（v3.2.6 起仅键盘出现，v3.2.5 恢复原生 `:focus-visible` 环）、`--disabled-opacity: 0.5`、成对令牌保证对比度（v3.1.0 增可访问 soft 前景令牌）。

**样式与 token（最可直接借用的部分）**：命名规则一句话——**无后缀是底色，`-foreground` 是压在上面的字**。
- 语义色（OKLCH）：`--background: oklch(0.9702 0 0)`、`--foreground: oklch(0.2103 0.0059 285.89)`、`--surface: oklch(100% 0 0)`、`--accent: oklch(0.6204 0.195 253.83)`、`--danger: oklch(0.6532 0.2328 25.74)`，另有 muted/overlay/border/focus/link 等；派生一律 `color-mix()`：`--surface-hover`、`--accent-hover`、`--accent-soft`、`--accent-soft-foreground`、`--danger-soft`；3.2.9 新增半透明 `--fill`。
- 圆角：基数 `--radius`（默认 0.5rem）派生 xs 2px、sm 4px、md 6px、lg 8px、xl 12px、2xl 16px、3xl 24px、4xl 32px；`--field-radius: calc(var(--radius) * 1.5)`（12px）；3.0.4 起加 `min()` 上限。
- 边框与间距：`--border-width: 1px`、`--field-border-width: 0px`（字段默认无边框，靠阴影成环）、`--spacing: 0.25rem`、`--ring-offset-width: 2px`。
- 层深：`--surface-shadow: 0 0 0 1px rgba(0,0,0,0.04), 0 1px 2px 0 rgba(0,0,0,0.04)`；`--overlay-shadow: 0 4px 16px 0 rgba(24,24,27,0.08), 0 8px 24px 0 rgba(24,24,27,0.09)`；暗色 `--surface-shadow: 0 0 0 1px rgba(255,255,255,0.14), 0 1px 2px 0 rgba(0,0,0,0.4)`；3.2.9 起卡片/提示/字段再加 1px ring shadow。

**动效与过渡**：v3 删掉 Framer Motion，动画全进 CSS：入场 `[data-entering]` 用 `zoom-in-90 fade-in-0 duration-200`（缩放 0.9→1 + 淡入 200ms），按压 `transform: scale(0.97)`；tooltip 延迟 `--tooltip-delay: 1500ms`；骨架屏 `--skeleton-animation: shimmer|pulse|none`；Sheet 有吸附点与嵌套。减少动效同时响应 `prefers-reduced-motion: reduce` 与 `data-reduce-motion="true"`。最小触感就是“0.97 缩放 + 200ms + 起始 0.9 缩放”三组数，不是长弹簧。

**信息密度 / 工程代价**：默认舒适偏松（控件约 40px 高、卡片 12–16px 圆角），适合营销/设置/卡片流，不适合日志与表格。代价：绑定 Tailwind v4 与 React 19+；v2→v3 重写式迁移且砍掉 Navbar 等旧件；3.x 小版本仍在改 token 名；样式与行为拆包需自行对齐版本。

**反模式 / 审美**：v3 里继续用 Provider/JS 主题对象；用 Motion 思路写离场；既写 `border: 1px` 又用带 1px 环的 `--surface-shadow`（双线）；BEM 覆盖依赖 `!important`；深色沿用浅色 rgba 环；只换底色不换 `-foreground`。审美：**现代、干净、微触感**——略灰背景（0.97 明度）+ 纯白 surface、1px 发丝环 + 4%–9% 耳语阴影、单一强调色、8px 基数倍率圆角、`color-mix` 柔和浅底、200ms 级短动效；`data-vibrant-palette` 是可选高饱和档。

> **采用结论｜视觉层部分采用，代码层不采用**：(1) 表面用“1px 环 + 耳语阴影”一个 token 表达（见 7.8）；(2) soft 底用 `color-mix(in oklab, primary 8–12%, surface)` 派生，不新增色板；(3) 按压 `scale(.97)`、入场 `zoom 0.9→1 + fade / 200ms cubic-bezier(.22,1,.36,1)`；(4) 减少动效双开关；(5) `--ring-offset-width: 2px` 用于控制台 `:focus-visible`。不引 Tailwind v4、BEM 工具链与 HeroUI 本体。

## 6. 跨系统对比表

| 维度 | Radix UI | Base UI | React Aria | Ark UI | HeroUI v3 |
|---|---|---|---|---|---|
| 血统 / 现状（2026-12） | WorkOS；约 1.8.x，提交放缓，无 Combobox | MUI + Radix/Floating 元老；1.0 于 2025-12；shadcn 新项目默认 | Adobe；RAC 1.23.x；最完整的 a11y 交互层 | Chakra 团队 + Zag.js；5.x 稳定，6.0-next 预发布 | 原 NextUI；v3 2026-03 重写，3.2.9；RAC + Tailwind v4 |
| 形态 | 无样式原语 + Radix Themes | 无样式原语，无 Provider | Hooks + 无样式组件 + Spectrum | 无样式、多框架、状态机 | 完整视觉层组件库（可退化 headless） |
| 状态词汇 | `data-state="open/closed"`、`data-disabled`… | `data-open`/`data-closed`、`data-checked`、`data-starting-style` | `data-selected`/`data-pressed`/`data-focus-visible`/`data-entering` | `data-scope` + `data-part` + `data-state`，正交 `data-*` | 继承 RAC data-*；`data-theme`、`data-reduce-motion` |
| 合成机制 | `asChild`（Slot） | `render` prop / `useRender` | 组件 + `className` 函数 / `composeRenderProps` | `asChild`（v6 预告改 `render`） | 复合组件 + BEM 类 + variants |
| 焦点 / 键盘 | FocusScope / RovingFocusGroup / DismissableLayer | FloatingFocusManager + APG | usePress/useHover/useFocusRing/FocusScope/ariaHideOutside | 机器内置 + 层栈 `--layer-index` | 委托 RAC |
| 动效 | `Presence` + `forceMount` + CSS 变量 | `starting/ending-style`，transition 可中断 | `data-entering/exiting` + placement | `Presence` + CSS 变量进度 | 纯 CSS `zoom-in-90` 200ms、`scale(.97)` |
| 工程代价 | 低–中；维护放缓 | 中；迁移要重写选择器 | 高；API 面最大 | 高；包多 + v6 迁移 | 中–高；绑 Tailwind v4 / React 19 |
| 对 Acumen 结论 | 部分采用：data-state、合成思想 | 部分采用：状态词汇、render 思想、过渡模型 | 部分采用：状态词表、键盘模型、Key 集合 | 部分采用：scope/part 骨架、正交状态 | 部分采用：仅视觉数值 |

## 7. 对 Acumen 卡片的 10 条最关键启示

### 7.1 状态与变体只走 data-* 三轴，CSS 不再写“特判类”
GLES 卡已用 `data-variant`/`data-swatch`/`data-cols`，但资讯卡仍是 `.no.top`、`.rk.top`、`.st-confirmed/.st-live/.st-wait` 这类修饰类。统一为三根轴：`data-tone`（语义色 `ok|warn|err|info|accent|neutral`）、`data-variant`（形态 `accent|plain|key`、`inline|block`、`numbered|bullet`）、`data-state`（双态 `open|closed`、`on|off`）。Rust 侧用 `enum` 穷举，每个枚举值恰有一条 CSS 规则：
```css
.md-badge[data-tone="ok"]   { background: var(--md-sys-color-success-container); color: var(--md-sys-color-on-success-container); }
.md-badge[data-tone="warn"] { background: var(--md-sys-color-warning-container); color: var(--md-sys-color-on-warning-container); }
.md-badge[data-tone="off"]  { background: var(--md-sys-color-surface-container-high); color: var(--md-sys-color-on-surface-variant); }
```
收益：新增状态只加一行选择器；同轴值互斥、结果可预测；词汇与 React Aria/HeroUI 对齐。

### 7.2 选择型状态用布尔属性，不用 `-on` 类名
`[data-selected]`、`[data-pressed]`、`[data-disabled]` 存在即真，选择器不必比较字符串，也不会被 `selected="false"` 误命中。选项组（单选/多选/分段）规范：
```css
.md-option { display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 10px 12px;
  border-radius: var(--md-shape-m); border: 1px solid var(--md-sys-color-outline-variant); }
.md-option[data-selected] { border-color: var(--md-sys-color-primary);
  background: var(--md-sys-color-primary-container); color: var(--md-sys-color-on-primary-container); }
.md-option[data-selected]::after { content: "已选"; margin-left: auto; font-size: var(--md-type-label-medium-size); font-weight: 700; }
.md-option[data-disabled] { opacity: .5; }
```
`::after` 的“已选”文字与加粗描边是颜色外的第二、第三通道；44px 与活 HTML 触控下限一致。

### 7.3 标题层级：让 `<h1>–<h3>` 在截图里仍可“读出来”
静态图没有 accessibility tree，字号、字重、位置就是 heading level 的载体。固定一套并与令牌对齐：卡名 `<h1 class="md-title md-type-title-large">` 22px/1.38/800，全卡唯一；分区 `<h2 class="md-section-title">` 16px/1.35/800，前置 5×20px 主色竖条 `.bar`；条目 `<h3 class="lt">` 14px/1.45/700，与正文 14px/1.62/400 只靠字重与墨色深浅区分（正好两个通道）。生成器直接输出真标签（`h1,h2,h3,p{margin:0}` 由 m3e.css 清零），不用 `div.title`。约束：相邻两级至少差两个视觉通道（字号、字重、颜色、装饰条取其二）；一级标题上方留白大于下方（24px 对 12px），让“标题属于下文”在版面上成立。

### 7.4 列表与表格：把 ARIA 语义翻译成可见的“分条语法”
- 有序列表用 `<ol>`：序号绝对定位 `left:0; width:26px; text-align:right; font-weight:800; color:var(--md-sys-color-primary); font-variant-numeric:tabular-nums`，正文 `padding-left:34px`（现有 `.li/.n`），条距 `--md-space-3`（12px）；有序列表不叠行线。
- 无序列表用 `<ul>` + 6px 圆点（`left:4px; top:.62em`，现有 `.bullet`）；带行线的清单用 `.row`（`padding: var(--md-space-5) 0`，底线 `outline-variant`，`.row:last-child` 去线），不再加序号。两套“分条语法”不叠用。
- 表格必须是 `<table>` + `<thead><th scope="col">`：表头 12px/700/`on-surface-variant`、`surface-container-low` 底、`border-bottom: 2px solid outline-variant`；`td` 13px、`padding:10px 8px`、1px 底线、偶数行 `surface-container-low` 斑马；数值列 `text-align:right; font-variant-numeric:tabular-nums`；首名用 `data-rank="top"` 替代 `.rk.top`。外框保持 `.tbl-wrap`（1px + 16px 圆角 + `overflow:hidden`）。
- `<caption>` 进 DOM（读屏），`.tbl-note` 进版面（视觉），同一句话不写两遍。

### 7.5 按钮收敛为 5 个 variant；静态卡片用“命令块”代替按钮
活 HTML 的控制台 `.btn` 保留 5 个语义 variant：`primary`（`accent`/`accent-ink`）、`tonal`（`surface-2`/`ink`）、`outline`（`surface` + `line-2`）、`ghost`（透明）、`danger`（`err`/`surface`）；共享高度 40px（`pointer: coarse` 下 44px）、圆角 12px、过渡 90ms、按压缩放 `.97`（控制台现为 .965，统一取一）。静态卡片里唯一该出现的“可操作暗示”是可抄走的命令，`.md-command` 已正确：等宽 16px/1.7、12px 圆角、`primary-tint` 底、`primary-line` 1px 边、padding 12px 16px（行高≈48px ≥ 44px）。若版式必须示意按钮，加 `data-static`：`pointer-events:none; :active{transform:none}`。截图卡不做 hover-only 信息——悬停才出现的内容在 PNG 里等于不存在。

### 7.6 徽章 / 芯片 / 标签三分，形状、文案、颜色三通道冗余
`.md-badge` = 状态（full 圆角 + 6px 点 + 自解释文案“已启用/已停用/待重启”）；`.md-chip` = 分类/元信息（8px 圆角、无点、`primary-container`）；`.md-chip-plain`/`.md-chip-key` = 中性/等宽键名。禁止只靠颜色：`.md-badge-off i` 空心圈（已有），on 实心；文案不得只写“正常/异常”而看不出对象与结论。色值只许来自成对语义令牌（`*-container` 配 `on-*-container`；无容器色的成功态用 `color-mix(in oklab, var(--ok) 12%, var(--md-sys-color-surface))` 底 + `var(--ok)` 字），不许 `#fff` 硬编码。标签 `white-space: nowrap`，在 `.ey` 行内用 `gap: var(--md-space-1) 10px`，放不下 `flex-wrap`，不做省略号。

### 7.7 折叠与提示：静态图只画终态，交互交给 details 与可关闭浮层
折叠块用原生 `<details class="md-fold">`（键盘、读屏、找词高亮免费）：`summary::before{content:"▸"; transition: transform 150ms}`，`[open]` 旋转 90°；内容高度动画用 `grid-template-rows: 0fr → 1fr`，不写死像素、不靠 JS 测高。截图时只输出 `open`（展开即全信息）或 `closed` 且标题行带“展开”提示字，绝不出现“点击展开”的空白态。提示分三级：(a) 静态卡片用可见的 `.md-callout`，`data-kind="note|empty|warn"`（3px 左条 + 7% 主色淡底 + 切角；空态虚线框），信息不藏；(b) 行内注释 `.md-note`（12px `on-surface-variant`）；(c) 真正的 tooltip 只给活 HTML，遵守 WCAG 1.4.13：可悬停、可聚焦、Esc 可关、不自动消失、`max-width: 240px`、延迟 500–1500ms（HeroUI `--tooltip-delay: 1500ms`）、`data-state="delayed-open|instant-open|closed"`。tooltip 永不承载唯一关键信息。

### 7.8 表面与层深：借 HeroUI 的“1px 环 + 耳语阴影”，border 与 ring 不叠加
```css
:root {
  --md-elevation-1: 0 0 0 1px rgba(0, 0, 0, .04), 0 1px 2px rgba(0, 0, 0, .04);
  --md-elevation-2: 0 4px 16px rgba(24, 24, 27, .08), 0 8px 24px rgba(24, 24, 27, .09);
}
.dark {
  --md-elevation-1: 0 0 0 1px rgba(255, 255, 255, .14), 0 1px 2px rgba(0, 0, 0, .4);
  --md-elevation-2: 0 0 0 1px rgba(255, 255, 255, .10), 0 8px 24px rgba(0, 0, 0, .5);
}
```
规则：`.md-card` 落在 `surface-dim` 上已有 `outline-variant` 边界与明度差，**保持 border、不叠 ring**；卡片内部“抬起的块”（`.md-tile`、`.md-lead`、图框）用 `box-shadow: var(--md-elevation-1); border: 0`；控制台浮层用 `--md-elevation-2`。圆角维持 M3 同心阶梯（卡 28 / 面板 16 / 控件 12 / 芯片 8 / 徽章 full），不混入 HeroUI 的 0.5rem 倍率；暗色必须单独给 elevation token。

### 7.9 生成器结构：语义类名 + 可组合 block + 枚举变体，版式文件零覆盖
类名语法固定 `md-{block}` / `md-{block}-{part}`（如 `md-readings`/`md-reading-value`），状态与变体不进类名。Rust 侧把基元收进 `cards::ui`（一个 block 一个纯函数，返回 `String`）：`badge(tone, text)`、`chip(variant, text)`、`callout(kind, body)`、`command(text)`、`table(cols, rows)`、`seg(items)`；版式文件只做“选块 + 填数据”，禁止 `.md-*` 覆盖规则与 `style=""`。组合优先于参数：`seg` 的每项里可放 `badge`/`chip`，而不是给 `seg` 加 `with_badge` 参数。验收线：新增一张卡片时 `tokens.css`（764 行）与 `m3e.css`（608 行）零增长，只有版式 CSS（news.css 93 行 / help.css 142 行这一档）可增；`data-*` 枚举值缺 CSS 规则视为 bug。可并行输出 Ark 式骨架 `data-scope="acumen" data-part="badge"`。

### 7.10 动效与截图确定性：终态即默认，入场才写 starting-style，截图时全局归零
```css
.md-fold { transition: opacity 200ms cubic-bezier(.22,1,.36,1), transform 200ms cubic-bezier(.22,1,.36,1); }
.md-fold[data-starting-style] { opacity: 0; transform: translateY(4px) scale(.97); }
@media (prefers-reduced-motion: reduce) { *, *::before, *::after { animation: none !important; transition: none !important; } }
```
(1) 不写 `animation-fill-mode: both`——12.4.2 曾因入场动画结束帧把 `transform` 覆盖为 `none`，导致 `.dialog` 偏离中心；(2) 卡片 HTML 在 `<html>` 打 `data-shot`，截图侧注入 `animation:none!important; transition:none!important`（或 `screenshot_html_full` 前 `await document.fonts.ready` + 两帧 rAF），PNG 永远取终态；(3) 减少动效双开关：`prefers-reduced-motion` 之外加 `data-reduce-motion="true"`；(4) 活 HTML 按压缩放 `scale(.97)` 90ms、focus 只给 `:focus-visible`（2px 环 + 2px offset）、触控 ≥44px；(5) 尺寸只用 `--md-space-*`/`--md-shape-*`（4px 网格），1× 与 2× 截图才一致。

## 8. 来源

- <https://base-ui.com/react/handbook/styling> · <https://base-ui.com/react/handbook/animation> · <https://base-ui.com/react/overview/releases/v1-0-0>
- <https://react-aria.adobe.com/styling> · <https://ark-ui.com/llms-react.txt> · <https://github.com/chakra-ui/ark/releases/tag/%40ark-ui%2Freact%405.0.0>
- <https://heroui.com/en/docs/react/releases/v3-0-0> · <https://heroui.com/en/docs/react/getting-started/theming> · <https://www.infoq.com/news/2026/07/heroui-v3-rewrite/>
- <https://www.radix-ui.com/primitives> · <https://adroit.io/field-notes/headless-ui-component-libraries-2026> · <https://www.shadcnblocks.com/blog/introducing-base-ui-and-component-styles>
- 本仓库：`crates/plugins/*/res/cards/*.css`、`src/card.rs`、`res/console-src/styles/*.css`、`docs/design-12.0.0.md`
