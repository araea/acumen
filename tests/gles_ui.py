#!/usr/bin/env python3
"""离线检查 320px / 大字号下的排序台、复制和自动刷新。

cargo build --release --locked
python3 tests/gles_ui.py target/release/acumen [历史 orders.sqlite3 路径]

传入历史库时，SQLite 只读备份到隔离目录，不输出单据内容。
"""

import asyncio
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from aiohttp import ClientSession

from welcome_review import port, until


def order(seq, part, supplier, kind, created, board=None, pending=False):
    head = dict(id=f"ui-{seq:02}", outbound=f"OUT-{seq}", board=board or f"RLN-UI-{seq}",
                kind=kind, part=f"1P04-PX-{part}-Y01", created=created, demand="",
                suppliers=[supplier], status="2")
    lines = None if pending else [dict(pos="1", code=f"MAT-{seq:02}", name="脱敏物料", qty="2",
                                      unit="EA", supplier=supplier, csn="", seq="9001", location="")]
    return head["id"], created, json.dumps(head), json.dumps(lines) if lines else None, "quiet", ""


def snapshot(path, historical):
    path.parent.mkdir(parents=True)
    now = int(time.time())
    start = (now + 3600) // 86400 * 86400 - 3600 - 86400
    night, midnight = start + 43200, start + 17 * 3600
    with sqlite3.connect(path) as db:
        if historical:
            with sqlite3.connect(f"{historical.resolve().as_uri()}?mode=ro", uri=True) as source:
                source.backup(db)
            return night
        db.executescript(
            "CREATE TABLE orders(id TEXT PRIMARY KEY,created INTEGER NOT NULL,head TEXT NOT NULL,"
            "board TEXT,detail_due INTEGER NOT NULL DEFAULT 0,delivery TEXT NOT NULL,target TEXT NOT NULL);"
            "CREATE TABLE marker(k TEXT PRIMARY KEY,v INTEGER NOT NULL);"
        )
        db.executemany("INSERT INTO orders(id,created,head,board,delivery,target) VALUES(?,?,?,?,?,?)", [
            order(1, "右前门下装饰板", "物产", "SOO", night, "RLN-UI-" + "1" * 42),
            order(2, "左前门下装饰板", "物产", "SOO", night),
            order(3, "左后门下装饰板", "物产", "SOO", night),
            order(4, "左后门下装饰板", "物产", "SOO", night),
            order(5, "右后门下装饰板", "物产", "SOO", night + 1, pending=True),
            order(6, "L后轮眉后段", "物产", "SOO", midnight - 2),
            order(7, "R后轮眉后段", "物产", "SOO", midnight - 1),
            order(8, "R后轮眉后段", "物产", "SOO", midnight),
            order(9, "L后段轮眉", "物产", "SOO", night + 2, "RLN-UI-SHARED"),
            order(10, "L后段轮眉", "乔路铭", "SOG", night + 2, "RLN-UI-SHARED"),
            order(11, "雾灯装饰罩", "美辰", "SOG", night + 3, pending=True),
            order(12, "左前轮眉", "物产", "SOO", night + 4),
        ])
        db.executemany("INSERT INTO marker VALUES(?,?)", [("through", now), ("since", now)])
    return night


async def run(binary, historical=None):
    chrome = shutil.which("chromium-browser") or shutil.which("chromium")
    assert chrome, "Chromium is required"
    with tempfile.TemporaryDirectory(prefix="acumen-gles-") as tmp:
        work = Path(tmp)
        exe = work / "acumen"
        shutil.copy2(binary, exe)
        db_path = work / "data/gles/orders.sqlite3"
        night = snapshot(db_path, historical)
        site_port, debug_port = port(), port()
        origin = f"http://127.0.0.1:{site_port}"
        token = "gles-ui-test"
        # 只模拟 Termux:API 的 Wi-Fi 探针：保持待机，不做仓库/微信连接。
        probe = work / "termux-wifi-connectioninfo"
        probe.write_text(f'#!{shutil.which("sh")}\nprintf \'%s\\n\' \'{{"ssid":"Test offline"}}\'\n')
        probe.chmod(0o700)
        (work / "config.toml").write_text(f'''command_prefix = ["/"]
bots = []
[ctl]
enabled = true
[gles]
enabled = true
wifi_ssid = "Test warehouse"
target = ""
[console]
bind = "127.0.0.1"
enabled = true
port = {site_port}
token = "{token}"
''')
        child = subprocess.Popen([str(exe), "--console"], cwd=work, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.STDOUT, env={**os.environ, "ACUMEN_WAKE_LOCK": "0",
                                 "ACUMEN_HOME": tmp, "PATH": f'{tmp}:{os.environ["PATH"]}'})
        browser = None
        try:
            browser = await asyncio.create_subprocess_exec(
                chrome, "--headless=new", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage",
                f"--remote-debugging-port={debug_port}", f"--user-data-dir={work}/browser", "about:blank",
                stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL,
            )
            async with ClientSession() as client:
                async def get(url, **kwargs):
                    try:
                        async with client.get(url, **kwargs) as reply:
                            return await reply.json() if reply.status == 200 else None
                    except OSError:
                        return None

                data = await until(lambda: get(f"{origin}/api/gles?previous=true",
                                   headers={"x-acumen-token": token}), bool)
                report = data["report"]
                assert report["through"] and not data["wifi"]["connected"]
                pages = await until(lambda: get(f"http://127.0.0.1:{debug_port}/json/list"),
                                    lambda items: items and any(p["type"] == "page" for p in items))
                page = next(p for p in pages if p["type"] == "page")
                async with client.ws_connect(page["webSocketDebuggerUrl"]) as ws:
                    await browser_check(ws, origin, token, report, historical, db_path, night)
        finally:
            if browser and browser.returncode is None:
                browser.terminate()
                await browser.wait()
            child.terminate()
            try:
                child.wait(timeout=15)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()


async def browser_check(ws, origin, token, report, historical, db_path, night):
    seq = 0

    async def cdp(method, **params):
        nonlocal seq
        seq += 1
        await ws.send_json(dict(id=seq, method=method, params=params))
        while True:
            reply = await ws.receive_json(timeout=15)
            if reply.get("id") == seq:
                assert "error" not in reply, reply
                return reply["result"]

    async def js(expression):
        reply = await cdp("Runtime.evaluate", expression=expression, returnByValue=True, awaitPromise=True)
        assert "exceptionDetails" not in reply, reply
        return reply["result"].get("value")

    async def enter():
        for event in ("keyDown", "keyUp"):
            await cdp("Input.dispatchKeyEvent", type=event, key="Enter", code="Enter", windowsVirtualKeyCode=13,
                      **({"text": "\r", "unmodifiedText": "\r"} if event == "keyDown" else {}))

    await cdp("Emulation.setDeviceMetricsOverride", width=320, height=870, deviceScaleFactor=2, mobile=True)
    await cdp("Browser.grantPermissions", origin=origin, permissions=["clipboardReadWrite", "clipboardSanitizedWrite"])
    await cdp("Page.navigate", url=f"{origin}/?t={token}#/plugins/gles")
    await until(lambda: js('!!document.querySelector("[data-gs-view]")'), bool)
    await js('document.querySelector(\'[data-gs-previous="true"]\').click()')
    expected = f'{report["total"]["docs"]} 单 · {len(report["total"]["groups"])} 组'
    await until(lambda: js('document.querySelector("[data-gs-count]").textContent'), lambda s: s == expected)
    assert await js('document.querySelector("[data-gs-state-title]").textContent') == "仓库 Wi-Fi 待机"
    assert await js('document.querySelector("[data-gs-meta]").textContent.includes("最近采集（上海时间）")')
    assert await js('document.documentElement.scrollWidth <= document.documentElement.clientWidth')
    assert await js('[...document.querySelectorAll(".gs-part-name")].map(x=>x.textContent.trim())') == list(
        dict.fromkeys(g["part"] for g in report["total"]["groups"][:6]))
    if historical:
        assert report["total"]["docs"] > 0, "上一完整周期历史样本无单"
        assert await js('document.querySelector(".gs-group-toggle").innerText.includes("序")')
        await js('document.querySelector(\'[data-gs-mode="list"]\').click()')
        assert await js('document.querySelector(\'[data-gs-mode="list"]\').getAttribute("aria-pressed")') == "true"
        assert await js('!document.querySelector(".gs-pager")')
        assert await js('document.querySelectorAll(".gs-check-row").length') == len(report["total"]["groups"])
        assert await js('[...document.querySelectorAll(".gs-check")].every(p=>p.querySelector(".gs-check-row"))')
        await js('document.querySelector(\'[data-gs-mode="cards"]\').click()')
        print(f"历史快照：上一周期 {expected}，离线待机、时间、卡片与清单两种视图正常")
        return

    assert expected == "11 单 · 7 组"
    assert report["night"]["docs"] == 11 and report["total"]["mixed"] == 1
    rear = [g for g in report["night"]["groups"] if g["part"] == "后轮眉后段"]
    assert len(rear) == 2 and rear[0]["date"] != rear[1]["date"] and all(g["seq"] == 1 for g in rear)
    await js('window.findPart=(name)=>[...document.querySelectorAll(".gs-part")].find(p=>p.dataset.gsPart===name);'
             'window.door=()=>[...findPart("门下装饰板").querySelectorAll(".gs-group")].find(g=>g.querySelector("strong").textContent==="第 1 序");'
             'window.search=(text)=>{const i=document.querySelector("[data-gs-search]"); i.value=text; i.dispatchEvent(new Event("input",{bubbles:true}));}')
    assert await js('door().textContent.includes("已见 3/4 个方向") && door().textContent.includes("缺 右后") && door().textContent.includes("重复 左后")')
    assert await js('findPart("门下装饰板").querySelector(".gs-group").textContent.includes("明细待齐")')
    assert await js('door().querySelector("[data-gs-copy-group]").getBoundingClientRect().height >= 44')
    await js('document.querySelector(\'[data-gs-supplier="乔路铭"]\').click()')
    assert await js('document.querySelector("[data-gs-count]").textContent') == "匹配 1 / 11 单 · 1 / 7 组"
    assert await js('document.querySelector("[data-gs-copy-group]").textContent.includes(" · 1")')
    await js('document.querySelector(\'[data-gs-supplier=""]\').click(); search("MAT-02")')
    assert await js('door().textContent.includes("匹配 1 / 本组 4 单") && door().textContent.includes("含未匹配单")')
    assert await js('door().querySelector("[data-gs-copy-group]").focus(); document.activeElement.matches("[data-gs-copy-group]")')
    await enter()
    observed = await until(lambda: js('document.querySelector(".snackbar-text, #dialog[open] .dialog-title")?.textContent'), bool)
    assert "已复制整组" in observed, observed
    boards = (await js('navigator.clipboard.readText()')).splitlines()
    assert len(boards) == len(set(boards)) == 4 and "RLN-UI-3" in boards
    assert await js('door().querySelector(".gs-group-toggle").getAttribute("aria-expanded")') == "false"
    await js('search(""); door().querySelector(".gs-group-toggle").focus()')
    await enter()
    directions = await js('[...door().querySelectorAll(".gs-order-part")].map(x=>x.textContent)')
    assert directions == ["左前", "右前", "左后", "左后"]
    await js('door().querySelectorAll("[data-gs-copy=board]")[1].focus()')
    await enter()
    assert await until(lambda: js('navigator.clipboard.readText()'), lambda value: value == "RLN-UI-" + "1" * 42)
    assert await js('!door().querySelector("details[open]")')
    await js('document.documentElement.style.fontSize="200%"; door().querySelector("summary").focus()')
    await enter()
    await until(lambda: js('!!door().querySelector(".gs-lines")'), bool)
    assert await js('document.documentElement.scrollWidth <= document.documentElement.clientWidth')
    await js('document.activeElement.scrollIntoView({block:"center",behavior:"instant"}); window.before = document.activeElement.getBoundingClientRect().top;')
    # 新组把正在阅读的门板序从第一页推到下一页。等真实的 30 秒定时刷新。
    with sqlite3.connect(db_path) as db:
        db.execute("INSERT INTO orders(id,created,head,board,delivery,target) VALUES(?,?,?,?,?,?)",
                   order(13, "R后段轮眉", "物产", "SOO", night + 10))
    await until(lambda: js('document.querySelector("[data-gs-count]").textContent'), lambda s: s == "12 单 · 8 组", timeout=40)
    assert await js('door().querySelector("details[open]")?.contains(document.activeElement)')
    assert await js('Math.abs(document.activeElement.getBoundingClientRect().top - before) <= 3')
    # 清单视图：同一零件的全部序连续列出，不分页；看板号可单张、整序、整零件复制。
    await js('window.listPart=(name)=>[...document.querySelectorAll(".gs-check")].find(p=>p.dataset.gsPart===name);'
             'window.lrow=(name,seq)=>[...listPart(name).querySelectorAll(".gs-check-row")].find(r=>r.querySelector("strong").textContent===`第 ${seq} 序`);'
             'document.querySelector(\'[data-gs-mode="list"]\').click();')
    await until(lambda: js('!!document.querySelector("[data-gs-orders-host] .gs-check")'), bool)
    assert await js('document.querySelector(\'[data-gs-mode="list"]\').getAttribute("aria-pressed")') == "true"
    assert await js('localStorage.getItem("acumen.gles.view")') == "list"
    assert await js('!document.querySelector(".gs-pager")')
    assert await js('listPart("门下装饰板").querySelectorAll(".gs-check-row").length') == 2
    assert await js('[...document.querySelectorAll(".gs-check")].every(p=>p.querySelector(".gs-check-row"))')
    assert await js('listPart("门下装饰板").querySelector(".gs-board").getBoundingClientRect().height >= 44')
    assert await js('lrow("门下装饰板",1).textContent.includes("已见 3/4 个方向")'
                    ' && lrow("门下装饰板",1).textContent.includes("缺 右后")')
    assert await js('lrow("门下装饰板",2).textContent.includes("明细待齐")')
    await js('listPart("门下装饰板").querySelector("[data-gs-part-toggle]").click()')
    assert await js('listPart("门下装饰板").querySelector(".gs-check-rows").hidden')
    await js('listPart("门下装饰板").querySelector("[data-gs-part-toggle]").click()')
    await js('(()=>{const b=lrow("门下装饰板",1).querySelector(".gs-check-row-toggle");'
             'if (b.getAttribute("aria-expanded")==="true") b.click(); b.click();})()')
    assert await js('!lrow("门下装饰板",1).querySelector(".gs-check-body").hidden')
    assert await js('lrow("门下装饰板",1).querySelector(".gs-check-body").textContent.includes("已见 3/4 个方向")')
    assert await js('lrow("门下装饰板",1).querySelectorAll(".gs-order").length') == 4
    board = await js('lrow("门下装饰板",1).querySelector(".gs-board").dataset.copyValue')
    await js('lrow("门下装饰板",1).querySelector(".gs-board").click()')
    assert await until(lambda: js('navigator.clipboard.readText()'), lambda value: value == board)
    await js('listPart("门下装饰板").querySelector("[data-gs-copy-part]").click()')
    part_boards = await until(lambda: js('navigator.clipboard.readText()'),
                              lambda value: value and len(value.splitlines()) == 5)
    assert len(part_boards.splitlines()) == len(set(part_boards.splitlines())) == 5
    assert "RLN-UI-5" in part_boards.splitlines()
    observed = await until(lambda: js('document.querySelector(".snackbar-text, #dialog[open] .dialog-title")?.textContent'), bool)
    assert "已复制门下装饰板" in observed, observed
    await js('document.querySelector(\'[data-gs-supplier="乔路铭"]\').click()')
    assert await js('document.querySelector("[data-gs-count]").textContent') == "匹配 1 / 12 单 · 1 / 8 组"
    assert await js('document.querySelectorAll(".gs-check").length == 1'
                    ' && document.querySelector(".gs-check-row").textContent.includes("匹配 1 / 本组 1 单")')
    await js('document.querySelector(\'[data-gs-supplier=""]\').click()')
    assert await js('document.documentElement.scrollWidth <= document.documentElement.clientWidth')
    # 清单里新增别的零件后手动刷新：视图、展开与焦点仍留在原来的序上，且不翻页。
    await js('lrow("门下装饰板",1).querySelector(".gs-check-row-toggle").focus()')
    with sqlite3.connect(db_path) as db:
        db.execute("INSERT INTO orders(id,created,head,board,delivery,target) VALUES(?,?,?,?,?,?)",
                   order(14, "R前轮眉", "物产", "SOO", night + 12))
    await js('document.querySelector("[data-gs-refresh]").click()')
    await until(lambda: js('document.querySelector("[data-gs-count]").textContent'), lambda s: s == "13 单 · 8 组")
    assert await js('document.querySelector(\'[data-gs-mode="list"]\').getAttribute("aria-pressed")') == "true"
    assert await js('!lrow("门下装饰板",1).querySelector(".gs-check-body").hidden')
    assert await js('document.activeElement?.matches("[data-gs-seq-toggle]")'
                    ' && document.activeElement.getAttribute("aria-expanded")==="true"')
    assert await js('!document.querySelector(".gs-pager")')
    await js('document.querySelector(\'[data-gs-mode="cards"]\').click()')
    assert await js('!!document.querySelector(".gs-part-name") && !document.querySelector(".gs-check")')
    assert await js('localStorage.getItem("acumen.gles.view")') == "cards"
    await js('search("不存在的看板")')
    assert await js('!document.querySelector(".gs-group") && !!document.querySelector("[data-gs-clear]")')
    print("GLES UI：扫序、辨缺向、共板与跨午夜、键盘展开、实际读取两种剪贴板结果、大字号、自动刷新保焦点与位置、清单不分页与整零件复制")


if __name__ == "__main__":
    asyncio.run(run(sys.argv[1] if len(sys.argv) > 1 else "target/release/acumen",
                    Path(sys.argv[2]) if len(sys.argv) > 2 else None))
