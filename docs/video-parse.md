# 多平台视频解析

群里直接贴作品链接、分享文案或 QQ 分享卡。链接可以是带 `https://` 的地址、`b23.tv/BV…` / `b23.tv/ep…` 这类短链，也可以是正文里没写协议的 `b23.tv/…`（常见于小程序解析结果）；QQ 的小程序 / 分享卡会自动取落地地址。成功时只发成品（默认是可播放的视频气泡），不报进度或失败。默认启用 B 站；到「插件 → 视频解析 → 启用平台」按群需求勾选，再到「设置 → 范围」选择生效的群。

| 后端 | 平台 |
| --- | --- |
| 原生 | B 站（BV/AV、分 P、免费番剧单集）、抖音、快手 |
| 本机 yt-dlp + FFmpeg | 小红书、微博、西瓜视频、AcFun、YouTube、TikTok、Instagram、X/Twitter、Facebook、Vimeo、Dailymotion、Reddit、Bluesky、Twitch（片段和回放）、Niconico、Streamable、Loom、Snapchat Spotlight；也作为抖音的备选 |

要启用扩展后端，在 Termux 安装依赖（官方安装脚本已安装 FFmpeg；Node.js 和 EJS 供 YouTube 使用）：

```sh
pkg install python ffmpeg nodejs
python -m pip install -U yt-dlp yt-dlp-ejs pycryptodomex
```

无需配置第三方解析服务，也不会把 B 站 Cookie 交给下载器。只有确认本机可信的 VPN/TUN 使用 `198.18.0.0/15` Fake-IP DNS 池时，才打开 `allow_fake_ip_dns`。只取单个公开作品，不批量下载列表、不下载直播、图集或 DRM 内容；大会员、VIP、付费与充电专属视频按权限跳过，普通用户能看的免费番剧单集可以正常取片。B 站 720P 及以下走无需合流的 mp4 分片，1080P 需要登录 Cookie，并走 DASH + FFmpeg 无转码合流（缺少 FFmpeg 时自动退回 720P）。登录、地区限制、平台风控及版本变化仍可能导致失败，遇到问题先更新 yt-dlp，再看 `acumen log` 的 `Plugin/VideoParse`。默认每条消息解析最多 3 个不同作品，每片最多 80 MiB、时长默认不限（按体积自动挑选放得下的画质）；发送方式、目标画质、超时和限制都能配置。同一作品的不同链接写法（小程序分享卡、b23 短链、AV/BV、分 P 别名）会先归一成同一个作品键再计数：同一条消息只取片一次，同一人十分钟内重复分享、其他人（包括其他机器人转发的短链）30 秒内转发以及正在取片中的同一作品都不会重复发片；短链落地地址与 B 站稿件信息会短期缓存，B 站 1080P DASH 的音视频轨并行下载。

实现参考：[yt-dlp](https://github.com/yt-dlp/yt-dlp)、[Cobalt](https://github.com/imputnet/cobalt)、[AstrBot 多平台解析器](https://github.com/Qfxaile/astrbot_plugin_multi_parser)、[NoneBot ParseHub](https://pypi.org/project/nonebot-plugin-parsehub/) 和 [parse-video-py](https://github.com/wujunwei928/parse-video-py)。
