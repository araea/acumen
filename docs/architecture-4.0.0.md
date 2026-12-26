# Acumen 4.0.0 架构分层与边界

## 1. 三仓职责（硬边界）

| 仓库 | 只负责 | 明确不负责 |
| --- | --- | --- |
| `acumen` | 宿主进程、插件生命周期、权限/范围、调度、存储事务、统一协议编排、媒体/历史/回执、控制台 API 与 UI | 微信/QQ 内核注入、账号登录、平台协议细节、按平台形状猜目标 |
| `satori-wx` | 微信内核适配、账号/READY/事件、媒体上传、发送实现、平台资料声明 | 业务规则、插件逻辑、跨平台目标选择 |
| `satori-qq` | QQ 内核适配、账号/READY/事件、媒体上传、发送实现、平台资料声明 | 业务规则、插件逻辑、跨平台目标选择 |

共享 `contracts/satori-link/v1`（schema + fixtures + validate/smoke）由三仓同步，哈希由 `sync-manifest.json` 固定；`validate.py --all-repos` 校验 schema、错误重试规则、回执/分页 payload 与三仓哈希一致。

## 2. Acumen 宿主 crate 边界

| crate | 边界职责 | 关键不变量 |
| --- | --- | --- |
| `acumen-contract` | 规范登录 ID（`platform:self_id`）、`AccountIdentity`/`SessionEpoch`、适配器声明的 `PlatformProfile`/`PlatformCatalog`、统一目标解析 `TargetSpec`/`ConversationRef`、错误分类与重试规则、发送状态 `confirmed/unknown/partial/failed` | 不按 `wxid_`/`@chatroom`/纯数字猜平台；平台前缀、私聊/群聊前缀、自聊落点、拒绝形态均来自适配器资料 |
| `acumen-storage` | SQLite 连接池（WAL、单写连接 + 只读池）、预编译语句缓存、显式事务 `Db::transaction`、迁移与备份 | 事务归存储层；业务层不手拼跨语句隐式事务 |
| `acumen-adapter` | Satori 连接生命周期、READY/login 解析、会话 epoch、事件归一（剥离平台扩展字段）、XML 内容解析、上传/列表/读取/发送 | 仅消费适配器资料；未知/跨账号/旧会话事件拒绝或标记；发送带幂等键与 `confirmed/unknown/partial/failed` 映射 |
| `acumen-bus` | 入站事件 actor：事件 ID 去重、按 login session epoch/sequence 门控、迟到旧会话丢弃/显式标记、每会话队列、指标 | 无锁跨 await；状态由 actor 串行持有 |
| `acumen-auth` | 授权 `Grant` 生命周期（绑定 login/platform/adapter/self_id/session_id/session_epoch）、权限检查、范围匹配、统一目标解析与跨账号/跨平台显式校验 | 禁止按 ID 形状推断；拒绝缺失平台/账号歧义；跨平台/跨账号需要显式目标或 `broadcast`/allowed_targets |
| `acumen-outbox` | 回执状态机与审计表 `receipt_audit`、幂等键复用（unknown/pending 不盲重发，failed 可重开）、对账补丁、重试计划、回声去重 actor | 每次发送有 receipt_id + idempotency key + 状态审计；`confirmed` 对线网序列化为 `sent`，DTO 暴露 `confirmed/state=confirmed` |
| `acumen-history` | FTS5 + jieba 检索、按索引修订号缓存查询结果、30s 新鲜度、读写分离、历史承接 | 索引构建/查询不阻塞宿主写事务；缓存失效以修订号为准 |
| `acumen-scheduler` | 任务表存储、原子 claim/finish/fail/disable/cancel、`Scheduler` actor 与到期循环 | 调度状态由 actor 持有，不在锁内 await |
| `acumen-package` | Ed25519、信任信封、包格式/签名、平台约束校验 | 平台环境 `PlatformEnv` 注入，不探测 Android；错误返回 Result，不 panic |
| `acumen-media-core` | 图库上传/读取/缩略图/删除校验与图像处理、资源句柄 `ResourceStore` | 领域错误不带 axum/HTTP 类型 |
| `acumen-host` | 组合根与薄 HTTP：console 仅解析/响应，业务在 services/pipeline/receipts/directory/history/social/jobs 等领域模块 | 领域服务不依赖 HTTP；控制台仅做参数解析、鉴权、序列化和状态码映射 |

### Host 模块拆分

- `services/{mod,social,group,history,kv_schedule,network,media,dispatch,catalog,receipts_svc,resources,directory,jobs,admin}.rs`：按领域拆分的 RPC 服务。
- `receipts/{mod,store,reconcile,retry,send,tests}.rs`：回执状态机、对账、重试、发送与测试。
- `console/{mod,state,config,gallery,search,plugins,receipts,jobs,logs,directory,migrate}.rs`：HTTP handler 仅做协议层工作。
- `pipeline/{mod,record}.rs`：入站事件记录与插件调度。
- `directory.rs`：目录与目标校验领域逻辑（与 HTTP 分离）。
- `gate.rs`：`TxnGate`/`KeyedGate` actor 化串行票据；异步临界区不使用跨 await 的 `MutexGuard`（`rg '\.lock\(\)\.await' crates/host` 为空）。

## 3. 身份、会话与目标统一

- 登录身份：`canonical_login_id = "{platform}:{self_id}"`，平台 token 归一为小写；`AccountIdentity` 绑定 platform/adapter/self_id/session。
- 会话纪元：READY 携带 `session.id/epoch`；事件 envelope 携带 session/epoch/sequence；适配器赋值 `session_id/session_epoch/sequence/late_session`；event_id 带会话作用域，重连后序号重置不撞旧事件 ID。
- 迟到/旧会话：adapter 拒绝未知登录/跨登录事件；bus 按 login 维护最新 epoch/sequence，旧会话事件丢弃或显式标记 `late_session`；grant 绑定 session_id/epoch，worker 用旧会话 grant 调用服务被 `stale_session` 拒绝。
- 目标统一：所有插件/控制台/CLI 目标经 `parse_target_spec`/`Target::parse` 解析；支持 `platform:kind:peer[|login]`、`kind:peer`、`platform:peer`、`peer`（仅使用显式默认平台）。未指定平台且无法从授权上下文/显式配置确定的，报错不猜测。
- 平台资料：`PlatformProfile` 由适配器 READY 声明（aliases、private/group 前缀、avatar 模板、self_chat、peer_reject_prefixes/suffixes）；宿主合并为 `PlatformCatalog`，插件通过 SDK `avatar_url`/`platform_info` 消费。

## 4. 发送可靠性与回执

- 发送请求必须带幂等键（宿主生成 `package|login|channel|op_id` 或 receipt 派生）；HTTP 头编码为可见 ASCII 百分号形式。
- 状态语义：`confirmed`（线网 `sent` 兼容）、`pending`、`unknown`、`partial`、`failed`、`unverified`；`unknown/partial` 不盲目自动重发，靠回声/消息查询/人工对账收敛。
- 回声 actor：按 message_id、内容指纹（去空白大小写）、媒体指纹去重，确认 pending/unknown 回执；注册/确认不阻塞发送主链。
- 审计：每次状态转换写入 `receipt_audit`（from/to/actor/session/message_ids/idem_key/detail），同时关键状态镜像到旧的 `audit` 表保证控制台兼容查询。
- 跨平台发送：显式目标解析后绑定目标账号的 login/platform/self_id/session，再生成回执与幂等键；不会把源账号登录信息写进目标回执。

## 5. 锁与异步

- `TxnGate`：配置/安装/回滚等事务串行化由 actor 队列发放入场票据，调用方持有普通 Drop 票据，不持有 `tokio::sync::MutexGuard` 跨 await。
- `KeyedGate`：回执对账与 worker 启停按 key（回执 ID 列表排序 / feature）申请票据，避免多 key 死锁。
- `std::sync::Mutex/RwLock` 仅保护内存快照同步临界区，不跨 await；锁中毒统一 `unwrap_or_else(|e| e.into_inner())`。
- 生产路径不依赖 `unwrap()`/`expect()`/`panic!`；错误通过 Result/ProtoError 返回。

## 6. 插件层去平台化

- `oai`、`autoreply`、`anti-recall` 使用宿主归一字段 `event.manual_self`，不解析 `satori_qq`/`qq-client:` 扩展。
- `welcome`、`lurker` 使用宿主 `avatar_url` 与显式账号/目标，不自拼 QQ 头像 URL、不猜默认账号。
- `stats`、`ai-news`、`anti-recall`、`gles`、`live-remind` 目标统一走 SDK `Target::parse`/`Target::from_value`；裸目标只在显式配置默认平台或授权上下文平台时补齐。
- `channel-info`/`group-title` 移除 `qq` 属性回退；`gles` 命令只响应配置目标声明的平台，目录查询显式指定平台；`live-remind` 试发使用配置目标平台提示。
- 生产配置迁移要求：`gles` 订阅接收人改为 `wechat:private:...` / `wechat:group:...`，`live_remind` 目标改为 `red:group:...`；`gles` 状态文件路由键同步迁移以保留 seen/handoff/since。

## 7. 适配器实现端

- `satori-wx`：READY/账号输出 `platform_profile`（aliases、private/group 前缀、self_chat、拒绝 wxid_/gh_/@chatroom 形态等）；登录副本保留 `session_epoch`；`message.create` 服务端幂等缓存；事件/能力输出与契约一致。
- `satori-qq`：`Identity.platform_profile`、`Events` session/epoch、`Capabilities` profile、`Messages` 幂等缓存、`HttpRoutes` 读取 `Idempotency-Key`；44 JVM + qqguard 测试通过。
- `mock-satori`：READY/platform_profile、幂等缓存、回声事件、session epoch 重连模拟；e2e 重连后事件 ID 按会话作用域去重。

## 8. 性能与验证证据

| 热点 | 基准 | 结果 | 提升 |
| --- | --- | --- | --- |
| 历史检索缓存 | 80k 行 FTS5+jieba，冷查询 vs 500 次热查询均值 | 66.265 ms → 0.090 ms | **740×** |
| 10 万行 message_id 精确查询 | `tests/delivery_and_recall.py` | 24.264 ms → 0.0122 ms | **1983×** |
| 系统日志增量缓存 | 20×4000 行 / 9.14MB | 868.92 ms → 4.93 ms | **176×** |
| 80 条回执批量对账 | `tests/receipts.py` | 80 次 HTTP → 1 次 | **80×** |
| 回执/事件批量去重 | `acumen-bus` / `acumen-outbox` actor | 单写事务、事件 ID 去重、回声 O(1) | — |

测试：`cargo test --offline --workspace` 全过（含新 crate 单测）；`tests/satori_contract.py --validate --all-repos` 通过、live 双适配器 18 项；`tests/e2e.py` 58/58、`delivery_and_recall.py` 41/41、`receipts.py` 29/29、`plugins.py` 306/306、`features.py` 61/61、`gles.py` 127/127、`routing.py` 77/77、`host_apis.py` 24/24、`console_pro.py` 69/69；`scripts/assert-boundaries.sh` 通过；satori-wx `tests/run.sh`、satori-qq `test.sh` 通过。原始基准见 `docs/architecture-bench-4.0.0.json`。
