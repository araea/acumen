# 知微 6.6.0 设计说明：WebUI 四项修复与配置工作台精修

## 0. 问题 → 根因 → 方案

### 0.1 顶部搜索面板下方大片空白
**现象**：点击顶栏搜索按钮后，命令面板下方出现一大片只有背景色的空白区域。
**根因**：`shadcn.css` 中移动端底部抽屉规则设置了 `top: auto; bottom: 8px`，但随后 `@media (max-width:779.98px)` 里的 `top: 8dvh` 优先级相同且加载更晚，覆盖回 `top: 8dvh`。fixed 元素同时拥有 `top` 与 `bottom` 且高度 auto 时被拉满视口，列表（`max-height: 420px`）下方剩余空间全部成为空白。
**方案对比**：
- A 固定面板高度：仍会在少结果时留下空白，否决。
- B 给 `top/bottom` 加 `!important` 互相打架：脆弱，否决。
- C（采用）移动端明确 `top: auto`，删除后置覆盖，面板 `height: auto` 并让列表 `flex: 0 1 auto; max-height: min(52dvh, 420px)` 随内容收缩、超出时内部滚动；桌面保留底栏、移动端隐藏底栏并贴合安全区。实测 390px 下高度 692→472px，列表底部与面板底部间隙 1px。

### 0.2 外观与主题顶部冗余介绍
删除「以 shadcn/ui 的语义令牌为底座…」整段说明，页面直接从标题进入实时预览与设置；同步清理首页快捷卡、设置入口与命令面板里的实现名词，改为用户视角的「配色 · 字号 · 阅读」。顺带修复外观页明暗分段的图标标识（`i-light_mode` / `i-dark_mode` 不存在导致空白，改为既有 `i-sun` / `i-moon`）。

### 0.3 首页在岗卡片右侧 Logo 大小与位置
**现象**：Hero 右侧 `.hero-art` 内嵌芯片在 78–164px 容器中仅约 25–52px，雷达环与主体比例失衡，视觉上像贴边的小图标。
**方案对比**：
- A 放大艺术图并重新构图：在 390px 窄屏仍需挤占标题宽度，收益有限。
- B 保留徽标做角落装饰：与 6.5 现状本质相同，仍显零碎。
- C（采用）直接移除 `.hero-art` 与 `heroArt()`，Hero 改为单列全宽排版：文案、操作与三列指标占满卡片，仅保留 Zinc 950 底色、翡翠径向光与点阵纹理作为稳定视觉锚点。390px 高度 257→239px；桌面指标行恢复全宽（原被旧 `max-width:560px` 截断）。

### 0.4 插件配置页排版低效与吸顶重叠
**现象**：插件配置弹层中「快速跳到」locator 与搜索工具栏同时 sticky，`top:45/47px` 与 locator 高度 53–57px 冲突，滚动时重叠约 12px；同时移动端每项字段 label 行被隐藏的「重置」按钮 44px 高度撑开，嵌套对象字段全部单列平铺，长弹层 28 个插件逐一打开都显得冗长。
**方案对比**：
- A 两行 sticky 用 JS 动态计算偏移：需要 ResizeObserver 且字号缩放/换行仍可能错位，否决。
- B 取消所有吸顶：搜索框随页面滚走，长配置查找不便，否决。
- C（采用）**单吸顶**：`cfg-nav` 回归普通流（不再 sticky），仅配置工具栏 sticky 到弹层滚动区顶部，全宽遮罩底带背景/模糊/底边线；分组跳转偏移按工具栏实测高度计算。彻底消除重叠，同时桌面左分区索引在工具栏下方 sticky，移动端「分区」展开。
**信息密度改造**：
- 插件头部压缩：去掉与固定 sheet 标题重复的插件名，保留分类/版本/锁版/更新 chip 与 2 行截断简介；功能开关单行 38px，说明单行省略；单功能插件隐藏重复的 feature 统计行。
- 字段：桌面控件 34px、正文 12.5px、label 12.5px、`p-field` 留白收紧；移除重复「保存即生效」tag（仅保留真正需要的「重启后生效」）；隐藏态重置按钮 `display:none`，移动端重置/移除/变量/模板控件 32px，主输入与主按钮仍 44px。
- 嵌套对象/表字段：`p-subbox` 桌面双列网格、宽字段整行；嵌套对象字段的宽窄分类复用 `proFieldIsWide`；模板变量 chips 改为单行横向滚动；分段控件单行横向滚动；修复 `proSubSchema` 末尾把已显式声明 `enum` 的 `warn.mode` 覆盖回字符串的 bug，恢复中文分段选择并去掉误挂的模板变量/预览。
- 「全部插件配置」索引：卡片改为紧凑双列（≥900px），去掉重复的功能 id chip 与大留白，卡片高度从约 180px 降到桌面 67px / 移动 117px；标题、分类、项数、状态与操作一屏可览。
**实测**：潜水清理配置滚动高度桌面 6108→4683px（-23.3%）、移动 7612→5957px（-21.7%）；OAI 配置移动 33 项 4132px；配置滚动时工具栏固定于弹层滚动区顶部（误差 ≤2px）、`elementFromPoint` 命中工具栏内部，与 locator 重叠 0px。

## 1. 规范、可访问性与兼容

- 设计系统仍以 shadcn/ui new-york 语义令牌为唯一层，延续 12/8/16px 圆角、Zinc 中性表面与单一翡翠信号色；本轮仅追加配置工作台与索引的最终层，不引入框架或外部资源。
- 触控：移动端主按钮、输入、分段、导航仍 ≥44px；仅行内次要操作（重置/移除/变量 chip）降为 32px 以换取长配置可读性。
- 无障碍：对比度实测 46 状态 0 违规；`prefers-reduced-motion` 保留；搜索框焦点环、`aria-pressed`、`aria-expanded`、键盘跳转与焦点保持不变。
- 工程：`res/console-src/` 仍为唯一源，`node scripts/build_console.mjs` 产出压缩资源；`index.html`、`sw.js`、`app.js` 的 Service Worker 版本统一升到 `6.6.0`，缓存名 `acumen-console-6.6.0`。

## 2. 验收与证据

| 项目 | 结果 |
| --- | --- |
| `scripts/ui_shadcn_e2e.mjs`（生产 6.6.0） | **27/27**（新增 palette 无空白、无 hero-art 全宽、外观无冗余副标题、配置索引紧凑、配置吸顶不重叠） |
| `scripts/ui_contrast_v6.mjs`（真实 Chromium） | **46 状态 / 0 违规** |
| `scripts/ui_prod_check.mjs`（生产只读） | **30/30** |
| `tests/console.py` | **111/111** |
| `tests/console_pro.py` | **86/86** |
| `cargo test --locked --offline -p acumen-host` | **21 passed / 0 failed / 6 ignored** |
| `scripts/make-icons.py --check` / `make-console-tokens.py --check` | 通过 |
| 性能采样 | 生产首页就绪 **146ms**、主题切换 **34ms**、切页含等待 **430ms**；`console.css.gz` 64,752 B、`app.js.gz` 151,813 B、`theme.js` 12,789 B 懒加载 |

证据：`docs/shadcn-e2e-6.6.0.json`、`docs/contrast-6.6.0.json`、`docs/console-results.json`、`docs/prod-ui-results-6.6.0.json`、`docs/screenshots/v660/`。
