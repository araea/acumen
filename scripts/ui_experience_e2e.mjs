#!/usr/bin/env node
// 知微 3.17「石墨 · 纸感」控制台体验验收：
// 首页完整首屏与头像安全区、图标底板对比度、纯图标 Dock 与滑动提示、
// 纸感主题/风格/点缀色/阅读配置与持久化、旧主题迁移、响应式、零溢出、零 JS 异常与性能采样。
// 用法：node ui_experience_e2e.mjs <console-url> [out.json] [shots-dir]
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
const rawToken = new URL(url).searchParams.get('t') || '';
const token = rawToken || '';
const base = origin + '/?t=' + encodeURIComponent(token);
const sep = base.includes('?') ? '&' : '?';
const port = 9640 + (process.pid % 150);
const profile = '/data/data/com.termux/files/usr/tmp/ac317-exp-' + process.pid;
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
  if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 360));
  return r.result.value;
}
async function waitFor(expression, timeout = 12000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(80); }
  return false;
}
async function viewport(width, height, mobile = width < 760, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid);
}
async function go(tab, theme = 'light', wait = 1300, w = 390, h = 844, mobile = w < 760) {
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
const metrics = {};
function check(name, ok, detail = '') { results[name] = { ok: !!ok, detail: String(detail).slice(0, 300) }; if (!ok) console.error('FAIL', name, detail); }
const ICON_AUDIT_FN = `(root) => {
  const parse = (c) => { const m = String(c).match(/\\d+(?:\\.\\d+)?/g); if (!m) return null; const v = m.slice(0,3).map(Number); return v.length === 3 ? v : null; };
  const lum = (rgb) => { const v = rgb.map(x => { x/=255; return x <= .04045 ? x/12.92 : Math.pow((x+.055)/1.055, 2.4); }); return .2126*v[0]+.7152*v[1]+.0722*v[2]; };
  const cr = (a, b) => { const A = parse(a), B = parse(b); if (!A || !B) return 0; const l1 = lum(A), l2 = lum(B); return (Math.max(l1,l2)+.05)/(Math.min(l1,l2)+.05); };
  const bad = [];
  document.querySelectorAll((root || '') + ' .task-icon, ' + (root || '') + ' .group-glyph').forEach((el) => {
    if (!el.offsetParent && getComputedStyle(el).position !== 'fixed') return;
    const cs = getComputedStyle(el);
    const ratio = cr(cs.color, cs.backgroundColor);
    if (ratio < 4.5) bad.push({ cls: el.className, color: cs.color, bg: cs.backgroundColor, ratio: +ratio.toFixed(2) });
  });
  return bad;
}`;
try {
  // ---------- 1. 首页：一屏完整、头像不裁切、图标对比 ----------
  await go('home', 'light', 1700, 390, 844, true);
  const home = await ev(`(() => {
    const hero = document.querySelector('.home-hero'), hr = hero.getBoundingClientRect();
    const art = document.querySelector('.hero-art'), ar = art.getBoundingClientRect();
    const svg = art.querySelector('svg');
    const parts = [...svg.querySelectorAll('path,circle,ellipse,rect')].map(e => e.getBoundingClientRect());
    const minL = Math.min(...parts.map(r => r.left)), maxR = Math.max(...parts.map(r => r.right));
    const maxB = Math.max(...parts.map(r => r.bottom)), minT = Math.min(...parts.map(r => r.top));
    const quick = document.querySelector('.home-quick').getBoundingClientRect();
    const rows = [...document.querySelectorAll('.home-list .task-row')];
    const visibleRows = rows.filter(r => r.getBoundingClientRect().bottom <= innerHeight - 74).length;
    const title = document.querySelector('.hero-title'), sub = document.querySelector('.hero-sub');
    const cr = (a, b) => { const p = c => { const s=String(c); const cm=s.match(/color\\(srgb\\s+([\\d.]+)\\s+([\\d.]+)\\s+([\\d.]+)/); if(cm) return cm.slice(1,4).map(Number).map(v=>v*255); const m=s.match(/\\d+(?:\\.\\d+)?/g); return m ? m.slice(0,3).map(Number) : [0,0,0]; }; const lum = v => { v = v.map(x => { x/=255; return x <= .04045 ? x/12.92 : Math.pow((x+.055)/1.055, 2.4); }); return .2126*v[0]+.7152*v[1]+.0722*v[2]; }; const l1=lum(p(a)), l2=lum(p(b)); return (Math.max(l1,l2)+.05)/(Math.min(l1,l2)+.05); };
    const probe = document.createElement('span'); probe.style.display = 'none'; document.body.appendChild(probe);
    const cssColor = (name) => { probe.style.color = 'var(' + name + ')'; return getComputedStyle(probe).color; };
    const bgPlate = cssColor('--zw-plate');
    const bgTint = cssColor('--md-sys-color-primary-container');
    probe.remove();
    const minCr = (fg) => Math.min(cr(fg, bgPlate), cr(fg, bgTint));
    const iconBad = (${ICON_AUDIT_FN})(null);
    return { hero: !!hero, title: title.textContent, metrics: document.querySelectorAll('.hero-metric').length,
      quick: document.querySelectorAll('.quick-tile').length, accounts: document.querySelectorAll('.account-row').length, logRows: document.querySelectorAll('.home-log-row').length,
      heroBottom: Math.round(hr.bottom), quickTop: Math.round(quick.top), quickBottom: Math.round(quick.bottom), visibleRows,
      artInside: minL >= hr.left + 1 && maxR <= hr.right - 1 && minT >= hr.top + 1 && maxB <= hr.bottom - 1,
      artRightGap: Math.round(hr.right - maxR), artSize: { w: Math.round(ar.width), h: Math.round(ar.height) },
      titleContrast: +minCr(getComputedStyle(title).color).toFixed(2), subContrast: +minCr(getComputedStyle(sub).color).toFixed(2),
      overflow: document.documentElement.scrollWidth - innerWidth, iconBad, pageH: document.documentElement.scrollHeight,
      topBadgesHidden: getComputedStyle(document.querySelector('.top-badges')).display === 'none' };
  })()`);
  check('home_above_fold_complete', home.hero && home.title.length > 0 && home.metrics === 3 && home.quick === 4 && home.accounts >= 1 && home.logRows >= 1 && home.heroBottom <= 430 && home.visibleRows >= 2 && home.overflow <= 1 && home.topBadgesHidden, JSON.stringify(home));
  check('home_avatar_not_clipped', home.artInside && home.artRightGap >= 4 && home.artSize.w >= 84 && home.artSize.w <= 150, JSON.stringify(home));
  check('home_hero_contrast', home.titleContrast >= 4.5 && home.subContrast >= 4.5, JSON.stringify({ title: home.titleContrast, sub: home.subContrast }));
  check('home_icon_plates_contrast', home.iconBad.length === 0, JSON.stringify(home.iconBad));
  const brandDot = await ev(`(() => { const row=document.querySelector('.brand-status-row'), text=document.querySelector('.brand-text'), dot=document.querySelector('#conn-dot'); if(!row||!dot) return {skip:true}; const rr=row.getBoundingClientRect(), tr=text.getBoundingClientRect(), dr=dot.getBoundingClientRect(), cs=getComputedStyle(dot); const haloLeft=dr.left-3, haloRight=dr.right+3; return { skip:false, haloLeft:+haloLeft.toFixed(2), haloRight:+haloRight.toFixed(2), rowLeft:+rr.left.toFixed(2), textLeft:+tr.left.toFixed(2), textRight:+tr.right.toFixed(2), rowOverflow:getComputedStyle(row).overflow, textOverflow:getComputedStyle(text).overflow, dotW:dr.width, state: dot.dataset.state || '', haloVisible: cs.boxShadow !== 'none', haloInRow: haloLeft >= rr.left - 0.01 && haloRight <= rr.right + 0.01, haloInText: haloLeft >= tr.left - 0.01 && haloRight <= tr.right + 0.01 }; })()`);
  check('brand_status_halo_not_clipped', brandDot.skip || (brandDot.haloInRow && brandDot.haloInText && brandDot.dotW >= 6 && (brandDot.state !== 'online' || brandDot.haloVisible)), JSON.stringify(brandDot));

  const perfHome = await ev(`(() => {
    const nav = performance.getEntriesByType('navigation')[0] || {};
    const res = performance.getEntriesByType('resource') || [];
    const t = performance.now();
    return { readyNow: Math.round(t), dcl: Math.round(nav.domContentLoadedEventEnd || 0), load: Math.round(nav.loadEventEnd || 0),
      requests: res.length + 1, transferKb: Math.round((res.reduce((n, r) => n + (r.transferSize || 0), 0) + (nav.transferSize || 0)) / 1024),
      themeLoaded: res.some(r => /theme\\.js/.test(r.name)), domNodes: document.querySelectorAll('*').length };
  })()`);
  metrics.home = perfHome;
  await shot('17-home-light');
  await ev('window.scrollTo(0, 380)'); await sleep(260);
  const scrolled = await ev(`({ attr: document.querySelector('#topbar').hasAttribute('data-scrolled'), titleOpacity: getComputedStyle(document.querySelector('#topbar-title')).opacity, brandCollapsed: getComputedStyle(document.querySelector('.brand-text')).maxWidth === '0px', mini: document.querySelector('.nav-dock').hasAttribute('data-mini') })`);
  await ev('window.scrollTo(0, 0)'); await sleep(160);
  check('topbar_scroll_collapses_brand', scrolled.attr && scrolled.titleOpacity === '1' && scrolled.mini, JSON.stringify(scrolled));

  // ---------- 2. Dock：纯图标、等宽、居中指示器、滑动上方提示 ----------
  const dock = await ev(`(() => {
    const nav = document.querySelector('.nav-dock'), pill = document.querySelector('#dock-indicator'), active = document.querySelector('.nav-item.active');
    const items = [...nav.querySelectorAll('.nav-item')], widths = items.map(i => +i.getBoundingClientRect().width.toFixed(1));
    const nr = nav.getBoundingClientRect(), pr = pill.getBoundingClientRect(), ar = active.getBoundingClientRect();
    const icon = active.querySelector('.nav-icon'), ir = icon.getBoundingClientRect();
    const labels = [...nav.querySelectorAll('.nav-label')].map(l => { const r = l.getBoundingClientRect(); return { w: r.width, h: r.height, clip: getComputedStyle(l).clipPath, pos: getComputedStyle(l).position }; });
    const cs = getComputedStyle(icon);
    const cr = (a, b) => { const p = c => { const s=String(c); const cm=s.match(/color\\(srgb\\s+([\\d.]+)\\s+([\\d.]+)\\s+([\\d.]+)/); if(cm) return cm.slice(1,4).map(Number).map(v=>v*255); const m=s.match(/\\d+(?:\\.\\d+)?/g); return m ? m.slice(0,3).map(Number) : [0,0,0]; }; const lum = v => { v = v.map(x => { x/=255; return x <= .04045 ? x/12.92 : Math.pow((x+.055)/1.055, 2.4); }); return .2126*v[0]+.7152*v[1]+.0722*v[2]; }; const l1=lum(p(a)), l2=lum(p(b)); return (Math.max(l1,l2)+.05)/(Math.min(l1,l2)+.05); };
    const pillBg = getComputedStyle(pill).backgroundColor;
    return { count: items.length, equal: Math.max(...widths) - Math.min(...widths) <= 1,
      iconCenterGap: Math.max(Math.abs((pr.left + pr.width/2) - (ir.left + ir.width/2)), Math.abs((pr.top + pr.height/2) - (ir.top + ir.height/2))),
      pill: { w: Math.round(pr.width), h: Math.round(pr.height) }, pillInside: pr.left >= nr.left && pr.right <= nr.right && pr.top >= nr.top && pr.bottom <= nr.bottom,
      labelsHidden: labels.every(l => (l.w <= 1 && l.h <= 1) || (l.pos === 'absolute' && /inset\\(50%\\)/.test(l.clip))),
      ariaNames: items.map(i => i.getAttribute('aria-label')).join(','),
      activeContrast: +cr(cs.color, pillBg).toFixed(2), navRect: { left: nr.left, right: nr.right, top: nr.top, bottom: nr.bottom },
      itemsInViewport: items.every(i => { const r = i.getBoundingClientRect(); return r.width >= 44 && r.height >= 44 && r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight; }) };
  })()`);
  check('dock_icons_only_equal', dock.count === 5 && dock.equal && dock.iconCenterGap < 2.5 && dock.pill.w >= 40 && dock.pill.w <= 54 && dock.pill.h >= 36 && dock.pill.h <= 44 && dock.pillInside && dock.labelsHidden && dock.ariaNames === '首页,功能,记忆,任务,设置' && dock.activeContrast >= 4.5 && dock.itemsInViewport, JSON.stringify(dock));
  await ev('window.scrollTo(0, 0)'); await sleep(120);
  const scrub = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    const items = [...document.querySelectorAll('.nav-item')];
    const a = items[0], b = items[3];
    const ar = a.getBoundingClientRect(), br = b.getBoundingClientRect();
    const x0 = ar.left + ar.width/2, y0 = ar.top + ar.height/2, x1 = br.left + br.width/2;
    const fire = (type, x, y) => document.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 9, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true }));
    a.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, clientX: x0, clientY: y0, pointerId: 9, pointerType: 'touch', button: 0, buttons: 1, isPrimary: true }));
    for (let i = 1; i <= 8; i++) { await wait(16); fire('pointermove', x0 + (x1 - x0) * (i / 8), y0); }
    await wait(40);
    const peek = document.querySelector('#dock-peek'), pr = peek.getBoundingClientRect(), nr = document.querySelector('.nav-dock').getBoundingClientRect();
    const labels = [...document.querySelectorAll('.nav-label')].map(l => l.getBoundingClientRect().width);
    const mid = { scrubbing: document.querySelector('.nav-dock').classList.contains('nav-dragging'), peekShow: peek.classList.contains('show'),
      peekText: (peek.querySelector('b') || {}).textContent || '', peekAbove: pr.bottom <= nr.top - 4, peekInView: pr.left >= 0 && pr.right <= innerWidth,
      peekIcon: (peek.querySelector('use') || {}).getAttribute ? peek.querySelector('use').getAttribute('href') : '', target: (document.querySelector('.nav-item.active') || {}).dataset?.tab || '',
      labelsStillHidden: labels.every(w => w <= 1) };
    fire('pointerup', x1, y0);
    return mid;
  })()`);
  await waitFor("document.body.dataset.tab==='jobs' && !document.querySelector('#dock-peek').classList.contains('show') && !document.querySelector('.nav-dock').classList.contains('nav-dragging')", 3000);
  await sleep(620);
  const scrubAfter = await ev(`(() => { const nav=document.querySelector('.nav-dock'), pill=document.querySelector('#dock-indicator'), active=document.querySelector('.nav-item.active'); const ir=active.querySelector('.nav-icon').getBoundingClientRect(), pr=pill.getBoundingClientRect(); return { tab: document.body.dataset.tab, peek: document.querySelector('#dock-peek').classList.contains('show'), gap: Math.max(Math.abs((pr.left+pr.width/2)-(ir.left+ir.width/2)), Math.abs((pr.top+pr.height/2)-(ir.top+ir.height/2))), leave: document.querySelectorAll('.page-leave-layer').length }; })()`);
  check('dock_scrub_peek_and_switch', scrub.scrubbing && scrub.peekShow && scrub.peekText === '任务' && scrub.peekAbove && scrub.peekInView && scrub.peekIcon === '#i-clock' && scrub.target === 'jobs' && scrub.labelsStillHidden && scrubAfter.tab === 'jobs' && !scrubAfter.peek && scrubAfter.gap < 2.5 && scrubAfter.leave === 0, JSON.stringify({ scrub, scrubAfter }));

  // ---------- 3. 外观：纸感主题、风格、点缀色、阅读、首帧与持久化 ----------
  const themeResourceOnHome = metrics.home.themeLoaded;
  await go('appearance', 'light', 1700);
  await waitFor('!!window.ZwTheme', 5000);
  const app0 = await ev(`({ paper: document.documentElement.dataset.paper, style: document.documentElement.dataset.style, theme: document.documentElement.dataset.theme,
    bg: getComputedStyle(document.body).backgroundColor, primary: getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary').trim(),
    sheet: !!document.querySelector('#zw-theme'), summary: document.querySelector('#appearance-summary')?.textContent || '',
    papers: document.querySelectorAll('.paper-card').length, variants: document.querySelectorAll('.variant').length, swatches: document.querySelectorAll('.swatch').length,
    settings: document.querySelectorAll('#appearance .appearance-setting').length, advancedOpen: document.querySelector('.appearance-more')?.open,
    engine: !!window.ZwTheme, themeJsKb: Math.round(((performance.getEntriesByType('resource').find(r => /theme\\.js/.test(r.name)) || {}).transferSize || 0) / 1024),
    overflow: document.documentElement.scrollWidth - innerWidth })`);
  check('appearance_default_graphite_paper', !themeResourceOnHome && app0.paper === 'white' && app0.style === 'tonal' && app0.theme === 'light' && app0.bg === 'rgb(243, 241, 236)' && app0.primary === '#4b525b' && !app0.sheet && app0.papers === 3 && app0.variants === 3 && app0.swatches === 5 && app0.engine && app0.themeJsKb > 0 && app0.themeJsKb <= 24 && app0.overflow <= 1 && app0.summary.includes('白纸') && app0.summary.includes('石墨') && app0.summary.includes('柔和'), JSON.stringify(app0));
  await shot('17-appearance-light');
  // 切米黄纸
  await ev(`(() => { const i = document.querySelector('#appearance input[name=paper][value=cream]'); i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); })()`); await sleep(700);
  const app1 = await ev(`({ paper: document.documentElement.dataset.paper, bg: getComputedStyle(document.body).backgroundColor, sheet: !!document.querySelector('#zw-theme'), summary: document.querySelector('#appearance-summary')?.textContent || '', stored: JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}').prefs })`);
  check('appearance_cream_paper', app1.paper === 'cream' && app1.bg === 'rgb(242, 233, 212)' && app1.sheet && app1.summary.includes('米黄') && app1.stored?.paper === 'cream', JSON.stringify(app1));
  // 原色 + 靛青
  await ev(`(() => { const i = document.querySelector('#appearance input[name=variant][value=fidelity]'); i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); })()`); await sleep(600);
  await ev(`(() => { const i = document.querySelector('#appearance input[name=seed][value="#4353a8"]'); i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); })()`); await sleep(700);
  const app2 = await ev(`(() => { const root = getComputedStyle(document.documentElement); const p = root.getPropertyValue('--md-sys-color-primary').trim(), plate = root.getPropertyValue('--md-sys-color-surface-container-lowest').trim(); return { style: document.documentElement.dataset.style, primary: p, plate, stored: JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}').prefs, summary: document.querySelector('#appearance-summary')?.textContent || '' }; })()`);
  check('appearance_style_and_accent', app2.style === 'fidelity' && app2.primary !== '#4b525b' && app2.stored?.seed === '#4353a8' && app2.stored?.variant === 'fidelity' && app2.summary.includes('靛青') && app2.summary.includes('原色'), JSON.stringify(app2));
  await shot('17-appearance-cream-indigo');
  // 深色 + 字号大 + 增强对比度 + 行距舒展 + 版心宽
  for (const [name, value] of [['mode', 'dark'], ['scale', '1.125']]) {
    await ev(`(() => { const i = document.querySelector('#appearance input[name="${name}"][value="${value}"]'); if (!i) return false; i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); return true; })()`); await sleep(520);
  }
  await ev(`(async () => { const d = document.querySelector('.appearance-more'); d.open = true; const wait = (ms) => new Promise(r => setTimeout(r, ms)); for (const [name, value] of [['contrast','high'],['reading-line','relaxed'],['reading-width','wide']]) { const i = document.querySelector('#appearance input[name="' + name + '"][value="' + value + '"]'); if (i) { i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); } await wait(420); } })()`); await sleep(500);
  const app3 = await ev(`({ theme: document.documentElement.dataset.theme, contrast: document.documentElement.dataset.contrast, fs: document.documentElement.style.fontSize, max: getComputedStyle(document.documentElement).getPropertyValue('--zw-content-max').trim(), line: getComputedStyle(document.body).lineHeight, overflow: document.documentElement.scrollWidth - innerWidth, stored: JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}') })`);
  check('appearance_reading_controls', app3.theme === 'dark' && app3.contrast === 'high' && app3.fs === '112.5%' && app3.max === '1340px' && parseFloat(app3.line) >= 28 && app3.overflow <= 1 && app3.stored.prefs?.mode === 'dark' && app3.stored.reading?.line === 'relaxed' && app3.stored.reading?.width === 'wide', JSON.stringify(app3));
  await shot('17-appearance-dark-advanced');
  // 刷新持久化：去掉 theme 查询，靠本机 mode 复现深色
  await send('Page.navigate', { url: base + sep + 'tab=appearance' }, sid); await sleep(1300);
  const persisted = await ev(`({ theme: document.documentElement.dataset.theme, sheet: !!document.querySelector('#zw-theme'), fs: document.documentElement.style.fontSize, paper: document.documentElement.dataset.paper, style: document.documentElement.dataset.style, primary: getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary').trim(), summary: document.querySelector('#appearance-summary')?.textContent || '' })`);
  check('appearance_persists_reload', persisted.theme === 'dark' && persisted.sheet && persisted.fs === '112.5%' && persisted.paper === 'cream' && persisted.style === 'fidelity' && persisted.summary.includes('米黄') && persisted.summary.includes('靛青'), JSON.stringify(persisted));
  // 恢复默认
  await ev(`document.querySelector('[data-action="appearance-reset"]').click()`); await sleep(1000);
  const reset = await ev(`({ theme: document.documentElement.dataset.theme, sheet: !!document.querySelector('#zw-theme'), fs: document.documentElement.style.fontSize || '', paper: document.documentElement.dataset.paper, style: document.documentElement.dataset.style, primary: getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary').trim(), stored: JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}') })`);
  check('appearance_reset_default', reset.sheet === false && reset.fs === '' && reset.paper === 'white' && reset.style === 'tonal' && reset.primary === '#4b525b' && reset.stored.prefs?.seed === '#4b5563' && reset.stored.prefs?.paper === 'white' && reset.stored.scale === 1, JSON.stringify(reset));
  // 旧版默认缓存迁移
  await ev(`(() => { localStorage.setItem('acumen.appearance.v1', JSON.stringify({ prefs: { seed: '#5346c7', variant: 'fidelity', mode: 'light', contrast: 'system' }, engine: 3, css: ':root:root{--md-sys-color-primary:#000}' })); return true; })()`);
  await send('Page.navigate', { url: base + sep + 'tab=appearance' }, sid); await sleep(1300);
  const migrated = await ev(`({ paper: document.documentElement.dataset.paper, style: document.documentElement.dataset.style, primary: getComputedStyle(document.documentElement).getPropertyValue('--md-sys-color-primary').trim(), sheetCss: (document.querySelector('#zw-theme')?.textContent || '').includes('#000') })`);
  check('legacy_appearance_migrated', migrated.paper === 'white' && migrated.style === 'tonal' && migrated.primary === '#4b525b' && !migrated.sheetCss, JSON.stringify(migrated));

  // ---------- 4. 其余页面：无溢出、图标对比、Dock 几何、减动效 ----------
  for (const [w, h, mobile, label] of [[360, 780, true, '360'], [390, 844, true, '390'], [1280, 900, false, 'desktop']]) {
    for (const theme of ['light', 'dark']) {
      for (const tab of ['home', 'installed', 'memory', 'jobs', 'settings', 'appearance', 'logs', 'config', 'recovery']) {
        await go(tab, theme, tab === 'appearance' ? 1300 : 1000, w, h, mobile);
        const info = await ev(`(() => { const d = document.querySelector('.nav-dock').getBoundingClientRect(); const bad = (${ICON_AUDIT_FN})(null); return { overflow: document.documentElement.scrollWidth - innerWidth, dock: { visible: getComputedStyle(document.querySelector('.nav-dock')).visibility !== 'hidden', left: d.left, right: d.right, top: d.top, bottom: d.bottom }, iconBad: bad, boot: document.body.dataset.boot }; })()`);
        if (info.overflow > 1 || (mobile && (info.dock.left < -1 || info.dock.right > w + 1 || info.dock.bottom > h + 1)) || !info.dock.visible || info.iconBad.length) check(`layout_${label}_${theme}_${tab}`, false, JSON.stringify(info));
        if (label === 'desktop' && tab === 'home') {
          const desk = await ev(`({ brand: !!document.querySelector('.top-bar .brand') && document.querySelector('.top-bar .brand').getBoundingClientRect().width > 80, side: document.querySelector('.nav-dock').getBoundingClientRect().width, hero: !!document.querySelector('.home-hero'), art: (() => { const h=document.querySelector('.home-hero').getBoundingClientRect(), p=[...document.querySelectorAll('.hero-art svg path, .hero-art svg circle, .hero-art svg ellipse, .hero-art svg rect')].map(e=>e.getBoundingClientRect()); return p.every(r => r.left >= h.left && r.right <= h.right && r.top >= h.top && r.bottom <= h.bottom); })(), cols: getComputedStyle(document.querySelector('.home-columns')).gridTemplateColumns.split(' ').length })`);
          check('desktop_layout', desk.brand && desk.side >= 200 && desk.hero && desk.art && desk.cols >= 2, JSON.stringify(desk));
          await shot('17-home-desktop');
        }
        if (label === 'desktop' && tab === 'appearance') await shot('17-appearance-desktop');
      }
    }
  }
  check('responsive_no_overflow', !Object.keys(results).some((k) => k.startsWith('layout_') && !results[k].ok), 'checked 3 widths × 2 themes × 9 pages');
  await go('installed', 'light', 1200, 390, 844, true);
  const iconAuditInstalled = await ev(`(${ICON_AUDIT_FN})(null)`);
  check('installed_skill_icons_contrast', iconAuditInstalled.length === 0, JSON.stringify(iconAuditInstalled));

  // 减少动态
  await go('home', 'light', 1000);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }, { name: 'prefers-reduced-motion', value: 'reduce' }] }, sid);
  await ev(`document.querySelector('.nav-item[data-tab="installed"]').click()`); await sleep(120);
  const reducedInfo = await ev(`(() => { const stage=document.querySelector('#content'); return { tab: document.body.dataset.tab, leave: document.querySelectorAll('.page-leave-layer').length, enter: stage.classList.contains('enter'), anim: getComputedStyle(stage).animationName, opacity: +getComputedStyle(stage).opacity }; })()`);
  check('reduced_motion_instant', reducedInfo.tab === 'installed' && reducedInfo.leave === 0 && !reducedInfo.enter && reducedInfo.anim === 'none' && reducedInfo.opacity === 1, JSON.stringify(reducedInfo));
  await send('Emulation.setEmulatedMedia', { features: [] }, sid);

  // 切页性能 / 主题切换耗时
  await go('home', 'light', 1100);
  const switchTiming = await ev(`(async () => { const t0 = performance.now(); document.querySelector('.nav-item[data-tab="memory"]').click(); await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))); await new Promise(r => setTimeout(r, 360)); const leave = document.querySelectorAll('.page-leave-layer').length; const stage=document.querySelector('#content'); return { ms: Math.round(performance.now() - t0), tab: document.body.dataset.tab, leave, enter: stage.classList.contains('enter'), anim: getComputedStyle(stage).animationName, opacity: +getComputedStyle(stage).opacity }; })()`);
  metrics.pageSwitch = switchTiming;
  check('page_switch_clean', switchTiming.tab === 'memory' && switchTiming.leave === 0 && !switchTiming.enter && switchTiming.anim === 'none' && switchTiming.opacity === 1, JSON.stringify(switchTiming));
  await go('appearance', 'light', 1300);
  const themeTiming = await ev(`(async () => { const t0 = performance.now(); const i = document.querySelector('#appearance input[name=paper][value=fog]'); i.checked = true; i.dispatchEvent(new Event('change', { bubbles: true })); await new Promise(r => setTimeout(r, 0)); const end = performance.now() + 1500; while (document.documentElement.dataset.paper !== 'fog' && performance.now() < end) await new Promise(r => setTimeout(r, 16)); return { ms: Math.round(performance.now() - t0), paper: document.documentElement.dataset.paper, sheet: !!document.querySelector('#zw-theme') }; })()`);
  metrics.themeSwitch = themeTiming;
  check('theme_switch_fast', themeTiming.paper === 'fog' && themeTiming.sheet && themeTiming.ms < 700, JSON.stringify(themeTiming));
  await ev(`document.querySelector('[data-action="appearance-reset"]').click()`); await sleep(900);

  // 设置工具入口、帮助与插件弹层冒烟
  await go('settings', 'light', 1300);
  await ev(`document.querySelector('[data-action="settings-tab"][data-stab="system"]')?.click()`); await sleep(300);
  const hub = await ev(`({ tiles: document.querySelectorAll('.hub-tile').length, hasLogs: !!document.querySelector('.hub-tile[data-to="logs"]'), hasBackups: !!document.querySelector('.hub-tile[data-to="backups"]'), menu: !!document.querySelector('#btn-menu'), drawer: !!document.querySelector('#nav-drawer') })`);
  check('settings_tool_hub', hub.tiles === 8 && hub.hasLogs && hub.hasBackups && !hub.menu && !hub.drawer, JSON.stringify(hub));
  await go('home', 'light', 1100);
  await ev(`document.querySelector('#btn-help').click()`); await sleep(500);
  const help = await ev(`({ open: document.querySelector('#sheet').classList.contains('open'), cmds: document.querySelectorAll('#help-results .help-cmd').length, overflow: document.documentElement.scrollWidth - innerWidth })`);
  check('help_sheet', help.open && help.cmds >= 1 && help.overflow <= 1, JSON.stringify(help));
  await ev(`document.querySelector('#sheet-close').click()`); await sleep(250);

  // 首页冷启动到完整渲染耗时（新开页面轮询 .home-hero）
  const perfStart = Date.now();
  await viewport(390, 844, true, false);
  await send('Page.navigate', { url: base + sep + 'tab=home&theme=light' }, sid);
  await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('.home-hero')", 6000);
  metrics.homeReadyMs = Date.now() - perfStart;
  check('home_ready_under_1s', metrics.homeReadyMs < 1000, metrics.homeReadyMs);

  check('zero_js_errors', jsErrors === 0 && consoleErrors === 0, `${jsErrors}/${consoleErrors}`);
} catch (error) {
  check('script_completed', false, error.message);
} finally {
  try { await send('Browser.close'); } catch {}
  ws.close(); await sleep(160); chrome.kill();
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
}
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed: failed.map(([k]) => k), results, metrics };
const text = JSON.stringify(payload, null, 2);
if (outJson) fs.writeFileSync(outJson, text + '\n');
console.log(text);
process.exit(failed.length ? 1 : 0);
