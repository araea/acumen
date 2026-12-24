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
