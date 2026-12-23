# 性能与验收记录

同机实测：Android 17 / API 37，aarch64 Termux，8 核，Rust 1.100.1，2026-12-23。原始数据在 docs/v2/perf-results.json 与 docs/v2/concurrency-results.json；297 项隔离端到端/故障注入（tests/v2_e2e.py 51、tests/v2_features.py 57、tests/v2_page_size.py 1、tests/v2_plugins.py 188）；19 项界面检查见 scripts/v2/ui_audit.mjs（恢复页新增对账失败分区后复测 19/19）。

## 构建与热改

| 场景 | 旧 1.x（b036bca 调研基线） | 2.0 实测 |
| --- | --- | --- |
| dev 干净冷构建 | 399.32 s | 74.96 s（独立 target、只构建宿主） |
| dev 无改动构建 | 1.51 s | 0.425 s（宿主） |
| 只改插件 echo 并构建 | 28.47 s（整仓） | 0.464 s（5 次中位，0.408–0.497 s） |
| concurrency 检查/测试 | — | cargo check 宿主 11.1 s；proto+sdk 测试 1.76 s |
| release 构建 | 重建主包 355.24 s | 首次全量 release 依赖与二进制 91 s；无改动 0.288 s |
| 改插件时宿主/无关包 | 主二进制重链 | 宿主二进制摘要不变；只重建 echo 一个 crate |

## 保存到正确回复与零编译资源

| 场景 | 结果 |
| --- | --- |
| dev 改 echo 源码保存 → 新一代就绪 | 中位 0.997 s（10 次，0.974–1.146 s） |
| 保存 → 模拟群收到正确新回复 | 中位 1.017 s，p95 1.162 s，p99 1.162 s（10 次）；较旧 28.47 s 约 28 倍 |
| 稳态本机事件 → 回执可见 | p50 13.07 ms，p95 22.04 ms，p99 23.84 ms（60 次，含模拟端 HTTP 与轮询） |
| 改控制台 CSS 保存 → HTTP 立即可见 | 中位 1.2 ms（10 次）；Rust 编译 0 次；对比旧只改 CSS 17.90 s（约 14900 倍） |
| 改插件 manifest 的帮助/配置说明 → /api/help 可见 | 0.422 s；Rust 编译 0 次；日志标记 manifest/help/config changed only |
| 生产替换签名控制台资源包 → 新页面生效 | 宿主不重启，下一次请求热重载（assets.live_reload_zero_rust 通过） |

热改期间宿主 PID 不变、宿主二进制摘要不变、模拟端保持 1 条已识别连接、Satori 在线连接数保持 1。构建失败时后续命令仍由上一代成功回复（dev 测试通过）。

## 体积与内存

| 项 | 数值 |
| --- | --- |
| 宿主可执行文件（release） | 16.18 MB（调试构建 80.58 MB） |
| echo / repeater / ai_news 包（release，各自独立可执行） | 2.33 / 2.40 / 2.36 MB |
| 签名控制台资源包 | 84 KB |
| 全装三插件 + 宿主未压缩合计 | 约 23.5 MB（旧单包解压 72.5 MB） |
| 空闲 PSS（调试宿主 + 模拟端 + echo 常驻） | 宿主 10.3 MB + 模拟端 5.4 MB + echo 2.8 MB = 18.5 MB |

## 结论与未验证

- 高频界面/文案/帮助修改达到 100 倍以上提速：不触发 Rust 编译。
- 插件代码热改约 28 倍：0.46 s 增量编译占近半，其余是监听、打包验签、安全解包与握手换代的固定成本；未达到 100 倍。
- 未测：16 KiB 页设备、长时间息屏功耗与唤醒次数、真实 QQ/微信线上高并发 p99、全部 1.x 业务迁移后的内存与磁盘总量。

## 并发、故障与页面尺寸（2026-12-23 增量）

| 场景 | 结果 |
| --- | --- |
| 单群顺序 50 条 echo | p50 19.07 ms，p95 25.53 ms，p99 33.40 ms |
| 8 群并发 200 条 echo | p50 74.16 ms，p95 127.03 ms，p99 146.15 ms；宿主 PID、echo worker PID、Satori 连接与总连接次数均不变（含一轮 harness 2.0s 宽限重试，排除重试的 199 条 p99 约 140 ms） |
| 并发期间 SQLite 事务 | 修复多群并发写 BEGIN IMMEDIATE 竞态：宿主用独立写锁串行化消息事务；修复前压测每轮会丢 0–5 条，修复后仅剩慢尾 |
| 16 KiB 页兼容（模拟） | ACUMEN2_PAGE_SIZE=16384 时 doctor 报 16384，13 个插件包均声明 [4096,16384] 可装；仅声明 4096 的测试包被拒绝（page size 16384 unsupported） |
| 故障注入 | 暂停/重启 Satori 重连、worker SIGKILL 恢复、损坏包/截断包/路径穿越/未信任密钥/RLIMIT_FSIZE 磁盘不足、TUF 回退拒绝、回执 unknown 自动对账与手动对账不重发、停用/卸载保留数据与服务可选依赖降级 |

未验证（本机条件限制）：真实 16 KiB 页设备上的装载运行、真实息屏长时功耗与唤醒次数、真实 QQ/微信线上高并发与 10 万级历史迁移耗时；当前模拟端只验证了协议与调度路径。

## 本轮新能力实测（2026-12-23）

| 场景 | 结果与证据 |
| --- | --- |
| 新增 11 个签名业务插件 | recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot；安装/配置/权限/事件/停启/面板/降级路径见 `tests/v2_plugins.py` 188 项 |
| 卡片图与长图渲染 | 宿主 `screenshot`（Chromium headless）输出 ai_news 卡片 38,331 B、markdown 560×553 PNG 16,232 B、网页截图 480×600 PNG 16,985 B；隔离实例实测 |
| QR 生成与多码识别 | 生成 PNG 5,917 B；双码合成图一次识别 2 个码并按阅读顺序列出；多码标注图 23,641 B |
| GLES 打印包 | 工作台待出库 3 份（排序单 2、配送单 1），下载 PDF、按份合并、附 2 张速查与配送单，`pdfinfo` 实测 8 页（2×1 + 2×2 + 1 + 1），输出 2,079 B；上次重发/补打/筛选/产物轮换通过 |
| 回执失败与重试 | error_before_record 生成 unknown，重试退避后落 `failed` 并写 `receipt.failed` 审计；`/api/state` 失败计数、失败列表、`/api/receipts/{id}/retry` 对账恢复为 sent，无重复发送 |
| 延迟复读取消 | 宿主 `schedule_once` 定时触发；等待期间另一句话打断，换代检查取消发送（0 条误发）；无打断时 0.5 s 实际 0.62 s 送达 |
| 控制台资源专页 | lurker `lurker_page` 经面板页接口验签返回 9,522 B，CSP `default-src 'none'; connect-src 'self'`，含名单/计划/页内二次确认移出 |
| 未验证/缺口 | 真实 16 KiB 页设备装载与长时息屏功耗未测；真实 QQ/微信线上高并发、断网断电长时恢复、10 万级历史迁移耗时未测；`oai/ambient`、`video_parse`、`song` 尚未迁移 |
