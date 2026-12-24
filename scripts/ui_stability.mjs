import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const port = 9311;
const profile = '/data/data/com.termux/files/usr/tmp/stability-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
for (let i = 0; i < 150; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) break; } catch {} await sleep(100); }
const version = await (await fetch('http://127.0.0.1:' + port + '/json/version')).json();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); const events = [];
ws.onmessage = (ev) => { const m = JSON.parse(ev.data); if (m.id && pending.has(m.id)) { const { res, rej } = pending.get(m.id); pending.delete(m.id); m.error ? rej(new Error(JSON.stringify(m.error))) : res(m.result); } else if (m.method === 'Runtime.exceptionThrown' || m.method === 'Log.entryAdded' || m.method === 'Runtime.consoleAPICalled') events.push(m); };
function send(method, params = {}, sid) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId: sid })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const attached = await send('Target.attachToTarget', { targetId: target.targetId, flatten: true });
const sid = attached.sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Log.enable', {}, sid); await send('Network.enable', {}, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function ev(expression) { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js: ' + JSON.stringify(r.exceptionDetails)); return r.result.value; }
async function nav(u, wait = 1800) { await send('Page.navigate', { url: u }, sid); await sleep(wait); }
const origin = new URL(url).origin;
const tok = new URL(url).searchParams.get('t') || '';
const expectedVersion = await fetch(origin + '/api/state?t=' + encodeURIComponent(tok)).then((r) => r.json()).then((d) => d.host.version);
const baseParams = new URL(url).search;
const sep = baseParams ? '&' : '?';
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + ' :: ' + JSON.stringify(detail).slice(0, 240)); }

await nav(url, 2000);
const openInfo = await ev("(() => ({ toast: document.querySelector('#toast').className, toastText: document.querySelector('#toast').textContent, warns: document.querySelectorAll('.chip.warn:not([hidden]), .notice.warn, .chip.err:not([hidden]), .notice.err').length, status: document.querySelector('#host-status').textContent, search: location.search, title: document.title, cards: document.querySelectorAll('.card').length, home: !!document.querySelector('.home-page .home-lead'), anim: (document.querySelector('.page') ? getComputedStyle(document.querySelector('.page')).animationName : 'missing'), favicon: document.querySelector('link[rel=icon]')?.getAttribute('href') }))()");
check('open_no_toast', !openInfo.toast.includes('show'), openInfo);
check('open_no_warnings', openInfo.warns === 0, openInfo.warns);
check('open_token_stripped', !openInfo.search.includes('t='), openInfo.search);
check('open_cards', openInfo.home && openInfo.status !== '' && !openInfo.status.includes('正在连接'), { home: openInfo.home, status: openInfo.status });

// reload bare origin with localStorage cleared but cookie present
await ev("localStorage.removeItem('acumen_token')");
await nav(origin + '/', 2000);
const cookieInfo = await ev("(() => ({ toast: document.querySelector('#toast').className, cards: document.querySelectorAll('.card').length, home: !!document.querySelector('.home-page .home-lead'), status: document.querySelector('#host-status').textContent, issue: document.body.innerText.includes('需要控制台访问口令') }))()");
check('cookie_reauth_bare_origin', !cookieInfo.toast.includes('show') && cookieInfo.home && !cookieInfo.issue && cookieInfo.status !== '' && !cookieInfo.status.includes('正在连接'), cookieInfo);

// stability on each tab
const tabs = ['installed','recovery','logs','config','ambient','oai'];
for (const tab of tabs) {
  await nav(origin + '/?tab=' + tab, 2000);
  const info = await ev("(async () => { const before = { anim: (document.querySelector('.page') ? getComputedStyle(document.querySelector('.page')).animationName : 'missing'), mut: 0, child: 0 }; const obs = new MutationObserver((l) => { before.mut += l.length; for (const m of l) if (m.type === 'childList') before.child++; }); obs.observe(document.querySelector('#content'), { childList: true, subtree: true, characterData: true, attributes: true }); window.scrollTo(0, 500); const y0 = window.scrollY; await new Promise(r => setTimeout(r, 4500)); const y1 = window.scrollY; obs.disconnect(); return { ...before, y0, y1, toast: document.querySelector('#toast').className, overflow: document.documentElement.scrollWidth - window.innerWidth, text: (document.querySelector('#content')?.innerText || '').slice(0, 40).split(String.fromCharCode(10)).join(' ') }; })()");
  const liveLimit = process.env.UI_LIVE === '1' && ['installed','jobs','recovery','logs'].includes(tab) ? 600 : 2;
  check('tab_' + tab + '_stable', info.mut <= liveLimit && info.y0 === info.y1 && !info.toast.includes('show') && info.overflow <= 1 && info.anim === 'none', info);
}
const errs = events.filter((e) => e.method === 'Runtime.exceptionThrown' || (e.method === 'Log.entryAdded' && e.params.entry.level === 'error')).map((e) => e.method === 'Runtime.exceptionThrown' ? e.params.exceptionDetails.text : e.params.entry.text);
check('no_console_errors', errs.filter((x) => !/favicon/i.test(x)).length === 0, errs);
const ctx = await send('Target.createBrowserContext');
const t2 = await send('Target.createTarget', { url: 'about:blank', browserContextId: ctx.browserContextId });
const sid2 = (await send('Target.attachToTarget', { targetId: t2.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid2); await send('Runtime.enable', {}, sid2);
await send('Page.navigate', { url: origin + '/' }, sid2); await sleep(1700);
const r2 = await send('Runtime.evaluate', { expression: "({ toast: document.querySelector('#toast').className, hint: document.body.innerText.includes('acumen console'), status: document.querySelector('#host-status').textContent })", returnByValue: true }, sid2);
const unauth = r2.result.value;
check('unauthorized_inline_no_toast', !unauth.toast.includes('show') && unauth.hint, unauth);
await send('Target.closeTarget', { targetId: t2.targetId });
await send('Target.disposeBrowserContext', { browserContextId: ctx.browserContextId });
fs.rmSync(profile, { recursive: true, force: true });
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const summary = { ok: failed.length === 0, failures: failed.map(([k]) => k), results };
if (process.argv[3]) fs.writeFileSync(process.argv[3], JSON.stringify(summary, null, 2));
console.log(JSON.stringify({ ok: summary.ok, count: Object.keys(results).length, failures: summary.failures }));
chrome.kill();
process.exit(failed.length ? 1 : 0);
