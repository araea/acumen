#!/usr/bin/env node
// 生产只读巡检：真实 Chromium 打开记忆搜索 / 失败回执 / 可获取三页并截图；不点击任何写操作。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outDir = process.argv[3] || '';
const outJson = process.argv[4] || '';
if (!url) { console.error('usage: ui_prod_check.mjs <console-url> [out-dir] [out.json]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9450 + (process.pid % 80);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-prod-ui-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
for (let i = 0; i < 150; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) break; } catch {} await sleep(100); }
const version = await (await fetch('http://127.0.0.1:' + port + '/json/version')).json();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') jsErrors += 1;
  if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); }
};
function send(method, params = {}, sessionId) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
async function ev(expr) { const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js error'); return r.result.value; }
async function waitFor(expr, timeout = 12000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(150); } return false; }
async function shot(name) { if (!outDir) return; const res = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name), Buffer.from(res.data, 'base64')); }
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + ' :: ' + JSON.stringify(detail).slice(0, 350)); }
const sep = url.includes('?') ? '&' : '?';
try {
  await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
  await send('Page.navigate', { url: url + sep + 'tab=memory&theme=light' }, sid);
  const ready = await waitFor("!!document.querySelector('#mem-q') && !!document.querySelector('.mem-welcome') && !document.querySelector('#mem-group').disabled && document.querySelectorAll('#mem-group option').length >= 5", 15000);
  const welcome = await ev("(() => { const t = document.querySelector('.mem-welcome').textContent; return { text: t.slice(0, 260), overflow: document.documentElement.scrollWidth - window.innerWidth, nav: document.querySelectorAll('.nav-item').length, groups: document.querySelectorAll('#mem-group option').length - 1 }; })()");
  check('prod.memory_open', ready && welcome.text.includes('已索引') && welcome.overflow <= 1 && welcome.nav === 6 && welcome.groups >= 100, welcome);
  await shot('prod-memory-welcome.png');
  await ev("(() => { const i = document.querySelector('#mem-q'); i.focus(); i.value = '今天'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
  const got = await waitFor("document.querySelectorAll('#mem-results .mem-card').length >= 15 && /显示/.test((document.querySelector('.mem-summary') || {}).textContent || '')", 15000);
  const resInfo = await ev("(() => { const cards = Array.from(document.querySelectorAll('#mem-results .mem-card')); return { cards: cards.length, hits: document.querySelectorAll('.mem-hit').length, summary: (document.querySelector('.mem-summary') || {}).textContent, first: (cards[0] ? cards[0].querySelector('.mem-snippet').textContent : '').slice(0, 80), sources: cards.slice(0, 4).map((c) => (c.querySelector('.mem-source') || {}).textContent), overflow: document.documentElement.scrollWidth - window.innerWidth }; })()");
  check('prod.memory_search', got && resInfo.cards >= 15 && resInfo.hits >= 1 && resInfo.overflow <= 1 && resInfo.sources.every((x) => x && x.length > 0), resInfo);
  await shot('prod-memory-results.png');
  await ev("document.querySelector('#mem-results .mem-open').click()");
  const ctx = await waitFor("!!document.querySelector('.mem-ctx') && document.querySelectorAll('.mem-ctx-row').length >= 2 && document.querySelectorAll('.mem-ctx-row.hit').length === 1", 8000);
  const ctxInfo = await ev("(() => { const hit = document.querySelector('.mem-ctx-row.hit'); const first = document.querySelector('#mem-results .mem-open'); return { rows: document.querySelectorAll('.mem-ctx-row').length, hit: hit ? hit.textContent.slice(0, 120) : '', expanded: first ? first.getAttribute('aria-expanded') : '', overflow: document.documentElement.scrollWidth - window.innerWidth }; })()");
  check('prod.memory_context', ctx && ctxInfo.expanded === 'true' && ctxInfo.overflow <= 1, ctxInfo);
  await ev("(() => { const c = document.querySelector('.mem-card.open'); if (c) c.scrollIntoView({ block: 'center' }); })()");
  await sleep(300); await shot('prod-memory-context.png');

  await send('Page.navigate', { url: url + sep + 'tab=recovery&theme=light' }, sid);
  const recReady = await waitFor("!!document.querySelector('#failed-section') && !!document.querySelector('.recovery-alert')", 15000);
  const rec = await ev("(() => { const b = document.querySelector('#badge-failed'); const al = document.querySelector('.recovery-alert'); const act = al && al.querySelector('.recovery-alert-action button, .recovery-alert-action [data-action]'); const adv = document.querySelector('details.recovery-adv'); const cards = Array.from(document.querySelectorAll('[data-action=receipt-retry]')); return { badge: b ? b.textContent : '', badgeTag: b ? b.tagName : '', alert: (al || {}).textContent || '', alertOk: !!(al && al.classList.contains('recovery-ok')), actionInAlert: !!(act && al && al.contains(act)), advFolded: adv ? !adv.open : false, cards: cards.length, chips: Array.from(document.querySelectorAll('.fail-chip')).map((x) => x.textContent.trim()), quotes: document.querySelectorAll('.receipt-quote').length, tech: document.querySelectorAll('.receipt-tech').length, reasons: Array.from(document.querySelectorAll('.receipt-card .rec-head .chip')).map((x) => x.textContent.trim()).slice(0, 8), overflow: document.documentElement.scrollWidth - window.innerWidth }; })()");
  if (rec.cards >= 1) { check('prod.failures_explained', recReady && rec.badge.includes('未送达') && rec.badgeTag === 'BUTTON' && rec.actionInAlert && rec.alert.includes('条消息发送失败') && rec.chips.length >= 2 && rec.quotes >= 1 && rec.tech >= 1 && rec.advFolded && rec.overflow <= 1, rec); } else { check('prod.failures_empty_state_explained', recReady && rec.alertOk && rec.advFolded && rec.overflow <= 1, rec); }
  await ev("document.querySelector('.recovery-alert').scrollIntoView({ block: 'start' }); window.scrollBy(0, -72);");
  await sleep(350); await shot('prod-recovery-failures.png');

  await send('Page.navigate', { url: url + sep + 'tab=available&theme=light' }, sid);
  const avReady = await waitFor("document.querySelectorAll('.avail-row').length >= 20 && document.querySelectorAll('.avail-group').length >= 5", 15000);
  const av = await ev("(() => { const rows = Array.from(document.querySelectorAll('.avail-row')); const h = rows.map((r) => Math.round(r.getBoundingClientRect().height)); return { rows: rows.length, groups: document.querySelectorAll('.avail-group').length, maxH: Math.max(...h), avgH: Math.round(h.reduce((a, b) => a + b, 0) / Math.max(1, h.length)), summary: (document.querySelector('.section-head') || {}).textContent || '', overflow: document.documentElement.scrollWidth - window.innerWidth, groupNames: Array.from(document.querySelectorAll('.avail-group-head h3')).map((x) => x.textContent) }; })()");
  check('prod.available_compact', avReady && av.rows >= 20 && av.groups >= 5 && av.maxH <= 190 && av.overflow <= 1 && av.summary.includes('已安装'), { rows: av.rows, groups: av.groups, maxH: av.maxH, avgH: av.avgH, summary: av.summary.slice(0, 80) });
  const flatInfo = await ev("(() => { const all = (s) => Array.from(document.querySelectorAll(s)); const chips = all('.filter-chip').map((x) => x.textContent.trim()); return { old: all('.filter-scroll').length, over: all('.filter-grid,.quick-grid').every((g) => g.scrollWidth <= g.clientWidth + 1), chip: all('.filter-panel .filter-chip').length, logo: all('.brand-logo').length, cats: chips.map((x) => x.replace(/[0-9]+/g, '').trim()) }; })()");
  check('prod.filters_flat_and_new_brand', flatInfo.old === 0 && flatInfo.over && flatInfo.chip === 7 && flatInfo.logo >= 2 && flatInfo.cats.includes('群聊管理') && flatInfo.cats.includes('图片与视频'), flatInfo);
  await shot('prod-available-light.png');
  await send('Emulation.setDeviceMetricsOverride', { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false }, sid);
  await ev("document.documentElement.dataset.theme = 'dark'");
  await sleep(400); await shot('prod-available-dark-desktop.png');
  check('prod.no_js_exceptions', jsErrors === 0, jsErrors);
} catch (e) {
  check('prod.script_completed', false, String(e && e.message || e));
}
const failed = Object.values(results).filter((r) => !r.ok).length;
if (outJson) fs.writeFileSync(outJson, JSON.stringify({ ok: failed === 0, count: Object.keys(results).length, failed, results }, null, 2));
try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
try { chrome.kill(); } catch {}
console.log(JSON.stringify({ ok: failed === 0, count: Object.keys(results).length, failed }));
process.exit(failed ? 1 : 0);
