# 知微 Acumen

常驻 Android Termux 的群聊机器人。插件、AI、订阅、后台任务与控制台都装在一个可恢复、可热更新的单实例里。

## 安装

在 Termux 中运行（国内推荐走阿里云镜像，速度更稳）：

```sh
curl -fsSL https://120.26.241.127/bot-updates/acumen-v3/install.sh | bash
```

GitHub 备用：

```sh
curl -fsSL https://github.com/araea/acumen/releases/latest/download/install.sh | bash
```

装好知弦（QQ）或知言（微信）模块后，知微会自动跟随模块当前端口与访问令牌，控制台「设置 → 账号」里默认即可直接连上；只有手动填写了地址或访问令牌时才以填写为准。

## 打开控制台

```sh
acumen console
```

浏览器会自动打开并登录本机 Web 控制台。在聊天里发 `!更新`（或 `!更新 检查`）可让知微检查并更新宿主框架、控制台页面与插件；在 Termux 里直接输入 `acumen` 可随时查看全部命令与启动/停止方式；桌面小组件也有 `acumen-启动`、`acumen-停止`、`acumen-状态`、`acumen-控制台`、`acumen-帮助` 等快捷方式。之后安装插件、修改配置、查看日志和使用全部功能，都在控制台里完成。

需要指定版本或离线安装时，运行 `bash install.sh --help` 查看安装器选项。
