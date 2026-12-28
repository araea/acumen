# 3.0 性能与规模实测

设备：Android 17 / aarch64 8 核 Termux，同一台设备；所有对比用等价负载并保留原始样本 JSON。

## 1. 同群不阻塞：慢模型 3 秒场景

场景：release 宿主 + echo + oai + mock-satori + 本地 OpenAI 兼容模型服务（3 秒延迟）；房间默认模型 `local/slow-model`。
测量：从向 mock-satori 发事件到 outbox 出现回复的时间。

| 指标 | 2.1.1 基线（旧同步事件链） | 3.0.0（后台任务） |
| --- | --- | --- |
| 空闲 !echo 中位 | 10.242 ms | 3.608 ms（p95 4.589 / p99 33.869，n=20） |
| 慢模型在途时同群 !echo | **2768.337 ms**（阻塞等待模型） | **5.254 ms** 中位，p95 7.729 / p99 8.940 / max 8.940 ms（n=16） |
| 慢模型在途时另一群 !echo | — | 4.343 ms 中位，p95 5.223 / max 5.907 ms（n=16） |
| 慢回答端到端到达 | 正确但阻塞同群 | 3016.8 ms 正确回复（REPLY:…慢请求 SLOW1） |
| 相对基线 | 1× | 同群约 **527×** 提速（2768.337 / 5.254） |

验收目标：慢请求期间同群 !echo 中位 <30ms（实测 5.254ms）；AI 最终正确回复；停止取消无迟到回复；新消息打断并把未答内容追加进上下文、仅一条最终回答；SIGKILL 宿主后重启恢复任务且只发送一次（attempts=2）；禁用插件取消在途任务且无迟到回复。22/22 通过，原始样本见 `docs/slow-model-results.json` 与 `docs/slow-baseline-results.json`。

## 2. Rust SDK 开发闭环

- 独立项目 `acumen new-plugin hello --dir …` 首次构建（全新 target，含 acumen-sdk/proto 依赖）：25.18 s（debug，Termux）。
- `acumen dev hello --dir …` 保存源码到收到正确新回复：**1418.6 ms**（含 120ms 文件监听、增量编译 ~0.92s、签名打包、换载与回复）；宿主 PID/连接不变。
- 仅改 manifest 文案：0 次 Rust 编译；编译失败保留上一版继续回复。
- 原始结果：`docs/sdk-dev-results.json`。

## 3. 规模（1000 安装 / 100 / 300 / 500 / 1000 启用）

数据文件：综合（single/eight/zero）`docs/scale-1000-results.json`；干净复测（single 5 轮×1000 条，最终二进制）`docs/scale-1000-final.json`。

| 档位（均安装 1000 探针） | 启用 | 启动 ms | 冷首条 ms | 暖 p95 中位 ms | 轮 p95 区间 ms | 轮内 p50/p95/p99 ms（1000 条/轮） | 宿主路由 p95 us | 队列 p95 ms | PSS KB | 常驻 worker | 唤醒/回收 | 缺失/重复/无关调用 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 对照（仅装 2） | 2 | 503.5 | 81.7 | 12.059 | 11.66–12.95 | 8.323 / 12.500 / 19.181 | 47–50 | 1–2 | 26823 | 2 | 2 / 0 | 0 / 0 / 0 |
| 装 1000 仅启 2 | 2 | 656.2 | 100.6 | 12.066 | — | — | 47 | 1 | 42445 | 2 | 2 / 0 | 0 / 0 / 0 |
| 启用 100 | 100 | 655.1 | 88.4 | 12.155 | — | — | 47 | 1 | 42081 | 2 | 2 / 0 | 0 / 0 / 0 |
| 启用 300 | 300 | 704.9 | 81.6 | 12.545 | — | — | 50 | 2 | 42185 | 2 | 2 / 0 | 0 / 0 / 0 |
| 启用 500 | 500 | 656.2 | 80.1 | 12.581 | — | — | 49 | 1 | 41803 | 2 | 2 / 0 | 0 / 0 / 0 |
| 启用 1000 | 1000 | 654.8 | 92.8 | 12.581 | 11.66–12.95 | 8.323 / 12.500 / 19.181 | 49 | 2 | 42052 | 2 | 2 / 0 | 0 / 0 / 0 |

- 固定命中 2 个：500 启用 p95 增量 0.522ms，1000 启用 p95 增量 0.522ms，均 ≤ max(对照 p95×10%=1.206ms, 2ms)；每轮 1000 条事件、候选 2000、调用 2000、缺失 0、重复 0；无关插件调用/唤醒/trace 0（audit_1000: unrelated_calls_zero=true、unrelated_trace_zero=true、alive_workers 仅 2 个命中插件）。
- 8 群并发（综合首轮）：对照 p95 17.874ms、500 启用 19.941ms、1000 启用 18.653ms；零命中消息候选 0，宿主路由 p95 0.031–0.048ms；1000 启用时仅 2 个 worker 常驻、PSS ~42MB、启动 ~0.65–0.70s、冷首条 80–101ms。
- 安装耗时（CLI 逐个安装 1000 个签名包）：325.9s（随 packages.json 增长线性变慢）；10 个以内秒级，28 个真实插件安装 ~数秒。该耗时仅影响批量首次装机，不影响运行态。
- 高扇出与 500 档对照（早期 2.x 测量）：同步 N=64 p95 444ms、N=128 超预算抖动、观察 N=200 p95 47ms 且 10000 观察无丢弃；原始旧文档已随 v2 清理。

## 4. 2.x 既有基线（保留）

2.1.1 与 2.0.1 对照数据（早期测量，旧文档已清理）：固定命中 2 个、500 启用 p95 13.8–14.0ms、增量 0.409ms；500 启用单条相对 2.0.1 原版 11.3s → 13.8ms；路由 p95 0.045ms；热路径索引修复后 queue p95 1–2ms、端到端 p95 11–14ms。

## 5. 3.1.0 批量安装（1000 包）

- 3.0.0 逐包 CLI 安装 1000 个 2.4 MiB 探针包：**325.9 s**（每包重写 packages.json/config.toml，O(n²) 增长）。
- 3.1.0：`acumen install --batch <目录>` 一次加载/一次落盘，状态改用紧凑 JSON，缓存 Android API 探测（此前每包 spawn 一次 getprop，约 15ms/包），包内文件写入延迟到批量末统一 sync，并改用 ring 硬件加速 SHA-256。
- 3.1.0 实测：**5.645 s**（1000 包、2.3 GiB、2.42 ms/包，state 1.34 MiB、config 36 KiB），相对 3.0.0 记录基线约 **57.7×**；单包 CLI 兼容保留，`--batch` 支持目录与换行清单。
- 原始结果：`docs/install-results.json`；复现脚本：`python3 scripts/bench_install.py`。
- 失败语义：批量中遇到损坏包立即停止并落盘此前已成功的包，修好后重跑幂等补齐（`tests/faults.py` 覆盖截断/摘要篡改/不可信签名/更新中断与恢复）。

## 7. 3.11.x 长期记忆全文检索（生产 305 万条实测）

- 背景：3.11.0 首次上线时发现 FTS5 表同时存原文/元数据会让高频词（如「表情」）在 BM25 排序时物化全部命中内容，单查 3.7 秒；3.11.1 改为「FTS5 只存 tokens + 普通 docs 表主键回表 + 延迟建二级索引 + 窄筛选回退 LIKE」，重新全量索引后复测。
- 索引：3,017,594 条有文字消息（源库 3,057,262 条），索引库 1.17 GiB；全量首建约 4 分 40 秒（后台，期间双 Satori 正常收发）；重启复用零重建；增量新消息入库即唤醒，秒级追平。
- 查询（每词 5 轮经控制台 API，预热后）：中位 **12.56 ms**；`今天` 26.7 ms、`群聊` 10.8 ms、`表情` 94.9 ms（p95 263 ms）、`服务器` 15.0 ms、`猫猫` 12.6 ms、空结果 1.1 ms、`服务器 迁移` 2.8 ms、`今天 天气` 4.4 ms。
- 基线：同一 `messages` 表 `LIKE '%词%'` 取最新 20 条中位 **3,762.2 ms**（计数 3.69–3.91 s）；中位提速 **299.5×**；单查最慢 259 ms 仍比 LIKE 快约 14×。
- 筛选：会话 + 常用词走候选放宽/回退后 137–162 ms 且结果数与 SQLite 计数一致（`1097295981` + `猫猫` = 6 条）；近 7 天 + `表情` 46 ms。
- 复现：`python3 scripts/bench_search.py --root ~/dev/acumen3 --out docs/memory-bench.json`；证据 `docs/memory-bench.json`、`docs/production-3.11.1.json`、`docs/prod-ui-results.json`。

## 6. 3.7.0 历史消息检索与 300 万行承接（实测）

- `messages` 新增索引 `idx_messages_login_msgid(login_id, message_id, timestamp)`；`history_query` 支持按 `message_id` 精确查询。10 万行库实测旧法（拉最旧 200 条窗口再 JSON+字符串扫描）中位 **15.971 ms**、30 次抽查命中 0 次；新索引查询中位 **0.0081 ms**（**约 1966×**），30/30 命中。
- `history import` 承接生产 3,006,997 行 `bot.db`（1.6GB）到隔离副本：全量明细 + 北京时间 `daily_stats` 用 SQLite Backup + 批提交 208.262 秒（**14,438.5 行/秒**），目标主库约 1.99 GiB；重复执行幂等，`daily_stats` 合计精确等于源行数（168,241 行、SUM=3,006,997），绝不双算。
- `history verify` 43.956 秒；归档（同盘 rename 到 `backups/history-archive/bot.db`）45.171 秒；归档后按群查询 15.6 ms、某群近 30 天 `stats` COUNT 约 9.8 ms，历史在 1.6GB 旧库移走后仍毫秒级可见。
- 防撤回内存缓存改 `HashMap` O(1) 查找（替代 6000 条线性扫描）。


## 8. 4.0.0 架构热点基准（release / aarch64 Termux）

- 80k 行 FTS5+jieba 历史检索：冷查询 66.265 ms，500 次热点均值 0.090 ms（修订号结果缓存，条目 2、命中 500、失配 2）→ **740.3×**；索引构建 80k 行 2.23 s。
- 10 万行 `message_id` 精确查询：旧窗口扫描中位 24.264 ms（0/30 命中）→ 新索引 0.0122 ms（200/200 命中）→ **1983×**。
- 系统日志增量缓存（20 文件 × 4000 行 / 9.14 MB）：冷读 868.92 ms → 热读中位 4.93 ms → **176.3×**。
- 80 条回执批量对账：HTTP list 调用 80 → 1（80×），0.0555 s；控制面 `/api/state` 200/304 中位 ~4.3 ms。
- 原始数据：`docs/architecture-bench-4.0.0.json`；复现：`cargo run --offline --release -p acumen-history --example bench`。

## 9. 5.0.0 统一适配器契约热点基准（release / aarch64 Termux）

- 能力快照取用（新增）：模拟适配器 HTTP 端点返回 capability JSON，客户端逐次请求 + 解析 + canonical digest，平均 0.8413 ms（120 轮）；宿主持久化/SDK 30s 缓存的快照查询平均 0.0019 ms（200k 轮）→ **440.1×**。复现：`cargo run --offline --release -p acumen-adapter --example capability_bench`。
- 媒体流式上传：宿主/适配器统一以 64 KiB 分块流式构造 multipart body，替代整文件读入内存；对 64 MiB 文件峰值工作缓冲从 64 MiB 降至 64 KiB（**1024×**），WX/QQ 落盘同时增量 SHA-256，避免整文件拷贝与额外读取。代码路径：`crates/adapter/src/hub.rs::upload_media_file`、`crates/host/src/services/media.rs`、`satori-wx/native/tempstore.cpp`、`satori-qq/.../Resources.java`。
- 发送/对账：`SendReceipt`/`RetryClass` 统一后，`unknown` 不自动重发，80 条回执批量对账仍为 1 次 HTTP（80×）；`tests/receipts.py` 29/29 通过，`tests/e2e.py` 58/58。
- 原始数据：`docs/architecture-bench-5.0.0.json`；详细架构：`docs/architecture-5.0.0.md`。

## 10. 5.1.0 架构升级：构建缓存、宿主管线与流式媒体实测（release / aarch64 Termux）

- 宿主 release 二进制：5.0.0 发布产物 40,183,264 B → 5.1.0 26,213,080 B（**-34.8%**）；升级前 HEAD（`89926cf`）隔离重建 32,562,120 B → **-19.5%**。release 配置：thin LTO、`codegen-units=8`、strip debuginfo、panic abort；对比测试 cgu=1 为 22,013,344 B/268.715 s，cgu=8 为 26,990,576 B/127.603 s，最终隔离实测 159.746 s（`docs/performance/profile-codegen-units.json`）。
- 构建：外部缓存目录隔离 target/dex/APK/日志；dev 冷编译 63.534 s（升级前 62.123 s），增量重建 0.632 s（升级前 0.720 s）；WX 暖构建 2.8 s（按源文件原生对象缓存），QQ 暖构建 4.1 s（javac 增量 + D8/原生摘要缓存）；源码工作区无 `target/`/`build/` 产物。`docs/performance/build-cache-timings.json`。
- 宿主启动/READY：初始快照 1079.227 ms → 5.1.0 **843.246 ms（-21.9%）**；生产进程观测 11 进程 / 160,844 KiB RSS（`docs/performance/after-architecture-upgrade.json`）。
- 实时探针（`acumen-mock-satori` + probe 插件，`scripts/araea perf live`）：事件端到端 **14.078 ms**；32 频道发送吞吐 **204.452 msg/s**；1 秒慢发送期间控制面 p95 **9.438 ms**（max 10.936 ms）；32 MiB 流式上传宿主 RSS 峰值仅 **+940 KiB**（56,716→57,656 KiB，639 ms），mock 夹具自身缓冲峰值 94,596 KiB 单独记录、不冒充宿主数据。
- 原始数据：`docs/performance/live-mock.json`、`after-architecture-upgrade.json`、`after-architecture-upgrade-build.json`、`baseline-5.0.0.json`、`baseline-pre-upgrade-build.json`；架构与边界详见 `docs/architecture-upgrade.md`。

## 9. 6.0.0 控制台性能（真实 Chromium 390×844 mobile，生产只读）

- 预压缩 gzip 签入 console bundle（34 条签名资源含 11 .gz）+ `Cache-Control: immutable` + ETag/304；`/api/state` 等 JSON gzip（生产 state 73,486 B）；Service Worker 外壳缓存静态资源。
- 冷启动传输 1400→312 KB（**4.49×**）、JS 677→153 KB（**4.42×**）、CSS 366→56 KB（**6.54×**）、请求 20→11；暖启动传输 311→81 KB（**3.84×**），静态资源 0 网络字节且可离线打开外壳。
- 抽屉拖动 60 帧中 56 帧真实位移（旧版 0 帧，仅遮罩闪动），每帧更新 0.705 ms；命令面板首开 33.4 ms、输入筛选 2.63 ms；切页 82.5 ms（基线 91.1 ms）；冷启动 FCP 中位 84 ms / DCL 106 ms（Termux 本机多次采样）。
- 证据 `docs/performance/console-6.0.0.json`、`docs/performance/console-6.0.0-baseline.json`、`docs/performance/console-6.0.0-production.json`；复现 `node scripts/ui_perf_v6.mjs <console-url>`。

## 11. 7.0.0 全量智能体数据库查询（生产 2.5 GB 主库，release / aarch64 Termux）

- 背景：全量档模型需要像 Agent 一样看数据库；常规做法由 shell 工具每次 `sqlite3 -readonly` 启动进程查一次，进程启动与冷开库占绝大部分时间。7.0.0 新增宿主 `db_query` 服务：只读 SQLite 连接（`OPEN_READONLY`，存储层拒写）复用连接池与每连接 384 条预编译语句缓存，`spawn_blocking` 执行并限制 20 秒/500 行/单格 8000 字。
- 同库同索引查询对照（生产 `~/dev/acumen3/data/acumen.db` 2.5 GB、`idx_messages_login_group_time` 覆盖范围，输出 20 行；30 轮，预热后）：
  - 基线（每次 spawn `/data/data/com.termux/files/usr/bin/sqlite3 -readonly <db> <query>`）：中位 **6.334 ms**（p95 8.6 ms 量级）。
  - 新路径（`Db::open_readonly` + `query_limited` 预编译缓存）：中位 **0.017 ms**（mean 0.017 / p95 0.017 ms）。
  - 提速 **372.6×**（同查询、同数据库、只读）。
- 复现：`python3 scripts/bench_agent_db.py --root ~/dev/acumen3 --out docs/agent-db-bench.json`；底层示例 `crates/storage/examples/agent_db_bench.rs`；证据 `docs/agent-db-bench.json`。
- 同时修复记忆页搜索框被通用 `input[type=search]` 规则压到 13px 的样式回归（`usability.css` 最终层固定 16px），真实 Chromium `mem.page_layout` 恢复通过；`tests/memory_search.py` 37/37。

## 12. 9.0.0 控制台配置定位与回到顶部（真实 Chromium / 2000 段压力基准）

- 背景：插件配置项多（OAI/搭话等 7+ 分区、几十字段），移动端需要常驻定位条、滚动高亮与一键回顶。常规实现每帧读取所有分区 `getBoundingClientRect()` 并重写全部链接状态；新实现只在渲染/筛选/展开/resize 时缓存分区偏移，滚动事件用 rAF 合并，仅当前分区变化时写 `active/aria-current`，进度线用 `transform: scaleX()`。
- 2000 段配置压力基准（同 `.cfg-group` + 定位链接结构，120 帧 × 3 轮取中位）：常规 **8.669 ms/帧**（work 1,040.3 ms）→ 缓存偏移 + 二分 + 仅变化写 DOM **0.060 ms/帧**（work 7.2 ms），**144.5×**（`docs/performance/console-9.0.0.json`，复现 `node scripts/bench_config_nav.mjs <console-url>`）。
- 真实控制台 OAI 配置（10 个可见分组 / 7 个定位 chip，390×844）：筛选输入同步处理中位 **0.9 ms**、分区跳转中位 **2.0 ms**、回顶 handler **1.2–2.4 ms**（~32 帧平滑滚动完成）；工具栏吸顶 `top gap = 0px`，定位跳转目标落在工具栏下方 10px。
- 资源：`console.css` raw 443,546 B、gzip 约 70.6 KB；`app.js` raw 554,353 B、gzip 约 158 KB；删除未使用 `sprout.svg` 与 `.home-lead` 死样式；SW 9.0.0 外壳查询串 `?v=9.0.0` 修复旧 CSS 缓存。

## 13. 12.1.0 统计引擎 v3（3.15M 生产库副本）

- 引擎演进：在 12.0.2 的 `stats_daily_agg` / `stats_hour_agg` / `stats_reply_agg` 基础上新增 `stats_mentions_daily` 艾特日物化表（INSERT/DELETE 触发器 O(1) 维护，回填按 `message_id:from_user:to_user` 去重）、`stats_user_profiles` / `stats_group_profiles` 资料触发器、`stats_agg_v3` 幂等重建与启动后台回填；整日聚合同步改为直读聚合行由 Rust 端汇总（消除 SQL GROUP BY 排序/聚合开销），新增 `idx_stats_agg_user_day`、`idx_stats_reply_cover`、`idx_mentions_daily_cover` 覆盖索引；精确结果缓存键含 `Db.revision`、授权身份与规范化参数（去 token），写操作即时失效。
- 基准（`python3 scripts/bench_stats_sql.py 7`，3,148,744 条消息 / 177,029 聚合行 / 20,670 资料 / 6,075 艾特日行，5 轮中位，`docs/performance/stats-2.1.0.json`）：
  - 7 天完整统计 SQL：旧 15 条全表聚合 **486.05 ms** → 新引擎 10 条查询 **5.86 ms**，**82.9×**；冷缓存（`PRAGMA cache_size=1`）710.58 → 6.32 ms，**112.4×**；精确状态缓存命中 >1000×。
  - 分项提速：小时活跃 71.9×、被回复 83.2×、艾特榜 5.8×、艾特走势 12.1×；新引擎单查询：事实聚合 2.83 ms、艾特榜 0.83/0.98 ms、艾特走势 0.35 ms、被回复 0.56 ms、首见日 0.008 ms、资料 0.05 ms。
- 生产级 release 实测（生产库副本 3,148,745 消息，release 宿主 + stats 2.1.0）：`!统计 本群 近7天` 宿主查询 13–22 ms、端到端回复约 55–60 ms；自然语言字数/艾特/发言榜约 55–60 ms；所有群近 7 天走势 171 ms（180,919 条消息）；生产 3,151,213 消息首次启动回填完成后聚合 177,214 行、艾特日表 6,271 行、资料 20,677 条。
