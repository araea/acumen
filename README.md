# Acumen

Android Termux 上运行的群聊机器人宿主。

## 使用

```sh
curl -fsSL https://120.26.241.127/bot-updates/acumen-v3/install.sh | bash
acumen console
```

- [配置示例](config.example.toml)
- [插件目录](crates/plugins/)
- [控制台源码](res/console-src/)
- [发布脚本](scripts/release_fast.py)

## 功能

- 宿主、权限、调度、存储与协议：[crates/host](crates/host/)
- 发送前媒体物化（远端链接统一下载、校验、上传与 TTL 缓存）：[crates/host/src/outbound_media.rs](crates/host/src/outbound_media.rs)
- 插件协议与 SDK：[crates/proto](crates/proto/)、[crates/sdk](crates/sdk/)
- QQ/Satori 适配：[crates/adapter](crates/adapter/)
- OAI：[crates/plugins/oai](crates/plugins/oai/)
- Ambient：[crates/plugins/ambient](crates/plugins/ambient/)
- 网页截图：[crates/plugins/webshot](crates/plugins/webshot/)
- 入群欢迎：[crates/plugins/welcome](crates/plugins/welcome/)

实现以源码、manifest 和配置定义为准。
