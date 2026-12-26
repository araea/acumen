#!/usr/bin/env node
// 知微 6.0 只读性能探针：冷启动、静态资源传输/压缩、PWA 外壳缓存二次进入、切页与交互响应。
// 用法：node scripts/ui_perf_v6.mjs <console-url> [out.json]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const out = process.argv[3] || '';
if (!url) { console.error('usage: ui_perf_v6.mjs <console-url> [out.json]'); process.exit(2); }
const port = 9820 + (process.pid % 90);
const profile = '/data/data/com.termux/files/usr/tmp/ac-perf6-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--disable-background-networking', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let version; for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {} await sleep(70); }
const ws = new WebSocket(version.webSocketDebuggerUrl); await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let errors = 0;
ws.onmessage = (e) => { const m = JSON.parse(e.data); if (m.method === 'Runtime.exceptionThrown') errors++; if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(JSON.stringify(m.error))) : p.res(m.result); } };
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
const { sessionId: sid } = await send('Target.attachToTarget', { targetId, flatten: true });
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Network.enable', {}, sid);
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 400)); return r.result.value; };
const waitFor = async (expr, timeout = 8000) => { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(25); } return false; };
const base = url; const sep = base.includes('?') ? '&' : '?';
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] }, sid);
await send('Network.setCacheDisabled', { cacheDisabled: true }, sid);
const t0 = Date.now();
const nav = await send('Page.navigate', { url: base + sep + 'tab=home&theme=light' }, sid);
await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('.home-hero')", 8000);
const coldReadyMs = Date.now() - t0;
await sleep(250);
const cold = await ev(`(() => {
  const n = performance.getEntriesByType('navigation')[0] || {};
  const res = performance.getEntriesByType('resource') || [];
  const sum = (xs, f) => xs.reduce((a, x) => a + (f(x) || 0), 0);
  const paints = performance.getEntriesByType('paint');
  const fcp = paints.find((p) => p.name === 'first-contentful-paint');
  return {
    dcl: Math.round(n.domContentLoadedEventEnd || 0), load: Math.round(n.loadEventEnd || 0),
    fcp: Math.round(fcp ? fcp.startTime : 0), requests: res.length + 1,
    transferKb: Math.round((sum(res, (r) => r.transferSize) + (n.transferSize || 0)) / 1024),
    encodedBodyKb: Math.round((sum(res, (r) => r.encodedBodySize) + (n.encodedBodySize || 0)) / 1024),
    decodedBodyKb: Math.round((sum(res, (r) => r.decodedBodySize) + (n.decodedBodySize || 0)) / 1024),
    jsKb: Math.round(sum(res.filter((r) => /\\.js(\\?|$)/.test(r.name)), (r) => r.transferSize) / 1024),
    cssKb: Math.round(sum(res.filter((r) => /\\.css(\\?|$)/.test(r.name)), (r) => r.transferSize) / 1024),
    resources: res.length, domNodes: document.querySelectorAll('*').length,
  };
})()`);
// tab switch interaction
const tabSwitch = await ev(`(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const t = performance.now();
  document.querySelector('.nav-item[data-tab="installed"]').click();
  for (let i = 0; i < 120; i++) { if (document.querySelector('.installed-page .plugin-card')) break; await new Promise((r) => requestAnimationFrame(r)); }
  await wait(0);
  const ms = performance.now() - t;
  const cards = document.querySelectorAll('.installed-page .plugin-card').length;
  return { ms: +ms.toFixed(1), cards };
})()`);
// palette interaction
const palette = await ev(`(async () => {
  const btn = document.querySelector('#btn-palette');
  if (!btn) return { openMs: null, filterMs: null, items: 0, missing: true };
  const t = performance.now();
  btn.click();
  for (let i = 0; i < 40; i++) { if (document.querySelector('#palette-input') === document.activeElement) break; await new Promise((r) => requestAnimationFrame(r)); }
  const openMs = performance.now() - t;
  const input = document.querySelector('#palette-input');
  const t2 = performance.now();
  for (const q of ['se', 'set', '设置', '外观']) { input.value = q; input.dispatchEvent(new Event('input', { bubbles: true })); }
  const filterMs = (performance.now() - t2) / 4;
  const items = document.querySelectorAll('.palette-item').length;
  document.querySelector('#palette-close').click();
  return { openMs: +openMs.toFixed(1), filterMs: +filterMs.toFixed(2), items };
})()`);
// dock drag frame cost: 60 synthetic pointermove updates with cached layout metrics (no per-frame rect reads)
const dockDrag = await ev(`(async () => {
  const dock = document.querySelector('.nav-dock'); const items = [...dock.querySelectorAll('.nav-item')];
  if (!items.length) return { frameUpdateMs: null, missing: true };
  const r = items[0].getBoundingClientRect(), r4 = items[items.length - 1].getBoundingClientRect();
  const fire = (type, x, y) => { const t = type === 'pointerdown' ? items[0] : window; return t.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 21, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); };
  fire('pointerdown', r.left + r.width / 2, r.top + r.height / 2);
  await new Promise((res) => setTimeout(res, 220));
  const pill = document.querySelector('#dock-indicator');
  const t = performance.now(); let moved = 0;
  for (let i = 1; i <= 60; i++) { const k = i / 60; fire('pointermove', r.left + r.width / 2 + (r4.left - r.left) * k, r.top + r.height / 2); if (pill.style.transform) moved++; }
  const ms = performance.now() - t;
  fire('pointerup', r4.left + r4.width / 2, r4.top + r4.height / 2);
  await new Promise((res) => setTimeout(res, 420));
  return { frameUpdateMs: +(ms / 60).toFixed(3), totalMs: +ms.toFixed(2), movedFrames: moved, tab: document.body.dataset.tab };
})()`);
// warm reload (cache + service worker) — don't touch server data
await ev("window.scrollTo(0, 0)"); await sleep(200);
await send('Network.setCacheDisabled', { cacheDisabled: false }, sid);
// wait for service worker controller if available
await ev(`(async () => { if (!('serviceWorker' in navigator)) return null; try { await Promise.race([navigator.serviceWorker.ready, new Promise((r) => setTimeout(r, 1200))]); for (let i = 0; i < 30; i++) { if (navigator.serviceWorker.controller) break; await new Promise((r) => setTimeout(r, 80)); } } catch {} return true; })()`);
await sleep(300);
const t1 = Date.now();
await send('Page.navigate', { url: base + sep + 'tab=home&theme=light' }, sid);
await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('.home-hero')", 8000);
const warmReadyMs = Date.now() - t1;
await sleep(200);
const warm = await ev(`(() => {
  const n = performance.getEntriesByType('navigation')[0] || {};
  const res = performance.getEntriesByType('resource') || [];
  return { dcl: Math.round(n.domContentLoadedEventEnd || 0), load: Math.round(n.loadEventEnd || 0), requests: res.length + 1,
    transferKb: Math.round((res.reduce((a, r) => a + (r.transferSize || 0), 0) + (n.transferSize || 0)) / 1024),
    swControlled: !!(navigator.serviceWorker && navigator.serviceWorker.controller) };
})()`);
const result = { url: new URL(url).origin, coldReadyMs, cold, tabSwitch, palette, dockDrag, warmReadyMs, warm, errors, generated_at: new Date().toISOString() };
console.log(JSON.stringify(result, null, 2));
if (out) fs.writeFileSync(out, JSON.stringify(result, null, 2) + '\n');
try { await Promise.race([send('Browser.close'), sleep(300)]); } catch {} try { ws.close(); } catch {} chrome.kill(); try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
process.exit(0);
