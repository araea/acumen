#!/usr/bin/env python3
"""离屏验收 Qwen Image 3.5 的 OAI/Ambient 全链路。

全程使用临时实例、mock-satori、假的 DashScope 图像端点和假的文本模型，不触碰生产实例、
外网或真实额度。覆盖 OAI 房间直出、Qwen 原生请求体、图片发送清理，以及 Ambient Harness
通过 image_generate 工具出图。
"""

from __future__ import annotations

import base64
import json
import os
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PNG = base64.b64encode(
    b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01"
    b"\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\rIDATx\x9cc`\x00"
    b"\x00\x00\x02\x00\x01H\xaf\xa4q\x00\x00\x00\x00IEND\xaeB`\x82"
).decode()


def free_port() -> int:
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def wait_until(fn, timeout=20.0, interval=0.05):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            value = fn()
            if value:
                return value
            last = value
        except Exception as exc:  # noqa: BLE001
            last = repr(exc)
        time.sleep(interval)
    raise AssertionError(f"timeout waiting; last={last!r}")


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


def completion(message, finish_reason="stop"):
    return {
        "id": "chatcmpl-qwen-e2e",
        "object": "chat.completion",
        "created": 0,
        "model": "fake-model",
        "choices": [{"index": 0, "message": message, "finish_reason": finish_reason}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 10, "total_tokens": 20},
    }


class FakeDashScopeHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(length).decode())
        server = self.server
        with server.lock:
            server.requests.append((self.path, body))
        if not self.path.endswith("/api/v1/services/aigc/multimodal-generation/generation"):
            server = self.server
            with server.lock:
                server.bad_paths = getattr(server, "bad_paths", []) + [self.path]
            self.send_response(404)
            self.end_headers()
            return
        payload = {
            "request_id": "fake-qwen-request",
            "output": {
                "choices": [
                    {
                        "message": {
                            "role": "assistant",
                            "content": [{"type": "image", "image": f"data:image/png;base64,{PNG}"}],
                        },
                        "finish_reason": "stop",
                    }
                ]
            },
            "usage": {"output_width": 1, "output_height": 1},
        }
        data = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class FakeDashScope(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), FakeDashScopeHandler)
        self.lock = threading.Lock()
        self.requests = []
        self.bad_paths = []


class FakeTextHandler(BaseHTTPRequestHandler):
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
            has_image_tool = any(
                tool.get("function", {}).get("name") == "image_generate"
                for tool in body.get("tools", [])
            )
            key = "ambient" if has_image_tool else "other"
            idx = server.calls.get(key, 0)
            server.calls[key] = idx + 1
        if has_image_tool and idx == 0:
            response = completion(
                {
                    "role": "assistant",
                    "content": None,
                    "tool_calls": [
                        {
                            "id": "qwen-image-call",
                            "type": "function",
                            "function": {
                                "name": "image_generate",
                                "arguments": json.dumps(
                                    {
                                        "prompt": "一只橘猫坐在窗边，暖色插画",
                                        "model": "qwen/qwen-image-3.5",
                                        "size": "1024x1024",
                                        "n": 1,
                                    },
                                    ensure_ascii=False,
                                ),
                            },
                        }
                    ],
                },
                "tool_calls",
            )
        elif "请给一个 0-100" in json.dumps(body, ensure_ascii=False):
            response = completion({"role": "assistant", "content": "100"})
        else:
            response = completion({"role": "assistant", "content": "Ambient 已完成图片生成。"})
        data = json.dumps(response, ensure_ascii=False).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class FakeText(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), FakeTextHandler)
        self.lock = threading.Lock()
        self.requests = []
        self.calls = {}


def binaries():
    candidates = []
    if os.environ.get("ACUMEN_BIN_DIR"):
        candidates.append(Path(os.environ["ACUMEN_BIN_DIR"]))
    candidates += [ROOT / "target/debug", Path.home() / ".cache/araea/acumen-target/debug"]
    names = ["acumen", "acumen-mock-satori", "acumen-oai", "acumen-ambient"]
    for directory in candidates:
        found = {name: directory / name for name in names}
        if all(path.is_file() for path in found.values()):
            return found
    raise SystemExit("missing debug binaries; run cargo build -p acumen-host -p acumen-mock-satori -p acumen-oai -p acumen-ambient")


def main():
    bins = binaries()
    work = Path(tempfile.mkdtemp(prefix="acumen-qwen-image-e2e-"))
    dash = FakeDashScope()
    text = FakeText()
    threading.Thread(target=dash.serve_forever, daemon=True).start()
    threading.Thread(target=text.serve_forever, daemon=True).start()
    procs = []
    logs = []
    try:
        root = work / "root"
        acumen = bins["acumen"]
        for feature in ("oai", "ambient"):
            package = work / f"{feature}.apkg"
            subprocess.run(
                [
                    str(acumen),
                    "pack",
                    "--manifest",
                    str(ROOT / f"crates/plugins/{feature}/manifest.json"),
                    "--binary",
                    str(bins[f"acumen-{feature}"]),
                    "--out",
                    str(package),
                ],
                cwd=ROOT,
                check=True,
                capture_output=True,
                text=True,
            )
            subprocess.run(
                [str(acumen), "install", str(package), "--root", str(root)],
                cwd=ROOT,
                check=True,
                capture_output=True,
                text=True,
            )
        mock_port = free_port()
        config = f'''command_prefix = ["!"]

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
image_enabled = true
image_default_model = "qwen/qwen-image-3.5"
image_models = ["qwen-image-3.5"]
agent_default_model = "fake/fake-model"

[plugins.oai.providers.qwen]
api_base = "http://127.0.0.1:{dash.server_address[1]}/v1"
api_key = "test-key"
models = ["qwen-image-3.5"]

[plugins.oai.providers.fake]
api_base = "http://127.0.0.1:{text.server_address[1]}/v1"
api_key = "test-key"
models = ["fake-model"]

[plugins.oai.search]
enabled = false

[plugins.ambient]
enabled = true
groups = ["90002"]
reply_model = "fake/fake-model"
gate_model = "fake/fake-model"
image_generation_enabled = true
image_model = "qwen/qwen-image-3.5"
thinking = "off"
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
                            "name": "paint",
                            "description": "Qwen 图像验收房间",
                            "section": "",
                            "tools": "off",
                            "model": "qwen/qwen-image-3.5",
                            "thinking": "off",
                            "system_prompt": "",
                            "public_history": [],
                            "private_histories": {},
                            "generation_id": 0,
                            "created_at": 0,
                        }
                    ],
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        for name in ("mock.log", "host.log"):
            logs.append(open(work / name, "wb"))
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
            stdout=logs[0],
            stderr=subprocess.STDOUT,
        )
        procs.append(mock)
        env = os.environ.copy()
        env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "60000"})
        host = subprocess.Popen(
            [str(acumen), "serve", "--root", str(root)],
            cwd=ROOT,
            env=env,
            stdout=logs[1],
            stderr=subprocess.STDOUT,
        )
        procs.append(host)
        wait_until(lambda: get_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1)

        def emit(group, user, content):
            return post_json(
                f"http://127.0.0.1:{mock_port}/mock/event",
                {"group_id": group, "channel_id": group, "user_id": user, "text": "", "content": content},
            )

        def outbox(group):
            return get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}").get("outbox", [])

        # OAI 房间直出，不经过文本模型。
        emit("90001", "20001", "paint 画一张红色圆形海报 --size 1024x1024 --seed 7")
        first = wait_until(lambda: outbox("90001"), timeout=30)
        assert any("internal:" in str(item.get("content", "")) for item in first), first
        with dash.lock:
            assert dash.requests, "DashScope endpoint was not called"
            path, body = dash.requests[0]
        assert path.endswith("/api/v1/services/aigc/multimodal-generation/generation"), path
        assert body["model"] == "qwen-image-3.5", body
        params = body["parameters"]
        assert params["size"] == "1024*1024", params
        assert params["seed"] == 7, params
        assert "画一张红色圆形海报" in body["input"]["messages"][0]["content"][-1]["text"], body

        # Ambient 通过统一 Harness 工具 image_generate 出图。
        emit("90002", "20002", "!搭话 画一张橘猫插画")
        second = wait_until(lambda: outbox("90002"), timeout=30)
        assert any("internal:" in str(item.get("content", "")) for item in second), second
        with text.lock:
            assert any(
                any(t.get("function", {}).get("name") == "image_generate" for t in r.get("tools", []))
                for r in text.requests
            ), "Ambient did not receive image_generate in its harness catalog"

        print(
            json.dumps(
                {
                    "ok": True,
                    "oai_outbox": len(first),
                    "ambient_outbox": len(second),
                    "dashscope_calls": len(dash.requests),
                    "text_calls": len(text.requests),
                    "request_path": path,
                    "size": params["size"],
                },
                ensure_ascii=False,
            )
        )
    finally:
        for proc in reversed(procs):
            if proc.poll() is None:
                proc.send_signal(signal.SIGTERM)
        for proc in reversed(procs):
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        dash.shutdown()
        text.shutdown()
        dash.server_close()
        text.server_close()
        for handle in logs:
            handle.close()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
