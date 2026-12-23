# GLES 仓库插件（3.2.0）

远天排序台 → 微信推送、纸单共享目录与打印包、交班/周期统计、控制台面板的完整 v3 实现。
自 3.2.0 起与 1.x 版 `legacy/src/plugins/gles`（约 13.8k 行）业务对齐，并补齐宿主能力与后台任务化。

## 1. 数据与兼容

- 状态文件：`<插件数据目录>/wechat.json`（与 1.x 原文件、原 `routes` 键 `target|suppliers|parts|kinds` 一致，支持旧版 `seen` 数组与单 `Delivery` 状态平滑升级）；`claims.json`（认领码，15 分钟有效）。
- 配置：沿用 1.x 全量键（`enabled/site_url/access_token/target/subscriptions/.../print_pack_delay/phone_notifications/push_format/report_format/summary_image/summary_theme/summary_scale/command_scope` 与 v3 `poll_seconds`）。订阅支持每次接收人的 `print_pack` 覆盖；`shift`、`suppliers/parts/kinds` 筛选、格式与主题覆盖均按 1.x 语义。
- 纸单目录：`$EXTERNAL_STORAGE/Download/知微纸单`（默认 `/storage/emulated/0/Download/知微纸单`；`ACUMEN_DOWNLOAD_DIR` 可覆盖，供测试/回放）。月份目录 `YYYY-MM/<站点规范文件名>.pdf`，打印包目录 `打印包/`，索引 `.zhimei-paper-index.json`（v2 结构：`papers` + `packs` + `pdf_keep_days`），打印状态只读 App 写入的 `.zhimei-print-state.json`（v1；mtime/size 或 sha256 核对）。绝不改应用状态文件与用户纸单。
- 指令与文案对齐 1.x：`排序统计|排序汇总 [本班|白班|夜班|周期|上周期] [全文]`、`排序状态|排序自检`、`排序绑定|排序认领 <码>`、`排序打印|排序合并|排序打包 [新|未打印|全部|补打|上次|状态] [排序单|配送单]`；支持全角 `！` 前缀、@ 显示名后的指令与整词边界。

## 2. 后台任务与幂等

- 定时轮询事件只提交宿主 `tick` job；纸单下载/补发与打印包归拢由 `drain` job 执行；所有指令（含合并打印包）在独立 `command` job 执行，不阻塞同群消息主链。
- `tick` 每轮：读收件箱（ETag/304、短版判断）→ 交班摘要 → 周期报告（07:00–12:00 槽、北京时间、30 分钟补发窗口、`report_gap_minutes` 间隔与槽键幂等）→ 订阅路由/指纹/rev 去重（每轮最多 8 个新事件，余下置 retry）→ 逐订阅推送（`image/text/both`，图失败/超时自动回退文字；图成功不再补重复文字）→ 待齐看板手机通知 → 手机通知新单/待齐 → 待发纸单与防抖打印包 → 提交 `drain`。
- 发送统一带稳定 `op_id`（新单事件、报告槽、PDF id+digest、打包名、指令消息 id），宿主回执幂等；明确失败（429/503、连接失败等）回滚 `seen` 并重试，回执不明确按已发处理不重复。
- 纸单与打印包：`api/pdf/{id}` POST（兼容 GET 回退）；`api/sort-guide/{ids}` GET；校验 `%PDF-`/`%%EOF`/大小、原子写盘（同目录临时文件 + fsync + rename）、文件不变不重写；配送单转 A4 竖版（100×70 mm 标签保持原尺寸贴 2×4 左上格，矢量条码不变）；按 `print_sort_guides`、`print_copies`（配送单恒 1 份）、`print_pack_delay`、`print_pack_push` 生成/复用/补发/回收旧包；打印包写入后校验页数并以内容指纹命名，同内容复用不重复推送。
- 清理：每 6 小时最多一次，仅删「超过 `pdf_keep_days` + App 已核对出纸（mtime/size 匹配、非 manual_unprinted）+ 不在预览 pin」的纸单与全部成员已打印的打印包；状态文件缺失/损坏/未知版本一律不删；`0` 不自动清理。打印包与纸单索引、保留天数同步写入供 App 显示。

## 3. 控制台面板

- `gles_console` 为 M3E 资源页（`res/gles.html`，CSP 仅自身连接）；数据与动作仍可由面板 API 读取：概览（配置、订阅、建议供应商/部位、下一次报告、运行状态、认领码）、`health`、`preview`（按筛选现出卡片图，base64 返回，仅回控制台）、`test_send`（按目标/筛选/主题/形式试发）、`claim_create/claims/claim_cancel`、`directory/recent/members`（经宿主 `satori_read` 读微信连接）、`save`（完整校验与归一，返回可提交配置）。
- 保存路径：资源页先调 `save` 校验，再走宿主 `POST /api/plugins/gles/config`（console token、合并写入、secret 留空不覆盖、热加载）；所有面板动作写审计 `panel:gles_console:<action>`。令牌只回 `token_set`，不显示不回显。

## 4. 本轮新增宿主能力（3.2.0）

- `satori_logins` 与 `directory_query`（权限 `satori_read`，只读：联系搜索/最近会话/群成员，按微信连接路由）；`send_message/send_file` 支持显式 `login_id`（`broadcast` 权限，回执归属正确登录）、`strict_http_failure`（429/503 按明确失败可同幂等键重试）；失败回执行复用重试。
- `schedule_set` 可绑定 `login_id`；调度器在微信目标（`wxid_`/`@chatroom`）无绑定登录时优先微信在线连接。
- `screenshot` 整页支持 `format=jpeg`/`quality`、倍率 1–4、像素预算环境覆盖；`http_download` 支持 POST/body；命令解析支持全角前缀与 @ 显示名后的整词命令。
- SDK 新增 `Plugin::on_config_changed` 钩子（配置热更新后重排定时任务）；资源面板 GET 同时返回插件 `panel_get` 数据（未启用/失败时降级空对象）。

## 5. 验收与证据

- `tests/v3_gles.py` 119 项：隔离宿主 + mock 站点 + 双 mock-satori（微信主/QQ 干扰，显式验证只走微信登录、QQ 指令忽略）；覆盖配置校验/保存/secret 保留、迁移状态与认领码、旧 seen 不重发、指纹/rev、批次上限、失败重试与不明确回执不重发、全角/@ 指令、认领码全生命周期、找接收人、交班/周期报告与间隔、纸单落盘/索引/配送单 A4/失败退避/重启恢复、自动打印包（8 页/×2/含速查/幂等/旧包回收）、手动打印各范围/单份直发/种文案、App 打印状态联动补打、慢 PDF 下载期间同群指令 <1s、新单图/统计图/预览图真实 Chromium 出图、图文 both、报告 image/both、延迟归拢、清理与 0 保留、审计。原始结果 `docs/v3/gles-results.json`。
- Rust 单测 49 项（配置/路由/班次/周期槽/卡片模型/纸单命名/合并/PDF 变换/索引/打印包账本/指令解析）。
- 回归：cargo test --locked --workspace、v2_features 57/57、v2_plugins 247/247、v3 其余脚本与四平台 CI。

## 6. 验证 / 发布 / 回退命令

```sh
# 单测与 GLES 回归（隔离，不会碰生产纸单）
cargo test --locked --workspace
python3 tests/v3_gles.py                 # 写 docs/v3/gles-results.json
python3 tests/v2_features.py && python3 tests/v2_plugins.py

# 生产升级（先备份 config/data/state 与旧包，再安装新宿主与 gles 3.2.0）
python3 scripts/v3/build_matrix.py --profile release --out dist/acumen-v3-android-arm64
acumen2 install --root ~/dev/acumen3 dist/acumen-v3-android-arm64/packages/gles.apkg
# 宿主二进制：先 cp 备份 -> 替换 ~/dev/araea/acumen/target/release/acumen2 -> sv restart acumen3
# 回退：sv down acumen3；恢复 backup 的宿主二进制与 packages/gles/3.1.0（或旧 root 整体）后 sv up acumen3；
# 既有 2.1.1 回退见主交接文档（~/dev/acumen2 down 标记与恢复流程）。
```
