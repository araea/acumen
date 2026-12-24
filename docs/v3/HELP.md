# 帮助（help 1.1.0）

更新：2026-12-24。实现：`crates/plugins/help/`（`src/main.rs`、`res/cards/{tokens,m3e,help}.css`）。

## 能力

- `!帮助`：石墨原色 M3E「功能总览」卡片——按 AI/消息/媒体/群管/资讯/系统/数据分区列出已启用功能与一句话说明；640 CSS 宽。
- `!帮助 <插件 id 或显示名>`：功能详情卡片——摘要、完整说明、指令列表（主名/参数/别名/中文说明）、面板与服务 chips。
- `!帮助 指令|命令|commands`：指令索引卡片——按功能分组，每行命令 + 参数 + 说明，带条数/功能数汇总。
- `!帮助 <关键词>`：搜索卡片——匹配功能与指令并 `<mark>` 高亮关键词；无结果显示空态与引导。
- 默认跟随北京时间 07:00–18:59 浅色、其余深色（`body.scheme-help.dark`）；宽度 640，倍率取 `image_scale`（默认 3.0，夹在 1.5–4.0），输出 `data/plugins/help/out/help-<ns>.png` 并保留最近 40 张。
- `image_enabled=false`、缺少 screenshot/send_file 权限或出图失败时自动回退文字；文字超过 3200 字按换行分段发送，不丢内容；`private_only=true` 时群聊忽略。
- 权限：`send_message`、`send_file`、`screenshot`、`log`。

## 设计

- 与资讯卡/运维台共用 `tokens.css` + `m3e.css` 基元，叠加 `help.css` 石墨色板（亮 #F5F7F9... 与控制台一致的 #F7F8F9/#3D5A6C，暗 #101416/#A6C8DC）。
- 页眉：环抱一粒光品牌标记 +「知微 Acumen / HELP DIRECTORY」+ 出图时间；页脚：品牌与下一步提示。
- 指令以等宽代码胶囊呈现；正文 `text-wrap: pretty`，长词可断行；不使用图片之外的外部资源，无脚本。

## 验收

- Rust 单测 3 项：总览分区与石墨令牌、详情转义/指令/面板 chips、指令索引与搜索高亮/空态。
- `tests/v3_features.py` 61/61：真实 Chromium 出图 640×3=1920 宽、文件 >8KB、详情/搜索各自出图，关闭 `image_enabled` 后文字回退仍输出「指令索引」。
- 真实渲染样张见 `DATA_PLACEHOLDER`（本地验收目录生成，不入库）。
