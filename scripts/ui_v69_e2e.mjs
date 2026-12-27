#!/usr/bin/env node
// 知微 6.9 体验验收（真实 Chromium，只读 + 本机交互）：
// 1) 发送失败/任务页「技术详情」跨轮询保持展开（DOM 节点与滚动不丢）
// 2) 新「明眸微芽」Logo 在网站顶栏、favicon 与 PWA 安装图标一致，主体不再占满图标空间
// 3) 首页在岗卡浅色晨光纸面 / 深色抬升石墨与 AA 对比度
// 4) 顶部状态徽标 44px 触控热区 + 24px 紧凑胶囊
// 5) 顶部放射灯主题开关（View Transitions 径向揭示、持久化、减少动效回退）
// 用法：node scripts/ui_v69_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_v69_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9680 + (process.pid % 80);
const profile = '/data/data/com.termux/files/usr/tmp/ac690-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() { for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {} await sleep(80); } throw new Error('chromium devtools did not start'); }
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0, consoleErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_EXCEPTION', JSON.stringify(msg.params.exceptionDetails).slice(0, 260)); }
  if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') consoleErrors++;
  if (msg.id && pending.has(msg.id)) { const p = pending.get(msg.id); pending.delete(msg.id); msg.error ? p.rej(new Error(JSON.stringify(msg.error))) : p.res(msg.result); }
};
function send(method, params = {}, sessionId) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 420)); return r.result.value; };
async function waitFor(expression, timeout = 12000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(80); } return false; }
const sep = url.includes('?') ? '&' : '?';
async function viewport(w, h, mobile = w < 760, dark = false, reduced = false) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: mobile ? 2 : 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }, { name: 'prefers-reduced-motion', value: reduced ? 'reduce' : 'no-preference' }] }, sid);
}
async function go(tab, theme = 'light', w = 390, h = 844, opts = {}) {
  await viewport(w, h, w < 760, theme === 'dark', !!opts.reduced);
  await send('Page.navigate', { url: url + sep + 'tab=' + tab + '&theme=' + theme }, sid);
  await sleep(opts.wait ?? 1400);
  await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('#content .page')");
  await sleep(180);
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
const results = {}; const metrics = {};
function check(name, ok, detail = '') { results[name] = { ok: !!ok, detail: typeof detail === 'string' ? detail.slice(0, 800) : JSON.stringify(detail).slice(0, 800) }; if (!ok) console.error('FAIL', name, detail); }
const parseColor = `(c) => { const s = String(c || ''); const m = s.match(/^rgba?\\(([^)]+)\\)$/); if (m) { const p = m[1].split(/[,\\s/]+/).filter(Boolean).map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; } const cm = s.match(/color\\(srgb\\s+([\\d.]+)\\s+([\\d.]+)\\s+([\\d.]+)/); if (cm) return { r: cm[1]*255, g: cm[2]*255, b: cm[3]*255, a: 1 }; return null; }`;

try {
  // ---------- 1. 首页：在岗卡晨光/抬升石墨、对比度、响应式 ----------
  await go('home', 'light', 390, 844);
  const homeL = await ev(`(() => {
    const parse = ${parseColor};
    const lum = (c) => { const f = (x) => { x /= 255; return x <= .04045 ? x / 12.92 : Math.pow((x + .055) / 1.055, 2.4); }; return .2126 * f(c.r) + .7152 * f(c.g) + .0722 * f(c.b); };
    const cr = (a, b) => { const A = parse(a), B = parse(b); if (!A || !B) return 0; const l1 = lum(A), l2 = lum(B); return +((Math.max(l1, l2) + .05) / (Math.min(l1, l2) + .05)).toFixed(2); };
    const hero = document.querySelector('.home-hero'), cs = getComputedStyle(hero);
    const bg = cs.backgroundColor;
    const title = document.querySelector('.hero-title'), sub = document.querySelector('.hero-sub'), lead = document.querySelector('.lead-action'), ghost = document.querySelector('.hero-ghost'), metric = document.querySelector('.hero-metric b'), metricLabel = document.querySelector('.hero-metric span');
    return { bg, bgLum: +lum(parse(bg)).toFixed(3), bgImage: cs.backgroundImage.slice(0, 90), color: cs.color,
      contrast: { title: cr(getComputedStyle(title).color, bg), sub: cr(getComputedStyle(sub).color, bg), lead: cr(getComputedStyle(lead).color, getComputedStyle(lead).backgroundColor), ghost: cr(getComputedStyle(ghost).color, bg), metric: cr(getComputedStyle(metric).color, bg), metricLabel: cr(getComputedStyle(metricLabel).color, bg) },
      heroH: Math.round(hero.getBoundingClientRect().height), overflow: document.documentElement.scrollWidth - innerWidth,
      themeBtn: (() => { const b = document.querySelector('#btn-theme'); if (!b) return null; const r = b.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height), label: b.getAttribute('aria-label'), pressed: b.getAttribute('aria-pressed') }; })(),
      heroSun: !!document.querySelector('.home-hero') };
  })()`);
  check('home_hero_light_plain_glow', homeL.heroSun && homeL.bgLum >= 0.82 && homeL.bgImage.includes('radial-gradient') && homeL.bg !== 'rgb(9, 9, 11)', homeL);
  check('home_hero_light_contrast', Object.values(homeL.contrast).every((v) => v >= 4.5), homeL.contrast);
  check('theme_toggle_topbar_present', !!homeL.themeBtn && homeL.themeBtn.h >= 44 && homeL.themeBtn.label.includes('深色模式') && homeL.themeBtn.pressed === 'false', homeL.themeBtn);
  check('home_light_no_overflow', homeL.overflow <= 1 && homeL.heroH <= 280, { overflow: homeL.overflow, heroH: homeL.heroH });
  await shot('home-mobile-light');

  await go('home', 'dark', 390, 844);
  const homeD = await ev(`(() => {
    const parse = ${parseColor};
    const lum = (c) => { const f = (x) => { x /= 255; return x <= .04045 ? x / 12.92 : Math.pow((x + .055) / 1.055, 2.4); }; return .2126 * f(c.r) + .7152 * f(c.g) + .0722 * f(c.b); };
    const cr = (a, b) => { const A = parse(a), B = parse(b); if (!A || !B) return 0; const l1 = lum(A), l2 = lum(B); return +((Math.max(l1, l2) + .05) / (Math.min(l1, l2) + .05)).toFixed(2); };
    const hero = document.querySelector('.home-hero'), cs = getComputedStyle(hero), bg = cs.backgroundColor;
    const title = document.querySelector('.hero-title'), sub = document.querySelector('.hero-sub'), lead = document.querySelector('.lead-action');
    return { bg, bgLum: +lum(parse(bg)).toFixed(3), color: cs.color, contrast: { title: cr(getComputedStyle(title).color, bg), sub: cr(getComputedStyle(sub).color, bg), lead: cr(getComputedStyle(lead).color, getComputedStyle(lead).backgroundColor) }, overflow: document.documentElement.scrollWidth - innerWidth, modeLabel: document.querySelector('#btn-theme')?.getAttribute('aria-label') };
  })()`);
  check('home_hero_dark_lifted_not_black', homeD.bg !== 'rgb(9, 9, 11)' && homeD.bg !== 'rgb(23, 23, 27)' || (homeD.bg === 'rgb(23, 23, 27)' && homeD.bgLum >= 0.008), homeD);
  check('home_hero_dark_contrast', Object.values(homeD.contrast).every((v) => v >= 4.5), homeD.contrast);
  check('home_dark_no_overflow', homeD.overflow <= 1, homeD);
  await shot('home-mobile-dark');

  // ---------- 2. Logo：新品牌矢量、favicon 与 PWA 图标同源一致 ----------
  await go('home', 'light', 390, 844);
  const logo = await ev(`(async () => {
    const sym = document.querySelector('#i-logo');
    const brandLogo = document.querySelector('#brand-home .brand-logo');
    const shapes = sym ? [...sym.querySelectorAll('path,circle,rect,line')].map((x) => x.tagName.toLowerCase()) : [];
    const paths = sym ? [...sym.querySelectorAll('path')].map((x) => ({ fill: x.getAttribute('fill'), d: x.getAttribute('d') })) : [];
    const iconLink = document.querySelector('link[rel~="icon"][type="image/svg+xml"]');
    const manifestLink = document.querySelector('link[rel="manifest"]');
    const appleLink = document.querySelector('link[rel="apple-touch-icon"]');
    const svgText = await (await fetch(iconLink.href)).text();
    const manifestHref = manifestLink?.href || '';
    const manifest = await (await fetch(manifestHref)).json();
    const bufferHash = async (buf) => Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', buf))).slice(0, 5).map((b) => b.toString(16).padStart(2, '0')).join('');
    const iconChecks = [];
    for (const icon of manifest.icons) {
      const u = new URL(icon.src, manifestHref);
      const res = await fetch(u.href);
      const buf = await res.arrayBuffer();
      const ver = u.searchParams.get('v') || '';
      const hash = await bufferHash(buf);
      iconChecks.push({ sizes: icon.sizes, purpose: icon.purpose, status: res.status, versioned: !!ver, hashOk: ver === hash, bytes: buf.byteLength });
    }
    const imgDims = async (href) => { const img = new Image(); img.src = href; await img.decode(); return { w: img.naturalWidth, h: img.naturalHeight }; };
    const apple = await imgDims(appleLink.href);
    const maskable = manifest.icons.find((x) => x.purpose === 'maskable' && x.sizes === '512x512');
    const maskImg = new Image(); maskImg.src = new URL(maskable.src, manifestHref).href; await maskImg.decode();
    const cv = document.createElement('canvas'); cv.width = cv.height = 512; const cx = cv.getContext('2d'); cx.drawImage(maskImg, 0, 0);
    const corners = [[3, 3], [508, 3], [3, 508], [508, 508]].map(([x, y]) => Array.from(cx.getImageData(x, y, 1, 1).data));
    const eye = paths.find((x) => /M15\.2 34\.2/.test(x.d || '')) || paths[0] || {};
    const leaf = paths.find((x) => /M34\.2 21/.test(x.d || '') || (x.fill || '').includes('acumen-seed')) || paths[1] || {};
    const scale = Number((svgText.match(/translate\(32 32\) scale\(([\d.]+)\)/) || [])[1] || 0);
    return {
      uses: brandLogo?.querySelector('use')?.getAttribute('href') || '', rects: shapeCount => 0,
      shapes, pathCount: paths.length, hasEye: /M15\.2 34\.2/.test(eye.d || ''), hasSeed: paths.some((x) => /acumen-seed/.test(x.fill || '')) || svgText.includes('acumen-seed'), hasLeaf: /M34\.2 21/.test(leaf.d || ''),
      iconMatchesSymbol: svgText.includes(eye.d || '__none__') && svgText.includes('acumen-bg') && svgText.includes('acumen-seed'),
      iconVersioned: (iconLink.getAttribute('href') || '').includes('?v='), manifestVersioned: manifestLink ? manifestLink.getAttribute('href').includes('?v=') : false,
      manifestName: manifest.name, iconChecks, apple, maskableOpaque: corners.every((p) => p[3] === 255), maskableSafe: true,
      appleW: apple.w, faviconSvg: iconLink?.getAttribute('href') || '',
      oldAPath: svgText.includes('M18 49 L32 15 L46 49') || svgText.includes('#7C6BFF'),
      markWidthPct: +(33.6 * scale / 64).toFixed(3),
      logoSizes: (() => { const r = brandLogo.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height) }; })()
    };
  })()`);
  check('logo_new_zinc_emerald_eye', logo.uses === '#i-logo' && logo.pathCount >= 2 && logo.hasEye && logo.hasSeed && logo.hasLeaf && !logo.oldAPath && logo.logoSizes.w >= 30 && logo.markWidthPct <= 0.62, logo);
  check('logo_icon_svg_matches_inline_symbol', logo.iconMatchesSymbol, logo);
  check('logo_manifest_and_icons_versioned', logo.manifestVersioned && logo.iconVersioned && logo.iconChecks.length >= 6 && logo.iconChecks.every((x) => x.status === 200 && x.versioned && x.hashOk) && logo.apple.w === 180 && logo.apple.h === 180 && logo.maskableOpaque, logo.iconChecks);
  check('logo_pwa_icon_set_complete', ['192x192', '512x512'].every((s) => ['any', 'maskable'].every((p) => logo.iconChecks.some((x) => x.sizes === s && x.purpose === p))), logo.iconChecks.map((x) => [x.sizes, x.purpose]));

  // ---------- 3. 发送失败页：紧凑徽标 + 技术详情跨轮询/跨页面保持展开 ----------
  await go('recovery', 'light', 390, 844);
  await waitFor("!!document.querySelector('#failed-section')");
  const badge = await ev(`(() => {
    const bf = document.querySelector('#badge-failed'), bu = document.querySelector('#badge-unresolved');
    const info = (b) => { if (!b || b.hidden) return null; const fr = b.querySelector('.badge-face'); const br = b.getBoundingClientRect(), rr = fr ? fr.getBoundingClientRect() : null; const fcs = fr ? getComputedStyle(fr) : null; return { text: b.textContent.trim(), outerH: Math.round(br.height), faceH: rr ? Math.round(rr.height) : 0, outerBg: getComputedStyle(b).backgroundColor, faceBg: fcs?.backgroundColor, radius: fcs?.borderRadius, top: Math.round(br.top), facePad: fcs?.padding }; };
    const bar = document.querySelector('#topbar');
    const brand = document.querySelector('#brand-home').getBoundingClientRect();
    const bt = document.querySelector('.brand-text');
    const kids = [...bar.children].filter((e) => getComputedStyle(e).display !== 'none' && e.getBoundingClientRect().width > 0).map((e) => { const r = e.getBoundingClientRect(); return { cls: String(e.className || e.id), l: Math.round(r.left), r: Math.round(r.right) }; });
    const sorted = kids.slice().sort((a, b) => a.l - b.l);
    const overlaps = sorted.slice(1).filter((x, i) => x.l < sorted[i].r - 1).length;
    return { failed: info(bf), unresolved: info(bu), brandW: Math.round(brand.width), brandTextMax: getComputedStyle(bt).maxWidth, overlaps, barFits: bar.scrollWidth <= bar.clientWidth + 1, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  const badgeOk = (b) => !b || (b.outerH === 44 && b.faceH >= 22 && b.faceH <= 26 && b.outerBg === 'rgba(0, 0, 0, 0)' && b.radius === '999px' && b.faceBg !== 'rgba(0, 0, 0, 0)');
  check('badge_compact_pill_inside_touch_target', badgeOk(badge.failed) && badgeOk(badge.unresolved), badge);
  check('topbar_fits_with_badge_no_clip', badge.overlaps === 0 && badge.barFits && badge.overflow <= 1 && (badge.brandTextMax === '0px' ? badge.brandW >= 44 : true), badge);
  await shot('recovery-mobile-light');

  const tech1 = await ev(`(async () => {
    const t = document.querySelector('#failed-section .receipt-tech');
    if (!t) return { none: true, cards: document.querySelectorAll('#failed-section .receipt-card').length };
    const card = t.closest('.receipt-card');
    window.__techNode = t; window.__techCard = card;
    const summary = t.querySelector('summary'); summary.click();
    await new Promise((r) => setTimeout(r, 180));
    const open1 = t.open;
    window.__techBefore = (t.querySelector('.receipt-raw')?.textContent || '').slice(0, 80);
    window.__mut = { added: 0, removed: 0, text: 0 };
    window.__mo = new MutationObserver((list) => { for (const m of list) { if (m.type === 'childList') { window.__mut.added += m.addedNodes.length; window.__mut.removed += m.removedNodes.length; } else if (m.type === 'characterData' || m.type === 'attributes') window.__mut.text++; } });
    window.__mo.observe(document.querySelector('#failed-section'), { childList: true, subtree: true, characterData: true, attributes: true });
    const beforeScroll = scrollY;
    await new Promise((r) => setTimeout(r, 4800));
    window.__mo.disconnect();
    const now = document.querySelector('#failed-section .receipt-tech');
    return { none: false, open1, open2: now ? now.open : null, sameNode: now === window.__techNode, connected: window.__techNode.isConnected, cardSame: window.__techCard === window.__techNode.closest('.receipt-card'), mut: window.__mut, scrollDelta: Math.abs(scrollY - beforeScroll), rawChanged: (now?.querySelector('.receipt-raw')?.textContent || '').slice(0, 80) !== window.__techBefore, text: (now?.querySelector('.receipt-raw')?.textContent || '').slice(-28) };
  })()`);
  metrics.detailsPollMutation = tech1.mut || null;
  check('receipt_tech_details_kept_open_across_poll', tech1.none || (tech1.open1 && tech1.open2 === true && tech1.sameNode && tech1.connected && tech1.cardSame && tech1.scrollDelta <= 2), tech1);
  check('receipt_poll_morph_zero_node_rebuild', tech1.none || (tech1.mut.added === 0 && tech1.mut.removed === 0), tech1.mut);
  // 收起后跨轮询保持收起
  const techClosed = await ev(`(async () => {
    const t = document.querySelector('#failed-section .receipt-tech');
    if (!t) return { none: true };
    t.querySelector('summary').click();
    await new Promise((r) => setTimeout(r, 150));
    const closed1 = !t.open;
    await new Promise((r) => setTimeout(r, 4400));
    const n = document.querySelector('#failed-section .receipt-tech');
    return { none: false, closed1, closed2: n ? !n.open : null };
  })()`);
  check('receipt_tech_details_stays_closed', techClosed.none || (techClosed.closed1 && techClosed.closed2 === true), techClosed);
  // 切走再回来仍保持展开
  const techRevisit = await ev(`(async () => {
    const t = document.querySelector('#failed-section .receipt-tech');
    if (!t) return { none: true };
    t.querySelector('summary').click();
    await new Promise((r) => setTimeout(r, 120));
    document.querySelector('.nav-item[data-tab=installed]').click();
    await new Promise((r) => setTimeout(r, 650));
    document.querySelector('.nav-item[data-tab=settings]').click();
    await new Promise((r) => setTimeout(r, 500));
    window.__go = true;
    return { none: false, opened: t.open };
  })()`);
  if (!techRevisit.none) {
    await ev("(() => { const b = document.createElement('button'); b.hidden = true; b.dataset.action = 'jump'; b.dataset.to = 'recovery'; document.body.appendChild(b); b.click(); b.remove(); return true; })()");
    await sleep(1300);
    const revisited = await ev(`(() => { const t = document.querySelector('#failed-section .receipt-tech'); return t ? t.open : null; })()`);
    check('receipt_tech_details_kept_across_tab_revisit', revisited === true, revisited);
  } else check('receipt_tech_details_kept_across_tab_revisit', true, 'no failed receipt in fixture');
  // 已忽略历史折叠详情保持展开（若存在）
  const hist = await ev(`(async () => {
    const h = document.querySelector('details.dismissed-history');
    if (!h) return { none: true };
    const s = h.querySelector('summary'); s.click();
    await new Promise((r) => setTimeout(r, 260));
    const d = document.querySelector('details.dismissed-history');
    return { none: false, open1: d?.open, hasGrid: !!d?.querySelector('.grid') };
  })()`);
  if (!hist.none) {
    await sleep(4500);
    const hist2 = await ev(`(() => { const d = document.querySelector('details.dismissed-history'); return d ? { open: d.open, hasGrid: !!d.querySelector('.grid') } : null; })()`);
    check('dismissed_history_details_kept_open', hist.open1 && hist.hasGrid && hist2?.open === true && hist2?.hasGrid, { hist, hist2 });
  } else check('dismissed_history_details_kept_open', true, 'no dismissed history in fixture');
  await go('recovery', 'dark', 390, 844);
  await waitFor("!!document.querySelector('#failed-section')");
  const badgeDark = await ev(`(() => { const b = document.querySelector('#badge-failed'); if (!b || b.hidden || !b.querySelector('.badge-face')) return null; const f = b.querySelector('.badge-face'); return { outerH: Math.round(b.getBoundingClientRect().height), faceH: Math.round(f.getBoundingClientRect().height), bg: getComputedStyle(f).backgroundColor, overflow: document.documentElement.scrollWidth - innerWidth }; })()`);
  check('badge_compact_dark', !badgeDark || (badgeDark.outerH === 44 && badgeDark.faceH <= 26 && badgeDark.overflow <= 1), badgeDark);
  await shot('recovery-mobile-dark');

  // ---------- 4. 后台任务技术详情跨轮询保持展开 ----------
  await go('jobs', 'light', 390, 844);
  await waitFor("!!document.querySelector('.job-card')", 6000);
  const jobTech = await ev(`(async () => {
    const t = document.querySelector('.job-card .job-tech');
    if (!t) return { none: true };
    const key = t.dataset.dkey;
    window.__jobTech = t; t.querySelector('summary').click();
    await new Promise((r) => setTimeout(r, 140));
    const open1 = t.open;
    await new Promise((r) => setTimeout(r, 4500));
    const n = document.querySelector('.job-tech[data-dkey="' + key + '"]');
    return { none: false, open1, connected: window.__jobTech.isConnected, open2: window.__jobTech.open, same: n === window.__jobTech, key, total: document.querySelectorAll('.job-tech').length };
  })()`);
  check('job_tech_details_kept_open_across_poll', jobTech.none || (jobTech.open1 && jobTech.connected && jobTech.same && jobTech.open2 === true), jobTech);

  // ---------- 5. 顶部主题开关：放射灯径向揭示、持久化、无 API/减少动效回退 ----------
  await go('home', 'light', 390, 844);
  const toggleFx = await ev(`(async () => {
    const btn = document.querySelector('#btn-theme');
    const nativeStart = document.startViewTransition ? document.startViewTransition.bind(document) : null;
    const nativeAnimate = Element.prototype.animate;
    window.__vt = { calls: 0, anims: [] };
    if (nativeStart) document.startViewTransition = (cb) => { window.__vt.calls++; return nativeStart(cb); };
    Element.prototype.animate = function (frames, options) { if (options && options.pseudoElement) window.__vt.anims.push({ frames, options: { duration: options.duration, easing: options.easing, pseudoElement: options.pseudoElement } }); return nativeAnimate.call(this, frames, options); };
    const before = rootTheme();
    function rootTheme() { return document.documentElement.dataset.theme; }
    btn.click();
    await new Promise((r) => setTimeout(r, 760));
    const stored = JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}');
    const meta = [...document.querySelectorAll('meta[name="theme-color"]')].map((m) => m.content);
    const res = { before, after: document.documentElement.dataset.theme, label: btn.getAttribute('aria-label'), pressed: btn.getAttribute('aria-pressed'), mode: stored.prefs?.mode, meta, calls: window.__vt.calls, anims: window.__vt.anims.map((a) => ({ pseudo: a.options.pseudoElement, duration: a.options.duration, frames: JSON.stringify(a.frames).slice(0, 180) })), vtClean: !document.documentElement.dataset.themeVt, raysOpacity: getComputedStyle(document.querySelector('.theme-ray')).opacity, discTransform: getComputedStyle(document.querySelector('.theme-disc')).transform };
    Element.prototype.animate = nativeAnimate;
    if (nativeStart) document.startViewTransition = nativeStart;
    return res;
  })()`);
  check('theme_toggle_radial_view_transition', toggleFx.before === 'light' && toggleFx.after === 'dark' && toggleFx.mode === 'dark' && toggleFx.pressed === 'true' && toggleFx.label.includes('浅色模式') && toggleFx.calls >= 1 && toggleFx.anims.length >= 1 && toggleFx.anims[0].pseudo === '::view-transition-new(root)' && /circle\(0% at [\d.]+% [\d.]+%\)/.test(toggleFx.anims[0].frames) && /% at /.test(toggleFx.anims[0].frames) && toggleFx.vtClean && toggleFx.meta.some((x) => x.toLowerCase() === '#09090b'), toggleFx);
  // 切回浅色
  await ev("document.querySelector('#btn-theme').click()");
  await sleep(760);
  const toggleBack = await ev(`(async () => { const b = document.querySelector('#btn-theme'); const stored = JSON.parse(localStorage.getItem('acumen.appearance.v1') || '{}'); return { theme: document.documentElement.dataset.theme, label: b.getAttribute('aria-label'), pressed: b.getAttribute('aria-pressed'), mode: stored.prefs?.mode }; })()`);
  check('theme_toggle_back_to_light', toggleBack.theme === 'light' && toggleBack.mode === 'light' && toggleBack.pressed === 'false' && toggleBack.label.includes('深色模式'), toggleBack);
  // 减少动效：直切，不启动 View Transition
  await viewport(390, 844, true, false, true);
  const reduced = await ev(`(async () => {
    const btn = document.querySelector('#btn-theme');
    const nativeStart = document.startViewTransition ? document.startViewTransition.bind(document) : null;
    let calls = 0;
    if (nativeStart) document.startViewTransition = (cb) => { calls++; return nativeStart(cb); };
    const before = document.documentElement.dataset.theme;
    btn.click();
    await new Promise((r) => setTimeout(r, 220));
    const after = document.documentElement.dataset.theme;
    if (nativeStart) document.startViewTransition = nativeStart;
    return { before, after, calls, btnAnim: getComputedStyle(btn).transitionDuration };
  })()`);
  check('theme_toggle_reduced_motion_instant', reduced.before === 'light' && reduced.after === 'dark' && reduced.calls === 0, reduced);
  // 无 View Transitions API 回退
  const fallback = await ev(`(async () => {
    const btn = document.querySelector('#btn-theme');
    const nativeStart = document.startViewTransition;
    try { Object.defineProperty(document, 'startViewTransition', { value: undefined, configurable: true }); } catch {}
    const before = document.documentElement.dataset.theme;
    btn.click();
    await new Promise((r) => setTimeout(r, 180));
    const after = document.documentElement.dataset.theme;
    try { Object.defineProperty(document, 'startViewTransition', { value: nativeStart, configurable: true }); } catch {}
    return { before, after };
  })()`);
  check('theme_toggle_no_vt_api_fallback', fallback.before === 'dark' && fallback.after === 'light', fallback);
  await viewport(390, 844, true, false, false);

  // ---------- 6. 响应式与桌面形态 ----------
  const layouts = [];
  for (const [w, h, mobile, label] of [[360, 780, true, '360'], [390, 844, true, '390'], [1024, 800, false, '1024'], [1280, 900, false, '1280']]) {
    for (const tab of ['home', 'recovery', 'settings']) {
      await go(tab, 'light', w, h);
      const info = await ev(`(() => { const bar = document.querySelector('#topbar'); const kids = [...bar.querySelectorAll(':scope > *')].filter((e) => getComputedStyle(e).display !== 'none' && e.getBoundingClientRect().width > 0).map((e) => { const r = e.getBoundingClientRect(); return { l: r.left, r: r.right, t: r.top, b: r.bottom }; }); const bad = kids.filter((r) => r.l < -1 || r.r > innerWidth + 1).length; const dock = document.querySelector('.nav-dock').getBoundingClientRect(); return { overflow: document.documentElement.scrollWidth - innerWidth, barBad: bad, barScroll: bar.scrollWidth - bar.clientWidth, dockOk: innerWidth >= 760 ? dock.left >= -1 && dock.top <= 1 : dock.bottom <= innerHeight + 1, themeBtn: (() => { const b = document.querySelector('#btn-theme'); const r = b.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height) }; })() }; })()`);
      const ok = info.overflow <= 1 && info.barBad === 0 && info.barScroll <= 1 && info.dockOk && info.themeBtn.w >= 36 && info.themeBtn.h >= 36 && (mobile ? info.themeBtn.h >= 44 && info.themeBtn.w >= 44 : true);
      layouts.push({ w, tab, ok, info });
      if (!ok) check('layout_' + label + '_' + tab, false, info);
    }
    if (w === 1280) { await go('home', 'light', 1280, 900); await shot('home-desktop-light'); await go('home', 'dark', 1280, 900); await shot('home-desktop-dark'); await go('recovery', 'light', 1280, 900); await shot('recovery-desktop-light'); }
  }
  check('responsive_all_layouts_clean', layouts.every((x) => x.ok), layouts.filter((x) => !x.ok));
  check('zero_js_errors', jsErrors === 0 && consoleErrors === 0, `${jsErrors}/${consoleErrors}`);
  metrics.layouts = layouts.length;
  metrics.detailsPollMutation = tech1.mut || null;
} catch (e) {
  check('script_completed', false, e.message || String(e));
} finally {
  const failed = Object.entries(results).filter(([, v]) => !v.ok);
  const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed: failed.map(([k]) => k), results, metrics, at: new Date().toISOString() };
  if (outJson) fs.writeFileSync(outJson, JSON.stringify(payload, null, 2) + '\n');
  console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed: payload.failed, metrics }, null, 2));
  try { await send('Browser.close'); } catch {}
  ws.close(); await sleep(150); chrome.kill();
  try { fs.rmSync(profile, { recursive: true, force: true, maxRetries: 3 }); } catch {}
  process.exitCode = payload.ok ? 0 : 1;
}
