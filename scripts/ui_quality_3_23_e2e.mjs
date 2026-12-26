#!/usr/bin/env node
// 知微 3.23.0 体验精修验收（真实 Chromium，只读 GET；可在生产或隔离实例运行）：
// 在线状态一致性、纸感在岗卡与对比度、抽屉计数与焦点、记忆搜索焦点、
// 日志最新在上/单层滚动/跟随最新/回到最新、二级页手势返回与切页、关闭弹层后的历史栈。
// 用法：node scripts/ui_quality_3_23_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_quality_3_23_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const origin = new URL(url).origin;
const token = new URL(url).searchParams.get('t') || '';
const sep = url.includes('?') ? '&' : '?';
let expectedOnline = 0;
try {
  const r = await fetch(origin + '/api/state?t=' + encodeURIComponent(token));
  const d = await r.json();
  expectedOnline = (d.satori?.connections || []).filter((c) => c.connected || c.events_live || c.online).length;
} catch {}
const port = 9910 + (process.pid % 70);
const profile = '/data/data/com.termux/files/usr/tmp/ac-quality-323-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless','--disable-gpu','--no-sandbox','--hide-scrollbars','--remote-debugging-port='+port,'--user-data-dir='+profile,'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion(){ for(let i=0;i<200;i++){ try{const r=await fetch('http://127.0.0.1:'+port+'/json/version'); if(r.ok) return await r.json();}catch{} await sleep(80);} throw new Error('no chrome'); }
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_ERR', JSON.stringify(msg.params.exceptionDetails).slice(0, 220)); }
  if (msg.id && pending.has(msg.id)) { const p = pending.get(msg.id); pending.delete(msg.id); msg.error ? p.rej(new Error(JSON.stringify(msg.error))) : p.res(msg.result); }
};
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Network.enable', {}, sid);
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 400)); return r.result.value; };
async function waitFor(expr, timeout = 12000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(110); } return false; }
async function viewport(w, h, mobile = true, dark = false) { await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: mobile ? 2 : 1, mobile }, sid); await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid); await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid); }
async function nav(tab, theme = 'light', wait = 1900) { await viewport(390, 844, true, theme === 'dark'); await send('Page.navigate', { url: url + sep + 'tab=' + tab + '&theme=' + theme }, sid); await sleep(wait); await waitFor("document.body.dataset.boot==='ready'", 8000); }
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name), Buffer.from(r.data, 'base64')); }
const swipe = (sel, x1, y1, x2, y2, steps = 8) => ev("(async () => { const target = document.querySelector(" + JSON.stringify(sel) + "); if (!target) return false; const fire = (type, x, y) => target.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 7, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); fire('pointerdown', " + x1 + ", " + y1 + "); for (let i = 1; i <= " + steps + "; i++) { await new Promise((r) => setTimeout(r, 18)); const k = i / " + steps + "; fire('pointermove', " + x1 + " + (" + (x2 - x1) + ") * k, " + y1 + " + (" + (y2 - y1) + ") * k); } await new Promise((r) => setTimeout(r, 18)); fire('pointerup', " + x2 + ", " + y2 + "); return true; })()");
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 320) : '')); }
try {
  // 1. 首页在线状态 + 纸感在岗卡
  await viewport(390, 844, true, false);
  await send('Page.navigate', { url: url + sep + 'tab=home&theme=light' }, sid);
  await sleep(2100); await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('.home-hero')", 8000);
  const home = await ev(`(() => {
    const parse = (c) => { const s = String(c || '').trim(); let m = s.match(/^rgba?\\(([^)]+)\\)$/); if (m) { const p = m[1].split(/[,\\s/]+/).filter(Boolean).map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; } m = s.match(/^color\\(srgb\\s+([\\d.]+)\\s+([\\d.]+)\\s+([\\d.]+)(?:\\s*\\/\\s*([\\d.]+))?\\)$/); if (m) return { r: m[1]*255, g: m[2]*255, b: m[3]*255, a: m[4] !== undefined ? m[4] : 1 }; return null; };
    const lum = (c) => { const f = x => { x /= 255; return x <= .04045 ? x / 12.92 : Math.pow((x + .055) / 1.055, 2.4); }; return .2126 * f(c.r) + .7152 * f(c.g) + .0722 * f(c.b); };
    const cr = (a, b) => { const A = parse(a), B = parse(b); if (!A || !B) return 0; const l1 = lum(A), l2 = lum(B); return +((Math.max(l1, l2) + .05) / (Math.min(l1, l2) + .05)).toFixed(2); };
    const probe = document.createElement('span'); probe.style.display = 'none'; document.body.appendChild(probe);
    const cssColor = (name) => { probe.style.color = 'var(' + name + ')'; return getComputedStyle(probe).color; };
    const plate = cssColor('--zw-plate'), tint = cssColor('--md-sys-color-primary-container');
    probe.remove();
    const title = document.querySelector('.hero-title'), sub = document.querySelector('.hero-sub'), kicker = document.querySelector('.hero-kicker'), lead = document.querySelector('.lead-action'), metricB = document.querySelector('.hero-metric b'), metricS = document.querySelector('.hero-metric span');
    const minCr = (el) => Math.min(cr(getComputedStyle(el).color, plate), cr(getComputedStyle(el).color, tint));
    const hero = document.querySelector('.home-hero');
    return { status: document.querySelector('#host-status').textContent, metrics: document.querySelectorAll('.hero-metric').length, heroColor: getComputedStyle(hero).color, heroBg: getComputedStyle(hero).backgroundImage.slice(0, 40), firstMetricColor: getComputedStyle(metricB).color, primary: cssColor('--md-sys-color-primary'), contrast: { title: minCr(title), sub: minCr(sub), metric: minCr(metricB), metricLabel: minCr(metricS) }, lead: cr(getComputedStyle(lead).color, getComputedStyle(lead).backgroundColor), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('home_online_matches_live_connections', expectedOnline > 0 && home.status === expectedOnline + ' 个账号在线', { expectedOnline, status: home.status });
  check('home_hero_theme_adaptive', home.metrics === 3 && !/rgb\\(32, 36, 42\\)/.test(home.heroColor) && home.overflow <= 1, { color: home.heroColor, bg: home.heroBg });
  check('home_hero_contrast_aa', home.contrast.title >= 7 && home.contrast.sub >= 4.5 && home.contrast.metric >= 4.5 && home.contrast.metricLabel >= 4.5 && home.lead >= 4.5, home.contrast);
  await shot('home-light-390.png');

  // 2. 抽屉：安静计数 + 焦点
  await ev("document.querySelector('#btn-menu').click()"); await sleep(360);
  const drawer = await ev(`(() => { const d = document.querySelector('#nav-drawer'), b = document.querySelector('#badge-installed'), cs = getComputedStyle(b), active = document.querySelector('.drawer-link.active'), acs = getComputedStyle(active); const probe = document.createElement('span'); probe.style.color = 'var(--zw-plate)'; document.body.appendChild(probe); const plate = getComputedStyle(probe).color; probe.remove(); const p = c => { const m = String(c).match(/\\d+(?:\\.\\d+)?/g); return m ? m.slice(0, 3).map(Number) : [0, 0, 0]; }; const lum = v => { v = v.map(x => { x /= 255; return x <= .04045 ? x / 12.92 : Math.pow((x + .055) / 1.055, 2.4); }); return .2126*v[0]+.7152*v[1]+.0722*v[2]; }; const l1 = lum(p(cs.color)), l2 = lum(p(plate)); return { open: !d.hidden, badge: b.textContent, badgeBg: cs.backgroundColor, badgeShadow: cs.boxShadow, badgeContrast: +((Math.max(l1,l2)+.05)/(Math.min(l1,l2)+.05)).toFixed(2), activeOutline: acs.outlineStyle, focusInside: d.contains(document.activeElement) }; })()`);
  check('drawer_badge_quiet_tonal', drawer.open && drawer.badge === '28' && /rgba\(0, 0, 0, 0\)|transparent/.test(drawer.badgeBg) && drawer.badgeShadow === 'none' && drawer.badgeContrast >= 4.5, drawer);
  check('drawer_focus_clean_inside', drawer.activeOutline === 'none' && drawer.focusInside, drawer);
  await shot('drawer-light-390.png');
  await ev("document.querySelector('#drawer-close').click()"); await sleep(240);

  // 3. 记忆搜索焦点
  await nav('memory', 'light', 2000); await waitFor("!!document.querySelector('#mem-q')", 8000);
  await ev("document.querySelector('#mem-q').focus()"); await sleep(180);
  const mem = await ev(`(() => { const i = document.querySelector('#mem-q'), cs = getComputedStyle(i), w = document.querySelector('.mem-search-field'), ws = getComputedStyle(w); return { outlineStyle: cs.outlineStyle, outlineWidth: cs.outlineWidth, boxShadow: cs.boxShadow, wrapShadow: ws.boxShadow, wrapBorder: ws.borderColor, radius: ws.borderRadius }; })()`);
  check('memory_search_focus_is_pill_ring', mem.outlineStyle === 'none' && mem.outlineWidth === '0px' && mem.boxShadow === 'none' && mem.wrapShadow !== 'none' && parseFloat(mem.radius) >= 100, mem);
  await shot('memory-focus-390.png');

  // 4. 系统日志：最新在上 + 单层滚动 + SSE
  await nav('logs', 'light', 2000); await waitFor("!!document.querySelector('#log-entries .log-line')", 9000);
  await waitFor("(document.querySelector('#log-stream-state')?.textContent || '').includes('推送')", 5000);
  const sys = await ev(`(() => { const box = document.querySelector('#log-entries'), lines = [...box.querySelectorAll('.log-line')], cs = getComputedStyle(box); const times = lines.slice(0, 8).map(l => (l.querySelector('.log-time') || {}).textContent || ''); return { lines: lines.length, overflowY: cs.overflowY, nested: box.scrollHeight > box.clientHeight + 2, follow: document.querySelector('#log-follow').checked, meta: (document.querySelector('#log-count') || {}).textContent || '', stream: document.querySelector('#log-stream-state')?.textContent || '', times }; })()`);
  const sysDesc = sys.times.every((t, i) => i === 0 || !t || !sys.times[i - 1] || sys.times[i - 1] >= t);
  check('logs_system_newest_first_single_scroll', sys.lines > 0 && sys.overflowY === 'visible' && !sys.nested && sys.follow && /最新在上/.test(sys.meta) && sysDesc, sys);
  check('logs_system_sse_live', /推送/.test(sys.stream), sys.stream);
  await shot('logs-system-light-390.png');

  // 5. 消息与事件：最新在上、无嵌套滚动、跟随最新、回到最新
  await ev("document.querySelector('.log-seg-btn[data-mode=events]').click()");
  await waitFor("document.querySelector('#event-entries .event-row')", 9000); await sleep(450);
  const evt = await ev(`(() => { const box = document.querySelector('#event-entries'), rows = [...box.querySelectorAll('.event-row')], ids = rows.map(r => +r.dataset.eventId), cs = getComputedStyle(box); return { rows: rows.length, newestFirst: ids.every((v, i, a) => i === 0 || a[i - 1] >= v), overflowY: cs.overflowY, nested: box.scrollHeight > box.clientHeight + 2, follow: document.querySelector('#event-follow').checked, meta: (document.querySelector('#event-count') || {}).textContent || '', rawXml: [...box.querySelectorAll('.event-text')].some(x => /<img\\b/i.test(x.textContent)), stream: document.querySelector('#event-stream-state')?.textContent || '' }; })()`);
  check('events_newest_first_single_scroll', evt.rows > 0 && evt.newestFirst && evt.overflowY === 'visible' && !evt.nested && evt.follow && /最新在上/.test(evt.meta) && !evt.rawXml, evt);
  check('events_sse_live', /推送/.test(evt.stream), evt.stream);
  await shot('logs-events-light-390.png');
  await ev("window.scrollTo(0, 900)"); await sleep(420);
  const away = await ev("({ follow: document.querySelector('#event-follow').checked, pillHidden: document.querySelector('#log-jump-latest').hidden, y: window.scrollY })");
  check('events_scroll_pauses_follow_and_pill', !away.follow && !away.pillHidden, away);
  await ev("document.querySelector('#log-jump-latest').click()"); await sleep(900);
  const backTop = await ev("(() => { const box = document.querySelector('#event-entries').getBoundingClientRect(), bar = document.querySelector('#topbar').getBoundingClientRect(); return { follow: document.querySelector('#event-follow').checked, boxTop: Math.round(box.top), topbarH: Math.round(bar.height), pillHidden: document.querySelector('#log-jump-latest').hidden }; })()");
  check('events_jump_back_to_latest', backTop.follow && backTop.boxTop <= backTop.topbarH + 32 && backTop.pillHidden, backTop);

  // 6. 二级页手势返回 / 切换 + 主页面横滑
  await nav('home', 'light', 1800); await waitFor("!!document.querySelector('.home-page')", 6000);
  await ev("document.querySelector('#btn-menu').click()"); await sleep(280);
  await ev("document.querySelector('.drawer-link[data-nav=logs]').click()"); await sleep(1200);
  const fromDrawer = await ev("document.body.dataset.tab");
  await swipe('#content', 80, 420, 320, 420, 8); await sleep(900);
  const backHome = await ev("({ tab: document.body.dataset.tab, url: location.search })");
  check('gesture_secondary_back_via_history', fromDrawer === 'logs' && backHome.tab === 'home', { fromDrawer, backHome });
  await nav('logs', 'light', 1600);
  await swipe('#content', 320, 500, 70, 500, 8); await sleep(1000);
  const leftParent = await ev("({ tab: document.body.dataset.tab, url: location.search })");
  check('gesture_secondary_left_to_section', leftParent.tab === 'settings', leftParent);
  await nav('logs', 'light', 1600);
  await swipe('#content', 80, 500, 320, 500, 8); await sleep(950);
  const rightParent = await ev("({ tab: document.body.dataset.tab, url: location.search })");
  check('gesture_secondary_right_fallback_parent', rightParent.tab === 'settings', rightParent);
  await nav('available', 'light', 1600);
  await swipe('#content', 320, 500, 70, 500, 8); await sleep(1000);
  const availLeft = await ev("document.body.dataset.tab");
  check('gesture_available_left_installed', availLeft === 'installed', availLeft);
  await nav('installed', 'light', 1800);
  await swipe('#content', 320, 420, 70, 420, 8); await waitFor("document.querySelector('.nav-item[data-tab=memory].active')", 6000);
  const memLeft = await ev("document.body.dataset.tab");
  await sleep(250);
  await swipe('#content', 70, 420, 320, 420, 8); await waitFor("document.querySelector('.nav-item[data-tab=installed].active')", 6000);
  const memRight = await ev("document.body.dataset.tab");
  check('gesture_primary_swipe_both_directions', memLeft === 'memory' && memRight === 'installed', { memLeft, memRight });

  // 7. 关闭弹层不留下重复历史：返回直接回到上一个页面
  await nav('logs', 'light', 1600);
  await ev("document.querySelector('.nav-item[data-tab=installed]').click()"); await sleep(900);
  await waitFor("document.querySelector('.plugin-card[data-id]')", 6000);
  await ev("document.querySelector('.plugin-card[data-id]').click()"); await sleep(500);
  const sheetOpen = await ev("document.querySelector('#sheet').classList.contains('open')");
  await ev("document.querySelector('#sheet-close').click()"); await sleep(520);
  await ev("history.back()"); await sleep(1000);
  const backAfterSheet = await ev("({ tab: document.body.dataset.tab, url: location.search })");
  check('sheet_close_leaves_clean_history', sheetOpen && backAfterSheet.tab === 'logs', backAfterSheet);

  // 8. 暗色首页
  await nav('home', 'dark', 1900); await waitFor("!!document.querySelector('.home-hero')", 6000);
  const darkHome = await ev("(() => { const h = document.querySelector('.home-hero'), cs = getComputedStyle(h); return { theme: document.documentElement.dataset.theme, color: cs.color, overflow: document.documentElement.scrollWidth - innerWidth }; })()");
  check('home_dark_mode_consistent', darkHome.theme === 'dark' && darkHome.overflow <= 1 && /rgb\(238, 234, 225\)|rgb\(240, 231, 212\)|rgb\(230, 237, 241\)/.test(darkHome.color), darkHome);
  await shot('home-dark-390.png');

  check('runtime_zero_js_errors', jsErrors === 0, jsErrors);
} catch (e) {
  check('script.completed', false, String((e && e.stack) || e).slice(0, 500));
}
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed: failed.map(([k]) => k), results };
if (outJson) fs.writeFileSync(outJson, JSON.stringify(payload, null, 2) + '\n');
console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed: payload.failed }));
try { await send('Browser.close'); } catch {}
ws.close(); await sleep(120); chrome.kill();
try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
process.exit(failed.length ? 1 : 0);
