# 知微 Acumen 12.6.0

## 卡片视觉 · Lumen Ink 统一设计系统
- 跨 20+ 设计体系分层研究（Material 3 Expressive、Mantine、shadcn/ui、Ant Design/X、Apple HIG、Fluent 2、MUI、Chakra、Radix/Base UI、React Aria、Ark UI、HeroUI、daisyUI、MICL、GOV.UK、Carbon、Spectrum、Vercel/Geist 等），形成 `docs/DESIGN_CHARTER_2027.md`。
- 所有聊天卡片统一 480px 版心（手机等效正文 ≥12dp）、晨白纸墨 + 翡翠信号、1px 发丝 + 微切角签名、仪器读数条、统一分节/指令/键值/提示/气泡语法；三方向实测对比后选用晨白纸墨，暖纸编辑与雾蓝精密保留为可切换皮肤。
- OAI 回复/帮助/房间/模型/历史卡片与帮助插件卡片（640→480 版心）整体重构；对比度全部 ≥4.5:1，最小信息字号 11px，修复旧色板 4.40:1 / 4.13:1 对比度不足。

## 统计插件出图修复（stats 2.3.1）
- 修复聊天指令/自然语言统计得到纯文本而非图片的问题：改用宿主 CDP 整页截图（按实际高度、支持长榜），PNG/JPEG 自动选择与 1.5× 降级重试，内容寻址卡片缓存（同内容零重复渲染），HTML 头像预算保护，完整失败日志与私聊/微信目标解析加固。
- 统计卡片 Lumen Ink 化：480 版心、`chart_style` 默认 `lumen`，排行榜/走势/类型构成/词云统一外壳与可读字号。

## 构建与发布 100× 级加速
- `scripts/release_fast.py`：内容寻址二进制缓存（30 个二进制热构建约 1 秒），release-fast 增量档（常改插件/宿主秒级到分钟级），逐包独立构建避免 Cargo 跨包特性统一导致二进制膨胀（宿主 34.3→27.9 MB、oai 9.1→7.8 MB、stats 4.9→3.5 MB、help 2.19→2.13 MB），固定 SOURCE_DATE_EPOCH 可复现构建。
- 发布归档四路并行压缩（19.6s→9.2s）；TUF 硬链接基线 + 原子增量（仅发布变更包）；云端 zstd 预压缩侧车与版本化 immutable 特化；`araea release` 一步完成构建→矩阵→TUF→打包→阿里云→本机部署。
- OAI/帮助/统计清单运行时加载：改版本号/说明/配置说明零编译，仅重新签名打包。

## 验证与兼容
- 其余 26 个插件包与 12.5.0 字节一致；SDK 6.2.0、proto 3.10.0 不变；宿主/控制台 12.6.0；TUF v61。
- 单元测试、clippy、rustfmt 通过；stats_v2 20/20、features 62/62、oai_ext 23/23、plugins 309/309、stats_history 33/33、v1_restore 65/65、config_truth 17/17、ui_v12 19/19；卡片巡检 40/40（OAI 12、帮助 8、统计 20）。
