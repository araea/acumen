# 历史消息承接（history）

历史库 `data/legacy/bot.db` 的只读查询、导入与归档由 `acumen history` 命令维护。旧版实例迁移向导与迁移命令已经移除；当前版本只保留历史数据承接与 `hist:` / `legacy:` 历史消息读取能力。

## 历史库命令

```sh
acumen history status --root ~/acumen
acumen history query --root ~/acumen --account <platform>:<self_id> [--keyword 词] [--limit 50]
acumen history import --root ~/acumen --archive-after   # 导入 + 自动核验 + 归档原文件
acumen history verify --root ~/acumen
acumen history archive --root ~/acumen                  # 单独归档（未通过核验会拒绝）
```

## 数据口径

- 历史库通过 SQLite Backup API 一致快照读取，`history import` 全量导入 `data/acumen.db` 的 `messages`（`event_id = hist:<platform>:<self_id>:<id>` 幂等；按 `(login_id, message_id)` 跳过原生已覆盖的交界行，不双算），并写北京时间 `daily_stats`。
- 核验通过后原 `bot.db` 归档到 `backups/history-archive/`；归档后 `status/query/verify` 自动定位归档副本。
- `stats` 读取 `messages`（北京时间）且不双算；`hist:` 与 `legacy:` 前缀的历史消息可继续在记忆搜索与长期检索中读取。
