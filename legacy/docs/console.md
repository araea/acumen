# 知微控制台 1.135.0 验证记录

基准为同一台 Termux 手机的 1.134.0。使用 Chromium 390 × 850 视口、默认字号、减少动态效果，打开已登录的本机页面，阻断写请求。数据量、机身温度与系统负载都会影响结果。

## 寻找一项设置

对 33 个插件逐页记录配置项和指令按钮数量。每次从页顶打开，记录第一行 `.setting` 的 `getBoundingClientRect().top`，单位为 CSS 像素。首项距离反映页面组织，不能换算成阅读速度。

| 插件 | 1.134.0 | 1.135.0 |
| --- | ---: | ---: |
| 群聊搭话 | 4290 | 764 |
| 智能对话 | 2545 | 1081 |
| 入群欢迎 | 2364 | 1420 |

长页面有「配置」「指令」直达入口。目录在打开时读取现有分组，选中被筛选隐藏的分组会解除筛选并将焦点交给标题。通用表单的「只看已改」使用原有字段标记，不推断凭据或映射表中的覆盖值。完整差异仍由后端提供。

## 本机开销

| 指标 | 1.134.0 | 1.135.0 |
| --- | ---: | ---: |
| 内嵌控制台文件总字节数 | 1,304,110 | 1,268,301 |
| 安装后的可执行文件（字节） | 73,227,016 | 71,156,464 |
| 签名安装包（字节） | 27,267,255 | 26,983,585 |
| app.js 缓存确认耗时中位数 | 850 µs | 126 µs |
| app.css 缓存确认耗时中位数 | 431 µs | 128 µs |

原来响应前会遍历文件计算内容指纹，热请求也要重读 JS 和 CSS 的 956,993 字节。现在每个进程只在第一次读取对应文件时算一次。CSS 在编译时拼接，去掉了进程内常驻的拼接副本。控制台资源总量包含安装图标，与浏览器首次打开的传输量不同。手机从列表进入详情时可复用已取到的分类，不重复请求约 27 KB 的列表，具体插件的状态和配置仍实时读取。

本次发布用 LLVM 重排 ELF 字符串表。用 llvm-nm -a 比对构建和打包后的符号清单，用 llvm-readelf -lW 比对程序头，结果相同。

在控制台运行时复测以下回环 HTTP 请求。只测缓存确认，包含本机网络栈与调度，不包含脚本解析或绘制。

```python
from http.client import HTTPConnection
from statistics import median
from time import perf_counter_ns

for path in ['/app.js', '/app.css']:
    client = HTTPConnection('127.0.0.1', 7801)
    client.request('GET', path)
    response = client.getresponse()
    response.read()
    headers = {'If-None-Match': response.headers['etag']}
    times = []
    for _ in range(110):
        start = perf_counter_ns()
        client.request('GET', path, headers=headers)
        response = client.getresponse()
        assert response.status == 304
        response.read()
        times.append((perf_counter_ns() - start) / 1000)
    print(path, median(times[10:]), 'µs')
    client.close()
```

## 交互检查

依据 [Material 3 Expressive 设计研究](https://design.google/library/expressive-material-design-google-research)、[Apple HIG 排版指南](https://developer.apple.com/design/human-interface-guidelines/typography) 与 [WCAG 2.2](https://www.w3.org/TR/WCAG22/) 检查分组识别、放大字号、焦点遮挡、文字与控件对比度、可访问名称和目标尺寸。在 320、390 像素浅色和 1400 像素深色视口复用了 `scripts/audit-contrast.py` 的浏览器探针。33 个插件与 8 个控制台页面在这些状态下均未报告问题。升级前后按插件逐一比对字段说明与排序，结果相同。自动探针不能覆盖所有动态状态，也不能替代在真实辅助技术和不同平台上的人工验收。
