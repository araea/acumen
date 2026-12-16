# 多平台视频解析

群里直接贴作品链接、分享文案或 QQ 分享卡。成功时只发成品（默认是可播放的视频气泡），不报进度或失败。默认启用 B 站；到「插件 → 视频解析 → 启用平台」按群需求勾选，再到「设置 → 范围」选择生效的群。

| 后端 | 平台 |
| --- | --- |
| 原生 | B 站（BV/AV、分 P）、抖音、快手 |
| 本机 yt-dlp + FFmpeg | 小红书、微博、西瓜视频、AcFun、YouTube、TikTok、Instagram、X/Twitter、Facebook、Vimeo、Dailymotion、Reddit、Bluesky、Twitch（片段和回放）、Niconico、Streamable、Loom、Snapchat Spotlight；也作为抖音的备选 |

要启用扩展后端，在 Termux 安装依赖（官方安装脚本已安装 FFmpeg；Node.js 和 EJS 供 YouTube 使用）：

```sh
pkg install python ffmpeg nodejs
python -m pip install -U yt-dlp yt-dlp-ejs pycryptodomex
```

无需配置第三方解析服务，也不会把 B 站 Cookie 交给下载器。只有确认本机可信的 VPN/TUN 使用 `198.18.0.0/15` Fake-IP DNS 池时，才打开 `allow_fake_ip_dns`。只取单个公开作品，不批量下载列表、不下载直播、图集或 DRM 内容。登录、地区限制、平台风控及版本变化仍可能导致失败，遇到问题先更新 yt-dlp，再看 `acumen log` 的 `Plugin/VideoParse`。默认每条消息解析最多 3 个不同作品，每片最多 80 MiB 和 10 分钟；发送方式、目标画质、超时和限制都能配置。

实现参考：[yt-dlp](https://github.com/yt-dlp/yt-dlp)、[Cobalt](https://github.com/imputnet/cobalt)、[AstrBot 多平台解析器](https://github.com/Qfxaile/astrbot_plugin_multi_parser)、[NoneBot ParseHub](https://pypi.org/project/nonebot-plugin-parsehub/) 和 [parse-video-py](https://github.com/wujunwei928/parse-video-py)。
