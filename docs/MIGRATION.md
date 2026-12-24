# 迁移到 3.7.0 与历史消息承接

3.7.0 支持命令行一键迁移和 Web 控制台向导，自动识别两种旧实例：**旧单体实例**（`data/bot.db`）与**上一代插件包实例**（`state/packages.json` 或 `data/acumen2.db`）。源实例始终只读，旧的 `state/migration.json` / `state/migration2.json` 继续可读。

## 一条命令迁移

```sh
acumen migrate --from ~/dev/acumen2 --dry-run     # 只读预检
acumen migrate --from ~/dev/acumen2 --auto        # 预检→迁移→核验，失败自动回滚（退出码 2）
acumen migrate --from ~/dev/acumen2 --auto --to ~/dev/acumen-new --stop-old
acumen migrate --plan\|--apply <计划ID>\|--verify\|--rollback [--force]
```

## Web 迁移向导（控制台「迁移与核验」）

1. 「扫描本机旧实例」列出候选（标签、大小、运行中、当前实例只读）；也可手填旧实例目录；可先指定新实例目录（留空默认 `~/acumen-v3-new`）。
2. 「生成大白话预检」：列出将迁移的插件功能与内化模块、数据目录、历史消息条数、目标转换、磁盘估算、冲突/缺失项，可展开逐项明细。
3. 勾选是否停止旧进程，输入「开始迁移」点「开始迁移并核验」。网页向导只迁移到**新目录**不覆盖当前运行实例，核验通过后给出切换命令。
4. 输入「确认回滚」点「一键回滚」可撤回迁移，旧实例不受影响。

## 目标转换与数据

- 推送目标统一为 `平台:group:ID` / `平台:private:ID`（QQ `red`，微信 `wechat`；`wxid_`/`gh_` 自动微信私聊，`@chatroom` 微信群，`user:ID` 归一私聊，可 `|login_id` 绑定账号）。QQ 私聊线网必须带 `private:`，微信私聊裸 talker，防止私聊错投成群。
- `anti_recall` 写入 `targets` 并清空旧单值 `target`，`ignore_users` 并入 `exclude_users`；`ai_news` 的 `groups/private_users/targets/target` 合并去重进 `targets`；`stats` 规范化 `target/targets`（为空可承接 `channels.stats.white`）；其余插件配置保留并在预检提示核对。内置系统模块不写入插件表（原文保存在 `old_config.toml`），已清 `legacy_bots_raw` / `legacy_migration`。
- **历史库导入**：旧 `data/bot.db` 通过 SQLite Backup API 一致快照，`history import` 全量导入目标 `data/acumen.db` 的 `messages`（`event_id = hist:<platform>:<self_id>:<id>` 幂等；按 `(login_id, message_id)` 跳过原生已覆盖的交界行，不双算），并写北京时间 `daily_stats`；核验通过后原 `bot.db` 归档到 `backups/history-archive/`。上一代 `data/acumen2.db` 迁移后落为 `data/acumen.db`；源 `state/tuf` 不复制。
- 每次应用前生成唯一 `pre-migration-*` / `pre-migration2-*` 备份；先写 `applying`，失败写 `apply_failed` 可回滚；回滚支持 `applying/apply_failed/applied`；已应用迁移后若写入原生新消息，回滚默认拒绝覆盖（`--force` 先暂存再恢复）。

## 历史库单独承接（生产）

```sh
acumen history status --root ~/dev/acumen3
acumen history import --root ~/dev/acumen3 --archive-after   # 导入 + 自动核验 + 归档原文件
acumen history verify --root ~/dev/acumen3
acumen history archive --root ~/dev/acumen3                  # 单独归档（未通过核验会拒绝）
```

300 万行实测：全量导入 208 秒（14,438 行/秒），私聊 `group_id` 为空、QQ 私聊带 `private:`、微信私聊裸 ID；归档后 `status/query/verify` 自动定位归档副本，`stats` 读 `messages`（北京时间）毫秒级且不双算。

## 生产切换清单

1. 备份现网（`config.toml`、SQLite 一致性备份、`state/`、`resources/`、`trust/`、runit 脚本与宿主二进制）到 `~/dev/backups/`。
2. 升级宿主 3.7.0、控制台资源 3.7.0 与 26 个升版插件（其余 2 个可沿用原版本）。
3. 线上只读核对 `doctor`、`config validate`、`migrate --verify`、双 Satori online/events_live、`worker_errors=[]`、回执与日志。
4. `history status` → `history import --archive-after`，核对导入行数、私聊口径、`daily_stats` 合计与 `stats` 耗时。
5. 回退：停服恢复备份目录与旧二进制 / `packages.json`；归档 `bot.db` 位于 `backups/history-archive/`。
