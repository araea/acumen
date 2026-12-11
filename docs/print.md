# 纸单自动打印 · 方案与实现

## 结论

把「微信收到纸单」和「纸真的从打印机出来」拆成两段可核对的事实：

1. **知微侧只负责把站点渲染的 PDF 原子地落成唯一一份文件**，并继续用这份文件发微信；
2. **手机侧只负责目录、状态与调度**，用华为智慧生活的打印预览作为唯一打印入口，用
   `cv81.db` 的打印记录作为唯一出纸凭据；核对不上就不算已打印。

这样既不改打印协议，也不要求手机连 WiFi。纸单走华为云远程打印，手机只做「把
`content://` 交给预览」这一件事。

## 现状与证据

- 站点 `api/inbox` 的事件已经带 `pdfs[]`（`id`、`name`、`outbound`）、`created`、
  `kind`、`outbound` 与 `digest`。真实事件例：
  `created=1796793035`（2026-12-09 13:10:35 +08），
  `outbound=PDO1261209009192`，PDF 约 35 KB。
- 现在 PDF 只存在内存里：取回、上传微信、丢进 `pdf_done`，手机下载目录里没有文件，
  打印 App 无从扫描，也无法在重启后复用。
- `cv81.db` 在
  `/data/data/com.huawei.smarthome/databases/cv81.db`，表
  `PRINT_RECORD_FILE_ENTITY(_id, NAME, TIME, PATHS, TYPE, OPEN_ID)`，`TIME` 是毫秒；
  实测一条 `x1test.pdf / 1796874973017`。这张表就是「是否出纸」的硬凭据。
- 华为打印预览 `com.huawei.smarthome.activity.PrinterLauncherActivity` 接受
  `ACTION_VIEW + content:// + application/pdf`，`file://` 会被忽略；预览内点
  「开始打印」后走云打印，无需 WiFi。
- 现有投递账本 `data/gles/wechat.json` 已有 `want`（文本已推、等纸单）、`pdfs`
  （待发队列）、`pdf_done`（已发去重）；本次只扩展它，不另起一套投递状态。

## 文件布局与命名

根目录：

```
/storage/emulated/0/Download/知微纸单/
  .zhimei-print-state.json          # App 与知微共用的打印状态（不是 PDF 副本）
  .zhimei-paper-index.json          # 知微写的只读认单索引（App 只读）
  2026-12/
    美辰-雾灯-第12序-看板RLN261210662376-出库单PDO1261210009573.pdf
    物产-看板件配送单-6608181454BD7-RLN261208607188.pdf
```

- **文件名沿用站点给的 `pdfs[].name`**：供应商、部位、第几序、看板与出库单都在名字里，
  和网页导出、微信附件、华为打印记录是同一个身份。现场按看板找单不会丢，单多时也能
  一眼分清是谁的、第几序、哪张出库单。老站点没有 `name` 时用事件结构化字段按同一套
  规则在本地拼出来，不退化成只有看板号。
- 月份目录取事件 `created` 的北京时间 `YYYY-MM`；同一单重推时 `created` 不变，文件名
  不变，原子覆盖同一个文件。只有同一事件里多份纸单撞名时才加 `-2`、`-3`。
- 文件名只保留安全字符：路径分隔符、空白、引号、控制字符换成 `-`；按 UTF-8 字节留
  余量（单个名字 255 B），超长时保头保尾，不切坏中文。
- 先写同目录 `.tmp-*`，`fsync` 后 `rename` 覆盖；读的一方永远看不到半截 PDF。
  文件权限走共享可读（下载目录由 FUSE 映射），微信上传直接读这一份，不另存缓存。
- 看板件配送单是 100×70 mm 横版标签，会保持**原尺寸**放到 A4 不干胶贴纸的左上格
  （2×4 模板，标签 283.46×198.43 pt，左上格原点 `13.64, 618.24`），不放大、不居中；
  条码和文字仍是矢量。排序单本来已是 A4，不动。

## 去重与状态

在 `wechat.json` 的每条订阅里扩展：

- `files`：文件名 → `{path, created, mtime_ms, size, digest, sent_at}`，成功发出后保留；
- `pdfs` 的待发项补 `path / name / digest / mtime / size`；
- `pdf_done` 保持原格式，继续挡住已发过的 `pdf.id`。

规则：

- 同一 `digest`、同一文件且已发：不重写、不重发、不重通知；
- 同一 `pdf.id` 的 `digest` 变了：覆盖同一路径，再发一次新版（内容真的变了）；
- 文件已存在且完整、账本里没有更新版本：直接复用它发微信，重启/微信拒收都不重新渲染；
- 多个订阅订阅同一张单：第一个订阅落盘，后面的订阅只读同一份文件，不重复写盘；
- 文本推送仍然是通知的唯一触发点；纸单落盘与重试不会额外响手机通知。

## 清理

配置新增 `pdf_keep_days`（默认 14 天，0 = 不自动删）。知微每 6 小时最多扫一次：

- 只看 `知微纸单/YYYY-MM/*.pdf`；按文件 `mtime` 超过保留天数；
- 只有 `.zhimei-print-state.json` 里同一文件、同一 `mtime` 与 `size` 的记录
  `printed_at > 0` 才删；没有状态、状态对不上、未打印、被 App 临时 pin 住的一律保留；
- 刚打印不到一小时的也先留着，避免和打印预览抢文件；
- 删完顺手移除空的月份目录；临时文件超过一天也清掉。

`printed_at` 只能由 App 写：要么来自 `cv81.db` 的 `NAME + TIME` 核对，要么是用户手动标记。
知微自己从不猜测「发到微信就算打印」。

## 手机 App

轻量、无第三方依赖、无后台服务、无 FileObserver、无网络权限。源码与发布包独立在
[araea/zhimei-print](https://github.com/araea/zhimei-print)。打开时扫描，回到前台再扫描；
打印状态只落在共享状态文件里。

**扫描**：递归一层 `知微纸单/YYYY-MM`，取 `.pdf` 的 `name / mtime / size`，并读根目录
`.zhimei-paper-index.json` 补供应商、部位、第几序、出单时间与摘要；索引缺失或损坏时从
文件名解析回退。状态键是 `文件名 + mtime + size`；同一单重新渲染后 mtime 变了，旧状态
自然失效，回到未打印。

**认单**：未打印按真实出单时间从早到晚排，行里写「第 12 序 · 美辰 · 雾灯」、看板、一句话
摘要与出库单；勾选后左侧圆圈显示 1、2、3 的打印序号，底栏写出第 1 份是谁，点开就是完整
打印顺序。「全部打印」也先展开顺序核对再开始。详情用系统 `PdfRenderer` 画第一页预览、
标出总页数，看板与出库单点按复制；新增方向、文件大小、落盘位置与索引诊断。

**判定**：先看共享状态里同一 `mtime + size` 的 `printed_at`；没有就用 root 读取
`cv81.db`，按 `NAME`（或 `PATHS` 结尾）匹配文件名，且 `TIME >= 文件 mtime - 5s`。
对不上保持未打印。用户可手动标记已打印/未打印；手动状态优先，直到文件再次变化。
读取数据库失败时只报错，不猜测。

**手动标记**：未打印列表支持多选，底部「标记已打印」一次把所选标为已打印；只改
状态，不出纸。单份也可以在行尾「⋯」里标记已打印/未打印。状态会写进共享状态文件，
知微清理时才会把它算作「已打印」。

**合并打印（默认）**：多选后按出单顺序把每份纸单的每一页搬进一份新 PDF，保留原始
`MediaBox/CropBox/Rotate`、Resources、Contents、透明组与字体；文字和条码仍是矢量，
不栅格化。华为预览只打开一次，点一次「开始打印」整批出纸：

```
ACTION_VIEW
  component = com.huawei.smarthome/com.huawei.smarthome.activity.PrinterLauncherActivity
  data      = content://com.zhimei.print.paper/merged/<合并任务名>.pdf
  type      = application/pdf
  flags     = FLAG_GRANT_READ_URI_PERMISSION
```

合并 PDF 只存在 App 私有目录（`files/merged/` + `files/merge-jobs.json`），不往纸单目录
写副本。合并任务用唯一文件名交给华为；`cv81.db` 出现同名记录后，一次把任务里的所有原始
纸单写为 `printed_at`，再删合并缓存。App 被杀掉/重启后，待核对任务会以横幅出现，可以
重新核对、整批手动标记或放弃；任务最多留 48 小时，孤儿缓存 1 小时后清理。

**逐份模式**：打印顺序弹层关掉「合并为一份 PDF」后，仍从最早一单开始逐个发：

```
ACTION_VIEW
  component = com.huawei.smarthome/com.huawei.smarthome.activity.PrinterLauncherActivity
  data      = content://com.zhimei.print.paper/paper/<月>/<文件名>
  type      = application/pdf
  flags     = FLAG_GRANT_READ_URI_PERMISSION
```

App 自带只读 `ContentProvider`（不依赖 AndroidX），只暴露 `知微纸单` 下的 PDF 与 App
私有合并缓存；Huawei 拿到临时读权限，全程不需要它直接读 Download。两条路都只给 content，
不给 file。

**调度**：合并模式只拉起一个华为预览；逐份模式一次只打开一份。App 在 `onResume` 看到
打印会话已返回，就轮询 `cv81.db`：

- 合并任务：找到同名记录、时间不早于任务创建时间，整批写 `printed_at`，结束任务；
- 逐份：找到同文件名、时间不早于文件 mtime 的记录，写 `printed_at`，自动拉起下一份；
- 找不到：停住，保持未打印。合并给「重新核对 / 整批手动标记 / 结束（保持未打印）」；
  逐份给「重新核对 / 手动标记并继续 / 继续下一份（保持未打印）」；
- 用户取消预览或 root 读取失败：同样不猜，停住并说明原因。

没有后台常驻；关闭 App 后不再轮询。下次打开时扫描目录 + 数据库，自动补上已出纸状态。

## 设计系统（M3E / HIG / WCAG 2.2 AA）

- **Material 3 Expressive**：大标题、 tonal surface 分层、28dp 大圆角、填充/ tonal
  按钮、分段控件、底部操作区、状态徽章；颜色用固定的纸墨色板，避免动态取色带来的
  对比度漂移。
- **Apple HIG**：单一主操作、清晰层级、48dp 以上触控区、可预测的返回（先关 sheet
  再退出）、破坏性/不可逆动作（打印队列、手动改状态）给出明确文案；设置与诊断放在
  sheet 里，不打断主流程。
- **WCAG 2.2 AA**：正文对比度 ≥ 4.5:1、大字/图形 ≥ 3:1；状态不只靠颜色（都有文字
  与图标）；所有图标按钮有 contentDescription；列表行有完整朗读文本；焦点高亮；
  字号用 sp、行高随系统字体缩放；尊重「移除动画」；无时间限制操作。

## 验证

1. `cargo test`：路径/命名、同指纹不重排、digest 变化重排、清理只删已打印。
2. 在 `zhimei-print` 仓库构建 APK，装到本机；`appops set com.zhimei.print MANAGE_EXTERNAL_STORAGE allow`。
3. 在 `知微纸单` 放两份测试 PDF（不同 mtime），打开 App：未打印/已打印分组正确，
   多选、全选、手动标记、状态文件写入正确。
4. 多选点「合并打印」，确认 Huawei 预览能打开 `content://.../merged/...` PDF，
   页数/范围与合并任务一致；点「开始打印」，返回 App 后 `cv81.db` 出现合并任务名，
   App 一次把整批标为已打印并清掉合并缓存。
5. 关掉「合并为一份 PDF」再打印，确认逐份预览、同名记录核对与自动下一份仍正常。
6. 合并后杀掉 App 再打开，确认「上次合并打印」横幅能补核对；放弃后原始纸单未打印。
5. 把一份文件改内容（mtime 更新），确认自动回到未打印；把已打印旧文件放超过保留
   天数，确认知微只删有 `printed_at` 的那一份。
6. WiFi 关闭下重复第 4 步，确认仍能云打印。

## 边界与取舍

- 默认放 Download：其他有存储权限的 App 可见客户信息。这是需求指定的默认；若以后
  要在意隐私，把 `知微纸单` 整体改到 App 私有目录、由同一个 provider 暴露即可，状态
  文件与命名不变。当前选择 Download，换取「文件管理器可见、可手工补救」。
- 不实现打印协议、不逆向华为云接口；只调度系统已有的预览 Activity。
- 不保证华为在极端情况下一定写 `cv81.db`；核对不上时宁可停在未打印，让用户手动处理，
  不把「发过预览」当成「已出纸」。
