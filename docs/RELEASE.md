签名密钥位于 `~/.config/acumen/keys`；`scripts/release_fast.py` 串联构建、矩阵打包、TUF、云发布与本机部署，`publish_repo.py` 发布阿里云，`deploy_local.sh` 原子升级。发版需同步 `install.sh` 默认版本与信任根、`docs/release-meta.json`。
