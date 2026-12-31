# Qwen Image 3.5 与 OAI/Ambient Harness

这份说明记录 Qwen Image 3.5 在 OAI 房间、OAI Agent Harness 与 Ambient 中的统一接入方式。
默认模型是 `qwen/qwen-image-3.5`，默认关闭 Ambient 自动出图。Qwen Image 3.5 是唯一受支持的
图像模型，供应商只保留 DeepSeek 与 Qwen。

## 能力面

| 入口 | 使用方式 | 结果 |
| --- | --- | --- |
| OAI 图像房间 | 房间模型设为 `qwen/qwen-image-3.5`，发送画图请求 | 图片直接发到当前会话 |
| OAI Harness | 调用 `image_generate` | 图片发送到当前会话，工具结果保留结构化摘要 |
| Ambient Harness | 打开 `image_generation_enabled` 后由模型调用 `image_generate` | 只在模型判断确有画图或改图需求时出图 |
| 参考图编辑 | `images` 传收件箱文件名、工作区路径、绝对路径、`internal:`、`data:` 或图片 URL；通常省略 | 自动按「当前消息附图 → 引用图片 → 被 @ 用户头像」顺序附带，最多 10 张 |
| 多图生成 | `prompts: ["画面A","画面B"]`（最多 4 条，并行）或 `n: 1..6`（同一画面多变体） | 单次最多发送 12 张，按顺序逐一发送 |
| 连续编辑 | 单张参考图并设置 `consistent_edit=true` | 保持主体一致后继续编辑；多图或与 `force_rgba` 冲突时自动降级 |

## 本次修复的根因（全量 Harness 调用 Qwen 总是“工具调用失败”）

1. **裸模型名解析失败（主因）**：模型调用 `image_generate` 时经常把 `qwen/qwen-image-3.5`
   写成 `qwen-image-3.5` / `Qwen-Image-3.5`。旧的 `resolve_endpoint` 只按 `供应商/模型` 切分，
   无前缀时读取空的顶层 `api_base/api_key`，立即报「模型接口还没配」——耗时几乎为 0 秒，
   随后模型把工具失败原因复述到群里。现在 `resolve_endpoint_spec` 会按已配置供应商的模型清单
   与模型家族（`deepseek*` / `qwen*`）推断供应商，回退旧式顶层凭据，并规范官方模型名大小写；
   `image_generate` 进一步把任何 `qwen-image-3.5` 写法归一为 `qwen/qwen-image-3.5`，其它模型名
   自动回退默认模型并在结果中说明，而不是让整次画图失败。
2. **QQ 引用图片 / @ 头像链路脆弱**：头像等公网 URL 以前直接交给上游拉取；引用消息在
   `message.get` 不可用（适配器异常、消息过保留期）时静默丢失；图片冻结在 10 MiB 实体上限但没有
   按上游约束归一化（超长截屏宽高比 > 10:1、超大尺寸 > 8000 像素、PNG 重编码超过 10 MiB 都会被
   真实接口 400 拒绝）。现在所有参考图都在本机拉取、去重（内容哈希）、修正 EXIF 方向、处理极端
   长宽比、缩放并按总预算编码为 `data URL`；`message.get` 失败时回退宿主历史库读取引用 segments
   与引用文本；显式参考图不可读时自动回退到自动参考图并补齐未包含的图片。
3. **Ambient / 同任务多次出图幂等键冲突**：服务调用没有宿主 job id 时统一用 `agent-service`，
   同一会话第二次出图的 `op_id` 与上次完全相同，被宿主幂等层误判为重复发送而静默丢弃；同一房间
   任务内多次调用 `image_generate` 也共用 `job:<id>:img:0`。现在每次服务运行生成独立 job id，
   工具状态维护调用序号与子助手分支标签，组成稳定且互不冲突的 `op_id`（宿主重试仍保持幂等）。
4. **失败与过程外泄**：模型把 `工具执行失败：…`、`Qwen 参数错误…` 或工具结果原样复述到群聊；
   图片已发出但后置总结失败时，兜底文案仍是 `[Qwen Image] prompt（…）` 这类内部格式。现在
   工具结果全部改为自然中文与结构化说明，并新增最终回复护栏（见下）。

## 参考图管线契约（`acumen-image-ref/v1`）

`image_refs.rs` 统一处理所有参考图来源：

- **来源**：收件箱名（可带 `inbox/`）、绝对路径 / `~` / 工作区相对路径、`internal:`、`data:`、
  `base64://`、`http(s)` 公网 URL。公网 URL 先走宿主 `http_download`（UA、30s 级超时、24 MiB
  读取上限），失败再回退宿主 `fetch_media`，不把可达性交给上游服务。
- **官方约束终检**（与 `platform.qianwenai.com` 文档一致）：解码格式 PNG/JPEG/GIF/WebP，单图
  ≤ 10 MiB，宽高 1..8000，长宽比 ≤ 10:1；输出尺寸参数总像素 512²..2048²、比例 1:8..8:1。
- **归一化顺序**：探测头部（方向/尺寸/透明）→ 快速透传（已满足约束且无需旋转/缩放/补边时零重编码）
  → 解码并应用 EXIF 方向 → 透明判定（真实透明像素才保留 alpha；`consistent_edit` 强制 RGB）→
  极端长宽比居中补白边（≤ 10:1，如 200×3000 长截图）→ 最长边缩到 ≤ 2048 → 预算内编码：
  - 真实透明：PNG（逐级缩小直到落入预算）；
  - 文本/图形类无损源（PNG/GIF/WebP，≤ 3 MP 且源体积 ≤ 预算一半）：PNG 无损；
  - 照片与超大图：自适应 JPEG，按体积比估算下一档质量（通常 1~2 次编码落入预算），必要时再降尺寸。
- **总请求预算**：参考图总 data URL 预算 30 MiB（宿主 `body_file` 通道上限 48 MiB）；按张数
  均分单图预算（1 张 6 MiB、10 张约 2.25 MiB 原始字节），最坏 10 张 × 4/3 膨胀仍低于上限。
  最终请求体再次校验 ≤ 44 MiB。
- **去重与缓存**：来源字符串去重 + 内容 sha256 去重；进程内 LRU（16 条 / 32 MiB）按
  「源字节哈希 + max_side + budget + force_rgb」缓存 data URL；CPU 工作在 `spawn_blocking` 执行。

## 多图生成与发送

- `prompts` 最多 4 条，逐条可含内联控制项（`--size`、`--n`、`--seed`、`--no-extend`、`--rgba`、
  `--consistent-edit`、`--watermark`）；结构化参数 `size/n/seed/...` 作为默认值，内联控制项优先。
  `size` 支持像素（`1024x1024`、`1024*1024`）、常见比例（`16:9`、`9:16`、`4:3`、`3:2` 等）、
  预设（`square`/`landscape`/`portrait`、`方图`/`横图`/`竖图`）与 `auto`；工具参数里的非法
  尺寸自动回退 `auto` 并写入注意项，图像房间指令仍严格报错。
- 并行请求上限 3（`JoinSet` + 信号量），总输出上限 12 张（`prompts.len() × n` 超出时自动下调
  并说明）；结果按提示词顺序、接口返回顺序发送，首张带 `reply_to`。
- 上游容错：HTTP 408/425/429/5xx 与 `Throttling/InternalError/ServiceUnavailable/Timeout`
  最多重试 2 次（1.5s/3s 退避），传输层错误最多补 1 次；400/401/403/413/审核失败不重试，
  映射为可操作中文诊断（密钥、欠费、限流、审核、参数、参考图过大等），日志记录耗时、参考图数、
  请求体字节、状态码、重试次数与 `request_id`（Agent 响应解析兼容 `output.choices` /
  `output.results` / `data`、URL / `data:` URL / `b64_json`）。
- 发送：输出下载失败重试 1 次；`send_file` 失败用同一 `op_id` 幂等重试 1 次；`send_unknown`
  视为可能已送达；取消码立即中止；部分图片失败不影响其余发送，并在结果/注意项中列明；全部
  发不出去才返回失败。
- 输出采用 Qwen Image 3.5 质量优先参数：`prompt_extend=true`、`enable_thinking=true`、
  `prompt_extend_mode=agent`；`consistent_edit` 仅单张参考图且未与 `force_rgba` 冲突时下发，
  否则自动降级并说明。图像房间的提示词只带房间人格（`system_prompt`）与用户指令，不再混入群资料/
  身份/表情库等运行时系统块。

## Harness 工具契约 v2

`image_generate` 参数容错：`prompt` 支持 `prompt`/`text`/`description`，多图支持
`prompts`/`prompt_list`；`images` 支持 `images`/`image`/`references`/`refs` 以及字符串或对象数组；
`n`/`seed` 接受字符串数字，布尔开关接受 `"true"/"false"/"1"/"0"`；工具名大小写/连字符与常见
别名（`generate_image`、`image_gen`、`qwen_image` 等）归一为 `image_generate`。工具调用参数
JSON 解析新增容错修复（代码围栏、尾随逗号、括号截断），仍无法解析时返回「参数解析失败：… 请重新
调用」让模型自我修正，而不是静默变成空对象。子助手与主循环共享同一解析与归一逻辑。

工具结果（模型可见，结构化中文）：

```
已生成并发送 N 张图片到当前会话（模型 qwen-image-3.5；本次计划 M 张）。
- 第1张：<提示词摘要>
参考图（按实际传入顺序）：图1= 引用消息图片（1024x2048）、图2= @群友 的头像（640x640）
注意：
- 已跳过参考图「…」：<原因>
图片已由工具直接发送到会话。请用一两句自然的话简短回复用户，不要复述本工具结果、提示词参数、参考图路径或内部报错。
```

失败时工具结果以中文原因开头并注明「图片没有发出」；聊天任务/服务/子助手的系统提示都要求模型
按参考图顺序 `图1/图2` 指代并简短自然回复。消息进入模型前，`Captured::describe` 与原附件行
保持兼容，并新增 `[参考图顺序（调用 image_generate 省略 images 时自动按此顺序附带）：图1=…]`
与 `[附件读取失败：…]` 提示。

## 最终回复护栏与可见输出不变量

- `sanitize_final_reply` 在房间任务、`agent_run` 服务与子助手返回前统一执行：命中内部泄漏标记
  （`工具执行失败`、`工具调用失败`、`工具已执行，但`、`[Qwen Image]`、`InvalidParameter`、
  `Qwen 参数错误`、`图片生成失败：`、`模型接口还没配`、工具结果回显特征等）时：
  - 若图片已发出：改为自然兜底文案「图片已经发出来啦。」/「N 张图片已经发出来啦。」；
  - 若图片未发出：按原因映射为可操作的一句话（限流/暂时不可用/审核/配置/参考图/提示词/发送失败）。
- 图片已发出后若后置模型总结失败或空回复，直接使用上述自然兜底文案（不再发送 `[Qwen Image]`
  或「❌ 工具已执行，但模型总结失败」）；模型错误发生在工具轮之前的提示仍保留 `❌ {error}`。
- 伴随工具调用的过程说明（preamble）与 `reasoning` 永不进入群聊；工具失败诊断里的 URL 经
  `sanitize_note` 脱敏为 `[链接]` 并截断到 160 字。

## 方案对比与实测

### 参考图归一化三方案（`cargo test --profile release-fast -p acumen-oai bench_image_ref -- --ignored --nocapture`）

| 方案 | 做法 | 950×1920 JPEG | 1024×2048 PNG（噪声） | 2048×2048 PNG（噪声） | 结论 |
| --- | --- | --- | --- | --- | --- |
| A 旧实现 | 解码 → 缩放 2048 → 全量 PNG | 4.33 MB / 32.6ms | 6.29 MB / 17.9ms | 12.59 MB / 42.6ms（**超 10 MiB 被拒**） | 淘汰 |
| B 固定 JPEG | 解码 → 缩放 2048 → JPEG q85 | 1.63 MB / 55.6ms | 3.02 MB / 62.9ms | 5.99 MB / 140.0ms | 质量固定、文本图有损、无预算保证 |
| C 自适应（当前） | 快速透传 → 无损 PNG → 预算内自适应 JPEG + LRU | **2.22ms（透传）**，data URL 2.27 MB；缓存命中 0.32ms | 3.59 MB / 74.1ms；缓存命中 0.78ms（**95x**） | 5.83 MB / 337.1ms（≤ 预算且合法）；缓存命中 1.90ms（**177x**） | 采用 |

补充：`jpeg_950x1920_ref` 透传比方案 A 快约 14.7x；大 PNG 经自适应压缩后 data URL 体积从
旧实现的 8.4~16.8 MB 降到 4.8~7.8 MB，且全部满足官方 10 MiB / 10:1 / 8000px 约束。

### 出图编排方案

| 方案 | 做法 | 实测/取舍 | 结论 |
| --- | --- | --- | --- |
| 串行逐条请求 | 每个提示词依次请求上游 | 2 条 0.9s 上游延迟需 ≥1.8s；工具循环阻塞 | 淘汰 |
| 全部并发 | `prompts` 全量同时发出 | 4 条并发易触发 429，重试放大尾延迟 | 淘汰 |
| 有界并行 + n 变体（当前） | `prompts` ≤4、并发 3、同一画面多变体用 `n`、总输出 ≤12 | 离屏实测 2 条并行 `max_inflight=2`，端到端 1.14s（含模型调用与发送） | 采用 |

### 其它关键取舍

- 头像/引用图来源：A 直接传 URL 给上游（受上游网络可达性影响、无法归一化）→ 淘汰；
  B 全部下载后原样 Base64（大图超限、请求体爆）→ 淘汰；C 本机下载 + 约束归一化 + 预算（当前）→ 采用。
- 错误呈现：A 原样把工具报错交给模型（模型复读 = 群聊泄露）→ 淘汰；B 永不回显错误（模型无法
  自救）→ 淘汰；C 对模型给结构化错误与重试提示 + 对用户做最终回复护栏 → 采用。
- 幂等键：A 固定 `job:<id>:img:0`（多次调用/Ambient 冲突）→ 淘汰；B 完全随机（宿主重试重发）→
  淘汰；C `job id + 分支标签 + 调用序号`（重试稳定、调用间唯一）→ 采用。

## 验证

离屏验收脚本只启动临时实例、mock-satori、严格按官方文档校验请求的假 DashScope、假文本模型与
本地静态图片服务器，不访问外网，也不消耗真实额度：

```sh
cargo test --locked --offline -p acumen-oai -p acumen-ambient
cargo build --locked --offline -p acumen-host -p acumen-mock-satori -p acumen-oai -p acumen-ambient
python3 scripts/verify_qwen_image.py
python3 scripts/verify_oai_agent.py
```

`verify_qwen_image.py` 覆盖：裸模型名/大写模型名回归、引用图片 + @ 头像本地下载转 data URL、
显式参考图不可读自动回退与部分补齐、`message.get` 失败走宿主历史库兜底、`prompts` 并行 + `n`
变体、URL 输出下载、503 重试一次、400 不重试、参数 JSON 容错/截断重试、工具名别名、非法尺寸
回退、模型复读报错与总结失败护栏、Ambient 连续两次出图、附件 10 MiB 边界、请求体/参考图官方
约束与“无工具过程外泄”全局不变量。脚本会拒绝任何不合规请求（`invalid` 列表必须为空）。
结果摘要保存于 `docs/qwen-image-results.json`。

### 真实接口验收（可选，消耗少量真实额度）

`scripts/verify_qwen_live.py` 复用同一离屏骨架（临时实例 + mock-satori + 假文本模型），但图像
供应商指向真实 `https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1`，密钥只从
`DASHSCOPE_API_KEY` 或 `--key-file`（如本机实例 `data/plugins/oai/config.json`）读取且不打印：

```sh
python3 scripts/verify_qwen_live.py --scenario all --key-file ~/acumen/data/plugins/oai/config.json
# 可选 --image 指定真实参考图（默认生成 768x1152 测试图）、--keep-dir 保留输出成品
```

2026-12-31 真实接口实测（结果见 `docs/qwen-image-live-results.json`）：

| 场景 | 内容 | 参考图归一化 | 上游请求 | 端到端 | 输出 |
| --- | --- | --- | --- | --- | --- |
| A 生产故障原样复现 | 引用 1024×2048 PNG + 真实 @ 群友 qlogo 头像，模型写裸 `qwen-image-3.5`，省略 `images` | 引用图 29ms 透传；qlogo 头像真实下载 640×639 86KB 272ms | 1 次 200，refs=2，请求体 1.73MB，141.6s | 143.8s | 1 张 1440×2880 PNG 3.83MB |
| B 连续编辑 | 单参考图 + 显式 `images`（收件箱名）+ `consistent_edit=true` | 指定参考图 26ms 透传 | 1 次 200，refs=1，请求体 1.62MB，132.2s | 134.2s | 1 张 1440×2880 PNG 2.13MB |
| C 并行多图 | `prompts` 两条不同画面、n=1 | 无参考图，请求体 258B | 2 次 200，分别 49.0s / 78.2s，**重叠 49.0s（完全并行）** | 81.2s（串行需 127.2s，1.57x） | 2 张 2304×1728 / 2560×1440 PNG，按提示词顺序发送 |

场景 A 输出与真实参考图场景均为可正常打开的高质量 PNG；场景 B 的连续编辑保留了原图排版与
文字、仅替换主体；场景 C 两张分别符合“午后窗台水彩”与“夜色霓虹”提示词，无 400/重试/格式
错误。未向真实群聊发送任何测试消息。

## 官方参考

- [Qwen Image 3.5 同步生成/编辑 API](https://platform.qianwenai.com/docs/api-reference/image-generation/qwen-text-to-image.md)
- [Qwen Image 3.5 模型页](https://www.qianwenai.com/models/qwen-image-3.5?region=cn-beijing&service-site=asia-pacific-china)
- [阿里云百炼 Qwen Image 文生图文档](https://help.aliyun.com/zh/model-studio/qwen-image-api)
