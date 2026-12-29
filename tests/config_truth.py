#!/usr/bin/env python3
"""配置真实性验收：oai 与 ambient manifest 死键清理、标签与分组规范、model_filter / chat.* / request_stall_seconds / ambient 保留键的真实行为。"""
import json, os, re, shutil, signal, socket, subprocess, threading, time, urllib.error, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-config-truth"
RESULTS = []
PROCS = []

AMBIENT_DEAD_KEYS = [
    'gate_deep_margin', 'daily_budget_cny', 'help_thinking', 'help_model', 'breakthrough_per_hour', 'tools',
    'speech_penalty_per_turn', 'speech_penalty_cap', 'focus_relief', 'messages_budget', 'actions_budget',
    'context_images', 'split_chars', 'long_text_chars', 'draw_budget', 'music_budget', 'video_budget',
    'send_freshness_seconds', 'qq_typing', 'qq_mark_read', 'screenshot_on_suspicion', 'screenshot_cooldown_seconds',
    'memo_budget', 'mind_enabled', 'quick_per_hour', 'quick_floor', 'owner_quiet_seconds', 'owner_grace_seconds',
    'silence_relief_per_10min', 'silence_relief_cap', 'cooldown_penalty', 'budget_penalty', 'focus_max_seconds',
    'debounce_seconds', 'max_pending_seconds', 'gate_interval_seconds', 'adaptive_gate', 'busy_rate', 'busy_factor',
    'quiet_factor', 'gate_interval_max', 'burst_look', 'burst_min_gap_seconds', 'gate_timeout_seconds',
    'reply_timeout_seconds', 'think_seconds', 'typing_cpm', 'voice_cpm', 'search_enabled', 'search_budget',
    'reply_on_mention', 'assist',
]
BANNED_TEXT = ['Acumen 2.0', '2.0 迁移包', '兼容 1.x', '1.x 全量键', '保留兼容', '未迁移', '2.0 由']
ALLOWED_KINDS = {'bool', 'int', 'float', 'string', 'text', 'enum', 'list', 'table', 'secret'}
ALL_MODELS = ['alpha-chat', 'alpha-mini', 'beta-chat', 'gamma-pro']
PNG = __import__('base64').b64decode('iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAIAAAACUFjqAAAAFElEQVR4nGM8YWPDgBsw4ZEbwdIAju0BVH50XuMAAAAASUVORK5CYII=')

STATE = {'lock': threading.Lock(), 'requests': [], 'search_calls': 0, 'slow_mode': False, 'mport': 0}


def ok(name, cond, detail=''):
    RESULTS.append({'name': name, 'ok': bool(cond), 'detail': str(detail)[:500]})
    print(('PASS ' if cond else 'FAIL ') + name + ((' :: ' + str(detail)[:260]) if detail else ''), flush=True)


def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=20):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode(); headers['content-type'] = 'application/json'
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ('POST' if data is not None else 'GET'))
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            text = r.read().decode('utf-8', 'replace')
            try: return r.status, json.loads(text)
            except Exception: return r.status, text
    except urllib.error.HTTPError as e:
        text = e.read().decode('utf-8', 'replace')
        try: return e.code, json.loads(text)
        except Exception: return e.code, text


def wait_until(fn, timeout=15.0, interval=0.1):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            v = fn()
            if v: return v
            last = v
        except Exception as e:
            last = e
        time.sleep(interval)
    return None


class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _json(self, code, value):
        raw = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(code); self.send_header('content-type', 'application/json'); self.send_header('content-length', str(len(raw))); self.end_headers()
        try: self.wfile.write(raw)
        except (BrokenPipeError, ConnectionResetError, OSError): pass

    def _png(self):
        self.send_response(200); self.send_header('content-type', 'image/png'); self.send_header('content-length', str(len(PNG))); self.end_headers()
        try: self.wfile.write(PNG)
        except (BrokenPipeError, ConnectionResetError, OSError): pass

    def do_GET(self):
        if self.path.startswith('/v1/models'):
            self._json(200, {'object': 'list', 'data': [{'id': m, 'object': 'model'} for m in ALL_MODELS]}); return
        if self.path.startswith('/img'):
            self._png(); return
        self._json(404, {'error': 'not found'})

    def do_POST(self):
        length = int(self.headers.get('content-length', '0') or 0)
        raw = self.rfile.read(length) if length else b'{}'
        if self.path.endswith('/tools/search'):
            with STATE['lock']:
                STATE['search_calls'] += 1
                n = STATE['search_calls']
            self._json(200, {'results': [{'title': f'本地结果{n}', 'url': f'http://127.0.0.1:{STATE["mport"]}/p/{n}', 'summary': 'LOCAL-SEARCH-RESULT', 'site_name': 'local', 'date': '2026-12-24'}]}); return
        if self.path.endswith('/chat/completions'):
            try: body = json.loads(raw or b'{}')
            except Exception: body = {}
            messages = body.get('messages') or []
            model = body.get('model', '')
            img_parts = 0
            for m in messages:
                c = m.get('content')
                if isinstance(c, list):
                    img_parts += sum(1 for part in c if isinstance(part, dict) and part.get('type') == 'image_url')
            with STATE['lock']:
                STATE['requests'].append({'model': model, 'messages': messages, 'n_msgs': len(messages), 'image_parts': img_parts, 'tools': bool(body.get('tools')), 't': time.time()})
                slow = STATE['slow_mode'] and model == 'slow-model'
            if slow:
                time.sleep(4.0)
                self._json(200, {'choices': [{'message': {'role': 'assistant', 'content': 'SLOW-DONE'}}], 'usage': {'total_tokens': 1}}); return
            def plain(text):
                self._json(200, {'choices': [{'message': {'role': 'assistant', 'content': text}}], 'usage': {'total_tokens': 1}})
            if model == 'amb-gate':
                plain('95'); return
            if model == 'amb-reply':
                plain('AMB-REPLY-OK'); return
            if model == 'alpha-mini':
                plain('EXPLICIT-MODEL-OK'); return
            if model == 'slow-model':
                plain('STALL-NORMAL-OK'); return
            if model == 'ctx-model':
                plain('CTX-OK'); return
            if model == 'loop-model':
                self._json(200, {'choices': [{'message': {'role': 'assistant', 'content': None, 'tool_calls': [{'id': 'call_loop', 'type': 'function', 'function': {'name': 'web_search', 'arguments': json.dumps({'query': '循环测试'})}}]}}], 'usage': {'total_tokens': 1}}); return
            plain('DEFAULT-OK'); return
        self._json(404, {'error': 'not found'})


class Env:
    def __init__(self):
        self.mock_port = free_port(); self.console_port = free_port()
        self.model_srv = ThreadingHTTPServer(('127.0.0.1', 0), ModelHandler)
        STATE['mport'] = self.model_srv.server_address[1]
        threading.Thread(target=self.model_srv.serve_forever, daemon=True).start()
        self.host_log = open(WORK / 'host.log', 'wb')
        self.mock_log = open(WORK / 'mock.log', 'wb')
        self.host = None

    def start(self):
        mp = subprocess.Popen([str(BIN / 'acumen-mock-satori'), '--listen', f'127.0.0.1:{self.mock_port}', '--token', 'devtoken', '--self-id', 'bot-1'], cwd=ROOT, stdout=self.mock_log, stderr=subprocess.STDOUT)
        PROCS.append(mp)
        assert wait_until(lambda: http_json(f'http://127.0.0.1:{self.mock_port}/health')[0] == 200, 10), 'mock satori not ready'
        root = WORK / 'root'; root.mkdir(parents=True)
        self.root = root
        run_cli([BIN / 'acumen', 'init', '--root', root])
        import platform as pf
        termux = bool(os.environ.get('TERMUX_VERSION') or 'com.termux' in os.environ.get('PREFIX', ''))
        for feature in ['oai', 'ambient']:
            m = json.loads((ROOT / f'crates/plugins/{feature}/manifest.json').read_text(encoding='utf-8'))
            if termux:
                m['platform'] = {'os': 'android', 'arch': 'aarch64', 'abi': 'termux', 'min_api': 24, 'page_sizes': [4096, 16384], 'dynamic_libs': ['libc.so', 'libm.so', 'libdl.so']}
            else:
                m['platform'] = {'os': 'linux', 'arch': 'x86_64' if pf.machine().lower() in ('x86_64', 'amd64') else 'aarch64', 'abi': 'native', 'min_api': 0, 'page_sizes': [4096], 'dynamic_libs': []}
            mf = WORK / f'{feature}.json'; mf.write_text(json.dumps(m, ensure_ascii=False), encoding='utf-8')
            pkg = WORK / f'{feature}.apkg'
            run_cli([BIN / 'acumen', 'pack', '--manifest', mf, '--binary', BIN / f'acumen-{feature}', '--out', pkg])
            run_cli([BIN / 'acumen', 'install', pkg, '--root', root])
        mport = STATE['mport']
        (root / 'config.toml').write_text(f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{self.mock_port}"
token = "devtoken"

[console]
enabled = true
bind = "127.0.0.1"
port = {self.console_port}
dev_assets = "{ROOT / 'res/console'}"

[plugins.oai]
enabled = true
agent_default_model = "demo/alpha-chat"
agent_default_thinking = "off"
image_enabled = false
show_trace_footer = false
attachment_inbox = true

[plugins.oai.providers.demo]
api_base = "http://127.0.0.1:{mport}/v1"
api_key = "sk-demo-test"
models = ["alpha-chat"]

[plugins.oai.providers.cfgonly]
api_base = "http://127.0.0.1:{mport}/v1"
api_key = "sk-cfgonly-secret"
models = ["legacy-model"]

[plugins.oai.search]
enabled = true
providers = ["deepseek"]
max_uses = 20
results = 4
timeout_seconds = 10

[plugins.oai.search.backends.deepseek]
api_key = "sk-search-local"
base_url = "http://127.0.0.1:{mport}"

[plugins.ambient]
enabled = true
groups = []
gate_model = "demo/amb-gate"
reply_model = "demo/amb-reply"
gate_fast = true
thinking = "off"
score_threshold = 55
cooldown_seconds = 0
max_per_hour = 50
''', encoding='utf-8')
        env = os.environ.copy()
        env.update({'ACUMEN_ALLOW_PRIVATE_HTTP': '1', 'ACUMEN_IDLE_TTL_MS': '120000', 'ACUMEN_OAI_MEDIA_POLL_MS': '50'})
        hp = subprocess.Popen([str(BIN / 'acumen'), 'serve', '--root', str(root)], cwd=ROOT, env=env, stdout=self.host_log, stderr=subprocess.STDOUT)
        self.host = hp
        PROCS.append(hp)
        assert wait_until(lambda: (root / 'state/console-token').exists() and len((root / 'state/console-token').read_text().strip()) > 8, 20), 'console not ready'
        self.token = (root / 'state/console-token').read_text().strip()
        assert wait_until(lambda: self.state().get('satori', {}).get('connections') and all(c.get('events_live') for c in self.state()['satori']['connections']), 20), 'satori not live'

    def state(self):
        return http_json(f'http://127.0.0.1:{self.console_port}/api/state?t={self.token}')[1]

    def api(self, path, body=None):
        sep = '&' if '?' in path else '?'
        return http_json(f'http://127.0.0.1:{self.console_port}{path}{sep}t={self.token}', body, timeout=40)

    def plugin_state(self, feature):
        for p in self.state().get('plugins', []):
            for f in p.get('features', []):
                if f.get('id') == feature: return f
        return {}

    def set_cfg(self, feature, patch, replace_keys=None, remove_keys=None):
        code, res = self.api(f'/api/plugins/{feature}/config', {'config': patch, 'replace_keys': replace_keys or [], 'remove_keys': remove_keys or []})
        rep = res.get('report', {}) if isinstance(res, dict) else {}
        return code, rep, res

    def panel_action(self, feature, panel, action, params=None):
        code, res = self.api(f'/api/plugins/{feature}/panel/{panel}/action/{action}', {'params': params or {}})
        return code, res

    def send(self, group, text, user='u1', content=None):
        body = {'group_id': group, 'channel_id': group, 'user_id': user, 'text': text}
        if content is not None: body['content'] = content
        return http_json(f'http://127.0.0.1:{self.mock_port}/mock/event', body)

    def outbox(self, channel):
        _, data = http_json(f'http://127.0.0.1:{self.mock_port}/mock/outbox?channel_id={urllib.parse.quote(channel)}')
        return data.get('outbox', []) if isinstance(data, dict) else []

    def new_texts(self, channel, since):
        return [m.get('content', '') for m in self.outbox(channel)[since:]]

    def reqs(self, model=None):
        with STATE['lock']:
            r = list(STATE['requests'])
        return [x for x in r if model is None or x['model'] == model]

    def close(self):
        for p in reversed(PROCS):
            try:
                if p.poll() is None:
                    p.send_signal(signal.SIGTERM)
                    try: p.wait(timeout=5)
                    except Exception: p.kill()
            except Exception: pass
        try: self.model_srv.shutdown()
        except Exception: pass
        for f in (self.host_log, self.mock_log):
            try: f.close()
            except Exception: pass


def run_cli(args):
    p = subprocess.run([str(a) for a in args], cwd=ROOT, capture_output=True, text=True, encoding='utf-8', errors='replace', timeout=120)
    if p.returncode != 0:
        raise AssertionError(f'cmd failed rc={p.returncode} {args[0:2]}: {p.stderr[-800:]} {p.stdout[-800:]}')
    return p


def check_manifests():
    oai = json.loads((ROOT / 'crates/plugins/oai/manifest.json').read_text(encoding='utf-8'))
    amb = json.loads((ROOT / 'crates/plugins/ambient/manifest.json').read_text(encoding='utf-8'))
    ok('manifest.versions_and_protocol', bool(re.fullmatch(r'\d+\.\d+\.\d+', oai['version'])) and bool(re.fullmatch(r'\d+\.\d+\.\d+', amb['version'])) and oai['version_epoch'] == 1 and amb['version_epoch'] == 1 and oai['protocol'] == {'min': 2, 'max': 2} and amb['protocol'] == {'min': 2, 'max': 2}, (oai['version'], amb['version']))
    okeys = [f['key'] for f in oai['config']]
    akeys = [f['key'] for f in amb['config']]
    ok('oai.dead_keys_removed', 'media' not in okeys and not any(k.startswith('media.') or k.startswith('chat_max_') for k in okeys) and all(k in okeys for k in ['chat', 'model_filter', 'request_stall_seconds', 'request_timeout_seconds', 'image_models', 'music_models', 'video_models', 'vision_enabled', 'vision_daily_limit', 'vision_ttl_hours', 'vision_model']), okeys)
    missing_dead = [k for k in AMBIENT_DEAD_KEYS if k in akeys]
    must_keep = ['enabled', 'groups', 'private', 'private_users', 'talk', 'reply_model', 'gate_model', 'gate_fast', 'score_threshold', 'context_turns', 'cooldown_seconds', 'max_per_hour', 'thinking', 'temperature', 'gate_persona', 'aliases', 'preferred_name', 'summon_command', 'memory_enabled', 'mood_enabled', 'world', 'peak', 'learning', 'management_auto', 'management_groups', 'management_excluded', 'management_daily', 'reflect_enabled', 'reflect_interval_minutes', 'reflect_min_fresh', 'sticker_max', 'scan_enabled', 'scan_interval_seconds', 'management_actions', 'life_enabled']
    missing_keep = [k for k in must_keep if k not in akeys]
    added_wired = ['images_enabled', 'image_limit', 'tools_enabled', 'tool_steps', 'tool_action_budget', 'quote_probability', 'assist_questions', 'assist_newcomers', 'newcomer_within_seconds', 'adaptive_enabled', 'adaptive_relax', 'burst_ahead', 'burst_window_seconds', 'burst_delay_seconds', 'daily_budget', 'budget_breakthrough', 'cooldown_escalation', 'identity_enabled', 'voice_samples', 'observations_limit', 'members_enabled', 'member_limit', 'member_refresh_hours', 'recall_enabled', 'recall_max', 'recall_older_minutes']
    missing_added = [k for k in added_wired if k not in akeys]
    ok('ambient.dead_keys_removed_and_wired_kept', len(AMBIENT_DEAD_KEYS) == 52 and not missing_dead and not missing_keep and not missing_added and len(akeys) == 61, {'still_present': missing_dead, 'missing_wired': missing_keep, 'missing_added': missing_added, 'count': len(akeys)})

    problems = []
    for m in (oai, amb):
        for fld in m['config']:
            label = fld.get('label', '')
            key = fld['key']
            if not re.search(r'[\u4e00-\u9fff]', label) or '_' in label or label == key or '——' in label:
                problems.append(('label', m['id'], key, label))
            if fld.get('kind') not in ALLOWED_KINDS:
                problems.append(('kind', m['id'], key, fld.get('kind')))
            if not fld.get('section') or '_' in str(fld.get('section')):
                problems.append(('section', m['id'], key, fld.get('section')))
            if fld.get('kind') == 'enum':
                cl = fld.get('choice_labels') or {}
                if not fld.get('choices') or any(c not in cl for c in fld['choices']):
                    problems.append(('choice_labels', m['id'], key))
            for k in ('description',):
                txt = fld.get(k, '')
                for b in BANNED_TEXT:
                    if b in txt: problems.append(('banned_text', m['id'], key, b))
        for k in ('summary', 'release_notes', 'help_text'):
            for b in BANNED_TEXT:
                if b in m.get(k, ''): problems.append(('banned_meta', m['id'], k, b))
        for c in m.get('commands', []):
            if len(c.get('examples') or []) < 2 or not c.get('detail'):
                problems.append(('command_meta', m['id'], c.get('name')))
    ok('manifest.labels_sections_enums_and_copy_clean', not problems, problems[:8])


def main():
    check_manifests()
    if WORK.exists(): shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    env = Env()
    try:
        env.start()
        # 1. 默认配置校验与默认值核对
        code_o, rep_o, _ = env.set_cfg('oai', {})
        code_a, rep_a, _ = env.set_cfg('ambient', {})
        po = env.plugin_state('oai'); pa = env.plugin_state('ambient')
        ok('default.config_errors_empty', code_o == 200 and code_a == 200 and rep_o.get('ok') and rep_a.get('ok') and po.get('config_errors') == [] and pa.get('config_errors') == [], (rep_o.get('errors'), rep_a.get('errors'), po.get('config_errors'), pa.get('config_errors')))
        ch_def = (po.get('config') or {}).get('chat', {})
        mf_def = (po.get('config') or {}).get('model_filter', {})
        ok('default.oai_chat_and_filter_defaults', ch_def.get('max_messages') == 40 and ch_def.get('max_searches') == 24 and ch_def.get('max_images') == 4 and mf_def.get('keep') == [] and mf_def.get('drop') == [], (ch_def, mf_def))

        # 2. model_filter：面板拉取、聊天 /% 列表过滤，显式房间模型不受阻
        code, r0 = env.panel_action('oai', 'oai_console', 'refresh_models')
        res0 = r0.get('result', {}) if isinstance(r0, dict) else {}
        p0 = next((p for p in res0.get('providers', []) if p.get('name') == 'demo'), {})
        ok('model_filter.empty_passthrough', code == 200 and p0.get('count') == 4 and set(p0.get('models', [])) == set(ALL_MODELS), p0)

        code, rep, _ = env.set_cfg('oai', {'model_filter': {'keep': ['alpha', 'gamma-pro'], 'drop': ['mini']}}, replace_keys=['model_filter'])
        code, r1 = env.panel_action('oai', 'oai_console', 'refresh_models', {'name': 'demo'})
        p1 = next((p for p in r1.get('result', {}).get('providers', []) if p.get('name') == 'demo'), {})
        ok('model_filter.keep_and_drop_substring', code == 200 and rep.get('ok') and sorted(p1.get('models', [])) == ['alpha-chat', 'gamma-pro'] and p1.get('count') == 2, (rep.get('errors'), p1))

        env.set_cfg('oai', {'model_filter': {'keep': ['*-chat'], 'drop': ['beta*']}}, replace_keys=['model_filter'])
        code, r2 = env.panel_action('oai', 'oai_console', 'refresh_models', {'name': 'demo'})
        p2 = next((p for p in r2.get('result', {}).get('providers', []) if p.get('name') == 'demo'), {})
        ok('model_filter.wildcard_and_drop_priority', sorted(p2.get('models', [])) == ['alpha-chat'], p2)

        # 换为只排除 mini，方便验证 alpha-mini 被过滤但房间可显式调用
        env.set_cfg('oai', {'model_filter': {'keep': [], 'drop': ['mini']}}, replace_keys=['model_filter'])
        code, rs = env.panel_action('oai', 'oai_console', 'room_save', {'name': '过滤房', 'model': 'demo/alpha-mini', 'tools': 'off', 'system_prompt': ''})
        room_created = code == 200 and rs.get('result', {}).get('ok')
        since = len(env.outbox('g-oai'))
        env.send('g-oai', '过滤房 你好呀')
        got_explicit = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'EXPLICIT-MODEL-OK' in t], 20)
        alpha_mini_calls = [r for r in env.reqs('alpha-mini') if '你好呀' in json.dumps(r['messages'], ensure_ascii=False)]
        ok('model_filter.explicit_room_model_not_blocked', room_created and bool(got_explicit) and len(alpha_mini_calls) >= 1, (rs.get('result'), got_explicit))

        since = len(env.outbox('g-oai'))
        env.send('g-oai', '/%')
        got_list = wait_until(lambda: next((t for t in env.new_texts('g-oai', since) if t.startswith('模型列表')), None), 15)
        ok('model_filter.chat_list_command_filtered', bool(got_list) and 'alpha-chat' in got_list and 'alpha-mini' not in got_list, got_list)

        # 3. chat.max_messages：调小与调大都真实改变发给模型的历史条数
        env.set_cfg('oai', {'chat': {'max_messages': 40, 'max_searches': 6, 'max_images': 4}}, replace_keys=['chat'])
        env.panel_action('oai', 'oai_console', 'room_save', {'name': '上下房', 'model': 'demo/ctx-model', 'tools': 'off', 'system_prompt': ''})
        for i in range(1, 6):
            since = len(env.outbox('g-oai'))
            env.send('g-oai', f'上下房 第{i}条')
            got = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'CTX-OK' in t], 20)
            if not got: break
        ctx_before = env.reqs('ctx-model')
        default_n = ctx_before[-1]['n_msgs'] if ctx_before else -1

        env.set_cfg('oai', {'chat': {'max_messages': 2, 'max_searches': 6, 'max_images': 4}}, replace_keys=['chat'])
        since = len(env.outbox('g-oai'))
        env.send('g-oai', '上下房 小窗口测试')
        got_small = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'CTX-OK' in t], 20)
        req_small = env.reqs('ctx-model')[-1]
        small_roles = [m.get('role') for m in req_small['messages']]

        env.set_cfg('oai', {'chat': {'max_messages': 7, 'max_searches': 6, 'max_images': 4}}, replace_keys=['chat'])
        since = len(env.outbox('g-oai'))
        env.send('g-oai', '上下房 中窗口测试')
        got_mid = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'CTX-OK' in t], 20)
        req_mid = env.reqs('ctx-model')[-1]
        ok('chat.max_messages_real_context_count', bool(got_small and got_mid) and default_n == 10 and req_small['n_msgs'] == 4 and small_roles == ['system', 'user', 'assistant', 'user'] and req_mid['n_msgs'] == 9, {'default_msgs': default_n, 'small_msgs': req_small['n_msgs'], 'small_roles': small_roles, 'mid_msgs': req_mid['n_msgs']})

        # 4. chat.max_images：单轮图片张数真实生效
        env.set_cfg('oai', {'chat': {'max_messages': 0, 'max_searches': 6, 'max_images': 1}}, replace_keys=['chat'])
        env.panel_action('oai', 'oai_console', 'room_save', {'name': '图房', 'model': 'demo/ctx-model', 'tools': 'off', 'system_prompt': ''})
        mport = STATE['mport']
        since = len(env.outbox('g-oai'))
        content1 = f'图房 看图A <img src="http://127.0.0.1:{mport}/img1.png"/><img src="http://127.0.0.1:{mport}/img2.png"/><img src="http://127.0.0.1:{mport}/img3.png"/>'
        env.send('g-oai', '图房 看图A', content=content1)
        g1 = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'CTX-OK' in t], 20)
        img_req1 = env.reqs('ctx-model')[-1]['image_parts']

        env.set_cfg('oai', {'chat': {'max_messages': 0, 'max_searches': 6, 'max_images': 3}}, replace_keys=['chat'])
        since = len(env.outbox('g-oai'))
        content2 = f'图房 看图B <img src="http://127.0.0.1:{mport}/img4.png"/><img src="http://127.0.0.1:{mport}/img5.png"/><img src="http://127.0.0.1:{mport}/img6.png"/>'
        env.send('g-oai', '图房 看图B', content=content2)
        g2 = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'CTX-OK' in t], 20)
        img_req2 = env.reqs('ctx-model')[-1]['image_parts']
        ok('chat.max_images_real_image_count', bool(g1 and g2) and img_req1 == 1 and img_req2 == 3, (img_req1, img_req2))

        # 5. chat.max_searches：工具/搜索循环步数真实生效
        env.set_cfg('oai', {'chat': {'max_messages': 40, 'max_searches': 2, 'max_images': 4}}, replace_keys=['chat'])
        env.panel_action('oai', 'oai_console', 'room_save', {'name': '步数房', 'model': 'demo/loop-model', 'tools': 'web', 'system_prompt': ''})
        loop_req_before = len(env.reqs('loop-model'))
        search_before = STATE['search_calls']
        since = len(env.outbox('g-oai'))
        env.send('g-oai', '步数房 循环工具甲')
        lim1 = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if '已达上限' in t], 25)
        loop_d1 = len(env.reqs('loop-model')) - loop_req_before
        search_d1 = STATE['search_calls'] - search_before

        env.set_cfg('oai', {'chat': {'max_messages': 40, 'max_searches': 4, 'max_images': 4}}, replace_keys=['chat'])
        loop_req_before = len(env.reqs('loop-model'))
        search_before = STATE['search_calls']
        since = len(env.outbox('g-oai'))
        env.send('g-oai', '步数房 循环工具乙')
        lim2 = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if '已达上限' in t], 25)
        loop_d2 = len(env.reqs('loop-model')) - loop_req_before
        search_d2 = STATE['search_calls'] - search_before
        ok('chat.max_searches_real_tool_steps', bool(lim1 and lim2) and (loop_d1, search_d1) == (2, 1) and (loop_d2, search_d2) == (4, 3), {'steps2': (loop_d1, search_d1), 'steps4': (loop_d2, search_d2)})

        # 6. request_stall_seconds：调小触发超时（且明确是静默超时上限），恢复后正常
        env.set_cfg('oai', {'chat': {'max_messages': 40, 'max_searches': 6, 'max_images': 4}, 'request_timeout_seconds': 180, 'request_stall_seconds': 240}, replace_keys=['chat'])
        env.panel_action('oai', 'oai_console', 'room_save', {'name': '慢房', 'model': 'demo/slow-model', 'tools': 'off', 'system_prompt': ''})
        with STATE['lock']: STATE['slow_mode'] = False
        since = len(env.outbox('g-oai'))
        env.send('g-oai', '慢房 正常速度')
        base_ok = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'STALL-NORMAL-OK' in t], 15)

        code, rep, _ = env.set_cfg('oai', {'request_stall_seconds': 2})
        stall_val = rep.get('config', {}).get('request_stall_seconds')
        with STATE['lock']: STATE['slow_mode'] = True
        since = len(env.outbox('g-oai'))
        t0 = time.time()
        env.send('g-oai', '慢房 现在会卡住')
        timeout_msgs = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if '超时' in t], 25)
        elapsed = time.time() - t0
        slow_texts = env.new_texts('g-oai', since)
        joined_err = ' | '.join(timeout_msgs or [])

        with STATE['lock']: STATE['slow_mode'] = False
        env.set_cfg('oai', {'request_stall_seconds': 240})
        since = len(env.outbox('g-oai'))
        env.send('g-oai', '慢房 恢复测试')
        rec_msgs = wait_until(lambda: [t for t in env.new_texts('g-oai', since) if 'STALL-NORMAL-OK' in t], 15)
        ok('request_stall_seconds.triggers_and_recovers', bool(base_ok) and code == 200 and stall_val == 2 and bool(timeout_msgs) and '等待上限 2 秒' in joined_err and 'SLOW-DONE' not in ' '.join(slow_texts) and elapsed < 25 and bool(rec_msgs), {'stall_cfg': stall_val, 'err': joined_err[:180], 'elapsed_s': round(elapsed, 2), 'recovered': bool(rec_msgs)})

        # 7. ambient：默认/线上典型配置保存无错、保留键读写与行为真实生效
        amb_typical = {
            'groups': ['g-amb-cfg'], 'gate_model': 'demo/amb-gate', 'reply_model': 'demo/amb-reply',
            'gate_fast': True, 'thinking': 'low', 'score_threshold': 55, 'cooldown_seconds': 0, 'max_per_hour': 50,
            'life_enabled': True, 'mood_enabled': True, 'sticker_max': 30,
            'scan_enabled': False, 'reflect_enabled': True, 'reflect_interval_minutes': 60, 'reflect_min_fresh': 40,
            'management_auto': True, 'management_groups': [], 'management_actions': ['recall', 'mute'], 'management_daily': 20,
            'learning': {'enabled': True, 'min_messages': 4, 'interval_minutes': 5, 'idle_seconds': 0},
            'peak': {'mode': 'normal', 'model': 'demo/amb-gate', 'swap_reply': False, 'windows': ['09:00-12:00']},
            'world': {'enabled': False, 'city': '宁波', 'age': 26, 'job': '上班', 'latitude': 29.87},
        }
        code, rep, _ = env.set_cfg('ambient', amb_typical)
        pa = env.plugin_state('ambient')
        ok('ambient.typical_config_valid_and_persisted', code == 200 and rep.get('ok') and rep.get('errors') == [] and pa.get('config_errors') == [] and (pa.get('config') or {}).get('score_threshold') == 55 and ((pa.get('config') or {}).get('learning') or {}).get('min_messages') == 4, (rep.get('errors'), pa.get('config_errors')))

        since = len(env.outbox('g-amb-cfg'))
        env.send('g-amb-cfg', '今天天气真不错，适合出去走走')
        amb_r1 = wait_until(lambda: [t for t in env.new_texts('g-amb-cfg', since) if 'AMB-REPLY-OK' in t], 20)

        env.set_cfg('ambient', {'score_threshold': 98})
        gate_before = len(env.reqs('amb-gate'))
        since = len(env.outbox('g-amb-cfg'))
        env.send('g-amb-cfg', '再说一句普通闲聊话试试门槛')
        time.sleep(3.5)
        gate_after = len(env.reqs('amb-gate'))
        silenced_texts = env.new_texts('g-amb-cfg', since)

        env.set_cfg('ambient', {'groups': ['other-group'], 'score_threshold': 55}, replace_keys=['groups'])
        gate_b2 = len(env.reqs('amb-gate'))
        env.send('g-amb-cfg', '换群白名单后这句话不应触发判定')
        time.sleep(2.0)
        gate_a2 = len(env.reqs('amb-gate'))

        env.set_cfg('ambient', {'groups': ['g-amb-cfg']}, replace_keys=['groups'])
        since = len(env.outbox('g-amb-cfg'))
        env.send('g-amb-cfg', '恢复群名单后再聊一句')
        amb_r2 = wait_until(lambda: [t for t in env.new_texts('g-amb-cfg', since) if 'AMB-REPLY-OK' in t], 20)
        ok('ambient.retained_switches_control_behavior', bool(amb_r1) and gate_after > gate_before and 'AMB-REPLY-OK' not in ' '.join(silenced_texts) and gate_a2 == gate_b2 and bool(amb_r2), {'first_reply': bool(amb_r1), 'gate_calls_on_high_threshold': (gate_before, gate_after), 'outbox_at_high_threshold': silenced_texts, 'gate_calls_outside_groups': (gate_b2, gate_a2), 'final_reply': bool(amb_r2)})

        # 8. OAI 供应商管理（面板 CRUD / 保存即拉取 / 密钥不回显 / 默认模型 / 引用保护 / 配置文件项隐藏）
        env.set_cfg('oai', {'model_filter': {'keep': [], 'drop': []}}, replace_keys=['model_filter'])
        mport = STATE['mport']
        code, saved = env.panel_action('oai', 'oai_console', 'provider_save', {
            'name': 'panelx', 'api_base': f'http://127.0.0.1:{mport}/v1', 'api_key': 'sk-panel-secret', 'fetch': True,
        })
        ps = saved.get('result', {}) if isinstance(saved, dict) else {}
        cfg_json = (env.root / 'data/plugins/oai/config.json').read_text(encoding='utf-8')
        secret_leak = 'sk-panel-secret' in json.dumps(saved, ensure_ascii=False)
        codev, pv = env.api('/api/plugins/oai/panel/oai_console')
        pdata = pv.get('data', {}) if isinstance(pv, dict) else {}
        px = next((p for p in pdata.get('providers', []) if p.get('name') == 'panelx'), {})
        ok('providers.save_fetch_and_hide_key', code == 200 and ps.get('ok') is True and ps.get('models_count') == 4 and ps.get('fetch_ok') is True and not secret_leak and px.get('key_set') is True and px.get('source_kind') == 'panel' and px.get('models_count') == 4 and 'sk-panel-secret' not in json.dumps(pv, ensure_ascii=False), (ps, px))
        code, newsaved = env.panel_action('oai', 'oai_console', 'provider_save', {
            'name': 'panelx', 'original_name': 'panelx', 'api_base': f'http://127.0.0.1:{mport}/v1', 'api_key': '', 'fetch': False,
        })
        cfg_json2 = (env.root / 'data/plugins/oai/config.json').read_text(encoding='utf-8')
        ok('providers.edit_blank_key_preserves_secret', code == 200 and newsaved.get('result', {}).get('ok') is True and newsaved.get('result', {}).get('key_set') is True and 'sk-panel-secret' in cfg_json2 and 'sk-panel-secret' not in json.dumps(newsaved, ensure_ascii=False), (newsaved,))
        code, badname = env.panel_action('oai', 'oai_console', 'provider_save', {'name': 'Bad Name', 'api_base': f'http://127.0.0.1:{mport}/v1', 'api_key': 'sk-bad'})
        code2, badurl = env.panel_action('oai', 'oai_console', 'provider_save', {'name': 'badurl', 'api_base': 'ftp://127.0.0.1', 'api_key': 'sk-bad'})
        code3, nokey = env.panel_action('oai', 'oai_console', 'provider_save', {'name': 'nokey', 'api_base': f'http://127.0.0.1:{mport}/v1'})
        ok('providers.validation_rejects_bad_input', code != 200 and code2 != 200 and code3 != 200, (code, code2, code3))
        code, sd = env.panel_action('oai', 'oai_console', 'set_default_model', {'model': 'panelx/alpha-chat'})
        codev, pv = env.api('/api/plugins/oai/panel/oai_console')
        pdata = pv.get('data', {}) if isinstance(pv, dict) else {}
        px = next((p for p in pdata.get('providers', []) if p.get('name') == 'panelx'), {})
        ok('providers.set_default_model_marks_provider', code == 200 and sd.get('result', {}).get('effective_default_model') == 'panelx/alpha-chat' and pdata.get('effective_default_model') == 'panelx/alpha-chat' and px.get('is_default') is True, (sd, px.get('is_default')))
        code, del_no = env.api('/api/plugins/oai/panel/oai_console/action/provider_delete', {'params': {'name': 'panelx'}, 'confirm': '移除供应商'})
        codec, del_yes = env.api('/api/plugins/oai/panel/oai_console/action/provider_delete', {'params': {'name': 'panelx', 'force': True}, 'confirm': '移除供应商'})
        dr = del_yes.get('result', {}) if isinstance(del_yes, dict) else {}
        ok('providers.delete_guards_references_then_force', code != 200 and codec == 200 and dr.get('ok') is True and dr.get('deleted') == 'panelx' and dr.get('cleared_default') is True and 'sk-panel-secret' not in json.dumps(del_yes, ensure_ascii=False), (code, dr))
        code, rstd = env.panel_action('oai', 'oai_console', 'set_default_model', {'model': ''})
        codev, pv = env.api('/api/plugins/oai/panel/oai_console')
        pdata = pv.get('data', {}) if isinstance(pv, dict) else {}
        ok('providers.reset_default_follows_config', code == 200 and rstd.get('result', {}).get('effective_default_model') == 'demo/alpha-chat' and pdata.get('use_model') == '', (rstd, pdata.get('effective_default_model')))
        code, del_cfg = env.api('/api/plugins/oai/panel/oai_console/action/provider_delete', {'params': {'name': 'cfgonly', 'force': True}, 'confirm': '移除供应商'})
        codev, pv = env.api('/api/plugins/oai/panel/oai_console')
        pdata = pv.get('data', {}) if isinstance(pv, dict) else {}
        names = [p.get('name') for p in pdata.get('providers', [])]
        ok('providers.delete_config_provider_hides_it', code == 200 and del_cfg.get('result', {}).get('ok') is True and del_cfg.get('result', {}).get('hidden') is True and 'cfgonly' not in names and 'sk-cfgonly-secret' not in json.dumps(del_cfg, ensure_ascii=False), (del_cfg, names))
        code, re_cfg = env.panel_action('oai', 'oai_console', 'provider_save', {'name': 'cfgonly', 'api_base': f'http://127.0.0.1:{mport}/v1', 'api_key': 'sk-cfgonly-new', 'fetch': False})
        codev, pv = env.api('/api/plugins/oai/panel/oai_console')
        pdata = pv.get('data', {}) if isinstance(pv, dict) else {}
        rc = next((p for p in pdata.get('providers', []) if p.get('name') == 'cfgonly'), {})
        ok('providers.re_add_overrides_config_provider', code == 200 and rc.get('source_kind') == 'override' and rc.get('key_set') is True, (rc,))
    except Exception as e:
        ok('suite.exception_free', False, repr(e))
        log = WORK / 'host.log'
        if log.exists():
            lines = [l for l in log.read_text(encoding='utf-8', errors='replace').splitlines()[-80:] if 'console ready' not in l and '?t=' not in l]
            print('HOST LOG TAIL (filtered):', '\n'.join(lines[-30:]), flush=True)
    finally:
        env.close()
    failed = [r for r in RESULTS if not r['ok']]
    print(f'SUMMARY: {len(RESULTS) - len(failed)}/{len(RESULTS)} passed', flush=True)
    (PREFIX / 'tmp' / 'impl-oai-ambient-cfg-config-truth-results.json').write_text(json.dumps({'passed': len(RESULTS) - len(failed), 'total': len(RESULTS), 'results': RESULTS}, ensure_ascii=False, indent=2), encoding='utf-8')
    return 1 if failed else 0

if __name__ == '__main__':
    raise SystemExit(main())
