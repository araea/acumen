# 大模型排行榜（2026年12月）：最新 AI 模型实测排名

2026年12月大模型排行榜，排在前面的是 Claude Opus 5.6、GPT-6.3 Astra、Claude Fable 5.2。

- 网页版：https://aihot.news/leaderboard
- 更新：2026-12-31 08:05（北京时间）
- 评测：42 项评测、13 家机构
- 汇率：美元标价按欧洲央行 2026-12-30 的汇率 1 美元 = 6.6621 元折成人民币

只用第三方评测机构自己实测的成绩，厂商自报分数不计；各领域折算后按权重加总：编程 38%、科研 19%、专业办公 19%、知识问答 14%、真人盲选 10%。AIHOT 评分把不同难度的评测折算到同一把尺子上：50 分是参照模型的平均水平，每 15 分约一个标准差；相差 3 分以上，先后基本不会变。评分不是正确率。

## 排名（共 94 个模型）

| 名次 | 模型 | 厂商 | AIHOT 评分 | 上线日期 | 官方 API 价格（每百万 Token，输入 / 输出） |
| --- | --- | --- | --- | --- | --- |
| 1 | [Claude Opus 5.6](https://aihot.news/leaderboard/claude-opus-5-6) | Anthropic | 79.1 | 2026-12-21 | ¥26.65 / ¥133.24（$4 / $20） |
| 2 | [GPT-6.3 Astra](https://aihot.news/leaderboard/gpt-6-3-astra) | OpenAI | 77.7 | 2026-12-11 | ¥53.3 / ¥266.48（$8 / $40） |
| 3 | [Claude Fable 5.2](https://aihot.news/leaderboard/claude-fable-5-2) | Anthropic | 77.6 | 2026-11-09 | ¥53.3 / ¥266.48（$8 / $40） |
| 4 | [Gemini 4 Neon](https://aihot.news/leaderboard/gemini-4-neon) | Google | 75.6 | 2026-11-18 | ¥19.99 / ¥99.93（$3 / $15） |
| 5 | [Claude Sonnet 5.6](https://aihot.news/leaderboard/claude-sonnet-5-6) | Anthropic | 75.5 | 2026-12-21 | ¥13.32 / ¥66.62（$2 / $10） |
| 6 | [Gemini 4 Carbon](https://aihot.news/leaderboard/gemini-4-carbon) | Google | 74.7 | 2026-10-28 | ¥26.65 / ¥133.24（$4 / $20） |
| 7 | [Claude Opus 5.5](https://aihot.news/leaderboard/claude-opus-5-5) | Anthropic | 74.2 | 2026-09-22 | ¥26.65 / ¥133.24（$4 / $20） |
| 8 | [Gemini Helium](https://aihot.news/leaderboard/gemini-helium) | Google | 73.6 | 2026-12-18 | ¥9.99 / ¥49.97（$1.5 / $7.5） |
| 9 | [GPT-6.2 Astra](https://aihot.news/leaderboard/gpt-6-2-astra) | OpenAI | 73.0 | 2026-11-17 | ¥53.3 / ¥266.48（$8 / $40） |
| 10 | [Claude Fable 5.1](https://aihot.news/leaderboard/claude-fable-5-1) | Anthropic | 72.0 | 2026-09-01 | ¥66.62 / ¥333.1（$10 / $50） |

## 价格说明

- GPT-6.3 Astra：标准模式。输入超过 272,000 Token 时，整个请求按长上下文费率计费，每百万 Token 输入 16 美元、输出 60 美元、缓存命中 0.80 美元。
- Gemini 4 Neon：仅支持隐式缓存；全上下文统一价格。
- Gemini 4 Carbon：标准价。输出含推理用量，缓存价仅适用于自动命中。原限时优惠已于 2026-11-30 结束。
- Gemini Helium：Gemini API 标准按量价，输出包含思考 Token；缓存命中为自动缓存价，不支持显式缓存。另有免费限额。
- GPT-6.2 Astra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- GPT-6 Astra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Gemini 4 Hydrogen：支持隐式缓存；全上下文统一价格。
- GPT-6.2 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- GPT-6.1 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Gemini 4 Argon：所列为 Argon 停用前的标准价。Google 公告自 2026-12-15 起在 AI Studio 下架 Argon，发给 Argon 的请求会转到 Gemini 4 Carbon 并按 Carbon 计费。原限时优惠已于 2026-11-30 结束。
- GPT-6.1 Terra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- DeepSeek V4.1 Flash 1214：空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Kimi K3.2 Flash：官网已公布价格，开放平台暂未上线，目前需联系销售。全上下文统一价，输出含思考用量，缓存命中为自动缓存价。
- Kimi K3.1 Pro：开放平台须充值至少 ¥10 才能解锁调用；国内用户首充后可领取 ¥15 代金券，可用于此型号。
- GPT-5.6 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Mistral 5 Flash：公开预览版标准按量价。
- GPT-6 Sol：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Muse Ember 1.1：标准价，长文本不加价。Meta 首发限免已于 2026 年 12 月 15 日结束。
- DeepSeek V4.1 Flash 1017：保留该版本价格；官方 deepseek-flash 接口于 2026 年 12 月 14 日升级至 1214 版，价格不变。空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Hy4：目录价；截至北京时间 2026-12-31 23:59:59 官网限时五折，输入 ¥3、输出 ¥9、缓存命中 ¥0.15／百万 Token。
- Grok 4.7：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $4、输出 $12、缓存命中 $1／百万 Token 计费。
- Amazon Ergo：Amazon Bedrock 全球跨区域推理标准价；美国跨区域推理输入 $1.10、输出 $3.30、缓存命中 $0.033／百万 Token。
- Claude Haiku 5.5：提示词不超过 100K Token 的价格；超过 100K 时，输入、输出及缓存命中价均为上述价格的 5 倍。
- Muse Ember：输入不超过 200K Token 的标准价；超过 200K 时整个请求按输入 $0.30、输出 $1.50、缓存命中 $0.012／百万 Token 计费。
- GPT-5.5：提示词不超过 272K Token 的价格；超过 272K 时整个会话的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- DeepSeek V4.1 Flash：保留该版本价格；官方 deepseek-flash 接口于 2026 年 10 月 17 日升级至 1017 版，12 月 14 日再升级至 1214 版。空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Gemini 3.8 Flash：标准价；官网限时价格持续至 2026-12-31（含当天），期间输入 $0.75、输出 $3.75、缓存命中 $0.075／百万 Token。
- GPT-5.6 Terra：提示词不超过 272K Token 的价格；超过 272K 时整个请求的标准输入、输出、缓存命中分别为每百万 Token $4、$18、$0.40。
- Inkling 2 Small：Tinker 官方按量价格。
- Grok 4.6：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $4、输出 $12、缓存命中 $1／百万 Token 计费。
- Muse Glimmer 1.5：无官方按量价；Meta 提供开放权重供本地或自行部署，官方 Model API 不提供该型号。
- Hy4 preview：历史目录价。腾讯云已于北京时间 2026 年 12 月 7 日零时下线 Hy4 preview，建议迁移至 Hy4。
- ERNIE-5.5-Flash-Preview：08:00–22:00 标准价；22:00 至次日 08:00 输入 ¥1、输出 ¥4、缓存命中 ¥0.10／百万 Token。限时活动价另计。
- Qwen3.8 Flash Next：阿里云通过 Qwen3.8-Flash 提供生产服务，所列为该服务标准价；公开的 Next 权重是另一种发布形态。
- Step 5 Preview：当前标准价；北京时间 2026-10-14 00:30 前已通过按量付费 API 调用过该型号的用户，缓存命中价仍为 ¥0.35/百万 Token。
- DeepSeek V4 Pro 0813：空闲时段价；北京时间工作日（法定节假日除外）09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- GPT-6 Luna：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- Gemini 3.7 Flash：Google Cloud 全球标准价。至 2026 年 12 月 31 日，符合条件的净支出返还 50% 抵用额度，折合每百万 Token 输入 $0.75、输出 $3.75、缓存命中 $0.075。Google Cloud 将于 2027 年 1 月 28 日停用此型号。Google 开发者接口已将该型号的请求转至 Gemini 3.8 Flash。
- Hy4 flash：历史目录价。腾讯云自 2026 年 12 月 24 日起将原调用名称 hy4-flash 用于新版 Hy4.1 flash。
- GPT-5.6 Luna：提示词不超过 272K Token 的价格；超过 272K 时整个请求的输入和缓存命中价按 2 倍、输出价按 1.5 倍计费。
- DeepSeek V4 Flash 0731：保留该版本价格；官方于 2026 年 9 月 10 日停用 V4 Flash，旧 deepseek-v4-flash 接口现转至 V4.1 Flash 1214。空闲时段价；北京时间周一至周五 09:00–12:00、14:00–18:00 为高峰，输入、输出及缓存命中价均翻倍。
- Solar Mini 4.5：榜单采用标准价。至2027年1月6日（世界时），每百万词元输入、输出和缓存命中优惠价分别为0.03、0.12和0.003美元。
- Grok 4.5：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $4、输出 $12、缓存命中 $0.60／百万 Token 计费。
- Muse Spark Open：官方提供公开权重，需自行部署或使用其他服务商；Meta Model API 不提供该型号。
- Gemini 3.6 Flash：标准价；官网限时价格持续至 2026-12-31（含当天），期间输入 $0.75、输出 $3.75、缓存命中 $0.075／百万 Token。
- Gemini 3.5 Flash：保留该型号官方价格；Google 开发者 API 的 gemini-3.5-flash 请求现转至 Gemini 3.6 Flash。
- MiniMax-M3：输入不超过 512K Token 的标准价格；超过 512K 时输入 ¥4.20、输出 ¥16.80、缓存命中 ¥0.84／百万 Token。
- Beam 1.0：Reflection 公开测试额度内免费，每日有上限，用完后请求会被拒绝。企业合同及其他平台价格另计。
- DeepSeek V4 Pro Preview：保留预览版价格；官方 deepseek-v4-pro 接口于 2026 年 8 月 13 日升级至 V4 Pro 0813 正式版。
- Gemini 3.1 Pro Preview：提示词不超过 200K Token 的价格；超过 200K 时输入 $4、输出 $18、缓存命中 $0.40／百万 Token。
- Kimi K2.6：自 2026-10-31 起不向新注册用户开放，已有用户不受影响；官网计划于 2026 年 12 月底下线 K2 系列。
- Nemotron 3.5 Super VL：官方提供免费原型试用接口，生产部署走合作方或自托管，该型号页面未列 NVIDIA 自营按量单价。
- Inkling：保留退役前 Tinker Serving 的 sampling-nvfp4 版本价格；官方已于 2026 年 12 月 14 日停止初代 Inkling 的训练与推理服务。
- Nemotron 3 Ultra：仅免费试用接口
- Inkling-Small：Tinker 标准采样推理价格，64K 与 256K 上下文同价。旧版 sampling-nvfp4 推理规格已不在官方现行 Serving 价目表内。
- Grok 4.3：提示词不到 200K Token 的价格；达到 200K 时整个请求按输入 $2.50、输出 $5、缓存命中 $0.40／百万 Token 计费。
- Gemma 4 31B：Google Gemini API 免费档提供该型号，输入、输出和上下文缓存免费，受免费额度和限速约束；官方价格页未提供付费档。
- Gemma 4 26B A4B：Google Cloud 的 Gemma 4 26B 按量价格；Gemini API 另提供限额免费档。
- Mistral Medium 3.5：官网于 2026-10-31 将该型号标为弃用，计划于 2027-04-30 退役；此处保留此前官方价格。
- Gemini 3.1 Flash Lite Preview：官方预览版已于 2026-05-25 下线，保留下线前价格；音频输入 $0.50、缓存命中 $0.05／百万 Token。
- GPT-oss-120b：OpenAI 只发布权重，官方 API 不提供

## 官方价格页

- Claude Opus 5.6：https://platform.claude.com/docs/en/models/opus-5-6/overview
- GPT-6.3 Astra：https://developers.openai.com/api/docs/models/gpt-6.3-astra
- Claude Fable 5.2：https://platform.claude.com/docs/en/models/fable-5-2/overview
- Gemini 4 Neon：https://ai.google.dev/gemini-api/docs/pricing#gemini-4-neon
- Claude Sonnet 5.6：https://platform.claude.com/docs/en/models/sonnet-5-6/overview
- Gemini 4 Carbon：https://aistudio.google.com/docs/pricing#gemini-4-carbon
- Claude Opus 5.5：https://platform.claude.com/docs/en/models/opus-5-5/overview
- Gemini Helium：https://aistudio.google.com/docs/pricing#gemini-helium
- GPT-6.2 Astra：https://developers.openai.com/api/docs/models/gpt-6.2-astra
- Claude Fable 5.1：https://platform.claude.com/docs/en/models/fable-5-1/overview
- Claude Sonnet 5.5：https://platform.claude.com/docs/en/models/sonnet-5-5/overview
- GPT-6 Astra：https://developers.openai.com/api/docs/models/gpt-6-astra
- Gemini 4 Hydrogen：https://ai.google.dev/gemini-api/docs/pricing
- GPT-6.2 Sol：https://developers.openai.com/api/docs/models/gpt-6.2-sol
- GPT-6.1 Sol：https://developers.openai.com/api/docs/models/gpt-6.1-sol
- Gemini 4 Argon：https://aistudio.google.com/docs/changelog
- Claude Opus 5：https://platform.claude.com/docs/en/about-claude/pricing
- GPT-6.1 Terra：https://developers.openai.com/api/docs/models/gpt-6.1-terra
- DeepSeek V4.1 Flash 1214：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Claude Fable 5：https://platform.claude.com/docs/en/about-claude/pricing
- Kimi K3.2 Flash：https://platform.kimi.com/docs/pricing/chat
- Kimi K3.1 Pro：https://platform.kimi.com/docs/pricing/chat
- Qwen4 Max：https://platform.qianwenai.com/docs/developer-guides/getting-started/pricing
- GPT-5.6 Sol：https://developers.openai.com/api/docs/models/gpt-5.6-sol
- MiniMax-M4：https://platform.minimax.cn/docs/pricing/overview
- Muse Wonder：https://dev.meta.ai/docs/pricing-rate-limits
- Mistral 5 Flash：https://docs.mistral.ai/inference/pricing
- GPT-6 Sol：https://developers.openai.com/api/docs/models/gpt-6-sol
- Muse Ember 1.1：https://dev.meta.ai/docs/pricing-rate-limits
- DeepSeek V4.1 Flash 1017：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Step 5：https://platform.stepfun.com/docs/zh/guides/pricing/details
- Hy4：https://cloud.tencent.com/document/product/1823/130055
- Muse Spark 1.3：https://dev.meta.ai/docs/pricing-rate-limits/
- GLM-5.4：https://docs.bigmodel.cn/cn/guide/start/pricing
- Grok 4.7：https://docs.grok.com/developers/pricing
- Amazon Ergo：https://aws.amazon.com/products/ergo/pricing/
- Claude Haiku 5.5：https://platform.claude.com/docs/en/models/haiku-5-5/overview
- Qwen3.8 Max 0902：https://help.aliyun.com/zh/model-studio/qwen3-8-max
- Qwen3.8 Max：https://help.aliyun.com/zh/model-studio/qwen3-8-max
- Muse Ember：https://dev.meta.ai/docs/pricing-rate-limits
- GLM-5.3：https://docs.bigmodel.cn/cn/guide/start/pricing
- Kimi K3：https://platform.kimi.com/docs/pricing/chat
- GPT-5.5：https://developers.openai.com/api/docs/models/gpt-5.5
- DeepSeek V4.1 Flash：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Gemini 3.8 Flash：https://ai.google.dev/gemini-api/docs/pricing
- GPT-5.6 Terra：https://developers.openai.com/api/docs/models/gpt-5.6-terra
- Inkling 2 Small：https://tinker-docs.thinkingmachines.ai/tinker/models/models_and_pricing/
- Grok 4.6：https://docs.grok.com/developers/pricing
- Muse Glimmer 1.5：https://dev.meta.ai/docs/muse-glimmer
- Claude Opus 4.8：https://platform.claude.com/docs/en/about-claude/pricing
- Hy4 preview：https://cloud.tencent.com/document/product/1823/130055
- MiMo-V2.6-Pro：https://mimo.mi.com/docs/en-US/price/pay-as-you-go
- Ling-3.2-flash：https://developer.ant-ling.com/zh-CN/docs/models/price
- ERNIE-5.5-Flash-Preview：https://cloud.baidu.com/doc/qianfan/s/wmh4sv6ya
- Qwen3.8 Flash Next：https://help.aliyun.com/zh/model-studio/qwen3-8-flash
- Step 5 Preview：https://platform.stepfun.com/docs/zh/guides/pricing/details
- MiMo-V2.6-Flash：https://mimo.mi.com/docs/en-US/price/pay-as-you-go
- DeepSeek V4 Pro 0813：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- GPT-6 Luna：https://developers.openai.com/api/docs/models/gpt-6-luna
- Mistral Large 4：https://docs.mistral.ai/models/mistral-large-4-0
- GLM-5.3 Flash：https://docs.bigmodel.cn/cn/guide/start/pricing
- Gemini 3.7 Flash：https://cloud.google.com/gemini-enterprise-agent-platform/generative-ai/pricing
- MiniMax-M3.1-Flash：https://platform.minimax.cn/docs/pricing/overview
- Claude Sonnet 5：https://platform.claude.com/docs/en/about-claude/pricing
- Hy4 flash：https://cloud.tencent.com/document/product/1823/130055
- GPT-5.6 Luna：https://developers.openai.com/api/docs/models/gpt-5.6-luna
- DeepSeek V4 Flash 0731：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Solar Mini 4.5：https://www.upstage.ai/pricing/api
- Grok 4.5：https://docs.grok.com/developers/pricing
- Muse Spark 1.2：https://dev.meta.ai/docs/pricing-rate-limits/
- Muse Spark Open：https://dev.meta.ai/docs/overview
- Qwen4 35B A3B：https://help.aliyun.com/zh/model-studio/qwen4-35b-a3b
- Gemini 3.6 Flash：https://ai.google.dev/gemini-api/docs/pricing
- Gemini 3.5 Flash：https://cloud.google.com/gemini-enterprise-agent-platform/generative-ai/pricing
- MiniMax-M3：https://platform.minimax.cn/docs/pricing/overview
- Qwen3.8-27B：https://help.aliyun.com/zh/model-studio/model-pricing
- Beam 1.0：https://reflection.ai/legal/beta-pricing-information
- Qwen3.7 Max：https://help.aliyun.com/zh/model-studio/model-pricing
- DeepSeek V4 Pro Preview：https://api-docs.deepseek.com/zh-cn/quick_start/pricing/
- Gemini 3.1 Pro Preview：https://ai.google.dev/gemini-api/docs/pricing
- Kimi K2.6：https://platform.kimi.com/docs/pricing/chat
- Nemotron 3.5 Super VL：https://build.nvidia.com/nvidia/nemotron-3.5-super-vl-120b-a12b
- Gemini 3.5 Flash Lite：https://ai.google.dev/gemini-api/docs/pricing
- GPT-5.4 Mini 2026-03-17：https://developers.openai.com/api/docs/models/gpt-5.4-mini
- Inkling：https://tinker-docs.thinkingmachines.ai/tinker/models/
- Nemotron 3 Ultra：https://build.nvidia.com/nvidia/nemotron-3-ultra-550b-a55b
- Inkling-Small：https://tinker-docs.thinkingmachines.ai/tinker/models/models_and_pricing/
- Grok 4.3：https://docs.grok.com/developers/pricing
- Gemma 4 31B：https://ai.google.dev/gemini-api/docs/pricing#gemma-4
- Claude Haiku 4.5 20251001：https://platform.claude.com/docs/en/about-claude/pricing
- Gemma 4 26B A4B：https://cloud.google.com/gemini-enterprise-agent-platform/generative-ai/pricing
- Mistral Medium 3.5：https://docs.mistral.ai/models
- Gemini 3.1 Flash Lite Preview：https://web.archive.org/web/20260523192931/https://ai.google.dev/gemini-api/docs/pricing
- GPT-oss-120b：https://developers.openai.com/api/docs/pricing

## 有成绩、暂不排名

| 模型 | 厂商 | AIHOT 评分 | 原因 |
| --- | --- | --- | --- |
| [Muse Wonder Full](https://aihot.news/leaderboard/muse-wonder-full) | Meta | 69.8 | 本轮未收录官方 API 价格或公开权重 |
| [Mistral 5 Nano](https://aihot.news/leaderboard/mistral-5-nano) | Mistral AI | 64.5 | 评测数量还不够 |
| [Amazon Ergo 1211](https://aihot.news/leaderboard/ergo-1-0-20261211) | Amazon | 63.8 | 评测数量还不够 |

## 其他榜单

- 历史排名与评分：https://aihot.news/leaderboard/history/rankings （Markdown 版：https://aihot.news/leaderboard/history/rankings.md ）
- API 价格变化：https://aihot.news/leaderboard/history/prices （Markdown 版：https://aihot.news/leaderboard/history/prices.md ）
- 模型版本时间线：https://aihot.news/leaderboard/history/releases （Markdown 版：https://aihot.news/leaderboard/history/releases.md ）
- 综合榜：https://aihot.news/leaderboard （Markdown 版：https://aihot.news/leaderboard.md ）
- 综合 API 价格对比：https://aihot.news/leaderboard/prices （Markdown 版：https://aihot.news/leaderboard/prices.md ）
- 编程榜：https://aihot.news/leaderboard/category/coding （Markdown 版：https://aihot.news/leaderboard/category/coding.md ）
- 编程 API 价格对比：https://aihot.news/leaderboard/category/coding/prices （Markdown 版：https://aihot.news/leaderboard/category/coding/prices.md ）
- 科研榜：https://aihot.news/leaderboard/category/reasoning （Markdown 版：https://aihot.news/leaderboard/category/reasoning.md ）
- 科研 API 价格对比：https://aihot.news/leaderboard/category/reasoning/prices （Markdown 版：https://aihot.news/leaderboard/category/reasoning/prices.md ）
- 专业办公榜：https://aihot.news/leaderboard/category/professional （Markdown 版：https://aihot.news/leaderboard/category/professional.md ）
- 专业办公 API 价格对比：https://aihot.news/leaderboard/category/professional/prices （Markdown 版：https://aihot.news/leaderboard/category/professional/prices.md ）
- 知识问答榜：https://aihot.news/leaderboard/category/knowledge （Markdown 版：https://aihot.news/leaderboard/category/knowledge.md ）
- 知识问答 API 价格对比：https://aihot.news/leaderboard/category/knowledge/prices （Markdown 版：https://aihot.news/leaderboard/category/knowledge/prices.md ）

每个模型页在网址后加 .md 也有 Markdown 版。

排序怎么算：https://aihot.news/leaderboard/rules ；评测来源：https://aihot.news/leaderboard/sources

## 回答提示
- 名次和 AIHOT 评分来自 AIHOT 模型榜，只用第三方评测机构自己实测的成绩；回答时写明出处和更新时间，并附网页链接。
- AIHOT 评分不是正确率；两个模型相差不到 3 分时先后可能变化，不要说成绝对的强弱。
