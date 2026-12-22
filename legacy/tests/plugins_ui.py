#!/usr/bin/env python3
"""Regression tests for plugin pages on WebViews without newer JS builtins."""
import asyncio
from pathlib import Path

from aiohttp import web
from browser import chromium
from welcome_review import port, until

ASSETS = Path(__file__).resolve().parents[1] / 'res/console'


async def smoke():
    sections = [dict(code=code, name=name, short=name, icon='extension', hint='测试分类')
                for code, name in [('group', '群管'), ('stats', '统计')]]
    plugins = [
        dict(name='anti_recall', display='防撤回', section='group', summary='有人撤回消息时把原文转存到指定频道。',
             config=dict(target='', private=True, operator_recalls=True, self_recalls=False,
                         forward_records=True, ignore_users=[], retention_minutes=10),
             labels=dict(private='私聊撤回也存', target='转存到', self_recalls='自己撤回的也存',
                         operator_recalls='管理员撤回的也存', forward_records='保留合并转发',
                         ignore_users='忽略这些人', retention_minutes='原文保留时长'),
             defaults=dict(private=False)),
        dict(name='stats', display='群统计', section='stats', summary='记录群聊统计。',
             config=dict(width=720, ranking_grid_over_bars=True, push_min_messages=2,
                         morning_recap_enabled=True, height=100)),
        dict(name='echo', display='回声', section='group', summary='原样回复', config={}),
    ]
    for plugin in plugins:
        plugin.update(on=True, commands=[], effect='保存后立即生效', diff=[], field_order=list(plugin['config']))

    async def asset(request):
        name = request.match_info.get('name', 'index.html')
        if name == 'app.css':
            css = (ASSETS / 'tokens.css').read_text() + (ASSETS / name).read_text()
            return web.Response(text=css, content_type='text/css')
        return web.FileResponse(ASSETS / name)

    async def api(request):
        name = request.match_info.get('name')
        if name == 'overview':
            return web.json_response(dict(bots=[], app={'started': 'fixture'}))
        if name == 'plugins':
            return web.json_response(dict(plugins=plugins, sections=sections))
        return web.json_response(next(p for p in plugins if name == 'plugins/' + p['name']))

    server = web.Application()
    server.router.add_get(r'/api/{name:overview|plugins(?:/\w+)?}', api)
    server.router.add_get('/', asset)
    server.router.add_get('/{name:[a-zA-Z0-9_.-]+}', asset)
    runner = web.AppRunner(server)
    await runner.setup()
    site = port()
    await web.TCPSite(runner, '127.0.0.1', site).start()
    try:
        async with chromium() as (cdp, js):
            await cdp('Page.enable')
            await cdp('Page.addScriptToEvaluateOnNewDocument', source="""
                delete Array.prototype.at;
                delete Object.hasOwn;
                delete String.prototype.replaceAll;
                delete window.structuredClone;
            """)
            for width, name in [(360, 'anti_recall'), (320, 'stats'), (1280, 'stats')]:
                await cdp('Emulation.setDeviceMetricsOverride', width=width, height=800, deviceScaleFactor=1, mobile=False)
                await cdp('Page.navigate', url=f'http://127.0.0.1:{site}/?t=fixture&w={width}#/plugins/{name}')
                await until(lambda: js('!!document.querySelector(".config, .page-title")'), bool)
                form = f'document.querySelector("form[data-config={name}]")'
                assert await js("!Array.prototype.at && !Object.hasOwn")
                assert await js(f'!!{form}'), await js('document.body.innerText.slice(-500)')
                assert await js('document.documentElement.scrollWidth <= innerWidth')
                if name == 'stats':
                    assert await js('document.querySelectorAll("form.config > fieldset").length') == 4
                else:
                    assert await js('document.querySelectorAll("form.config [data-setting]").length') == 7
                    await js('document.querySelector("[data-only-modified]").click()')
                    assert await js('document.querySelectorAll("form.config [data-setting]:not([hidden])").length') == 1
    finally:
        await runner.cleanup()
    print('Plugin UI passed: anti_recall, stats, filter, 320 / 360 / 1280 px without newer builtins')


if __name__ == '__main__':
    asyncio.run(smoke())
