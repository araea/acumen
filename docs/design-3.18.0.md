# 知微 3.18.0 设计说明：纸感切页、恢复页性能与图像底边根治

## 0. 问题与最终结果

| 用户反馈 | 根因 | 3.18.0 结果 |
| --- | --- | --- |
| GLES 推送图片最下方一条细白边 | 卡片 HTML 的 `html/body` 没有画布底色；宿主 `cdp_shot` 按 `ceil(contentHeight)` 截取，内容盒落在小数像素时底部透明行被合成成白色（深色主题同样露白） | GLES / OAI / AI 资讯 / 帮助卡片统一由 `body` 使用当前主题画布底色并传播到整页画布，实测底部像素与画布一致：浅色 `rgb(217,218,220)`、深色 `rgb(16,17,19)`；OAI 深色卡 `rgb(220,219,234)` → `rgb(11,11,21)` |
| 主页左上角在线状态绿圈左侧被裁切、与图标略挤 | `.brand-text` 为收起动画设置 `overflow:hidden`，7px 状态点的 3px 外扩光环正好超出左边界被裁掉 3px（`overflow` 行同样裁切） | 状态行左侧预留 3px 光环槽位并解除裁切；实测光环左缘 63→66，与品牌文字/行左缘对齐，距图标 10px，左侧裁切 0px |
| 切页覆盖式过渡、从首页点未送达进入时闪烁、顶部残留气泡、卡顿 | 3.17 切页把旧 `.page` 搬进 fixed 离场层、剥离全部 id、同时播两条 WAAPI 滑入动画，新页在过渡中又被数据加载二次 `render(true)` 整体替换；恢复页一次渲染 134 张任务卡 + 29 张折叠历史卡，页面高达 2.88 万像素、2353 个节点 | 单层 M3 fade-through：只保留 `#content` 一个页面容器，无旧页快照/离场层/横向覆盖，仅合成器 `opacity` 0.45→1（180ms）；数据先取齐或缓存先渲染、过渡结束后再静默刷新；恢复页 DOM 2353→411、高度 28875→5831px、任务卡 134→8（可展开）、内容可见耗时 284→78ms |
| “发送失败与处理”右侧“忽略全部…”压住下方说明 | `.section-note` 统一使用 `margin-top:-8px`，而按钮 44px 高把区头撑高后说明文字直接顶进按钮底部 8px | 区头改为「标题 + 右侧计数胶囊/操作组」自然换行；说明 `margin:6px 2px 10px`，实测按钮与说明间距 -8px（重叠）→ 6px 呼吸间隙，360/390px 均保持右侧操作且无溢出 |

## 1. 参考与规范

- **Material 3 Expressive（2025）**：
  - 顶层目的地切换采用 **fade through**：退场快速淡出、入场淡入，不做共享轴覆盖式滑入；顶部导航/底栏/抽屉的顶级页面切换尤其适合。参考：<https://m3.material.io/styles/motion/transitions/transition-patterns>、<https://m3.material.io/styles/motion/overview/how-it-works>。
  - Motion physics 以弹簧/物理参数替代长时缓动，强调快速响应、可打断、少过冲；本版页面过渡使用无回弹 `cubic-bezier(.2,0,0,1)`、180ms，Dock 胶囊继续沿用既有 700/0.88 快速弹簧。参考：<https://m3.material.io/blog/m3-expressive-motion-theming>。
- **Apple HIG · Motion**（2025-09 更新）：动效应服务于理解、简短精确、避免高频交互上的多余运动、必须可关闭（reduced-motion）。本版移除了长页缩放/横移覆盖，切页只做短促透明度淡入，长页滚动位置零漂移；`prefers-reduced-motion` 下直接切换无动画。参考：<https://developer.apple.com/design/human-interface-guidelines/motion>。
- **WCAG 2.2 AA**：所有可见操作目标保持 ≥44px（含恢复页区头按钮与任务折叠按钮）；焦点可见；文本对比度沿用 3.17 的 3600 次断言（最低 6.29:1）；闪烁/动画遵循 2.3.3；状态指示不只靠颜色（同时有“N 个账号在线”文本与 `role=status`）。
- **纸感信息层级（3.17 延续）**：白纸/米黄/雾灰纸面与石墨墨色不变；新增元素只用语义令牌（`--md-sys-color-*`、`--zw-hairline`），不引入新色值字面量。

## 2. 关键设计对比（真实 Chromium 实测）

完整原始数据见 `docs/console-design-options-3.18.0.json` 与 `docs/console-perf-3.18.0.json`，样张见 `docs/screenshots/v318/`。

### 2.1 页面切换：3 方案

| 方案 | 结构 | 实测 | 结论 |
| --- | --- | --- | --- |
| A 旧版覆盖式横向离场层 | 旧页搬入 fixed 层 + 新页/旧页两条 WAAPI 横移 260ms | 过渡中 1 个离场层且含旧首页；40ms 时恢复页已二次渲染 37 张回执卡叠在动画上；旧首页气泡留在左侧；DOM 2353、页高 28875px | 否：闪烁/残留/卡顿的直接来源 |
| B 单层淡入 + 6px 上浮 | `#content` 透明淡入同时 `translateY(6px→0)`，卡片 `content-visibility:auto` | 首帧布局同步耗时 98.9ms；动画期间视口边界卡片切换渲染状态，页面高度 5996/5973/5996 抖动，`scrollY` 412→418 漂移 6px | 否：与 M3 fade-through 的克制一致，但长页位移动画会触发滚动漂移与额外布局 |
| **C 单层纯透明度 fade-through（采用）** | `#content` 仅 `opacity:.45→1` 180ms；无离场层/克隆/缩放/位移 | 同步耗时 37.6ms，0 离场层，`scrollY` 412 稳定，页高 5831px 稳定，首帧即 45% 可见不闪白，过渡结束后数据刷新不打断动画 | **采用** |

补充：动画挂在 `#content` 容器而非 `.page`，页面内数据补全替换 `innerHTML` 不会打断动画，也不会出现旧页元素/重复 id。

### 2.2 在线状态点

| 方案 | 光环左缘 / 文字左缘 | 结论 |
| --- | --- | --- |
| 保持现状（负外扩 box-shadow） | 63 / 66（被 `overflow:hidden` 裁掉 3px） | 否 |
| **给状态行加 3px 内边距槽位并允许溢出可见（采用）** | 66 / 66，距图标 10px | **采用**，几何与视觉都不再裁切 |
| 伪元素圆环 | 仍需容器预留同样槽位 | 更复杂，无额外收益 |

### 2.3 恢复页区头与长列表

| 决策 | 对比 | 结论 |
| --- | --- | --- |
| 区头操作 | 旧负边距重叠 8px / 窄屏操作整行置左 / **右侧操作组自然换行 + 说明正间距（采用）** | 360/390px 保持“发送失败与处理 …… 8 条 [忽略全部…]”一行，说明在下方留 6px，不压按钮 |
| 定时任务 | 全量 134 张卡（页高 2.5 万 px） / **默认 8 张（失败/报错优先排序）+ 展开全部 + 屏幕外 `content-visibility:auto`（采用）** | DOM 节点 -82.5%，页高 -79.8%，展开仍可看全部 |
| 任务列表 | 全量 120 条（页高 29948px） / **默认 24 条 + 展开全部 + `content-visibility:auto`（采用）** | 节点 -78.6%，页高 -80.4% |
| 历史回执 | 折叠区仍渲染 29 张卡 / **折叠时不生成卡片 DOM，展开时再构造（采用）** | 首屏不再为隐藏内容付布局/样式成本 |
| 恢复页数据 | 进入后先渲染空页再加载 / **首页有未送达/核对中时空闲预取；首次进入无缓存先取齐再渲染，有缓存先渲染过渡结束后静默刷新（采用）** | 首页点“8 条消息未送达”直接带完整 8 张失败卡进入，过渡期间无空页/二次跳动 |

### 2.4 图片底边

- 根因：`body` 没有背景，画布透明；`cdp_shot` 对小数内容高度向上取整后，底部不足 1 CSS px 的区域被合成成白色。深色 OAI 卡片另外把浅色 `--page-bg` 设在 `html` 上，导致底部露出浅色块。
- 修复：GLES / OAI / AI 资讯 / 帮助卡片均只在 `body` 上设置当前主题画布底色（背景传播到整张画布），`html` 不再持浅色底色；`cdp_shot` 新增 `fractional_body_background_fills_rounded_clip` 回归测试。

## 3. 实现要点

- **GLES** `1.0.10`：`crates/plugins/gles/src/card.rs` 共享 CSS 给 `body` 增加 `background:var(--md-sys-color-surface-dim)`。
- **OAI** `1.11.0`、**AI 资讯** `1.2.2`、**帮助** `1.1.3`：卡片 CSS 把画布底色从 `html,body` 收敛到 `body`，修复深色卡片小数像素底边及 OAI 深色底部浅色块。
- **控制台** `3.18.0`：
  - `res/console/app.js`：`animatePageEnter`（单层 opacity）、`preloadTabData`/`tabHasCachedData`/`tabHasLoader` 分阶段取数、`scrollToSectionInstant`、`scheduleRecoveryPrefetch`、恢复页任务/任务折叠、懒加载历史回执、任务/回执时间格式化去掉 `Intl.toLocaleString` 热路径开销、`contentSignature` 覆盖加载态与实际数据。
  - `res/console/ui.css`：M3 fade-through 关键帧、品牌状态光环槽位、恢复页区头/说明间距、`task-summary`/`task-card`、`content-visibility` 增量渲染、`prefers-reduced-motion` 直切、`.top-bar.no-scroll-anim` 冻结品牌收起过渡。
  - `res/console/dock.css` / `workspace.css` / `redesign.css` / `pro.css` / `app.css`：删除旧离场层/View Transition 死规则，移除旧边框/动画覆盖；`index.html` 资源版本号统一 `3.18.0`。
- **宿主** `3.18.0`：`cdp_shot` 回归测试；其余宿主协议不变。
- **无障碍与细节**：恢复页区头/任务/回执按钮恢复 ≥44px 触控；锚点跳转前设 `no-scroll-anim` 避免顶栏标题与品牌文字重叠；`#failed-section`/`#unresolved-section` 加 `scroll-margin-top`；焦点落到区标题；所有新增/修改颜色来自语义令牌。

## 4. 验证

- Rust：`cargo test --locked --offline --workspace`；`cargo test -p acumen-host cdp_shot::tests::fractional_body_background_fills_rounded_clip -- --ignored`。
- 浏览器：`scripts/ui_experience_e2e.mjs` 25/25、`scripts/ui_redesign_e2e.mjs` 62/62、`scripts/ui_prod_check.mjs` 25/25（生产只读，含新增状态光环/恢复页无重叠/任务折叠断言）、`tests/ui_prod_check.py`、`tests/console.py`、`tests/console_pro.py`、`tests/redesign.py`。
- 发布记录与生产验证：`docs/release-3.18.0.json`、`docs/production-3.18.0.json`、`docs/prod-ui-results-3.18.0.json`。
