# 迁移到 3.0

`acumen2 migrate` 同时支持 1.x（~/dev/acumen）与 2.x（~/dev/acumen2）源实例，自动识别：源目录含
`state/packages.json` 或 `data/acumen2.db` 走 2.x 流程，否则走 1.x 流程。源实例始终只读，任何失败都不会修改源。

## 2.x → 3.0

```sh
# 1. 预览（只读取，不写源；输出配置/包摘要、数据目录、各表条数、legacy 条数、空间与冲突）
acumen2 migrate --from ~/dev/acumen2 --plan --root ~/dev/acumen3

# 2. 切换前停止旧宿主（runit；并保留 down 标记防止重启后双实例消费）
sv down acumen2 && touch /data/data/com.termux/files/usr/var/service/acumen2/down

# 3. 应用计划（副本目标建议先演练；源已停止后也可用 --stop-old 由脚本 sv down acumen2）
acumen2 migrate --apply <计划ID> --root ~/dev/acumen3

# 4. 校验（目标配置/包入口摘要/各表条数/integrity_check/legacy 条数/数据目录/源完整性）
acumen2 migrate --verify --root ~/dev/acumen3
```

复制内容：`config.toml`（0600 原样复制，保留未知字段与凭据）；`packages/`、`resources/`、`trust/`；
`state/packages.json`、`state/catalog.json`、`state/tuf/`；`data/` 全部（`data/legacy/bot.db*` 同文件系统使用只读硬链接，
跨文件系统才复制；其余插件数据与 `acumen2.db*` 独立复制）。目标库用 3.0 schema 打开（新增 jobs 表，不改旧数据）。

幂等：同一计划再次 `--apply` 返回 `already_applied: true`，并重跑校验。

回退：

```sh
sv down acumen3
acumen2 migrate --rollback --root ~/dev/acumen3          # 若迁移后写入新消息/回执会拒绝
acumen2 migrate --rollback --force --root ~/dev/acumen3  # 先暂存到 backups/post-rollback2-<ts> 再恢复
# 或回退到 2.1.1 旧实例（旧目录未改动）：
rm -f /data/data/com.termux/files/usr/var/service/acumen2/down && sv up acumen2
```

## 1.x → 3.0

沿用 2.x 文档流程：`--plan` / `--apply <id> [--stop-old]` / `--verify` / `--rollback [--force]`。1.x 的
`data/bot.db` 通过 SQLite Backup API 生成一致快照 `data/legacy/bot.db`，各插件配置/数据复制到
`data/plugins/<功能>` 与 `data/legacy/<插件>`，配置逐项映射为 `[plugins.<名字>]`。

## 生产切换检查单（副本演练后再执行）

1. 停止旧服务 `sv down acumen2`，加 `down` 标记，确认无 acumen2 进程与遗留插件进程。
2. 对生产根执行 `--plan` → `--apply` 到新独立根 `~/dev/acumen3`（不修改 ~/dev/acumen2 与 ~/dev/acumen）。
3. `--verify`：配置前缀/包数/各表计数/integrity_check/legacy 条数/数据目录/源完整全部通过。
4. 安装 3.0 签名包 28 个（离线本地包或 v3 TUF 渠道），安装 3.0 控制台资源包，更新源改为 `/bot-updates/acumen-v3`。
5. 新 runit 服务 `acumen3`（run 里 `ACUMEN2_HOME=~/dev/acumen3`，exec release acumen2 serve --root ~/dev/acumen3），确认服务状态 runnable。
6. 线上核对：两条 Satori 连接 online/events_live、真实入站事件与回执增长、legacy 只读查询可用、`doctor` 通过、日志无 ERROR/WARN、后台任务可接收（不向真实群发测试消息）。
7. 回退：`sv down acumen3` 并确认无 acumen3 进程；移除 acumen2/down 后 `sv up acumen2`（2.1.1 旧实例数据仍在）。
   1.x 回退见旧文档（`acumen start`）。
