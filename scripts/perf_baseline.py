#!/usr/bin/env python3
"""Collect a reproducible Acumen performance baseline.

The probe is intentionally dependency-light so it can run on a fresh Termux install.  It never
writes build output into a repository.  Build timing is opt-in because a cold workspace build can
take several minutes on a phone.  Missing Android kernels, model services, or optional binaries
are reported as ``null`` with a reason instead of being replaced with invented values.
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import resource
import shutil
import signal
import socket
import statistics
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Any
from urllib.error import URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUT = ROOT / "docs/performance/baseline-5.0.0.json"
DEFAULT_BINARY = Path.home() / ".cache/araea/acumen-target/release/acumen"


def now_ms() -> int:
    return time.monotonic_ns() // 1_000_000


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def command_version(args: list[str]) -> str | None:
    try:
        p = subprocess.run(args, capture_output=True, text=True, timeout=10)
    except (OSError, subprocess.TimeoutExpired):
        return None
    if p.returncode != 0:
        return None
    lines = (p.stdout or p.stderr).strip().splitlines()
    return lines[0] if lines else ""


def git_info(repo: Path) -> dict[str, Any]:
    return {
        "revision": command_version(["git", "-C", str(repo), "rev-parse", "HEAD"]),
        "dirty": bool(command_version(["git", "-C", str(repo), "status", "--porcelain"])),
    }


def rss_kb(pid: int) -> int | None:
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmRSS:"):
                return int(line.split()[1])
    except (OSError, ValueError):
        pass
    return None


def process_snapshot() -> dict[str, Any]:
    rows: list[dict[str, Any]] = []
    try:
        proc = subprocess.run(
            ["ps", "-eo", "pid=,rss=,args="], capture_output=True, text=True, timeout=5
        )
        for line in proc.stdout.splitlines():
            bits = line.strip().split(None, 2)
            if len(bits) != 3 or not any(x in bits[2].lower() for x in ("acumen", "satori")):
                continue
            command = bits[2]
            command_lower = command.lower()
            # Keep the measurement about host and plugin workers.  The probe itself,
            # its shell wrapper, and runit supervisors otherwise inflate this figure.
            if any(
                marker in command_lower
                for marker in ("perf_baseline.py", "bash -lc", "runsv ", "svlogd")
            ):
                continue
            try:
                rows.append({"pid": int(bits[0]), "rss_kb": int(bits[1]), "command": command})
            except ValueError:
                continue
    except (OSError, subprocess.TimeoutExpired):
        pass
    return {
        "matching_processes": len(rows),
        "rss_kb": sum(row["rss_kb"] for row in rows),
        "rows": rows,
    }


def timed_builds(enabled: bool) -> dict[str, Any]:
    if not enabled:
        return {"skipped": True, "reason": "pass --measure-build to run cold builds"}
    cargo = shutil.which("cargo")
    if not cargo:
        return {"skipped": True, "reason": "cargo is unavailable"}
    cache = Path(os.environ.get("ACUMEN_PERF_TARGET", Path.home() / ".cache/araea/perf-target"))
    shutil.rmtree(cache, ignore_errors=True)
    cache.mkdir(parents=True, exist_ok=True)

    def run(profile: str | None, target: Path) -> dict[str, Any]:
        env = os.environ.copy()
        env["CARGO_TARGET_DIR"] = str(target)
        env.setdefault("CARGO_INCREMENTAL", "1")
        cmd = [cargo, "build", "--locked", "-p", "acumen-host"]
        if profile:
            cmd += ["--profile", profile]
        start = time.perf_counter()
        p = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, timeout=1800)
        result: dict[str, Any] = {
            "profile": profile or "dev",
            "seconds": round(time.perf_counter() - start, 3),
            "returncode": p.returncode,
        }
        if p.returncode:
            result["error"] = (p.stderr or p.stdout)[-1200:]
        binary = target / (profile or "debug") / "acumen"
        if binary.exists():
            result["binary_bytes"] = binary.stat().st_size
        return result

    cold = run(None, cache / "cold")
    incremental_start = time.perf_counter()
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(cache / "cold")
    p = subprocess.run(
        [cargo, "build", "--locked", "-p", "acumen-host"],
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
        timeout=1800,
    )
    incremental = {
        "seconds": round(time.perf_counter() - incremental_start, 3),
        "returncode": p.returncode,
    }
    if p.returncode:
        incremental["error"] = (p.stderr or p.stdout)[-1200:]
    release = run("release", cache / "release")
    return {"skipped": False, "target_dir": str(cache), "cold": cold, "incremental": incremental, "release": release}


def http_json(url: str, body: Any | None = None, timeout: float = 3.0) -> Any:
    data = json.dumps(body).encode() if body is not None else None
    req = Request(url, data=data, headers={"content-type": "application/json"} if data else {})
    with urlopen(req, timeout=timeout) as response:
        return json.loads(response.read().decode())


def startup_probe(binary: Path) -> dict[str, Any]:
    if not binary.is_file():
        return {"ok": False, "reason": f"missing binary: {binary}"}
    root = Path(tempfile.mkdtemp(prefix="acumen-baseline-"))
    port = free_port()
    (root / "config.toml").write_text(
        f'instance_name = "baseline"\n[console]\nenabled = true\nbind = "127.0.0.1"\nport = {port}\n',
        encoding="utf-8",
    )
    init = subprocess.run([str(binary), "init", "--root", str(root)], capture_output=True, text=True)
    if init.returncode:
        shutil.rmtree(root, ignore_errors=True)
        return {"ok": False, "reason": init.stderr[-500:]}
    start = time.perf_counter()
    proc = subprocess.Popen(
        [str(binary), "serve", "--root", str(root)],
        cwd=ROOT,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    ready_ms = None
    try:
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            token_path = root / "state/console-token"
            if token_path.exists():
                token = token_path.read_text().strip()
                try:
                    state = http_json(f"http://127.0.0.1:{port}/api/state?t={token}")
                    if state.get("host", {}).get("pid"):
                        ready_ms = round((time.perf_counter() - start) * 1000, 3)
                        break
                except (OSError, URLError, ValueError):
                    pass
            time.sleep(0.02)
        return {"ok": ready_ms is not None, "startup_ms": round((time.perf_counter() - start) * 1000, 3), "ready_ms": ready_ms, "pid": proc.pid, "rss_kb": rss_kb(proc.pid)}
    finally:
        if proc.poll() is None:
            proc.send_signal(signal.SIGTERM)
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        shutil.rmtree(root, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", default=str(DEFAULT_OUT))
    parser.add_argument("--measure-build", action="store_true")
    parser.add_argument("--binary", default=os.environ.get("ACUMEN_BIN", str(DEFAULT_BINARY)))
    args = parser.parse_args()
    binary = Path(args.binary)
    result: dict[str, Any] = {
        "schema": "araea-performance/v1",
        "captured_at_unix": int(time.time()),
        "host": {"os": platform.platform(), "machine": platform.machine(), "python": platform.python_version(), "rustc": command_version(["rustc", "--version"]), "cargo": command_version(["cargo", "--version"])},
        "repositories": {name: git_info(ROOT.parent / name) for name in ("acumen", "satori-wx", "satori-qq")},
        "build": timed_builds(args.measure_build),
        "host_binary": {"path": str(binary), "bytes": binary.stat().st_size if binary.is_file() else None},
        "startup_ready": startup_probe(binary),
        "event_e2e_latency_ms": None,
        "send_throughput_per_second": None,
        "control_plane_during_slow_send_ms": None,
        "media_peak_rss_kb": None,
        "media_note": "requires a live adapter media endpoint; run the adapter-specific probe",
        "plugin_processes_and_rss": process_snapshot(),
        "notes": [
            "Event and media figures stay null when no live adapter/kernel is available.",
            "The process snapshot is observational and includes already running local services.",
        ],
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
