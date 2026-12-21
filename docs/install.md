# 安装与运行

一台已 root（KernelSU）的安卓手机，装好[知弦（satori-qq）](https://github.com/araea/satori-qq)模块并登录 QQ。在 Termux 里运行：

```sh
curl -fsSL https://120.26.241.127/bot-updates/acumen/latest/install.sh | bash
```

安装与自动更新会优先请求阿里云只读镜像，镜像不可达或清单验签失败时自动回退 GitHub 与内置加速站。也可从 [GitHub 发布页](https://github.com/araea/acumen/releases/latest) 取得原版 `install.sh`；若这台手机无法访问 GitHub，可从可信设备传入原版 `install.sh`，在 Termux 中运行 `bash install.sh`。脚本先用内置 Ed25519 公钥验证清单，再校验程序的 SHA-256 与版本；清单里的下载地址由已验签的版本号推导。签名保护从脚本开始执行之后的下载，安装脚本本身仍需来自可信来源。

首次默认安装到 `~/acumen`，会安装依赖、浏览器和中文字体，下载量可达数百 MB。再次运行时沿用已记录的目录，已校验的相同版本无需重下。升级会保留原程序到新进程通过就绪检查，部署失败时尝试恢复。配置与数据请另行备份。仅支持 arm64 的 Termux，请从 F-Droid 或 GitHub 安装，并在 KernelSU 里给 Termux 授予 root。安装完成后会打开控制台。

要装到别的目录就带上 `ACUMEN_HOME`（例如 `curl … | ACUMEN_HOME=$HOME/dev/acumen bash`）。装完管理命令会把这个目录记下来，runit、root 守护与快捷方式都照它启动，不必每次都在环境里带上。

用 `acumen status` 查看守护、唤醒锁和各平台登录情况。进程就绪后，平台可能仍在重连。持续后台运行会消耗电量，锁屏验证方法和采样结果见[Termux 运行记录](termux-runtime.md)。

端口与令牌不用填，跟随知弦模块的设置。装了[知言（satori-wx）](https://github.com/araea/satori-wx)的，同时接入微信。

要在手机上把纸单整批送华为打印，另装[知微打印](https://github.com/araea/zhimei-print/releases/latest)（Android 8+，独立仓库），按应用内提示授予「所有文件访问」，并在 root 管理器里允许「知微打印」；不需要连 WiFi，详情见[纸单自动打印](print.md)。
