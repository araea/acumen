"""Local Chromium fixture for the console smoke tests."""
import asyncio
import shutil
import tempfile
from contextlib import asynccontextmanager

from aiohttp import ClientSession
from welcome_review import port, until


@asynccontextmanager
async def chromium():
    chrome = shutil.which('chromium-browser') or shutil.which('chromium')
    assert chrome, 'Chromium is required'
    debug_port = port()
    with tempfile.TemporaryDirectory(prefix='acumen-browser-') as work:
        browser = await asyncio.create_subprocess_exec(chrome, '--headless=new', '--no-sandbox', '--disable-gpu',
            '--disable-dev-shm-usage', f'--remote-debugging-port={debug_port}', f'--user-data-dir={work}',
            'about:blank', stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL)
        try:
            async with ClientSession(base_url=f'http://127.0.0.1:{debug_port}') as client:
                async def pages():
                    try:
                        async with client.get('/json/list') as reply:
                            return await reply.json()
                    except OSError:
                        return []

                targets = await until(pages, lambda items: any(p['type']=='page' for p in items))
                page = next(p for p in targets if p['type']=='page')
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

                    try:
                        yield cdp, js
                    finally:
                        await ws.send_json(dict(id=seq+1, method='Browser.close'))
        finally:
            try:
                await asyncio.wait_for(browser.wait(), 4)
            except TimeoutError:
                browser.terminate()
            await browser.wait()
