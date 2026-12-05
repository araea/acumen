"""Standalone WSGI app. No Acumen console, no warehouse client, no remote calls."""
import csv
import hmac
from http import HTTPStatus
from http.cookies import SimpleCookie, CookieError
import io
import json
from pathlib import Path
import re
import sqlite3
import sys
from urllib.parse import parse_qs, urlsplit, urlunsplit

import auth
import store as s
import views as v

WEB = Path(__file__).with_name('web')
ASSETS = {'/assets/app.css': ('app.css', 'text/css'), '/assets/app.js': ('app.js', 'text/javascript'),
          '/assets/icon.svg': ('icon.svg', 'image/svg+xml'), '/assets/icon-192.png': ('icon-192.png', 'image/png'),
          '/assets/icon-512.png': ('icon-512.png', 'image/png'), '/manifest.webmanifest': ('manifest.webmanifest', 'application/manifest+json'),
          '/sw.js': ('sw.js', 'text/javascript'), '/offline.html': ('offline.html', 'text/html')}
MESSAGES = {'signed-out': '已退出；请重新登录。', 'confirmed': '已记录实际排序。可在单据详情撤销。',
            'undone': '已撤销排序确认。', 'same': '记录未变化。', 'saved': '已保存到台账。',
            'removed': '补录明细已移除。', 'mapping': '分类映射已更新。'}
SECURITY = [('Cache-Control','no-store'), ('X-Content-Type-Options','nosniff'), ('X-Frame-Options','DENY'),
            ('Referrer-Policy','same-origin'), ('Cross-Origin-Resource-Policy','same-origin'),
            ('Content-Security-Policy',"default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'")]


class Error(Exception):
    def __init__(self, status, text):
        self.status = status
        self.text = text


def back_link(value, allow_detail=False, default='/'):
    if not value or len(value) > 2400 or not value.isascii() or not value.startswith('/') or any(ch in value for ch in '\\<>"\'\r\n\t '):
        return default
    try:
        p = urlsplit(value)
    except ValueError:
        return default
    if p.netloc or p.scheme or value.startswith('//'):
        return default
    if p.path not in ('/', '/history', '/maintain') and not (allow_detail and re.fullmatch(r'/doc/[1-9][0-9]{0,17}', p.path)):
        return default
    if p.fragment not in ('', 'orders', 'add-line'):
        return default
    return value


def notify(path, key):
    p = urlsplit(path)
    params = parse(p.query)
    params['notice'] = [key]
    return urlunsplit(('', '', p.path, v.link('', {k: value[-1] for k, value in params.items()})[1:], p.fragment))


def parse(q):
    if len(q) > 32768:
        raise Error(413, '请求太大。')
    return parse_qs(q, keep_blank_values=True, max_num_fields=80, errors='strict')


def doc_id(value):
    if not re.fullmatch(r'[1-9][0-9]{0,17}', value):
        raise s.Invalid('单据编号无效。')
    return int(value)


def response(body, status=200, mime='text/html; charset=utf-8', headers=()):
    if isinstance(body, str):
        body = body.encode()
    return status, [('Content-Type', mime), *headers], body


def json_response(data, status=200):
    return response(json.dumps(data, ensure_ascii=False), status, 'application/json; charset=utf-8')


def redirect(url, headers=()):
    return response('', 303, headers=[('Location', url), *headers])


def csv_value(value):
    value = str(value) if value is not None else ''
    if value.lstrip().startswith(('=', '+', '-', '@', '＝', '＋', '－', '＠')) or value.startswith(('\t','\r','\n')):
        return "'" + value
    return value


def csv_report(db, f):
    file = io.StringIO(newline='')
    w = csv.writer(file)
    write = lambda *row: w.writerow([csv_value(v) for v in row])
    write('统计口径', s.BASIS[f['basis']], '时区', 'Asia/Shanghai', '起始（含）', f['start'] if f['basis'] != 'undated' else '',
          '结束（含）', f['end'] if f['basis'] != 'undated' else '')
    write('单次计数', '单据号', '看板号', '服务端 ID', '供应商', '看板类型', '创建时间', '需求时间', '首次记录时间',
          '排序状态', '确认时间', '确认人', '仓库状态', '零件分类', '明细行号', '物料编码', '物料名称', '数量', '单位',
          '单据头来源', '人工修正字段', '明细来源')
    exported = 0
    for row in s.order_rows(db, f, paged=False):
        doc = s.public_doc(row)
        lines = s.lines(db, doc['id']) or [dict(category='unknown')]
        if f['category']:
            lines = [line for line in lines if line['category'] == f['category']]
        exported += len(lines)
        if exported > 50000:
            raise Error(422, '导出超过 5 万条明细，请缩小日期或筛选范围后分批导出。')
        for i, line in enumerate(lines):
            write(0 if i else 1, doc['doc_no'], doc['kanban'], doc['server_id'], doc['supplier'], doc['kind'],
                  s.display_time(doc['created_at']), s.display_time(doc['demand_at']), s.display_time(doc['first_seen_at']),
                  '已确认排序' if doc['confirmed_at'] else '待确认排序', s.display_time(doc['confirmed_at']), doc['confirmed_by'],
                  s.WAREHOUSE[doc['warehouse_state'] or 'unverified'], s.CATEGORIES[line['category']],
                  line.get('line_id'), line.get('code'), line.get('name'), line.get('qty'), line.get('unit'),
                  '仓库只读列表' if doc['source'] == 'warehouse' else '人工纸本', '、'.join(s.HEADER[k] for k in doc['manual_fields']),
                  {'warehouse':'仓库', 'manual':'人工'}.get(line.get('source'), '未提供'))
    return '\ufeff' + file.getvalue()


class LedgerApp:
    def __init__(self, path, origin, stale_seconds=300, clock=s.now):
        self.path = s.checked_db(path)
        self.origin = origin
        self.host = urlsplit(origin).netloc
        self.secure = origin.startswith('https:')
        self.cookie = '__Host-ledger_sid' if self.secure else 'ledger_sid'
        self.stale_seconds = stale_seconds
        self.clock = clock
        self.auth = auth.Sessions(path.with_name('accounts.json'))
        if not auth.accounts(self.auth.path):
            raise s.Invalid('请至少先建立一个台账账号。')
        with s.connect(path):
            pass

    def cookie_header(self, token):
        age = auth.SESSION_SECONDS if token else 0
        return ('Set-Cookie', f'{self.cookie}={token or ""}; Path=/; Max-Age={age}; HttpOnly; SameSite=Strict' + ('; Secure' if self.secure else ''))

    def token(self, env):
        try:
            cookies = SimpleCookie(env.get('HTTP_COOKIE', ''))
            token = cookies[self.cookie].value
            return token if re.fullmatch('[A-Za-z0-9_-]{43}', token) else ''
        except (CookieError, KeyError):
            return ''

    def dispatch(self, env):
        method, path = env['REQUEST_METHOD'], env['PATH_INFO']
        if env.get('HTTP_HOST') != self.host:
            raise Error(400, '访问地址不匹配，请使用部署说明中的台账地址。')
        if method not in ('GET', 'HEAD', 'POST'):
            raise Error(405, '不支持此请求方法。')
        if path in ASSETS and method in ('GET','HEAD'):
            name, kind = ASSETS[path]
            return response((WEB/name).read_bytes(), mime=kind + ('; charset=utf-8' if kind.startswith('text/') else ''))
        query = {k: value[-1] for k, value in parse(env.get('QUERY_STRING','')).items()}
        notice = MESSAGES.get(query.get('notice'), '')
        if method == 'POST':
            if env.get('HTTP_ORIGIN') != self.origin:
                raise Error(403, '请求来源不匹配，请从当前台账页面重新操作。')
            if env.get('CONTENT_TYPE','').split(';', 1)[0] != 'application/x-www-form-urlencoded':
                raise Error(415, '请使用台账表单提交。')
            length = int(env.get('CONTENT_LENGTH', '0') or '0')
            if not 0 < length <= 32768:
                raise Error(413, '表单为空或太大。')
            form_list = parse(env['wsgi.input'].read(length).decode('utf-8'))
            form = {k: value[-1] for k, value in form_list.items()}
        token = self.token(env)
        if path == '/login':
            if method != 'POST':
                return response(v.login(notice))
            user, password = form.get('user',''), form.get('password','')
            if len(user) > 48 or len(password) > 256:
                raise Error(400, '账号或密码格式不正确。')
            verdict, new_token = self.auth.login(user, password, token)
            if verdict == 'limited':
                return response(v.login('尝试次数过多，请等一分钟再试。'), 429, headers=[('Retry-After','60')])
            if verdict != 'ok':
                return response(v.login('账号或密码不正确。'), 401)
            return redirect('/', [self.cookie_header(new_token)])
        session = self.auth.get(token)
        if not session:
            if path.startswith('/api/'):
                return json_response({'error':'请先登录台账。'}, 401)
            if method == 'POST':
                return response(v.login('登录已过期，请重新登录。'), 401, headers=[self.cookie_header(None)])
            return redirect('/login', [self.cookie_header(None)])
        if path == '/session' and method in ('GET', 'HEAD'):
            return response('', 204)
        if path == '/logout' and method == 'POST':
            self.check_csrf(form, session)
            self.auth.logout(token)
            return redirect('/login?notice=signed-out', [self.cookie_header(None)])
        if path.startswith('/maintain') or path == '/export.csv' or method == 'POST':
            if session.role != 'maintainer':
                raise Error(403, '当前账号只读；此操作需要维护者权限。')
        at = self.clock()
        if method == 'POST':
            self.check_csrf(form, session)
            try:
                return self.mutate(path, form, form_list, session, s.stamp(at))
            except s.Invalid as error:
                return response(v.layout('未保存', f'<h1>未保存</h1><p class="notice warning" role="alert">{v.E(error)}</p>'
                                f'<a class="button tonal" href="{v.E(back_link(form.get("back"), True, "/maintain"))}">返回继续操作</a>', session), 400)
        day = at.astimezone(s.SH).date()
        with s.connect(self.path) as db:
            if path in ('/', '/history','/api/today','/api/orders','/export.csv'):
                today = path in ('/', '/api/today')
                args = {k: val for k, val in query.items() if k in ('category','status','supplier','q','basis','preset','anchor','start','end','page')}
                f = s.filters(args, day, today)
                f['today_only'] = today
                if path == '/export.csv':
                    return response(csv_report(db, f), mime='text/csv; charset=utf-8', headers=[('Content-Disposition','attachment; filename="sorting-ledger.csv"')])
                rows = list(s.order_rows(db, f))
                shown = s.summary(db, f)
                if today:
                    unfiltered = {**f, 'category':'', 'status':'', 'supplier':'', 'q':''}
                    result = shown if f == unfiltered else s.summary(db, unfiltered)
                    confirmed = s.summary(db, {**unfiltered, 'basis':'confirmed'})
                    sync = s.sync_info(db, at, self.stale_seconds)
                    if path == '/':
                        return response(v.today(result, confirmed, shown, sync, day.isoformat(), rows, f, args, session, notice))
                    return json_response({'date':day.isoformat(), 'timezone':'Asia/Shanghai', 'sync':sync,
                                          'created':result, 'confirmed':confirmed, 'matching':shown['total'],
                                          'page':f['page'], 'page_size':s.PAGE, 'orders':[s.public_doc(row) for row in rows]})
                if path == '/api/orders':
                    return json_response({'timezone':'Asia/Shanghai', 'filters':f, 'summary':shown,
                                          'page_size':s.PAGE, 'orders':[s.public_doc(row) for row in rows]})
                suppliers = [r[0] for r in db.execute('SELECT DISTINCT shown_supplier FROM effective_docs WHERE shown_supplier IS NOT NULL ORDER BY shown_supplier')]
                return response(v.history(shown, rows, suppliers, f, args, session, notice))
            match = re.fullmatch(r'/(doc|api/orders)/([1-9][0-9]{0,17})', path)
            if match:
                doc = self.lookup(db, int(match[2]))
                lines, audit = s.lines(db, doc['id']), s.history(db, doc['id'])
                if match[1] == 'doc':
                    revision = s.confirmation_revision(db, doc['id'])
                    return response(v.detail(doc, lines, audit, revision, back_link(query.get('back')), session, notice))
                return json_response({'document':s.public_doc(doc),'lines':lines,'audit':audit})
            if path == '/maintain':
                mappings = list(db.execute('SELECT * FROM mappings ORDER BY kind,value'))
                return response(v.maintain(mappings, s.history(db, None), session, notice))
        raise Error(404, '找不到此台账页面。')

    @staticmethod
    def check_csrf(form, session):
        token = form.get('csrf','')
        if not token.isascii() or not hmac.compare_digest(token, session.csrf):
            raise Error(403, '表单已过期，请刷新页面后重试。')

    @staticmethod
    def lookup(db, id_):
        row = s.fetch_doc(db, id_)
        if row is None:
            raise Error(404, '这张单据不存在。')
        return row

    def mutate(self, path, form, form_list, session, at):
        back = back_link(form.get('back'), allow_detail=True, default='/')
        actor = session.user
        with s.connect(self.path, write=True) as db:
            if path == '/maintain/new':
                id_ = s.create(db, form, actor, at)
                return redirect(notify(v.link(f'/doc/{id_}', {'back':'/maintain'}, '#add-line'), 'saved'))
            if path == '/maintain/mapping':
                changed = s.map_category(db, form, actor, at)
                return redirect(notify('/maintain', 'mapping' if changed else 'same'))
            if path in ('/confirm', '/undo'):
                ids = [doc_id(value) for value in form_list.get('id', [])]
                count = s.confirm(db, ids, actor, at, undo=path == '/undo', expected=form.get('expected'))
                msg = ('undone' if path == '/undo' else 'confirmed') if count else 'same'
                return redirect(notify(back, msg))
            m = re.fullmatch(r'/doc/([1-9][0-9]{0,17})/(header|line|remove)', path)
            if m:
                id_ = int(m[1])
                self.lookup(db, id_)
                if m[2] == 'header':
                    changed = s.correct(db, id_, form, actor, at)
                else:
                    changed = s.put_line(db, id_, form, actor, at, remove=m[2]=='remove')
                return redirect(notify(back, ('removed' if m[2]=='remove' else 'saved') if changed else 'same'))
        raise Error(404, '找不到此操作。')

    def __call__(self, env, start_response):
        try:
            code, headers, body = self.dispatch(env)
        except (ValueError, Error) as exc:
            status = exc.status if isinstance(exc, Error) else 400
            message = exc.text if isinstance(exc, Error) else str(exc) if isinstance(exc, s.Invalid) else '请求参数不正确。'
            code, headers, body = (json_response({'error':message}, status) if env.get('PATH_INFO','').startswith('/api/') else
                 response(v.layout('无法完成', f'<h1>{"无权限" if status == 403 else "无法完成请求"}</h1><p role="alert">{v.E(message)}</p><a class="button tonal" href="/">回到今日</a>'), status))
        except (OSError, sqlite3.Error):
            print('ledger: storage unavailable', file=sys.stderr)
            msg = '台账存储暂时不可用。请稍后刷新；未提交的改动不会保存。'
            code, headers, body = (json_response({'error':msg}, 503) if env.get('PATH_INFO','').startswith('/api/') else
                                  response(v.layout('暂不可用', f'<h1>台账暂不可用</h1><p role="alert">{msg}</p>'), 503))
        except Exception as exc:
            # Avoid forwarding details to WSGI server logs (request fields may be private).
            print(f'ledger: unexpected request failure ({type(exc).__name__})', file=sys.stderr)
            code, headers, body = response(v.layout('操作未完成', '<h1>操作未完成</h1><p role="alert">请查台账确认结果，或联系本机维护者。</p>'), 500)
        length = [] if code == 204 else [('Content-Length', str(len(body)))]
        start_response(f'{code} {HTTPStatus(code).phrase}', [*SECURITY, *headers, *length])
        return [b'' if env['REQUEST_METHOD'] == 'HEAD' else body]
