# 视频解析（video_parse）3.x 全量恢复

更新：2026-12-24（3.6.0 / video_parse 1.1.0）。实现：`crates/plugins/video-parse/`、共享链接判据 `crates/video-links/`、宿主卡片链接事实与 `webshot` 交接、`crates/plugins/webshot/`、`crates/plugins/song/`。

## 1.x 行为 → 3.x 对应与验收

| 1.x 行为 | 3.x 实现 | 验收 |
| --- | --- | --- |
| 21 站链接准入/作品键归一/短链展开/无协议裸链 | `crates/video-links` 共享给 video_parse 与 webshot；短链单飞缓存 1h/512 条，b23 追踪参数忽略 | 共享 crate 5 项单测；`v3_video.py` 短链缓存只跟随一次、AV/BV 同群别名去重 |
| 正文/卡片/小程序链接提取 | `extract.rs`；宿主 `EventFacts::from_event` 识别 json/lightapp/ark/xml 载荷中的 `http(s)`、转义斜杠、`qqdocurl/jumpUrl/url_list/webpageUrl` 以命中 links_only | 宿主单测 `card_segments_with_hidden_urls_count_as_links`；`v3_video.py` QQ 小程序 json 卡端到端送达 |
| B 站 view + playurl；分 P/番剧 PGC；durl（fnval=1）与 DASH（fnval=16）双计划、优先 720P mp4、按体积估算降档 | `bilibili.rs` 按 v1 模块恢复：稿件/番剧信息、分 P cid、付费/充电/预览/DRM 拒绝、画质优先级 `quality_rank`、`durl_plan` 多天候镜像、`dash_plan` 优先 H.264 并预留音频预算、最多 4 档回退 | 单测 `lower_qualities/dash`；`v3_video.py` 1080P 超体积降 480P、durl 双分片+镜像回退、P2 cid、ep/ss 番剧、付费与超大拒绝 |
| DASH 并行下载共享字节预算与 FFmpeg 无转码 faststart 合流 | `request_cdn`（reqwest + 自定义 DNS 公网校验/Fake-IP 开关/重定向校验）与 `ByteBudget` 共享下载、`download_source` 降档、`merge_dash` | 字节预算单测；`v3_video.py` DASH 音视频可下载计数、ffmpeg 合流成可上传 MP4 |
| 409/412/429/403/风控、匿名 buvid3/buvid4、登录 Cookie、桌面 UA/Referer | `request` 412/429/403 中文归因，finger/spi 匿名指纹（OnceCell 复用），配置 cookie，桌面 UA + Referer；错误不回显 URL/令牌 | `v3_video.py` API Cookie 带入、匿名指纹回退、412 风控回退 yt-dlp；日志无 cookie/secret |
| 抖音 `_ROUTER_DATA` / 快手 `INIT_STATE` 原生，抖音失败回退 yt-dlp | `douyin.rs`、`kuaishou.rs` 从 v1 原样移植，共享落地页 HTML（resolve 预热），抖音失败回退 canonical `/video/{id}` | 两模块单测；`v3_video.py` 抖音短链 302 原生送达、抖音无数据回退 yt-dlp、快手原生送达 |
| yt-dlp 出网闸、每单本地 CONNECT 代理、env_clear、RLIMIT_FSIZE、进程组、ffprobe 校验、TS remux、诊断脱敏 | `egress.rs` 公网地址/DNS 解析即连接（私网/回环/保留段拒绝，Fake-IP 仅按配置放行）、每单带随机口令本地 CONNECT 代理；`ytdlp.rs` 按 v1 完整移植参数与沙箱 | `egress` 非公网拒绝单测；`v3_video.py` fake yt-dlp 日志验证 `--proxy`、`--use-extractors`、无 Cookie、无环境变量泄漏、超体积拒绝；`v3_video_native.py` 无回退 |
| 同群同作品 10 分钟去重/跨人 30 秒合并/活跃租约；状态持久化；同消息内别名不占额度 | `state.rs` 兼容 v1 `state.json`（`bvid` 别名、requester/created_ts），`Lease` RAII 活跃键；每消息按作品键去重后再计 `max_videos_per_message` | `state` 单测、candidates 单测；`v3_video.py` 状态键 `bilibili:BV...:cid`、AV/BV 别名去重 |
| 队列 12 闸门 + 取片闸门 2 + 30s 等待；每单预算；条间隔随机等待；发送 bubble/file/both 任一路成功即完成；静默不发过程与失败 | `QUEUE/TAKE_GATE` 信号量、`time::timeout`、间隔随机、`SendMode`（未知值按 both，兼容文件/气泡中文别名）、稳定 `op_id`；`on_event` 只入宿主 job，`on_job` 执行 | `SendMode`/预算单测；`v3_video.py` 发送模式 file/both、失败/付费/超时长静默、jobs 清空与清理 |
| 手动指令、点歌 `take_by_bvid` 复用且不受时长限制/平台限制 | `取片/视频解析/解析视频` 入 job；服务 `video_parse.take` 接受 url/bvid + `skip_duration_limit`（song 传入），不占去重租约；`claims` 服务供 webshot 判断 | `v3_video.py` 手动指令绕过 platforms、无效链接提示；`v3_plugins.py` 247/247 点歌端到端 |
| webshot 不截视频站（B 站永不截图；其它平台仅在 video_parse 启用并订阅该平台时跳过） | webshot 改用共享 `video-links` 路由；B 站直接让路；其它平台通过 `video_parse.claims` 服务（optional uses，旧版无该服务则自动回退）；手动 `截图` 对 B 站链接回复交接说明 | `v3_video.py` webshot 不截 B 站链接、手动截图交接；`v3_plugins.py` webshot 回归 |
| 配置 v1 全量键与生产兼容 | manifest：`max_size_mb` 1–2048（默认 80）、`allow_fake_ip_dns`、cookie 为 secret、send 三档、间隔 ≤600、时长 ≤86400；实际放弃/上传按宿主 64 MiB 单文件上限裁剪并在说明写明 | `v3_video.py` 生产配置 21 平台+80MB 校验通过且 feature enabled；manifest/单测 |
| 隐私与清理 | 临时 job 目录 0700 且完成后删除；错误截断并去 URL 查询；Cookie 不进日志/yt-dlp 参数；宿主日志脱敏 | `v3_video.py` 日志无 cookie/secret/CDN 文件名、job 目录为空；`v3_console.py` 日志脱敏 |

## 3.6.0 增量：QQ 小程序/分享卡全场景与统一链接判据

- **根因链**：satori-qq 的卡片是 `<satori-qq:json data="{&quot;...&quot;}"/>`。旧宿主 `xml_attrs` 不做 XML 实体反转义，JSON 解析失败后兜底只换 `\/` 与 `&amp;`，URL 正则又把 `&quot;` 吞进链接，且预览图 URL 排在 `qqdocurl` 之前——结果取不到视频链接。转发卡 `<message forward id="..."/>` 与根标签同名，也被解析器当成根节点丢掉。
- **宿主解析（crates/host/src/satori.rs）**：`xml_attrs` 用 `unescape_value` 反转义属性；新增标签内裸布尔属性规范化（`forward` → `forward="true"`）；`<message forward>` 识别为 forward 段并保留 `id/content/filename/element_type` 等全部属性。真实生产卡片（含换行与 `&quot;`）有单元测试。
- **统一链接判据（crates/video-links）**：
  - `unescape_xml` / `extract_http_urls` / `find_video_urls` / `text_has_link`：显式 http(s) + 省略协议视频裸链；宿主 links_only 路由、webshot 文本提取、video_parse 取候选共用同一套截尾与识别。
  - `card_payload_urls` / `segment_urls` / `segment_has_link`：递归解析 JSON、HTML 实体、嵌套 JSON 字符串、数组与 `url_list`，优先 `qqdocurl/jumpUrl/webpageUrl/url` 等目的键；忽略 preview/icon/cover 等图片键；支持 `mqqapi://` 里 base64 schema + `oldlink` 百分号解码；解析失败走实体反转义 + 字段正则兜底；视频站链接排在普通 URL 前。
  - `classify`（Video / WechatArticle / Web）、`canonical_url_key`（剥离 `share_source/share_medium/bbid/ts/utm_*` 等跟踪参数并排序）供 video_parse 短链缓存/去重与 webshot 去重共用；`is_card_segment_type` 覆盖 json/lightapp/ark/xml/**miniapp**。
- **宿主路由（index.rs / event.rs）**：EventFacts `has_link` 改用共享判据；卡片段含 miniapp 与对象载荷；forward 段带 id 也标为潜在链接，交给 video_parse 异步展开。
- **合并转发（宿主新服务 forward_read + video_parse 展开）**：宿主 `forward_read`（权限 message_read，校验 grant 频道范围）先调用 satori `internal/get_forward {"id":"native:<父消息ID>","channel_id":...}`，失败回退 resId；解析每条节点 content（复用 parse_content）返回 text/segments/message_id/user/time。video_parse 在 on_event 提交 forward 描述，on_job 栈式展开（最多 80 节点、3 层、去重），抽取其中视频链接后按原流程取片；引用消息手动 `!取片` 也能展开被引用的卡片/转发；搜索转发里普通文字不触发取片。
- **webshot 协同**：仅认 video_parse claims 为真的链接让路（video_parse 未启用/未订阅该平台时不再被本地路由无条件吞掉）；卡片里的普通网页链接可自动截图；`m.q.qq.com` 小程序壳页与 support/channels.weixin.qq.com 列入登录/客户端墙；合并转发卡片整条跳过。
- **回归（tests/v3_video.py，全部通过）**：生产形状 `&quot;` + 预览图在前的 miniapp 卡、news `jumpUrl` 卡、旧单引号/转义斜杠卡、裸短链 `b23.tv/bare1`、同条双链接、引用旧消息 `!取片`、合并转发 native 优先与 resId 兜底（mock-satori 新增 `/v1/internal/get_forward` 与 `/mock/forwards`）；`crates/video-links` 7 项单测、video_parse 14 项单测。

## 已知边界

- 宿主 `send_file` 单文件 64 MiB 上限，因此 `max_size_mb>64` 的实际成品上限为 64 MiB（生产 80 → 按 64 裁剪）；如需更大文件需扩展宿主分片上传与回执语义。
- 点歌同步 service_call 受宿主单次调用超时上限 180 秒约束，服务内预算夹 150 秒；超长下载应走普通群链接（job 最长 30 分钟）。
- 真实 B 站/抖音/快手外部接口仍可能 412/风控/要求登录；本地验收用 mock 站点 + 真实 ffmpeg/ffprobe 与 fake yt-dlp 验证逻辑，未宣称真实外部站点成功取片。
- 为本地 mock 提供的环境变量：`ACUMEN2_BILI_API_BASE`、`ACUMEN2_BILI_SHORT_BASE`、`ACUMEN2_DOUYIN_BASE`、`ACUMEN2_KUAISHOU_BASE`、`ACUMEN2_YTDLP_BIN`、`ACUMEN2_FFMPEG_BIN`、`ACUMEN2_FFPROBE_BIN`，生产默认不设置。
- 测试证据：`docs/v3/video-results.json` 40/40（`tests/v3_video.py`）、`video-native-results.json` 6/6、video-parse 单测 12 项、video-links 单测 5 项、`v3_plugins.py` 247/247。
