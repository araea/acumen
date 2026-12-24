# 共享群聊记忆：表情库与头像视觉描述（3.9.0）

3.9.0 把「群里见过的图和脸」做成宿主托管的共享资产：oai 房间、ambient 与 Web 控制台共用同一份表情库；oai 负责用视觉模型看一眼机器人头像并缓存描述，ambient 与 oai 在群聊里都能知道「自己的头像长什么样」。旧版 ambient 本地表情会在启动后由后台任务迁入共享库。

## 宿主共享表情库

- 存储：data/social/stickers/index.json（编号、标签、来源、群/发言人、次数、尺寸）、data/social/stickers/<sha16>.<ext>（原图，GIF 动图原样保留）、data/social/stickers/thumbs/<file>.png（320 像素透明底 PNG 缩略图）。
- 校验与去重：单张 ≤5 MB、≤4096 像素，只收 PNG / JPEG / GIF / WebP；按原始字节 SHA-256 去重。命中重复图时自动收藏只补全空/泛化标签；带明确 note 的偷图（replace_label）允许改名。超出上限（默认 120，硬上限 400）按使用次数、最后使用时间与收藏时间淘汰最没人用的，并删除文件与缩略图。
- 缩略图保留透明通道（PNG），避免透明表情包转 JPEG 变黑底。
- 插件服务（权限沿用 send_file）：sticker_list、sticker_import（相对插件数据目录的临时文件）、sticker_export（复制到插件数据目录 social-cache/ 并记一次使用，返回 path/name/mime/label）、sticker_update、sticker_delete。
- 贴图样式：send_file 新增 sticker: true（仍配合 image: true），输出 <img ... sub-type="1"/>；satori-qq 按收藏/自定义表情渲染。

## OAI 1.6.0

- 新工具 sticker：list（编号/标签/次数/来源）、send（id 或 keyword，按标签匹配/最近最少使用）、save（message_id + index 从 0 数或 url，note 写一句画面与场合）、note（改名）。满档群聊系统提示注入共享表情库最近 10 张，供直接挑图。
- satori_action 的 send parts 支持 {"type":"sticker","id":编号}，按共享库取出并贴图；带 source/url 的 sticker 部件也按表情子类型发送。
- 服务 social_avatar：输入头像地址、缓存键（platform:self_id）与模型，返回一句话描述；按内容摘要缓存 6 小时（data/oai/social/avatars.json），视觉请求失败后退避 10 分钟并保留旧描述，不把错误变成每轮重试。
- 房间群聊在后台任务里取一次头像描述并追加到系统提示「你的头像」；上次成功描述与群名片/头衔、熟人记忆并列。

## Ambient 1.4.0

- 群里第一张 http(s) 图片仍由后台 sticker 任务下载（≤5 MB）后导入宿主共享库，标签取消息文本前 24 字；本地旧表情由 on_init 提交 migrate_stickers 后台任务迁移，不阻塞初始化，成功后清理本地文件。
- 发言提示按当下话题给 12 张候选（贴题度 + 未用过加分 - 8 分钟内刚用过减分），格式 #编号 标签；回复中的 [贴图:#编号]、[贴图:关键词] 或 [贴图] 经共享库取出（记录使用次数与时间）并带 sub-type=1 发出。sticker_max 控制本插件收藏时的保留上限与 0 关闭。
- 身份信息刷新时（10 分钟内缓存）取群名、名片、头衔与机器人头像地址；调用 oai social_avatar（6 小时缓存）后把「你的头像：…」注入本群信息。服务不可用时沿用旧描述。
- 控制台「角色与记录」升级为共享表情墙：透明底缩略图网格、搜索（>6 张出现）、添加图片（批量）、详情弹层预览/改标签/删除（应用内确认）、来源与使用次数；最近搭话记录里同时显示群名/群内身份/头像描述。

## 控制台 API

- GET /api/social/stickers（列表）、POST /api/social/stickers?name=&label=（原图字节上传）、GET /api/social/stickers/{id}/image[?w=320]（原图/透明 PNG 缩略图）、PATCH /api/social/stickers/{id}（{"label"}）、DELETE /api/social/stickers/{id}。全部要求控制台鉴权（Cookie 或 ?t=），错误返回 400/404。

## 验收与边界

- Rust 单测：acumen-host social:: 4 项（去重/泛化标签升级/裁剪与文件清理/缩略图/导出计数/路径逃逸）。
- tests/social_memory.py：宿主 API 鉴权/上传/去重/GIF/缩略图/改名/删除、旧库迁移、ambient 收藏与编号/关键词贴图、头像描述注入与只在首次调用视觉模型（ambient 与 oai 共用缓存）、oai sticker list/send/save/note 与 satori_action 表情部件、面板与删除；并调用 scripts/ui_social_e2e.mjs 用真实 Chromium 验收表情墙渲染、搜索、详情改名、上传、确认删除、桌面密度与深浅色截图（docs/screenshots/social-*.png）。
- 仍保留的边界：OAI 偷图需要图片元素带 http(s) 地址（商城表情没有图片地址时仍取不到）；历史极端情况（大改版前人工改过但没有 label_auto 标记的旧索引）按自动标签处理。

## 3.10.0：自动视觉标签、群友头像与视觉额度

- 宿主：Sticker 新增 content SHA-256 digest、label_auto 与 vision_at（旧索引启动补算 digest）；人工改名（控制台 PATCH / oai note / 带 note 的 save）锁定标签不再被自动覆盖；新增 `sticker_stage`（取原图不改使用次数）与 `sticker_auto_label`（按摘要条件更新）服务；群聊顺手带的文本标签视为可自动补全，控制台/显式 note 视为人工锁定。
- OAI 1.7.0：视觉结果按内容摘要缓存 `data/oai/social/vision.json`（默认 168 小时，`vision_ttl_hours`），每日调用台账 `data/oai/social/usage.json` 按北京时间零点翻篇（`vision_daily_limit` 默认 40，0 不限）；`vision_enabled` 总开关、`vision_model` 可指定多模态模型，留空沿用默认模型。跨 worker 进程用 `data/oai/social/locks/vision.lock` 单飞串行：同一张图并发只调用一次模型、预算不会丢更新、缓存文件不会互相覆盖。
- OAI 触发路径：`sticker save` 不带 note 时自动同步补标签；收到群消息后登记 300 秒 `oai_social_sweep_<hash>` 定时任务，触发 `social_enrich` 后台任务补控制台上传/旧库遗漏（host op_key 合并并发 tick）；服务 `social_vision` 支持单张与 `pending` 批量（控制台按钮）。
- Ambient 1.5.0：收藏/迁移表情后立即请求视觉补标签；群友头像在首次发言立即后台描述、之后按 `member_refresh_hours`（默认 12 小时）复核，`members_enabled` 开关与 `member_limit`（默认 4）控制注入，状态存在 ChatState.members，提示词新增「群友头像」段，控制台面板同步展示。图片下载与转码按 URL 内存缓存 1 小时，并只参考最近 10 分钟内的图片，降低重复下载/转码与无效图片上下文。
- 成本护栏修复：ambient 工具循环中只要真正调用过工具，就把当日 tool_actions 预算落盘（即便该轮没开口、模型报错或被取消）；额度耗尽的工具结果提示后下一轮直接关闭 tools 让模型收尾，不再反复请求。
- 控制台：表情墙新增「自动补标签」按钮（真实点击调用面板动作并 toast 结果），表情详情新增「视觉自动标签/待自动标签/手动标签」状态 chip；ambient 记录详情显示群友头像描述。
