# 插件独立发版与阿里云 TUF 增量上传

更新时间：2026-12-24（宿主 3.4.3 / 插件独立语义版本 epoch 1）。适用于只改一个插件、不升级宿主的发版。

## 结论

阿里云插件仓库已支持单插件独立上传，不需要全量重传：包按 `build_matrix.py --only <feature>` 单独打包，`acumen2 repo publish` 只把新包并入下一版 metadata，`scripts/v3/publish_repo.py --skip-identical` 只上传新目标与新的 metadata/timestamp（与线上基线逐字节比对，相同文件跳过）。实测 gles 1.0.1：上传 4 个文件（1 个目标包 + 11.targets/snapshot + timestamp），跳过 288 个相同文件。

## 步骤

1. 升插件版本：改 `crates/plugins/<feature>/Cargo.toml` 的 `version`、`manifest.json` 的 `version` 与 `Cargo.lock` 对应条目；宿主、其余插件和 `version_epoch` 保持不变。
2. 测试与构建：`cargo test --locked -p acumen-<crate>`（Python 验收脚本按功能跑）与 `cargo build --release --locked -p acumen-<crate>`。
3. 单包打包：
   ```sh
   python3 scripts/v3/build_matrix.py --profile release --no-build --only gles --out dist/release-gles-1.0.1
   ```
   产物在 `dist/release-gles-1.0.1/packages/<feature>.apkg`，文件名由 host `repo publish` 按 `<id>-<version>-e<epoch>-<os>-<arch>-<abi>.apkg` 生成。
4. 生成下一版 metadata：复制最近一次完整仓库（与线上 metadata/timestamp 哈希一致）作为工作基线，再并入新包：
   ```sh
   cp -a dist/release-3.4.3/repo dist/publish-gles-1.0.1/repo
   target/release/acumen2 repo publish --dir dist/publish-gles-1.0.1/repo dist/release-gles-1.0.1/packages/gles.apkg
   ```
   `repo publish` 只读当前最大 targets 版本并生成下一版 targets/snapshot/timestamp；同 id+version+epoch+平台内容不同会直接拒绝（必须升版本）。
5. 增量上传到线上并把基线用于跳过相同文件：
   ```sh
   python3 scripts/v3/publish_repo.py bot dist/publish-gles-1.0.1/repo --skip-identical dist/release-3.4.3/repo
   ```
   顺序为：sha256sum 校验 → 不可变目标与 metadata 版本文件以 `.new` 原子落盘 → 最后原子切换 `timestamp.json`；冲突的不可变文件直接失败。
6. 核对线上与本地哈希：
   ```sh
   sha256sum dist/publish-gles-1.0.1/repo/metadata/timestamp.json dist/publish-gles-1.0.1/repo/metadata/11.targets.json
   ssh bot 'sha256sum /var/www/bot-updates/acumen-v3/metadata/timestamp.json /var/www/bot-updates/acumen-v3/metadata/11.targets.json'
   ```
   生产实例 `acumen2 update check --root ~/dev/acumen3` 应读出同一组 `targets_version/snapshot_version/timestamp_version`。
7. 生产安装新包（热更，不断开宿主）：`acumen2 install <apkg> --root ~/dev/acumen3`；watcher 只热替换受影响插件的 worker，宿主 PID 与其它插件不变。改生产前备份 config/state/packages/resources/trust 与插件数据。
8. GitHub Release：tag 对应版本号（只发插件时沿用下一个补丁/版本号，例如 v3.4.4），附件放该插件 apkg 与 SHA256SUMS，说明只写本版真实改动。

## 控制台资源

改 `res/console-v2` 时单独发布控制台资源（独立签名 bundle 与版本目录）：
`python3 scripts/v3/build_matrix.py ...` 会生成 `console-assets/`（版本取 `docs/v3/release-meta.json`）；上传到 `/var/www/bot-updates/acumen-v3/console/<版本>/` 只新增该版本目录，旧版本保留；生产安装用 `acumen2 assets install --src <console-assets> --root ~/dev/acumen3`（兼容 `--dir`）。

## 回退

- 插件：TUF 旧目标与 metadata 版本文件保留；`acumen2 rollback <id> --root ~/dev/acumen3`（或控制台回退按钮）热换回上一版本；生产备份目录亦可整体恢复。
- 宿主：保留备份目录旧二进制与 packages 树。
