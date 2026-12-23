# 包、签名与仓库

## 包文件

.apkg 是确定性容器：8 字节魔数 AC2PKG01、4 字节大端头长度、UTF-8 JSON 包头，随后按清单顺序拼接文件原始字节。包头包含 format、manifest 与 signature（Ed25519，签名为 acumen2-package-v1 换行加清单规范 JSON）。文件摘要、尺寸、模式在清单里；安装逐项校验并拒绝尾部多余字节。

清单字段：id、version（SemVer）、显示名/摘要/分区/关键词、指令声明（名称、别名、参数、范围、是否要求前缀）、协议区间、平台要求（os/arch/abi/最低 API/页大小）、权限、features（共包时可提供多个功能 ID）、依赖（必需/可选与降级说明）、配置模式、订阅钩子、面板、资源、文件与入口、配置/数据模式版本。

安装前校验：发布者密钥在可信根内、签名、清单合法性、平台/页大小/已测 API、重复路径与目录逃逸、总展开上限、文件摘要。解包到同文件系统暂存目录，同步落盘后原子改名为 packages/<id>/<version>，最后原子替换安装状态；失败时旧版本与旧状态保留。缺必需依赖拒绝安装；可选依赖缺失只告警。权限变化、跨主版本、不可逆数据模式在更新时需要显式确认。

## 信任根与密钥

acumen2 keygen 生成 root/targets/snapshot/timestamp/publisher 五把 Ed25519 密钥。私钥只在 ~/.config/acumen2/keys（0600），可用 ACUMEN2_KEYS 改目录。公开信任根（引导根 + 发布者公钥 + 根签名信任包）编入宿主 crates/host/assets/trust-root.json。实例 trust/trust-root.json 可升级，但引导公钥必须一致且版本不能回退。

## 协议与进程

插件按需启动，stdout 只承载帧，stderr 写日志。空闲 TTL 后回收；每个功能一个当前代次；并发进程上限 ACUMEN2_MAX_WORKERS，超额回收最久空闲者。握手校验协议、ID、版本（开发允许 SemVer 基版本一致的 -dev.N）、权限并自检；换代先完成新进程握手自检再原子切换，旧代立刻撤销发送权并停用旧任务，失败时旧代继续服务。重复崩溃按 500ms 起指数退避，最长 30s；短退避（≤2.5s）在调用时等待，更长直接返回 backoff。

调用令牌绑定功能、包、工作代次、登录、渠道、群、真实操作者与调用链；每次投递签发，返回即撤销。插件只能调用清单声明的权限；发送目标必须在令牌上下文内，跨群/跨渠道拒绝。发送、撤回、群动作有回执与审计；结果不明记 unknown，不盲目重试。资源句柄分块读，单句柄上限 8 MiB，单次读 64 KiB。

## TUF 仓库

- 元数据：metadata/root.json、版本化 <n>.root.json / <n>.targets.json / <n>.snapshot.json、timestamp.json。
- 目标：targets/<sha256>.<文件名>，不可变。
- 发布顺序：先写目标与版本化元数据，确认可达后最后原子替换短效 timestamp.json。
- 客户端持久化已接受的 root/timestamp/snapshot/targets 版本；拒绝时间戳、快照或目标回退；校验长度、SHA-256、角色签名与过期时间；失败保留已装版本且不更新目录。首次引导还要求根元数据未过期。
- 命令：acumen2 repo init --dir <仓库>；acumen2 repo publish --dir <仓库> <包...> [--channel stable]；scripts/v2/publish_repo.py bot <仓库> 通过 SSH 发布到隔离目录 /var/www/bot-updates/acumen-v2/，不触碰 v1 路径。
- 自动更新只在维护窗口内执行兼容更新；锁版、增权、跨主版与不可逆模式不会被自动应用。

## 控制台资源包

acumen2 assets pack --dir res/console-v2 --out <目录> --version <版本> 生成 bundle.json（版本、文件摘要/大小、发布者 key_id 与签名）。acumen2 assets install --src <目录> --root <实例> 验签并校验每个文件后原子替换 resources/console。宿主加载时再次验签，运行中检测到新 bundle 会热替换；被改坏的资源拒绝并回退救援页。

## 服务调用、面板动作与可选依赖

- 清单新增 provides（窄服务名）与 uses（name/optional/fallback）。插件以 service_call 调用提供方：宿主校验调用方已声明该服务与 service 权限，解析提供方，校验调用链无环，再以继承当前操作者与会话范围的短期令牌调用其 service_call。
- 无提供方返回 dependency_unavailable；optional=true 时带 fallback 文案，插件据此降级（如 stats 的可选 news.items 头条）。
- 面板 kind=declarative 由 panel_get 返回数据，panel_action 处理动作；kind=resource 返回签名包内 HTML（CSP 限制、逐文件摘要校验）。危险动作须在清单写 confirm，控制台未带匹配 confirm 时返回 409；动作写审计。
- 权限新增 send_file、broadcast（跨会话发送/广播群动作，仍受全局过滤器约束）、service、member_read、message_read、notify、screenshot；发送与动作仍需有效调用令牌。

## 回执对账、富消息与网络

- 幂等键为 包ID|登录|目标渠道|op_id；同一插件跨账号或发送到不同目标不会互相去重。结果不明（超时、连接中断、5xx）记 unknown，保存期望文本或文件标记与开始时间；reconcile_loop 定期调用 message.list 对账，只匹配 self 账号且不早于发送时刻的消息。确认后更新为 sent 并写 audit，超过宽限期仍未观测到则 failed。等待期间同 op_id 不重发。
- Satori 入站消息解析为 segments（text/at/image/file/quote/forward 等）与 reply_to；Envelope 附 payload 原始事件与 segments。发送支持带 segments 的富文本 content 与 send_file（upload.create 上传后发送，文件须位于插件数据目录）。
- http_request 支持方法/请求头/请求体/超时/字节上限，返回状态码、响应头与正文；http_download 原子写入插件数据目录。两者均做 DNS 解析并拦截回环/私网/链路本地地址，禁用自动重定向，允许通过 ACUMEN2_ALLOW_PRIVATE_HTTP=1 在隔离测试放行。
- matcher_submit 返回 wait_id 并立即返回，匹配事件时以 matcher.matched 通知插件（附短期授权令牌）；matcher_cancel 取消，matcher_wait 保留为最长 15 秒的阻塞兼容；匹配条件支持登录、平台、渠道、群、用户、主题与文本前缀/包含。
- 调度器用原子 UPDATE 抢占 next_run，单任务重叠 tick 跳过，失败记 failures/last_error，reconcile 停用功能时使旧任务失效；schedule.tick 只投递给任务所属功能；schedule_once 提供 1 ms–60 s 一次性定时事件（timer.fired），用于延迟复读等可被后续事件换代取消的条件动作。控制台提供回执列表/对账/失败重试（/api/receipts/{id}/retry）与任务列表/立即运行/停用接口。
- sent 钩子：发送成功且带触发消息 ID 时，通知声明 sent/message.sent 订阅的插件，携带回执 ID、消息 ID 列表、触发消息 ID、目标、文本与短期令牌；回执对账失败写 receipt.failed 审计并在 /api/state 汇总 failed 数。
- 新宿主服务：message_get（message_read，引用消息文本/段）、member_list（member_read 分页成员）、activity_query（history_read 按群统计窗口内发言次数与最后时间）、text_corpus（history_read；无 broadcast 权限时受当前群/渠道约束，512 KiB/50k 行上限）、notify（调用 termux-notification，ACUMEN2_NOTIFY_BIN 可替换）、screenshot（Chromium headless 截图 HTML 或经校验的 URL 到插件数据目录，限制像素/超时/体积，ACUMEN2_CHROMIUM_BIN 可替换）、schedule_once。


## 2.0 本轮补充：服务提供方、超时与 worker

- 服务提供方：`video_parse` 提供 `video_parse.take`（取片服务，供 song 复用，参数 url/channel_id/group_id/user_id）；`oai` 提供 `oai.complete` 与 `oai.status`（供 ambient 等复用模型调用）。song 声明 uses video_parse；ambient 声明 uses oai（optional=true，可降级记录未安装）。
- 超时上限：service_call 可由调用方传 timeout_ms（夹在 100 ms–180 s），SDK 新增 `service_call_with_timeout`；http_request 单次超时上限提升至 180 s，仍受 host 队列/帧限与等待字节上限约束；http_download 单文件上限维持 64 MiB。
- worker 上限：默认值从固定 4 改为按已装包数量自适应 `packages.len()*2` 并夹在 16–128；环境变量 ACUMEN2_MAX_WORKERS 仍可覆盖。28 插件全装时不再因 16 上限反复 LRU 换载。
- 插件数据：`oai/config.json` 保存房间、历史、指令接入的 local_providers 与密钥（0600）；`video_parse/state.json` 保存去重记录；`ambient/state.json` 保存每群窗口与限速时间戳；`song/out/` 为导出临时目录并在结束后清理。


## 2.1 路由索引、观察队列与进程预算

- 订阅过滤/路由（SubscriptionFilter，旧清单缺省为 false/空）：command_only、keywords_any、exclude_keywords（ASCII 不区分大小写子串）、media_any（image/video/audio/file/forward）、links_only（链接段或 http(s) 文本）、reply_only、mentions_self、platforms、logins、config_groups_key（按本功能配置里的群列表键名过滤群消息）、min_chars、groups_only、direct_only、text_prefix_command。另在订阅声明上加 observe: true 表示返回值忽略的观察订阅。校验限制关键词/排除词各 ≤32 项、单项 ≤64 字、媒体 ≤5 项、平台/登录 ≤16 项，热路径不执行正则。
- 索引：宿主加载时按 hook → topic（精确/通配）建桶，订阅路由按 command_only 分到 direct 与 command_owner；命令表前缀 HashMap + 非前缀最长匹配（首字符分桶）。索引随安装/禁用/热更/回滚/配置变更整对象原子替换，在途事件始终用进入时的索引快照。message.created 命令只投归属功能 + direct 条件路由（关键词/链接/引用/媒体/群配置等），纯命令功能不启动无关进程、不构造载荷、不发 RPC；同一功能多订阅命中只投一次，同步命中优先于观察命中；消费短路、改写文本后按新文本重解析命令并重算候选（已调用功能不重复），sent 钩子查询同一索引的 sent 路由。
- 观察队列：每个功能一条有界 FIFO（ACUMEN2_OBSERVE_QUEUE 默认 256），单消费者保证功能内顺序；同一功能同步命中前等待此前观察任务排空（跨功能不等待）。饱和语义：满队列丢弃新任务、计数并限频写宿主日志，不阻塞主链路、不重试；超时语义：单次调用 ACUMEN2_OBSERVE_TIMEOUT_MS 默认 30s，超时取消并计数，不重试（避免重复副作用）；功能禁用/换代/退出时队列任务按停用/撤销令牌失败并计数。默认 at-most-once。
- 进程预算：默认上限 min((已装包数×2).clamp(16,128), max(8,(MemAvailable_MiB-96)/10))，ACUMEN2_MAX_WORKERS 显式覆盖，ACUMEN2_IDLE_TTL_MS 控制空闲回收（默认 120s）。同名功能 ensure/init 预热/换代共用每功能单飞闸，合并并发冷启动；容量满只淘汰空闲 LRU（优先冷门，在途功能绝不淘汰）；回收/升级/禁用/卸载/关闭均先登记 retiring 并等待在途 RPC 完成（升级 30s、禁用/卸载 10s、退出 2s 兜底），排空期间旧代仍可完成回执与发送等宿主调用，令牌仍绑定旧代次。init 预热走同一预算，预算满时跳过并记录日志，不挤占运行中功能。
- 观测：GET /api/state 新增 dispatch（events/candidates/sync_calls/observe_enqueued/done/failed/timeout/dropped、events_dropped_total 与 reasons、route_ms/handler_ms/queue_ms/observe_wait_ms 分位数、features 逐功能候选/调用/错误/超时/唤醒/回收/观察计数、recent_flows 最近 64 条候选与耗时）与 routing（generation、命令数、各 hook 路由数、init_features）与 budget（max_workers、idle_ttl_ms、live_workers、observe_pending 等）；worker 快照附 calls、start_reason、started_ms、idle_ms。唤醒/回收原因写入对应插件日志。
- 整页截图：screenshot 新增 full_page=true（webshot 默认开启）：Chromium CDP 导航、量取 scrollHeight、按 min_height/max_height 与 24M 像素预算拉大视口整页截取，原始 PNG 写入插件数据目录 cache/full-*.png 并返回 raw_path/width/height/page_height/truncated（宿主仍不依赖 image 等重媒体库）。webshot 用 image crate 在插件侧按 slice_height 切片（最多 8 片，超出自动放大每片高度覆盖全页）：每片先 PNG，超过 max_image_kb 时转 JPEG 并从 quality 每次降 15 直至预算或 35，仍超则每档等比缩小 0.85（最多 5 档）；PNG 预算内保持 shot.png 命名与旧行为兼容。失败时 webshot 记录并回退单屏视口截图。ACUMEN2_CHROMIUM_BIN 仍可替换浏览器；私网 URL 继续由宿主 DNS 校验拦截（仅 ACUMEN2_ALLOW_PRIVATE_HTTP=1 放行，webshot 的 allow_private_hosts 不绕过宿主机闸）。
- 历史快照：acumen2 legacy status|query|import|verify --root <实例> 只读打开 data/legacy/bot.db；query 必须用 --login platform:self_id 或 --platform 加 --self-id 限定账号；import 用 SQLite ATTACH 分批 INSERT OR IGNORE（event_id=legacy:<platform>:<self_id>:<id>、login_id=platform:self_id）可中断续跑、重复执行插入 0；verify 按账号比较 count/sum(time)/min/max。插件历史/统计/活动/语料查询统一追加 login_id=grant.login_id 过滤，跨账号不可见。

- 索引与热路径：messages 增加 (login_id, group_id, timestamp) 与 (login_id, channel_id, timestamp)；receipts 增加 (status, created_at) 与 (status, next_reconcile)。1 秒一次的未决回执对账原先因 status 无索引全表扫描并持有写锁，在 50k 条回执下造成约 60–120ms 的周期性消息队列停顿；补索引后 100 条/秒稳态宿主 queue_ms p95 从 30–45ms 降到 1–2ms，端到端 p95 从 70–129ms 降到 9–15ms。
