# GLES 排序单台账

在本机 Acumen 控制台打开 **插件 → GLES 仓库**。不另启动 Web/PWA，不提供局域网访问；台账 API 仅允许本机回环且要求控制台口令。局域网管理面板不会转发这些操作。旧 Python 代码和管理命令仅为历史库兼容、合成验证及备份/恢复保留；GLES 不依赖 Python 服务。

## 查看与维护

- **今日**：显示最后成功同步、按创建日期计的出单及待确认、按确认日期计的实际排序。分类依次为门下装饰板、后轮眉前段、后轮眉后段、前轮眉前段、雾灯和待归类；点击分类筛单。数量分单位，缺数量或单位不计为零。一单可跨类，分类内及总单数各自去重。交班卡按上海自然日、供应商、分类给每张纸本单编号：零点重置，物产与乔路铭的四个部位组按方向数成序（门下 4 张，三段轮眉各 2 张），雾灯与待归类一单一序；一序里每张单据号、看板号并列，本班窗口外的同日张数标「班外」。
- **历史**：日、周、月或自定义日期；可查单据号、看板号、物料编码，按分类、供应商、状态和统计口径筛选。查看详情后返回会保留筛选。服务器没有独立单据号、需求时间或明细的已核实字段时，页面显示「未提供」。
- **确认与撤销**：在单据详情记入实际排序确认或撤销。本机控制台身份、确认时间和前后状态记入审计；不修改仓库状态。若同时使用旧台账工具，过期的确认/撤销操作会拒绝覆盖新的状态。
- **补录明细与归类**：按纸本的稳定行号补录；同一单/行号更正人工记录，不覆盖采集明细。按物料编码、已核实且全等的别名或单行明确指定分类；不做关键词猜测。未知继续待归类。仓库同步与人工记录在同一私有数据库中独立提交。
- 离线、分页失败和读取到的空结果均不代表仓库无出单；台账仍可在本机查历史。只读源站列表有明确的「出库成功」证据才可更新出库状态；单据消失、非零状态码、未核实的 `actualDeliveryDate` 都不是证据。

## 文件与备份

旧数据库固定在 `data/kanban_remind/register/ledger.sqlite3`，目录 `0700`、文件 `0600`。旧 v1 的单据、确认、明细、映射和审计保持原样，班报发送状态在同一数据库按需添加独立表，不覆盖历史表。配置页的初始化可反复运行，不会清空旧库。

备份使用 SQLite Backup API（含已提交 WAL）；不要直接复制在写的主库。示例从源码目录运行：

```sh
umask 077
mkdir -m 700 -p "$HOME/sorting-ledger-backups"
python ledger/manage.py backup "$HOME/sorting-ledger-backups/ledger-$(date +%Y%m%d-%H%M%S).sqlite3"
python ledger/manage.py --db "$HOME/sorting-ledger-backups/restored.sqlite3" restore /private/backup.sqlite3
```

恢复命令只写不存在的路径。核对副本后，先停 Acumen，再移走旧库及同名 `-wal`/`-shm` 侧文件并安装验证过的副本。保留 `seen-*.json` 和班报授权文件；不要为重发而删除去重状态。若恢复的是较早副本，先用试运行模式核对数据，旧备份不是最新的发送记录。

## 设计与验收

采用 [Material 3 Expressive](https://m3.material.io/blog/building-with-m3-expressive) 的色彩角色、形状、字阶和[连接按钮组](https://m3.material.io/components/button-groups)，复用 Acumen 的明暗令牌，不假定 Web 有同名框架版本。按 [Apple HIG](https://developer.apple.com/design/human-interface-guidelines/undo-and-redo) 设计保留筛选、在线反馈和可撤销确认。按 [WCAG 2.2 AA](https://www.w3.org/WAI/WCAG22/quickref/) 设计标签、键盘焦点、触控目标、状态文本、窄屏换行和减少动效；浏览器合成测试并非完整的 WCAG 合规认证。详见 [GLES 部署与验收](gles.md)。
