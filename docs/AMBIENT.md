# 群聊搭话（ambient 1.2.0）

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
