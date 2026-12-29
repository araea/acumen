# 知微 Acumen

常驻 Android Termux 的群聊机器人。

## 安装与使用

```sh
curl -fsSL https://120.26.241.127/bot-updates/acumen-v3/install.sh | bash
acumen console   # 打开本机 Web 控制台
acumen           # 查看全部命令
```

## 代码结构

- `crates/host`：宿主进程（生命周期、权限、调度、存储、协议编排、Web 控制台 API）。
- `crates/proto` / `crates/sdk`：宿主-插件协议类型、SDK 与运行时接口。
- `crates/adapter` / `crates/mock-satori`：Satori 适配与确定性 mock。
- `crates/plugins/*`：业务插件（OAI、GLES、点歌、视频解析等），清单声明配置/指令/面板。
- `res/console-src` → `res/console`：Web 控制台源码与构建产物。
- `contracts/satori-link/v1`：适配器契约 schema 与 fixtures。
- `scripts/`：构建、资产、发布与本机部署脚本。

## 常用命令

```sh
node scripts/build_console.mjs        # 构建 Web 控制台
scripts/araea check host              # 宿主编译与边界检查
scripts/araea check plugin oai        # 检查单个插件
scripts/araea build fast --all        # 快速构建全部二进制
scripts/araea release --version X --prev Y
```

配置示例见 `config.example.toml`；文档索引见 `docs/`。
