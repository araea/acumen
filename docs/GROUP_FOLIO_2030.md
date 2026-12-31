# 群务刊本 · Lumen Folio 2030（潜水清理 / 入群欢迎回复卡片设计系统）

> 适用范围：`crates/plugins/lurker`（2.2.0，`src/card.rs`）与 `crates/plugins/welcome`（2.2.0，`src/card.rs`）。
> 共用 `crates/cards/src/folio`（令牌 / 排版 / 光栅 / 审计 / 镜像）以及新增的
> `FolioShell`、`ledger_rows`、`footer_bar`、`finish_card`、`masthead_pill` 通用原语。
> OAI「对话即刊本」与 AI 资讯「资讯即报刊」之后，群务回复成为第三种刊本：**治理簿册**。

## 1. 设计纲领：群务即簿册（2030–2040 设计语言）

群管理回复不是“系统通知 + 列表截图”，而是一页可核对、可翻页、可引用的**群务簿册**：
姓名、序号、时间、标签、处置动作在固定版心内形成可扫描的阅读节拍，纸电共生。

| 纲领 | 落地 |
| --- | --- |
| **群务即簿册** | 每张卡都是编号刊本：顶栏「知微 \| 语境」、宋体群名 Hero、四格仪表带、朱砂卷号分节、名录行、页脚来源 strip 与朱砂印「微」；长名单自动分页并带 `第 n/m 页` 胶囊 |
| **名录即信息建筑** | `ledger_rows` 连续名录 + 发丝分隔替代独立卡片堆叠：`序号 · 首字名章 · 姓名/元信息/标签 · 右侧主读数/副说明`，同屏可览 8–10 人，信息密度提升而层级不乱 |
| **名章代替头像** | 以确定性首字名章（四套语义色调按账号 FNV-1a 哈希取色，同一成员跨卡片同色）替代头像网络拉取：零 HTTP、零缓存、首屏即出；这是对“头像即身份”的 2030 重写——身份是稳定的名章与编号 |
| **同一件事处处一致** | 潜水清理与入群欢迎共用同一套 `FolioShell`、`ledger_rows`、`kv_panel`、`callout`、`footer_bar`、`finish_card`、`masthead_brand`；同一种数据（名单/留档/计划）在同一位置用同一语法 |
| **信号而非装饰** | 90% 墨与纸、≤8% 翡翠信号（读数、可复核、下一步）、≤2% 朱砂印（卷号、印章）；无渐变、无彩色卡片、无外链 |
| **静默的智能** | 按连续分节归并后分页，避免同一节被穿插成重复卷号；晨纸 07:00–18:59 / 夜墨其余时段自动切换；空名单/空留档用虚线空态自解释；出图失败/审计不过自动回退纯文本，不丢信息 |
| **可撤回、低误触** | 高危动作卡片只做“计划与指引”：移出计划/复核移出计划以 `待确认` 胶囊 + 成功色「确认方式」提示块明确 2 分钟确认窗口与取消指令；仍走既有二次确认链路 |
| **纸电共生** | 同一份 `Page/Op` 排版 IR 同时投影原生 PNG（群聊投递）与 HTML 镜像（离屏验收/设计舞台），几何、换行、颜色完全同源 |

体系综合：Material 3 Expressive 的语义色调与状态形状、shadcn/Radix 的语义令牌纪律、
AntD/MUI 的高密度数据呈现、以及纸本编辑设计（宋体刊头 + 发丝线 + 卷号 + 印章）的签名语言；
在此之上定义群务领域的“治理簿册”气质：**克制、可核对、秩序感、可翻页**。

## 2. 组件语法（共用原语位于 `crates/cards/src/folio/kit.rs`）

| 组件 | 规则 |
| --- | --- |
| 刊头 Masthead | 28px「翡翠明眸」品牌磁贴（与 WebUI `#i-logo` 同源）+ 宋体「知微」+ 发丝竖线 + 语境标签（`潜水清理` / `入群欢迎`）；右侧 `masthead_pill` 显示时间戳、`第 n/m 页` 或 `待确认` |
| 刊名 Hero | 宋体 900 群名；>10 字降 25px、>17 字降 22px；副题为口径/统计/时间/群号，正文 14px 次级墨 |
| 仪表带 Gauge | 单容器 + 发丝分隔 4 格（3 格计划卡）：标签 11px 弱墨，数值 15.5px 800 或等宽强调色；潜水：全群/在册名单/待观察/口径；欢迎：入群欢迎/入群验证/待验证/验证留档；留档：本页/累计/可复核/页序；计划：计划移出/全群/占比/有效期 |
| 分节头 Section | 朱砂卷号 `01` + 线性图标 + 宋体标题 + 发丝导线 + 右侧计数胶囊；先按节归并再分页 |
| 名录行 Ledger | 等宽序号 `01` + 34px 首字名章（圆角 10、1px 语义边线、四套色调）+ 姓名（单行截断）+ 元信息（最多两行截断）+ 标签胶囊（10.5px 语义柔底，自动换行）+ 右侧主读数（翡翠强调）+ 副说明（右对齐） |
| 键值面板 KV | 状态卡「入群设置」：内嵌底 + 发丝分隔，键 12.5px 次级墨，值 13.5px 加粗可换行 |
| 提示块 Callout | 语气柔底 + 左侧 4px 直条 + 图标 + 标题 + 右切角；「记录说明」「下一步」「范围提醒」「确认方式」等只承担行动指引，不堆叠装饰 |
| 空态 Empty | 1.5px 虚线框 + 对勾图标 + 居中标题/说明（无潜水成员 / 无验证留档） |
| 页脚 Footer | 发丝线 + 翡翠圆点来源 strip（时间 · 群号）+ 可换行提示 + 右侧 20px 朱砂印「微」 |
| 签名几何 | 卡面 24px 圆角 + 右下 14px 45° 微切角 + SDF 柔影；纸面/卡面明暗双主题 |

### 潜水清理卡片家族

| 回复/指令 | 卡片 | 布局要点 |
| --- | --- | --- |
| `!潜水` / `!潜水 N` 名单 | 名录刊本（1..N 页） | 顶栏 + 群名 Hero + 四格仪表带 + 按沉默档位分节 + 名录行（时长/句数读数、验证未通过/提醒过/记录不全标签）+ 不在名单说明 + 记录说明 callout + 下一步 callout + 页脚；同时仍发送可复制文字分页 |
| `!潜水 踢 1-20` 计划 | 移出计划卡 | `待确认` 胶囊 + 计划移出/全群/占比/有效期仪表带 + 待移出名录（永久拒绝标签）+ 超半数范围提醒 + 确认方式 callout |
| 名单为空 | 空态卡 | 仪表带 + 虚线空态「没有符合条件的潜水成员」+ 口径调整指引 |

### 入群欢迎卡片家族

| 回复/指令 | 卡片 | 布局要点 |
| --- | --- | --- |
| `欢迎` / `欢迎 状态` | 欢迎状态卡 | 群名 Hero + 四格仪表带（欢迎/验证/待验证/留档）+「入群设置」键值面板 + 待验证名录（剩余分钟/待发欢迎）+ 留档提示 callout |
| `欢迎 记录 [页码]` | 验证留档卡（每页一卡） | `第 n/m 页` 胶囊 + 本页/累计/可复核/页序仪表带 + 留档名录（原因次数/超时、时间、可复核标签）+ 权限分层「下一步/说明」callout + 翻页提示 |
| `欢迎 记录 移出 1-3` | 复核移出计划卡 | `待确认` 胶囊 + 计划移出/已跳过/有效期仪表带 + 待复核名录（复核标签）+ 跳过原因警告 callout + 确认方式 callout |

> 真实入群欢迎/送别/验证提示仍由模板引擎输出文本与真 @ / 表情 / 配图，不改为图片，保证可 @、可撤回、可被新人直接阅读。
> `欢迎 预览` 保持原样发送真实效果，所见即所得。

## 3. 设计对比（实测择优）

`LURKER_CARD_VARIANTS=1 cargo test --release -p acumen-lurker card::tests::write_variants_when_requested`
（小名单夹具，晨纸，480 版心 × 2×，同一排版管线仅切换展示字族）：

| 方案 | 逻辑高度 | PNG 体积 | 审计 | 结论 |
| --- | --- | --- | --- | --- |
| **V1 宋体刊本（选定）** | 1155.0px | 480,163 B | 0 违规 | 宋体群名与名章、黑体元信息形成清晰层级，与 OAI / AI 资讯刊本同源，治理气质与辨识度最高 |
| V2 理性无衬线 | 1155.0px | 471,653 B | 0 违规 | 高度/体积几乎一致，但丢失刊本签名，退化为普通管理面板 |
| V3 等宽标签 | 1155.0px | 470,171 B | 0 违规 | 中文回退黑体导致中西气质割裂，长群名阅读性下降 |

头像方案对比：原生嵌入头像需要解码 JPEG/PNG 与最多 60 次网络拉取（旧链路最长等待 12s）；首字名章零网络、零解码、确定性同色，且与 Folio 平面几何一致，故弃用头像嵌入，保留 `avatars` 配置字段做兼容。

## 4. 性能契约

`LURKER_CARD_BENCH=1 cargo test --release -p acumen-lurker card::tests::bench_render_speed_when_requested -- --exact --nocapture`
（小名单 6 人 + 待观察，晨纸，960×2310 输出，20 轮暖态均值）：

| 指标 | 实测 | 旧链路对照 |
| --- | --- | --- |
| 单页出图均值 | **9.6–12.4 ms**（布局 5.4–8.2 ms + 光栅/PNG 约 4–6 ms） | Chromium CDP 暖态单卡均值 415.5 ms（`CARD_FOLIO_2030.md`）→ 约 **36×**；旧潜水链路另含最多 60 次头像 HTTP（4.5s 超时/总 12s 截止）+ 720px 长图截图，典型 ≥1.2s/页 → 端到端 **>100×** |
| 逻辑高度 / PNG | 1155.0 px / 480 KB @2× | 旧版 720px 宽 JPEG 90 质量、含外链头像 |
| 浏览器 / 网络依赖 | 0 浏览器进程、0 网络请求 | Chromium CDP + 头像下载 + 临时文件 |
| 4 线程并行吞吐 | 51–105 张/秒（同机负载波动） | 旧链路宿主 CDP 互斥 + 插件锁串行 ≈2.4 张/秒 |

关键手段：纯原生 `acumen-cards::folio` 直绘（HarfRust 塑形、持久画布、4 相位字形缓存、Fdeflate PNG）、
免浏览器截图、免头像网络 I/O、按页即时出图即发即删、审计零违规直接出图。

## 5. 交互与行为契约

- 高危操作仍需二次确认：计划卡只呈现计划与指引，真正执行由既有 2 分钟确认/复核/分批/暂停/继续/取消状态机负责。
- 任何卡片布局失败、审计未通过、出图/发送失败都自动回退原有纯文本回复，不重复发送、不静默丢失。
- 一次性卡片写入 `out/cards/…png`（0600 权限），发送回执返回后立即删除。
- 矩阵/暗色模式按北京时间 07:00–19:00 自动切晨纸，其余夜墨。
- 原生 PNG 聊天展示之外，所有卡片保留可复制文字分页/文字回复（名单、留档等），照顾无障碍与复制需求。

## 6. 设计纲领 → 可验证产出

| 纲领 / 要求 | 验证产出 |
| --- | --- |
| 排版零容忍（不重叠/不越界/字号 ≥10.5/栏宽） | `cargo test -p acumen-lurker -p acumen-welcome`：全部夹具（空/小/大名单、长昵称/长头衔、空留档、状态、计划、明暗两套）`audit_page` 0 违规 |
| 断行与长文本（超长无空格昵称、长模板） | `long_unbroken_names_wrap_without_violation`、`all_cards_pass_layout_audit_day_and_night` |
| 分页不丢条目、分节不重复卷号 | `pagination_keeps_every_entry_and_section`（55 人名单按 20/页 3 页、末页含下一步指令） |
| 同一设计系统跨插件一致 | 两插件均使用 `FolioShell` / `ledger_rows` / `footer_bar` / `finish_card`；本文件与 `CARD_FOLIO_2030.md` 组件表相互引用 |
| 左上角品牌图标与 WebUI 同源 + 品牌唯一 | 每份 HTML 镜像 `brand-name` 计数 = 1，PNG 左上角品牌像素由 `verify_group_folio.py` 逐像素校验 |
| 晨纸/夜墨、微切角、朱砂印 | 预览夹具明暗两套；`verify_group_folio.py` 校验角点纸面/卡面、切角三角为纸面、朱砂印像素存在 |
| HTML 镜像自包含同几何 | 镜像无 `<script`/外链；`verify_group_folio.py` 对每份镜像断言 |
| 脱离浏览器截图 + 权限收敛 | lurker `manifest.permissions` 不含 `screenshot`；`src/*.rs` 无 `screenshot_html` / CDP 调用；`verify_group_folio.py` 静态断言 |
| 设计三方案实测对比 | `LURKER_CARD_VARIANTS=1` 输出 `variants/`，`verify_group_folio.py` 校验三方案 0 违规并记录高度/体积 |
| 性能提升 | `LURKER_CARD_BENCH=1` 输出基准，`verify_group_folio.py` 断言均值 <20ms、布局 <10ms、吞吐 >30 张/秒并打印对 CDP 基线加速比 |
| 回退与不重复发送 | 发送函数失败返回 false/`String::new()` 由调用方回退文本；`cargo test` 逻辑测试保持不变 |
| 离屏/端到端 | `python3 scripts/verify_group_folio.py`（单测 + 导出 + 像素/镜像/基准审计）；`node scripts/verify_panel_wrap.mjs`（控制台插件配置/面板长文本不溢出卡片，需已部署控制台） |

运行：

```sh
python3 scripts/verify_group_folio.py            # 单测 + 夹具 PNG/HTML/像素/变体/基准（约 1–2 分钟）
cargo test -p acumen-lurker -p acumen-welcome    # 逻辑与卡片测试
LURKER_CARD_PREVIEW_DIR=$HOME/tmp/lurker-preview cargo test -p acumen-lurker card::tests::write_preview_fixtures_when_requested
WELCOME_CARD_PREVIEW_DIR=$HOME/tmp/welcome-preview cargo test -p acumen-welcome card::tests::write_preview_fixtures_when_requested
```

## 7. 文件结构

- `crates/plugins/lurker/src/card.rs`：名单刊本分页（`layout_scan_pages`）、移出计划卡、审计/PNG/镜像、发送与基准
- `crates/plugins/welcome/src/card.rs`：状态卡、验证留档卡、复核移出计划卡、审计/PNG/镜像、发送
- `crates/cards/src/folio/kit.rs`：新增 `FolioShell`、`masthead_pill`、`footer_bar`、`finish_card`、`ledger_rows`、`ledger_seed`、`LedgerRow`、`LedgerTag`
- `scripts/verify_group_folio.py`：离屏像素/镜像/权限/性能/变体验证
- `scripts/verify_panel_wrap.mjs`：控制台插件配置/面板文本换行与卡片边界回归检查
