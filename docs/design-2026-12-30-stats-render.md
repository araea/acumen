# 统计插件出图修复与 Lumen Ink 卡片统一（2026-12-30）

## 问题现象

聊天里发送统计指令（「!统计」「!排行」或自然语言「!本群昨日发言排行榜」等）得到的是**纯文本排行榜**，而不是统计卡片图片；出图失败时没有任何日志，用户与运维无法判断是数据问题、截图超时、截图结果过大还是发送被拒。

## 根因（第一性原理逐层排查）

1. **旧截图通道不适配长卡片**：`stats 2.2.x` 的 `send_card` 调用宿主 `screenshot_html` 的旧 CLI 路径：
   - 固定视口 `--window-size=W,H`，高度按估算传入，超过 8000px 被宿主静默截断；
   - 只支持 PNG，宿主限制 16 MiB，100 人长榜（1520×12000+）容易超限或底部被裁；
   - 每次调用都新起一个 Chromium CLI 进程，失败后 `send_card` 只返回 `false`，不记录错误。
2. **卡片 HTML 接近宿主 512 KiB 上限**：排行卡把头像压缩成 data URI 嵌入 HTML，100 人长榜时 HTML 可能超过 512 KiB，宿主直接 `bad_params: html must be 1..=512 KiB`。
3. **静默回退**：`reply_with_card_or_text` 在出图或发送失败时直接改发文本，没有 warn 日志，线上无法发现回归。
4. **目标解析脆弱**：`chat_target` 过度依赖 `channel_id` 形如 `private:` 前缀，私聊/微信适配器 channel 形态不同的时候会解析成错误类型或直接失败，退回文本。
5. **无缓存**：同一查询在短时间内重复触发也要重新启动 Chromium 截图，延迟高且浪费 CPU。

## 修复方案（stats 2.3.0）

1. **统一走 CDP 整页截图**：改用 `screenshot_html_full`（与 OAI/帮助/资讯卡片同一条链路），按内容实际高度截取（最大 60 000px，不做固定视口裁剪），不依赖 Chromium CLI 旧参数。
2. **格式与重试降级**：高度 ≤ 3400px 用 PNG（2×，quality 96）；更高的长榜直接用 JPEG q92（2×）；失败依次回退 JPEG q92 / 低倍率 PNG 1.5× / JPEG 1.5× q88；输出上限 9 MiB，超限换格式重试。
3. **内容寻址缓存**：对 `(版心宽, HTML)` 做双路 FNV 哈希，输出到 `out/cards/stats-<hash>.png|jpg`，同内容命中直接发送（零截图）；LRU 保留 48 张，文件 0600；缓存内容不涉及隐私（群统计报表）。
4. **HTML 预算保护**：渲染前若 HTML 超过 470 KiB，从末尾移除头像 data URI（保留头部名次），保证不超过宿主 512 KiB；仍超限则记录明确 error。
5. **可观测性**：成功渲染记录 `stats-<op>: 卡片已渲染 480px×2x png 123456B (try 1)`；失败记录 `卡片截图失败，回退文本：<code>: <message>`；发送失败记录 `卡片发送失败（已生成图片）：<code>: <message>`；目标解析失败记录 platform/channel/group。
6. **目标解析加固**：`chat_target` 依据 `group_id` 是否存在区分群/私聊，兼容 `platform:channel`、`private:id`、纯 ID 与微信 `@chatroom`；任何失败都不再静默。
7. **480 版心与 Lumen Ink**：统计卡片统一到 480px 版心（`chart_width` 480–560，默认 480），正文等效字号在 390dp 手机上 ≥12dp；视觉层并入 Lumen Ink 共享设计系统（见 `docs/DESIGN_CHARTER_2027.md`）。

## 验证

- `cargo test -p acumen-stats` 4/4。
- `tests/stats_v2.py` 18/18（`!本群今日发言排行榜 5` → `<img ... name="统计报告.png">`，`!本群我的今日发言走势` → 图片；头像缓存写入）。
- `node scripts/card_audit.mjs --dir .work/cardfix/stats` 20/20（三皮肤 × 排行/走势/个人双轴/类型构成/词云，0 溢出 / 0 对比度违规 / 0 裁切，最低对比度 4.88:1，最小信息字号 11px）。
- 生产修复后再次发送统计指令可直接得到统计卡片图；日志记录渲染耗时与缓存命中。
