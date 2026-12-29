#!/usr/bin/env python3
"""用合成的本机数据跑真实 WebUI，检查生产巡检成功及异常路径的输出边界。"""
import json
import mimetypes
import secrets
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / 'res/console'
PRIVATE = 'SYNTHETIC-' + secrets.token_hex(5)
ACCESS = secrets.token_urlsafe(24)
GROUPS = [{'channel_id': str(i), 'name': PRIVATE, 'count': 99} for i in range(120)]
HITS = [{'id': i + 1, 'channel_id': PRIVATE, 'user_id': PRIVATE, 'ts': 1786440000,
         'text': PRIVATE, 'snippet': [{'text': PRIVATE, 'hit': True}]} for i in range(20)]
PLUGINS = [json.loads(file.read_text()) for file in sorted((ROOT / 'crates/plugins').glob('*/manifest.json'))]
CATALOG = [dict(id=p['id'], display_name=p['display_name'], summary=p.get('summary', ''),
                section=p.get('section', ''), version=p['version'], features=[p['id']]) for p in PLUGINS]
STATE = {
    'host': {'instance_root': '/' + PRIVATE, 'version': '3.14.0', 'pid': 41, 'uptime_seconds': 900},
    'satori': {'connections': [{'login_id': PRIVATE, 'online': True, 'events_live': True}]},
    'plugins': [dict(p, config_schema=manifest.get('config', []), features=[{'id': p['id'], 'enabled': True, 'config': {}}]) for p, manifest in zip(CATALOG, PLUGINS)],
    'catalog': CATALOG, 'update': {}, 'doctor': {'ok': True}, 'jobs': {'counts': {}},
    'logs': [PRIVATE], 'workers': [], 'receipts_summary': {'failed': 2},
}
DATA = {
    '/api/help': {'features': PLUGINS, 'prefixes': ['/']},
    '/api/state': STATE, '/api/tasks': {'tasks': []}, '/api/jobs': {'jobs': []},
    '/api/settings': {'settings': {
        'instance_name': PRIVATE, 'command_prefix': ['!'],
        'global_filter': {'enable_blacklist': True, 'enable_whitelist': False, 'blacklist': ['red:group:10001'], 'whitelist': []},
        'channels': {p['id']: {'white': [], 'black': ['red:group:10001'] if i == 0 else []} for i, p in enumerate(PLUGINS)},
        'update': {'repositories': [], 'channel': 'stable', 'window_start': '03:00', 'window_end': '05:00', 'auto': True, 'jitter_seconds': 900, 'check_interval_minutes': 360},
        'console': {'enabled': True, 'bind': '127.0.0.1', 'port': 7802, 'dev_assets': ''},
        'bots': [{'id': 'mock', 'enabled': True, 'protocol': 'satori', 'url': 'http://127.0.0.1:3001', 'module': 'satori_qq', 'token_set': True}],
    }},
    '/api/directory': {'items': [
        {'platform': 'red', 'kind': 'group', 'channel_id': '10001', 'name': '测试群'},
        {'platform': 'wechat', 'kind': 'private', 'channel_id': 'wxid_demo', 'name': '测试好友'},
    ]},
    '/api/search/facets': {'groups': GROUPS}, '/api/search/status': {'index': {'indexed_rows': 2400}},
    '/api/search': {'query': PRIVATE, 'results': HITS},
    '/api/search/context': {'messages': [dict(HITS[0], hit=True), HITS[1]]},
    '/api/logs': {'ok': True, 'lines': [PRIVATE], 'entries': [{'file': 'plugin-host.log', 'level': 'info', 'text': PRIVATE}],
                  'files': [{'name': 'plugin-host.log', 'size': 12, 'mtime': 1}], 'total': 1, 'returned': 1},
    '/api/events': {'ok': True, 'total': 2, 'returned': 2, 'latest_id': 2,
                    'counts': {'all': 2, 'message': 1, 'notice': 1, 'outbound': 0, 'action': 0, 'request': 0, 'event': 0},
                    'events': [
                        {'id': 1, 'ts': 1786440000000, 'kind': 'message', 'topic': 'message.created', 'platform': 'red',
                         'group_id': '10001', 'group_name': PRIVATE, 'user_id': 'u1', 'user_name': PRIVATE, 'text': PRIVATE, 'message_id': 'm1', 'segments': ['text'], 'meta': {}},
                        {'id': 2, 'ts': 1786440001000, 'kind': 'notice', 'topic': 'notice.group_increase', 'platform': 'red',
                         'group_id': '10001', 'group_name': PRIVATE, 'user_id': 'u2', 'user_name': PRIVATE, 'target_id': 'u2', 'text': '', 'segments': [], 'meta': {}},
                    ]},
}


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        self.server.writes += 1
        self.send_error(405)

    def do_GET(self):
        url = urlsplit(self.path)
        params = parse_qs(url.query)
        if url.path.startswith('/api/'):
            self.server.reads.add(url.path)
            if url.path == '/api/receipts':
                failures = [dict(receipt_id=str(i), group_id=PRIVATE, detail=PRIVATE, text=PRIVATE)
                            for i in range(2)] if params.get('status') == ['failed'] else []
                data = {'receipts': failures}
            elif url.path in DATA:
                data = DATA[url.path]
            else:
                return self.send_error(404)
            content, mime = json.dumps(data).encode(), 'application/json'
        else:
            file = ASSETS / (url.path[1:] or 'index.html')
            if file.parent != ASSETS or not file.is_file():
                return self.send_error(404)
            content = file.read_bytes()
            mime = mimetypes.guess_type(file)[0] or 'application/octet-stream'
            if self.server.fault and file.name == 'index.html':
                # 意外写操作必须被巡检拦下，异常详情也不应出现在报告里。
                js = "fetch('/blocked',{method:'POST'}).catch(()=>{});throw new Error('" + PRIVATE + "');"
                content += ('<script>' + js + '</script>').encode()
        self.send_response(200)
        self.send_header('Content-Type', mime)
        self.send_header('Content-Length', str(len(content)))
        self.end_headers()
        self.wfile.write(content)


def check_probe(url, success):
    with tempfile.TemporaryDirectory() as scratch:
        report = Path(scratch) / 'report.json'
        cmd = ['node', str(ROOT / 'scripts/ui_prod_check.mjs'), '--out', str(report)]
        result = subprocess.run(cmd, input=url, capture_output=True, text=True, cwd=scratch, timeout=140)
        assert set(Path(scratch).iterdir()) == {report}, 'unexpected output file'
        raw = report.read_text()
        for marker in [ACCESS, PRIVATE, scratch, '今天', '127.0.0.1', '?t=']:
            assert marker not in (raw + result.stdout + result.stderr), 'private value in output'
        payload = json.loads(raw)
        assert json.loads(result.stdout) == payload and not result.stderr
        checks = payload['results']
        assert all(set(item) == {'ok'} and type(item['ok']) is bool for item in checks.values())
        assert (result.returncode == 0) == payload['ok'] == success, [k for k, v in checks.items() if not v['ok']]
        return checks


def main():
    with ThreadingHTTPServer(('127.0.0.1', 0), Fixture) as httpd:
        httpd.fault, httpd.writes, httpd.reads = False, 0, set()
        threading.Thread(target=httpd.serve_forever, daemon=True).start()
        url = f'http://127.0.0.1:{httpd.server_port}/?t={ACCESS}'
        try:
            checks = check_probe(url, True)
            assert all('prod.' + key in checks for key in (
                'script_completed', 'home_mobile', 'brand_status_dot_visible', 'icons', 'contrast_home', 'palette_opens', 'help_opens',
                'nav_installed', 'installed_layout', 'installed_filter', 'theme_param', 'nav_jobs', 'jobs_loaded', 'failures_explained',
                'failed_section_layout', 'tasks_section', 'recovery_layout', 'nav_memory', 'memory_ready', 'memory_search', 'memory_context',
                'nav_settings', 'settings_ready', 'dialog_centered_mobile', 'settings_scopes_picker', 'shortcut_help', 'shortcut_memory', 'shortcut_installed',
                'logs_split_tabs', 'logs_loaded', 'events_timeline', 'available_compact', 'home_desktop', 'installed_desktop',
                'plugin_sheet_config', 'read_only', 'no_js_exceptions'))
            assert set(DATA).issubset(httpd.reads) and '/api/receipts' in httpd.reads
            httpd.fault = True
            blocked = check_probe(url, False)
            assert not blocked['prod.read_only']['ok'] and not blocked['prod.no_js_exceptions']['ok']
            assert httpd.writes == 0
            invalid = check_probe('bad address ' + ACCESS, False)
            assert not invalid['prod.script_completed']['ok']
        finally:
            httpd.shutdown()
    print('OK: production UI probe, private output, blocked writes, sanitized exceptions')


if __name__ == '__main__':
    main()
