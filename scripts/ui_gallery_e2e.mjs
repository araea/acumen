#!/usr/bin/env node
// 控制台新功能交互验收（CDP）：配置表单保存/撤销/恢复默认/未建模键、设置保存与备份差异/恢复、日志筛选、核验、审计。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outPath = process.argv[3] || '';
if (!url) { console.error('usage: ui_console_e2e.mjs <console-url> [out.json]'); process.exit(2); }
const port = 9800 + (process.pid % 150);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-e2e-profile-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() {
  for (let i = 0; i < 150; i++) {
    try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {}
    await sleep(100);
  }
  throw new Error('chromium devtools did not start');
}
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map();
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); }
};
function send(method, params = {}, sessionId) {
  const id = ++seq;
  return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); });
}
const target = await send('Target.createTarget', { url: 'about:blank' });
const attached = await send('Target.attachToTarget', { targetId: target.targetId, flatten: true });
const sid = attached.sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
await send('Page.addScriptToEvaluateOnNewDocument', { source: "window.confirm = function(){ return true; }; window.alert = function(){};" }, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
const results = {};
function check(name, cond, detail) {
  results[name] = { ok: !!cond, detail };
  console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 300) : ''));
}
async function navigate(tab, wait = 1200) {
  const sep = url.includes('?') ? '&' : '?';
  await send('Page.navigate', { url: url + sep + 'tab=' + encodeURIComponent(tab) + '&theme=light' }, sid);
  await sleep(wait);
}
async function waitFor(fnExpr, timeout = 6000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try { if (await evaluate(fnExpr)) return true; } catch {}
    await sleep(120);
  }
  return false;
}
try {
  await navigate('config', 1400);
  await evaluate("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"welcome\"]').click()");
  const opened = await waitFor("!!document.querySelector('.gallery-field')", 5000);
  await sleep(600);
  const before = await evaluate("(() => ({ tiles: document.querySelectorAll('.gallery-field > .photo-grid .photo-tile').length, save: document.querySelectorAll('#sheet-body [data-action=\"save-config\"]').length }))()");
  check('gallery.ui_sheet_opens', opened && before.tiles >= 1 && before.save >= 1, before);
  const uploaded = await evaluate("(async () => { const field = document.querySelector('.gallery-field'); const input = field && field.querySelector('.gallery-file'); if (!input) return false; const raw = atob('iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAADUlEQVR4nGP4z8CAigA42QX7y0JFGAAAAABJRU5ErkJggg=='); const bytes = Uint8Array.from(raw, (c) => c.charCodeAt(0)); const file = new File([bytes], 'ui-gal.png', { type: 'image/png' }); const dt = new DataTransfer(); dt.items.add(file); input.files = dt.files; input.dispatchEvent(new Event('change', { bubbles: true })); return true; })()");
  const added = await waitFor("document.querySelectorAll('.gallery-field > .photo-grid .photo-tile').length >= 2", 8000);
  const afterUpload = await evaluate("(() => ({ tiles: document.querySelectorAll('.gallery-field > .photo-grid .photo-tile').length, toast: document.querySelector('#toast').textContent, names: Array.from(document.querySelectorAll('.gallery-field .photo-name')).map((x) => x.title) }))()");
  check('gallery.ui_upload_tile', uploaded && added && afterUpload.tiles >= 2, afterUpload);
  await evaluate("document.querySelector('.gallery-field .photo-open').click()");
  await sleep(200);
  const light = await evaluate("(() => { const b = document.querySelector('#photo-lightbox'); const i = document.querySelector('#photo-lightbox-img'); return { open: !b.hidden, src: i.getAttribute('src') || '', cap: document.querySelector('#photo-lightbox-caption').textContent }; })()");
  check('gallery.ui_preview_lightbox', light.open && light.src.includes('/api/plugins/welcome/asset/') && light.cap.length > 0, light);
  await evaluate("document.querySelector('#photo-lightbox-close').click()");
  await sleep(150);
  const closed = await evaluate("document.querySelector('#photo-lightbox').hidden");
  check('gallery.ui_preview_closes', closed === true, closed);
  await evaluate("document.querySelector('.gallery-field > .photo-grid .photo-tile:nth-child(2) .photo-remove').click()");
  await sleep(250);
  const removed = await evaluate("({ tiles: document.querySelectorAll('.gallery-field > .photo-grid .photo-tile').length, toast: document.querySelector('#toast').textContent })");
  check('gallery.ui_remove_tile', removed.tiles === 1 && removed.toast.includes('移除'), removed);
  await evaluate("(() => { const d = document.querySelector('.gallery-library'); if (d) d.open = true; return !!d; })()");
  await sleep(150);
  await evaluate("document.querySelector('.gallery-library .photo-open').click()");
  await sleep(300);
  const repicked = await evaluate("document.querySelectorAll('.gallery-field > .photo-grid .photo-tile').length");
  check('gallery.ui_library_pick', repicked >= 2, repicked);
  await evaluate("document.querySelector('#sheet-body [data-action=\"save-config\"]').click()");
  const saved = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const p = (d.plugins || []).find((x) => x.id === 'welcome'); const imgs = p && p.features[0].config.join && p.features[0].config.join.images; return Array.isArray(imgs) && imgs.length === 2; })()", 7000);
  check('gallery.ui_saved_images', saved, saved);
} catch (err) {
  check('unhandled_exception', false, String((err && err.stack) || err).slice(0, 600));
} finally {
  fs.rmSync(profile, { recursive: true, force: true });
  try { chrome.kill(); } catch {}
  const failed = Object.entries(results).filter(([, v]) => !v.ok);
  const summary = { ok: failed.length === 0, results };
  if (outPath) fs.writeFileSync(outPath, JSON.stringify(summary, null, 2));
  console.log(JSON.stringify({ ok: summary.ok, count: Object.keys(results).length, failed: failed.map(([k]) => k) }));
  process.exit(failed.length ? 1 : 0);
}
