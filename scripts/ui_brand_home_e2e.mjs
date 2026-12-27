#!/usr/bin/env node
// 知微 6.8「Acumen A」品牌与回首页验收（真实 Chromium）：
// 左上角图标/名称点击回首页（移动顶栏 + 桌面侧栏刊头）、首页快照缓存与预热的同步响应、
// 弹层关闭、滚动回顶、键盘/ARIA、三档响应式与减少动效、零 JS 异常。
// 用法：node scripts/ui_brand_home_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_brand_home_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9660 + (process.pid % 90);
const profile = '/data/data/com.termux/files/usr/tmp/ac680-brand-' + process.pid;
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
let seq = 0; const pending = new Map(); let jsErrors = 0, consoleErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_EXCEPTION', JSON.stringify(msg.params.exceptionDetails).slice(0, 240)); }
  if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') consoleErrors++;
  if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); }
};
function send(method, params = {}, sessionId) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
async function ev(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 360));
  return r.result.value;
}
async function waitFor(expression, timeout = 10000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(70); }
  return false;
}
const sep = url.includes('?') ? '&' : '?';
async function viewport(w, h, mobile = w < 760, dark = false, reduced = false) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }, { name: 'prefers-reduced-motion', value: reduced ? 'reduce' : 'no-preference' }] }, sid);
}
async function go(tab, theme = 'light', w = 390, h = 844, opts = {}) {
  await viewport(w, h, w < 760, theme === 'dark', !!opts.reduced);
  await send('Page.navigate', { url: url + sep + 'tab=' + tab + '&theme=' + theme }, sid);
  await sleep(opts.wait ?? 1050);
  await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('#content .page')");
  await sleep(180);
}
async function shot(name) {
  if (!outDir) return;
  const r = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64'));
}
const results = {}; const metrics = {};
function check(name, ok, detail = '') { results[name] = { ok: !!ok, detail: String(detail).slice(0, 500) }; if (!ok) console.error('FAIL', name, detail); }
try {
  // ---------- 1. 品牌标识：新 Acumen A、语义按钮、尺寸与可读性 ----------
  await go('home', 'light', 390, 844);
  const brand = await ev(`(() => {
    const b = document.querySelector('#brand-home'); const br = b.getBoundingClientRect();
    const logo = b.querySelector('.brand-logo'); const lr = logo.getBoundingClientRect();
    const sym = document.querySelector('#i-logo');
    const shapes = sym ? [...sym.querySelectorAll('path,circle,rect')].map(e => e.tagName.toLowerCase()) : [];
    const paths = sym ? [...sym.querySelectorAll('path')].map(e => ({ d: e.getAttribute('d') || '', fill: e.getAttribute('fill') || '', stroke: e.getAttribute('stroke') || '' })) : [];
    const eye = paths.find(p => /M15\.2 34\.2/.test(p.d));
    const leaf = paths.find(p => /M34\.2 21/.test(p.d));
    const name = b.querySelector('.brand-name');
    const dot = document.querySelector('#conn-dot'); const cs = dot ? getComputedStyle(dot) : null;
    return { tag: b.tagName, label: b.getAttribute('aria-label'), title: b.getAttribute('title'), w: br.width, h: br.height,
      logoW: lr.width, logoH: lr.height, logoViewBox: logo.getAttribute('viewBox'), uses: logo.querySelector('use')?.getAttribute('href'),
      shapes, hasEye: !!eye, eyeStroke: eye?.stroke || '', leafGradient: /acumen-seed/.test((paths.find(p => /M34\.2 21/.test(p.d)) || leaf || {}).fill || ''),
      name: name?.textContent, nameW: name ? Math.round(name.getBoundingClientRect().width) : 0,
      dotState: dot?.dataset.state, dotHalo: cs?.boxShadow !== 'none', overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('brand_is_home_button_with_name_and_icon', brand.tag === 'BUTTON' && brand.label === '知微，回到首页' && brand.title === '回到首页' && brand.name === '知微' && brand.nameW > 10 && brand.w >= 44 && brand.h >= 44 && brand.overflow <= 1, JSON.stringify(brand));
  check('brand_new_zinc_emerald_eye_logo', brand.uses === '#i-logo' && brand.logoW >= 30 && brand.logoH >= 30 && brand.shapes.filter(x => x === 'path').length >= 2 && brand.hasEye && brand.eyeStroke === '#FAFAFA' && brand.leafGradient, JSON.stringify(brand));
  check('brand_status_dot_visible', brand.dotState === 'online' && brand.dotHalo, JSON.stringify(brand));
  await shot('brand-mobile-light');

  // ---------- 2. 点击图标/名称回首页（先记录首页节点以验证快照复用） ----------
  await ev("document.querySelector('#content .home-page').dataset.cacheMark = 'home-origin'");
  await ev("document.querySelector('.nav-item[data-tab=installed]').click()");
  await waitFor("document.body.dataset.tab === 'installed' && !!document.querySelector('#content .page[class*=installed]')");
  await sleep(380);
  const viaIcon = await ev(`(async () => {
    const t0 = performance.now();
    document.querySelector('#brand-home .brand-logo').dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
    const t1 = performance.now();
    const home = document.querySelector('#content .home-page');
    const res = { ms: +(t1 - t0).toFixed(2), tab: document.body.dataset.tab, home: !!home, mark: home?.dataset.cacheMark || '', active: document.querySelector('.nav-item.active')?.dataset.tab, pulse: document.querySelector('.brand-glyph').classList.contains('home-pulse'), url: location.search, search: !document.querySelector('.search-row').hidden };
    await new Promise(r => setTimeout(r, 620));
    res.pulseGone = !document.querySelector('.brand-glyph').classList.contains('home-pulse');
    return res;
  })()`);
  metrics.brandClickCachedMs = viaIcon.ms;
  check('brand_icon_click_returns_home', viaIcon.tab === 'home' && viaIcon.home && viaIcon.active === 'home' && !/tab=/.test(viaIcon.url) && viaIcon.search && viaIcon.pulse && viaIcon.pulseGone, JSON.stringify(viaIcon));
  check('brand_click_reuses_home_snapshot', viaIcon.mark === 'home-origin', JSON.stringify(viaIcon));
  check('brand_click_handler_fast', viaIcon.ms < 24, viaIcon.ms);

  await ev("document.querySelector('.nav-item[data-tab=jobs]').click()");
  await waitFor("document.body.dataset.tab === 'jobs'");
  await sleep(280);
  const viaName = await ev(`(async () => {
    const t0 = performance.now();
    document.querySelector('#brand-home .brand-name').click();
    const t1 = performance.now();
    return { ms: +(t1 - t0).toFixed(2), tab: document.body.dataset.tab, home: !!document.querySelector('#content .home-page'), active: document.querySelector('.nav-item.active')?.dataset.tab };
  })()`);
  check('brand_name_click_returns_home', viaName.tab === 'home' && viaName.home && viaName.active === 'home' && viaName.ms < 24, JSON.stringify(viaName));

  // 已在首页：回顶 + 再次按下反馈
  const homeAgain = await ev(`(async () => {
    window.scrollTo(0, 360); await new Promise(r => setTimeout(r, 140));
    const before = window.scrollY;
    document.querySelector('#brand-home').click();
    const pulse = document.querySelector('.brand-glyph').classList.contains('home-pulse');
    await new Promise(r => setTimeout(r, 700));
    return { before, after: window.scrollY, pulse, tab: document.body.dataset.tab };
  })()`);
  check('brand_home_again_scrolls_to_top', homeAgain.before >= 200 && homeAgain.after === 0 && homeAgain.pulse && homeAgain.tab === 'home', JSON.stringify(homeAgain));

  // ---------- 3. 弹层开放时点品牌：关闭弹层回首页 ----------
  await ev("document.querySelector('#btn-help').click()");
  await waitFor("document.querySelector('#sheet').classList.contains('open')");
  await sleep(320);
  const fromSheet = await ev(`(async () => { const before = !!document.querySelector('#sheet.open'); document.querySelector('#brand-home').click(); await new Promise(r => setTimeout(r, 520)); return { before, after: !!document.querySelector('#sheet.open'), tab: document.body.dataset.tab, url: location.search }; })()`);
  check('brand_closes_open_sheet_and_returns_home', fromSheet.before && !fromSheet.after && fromSheet.tab === 'home' && !/tab=/.test(fromSheet.url), JSON.stringify(fromSheet));

  // ---------- 4. 冷直达子页：空闲预热后点击仍为同步快照 ----------
  await go('installed', 'light', 390, 844, { wait: 1400 });
  await sleep(500);
  const cold = await ev(`(() => { const t0 = performance.now(); document.querySelector('#brand-home').click(); const t1 = performance.now(); return { ms: +(t1 - t0).toFixed(2), tab: document.body.dataset.tab, home: !!document.querySelector('#content .home-page'), url: location.search }; })()`);
  metrics.coldDeepLinkMs = cold.ms;
  check('brand_from_cold_deeplink_fast', cold.tab === 'home' && cold.home && cold.ms < 28, JSON.stringify(cold));

  // ---------- 5. 桌面：侧栏刊头品牌替换重复顶栏 Logo，顶栏显示页名 ----------
  await go('installed', 'light', 1280, 900);
  const desk = await ev(`(() => {
    const sb = document.querySelector('#side-brand-home'); const r = sb.getBoundingClientRect();
    const cs = getComputedStyle(sb); const tb = document.querySelector('#brand-home'); const title = document.querySelector('#topbar-title');
    const logo = sb.querySelector('.brand-logo').getBoundingClientRect(); const name = sb.querySelector('.side-brand-name').textContent;
    const tag = sb.querySelector('.side-brand-tag').textContent; const status = sb.querySelector('[data-host-status]').textContent;
    const dot = sb.querySelector('.conn-dot'); const dock = document.querySelector('.nav-dock').getBoundingClientRect();
    return { display: cs.display, x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height), dockW: Math.round(dock.width),
      logoW: logo.width, name, tag, status, dot: dot?.dataset.state, label: sb.getAttribute('aria-label'), title: title.textContent,
      topbarBrand: getComputedStyle(tb).display, titleOpacity: getComputedStyle(title).opacity, titleWeight: getComputedStyle(title).fontWeight,
      pseudo: getComputedStyle(document.querySelector('.nav-dock'), '::before').content, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('desktop_sidebar_brand_lockup', desk.display === 'flex' && desk.x >= 0 && desk.y <= 24 && desk.w >= 170 && desk.h >= 44 && desk.logoW >= 30 && desk.name === '知微' && desk.tag === 'ACUMEN' && desk.status.length > 0 && desk.dot === 'online' && desk.label === '知微，回到首页' && desk.overflow <= 1, JSON.stringify(desk));
  check('desktop_topbar_dedup_shows_page_title', desk.topbarBrand === 'none' && desk.pseudo === 'none' && desk.title === '我的功能' && desk.titleOpacity === '1' && desk.overflow <= 1, JSON.stringify(desk));
  const deskContrast = await ev(`(() => {
    const parse = s => (String(s).match(/[0-9.]+/g) || []).slice(0, 3).map(Number);
    const lum = c => { const v = c.map(x => { x /= 255; return x <= .04045 ? x / 12.92 : Math.pow((x + .055) / 1.055, 2.4); }); return .2126 * v[0] + .7152 * v[1] + .0722 * v[2]; };
    const cr = (a, b) => { const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + .05) / (Math.min(l1, l2) + .05); };
    const bg = parse(getComputedStyle(document.querySelector('.nav-dock')).backgroundColor);
    return ['.side-brand-name', '.side-brand-tag', '.side-brand-status .status-line'].map(sel => { const cs = getComputedStyle(document.querySelector(sel)); return { sel, cr: +cr(parse(cs.color), bg).toFixed(2) }; });
  })()`);
  check('desktop_sidebar_brand_contrast', deskContrast.every(x => x.cr >= 4.5), JSON.stringify(deskContrast));
  await shot('brand-desktop-light-installed');
  const deskClick = await ev(`(async () => { const t0 = performance.now(); document.querySelector('#side-brand-home').click(); const t1 = performance.now(); return { ms: +(t1 - t0).toFixed(2), tab: document.body.dataset.tab, home: !!document.querySelector('#content .home-page'), title: document.querySelector('#topbar-title').textContent, pulse: document.querySelector('.side-brand-glyph').classList.contains('home-pulse') }; })()`);
  metrics.sideBrandClickMs = deskClick.ms;
  check('desktop_sidebar_brand_returns_home', deskClick.tab === 'home' && deskClick.home && deskClick.title === '总览' && deskClick.pulse && deskClick.ms < 24, JSON.stringify(deskClick));
  await go('home', 'dark', 1280, 900);
  await shot('brand-desktop-dark-home');
  await go('home', 'dark', 390, 844);
  await shot('brand-mobile-dark-home');

  // ---------- 6. 平板（780–1079）：继续使用顶栏品牌，侧栏刊头隐藏 ----------
  await go('installed', 'light', 900, 800);
  const tab = await ev(`(() => { const sb = document.querySelector('#side-brand-home'); const tb = document.querySelector('#brand-home'); return { side: getComputedStyle(sb).display, top: getComputedStyle(tb).display, topW: Math.round(tb.getBoundingClientRect().width), sideW: document.querySelector('.nav-dock').getBoundingClientRect().width, overflow: document.documentElement.scrollWidth - innerWidth }; })()`);
  check('tablet_uses_topbar_brand', tab.side === 'none' && tab.top !== 'none' && tab.topW >= 80 && tab.sideW < 80 && tab.overflow <= 1, JSON.stringify(tab));
  const tabClick = await ev(`(() => { document.querySelector('#brand-home').click(); return { tab: document.body.dataset.tab, home: !!document.querySelector('#content .home-page') }; })()`);
  check('tablet_brand_returns_home', tabClick.tab === 'home' && tabClick.home, JSON.stringify(tabClick));

  // ---------- 7. 减少动效：按下仍响应，动画关闭 ----------
  await go('installed', 'light', 390, 844, { reduced: true });
  const reduced = await ev(`(() => { document.querySelector('#brand-home').click(); const glyph = document.querySelector('.brand-glyph'); const cs = getComputedStyle(glyph); return { tab: document.body.dataset.tab, home: !!document.querySelector('#content .home-page'), pulse: glyph.classList.contains('home-pulse'), after: getComputedStyle(glyph.querySelector('.brand-logo')).animationName, ring: getComputedStyle(glyph, '::after').animationName }; })()`);
  check('reduced_motion_brand_still_home_no_anim', reduced.tab === 'home' && reduced.home && !reduced.pulse && reduced.after === 'none' && reduced.ring === 'none', JSON.stringify(reduced));

  // ---------- 8. 多视口无溢出 ----------
  const overflows = [];
  for (const [w, h] of [[360, 780], [390, 844], [768, 900], [900, 800], [1280, 900]]) {
    await go('home', 'light', w, h);
    const o = await ev(`(() => ({ o: document.documentElement.scrollWidth - innerWidth, brandW: (() => { const el = innerWidth >= 1080 ? document.querySelector('#side-brand-home') : document.querySelector('#brand-home'); const r = el.getBoundingClientRect(); return Math.round(r.width); })() }))()`);
    overflows.push({ w, ...o });
  }
  check('responsive_brand_no_overflow', overflows.every(x => x.o <= 1 && x.brandW >= 44), JSON.stringify(overflows));
  check('zero_js_errors', jsErrors === 0 && consoleErrors === 0, `${jsErrors}/${consoleErrors}`);
  metrics.viewports = overflows;
} catch (e) {
  check('script_completed', false, e.message);
} finally {
  const summary = { ok: Object.values(results).every(x => x.ok), checks: Object.keys(results).length, failed: Object.entries(results).filter(([, v]) => !v.ok).map(([k]) => k), results, metrics, at: new Date().toISOString() };
  if (outJson) fs.writeFileSync(outJson, JSON.stringify(summary, null, 2) + '\n');
  console.log(JSON.stringify({ ok: summary.ok, checks: summary.checks, failed: summary.failed, metrics }, null, 2));
  try { await send('Browser.close'); } catch {}
  ws.close(); await sleep(100); chrome.kill();
  process.exitCode = summary.ok ? 0 : 1;
}
