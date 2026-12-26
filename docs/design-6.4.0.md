# 知微 6.4.0 设计说明：GLES 鉴权恢复与「克制」控制台精修

## 0. 现象 → 根因 → 方案

### 0.1 GLES 完全不轮询、新单与 PDF/打印包不推送

用户反馈：刚有单子，但王师傅没收到推送，PDF 推送逻辑也没动静。

根因链路（已用生产现场复现并验证）：

1. 远天排序台的机器人接口**一直要求 Bearer 令牌**：`GET /api/inbox` 无令牌返回 `401 {"error":"机器人访问令牌无效"}`；`POST/GET /api/pdf/{id}` 与 `GET /api/sort-guide/...` 同样要求机器人 Bearer（或网页同源标记）。用站点 `secret.toml` 的 `api_token` 访问 `api/inbox` 立即返回 200（82 条事件、0 条 pending）。
2. 6.3.0 的 GLES 2.2.0 误判「站点无需令牌」，把 `Config.access_token`、manifest 字段、面板表单、Bearer 请求头与调度门禁一起删掉，并在 6.3.0 生产升级时从 `config.toml` 移除了令牌。
3. 01:15:24 生产热切到 2.2.0 后，每 10 秒的 `tick` 都在 `read_inbox` 处收到 401 并返回错误；但 `on_job` 把错误包在 `Ok({"ok": false, "errors": [...]})` 里，宿主外层仍把任务记为 `job ... done in ~90 ms`，插件又没有写日志，于是控制台/插件日志看起来「正常轮询」，实际完全没有拉收件箱、新单卡、原版 PDF 与 15 秒后的打印包。
4. 生产状态文件里 `王师傅` 路由在 01:15 已排入 `pending_pack.dirty=true / due=01:15:52`，但由于 `tick_inner` 在 `read_inbox` 就失败、`drain` 永远不会被提交，所以连之前排队的打印包也没有继续合并/补发；同时 01:20、01:33、01:35 的 6 张新单全部漏推。

6.4.0 / GLES 2.3.0 修复：

- 恢复 `access_token`（`kind=secret`，只写不读）与面板「只读令牌」字段；留空表示沿用宿主已保存值，保存/overview 从不回显明文。`token_set` 只暴露是否已设置。
- 所有站点请求统一走 `auth_header()`：收件箱、`api/status`、`api/summary`、`api/report`、`api/sort-guide`、`api/pdf` 全部携带 `Authorization: Bearer <token>`；缺失令牌或格式非法在发请求前就给出中文原因。
- HTTP 错误保留状态码 + 站点 `error/message` 详情，401/403 明确提示「站点拒绝了只读令牌（HTTP 401）：…」；面板健康检查在未配置令牌时直接显示「未设置令牌」。
- 轮询级失败以「同原因 5 分钟内只记一条 warn，恢复时记一条 info」写入插件日志，避免静默与刷屏；`on_job` 的错误结果继续保留在任务结果中供面板/回执查看。
- 配置校验拒绝含空白、换行或非 ASCII 的令牌；测试 mock 与真实站点同口径强制执行 Bearer，并覆盖无令牌、错误令牌、清空/恢复令牌、留空保留、PDF/架位速查请求头、错误日志可见性。
- 恢复鉴权后，生产下一次 tick 会补推漏掉的订单并触发 `drain`：原版 PDF 单发与打印包合并/推送回到正常链路。

### 0.2 控制台 6.4「克制」精修

| 改动 | 设计要点 | 实测 |
| --- | --- | --- |
| 移除侧栏抽屉 | 底部 Dock 已覆盖全部主页面，设置内新增「工具与记录」8 入口（更新、恢复、日志、全部配置、审计、备份、迁移、安装本地包）；顶栏去掉菜单键，首页右滑环绕到设置页，页面手势不再打开/关闭抽屉；删除抽屉 DOM/CSS/JS 状态与 Alt+M | `ui_refine_e2e` 28/28；无横向溢出；焦点环不落空 |
| 底部导航纯合成器胶囊 | 滚动收缩只缩放整条 Dock（`scale(.9)`），胶囊随容器缩放；切换时只做 transform 位移，拖动缓存布局指标避免每帧 `getBoundingClientRect`，远跳位移时长按距离 200–320ms 单调无回弹 | 远跳无过冲/不倒退，拖动胶囊始终居中在激活项内，帧间隔中位 16.9ms |
| 筛选去重计数 | 功能页只保留顶部一个总数徽标（`N 项`），移除页签/分组/每个 chip 的重复计数；用途与快速筛选改为换行胶囊，排序与清除移到筛选面板底部 | 28 项列表单点计数准确，原位切换不重建节点、清除筛选隐藏 |
| 设置减负 | 系统设置不再编辑 `instance_name`（后端字段保留兼容 CLI/迁移用例）；前缀标题与计数同一行 | 设置页无实例名称字段，前缀仍可管理 |
| 令牌与触控 | GLES 面板恢复只读令牌输入（`autocomplete=new-password`、错误态、Bearer/api_token 提示）；`.recent-chip` 恢复 44px 触控 | 设置脚本 38/38，触摸 20/20，对比度 46 状态 0 违规 |

## 1. 规范与边界

- 安全：`access_token` 属于 host secret 合并语义，控制台只返回 `********` 或不返回；GLES 面板 `overview` 只返回 `token_set`，保存草稿空值会移除键而不是把空串写回；错误文案不包含令牌本身。
- 可用性：令牌失效时健康检查/轮询结果/插件日志三处都能看到明确原因；修复令牌后无需重启，配置热更新重排 `watch` 并继续补发积压纸单与打印包。
- 无障碍：控制台无侧栏后主页面仍然 5 等分 Dock，目标 ≥44px；筛选/设置工具/GLES 标签与选择器保持原有 44px 与对比度约束。
- 工程：`res/console-src/` 仍是唯一前端源，`node scripts/build_console.mjs` 产出压缩资源；`res/console-src/refine.css` 作为最后加载的精修层；Service Worker 缓存版本升到 `acumen-console-6.4.0`。

## 2. 验收与证据

- GLES：`cargo test -p acumen-gles` 63 passed / 5 ignored；`tests/gles.py` **148/148**（新增令牌缺失/错误/恢复/日志、Authorization 全请求、配置校验等）；`tests/features.py` 62/62；`tests/plugins.py` 306/306。
- 控制台：`ui_refine_e2e` **28/28**（`docs/refine-6.4.0.json`）；`ui_v6_e2e` **19/19**；`ui_contrast_v6` **46 状态 0 违规**；`ui_settings_gles_e2e` **38/38**；`ui_gles_touch` **20/20**；`tests/console_pro.py` **86/86**。
- 生产现场：6.3.0 下无令牌请求 `api/inbox` 返回 401，带旧 `api_token` 返回 200；升级 6.4.0 并恢复令牌后，生产 `王师傅` 路由收到 01:20–01:35 漏单卡片、原版 PDF 与补合并打印包。
