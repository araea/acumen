# 知微 Acumen 2.0

单仓 Rust 虚拟工作区的群聊机器人宿主。宿主只管协议、身份与权限、路由、记录查询、任务、回执、帮助与管理；业务功能是独立编译、单独签名、按功能选装的 Termux arm64 原生可执行包。

## 组成

- `crates/proto`：窄协议库。4 字节大端长度 + UTF-8 JSON 帧，单帧 1 MiB、排队 8 MiB；版本化清单、配置模式校验/脱敏、规范 JSON 与包签名载荷。
- `crates/sdk`：插件运行时。继承的 stdin/stdout 私有管道；握手、请求关联、超时取消、宿主服务调用、资源句柄。
- `crates/host`：`acumen2` 宿主可执行文件。默认工作区成员只有它。
- `crates/plugins/`：28 个签名原生插件：echo、repeater、ai_news、help、gles、welcome、keyword_guard、anti_recall、stats、channel_info、group_title、essence、sticker、recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot、video_parse、song、oai、ambient。
- `crates/mock-satori`：隔离演练与验收用 Satori 模拟实现端。
- `legacy/`：1.x 源码与测试，不参与默认构建，宿主不引用；同时保留旧版构建与比对能力。

## 快速开始

```sh
cargo build                      # 只构建宿主
cargo build -p acumen-echo -p acumen-repeater -p acumen-ai-news
target/debug/acumen2 dev echo    # 隔离实例 + 模拟 Satori + 热替换
```

`dev` 默认把实例放在 `$PREFIX/tmp/acumen2-dev-<功能>`，带实时控制台、模拟 Satori 与 `!/` 前缀。保存插件源码后只重建该插件包，宿主 PID、二进制和连接不变。保存失败保留上一版；只改 manifest 的帮助/配置说明不触发 Rust 编译；控制台资源改动直接热加载。

## 常用命令

| 命令 | 说明 |
| --- | --- |
| `acumen2 keygen --emit-trust crates/host/assets/trust-root.json` | 生成离线根与 TUF/插件签名密钥（默认在 `~/.config/acumen2/keys`，私钥不入库） |
| `acumen2 pack --manifest <清单> --binary <可执行文件> --out <包.apkg>` | 构建带清单与 Ed25519 签名的包 |
| `acumen2 install <包.apkg> [--root <实例>]` | 验签、验平台、安全解包、原子切换 |
| `acumen2 list` / `status` / `doctor` | 已装包、运行状态、平台与依赖诊断 |
| `acumen2 enable <功能>` / `disable <功能>` | 切换功能开关（配置保存在 `[plugins.<功能>]`） |
| `acumen2 lock <包>` / `unlock <包>` | 锁版：自动更新跳过 |
| `acumen2 rollback <包>` | 回退到上一个已装版本；数据模式不兼容时拒绝 |
| `acumen2 remove <包>` | 卸载代码；配置与数据保留 |
| `acumen2 serve --root <实例>` | 启动宿主、Satori 连接、调度器、自动更新与本地控制台 |
| `acumen2 dev <功能>` | 开发闭环 |
| `acumen2 repo init/publish --dir <目录>` | 生成/发布 TUF 仓库元数据与不可变包 |
| `acumen2 update check/apply/catalog/settings` | 检查、安装兼容更新、锁版与维护窗口设置 |
| `acumen2 assets pack/install` | 签名控制台资源包与本地验签安装 |
| `acumen2 migrate --from <旧实例> --plan` | 1.x 迁移预览（不写旧数据） |
| `acumen2 migrate --apply <计划ID> [--stop-old]` | 备份、导入、切换 |
| `acumen2 migrate --verify` / `--rollback [--force]` | 校验与无损回退 |
| `acumen2 legacy status/query/import/verify` | 迁移快照 data/legacy/bot.db 只读统计/按账号查询、幂等导入 messages 与逐账号校验 |

## 实例根

实例根与程序版本、二进制位置、工作目录无关。优先级：`--root`、`ACUMEN2_HOME`、`~/.local/share/acumen2`。

- `config.toml`：宿主配置与各功能配置。未知配置段与未知字段保留。
- `data/acumen2.db`：消息、日聚合、回执、kv、定时任务、元数据与审计，WAL + 事务记账。
- `packages/<包>/<版本>/`：不可变已解包版本；清单与文件摘要随包签名。
- `resources/console/`：已验签控制台资源包（`bundle.json` 含文件摘要与发布者签名）。
- `state/`：安装清单、锁版、迁移标记、TUF 可信元数据与目录缓存。
- `logs/plugin-*.log`：宿主与各插件日志，控制台展示时脱敏。

## 控制台

`serve` 在回环地址启动本机控制台，口令在 `state/console-token`，完整地址写入 `state/console-url.txt`（运行中）。API 与 URL 都要求口令。界面是 `res/console-v2/`：已安装、可获取、更新、恢复四个页面，插件详情底部弹层含配置表单、开关、锁版、回退、卸载与权限/依赖展示；帮助弹层汇总全部指令。生产环境从已验签资源包加载，资源包被篡改会被拒绝并回退救援页；替换签名资源包后无需重启宿主即可生效。

## 2.1 边界

- 已迁移 28 个业务插件：echo、repeater（全媒体指纹/换载取消延迟复读）、ai_news（RSS/Atom + AIHOT/卡片图/日报周报月报/榜单与额度重置文档卡/引用提取）、help、gles（统计/状态/绑定/打印包合并+速查）、welcome、keyword_guard、anti_recall、stats、channel_info、group_title、essence、sticker、recall、autoreply、live_remind、media、image_split、gif、lurker（含签名资源专页）、wordcloud、qr_scan、markdown、webshot（自动跳过视频站链接）、video_parse（21 站链接路由与 yt-dlp 取片）、song（B 站搜索、可选模型挑歌、导出音频）、oai（房间对话/多供应商/模型列表/oai 服务）、ambient（人格窗口、判定与点名搭话）；迁移器把这些功能标为 migrated，并复制对应数据目录。
- 管理面 ctl/logger/recorder/restart/meta_filter 由宿主与控制台接管，phone 通知由宿主 `notify` 覆盖；没有遗留的 preserved_unmigrated 业务段。
- 宿主已支持：回执自动对账/失败重试与跨账号隔离、非阻塞 Matcher 交互、声明式/资源面板动作与审计、插件间窄服务调用与可选依赖降级（服务调用超时上限 180 s）、HTTP 请求/下载（含 DNS 私网拦截、超时上限 180 s）、一次性定时器 schedule_once、调度原子抢占与重叠保护、富消息段解析与图片/视频/文件发送、notify 本机通知、message_get/member_list/activity_query/text_corpus、screenshot（HTML/URL 截图）。插件 worker 默认上限随已装包数量自适应（最少 16、最多 128），避免多插件下频繁换载。
- 未验证项与降级点见 [PROGRESS.md](PROGRESS.md)、[PERFORMANCE.md](PERFORMANCE.md)；发布与灰度状态以 PROGRESS 为准。
