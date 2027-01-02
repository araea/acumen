# 知微 Acumen

运行在 Android Termux 的群聊机器人宿主。核心、Web 控制台和插件均可独立更新。

## 安装

```sh
curl -fsSL https://120.26.241.127/bot-updates/acumen-v3/install.sh | bash
acumen console
```

安装器默认安装核心和控制台。需要随包安装插件时添加 `--with-plugins`。

## 功能

- **AI 对话与工具**：多房间对话、联网搜索、网页读取、图像生成和提醒。详见 [`oai`](crates/plugins/oai/) 与 [`ambient`](crates/plugins/ambient/)。
- **AI 资讯**：资讯检索、热点榜、日报/周报/月报和定时推送。详见 [`ai-news`](crates/plugins/ai-news/)。
- **群务**：入群欢迎、验证留档、潜水清理和常用群管工具。详见 [`welcome`](crates/plugins/welcome/)、[`lurker`](crates/plugins/lurker/) 与 [`全部插件`](crates/plugins/)。
- **Web 控制台**：插件发现、批量安装、配置和更新。源码见 [`res/console-src`](res/console-src/)。

## 常用操作

```sh
acumen console                 # 打开控制台
acumen install --batch <目录|清单>
acumen remove --batch <目录|清单>
acumen update check && acumen update apply
```

聊天指令使用控制台设置的全局前缀，默认是 `/`。插件清单中的 `help_text` 和 `detail` 是运行时帮助的唯一来源。

## 配置与开发

- 配置模板：[config.example.toml](config.example.toml)
- 宿主、协议与 SDK：[crates/host](crates/host/)、[crates/proto](crates/proto/)、[crates/sdk](crates/sdk/)
- 卡片渲染：[crates/cards/src/folio](crates/cards/src/folio/)
- 构建、打包与部署：[scripts](scripts/)

```sh
cargo check --workspace --locked
cargo test --workspace --locked --offline
```
