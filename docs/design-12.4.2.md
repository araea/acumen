# 知微 12.4.2 设计记录：浮层居中修复与运行时清理回收

> 范围：Web 控制台（`res/console-src/` → `res/console/`）浮层定位体系、入场动效填充、自研运行时 effect 清理、日志页「回到最新」文案；以及对应的隔离夹具回归、生产只读巡检与云端发布核验。

## 1. 主诉与根因

### 1.1 点击「忽略全部」后确认弹窗偏右、手机上右半被裁切

- **触发路径**：运行状态页 → 发送失败 → 右侧「忽略全部」→ `confirmDialog()` 渲染 `.dialog`。
- **直接根因（CSS）**：`.dialog` 基态使用 `left:50%; top:50%; transform: translate(-50%, -50%)` 居中，同时入场动画为 `animation: popIn 300ms ... both`。`popIn` 的结束帧是 `transform: none`，而 `fill-mode: both` 让结束帧状态在动画结束后**持续生效**，于是 `translate(-50%, -50%)` 被永久覆盖：弹窗左上角落在视口中心，整体向右下偏移半个自身宽高。360/390px 手机视口下右半（约 151–164px）直接落在屏幕外；桌面端同样向右下偏移（1280px 下中心误差 215px）。
- **同源问题全站排查**：同样的「基态 `transform` 居中 + 结束到 `transform:none` 的动画」写法还存在于：
  - `.picker`（选择器，永久偏右下）；
  - `.palette`（桌面命令面板，永久偏右下，移动端因切为 `sheetIn` 底部抽屉未暴露）；
  - `.toast`（Toast 用 `left:50%+translateX(-50%)`，入场期间偏右、结束后再跳回居中，产生横向闪跳）；
  - `.batch-bar`（批量操作栏，父级 `.page` 的 `pageIn ... both` 结束为 identity matrix，仍创建 fixed 包含块；叠加自身 `translateX(-50%)` 被覆盖，实测在 390×844 下落在 `top=848px`、完全在视口外）；
  - `.log-jump`（「回到最新」按钮，同样被 `.page` 包含块带到 `top=2180px`，并且 `away=0` 时文案重复两次「回到最新」）。
- **次生根因（运行时）**：`res/console-src/src/core/runtime.js` 的 `runEffects()` 把清理函数写到 `job.hook[1]`，而 `useEffect` 读取的是 `prev.cleanup`，导致**所有 useEffect 清理函数从未执行**：确认框关闭后无法归还焦点、命令面板关闭后 `#app` 的 `inert` 不撤销、页面滚动监听/定时器/SSE 流随路由切换泄漏。修复为 `job.hook.cleanup = job.cleanup` 后全部回收。

### 1.2 三方案实测对比（真实 Chromium，390×844 / 360×640 / 1280×860）

原始数据：`docs/design-12.4.2-compare.json`。评测对象为同一段确认框内容（标题「忽略全部 2 条未送达记录？」+ 说明 + 取消/全部忽略两个按钮）。

| 方案 | 360 宽中心误差 X / 右侧裁切 | 390 宽中心误差 X / 右侧裁切 | 1280 宽中心误差 X | 静止 `transform` | 结论 |
|---|---:|---:|---:|---|---|
| O0 旧实现：`translate(-50%,-50%)` 基态 + `popIn ... both` | +165.59px / **151.19px** | +179.40px / **163.80px** | +215.00px | `matrix(1,0,0,1,0,0)` | 复现主诉，手机右半被裁切 |
| O1 居中写入关键帧：`@keyframes dialogIn` 结束到 `translate(-50%,-50%)` | 0px / 0px | 0px / 0px | 0px | `matrix(1,0,0,1,-179.4,-87.3)` | 几何可行，但每类浮层需专属关键帧、基态长期占用 `transform`（创建包含块、无法叠加其他变形） |
| **O2 布局居中 + 入场动画不保留填充（采用）** | **0px / 0px** | **0px / 0px** | **0px** | **`none`** | 四边约束 + `margin:auto` + `height:fit-content`；`transform` 只给入场动效，结束即回归布局态 |

O2 在 360/390/1280 下的最终中心误差均为 ≤ 0.01px，左右最小边距 16px，静止 `transform: none`，入场中段（缩放/上移约 8–10px）水平中心仍保持 0 误差。

## 2. 落地改动

- **`res/console-src/styles/overlay.css`**
  - 确立定位约定：居中浮层一律布局居中（`top/bottom/left/right:0` + `margin:auto`），不用 `transform` 居中；
  - `.dialog`：`height: fit-content` + `max-height: min(86dvh, calc(100dvh - 32px - safe-top - safe-bottom))`（保留 vh/dvh 与安全区回退），`width: min(calc(100vw - 32px - safe-left - safe-right), 430px)`，`overscroll-behavior: contain`；
  - `.picker`：同样布局居中，宽高考虑安全区与 `dvh`；
  - `.palette`：桌面 `left:0; right:0; margin-inline:auto` 居中，移动端保持底部抽屉；
  - 所有入场动画（`fadeIn/popIn/sheetIn/sideIn/toastIn`）移除 `both` 填充，结束帧与基态一致，不再残留 identity matrix 包含块或覆盖基态 `transform`。
- **`res/console-src/styles/shell.css`**：`.toast` 改为 `left:0; right:0; margin-inline:auto; width:fit-content`，桌面按侧栏宽度（76px / 248px）在内容区居中；间距、圆角、入场动画不变。
- **`res/console-src/styles/pages.css`**：`.batch-bar` 与 `.log-jump` 改为布局居中（桌面 ≥1000px 左边界让出侧栏），`.page` 的 `pageIn` 去掉 `both`，修复 fixed 子元素被 `.page` 包含块劫持的问题。
- **`res/console-src/src/core/runtime.js`**：`useEffect` 清理函数正确写入 `hook.cleanup`（`job.hook[1]` → `job.hook.cleanup`）。
- **`res/console-src/src/ui/overlays.js`**：
  - 打开确认框时记录触发元素，Esc / 取消 / 遮罩关闭后在清理阶段归还焦点（仅当元素仍在 DOM 中，并 `preventScroll`）；
  - `aria-describedby` 仅在存在说明正文时输出。
- **`res/console-src/src/pages/logs.js`**：`ahead()` 在 `away=0` 时返回空，按钮只显示一次「回到最新」；有新日志时显示「N 行新日志」+「回到最新」。

## 3. 可访问性与交互验收

- 初始焦点：危险操作默认聚焦「取消」（`dialog.*.focus_initial_on_cancel` 通过）；Tab / Shift+Tab 在弹窗内循环（`focus_trap`）。
- Esc、遮罩、取消三种关闭路径均不改变业务状态，Esc 后焦点回到「忽略全部」触发按钮（`escape_closes_and_restores_focus`）；确认「全部忽略」后弹出「已忽略 2 条失败记录」Toast、失败区消失（`dismiss_all.e2e`）。
- 弹窗在 360×640、390×844（浅/深色）、1280×860 下均完整落在视口内且无横向溢出；`prefers-reduced-motion` 由原有全局规则瞬时降级。
- 关闭命令面板后 `#app` 的 `inert` 正常撤销（运行时清理修复的直接收益）。

## 4. 回归测试与证据

- **新增 `scripts/ui_overlay_e2e.mjs`**（真实 Chromium/CDP，离屏运行，89 项）：
  - 确认框「忽略全部」：360 浅色 / 390 深色 / 1280 浅色三端的入场中与静止几何、语义（`alertdialog`、标题/正文/按钮/遮罩）、初始焦点、焦点陷阱、Esc/遮罩/取消关闭与焦点归还；`--confirm-dismiss-all` 端到端点击「全部忽略」验证 Toast 与失败区移除；
  - 选择器三端居中、命令面板桌面 11vh 居中与移动端全宽抽屉、Toast 移动/桌面（含侧栏偏移）入场中与静止居中、批量操作栏、回到最新按钮居中与文案唯一性；
  - 全部通过：**89/89**（`docs/ui-overlay-results.json`）。
- **`tests/console.py`**（夹具入口已接入新脚本并补充确定性事件种子）：全量通过；`ui.overlay_e2e_all` 89/89、`ui.v12_audit_all` 125/125（60 页面组合零溢出、47 状态 3,533 文本节点 0 对比度违规、0 JS 异常）。
- **`scripts/ui_v12_audit.mjs`**：设置页范围选择器用例在全局黑白名单关闭时自动展开功能行，消除夹具偶发失败。
- **生产只读巡检 `scripts/ui_prod_check.mjs`**：新增 `dialog_centered_mobile`（设置页只读打开「移除账号」确认框并验证居中/视口内/`transform:none`/Esc 关闭），`settings_scopes_picker` 增加选择器居中与视口断言；真实生产 **37/37**（`docs/prod-ui-results-12.4.2.json`），`tests/ui_prod_check.py` 通过。
- **生产实测**（`docs/prod-dialog-geometry-12.4.2.json`）：360×640 与 390×844 下弹窗中心 (180, 319.99) / (195, 421.99)，与视口中心误差 ≤ 0.01px，左右边距 16px，`transform: none`，无横向溢出。
- **静态契约与单元测试**：`tests/ui_v12.py` 19/19、`tests/receipts.py` 29/29、`cargo test -p acumen-host` 29 passed / 0 failed / 6 ignored、`tests/ui_prod_check.py` 通过。
- **截图**：`docs/screenshots/v1242/`（dialog-360-light、dialog-390-dark、dialog-1280-light、dismiss-all-toast、picker-360/390/1280、palette-390/1280、toast-390/1280、batch-390/1280、logjump-390/1280、prod-dialog-360/390）。
- **云端与发布**：`docs/cloud-verify-12.4.2.json`、`docs/release-12.4.2.json`、`docs/production-12.4.2.json`。

## 5. 回退

- 生产：`~/acumen/backups/architecture-upgrade-20261229T131236Z` 内 `acumen.previous` 与 `console.previous` 覆盖回 `~/acumen/bin/acumen`、`~/acumen/resources/console` 后 `sv restart acumen`；
- 云端：保留 `console/12.4.0`、`core/12.4.0` 与 TUF v59 metadata，`latest.json` 回指 12.4.0 即可。
