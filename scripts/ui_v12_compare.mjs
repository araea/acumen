#!/usr/bin/env node
// 12.0.0 设计方向实测对比：在真实 Chromium 中分别套用 3 套设计方向（纸面/强调色/风格/对比度/字号/行距/版心），
// 采集对比度（WCAG AA 文本）、首屏信息密度（可见行数）、版心宽度、生成令牌体积，并输出关键页面截图。
// 用法：node scripts/ui_v12_compare.mjs --url-file <file> --out docs/design-12.0.0-compare.json --shots docs/screenshots/v1200
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const argv = process.argv.slice(2);
let urlFile = '', urlArg = '', outFile = '', shotsDir = '';
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (a === '--url-file') urlFile = argv[++i] || '';
  else if (a === '--url') urlArg = argv[++i] || '';
  else if (a === '--out') outFile = argv[++i] || '';
  else if (a === '--shots') shotsDir = argv[++i] || '';
}
let url = urlArg || (urlFile ? fs.readFileSync(urlFile, 'utf8').trim() : '');
if (!url) { console.error('usage: ui_v12_compare.mjs --url-file <file> | --url <url> [--out json] [--shots dir]'); process.exit(2); }
const baseUrl = new URL(url);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const profile = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), 'v12-cmp-'));
const port = 9500 + (process.pid % 200);
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--disable-background-networking', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const cleanup = (rc) => { try { ws.close(); } catch {} try { chrome.kill('SIGKILL'); } catch {} setTimeout(() => { try { fs.rmSync(profile, { recursive: true, force: true }); } catch {} process.exit(rc); }, 60); };
let version = null;
for (let i = 0; i < 240; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {} await sleep(50); }
if (!version) { console.error('chromium failed'); cleanup(2); }
let ws, seq = 0; const pending = new Map(); let errors = 0;
await new Promise((res, rej) => {
  ws = new WebSocket(version.webSocketDebuggerUrl); ws.onopen = res; ws.onerror = rej;
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data);
    if (m.method === 'Runtime.exceptionThrown') errors++;
    if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(JSON.stringify(m.error))) : p.res(m.result); }
  };
});
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
const { sessionId: sid } = await send('Target.attachToTarget', { targetId, flatten: true });
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const ev = async (expression) => { try { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true, timeout: 20000 }, sid); return r.exceptionDetails ? undefined : (r.result && r.result.value); } catch { return undefined; } };
async function waitFor(expr, timeout = 10000) { const end = Date.now() + timeout; while (Date.now() < end) { if (await ev(expr)) return true; await sleep(35); } return false; }
async function viewport(w, h, mobile) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', mobile ? { enabled: true, maxTouchPoints: 5 } : { enabled: false }, sid).catch(() => {});
}
function urlFor(tab) { const u = new URL(baseUrl.toString()); u.searchParams.set('tab', tab); u.searchParams.set('theme', 'light'); return u.toString(); }
async function nav(tab, w, h, mobile, waitSel) {
  await viewport(w, h, mobile);
  await send('Page.navigate', { url: urlFor(tab) }, sid);
  await waitFor("document.body && document.body.dataset.boot === 'ready'", 12000);
  if (waitSel) await waitFor('!!document.querySelector(' + JSON.stringify(waitSel) + ')', 7000);
  await sleep(420);
}
async function shot(file) {
  if (!shotsDir) return;
  const r = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.mkdirSync(shotsDir, { recursive: true });
  fs.writeFileSync(path.join(shotsDir, file), Buffer.from(r.data, 'base64'));
}

const CONTRAST = `(() => {
  const parse = (c) => { const m = String(c || '').match(/rgba?\\(([^)]+)\\)/); if (!m) return null; const p = m[1].split(/[ ,\\/]+/).filter(Boolean).map(Number); return p.length >= 3 ? [p[0], p[1], p[2], p.length > 3 ? p[3] : 1] : null; };
  const lum = (rgb) => { const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]); };
  const ratio = (a, b) => { const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); };
  const blend = (fg, bg) => [fg[0] * fg[3] + bg[0] * (1 - fg[3]), fg[1] * fg[3] + bg[1] * (1 - fg[3]), fg[2] * fg[3] + bg[2] * (1 - fg[3]), 1];
  const fallback = [244, 244, 242];
  const bgOf = (el) => { const layers = []; let n = el; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); const c = parse(cs.backgroundColor); if (c && c[3] > 0.004) { layers.push(c); if (c[3] >= 0.996) break; } n = n.parentElement; } let out = fallback; for (let i = layers.length - 1; i >= 0; i--) out = blend(layers[i], out); return out; };
  let bad = 0, checked = 0, min = 99;
  for (const el of document.querySelectorAll('body *')) {
    if (el.closest('svg, script, style, noscript, template, [hidden], .sr-only, .skip-link, [aria-hidden="true"], button:disabled, input:disabled, [aria-disabled="true"]')) continue;
    let has = false; for (const n of el.childNodes) if (n.nodeType === 3 && /[^\\s\\u200b]/.test(n.nodeValue || '')) { has = true; break; }
    if (!has) continue;
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) < 0.05) continue;
    const r = el.getBoundingClientRect(); if (r.width < 2 || r.height < 2) continue;
    let fg = parse(cs.color); if (!fg) continue;
    const fs = parseFloat(cs.fontSize) || 14; const fw = Number(cs.fontWeight) || 400;
    const bg = bgOf(el); if (fg[3] < 0.996) fg = blend(fg, bg);
    const cr = ratio(fg, bg); const need = (fs >= 24 || (fs >= 18.66 && fw >= 700)) ? 3 : 4.5;
    checked++; if (cr < min) min = cr; if (cr + 0.02 < need) bad++;
  }
  return { checked, min: +min.toFixed(2), violations: bad };
})()`;

const SCHEMES = [
  { id: 'A', key: 'lumen', name: '晨光纸面 · Lumen（选用）', tagline: '中性晨白纸面 + 翡翠平衡强调：安静、耐看、信息层次靠排版而非颜色堆叠',
    prefs: { seed: '#10b981', variant: 'tonal', paper: 'white', mode: 'light', contrast: 'system' }, scale: 1, reading: { line: 'standard', width: 'standard' } },
  { id: 'B', key: 'editorial', name: '琥珀宣言 · 暖纸编辑风', tagline: '暖纸 + 琥珀鲜明 + 增强对比 + 舒展行距 / 窄版心：表达力最强、阅读节奏更慢',
    prefs: { seed: '#d97706', variant: 'fidelity', paper: 'cream', mode: 'light', contrast: 'high' }, scale: 1, reading: { line: 'relaxed', width: 'narrow' } },
  { id: 'C', key: 'precision', name: '雾蓝精密 · 瑞士高密度风', tagline: '雾蓝 + 湛蓝克制 + 小字号 + 紧凑行距 / 宽版心：同屏信息最多、观感最冷静',
    prefs: { seed: '#2f6fed', variant: 'neutral', paper: 'fog', mode: 'light', contrast: 'system' }, scale: 0.92, reading: { line: 'compact', width: 'wide' } },
];

const out = { generated_at: new Date().toISOString(), viewport: { desktop: '1280×860', mobile: '390×844' }, schemes: [] };
// 首次进入以取得同源 localStorage 上下文
await nav('home', 1280, 860, false, '.hero');

for (const sc of SCHEMES) {
  const stored = { prefs: sc.prefs, engine: 6, scale: sc.scale, reading: sc.reading, css: '' };
  await ev('localStorage.setItem("acumen.appearance.v1", ' + JSON.stringify(JSON.stringify(stored)) + ')');
  const m = { contrast: {}, density: {}, css: {}, shots: [] };
  // 桌面各页对比度 + 截图
  const pages = [
    { tab: 'home', wait: '.hero', shot: true },
    { tab: 'installed', wait: '.plugin-row', shot: true },
    { tab: 'logs', wait: '.log-row', shot: true },
    { tab: 'settings', wait: '.page-title', shot: false },
    { tab: 'appearance', wait: '.ap-paper', shot: false },
  ];
  for (const pg of pages) {
    await nav(pg.tab, 1280, 860, false, pg.wait);
    const c = await ev(CONTRAST) || { checked: 0, min: 0, violations: -1 };
    m.contrast[pg.tab + '.desktop'] = c;
    if (pg.tab === 'installed') {
      m.density['installed.desktop'] = await ev(`(() => {
        const rows = [...document.querySelectorAll('.plugin-row')];
        const vis = rows.filter((r) => { const b = r.getBoundingClientRect(); return b.top >= 0 && b.top < innerHeight; }).length;
        const main = document.querySelector('.main');
        const cs = main ? getComputedStyle(main) : null;
        return { rowsAboveFold: vis, totalRows: rows.length, contentWidth: Math.round(document.querySelector('.page') ? document.querySelector('.page').getBoundingClientRect().width : 0), cssVars: document.documentElement.style.getPropertyValue('--zw-content-max') || '' };
      })()`);
      // 单行高度（首行）
      m.density['rowHeight.desktop'] = await ev(`(() => { const r = document.querySelector('.plugin-row'); if (!r) return 0; const subs = r.querySelectorAll('.row-sub, .row-title'); let max = 0; for (const s of subs) { const b = s.getBoundingClientRect(); max = Math.max(max, b.bottom); } const rb = r.getBoundingClientRect(); return +(max - rb.top).toFixed(1); })()`);
    }
    if (pg.tab === 'logs') {
      await sleep(350);
      m.density['logs.desktop'] = await ev(`(() => {
        const rows = [...document.querySelectorAll('.log-row')];
        const vis = rows.filter((r) => { const b = r.getBoundingClientRect(); return b.top >= 0 && b.bottom <= innerHeight + 1 && !r.hidden; }).length;
        const hs = rows.slice(0, 8).map((r) => r.getBoundingClientRect().height).sort((a, b) => a - b);
        const med = hs.length ? hs[Math.floor(hs.length / 2)] : 0;
        return { rowsVisible: vis, rowHeight: +med.toFixed(1) };
      })()`);
    }
    m.css[pg.tab] = await ev(`(() => { const st = document.getElementById('zw-theme'); return { builtBytes: st ? st.textContent.length : 0, theme: document.documentElement.dataset.theme, paper: document.documentElement.dataset.paper, style: document.documentElement.dataset.style, contrast: document.documentElement.dataset.contrast || '', fontSize: document.documentElement.style.fontSize || '', contentMax: document.documentElement.style.getPropertyValue('--zw-content-max') || '', readingLine: document.documentElement.dataset.readingLine || '' }; })()`);
    if (pg.shot) { const f = `compare-${sc.id}-${pg.tab}-desktop.png`; await shot(f); m.shots.push(f); }
  }
  // 移动端：首页 + 功能 + 日志
  for (const pg of [{ tab: 'home', wait: '.hero', shot: true }, { tab: 'installed', wait: '.plugin-row', shot: true }, { tab: 'logs', wait: '.log-row', shot: false }]) {
    await nav(pg.tab, 390, 844, true, pg.wait);
    const c = await ev(CONTRAST) || { checked: 0, min: 0, violations: -1 };
    m.contrast[pg.tab + '.mobile'] = c;
    if (pg.tab === 'installed') {
      m.density['installed.mobile'] = await ev(`(() => {
        const rows = [...document.querySelectorAll('.plugin-row')];
        const vis = rows.filter((r) => { const b = r.getBoundingClientRect(); return b.top >= 0 && b.top < innerHeight; }).length;
        return { rowsAboveFold: vis, totalRows: rows.length };
      })()`);
    }
    if (pg.tab === 'logs') {
      await sleep(350);
      m.density['logs.mobile'] = await ev(`(() => { const rows = [...document.querySelectorAll('.log-row')]; const vis = rows.filter((r) => { const b = r.getBoundingClientRect(); return b.top >= 0 && b.bottom <= innerHeight + 1 && !r.hidden; }).length; return { rowsVisible: vis }; })()`);
    }
    if (pg.shot) { const f = `compare-${sc.id}-${pg.tab}-mobile.png`; await shot(f); m.shots.push(f); }
  }
  const states = Object.values(m.contrast);
  m.summary = {
    contrastChecked: states.reduce((a, c) => a + (c.checked || 0), 0),
    contrastViolations: states.reduce((a, c) => a + (c.violations || 0), 0),
    contrastMin: states.length ? Math.min(...states.map((c) => c.min || 99)) : 0,
    builtCssBytes: (m.css.installed && m.css.installed.builtBytes) || 0,
  };
  out.schemes.push({ id: sc.id, key: sc.key, name: sc.name, tagline: sc.tagline, params: { prefs: sc.prefs, scale: sc.scale, reading: sc.reading }, metrics: m });
  console.log(sc.id, sc.name, JSON.stringify(m.summary), JSON.stringify(m.density));
}
out.chosen = 'A';
out.js_errors = errors;
if (outFile) { fs.mkdirSync(path.dirname(path.resolve(outFile)), { recursive: true }); fs.writeFileSync(outFile, JSON.stringify(out, null, 2) + '\n'); }
cleanup(0);
