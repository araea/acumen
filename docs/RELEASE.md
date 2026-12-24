# 发布与 TUF 分发（3.10.0）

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
