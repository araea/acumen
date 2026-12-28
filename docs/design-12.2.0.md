# 知微 12.2.0 设计记录：零闪烁、全平铺与翡翠明眸

> 范围：Web 控制台（`res/console-src/` → `res/console/`）、图标资产（`scripts/make-icons.py`）、宿主兜底页与生产插件配置清理。本文记录四项主诉的根因与修复、三方案实测择优、全站巡检改动与验证证据。

## 1. 四项主诉：根因与修复

### 1.1 指令复制后页面闪烁、指令叠加成「!!!更新更新更新」

- **根因在自研 VDOM 运行时**：`res/console-src/src/core/runtime.js` 的 `normKids` 直接把 vnode 对象放进新树。函数组件每次重渲染都会把 `props.children` 里的**同一批 vnode 对象**原样放进新返回的 vnode（例如 `CopyHit` 把 `children` 透传给 `<button>`）。`patchVnode(old, new)` 因此遇到 `old === new`：给该对象打上 `dead` 标记并作为“新节点”返回；下一次渲染（复制反馈的 1.4s 后复位 `setOk(false)` 必然触发）发现它是 `dead`，走“新建替换”分支，于是**在旧 DOM 旁边再插入一份子节点**。每次重渲染翻一倍——一次点击两次重渲染，内容 1→2→4……多次点击后屏幕上的指令就成了 `!!更新更新 …`、`!!!更新更新更新 …`，同时伴随节点重排闪烁。
- **修复**：`remount()` / `adopt()` —— 当 `h()` 收集到已挂载过的 vnode（`d`/`x`/`dead` 有值）时，克隆一个未挂载的壳（递归克隆已挂载子节点并同步 `props.children`）。新旧两棵树各自持有独立节点，`patchVnode` 不再看到 `old === new`。这是所有“重渲染并透传 children”的组件（按钮、卡片、弹层）共有的隐性缺陷，一次修复全部受益。
- **附带修复**：`PluginSheet` 的初始页签 `useEffect` 在深链打开、`pkg` 尚未从 `/api/state` 到达时访问 `pkg.panels` 报 `Cannot read properties of null`；现在等待 `pkg` 就绪后再落定一次初始页签。
- **实测**（CDP 真实鼠标事件，4 次点击，每轮等 1.5s 复位）：
  | | 第 1 次后 | 第 4 次后 |
  |---|---|---|
  | 12.1.0 | 文本 74 字 / 8 节点 | **259 字 / 23 节点**（前缀 8 连写） |
  | 12.2.0 | 37 字 / 5 节点 | **37 字 / 5 节点（恒定）** |
  详情见 `docs/performance/console-12.2.0.json` 的 `cmdCopy`。

### 1.2 配置页底部「其他保留的配置键」简陋展示

- **展示层**：删除 `ExtraKeys` 组件、`legacyHidden` 白名单与 `cf-extra` 样式。不在 manifest schema 内的键**不再以 JSON textarea 暴露**；它们仍在草稿与保存请求里原样保留（宿主 `merge_plugin_json` 合并语义不变），行为零风险。
- **数据层**：对 7 个插件共 **84 个已确认不再被源码读取的历史键**做了一次清理（通过宿主 `POST /api/plugins/<id>/config` 的 `remove_keys`，宿主自动备份配置并热重载）：
  - `stats` 6 项（`font_family/font_path/height/ranking_grid_over_bars/ranking_value_follows_bar/width`）
  - `ambient` 52 项（旧搭话权重键与 `assist` 子表）
  - `ai_news` 7 项（`image_*`、`realtime_*` 全局兜底键）
  - `welcome` 16 项扁平旧键（先把仍在生效的 `welcome_text` 固定为 `join.text: ["欢迎 {name} 加入本群！"]` 再删，行为等价）
  - `keyword_guard.exempt`、`oai.media`、`webshot.allow_private_hosts` 各 1 项
- `resetFeatureDefaults` 的确认文案同步简洁化。
- **宿主修复**：清理时发现 `update_plugin_config_mode` 的 `remove_keys` 会被“未建模键保留”循环用 `existing_table` 旧值加回；提取 `finalize_saved_table()` 并排除 `remove_keys`（新增单测 `remove_keys_are_not_resurrected_from_existing_table`），重编译宿主、重发 core/12.2.0 后清理生效（`remaining extras: {}`）。

### 1.3 功能页筛选器去横向滚动

- **信息架构**：用途筛选（全部 + 6 类）改为**平铺网格**；状态筛选（全部/已启用/已停用/配置有误/可更新）从横滑 chips 升级为**数字 + 名称的状态统计条**——读数与筛选合一（点数字即过滤，随用途与搜索词实时联动计数，`0` 值降低权重）；排序收进“显示 N 项”计数行右侧；“清除筛选”原位保留；发现页空数据时不再渲染无意义的筛选区。
- **三方案实测**（390×844@2x，真实 Chromium，同一生产数据）：

  | 方案 | 筛选区高度 | 用途横向溢出 | 状态横向溢出 | 首屏可见插件行 | 结论 |
  |---|---:|---:|---:|---:|---|
  | 旧：横滑 chips | 210px | **491px** | **90px** | 5 | 否：7 个用途只露 3 个，“配置有误”被裁切 |
  | A：自然换行胶囊 | 269px | 0 | 0 | 4 | 可行：4+3 两行但右端参差 |
  | **B：4 列等宽网格 + 状态统计条** | 271px | **0** | **0** | 4 | **采用**：两行齐整，与分段控件同一等宽语言 |

  移动端 360px 下同样 4+3 两行不溢出；桌面端用途为带图标的平铺胶囊，状态条为紧凑横向读数条。
- **全站一致性**：帮助分类、事件类型、设置「按功能范围」快速筛选、运行状态“按失败原因”均改平铺；任务页删除与统计条重复的横滑状态行；配置工作台的“分区定位”桌面平铺 wrap、移动端改为一行 `分区 ▾` 下拉（显示 `当前/总数`，滚动自动跟随高亮，不占吸顶高度）；多功能区选择同样平铺。
- **随手体验**：触屏（`hover: none`）下指令复制图标常显（弱化到 55% 不透明）；`PageHead` 重排为“标题 + 操作同行、副标题整行”，移动端各页首屏多出约 44px 内容空间。

### 1.4 Logo 与设计系统调性不一致

- **问题**：旧「明眸微芽」是深墨蓝渐变砖 + 径向光晕 + 高光 + 微星，属于旧插画风；与 Lumen 澄明“晨白纸面 + 翡翠信号色 + 发丝层次”的设计语言脱节，且 16px 标签页 favicon 是另画的像素图，图标家族不同源。
- **方案实测**（`docs/screenshots/v1220/logo-board-v1.png`、`logo-ui-preview.png`、`logo-final-assets.png`）：
  - O 旧版（渐变/光晕）：替换；
  - A 墨底平涂 + 亮翡翠：干净但浅色界面中偏沉；
  - **B 翡翠明眸（采用）**：Lumen 默认强调色 `#007650` 满格底色 + 纸白 `#F7FEFA` 杏仁明眸 + 薄荷 `#A7F3D0` 种子瞳与双叶嫩芽；无渐变、无光晕，与主按钮、开关、在线状态共用同一色系；在浅/深浏览器标签页、44px 顶栏、34px 侧栏与 1280 桌面侧栏均清晰；
  - C 字母 A·芽、D 叶眸、F 晨白底：分别在 16px 辨识度、34px 辨识度、浅色标签页边界上落选。
- **资产同步**：`scripts/make-icons.py` 重写为平涂绘制，并**一次生成并校验 18 处产物**：`icon.svg`、`icon-16.png`（16 网格专用像素对齐版，同构图同色）、`icon-32/192/512.png`、`icon-maskable-192/512.png` 与 `.svg`（满版底 + 0.86 缩放，主体落在自适应安全区内）、`icon-monochrome-512.png` 与 `.svg`（透明底纯黑 alpha）、`apple-touch-icon.png`（180 满版）、`res/console-src/sprite.html` 与 `res/console/index.html` 的 `#i-logo`、`manifest.webmanifest` 内容哈希、宿主 `FALLBACK_HTML` 兜底页 Logo、`<link rel="mask-icon" color="#007650">`。三处 Logo 不再手写多份，`--check` 18/18。

## 2. 验证

- `node scripts/build_console.mjs`（v12.2.0）：`console.css` 107,970 B / `app.js` 407,687 B / `theme.js` 9,398 B / `index.html` 16,459 B。
- `python3 tests/ui_v12.py` **19/19**（版本 12.2.0、资源预算、令牌、图标 18 项同步、主题对比度 13,680 断言 0 违规）。
- `scripts/ui_v12_audit.mjs`（真实 Chromium，新前端 + 生产数据只读代理）**124/124**：60 个页面×端×主题组合零溢出/零异常；47 个页面/弹层状态、17,862 个文本节点对比度 0 违规；17 项真实交互全过（含指令复制修复后的稳定性）。
- `cargo test --locked --offline -p acumen-host`：**28 passed / 0 failed / 6 ignored**（新增 remove_keys 回归单测）。
- `scripts/make-icons.py --check`：**18/18**；`scripts/make-console-tokens.py --check` 通过。
- 生产只读巡检 `scripts/ui_prod_check.mjs`、云端核验与回归见 `docs/RELEASE.md` 与 `docs/release-12.2.0.json`。

## 3. 性能与稳定性

- 修复后指令复制点击 DOM 恒定（37 字 / 5 节点）；旧版 4 次点击膨胀到 259 字 / 23 节点并继续翻倍。`remount()` 只在复用已挂载 vnode 时发生，常规渲染零额外分配路径不变。
- 功能页筛选点击、命令面板打开+过滤、切页耗时与 12.1.0 持平（5 轮中位，见 `docs/performance/console-12.2.0.json`）。
- 12.0.0 已完成的资源瘦身（冷传输 −47.9%、CSS gzip −74.5%）与 12.1.0 统计引擎 82.9× 保持；本次未增加运行时依赖，图标 PNG 全部小于旧版（512px 任一 27 KB → 25 KB 级）。

## 4. 证据

- `docs/design-12.2.0-compare.json`（筛选三方案与 Logo 方案表）
- `docs/performance/console-12.2.0.json`（新旧背靠背基准与复制 DOM 增长）
- `docs/screenshots/v1220/`（新界面、筛选对比、Logo 方案板与资产检验板）
