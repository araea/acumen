# 知微 12.1.0：统计插件 2.1.0 对照 V1 全功能恢复与超越

12.1.0 将 stats 升至 **2.1.0**、wordcloud 升至 **1.1.0**，逐项对照 V1 stats 能力全部恢复并增强，无逻辑降级；验收以 `tests/stats_v2.py` 17 项、`tests/stats_history.py` 33 项、`tests/v1_restore.py` 65 项、`tests/plugins.py` 306 项与 `cargo test --workspace` 为准。

## stats 2.1.0 对照

| V1 能力 | 2.1.0 实现 | 验收 |
| --- | --- | --- |
| 严格锚定自然语言句式与全部别名、全角数字 | `parse.rs`：范围（本群/跨群/所有群/我的/本群我的/跨群我的）+ 周期（今日/昨日/本周/上周/近N天/本月/上月/今年/去年/总）+ 指标 + 排行榜/榜单/排行/榜/走势/趋势，支持中文全角数字；新增「被禁言/被禁言次数/被禁言时长/被禁言单次最长」别名 | 单测 `parse::tests::parses_v1_full_metric_matrix`、`mine_period_alignment_and_prev`；`stats_v2` 全部自然语言请求 |
| 范围与周期全覆盖、与上一期对齐环比 | 周期解析返回 `since/before/prev_since/prev_before/prev_label` 与对齐桶；「我的」报告把上一期与全群对比线对齐到相同自然日/小时 | 单测 + `stats_v2.mine_trend_card` / `mine_period` + 生产 3.15M 数据副本 |
| 发言/字数/文本/表情/图片/语音/视频/消息类型指标 | 宿主事实聚合 12 字段（count/chars/text/image/voice/video/anim/face/reply）；类型走势 6 类；插件报告与卡片覆盖全部指标 | `stats_history`、`stats_v2.chars` / `stats_v2.types` |
| 艾特他人/被艾特与回复他人/被回复（含按日走势） | `message_mentions` + 新增 `stats_mentions_daily` 日物化（触发器 O(1)、按 message_id:from:to 去重）；回复排除自回复，事实层 `reply_cnt` 与 `stats_reply_agg` 双表一致 | storage 单测去重；`stats_v2.mention`、`interaction_trend`；`stats_history` |
| 禁言 8 类口径（被禁言人/管理员 × 次数/实际时长/单次最长/标称时长）与两本账 | 宿主 `bans_tally` 8 类过滤、提前解除/进行中/未归因/标称说明；插件文本与卡片展示；禁言走势与跨群禁言给出引导拒绝 | `stats_v2.ban_admin` / `ban_member_duration` / `ban_trend_refusal`；`v1_restore` |
| 本群我的一行位次、人数、占比与跨群参与榜 | 宿主 `mine` 支持任意指标，返回 rank/people/share/total/active_days/peak/prev/type_series/guilds；修复此前按 user 过滤导致永远第 1/100% 的缺陷；「我的…排行榜」逐群统计参与与占比 | `stats_v2.mine_rank_card`、`mine_guild_rank`、`all_groups_guild_rank`、`mine_trend_card` |
| 所有群/跨群分群排行与分群多线走势 | 宿主 `guilds` 与 `guild_trend`（支持日/月/小时桶）；插件 `all_groups_trend_lines`、分群总览与多线图；拒绝所有群互动/类型/非发言走势并给出替代句式 | `stats_v2.all_groups_trend_reply`、`v2.all_groups_trend_reply` 拒绝引导 |
| 24 小时活跃、日/月趋势、近 N 天任意窗口 | `stats_hour_agg` + 当前小时实时、边界小时原始表裁剪；月桶自动 >120 天切换；`make_buckets` 细粒度 | `stats_history.by_hour`；`stats_v2` 小时对齐 |
| 定时日报与早安/午间/当日/上周/上月回顾、多目标随机间隔、冷群过滤 | `due_pushes` 支持 daily/weekly/monthly/morning/noon/recap 与 bucket kind；`push_min_messages`、`push_group_gap_*`；`push_text_enabled` 恢复 V1 先文字小结再发卡 | `stats_history` 定时与去重用例；`tests/plugins.py` |
| 词云与多图推送、出图失败回退文本 | `wordcloud.tokens.extract`（jieba + 停用词）优先，失败内置二元词频；push 组合排行榜/走势/类型/词云；`push_text_only` 纯文本或 `!chart_enabled`；出图失败回退完整文本 | `stats_v2.rank_card_image`、`mine_trend_card_image`、`chat_charts_toggle` |
| 真实昵称/头像、卡片视觉升级 | `stats_user_profiles` / `stats_group_profiles` 最新非空资料；`avatar.rs` 下载缩放缓存为 data URI；Lumen/暖纸/雾蓝三主题五列头像横条（奖牌、同色相四色、★本人、网格、手柄）、类型构成条+六卡、双轴折线（峰值避让/图例）、椭圆碰撞词云 | 设计对比 `docs/design-stats-2.1.0-compare.json`、截图 `docs/screenshots/stats-2.1.0/`；`stats_v2` 头像缓存文件断言 |
| 人数上限与命令兼容 | 排行上限 100（V1 50）；保留 `!统计`/`!排行` 语法、近N天文案、要闻与纯文本输出 | `tests/stats_history.py` 33/33、`tests/plugins.py` 306/306 |

## 宿主/控制台配套修复（12.1.0）

- **物化层**：`stats_mentions_daily` 日物化表 + 触发器、`stats_agg_v3` 幂等单事务重建、启动后台回填（未就绪时单次扫描原始表回退，不阻塞事件）、`Db.revision` 精确缓存失效、覆盖索引与无 GROUP BY 直读。
- **微信头像（satori-wx）**：登录生命周期事件合并更新 profile、保留非空字段、`headimg`/`headimgurl`、READY 后 `login.get` 补查；`/api/avatar` URL 感知缓存与上游失败回退。生产 `wechat` 连接头像恢复，`/api/avatar` 返回 JPEG。
- **WebUI 头像**：`Avatar` 组件有图不再叠加文字，失败才回退首字；头像 URL 变化哈希版本刷新；生产真实 Chromium 校验 2/2 图片加载、0 文字叠加，微信头像已加载。

---

# 知微 3.19.0：欢迎 / 潜水 2.0 对照 V1 功能验收

3.19.0 将 welcome 升级到 **2.0.0**、lurker 升级到 **2.0.1**（2.0 重构 + 2.0.1 补齐重启中断续跑），逐项对照 V1（git `17d8ec0^` 的 `welcome.rs` / `lurker.rs`）以下能力全部保留，并在性能、Web 控制台配置、持久化与可解释性上增强。自动验收以 `tests/v1_restore.py` 65 项（`docs/v1-restore-results.json`）、`tests/plugins.py` 303 项、`tests/features.py` 61 项与 `cargo test --workspace` 为准。

## welcome 2.0.0 对照

| V1 能力 | 2.0.0 实现 | 验收 |
| --- | --- | --- |
| 入群欢迎多说法随机、真 @、配图、头像、表情、自定义占位符、随机片段、自动撤回 | `join.text` 模板列表 + `Template` 非递归解析 `{name}/{at}/{group}/{avatar}/{image}/{face:ID}/{自定义}` 与 `{甲\|乙}`；`join.images` 图库；`recall_seconds` 定时撤回（验证未通过者的欢迎延后到验证结果后撤回） | 单测 `template.rs` 3 项 + 集成 |
| 退群送别与被移出送别（操作人） | `leave.text` / `leave.kicked_text`（`{operator}`）分开，支持撤回 | 集成 |
| 验证 any / answer / code / math | `verify.mode` 四模式，答案大小写/空格归一；倒计时从验证说明实际发出起算 | 集成 + 夹具实测 math |
| 验证倒计时提醒、合并提醒、次数上限、答错回复 | `remind_seconds` 多次提醒按剩余时间/任务/答案合并；`attempts`、`wrong_text`、`chances` 占位符 | 集成 |
| 超时处理 kick / mute / none(record)，机器人无权限检查，重试/复核前再核身份 | `verify.action = record/kick/mute`、`mute_seconds`、`kick_permanent`；待验证持久化到 kv，重启续计时；每次处罚前查询机器人角色与成员角色，不满足则跳过 | 集成；夹具 math + 两次答错留档实测通过 |
| 验证期间撤回未通过者消息 | `recall_unverified` + 通过/超时后的 `recall_seconds` | 代码路径 + 集成 |
| 验证留档有界、分页、清除二次确认、复核移出（观察期+发言证据）两次确认 | `欢迎 记录 [页]`、`清除`、`复核移出/踢`；2 分钟计划 + `确认清除/确认移出`；按页快照固定记录版本；`record_days/limit/page_size/review_hours`；提供 `welcome_records` 服务供潜水标注 | 集成 `welcome.record_listed/review_plan/review_kick` |
| 入群申请关键词自动同意、失败拒绝/留人工 | `approve.keywords`、`reject`、`reject_message`，`request.group` 事件处理；`欢迎 申请/通过/拒绝/放行` 与申请列表 | 集成 `welcome.approve_match/reject_mismatch` |
| 群管理指令：欢迎预览/记录/清除/复核移出/放行，Web 面板 | `欢迎 预览/记录/清除/复核移出/申请/通过/拒绝/放行` + `welcome_console` 面板（preview/records/clear_records） | 集成 `welcome.verify_question` 等；控制台配置/面板实测 |
| 按群单独设置与自定义占位符 | `welcome.groups[group]` 覆盖加入/退群/验证/审批/自定义；`custom` 全局+按群覆盖 | 单测 `config.rs` 6 项 + 夹具群覆盖实测 |
| 旧平铺配置兼容 | `config.rs` 在新字段仍为默认时回退旧平铺键（welcome_text/farewell_text/verify_* /approve_* /phrases），生产升级配置校验通过 | 单测 `legacy_flat...` |

## lurker 2.0.1 对照

| V1 能力 | 2.0.1 实现 | 验收 |
| --- | --- | --- |
| 潜水口径：天数、最少消息数、新人保护、有头衔/等级保护、豁免、管理员/群主权限 | `core::judge` + `rule_for`（按群覆盖 days/min_messages/newcomer_days）；`protect_titled`、`protect_level`、`exempt`、`managers=staff/admin`、`admins` | `core.rs` 7 项单测 + 集成 |
| 可信活动证据（最近发言、观察窗口、验证标记联动） | `activity_query` 日桶 + `slots`，读取 Satori 成员 `last_sent_at` 与本地消息活动；不可靠/未读全量标「待观察」不编号；读取欢迎留档标记 | 夹具实测 + 集成 |
| 名单分页文字 + 带序号/分节/头像长图，可关图/头像，行数可调 | `list.rows_per_image/image/avatars`；720px 暗色长图、按静默时长分节、头像 7 天缓存、截图失败自动退回文字 | 长图 `.work/lurker-card.jpg` 与发布截图；集成 `lurk.bg_scan` |
| 两步计划+确认、序号/区间/全部/排除、冒泡复查 | `潜水 踢 1-20 25` → 2 分钟 `潜水 确认`；确认时复查最后发言 | 集成 `lurk.bg_plan` |
| 移出节奏（间隔/批次休息/单次上限）与失败跳过、永久拒绝 | `pace.{interval_seconds,burst,rest_seconds,max_per_run}`、`permanent`；`kick_one` 逐人上报 | 集成 |
| 长批后台移出（>8 人）与暂停/继续/取消/进度/停、重启中断后续跑 | `submit_job("kick_run")` 后台任务，`KickRun` 持久化 index/removed/skipped/running/interrupted；`暂停/继续/取消/进度/停`；插件启动 `recover_interrupted` 标中断，定时 tick 在群里提示「发 潜水 继续/停」，`继续` 从断点重新提交 job | 集成 `lurk.bg_started/pause_reply/paused_stops/resume_reply/finishes_after_resume/all_kicked`；2.0.1 补中断恢复 |
| 提醒：mention / digest / private 及组合、宽限天数、批间隔、到期自动移出（escalate）、提醒簿 | `warn.{mode,grace_days,batch,pause_seconds,text,digest_text,private_text,escalate}`；提醒簿持久化，`escalate_due` 到期移出 | 集成 + 单测 |
| 自动清理：指定群、北京时间周/时间窗、先提醒、人数/比例上限、公告、每日去重 | `auto.{enabled,groups,weekdays,time,warn,max_kicks,max_ratio,announce,announce_text}`；`auto_run` 写历史与结果 | 集成 |
| 豁免、按群天数覆盖、历史、帮助 | `潜水 豁免/取消豁免/豁免`、`潜水 天数`、`潜水 历史`、`潜水 帮助`；30 条历史；Web 面板 scan/plan/warn/auto/run/规则/历史 | 集成 + 面板实测 |
| 旧配置兼容 | `Config` serde 默认与 `groups` 覆盖保留旧键；生产升级 `config_seeded=[]` 未覆盖用户配置，配置校验通过 | 生产校验 |

## 仍保留的已知边界

- 历史导入消息只回填字数与图片计数，无历史艾特/回复目标/禁言留档；新消息按 V1 口径记录。
- 禁言榜来自机器人在线期间收到的 `notice.group_ban`，历史禁言不可补。
- 群头衔真实写入依赖实现端 `internal/special_title/title_display`；非群主机器人会明确拒绝。
- 头像描述等更依赖视觉模型/平台的能力仍按既有 OAI/ambient 增强项提供，不属于 V1 降级。
- 后台移出中断续跑依赖插件重启后 `KickRun` 持久化状态；若任务队列本身被人工清空，可按「进度」查看并从断点继续，或「停」结束保留剩余成员。


---

# V1 功能降级补齐（3.8.0）

2026-12-24 对照 V1（git 17d8ec0^）与 3.7.1 补齐以下降级项，验收证据见 docs/v1-restore-results.json（tests/v1_restore.py 65 项）与最终 docs/test-suite-results.json。

## 宿主
- satori_api（读/写分类白名单、群/频道范围、跨账号需 broadcast）、command_proxy（合成消息走完整流水线、跳过调用方防自触发、按 event_id 收集出站回执）、plugin_admin（列表/配置脱敏/启停/改项/默认）。
- stats_query：字数、文本消息、表情、消息类型、艾特/被艾特、回复/被回复、按日多指标与类型走势、禁言榜（被禁言人/管理员；实际/标称/最长/次数/提前解除/进行中）；新表 message_mentions、member_bans 与 messages 派生列（历史后台回填）。
- 事件：notice.group_ban 入库；guild-member-request→request.group；matcher 到期派发 matcher.expired。
- 权限：command_proxy、plugin_admin（写入 manifest 校验白名单）。

## 插件
- oai 1.5.0：全量工具链（本地文件/沙箱/看图/satori_*/acumen_command/schedule/note/delegate/acumen_plugins）、提醒持久化与 tick、手记注入、上下文压缩、群聊熟人记忆与身份注入。
- ambient 1.3.0：多模态判定与发言图片、说话样本/防复读/见闻/身份、引用概率、工具与动作预算、答疑/新人、自适应/突发/抬价/每日预算。
- stats 1.2.0：自然语言多指标排行榜与走势、禁言榜。
- welcome 1.2.0：入群申请自动/人工审批、验证多次机会与超时动作、留档分页/清除/复核批量移出确认。
- group_title 1.1.0：真实群头衔写入/清除与显示开关。
- lurker 1.1.0：分节序号头像长图、长批后台移出与暂停/继续/取消/续跑。
- keyword_guard 1.1.0：本群/全局规则本、编号或词定位改动作时长/模式/全含/停用启用/删除恢复/试跑、归一化匹配。

## 已知边界
- 历史（导入的 hist:/legacy: 消息）仅回填字数与图片计数，无历史艾特/回复目标/禁言留档（旧库相应表未导入）；新消息全部按 V1 口径记录。
- 禁言榜来自机器人在线期间收到的 notice.group_ban 通知；历史禁言不可补。
- 群头衔真实写入依赖实现端 internal/special_title / title_display（satori-qq 支持）；非群主机器人会明确拒绝。
- 头像描述（用视觉模型给头像生成一句话）与 V1 偷表情/合并转发截图等更依赖模型/平台的能力仍保留为后续增强项；当前群身份注入覆盖群名、名片、头衔。
