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


MARKERS = ["场景A", "场景B", "场景C", "场景D", "场景E"]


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


def tool_call(call_id):
    return {
        "id": call_id,
        "type": "function",
        "function": {"name": "satori_context", "arguments": "{}"},
    }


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
        config = f'''command_prefix = ["/"]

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
agent_default_model = "fake/fake-model"
agent_default_thinking = "max"
image_enabled = false
vision_enabled = false

[plugins.oai.providers.fake]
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
reply_model = "fake/fake-model"
gate_model = "fake/fake-model"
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
                    "default_model": "fake/fake-model",
                    "defaults_version": 7,
                    "seeded_presets": ["管家大人"],
                    "agents": [
                        {
                            "name": "nnn",
                            "description": "测试房间",
                            "section": "",
                            "tools": "full",
                            "model": "fake/fake-model",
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
        emit("90002", "20002", "/搭话 场景D 在吗")
        wait_outbox("90002", "场景D最终答案")
        out_d = " ".join(str(item.get("content", "")) for item in outbox("90002"))
        assert "ambient 内部思考" not in out_d, out_d

        # 场景 E：房间配置 max_searches=24，也必须支持 30 轮以上连续工具调用并给出最终答复
        emit("90001", "20001", "nnn 场景E 连续查三十次")
        wait_outbox("90001", "场景E最终答案", timeout=40)
        out_e = " ".join(str(item.get("content", "")) for item in outbox("90001"))
        assert "步数已达上限" not in out_e, out_e
        assert "额度已用完" not in out_e, out_e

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

        summary = {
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
