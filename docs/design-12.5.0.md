# 知微 12.5.0 设计记录：OAI 房间对话「正在处理」表情回归与可靠终态收尾

> 范围：宿主任务生命周期（`crates/host/src/jobs.rs`、`runtime.rs`）、SDK 回调解约（`crates/sdk`）、OAI 插件（`crates/plugins/oai`）、mock-satori 表情接口与隔离端到端回归（`tests/jobs.py`）。

## 1. 现场与根因

历史版本（acumen 1.63.x）在 OAI 房间对话开始时用 `set_msg_emoji_like` 给触发消息贴 QQ 表情 `124`（正在处理），回复结束揭掉。V3 架构重写（3.4.0 删除 legacy 源码、OAI 重写为宿主后台任务）后该逻辑没有迁移：`crates/plugins/oai` 全仓已无 `working` 状态表情实现，房间对话期间没有任何处理中提示。

V3 的难点在于房间对话是宿主托管的持久化后台任务：

- 任务会排队、重试、被新消息 `replace` 取消、被用户 `<房间名>!` 取消、因插件禁用/换代/卸载过期、宿主强杀后重启重试；
- 任务取消后，绑定 `job_id` 的调用授权会被宿主 `require_grant` 拒绝（`job_cancelled` / `job_expired`），插件无法再用它清理运行期留下的临时状态；
- 取消时宿主不等插件当前任务体返回就回收 worker，异步通知也可能赶在进程退出前被丢弃。

## 2. 方案对比与选择

| 方案 | 做法 | 结论 |
|---|---|---|
| A. 仅任务体内贴/揭 | 任务开始 `reaction.create`，结束 `reaction.delete` | 取消/过期/禁用时授权已失效，表情永久残留；旧版正是这个局限 |
| B. 宿主终态直接调适配器撤表情 | 宿主识别 oai 载荷并调用 `reaction.delete` | 宿主耦合插件语义；无法覆盖旧任务/插件自定义状态 |
| **C. 宿主终态干净授权 + 插件同步回调（采用）** | 任务进入终态时宿主签发不含 `job_id`、保留同一登录/频道范围的新短时 token，调用插件 `job_finished`；插件按任务 id 查登记并撤销表情 | 授权边界不扩大（仍限原会话/账号），插件语义留在插件；宿主等待回调完成再停排空 worker，同步可靠 |

- **同步可等待**：SDK 6.2.0 的 `Plugin` trait 新增默认空实现 `async fn on_job_finished(&self, ctx, job: Value)`；宿主用 `worker.call("job_finished", ...)` 等待返回。旧版插件/SDK 返回 `unknown method`，宿主静默忽略，向后兼容；无需提升协议版本。
- **授权干净**：`build_job_grant` 抽出统一构造，回调 grant 的 `job_id=None`、`deadline_at_ms=0`，`require_grant` 的取消/过期检查自然放行，同时继续校验 worker 代际、会话纪元、频道与群范围；令牌 10s 调用结束后立即 revoke。
- **排空竞态**：`Supervisor` 新增 `hooks_inflight` 计数；`spawn_job_finished_hook` 在 spawn 前同步 `hook_begin()`，任务结束（含错误返回）Drop 时 `hook_end()`；`drain_and_stop` 先 `wait_hooks(8s)` 再回收 worker。禁用/卸载/换代的 `expire_feature_jobs` 在 `begin_drain` 后立即取消任务，回调会优先交给仍在运行的当前 worker 或 `retiring` 旧代（`worker_for_feature`），不把已禁用插件重新拉起。
- **崩溃恢复**：`recover_stale` 失败终态改走 `finish_job`（触发回调）；恢复重试的任务在下次 `on_job` 重新登记并再贴（幂等）后在终态清理。插件把在途任务登记持久化到 `working_reactions.json`（0600、tmp+rename、30 分钟 TTL、最多 512 条），工作进程重启后回调仍能查到目标消息。
- **无残留竞态**：插件把贴/揭表情按 `(channel, message, emoji)` 串行（`Weak` 引用的互斥锁表）。`on_job` 先取得该消息的锁再 `spawn` 贴表情任务，模型调用零等待；随后任何揭表情（任务内或宿主回调）必然排在贴完成之后，即使任务刚开始就被取消也不会出现「先揭后贴」。
- **正常路径零额外往返**：任务内 `Ok` 或不再重试的 `Err` 结束时先 `reaction.delete` 并删除登记，随后宿主回调查不到登记直接返回，不会重复撤表情；仅取消/失败重试耗尽等由回调兜底。
- **边界**：仅 QQ 平台（`red`/`qq`）、群聊、非 `manual_self`、且触发消息/频道非空才在载荷写入 `working_reaction`；私聊、微信、号主客户端手发消息不贴。

## 3. 改动清单

- `crates/host/src/jobs.rs`：`finish_job` 更新成功即触发 `spawn_job_finished_hook`；`cancel_job` 对已开始任务触发；`recover_stale` 失败终态改走 `finish_job`；新增 `build_job_grant` 与回调 `frame`/调用逻辑。
- `crates/host/src/runtime.rs`：`Supervisor::hooks_inflight`、`hook_begin/hook_end/wait_hooks`、`worker_for_feature`（含 retiring 旧代）；`drain_and_stop` 等待收尾回调。
- `crates/sdk/src/lib.rs` + `runtime.rs`：`Plugin::on_job_finished` 默认空实现；`handle_request` 新增 `job_finished` 方法。
- `crates/plugins/oai/src/main.rs`：`WORKING_EMOJI=124`、`reactable`、`working_reaction_from_payload`、`working_reactions.json` 登记（0600 原子写、TTL/LRU）、按消息互斥锁、`on_job` 并发贴表情与终态清理、`on_job_finished` 回调兜底、载荷 `working_reaction`；3 条单测。
- `crates/mock-satori/src/main.rs`：声明 `reaction.create/delete/list`，记录 `reactions` 调用序列并在 `/mock/state` 暴露，供隔离端到端断言。
- `tests/jobs.py`：新增 12 项表情生命周期断言（正常回复、慢模型运行中、停止取消、打断替换、宿主 SIGKILL 重启恢复、插件禁用、号主手发不贴）。
- 版本：宿主/控制台 `12.5.0`、oai `2.3.0`、SDK `6.2.0`（proto 3.10.0 不变）；其余 28 个插件包字节不变（沿用 12.4.3 矩阵）。

## 4. 验证

- `cargo test --locked --offline -p acumen-host -p acumen-oai -p acumen-sdk`：host 30 passed / 6 ignored、oai 25 passed、sdk 4 passed；`cargo clippy ... -D warnings` 与 `cargo fmt --all -- --check` 通过。
- `python3 tests/jobs.py`（隔离 mock-satori + 本地模型，debug 二进制）：全部通过（见 `docs/slow-model-results.json`），含贴/揭 create→delete 顺序、取消即时揭、替换旧消息揭、重启恢复后揭、禁用排空仍揭、手发无表情。
- `tests/oai_ext.py` 23/23、`tests/e2e.py` 46/46、`tests/config_truth.py` 17/17 通过。

## 5. 生产事故根因与同房间跨会话隔离（12.5.0 一并修复）

用户在 A 群（180956301）发 `~nnn 2026年快要结束了，请给我写一封信吧…` 后迟迟没有回复。查生产 `jobs` 表：

- `job-ff3a40d66b1bcfe4`（01:09:23 创建，01:10:06 被 `replaced`）与 `job-7dcdb9d15027de8d`（01:10:06 创建，01:12:51 被 `replaced`）都是同一封长信请求，均因模型 `thinking=max` + 全量工具尚未跑完；
- 01:12:51 用户在 B 群（1126269891）发 `～nnn 在吗`，03s 后即完成；它的提交触发 `submit_job(replace=true)`，替换键是 `oai:room:nnn:public`——公开房间忽略群的全局键，于是把 A 群仍在生成的长信任务 `cancel_job(..., "replaced")` 掉了；
- 两条长信任务均 `status=cancelled, error=replaced`，因此没有发送任何回复；消息为 `~` 临时对话（`temp_mode=true`）也不写房间历史。

**修复**：`room_job_key` 纳入 `平台 + 登录账号 + 频道/会话`（私聊再区分 private），同一会话内的新消息仍按原设计打断替换并把上下文带入新任务，跨群/跨私聊/跨账号的任务互不取消。停止指令 `房间名!` 也用同一键，只停当前会话。`tests/jobs.py` 新增 `jobs.cross_group_first_running / cross_group_both_answered / cross_group_both_reactions_cleared / cross_group_not_replaced`（g1 与 g2 同时跑同一公开房间，两条都 `done` 且各自表情正确揭掉）。生产 12.5.0 上线后可对原任务使用 `jobs` 重试或重新发送请求获得回复。
