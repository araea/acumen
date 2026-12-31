# 知微 Acumen 12.21.0

## 群务回复卡片 · Lumen Folio 2030「治理簿册」
- 潜水清理 2.2.0：名单回复重构为原生 Folio 名录刊本（晨纸/夜墨、宋体群名、四格仪表带、分节卷号、首字名章名录行、记录说明与下一步提示块、朱砂印页脚），按 `rows_per_image` 自动分页并同时发送可复制文字；「潜水 踢」计划回复升级为移出计划卡（待确认胶囊、占比仪表带、范围提醒与确认方式）；移除 `screenshot` 权限与 Chromium 截图链路，出图失败自动回退文字。
- 入群欢迎 2.2.0：`欢迎` 状态、`欢迎 记录` 验证留档、`欢迎 记录 移出` 复核计划升级为原生 Folio 群务刊本卡片（状态卡/留档分页卡/复核计划卡），仍保留真实欢迎消息的模板、真 @ 与配图，所有卡片失败自动回退原文字回复。
- 共用 `acumen-cards` 2.2.0 新原语：`FolioShell`、`masthead_pill`、`footer_bar`、`finish_card`、`ledger_rows` 名录行，两插件与 OAI / AI 资讯共享同一品牌磁贴、令牌、审计与镜像管线。
- 设计契约与可验证产出见 `docs/GROUP_FOLIO_2030.md`；三方案实测择优宋体刊本；`verify_group_folio.py` 离屏校验单测、明暗 PNG 像素、HTML 镜像、审计 0 违规、变体与性能基准。

## 控制台 · 插件配置页/面板长文本自动换行
- 面板数组中的长模板、模型名、内部路径改为整行可换行文本块，不再使用 `nowrap` 胶囊顶出卡片；KV 行与值、标签胶囊、配置页卡片标题/说明统一 `overflow-wrap: anywhere` 与弹性换行。
- 新增 `scripts/verify_panel_wrap.mjs` 回归检查（360px 窄屏下配置卡片与声明式面板所有文本不溢出卡片、无裁切）。

## 发布与验证
- host 12.21.0 / cards 2.2.0 / lurker 2.2.0 / welcome 2.2.0。
- 验证：`cargo test -p acumen-cards --lib`、`-p acumen-lurker`、`-p acumen-welcome`；`python3 scripts/verify_group_folio.py`；`node scripts/verify_panel_wrap.mjs`；`scripts/verify_console_design.py`。
