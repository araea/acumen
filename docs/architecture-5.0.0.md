# Acumen 5.0.0 架构分层与边界（统一适配器契约）

## 1. 三仓硬边界

| 仓库 | 只负责 | 明确不负责 |
| --- | --- | --- |
| `acumen` | 宿主、插件生命周期、权限/范围、调度、存储事务、统一协议编排、媒体/历史/回执、控制台 API 与 UI | 微信/QQ 内核注入、账号登录、平台协议细节、按平台形状猜目标 |
| `satori-wx` | 微信内核适配、账号/READY/事件、媒体上传与读取、发送确认窗口、文件确认、流式上传、平台资料/能力声明 | 业务规则、插件逻辑、跨平台目标选择、通用队列/业务编排 |
| `satori-qq` | QQ 内核适配、账号/READY/事件、内核回调、稳定期、队列、熔断、限频、媒体上传与读取、平台资料/能力声明 | 业务规则、插件逻辑、跨平台目标选择、通用队列/业务编排 |

三仓共享 `contracts/satori-link/v1`（schema + fixtures + validate/smoke + sync-manifest），所有结构变更先改契约并对齐三仓，`validate.py --all-repos` 与 `smoke.py` 是发布前硬门禁。

## 2. 统一适配器模型

两个实现端输出同一套 HTTP/WS 表面，平台内核差异只出现在 `platform_extension` 和各端内核适配代码内：

- **鉴权**：HTTP `Authorization: Bearer <token>` 或 `access_token` query；WS `op=3` token 校验；统一 401/403，WS 4004/4008/4009 关闭码；常量时间比较。
- **READY/session**：`contract/kind/layer/session{id,epoch}/sequence/timestamp_ms/payload` envelope；持久化单调 `session_epoch`、随机 `session_id`；保留 Satori 顶层字段（`logins` 等）兼容旧插件观察面。
- **事件序列与重放**：每会话单调 `sequence`、稳定 `event_id`；断线重连通过 `resume`/`sn` 仅接受同 session 且落在窗口内的回放，过期/跨 session 明确拒绝。
- **心跳**：Satori PING/PONG 与超时关闭（WX 4008/4009，QQ 4008），health/status 记录 last_ping/pong 与心跳统计。
- **能力快照**：`Capability`（digest/version/updated_at_ms/methods/events/elements/actions/unsupported/limits/platform_profile/platform_extension）；canonical JSON digest 在 Rust/Python/C++/Java 四端一致。Acumen 在启动加载缓存并在 READY/重连刷新、校验 digest；插件通过 `ctx.capabilities()`/`ctx.supports()`/`ctx.action_catalog` 按能力选择动作，`satori_api`/`group_action`/`recall` 在宿主侧做能力预检，不再由插件猜平台或直连适配器内部接口。
- **发送回执**：`SendReceipt`（receipt_id/idempotency_key/status requested/sent/count/message_ids/retry_class/error）+ `RetryClass`（never/safe_immediate/safe_after_delay/unknown_outcome）；`sent/accepted` 必须 `never`、`unknown` 必须 `unknown_outcome`、`partial` 必带 error。WX 的本地数据库轮询、确认窗口、文件确认与 QQ 的内核回调、稳定期、队列、熔断、限频、outcome unknown 全部归一到这些语义；`X-Satori-Contract: 1` 返回契约 envelope，旧数组/对象响应仍被宿主兼容解析。
- **媒体**：统一 `MediaRef`（uri/owner_login/mime/filename/size/sha256/max_bytes/streaming/range/ttl_ms/expires_at_ms）与上限 `CapabilityLimits`；上传流式落盘并同时 SHA-256，禁止整文件读取/重复拷贝和无条件 base64；读取支持 HEAD/Range/ETag/expires/owner/sha256 响应头、416 JSON 错误、过期/不存在区分与定期清理。Acumen 流式上传使用 64 KiB 分块 `Body::wrap_stream`，发送/对账按媒体能力预检并在 unknown 时不盲目重发。
- **health/status/错误体**：`GET/HEAD /healthz` 与 `internal/status` 返回公共字段（contract/ok/version/platform_adapter/capabilities/connections/send/events/heartbeat/media/queue/circuit/uptime_ms）及 `platform_extension`；错误统一 `{contract,code,message,category,retry_class,retry_after_ms,diagnostic_ref,platform_error}`，host 根据 retry_class 决定是否重试及退避。

## 3. 宿主侧编排

- `crates/proto/src/satori_contract.rs` 与 `crates/contract` 提供共享类型、canonical digest、MediaRef/SendReceipt 校验与错误分类。
- `acumen-adapter`：持久化平台资料/能力快照到 `state/adapter-state.json`，启动/重连加载缓存；流式上传返回 MediaRef；`message.create` 解析 SendReceipt 并把 `partial/unknown/failed` 映射到宿主 `AdapterError`（`sent_ids`、`ambiguous`、`retry_unsent_ms`、`retry_class`）。
- `acumen-host`：`capabilities_get` 服务输出剥离平台细节后的能力摘要/limits/action_catalog；SDK 提供 `capabilities/limits/supports` 并在插件侧做 30 秒缓存；媒体服务流式 hash/上传/下载；回执对账依据能力与 RetryClass 决策，unknown 走查询/回声/人工对账而非自动重发。
- 插件层清理：webshot 使用 `event.user_official`；ambient 移除 `data.qq`；gles 用 payload 的群标记而非 `@chatroom` 形状；oai 能力查询走宿主 `ctx.capabilities()` 并由宿主能力预检约束 `satori_api` 动作；插件不再包含 `satori_qq`/`wxid_` 猜测逻辑。

## 4. 适配器实现

- `satori-wx` v0.34.0：C++ 原生能力/health/media.info、持久化 session epoch/幂等账本、流式 SHA-256 临时存储与 TTL 统计、契约响应 envelope、Bearer/query 鉴权、Range/416/MediaRef 响应头、Satori PING/PONG。
- `satori-qq` 0.66.0：Java `SendReceipts`/`IdempotencyStore`/`Capabilities`/`Events`/`HttpRoutes`/`Resources` 重写；持久化幂等与 session epoch、契约错误/回执 envelope、流式上传/接收资源 TTL 与清理、health/status 公共字段。
- 两个仓库均保留各自平台内核特有接口与扩展目录，但只在 `platform_extension` 中出现；公开面和错误/回执/媒体语义保持一一对应。

## 5. 性能与验证

| 热点 | 基准 | 结果 | 提升 |
| --- | --- | --- | --- |
| 能力快照取用 | `crates/adapter/examples/capability_bench.rs`（HTTP 拉取+解析+digest vs 宿主/SDK 缓存查询） | 0.8413 ms → 0.0019 ms | **440×** |
| 媒体流式上传工作缓冲 | `upload_media_file` 64 KiB `Body::wrap_stream` vs 旧整文件读取 | 64 KiB vs 文件大小（e.g. 64 MiB） | **1024×** 更低峰值缓冲 |
| 历史检索缓存 | `acumen-history` bench | 66.265 ms → 0.090 ms | **740×** |
| 10 万行 message_id 查询 | `tests/delivery_and_recall.py` | 24.264 ms → 0.0122 ms | **1983×** |
| 接缝/日志/回执批量 | `tests/logs_events.py`、`tests/receipts.py` | 176× / 80× | 保留 |

验证：`cargo test --offline --workspace`、`cargo build --locked --offline --workspace`、`scripts/assert-boundaries.sh`、`tests/satori_contract.py --live`、`tests/e2e.py` 58/58、`tests/receipts.py` 29/29、`tests/host_apis.py` 24/24；WX `tests/run.sh`；QQ `./test.sh`；契约 `validate.py --all-repos` 与 `smoke.py`。原始数据见 `docs/architecture-bench-5.0.0.json`。
