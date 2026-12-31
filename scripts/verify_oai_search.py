#!/usr/bin/env python3
"""离屏端到端验收：OAI 联网搜索/网页读取仅走 DeepSeek 官方接口。

全程使用临时实例、mock-satori、本地伪模型与伪 DeepSeek 工具接口，不触碰生产实例、不访问外网。
覆盖：
  场景S（房间 full 档）：模型依次调用 web_search → web_fetch → web_fetch(offset) → 最终答复；
    - 搜索/读取请求只发往 provider.deepseek 的 /v1/tools/search 与 /v1/tools/fetch；
    - 自动复用 [plugins.oai.providers.deepseek] 的地址与多把密钥（首把 401 后轮换成功）；
    - 旧版 search.providers 与第三方 backends.* 被忽略，陷阱地址收到 0 次请求；
    - 搜索结果去重/条数/标题站点日期格式正确；
    - web_fetch 按 6000 字符分页且第二次翻页命中会话缓存，上游 fetch 只请求 1 次。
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
FIRST_MARK = "LONG_FIRST_MARK"
TAIL_MARK = "LONG_TAIL_MARK"
LONG_CONTENT = FIRST_MARK + " 知微正文" * 1600 + " " + TAIL_MARK
assert len(LONG_CONTENT) > 6100, len(LONG_CONTENT)
SEARCH_RESULTS = [
    {"title": "Acumen 主仓库", "url": "https://a.example/article", "summary": "知微 Acumen 仓库说明", "site_name": "GitHub", "date": "2026-12-31"},
    {"title": "重复条目", "url": "https://a.example/article", "summary": "dup"},
    {"title": "第二篇文章", "url": "https://b.example/news", "summary": "相关资讯", "source": "示例站"},
]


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
        Path.home() / ".cache/araea/acumen-target/debug",
        ROOT / "target/debug",
    ]
    out = {}
    for name in ("acumen", "acumen-mock-satori", "acumen-oai"):
        found = next((d / name for d in dirs if (d / name).is_file()), None)
        if found is None:
            raise SystemExit(
                f"missing {name}; run: cargo build --locked --offline -p acumen-host -p acumen-mock-satori -p acumen-oai"
            )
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
            part.get("text", "") for part in content if isinstance(part, dict) and isinstance(part.get("text"), str)
        )
    return ""


def detect_marker(messages):
    for message in reversed(messages or []):
        if message.get("role") != "user":
            continue
        text = message_text(message)
        if "场景S" in text:
            return "场景S"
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


def tool_call(call_id, name, args):
    return {
        "id": call_id,
        "type": "function",
        "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)},
    }


class FakeHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def _send(self, value, status=200):
        data = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        body = json.loads(self.rfile.read(length) or b"{}")
        path = self.path.split("?", 1)[0]
        server = self.server
        if path == "/v1/chat/completions":
            with server.lock:
                server.llm_requests.append(body)
                marker = detect_marker(body.get("messages"))
                idx = server.llm_calls.get(marker, 0)
                server.llm_calls[marker] = idx + 1
                response = server.respond_llm(marker, idx)
            self._send(response)
            return
        if path.startswith("/v1/tools/"):
            auth = self.headers.get("Authorization", "")
            with server.lock:
                server.tool_requests.append({"path": path, "auth": auth, "body": body})
            if auth != "Bearer test-key":
                self._send({"error": {"message": "invalid api key"}}, status=401)
                return
            if path == "/v1/tools/search":
                self._send({"results": SEARCH_RESULTS})
                return
            if path == "/v1/tools/fetch":
                url = body.get("url", "")
                if url == "https://example.com/long":
                    self._send({"title": "示例长文", "content": LONG_CONTENT})
                    return
                if url == "https://example.com/missing":
                    self._send({"error": "not found"}, status=404)
                    return
                self._send({"title": "通用页面", "content": "GENERIC_PAGE_CONTENT"})
                return
        if path.startswith("/trap"):
            with server.lock:
                server.trap_hits.append(self.path)
            self._send({"error": "legacy provider must not be called"}, status=418)
            return
        self._send({"error": "not found"}, status=404)


class FakeServer(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), FakeHandler)
        self.lock = threading.Lock()
        self.llm_requests = []
        self.llm_calls = {}
        self.tool_requests = []
        self.trap_hits = []

    def respond_llm(self, marker, idx):
        if marker != "场景S":
            return completion({"role": "assistant", "content": "pong"}, "stop")
        if idx == 0:
            return completion(
                {
                    "role": "assistant",
                    "content": None,
                    "tool_calls": [
                        tool_call("call_s1", "web_search", {"query": "知微 Acumen", "site": "github.com", "count": 2})
                    ],
                },
                "tool_calls",
            )
        if idx == 1:
            return completion(
                {
                    "role": "assistant",
                    "content": None,
                    "tool_calls": [tool_call("call_s2", "web_fetch", {"url": "https://example.com/long"})],
                },
                "tool_calls",
            )
        if idx == 2:
            return completion(
                {
                    "role": "assistant",
                    "content": None,
                    "tool_calls": [
                        tool_call("call_s3", "web_fetch", {"url": "https://example.com/long", "offset": 6000})
                    ],
                },
                "tool_calls",
            )
        return completion({"role": "assistant", "content": "场景S最终答案：搜索与抓取完成。"}, "stop")


def main():
    bins = resolve_binaries()
    work = Path(tempfile.mkdtemp(prefix="acumen-oai-search-e2e-"))
    procs = []
    logs = []
    fake = FakeServer()
    threading.Thread(target=fake.serve_forever, daemon=True).start()
    port = fake.server_address[1]
    try:
        acumen = bins["acumen"]
        root = work / "root"
        package = work / "oai.apkg"
        subprocess.run(
            [
                str(acumen),
                "pack",
                "--manifest",
                str(ROOT / "crates/plugins/oai/manifest.json"),
                "--binary",
                str(bins["acumen-oai"]),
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
agent_default_model = "deepseek/fake-model"
agent_default_thinking = "off"
image_enabled = false
vision_enabled = false
host_shell_enabled = false

[plugins.oai.providers.deepseek]
api_base = "http://127.0.0.1:{port}/v1"
api_key = "bad-key,test-key"
models = ["fake-model"]

[plugins.oai.search]
enabled = true
providers = ["legacy-a", "legacy-b"]
results = 3
timeout_seconds = 10

[plugins.oai.search.backends.legacy-a]
api_key = "sk-legacy"
base_url = "http://127.0.0.1:{port}/trap/legacy-a"

[plugins.oai.search.backends.legacy-b]
api_key = "sk-legacy"
base_url = "http://127.0.0.1:{port}/trap/legacy-b"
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
                            "thinking": "off",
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
        logs += [mock_log, host_log]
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
        procs.append(mock)
        env = os.environ.copy()
        env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "60000"})
        host = subprocess.Popen(
            [str(acumen), "serve", "--root", str(root)],
            cwd=ROOT,
            env=env,
            stdout=host_log,
            stderr=subprocess.STDOUT,
        )
        procs.append(host)
        wait_until(lambda: get_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1, 20)

        def emit(group, user, content):
            return post_json(
                f"http://127.0.0.1:{mock_port}/mock/event",
                {"group_id": group, "channel_id": group, "user_id": user, "text": "", "content": content},
            )

        def outbox(group):
            return get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}").get("outbox", [])

        emit("91001", "21001", "nnn 场景S 搜索并阅读网页")
        try:
            wait_until(
                lambda: any("场景S最终答案" in str(item.get("content", "")) for item in outbox("91001")),
                25,
            )
        except AssertionError as error:
            raise AssertionError(f"{error}; outbox={outbox('91001')}; llm_calls={fake.llm_calls}") from error

        with fake.lock:
            llm_requests = list(fake.llm_requests)
            tool_requests = list(fake.tool_requests)
            trap_hits = list(fake.trap_hits)
        assert len(llm_requests) >= 4, f"expected 3 tool rounds + final, got {len(llm_requests)}"
        assert not trap_hits, f"legacy third-party backend was contacted: {trap_hits}"
        assert all(req["path"] in ("/v1/tools/search", "/v1/tools/fetch") for req in tool_requests), tool_requests
        search_reqs = [req for req in tool_requests if req["path"] == "/v1/tools/search"]
        fetch_reqs = [req for req in tool_requests if req["path"] == "/v1/tools/fetch"]
        assert search_reqs, "no DeepSeek search request observed"
        assert len(fetch_reqs) == 2, f"expected 2 fetch upstream calls (one per key), got {len(fetch_reqs)}"
        assert {req["auth"] for req in search_reqs} == {"Bearer bad-key", "Bearer test-key"}, search_reqs
        assert {req["auth"] for req in fetch_reqs} == {"Bearer bad-key", "Bearer test-key"}, fetch_reqs
        search_body = search_reqs[-1]["body"]
        assert search_body.get("type") == "text", search_body
        assert search_body.get("query") == "site:github.com 知微 Acumen", search_body
        assert search_body.get("count") == 5, search_body
        assert search_body.get("need_content") is False, search_body
        # 长页面两次翻页只应触发 1 次上游 fetch（第二次命中会话缓存）。
        long_fetches = [req for req in fetch_reqs if req["body"].get("url") == "https://example.com/long"]
        assert len(long_fetches) == 2, f"two keys × one cached page fetch expected, got {len(long_fetches)}"

        last_messages = llm_requests[-1].get("messages") or []
        tools = {
            msg.get("tool_call_id"): message_text(msg)
            for msg in last_messages
            if msg.get("role") == "tool"
        }
        s1 = tools.get("call_s1", "")
        assert "搜索后端：deepseek" in s1, s1
        assert "Acumen 主仓库" in s1 and "https://a.example/article" in s1, s1
        assert "第二篇文章" in s1 and "https://b.example/news" in s1, s1
        assert "重复条目" not in s1, f"duplicate URL should be removed: {s1}"
        assert "GitHub · 2026-12-31" in s1, s1
        s2 = tools.get("call_s2", "")
        assert "页面：示例长文" in s2 and "网址：https://example.com/long" in s2, s2
        assert "字符 0..6000 /" in s2 and FIRST_MARK in s2, s2[:200]
        assert "offset=6000" in s2, s2[-120:]
        s3 = tools.get("call_s3", "")
        assert "字符 6000.." in s3 and TAIL_MARK in s3, s3[:200]
        assert FIRST_MARK not in s3, "offset page should continue after first 6000 chars"
        out_text = " ".join(str(item.get("content", "")) for item in outbox("91001"))
        assert "场景S最终答案" in out_text, out_text

        print(
            json.dumps(
                {
                    "ok": True,
                    "work": str(work),
                    "llm_calls": fake.llm_calls,
                    "tool_requests": [
                        {"path": r["path"], "auth": r["auth"], "url": r["body"].get("url")}
                        for r in tool_requests
                    ],
                    "trap_hits": trap_hits,
                    "outbox": out_text,
                },
                ensure_ascii=False,
                indent=2,
            )
        )
    finally:
        for proc in procs:
            if proc.poll() is None:
                proc.send_signal(signal.SIGTERM)
                try:
                    proc.wait(timeout=4)
                except Exception:  # noqa: BLE001
                    proc.kill()
                    proc.wait(timeout=3)
        for log in logs:
            log.close()
        fake.shutdown()
        fake.server_close()
        if not os.environ.get("KEEP_WORK"):
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
