# 长期记忆检索（3.11.0）

3.11.0 给 300 万条级别的群聊历史装了「即时全文检索 + 长期回忆」：宿主在后台把消息库分词建成独立的 FTS5 索引，控制台有了新的「记忆」页，CLI 可搜可重建，oai 智能体多了 history_search 工具，ambient 发言前会自动翻出更早的旧事。

## 组成

- **宿主索引（`crates/host/src/search.rs`）**：独立库 `data/search.db`（WAL）。FTS5 表 `msg_fts` 以 `messages.id` 为 rowid、**只存 jieba `cut_for_search` 分词后的 `tokens`**；原文 `plain`、发送者与会话名、平台/账号/会话/群/成员、时间、消息类型位（图片/动图/语音/视频/表情/回复/@）放在普通表 `docs`（主键回表，会话/成员/时间与各类型部分索引）；普通表 `groups` / `users` 维护会话与成员计数用于筛选下拉。
- **增量同步**：后台任务 `search::index_loop` 在启动约 0.35s 后开始按 id 高水位每批 1000 条追平（事务提交，批间让出 CPU），空闲时等通知或 2.5s 轮询；新消息入库提交后立即唤醒。旧的导入消息在首次启动时自动补齐；索引写连接与读连接分离，搜索/状态不会读到未提交批次。首建 300 万行期间只在 `docs` 主键与 FTS 上写入，追平后再一次性建立二级索引（避免逐行维护 B 树拖慢首建）。
- **查询**：jieba 切词 + 末词前缀（边打边搜）；去掉单字虚词避免 AND 被常见字拖垮；多词先 AND，零结果且是 2–3 个两字以上实词时自动放宽为 OR 并在结果里标注 `relaxed`；也支持显式 `mode=any`（长期回忆使用）。FTS 只取 rowid + BM25 排名（不在 FTS 表里连带物化原文），再按主键回表 `docs` 并应用筛选；带筛选候选不足一页时逐级放宽候选数，仍不足则回退到限定范围的 `plain LIKE`（走筛选索引与类型部分索引，结果完整），从而避免「高频词+窄筛选」缺结果。候选在 Rust 侧按原文精确包含整句加权并做片段高亮（返回结构化 pieces，不返回 HTML）。
- **健壮性**：schema 版本不匹配自动重建；`search.db` 损坏不会阻止宿主启动（移走隔离后重建一次）；源消息库重置/截断时自动清空索引重来；离线可 `acumen history index --rebuild`。
- **零外部调用**：分词、索引、搜索全在本机，不调用任何模型或网络，不产生额外 API 费用。

## 作用域与隐私

- 控制台/CLI 属于本机实例所有者通道，可搜索全部会话（仍只监听回环并用本地口令鉴权）。
- 插件服务 `history_search` 需要包声明 `history_read` 权限；宿主强制绑定授权：群授权只能搜本群，私聊授权只能搜本对话（`private:` 与裸账号视为同一会话），并绑定调用账号的 `login_id`；调用方显式传其他群/会话会被拒绝为 `cross_scope_denied`；只有宿主 init 级无范围授权才允许全局搜索。
- 搜索只读消息正文与元数据，不读取凭据；索引是派生数据，删除 `data/search.db` 会由后台任务按源消息自动重建（不删除原消息）。

## 控制台「记忆」

底栏新增「记忆」（第六项），抽屉新增「记忆与搜索」。页面由 `renderMemory` 等函数实现，M3E 石墨风格：

- 顶部大搜索框（16px 输入、44px 清空按钮、自动防抖）；`/` 聚焦，`↑/↓` 在结果间选择，`Enter` 展开上下文，`Esc` 收起或清空。
- 四个筛选：会话（最多前 500 个按消息量排序，私人会话显示为「私聊 ID」）、成员（先选会话后可筛，显示计数）、类型（纯文字/带图片/带语音/带视频/带回复/带 @）、时间（不限/近 7 天/近 30 天/近一年/自定义日期，日期按北京时间整天计算）；有筛选时显示摘要与「清除筛选」。
- 结果：紧凑卡片（发送者首字头像、发送者、会话名、北京时间、命中高亮片段、平台与类型小标签）；`加载更多` 分页；无结果/虚词/出错都有明确说明与重试；正在整理索引时显示进度条与已索引条数并自动轮询，整理完成后自动刷新当前结果。
- 点开任意结果就在原地展开前后各 12 条上下文（直达主消息库，包含无文字的图片/语音消息占位），命中消息高亮并带左侧主色标记；再点或点「收起」折叠。
- 深色/浅色、390px 手机到 1280px 桌面、大字号均验证无横向溢出；真实 Chromium 回归 `scripts/ui_memory_e2e.mjs`（20 项）与样张 `docs/screenshots/memory-*.png`。

接口（均需控制台口令）：

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/api/search?q=&channel=&user=&kind=&since=&until=&limit=&offset=&platform=` | 全文搜索；`since`/`until` 为 Unix 秒（until 不含）；返回 `results`、`has_more`、`relaxed`、`elapsed_ms`、`index` |
| GET | `/api/search/status` | 索引状态：`indexed_rows`、`high_water`、`source_max_id`、`pending_estimate`、`building`、`ready`、`size_bytes`、`updated_at` |
| GET | `/api/search/facets?channel_id=` | 会话列表（最多 500，按条数降序）；给 `channel_id` 时返回该会话成员（最多 120） |
| GET | `/api/search/context?id=&before=12&after=12` | 命中消息前后的上下文（`before`/`after` 上限 30） |
| POST | `/api/search/sync` | 唤醒后台索引任务（非阻塞） |

## CLI

```sh
acumen history search 关键词 [--group 群号] [--user 成员ID] [--channel 会话ID] [--platform red|wechat] \
  [--since 2026-12-01] [--until 2026-12-25] [--kind image|voice|video|reply|mention|text] [--limit 20] [--offset 0] [--json]
acumen history index [--rebuild] [--root <实例>]
```

- `search` 默认输出人读列表（北京时间、会话、发送者、高亮片段；终端且未设 `NO_COLOR` 时用青色标出命中）与耗时/索引条数；`--json` 输出与 API 相同结构。日期按北京时间整天解析，`--until 2026-12-25` 含当天；`--since` 之前会先同步增量。
- `index` 离线增量/重建索引并输出 JSON 统计（`scanned/indexed/indexed_rows/high_water/size_bytes/seconds`）。宿主运行时也可执行（SQLite 事务串行）。

## 插件接入

- **oai 1.8.0**：智能体全量档新增 `history_search` 工具（全量+管理员房间与 ambient 工具循环均可用）：参数 `query`（必填）、`user_id`、`kind`、`since/until`（北京时间字符串）、`hours`、`limit`；返回转录行与结构化结果（含 message_id 便于继续 satori_read）。工具作用域仍受当前群/私聊授权约束，显式越权参数会被宿主拒绝。
- **ambient 1.6.0**：新增配置 `recall_enabled`（默认 true）、`recall_max`（默认 3，0 关闭）、`recall_older_minutes`（默认 60，只回忆早于此时间且早于当前上下文窗口的消息）。每次发言前用触发消息/最近用户消息去宿主索引做一次 `mode=any` 的检索（排除机器人自己与最近窗口），命中才在系统提示中加入「更早以前的群聊回忆」段落，查不到或索引未就绪静默跳过、不影响正常搭话。可用「角色与记录」面板与配置中心调整。

## 验收与证据

- `tests/memory_search.py`：37 项——鉴权、后台索引、AND/OR/前缀/大小写、15 类筛选、分页、空态、上下文（含纯图片占位）、会话/成员分面、热查询延迟、CLI JSON/人读/索引、真实 Chromium 20 项（打开、搜索、筛选联动与清除、上下文展开/收起、键盘 ArrowDown/Enter/Esc、加载更多、空态与清空、自定义日期、深色/桌面/360px 无溢出、零 JS 异常）、离线 `--rebuild`。
- `tests/memory_recall.py`：7 项——ambient 发言自动回忆注入、本群/私聊不泄漏、oai `history_search` 工具经 ambient 工具循环返回本群结果、显式跨群被宿主拒绝且不泄漏。
- 证据：`docs/memory-search-results.json`、`docs/memory-recall-results.json`、`docs/memory-ui-results.json`、`docs/screenshots/memory-*.png`、`docs/memory-bench.json`、`docs/production-3.11.0.json`。

## 基准（生产 3,057,262 条消息，同机 Android Termux，`docs/memory-bench.json`）

- 索引规模：3.11.1 schema v2 全量首建约 4 分 40 秒（后台完成，期间双 Satori 正常收发，不影响聊天）；索引 3,017,594 条有文字消息、`data/search.db` 约 1.17 GiB；重启复用无需重建。
- 基线（`sqlite3` 直接 `LIKE '%词%'` 于全部消息）：计数 3.69–3.91 s、取最新 20 条 3.58–3.84 s（`今天` 14161 命中 / `群聊` 5309 / `服务器` 3974）。
- 3.11.1 生产实测（每词 5 轮，经本地控制台 API，键盘前已预热）：中位 **12.56 ms**（`今天` 26.7 ms、`群聊` 10.8 ms、`表情` 94.9 ms/最慢 259 ms、`服务器` 15.0 ms、`猫猫` 12.6 ms、空结果 1.1 ms、`服务器 迁移` 2.8 ms、`今天 天气` 4.4 ms）；相对 LIKE 取最新 20 条中位 **3,762.2 ms → 299.5×**。
- 筛选：会话「1097295981」+`猫猫` 161 ms 返回完整 6 条（与 SQLite 计数一致）、会话+`表情` 162 ms、类型图片+`表情` 137 ms、近 7 天+`表情` 46 ms。首查冷页缓存（刚重启）约 0.2–0.5 s，随后稳定在毫秒级。
- 3.11.0 曾用 FTS 单表存原文导致高频词 3.7 s 的退化，3.11.1 已按上节拆分并复测；证据 `docs/memory-bench.json`、`docs/production-3.11.1.json`、`docs/prod-ui-results.json`。

## 边界与下一步

- 中文召回基于 jieba 词粒度 + 末词前缀，极少数跨词素的任意两字子串可能搜不到（换更短词或单字可覆盖大部分情况）；单字虚词（的/了/不/我 等）不参与检索以免淹没结果。
- 索引只覆盖消息文本，不包含图片 OCR、语音转写或媒体内容；类型位来自入库时的派生列（历史导入的旧消息在无附件元数据的部分无法区分）。`hist:/legacy:` 历史消息可搜索正文与发送者，但没有艾特/回复目标与禁言记录。
- 索引是派生数据，默认随实例数据目录存在，不单独备份；母库重建后自动重来。配置/版本升级不需要重跑索引（schema 未变）。
- 当前只在隔离端到端 + 真实 Chromium + 生产只读查询验证；没有向真实群发写动作来“制造”历史回忆；生产实际图片/语音/工具流量较少，视觉与媒体标签仍是既有模块。
