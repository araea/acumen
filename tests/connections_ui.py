#!/usr/bin/env python3
"""Exercise the Connections page at mobile width using only mock local APIs.

Run: python3 tests/connections_ui.py (requires aiohttp and Chromium).
"""
import asyncio
from pathlib import Path

from aiohttp import web
from browser import chromium
from welcome_review import port, until


async def smoke():
    assets = Path(__file__).resolve().parents[1] / 'res/console'
    bots = [dict(module='satori_wx', protocol='satori', enabled=False, url='', has_token=False)]
    saved = []

    async def asset(request):
        name = request.match_info.get('name', 'index.html')
        if name == 'app.css':
            css = (assets / 'tokens.css').read_text() + (assets / name).read_text()
            return web.Response(text=css, content_type='text/css')
        return web.FileResponse(assets / name)

    async def settings(_):
        return web.json_response(dict(bots=bots, connections_pending=bool(saved),
                                      global_filter=dict(blacklist=[], whitelist=[])))

    async def save(request):
        change = await request.json()
        saved.append(change)
        if 'index' in change:
            index = change.pop('index')
            bots[index].update(change)
        else:
            bots.append(change | {'has_token': False})
        return web.json_response({'message': '已保存这条连接；改动在下次启动后生效。'})

    server = web.Application()
    server.router.add_get('/api/settings', settings)
    server.router.add_get('/api/overview', lambda _: web.json_response(dict(bots=[], app={'started': 'fixture'})))
    server.router.add_post('/api/settings/bot', save)
    server.router.add_get('/', asset)
    server.router.add_get('/{name:[a-zA-Z0-9_.-]+}', asset)
    runner = web.AppRunner(server)
    await runner.setup()
    site_port = port()
    await web.TCPSite(runner, '127.0.0.1', site_port).start()
    try:
        async with chromium() as (cdp, js):
            await cdp('Emulation.setDeviceMetricsOverride', width=320, height=720, deviceScaleFactor=1, mobile=False)
            await cdp('Page.navigate', url=f'http://127.0.0.1:{site_port}/?t=fixture#/settings/connections')
            await until(lambda: js('!!document.querySelector("#bot-0-body")'), bool)
            assert await js('document.querySelector("#bot-0-body").hidden')
            assert await js('document.querySelector(".bot-savebar button").disabled')
            await js('document.querySelector("button[name=enabled]").click()')
            assert await js('!document.querySelector("#bot-0-body").hidden && !document.querySelector(".bot-savebar button").disabled')
            assert await js('document.querySelector("[data-bot-state]").textContent.includes("未保存")')
            assert not saved
            await js('document.querySelector("[data-bot-toggle]").click(); document.querySelector(".bot-savebar button").click()')
            await until(lambda: js('!!document.querySelector("[data-connection-restart]")'), bool)
            assert bots[0]['enabled'] and await js('document.querySelector(".bot-savebar button").disabled')
            assert await js('document.querySelector(".connection-pending").scrollWidth <= document.querySelector(".connection-pending").clientWidth')
            await js('document.querySelector("[data-add-bot]").click(); const source=document.querySelector("#bot-new-source"); source.value="satori_qq"; source.dispatchEvent(new Event("change", {bubbles:true}));')
            assert await js('document.querySelector("#bot-new-protocol").disabled && document.querySelector("#bot-new-url-hint").textContent.includes("知弦")')
            await js('document.querySelector(\'[data-bot=""] button[type=submit]\').click()')
            await until(lambda: js('!!document.querySelector(\'[data-bot="1"]\')'), bool)
            assert bots[1]['module']=='satori_qq' and bots[1]['url']==''
    finally:
        await runner.cleanup()
    print('Connections UI smoke: expand on toggle, save when collapsed, restart banner, module preset, 320px layout')


if __name__ == '__main__':
    asyncio.run(smoke())
