# 测试与验收（3.7.1）

回归由 `scripts/run_suite.py` 并行调度：每个脚本独立临时目录与随机端口；改 Rust 后先 `cargo build --locked --workspace`。默认 `ACUMEN_SKIP_SHOTS=1`（不重拍截图），`ACUMEN_UI_SHOTS=1` 时重出控制台深浅截图。

```sh
cargo build --locked --workspace
cargo test --locked --workspace       # 152 项 Rust 单测/集成全过
python3 scripts/run_suite.py --jobs 3 # 全部 tests/*.py 回归
python3 tests/console_pro.py          # WebUI Pro 真实 Chromium 行为验收（69 项）
```

## 测试组合（3.7.0）

本轮新增或更新的重点：

- **`tests/delivery_and_recall.py`**（41 项，新建）：QQ `private:<uin>` vs 微信裸 talker 契约、私聊不落群、回执按 `channel.type/id` 严格校验、`code110` 本地失败气泡不误对账、防撤回 11 键语义（本人/管理员/私聊/忽略/保留期/媒体/合并转发/连撤聚批/多目标/微信跨平台/默认号主私聊），含 10 万行性能对比（见 PERFORMANCE）。
- **`tests/console_pro.py`**（69 项，新建）：帮助速读中心（多词 NFKC 高亮/焦点保持/免前缀/复制、点击指令体复制可执行短命令、搜索态分类计数重算并隐藏零值分类、非零分类/无原段 help_text）、10 插件配置零 JSON textarea 与零溢出（含 22px 大字号全插件高级区）、选择器跨 tab 多选与规范目标保存/撤销、`@chatroom` 显示清理与平台 chip 统一、单字段重置与撤销、保存栏无改动灰态已保存/有改动保存全部、未保存拦截三选（取消保留/放弃/保存并关闭、变更摘要中文）、草稿基线重基、`depends` 降级、直播主播可见字段标签与空主播拦截、违禁词结构化规则、`lurker.groups` 可选子键、保存期间编辑乐观合并、防撤回工作台即时开关、面板确认取消零执行/确认后携带 manifest confirm 执行、浏览器返回先关弹层、Web 迁移向导默认不自动停旧实例/中文插件名/确认拦截→apply→verify→目标规范化→rollback→原核验兼容。
- **`tests/host_apis.py`**（24 项，新建）：`/api/directory` 跨平台目录与目标建议、`/api/targets/validate` 只读校验（含跨平台拒绝）、配置保存 `replace_keys`/`remove_keys`/单字段重置、非账号设置修改不重连 Satori、资源面板 CORS/CSP/桥接、迁移向导 API 保护（拒绝覆盖当前实例、确认文本必填）。
- **`tests/config_truth.py`**（17 项，新建）：oai/ambient 死键清零、所有保留键真实生效（模型过滤、上下文条数、超时/静默、ambient 门槛与冷却）。
- **`tests/stats_history.py`**（33 项，新建）：统计北京时间口径、历史导入/聚合幂等、真实出图。
- **`tests/ai_news.py`**（37）、**`tests/ai_news_cards.py`**（77，新建）：全场景卡片化、分页角标、兜底不刷屏、配置全接线、目标跨平台。
- **`tests/migrate.py`**（63）：V1/V2 目标规范化、SQLite 备份/导入/归档、applying/apply_failed 失败回滚、source 变更拒绝、TUF 不复制。
- **`tests/install.py`**（105 项/8 场景，新建）：`install.sh` 验签离线整包与在线镜像回退、自动装依赖、runit、原子替换与失败回滚、快捷指令、Satori 只读配对探测、不回显 token。
- **`tests/routing.py`**（77）：命令/权限/黑白名单路由与 history CLI。
- **`tests/plugins.py`**（293）、`tests/features.py`、`tests/console.py`（含 7 个 Chromium UI 脚本：audit 42、e2e 11、stability 13、receipts 5、gallery 7、oai_rooms 6、lifecycle 10）、`tests/gles.py`、`tests/video*.py`、`tests/oai_ext.py`、`tests/tools.py`、`tests/ambient.py`、`tests/jobs.py`、`tests/faults.py`、`tests/e2e.py`、`tests/versions.py`、`tests/update.py`、`tests/protocol.py`、`tests/sdk_dev.py`、`tests/cli.py`、`tests/page_size.py`、`tests/replay.py` 等全部保留并同步到 3.7.0。

## 真实 Chromium 与隔离

- 所有 UI/截图脚本用真实 Chromium headless + CDP；隔离实例使用随机端口、独立实例目录与 `dev_assets` 直读工作区 `res/console`。
- 实景实验室双 mock（QQ `red` 3373167460 + 微信 `wechat` wxid_…），真实群/好友目录与可达性；截图 `ViewImage` 走查 + 独立盲审子代理点评后精修。
- 用户明确豁免不重跑：16KiB 真机页（本地 `page_size.py` 用环境变量模拟仍跑）、唤醒/整机重启长测、ambient 真实群触发、打印 App 物理触控、音乐/视频付费复测。
