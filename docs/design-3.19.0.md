# 知微 3.19.0 设计说明：账号身份、范围选择、M3E 配置与「懂你」交互

## 0. 最终结果（用户问题 → 根因 → 验收）

| 用户反馈 | 根因 | 3.19.0 结果 |
| --- | --- | --- |
| 首页机器人账号 QQ 行不与下方微信左对齐，右边在线状态不齐 | 旧 `.account-row` 用 `flex` + 自适应内容宽度，标题长度不同使行宽 353/403px、状态右缘相差 49.8px；`text-align:center` 继承自列表样式 | 改为 CSS Grid 三列 `avatar / copy / state` 的整宽行，固定 `minmax(0,1fr)` 与 `justify-items:start`；实测两行宽 348px、左 21px、右 369px、状态右缘 361px，离散度 0px，`text-align:left` |
| 连接协议后账号没有头像 | 连接状态只有 `login_id/self_id` 等文本，Satori OP_READY 的 `user.avatar` 未进入连接快照；前端也没有头像组件 | 宿主在 `satori.rs` 保存 `ConnectionProfile{name,nick,avatar}`，OP_READY 更新；QQ 缺头像时按号合成 `qlogo` 640 地址；新增鉴权 `/api/avatar?login_id=`（内存 6h 缓存、ETag/304、仅 `image/*` ≤3MB）。前端显示平台色环头像、真实图片与首字母兜底，加载失败隐藏图片不破版。生产两条连接头像均加载成功（QQ 17.9KB / 微信 1.7KB，缓存命中约 1ms） |
| 设置页账号区同样错位、看不出谁是谁 | 设置页把 bot 配置当普通表单，没有身份摘要；窄屏 `.bot-row` grid 自动轨道被 min-content 撑出 25px | 顶部新增「当前在线账号」身份卡（头像、`平台 · 名称`、ID/适配器/端点、在线/连接中/离线胶囊），下方 Bot 配置卡改为纵向 flex + `min-width:0`，390px 实测内部溢出 25px→0，桌面 2 列 |
| 设置页「忽略群列表」等范围配置只能手写文本，难用 | 全局/每功能白黑名单是 JSON/多行文本 textarea，用户必须知道群号与会话 ID；选会话选择器也不能选到已有范围 | 全部范围改为结构化编辑器：标签可删（带平台/类型标签）、三态筛选（全部/已限制/不限）、搜索、白/黑名单与每功能独立编辑；选择器支持「会话/群聊/好友/目标」tab、平台分段（QQ/微信/全部平台）、手动添加（先选 QQ 或微信，再选群聊/私聊）、搜索本地 40ms 防抖过滤、已选 chips 与一键移除。选完直接写回对应范围编辑器，不再手改 ID |
| 欢迎/潜水配置老结构看不懂 | 2.0.0 插件改成分组配置，旧前端把嵌套对象显示为 JSON textarea；且 schema 默认值未并入草稿导致打开就“有改动” | 前端 `proSubSchema` 按插件/分组提供中文字段、枚举分段、开关、列表/表格、按群覆盖与模板组件；欢迎 25 个模板编辑器、潜水 4 个，带变量插入 chips 与实时预览；schema 默认值并入基线，打开无脏标记、保存往返不丢字 |
| 交互不够「懂你」、不够现代 | 旧版视觉与控件未统一到 M3E 动态语义；空态/加载/错误态与键盘操作不完整 | 采用 M3 Expressive 表达型表单/分段/选择器 + 石墨纸感主题令牌；触控目标 ≥44px、键盘可达（Enter 添加、Esc/取消关闭并还原焦点）、减少动效遵循；浅/深色 13 页真实 Chromium 对比度 0 违规 |

## 1. 规范与参考

- **Material 3 Expressive（2025/2026）**：动态语义色、圆角与形状层级、分段按钮、底部/侧边 sheet、表达型大标题与紧凑信息密度；选择器采用 M3 modal bottom sheet 在移动端、桌面居中卡片；状态与平台色不单独承载含义（同时有文字/图标/`aria-label`）。参考：<https://m3.material.io/components/segmented-buttons/overview>、<https://m3.material.io/components/bottom-sheets/overview>、<https://m3.material.io/styles/color/system/overview>、<https://m3.material.io/blog/m3-expressive-motion-theming>。
- **Apple HIG**：账号/设置列表保持整宽行与一致的可点区域；直接 Manipulation（点选、分段、键盘输入），减少模式切换；选择器使用 sheet 且保留上下文与取消不产生副作用；触控目标 ≥44×44pt；状态/头像加载失败有降级占位。参考：<https://developer.apple.com/design/human-interface-guidelines/controls>、<https://developer.apple.com/design/human-interface-guidelines/inputs>、<https://developer.apple.com/design/human-interface-guidelines/motion>。
- **WCAG 2.2 AA**：文本对比度 ≥4.5:1（大号 ≥3:1），非文本图标/边框 ≥3:1；键盘焦点可见；弹层焦点进入手动输入、关闭返回触发按钮；表单控件有可读 label 或 `aria-label`；状态不只用颜色；支持 200% 字号不产生页面横向滚动（移动端 390px、桌面 1280px 均核验）。平台色标签已从浅底浅字修正为深色可读对：QQ `#173f6a` / `#0b4d33`（浅色底），暗色主题随令牌切换。
- **现有项目约束**：沿用 3.17/3.18 的「石墨 · 纸感」`--zw-*` 与 `--md-sys-color-*` 令牌，不新增散落色值；所有列表/卡片统一使用语义令牌、hairline 与圆角。

## 2. 设计选项对比（真实 Chromium 实测）

数据源：`docs/console-design-options-3.19.0.json`，样张：`docs/screenshots/v319/`、`.work/design-shots/`。

### 2.1 首页机器人账号行（390px）

| 方案 | 结构 | 实测 | 结论 |
| --- | --- | --- | --- |
| A 旧版 shrink-center | `inline-flex; width:auto; margin:auto` + 居中文本，头像 29px | 两行宽 353.4 / 403.2px（差 49.8px），右缘/状态右缘差 49.8px，`text-align:center` | 否；内容宽度决定行宽，不可能齐 |
| **B 整宽三列 Grid + 平台头像（采用）** | `.accounts-card` 分隔线列表，行 `grid: 42px minmax(0,1fr) auto`，左对齐，状态靠右，平台色环 42px 头像 + `平台 · 名称` / `ID · 适配器 · 端点` | 两行 348×56px；左 21、右 369、状态右缘 361；宽/右/头像/复制块离散度均 0px；标题左 77px；头像 42px；触控高 56px | **采用**；信息密度高，扫读快，深浅色与 1280 桌面均稳定，空态同构 |
| C 两列 tiles | 2 列卡片，每行 170×144px | 右缘 191/369 差 178px，行高 144px，首屏占位大 | 否；账号数少时浪费垂直空间，状态更难对齐 |

### 2.2 范围选择器（移动端 390px）

| 方案 | 结构 | 实测/体验 | 结论 |
| --- | --- | --- | --- |
| A 旧版多行 textarea + 知道 ID 手写 | 文本输入，无法从已有会话选 | 必须人工知道群号/会话 ID；添加微信群 2 步但易错；不支持适配器选择与列表勾选 | 否；认知负担最高 |
| **B 底部 Sheet：目录 + 平台分段 + 手动添加（采用）** | 顶部搜索 + 平台分段（QQ/微信/全部平台）+ 会话/群聊/好友/目标 tab + 已选 chips + 手动添加区（QQ/微信，群聊/私聊）+ 列表勾选 + 写入范围编辑器 | 手动区高 172px、首屏 4–6 个会话可见、自动聚焦输入；本地筛选 10 项 70.6ms（含 40ms 防抖）；目录 120s 缓存、服务端预索引，最多 2000 条一次性返回；添加微信群可选适配器、无需猜 ID | **采用**；同时满足“从列表挑”和“手动加”两条路径，取消零副作用（表单不脏） |
| C 只有平台分段、无手动添加 | 纯目录列表 | 目录里没有的新群/新好友无法添加；用户仍要回旧入口 | 否；覆盖不了冷启动/隐私目录缺失场景 |

### 2.3 配置弹层信息结构

- 旧：嵌套表对象落入通用 JSON textarea；用户看不懂键名，打开即 40 个 dirty 标记（默认值与已保存值比较方式不一致）。
- 新：按 feature 的 `scSubSchema` 生成中文 section；欢迎/潜水用模板卡片（多个模板逐个编辑、变量 chips 点击插入、实时预览），每群覆盖用键值表；`proSchemaMergedConfig` 将 manifest 默认值并入 draft 基线，打开 dirty=0，保存仅提交改动键；旧平铺键从“额外键”中隐藏但保留读写兼容（`config.rs` 兼容层）。
- 结果：欢迎配置 25 个模板、潜水 4 个模板；真实保存往返写入 `config.toml`，无默认脏标记、无字段错误、无横向溢出。

## 3. 视觉与交互细节

### 3.1 账号身份区

- **首页**：机器人账号成为整宽列表卡片；每行点击进入「设置 → 连接」；平台色环与首字母兜底（QQ 蓝、微信绿）；加载中/失败只隐藏图片保留首字母，不产生破图；空态显示「还没有连接账号」+ 说明 + 「未连接」胶囊。
- **设置页**：顶部实时账号卡与下方 bot 配置卡分离；账号卡展示真实头像、`平台 · 名称`、ID/适配器/端点、状态胶囊与「重连全部」；bot 配置卡用品牌头像/平台猜测/接入地址/token 状态，窄屏自动换行且内部零横向溢出。
- **状态语义**：`在线`（`online && events_live`，绿色 `on`）、`连接中`（只有一项为真，`linking` 琥珀）、`离线`（灰）；状态同时有文字、圆点与 `aria-label`，不只靠颜色。

### 3.2 范围编辑器与选择器

- **三态筛选**：全部/已限制/不限，配合文本搜索（名称、ID、平台、kind 归一化）；筛选只作用于 DOM，不重建输入焦点。
- **范围标签**：每个条目是带平台/类型小标签的可删 chip，标签显示人类可读名称（通过 `/api/directory` 索引解析），原始值保底；清空按钮与逐项删除均有确认/撤销路径。
- **选择器**：
  - 打开后自动聚焦手动输入，移动端 sheet 高度不超出视口；Esc/取消关闭并回焦；背景滚动锁。
  - 平台分段 QQ/微信/全部平台与列表平台筛选同步；手动添加先选适配器（QQ/微信）再选群聊/私聊，输入 Enter 即添加；重复项去重、格式错误在手动区就地提示。
  - 顶部 tab：会话（按平台/类型混合）、群聊、好友、目标；已选 chips 可逐个移除；勾选列表项与手动项共用同一规范值（`platform:kind:id`），提交时由 `scopeValueInfo` 转成宿主 `scope_entry_matches` 可识别的规范格式，保存写回对应 feature 的黑/白名单。
  - 目录加载前有骨架/空提示；加载失败保留手动添加可用；本地筛选 40ms 防抖避免 143+ 项卡顿。
- **无障碍**：所有按钮/输入可键盘操作，弹层 `role=dialog aria-modal=true`，焦点环使用主题 focus ring；触控目标最小 44px（选择器内复选框虽然视觉 22px，但整行 label 为 56px 可点区域，验收脚本排除原始 checkbox 后最小 44px）。

### 3.3 动效与「懂你」

- 延续 M3E 短时长与可打断：sheet 进入/退出用 220ms 表达型缓动，底部滑入 + 背景淡入；列表选择即时反馈（chip 弹入），搜索结果不重排页面；`prefers-reduced-motion: reduce` 时移除位移/缩放只保留透明度或直切。
- 预测性行为：手动添加完成后保持焦点在输入框、清空输入并更新计数，可连续添加；取消/关闭不写入草稿，不触发未保存拦截；选择器切换平台保留搜索词与已选；设置范围筛选后切换 tab 返回仍保留上下文；配置弹层关闭若未保存走既有三选确认（取消/放弃/保存并关闭）。

## 4. 实现要点

- **宿主** `crates/host/src/satori.rs`：`ConnectionProfile` 在 login payload 与 OP_READY 更新；`profile_from_login` 兼容 `user.name/user.nick/user.avatar` 与顶层字段，数字 QQ 号补 `qlogo` 地址；连接 snapshot 输出 `name/nick/avatar`。
- **宿主** `crates/host/src/console.rs`：`/api/avatar` 鉴权、缓存、ETag/304、上游超时 8s、仅图片 ≤3MB；`/api/directory` 预索引归一化 `hay`，目录缓存 120s，`limit` 上限放宽到 2000。
- **宿主** `crates/host/src/config.rs`：`GlobalFilter::allows_target(platform, group_id)` 与 `scope_entry_matches` 支持 `platform:group|private:id`、`group:id`、裸 ID、别名 `qq↔red`/`wx↔wechat`；`ChannelPolicy::allows_scoped` 白名单只约束群、黑名单作用于全部（群+私聊）；pipeline/receipts/index 调用方全部切换。
- **前端** `res/console/{workspace.js,app.js,ui.css,editor.css}`：账号组件、实时账号卡、范围编辑器、选择器重构、目录索引/缓存、schema 中文字段与模板组件、defaults 基线与嵌套 dirty、焦点与无障碍属性。
- **配置兼容**：welcome/lurker 2.0.0 配置结构升级，旧平铺键保留读取（只有新字段仍为默认时回退旧值），生产升级后旧配置不丢；生产实例原 welcome/lurker 为禁用默认配置，升级后配置校验通过。

## 5. 验证与性能证据

- `cargo test --locked --offline --workspace`：全部通过（host 59、welcome 6、lurker 7、其余历史目标全部 0 失败；5+7 ignored 为历史标记）。
- `tests/config_truth.py` 17/17；`tests/plugins.py` 303/303；`tests/features.py` 61/61；`tests/v1_restore.py` 65/65；`tests/console.py` 通过；`tests/console_pro.py` 69/69。
- `scripts/ui_experience_e2e.mjs`（夹具）25/25；`scripts/ui_accounts_scope_e2e.mjs`（夹具）20/20、生产只读 20/20；`scripts/ui_prod_check.mjs` 生产只读 28/28；真实 Chromium 对比度 13 页 × 浅/深色 **0 违规**（`docs/console-contrast-3.19.0.json`）。
- 在线活跃查询：`message_activity` 日桶 + 覆盖索引，240 万消息/300 用户/60 天，旧 SQL 810.64ms → 新 7.73ms = **104.9×**（`docs/activity-bench-3.19.0.json`）；覆盖索引同时服务潜水扫描与复核。
- 头像：生产双连接真实头像加载成功；缓存命中约 1ms、条件请求 304 约 1ms（`docs/avatar-cache-prod-3.19.0.json`）；目录服务端索引 120s 缓存，本地选择器筛选 10 项含防抖 70.6ms。
