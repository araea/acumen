# 知微 Acumen 12.7.0

## Web 控制台体验修复
- GLES 配置页面板卡片：「配置与运行都在这里」状态标签与完整说明不再被裁切；窄屏按钮整行，打开 GLES 推送台后头部状态完整显示。
- 功能筛选重命名：AI 与模型 / 聊天玩法 / 群务管理 / 图片与视频 / 资讯与提醒 / 系统与工具；GLES 归入资讯与提醒。
- OAI 供应商管理对齐 Magpie 工作流：预置厂商一键添加、保存即拉取模型、测试、模型标签设为默认、编辑留空保留密钥、移除引用保护与配置文件项隐藏/恢复，密钥全程不回显。
- 点歌 ↔ 视频解析 B 站 Cookie 双向联动：配置字段下方恢复同步按钮，支持从对方拉取、把自己的值推送过去以及双边已配置时双向覆盖；服务端执行并审计，不泄露密钥。

## 设计系统与工程
- 延续 Lumen 澄明 / Lumen Ink 设计语言：标签 `flex: none` 防压缩、面板卡片响应式网格、供应商清单卡片 + 就地编辑 + 可逆删除、44px 触控与 WCAG AA 对比度。
- `ConfigField.sync_group` 协议字段（proto 3.11.0，缺省省略，向后兼容）；宿主 `sync-field` 支持 `pull|push|auto`。
- 签名信任根 v2（旧发布公钥保留用于验签存量包）；宿主自动迁移旧实例信任根与旧 TUF 进度缓存。
- 插件版本：oai 2.5.0、gles 2.4.2、song 1.3.0、video_parse 1.3.0；其余插件复用 12.6.0 二进制内容并重新签名。

## 验证
- `tests/config_truth.py` 25/25、`tests/cookie_sync.py` 23/23、`tests/ui_v13.py` 20/20、`tests/ui_v12.py` 19/19、`tests/console.py` 89/89 + 125/125；cargo test proto/host/oai 通过，clippy 与 rustfmt 通过。
- 证据：`docs/design-12.7.0.md`、`docs/ui-v13-results.json`、`docs/ui-v12-results.json`。
