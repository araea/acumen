"""Run from any directory: python /path/to/ledger/manage.py --help."""
import argparse
from datetime import timedelta
import getpass
import os
from pathlib import Path
import re
import socketserver
import sqlite3
import sys
from urllib.parse import urlsplit
from wsgiref.simple_server import WSGIRequestHandler, WSGIServer, make_server

import auth
import store as s
from app import LedgerApp

DEFAULT = Path.home()/'dev/acumen/data/kanban_remind/register/ledger.sqlite3'


class Quiet(WSGIRequestHandler):
    def log_message(self, *_args):
        pass

    def get_stderr(self):
        # Do not dump request URLs, headers, or tracebacks containing parameters.
        return NullLog()


class NullLog:
    def write(self, _text):
        pass

    def flush(self):
        pass


class Loopback(socketserver.ThreadingMixIn, WSGIServer):
    daemon_threads = True

    def get_request(self):
        sock, addr = super().get_request()
        sock.settimeout(12)
        return sock, addr


def copy_database(source, dest):
    s.checked_db(source)
    s.private(dest.parent, True)
    # Backup API includes committed WAL changes; never copy a live .sqlite3 file directly.
    dest.touch(mode=0o600, exist_ok=False)
    try:
        src = sqlite3.connect(source.absolute().as_uri()+'?mode=ro', uri=True)
        try:
            dst = sqlite3.connect(dest)
            try:
                if src.execute('PRAGMA user_version').fetchone()[0] != 1:
                    raise s.Invalid('备份不是支持的台账版本。')
                src.backup(dst)
                if dst.execute('PRAGMA integrity_check').fetchall() != [('ok',)]:
                    raise s.Invalid('SQLite 完整性校验失败。')
            finally:
                dst.close()
        finally:
            src.close()
    except BaseException:
        dest.unlink(missing_ok=True)
        raise


def sample(path, now):
    with s.connect(path, write=True) as db:
        if db.execute('SELECT EXISTS(SELECT 1 FROM docs) OR EXISTS(SELECT 1 FROM mappings) OR EXISTS(SELECT 1 FROM sync WHERE attempt_at IS NOT NULL)').fetchone()[0]:
            raise s.Invalid('演示数据只能写入空台账。')
        local = now.astimezone(s.SH)
        at = s.stamp(now)
        make = lambda ref, when, supplier: s.create(db, dict(ref=ref, doc_no='DEMO-PDO-' + ref, kanban='DEMO2000010100' + ref,
                          supplier=supplier, kind='SOG', created_at=when.strftime('%Y-%m-%dT%H:%M:%S')), 'demo-seed', at)
        first = make('01', local, '示例供应商甲')
        second = make('02', local, '示例供应商乙')
        previous = make('03', local - timedelta(days=1), '示例供应商丙')
        for code, cat in [('DEMO-A','door'), ('DEMO-B','rear-front'), ('DEMO-C','fog')]:
            s.map_category(db, dict(kind='code', value=code, category=cat), 'demo-seed', at)
        for id_, key, code, name, qty, unit in [(first,'L01','DEMO-A','门下装饰板','12','件'), (first,'L02','DEMO-B','后轮眉前段','5','套'),
             (second,'L01','DEMO-C','雾灯','4','件'), (second,'L02','DEMO-X','未知示例件','',''),
             (previous,'L01','DEMO-A','门下装饰板','3','件')]:
            s.put_line(db, id_, dict(line_id=key, code=code, name=name, qty=qty, unit=unit), 'demo-seed', at)
        s.confirm(db, [second, previous], 'demo-seed', at)
        db.execute("UPDATE sync SET success_at=?,attempt_at=?,issue='当前为合成样本，未连接仓库。'", (at,at))


def serve(path, port, https_origin, stale):
    if not 1 <= port <= 65535 or not 30 <= stale <= 7200:
        raise s.Invalid('端口或过期时限不正确。')
    origin = f'http://127.0.0.1:{port}'
    if https_origin:
        parsed = urlsplit(https_origin)
        if (parsed.scheme != 'https' or not re.fullmatch(r'[a-z0-9.-]+(?::[0-9]{1,5})?', parsed.netloc)
                or parsed.path or parsed.query or parsed.fragment or https_origin != f'https://{parsed.netloc}'):
            raise s.Invalid('请填写完整且不含路径的内网 HTTPS 基址。')
        origin = https_origin
    app = LedgerApp(path, origin, stale)
    if https_origin:
        try:
            from waitress import serve as production_serve
        except ImportError:
            raise s.Invalid('HTTPS 反代模式需要安装 waitress；参见部署说明。') from None
        print(f'排序单台账：{origin}（后端仅监听 127.0.0.1:{port}）', flush=True)
        production_serve(app, host='127.0.0.1', port=port, threads=4, channel_timeout=15,
                         max_request_header_size=16384, max_request_body_size=32768, expose_tracebacks=False)
    else:
        with make_server('127.0.0.1', port, app, server_class=Loopback, handler_class=Quiet) as server:
            print(f'排序单台账：{origin}（仅本机访问）', flush=True)
            server.serve_forever()


def main():
    os.umask(0o077)
    ap = argparse.ArgumentParser(description='排序单台账 · 本机维护命令')
    ap.add_argument('--db', type=Path, default=DEFAULT)
    commands = ap.add_subparsers(dest='cmd', required=True)
    commands.add_parser('init')
    account = commands.add_parser('account')
    account.add_argument('user')
    account.add_argument('role', choices=[*auth.ROLES, 'remove'])
    commands.add_parser('demo')
    server = commands.add_parser('serve')
    server.add_argument('--port', type=int, default=8765)
    server.add_argument('--https-origin')
    server.add_argument('--stale-seconds', type=int, default=300)
    backup = commands.add_parser('backup')
    backup.add_argument('destination', type=Path)
    restore = commands.add_parser('restore')
    restore.add_argument('backup_file', type=Path)
    args = ap.parse_args()
    path = args.db.expanduser().absolute()
    try:
        if args.cmd == 'init':
            s.init(path)
            print('SQLite 台账已初始化（schema v1）。')
        elif args.cmd == 'account':
            s.checked_db(path)
            users = path.with_name('accounts.json')
            if args.role == 'remove':
                auth.set_account(users, args.user)
            else:
                if not sys.stdin.isatty():
                    raise s.Invalid('请在本机终端交互输入密码，不要用重定向或命令行传密码。')
                password = getpass.getpass('输入台账密码（不回显）：')
                if password != getpass.getpass('再输入一次：'):
                    raise s.Invalid('两次密码不同。')
                auth.set_account(users, args.user, args.role, password)
            print('台账账号已更新。')
        elif args.cmd == 'demo':
            if path == DEFAULT.absolute() or path.name != 'demo.sqlite3':
                raise s.Invalid('演示须指定独立私有目录下的 demo.sqlite3，不能污染正式台账。')
            s.init(path)
            sample(path, s.now())
            print('合成数据已写入演示台账。')
        elif args.cmd == 'backup':
            copy_database(path, args.destination.expanduser())
            print('台账备份已完成且通过完整性校验。')
        elif args.cmd == 'restore':
            copy_database(args.backup_file.expanduser(), path)
            print('已恢复到新台账文件；不会覆盖原台账。')
        elif args.cmd == 'serve':
            serve(path, args.port, args.https_origin, args.stale_seconds)
    except KeyboardInterrupt:
        return 0
    except s.Invalid as exc:
        print(f'未完成：{exc}', file=sys.stderr)
        return 1
    except (OSError, sqlite3.Error, ValueError):
        print('未完成：检查数据库路径、私有权限、目标是否已经存在、端口和 SQLite 可用性。', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
