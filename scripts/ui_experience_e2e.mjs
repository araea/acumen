#!/usr/bin/env node
// 知微 3.16 控制台体验验收：M3E 外观与阅读配置、玻璃 Dock 弹簧胶囊、无残留切页、
// 手势、日志、抽屉/弹层、响应式、减动效与零 JS 异常。用法：node ui_experience_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_experience_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const origin = new URL(url).origin;
const token = new URL(url).searchParams.get('t') || '';
const base = origin + '/?t=' + encodeURIComponent(token);
const sep = base.includes('?') ? '&' : '?';
const port = 9640 + (process.pid % 150);
const profile = '/data/data/com.termux/files/usr/tmp/ac3-exp-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() {
  for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {} await sleep(100); }
  throw new Error('chromium devtools did not start');
}
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0, consoleErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_EXCEPTION', JSON.stringify(msg.params.exceptionDetails).slice(0, 260)); }
  if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') consoleErrors++;
  if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); }
};
function send(method, params = {}, sessionId) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Network.enable', {}, sid);
async function ev(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 320));
  return r.result.value;
}
async function waitFor(expression, timeout = 10000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(60); }
  return false;
}
async function viewport(width, height, mobile = width < 760, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid);
}
async function go(tab, theme = 'light', wait = 1400, w = 390, h = 844, mobile = w < 760) {
  await viewport(w, h, mobile, theme === 'dark');
  await send('Page.navigate', { url: base + sep + 'tab=' + tab + '&theme=' + theme }, sid);
  await sleep(wait);
  await waitFor("document.body.dataset.boot==='ready'");
}
async function shot(name) {
  if (!outDir) return;
  const r = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64'));
}
const results = {};
function check(name, ok, detail = '') { results[name] = { ok: !!ok, detail: String(detail).slice(0, 260) }; if (!ok) console.error('FAIL', name, detail); }

try {
  // 1. 首页、Dock 几何、无溢出
  await go('home', 'light', 1700);
  const home = await ev(`(() => {
    const nav = document.querySelector('.nav-dock'), pill = document.querySelector('#dock-indicator'), active = document.querySelector('.nav-item.active');
    const nr = nav.getBoundingClientRect(), pr = pill.getBoundingClientRect(), ar = active.getBoundingClientRect();
    const icon = active.querySelector('.nav-icon')?.getBoundingClientRect(), label = active.querySelector('.nav-label')?.getBoundingClientRect();
    return { hero: !!document.querySelector('.home-hero'), title: document.querySelector('.home-hero .hero-title')?.textContent || '', metrics: document.querySelectorAll('.hero-metric').length,
      quick: document.querySelectorAll('.quick-tile').length, accounts: document.querySelectorAll('.account-row').length, logRows: document.querySelectorAll('.home-log-row').length,
      navCount: document.querySelectorAll('.nav-item').length, gap: Math.max(Math.abs((pr.left + pr.width/2) - (ar.left + ar.width/2)), Math.abs((pr.top + pr.height/2) - (ar.top + ar.height/2))),
      pillSize: Math.max(Math.abs(pr.width - ar.width), Math.abs(pr.height - ar.height)), labelVisible: !!label && label.width > 10 && label.height > 6, iconVisible: !!icon && icon.width >= 20,
      overflow: document.documentElement.scrollWidth - innerWidth, toast: document.querySelector('#toast').className }; })()`);
  check('home_hero', home.hero && home.title.length > 0 && home.metrics === 3 && home.quick === 4 && home.overflow <= 1, JSON.stringify(home));
  check('dock_pill_aligned', home.navCount === 5 && home.gap < 2 && home.pillSize < 2 && home.labelVisible && home.iconVisible, JSON.stringify(home));
  await shot('16-home-light');

  // 2. 滚动顶栏
  await ev(`window.scrollTo(0, 380)`); await sleep(320);
  const scrolled = await ev(`({ attr: document.querySelector('#topbar').hasAttribute('data-scrolled'), titleOpacity: getComputedStyle(document.querySelector('#topbar-title')).opacity, title: document.querySelector('#topbar-title').textContent, mini: document.querySelector('.nav-dock').hasAttribute('data-mini') })`);
  await ev(`window.scrollTo(0, 0)`); await sleep(180);
  const unscrolled = await ev(`document.querySelector('#topbar').hasAttribute('data-scrolled')`);
  check('topbar_scroll_glass', scrolled.attr && scrolled.titleOpacity === '1' && scrolled.title.length > 0 && scrolled.mini && !unscrolled, JSON.stringify(scrolled));

  // 3. 外观与阅读
  await go('appearance', 'light', 1800);
  const app0 = await ev(`({ swatches: document.querySelectorAll('.swatch').length, variants: document.querySelectorAll('.variant').length, segments: document.querySelectorAll('.segment').length, settings: document.querySelectorAll('.appearance-setting').length, engine: !!window.ZwTheme, overflow: document.documentElement.scrollWidth - innerWidth, primary: getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary').trim() })`);
  check('appearance_page', app0.swatches >= 10 && app0.variants === 6 && app0.segments >= 14 && app0.settings >= 5 && app0.engine && app0.overflow <= 1, JSON.stringify(app0));
  await shot('16-appearance-light');
  await ev(`(() => { const i = document.querySelector('#appearance input[name=seed][value="#0061a4"]'); i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); })()`); await sleep(650);
  const app1 = await ev(`({ primary: getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary').trim(), sheet: !!document.querySelector('#zw-theme'), stored: JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}').prefs?.seed })`);
  check('appearance_seed', app1.primary !== app0.primary && app1.sheet && app1.stored === '#0061a4', JSON.stringify(app1));
  for (const [name, value] of [['variant', 'vibrant'], ['mode', 'dark'], ['contrast', 'high'], ['scale', '1.125'], ['reading-line', 'relaxed'], ['reading-width', 'wide']]) {
    await ev(`(() => { const i = document.querySelector('#appearance input[name="${name}"][value="${value}"]'); if (!i) return false; i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); return true; })()`); await sleep(520);
  }
  const app2 = await ev(`({ theme: document.documentElement.dataset.theme, fs: document.documentElement.style.fontSize, max: getComputedStyle(document.documentElement).getPropertyValue('--zw-content-max').trim(), line: getComputedStyle(document.body).lineHeight, overflow: document.documentElement.scrollWidth - innerWidth, stored: JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}') })`);
  check('appearance_custom_dark', app2.theme === 'dark' && app2.fs === '112.5%' && app2.max === '1340px' && parseFloat(app2.line) >= 28 && app2.overflow <= 1 && app2.stored.prefs?.mode === 'dark' && app2.stored.reading?.line === 'relaxed', JSON.stringify(app2));
  await shot('16-appearance-custom-dark');
  await send('Page.navigate', { url: base + sep + 'tab=appearance' }, sid); await sleep(1200);
  const persisted = await ev(`({ theme: document.documentElement.dataset.theme, sheet: !!document.querySelector('#zw-theme'), fs: document.documentElement.style.fontSize, primary: getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary').trim() })`);
  check('appearance_persists_reload', persisted.theme === 'dark' && persisted.sheet && persisted.fs === '112.5%' && persisted.primary !== app0.primary, JSON.stringify(persisted));
  await ev(`document.querySelector('[data-action="appearance-reset"]').click()`); await sleep(900);
  const reset = await ev(`({ theme: document.documentElement.dataset.theme, sheet: !!document.querySelector('#zw-theme'), fs: document.documentElement.style.fontSize || '', stored: JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}') })`);
  check('appearance_reset', reset.theme === 'light' && !reset.sheet && reset.fs === '' && reset.stored.scale === 1, JSON.stringify(reset));

  // 4. 记忆 → 功能 横滑切页：无残留层、无旧页文字、顶栏标题不闪现
  await go('memory', 'light', 1600);
  await ev(`(() => { const i = document.querySelector('#mem-q'); i.value = '今天'; i.dispatchEvent(new Event('input', { bubbles: true })); })()`);
  await sleep(1200);
  await ev(`window.scrollTo(0, 230)`); await sleep(150);
  const swipe = (dx) => `(() => {
    const mk = (type, x) => new PointerEvent(type, { pointerId: 7, pointerType: 'touch', clientX: x, clientY: 430, bubbles: true, cancelable: true, isPrimary: true, buttons: 1 });
    const target = document.querySelector('#content .mem-card, .mem-page .page-head, #content .page');
    target.dispatchEvent(mk('pointerdown', 195));
    document.dispatchEvent(mk('pointermove', 195 + ${dx} * 0.3));
    document.dispatchEvent(mk('pointermove', 195 + ${dx} * 0.8));
    document.dispatchEvent(mk('pointermove', 195 + ${dx}));
    document.dispatchEvent(mk('pointerup', 195 + ${dx}));
  })()`;
  await ev(swipe(165)); await sleep(120);
  await shot('16-swipe-mid');
  await sleep(520);
  const afterRight = await ev(`({ tab: document.body.dataset.tab, leave: document.querySelectorAll('.page-leave-layer').length, switching: document.querySelector('#content').classList.contains('page-switching'), titleOpacity: getComputedStyle(document.querySelector('#topbar-title')).opacity, text: document.querySelector('#content').innerText.slice(0, 80).split(String.fromCharCode(10)).join(' '), scrolled: document.querySelector('#topbar').hasAttribute('data-scrolled'), overflow: document.documentElement.scrollWidth - innerWidth })`);
  check('swipe_memory_to_features_clean', afterRight.tab === 'installed' && afterRight.leave === 0 && !afterRight.switching && afterRight.titleOpacity === '0' && afterRight.text.includes('我的功能') && !afterRight.text.includes('搜搜聊过') && !afterRight.scrolled && afterRight.overflow <= 1, JSON.stringify(afterRight));
  await shot('16-after-swipe');
  await ev(swipe(-165)); await sleep(700);
  const afterLeft = await ev(`({ tab: document.body.dataset.tab, leave: document.querySelectorAll('.page-leave-layer').length, titleOpacity: getComputedStyle(document.querySelector('#topbar-title')).opacity, overflow: document.documentElement.scrollWidth - innerWidth })`);
  check('swipe_features_to_memory_clean', afterLeft.tab === 'memory' && afterLeft.leave === 0 && afterLeft.titleOpacity === '0' && afterLeft.overflow <= 1, JSON.stringify(afterLeft));

  // 5. 日志页
  await go('logs', 'light', 1700);
  const logs = await ev(`({ lines: document.querySelectorAll('.log-line').length, times: [...document.querySelectorAll('.log-line .log-time')].slice(-30).filter(e => /\\d\\d:\\d\\d:\\d\\d/.test(e.textContent)).length, overflow: document.documentElement.scrollWidth - innerWidth, title: document.querySelector('.page-title')?.textContent, follow: !!document.querySelector('#log-follow') })`);
  check('logs_page', logs.lines >= 5 && logs.times >= 1 && logs.overflow <= 1 && logs.title === '实时日志' && logs.follow, JSON.stringify(logs));
  await shot('16-logs-light');

  // 6. 抽屉、帮助与配置弹层
  await go('home', 'light', 1200);
  await ev(`document.querySelector('#btn-menu').click()`); await sleep(260);
  const drawer = await ev(`({ open: !document.querySelector('#nav-drawer').hidden, links: document.querySelectorAll('#nav-drawer .drawer-link').length, appearance: !!document.querySelector('#nav-drawer .drawer-link[data-nav="appearance"]'), logs: !!document.querySelector('#nav-drawer .drawer-link[data-nav="logs"]') })`);
  check('drawer_links', drawer.open && drawer.links >= 12 && drawer.appearance && drawer.logs, JSON.stringify(drawer));
  await ev(`document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`); await sleep(180);
  await ev(`document.querySelector('#btn-help').click()`); await sleep(500);
  const help = await ev(`({ open: document.querySelector('#sheet').classList.contains('open'), summaryH: document.querySelector('.help-options > summary')?.getBoundingClientRect().height || 0, cmds: document.querySelectorAll('#help-results .help-cmd').length, overflow: document.documentElement.scrollWidth - innerWidth })`);
  check('help_sheet', help.open && help.summaryH > 30 && help.summaryH <= 60 && help.cmds >= 1 && help.overflow <= 1, JSON.stringify(help));
  await ev(`document.querySelector('#sheet-close').click()`); await sleep(300);
  await go('installed', 'light', 1300);
  await ev(`document.querySelector('.plugin-card')?.click()`); await sleep(700);
  const sheet = await ev(`({ open: document.querySelector('#sheet').classList.contains('open'), title: document.querySelector('#sheet-title')?.textContent || '', overflow: document.documentElement.scrollWidth - innerWidth })`);
  check('plugin_sheet', sheet.open && sheet.title.length > 0 && sheet.overflow <= 1, JSON.stringify(sheet));
  await shot('16-plugin-sheet');

  // 7. Dock 拖动切换
  await go('home', 'light', 1200);
  await ev(`(() => { const dock = document.querySelector('.nav-dock'); const a = dock.querySelector('.nav-item[data-tab="home"]').getBoundingClientRect(); const b = dock.querySelector('.nav-item[data-tab="memory"]').getBoundingClientRect(); const mk = (t, x) => new PointerEvent(t, { pointerId: 9, pointerType: 'touch', clientX: x, clientY: a.top + a.height/2, bubbles: true, cancelable: true, buttons: 1 }); const it = dock.querySelector('.nav-item[data-tab="home"]'); it.dispatchEvent(mk('pointerdown', a.left + a.width/2)); document.dispatchEvent(mk('pointermove', a.left + a.width/2 + 18)); document.dispatchEvent(mk('pointermove', b.left + b.width/2)); document.dispatchEvent(mk('pointerup', b.left + b.width/2)); })()`);
  await sleep(700);
  const dockDrag = await ev(`(() => { const nav = document.querySelector('.nav-dock'), pill = document.querySelector('#dock-indicator'), active = document.querySelector('.nav-item.active'); const nr = pill.getBoundingClientRect(), ar = active.getBoundingClientRect(); return { tab: document.body.dataset.tab, active: active.dataset.tab, peekShown: document.querySelector('#dock-peek').classList.contains('show'), gap: Math.max(Math.abs(nr.left - ar.left), Math.abs(nr.top - ar.top), Math.abs(nr.width - ar.width)) }; })()`);
  check('dock_drag_switch', dockDrag.tab === 'memory' && dockDrag.active === 'memory' && !dockDrag.peekShown && dockDrag.gap < 2.5, JSON.stringify(dockDrag));

  // 8. 响应式与深色所有页面零溢出
  for (const [w, h, mobile, label] of [[360, 780, true, '360'], [390, 844, true, '390'], [1280, 900, false, 'desktop']]) {
    for (const theme of ['light', 'dark']) {
      for (const tab of ['home', 'installed', 'memory', 'jobs', 'settings', 'appearance', 'logs', 'config', 'recovery']) {
        await go(tab, theme, tab === 'appearance' ? 1500 : 1100, w, h, mobile);
        const info = await ev(`({ overflow: document.documentElement.scrollWidth - innerWidth, boot: document.body.dataset.boot, dock: (() => { const d = document.querySelector('.nav-dock').getBoundingClientRect(); return { visible: getComputedStyle(document.querySelector('.nav-dock')).visibility !== 'hidden', left: d.left, right: d.right, top: d.top, bottom: d.bottom }; })() })`);
        if (info.overflow > 1 || (mobile && (info.dock.left < -1 || info.dock.right > w + 1)) || !info.dock.visible) check(`layout_${label}_${theme}_${tab}`, false, JSON.stringify(info));
        if (label === 'desktop' && tab === 'home') {
          const desk = await ev(`({ brand: !!document.querySelector('.top-bar .brand') && document.querySelector('.top-bar .brand').getBoundingClientRect().width > 80, side: document.querySelector('.nav-dock').getBoundingClientRect().width, hero: !!document.querySelector('.home-hero'), cols: getComputedStyle(document.querySelector('.home-columns')).gridTemplateColumns.split(' ').length })`);
          check('desktop_layout', desk.brand && desk.side >= 200 && desk.hero && desk.cols >= 2, JSON.stringify(desk));
          await shot('16-home-desktop');
        }
      }
    }
  }
  check('responsive_no_overflow', !Object.keys(results).some((k) => k.startsWith('layout_') && !results[k].ok), 'checked 3 widths × 2 themes × 9 pages');

  // 9. 减少动态
  await go('home', 'light', 1000);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }, { name: 'prefers-reduced-motion', value: 'reduce' }] }, sid);
  await ev(`document.querySelector('.nav-item[data-tab="installed"]').click()`); await sleep(80);
  const reducedInfo = await ev(`({ tab: document.body.dataset.tab, leave: document.querySelectorAll('.page-leave-layer').length, anim: document.querySelector('.page') ? getComputedStyle(document.querySelector('.page')).animationName : 'none' })`);
  check('reduced_motion_instant', reducedInfo.tab === 'installed' && reducedInfo.leave === 0 && reducedInfo.anim === 'none', JSON.stringify(reducedInfo));
  await send('Emulation.setEmulatedMedia', { features: [] }, sid);

  check('zero_js_errors', jsErrors === 0 && consoleErrors === 0, `${jsErrors}/${consoleErrors}`);
} catch (error) {
  check('script_completed', false, error.message);
} finally {
  try { await send('Browser.close'); } catch {}
  ws.close(); await sleep(200); chrome.kill();
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
}
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed: failed.map(([k]) => k), results };
const text = JSON.stringify(payload, null, 2) + '\n';
if (outJson) fs.writeFileSync(outJson, text);
console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed: payload.failed }));
process.exit(failed.length ? 1 : 0);
