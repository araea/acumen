#!/usr/bin/env python3
"""知微 V3 一键安装脚本（install.sh / scripts/keeper.sh / scripts/shortcuts）真机隔离验收。

安全边界：
- 所有实例、runit SVDIR、service.d、Termux:Boot、shortcuts、CLI shim、锁文件全部放在 $PREFIX/tmp 随机沙箱目录内；
- 每个沙箱设置 ACUMEN_SANDBOX_BASE 硬保护（install.sh 校验所有写入路径必须在沙箱内）；
- 全程禁止触碰真实 ~/dev/acumen3、真实 $PREFIX/var/service、/data/adb、真实 ~/.shortcuts 与真实 QQ/微信 3001/5601 端口；
- 使用真实 target/debug/acumen、真实官方 publisher.key 签名的 .apkg 与签名 console 资源包、真实 runit (runsvdir/runsv/sv) 跑端到端流程；
- 清理进程只按 cwd/exe 位于本沙箱内、已知 pidfile 与子进程树匹配，绝不按命令行子串杀进程（避免误杀自身 shell）。
"""
import fcntl
import http.client
import http.server
import json
import os
import pty
import select
import shutil
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import termios  # noqa: F401
import threading
import time
import tomllib
import traceback
import urllib.parse
import urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
INSTALL_SH = REPO / "install.sh"
KEEPER_SH = REPO / "scripts/keeper.sh"
SHORTCUTS_REPO = REPO / "scripts/shortcuts"
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(REPO / "target/debug")))
HOST_SRC = BIN / "acumen"
ECHO_SRC = BIN / "acumen-echo"
MOCK_SATORI = BIN / "acumen-mock-satori"

WORK = PREFIX / "tmp" / "acumen-install-tests"
WORK.mkdir(parents=True, exist_ok=True)

RESULTS = []
DURATIONS = {}


def redact(text):
    if not text:
        return ""
    import re
    t = str(text)
    t = re.sub(r"([?&]t=)[A-Za-z0-9_-]+", r"\1<redacted>", t)
    t = re.sub(r"(console ready at )\S+", r"\1<redacted-url>", t)
    return t


def find_keys_dir():
    for cand in [Path.home() / ".config/acumen/keys", Path.home() / ".config/acumen2/keys", Path(os.environ.get("ACUMEN_KEYS", ""))]:
        try:
            if cand and (cand / "publisher.key").is_file():
                return cand
        except Exception:
            continue
    raise RuntimeError("找不到本机开发 publisher.key 目录")


KEYS_DIR = find_keys_dir()


def ok(name, cond, detail=""):
    cond = bool(cond)
    RESULTS.append({"name": name, "ok": cond, "detail": redact(detail)[:600] if not cond else ""})
    tag = "PASS " if cond else "FAIL "
    line = tag + name + ((" :: " + redact(detail)[:300]) if (detail and not cond) else "")
    print(line, flush=True)
    return cond


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def closed_port():
    return free_port()


def base_env(sbx):
    env = {k: v for k, v in os.environ.items() if not k.startswith("ACUMEN") and k not in ("SVDIR", "TMPDIR")}
    env["PATH"] = str(PREFIX / "bin") + ":" + env.get("PATH", "/system/bin")
    env["HOME"] = os.environ.get("HOME", str(Path.home()))
    env["ACUMEN_SANDBOX_BASE"] = str(sbx)
    env["ACUMEN_SVDIR"] = str(sbx / "service")
    env["ACUMEN_LOCK_FILE"] = str(sbx / "install.lock")
    env["ACUMEN_FORBID_PORTS"] = "3001,5601"
    # PATH 最前面放沙箱 stub 目录（pkg/curl 记录器），确保 pkg 调用可被发现
    stubbin = sbx / "stubbin"
    stubbin.mkdir(parents=True, exist_ok=True)
    pkg_stub = stubbin / "pkg"
    pkg_stub.write_text(
        '#!/bin/sh\n'
        'echo "$@" >> "' + str(sbx / "pkg-calls.log") + '"\n'
        'exit 99\n',
        encoding="utf-8",
    )
    pkg_stub.chmod(0o755)
    env["PATH"] = str(stubbin) + ":" + env["PATH"]
    return env


def run_cmd(args, env=None, timeout=60, cwd=None):
    p = subprocess.run([str(a) for a in args], env=env, cwd=cwd, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=timeout)
    return p.returncode, p.stdout, p.stderr


def make_offline_dir(dest, echo_apkg, host_bytes=None, console_src=None, version_name=None):
    dest = Path(dest)
    if dest.exists():
        shutil.rmtree(dest)
    (dest / "packages").mkdir(parents=True)
    h = dest / "acumen"
    if host_bytes is not None:
        h.write_bytes(host_bytes)
        h.chmod(0o755)
    else:
        shutil.copy2(FIXTURES.get('host_snapshot', HOST_SRC), h)
    if echo_apkg is not None:
        ap = dest / "packages" / (Path(echo_apkg).name if version_name is None else version_name)
        shutil.copy2(echo_apkg, ap)
    if console_src is None:
        console_src = FIXTURES["console_assets"]
    if console_src is not None:
        shutil.copytree(console_src, dest / "console-assets")
    return dest


def write_sums_for_tar(tar_path, version):
    import hashlib
    h = hashlib.sha256(tar_path.read_bytes()).hexdigest()
    sums_name = f"SHA256SUMS-{version}.txt"
    (tar_path.parent / sums_name).write_text(f"{h}  {tar_path.name}\n", encoding="utf-8")
    return tar_path.name, h, sums_name


def api_state(root, timeout=3):
    raw = (Path(root) / "state" / "console-url.txt").read_text(encoding="utf-8").strip()
    u = urllib.parse.urlsplit(raw)
    t = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    req = urllib.request.Request(f"http://{u.netloc}/api/state", headers={"Cookie": "acumen_token=" + t})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode("utf-8"))


def api_get_root_html(root, timeout=5):
    raw = (Path(root) / "state" / "console-url.txt").read_text(encoding="utf-8").strip()
    u = urllib.parse.urlsplit(raw)
    t = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    req = urllib.request.Request(f"http://{u.netloc}/", headers={"Cookie": "acumen_token=" + t})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.status, r.read().decode("utf-8", errors="replace")


def doctor_report(root):
    rc, out, err = run_cmd([str(Path(root) / "bin/acumen"), "doctor", "--root", str(root)], timeout=30)
    try:
        d = json.loads(out)
    except Exception:
        return rc, None, err or out
    return rc, d, ""


def list_packages(root):
    rc, out, err = run_cmd([str(Path(root) / "bin/acumen"), "list", "--root", str(root)], timeout=30)
    if rc != 0:
        return []
    return json.loads(out).get("packages", [])


def wait_until(fn, timeout=20.0, interval=0.2):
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


def read_toml_cfg(root):
    with open(Path(root) / "config.toml", "rb") as f:
        return tomllib.load(f)


def read_pid_alive(pid):
    try:
        s = open(f"/proc/{int(pid)}/stat").read()
        rparen = s.rfind(")")
        state = s[rparen + 2]
        return state != "Z"
    except Exception:
        return False


def collect_sandbox_pids(sbx_str):
    """只按 cwd/exe 位于 sbx 内、args[0] 精确为 runit 组件且参数指向 sbx 来收集 PID；永远排除自身与祖先链。"""
    protected = {1}
    p = os.getpid()
    while p and p > 1:
        protected.add(p)
        try:
            txt = open(f"/proc/{p}/stat").read()
            p = int(txt[txt.rfind(")") + 2:].split()[1])
        except Exception:
            break
    found = set()
    proc_root = Path("/proc")
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        pid = int(entry)
        if pid in protected:
            continue
        if not read_pid_alive(pid):
            continue
        hit = False
        try:
            cwd = os.readlink(f"/proc/{pid}/cwd")
            if cwd.endswith(" (deleted)"):
                cwd = cwd[:-10]
            if cwd == sbx_str or cwd.startswith(sbx_str + "/"):
                hit = True
        except Exception:
            pass
        if not hit:
            try:
                exe = os.readlink(f"/proc/{pid}/exe").replace(" (deleted)", "")
                if exe.startswith(sbx_str + "/"):
                    hit = True
            except Exception:
                pass
        if not hit:
            try:
                args = [x.decode("utf-8", "replace") for x in open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0") if x]
                if args:
                    a0 = os.path.basename(args[0])
                    if a0 in ("runsv", "runsvdir", "svlogd") and any(a.startswith(sbx_str + "/") for a in args[1:4]):
                        hit = True
                    elif a0 in ("sh", "dash", "bash") and len(args) >= 2 and args[1].startswith(sbx_str + "/") and args[1].endswith("/run"):
                        hit = True
            except Exception:
                pass
        if hit:
            found.add(pid)
    # 沿子进程树向下扩展（只向下，不向上，绝不碰到调用者）
    frontier = list(found)
    while frontier:
        cur = frontier.pop()
        try:
            kids = open(f"/proc/{cur}/task/{cur}/children").read().split()
        except Exception:
            continue
        for k in kids:
            kpid = int(k)
            if kpid not in protected and kpid not in found and read_pid_alive(kpid):
                found.add(kpid)
                frontier.append(kpid)
    return found


def cleanup_sandbox(sbx, keep=False):
    sbx = Path(sbx)
    sbx_str = str(sbx)
    if not sbx.exists():
        return
    # 1. 给沙箱内服务写 down 标记，阻止 runsv 重启
    try:
        for d in list(sbx.rglob("down"))[:0]:
            pass
        for run_file in list(sbx.rglob("run")):
            parent = run_file.parent
            if (parent / "supervise").exists() or (parent.parent / "supervise").exists():
                try:
                    (parent / "down").touch(exist_ok=True)
                except Exception:
                    pass
    except Exception:
        pass

    for sig in (signal.SIGTERM, signal.SIGKILL):
        pids = collect_sandbox_pids(sbx_str)
        for pid in sorted(pids):
            try:
                os.kill(pid, sig)
            except Exception:
                pass
        end = time.time() + (5.0 if sig == signal.SIGTERM else 2.0)
        while time.time() < end:
            alive = [p for p in collect_sandbox_pids(sbx_str) if read_pid_alive(p)]
            if not alive:
                break
            time.sleep(0.2)
        if not [p for p in collect_sandbox_pids(sbx_str) if read_pid_alive(p)]:
            break
    if keep:
        return
    try:
        rp = sbx.resolve()
        assert rp.parent == WORK.resolve() and rp.name.startswith("case-"), f"refuse rmtree {rp}"
        shutil.rmtree(rp, ignore_errors=True)
    except Exception:
        pass


class QuietHTTPServer(http.server.ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def handle_error(self, request, client_address):
        pass


class SatoriMetaHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, *args):
        pass

    def do_GET(self):
        self._handle()

    def do_POST(self):
        self._handle()

    def _handle(self):
        srv = self.server
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(min(length, 65536)) if length else b""
        srv.requests.append((self.command, self.path, body))
        # 安全断言数据：绝不允许打到任何写接口
        safe_paths = ("/v1/meta", "/v1/login.get", "/v1/meta/", "/v1/events")
        if self.path not in safe_paths:
            srv.mutating_or_other.append((self.command, self.path))
            self.send_response(404)
            self.end_headers()
            return
        valid_tokens = set(getattr(srv, "extra_tokens", set()))
        if srv.required_token:
            valid_tokens.add(srv.required_token)
        if valid_tokens:
            auth = self.headers.get("Authorization") or ""
            if not auth:
                self.send_response(401)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b'{"code":"missing_token"}')
                return
            if not auth.startswith("Bearer ") or auth[7:] not in valid_tokens:
                self.send_response(403)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(b'{"code":"invalid_token"}')
                return
        payload = json.dumps({"logins": [{"platform": srv.platform, "self_id": "10001", "user": {"id": "10001", "name": "mock"}}], "proxy_urls": []}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def start_satori_meta_server(required_token=None, platform="red"):
    httpd = QuietHTTPServer(("127.0.0.1", 0), SatoriMetaHandler)
    httpd.required_token = required_token
    httpd.platform = platform
    httpd.requests = []
    httpd.extra_tokens = set()
    httpd.mutating_or_other = []
    t = threading.Thread(target=httpd.serve_forever, kwargs={"poll_interval": 0.1}, daemon=True)
    t.start()
    return httpd, f"http://127.0.0.1:{httpd.server_address[1]}"


class ReleaseHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        self.server.requests.append(path)
        # mode = normal | corrupt | slow_drip | missing_tar
        fname = path.rsplit("/", 1)[-1]
        srv = self.server
        if fname.startswith("SHA256SUMS"):
            data = srv.sums_bytes
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if fname.endswith("-offline.tar.gz"):
            if srv.mode == "missing_tar":
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if srv.mode == "corrupt":
                data = b"THIS-IS-CORRUPTED-TAR-BYTES" * 1024
                self.send_response(200)
                self.send_header("Content-Type", "application/gzip")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            if srv.mode == "slow_drip":
                # 声明足够大 Content-Length，但按极低速度滴字节 -> 触发 curl 低速保护换源
                total = len(srv.tar_bytes)
                self.send_response(200)
                self.send_header("Content-Type", "application/gzip")
                self.send_header("Content-Length", str(total))
                self.end_headers()
                srv.drip_started.append(time.time())
                sent = 0
                try:
                    for _ in range(60):
                        self.wfile.write(b"x" * 512)
                        self.wfile.flush()
                        sent += 512
                        time.sleep(0.15)
                    srv.drip_completed = True
                except Exception:
                    srv.drip_aborted_by_client = True
                return
            data = srv.tar_bytes
            self.send_response(200)
            self.send_header("Content-Type", "application/gzip")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def handle_one_request(self):
        try:
            super().handle_one_request()
        except Exception:
            pass


def start_release_server(sums_bytes, tar_bytes, mode="normal"):
    httpd = QuietHTTPServer(("127.0.0.1", 0), ReleaseHandler)
    httpd.sums_bytes = sums_bytes
    httpd.tar_bytes = tar_bytes
    httpd.mode = mode
    httpd.requests = []
    httpd.drip_started = []
    httpd.drip_completed = False
    httpd.drip_aborted_by_client = False
    t = threading.Thread(target=httpd.serve_forever, kwargs={"poll_interval": 0.1}, daemon=True)
    t.start()
    return httpd, f"http://127.0.0.1:{httpd.server_address[1]}"


def run_installer(sbx, extra_args, env_extra=None, timeout=150, stdin_data=None):
    env = base_env(sbx)
    if env_extra:
        env.update(env_extra)
    cmd = ["bash", str(INSTALL_SH)] + [str(a) for a in extra_args]
    t0 = time.time()
    kw = {} if stdin_data is not None else {'stdin': subprocess.DEVNULL}
    p = subprocess.run(cmd, env=env, input=stdin_data, capture_output=True, text=True, timeout=timeout, **kw)
    dt = time.time() - t0
    assert str(p.stdout + p.stderr).count("?t=") == 0, "安装器输出泄露了 ?t= 控制台口令"
    return p.returncode, p.stdout, p.stderr, dt, env


FIXTURES = {}


def build_fixtures():
    assert INSTALL_SH.is_file(), "install.sh 不存在"
    assert HOST_SRC.is_file() and os.access(HOST_SRC, os.X_OK), "target/debug/acumen 不存在或不可执行"
    assert ECHO_SRC.is_file(), "target/debug/acumen-echo 不存在（请先 cargo build -p acumen-host -p acumen-echo）"

    fx_root = Path(tempfile.mkdtemp(prefix="fixtures-", dir=str(WORK)))
    host_snap_dir = fx_root / "host-snapshot"
    host_snap_dir.mkdir(parents=True, exist_ok=True)
    host_snap = host_snap_dir / "acumen"
    shutil.copyfile(HOST_SRC, host_snap)
    host_snap.chmod(0o755)
    env_pack = dict(os.environ)
    env_pack["ACUMEN_KEYS"] = str(KEYS_DIR)

    # echo 1.0.0 与 1.0.1 两个真实签名包
    m_src = json.loads((REPO / "crates/plugins/echo/manifest.json").read_text(encoding="utf-8"))
    echo_pkgs = {}
    for ver in ("1.0.0", "1.0.1"):
        m = dict(m_src)
        m["version"] = ver
        mp = fx_root / f"manifest-echo-{ver}.json"
        mp.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        out_apkg = fx_root / f"echo-{ver}.apkg"
        p = subprocess.run([str(host_snap), "pack", "--manifest", str(mp), "--binary", str(ECHO_SRC), "--out", str(out_apkg)], env=env_pack, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
        if p.returncode != 0:
            raise RuntimeError(f"pack echo {ver} failed: {p.stderr[-400:]}")
        echo_pkgs[ver] = out_apkg

    # 真实签名 console 资源
    cdir = fx_root / "console-assets"
    p = subprocess.run([str(HOST_SRC), "assets", "pack", "--dir", str(REPO / "res/console"), "--out", str(cdir), "--version", "test-assets"], env=env_pack, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
    if p.returncode != 0:
        raise RuntimeError(f"assets pack failed: {p.stderr[-400:]}")

    ver_out = run_cmd([str(host_snap), "version"])[1].strip()
    hv = ver_out.split()[-1]

    base_off = make_offline_dir(fx_root / "base-offline", echo_pkgs["1.0.0"], console_src=cdir)

    # 构建离线 tar.gz（顶层目录 acumen-v3-<hv>/）
    stage_top = fx_root / "tar-stage" / f"acumen-v3-{hv}"
    shutil.copytree(base_off, stage_top)
    tar_file = fx_root / "online" / f"acumen-v3-{hv}-offline.tar.gz"
    tar_file.parent.mkdir(parents=True, exist_ok=True)
    with tarfile.open(tar_file, "w:gz") as tf:
        tf.add(stage_top, arcname=stage_top.name)
    import hashlib
    tsha = hashlib.sha256(tar_file.read_bytes()).hexdigest()
    sums_name = f"SHA256SUMS-{hv}.txt"
    sums_bytes = f"{tsha}  {tar_file.name}\n".encode("utf-8")

    FIXTURES.update({
        "root": fx_root,
        "host_version": hv,
        "host_sha256": hashlib.sha256(host_snap.read_bytes()).hexdigest(),
        "host_snapshot": host_snap,
        "echo_pkgs": echo_pkgs,
        "console_assets": cdir,
        "base_offline": base_off,
        "tar_file": tar_file,
        "tar_bytes": tar_file.read_bytes(),
        "sums_name": sums_name,
        "sums_bytes": sums_bytes,
        "keys_seeds": [ (KEYS_DIR / f"{r}.key").read_text().strip() for r in ("publisher", "root", "targets", "snapshot", "timestamp") if (KEYS_DIR / f"{r}.key").exists() ],
    })


def cleanup_fixtures():
    fx = FIXTURES.get("root")
    if fx and Path(fx).exists():
        shutil.rmtree(fx, ignore_errors=True)

import hashlib

ACTIVE_SANDBOXES = []


def new_sandbox(label):
    sbx = Path(tempfile.mkdtemp(prefix="case-", dir=str(WORK))).resolve()
    ACTIVE_SANDBOXES.append(sbx)
    # 预建沙箱子目录，但实例 root 目录故意不预建（用于验证全新安装自己创建）
    sbx.mkdir(parents=True, exist_ok=True)
    return sbx


def scrub(text, secrets):
    t = redact(text)
    for s in secrets or []:
        if s:
            t = t.replace(str(s), "<secret-redacted>")
    return t


def must(cond, msg, extra=""):
    if not cond:
        raise AssertionError(msg + ((" :: " + redact(extra)) if extra else ""))


def check(name, cond, detail=""):
    ok(name, cond, detail)
    return bool(cond)


def t1_offline_fresh_install():
    sbx = new_sandbox("t1")
    root = sbx / "root"
    cport = free_port()
    t0 = time.time()
    rc, out, err, dt, env = run_installer(sbx, [
        "--offline-dir", FIXTURES["base_offline"],
        "--root", root,
        "--console-port", str(cport),
        "--no-bots", "--yes", "--skip-deps",
    ])
    DURATIONS["fresh_offline_install"] = round(dt, 2)
    must(rc == 0, "离线全新安装退出码非 0", out[-1500:] + "\n" + err[-1500:])

    drc, d, derr = doctor_report(root)
    check("t1.doctor_ok", drc == 0 and d and d.get("ok") is True, str(d)[:300] + derr)

    binp = root / "bin/acumen"
    check("t1.bin_exec_and_version", binp.exists() and os.access(binp, os.X_OK) and hashlib.sha256(binp.read_bytes()).hexdigest() == FIXTURES["host_sha256"])
    v1 = run_cmd([str(FIXTURES["host_snapshot"]), "version"])[1].strip()
    v2 = run_cmd([str(binp), "version"])[1].strip()
    check("t1.version_match", v1 == v2, f"{v1} != {v2}")

    pkgs = list_packages(root)
    check("t1.echo_installed_verified", any(p.get("id") == "echo" and p.get("version") == "1.0.0" for p in pkgs), str(pkgs)[:200])

    sh_ctl_rc, _, _ = run_cmd(["sh", "-n", str(root / "bin/acumen-ctl")])
    check("t1.acumen_ctl_dash_syntax_ok", sh_ctl_rc == 0)
    run_script = sbx / "service/acumen/run"
    run_txt = run_script.read_text() if run_script.exists() else ""
    check("t1.run_script", run_script.exists() and os.access(run_script, os.X_OK) and " serve " in run_txt and "ACUMEN_POWER_RESTART_CMD" in run_txt and str(sbx / "service") in run_txt)

    names5 = ["acumen-启动", "acumen-停止", "acumen-重启", "acumen-状态", "acumen-控制台"]
    sc_dir = sbx / "shortcuts"
    check("t1.five_shortcuts", all((sc_dir / n).is_file() and os.access(sc_dir / n, os.X_OK) for n in names5))

    mode = (root / "config.toml").stat().st_mode & 0o777
    cfg = read_toml_cfg(root)
    check("t1.config_0600", mode == 0o600, oct(mode))
    check("t1.fresh_defaults", cfg.get("command_prefix") == ["!"] and "https://120.26.241.127/bot-updates/acumen-v3" in (cfg.get("update", {}).get("repositories") or []) and int(cfg.get("console", {}).get("port")) == cport, str({k: cfg.get(k) for k in ("command_prefix", "update", "console")})[:200])

    code_st, html = api_get_root_html(root)
    check("t1.console_html_served", code_st == 200 and "html" in html.lower() and len(html) > 1000, f"status={code_st} len={len(html)}")

    keeper_file = sbx / "service.d/acumen.sh"
    ktxt = keeper_file.read_text() if keeper_file.exists() else ""
    check("t1.keeper_and_boot", keeper_file.exists() and "ACUMEN_HOME" in ktxt and "acumen2" not in ktxt and (sbx / "boot/acumen").exists(), "keeper/boot missing")
    if keeper_file.exists():
        krc, kout, _ = run_cmd(["sh", str(keeper_file), "status"], env=env, timeout=10)
        check("t1.keeper_status_cmd", krc == 0 and "守护" in kout, kout)

    tp = (sbx / "termux.properties").read_text() if (sbx / "termux.properties").exists() else ""
    check("t1.termux_properties", "allow-external-apps = true" in tp)

    src = sbx / "bin-link/acumen"
    src_rc, src_out, _ = run_cmd([str(src), "status"], env=env, timeout=15)
    check("t1.cli_shim_status", src_rc == 0 and "知微" in src_out and "运行中" in src_out and "?t=" not in src_out, src_out[:200])

    sc_rc, sc_out, sc_err = run_cmd([str(sc_dir / "acumen-状态")], env=env, timeout=15)
    check("t1.shortcut_status", sc_rc == 0 and "运行中" in sc_out and "?t=" not in sc_out, sc_out + sc_err)

    # acumen-控制台：用假 opener 记录真实 URL，验证回显与 stdout 不含口令但浏览器确实收到正确口令地址
    opener_stub = sbx / "opener-stub.sh"
    opener_stub.write_text('#!/bin/sh\nprintf "%s" "$1" > "' + str(sbx / "opened-url.txt") + '"\nexit 0\n', encoding="utf-8")
    opener_stub.chmod(0o755)
    env_open = dict(env, ACUMEN_CONSOLE_OPENER=str(opener_stub))
    c_rc, c_out, c_err = run_cmd([str(sc_dir / "acumen-控制台")], env=env_open, timeout=20)
    opened = (sbx / "opened-url.txt").read_text() if (sbx / "opened-url.txt").exists() else ""
    raw_url = (root / "state/console-url.txt").read_text().strip()
    real_tok = urllib.parse.parse_qs(urllib.parse.urlsplit(raw_url).query).get("t", [""])[0]
    check("t1.shortcut_console_secure_open", c_rc == 0 and "已在浏览器打开" in c_out and "?t=" not in (c_out + c_err) and real_tok not in (c_out + c_err) and opened.strip() == raw_url.strip() and real_tok in opened, scrub(c_out + c_err, [real_tok]))

    check("t1.pkg_never_called", not (sbx / "pkg-calls.log").exists())


def t2_satori_noninteractive_pairing_and_preserve():
    sbx = new_sandbox("t2")
    root = sbx / "root"
    secret_a = "wxTokA_" + os.urandom(4).hex()
    secret_b = "wxTokB_" + os.urandom(4).hex()
    custom_tok = "customBotTok_" + os.urandom(3).hex()
    qq_srv, qq_url = start_satori_meta_server(required_token=None, platform="red")
    wx_srv, wx_url = start_satori_meta_server(required_token=secret_a, platform="wechat")
    try:
        cport = free_port()
        rc, out, err, dt, env = run_installer(sbx, [
            "--offline-dir", FIXTURES["base_offline"],
            "--root", root, "--service", "acsvc",
            "--console-port", str(cport),
            "--satori-qq-url", qq_url, "--satori-wx-url", wx_url,
            "--yes", "--skip-deps", "--no-root",
        ], env_extra={"ACUMEN_FORBID_PORTS": "3001,5601"})
        must(rc == 0, "非交互探测安装失败", out[-1500:] + err[-1500:])
        cfg = read_toml_cfg(root)
        bots = {b["id"]: b for b in cfg.get("bots", [])}
        check("t2.qq_auto_enabled", bots.get("satori_qq", {}).get("enabled") is True and bots["satori_qq"]["protocol"] == "satori" and bots["satori_qq"]["token"] == "")
        check("t2.wx_401_disabled_template", bots.get("satori_wx", {}).get("enabled") is False and bots["satori_wx"]["url"] == wx_url and bots["satori_wx"]["token"] == "")
        check("t2.token_not_leaked", secret_a not in (out + err) and secret_a not in (root / "config.toml").read_text())
        check("t2.plain_chinese_hint", "token" in (out + err) or "口令" in (out + err))
        check("t2.readonly_probe_only", not qq_srv.mutating_or_other and not wx_srv.mutating_or_other and all(p in ("/v1/meta", "/v1/login.get") and b == b"{}" for m, p, b in (qq_srv.requests + wx_srv.requests) if m == "POST"), str(qq_srv.requests[:5]))
        check("t2.qq_probed_meta", any(p == "/v1/meta" for _, p, _ in qq_srv.requests))
        check("t2.no_root_degradation_boot_only", not (sbx / "service.d/acsvc.sh").exists() and (sbx / "boot/acumen-acsvc").exists())

        # 用户已有 token 与自定义 bot：非交互重跑必须保留已有 url/token、未知字段和其它 bot，不覆盖
        cfg_toml_path = root / "config.toml"
        raw_bots = cfg["bots"]
        for b in raw_bots:
            if b["id"] == "satori_wx":
                b["token"] = secret_b
                b["module"] = "keep_module_field"
        raw_bots.append({"id": "custom_extra_bot", "enabled": False, "protocol": "satori", "url": "http://127.0.0.1:1", "token": custom_tok})
        # 通过 config set bots 用原始未脱敏 JSON 写入
        wrc, wout, werr = run_cmd([str(root / "bin/acumen"), "config", "set", "bots", json.dumps(raw_bots, ensure_ascii=False), "--root", str(root)], timeout=30)
        must(wrc == 0, "预置已有 token 配置失败", wout + werr)
        wx_srv.extra_tokens.add(secret_b)

        rc2, out2, err2, _, _ = run_installer(sbx, [
            "--offline-dir", FIXTURES["base_offline"],
            "--root", root, "--service", "acsvc",
            "--console-port", str(cport),
            "--satori-qq-url", qq_url, "--satori-wx-url", wx_url,
            "--yes", "--skip-deps",
        ])
        must(rc2 == 0, "保留配置重跑失败", out2[-1500:] + err2[-1500:])
        cfg2 = read_toml_cfg(root)
        bots2 = {b["id"]: b for b in cfg2.get("bots", [])}
        check("t2.existing_token_reused_and_enabled", bots2["satori_wx"]["enabled"] is True and bots2["satori_wx"]["token"] == secret_b)
        check("t2.existing_url_and_extra_fields_preserved", bots2["satori_wx"]["url"] == wx_url and bots2["satori_wx"].get("module") == "keep_module_field")
        check("t2.other_bots_untouched", bots2.get("custom_extra_bot", {}).get("token") == custom_tok and bots2["custom_extra_bot"]["enabled"] is False)
        check("t2.secrets_never_echoed", all(s not in (out2 + err2) for s in (secret_a, secret_b, custom_tok)))
        check("t2.config_still_0600", (cfg_toml_path.stat().st_mode & 0o777) == 0o600)
        check("t2.readonly_probe_still_only", not wx_srv.mutating_or_other and not qq_srv.mutating_or_other and all(p in ("/v1/meta", "/v1/login.get") for m, p, b in wx_srv.requests if m == "POST"))
    finally:
        qq_srv.shutdown()
        qq_srv.server_close()
        wx_srv.shutdown()
        wx_srv.server_close()


def t3_satori_interactive_pty_token_no_echo():
    sbx = new_sandbox("t3")
    root = sbx / "root"
    pty_secret = "PTYtok_" + os.urandom(6).hex()
    qq_srv, qq_url = start_satori_meta_server(required_token=None, platform="red")
    wx_srv, wx_url = start_satori_meta_server(required_token=pty_secret, platform="wechat")
    master_fd = None
    child_pid = None
    try:
        cport = free_port()
        env = base_env(sbx)
        for k in ("ACUMEN_YES", "ACUMEN_NONINTERACTIVE"):
            env.pop(k, None)
        args = ["bash", str(INSTALL_SH), "--offline-dir", str(FIXTURES["base_offline"]), "--root", str(root), "--service", "acsvc", "--console-port", str(cport), "--satori-qq-url", qq_url, "--satori-wx-url", wx_url, "--skip-deps"]
        child_pid, master_fd = pty.fork()
        if child_pid == 0:
            try:
                os.execve(str(PREFIX / "bin/bash"), args, env)
            except Exception:
                os._exit(127)

        buf = bytearray()
        prompt_seen = False
        child_done = False
        wstatus = None
        deadline = time.time() + 110
        last_output_at = time.time()
        while time.time() < deadline:
            rlist, _, _ = select.select([master_fd], [], [], 0.25)
            if rlist:
                try:
                    chunk = os.read(master_fd, 65536)
                except OSError:
                    chunk = b""
                if chunk:
                    buf.extend(chunk)
                    last_output_at = time.time()
            if not prompt_seen and b"Satori token" in buf:
                prompt_seen = True
                os.write(master_fd, pty_secret.encode("utf-8") + b"\n")
            if not child_done:
                wp, st = os.waitpid(child_pid, os.WNOHANG)
                if wp == child_pid:
                    child_done = True
                    wstatus = st
            if child_done and (time.time() - last_output_at) > 1.0:
                break
        if not child_done and child_pid:
            try:
                os.kill(child_pid, signal.SIGKILL)
                os.waitpid(child_pid, 0)
            except Exception:
                pass
            raise AssertionError("交互式 PTY 安装超时未退出")

        out_txt = buf.decode("utf-8", errors="replace")
        rc = os.waitstatus_to_exitcode(wstatus)
        must(prompt_seen, "未看到 token 输入提示", scrub(out_txt[-2500:], [pty_secret]))
        check("t3.interactive_install_exit0", rc == 0, scrub(out_txt[-2500:], [pty_secret]))
        check("t3.token_not_echoed_to_pty", pty_secret not in out_txt)
        check("t3.no_console_token_leak_pty", "?t=" not in out_txt)

        cfg = read_toml_cfg(root)
        bots = {b["id"]: b for b in cfg.get("bots", [])}
        check("t3.wx_token_saved_enabled", bots.get("satori_wx", {}).get("enabled") is True and bots["satori_wx"]["token"] == pty_secret)
        check("t3.qq_auto_online", bots.get("satori_qq", {}).get("enabled") is True)
        check("t3.config_0600", (root / "config.toml").stat().st_mode & 0o777 == 0o600)
        check("t3.pty_readonly_probe", not wx_srv.mutating_or_other and not qq_srv.mutating_or_other and all(p in ("/v1/meta", "/v1/login.get") for m, p, b in wx_srv.requests if m == "POST"), str(wx_srv.mutating_or_other))
    finally:
        if master_fd is not None:
            try:
                os.close(master_fd)
            except Exception:
                pass
        qq_srv.shutdown()
        qq_srv.server_close()
        wx_srv.shutdown()
        wx_srv.server_close()


def t4_auto_rollback_on_failure():
    sbx = new_sandbox("t4")
    root = sbx / "root"
    cport = free_port()
    rc, out, err, _, env = run_installer(sbx, [
        "--offline-dir", FIXTURES["base_offline"], "--root", root, "--service", "acsvc",
        "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps",
    ])
    must(rc == 0, "基线安装失败", out[-1500:] + err[-1500:])

    # 设置用户自定义配置标记并重启，记录升级前基线
    mrc, _, _ = run_cmd([str(root / "bin/acumen"), "config", "set", "instance_name", json.dumps("回滚保护标记A", ensure_ascii=False), "--root", str(root)], timeout=30)
    must(mrc == 0, "设置 instance_name 标记失败")
    rr, _, _ = run_cmd([str(root / "bin/acumen-ctl"), "restart"], timeout=60)
    must(rr == 0, "基线重启失败")
    must(wait_until(lambda: api_state(root, timeout=2), timeout=20), "基线就绪超时")

    bin_sha0 = hashlib.sha256((root / "bin/acumen").read_bytes()).hexdigest()
    cfg_b0 = (root / "config.toml").read_bytes()
    pkg_b0 = (root / "state/packages.json").read_bytes()
    html_st0, html0 = api_get_root_html(root)
    check("t4.baseline_good", html_st0 == 200)

    # --- A. 坏签名 .apkg + 不同宿主二进制升级 -> 宿主验签拒绝 -> 自动回滚 ---
    off_bad = make_offline_dir(
        sbx / "off-bad",
        FIXTURES["echo_pkgs"]["1.0.1"],
        host_bytes=FIXTURES['host_snapshot'].read_bytes() + b"\nBAD_HOST_MARKER_FOR_ROLLBACK\n",
        version_name="echo.apkg",
    )
    bad_apkg = off_bad / "packages/echo.apkg"
    bdata = bytearray(bad_apkg.read_bytes())
    # 修改有效载荷字节（文件末尾前 100 字节处），不碰 JSON 头 -> 确保进入宿主签名/摘要校验阶段被拒
    bdata[len(bdata) - 100] ^= 0x5A
    bdata[len(bdata) - 101] ^= 0xA5
    bad_apkg.write_bytes(bytes(bdata))

    rc_b, out_b, err_b, dt_b, _ = run_installer(sbx, [
        "--offline-dir", off_bad, "--root", root, "--service", "acsvc",
        "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps", "--ready-timeout", "25",
    ], timeout=120)
    check("t4.bad_apkg_exit_nonzero", rc_b != 0, f"rc={rc_b}")
    check("t4.bad_apkg_rollback_message", "已自动回滚" in (out_b + err_b), scrub(out_b[-1200:] + err_b[-1200:], []))
    check("t4.bad_apkg_bin_restored", hashlib.sha256((root / "bin/acumen").read_bytes()).hexdigest() == bin_sha0)
    check("t4.bad_apkg_config_restored_exact", (root / "config.toml").read_bytes() == cfg_b0)
    check("t4.bad_apkg_pkgstate_restored_exact", (root / "state/packages.json").read_bytes() == pkg_b0)
    pkgs = list_packages(root)
    check("t4.bad_apkg_old_version_active", any(p.get("id") == "echo" and p.get("version") == "1.0.0" for p in pkgs) and not any(p.get("id") == "echo" and p.get("version") == "1.0.1" for p in pkgs), str(pkgs)[:200])
    check("t4.bad_apkg_no_orphan_version_dir", not (root / "packages/echo/1.0.1").exists(), "回滚后残留 1.0.1 目录")
    drc, d, _ = doctor_report(root)
    check("t4.bad_apkg_doctor_ok_after", drc == 0 and d and d.get("ok") is True)
    st_ok = wait_until(lambda: api_state(root, timeout=2), timeout=20)
    check("t4.bad_apkg_service_running_again", st_ok is not None and any(p.get("id") == "echo" and p.get("version") == "1.0.0" for p in (st_ok.get("plugins") or [])))

    # --- B. 坏 console bundle 摘要 -> assets install 失败 -> 回滚 ---
    tamper_assets = sbx / "tamper-console"
    shutil.copytree(FIXTURES["console_assets"], tamper_assets)
    with open(tamper_assets / "index.html", "ab") as f:
        f.write(b"<!-- tampered body not matching signed bundle -->")
    off_bad_con = make_offline_dir(
        sbx / "off-bad-con",
        FIXTURES["echo_pkgs"]["1.0.0"],
        host_bytes=FIXTURES['host_snapshot'].read_bytes() + b"\nBAD_CONSOLE_HOST_MARKER\n",
        console_src=tamper_assets,
        version_name="echo.apkg",
    )
    rc_c, out_c, err_c, _, _ = run_installer(sbx, [
        "--offline-dir", off_bad_con, "--root", root, "--service", "acsvc",
        "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps", "--ready-timeout", "25",
    ], timeout=120)
    check("t4.bad_console_exit_nonzero", rc_c != 0)
    check("t4.bad_console_bin_restored", hashlib.sha256((root / "bin/acumen").read_bytes()).hexdigest() == bin_sha0)
    check("t4.bad_console_cfg_restored", (root / "config.toml").read_bytes() == cfg_b0)
    st2 = wait_until(lambda: api_state(root, timeout=2), timeout=20)
    html_st1, html1 = api_get_root_html(root) if st2 else (0, "")
    check("t4.bad_console_bundle_intact", st2 is not None and html_st1 == 200 and html1 == html0)

    # --- C. 全新实例首次安装遇坏 .apkg -> 不留下可运行的新二进制/配置，服务保持 down ---
    sbx2 = new_sandbox("t4fresh")
    root2 = sbx2 / "root"
    rc_n, out_n, err_n, _, _ = run_installer(sbx2, [
        "--offline-dir", off_bad, "--root", root2, "--service", "acsvc",
        "--console-port", str(free_port()), "--no-bots", "--yes", "--skip-deps", "--ready-timeout", "20",
    ], timeout=120)
    check("t4.fresh_bad_apkg_nonzero", rc_n != 0)
    check("t4.fresh_bad_apkg_no_binary_left", not (root2 / "bin/acumen").exists(), "全新失败回滚后残留新二进制")
    check("t4.fresh_bad_apkg_no_config_left", not (root2 / "config.toml").exists(), "全新失败回滚后残留 config.toml")
    check("t4.fresh_bad_apkg_down_flag", (not (sbx2 / "service/acsvc").exists()) or (sbx2 / "service/acsvc/down").exists(), "全新失败后服务目录存在却未留 down 标记")
    serve_pids = []
    for pid in collect_sandbox_pids(str(sbx2)):
        try:
            exe = os.readlink(f"/proc/{pid}/exe")
            cmd = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")
            if b"serve" in cmd and exe.startswith(str(sbx2)):
                serve_pids.append(pid)
        except Exception:
            pass
    check("t4.fresh_no_serve_running", not serve_pids, str(serve_pids))


    # --- D. 全新安装晚期失败（宿主启动后控制台端口被外部占用导致 serve 退出）-> 完整自举回滚并 down 停服 ---
    sbx3 = new_sandbox("t4late")
    root3 = sbx3 / "root"
    hold_s = socket.socket()
    hold_s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 0)
    hold_s.bind(("127.0.0.1", 0))
    busy_port = hold_s.getsockname()[1]
    hold_s.listen(5)
    try:
        rc_l, out_l, err_l, _, _ = run_installer(sbx3, [
            "--offline-dir", FIXTURES["base_offline"], "--root", root3, "--service", "acumen",
            "--console-port", str(busy_port), "--no-bots", "--yes", "--skip-deps", "--ready-timeout", "12",
        ], timeout=120)
    finally:
        hold_s.close()
    check("t4.fresh_late_fail_nonzero", rc_l != 0, out_l[-600:])
    check("t4.fresh_late_rollback_down_and_stopped", (sbx3 / "service/acumen/down").exists() and not (root3 / "bin/acumen").exists(), "晚期全新失败未恢复 down 与二进制清理")
    late_serve = []
    for pid in collect_sandbox_pids(str(sbx3)):
        try:
            exe = os.readlink(f"/proc/{pid}/exe")
            cmd = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")
            if b"serve" in cmd and exe.startswith(str(sbx3)):
                late_serve.append(pid)
        except Exception:
            pass
    check("t4.fresh_late_no_serve_left", not late_serve, str(late_serve))



def t5_flock_dryrun_idempotent_concurrent():
    sbx = new_sandbox("t5")
    root = sbx / "root"
    cport = free_port()

    # 1. --dry-run 零副作用
    dry_root = sbx / "dry-root"
    rc, out, err, _, _ = run_installer(sbx, [
        "--dry-run", "--offline-dir", FIXTURES["base_offline"], "--root", dry_root,
        "--service", "acsvc", "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps",
    ])
    check("t5.dryrun_rc0", rc == 0, out + err)
    check("t5.dryrun_no_side_effects", not dry_root.exists() and not (sbx / "install.lock").exists() and not (sbx / "shortcuts").exists())
    check("t5.dryrun_text", "演练模式" in out and "演练结束" in out)

    # 2. 外部持锁 -> install.sh flock 拒绝
    lock_path = sbx / "install.lock"
    lfd = os.open(str(lock_path), os.O_CREAT | os.O_RDWR, 0o600)
    try:
        fcntl.flock(lfd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        t0 = time.time()
        lrc, lout, lerr, _, _ = run_installer(sbx, [
            "--offline-dir", FIXTURES["base_offline"], "--root", root, "--service", "acsvc",
            "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps",
        ], timeout=30)
        ldt = time.time() - t0
        check("t5.flock_blocks_second", lrc != 0 and ldt < 15 and ("另一个" in lout + lerr or "锁" in lout + lerr), f"rc={lrc} dt={round(ldt,2)} " + lout[-300:])
        check("t5.flock_no_touch_root", not (root / "bin/acumen").exists())
        fcntl.flock(lfd, fcntl.LOCK_UN)
    finally:
        os.close(lfd)

    # 3. 正常首装 -> 自定义配置 -> 顺序幂等升级保留配置
    rc1, o1, e1, _, env = run_installer(sbx, [
        "--offline-dir", FIXTURES["base_offline"], "--root", root, "--service", "acsvc",
        "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps",
    ])
    must(rc1 == 0, "首次安装失败", o1[-1000:] + e1[-1000:])
    run_cmd([str(root / "bin/acumen"), "config", "set", "instance_name", json.dumps("幂等保留名", ensure_ascii=False), "--root", str(root)], timeout=30)
    run_cmd([str(root / "bin/acumen"), "config", "set", "command_prefix", '["/"]', "--root", str(root)], timeout=30)

    rc2, o2, e2, _, _ = run_installer(sbx, [
        "--offline-dir", FIXTURES["base_offline"], "--root", root, "--service", "acsvc",
        "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps",
    ])
    check("t5.idempotent_second_rc0", rc2 == 0, o2[-1200:] + e2[-1200:])
    cfg = read_toml_cfg(root)
    check("t5.idempotent_preserves_user_config", cfg.get("instance_name") == "幂等保留名" and cfg.get("command_prefix") == ["/"], str(cfg.get("instance_name")))
    check("t5.idempotent_preserves_prefix_port", int(cfg.get("console", {}).get("port")) == cport and "https://120.26.241.127/bot-updates/acumen-v3" in cfg.get("update", {}).get("repositories", []))

    # 4. --dry-run 在已有实例上也不改文件
    cfg_bytes_before = (root / "config.toml").read_bytes()
    rc_d2, _, _, _, _ = run_installer(sbx, ["--dry-run", "--offline-dir", FIXTURES["base_offline"], "--root", root, "--service", "acsvc", "--no-bots", "--yes", "--skip-deps"])
    check("t5.dryrun_existing_untouched", rc_d2 == 0 and (root / "config.toml").read_bytes() == cfg_bytes_before)

    # 5. 两个真实 install.sh 同时并发跑同一实例：flock 保证只有一个进入，另一个立即退出，实例最终健康
    e_con = base_env(sbx)
    p1 = subprocess.Popen(["bash", str(INSTALL_SH), "--offline-dir", str(FIXTURES["base_offline"]), "--root", str(root), "--service", "acsvc", "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps"], env=e_con, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    p2 = subprocess.Popen(["bash", str(INSTALL_SH), "--offline-dir", str(FIXTURES["base_offline"]), "--root", str(root), "--service", "acsvc", "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps"], env=e_con, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        o1c, e1c = p1.communicate(timeout=150)
        o2c, e2c = p2.communicate(timeout=150)
    except subprocess.TimeoutExpired:
        p1.kill()
        p2.kill()
        raise AssertionError("并发安装测试超时")
    rcs = (p1.returncode, p2.returncode)
    pair = sorted(rcs)
    lock_msgs = sum(1 for o, e in ((o1c, e1c), (o2c, e2c)) if "另一个知微安装正在运行" in (o + e))
    check("t5.concurrent_one_wins_one_lock_exit", 0 in rcs and pair[0] != pair[1] and lock_msgs == 1, f"rcs={pair} lock_msgs={lock_msgs} loser_sample=" + ((o1c+e1c) if p1.returncode else (o2c+e2c))[:500])
    st = wait_until(lambda: api_state(root, timeout=2), timeout=25)
    drc, d, _ = doctor_report(root)
    check("t5.concurrent_final_healthy", st is not None and drc == 0 and d and d.get("ok") is True)
    cfg_after = read_toml_cfg(root)
    check("t5.concurrent_config_intact", cfg_after.get("instance_name") == "幂等保留名")
    leftovers = [p.name for p in (sbx / "shortcuts").iterdir() if ".tmp." in p.name]
    check("t5.no_leftover_tmp_shortcuts", not leftovers, str(leftovers))


def t6_online_mirror_fallback_and_offline_no_curl():
    hv = FIXTURES["host_version"]

    # A. 主镜像 SHA-256 不符 -> 自动换备用镜像成功
    sbx = new_sandbox("t6a")
    root = sbx / "root"
    bad_srv, bad_url = start_release_server(FIXTURES["sums_bytes"], FIXTURES["tar_bytes"], mode="corrupt")
    good_srv, good_url = start_release_server(FIXTURES["sums_bytes"], FIXTURES["tar_bytes"], mode="normal")
    try:
        cport = free_port()
        t0 = time.time()
        rc, out, err, dt, env = run_installer(sbx, [
            "--version", hv, "--mirror", bad_url, "--mirror", good_url,
            "--root", root, "--service", "acsvc", "--console-port", str(cport),
            "--no-bots", "--yes", "--skip-deps",
        ], env_extra={"ACUMEN_DISABLE_DEFAULT_MIRRORS": "1"}, timeout=180)
        DURATIONS["online_mirror_fallback_install"] = round(time.time() - t0, 2)
        must(rc == 0, "镜像回退在线安装失败", out[-2000:] + err[-2000:])
        check("t6.sha_mismatch_tried_bad_then_good", len(bad_srv.requests) >= 1 and any("offline.tar.gz" in p for p in good_srv.requests), f"bad={len(bad_srv.requests)} good={good_srv.requests}")
        check("t6.did_not_reach_external_github", "github.com/araea/acumen/releases" not in (out + err), out[-800:])
        check("t6.fallback_bin_sha_verified", hashlib.sha256((root / "bin/acumen").read_bytes()).hexdigest() == FIXTURES["host_sha256"])
        drc, d, _ = doctor_report(root)
        check("t6.fallback_doctor_ok", drc == 0 and d and d.get("ok") is True)
    finally:
        bad_srv.shutdown()
        bad_srv.server_close()
        good_srv.shutdown()
        good_srv.server_close()

    # B. 主源低速滴字节 -> curl 低速保护触发 -> 自动换备用源完成
    slow_srv, slow_url = start_release_server(FIXTURES["sums_bytes"], FIXTURES["tar_bytes"], mode="slow_drip")
    good2_srv, good2_url = start_release_server(FIXTURES["sums_bytes"], FIXTURES["tar_bytes"], mode="normal")
    try:
        t0 = time.time()
        rc2, out2, err2, dt2, _ = run_installer(sbx, [
            "--version", hv, "--mirror", slow_url, "--mirror", good2_url,
            "--root", root, "--service", "acsvc", "--console-port", str(cport),
            "--no-bots", "--yes", "--skip-deps",
        ], env_extra={
            "ACUMEN_DISABLE_DEFAULT_MIRRORS": "1",
            "ACUMEN_SPEED_LIMIT": "512000",
            "ACUMEN_SPEED_TIME": "1",
            "ACUMEN_CONNECT_TIMEOUT": "3",
        }, timeout=180)
        DURATIONS["low_speed_fallback_upgrade"] = round(dt2, 2)
        must(rc2 == 0, "低速换源安装失败", out2[-2000:] + err2[-2000:])
        check("t6.low_speed_source_tried_and_aborted", bool(slow_srv.drip_started) and any("offline.tar.gz" in p for p in good2_srv.requests), f"drip={len(slow_srv.drip_started)} good2={good2_srv.requests}")
        check("t6.low_speed_did_not_finish_bad_stream", not slow_srv.drip_completed)
        check("t6.low_speed_host_healthy", doctor_report(root)[1].get("ok") is True)
    finally:
        slow_srv.shutdown()
        slow_srv.server_close()
        good2_srv.shutdown()
        good2_srv.server_close()

    # C. --offline-dir 完全不调用 curl（用会记录调用的 curl 桩证明零联网）
    sbx_c = new_sandbox("t6c")
    curl_dir = sbx_c / "curl-stub"
    curl_dir.mkdir(parents=True)
    curl_log = sbx_c / "curl-invocations.log"
    cs = curl_dir / "curl"
    cs.write_text('#!/bin/sh\necho "$@" >> "' + str(curl_log) + '"\nexit 77\n', encoding="utf-8")
    cs.chmod(0o755)
    env_c = base_env(sbx_c)
    env_c["PATH"] = str(curl_dir) + ":" + env_c["PATH"]
    cmd_c = ["bash", str(INSTALL_SH), "--offline-dir", str(FIXTURES["base_offline"]), "--root", str(sbx_c / "root"), "--service", "acsvc", "--console-port", str(free_port()), "--no-bots", "--yes", "--skip-deps"]
    pc = subprocess.run(cmd_c, env=env_c, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=150)
    check("t6.offline_dir_install_ok", pc.returncode == 0, pc.stdout[-1000:] + pc.stderr[-1000:])
    check("t6.offline_dir_zero_curl_calls", not curl_log.exists(), curl_log.read_text() if curl_log.exists() else "")


def t7_shortcuts_runit_satori_ws_and_tuf_update():
    sbx = new_sandbox("t7")
    root = sbx / "root"
    cport = free_port()
    mport = free_port()
    mock_log_path = sbx / "mock-satori.log"
    mlog = open(mock_log_path, "wb")
    mock_proc = subprocess.Popen([
        str(MOCK_SATORI), "--listen", f"127.0.0.1:{mport}", "--platform", "red",
        "--adapter", "satori-qq", "--self-id", "99001",
    ], stdin=subprocess.DEVNULL, stdout=mlog, stderr=subprocess.STDOUT)
    try:
        must(wait_until(lambda: socket.create_connection(("127.0.0.1", mport), timeout=1) and True, timeout=10), "mock-satori 端口未就绪")
        rc, out, err, _, env = run_installer(sbx, [
            "--offline-dir", FIXTURES["base_offline"], "--root", root, "--service", "acumen3",
            "--console-port", str(cport), "--no-bots", "--yes", "--skip-deps",
        ])
        must(rc == 0, "t7 安装失败", out[-1200:] + err[-1200:])

        bot_json = json.dumps([{"id": "satori_qq", "enabled": True, "protocol": "satori", "url": f"http://127.0.0.1:{mport}", "token": ""}])
        wrc, wout, werr = run_cmd([str(root / "bin/acumen"), "config", "set", "bots", bot_json, "--root", str(root)], timeout=30)
        must(wrc == 0, "写入 mock bot 失败", wout + werr)

        # 用 acumen-重启 快捷方式让新账号生效并连接 mock-satori WS
        rrc, rout, rerr = run_cmd([str(sbx / "shortcuts/acumen-重启")], env=env, timeout=60)
        check("t7.shortcut_restart_rc", rrc == 0, rout[-600:] + rerr[-600:])
        conn = wait_until(lambda: [c for c in (api_state(root).get("satori", {}).get("connections") or []) if c.get("online") and c.get("events_live")] or None, timeout=30)
        check("t7.satori_ws_online_via_mock", bool(conn), "宿主未能连上 mock-satori WebSocket")

        # acumen-停止：进程退出且留 down
        old_pid = api_state(root)["host"]["pid"]
        src, sout, serr = run_cmd([str(sbx / "shortcuts/acumen-停止")], env=env, timeout=30)
        stopped_ok = wait_until(lambda: not read_pid_alive(old_pid), timeout=20)
        check("t7.shortcut_stop", src == 0 and stopped_ok and (sbx / "service/acumen3/down").exists(), sout[-400:] + serr[-400:])
        st_rc, st_out, _ = run_cmd([str(sbx / "shortcuts/acumen-状态")], env=env, timeout=20)
        check("t7.shortcut_status_when_stopped", st_rc == 0 and ("已停止" in st_out or "未在运行" in st_out) and "?t=" not in st_out, st_out)

        # acumen-启动：恢复运行与 Satori 在线
        up_rc, up_out, up_err = run_cmd([str(sbx / "shortcuts/acumen-启动")], env=env, timeout=60)
        check("t7.shortcut_start", up_rc == 0 and "知微已启动" in up_out and "?t=" not in (up_out + up_err), up_out[-500:])
        conn2 = wait_until(lambda: [c for c in (api_state(root).get("satori", {}).get("connections") or []) if c.get("online") and c.get("events_live")] or None, timeout=30)
        check("t7.satori_reconnected_after_start", bool(conn2))

        # acumen-重启：PID 换新且仍然健康在线
        pid_b4 = api_state(root)["host"]["pid"]
        rs_rc, rs_out, rs_err = run_cmd([str(sbx / "shortcuts/acumen-重启")], env=env, timeout=60)
        check("t7.shortcut_restart_twice", rs_rc == 0 and "知微已重启" in rs_out and "?t=" not in (rs_out + rs_err), rs_out[-500:])
        st_new = wait_until(lambda: (lambda s: s if s and s["host"]["pid"] != pid_b4 else None)(api_state(root)), timeout=20)
        check("t7.new_host_pid_after_restart", st_new is not None and read_pid_alive(st_new["host"]["pid"]))

        # 日志脱敏验证：宿主 plugin-host.log 含 console ready 地址，acumen-ctl logs 输出必须已脱敏
        lrc, lout, lerr = run_cmd([str(root / "bin/acumen-ctl"), "logs", "host"], env=env, timeout=20)
        raw_log_has_url = "console ready" in (root / "logs/plugin-host.log").read_text(errors="replace")
        check("t7.logs_redacted", lrc == 0 and "?t=" not in lout and (not raw_log_has_url or "<redacted" in lout), lout[-400:])

        # 配置中心统一校验：config validate 通过且 config show 不回显 token
        vrc, vout, _ = run_cmd([str(root / "bin/acumen"), "config", "validate", "--root", str(root)], timeout=30)
        check("t7.config_validate_ok", vrc == 0, vout)

        # 配置好的正式 TUF 源真实 update check（只读拉取签名元数据，不安装不改插件）
        u_ok = False
        u_detail = ""
        for attempt in range(2):
            urc, uout, uerr = run_cmd([str(root / "bin/acumen"), "update", "check", "--root", str(root)], timeout=60)
            if urc == 0:
                try:
                    uj = json.loads(uout)
                    if int(uj.get("targets_version") or 0) >= 1:
                        u_ok = True
                        u_detail = f"targets_v{uj.get('targets_version')}"
                        break
                except Exception:
                    pass
            u_detail = uerr[-300:] or uout[-300:]
            time.sleep(2)
        check("t7.online_tuf_update_check_works", u_ok, u_detail)

        # 验证 run 脚本里的 ACUMEN_POWER_RESTART_CMD 格式与宿主 sh -c 电源实现匹配，能真正重启本实例
        pid_before_power = api_state(root)["host"]["pid"]
        prc, pout, perr = run_cmd(["sh", "-c", 'set -a; eval "$(grep "^export " "' + str(sbx / "service/acumen3/run") + '")"; set +a; sh -c "sleep 0.5; $ACUMEN_POWER_RESTART_CMD"'], timeout=40)
        st_pw = wait_until(lambda: (lambda s: s if s and s["host"]["pid"] != pid_before_power else None)(api_state(root)), timeout=20)
        check("t7.power_restart_cmd_works", prc == 0 and st_pw is not None and read_pid_alive(st_pw["host"]["pid"]), f"prc={prc} " + pout[-200:] + perr[-200:])
    finally:
        try:
            mock_proc.terminate()
            mock_proc.wait(timeout=10)
        except Exception:
            try:
                mock_proc.kill()
            except Exception:
                pass
        mlog.close()


def t8_static_hygiene_and_sources_sync():
    irc = run_cmd(["bash", "-n", str(INSTALL_SH)])[0]
    krc1 = run_cmd(["bash", "-n", str(KEEPER_SH)])[0]
    krc2 = run_cmd(["sh", "-n", str(KEEPER_SH)])[0]
    check("t8.bash_n_all", irc == 0 and krc1 == 0 and krc2 == 0)

    itxt = INSTALL_SH.read_text()
    ktxt = KEEPER_SH.read_text()
    check("t8.no_pkill_killall", "pkill" not in itxt and "killall" not in itxt and "pkill" not in ktxt and "killall" not in ktxt)

    lines = itxt.splitlines()
    rm_lines = [l.strip() for l in lines if "rm -rf" in l]
    check("t8.rm_rf_only_guarded_helper", rm_lines == ['rm -rf -- "$target"'], str(rm_lines))
    fn_start = itxt.index("    safe_rmdir() {")
    fn_end = itxt.index("\n    }\n", fn_start)
    fn_body = itxt[fn_start:fn_end]
    check("t8.safe_rmdir_has_nonempty_root_home_guards", '""|"/"' in fn_body and "$HOME_DIR" in fn_body and "$PREFIX_DIR" in fn_body and 'rel' in fn_body)

    release_version = json.loads((REPO / "docs/release-meta.json").read_text(encoding="utf-8"))["version"]
    check("t8.default_version_current_near_top", f'DEFAULT_VERSION="{release_version}"' in "\n".join(lines[:50]))

    # 内嵌 keeper 模板与 scripts/keeper.sh 完全一致
    i0 = next(i for i, l in enumerate(lines) if l.endswith("<<'ACUMEN_KEEPER_SH_EOF'"))
    i1 = next(i for i in range(i0 + 1, len(lines)) if lines[i] == "ACUMEN_KEEPER_SH_EOF")
    embedded_k = "\n".join(lines[i0 + 1:i1]) + "\n"
    check("t8.embedded_keeper_synced", embedded_k == ktxt)

    t0 = next(i for i, l in enumerate(lines) if "read -r -d '' TRUST_ROOT_JSON" in l and "TRUSTJSON_EOF" in l)
    t1 = next(i for i in range(t0 + 1, len(lines)) if lines[i] == "TRUSTJSON_EOF")
    tj = json.loads("\n".join(lines[t0 + 1:t1]))
    ref_tj = json.loads((REPO / "crates/host/assets/trust-root.json").read_text(encoding="utf-8"))
    check("t8.embedded_trust_root_matches", tj["bootstrap_public"] == ref_tj["bootstrap_public"] and tj["publishers"]["araea"]["public"] == ref_tj["publishers"]["araea"]["public"])

    # 私钥 seed 绝不出现在任何公开脚本中（只比对布尔，绝不打印私钥内容）
    all_public_scripts = itxt + "\n" + ktxt + "\n" + "\n".join(p.read_text() for p in SHORTCUTS_REPO.iterdir() if p.is_file())
    leak = any(seed and seed in all_public_scripts for seed in FIXTURES["keys_seeds"])
    check("t8.no_private_keys_in_public_scripts", not leak)

    check("t8.keeper_clean_vars_and_protections", "acumen2" not in ktxt.lower() and "ACUMEN_HOME" in ktxt and "ACUMEN_SERVICE" in ktxt and "ACUMEN_SERVICE:-acumen}" in ktxt and 'down' in ktxt and 'stopped=true' in ktxt and 'flock' in ktxt and 'RunCommandService' in ktxt)

    expected_sc = ["acumen-启动", "acumen-停止", "acumen-重启", "acumen-状态", "acumen-控制台", "acumen-打开控制台", "acumen-状态并打开", "acumen-日志", "acumen-doctor", "acumen-检查更新"]
    sc_all_ok = True
    for name in expected_sc:
        p = SHORTCUTS_REPO / name
        if not (p.is_file() and os.access(p, os.X_OK)):
            sc_all_ok = False
            break
        t = p.read_text()
        if "sh -n" not in ("sh -n") or run_cmd(["sh", "-n", str(p)])[0] != 0:
            sc_all_ok = False
            break
        if "ACUMEN_HOME" not in t or "acumen-ctl" not in t or "acumen2" in t:
            sc_all_ok = False
            break
    check("t8.repo_shortcuts_clean", sc_all_ok)

    hrc, hout, _ = run_cmd(["bash", str(INSTALL_SH), "--help"])
    check("t8.help_complete", hrc == 0 and all(x in hout for x in ("--offline-dir", "--mirror", "--skip-deps", "--dry-run", "--service", "--console-port")))

    # 沙箱保护验证：在 ACUMEN_SANDBOX_BASE 下故意传沙箱外 root（如真实生产目录）必须立即拒绝且零写入
    sbx = new_sandbox("t8guard")
    env_g = base_env(sbx)
    prod_probe = REPO / "install.sh"
    pg = subprocess.run(["bash", str(INSTALL_SH), "--offline-dir", str(FIXTURES["base_offline"]), "--root", str(Path.home() / "dev/acumen3"), "--service", "acsvc", "--no-bots", "--yes", "--skip-deps"], env=env_g, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=15)
    check("t8.sandbox_guard_blocks_prod_root", pg.returncode != 0 and "沙箱" in (pg.stdout + pg.stderr))


CASES = [
    ("t1_offline_fresh_install", t1_offline_fresh_install),
    ("t2_satori_noninteractive_pairing_and_preserve", t2_satori_noninteractive_pairing_and_preserve),
    ("t3_satori_interactive_pty_token_no_echo", t3_satori_interactive_pty_token_no_echo),
    ("t4_auto_rollback_on_failure", t4_auto_rollback_on_failure),
    ("t5_flock_dryrun_idempotent_concurrent", t5_flock_dryrun_idempotent_concurrent),
    ("t6_online_mirror_fallback_and_offline_no_curl", t6_online_mirror_fallback_and_offline_no_curl),
    ("t7_shortcuts_runit_satori_ws_and_tuf_update", t7_shortcuts_runit_satori_ws_and_tuf_update),
    ("t8_static_hygiene_and_sources_sync", t8_static_hygiene_and_sources_sync),
]


def main():
    t_all = time.time()
    case_results = []
    fixture_err = None
    try:
        build_fixtures()
    except Exception as e:
        fixture_err = f"{e}\n{traceback.format_exc()[-1500:]}"
        print("FIXTURES FAILED:", fixture_err, flush=True)

    if fixture_err is None:
        for cname, fn in CASES:
            before_failed = sum(1 for r in RESULTS if not r["ok"])
            tc = time.time()
            case_ok = True
            try:
                fn()
            except Exception as e:
                case_ok = False
                tb = traceback.format_exc()
                RESULTS.append({"name": cname + ".__exception__", "ok": False, "detail": redact(str(e) + " | " + tb[-1200:])[:600]})
                print("EXCEPTION in " + cname + ": " + redact(str(e)), flush=True)
                print(tb[-2000:], flush=True)
            elapsed = round(time.time() - tc, 2)
            new_failed = sum(1 for r in RESULTS if not r["ok"]) - before_failed
            passed_case = case_ok and new_failed == 0
            case_results.append({"case": cname, "ok": passed_case, "seconds": elapsed, "new_failed_checks": new_failed})
            print(f"CASE {'PASS' if passed_case else 'FAIL'} {cname} ({elapsed}s)", flush=True)
            # 每个用例结束立即清理本用例沙箱（进程与目录）；失败用例也清理（目录保留一份清单到结果 json 之外不需要，保持环境干净）
            for sbx in list(ACTIVE_SANDBOXES):
                try:
                    cleanup_sandbox(sbx, keep=False)
                except Exception:
                    pass
            ACTIVE_SANDBOXES.clear()

    cleanup_fixtures()
    passed = sum(1 for r in RESULTS if r["ok"])
    total = len(RESULTS)
    cases_ok = sum(1 for c in case_results if c["ok"])
    wall = round(time.time() - t_all, 2)
    summary = {
        "passed_checks": passed,
        "total_checks": total,
        "passed_cases": cases_ok,
        "total_cases": len(case_results),
        "wall_seconds": wall,
        "durations": DURATIONS,
        "case_results": case_results,
        "failed": [r for r in RESULTS if not r["ok"]],
    }
    out_file = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr")) / "tmp" / "install-py-results.json"
    out_file.write_text(json.dumps({"summary": summary, "results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"SUMMARY checks {passed}/{total}, cases {cases_ok}/{len(case_results)}, wall={wall}s, durations={DURATIONS} -> {out_file}", flush=True)
    return 0 if (fixture_err is None and total > 0 and passed == total and cases_ok == len(case_results)) else 1


if __name__ == "__main__":
    sys.exit(main())
