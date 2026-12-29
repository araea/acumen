# GLES 仓库插件（gles 2.3.0，宿主 6.4.0）

> 2.3.0（2026-12-27，宿主 6.4.0）：**恢复并加固远天站点机器人只读令牌鉴权**——6.3.0 误判「站点无需令牌」导致收件箱、架位速查、纸单全部 401、插件静默不轮询；2.3.0 恢复 `Config.access_token`（secret，只写不读）、面板「只读令牌」字段、所有站点请求的 `Authorization: Bearer`、缺失/401/格式错误的面板健康检查与插件日志（相同失败 5 分钟内只记一条 warn，恢复记一条 info）；配置校验拒绝空白/换行/非 ASCII 令牌，保存留空保留已有令牌；修正日志与 `tick` 结果可解释，补推漏单/PDF/打印包。验收：`cargo test -p acumen-gles` 63 passed/5 ignored；`tests/gles.py` **148/148**（含无令牌/错误令牌/清空恢复/全请求 Authorization/PDF 与速查鉴权）；`tests/features.py` 62/62、`tests/plugins.py` 306/306；`ui_settings_gles_e2e` 38/38、`ui_gles_touch` 20/20、`ui_contrast_v6` 46 状态 0 违规；`docs/design-6.4.0.md`、`docs/GLES.md`。

> 2.2.0（2026-12-27，宿主 6.3.0；其中「站点无需令牌」已于 2.3.0 纠正）：**移除只读令牌 + 推送台全面重做 + 配置单一入口**——站点所有请求不再携带 `Authorization`，`Config.access_token`、健康门禁/调度门禁、表单字段、`token_set` 输出与旧键一并清理（保存时顺手删除遗留 `access_token`）。控制台 manifest 面板声明 `manages_config: true`，宿主不再重复渲染 23 个配置字段，只保留单入口说明卡与 80dvh 面板 iframe。推送台改为 5 标签页（总览/订阅与接收人/站点与推送/认领与查找/预览试发）+ 单层 sticky appbar（标题行与标签栏一体，滚动重叠 0px）；订阅组卡片含实时摘要、可读接收人卡片（平台徽标/备注/显式 ID/启停/打印包偏好/编辑）、四来源接收人选择器（最近会话/通讯录/群成员/手动填写）、可折叠筛选摘要与内联自定义添加、周期时刻芯片、删除与放弃撤销 toast、分段控件。验收：`cargo test -p acumen-gles` 61 passed/5 ignored；`tests/gles.py` **135/135**（新增无令牌请求头断言/页面无令牌字段/选择器布局等）；`ui_settings_gles_e2e` **38/38**、`ui_gles_touch` **20/20**、`ui_contrast_v6` **44 状态 0 违规**；`docs/design-6.3.0.md`、`docs/GLES.md`。

> 2.1.0（2026-12-27，宿主 6.1.0）：**新增「单页排序单自动两份」开关（默认开启）**——排序单 PDF 解析后只有 1 页时，打印包、单份直发与「附原版纸单 PDF」新单附件都自动排成 2 份，保证尚未发运的单子至少有两张可撕；已配置 `print_copies` 为 2–5 份时以配置为准不叠加，多页排序单与看板件配送单保持原份数。打印包内容指纹、包名（`…单页×2…`）、清单 `packs[].single_page_two` 与回执文案同步记录小页规则；单页检测只解析候选排序单一次，配送单跳过解析。测试：`cargo test -p acumen-gles` **61 passed / 5 ignored**（新增单页/多页/配送单/单份直发与页数辅助断言）、`tests/gles.py` **131/131**（新增单页自动两份 4 页包、清单规则与开关持久化）；面板开关位于「纸单与打印包」，配置键 `print_single_page_two`。

> 2.0.1（2026-12-27，宿主 6.1.0）：**彻底移除旧版兼容并升级 M3E 推送台**（2.0.0 发布构建后清理 PDF 下载函数残留 GET 分支，行为仅 POST）——删除 `Config.target` 旧版单目标与 `subscriptions` 回退、旧格式/主题/类型别名、旧 `wechat.json` 单对象迁移、`seen` 元组/ `pdf_on`/`packed_deliveries`、缺失文件 `legacy_copies` 重发、PDF GET 回退、`gles_panel` 与旧 action 别名、`ACUMEN2_ALLOW_PRIVATE_HTTP`；只保留显式平台目标、canonical `image|text|both` / `auto|light|dark` / `board|delivery` 与当前 Registry；新增石墨纸感 M3E 页面（亮 `#f3f1ec`/`#4b525b`、暗 `#121314`/`#c3c8d1`，sticky 顶部/focus 显示的区域跳转/连接·报告·纸单子分区/显式目标占位符/未保存计数与可恢复的「放弃修改」/移动端单行吸底栏）；面板动作仅 `overview/health/preview/poll_now/test_send/claim_create/claims/claim_cancel/directory/recent/members/save`；单测 61 通过、`tests/gles.py` 131/131、触摸 12/12；包体 6,078,168→4,656,828 B（-23.4%）；生产配置与状态遗留键已清理。
>

> 1.1.0（2026-12-26，宿主 4.0.0）：显式平台目标与生命周期收敛——`target` / `subscriptions[].recipients[].target` 必须显式写 `平台:group:ID` 或 `平台:private:ID`；命令路由按配置平台收敛，目标解析统一走 SDK `Target`，不再按 `wxid_`/群号形状猜平台或隐式跨账号回退；定时 `watch` 显式继承目标参数；生产配置与 `wechat.json` 路由键已迁移为 `wechat:private:…|||` / `wechat:group:…|||`；完整保留 1.0.11 排序架件别视觉升级。
>
> 1.0.11（2026-12-26）：新单速递架位格件别视觉升级——黑色基础版与黑色杠P 不再靠读「黑P」文本区分：杠P 改为暖橙信号色（新增 `--md-variant-p` 语义色，亮 6.73:1 / 暗 7.47:1）的切角 P 标 + 斜纹底 + 12px 实色角标 + 漆名斜纹样块，基础版保持中性格底与实色漆名条；试装改为紫调虚线框 + 试标；去掉远天漆名短标末尾重复的 P/试 后缀（黑P→黑、科技品红试→科技品红），密格不再挤占漆名宽度；架位标题栏新增只在本单含件别时出现的「基础 / P 杠P / 试 试装」图例；订单明细、件别汇总与架位格统一同一套杠P 信号色；新增 `rack-variants` 深浅样张与 Chromium 16/16 回归（含 P 标尺寸/对比度/不重叠/切角纹样校验），`docs/screenshots/gles-rack-variants-{light,dark}.png`。
>
> 1.0.10（2026-12-26）：卡片 HTML 的 body 使用当前主题画布底色并传播到整页画布，修复宿主整页截图按 ceil 高度截取时最下方出现一条细白边（浅色/深色一致）；卡片版式与数据不变。
>
> 1.0.9（2026-12-25）：门号水印改为 0.55 深灰并插在原页内容流之前（页面底层），原文字、表格线、料车地址与条码后画在最上层，清晰可见且绝不遮挡文本，也不依赖透明度压平；门号规则与移除打印包速查不变。
> 1.0.8（2026-12-25）：合并打印包移除黑白 A4 排序速查，改为在每份排序单 PDF 的零件汇总页叠加旋转 32°、0.84 浅灰的矢量「几号门」水印（路径叠加不嵌入字体、不栅格化；雾灯与配送单跳过，轮眉后段 11 号门、前轮眉前段 21 号门、其余 4 号门）；单份直发也发送带水印副本，原纸单目录与索引不变。新单彩色架位速查与统计排序速查保持不变。
> 1.0.6（2026-12-24）：推送卡片视觉与可读性升级——架位格按远天短码规则取末七位（完整料号留在明细与 title），混合/非 ASCII 超长料号用省略号兜底并保留全码；末尾空排折叠为「其余 N 排 · M 格空位未画」；漆色名改为实色色块+高对比深/浅墨字，格底回归中性纸面，is-other 不再降透明度；冰岛灰 #93a1ad、科技灰 #4c5f6e、瓦当绿 #2f7358 等色板拉开明度/彩度并保持语义，深色下补充块面描边；订单明细统一行高与首行基线、料号列加宽避免杠P 换行，漆色胶囊统一为实色块（杠P 方形斜纹点+主色边、试装菱形点+虚线边），统计卡事实并为单面板、构成条补百分比、去掉重复供应商胶囊/组头徽标/行级待出库药丸，页脚去掉孤立分隔点；新增 tests/gles_cards.py 与 scripts/ui_gles_cards.mjs，真实 Chromium 校验 14/14 页（16/13 列密架、混放长码、统计速查、订单与全色矩阵，深浅主题）边界/换行/对比度/行对齐全过；样张 docs/screenshots/gles-*.png、结果 docs/gles-card-results.json。

> 1.0.4（2026-12-24）：排序速查雾灯架密格修复——16/13 列格子改为三行（槽位 / 色名 / 短码），行高 1.35 留足字形上下沿，去掉色名 nowrap 裁切并允许长色名换行；杠P/试装不再往色名后追加字符，改右上角 `P`/`试` 小徽标（隐藏窄架格内原 `.rk-tag::after`）；格子 min-height 由 31px 提到 44px、padding 2px；亮/暗主题 Chromium DOM 边界实测 16 列 41 格与 13 列 33 格全部无标签/短码越界或滚动溢出；新增单测 `dense_rack_css_keeps_long_paint_names_and_badges_inside_cells` 与 `render_rack_guide_samples`。
> 1.0.3（2026-12-24）：推送台面板换石墨原色素雅主题（亮 #F7F8F9/#3D5A6C、暗 #101416/#A6C8DC），触控目标统一 ≥44px、输入 16px 防聚焦缩放、viewport-fit=cover 与 safe-area 底部留白；scripts/ui_gles_touch.mjs 做移动端真实触摸冒烟（chip 切换/开关/自检/深浅色/无横向溢出）；超大打印包上限提升到 2000 页、384 MB 输出、128 MB 源文件合计（单份 96 MB），新增 2000 页合并单测；tests/v3_gles 新增 170 单 ×5 份 = 850 页含速查大包与 24 条状态指令并发测试，127/127 通过。
> 1.0.2（2026-12-24）：统计卡片「排序速查」标注待出库——Card 解析顶层 pending 与站点 ranges/suppliers 的 pending 拆分；有待出库单时显示黄色 warning 提示条（警示图标、左侧 warn 条、「待出库 N 板 · 尚未排完」）及部位/供应商行待出库胶囊，0 时安静不显示；无序号区间但未排完时仍显示速查区域提示。站点 17.2.3 扩展 `summary_state`/`_summary_ranges` 拆分口径（按视图待出库单、共板各供应商计入、筛选后收窄）。
> 3.2.2（2026-12-23）：看板件配送单同一 `delivery:<id>` 只提醒一次（发货状态、ship_unknown、编号后缀补全不再重发）；整页截图按正文实际高度出图，短卡片底部不再按 600px 视口留白；仅 Android Termux 必保。
> 3.2.1（2026-12-23）：新单速递按远天 \`/api/sort-guide?format=json\` 附彩色架位速查（漆色浅底与色条、本单描边、混放映射，取不到时照常出图）；漆色圆点与文字光学对齐；班次结算统计卡片最前增加「排序速查」区间表（各部位/供应商单量、序量与昨日/今日序号区间）；打印包黑白 A4 排序速查改放包首；面板开关文案同步。测试随 3.2.2 增至 122 项全过。

远天排序台 → 微信推送、纸单共享目录与打印包、交班/周期统计、控制台面板的完整 v3 实现。
自 3.2.0 起与 1.x 版 GLES（约 13.8k 行）业务对齐，并补齐宿主能力与后台任务化。

> 维护口径（2026-12-23 起）：只强制维护 Android Termux（`android/aarch64/termux`）与生产 `~/dev/acumen3`、TUF Android 目标；桌面平台可构建/可发但不要求逐版补齐或验收。

## 1. 数据与配置（2.3.0 最新口径，无历史兼容）

- 状态文件：`<插件数据目录>/wechat.json` 只接受当前 `Registry { site, routes }` 结构（路由键 `平台:类型:ID|||供应商|部位|类型列表`，`seen` 为 `{created,digest,rev}`），不再读取旧单 `Delivery`、旧 `seen` 元组、`pdf_on` 或 `packed_deliveries`；`claims.json`（认领码，15 分钟有效）。
- 配置：`enabled/site_url/access_token/subscriptions/reminders_enabled/shift_report_enabled/period_report_enabled/period_times/report_gap_minutes/pdf_attachments/pdf_keep_days/print_pack/print_pack_push/print_copies/print_single_page_two/print_pack_delay/phone_notifications/push_format/report_format/summary_image/summary_theme/summary_scale/command_scope/poll_seconds`。`access_token` 是站点 `secret.toml` 的 `api_token`（secret），所有站点接口带 `Authorization: Bearer`；留空保存沿用旧值。**没有 `target` 单目标键**：每位接收人 `subscriptions[].recipients[].target` 必须显式写 `平台:group:ID` 或 `平台:private:ID`（如 `wechat:group:…@chatroom`、`wechat:private:wxid_…`、`red:group:…`），组级 `target` 与空接收人直接校验失败；`kinds` 仅 `board`/`delivery`；`push_format/report_format` 仅 `image|text|both`；`summary_theme` 仅 `auto|light|dark`。接收人可覆盖 `print_pack`；`shift`、`suppliers/parts` 筛选、格式与主题覆盖按订阅组生效。
- 纸单目录：`$EXTERNAL_STORAGE/Download/知微纸单`（默认 `/storage/emulated/0/Download/知微纸单`；`ACUMEN_DOWNLOAD_DIR` 可覆盖，供测试/回放）。月份目录 `YYYY-MM/<站点规范文件名>.pdf`，打印包目录 `打印包/`，索引 `.zhimei-paper-index.json`（v2 结构：`papers` + `packs` + `pdf_keep_days`），打印状态只读 App 写入的 `.zhimei-print-state.json`（v1；mtime/size 或 sha256 核对）。绝不改应用状态文件与用户纸单。
- 站点下载只走 `POST api/pdf/{id}`（携带 Bearer 令牌，不再回退 GET）。指令：`排序统计|排序汇总 [本班|白班|夜班|周期|上周期] [全文]`、`排序状态|排序自检`、`排序绑定|排序认领 <码>`、`排序打印|排序合并|排序打包 [新|未打印|全部|补打|上次|状态] [排序单|配送单]`；支持全角 `！` 前缀与整词边界。

## 2. 后台任务与幂等

- 定时轮询事件只提交宿主 `tick` job；纸单下载/补发与打印包归拢由 `drain` job 执行；所有指令（含合并打印包）在独立 `command` job 执行，不阻塞同群消息主链。
- `tick` 每轮：读收件箱（ETag/304、短版判断）→ 交班摘要 → 周期报告（07:00–12:00 槽、北京时间、30 分钟补发窗口、`report_gap_minutes` 间隔与槽键幂等）→ 订阅路由/指纹/rev 去重（每轮最多 8 个新事件，余下置 retry）→ 逐订阅推送（`image/text/both`，图失败/超时自动回退文字；图成功不再补重复文字）→ 待齐看板手机通知 → 手机通知新单/待齐 → 待发纸单与防抖打印包 → 提交 `drain`。
- 发送统一带稳定 `op_id`（新单事件、报告槽、PDF id+digest、打包名、指令消息 id），宿主回执幂等；明确失败（429/503、连接失败等）回滚 `seen` 并重试，回执不明确按已发处理不重复。
- 纸单与打印包：`api/pdf/{id}` POST（兼容 GET 回退）；`api/sort-guide/{ids}` GET；校验 `%PDF-`/`%%EOF`/大小、原子写盘（同目录临时文件 + fsync + rename）、文件不变不重写；配送单转 A4 竖版（100×70 mm 标签保持原尺寸贴 2×4 左上格，矢量条码不变）；合并时按 `print_copies`（配送单恒 1 份）、`print_single_page_two`（仅 1 页的排序单自动补到至少 2 份）与门号规则在零件汇总页叠加 0.55 深灰矢量背景水印（插在原内容流之前，不遮挡文字；不附速查页），并按 `print_pack_delay`、`print_pack_push` 生成/复用/补发/回收旧包；打印包写入后校验页数并以内容指纹命名，同内容复用不重复推送。单份直发与「附原版纸单 PDF」附件同样遵守单页自动两份，共享目录里的原版纸单与索引不变。
- 清理：每 6 小时最多一次，仅删「超过 `pdf_keep_days` + App 已核对出纸（mtime/size 匹配、非 manual_unprinted）+ 不在预览 pin」的纸单与全部成员已打印的打印包；状态文件缺失/损坏/未知版本一律不删；`0` 不自动清理。打印包与纸单索引、保留天数同步写入供 App 显示。

## 3. 控制台面板

- `gles_console` 为 M3E 资源页（`res/gles.html`，CSP 仅自身连接）；数据与动作仍可由面板 API 读取：概览（配置、订阅、建议供应商/部位、下一次报告、运行状态、认领码）、`health`、`preview`（按筛选现出卡片图，base64 返回，仅回控制台）、`test_send`（按目标/筛选/主题/形式试发）、`claim_create/claims/claim_cancel`、`directory/recent/members`（经宿主 `satori_read` 读微信连接）、`save`（完整校验与归一，返回可提交配置）。
- 保存路径：资源页先调 `save` 校验，再走宿主 `POST /api/plugins/gles/config`（console token、合并写入、热加载）；所有面板动作写审计 `panel:gles_console:<action>`。站点需要机器人只读令牌（Bearer）；面板为唯一配置入口（`manages_config: true`），控制台不再重复渲染配置表单。

## 4. 宿主能力（3.2.0 引入；4.0.0 已收拢到 `acumen-contract` / `auth` / `bus` / `outbox` 等边界 crate）

- 4.0.0 起 GLES 只通过 SDK 显式目标与插件协议交互；宿主统一校验平台/目标/登录绑定，禁止形状猜平台与隐式跨账号回退；下列 3.2.0 契约字段保留，但具体路由由边界 crate 实现。
- `satori_logins` 与 `directory_query`（权限 `satori_read`，只读：联系搜索/最近会话/群成员，按微信连接路由）；`send_message/send_file` 支持显式 `login_id`（`broadcast` 权限，回执归属正确登录）、`strict_http_failure`（429/503 按明确失败可同幂等键重试）；失败回执行复用重试。
- `schedule_set` 可绑定 `login_id`；调度器在微信目标（`wxid_`/``chatroom`）无绑定登录时优先微信在线连接。
- `screenshot` 整页支持 `format=jpeg`/`quality`、倍率 1–4、像素预算环境覆盖；`http_download` 支持 POST/body；命令解析支持全角前缀与 ` 显示名后的整词命令。
- SDK 新增 `Plugin::on_config_changed` 钩子（配置热更新后重排定时任务）；资源面板 GET 同时返回插件 `panel_get` 数据（未启用/失败时降级空对象）。

## 5. 验收与证据

- `tests/gles.py` 148 项（2.3.0 新增令牌鉴权恢复/缺失/错误/清空恢复/日志与全请求 Authorization 等用例）：隔离宿主 + mock 站点 + 双 mock-satori（微信主/QQ 干扰，显式验证只走微信登录、QQ 指令忽略）；覆盖配置校验/保存/secret 保留、迁移状态与认领码、旧 seen 不重发、指纹/rev、批次上限、失败重试与不明确回执不重发、全角/` 指令、认领码全生命周期、找接收人、交班/周期报告与间隔、纸单落盘/索引/配送单 A4/失败退避/重启恢复、自动打印包（7 页/×2/门号水印/幂等/旧包回收）、单页排序单自动两份（4 页/单页×2/清单规则/开关持久化）、手动打印各范围/单份直发/种文案、App 打印状态联动补打、慢 PDF 下载期间同群指令 <1s、新单图/统计图/预览图真实 Chromium 出图、图文 both、报告 image/both、延迟归拢、清理与 0 保留、审计。原始结果 `docs/gles-results.json`。
- Rust 单测 63 项 + 5 个 ignored 样张生成（配置/路由/班次/周期槽/卡片模型/架位件别视觉/纸单命名/合并/PDF 变换/索引/打印包账本/指令解析）。
- 回归：`cargo test --locked --workspace`、`tests/gles.py`、`tests/plugins.py`、其余脚本与回归；卡片视觉执行 `python3 tests/gles_cards.py`（真实 Chromium 16/16 页，含 `rack-variants` 件别对照：边界/对比度/P 标尺寸与不重叠/纹样/轴对齐）。
- 当前发布/生产：gles `2.3.0`（宿主 6.4.0，TUF v49；`docs/release-6.4.0.json`、`docs/production-6.4.0.json`）；历史发布记录保留在 `docs/RELEASE.md`。
- 发布（`docs/release-3.2.0.json`）：GitHub Actions run 51341123522 attempt 2 5/5 全过（首次 macOS 排队被取消后仅重跑失败 job）；本机用生产发布密钥重签四平台包与宿主；TUF 仓库发布时间戳/目标版本 v4，148 targets（Android 32/Linux 58/macOS 29/Windows 29）：5 个 `gles-3.2.0` 跨平台新目标，另 108 个非 Android 目标随 SDK/proto 3.2.0 重编替换；console/3.2.0 已上线，线上 metadata 与 5 个新目标字节核验一致；GitHub Release v3.2.0 资产：5 个宿主 gz、离线包/仓库/SDK tar、notes.md、SHA256SUMS-3.2.0.txt。在线 TUF 实测：演练副本回滚 gles 3.0.0 并清掉迁移遗留的 v2 更新缓存后，`update check` 拉到 timestamp/targets v4，`update apply --id gles --accept-major` 装回 3.2.0；生产同位置旧 v2 缓存（version 7，会拒绝 v4）已移至备份目录 `state-tuf-v2-cache`，CLI 与控制台 update check 均返回 v4。
- 生产升级（`docs/production-3.2.0.json`，最终核验 34/34）：先备份 config/state/packages/gles/data/plugins/gles/console 资源与 3.1.0 宿主二进制；停 `acumen3` → 安装 gles 3.2.0 + console 3.2.0 → 启动。宿主/插件 3.2.0、doctor ok、`worker_errors=[]`、双连接 online+events_live、面板（`print_copies=2`、`summary_image`、订阅 3、路由 3、资源页 39,996 字节）；升级后真实轮询持续完成 12 个 job、17 条 gles 回执 sent、无 post-upgrade 失败与插件 warn；真实新单落盘使纸单 715→724、文件 747→756（均合法 `%PDF-`），打印状态文件 SHA-256 不变，`wechat.json` routes=3 保留。升级前 3.0.0 遗留 7 条 `invalid channel_id` failed 回执（unresolved=0）保持原样。
- 生产副本升级演练（`docs/gles-rehearsal.json`，28/28）：复制生产实例（SQLite 一致性备份，站点/机器人/控制台端口改指本机 mock，纸单目录另拷）；基线 gles 3.0.0 双连接在线且 live；安装 3.2.0 重启后双连接 live、无 worker 错误、面板 overview 与配置一致（`print_copies=2`、`summary_image=true`、订阅 3、路由 3）、资源页 HTML 可读、`api/status` 健康与一次空收件箱 `poll_now` 成功且零出站；纸单索引/打印状态/715 个纸单/32 个打印包字节与 SHA-256 完全不变，`wechat.json`/`claims.json` 内容一致，升级后插件日志无 error/warn。

## 1.0.1 配送单 PDF 去重（2026-12-24）

- 线上现象：同一张看板件配送单（delivery:18891773）在 05:27 与 05:52 各推送一次同名 PDF（文件名 物产-看板件配送单-6608181454BD7-RLN261224010823-001.pdf）。核对 Satori 消息列表与生产回执：05:27:08 消息 39006、05:52:06 消息 39007，op_id 不同（digest 变化导致），同单文本卡片只推了一次。
- 根因：站点给配送单补充状态后 digest 从 90fe… 变为 8dfc…（rev 仍为 3）；watch_pdfs 的 current 判定要求 file.digest == e.digest，配送单已送达记录因此失效，重新入队并 send=true。引擎层的「delivery 只首次提醒」只拦卡片，不拦 PDF 附件。
- 修复：配送单 kind 且 pdf_done 已有该 id 时直接跳过；同时 current 对配送单只看 sent_at>0。不同类型订单（board/id）保持 digest 更新重发 PDF 的原有语义。
- 验收：tests/gles.py 新增 pdf.delivery_digest_change_no_resend，全量 123/123；cargo test -p acumen-gles 52 通过；生产热更新核验见 docs/production-3.4.4.json。发布流程见 docs/RELEASE.md（单插件增量 TUF 上传）。

## 3.2.2 修复与上线

- 配送单提醒幂等：远天 17.2.2 的 `delivery_payload` 去掉发货/未知状态与配送编号后缀等易变字段，并保留单头看板号；GLES 对同一 `delivery:<id>` 只首次提醒，之后补充状态不重发。生产备份 `~/dev/backups/acumen3-pre-3.2.2-20261223-232728` 后替换宿主二进制为 3.2.2 并安装 gles 3.2.2，doctor ok、任务正常。
- 短卡片截图：宿主 `cdp_shot` 整页高度按正文计算（不再被 600px 初始视口撑高），GLES 卡片 `min_height=1`；短卡片底部不再出现大排空白。新增 `cargo test -p acumen-host short_page_height -- --ignored` 回归（短页 <400px）。
- 发布：TUF 在 v5 基线上增量发布 `gles-3.2.2-android-aarch64-termux.apkg`，metadata v6（150 targets），公网 timestamp v6 校验通过；GitHub v3.2.2 资产含 Android 宿主与 GLES 3.2.2 包。

## 3.2.1 发布与生产

- GLES 插件 3.2.1 只更新 GLES 包：新单彩色架位速查、统计卡片排序速查区间、打印包速查前置、漆色圆点对齐。
- 生产 ~/dev/acumen3：备份 ~/dev/backups/acumen3-pre-gles-3.2.1-20261223-225958（config/state/resources/packages/gles/data/plugins/gles）；停 acumen3、安装 gles.apkg（3.2.1）并重启，宿主 3.2.0、acumen doctor ok、GLES 3.2.1 已运行，升级后日志只有 job done。
- 更新仓库：在 3.2.0 的 TUF v4 基线上发布 gles-3.2.1-android-aarch64-termux.apkg（targets/snapshot/timestamp 升到 v5，149 targets）；仅上传新增目标与 5.* 元数据，先校验 SHA-256 再原子切换 timestamp，公网回读 timestamp v5，可按 3.2.0 包回退。

## 6. 验证 / 发布 / 回退命令

```sh
# 单测与 GLES 回归（隔离，不会碰生产纸单）
cargo test --locked --workspace
python3 tests/gles.py                 # 写 docs/gles-results.json
python3 tests/features.py && python3 tests/plugins.py

# 生产升级（先备份 config/data/state 与旧包，再安装新宿主与 gles 3.2.0）
python3 scripts/build_matrix.py --profile release --out dist/acumen-v3-android-arm64
acumen install --root ~/dev/acumen3 dist/acumen-v3-android-arm64/packages/gles.apkg
# 宿主二进制：先 cp 备份 -> 替换 ~/dev/araea/acumen/target/release/acumen -> sv restart acumen3
# 回退：sv down acumen3；恢复 backup 的宿主二进制与 packages/gles/3.1.0（或旧 root 整体）后 sv up acumen3；
# 既有 2.1.1 回退见主交接文档（~/dev/acumen2 down 标记与恢复流程）。
```

- **2.4.2**：用途分类从「系统与工具」调整为「资讯与提醒」；控制台面板卡片在窄屏完整显示状态标签与说明，不再裁切。
