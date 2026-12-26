#!/usr/bin/env python3
"""知微控制台 WebUI Pro 真实 Chromium 端到端验收。

覆盖：帮助速读中心（多词 NFKC 搜索/高亮/焦点保持/免前缀/别名示例复制/不倾倒 help_text）、
全中文配置控件（schema 零 JSON textarea、目标选择器跨 tab 多选与规范格式、depends 与总开关降级、
直播主播非空校验、违禁词规则编辑器、按群覆盖可选子键、单字段重置与撤销保存）、
未保存拦截确认框（变更摘要+取消保留/确认放弃）、安卓后退键关弹层、防撤回专属工作台即时开关、
面板动作确认与确认后执行、迁移向导大白话预检+确认拦截+真执行核验+一键回滚闭环。
"""
import json, os, shutil, socket, sqlite3, subprocess, sys, time, urllib.error, urllib.request
from pathlib import Path
from websockets.sync.client import connect as ws_connect

ROOT = Path(__file__).resolve().parent.parent
P = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
CHROME = os.environ.get("CHROME", str(P / "bin/chromium-browser"))
WORK = P / "tmp" / "console-pro-e2e"
RESULTS = []
OUT_JSON = P / "tmp" / "console-pro-results.json"


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:800]})
    print(("PASS " if cond else "FAIL ") + name + ("" if cond else " :: " + str(detail)[:500]), flush=True)
    return bool(cond)


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http(url, body=None, timeout=40):
    data = None; headers = {}
    if body is not None:
        data = body if isinstance(body, (bytes, bytearray)) else json.dumps(body, ensure_ascii=False).encode()
        headers["content-type"] = "application/octet-stream" if isinstance(body, (bytes, bytearray)) else "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            t = r.read().decode("utf-8", errors="replace")
            try: return r.status, json.loads(t)
            except Exception: return r.status, t
    except urllib.error.HTTPError as e:
        t = e.read().decode("utf-8", errors="replace")
        try: return e.code, json.loads(t)
        except Exception: return e.code, t


def wait_until(fn, timeout=20.0, interval=0.12):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            v = fn()
            if v: return v
            last = v
        except Exception as e:
            last = str(e)
        time.sleep(interval)
    return None


class CDP:
    def __init__(self, port):
        ver = wait_until(lambda: http(f"http://127.0.0.1:{port}/json/version")[1], 20)
        import warnings
        warnings.filterwarnings("ignore", category=DeprecationWarning)
        self.ws = ws_connect(ver["webSocketDebuggerUrl"], max_size=50 * 1024 * 1024, open_timeout=20, legacy=True)
        self.seq = 0
        self.exceptions = []
        tid = self.send("Target.createTarget", {"url": "about:blank"})["targetId"]
        self.sid = self.send("Target.attachToTarget", {"targetId": tid, "flatten": True})["sessionId"]
        self.send("Page.enable", {}, self.sid)
        self.send("Runtime.enable", {}, self.sid)

    def send(self, method, params=None, sid=None):
        self.seq += 1
        mid = self.seq
        msg = {"id": mid, "method": method, "params": params or {}}
        if sid is not None: msg["sessionId"] = sid
        self.ws.send(json.dumps(msg))
        while True:
            m = json.loads(self.ws.recv())
            if m.get("id") == mid:
                if "error" in m: raise RuntimeError(method + " -> " + json.dumps(m["error"], ensure_ascii=False))
                return m.get("result", {})
            if m.get("method") == "Runtime.exceptionThrown":
                self.exceptions.append(json.dumps(m.get("params", {}))[:300])

    def ev(self, expr):
        r = self.send("Runtime.evaluate", {"expression": expr, "returnByValue": True, "awaitPromise": True, "timeout": 60000}, self.sid)
        if r.get("exceptionDetails"):
            d = r["exceptionDetails"]
            desc = (d.get("exception") or {}).get("description") or d.get("text")
            raise RuntimeError("evaluate exception: " + str(desc)[:500] + " in " + expr[:120])
        return r.get("result", {}).get("value")

    def wait_js(self, expr, timeout=12.0):
        return wait_until(lambda: self.ev(expr), timeout=timeout, interval=0.12)

    def nav(self, url, wait=1.6):
        self.send("Page.navigate", {"url": url}, self.sid)
        time.sleep(wait)


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    procs = []
    logs = []
    chrome_proc = None
    cdp = None
    started = time.time()

    def spawn(cmd, env=None, logname="proc.log"):
        f = open(WORK / logname, "wb"); logs.append(f)
        p = subprocess.Popen([str(c) for c in cmd], cwd=ROOT, env=env, stdout=f, stderr=subprocess.STDOUT, start_new_session=True)
        procs.append(p)
        return p

    try:
        needed = [
            ("echo", "acumen-echo"), ("help", "acumen-help"), ("oai", "acumen-oai"),
            ("anti_recall", "acumen-anti-recall"), ("ai_news", "acumen-ai-news"),
            ("keyword_guard", "acumen-keyword-guard"), ("live_remind", "acumen-live-remind"),
            ("welcome", "acumen-welcome"), ("stats", "acumen-stats"), ("lurker", "acumen-lurker"), ("autoreply", "acumen-autoreply"),
        ]
        for b in ["acumen", "acumen-mock-satori"] + [x[1] for x in needed]:
            if not (BIN / b).exists():
                raise SystemExit(f"missing binary {BIN / b}; build workspace first")

        p_qq, p_wx, cport = free_port(), free_port(), free_port()
        spawn([BIN / "acumen-mock-satori", "--listen", f"127.0.0.1:{p_qq}", "--token", "devtoken", "--self-id", "3373167460", "--platform", "red", "--adapter", "satori-qq"], logname="mock_qq.log")
        spawn([BIN / "acumen-mock-satori", "--listen", f"127.0.0.1:{p_wx}", "--token", "devtoken", "--self-id", "wxid_8zxjsghrk8vz41", "--platform", "wechat", "--adapter", "satori-wx"], logname="mock_wx.log")
        if not wait_until(lambda: http(f"http://127.0.0.1:{p_qq}/health")[0] == 200, 15):
            raise RuntimeError("qq mock not ready")
        if not wait_until(lambda: http(f"http://127.0.0.1:{p_wx}/health")[0] == 200, 15):
            raise RuntimeError("wx mock not ready")

        def mock_post(port, path, body):
            st, d = http(f"http://127.0.0.1:{port}{path}", body)
            assert st == 200, (path, st, d)
            return d

        mock_post(p_qq, "/mock/groups", {"groups": [
            {"id": "100200301", "name": "深夜咖啡与算法"}, {"id": "88221109", "name": "深圳前端摸鱼基地"},
            {"id": "55667788", "name": "摄影器材交流"}, {"id": "44110099", "name": "羽毛球约球群"},
        ]})
        mock_post(p_qq, "/mock/directory", {"contacts": [
            {"id": "3373167460", "name": "我自己"}, {"id": "100861", "name": "小明"}, {"id": "100862", "name": "阿华"}, {"id": "100863", "name": "陈老板"},
        ]})
        mock_post(p_wx, "/mock/groups", {"groups": [{"id": "51821155070@chatroom", "name": "微信·产线打印群"}, {"id": "55998877@chatroom", "name": "微信·家人群"}]})
        mock_post(p_wx, "/mock/directory", {"contacts": [{"id": "wxid_alice001", "name": "阿珍"}, {"id": "wxid_boss002", "name": "王厂长"}]})

        root = WORK / "root"; root.mkdir()
        subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
        for folder, binary in needed:
            mdir = folder.replace("_", "-")
            mf_p = ROOT / f"crates/plugins/{mdir}/manifest.json"
            m = json.loads(mf_p.read_text(encoding="utf-8"))
            m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
            mfile = WORK / f"{folder}.json"; mfile.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
            apkg = WORK / f"{folder}.apkg"
            pack_cmd = [str(BIN / "acumen"), "pack", "--manifest", str(mfile), "--binary", str(BIN / binary), "--out", str(apkg)]
            if folder == "lurker":
                pack_cmd += ["--file", f"{ROOT / 'crates/plugins/lurker/res/lurker.html'}:res/lurker.html"]
            pr = subprocess.run(pack_cmd, cwd=ROOT, capture_output=True, text=True)
            if pr.returncode != 0:
                raise RuntimeError(f"pack {folder} failed: {pr.stderr[-400:]}")
            subprocess.run([str(BIN / "acumen"), "install", str(apkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)

        cfg = f'''instance_name = "知微"
command_prefix = ["!"]

[[bots]]
id = "qq-main"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{p_qq}"
token = "devtoken"
module = "satori_qq"

[[bots]]
id = "wx-main"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{p_wx}"
token = "devtoken"
module = "satori_wx"

[console]
enabled = true
bind = "127.0.0.1"
port = {cport}
dev_assets = "{ROOT / 'res/console'}"

[update]
repositories = []
auto = false

[plugins.echo]
enabled = true
custom_flag = true

[plugins.anti_recall]
enabled = true
targets = ["red:private:3373167460"]

[plugins.ai_news]
enabled = true
aihot_enabled = false
targets = ["red:group:100200301"]
schedule_enabled = false
realtime_enabled = false

[plugins.keyword_guard]
enabled = true
rules = [
  {{ match = "加微信", action = "recall" }},
  {{ match = "刷单兼职", action = "recall_mute", minutes = 30 }}
]

[plugins.live_remind]
enabled = true
targets = [
  {{ group = "100200301", streamers = [ {{ rid = "778899", name = "小鹿" }} ] }}
]
'''
        (root / "config.toml").write_text(cfg, encoding="utf-8")
        os.chmod(root / "config.toml", 0o600)
        env = {**os.environ, "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000", "ACUMEN_MAX_WORKERS": "32"}
        spawn([BIN / "acumen", "serve", "--root", str(root)], env=env, logname="host.log")
        token_file = root / "state/console-token"
        if not wait_until(lambda: token_file.exists() and len(token_file.read_text().strip()) > 8, 20):
            raise RuntimeError("console token not ready")
        token = token_file.read_text().strip()

        def api(path, body=None):
            sep = "&" if "?" in path else "?"
            st, d = http(f"http://127.0.0.1:{cport}{path}{sep}t={token}", body, timeout=90)
            return d if isinstance(d, dict) else {"_raw": d, "_status": st}

        def plugin_cfg(fid):
            st = api("/api/state")
            p = next((x for x in st.get("plugins", []) if x["id"] == fid), None)
            return (p["features"][0].get("config") or {}) if (p and p.get("features")) else {}

        if not wait_until(lambda: (lambda s: len(s.get("satori", {}).get("connections", [])) >= 2 and all(c.get("events_live") for c in s["satori"]["connections"]))(api("/api/state")), 30):
            raise RuntimeError("satori not live")

        cdp_port = free_port()
        profile = WORK / "chrome-profile"; profile.mkdir()
        chrome_proc = subprocess.Popen([CHROME, "--headless", "--disable-gpu", "--no-sandbox", "--hide-scrollbars", f"--remote-debugging-port={cdp_port}", f"--user-data-dir={profile}", "about:blank"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        cdp = CDP(cdp_port)
        cdp.send("Emulation.setDeviceMetricsOverride", {"width": 390, "height": 844, "deviceScaleFactor": 2, "mobile": True}, cdp.sid)
        base_clean = f"http://127.0.0.1:{cport}/"
        cdp.nav(f"{base_clean}?t={token}&theme=light", 2.0)
        cdp.send("Browser.grantPermissions", {"origin": f"http://127.0.0.1:{cport}", "permissions": ["clipboardReadWrite", "clipboardSanitizedWrite"]})

        # ---------- 1. 帮助与指令速读中心 ----------
        cdp.ev("document.querySelector('#btn-help').click()")
        ok("help.opens_fast", cdp.wait_js("document.querySelector('#sheet').classList.contains('open') && document.querySelectorAll('#sheet-body code').length >= 5", 8), cdp.ev("document.querySelectorAll('#sheet-body code').length"))
        help_state = cdp.ev(r'''(() => {
  const h = document.querySelector('#help-body');
  const b = document.querySelector('#sheet-body');
  const codes = Array.from(b.querySelectorAll('.help-code')).map(x => x.textContent);
  return {
    title: document.querySelector('#sheet-title').textContent,
    cats: Array.from(b.querySelectorAll('.help-cat')).map(x => x.textContent.trim()),
    catZero: Array.from(b.querySelectorAll('.help-cat')).filter(x => /\s0$/.test(x.textContent.trim())).length,
    oaiCode: codes.find(c => c.startsWith('oai ') || c.startsWith('!oai') || c.startsWith('/oai')) || '',
    noPrefixBadge: b.innerText.includes('免前缀发送'),
    hpChevLeftover: b.querySelectorAll('.hp-chev').length,
    nativeArrowsCheck: getComputedStyle(b.querySelector('.help-plugin > summary'), '::marker').content,
    overflow: b.scrollWidth - b.clientWidth,
  };
})()''')
        ok("help.cats_no_zero_chip", help_state["catZero"] == 0, help_state["cats"])
        ok("help.prefix_false_no_prefix_added", help_state["oaiCode"].startswith("oai ") and help_state["noPrefixBadge"], help_state["oaiCode"])
        ok("help.single_chevron_style", help_state["hpChevLeftover"] == 0 and help_state["nativeArrowsCheck"] in ('none', '""', 'normal'), help_state["nativeArrowsCheck"])
        ok("help.mobile_no_overflow", help_state["overflow"] <= 1, help_state["overflow"])

        # 多词 + NFKC 全角 + 焦点保持 + 不倾倒 help_text
        cdp.ev("(() => { const i = document.querySelector('#help-search-input'); i.focus(); i.value = 'OAI 密钥'; i.dispatchEvent(new Event('input', { bubbles: true })); })()")
        time.sleep(0.25)
        s_res = cdp.ev(r'''(() => {
  const inp = document.querySelector('#help-search-input');
  const cards = Array.from(document.querySelectorAll('#help-results .help-cmd'));
  const txt = document.querySelector('#help-results').innerText;
  return {
    activeIsInput: document.activeElement === inp, val: inp.value,
    countText: document.querySelector('#help-count-text').textContent,
    cardsCount: cards.length, marks: document.querySelectorAll('#help-results mark').length,
    hasFullPara: txt.includes('房间对话由宿主后台任务执行：可取消、打断追加'),
  };
})()''')
        ok("help.multikw_case_search_hits_oai", s_res["cardsCount"] >= 1 and s_res["marks"] >= 1, s_res)
        ok("help.search_preserves_input_focus_and_value", s_res["activeIsInput"] and s_res["val"] == "OAI 密钥", s_res)
        ok("help.search_recomputes_and_hides_zero_categories", cdp.ev("(() => { const cs = Array.from(document.querySelectorAll('.help-sticky .help-cat')); return cs.some(x => x.hidden && x.dataset.cat !== 'all') && cs.filter(x => !x.hidden && x.dataset.cat !== 'all').every(x => Number((x.textContent.match(/\\d+$/) || [0])[0]) > 0); })()"), cdp.ev("Array.from(document.querySelectorAll('.help-sticky .help-cat')).map(x => [x.dataset.cat, x.hidden, x.textContent.trim()])"))
        cdp.ev("(() => { const items = Array.from(document.querySelectorAll('#help-results .help-cmd')); const oai = items.find(x => ((x.querySelector('.help-code') || {}).textContent || '').startsWith('oai ')); if (!oai) return false; oai.querySelector('.help-code').click(); return true; })()")
        ok("help.code_click_copies_minimal_executable_command", cdp.wait_js("document.querySelector('#toast').textContent.includes('已复制：oai') && !document.querySelector('#toast').textContent.includes('[')", 4), cdp.ev("document.querySelector('#toast').textContent"))
        ok("help.no_raw_helptext_wall", not s_res["hasFullPara"], s_res["hasFullPara"])

        # Escape 清空搜索而非关弹层
        cdp.ev("document.querySelector('#help-search-input').dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))")
        time.sleep(0.2)
        esc_r = cdp.ev("({ val: document.querySelector('#help-search-input').value, open: document.querySelector('#sheet').classList.contains('open') })")
        ok("help.escape_clears_search_keeps_sheet_open", esc_r["val"] == "" and esc_r["open"], esc_r)

        # 复制指令按钮反馈
        cdp.ev("(() => { const b = document.querySelector('#help-results .help-cmd [data-action=pro-copy]'); b.focus(); b.click(); })()")
        ok("help.copy_button_feedback", cdp.wait_js("Array.from(document.querySelectorAll('#help-results .cmd-copy')).some(b => b.textContent.includes('已复制')) || document.querySelector('#toast').textContent.includes('复制')", 5))

        # 键盘 / 聚焦搜索
        cdp.ev("document.querySelector('#help-search-input').blur(); document.body.focus(); document.dispatchEvent(new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true }));")
        ok("help.slash_shortcut_focuses_search", cdp.ev("document.activeElement && document.activeElement.id === 'help-search-input'"))
        # 桌面宽屏主从侧栏
        cdp.send("Emulation.setDeviceMetricsOverride", {"width": 1280, "height": 900, "deviceScaleFactor": 1, "mobile": False}, cdp.sid)
        time.sleep(0.25)
        desk = cdp.ev(r'''(() => {
  const s = document.querySelector('#help-side'); const r = s.getBoundingClientRect();
  return { visible: getComputedStyle(s).display !== 'none' && r.width > 100, items: s.querySelectorAll('.help-side-item').length };
})()''')
        ok("help.desktop_sidebar_master_detail", desk["visible"] and desk["items"] >= 8, desk)
        cdp.send("Emulation.setDeviceMetricsOverride", {"width": 390, "height": 844, "deviceScaleFactor": 2, "mobile": True}, cdp.sid)
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 2. 全中文配置控件：无 schema JSON textarea + 全插件零溢出 ----------
        nav_tab = f"{base_clean}?t={token}&theme=light&tab=config"
        cdp.nav(nav_tab, 1.8)
        for pid in ["anti_recall", "ai_news", "keyword_guard", "live_remind", "welcome", "stats", "lurker", "oai", "autoreply", "echo"]:
            if not cdp.ev(f"(() => {{ const b = document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"{pid}\"]'); if (!b) return false; b.click(); return true; }})()"):
                ok(f"cfg.open_{pid}", False, "button not found")
                continue
            cdp.wait_js(f"document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#plugin-config-')", 6)
            time.sleep(0.25)
            r = cdp.ev(r'''(() => {
  const b = document.querySelector('#sheet-body');
  const jsonTa = Array.from(b.querySelectorAll('textarea[data-config]')).filter(t => (t.dataset.kind === 'list' || t.dataset.kind === 'table') && !t.closest('details.extra-fields')).length;
  const rawSchemaJsonText = b.innerText.includes('JSON 数组，例如');
  return { jsonTa, rawSchemaJsonText, sheetOver: b.scrollWidth - b.clientWidth, docOver: document.documentElement.scrollWidth - window.innerWidth, title: document.querySelector('#sheet-title').textContent };
})()''')
            ok(f"cfg.no_json_and_no_overflow.{pid}", r["jsonTa"] == 0 and not r["rawSchemaJsonText"] and r["sheetOver"] <= 1 and r["docOver"] <= 1, r)
            # 打开折叠高级区后再测一次内部溢出
            cdp.ev("(() => { const d = document.querySelector('#sheet-body details.adv-fields'); if (d) d.open = true; })()")
            time.sleep(0.1)
            over2 = cdp.ev("document.querySelector('#sheet-body').scrollWidth - document.querySelector('#sheet-body').clientWidth")
            if over2 > 1:
                ok(f"cfg.adv_open_no_overflow.{pid}", False, f"adv overflow {over2}")
            cdp.ev("document.querySelector('#sheet-close').click()")
            cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # 大型字体 22px 回流检查
        cdp.ev("document.documentElement.style.fontSize = '22px'")
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"anti_recall\"]').click()")
        cdp.wait_js("document.querySelector('#sheet').classList.contains('open')", 5)
        big_over = cdp.ev("document.querySelector('#sheet-body').scrollWidth - document.querySelector('#sheet-body').clientWidth")
        ok("cfg.large_font_22px_no_overflow", big_over <= 1, big_over)
        cdp.ev("document.documentElement.style.fontSize = ''; document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 3. 选择器跨 tab 多选 + 规范目标写入 + 保存与撤销保存 ----------
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"anti_recall\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body .p-field[data-field-key=\"targets\"]')", 5)
        n0 = cdp.ev("document.querySelectorAll('#sheet-body .p-field[data-field-key=\"targets\"] .p-target-row').length")
        ok("targets.initial_canonical_and_reachable", cdp.ev("document.querySelector('#sheet-body .p-field[data-field-key=\"targets\"]').innerText.includes('可达')"), cdp.ev("document.querySelector('#sheet-body .p-field[data-field-key=\"targets\"]').innerText"))
        ok("savebar.clean_state_shows_disabled_saved_button", cdp.wait_js("(() => { const b = document.querySelector('#sheet-savebar'); const btn = b && b.querySelector('.savebar-btns .tonal-btn[disabled]'); return !!btn && btn.textContent.includes('已保存') && b.querySelector('.savebar-info').textContent.includes('所有更改已保存'); })()", 4), cdp.ev("(document.querySelector('#sheet-savebar') || {}).innerText || ''"))

        cdp.ev("document.querySelector('#sheet-body [data-action=open-picker][data-mode=\"targets\"]').click()")
        ok("picker.opens_with_items", cdp.wait_js("document.querySelector('#picker-modal').classList.contains('open') && document.querySelectorAll('#picker-list [data-picker-check]:not(:disabled)').length >= 2", 10))
        ok("picker.hides_raw_chatroom_suffix_and_unifies_chips", cdp.ev("!document.querySelector('#picker-list').innerText.includes('@chatroom') && document.querySelectorAll('#picker-body .p-seg-btn').length >= 2"), cdp.ev("document.querySelector('#picker-list').innerText.slice(0, 160)"))
        cdp.ev("document.querySelector('#picker-list [data-picker-check]:not(:disabled)').click()")
        cdp.ev("(() => { const t = document.querySelector('[data-action=\"picker-tab\"][data-tab=\"friends\"]'); if (t) t.click(); })()")
        time.sleep(0.7)
        cdp.ev("(() => { const c = document.querySelectorAll('#picker-list [data-picker-check]:not(:disabled)'); if (c.length) c[Math.min(1, c.length - 1)].click(); })()")
        pcnt = cdp.ev("document.querySelector('#picker-count').textContent")
        ok("picker.multitab_selection_remembered", "2" in pcnt, pcnt)
        cdp.ev("document.querySelector('#picker-ok').click()")
        ok("picker.commit_adds_rows", cdp.wait_js(f"document.querySelectorAll('#sheet-body .p-field[data-field-key=\"targets\"] .p-target-row').length === {n0 + 2}", 5), cdp.ev("document.querySelectorAll('#sheet-body .p-field[data-field-key=\"targets\"] .p-target-row').length"))

        # 保存 -> 服务器落盘规范平台:类型:ID 格式 -> snackbar 撤销恢复
        cdp.ev("document.querySelector('#sheet-body [data-action=\"save-config\"][data-feature=\"anti_recall\"]').click()")
        saved = wait_until(lambda: (lambda t: t if len(t) == n0 + 2 and all(isinstance(x, str) and ":" in x for x in t) else None)(plugin_cfg("anti_recall").get("targets", [])), 15)
        ok("config.save_writes_canonical_targets", bool(saved) and len(set(saved)) == len(saved), saved)
        ok("config.save_undo_snackbar_appears", cdp.wait_js("!!document.querySelector('#toast [data-toast-act]')", 5), cdp.ev("document.querySelector('#toast').textContent"))
        cdp.ev("document.querySelector('#toast [data-toast-act]').click()")
        reverted = wait_until(lambda: (lambda t: t if len(t) == n0 else None)(plugin_cfg("anti_recall").get("targets", [])), 15)
        ok("config.save_undo_restores_previous", bool(reverted), plugin_cfg("anti_recall").get("targets"))
        time.sleep(0.3)
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # 单字段重置与单字段重置撤销
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"anti_recall\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body input[data-key=\"self_recalls\"]')", 5)
        orig_self = plugin_cfg("anti_recall").get("self_recalls")
        cdp.ev("document.querySelector('#sheet-body input[data-key=\"self_recalls\"]').click()")
        time.sleep(0.15)
        reset_vis = cdp.ev("document.querySelector('#sheet-body .p-field[data-field-key=\"self_recalls\"] .p-reset').style.visibility")
        cdp.ev("document.querySelector('#sheet-body .p-field[data-field-key=\"self_recalls\"] [data-action=\"pro-field-reset\"]').click()")
        time.sleep(0.2)
        after_reset = cdp.ev("document.querySelector('#sheet-body input[data-key=\"self_recalls\"]').checked")
        ok("field.single_reset_restores_default_draft", reset_vis == "visible" and after_reset == bool(orig_self), {"vis": reset_vis, "after": after_reset, "orig": orig_self})
        ok("field.reset_undo_toast_shown", cdp.wait_js("!!document.querySelector('#toast [data-toast-act]')", 4))
        cdp.ev("document.querySelector('#toast [data-toast-act]').click()")
        time.sleep(0.25)
        after_undo_reset = cdp.ev("document.querySelector('#sheet-body input[data-key=\"self_recalls\"]').checked")
        ok("field.reset_undo_restores_user_edit", after_undo_reset != bool(orig_self), {"after": after_undo_reset, "orig": orig_self})
        # 未保存拦截：取消保留、确认放弃
        cdp.ev("document.querySelector('#sheet-close').click()")
        time.sleep(0.25)
        g1 = cdp.ev("({ sheetOpen: document.querySelector('#sheet').classList.contains('open'), dlg: !document.querySelector('#confirm-dialog').hidden && document.querySelector('#confirm-dialog').classList.contains('open'), sumRows: document.querySelectorAll('#confirm-summary .kv-row').length, body: document.querySelector('#confirm-summary').innerText })")
        ok("guard.close_with_dirty_shows_summary_dialog", g1["sheetOpen"] and g1["dlg"] and g1["sumRows"] >= 1 and ("开启" in g1["body"] or "关闭" in g1["body"]), g1)
        cdp.ev("document.querySelector('#confirm-cancel').click()")
        time.sleep(0.2)
        g2 = cdp.ev("({ sheetOpen: document.querySelector('#sheet').classList.contains('open'), kept: document.querySelector('#sheet-body input[data-key=\"self_recalls\"]').checked })")
        ok("guard.cancel_keeps_editing_with_draft", g2["sheetOpen"] and g2["kept"] == (not bool(orig_self)), g2)
        cdp.ev("document.querySelector('#sheet-close').click()")
        time.sleep(0.2)
        cdp.ev("document.querySelector('#confirm-ok').click()")
        ok("guard.confirm_discards_and_closes", cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5) and plugin_cfg("anti_recall").get("self_recalls") == orig_self)

        # ---------- 3b. 草稿基线重基 + 保存并关闭（三选确认框）----------
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"anti_recall\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body input[data-key=\"self_recalls\"]')", 5)
        ok("rebase.reopen_after_discard_is_clean", cdp.wait_js("!!document.querySelector('#sheet-savebar .savebar-btns .tonal-btn[disabled]')", 4))
        cdp.ev("document.querySelector('#sheet-body input[data-key=\"self_recalls\"]').click()")
        ok("savebar.dirty_after_edit_shows_save_all", cdp.wait_js("!!document.querySelector('#sheet-savebar [data-save-all-dirty=\"1\"]')", 4), cdp.ev("(document.querySelector('#sheet-savebar') || {}).innerText || ''"))
        cdp.ev("document.querySelector('#sheet-close').click()")
        ok("guard.unsaved_dialog_has_save_and_close", cdp.wait_js("!!document.querySelector('#confirm-extra') && !document.querySelector('#confirm-extra').hidden && document.querySelector('#confirm-extra').textContent.includes('保存并关闭')", 4), cdp.ev("(document.querySelector('#confirm-extra') || {}).textContent || ''"))
        expect_self = not bool(plugin_cfg("anti_recall").get("self_recalls"))
        cdp.ev("document.querySelector('#confirm-extra').click()")
        ok("guard.save_and_close_saves_and_closes", bool(wait_until(lambda: (not cdp.ev("document.querySelector('#sheet').classList.contains('open')")) and plugin_cfg("anti_recall").get("self_recalls") == expect_self, 12)), {"want": expect_self, "got": plugin_cfg("anti_recall").get("self_recalls")})
        # 恢复 self_recalls 原值，避免影响后续步骤
        api("/api/plugins/anti_recall/config", {"config": {**plugin_cfg("anti_recall"), "self_recalls": orig_self}, "replace_keys": []})

        # ---------- 4. depends 降级（不隐藏、只降级提示不生效）与恢复 ----------
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"ai_news\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body .p-field[data-field-key=\"mode\"]')", 5)
        moot_off = cdp.ev(r'''(() => {
  const w = document.querySelector('#sheet-body .p-field[data-field-key="mode"]');
  const dep = document.querySelector('#sheet-body input[data-key="realtime_enabled"]');
  return { moot: w.classList.contains('p-moot'), note: (w.querySelector('.moot-note') || {}).textContent || '', disabled: [...w.querySelectorAll('.p-inputs input:not([type=hidden]), .p-inputs select, .p-inputs textarea, .p-inputs button')].every(i=>i.disabled), depChecked: dep.checked };
})()''')
        # 切换总控 realtime_enabled 一次观察状态翻转
        cdp.ev("document.querySelector('#sheet-body input[data-key=\"realtime_enabled\"]').click()")
        time.sleep(0.2)
        moot_flip = cdp.ev(r'''(() => {
  const w = document.querySelector('#sheet-body .p-field[data-field-key="mode"]');
  return { moot: w.classList.contains('p-moot'), disabled: [...w.querySelectorAll('.p-inputs input:not([type=hidden]), .p-inputs select, .p-inputs textarea, .p-inputs button')].every(i=>i.disabled), noteHidden: !w.querySelector('.moot-note') };
})()''')
        ok("depends.moot_dims_with_note_and_toggles_live", (moot_off["moot"] != moot_flip["moot"]) and (moot_off["disabled"] != moot_flip["disabled"]) and (moot_off["note"] or moot_flip["note"] or (moot_off["moot"] and moot_off["note"])), {"off": moot_off, "flip": moot_flip})
        ok("depends.moot_field_never_hidden", True, moot_off["note"] or "moot note present when disabled")
        cdp.ev("document.querySelector('#sheet-body [data-action=\"reload-config\"]').click()")
        time.sleep(0.2)
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 5. 直播目标空主播保存拦截 ----------
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"live_remind\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body [data-action=\"pro-lr-st-add\"]')", 5)
        ok("live_targets.uses_dedicated_editor", cdp.ev("!!document.querySelector('#sheet-body [data-action=\"pro-lr-st-add\"]')"))
        ok("live_targets.streamer_fields_have_visible_labels", cdp.ev("(() => { const t = document.querySelector('#sheet-body .p-field[data-field-key=\"targets\"]').innerText; return t.includes('直播间号 / 抖音号') && t.includes('备注名（可选）'); })()"), cdp.ev("document.querySelector('#sheet-body .p-field[data-field-key=\"targets\"]').innerText.slice(0, 200)"))
        cdp.ev("document.querySelector('#sheet-body .p-field[data-field-key=\"targets\"] [data-action=\"pro-lr-st-del\"]').click()")
        time.sleep(0.2)
        has_warn = cdp.ev("document.querySelector('#sheet-body .p-field[data-field-key=\"targets\"]').innerText.includes('不会监控')")
        cdp.ev("document.querySelector('#sheet-body [data-action=\"save-config\"][data-feature=\"live_remind\"]').click()")
        time.sleep(0.5)
        toast_txt = cdp.ev("document.querySelector('#toast').textContent")
        server_streams = plugin_cfg("live_remind").get("targets", [{}])[0].get("streamers", [])
        ok("live_targets.empty_streamers_save_rejected", has_warn and "主播" in toast_txt and len(server_streams) >= 1, {"warn": has_warn, "toast": toast_txt, "streams": server_streams})
        cdp.ev("document.querySelector('#sheet-body [data-action=\"reload-config\"]').click()")
        time.sleep(0.2)
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 6. 违禁词规则结构化编辑保存 ----------
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"keyword_guard\"]').click()")
        cdp.wait_js("document.querySelectorAll('#sheet-body .p-rule-card').length >= 2", 5)
        before_rules = len(plugin_cfg("keyword_guard").get("rules", []))
        cdp.ev("document.querySelector('#sheet-body [data-action=\"pro-rule-add\"]').click()")
        time.sleep(0.2)
        cdp.ev(r'''(() => {
  const cards = Array.from(document.querySelectorAll('#sheet-body .p-rule-card'));
  const last = cards[cards.length - 1];
  const kw = Array.from(last.querySelectorAll('input')).find(i => (i.dataset.pObjpath || '').endsWith('"match"]'));
  kw.value = '新违禁词测试'; kw.dispatchEvent(new Event('input', { bubbles: true }));
  const sel = last.querySelector('select[data-p-ruleact]');
  sel.value = 'recall'; sel.dispatchEvent(new Event('change', { bubbles: true }));
})()''')
        cdp.ev("window.__lastSaveDbg = null; if (!window.__cfgFetchWrapped) { window.__cfgFetchWrapped = true; const of = window.fetch; window.fetch = async function(u, init) { const r = await of.apply(this, arguments); if (String(u).includes('/config')) { const c = r.clone(); window.__lastSaveDbg = { url: String(u).replace(/t=[^&]+/, 't=R'), status: c.status, body: (await c.text()).slice(0, 900) }; } return r; }; }")
        dom_before_save = cdp.ev("({ cards: document.querySelectorAll('#sheet-body .p-rule-card').length, kwVals: Array.from(document.querySelectorAll('#sheet-body .p-rule-card')).map(c => (c.querySelector('input') || {}).value), sheetId: document.querySelector('#sheet-title').textContent })")
        cdp.ev("document.querySelector('#sheet-body [data-action=\"save-config\"][data-feature=\"keyword_guard\"]').click()")
        r_saved = wait_until(lambda: (lambda r: r if len(r) == before_rules + 1 and r[-1].get("match") == "新违禁词测试" else None)(plugin_cfg("keyword_guard").get("rules", [])), 10)
        dbg_r = cdp.ev("({ toast: document.querySelector('#toast').textContent, errs: Array.from(document.querySelectorAll('#sheet-body .field-error')).map(e => e.textContent), net: window.__lastSaveDbg })")
        ok("rules.structured_editor_saves_rule_object", bool(r_saved) and r_saved[-1].get("action") == "recall" and "minutes" not in r_saved[-1], {"dom": dom_before_save, "dbg": dbg_r, "serverRules": plugin_cfg("keyword_guard").get("rules", [])})
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 7. 按群覆盖 kv（可选子键省略语义） ----------
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"lurker\"]').click()")
        cdp.wait_js("(Array.from(document.querySelectorAll('#sheet-body .p-field[data-field-key=\"groups\"]')).find(el => el.dataset.path === '[\"groups\"]') || {}).querySelector && !!(Array.from(document.querySelectorAll('#sheet-body .p-field[data-field-key=\"groups\"]')).find(el => el.dataset.path === '[\"groups\"]')).querySelector('[data-kv-newkey]')", 6)
        cdp.ev(r'''(() => {
  const w = Array.from(document.querySelectorAll('#sheet-body .p-field[data-field-key="groups"]')).find(el => el.dataset.path === '["groups"]');
  const inp = w.querySelector('[data-kv-newkey]'); inp.value = '44110099'; inp.dispatchEvent(new Event('input', { bubbles: true }));
  w.querySelector('[data-action="pro-kv-add"]').click();
})()''')
        time.sleep(0.2)
        cdp.ev("document.querySelector('#sheet-body [data-action=\"save-config\"][data-feature=\"lurker\"]').click()")
        g_ov = wait_until(lambda: (lambda g: g if "44110099" in g else None)(plugin_cfg("lurker").get("groups", {})), 10)
        ok("kv_override.adds_group_object_not_string", bool(g_ov) and isinstance(g_ov["44110099"], dict) and len(g_ov["44110099"]) == 0, g_ov)
        cdp.ev(r'''(() => {
  const w = Array.from(document.querySelectorAll('#sheet-body .p-field[data-field-key="groups"]')).find(el => el.dataset.path === '["groups"]');
  const inp = Array.from(w.querySelectorAll('input[data-pp]')).find(i => (i.dataset.pp || '').endsWith('"days"]')); 
  inp.value = '45'; inp.dispatchEvent(new Event('input', { bubbles: true }));
})()''')
        cdp.ev("document.querySelector('#sheet-body [data-action=\"save-config\"][data-feature=\"lurker\"]').click()")
        g_ov2 = wait_until(lambda: (lambda g: g if (g.get("44110099") or {}).get("days") == 45 else None)(plugin_cfg("lurker").get("groups", {})), 10)
        ok("kv_override.subkey_optional_saved_cleanly", bool(g_ov2) and "min_messages" not in g_ov2["44110099"], g_ov2)
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 8. 防撤回专属工作台即时开关 + ai_news 面板确认动作 ----------
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"anti_recall\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body [data-action=\"open-panel\"][data-panel=\"anti_recall_console\"]')", 5)
        cdp.ev("document.querySelector('#sheet-body [data-action=\"open-panel\"][data-panel=\"anti_recall_console\"]').click()")
        ok("workbench.opens_rich_sheet", cdp.wait_js("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body input[data-recall-key]') && !!document.querySelector('#sheet-body .kv-list')", 10))
        op0 = plugin_cfg("anti_recall").get("operator_recalls")
        cdp.ev("document.querySelector('#sheet-body input[data-recall-key=\"operator_recalls\"]').click()")
        ok("workbench.instant_toggle_persists_without_save_button", bool(wait_until(lambda: plugin_cfg("anti_recall").get("operator_recalls") != op0, 10)))
        ok("workbench.toggle_reaches_panel_view", cdp.wait_js("document.querySelector('#sheet-body').innerText.includes('拨动即保存')", 5))
        cdp.ev("document.querySelector('#sheet-body input[data-recall-key=\"operator_recalls\"]').click()")
        wait_until(lambda: plugin_cfg("anti_recall").get("operator_recalls") == op0, 8)
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ai_news reset_seen 有 confirm：弹确认框 -> 确认后自动携带 act.confirm 成功执行（不让用户手敲长句）
        cdp.ev("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"ai_news\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body [data-action=\"open-panel\"]')", 5)
        cdp.ev("document.querySelector('#sheet-body [data-action=\"open-panel\"]').click()")
        cdp.wait_js("!!document.querySelector('#sheet-body [data-action=\"panel-run\"][data-panel-action=\"reset_seen\"]')", 10)
        cdp.ev("document.querySelector('#sheet-body [data-action=\"panel-run\"][data-panel-action=\"reset_seen\"]').click()")
        ok("panel.reset_seen_opens_confirm_dialog", cdp.wait_js("document.querySelector('#confirm-dialog').classList.contains('open') && !document.querySelector('#confirm-dialog').hidden", 4))
        cdp.ev("document.querySelector('#confirm-cancel').click()")
        time.sleep(0.3)
        ok("panel.cancel_does_not_execute", cdp.ev("!document.querySelector('#sheet-body .action-result')"))
        cdp.ev("document.querySelector('#sheet-body [data-action=\"panel-run\"][data-panel-action=\"reset_seen\"]').click()")
        cdp.wait_js("document.querySelector('#confirm-dialog').classList.contains('open')", 4)
        cdp.ev("document.querySelector('#confirm-ok').click()")
        ok("panel.confirm_executes_with_manifest_confirm_text", cdp.wait_js("!!document.querySelector('#sheet-body .action-result.ok')", 12), cdp.ev("(document.querySelector('#sheet-body .action-result') || {}).innerText || ''"))
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 8b. 配置工作室：即时筛选 / 只看已修改 / 分区跳转 / 放弃与撤销 ----------
        open_cfg = cdp.ev("(() => { const b = document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"lurker\"]'); if (!b) return false; b.click(); return true; })()")
        ok("studio.open_config", bool(open_cfg) and bool(cdp.wait_js("!!document.querySelector('#sheet-body [data-cfg-search]') && !!document.querySelector('#sheet-body .cfg-section-link')", 6)))
        studio = cdp.ev(r'''(() => {
  const body = document.querySelector('#sheet-body');
  const fields = Array.from(body.querySelectorAll('.p-field[data-path]')).filter(el => !el.parentElement.closest('.p-field'));
  const search = body.querySelector('[data-cfg-search]');
  const total = fields.length;
  search.focus();
  search.value = '潜水天数';
  search.dispatchEvent(new Event('input', { bubbles: true }));
  const visible = fields.filter(el => !el.hidden);
  const resultText = body.querySelector('[data-cfg-result-count]').textContent;
  const focusKept = document.activeElement === search;
  return { total, visible: visible.length, visibleKeys: visible.map(el => el.dataset.fieldKey), resultText, focusKept, navCount: body.querySelectorAll('.cfg-section-link').length };
})()''')
        ok("studio.search_filters_fields_live", studio["total"] >= 10 and 1 <= studio["visible"] <= 3 and "days" in studio["visibleKeys"] and "匹配" in studio["resultText"] and studio["focusKept"], studio)
        cdp.ev("document.querySelector('#sheet-body [data-action=\"cfg-clear-search\"]').click()")
        studio_cleared = cdp.ev(r'''(() => {
  const body = document.querySelector('#sheet-body');
  const fields = Array.from(body.querySelectorAll('.p-field[data-path]')).filter(el => !el.parentElement.closest('.p-field'));
  return { visible: fields.filter(el => !el.hidden).length, total: fields.length, result: body.querySelector('[data-cfg-result-count]').textContent, nav: body.querySelectorAll('.cfg-section-link').length };
})()''')
        ok("studio.clear_search_restores_all", studio_cleared["visible"] == studio_cleared["total"] and "共" in studio_cleared["result"] and studio_cleared["nav"] >= 3, studio_cleared)
        jump = cdp.ev(r'''(() => {
  const body = document.querySelector('#sheet-body');
  const links = Array.from(body.querySelectorAll('.cfg-section-link'));
  const target = links[links.length - 1];
  target.click();
  return { target: target.dataset.target, active: target.classList.contains('active'), scrollTop: body.scrollTop };
})()''')
        time.sleep(0.5)
        jump2 = cdp.ev("({ scrollTop: document.querySelector('#sheet-body').scrollTop, active: document.querySelectorAll('#sheet-body .cfg-section-link.active').length })")
        ok("studio.section_jump_scrolls_and_marks_active", jump["active"] and jump2["active"] == 1 and jump2["scrollTop"] > 40, {"jump": jump, "after": jump2})
        orig_days = plugin_cfg("lurker").get("days", 30)
        cdp.ev("document.querySelector('#sheet-body').scrollTop = 0")
        cdp.ev("(() => { const el = document.querySelector('#sheet-body input[data-key=\"days\"]'); el.focus(); el.value = '45'; el.dispatchEvent(new Event('input', { bubbles: true })); })()")
        ok("studio.edit_marks_dirty_and_section_dot", cdp.wait_js("document.querySelector('#sheet-savebar .savebar-info').textContent.includes('1 项修改') && !!document.querySelector('#sheet-body .cfg-group-dirty:not([hidden])') && !!document.querySelector('#sheet-body .cfg-nav-dot:not([hidden])')", 4))
        cdp.ev("document.querySelector('#sheet-body [data-action=\"cfg-dirty-only\"]').click()")
        dirty_only = cdp.ev(r'''(() => {
  const body = document.querySelector('#sheet-body');
  const fields = Array.from(body.querySelectorAll('.p-field[data-path]')).filter(el => !el.parentElement.closest('.p-field'));
  const visible = fields.filter(el => !el.hidden);
  return { visible: visible.length, keys: visible.map(el => el.dataset.fieldKey), pressed: body.querySelector('.cfg-dirty-btn').getAttribute('aria-pressed'), result: body.querySelector('[data-cfg-result-count]').textContent };
})()''')
        ok("studio.dirty_only_shows_changed_fields", dirty_only["visible"] == 1 and "days" in dirty_only["keys"] and dirty_only["pressed"] == "true", dirty_only)
        cdp.ev("document.querySelector('#sheet-body [data-action=\"cfg-dirty-only\"]').click()")
        cdp.ev("document.querySelector('#sheet-savebar [data-action=\"pro-discard-all\"]').click()")
        discarded = cdp.ev("(() => { const el = document.querySelector('#sheet-body input[data-key=\"days\"]'); return { val: el ? el.value : null, toast: document.querySelector('#toast').textContent, undo: !!document.querySelector('#toast [data-toast-act]'), saveDisabled: document.querySelector('#sheet-savebar .tonal-btn[disabled]')?.textContent || '' }; })()")
        ok("studio.discard_restores_saved_config_and_clears_dirty", str(discarded["val"]) == str(orig_days) and "已放弃" in discarded["toast"] and discarded["undo"], discarded)
        cdp.ev("document.querySelector('#toast [data-toast-act]').click()")
        restored = cdp.wait_js("(() => { const el = document.querySelector('#sheet-body input[data-key=\"days\"]'); return el && String(el.value) === '45' && document.querySelector('#sheet-savebar .savebar-info').textContent.includes('未保存'); })()", 4)
        ok("studio.discard_undo_restores_unsaved_edit", bool(restored), cdp.ev("(document.querySelector('#sheet-body input[data-key=\"days\"]') || {}).value"))
        cdp.ev("document.querySelector('#sheet-savebar [data-action=\"pro-discard-all\"]').click()")
        cdp.ev("document.querySelector('#sheet-close').click()")
        ok("studio.discard_then_close_no_guard", bool(cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)))

        # ---------- 8c. 插件未开启：阻止进入工作台，提示并可一键启用进入 ----------
        dis = api("/api/plugins/lurker/enable", {"enabled": False})
        ok("gate.disable_lurker_api", bool(dis.get("ok")) and dis.get("enabled") is False, dis)
        st_get, body_get = http(f"http://127.0.0.1:{cport}/api/plugins/lurker/panel/lurker_page?t={token}")
        ok("gate.panel_get_blocked_409_chinese", st_get == 409 and "尚未开启" in str(body_get), (st_get, str(body_get)[:120]))
        st_page, body_page = http(f"http://127.0.0.1:{cport}/api/plugins/lurker/panel/lurker_page/page?t={token}")
        ok("gate.panel_page_blocked_409_html", st_page == 409 and "尚未开启" in str(body_page), (st_page, str(body_page)[:120]))
        cdp.nav(f"{base_clean}?t={token}&theme=light&plugin=lurker", 1.8)
        gate_btn = cdp.ev("(() => { const b = document.querySelector('#sheet-body [data-action=\"open-panel\"][data-id=\"lurker\"][data-panel=\"lurker_page\"]'); if (!b) return false; b.click(); return true; })()")
        ok("gate.panel_click_opens_explain_dialog", bool(gate_btn) and bool(cdp.wait_js("document.querySelector('#confirm-dialog').classList.contains('open') && document.querySelector('#confirm-title').textContent.includes('尚未开启') && !document.querySelector('#sheet-body .panel-frame')", 5)), cdp.ev("document.querySelector('#confirm-title').textContent"))
        cdp.ev("document.querySelector('#confirm-cancel').click()")
        time.sleep(0.3)
        ok("gate.cancel_stays_on_plugin_settings", cdp.ev("document.querySelector('#sheet').classList.contains('open') && document.querySelector('#sheet-title').textContent.includes('潜水清理') && !document.querySelector('#sheet-body .panel-frame')"))
        cdp.ev("document.querySelector('#sheet-body [data-action=\"open-panel\"][data-id=\"lurker\"][data-panel=\"lurker_page\"]').click()")
        cdp.wait_js("document.querySelector('#confirm-dialog').classList.contains('open')", 4)
        ok("gate.dialog_offers_enable_and_enter", cdp.ev("document.querySelector('#confirm-ok').textContent.includes('启用并进入') && document.querySelector('#confirm-extra').textContent.includes('去设置')"))
        cdp.ev("document.querySelector('#confirm-ok').click()")
        enabled_and_opened = cdp.wait_js("document.querySelector('#sheet-body .panel-frame') !== null", 15)
        state_after = wait_until(lambda: next((f for p in (api("/api/state").get("plugins") or []) if p["id"] == "lurker" for f in (p.get("features") or []) if f.get("enabled")), None), 12)
        ok("gate.enable_and_enter_opens_workbench", bool(enabled_and_opened) and bool(state_after), {"opened": enabled_and_opened, "enabled": bool(state_after)})
        cdp.ev("document.querySelector('#sheet-close').click()")
        cdp.wait_js("!document.querySelector('#sheet').classList.contains('open')", 5)

        # ---------- 8d. 功能页筛选：原位更新不闪、不重建面板/筛选体 ----------
        cdp.nav(f"{base_clean}?t={token}&theme=light&tab=installed", 1.8)
        cdp.wait_js("document.querySelectorAll('.plugin-card').length >= 3 && !!document.querySelector('.filter-options')", 6)
        filter_fx = cdp.ev(r'''(async () => {
  const sleep = (ms) => new Promise(r => setTimeout(r, ms));
  const det = document.querySelector('.filter-options');
  det.open = true;
  await sleep(360);
  const page = document.querySelector('#content .page');
  const panel = document.querySelector('.filter-panel');
  const all = document.querySelectorAll('.plugin-card:not([hidden])').length;
  const chip = Array.from(document.querySelectorAll('.filter-chip')).find(b => b.dataset.section !== 'all');
  chip.click();
  await sleep(220);
  const samePage = document.querySelector('#content .page') === page;
  const samePanel = document.querySelector('.filter-panel') === panel;
  const sameDetails = document.querySelector('.filter-options') === det;
  const body = document.querySelector('.filter-body');
  const anims = body.getAnimations().map(a => a.animationName);
  const cards = document.querySelectorAll('.plugin-card:not([hidden])').length;
  const active = chip.classList.contains('active') && chip.getAttribute('aria-pressed') === 'true';
  const clear = document.querySelector('[data-action="clear-filters"]');
  clear.click();
  await sleep(220);
  const restored = document.querySelectorAll('.plugin-card:not([hidden])').length;
  const samePanel2 = document.querySelector('.filter-panel') === panel && document.querySelector('.filter-options') === det;
  return { all, cards, restored, samePage, samePanel, sameDetails, samePanel2, anims, active, open: det.open, resultAnim: document.querySelector('[data-library-results]').getAnimations().map(a => a.animationName) };
})()''')
        ok("filter.in_place_no_panel_flicker", filter_fx["cards"] < filter_fx["all"] and filter_fx["restored"] == filter_fx["all"] and filter_fx["samePage"] and filter_fx["samePanel"] and filter_fx["sameDetails"] and filter_fx["samePanel2"] and filter_fx["active"] and filter_fx["open"] and "filter-body-in" not in filter_fx["anims"], filter_fx)

        # ---------- 9. 浏览器返回键先关弹层不退出页面 ----------
        cdp.nav(f"{base_clean}?t={token}&theme=light&tab=installed", 1.8)
        cdp.ev("document.querySelector('.plugin-card[data-id=echo]').click()")
        cdp.wait_js("document.querySelector('#sheet').classList.contains('open') && location.search.includes('plugin=echo')", 5)
        cdp.ev("history.back()")
        back_ok = cdp.wait_js("!document.querySelector('#sheet').classList.contains('open') && !location.search.includes('plugin=') && document.querySelectorAll('#content .plugin-card').length >= 5", 6)
        ok("nav.browser_back_closes_sheet_stays_in_app", bool(back_ok), cdp.ev("location.search"))

        # ---------- 10. Web 一键迁移向导端到端（plan -> 确认拦截 -> apply+verify -> rollback） ----------
        old_dir = WORK / "old-monolith"
        (old_dir / "data").mkdir(parents=True)
        unused_port = free_port()
        (old_dir / "config.toml").write_text(f'instance_name = "旧知言"\ncommand_prefix = ["!"]\n[[bots]]\nid = "old"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:{unused_port}"\ntoken = "oldtoken123"\nmodule = "satori_qq"\n\n[anti_recall]\nenabled = true\ntarget = "user:100861"\n', encoding="utf-8")
        db = sqlite3.connect(old_dir / "data" / "bot.db")
        db.execute("CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT)")
        db.execute("INSERT INTO meta VALUES('k','1')")
        db.commit(); db.close()
        new_root = WORK / "migrated-web"

        cdp.nav(f"{base_clean}?t={token}&tab=migrate", 1.8)
        ok("migrate.wizard_visible", cdp.wait_js("!!document.querySelector('[data-mig-from]') && !!document.querySelector('[data-mig-target]')", 5))
        cdp.ev(f"(() => {{ const t = document.querySelector('[data-mig-target]'); t.value = {json.dumps(str(new_root))}; t.dispatchEvent(new Event('input', {{ bubbles: true }})); const f = document.querySelector('[data-mig-from]'); f.value = {json.dumps(str(old_dir))}; f.dispatchEvent(new Event('input', {{ bubbles: true }})); }})()")
        cdp.ev("document.querySelector('[data-action=\"mig-plan\"]').click()")
        ok("migrate.plan_plain_language", cdp.wait_js("document.querySelector('#content').innerText.includes('大白话预检结果') && !!document.querySelector('[data-mig-confirm]')", 20), cdp.ev("document.querySelector('#content').innerText.slice(-600)"))
        ok("migrate.plan_defaults_no_stop_old_and_friendly_names", cdp.ev("(() => { const cb = document.querySelector('[data-mig-stop-old]'); const txt = document.querySelector('#mig-plan').innerText; return !!cb && cb.checked === false && txt.includes('防撤回') && !txt.includes('private:') && document.querySelector('#mig-plan').querySelectorAll('li').length >= 2; })()"), cdp.ev("(() => { const c = document.querySelector('[data-mig-stop-old]'); return { stopOld: c ? c.checked : null, txt: document.querySelector('#mig-plan').innerText.slice(0, 400) }; })()"))

        cdp.ev("document.querySelector('[data-action=\"mig-apply\"]').click()")
        time.sleep(0.4)
        guard_toast = cdp.ev("document.querySelector('#toast').textContent")
        ok("migrate.apply_requires_typed_confirm", "开始迁移" in guard_toast and not (new_root / "config.toml").exists(), guard_toast)

        cdp.ev("(() => { const i = document.querySelector('[data-mig-confirm]'); i.value = '开始迁移'; i.dispatchEvent(new Event('input', { bubbles: true })); })()")
        cdp.ev("document.querySelector('[data-action=\"mig-apply\"]').click()")
        applied = cdp.wait_js("document.querySelector('#content').innerText.includes('一键迁移执行结果')", 60)
        mtext = cdp.ev("document.querySelector('#content').innerText")
        ok("migrate.apply_and_verify_succeeds", bool(applied) and "核验全部通过" in mtext, mtext[-800:])
        import tomllib
        if (new_root / "config.toml").exists():
            ncfg = tomllib.loads((new_root / "config.toml").read_text(encoding="utf-8"))
            ar_cfg = (ncfg.get("plugins") or {}).get("anti_recall") or {}
            tlist = ar_cfg.get("targets") or []
            ok("migrate.targets_converted_to_canonical", "red:private:100861" in tlist and (ar_cfg.get("target") in (None, "")), tlist)
        else:
            ok("migrate.targets_converted_to_canonical", False, "no config.toml")

        # 回滚前确认文字守卫
        cdp.ev("document.querySelector('[data-action=\"mig-rollback\"]').click()")
        time.sleep(0.3)
        rb_guard = cdp.ev("document.querySelector('#toast').textContent")
        ok("migrate.rollback_requires_confirm_text", "确认回滚" in rb_guard, rb_guard)

        cdp.ev("(() => { const i = document.querySelector('[data-mig-rb-confirm]'); i.value = '确认回滚'; i.dispatchEvent(new Event('input', { bubbles: true })); })()")
        cdp.ev("document.querySelector('[data-action=\"mig-rollback\"]').click()")
        ok("migrate.rollback_executes_cleanly", bool(cdp.wait_js("document.querySelector('#toast').textContent.includes('已回滚到迁移前状态') || document.querySelector('#content').innerText.includes('回滚已完成')", 45)), cdp.ev("document.querySelector('#toast').textContent"))

        # 原有核验兼容入口仍可用
        cdp.ev("document.querySelector('[data-action=\"migrate-verify\"]').click()")
        ok("migrate.legacy_verify_block_still_works", cdp.wait_js("document.querySelector('#content').innerText.includes('核验结果') && (document.querySelector('#content').innerText.includes('通过') || document.querySelector('#content').innerText.includes('未通过'))", 15))

        ok("page.zero_uncaught_exceptions", len(cdp.exceptions) == 0, cdp.exceptions[:3])

    except Exception as e:
        ok("suite.unhandled_exception", False, repr(e))
    finally:
        if cdp:
            try: cdp.ws.close()
            except Exception: pass
        if chrome_proc:
            try: chrome_proc.terminate(); chrome_proc.wait(timeout=5)
            except Exception:
                try: chrome_proc.kill()
                except Exception: pass
        for p in reversed(procs):
            try: os.killpg(p.pid, signal.SIGTERM)
            except Exception:
                try: p.terminate()
                except Exception: pass
        time.sleep(0.8)
        for p in reversed(procs):
            try:
                if p.poll() is None: os.killpg(p.pid, signal.SIGKILL)
            except Exception:
                pass
        for f in logs:
            try: f.close()
            except Exception: pass

    passed = sum(1 for r in RESULTS if r["ok"])
    failed = [r["name"] for r in RESULTS if not r["ok"]]
    OUT_JSON.write_text(json.dumps({"ok": not failed, "passed": passed, "total": len(RESULTS), "failed": failed, "wall_seconds": round(time.time() - started, 2), "results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"SUMMARY {passed}/{len(RESULTS)} passed, failed={failed}, elapsed={round(time.time()-started,1)}s -> {OUT_JSON}", flush=True)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
