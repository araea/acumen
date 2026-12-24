# 自动回复（autoreply 1.1.0）

规则在 data/plugins/autoreply/rules.json，兼容 1.x；控制台面板与群里「自动回复」指令读写同一份。四条匹配模式 exact/contains/prefix/regex，包含匹配忽略空格标点与字数上限；同规则/同用户冷却、每群每分钟上限、范围/停用群/@ 限定/私聊、忽略名单由配置与规则字段控制。

回复形态：
- 文字：占位符 {at}/{name}/{keyword}/{user_id}/{group_id}/{group}/{time}/{date}/{weekday}/{greeting}、随机选择 {甲|乙}、{face:ID} 表情、{image:URL} 图片（远程图下载缓存后发送）；规则 forward=true 时按单独一行 --- 分段。
- 合并转发：规则 forward=true 的长文字，或 replies 里的 `{"forward":[{"name":"...","user_id":"...","text":"..."}]}`，发成一张 `<message forward="true">` 卡片（内部节点含 <author>、转义文本、at、face 与 http 图片）；宿主/适配器拒绝时回退逐条发送，不丢内容。
- 电商气泡：replies 里的 `{"bubble":{"title","desc","price","shop","image","link"}}`，由宿主 CDP 渲染 520px 石墨 M3E 商品卡 JPEG（亮暗跟随北京时间，2× 图），以图片发送；截图或发送失败回退文字版（标题/价格/描述/链接）。占位符同样在气泡字段里展开。校验要求标题非空、标题≤80/描述≤400/价格≤40/店铺≤40 字，链接仅 http(s)。

测试：tests/v3_plugins.py 的 autoreply 用例覆盖规则匹配/面板/冷却与新增合并转发卡片、电商气泡图片发送。
