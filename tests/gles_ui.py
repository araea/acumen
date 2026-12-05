#!/usr/bin/env python3
"""Exercise the actual GLES console assets against a loopback-only synthetic fixture."""
import copy
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'ledger/tests'))
from browser_smoke import driver, until

ASSETS = ROOT / 'res/console'
PLUGIN = dict(name='gles', display='GLES 仓库', section='feed', panel='gles', scoped=False,
              config={}, defaults={}, diff=[], on=False, commands=[], ledger_controls=[], summary='本机合成台账')
AT = '2000-01-02T00:00:00Z'
DOC = dict(id=1, doc_no='DEMO-' + '0123456789' * 10, kanban='DEMO-KANBAN', supplier='物产', kind='SOG',
           source='warehouse', server_id='demo', manual_fields=[], warehouse_state='pending',
           first_seen_at=AT, last_seen_at=AT, created_at=AT, confirmed_at=None, confirmed_by=None,
           categories='door,fog')
LINE = dict(source='manual', line_id='demo-1', code='DEMO-CODE', name='示例零件', qty='1.25',
            unit='件', category='fog', category_override='fog')


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, body, mime, status=200):
        self.send_response(status)
        self.send_header('Content-Type', mime)
        self.send_header('Content-Length', str(len(body)))
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(body)

    def output(self, obj, status=200):
        self.reply(json.dumps(obj).encode(), 'application/json', status)

    def do_GET(self):
        path = urlsplit(self.path).path
        state = self.server.state
        doc = state['doc']
        if path == '/api/plugins':
            self.output(dict(plugins=[PLUGIN], sections=[dict(id='feed', name='订阅与推送')]))
        elif path == '/api/plugins/gles':
            self.output(PLUGIN)
        elif path == '/api/overview':
            self.output(dict(bots=[], app={'started': 'fixture'}))
        elif path == '/api/gles/ledger':
            self.output(dict(initialized=True, today='2000-01-02', start='2000-01-02', end='2000-01-02', page=1,
                             page_size=30, hits=1, rows=[doc], sync=dict(stale=True, issue='合成分页失败', success_at=AT),
                             totals=dict(orders=1, pending=int(not doc['confirmed_at']), confirmed=int(bool(doc['confirmed_at'])),
                                         categories=[dict(id='door', name='门下装饰板', orders=1, units={'件': '1.25'}),
                                                     dict(id='fog', name='雾灯', orders=1, units={}, missing=True)])))
        elif path == '/api/gles/ledger/1':
            self.output(dict(doc=doc, lines=[state['line']], confirmation_revision=state['rev'], audit=[]))
        elif path == '/api/gles/shift':
            self.output(dict(authorized=False, text='合成夜班\n最后成功同步：未提供\n不可判断零单', outcome=None))
        elif path in ('/', '/app.js', '/app.css', '/theme.js', '/manifest.webmanifest'):
            name = path[1:] or 'index.html'
            body = (ASSETS / name).read_bytes()
            mime = {'html':'text/html', 'js':'text/javascript', 'css':'text/css'}.get(name.rsplit('.', 1)[1], 'application/json')
            if name == 'app.css':
                body = (ASSETS / 'tokens.css').read_bytes() + body
            self.reply(body, mime + '; charset=utf-8')
        else:
            self.output({}, 404)

    def do_POST(self):
        state = self.server.state
        obj = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        if self.path == '/api/gles/ledger/1/confirm' and obj['revision'] == state['rev']:
            state['doc'].update(confirmed_at=AT if obj['confirmed'] else None,
                                confirmed_by='合成本机控制台' if obj['confirmed'] else None)
            state['rev'] = (state['rev'] or 0) + 1
            self.output({'confirmed': obj['confirmed']})
        elif self.path == '/api/gles/ledger/1/line':
            assert obj['line_id'] == LINE['line_id']
            state['line'].update(obj)
            self.output({'saved': True})
        else:
            self.output({'error': '未在合成页面演练这项操作'}, 400)


def main():
    with ThreadingHTTPServer(('127.0.0.1', 0), Fixture) as server:
        server.state = dict(doc=copy.deepcopy(DOC), line=copy.deepcopy(LINE), rev=None)
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        url = f'http://127.0.0.1:{server.server_port}/?t=fixture#/plugins/gles'
        try:
            with driver() as browser:
                browser.view(320, 760)
                browser.go(url)
                def button(action):
                    return f'[data-kr="{action}"]'
                def body_has(text):
                    return text in browser.text('#kr-body')
                def click(selector):
                    browser.js('document.querySelector(arguments[0]).scrollIntoView({block:"center", behavior:"instant"})', selector)
                    browser.click(selector)
                def selected_contrast():
                    return browser.js('''
                      const selected = document.querySelector('.kr-toolbar [aria-pressed=true]');
                      const style = getComputedStyle(selected);
                      const canvas = document.createElement('canvas').getContext('2d');
                      const luminance = (value) => {
                        canvas.clearRect(0, 0, 1, 1);
                        canvas.fillStyle = value;
                        canvas.fillRect(0, 0, 1, 1);
                        const [r,g,b,a] = canvas.getImageData(0,0,1,1).data;
                        if (a !== 255) throw Error('Expected opaque color roles');
                        const f = (v) => (v/=255) <= .04045 ? v/12.92 : ((v+.055)/1.055)**2.4;
                        return .2126*f(r) + .7152*f(g) + .0722*f(b);
                      };
                      const a=luminance(style.color), b=luminance(style.backgroundColor);
                      return (Math.max(a,b)+.05)/(Math.min(a,b)+.05);
                    ''')
                until(lambda: body_has('数据可能不是最新'))
                assert 'GLES 仓库' in browser.text('main')
                assert browser.fits()
                assert browser.js('return [...document.querySelectorAll(".kr-toolbar button")].every(b=>b.offsetHeight>=44)')
                assert selected_contrast() >= 4.5
                click('[data-kr="category"][data-value="fog"]')
                until(lambda: '雾灯' in browser.text('#kr-list-title'))
                assert browser.js('return document.activeElement.dataset.value === "fog"')
                assert browser.js('return document.activeElement.getBoundingClientRect().bottom < document.querySelector("#nav").getBoundingClientRect().top')
                click(button('doc'))
                until(lambda: body_has('物料明细'))
                assert browser.text('#kr-doc-title').strip() == DOC['doc_no']
                assert browser.fits()
                click(button('confirm'))
                until(lambda: '已确认实际排序' in browser.text('#kr-state'))
                click(button('confirm'))
                until(lambda: '已撤销确认' in browser.text('#kr-state'))
                click(button('line-edit'))
                browser.js('document.querySelector("#kr-line [name=qty]").value="2.50"')
                click('#kr-line button[type=submit]')
                until(lambda: body_has('2.50'))
                click(button('back'))
                until(lambda: browser.js('return document.activeElement.dataset.kr === "doc"'))
                assert browser.js('return document.querySelector(\'[data-value="fog"]\').getAttribute("aria-pressed") === "true"')
                click(button('history'))
                until(lambda: browser.js('return !!document.querySelector("#kr-form")'))
                browser.js('document.querySelector("#kr-authority").closest("details").open=true')
                click(button('preview'))
                until(lambda: '不可判断零单' in browser.text('#kr-shift-report'))
                assert '当前目标未确认授权' in browser.text('#kr-shift-state')
                browser.cdp('Emulation.setEmulatedMedia', features=[dict(name='prefers-reduced-motion', value='reduce'),
                                                                     dict(name='prefers-color-scheme', value='dark')])
                assert selected_contrast() >= 4.5
                browser.js('document.documentElement.style.fontSize="200%"')
                assert browser.fits()
                assert browser.js('return getComputedStyle(document.querySelector("[data-kr=history]")).transitionDuration === "0s"')
                browser.view(1280, 900)
                browser.go(url)
                until(lambda: body_has('数据可能不是最新'))
                assert browser.fits()
        finally:
            server.shutdown()
            thread.join()
    print('GLES UI: 320 px, keyboard focus/return filter, confirmation undo, line edit, local shift preview, 200%/reduced motion, wide layout')


if __name__ == '__main__':
    main()
