# OAI 房间、收件箱与工作区文件工具

更新：2026-12-24（宿主 3.5.0 / oai 1.1.0）。实现：crates/plugins/oai、crates/host/src/console.rs、res/console-v2/app.js。

## 控制台页面

「AI 房间与供应商」分三区：

- 供应商：默认模型、供应商卡片、拉取模型与 Ping（密钥只显示是否设置）。
- 房间：房间摘要（模型、思考、工具档位、公共/私聊条数与最近时间）；新建/编辑（房间名 1-7 字、描述≤160、模型留空跟随默认、思考 off..max、工具 off/web/full、系统提示词≤20000）；查看公共历史与每个私聊用户历史（最近 200 条，超过提示总数）；清空公共/单个私聊/全部历史；删除房间（需确认文本「删除房间」）。
- 收件箱：列出 data/oai/inbox 文件（名称/大小/时间），清理需确认文本「清理收件箱」。

面板动作由宿主按 manifest panels.actions 校验：空 label 的动作仅供业务页调用，危险动作确认文本由宿主返回 409 强制校验；所有动作写审计（panel:oai_console:<action>）。

## 面板 API 动作（POST /api/plugins/oai/panel/oai_console/action/<id>）

- room_detail params `{name, scope: public|private, user_id}` → `{ok, room(含 system_prompt), scope, user_id, messages, total, truncated}`。
- room_save params `{original_name?, name, description, model, thinking, tools, system_prompt}` → `{ok, created, room}`；名称不合法 400、重名 409、编辑时原房间不存在 404。
- room_clear params `{name, scope: public|private|all, user_id?}` 需确认「清空历史」→ `{ok, removed, scope}`。
- room_delete params `{name}` 需确认「删除房间」→ `{ok, deleted}`。
- inbox_clear params `{}` 需确认「清理收件箱」→ `{ok, removed}`。

## 文件工具沙箱

仅当房间工具档位为 full 且发送者 user_id 在 `[plugins.oai].admins` 中时，聊天任务给模型附加 list_dir / read_file / write_file 三个函数工具；admins 为空（当前生产默认）不提供。

- 工作区固定 `<实例>/data/plugins/oai/workspace/`，参数只能是工作区相对路径；拒绝绝对路径、任何 `..`/非普通组件、已有符号链接，并对已存在父目录做 canonical 包含校验。
- read_file 限 2 MB、拒绝含 NUL 的二进制、offset/limit 按行（最多 400 行），输出截断到 24000 字；write_file 内容≤256 KB、自动建目录、写后权限 0600；list_dir 隐藏点文件与链接、最多 200 项。
- 文件内容是用户/模型数据；工具输出统一回模型继续推理。终端执行（shell）未提供，避免同用户权限下无法真正隔离；见 docs/v3/PROGRESS.md 缺口。

## 验收

- tests/v3_console.py：gallery API 11 项、OAI 房间/收件箱 API 18 项、ui_oai_e2e 6 项（分区、新建、历史、收件箱、删除）。
- tests/v3_tools.py：local_write_end_to_end / local_read_end_to_end / local_path_escape_rejected / local_tools_admin_only。
