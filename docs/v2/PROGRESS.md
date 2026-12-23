# 知微 Acumen 2.0 迁移进度

更新时间：2026-12-23。工作区 ~/dev/araea/acumen（已推送至 GitHub master），生产 ~/dev/acumen（1.167.0）未动，未发 Release、未做阿里云隔离灰度、未切生产。

## 总体进度（约 96%）

已完成并有验收证据：
- 宿主、协议、SDK、TUF 更新、验签控制台资源、迁移器与故障注入基线。
- 24 个签名业务插件全部通过隔离端到端：
  原有 13 个：echo、repeater、ai_news、help、gles、welcome、keyword_guard、anti_recall、stats、channel_info、group_title、essence、sticker。
  本轮新迁 11 个：recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot。
- 补强已迁业务：
  - repeater：全媒体指纹（图片稳定字段与查询串剥离、face/mface 回显）、链超时、换代保护、宿主 schedule_once 延迟发送与打断取消。
  - ai_news：宿主 screenshot 服务的 M3E 明暗主题卡片图、失败退回文字、卡片消息映射、引用回复 0/序号区间提取链接、补齐 message.created 订阅使 AIHOT 指令可达。
  - gles：排序打印拉取工作台待出库清单、下载原版 PDF、lopdf 矢量页面合并、按份重复、配送单固定 1 份、附排序速查、上次重发、补打/未打印/全部/类型筛选、打包记录与产物轮换。
  - lurker：宿主 activity_query 活跃判定、两步确认移出、提醒、豁免/天数覆盖、自动规则、签名资源专页 lurker_page（验签、CSP、页内确认）。
- 宿主新能力：message_get、member_list、activity_query、text_corpus、notify、screenshot（HTML 与校验后 URL）、schedule_once、sent 钩子、视频文件消息、重复响应头不覆盖、广播群动作权限、调度器无绑定登录回退在线连接；回执失败路径（receipt.failed 审计、failed 计数/列表、/api/receipts/{id}/retry 重试恢复）。
- 控制台恢复页新增对账失败分区、失败告警 badge、最近一次对账提示与失败回执重试。ui_audit.mjs 19/19。
- 验收：cargo test --locked --workspace 通过；assert-boundaries.sh 通过；v2_page_size 1/1；v2_features 57/57；v2_e2e 52/52；v2_plugins 188/188。

## 待办与未完成（未达全业务迁完，故未发布/未切生产）

- 尚未迁移 1.x 业务：oai/ambient（AI 对话与氛围）、video_parse（B站/抖音/快手/yt-dlp 解析链）、song（依赖 video_parse 与搜索）；三者在迁移器仍标为 preserved_unmigrated，配置与数据原样保留。
- 1.x 管理面独立形态（ctl/logger/recorder/restart）由宿主/控制台接管，未逐条对照补齐。
- 已迁业务缺口：GLES 打印 App 状态联动、PDF 自动附送给新单、完整滚动/切片与速查出图；webshot 仅单屏视口截图（不支持整页滚动/切片/体积降质）；ai_news 日报周报月报/模型榜/价格榜/额度重置卡片尚未全部卡片化。
- 故障演练：未在真实 16 KiB 页设备、真实息屏长时功耗、真实 QQ/微信线上高并发与断电长时恢复上验证；10 万级历史迁移耗时未测。
- 尚未执行：全部迁完后的版本号/CHANGELOG、GitHub Release、TUF 与阿里云隔离目录发布、SSH 灰度与生产切换。

## 已知风险与限制

- recall 的 sent 钩子以短期 grant 通知订阅者；跨群广播发送时 grant 渠道为目标渠道；多登录隔离按 login|channel|trigger 入库。
- autoreply 合并转发降级为顺序文本发送，未复刻合并气泡。
- webshot 截图为视口高度（默认 1800，夹在 600–3000）单屏，不做 CDP 滚动拼接；allow_private_hosts 配置不绕过宿主私网拦截（隔离测试用 ACUMEN2_ALLOW_PRIVATE_HTTP=1）。
- 真实外部平台（AIHOT、抖音、B 站、QQ/微信）只通过本地模拟端测试，未在线验证限流/登录墙/权限。
