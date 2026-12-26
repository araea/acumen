# 知微 6.5.0 设计说明：shadcn/ui 控制台与 GLES 推送台

## 0. 需求与结论

用户要求停止使用 Material 3 Expressive，改以 **shadcn/ui** 为核心设计系统，把 WebUI 的协调性、观感与性能做到极致，并允许重构、删除历史包袱。本轮将主控制台与 GLES 推送台统一到 shadcn/ui `new-york` 语义令牌与 Radix 行为契约，保留全部既有功能与 API。

## 1. 参考与方案对比

- 官方规范：shadcn/ui Theming（背景/前景成对语义变量、OKLCH、radius 标度）、Tailwind v4 `@theme inline` 映射、new-york 风格与 neutral/zinc 基底；Radix 的 `aria-*` / `data-state` 状态选择器；Lucide 线性图标语法。另参考 Apple HIG 的触控尺寸/减少动效/透明度策略与 WCAG 2.2 AA。
- 方案 A（保留 M3E 纸感，仅换色）：被否决，动态纸色与 M3 圆润 tonal 控件仍带有明显 M3E 特征，历史 15 层 CSS 互相覆盖，性能与一致性都差。
- 方案 B（shadcn/ui Neutral Zinc + 单一翡翠信号色）：采用。中性表面承担信息密度，唯一高饱和色只给在线、选中指示、焦点与主要强调；深色不是反色而是 Zinc 950/900/800 三级。
- 方案 C（玻璃拟态/新粗野主义）：被否决，与高频复用的控制台场景不符，且对比度与 GPU 成本不可控。

## 2. 设计系统

- 语义令牌：`--background/--foreground`、`--card`、`--popover`、`--primary`、`--secondary`、`--muted`、`--accent`、`--destructive`、`--border`、`--input`、`--ring`、`--signal`、`--sidebar`、`--radius*`。token 值由 `theme.js` v5 OKLCH 引擎生成，shadcn 令牌用 `light-dark()`/引用映射到既有主题变量，自定义主题继续即时生效。
- 基底色板：Neutral（zinc）、Stone（暖石）、Slate（冷板岩）；强调风格：鲜明/平衡/克制；强调色：玄墨、翡翠、湛蓝、鸢尾、绯红；明暗跟随系统/浅/深；字号三档与增强对比度；行距/版心保留。旧版默认 `#4b5563` 与靛青默认平滑迁移到新默认 `#18181b`。
- 圆角与阴影：卡片 12px、控件 8px、浮层 16px（变量 `--radius: .75rem` 推导 sm/md/lg/xl）；阴影仅用于浮层与 hover，不使用大面积渐变/发光。
- 组件映射：Card（12px 描边 + 透明纸面）、Button（default/primary、outline、ghost、destructive，移动端 44px 触控）、Input/Select/Textarea（8px 描边 + 2px ring）、Tabs/Segmented（muted 轨道 + card 滑块）、Badge/Chip（6px 小圆角、语义色）、Switch（38×22）、Dialog/Sheet/Command（Radix 数据属性语义，焦点环、遮罩、Esc）、Sidebar（桌面 216px / 窄屏 64px 图标轨，active 使用 muted 底 + 翡翠左边线）、移动 Dock（纯图标 58px 浮层，primary 胶囊指示器，横滑跟手）。
- 图标与 Logo：放弃卡通机器人头像，改为 Zinc 梯形底板 + 双叶新芽（白/翡翠）几何标；16px 使用像素简化版，maskable/monochrome 保留安全区。首页 Hero 改用同心雷达环 + 新芽芯片的艺术图，深色 Hero 成为两种主题下稳定的视觉锚点。
- 密度与排版：正文 14px，页题 1.25–1.5rem，标题字重 650，数字使用 tabular-nums；列表行 54–58px，卡片内边距 12–14px；Feature 图标底板统一中性色，只有 AI 类别使用翡翠信号色。
- 无障碍：`:focus-visible` 2px 翡翠环 + 4px 光晕；移动端全部可见按钮 ≥44px；`prefers-reduced-motion` 时动画/过渡 1ms 且不复制离场层；`prefers-contrast` 描边加粗；WCAG 2.2 AA 实测 46 状态 0 违规。

## 3. 工程与性能

- 前端源仍在 `res/console-src/`，构建脚本 `scripts/build_console.mjs`。删除已不再加载的 5 层历史覆盖 CSS：`dock.css`、`expressive.css`、`polish.css`、`redesign.css`、`refine.css`（约 85 KB 源码），最终合并顺序为 `tokens / app / pro / workspace / library / editor / ui / logs / studio / shadcn`。
- `shadcn.css` 作为最终设计层（约 88 KB 源、压缩后 gzip 约 12 KB），包含语义令牌别名、基础样式、外壳、首页、功能库、设置、外观、日志、回执/任务、弹层/命令面板与响应式规则；旧页面结构类保留，无 React/Tailwind 运行时依赖，零外部字体与网络请求。
- `res/console/console.css` 最终 gzip **62,338 B**（旧 6.4 约 62 KB，但新增完整设计系统并删除 5 层历史文件）；JS 压缩后 app.js 约 152 KB gzip、theme.js 仅外观页懒加载（12.8 KB）。首页 `homeReadyMs` 133–191ms，切页 368–459ms（含动画等待），主题切换 41–65ms。
- PWA：Service Worker 与所有 `?v=6.5.0` 版本号同步，缓存版本 `acumen-console-6.5.0`；manifest 主题色更新为 `#fafafa` / `#09090b`，旧 App 图标和 shortcut 同步重生成。
- GLES 插件 2.4.1：`crates/plugins/gles/res/gles.html` 切换同一套 shadcn 令牌（Zinc 浅/深、翡翠信号、无衬线标题、8–16px 圆角、紧凑控件），并修正浅色弱化文字对比度 `#666a6f`。

## 4. 方案落地与验收

| 项目 | 结果 |
| --- | --- |
| 控制台体验回归 `scripts/ui_shadcn_e2e.mjs` | **23/23**（首页首屏/Hero 对比度/Dock 胶囊/三基底与强调色/持久化/响应式 3×2×9/桌面布局/减动效/设置工具/帮助） |
| 旧全量 UI 审计 `scripts/ui_audit.mjs` | **通过**（新 shadcn 令牌预期） |
| WCAG 对比度 `scripts/ui_contrast_v6.mjs` | **46 状态 / 0 违规**（13 页 × 明暗 + 筛选/设置/命令面板/插件sheet/GLES 面板与选择器） |
| 控制台隔离端到端 `tests/console.py` | **111 项通过**（含 ui_audit、稳定性、回执弹层、图库、OAI 房间、插件生命周期） |
| GLES 隔离端到端 `tests/gles.py` | **148/148** |
| Rust workspace | `cargo test --offline --locked --workspace`：**213 passed / 0 failed / 11 ignored** |
| 图标与令牌一致性 | `scripts/make-icons.py --check` 16 项通过；`scripts/make-console-tokens.py --check` 通过 |
| 生产只读巡检 | `ui_prod_check.mjs` + 本地生产 6.5.0 验证（见 `docs/production-6.5.0.json`） |

证据：`docs/shadcn-e2e-6.5.0.json`、`docs/contrast-6.5.0.json`、`docs/screenshots/v650/`、`docs/console-results.json`、`docs/gles-results.json`。
