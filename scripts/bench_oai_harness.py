#!/usr/bin/env python3
"""离屏端到端基准：测量 full 房间 harness 工具热路径（read 大文件分段 / grep 并行字面量）。

用法：
  python3 scripts/bench_oai_harness.py [--bindir DIR] [--json OUT]
可用 ACUMEN_BIN_DIR 指定要测的二进制目录（例如旧版基线），全程临时实例 + mock-satori +
本地伪模型，不触碰生产实例与外网。
"""
import argparse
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


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def resolve_binaries(bindir):
    dirs = []
    if bindir:
        dirs.append(Path(bindir))
    env = os.environ.get("ACUMEN_BIN_DIR")
    if env and Path(env) != (dirs[0] if dirs else None):
        dirs.append(Path(env))
    dirs += [
        Path.home() / ".cache/araea/release-bin/fast",
        Path.home() / ".cache/araea/acumen-target/debug",
        ROOT / "target/debug",
    ]
    out = {}
    for name in ("acumen", "acumen-mock-satori", "acumen-oai"):
        found = next((d / name for d in dirs if (d / name).is_file()), None)
        if found is None:
            raise SystemExit(f"missing {name}; run: python3 scripts/release_fast.py build --profile fast --only oai")
        out[name] = found
    return out


def post_json(url, value):
    data = json.dumps(value, ensure_ascii=False).encode()
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=10) as resp:
        return json.loads(resp.read().decode())


def get_json(url):
    with urllib.request.urlopen(url, timeout=10) as resp:
        return json.loads(resp.read().decode())


def wait_until(fn, timeout=20.0, interval=0.05):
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
        return "".join(
            part.get("text", "") for part in content if isinstance(part, dict)
        )
    return ""


def detect_marker(body):
    for message in reversed(body.get("messages") or []):
        if message.get("role") != "user":
            continue
        text = message_text(message)
        for marker in ("BENCH_READ", "BENCH_GREP"):
            if marker in text:
                return marker
    return ""


def tool_call(call_id, name, args):
    return {
        "id": call_id,
        "type": "function",
        "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)},
    }


def completion(message):
    return {
        "id": "chatcmpl-bench",
        "object": "chat.completion",
        "created": 0,
        "model": "fake-model",
        "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 10, "completion_tokens": 10, "total_tokens": 20},
    }


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(length).decode())
        server = self.server
        with server.lock:
            marker = detect_marker(body)
            idx = server.calls.get(marker, 0)
            server.calls[marker] = idx + 1
            server.times.setdefault(marker, []).append(time.perf_counter())
            if marker == "BENCH_READ":
                if idx == 0:
                    response = completion(
                        {
                            "role": "assistant",
                            "content": None,
                            "tool_calls": [
                                tool_call("bench_r1", "read_file", {"path": "bench_big.txt", "offset": 1, "limit": 100})
                            ],
                        }
                    )
                else:
                    response = completion({"role": "assistant", "content": "BENCH_READ 完成"})
            elif marker == "BENCH_GREP":
                if idx == 0:
                    response = completion(
                        {
                            "role": "assistant",
                            "content": None,
                            "tool_calls": [
                                tool_call("bench_g1", "grep", {"pattern": "needle_777", "literal": True})
                            ],
                        }
                    )
                else:
                    response = completion({"role": "assistant", "content": "BENCH_GREP 完成"})
            else:
                response = completion({"role": "assistant", "content": "ok"})
        data = json.dumps(response, ensure_ascii=False).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class FakeLLM(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.lock = threading.Lock()
        self.calls = {}
        self.times = {}


def run(bindir, rounds=3):
    bins = resolve_binaries(bindir)
    work = Path(tempfile.mkdtemp(prefix="acumen-oai-bench-"))
    procs = []
    llm = FakeLLM()
    threading.Thread(target=llm.serve_forever, daemon=True).start()
    llm_port = llm.server_address[1]
    try:
        acumen = bins["acumen"]
        root = work / "root"
        pkg = work / "oai.apkg"
        subprocess.run(
            [
                str(acumen), "pack",
                "--manifest", str(ROOT / "crates/plugins/oai/manifest.json"),
                "--binary", str(bins["acumen-oai"]),
                "--out", str(pkg),
            ],
            cwd=ROOT, check=True, capture_output=True, text=True,
        )
        subprocess.run([str(acumen), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True, text=True)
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
                            "name": "nnn", "description": "基准房间", "section": "", "tools": "full",
                            "model": "deepseek/fake-model", "thinking": "max", "system_prompt": "你是基准助手。",
                            "public_history": [], "private_histories": {}, "generation_id": 0, "created_at": 0,
                        }
                    ],
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        workspace = oai_dir / "workspace"
        workspace.mkdir(parents=True, exist_ok=True)
        # 30MB 文件（300k 行），read_file offset=1 limit=100
        big = "".join(f"{i:06d} {'x' * 90}\n" for i in range(300_000))
        (workspace / "bench_big.txt").write_text(big, encoding="utf-8")
        # 800 × 40KB 文件，grep 字面量
        for i in range(800):
            lines = []
            for j in range(400):
                if i == 777 and j == 200:
                    lines.append("needle_777 the special line for benchmark")
                else:
                    lines.append("ordinary log line with some text payload 0123456789 abcdefghijklmnopqrstuvwxyz")
            (workspace / f"f{i:04d}.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
        mock_log = open(work / "mock.log", "wb")
        host_log = open(work / "host.log", "wb")
        mock = subprocess.Popen(
            [
                str(bins["acumen-mock-satori"]), "--listen", f"127.0.0.1:{mock_port}",
                "--token", "devtoken", "--self-id", "10000", "--platform", "red", "--adapter", "satori-qq",
            ],
            cwd=ROOT, stdout=mock_log, stderr=subprocess.STDOUT,
        )
        procs.append((mock, mock_log))
        env = os.environ.copy()
        env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "60000"})
        host = subprocess.Popen([str(acumen), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=host_log, stderr=subprocess.STDOUT)
        procs.append((host, host_log))
        wait_until(lambda: get_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1, 20)

        def emit(user, content):
            post_json(
                f"http://127.0.0.1:{mock_port}/mock/event",
                {"group_id": "90001", "channel_id": "90001", "user_id": user, "text": "", "content": content},
            )

        def outbox():
            return get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id=90001").get("outbox", [])

        # 预热：等待插件 worker 启动，避免把冷启动算进工具耗时
        emit("20001", "nnn 预热")
        wait_until(lambda: any("ok" in str(i.get("content", "")) for i in outbox()), 30)
        results = {}
        for marker, prompt, timeout in (
            ("BENCH_READ", "nnn BENCH_READ 读大文件前一百行", 60),
            ("BENCH_GREP", "nnn BENCH_GREP 搜索关键字", 60),
        ):
            samples = []
            for _ in range(rounds):
                with llm.lock:
                    llm.calls[marker] = 0
                    llm.times[marker] = []
                before = len([i for i in outbox() if "完成" in str(i.get("content", ""))])
                emit("20001", prompt)
                wait_until(
                    lambda m=marker, b=before: len(llm.times.get(m, [])) >= 2
                    and len([i for i in outbox() if "完成" in str(i.get("content", ""))]) > b,
                    timeout,
                )
                t = llm.times[marker]
                samples.append(round((t[1] - t[0]) * 1000.0, 2))
            results[marker] = sorted(samples)[len(samples) // 2]
            results[marker + "_samples"] = samples
            if marker == "BENCH_READ":
                # 避免 30MB 大文件干扰 grep 基准
                (workspace / "bench_big.txt").unlink(missing_ok=True)
        results["bindir"] = str(Path(bindir) if bindir else bins["acumen-oai"].parent)
        print(json.dumps(results, ensure_ascii=False, indent=2))
        return results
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
    ap = argparse.ArgumentParser()
    ap.add_argument("--bindir", default="")
    ap.add_argument("--json", default="")
    ap.add_argument("--rounds", type=int, default=3)
    args = ap.parse_args()
    out = run(args.bindir, args.rounds)
    if args.json:
        Path(args.json).write_text(json.dumps(out, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
