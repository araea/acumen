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
import re
import shutil
import signal
import socket
import struct
import zlib
import subprocess
import tempfile
import threading
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# 合法的 1x1 RGBA PNG（image crate 需要真实可解码的图片做缩略图归一化）。
PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg=='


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
        blob = json.dumps(body, ensure_ascii=False)
        with server.lock:
            server.requests.append(body)
            has_image_tool = any(
                tool.get("function", {}).get("name") == "image_generate"
                for tool in body.get("tools", [])
            )
            key = "with_image_tool" if has_image_tool else "other"
            server.calls[key] = server.calls.get(key, 0) + 1
        tool_done = any(
            isinstance(message, dict) and message.get("role") == "tool"
            for message in body.get("messages", [])
        )
        if (
            tool_done
            and server.fail_after_tool
            and "harness" in str(body.get("model", ""))
        ):
            with server.lock:
                server.failed_after_tool_calls += 1
            self.send_response(503)
            self.end_headers()
            return
        if has_image_tool and not tool_done:
            if "头像" in blob:
                prompt = "把头像改成水彩"
            elif "这张图" in blob or "这张图片" in blob:
                prompt = "把这张图改成水彩"
            else:
                prompt = "一只橘猫坐在窗边，暖色插画"
            args = {
                "prompt": prompt,
                "model": "qwen/qwen-image-3.5",
                "size": "1024x1024",
                "n": 1,
            }
            if "harness" in str(body.get("model", "")) and "[图片附件：" in blob:
                match = re.search(r"\[图片附件：(.+?)（已收进收件箱）\]", blob)
                if match:
                    args["images"] = [match.group(1)]
                args["consistent_edit"] = True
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
                                "arguments": json.dumps(args, ensure_ascii=False),
                            },
                        }
                    ],
                },
                "tool_calls",
            )
        elif "请给一个 0-100" in blob:
            response = completion({"role": "assistant", "content": "100"})
        else:
            response = completion({"role": "assistant", "content": "已完成。"})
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
        self.fail_after_tool = False
        self.failed_after_tool_calls = 0


class StaticImageHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def do_GET(self):
        data = base64.b64decode(PNG)
        self.send_response(200)
        self.send_header("Content-Type", "image/png")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class StaticImage(ThreadingHTTPServer):
    daemon_threads = True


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
    assets = StaticImage(("127.0.0.1", 0), StaticImageHandler)
    threading.Thread(target=dash.serve_forever, daemon=True).start()
    threading.Thread(target=text.serve_forever, daemon=True).start()
    threading.Thread(target=assets.serve_forever, daemon=True).start()
    ref_url = f"http://127.0.0.1:{assets.server_address[1]}/ref.png"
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
agent_default_model = "deepseek/fake-model"

[plugins.oai.providers.qwen]
api_base = "http://127.0.0.1:{dash.server_address[1]}/v1"
api_key = "test-key"
models = ["qwen-image-3.5"]

[plugins.oai.providers.deepseek]
api_base = "http://127.0.0.1:{text.server_address[1]}/v1"
api_key = "test-key"
models = ["fake-model", "harness-model"]

[plugins.oai.search]
enabled = false

[plugins.ambient]
enabled = true
groups = ["90002"]
reply_model = "deepseek/fake-model"
gate_model = "deepseek/fake-model"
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
images_enabled = true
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
                    "default_model": "deepseek/fake-model",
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
                        },
                        {
                            "name": "harness",
                            "description": "Qwen Harness 验收房间",
                            "section": "",
                            "tools": "full",
                            "model": "deepseek/harness-model",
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

        def emit(group, user, content, message_id=None):
            payload = {"group_id": group, "channel_id": group, "user_id": user, "text": "", "content": content}
            if message_id:
                payload["message_id"] = message_id
            return post_json(f"http://127.0.0.1:{mock_port}/mock/event", payload)

        def content_images(body):
            content = body["input"]["messages"][0]["content"]
            return [item.get("image") for item in content if isinstance(item, dict) and item.get("image")]

        def dash_requests_since(before):
            wait_until(lambda: len(dash.requests) > before, timeout=30)
            with dash.lock:
                return [body for _, body in dash.requests[before:]]

        def next_outbox(group, before):
            return wait_until(
                lambda: (lambda items: items if len(items) > before else None)(outbox(group)),
                timeout=30,
            )

        boundary = "----acumen-verify-boundary"
        upload_body = (
            f"--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"ref.png\"\r\n"
            "Content-Type: image/png\r\n\r\n"
        ).encode() + base64.b64decode(PNG) + f"\r\n--{boundary}--\r\n".encode()
        upload_req = urllib.request.Request(
            f"http://127.0.0.1:{mock_port}/v1/upload.create",
            data=upload_body,
            headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
            method="POST",
        )
        with urllib.request.urlopen(upload_req, timeout=10) as upload_resp:
            internal_url = json.loads(upload_resp.read().decode())["file"]
        assert internal_url.startswith("internal:"), internal_url

        def outbox(group):
            return get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}").get("outbox", [])

        def upload_media(data: bytes) -> str:
            b = "----acumen-upload-boundary"
            crlf = chr(13) + chr(10)
            head = f"--{b}{crlf}Content-Disposition: form-data; name=\"file\"; filename=\"ref.png\"{crlf}Content-Type: image/png{crlf}{crlf}"
            tail = f"{crlf}--{b}--{crlf}"
            body = head.encode() + data + tail.encode()
            req = urllib.request.Request(
                f"http://127.0.0.1:{mock_port}/v1/upload.create",
                data=body,
                headers={"Content-Type": f"multipart/form-data; boundary={b}"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=60) as resp:
                return json.loads(resp.read().decode())["file"]

        def noisy_png(width: int, height: int) -> bytes:
            raw = bytearray()
            for _ in range(height):
                raw.append(0)
                raw.extend(os.urandom(width * 3))

            def chunk(tag: bytes, data: bytes) -> bytes:
                return (
                    struct.pack(">I", len(data))
                    + tag
                    + data
                    + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
                )

            ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
            sig = bytes([0x89]) + b"PNG" + bytes([13, 10, 26, 10])
            return sig + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 0)) + chunk(b"IEND", b"")

        def inbox_sizes() -> dict[str, int]:
            d = root / "data/plugins/oai/inbox"
            if not d.is_dir():
                return {}
            return {p.name: p.stat().st_size for p in d.iterdir() if p.is_file()}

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
        assert params.get("prompt_extend") is True, params
        assert params.get("enable_thinking") is True, params
        assert params.get("prompt_extend_mode") == "agent", params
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

        # OAI 图像房间：触发词后 @群友，其头像作为参考图进入 DashScope 请求。
        before_dash, before_out = len(dash.requests), len(outbox("90001"))
        emit("90001", "20003", 'paint <at id="114514" name="@群友"/> 把头像改成水彩')
        next_outbox("90001", before_out)
        body = dash_requests_since(before_dash)[0]
        assert any("dst_uin=114514" in str(url) for url in content_images(body)), body

        # OAI 图像房间：@ 头像最多取 10 位，与参考图上限一致。
        mention_ids = [str(114600 + i) for i in range(11)]
        ats = "".join(f'<at id="{uid}" name="@群友{i}"/>' for i, uid in enumerate(mention_ids))
        before_dash, before_out = len(dash.requests), len(outbox("90001"))
        emit("90001", "20013", f'paint {ats} 把头像改成水彩')
        next_outbox("90001", before_out)
        body = dash_requests_since(before_dash)[0]
        assert content_images(body) == [
            f"https://q.qlogo.cn/headimg_dl?dst_uin={uid}&spec=640" for uid in mention_ids[:10]
        ], body

        # OAI 图像房间：引用一条图片消息，图片作为参考图进入 DashScope 请求。
        emit("90001", "20004", f'<img src="{internal_url}"/>', message_id="quoted-oai-1")
        before_dash, before_out = len(dash.requests), len(outbox("90001"))
        emit("90001", "20005", 'paint <quote id="quoted-oai-1"/> 把这张图改成水彩')
        next_outbox("90001", before_out)
        body = dash_requests_since(before_dash)[0]
        assert any(str(url).startswith("data:image/png;base64,") for url in content_images(body)), body

        # OAI full Harness 房间：引用图片 + 两个 @头像；模型显式传引用图并误设
        # consistent_edit，仍必须把两个头像并入参考图、自动降级 consistent_edit 并成功出图。
        emit("90001", "20005", f'<img src="{internal_url}"/>', message_id="quoted-harness-1")
        before_dash, before_out = len(dash.requests), len(outbox("90001"))
        emit(
            "90001",
            "20006",
            'harness <quote id="quoted-harness-1"/><at id="114516" name="@群友三"/><at id="114517" name="@群友四"/> 让这只猫趴在两位头像里的人上面',
        )
        next_outbox("90001", before_out)
        bodies = dash_requests_since(before_dash)
        assert any(
            any(str(url).startswith("data:image/png;base64,") for url in content_images(body))
            and any("dst_uin=114516" in str(url) for url in content_images(body))
            and any("dst_uin=114517" in str(url) for url in content_images(body))
            and len(content_images(body)) == 3
            and "consistent_edit" not in body.get("parameters", {})
            for body in bodies
        ), bodies
        with text.lock:
            text.fail_after_tool = True
        before_out = len(outbox("90001"))
        emit(
            "90001",
            "20014",
            'harness <at id="114516" name="@群友三"/><at id="114517" name="@群友四"/> 再画一张两位头像合成图',
        )
        after_failure = wait_until(
            lambda: (
                lambda items: items
                if len(items) > before_out
                and any("[Qwen Image]" in str(item.get("content", "")) for item in items[before_out:])
                else None
            )(outbox("90001")),
            timeout=30,
        )
        with text.lock:
            assert text.failed_after_tool_calls > 0, text.requests
        assert any("internal:" in str(item.get("content", "")) for item in after_failure), after_failure
        assert any(
            "[Qwen Image]" in str(item.get("content", ""))
            and "模型总结失败" not in str(item.get("content", ""))
            for item in after_failure
        ), after_failure
        with text.lock:
            text.fail_after_tool = False

        # Ambient：当前消息 @群友，其头像自动进入 image_generate 参考图。
        before_dash, before_out = len(dash.requests), len(outbox("90002"))
        emit("90002", "20007", '!搭话 <at id="114515" name="@群友二"/> 把头像改成水彩')
        next_outbox("90002", before_out)
        bodies = dash_requests_since(before_dash)
        assert any(
            any("dst_uin=114515" in str(url) for url in content_images(body))
            for body in bodies
        ), bodies

        # Ambient：引用一条图片消息，图片自动进入 image_generate 参考图。
        emit("90002", "20008", f'<img src="{internal_url}"/>', message_id="quoted-amb-1")
        before_dash, before_out = len(dash.requests), len(outbox("90002"))
        emit("90002", "20009", '!搭话 <quote id="quoted-amb-1"/> 把这张图改成水彩')
        next_outbox("90002", before_out)
        bodies = dash_requests_since(before_dash)
        assert any(
            any(str(url).startswith("data:image/png;base64,") for url in content_images(body))
            for body in bodies
        ), bodies

        # 附件存储边界：单张图片附件上限 10 MiB；1 MiB 级与接近 10 MiB 的图片原样落盘，
        # 超过 10 MiB 的不落盘、不作为参考图；大参考图请求经 body_file 通道提交。
        storage_report = {}
        for label, width, height in [
            ("small", 600, 600),
            ("near_limit", 1700, 1950),
            ("over_limit", 1800, 2000),
        ]:
            data = noisy_png(width, height)
            src = upload_media(data)
            before_inbox = inbox_sizes()
            before_out = len(outbox("90001"))
            emit("90001", "20030", f'paint <img src="{src}"/> 图片大小测试{label}')
            next_outbox("90001", before_out)
            after_inbox = inbox_sizes()
            new_sizes = sorted(v for k, v in after_inbox.items() if k not in before_inbox)
            storage_report[label] = {
                "source_bytes": len(data),
                "stored_new": new_sizes,
                "limit": 10 * 1024 * 1024,
            }
            if len(data) <= 10 * 1024 * 1024:
                assert len(data) in new_sizes, (label, len(data), new_sizes)
                assert max(after_inbox.values()) <= 10 * 1024 * 1024, after_inbox
            else:
                assert len(data) not in new_sizes, (label, len(data), new_sizes)
                assert all(v <= 10 * 1024 * 1024 for v in after_inbox.values()), after_inbox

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
                    "attachment_storage": storage_report,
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
        assets.shutdown()
        dash.server_close()
        text.server_close()
        assets.server_close()
        for handle in logs:
            handle.close()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
