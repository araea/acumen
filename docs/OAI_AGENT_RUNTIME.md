# OAI Agent Runtime & Harness Contract v2

本文件定义 OAI 插件（房间对话、`oai.agent_run` 服务、`delegate` 子助手）的 Agent harness
设计语言与模型交互契约。v2 对齐 pi Agent（minimal, extensible agent harness）的设计哲学：
**循环极简、不设人工上限、工具直接使用操作系统权限、一切能力都可以通过 CLI 扩展**。

## 0. 设计哲学（pi 风格）

- **极简循环**：模型 → 工具 → 模型，直到模型给出最终答复、被用户取消或任务截止。
  没有审批弹窗、没有工具步数/次数上限、没有隐藏的提示词魔法。
- **完整本机能力**：`bash` / `run_terminal` 以宿主操作系统权限执行任意命令与代码
  （不是沙箱）；文件工具可访问任意绝对路径、`~` 或房间工作区相对路径。
  安全边界由操作系统用户与部署环境隔离决定，而不是假沙箱。
- **能力边界通过 CLI 无限扩展**：任何本机可执行程序都是工具；把脚本放进 CLI 目录即可
  在 `PATH` 中按名字调用；写一个 `*.tool.json` 清单即可把它注册为模型可直接调用的函数工具。
  模型可以用 `bash`/`write` 在任务中途创建新工具、新技能、安装任意软件包，下一轮即生效。
- **上下文按需加载**：Skills 只注入名字/描述/路径，模型需要时再读 `SKILL.md`；长输出完整
  落盘给出路径，预算统计为 O(1) 字节估算，绝不扫描多兆字节的工具输出。
- **可取消、可恢复、可追踪**：用户 `!` / 新消息会取消任务并终止宿主进程组；JSONL
  transcript 保留每次工具调用与结果，支持 steering 与 branch。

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
最终答复在送达前统一经 `sanitize_final_reply` 护栏：模型复述工具报错/过程特征（`工具执行失败`、
`[Qwen Image]`、`InvalidParameter`、`Qwen 参数错误`、工具结果回显等）时，替换为自然兜底文案
（图片已发出 → 「图片已经发出来啦。」；未发出 → 按原因映射成一句可操作说明），绝不把内部报错
或工具流程原样发进群聊。

## 2. 工具调用消息回传

工具调用轮的 assistant 消息由 `state::assistant_tool_message` 构造：

- `content` 只放真实 `text`（为空时写 `null`）；
- 模型返回过思考时，把原始 `reasoning_content` 放回同名专有字段（DeepSeek 等思考模式工具
  调用协议要求原样回传），而不是塞进 `content`；
- 后续对话永远不把 `reasoning` 写入房间历史或群聊上下文；
- 工具结果消息（`role: "tool"`）**不按长度截断**，原样回传；
- 工具调用参数经容错解析（`parse_tool_arguments`）：支持对象或字符串、代码围栏、尾随逗号与
  括号截断修复；仍不合法时回传「参数解析失败：… 请重新调用」而不执行空参数；
- 工具名经 `canonical_tool_name` 归一（大小写/`-`/`.` 与 `generate_image`、`image_gen`、
  `run_bash` 等别名），未知工具报错附可操作提示；CLI 扩展工具名保持大小写。

## 3. 空回复恢复（EmptyReplyRecovery）

当模型返回 `text` 为空、无工具调用，且属于不完整回复（`reasoning` 非空或
`finish_reason == "length"`，常见于思考耗尽输出预算）时：

1. 第一次恢复：输出预算提升到 8192（或调用方预算翻倍），追加一次系统提示要求直接给出最终答复；
2. 第二次恢复：预算继续翻倍，思考档位降一级（max/high → medium → low → off）；
3. 第三次恢复：预算继续翻倍（上限 32768），关闭思考；
4. 仍为空：房间路径回复明确失败提示；服务/子助手路径按空回复返回，绝不发送思考内容。

无思考且 `finish_reason == "stop"` 的空回复视为合法沉默（例如 ambient 自主决定不插话），不重试。

## 4. 无人工上限的工具循环

- 房间对话、`oai.agent_run` 服务与 `delegate` 子助手均不设工具调用步数/轮数上限：循环持续到
  模型给出最终答复、被用户取消（`!` / 新消息替换）或宿主任务截止时间到达（24 小时）。
- `chat.max_searches`、`search.max_uses`、ambient 的 `tool_steps` / `tool_action_budget` 均保留
  配置键兼容但不再生效；`max_tool_calls=0` 仅作为显式禁用工具开关。
- `delegate` 子助手与主房间共享完整工具集（宿主 shell、任意路径文件、数据库、联网、群聊/平台
  工具、CLI 扩展、技能），并**可以继续委派**（不再限制委派层数）；只有取消与任务截止时间兜底。
- 取消与任务截止：宿主 `exec_command` 每 80ms 检查任务取消/截止标志，命中即刻 `SIGKILL`
  整个进程组并返回 `cancelled: true`；CLI 扩展工具同理终止子进程。

## 5. Harness v2 工具契约

### 5.1 核心工具（full 房间 / full 服务 / 子助手）

| 工具 | 别名 | 契约 |
| --- | --- | --- |
| `read` | `read_file` | 任意文本文件（绝对路径、`~`、工作区相对）。按行流式读取：`offset`（1 开始）、`limit`（默认读到底），不整份载入内存，大小不限；二进制文件提示改用 `bash` |
| `write` | `write_file` | 任意路径创建/覆盖，自动建父目录，大小不限；新文件 0600 |
| `edit` | — | 任意文件精确替换：`edits[]`（`old`/`new` 或 `oldText`/`newText`，`replace_all`）或顶层 `old`/`new`；唯一且不重叠；自动兼容 CRLF/LF；原子写回（保留权限、符号链接写回目标） |
| `list_dir` | `ls` | 任意目录内容，包含隐藏文件、目录与符号链接 |
| `glob` | `find` | 任意目录递归匹配（`*`、`?`、`**`），不跳过隐藏文件 / `target` / `node_modules`，不跟随符号链接，最多 50000 条 |
| `grep` | — | 任意目录/文件正则搜索（`literal`/`ignore_case`/`glob`/`context`），多线程并行扫描；区分大小写字面量走 SIMD `memmem` 整文件预筛；默认 2000 处、最多 100000 |
| `bash` | `shell`、`run_terminal` | 真实宿主 shell（非沙箱）。默认无超时（0/省略 = 不设超时，最长 86400；取消/任务截止兜底）；`command` 无长度上限（>32 KB 自动写入临时脚本再执行，绕开 Android ARG_MAX）；`cwd`/`env`/`stdin`/`shell` 任意；输出不截断（单流 ≤16 MiB 内联回传，>16 MiB 完整落盘并回传头尾预览+路径） |
| `db_query` | — | 只读 SQLite 查询（`main` / `search`），`limit` 1-100000（默认 100），params 最多 256 个绑定，单行文本最多 64K；写库或复杂脚本用 `bash` |
| `image_generate` | `generate_image`、`image_gen` 等 | Qwen Image 3.5 唯一通道（详见 `QWEN_IMAGE_HARNESS.md`）：参考图本地拉取/去重/归一化/预算编码（引用图片与 @ 头像自动按 图1/图2 顺序，显式不可读回退自动参考图），`prompts` 最多 4 条并行（并发 3）与 `n` 1..6 变体、总输出 ≤12 张，429/5xx 重试与中文诊断，稳定幂等键发送；`model` 接受裸名/大小写变体。 |

路径语义：文件工具相对路径基于房间工作区 `<plugin_data>/workspace`；绝对路径与 `~` 直接使用；
不拒绝 `..` 或符号链接（完整 shell 本就可达任意路径）。`bash` 相对 `cwd` 基于实例根目录。

`bash` 环境：继承宿主环境变量，并注入 `ACUMEN_ROOT`、`ACUMEN_DATA`、`ACUMEN_DB`、
`ACUMEN_SEARCH_DB`、`ACUMEN_STATE`、`ACUMEN_PLUGIN_DATA`、`ACUMEN_FEATURE`、
`ACUMEN_WORKSPACE`、`ACUMEN_TOOLS_DIR`、`ACUMEN_BIN_DIR`、`ACUMEN_SKILLS_DIR`；
`PATH` 前置 `<plugin_data>/bin`、`<plugin_data>/tools`、`<workspace>/bin`、`<workspace>/.oai/bin`。

`host_shell_enabled=false` 时只隐藏 `bash`/`run_terminal`；文件工具、只读 `db_query` 与 CLI
扩展仍可用。`terminal_enabled` / `terminal_timeout_seconds` 已废弃保留兼容（不再有 proot 沙箱）。

### 5.2 联网工具（DeepSeek 单后端）

`web_search`、`web_fetch` 与 `image_search` 只调用 DeepSeek 官方接口
（`{base}/v1/tools/search`、`{base}/v1/tools/fetch`），不再维护第三方搜索供应商链或
本地 HTML 抓取回退；网络请求不会发往其它地址。

- 凭据解析顺序：`[oai.search.backends.deepseek]` 的显式 `api_key` / `base_url`（兼容旧配置，
  仅 DeepSeek）优先；否则复用 `[oai.providers.deepseek]`、控制台/指令保存的 deepseek 供应商
  凭据，最后是 `DEEPSEEK_API_KEY` 环境变量。
- `api_key` 支持逗号或空白分隔的多把密钥，按顺序轮换并在 401/402/429 等状态给出可操作诊断。
- `web_fetch` 在单次会话内缓存已读取页面原文（最多 32 篇），`offset` 翻页不重复请求上游。
- 旧版 `search.providers` 列表与其它供应商 `search.backends.*` 会被忽略，不产生任何请求。

方案取舍（实测基线）：
- A. 保留多后端链、只加 DeepSeek 过滤：仍需维护多套密钥与响应格式，失败时串行回退放大尾延迟，第三方密钥残留面大 → 淘汰。
- B. 仅 DeepSeek 官方 search/fetch + 复用供应商凭据 + 会话缓存 + 多密钥轮换（当前实现）→ 采用。
- C. 仅 DeepSeek 搜索、网页读取保留本地 HTML 抓取兜底：本地剥离脚本/样式为 O(n²) 反复转小写且抓取易被反爬拒绝，与单供应商契约冲突 → 淘汰。

### 5.3 作用域特化

- `oai.agent_run` 默认 `profile=full`：与 full 房间共享完整 harness（含本地工具、CLI 扩展、技能与
  AGENTS.md 提示块）；每轮刷新工具目录。
- `profile=ambient`：保持群世界工具（satori/sticker 等），**不挂载**宿主 shell、文件、数据库与
  CLI 扩展；`restricted_scope=true` 限制在本人/本会话范围。
- `profile=safe`：只读群世界工具。
- `oai.agent_tools`：非 ambient/safe 档位返回完整工具目录（agent + 本地 + 联网 + CLI 扩展）。

## 6. CLI 扩展工具契约（`acumen-cli-tool/v1`）

发现目录（按优先级，同名先到先得）：`<plugin_data>/tools`、`<workspace>/.oai/tools`。
每个扩展由 `<name>.tool.json` 与同目录可执行文件（`<name>` 或 `run`，或清单里的 `command`）组成：

```json
{
  "schema": "acumen-cli-tool/v1",
  "name": "weather",
  "description": "查询城市天气，返回当前温度与天气状况。",
  "parameters": {
    "type": "object",
    "properties": { "city": { "type": "string", "description": "城市名" } },
    "required": ["city"]
  },
  "command": "python3 weather.py",
  "timeout_seconds": 60,
  "cwd": "."
}
```

- `name`：`[A-Za-z_][A-Za-z0-9_-]{0,63}`，不能覆盖内置工具名（`read`/`write`/`edit`/`bash` 等）。
- 执行：args JSON 同时写入子进程 **stdin** 与环境变量 `ACUMEN_TOOL_ARGS`；`ACUMEN_TOOL_NAME`、
  `ACUMEN_WORKSPACE` 与 bash 环境同样注入；stdout/stderr 完整返回，退出码非 0 也返回输出供模型判断。
- `command` 存在时经 `sh -c` 在清单目录执行（相对脚本路径可用）；否则直接执行 `<dir>/<name>` 或 `<dir>/run`。
- `timeout_seconds` 缺省/0 = 无超时（取消与任务截止兜底）；`cwd` 缺省为房间工作区。
- 清单按文件 mtime+size 缓存解析；每轮工具调用前重新扫描目录，新工具下一轮即可直接调用。
- 描述在模型工具列表中带 `[CLI 扩展工具]` 前缀。

## 7. Skills 技能契约

发现目录：`<plugin_data>/skills`、`<workspace>/.oai/skills`、`<workspace>/.agents/skills`。
每个技能是含 `SKILL.md` 的目录（可递归嵌套），或直接放在目录下带 frontmatter 的 `.md` 文件：

```markdown
---
name: pdf-tools
description: Extract text and tables from PDF files. Use when reading or converting PDFs.
---
# PDF tools
... instructions and scripts relative to this SKILL.md ...
```

- 系统提示只注入技能名、描述与 `SKILL.md` 绝对路径（`## 技能（Skills，按需加载）`）；模型按需
  用 `read`/`bash` 读取并执行附带脚本。
- `description` 缺失或为空不加载；同名技能先发现的优先；单条描述截断 1024 字。

## 8. 项目上下文（AGENTS.md / CLAUDE.md）

- 读取 `<plugin_data>/AGENTS.md`、`<plugin_data>/CLAUDE.md`，以及房间工作区的
  `AGENTS.override.md`（存在时替代工作区的 AGENTS.md/CLAUDE.md）或 `AGENTS.md` + `CLAUDE.md`。
- 以 `<project_instructions path="...">...</project_instructions>` 注入系统提示；单文件上限 64 KB，
  总量 128 KB，最多 8 个文件。模型可用 `write`/`bash` 直接更新这些文件做持久化指令。

## 9. 性能契约

- 上下文预算（`context::json_chars` / `content_chars` / `messages_chars`）全部使用 `str::len()`
  O(1) 字节估算，复杂度只与 JSON 节点数相关，与工具输出字节数无关。
- `read` 流式按行定位（不载入整份大文件）；`grep` 多线程并行 + 字面量 SIMD 整文件预筛 + 未命中
  不解码不切行；`edit` 临时文件 + rename 原子写回。
- 请求序列化使用借用切片单次落盘（`CompleteOptions` + `WireRequest`），不深拷贝对话与工具定义。
- 复现基线对比：
  - `cargo test --locked --offline -p acumen-oai bench_ -- --ignored --nocapture`（debug 同档）：
    2.4 MB 中文 tool 结果预算估算 904.4µs → 0.9µs（约 1000x）；30 MB 文件读 100 行
    45.4ms → 0.18ms（约 250x）；800×40 KB 字面量 grep 135.4ms → 24.4ms。
  - `python3 scripts/bench_oai_harness.py`（release-fast 二进制、离屏房间端到端、3 轮中位数）：
    read 大文件前 100 行 70.36ms → 9.66ms（7.3x，含固定模型循环/IPC 开销，工具本体 250x）；
    grep 800×40 KB 75.28ms → 13.25ms（5.7x）。release-fast 档工具本体：read 0.129ms、grep 12.47ms。

## 10. 未来设计语言与兼容性

- 版本化命名空间：`acumen-cli-tool/v1`、`SKILL.md`（Agent Skills 规范）、
  `<plugin_data>/{skills,tools,bin,AGENTS.md,workspace}`、transcript JSONL `v:1`。
- 新增字段只做向后兼容扩展；未知 `schema` 的 CLI 清单被忽略；废弃配置键保留解析但不生效
  （`terminal_enabled`、`terminal_timeout_seconds`、`chat.max_searches`、`search.max_uses`）。
- 预留：`<plugin_data>/prompts`（提示模板）、`<plugin_data>/mcp`（未来 MCP-over-CLI 桥）与
  CLI 清单的 `env`/`input` 字段；在引入前不会读取或生效。

## 11. 验证

```sh
cargo test --locked --offline -p acumen-oai
python3 scripts/release_fast.py build --profile fast --only oai,ambient
python3 scripts/verify_oai_agent.py
python3 scripts/bench_oai_harness.py            # 可选：端到端基准
```

`python3 scripts/verify_qwen_image.py` 离屏覆盖 Qwen 图像房间、Harness 与 Ambient 全链路
（严格官方约束校验、引用图片/头像本地归一化、多提示词并行、重试与回复护栏），见
`docs/QWEN_IMAGE_HARNESS.md`。

`verify_oai_agent.py` 全程离屏运行（临时实例 + mock-satori + 本地伪模型接口），覆盖：
思考+工具后纯思考截断恢复、过程文字不入群、持续纯思考失败提示、ambient 路径不外泄思考且忽略
配置步数上限、房间连续 30 轮工具调用、超长命令（>128 KB）自动落盘执行、任意绝对路径文件与
符号链接读写编辑（oldText/newText）、run_terminal 为真实宿主 shell、Skills 自动发现与系统提示注入、
模型运行中自建 CLI 扩展工具并在下一轮成功调用、嵌套委派子助手，以及请求体中的 `content` /
`reasoning_content` 字段契约。
