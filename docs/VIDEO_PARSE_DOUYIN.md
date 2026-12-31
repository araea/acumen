# 视频解析 · 抖音原生解析契约（1.6.0）

## 问题根因

旧实现用桌面 UA 抓 `www.douyin.com/video/<id>` 并解析 `_ROUTER_DATA`。实测（2026-12-31）三条链路全部失效：

| 请求 | 结果 |
| --- | --- |
| `www.douyin.com/video/7464115130314394940`（任意 UA） | HTTP 200，72 914 B 的 JS 虚拟机挑战壳，`_ROUTER_DATA` 0 处 |
| `www.iesdouyin.com/share/video/<id>/` + 桌面 UA | 302 → `www.douyin.com/video/<id>?previous_page=app_code_link`，落到挑战壳 |
| `v.douyin.com/<code>/`（移动 UA，短链落地分享页） | 302 → `www.iesdouyin.com/share/video/<id>/?region=...`；旧代码因桌面 UA 再次被 302 到壳页，warmed 响应里没有作品数据 |
| 回退 `yt-dlp`（2026.12.12） | 无 `Douyin` extractor，必然失败 |

## 方案实测对比

| 方案 | 实测结果 | 结论 |
| --- | --- | --- |
| A. 继续抓桌面作品页 / 本地渲染 JS | 页面只含 `_$jsvmprt` 挑战脚本，无作品数据；需要无头浏览器或执行混淆 JS | 淘汰 |
| B. 移动 UA 读取 `iesdouyin.com` / `m.douyin.com` 分享页 SSR `_ROUTER_DATA`，`playwm` 改写为无水印 `play` | Android Chrome / iPhone Safari / iPad UA 均 200，约 71 KB，`videoInfoRes.status_code=0`、`item_list[0].video.play_addr` 完整；无需 Cookie / 签名 | **采用** |
| C. 官方 Web Detail API（`/aweme/v1/web/aweme/detail/`、`/web/api/v2/aweme/iteminfo/`） | 未签名请求分别返回 `403 ArgusSecurityPlugin Uifid Not Found` 与 `status_code=11110 encrypt_data_miss`；需 `a_bogus`/msToken 签名，规则随站点更新漂移 | 淘汰 |

清晰度实测（作品 7464115130314394940，源 720p）：分享页 `url_list` 自带 `ratio=720p`，改写 `playwm→play` 后 24 348 653 B（无水印）；`playwm` 原始地址 32 272 961 B（带水印重编码）；对 720p 源强行请求 `ratio=1080p` 回落到 21 096 424 B。因此**保留页面给出的 ratio，只改写 playwm 路径**；仅当 `url_list` 缺失时用 `uri` 拼官方 `play` 端点（按 `prefer_quality` 选择 540p/720p/1080p）。

## 设计契约（1.6.0）

- **页面候选**：`https://www.iesdouyin.com/share/video/<id>/` → `https://m.douyin.com/share/video/<id>/`；`ACUMEN_DOUYIN_BASE` 本地桩优先 `/share/video/<id>/`，兼容原路径 `/video/<id>`。短链重定向响应（warmed）若已是分享页 SSR 直接复用（0 次额外页面请求）；若落到 `www.douyin.com` 挑战壳则自动回退规范分享页。
- **UA**：固定移动端 UA（桌面 UA 会触发 302 到挑战壳；离屏回归服务器按真实行为对非 Mobile UA 返回 302 壳页）。
- **数据提取**：`page_state` 逐个定位 `marker = {...}` 赋值，跳过脚本里同名标识符误匹配；只读 `loaderData.*.videoInfoRes`。
- **失败语义**：
  - `SYSTEM_ITEM_NOT_EXIST` → 「作品不存在或已删除」；
  - 其它 `filter_list`（`status_deleted` / `status_self_see` / `new_share_low_version` 等）→ 「作品受限：…」；
  - `images` 非空（图集）→ 「抖音图集作品不取片（仅支持视频作品）」；直播/无播放地址给出明确诊断；
  - 以上不可见类错误不再无意义地重试镜像或启动 yt-dlp。
- **下载**：无水印 `play` 301/302 → `*.douyinvod.com` CDN，沿用统一公共地址出网闸、体积上限、MP4 `ftyp` 校验与 CDN 303 重定向限制；镜像列表最多 6 条，逐条择一。

## 可验证产出

- 单测：`cargo test -p acumen-video-parse --bin acumen-video-parse`（playwm 改写、uri 兜底、图集/过滤错误、page_state 误匹配、分享页候选归一）。
- 离屏端到端：`python3 scripts/verify_video_parse.py` 覆盖抖音短链、桌面作品页、iesdouyin 分享页、图集拒绝 4 条链路；断言分享页请求均为 Mobile UA、只请求 `/aweme/v1/play/` 且 `playwm` 0 次、6 个 MP4 全部上传，结果见 `docs/video-parse-results.json`。
- 真网冒烟（可选）：`ACUMEN_LIVE_TEST=1 ACUMEN_LIVE_DOWNLOAD=1 cargo test -p acumen-video-parse live_douyin_share_link -- --ignored --nocapture`，实测解析 0.88 s、下载 24 348 653 B / 5.33 s。
