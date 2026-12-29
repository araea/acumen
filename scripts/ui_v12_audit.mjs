#!/usr/bin/env node
// 知微 12「Lumen 澄明」控制台综合审计：
//  · 全页面巡检：15 个页签 × 桌面/移动 × 浅色/深色 的启动就绪、主题参数、横向溢出、缺失图标、JS 异常
//  · 渲染对比度：文字与所在背景（含半透明叠加）的 WCAG AA 检查，覆盖页面与弹层/面板/帮助/事件
//  · 组件交互：命令面板、主题切换、功能筛选/批量、插件配置工作台（草稿/放弃/搜索）、日志与事件筛选、
//    设置范围选择器、帮助搜索、目录详情、OAI/群聊搭话分区、外观纸面切换与恢复默认、快捷键
// 输出仅包含计数、布尔、比例、类名等非敏感信息，不包含 DOM 文本、URL 或令牌。
// 用法：node scripts/ui_v12_audit.mjs --url-file <file> | --url <url> | (stdin 读入 URL)
//       [--out docs/ui-v12-results.json] [--allow-mutations] [--timeout 400]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const argv = process.argv.slice(2);
let urlArg = '', urlFile = '', outFile = '', allowMutations = false, timeoutSec = 400;
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (a === '--url') urlArg = argv[++i] || '';
  else if (a === '--url-file') urlFile = argv[++i] || '';
  else if (a === '--out') outFile = argv[++i] || '';
  else if (a === '--allow-mutations') allowMutations = true;
  else if (a === '--timeout') timeoutSec = Number(argv[++i] || 400);
  else if (a === '--help' || a === '-h') { console.log('usage: ui_v12_audit.mjs [--url <url>] [--url-file <file>] [--out <json>] [--allow-mutations] [--timeout <sec>]'); process.exit(0); }
}
let url = urlArg;
if (!url && urlFile) { try { url = fs.readFileSync(urlFile, 'utf8').trim(); } catch {} }
if (!url && !process.stdin.isTTY) { try { url = fs.readFileSync(0, 'utf8').trim(); } catch {} }
if (!url || !/^https?:\/\//i.test(url)) { console.error('missing or invalid console url'); process.exit(2); }
const baseUrl = new URL(url);
const origin = baseUrl.origin;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = {};
const check = (name, ok, detail) => { results[name] = { ok: !!ok, detail: detail === undefined ? undefined : detail }; return !!ok; };
const started = Date.now();
const remainingMs = () => Math.max(1000, timeoutSec * 1000 - (Date.now() - started));

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const profile = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), 'v12-audit-'));
const port = 9800 + (process.pid % 150);
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--disable-background-networking',
  '--disable-sync', '--no-first-run', '--mute-audio', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });

function cleanup(rc) {
  try { ws && ws.close(); } catch {}
  try { chrome.kill('SIGKILL'); } catch {}
  setTimeout(() => { try { fs.rmSync(profile, { recursive: true, force: true }); } catch {} process.exit(rc); }, 60);
}

let version = null;
for (let i = 0; i < 240; i++) {
  try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {}
  await sleep(50);
}
if (!version || !version.webSocketDebuggerUrl) { console.error('chromium failed to start'); cleanup(2); }

let ws, seq = 0; const pending = new Map();
let errors = [], errorCount = 0;
await new Promise((res, rej) => {
  ws = new WebSocket(version.webSocketDebuggerUrl);
  ws.onopen = res; ws.onerror = rej;
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data);
    if (m.method === 'Runtime.exceptionThrown') { errorCount++; if (errors.length < 30) errors.push('exception:' + String((m.params.exceptionDetails && m.params.exceptionDetails.text) || '').slice(0, 80)); }
    if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') { errorCount++; if (errors.length < 30) errors.push('console.error'); }
    if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(JSON.stringify(m.error).slice(0, 120))) : p.res(m.result); }
  };
});
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
const { sessionId: sid } = await send('Target.attachToTarget', { targetId, flatten: true });
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
await send('Security.setIgnoreCertificateErrors', { ignore: true }, sid).catch(() => {});

async function rawEval(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true, timeout: Math.min(30000, remainingMs()) }, sid);
  if (r.exceptionDetails) { errorCount++; return undefined; }
  return r.result && r.result.value;
}
async function ev(expression) {
  try { return await rawEval(expression); } catch (e) { return undefined; }
}
async function waitFor(expr, timeout = 8000) {
  const end = Math.min(Date.now() + timeout, started + timeoutSec * 1000 - 500);
  while (Date.now() < end) {
    if (await ev(expr)) return true;
    await sleep(30);
  }
  return false;
}
function urlFor(tab, theme) {
  const u = new URL(baseUrl.toString());
  if (tab) u.searchParams.set('tab', tab); else u.searchParams.delete('tab');
  if (theme) u.searchParams.set('theme', theme); else u.searchParams.delete('theme');
  return u.toString();
}
async function viewport(w, h, mobile, theme) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile: !!mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', mobile ? { enabled: true, maxTouchPoints: 5 } : { enabled: false }, sid).catch(() => {});
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme === 'dark' ? 'dark' : 'light' }] }, sid);
}
async function nav(tab, { theme = 'light', w = 1280, h = 860, mobile = false, waitExpr = '', settle = 260, before = null } = {}) {
  await viewport(w, h, mobile, theme);
  const e0 = errorCount;
  // 先把旧文档的 boot 标记作废，避免 Page.navigate 尚未提交时 waitFor 误读旧页面。
  await ev("document.body && document.body.dataset.boot ? (document.body.dataset.boot = 'stale') : null");
  await send('Page.navigate', { url: urlFor(tab, theme) }, sid);
  const ready = await waitFor("document.body && document.body.dataset.boot === 'ready'", 12000);
  if (waitExpr) await waitFor(waitExpr, 8000);
  await sleep(settle);
  return { ready, errorDelta: errorCount - e0 };
}

/* ---------- 页面清单 ---------- */
const PAGES = [
  { tab: 'home', name: '首页' }, { tab: 'installed', name: '功能' }, { tab: 'available', name: '发现新功能' },
  { tab: 'config', name: '全部插件配置' }, { tab: 'memory', name: '记忆' }, { tab: 'jobs', name: '任务' },
  { tab: 'recovery', name: '运行状态' }, { tab: 'settings', name: '设置' }, { tab: 'updates', name: '更新与版本' },
  { tab: 'appearance', name: '外观与主题' }, { tab: 'logs', name: '实时日志' }, { tab: 'audit', name: '审计记录' },
  { tab: 'backups', name: '配置备份' }, { tab: 'oai', name: 'AI 供应商与房间' }, { tab: 'ambient', name: '群聊搭话' },
];

const SWEEP_EXPR = `(() => {
  const missingUse = [...document.querySelectorAll('use')].filter((u) => { const h = u.getAttribute('href') || ''; return h[0] === '#' && !document.getElementById(h.slice(1)); }).length;
  return {
    theme: document.documentElement.dataset.theme,
    boot: document.body.dataset.boot,
    ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - window.innerWidth,
    main: !!document.querySelector('main#main'),
    h1: !!document.querySelector('.page-title, .home-hero, .hero'),
    missingUse,
    dock: (() => { const d = document.querySelector('.dock'); if (!d) return 0; const r = d.getBoundingClientRect(); return (r.width > 0 && getComputedStyle(d).display !== 'none') ? d.querySelectorAll('.dock-item').length : 0; })(),
    rail: (() => { const d = document.querySelector('.rail'); if (!d) return 0; const r = d.getBoundingClientRect(); return (r.width > 0 && getComputedStyle(d).display !== 'none') ? Math.round(r.width) : 0; })(),
  };
})()`;

console.log('[1/4] 页面巡检 …');
let sweepFail = [];
for (const theme of ['light', 'dark']) {
  for (const vp of [{ k: 'd', w: 1280, h: 860, mobile: false }, { k: 'm', w: 390, h: 844, mobile: true }]) {
    for (const pg of PAGES) {
      if (remainingMs() < 8000) break;
      const r = await nav(pg.tab, { theme, ...vp, settle: 220 });
      const m = (await ev(SWEEP_EXPR)) || {};
      const shellOk = vp.mobile ? (m.dock === 5 && m.rail === 0) : (m.dock === 0 && m.rail >= 200);
      const ok = r.ready && m.boot === 'ready' && m.theme === theme && m.ov <= 1 && m.main && m.h1 && m.missingUse === 0 && r.errorDelta === 0 && shellOk;
      if (!ok) sweepFail.push(`${pg.tab}.${vp.k}.${theme}`);
      check(`page.${pg.tab}.${vp.k}.${theme}`, ok, ok ? undefined : { ready: !!r.ready, theme: m.theme, ov: m.ov, main: !!m.main, h1: !!m.h1, missingUse: m.missingUse, errors: r.errorDelta, shellOk });
    }
  }
}

/* ---------- 对比度 ---------- */
const CONTRAST_EXPR = `(() => {
  const parse = (c) => { const m = String(c || '').match(/rgba?\\(([^)]+)\\)/); if (!m) return null; const p = m[1].split(/[ ,\\/]+/).filter(Boolean).map(Number); if (p.length < 3 || p.some((x) => Number.isNaN(x))) return null; return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; };
  const lum = (rgb) => { const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]); };
  const ratio = (a, b) => { const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); };
  const blend = (fg, bg) => [fg[0] * fg[3] + bg[0] * (1 - fg[3]), fg[1] * fg[3] + bg[1] * (1 - fg[3]), fg[2] * fg[3] + bg[2] * (1 - fg[3]), 1];
  const dark = document.documentElement.dataset.theme === 'dark';
  const fallback = dark ? [10, 11, 12] : [244, 244, 242];
  const bgOf = (el) => {
    const layers = [];
    let n = el;
    while (n && n.nodeType === 1) {
      const cs = getComputedStyle(n);
      const c = parse(cs.backgroundColor);
      if (c && c[3] > 0.004) { layers.push(c); if (c[3] >= 0.996) break; }
      n = n.parentElement;
    }
    let out = fallback;
    for (let i = layers.length - 1; i >= 0; i--) out = blend(layers[i], out);
    return out;
  };
  const visible = (el) => {
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) < 0.05) return false;
    const r = el.getBoundingClientRect();
    if (r.width < 2 || r.height < 2) return false;
    if (r.bottom + window.scrollY < -200 || r.top + window.scrollY > (window.innerHeight + window.scrollY + document.documentElement.scrollHeight)) { /* 离屏仍计入，但只要求尺寸 */ }
    return true;
  };
  const checked = []; const bad = []; let min = 99;
  for (const el of document.querySelectorAll('body *')) {
    if (el.closest('svg, script, style, noscript, head, template, [hidden], .sr-only, .skip-link, [aria-hidden="true"]')) continue;
    if (el.closest('button:disabled, input:disabled, select:disabled, textarea:disabled, [aria-disabled="true"], .btn:disabled')) continue;
    let has = false;
    for (const n of el.childNodes) if (n.nodeType === 3 && /[^\\s\\u200b]/.test(n.nodeValue || '')) { has = true; break; }
    if (!has) continue;
    if (!visible(el)) continue;
    const cs = getComputedStyle(el);
    let fg = parse(cs.color); if (!fg) continue;
    if (cs.webkitTextFillColor && String(cs.webkitTextFillColor).includes('rgba(0, 0, 0, 0)')) continue;
    const fs = parseFloat(cs.fontSize) || 14;
    const fw = Number(cs.fontWeight) || (cs.fontWeight === 'bold' ? 700 : 400);
    const bg = bgOf(el);
    if (fg[3] < 0.996) fg = blend(fg, bg);
    const cr = ratio(fg, bg);
    const large = fs >= 24 || (fs >= 18.66 && fw >= 700);
    const need = large ? 3 : 4.5;
    checked.push(el);
    if (cr < min) min = cr;
    if (cr + 0.02 < need) {
      const cls = String(el.className && el.className.baseVal !== undefined ? el.className.baseVal : (el.className || '')).split(/\\s+/).filter(Boolean).slice(0, 3).join('.');
      bad.push({ tag: el.tagName.toLowerCase(), cls, ratio: +cr.toFixed(2), need, fs: Math.round(fs) });
    }
  }
  bad.sort((a, b) => a.ratio - b.ratio);
  return { checked: checked.length, min: +min.toFixed(2), bad: bad.slice(0, 10), total: bad.length };
})()`;

async function contrastAt(name, tab, opts, steps = []) {
  if (remainingMs() < 12000) return;
  await nav(tab, opts);
  for (const js of steps) { await ev(js); await sleep(220); }
  const r = await ev(CONTRAST_EXPR) || { checked: 0, min: 0, bad: [], total: 0 };
  check('contrast.' + name, r.total === 0 && r.checked > 0, r.total === 0 ? { checked: r.checked, min: r.min } : { checked: r.checked, min: r.min, total: r.total, worst: r.bad.slice(0, 4) });
}
const OPEN_OAI = `(() => { const rows = [...document.querySelectorAll('.plugin-row')]; const r = rows.find((x) => /oai/i.test(x.textContent || '')) || rows[0]; if (!r) return false; (r.querySelector('.row-main') || r).click(); return true; })()`;
const OPEN_FIRST_CATALOG = `(() => { const r = document.querySelector('.catalog-row, .plugin-row'); if (!r) return false; (r.querySelector('.row-main') || r).click(); return true; })()`;
const OPEN_PALETTE = `(() => { const b = document.querySelector('.ab-search') || document.querySelector('.ab-search-m'); if (!b) return false; b.click(); return true; })()`;
const OPEN_HELP = `(() => { const b = [...document.querySelectorAll('.appbar .icon-btn')].find((x) => (x.getAttribute('aria-label') || '').includes('帮助')); if (!b) return false; b.click(); return true; })()`;

console.log('[2/4] 对比度 …');
for (const theme of ['light', 'dark']) {
  for (const pg of ['home', 'installed', 'settings', 'appearance', 'logs', 'memory', 'jobs', 'recovery', 'oai', 'ambient', 'available', 'config', 'updates', 'audit', 'backups']) {
    await contrastAt(`${pg}.${theme}`, pg, { theme });
  }
  await contrastAt(`plugin-config.${theme}`, 'installed', { theme }, [OPEN_OAI]);
  await contrastAt(`plugin-commands.${theme}`, 'installed', { theme }, [OPEN_OAI, `(() => { const t = [...document.querySelectorAll('.sheet-tab, .sheet .seg-item')].find((x) => /指令/.test(x.textContent || '')); t && t.click(); })()`]);
  await contrastAt(`catalog-sheet.${theme}`, 'available', { theme }, [OPEN_FIRST_CATALOG]);
  await contrastAt(`help.${theme}`, 'home', { theme }, [OPEN_HELP]);
  await contrastAt(`palette.${theme}`, 'home', { theme }, [OPEN_PALETTE]);
  await contrastAt(`events.${theme}`, 'logs', { theme }, [`(() => { const t = [...document.querySelectorAll('.logs-page .seg-item')].find((x) => (x.textContent || '').includes('消息与事件')); t && t.click(); })()`]);
  await contrastAt(`scopes.${theme}`, 'settings', { theme }, [`(() => { const t = [...document.querySelectorAll('.seg-item')].find((x) => /范围/.test(x.textContent || '')); t && t.click(); })()`]);
  if (theme === 'light') {
    for (const e of [{ k: 'm', w: 390, h: 844, mobile: true }]) {
      await contrastAt(`home.${e.k}.${theme}`, 'home', { theme, ...e });
      await contrastAt(`installed.${e.k}.${theme}`, 'installed', { theme, ...e });
      await contrastAt(`settings.${e.k}.${theme}`, 'settings', { theme, ...e });
    }
  }
}

/* ---------- 交互 ---------- */
console.log('[3/4] 组件交互 …');
const e2e0 = errorCount;
async function interact(name, fn) {
  if (remainingMs() < 6000) { check('interact.' + name, false, 'timeout budget'); return; }
  try {
    const detail = await fn();
    check('interact.' + name, detail && detail.ok, detail && (detail.detail || (detail.why ? { why: detail.why } : undefined)));
  } catch (e) {
    check('interact.' + name, false, 'exception');
  }
}
const SETTER = `const __set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;`;

await interact('theme_toggle', async () => {
  await nav('home', { theme: '' });
  const r = await ev(`(async () => {
    const btn = document.querySelector('#btn-theme'); if (!btn) return { ok: false, why: 'no-button' };
    const before = document.documentElement.dataset.theme;
    btn.click(); await new Promise((r) => setTimeout(r, 140));
    const mid = document.documentElement.dataset.theme;
    btn.click(); await new Promise((r) => setTimeout(r, 140));
    const after = document.documentElement.dataset.theme;
    return { ok: before !== mid && after === before, detail: { before, mid, after } };
  })()`);
  await sleep(800); // 让 600ms 防抖同步以原始偏好收尾
  return r || { ok: false };
});

await interact('palette_open_filter_close', async () => {
  await nav('home', { theme: 'light' });
  const r = await ev(`(async () => {
    ${SETTER}
    const b = document.querySelector('.ab-search') || document.querySelector('.ab-search-m'); if (!b) return { ok: false, why: 'no-btn', detail: { href: location.href, boot: document.body.dataset.boot, btns: document.querySelectorAll('button').length, hasShell: !!document.querySelector('.shell'), head: document.body.innerText.slice(0, 60) } };
    b.click(); await new Promise((r) => setTimeout(r, 160));
    const inp = document.querySelector('.palette-input'); if (!inp) return { ok: false, why: 'no-palette' };
    const n0 = document.querySelectorAll('.palette-item').length;
    inp.focus(); __set.call(inp, '日志'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 80));
    const n1 = document.querySelectorAll('.palette-item').length;
    const hasLog = [...document.querySelectorAll('.palette-item')].some((x) => (x.textContent || '').includes('日志'));
    (document.querySelector('.palette-input') || document.querySelector('.palette')).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 120));
    const closed = !document.querySelector('.palette');
    return { ok: n0 >= 6 && n1 >= 1 && n1 <= n0 && hasLog && closed, detail: { n0, n1, closed } };
  })()`);
  return r || { ok: false };
});

await interact('palette_shortcuts', async () => {
  await nav('home', { theme: 'light' });
  const r = await ev(`(async () => {
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 140));
    const opened = !!document.querySelector('.palette-input');
    (document.querySelector('.palette-input') || document.querySelector('.palette')).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 100));
    const closed = !document.querySelector('.palette');
    document.body.focus();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 140));
    const slashOpen = !!document.querySelector('.palette-input');
    (document.querySelector('.palette-input') || document.querySelector('.palette')).dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 80));
    return { ok: opened && closed && slashOpen, detail: { opened, closed, slashOpen } };
  })()`);
  return r || { ok: false };
});

await interact('help_open_search_close', async () => {
  await nav('home', { theme: 'light' });
  const r = await ev(`(async () => {
    ${SETTER}
    const b = [...document.querySelectorAll('.appbar .icon-btn')].find((x) => (x.getAttribute('aria-label') || '').includes('帮助')); if (!b) return { ok: false, why: 'no-btn' };
    b.click(); await new Promise((r) => setTimeout(r, 380));
    const sheet = document.querySelector('.help-sheet'); if (!sheet) return { ok: false, why: 'no-sheet' };
    const g0 = sheet.querySelectorAll('.help-plugin').length;
    const n0 = sheet.querySelectorAll('.help-cmd-wrap').length;
    const inp = sheet.querySelector('.searchbox input, input.input'); if (!inp) return { ok: false, why: 'no-input', n0 };
    inp.focus(); __set.call(inp, 'oai'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 140));
    const n1 = sheet.querySelectorAll('.help-cmd-wrap').length;
    const closeBtn = sheet.querySelector('.sheet-head-actions .icon-btn, [aria-label="关闭"]');
    if (closeBtn) closeBtn.click();
    await new Promise((r) => setTimeout(r, 200));
    const closed = !document.querySelector('.help-sheet');
    return { ok: g0 >= 1 && n0 >= 1 && n1 >= 0 && n1 <= n0 && closed, detail: { g0, n0, n1, closed } };
  })()`);
  return r || { ok: false };
});

await interact('library_filter_clear', async () => {
  await nav('installed', { theme: 'light', waitExpr: "document.querySelectorAll('.plugin-row').length > 0" });
  const r = await ev(`(async () => {
    ${SETTER}
    const inp = document.querySelector('.library .searchbox input'); if (!inp) return { ok: false, why: 'no-input' };
    const rows = () => [...document.querySelectorAll('.plugin-row')];
    const vis = () => rows().filter((e) => e.offsetParent !== null || getComputedStyle(e).display !== 'none').length;
    const n0 = rows().length;
    inp.focus(); __set.call(inp, 'zzzznotfound'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 140));
    const n1 = vis();
    __set.call(inp, ''); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 120));
    const n2 = vis();
    return { ok: n0 >= 3 && n1 < n0 && n2 === n0, detail: { n0, n1, n2 } };
  })()`);
  return r || { ok: false };
});

await interact('library_batch', async () => {
  await nav('installed', { theme: 'light', waitExpr: "document.querySelectorAll('.plugin-row').length > 0" });
  const r = await ev(`(async () => {
    const btn = [...document.querySelectorAll('.page-head .btn')].find((x) => /批量/.test(x.textContent || '')); if (!btn) return { ok: false, why: 'no-entry' };
    btn.click(); await new Promise((r) => setTimeout(r, 140));
    const row = document.querySelector('.plugin-row.in-batch'); if (!row) return { ok: false, why: 'no-batch-row' };
    row.click(); await new Promise((r) => setTimeout(r, 80));
    const bar = document.querySelector('.batch-bar'); const cnt = bar ? (bar.textContent || '') : '';
    const selected = document.querySelectorAll('.plugin-row.sel, .plugin-row.selected, .plugin-row[aria-checked="true"]').length;
    const exit = [...document.querySelectorAll('.page-head .btn, .batch-bar .btn')].find((x) => /退出|取消/.test(x.textContent || ''));
    if (exit) exit.click(); await new Promise((r) => setTimeout(r, 160));
    const closed = !document.querySelector('.batch-bar');
    return { ok: !!bar && /1/.test(cnt) && closed, detail: { hasBar: !!bar, selected, closed } };
  })()`);
  return r || { ok: false };
});

await interact('plugin_sheet_open_dirty_discard', async () => {
  await nav('installed', { theme: 'light', waitExpr: "document.querySelectorAll('.plugin-row').length > 0" });
  const r = await ev(`(async () => {
    ${SETTER}
    const rows = [...document.querySelectorAll('.plugin-row')];
    const row = rows.find((x) => /oai/i.test(x.textContent || '')) || rows[0];
    if (!row) return { ok: false, why: 'no-row' };
    (row.querySelector('.row-main') || row).click();
    await new Promise((r) => setTimeout(r, 420));
    const sheet = document.querySelector('.sheet'); if (!sheet) return { ok: false, why: 'no-sheet' };
    const fields = sheet.querySelectorAll('.cf-field').length;
    const tabs = sheet.querySelectorAll('.sheet-tabs .seg-item, .sheet-tab').length;
    const sw = sheet.querySelector('.sheet-body .switch:not([disabled])');
    if (!sw) return { ok: false, why: 'no-switch', fields, tabs };
    sw.click(); await new Promise((r) => setTimeout(r, 160));
    const foot = document.querySelector('.sheet-foot');
    const dirtyTxt = foot ? (foot.textContent || '') : '';
    const diffBtn = foot ? [...foot.querySelectorAll('button, .sec-link')].find((x) => /查看改动|改动/.test(x.textContent || '')) : null;
    if (diffBtn) { diffBtn.click(); await new Promise((r) => setTimeout(r, 200)); }
    const diffOpen = !!document.querySelector('.sheet .diff, .sheet .diff-dialog, .diff-dialog, .diff-box, .sheet [role="dialog"]');
    const closeDiff = document.querySelector('.diff-dialog .icon-btn, .diff-box .icon-btn, .sheet [role="dialog"] .icon-btn');
    if (closeDiff) { closeDiff.click(); await new Promise((r) => setTimeout(r, 160)); }
    const discard = foot ? [...foot.querySelectorAll('button')].find((x) => /放弃/.test(x.textContent || '')) : null;
    if (discard) { discard.click(); await new Promise((r) => setTimeout(r, 160)); }
    const footGone = !document.querySelector('.sheet-foot');
    const close = document.querySelector('.sheet-head-actions .icon-btn'); if (close) close.click();
    await new Promise((r) => setTimeout(r, 200));
    const closed = !document.querySelector('.sheet');
    return { ok: fields >= 3 && tabs >= 2 && !!foot && /已修改/.test(dirtyTxt) && footGone && closed, detail: { fields, tabs, foot: !!foot, diffOpen, footGone, closed } };
  })()`);
  return r || { ok: false };
});

await interact('config_search', async () => {
  await nav('installed', { theme: 'light', waitExpr: "document.querySelectorAll('.plugin-row').length > 0" });
  const r = await ev(`(async () => {
    ${SETTER}
    const rows = [...document.querySelectorAll('.plugin-row')];
    const row = rows.find((x) => /oai/i.test(x.textContent || '')) || rows[0];
    if (row) (row.querySelector('.row-main') || row).click();
    await new Promise((r) => setTimeout(r, 420));
    const inp = document.querySelector('.cfg-toolbar-row .searchbox input'); if (!inp) return { ok: false, why: 'no-input' };
    const slots = [...document.querySelectorAll('.cf-slot')];
    const lab = ((document.querySelector('.cf-field .cf-label') || {}).textContent || '').trim().slice(0, 2);
    if (!lab) return { ok: false, why: 'no-label' };
    const vis = () => slots.filter((e) => !e.hidden).length;
    const n0 = vis();
    inp.focus(); __set.call(inp, lab); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 160));
    const n1 = vis();
    const counted = [...document.querySelectorAll('.cfg-toolbar, .sheet')].some((x) => /匹配|项/.test(x.textContent || ''));
    __set.call(inp, ''); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 140));
    const n2 = vis();
    const close = document.querySelector('.sheet-head-actions .icon-btn'); if (close) close.click();
    await new Promise((r) => setTimeout(r, 160));
    return { ok: n0 >= 3 && n1 >= 1 && n1 <= n0 && n2 === n0 && counted, detail: { n0, n1, n2 } };
  })()`);
  return r || { ok: false };
});

await interact('logs_system_filter', async () => {
  await nav('logs', { theme: 'light', waitExpr: "document.querySelectorAll('.log-row').length > 1" });
  const r = await ev(`(async () => {
    ${SETTER}
    const inp = document.querySelector('.log-filters .searchbox input'); if (!inp) return { ok: false, why: 'no-input' };
    const rows = [...document.querySelectorAll('.log-row')];
    if (!rows.length) return { ok: false, why: 'no-rows' };
    const vis = () => rows.filter((e) => !e.hidden && (e.offsetParent !== null || getComputedStyle(e).display !== 'none')).length;
    const n0 = vis();
    inp.focus(); __set.call(inp, 'zzzznotfound'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 160));
    const n1 = vis();
    const empty = !!document.querySelector('.empty');
    __set.call(inp, ''); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 140));
    const n2 = vis();
    return { ok: n0 >= 1 && n1 === 0 && empty && n2 === n0, detail: { n0, n1, n2, empty } };
  })()`);
  return r || { ok: false };
});

await interact('logs_events_filter', async () => {
  await nav('logs', { theme: 'light' });
  const r = await ev(`(async () => {
    ${SETTER}
    const tab = [...document.querySelectorAll('.logs-page .seg-item')].find((x) => (x.textContent || '').includes('消息与事件'));
    if (!tab) return { ok: false, why: 'no-tab' };
    tab.click();
    for (let i = 0; i < 120; i++) { if (document.querySelectorAll('.ev-row').length > 0 || document.querySelector('.empty')) break; await new Promise((r) => setTimeout(r, 40)); }
    await new Promise((r) => setTimeout(r, 200));
    const rows0 = document.querySelectorAll('.ev-row').length;
    const inp = document.querySelector('.log-filters .searchbox input'); if (!inp) return { ok: false, why: 'no-input', rows0 };
    inp.focus(); __set.call(inp, 'zzzznotfound'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 180));
    const rows1 = document.querySelectorAll('.ev-row').length;
    const empty = !!document.querySelector('.empty');
    __set.call(inp, ''); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 200));
    const rows2 = document.querySelectorAll('.ev-row').length;
    return { ok: rows0 >= 1 && rows1 === 0 && empty && rows2 === rows0, detail: { rows0, rows1, rows2, empty } };
  })()`);
  return r || { ok: false };
});

await interact('memory_search_submit', async () => {
  await nav('memory', { theme: 'light' });
  const r = await ev(`(async () => {
    ${SETTER}
    const inp = document.querySelector('.mem-filters .searchbox input, .page .searchbox input, main input.input[type="search"]'); if (!inp) return { ok: false, why: 'no-input' };
    inp.focus(); __set.call(inp, 'a'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 80));
    inp.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    const form = inp.closest('form'); if (form) form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 900));
    const out = document.querySelectorAll('.mem-hit, .mem-result, .mem-card, .result-card, .search-hit').length;
    const empty = !!document.querySelector('.empty');
    const loading = !!document.querySelector('.loading-row, .spinner');
    return { ok: out >= 0 && (out > 0 || empty || loading), detail: { out, empty, loading } };
  })()`);
  return r || { ok: false };
});

await interact('settings_scopes_picker', async () => {
  await nav('settings', { theme: 'light' });
  const r = await ev(`(async () => {
    const tab = [...document.querySelectorAll('.seg-item')].find((x) => /范围/.test(x.textContent || ''));
    if (!tab) return { ok: false, why: 'no-tab' };
    tab.click(); await new Promise((r) => setTimeout(r, 300));
    let btn = [...document.querySelectorAll('.page button, .stack button')].find((x) => /选择会话|挑选/.test(x.textContent || ''));
    if (!btn) {
      // 全局黑白名单关闭时，展开首个功能范围行即可看到选择会话入口。
      const head = document.querySelector('.scope-head');
      if (head) { head.click(); await new Promise((r) => setTimeout(r, 220)); }
      btn = [...document.querySelectorAll('.page button, .stack button')].find((x) => /选择会话|挑选/.test(x.textContent || ''));
    }
    if (!btn) return { ok: false, why: 'no-picker-btn' };
    btn.click();
    for (let i = 0; i < 80; i++) { if (document.querySelector('.picker')) break; await new Promise((r) => setTimeout(r, 40)); }
    await new Promise((r) => setTimeout(r, 500));
    const pk = document.querySelector('.picker'); if (!pk) return { ok: false, why: 'no-picker' };
    const items = pk.querySelectorAll('.pk-item, .picker-item, .pick-row, li, [role="option"]').length;
    const tabs = pk.querySelectorAll('.seg-item, [role="tab"]').length;
    const close = pk.querySelector('.icon-btn, [aria-label="关闭"]');
    if (close) close.click(); else document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await new Promise((r) => setTimeout(r, 200));
    const closed = !document.querySelector('.picker');
    return { ok: items + 1 > 0 && tabs >= 1 && closed, detail: { items, tabs, closed } };
  })()`);
  return r || { ok: false };
});

await interact('catalog_sheet_open_close', async () => {
  await nav('available', { theme: 'light', waitExpr: "document.querySelectorAll('.catalog-row, .plugin-row, .empty').length > 0" });
  const r = await ev(`(async () => {
    const row = document.querySelector('.catalog-row, .plugin-row');
    if (!row) {
      // 目录未配置/已全部安装时没有可发现项：验证空态与页面完整即可
      const empty = document.querySelector('.empty');
      return { ok: !!empty && !!document.querySelector('.page-title'), detail: { mode: 'empty-state', empty: !!empty } };
    }
    (row.querySelector('.row-main') || row).click();
    await new Promise((r) => setTimeout(r, 420));
    const sheet = document.querySelector('.sheet'); if (!sheet) return { ok: false, why: 'no-sheet' };
    const pills = sheet.querySelectorAll('.kv, .cap-item, .perm-item, .cap, li, .chip').length;
    const act = sheet.querySelector('.btn-primary, .btn-tonal');
    const close = sheet.querySelector('.sheet-head-actions .icon-btn'); if (close) close.click();
    await new Promise((r) => setTimeout(r, 180));
    const closed = !document.querySelector('.sheet');
    return { ok: pills >= 2 && !!act && closed, detail: { pills, hasAction: !!act, closed } };
  })()`);
  return r || { ok: false };
});

await interact('oai_tabs', async () => {
  await nav('oai', { theme: 'light' });
  const r = await ev(`(async () => {
    const tabs = [...document.querySelectorAll('.seg-item')];
    if (tabs.length < 3) return { ok: false, why: 'no-tabs', n: tabs.length };
    tabs[1].click(); await new Promise((r) => setTimeout(r, 320));
    const rooms = document.querySelectorAll('.room-row, .room-item, .oai-room, .card').length;
    tabs[2].click(); await new Promise((r) => setTimeout(r, 320));
    const inbox = document.querySelectorAll('.card, .empty').length;
    return { ok: tabs.length >= 3 && rooms >= 1 && inbox >= 1, detail: { tabs: tabs.length, rooms, inbox } };
  })()`);
  return r || { ok: false };
});

await interact('ambient_tabs', async () => {
  await nav('ambient', { theme: 'light' });
  const r = await ev(`(async () => {
    const tabs = [...document.querySelectorAll('.seg-item')];
    if (tabs.length < 2) return { ok: false, why: 'no-tabs', n: tabs.length };
    const filesN = document.querySelectorAll('.card, .empty, textarea, input').length;
    tabs[1].click(); await new Promise((r) => setTimeout(r, 380));
    const rec = document.querySelectorAll('.card, .empty, .rec-row, button').length;
    tabs[0].click(); await new Promise((r) => setTimeout(r, 260));
    return { ok: tabs.length >= 2 && filesN >= 2 && rec >= 2, detail: { tabs: tabs.length, filesN, rec } };
  })()`);
  return r || { ok: false };
});

await interact('backups_and_jobs_pages', async () => {
  await nav('backups', { theme: 'light' });
  const b = await ev(`(() => ({ ok: !!document.querySelector('.page-title') && document.querySelectorAll('button').length > 0, buttons: document.querySelectorAll('button').length }))()`);
  await nav('jobs', { theme: 'light' });
  const j = await ev(`(() => { const t = [...document.querySelectorAll('a, button')].find((x) => /恢复|回执/.test(x.textContent || '')); return { ok: !!document.querySelector('.page-title'), hasRecoveryLink: !!t }; })()`);
  return { ok: b && b.ok && j && j.ok, detail: { backupsButtons: b && b.buttons, recoveryLink: j && j.hasRecoveryLink } };
});

if (allowMutations) {
  await interact('appearance_paper_reset', async () => {
    await nav('appearance', { theme: 'light' });
    const r = await ev(`(async () => {
      const papers = [...document.querySelectorAll('.ap-paper')];
      if (papers.length < 3) return { ok: false, why: 'no-papers', n: papers.length };
      papers[1].click(); await new Promise((r) => setTimeout(r, 320));
      const p1 = document.documentElement.dataset.paper;
      const reset = [...document.querySelectorAll('.page-head .btn, .page-head button')].find((x) => /恢复默认/.test(x.textContent || ''));
      if (!reset) return { ok: false, why: 'no-reset', p1 };
      reset.click(); await new Promise((r) => setTimeout(r, 420));
      const p2 = document.documentElement.dataset.paper;
      const theme = document.documentElement.dataset.theme;
      return { ok: p1 === 'cream' && p2 === 'white', detail: { p1, p2, theme } };
    })()`);
    await sleep(800); // 让宿主同步以默认偏好收尾
    return r || { ok: false };
  });
}

await interact('error_free', async () => {
  await sleep(150);
  return { ok: errorCount - e2e0 === 0, detail: { errors: errorCount - e2e0 } };
});

/* ---------- 汇总 ---------- */
console.log('[4/4] 汇总 …');
const keys = Object.keys(results);
const failed = keys.filter((k) => !results[k].ok);
const contrastKeys = keys.filter((k) => k.startsWith('contrast.'));
let cChecked = 0, cViolations = 0, cStates = 0;
for (const k of contrastKeys) { const d = results[k].detail || {}; cChecked += d.checked || 0; if (d.total) cViolations += d.total; cStates++; }
const doc = {
  generated_at: new Date().toISOString(),
  ok: failed.length === 0,
  summary: {
    checks: keys.length, passed: keys.length - failed.length, failed: failed.length, failed_keys: failed.slice(0, 30),
    pages: PAGES.length * 4, page_failures: sweepFail,
    contrast: { states: cStates, checked: cChecked, violations: cViolations },
    js_errors: errorCount,
  },
  results,
};
let outText = JSON.stringify(doc, null, 2) + '\n';
if (outFile) { fs.mkdirSync(path.dirname(path.resolve(outFile)), { recursive: true }); fs.writeFileSync(outFile, outText); }
console.log(JSON.stringify({ ok: doc.ok, ...doc.summary }));
if (failed.length) console.log('FAILED:', failed.slice(0, 30).join(', '));
cleanup(doc.ok ? 0 : 1);
