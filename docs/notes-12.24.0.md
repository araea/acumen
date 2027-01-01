# 知微 Acumen 12.24.0 · Forge 2030 构建与发布体系

## 依赖与工具链更新
- Cargo 外部依赖更新 47 个包（`cargo update`）：tokio 1.55.1、serde_json 1.0.158、reqwest 0.13.6、
  tower-http 0.7.1、flate2 1.2.0、zstd 0.14.6 / zstd-sys 2.2.1、image-webp 0.2.5、zune-jpeg 0.5.19、
  syn 3.0.15、thiserror 2.0.29、proc-macro2 1.0.113 等；`cargo check --workspace` 43 个成员全部通过，
  核心 crate 单测（host 37 / oai 79 / ambient 7 / ai-news 39 / cards 15 / proto / sdk / package）全绿。
- Termux 工具软件包升级（tmux 3.8b、chromium 159.0.8154.112-2、libssh2 1.11.1-4、xz-utils 5.8.3），
  并安装 `sccache 0.23.0` 与 `mold 3.1.0`；esbuild 保持最新 0.28.2。

## 编译加速（Forge 2030）
- 发布档重构为「增量 + 无跨 crate LTO + opt2 + 高并行 CGU(16/32)」，配合 `.cargo/config.toml`
  的 `scripts/fast-linker.sh`（优先 mold，缺失自动回退 lld）：
  - 单文件改动的宿主 release 重编：67.8s → ~3.5s（约 19×）；
  - 单文件改动的 oai 插件 release 重编：34.8s → ~2.2s（约 16×）；
  - 未变更二进制命中内容寻址缓存：~0.3s（对照旧发布档整包构建 131.5s）。
- 版本号发布不再触发重编：`crates/host/version.txt` 为版本唯一事实来源，宿主编译期内嵌 16 字节
  版本槽位（`ACUMENVER[....]`），`scripts/release_fast.py` 在链接后原位改写并校验；实测
  「仅改版本号发布构建」从改 Cargo 版本整 crate 重编 53.4s / include_str! 方案 37s 降到 0.5s
  （>100×），且不再受 `-C metadata` 变化导致的增量会话失效影响。
- 内容寻址缓存指纹升级到 v3：纳入 rustc/mold/clang 版本、`.cargo/config.toml`、链接器包装脚本与
  外部 RUSTFLAGS；宿主依赖改为整目录哈希，修复 `crates/cards/assets/lumen-card.css` 等非 src
  资源改动未失效旧宿主二进制的隐患。

## 发布流程加速
- 归档引擎 `scripts/forge_archive.py`（forge-gzip-v1）：自定义确定性 ustar（固定 uid/gid/mtime/
  mode，长路径用 PAX 扩展头）+ 分块并行多成员 gzip + 内容寻址 gzip 成员缓存。离线整包冷构建
  1.75s / 热缓存 0.46s（旧 9.0s），核心包 0.43s → 0.08s；同输入在不同 jobs 下字节完全一致，
  Termux zlib 1.4 与云端 Debian zlib 1.3.2 实测逐字节一致。
- TUF 发布只复制 metadata（不再 `cp -a` 600MB 历史仓库，0.8s→0.01s）；核心单成员 gzip 只压一次
  并同时作为 release 宿主 gzip，且与包/控制台签名、zstd 侧车并行；publish-core 复用预压缩流并
  解压回验字节一致。
- `build_matrix.py --reuse-from`：清单未变的插件直接复用上一版签名包（29 包 1.2s 内完成）。
- 云端 Forge 发布（`forge_cloud.py` + `forge_server.py`）：本地只上传 zstd 二进制补丁与小文件
  （本版 8.3MB，旧全量上传约 95MB），云端用相同引擎逐字节重建 core/offline 归档、核对
  TUF 元数据链、core.json 签名声明与全部哈希后原子发布（timestamp 最后写入）；失败自动回退旧
  `publish_repo.py` 全量路径。pack 与本地部署并行，补丁预计算与 TUF 阶段并行。
- 发布编排同时修复：`changed_features` 前次发布后的 ai-news 2.0.5 变更自动纳入本版。

## AI 资讯 2.0.5
- 速报条目升级为固定阅读节拍（编号信号块 → 眉题 → 标题 → AI 导读面板 → 推荐理由），默认导读
  预算 160 字；裁剪器按上下文判定 ASCII 句点，`1.8 万亿`、`220,000`、`NVIDIA GPU`、`11 天` 等
  数字/版本事实不再被误截断；37 项单测与离屏卡片镜像回归通过（详见 docs/NEWS_FOLIO_2030.md）。

## 验证
- `cargo test --locked --offline -p acumen-host -p acumen-proto -p acumen-sdk -p acumen-package
  -p acumen-cards -p acumen-ai-news -p acumen-oai -p acumen-ambient` 全绿；`cargo check --workspace` 通过。
- `scripts/verify_build_release.py`：内容哈希契约、版本槽位、归档确定性/多成员 gzip/PAX 长路径、
  本地 forge 影子发布逐字节一致（ALL_OK）、离屏沙箱离线安装 + 宿主后台 READY/API、云端核验。
- 发布：host 12.24.0 / ai_news 2.0.5 已发布云端镜像并完成本机原子部署与 READY 验证。
