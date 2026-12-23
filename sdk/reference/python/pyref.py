#!/usr/bin/env python3
"""Acumen 3.0 跨语言协议参考插件（Python 标准库，无 Rust 依赖）。

实现 crates/proto 帧协议：4 字节大端长度 + UTF-8 JSON；握手、请求/响应并发、
取消、事件、日志、后台任务、双向服务调用、权限拒绝与优雅退出。
"""
import json
import os
import struct
import sys
import threading
import time

PLUGIN_ID = "pyref"
PLUGIN_VERSION = os.environ.get("ACUMEN2_PACKAGE_VERSION", "3.0.0")
FEATURE = PLUGIN_ID
MAX_FRAME = 1 << 20
write_lock = threading.Lock()
out = sys.stdout.buffer
inp = sys.stdin.buffer

running = True
config = {}
generation = 0
instance = {}
manifest_permissions = []

pending = {}
pending_lock = threading.Lock()
next_rpc_id = 1
inflight = {}
inflight_lock = threading.Lock()
last_notify = []


def write_frame(obj):
    data = json.dumps(obj, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    if len(data) > MAX_FRAME:
        raise ValueError("frame too large")
    with write_lock:
        out.write(struct.pack(">I", len(data)))
        out.write(data)
        out.flush()


def read_frame():
    head = inp.read(4)
    if len(head) < 4:
        return None
    (length,) = struct.unpack(">I", head)
    if length > MAX_FRAME:
        raise ValueError(f"frame too large: {length}")
    body = b""
    while len(body) < length:
        chunk = inp.read(length - len(body))
        if not chunk:
            return None
        body += chunk
    return json.loads(body.decode("utf-8"))


class RpcError(Exception):
    def __init__(self, error):
        self.error = error
        self.code = error.get("code", "error")
        self.message = error.get("message", "")
        super().__init__(f"{self.code}: {self.message}")


def host_request(method, params, timeout_ms=30000):
    global next_rpc_id
    with pending_lock:
        rid = next_rpc_id
        next_rpc_id += 1
        event = threading.Event()
        box = {"event": event, "value": None, "error": None}
        pending[rid] = box
    write_frame({"type": "request", "id": rid, "method": method, "params": params, "deadline_ms": timeout_ms})
    if not event.wait(timeout_ms / 1000.0):
        with pending_lock:
            pending.pop(rid, None)
        raise RpcError({"code": "timeout", "message": method, "retryable": True})
    if box["error"] is not None:
        raise RpcError(box["error"])
    return box["value"]


def host_call(token, method, params, timeout_ms=30000):
    body = dict(params or {})
    if token:
        body["token"] = token
    return host_request(method, body, timeout_ms)


def log(level, message):
    try:
        write_frame({"type": "log", "level": level, "message": message})
    except Exception:
        pass


def is_cancelled(rid):
    with inflight_lock:
        entry = inflight.get(rid)
        return bool(entry and entry.is_set())


def reply_text(token, text, op_id=None, reply_to=None):
    params = {"text": text}
    if reply_to:
        params["reply_to"] = reply_to
    if op_id:
        params["op_id"] = op_id
    return host_call(token, "send_message", params, 20000)


def handle_event(rid, token, event):
    cmd = event.get("command")
    if not cmd or cmd.get("name") != PLUGIN_ID:
        return {"action": "continue", "rewrite_text": None}
    args = (cmd.get("args") or "").strip()
    parts = args.split(None, 1)
    sub = parts[0] if parts else "help"
    rest = parts[1] if len(parts) > 1 else ""
    msg_id = event.get("message_id") or None
    if sub == "echo":
        reply_text(token, rest, reply_to=msg_id)
    elif sub == "slow":
        bits = rest.split(None, 1)
        ms = int(bits[0]) if bits and bits[0].isdigit() else 200
        tag = bits[1] if len(bits) > 1 else "slow"
        params = {
            "kind": "delayed",
            "payload": {"ms": ms, "tag": tag, "reply_to": msg_id},
            "deadline_ms": 60000,
            "max_attempts": 1,
            "priority": 1,
            "op_key": f"{FEATURE}:{tag}",
        }
        job = host_call(token, "job_submit", params)
        reply_text(token, f"ACCEPTED:{tag}:{job.get('job_id')}", reply_to=msg_id)
    elif sub == "pinghost":
        result = host_call(token, "service_call", {"service": "goref", "method": "ping", "params": {"from": FEATURE}})
        reply_text(token, "SERVICE:" + json.dumps(result, ensure_ascii=False, sort_keys=True), reply_to=msg_id)
    elif sub == "cross":
        try:
            host_call(token, "send_message", {"channel_id": "other-group", "text": "CROSS-SHOULD-NOT-SEND"})
            reply_text(token, "CROSS:unexpected_success", reply_to=msg_id)
        except RpcError as error:
            reply_text(token, "CROSS:" + error.code, reply_to=msg_id)
    elif sub == "denied":
        try:
            host_call(token, "http_get", {"url": "https://example.com", "max_bytes": 10})
            reply_text(token, "DENIED:unexpected_success", reply_to=msg_id)
        except RpcError as error:
            reply_text(token, f"DENIED:{error.code}", reply_to=msg_id)
    elif sub == "crash":
        log("error", "crashing on request")
        os._exit(7)
    elif sub == "dupjob":
        a = host_call(token, "job_submit", {"kind": "delayed", "payload": {"ms": 5, "tag": "dup"}, "dedupe_key": "dup-key", "max_attempts": 1})
        b = host_call(token, "job_submit", {"kind": "delayed", "payload": {"ms": 5, "tag": "dup"}, "dedupe_key": "dup-key", "max_attempts": 1})
        reply_text(token, f"DUP:{a.get('job_id')}:{b.get('job_id')}", reply_to=msg_id)
    elif sub == "flood":
        count = int(rest) if rest.isdigit() else 12
        ok_n, overloaded = 0, 0
        for i in range(count):
            try:
                host_call(token, "job_submit", {"kind": "delayed", "payload": {"ms": 500, "tag": f"f{i}"}, "op_key": f"{FEATURE}:flood:{i}", "max_attempts": 1})
                ok_n += 1
            except RpcError as error:
                if error.code == "overloaded":
                    overloaded += 1
                else:
                    raise
        reply_text(token, f"FLOOD:ok={ok_n},overloaded={overloaded}", reply_to=msg_id)
    else:
        reply_text(token, "PYREF: echo|slow|pinghost|cross|denied|crash|dupjob|flood", reply_to=msg_id)
    return {"action": "consume", "rewrite_text": None}


def handle_job(rid, token, job):
    payload = job.get("payload") or {}
    ms = int(payload.get("ms") or 100)
    tag = str(payload.get("tag") or "job")
    deadline = time.time() + ms / 1000.0
    while time.time() < deadline:
        if is_cancelled(rid):
            return None, {"code": "cancelled", "message": "job cancelled", "retryable": False}
        time.sleep(min(0.03, max(0.0, deadline - time.time())))
    if is_cancelled(rid):
        return None, {"code": "cancelled", "message": "job cancelled", "retryable": False}
    try:
        host_call(token, "send_message", {
            "text": f"JOB:{tag}:{job.get('id')}",
            "reply_to": payload.get("reply_to"),
            "op_id": f"{FEATURE}:job:{job.get('id')}",
        }, 20000)
    except RpcError as error:
        if error.code in ("job_cancelled", "job_expired", "stale_token"):
            return None, {"code": "cancelled", "message": error.message, "retryable": False}
        if error.code == "send_unknown":
            return {"tag": tag, "delivery": "unknown"}, None
        return None, {"code": "send_failed", "message": error.message, "retryable": True}
    return {"tag": tag, "job_id": job.get("id")}, None


def respond_ok(rid, result):
    try:
        write_frame({"type": "response", "id": rid, "ok": True, "result": result})
    except Exception:
        pass


def respond_err(rid, code, message, retryable=False):
    try:
        write_frame({"type": "response", "id": rid, "ok": False, "error": {"code": code, "message": message, "retryable": retryable}})
    except Exception:
        pass


def handle_request(rid, method, params, deadline_ms):
    global running
    token = params.get("token") or (params.get("event") or {}).get("token") or (params.get("job") or {}).get("token") or ""
    try:
        if method == "init":
            respond_ok(rid, {"ok": True})
        elif method == "self_test":
            respond_ok(rid, {"ok": True, "plugin_id": PLUGIN_ID, "pid": os.getpid()})
        elif method == "ping":
            respond_ok(rid, {"pong": True})
        elif method == "config_update":
            global config
            config = params.get("config") or {}
            respond_ok(rid, {"ok": True})
        elif method == "shutdown":
            respond_ok(rid, {"ok": True})
            running = False
        elif method == "handle_event":
            event = params.get("event") or params
            result = handle_event(rid, token, event)
            respond_ok(rid, {"result": result})
        elif method == "handle_job":
            job = params.get("job") or params
            result, error = handle_job(rid, token, job)
            if error:
                respond_err(rid, error["code"], error["message"], error.get("retryable", False))
            else:
                respond_ok(rid, {"ok": True, "result": result})
        elif method == "service_call":
            service = params.get("service") or ""
            inner_method = params.get("method") or ""
            if service == PLUGIN_ID and inner_method == "ping":
                respond_ok(rid, {"pong": PLUGIN_ID, "from": (params.get("params") or {}).get("from"), "generation": generation})
            else:
                respond_ok(rid, {"pong": FEATURE})
        elif method == "panel_get":
            respond_ok(rid, {"title": "PYREF"})
        elif method == "panel_action":
            respond_ok(rid, {"ok": True})
        elif method == "log":
            respond_ok(rid, {"ok": True})
        else:
            respond_err(rid, "unknown_method", f"unknown method {method}")
    except RpcError as error:
        respond_err(rid, error.code, error.message, error.error.get("retryable", False))
    except Exception as error:  # noqa: BLE001
        respond_err(rid, "plugin_error", str(error))
    finally:
        with inflight_lock:
            inflight.pop(rid, None)


def main():
    global generation, config, instance, manifest_permissions
    hello = read_frame()
    if not hello or hello.get("type") != "hello":
        sys.stderr.write("expected hello\n")
        return 1
    generation = hello.get("generation", 0)
    config = hello.get("config") or {}
    instance = hello.get("instance") or {}
    manifest_permissions = hello.get("permissions") or []
    write_frame({
        "type": "ready", "protocol": 2, "plugin_id": PLUGIN_ID, "plugin_version": PLUGIN_VERSION,
        "pid": os.getpid(), "commands": [PLUGIN_ID], "subscriptions": ["pipeline:message.created"],
        "config_ok": True, "config_error": None, "capabilities": ["events", "jobs"],
    })
    while running:
        try:
            frame = read_frame()
        except Exception as error:  # noqa: BLE001
            sys.stderr.write(f"read frame failed: {error}\n")
            break
        if frame is None:
            break
        kind = frame.get("type")
        if kind == "request":
            rid = frame.get("id")
            with inflight_lock:
                inflight[rid] = threading.Event()
            thread = threading.Thread(target=handle_request, args=(rid, frame.get("method"), frame.get("params") or {}, frame.get("deadline_ms", 30000)), daemon=True)
            thread.start()
        elif kind == "response":
            rid = frame.get("id")
            with pending_lock:
                box = pending.pop(rid, None)
            if box:
                if frame.get("ok"):
                    box["value"] = frame.get("result")
                else:
                    box["error"] = frame.get("error") or {"code": "error", "message": "plugin error"}
                box["event"].set()
        elif kind == "cancel":
            rid = frame.get("id")
            with inflight_lock:
                ev = inflight.get(rid)
                if ev:
                    ev.set()
            with pending_lock:
                box = pending.pop(rid, None)
            if box:
                box["error"] = {"code": "cancelled", "message": "cancelled by host"}
                box["event"].set()
        elif kind == "event":
            last_notify.append(frame.get("event"))
    return 0


if __name__ == "__main__":
    try:
        code = main()
    except Exception as exc:  # noqa: BLE001
        sys.stderr.write(f"fatal: {exc}\n")
        code = 1
    sys.exit(code)
