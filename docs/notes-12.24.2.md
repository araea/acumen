# 知微 Acumen 12.24.2 · 版本单一事实来源修复

- 修复 12.24.1 引入的版本槽位遗漏：宿主 `console/state.rs`（Web 控制台 `/api/state` 的
  `host.version`）、`services/admin.rs` 与 `services/system_update.rs` 仍读取编译期
  `CARGO_PKG_VERSION`（冻结基线 12.24.0），导致只改版本槽位的发布中命令行 `acumen version`
  为 12.24.1 而控制台状态仍显示 12.24.0。现全部统一为 `crate::host_version()` 运行期读取
  16 字节版本槽位；`verify_build_release.py` 新增静态检查 `host_version_single_source` 并
  在离屏沙箱自检 `/api/state` 的 host/console 版本与发布版本一致。
- 12.24.1 的 acumen-cards 渲染无损提速（PNG Paeth 过滤 + 投影带状/列预计算混合，速报卡
  43→32ms、全家桶 25.4→19.5ms，像素级一致）与 AI 资讯 2.0.6 保持不变。
