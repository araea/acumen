# 知微 12.7.0 设计记录：筛选语义、GLES 面板卡片、OAI 供应商管理与 Cookie 双向联动

> 范围：控制台前端（`res/console-src`）、宿主配置同步（`crates/host/src/console/config.rs`）、OAI 插件（`crates/plugins/oai`）、GLES/点歌/视频解析清单与包。所有验证均在 Termux 本机离屏 headless Chromium 与隔离 mock-satori 夹具完成。

## 1. 反馈 → 根因 → 方案

| 反馈 | 根因 | 12.7.0 结果 |
| --- | --- | --- |
| GLES 配置页点击「面板」页签后，“配置与运行都在…”标签显示不全、后文被遮盖 | `.row-title > span:first-child` 的省略规则误命中了标题文本节点后面的第一枚 `span.chip`；`row-title` 不换行且 chip 可被 flex 压缩；面板说明又被 `-webkit-line-clamp: 2` 截断 | 标题文本包进 `.row-title-text`；`.panel-card` 改为 `auto / minmax(0,1fr) / auto` 网格 + 标题换行 + chip `flex: none` + 说明完整显示；窄屏按钮整行；`chip` 全站禁止被压缩。390px 实测 chip `scrollWidth=clientWidth=113px`，说明 `scrollHeight=clientHeight`。 |
| GLES 被归入「系统与工具」 | manifest 与前端映射均为 `system` | manifest 与 `data.js` 双处改为 `feed`，筛选「资讯与提醒」可直接看到 GLES；用途分类同步显示为资讯与提醒。 |
| 功能筛选项“群聊互动”表意模糊 | 六类中「群聊互动 / 群聊管理」语义重叠；`chat` 实际包含点歌/复读/表情/撤回跟随等玩法 | 重命名为：**AI 与模型 / 聊天玩法 / 群务管理 / 图片与视频 / 资讯与提醒 / 系统与工具**，短标签同步为 AI 模型 / 聊天玩法 / 群务管理 / 图片视频 / 资讯提醒 / 系统工具，并重写六类用途说明。帮助分类、库分组、面板/配置索引共用同一映射。 |
| OAI 配置页与专用页配置供应商逻辑不完善 | 供应商分散在 `config.toml [oai.providers]`、插件 `config.json` 默认接口与 `local_providers` 三处；专用页只有拉模型/测延迟，没有添加、编辑、删除、默认模型；配置页又把用户指回专用页，形成死循环 | 以 Magpie 供应商工作流为蓝本补齐统一管理面：预置厂商、保存即拉取模型、编辑留空保留密钥、测试、模型标签一键设默认、移除引用保护；面板配置写入 0600 `config.json` 的 `local_providers` 并覆盖同名配置项，被移除的配置文件项记入 `hidden_providers`，可通过重新添加恢复。配置页只保留全局请求/上下文/工具参数并明确引导。 |
| 点歌 B 站 Cookie 一键同步按钮不存在 | 9.0.0 的 `SyncRow` 函数在 12.0 控制台重写后仍存在但未被字段容器渲染 | `FieldCtl` 对声明 `sync_from` 或 `sync_group` 的密钥字段渲染 `SyncRow`；同时升级为**双向联动**：新增 `ConfigField.sync_group`，点歌与视频解析同组，一方已配置可一键拉取，对方未配置可把当前值一键推送过去；两边都已配置时同时提供「从X同步 / 同步到X」。服务端仅同步密钥字段、响应/审计不回显明文。 |

## 2. 跨体系设计综合（2027 活界面延伸）

延续 `docs/DESIGN_CHARTER_2027.md` 的「晨白纸墨 + 翡翠信号 + 单层结构 + 可访问性硬门槛」，本轮面向**可操作 Web 控制台**综合：

- **Material 3 Expressive**：工具栏胶囊/分段层级、44px 触控热区（pointer: coarse 自动抬升）、状态色成对容器；provider 编辑器以 tonal 卡片而非重阴影叠层。
- **shadcn/ui + Radix/Base UI**：语义令牌单一来源；`aria-label`/`role=form`/`aria-modal`/`aria-expanded`；确认弹层与下拉、datalist 使用浏览器原生轻量控件，减少运行时依赖。
- **Ant Design 6 / MUI**：表单 = 标签 + 说明 + 控件的三段式；危险操作二次确认并说明影响（引用中的默认模型与房间会被清理）；错误信息先给原因再给下一步。
- **Apple HIG / Fluent 2**：36/40/44px 控件梯度、8/12/16 圆角同心、1px 发丝与轻量阴影；窄屏主操作整行、不裁切。
- **Magpie（2026，yetone/magpie）**：供应商管理吸收「预置厂商一键接入 → 填一个密钥 → 自动拉模型 → 模型清单点选 → 测试 → 默认模型 → 移除保护」的低心智流程；保留 Acumen 自身按房间覆盖模型与群聊指令接入，不引入其网关/路由复杂度。
- **未来设计语言预判**：状态组件不再以颜色单通道表达；表单/管理面统一为「清单卡片 + 就地编辑 + 可逆操作」；密钥类配置默认脱敏并由服务端完成联动；筛选分类以动作/对象而非模糊场景命名；同一语义映射只维护一处，跨页面共享。

## 3. 方案对比与取舍

### 3.1 供应商管理

| 方案 | 交互路径 | 结论 |
| --- | --- | --- |
| A 继续只改 `config.toml` | 用户需手写 TOML、无法在面板删除/测速、密钥脱敏后无法复制 | 拒绝：正是反馈根因 |
| B 把面板配置写回 `config.toml` | 插件无宿主配置写权限，需新增通用配置写 RPC 与并发锁，安全面扩大 | 拒绝：收益低、侵入大 |
| **C 以插件 0600 `config.json` 为面板管理面，覆盖同名配置文件项（采用）** | 预置/自定义添加，保存自动拉模型，编辑留空保留密钥，删除按引用保护并可隐藏配置文件项；`resolve_endpoint` 统一读取生效凭据 | **采用**：与既有「指令接入」存储同源；不改宿主配置写边界；响应/日志/审计零密钥 |

### 3.2 功能筛选项

| 方案 | 命名 | 结论 |
| --- | --- | --- |
| A 保留「群聊互动」 | 与「群聊管理」一字之差，用户无法预判点歌/复读归哪 | 拒绝 |
| B 增加到 8 类 | 移动端 4 列网格变 3 行，筛选成本上升 | 拒绝 |
| **C 六类语义重写（采用）** | AI 与模型 / 聊天玩法 / 群务管理 / 图片与视频 / 资讯与提醒 / 系统与工具 | **采用**：每类对象/动作可一句话说清；GLES 归资讯与提醒；移动端 4+3 网格仍两行 |

### 3.3 Cookie 同步

| 方案 | 能力 | 结论 |
| --- | --- | --- |
| A 仅恢复单向按钮 | 点歌 ← 视频解析 | 体验仍割裂：先配了点歌则要先去视频解析重填一次 |
| **B `sync_group` 双向声明 + `direction=pull|push|auto`（采用）** | 同组密钥字段互为镜像；UI 根据两边是否已配置自动显示拉取/推送/双向按钮；默认 pull 保持旧接口兼容；服务端校验同组/引用关系与密钥类型，审计只记插件与字段名 | **采用**：配置任意一边即可一键补齐另一边；旧 `sync_from` 声明继续有效 |

## 4. 关键细节与无障碍

- GLES 配置卡片补齐面板磁贴与「打开 GLES 推送台」按钮间距；面板页签说明不再截断；打开资源面板后头部副标题「GLES 仓库 · 配置与运行都在这里」完整显示。
- 供应商编辑器：6 个预置（DeepSeek/OpenAI/Kimi/智谱 GLM/通义千问/硅基流动）自动填标识与地址；密钥框 `type=password` + `autocomplete=new-password`；编辑态占位明确「已保存，留空保持不变」；保存并拉取与仅保存分离；模型标签点击设为默认并带 `title` 说明；移除弹层展示 `正在使用` 清单。
- 同步行：缺源/双空禁用、源空目标有值时显示「同步到X」、源有值时显示「从X同步」、双边都有值时双向按钮；同步后只刷新目标字段草稿，保留其它未保存修改；动态导入避免配置字段模块循环依赖。
- 对比度/尺寸：OAI 页桌面 50 节点最低 4.72:1、移动端 47 节点最低 5.2:1，0 违规；390px 下 GLES 面板卡片、OAI 卡片与编辑器横向溢出 0px。

## 5. 验证证据

- `python3 tests/config_truth.py` **25/25**（新增 8 项供应商 CRUD/密钥不回显/默认模型/引用保护/配置文件项隐藏与恢复）。
- `python3 tests/cookie_sync.py` **23/23**（原 16 项 + push/reverse pull/auto 双向/幂等/审计）。
- `python3 tests/ui_v13.py` → `docs/ui-v13-results.json` **20/20**（真实 Chromium：筛选重命名与 GLES 归类、GLES 面板卡片不裁切、Cookie 拉取/推送双向、OAI 供应商添加/拉取/设默认/编辑保留密钥/测试/移除、移动端无溢出与对比度）。
- `python3 tests/console.py`：浮层回归 **89/89**、v12 综合审计 **125/125**（60 页面组合 0 溢出/0 异常、47 状态 3500+ 文本节点 0 对比度违规）。
- `python3 tests/ui_v12.py` **19/19**；`cargo test -p acumen-proto -p acumen-host -p acumen-oai` 通过（proto 13、host 30 passed/6 ignored、oai 26）；clippy `-D warnings` 与 rustfmt 通过。
- 性能采样（`docs/ui-v13-results.json#timings`）：功能筛选点击到列表重排中位 ~4ms、OAI 页就绪 ~0.5s（含首次拉取面板数据）。对比 12.6.0，本轮无新增运行时依赖，新增 JS 约 14KB（gzip 前），CSS 约 2KB。

## 6. 主要文件

- 控制台：`res/console-src/src/core/data.js`、`res/console-src/src/pages/{oai,plugin-sheet,config-fields}.js`、`res/console-src/styles/{components,pages}.css`、构建产物 `res/console/`。
- 宿主/协议：`crates/proto/src/manifest.rs`（`sync_group` + 序列化省略单测）、`crates/host/src/console/config.rs`（双向同步/审计）、`crates/host/src/trust.rs` 与 `crates/host/src/update.rs`（信任根 v2 迁移兼容）。
- 插件清单：`crates/plugins/{oai,gles,song,video-parse}/manifest.json` 及对应 Cargo 版本。
- 测试/工具：`tests/{config_truth,cookie_sync,ui_v13}.py`、`scripts/ui_v13_e2e.mjs`。
