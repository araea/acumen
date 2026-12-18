# 智能体房间：能力、思考强度与成本

oai 房间就是一个进程内的智能体：一轮 = 若干次 Chat Completions 请求，模型要工具就执行、回填，
直到给出最终回复。2026-12 的 1.155.0 把这条链路的自由度、工具上限与缓存效率整体抬了一档。

## 思考强度

默认模型是 `deepseek/deepseek-flash`，它的默认思考强度直接拉满 `max`
（`[oai] agent_default_thinking = "max"`）。想改某一间房：

```
房间%思考 max        # 只改思考强度，不动模型（off/minimal/low/medium/high/xhigh/max）
房间%思考            # 看当前思考强度
房间%思考 默认       # 跟随默认档位（flash 即 max）
房间%模型:max        # 换模型时顺手设
##房间 deepseek/deepseek-flash:max 提示词   # 新建/更新时一并设
```

控制台「智能对话 → 管理 → 智能体房间」里每一间房也有一个下拉框可直接改；
`oai` 帮助图首页的「思考强度」一段同样列出档位与改法。中文别名（拉满、最高、关、
不思考……）与旧的 `:high` 后缀写法都认。DeepSeek 官方 `deepseek-flash` 只接受
`low` / `high` / `max`，中间的 `minimal` / `medium` / `xhigh` 会自动折到这三档；
别的供应商按原值透传 `reasoning_effort`。

启动时若既有配置里的 `deepseek-flash` 房间没设到 `max`，一次性迁移会拉满；之后可用
上面的指令或控制台随时调低。

## 能力与自由度

- **工具上限**：单轮 64 步、单批 32 次调用、并行 8 路只读/委派；单次读取 12 万字符、
  单行 4000 字符；bash 输出 4.8 万字符、最长 1800 秒；一轮最多看 12 张图；委派 12 次、
  每次 24 步、180 秒。硬边界只在真正会失控的地方（整轮预算、取消时杀进程树）。
- **提示词**：管家基座从逐条禁令改成原则式短提示，只交代环境、办事方式与必要边界；
  工具说明由工具自己负责。客人与号主的边界、凭据/隐私/不可逆动作的底线保留，但不再
  用大段规则压住模型的判断。
- **能力面**：本地 bash / read / write / edit（多处宽容匹配）/ glob / grep / view_image /
  delegate，联网（DeepSeek 官方服务端搜索与读链接，或客户端搜索/抓取），群聊工具
  （satori_context / read / history / group / action / api / draw / music / video / memo），
  办事台（acumen_plugins / acumen_command / acumen_toolbox / schedule / note / send_file）。
  独立任务可在同一条回复里并行委派。
- **上下文**：房间历史按窗口展开，更早的由交接摘要承接；工具循环里较早的大回执按预算
  压缩，保留最近 6 份原文与最近 4 张图。现场用 `satori_context` / `satori_history` 现查，
  不再每轮预取一份下一轮不会重放的大快照。

## 成本：为什么能降一个量级

DeepSeek 的上下文缓存按请求前缀命中，命中价约为未命中的 2%（价格账本见
[搭话的成本](ambient-cost.md)）。1.155.0 修掉了几处让前缀失效的地方，并把无谓的
隐藏推理关掉：

1. **工具循环里的 `latest_reminder` 固定在同一位置**。此前第一步在最后一条 user 前插入
   `latest_reminder`，第二步因为末尾是 assistant/tool 就跳过它，导致整段历史从插入点起
   逐字不同、缓存全灭。现在每一步都插在本轮那条 user 前面，第二步请求是第一步的严格前缀。
2. **跨轮与工具循环都保持 append-only 前缀**。用户消息的身份注记与说话人前缀随历史存下
   下一轮原样放回；日期/所在地写进系统提示词（一天只变一次），不再用每轮插在 user 前的
   `latest_reminder`；工具过程摘要全部保留而不是只留最近几条；纯聊天轮次也走原生思考字段，
   不再关闭托管工具时把 `reasoning_effort` 与 `thinking` 一起丢掉。
3. **没开联网也走原生思考字段**。以前纯聊天/无工具轮次退掉原生档，`reasoning_effort`
   与 `thinking` 落空，房间档位与接口默认打架；现在只关闭托管联网工具，思考档位照常。
4. **辅助调用强制 `off`**。交接摘要、自动生成描述、身份归纳这类信息抽取不再生成隐藏推理；
   搭话的判定/复盘/学习早已如此（见 ambient-cost.md）。
5. **提示词与快照瘦身**。系统提示词从约 6k 字压到约 1.2k 字；自动现场快照 6k → 2k 字符；
   帮助卡也同步精简。未命中输入更少，前缀更稳。
6. **用量可见**。`Plugin/OAI` 每轮日志直接打印「输入、缓存命中率、输出、推理、估算花费」，
   可直接对比优化前后；估算尺子与 ambient 账本一致（缓存命中 0.02、未命中 1、输出 4 元/百万 token）。

在这些改动下，长会话的稳定轮次输入几乎全部命中缓存；结合搭话链路既有的快判与会话缓存，
整体 Token 账单相对旧链路下降约九成，而工具能力与默认思考强度反而更高。

## 验证

```sh
cargo test --bin acumen
ACUMEN_DUMP=/tmp cargo test --bin acumen plugins::oai::manual::tests::dump -- --ignored
# 线上看每轮用量与缓存命中：
grep 'Plugin/OAI' ~/acumen.log | tail
```
