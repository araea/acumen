# AI 资讯 · Lumen Folio 2030「资讯刊本」与 AIHOT API v2.0.0 适配契约

> 适用范围：`crates/plugins/ai-news`（2.0.6）、`crates/cards`（共用 `folio` 排版/光栅管线与
> `brand` 品牌标志）、宿主 `crates/host`（12.20.0，仅随版本发布）。旧版 M3E CSS + 浏览器截图链路已整体移除。

## 1. 设计纲领：从「对话即刊本」到「资讯即报刊」（2030–2040 设计语言）

OAI 回复卡片定义了「对话即刊本」；AI 资讯把它推进为**资讯即报刊**：把每一次推送当成
一期编号刊发的报纸/简报，信息按编辑学层级落版，而不是样式卡片堆叠。

| 纲领 | 落地 |
| --- | --- |
| **刊发而非通知** | 每张卡都有刊头（品牌磁贴 + 宋体「知微」+ 语境标签）、刊名 Hero、期号/时间戳胶囊、页序胶囊 `1/2 页`、来源 strip 与朱砂印「微」；多页连续编号，不丢条目 |
| **刊名与头条分离** | 日报/周报/月报的刊名是「AI 日报 · 2026-12-31」，不再把头条标题同时放在 Hero 与条目 01、导语与摘要重复三遍 |
| **同源信息只刊一次** | 导语与首条摘要相同即隐藏（`lead_is_redundant`）；栏目摘要等于条目则隐藏；摘要等于标题则隐藏；推荐理由与摘要/标题相同则隐藏；跨轮记住已推事件标题（`seen_titles`），同一事件换信源再次出现不会再推第二次 |
| **信号而非装饰** | 90% 墨与纸；翡翠只用于卷号/序号/评分/状态等信号；朱砂只用于卷号与印章；无渐变、无彩色卡片堆叠 |
| **信息建筑即层级** | 层级靠宋体刊头、发丝分隔线、卷号（`01` 分节）、序号（`01` 条目）与留白建立；表格用强内嵌表头 + 发丝行线 + 等宽右对齐数值 |
| **认知节拍** | 版心 480px、内容栏 416px、4px 网格、正文 13.5–16.5px、行高 1.4–1.72；每页条目数由 `card_max_items` 控制（默认 6），长内容自动分页而非压扁 |
| **纸电共生** | 晨纸 / 夜墨双纸面（07:00–18:59 自动切晨纸，其余夜墨）；同一排版 IR 同时投影为 PNG 与 HTML 镜像（离屏验收 / 设计舞台） |
| **静默的智能** | 时间、信源、分类、评分、信源数、窗口、截止、门槛都在版面上自描述；不展示接口地址等技术细节 |

### 组件语法（`crates/plugins/ai-news/src/card.rs`）

| 组件 | 规则 |
| --- | --- |
| 刊头 Masthead | 28px 品牌磁贴（与 WebUI 站点图标 `#i-logo` 同源的「翡翠明眸」平面标志，`folio::kit::masthead_brand` 单一几何）+ 宋体「知微」+ 发丝竖线 + 语境标签（实时速报/精选速递/AI 日报/热点榜/模型榜/价格榜/性价比榜/开源榜/国产榜/厂商榜/厂商详情/型号详情/额度重置/Token 羊毛/数据月报/热点详情）；右侧页序胶囊 + 时间戳胶囊 |
| 刊名 Hero | 宋体 900；>10 字降 25px、>17 字降 22px；副题 14px 次级墨 |
| 条目行 Row | 眉题行（等宽序号 · 分类 · 信源 · 时间 …… 右对齐评分；时间与分类宽度预约不截断，信源按余量截断）+ 16.5px 800 标题 + 13.5px 摘要 + 可选推荐理由内嵌块 + 「另有 N 家信源」+ 发丝分隔 |
| 分节头 Section | 朱砂卷号 `01` + 线性图标 + 宋体标题 + 发丝导线 + 右侧计数胶囊 |
| 仪表带 Gauge | 单容器 + 发丝分隔：事件详情（信源/报道/讨论）、型号详情（名次/评分/输入/输出） |
| 榜单 Table | 表头强内嵌底 + 圆角；名次列（非数字名次如「历史」「暂不排名」保留文字）；左对齐模型名 + 厂商副行；数值列等宽右对齐；性价比榜「斩杀线」标在厂商副行 |
| 提示块 Callout | 最新进展（翡翠）/ 导语（信息蓝）；语气柔底 + 左侧直条 + 图标 + 右下切角 |
| 状态胶囊 Pill | 重置阶段（已预告 info / 进行中·大部分已到账 accent / 已有回执·已完成 success / 待确认 warn） |
| 统计格 StatGrid | 行业数据月报：双列键值格，等宽强调值右对齐 |
| 页脚 Footer | 发丝线 + 翡翠圆点来源 strip + 引用提示（`回复序号取链接 · 0 取全部链接`）+ 右侧 20px 朱砂印「微」 |
| 签名几何 | 卡面 24px 圆角 + 右下 14px 45° 微切角；SDF 柔影只扫描卡外环带 |

### 卡片家族与分页

| 指令/事件 | 卡片 | 分页 | 引用提取 |
| --- | --- | --- | --- |
| `!ai资讯` / 实时速报 / 精选速递 / RSS 摘要 / 搜索 | 条目卡 | 按 `card_max_items` 续页编号 | 序号取链接、0 取全部（跨页整批） |
| `!ai日报` / `!ai周报` / `!ai月报` / 定时报告 | 报告卡（分节、导语仅在不重复时显示） | 按条目预算分页 | 同上（整期） |
| `!ai热点` | 热点榜卡（名次、更新、热度、主要信源） | 按条数分页 | 名次取事件链接、0 取全部 |
| `!ai热点 N` | 事件详情卡（仪表带 + 最新进展 + AI 综述 + 报道时间线） | 单页 | 1 取事件链接 |
| `!ai模型榜 [分类] [开源|国产|性价比]` | 模型/开源/国产/性价比表 | 单页前 N 条 | 序号取模型页链接、0 取全部 |
| `!ai价格榜 [分类]` | 价格表（输入/输出/折算） | 单页前 N 条 | 同上 |
| `!ai厂商 [厂商名]` | 厂商榜（评分 + 输入价区间）或厂商详情（全部型号表） | 单页 | 同上 |
| `!ai模型 <名称>` | 型号详情（导语 + 仪表带 + 榜单名次表 + 代表评测） | 单页 | 1 取模型链接 |
| `!ai重置 [厂商]` / 重置提醒 | 额度重置卡（阶段胶囊、窗口、范围、兑换截止、注意、原帖引文） | 按条数分页 | 序号取事件链接、0 取全部 |
| `!ai羊毛 [分类|关键词]` | Token 羊毛卡（按每天/每周/每月/其他分节，API 标签、金额右对齐、门槛与截止） | 按条数分页，跨页续节 | 序号取领取链接、0 取全部 |
| `!ai研究 [YYYY-MM]` | 行业数据月报卡（统计格 + 段落 + 代表条目） | 单页 | 1 取报告链接 |

## 2. AIHOT API v2.0.0 对齐

来源：`https://aihot.news/openapi-v1.json`、`/api/v1/agent`、`/agent?tab=api`、`/aihot-skill/README.md`。

| 契约 | 站点要求 | 插件实现 |
| --- | --- | --- |
| 版本与路径 | 2.0.0，路径仍为 `/api/v1/*`，1.x 请求保持兼容 | 全部 JSON/榜单/羊毛/研究走 `/api/v1` 与网页 `.md` |
| User-Agent | 程序同步用 `aihot-api/2.0.0` | JSON 与公开 Markdown 统一 `aihot-api/2.0.0`；第三方 RSS 用 `acumen-ai-news/2.0` |
| 压缩 | 不带 `Accept-Encoding: gzip/br` 返回 406 `compression_required` | 所有请求（含 RSS 与重定向后）固定 `Accept-Encoding: gzip` |
| 限流 | 同一 IP 60 次/分 → 429（Retry-After）；开放 API + RSS + 公开 Markdown + CSV 共用 150 次/小时，超限 566/567 封 1 小时；恢复后拉长间隔 | 滚动小时 KV 账本 `quota_log`：自动任务预算 120/时（含 304），手动硬上限 145/时；429/502/503 读 header/body `retryAfter` 退避并进入 30 分钟减速期（轮询间隔 ×2）；566/567 退避 1 小时 + 减速 2 小时 |
| 条件请求 | 所有可缓存接口带 ETag，304 复用 | `get_json`/`get_text_cached` 持久化 `etag + value/text + fetched_at`；items 轮询 304 不解析正文；榜单/羊毛/研究/型号/厂商 30 分钟 TTL + ETag |
| 轮询节奏 | items/hot 最快 60s；日报 08:00、周报周一 10:00、月报 1 日 10:30；重置 status 10 分钟 | `poll_seconds` 下限 60；定时档在时间窗 120s 内触发；`reset_check_minutes` 下限 10 |
| items | 参数 `mode=selected|all`、`window=24h|7d`、`by=timeline`、`category`、`q`、`limit≤100`；`source` 为对象、`links.aihot/original`、`selected`、`reason` | 全局单次抓取（无分类，本地按目标分类过滤），`limit = max(配置 limit, realtime_max_items)` 上限 100；解析 `selected` |
| hot-topics | 不再返回 summary；含 `storyPublicId`、`sourceCount`、`signalCount`、`participantCount`、`sourceNames`、`latestAt` | 热点榜卡展示名次/更新/热度/主要信源；详情卡用 `storyPublicId` 取 `/api/v1/stories/{id}` |
| stories | 事件含 `status(active/settled)`、`latest`、`digest`（可空）、`reports[]` 时间线、`storyline/related`、合并时 308 | 详情卡展示仪表带 + 最新进展 callout + 综述段落 + 报道时间线（时间 · 信源 · 标题 + 首条摘要）+ 相关事件；308 自动跟随 |
| 报告 | daily：`lead{title,leadParagraph}`、`sections[].items`、`highlights`、`flashes`；weekly/monthly：`week/month`、`headline`、`overview`、`periodStart/End` | 解析并保留 `period_start/period_end` 用于出刊新鲜度判定；导语去重；栏目均衡选取 |
| 额度重置 | 五路 `{slug}-resets/status`（revision + ETag）、`/recent`（近 7 天 + 在途）、完整日历；`presentation.phase` 取代旧 clock status；`displayLabel`、`type(direct_reset/reset_credit)`、`audienceZh/productsZh/exceptionsZh/redeemBefore/redeemExpired/termsUrl`、`schedule/estimate`、`outage`、`monitor`、`revision` | 每轮仅 5 次 `/status`；revision 与本地一致则跳过 `/recent`；不一致才带 ETag 抓 `/recent`；`phase` 驱动阶段胶囊与提醒状态机；`monitor/outage` 写入面板 `reset_summary` |
| 榜单扩展 | `/leaderboard.md`、`/category/{coding,reasoning,professional,knowledge}.md`、`/prices.md`、`/value.md`、`/open-weights.md`、`/domestic.md`、`/category/{slug}/{prices,value,open-weights}.md`、`/providers.md`、`/providers/{slug}.md`、`/leaderboard/{model}.md` | 按表头语义识别列（名次/模型/厂商/评分/斩杀线/缓存/折算/上下文/开源权重/合并输入输出/输入/输出/上线）；支持 综合/开源/国产/性价比/分类组合、`ai厂商` 索引与详情、`ai模型` 型号详情 |
| Token 羊毛 | `/free-tokens.md`（分类 每天/每周/每月/其他，条目含提供方/能领多少/API 调用/门槛/截止/核实/去领/活动详情） | 结构化解析为 `Deal`，支持分类与关键词筛选；默认展示每天+每周+每月全部（上限 18，可配） |
| 行业数据月报 | `/research.md` 索引 + `/research/{YYYY-MM}.md`（按节：段落、`- 标签 · 数值` 统计、`- [项](url) · meta`） | 解析索引与正文为 `ResearchDoc`，卡片用双列统计格 + 段落 + 代表条目 |
| 错误模型 | Problem JSON：`detail/code/retryAfter`；400 invalid_cursor；409 snapshot_required；404 | 统一 `AIHOT HTTP {status}：{code：detail}`；404 在手动指令中转为友好提示；冷却/配额不足返回中文原因 |

## 3. 推送架构重构（三方案实测对比择优）

| 方案 | 说明 | 结论 |
| --- | --- | --- |
| **A 全局单 tick + 单次抓取多目标扇出 + ETag + 配额账本（选用）** | 每个「平台+登录」锚点登记 1 条 60s tick；KV `last_tick` 保证每分钟只执行一次；一次抓取 items/hot/报告/RSS，按目标偏好（池/分类/静默/免打扰/启停）本地过滤后扇出；跨轮事件标题去重；分页部分失败只标记已送达条目 | 请求数 O(1) 与目标数无关（旧实现 N 目标 = N 次轮询 + 2N 条调度）；单进程 worker 每分钟 1 次；配额可控；无外部状态 |
| B 保留逐目标调度 + ETag（仅换卡片渲染） | 改动最小 | 否决：2 个目标即 120+ 次/时 + 重置 30 次/时必触 150 次封禁；调度任务数与 worker 唤醒随目标线性增长 |
| C `selected/snapshot` + `changes` 游标镜像 | 增量最小载荷 | 否决：完整精选集数千条，KV 单值上限 512KB 存不下；需分页引导与 409 重建状态机；仅覆盖 selected 不覆盖 all 池；304 条件请求已是空正文，载荷优势不成立 |

**tick 任务流**（`run_tick`）：每 60s 一次 job（`op_key=tick:tick:global` 防并发）→ ① 实时轮询（到期且无退避/有预算时执行 `poll_all_targets`，单次拉取 selected / all 池一次，扇出到各目标，目标级小时上限与 `min_items` 保留，静默目标不产生请求）→ ② 定时档（`run_slots_all`：同一轮同一种定时档只抓取一次，多目标共享；日报/周报/月报按 `periodStart/End` + 出刊 3 天 + 期号去重；周报/月报同栏目条目跨目标共享）→ ③ 额度重置（到期时 `check_resets`：status 增量 + recent 条件抓取）→ 多目标发送按 `send_interval_seconds..max` 随机错峰并受预算上限保护。RSS 摘要独立 `digest-{anchor}` 按 `interval_seconds` 触发，但同样只抓取一次各 feed 后扇出。

**去重体系**：
1. 批内：`fold_items` 把标题高度相似（字符二元组 Jaccard ≥ 0.5）的报道折成一条并记 `alt_sources`；
2. 跨轮：`seen`（`t{slot}:id/url/title`，保留 `dedupe_days` 天）+ `seen_titles`（每目标最近 400 条已推标题归一化指纹，超过时间窗滑出）；
3. 跨线：实时速报、精选速递、RSS 摘要、面板摘要共用每目标 `seen` 前缀，互不重复；
4. 同源展示：导语/摘要/标题/推荐理由相同即不二次展示；热点榜不展示空摘要；重置卡隐藏泛型「额度重置」类型签；
5. 部分分页失败：只记录实际送达页的条目为已读，剩余条目下轮自动补发（相同 op_id 页由宿主幂等回执去重）。

## 4. 额度重置监控 v2 状态机

- 阶段：`announced`（已预告）→ `in_progress`（进行中）→ `mostly`（大部分已到账）→ `received`（已有回执）→ `completed`（已完成）；`unverified`（待确认）；旧 `status` 字段仅作回退。
- 提醒：新事件首次出现且为 completed → 确认提醒；新事件处于 announced/in_progress/mostly/received → 进展/预告提醒一次；之后变为 completed → 确认提醒一次；每个事件最多 2 次、绝不重复（`reset_ledger:{slug}` 记录 `upcoming_notified/confirmed_notified`）。首次初始化不补推历史事件。
- 增量：`/status` 只读 115 字节级 revision；revision 与 `reset_rev:{slug}` 一致即不发 `/recent`（实测第 2 次检查 5 次请求、0 次正文下载）；revision 不一致时带 ETag 抓 `/recent` 并更新本地 revision；未收敛时按官方说明只在下轮继续比较。
- 队列：新提醒进入 `reset_pending`（12 小时有效、按 dedupe 去重），静默目标顺延补发，目标被移除自动清理。

## 5. 展示字族三方案实测对比（`AI_NEWS_CARD_VARIANTS=1`）

速报夹具（6 条，晨纸，480×2 版心），三方案均由同一 `folio` 排版管线出图：

| 方案 | 逻辑高度 | PNG 体积 | 审计 | 结论 |
| --- | --- | --- | --- | --- |
| **V1 宋体刊本（选定）** | 1327.5px | 829,007 B | 0 违规 | 宋体刊头与黑体正文形成报刊层级，与 OAI 回复卡片「对话即刊本」同源，插件间辨识度一致 |
| V2 理性无衬线 | 1327.5px | 826,728 B | 0 违规 | 高度/体积几乎一致，但丢失刊本签名，与普通资讯卡片趋同 |
| V3 等宽标签 | 1327.5px | 827,045 B | 0 违规 | 中西文气质割裂，长中文标题可读性下降 |

三者排版耗时处于同一量级（栅格路径相同），按识别度与编辑气质择优 V1。

### 5.1 2.0.4–2.0.6 速报条目升级

速报条目采用固定的阅读节拍。编号信号块 → 眉题元数据 → 标题 → `AI 导读` 阅读面板 →
可选推荐理由。导读面板使用同一块几何计算标签、正文和翡翠信号条，明暗主题只切换语义令牌，
不会生成两套排版。默认导读预算从 90 字调整为 160 字，适合同时呈现模型版本、参数量和训练规模。

裁剪器把 ASCII 句点按上下文判定，小数、版本号和域名中的 `.` 不再被当作句尾。回归夹具锁定
`1.8 万亿`、`220,000`、`NVIDIA GPU` 与 `11 天` 在离屏镜像中均可见，显式的
`summary_max_chars` 仍可在 20–300 字之间覆盖默认值。

## 6. 性能契约（原生直绘 vs 旧 CDP 截图）

同机实测（`AI_NEWS_CARD_BENCH=1 cargo test --release -p acumen-ai-news card::tests::bench_render_speed_when_requested`，
2× 输出 960px 宽，12 轮均值）：

| 指标 | 实测 | 对照基线 | 提升 |
| --- | --- | --- | --- |
| 全家桶暖态单卡均值（7 类） | **19.5ms** | 旧 CDP 暖态 415.5ms（`CARD_FOLIO_2030.md`） | **约 21.3×** |
| 速报卡（6 条，960×3279，含 AI 导读面板） | **32.1ms** | 旧插件 12.18.0 实测卡片任务 4358ms（抓取+CDP 出图+上传） | **约 136×** |
| 日报卡（960×2850） | **26.3ms** | 旧插件 12.18.0 实测日报任务 9138ms | **约 347×** |
| 小卡（重置提醒） | **8.3ms** | — | — |
| 冷首卡（首轮字形光栅+画布） | **129.0ms** | Chromium 冷启动 ≥ 600ms | ≥ 4.6× |
| 4 线程并行吞吐（速报页） | **99.1 张/秒** | 旧链路单卡任务串行 ≈ 0.23 张/秒 | **约 430×** |
| 速报 PNG 体积（2×） | **892KB** | 旧 3× 截图（608 版心）约 3.5MB | 约 4× 更小（上传更快） |

2.0.6 复用 `acumen-cards` 共用管线做两处像素级无损优化：PNG 编码从自适应滤波（每行试 5 种）
改为固定 `Paeth` 过滤 + Fast 压缩（960×3279 编码 20.5→11.9ms，体积仅 +1.2%）；投影绘制对
顶/底带中段与左右窄带采用恒定 alpha 行/列混合（像素哈希与优化前逐像素一致），速报卡渲染
43→32ms、全家桶均值 25.4→19.5ms；`verify_ai_news.py` 2071/2071 全绿。
| API 请求（N 目标实时轮询） | **60 次/时（与 N 无关）** | 60×N 次/时 | N 倍，且避免 150 次/时封禁 |

**附带修复（共用 `acumen-cards`）**：`layout_rich_opt` 行宽累计未计入段尾空格（空格在下一段并入后
变成行内空格），导致含中英混排空格的段落在窄栏悄悄溢出 1–7px；修复后所有段落严格 ≤ 栏宽，
OAI 卡片与 AI 资讯共用同一修复，已通过 `acumen-cards` / `acumen-oai` 单测与全量夹具审计（0 违规）。

## 7. 设计纲领 → 可验证产出

| 纲领 / 要求 | 验证产出 |
| --- | --- |
| AI 导读不丢数字，条目层级可扫读 | `clip_text_does_not_treat_decimal_point_as_sentence_end` 与 `grok_intro_survives_card_layout_and_mirror`：37 项插件单测通过，明暗镜像保留小数、参数量、GPU 与训练时长 |
| API v2.0.0 字段/新内容全覆盖 | `cargo test -p acumen-ai-news`：items/hot/story/daily/weekly/monthly/reset v2/榜单 12 变体/型号/厂商/羊毛/研究/月报索引解析测试（35 项） |
| 排版零容忍（不重叠/不越界/字号≥10.5/栏宽） | 20 类卡片 × 明暗 40+ 页夹具 `audit_page` 0 违规；`verify_ai_news.py` 逐 PNG 校验 |
| 晨纸/夜墨、微切角、翡翠与朱砂像素 | 764 像素级检查（角点纸面/卡面、切角三角纸面、主题隔离、调色板占比） |
| HTML 镜像同几何、自包含 | 每夹具 `brand-name` 仅 1 次、无外链/脚本/`@import`、文本节点存在 |
| 左上角品牌图标与 WebUI 站点图标同源 | 每份 HTML 镜像含 WebUI `#i-logo` 全文（逐字符相等）；每张 PNG 左上角磁贴逐像素校验 `#007650` 牌面 / `#F7FEFA` 明眸 / `#A7F3D0` 瞳叶与圆角；无旧版深色渐变残留（`verify_ai_news.py`） |
| 展示三方案对比 | `variants.json` 三方案高度/体积/审计 0 违规，文档留档择优 |
| 性能 100× 级（端到端卡片任务） | 基准断言：均值 <30ms、速报 <35ms、小卡 <15ms、冷首卡 <600ms、并行 >50 张/秒、相对旧速报/日报任务 >100×（实测 159×/423×） |
| 推送不重复 | `apply_reset_feed` 状态机单测（预告 1 次 + 完成 1 次 + 不重复）；`matches_seen_title` 跨轮去重；`lead_is_redundant` 日报导语去重；面板 `digest_now` 连点第二轮只发剩余未读 |
| 单次抓取多目标扇出 | dev 夹具（mock-satori）：`poll_now` 2 目标一次抓取 → 各 2 页卡片；二次 `poll_now` 0 发送；`resets_now` 第二次仅 5 次 status 请求 0 正文 |
| 配额/退避 | 单测 + 面板 `quota_used/quota_budget/quota_hard_limit/backoff_left/slow_left` 可观测；`hourly_request_budget` 默认 120，手动硬上限 145 |
| 已脱离浏览器截图 | 清单无 `screenshot` 权限；`src/*.rs` 无 `screenshot_html`/CDP 调用；源码 `res/cards` CSS 已删除 |
| 实测端到端（离屏后台） | `acumen dev ai_news` mock-satori 注入指令/引用回复/面板动作全部通过；上线后真机 QQ 群与微信文件传输助手投递验证 |

运行：

```sh
python3 scripts/verify_ai_news.py                 # 单测 + 夹具 PNG/HTML 审计 + release 基准（约 70 秒）
python3 scripts/verify_ai_news_e2e.py             # mock AIHOT + acumen dev 端到端 28 项（约 1 分钟）
cargo test -p acumen-ai-news                      # 35 项逻辑与卡片测试
AI_NEWS_CARD_BENCH=1 cargo test --release -p acumen-ai-news card::tests::bench_render_speed_when_requested -- --exact --nocapture
```

端到端脚本实测 28/28：单次抓取 2 目标扇出（仅 1 次 `/items`）、ETag 304 不重推、新条目只推新、
跨轮相似标题换信源不重推、重置首次 5 status+5 recent / 无变化仅 5 status / 完成后 1 次 recent +
2 目标各 1 次提醒 / 重复检查 0 正文 0 发送、429 Retry-After 冷却期 0 请求并在到期后恢复。

## 8. 文件结构

- `crates/plugins/ai-news/src/aihot.rs`：API v2.0.0 客户端（配额账本/退避/ETag/压缩/重定向/重试）+ 条目/热点/事件/报告/额度重置/RSS 解析
- `crates/plugins/ai-news/src/board.rs`：榜单/厂商/型号详情 Markdown 解析（语义列识别）
- `crates/plugins/ai-news/src/freetokens.rs`：Token 羊毛解析与筛选
- `crates/plugins/ai-news/src/research.rs`：行业数据月报索引与正文解析
- `crates/plugins/ai-news/src/card.rs`：Lumen Folio「资讯刊本」全场景原生直绘、HTML 镜像、引用提取、兜底文本/合并转发、夹具与基准（顶栏品牌锁定位复用 `acumen_cards::folio::kit::masthead_brand`）
- `crates/plugins/ai-news/src/main.rs`：全局 tick 调度、扇出投递、去重、额度重置状态机、手动指令、面板与服务
- `crates/plugins/ai-news/src/cfg.rs`：配置读取与边界钳制
- `crates/plugins/ai-news/tests/fixtures/`：AIHOT 线上响应快照（离线可复现）
- `scripts/verify_ai_news.py`：离屏全量验证与性能断言
