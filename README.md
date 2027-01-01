# 知微 Acumen

Android Termux 上运行的群聊机器人宿主。默认只安装核心与 Web 控制台，插件按需安装。

## 安装与使用

```sh
curl -fsSL https://120.26.241.127/bot-updates/acumen-v3/install.sh | bash
acumen console
```

- 需要随包插件时加 `--with-plugins`。
- 网页控制台「发现新功能」支持按需安装与批量管理。
- 本地批量安装：`acumen install --batch <目录|清单>`
- 批量卸载：`acumen remove --batch <目录|清单>` 或 `acumen remove <id>...`
- 在线批量更新：`acumen update check && acumen update apply`

## 代码结构

- 宿主、权限、调度、存储、协议编排与控制台：[crates/host](crates/host/)
- 协议与 SDK：[crates/proto](crates/proto/)、[crates/sdk](crates/sdk/)
- QQ / Satori 适配：[crates/adapter](crates/adapter/)
- 插件示例：[crates/plugins/echo](crates/plugins/echo/)
- 控制台源码与设计系统：[res/console-src](res/console-src/)
- 卡片设计系统（Lumen Folio 2030 契约）：[docs/CARD_FOLIO_2030.md](docs/CARD_FOLIO_2030.md)
- 群务回复卡片（Lumen Folio 2030「治理簿册」）：[docs/GROUP_FOLIO_2030.md](docs/GROUP_FOLIO_2030.md)
- Qwen Image 3.5 与 OAI/Ambient Harness（参考图管线、多图并行与回复护栏）：[docs/QWEN_IMAGE_HARNESS.md](docs/QWEN_IMAGE_HARNESS.md)
- AI 资讯「资讯刊本」与 AIHOT API v2.0.0 适配：[docs/NEWS_FOLIO_2030.md](docs/NEWS_FOLIO_2030.md)
- 抖音原生解析契约（移动分享页 SSR + 无水印直链）：[docs/VIDEO_PARSE_DOUYIN.md](docs/VIDEO_PARSE_DOUYIN.md)
- 构建与发布脚本：[scripts](scripts/)
- 构建与发布体系（Forge 2030 契约与实测）：[docs/BUILD_RELEASE_2030.md](docs/BUILD_RELEASE_2030.md)

实现以源码、manifest 与配置定义为准；配置示例见 [config.example.toml](config.example.toml)。
