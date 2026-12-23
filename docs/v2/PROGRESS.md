# 知微 Acumen 2.x 进展（2.1.1）

更新时间：2026-12-23。工作区 ~/dev/araea/acumen（master，2.0.1 b52ca56 之后推进到 2.1.0）；生产 ~/dev/acumen（1.167.0）仍在切换前。

## 总体进度：约 96%（生产已切换到 2.1.1）

- 核心架构与规模验收完成：路由索引、按需分发、观察队列、进程预算/单飞冷启动/排空换代、热路径 SQLite 索引、跨账号隔离、legacy 历史查询/幂等导入、webshot 整页切片与压缩降质、探针包与三套性能脚本、全部回归。
- 2.1.1 发布与生产切换收尾（TUF/GitHub Release/隔离灰度、生产 migrate --plan/apply/verify）完成后可到 100%；oai/ambient 等高级能力仍为已知缺口（见下）。

## 2.1.1 已完成（功能与 2.1.0 相同，补包签名兼容）

- 路由与分发：SubscriptionFilter 增加 command_only、keywords_any、exclude_keywords、media_any、links_only、reply_only、mentions_self、platforms、logins、config_groups_key；订阅声明增加 observe。Index 按 hook→topic（精确/通配）分桶，命令表 HashMap + 非前缀最长匹配（首字符分桶）；索引随安装/禁用/热更/回滚/配置变更整对象原子替换。纯命令只投归属功能 + direct 条件命中功能；同功能去重、同步优先观察、消费短路、改写后重解析命令并重算候选（已调功能不重复）；sent 钩子走同一索引。
- 观察队列：每功能有界 FIFO（ACUMEN2_OBSERVE_QUEUE 默认 256，单消费者保持功能内顺序），同功能同步调用前等待此前观察任务排空；满队列丢弃并计数/限频日志、超时 ACUMEN2_OBSERVE_TIMEOUT_MS 默认 30s 取消计数、不重试，默认 at-most-once；宿主关闭/停用/换代时观察任务按令牌失效计数。
- 进程预算与调度：默认上限 min((packages×2).clamp(16,128), max(8,(MemAvailable_MiB-96)/10))，ACUMEN2_MAX_WORKERS / ACUMEN2_IDLE_TTL_MS 显式控制；ensure/init 预热/换代共用单飞闸合并并发冷启动；容量满只淘汰空闲 LRU（优先冷门，在途不淘汰）；换载/禁用/卸载/升级/退出登记 retiring 并排空在途 RPC（升级 30s、禁用/卸载 10s、退出 2s 兜底），排空期间旧代仍可完成回执/发送调用，令牌仍绑定旧代；init 预热计入预算；插件 stdin 关闭后快速退出，SIGKILL 宿主不遗留孤儿进程。
- 观测：/api/state 新增 dispatch（候选/调用/排队/处理/路由耗时 p50–p99、观察入队/完成/失败/超时/丢弃、events_dropped 与原因、逐功能计数、最近 64 条 flows）、routing（generation、命令数、各 hook 路由数、init_features）与 budget（max_workers、idle_ttl_ms、live_workers、observe_pending、observe_timeout_ms）；worker 快照含 calls/start_reason/started_ms/idle_ms；宿主启动日志写 dispatch budget；唤醒/回收原因写日志。
- 热路径索引修复：receipts 仅 op_id 索引导致每秒对账全表扫描持写锁，50k 回执时约 60–120ms 周期停顿；新增 receipts(status, created_at)、receipts(status, next_reconcile)、messages(login_id, group_id, timestamp)、messages(login_id, channel_id, timestamp)。同条件 queue_ms p95 30–45→1–2ms，端到端 p95 70–129→11–14ms。
- 历史快照与跨账号隔离：acumen2 legacy status/query/import/verify 只读查看 data/legacy/bot.db、强制账号限定查询、SQLite ATTACH 分批幂等导入 messages（event_id=legacy:<platform>:<self_id>:<id>，login_id=platform:self_id）、按账号 count/sum/min/max 校验并记录 meta；history_query/stats_query/activity_query/text_corpus 追加 login_id=grant.login_id 过滤。
- webshot 整页：宿主 screenshot 新增 full_page（CDP 导航、量 scrollHeight、min_height/max_height、24M 像素预算整页截取，原始 PNG 写 cache/full-*.png 返回 raw_path，宿主不依赖 image）；webshot 插件用 image crate 按 slice_height 切片（最多 8 片，超出自动放大每片覆盖全页）、PNG 超 max_image_kb 转 JPEG 逐级降质（15 步降到 35）、仍超则每档等比缩小 0.85（最多 5 档）；PNG 预算内保持单图 shot.png 与旧测试兼容；CDP 失败记录并回退单屏视口。
- 测试与工具：新增 crates/probe-plugin（通用清单探针，支持回显/改写/延迟/观察/查询探针，兼容 2.0.1 旧宿主无 ACUMEN2_PACKAGE_DIR 回退）；tests/v2_routing.py（75 项）；scripts/v2/bench_scale.py（500 包分段、零命中、8 群、审计、支持基线模式与 --out）、bench_paired.py（交替配对验收）、bench_fanout.py（同步/观察高扇出饱和与过载）；mock-satori outbox 增加 offset 增量读取。

## 本轮验收证据（全部通过）

- cargo test --locked --workspace：通过（0 failed）
- scripts/v2/assert-boundaries.sh：通过（默认只构建 acumen-host，宿主依赖图无业务插件与 image/plop 等重媒体库）
- tests/v2_page_size.py：1/1
- tests/v2_features.py：57/57
- tests/v2_plugins.py：247/247（新增 webshot.fullpage_sliced / fullpage_dimensions 480×1200+1200+1120 / fullpage_compress_jpeg 55,661B≤60KiB / fullpage_compress_budget）
- tests/v2_e2e.py：58/58（含 SIGKILL 断电恢复、迁移数据复制、TUF 回退拒绝、锁版/回滚）
- tests/v2_routing.py：75/75（冷启动单飞、命令/关键词/媒体/改写/消费短路/sent、观察饱和/超时/不重试/顺序、预算淘汰与在途保护、空闲回收重启、init 预热、升级/禁用/回滚路由一致与在途回复、legacy 导入/校验/幂等/账号隔离、运行中跨账号查询隔离）
- scripts/v2/ui_audit.mjs：19/19（版本号同步 2.1.0 后待最终复验）
- 规模验收：见 docs/v2/PERFORMANCE.md 与 docs/v2/paired-results.json、scale-results.json、scale-baseline.json、baseline-audit.json、fanout-results.json、scale-results-samples.json。

## 关键实测摘要

- 固定命中 2 个（交替配对，5 轮×1000 条，100 条/秒）：对照 2 包 p95 13.613ms，500 启用 p95 14.022ms，增量 0.409ms ≤ max(1.361ms, 2ms)；每轮调用/候选 2000/2000、缺失 0、重复 0；无关插件调用/唤醒/trace 0。
- 分段 2 包 / 已装500仅启用2 / 100 / 300 / 500：单群 p95 12.95 / 13.64 / 13.30 / 14.18 / 13.80ms；8 群 18.31 vs 18.10ms；零命中候选 0、路由 p95 0.042–0.045ms；常驻 worker 恒 2、回收 0、唤醒 2；PSS 24.5MB→31.2MB（500 份清单/索引）；宿主启动 404→608ms；冷启动首条命中 48.5→102.5ms。
- 2.0.1 原版对照（b52ca56 保存二进制 + 同批探针）：500 启用单条完整处理冷 11,892.5ms / 暖 11,306.2ms（调用全部 500 插件、500 行 trace、128 worker、PSS 311MB）→ 2.1.1 13.8ms p95（2 次调用、2 worker、PSS 31.2MB）：约 116–819 倍。
- 高扇出：同步 N=0/16/64 p95 8.4/29.9/444.1ms；N=128 超过预算 128 触发 53 次回收/181 次唤醒，p95 25.4s；同步 N=200（预算128）p50 5.6s/438 回收。观察 N=0/50/200（预算256）主链路 p95 14.4/25.3/47.2ms，观察入队 0/2500/10000 全部完成（0 丢弃），N=200 PSS 485MB；观察 N=200 预算 32：1381 唤醒/1352 回收、10050 调用只完成 6362、33/50 回显收到（预算过小抖动）。

## 明确缺口与降级（如实记录，后续补齐路径）

- oai：仍为房间对话/多供应商/模型列表/oai.complete 服务与纯文本回复。未迁：联网搜索/网页抓取、带权限与审计的工具执行沙箱（终端/文件/群聊工具）、M3E 卡片图与长文分页、语音转写/视觉理解、图像/音乐/视频生成、MJ 放大、收件箱/提醒/面板/打断追加。缺口前期能力需宿主通用工具沙箱、媒体适配层与搜索/抓取服务，再接回插件与配置。
- ambient：仅人格/档案/群规/语感文件、滚动窗口、判定/点名/别名/@/搭话指令、冷却与小时限速、oai 服务发言。未迁：世界模拟（作息/身体/激素/病/天气/钱包/关系）、情绪与心思、复盘学习、群管动作、语音图片理解、高峰计价模型、定时扫群、管理面板。
- video_parse：yt-dlp 作为所有平台取片后端，未复刻 1.x 的 B 站原生 API 清晰度编排、抖音/快手原生解析与 egress 出网闸；单文件上限 64MiB；真实平台风控/登录墙未在线验证。
- song：仅 B 站搜索 + 可选 LLM 挑歌（需插件配置） + 经 video_parse 取片/宿主下载 + ffmpeg 抽 m4a；未迁 B 站登录与更多音源；真实登录墙/限流未在线验证。
- autoreply：合并转发仍为顺序文本/分段发送，未复刻合并转发电商气泡（需平台合包协议验证）。
- GLES：具备工作台待出库拉取、PDF 原单/速查合并打印与筛选重发；打印 App 本机目录状态联动、新单自动附送与完整滚动长图速查未复刻。
- oai/ambient 等与真实外部服务（AIHOT/B 站/抖音/YouTube/LLM 供应商）只经本地模拟端验证；真实 16KiB 页设备、息屏长时功耗与唤醒次数、真实 QQ/微信线上高并发与风控、10 万级历史数据迁移耗时未在真机条件验证。
- webshot 整页：已按视口整页截取 + 固定高度切片；未在旧 1.x 的文本行盒缝隙避让算法上逐行对齐（当前为等分/最多 8 片放大切片），超长页到 max_height 或像素预算后的截断只在日志声明。

## 风险与限制

- recall sent 钩子以短期 grant 通知；跨群广播 grant 渠道为目标渠道；多登录按 login|channel|trigger 入库。
- oai 密钥只存插件数据目录 0600 config.json；配置表单 providers 与指令接入 local_providers local 优先。
- 观察订阅为 at-most-once；满队列丢弃新任务并显式计数/限频日志，不阻塞主链路、不重试（避免重复副作用）；需要对每条事件可靠投递的业务应使用同步订阅或自行持久队列。
- 进程预算默认按已装包数与 MemAvailable 收紧；实际仅热命中插件常驻；high fanout 同步订阅超过预算会进入冷启动/回收抖动（属容量上限，需合并插件或提高 ACUMEN2_MAX_WORKERS）。
- SQLite 保持 WAL + synchronous=NORMAL；回执对账/历史查询/统计/语料均按 login_id 隔离；legacy 导入为可中断分批插入，重复执行只补新行。
- 迁移后 Satori 模块连接：旧配置 bots 使用 module=satori_qq/satori_wx 且未写 url 时迁移器列为冲突并仅保留 legacy_bots_raw，生产切换前需把本机模块的端口/令牌写入新实例 bots（端口/令牌不入库）。

## 发布与生产切换（已完成，2026-12-23）

- 版本 2.1.1 已发布：GitHub Release https://github.com/araea/acumen/releases/tag/v2.1.1（host gz、离线集合、TUF 备源仓库 tar、SHA256SUMS；v2.1.0 旧发布已删除）。TUF 阿里云隔离仓 /var/www/bot-updates/acumen-v2 已合并旧 metadata/targets 并原子发布：timestamp version=7、87 个不可变 targets（2.0.0×3、2.0.1×28、2.1.0×28、2.1.1×28），控制台资源 console/2.1.1 原子上线并保留 2.0.0/2.0.1/2.1.0。在线隔离实例用 2.0.1 旧宿主 update check/apply 将 echo、oai 升到 2.1.1 成功；2.1.1 宿主安装 2.0.1 旧包、2.0.1 旧宿主安装 2.1.1 新包均通过。
- 生产切换：旧 ~/dev/acumen（1.167.0，runit 服务 acumen 与管理面板 acumen-panel）已用 /usr/bin/acumen stop --all 停止（服务标记 down，旧目录/配置/数据原样保留）。使用 2.1.1 release 宿主执行 migrate --from ~/dev/acumen --plan → apply 到独立根 ~/dev/acumen2：verify 20/20 通过；legacy/bot.db 1.798GB 备份耗时 3.9s；数据目录与 28 个功能配置/启用意图复制完成；按本机 Satori 模块实际端口/令牌填入 bots（satori_qq 127.0.0.1:3001 空令牌，satori_wx 127.0.0.1:5601 模块令牌；令牌只写实例 config.toml 0600 不入库）；从 TUF 安装 28 个 2.1.1 包（4 个因公网下载响应中断改用离线本地同签名包安装，全部 28 个版本 2.1.1）。
- 新宿主通过 runit 服务 /data/data/com.termux/files/usr/var/service/acumen2 运行（ACUMEN2_HOME=/data/data/com.termux/files/home/dev/acumen2）。上线后实测：28 插件加载、7 个 init/demand worker、两条 Satori 连接（wechat:wxid_8zxjsghrk8vz41、red:3373167460）online=true events_live=true，处理真实入站事件 44+、候选 20+、调用 21+、回执 sent 32+、messages 持续增长、doctor ok、host 日志 0 error/warn；legacy 快照可读并可查询（status counts.message_records=3,006,997；按 login red:3373167460 查询返回最近记录）。
- 回退方法：先停新宿主（sv down acumen2 或 touch /data/data/com.termux/files/usr/var/service/acumen2/down && sv down acumen2），确认无 acumen2 进程后再启动旧实例（/data/data/com.termux/files/usr/bin/acumen start，必要时 acumen log/status 核对）；旧 ~/dev/acumen 未被修改、旧 bot.db 快照与配置仍在；~/dev/acumen2 保留在途数据可导出。
- 发布后补齐的 2.1.1 修正：db.rs SQLite backup_to 去掉 50 步上限以支持 GB 级 bot.db（生产迁移实际用到）；正常空闲回收/换代停止不再记入 worker_errors/崩溃退避（生产重启后 worker_errors=[]、两条 Satori 仍 online/events_live）；tag v2.1.1 与发布附件更新为含这两项宿主修正的二进制，TUF 包内容不变。
