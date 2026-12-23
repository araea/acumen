# 知微 Acumen 2.0 迁移进度

更新时间：2026-12-23。工作区 ~/dev/araea/acumen（已推送至 GitHub master），版本 2.0.1 已发布（TUF 隔离仓 + GitHub Release + 离线包；在线隔离实例验证通过），生产 ~/dev/acumen（1.167.0）仍未切换。

## 总体进度：业务迁移完成，验收通过

- 28 个签名业务插件全部完成迁移与隔离端到端：
  - 原有 13 个：echo、repeater、ai_news、help、gles、welcome、keyword_guard、anti_recall、stats、channel_info、group_title、essence、sticker。
  - 前轮新迁 11 个：recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot。
  - 本轮补迁 4 个：video_parse、song、oai、ambient。迁移器 28 项全部标为 migrated，无 preserved_unmigrated 业务段；管理面 ctl/logger/recorder/restart/meta_filter 归宿主内置，phone 通知由宿主 notify 覆盖。
- 本轮新增与修正：
  - video_parse：21 个视频站作品/短链路由与归一、卡片/正文链接提取、HEAD/GET 短链展开、消息内与历史去重（10 分钟/跨人 30 秒）、yt-dlp 取片（Cookie、大小/时长/清晰度、超时）、ffmpeg 兜底转封装、MP4 校验、视频气泡/文件/双发、顺序间隔、任务目录自动清理、手动「取片」指令与无效链接提示；web 截图插件自动跳过视频站链接避免抢占。
  - song：B 站搜索接口（buvid3 Cookie 领取与失败重试）、候选时长过滤、可选 OpenAI 兼容模型挑歌与编号解析、经 video_parse 服务取片、引用视频经宿主下载与 ffmpeg 抽取 m4a（流拷贝失败回退 aac）、成功/失败与无引用提示。
  - oai：兼容旧 config.json 房间与历史（默认值升级与内置房间种子）、建房/删房/列表、对话/重生/停止提示/复制/改名/描述/模型/思考/工具档位/提示词/历史查看编辑删除清空/导出、oai 接入与清除/换默认模型（密钥存插件数据目录 0600 config.json）、/% 模型列表、多供应商与官方地址/环境变量密钥解析、oai 服务 complete/status 供搭话复用、admins 与全量档门禁；服务调用超时上限提升到 180 s，http_request 超时上限同步 180 s。
  - ambient：人格/档案/群规/语感文件种子与读取（保留旧数据覆盖）、每群滚动窗口持久化、判定模型打分与话量门槛换算、点名称呼/别名/@/搭话指令跳判定、冷却与小时限速、经 oai 服务发言；未知旧配置原样保留。
  - ai_news：日报/周报/月报、模型榜、价格榜、额度重置命令在卡片开启时输出 M3E 文档卡片图，失败或空内容退回文字；原速报列表卡片与引用 0/序号区间取链保留。
  - 宿主：默认插件 worker 上限按已装包数自适应（packages×2 夹在 16–128），避免 28 插件下列表/事件触发 LRU 频繁换载；新增 SIGKILL 断电恢复隔离演练。
- 此前已完成并保留：回执失败重试与对账页、GLES 排序打印包合并与速查、lurker 资源专页、markdown/QR/wordcloud/GIF/图片切分、repeater 全媒体延迟复读与打断取消、ai_news 卡片与 AIHOT 指令、live_remind 轮询提醒等。

## 本轮验收（全部通过）

- cargo test --locked --workspace
- scripts/v2/assert-boundaries.sh
- tests/v2_page_size.py 1/1
- tests/v2_e2e.py 58/58（新增 powerloss_written / host_restarts / satori_reconnects / state_intact / version_intact / serves_after_restart；迁移映射 28 项与 oai/ambient 数据复制断言）
- tests/v2_features.py 57/57
- tests/v2_plugins.py 243/243（新增 video_parse/song/oai/ambient 与 ai_news 文档卡共 55 项断言）
- scripts/v2/ui_audit.mjs 19/19（隔离宿主安装 echo+oai 验证）

## 明确降级、缺口与未验证（如实记录）

- video_parse：以 yt-dlp 作为所有平台取片后端，未复刻 1.x 的 B 站原生 API 清晰度编排、抖音/快手原生页面解析与 egress 出网闸；宿主单文件上限 64 MiB（配置上限夹到 64）；短链展开依赖 HEAD/GET 的 Location；真实 B 站/抖音/YouTube 风控与地域限制未在线验证。
- song：模型挑歌需在插件配置 llm_api_base/llm_api_key 才能启用，否则退回相关度最高候选；只接 B 站搜索，未在线验证登录墙/限流；导出音频只接受可直接下载的 http(s) 视频地址，单文件受宿主 64 MiB 限制，ffmpeg 需存在。
- oai：回复为纯文本，未迁出 1.x 的 M3E 卡片图渲染、联网搜索/网页抓取、终端/文件/群聊工具执行与内置 agent 工具链、长文本多页卡片、语音转写、图像/音乐/视频生成、MJ 放大、收件箱、提醒、面板页与生成中打断/追加；工具档位只记录不执行；模型切换与思考档位透传 reasoning_effort。
- ambient：只迁核心搭话（窗口/判定/点名/限速/人格文件）；未迁出 1.x 的世界模拟（作息/身体/激素/病/天气/钱包/关系）、情绪与心思、复盘学习、群管动作、语音与图片理解、高峰计价模型、定时扫群与自适应节拍、管理面板；配置键保留不生效。
- webshot：仍为单屏视口截图（高度夹在 600–3000），不支持整页滚动拼接、切片或体积降质；allow_private_hosts 不绕过宿主私网拦截。
- GLES：已具备工作台待出库拉取、原单/速查合并包、上次重发与筛选；打印 App 本机目录出纸状态联动与新单自动附送/完整滚动长图速查未在 2.0 复刻，现以手动排序打印与工作台接口为准。
- 故障与规模：真实 16 KiB 页设备装载运行、真实息屏长时功耗与唤醒次数、真实 QQ/微信线上高并发与限流、10 万级历史迁移耗时未测；外部平台（AIHOT/B 站/抖音/YouTube）仅本地模拟端验证，未在线验证真实限流与登录墙。
- 发布与灰度：已完成 2.0.1 版本号/清单/CHANGELOG 更新，提交 74894a2 并推送 GitHub master；GitHub Release v2.0.1 已附签名离线包（acumen2-2.0.1-termux-aarch64.gz）、离线安装集合与 TUF 仓库同签名备源；TUF 不可变 targets 先上传、3.targets/3.snapshot 版本化元数据确认后最后原子切换 timestamp（服务器 timestamp version=3，targets 31 条：28 个 2.0.1 + 3 个历史 2.0.0 不可变备查），控制台资源 2.0.1 原子切换并保留 console/2.0.0 隔离；在线隔离实例通过 https://120.26.241.127/bot-updates/acumen-v2/ 执行 update check/catalog/apply 安装 echo、oai 2.0.1 成功，28 个离线包安装验证版本一致。生产 1.x 未切换，切换命令见下节。

## 风险与限制

- recall 的 sent 钩子以短期 grant 通知订阅者；跨群广播发送时 grant 渠道为目标渠道；多登录隔离按 login|channel|trigger 入库。
- autoreply 合并转发降级为顺序文本发送，未复刻合并气泡。
- oai 密钥只保存在插件数据目录的 0600 config.json；配置表单中的 providers 与指令接入的 local_providers 以 local 优先。
- 多插件同处 pipeline 时事件依次穿过订阅者；默认 worker 上限已自适应，但极低上限环境变量仍可能触发 LRU 换载。

## 发布与灰度清单（全部验收通过后执行）

1. 工作区干净且与 HEAD 一致；更新版本与 CHANGELOG。
2. 提交并推送到 GitHub master；构建 28 包 + 验签控制台资源（scripts/v2/build_all.sh）。
3. 发布 TUF 不可变包、版本化元数据后原子切 timestamp 到阿里云隔离目录 /var/www/bot-updates/acumen-v2/（scripts/v2/publish_repo.py bot），保留 GitHub 同签名备源与离线包；隔离旧 latest 与旧版离线包。
4. 如需 GitHub Release，按版本创建并附工件。
5. SSH 灰度部署到隔离实例并用在线验证（列表/状态/echo/回滚）确认；生产 ~/dev/acumen 1.167.0 仍最后切换。

## 生产切换命令（未执行，需在确认窗口手动运行）

    cd ~/dev/araea/acumen
    ./target/release/acumen2 migrate --from ~/dev/acumen --plan
    ./target/release/acumen2 migrate --apply <计划ID> --root ~/dev/acumen2 --stop-old
    ./target/release/acumen2 update settings --root ~/dev/acumen2 --repo https://120.26.241.127/bot-updates/acumen-v2
    ./target/release/acumen2 update apply --root ~/dev/acumen2
    ./target/release/acumen2 serve --root ~/dev/acumen2

恢复/回退：保留原 1.x 目录与迁移前备份；2.0 侧可 acumen2 migrate --rollback --root ~/dev/acumen2（需先停 2.0 宿主），或直接用备份 data/legacy/ 与 backups/pre-migration-<计划ID>/。
