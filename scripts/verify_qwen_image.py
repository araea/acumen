#!/usr/bin/env python3
"""离屏验收 Qwen Image 3.5 全链路（OAI 图像房间 / OAI 全量 Harness / Ambient）。

全程使用临时实例、mock-satori、严格校验官方约束的假 DashScope、假文本模型与本地静态图片
服务器，不触碰生产实例、外网或真实额度。覆盖：
- 裸模型名（qwen-image-3.5 / Qwen-Image-3.5）与 qwen/ 前缀等价解析（生产故障回归）；
- 引用图片 + @ 群友头像（头像本地下载转 Base64，不把可达性交给上游）；
- 显式参考图不可读自动回退、部分失败补齐、消息图片 + 多提示词并行、n 多张；
- 尺寸比例预设、非法尺寸回退自动、参数 JSON 容错修复、工具名别名；
- 429/5xx 重试、400 不重试、失败不外泄、模型总结失败/复读报错的最终回复护栏；
- message.get 失败时从宿主历史库兜底读取引用图片；
- Ambient 多次出图的幂等键隔离（不再复用 agent-service 冲突）与自然兜底文案；
- 附件 10 MiB 存储边界与总请求体预算。
"""
from __future__ import annotations

import base64
import json
import os
import re
import shutil
import signal
import socket
import sqlite3
import struct
import subprocess
import tempfile
import threading
import time
import urllib.request
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PNG_SIG = b"\x89PNG\r\n\x1a\n"
TINY_PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg=="
LEAK_MARKERS = [
    "工具执行失败",
    "工具调用失败",
    "工具已执行，但",
    "[Qwen Image]",
    "InvalidParameter",
    "模型接口还没配",
    "模型总结失败",
    "image_generate 工具",
    "参数解析失败",
]


def free_port() -> int:
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def wait_until(fn, timeout=30.0, interval=0.05):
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
    with urllib.request.urlopen(req, timeout=20) as resp:
        return json.loads(resp.read().decode())


def get_json(url):
    with urllib.request.urlopen(url, timeout=20) as resp:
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


def tool_message(name, arguments, call_id="qwen-image-call"):
    args = arguments if isinstance(arguments, str) else json.dumps(arguments, ensure_ascii=False)
    return {
        "role": "assistant",
        "content": None,
        "tool_calls": [
            {
                "id": call_id,
                "type": "function",
                "function": {"name": name, "arguments": args},
            }
        ],
    }


def tool_step(name, arguments, call_id="qwen-image-call"):
    return completion(tool_message(name, arguments, call_id), "tool_calls")


def final_step(text):
    return completion({"role": "assistant", "content": text})


# ---------------------------------------------------------------------------
# 纯 Python 图片工具：生成噪声 PNG、解析 PNG/JPEG/WEBP/GIF 尺寸
# ---------------------------------------------------------------------------


def _png_chunk(tag: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def noisy_png(width: int, height: int, seed: int = 1) -> bytes:
    """快速生成指定尺寸的 RGB PNG（每行 1 个过滤字节 + 伪随机像素）。"""
    _ = seed
    raw = bytearray(os.urandom(width * 3 * height))
    stride = width * 3
    framed = bytearray()
    for y in range(height):
        framed.append(0)
        framed.extend(raw[y * stride : (y + 1) * stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        PNG_SIG
        + _png_chunk(b"IHDR", ihdr)
        + _png_chunk(b"IDAT", zlib.compress(bytes(framed), 1))
        + _png_chunk(b"IEND", b"")
    )


def image_size(data: bytes):
    """返回 (format, width, height)，无法识别返回 (None, 0, 0)。"""
    if data.startswith(PNG_SIG) and len(data) >= 24:
        w, h = struct.unpack(">II", data[16:24])
        return "png", w, h
    if data[:2] == b"\xff\xd8":
        i = 2
        n = len(data)
        while i + 4 <= n:
            if data[i] != 0xFF:
                i += 1
                continue
            marker = data[i + 1]
            i += 2
            if marker in (0xD8, 0xD9) or 0xD0 <= marker <= 0xD7 or marker == 0x01:
                continue
            if i + 2 > n:
                break
            seg_len = struct.unpack(">H", data[i : i + 2])[0]
            if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                if i + 7 <= n:
                    h, w = struct.unpack(">HH", data[i + 3 : i + 7])
                    return "jpeg", w, h
                break
            i += seg_len
        return "jpeg", 0, 0
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP" and len(data) >= 30:
        chunk = data[12:16]
        if chunk == b"VP8X":
            w = 1 + int.from_bytes(data[24:27], "little")
            h = 1 + int.from_bytes(data[27:30], "little")
            return "webp", w, h
        if chunk == b"VP8 ":
            w = int.from_bytes(data[26:28], "little") & 0x3FFF
            h = int.from_bytes(data[28:30], "little") & 0x3FFF
            return "webp", w, h
        if chunk == b"VP8L":
            bits = int.from_bytes(data[21:25], "little")
            return "webp", (bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1
    if data[:6] in (b"GIF87a", b"GIF89a") and len(data) >= 10:
        w, h = struct.unpack("<HH", data[6:10])
        return "gif", w, h
    return None, 0, 0


# ---------------------------------------------------------------------------
# 严格按官方文档校验 Qwen 请求
# ---------------------------------------------------------------------------


def validate_qwen_body(body, raw_len):
    errors = []
    images = []
    prompt_text = ""
    if not isinstance(body, dict):
        return ["body is not object"], images, prompt_text
    if body.get("model") != "qwen-image-3.5":
        errors.append(f"model must be qwen-image-3.5, got {body.get('model')!r}")
    msgs = body.get("input", {}).get("messages")
    if not isinstance(msgs, list) or len(msgs) != 1:
        errors.append("input.messages must contain exactly 1 user message")
        msgs = msgs if isinstance(msgs, list) else []
    content = []
    if msgs:
        if msgs[0].get("role") != "user":
            errors.append("message role must be user")
        content = msgs[0].get("content")
        if not isinstance(content, list) or not content:
            errors.append("content must be non-empty array")
            content = []
    texts = []
    image_items = []
    for item in content:
        if not isinstance(item, dict) or len(item) != 1:
            errors.append("each content part must contain exactly one of text/image")
            continue
        if "text" in item:
            if not isinstance(item["text"], str) or not item["text"].strip():
                errors.append("text part must be non-empty string")
            texts.append(item["text"])
        elif "image" in item:
            image_items.append(item["image"])
        else:
            errors.append("content part must be text or image")
    if len(texts) != 1:
        errors.append(f"exactly one text part required, got {len(texts)}")
    if texts:
        prompt_text = texts[0]
    if len(image_items) > 10:
        errors.append(f"too many reference images: {len(image_items)}")
    for idx, val in enumerate(image_items):
        if not isinstance(val, str) or not val.startswith("data:image/"):
            errors.append(f"ref[{idx}] must be a local data URL, got {str(val)[:40]!r}")
            continue
        try:
            header, payload = val.split(",", 1)
        except ValueError:
            errors.append(f"ref[{idx}] malformed data URL")
            continue
        if ";base64" not in header:
            errors.append(f"ref[{idx}] must be base64 data URL")
            continue
        try:
            raw = base64.b64decode(payload, validate=True)
        except Exception:  # noqa: BLE001
            errors.append(f"ref[{idx}] invalid base64")
            continue
        if len(raw) > 10 * 1024 * 1024:
            errors.append(f"ref[{idx}] exceeds 10 MiB ({len(raw)} bytes)")
            continue
        fmt, w, h = image_size(raw)
        if fmt not in ("png", "jpeg", "webp", "gif"):
            errors.append(f"ref[{idx}] unsupported format {fmt}")
        if not (1 <= w <= 8000 and 1 <= h <= 8000):
            errors.append(f"ref[{idx}] dimensions out of range {w}x{h}")
        elif max(w, h) > min(w, h) * 10:
            errors.append(f"ref[{idx}] aspect ratio > 10:1 ({w}x{h})")
        images.append({"mime": fmt, "w": w, "h": h, "bytes": len(raw)})
    params = body.get("parameters", {})
    if not isinstance(params, dict):
        errors.append("parameters must be object")
        params = {}
    n = params.get("n", 1)
    if isinstance(n, bool) or not isinstance(n, int) or not (1 <= n <= 6):
        errors.append(f"parameters.n must be int 1..6, got {n!r}")
    if not isinstance(params.get("prompt_extend"), bool):
        errors.append("parameters.prompt_extend must be bool")
    elif params.get("prompt_extend"):
        if params.get("enable_thinking") is not True:
            errors.append("enable_thinking must be true when prompt_extend=true")
        if params.get("prompt_extend_mode") != "agent":
            errors.append("prompt_extend_mode must be agent for qwen-image-3.5")
    size = params.get("size")
    if size is not None:
        if not isinstance(size, str) or not re.fullmatch(r"\d+\*\d+", size):
            errors.append(f"size must be W*H, got {size!r}")
        else:
            sw, sh = [int(v) for v in size.split("*")]
            total = sw * sh
            if not (512 * 512 <= total <= 2048 * 2048):
                errors.append(f"size total pixels out of range: {size}")
            if max(sw, sh) > min(sw, sh) * 8:
                errors.append(f"size aspect out of 1:8..8:1: {size}")
    seed = params.get("seed")
    if seed is not None:
        if isinstance(seed, bool) or not isinstance(seed, int) or not (0 <= seed <= 2147483647):
            errors.append(f"seed invalid: {seed!r}")
    consistent = params.get("consistent_edit", False)
    force_rgba = params.get("force_rgba", False)
    if not isinstance(consistent, bool) or not isinstance(force_rgba, bool):
        errors.append("consistent_edit/force_rgba must be bool")
    if consistent and force_rgba:
        errors.append("consistent_edit and force_rgba cannot both be true")
    if consistent and len(image_items) != 1:
        errors.append("consistent_edit requires exactly 1 reference image")
    if "watermark" in params and not isinstance(params["watermark"], bool):
        errors.append("watermark must be bool")
    if raw_len > 44 * 1024 * 1024:
        errors.append(f"request body too large: {raw_len}")
    return errors, images, prompt_text


class FakeDashScopeHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def _json(self, status, payload):
        data = json.dumps(payload, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length)
        server = self.server
        try:
            body = json.loads(raw.decode())
        except Exception:  # noqa: BLE001
            with server.lock:
                server.invalid.append({"errors": ["body is not JSON"]})
            self._json(400, {"code": "InvalidParameter", "message": "invalid json"})
            return
        if not self.path.endswith("/api/v1/services/aigc/multimodal-generation/generation"):
            with server.lock:
                server.invalid.append({"errors": [f"bad path {self.path}"]})
            self._json(404, {"code": "NotFound", "message": self.path})
            return
        errors, images, text = validate_qwen_body(body, len(raw))
        with server.lock:
            server.requests.append(body)
            if errors:
                server.invalid.append({"errors": errors, "text": text})
                self._json(400, {"code": "InvalidParameter", "message": "; ".join(errors)})
                return
            server.parsed.append(
                {
                    "images": images,
                    "text": text,
                    "params": body.get("parameters", {}),
                    "bytes": len(raw),
                }
            )
            if server.fail_plan:
                status, payload = server.fail_plan.pop(0)
                server.failed.append({"status": status, "payload": payload, "text": text})
                self._json(status, payload)
                return
            server.inflight += 1
            server.max_inflight = max(server.max_inflight, server.inflight)
            delay = server.delay
        if delay > 0:
            time.sleep(delay)
        with server.lock:
            server.inflight -= 1
            seq = server.generated_seq
            server.generated_seq += 1
        n = body.get("parameters", {}).get("n", 1)
        contents = []
        for i in range(n):
            if server.response_mode == "url":
                img_url = f"{server.asset_base}/gen/{seq}-{i}.png"
            else:
                img_url = f"data:image/png;base64,{TINY_PNG}"
            contents.append({"type": "image", "image": img_url})
        self._json(
            200,
            {
                "request_id": f"fake-qwen-{seq}",
                "output": {
                    "choices": [
                        {
                            "message": {"role": "assistant", "content": contents},
                            "finish_reason": "stop",
                        }
                    ]
                },
                "usage": {"output_width": 1, "output_height": 1},
            },
        )


class FakeDashScope(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), FakeDashScopeHandler)
        self.lock = threading.Lock()
        self.requests = []
        self.parsed = []
        self.invalid = []
        self.failed = []
        self.fail_plan = []
        self.delay = 0.0
        self.inflight = 0
        self.max_inflight = 0
        self.generated_seq = 0
        self.response_mode = "data"
        self.asset_base = ""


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
        has_image_tool = any(
            tool.get("function", {}).get("name") == "image_generate"
            for tool in body.get("tools", [])
        )
        has_tool_msg = any(
            isinstance(message, dict) and message.get("role") == "tool"
            for message in body.get("messages", [])
        )
        with server.lock:
            server.requests.append(body)
            if server.fail_after_tool and has_tool_msg:
                server.failed_after_tool += 1
                fail = True
                step = None
            else:
                fail = False
                step = None
                consume = False
                if server.plan:
                    candidate = server.plan[0]
                    if callable(candidate):
                        step = candidate(body)
                        consume = step is not None
                    else:
                        step = candidate
                        consume = True
                if consume and server.plan:
                    server.plan.pop(0)
        if fail:
            self.send_response(503)
            self.end_headers()
            return
        if step is None:
            if has_image_tool and not has_tool_msg:
                step = tool_step(
                    "image_generate",
                    {"prompt": "一只橘猫坐在窗边，暖色插画", "model": "qwen/qwen-image-3.5"},
                )
            elif has_image_tool and has_tool_msg:
                step = final_step("已完成。")
            elif "请给一个 0-100" in json.dumps(body, ensure_ascii=False):
                step = completion({"role": "assistant", "content": "100"})
            else:
                step = final_step("已完成。")
        data = json.dumps(step, ensure_ascii=False).encode()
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
        self.plan = []
        self.fail_after_tool = False
        self.failed_after_tool = 0


class StaticAssetHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def do_GET(self):
        server = self.server
        path = self.path.split("?", 1)[0]
        with server.lock:
            server.hits.append(path)
            data = server.assets.get(path)
            if data is None and path.startswith("/avatar-"):
                data = server.default_avatar
            if data is None and path.startswith("/gen/"):
                data = server.default_output
        if data is None:
            self.send_response(404)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "image/png")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class StaticAssets(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), StaticAssetHandler)
        self.lock = threading.Lock()
        self.assets = {}
        self.hits = []
        self.default_avatar = b""
        self.default_output = b""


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
    raise SystemExit(
        "missing debug binaries; run cargo build -p acumen-host -p acumen-mock-satori -p acumen-oai -p acumen-ambient"
    )


def main():
    bins = binaries()
    work = Path(tempfile.mkdtemp(prefix="acumen-qwen-image-e2e-"))
    dash = FakeDashScope()
    text = FakeText()
    assets = StaticAssets()
    assets.default_avatar = noisy_png(96, 64)
    # 每个群友头像给不同字节，贴近真实场景（避免内容去重把两个相同头像合并）。
    for uid in ("114514", "114516", "114517", "114518"):
        assets.assets[f"/avatar-{uid}.png"] = noisy_png(96, 64)
    assets.default_output = base64.b64decode(TINY_PNG)
    threading.Thread(target=dash.serve_forever, daemon=True).start()
    threading.Thread(target=text.serve_forever, daemon=True).start()
    threading.Thread(target=assets.serve_forever, daemon=True).start()
    asset_base = f"http://127.0.0.1:{assets.server_address[1]}"
    dash.asset_base = asset_base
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
                        },
                    ],
                },
                ensure_ascii=False,
            ),
            encoding="utf-8",
        )
        for name in ("mock.log", "host.log"):
            logs.append(open(work / name, "wb"))
        mock_env = os.environ.copy()
        mock_env["ACUMEN_MOCK_AVATAR_TEMPLATE"] = f"{asset_base}/avatar-{{id}}.png"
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
            env=mock_env,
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
            payload = {
                "group_id": group,
                "channel_id": group,
                "user_id": user,
                "text": "",
                "content": content,
            }
            if message_id:
                payload["message_id"] = message_id
            return post_json(f"http://127.0.0.1:{mock_port}/mock/event", payload)

        def outbox(group):
            return get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}").get("outbox", [])

        def upload_media(data: bytes) -> str:
            b = "----acumen-upload-boundary"
            crlf = chr(13) + chr(10)
            head = (
                f"--{b}{crlf}Content-Disposition: form-data; name=\"file\"; filename=\"ref.png\"{crlf}"
                f"Content-Type: image/png{crlf}{crlf}"
            )
            tail = f"{crlf}--{b}--{crlf}"
            req = urllib.request.Request(
                f"http://127.0.0.1:{mock_port}/v1/upload.create",
                data=head.encode() + data + tail.encode(),
                headers={"Content-Type": f"multipart/form-data; boundary={b}"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=60) as resp:
                return json.loads(resp.read().decode())["file"]

        def wait_db_message(message_id: str, timeout=15.0):
            db_path = root / "data/acumen.db"

            def check():
                if not db_path.is_file():
                    return False
                conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=2)
                try:
                    row = conn.execute(
                        "select 1 from messages where message_id = ? limit 1", (message_id,)
                    ).fetchone()
                    return row is not None
                finally:
                    conn.close()

            wait_until(check, timeout=timeout)

        def set_plan(*steps):
            with text.lock:
                text.plan = list(steps)

        def text_requests_since(before):
            with text.lock:
                return list(text.requests[before:])

        def wait_tool_contents(before, pred=lambda blob: True, timeout=25):
            def check():
                reqs = text_requests_since(before)
                contents = [
                    str(m.get("content", ""))
                    for r in reqs
                    for m in r.get("messages", [])
                    if isinstance(m, dict) and m.get("role") == "tool"
                ]
                if contents and pred(json.dumps(contents, ensure_ascii=False)):
                    return contents
                return None

            return wait_until(check, timeout=timeout, interval=0.05)

        def dash_parsed_since(before):
            with dash.lock:
                return list(dash.parsed[before:])

        def image_count(items):
            return sum(
                1
                for item in items
                if "internal:" in str(item.get("content", "")) or "<img" in str(item.get("content", ""))
            )

        def texts(items):
            return [
                str(item.get("content", ""))
                for item in items
                if "<img" not in str(item.get("content", ""))
                and "internal:" not in str(item.get("content", ""))
            ]

        def wait_new_images(group, before_count, delta=1, timeout=30):
            def check():
                items = outbox(group)
                if image_count(items) >= before_count + delta:
                    return items
                return None

            return wait_until(check, timeout=timeout, interval=0.05)

        def wait_new_text(group, before_texts, pred=lambda t: True, timeout=30):
            def check():
                current = texts(outbox(group))
                remaining = list(before_texts)
                new = []
                for t in current:
                    if t in remaining:
                        remaining.remove(t)
                    else:
                        new.append(t)
                for t in new:
                    if pred(t):
                        return t
                return None

            return wait_until(check, timeout=timeout, interval=0.05)

        def all_outbox_texts():
            result = []
            for g in ("90001", "90002", "90003", "90004"):
                try:
                    result.extend(texts(outbox(g)))
                except Exception:  # noqa: BLE001
                    pass
            return result

        report = {}

        # 1) 图像房间直出：原生参数、预设比例、多张发送、URL 结果下载
        emit("90001", "20001", "paint 画一张红色圆形海报 --size 1024x1024 --seed 7")
        wait_new_images("90001", 0, 1)
        with dash.lock:
            first_body = dash.requests[-1]
        params = first_body["parameters"]
        assert params["size"] == "1024*1024", params
        assert params["seed"] == 7, params
        assert params.get("prompt_extend") is True, params
        assert params.get("enable_thinking") is True, params
        assert params.get("prompt_extend_mode") == "agent", params
        assert "画一张红色圆形海报" in first_body["input"]["messages"][0]["content"][-1]["text"]

        before = image_count(outbox("90001"))
        emit("90001", "20002", "paint 画一只横幅橘猫 --size 16:9 --n 2 --seed 0")
        wait_new_images("90001", before, 2)
        with dash.lock:
            preset = dash.parsed[-1]
        assert preset["params"]["n"] == 2, preset["params"]
        sw, sh = [int(v) for v in preset["params"]["size"].split("*")]
        assert sw > sh and 512 * 512 <= sw * sh <= 2048 * 2048, preset["params"]

        dash.response_mode = "url"
        before = image_count(outbox("90001"))
        emit("90001", "20015", "paint 画一只小狐狸 --size 512x512")
        wait_new_images("90001", before, 1)
        dash.response_mode = "data"

        # 2) 图像房间：引用图片 + @ 群友头像（头像本地下载转 Base64）
        ref_png = noisy_png(320, 240)
        internal_url = upload_media(ref_png)
        assert internal_url.startswith("internal:"), internal_url
        emit("90001", "20004", f'<img src="{internal_url}"/>', message_id="quoted-oai-1")
        wait_db_message("quoted-oai-1")
        with dash.lock:
            parsed_before = len(dash.parsed)
        with assets.lock:
            hits_before = len(assets.hits)
        before = image_count(outbox("90001"))
        emit(
            "90001",
            "20005",
            'paint <quote id="quoted-oai-1"/><at id="114514" name="@群友"/> 把图1改成水彩',
        )
        wait_new_images("90001", before, 1)
        parsed = dash_parsed_since(parsed_before)
        assert parsed, "no dashscope request after quote+avatar"
        assert len(parsed[0]["images"]) == 2, parsed[0]["images"]
        assert parsed[0]["images"][0]["w"] == 320 and parsed[0]["images"][0]["h"] == 240, parsed[0]["images"]
        assert parsed[0]["images"][1]["w"] == 96 and parsed[0]["images"][1]["h"] == 64, parsed[0]["images"]
        with assets.lock:
            new_hits = assets.hits[hits_before:]
        assert any(h.startswith("/avatar-114514") for h in new_hits), new_hits

        # 3) Harness：裸模型名 qwen-image-3.5 回归
        set_plan(
            tool_step("image_generate", {"prompt": "一只橘猫坐在窗边，暖色插画", "model": "qwen-image-3.5"}),
            final_step("画好啦。"),
        )
        before = image_count(outbox("90003"))
        emit("90003", "20010", "harness 画一只橘猫")
        wait_new_images("90003", before, 1)
        with dash.lock:
            assert "橘猫" in dash.parsed[-1]["text"]
        wait_new_text("90003", [], lambda t: "画好啦" in t)
        assert not any("模型接口还没配" in t or "工具执行失败" in t for t in all_outbox_texts())

        # 4) Harness：引用图片 + 两个 @ 头像 + 显式参考图 + consistent_edit 自动降级
        harness_ref = upload_media(noisy_png(320, 240))
        emit("90003", "20011", f'<img src="{harness_ref}"/>', message_id="quoted-h-1")
        wait_db_message("quoted-h-1")

        def explicit_with_inbox(body):
            blob = json.dumps(body, ensure_ascii=False)
            match = re.search(r"\[图片附件：(.+?)（已收进收件箱）\]", blob)
            assert match, "inbox attachment marker missing from text model prompt"
            assert "参考图顺序" in blob and "图1=引用消息图片" in blob, blob[:600]
            assert "@群友三 的头像" in blob and "@群友四 的头像" in blob, blob[:600]
            return tool_step(
                "image_generate",
                {
                    "prompt": "让图1的猫趴在图2和图3头像里的人上面",
                    "model": "qwen/qwen-image-3.5",
                    "images": [match.group(1)],
                    "consistent_edit": True,
                },
            )

        set_plan(explicit_with_inbox, final_step("合成好啦。"))
        with dash.lock:
            parsed_before = len(dash.parsed)
        before = image_count(outbox("90003"))
        emit(
            "90003",
            "20012",
            'harness <quote id="quoted-h-1"/><at id="114516" name="@群友三"/><at id="114517" name="@群友四"/> 让这只猫趴在两位头像里的人上面',
        )
        wait_new_images("90003", before, 1)
        parsed = dash_parsed_since(parsed_before)
        assert len(parsed[-1]["images"]) == 3, parsed[-1]["images"]
        assert "consistent_edit" not in parsed[-1]["params"], parsed[-1]["params"]
        wait_new_text("90003", [], lambda t: "合成好啦" in t)

        # 5) Harness：显式参考图写成自然语言 → 自动回退到引用图片 + @ 头像
        set_plan(
            tool_step(
                "image_generate",
                {"prompt": "把引用的图片变成水彩", "images": ["引用图片", "@群友三的头像"]},
            ),
            final_step("改好啦。"),
        )
        with dash.lock:
            parsed_before = len(dash.parsed)
        before = image_count(outbox("90003"))
        t_before = len(text_requests_since(0))
        emit(
            "90003",
            "20013",
            'harness <quote id="quoted-h-1"/><at id="114518" name="@群友五"/> 把引用图片变水彩',
        )
        wait_new_images("90003", before, 1)
        parsed = dash_parsed_since(parsed_before)
        assert len(parsed[-1]["images"]) == 2, parsed[-1]["images"]
        wait_tool_contents(
            t_before,
            lambda blob: "已自动改用当前消息附件" in blob
            or "指定的参考图有部分读取失败" in blob,
        )
        wait_new_text("90003", [], lambda t: "改好啦" in t)

        # 6) Harness：message.get 失败时从宿主历史库兜底读取引用图片
        fallback_ref = upload_media(noisy_png(200, 150))
        emit("90003", "20014", f'<img src="{fallback_ref}"/>', message_id="quoted-fallback-1")
        wait_db_message("quoted-fallback-1")
        post_json(f"http://127.0.0.1:{mock_port}/mock/fault", {"mode": "message_get_error", "count": 1})
        set_plan(tool_step("image_generate", {"prompt": "把图1改成素描"}), final_step("素描好啦。"))
        with dash.lock:
            parsed_before = len(dash.parsed)
        before = image_count(outbox("90003"))
        emit("90003", "20016", 'harness <quote id="quoted-fallback-1"/> 把图1改成素描')
        wait_new_images("90003", before, 1)
        parsed = dash_parsed_since(parsed_before)
        assert len(parsed[-1]["images"]) == 1, parsed[-1]["images"]
        assert parsed[-1]["images"][0]["w"] == 200 and parsed[-1]["images"][0]["h"] == 150, parsed[-1]["images"]
        wait_new_text("90003", [], lambda t: "素描好啦" in t)
        post_json(f"http://127.0.0.1:{mock_port}/mock/fault", {"mode": "", "count": 0})

        # 7) Harness：多提示词并行 + n 多变体 + 大写模型名
        with dash.lock:
            dash.max_inflight = 0
            dash.delay = 0.9
            req_before = len(dash.requests)
        set_plan(
            tool_step(
                "image_generate",
                {"prompts": ["红色方块", "蓝色方块"], "n": 2, "model": "Qwen-Image-3.5"},
            ),
            final_step("四张都画好了。"),
        )
        before = image_count(outbox("90003"))
        started = time.time()
        emit("90003", "20017", "harness 画两张图，每张两个变体")
        wait_new_images("90003", before, 4, timeout=30)
        elapsed = time.time() - started
        with dash.lock:
            max_inflight = dash.max_inflight
            new_requests = dash.requests[req_before:]
            dash.delay = 0.0
        assert max_inflight >= 2, f"parallel generation not observed: {max_inflight}"
        assert len(new_requests) == 2, len(new_requests)
        assert all(r["parameters"]["n"] == 2 for r in new_requests), new_requests
        report["parallel"] = {"requests": 2, "max_inflight": max_inflight, "elapsed_s": round(elapsed, 2)}
        wait_new_text("90003", [], lambda t: "四张都画好了" in t)

        # 8) 上游 503 重试成功（只发一张）
        with dash.lock:
            dash.fail_plan = [(503, {"code": "ServiceUnavailable", "message": "busy"})]
            failed_before = len(dash.failed)
            req_before = len(dash.requests)
        set_plan(tool_step("image_generate", {"prompt": "一只白猫"}), final_step("白猫画好了。"))
        before = image_count(outbox("90003"))
        emit("90003", "20018", "harness 画一只白猫")
        wait_new_images("90003", before, 1)
        with dash.lock:
            assert len(dash.failed) == failed_before + 1
            assert len(dash.requests) == req_before + 2, "503 should be retried exactly once"
        wait_new_text("90003", [], lambda t: "白猫画好了" in t)

        # 9) 上游 400 不重试 + 模型复读报错被护栏清洗
        with dash.lock:
            dash.fail_plan = [(400, {"code": "InvalidParameter", "message": "image size invalid"})]
            req_before = len(dash.requests)
        set_plan(
            tool_step("image_generate", {"prompt": "坏请求"}),
            final_step("工具执行失败：图片生成失败：Qwen 参数错误（HTTP 400）：image size invalid"),
        )
        t_before_existing = texts(outbox("90004"))
        img_before = image_count(outbox("90004"))
        text_before_9 = len(text_requests_since(0))
        emit("90004", "20019", "harness 画一张坏图")
        leak_text = wait_new_text("90004", t_before_existing)
        with dash.lock:
            assert len(dash.requests) == req_before + 1, "400 must not be retried"
        assert image_count(outbox("90004")) == img_before, "no image should be sent on failure"
        assert "工具执行失败" not in leak_text and "HTTP 400" not in leak_text, leak_text
        assert "画图没成功" in leak_text, leak_text
        wait_tool_contents(text_before_9, lambda blob: "图片没有发出" in blob)

        # 10) 图片已发出 + 模型总结失败 / 模型复读失败 → 自然兜底文案
        for final_plan, label in [
            (None, "summary_failure"),
            (final_step("工具执行失败：刚才的调用失败了"), "failure_echo_after_delivery"),
        ]:
            before_img = image_count(outbox("90004"))
            existing = texts(outbox("90004"))
            if final_plan is None:
                text.fail_after_tool = True
                set_plan(tool_step("image_generate", {"prompt": "一只小狗"}))
            else:
                set_plan(tool_step("image_generate", {"prompt": "一只小狗"}), final_plan)
            emit("90004", "20020", f"harness 画一只小狗 {label}")
            wait_new_images("90004", before_img, 1)
            fallback = wait_new_text("90004", existing)
            assert "图片已经发出来" in fallback, (label, fallback)
            assert not any(m in fallback for m in LEAK_MARKERS), (label, fallback)
            text.fail_after_tool = False

        # 11) 参数 JSON 容错修复、截断重试、工具别名、非法尺寸回退
        set_plan(
            tool_step("image_generate", '```json\n{"prompt": "一只绿色青蛙",}\n```'),
            final_step("绿青蛙好了。"),
        )
        before = image_count(outbox("90003"))
        emit("90003", "20021", "harness 画一只绿色青蛙")
        wait_new_images("90003", before, 1)
        with dash.lock:
            assert "绿色青蛙" in dash.parsed[-1]["text"]
        wait_new_text("90003", [], lambda t: "绿青蛙好了" in t)

        set_plan(
            tool_step("image_generate", '{"prompt": "被截断'),
            tool_step("image_generate", {"prompt": "一只蓝色青蛙"}),
            final_step("蓝青蛙好了。"),
        )
        before = image_count(outbox("90003"))
        t_before = len(text_requests_since(0))
        emit("90003", "20022", "harness 画一只蓝色青蛙")
        wait_new_images("90003", before, 1)
        wait_tool_contents(t_before, lambda blob: "参数解析失败" in blob)
        with dash.lock:
            assert "蓝色青蛙" in dash.parsed[-1]["text"]
        wait_new_text("90003", [], lambda t: "蓝青蛙好了" in t)

        set_plan(
            tool_step("generate_image", {"prompt": "一只紫色青蛙"}),
            final_step("紫青蛙好了。"),
        )
        before = image_count(outbox("90003"))
        emit("90003", "20023", "harness 画一只紫色青蛙")
        wait_new_images("90003", before, 1)
        with dash.lock:
            assert "紫色青蛙" in dash.parsed[-1]["text"]
        wait_new_text("90003", [], lambda t: "紫青蛙好了" in t)

        set_plan(
            tool_step("image_generate", {"prompt": "一只粉色青蛙", "size": "9999x9999"}),
            final_step("粉青蛙好了。"),
        )
        before = image_count(outbox("90003"))
        t_before = len(text_requests_since(0))
        emit("90003", "20024", "harness 画一只粉色青蛙")
        wait_new_images("90003", before, 1)
        with dash.lock:
            assert "size" not in dash.parsed[-1]["params"], dash.parsed[-1]["params"]
        wait_tool_contents(t_before, lambda blob: "自动推荐分辨率" in blob)
        wait_new_text("90003", [], lambda t: "粉青蛙好了" in t)

        # 12) Ambient：连续两次出图（幂等键隔离）+ 工具目录
        def ambient_tool(prompt):
            def step(body):
                tools = [t.get("function", {}).get("name") for t in body.get("tools", [])]
                return tool_step("image_generate", {"prompt": prompt}) if "image_generate" in tools else None

            return step

        set_plan(ambient_tool("橘猫插画"), final_step("画好啦"))
        before = image_count(outbox("90002"))
        emit("90002", "20030", "!搭话 画一张橘猫插画")
        wait_new_images("90002", before, 1)
        wait_new_text("90002", [], lambda t: "画好啦" in t)
        with text.lock:
            assert any(
                any(t.get("function", {}).get("name") == "image_generate" for t in r.get("tools", []))
                for r in text.requests
            )
        set_plan(ambient_tool("橘猫插画二"), final_step("又画好啦"))
        emit("90002", "20031", "!搭话 再画一张")
        wait_new_images("90002", before, 2, timeout=30)
        wait_new_text("90002", [], lambda t: "又画好啦" in t)

        # 13) 附件 10 MiB 存储边界
        storage_report = {}
        for label, width, height in [
            ("small", 600, 600),
            ("near_limit", 1700, 1950),
            ("over_limit", 1800, 2000),
        ]:
            data = noisy_png(width, height)
            src = upload_media(data)
            inbox_dir = root / "data/plugins/oai/inbox"
            before_inbox = {p.name: p.stat().st_size for p in inbox_dir.iterdir()} if inbox_dir.is_dir() else {}
            before = image_count(outbox("90001"))
            emit("90001", "20040", f'paint <img src="{src}"/> 图片大小测试{label} --size 512x512')
            wait_new_images("90001", before, 1, timeout=45)
            after_inbox = {p.name: p.stat().st_size for p in inbox_dir.iterdir()} if inbox_dir.is_dir() else {}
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

        # 全局不变量
        with dash.lock:
            invalid = list(dash.invalid)
        assert not invalid, f"invalid Qwen requests reached fake DashScope: {invalid[:3]}"
        leaked = [t for t in all_outbox_texts() if any(m in t for m in LEAK_MARKERS)]
        assert not leaked, f"tool process leaked to group: {leaked[:3]}"

        report.update(
            {
                "ok": True,
                "dashscope_calls": len(dash.requests),
                "text_calls": len(text.requests),
                "avatar_asset_hits": [h for h in assets.hits if h.startswith("/avatar-")][:5],
                "attachment_storage": storage_report,
            }
        )
        print(json.dumps(report, ensure_ascii=False))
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
