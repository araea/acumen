"""Run against real local Chromium/ChromeDriver; no production database or account."""
from contextlib import contextmanager
import json
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import tempfile
from threading import Thread
import time
import urllib.error
import urllib.request
from wsgiref.simple_server import make_server

from test_ledger import auth, s, LedgerApp, sample, CLOCK
from manage import Quiet, Loopback


def until(fn, seconds=12):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        try:
            result = fn()
            if result:
                return result
        except (urllib.error.URLError, RuntimeError):
            pass
        time.sleep(.12)
    raise AssertionError('Timed out waiting for expected browser state')


class Driver:
    def __init__(self, port, binary):
        self.base = f'http://127.0.0.1:{port}'
        until(lambda: self.request('/status'))
        self.id = self.request('/session', {'capabilities': {'alwaysMatch': {'browserName': 'chrome',
            'goog:chromeOptions': {'binary':binary, 'args':['--headless=new','--no-sandbox','--disable-gpu',
                '--no-first-run','--disable-background-networking','--disable-component-update','--no-proxy-server']}}}})['sessionId']

    def request(self, url, payload=None, method=None):
        req = urllib.request.Request(self.base+url, json.dumps(payload).encode() if payload is not None else None,
                                     {'Content-Type':'application/json'}, method=method)
        try:
            with urllib.request.urlopen(req, timeout=16) as response:
                return json.load(response)['value']
        except urllib.error.HTTPError as error:
            result = json.load(error)['value']
            raise RuntimeError(f'WebDriver {url.rsplit("/",1)[-1]}: {result.get("message", "unknown error").splitlines()[0]}') from None

    def call(self, route, payload=None, method=None):
        return self.request(f'/session/{self.id}{route}', payload, method)

    def cdp(self, cmd, **params):
        return self.call('/goog/cdp/execute', {'cmd':cmd,'params':params})

    def js(self, script, *args):
        return self.call('/execute/sync', {'script':script,'args':args})

    def click(self, selector):
        element = self.call('/element', {'using':'css selector', 'value':selector})
        self.call('/element/'+next(iter(element.values()))+'/click', {})

    def view(self, width, height, mobile=False):
        self.cdp('Emulation.setDeviceMetricsOverride', width=width, height=height, deviceScaleFactor=1, mobile=mobile)

    def go(self, url):
        self.call('/url', {'url':url})

    def text(self, selector):
        return self.js('return document.querySelector(arguments[0])?.textContent || ""', selector)

    def fits(self):
        return self.js('const main=document.querySelector("main"); return document.documentElement.scrollWidth <= document.documentElement.clientWidth && main.scrollWidth <= main.clientWidth')


@contextmanager
def driver():
    chrome = shutil.which('chromium-browser') or shutil.which('chromium') or shutil.which('google-chrome')
    chromedriver = shutil.which('chromedriver')
    if not (chrome and chromedriver):
        raise SystemExit('Chromium and matching ChromeDriver are required')
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = sock.getsockname()[1]
    process = subprocess.Popen([chromedriver, f'--port={port}', '--allowed-ips=127.0.0.1'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        d = Driver(port, chrome)
        try:
            yield d
        finally:
            d.call('', method='DELETE')
    finally:
        process.terminate()
        process.wait(timeout=8)


class SwitchableHandler(Quiet):
    def parse_request(self):
        # Drop at receipt, even if Chrome had preconnected before the offline transition.
        return not self.server.offline and super().parse_request()


def main():
    with tempfile.TemporaryDirectory() as td, make_server('127.0.0.1', 0, None, server_class=Loopback, handler_class=SwitchableHandler) as web:
        web.offline = False
        password = secrets.token_urlsafe(20)
        path = Path(td)/'demo.sqlite3'
        s.init(path)
        sample(path, CLOCK)
        long_order = 'DEMO-PDO-01-' + '0123456789' * 9
        with s.connect(path, write=True) as db:
            db.execute('UPDATE docs SET doc_no=? WHERE id=1', (long_order,))
        auth.set_account(path.with_name('accounts.json'), 'demo-maintainer', 'maintainer', password)
        origin = f'http://127.0.0.1:{web.server_port}'
        web.set_app(LedgerApp(path, origin, clock=lambda: CLOCK))
        thread = Thread(target=web.serve_forever, daemon=True)
        thread.start()
        try:
            with driver() as d:
                d.view(320, 720, True)
                d.go(origin+'/')
                assert d.text('h1') == '登录台账'
                d.js('document.querySelector("[name=user]").value="demo-maintainer"; '
                     'document.querySelector("[name=password]").value=arguments[0]', password)
                d.click('button[type=submit]')
                assert d.text('h1') == '今日'
                assert d.fits() and d.text('.total strong') == '2'
                d.cdp('Input.dispatchKeyEvent', type='keyDown', key='Tab', code='Tab', windowsVirtualKeyCode=9)
                d.cdp('Input.dispatchKeyEvent', type='keyUp', key='Tab', code='Tab', windowsVirtualKeyCode=9)
                assert d.js('return document.activeElement.matches(":focus-visible") && getComputedStyle(document.activeElement).outlineStyle === "solid"')
                ax = d.cdp('Accessibility.getFullAXTree')['nodes']
                assert any(n.get('role',{}).get('value') == 'navigation' and n.get('name',{}).get('value') == '主导航' for n in ax)
                assert d.js('return [...document.querySelectorAll(".nav a")].every(a => a.getBoundingClientRect().height >= 44 && a.getBoundingClientRect().width >= 44)')
                d.click('.category-grid a:first-child')
                assert '门下装饰板' in d.text('.selected-label')
                d.click('.order-id a')
                assert d.text('h1') == long_order and d.fits()
                assert len(d.js('return [...document.querySelectorAll(".line h3").values()].map(e=>e.textContent)')) == 2
                d.click('a[href*="#orders"].button')
                assert d.text('h1') == '今日' and '门下装饰板' in d.text('.selected-label')
                assert d.fits()
                # The on-screen keyboard focus target is not covered by the bottom tab bar.
                assert d.js('const a=document.querySelector(".order-id a"); a.focus(); '
                            'return a.getBoundingClientRect().bottom <= document.querySelector(".nav").getBoundingClientRect().top;')
                d.click('.order-id a')
                d.click('form[action="/confirm"] button')
                assert '已记录实际排序' in d.text('.notice')
                d.click('form[action="/undo"] button')
                assert '已撤销排序确认' in d.text('.notice')
                d.click('.nav a[href="/history"]')
                d.js('const f=document.querySelector(".filters"); f.elements.preset.value="week";'
                     'f.elements.preset.dispatchEvent(new Event("change")); f.elements.q.value="DEMO-B";')
                d.click('.filters button[type=submit]')
                until(lambda: d.text('#orders-title') == '单据 · 1 单')
                d.click('.order-id a')
                assert d.fits() and d.text('h1') == long_order
                d.click('main a[href^="/history?"]')
                assert d.js('return document.querySelector("[name=q]").value') == 'DEMO-B'
                assert d.js('return document.querySelector("[name=preset]").value') == 'week'
                d.cdp('Emulation.setEmulatedMedia', features=[{'name':'prefers-color-scheme','value':'dark'},
                                                            {'name':'prefers-reduced-motion','value':'reduce'}])
                assert d.js('return getComputedStyle(document.documentElement).getPropertyValue("--surface").trim()') == '#111827'
                d.js('document.documentElement.style.fontSize="200%";')
                assert d.fits()
                d.view(1280, 900)
                d.go(origin+'/')
                assert d.js('return getComputedStyle(document.querySelector("table")).display') == 'table'
                # Wait for the service worker and confirm its cache excludes documents and APIs.
                until(lambda: d.js('return !!navigator.serviceWorker.controller'))
                saved = d.call('/execute/async', {'script': 'const done=arguments[0]; caches.keys().then(k=>caches.open(k[0])).then(c=>c.keys()).then(r=>done(r.map(x=>new URL(x.url).pathname)))', 'args':[]})
                assert '/offline.html' in saved and all(p.startswith('/assets/') or p in ['/offline.html','/manifest.webmanifest'] for p in saved)
                web.offline = True
                d.go(origin+'/doc/1?offline-check=1')
                until(lambda: '暂时连不上台账' in d.text('h1'), 4)
                assert 'DEMO-PDO' not in d.text('main')
                web.offline = False
                d.go(origin+'/doc/1')
                assert d.text('h1') == long_order
                d.click('form[action="/logout"] button')
                assert d.text('h1') == '登录台账'
                d.call('/back', {})
                until(lambda: d.text('h1') == '登录台账')
                assert 'DEMO-PDO' not in d.text('main')
        finally:
            web.shutdown()
            thread.join(timeout=3)
    print('Chromium: 320 px 今日→分类→单据→返回、筛选保留、确认/撤销、焦点、暗色、200% 文本、桌面表格、离线缓存及退出通过')


if __name__ == '__main__':
    main()
