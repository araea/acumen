# 点歌（song 1.2.0）

- 命令：`点歌 <歌名/关键词/链接>`、`点歌 登录`、`导出音频|提取音频`（引用视频消息）。
- 音源：sources 列表决定顺序（默认 bilibili,netease；可只保留一个）。B 站走 x/web-interface/search/type（自动领 buvid3，可选 bilibili_cookie）；网易云走 music.163.com/api/search/get/web（可选 netease_cookie），候选按时长上限过滤后交给可选模型挑选（llm_api_base），未配置则取第一条。
- 播放：网易云候选经 netease_media_api（默认 outer/url?id=）下载音频，检查 ≥16 KB 且含 ID3/fLaC/MPEG 帧头，成功则作为 MP3 文件发送；非音频或失败自动回退 B 站搜索并用 video_parse 服务取片。B 站候选直接走 video_parse 取片。
- 链接：点歌网易云歌曲链接会解析 id 直接下载（失败回退 video_parse）；其他站点直链直接交给 video_parse。
- 登录：Cookie 只保存在本机 config，配置 show/diff 自动脱敏；`点歌 登录` 只回报各音源「匿名/已登录」，不回显内容。`bilibili_cookie` / `netease_cookie` / `llm_api_key` 在控制台为密码框（`secret`），不回显。
- **一键同步 B 站 Cookie（1.2.0）**：manifest `bilibili_cookie` 声明 `"sync_from": "video_parse.cookie"`。控制台字段下方显示「视频解析已配置，可一键同步并保存」与「从视频解析同步」按钮；点击调用宿主 `POST /api/plugins/song/config/sync-field`（body `{"feature":"song","key":"bilibili_cookie"}`）。宿主校验来源/目标均为密钥字段，从 `config.toml` 读取视频解析真实 Cookie 并经 `update_plugin_config_mode` 保存到点歌，响应/日志/审计不回显密钥；重复同步幂等；源未配置返回 409 中文并显示「去配置视频解析」入口。
- 测试：`tests/plugins.py` 中 song 项（原 B 站挑片、音频导出、登录状态、网易云直链音频、网易云链接、坏音频回退 B 站、B 站 Cookie 传给搜索）；`tests/cookie_sync.py` 16/16 覆盖同步 API 安全边界；`scripts/ui_v9_e2e.mjs` 覆盖控制台按钮/状态/缺源引导。
