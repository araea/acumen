OAI 能力在 `crates/plugins/oai`：`state.rs` 管理房间/供应商/模型，`agent.rs` 负责工具循环，`main.rs` 处理指令与面板动作，`parser.rs` 解析命令。供应商可在控制台「AI 供应商」专页或群指令 `oai` 配置。

## Agent 运行时设计

服务入口 `agent_run` 采用 Pi agent 的小内核原则。会话记录是唯一事实来源，工具只通过声明目录挂载，模型每轮只接收经过投影的上下文。

- 上下文投影保留系统约束和最近工具轨迹，默认上限 120,000 字符，可通过 `context_chars` 调整。被移除的旧工具输出会留下明确的恢复提示，模型需要时重新调用工具。
- 模型请求最多进行两次指数退避重试，避免短暂网关抖动直接丢失 Agent 回合。
- 返回值包含 `retries`、`compactions`、`stop_reason` 和 `tool_calls`，便于后台离屏测试、性能回归和运营观测。
- `ambient`、`safe`、`full` 继续使用独立工具白名单，上下文治理不会扩大权限边界。

这套接口也为后续 steering、分支会话和持久化 transcript 预留了稳定的运行指标字段。

## 会话控制接口

`oai.agent_run` 支持传入 `session_id`。每次调用会把 start、message、steering、model、tool 事件追加到 `data/agent/sessions/<session_id>.jsonl`。JSONL 采用追加写入，异常中断时保留已完成事件，恢复时忽略损坏的最后一行。

- `oai.agent_steer` 接收 `session_id` 和 `text`。运行中的下一轮模型调用前会原子消费该指令，并以 `[steering]` 用户消息加入上下文。
- `oai.agent_branch` 接收 `from_session_id` 和 `session_id`，复制父会话消息快照，后续事件只写入新会话。
- `oai.agent_transcript` 按会话读取结构化消息，可用于后台恢复、审计和调试。
- `agent_run` 不带 `messages` 时会从 `session_id` 的 transcript 恢复消息。传入 `branch_from` 会先创建分支快照。
