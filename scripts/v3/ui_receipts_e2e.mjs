import { spawn } from 'node:child_process';
import fs from 'node:fs';
const url = process.argv[2];
const origin = new URL(url).origin;
const port = 9313;
const profile = '/data/data/com.termux/files/usr/tmp/rcpt-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true });
fs.mkdirSync(profile, { recursive: true });
const chrome = spawn('/data/data/com.termux/files/usr/bin/chromium-browser', ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
for (let i = 0; i < 150; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) break; } catch {} await sleep(100); }
const v = await (await fetch('http://127.0.0.1:' + port + '/json/version')).json();
const ws = new WebSocket(v.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0;
const pending = new Map();
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data);
  if (m.id && pending.has(m.id)) {
    const p = pending.get(m.id);
    pending.delete(m.id);
    if (m.error) p.rej(new Error(JSON.stringify(m.error)));
    else p.res(m.result);
  }
};
function send(method, params = {}, sid) {
  const id = ++seq;
  return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId: sid })); });
}
const t = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: t.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid);
await send('Runtime.enable', {}, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function ev(x) { const r = await send('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails)); return r.result.value; }
await send('Page.navigate', { url }, sid);
await sleep(1800);
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + ' :: ' + JSON.stringify(detail).slice(0, 200)); }
const a = await ev("({ badge: document.querySelector('#badge-failed').textContent, hidden: document.querySelector('#badge-failed').hidden, toast: document.querySelector('#toast').className })");
check('rcpt.badge_counts_active', a.badge.includes('2') && !a.hidden && !a.toast.includes('show'), a);
await send('Page.navigate', { url: origin + '/?tab=recovery' }, sid);
await sleep(2200);
const b = await ev("({ dismiss: document.querySelectorAll('[data-action=receipt-dismiss]').length, all: document.querySelectorAll('[data-action=dismiss-all-failed]').length })");
check('rcpt.recovery_lists_active', b.dismiss === 2 && b.all === 1, b);
await ev("document.querySelector('[data-action=receipt-dismiss]').click()");
await sleep(900);
const c = await ev("({ badge: document.querySelector('#badge-failed').textContent, hidden: document.querySelector('#badge-failed').hidden, dismiss: document.querySelectorAll('[data-action=receipt-dismiss]').length })");
check('rcpt.dismiss_one', c.badge.includes('1') && !c.hidden && c.dismiss === 1, c);
await ev("document.querySelector('[data-action=dismiss-all-failed]').click()");
await sleep(250);
const d = await ev("({ dlg: !document.querySelector('#confirm-dialog').hidden, title: document.querySelector('#confirm-title').textContent })");
check('rcpt.dismiss_all_confirm', d.dlg && d.title.includes(String.fromCharCode(24573)), d);
await ev("document.querySelector('#confirm-ok').click()");
await sleep(1100);
const e = await ev("({ hidden: document.querySelector('#badge-failed').hidden, dismiss: document.querySelectorAll('[data-action=receipt-dismiss]').length, history: document.querySelectorAll('.dismissed-history').length, summary: document.querySelector('.dismissed-history summary') ? document.querySelector('.dismissed-history summary').textContent : '' })");
check('rcpt.dismiss_all_clears_badge', e.hidden && e.dismiss === 0 && e.history === 1 && e.summary.length > 0, e);
const failed = Object.entries(results).filter(([, v]) => !v.ok);
if (process.argv[3]) fs.writeFileSync(process.argv[3], JSON.stringify({ ok: failed.length === 0, results }, null, 2));
console.log(JSON.stringify({ ok: failed.length === 0, count: Object.keys(results).length }));
fs.rmSync(profile, { recursive: true, force: true });
chrome.kill();
process.exit(failed.length ? 1 : 0);
