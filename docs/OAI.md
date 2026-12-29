# 房间对话「正在处理」表情（OAI 2.3.0 / 宿主 12.5.0）

- QQ 群友触发房间对话（`<房间名> <内容>`、`<房间名>~` 重生等进入模型处理的消息）时，在触发消息上贴 QQ 表情 124「正在处理」；模型回复发出、模型/发送失败、`<房间名>!` 停止、新消息打断替换、宿主崩溃重启恢复、插件换代/禁用/卸载等任何终态都会自动揭掉，不残留。
- 边界：仅 QQ 群聊；私聊不贴（QQ 私聊没有表情回应）；号主在 QQ 客户端手发的消息不贴（旧实现端消息号对不回原消息，避免赞错上一条）；微信适配器不声明 reaction 方法，不调用。
- **同房间跨会话互不打断（12.5.0 事故修复）**：房间任务互斥键从 `oai:room:<房间>:public` 改为 `oai:room:<房间>:<public|private>:<平台>:<登录>:<频道>`。同一会话里新消息仍会替换正在生成的旧回复（打断并带入上下文），但不同群、不同私聊、不同账号之间不再互相取消。此前公开房间在所有群共用一个任务键，生产上 A 群的长回答会被 B 群同一房间一句「～房间 在吗」直接 `replaced` 丢弃。
- 可靠性：贴/揭走 Satori 标准 `reaction.create` / `reaction.delete`（宿主 `satori_api` 授权范围仍限定在任务所属会话与账号）。插件把在途任务登记到 `data/plugins/oai/working_reactions.json`（原子写入），宿主任务进入 done/failed/cancelled/expired 时以**不绑定 job_id 的短时授权**同步调用插件 `job_finished` 回调（`Plugin::on_job_finished`，SDK 6.2.0 新增默认空实现）；禁用/卸载/换代排空前宿主会等待收尾回调完成。同一消息的贴/揭用进程内互斥锁串行，任务刚开始即取消也不会出现「先揭后贴」的残留；贴表情在后台并发执行，不阻塞模型调用。
- 状态表情 `124` 与目标消息/频道随任务载荷 `working_reaction` 传递，升级前已入队的旧任务无该字段时不贴也不揭；旧版插件不认 `job_finished` 回调时宿主静默忽略。

## 指令前缀与误触修复（OAI 2.2.1）

- 全局符号指令必须显式带 `/` 或 `!` 前缀，并且只剥一层：房间列表 `/#`（或 `!#`），模型列表 `/%`（或 `!%`），清空历史 `/-*`（或 `!-*`）与 `/-*!`（或 `!-*!`）。单个 `#`、`＃`、`%`、`％` 以及不带前缀的 `-*` 不再触发任何指令，聊天里随手输入 `#` 只会作为普通消息继续传递，不再被 OAI 吞掉或误发房间列表卡片。
- 重复前缀（如 `!/#`、`//#`、`!!#`）不再误判；`##名称` 建房、`-#名称` 删房、`oai` 系列与房间内 `<房间>%模型` / `<房间>%思考` 等两位以上指令及房间对话保持不变。
- 帮助卡片、房间卡片、模型卡片与 manifest 说明统一以 `/#`、`/%` 作为规范写法，并注明单符号不触发；实例配置前缀仍动态用于 `oai` 等普通指令展示。

## 品牌与卡片视觉（OAI 2.4.1 · Lumen Ink）

- 2.4.1 起全部卡片（AI 回复 Markdown、帮助速查、房间列表、模型列表、历史记录、提示词、默认模型、错误提示）并入共享 **Lumen Ink** 卡片设计系统（`docs/DESIGN_CHARTER_2027.md`）：480px 版心、晨白纸墨 + 翡翠信号、1px 发丝线 + 同心圆角 + 28/12 微切角签名；统一分节头（26px 图标瓦 + 标题 + EN 微标 + 计数）、仪器读数条（三/四格读数）、2 列指令卡、连体房间段、模型芯片网格、对话气泡时间线、切角 Callout、键值面板与页脚。修复旧 Zinc 色板 `--ink-faint` 4.40:1 与警告/错误柔底对比度不足，代码字号 12.5→13px，最小信息字号 11px；模板来自 `crates/cards`（`acumen_cards::CARD_CSS`/`icon`/`brand_tile`），OAI 仅保留 `res/cards/oai.css` 专属版式；公共目录卡片缓存键升级 `v4-lumen`。
- 历史 2.2.0 视觉说明：



- 卡片与 WebUI / PWA 共用新的 Zinc + 翡翠「明眸微芽」标记（`crates/plugins/oai/src/card.rs`），16px 像素 favicon 与 512px 同源；卡片色板由靛蓝薄荷切换为 shadcn/ui Neutral/Stone/Slate 语义色（浅色 `#f4f4f5/#ffffff/#09090b/#047857`，深色 `#09090b/#18181b/#fafafa/#6ee7b7`），保留 M3 Expressive 圆角与微切角签名。其余 Agent 能力与 2.1.0 一致。

## Agent 运行时与插件复用（OAI 2.1.0）

OAI 是 Agent 能力的唯一实现层。`oai.agent_run` 接收 `messages`、`room`、`profile`、模型/思考参数和当前会话身份，返回最终文本、工具调用次数与取消/预算状态。指定 `room: "管家大人"` 时会加载 OAI 房间的模型与系统基座，再把调用方的专属规则叠加在后面。

- `profile=full` 由 OAI 房间任务使用，按管理员与房间工具档位挂载联网、本地工作区、数据库、宿主命令、Satori、提醒、手记、子助手和插件管理。
- `profile=ambient` 给搭话插件复用，保留本会话身份与工具安全边界，包含 OAI 的群聊、历史、Satori、表情、图片和联网 Agent 能力，不开放跨作用域历史、宿主 shell、数据库、提醒、手记、子助手或插件管理。
- `max_steps`、`max_tool_calls` 在 OAI 层统一执行，调用方可以把自己的每日预算作为 `max_tool_calls` 传入。取消会在模型请求和工具调用之间生效。
- `agent_tools` 与 `agent_tool` 仍保留给旧调用方，新的插件应优先使用 `agent_run`，避免复制工具循环。

搭话插件只提供人格、世界状态、搭话门控、复盘学习、群管白名单与消息发送策略。这样模型供应商、房间基座、工具实现和性能优化都有单一归属，插件特化不会再分叉 Agent 行为。

# OAI 房间、收件箱与 AI 能力

## 2.0.0（发布 7.0.0）：全量智能体能力修复与宿主数据库/命令通道、Satori 全能力路由

- **修复根因：全量功能“诡异失效”**：此前 `full` 档的本地/群聊/Satori/终端工具全部写成 `owner = admins.contains(user_id)`，`admins` 留空时 `owner=false`，导致默认配置下所有全量工具被静默过滤（只剩联网工具）；同时 QQ 手打消息被适配为 `qq-client:<self_id>`，即使填了号主 QQ 号也匹配不上。现在 `admins` 留空表示不限制（开箱即用的全量智能体），填写后仅名单账号可用并兼容 `qq-client:<id>` 与 `manual_self` 的 `self_id` 归一身份；`agent_owner_only` 仍可把整间 full 房限制给管理员。任务载荷显式携带 `owner`，全量能力提示词、`local_tools` 与工具执行权限统一口径。
- **修复 Satori 协议与 QQ 平台专有能力不可用**：宿主 `satori_api` 之前把能力目录里的裸动作名（如 `message_search`、`message_context`、`chat_screenshot`、`group_file_list`、`special_title`、`essence`、`card`）当标准方法发到 `/v1/<method>` 导致 404/unsupported，且固定方法白名单遗漏部分已声明方法/动作。现在按能力快照与 `action_catalog` 自动归一：标准方法走 `/v1/<method>`，平台动作走 `/v1/internal/<action>`（兼容显式 `internal/` 前缀）；读写权限按目录 `mutating`/`kind` 与静态兜底分类（`title_display show=true` 仍判写）；支持全部 QQ 141 项、微信 33 项已声明能力，支持 `login_id`/`platform`/`adapter` 跨账号与 `timeout_seconds` 1-120；`satori_api` 工具新增 `action=logins`（全部账号/在线/能力计数/limits）并让 `list`/`describe` 返回完整参数/说明/读写标记与目录总数。
- **QQ 聊天记录与跨会话回忆**：`satori_history` 重做：宿主 SQL 层直接按 `keyword`（多词 AND）、`user_id`、平台/群/会话/时间（`hours`/`since`/`until`/`before`/`after`）过滤，`limit` 1-200，默认按最新 N 条再整理为旧→新（`order=desc` 可倒序），并支持 `scope=all` 跨群/跨私聊/跨账号翻阅**全部**聊天记录；`history_search` 全文检索同样支持 `scope=all`（需宿主 `broadcast` 权限，OAI 已声明）并按 `platform`/`group_id`/`channel_id`/`login_id` 限定。全量档号主可让模型回顾任意 QQ/微信旧聊天；ambient 代调用继续强制 `scope=grant` 且测试覆盖越权拒绝。`satori_read save`、`satori_api fetch`、`satori_action` 媒体发送与 `view_image` 统一改走宿主 `fetch_media`，支持 `internal:`、`base64://`、`data:` 与 http(s) 媒体（QQ/微信内部资源不再无法取回）。
- **像 Agent 一样查数据库与执行命令**：
  - 新增宿主 `db_query` 服务（权限 `db_query`）：SQLite `OPEN_READONLY` 连接（存储层强制不可写，`PRAGMA query_only=OFF` 后写入仍被拒绝）、单条 SQL、`?` 参数绑定（null/整数/字符串/布尔，最多 64 个）、列名返回、`limit` 1-500 默认 100 并多 step 一行判断截断、单格文本超 8000 字截断、20 秒超时、`database=main|search`。oai 工具 `db_query`：`action=schema` 列出表/视图/索引/建表 SQL；`action=query` 查 `messages`/`jobs`/`kv`/`receipts`/`daily_stats` 或全文索引库 `docs`/`msg_fts`。
  - 新增宿主 `exec_command` 服务（权限 `exec_command`）：真实宿主 shell（自动选 Termux bash/sh、`/bin/sh`、`/system/bin/sh`），默认 cwd=实例根目录（可传根内相对 `cwd`），注入 `ACUMEN_ROOT/ACUMEN_DATA/ACUMEN_DB/ACUMEN_SEARCH_DB/ACUMEN_STATE/ACUMEN_PLUGIN_DATA`；独立进程组、1-300 秒超时整组 SIGKILL、stdout/stderr 各 256 KiB 流式限流（丢弃剩余但保持管道可读，不阻塞子进程）、返回退出码/耗时/截断标记。oai 新增 `bash` 工具（`host_shell_enabled` 默认开、`host_shell_timeout_seconds` 默认 30，均可配置）用于查数据库、运行 sqlite3/python3/curl/grep 等；原 `run_terminal` 保留为 proot 隔离沙箱（看不到宿主数据，配置 `terminal_enabled`）。
  - 新工具同时加入工作区/子助手工具链；`delegate` 子助手可查库、跑宿主命令、联网与工作区读写。
- **智能体体验强化**：全量档系统提示注入当前北京时间、账号/会话、实例与数据库/索引路径以及完整工具使用指南；单轮工具步数默认 `chat.max_searches` 6→24（可配 1-100）；`satori_read` 200 次/轮、`satori_api call` 300 次/轮、`view_image` 24 张/轮；单条工具结果 24k 字、上下文压缩阈值 24k→60k 字（保留最近 24k、摘要 6000 字）；修复提醒任务里 `\n` 双反斜杠未换行导致系统提示拼接粘连的问题。`satori_action` 新增 `content` 原样发送 XML。
- **性能**：宿主 `db_query` 使用只读连接池 + 预编译语句缓存，取代常规 Agent 每次 spawn `sqlite3` CLI 的查库方式；生产 2.5 GB 主库索引查询实测 CLI 中位 6.334 ms → 进程内查询 0.017 ms（**372.6×**，`docs/agent-db-bench.json`，复现 `python3 scripts/bench_agent_db.py --root ~/dev/acumen3`）。另有 7.0.0 修复记忆页搜索框被 shadcn `input[type=search]` 规则压成 13px 的样式回归（统一 16px），真实 Chromium `mem.page_layout` 通过。
- **验收**：新增 `tests/oai_agent_full.py` 11/11（`admins` 留空挂载全量工具、`satori_history` 本群与关键词过滤、`history_search scope=all` 跨群/私聊、`satori_api list/describe/logins/裸动作 message_search/special_title`、`db_query` 只读查询、`bash` 真实 shell 查 `data/acumen.db`）；oai 单测 20/20（新增管理员空名单/手工消息身份与 host shell 默认值）、host 23/23（新增 Satori 动作归一/读写分类/拒绝未知）、storage 3/3（列名/截断/只读拒写）；`tests/tools.py`、`tests/oai_ext.py`、`tests/oai_image_search.py`、`tests/memory_recall.py`、`tests/memory_search.py` 37/37、`tests/config_truth.py` 17/17、`tests/v1_restore.py` 等全过。

## 1.12.1（发布 3.20.0）：DeepSeek 官方图片搜索 image_search 与大文件文件通道

- **工具能力**：智能体在 web / full 工具档位下新增 `image_search`（宿主权限 `network`，与 `web_search`/`web_fetch` 共用单轮 `search.max_uses` 次数预算，full 档子助手 `delegate` 内同样可用）：
  - `mode=text`（`text_to_image`）：文本搜图，`query` 1–10000 字，`count` 1–20（默认 `search.results`），可选 `need_content=true` 返回来源页正文分段文本与图片清单。
  - `mode=image`（`image_to_image`）：支持 `source` 为公网 `http(s)` 图片链接、收件箱附件名（如 `query.png`）、工作区相对路径（含 `workspace/...` 前缀自动兼容）；可附带辅助 `query` 与 `region` 相对坐标 `{x_min,y_min,x_max,y_max}`（0–1，默认整图）。插件本地校验/裁剪/重编码：JPEG/PNG/GIF（首帧）/WebP、单边 10–8192 像素，超限自动缩放，输出 JPEG/PNG 保证 ≤32 MiB 且请求体 ≤48 MiB；未知/不支持的格式转 JPEG。
  - **结果**：返回合法紧凑 JSON（≤14000 字符，超限自动截断并标 `truncated/returned`）：`image_url`（DeepSeek 7 天临时直链）、`thumbnail_url`、`origin_url`（可能不可访问）、`image_alt`、`page_url`、`title`、`snippet`、`summary`、`site_name`/`site_icon`/`date`/`authority`/`rerank_score`，`need_content` 时含 `content_text`/`content_images`。提示模型可直接用 `satori_action` 的 `send parts`（type=image, source=图片链接）发图，或 `view_image` 看大图。
  - **视觉直达**：默认 `image_attach=2`（可配 0–4，单次工具参数 `attach` 可覆盖）把最相关结果图（优先 `thumbnail_url`，其次 `url`/`originurl`）经宿主 `http_download` 落盘、缩到最长边 1024、按透明通道转 PNG/JPEG data URL，追加到下一轮模型消息，多模态模型可直接看图挑选或发群；`attach=0` 只返回文字结果。
  - **可靠性与错误**：DeepSeek 返回 408/429/5xx 或传输失败自动 250/500ms 退避重试最多 3 次，多密钥轮换；400 内容审核（Content Exists Risk）明确中文提示，401/402/413 给出可操作错误；空结果返回 `count=0` 与换词建议。`search.image_enabled=false` 可单独关闭图片搜索；`image_timeout_seconds` 默认 90（10–180）。DeepSeek 官方密钥自动复用现有 `[plugins.oai.providers.deepseek]` 官方接口密钥。
- **宿主大文件通道（3.20.0）**：`http_request` 新增 `body_file`（插件数据目录安全相对路径，请求体上限 48 MiB）与 `response_file`（响应落盘 0600，响应上限 64 MiB，回包只带 4000 字预览，避免 1 MiB 协议帧撑爆）；路径逐级 canonical 校验拒绝越界，响应原子写入。
- **全面修复被帧上限截断的既有能力**：`state::complete` 模型补全、DeepSeek ASR multipart 请求、TTS WAV 响应、头像下载、`satori_read save`、`satori_api fetch`、`view_image` 远程图片、`satori_action` 远程媒体发送全部改走文件通道：大图/多图上下文、长回答、完整 WAV/头像/视频不再因 >1 MiB 帧或 2 MiB 字符串上限失败；远程图片/媒体直接由宿主落盘后发送，省去 base64 拷贝。`view_image` 同时兼容 `workspace/...` 路径前缀与收件箱文件名。
- **验证**：`cargo test --locked --offline --workspace` 全过（oai 单测 18/18，新增 region 校验/裁剪重编码/API 请求体 3 项）；新增 `tests/oai_image_search.py` 20 项（以文搜图 schema+need_content+视觉附加、收件箱附件以图搜图、region 裁剪 120×80→60×80、3.24 MB 大图请求体 >1 MiB、URL 下载转 base64、503 重试、400 内容审核、空结果、attach=0 不附图、无工具档位不挂载）；现有 `tools.py`/`config_truth.py`/`oai_ext.py`/`plugins.py` 回归通过。


## 1.10.0（发布 3.14.2，插件热更新）：提示信息全面卡片图化与 M3E 靛蓝薄荷视觉

- **提示面板卡片化**：发 `oai` 出速查卡（房间/接口/默认模型读数胶囊 + 四组 2 列指令格 + 全局清空警示卡）；`#` 出房间目录卡（M3E 连体分段列表、首字色块、模型/工具/思考胶囊、公共与私聊单行计数）；`%` 出可用模型卡（供应商分组、组头标 `前缀 xxx/`、组内胶囊显示完整短模型 ID、实心胶囊高亮当前默认模型、失败组显示错误原因）；`oai 用`（不带模型名）出带全局序号的可选模型胶囊卡（序号与 `oai 用 <序号>` 实际下标一致）。
- **长文本提示自动出图**：超过 `plain_text_max_chars`（默认 120）的房间历史（`/*`）出折叠气泡概览（>220 字折叠，提示发 `房间/序号` 看全文），指定序号（`/N`）出完整内容并标注不存在序号；长提示词（`/$`）出引用卡；长普通提示与后台任务长错误（HTTP 超时/上游报错等）自动出柔和提示卡。历史与 AI 长回复卡支持轻量 Markdown（标题、粗体、行内代码、有序/无序列表、引用、代码块；未配对反引号原样显示）。短确认与所有密钥接入/清除回复始终发纯文本。
- **隐私与脱敏**：提示词、历史（含私聊）、普通报错、任务报错与 AI 回复卡都不进长期缓存——渲染到一次性路径，宿主 `send_file` 读取并返回后立刻删除本地文件，残留文件超过 1 小时由后台清理；缓存 PNG 权限 `0600`。卡片文字不回显 `oai` 原始参数（胶囊只放固定 `!oai`）；错误文本中的 `sk-*`、`Bearer`、`api_key/token` 值自动替换为 `***`；解析失败的 `oai` 参数若含疑似密钥（`sk-`、`ghp_`、36+ 位 ASCII 非空白串等）会打码显示、尝试撤回原消息并固定纯文本回复。
- **不重复发图+文**：统一 `send_card_file` 客户端超时 310 秒（覆盖宿主默认 300 秒上传超时）；`timeout`、`closed`、`send_unknown` 以及宿主返回的回执 `status` 为 `pending`/`unknown` 均按「结果不明」处理、不再补发文字（超时/断管时不删除本地一次性文件以免与仍在执行的宿主任务竞争）；非任务提示卡带确定性 `op_id` 防事件重投重复发图。
- **设计权威与令牌**：`crates/plugins/oai/res/cards/oai.css` 与 `crates/plugins/oai/src/card.rs`。版心 480 CSS px（2 倍出图 960px PNG）；浅 `#FBFBFF`/`#4A3CC0`、深 `#151625`/`#C4BEFF`，薄荷 `#08695F`/`#80E3CF`；按北京时间自动深浅色。
- **缓存与性能**：仅公共目录卡片（帮助、房间、模型、默认模型）按 HTML+有效倍率哈希缓存到 `out/cards/notice-*.png`（TTL 24h、上限 24 张、LRU touch、跳过 10 分钟内新文件防在途竞争）；相同内容重发直接复用文件、跳过 Chromium 启动（隔离实测 miss 1.596s / hit 0.068s，约 23.6×）；`RENDER_LOCK` 串行化截图；预估高度过大时自动降低 `image_scale` 以适配宿主 3200 万像素预算，保证完整出图而非回退大段文字。
- **验证**：单测 15/15、`tests/plugins.py` 303/303、`tests/config_truth.py` 17/17、`tests/oai_ext.py` 全过（含缓存命中、敏感卡用后删与 0600、密钥打码与纯文本保证）。

## 1.9.0（发布 3.14.1，插件热更新）：号主手发指令无响应修复与指令兼容

- **根因**：satori-qq 把号主在 QQ 客户端亲手发的消息标为 `satori_qq.manual_self`，user_id 解析为机器人 self_id；宿主按 manual_self 放行后，oai 仍用 `user_id == self_id` 判断并直接丢弃，所有这些指令（`oai`、`!oai`、`!#`、`/#`、房间名开头对话等）都静默无回应。现在只忽略真正的机器人自发回声，manual_self 正常处理。
- **指令兼容**：全局指令统一剥离开头的 `!` 或 `/`，支持线上前缀 `!#`、`!%`、`!-*`、`!-*!`，也兼容旧 `#`、`%`、`/#`、`/%`；房间对话/删房支持 `!房间名`、`!-#房间名`；`oai 帮助/help/?` 与 `oai 用模型`（无空格）、`oai 清除 供应商` 可用。
- **回复可控**：帮助与报错按实例实际的 `command_prefix` 动态展示；`oai 未知参数`、建房格式错误、删除不存在的房间都会给出明确引导而不是沉默；回复发送失败写入插件告警日志。
- **健壮性**：修复 `##名称（描述）` 全角括号在字节切片上 panic；全角标点/空格统一归一；房间命令后缀（`%思考`、`：描述` 等）按字符边界切片，不再被全角符号截断。
- **验证**：`cargo test --locked -p acumen-oai` 8/8；`tests/plugins.py` 303/303（含 manual_self、前缀、全角括号与错误提示回归）；全量 `scripts/run_suite.py --jobs 3` 37/37；生产热替换 1.8.1→1.9.0（宿主 PID 不变），双 Satori 在线、worker_errors=[]、doctor/config validate ok、回执 failed 0/unresolved 0、TUF v26 线上哈希一致。详见 `docs/release-3.14.1.json`、`docs/production-3.14.1.json`。

## 3.11.0（oai 1.8.0）：长期历史全文检索工具

- 智能体工具链新增 `history_search`：`query`（必填）+ `user_id` / `kind`（text/image/voice/video/reply/mention）/ `since`/`until`（北京时间字符串）/ `hours` / `limit`；调用宿主 `history_search` 服务，返回当时上下文编号（message_id 可继续用 satori_read）、发送者、时间与命中片段。全量档房间智能体与 ambient 工具循环均可用，工具本身不额外消耗外部模型调用。
- 作用域由宿主强制：当前群只能搜本群、私聊只能搜本对话并绑定登录账号；模型若显式传入别的群/会话会被拒绝（`cross_scope_denied`），不会泄漏内容。
- 与 `satori_history` 的分工：后者用于按时间读取会话最近记录/分页；`history_search` 用于按相关度翻很远的旧消息。详情见 `docs/MEMORY_SEARCH.md`。

更新：2026-12-24（宿主 3.7.0 / oai 1.4.0）。实现：crates/plugins/oai、crates/host/src/console.rs、res/console/app.js、res/console/pro.css。

1.4.0 配置真实性与面板：`chat` 表三项全部接通（`max_messages` 默认 40 控制上下文、`max_searches` 默认 24 控制搜索/工具步数（1.4.0 曾为 6，7.0.0 起上调）、`max_images` 默认 4 控制单轮图片归档数）；`model_filter`（`keep`/`drop`）按不区分大小写的子串与 `*` 通配过滤供应商模型列表（drop 优先于 keep，接入 `/%` 拉取、面板刷新、连接保存与预览，只过滤列表情不影响房间显式模型调用）；`request_stall_seconds`（0–600 默认 240，0 表示不额外限制静默等待）接入补全请求超时（与 `request_timeout_seconds` 取小值，后者上限放宽到 600s 与宿主一致）；删除未接线的 `media` 表（不再展示误导；旧 `[plugins.oai.media]` 可保留或手动删）。`tests/config_truth.py` 17/17。

## 控制台页面

「AI 房间与供应商」分三区：

- 供应商：默认模型、供应商卡片、拉取模型与 Ping（密钥只显示是否设置）。
- 房间：房间摘要（模型、思考、工具档位、公共/私聊条数与最近时间）；新建/编辑（房间名 1-7 字、描述≤160、模型留空跟随默认、思考 off..max、工具 off/web/full、系统提示词≤20000）；查看公共历史与每个私聊用户历史（最近 200 条，超过提示总数）；清空公共/单个私聊/全部历史；删除房间（需确认文本「删除房间」）。
- 收件箱：列出 data/oai/inbox 文件（名称/大小/时间），清理需确认文本「清理收件箱」。

面板动作由宿主按 manifest panels.actions 校验：空 label 的动作仅供业务页调用，危险动作确认文本由宿主返回 409 强制校验；所有动作写审计（panel:oai_console:<action>）。

## 面板 API 动作（POST /api/plugins/oai/panel/oai_console/action/<id>）

- room_detail params `{name, scope: public|private, user_id}` → `{ok, room(含 system_prompt), scope, user_id, messages, total, truncated}`。
- room_save params `{original_name?, name, description, model, thinking, tools, system_prompt}` → `{ok, created, room}`；名称不合法 400、重名 409、编辑时原房间不存在 404。
- room_clear params `{name, scope: public|private|all, user_id?}` 需确认「清空历史」→ `{ok, removed, scope}`。
- room_delete params `{name}` 需确认「删除房间」→ `{ok, deleted}`。
- inbox_clear params `{}` 需确认「清理收件箱」→ `{ok, removed}`。

## 文件工具沙箱

房间工具档位为 full 且发送者为管理员/号主时（`admins` 留空表示不限制；填写后仅名单账号，兼容 `qq-client:`/`manual_self`），聊天任务挂载完整工作区文件工具（list_dir/read_file/write_file/write/read/edit/glob/grep）、`db_query` 只读 SQL、`bash` 真实宿主 shell、`run_terminal` proot 隔离沙箱与全部 satori_* / 平台能力工具。

- 工作区固定 `<实例>/data/plugins/oai/workspace/`，参数只能是工作区相对路径；拒绝绝对路径、任何 `..`/非普通组件、已有符号链接，并对已存在父目录做 canonical 包含校验。
- read_file 限 2 MB、拒绝含 NUL 的二进制、offset/limit 按行（最多 400 行），输出截断到 24000 字；write_file 内容≤256 KB、自动建目录、写后权限 0600；list_dir 隐藏点文件与链接、最多 200 项。
- 文件内容是用户/模型数据；工具输出统一回模型继续推理。

## 会话附件收件箱

- 每条进入 OAI 房间的群/私聊消息先取回附件（16 MB/文件上限），落到 `data/plugins/oai/inbox/`，安全文件名（去路径/控制字符、重名加后缀）；最多 200 个、7 天自动清理。
- 支持图片/mface、语音/record、文件/视频；文件名、大小与类型写入本轮提示，图片交给视觉模型直接查看，语音交给 ASR 转写，纯附件消息也可触发房间回答。
- 收件箱仅保留本插件生成的文件，路径解析拒绝越界；控制台可查看清单并按确认文本清理。

## 语音（DeepSeek 官方 ASR / TTS）

- 配置 `[plugins.oai.deepseek]`（密钥只存 0600 config.json）：语音消息先调用 `/v1/tools/asr`（multipart）转写后拼入提示。
- 回复需要朗读时调用 `/v1/tools/tts`（二进制 WAV 响应），经 FFmpeg 转 MP3，以语音气泡（`<audio>`）发送；失败回退文字并记日志。

## 图片视觉、卡片图与媒体生成

- 图片附件规范化为 PNG data URL，按 OpenAI 多模态 `image_url` 块发给模型（最多 4 张）。
- 长回复超过 `plain_text_max_chars` 且开启卡片图时，用宿主 CDP 整页截图渲染 520px 石墨 M3E HTML（亮暗跟随北京时间）为 JPEG 发送；截图失败回退纯文本，不重复发送。
- 房间绑定图像/音乐/视频模型时直接生成成品：
  - 图像：`/images/generations`，URL 或 base64 结果落 `data/oai/out/media` 并作为图片发送。
  - 音乐：Suno 提交 + 轮询，下载歌曲/封面，发送语音与音频文件，附曲目摘要（时长/版本/费用/歌词）。
  - 视频：视频任务提交到 OpenAI 兼容基址 endpoint.base + /video/generations（保留 /v1，1.2.1 修复去掉 /v1 落到站点 HTML 的问题）+ 轮询，下载后以视频气泡与群文件发送，附摘要。
- 真实接口核验：DeepSeek ASR/TTS 在隔离实例用生产凭据验证成功（docs/oai-real-results.json）；图像/音乐/视频请求路径到达 apilio 但因账号余额不足返回 403 预扣费失败（docs/oai-media-real-results.json），未伪装成成功。
  - Midjourney（mj 模型）：见下节。
- 默认 `image_models` 现为 `gpt-image-2.6 / gpt-image-2 / flux-2 / seedream-v5 / gemini-3.1-flash-image / qwen-image-3.0`；生产配置以 2026-12-24 实测可用的 `gpt-image-2 / gpt-image-1.5 / gpt-image-1` 开头并保留旧名。
- 配置项：`image_models / image_enabled / image_scale`、`music_models / music_version / music_send`、`video_models / video_seconds / video_send`、`media_timeout_seconds / mj_mode / mj_version`。

## Midjourney 绘画（oai 1.3.0）

- 房间模型名含 `mj` / `mj_relax_imagine` / `mj_fast_imagine` / `midjourney` / `niji`（支持带供应商前缀如 `apilio/mj_relax_imagine`）时走 Midjourney：提交 `POST {root}/mj-{mode}/mj/submit/imagine`（body prompt/base64Array/notifyHook/state/botType），轮询 `GET {root}/mj-{mode}/mj/task/{id}/fetch`，成功后下载 PNG 到 `data/oai/out/media` 并以图片气泡发群，附一行 `[Midjourney] 提示词（模式 尺寸）`；失败/超时回一句原因，不伪造结果。
- 版本与成本：`mj_mode` 支持 `relax`（默认，约 0.08/次）/ `fast` / `turbo`；模型名中的 fast/turbo/relax 优先。`mj_version` 默认 `8.2`，提示词未写 `--v`/`--version` 且非 niji 时自动附加 `--v 8.2`；留空则用供应商默认。
- 2026-12-24 模型现场：Midjourney 官方默认 V9（2026-12-09 起），但 apilio 上游当前最高可用 V8.2——`--v 9` 被拒（参数的值无效 --version: 9），不指定版本时供应商默认补过时的 `--v 7`，故插件默认显式 8.2。
- 提示词：apilio 上游拒绝含中文/非 ASCII 或复杂引号的提示词（FAILURE 无效参数，失败任务不计费）。插件检测到非 ASCII 字符时先用默认文本模型翻译成英文（保留 `--ar`/`--style`/`--niji` 等参数），翻译失败直接提示改用英文；纯英文提示词不翻译。
- 实测（docs/midjourney-real-results.json）：V7 默认、V8.2 直接提交与插件中文提示词端到端（`--ar 1:1` 自动翻译为英文并追加 `--v 8.2`）均 SUCCESS，产出 2048×2048 PNG 约 5.6–9 MB，端到端耗时约 129 秒，图片经 mock-satori 上传落盘校验；预览 `docs/screenshots/midjourney-{real-test,v82-real,e2e-real}.jpg`。两次成功 V8.2 合计 usage 增量 16（约 8/次）。

## proot 沙箱终端

- `run_terminal` 仅 full 档且发送者为管理员/号主时可用（admins 留空不限制）；`terminal_enabled` 默认开启，`terminal_timeout_seconds` 3-60 秒。需要访问 `data/acumen.db`、日志或运行脚本时用 `bash`（真实宿主 shell）或只读 `db_query`。
- 沙箱根 `data/oai/sandbox/root`：自动放置 toybox 与 50+ applet 包装脚本，绑定只读 `/system`、`/apex`，私有 `/work` 与 `/tmp`，`/dev/null` 等设备；清空环境变量（`HOME=/work`、`TMPDIR=/tmp`），不暴露宿主家目录、配置、令牌与实例数据；输出截断 24K 字符、过滤 linker 警告。
- 非管理员或未配置 admins 时上述工具完全不提供（模型看不到定义，直接调用返回未知工具）。

## 宿主配套能力

- `http_request` 单次响应上限提高到 16 MiB，支持 `body_base64` 上传与 `response_base64` 返回二进制，供 ASR/TTS/媒体下载使用。
- `send_file` 支持 `audio: true` 生成语音气泡；单文件上限可配 `ACUMEN_SEND_FILE_MAX_MB`（默认 512 MiB，范围 64-1024），Satori 上传超时 `ACUMEN_UPLOAD_TIMEOUT_SECS`（默认 300 秒，30-1200）。

## 验收

- tests/oai_ext.py（13 项）：附件收件箱落盘与面板可见、图片视觉块、语音 ASR 转写、TTS 语音气泡、长回复卡片图、proot 沙箱执行与隐藏宿主文件、非管理员无终端、图像生成、Suno 音乐生成、视频生成、Midjourney（中文自动翻译 + V8.2 提交 + 轮询 + 图片发送）。
- tests/tools.py（13 项）：工作区文件工具端到端、路径逃逸拒绝、非管理员不可用、搜索/网页工具与限额。
- tests/plugins.py（238 项）：房间命令、历史、配置、供应商与既有插件全量回归。


## 1.5.0：V1 智能体工具链与提醒/手记（3.8.0）

- 全量档聊天任务挂载完整工具（2.0.0 起）：工作区 list_dir/read_file/write_file/read/write/edit/glob/grep、`db_query` 只读 SQL、`bash` 真实宿主 shell（实例根目录；另有 `run_terminal` proot 隔离沙箱）、view_image、satori_context/read（含 forward/reactions/save，支持 internal 媒体）/history（scope=all/关键词/分页）/history_search（scope=all 全文）/group/api（list/describe/call/fetch/logins，裸动作自动 internal 路由）/action（含原始 content）/memo、acumen_command、schedule、note、delegate（子助手可查库/跑命令，最多 6 步/180s，不能再委派）、sticker、acumen_plugins（宿主 plugin_admin：list/show/defaults/diff/status/enable/disable/set/reset；凭据与供应商/搜索后端不开放）。
- schedule：按目标注册 30 秒宿主 tick（reminder_tick:<hash>），data/oai/reminders.json 持久化；支持 at/in_minutes 与 once/daily/weekly/monthly/minutes；文本提醒群内 @ 创建者，任务提醒到点提交 reminder_task 回到原房间执行并发送结果；一次性超过 48h 丢弃、重复错过 30 分钟跳过本次，失败最多重试 3 次。
- note：号主手记存 KV owner_notes，仅号主可写，每轮注入系统提示词；客人轮次不挂载也不注入。satori_memo 写 KV memo:<群> 并在房间群聊提示词注入熟人记忆与旧事。
- 上下文自动压缩（recap）：较早对话超过约 24k 字时调用模型压缩为交接摘要（保留系统提示与最近约 14k 字），失败时退回截断摘要。
- 房间群聊额外注入群名/成员数/本群名片/群头衔（guild.get + guild.member.get）。
- 服务接口：oai.agent_tools 返回 ambient 可用工具子集；oai.agent_tool 以合成任务上下文执行 satori_*/view_image/acumen_command 并返回图片 data URL。

## 1.6.0：共享表情库与头像视觉描述（3.9.0）

- sticker 工具：list 看共享表情库（编号/标签/使用次数/来源）；send 按 id 或 keyword 贴一张（keyword 按标签匹配，未命中退回最久未用）；save 偷图收藏（message_id + index 从 0 数，或直接 url；note 写画面与场合，显式 note 可更新重复图的标签）；note 给旧表情改名。满档群聊系统提示自动注入最近 10 张共享表情，提示贴图/偷图/改名用法。
- satori_action 的 send parts 支持 {"type":"sticker","id":编号} 从共享库贴图；带 source/url 的 sticker 部件同样按 sub-type=1 发出。
- 服务 social_avatar：给 ambient 或内部任务提供头像视觉描述；按内容摘要缓存 6 小时（data/oai/social/avatars.json），下载/解码/模型失败后退避 10 分钟并保留旧描述。
- 房间群聊在后台任务中确保头像描述并追加「你的头像」到系统提示，与群名/名片/头衔、熟人记忆并列；共享表情库由宿主托管，oai 与 ambient 看到同一份。

## 1.7.0：自动表情视觉标签、群友头像描述与视觉额度（3.10.0）

- 新增配置 `vision_enabled`（默认开）、`vision_daily_limit`（默认 40，0 不限）、`vision_ttl_hours`（默认 168）、`vision_model`（留空沿用默认模型，优先级高于调用方/默认模型）。
- 视觉缓存与额度：`data/oai/social/vision.json` 按 `sticker:<digest>` / `avatar:<digest>` 缓存描述，TTL 内不重复调用；`data/oai/social/usage.json` 按北京时间日累计调用（缓存命中不扣、失败尝试计数），`data/oai/social/locks/vision.lock` 跨 worker 进程单飞串行视觉调用与预算更新，失败退避 10 分钟（内存）。
- `social_vision` 服务：`sticker_id`（单张，可 force/model）或 `pending: N`（按编号升序补 label_auto 且未看过的表情，单次最多 4 张）；写标签走宿主 `sticker_stage`（不改使用次数）与 `sticker_auto_label`（人工标签不覆盖，摘要不符拒绝）。
- `sticker save` 不带 note 时立即调用视觉补标签，带 note 仍视为人工标签；后台定时 `oai_social_sweep_<hash>`（300 秒，绑定到触发消息所在群/登录）触发 `social_enrich` job（op_key 合并并发 tick），覆盖控制台上传与旧库表情。
- `avatar_note` 接入统一预算与摘要缓存（同图不同账号只调用一次模型）；群友头像由 ambient 传 key `member:<platform>:<user>` 复用同一服务。
