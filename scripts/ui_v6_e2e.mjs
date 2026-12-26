#!/usr/bin/env node
// 知微 6.0 体验验收（真实 Chromium，触摸事件走 CDP Input 管道）：
// 抽屉跟手开合（不闪动、真关闭、取消/回弹/速度阈值）、命令面板搜索与执行、
// 墨韵排版、无障碍触控、服务端 PWA 外壳缓存与零 JS 异常。
// 用法：node scripts/ui_v6_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_v6_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const origin = new URL(url).origin;
const token = new URL(url).searchParams.get('t') || '';
const base = origin + '/?t=' + encodeURIComponent(token);
const sep = base.includes('?') ? '&' : '?';
const port = 9780 + (process.pid % 90);
const profile = '/data/data/com.termux/files/usr/tmp/ac-v6-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() {
  for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {} await sleep(80); }
  throw new Error('chromium devtools did not start');
}
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_ERR', JSON.stringify(msg.params.exceptionDetails).slice(0, 240)); }
  if (msg.id && pending.has(msg.id)) { const p = pending.get(msg.id); pending.delete(msg.id); msg.error ? p.rej(new Error(JSON.stringify(msg.error))) : p.res(msg.result); }
};
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Network.enable', {}, sid);
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 900) + ' :: ' + expression.slice(0, 500)); return r.result.value; };
async function waitFor(expr, timeout = 8000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(60); } return false; }
async function viewport(w, h, mobile = true, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: mobile ? 2 : 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }, { name: 'prefers-reduced-motion', value: 'no-preference' }] }, sid);
}
async function go(tab, theme = 'light', w = 390, h = 844, wait = 1600) {
  await viewport(w, h, w < 700, theme === 'dark');
  await send('Page.navigate', { url: base + sep + 'tab=' + tab + '&theme=' + theme }, sid);
  await sleep(wait); await waitFor("document.body.dataset.boot==='ready'", 8000);
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
async function touchSwipe({ x1, y1, x2, y2, steps = 10, delay = 16, hold = 0, sampleAt = 5 }) {
  await send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: x1, y: y1, id: 1, radiusX: 2, radiusY: 2, force: 1 }] }, sid);
  await sleep(24);
  let mid = null;
  for (let i = 1; i <= steps; i++) {
    const k = i / steps;
    await send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: x1 + (x2 - x1) * k, y: y1 + (y2 - y1) * k, id: 1, radiusX: 2, radiusY: 2, force: 1 }] }, sid);
    await sleep(delay);
    if (i === sampleAt) mid = await ev(`(() => { const d = document.querySelector('#nav-drawer'), s = document.querySelector('#drawer-scrim'); const cs = getComputedStyle(d); return { open: !d.hidden, cls: d.className, transform: cs.transform, inline: d.style.transform, animation: cs.animationName, scrim: +getComputedStyle(s).opacity, opacity: +cs.opacity }; })()`);
  }
  if (hold) await sleep(hold);
  await send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }, sid);
  return mid;
}
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 360) : '')); }

try {
  /* ---------- 1. 首页：墨韵排版、首屏密度、衬线页题 ---------- */
  await go('home', 'light', 390, 844, 1900);
  await waitFor("!!document.querySelector('.home-hero')", 8000);
  const home = await ev(`(() => {
    const hero = document.querySelector('.home-hero'), hr = hero.getBoundingClientRect();
    const title = document.querySelector('.hero-title'), cs = getComputedStyle(title);
    const quick = [...document.querySelectorAll('.quick-tile')];
    const rows = [...document.querySelectorAll('.home-page .home-list .task-row')];
    const visible = rows.filter((r) => r.getBoundingClientRect().bottom <= innerHeight - 78).length;
    const over = document.documentElement.scrollWidth - innerWidth;
    const small = [...document.querySelectorAll('#topbar button, .nav-dock button, .quick-tile, .home-list .task-row')].filter((e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && r.height < 43.5; }).map((e) => (e.getAttribute('aria-label') || e.textContent || '').trim().slice(0, 10));
    const tr = getComputedStyle(document.querySelector('.timer') || document.createElement('span'));
    return {
      titleFamily: cs.fontFamily, titleSize: parseFloat(cs.fontSize), titleWeight: cs.fontWeight,
      heroBottom: Math.round(hr.bottom), quick: quick.length, rows: rows.length, visible,
      metrics: document.querySelectorAll('.hero-metric').length,
      accounts: document.querySelectorAll('.account-row').length, logs: document.querySelectorAll('.home-log-row').length,
      over, small, heroTitle: title.textContent,
      quickGrouped: quick.length === 4 && Math.max(...quick.map((q) => q.getBoundingClientRect().top)) - Math.min(...quick.map((q) => q.getBoundingClientRect().top)) < 2,
    };
  })()`);
  check('home_editorial_serif_title', /Noto Serif|Source Han Serif|Songti|serif/i.test(home.titleFamily) && home.titleSize >= 22 && Number(home.titleWeight) >= 600, { family: home.titleFamily, size: home.titleSize, weight: home.titleWeight });
  check('home_above_fold_high_density', home.metrics === 3 && home.quick === 4 && home.quickGrouped && home.heroBottom <= 430 && home.visible >= 2 && home.accounts >= 1 && home.logs >= 1 && home.over <= 1, home);
  check('home_touch_targets_44', home.small.length === 0, home.small);
  await shot('home-light-390');

  /* ---------- 2. 抽屉：按钮打开 → 真实手指左滑跟手关闭 ---------- */
  await ev("document.querySelector('#btn-menu').click()");
  await sleep(520);
  const opened = await ev(`(() => { const d = document.querySelector('#nav-drawer'), s = document.querySelector('#drawer-scrim'), shell = document.querySelector('.app-shell'); const cs = getComputedStyle(d); return { open: !d.hidden && d.classList.contains('open'), animation: cs.animationName, transform: cs.transform, scrim: s.classList.contains('show'), inert: shell.inert === true, focusInside: d.contains(document.activeElement), expanded: document.querySelector('#btn-menu').getAttribute('aria-expanded') }; })()`);
  check('drawer_opens_cleanly', opened.open && opened.animation === 'none' && opened.scrim && opened.inert && opened.focusInside && opened.expanded === 'true' && /matrix\(1, 0, 0, 1, 0, 0\)/.test(opened.transform), opened);
  const dragClose = await touchSwipe({ x1: 300, y1: 500, x2: 80, y2: 500, steps: 10, delay: 18, sampleAt: 5 });
  const dxMid = dragClose ? parseFloat((dragClose.transform.match(/matrix\(1, 0, 0, 1, ([-\d.]+)/) || [])[1] || '0') : 0;
  check('drawer_close_swipe_follows_finger', dragClose && dragClose.open && dragClose.animation === 'none' && /dragging|settling/.test(dragClose.cls) || dragClose && dxMid < -60, dragClose);
  check('drawer_close_swipe_transform_not_overridden', dragClose && dragClose.animation === 'none' && dxMid <= -40 && dxMid >= -240, { dxMid, transform: dragClose && dragClose.transform });
  check('drawer_close_swipe_scrim_tracks', dragClose && dragClose.scrim > 0.25 && dragClose.scrim < 1, dragClose && dragClose.scrim);
  await sleep(420);
  const closed = await ev(`(() => { const d = document.querySelector('#nav-drawer'), s = document.querySelector('#drawer-scrim'), shell = document.querySelector('.app-shell'); return { hidden: d.hidden, scrimHidden: s.hidden, openClass: d.classList.contains('open'), dragging: d.classList.contains('dragging'), inert: shell.inert === true, expanded: document.querySelector('#btn-menu').getAttribute('aria-expanded'), focus: document.activeElement && document.activeElement.id }; })()`);
  check('drawer_closes_for_real_after_swipe', closed.hidden && closed.scrimHidden && !closed.openClass && !closed.dragging && !closed.inert && closed.expanded === 'false', closed);

  /* ---------- 3. 首页内容右滑拉出抽屉 → 再左滑关闭 ---------- */
  await ev('window.scrollTo(0, 0)'); await sleep(120);
  const dragOpen = await touchSwipe({ x1: 120, y1: 250, x2: 320, y2: 250, steps: 10, delay: 18, sampleAt: 5 });
  const openDx = dragOpen ? parseFloat((dragOpen.transform.match(/matrix\(1, 0, 0, 1, ([-\d.]+)/) || [])[1] || '0') : 0;
  check('home_right_swipe_drawer_follows', dragOpen && dragOpen.open && openDx > -240 && openDx < -20 && dragOpen.animation === 'none', { dx: openDx, dragOpen });
  await sleep(420);
  const openedBySwipe = await ev(`(() => { const d = document.querySelector('#nav-drawer'); const cs = getComputedStyle(d); return { open: !d.hidden && d.classList.contains('open'), transform: cs.transform, expanded: document.querySelector('#btn-menu').getAttribute('aria-expanded') }; })()`);
  check('home_right_swipe_opens_drawer', openedBySwipe.open && openedBySwipe.expanded === 'true' && /matrix\(1, 0, 0, 1, 0, 0\)/.test(openedBySwipe.transform), openedBySwipe);
  await shot('drawer-light-390');
  await touchSwipe({ x1: 280, y1: 420, x2: 110, y2: 420, steps: 8, delay: 18, sampleAt: 4 });
  await sleep(420);
  check('drawer_swipe_left_again_closes', await ev("document.querySelector('#nav-drawer').hidden"), true);

  /* ---------- 4. 小位移回弹 / 快速轻扫关闭 / Esc / 遮罩 / Alt+M ---------- */
  await ev("document.querySelector('#btn-menu').click()"); await sleep(420);
  await touchSwipe({ x1: 300, y1: 420, x2: 270, y2: 420, steps: 6, delay: 22, sampleAt: 3 });
  await sleep(420);
  check('drawer_small_drag_snaps_back_open', await ev("!document.querySelector('#nav-drawer').hidden && document.querySelector('#nav-drawer').classList.contains('open')"), true);
  await touchSwipe({ x1: 300, y1: 420, x2: 210, y2: 420, steps: 4, delay: 8, sampleAt: 2 });
  await sleep(420);
  check('drawer_fast_flick_closes', await ev("document.querySelector('#nav-drawer').hidden"), true);
  await ev("document.querySelector('#btn-menu').click()"); await sleep(420);
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))"); await sleep(180);
  check('drawer_escape_closes', await ev("document.querySelector('#nav-drawer').hidden"), true);
  await ev("document.querySelector('#btn-menu').click()"); await sleep(420);
  await ev("document.querySelector('#drawer-scrim').click()"); await sleep(180);
  check('drawer_scrim_click_closes', await ev("document.querySelector('#nav-drawer').hidden"), true);
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'm', altKey: true, bubbles: true, cancelable: true }))"); await sleep(380);
  const altOpen = await ev("!document.querySelector('#nav-drawer').hidden");
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))"); await sleep(180);
  check('drawer_alt_m_toggle', altOpen && await ev("document.querySelector('#nav-drawer').hidden"), true);

  /* ---------- 5. 命令面板：打开 / 分组 / 键盘 / 执行 / 焦点恢复 ---------- */
  await ev("document.querySelector('#btn-palette').click()"); await sleep(320);
  const pal = await ev(`(() => { const p = document.querySelector('#palette'), inp = document.querySelector('#palette-input'); const groups = [...document.querySelectorAll('.palette-group')].map((g) => g.textContent); const r = p.getBoundingClientRect(); return { open: !p.hidden && p.classList.contains('open'), focus: document.activeElement === inp, items: document.querySelectorAll('.palette-item').length, groups, uniqueGroups: new Set(groups).size === groups.length, over: document.documentElement.scrollWidth - innerWidth, fits: r.left >= 0 && r.right <= innerWidth + 1 && r.top >= 0 && r.bottom <= innerHeight + 1, inert: document.querySelector('.app-shell').inert === true }; })()`);
  check('palette_opens_with_groups_focus', pal.open && pal.focus && pal.items >= 6 && pal.uniqueGroups && pal.fits && pal.over <= 1 && pal.inert, pal);
  await shot('palette-light-390');
  await ev("(() => { const i = document.querySelector('#palette-input'); i.value = '设置'; i.dispatchEvent(new Event('input', { bubbles: true })); })()"); await sleep(180);
  const palSearch = await ev(`(() => { const groups = [...document.querySelectorAll('.palette-group')].map((g) => g.textContent); const labels = [...document.querySelectorAll('.palette-item-copy b')].map((b) => b.textContent); return { groups, unique: new Set(groups).size === groups.length, labels, active: document.querySelectorAll('.palette-item.active').length }; })()`);
  check('palette_search_grouped_unique', palSearch.unique && palSearch.labels.includes('系统设置') && palSearch.groups.includes('设置') && palSearch.active === 1, palSearch);
  await ev("(() => { const i = document.querySelector('#palette-input'); i.value = '外观与阅读'; i.dispatchEvent(new Event('input', { bubbles: true })); })()"); await sleep(150);
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, nativeVirtualKeyCode: 13 }, sid);
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, nativeVirtualKeyCode: 13 }, sid);
  await sleep(1100);
  const palNav = await ev("({ tab: document.body.dataset.tab, hidden: document.querySelector('#palette').hidden, inert: document.querySelector('.app-shell').inert === true })");
  check('palette_enter_executes_navigation', palNav.tab === 'appearance' && palNav.hidden && !palNav.inert, palNav);
  await sleep(700);
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'k', code: 'KeyK', modifiers: 2, windowsVirtualKeyCode: 75, nativeVirtualKeyCode: 75 }, sid);
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'k', code: 'KeyK', modifiers: 2, windowsVirtualKeyCode: 75, nativeVirtualKeyCode: 75 }, sid);
  await sleep(260);
  const palKey = await ev("({ open: !document.querySelector('#palette').hidden, focus: document.activeElement.id })");
  await ev("document.querySelector('#palette-input').dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))");
  await sleep(80);
  const activeAfter = await ev("document.querySelector('.palette-item.active')?.id || ''");
  await ev("document.querySelector('#palette-close').click()"); await sleep(140);
  check('palette_ctrl_k_and_arrows', palKey.open && palKey.focus === 'palette-input' && activeAfter === 'pal-result-1' && await ev("document.querySelector('#palette').hidden"), { palKey, activeAfter });

  /* ---------- 6. PWA 外壳缓存与页面加载 ---------- */
  const sw = await ev(`(async () => { try { const reg = await navigator.serviceWorker.ready; for (let i = 0; i < 40; i++) { if (navigator.serviceWorker.controller) break; await new Promise((r) => setTimeout(r, 100)); } const keys = await caches.keys(); let entries = 0; for (const k of keys) entries += (await (await caches.open(k)).keys()).length; return { active: !!(reg && reg.active), controller: !!navigator.serviceWorker.controller, keys, entries }; } catch (e) { return { error: String(e) }; } })()`);
  check('pwa_shell_cached', sw.active && sw.controller && sw.keys.includes('acumen-console-6.3.0') && sw.entries >= 6, sw);

  /* ---------- 7. 响应式 / 大字号 / 主题 / 减少动效 ---------- */
  await go('home', 'dark', 390, 844, 1800);
  await waitFor("!!document.querySelector('.home-hero')", 8000);
  const dark = await ev(`(() => { const t = document.querySelector('.hero-title'), cs = getComputedStyle(t); return { theme: document.documentElement.dataset.theme, over: document.documentElement.scrollWidth - innerWidth, color: cs.color, bg: getComputedStyle(document.body).backgroundColor }; })()`);
  check('dark_theme_serif_home', dark.theme === 'dark' && dark.over <= 1 && dark.bg === 'rgb(18, 19, 20)' && /rgb\(238, 234, 225\)|rgb\(240, 231, 212\)|rgb\(230, 237, 241\)/.test(dark.color), dark);
  await shot('home-dark-390');
  for (const [w, h, mobile] of [[360, 780, true], [390, 844, true], [1280, 900, false]]) {
    let bad = null;
    for (const tab of ['home', 'installed', 'appearance', 'settings']) {
      await go(tab, 'light', w, h, tab === 'appearance' ? 1700 : 1400);
      const info = await ev(`(() => { const over = document.documentElement.scrollWidth - innerWidth; const small = [...document.querySelectorAll('button, .tonal-btn, .mini-btn, summary')].filter((e) => { const r = e.getBoundingClientRect(), cs = getComputedStyle(e); return r.width > 0 && r.height > 0 && cs.visibility !== 'hidden' && !e.closest('[hidden]') && !e.closest('.nav-drawer') && !e.closest('.sheet') && !e.closest('.palette'); }).filter((e) => e.getBoundingClientRect().height < 43.5).slice(0, 3).map((e) => ({ t: (e.getAttribute('aria-label') || e.textContent || '').trim().slice(0, 12), h: Math.round(e.getBoundingClientRect().height) })); return { over, small }; })()`);
      if (info.over > 1 || info.small.length) { bad = { tab, w, info }; break; }
    }
    check('responsive_' + w, !bad, bad || { ok: true });
  }
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] }, sid);
  await go('home', 'light', 390, 844, 1500);
  await ev("document.querySelector('#btn-menu').click()"); await sleep(80);
  const rmOpen = await ev("!document.querySelector('#nav-drawer').hidden");
  await ev("document.querySelector('#drawer-close').click()"); await sleep(60);
  const rmClosed = await ev("document.querySelector('#nav-drawer').hidden");
  check('reduced_motion_drawer_instant', rmOpen && rmClosed, { rmOpen, rmClosed });
  check('runtime_zero_js_errors', jsErrors === 0, jsErrors);
} catch (e) {
  check('script.completed', false, String((e && e.stack) || e).slice(0, 2000));
}
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed: failed.map(([k]) => k), results };
if (outJson) fs.writeFileSync(outJson, JSON.stringify(payload, null, 2) + '\n');
console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed: payload.failed }));
try { await send('Browser.close'); } catch {}
ws.close(); await sleep(100); chrome.kill();
try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
process.exit(failed.length ? 1 : 0);
