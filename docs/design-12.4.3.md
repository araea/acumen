# 知微 12.4.3 设计记录：媒体发送自动重试的文件保留、重试单飞与失败原因可解释

> 范围：宿主自动重试链路（`crates/host/src/receipts/reconcile.rs`）、控制台失败回执原因分类（`res/console-src/src/domain/receipts.js` → `res/console/`）、隔离端到端回归（`tests/receipts.py`）与发布/生产验证。

## 1. 现场与根因

生产回执 `rc-07133239a59730390012`（2026-12-29 21:40:54，`video_parse` / QQ / 视频 `BV1a8SLzrE9Y`，12.9 MiB）的审计轨迹：

1. `created`：`send_file` 调用宿主，上传成功后 `message.create` 返回 `HTTP 503 session_stabilizing`（QQ 会话稳定中，约 28s 后重试，`retry_class=safe_after_delay`）。
2. `retry_scheduled`：`settle_send_error` → `schedule_retry` 把 `RetryPayload{kind:"file", file.rel:"jobs/job-7a84eefb119db994/direct.mp4"}` 写入回执，`next_reconcile = now + 28s`，并向插件返回 `status=pending` 的回执。
3. 插件收到返回后：`video_parse` 的 `take_one` 作用域结束，`Scratch::drop` 立即 `remove_dir_all(jobs/job-7a84eefb119db994)`；发送日志照常记「已取片」。
4. 21:41:23 自动重试触发：`process_retry_batch` 去插件数据目录 `canonicalize` 原文件失败，回执落为 `failed`，detail=`自动重试时文件已不存在：No such file or directory (os error 2)`。
5. 控制台 `receiptReason` 没有该文案的规则，落入兜底「发送失败 · 这次发送平台明确返回了失败」——但平台收到的是首次临时 503，补发阶段根本没有再联系平台；建议「再核对一次或忽略」也无法解释真实原因。

**影响面**：所有 `send_file` 类发送（视频解析、网页截图、统计/词云卡片、OAI 生成图等）只要首次失败被宿主安排自动重试，且插件在 `send_file` 返回后清理临时文件，都会以同样方式失败。

**次生问题**：`retry_loop` 每秒查询一次到期 pending 回执，`process_retry_batch` 没有单飞保护。媒体上传耗时超过 1 秒时，下一轮 tick 会再次捞到同一条回执并并发提交，存在重复发送风险（幂等键只在适配器支持时兜底）。

## 2. 方案对比与选择

| 方案 | 做法 | 结论 |
|---|---|---|
| A. 插件保留临时文件到终态 | 插件等待重试结果再清理，或宿主回调后清理 | 要改所有 `send_file` 插件并发布 TUF；插件崩溃/重启仍会丢文件；跨进程生命周期无法感知 |
| B. 重试复用已上传资源句柄 | `RetryPayload` 保存 upload 返回的 `internal:` URI，重试只调 `message.create` | 句柄 TTL/重启语义由适配器与平台决定，且上传阶段失败时没有句柄，不通用 |
| **C. 宿主重试区快照（采用）** | `schedule_retry` 在返回插件前把文件复制到 `<data>/retry-spool/<receipt_id>/payload`，重试优先读副本 | 对所有插件零改动、跨宿主重启持久、与插件清理无竞态；磁盘成本只在失败重试窗口内多一份文件 |

- **竞态消除**：复制发生在 `settle_send_error` → `schedule_retry` 内部，此时 `send_file` 尚未返回插件；插件的 `Scratch` 只能在收到返回后清理，因此复制先于删除。
- **原子写入**：同目录先写 `payload.tmp-<pid>-<ms>` 再 `rename` 为 `payload`；重试区根目录与回执目录均收紧到 `0700`；失败时清理临时文件。
- **向后兼容**：`RetryFile` 新增 `#[serde(default)] spool_rel`。升级前已入队的旧 payload 该字段为空，自动回退到插件数据目录读取原路径（单测 `retry_file_deserializes_legacy_payload_without_spool_rel`）。
- **尽早失败**：安排重试时若原文件已不存在 / 为空 / 越界 / 复制失败，不再空等 28s 后才失败，而是当场以可解释 reason 落 `failed`（`自动重试时文件已不存在…` 或 `自动重试前保存文件失败…`），插件也会立刻得知发送失败。
- **回收**：
  - `mark` 与 `mark_confirmed_by_reconcile` 在状态落定（`outbox.mark_status` 会清空 `retry_payload`）后立即删除该回执的重试区目录；
  - `retry_loop` 在第 1 个 tick 与每 30 个 tick（约 30s）执行 `sweep_retry_spool`：遍历 `retry-spool/*`，跳过 5 分钟宽限内的目录（避免与仍在读取文件的重试上传竞态），其余核对 `receipts` 是否仍 `status='pending' AND dismissed_at=0 AND retry_payload != ''`，不再等待即删除，覆盖忽略、对账终态与历史孤儿；
  - 上传读取使用标准文件句柄，即使极端情况下被清扫，已打开的 inode 仍可继续读取。
- **重试单飞**：`process_retry_batch` 入口先 `reconcile_gate().acquire_many(&[rid])`，拿到票据后再读取回执复核 `status=pending` / `dismissed_at=0` / `retry_pending=true`。慢上传期间后续 tick 的重复任务会在票据队列等待，拿票后看到状态已落定即直接返回，不会重复提交。

## 3. 控制台失败原因

`receiptReason`（`res/console-src/src/domain/receipts.js`）在既有规则之前新增三类：

| key | 标签 | 匹配 | 解释与建议 |
|---|---|---|---|
| `retry_aborted` | 自动重试未能完成 | `自动重试时文件已不存在 / 载荷损坏 / 缺少文件信息 / 路径越界 / 原文件为空`、`自动重试前保存文件失败` | 首次只是临时失败；宿主自动补发时依赖的本地临时文件或重试数据已不可用，没有再发给平台。新版本由宿主重试区保存副本并在终态回收；旧记录可忽略或重新触发 |
| `retry_upload` | 自动重试上传失败 | `自动重试(时)?上传文件失败` | 平台临时失败后，自动补发时重新上传媒体失败；展开技术详情查看原因 |
| `retry_exhausted` | 自动重试已用尽 | `自动重试 \d+ 次后仍未发出` | 平台持续临时不可用，多次自动重试仍未发出，已停止重试 |

规则位于 `session_stabilizing` / HTTP 5xx 之前，因此「自动重试 5 次后仍未发出：…session_stabilizing…」会归类到「自动重试已用尽」，而单次 503 仍显示「连接短暂不稳定」。升级后生产已有的 `rc-07133239a59730390012` 无需数据迁移即可显示为「自动重试未能完成」。

## 4. 改动清单

- `crates/host/src/receipts/reconcile.rs`：`RetryFile.spool_rel`、`RETRY_SPOOL_DIR`、`RETRY_SPOOL_GRACE_MS`、`spool_retry_file` / `resolve_retry_file` / `remove_retry_spool_entry` / `sweep_retry_spool`；`schedule_retry` 与 `settle_send_error` 改 `async` 并在 3 处调用点 `.await`；`process_retry_batch` 使用重试区解析与单飞票据；`mark` / `mark_confirmed_by_reconcile` 回收；`retry_loop` 周期清扫；新增旧 payload 反序列化与目录名安全单测。
- `res/console-src/src/domain/receipts.js`：新增三类原因；重建 `res/console/`（`app.js` 412,252 B / gz 122,172 B、`console.css` 111,295 B、`theme.js` 9,398 B、`sw.js` 1,739 B、`index.html` 16,459 B）。
- `tests/receipts.py`：新增 `retry.file_send_survives_plugin_scratch_cleanup`。
- 版本 12.4.3：`crates/host/Cargo.toml`、`Cargo.lock`、`install.sh`、`docs/release-meta.json`、`tests/ui_v12.py`；插件包与 TUF v59（408 目标）不变。

## 5. 验证

- **新增隔离回归**（真实 `video_parse` + mock-satori，离屏）：注入 1 次 `stabilizing` 503 → 发送 B 站视频链接 `BV1RTRYA0001` → 首次发送入 `pending` 自动重试，`video_parse` 的 `Scratch` 在 `send_file` 返回后立即删除 `jobs/job-*` → 约 1s 后宿主从重试区读取副本重新上传并补发成功。断言：回执 `status=sent`、`retry_attempts=1`、该会话仅 1 条回执、mock outbox 恰有 1 条 `<video>`、`data/retry-spool` 已回收该回执目录、插件 `jobs` 目录为空。修复前该用例稳定失败并复现「自动重试时文件已不存在：No such file or directory (os error 2)」。
- `python3 tests/receipts.py` **30/30**（`docs/receipts-results.json`）；`cargo test --locked --offline -p acumen-host` **30 passed / 0 failed / 6 ignored**；`cargo clippy -p acumen-host --all-targets -- -D warnings` 与 `cargo fmt --all -- --check` 通过。
- `python3 tests/console.py` 全过（`ui.overlay_e2e_all` **89/89**、`ui.v12_audit_all` **125/125**）；`tests/ui_v12.py` **19/19**。
- 云端核验 **43/43**（`docs/cloud-verify-12.4.3.json`，含新增 `console_app_js_retry_reason` 确认新原因进入发布产物）；生产只读巡检 **37/37**（`docs/prod-ui-results-12.4.3.json`）。

## 6. 回退

- 生产：恢复 `~/acumen/backups/architecture-upgrade-20261229T141006Z` 内 `acumen.previous` 与 `console.previous` 到 `~/acumen/bin/acumen`、`~/acumen/resources/console` 后 `SVDIR=/data/data/com.termux/files/usr/var/service sv restart acumen`；或使用完整快照 `~/dev/backups/acumen-pre-12.4.3-20261229-141005`。
- 云端：保留 `console/12.4.2`、`core/12.4.2` 与 TUF v59 metadata，`latest.json` 回指 12.4.2 即可；重试区（`~/acumen/data/retry-spool`）为新增目录，回退旧宿主后可安全删除。
