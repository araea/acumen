# 知微 9.0.0 设计记录：WebUI 五项修复、配置导航与「明眸微芽」品牌

## 1. 问题与第一性原理

1. **OAI 专页点击无反应**：插件配置弹层里点「打开 AI 供应商专页」，旧实现 `hideSheet(true)` 触发异步 `history.back()`，`popstate` 再用 `proApplyUrlState()` 把页面切回进入弹层前的页签；随后 `enterTab('oai')` 又被覆盖。修复为：从弹层直达页签时先静默关闭弹层（不产生历史回退），`enterTab(..., { replaceHistory: true })` 用 `replaceState` 写入目标页签；同时所有「打开弹层时切换页签」统一 `replace` 当前历史条目，返回键不再回到旧弹层。
2. **配置项多、找位置与回顶费劲**：配置弹层最终层的第三轮工具条不再只是搜索，而是「定位系统」：移动端吸顶两行（搜索/只看已修改 + 横向分区定位条/顶部按钮/进度线），桌面保留 sticky 左侧分区索引并增加顶部按钮；滚到 260px 后在保存栏上方出现 44px 的浮动「顶部」。滚动跟踪用**缓存分区偏移 + rAF + 仅变化时写 DOM**，不在每帧 `getBoundingClientRect`。
3. **B 站 Cookie 重复配置**：点歌与视频解析各自保存 B 站 Cookie，控制台密钥脱敏后用户无法手工复制。在 `ConfigField` 增加声明式 `sync_from`（`video_parse.cookie`），宿主新增 `POST /api/plugins/{id}/config/sync-field`，只在密钥字段之间服务端读取真实值并直接保存，响应/日志/审计不回显密钥；控制台字段旁显示来源状态、一键「从视频解析同步」与来源未配置时的「去配置视频解析」引导。
4. **运行状态成功图标偏上**：`.recovery-alert-head` 默认 `align-items:flex-start`，两行文案时 28px 绿圈压在标题行。改为成功态 `align-items:center`，实测图标中心与文案块中心偏差 0.008px。
5. **Logo 与设计系统调性不一致**：WebUI 6.5 起是 shadcn/ui Zinc 中性表面 + 单一翡翠信号色，6.9 的紫靛气泡 Logo 是另一套色相与材质。经 3 套方案实测比较，采用 Zinc + 翡翠的「明眸微芽」（眼睛 = 见微/洞察，翡翠种子 + 嫩芽 = 生长），并把主体缩到 59% / maskable 51%（旧 68% / 57%），同时同步 OAI 卡片、16px 像素 favicon、favicon/PWA manifest 与 OAI 卡片配色。

## 2. 参考与设计系统取舍

| 参考 | 借鉴要点 | 本版落地 |
| --- | --- | --- |
| shadcn/ui v4 / new-york（OKLCH、统一 Radix、semantic tokens） | 单一中性基底 + 单一强调色；组件靠语义令牌而非堆叠主题；按钮默认光标与可访问焦点环 | 保留 `shadcn.css` 语义令牌底座；所有新控件只用 `--card/--border/--muted/--primary/--signal/--ring`；Logo 改为 Zinc + 翡翠；不引入 React/Tailwind 运行时（离线 PWA 体积/性能优先） |
| Material 3 Expressive（2025，motion physics / 形状 / 状态） | 按下有反馈、状态是第一公民、形状与动效服务内容；减少动效直切 | 配置定位条选中胶囊、进度线、回顶按钮淡入缩放、44px 触控目标；`prefers-reduced-motion` 直切；滑动手势沿用既有弹性曲线 |
| HeroUI v3（2026，composed parts / 可访问性 / CSS 动画） | 组合优于配置、样式与行为分离、键盘/触摸可达性、动效只用 CSS/WAAPI | 不迁移到 HeroUI（需 React + Tailwind runtime）；吸收「交互部件显式可组合、焦点/ARIA/44px、动效合成器友好」原则，继续原生 HTML/CSS/JS |
| Lucide Accessibility | 图标按钮最小 44×44 热区，图标本身不必 44px；语义标签/aria-hidden | 移动端定位条/顶部/回顶全部 44px，图标 13–15px；`aria-current` / `aria-label` / `role=navigation` |

**为什么保留 shadcn/ui v4 而不切换整套设计系统**：当前控制台已在 6.5 完成 shadcn token 化并通过 46 状态对比度与生产巡检；HeroUI v3 组件层强绑定 React/Tailwind，M3E 彩色 tonal 体系与现有中性控制台冲突。问题根因是 Logo 与 OAI 卡片色彩脱离设计系统，而非令牌底座；本版修正品牌资产并把 M3E 的表达性限定在动效与状态反馈。

## 3. Logo：三套方案实测对比

在 64×64 网格、同一 shadcn Zinc 底板下用 `rsvg-convert` 真实渲染 16/32/40/64/128/192/512 与 maskable 圆形安全区（样张 `docs/screenshots/v900/logo-options.png`）：

| 方案 | 概念 | 16px | 视觉占比 | 结论 |
| --- | --- | --- | --- | --- |
| **A · Acumen Aperture** | 几何 A + 翡翠种子 | A 与绿点清晰，但过于朴素、偏字母标 | 主体宽 43.2% / 高 52% | 与设计系统一致，但辨识度与「知微」语义弱 |
| **B · 明眸微芽（选中）** | 单线条眼睛 + 翡翠种子瞳孔 + 嫩芽；见微与生长双关 | 16px 像素网格：暗底 + 乳白眼形 + 翡翠瞳 + 嫩芽像素，仍可读 | 含描边 59.1%（旧气泡 68.1%）；maskable 0.86 → 50.8%（旧 57.2%） | Zinc/翡翠 2 色完全融入设计系统；轮廓独特、比旧 Logo 留白更多；16px/512px 都成立 |
| C · 单色气泡嫩芽 | 保留 6.9 气泡/双瞳/嫩芽，只换 Zinc + 翡翠色 | 圆润但乳白面积大（13% 更多像素），更像通用聊天软件 | 宽 54.7% / 高 64.3% | 品牌连续但形态与旧版过于接近，仍偏「聊天气泡」而非知微 |

**最终几何（64 网格）**：底板 `rx=15`，Zinc 渐变 `#27272A → #18181B → #09090B`，右上翡翠径向光 22% + 14% 内描边；眼睛外框单线条 `#FAFAFA` 4.2 圆角连接；瞳孔 `r=6.2` 翡翠渐变 `#10B981 → #6EE7B7`；嫩芽叶片同色；`any` 缩放 1.0、`apple` 0.94、`maskable/monochrome` 0.86。对比度：乳白 `#FAFAFA` 对底板 `#18181B` **16.97:1**，翡翠 `#34D399` **9.22:1**，`#10B981` **6.98:1**。16px favicon 独立 16 单位像素网格（`M2.55 8` 眼形、`r=2.15` 种子、嫩芽），不再由 512 缩糊。

**同步落地**：`scripts/make-icons.py` 一次生成 16 项资产（svg/16/32/192/512/maskable/monochrome/apple-touch/3 shortcuts/manifest/index 内联 `#i-logo`），manifest 与所有图标 URL 内容哈希、`<link rel="manifest">` 带内容哈希；`icon.svg` 与内联符号同源（`M15.2 34.2` 眼形 + `M34.2 21` 嫩芽）；`mask-icon` 颜色改 `#18181b`。OAI 卡片 `crates/plugins/oai/src/card.rs` 使用同一几何，卡片 CSS 同步 Zinc + 翡翠色板（oai 2.2.0）。

## 4. 配置定位与回到顶部：三套方案对比

| 方案 | 交互 | 问题/优点 | 结论 |
| --- | --- | --- | --- |
| A · 仅浮动回顶按钮 | 滚到下方才出现 | 能回顶，但长配置仍需手动滚找分区 | 不够高效 |
| B · 吸顶工具栏 + 临时分区抽屉 | 点「分区」展开 chip | 需要多点一次且抽屉遮挡内容 | 操作路径长 |
| **C · 吸顶定位系统（选中）** | 移动端：第二行常驻横向定位条（含顶部/分区/计数/脏点）+ 2px 进度线；桌面：左侧 sticky 分区索引 + 顶部按钮；全局：滚 260px 出现 44px 浮动「顶部」 | 零额外点击直达分区；滚动自动高亮并横向居中当前 chip；脏点与「只看已修改」联动；不遮挡内容（工具栏 pinned ±0px） | 移动/桌面分别利用横向与纵向空间；所有目标 ≥44px |

实现要点：`proMeasureCfgNav()` 只在渲染/筛选/展开 details/resize 时缓存每个可见 `.cfg-group` 的偏移与工具栏高度；滚动事件仅置 rAF 标记，`proUpdateCfgNav()` 用二分/顺序扫描选中当前分区，只在 active 改变时写 `active/aria-current`，进度线用 `transform: scaleX()`；`proCfgJump()` 先展开父 `<details>` 再按工具栏实测高度偏移滚动；回顶按钮在隐藏态用 `[hidden]` 彻底移出焦点陷阱。实测 390px OAI 配置：筛选输入中位 **0.9 ms**、分区跳转中位 **2.0 ms**、回顶 handler **1.2–2.4 ms**（约 32 帧平滑完成）；2000 段压力基准见性能节。

## 5. 数据与体验一致性

- **运行状态**：成功/信息/失败横幅的圆形图标垂直居中（`align-items:center`），语义色令牌不变。
- **配置密钥**：`song` 的 B 站/网易云 Cookie 与接口密钥改为 `secret` 密码框，编辑时只显示是否已保存，不回显占位符明文；`sync_from` 使用服务端真实值同步并直接保存，响应/审计不含密钥；重复同步返回幂等提示。
- **导航历史**：`go-oai` / `go-ambient`／弹层中点其他页签改为 `replaceState`，返回键语义符合直觉；普通关闭按钮仍保留原 `history.back()` 行为。
- **性能与缓存**：Service Worker 升 `acumen-console-9.0.0`，外壳资源查询串统一 `?v=9.0.0`，修复 7.0 后 SW 版本/查询串未更新可能导致的旧 CSS 缓存；移除未使用的 `sprout.svg` 与 `.home-lead` 死样式；`make-icons.py --check 16/16`、`make-console-tokens.py --check` 通过。

## 6. 性能实测

- **长配置滚动定位（2000 段压力基准，3 轮中位）**：常规每帧 `getBoundingClientRect` 全量扫描 + 全部链接类名写入 **8.669 ms/帧**；缓存偏移 + 二分 + 仅变化写 DOM **0.060 ms/帧** → **144.5×**（`docs/performance/console-9.0.0.json`，复现 `node scripts/bench_config_nav.mjs <console-url>`）。
- **真实控制台 OAI 配置**：10 个可见分组 / 7 个定位 chip；筛选中位 0.9 ms、跳转 2.0 ms、回顶 handler 1.2–2.4 ms；工具栏吸顶偏差 0px。
- **PWA/资源**：`console.css` raw 443,546 B / gzip ~69.x KB、`app.js` gzip ~155.x KB；移除死资产后 console bundle 更精简；图标主体占比下降 9 个百分点以上，maskable 安全区更充足。

## 7. 验收

- 新增 `scripts/ui_v9_e2e.mjs` **19/19**：OAI 两路径直达、配置定位/滚动高亮/进度/跳转/回顶（移动+桌面）、点歌 Cookie 同步/幂等/缺源引导、恢复页绿色图标居中、Logo Zinc/翡翠与 PWA 一致性/更小主体/16px 像素 favicon。
- 新增 `tests/cookie_sync.py` **16/16**：源为空 409 中文、同步写真实值不回显、状态脱敏、幂等、覆盖旧值保留其他字段、审计无密钥、非同步字段/未认证/未知字段/清空源拒绝。
- 回归：`scripts/ui_shadcn_e2e.mjs` 27/27、`scripts/ui_usability_67_e2e.mjs` 23/23、`scripts/ui_v69_e2e.mjs` 26/26、`scripts/ui_brand_home_e2e.mjs` 19/19、`scripts/ui_audit.mjs` 42/42、`tests/console_pro.py` 86/86、`tests/console.py`、`tests/config_truth.py` 17/17、`tests/update_assets.py` 22/22、`cargo test --locked --offline --workspace`（见 PROGRESS/RELEASE）。
