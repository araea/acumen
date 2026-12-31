# 知微 Acumen 12.23.0

## OAI 2.11.0 · 全量 Harness / Qwen Image 3.5 引用图片链路重构
- 根因修复：全量 Harness 调用 `image_generate` 时模型常把 `qwen/qwen-image-3.5` 写成裸
  `qwen-image-3.5`，旧 `resolve_endpoint` 只按 `供应商/模型` 切分而落入空顶层密钥，秒级报
  「模型接口还没配」，随后模型把工具失败复述到群里。现在端点解析按已配置供应商模型清单与
  模型家族（deepseek/qwen）推断归属、回退旧式顶层凭据并规范模型名大小写；`image_generate`
  接受任意 `qwen-image-3.5` 写法，其它模型名自动回退默认并说明。
- 参考图管线 `acumen-image-ref/v1`（新 `image_refs.rs`）：引用图片、当前消息图片、@ 群友头像与
  显式参考图统一本地拉取（`internal:`/`data:`/`base64://`/路径/URL，公网 URL 先 `http_download`
  再回退 `fetch_media`）、内容哈希去重、EXIF 方向、极端长宽比补白（≤10:1）、缩放 ≤2048、真实
  透明 PNG 保留、文本 PNG 无损、照片自适应 JPEG（质量按体积比估算，1~2 次编码落预算）、
  30 MiB 总 data URL 预算与 48 MiB body_file 通道余量、进程内 LRU 缓存与 `spawn_blocking`。
- 引用兜底：`message.get` 失败时回退宿主历史库读取引用 segments/文本；显式参考图不可读自动
  回退自动参考图，部分失败自动补齐；消息附件读取失败写入 `[附件读取失败]` 告知模型；
  `Captured::describe` 输出 `图1/图2` 参考图顺序（兼容原附件行格式）。
- 多图与幂等：`image_generate` 支持 `prompts`（≤4 条，有界并发 3 并行）与 `n`（1~6 变体），
  总输出 ≤12 张按序发送；修复 Ambient/服务调用 `job_id=agent-service` 与同任务多次出图共用
  `job:<id>:img:0` 导致宿主幂等层静默丢图的问题（服务运行独立 job id + 分支标签 + 调用序号，
  宿主重试仍稳定幂等）。
- 容错与护栏：408/425/429/5xx 与限流/内部错误重试（400/401/403/413/审核不重试）并映射中文诊断；
  输出下载与 `send_file` 幂等重试、`send_unknown` 语义、部分失败不拖累其余图片；工具参数 JSON
  容错修复（代码围栏/尾随逗号/截断）、工具名别名归一；最终回复 `sanitize_final_reply` 阻止
  `工具执行失败`、`[Qwen Image]`、`Qwen 参数错误` 等过程/报错外泄，图片已发出但总结失败时回退
  「图片已经发出来啦。」；图像房间提示词只带房间人格，不再混入群资料等运行时系统块。
- 实测对比（release-fast）：参考图三方案中自适应 C 在 950×1920 JPEG 走透传 2.22ms（旧方案
  32.55ms）；2048×2048 噪声 PNG 旧方案输出 12.59MB 超官方 10MiB 被拒，C 压到 5.83MB 合法；
  缓存命中 0.78~1.90ms（95x~177x）。`prompts` 2 条并行 `max_inflight=2`、端到端 1.06s。
- 验证：`cargo test -p acumen-oai` 79 passed、`-p acumen-ambient` 7 passed；重写并扩展
  `scripts/verify_qwen_image.py` 离屏端到端（严格官方约束假 DashScope、裸模型名回归、引用图片+
  头像本地归一化、显式回退、历史兜底、并行多图、重试、护栏、Ambient 连续出图、10MiB 边界、
  零非法请求/零过程外泄），`verify_oai_agent.py`、`verify_oai_search.py` 回归通过；结果见
  `docs/qwen-image-results.json`。

## Ambient 1.9.6
- 图像生成提示词更新：参考图按 图1/图2 顺序指代、支持 `prompts` 并行多张、调用后只简短说明
  结果不复述工具过程；配合 OAI 2.11.0 修复多次出图幂等键冲突。

## 发布与验证
- host 12.23.0 / oai 2.11.0 / ambient 1.9.6。
- 验证：`cargo test --locked --offline -p acumen-oai -p acumen-ambient`；
  `python3 scripts/verify_qwen_image.py`、`verify_oai_agent.py`、`verify_oai_search.py`。
