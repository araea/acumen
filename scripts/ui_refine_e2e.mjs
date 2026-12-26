#!/usr/bin/env node
// 知微 6.4 体验精修验收（真实 Chromium）：无侧栏外壳、底部导航纯合成器胶囊与安静收缩、
// 单点计数筛选、设置工具入口、实例名称移除、手势与全页零溢出。
// 用法：node scripts/ui_refine_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_refine_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9860 + (process.pid % 80);
const profile = '/data/data/com.termux/files/usr/tmp/ac-refine-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let version; for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {} await sleep(80); }
const ws = new WebSocket(version.webSocketDebuggerUrl); await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); const jsErr = [];
ws.onmessage = (e) => { const m = JSON.parse(e.data); if (m.method === 'Runtime.exceptionThrown') jsErr.push(JSON.stringify(m.params.exceptionDetails).slice(0, 220)); if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(JSON.stringify(m.error))) : p.res(m.result); } };
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 500)); return r.result.value; };
const shot = async (name) => { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); };
const viewport = (w, h, mobile = true, dark = false) => send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: mobile ? 2 : 1, mobile }, sid)
  .then(() => send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid))
  .then(() => send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid));
const sep = url.includes('?') ? '&' : '?';
const nav = async (tab, theme = 'light', wait = 1600) => { await send('Page.navigate', { url: url + sep + 'tab=' + tab + '&theme=' + theme }, sid); await sleep(wait); await ev("document.body.dataset.boot==='ready'"); };
const results = {};
const check = (name, ok, detail) => { results[name] = { ok: !!ok, detail }; console.log((ok ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 360) : '')); };
const swipe = async (sel, x1, y1, x2, y2, steps = 10) => ev(`(async () => { const target = document.querySelector(${JSON.stringify(sel)}); if (!target) return false; const fire = (type, x, y) => target.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 7, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); fire('pointerdown', ${x1}, ${y1}); for (let i = 1; i <= ${steps}; i++) { await new Promise((r) => setTimeout(r, 16)); const k = i / ${steps}; fire('pointermove', ${x1} + (${x2 - x1}) * k, ${y1} + (${y2 - y1}) * k); } await new Promise((r) => setTimeout(r, 20)); fire('pointerup', ${x2}, ${y2}); return true; })()`);

try {
  await viewport(390, 844, true, false);
  await nav('home'); await sleep(350);
  const shell = await ev(`(() => ({ drawer: !!document.querySelector('#nav-drawer'), menu: !!document.querySelector('#btn-menu'), drawerScrim: !!document.querySelector('#drawer-scrim'), peekOutside: document.querySelector('#dock-peek')?.parentElement === document.body, peekPos: getComputedStyle(document.querySelector('#dock-peek')).position, nav: document.querySelectorAll('.nav-item').length, fileInput: !!document.querySelector('#file-install'), over: document.documentElement.scrollWidth - innerWidth }))()`);
  check('drawer_removed_shell_clean', !shell.drawer && !shell.menu && !shell.drawerScrim && shell.peekOutside && shell.peekPos === 'fixed' && shell.nav === 5 && shell.fileInput && shell.over <= 1, shell);
  const touch = await ev(`(() => { const els = [...document.querySelectorAll('#topbar button, .nav-dock button, .quick-tile, .home-list .task-row')]; return els.filter((e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && r.height < 43.5; }).map((e) => (e.getAttribute('aria-label') || e.textContent || '').trim().slice(0, 12)); })()`);
  check('home_touch_targets_44', touch.length === 0, touch);
  await shot('home-light-390');

  await swipe('#content', 40, 420, 300, 420, 10); await sleep(700);
  const wrap = await ev(`(() => { const a = document.activeElement, cs = a ? getComputedStyle(a) : null; return { tab: document.body.dataset.tab, active: document.querySelector('.nav-item.active')?.dataset.tab, focusTag: a?.tagName, focusOutline: cs ? cs.outlineStyle : '' }; })()`);
  check('home_right_swipe_wraps_to_settings_no_focus_ring', wrap.tab === 'settings' && wrap.active === 'settings' && wrap.focusOutline === 'none', wrap);

  const settings = await ev(`(() => ({ name: !!document.querySelector('#sf-name'), hasInstance: /实例名称/.test(document.body.innerText), prefix: !!document.querySelector('#sf-prefix-input'), prefixTitle: document.querySelector('.prefix-title-row h3')?.textContent, over: document.documentElement.scrollWidth - innerWidth }))()`);
  check('settings_instance_name_removed', !settings.name && !settings.hasInstance && settings.prefix && settings.prefixTitle === '指令前缀' && settings.over <= 1, settings);
  await ev("document.querySelector('[data-stab=system]').click()"); await sleep(420);
  const hub = await ev(`(() => ({ tiles: document.querySelectorAll('.hub-tile').length, labels: [...document.querySelectorAll('.hub-tile b')].map((x) => x.textContent), over: document.documentElement.scrollWidth - innerWidth, small: [...document.querySelectorAll('.hub-tile')].filter((x) => x.getBoundingClientRect().height < 44).length }))()`);
  check('settings_tool_hub_complete', hub.tiles === 8 && ['更新与版本', '运行状态与消息送达', '实时日志', '全部插件配置', '审计记录', '配置备份', '迁移与核验', '安装本地插件包'].every((x) => hub.labels.includes(x)) && !hub.small && hub.over <= 1, hub);
  await shot('settings-system-390');
  await ev("document.querySelector('.hub-tile[data-to=logs]').click()"); await sleep(900);
  const hubNav = await ev("({ tab: document.body.dataset.tab, dockActive: document.querySelector('.nav-item.active')?.dataset.tab })");
  await swipe('#content', 40, 420, 300, 420, 10); await sleep(750);
  const hubBack = await ev("document.body.dataset.tab");
  check('settings_hub_navigates_and_back', hubNav.tab === 'logs' && hubNav.dockActive === 'settings' && hubBack === 'settings', { hubNav, hubBack });

  await nav('installed'); await sleep(350);
  const filterBase = await ev(`(() => { const det = document.querySelector('.filter-options'); if (det) det.open = true; const chips = [...document.querySelectorAll('.filter-chip')], quicks = [...document.querySelectorAll('.quick-chip')]; const vis = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height >= 44 && r.left >= -1 && r.right <= innerWidth + 1; }; return { badge: document.querySelector('.filter-total-badge')?.textContent, tabCount: !!document.querySelector('.library-tab-count'), groupCount: !!document.querySelector('.group-count'), counts: document.querySelectorAll('.filter-count').length, chips: chips.length, quicks: quicks.length, flow: chips.concat(quicks).every(vis), maxChipW: Math.max(...chips.map((c) => c.getBoundingClientRect().width)), bodyH: Math.round(document.querySelector('.filter-body').getBoundingClientRect().height), clearHidden: document.querySelector('.filter-clear')?.hidden }; })()`);
  const total = await ev("document.querySelectorAll('.plugin-card').length");
  check('filter_single_count_and_compact_chips', filterBase.badge === total + ' 项' && !filterBase.tabCount && !filterBase.groupCount && filterBase.counts === 0 && filterBase.chips >= 4 && filterBase.quicks >= 4 && filterBase.flow && filterBase.maxChipW < 220 && filterBase.clearHidden, filterBase);
  await shot('installed-filter-open-390');
  const fx = await ev(`(async () => { const wait = (ms) => new Promise((r) => setTimeout(r, ms)); const det = document.querySelector('.filter-options'); const page = document.querySelector('#content .page'); const panel = document.querySelector('.filter-panel'); const badge = document.querySelector('.filter-total-badge'); const all = document.querySelectorAll('.plugin-card:not([hidden])').length; const chip = [...document.querySelectorAll('.filter-chip')].find((b) => b.dataset.section !== 'all'); chip.click(); await wait(200); const filtered = document.querySelectorAll('.plugin-card:not([hidden])').length; const badgeAfter = badge.textContent; const same = document.querySelector('#content .page') === page && document.querySelector('.filter-panel') === panel && document.querySelector('.filter-options') === det; const clear = document.querySelector('.filter-clear'); const clearShown = !clear.hidden; clear.click(); await wait(200); const restored = document.querySelectorAll('.plugin-card:not([hidden])').length; return { all, filtered, badgeAfter, same, clearShown, restored, badgeRestored: badge.textContent, clearHidden: clear.hidden, open: det.open }; })()`);
  check('filter_in_place_single_count_updates', fx.filtered > 0 && fx.filtered < fx.all && fx.restored === fx.all && fx.badgeAfter === fx.filtered + ' 项' && fx.badgeRestored === fx.all + ' 项' && fx.same && fx.clearShown && fx.clearHidden && fx.open, fx);

  await nav('settings'); await sleep(350);
  const mini = await ev(`(async () => {
    const dock = document.querySelector('.nav-dock'), pill = document.querySelector('#dock-indicator');
    const box = () => { const r = pill.getBoundingClientRect(), d = dock.getBoundingClientRect(), a = document.querySelector('.nav-item.active').getBoundingClientRect(); return { pl: r.left, pr: r.right, pt: r.top, pb: r.bottom, dl: d.left, dr: d.right, dt: d.top, db: d.bottom, al: a.left, ar: a.right, at: a.top, ab: a.bottom }; };
    window.scrollTo(0, 500); const samples = []; for (let i = 0; i < 12; i++) { await new Promise((r) => setTimeout(r, 35)); samples.push(box()); } await new Promise((r) => setTimeout(r, 250)); samples.push(box());
    const bad = samples.filter((s) => s.pl < s.al - 0.8 || s.pr > s.ar + 0.8 || s.pt < s.at - 0.8 || s.pb > s.ab + 0.8 || s.pl < s.dl - 0.8 || s.pr > s.dr + 0.8 || s.pt < s.dt - 0.8 || s.pb > s.db + 0.8);
    return { mini: dock.hasAttribute('data-mini'), last: samples[samples.length - 1], bad: bad.length, transition: getComputedStyle(pill).transitionProperty };
  })()`);
  check('dock_mini_pill_never_overshoots', mini.mini && mini.bad === 0 && mini.transition === 'transform', mini);

  await nav('home'); await sleep(300);
  const jump = await ev(`(async () => {
    const pill = document.querySelector('#dock-indicator'); const start = pill.getBoundingClientRect(); const startL = start.left, startR = start.right;
    document.querySelector('.nav-item[data-tab=settings]').click();
    const frames = []; const t0 = performance.now();
    for (let i = 0; i < 26; i++) { await new Promise((r) => requestAnimationFrame(r)); const pr = pill.getBoundingClientRect(); frames.push({ t: performance.now() - t0, l: pr.left, r: pr.right }); }
    await new Promise((r) => setTimeout(r, 400)); const pr = pill.getBoundingClientRect(), ar = document.querySelector('.nav-item.active').getBoundingClientRect();
    const finalL = pr.left;
    const overshoot = Math.max(...frames.map((f) => f.l)) > finalL + 0.8;
    const backward = frames.some((f, i) => i > 0 && f.l < frames[i - 1].l - 0.8);
    const contained = frames.every((f) => f.l >= Math.min(startL, finalL) - 0.8 && f.r <= Math.max(startR, pr.right) + 0.8);
    const gaps = frames.slice(1).map((f, i) => f.t - frames[i].t);
    return { tab: document.body.dataset.tab, overshoot, backward, contained, final: { pl: pr.left, pr: pr.right, al: ar.left, ar: ar.right }, n: frames.length, maxFrameGap: +Math.max(...gaps).toFixed(1), medianFrameGap: +gaps.slice().sort((a, b) => a - b)[Math.floor(gaps.length / 2)].toFixed(1) };
  })()`);
  check('dock_far_jump_smooth_no_overshoot', jump.tab === 'settings' && !jump.overshoot && !jump.backward && jump.contained && jump.final.pl >= jump.final.al && jump.final.pr <= jump.final.ar, jump);

  await nav('home'); await sleep(300);
  const dragRes = await ev(`(async () => {
    const dock = document.querySelector('.nav-dock'); const items = [...dock.querySelectorAll('.nav-item')]; const r = items[0].getBoundingClientRect(), r4 = items[4].getBoundingClientRect();
    const fire = (type, x, y) => { const t = type === 'pointerdown' ? items[0] : window; return t.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 9, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); };
    fire('pointerdown', r.left + r.width / 2, r.top + r.height / 2); await new Promise((r) => setTimeout(r, 230));
    for (let i = 1; i <= 8; i++) { await new Promise((r) => setTimeout(r, 16)); fire('pointermove', r.left + r.width / 2 + (r4.left - r.left) * i / 8, r.top + r.height / 2); }
    const midPill = document.querySelector('#dock-indicator').getBoundingClientRect().width;
    fire('pointerup', r4.left + r4.width / 2, r4.top + r4.height / 2); await new Promise((r) => setTimeout(r, 700));
    const pr = document.querySelector('#dock-indicator').getBoundingClientRect(), ar = document.querySelector('.nav-item.active').getBoundingClientRect();
    return { tab: document.body.dataset.tab, midPill: Math.round(midPill), pillW: Math.round(pr.width), activeW: Math.round(ar.width), centered: Math.abs((pr.left + pr.right) / 2 - (ar.left + ar.right) / 2) < 2.5, inside: pr.left >= ar.left && pr.right <= ar.right, peekShown: document.querySelector('#dock-peek').classList.contains('show') };
  })()`);
  check('dock_drag_switches_and_pill_centered', dragRes.tab === 'settings' && dragRes.centered && dragRes.inside && !dragRes.peekShown, dragRes);

  for (const tab of ['memory', 'jobs', 'appearance', 'logs', 'available', 'updates', 'recovery', 'config', 'audit', 'backups', 'migrate', 'oai', 'ambient']) {
    await nav(tab, 'light', 1300); await sleep(300);
    const info = await ev("({ tab: document.body.dataset.tab, over: document.documentElement.scrollWidth - innerWidth, drawer: !!document.querySelector('#nav-drawer'), root: !!document.querySelector('#content .page') })");
    check('page_' + tab, info.tab === tab && info.over <= 1 && !info.drawer && info.root, info);
  }
  await ev("document.querySelector('#btn-help').click()"); await sleep(500);
  const help = await ev("({ open: document.querySelector('#sheet').classList.contains('open'), hasSearch: !!document.querySelector('#sheet [data-help-search]'), close: !!document.querySelector('#sheet-close') })");
  check('help_sheet_still_works', help.open && help.hasSearch && help.close, help);
  await ev("document.querySelector('#sheet-close').click()"); await sleep(400);

  await nav('home'); await sleep(300);
  await ev("document.querySelector('#btn-palette').click()"); await sleep(300);
  await ev("(() => { const i = document.querySelector('#palette-input'); i.value = '刷新'; i.dispatchEvent(new Event('input', { bubbles: true })); })()"); await sleep(200);
  const pal = await ev("({ open: document.querySelector('#palette').classList.contains('open'), items: [...document.querySelectorAll('.palette-item b')].map((x) => x.textContent).slice(0, 5), sm: document.querySelector('.app-shell').inert })");
  await ev("document.querySelector('#palette-close').click()"); await sleep(250);
  const palClosed = await ev("({ open: document.querySelector('#palette').classList.contains('open'), inert: document.querySelector('.app-shell').inert })");
  check('palette_search_and_close', pal.open && pal.items.length > 0 && pal.sm === true && !palClosed.open && palClosed.inert === false, { pal, palClosed });

  await nav('home', 'dark'); await sleep(300); await shot('home-dark-390');
  await viewport(1280, 900, false, false); await nav('installed'); await sleep(450);
  const desk = await ev(`(() => { const dock = document.querySelector('.nav-dock'), side = getComputedStyle(dock); const active = document.querySelector('.nav-item.active'); const a = getComputedStyle(active); return { over: document.documentElement.scrollWidth - innerWidth, dockPos: side.position, dockW: Math.round(dock.getBoundingClientRect().width), activeBg: a.backgroundColor, pillDisplay: getComputedStyle(document.querySelector('#dock-indicator')).display }; })()`);
  check('desktop_rail_clean', desk.over <= 1 && desk.dockPos === 'fixed' && desk.dockW < 280 && desk.activeBg !== 'rgba(0, 0, 0, 0)' && desk.pillDisplay === 'none', desk);
  await shot('installed-desktop-1280');

  check('runtime_zero_js_errors', jsErr.length === 0, jsErr.slice(0, 5));
} catch (e) {
  check('script_completed', false, String(e.stack || e).slice(0, 700));
}
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed: failed.map(([k]) => k), results };
if (outJson) fs.writeFileSync(outJson, JSON.stringify(payload, null, 2) + '\n');
console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed: payload.failed }));
try { await send('Browser.close'); } catch {}
ws.close(); await sleep(80); chrome.kill(); try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
process.exit(failed.length ? 1 : 0);
