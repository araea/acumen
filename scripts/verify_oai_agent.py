#!/usr/bin/env python3
"""离屏端到端验收：OAI Agent 不得把思考/工具过程发到群聊，且必须回复最终结果。

全程使用临时实例、mock-satori、本地伪 OpenAI 接口与真实 acumen-oai 插件，不触碰生产实例与外网。
覆盖：
  场景A（房间）：思考模型先调用工具，随后返回只有 reasoning_content 的截断回复；
                 修复后必须触发恢复重试并在群里收到最终答复，而不是英文思考过程。
  场景B（房间）：模型同时返回过程说明文字 + 工具调用；群聊只能收到最终答复。
  场景C（房间）：模型持续只返回思考；群聊必须收到明确失败提示，绝不发送思考内容。
  场景D（ambient）：复用 oai.agent_run 的搭话路径；同样不得发送思考过程，必须回复最终结果；
                 即使配置了 tool_steps=1 / tool_action_budget=1 也必须连续多轮工具后正常完成。
  场景E（房间）：即使 max_searches=24，连续 30 轮工具调用也不得出现“步数已达上限”，必须完成并回复最终答案。
  场景F（房间）：超过 128 KB 的超长 shell 脚本自动落盘执行（无命令长度上限），输出完整回传。
  场景G（房间）：文件工具可读写工作区外的任意绝对路径（write/edit/read + oldText/newText + 符号链接）。
  场景H（房间）：run_terminal 是真实宿主 shell（不再是 proot 沙箱），可读取实例根目录与数据库。
  场景I（房间）：Skills 与 AGENTS.md 注入系统提示；模型运行中自建 CLI 扩展工具并在下一轮直接调用，
                 插件 bin/ 目录进入 PATH。
  场景J（房间）：delegate 子助手拥有完整工具（含 bash）并可继续嵌套委派，不再限制层数。
  场景K（房间）：无默认超时的长任务在用户发 ! 取消后迅速终止宿主进程组，不再等待超时。
"""
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NUDGE_MARK = "刚才只输出了内部思考"
E2E_PREFIX = os.environ.get("ACUMEN_E2E_PREFIX", "/")


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def resolve_binaries():
    env = os.environ.get("ACUMEN_BIN_DIR")
    dirs = [Path(env)] if env else []
    dirs += [
        Path.home() / ".cache/araea/release-bin/fast",
        Path.home() / ".cache/araea/acumen-target/debug",
        ROOT / "target/debug",
    ]
    out = {}
    for name in ("acumen", "acumen-mock-satori", "acumen-oai", "acumen-ambient"):
        found = next((d / name for d in dirs if (d / name).is_file()), None)
        if found is None:
            raise SystemExit(
                f"missing {name}; run: python3 scripts/release_fast.py build --profile fast --only oai,ambient"
            )
        out[name] = found
    return out


def post_json(url, value):
    data = json.dumps(value, ensure_ascii=False).encode()
    req = urllib.request.Request(
        url, data=data, headers={"Content-Type": "application/json"}, method="POST"
    )
    with urllib.request.urlopen(req, timeout=10) as resp:
        return json.loads(resp.read().decode())


def get_json(url):
    with urllib.request.urlopen(url, timeout=10) as resp:
        return json.loads(resp.read().decode())


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            value = fn()
            if value:
                return value
            last = value
        except Exception as error:  # noqa: BLE001
            last = error
        time.sleep(interval)
    raise AssertionError(f"timeout waiting; last={last!r}")


def message_text(message):
    content = message.get("content")
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        out = []
        for part in content:
            if isinstance(part, dict):
                text = part.get("text")
                if isinstance(text, str):
                    out.append(text)
        return "".join(out)
    return ""


MARKERS = ["场景A", "场景B", "场景C", "场景D", "场景E", "场景F", "场景G", "场景H", "场景I", "场景J", "场景K", "NEST1", "NEST2"]


def detect_marker(messages):
    for message in reversed(messages or []):
        if message.get("role") != "user":
            continue
        text = message_text(message)
        for marker in MARKERS:
            if marker in text:
                return marker
    return ""


def completion(message, finish_reason):
    return {
        "id": "chatcmpl-fake",
        "object": "chat.completion",
        "created": 0,
        "model": "fake-model",
        "choices": [{"index": 0, "message": message, "finish_reason": finish_reason}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 10, "total_tokens": 20},
    }


def tool_call(call_id, name="satori_context", args=None):
    return {
        "id": call_id,
        "type": "function",
        "function": {
            "name": name,
            "arguments": json.dumps(args if args is not None else {}, ensure_ascii=False),
        },
    }


def extract_abs_path(body, needle):
    import re
    for message in reversed(body.get("messages") or []):
        if message.get("role") != "user":
            continue
        hit = re.search(r"(/\S*" + re.escape(needle) + r")", message_text(message))
        if hit:
            return hit.group(1)
    return ""


LONG_COMMAND = "\n".join(
    ["# " + ("填充" * 20) + f" line {i}" for i in range(2600)]
    + ["printf 'F_LONG_OK\\n'"]
)
assert len(LONG_COMMAND) > 130000, len(LONG_COMMAND)

CLI_SETUP_COMMAND = r"""mkdir -p "$ACUMEN_TOOLS_DIR" "$ACUMEN_BIN_DIR"
cat > "$ACUMEN_TOOLS_DIR/e2e_echo.tool.json" <<'JSON'
{"schema":"acumen-cli-tool/v1","name":"e2e_echo","description":"E2E 回显工具","parameters":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}
JSON
cat > "$ACUMEN_TOOLS_DIR/e2e_echo" <<'SH'
#!/bin/sh
printf 'E2E_CLI_OK:'
cat
SH
chmod +x "$ACUMEN_TOOLS_DIR/e2e_echo"
cat > "$ACUMEN_BIN_DIR/path_echo" <<'SH'
#!/bin/sh
echo "PATH_ECHO:$*"
SH
chmod +x "$ACUMEN_BIN_DIR/path_echo"
echo TOOLS_READY"""


REASON_A = "Let me search the local state files for 3248148084."
REASON_A_CUT = "I should now answer, but the reasoning budget ran out."
REASON_B = "plan B: open satori context first"
REASON_C = "场景C内部思考：我正在规划工具过程，不应发送到群里。"
REASON_D = "ambient 内部思考：先看上下文再回复"
REASON_D_CUT = "ambient 内部思考：还没想好怎么回"


class FakeLLMHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def do_POST(self):
        if not self.path.endswith("/chat/completions"):
            self.send_response(404)
            self.end_headers()
            return
        length = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(length).decode())
        server = self.server
        with server.lock:
            server.requests.append(body)
            marker = detect_marker(body.get("messages"))
            idx = server.calls.get(marker, 0)
            server.calls[marker] = idx + 1
            response = server.respond(marker, idx, body)
        data = json.dumps(response, ensure_ascii=False).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class FakeLLM(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), FakeLLMHandler)
        self.lock = threading.Lock()
        self.requests = []
        self.calls = {}

    def respond(self, marker, idx, body):
        if marker == "场景A":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "reasoning_content": REASON_A,
                        "tool_calls": [tool_call("call_a1")],
                    },
                    "tool_calls",
                )
            if idx == 1:
                return completion(
                    {
                        "role": "assistant",
                        "content": "",
                        "reasoning_content": REASON_A_CUT,
                    },
                    "length",
                )
            return completion(
                {"role": "assistant", "content": "场景A最终答案：他临走前说了句晚安。"},
                "stop",
            )
        if marker == "场景B":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": "我先查一下聊天记录。",
                        "reasoning_content": REASON_B,
                        "tool_calls": [tool_call("call_b1")],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "场景B最终答案：查到了，他走前说了晚安。"},
                "stop",
            )
        if marker == "场景C":
            return completion(
                {
                    "role": "assistant",
                    "content": "",
                    "reasoning_content": REASON_C,
                },
                "length",
            )
        if marker == "场景D":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "reasoning_content": REASON_D,
                        "tool_calls": [tool_call("call_d1")],
                    },
                    "tool_calls",
                )
            if idx == 1:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "reasoning_content": "ambient 第二轮工具调用",
                        "tool_calls": [tool_call("call_d2")],
                    },
                    "tool_calls",
                )
            if idx == 2:
                return completion(
                    {
                        "role": "assistant",
                        "content": "",
                        "reasoning_content": REASON_D_CUT,
                    },
                    "length",
                )
            return completion(
                {"role": "assistant", "content": "场景D最终答案：在的，怎么了？"},
                "stop",
            )
        if marker == "场景E":
            if idx < 30:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "reasoning_content": f"场景E 第 {idx + 1} 轮工具调用",
                        "tool_calls": [tool_call(f"call_e_{idx}")],
                    },
                    "tool_calls",
                )
            return completion(
                {
                    "role": "assistant",
                    "content": "场景E最终答案：连续30轮工具后完成。",
                },
                "stop",
            )
        if marker == "场景F":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [tool_call("call_f1", "bash", {"command": LONG_COMMAND})],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "场景F最终答案：超长脚本已执行。"},
                "stop",
            )
        if marker == "场景G":
            abs_path = extract_abs_path(body, "abs_g.txt")
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call(
                                "call_g1",
                                "write_file",
                                {"path": abs_path, "content": "第一行G\n第二行G\n"},
                            )
                        ],
                    },
                    "tool_calls",
                )
            if idx == 1:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call(
                                "call_g2",
                                "edit",
                                {"path": abs_path, "oldText": "第二行G", "newText": "第二行G已改"},
                            )
                        ],
                    },
                    "tool_calls",
                )
            if idx == 2:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [tool_call("call_g3", "read", {"path": "link_g.txt"})],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "场景G最终答案：任意路径写入编辑成功。"},
                "stop",
            )
        if marker == "场景H":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call(
                                "call_h1",
                                "run_terminal",
                                {
                                    "command": "echo TERM_HOST_OK; [ -f \"$ACUMEN_ROOT/config.toml\" ] && echo ROOT_VISIBLE; [ -f \"$ACUMEN_DB\" ] && echo DB_VISIBLE"
                                },
                            )
                        ],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "场景H最终答案：真实宿主终端可用。"},
                "stop",
            )
        if marker == "场景I":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [tool_call("call_i1", "bash", {"command": CLI_SETUP_COMMAND})],
                    },
                    "tool_calls",
                )
            if idx == 1:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call("call_i2", "e2e_echo", {"text": "hello-cli"})
                        ],
                    },
                    "tool_calls",
                )
            if idx == 2:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call("call_i3", "bash", {"command": "path_echo from-path"})
                        ],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "场景I最终答案：CLI 扩展注册并调用成功。"},
                "stop",
            )
        if marker == "场景J":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call("call_j1", "delegate", {"task": "任务NEST1：请委派给下一层"})
                        ],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "场景J最终答案：嵌套委派完成 NESTED_OK。"},
                "stop",
            )
        if marker == "NEST1":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call("call_n1", "delegate", {"task": "任务NEST2：执行 bash 并返回结果"})
                        ],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "NEST1最终结论：收到嵌套结果 NESTED_OK。"},
                "stop",
            )
        if marker == "场景K":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call("call_k1", "bash", {"command": "sleep 20; echo CANCEL_NOT_EXPECTED"})
                        ],
                    },
                    "tool_calls",
                )
            return completion({"role": "assistant", "content": "场景K不应完成"}, "stop")
        if marker == "NEST2":
            if idx == 0:
                return completion(
                    {
                        "role": "assistant",
                        "content": None,
                        "tool_calls": [
                            tool_call("call_n2", "bash", {"command": "echo NESTED_OK"})
                        ],
                    },
                    "tool_calls",
                )
            return completion(
                {"role": "assistant", "content": "NEST2最终结论：NESTED_OK"},
                "stop",
            )
        return completion({"role": "assistant", "content": "ok"}, "stop")


def find_assistant_with_call(messages, call_id):
    for message in messages or []:
        if message.get("role") != "assistant":
            continue
        for call in message.get("tool_calls") or []:
            if call.get("id") == call_id:
                return message
    return None


def run():
    bins = resolve_binaries()
    work = Path(tempfile.mkdtemp(prefix="acumen-oai-agent-"))
    procs = []
    llm = FakeLLM()
    llm_thread = threading.Thread(target=llm.serve_forever, daemon=True)
    llm_thread.start()
    llm_port = llm.server_address[1]
    try:
        acumen = bins["acumen"]
        root = work / "root"
        for feature in ("oai", "ambient"):
            pkg = work / f"{feature}.apkg"
            subprocess.run(
                [
                    str(acumen),
                    "pack",
                    "--manifest",
                    str(ROOT / f"crates/plugins/{feature}/manifest.json"),
                    "--binary",
                    str(bins[f"acumen-{feature}"]),
                    "--out",
                    str(pkg),
                ],
                cwd=ROOT,
                check=True,
                capture_output=True,
                text=True,
            )
            subprocess.run(
                [str(acumen), "install", str(pkg), "--root", str(root)],
                cwd=ROOT,
                check=True,
                capture_output=True,
                text=True,
            )
        mock_port = free_port()
        prefix_literal = json.dumps(E2E_PREFIX, ensure_ascii=False)
        config = f'''command_prefix = [{prefix_literal}]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[console]
enabled = false

[update]
auto = false

[plugins.oai]
enabled = true
agent_default_model = "deepseek/fake-model"
agent_default_thinking = "max"
image_enabled = false
vision_enabled = false

[plugins.oai.providers.deepseek]
api_base = "http://127.0.0.1:{llm_port}/v1"
api_key = "test-key"
models = ["fake-model"]

[plugins.oai.search]
enabled = false

[plugins.oai.chat]
max_searches = 24
max_messages = 40

[plugins.ambient]
enabled = true
groups = ["90002"]
reply_model = "deepseek/fake-model"
gate_model = "deepseek/fake-model"
thinking = "low"
tools_enabled = true
tool_steps = 1
tool_action_budget = 1
reflect_enabled = false
life_enabled = false
mood_enabled = false
memory_enabled = false
identity_enabled = false
members_enabled = false
recall_enabled = false
sticker_max = 0
images_enabled = false
assist_newcomers = false
assist_questions = false
management_auto = false
quote_probability = 0.0
cooldown_seconds = 0
max_per_hour = 0

[plugins.ambient.learning]
enabled = false
'''
        (root / "config.toml").write_text(config, encoding="utf-8")
        oai_dir = root / "data/plugins/oai"
        oai_dir.mkdir(parents=True, exist_ok=True)
        (oai_dir / "config.json").write_text(
            json.dumps(
                {
                    "default_model": "deepseek/fake-model",
                    "defaults_version": 7,
                    "seeded_presets": ["管家大人"],
                    "agents": [
                        {
                            "name": "nnn",
                            "description": "测试房间",
                            "section": "",
                            "tools": "full",
                            "model": "deepseek/fake-model",
                            "thinking": "max",
                            "system_prompt": "你是测试管家。",
                            "public_history": [],
                            "private_histories": {},
                            "generation_id": 0,
                            "created_at": 0,
                        }
                    ],
                },
                ensure_ascii=False,
                indent=2,
            ),
            encoding="utf-8",
        )
        # 场景I：预置 Skills 与 AGENTS.md，验证系统提示注入
        skill_dir = oai_dir / "skills/demo-skill"
        skill_dir.mkdir(parents=True, exist_ok=True)
        (skill_dir / "SKILL.md").write_text(
            "---\nname: demo-skill\ndescription: 演示技能：按步骤调用 demo 脚本。\n---\n# Demo\n",
            encoding="utf-8",
        )
        workspace = oai_dir / "workspace"
        workspace.mkdir(parents=True, exist_ok=True)
        (workspace / "AGENTS.md").write_text("AGENTS_CTX_OK 项目约定\n", encoding="utf-8")
        # 场景G：工作区外真实文件 + 工作区内的符号链接
        outside_g = work / "outside_g"
        outside_g.mkdir(parents=True, exist_ok=True)
        abs_g = outside_g / "abs_g.txt"
        (workspace / "link_g.txt").symlink_to(abs_g)
        mock_log = open(work / "mock.log", "wb")
        host_log = open(work / "host.log", "wb")
        mock = subprocess.Popen(
            [
                str(bins["acumen-mock-satori"]),
                "--listen",
                f"127.0.0.1:{mock_port}",
                "--token",
                "devtoken",
                "--self-id",
                "10000",
                "--platform",
                "red",
                "--adapter",
                "satori-qq",
            ],
            cwd=ROOT,
            stdout=mock_log,
            stderr=subprocess.STDOUT,
        )
        procs.append((mock, mock_log))
        env = os.environ.copy()
        env.update(
            {
                "ACUMEN_ALLOW_PRIVATE_HTTP": "1",
                "ACUMEN_IDLE_TTL_MS": "60000",
            }
        )
        host = subprocess.Popen(
            [str(acumen), "serve", "--root", str(root)],
            cwd=ROOT,
            env=env,
            stdout=host_log,
            stderr=subprocess.STDOUT,
        )
        procs.append((host, host_log))
        wait_until(
            lambda: get_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1,
            20,
        )

        def emit(group, user, content):
            return post_json(
                f"http://127.0.0.1:{mock_port}/mock/event",
                {
                    "group_id": group,
                    "channel_id": group,
                    "user_id": user,
                    "text": "",
                    "content": content,
                },
            )

        def outbox(group):
            data = get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}")
            return data.get("outbox", [])

        def wait_outbox(group, needle, timeout=20):
            try:
                return wait_until(
                    lambda: next(
                        (
                            item
                            for item in outbox(group)
                            if needle in str(item.get("content", ""))
                        ),
                        None,
                    ),
                    timeout,
                )
            except AssertionError as error:
                raise AssertionError(
                    f"{error}; group={group}; outbox={outbox(group)}; llm_calls={llm.calls}"
                ) from error

        # 全局前缀回归：OAI 主指令必须跟随设置页配置的前缀。
        emit("90001", "20001", f"{E2E_PREFIX}oai")
        wait_outbox("90001", "知微 AI 房间")

        # 场景 A：思考+工具 -> 只有 reasoning 的截断回复 -> 恢复后最终答复
        emit("90001", "20001", "nnn 场景A 3248148084临走前说了些什么")
        msg_a = wait_outbox("90001", "场景A最终答案")
        out_a = " ".join(str(item.get("content", "")) for item in outbox("90001"))
        assert "Let me search" not in out_a, out_a
        assert "reasoning budget" not in out_a, out_a
        assert "我先查" not in out_a, out_a

        # 场景 B：过程说明文字 + 工具调用 -> 只发最终答复
        emit("90001", "20001", "nnn 场景B 再查一次")
        wait_outbox("90001", "场景B最终答案")
        out_b = " ".join(str(item.get("content", "")) for item in outbox("90001"))
        assert "我先查一下聊天记录" not in out_b, out_b

        # 场景 C：持续只有 reasoning -> 明确失败提示，不泄露思考
        emit("90001", "20001", "nnn 场景C 再试一次")
        wait_outbox("90001", "模型没有返回最终结果")
        out_c = " ".join(str(item.get("content", "")) for item in outbox("90001"))
        assert "场景C内部思考" not in out_c, out_c

        # 场景 D：ambient 复用 oai.agent_run，同样不泄露思考并回复最终结果；
        # 配置 tool_steps=1 / tool_action_budget=1 也必须被忽略，可连续执行多轮工具。
        emit("90002", "20002", f"{E2E_PREFIX}搭话 场景D 在吗")
        wait_outbox("90002", "场景D最终答案")
        out_d = " ".join(str(item.get("content", "")) for item in outbox("90002"))
        assert "ambient 内部思考" not in out_d, out_d

        # 场景 E：房间配置 max_searches=24，也必须支持 30 轮以上连续工具调用并给出最终答复
        emit("90001", "20001", "nnn 场景E 连续查三十次")
        wait_outbox("90001", "场景E最终答案", timeout=40)
        out_e = " ".join(str(item.get("content", "")) for item in outbox("90001"))
        assert "步数已达上限" not in out_e, out_e
        assert "额度已用完" not in out_e, out_e

        # 场景 F：>128 KB 超长命令自动落盘执行（无长度上限）
        emit("90001", "20001", "nnn 场景F 用超长脚本执行代码")
        wait_outbox("90001", "场景F最终答案", timeout=30)

        # 场景 G：任意绝对路径文件写入/编辑/符号链接读取
        emit("90001", "20001", f"nnn 场景G 把文件写到 {abs_g} 然后编辑")
        wait_outbox("90001", "场景G最终答案", timeout=30)
        assert abs_g.is_file(), f"absolute path not written: {abs_g}"
        assert "第二行G已改" in abs_g.read_text(encoding="utf-8")
        assert (workspace / "link_g.txt").is_symlink(), "symlink should be preserved"

        # 场景 H：run_terminal 真实宿主 shell（能看到实例根目录与数据库）
        emit("90001", "20001", "nnn 场景H 用终端看看实例目录")
        wait_outbox("90001", "场景H最终答案", timeout=30)

        # 场景 I：Skills/AGENTS 注入 + 运行中自建 CLI 扩展工具 + PATH bin
        emit("90001", "20001", "nnn 场景I 注册并使用一个 CLI 工具")
        wait_outbox("90001", "场景I最终答案", timeout=40)

        # 场景 J：嵌套 delegate（NEST1 → NEST2）全部使用完整工具并完成
        emit("90001", "20001", "nnn 场景J 嵌套委派一次")
        wait_outbox("90001", "场景J最终答案", timeout=40)

        # 场景 K：无默认超时长任务被 ! 迅速取消并终止进程组
        emit("90001", "20001", "nnn 场景K 跑个长任务")
        wait_until(lambda: llm.calls.get("场景K", 0) >= 1, 10)
        time.sleep(0.3)
        cancel_started = time.time()
        emit("90001", "20001", "nnn !")
        wait_outbox("90001", "已停止当前回复", timeout=8)
        cancel_elapsed = time.time() - cancel_started
        assert cancel_elapsed < 4.0, f"cancel took {cancel_elapsed:.2f}s"
        time.sleep(0.8)
        out_k = " ".join(str(item.get("content", "")) for item in outbox("90001"))
        assert "CANCEL_NOT_EXPECTED" not in out_k, out_k[-300:]
        assert "场景K不应完成" not in out_k

        with llm.lock:
            requests = list(llm.requests)
        by_marker = {}
        for body in requests:
            by_marker.setdefault(detect_marker(body.get("messages")), []).append(body)

        # 请求契约断言：工具调用轮 assistant.content 不夹带 reasoning，reasoning 走专有字段
        a_reqs = by_marker.get("场景A", [])
        assert len(a_reqs) >= 3, f"expected recovery retry for 场景A, got {len(a_reqs)}"
        tool_msg = find_assistant_with_call(a_reqs[1].get("messages"), "call_a1")
        assert tool_msg is not None, "missing tool call message"
        assert not str(tool_msg.get("content") or ""), f"reasoning leaked into content: {tool_msg}"
        assert tool_msg.get("reasoning_content") == REASON_A, tool_msg
        nudge_req = a_reqs[2]
        assert any(
            NUDGE_MARK in message_text(m)
            for m in nudge_req.get("messages", [])
            if m.get("role") == "user"
        ), "recovery nudge missing in retry request"
        assert (nudge_req.get("max_tokens") or 0) >= 8192, nudge_req.get("max_tokens")

        c_reqs = by_marker.get("场景C", [])
        assert len(c_reqs) == 4, f"expected initial + 3 recoveries for 场景C, got {len(c_reqs)}"
        budgets = [body.get("max_tokens") for body in c_reqs]
        assert budgets == [None, 8192, 16384, 32768], budgets
        # 第三次恢复关闭思考（不发 reasoning_effort）
        assert "reasoning_effort" not in c_reqs[3], c_reqs[3].get("reasoning_effort")

        d_reqs = by_marker.get("场景D", [])
        assert len(d_reqs) >= 4, f"expected ambient multi-tool + recovery, got {len(d_reqs)}"
        assert d_reqs[0].get("max_tokens") == 600, d_reqs[0].get("max_tokens")
        assert (d_reqs[3].get("max_tokens") or 0) > 600, d_reqs[3].get("max_tokens")
        d_tool_msg = find_assistant_with_call(d_reqs[1].get("messages"), "call_d1")
        assert d_tool_msg is not None and not str(d_tool_msg.get("content") or "")
        assert d_tool_msg.get("reasoning_content") == REASON_D
        d_tool_msg2 = find_assistant_with_call(d_reqs[2].get("messages"), "call_d2")
        assert d_tool_msg2 is not None and not str(d_tool_msg2.get("content") or "")

        e_reqs = by_marker.get("场景E", [])
        assert len(e_reqs) >= 31, f"expected 30 tool rounds + final, got {len(e_reqs)}"
        assert "max_steps" not in e_reqs[0], "room request should not carry step limits"
        e_tool_msg = find_assistant_with_call(e_reqs[1].get("messages"), "call_e_0")
        assert e_tool_msg is not None, "missing first scenario E tool call"

        # 场景 F：超长脚本工具结果完整回传，不出现长度上限错误
        f_reqs = by_marker.get("场景F", [])
        assert len(f_reqs) >= 2, f"expected long command round, got {len(f_reqs)}"
        f_tool = [m for m in f_reqs[1].get("messages", []) if m.get("role") == "tool"]
        assert f_tool and "F_LONG_OK" in message_text(f_tool[-1]), f_tool
        assert "超过" not in message_text(f_tool[-1]) or "F_LONG_OK" in message_text(f_tool[-1])

        # 场景 G：绝对路径写入、pi 风格 oldText/newText 编辑、符号链接读取
        g_reqs = by_marker.get("场景G", [])
        assert len(g_reqs) >= 4, f"expected 3 tool rounds + final, got {len(g_reqs)}"
        g_tools = [m for m in g_reqs[-1].get("messages", []) if m.get("role") == "tool"]
        g_text = "\n".join(message_text(m) for m in g_tools)
        assert "已写入" in g_text and "已修改" in g_text, g_text[:500]
        assert "第二行G已改" in g_text, g_text[-500:]

        # 场景 H：run_terminal 运行在真实宿主 shell
        h_reqs = by_marker.get("场景H", [])
        h_tools = [m for m in h_reqs[-1].get("messages", []) if m.get("role") == "tool"]
        h_text = "\n".join(message_text(m) for m in h_tools)
        assert "TERM_HOST_OK" in h_text and "ROOT_VISIBLE" in h_text, h_text[:500]
        assert "DB_VISIBLE" in h_text, h_text[:500]

        # 场景 I：系统提示注入 Skills / AGENTS.md；运行中注册的 CLI 工具下一轮出现在 tools 且可调用
        i_reqs = by_marker.get("场景I", [])
        assert len(i_reqs) >= 4, f"expected setup + cli + path + final, got {len(i_reqs)}"
        i_system = message_text(i_reqs[0].get("messages", [{}])[0])
        assert "demo-skill" in i_system and "AGENTS_CTX_OK" in i_system, i_system[:800]
        i_tool_names = [
            (t.get("function") or {}).get("name")
            for t in (i_reqs[1].get("tools") or [])
        ]
        assert "e2e_echo" in i_tool_names, i_tool_names
        i_tools = [m for m in i_reqs[-1].get("messages", []) if m.get("role") == "tool"]
        i_text = "\n".join(message_text(m) for m in i_tools)
        assert "E2E_CLI_OK" in i_text and "hello-cli" in i_text, i_text[:800]
        assert "PATH_ECHO:from-path" in i_text, i_text[:800]

        # 场景 J：嵌套委派子助手拥有完整工具（bash）
        j_reqs = by_marker.get("场景J", [])
        n1_reqs = by_marker.get("NEST1", [])
        n2_reqs = by_marker.get("NEST2", [])
        assert len(j_reqs) >= 2 and len(n1_reqs) >= 2 and len(n2_reqs) >= 2, (len(j_reqs), len(n1_reqs), len(n2_reqs))
        n2_tools = [m for m in n2_reqs[-1].get("messages", []) if m.get("role") == "tool"]
        assert any("NESTED_OK" in message_text(m) for m in n2_tools), n2_tools
        assert "NESTED_OK" in message_text(j_reqs[-1].get("messages", [])[-1]), "nested result not propagated"
        assert any(
            "工具执行失败" not in message_text(m)
            for m in j_reqs[-1].get("messages", [])
            if m.get("role") == "tool"
        )

        summary = {
            "cancel_elapsed_secs": round(cancel_elapsed, 3),
            "command_prefix": E2E_PREFIX,
            "ok": True,
            "work": str(work),
            "llm_calls": {k: len(v) for k, v in sorted(by_marker.items())},
            "room_final_a": str(msg_a.get("content", ""))[:120],
            "room_outbox_count": len(outbox("90001")),
            "ambient_outbox": [str(i.get("content", ""))[:120] for i in outbox("90002")],
            "scenario_c_budgets": budgets,
        }
        print(json.dumps(summary, ensure_ascii=False, indent=2))
    finally:
        for proc, log in procs:
            if proc.poll() is None:
                proc.send_signal(signal.SIGTERM)
                try:
                    proc.wait(timeout=4)
                except Exception:  # noqa: BLE001
                    proc.kill()
                    proc.wait(timeout=3)
            log.close()
        llm.shutdown()
        llm.server_close()
        if not os.environ.get("KEEP_WORK"):
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    run()
