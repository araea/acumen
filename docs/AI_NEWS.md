# AI 资讯（ai_news 1.2.0）

实现：`crates/plugins/ai-news/`（`src/{main,aihot,card,cfg}.rs`、`res/cards/{tokens,m3e,news}.css`）。全部推送场景统一出石墨原色 M3E 卡片图，延续 V1 阅读版式与纸张层次：608 CSS px 版心、根字号 20px、三级字阶、序号胶囊、评分与来源时间、主色分隔线、栏目竖条与快讯列表；按北京时间 07–19 日读、其余夜读或显式 light/dark。

## 卡片类型

- **items 类**（实时速报、`ai资讯`/`ai搜索`、精选速递、RSS digest、手动 digest_now）：按 `card_max_items`（1–20，默认 6，兼容 `image_max_items`）自然分页，右上角显示「1/N 页」角标、序号跨页连续，不丢条目；出图成功不补发等价长文。
- **文档类**（日报/周报/月报）：结构化解析 AIHOT JSON（sections/blocks、lead/headline/overview、periodStart/End、flashes），按 `daily_max_blocks`（默认 12）与 `period_max_items`（默认 18）各栏目轮流取并去重，按 `card_max_items` 分页，续页栏目标题带「（续）」。
- **榜单类**（`ai模型榜`/`ai价格榜`/`ai热点`）：解析 Markdown 榜与热点故事详情，前三名胶囊与表格、`leaderboard_max_items` / `leaderboard_cache_minutes`、热点榜与名次详情卡。
- **额度重置**（`resets_enabled` / `reset_check_minutes`）：状态胶囊卡，按静默窗口与排期去重。
- PNG 输出，`card_scale` 默认 3.0（兼容 `image_scale`），`out/cards` 保留最新 20 张；`image_enabled=false`、`card_enabled=false` 或出图失败时回退 ≤3000 字要点分段或超阈值的合并转发（`forward_threshold_chars` / `forward_node_chars`），不刷长文墙；`send_unknown` 绝不重发。去重按目标隔离（修复多群只第一群收到）；`aihot_enabled` 显式 false 严格不拉取；`poll_now/digest_now/run_slot_now/reset_seen` 均要求确认（WebUI 自动弹确认框并携带 manifest `confirm`）。

## 配置与指令

58 项配置全部真读（定时档时间、每日/周期块数、卡片主题/倍率/分页、静默窗口、转发阈值、重试间隔、重置检查等），重复旧键从 schema 移除但代码保留回退。`targets` 为单源（聊天 `ai推送` 与 WebUI 保存均写 `config.toml`；旧 KV `custom_targets` 经后台 job 一次性迁移合并，不在 `on_init` 同步调 `self_config_update` 避免自锁）。`group_preferences` 接入（KV prefs > `group_preferences` > 全局）。13 条指令均有参数说明、示例与 detail。引用本插件 30 天内卡片才按序号取链接，引用其它消息完全静默。

## 验收

`tests/ai_news.py` 37/37、`tests/ai_news_cards.py` 77/77。独立实验室实跑 `ai资讯/ai日报/ai热点/ai价格榜/ai重置` 五场景均只发 `<img ... name="ai-news*.png"/>`（65–69 字符，无伴随长文），群落点 `channel.type=0` 正确。
