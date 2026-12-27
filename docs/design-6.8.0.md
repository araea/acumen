# 知微 6.8.0 设计记录：Acumen A 品牌重构与「左上角回首页」

## 1. 问题与第一性原理

用户要的不是“给 logo 加个 onclick”，而是三件更本质的事：

1. **位置即预期**：左上角是产品身份所在位置，点它回首页是桌面/移动 Web 的通用心智模型；此前 `#brand-home` 只是带 `aria-label` 的按钮，没有任何点击逻辑，点击无反应。
2. **标识即身份**：旧「初芽」双叶图标在 16px 下轮廓发虚、不对称，且“嫩芽”在机器人类产品中严重同质化；需要一枚能在 16px favicon、34px 顶栏、512px PWA 与单色主题图标中都成立、且只属于知微的标记。
3. **响应即品质**：回到首页不该触发一次完整页面重建；点击应同步完成 DOM 切换，把布局留给浏览器下一帧，并用合成器属性给出按下反馈。

设计约束：shadcn/ui new-york 语义令牌（Zinc 墨色 + 单一翡翠信号色）、单文件零构建依赖前端、移动 390px 与桌面 1280px 双形态、后续由 `scripts/make-icons.py` 统一生成 16 项图标资产。

## 2. 参考与取向

- **Material 3 Expressive**（m3.material.io/blog/building-with-m3-expressive）：动效是情绪与反馈的一部分，使用强调曲线与短促弹簧式响应；只让必要的属性动起来，并完整支持 `prefers-reduced-motion`。
- **shadcn/ui Sidebar 模式**：品牌放在侧栏刊头，主顶栏承载当前页标题与上下文，避免同一首屏出现两套品牌；来源：ui.shadcn.com/docs/components/sidebar。
- **Logo 几何构造与 favicon 原则**：1–3 色、几何构造、先单色后加色、16px 仍可读出轮廓、负空间承担语义。

因此 6.8.0 不引入 React/Tailwind/外部字体或图片请求；继续以 `shadcn.css` 语义层为底座，新增最后一层 `brand.css` 专门承载品牌与首页入口。

## 3. 三套 Logo 方案实测对比

在真实 Chromium 与 `rsvg-convert` 渲染下比较 3 个完整方案（同尺寸墨色底板、同色板），样张见 `docs/screenshots/v680/logo-options.png`、`logo-scale.png`、`logo-favicon-16.png`，原始数据 `docs/console-design-options-6.8.0.json`。

| 方案 | 概念 | 16px 墨覆盖 | 128px 对称性 | SVG | 结论 |
|---|---|---:|---:|---:|---|
| **A · Acumen A（选中）** | 几何 A + 翡翠种子/瞳孔 | 10.9% | 99.9% | 925 B / 3 元素 | 16px 仍读出 A 与种子；单色可读；与知微/ Acumen 双关 |
| B · Aperture Eye | 镜头眼 + 翡翠虹膜 | 13.3% | 99.7% | 928 B | 识别强但偏摄像头/监控，16px 细节粘连 |
| C · Ink Sprout | 双叶初芽进化 | 10.5% | 83.8% | 941 B | 温和但同质化，16px 不对称且缺乏框架身份 |

最终几何（64 网格）：墨块 64×64 / 圆角 15，Zinc 渐变 `#3A3A42 → #1D1D21 → #0B0B0D`，右上 `#34D399` 28% 径向光晕，14.5 内描边 16% 白；主体 A 路径 `M18 49 L32 15 L46 49`（6.4 圆头描边），横杠 `M24 38.4 H40`（5.2），种子圆 `(32,27.4) r=4` 翡翠 `#34D399`；整组光学缩放 1.08。最终 512px 资产实测墨覆盖 16.3%、左右对称 100%、墨色/种子对底色对比度 16.97:1 / 9.22:1。

变体：`any` 1.08 缩放；`maskable` 满版底板 + 0.864 缩放（落在 80% 安全圆）；`monochrome` 透明底纯黑、0.864；`apple` 0.95 留呼吸；`favicon` 独立 16 单位网格重绘 A 骨架与种子（`M4.35 11.7 L8 4.55 L11.65 11.7`，2.05 描边，种子 `(8,7.05) r=1`），16px 实际像素仍清晰读出 A。`scripts/make-icons.py` 同步 16 项资产、manifest 与 HTML 内容哈希。

## 4. 交互与布局

- **顶栏品牌（<1080px）**：`#brand-home` 仍是 `<button>`，含 logo 34px、知微、在线状态；补齐 `title="回到首页"`；点击整块或图标/名称子元素都触发 `goHome()`。
- **桌面侧栏刊头（≥1080px）**：`nav-dock` 顶部新增 `#side-brand-home`，展示 34px logo + 知微 + `ACUMEN` 字标 + 在线状态；同时移除原 `::before` 的"ACUMEN / WORKSPACE"伪文本与顶栏重复品牌。顶栏左位改显当前页名（`#topbar-title` 始终可见），搜索、指令、徽标保持原位。点击侧栏刊头同样回首页。
- **行为**：
  - 非首页：调用 `enterTab('home')`（沿用未保存设置/草稿的确认守卫），同步恢复首页 DOM 快照，滚动到顶，URL 去掉 `tab=`。
  - 已首页且无弹层：平滑回顶（减少动效时直切）。
  - 有弹层：先走既有脏检查/关闭逻辑再回首页。
  - 按下反馈：`.brand-glyph` / `.side-brand-glyph` 添加 460–480ms `home-pulse`，logo 做 1→.9→1.06→1 的按压与光环扩散，仅动画 `transform`/`opacity`，减少动效下直接跳过。
- **颜色与可读性**：侧栏品牌与状态文字明暗主题对比度 7.36–19.9:1；焦点环使用 `--ring`（2px + 2px offset）。

## 5. 性能：首页快照复用与预热门控

点击品牌后不再走 `workspace.renderHome()` 字符串构建 + `innerHTML` 解析：

1. `PAGE_CACHE_TABS = {home, installed, available, config, updates}` 在离开页面时保存当前 `.page` 节点（含 sig），返回时 sig 一致即 `replaceChildren(node)`，零模板构建、零解析；数据变化导致 sig 不一致时自动回退重建，保证不显示旧数据。
2. 不在首页时，空闲（`requestIdleCallback` 320ms 上限）或在品牌 `pointerenter`/`focus`/`touchstart` 时预构建首页快照（`buildHomeCacheNow`），冷直达 `?tab=installed` 也能同步回首页。
3. 点击路径去掉强制同步布局：`animatePageEnter` 仅在上一轮动画未收尾时重排；`content.focus()` 延迟到下一帧；底部导航胶囊更新合并到 rAF；顶栏滚动状态用目标滚动位置判断，避免读取 `scrollY` 触发 reflow。
4. 结果（真实 Chromium，390 移动 + 1280 桌面）：6.7.0 生产基线点击品牌无任何反应，首页切页到 rAF 35.8–40.2ms；6.8.0 `ui_brand_home_e2e` 19/19 通过，生产只读实测缓存点击 6.5ms、冷直达 10.3ms、桌面侧栏 7.9ms，沙箱 5 次往返中位 4.7ms，首页节点身份保持 `dataset.cacheMark` 不变。同步事件处理较全量重建提升约 4–8×，首页模板构建与 HTML 解析降为 O(1) 节点切换；整页绘制仍由浏览器完成一次布局，不虚报全局倍数。

## 6. 验收与资产

- `scripts/ui_brand_home_e2e.mjs` 19/19：品牌语义/新几何、图标与名称点击、快照复用、回顶、弹层关闭、冷直达预热、桌面侧栏品牌与顶栏去重、400–1280 三档响应式、减少动效、对比度、零 JS 异常。
- 既有回归：`ui_shadcn_e2e` 27/27（desktop_layout 改为校验侧栏品牌 + 页名）、`ui_contrast_v6` 46 状态 0 违规、`ui_prod_check` 32/32、`ui_usability_67_e2e` 23/23（生产数据）、`console.py` 111/111、`console_pro.py` 86/86、`update_assets.py` 22/22、`cargo test -p acumen-host` 21 passed / 6 ignored。
- `scripts/make-icons.py --check` 16/16；`node scripts/build_console.mjs` 输出 `console.css` / `app.js` / `workspace.js` / `theme.js` / `sw.js`，Service Worker 版本与预缓存同步 6.8.0。
- 附加修复：shadcn 的高优先级 `.task-copy small { display:block }` 覆盖插件行两行截断，导致长摘要卡片撑到 155px；在 `usability.css` 最终层恢复两行省略（卡片回到 ≤90px），`tests/ui_prod_check.py` 夹具通过。
- 云端特化：Caddy `@acumenV3Immutable` 启用 `precompressed zstd gzip` 直出 `console/<ver>/*.gz` 构建期压缩侧车（实测 68,905 B 与本地字节一致，`Content-Encoding: gzip`、`Vary: Accept-Encoding`、immutable 缓存头保留），版本化资源命中不消耗边缘压缩 CPU。
- 样张：`docs/screenshots/v680/`。
