import csv
from datetime import datetime, timedelta, timezone
from io import BytesIO, StringIO
import json
from pathlib import Path
import re
import secrets
import tempfile
import unittest
from urllib.parse import urlencode, urlsplit
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import auth
from app import LedgerApp
from manage import copy_database, sample
import store as s

ORIGIN = 'http://127.0.0.1:8765'
CLOCK = datetime(2026, 11, 23, 16, 1, tzinfo=timezone.utc)


class LedgerTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.path = Path(self.directory.name)/'demo.sqlite3'
        s.init(self.path)
        sample(self.path, CLOCK)
        self.password = secrets.token_urlsafe(16)
        self.accounts = self.path.with_name('accounts.json')
        auth.set_account(self.accounts, 'writer', 'maintainer', self.password)
        auth.set_account(self.accounts, 'reader', 'viewer', self.password)
        self.app = LedgerApp(self.path, ORIGIN, clock=lambda: CLOCK)
        self.cookie = self.csrf = ''

    def req(self, url, method='GET', data=None, origin=ORIGIN):
        p = urlsplit(url)
        encoded = urlencode(data or {}).encode()
        env = {'REQUEST_METHOD':method,'PATH_INFO':p.path,'QUERY_STRING':p.query,'HTTP_HOST':urlsplit(ORIGIN).netloc,
               'HTTP_COOKIE':self.cookie,'HTTP_ORIGIN':origin, 'CONTENT_TYPE':'application/x-www-form-urlencoded',
               'CONTENT_LENGTH':str(len(encoded)), 'wsgi.input':BytesIO(encoded)}
        self.status = None
        def capture(status, headers):
            self.status, self.headers = int(status.split()[0]), dict(headers)
        body = b''.join(self.app(env, capture)).decode()
        self.assertEqual(self.headers['Cache-Control'], 'no-store')
        return body

    def login(self, user='writer'):
        self.req('/login','POST', {'user':user, 'password':self.password})
        self.assertEqual(self.status, 303)
        self.cookie = self.headers['Set-Cookie'].split(';',1)[0]
        self.csrf = re.search(r'name="csrf" value="([^"]+)', self.req('/')).group(1)

    def api(self, url):
        result = json.loads(self.req(url))
        self.assertEqual(self.status, 200)
        return result

    def post(self, path, **data):
        return self.req(path, 'POST', {'csrf': self.csrf, **data})

    def test_midnight_multicategory_missing_and_units(self):
        self.login()
        data = self.api('/api/today')
        self.assertEqual(data['date'], '2026-11-24')
        self.assertEqual((data['created']['total'], data['created']['pending'], data['confirmed']['total']), (2,1,2))
        by_cat = data['created']['categories']
        self.assertEqual(by_cat['door']['units'], {'件':'12'})
        self.assertEqual(by_cat['rear-front']['units'], {'套':'5'})
        self.assertEqual(by_cat['unknown']['missing_quantity'], 1)
        self.assertEqual(sum(c['orders'] for c in by_cat.values()), 4)
        self.assertEqual(self.api('/api/orders?anchor=2026-11-23')['summary']['total'], 1)
        self.assertEqual(self.api('/api/orders?anchor=2026-11-23&basis=confirmed')['summary']['total'], 0)
        self.assertEqual(self.api('/api/orders?anchor=2026-11-24&basis=confirmed')['summary']['total'], 2)
        self.assertEqual(self.api('/api/orders?anchor=2026-11-24&q=demo-b&category=rear-front')['summary']['total'], 1)
        self.assertEqual(self.api('/api/orders?anchor=2026-11-24&preset=month')['summary']['total'], 3)

    def test_confirmation_batch_undo_race_and_audit(self):
        self.login()
        self.post('/confirm', id='1', back='/doc/1?back=%2Fhistory')
        self.assertEqual(self.status, 303)
        row = self.api('/api/orders/1')['document']
        self.assertEqual(row['confirmed_by'], 'writer')
        self.assertIsNone(row['warehouse_state'])
        self.post('/confirm', id='1')
        audit = self.api('/api/orders/1')['audit']
        rev = audit[0]['id']
        self.assertEqual([a['action'] for a in audit].count('confirm'), 1)
        self.post('/undo', id='1', expected=rev)
        self.assertEqual(self.status, 303)
        self.assertIsNone(self.api('/api/orders/1')['document']['confirmed_at'])
        self.post('/confirm', id='1')
        self.post('/undo', id='1', expected=rev)
        self.assertEqual(self.status, 400)  # Same second, different confirmation event.
        self.assertEqual(self.api('/api/orders/1')['document']['confirmed_by'], 'writer')
        self.req('/confirm','POST', [('csrf',self.csrf),('id','1'),('id','2')])
        self.assertEqual(self.status, 303)
        self.assertEqual(self.api('/api/today')['created']['pending'], 0)

    def test_viewer_protection_csrf_logout_and_no_console(self):
        self.login('reader')
        self.assertNotIn('href="/maintain"', self.req('/'))
        for url in ('/maintain','/export.csv'):
            self.req(url)
            self.assertEqual(self.status, 403)
        self.post('/confirm', id='1')
        self.assertEqual(self.status, 403)
        self.post('/doc/1/line', line_id='L01', name='示例')
        self.assertEqual(self.status, 403)
        self.req('/api/kanban_remind')
        self.assertEqual(self.status, 404)
        self.req('/logout','POST', {'csrf':self.csrf}, origin='https://elsewhere.invalid')
        self.assertEqual(self.status, 403)
        self.req('/logout','POST', {'csrf':'invalid'})
        self.assertEqual(self.status, 403)
        self.post('/logout')
        self.assertEqual(self.status, 303)
        self.req('/api/today')  # Replaying the old browser cookie does not restore login.
        self.assertEqual(self.status, 401)

    def test_dedup_overlays_mapping_and_backup(self):
        self.login()
        data = {'ref':'paper-extra', 'doc_no':'=DEMO-SAFE', 'created_at':'2026-11-24T00:00'}
        self.post('/maintain/new', **data)
        self.assertEqual(self.status, 303)
        self.post('/maintain/new', **data)
        self.assertEqual(self.status, 400)
        for _ in range(2):
            self.post('/doc/4/line', line_id='L1', code='DEMO-A', name='演示件', qty='4.2500', unit='盒')
            self.assertEqual(self.status, 303)
        self.post('/doc/4/line', line_id='L2', code='X', name='未核实的前轮眉后段')
        self.post('/doc/4/header', supplier='人工供应商')
        row = self.api('/api/orders/4')
        self.assertEqual(len(row['lines']), 2)
        self.assertEqual([r['category'] for r in row['lines']], ['door','unknown'])
        self.assertEqual(row['document']['supplier'], '人工供应商')
        self.assertEqual(sum(a['action']=='line' for a in row['audit']), 2)
        self.assertEqual(self.api('/api/today')['created']['categories']['door']['units'], {'件':'12', '盒':'4.25'})
        self.post('/maintain/mapping', kind='alias', value='未核实的前轮眉后段', category='rear-rear')
        self.assertEqual(self.api('/api/orders/4')['lines'][1]['category'], 'rear-rear')
        report = self.req('/export.csv?anchor=2026-11-24')
        self.assertEqual(self.status, 200)
        rows = list(csv.reader(StringIO(report.removeprefix('\ufeff'))))
        self.assertEqual(sum(int(r[0]) for r in rows[2:]), 3)
        self.assertTrue(any(row[1] == "'=DEMO-SAFE" for row in rows[2:]))
        self.assertTrue(any(row[17:19] == ['4.25','盒'] for row in rows[2:]))
        backup = self.path.with_name('backup.sqlite3')
        restore = self.path.with_name('restored.sqlite3')
        copy_database(self.path, backup)
        copy_database(backup, restore)
        self.app = LedgerApp(restore, ORIGIN, clock=lambda: CLOCK)
        self.login()
        self.assertEqual(self.api('/api/today')['created']['total'], 3)
        self.assertEqual(self.api('/api/orders/4')['document']['supplier'], '人工供应商')

    def test_partial_and_missing_sync_do_not_imply_no_orders(self):
        self.login()
        with s.connect(self.path, write=True) as db:
            db.execute("UPDATE sync SET issue='仓库分页不完整'")
        data = self.api('/api/today')
        self.assertTrue(data['sync']['stale'])
        self.assertEqual(data['created']['total'], 2)
        with s.connect(self.path, write=True) as db:
            db.execute('UPDATE sync SET success_at=NULL')
        self.app.clock = lambda: CLOCK + timedelta(days=1)
        self.assertIn('不能判断今天是否有出单', self.req('/'))

    def test_recent_poll_before_shanghai_midnight_is_not_fresh(self):
        self.login()
        end = s.stamp(CLOCK - timedelta(minutes=2))
        with s.connect(self.path, write=True) as db:
            db.execute('UPDATE sync SET through=?,success_at=?,issue=NULL', (end, end))
        self.assertTrue(self.api('/api/today')['sync']['stale'])
        with s.connect(self.path, write=True) as db:
            db.execute('UPDATE sync SET through=?,success_at=?', (s.stamp(CLOCK), s.stamp(CLOCK)))
        self.assertFalse(self.api('/api/today')['sync']['stale'])

    def test_login_session_revoked_on_account_change(self):
        self.login()
        auth.set_account(self.accounts, 'writer', 'viewer', secrets.token_urlsafe(16))
        self.req('/api/today')
        self.assertEqual(self.status, 401)


def lum(hexcolor):
    srgb = [int(hexcolor[i:i+2],16)/255 for i in (1,3,5)]
    return sum(w*(v/12.92 if v <= .04045 else ((v+.055)/1.055)**2.4) for v,w in zip(srgb,(.2126,.7152,.0722)))


class ContrastTest(unittest.TestCase):
    def test_text_pairs_light_and_dark(self):
        css = (Path(__file__).resolve().parents[1]/'web/app.css').read_text()
        palettes = [{k:v for k,v in re.findall(r'--([a-z-]+):(#[0-9a-f]{3,6})(?:;|\s)', p)}
                    for p in css.split(':root {')[1:3]]
        self.assertEqual(len(palettes), 2)
        for palette in palettes:
            def hex_(v):
                return v if len(v)==7 else '#'+''.join(ch*2 for ch in v[1:])
            for a,b in [(a,b) for a in ('on-surface','on-surface-variant','primary') for b in ('surface','surface-raised','surface-container','surface-container-high')]+[
                ('primary','on-primary'),('primary-container','on-primary-container'),('secondary-container','on-secondary-container'),
                ('tertiary-container','on-tertiary-container'),('success-container','on-success-container'),('error-container','on-error-container')]:
                dark, light = sorted([lum(hex_(palette[a])),lum(hex_(palette[b]))])
                self.assertGreaterEqual((light+.05)/(dark+.05), 4.5, (a,b))


if __name__ == '__main__':
    unittest.main()
