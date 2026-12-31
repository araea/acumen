# 知微 Acumen 12.22.0

## OAI 2.10.0 · 联网搜索与网页读取收敛为 DeepSeek 单后端
- `web_search` / `web_fetch` / `image_search` 只调用 DeepSeek 官方 `{base}/v1/tools/search` 与 `{base}/v1/tools/fetch`；移除第三方搜索供应商链（含 `search.providers` 顺序与各供应商 `backends.*` 解析、Bing/DuckDuckGo/SearXNG 等多后端实现）以及本地 HTML 抓取/正文清洗回退。
- 凭据统一复用 DeepSeek 供应商：`[plugins.oai.providers.deepseek]` → 控制台/指令保存的供应商凭据 → `DEEPSEEK_API_KEY`；`[plugins.oai.search.backends.deepseek]` 保留为仅 DeepSeek 的显式覆盖。密钥支持逗号/空白分隔多把轮换；401/402/429 等给出可操作诊断。
- `web_fetch` 保留 6000 字符分页与会话内页面原文缓存（上限 32 篇），`offset` 续读命中缓存零上游请求；仅当无缓存时才调用 DeepSeek `/v1/tools/fetch`。
- `search.rs` 由 1093 行降至约 795 行（含单测），删除本地 HTML 解析的 O(n²) 脚本/样式剥离与实体解码；单次搜索从「多后端串行回退」变为 1 次 DeepSeek 请求。
- 新增 `scripts/verify_oai_search.py` 离屏端到端：伪 DeepSeek 接口验证只访问 `/v1/tools/{search,fetch}`、旧版 `providers` 与第三方 `backends` 陷阱地址 0 请求、首把密钥 401 后轮换成功、搜索去重/条数/排序格式、网页分页缓存只请求上游 1 次；结果见 `docs/oai-search-results.json`。
- 文档：`docs/OAI_AGENT_RUNTIME.md` 新增「5.2 联网工具（DeepSeek 单后端）」，`config.example.toml` 补充 DeepSeek 供应商示例。

## 视频解析 1.6.0 · 修复抖音视频解析无效
- 根因：`www.douyin.com/video/<id>` 已改为 JS 挑战壳；桌面 UA 访问 `iesdouyin` 分享页会被 302 到壳页；旧版 `yt-dlp` 无 Douyin extractor 无法兜底。
- 修复：移动 UA 读取 `www.iesdouyin.com/share/video/<id>/`（镜像 `m.douyin.com`）SSR `_ROUTER_DATA`；`playwm` 改写为无水印 `play` 并保留服务端 ratio；仅 `uri` 时拼官方 `play` 端点（修复旧版失效的 `?uri=` 写法）；短链落地挑战壳时自动回退规范分享页；图集/直播/已删除/受限作品给出明确诊断并停止无效重试；`page_state` 跳过同名标识符误匹配。
- 真网实测：解析 0.88 s，下载无水印 MP4 24 348 653 B / 5.33 s（旧 `playwm` 32 272 961 B 带水印）。
- 验证：`cargo test -p acumen-video-parse` 28 passed；`scripts/verify_video_parse.py` 6 条链路（含抖音短链/桌面作品页/分享页/图集拒绝）全部通过，结果见 `docs/video-parse-results.json`；设计对比见 `docs/VIDEO_PARSE_DOUYIN.md`。

## 发布与验证
- host 12.22.0 / oai 2.10.0 / video_parse 1.6.0。
- 验证：`cargo test -p acumen-oai`（63 passed）、`-p acumen-video-parse`（28 passed）、`-p acumen-video-links`；`python3 scripts/verify_oai_search.py`、`python3 scripts/verify_video_parse.py`、`python3 scripts/verify_oai_agent.py`。
