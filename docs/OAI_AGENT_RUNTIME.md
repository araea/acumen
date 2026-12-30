# OAI Agent Runtime Contract v1

本文件定义 OAI 插件（房间对话、`oai.agent_run` 服务、`delegate` 子助手）与模型交互的
未来设计语言。所有模型调用路径都必须遵守以下不变量。

## 1. 标准回复结构（AssistantTurn）

`state::complete_request` 返回 `AssistantTurn`，并序列化为：

| 字段 | 含义 | 可否展示给用户 |
| --- | --- | --- |
| `text` | 模型 `message.content`（字符串或多模态文本段） | 仅此字段可作为最终答复 |
| `reasoning` | `reasoning_content` / `reasoning` 隐藏思考 | **永不**直接发送或在工具调用消息中混入 `content` |
| `tool_calls` | 本轮工具调用列表 | 否（仅内部执行） |
| `finish_reason` | `stop` / `tool_calls` / `length` 等 | 否（用于恢复策略） |
| `empty` | 无可见文本且无工具调用 | 否 |

**可见输出不变量**：只有“无工具调用且 `text` 非空”的轮次才能成为最终答复。伴随
`tool_calls` 的过程说明（preamble）只能留在上下文里，绝不能当最终答复送达群聊。

## 2. 工具调用消息回传

工具调用轮的 assistant 消息由 `state::assistant_tool_message` 构造：

- `content` 只放真实 `text`（为空时写 `null`）；
- 模型返回过思考时，把原始 `reasoning_content` 放回同名专有字段（DeepSeek 等思考模式工具
  调用协议要求原样回传），而不是塞进 `content`；
- 后续对话永远不把 `reasoning` 写入房间历史或群聊上下文。

## 3. 空回复恢复（EmptyReplyRecovery）

当模型返回 `text` 为空、无工具调用，且属于不完整回复（`reasoning` 非空或
`finish_reason == "length"`，常见于思考耗尽输出预算）时：

1. 第一次恢复：输出预算提升到 8192（或调用方预算翻倍），追加一次系统提示要求直接给出最终答复；
2. 第二次恢复：预算继续翻倍，思考档位降一级（max/high → medium → low → off）；
3. 第三次恢复：预算继续翻倍（上限 32768），关闭思考；
4. 仍为空：房间路径回复明确失败提示；服务/子助手路径按空回复返回，绝不发送思考内容。

无思考且 `finish_reason == "stop"` 的空回复视为合法沉默（例如 ambient 自主决定不插话），不重试。

## 4. 上下文与性能

- 请求序列化使用借用切片单次落盘（`CompleteOptions` + `WireRequest`），不再深拷贝整个对话与工具定义；
- 上下文预算使用 `context::json_chars` / `content_chars` 免分配估算；压缩循环使用累计计数，消除
  O(n²) 的重算与字符串克隆；
- 工具结果不截断；长上下文压缩只在超过预算时触发。

## 5. 验证

```sh
cargo test --locked --offline -p acumen-oai
python3 scripts/release_fast.py build --profile fast --only oai,ambient
python3 scripts/verify_oai_agent.py
```

`verify_oai_agent.py` 全程离屏运行（临时实例 + mock-satori + 本地伪模型接口），覆盖：
思考+工具后纯思考截断（必须恢复并回复最终结果）、过程文字+工具调用不得入群、持续纯思考只发
失败提示、ambient `oai.agent_run` 路径同样不外泄思考，并断言请求体中工具调用消息的
`content` / `reasoning_content` 字段契约。
