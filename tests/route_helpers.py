"""路由/规模验收共用小工具：探针清单、HTTP mock、轮询与进程清理。"""
import http.client
import json
import os
import signal
import socket
import subprocess
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
WORK = PREFIX / "tmp" / "ac3-route"
PROCS = []
HIT_KEYWORD = "HITMARK"


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(conn_factory, method, path, body=None, timeout=10):
    conn = conn_factory()
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    conn.request(method, path, body=data, headers=headers)
    r = conn.getresponse()
    raw = r.read()
    conn.close()
    text = raw.decode(errors="replace")
    try:
        return r.status, json.loads(text)
    except Exception:
        return r.status, text


def get_mock(port, path, timeout=5):
    return http_json(lambda: http.client.HTTPConnection("127.0.0.1", port, timeout=timeout), "GET", path)[1]


def post_mock(port, path, body=None, timeout=10):
    return http_json(lambda: http.client.HTTPConnection("127.0.0.1", port, timeout=timeout), "POST", path, body or {})[1]


def get_state(port, token):
    return http_json(lambda: http.client.HTTPConnection("127.0.0.1", port, timeout=10), "GET", f"/api/state?t={token}")[1]


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def probe_manifest(idx):
    feature = f"probe_{idx:03d}"
    command = f"pk{idx:03d}"
    if idx == 0:
        subs = [{"hook": "pipeline", "topics": ["message.created"], "priority": 90, "filter": {"command_only": True}}]
    elif idx == 1:
        subs = [{"hook": "pipeline", "topics": ["message.created"], "priority": 49, "filter": {"keywords_any": [HIT_KEYWORD]}}]
    else:
        subs = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]
    return {
        "manifest_version": 1, "id": feature, "version": "2.0.1",
        "display_name": feature, "summary": "路由验收探针", "tagline": "路由探针",
        "section": "system", "rank": 50, "keywords": [feature],
        "commands": [{"name": command, "aliases": [], "args": "<内容>", "note": "原样回显参数", "scope": "any", "prefix": True}],
        "help_text": "路由验收探针：收到本包命令后回显参数。",
        "protocol": {"min": 1, "max": 1},
        "platform": {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]},
        "permissions": ["send_message", "log"], "features": [feature], "requires": [],
        "config": [
            {"key": "enabled", "label": "启用", "kind": "bool", "default": True, "description": "启用探针"},
            {"key": "trace", "label": "调用留痕", "kind": "bool", "default": False, "description": "每次事件写 trace.log"},
            {"key": "sleep_ms", "label": "处理延迟", "kind": "int", "default": 0, "min": 0, "max": 5000, "description": "每次事件前延迟毫秒"},
            {"key": "reply", "label": "回显", "kind": "bool", "default": True, "description": "收到本包命令时回复参数"},
            {"key": "rewrite_from", "label": "改写触发", "kind": "string", "default": "", "description": "文本包含时改写"},
            {"key": "rewrite_to", "label": "改写结果", "kind": "string", "default": "", "description": "改写后的文本"},
            {"key": "queries", "label": "历史查询探针", "kind": "bool", "default": False, "description": "命令参数为 queries 时返回历史查询结果"},
        ],
        "subscriptions": subs, "panels": [], "resources": [],
        "entry": "bin/acumen-probe", "config_version": 1, "state_schema": 1,
        "release_notes": "路由验收探针包",
    }


class OutboxPoller:
    """按 offset 增量轮询 mock outbox，记录每个 marker 首次出现时间与重复次数。"""
    def __init__(self, port, groups, expected_markers):
        self.port = port; self.groups = list(groups); self.expected = set(expected_markers)
        self.seen_at = {}; self.counts = {}
        self.stop_ev = threading.Event(); self.threads = []
        self.conns = {}

    def _poll(self, group):
        offset = 0
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        while not self.stop_ev.is_set():
            try:
                conn.request("GET", f"/mock/outbox?channel_id={group}&offset={offset}")
                r = conn.getresponse(); raw = r.read()
                if r.status != 200:
                    time.sleep(0.002); continue
                data = json.loads(raw)
                items = data.get("outbox", [])
                if items:
                    now = time.monotonic()
                    for item in items:
                        content = item.get("content", "")
                        for marker in self.expected:
                            if marker in content:
                                self.counts[marker] = self.counts.get(marker, 0) + 1
                                if marker not in self.seen_at:
                                    self.seen_at[marker] = now
                    offset += len(items)
                if len(self.seen_at) >= len(self.expected):
                    break
            except Exception:
                try:
                    conn.close()
                except Exception:
                    pass
                conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
            time.sleep(0.001)
        try:
            conn.close()
        except Exception:
            pass

    def start(self):
        for g in self.groups:
            t = threading.Thread(target=self._poll, args=(g,), daemon=True)
            self.threads.append(t); t.start()

    def wait(self, timeout):
        end = time.time() + timeout
        for t in self.threads:
            t.join(timeout=max(0.1, end - time.time()))
        self.stop_ev.set()

    def stop(self):
        self.stop_ev.set()
        for t in self.threads:
            t.join(timeout=1)


def cleanup_all():
    for p in list(PROCS):
        if p.poll() is None:
            try: p.kill()
            except Exception: pass
    PROCS.clear()
