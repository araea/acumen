# 知微 Acumen 2.0 迁移进度

更新时间：2026-12-23。工作区 `~/dev/araea/acumen`，生产 `~/dev/acumen`（1.167.0）未动，未发 Release/灰度。

## 总体进度（约 95%）

已完成可验收：
- 宿主/协议/SDK/TUF/控制台/迁移器全部既有基线（13 个业务插件 + 5 个新插件）。
- 本轮新迁 11 个插件（共 24 个业务插件），并补强已迁业务：
  - `recall`：撤回指令 + 跟随撤回；新增宿主 `sent` 钩子与 `trigger_message_id`，pending 落 kv（30 分钟、512 条上限，跨登录/渠道/触发消息隔离）。
  - `autoreply`：兼容旧 `rules.json`，四种匹配、折叠归一化、指令前缀闸、仅 @、群范围/排除、冷却与分钟限流、`{at}/{name}/{image:}/{face:}/{a|b}` 模板、群管指令增删改查恢复、声明式面板（试一句/保存/开关/确认删除/恢复）。
  - `live_remind`：`api_base` 可配、ttwid 缓存、连续两轮确认、状态与待送通知持久化、群推送与本机通知 op_id 幂等、面板轮询/探测/覆盖设置/试发/测试通知。
  - `media`：消息段与引用消息提取链接、下载图片/视频并上传发送；宿主 `message_get` 服务、`message_read` 权限、图片/视频上传发送。
  - `image_split`：行列解析、精确余数边界切分、输出落盘并逐张上传图片，限制与旧图清理。
  - `gif`：合成、拆分、拼图、缩放、旋转、翻转、变速、倒放、信息；统一文件输出与尺寸/帧数上限。
  - `wordcloud`：新增宿主 `text_corpus` 服务（广播权限边界、512 KiB/50k 行上限）；范围（本群/跨群/我的）× 时间（今日到总）解析，兼容无前缀「今日词云」；jieba 分词、停用词、富文本占位清洗、M3E 配色词云与字体回退。
  - `webshot`：宿主截图服务扩展 URL 截图（私网/回环 DNS 拦截）；自动抓取消息链接、手动「截图」与引用、域名忽略、登录墙站点跳过、官方机器人跳过、手动名单群、同用户/跨用户 30 秒窗口的同链接去重（跟踪参数剥离与查询排序）、40 张本地清理；单屏视口截图缺口已注明。
  - `markdown`：pulldown-cmark 解析（表格/删除线/任务列表）、M3E 明暗主题 CSS、单换行硬换行、按块估算高度分页（最多页数/字符上限）、引用消息取文本、逐页签名截图与发送。
  - `qr_scan`：生成（避免 Kanji 乱码的分段、裸域名补全、720px 静区、超长提示）与识别（多尺度/反色/对比度兜底、GBK 乱码救援、多码阅读顺序、多码原图框选编号）；引用消息图片/文字双向读取。
  - `lurker`：群成员分页读取 + 宿主 `activity_query` 活跃判定、保护/新人/豁免、带序号名单、两步确认移出（2 分钟有效、执行前复核刚冒泡、节奏与单次上限）、提醒（@/集合/私聊）、每群覆盖与豁免、记录、自动规则（比例阈值/提醒到宽限再移出/公告）、持久化扫描/计划/历史、声明式面板（确认移出 409）。
- 新增宿主能力：`message_get`、`member_list`、`activity_query`、`text_corpus`（模拟端配套 `message.get`/`guild.member.list`/`guild.member.kick`/`/mock/members`）、`schedule_once` 一次性定时器、`notify`（Termux 通知可注入测试命令）、`sent` 钩子、视频文件消息、重复响应头（set-cookie）不覆盖、调度器无绑定登录时落在线连接；回执对账失败路径（`receipt.failed` 审计、`status=failed` 列表、`POST /api/receipts/{id}/retry` 重试恢复、`/api/state` 失败计数）。
- `ai_news` 补强：宿主 `screenshot` 服务（Chromium headless 截图到插件数据目录，权限 `screenshot`）；AIHOT 速报卡片图（M3E 明暗主题、固定高度防裁切、失败自动退回文字）；卡片消息 ID 映射入 kv（30 天/200 张），引用卡片回复 `0`/`1,3-5` 按需提取标题与 AIHOT/原文链接；补齐缺失的 `message.created` 订阅，AIHOT 指令真正可达。
- `GLES` 补强：`排序打印 [新|未打印|全部|补打|上次|状态] [排序单|配送单]` 拉取工作台待出库清单、下载原版 PDF、合并矢量页面（lopdf 页面搬运、按份重复、配送单固定 1 份）、附排序速查、发送到当前会话、记录已合包 ID、`上次`重发、失败项汇总与本地产物轮换；`lurker` 新增签名资源专页 `lurker_page`（名单卡片、序号计划、页内二次确认移出、最近记录、深浅色与无障碍按钮）。
- `repeater` 补齐：图片稳定指纹（忽略查询串）、`mface` 指纹与回显、表情回显、链超时/换代取消延迟复读（宿主 `schedule_once` 定时触发，不再阻塞同群事件流水线）、打断独立概率与不污染去重记忆。
- 控制台恢复页新增「对账失败」区、失败 badge、最近一次对账提示与失败回执重试；`ui_audit.mjs` 19/19（含新分区无溢出）。
- 新验收 `tests/v2_plugins.py` 188/188；原有计数保持：`cargo test --workspace` 通过、`tests/v2_e2e.py` 51/51、`tests/v2_features.py` 57/57、`tests/v2_page_size.py` 1/1、`assert-boundaries.sh` 通过。

## 待办

- [ ] 剩余 1.x 业务迁移：`song`、`video_parse`、`oai/ambient` 以及 1.x 管理面（ctl/logger/recorder/restart 的独立形态）、`phone`（已由宿主 `notify` 覆盖，待决定是否标 builtin）、`ctl/logger/recorder/restart` 内置面补齐；`oai/ambient` 待评估拆分。
- [ ] 已迁业务缺口：GLES 打印 App 状态联动/PDF 自动附送与完整滚动切片；webshot 整页滚动/切片与体积降质；ai_news 日报周报月报卡片与模型榜卡片。
- [ ] 复杂业务资源专页面板、面板动作幂等/审计补强、回执对账失败路径与告警页。
- [ ] 故障注入扩展：断网、重连、损坏包、磁盘满、断电恢复、跨账号并发、结果不明对账；真实 16 KiB 页/息屏功耗未验证。
- [ ] 全部迁完后的版本号/CHANGELOG/Release/TUF 与阿里云隔离发布、灰度切生产。

## 已知风险

- `recall` 的 sent 钩子通过新建短期 grant 通知订阅者，跨群广播发送时 grant 渠道为目标渠道；多登录隔离已按 login|channel|trigger 入库。
- `autoreply` 合并转发在无平台转发节点能力时按顺序文本发送（降级），未复刻合并气泡。
- `gif` 单帧输出为 GIF；静态 PNG 走 `gif帮助` 之外指令按原图解码处理。
- 44 条新测试覆盖本地模拟站；真实抖音网络、真实平台限流/权限未在线验证。
