# OAI 回复卡片 · Lumen Folio 2030 设计契约

> 适用范围：`crates/cards`（`acumen-cards::folio` 原生卡片设计系统）与
> `crates/plugins/oai/src/card.rs`（OAI 回复卡片版式与发送链路）。
> 旧版 Lumen Ink 2027 的 CSS 层（`crates/cards/assets/lumen-card.css`）保留给
> 仍走 HTML 截图的插件（help / gles / stats 走势图），语义令牌与本契约同源。
> AI 资讯（ai-news 2.0.2）已迁移到 Folio，并把设计语言扩展为「资讯即报刊」，
> 见 [NEWS_FOLIO_2030.md](NEWS_FOLIO_2030.md)。

## 1. 设计纲领：对话即刊本（2030–2040 设计语言）

聊天回复不再是一段段气泡文字，而是一份**排版好的刊本**：

| 纲领 | 落地 |
| --- | --- |
| **对话即刊本** | AI 长回复成为一页纸本：宋体刊头、卷号分节（`01 — 对话与房间 ——— 6 条`）、页脚来源strip（模型 · 耗时） |
| **纸电共生** | 印刷排版语言（衬线展示字、发丝线、卷号、朱砂印）用数字精度绘制：HarfRust 塑字、可变字重、4 相位亚像素字形光栅 |
| **信息建筑即装饰** | 层级靠发丝规则线、卷号、留白与栏宽，而不是层层阴影与彩色卡片；装饰只保留一个签名：卡片右下 45° 微切角（24px 圆角 + 14px 切角）与页脚 20px 朱砂印「微」 |
| **静默的智能** | 无 AI 渐变色、无闪烁装饰；卡片自带「可读性元信息」（`255 字 · 阅读约 1 分钟`）与来源 strip，自描述、可核对 |
| **信号而非装饰** | 90% 墨与纸、≤8% 翡翠信号（强调查询/命令/成功状态）、≤2% 朱砂印（卷号与品牌印记） |
| **认知节拍** | 版心 480px、内容栏 416px（≈27 个汉字/行）、4px 基准网格、正文 15px / 1.72 行高，先扫读后精读 |
| **同一件事处处一致** | 命令一律 `› 指令` 胶囊、计数一律右对齐胶囊、模型一律等宽芯片、危险一律朱砂红 callout |

体系综合：Material 3 Expressive 的色调角色/形状尺度与状态语义；shadcn / Radix 的
语义令牌与 `data-*` 变体纪律；AntD / MUI 的数据密度与浮层层级观；以及纸本编辑设计
（衬线刊头 + 发丝线 + 卷号 + 印章）的签名语言。

## 2. 三层令牌（`crates/cards/src/folio/tokens.rs`）

原始色 → 语义角色（`Palette`）→ 组件别名（`r` / `fs` / `lh` 常量与组件函数）。
组件不写裸色值；全部取色经 `Theme::by(dark).pal`。

| 角色 | 晨纸 Day | 夜墨 Night | 最低对比（实测） |
| --- | --- | --- | --- |
| 纸面 `paper` | `#EBE7DD` | `#0C0F13` | — |
| 卡面 `sheet` | `#FFFDF8` | `#141920` | 墨/卡面 17.8 / 16.0 |
| 内嵌 `well` | `#F6F2E9` | `#1A2029` | 次级墨/内嵌 7.6 / 8.6 |
| 强内嵌 `well_strong` | `#EAE4D6` | `#242B37` | — |
| 正文墨 `ink` | `#14161A` | `#F2F4F7` | ≥ 14.7 |
| 次级墨 `ink_muted` | `#474D59` | `#B4BCC8` | ≥ 6.9 |
| 注脚墨 `ink_faint` | `#636976` | `#909AA9` | ≥ 4.9 |
| 发丝线 `hairline` | `#DDD6C8` | `#2B3340` | — |
| 翡翠信号 `accent` / `accent_strong` | `#0A7A5A` / `#075C45` | `#46D9A0` / `#86EDC2` | 强信号/卡面 7.9 / 12.5 |
| 翡翠柔底 `accent_soft` / `accent_tint` | `#E2F2EB` / `#C5E8DB` | `#103327` / `#0E3D30` | 芯片文字 6.1 / 8.6 |
| 朱砂印 `seal` / `on_seal` | `#A83324` / `#FFF8F2` | `#E8836C` / `#1F0B07` | 6.3 / 7.1 |
| 夜墨底板 `inverse` | `#11161D` | `#0A0D12` | 代码 5.9–11.8 |
| 语义四件套 info/success/warn/danger | 均 ≥ 6.8（文字/底） | 均 ≥ 8.1（文字/底） | 条/底 ≥ 3.0（WCAG 1.4.11） |

对比度由 `folio::tests::tokens_meet_wcag_aa_day_and_night` 锁死（文字 ≥ 4.5:1，
图形条 ≥ 3.0:1，覆盖明暗两套、全部语气与代码高亮）。

## 3. 字阶与版式尺度

- **字体三角**：展示字 `Noto Serif CJK SC`（可变字重 400–900，宋体刊头/分节/房间名）、
  正文 `Noto Sans CJK SC`（400–900，正文/标签/注释）、数据 `DejaVu Sans Mono`（命令/模型/耗时）、
  彩色 emoji `Noto Color Emoji`（COLR/CPAL，resvg 光栅缓存）。字体经 `fontdb` 从系统发现，
  支持 `ACUMEN_FOLIO_FONT_{SANS,SERIF,MONO,EMOJI,DIR}` 环境变量覆盖，缺字自动跨字体回退。
- **字阶**：刊头 29/25/22（>10 字 / >17 字自动降档）、副题 14、分节标题 16.5、正文 15、
  列表 15、注释 13/12.5、微标签 11/10.5、代码 12.5/11.5；行内代码 0.875em 等宽 + 4px 内边距芯片。
- **字号下限**：所有文本 ≥ 10.5px（审计硬约束，`tiny-text` 违规阈值 10.0）。
- **栏宽**：480 版心 → 12px 纸边 → 卡面 456px → 20px 内边距 → 416px 内容栏；
  正文 15px 时约 27 个汉字/行；`text-out-of-column` 由审计拦截。
- **行高**：刊头 1.24、正文 1.70–1.72、注释 1.56、代码 1.68；行盒基线 = 半行距 + 上升部。
- **圆角**：卡面 24 / 右下切角 14、版块 14 / 12、芯片 8 / 6 / 5、胶囊全圆。
- **间距**：分节间 18、分节头→内容 9–10、段间距 10、列表项 4.5、芯片 5–6。

## 4. 组件语法

| 组件 | 规则 |
| --- | --- |
| 顶栏 Masthead | 28px 品牌磁贴（与 WebUI 站点图标 `#i-logo` 同源的「翡翠明眸」平面标志：`#007650` 牌面、`#F7FEFA` 明眸、`#A7F3D0` 瞳叶、0.14 白描边，无渐变）+ 宋体「知微」+ 发丝竖线 + 语境标签（速查/房间/模型/历史/AI 回复…）；右侧指令胶囊 `› !oai` 或时间戳胶囊。几何统一由 `folio::kit::masthead_brand` 产出，OAI 与 AI 资讯共用 |
| 刊头 Hero | 宋体 900 标题；副题或自描述元信息；AI 回复在副题缺省时自动生成「N 字 · 阅读约 M 分钟」 |
| 仪表带 Gauge | 单容器 + 发丝分隔读数格；标签 11px 弱墨，数值 15.5px 800 或等宽强调色 |
| 分节头 Section | 朱砂卷号 `01` + 图标 + 宋体标题 + 发丝导线 + 右侧计数胶囊 |
| 指令表 CommandGrid | 双列栅格 + 发丝分隔（替代散落卡片），等宽指令强调色 + 说明（支持行内代码芯片） |
| 房间列表 RoomList | 连续行 + 发丝分隔；36px 首字头像四色调；名称宋体 + 右对齐计数；描述两行截断；模型/工具/思考芯片流式换行 |
| 模型供应商 Provider | 状态点 + 名称 + 「默认」徽章 + 前缀（按可用宽度截断）+ 计数；双列芯片（高亮=实心翡翠，可两行）；「另 N 个见控制台」虚线行；失败态整卡危险柔底 |
| 历史时间线 Timeline | 用户右对齐翡翠柔底气泡（右下 4px 收角），助手左对齐内嵌底气泡 + 发丝边；气泡宽度按内容自适应；头行 `#序号 角色 元信息`；附件芯片独立成行 |
| 提示词板 Prompt | 内嵌底 + 左侧 3px 信号条 + 预排换行 |
| 芯片格 ChipsGrid | 双列编号模型芯片，高亮实心翡翠 |
| 键值面板 KV | 行式键值，值右对齐可换行（等宽/正文） |
| 提示块 Callout | 语气柔底 + 1px 语气边线 + 左侧 4px 直条 + 语气图标 + 右下 7px 切角 |
| 空态 Empty | 1.5px 虚线框 + 26px 线图标 + 居中标题/说明 |
| 页脚 Footer | 发丝线 + 来源 strip（翡翠点 + 等宽模型/耗时）或提示/指令 + 右侧朱砂印「微」（品牌名只在顶栏出现一次） |
| Markdown | H2 宋体带底线 / H3·H4 黑体；无序=翡翠圆点（嵌套空心环）、有序=等宽强调数字、任务=复选框；引用=翡翠柔底左条；代码板=夜墨底 + 语言栏 + 行数 + 轻量语法高亮（JSON/TOML/YAML/Shell/Rust/Python/JS/SQL）+ 预排换行；GFM 表格（表头强内嵌底、列对齐、竖分隔线）；`---` 分隔线；行内 粗体/斜体/删除线/链接/代码芯片 |

## 5. 交互与动效契约

卡片在群聊中作为 PNG 发送（静态、零外链）；同一份排版 IR 同时投影为 HTML 镜像
（`folio::mirror`），支撑离屏验收与「卡片舞台」交互预览：

- **墨迹落纸入场**：`folio-rise` 0.46s `cubic-bezier(.2,.75,.25,1)`，按纵向阅读带
  `data-band`（每 128px 一带）错峰 `58ms/带 + 9ms/元素`，上浮 8px 淡入；
  `prefers-reduced-motion: reduce` 下动画完全关闭。
- **舞台交互**（`scripts/verify_card_design.mjs` 生成 `stage.html` 并验收）：
  8 类卡片目录切换、明/暗主题分段开关、重播入场按钮、状态栏（`AI 回复 · 晨纸 · 480 × 715`）；
  键盘 `←/→` 切卡、`T` 明暗、`R` 重播、`1/2` 直接切主题；`aria-pressed` / `aria-current` / `aria-live` 同步。
- **发送链路行为**：长回复/长提示在插件内同步直绘（Layout 1.9ms + Paint/Encode 5–6ms），
  不打断当前会话、不依赖宿主 screenshot 服务与 Chromium；可缓存的目录面板按内容哈希
  （`Notice` 调试签名 + 主题 + 倍率 + 设计版本）落盘 600 权限 PNG，24h TTL、最多保留 24 张；
  一次性内容（提示词/历史/长错误/回复）写 `out/once` 或 `out/card-<job>.png` 并在发送后清理；
  出图失败/超高/缺字体一律自动回退纯文本，不重复发送。

## 6. 关键设计对比（实测择优）

展示字族三方案（`OAI_CARD_VARIANTS=1` 输出 `variants/`，chat 与 help 夹具，light，2×）：

| 方案 | chat 高度 / 体积 | help 高度 / 体积 | 审计 | 结论 |
| --- | --- | --- | --- | --- |
| **V1 刊本宋体（选定）** | 715px / 187.1KB | 1123.5px / 375.9KB | 0 违规 | 衬线刊头与黑体正文形成清晰层级，编辑气质最强、辨识度最高 |
| V2 理性无衬线 | 715px / 185.7KB | 1123.5px / 369.8KB | 0 违规 | 更中性但趋同常见 AI 卡片，缺少签名感 |
| V3 等宽标签 | 715px / 186.0KB | 1123.5px / 369.9KB | 0 违规 | 拉丁/数字等宽而汉字回退黑体，中英混排气质割裂 |

三者在高度、体积、耗时上几乎一致（渲染路径相同），因此以识别度与层级可读性择优 V1。

## 7. 性能契约（原生直绘 vs Chromium CDP 截图）

基线（同机同夹具，旧链路 `capture_formatted` 暖态单卡，480×2×，PNG）：
help 482.1 / rooms 392.5 / models 410.3 / history 420.6 / chat 410.7 / error 392.3 ms，
均值 **415.5ms**（≈2.4 张/秒，且被宿主 CDP 互斥锁与插件 `RENDER_LOCK` 双重串行化）。

新链路 `CARD_BENCH=1 cargo test --release -p acumen-oai card::tests::bench_render_speed_when_requested`
（20 轮均值，典型设备负载下）：

| 指标 | 实测 | 对照 | 加速 |
| --- | --- | --- | --- |
| 暖态单卡渲染均值（7 夹具） | **5.1–6.2ms** | 415.5ms | **约 67–81×** |
| 小卡（错误 / 提示词） | **2.7ms** | 392ms | **约 145×** |
| 冷启动首卡（字体加载 + 首轮字形光栅） | 26–60ms | Chromium 冷启动首卡 ≥ 600ms | ≥ 10–20× |
| 布局（解析 + 塑字 + 断行 + 审计） | 1.9ms | — | — |
| 并行吞吐（4 线程，回复卡） | **330–480 张/秒** | 2.4 张/秒（串行 CDP） | **约 140–200×** |
| PNG 体积（均值） | 198KB | 旧 HTML 截图 201KB | 持平 |

关键手段：持久线程本地画布缓冲（省去每次 5MB 级清零与分配）、解析式圆角 SDF 柔影
（只扫描卡外环带，替代整面阴影填充）、4 相位字形覆盖率缓存 + 逐像素跳过空列、NEON
`vld4q_u8/vst3q_u8` RGBA→RGB 去交织（0.15ms）、`png` Fdeflate + Adaptive 快速编码（2.5ms/1.4M px）。

## 8. 设计纲领 → 可验证产出映射

| 设计纲领 | 验证产出 |
| --- | --- |
| 令牌对比度 ≥ WCAG 2.2 AA | `cargo test -p acumen-cards --lib`（`tokens_meet_wcag_aa_day_and_night`） |
| 排版零容忍：不重叠 / 不越界 / 字号下限 / 行宽 | 每张卡出图前 `audit_page`；OAI 夹具测试与 `verify_card_folio.py` 断言 `violations == 0`（含超长无空格、嵌套列表、表格、emoji 边界卡） |
| 断行禁则（标点不落行首 / 括号不落行尾） | `folio::tests::kinsoku_prevents_leading_punctuation`、`long_unbreakable_word_wraps_without_overflow` |
| 品牌只出现一次 + 朱砂印签名 | HTML 镜像 `brand-name` 唯一 + `verify_card_design.mjs` 全部 56 个 HTML 校验；PNG 中 `seal_present` 像素校验 |
| 右下微切角签名 | `verify_card_folio.py`：切角三角内为纸面、邻近卡内为卡面、圆角内外像素校验 |
| 晨纸/夜墨双主题 | 16 张夹具明暗各一：角点纸面色、卡面色、墨/翡翠/朱砂像素占比、主题隔离校验 |
| 视觉同源（PNG 与 HTML 镜像同几何） | `card_fragment/page_html` 由同一 `Page/Op` 投影；`mirror_projects_ops_with_single_brand_and_anim_bands` 单测 |
| 入场动画与减弱动效 | `verify_card_design.mjs` 舞台：`animation-name=folio-rise`、重播计数递增、`prefers-reduced-motion` 下 `animation-name=none` |
| 舞台交互（切卡 / 明暗 / 键盘 / 无溢出 / 无报错） | 同上：`stage:initial_* / dark_toggle / dark_palette / replay_increments / key_right / key_theme / nav_click / no_overflow / no_js_errors` |
| 3 方案实测对比 | `OAI_CARD_VARIANTS=1` 输出 `variants/`，`verify_card_folio.py` 校验同高/零违规 |
| 左上角品牌图标与 WebUI 站点图标同源 | `acumen-cards` 单测 `brand::tests`：`brand_tile_matches_webui_icon_svg_byte_for_byte`（与 `res/console/icon.svg`、`#i-logo` 逐字符相等）与 `native_brand_raster_matches_webui_icon`（tiny-skia 直绘 vs resvg 渲染 `icon.svg`，4× 逐像素 mean_abs_diff < 0.1）；`verify_card_folio.py` / `verify_ai_news.py` 校验每份 HTML 镜像含 `#i-logo` 全文并逐像素校验 PNG 左上角磁贴（`#007650`/`#F7FEFA`/`#A7F3D0`、圆角、无旧渐变）；`verify_card_design.mjs` 比对 DOM `.brand-tile` 与 WebUI `#i-logo` |
| 顶栏版式跨插件一致 | `folio::kit::masthead_brand` 单一几何来源，OAI 与 AI 资讯回复卡片共用；`verify_ai_news.py` 同步执行品牌磁贴校验 |
| 性能 100× 级提升 | `verify_card_folio.py` 解析 `CARD_BENCH`，断言单卡均值 < 9ms、小卡 < 5ms、冷首卡 < 150ms、吞吐 > 200 张/秒、小卡加速 ≥ 80×、吞吐加速 ≥ 100×，并打印实测加速比 |
| 出图失败/超高回退 | OAI 单测 `all_fixtures_pass_layout_audit`（超高返回错误）与 `main.rs` 既有回退分支 |

运行：

```sh
python3 scripts/verify_card_folio.py          # 原生 PNG/审计/镜像/方案/性能（约 1 分钟）
node scripts/verify_card_design.mjs           # 旧 HTML 卡片 + OAI 镜像 + 交互舞台（约 45 秒）
cargo test -p acumen-cards --lib              # 令牌 / 断行 / 审计 / 镜像单测
cargo test -p acumen-oai card::tests          # OAI 卡片单测与夹具
```

## 9. 文件结构

- `crates/cards/src/brand.rs`：知微品牌标志「翡翠明眸」唯一同源几何（`LOGO_INNER` 与 WebUI `#i-logo` 逐字符一致，常量驱动原生光栅 `draw_brand`）
- `crates/cards/src/folio/tokens.rs`：三层令牌、明暗调色板、字阶与圆角常量
- `crates/cards/src/folio/text.rs`：字体发现、HarfRust 塑形、CJK 断行禁则、字形/emoji 缓存
- `crates/cards/src/folio/paint.rs`：排版 IR（`Page`/`Op`）、tiny-skia 画家、图标、品牌磁贴、SDF 柔影、NEON 去交织、PNG 编码
- `crates/cards/src/folio/md.rs` / `md_render.rs`：Markdown 解析、语法高亮、刊本渲染
- `crates/cards/src/folio/kit.rs`：`Doc` 构建器与通用版块（含跨插件共用的 `masthead_brand` 顶栏品牌锁定位；2030.1 追加群务刊本原语 `FolioShell` / `ledger_rows` / `footer_bar` / `finish_card`，供潜水清理与入群欢迎复用，见 [GROUP_FOLIO_2030.md](GROUP_FOLIO_2030.md)）
- `crates/cards/src/folio/mirror.rs`：同一 IR 的 HTML 镜像与舞台动效 CSS
- `crates/cards/src/folio/audit.rs`：排版零容忍审计
- `crates/plugins/oai/src/card.rs`：Notice → Page 版式、缓存与发送文件、镜像、夹具与基准
