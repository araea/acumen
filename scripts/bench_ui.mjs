#!/usr/bin/env node
// 控制台性能基准：同一夹具实例上分别对旧版 (11.x) 与新版 (12.x Lumen) 采集相同交互的耗时与资源指标。
// 用法：node scripts/bench_ui.mjs <console-url> <out.json> [runs]
// 结果只包含聚合数值（不包含 DOM 文本与凭据）。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outFile = process.argv[3] || '';
const RUNS = Number(process.argv[4] || 3);
if (!url) { console.error('usage: bench_ui.mjs <console-url> <out.json> [runs]'); process.exit(2); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const origin = new URL(url).origin;
const rawToken = new URL(url).searchParams.get('t') || '';
const base = origin + '/?t=' + encodeURIComponent(rawToken);
const sep = base.includes('?') ? '&' : '?';

async function withBrowser(fn) {
  const port = 9600 + (process.pid % 200) + Math.floor(Math.random() * 60);
  const profile = path.join(process.env.TMPDIR || '/data/data/com.termux/files/usr/tmp', 'bench-' + process.pid + '-' + port);
  fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
  const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--disable-background-networking', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
  let version; for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {} await sleep(60); }
  const ws = new WebSocket(version.webSocketDebuggerUrl); await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
  let seq = 0; const pending = new Map();
  ws.onmessage = (e) => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(JSON.stringify(m.error))) : p.res(m.result); } };
  const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  const { sessionId: sid } = await send('Target.attachToTarget', { targetId, flatten: true });
  await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Network.enable', {}, sid);
  const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('eval: ' + JSON.stringify(r.exceptionDetails).slice(0, 240)); return r.result && r.result.value; };
  const waitFor = async (expr, timeout = 12000) => { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(15); } return false; };
  const vp = async (w, h, mobile) => { await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid); await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid); await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] }, sid); };
  try { return await fn({ send, ev, waitFor, sid, vp }); }
  finally { try { chrome.kill(); } catch {} await sleep(120); try { fs.rmSync(profile, { recursive: true, force: true }); } catch {} }
}

const MED = (arr) => { const a = arr.filter((x) => Number.isFinite(x)).sort((x, y) => x - y); return a.length ? +a[Math.floor(a.length / 2)].toFixed(2) : null; };

async function measureOnce(b, mobile) {
  const { send, ev, waitFor, sid, vp } = b;
  const out = {};
  await vp(mobile ? 390 : 1280, mobile ? 844 : 860, mobile);
  const newUI = () => ev("typeof window.__ACUMEN_UI__ === 'string'");
  // ---------- 冷启动（清缓存） ----------
  await send('Network.setCacheDisabled', { cacheDisabled: true }, sid);
  await send('Network.clearBrowserCache', {}, sid);
  await ev("try{localStorage.removeItem('acumen_token');caches&&caches.keys&&caches.keys().then(k=>k.forEach(x=>caches.delete(x)))}catch(e){}; 'ok'");
  const t0 = Date.now();
  await send('Page.navigate', { url: base + sep + 'tab=home&theme=light' }, sid);
  await waitFor("document.body && document.body.dataset.boot==='ready' && !!document.querySelector('.home-hero, .hero')", 15000);
  out.coldReadyMs = Date.now() - t0;
  const isNew = await newUI();
  await sleep(250);
  out.isNew = isNew;
  out.cold = await ev(`(() => {
    const n = performance.getEntriesByType('navigation')[0] || {};
    const res = performance.getEntriesByType('resource') || [];
    const sum = (xs, f) => xs.reduce((a, x) => a + (f(x) || 0), 0);
    const paints = performance.getEntriesByType('paint');
    const fcp = paints.find((p) => p.name === 'first-contentful-paint');
    return { dcl: Math.round(n.domContentLoadedEventEnd || 0), load: Math.round(n.loadEventEnd || 0), fcp: Math.round(fcp ? fcp.startTime : 0),
      requests: res.length + 1, transferKb: Math.round((sum(res, r => r.transferSize) + (n.transferSize || 0)) / 1024),
      encodedKb: Math.round((sum(res, r => r.encodedBodySize) + (n.encodedBodySize || 0)) / 1024),
      decodedKb: Math.round((sum(res, r => r.decodedBodySize) + (n.decodedBodySize || 0)) / 1024),
      jsKb: Math.round(sum(res.filter(r => /\\.js(\\?|$)/.test(r.name)), r => r.transferSize) / 1024),
      cssKb: Math.round(sum(res.filter(r => /\\.css(\\?|$)/.test(r.name)), r => r.transferSize) / 1024),
      domNodes: document.querySelectorAll('*').length };
  })()`);
  // ---------- 暖启动（缓存开启） ----------
  await send('Network.setCacheDisabled', { cacheDisabled: false }, sid);
  await sleep(400);
  const t1 = Date.now();
  await send('Page.navigate', { url: base + sep + 'tab=home&theme=light' }, sid);
  await waitFor("document.body && document.body.dataset.boot==='ready' && !!document.querySelector('.home-hero, .hero')", 15000);
  out.warmReadyMs = Date.now() - t1;
  await sleep(300);
  // ---------- 切页：首页 → 功能 ----------
  const sw = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const btn = isNew ? [...document.querySelectorAll('.rail .nav-item')].find(x => x.getAttribute('aria-label') === '功能') : document.querySelector('.nav-item[data-tab="installed"]');
    if (!btn) return { ms: -1 };
    const t = performance.now();
    btn.click();
    for (let i = 0; i < 400; i++) { if (document.querySelectorAll(isNew ? '.plugin-row' : '.plugin-card').length >= 3) break; await new Promise(r => requestAnimationFrame(r)); }
    await wait(0);
    return { ms: +(performance.now() - t).toFixed(1), cards: document.querySelectorAll(isNew ? '.plugin-row' : '.plugin-card').length };
  })()`);
  out.tabSwitchMs = sw.ms; out.tabCards = sw.cards;
  // ---------- 功能页搜索过滤：输入 "oai" ----------
  out.installedFilterMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const inp = isNew ? document.querySelector('.library .searchbox input') : document.querySelector('#search');
    if (!inp) return -1;
    inp.focus();
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const t = performance.now();
    for (const ch of ['o', 'oa', 'oai']) { setter.call(inp, ch); inp.dispatchEvent(new Event('input', { bubbles: true })); }
    await Promise.resolve();
    const syncMs = performance.now() - t;
    await new Promise(r => requestAnimationFrame(r));
    await new Promise(r => setTimeout(r, 0));
    const ms = performance.now() - t;
    const vis = isNew ? [...document.querySelectorAll('.library .plugin-row')].filter(e => e.offsetParent !== null).length : [...document.querySelectorAll('.installed-page .plugin-card')].filter(e => e.offsetParent !== null).length;
    setter.call(inp, ''); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise(r => requestAnimationFrame(r));
    return { ms: +ms.toFixed(2), syncMs: +syncMs.toFixed(2), visible: vis };
  })()`);
  await sleep(250);
  // ---------- 批量勾选（连续 30 次点击同一行） ----------
  out.batchToggleMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const headBtn = isNew ? [...document.querySelectorAll('.page-head .btn')].find(x => /批量/.test(x.textContent || '')) : document.querySelector('.batch-entry');
    if (!headBtn) return -1;
    headBtn.click();
    await new Promise(r => requestAnimationFrame(r));
    await new Promise(r => setTimeout(r, 80));
    const row = isNew ? document.querySelector('.plugin-row.in-batch') : document.querySelector('[data-action="batch-toggle"]');
    if (!row) return -2;
    const t = performance.now();
    for (let i = 0; i < 30; i++) row.click();
    await new Promise(r => setTimeout(r, 0));
    const ms = performance.now() - t;
    const exit = isNew ? [...document.querySelectorAll('.page-head .btn, .batch-bar .btn')].find(x => /退出批量|取消/.test(x.textContent || '')) : document.querySelector('.batch-entry');
    if (exit) exit.click();
    await new Promise(r => setTimeout(r, 150));
    return +(ms / 30).toFixed(3);
  })()`);
  await sleep(200);
  // ---------- 打开插件详情（OAI：35 个配置字段） ----------
  out.openSheetMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const rows = [...document.querySelectorAll(isNew ? '.plugin-row' : '.plugin-card')];
    const row = rows.find(x => /OAI/i.test(x.textContent)) || rows[0];
    if (!row) return -1;
    const t = performance.now();
    (row.querySelector(isNew ? '.row-main' : '.card-main, .plugin-card-main') || row).click();
    for (let i = 0; i < 500; i++) { if (document.querySelectorAll(isNew ? '.cf-field' : '.p-field').length >= 5) break; await new Promise(r => requestAnimationFrame(r)); }
    await new Promise(r => setTimeout(r, 0));
    return { ms: +(performance.now() - t).toFixed(1), fields: document.querySelectorAll(isNew ? '.cf-field' : '.p-field').length, nodes: document.querySelectorAll('*').length };
  })()`);
  await sleep(300);
  // ---------- 配置搜索过滤（输入 "模型"） ----------
  out.cfgFilterMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const inp = isNew ? document.querySelector('.cfg-toolbar-row .searchbox input') : document.querySelector('[data-cfg-search]');
    if (!inp) return -1;
    inp.focus();
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const t = performance.now();
    setter.call(inp, '模型'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await Promise.resolve();
    const syncMs = performance.now() - t;
    await new Promise(r => requestAnimationFrame(r));
    await new Promise(r => setTimeout(r, 50));
    await new Promise(r => requestAnimationFrame(r));
    const ms = performance.now() - t;
    const vis = isNew ? [...document.querySelectorAll('.cf-slot')].filter(e => !e.hidden).length : [...document.querySelectorAll('#sheet-body .p-field')].filter(e => !e.hidden && e.offsetParent !== null).length;
    return { ms: +ms.toFixed(1), syncMs: +syncMs.toFixed(2), visible: vis };
  })()`);
  await sleep(200);
  await send('Page.navigate', { url: base + sep + 'tab=home&theme=light' }, sid);
  await waitFor("document.body && document.body.dataset.boot==='ready'", 12000);
  await sleep(350);
  // ---------- 命令面板 ----------
  out.paletteOpenMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const btn = isNew ? document.querySelector('.ab-search') || document.querySelector('.ab-search-m') : document.querySelector('#btn-palette');
    if (!btn) return -1;
    const t = performance.now();
    btn.click();
    for (let i = 0; i < 200; i++) { if (document.querySelectorAll(isNew ? '.palette-item' : '.palette-item').length > 0) break; await new Promise(r => requestAnimationFrame(r)); }
    await new Promise(r => setTimeout(r, 0));
    return +(performance.now() - t).toFixed(1);
  })()`);
  out.paletteFilterMs = await ev(`(async () => {
    const inp = document.querySelector(isNewP() ? '.palette-input' : '#palette-input');
    function isNewP() { return typeof window.__ACUMEN_UI__ === 'string'; }
    if (!inp) return -1;
    inp.focus();
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const t = performance.now();
    setter.call(inp, '日志'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await Promise.resolve();
    const syncMs = performance.now() - t;
    await new Promise(r => requestAnimationFrame(r));
    return { ms: +(performance.now() - t).toFixed(2), syncMs: +syncMs.toFixed(2), items: document.querySelectorAll(isNewP() ? '.palette-item' : '.palette-item').length };
  })()`);
  await ev("document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})); document.querySelector('.palette-scrim') && document.querySelector('.palette-scrim').click(); 'ok'");
  await sleep(200);
  // ---------- 主题切换 ----------
  out.themeToggleMs = await ev(`(async () => {
    const btn = document.querySelector('#btn-theme');
    if (!btn) return -1;
    const before = document.documentElement.dataset.theme;
    const t = performance.now();
    btn.click();
    let changedAt = 0;
    for (let i = 0; i < 600; i++) { if (document.documentElement.dataset.theme !== before) { changedAt = performance.now() - t; break; } await new Promise(r => setTimeout(r, 0)); }
    await new Promise(r => requestAnimationFrame(r));
    const ms = changedAt || (performance.now() - t);
    btn.click();
    for (let i = 0; i < 120; i++) { if (document.documentElement.dataset.theme === before) break; await new Promise(r => requestAnimationFrame(r)); }
    return +ms.toFixed(1);
  })()`);
  await sleep(250);
  // ---------- 日志页（2000 行系统日志）+ 筛选 ----------
  await send('Page.navigate', { url: base + sep + 'tab=logs&theme=light' }, sid);
  await waitFor("document.body && document.body.dataset.boot==='ready'", 12000);
  const logReady = Date.now();
  await waitFor("document.querySelectorAll('.log-row, .log-line').length > 50", 12000);
  out.logsReadyMs = Date.now() - logReady;
  await sleep(400);
  out.logsDom = await ev("({ rows: document.querySelectorAll('.log-row, .log-line').length, nodes: document.querySelectorAll('*').length })");
  out.logFilterMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const inp = isNew ? document.querySelector('.log-filters .searchbox input') : document.querySelector('#log-query');
    if (!inp) return -1;
    inp.focus();
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const t = performance.now();
    setter.call(inp, 'timeout'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await Promise.resolve();
    const syncMs = performance.now() - t;
    await new Promise(r => requestAnimationFrame(r));
    await new Promise(r => setTimeout(r, 0));
    await new Promise(r => requestAnimationFrame(r));
    const ms = performance.now() - t;
    const vis = [...document.querySelectorAll(isNew ? '.log-row' : '.log-line')].filter(e => e.offsetParent !== null && !e.hidden).length;
    return { ms: +ms.toFixed(1), syncMs: +syncMs.toFixed(2), visible: vis };
  })()`);
  // ---------- 消息与事件（事件流 ~900+ 条）+ 关键词筛选 ----------
  out.eventsReadyMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const tab = isNew ? [...document.querySelectorAll('.logs-page .seg-item')].find(x => x.textContent.includes('消息与事件')) : document.querySelector('[data-action="logs-mode"][data-mode="events"]');
    if (!tab) return -1;
    const t = performance.now();
    tab.click();
    for (let i = 0; i < 600; i++) { if (document.querySelectorAll(isNew ? '.ev-row' : '.event-row').length > 20) break; await new Promise(r => requestAnimationFrame(r)); }
    await new Promise(r => setTimeout(r, 0));
    return +(performance.now() - t).toFixed(1);
  })()`);
  await sleep(500);
  out.eventsDom = await ev("({ rows: document.querySelectorAll('.ev-row, .event-row').length, nodes: document.querySelectorAll('*').length })");
  out.eventFilterMs = await ev(`(async () => {
    const isNew = typeof window.__ACUMEN_UI__ === 'string';
    const inp = isNew ? document.querySelector('.log-filters .searchbox input') : document.querySelector('#event-query');
    if (!inp) return -1;
    inp.focus();
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const t = performance.now();
    setter.call(inp, 'alpha'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await Promise.resolve();
    const syncMs = performance.now() - t;
    await new Promise(r => requestAnimationFrame(r));
    await new Promise(r => setTimeout(r, 0));
    await new Promise(r => requestAnimationFrame(r));
    const ms = performance.now() - t;
    const vis = [...document.querySelectorAll(isNew ? '.ev-row' : '.event-row')].filter(e => e.offsetParent !== null && !e.hidden).length;
    return { ms: +ms.toFixed(1), syncMs: +syncMs.toFixed(2), visible: vis };
  })()`);
  return out;
}

const results = { url: origin, generated_at: new Date().toISOString(), runs: {} };
for (const [key, mobile] of [['mobile', true], ['desktop', false]]) {
  const samples = [];
  for (let i = 0; i < RUNS; i++) {
    const r = await withBrowser((b) => measureOnce(b, mobile));
    samples.push(r);
  }
  const isNew = samples[0].isNew;
  const agg = { isNew, coldReadyMs: MED(samples.map((s) => s.coldReadyMs)), warmReadyMs: MED(samples.map((s) => s.warmReadyMs)), tabSwitchMs: MED(samples.map((s) => s.tabSwitchMs)), themeToggleMs: MED(samples.map((s) => s.themeToggleMs)), logsReadyMs: MED(samples.map((s) => s.logsReadyMs)), paletteOpenMs: MED(samples.map((s) => s.paletteOpenMs)) };
  const med = (path) => MED(samples.map((s) => path.split('.').reduce((o, k) => (o == null ? o : o[k]), s)));
  agg.cold = samples[0].cold;
  agg.installedFilterMs = med('installedFilterMs.ms'); agg.installedFilterSyncMs = med('installedFilterMs.syncMs'); agg.installedFilterVisible = samples[0].installedFilterMs && samples[0].installedFilterMs.visible;
  agg.batchToggleMs = med('batchToggleMs');
  agg.openSheetMs = med('openSheetMs.ms'); agg.sheetFields = samples[0].openSheetMs && samples[0].openSheetMs.fields; agg.sheetNodes = samples[0].openSheetMs && samples[0].openSheetMs.nodes;
  agg.cfgFilterMs = med('cfgFilterMs.ms'); agg.cfgFilterSyncMs = med('cfgFilterMs.syncMs'); agg.cfgFilterVisible = samples[0].cfgFilterMs && samples[0].cfgFilterMs.visible;
  agg.paletteFilterMs = med('paletteFilterMs.ms'); agg.paletteFilterSyncMs = med('paletteFilterMs.syncMs'); agg.paletteItems = samples[0].paletteFilterMs && samples[0].paletteFilterMs.items;
  agg.logsDom = samples[0].logsDom;
  agg.logFilterMs = med('logFilterMs.ms'); agg.logFilterSyncMs = med('logFilterMs.syncMs'); agg.eventsReadyMs = med('eventsReadyMs'); agg.eventFilterMs = med('eventFilterMs.ms'); agg.eventFilterSyncMs = med('eventFilterMs.syncMs'); agg.eventFilterVisible = samples[0].eventFilterMs && samples[0].eventFilterMs.visible; agg.eventsDom = samples[0].eventsDom; agg.logFilterVisible = samples[0].logFilterMs && samples[0].logFilterMs.visible;
  agg.samples = samples;
  results.runs[key] = agg;
}
if (outFile) { fs.mkdirSync(path.dirname(outFile), { recursive: true }); fs.writeFileSync(outFile, JSON.stringify(results, null, 2) + '\n'); }
console.log(JSON.stringify(Object.fromEntries(Object.entries(results.runs).map(([k, v]) => [k, { isNew: v.isNew, coldReadyMs: v.coldReadyMs, warmReadyMs: v.warmReadyMs, tabSwitchMs: v.tabSwitchMs, themeToggleMs: v.themeToggleMs, logsReadyMs: v.logsReadyMs, paletteOpenMs: v.paletteOpenMs, batchToggleMs: v.batchToggleMs, openSheetMs: v.openSheetMs, cfgFilterMs: v.cfgFilterMs, paletteFilterMs: v.paletteFilterMs, logFilterMs: v.logFilterMs, installedFilterMs: v.installedFilterMs, cold: v.cold }])), null, 1));
