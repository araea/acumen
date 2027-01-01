# 构建与发布 · Forge 2030 设计契约

> 适用范围：`scripts/release_fast.py`、`scripts/pack_release.py`、`scripts/build_matrix.py`、
> `scripts/forge_archive.py`、`scripts/forge_cloud.py`、`scripts/forge_server.py`、
> `scripts/fast-linker.sh`、`.cargo/config.toml`、`Cargo.toml` 的 profile 段、
> `crates/host/version.txt` 与宿主的 16 字节版本槽位。
> 基线数据：[build-release-baseline-12.23.0.json](build-release-baseline-12.23.0.json)；
> 实测结果：[build-release-results.json](build-release-results.json)；
> 验证脚本：`python3 scripts/verify_build_release.py`。

## 1. 设计纲领：发布即锻造（2030–2040 设计语言）

| 纲领 | 落地 |
| --- | --- |
| **内容寻址，未变零编** | 每个二进制按「源码 + 共享依赖 + 外部锁 + 编译器/链接器/mold 版本 + `.cargo/config.toml` + 链接器包装脚本 + 外部 RUSTFLAGS + profile」内容哈希缓存；未变更的宿主/插件 0 编译直接复用（0.4s 级）。 |
| **确定性字节** | 归档引擎 `forge-gzip-v1` 以固定 ustar 字段 + 固定 zlib 参数产出与机器、Python 版本、线程数无关的字节；同一输入在 Termux（zlib 1.4）与云端 Debian（zlib 1.3.2）上实测逐字节一致。 |
| **增量优先于重复** | 版本号用 16 字节槽位原位改写（零重编）；TUF 只复制 metadata 不复制 600MB 历史 targets；清单未变插件复用已签名包；核心 gzip 只压一次同时服务核心更新与 release 产物；云上只传 zstd 二进制补丁与小文件。 |
| **并行即默认** | 核心 gzip / 云端补丁预计算与 TUF 签名并行；`publish-core` / 归档打包 / 本机部署三路并行；归档分块压缩段级并行；云端 core/offline 归档共享内容寻址 gzip 成员缓存。 |
| **可回退的激进** | Forge 云发布失败自动回退旧 `publish_repo.py` + `upload_extras` 全量上传；mold 缺失自动回退 lld；保留 `release-lto`（thin LTO / opt3）体积优先档。 |
| **哈希即契约** | 云端验证上传文件、补丁重建结果、TUF 链（timestamp→snapshot→targets）、`core.json` 签名声明字段、归档逐字节哈希与所有 target 存在性；不可变文件冲突即拒绝；`timestamp.json` 最后原子切换。 |
| **验证即产出** | `verify_build_release.py` 离屏/后台执行：哈希契约、版本槽位、归档确定性、影子云端发布逐字节比对、沙箱离线安装、后台宿主 `/api/state` 就绪，并输出基线对比 JSON。 |

## 2. 编译契约

### 2.1 发布档（`Cargo.toml`）

| 档位 | 设置 | 用途 |
| --- | --- | --- |
| `release`（默认） | `opt-level=2`、`lto=false`、`incremental=true`、`codegen-units=16`（宿主 32）、`strip="debuginfo"`、`panic="abort"` | 正式发布；单 crate 改动秒级重编 |
| `release-fast` | 继承 `release`，`codegen-units=64` | 高频本地迭代 |
| `release-lto` | 继承 `release`，`lto="thin"`、`opt-level=3`、`incremental=false`、`codegen-units=8`（大 crate 16/32） | 体积优先/对照实验 |

### 2.2 链接器

- `.cargo/config.toml` 为 `aarch64-linux-android` 指定 `linker = "scripts/fast-linker.sh"`。
- `fast-linker.sh` 优先 `clang -fuse-ld=mold`；mold 缺失或 `ACUMEN_LINKER=lld` 时回退系统 clang/lld。
- 实测增量重编路径中 lld 与 mold 总耗时接近（oai 2.20s vs 2.18s，编译占主导）；选 mold 因为多线程低内存、确定性输出，且对非增量全量链接更有利。

### 2.3 内容寻址缓存 v3

- 指纹：`rustc -vV`、`mold/clang/ld.lld --version`、`SOURCE_DATE_EPOCH`、Cargo.lock 外部依赖
  （`source` 字段包）、`.cargo/config.toml`、`scripts/fast-linker.sh`、外部 RUSTFLAGS、
  根 `Cargo.toml`（profile 定义）、插件运行期清单跳过 `manifest.json`（oai/stats/help）。
- 宿主依赖（HOST_DEPS）改为**整目录哈希**，修复 `crates/cards/assets/lumen-card.css`
  等非 `src` 资源改动不会失效旧宿主二进制的缓存隐患。
- `crates/host/version.txt` 不进入缓存键：版本号由版本槽位决定，仅改版本号直接命中缓存。

### 2.4 版本槽位协议（version-slot/v1）

- 唯一事实来源：`crates/host/version.txt`（`release_fast` 校验与 `--version` 一致；
  `build_console.mjs` 与 `pack_release.py` 默认值同源）。`Cargo.toml` 中 `package.version`
  固定为基线 12.24.0（后续发布只改 version.txt 与 release-meta.json），避免 `-C metadata`
  变化导致增量会话失效带来的整 crate 重编。
- 宿主二进制内嵌 16 字节槽位 `ACUMENVER[<version 左对齐补空格 16 字节>]`；`host_version()`
  用 `std::hint::black_box` 阻止常量折叠，运行期从 .rodata 读取并裁剪；槽位 ≤16 个 ASCII 字符。
- `release_fast.patch_host_version` 原位替换槽位字节（同长度，不改布局），幂等；
  缓存保存未打槽位的规范二进制，bindir 副本按目标版本打槽。
- 安全校验：未找到槽位、槽位结尾不是 `]`、含不可打印字节均报错；`acumen version` 自检。

## 3. 编译速度方案对比（实测，2026-01-01，同一 8 核 Termux aarch64）

| 方案 | 宿主单文件重编 | oai 单文件重编 | 版本号发布构建 | 结论 |
| --- | --- | --- | --- | --- |
| A 旧发布档：thin LTO / opt3 / 非增量 / cgu 8·16·32 | 67.78s | 34.81s | 改 Cargo version：53.44s（`-C metadata` 变化换增量会话） | 基线 |
| B 中间方案：`include_str!` 版本文件 | — | — | 37–40s（跨模块 include 依赖导致大部 CGU 重编） | 淘汰 |
| **C Forge 发布档：opt2 / lto off / 增量 / cgu 16·32 + mold + 版本槽位** | **4.53s（15.0×）** | **2.79s（12.5×）** | **0.439s（154.4×）** | 采用 |

- 产物：宿主 28.29MB（旧 28.37MB），单成员核心 gzip level5 11.87MB（旧 12.12MB）；
  `acumen-oai` 12.89MB（旧薄 LTO 11.99MB，+7.5%，可接受）。
- 热缓存构建 0.47s（vs 旧发布档整包构建 131.5s）。

## 4. 归档引擎契约（forge-gzip-v1，`scripts/forge_archive.py`）

1. **tar**：自实现 POSIX ustar（uid/gid=0、uname/gname 空、mtime 固定 `SOURCE_DATE_EPOCH`、
   mode 由清单显式给出：dir 0755、宿主 0755、其余 0644）；>100 字节且无法 ustar 拆分的路径
   使用 PAX `x` 扩展头（`path=` 记录），GNU tar 与 Python tarfile 均透明解包。
2. **gzip 成员流**：每个 tar 头、每个文件内容按固定 `CHUNK_BYTES=4MiB` 分块（末块附 512 对齐
   补零）、末尾 1024 零块各自压缩为一个独立 gzip 成员并按序拼接（RFC 1952 多成员流）。
   单成员固定 `zlib.compressobj(level, zlib.DEFLATED, 31)`；输出只依赖段字节与 level，
   与线程数/缓存状态/Python 版本无关。核心更新 gzip 必须单成员（旧宿主 `flate2::GzDecoder`
   只读首成员），使用 `gzip_single`（level 5）。
3. **内容寻址缓存**：键 = `sha256("forge-gzip-v1|level=6|" + 段字节)`，按前两位分片存 `.gz`；
   同一文件块在 core/offline/repo 归档与相邻版本之间共享（未变更插件包零压缩）。
4. **流式+并行**：段生成器 → 有界在途队列（`2×jobs`）→ 线程池压缩（zlib 释放 GIL）→ 按序写出；
   内存上界约 `2×jobs×4MiB`；读取文件同时校验 size/sha256。
5. **压缩参数对比**：归档 level 6 分块并行（冷 1.75s / 热 0.46s，62.59MB）远优于旧单流
   Python gzip 9.0s；体积 +7KB（≈0.01%）。核心单成员 gzip level 5（1.4s / 11.87MB）比
   level 6（1.9s / 11.81MB）快 26%，体积 +0.4% 且仍小于旧版 12.12MB，采用 level 5。

## 5. 云端锻造协议（acumen-forge-plan/v1 → acumen-forge-report/v1）

客户端 `forge_cloud.py` 生成 `plan.json` 与最小上传集（经 ssh stdin 投递临时目录，
云端 `forge_server.py` 执行）：

- **host**：`reuse`（服务端解压上一版核心 gz 校验）/ `patch`（`zstd --patch-from` 以核心 gz
  解压出的 raw 为基座，level 10）/ `upload`（回退全量）。
- **targets**：每个变更 `.apkg` 的 `patch`（基座为服务端已有 `targets/<sha>.<filename>`）或全量；
  目标路径 `<sha>.<filename>` 由客户端按 TUF 约定计算。
- **console**：与上一版逐文件 sha 比较，相同者云端 `copy`，仅新文件（bundle.json 等）上传。
- **core**：上传本地签名的 `core.json`；云端用同一 `gzip_single(host, level=5)` 重建核心 gz
  并比对 `core.json.signed` 的 `sha256/size/binary_sha256/binary_size/filename`。
- **archives**：`core/offline` 归档成员清单随 plan 下发（ref 类型 `host` / `upload` /
  `target` / `console`）；云端用 `forge_archive.build_archive` 重建并与计划 sha256/size
  逐字节比对，任一不符即中止且不写入生产目录。
- **metadata/static**：只上传新 metadata 文件（timestamp 必须列末位）与 install.sh/notes.md/
  SHA256SUMS/latest.json；服务端校验 TUF 链（snapshot/targets 哈希）、新目标与 targets 元数据
  条目一致、全部 target 存在且长度匹配。
- **原子发布**：`flock` `.publish.lock`；targets/console/core/版本化归档不可变（存在且不同即
  冲突）；latest/extras 原子替换；metadata 先写、`timestamp.json` 最后写；清理临时目录。
- **回退**：`--cloud-mode auto` 下 Forge 异常自动切换旧全量上传路径（`publish_repo.py` +
  `upload_extras`）；`--cloud-mode forge` 可强制严格模式。
- **缓存**：服务端 `/var/cache/acumen-forge/gzip-cache/v1` 内容寻址持久化，超 4GiB 按 mtime 淘汰。

### 5.1 云端发布方案对比（实测）

| 方案 | 线上传输量 | 上传耗时（1.2MB/s 上行） | 云端计算 | 结果 |
| --- | --- | --- | --- | --- |
| A 旧全量（TUF 增量 + extras 75MB） | ~95MB | ~75–86s | 无 | 12.23.0 cloud 86.6s |
| B xdelta3 / bsdiff 补丁（实测宿主 28MB 对） | xdelta3 6.16–7.20MB（3.6–11s 编码）；bsdiff 6.67MB（49s/需高内存） | 与 zstd 同量级 | 需额外工具 | 优于旧但不如 C |
| **C Forge：zstd level10 补丁 + 云端重建** | **8.29MB（11× 缩减）** | **~6.5s** | 冷缓存 9.2s / 热缓存 2.6–4.3s | 采用（本版 cloud 11.26s，7.7×） |

补丁级别实测（宿主 28MB 对，按 1.2MB/s 估算编码+上传总成本）：level 6 7.03MB/0.60s、
level 9 6.58MB/1.00s、**level 10 6.41MB/1.24s（最优）**、level 12 5.77MB/2.46s。
`--long=27` 无额外收益。

## 6. 发布编排（`release_fast.py release`）

1. `ensure_binaries`：按内容哈希复用/增量编译变更宿主与插件。
2. `build_matrix --reuse-from`：清单未变插件直接复用上一版矩阵包（本版 28 复用 / 1 新签）。
3. TUF 阶段：复制 metadata → 并行启动核心 gzip 压缩与云端二进制补丁预计算 → 主线程签名
   变更包/控制台/zstd 侧车 → 核心/打包/部署三路并行 → 打包完成后 plan 收尾并增量上云。
4. 文档记录 `docs/release-fast-<version>.json`（各阶段耗时、forge 报告、变更包）。

### 6.1 12.24.0 发布实测（vs 12.23.0）

| 阶段 | 12.23.0 基线 | 12.24.0 Forge | 加速 |
| --- | --- | --- | --- |
| build | 131.480s（3 包全编） | 0.408s（内容寻址命中 2 包；新代码冷编见 §3） | — |
| matrix | 2.337s | 1.158s | 2.0× |
| tuf | 2.569s | 1.760s（含 host-gz 1.45s 并行） | 1.5× |
| pack | 9.663s | 2.386s（并行于 deploy） | 4.1× |
| deploy | 3.005s | 2.891s（与 pack 重叠） | 1.0× |
| cloud | 86.605s | 11.261s（上传 8.29MB + 云端 4.26s） | 7.7× |
| **total** | **235.844s** | **17.191s** | **13.7×** |

- 本地关键路径（build+matrix+tuf+pack 串行和）：146.22s → 5.71s（25.6×），且实际通过并行重叠
  进一步收敛墙钟。
- 连续版本实测（同一 Forge 流水线，12.24.0 → 12.24.4）：

| 版本 | 变更 | build | tuf | pack / deploy | cloud（上传/云端） | total | vs 基线 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 12.24.0 | 切换 Forge 发布档 + ai_news | 0.408s（缓存命中 2 包） | 1.760s | 2.386s / 2.891s | 11.261s（上传 8.29MB / 4.26s） | **17.191s** | **13.7×** |
| 12.24.1 | cards 渲染优化（ai_news 2.0.6） | 22.985s（cards+ai_news 重编） | 1.767s | 2.563s / 2.764s | 6.039s（上传 0.69MB / 4.28s） | **34.411s** | **6.9×** |
| 12.24.2 | 修复版本槽位遗漏（3 个宿主子模块） | 42.628s（host 重编） | 1.743s | 2.483s / 2.379s | 7.336s（上传 2.75MB / 4.86s） | **54.961s** | **4.3×** |
| 12.24.3 | 全局指令前缀统一（oai/ai_news/ambient/anti_recall/webshot 5 插件重编） | 68.078s（5 插件重编，host 缓存命中） | 1.479s | 2.729s / 2.739s | 11.696s（上传 7.51MB / 5.55s） | **84.879s** | **2.8×** |
| 12.24.4 | 系统设置页标题精简（仅控制台资源，0 编译） | 0.252s（host 缓存命中，0 重编） | 0.842s | 1.398s / 1.816s | 5.291s（上传 0.85MB / 4.06s） | **8.599s** | **27.4×** |

  12.24.1 的宿主仅改版本槽位：host patch 仅 0.01MB，整次云端上传 0.69MB（旧全量约 95MB，
  ≈137× 缩减）；12.24.2 修改了宿主源码需重编 42.6s，仍是首次 Forge 发布 235.8s 的 4.3×；
  12.24.3 host 缓存命中零重编，5 个插件源码/清单变更共重编 68.1s，云端补丁 7.51MB（其中 oai
  3.21MB），远程重建 5.55s；12.24.4 仅改控制台，全链路零编译，总耗时 8.6s（27.4×）。
  源码改动越少，Forge 流水线收益越大；纯版本/文档发布 build 稳定在 ~0.45s。
- 编译关键路径：仅改版本号发布构建 67.78s 基线 → 0.439s（**154.4×**，达到 100× 目标）；
  宿主单文件重编 15.0×、oai 单文件重编 12.5×。
- 归档打包：9.008s → 2.35s（3.8×）；单归档热重建 core 0.08s / offline 0.44s / repo 0.40s。
- 物理约束说明：整包发布 100× 需要 <2.4s，而上行 1.2MB/s 下仅上传即约 6.5s、单成员核心 gzip
  压缩约 1.4s；因此以「可达成的物理下界 + 各阶段 1.5–154×」为目标，且 12.24.0 因切换编译档
  导致宿主二进制布局变化使补丁偏大（6.41MB）；后续同档位的小改动发布补丁将显著更小、云端
  归档缓存全热命中（云端阶段预计 2–3s）。

## 7. 验证矩阵

- `python3 scripts/verify_build_release.py`：42/42 通过（`docs/build-release-results.json`），含
  工具链/链接器、宿主版本单一事实来源静态检查、哈希契约（含 cards 资源、version.txt 与运行时
  清单豁免）、forge-gzip-v1 跨平台固定夹具、确定性/多成员/PAX、版本槽位、基准加速比阈值
  （版本发布构建 ≥100× 等；多版本发布对比 12.24.0–12.24.4）、Forge 影子发布逐字节一致、
  沙箱离线安装与后台宿主 `/api/state` 就绪（12.24.4 验证 host/console 版本均为 12.24.4）。
- AI 资讯渲染回归：`python3 scripts/verify_ai_news.py` 2071/2071 通过（速报卡 32.1ms、
  全家桶均值 19.5ms、并行 99.1 张/秒；PNG Paeth 过滤 + 投影带状/列预计算混合像素级无损）。
- 单测：`cargo test --locked --offline -p acumen-host -p acumen-proto -p acumen-sdk -p acumen-package
  -p acumen-cards -p acumen-ai-news -p acumen-oai -p acumen-ambient` 全绿；
  `cargo check --locked --offline --workspace` 43 成员通过。12.24.3 复跑
  `cargo test --locked --offline -p acumen-oai -p acumen-ai-news -p acumen-help -p acumen-host`
  全绿（oai 80 passed、ai-news 37 passed）；离屏端到端 `scripts/verify_oai_agent.py` 在默认 `/`
  与自定义 `ACUMEN_E2E_PREFIX=.` 两套配置下完整 A–K 场景全部通过。
- 线上：`python3 scripts/verify_cloud_release.py --version 12.24.4 ...` 云端 TUF 链/目标/控制台/
  核心/extras 全量校验（12.24.0 为 45/45；12.24.2 为 42/42；12.24.3 为 57/57；12.24.4 为 42/42，
  见 `docs/cloud-verify-12.24.{2,3,4}.json`）；本机 `acumen` 12.24.4 READY（host/console 12.24.4，
  oai 2.12.0、ai_news 2.0.7、ambient 1.9.7、anti_recall 1.3.1、webshot 1.4.1，`worker_errors=[]`）；
  离屏无头浏览器 `scripts/verify_console_ui.mjs` 34/34 通过，`verify_console_design.py` 21/21 通过。
  12.24.1 曾遗漏 3 个宿主子模块的 `CARGO_PKG_VERSION`，由 12.24.2 修复并加入静态检查 + 沙箱
  API 版本断言。

## 8. 演进路线

- 云端补丁对同档位后续版本预计 <1MB；可进一步引入服务端 gz 单成员缓存与按成员增量上传。
- 多平台矩阵构建可复用同一 Forge 缓存与 plan 协议；CI 上启用 `ACUMEN_SCCACHE=1`
  （`SCCACHE_ALLOW_INCREMENTAL=cache`）共享冷缓存。
- 版本槽位已为「只发文档/版本号」的零编译发布铺路，后续可加入 changelog 自动采集与签名证明。
