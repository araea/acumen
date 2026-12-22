# 知微 Acumen 2.0

群聊机器人。单仓 Rust 虚拟工作区：宿主负责 Satori 协议接入、身份与权限、路由、记录与查询、任务、回执、帮助与管理；业务功能是独立编译、单独签名、按功能选装的 Termux arm64 原生可执行包。默认只构建宿主。

## 构建与开发

```sh
cargo build                                   # 只构建宿主 acumen2（默认工作区成员）
cargo build -p acumen-echo -p acumen-repeater -p acumen-ai-news
target/debug/acumen2 dev echo                 # 隔离实例 + 模拟 Satori + 热替换 + 实时控制台
```

`dev` 监听插件源码；保存后只检查、构建、签名并换载该包，宿主 PID、二进制与 Satori 连接不变，失败保留上一版。只改 manifest 的帮助/配置说明不触发 Rust 编译；控制台资源直接热加载。实例根与程序版本、工作目录无关（默认 `~/.local/share/acumen2`，可用 `--root` / `ACUMEN2_HOME`）。

## 主要命令

| 命令 | 说明 |
| --- | --- |
| `acumen2 serve --root <实例>` | 启动宿主、Satori 连接、调度器、自动更新与回环控制台 |
| `acumen2 status` / `doctor` / `list` | 运行状态、环境与依赖诊断、已装包 |
| `acumen2 install <包.apkg>` / `remove <包>` | 验签安装、卸载（配置与数据保留） |
| `acumen2 enable <功能>` / `disable <功能>` | 功能开关 |
| `acumen2 lock <包>` / `unlock <包>` / `rollback <包>` | 锁版、回滚 |
| `acumen2 repo init/publish --dir <目录>` | 发布 TUF 元数据与不可变目标 |
| `acumen2 update check/apply/catalog/settings` | 检查、确认更新、目录、自动更新与维护窗口 |
| `acumen2 assets pack/install` | 签名控制台资源包与验签安装 |
| `acumen2 migrate --from <旧实例> --plan` / `--apply <计划>` / `--verify` / `--rollback` | 1.x 迁移预览、备份切换、校验与无损回退 |
| `acumen2 keygen` / `pack` | 生成信任与发布密钥、打包签名 |
| `acumen2 dev <功能>` | 开发闭环 |

完整说明见 [docs/v2/README.md](docs/v2/README.md)、[包与仓库](docs/v2/PACKAGES.md)、[迁移](docs/v2/MIGRATION.md)、[性能与验收](docs/v2/PERFORMANCE.md)。

## 现状边界

- 已完成并验收：工作区/协议/SDK、按需进程与代次热替换、发送权与回执、SQLite 历史、Satori 重连与游标、TUF 仓与更新器、验签控制台资源与 M3E 界面、迁移预览/备份/切换/回退、故障注入 51 项。
- 已迁移签名插件：echo、repeater、ai_news。其余 1.x 业务保留在 `legacy/`（不参与默认构建，宿主不静态引用），对应配置与数据由迁移器原样备份保留；生产 1.x 实例未切换。
- 旧 1.x 安装与说明见 [legacy/README-1.x.md](legacy/README-1.x.md)。

验收脚本：`python3 tests/v2_e2e.py`（隔离实例与模拟 Satori）、`python3 scripts/v2/bench.py`（性能对比）。
