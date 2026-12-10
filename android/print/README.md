# 知微打印（Zhimei Print）

配套 [GLES 纸单自动打印](../docs/print.md) 的轻量 Android App。它只做三件事：

1. 打开时扫描 `Download/知微纸单/YYYY-MM/*.pdf`；
2. 用 root 只读 `com.huawei.smarthome` 的 `cv81.db`，按 `NAME + TIME` 核对是不是真的出纸；
3. 把选中的纸单一层一层交给华为智慧生活的 `PrinterLauncherActivity`，返回后核对、再自动弹下一份。

没有 Service、没有 FileObserver、没有网络权限；关掉 App 就不再做事。打印协议、云连接和预览都由华为 App 完成。

## 安装

发布包里的 `zhimei-print-<版本>.apk` 可直接安装。需要：

- Android 8.0+（`minSdk 26`）；
- 华为智慧生活 17+（包含 `com.huawei.smarthome.activity.PrinterLauncherActivity`）；
- 「所有文件访问」权限：首次打开会尝试用 root 自动授予，失败时按页面提示到系统设置打开；
- root（KernelSU / Magisk / BakuSU 等）：首次扫描 `cv81.db` 时在 root 管理器里允许「知微打印」；
  没有 root 仍可打印，但出纸状态只能手动标记。

root 只在读打印记录、自动授权文件访问时调用；数据库复制到 App 私有缓存后由系统 SQLite 只读打开，
不直接锁华为正在写的库。

## 使用

- 未打印列表按出单时间从早到晚排；勾选或「全选未打印」，点「打印」。
- 每次只打开一份华为打印预览；用户点「开始打印」返回后，App 轮询 `cv81.db`，确认同名记录
  不早于文件 mtime 才写已打印，并自动拉起下一份。
- 核对不上时停住并保持未打印，可「重新核对 / 标记已打印并继续 / 继续下一份（保持未打印）」。
- 选中多份后点「标记已打印」可以批量手动改状态（只改状态、不出纸）；单份也可以在行尾
  「⋯」里改已打印/未打印。
- 同一单重新渲染后 mtime 变化，旧状态自动失效，回到未打印。

## 设计约束

- **M3 Expressive**：大标题、tonal surface、28dp 大圆角、填充/tonal 按钮、分段控件、底部操作区；
  固定纸墨色板，避免动态取色导致对比度漂移。
- **Apple HIG**：单一主操作、48dp 以上触控区、明确的不可逆动作文案、可预测的返回；
  隐藏手势之外另有行尾「⋯」入口。
- **WCAG 2.2 AA**：正文对比度 ≥ 4.5:1、大字/图形 ≥ 3:1；状态同时有文字和图标；所有图标按钮
  有 contentDescription；列表行有完整朗读文本；系统字体缩放与「移除动画」都尊重。

## 构建

免 Gradle，使用 Android SDK build-tools：

```sh
cd android/print
./build.sh             # build/ZhimeiPrint.apk
./build.sh --install   # root 安装、授予所有文件访问并打开
```

签名密钥默认在 `~/.local/share/zhimei-print/signing.p12`，密码在同目录 `signing-password`；
发布时用同一把钥匙，升级不会签名冲突。可用 `ZHIMEI_PRINT_KEYSTORE` /
`ZHIMEI_PRINT_KEY_PASSWORD_FILE` 覆盖。

## 共享状态

App 在纸单根目录写 `.zhimei-print-state.json`（不是 PDF 副本），知微只读它来决定哪些旧文件
可以清理：

```json
{
  "version": 1,
  "files": {
    "出库单-RLN261210654443-20261210.pdf": {
      "order": "RLN261210654443",
      "kind": "出库单",
      "mtime": 1796878155000,
      "size": 35775,
      "printed_at": 1796878300000,
      "source": "cv81",
      "manual_unprinted": false,
      "pinned_until": 0
    }
  }
}
```

- `printed_at > 0` 且 `mtime/size` 与磁盘一致，知微才会在超过 `pdf_keep_days` 后删；
- `manual_unprinted=true` 或没有记录时永远保留；
- 打印预览期间写 `pinned_until`，知微清理先放过这一份；
- 文件 mtime 变了，旧状态自动失效。
