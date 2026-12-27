## 1.8.0：复用 OAI Agent 房间运行时

搭话仍是独立插件，负责「什么时候说、以什么人格说、说完如何落盘」，模型与工具循环改由 OAI 的 `agent_run` 服务统一执行。每次发言默认复用 OAI 的「管家大人」房间基座，再叠加 persona/self/rules/voice、世界模拟、群身份、回忆与群管策略。

- `profile=ambient` 保持当前会话作用域，允许群聊查询、Satori 动作、共享表情、图片查看与联网工具。
- 跨群/跨私聊全局历史、OAI full 房间的宿主 shell、工作区和数据库工具不向搭话 Agent 暴露。
- `tool_action_budget` 仍由 ambient 按北京时间每日持久化，剩余额度作为 `max_tool_calls` 交给 OAI，模型被取消或最终没有开口时已执行的工具调用也会正确计入。
- OAI 不可用时保持原有失败静默策略，不影响搭话插件自身的门控、记忆与状态面板。

# 群聊搭话（ambient 1.6.0）

## 3.11.0（ambient 1.6.0）：长期回忆检索

- 新增配置：`recall_enabled`（默认开）、`recall_max`（默认 3，0–8）、`recall_older_minutes`（默认 60，0–4320）。每次发言前用触发消息/最近用户消息去宿主全文索引做 `mode=any` 检索，只取早于 `now - recall_older_minutes` 且早于当前上下文窗口的消息，并跳过机器人自己的话；命中才在系统提示加入「更早以前的群聊回忆（可能只是巧合）」段落，最多 `recall_max` 条，带时间、发送者与片段。
- 本地查询通常几毫秒，不调用外部模型、不增加费用；索引没建好或没命中时静默跳过，不影响搭话。作用域由宿主绑定当前群/私聊，别的群和私聊内容不会出现。
- 工具循环新增 `history_search`（由 oai 1.8.0 提供），ambient 可在需要时自己翻历史；面板与配置中心都能查看/调整新键。验收：`tests/memory_recall.py` 7 项（自动注入、无泄漏、工具返回本群结果、显式跨群被拒）。

1.2.0 清理：52 个从未被代码读取的配置键全部从 manifest 删除，保留 35 个真实生效键；按 8 个中文业务分节组织并补齐 enum 中文标签、单位、占位符、联动 `depends` 与专属控件提示；`world` / `peak` / `learning` 默认值与代码默认完全一致，描述只写代码真实读取的子键。

让人格以群友身份长期待在配置的群里：滚动窗口 + 判定打分（gate_model）后偶尔搭话；被 @、叫 preferred_name/aliases 或发搭话指令直接回应。人格文件 persona/self/rules/voice 在 data/plugins/ambient，首次启动写入模板；控制台「角色与记录」可编辑。

## 世界与心情

life.rs：按北京时间高峰时段（peak）切换姿态（swap 换便宜模型 / sleep 打盹 / pause 沉默）与停用策略；确定性的每日天气、精力/心情随小时变化并落盘 world.json；有心情时说话更短或更轻松。生产 ACUMEN2_AMBIENT_NOW 可固定时间做测试。

## 复盘与学习（1.1.0）

- 复盘：每条群消息累计 fresh，达到 reflect_min_fresh 且距上次超过 reflect_interval_minutes 时提交宿主后台任务 reflect，用便宜模型整理最近 60 条为 [事]/[梗]/[我]/[人] 四类短笔记；替换/合并到 ChatState.threads/lore/claims/notes，并注入后续发言的「群里的近况与记忆」。失败 8 分钟后可重试；成功清零 fresh。控制台面板展示。
- 风格学习：learning.enabled 时统计非指令消息 learn_fresh，达到 min_messages 且群最后发言已静默 idle_seconds（定时 tick 或即时检查）后提交 learn 后台任务，归纳 [风格]/[口癖]/[接法] 画像（最多 6/10/6 条）存入 learn_profile 并注入提示词；采集 40 条历史样本，失败退避 10 分钟。默认 learning.enabled=false（生产沿用旧配置值）。

## 定时扫群

scan_enabled=true 时，每条群消息维护/刷新该群的 schedule.tick（ambient_tick_<群>，间隔 clamp(scan_interval_seconds,5,60) 秒；未开扫群但开学习时 15 秒）。tick 到期且 scan_interval_seconds 已过，提交后台 scan 任务重看最近窗口；仍受冷却、每小时上限与高峰沉默限制，判定过门槛后走与普通搭话相同的发言/标记流程。默认关闭。

## 表情库

sticker_max>0 时，群消息中的第一张 http(s) 图片由后台 sticker 任务通过宿主 http_download 下载（≤3 MB），嗅探 PNG/JPEG/GIF/WebP 魔数后保存到 data/plugins/ambient/stickers/<hash>.<ext>，hint 取消息文本前 24 字；LRU 淘汰到 sticker_max。提示词列出最近 12 个 hint，回复中的 `[贴图]` 或 `[贴图:关键词]` 会按关键词匹配 hint/文件名，否则选最久未用，经 send_file(image=true) 发送并记录 last_used。面板可列出并删除（面板动作 sticker_delete，需确认）。

## 群管动作

仅当 management_auto=true 且群号在 management_groups 白名单（"*" 表示全部）时，发言提示词追加群管说明与带消息号的最近记录。模型在回复最后单独一行输出 JSON：`{"action":"recall","message_id":"..."}`、`{"action":"mute","user_id":"...","minutes":10}`、`{"action":"kick","user_id":"..."}`；动作只接受 management_actions 中的项，目标必须在最近 30 分钟内的群友消息里，management_excluded 命中则拒绝，每日 management_daily 封顶且同日同动作同目标不重复执行；经宿主 recall_message / group_action 执行并写审计，回复正文不含 JSON 行。

## 验收

- tests/ambient.py：16 项（高峰换模型、世界落盘、复盘保存/注入、学习画像保存/注入、表情收藏/贴图发送、撤回/禁言动作、扫群 tick 与后台回复、面板数据）。
- ambient 单测 7 项（含 agent 解析/标记剥离、life 世界与高峰）。


## 1.3.0：V1 判定/发言增强恢复（3.8.0）

- 多模态：images_enabled/image_limit 把最近消息图片下载、解码转 PNG 并缩到最长边 1024 后随判定与发言请求附上（image_url data URL）；失败不影响文字判定。
- 说话增强：voice_samples 注入最近群友说话样本；自动记录自己最近若干句用于防复读；每 20 条消息沉淀一条「见闻」（observations_limit）；identity_enabled 缓存群名/本群名片/群头衔并注入；quote_probability 按概率引用最近一条群友消息。
- 工具：调用 OAI 的 `agent_run`，使用 `satori_context/read/history/group/api/action/memo`、共享表情、`view_image`、联网搜索与 `acumen_command`，最多 `tool_steps` 轮；写动作/指令代办按 `tool_action_budget` 每日限额，读数不扣；工具附上的图片回填给模型继续看。关闭 `tools_enabled` 时仍复用房间人格，只把本轮工具额度设为 0。
- 答疑与新人：assist_questions 对疑问句放宽门槛并加提示；assist_newcomers 结合 group_increase 事件在新人入群窗口内跳过判定主动招呼。
- 节奏：adaptive_enabled/adaptive_relax 连续差一点过线后放宽；burst_ahead 在突发多条消息时延迟判定；cooldown_escalation 最近 15 分钟说过话则抬高门槛；daily_budget 超出后抬价 15 分，budget_breakthrough 允许特别高分仍说一句。

## 1.4.0：共享表情库与头像描述（3.9.0）

- 表情收藏改走宿主共享表情库（data/social/stickers/，与 oai/控制台共用）：后台 sticker 任务下载 ≤5 MB 后通过 sticker_import 收藏（标签取消息文本前 24 字），去重、裁剪、缩略图由宿主统一处理；旧的 data/plugins/ambient/stickers 由后台 migrate_stickers 任务迁入并清理，不阻塞 on_init。
- 发言提示改为按话题排序的 12 张候选（#编号 标签；贴题度 + 未用过加分 - 8 分钟内用过减分）；回复中的 [贴图:#编号]、[贴图:关键词] 或 [贴图] 经 sticker_export 取出并带 sub-type=1 发出，使用次数与时间由共享库记录。sticker_max 仍控制本插件收藏时的库存上限与 0 关闭。
- 身份刷新时取机器人头像地址，调用 oai social_avatar（服务/模型缓存）得到「你的头像：…」并注入本群信息；头像/描述/检查时间随群状态落盘。控制台「角色与记录」改为共享表情墙（搜索/上传/详情改标签/删除，应用内确认），最近搭话记录同时展示群名、群内身份与头像描述。

## 1.5.0：群友头像、表情自动视觉标签与预算护栏（3.10.0）

- 表情自动标签：`sticker` 后台任务收藏（含去重命中）后，若条目 `label_auto` 为真则调用 oai `social_vision`，让视觉模型补 24 字内标签；缓存/额度/人工锁定由 oai 统一处理，失败只记 info 不影响收藏。旧本地表情迁移完成后也触发一次 `pending` 补标签。
- 群友头像：新配置 `members_enabled`（默认开）、`member_limit`（默认 4，0 不注入）、`member_refresh_hours`（默认 12h）。群友发言时立即在后台任务 `member_avatar` 读取 `member_get` 头像/名片并调用 oai `social_avatar`（key `member:<platform>:<user>`），之后定时 tick 复核最近 30 分钟活跃用户（每次最多 2 人）；结果存入 ChatState.members，发言提示新增「## 群友头像」段，面板记录页返回 members 列表。失败/额度不足时保留旧描述并在 1 小时后重试。
- 图片成本：`image_data_url` 增加按 URL 的内存缓存（1 小时、最多 24 条），`recent_image_parts` 只附最近 10 分钟内的图片，减少重复下载转码与过期图片送入模型。
- 工具预算：修复未开口/被取消/模型报错时 tool_actions 计数不落盘的漏洞——真正调用过工具后就立即持久化当日额度；额度用尽后该轮后续请求关闭 tools 让模型直接收尾，仍允许特别高分突破每日发言预算的逻辑不变。
- 定时任务登记条件加入 members_enabled；旧 `sticker_max=0` 关闭收藏/贴图的语义不变。
