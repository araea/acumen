#!/usr/bin/env python3
"""Isolated verification-review smoke test: all kicks go to a fake loopback Satori.

Run after building: python3 -m pip install aiohttp
                    python3 tests/welcome_review.py target/release/acumen [--browser]
"""

import asyncio
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import sys
import tempfile
import time

from aiohttp import ClientSession, web


def port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


async def until(read, ready, *, timeout=25):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = await read()
        if ready(result):
            return result
        await asyncio.sleep(0.2)
    raise AssertionError(f'Wait timed out, last result: {result}')


async def browser_check(work, console_port, token):
    chrome = shutil.which('chromium-browser') or shutil.which('chromium')
    assert chrome, 'Chromium is required for --browser'
    debug_port = port()
    browser = await asyncio.create_subprocess_exec(chrome, '--headless=new', '--no-sandbox', '--disable-gpu',
        '--disable-dev-shm-usage', f'--remote-debugging-port={debug_port}', f'--user-data-dir={work / "browser"}',
        'about:blank', stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL)
    try:
        async with ClientSession(base_url=f'http://127.0.0.1:{debug_port}') as client:
            async def targets():
                try:
                    async with client.get('/json/list') as response:
                        return await response.json()
                except OSError:
                    return []

            pages = await until(targets, lambda pages: any(p['type'] == 'page' for p in pages))
            page = next(p for p in pages if p['type'] == 'page')
            async with client.ws_connect(page['webSocketDebuggerUrl']) as ws:
                seq = 0

                async def cdp(method, **params):
                    nonlocal seq
                    seq += 1
                    await ws.send_json(dict(id=seq, method=method, params=params))
                    while True:
                        reply = await ws.receive_json(timeout=10)
                        if reply.get('id') == seq:
                            assert 'error' not in reply, reply
                            return reply['result']

                async def js(expression):
                    reply = await cdp('Runtime.evaluate', expression=expression, returnByValue=True)
                    assert 'exceptionDetails' not in reply, reply
                    return reply['result'].get('value')

                await cdp('Emulation.setDeviceMetricsOverride', width=320, height=760, deviceScaleFactor=1, mobile=False)
                await cdp('Page.navigate', url=f'http://127.0.0.1:{console_port}/?t={token}#/plugins/welcome')
                await until(lambda: js('document.querySelectorAll("[data-wr-member]:enabled").length'), lambda n: n == 3)
                assert await js('document.querySelector("#wr-kick").disabled')
                assert await js('document.querySelector(".wr-check").getBoundingClientRect().width >= 48')
                await js('document.querySelector("[data-wr-member]").click()')
                await js('document.querySelector("#wr-kick").focus(); document.querySelector("#wr-kick").click()')
                assert await js('document.activeElement.value === "cancel" && document.querySelector("#dialog").open')
                await js('document.querySelector("#dialog button[value=cancel]").click()')
                await until(lambda: js('document.activeElement.id'), lambda name: name == 'wr-kick')
                assert await js('!document.querySelector("#dialog").open')
                assert await js('document.querySelector(".wr-shelf").scrollWidth <= document.querySelector(".wr-shelf").clientWidth')
        print('welcome browser smoke ok: narrow layout, touch target, selection, cancel default and focus restoration')
    finally:
        browser.terminate()
        await browser.wait()


async def smoke(binary, work):
    exe = work / 'acumen'
    shutil.copy2(binary, exe)
    fake_port, console_port = port(), port()
    token = 'local-fixture-only'
    account = '10000'
    guild = {'id': '20000', 'name': '隔离测试群'}
    login = {'sn': 0, 'platform': 'red', 'adapter': 'fixture', 'status': 1, 'user': {'id': account, 'name': 'Bot'}}
    now = int(time.time())
    failed = now - 3 * 86400
    join = failed - 3600
    archive = work / 'data/welcome/verification-records.json'
    archive.parent.mkdir(parents=True)
    ids = [str(n) for n in range(10001, 10008)]
    quiet, speaks_later, promoted_later, spoken, unknown, exempt, rejoined = ids
    archive.write_text(json.dumps({'entries': [dict(self_id=account, group=guild['id'], user_id=uid, name=f'Member {uid}',
        revision=f'rev-{uid}', joined_at=join, failed_at=failed, mode='code', reason='timeout', attempts=0) for uid in ids]}))

    def member(uid, role='member', last=0, joined=join):
        return dict(user={'id': uid, 'name': f'Member {uid}'}, roles=[{'id': role}], last_sent_at=last * 1000, joined_at=joined * 1000)

    members = {uid: member(uid) for uid in ids}
    members[account] = member(account, 'admin')
    members[spoken] = member(spoken, last=now - 600)
    del members[unknown]['last_sent_at']
    members[rejoined] = member(rejoined, joined=now - 60)
    kicks, sockets = [], []
    # 第一次踢人后，故意让下一次「不重拉」的名单请求失败一次：复核应当等一会儿重试，
    # 而不是把整批停在半路。
    list_failures = [0]

    async def events(request):
        ws = web.WebSocketResponse()
        await ws.prepare(request)
        assert (await ws.receive_json())['op'] == 3
        await ws.send_json({'op': 4, 'body': {'logins': [login]}})
        sockets.append(ws)
        async for message in ws:
            if message.json().get('op') == 1:
                await ws.send_json({'op': 2, 'body': {}})
        return ws

    async def satori(request):
        kind = request.match_info['kind']
        body = await request.json()
        if kind == 'guild.list':
            return web.json_response({'data': [guild]})
        if kind == 'guild.get':
            return web.json_response(guild)
        if kind == 'guild.member.list':
            assert request.headers['Satori-User-ID'] == account
            if body.get('refresh'):
                assert body == {'guild_id': guild['id'], 'refresh': True}
            else:
                assert body == {'guild_id': guild['id']}
            if list_failures[0] > 0:
                list_failures[0] -= 1
                return web.json_response({'message': 'cannot fetch group members'}, status=500)
            return web.json_response({'data': list(members.values())})
        if kind == 'guild.member.kick':
            assert request.headers['Satori-User-ID'] == account
            assert body == {'guild_id': guild['id'], 'user_id': quiet, 'permanent': False}
            kicks.append(body['user_id'])
            del members[quiet]
            list_failures[0] = 1
            members[promoted_later]['roles'] = [{'id': 'admin'}]
            # Leave the platform timestamp untouched: the incoming event must protect this queued member.
            await sockets[0].send_json({'op': 0, 'body': {'sn': 1, 'type': 'message-created', 'timestamp': int(time.time() * 1000),
                'login': login, 'guild': guild, 'channel': {'id': guild['id'], 'type': 0}, 'user': {'id': speaks_later},
                'message': {'id': 'new-speech', 'content': '我在'}}})
            return web.json_response({})
        if kind == 'message.create':
            return web.json_response([{'id': 'fake-reply'}])
        return web.json_response({}, status=404)

    app = web.Application()
    app.router.add_get('/v1/events', events)
    app.router.add_post('/v1/{kind}', satori)
    server = web.AppRunner(app)
    await server.setup()
    await web.TCPSite(server, '127.0.0.1', fake_port).start()
    (work / 'config.toml').write_text(f'''command_prefix = ["/"]
[[bots]]
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{fake_port}"
[console]
enabled = true
bind = "127.0.0.1"
port = {console_port}
token = "{token}"
[welcome]
enabled = true
[welcome.verify]
enabled = true
action = "none"
[lurker]
enabled = false
exempt = ["{exempt}"]
[lurker.pace]
interval_seconds = 1
[recorder]
enabled = true
record_self = false
[ambient]
enabled = false
[ai_news]
enabled = false
[restart]
enabled = false
''')
    with (work / 'process.log').open('wb') as log:
        child = await asyncio.create_subprocess_exec(str(exe), cwd=work, stdout=log, stderr=log,
            env={**os.environ, 'ACUMEN_WAKE_LOCK': '0'})
        try:
            async with ClientSession(base_url=f'http://127.0.0.1:{console_port}', headers={'x-acumen-token': token}) as client:
                where = dict(account=account, platform='red', group=guild['id'])

                async def get(path, **kwargs):
                    async with client.get('/api/welcome/records' + path, **kwargs) as response:
                        response.raise_for_status()
                        return await response.json()

                async def overview():
                    try:
                        return await get('/groups')
                    except OSError:
                        return {}

                await until(overview, lambda data: any(g['connected'] for g in data.get('groups', [])))
                async with ClientSession() as unauthorized:
                    async with unauthorized.get(f'http://127.0.0.1:{console_port}/api/welcome/records/groups') as res:
                        assert res.status == 401
                review = await get('', params=where)
                assert [m['id'] for m in review['entries'] if m['selectable']] == ids[:3], review
                assert review['ticket'] and not review['blocked'], review
                if '--browser' in sys.argv:
                    await browser_check(work, console_port, token)
                    assert not kicks
                async with client.post('/api/welcome/records/kick', json={'ticket': review['ticket'], 'ids': [quiet, spoken]}) as res:
                    assert res.status == 400, await res.text()
                assert kicks == []
                review = await get('', params=where)
                async with client.post('/api/welcome/records/kick', json={'ticket': review['ticket'], 'ids': ids[:3]}) as res:
                    assert res.status == 200, await res.text()
                    job = await res.json()
                async with client.post('/api/welcome/records/kick', json={'ticket': review['ticket'], 'ids': [quiet]}) as res:
                    assert res.status == 400, await res.text()
                result = await until(lambda: get('/job', params=where), lambda data: (data['last'] or {}).get('id') == job['id'])
                assert {item['id']: item['result'] for item in result['last']['done']} == {
                    quiet: 'removed', speaks_later: 'spoke', promoted_later: 'skipped'}, result
                assert kicks == [quiet], kicks
                remaining = await get('', params=where)
                assert {entry['id'] for entry in remaining['entries']} == set(ids) - {quiet}, remaining
                print('welcome review smoke ok: authorization, selection, one-use confirmation, fresh membership, incoming speech and archive cleanup')
        except Exception:
            print((work / 'process.log').read_text()[-5000:], file=sys.stderr)
            raise
        finally:
            if child.returncode is None:
                child.send_signal(signal.SIGTERM)
                try:
                    await asyncio.wait_for(child.wait(), timeout=12)
                except asyncio.TimeoutError:
                    child.kill()
                    await child.wait()
            for ws in sockets:
                await ws.close()
            await server.cleanup()


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='acumen-welcome-review-') as temp:
        asyncio.run(smoke(Path(sys.argv[1]).resolve(), Path(temp)))
