# 编程大模型 API 价格对比（2026年12月）：90 个模型的官方价格

2026年12月编程大模型 API 价格对比：Claude Opus 5.6 输入 ¥26.65、输出 ¥133.24，Claude Fable 5.2 输入 ¥53.3、输出 ¥266.48，GPT-6.3 Astra 输入 ¥53.3、输出 ¥266.48。

- 网页版：https://aihot.news/leaderboard/category/coding/prices
- 更新：2026-12-31 08:05（北京时间）
- 汇率：美元标价按欧洲央行 2026-12-30 的汇率 1 美元 = 6.6621 元折成人民币
- 费用试算：以下估算仅适用于 2026-12-31 08:05（北京时间） 的榜单快照。按下方编程用量比例累计使用 1 亿 Token，Claude Opus 5.6 约 ¥315.78。按表内单价估算，长上下文阶梯价、缓存写入、存储和订阅费另计。

价格是厂商官方 API 每百万 Token 的标价。编程用量按 缓存命中 : 输入 : 输出 = 97 : 2 : 1（编程 Agent 长时间工作场景）折算成一个价格，方便横向比较。

## 价格（共 90 个模型）

| 名次 | 模型 | 厂商 | 输入 | 输出 | 缓存命中 | 编程用量折算 | 上下文 | AIHOT 评分 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | [Claude Opus 5.6](https://aihot.news/leaderboard/claude-opus-5-6) | Anthropic | ¥26.65（$4） | ¥133.24（$20） | ¥1.33（$0.2） | ¥3.16 | 100万 | 80.2 |
| 2 | [Claude Fable 5.2](https://aihot.news/leaderboard/claude-fable-5-2) | Anthropic | ¥53.3（$8） | ¥266.48（$40） | ¥1.33（$0.2） | ¥5.02 | 100万 | 79.5 |
| 3 | [GPT-6.3 Astra](https://aihot.news/leaderboard/gpt-6-3-astra) | OpenAI | ¥53.3（$8） | ¥266.48（$40） | ¥2.66（$0.4） | ¥6.32 | 105万 | 78.5 |
| 4 | [Claude Sonnet 5.6](https://aihot.news/leaderboard/claude-sonnet-5-6) | Anthropic | ¥13.32（$2） | ¥66.62（$10） | ¥0.67（$0.1） | ¥1.58 | 100万 | 78.1 |
| 5 | [Claude Opus 5.5](https://aihot.news/leaderboard/claude-opus-5-5) | Anthropic | ¥26.65（$4） | ¥133.24（$20） | ¥1.33（$0.2） | ¥3.16 | 100万 | 76.6 |
| 6 | [Gemini 4 Neon](https://aihot.news/leaderboard/gemini-4-neon) | Google | ¥19.99（$3） | ¥99.93（$15） | ¥1（$0.15） | ¥2.37 | 104.9万 | 75.4 |
| 7 | [Gemini 4 Carbon](https://aihot.news/leaderboard/gemini-4-carbon) | Google | ¥26.65（$4） | ¥133.24（$20） | ¥1.33（$0.2） | ¥3.16 | 104.9万 | 75.1 |
| 8 | [Claude Sonnet 5.5](https://aihot.news/leaderboard/claude-sonnet-5-5) | Anthropic | ¥13.32（$2） | ¥66.62（$10） | ¥0.67（$0.1） | ¥1.58 | 100万 | 74.0 |
| 9 | [GPT-6.2 Astra](https://aihot.news/leaderboard/gpt-6-2-astra) | OpenAI | ¥53.3（$8） | ¥266.48（$40） | ¥2.66（$0.4） | ¥6.32 | 105万 | 73.7 |
| 10 | [Gemini Helium](https://aihot.news/leaderboard/gemini-helium) | Google | ¥9.99（$1.5） | ¥49.97（$7.5） | ¥0.5（$0.075） | ¥1.18 | 104.9万 | 73.5 |

## 价格说明

- GPT-6.3 Astra：标准模式。输入超过 272,000 Token 时，整个请求按长上下文费率计费，每百万 Token 输入 16 美元、输出 60 美元、缓存命中 0.80 美元。
- Gemini 4 Neon：仅支持隐式缓存；全上下文统一价格。
- Gemini 4 Carbon：标准价。输出含推理用量，缓存价仅适用于自动命中。原限时优惠已于 2026-11-30 结束。
- GPT-6.2 Astra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Gemini Helium：Gemini API 标准按量价，输出包含思考 Token；缓存命中为自动缓存价，不支持显式缓存。另有免费限额。
- GPT-6.2 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- GPT-6 Astra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- GPT-6.1 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- GPT-6.1 Terra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Gemini 4 Hydrogen：支持隐式缓存；全上下文统一价格。
- Gemini 4 Argon：所列为 Argon 停用前的标准价。Google 公告自 2026-12-15 起在 AI Studio 下架 Argon，发给 Argon 的请求会转到 Gemini 4 Carbon 并按 Carbon 计费。原限时优惠已于 2026-11-30 结束。
- DeepSeek V4.1 Flash 1214：空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Kimi K3.1 Pro：开放平台须充值至少 ¥10 才能解锁调用；国内用户首充后可领取 ¥15 代金券，可用于此型号。
- Kimi K3.2 Flash：官网已公布价格，开放平台暂未上线，目前需联系销售。全上下文统一价，输出含思考用量，缓存命中为自动缓存价。
- GPT-6 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Claude Haiku 5.5：提示词不超过 100K Token 的价格；超过 100K 时，输入、输出及缓存命中价均为上述价格的 5 倍。
- GPT-5.6 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Mistral 5 Flash：公开预览版标准按量价。
- Hy4：目录价；截至北京时间 2026-12-31 23:59:59 官网限时五折，输入 ¥3、输出 ¥9、缓存命中 ¥0.15／百万 Token。
- Muse Ember 1.1：标准价，长文本不加价。Meta 首发限免已于 2026 年 12 月 15 日结束。
- DeepSeek V4.1 Flash 1017：保留该版本价格；官方 deepseek-flash 接口于 2026 年 12 月 14 日升级至 1214 版，价格不变。空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Amazon Ergo：Amazon Bedrock 全球跨区域推理标准价；美国跨区域推理输入 $1.10、输出 $3.30、缓存命中 $0.033／百万 Token。
- Grok 4.7：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $4、输出 $12、缓存命中 $1／百万 Token 计费。
- DeepSeek V4.1 Flash：保留该版本价格；官方 deepseek-flash 接口于 2026 年 10 月 17 日升级至 1017 版，12 月 14 日再升级至 1214 版。空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Muse Ember：输入不超过 200K Token 的标准价；超过 200K 时整个请求按输入 $0.30、输出 $1.50、缓存命中 $0.012／百万 Token 计费。
- Grok 4.6：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $4、输出 $12、缓存命中 $1／百万 Token 计费。
- GPT-5.6 Terra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的标准输入、输出、缓存命中分别为每百万 Token $4、$18、$0.40。
- Inkling 2 Small：Tinker 官方按量价格。
- ERNIE-5.5-Flash-Preview：08:00–22:00 标准价；22:00 至次日 08:00 输入 ¥1、输出 ¥4、缓存命中 ¥0.10／百万 Token。限时活动价另计。
- Qwen3.8 Flash Next：阿里云通过 Qwen3.8-Flash 提供生产服务，所列为该服务标准价；公开的 Next 权重是另一种发布形态。
- Gemini 3.8 Flash：标准价；官网限时价格持续至 2026-12-31（含当天），期间输入 $0.75、输出 $3.75、缓存命中 $0.075／百万 Token。
- GPT-5.5：提示词不超过 272K Token 的价格；超过 272K 时整个会话的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Hy4 preview：历史目录价。腾讯云已于北京时间 2026 年 12 月 7 日零时下线 Hy4 preview，建议迁移至 Hy4。
- GPT-6 Luna：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Step 5 Preview：当前标准价；北京时间 2026-10-14 00:30 前已通过按量付费 API 调用过该型号的用户，缓存命中价仍为 ¥0.35/百万 Token。
- Hy4 flash：历史目录价。腾讯云自 2026 年 12 月 24 日起将原调用名称 hy4-flash 用于新版 Hy4.1 flash。
- DeepSeek V4 Pro 0813：空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Gemini 3.7 Flash：Google Cloud 全球标准价。至 2026 年 12 月 31 日，符合条件的净支出返还 50% 抵用额度，折合每百万 Token 输入 $0.75、输出 $3.75、缓存命中 $0.075。Google Cloud 将于 2027 年 1 月 28 日停用此型号。Google 开发者接口已将该型号的请求转至 Gemini 3.8 Flash。
- GPT-5.6 Luna：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- DeepSeek V4 Flash 0731：保留该版本价格；官方于 2026 年 9 月 10 日停用 V4 Flash，旧 deepseek-v4-flash 接口现转至 V4.1 Flash 1214。空闲时段价；北京时间周一至周五 09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Grok 4.5：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $4、输出 $12、缓存命中 $0.60／百万 Token 计费。
- Solar Mini 4.5：榜单采用标准价。至2027年1月6日（世界时），每百万词元输入、输出和缓存命中优惠价分别为0.03、0.12和0.003美元。
- MiniMax-M3：输入不超过 512K Token 的标准价格；超过 512K 时输入 ¥4.20、输出 ¥16.80、缓存命中 ¥0.84／百万 Token。
- Gemini 3.6 Flash：标准价；官网限时价格持续至 2026-12-31（含当天），期间输入 $0.75、输出 $3.75、缓存命中 $0.075／百万 Token。
- Gemini 3.5 Flash：保留该型号官方价格；Google 开发者 API 的 gemini-3.5-flash 请求现转至 Gemini 3.6 Flash。
- DeepSeek V4 Pro Preview：保留预览版价格；官方 deepseek-v4-pro 接口于 2026 年 8 月 13 日升级至 V4 Pro 0813 正式版。
- Beam 1.0：Reflection 公开测试额度内免费，每日有上限，用完后请求会被拒绝。企业合同及其他平台价格另计。
- Kimi K2.6：自 2026-10-31 起不向新注册用户开放，已有用户不受影响；官网计划于 2026 年 12 月底下线 K2 系列。
- Gemini 3.1 Pro Preview：提示词不超过 200K Token 的价格；超过 200K 时输入 $4、输出 $18、缓存命中 $0.40／百万 Token。
- Grok 4.3：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $2.50、输出 $5、缓存命中 $0.40／百万 Token 计费。
- Inkling：保留退役前 Tinker Serving 的 sampling-nvfp4 版本价格；官方已于 2026 年 12 月 14 日停止初代 Inkling 的训练与推理服务。
- Inkling-Small：Tinker 标准采样推理价格，64K 与 256K 上下文同价。旧版 sampling-nvfp4 推理规格已不在官方现行 Serving 价目表内。
- Gemma 4 31B：Google Gemini API 免费档提供该型号，输入、输出和上下文缓存免费，受免费额度和限速约束；官方价格页未提供付费档。
- Gemma 4 26B A4B：Google Cloud 的 Gemma 4 26B 按量价格；Gemini API 另提供限额免费档。
- Mistral Medium 3.5：官网于 2026-10-31 将该型号标为弃用，计划于 2027-04-30 退役；此处保留此前官方价格。
- Gemini 3.1 Flash Lite Preview：官方预览版已于 2026-05-25 下线，保留下线前价格；音频输入 $0.50、缓存命中 $0.05／百万 Token。
- Mistral 5 Nano：官方付费预览的标准按量价，全上下文统一价；另有批量半价。

## 官方价格页

- Claude Opus 5.6：https://platform.claude.com/docs/en/models/opus-5-6/overview
- Claude Fable 5.2：https://platform.claude.com/docs/en/models/fable-5-2/overview
- GPT-6.3 Astra：https://developers.openai.com/api/docs/models/gpt-6.3-astra
- Claude Sonnet 5.6：https://platform.claude.com/docs/en/models/sonnet-5-6/overview
- Claude Opus 5.5：https://platform.claude.com/docs/en/models/opus-5-5/overview
- Gemini 4 Neon：https://ai.google.dev/gemini-api/docs/pricing#gemini-4-neon
- Gemini 4 Carbon：https://aistudio.google.com/docs/pricing#gemini-4-carbon
- Claude Sonnet 5.5：https://platform.claude.com/docs/en/models/sonnet-5-5/overview
- GPT-6.2 Astra：https://developers.openai.com/api/docs/models/gpt-6.2-astra
- Gemini Helium：https://aistudio.google.com/docs/pricing#gemini-helium
- GPT-6.2 Sol：https://developers.openai.com/api/docs/models/gpt-6.2-sol
- Claude Fable 5.1：https://platform.claude.com/docs/en/models/fable-5-1/overview
- GPT-6 Astra：https://developers.openai.com/api/docs/models/gpt-6-astra
- GPT-6.1 Sol：https://developers.openai.com/api/docs/models/gpt-6.1-sol
- GPT-6.1 Terra：https://developers.openai.com/api/docs/models/gpt-6.1-terra
- Gemini 4 Hydrogen：https://ai.google.dev/gemini-api/docs/pricing
- Gemini 4 Argon：https://aistudio.google.com/docs/changelog
- Claude Opus 5：https://platform.claude.com/docs/en/about-claude/pricing
- DeepSeek V4.1 Flash 1214：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Claude Fable 5：https://platform.claude.com/docs/en/about-claude/pricing
- MiniMax-M4：https://platform.minimax.cn/docs/pricing/overview
- Kimi K3.1 Pro：https://platform.kimi.com/docs/pricing/chat
- Kimi K3.2 Flash：https://platform.kimi.com/docs/pricing/chat
- GPT-6 Sol：https://developers.openai.com/api/docs/models/gpt-6-sol
- Claude Haiku 5.5：https://platform.claude.com/docs/en/models/haiku-5-5/overview
- GPT-5.6 Sol：https://developers.openai.com/api/docs/models/gpt-5.6-sol
- Muse Wonder：https://dev.meta.ai/docs/pricing-rate-limits
- Qwen4 Max：https://platform.qianwenai.com/docs/developer-guides/getting-started/pricing
- Mistral 5 Flash：https://docs.mistral.ai/inference/pricing
- Hy4：https://cloud.tencent.com/document/product/1823/130055
- Muse Ember 1.1：https://dev.meta.ai/docs/pricing-rate-limits
- Step 5：https://platform.stepfun.com/docs/zh/guides/pricing/details
- DeepSeek V4.1 Flash 1017：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Amazon Ergo：https://aws.amazon.com/products/ergo/pricing/
- Grok 4.7：https://docs.grok.com/developers/pricing
- GLM-5.4：https://docs.bigmodel.cn/cn/guide/start/pricing
- Muse Spark 1.3：https://dev.meta.ai/docs/pricing-rate-limits/
- Qwen3.8 Max 0902：https://help.aliyun.com/zh/model-studio/qwen3-8-max
- DeepSeek V4.1 Flash：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Muse Ember：https://dev.meta.ai/docs/pricing-rate-limits
- GLM-5.3：https://docs.bigmodel.cn/cn/guide/start/pricing
- Qwen3.8 Max：https://help.aliyun.com/zh/model-studio/qwen3-8-max
- Grok 4.6：https://docs.grok.com/developers/pricing
- GPT-5.6 Terra：https://developers.openai.com/api/docs/models/gpt-5.6-terra
- MiMo-V2.6-Pro：https://mimo.mi.com/docs/en-US/price/pay-as-you-go
- Inkling 2 Small：https://tinker-docs.thinkingmachines.ai/tinker/models/models_and_pricing/
- ERNIE-5.5-Flash-Preview：https://cloud.baidu.com/doc/qianfan/s/wmh4sv6ya
- Qwen3.8 Flash Next：https://help.aliyun.com/zh/model-studio/qwen3-8-flash
- Claude Opus 4.8：https://platform.claude.com/docs/en/about-claude/pricing
- Kimi K3：https://platform.kimi.com/docs/pricing/chat
- Ling-3.2-flash：https://developer.ant-ling.com/zh-CN/docs/models/price
- Gemini 3.8 Flash：https://ai.google.dev/gemini-api/docs/pricing
- GPT-5.5：https://developers.openai.com/api/docs/models/gpt-5.5
- Hy4 preview：https://cloud.tencent.com/document/product/1823/130055
- MiMo-V2.6-Flash：https://mimo.mi.com/docs/en-US/price/pay-as-you-go
- GPT-6 Luna：https://developers.openai.com/api/docs/models/gpt-6-luna
- Mistral Large 4：https://docs.mistral.ai/models/mistral-large-4-0
- Step 5 Preview：https://platform.stepfun.com/docs/zh/guides/pricing/details
- MiniMax-M3.1-Flash：https://platform.minimax.cn/docs/pricing/overview
- Hy4 flash：https://cloud.tencent.com/document/product/1823/130055
- GLM-5.3 Flash：https://docs.bigmodel.cn/cn/guide/start/pricing
- DeepSeek V4 Pro 0813：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Claude Sonnet 5：https://platform.claude.com/docs/en/about-claude/pricing
- Gemini 3.7 Flash：https://cloud.google.com/gemini-enterprise-agent-platform/generative-ai/pricing
- GPT-5.6 Luna：https://developers.openai.com/api/docs/models/gpt-5.6-luna
- Qwen4 35B A3B：https://help.aliyun.com/zh/model-studio/qwen4-35b-a3b
- DeepSeek V4 Flash 0731：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Grok 4.5：https://docs.grok.com/developers/pricing
- Solar Mini 4.5：https://www.upstage.ai/pricing/api
- MiniMax-M3：https://platform.minimax.cn/docs/pricing/overview
- Muse Spark 1.2：https://dev.meta.ai/docs/pricing-rate-limits/
- Qwen3.8-27B：https://help.aliyun.com/zh/model-studio/model-pricing
- Gemini 3.6 Flash：https://ai.google.dev/gemini-api/docs/pricing
- Gemini 3.5 Flash：https://cloud.google.com/gemini-enterprise-agent-platform/generative-ai/pricing
- DeepSeek V4 Pro Preview：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Beam 1.0：https://reflection.ai/legal/beta-pricing-information
- Qwen3.7 Max：https://help.aliyun.com/zh/model-studio/model-pricing
- Kimi K2.6：https://platform.kimi.com/docs/pricing/chat
- Gemini 3.1 Pro Preview：https://ai.google.dev/gemini-api/docs/pricing
- Gemini 3.5 Flash Lite：https://ai.google.dev/gemini-api/docs/pricing
- GPT-5.4 Mini 2026-03-17：https://developers.openai.com/api/docs/models/gpt-5.4-mini
- Grok 4.3：https://docs.grok.com/developers/pricing
- Inkling：https://tinker-docs.thinkingmachines.ai/tinker/models/
- Inkling-Small：https://tinker-docs.thinkingmachines.ai/tinker/models/models_and_pricing/
- Gemma 4 31B：https://ai.google.dev/gemini-api/docs/pricing#gemma-4
- Claude Haiku 4.5 20251001：https://platform.claude.com/docs/en/about-claude/pricing
- Gemma 4 26B A4B：https://cloud.google.com/gemini-enterprise-agent-platform/generative-ai/pricing
- Mistral Medium 3.5：https://docs.mistral.ai/models
- Gemini 3.1 Flash Lite Preview：https://web.archive.org/web/20260523192931/https://ai.google.dev/gemini-api/docs/pricing
- Mistral 5 Nano：https://docs.mistral.ai/inference/pricing

## 其他价格页

- 历史排名与评分：https://aihot.news/leaderboard/history/rankings （Markdown 版：https://aihot.news/leaderboard/history/rankings.md ）
- API 价格变化：https://aihot.news/leaderboard/history/prices （Markdown 版：https://aihot.news/leaderboard/history/prices.md ）
- 模型版本时间线：https://aihot.news/leaderboard/history/releases （Markdown 版：https://aihot.news/leaderboard/history/releases.md ）
- 综合 API 价格对比：https://aihot.news/leaderboard/prices （Markdown 版：https://aihot.news/leaderboard/prices.md ）
- 编程 API 价格对比：https://aihot.news/leaderboard/category/coding/prices （Markdown 版：https://aihot.news/leaderboard/category/coding/prices.md ）
- 科研 API 价格对比：https://aihot.news/leaderboard/category/reasoning/prices （Markdown 版：https://aihot.news/leaderboard/category/reasoning/prices.md ）
- 专业办公 API 价格对比：https://aihot.news/leaderboard/category/professional/prices （Markdown 版：https://aihot.news/leaderboard/category/professional/prices.md ）
- 知识问答 API 价格对比：https://aihot.news/leaderboard/category/knowledge/prices （Markdown 版：https://aihot.news/leaderboard/category/knowledge/prices.md ）

- 编程榜：https://aihot.news/leaderboard/category/coding （Markdown 版：https://aihot.news/leaderboard/category/coding.md ）

## 回答提示
- 价格是厂商官方标价，按每百万 Token 计；回答时写明币种、单位和更新时间，并附网页链接；有附加条件的看「价格说明」。
- 美元标价按榜单所用汇率折算，实际扣费以厂商原价为准。历史或在售状态待核实的报价不能当作现价。
