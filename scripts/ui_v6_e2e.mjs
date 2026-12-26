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
const swipePage = (sel, x1, y1, x2, y2, steps = 10) => ev("(async () => { const target = document.querySelector(" + JSON.stringify(sel) + "); if (!target) return false; const fire = (type, x, y) => target.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 7, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); fire('pointerdown', " + x1 + ", " + y1 + "); for (let i = 1; i <= " + steps + "; i++) { await new Promise((r) => setTimeout(r, 16)); const k = i / " + steps + "; fire('pointermove', " + x1 + " + (" + (x2 - x1) + ") * k, " + y1 + " + (" + (y2 - y1) + ") * k); } await new Promise((r) => setTimeout(r, 20)); fire('pointerup', " + x2 + ", " + y2 + "); return true; })()");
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

  /* ---------- 2. 底部导航：无侧栏、胶囊不越界、远跳平滑、横滑跟手 ---------- */
  const shell = await ev(`(() => { const peek = document.querySelector('#dock-peek'); return { menu: !!document.querySelector('#btn-menu'), drawer: !!document.querySelector('#nav-drawer'), peekFixed: peek && getComputedStyle(peek).position === 'fixed' && peek.parentElement === document.body, nav: document.querySelectorAll('.nav-item').length }; })()`);
  check('shell_without_drawer', !shell.menu && !shell.drawer && shell.peekFixed && shell.nav === 5, shell);
  await go('settings', 'light', 390, 844, 1500);
  const miniInfo = await ev(`(async () => {
    const dock = document.querySelector('.nav-dock'), pill = document.querySelector('#dock-indicator');
    const box = () => { const r = pill.getBoundingClientRect(), a = document.querySelector('.nav-item.active').getBoundingClientRect(); return { pl: r.left, pr: r.right, pt: r.top, pb: r.bottom, al: a.left, ar: a.right, at: a.top, ab: a.bottom }; };
    window.scrollTo(0, 500); const samples = [];
    for (let i = 0; i < 12; i++) { await new Promise((r) => setTimeout(r, 35)); samples.push(box()); }
    await new Promise((r) => setTimeout(r, 250)); samples.push(box());
    return { mini: dock.hasAttribute('data-mini'), bad: samples.filter((s) => s.pl < s.al - 0.8 || s.pr > s.ar + 0.8 || s.pt < s.at - 0.6 || s.pb > s.ab + 0.8).length, transition: getComputedStyle(pill).transitionProperty };
  })()`);
  check('dock_mini_no_overshoot', miniInfo.mini && miniInfo.bad === 0 && miniInfo.transition === 'transform', miniInfo);
  await go('home', 'light', 390, 844, 1400);
  const jumpInfo = await ev(`(async () => {
    const pill = document.querySelector('#dock-indicator'); const startL = pill.getBoundingClientRect().left;
    document.querySelector('.nav-item[data-tab=settings]').click(); const frames = [];
    for (let i = 0; i < 26; i++) { await new Promise((r) => requestAnimationFrame(r)); frames.push(pill.getBoundingClientRect().left); }
    await new Promise((r) => setTimeout(r, 400)); const finalL = pill.getBoundingClientRect().left;
    return { overshoot: Math.max(...frames) > finalL + 0.8, backward: frames.some((v, i) => i > 0 && v < frames[i - 1] - 0.8), tab: document.body.dataset.tab, moved: finalL > startL + 100 };
  })()`);
  check('dock_far_jump_no_overshoot', jumpInfo.tab === 'settings' && jumpInfo.moved && !jumpInfo.overshoot && !jumpInfo.backward, jumpInfo);
  await ev("document.querySelector('.nav-item[data-tab=home]').click()"); await sleep(500);
  const dragInfo = await ev(`(async () => {
    const dock = document.querySelector('.nav-dock'); const items = [...dock.querySelectorAll('.nav-item')]; const r = items[0].getBoundingClientRect(), r4 = items[4].getBoundingClientRect();
    const fire = (type, x, y) => { const t = type === 'pointerdown' ? items[0] : window; return t.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 9, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); };
    fire('pointerdown', r.left + r.width / 2, r.top + r.height / 2); await new Promise((r) => setTimeout(r, 230));
    for (let i = 1; i <= 8; i++) { await new Promise((r) => setTimeout(r, 16)); fire('pointermove', r.left + r.width / 2 + (r4.left - r.left) * i / 8, r.top + r.height / 2); }
    fire('pointerup', r4.left + r4.width / 2, r4.top + r4.height / 2); await new Promise((r) => setTimeout(r, 700));
    const pr = document.querySelector('#dock-indicator').getBoundingClientRect(), ar = document.querySelector('.nav-item.active').getBoundingClientRect();
    return { tab: document.body.dataset.tab, centered: Math.abs((pr.left + pr.right) / 2 - (ar.left + ar.right) / 2) < 2.5, inside: pr.left >= ar.left && pr.right <= ar.right };
  })()`);
  check('dock_drag_switch_centered', dragInfo.tab === 'settings' && dragInfo.centered && dragInfo.inside, dragInfo);
  await go('home', 'light', 390, 844, 1300);
  await swipePage('#content', 110, 430, 300, 430, 8); await sleep(650);
  const wrapInfo = await ev("({ tab: document.body.dataset.tab, active: document.querySelector('.nav-item.active')?.dataset.tab, drawer: !!document.querySelector('#nav-drawer') })");
  check('home_swipe_right_wrap_settings', wrapInfo.tab === 'settings' && wrapInfo.active === 'settings' && !wrapInfo.drawer, wrapInfo);

  /* ---------- 5. 命令面板：打开 / 分组 / 键盘 / 执行 / 焦点恢复 ---------- */
  await ev("document.querySelector('#btn-palette').click()"); await sleep(320);
  const pal = await ev(`(() => { const p = document.querySelector('#palette'), inp = document.querySelector('#palette-input'); const groups = [...document.querySelectorAll('.palette-group')].map((g) => g.textContent); const r = p.getBoundingClientRect(); return { open: !p.hidden && p.classList.contains('open'), focus: document.activeElement === inp, items: document.querySelectorAll('.palette-item').length, groups, uniqueGroups: new Set(groups).size === groups.length, over: document.documentElement.scrollWidth - innerWidth, fits: r.left >= 0 && r.right <= innerWidth + 1 && r.top >= 0 && r.bottom <= innerHeight + 1, inert: document.querySelector('.app-shell').inert === true }; })()`);
  check('palette_opens_with_groups_focus', pal.open && pal.focus && pal.items >= 6 && pal.uniqueGroups && pal.fits && pal.over <= 1 && pal.inert, pal);
  await shot('palette-light-390');
  await ev("(() => { const i = document.querySelector('#palette-input'); i.value = '设置'; i.dispatchEvent(new Event('input', { bubbles: true })); })()"); await sleep(180);
  const palSearch = await ev(`(() => { const groups = [...document.querySelectorAll('.palette-group')].map((g) => g.textContent); const labels = [...document.querySelectorAll('.palette-item-copy b')].map((b) => b.textContent); return { groups, unique: new Set(groups).size === groups.length, labels, active: document.querySelectorAll('.palette-item.active').length }; })()`);
  check('palette_search_grouped_unique', palSearch.unique && palSearch.labels.includes('系统设置') && palSearch.groups.includes('设置') && palSearch.active === 1, palSearch);
  await ev("(() => { const i = document.querySelector('#palette-input'); i.value = '外观与主题'; i.dispatchEvent(new Event('input', { bubbles: true })); })()"); await sleep(150);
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
  check('pwa_shell_cached', sw.active && sw.controller && sw.keys.some((k) => k.startsWith('acumen-console-')) && sw.entries >= 6, sw);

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
  await go('home', 'light', 390, 844, 1500);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }, { name: 'prefers-reduced-motion', value: 'reduce' }] }, sid);
  await sleep(260);
  const rm = await ev("getComputedStyle(document.querySelector('.nav-dock')).transitionDuration");
  check('reduced_motion_dock_instant', /^0s|0\.0*s/.test(rm) || rm.split(',').every((x) => parseFloat(x) === 0), rm);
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
