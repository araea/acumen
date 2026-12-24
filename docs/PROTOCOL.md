# Acumen 跨进程协议规范（协议版本 2，3.7.0）

现行官方插件清单统一 `protocol: {"min": 2, "max": 2}`、`version_epoch: 1`（插件独立版本代次，不是旧版残留；`protocol=2` 也不是旧版残留）。宿主仍兼容读取旧的 protocol 1 客户端但官方 3.x 包仅声明 2。包签名域分隔前缀 `acumen2-package-v1\n`、console 签名域 `acumen2-console-v1\n` 与包魔数 `AC2PKG01` 是冻结密码学常量，不可改名。manifest 可带可选 UI 元数据字段（`ConfigField` 的 `widget/section/depends/placeholder/unit/choice_labels` 与 `CommandDecl` 的 `examples/detail`），默认/空值不序列化以保持旧包验签兼容。

本规范独立于 Rust 类型，任何语言按本文实现即可成为插件。机器可读约束见
[protocol.schema.json](protocol.schema.json)，逐帧样例见 [protocol-samples/](protocol-samples/)，
可运行参考实现见 `sdk/reference/python/pyref.py` 与 `sdk/reference/go/main.go`，
一致性验收见 `tests/protocol.py`。

## 1. 传输与分帧

- 宿主通过 piped stdin/stdout 与插件进程通信；stderr 只写人读日志（宿主按行收集到 `logs/plugin-<feature>.log`）。
- 每帧 = 4 字节大端无符号长度 + UTF-8 JSON 对象。单帧上限 1 MiB（`MAX_FRAME_BYTES`）；宿主与插件接收超限帧都必须拒绝连接，不得分配超限缓冲。
- 双向各有一个 JSON 队列预算 8 MiB（`MAX_QUEUE_BYTES`）；超限请求立即返回可重试错误 `backpressure`，不得阻塞读循环。
- 方向对称：宿主与插件都可发送 `request`，对端以同 `id` 的 `response` 应答；两侧各自维护独立的 id 空间与未决表。
- `id` 为 64 位无符号整数（JSON 数字；跨语言建议限制在 2^53-1 内）。响应必须回显请求 id。
- 帧类型与字段以 `protocol.schema.json` 为准；未知帧类型/未知字段必须忽略以保持前向兼容。

## 2. 握手与自检

1. 宿主先发 `hello`：`protocol`（线格式基线，固定 1）、`host_version`、`plugin_id`、`plugin_version`、`generation`、`permissions`（清单声明的权限）、已校验/补全默认值的 `config`、`instance`（`root`、`feature`、`data_dir`、`package_dir`、`prefixes` 等）、`max_frame`、`host_protocol_max`（v3 新增，旧宿主缺省 1）。
2. 插件协商版本：要求 `protocol ≤ manifest.protocol.max` 且 `host_protocol_max ≥ manifest.protocol.min`；协商结果 `negotiated = min(manifest.protocol.max, host_protocol_max)`。v3 官方包清单声明 `protocol: {min:2,max:2}`，2.x 旧宿主在验清单阶段就因超出其 `PROTOCOL_MAX=1` 拒绝安装/升级；3.0 宿主支持 1..2，继续接受旧包（`protocol 1`）。插件校验清单 `id/version` 匹配后回 `ready`：`protocol`（协商值 1 或 2）、`plugin_id`、`plugin_version`、`pid`、`commands`、`subscriptions`、`config_ok`、`config_error`、`capabilities`。
3. `capabilities` 是 v3 可选协商字段（缺省 `[]`，旧宿主忽略）：`events` 表示支持 `handle_event`，`jobs` 表示支持 `handle_job`。宿主只在插件声明 `jobs` 时派发后台任务，并在握手时校验 Ready.protocol 落在清单声明范围内。
4. 宿主随后调用 `self_test`（参数 `{}`，要求 `{ "ok": true, "plugin_id", "pid" }`）和 `init`（参数含初始化 `token`）。任一步失败则杀进程并记录 worker 错误。
5. 握手超时 8 秒，`self_test` 3 秒，`init` 8 秒。

## 3. 宿主 -> 插件请求

| method | 参数 | 结果 |
| --- | --- | --- |
| `init` | `{ token }` | `{ ok: true }`；初始化调度/订阅 |
| `self_test` | `{}` | `{ ok: true, plugin_id, pid }` |
| `ping` | `{}` | `{ pong: true }` |
| `config_update` | `{ config }` | `{ ok: true }`；配置热更新 |
| `handle_event` | `{ token, event }` | `{ result: { action, rewrite_text } }` |
| `handle_job` | `{ token, job }` | `{ ok: true, result }` 或错误帧；`capabilities` 需含 `jobs` |
| `service_call` | `{ token, service, method, params }` | 提供者插件自定义 |
| `panel_get` | `{ token, panel, params }` | 面板只读数据 |
| `panel_action` | `{ token, panel, action, params }` | 动作结果 |
| `shutdown` | `{}` | `{ ok: true }` 后应尽快退出（宿主 700ms 后强杀） |

`action` 为 `continue` / `consume` / `stop`；`rewrite_text` 非空时宿主重解析命令并重新路由当前 hook。
`event` 字段见 `protocol-samples/request.json`：至少含 `event_id, token, topic, feature, hook, generation, platform, adapter, self_id, login_id, channel_id, group_id, user_id, message_id, text, reply_to, segments, payload, command, actor, timestamp, received_at, invoked_at`。

## 4. 插件 -> 宿主请求（宿主服务）

所有服务调用参数携带当前授权 `token`（v3 参考实现把 `token` 放入 `params.token`）。宿主按授权复核权限、账号、群/渠道与目标范围。常用方法：

- 消息：`send_message`（`text`/`content`、可选 `channel_id/group_id/user_id/target_type/platform/login_id/adapter/reply_to/op_id`；返回回执对象含 `receipt_id,status,message_ids,login_id,platform`）、`send_file`、`message_get`、`recall_message`、`group_action`。
  - 显式目标：`platform`（如 `red`/`wechat`）+ `target_type`（`group`/`private`）+ 平台内 `channel_id`；`group_id`/`user_id` 与 `target_type` 冲突报 `bad_params`。
  - 账号解析：可选 `login_id` 或 `platform`(+ `adapter`) 必须唯一解析到在线连接；缺失/多账号歧义/离线/平台冲突分别报 `target_platform_required`/`ambiguous_target`/`not_connected`/`bad_params`，绝不跨平台兜底或从最近会话猜测。事件上下文回复可省略（沿用当前授权登录）；后台任务/定时任务必须在绑定上下文中显式给出。
  - 定时任务：`schedule_set` 接收 `platform/adapter/login_id` 并持久化到 `tasks` 表；调度 tick 只按任务绑定的 `login_id` 或 `platform(+adapter)` 解析唯一在线连接，解析失败跳过并记录 `last_error`，不向其它平台发送。
- 查询：`history_query`、`stats_query`、`activity_query`、`text_corpus`、`member_get`、`member_list`、`receipt_get`、`receipt_reconcile`。
- 状态：`kv_get/kv_set/kv_del`、`schedule_set/schedule_once/schedule_cancel`、`matcher_wait/matcher_submit/matcher_cancel`。
- 外部与服务：`http_get/http_request/http_download`（私网地址需显式 `ACUMEN2_ALLOW_PRIVATE_HTTP=1`）、`service_call`（需要 `service` 权限且在清单 `uses` 中声明，不能调用自己，回环检测）、`help_catalog`、`features_list`、`notify`、`screenshot`、`resource_open/read/close`、`log`。
- 后台任务：`job_submit` / `job_get` / `job_cancel` / `job_cancel_op` / `job_update`，见第 6 节。

权限未声明返回错误码 `permission_denied`；越界目标返回 `cross_channel_denied` / `cross_group_denied` / `cross_scope_denied`；授权失效返回 `stale_token`；发送结果未知返回 `send_unknown`（宿主按回执对账）。

## 5. 取消、超时、错误与日志

- 请求携带 `deadline_ms`。宿主等待超时后向插件发送 `cancel { id, reason }` 并移除未决项；插件应停止等待该请求并在 30 秒内（通常立即）以错误响应或直接放弃；不得在取消后继续产生副作用。
- 插件可对任意未决宿主请求发送 `cancel`；宿主以 `cancelled` 结束该调用。
- 错误对象 `{ code, message, retryable }`。常见码：`bad_params`、`permission_denied`、`cross_channel_denied`、`cross_group_denied`、`cross_scope_denied`、`stale_token`、`job_cancelled`、`job_expired`、`overloaded`、`backpressure`、`timeout`、`cancelled`、`send_unknown`、`send_failed`、`unsupported`、`unknown_method`、`db`、`io`。
- 日志用 `log { level, message }` 异步发送，不得阻塞业务路径；宿主持久化时做脱敏，插件不得输出密钥。

## 6. 可恢复后台任务（宿主维护、插件执行）

长任务（模型调用、媒体下载/生成、打印等）不得占用事件回调。插件在 `handle_event` 内调用 `job_submit`，宿主持久化到 SQLite `jobs` 表后立即返回，事件处理随即结束；宿主随后以独立授权调用 `handle_job`。

`job_submit` 参数：

```json
{ "kind": "chat", "payload": {}, "deadline_ms": 600000, "max_attempts": 2,
  "priority": 0, "op_key": "oai:room:demo:public", "replace": false, "dedupe_key": "evt:1" }
```

- `kind`：1..64 字符，`[A-Za-z0-9_.-]`；`payload` ≤ 256 KiB；`deadline_ms` 100..1800000（默认 120000）；`max_attempts` 1..5（默认 2）；`priority` -100..100。
- `dedupe_key`：同一功能内全局幂等键，重复提交返回已存在任务（`existing: true`），跨重启有效。
- `op_key`：同一功能内活动任务（queued/running）键。默认已有同键任务时返回已存在任务；`replace: true` 则先取消旧任务（`error="replaced"`）再新建。用于房间对话打断/追加。
- 每功能排队+运行中任务数默认上限 256（`ACUMEN2_JOB_QUEUE`），超限返回可重试 `overloaded`；全局并发默认 32（`ACUMEN2_JOB_CONCURRENCY`），每功能并发默认 8（`ACUMEN2_JOB_PER_FEATURE`）。

任务绑定：创建时的 `plugin_id, feature, package_version`、真实操作者 `actor`（含 `call_chain`）、`login_id`、`channel_id/group_id`、`trigger_message_id`、`allowed_targets`、`deadline_at`。授权 token 在每次运行开始时签发，只对当前 worker generation 有效：

- `handle_job` 接收 `{ token, job }`，`job` 含 `id, kind, payload, attempts, max_attempts, deadline_at, actor, call_chain` 等（见样例）。
- 发送/群管等宿主调用在每次调用时复核：任务仍为 `running`、未取消、未过截止时间、授权代次仍活跃、目标仍在原始范围；否则返回 `job_cancelled` / `job_expired` / `stale_token`，插件必须丢弃过期结果。
- 取消语义：`job_cancel` / 控制台取消 / `job_cancel_op` / 插件换代、禁用、卸载都会把任务置为终态，向在途 RPC 发 `cancel`，并中止任务授权下的 HTTP 调用；结果不得再发送。
- 重启恢复：宿主启动时把租约中断的 `running` 任务重新排队（`attempts < max_attempts` 且未过截止时间），否则标记 `failed`。排队任务跨重启保留。
- 重试与副作用：`retryable` 错误在剩余尝试与截止时间内指数退避重排；插件必须给每次副作用传稳定 `op_id`（例如 `job:<job_id>`）。宿主按 `包|账号|目标|op_id` 去重并在结果未知时对账（回执 `pending/unknown`），重投不会重复发送。
- 细化：`job_update` 可写 `progress`；`job_get` / `job_cancel` 只能访问本功能任务；`job_cancel_op` 返回被取消的任务 id 列表，便于清理关联状态。
- 状态：`queued → running → done | failed | cancelled | expired`。`/api/jobs` 与控制台提供列表、取消与人工重试（保留同一 id/op_id）。

## 7. 清单、包签名与兼容

- 包格式 `AC2PKG01` + 4 字节头长度 + JSON 头（`format: 1`, `manifest`, `signature`）+ 文件体；文件路径必须相对安全路径，入口需可执行并列入文件摘要。
- 签名算法 Ed25519，签名载荷为 `acumen2-package-v1\n` + 规范化 JSON（键排序、无多余空白）。为兼容 2.0/2.1 宿主，v1 载荷投影剥离 2.1 新增订阅字段与 v3 可选字段；执行相关字段（文件摘要、权限、入口、命令、平台）全部在签名内。v3 若不兼容地升级签名格式，须新开签名版本与仓库渠道，不覆盖 v1/v2。
- 协议版本与兼容范围：3.0 宿主支持协议 1 与 2。官方 v3 包与参考插件声明 `protocol: {min:2,max:2}`（依赖 jobs/宿主 3.0 能力），2.x 旧宿主验清单直接拒绝（旧客户端保护，不会误升不兼容包）；旧 2.0/2.1 包声明 `protocol: {min:1,max:1}`，在 3.0 宿主继续运行并经 capabilities 缺省降级为无 jobs。不兼容变更必须提升清单协议 min 并只发布到新渠道（v3 独立 `/bot-updates/acumen-v3/`），不得覆盖 v1/v2 渠道。
- 平台：清单 `platform` 声明 `os/arch/abi/min_api/page_sizes/dynamic_libs`；宿主按当前平台与 4/16 KiB 页大小拒绝错包。v3 跨平台目标：Android Termux arm64、Linux amd64/arm64、Windows amd64、macOS arm64。
- 独立版本（3.4.3 起）：清单 `version` 是插件自己的语义化版本，与宿主版本解耦；`version_epoch`（默认 0）是单调版本线标记。比较安装/更新目标时先比 `version_epoch`，同 epoch 再比 `version`；例如从旧统一版本线 3.4.0(epoch 0) 重基到 1.0.0(epoch 1) 会被视为升级而无需 --accept-major。TUF 目录 custom 携带 `version_epoch`，epoch>0 的目标文件名带 `-e<epoch>`；`packages.json` 记录已装 `version_epoch`。同 id+同一平台+同 version+同 epoch 的内容不可变；跨 epoch 允许复用版本号。核心不升、仅发布单个插件的新版本包时，运行中的宿主由 watcher 检测 packages.json 变化并热替换该插件 worker，宿主进程与其它插件 worker 保持不变。

## 8. 参考实现与验收

- Python：`sdk/reference/python/pyref.py`（标准库线程实现，约 300 行）。
- Go：`sdk/reference/go/main.go`（标准库 goroutine 实现）。
- 两者共同实现：握手、并发请求/响应、取消、事件、日志、后台任务、双向服务调用（`pyref pinghost` ↔ `goref pinghost`）、权限与范围拒绝（`denied` / `cross`）、幂等创建（`dupjob`）、有界队列背压（`flood`）、崩溃恢复（`crash`）。
- 验收：`python3 tests/protocol.py`；结果写入 `docs/protocol-results.json`。异常输入覆盖版本不匹配、超限帧、非法 JSON 与清单协议越界。
