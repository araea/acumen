# 网页截图（webshot 1.2.1）与整页截图引擎

更新：2026-12-26。实现：`crates/plugins/webshot/`、`crates/host/src/cdp_shot.rs`、`crates/video-links/`。

## 整页截图（宿主 cdp_shot）

- 加载时固定布局视口 800 高，不再在量高后把视口拉到整页高度；滚动触发懒加载（每步 60ms、回到顶部、等图片解码最多 1.2s）后再量正文高度（body scrollHeight/offsetHeight/rect 与 `.shot` 底边，避开 documentElement 视口保底）。
- 截图使用 `Page.captureScreenshot { captureBeyondViewport: true, clip: {x:0,y:0,width,height:capped,scale:1} }`，按当前布局与明确高度裁剪，100vh/百分比布局不会二次膨胀，短页按正文高度出图，无底部空白；像素预算默认 32M（`ACUMEN2_SCREENSHOT_PIXELS` 可调），保留 `max_height` 截断与 2x/3x 倍率。
- 截屏前收拢浮动层：隐藏 `position: fixed` 的顶/底栏与悬浮卡片（避免 `captureBeyondViewport` 把它们钉在首屏，例如微信公众号底部的作者/操作栏叠在正文第一页中间）；`position: sticky` 还原为普通流以保留内容与占位；铺满视口且承载正文的 fixed 应用壳保持不动。
- 行盒缝隙（文本 Range client rects + 媒体/表单外框，忽略 fixed/sticky）供 webshot 的 `plan_slices` 优先落刀；webshot 仍按 `slice_height` 切片、最多 8 片、PNG 超预算自动 JPEG 降质/等比缩小。

## 微信公众号文章

- `is_wechat_article` 只认 `mp.weixin.qq.com`；webshot 不再把公众号文章列入 WALLED（`support.weixin.qq.com`、`channels.weixin.qq.com` 仍拦截）。
- 专用参数：MicroMessenger UA、mobile 布局视口、`wechat_rehydrate`（补回 `data-src` 与 `data-lazy-bgimg`，等 decode 最多 5s；从 `data-cover` 还原视频封面并替换转圈占位块）、`verify_path=/mp/wappoc_appmsgcaptcha`。
- 落点命中验证页时 cdp_shot 返回 `verification_page:<url>`，webshot 记 info 日志并跳过，不发空白图；手动截图会回复跳过原因；微信文章强制走整页 CDP 链路，不受 `full_page=false` 影响。
- 实测：真实公众号文章在隔离实例自动触发（`docs/wechat-shot-real.json`）：480 宽、1379 高、1 张图、0 warn；桌面 UA 真实请求命中 `/mp/wappoc_appmsgcaptcha` 并被识别（`cdp_shot` ignored 测试）。

## 今日头条链接（1.2.x）

- 视频短链/作品页（`m/www.toutiao.com/is/<token>`、`/video/<id>`、`/i<id>`、`adshare`）走共享 `video-links` 的 `toutiao` 路由：`webshot` 无论 `video_parse` 是否订阅都不截视频页，自动消息安静跳过、手动「截图」回复交回视频解析；视频由 `video_parse 1.2.0` 原生解析字节 VOD 直链。
- 今日头条文章（`/article/<id>`）、微头条（`/w/<id>`）、问答等非视频页自动改写为 `https://m.toutiao.com/...`，使用移动 UA（Android Chrome）+ 480 宽布局 + 强制整页 CDP，读取移动 SSR 白底正文；不再用桌面 UA 撞 `www.toutiao.com` 的反爬挑战壳。
- 整页空白检测：截图解码后压 64×64 缩略图，近黑（像素 ≤24 占比 ≥90%）或近白（像素 ≥235 占比 ≥99.5%）判为空白并跳过（`CaptureOutcome::SkippedBlank`），写 info 日志；无文字内容的纯色非黑白色块页不误杀。手动截图回复「截图跳过：页面没有可显示内容（原因）」。根部解决头条视频页 body `rgb(0,0,0)`、视频占位 97.7% 近黑导致的黑色/1px 条图问题。

## 链接准入与去重

- 文本提取、卡片提取统一走 `acumen-video-links`（`extract_http_urls` / `segment_urls` / `canonical_url_key`）；`m.q.qq.com` 小程序壳页与转发卡片跳过。
- 视频站让路改为 `video_parse.claims` 结果：claims=true 才跳过；服务不可用时按本地路由兜底；B 站与今日头条视频页无条件永远不截。卡片内普通网页链接可自动截图；同链接去重剥离 `share_source/share_medium/bbid/ts/utm_*` 等跟踪参数并排序。
- `is_official` 覆盖 `openim*`、`wechat*`、`gh_*` 与 QQ 官方机器人号段（2854/3889 开头 10 位数字）。

## 验收

- `crates/host` cdp_shot ignored 测试 5 项：短页内容高度、100vh 首屏 + 1200 正文精确 2000 无空白、fixed 底栏隐藏与 sticky 保留、2x 倍率像素（800×600）、真实微信文章（移动 UA 成功 / 桌面 UA 验证页）；`crates/plugins/webshot` 单测 8 项（含头条分层路由/永不截图与空白检测）。
- `tests/plugins.py` 304/304：短页 480×202、整页 3 片 3520、100vh 页精确 1900 两片、短页 480×180 单片、全黑页 `webshot.blank_black_page_skipped`、普通卡片截图、转发跳过、视频站交回。
- `tests/video.py` 54/54：B 站/今日头条视频链接与小程序卡不截图、头条手动截图交回、普通文本截图回归；真实头条文章 480×1022 可读长图见 `docs/toutiao-live-results-3.22.0.json`。
