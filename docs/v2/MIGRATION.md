# 从 1.x 迁移

`acumen2 migrate` 只读写指定 2.0 实例根；预览不写旧实例任何数据。

    acumen2 migrate --from ~/dev/acumen --plan
    acumen2 migrate --apply <计划ID> [--root <2.0实例>] [--stop-old]
    acumen2 migrate --verify
    acumen2 migrate --rollback [--force]

计划列出旧配置与各数据目录摘要、空间需求、原启用/停用功能到 2.0 包/内置/保留状态的映射，以及冲突（仅写 module 未写 url 的 Satori 连接、无法直接映射的旧范围字段等）。计划只把旧启用项映射为启用意图，停用项保留配置并保持停用。计划后源实例变化会拒绝执行。

应用顺序：

1. 复核旧配置摘要与数据目录摘要。
2. 检查旧实例进程；无 --stop-old 时拒绝运行中的实例；带参数时调用旧管理命令 acumen stop 并复查进程为空。
3. 快照当前 2.0 实例配置、状态与数据到 backups/pre-migration-<计划ID>/。
4. 保存旧配置与数据清单到 migration/<计划ID>/。
5. 用 SQLite Backup API 从只读连接生成一致快照 data/legacy/bot.db（含 WAL 已提交内容）。
6. 复制旧 data/<插件> 到 data/legacy/<插件>；已迁移的 28 个功能同时复制到 data/plugins/<feature>。
7. 导入前缀、全局过滤、[channels]、bots（原始 bots 表保留在 legacy_bots_raw）与所有旧插件表到 [plugins.<名字>]，未知字段不丢弃；先序列化再解析校验，成功后才原子写入配置。
8. 写入 state/migration.json 与 migration/<计划ID>/report.json；重复执行同一计划返回 already_applied。

校验比较旧配置签名、SQLite 备份可读性与对象数、各数据目录文件数/字节数、新配置可解析。回退要求 2.0 宿主已停止；迁移后若写入新消息且未加 --force，拒绝旧快照覆盖。回退先暂存当前配置、状态、数据到 backups/post-rollback-<时间>/ 再恢复迁移前快照。

缺包、停用、卸载均不删数据与配置。旧 1.x 的两处静默丢配置已先在 legacy/ 修复：启动不再删除未注册插件段；[插件.channel] 转换成功后才移除，失败时保留原字段。

- 当前迁移映射：28 个业务功能全部标为 migrated：echo、repeater、ai_news、help、gles、welcome、keyword_guard、anti_recall、stats、channel_info、group_title、essence、sticker、recall、autoreply、live_remind、media、image_split、gif、lurker、wordcloud、qr_scan、markdown、webshot、video_parse、song、oai、ambient；console、ctl、logger、recorder、meta_filter、restart 与 phone 通知能力（宿主 notify 覆盖）标为 builtin。不再有业务段落在 preserved_unmigrated；未识别的自定义段仍原样保留。
- 数据兼容：oai 的旧 config.json 房间与历史直接读取并迁移默认版本（default_model、内置管家大人房间、旧默认提示词）；ambient 的 persona.md/self.md/rules.md/voice.md 读取或按模板补齐；video_parse 与 song 配置键保留；插件数据目录按功能 ID 复制到 data/plugins/<feature>，同时备份到 data/legacy/<插件>。
- 已验证：迁移预览不写旧实例；执行时旧进程检测、备份 pre-migration-<计划ID>、SQLite Backup API 快照、配置与数据复制、幂等重复执行、verify 校验与 rollback 回退均在 tests/v2_e2e.py 中通过（含 oai/ambient 数据复制与迁移映射断言）。
