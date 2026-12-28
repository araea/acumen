#!/usr/bin/env python3
"""3M 级生产库上的统计引擎端到端基准：旧全表扫描 vs 物化增量层。"""
import http.client as http_client, json, os, shutil, socket, sqlite3, subprocess, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TMP = Path(os.environ.get('PREFIX', '/data/data/com.termux/files/usr')) / 'tmp' / 'stats-bench'
PROD_DB = Path.home() / 'acumen' / 'data' / 'acumen.db'
OLD_HOST = Path.home() / 'acumen' / 'bin' / 'acumen'
OLD_APKG = ROOT / 'dist' / 'acumen-v3-android-arm64-12.0.1' / 'packages' / 'stats.apkg'
NEW_HOST = Path(os.environ['ACUMEN_BIN_DIR']) / 'acumen' if os.environ.get('ACUMEN_BIN_DIR') else ROOT / 'target' / 'debug' / 'acumen'
NEW_APKG = ROOT / 'dist' / 'build-stats-2.0.0' / 'packages' / 'stats.apkg'
MOCK = (Path(os.environ['ACUMEN_BIN_DIR']) / 'acumen-mock-satori') if os.environ.get('ACUMEN_BIN_DIR') else ROOT / 'target' / 'debug' / 'acumen-mock-satori'
SELF_ID = '3373167460'
GROUP = '88083853'
OUT = ROOT / 'docs' / 'performance' / 'stats-2.0.0.json'
CACHE_SEARCH = TMP / 'search.db.cached'


def free_port():
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        return s.getsockname()[1]


def http(port, path, body=None):
    c = http_client.HTTPConnection('127.0.0.1', port, timeout=20)
    c.request('POST' if body is not None else 'GET', path,
              body=json.dumps(body, ensure_ascii=False).encode() if body is not None else None,
              headers={'Content-Type': 'application/json'})
    r = c.getresponse()
    raw = r.read().decode('utf-8', errors='replace')
    c.close()
    try:
        return r.status, json.loads(raw)
    except Exception:
        return r.status, {'raw': raw}


def wait_until(fn, timeout=300):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.2)
    raise RuntimeError('timeout waiting')


def write_config(root, mport, cport):
    (root / 'config.toml').write_text(
        'command_prefix = ["!"]\n'
        '[[bots]]\nid = "mock"\nenabled = true\nprotocol = "satori"\n'
        f'url = "http://127.0.0.1:{mport}"\ntoken = "devtoken"\n'
        '[console]\nenabled = true\n' + f'port = {cport}\n'
        '[plugins.stats]\nenabled = true\ntargets = []\n', encoding='utf-8')
    for stale in (root / 'state' / 'console-token', root / 'state' / 'console-url.txt'):
        if stale.exists():
            stale.unlink()


def setup_root(root, host, apkg, mport, cport):
    had_cache = CACHE_SEARCH.exists()
    if root.exists():
        for _ in range(5):
            try:
                shutil.rmtree(root)
                break
            except OSError:
                time.sleep(0.5)
    (root / 'data').mkdir(parents=True)
    (root / 'logs').mkdir(parents=True)
    write_config(root, mport, cport)
    p = subprocess.run([str(host), 'install', str(apkg), '--root', str(root)],
                       capture_output=True, text=True, timeout=120)
    if p.returncode != 0:
        raise RuntimeError(f'install failed: {p.stdout} {p.stderr}')
    return had_cache


def preseed_search_index(root):
    """基准夹具专用：把辅助搜索索引高水位对齐到消息表，避免 3M 行一次性重建干扰统计基准。"""
    sdb = root / 'data' / 'search.db'
    mdb = root / 'data' / 'acumen.db'
    if not sdb.exists():
        return
    for suffix in ('-wal', '-shm'):
        side = Path(str(sdb) + suffix)
        if side.exists():
            side.unlink()
    con = sqlite3.connect(str(sdb), timeout=10)
    con.execute("ATTACH DATABASE ? AS m", (str(mdb),))
    con.execute("UPDATE meta SET value=(SELECT COALESCE(MAX(id),0) FROM m.messages) WHERE key='high_water'")
    con.execute("UPDATE meta SET value=(SELECT COUNT(*) FROM m.messages) WHERE key='indexed_rows'")
    con.commit()
    con.close()


def backup_db(dst):
    src = sqlite3.connect(f'file:{PROD_DB}?mode=ro', uri=True)
    out = sqlite3.connect(str(dst))
    src.backup(out)
    out.close()
    src.close()


def run_case(root, host, mport, cport, label, runs=3, wait_index=False):
    env = os.environ.copy()
    env['ACUMEN_ALLOW_PRIVATE_HTTP'] = '1'
    for f in ('plugin-host.log', 'plugin-stats.log'):
        fp = root / 'logs' / f
        if fp.exists():
            fp.unlink()
    mock_log = open(root / 'logs' / f'mock-{label}.log', 'wb')
    host_log = open(root / 'logs' / f'host-{label}.log', 'wb')
    mock = subprocess.Popen([str(MOCK), '--listen', f'127.0.0.1:{mport}', '--token', 'devtoken',
                             '--self-id', SELF_ID, '--platform', 'red', '--adapter', 'satori-qq'],
                            stdout=mock_log, stderr=subprocess.STDOUT, env=env)
    proc = subprocess.Popen([str(host), 'serve', '--root', str(root)],
                            stdout=host_log, stderr=subprocess.STDOUT, env=env)
    try:
        wait_until(lambda: http(mport, '/mock/state')[1].get('identified') == 1, 600)
        wait_until(lambda: http(cport, '/api/state')[0] in (200, 401), 120)
        times = []
        for i in range(runs):
            before = http(mport, f'/mock/outbox?channel_id={GROUP}')[1].get('total', 0)
            t0 = time.perf_counter()
            http(mport, '/mock/event', {'group_id': GROUP, 'channel_id': GROUP,
                                        'user_id': 'u-bench', 'text': '!统计 7', 'message_id': f'bench-{label}-{i}'})
            def replied():
                data = http(mport, f'/mock/outbox?channel_id={GROUP}&offset={before}')[1]
                items = data.get('outbox', [])
                return any('近7天统计' in json.dumps(m, ensure_ascii=False) for m in items)
            wait_until(replied, 300)
            times.append(round((time.perf_counter() - t0) * 1000, 1))
            time.sleep(0.3)
        con = sqlite3.connect(str(root / 'data' / 'acumen.db'), timeout=5)
        meta = dict(con.execute("SELECT key, value FROM meta WHERE key LIKE 'stats%'").fetchall())
        agg = con.execute("SELECT COUNT(*), COALESCE(SUM(cnt),0) FROM stats_daily_agg").fetchone() if 'stats_agg_v1' in meta else (0, 0)
        con.close()
        return {'label': label, 'runs_ms': times, 'median_ms': sorted(times)[len(times)//2],
                'meta': meta, 'agg_rows': agg[0], 'agg_messages': agg[1]}
    finally:
        proc.terminate(); mock.terminate()
        try: proc.wait(timeout=15)
        except Exception: proc.kill()
        try: mock.wait(timeout=15)
        except Exception: mock.kill()
        mock_log.close(); host_log.close()


def main():
    TMP.mkdir(parents=True, exist_ok=True)
    root = TMP / 'run'
    mport, cport = free_port(), free_port()
    had_cache = setup_root(root, OLD_HOST, OLD_APKG, mport, cport)
    if had_cache:
        shutil.copyfile(CACHE_SEARCH, root / 'data' / 'search.db')
    t0 = time.perf_counter()
    backup_db(root / 'data' / 'acumen.db')
    backup_s = round(time.perf_counter() - t0, 1)
    preseed_search_index(root)
    old = run_case(root, OLD_HOST, mport, cport, 'legacy', wait_index=not had_cache)
    if not had_cache:
        shutil.copyfile(root / 'data' / 'search.db', CACHE_SEARCH)
    mport, cport = free_port(), free_port()
    write_config(root, mport, cport)
    install = subprocess.run([str(NEW_HOST), 'install', str(NEW_APKG), '--root', str(root)],
                             capture_output=True, text=True, timeout=120)
    if install.returncode != 0:
        raise RuntimeError('new stats install failed: ' + install.stdout + install.stderr)
    preseed_search_index(root)
    t0 = time.perf_counter()
    new = run_case(root, NEW_HOST, mport, cport, 'aggregate')
    new['first_query_including_backfill_s'] = round(time.perf_counter() - t0, 1)
    speedup = round(old['median_ms'] / max(new['median_ms'], 0.1), 1)
    result = {
        'messages': 3146550, 'backup_seconds': backup_s,
        'legacy': old, 'aggregate': new, 'speedup_x': speedup,
        'note': '同机同库副本、相同 !统计 7 指令、mock Satori 端到端含卡片渲染；新引擎首次含一次性物化重建，后续常驻 O(1) 增量维护。',
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    main()
