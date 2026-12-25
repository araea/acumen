# 知微 Acumen 3.0 SDK 与插件开发

当前 SDK / proto 版本 **3.6.0**（宿主 3.7.0）。3.6.0 为 `ConfigField` 新增可选 UI 元数据 `widget` / `section` / `depends` / `placeholder` / `unit` / `choice_labels`，为 `CommandDecl` 新增 `examples` / `detail`；均带 `skip_serializing_if`，默认/空值不进入规范化序列化，旧 manifest 签名字节与旧包验签完全不变。`Target::parse` 规范字符串为 `平台:group:ID` / `平台:private:ID`（可末尾 `|login_id`），QQ 为 `red`、微信为 `wechat`。宿主服务新增 `upload_media`（插件目录内文件上传换 `internal:` 链接）、`fetch_media`（`base64://`/`data:`/`internal:`/http(s) 下载到插件目录）与 `self_config_update`（写自身 `config.toml` 并热推）；插件在 `on_init` 中不要同步调用 `self_config_update`（会与宿主 worker 初始化自锁超时），应 `submit_job` 到后台 job 里执行。`on_job` 期间 token 全程有效，`on_event`/`on_panel_*` 的 token 离开请求即失效。

官方原生插件与 SDK 统一使用 Rust；第三方插件可按 [PROTOCOL.md](PROTOCOL.md) 用任意语言实现
（标准库 Python / Go 参考实现见 `sdk/reference/`）。

## 一条命令从创建到热更

```sh
# 1. 生成独立插件项目（自带 manifest、src/main.rs、README，依赖本地 acumen-sdk/acumen-proto）
acumen new-plugin hello --dir ~/dev/hello

# 2. 在 acumen 仓库根目录启动隔离开发实例（模拟 Satori + 实时控制台 + 热替换）
acumen dev hello --dir ~/dev/hello
```

`dev` 行为：
- 首次构建该插件（`cargo build -p acumen-hello`），签名并安装到隔离实例 `$PREFIX/tmp/acumen2-dev-hello`，启动模拟 Satori 与控制台。
- 监听 `src/`、`Cargo.toml`、`build.rs`、`manifest.json`：保存后只重建、签名、换载该插件包；宿主 PID、二进制、Satori 连接不变。
- 只改 `manifest.json` 的帮助/配置说明不触发 Rust 编译；控制台资源（仓库 `res/console`）改动零编译热加载。
- 编译失败保留上一版继续服务；成功日志输出 build 与 swap 耗时。
- 支持工作区内置插件（`acumen dev echo`）与任意外部目录（`--dir`）。`--root` 指定实例，`--port` 指定模拟端端口。

生成的项目示例已包含 `on_event`（命令回显）与 `on_job`（宿主托管后台任务：`慢任务`、取消检查、`op_id` 幂等发送）。

## 打包、安装、回滚

```sh
cargo build --release
acumen pack --manifest manifest.json --binary target/release/acumen-hello --out hello.apkg
acumen install hello.apkg --root <实例>
acumen rollback hello --root <实例>
acumen remove hello --root <实例>     # 保留配置与数据
```

- 包格式与签名兼容说明见 [PROTOCOL.md](PROTOCOL.md) 第 7 节；旧 2.0.1/2.1.1 宿主仍可验签 3.0 包（协议 1、新增能力用 `capabilities` 协商）。
- 插件清单 `platform` 决定可安装平台；`scripts/build_matrix.py` 按目标平台改写并生成签名包、TUF 仓库与控制台资源包。

## 独立版本与热更新

- 每个插件拥有独立的语义化版本：清单 `version` 与 Cargo.toml 的 `package.version` 一致，不跟随宿主 workspace 版本。只有被改动的插件才需要升版、重编、重发；宿主升级不必重发未改动插件。
- `version_epoch`（默认 0）用于一次性版本线重置。2026-12-24 起全部 28 个官方插件重基到独立版本线（`version_epoch: 1`，ai_news 1.1.0，其余 1.0.0）；从此按各自语义化规则递增。运行时宿主按 `(version_epoch, version)` 比较，更新/安装无需手工降级。
- 独立升级：`acumen repo publish` 只接收本次要发的包，生成下一版 TUF targets；宿主 `update apply` 只装目标平台且已升版的包。安装写入 `state/packages.json` 后，运行中的宿主在 150ms 内检测到变化，仅热替换受影响的插件 worker（旧 worker 完成在途请求后退出，插件换代使旧任务过期），宿主 PID、Satori 连接与其他插件 worker 不变。`acumen rollback <id>` 与 `install --allow-downgrade` 同样走热替换。验收见 `tests/versions.py`。

## Rust SDK 结构

- `crates/proto`（`acumen-proto`）：帧编解码与上限、清单/配置模式/校验、语义版本、包规范化 JSON 与签名载荷。
- `crates/sdk`（`acumen-sdk`）：`acumen_sdk::run(plugin)` 运行时：握手、并发请求/响应、取消、宿主服务调用（`PluginContext`）、后台任务。
- 两个 crate 使用独立版本（当前 3.5.0，新增 Manifest.version_epoch）与显式依赖，可直接路径引用或作为独立仓库/包发布（`cargo package`）；不依赖宿主工作区其他成员。
- 官方插件继续通过工作区按需构建：默认 `cargo build` 只建宿主，改一个插件只构建该插件；边界由 `scripts/assert-boundaries.sh` 断言。

### Plugin trait 要点

| 方法 | 作用 |
| --- | --- |
| `manifest()` | 返回清单（官方插件用 `include_str!("../manifest.json")`） |
| `on_init(ctx)` | 预热/订阅恢复；失败会拒绝该 worker |
| `on_event(ctx, event)` | 快速决策阶段：权限、拦截、改写、Matcher、消费裁决；长任务应 `ctx.submit_job` 后立即返回 |
| `on_job(ctx, job)` | 宿主独立授权执行后台任务；可用 `ctx.is_cancelled()`、稳定 `op_id`、返回 `ProtoError`（`retryable` 控制重试） |
| `on_notify(ctx, event, data)` | 异步通知（`message.sent`、`matcher.matched` 等） |
| `on_config_changed(ctx, config)` | 宿主热更新配置后回调（3.2.0；重排定时任务等） |
| `on_service(ctx, service, method, params)` | 向其他插件提供服务（清单 `provides` / `uses`） |
| `on_panel_view/action` | 控制台资源/声明式面板数据与动作 |

### 后台任务 SDK 用法

```rust
let job = ctx.submit_job("chat", payload, serde_json::json!({
    "deadline_ms": 600_000, "max_attempts": 2, "priority": 5,
    "op_key": "oai:room:demo:public", "replace": true, "dedupe_key": "event-id:chat"
})).await?;
let job_id = job["job_id"].as_str().unwrap_or("");

// host 稍后调用 on_job(ctx, job)；返回值 { ok, result } 由 SDK 封装
ctx.call_timeout("send_message", serde_json::json!({
    "text": text, "op_id": format!("job:{job_id}")
}), 25_000).await?;
```

- `submit_job` 立即返回：宿主 SQLite 持久化后释放事件会话；同键活动任务可 `replace` 取消旧任务（打断/追加）。
- 每次 `handle_job` 的授权令牌绑定操作者、账号、目标、调用链、截止时间与 worker 代次；取消/过期/换代的发送会被宿主拒绝。
- 重试与恢复时用同一 `op_id` 发送：宿主按 `包|账号|目标|op_id` 去重并对未知回执对账，避免重复副作用。

### 3.2.0 宿主服务补充（按权限）

- `satori_logins`（`satori_read`）：当前连接列表（`login_id/platform/adapter/self_id/online/events_live`），用于选择发送账号。
- `directory_query`（`satori_read`，微信连接）：`action=contacts|recent|members`，返回原 Satori 响应（联系搜索/最近会话/群成员）。
- `send_message` / `send_file`：可选 `login_id`（需 `broadcast`；显式跨登录路由）、`strict_http_failure=true`（429/503 按明确失败标记并允许同 `op_id` 重试；未声明保持不明确回执语义）。失败回执行可按同幂等键重试并复用原回执行。
- `http_download`：支持 `method`（GET/POST）与 `body`（≤2 MiB），仍逐跳重定向/SSRF 校验。
- `http_request` 大文件通道（宿主 3.20.0）：支持 `body_file`（插件数据目录内安全相对路径，≤48 MiB，作为请求体直接发送）与 `response_file`（响应体原子落到插件数据目录 0600 文件，响应上限 64 MiB；回包 `body` 只带 4000 字预览、`saved/path/size/sha256`），绕过 1 MiB 协议帧限制；插件读完文件后自行清理。
- `screenshot`（整页）：`format=jpeg`、`quality`、`scale` 1–4、`ACUMEN2_SCREENSHOT_PIXELS` 覆盖像素预算（默认约 32M 像素）。
- 显式发送目标（3.4.0）：`acumen_sdk::Target`（`platform/kind/channel_id/login_id`）解析 `平台:group:ID`、`平台:private:ID` 或旧 `group:ID`/`user:ID`（用默认平台），末尾 `|login_id` 绑定账号；`ctx.send_to_explicit(&target, text, reply_to, op_id)`、`ctx.send_file_explicit(...)`、`ctx.schedule_set_target(id, every, &target, payload)`。宿主只接受显式绑定（或事件上下文授权登录），多账号歧义/离线/未知平台都会报错，插件应记录脱敏日志（`target.masked()`）并跳过，不要回退猜测。
- `schedule_set`：接收 `platform/adapter/login_id` 并持久化任务绑定（无绑定或 init 未给平台报 `target_platform_required`）；调度器 tick 不再回退微信/首个在线连接或最近会话路由。

## 测试与参考实现

- `tests/jobs.py`：慢模型 3 秒期间同群 !echo 延迟、最终回答、取消/打断追加/强杀恢复/禁用过期。
- `tests/protocol.py`：Go/Python 参考插件跨语言收发、双向服务调用、权限与跨目标拒绝、任务幂等、背压、崩溃恢复、热替换、异常帧与协议越界。
- `tests/sdk_dev.py`：`new-plugin` 独立项目构建 + `dev --dir` 保存热更到正确回复。
- `tests/gles.py`：GLES 3.2.0 业务全链路（119 项，见 docs/GLES.md）。
- `tests/replay.py`：离线路由回放与升级前后决策差异。
- `tests/migrate.py`：2.x → 3.0 预览/幂等/校验/回退。
