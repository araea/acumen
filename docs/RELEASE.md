# 发布与 TUF 分发（3.21.0）

## 3.21.0（2026-12-26，首页右滑抽屉、日志分轨与系统日志增量缓存）

- 版本：宿主 `3.21.0` + 控制台 `3.21.0`；28 个插件包复用 3.20.0 已验证签名包（全部不变）；proto 3.7.0 / sdk 3.8.0 不变；TUF 保持线上 **v34**（364 历史目标），仅新增 `console/3.21.0`（30 资源 + bundle + latest = 32 文件）与 `core/3.21.0`（core.json + gz + latest = 3 文件）。
- 内容：顶栏菜单键移到最左 leading 位，首页内容区右滑跟手拉出抽屉（与左侧抽屉同向，保留 threshold/速度/焦点/减少动效）；实时日志页分轨 M3E 分段控件「消息与事件 / 系统日志」，宿主内置事件时间线（消息/媒体段/进群退群被移出/禁言/解除/申请/好友/头衔/撤回 + 机器人动作与发出，`logs/events.jsonl` 8MiB 轮转 + 内存 5000 条 + SSE 断点，群名成员名记忆，脱敏）；系统日志增量 `LogStore`（inode/mtime/offset 只解析新增行、80k 行、250ms 目录快照、修订号+查询字节缓存），20×4000 行 9.14MB 冷读 875.06ms → 热读 6.24ms = **140.3×**；生产 5.4MB 日志 34.7ms → 4.28ms 中位（8.1×）。详见 `docs/design-3.21.0.md`、`docs/CONSOLE.md`、`CHANGELOG.md`。
- 构建：`cargo build --locked --offline --release -p acumen-host`；宿主 `target/release/acumen` 29,245,432 B sha256 `575605f9fa297c13827f7fd6b2028ce53895e38aa51726e8d07cd5bc5df47c7d`；`target/release/acumen assets pack --dir res/console --out dist/build-3.21.0/console-assets --version 3.21.0` → 30 资源 + `bundle.json` sha256 `b9946bed93bbf53421fb112b62cd01fd37cdd6d51c8e60713c75a3847f94207f`；复制 3.20.0 矩阵为 `dist/acumen-v3-android-arm64-3.21.0`，替换宿主/console-assets 并重新 `repo init/publish` 28 包；`pack_release.py --version 3.21.0` 生成 host gz 11,981,364 B（sha256 `ab5d8bda…`）、offline 64,026,003 B（`bae4fd78…`）、repo 51,653,645 B（`2872e5ea…`）、SDK 3.8.0 24,043 B（`92372070…`）。
- TUF/阿里云：复制 v34 线上一致基线 `dist/publish-3.20.0-v34/repo` 为 `dist/publish-3.21.0/repo`；`repo publish-console` 写 `console/3.21.0` + latest（下载侧 32 文件），`repo publish-core` 写 `core/3.21.0`（gz 11,998,797 B sha256 `a0d7c378…`，binary 29,245,432 B）与 latest；`publish_repo.py bot --skip-identical dist/publish-3.20.0-v34/repo --allow-missing-targets` 跳过 411 相同基线、上传 **35 文件**；线上 timestamp 保持 v34 sha256 `56db1e0e…`，`console/latest.json`、`core/latest.json` 均 3.21.0，bundle/core.json/core gz/timestamp HTTPS 校验哈希全部与本地一致。阿里云仅承载更新分发仓库与 Caddy HTTPS（沿用 @acumenV3 路由与只读静态边界，ssh bot 为发布通道，不部署 bot 进程）。
- 测试：`cargo test --locked --offline --workspace` 全过；新增 `tests/logs_events.py` 29/29（含真实 Chromium 14 项、SSE、JSONL 重启恢复、缓存 140.3×，样张 `docs/screenshots/v321/`）；`scripts/ui_redesign_e2e.mjs` 64/64（新增菜单位置/首页右滑抽屉）；`ui_prod_check` 夹具通过并增补 `logs_split_tabs`/`events_timeline`；全量 `scripts/run_suite.py --jobs 3` **40/40**（488.2s，CPU 1421.09s，见 `docs/test-suite-results.json`）。
- 生产升级（`~/dev/acumen3`）：停服备份 `/data/data/com.termux/files/home/dev/backups/acumen3-pre-3.21.0-20261226-063826`（bin/config/resources/run/state/trust/migration，58MB）→ 旧宿主 3.20.0 保留 `bin/acumen.prev` → 替换 `bin/acumen` 3.21.0 → `assets install --src dist/build-3.21.0/console-assets`（30 文件，bundle 3.21.0）→ 启动 PID 32686。核验：宿主/控制台 3.21.0、28 包/20 启用、双 Satori online+events_live、`worker_errors=[]`、doctor/config validate ok、回执 unresolved 0/failed 8/dismissed 29、启动后日志 warn/error 0、`update check` 收敛 TUF v34（364 历史目标、console/core 3.21.0、0 可更新）、`/api/logs` 生产热读中位 4.28ms（升级前 34.7ms）、`/api/events` 可用（重启后静默时段 total 0）；生产只读 UI 巡检 **30/30**（`docs/prod-ui-results-3.21.0.json`）。证据 `docs/release-3.21.0.json`、`docs/production-3.21.0.json`。
- GitHub Release v3.21.0（代码提交 `1702ff2`）：`acumen-3.21.0-android-aarch64.gz`、`acumen-v3-3.21.0-offline.tar.gz`、`acumen-v3-3.21.0-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`install.sh`、`notes.md`、`SHA256SUMS-3.21.0.txt`、`SHA256SUMS`；https://github.com/araea/acumen/releases/tag/v3.21.0 。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.21.0-20261226-063826` 内 `bin/config/resources/run/state/trust/migration` 后 `ACUMEN_HOME=~/dev/acumen3 bash scripts/acumen start`；或 `bin/acumen.prev`（3.20.0）配 `console/3.20.0`。

# 发布与 TUF 分发（3.20.0）

## 3.20.0（2026-12-26，DeepSeek 官方图片搜索 image_search 与大文件文件通道）

- 版本：宿主 `3.20.0`（`crates/host/Cargo.toml`）+ 控制台 `console/3.20.0`；proto 3.7.0、sdk 3.8.0；升版插件 oai `1.12.1`（其余 27 包复用 3.19.0 已验证签名包）；TUF 在线上 v32 基线（timestamp sha256 `31744a52…`，362 目标）上增量发布 **v33**（console/core 3.20.0 + oai 1.12.0，363 目标），随后 **v34**（oai 1.12.1 修复 satori_action 本地文件路径与图片 MIME 嗅探，364 历史目标、28 可见包）。
- 内容：oai 智能体新增 `image_search`（DeepSeek Search API `text_to_image` / `image_to_image`，支持公网链接/收件箱附件/工作区路径、辅助 query、region 相对裁剪、need_content、count 1–20、自动校验/裁剪/重编码 ≤32 MiB 与 10–8192px、408/429/5xx 退避重试与多密钥轮换、400 内容审核/401/402/413 中文错误、空结果建议、默认把最相关 2 张结果图缩放后附给多模态模型看，`search.image_enabled/image_attach/image_timeout_seconds` 可配，DeepSeek 官方密钥自动复用）；宿主 `http_request` 新增 `body_file`（≤48 MiB，canonical 校验）与 `response_file`（≤64 MiB 原子落盘 0600，回包仅 4000 字预览）文件通道；OAI 模型补全、DeepSeek ASR/TTS、头像、远程图片/媒体下载/发送、`satori_read save`、`satori_api fetch`、`view_image` 全部改走文件通道，突破 1 MiB 协议帧与 2 MiB body 字符串上限；`view_image` 兼容 `workspace/...` 与收件箱附件名；修复 3.19.0 引入的 `message_activity_v1` 写入 meta 表导致迁移前后行数校验失败（改用 SQLite 内建 `PRAGMA user_version`）。详见 `docs/OAI.md`、`CHANGELOG.md`、`docs/SDK.md`。
- 构建：`cargo build --locked --offline --release -p acumen-host -p acumen-oai`；宿主 `target/release/acumen` 29,108,968 B sha256 `450b71ec65d9b606dc3a13f29236a863851104c758b61108d296a4a279832770`；`build_matrix.py --profile release --no-build --only oai --out dist/build-3.20.0-oai --version 3.20.0` → 最终 `oai-1.12.1-e1-android-aarch64-termux.apkg` 8,817,551 B sha256 `4662fe9f…`（1.12.0 初包 8,855,600 B `e3d4f857…` 保留于 v33 历史目标）、console-assets 29 文件 + `bundle.json` sha256 `6afa9866…`；复制 3.19.0 矩阵为 `dist/acumen-v3-android-arm64-3.20.0`，替换宿主/console-assets/oai 包与 manifest 并重新 `repo init/publish` 28 包；`pack_release.py --version 3.20.0`（最终 1.12.1 产物）生成 host gz 11,928,532 B（sha256 `376a055b…`）、offline 63,962,675 B（`e6ac510b…`）、repo 51,653,543 B（`21c85a28…`）、SDK 3.8.0 24,033 B（`87d1c0e5…`）。
- TUF v33→v34：复制 v32 线上一致基线 `dist/publish-3.19.0/repo` 为 `dist/publish-3.20.0/repo`；v33 `repo publish` 增 oai 1.12.0（363 目标，targets/snapshot/timestamp 33），`repo publish-console` 写 `console/3.20.0`（30 文件 + latest），`repo publish-core` 写 `core/3.20.0`（gz 11,945,402 B sha256 `31ca39c4…`，binary 29,108,968 B）与 latest；`publish_repo.py bot --skip-identical dist/publish-3.19.0/repo --allow-missing-targets` 跳过 372 个相同基线、上传 38 文件（30 console + 2 core + 2 latest + 1 target + 3 metadata）。随后 satori_action 本地路径/MIME 修复升 oai 1.12.1，基于 v33 复制 `dist/publish-3.20.0-v34/repo`，`repo publish` 增新目标至 targets/snapshot/timestamp 34（364 目标），`publish_repo.py bot --skip-identical dist/publish-3.20.0/repo --allow-missing-targets` 跳过 409 基线、上传 4 文件（新目标 + 34.targets/34.snapshot/timestamp）；线上最终 timestamp v34 sha256 `56db1e0e…`、console/core/latest 均 3.20.0、bundle/core gz/oai target/timestamp HTTPS 校验哈希全部与本地一致。阿里云仅承载更新分发仓库与 Caddy HTTPS（沿用 @acumenV3 路由与只读静态边界，ssh bot 为发布通道，不部署 bot 进程）。
- 测试：`cargo test --locked --offline --workspace` 全过（oai 18/18）；新增 `tests/oai_image_search.py` 20/20（以文搜图 schema/need_content/视觉附图、收件箱附件以图搜图、region 裁剪 120×80→60×80、3.24 MB 大图请求体 >1 MiB 经 body_file 上传、URL 下载转 base64、503 重试、400 内容审核、空结果、attach=0、无工具不挂载）；`tests/tools.py`、`tests/config_truth.py` 17/17、`tests/oai_ext.py`、`tests/plugins.py`、`tests/migrate.py`（63/63）、`tests/ui_prod_check.py`（夹具补齐真实设置/目录数据）通过；真实 DeepSeek API 实测 `text_to_image` 637ms / `image_to_image` 1513ms 均 200（`docs/deepseek-image-search-live-3.20.0.json`）；正式 3.20.0 包（oai 1.12.1）+ 真实 DeepSeek 密钥隔离端到端 5/5（`docs/deepseek-image-search-e2e-3.20.0.json`）；静态全量回归 `scripts/run_suite.py` 39/39 见 `docs/test-suite-results.json`，最终改动后定向 7/7。
- 生产升级（`~/dev/acumen3`）：停服备份 `~/dev/backups/acumen3-pre-3.20.0-20261226-051655`（bin/config/resources/run/state/trust/migration，58MB）→ 旧宿主保留 `bin/acumen.prev`（3.19.0）→ 替换 `bin/acumen` 3.20.0 → `assets install --src dist/build-3.20.0-oai/console-assets`（29 文件，bundle 3.20.0）→ 安装 oai `1.11.0→1.12.0`（generation 226→227）→ 启动 PID 20958 → 热更新 oai `1.12.0→1.12.1`（generation 227→228）。核验：宿主/控制台 3.20.0、oai 1.12.1、28 包/20 启用、双 Satori（wechat/red）online+events_live、`worker_errors=[]`、doctor/config validate ok、回执 unresolved 0/failed 8/dismissed 29、启动后日志 warn/error 0、`update check` 收敛 TUF v34（364 历史目标、console/core 3.20.0、0 可更新）；生产只读 UI 巡检 28/28（`docs/prod-ui-results-3.20.0.json`）。证据 `docs/release-3.20.0.json`、`docs/production-3.20.0.json`。
- GitHub Release v3.20.0（代码提交 `4c60a98`）：`acumen-3.20.0-android-aarch64.gz`、`acumen-v3-3.20.0-offline.tar.gz`、`acumen-v3-3.20.0-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`install.sh`、`notes.md`、`SHA256SUMS-3.20.0.txt`、`SHA256SUMS`；https://github.com/araea/acumen/releases/tag/v3.20.0 。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.20.0-20261226-051655` 内 `bin/config/resources/state/trust/run` 后 `ACUMEN_HOME=~/dev/acumen3 bash scripts/acumen start`；或 `bin/acumen.prev`（3.19.0）配 console/3.19.0 与 oai 1.11.0。

## 3.19.0（2026-12-26，账号身份区、范围选择/M3E 配置、欢迎/潜水 2.0 与活动查询 105×）

- 版本：宿主 `3.19.0`（`crates/host/Cargo.toml` 独立版本）+ 控制台 `console/3.19.0`；proto 3.7.0、sdk 3.8.0；升版插件 welcome `2.0.0`、lurker `2.0.1`（其余 26 包复用 3.18.0 已验证签名包）；TUF 由线上 v30 基线先发 v31（console/core 3.19.0 + welcome 2.0.0 + lurker 2.0.0），再发 **v32**（lurker 2.0.1 修复重启中断续跑），最终 **362 历史目标 / 28 可见包**。
- 内容：首页机器人账号整宽三列 Grid + 平台头像 + 右对齐状态胶囊（离散度 0px）；宿主连接 `name/nick/avatar` 与 `/api/avatar`（内存 6h 缓存、ETag/304、仅图片 ≤3MB、QQ 号补 qlogo）；设置实时账号卡与窄屏内部溢出修复；范围配置改为可删标签/三态筛选/搜索/每功能编辑与 M3E 选择器（目录缓存 120s、平台分段、适配器+群聊/私聊手动添加、40ms 本地筛选、已选 chips、取消零副作用）；`scope_entry_matches` 支持 `平台:group|private:ID`、`group:ID`、裸 ID 与 `qq↔red`/`wx↔wechat` 别名；欢迎/潜水配置中文化+模板卡片（欢迎 25、潜水 4）+变量 chips+实时预览+schema 默认值基线（打开 0 脏）；welcome 2.0.0 / lurker 2.0.1 对照 V1 全功能对齐（详见 `docs/V1_RESTORE.md`、`docs/design-3.19.0.md`、`docs/CONSOLE.md`、`CHANGELOG.md`）；`message_activity` 日桶触发器 + 覆盖索引，240 万消息活动查询 810.64ms→7.73ms = **104.9×**（`docs/activity-bench-3.19.0.json`）。
- 构建：`cargo build --locked --offline --release -p acumen-host -p acumen-welcome -p acumen-lurker`；宿主 `target/release/acumen` 29,098,712 B sha256 `4c3d1ad5b7868cc987e6057d0ffc9289df3274427c90c77f5a6c24fed575fc98`；`acumen assets pack --dir res/console --out dist/build-3.19.0/console-assets --version 3.19.0` 29 文件 + `bundle.json` sha256 `b8f6b0fb190f7f4180e277ffb6e28b99ef9965938991c1041aa008122787a811`；`build_matrix.py --profile release --no-build --only welcome,lurker` 得 welcome 2.0.0 3,536,059 B sha256 `a86708e8…`（后重建 lurker 2.0.1 3,385,636 B sha256 `dbf199cc…`）；复制 3.18.0 矩阵为 `dist/acumen-v3-android-arm64-3.19.0`，替换宿主、console-assets、welcome/lurker 包与 manifest 并重新 `repo init/publish` 28 包；`pack_release.py --version 3.19.0` 生成 host gz 11,922,401 B（sha256 `f47557ee…`）、offline 63,843,528 B（`bf78e5de…`）、repo 51,550,060 B（`91b4ea57…`）、SDK 3.8.0 24,019 B（`75cab4e4…`）。
- TUF v32：复制 v30 线上基线 `dist/publish-3.18.0/repo` 为 `dist/publish-3.19.0/repo`；v31 `repo publish` 增 welcome 2.0.0 + lurker 2.0.0，`publish-console`（30 文件）/`publish-core`（gz 11,942,160 B sha256 `e5806526…`，binary 29,098,712 B）写 `console/3.19.0`、`core/3.19.0` 与 latest，`publish_repo.py bot --skip-identical dist/publish-3.18.0/repo --allow-missing-targets` 跳过 333、上传 39；发现 lurker 2.0.0 重启中断续跑缺口后修复并升 2.0.1，基于 v31（`dist/publish-3.19.0-v31base`）`repo publish` 增 lurker 2.0.1 目标至 targets/snapshot/timestamp 32（362 目标），`publish_repo.py bot --skip-identical dist/publish-3.19.0-v31base --allow-missing-targets` 跳过 371、上传 4；线上 timestamp sha256 `31744a52b824520a38a18c2112f29fa2a7fddc5d841a740baf47cf7cb35e9e04`，`console/latest.json`/`core/latest.json` 均 3.19.0，HTTPS 校验 `console/3.19.0/bundle.json`、`app.js`、`ui.css`、`core/3.19.0/core.json`、metadata/timestamp、core gz 均 200 且 SHA-256 与本地一致。阿里云只承载更新分发仓库，ssh bot 为发布通道，不部署 bot 进程。
- 测试：`cargo test --locked --offline --workspace` 全过（host 59、welcome 6、lurker 7，其余 0 失败）；`tests/config_truth.py` 17/17；`tests/plugins.py` 303/303；`tests/features.py` 61/61；`tests/v1_restore.py` 65/65；`tests/console.py` 通过；`tests/console_pro.py` 69/69；`scripts/ui_experience_e2e.mjs` 夹具 25/25；`scripts/ui_accounts_scope_e2e.mjs` 夹具 20/20、生产只读 20/20；`scripts/ui_prod_check.mjs` 生产只读 28/28；真实 Chromium 对比度 13 页 × 明暗 0 违规。证据：`docs/design-3.19.0.md`、`docs/console-design-options-3.19.0.json`、`docs/console-contrast-3.19.0.json`、`docs/activity-bench-3.19.0.json`、`docs/avatar-cache-prod-3.19.0.json`、`docs/v1-restore-results.json`。
- 生产升级（`~/dev/acumen3`）：停服备份 `~/dev/backups/acumen3-pre-3.19.0-20261226-042520`（bin/config/resources/state/trust/run/migration，58MB）→ 旧宿主保留 `bin/acumen.prev`（3.18.0）→ 替换 `bin/acumen` 3.19.0 → `assets install --src dist/build-3.19.0/console-assets`（29 文件，bundle 3.19.0）→ 启动 PID 14892 → 安装欢迎 `1.2.1→2.0.0`（generation 224）与潜水 `1.1.1→2.0.0`（generation 225）→ 2.0.1 修复后热更新潜水 `2.0.0→2.0.1`（generation 226）。核验：宿主/控制台 3.19.0、28 包/20 启用、双 Satori（red/wechat）online+events_live（头像与名称已显示）、welcome 2.0.0/lurker 2.0.1、`worker_errors=[]`、doctor/config validate ok、回执 unresolved 0/failed 8/dismissed 29、`update check` 收敛 TUF v32（362 历史目标、console/core 3.19.0、lurker 2.0.1）；生产只读 UI 巡检 28/28（`docs/prod-ui-results-3.19.0.json`）与账号范围只读 20/20（`docs/prod-accounts-scope-results-3.19.0.json`）。证据 `docs/release-3.19.0.json`、`docs/production-3.19.0.json`、`docs/avatar-cache-prod-3.19.0.json`。
- GitHub Release v3.19.0（代码提交 `f66e704`）：`acumen-3.19.0-android-aarch64.gz`、`acumen-v3-3.19.0-offline.tar.gz`、`acumen-v3-3.19.0-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`install.sh`、`notes.md`、`SHA256SUMS-3.19.0.txt`、`SHA256SUMS`；https://github.com/araea/acumen/releases/tag/v3.19.0 。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.19.0-20261226-042520` 内 `bin/config/resources/state/trust/run` 后 `ACUMEN_HOME=~/dev/acumen3 bash scripts/acumen start`；或 `bin/acumen.prev`（3.18.0）配 console/3.18.0 与旧插件包（welcome 1.2.1 / lurker 1.1.1）。

## 3.18.0（2026-12-26，单层 fade-through 切页、恢复页性能与图像底边修复）

- 版本：宿主 `3.18.0`（`crates/host/Cargo.toml` 独立版本）+ 控制台 `console/3.18.0`；proto 3.7.0、sdk 3.8.0；升版插件 gles `1.0.10`、oai `1.11.0`、ai_news `1.2.2`、help `1.1.3`（其余 24 包复用 3.17.1 已验证签名包）；TUF 由线上 v29 基线增量发布 **v30**（359 历史目标）。
- 内容：GLES/OAI/AI 资讯/帮助卡片 body 画布底色修复底边白片；控制台移除旧页离场层/覆盖式切页，改为 `#content` 单层 opacity fade-through；恢复页区头排版修复、任务/后台任务折叠与 `content-visibility`、首页空闲预取与懒历史回执；在线状态光环槽位修复；详见 `docs/design-3.18.0.md`、`docs/CONSOLE.md`、`docs/GLES.md` 与 `CHANGELOG.md`。
- 构建：宿主单独 `cargo build --locked --offline --release -p acumen-host` → 29,018,384 B，sha256 `a31bf0d7f9acb61de41f613d05b5ec9764ee2cee545bb39b5c122148da988553`；4 个插件分别 `cargo build --locked --offline --release -p <crate>` 后 `scripts/build_matrix.py --profile release --no-build --only gles,oai,ai_news,help --out dist/build-3.18.0-changed --version 3.18.0` → console-assets 29 资源 + `bundle.json`（sha256 `7fec28569ac8d9a32b1275521035c36eac53a9d75a1cb0c8ccaff1620f893579`）、gles 1.0.10（5,974,807 B）、oai 1.11.0（8,574,171 B）、ai_news 1.2.2（3,509,932 B）、help 1.1.3（2,708,724 B）；复用 3.17.1 矩阵其余 24 包合并为 `dist/acumen-v3-android-arm64-3.18.0` 并重新 `repo init/publish` 28 包；`pack_release.py --version 3.18.0` 生成 host gz 11,912,582 B（sha256 `906738de…`）、offline 63,413,494 B（`9c261eb2…`）、repo 51,133,080 B（`28660bed…`）、SDK 3.8.0 24,030 B（`ce9dd591…`）。
- TUF v30：复制 `dist/publish-3.17.1/repo` 为 `dist/publish-3.18.0/repo`，`repo publish` 仅新增 gles 1.0.10 / oai 1.11.0 / ai_news 1.2.2 / help 1.1.3 四个目标（targets/snapshot/timestamp 30），`repo publish-console` 写 console/3.18.0（30 文件），`repo publish-core` 写 core/3.18.0（gz 11,931,749 B，sha256 `d571d448…`，binary 29,018,384 B）；`publish_repo.py bot … --skip-identical dist/publish-3.17.1/repo --allow-missing-targets` 跳过 295 文件、上传 41 文件；线上 timestamp sha256 `e3ec3a73d6237fc8143db1f957c73c089e3935ecbf5d59e73dde4ff30b24ba64`，`console/latest.json`/`core/latest.json` 均 3.18.0，HTTPS 校验 `console/3.18.0/bundle.json`、`ui.css`、`app.js`、`core/3.18.0/core.json`、`metadata/timestamp.json`、core gz 均 200 且哈希一致。阿里云只承载更新分发仓库，ssh bot 为发布通道，不部署 bot 进程。
- 生产升级（`~/dev/acumen3`）：停服备份 `~/dev/backups/acumen3-pre-3.18.0-20261226-025632` → 旧宿主保留 `bin/acumen.prev`（3.17.1）→ 替换 `bin/acumen` 3.18.0 → `assets install --src dist/build-3.18.0-changed/console-assets`（29 文件，bundle 3.18.0）→ 安装 4 个热更新包（generation 220–223）→ 启动 PID 13635。核验：宿主/控制台 3.18.0、28 包/20 启用、双 Satori（red/wechat）online+events_live、`worker_errors=[]`、doctor ok、config validate ok、回执 unresolved 0/failed 8/dismissed 29、`update check` 读到 TUF v30（359 历史目标、console/core 3.18.0）；生产只读 UI 巡检 **25/25**（`docs/prod-ui-results-3.18.0.json`）。证据 `docs/release-3.18.0.json`、`docs/production-3.18.0.json`、`docs/console-perf-3.18.0.json`、`docs/console-design-options-3.18.0.json`。
- GitHub Release v3.18.0：`acumen-3.18.0-android-aarch64.gz`、`acumen-v3-3.18.0-offline.tar.gz`、`acumen-v3-3.18.0-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`install.sh`、`notes.md`、`SHA256SUMS-3.18.0.txt`、`SHA256SUMS`。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.18.0-20261226-025632` 内 `bin/resources/state/trust/run/config` 后 `ACUMEN_HOME=~/dev/acumen3 bash scripts/acumen start`；或 `bin/acumen.prev`（3.17.1）+ console/3.17.1 + `acumen rollback gles/oai/ai_news/help`。


## 3.17.1（2026-12-26，微信公众号长截图修复与 README 精简）

- 版本：宿主 `3.17.1`（`crates/host/Cargo.toml` 独立版本）+ 控制台 `console/3.17.1`；proto 3.7.0、sdk 3.8.0，28 个插件包（含 webshot 1.1.3）与 TUF 目标保持线上 **v29** 不变。仅发布 `console/3.17.1`、`core/3.17.1` 及各自 `latest.json`。
- 内容：`cdp_shot` 截屏前收拢 fixed/sticky 浮层（隐藏 fixed 顶/底栏与悬浮卡片，sticky 还原普通流，fixed 正文应用壳放行），修复微信公众号底部作者/操作栏钉在正文第一页中间遮挡；微信视频组件用 `data-cover` 封面与播放按钮替换转圈占位块；README 精简为安装与打开 Web 控制台两步，移除全部插件介绍、开发细节与文档清单。
- 构建：`cargo build --locked --offline --release -p acumen-host` → 29,018,792 B，sha256 `457722deeb2eb5f158eee959a54fb3ab0e0d4df71cc96d091dd49fcaa46dea29`；`acumen assets pack --dir res/console --out dist/build-3.17.1/console-assets --version 3.17.1` → 29 文件 + `bundle.json` sha256 `efd604b91237273c7cae360db377be679233162b8843a7a8d91a4cb0c1840812`；`pack_release.py --matrix-dir dist/acumen-v3-android-arm64-3.17.1 --out dist/release-3.17.1 --version 3.17.1` 生成 host gz 11,912,904 B（sha256 `5515c575…`）、offline 63,438,735 B（`c6406645…`）、repo 51,163,556 B（`97663128…`）、SDK 24,026 B。
- 发布（阿里云 / ssh bot）：`dist/publish-3.17.1/repo` 基于 v29 基线，`repo publish-console`/`publish-core` 写入 `console/3.17.1`、`core/3.17.1` 与 latest；`publish_repo.py bot … --skip-identical dist/publish-3.17.0/repo --allow-missing-targets` 跳过 264 个基线文件、上传 34 文件；线上 `console/latest.json`/`core/latest.json` 均为 3.17.1，bundle sha256 `efd604b9…`、core gz sha256 `17fde320…` 与本地一致；TUF timestamp 保持 v29 sha256 `2c1f173c…`；HTTPS 校验 `console/latest.json`、`core/latest.json`、`console/3.17.1/bundle.json`、`console/3.17.1/theme.js`、`core/3.17.1/core.json` 均 200 且哈希一致。阿里云仅承载更新分发仓库，不部署 bot 进程（ssh bot 为发布通道）。
- 生产升级（`~/dev/acumen3`）：停服备份 `~/dev/backups/acumen3-pre-3.17.1-20261226-012957`（bin/config/resources/state/trust/run）→ 旧宿主保留 `bin/acumen.prev`（3.17.0）→ 替换 `bin/acumen` 3.17.1 → `assets install --src dist/build-3.17.1/console-assets`（29 文件，bundle 3.17.1）→ 启动 PID 20129。核验：宿主/控制台 3.17.1、28 包/20 启用、双 Satori（red/wechat）online+events_live、worker_errors=[]、doctor/config validate ok、回执 unresolved 0、remote console/core 3.17.1、`ui_prod_check` 22/22；证据 `docs/release-3.17.1.json`、`docs/production-3.17.1.json`、`docs/prod-ui-results-3.17.1.json`。
- GitHub Release v3.17.1：`acumen-3.17.1-android-aarch64.gz`、`acumen-v3-3.17.1-offline.tar.gz`、`acumen-v3-3.17.1-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`install.sh`、`notes.md`、`SHA256SUMS-3.17.1.txt`、`SHA256SUMS`。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.17.1-20261226-012957` 后 `ACUMEN_HOME=~/dev/acumen3 bash scripts/acumen start`；或 `bin/acumen.prev`（3.17.0）配 `console/3.17.0`。

## 3.17.0（2026-12-26，Web 控制台「石墨 · 纸感」主题引擎与体验重塑）

- 版本：宿主 `3.17.0`（`crates/host/Cargo.toml` 独立版本）+ 控制台 `console/3.17.0`；proto 3.7.0、sdk 3.8.0，28 个插件包（含 gles 1.0.9）与 TUF 目标保持线上 **v29** 不变。仅发布 `console/3.17.0`、`core/3.17.0` 及各自 `latest.json`。
- 内容：`theme.js` 零依赖 OKLCH 纸感引擎 v4（20.6KB，配色构建 545.4→3.97ms = 137×）；白纸/米黄/雾灰 × 原色/柔和/素雅 × 石墨/靛青/松绿/朱砂/海蓝，成对图标语义色与 180 组合 3600 次对比度断言（最低 6.29:1）；外观页 32→17 项首屏选择与折叠记忆；首页石墨墨块 Hero 一屏完整、机器人头像安全区不裁切；移动端纯图标 Dock（54×44 胶囊 + 滑动上方含义气泡 + 快速弹簧）；合法顶栏徽标；石墨品牌图标与 PWA 资产；`/api/theme` 支持 `paper`。
- 构建：`cargo build --locked --offline --release -p acumen-host` → 29,011,232 B，sha256 `2f012be0f456e837a9d933c475e764a4b4a1686e378e1178d3b8135f13055bc2`；`acumen assets pack --dir res/console --out dist/build-3.17.0/console-assets --version 3.17.0` → 29 文件 + `bundle.json`，bundle sha256 `e5e2c5071466034ca1a497c9c067455d1642c2d20d198ca15056e8f4dde088dc`；`pack_release.py --matrix-dir dist/acumen-v3-android-arm64-3.17.0 --out dist/release-3.17.0 --version 3.17.0` 生成：host gz 11,900,358 B（sha256 `e707c8ec…`）、offline 63,426,753 B（`fc8a89dc…`）、repo 51,163,556 B（`4ebe0c90…`）、SDK 24,030 B（`d72d4f5b…`）。
- 发布（阿里云 / ssh bot）：`dist/publish-3.17.0/repo` 基于 v29 基线，`repo publish-console`/`publish-core` 写入 `console/3.17.0`、`core/3.17.0` 与 latest；`publish_repo.py bot … --skip-identical dist/publish-3.16.0/repo --allow-missing-targets` 跳过 232 个基线文件、上传 34 文件；线上 `console/latest.json`/`core/latest.json` 均为 3.17.0，bundle sha256 `e5e2c507…` 与 core gz sha256 `5cb89ee2…` 和本地一致；TUF timestamp 保持 v29 sha256 `2c1f173c…`；HTTPS 校验 `console/latest.json`、`core/latest.json`、`console/3.17.0/bundle.json`、`console/3.17.0/theme.js`、`console/3.17.0/ui.css`、`core/3.17.0/core.json` 均 200 且哈希一致。阿里云仅承载更新分发仓库，不部署 bot 进程（ssh bot 为发布通道）。
- 生产升级（`~/dev/acumen3`）：停服备份 `~/dev/backups/acumen3-pre-3.17.0-20261226-003916`（bin/config/resources/state/trust/run）→ 旧宿主保留 `bin/acumen.prev`（3.16.0）→ 替换 `bin/acumen` 3.17.0 → `assets install --src dist/build-3.17.0/console-assets`（29 文件，bundle 3.17.0）→ 启动 PID 31063。核验：宿主/控制台 3.17.0、28 包/20 启用、双 Satori（red/wechat）online+events_live、worker_errors=[]、doctor/config ok、回执 unresolved 0、`/api/theme` 读写含 `paper`、remote console/core 3.17.0、`ui_prod_check` 22/22、`ui_experience_e2e` 24/24、`ui_audit` 43/43；样张 `docs/screenshots/v317/`。证据 `docs/release-3.17.0.json`、`docs/production-3.17.0.json`、`docs/console-experience-results.json`、`docs/prod-ui-results-3.17.0.json`、`docs/console-perf-3.17.0.json`、`docs/console-design-options-3.17.0.json`、`docs/theme-contrast-3.17.0.json`。
- GitHub Release v3.17.0：`acumen-3.17.0-android-aarch64.gz`、`acumen-v3-3.17.0-offline.tar.gz`、`acumen-v3-3.17.0-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`install.sh`、`notes.md`、`SHA256SUMS-3.17.0.txt`、`SHA256SUMS`。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.17.0-20261226-003916` 后 `ACUMEN_HOME=~/dev/acumen3 bash scripts/acumen start`；或 `bin/acumen.prev`（3.16.0）配 `console/3.16.0`。

## 3.16.0（2026-12-25，Web 控制台「初芽 · 晨露」、图标安全区与无残留切页）

- 版本：宿主 `3.16.0`（`crates/host/Cargo.toml` 独立版本）+ 控制台 `console/3.16.0`；proto 3.7.0、sdk 3.8.0，28 个插件包（含 gles 1.0.9）与 TUF 目标保持线上 **v29** 不变。仅发布 console/3.16.0 与 core/3.16.0 及各自 latest.json。
- 内容：`theme.js` + `tokens.css` + `ui.css` 的 M3E 动态外观/阅读配置（种子/风格/明暗/对比度/字号/行距/版心、从图片取色、首帧缓存、`/api/theme` 同步）；首页 Hero/读数/账号/实时动态、三列日志时间线与解析缓存；玻璃 Dock 弹簧胶囊/按住横滑/滚动收起；切页离场层裁剪到内容区且位于顶栏/Dock 之下，根治旧页文字残留；图标按 Android 自适应安全区重排（maskable/monochrome 最大半径约 0.59）；宿主日志解析修正粘连时间戳。
- 构建：`cargo build --locked --offline --release -p acumen-host` → 29,009,128 B，sha256 `dd73590efa3c21c5bb54d42e9b7c335f5fbe7cc94cbb89bad7f221a7955e8e3b`；`target/release/acumen assets pack --dir res/console --out dist/build-3.16.0/console-assets --version 3.16.0` → 29 文件 + `bundle.json` sha256 `8854422d5a3b450ad9c8c64ca5696bcbfb92e6c87771107ee7eeedb714c99565`；`pack_release.py --matrix-dir dist/acumen-v3-android-arm64-3.16.0 --out dist/release-3.16.0 --version 3.16.0` 生成：host gz 11,902,407 B、offline 63,431,966 B、repo 51,163,556 B、SDK 24,037 B（校验见 `dist/release-3.16.0/pack-release-meta.json`）。
- 发布（阿里云 / ssh bot）：`dist/publish-3.16.0/repo` 基于 `dist/publish-gles-1.0.9/repo`（v29 基线），`acumen repo publish-console`/`publish-core` 写入 `console/3.16.0`、`core/3.16.0` 与 latest；`publish_repo.py bot … --skip-identical dist/publish-gles-1.0.9/repo --allow-missing-targets` 跳过 200 个基线文件、上传 34 文件（30 console + 2 core + 2 latest），线上 `/var/www/bot-updates/acumen-v3/` 的 bundle、core gz、core.json 与本地哈希一致，timestamp 保持 v29 sha256 `2c1f173c6612a821d3d7b6d05efb61f26d8ae410a93db8f07024a457ad3d3a68`；现有 Caddy `@acumenV3` 正则已覆盖 `ui.css`、`theme.js` 等平铺资源，HTTPS 校验 `console/latest.json`、`core/latest.json`、`theme.js`、`ui.css` 均 200。
- 生产升级（`~/dev/acumen3`）：停服备份 `~/dev/backups/acumen3-pre-3.16.0-20261225-235323`（bin/config/resources/state/trust/run/migration，58MB）→ 旧宿主保留 `bin/acumen.prev`（3.15.0）→ 替换 `bin/acumen` 3.16.0 → `assets install --src dist/build-3.16.0/console-assets`（29 文件，bundle 3.16.0）→ 启动 PID 19516。核验：宿主/控制台 3.16.0、28 包/20 启用、双 Satori（red/wechat）online+events_live、worker_errors=[]、doctor/config validate ok、回执 unresolved 0、`/api/theme` 可读写、remote console/core 3.16.0、`ui_prod_check` 22/22、`ui_experience_e2e` 19/19；样张 `docs/screenshots/v316/`。证据 `docs/release-3.16.0.json`、`docs/production-3.16.0.json`、`docs/console-experience-results.json`、`docs/prod-ui-results-3.16.0.json`、`docs/console-perf-3.16.0.json`。
- GitHub Release v3.16.0：`acumen-3.16.0-android-aarch64.gz`、`acumen-v3-3.16.0-offline.tar.gz`、`acumen-v3-3.16.0-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`install.sh`、`notes.md`、`SHA256SUMS-3.16.0.txt`、`SHA256SUMS`。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.16.0-20261225-235323` 后 `ACUMEN_HOME=~/dev/acumen3 bash scripts/acumen start`；或 `bin/acumen.prev` 配 `console/3.15.0`。

## 3.15.2（2026-12-25，仅 GLES 1.0.9 插件热更新）

- 版本：gles `1.0.9`（epoch 1，协议 2）；宿主/控制台保持 `3.15.0`，proto 3.7.0、sdk 3.8.0，其余 27 个插件包不变。代码提交 `8cb676e`。
- 内容：门号水印由 0.84 浅灰改为 0.55 深灰（接近黑色 45% 不透明度观感），并将水印内容流插在原页内容流之前先画在页面底层；原页文字、表格线、料车地址与条码后画在最上层，彻底避免水印遮挡数字，也不依赖打印/预览透明度压平。雾灯与配送单跳过；轮眉后段 11 号门、前轮眉前段 21 号门、其余排序单 4 号门；单份直发与合并包一致，原纸单目录不变。
- 构建：`cargo build --locked --offline --release -p acumen-gles`；`python3 scripts/build_matrix.py --profile release --no-build --only gles --out dist/build-gles-1.0.9 --version 3.15.0` → `gles.apkg` 5,974,790 B（sha256 `9114c9e8e66f31cd67c23a8594538d69703ab97087b017f0db6aedb4e484bf2e`）。
- TUF v29：以 v28 基线 `dist/publish-gles-1.0.8/repo` 复制为 `dist/publish-gles-1.0.9/repo`，`acumen repo publish` 仅新增 `gles-1.0.9-e1-android-aarch64-termux.apkg`（355 历史目标）；`publish_repo.py bot … --skip-identical dist/publish-gles-1.0.8/repo --allow-missing-targets` 跳过 198 个基线文件、上传 4 文件；线上 timestamp sha256 `2c1f173c6612a821d3d7b6d05efb61f26d8ae410a93db8f07024a457ad3d3a68`、目标包 HTTPS 下载 5,974,790 B 与哈希链核对一致。
- 测试：`cargo test --locked --workspace` 137 passed / 0 failed / 10 ignored；`cargo test -p acumen-gles` 59 项（新增水印内容流顺序断言：水印流必须在原内容流之前）；`tests/gles.py` 127/127、`tests/plugins.py` 303/303 通过。
- 生产热更新（`~/dev/acumen3`）：备份 `/data/data/com.termux/files/home/dev/backups/acumen3-pre-gles-1.0.9-20261225-223232` 后执行 `acumen install dist/build-gles-1.0.9/packages/gles.apkg --root ~/dev/acumen3`，generation 218→219，GLES worker 42 热切换 `1.0.8 → 1.0.9`（33 ms）；核验宿主 3.15.0、28 包/20 启用、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、`update check` 收敛 TUF v29（355 目标）。记录见 `docs/production-3.15.2.json` 与 `docs/release-3.15.2.json`。
- GitHub Release v3.15.2：`gles-1.0.9-e1-android-aarch64-termux.apkg`、`notes.md`、`SHA256SUMS-3.15.2.txt`。
- 回退：`acumen rollback gles --root ~/dev/acumen3` 或恢复备份内 `packages/gles`/`state`；TUF v28 旧 metadata 与目标保留可行。

## 3.15.1（2026-12-25，仅 GLES 1.0.8 插件热更新）

- 版本：gles `1.0.8`（epoch 1，协议 2）；宿主/控制台保持 `3.15.0`，proto 3.7.0、sdk 3.8.0，其余 27 个插件包不变。代码提交 `1320d44`。
- 内容：合并打印包移除黑白 A4 排序速查与 `print_sort_guides` 配置/面板开关，清单移除 `guide_count`；改为 `watermark.rs` 在每份排序单 PDF 的「零件汇总」页叠加旋转 32°、0.84 浅灰的矢量「几号门」水印（雾灯与配送单跳过；轮眉后段 11 号门、前轮眉前段 21 号门，其余 4 号门），单份直发同样输出带水印副本，原纸单目录与索引保持不变；GLES 新单彩色架位速查（`api/sort-guide?format=json`）与统计排序速查保持不变。
- 构建：`cargo build --locked --offline --release -p acumen-gles`；`python3 scripts/build_matrix.py --profile release --no-build --only gles --out dist/build-gles-1.0.8 --version 3.15.0` → `gles.apkg` 5,973,398 B（sha256 `ac80667dbad64743191e6412f55db56ffeb47744207c1513128d9f3bdbe6a38c`）。
- TUF v28：以线上一致的 v27 基线 `dist/publish-3.15.0/repo` 复制为 `dist/publish-gles-1.0.8/repo`，`acumen repo publish` 仅新增 `gles-1.0.8-e1-android-aarch64-termux.apkg`（354 历史目标）；`publish_repo.py bot … --skip-identical dist/publish-3.15.0/repo --allow-missing-targets` 跳过 195 个相同基线文件，上传 4 个文件（目标包 + 28.targets/28.snapshot/timestamp）；线上 timestamp v28、snapshot/targets 哈希链与目标包 HTTPS 下载（5,973,398 B，sha256 一致）全部核对通过。阿里云仅承载更新分发仓库，不挂载 bot 进程。
- 测试：`cargo test --locked --workspace` 137 passed / 0 failed / 10 ignored；`cargo test -p acumen-gles` 59 项；`tests/gles.py` 127/127、`tests/plugins.py` 303/303 通过（打包不再请求速查 PDF、打印包 7 页且无水印外的 GUIDE 内容；新增门号映射/汇总页定位/水印流单测）。
- 生产热更新（`~/dev/acumen3`）：备份 `~/dev/backups/acumen3-pre-gles-1.0.8-20261225-221131` 后执行 `acumen install dist/build-gles-1.0.8/packages/gles.apkg --root ~/dev/acumen3`，generation 217→218，GLES worker 35 热切换 `1.0.7 → 1.0.8`（14 ms）；核验宿主 3.15.0、28 包/20 启用、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、`update check` 读取 TUF timestamp/targets/snapshot v28（354 目标）。生产只读状态与更新核对记录见 `docs/production-3.15.1.json` 与 `docs/release-3.15.1.json`。
- GitHub Release v3.15.1：`gles-1.0.8-e1-android-aarch64-termux.apkg`、`notes.md`、`SHA256SUMS-3.15.1.txt`。
- 回退：`acumen rollback gles --root ~/dev/acumen3` 或恢复备份内 `packages/gles`/`state`；TUF v27 旧 metadata 与目标保留可行。

## 3.15.0（2026-12-25，回执/送达确认根治、轮询/对账性能跃升与并发锁修复）

- 版本：宿主 `3.15.0`（`crates/host/Cargo.toml` 独立版本）+ 控制台 `console/3.15.0`；proto 3.7.0、sdk 3.8.0 不变，28 个插件包与 TUF 目标全部不变，TUF `metadata/timestamp.json` 保持线上 **v27**（只新增/更新 `console/3.15.0`、`console/latest.json`、`core/3.15.0`、`core/latest.json`）。
- 内容：修复首页「N 条消息待确认」永不消失且无确认/消除入口的全链路问题（30s 超时倒挂于媒体 45s+ 预算、无 `name` 视频匹配失败、超期把 unknown 误判 failed、手动重试死循环、pending 有计数无列表、顶栏与首页误用红色告警、回执不可忽略）；新增 `message.get` 点查、`file-size` 精确媒体匹配、按时间窗翻页、按会话合并并发批量对账、单事务 `execute_batch` 批写、`unverified` 安静终态、全状态忽略接口、部分覆盖索引摘要计数、`/api/state` ETag 304 与 catalog 缓存、日志尾部增量缓存；同时修复 `/api/state` 在持有 config 读锁时递归读取导致写者排队时整机接口/UI 随机死锁的超时根因，并把宿主写事务的跨进程阻塞 `flock` 收窄到纯同步落盘临界区、进入 `.await` 前释放。详见 `CHANGELOG.md` 3.15.0 与 `docs/receipts-perf.json`。
- 构建（源码严格等于发布提交）：
  - `cargo build --offline --release --locked -p acumen-host`（产物 28,985,248 B，sha256 `6bc457611a7644ca35d87eb87744b9f1998ec0a349ddd6402cc53c2a31fe2133`）；
  - `target/release/acumen assets pack --dir res/console --out dist/build-3.15.0/console-assets --version 3.15.0`（27 资源 + `bundle.json`，sha256 `f065dd633bddb0059e0b7328b34985cc6266e82aa7842ed886dfc33dd6ec84cb`）；
  - 复制 3.14.0 矩阵目录为 `dist/acumen-v3-android-arm64-3.15.0`，替换宿主、oai 1.10.0 签名包/manifest 与控制台资源，重新 `repo init` + `repo publish` 28 包并更新 `build-meta.json` 后，`pack_release.py --version 3.15.0` 生成 4 个归档：host gz 11,890,357 B、offline 63,385,552 B、repo 51,178,624 B、SDK 24,030 B 与 `SHA256SUMS`。
- 测试：`cargo test --offline --locked --workspace` **134 passed / 0 failed / 10 ignored**；官方 `scripts/run_suite.py --jobs 3` 全量 **38/38 通过**（431.73s，CPU 1226.79s），含 `tests/receipts.py` 27/27、`console.py`（`ui_audit` 43/43、回执 Chromium 20/20、稳定性 13/13、交互 11/11、生命周期全过）、`console_pro.py` 69/69、`redesign.py` 61/61、`ui_prod_check.py`、`install.py` 等；性能证据 `docs/receipts-perf.json`（百万行活跃失败计数 SQL 约 22.7ms→0.0039ms，Rust Db 口径 >150×；批量对账 80 条同群回执 1 次 HTTP、批写预编译语句 600→1）。
- 发布：`acumen repo publish-console`（28 文件）+ `repo publish-core`（11,906,978 B，sha256 `f4df1640a9a64ea721a488b2b179f76b9711f584dfb663448c2e0b56ea3290bd`）写入基于线上 v27 的 `dist/publish-3.15.0/repo`；`publish_repo.py bot … --skip-identical dist/publish-oai-1.10.0/repo --allow-missing-targets` 跳过 164 基线、上传 **32 文件**；线上 `timestamp` 保持 v27、`console/latest.json` 与 `core/latest.json` 均为 3.15.0、`console/3.15.0/bundle.json` 与 core gz sha256 均与本地一致。
- 生产升级与验证（`~/dev/acumen3`）：`scripts/acumen stop` → 备份 `~/dev/backups/acumen3-pre-3.15.0-20261225-205955`（`bin/config.toml/resources/state/trust/run/migration`，59,486,135 B）→ 旧宿主留 `bin/acumen.prev`（3.14.0）、替换 `bin/acumen` 3.15.0 → `assets install --src dist/build-3.15.0/console-assets`（27 文件，bundle 3.15.0）→ 启动 PID 17885。核验：host/console 3.15.0、28 包/20 启用、双 Satori（red/wechat）online+events_live、`worker_errors=[]`、doctor ok、config validate ok、启动初期日志 0 warn/error（随后真实群消息触发 anti_recall 2 条已删除媒体读取 404/内部 media url 业务失败日志，非插件错误，`worker_errors=[]`）、DB 迁移已加 `media_kind/media_size/track_since_ms` 与 4 个活跃集部分索引、回执 `unresolved=0 / failed=2 / failed_dismissed=29`（2 条为升级前旧宿主已误判的 video_parse 历史记录，新界面已提供逐条核对/不再提醒与批量消除）、`update check` 读取 console/core 3.15.0（TUF 353 历史目标/28 可见，无插件更新）；生产只读 UI 巡检 **22/22**（`docs/prod-ui-results-3.15.0.json`，未向真实群发送测试消息）。证据 `docs/release-3.15.0.json`、`docs/production-3.15.0.json`、`docs/receipts-results.json`、`docs/receipts-perf.json`、`docs/test-suite-results.json`。
- 回退：恢复备份目录 `~/dev/backups/acumen3-pre-3.15.0-20261225-205955`（含 3.14.0 宿主与 console 3.14.3 资源、config/state/trust）后 `scripts/acumen start`；或 `bin/acumen.prev` 配 console/3.14.3（DB 迁移为新增列/索引，旧宿主可忽略）。

## 3.14.2（2026-12-25，仅 oai 1.10.0 插件热更新）

- 版本：oai 1.10.0（epoch 1）；宿主保持 3.14.0，控制台已另行热更到 3.14.3（并行会话 `ae568fe`，tag `v3.14.3-console`），其余 27 个插件包不变；oai 功能代码提交 `b6d81e7`，最终发布代码 `015857a`（只多两个测试基建修复与 `ui_prod_check.mjs` 稳定化），tag `v3.14.2`。
- 构建：`cargo build --locked --offline --release -p acumen-oai`（`grep -aF` 字符串探针确认新二进制非陈旧）；`python3 scripts/build_matrix.py --profile release --no-build --only oai --out dist/build-oai-1.10.0 --version 3.14.0` → `oai.apkg` 8,574,123 B（sha256 `a13a21624e962d38…`）。
- TUF v27：以线上核对一致的 v26 `dist/publish-oai-1.9.0/repo`（`26.targets.json` sha256 `d172eae0…`）复制到 `dist/publish-oai-1.10.0/repo`，`acumen repo publish` 仅新增 oai 1.10.0（353 历史目标）；`publish_repo.py bot … --skip-identical dist/publish-oai-1.9.0/repo --allow-missing-targets` 上传 4 文件（目标包 + 27.targets/27.snapshot/timestamp），跳过 162 相同基线；线上 timestamp v27、snapshot/targets 哈希链与目标包 HTTPS 下载（8,574,123 B，sha256 一致）全部核对通过。阿里云仅承载更新分发仓库（不再挂 bot 进程），本次无需在云上启动 bot 守护。
- 生产（`~/dev/acumen3`）：备份 `~/dev/backups/acumen3-pre-oai-1.10.0-20261225-154800` 后 `~/dev/acumen3/bin/acumen install dist/build-oai-1.10.0/packages/oai.apkg --root ~/dev/acumen3` 热替换（oai 1.9.0→1.10.0，generation 216→217，宿主 PID 23236 不变）；oai worker reload 为 1.10.0（worker generation 22，alive=true），doctor ok、config validate ok、双 Satori online+events_live、worker_errors=[]、日志尾 300 条 warn/error 0、回执 unresolved=0（failed 4 均为升级前 video_parse 历史回执）、update check 读到 353 目标（oai 无待更新）、生产只读 UI 巡检 21/21（`docs/prod-ui-results-3.14.2.json`）。未向真实群发送测试消息；正式签名包在隔离 mock 实例完成端到端卡片与缓存冒烟（`docs/oai-release-pkg-smoke.json`）。
- 测试：oai 单测 15/15、`cargo test -j 3 --offline --locked --workspace` 全过（{tot_p} passed / {tot_i} ignored）、`tests/plugins.py` 303/303、`tests/config_truth.py` 17/17、`tests/oai_ext.py` {oe_count}/{oe_count}、全量 `scripts/run_suite.py --jobs 3` 37/37（431.61s）。顺带修复测试基建脆弱点：`tests/ai_news.py` 写死的 `2026-12-24T02:00:00Z` 在北京时间 12-25 10 点后滑出 24h 窗口改为相对当前时间；`tests/ai_news_cards.py` 不再读取易失的 `$PREFIX/tmp/schema_audit.json`（内联 38 个历史 writeonly 键常量）；`tests/ui_prod_check.mjs` 的 `dock_glass` 等指示灯过渡收敛再断言（修复 3.14.3 新几何断言在动画中途竞态失败）；`dist/release-2.1.1` 基线从 GitHub Release v2.1.1 官方包恢复。
- GitHub Release v3.14.2：`oai-1.10.0-e1-android-aarch64-termux.apkg`、`notes.md`、`SHA256SUMS-3.14.2.txt`。证据 `docs/release-3.14.2.json`、`docs/production-3.14.2.json`、样张 `docs/screenshots/oai-cards/`。



唯一必保平台 **Android Termux**（`android/aarch64/termux`），桌面按需本机编译，不设云端 CI。

## 3.14.1（2026-12-25，仅 oai 1.9.0 插件热更新）

- 版本：oai 1.9.0（epoch 1）；宿主/控制台保持 3.14.0，proto 3.7.0、sdk 3.8.0，其余 27 个插件包不变。修复号主 manual_self 消息被当机器人回声丢弃导致 oai 指令无响应；全局指令兼容线上 `!` 前缀并容忍全角符号/错误参数。
- 构建：`cargo build --locked --offline --release -p acumen-oai`；`python3 scripts/build_matrix.py --profile release --no-build --only oai --out dist/build-oai-1.9.0 --version 3.14.0` → `oai.apkg` 8,247,383 B（sha256 bfe1aa9a…）。
- TUF v26：以本地与线上一致的 v25 `dist/publish-3.14.0/repo` 为基线复制到 `dist/publish-oai-1.9.0/repo`，`acumen repo publish` 仅加入 `oai-1.9.0-e1-android-aarch64-termux.apkg`（352 历史目标）；`publish_repo.py bot … --skip-identical dist/publish-3.14.0/repo --allow-missing-targets` 上传 4 文件（目标包 + 26.targets/26.snapshot/timestamp）、跳过 159 相同基线；线上 metadata 与目标包哈希已核对一致。
- 生产（`~/dev/acumen3`）：备份 `~/dev/backups/acumen3-pre-oai-1.9.0-20261225-083458` 后直接 `acumen install dist/build-oai-1.9.0/packages/oai.apkg --root ~/dev/acumen3` 热替换 worker（宿主 PID 17803 不变，1.8.1→1.9.0，generation 216）；doctor/config validate ok、双 Satori online+events_live、worker_errors=[]、回执 failed 0/unresolved 0、update check v26。
- 回退：`acumen rollback oai --root ~/dev/acumen3` 或恢复备份目录内 oai/state/packages。
- GitHub Release v3.14.1：`oai-1.9.0-e1-android-aarch64-termux.apkg`、`notes.md`、`SHA256SUMS-3.14.1.txt`。

## 3.14.0（2026-12-25，功能库重做与玻璃 Dock 横滑切换）

- 版本：宿主/控制台 3.14.0；proto 3.7.0、sdk 3.8.0、28 个插件包全部不变；TUF 保持 v25（351 历史目标）。仅发布 console/3.14.0（28 文件）与 core/3.14.0（core.json + 11,805,417 B gz）及各自 latest.json。
- 构建：`cargo build --offline --release -p acumen-host`（3.14.0）；`target/release/acumen assets pack --dir res/console --out dist/build-3.14.0/console-assets --version 3.14.0`（27 文件 + bundle.json）；复制 3.13.0 矩阵目录为 `dist/acumen-v3-android-arm64-3.14.0` 并替换宿主与 console-assets，更新 build-meta 后 `pack_release.py --version 3.14.0` 生成 4 个归档（host gz 11,788,033 B、offline 63,592,075 B、repo 51,497,445 B、SDK 24,042 B）与 SHA256SUMS。
- 发布：`acumen repo publish-console` + `repo publish-core` 写入 `dist/publish-3.14.0/repo`；`publish_repo.py bot dist/publish-3.14.0/repo --skip-identical dist/publish-3.13.0/repo --allow-missing-targets` 上传 32 文件、跳过 128 相同基线；生产 `update_remote` 自动读到 console/core 3.14.0。
- 生产升级（~/dev/acumen3）：`scripts/acumen stop` → 备份 `~/dev/backups/acumen3-pre-3.14.0-20261225-081053`（bin/config/resources/state/trust/run/migration，30 MB）→ 旧宿主留 `bin/acumen.prev`、替换 `bin/acumen` 3.14.0 → `assets install --src dist/build-3.14.0/console-assets --root ~/dev/acumen3`（27 文件，bundle 3.14.0）→ `scripts/acumen start`。
- 生产状态读取：宿主/控制台 3.14.0、28 包/20 启用、双 Satori online+events_live、worker_errors=[]、未决回执 0、remote console/core 3.14.0。按用户要求发布前停止其余测试与重复巡检。证据 `docs/production-3.14.0.json`、`docs/release-3.14.0.json`。
- 回退：恢复备份目录；或 `bin/acumen.prev` 配 console/3.13.0。

## 3.13.0（2026-12-25，Web 控制台工作台式改版）

- 版本：宿主/控制台 3.13.0；proto 3.7.0、sdk 3.8.0、28 个插件包全部不变；TUF 保持 v25（351 历史目标）。仅发布 console/3.13.0 与 core/3.13.0 + 各自 latest.json（基于线上 v25 metadata 基线打包，`publish_repo.py bot dist/publish-3.13.0/repo --skip-identical dist/publish-3.12.0/repo --allow-missing-targets` 上传 30 文件、跳过 100 相同基线；线上 core/console/latest 哈希与本地一致；HTTPS 拉取 core gz 11,806,346 B 哈希一致）。
- 构建：`cargo build --locked --release -p acumen-host`（仅宿主变化）；`target/release/acumen assets pack --dir res/console --out dist/build-3.13.0/console-assets --version 3.13.0`（25 文件 + bundle.json）；复制 3.12 矩阵目录 → 3.13.0 并替换宿主/console-assets，`pack_release.py --version 3.13.0` 生成 4 个归档 + SHA256SUMS。
- 生产升级（~/dev/acumen3）：停服 → 备份 `~/dev/backups/acumen3-pre-3.13.0-20261225-054832`（3.3G，含 bin/config/data/packages/resources/run/state/trust，排除可重建的 data/search.db*）→ 替换 `bin/acumen` 3.13.0 → `assets install --src dist/build-3.13.0/console-assets --root ~/dev/acumen3` → `sv up acumen3`。search 索引复用零重建（3,018,291 行）。
- 生产验证：宿主/控制台 3.13.0、28 包/20 启用、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、启动后宿主日志 0 warn/error、回执 failed 0/dismissed 25/unresolved 0、update check v25（0 更新）、remote console/core 3.13.0、生产只读 UI 巡检 19/19；证据 `docs/production-3.13.0.json`、`docs/release-3.13.0.json`、`docs/prod-ui-results.json`。
- 回退：恢复 `~/dev/backups/acumen3-pre-3.13.0-20261225-054832`；或 `acumen update rollback-core --root ~/dev/acumen3`（bin/acumen.prev 保留 3.12.0）配 console/3.12.0。

## 3.12.0（2026-12-25，Web UI 人性化重构与更新引擎）

- 版本：宿主/控制台 3.12.0；proto 3.7.0、sdk 3.8.0 不变；28 个插件因 manifest 分类统一全部补丁升版（oai 1.8.1、ambient 1.6.1、ai_news 1.2.1、stats 1.2.1、welcome 1.2.1、help 1.1.2、gles 1.0.7、autoreply 1.1.2、webshot 1.1.3、其余见 docs/release-3.12.0.json，epoch 1）。
- 构建：`cargo build --locked --release --workspace`；`python3 scripts/build_matrix.py --profile release --no-build --out dist/acumen-v3-android-arm64-3.12.0 --version 3.12.0`（packs 28 包 + console-assets）；`python3 scripts/pack_release.py --matrix-dir dist/acumen-v3-android-arm64-3.12.0 --out dist/release-3.12.0 --version 3.12.0`。
- 产物：acumen-3.12.0-android-aarch64.gz（13,715,230 B）、acumen-v3-3.12.0-offline.tar.gz（65,542,417 B）、acumen-v3-3.12.0-repo.tar.gz（51,497,445 B）、acumen-sdk-3.8.0.tar.gz（24,019 B）、SHA256SUMS(-3.12.0.txt)、notes.md、install.sh；GitHub Release v3.12.0 8 资产。校验值见 dist/release-3.12.0/pack-release-meta.json 与 docs/release-3.12.0.json。
- TUF v25：从线上拉回 metadata 基线；`acumen repo publish --dir dist/publish-3.12.0/repo <28 apkg>` → targets/snapshot/timestamp 25，28 个新包目标，历史 351 目标；`repo publish-console --assets ... --version 3.12.0` → console/3.12.0（16 资源 + bundle + latest.json）；`repo publish-core --binary ... --version 3.12.0` → core/3.12.0/{core.json,acumen-3.12.0-android-aarch64.gz} + latest.json。`publish_repo.py bot repo --skip-identical base --allow-missing-targets` 上传 52 文件、跳过 50 相同基线文件；线上 metadata/core/console 哈希与本地一致。publish_repo.py 的 INSTALL 允许 console/latest.json 与 core/latest.json 原子覆盖，其余文件保持不可变冲突检测。
- 阿里云：`/var/www/bot-updates/acumen-v3/console/3.12.0/`、`console/latest.json`、`core/3.12.0/`、`core/latest.json`；同步更新 Caddy 路由 `/etc/caddy/routes/40-bot-updates.caddy` 的 acumenV3 正则（允许 console/latest.json、console/<版本>/*、core/latest.json、core/<版本>/{core.json,acumen-*.gz}），备份为 40-bot-updates.caddy.bak-3.12.0 后 `systemctl reload caddy`。旧版本目录与旧 metadata/targets 保留。
- 生产升级（~/dev/acumen3）：停服后备份 ~/dev/backups/acumen3-pre-3.12.0-20261225-043316（4.4G，bin/packages/resources/state/trust/run/config/data，排除旧 search.db 拷贝并单独备份）；复制宿主 3.12.0 → assets install console 3.12.0（16 文件）→ update settings --auto true → 本地安装 28 个 3.12.0 签名包 → sv up acumen3。3.11.x 的 search.db 保持复用无重建。
- 生产验证：宿主/控制台 3.12.0、28 包/20 启用、双 Satori online+events_live、worker_errors=[]、doctor/config validate ok、启动后 0 warn/error、回执 failed 0/dismissed 25/unresolved 0、update check v25（351 历史目标/28 可见/0 更新）、remote console/core 3.12.0、auto=true；生产只读 UI 巡检 7/7（docs/prod-ui-results.json、docs/screenshots/prod-*.png）；证据 docs/production-3.12.0.json、docs/release-3.12.0.json。
- 自动更新与安全更新：UpdateConfig auto 默认 true；auto_loop 到期随时刷新元数据、仅在维护窗口内应用；插件沿用原热更新，控制台资源从 console/latest.json 拉取 bundle 逐文件校验后原子替换（Assets 检测 bundle.json 签名变化热加载，无需重启）；宿主核心从 core/latest.json 拉取签名清单与 gzip，校验平台/签名/大小/解压哈希/ELF 后原子替换并保留 .prev，按 ACUMEN_POWER_RESTART_CMD 安全重启；启动 on_start 等待健康窗口标记 healthy，连续两次未健康自动回退旧版并重启。测试见 tests/update_assets.py。
- 回退：宿主/控制台/插件恢复 ~/dev/backups/acumen3-pre-3.12.0-20261225-043316；或 TUF v24 旧目标仍在线，旧 console/3.11.1 保留；核心可用 acumen update rollback-core --root ~/dev/acumen3 或替换 bin/acumen.prev 后重启。




## 3.11.x 产物与版本关系

- 3.11.0：宿主/控制台 3.11.0、sdk 3.8.0（proto 3.7.0）、oai 1.8.0、ambient 1.6.0；其余 26 个插件复用已验证包；TUF 在线上 v23 基线上增量发布 **v24**（323 目标，上传 5 文件 = oai 1.8.0 / ambient 1.6.0 + 24.targets/24.snapshot/timestamp，跳过 48 相同基线；后续 3.11.1 插件不变，TUF 保持 v24 不动）。
- 3.11.1：仅宿主/控制台补丁（FTS schema v2 高频词性能修复 + 会话分面上限 500）；oai/ambient 与其余插件包不变，SDK 仍 3.8.0；已发布 GitHub Release v3.11.1（8 资产：`acumen-3.11.1-android-aarch64.gz`、`acumen-v3-3.11.1-offline.tar.gz`、`acumen-v3-3.11.1-repo.tar.gz`、`acumen-sdk-3.8.0.tar.gz`、`notes.md`、`SHA256SUMS-3.11.1.txt`、`SHA256SUMS`、`install.sh`）与 console/3.11.1。
- 离线整包/repo 快照 = 28 个包（3.11.0 已验证的 oai 1.8.0、ambient 1.6.0 + 其余 26 个原包）+ 3.11.1 宿主/控制台资源；同版本包不重签不覆盖 TUF 目标。
- 3.11.1 发布步骤：`cargo build --locked --release -p acumen-host`；`target/release/acumen assets pack --dir res/console --out dist/build-3.11.1/console-assets --version 3.11.1`；复制 `dist/acumen-v3-android-arm64-3.11.0` → `-3.11.1` 并替换宿主/console-assets；`pack_release.py --matrix-dir ... --out dist/release-3.11.1 --version 3.11.1`；控制台资源 tar 原子发布到 `/var/www/bot-updates/acumen-v3/console/3.11.1/`（保留旧版本）。TUF 无插件变更不重发。
- 生产升级（`~/dev/acumen3`）：停服并整目录备份 → 复制 `bin/acumen` 3.11.1 → `assets install --src dist/build-3.11.1/console-assets --root ~/dev/acumen3` → 启动；3.11.1 首启发现 schema 1/旧表自动清空 `data/search.db` 并在后台重建 schema v2（约 4 分 40 秒，期间双 Satori 正常收发），重启复用现有索引。回退到 3.11.0 可用 `~/dev/backups/acumen3-pre-3.11.1-20261225-024856` 或更早的 `acumen3-pre-3.11.0-20261225-023804`（含完整 data/search.db）。
- 隔离离线安装验收：`ACUMEN_SANDBOX_BASE` 下 `install.sh --offline-tar dist/release-3.11.1/acumen-v3-3.11.1-offline.tar.gz --root <沙箱>/root --yes --no-root --no-service --no-start --no-bots` → 3.11.1 / 28 包 / doctor ok / config validate ok / console bundle 3.11.1 / 真实 `~/.shortcuts` 哈希不变。
- 生产只读验收：doctor/config validate ok、双 Satori online+events_live、worker_errors=[]、启动后 warn/error 0、回执 failed 16/dismissed 9/unresolved 0/升级后新增失败 0、update check v24（323 目标/更新 0）、索引 schema 2 就绪 3,017,649+ 条（pending 0，约 1.17 GiB，重建后重启复用零重建）；生产 UI 只读巡检 6/6（`docs/prod-ui-results.json`、`docs/screenshots/prod-*.png`）；性能基准 `docs/memory-bench.json`；证据 `docs/production-3.11.1.json`、`docs/release-3.11.1.json`。

# 历史：3.10.0 发布与 TUF 分发

唯一必保平台 **Android Termux**（`android/aarch64/termux`），桌面按需本机编译，不设云端 CI。

## 本版构建与产物

```sh
python3 scripts/build_matrix.py --profile release --only oai,ambient --out dist/build-3.10.0
# 合并 3.9.0 已验证包的 26 个原包 + 新 oai/ambient 包，重建本地演示 repo 后打包：
python3 scripts/pack_release.py --matrix-dir dist/acumen-v3-android-arm64-3.10.0 --out dist/release-3.10.0 --version 3.10.0
```

产物：`acumen-3.10.0-android-aarch64.gz`、`acumen-v3-3.10.0-offline.tar.gz`、`acumen-v3-3.10.0-repo.tar.gz`、`acumen-sdk-3.7.0.tar.gz`、`SHA256SUMS-3.10.0.txt`。离线整包与 repo 快照必须合并 3.9.0 原有的 26 个未变插件包（重新编译会产生不同哈希，同版本不可覆盖 TUF 目标）。

## 控制台资源

`build_matrix.py` 用 `assets pack --dir res/console --out console-assets --version 3.10.0` 生成签名 bundle（含 app.js/pro.css 等 12 个文件 + bundle.json）；发布到阿里云 `/var/www/bot-updates/acumen-v3/console/3.10.0/`，保留旧版本；生产 `acumen assets install --src <console-assets> --root ~/dev/acumen3`。冻结验签域 `acumen2-console-v1\n`、`acumen2-package-v1\n` 与魔数 `AC2PKG01` 不改。

## 插件版本与 TUF

- 3.10.0 升版插件：oai 1.7.0、ambient 1.5.0；宿主 3.10.0、控制台 3.10.0；proto/sdk 3.7.0 未变。其余 26 个插件保持 3.9.0 阶段版本（gles 1.0.6、ai_news 1.2.0、stats 1.2.0、welcome 1.2.0、lurker 1.1.0、keyword_guard 1.1.0、group_title 1.1.0、help 1.1.1 等）。
- TUF 增量：拉回线上 metadata（v22 + 319 目标）作基线；`acumen repo publish` 只传 oai 1.7.0 与 ambient 1.5.0 生成 v23（321 目标）；`publish_repo.py bot dist/publish-3.10.0/repo --skip-identical dist/publish-3.10.0/base --allow-missing-targets` 上传 5 文件并原子切换 timestamp；旧 metadata 与旧目标原地保留。
- 宿主新增服务 `sticker_stage` / `sticker_auto_label` 仍沿用 send_file 权限，旧插件无需新权限。

## 回退

插件：`acumen rollback <id> --root ~/dev/acumen3` 或控制台回退；宿主/控制台：使用 `~/dev/backups/acumen3-pre-3.10.0-20261225-013809` 完整备份恢复（含旧宿主二进制、packages、resources 与 config）。旧 TUF metadata v22 与旧目标仍在线上。

# 历史：3.9.0 发布与 TUF 分发

唯一必保平台 **Android Termux**（`android/aarch64/termux`），桌面按需本机编译，不设云端 CI。

## 本版构建与产物

```sh
python3 scripts/build_matrix.py --profile release --out dist/acumen-v3-android-arm64
python3 scripts/pack_release.py --matrix-dir dist/acumen-v3-android-arm64 --out dist/release-3.9.0
```

`pack_release.py` 生成并与 `install.sh` 契约对齐：

- `acumen-3.9.0-android-aarch64.gz`（宿主裸 ELF gzip）
- `acumen-v3-3.9.0-offline.tar.gz`（`acumen-v3-3.9.0-offline/{acumen,packages/*.apkg,console-assets/bundle.json,build-meta.json}`）
- `acumen-v3-3.9.0-repo.tar.gz`（TUF 仓库快照，内含 targets `*.apkg`）
- `acumen-sdk-3.7.0.tar.gz`（`acumen-sdk-3.7.0/{sdk/,proto/,README.md}`，`sdk/Cargo.toml` 相对 `../proto` 可直接作为 path 依赖）
- `SHA256SUMS-3.9.0.txt` 与 `SHA256SUMS`；GitHub Release 同时上传仓库根 `install.sh`（同名资产方便 latest/download/install.sh）。

验收：用真实 `install.sh --offline-tar dist/release-3.9.0/acumen-v3-3.9.0-offline.tar.gz --yes --root <隔离目录>` 实际安装并启动核对。

## 控制台资源

`build_matrix.py` 用 `assets pack --dir res/console --out console-assets --version <ver>` 生成签名 console bundle（含 `app.js`、`pro.css` 等全部文件）；发布到阿里云 `/var/www/bot-updates/acumen-v3/console/<版本>/`，保留旧版本目录；生产用 `acumen assets install --src <console-assets> --root <实例>` 安装（备份旧资源后原子替换）。验签域前缀 `acumen2-console-v1\n` 与包签名 `acumen2-package-v1\n`、魔数 `AC2PKG01` 为冻结的密码学域分隔符，不可改名。

## 插件版本与 TUF

- 每个插件独立语义化版本（`version` + `version_epoch=1`，`protocol 2..2`）。凡 manifest 或二进制内容改变都必须升 `version`；同一 `id+version+epoch+平台` 内容不同会被 `repo publish` 拒绝。3.7.0 升版列表：ai_news 1.2.0、ambient 1.2.0、anti_recall 1.1.0、autoreply 1.1.1、keyword_guard 1.0.1、live_remind 1.0.1、lurker 1.0.1、oai 1.4.0、stats 1.1.0、webshot 1.1.2、welcome 1.1.0、gles 1.0.5、song 1.1.1、video_parse 1.1.1，以及仅文案清理而补丁升版的 channel_info/echo/essence/gif/group_title/image_split/markdown/media/qr_scan/recall/repeater/sticker/wordcloud 1.0.1；`help` 1.1.1（二进制随新 SDK 重建，按规则补丁升版）。宿主/控制台 3.7.0；proto/sdk 3.6.0（`ConfigField`/`CommandDecl` 仅新增带 `skip_serializing_if` 的可选 UI 元数据，旧包签名字节不变）。
- TUF 发布流程（保留线上旧目标与旧 metadata，不破坏客户端信任链）：
  1. 从阿里云把现有 `/var/www/bot-updates/acumen-v3/metadata/` 拉回本地作为基线 metadata（线上 481 个 targets 约 1.8GB 无需拉回，旧 target 文件原地保留）。
  2. 用 3.7.0 的签名包对基线 repo 执行 `acumen repo publish --dir <repo> <仅升版插件的 .apkg...>`，生成递增的 targets/snapshot/timestamp 版本；不传未升版插件以免同版本冲突。
  3. `python3 scripts/publish_repo.py bot <repo> --skip-identical <基线metadata目录> --allow-missing-targets`：校验 metadata 链与本地存在的 target 哈希、跳过与基线相同的旧 metadata、只上传新 metadata（19.*/timestamp）与 28 个新包（本次 31 文件），新文件 .new 原子落盘、最后原子切换 `timestamp.json`；旧 targets 与旧 metadata 保留可回退。阿里云 TUF URL 保持 `https://120.26.241.127/bot-updates/acumen-v3`，生产 `update.repositories` 不变。
  4. 上传后核对线上与本地 metadata sha256，生产 `acumen update check` 应读到相同版本与收敛后的可更新列表。
- 单插件增量发布同样适用：`build_matrix.py --only <feature>` 打包 → 基线 repo `repo publish` → `publish_repo.py --skip-identical`。

## 回退

- 插件：TUF 旧目标与旧 metadata 版本保留；`acumen rollback <id> --root <实例>` 或控制台回退按钮热替换上一版本；生产备份目录可整体恢复。
- 宿主/控制台：保留备份的旧二进制、`state/packages.json`、`resources/` 与 `config.toml`。

## 3.9.0 升版插件（相对 3.8.0 基线）

- 宿主 3.9.0、proto/sdk 3.7.0（未变，不重签全部插件）、控制台资源 3.9.0（共享表情墙 M3E 界面）。
- 升版插件：oai 1.6.0、ambient 1.4.0；其余 26 个插件保持 3.8.0 阶段版本（gles 1.0.6、ai_news 1.2.0、stats 1.2.0、welcome 1.2.0、lurker 1.1.0、keyword_guard 1.1.0、group_title 1.1.0 等），离线整包复用其已验证 apkg。
- 宿主新增共享表情库（data/social/stickers + 服务 + 控制台 API）与 send_file 的 sticker 子类型；旧插件二进制继续兼容运行，不需要声明新权限（表情服务沿用 send_file）。
- 本版 TUF 从线上 v21 基线增量发布：拉回 metadata 基线，用 2 个新插件包执行 `acumen repo publish`，再 `publish_repo.py bot <repo> --skip-identical <基线metadata目录> --allow-missing-targets`，只上传 2 个新包与新 metadata，线上约 v22。
