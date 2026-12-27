#!/usr/bin/env node
// 知微 10.0 体验验收（真实 Chromium）：
// 1) 首页「连接设置」及账号条目点击后直接进入「设置 → 账号」分区（不再停在默认日常页）
// 2) 本机模块账号在账号页展示「自动跟随」说明与模块状态，地址/令牌留空自动联动
// 3) 从其它设置分区通过首页链接再次进入仍自动切到账号；零 JS/控制台错误
// 用法：node scripts/ui_v10_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_v10_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9740 + (process.pid % 80);
const profile = '/data/data/com.termux/files/usr/tmp/ac100-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() { for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {} await sleep(80); } throw new Error('chromium did not start'); }
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0, consoleErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_EXCEPTION', JSON.stringify(msg.params.exceptionDetails).slice(0, 300)); }
  if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') consoleErrors++;
  if (msg.id && pending.has(msg.id)) { const p = pending.get(msg.id); pending.delete(msg.id); msg.error ? p.rej(new Error(JSON.stringify(msg.error))) : p.res(msg.result); }
};
function send(method, params = {}, sessionId) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 500)); return r.result.value; };
async function waitFor(expression, timeout = 12000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(70); } return false; }
const sep = url.includes('?') ? '&' : '?';
async function viewport(w, h, mobile = w < 760, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid);
}
async function go(query, w = 390, h = 844, waitMs = 1200) {
  await viewport(w, h, w < 760);
  await send('Page.navigate', { url: url + sep + query }, sid);
  await sleep(waitMs);
  await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('#content .page')");
  await sleep(120);
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
const results = {}; const metrics = {};
function check(name, ok, detail = '') { results[name] = { ok: !!ok, detail: typeof detail === 'string' ? detail.slice(0, 1200) : JSON.stringify(detail).slice(0, 1200) }; if (!ok) console.error('FAIL', name, detail); }

try {
  // 1) 首页「连接设置」→ 设置 → 账号（自动选中）
  await go('tab=home&theme=light', 390, 844, 1600);
  const homeInfo = await ev(`(() => {
    const link = [...document.querySelectorAll('.home-section-head [data-action="jump"]')].find(x => x.textContent.includes('连接设置'));
    return link ? { to: link.dataset.to, part: link.dataset.part, text: link.textContent.trim() } : null;
  })()`);
  check('home_connection_link_has_connections_part', homeInfo && homeInfo.to === 'settings' && homeInfo.part === 'connections', homeInfo);
  const clickInfo = await ev(`(async () => {
    const link = [...document.querySelectorAll('.home-section-head [data-action="jump"]')].find(x => x.textContent.includes('连接设置'));
    if (!link) return null;
    const t0 = performance.now();
    link.click();
    const end = performance.now() + 5000;
    while (performance.now() < end) {
      const selected = document.querySelector('[data-stab="connections"][aria-selected="true"]');
      if (document.querySelector('.settings-page') && selected && document.querySelector('#settings-body')?.textContent.includes('Satori 账号')) break;
      await new Promise(r => setTimeout(r, 30));
    }
    const t1 = performance.now();
    return {
      ms: +(t1 - t0).toFixed(1),
      tab: window.__store ? window.__store.tab : '',
      selected: document.querySelector('[data-stab="connections"]')?.getAttribute('aria-selected'),
      hasAccounts: !!document.querySelector('#settings-body .account-grid, #settings-body #account-status'),
      activeTab: document.querySelector('.settings-tab[aria-selected="true"]')?.dataset.stab || '',
      bodyText: document.querySelector('#settings-body')?.innerText.slice(0, 80) || '',
    };
  })()`);
  check('home_connection_link_auto_selects_accounts', clickInfo && clickInfo.selected === 'true' && clickInfo.activeTab === 'connections' && clickInfo.hasAccounts, clickInfo);
  metrics.homeClickToAccountsMs = clickInfo ? clickInfo.ms : null;
  await shot('01-settings-accounts-from-home');

  // 2) 模块自动跟随说明（留空地址/令牌即可联动）
  const moduleUi = await ev(`(() => {
    const follows = [...document.querySelectorAll('.bot-row[data-module-follow="1"]')];
    const notes = [...document.querySelectorAll('.bot-module-note')].map(x => x.innerText.trim());
    const labels = [...document.querySelectorAll('.bot-row .form-row label')].map(x => x.innerText.replace(/\\s+/g,' ').trim());
    const urlPlaceholders = [...document.querySelectorAll('.bot-row input[type=url]')].map(x => x.placeholder);
    const tokenPlaceholders = [...document.querySelectorAll('.bot-row input[type=password]')].map(x => x.placeholder);
    return { rowCount: document.querySelectorAll('.bot-row').length, follows: follows.length, notes, labels, urlPlaceholders, tokenPlaceholders, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('module_follow_accounts_visible', moduleUi.rowCount >= 2 && moduleUi.follows >= 1 && moduleUi.notes.some(n => /自动跟随/.test(n)), moduleUi);
  check('module_follow_copy_in_fields', moduleUi.labels.some(x => /留空自动跟随模块/.test(x)) && moduleUi.urlPlaceholders.some(x => /留空自动跟随/.test(x)) && moduleUi.tokenPlaceholders.some(x => /自动跟随|模块令牌|已保存/.test(x)), moduleUi);
  check('accounts_mobile_no_overflow', moduleUi.overflow <= 1, moduleUi.overflow);
  await shot('02-module-follow-accounts');

  // 3) 从其他设置分区经首页链接再次进入仍自动切到账号
  await ev("document.querySelector('[data-stab=\"general\"]').click()"); await sleep(400);
  const before = await ev("document.querySelector('.settings-tab[aria-selected=\"true\"]')?.dataset.stab");
  check('switch_to_general_works', before === 'general', before);
  await go('tab=home&theme=light', 390, 844, 1200);
  const second = await ev(`(async () => {
    const link = [...document.querySelectorAll('.home-section-head [data-action="jump"]')].find(x => x.textContent.includes('连接设置'));
    if (!link) return null;
    link.click();
    const end = performance.now() + 5000;
    while (performance.now() < end) {
      if (document.querySelector('[data-stab="connections"][aria-selected="true"]') && document.querySelector('#settings-body')?.textContent.includes('Satori 账号')) break;
      await new Promise(r => setTimeout(r, 30));
    }
    return { selected: document.querySelector('[data-stab="connections"]')?.getAttribute('aria-selected'), active: document.querySelector('.settings-tab[aria-selected="true"]')?.dataset.stab };
  })()`);
  check('second_navigation_from_home_selects_accounts', second && second.selected === 'true' && second.active === 'connections', second);

  // 4) 桌面端同样生效，且无双栏溢出
  await go('tab=home&theme=light', 1280, 900, 1200);
  const desk = await ev(`(async () => {
    const link = [...document.querySelectorAll('.home-section-head [data-action="jump"]')].find(x => x.textContent.includes('连接设置'));
    if (!link) return null;
    link.click();
    const end = performance.now() + 5000;
    while (performance.now() < end) {
      if (document.querySelector('[data-stab="connections"][aria-selected="true"]') && document.querySelector('.account-grid')) break;
      await new Promise(r => setTimeout(r, 30));
    }
    return {
      selected: document.querySelector('[data-stab="connections"]')?.getAttribute('aria-selected'),
      cols: document.querySelector('.account-grid') ? getComputedStyle(document.querySelector('.account-grid')).gridTemplateColumns.split(' ').length : 0,
      overflow: document.documentElement.scrollWidth - innerWidth,
    };
  })()`);
  check('desktop_home_link_selects_accounts', desk && desk.selected === 'true' && desk.overflow <= 1, desk);
  await shot('03-desktop-accounts');

  check('zero_js_errors', jsErrors === 0 && consoleErrors === 0, { jsErrors, consoleErrors });
  results.metrics = metrics;
} catch (e) {
  check('script.completed', false, e && e.message || String(e));
}
if (outJson) fs.writeFileSync(outJson, JSON.stringify(results, null, 2) + '\n');
const passed = Object.values(results).filter(v => v && typeof v === 'object' && v.ok === true).length;
const failed = Object.values(results).filter(v => v && typeof v === 'object' && v.ok === false).length;
console.log(JSON.stringify({ ok: failed === 0, passed, failed }));
try { await send('Browser.close'); } catch {}
try { ws.close(); } catch {}
await sleep(100); try { chrome.kill(); } catch {}
try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
process.exit(failed ? 1 : 0);
