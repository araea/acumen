#!/usr/bin/env python3
"""Installed binary in an isolated HOME-like work dir; loopback only, synthetic data.

This is separate from Acumen's production data root. No warehouse request is made
and WeChat delivery stays off. Usage: python tests/gles_e2e.py target/debug/acumen
"""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parents[1]


def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def call(base, path, body=None, token='synthetic-token'):
    headers = {'x-acumen-token': token}
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        headers['content-type'] = 'application/json'
    request = urllib.request.Request(base + path, data, headers, method='POST' if body is not None else 'GET')
    try:
        with urllib.request.urlopen(request, timeout=25) as reply:
            return reply.status, json.load(reply)
    except urllib.error.HTTPError as error:
        return error.code, json.load(error)


def wait(read, needle, child):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        text = read()
        if needle in text:
            return
        if child.poll() is not None:
            raise SystemExit(f'Acumen exited while waiting for {needle}\n{text[-3000:]}')
        time.sleep(.1)
    raise SystemExit(f'Timed out waiting for {needle}\n{read()[-3000:]}')


def main():
    binary = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / 'target/debug/acumen').resolve()
    work = Path(tempfile.mkdtemp(prefix='acumen-gles-e2e-'))
    # Data lives beside the executable, not in the working directory: keep it in the sandbox.
    executable = work / 'acumen'
    shutil.copy2(binary, executable)
    port = free_port()
    (work / 'config.toml').write_text(f'''
command_prefix = ["/"]
[console]
enabled = true
bind = "127.0.0.1"
port = {port}
token = "synthetic-token"
[gles]
enabled = false
trial_mode = true
ledger_enabled = true
shift_report_enabled = false
[logger]
enabled = false
''')
    env = {**os.environ, 'ACUMEN_WAKE_LOCK': '0'}
    child = subprocess.Popen([executable], cwd=work, env=env, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, bufsize=1)
    output = []
    import threading
    threading.Thread(target=lambda: [output.append(line) for line in child.stdout], daemon=True).start()
    read = lambda: ''.join(output)
    base = f'http://127.0.0.1:{port}/api'
    try:
        wait(read, '控制台', child)
        status, before = call(base, '/gles/ledger?view=today')
        assert status == 200 and before['initialized'] is False, before
        # A migration must not leave a second collector and must preserve the whole new table.
        config = (work / 'config.toml').read_text()
        assert '[gles]' in config and '[kanban_remind]' not in config
        status, plugin = call(base, '/plugins/gles')
        assert status == 200 and plugin['name'] == 'gles', plugin
        assert plugin['panel'] == 'gles' and plugin['config']['trial_mode'] is True
        status, legacy = call(base, '/plugins/kanban_remind')
        assert status == 200 and legacy['name'] == 'gles'
        status, shift = call(base, '/gles/shift')
        assert status == 503 and '尚未初始化' in shift['error'], shift
        status, refused = call(base, '/gles/test-push', 'reminder')
        assert status == 400 and 'wechat-test.toml' in refused['error'], refused
        status, created = call(base, '/gles/ledger/init', {})
        assert status == 200 and created['initialized'] is True, created
        status, empty = call(base, '/gles/ledger?view=today')
        assert status == 200 and empty['initialized'] is True, empty
        assert empty['totals']['orders'] == 0 and empty['sync']['stale'] is True
        status, shift = call(base, '/gles/shift')
        assert status == 200 and shift['authorized'] is False and shift['outcome'] is None, shift
        assert '不可判断零单' in shift['text'] and '出单（按创建时间）：台账暂无记录，不代表零单' in shift['text']
        status, unauthorized = call(base, '/gles/shift/authority', {'confirmed': True})
        assert status == 503, unauthorized  # no private local warehouse.toml in this fixture
        # Direct writes require an old revision: a synthetic local view cannot confirm nothing.
        status, missing = call(base, '/gles/ledger/1/confirm', {'confirmed': True, 'revision': None})
        assert status == 404 and '没有这张单据' in missing['error'], missing
        status, bad_filter = call(base, '/gles/ledger?view=today&start=2000-01-01&end=2000-01-02&category=fog')
        assert status == 200 and bad_filter['hits'] == 0
        status, too_wide = call(base, '/gles/ledger?view=history&start=1900-01-01&end=2000-01-01')
        assert status == 400, too_wide
        status, untokened = call(base, '/gles/ledger', token='wrong')
        assert status == 401, untokened
        assert child.poll() is None
        print('GLES end-to-end: isolated binary, migration only one collector, local-only auth, init/preview routes, no sends')
    finally:
        child.terminate()
        try:
            child.wait(timeout=20)
        except subprocess.TimeoutExpired:
            child.kill()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == '__main__':
    main()
