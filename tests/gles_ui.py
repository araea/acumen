#!/usr/bin/env python3
"""GLES 排序台的关键路径：按序归组、折叠组头、共板标注、刷新保持展开与筛选空态。

不连仓库：在隔离目录里放一份本地 SQLite 快照，拉起真实二进制，用 Chromium 看
320px 下的实际 DOM。构建后运行：

    cargo build --release --locked
    python3 tests/gles_ui.py target/release/acumen
"""

import asyncio
import json
import os
import shutil
import sqlite3
import subprocess
import tempfile
import time
from pathlib import Path

from aiohttp import ClientSession

from welcome_review import port, until


def order(seq, part, suppliers, kind, created, board, lines=3, shared_board=None):
    head = {
        "id": f"ui-{seq}",
        "outbound": f"OUT-{seq}",
        "board": shared_board or f"RLN-UI-{seq}",
        "kind": kind,
        "part": part,
        "created": created,
        "demand": "",
        "suppliers": suppliers,
        "status": "2",
    }
    board_lines = None
    if lines is not None:
        board_lines = [
            {
                "pos": str(n + 1),
                "code": f"C{seq}-{n}",
                "name": "门下装饰板总成",
                "qty": "1",
                "unit": "EA",
                "supplier": suppliers[0],
                "csn": "",
                "seq": str(n + 1),
                "location": "",
            }
            for n in range(lines)
        ]
    return head, board_lines


def snapshot(work):
    now = int(time.time())
    start = (now + 3600) // 86400 * 86400 - 3600
    base = start + (3600 if now < start + 43200 else 46800)
    rows = [
        # 门下装饰板：四个方向同一序。
        order(1, "1P04-PX-右前门下装饰板-Y01", ["物产"], "SOO", base, None, 2),
        order(2, "1P04-PX-左前门下装饰板-Y01", ["物产"], "SOO", base + 1, None, 2),
        order(3, "1P04-PX-左后门下装饰板-Y01", ["物产"], "SOO", base + 1, None, 2),
        order(4, "1P04-PX-右后门下装饰板-Y01", ["物产"], "SOO", base + 1, None, 2),
        # 后轮眉后段：左后 + 右后同一序。
        order(5, "1P04-PX-L后轮眉后段-Y01", ["物产"], "SOO", base + 2, None, 1),
        order(6, "1P04-PX-R后轮眉后段-Y01", ["物产"], "SOO", base + 3, None, 1),
        # 同看板的物产 / 乔路铭两张源单：只落主组，标注另序。
        order(7, "1P04-PX-L后段轮眉-Y01", ["物产"], "SOO", base + 4, None, 1, "RLN-UI-SHARED"),
        order(8, "1P04-PX-L后段轮眉-Y01", ["乔路铭"], "SOG", base + 4, None, 1, "RLN-UI-SHARED"),
        order(9, "1P04-PX-R后段轮眉-Y01", ["物产"], "SOO", base + 4, None, 1),
        # 明细还没补齐：组头必须说待齐，不能把未知数量写成 0。
        order(10, "1P04-PX-雾灯装饰罩-Y01", ["美辰"], "SOG", base + 5, None, None),
    ]
    path = Path(work) / "data/gles/orders.sqlite3"
    path.parent.mkdir(parents=True)
    db = sqlite3.connect(path)
    db.executescript(
        "CREATE TABLE orders(id TEXT PRIMARY KEY,created INTEGER NOT NULL,head TEXT NOT NULL,"
        "board TEXT,detail_due INTEGER NOT NULL DEFAULT 0,delivery TEXT NOT NULL,target TEXT NOT NULL);"
        "CREATE TABLE marker(k TEXT PRIMARY KEY,v INTEGER NOT NULL);"
    )
    for head, lines in rows:
        db.execute(
            "INSERT INTO orders(id,created,head,board,delivery,target) VALUES(?,?,?,?,?,?)",
            (
                head["id"],
                head["created"],
                json.dumps(head, ensure_ascii=False),
                None if lines is None else json.dumps(lines, ensure_ascii=False),
                "quiet",
                "",
            ),
        )
    db.executemany(
        "INSERT OR REPLACE INTO marker VALUES(?,?)",
        [("through", now), ("coverage", start - 7 * 3600), ("since", now)],
    )
    db.commit()
    db.close()
    return start


async def run(binary):
    work = tempfile.mkdtemp(prefix="acumen-gles-ui-")
    exe = Path(work) / "acumen"
    shutil.copy2(binary, exe)
    snapshot(work)
    site_port, debug_port = port(), port()
    token = "gles-ui-test"
    (Path(work) / "config.toml").write_text(
        f'''command_prefix = ["/"]
bots = []

[ctl]
enabled = true

[gles]
enabled = false

[console]
bind = "127.0.0.1"
enabled = true
port = {site_port}
token = "{token}"
''',
        encoding="utf-8",
    )
    child = subprocess.Popen(
        [str(exe), "--console"],
        cwd=work,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.STDOUT,
        env={**os.environ, "ACUMEN_WAKE_LOCK": "0"},
    )
    chrome = shutil.which("chromium-browser") or shutil.which("chromium")
    assert chrome, "Chromium is required"
    browser = await asyncio.create_subprocess_exec(
        chrome,
        "--headless=new",
        "--no-sandbox",
        "--disable-gpu",
        "--disable-dev-shm-usage",
        f"--remote-debugging-port={debug_port}",
        f"--user-data-dir={work}/browser",
        "about:blank",
        stdout=asyncio.subprocess.DEVNULL,
        stderr=asyncio.subprocess.DEVNULL,
    )

    async def reachable():
        try:
            async with ClientSession() as client:
                async with client.get(f"http://127.0.0.1:{site_port}/?t={token}") as reply:
                    return reply.status == 200
        except OSError:
            return False

    try:
        await until(reachable, bool)
        async with ClientSession(base_url=f"http://127.0.0.1:{debug_port}") as client:
            async def pages():
                try:
                    async with client.get("/json/list") as reply:
                        return await reply.json()
                except OSError:
                    return []

            targets = await until(pages, lambda items: any(p["type"] == "page" for p in items))
            page = next(p for p in targets if p["type"] == "page")
            async with client.ws_connect(page["webSocketDebuggerUrl"]) as ws:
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
                    reply = await cdp("Runtime.evaluate", expression=expression, returnByValue=True)
                    assert "exceptionDetails" not in reply, reply
                    return reply["result"].get("value")

                await cdp(
                    "Emulation.setDeviceMetricsOverride",
                    width=320,
                    height=900,
                    deviceScaleFactor=2,
                    mobile=True,
                )
                await cdp(
                    "Page.navigate",
                    url=f"http://127.0.0.1:{site_port}/?t={token}#/plugins/gles",
                )
                await until(lambda: js('document.querySelectorAll(".gs-group").length'), lambda n: n >= 5)
                assert await js('document.querySelector("[data-gs-count]").textContent') == "9 单 · 5 组"
                assert await js(
                    'document.documentElement.scrollWidth <= document.documentElement.clientWidth'
                )
                headers = await js(
                    '[...document.querySelectorAll(".gs-group-toggle")].map(b => b.innerText)'
                )
                clean = [text.replace("\n", "") for text in headers]
                door = next(text for text in clean if "门下装饰板" in text)
                assert "4单" in door and "SOO" in door and "右前" in door and "左后" in door
                rear = next(text for text in clean if "后轮眉后段" in text)
                assert "2单" in rear and "左后" in rear and "右后" in rear
                shared = next(text for text in clean if "另含" in text)
                assert "共板" in shared and "乔路铭" in shared and "物产" in shared
                fog = next(text for text in clean if "雾灯" in text)
                assert "待齐" in fog and "0 EA" not in fog

                # 折叠状态已经能拿到组头与复制动作，触控目标不低于 44px。
                assert await js(
                    'document.querySelector(".gs-group [data-gs-copy-group]").getBoundingClientRect().height >= 44'
                )
                assert await js(
                    'getComputedStyle(document.querySelector(".gs-group .gs-group-actions")).display === "flex"'
                )

                # 展开组与单，刷新后仍保持打开。
                await js(
                    '(() => { const g = [...document.querySelectorAll(".gs-group")]'
                    '.find(g => g.innerText.includes("门下装饰板"));'
                    ' g.querySelector(".gs-group-toggle").click();'
                    ' g.querySelector(".gs-order summary").click(); })()'
                )
                await until(lambda: js('!!document.querySelector(".gs-group [data-gs-lines] .gs-lines")'), bool)
                assert await js('[...document.querySelectorAll(".gs-group[data-open] .gs-group-toggle")].some(b => b.getAttribute("aria-expanded") === "true")')
                await js('document.querySelector("[data-gs-refresh]").click()')
                await until(
                    lambda: js(
                        '!!document.querySelector(".gs-group[data-open] .gs-order[open]")'
                    ),
                    bool,
                )

                # 搜索无结果时整组隐藏，空态给出清除筛选。
                await js(
                    '(() => { const i = document.querySelector("[data-gs-search]");'
                    ' i.value = "不存在的看板"; i.dispatchEvent(new Event("input", {bubbles: true})); })()'
                )
                assert await js('document.querySelectorAll(".gs-group").length') == 0
                assert await js('!!document.querySelector(".gs-empty [data-gs-clear]")')
                await js('document.querySelector("[data-gs-clear]").click()')
                await until(lambda: js('document.querySelectorAll(".gs-group").length'), lambda n: n == 5)
        print("GLES UI smoke: 按序归组、共板标注、未知数量、折叠组头、复制动作、刷新保持展开与筛选空态")
    finally:
        browser.terminate()
        await browser.wait()
        child.terminate()
        try:
            child.wait(timeout=15)
        except subprocess.TimeoutExpired:
            child.kill()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    import sys

    asyncio.run(run(sys.argv[1] if len(sys.argv) > 1 else "target/release/acumen"))
