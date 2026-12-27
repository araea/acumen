# 知微 10.1.0 设计记录：旧版 WebView 修复、表达性设计层与双叶「明眸微芽」Logo

## 1. 第一性原理：截图里的透明弹层从哪里来

用户截图中的控制台弹层像蒙了一层半透明白雾，按钮和文字叠在页面上，层级与遮罩都不对。根因不是单一组件样式错误，而是旧 Android System WebView（MIUI 12.5 常见为 Chromium 80–96 或 QQ/系统 WebView）无法解析控制台依赖的现代 CSS：

- `light-dark()`（Chrome 123+）与 `color-mix()`（Chrome 111+）写在自定义属性里时，旧 WebView 会让整条令牌在计算值阶段失效；任何使用 `var(--background/--card/--popover/--md-scrim)` 的属性随之变成初始值或透明。
- `dvh` 单位（Chrome 108+）、`:has()`（Chrome 105+）与大面积 `backdrop-filter` 在旧 WebView 上要么整条声明失效，要么合成代价高、视觉发灰。
- 结果就是弹层背景透明、遮罩透明、页面内容透出，正好对上截图。

因此修复必须发生在令牌层与构建层，而不是给某个弹层补一条背景色：

1. **首帧前能力探测**：`index.html` 在任何样式表之前检查 `color-mix()`、`light-dark()`、`100dvh`、`:has()`、`:is()`、`inset`、`aspect-ratio` 与 `backdrop-filter`，把结果写到 `html[data-cap]`。
2. **最后加载纯色兼容层**：新增 `compatibility.css` 放在构建顺序最后，为 `legacy` 路径重建一套纯色/纯 rgba 令牌：背景、卡片、弹层、遮罩、顶栏、浮坞、阴影、动效曲线都不依赖现代函数；弹层强制不透明并关闭毛玻璃，关闭后的遮罩彻底移出命中与绘制。
3. **无法探测时也有兜底**：额外提供 `@supports not (color: light-dark(...))`、`@supports not (color: color-mix(...))`、`@supports not (height: 100dvh)` 三组纯 CSS 回退，即使内联探测被禁用也不会回到透明界面。
4. **补齐旧 WebView 的交互回退**：`:has(input:checked)` 的选中态由 JS 镜像为 `data-on`；顶部未送达徽标出现时的品牌让位由 `data-top-badge` 驱动；配置保存栏把 `has-savebar` 写到弹层上；`replaceChildren`、`.at()`、`replaceAll`、`Object.hasOwn` 等较新 API 全部移除或降级；内联脚本清理可选链与空捕获。
5. **构建基线**：JS 压到 ES2017、CSS 降到 Chrome 88 语法基线，一份代码同时服务现代浏览器与旧 WebView。

## 2. 设计系统：三套方向实测对比

在现有 shadcn/ui 语义令牌、明暗/对比度体系和真实生产数据上比较三套增强方向：

| 方向 | 做法 | 实测观感 | 旧 WebView 风险 | 结论 |
|---|---|---|---|---:|
| A · 继续保持平面 | 不改动，只加兼容层 | 干净，但顶栏三枚带描边按钮略显重复，按压反馈弱 | 低 | 作为基线 |
| **B · 表达性清晰（选用）** | 顶栏收拢为无描边图标按钮；按钮/卡片/首页快捷入口/导航图标统一弹簧按压与 1–2px 抬升；数字用等宽数字，长标题平衡换行；只新增 `express.css` 这一薄层，全部用纯 rgba 阴影与 transform/opacity 实现 | 操作反馈明确、层级更安静，信息密度不变但更易扫读 | 低：现代/旧版都可运行，旧版兼容层接管颜色 | **选用** |
| C · 玻璃渐变 | 更重的毛玻璃、彩色渐变描边与发光 | 现代旗舰上华丽，但信息对比度下降、动画卡顿 | 高：正是旧 WebView 发灰/透明的来源 | 放弃 |

**落地细节（`res/console-src/express.css`）**

- 顶栏 `.top-actions > button` 去掉独立描边与投影，悬停用 `--accent` 状态层，按下缩到 0.9，三枚按钮在视觉上成为一个工具组，仍保持移动端 44px 触控。
- 纸面抬升只给可点击对象：`.card.tappable`、`.hub-tile`、`.appearance-card` 悬停 `translateY(-1px)` 加柔和投影，按下 `scale(.985)`；首页在岗卡只加极轻的翡翠色落影，不改原有晨光纸面/石墨渐变与文字对比度。
- 按钮、筛选胶囊、分段按钮、主题开关统一从 `--zw-ease` 换到 `--exp-spring: cubic-bezier(.22, 1.28, .36, 1)`；`prefers-reduced-motion: reduce` 下把所有位移与缩放归零。
- 导航图标激活时 `scale(1.06)`，按下 `scale(.9)`，浮坞指示器加柔和小落影；不改变指示器几何尺寸，现有居中和触控检查保持不变。
- 等宽数字用于指标、任务计数、状态行与日志时间；标题 `text-wrap: balance`、摘要 `text-wrap: pretty`。
- 补上无 `:has()` 时的保存栏/品牌让位回退样式，保证旧版浏览器不仅颜色正确，布局也不被状态徽标挤坏。

## 3. Logo：三套方案实测对比

在 64×64 网格上延续「明眸微芽」母题（Zinc 渐变墨块、乳白单线条眼睛、翡翠种子、嫩芽），以真实 `rsvg-convert` 渲染 16/24/32/48/64/96/220/512 与深色底样张比较（见 `docs/screenshots/v1010/logo-options.png`、`logo-final.png`）：

| 方案 | 概念 | 16px 表现 | 结论 |
|---|---|---|---|
| E · 单叶 | 一片嫩芽从眼睛右上缘伸出，种子带高光 | 干净，但与 9.0.0 原有轮廓差异较小 | 保守 |
| F · 偏侧双叶 | 一大一小两片叶向右上方生长 | 有活力，但两片叶同向偏重，16px 时轮廓略挤 | 备选 |
| **G · 对称双叶（选用）** | 两片叶从眼睛正上缘向上展开，主叶起点沿用 `M34.2 21`，种子加一抹高光 | 16px 仍能辨出眼形、种子与双叶芽；小型 favicon 独立像素网格重绘 | **选用** |

**最终几何与色板**

- 底板 `rx=15`，Zinc 渐变 `#27272A → #18181B → #09090B` + 右上 `#34D399` 28% 径向光晕 + 14% 白内描边；与 `shadcn/ui` Neutral 底座和翡翠信号色一致。
- 眼睛沿用 `M15.2 34.2 … 15.2 34.2Z` 单线条，`stroke-width=4.1`、圆角连接；种子 `r=6.2` 位于 `(32, 33.8)`，渐变 `#10B981 → #6EE7B7`，上缘加一道 `#ECFDF5` 55% 高光弧；双叶同色渐变。
- 光学缩放：`any` 1.0、`apple` 0.94、`maskable/monochrome` 0.86，主体保持在上缘宽度 50–62% 区间并落在 maskable 安全区内；单色版去掉底板与高光。
- 16px favicon 用独立 16 单位像素网格：圆角眼形、2.2 半径翡翠种子、两片小芽；不靠 512px 缩放糊出来。
- `scripts/make-icons.py` 一次生成 16 项资产（SVG、16/32/192/512、maskable 192/512、monochrome SVG/512、apple-touch 180、3 个快捷方式、manifest 与 `index.html` 内联 `#i-logo`），所有 URL 按内容哈希失效，`make-icons.py --check` 16/16。

## 4. 验收与性能

- **旧 WebView 兼容探测**：新增 `scripts/ui_compat_legacy.mjs`，在真实 Chromium 中把 `CSS.supports()` 强制降级来触发 `data-cap="legacy"`，检查首页/弹层/遮罩/深色/外观选中态/溢出/异常共 **20 项全部通过**；本机生产与新夹具各跑一遍（`docs/compat-legacy-10.1.0.json`）。
- **生产只读 UI**：`ui_prod_check` **38/38**（`docs/prod-ui-results-10.1.0.json`）。
- **完整 UI 回归（生产只读）**：`ui_v69_e2e` 26/26、`ui_shadcn_e2e` 27/27（同步修正旧迁移入口移除后的工具格数量 8→7）、`ui_brand_home_e2e` 19/19、`ui_contrast_v6` 46 状态 0 违规、`ui_usability_67_e2e` 23/23。
- **Python 端到端**：`tests/console.py` 通过（宿主 10.1.0）、`tests/console_pro.py` 77/77、`tests/ui_prod_check.py` 通过、`tests/ui_compat.py` 静态契约 7/7。
- **性能（生产只读 `ui_perf_v6`）**：暖就绪 **160ms**、切换功能页 **52.7ms**、命令面板打开 **40ms**、底部浮坞拖动每帧 **1.40ms**、FCP 132ms、0 JS 异常；夹具冷启动 286ms / 暖 200ms。
- **体积**：`console.css` 444,937→460,160 B（gzip 70,977→73,389 B，+2.4 KB），`app.js` 558,467→539,670 B（gzip 159,386→154,353 B，-5.0 KB）。旧版路径关闭毛玻璃与大面积合成，降低低端 GPU 的每帧开销。
- 截图证据：`docs/screenshots/v1010/`（Logo 方案与新旧界面样张）。

## 5. 发布、云端与生产

- 宿主/控制台 **10.1.0**；SDK 6.1.0、proto 3.10.0；28 个插件包全部不变，TUF 保持 v54（401 历史目标）。
- 构建：`CARGO_TARGET_DIR=~/.cache/araea/acumen-target cargo build --locked --offline --release -p acumen-host`，宿主 26,700,752 B sha256 `9981489535f6c37015c80dea2f11b12ae67915978f140b421f70b2408d69ed1a`；控制台资源 10.1.0（34 文件，console.css gzip 73,389 B，app.js gzip 154,353 B）。
- 云端沿用 Debian 13 x86_64 + Caddy 2.11.9 只读静态分发：版本化资源 `public, max-age=31536000, immutable` + `precompressed zstd gzip` 直出 `.gz` 侧车，`latest.json`/metadata/安装脚本/校验清单/离线包保持 `no-cache`；`ssh bot` 只作原子发布与校验通道，不部署机器人进程。
- 阿里云 HTTPS 核验 33/33 通过（`docs/cloud-verify-10.1.0.json`），包含 `console/10.1.0` 全部文件、`core/10.1.0`、latest、timestamp、install.sh、notes、SHA256SUMS 与离线整包。
- 本机生产 `~/acumen` 通过 `scripts/deploy_local.sh` 原子升级到 10.1.0：宿主/控制台 10.1.0、28 包/21 启用、双 Satori online+events_live+connected、`worker_errors=[]`、回执 failed 0 / unresolved 0、`update check` 收敛 console/core 10.1.0。
