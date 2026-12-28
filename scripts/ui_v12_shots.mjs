#!/usr/bin/env node
// 12.0.0 Lumen 控制台样张：在真实 Chromium 中截取关键页面与弹层（桌面/移动 × 明/暗）。
// 用法：node scripts/ui_v12_shots.mjs --url-file <file> [--out docs/screenshots/v1200]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const argv = process.argv.slice(2);
let urlFile = '', urlArg = '', shotsDir = 'docs/screenshots/v1200';
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (a === '--url-file') urlFile = argv[++i] || '';
  else if (a === '--url') urlArg = argv[++i] || '';
  else if (a === '--out') shotsDir = argv[++i] || shotsDir;
}
const url = urlArg || (urlFile ? fs.readFileSync(urlFile, 'utf8').trim() : '');
if (!url) { console.error('usage: ui_v12_shots.mjs --url-file <file> | --url <url> [--out dir]'); process.exit(2); }
const baseUrl = new URL(url);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const profile = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), 'v12-shots-'));
const port = 9700 + (process.pid % 120);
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
function urlFor(tab, theme) { const u = new URL(baseUrl.toString()); if (tab && tab !== 'home') u.searchParams.set('tab', tab); else u.searchParams.delete('tab'); u.searchParams.set('theme', theme); return u.toString(); }

const clickOAI = `(() => { const rows = [...document.querySelectorAll('.plugin-row')]; const r = rows.find((x) => /oai/i.test(x.textContent || '')) || rows[0]; if (!r) return false; (r.querySelector('.row-main') || r).click(); return true; })()`;
const clickCmdTab = `(() => { const t = [...document.querySelectorAll('.sheet-tabs .seg-item, .sheet .seg-item')].find((x) => /指令/.test(x.textContent || '')); if (!t) return false; t.click(); return true; })()`;
const clickEvents = `(() => { const t = [...document.querySelectorAll('.logs-page .seg-item')].find((x) => (x.textContent || '').includes('消息与事件')); if (!t) return false; t.click(); return true; })()`;
const clickScopeTab = `(() => { const t = [...document.querySelectorAll('.seg-item')].find((x) => /范围/.test(x.textContent || '')); if (!t) return false; t.click(); return true; })()`;
const clickFirstCatalog = `(() => { const r = document.querySelector('.catalog-row, .plugin-row'); if (!r) return false; (r.querySelector('.row-main') || r).click(); return true; })()`;
const openPalette = `(() => { const b = document.querySelector('.ab-search') || document.querySelector('.ab-search-m'); if (!b) return false; b.click(); return true; })()`;
const openHelp = `(() => { const b = [...document.querySelectorAll('.appbar .icon-btn')].find((x) => (x.getAttribute('aria-label') || '').includes('帮助')); if (!b) return false; b.click(); return true; })()`;

const SPECS = [
  { name: 'home-desktop-light', tab: 'home', wait: '.hero' },
  { name: 'home-desktop-dark', tab: 'home', theme: 'dark', wait: '.hero' },
  { name: 'home-mobile-light', tab: 'home', w: 390, h: 844, mobile: true, wait: '.hero' },
  { name: 'home-mobile-dark', tab: 'home', theme: 'dark', w: 390, h: 844, mobile: true, wait: '.hero' },
  { name: 'installed-desktop-light', tab: 'installed', wait: '.plugin-row' },
  { name: 'installed-desktop-dark', tab: 'installed', theme: 'dark', wait: '.plugin-row' },
  { name: 'installed-mobile-light', tab: 'installed', w: 390, h: 844, mobile: true, wait: '.plugin-row' },
  { name: 'plugin-config-desktop-light', tab: 'installed', wait: '.plugin-row', steps: [clickOAI], waitAfter: '.sheet .cf-field' },
  { name: 'plugin-config-mobile-dark', tab: 'installed', theme: 'dark', w: 390, h: 844, mobile: true, wait: '.plugin-row', steps: [clickOAI], waitAfter: '.sheet .cf-field' },
  { name: 'plugin-commands-desktop-light', tab: 'installed', wait: '.plugin-row', steps: [clickOAI, clickCmdTab], waitAfter: '.sheet .cmd, .sheet .cmd-row, .sheet .help-cmd, .sheet .cmd-item' },
  { name: 'appearance-desktop-light', tab: 'appearance', wait: '.ap-paper' },
  { name: 'appearance-desktop-dark', tab: 'appearance', theme: 'dark', wait: '.ap-paper' },
  { name: 'appearance-mobile-light', tab: 'appearance', w: 390, h: 844, mobile: true, wait: '.ap-paper' },
  { name: 'logs-system-desktop-light', tab: 'logs', wait: '.log-row' },
  { name: 'logs-system-desktop-dark', tab: 'logs', theme: 'dark', wait: '.log-row' },
  { name: 'logs-events-desktop-light', tab: 'logs', wait: '.log-row', steps: [clickEvents], waitAfter: '.ev-row' },
  { name: 'logs-events-mobile-dark', tab: 'logs', theme: 'dark', w: 390, h: 844, mobile: true, wait: '.log-row', steps: [clickEvents], waitAfter: '.ev-row' },
  { name: 'memory-desktop-light', tab: 'memory', wait: '.memory' },
  { name: 'memory-mobile-light', tab: 'memory', w: 390, h: 844, mobile: true, wait: '.memory' },
  { name: 'settings-desktop-light', tab: 'settings', wait: '.page-title' },
  { name: 'settings-scopes-desktop-light', tab: 'settings', wait: '.page-title', steps: [clickScopeTab], settle: 500 },
  { name: 'palette-desktop-light', tab: 'home', wait: '.hero', steps: [openPalette], waitAfter: '.palette-item' },
  { name: 'palette-mobile-dark', tab: 'home', theme: 'dark', w: 390, h: 844, mobile: true, wait: '.hero', steps: [openPalette], waitAfter: '.palette-item' },
  { name: 'help-desktop-light', tab: 'home', wait: '.hero', steps: [openHelp], waitAfter: '.help-sheet .help-plugin' },
  { name: 'help-mobile-light', tab: 'home', w: 390, h: 844, mobile: true, wait: '.hero', steps: [openHelp], waitAfter: '.help-sheet .help-plugin' },
  { name: 'available-desktop-light', tab: 'available', wait: '.page-title' },
  { name: 'oai-desktop-light', tab: 'oai', wait: '.page-title' },
  { name: 'ambient-desktop-light', tab: 'ambient', wait: '.page-title' },
  { name: 'jobs-desktop-light', tab: 'jobs', wait: '.page-title' },
  { name: 'recovery-desktop-light', tab: 'recovery', wait: '.page-title' },
  { name: 'updates-desktop-light', tab: 'updates', wait: '.page-title' },
  { name: 'audit-desktop-dark', tab: 'audit', theme: 'dark', wait: '.page-title' },
];

fs.mkdirSync(shotsDir, { recursive: true });
let n = 0;
for (const sp of SPECS) {
  const w = sp.w || 1280, h = sp.h || 860, mobile = !!sp.mobile, theme = sp.theme || 'light';
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', mobile ? { enabled: true, maxTouchPoints: 5 } : { enabled: false }, sid).catch(() => {});
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme }] }, sid);
  await send('Page.navigate', { url: urlFor(sp.tab, theme) }, sid);
  await waitFor("document.body && document.body.dataset.boot === 'ready'", 12000);
  if (sp.wait) await waitFor('!!document.querySelector(' + JSON.stringify(sp.wait) + ')', 8000);
  await sleep(sp.settle || 360);
  for (const st of sp.steps || []) { const ok = await ev(st); if (!ok) console.log('step failed', sp.name); await sleep(420); }
  if (sp.waitAfter) await waitFor('!!document.querySelector(' + JSON.stringify(sp.waitAfter) + ')', 6000);
  await sleep(300);
  const r = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.writeFileSync(path.join(shotsDir, sp.name + '.png'), Buffer.from(r.data, 'base64'));
  n++;
}
console.log(JSON.stringify({ shots: n, errors, dir: shotsDir }));
cleanup(0);
