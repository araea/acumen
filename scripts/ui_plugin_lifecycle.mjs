import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const apkg = process.argv[3];
const dataDir = process.argv[4] || '';
const token = new URL(url).searchParams.get('t') || '';
const port = 9312;
const profile = '/data/data/com.termux/files/usr/tmp/lifecycle-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
for (let i = 0; i < 150; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) break; } catch {} await sleep(100); }
const version = await (await fetch('http://127.0.0.1:' + port + '/json/version')).json();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map();
ws.onmessage = (ev) => { const m = JSON.parse(ev.data); if (m.id && pending.has(m.id)) { const { res, rej } = pending.get(m.id); pending.delete(m.id); m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result); } };
function send(method, params = {}, sid) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId: sid })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function ev(expression) { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js: ' + JSON.stringify(r.exceptionDetails)); return r.result.value; }
async function waitFor(expr, timeout = 6000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(120); } return false; }
const api = (p, init) => fetch(new URL(p, url).toString(), init).then((r) => r.json());
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + ' :: ' + JSON.stringify(detail).slice(0, 240)); }

const st0 = await api('/api/state?t=' + encodeURIComponent(token));
check('preinstalled', st0.plugins.some((p) => p.id === 'echo'), st0.plugins.map((p) => p.id));
const marker = dataDir ? dataDir + '/data/echo/keep.txt' : '';
if (dataDir) { fs.mkdirSync(dataDir + '/data/echo', { recursive: true }); fs.writeFileSync(marker, 'keep'); }
const listUrl = new URL(url); listUrl.searchParams.set('tab', 'installed');
await send('Page.navigate', { url: listUrl.toString() }, sid); await sleep(2200);
await waitFor("!!document.querySelector('.plugin-card[data-id=echo]')", 6000);
await ev("document.querySelector('.plugin-card[data-id=echo]').click()"); await sleep(450);
await ev("(() => { const d = document.querySelector('#sheet-body details.plugin-manage'); if (d) d.open = true; const b = document.querySelector('#sheet-body [data-action=\"remove-plugin\"]'); if (b) b.scrollIntoView({ block: 'center' }); return true; })()"); await sleep(250);
const sheet = await ev("(() => { const b = document.querySelector('#sheet-body [data-action=\"remove-plugin\"]'); const r = b ? b.getBoundingClientRect() : null; return { open: document.querySelector('#sheet').classList.contains('open'), btn: !!b, visible: r ? (r.top >= 0 && r.top < innerHeight) : false, text: b ? b.textContent : '' }; })()");
check('sheet_uninstall_visible', sheet.open && sheet.btn && sheet.visible, sheet);
// cancel path first
await ev("document.querySelector('#sheet-body [data-action=\"remove-plugin\"]').click()"); await sleep(250);
const dlg = await ev("(() => ({ open: !document.querySelector('#confirm-dialog').hidden, title: document.querySelector('#confirm-title').textContent, body: document.querySelector('#confirm-body').textContent }))()");
check('confirm_dialog_opens', dlg.open && dlg.title.includes('卸载'), dlg);
await ev("document.querySelector('#confirm-cancel').click()"); await sleep(450);
await ev("document.querySelector('#sheet-body [data-action=\"remove-plugin\"]').click()"); await sleep(250);
await ev("document.querySelector('#confirm-ok').click()");
const removed = await waitFor("(async () => { const r = await fetch('/api/state?t=" + encodeURIComponent(token) + "'); const d = await r.json(); return !d.plugins.some((p) => p.id === 'echo'); })()", 6000);
check('ui_uninstall_removed', removed, removed);
await sleep(400);
const after = await ev("(() => ({ sheetOpen: document.querySelector('#sheet').classList.contains('open'), toast: document.querySelector('#toast').textContent, cards: Array.from(document.querySelectorAll('.card-title')).map((e) => e.textContent).join('|').slice(0, 80) }))()");
check('ui_uninstall_result', !after.sheetOpen && after.toast.includes('已卸载'), after);
const cfgText = dataDir ? fs.readFileSync(dataDir + '/config.toml', 'utf8') : '';
check('config_preserved', !dataDir || cfgText.includes('[plugins.echo]'), cfgText.includes('[plugins.echo]'));
check('data_preserved', !marker || fs.existsSync(marker), marker);
// reinstall via API upload
const bytes = fs.readFileSync(apkg);
const up = await fetch(new URL('/api/install?t=' + encodeURIComponent(token), url), { method: 'POST', headers: { 'content-type': 'application/octet-stream' }, body: bytes }).then((r) => r.json());
check('reinstall_api', up.ok, up);
const st1 = await api('/api/state?t=' + encodeURIComponent(token));
check('reinstall_state', st1.plugins.some((p) => p.id === 'echo'), st1.plugins.map((p) => p.id));
const cfgAfter = dataDir ? fs.readFileSync(dataDir + '/config.toml', 'utf8') : '';
check('config_still_preserved', !dataDir || cfgAfter.includes('[plugins.echo]'), cfgAfter.includes('[plugins.echo]'));
fs.rmSync(profile, { recursive: true, force: true });
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const summary = { ok: failed.length === 0, failures: failed.map(([k]) => k), results };
if (process.argv[5]) fs.writeFileSync(process.argv[5], JSON.stringify(summary, null, 2));
console.log(JSON.stringify(summary));
chrome.kill();
process.exit(failed.length ? 1 : 0);
