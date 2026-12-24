# Acumen v3 测试组合（2026-12-24）

完整回归由 `scripts/v3/run_suite.py` 调度：默认 3 个进程并行、每个测试在独立工作目录运行，上游共享已构建的 `target/debug` 二进制。

## 运行

```sh
cargo build --locked --workspace        # 改了 Rust 代码后先构建
cargo test --locked --workspace         # Rust 单测
python3 scripts/v3/run_suite.py         # 21 个 v3 Python 回归（并行，约 2 分 20 秒）
python3 scripts/v3/run_suite.py --only v3_ai_news.py,v3_versions.py --jobs 1
ACUMEN_UI_SHOTS=1 python3 tests/v3_console.py   # 需要重出控制台深浅截图时
node scripts/v3/ui_audit.mjs <console-url>      # 单个 CDP 脚本也可独立运行
```

## 精简前后（实测，同一台 Android Termux 手机）

| 指标 | 精简前 | 精简后 | 变化 |
| --- | --- | --- | --- |
| 21 个 Python 回归总耗时 | 507 s（串行逐文件） | 138.9 s（3 并发） | 3.65× |
| 测试进程 CPU 累计 | 约 507 s | 404.9 s | -20% |
| v3_console.py | 195 s | 108.3 s | -44% |
| v3_plugins.py | 99 s | 90.7 s | -8% |
| v3_update.py | 22 s+ | 6.5 s | -70% |
| 通过项 | 21/21（修复两项版本夹具后） | 21/21 | 全绿 |

原始数据：`docs/v3/test-suite-results.json`（精简后每项耗时）；精简前逐项记录见本节表格与 CHANGELOG 3.4.3。

## 保留 / 精简 / 删除清单

- 3.6.0 计数更新：v3_video 48、v3_plugins 251、v3_features 61、v3_gles 127、v3_console 108（ui_audit 42/42）、Rust 工作区全过。
- 保留全部 21 个回归文件：安装签名与故障注入（v3_e2e/v3_faults）、插件业务（v3_plugins/v3_gles/v3_video*）、任务与并发（v3_jobs/v3_routing）、协议/SDK/版本（v3_protocol/v3_sdk_dev/v3_versions/v3_update）、控制台与 UI（v3_console + 5 个 CDP 脚本）、运维（v3_cli/v3_migrate/v3_features/v3_replay/v3_ambient/v3_tools/v3_ai_news/v3_page_size）。
- 新增 `tests/v3_versions.py`（14 项）：独立语义版本、epoch 重基、单插件 TUF 更新、运行中热替换、回滚，宿主 PID 不变。
- 删除重复用例：`v3_plugins.py` 中的 9 项 `video_parse.*` 集成检查（自动取片、去重窗口、超限拒绝、手动取片、无效路由提示等）已由 `v3_video.py`（40 项）与 `v3_video_native.py`（6 项）用专用宿主更完整覆盖；`v3_plugins.py` 仍保留安装与其余 19 个插件 238 项检查。
- 控制台稳定性：`ui_stability.mjs` 从 13 个页签各空转 4.7 s（约 93 s）缩为代表不同渲染路径的 6 个页签（installed/recovery/logs/config/ambient/oai，各 4.5 s），仍覆盖内容签名门控、零 DOM 重绘、滚动保持、动画与 toast；其余 7 个页签由 `ui_audit.mjs` 全量可达性与布局审计覆盖。
- 截图移出默认回归：`ui_shots.mjs`（6 页×浅深 = 12 张，约 25 s）只在 `ACUMEN_UI_SHOTS=1` 时运行；发版或改视觉时显式执行，默认回归不重复截图。
- 更新下载超时回归：`tests/v3_update.py` 慢包用例从固定 sleep 22 s 改为 4 s 慢响应 + `ACUMEN2_UPDATE_TARGET_TIMEOUT_SECS=10`，同时 Rust 单测断言默认目标下载超时仍是 600 s（不会被改回 20 s 总超时）。
- 版本夹具修复：`v3_migrate.py` 不再硬编码 echo 3.0.0 目录，读取当前插件清单版本；旧 2.1.1 包验签回归保留，验证零 epoch 字段不进入签名规范化载荷（旧包仍可安装）。
- 不删除低开销且唯一的验证：v3_page_size（0.8 s）、v3_replay（0.3 s）、v3_faults（2.5 s）、v3_tools（2.1 s）、v3_video_native（2.4 s）。
