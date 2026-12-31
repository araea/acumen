# Qwen Image 3.5 与 OAI/Ambient Harness

这份说明记录 Qwen Image 3.5 在 OAI 房间、OAI Agent Harness 与 Ambient 中的统一接入方式。
默认模型是 `qwen/qwen-image-3.5`，默认关闭 Ambient 自动出图。

## 能力面

| 入口 | 使用方式 | 结果 |
| --- | --- | --- |
| OAI 图像房间 | 房间模型设为 `qwen/qwen-image-3.5`，发送画图请求 | 图片直接发到当前会话 |
| OAI Harness | 调用 `image_generate` | 图片发送到当前会话，工具结果保留简短摘要 |
| Ambient Harness | 打开 `image_generation_enabled` 后由模型调用 `image_generate` | 只在模型判断确有画图或改图需求时出图 |
| 参考图编辑 | `images` 传收件箱文件名、工作区路径、绝对路径或图片 URL | 最多 10 张参考图 |
| 连续编辑 | 单张参考图并设置 `consistent_edit=true` | 保持主体一致后继续编辑 |

Qwen Image 原生通道支持透明 RGBA、尺寸、种子、提示词扩展和 1 到 6 张输出。发送层最多发出 6 张图片，并使用稳定的任务幂等键避免重试重复发送。

Qwen Image 3.5 官方同步接口本身延迟较高（实测简单提示词 2 到 3 分钟，复杂多图参考更久），官方 OpenAI 兼容文档建议客户端超时从 600 秒起配置。代码为图像请求统一保留 600 秒超时并在日志记录 `Qwen Image request ... elapsed_ms`。全量 Harness 已提示模型直接调用 `image_generate`，不要先自行下载、缩放或拼接参考图；如只想要确定性直出，可显式加 `--no-extend`，默认保持质量优先。

接口按官方文档对齐（`platform.qianwenai.com/docs/api-reference/image-generation/qwen-text-to-image`）：

- 同步地址为 `https://cn-beijing.maas.qianwenaiapi.com/api/v1/services/aigc/multimodal-generation/generation`，配置里的 `api_base` 写 `https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1` 即可自动推导；旧的 `dashscope.aliyuncs.com`、`maas.*`、`qwencloud` 区域地址继续兼容。
- 质量优先：`prompt_extend=true`、`enable_thinking=true` 固定开启，`qwen-image-3.5` 显式使用 `prompt_extend_mode=agent`；不为了速度关闭思考或改写。
- `size` 在发请求前校验：总像素必须在 `512*512` 到 `2048*2048` 之间，宽高比在 1:8 到 8:1 之间；`auto` 等价于不传，由模型自动推荐分辨率。
- 参考图数量按模型限制：`qwen-image-3.5` / `2.1` 最多 10 张，`qwen-image-3.0` 最多 3 张。
- `consistent_edit` 仅 `qwen-image-3.5` 且恰好一张参考图时下发；多图或其它模型自动忽略。`force_rgba` 与 `consistent_edit` 互斥。

## 触发与会话交互

- OAI 图像房间：房间模型设为 `qwen/qwen-image-3.5` 后，发送 `<房间名> 画一张…` 直接出图，不经过文本模型。
- OAI Harness 房间：`tools=full` 的房间自然语言要求画图或改图，由模型调用 `image_generate`。
- Ambient：在开启搭话的群里 `@机器人`、喊自称 / 小名或发送 `!搭话 …`；只有模型判断需要画图或改图时才调用 `image_generate`。
- 当前消息携带的图片、语音转写与文件附件照常进入收件箱；图像房间和 Harness 会把图片作为参考图。QQ/微信适配器的 `internal:` 临时媒体与 `data:` 引用会经宿主 `fetch_media` 拉取，不会因不是公网 URL 而丢失。
- 单张图片附件落盘上限为 10 MiB（10,485,760 字节），与 Qwen Image API 的单图 10 MB 上限对齐；超过上限不落盘也不作为参考图。收件箱最多保留 200 个文件、最长 7 天。图像请求走文件通道提交，参考图 Base64 请求体不受 2 MiB 字符串上限影响。
- 引用（回复）一条消息时，引用文本作为上下文，引用消息里的图片同样收进收件箱并作为参考图；Ambient 也会读取引用文本与图片。
- 在 OAI 房间触发词之后使用聊天界面的真实 `@` 提及群友，其头像会自动作为参考图（最多 10 位；触发词之前的 `@` 与 `@全体` 不算）。Ambient 的当前消息里被 `@` 的群友头像也会加入 `image_generate` 的参考图来源。
- `image_generate` 省略 `images` 时，默认使用当前消息图片、引用图片与 `@` 用户头像（合计最多 10 张）；显式传入 `images` 时以传入列表为准。

## 配置

将密钥放在控制台的供应商配置、插件数据目录的本地配置，或 `DASHSCOPE_API_KEY` 环境变量。仓库中的示例保持空密钥。

```toml
[plugins.oai]
image_default_model = "qwen/qwen-image-3.5"
image_models = ["qwen-image-3.5", "qwen-image-3.0", "gpt-image-2"]

[plugins.oai.providers.qwen]
api_base = "https://cn-beijing.maas.qianwenaiapi.com/compatible-mode/v1"
api_key = ""
models = ["qwen-image-3.5"]

[plugins.ambient]
image_generation_enabled = true
image_model = "qwen/qwen-image-3.5"
```

OAI 房间可以使用 `qwen/qwen-image-3.5` 作为房间模型。Harness 工具也支持在单次调用中覆盖 `model`。
Ambient 的 `image_model` 会随 `oai.agent_run` 请求传入，并在工具执行时优先于 OAI 全局默认图像模型。

## 工具参数

`image_generate` 必须提供 `prompt`。可选参数如下。

| 参数 | 取值 | 说明 |
| --- | --- | --- |
| `model` | 已配置的图像模型 | 默认使用 `image_model` 或 `image_default_model` |
| `images` | 字符串数组 | 参考图来源，最多 10 张 |
| `size` | `1024x1024` 等 | Qwen 请求会转换成 `1024*1024` |
| `n` | 1 到 6 | 输出张数 |
| `seed` | 0 到 2147483647 | 可复现随机种子 |
| `prompt_extend` | 布尔值 | 默认开启，关闭时使用 `--no-extend` |
| `force_rgba` | 布尔值 | 生成 RGBA 图片 |
| `consistent_edit` | 布尔值 | 需要且只能提供一张参考图 |

自然语言房间请求也可附加这些控制项。示例是 `画一张橘猫海报 --size 1536x1024 --n 2 --seed 7`。

## 通道选择

实现保留了普通 OpenAI Images 供应商的兼容路径，同时为 Qwen 选择原生 DashScope 同步路径。

| 方案 | 实测 | 结论 |
| --- | --- | --- |
| DashScope OpenAI 兼容 `images/generations` | 使用当前凭据返回 HTTP 404 | 不作为 Qwen 默认路径 |
| DashScope 原生同步多模态接口 | 返回图片地址并可直接下载发送 | 作为 Qwen 默认路径 |
| DashScope 异步任务接口 | 能创建任务，需要额外轮询和超时管理 | 保留为后续长任务扩展 |

Qwen 原生请求使用 `/api/v1/services/aigc/multimodal-generation/generation`，响应中的签名图片地址会下载到插件临时目录，发送成功后立即清理。其它图像模型继续使用 `/images/generations`。

## 验证

离屏验收脚本只启动临时实例、mock-satori、假 DashScope 和假文本模型，不访问外网，也不消耗真实额度。

```sh
cargo test --locked --offline -p acumen-oai -p acumen-ambient
cargo build --offline -p acumen-host -p acumen-mock-satori -p acumen-oai -p acumen-ambient
python3 scripts/verify_qwen_image.py
python3 scripts/verify_oai_agent.py
```

验收覆盖 OAI 房间直出、原生请求体、尺寸与种子、图片发送清理、`@` 用户头像与引用图片垫图、OAI 全量 Harness 与 Ambient 的 `image_generate` 参考图回退、Ambient 的工具目录与配置传递。

## 官方参考

- [Qwen Image 3.5 模型页](https://www.qianwenai.com/models/qwen-image-3.5?region=cn-beijing&service-site=asia-pacific-china)
- [阿里云百炼 Qwen Image 文生图文档](https://help.aliyun.com/zh/model-studio/qwen-image-api)
