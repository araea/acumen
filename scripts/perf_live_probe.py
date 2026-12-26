#!/usr/bin/env python3
"""Measure host-facing latency and streaming media RSS with the deterministic mock adapter.

The probe uses a local adapter, the probe plugin, and a temporary instance.  It measures the
host pipeline and control plane without making claims about a real platform kernel.  Host RSS is
sampled while a 32 MiB file flows through the streaming upload path; the mock fixture buffers the
body in memory, so its own RSS is reported separately and never confused with host memory.
"""
from __future__ import annotations

import json
import os
import shutil
import signal
import socket
import subprocess
import threading
import time
from pathlib import Path
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
CACHE_ROOT = Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
HOST = Path(os.environ.get("ACUMEN_HOST_BIN", CACHE_ROOT / "acumen-target/release/acumen"))
MOCK = Path(os.environ.get("ACUMEN_MOCK_BIN", CACHE_ROOT / "acumen-target/debug/acumen-mock-satori"))
PROBE = Path(os.environ.get("ACUMEN_PROBE_BIN", CACHE_ROOT / "acumen-target/debug/acumen-probe"))
OUT = Path(os.environ.get("ACUMEN_LIVE_PERF_OUT", ROOT / "docs/performance/live-mock.json"))
WORK = CACHE_ROOT / "perf-live"
MEDIA_BYTES = int(os.environ.get("ACUMEN_LIVE_MEDIA_BYTES", str(32 * 1024 * 1024)))


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def http_json(url: str, body: object | None = None, timeout: float = 5.0) -> object:
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urlopen(req, timeout=timeout) as response:
        return json.loads(response.read().decode())


def wait_until(predicate, timeout: float = 15.0, interval: float = 0.01):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(interval)
    return None


def rss_kb(pid: int) -> int | None:
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1])
    except (OSError, ValueError):
        return None
    return None


def probe_manifest() -> dict:
    base = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text(encoding="utf-8"))
    base.update(
        {
            "id": "perf_probe",
            "version": "1.0.0",
            "display_name": "性能探针",
            "summary": "Streaming upload and event pipeline probe",
            "tagline": "性能探针",
            "permissions": ["send_message", "send_file", "log"],
            "features": ["perf_probe"],
            "commands": [
                {
                    "name": "echo",
                    "aliases": [],
                    "args": "<内容>",
                    "note": "原样回显参数",
                    "scope": "any",
                    "prefix": True,
                },
                {
                    "name": "upload",
                    "aliases": [],
                    "args": "",
                    "note": "上传探针文件并返回媒体句柄",
                    "scope": "any",
                    "prefix": True,
                },
            ],
            "entry": "bin/acumen-probe",
            "config": [
                {
                    "key": "enabled",
                    "label": "启用",
                    "kind": "bool",
                    "default": True,
                    "description": "接受探针指令",
                },
                {
                    "key": "upload_path",
                    "label": "上传测试文件",
                    "kind": "string",
                    "default": "",
                    "description": "插件数据目录内的相对路径",
                },
            ],
        }
    )
    return base


def main() -> int:
    for binary in (HOST, MOCK, PROBE):
        if not binary.is_file():
            raise SystemExit(f"missing {binary}; run scripts/araea test e2e first")
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    root = WORK / "root"
    manifest_path = WORK / "perf_probe.json"
    manifest_path.write_text(json.dumps(probe_manifest(), ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    package = WORK / "perf_probe.apkg"
    subprocess.run(
        [
            str(HOST),
            "pack",
            "--manifest",
            str(manifest_path),
            "--binary",
            str(PROBE),
            "--out",
            str(package),
        ],
        cwd=ROOT,
        check=True,
        stdout=subprocess.DEVNULL,
    )
    subprocess.run([str(HOST), "init", "--root", str(root)], cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
    subprocess.run([str(HOST), "install", str(package), "--root", str(root)], cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
    upload_dir = root / "data/plugins/perf_probe/media"
    upload_dir.mkdir(parents=True, exist_ok=True)
    upload_file = upload_dir / "upload.bin"
    with upload_file.open("wb") as handle:
        chunk = bytes(range(256)) * 256
        remaining = MEDIA_BYTES
        while remaining > 0:
            piece = chunk[: min(len(chunk), remaining)]
            handle.write(piece)
            remaining -= len(piece)

    mock_port, console_port = free_port(), free_port()
    (root / "config.toml").write_text(
        f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[plugins.perf_probe]
enabled = true
upload_path = "media/upload.bin"

[console]
enabled = true
port = {console_port}
''',
        encoding="utf-8",
    )
    mock_log = (WORK / "mock.log").open("wb")
    host_log = (WORK / "host.log").open("wb")
    mock = subprocess.Popen(
        [str(MOCK), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"],
        cwd=ROOT,
        stdout=mock_log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    )
    host = subprocess.Popen(
        [str(HOST), "serve", "--root", str(root)],
        cwd=ROOT,
        stdout=host_log,
        stderr=subprocess.STDOUT,
        start_new_session=True,
        env={**os.environ, "ACUMEN_ALLOW_PRIVATE_HTTP": "1"},
    )

    def stop(proc: subprocess.Popen):
        if proc.poll() is None:
            proc.send_signal(signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()

    try:
        token_file = root / "state/console-token"
        if not wait_until(lambda: token_file.is_file() and token_file.read_text().strip(), 20):
            raise RuntimeError("console token was not created")
        token = token_file.read_text().strip()
        state_url = f"http://127.0.0.1:{console_port}/api/state?t={token}"
        if not wait_until(lambda: http_json(state_url).get("host", {}).get("pid"), 20):
            raise RuntimeError("host did not become READY")
        if not wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1, 20):
            raise RuntimeError("mock adapter did not identify")

        def outbox(channel: str) -> list[dict]:
            result = http_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={channel}")
            return result.get("outbox", [])

        def emit(channel: str, text: str) -> None:
            http_json(
                f"http://127.0.0.1:{mock_port}/mock/event",
                {"group_id": channel, "channel_id": channel, "user_id": "u1", "text": text},
            )

        def wait_text(channel: str, text: str, timeout: float = 10.0) -> bool:
            return bool(wait_until(lambda: any(item.get("content") == text for item in outbox(channel)), timeout))

        emit("warmup", "!echo warmup")
        if not wait_text("warmup", "warmup", 10):
            raise RuntimeError("probe plugin did not answer warmup")

        event_reply = f"LIVE-{time.time_ns()}"
        event_text = f"!echo {event_reply}"
        event_channel = "event-latency"
        start = time.perf_counter()
        emit(event_channel, event_text)
        event_ok = wait_text(event_channel, event_reply, 10)
        event_latency_ms = (time.perf_counter() - start) * 1000 if event_ok else None

        count = 32
        throughput_start = time.perf_counter()
        for i in range(count):
            emit(f"tp-{i}", f"!echo TP-{i}")
        throughput_ok = wait_until(
            lambda: all(any(item.get("content") == f"TP-{i}" for item in outbox(f"tp-{i}")) for i in range(count)),
            20,
        )
        throughput_elapsed = time.perf_counter() - throughput_start
        throughput = count / throughput_elapsed if throughput_ok else None
        throughput_missing = [
            i
            for i in range(count)
            if not any(item.get("content") == f"TP-{i}" for item in outbox(f"tp-{i}"))
        ]

        http_json(f"http://127.0.0.1:{mock_port}/mock/fault", {"mode": "slow_record", "count": 1, "delay_ms": 1000})
        slow_channel = "slow-control"
        emit(slow_channel, "!echo SLOW-CONTROL")
        control_samples: list[float] = []
        slow_start = time.perf_counter()
        while time.perf_counter() - slow_start < 8 and not any(
            item.get("content") == "SLOW-CONTROL" for item in outbox(slow_channel)
        ):
            t0 = time.perf_counter()
            try:
                http_json(state_url, timeout=3)
                control_samples.append((time.perf_counter() - t0) * 1000)
            except Exception:
                pass
            time.sleep(0.01)
        control_samples.sort()
        control_p95 = control_samples[min(len(control_samples) - 1, int(len(control_samples) * 0.95))] if control_samples else None
        control_max = max(control_samples) if control_samples else None

        # Streaming media upload: sample host and mock RSS every 10 ms until the reply arrives.
        baseline_host_rss = rss_kb(host.pid)
        baseline_mock_rss = rss_kb(mock.pid)
        host_samples: list[int] = []
        mock_samples: list[int] = []
        stop_sampling = threading.Event()

        def sample_loop() -> None:
            while not stop_sampling.is_set():
                h = rss_kb(host.pid)
                m = rss_kb(mock.pid)
                if h is not None:
                    host_samples.append(h)
                if m is not None:
                    mock_samples.append(m)
                stop_sampling.wait(0.01)

        sampler = threading.Thread(target=sample_loop, daemon=True)
        sampler.start()
        upload_channel = "media-upload"
        upload_start = time.perf_counter()
        emit(upload_channel, "!upload")
        upload_reply = wait_until(
            lambda: next(
                (
                    item
                    for item in outbox(upload_channel)
                    if str(item.get("content", "")).startswith(("MEDIA_OK ", "MEDIA_ERR "))
                ),
                None,
            ),
            float(os.environ.get("ACUMEN_LIVE_UPLOAD_TIMEOUT", "60")),
        )
        upload_elapsed_ms = (time.perf_counter() - upload_start) * 1000
        stop_sampling.set()
        sampler.join(timeout=1)
        upload_ok = bool(upload_reply and str(upload_reply.get("content", "")).startswith("MEDIA_OK "))
        upload_reply_text = str((upload_reply or {}).get("content", ""))
        host_peak = max(host_samples) if host_samples else baseline_host_rss
        mock_peak = max(mock_samples) if mock_samples else baseline_mock_rss

        result = {
            "schema": "araea-live-performance/v1",
            "adapter": "acumen-mock-satori",
            "host_binary_bytes": HOST.stat().st_size,
            "event_e2e_latency_ms": round(event_latency_ms, 3) if event_latency_ms is not None else None,
            "event_ok": event_ok,
            "send_count": count,
            "send_throughput_per_second": round(throughput, 3) if throughput is not None else None,
            "send_ok": bool(throughput_ok),
            "send_missing_channels": throughput_missing if not throughput_ok else [],
            "control_plane_during_slow_send_p95_ms": round(control_p95, 3) if control_p95 is not None else None,
            "control_plane_during_slow_send_max_ms": round(control_max, 3) if control_max is not None else None,
            "media_upload_bytes": MEDIA_BYTES,
            "media_upload_ok": upload_ok,
            "media_upload_elapsed_ms": round(upload_elapsed_ms, 3),
            "media_upload_response": upload_reply_text,
            "media_baseline_host_rss_kb": baseline_host_rss,
            "media_peak_rss_kb": host_peak,
            "media_peak_rss_delta_kb": (host_peak - baseline_host_rss) if host_peak is not None and baseline_host_rss is not None else None,
            "media_fixture_baseline_rss_kb": baseline_mock_rss,
            "media_fixture_peak_rss_kb": mock_peak,
            "media_note": f"Host RSS is sampled every 10 ms during a {MEDIA_BYTES / (1024 * 1024):g} MiB streaming upload through the host->adapter path; the deterministic mock fixture buffers the upload body itself, so its RSS is listed separately. Real WX/QQ media endpoints are not available in this isolated probe.",
            "host_rss_kb_after_probe": rss_kb(host.pid),
        }
        OUT.parent.mkdir(parents=True, exist_ok=True)
        OUT.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(json.dumps(result, ensure_ascii=False, indent=2))
        return 0 if event_ok and throughput_ok and upload_ok else 1
    finally:
        stop(host)
        stop(mock)
        host_log.close()
        mock_log.close()


if __name__ == "__main__":
    raise SystemExit(main())
