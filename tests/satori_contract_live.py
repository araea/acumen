#!/usr/bin/env python3
"""Run the satori-link v1 contract against two real mock-satori processes.

The test deliberately uses only the public HTTP and WebSocket surfaces.  It does not import
mock implementation details, so a change in the adapter boundary is visible as a failed check.
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import importlib.util
import json
import os
import random
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any


ROOT = Path(__file__).resolve().parents[1]
CONTRACT = ROOT / "contracts" / "satori-link" / "v1"
SCHEMA = json.loads((CONTRACT / "schema.json").read_text())
_VALIDATE_SPEC = importlib.util.spec_from_file_location("satori_contract_validate", CONTRACT / "validate.py")
contract_validate = importlib.util.module_from_spec(_VALIDATE_SPEC)
_VALIDATE_SPEC.loader.exec_module(contract_validate)
ALLOWED_ENVELOPE_KEYS = {
    "contract",
    "kind",
    "layer",
    "session",
    "sequence",
    "timestamp_ms",
    "event_id",
    "idempotency_key",
    "payload",
    "error",
    "diagnostic_ref",
}


class CheckFailure(RuntimeError):
    pass


def check(condition: bool, message: str) -> None:
    if not condition:
        raise CheckFailure(message)


def canonical_envelope(value: dict[str, Any]) -> dict[str, Any]:
    return {key: value[key] for key in ALLOWED_ENVELOPE_KEYS if key in value}


def validate_envelope(value: dict[str, Any], validator: Any) -> None:
    validator.validate(canonical_envelope(value))


def validate_error_object(error: dict[str, Any], label: str) -> None:
    problems = contract_validate.validate_error_object(error, SCHEMA)
    check(not problems, f"{label} error violates contract: {'; '.join(problems)}")


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def read_exact(sock: socket.socket, size: int) -> bytes:
    chunks: list[bytes] = []
    remaining = size
    while remaining:
        chunk = sock.recv(remaining)
        if not chunk:
            raise EOFError("websocket closed while reading a frame")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


class RawWebSocket:
    """Small RFC 6455 client for the mock's text frames, with no third-party dependency."""

    def __init__(self, host: str, port: int, path: str = "/v1/events") -> None:
        self.sock = socket.create_connection((host, port), timeout=3)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        request = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {host}:{port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n"
        ).encode("ascii")
        self.sock.sendall(request)
        headers = b""
        while b"\r\n\r\n" not in headers:
            headers += self.sock.recv(4096)
            if len(headers) > 16384:
                raise RuntimeError("oversized websocket handshake")
        check(headers.startswith(b"HTTP/1.1 101"), f"websocket handshake failed: {headers[:120]!r}")

    def send(self, value: dict[str, Any]) -> None:
        payload = json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        mask = os.urandom(4)
        masked = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
        size = len(payload)
        if size < 126:
            header = bytes((0x81, 0x80 | size))
        elif size < 65536:
            header = bytes((0x81, 0x80 | 126)) + size.to_bytes(2, "big")
        else:
            header = bytes((0x81, 0x80 | 127)) + size.to_bytes(8, "big")
        self.sock.sendall(header + mask + masked)

    def recv(self, timeout: float = 3.0) -> dict[str, Any]:
        self.sock.settimeout(timeout)
        while True:
            first, second = read_exact(self.sock, 2)
            opcode = first & 0x0F
            size = second & 0x7F
            if size == 126:
                size = int.from_bytes(read_exact(self.sock, 2), "big")
            elif size == 127:
                size = int.from_bytes(read_exact(self.sock, 8), "big")
            payload = read_exact(self.sock, size)
            if second & 0x80:
                mask = payload[:4]
                payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload[4:]))
            if opcode == 0x9:
                self._control(0xA, payload)
                continue
            if opcode == 0x8:
                raise EOFError("websocket close frame")
            if opcode != 0x1:
                continue
            return json.loads(payload.decode("utf-8"))

    def _control(self, opcode: int, payload: bytes) -> None:
        mask = os.urandom(4)
        masked = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
        self.sock.sendall(bytes((0x80 | opcode, 0x80 | len(payload))) + mask + masked)

    def close(self) -> None:
        try:
            self._control(0x8, b"\x03\xe8")
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass


class MockProcess:
    def __init__(self, binary: Path, platform: str, adapter: str, self_id: str, epoch: int, port: int) -> None:
        self.port = port
        self.base = f"http://127.0.0.1:{port}"
        self.proc = subprocess.Popen(
            [
                str(binary),
                "--listen",
                f"127.0.0.1:{port}",
                "--platform",
                platform,
                "--adapter",
                adapter,
                "--self-id",
                self_id,
                "--token",
                "live-token",
                "--session-epoch",
                str(epoch),
            ],
            cwd=ROOT,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )

    def stop(self) -> None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait(timeout=3)


def http_call(base: str, method: str, path: str, body: bytes | None = None, headers: dict[str, str] | None = None, timeout: float = 5.0) -> tuple[int, dict[str, Any] | str]:
    request = urllib.request.Request(
        base + path,
        data=body,
        method=method,
        headers={"Content-Type": "application/json", **(headers or {})},
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            raw = response.read()
            status = response.status
    except urllib.error.HTTPError as error:
        raw = error.read()
        status = error.code
    text = raw.decode("utf-8", errors="replace")
    try:
        return status, json.loads(text)
    except json.JSONDecodeError:
        return status, text


def json_call(base: str, method: str, path: str, value: dict[str, Any], timeout: float = 5.0) -> tuple[int, dict[str, Any] | str]:
    return http_call(base, method, path, json.dumps(value, ensure_ascii=False).encode("utf-8"), timeout=timeout)


def multipart_upload(base: str, content: bytes, filename: str, mime: str) -> tuple[int, dict[str, Any] | str]:
    boundary = f"----acumen-contract-{random.randrange(1 << 48):012x}"
    body = (
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{filename}"\r\n'
        f"Content-Type: {mime}\r\n\r\n"
    ).encode() + content + f"\r\n--{boundary}--\r\n".encode()
    return http_call(
        base,
        "POST",
        "/v1/upload.create",
        body,
        headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
    )


def wait_health(mock: MockProcess) -> None:
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if mock.proc.poll() is not None:
            detail = mock.proc.stderr.read().decode(errors="replace") if mock.proc.stderr else ""
            raise RuntimeError(f"mock exited early: {detail[-1000:]}")
        try:
            status, body = http_call(mock.base, "GET", "/health", timeout=0.5)
            if status == 200 and isinstance(body, dict) and body.get("ok") is True:
                return
        except OSError:
            pass
        time.sleep(0.05)
    raise RuntimeError("mock did not become healthy")


def read_event(ws: RawWebSocket) -> dict[str, Any]:
    for _ in range(8):
        frame = ws.recv()
        if frame.get("op") == 0:
            body = frame.get("body")
            if isinstance(body, dict):
                return body
    raise CheckFailure("did not receive an event frame")


def send_text_image_file(mock: MockProcess, channel_id: str, validator: Any) -> None:
    status, image = multipart_upload(mock.base, b"\x89PNG\r\ncontract", "photo.png", "image/png")
    check(status == 200 and isinstance(image, dict) and isinstance(image.get("file"), str), f"image upload failed: {status} {image}")
    status, file_ref = multipart_upload(mock.base, b"contract file", "report.txt", "text/plain")
    check(status == 200 and isinstance(file_ref, dict) and isinstance(file_ref.get("file"), str), f"file upload failed: {status} {file_ref}")
    idem = f"live:{mock.port}:send-1"
    content = f'contract text <img src="{image["file"]}" alt="photo"/><file src="{file_ref["file"]}" title="report.txt"/>'
    status, receipt = json_call(
        mock.base,
        "POST",
        "/v1/message.create",
        {"channel_id": channel_id, "message_type": "group", "content": content, "idempotency_key": idem},
    )
    check(status == 200 and isinstance(receipt, list) and receipt, f"mixed send failed: {status} {receipt}")
    status, outbox = http_call(mock.base, "GET", "/mock/outbox")
    check(status == 200 and isinstance(outbox, dict) and outbox.get("outbox"), f"outbox missing mixed send: {outbox}")
    params = outbox["outbox"][-1].get("params", {})
    check(params.get("idempotency_key") == idem, f"idempotency key not preserved: {params}")
    check("<img" in params.get("content", "") and "<file" in params.get("content", ""), "media elements were not sent")
    media_fixture = json.loads((CONTRACT / "fixtures" / "event-media.json").read_text())
    validate_envelope(media_fixture, validator)


def exercise(mock: MockProcess, platform: str, validator: Any) -> dict[str, Any]:
    base = mock.base
    status, ready_http = http_call(base, "GET", "/mock/contract/ready")
    check(status == 200 and isinstance(ready_http, dict), f"ready endpoint failed: {status} {ready_http}")
    validate_envelope(ready_http, validator)
    ready_payload = ready_http["payload"]
    capability_envelope = {
        "contract": "satori-link/v1",
        "kind": "capability",
        "layer": "standard",
        "session": ready_http["session"],
        "sequence": 0,
        "timestamp_ms": ready_http["timestamp_ms"],
        "payload": ready_payload["capabilities"],
    }
    validate_envelope(capability_envelope, validator)
    check(ready_payload["logins"][0]["adapter"] in {"satori-wx", "satori-qq"}, "login adapter missing")
    check("limits" in ready_payload["capabilities"], "capability limits missing")

    ws = RawWebSocket("127.0.0.1", mock.port)
    ws.send({"op": 3, "body": {"token": "live-token"}})
    ready_frame = ws.recv()
    check(ready_frame.get("op") == 4 and isinstance(ready_frame.get("body"), dict), f"first websocket frame is not READY: {ready_frame}")
    ws_ready = ready_frame["body"]
    validate_envelope(ws_ready, validator)
    check(ws_ready["payload"]["ready"] is True, "READY payload is not ready=true")

    status, first = json_call(base, "POST", "/mock/event", {"text": "first live event", "user_id": "live-user"})
    check(status == 200 and isinstance(first, dict), f"first event injection failed: {status} {first}")
    event_a = read_event(ws)
    validate_envelope(event_a, validator)
    seq_a = int(event_a["sequence"])
    session_id = event_a["session"]["id"]
    ws.close()
    status, second = json_call(base, "POST", "/mock/event", {"text": "second live event", "user_id": "live-user"})
    check(status == 200 and isinstance(second, dict), f"second event injection failed: {status} {second}")
    seq_b = int(second["sn"])
    check(seq_b > seq_a, "event sequence did not increase")
    ws = RawWebSocket("127.0.0.1", mock.port)
    ws.send({"op": 3, "body": {"token": "live-token", "resume_after": seq_a}})
    resume_ready = ws.recv()
    check(resume_ready.get("op") == 4 and resume_ready["body"].get("resume", {}).get("after_sequence") == seq_a, "resume cursor was not acknowledged")
    replayed = read_event(ws)
    validate_envelope(replayed, validator)
    check(int(replayed["sequence"]) == seq_b and replayed["payload"]["message"]["elements"][0]["data"]["text"] == "second live event", f"wrong replay event: {replayed}")
    ws.close()

    channel = "wxid_friend" if platform == "wechat" else "group-1"
    send_text_image_file(mock, channel, validator)

    status, _ = json_call(base, "POST", "/mock/fault", {"mode": "partial", "count": 1})
    check(status == 200, "could not set partial receipt fault")
    partial_idem = f"live:{mock.port}:partial"
    status, partial = json_call(
        base,
        "POST",
        "/v1/message.create",
        {"channel_id": channel, "content": "partial live send", "idempotency_key": partial_idem},
    )
    check(status == 200 and isinstance(partial, dict), f"partial send envelope failed: {status} {partial}")
    validate_envelope(partial, validator)
    receipt = partial.get("payload")
    check(isinstance(receipt, dict), f"partial receipt payload missing: {partial}")
    problems = contract_validate.validate_ref(receipt, SCHEMA, "#/$defs/send_receipt")
    check(not problems, f"partial receipt violates schema: {'; '.join(problems)}")
    check(
        receipt.get("status") == "partial"
        and receipt.get("sent_count", 0) < receipt.get("requested_count", 0)
        and receipt.get("idempotency_key") == partial_idem,
        f"partial receipt semantics mismatch: {receipt}",
    )

    status, _ = json_call(base, "POST", "/mock/fault", {"mode": "slow_record", "count": 1, "delay_ms": 300})
    check(status == 200, "could not set slow send fault")
    pending: dict[str, Any] = {}

    def slow_send() -> None:
        pending["result"] = json_call(base, "POST", "/v1/message.create", {"channel_id": channel, "content": "slow live send"}, timeout=2)

    worker = threading.Thread(target=slow_send)
    worker.start()
    time.sleep(0.04)
    started = time.monotonic()
    control_status, control = http_call(base, "GET", "/mock/state", timeout=0.5)
    control_elapsed = time.monotonic() - started
    worker.join(timeout=2)
    check(control_status == 200 and isinstance(control, dict), f"control request failed during slow send: {control_status} {control}")
    check(control_elapsed < 0.15, f"slow send blocked control plane: {control_elapsed:.3f}s")
    check("result" in pending, "slow send did not finish")

    status, _ = json_call(base, "POST", "/mock/fault", {"mode": "upload_too_large", "count": 1})
    check(status == 200, "could not set upload limit fault")
    status, too_large = multipart_upload(base, b"too large", "too-large.bin", "application/octet-stream")
    check(status == 413 and isinstance(too_large, dict), f"oversized upload status mismatch: {status} {too_large}")
    validate_error_object(too_large, "oversized upload")
    check(too_large.get("category") == "invalid_target" and too_large.get("retry_class") == "never", f"oversized upload error mismatch: {too_large}")

    status, unsupported = json_call(base, "POST", "/v1/reaction.clear", {})
    check(status == 404 and isinstance(unsupported, dict), f"unsupported method status mismatch: {status} {unsupported}")
    validate_error_object(unsupported, "unsupported method")
    check(unsupported.get("category") == "unsupported" and unsupported.get("retry_class") == "never", f"unsupported error mismatch: {unsupported}")

    status, _ = json_call(base, "POST", "/mock/fault", {"mode": "ambiguous_hint", "count": 1})
    check(status == 200, "could not set uncertain receipt fault")
    status, unknown = json_call(base, "POST", "/v1/message.create", {"channel_id": channel, "content": "uncertain live send"})
    check(status == 500 and isinstance(unknown, dict), f"uncertain send status mismatch: {status} {unknown}")
    validate_error_object(unknown, "uncertain send")
    check(unknown.get("category") == "outcome_unknown" and unknown.get("retry_class") == "unknown_outcome", f"uncertain error mismatch: {unknown}")
    check(isinstance(unknown.get("diagnostic_ref"), str) and unknown["diagnostic_ref"], "uncertain send lacks diagnostic reference")

    fixtures = ["response-partial.json", "response-unknown.json", "error-categories.json", "pagination.json"]
    for fixture in fixtures:
        value = json.loads((CONTRACT / "fixtures" / fixture).read_text())
        if isinstance(value, dict):
            validate_envelope(value, validator)
        elif isinstance(value, list):
            for error in value:
                validate_error_object(error, f"fixture {fixture}")
    return {
        "adapter": ready_payload["logins"][0]["adapter"],
        "session_id": session_id,
        "epoch": ready_http["session"]["epoch"],
        "replay": [seq_a, seq_b],
        "control_plane_seconds": round(control_elapsed, 4),
        "checks": 18,
    }


def run_adapter(binary: Path, platform: str, adapter: str, self_id: str, validator: Any) -> dict[str, Any]:
    port = free_port()
    mock = MockProcess(binary, platform, adapter, self_id, 1, port)
    try:
        wait_health(mock)
        result = exercise(mock, platform, validator)
        old_session = result["session_id"]
        mock.stop()
        mock = MockProcess(binary, platform, adapter, self_id, 2, port)
        wait_health(mock)
        status, ready = http_call(mock.base, "GET", "/mock/contract/ready")
        check(status == 200 and isinstance(ready, dict), f"restart READY failed: {status} {ready}")
        check(ready["session"]["epoch"] == 2 and ready["session"]["id"] != old_session, "session epoch or id was reused after restart")
        result["restart_epoch"] = ready["session"]["epoch"]
        return result
    finally:
        mock.stop()


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default=str(Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target" / "debug"))) / "acumen-mock-satori"))
    args = parser.parse_args()
    binary = Path(args.binary)
    if not binary.exists():
        build = subprocess.run(["cargo", "build", "--locked", "--offline", "-p", "acumen-mock-satori"], cwd=ROOT)
        if build.returncode:
            return build.returncode
    try:
        import jsonschema

        validator = jsonschema.Draft202012Validator(SCHEMA)
    except Exception as error:
        print(f"live smoke requires jsonschema: {error}", file=sys.stderr)
        return 2
    results: list[dict[str, Any]] = []
    try:
        results.append(run_adapter(binary, "wechat", "satori-wx", "wxid_bot", validator))
        results.append(run_adapter(binary, "red", "satori-qq", "10001", validator))
    except Exception as error:
        print(json.dumps({"contract": "satori-link/v1", "ok": False, "error": str(error)}, ensure_ascii=False, indent=2), file=sys.stderr)
        return 1
    print(json.dumps({"contract": "satori-link/v1", "ok": True, "adapters": results}, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
