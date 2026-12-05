# 排序单提醒（`kanban_remind`）

默认关闭。只读登录、选工厂、分页查询 `PDO` 排序单：物产 `574452`、乔路铭 `280088` 匹配排序组拉动（`SOG`）和选装排序拉动（`SOO`）；美辰 `576075` 和其它未确认的供应商仍只查 `SOG`。排除库间拉动、已出库、已关闭和有提示的单据；状态为 `0` 但提示里已有「出库成功」也不发。不启动仓库 App，不做出库或打印。本版只发文字；需求时间必须有已核实的字段才显示，不拿创建时间冒充。

## 本机准备

1. 安装并登录知言（satori-wx）。沿用 Acumen 的 `[[bots]] module = "satori_wx"`，端口和令牌由本机模块提供，不必把令牌复制到聊天或插件配置。仅接受本机回环地址上已建立事件会话、发送就绪的 `wechat` 账号。
2. 安装并授权 **Termux:API** App 和 `pkg install termux-api`，让 `termux-wifi-connectioninfo` 能读取 SSID、BSSID、IP 和连接状态（按 Android 版本开启位置或附近设备权限以及所需系统开关）。连接**确认可信**的仓库 Wi-Fi 后，在本机核对这些值，不要发布输出。插件每次请求都复核 SSID/BSSID，并绑定 WLAN 接口和 Wi-Fi IPv4；没有权限或绑定失败就不访问仓库。不走系统代理、不跟随重定向。SSID/BSSID 可伪造，仓库使用 HTTP 时也不提供 TLS 的服务器认证；不要在陌生热点或不可信的网络上启用。
3. 在 **Acumen 可执行文件所在目录**下建 `data/kanban_remind/`，权限 `0700`。以下两个 TOML 文件权限 `0600`，直接用编辑器填写，不要加入 Git 或经聊天配置。Termux 服务建议用 `credentials.toml`；若自行管理启动环境，也可同时设置 `ACUMEN_KANBAN_USER` 和 `ACUMEN_KANBAN_PASSWORD`，只设置一项会暂停。

`data/kanban_remind/credentials.toml`：

```toml
user = "<看板账号>"
password = "<看板密码>"
```

`data/kanban_remind/warehouse.toml`：以下是合成示例，换成本机获准的基址、工厂、仓库、三家供应商及 Wi-Fi。`base_url` 只填私网 IPv4 的 HTTP(S) 基址，不加 `/login`。

```toml
base_url = "http://192.168.10.4"
factory = "1000"
storage = "DEMO"
wifi_ssid = "warehouse-example"
wifi_bssid = "de:ad:be:ef:01:02"
wifi_interface = "wlan0"
suppliers = [
  { code = "100001", label = "供应商甲" },
  { code = "100002", label = "供应商乙" },
  { code = "100003", label = "供应商丙" },
]
# 只有从网页字段/脱敏响应确认确是需求时间时才填写；否则省略。
# demand_time_field = "已确认的字段名"
```

在同一个文件末尾加 **其中一段**。ID 从微信 Satori 会话/联系人名单核对，不用微信号别名、群名或昵称。只有在号码和接收授权都核实后才设 `confirmed = true`。

**私聊（推荐）：**

```toml
[wechat]
sender_id = "wxid_sender_example"
recipient_id = "wxid_recipient_example"
confirmed = true
```

通过 `user.get` 验证联系人，再用 `user.channel.create` 解析频道。因为 satori-wx 会对不存在的 ID 也合成一个频道，不能只用后者确认联系人。

**微信群（仅限成员均获准接收的群）：**

```toml
[wechat]
sender_id = "wxid_sender_example"
channel_id = "123456789@chatroom"
confirmed = true
```

用 `channel.get` 核对群频道，并检查发送号仍在该群。群里 @ 自己也不等于私密。目标无效、未确认、微信断开或未就绪时暂停，不会使用 QQ 或其它会话。

## 先试查，再启用

在本机终端、Acumen 安装目录里执行。下面的 `7801` 是机器人控制台示例端口，以 `acumen status` 为准；不是独立管理面板的端口。使用现有控制台口令，不把它放进 URL 或命令行参数。

```sh
console=http://127.0.0.1:7801
# 状态（不联网查询仓库）
printf 'X-Acumen-Token: %s\n' "$(<data/console/token)" |
  curl --noproxy 127.0.0.1 -sS -H @- "$console/api/kanban_remind"
# 只读试查（可在插件停用时使用；只返回匹配数量，不发消息、不建基线）
printf 'X-Acumen-Token: %s\n' "$(<data/console/token)" |
  curl --noproxy 127.0.0.1 -sS -H @- -X POST "$console/api/kanban_remind/check"
```

试查正常、授权核实后，在本机控制台启用「排序单提醒」，或修改 `config.toml` 后运行 `acumen restart`：

```toml
[kanban_remind]
enabled = true
poll_seconds = 120
lookback_hours = 24
```

第一次完整轮询只建基线。此后重启、微信重连和时间窗口重叠不重发；所有供应商分页不完整时不更新基线。常规查最近 24 小时，离线后会从上次完成处带重叠补查**仍待出库**的单；每家每轮上限 40 页，列表不一致或超限则停在原游标并在本机提示。失败退避至最多 15 分钟（配置间隔更大时按所配间隔），不往聊天发错误。回执表示知言已交给微信派发，不是对端已读或已收到。若发送中断、只收到模糊结果或崩溃，状态会记为「回执不明」，不冒险自动重发。保留 `data/kanban_remind/seen-*.json`，不要用删除去重状态来重试。状态与试查都没有聊天指令入口。

## 官方打印 PDF：待确认

没有确认只读接口前，本版不会触发打印、下载或附件上传。请先问仓库管理员确认「打印预览」或「下载」只预览/下载、不改打印状态或出库状态；若只看到「打印」或「批量打印」而无法确认副作用，不要点击。

确认后，在可信 Wi-Fi 上用网页选一张有权限查看的测试单，打开浏览器开发者工具的 **Network**，只操作一次预览/下载。请提供以下脱敏信息：

- 请求的 HTTP 方法、路径、参数名及所在位置（路径、查询串、表单或 JSON）。参数值用 `DEMO_ID` 等占位；注明哪个参数来自列表的 `id`，或如何唯一对应单据。
- 响应状态码、`Content-Type`、`Content-Disposition` 的类型和扩展名，以及响应是否以 `%PDF-` 开头。若先返回预览页，仅提供取得 PDF 的下一跳方法、路径及参数名。
- 管理员或文档确认该操作不会打印或改变状态。若网页列表可显示需求时间，可一并提供对应的字段名。

不要提供密码、Cookie、令牌、完整 HAR、实际看板号或生产 PDF。后续只接这一条已授权的唯一单据只读接口；附件单独记回执，失败只补附件，不用仓库 URL 当微信文件源，也不转外部网盘。真机发文件前需另行授权，先用合成 PDF 测试。
