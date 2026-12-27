#!/usr/bin/env node
// 知微 9.0 体验验收（真实 Chromium）：
// 1) 功能页 OAI 插件配置 → 打开 AI 供应商专页（不再异步 popstate 回退）
// 2) 插件配置定位栏、滚动高亮、进度线、回到顶部（移动 + 桌面）
// 3) 点歌 B 站 Cookie 从视频解析一键同步并保存（密钥不回显）
// 4) 运行状态空态绿色图标垂直居中对齐
// 5) 新「明眸微芽」Logo（Zinc + 翡翠）、更小主体与 PWA 图标一致
// 用法：node scripts/ui_v9_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_v9_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const origin = new URL(url).origin;
const token = new URL(url).searchParams.get('t') || '';
const port = 9620 + (process.pid % 90);
const profile = '/data/data/com.termux/files/usr/tmp/ac900-' + process.pid;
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
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_EXCEPTION', JSON.stringify(msg.params.exceptionDetails).slice(0, 300)); }
  if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') consoleErrors++;
  if (msg.id && pending.has(msg.id)) { const p = pending.get(msg.id); pending.delete(msg.id); msg.error ? p.rej(new Error(JSON.stringify(msg.error))) : p.res(msg.result); }
};
function send(method, params = {}, sessionId) { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); }
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 500)); return r.result.value; };
async function waitFor(expression, timeout = 12000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(80); } return false; }
const sep = url.includes('?') ? '&' : '?';
async function viewport(w, h, mobile = w < 760, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid);
}
async function go(query, w = 390, h = 844, waitMs = 1400) {
  await viewport(w, h, w < 760);
  await send('Page.navigate', { url: url + sep + query + '&theme=light' }, sid);
  await sleep(waitMs);
  await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('#content .page')");
  await sleep(150);
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
const results = {}; const metrics = {};
function check(name, ok, detail = '') { const text = typeof detail === 'string' ? detail : JSON.stringify(detail); results[name] = { ok: !!ok, detail: text.slice(0, 1200) }; if (!ok) console.error('FAIL', name, detail); }
async function api(pathname, body) {
  const res = await fetch(origin + pathname + (pathname.includes('?') ? '&' : '?') + 't=' + encodeURIComponent(token), body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  const text = await res.text(); let data; try { data = JSON.parse(text); } catch { data = text; }
  return { status: res.status, data };
}

try {
  // ---------- 1. Logo：Zinc + 翡翠「明眸微芽」、更小主体、站点/PWA 同源 ----------
  await go('tab=home', 390, 844);
  const logo = await ev(`(async () => {
    const sym = document.querySelector('#i-logo');
    const brandLogo = document.querySelector('#brand-home .brand-logo');
    const paths = sym ? [...sym.querySelectorAll('path')].map((x) => ({ d: x.getAttribute('d') || '', fill: x.getAttribute('fill') || '', stroke: x.getAttribute('stroke') || '' })) : [];
    const eye = paths.find((p) => /M15\\.2 34\\.2/.test(p.d));
    const leaf = paths.find((p) => /M34\\.2 21/.test(p.d));
    const iconLink = document.querySelector('link[rel~="icon"][type="image/svg+xml"]');
    const manifestLink = document.querySelector('link[rel="manifest"]');
    const appleLink = document.querySelector('link[rel="apple-touch-icon"]');
    const svgText = await (await fetch(iconLink.href)).text();
    const manifestHref = manifestLink.href;
    const manifest = await (await fetch(manifestHref)).json();
    const iconHash = async (buf) => Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256', buf))).slice(0, 5).map((b) => b.toString(16).padStart(2, '0')).join('');
    const iconChecks = [];
    for (const icon of manifest.icons) {
      const u = new URL(icon.src, manifestHref);
      const res = await fetch(u.href); const buf = await res.arrayBuffer();
      iconChecks.push({ sizes: icon.sizes, purpose: icon.purpose, status: res.status, versioned: !!u.searchParams.get('v'), hashOk: u.searchParams.get('v') === await iconHash(buf), bytes: buf.byteLength });
    }
    const imgDims = async (href) => { const img = new Image(); img.src = href; await img.decode(); return { w: img.naturalWidth, h: img.naturalHeight }; };
    const apple = await imgDims(appleLink.href);
    const maskable = manifest.icons.find((x) => x.purpose === 'maskable' && x.sizes === '512x512');
    const maskImg = new Image(); maskImg.src = new URL(maskable.src, manifestHref).href; await maskImg.decode();
    const cv = document.createElement('canvas'); cv.width = cv.height = 512; const cx = cv.getContext('2d'); cx.drawImage(maskImg, 0, 0);
    const corners = [[3, 3], [508, 3], [3, 508], [508, 508]].map(([x, y]) => Array.from(cx.getImageData(x, y, 1, 1).data));
    // 主体光学占比：eye 外框 33.6 × scale / 64
    const anyScale = Number((svgText.match(/translate\\(32 32\\) scale\\(([\\d.]+)\\)/) || [])[1] || 0);
    const maskScale = Number((svgText.match(/scale\\(([\\d.]+)\\)/) || [])[1] || anyScale || 0);
    // icon.svg 与 manifest 中的 any 512 SVG 同源
    const maskSvgRes = await fetch(new URL('icon-maskable.svg?v=' + (manifest.icons.find((x) => x.sizes === 'any' && x.type === 'image/svg+xml')?.src.split('v=')[1] || ''), manifestHref)).catch(() => null);
    return {
      uses: brandLogo?.querySelector('use')?.getAttribute('href') || '',
      hasEye: !!eye, hasLeaf: !!leaf, seedGrad: svgText.includes('acumen-seed') && svgText.includes('#10B981') && svgText.includes('#34D399'),
      zincTile: svgText.includes('#18181B') && svgText.includes('#27272A'),
      noOldPurple: !svgText.includes('#7C6BFF') && !svgText.includes('#573BDD') && !svgText.includes('M10.2 34.2'),
      iconMatchesSymbol: svgText.includes(eye?.d || '__none__') && svgText.includes(leaf?.d || '__none__'),
      iconVersioned: (iconLink.getAttribute('href') || '').includes('?v='),
      manifestVersioned: (manifestLink.getAttribute('href') || '').includes('?v='),
      manifestName: manifest.name, iconChecks, apple, maskableOpaque: corners.every((p) => p[3] === 255),
      anyScale, maskScale, markWidthPct: +(33.6 * anyScale / 64).toFixed(3), maskWidthPct: +(33.6 * maskScale / 64).toFixed(3),
      logoSizes: (() => { const r = brandLogo.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height) }; })(),
      oldBubbleClass: !!document.querySelector('.brand-logo use[href="#i-logo"]') && svgText.includes('M10.2 34.2'),
    };
  })()`);
  check('logo_new_zinc_emerald_mark', logo.uses === '#i-logo' && logo.hasEye && logo.hasLeaf && logo.seedGrad && logo.zincTile && logo.noOldPurple && !logo.oldBubbleClass && logo.logoSizes.w >= 30, logo);
  check('logo_site_pwa_same_source', logo.iconMatchesSymbol && logo.iconVersioned && logo.manifestVersioned && logo.manifestName === '知微 Acumen', logo);
  check('logo_mark_smaller_with_padding', logo.anyScale > 0 && logo.markWidthPct >= 0.5 && logo.markWidthPct <= 0.62 && logo.maskWidthPct >= 0.44 && logo.maskWidthPct <= 0.56, { any: logo.markWidthPct, maskable: logo.maskWidthPct, anyScale: logo.anyScale, maskScale: logo.maskScale });
  check('logo_pwa_icons_complete_and_hashed', logo.apple.w === 180 && logo.apple.h === 180 && logo.maskableOpaque && ['192x192', '512x512'].every((s) => ['any', 'maskable'].every((p) => logo.iconChecks.some((x) => x.sizes === s && x.purpose === p && x.status === 200 && x.versioned && x.hashOk))), logo.iconChecks);
  const fav16 = await ev(`(async () => { const link = document.querySelector('link[rel~="icon"][sizes="16x16"]'); if (!link) return null; const img = new Image(); img.src = link.href; await img.decode(); const c = document.createElement('canvas'); c.width = c.height = 16; const x = c.getContext('2d'); x.drawImage(img, 0, 0); const d = x.getImageData(0, 0, 16, 16).data; let dark = 0, cream = 0, green = 0; for (let i = 0; i < d.length; i += 4) { const [r, g, b] = [d[i], d[i+1], d[i+2]]; if (r < 60 && g < 60 && b < 70) dark++; else if (r > 220 && g > 220 && b > 220) cream++; else if (g > 120 && g > r + 20) green++; } return { w: img.naturalWidth, h: img.naturalHeight, dark, cream, green, versioned: !!link.getAttribute('href').includes('?v=') }; })()`);
  check('logo_favicon16_new_pixel_grid', fav16 && fav16.w === 16 && fav16.h === 16 && fav16.dark > 80 && fav16.cream > 20 && fav16.green > 8 && fav16.versioned, fav16);
  await shot('logo-home-light');

  // ---------- 2. 功能页 OAI 配置 → 打开 AI 供应商专页（同步生效，不依赖重进） ----------
  await go('tab=installed', 390, 844, 1500);
  await waitFor("document.querySelectorAll('.plugin-card').length >= 5", 6000);
  const oaiNav = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    const card = document.querySelector('.plugin-card[data-id="oai"]');
    if (!card) return { missing: true };
    card.click(); await wait(550);
    const opened = document.querySelector('#sheet').classList.contains('open') && document.querySelector('#sheet-title').textContent.includes('OAI');
    const btn = document.querySelector('#sheet-body [data-action="go-oai"]');
    if (!btn) return { opened, missingBtn: true };
    btn.click(); await wait(900);
    const page = document.querySelector('#content .page');
    return { opened, tab: document.body.dataset.tab, search: location.search, sheetOpen: document.querySelector('#sheet').classList.contains('open'), title: page?.querySelector('.page-title')?.textContent || '', tabs: [...document.querySelectorAll('.settings-tab')].map((x) => x.dataset.otab || '') };
  })()`);
  check('oai_provider_nav_from_plugin_sheet_works', !oaiNav.missing && oaiNav.opened && oaiNav.tab === 'oai' && !oaiNav.sheetOpen && /tab=oai/.test(oaiNav.search) && oaiNav.title === 'AI 供应商与房间' && oaiNav.tabs.join(',') === 'providers,rooms,inbox', oaiNav);
  await shot('oai-page-from-sheet');

  // 从配置页进入插件弹层再打开 AI 供应商专页
  await go('tab=config', 390, 844, 1500);
  await waitFor("!!document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"oai\"]')", 5000);
  const oaiNav2 = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    document.querySelector('[data-action="open-plugin-config"][data-id="oai"]').click(); await wait(550);
    const btn = document.querySelector('#sheet-body [data-action="go-oai"]'); if (!btn) return { missingBtn: true };
    btn.click(); await wait(900);
    return { tab: document.body.dataset.tab, search: location.search, sheetOpen: document.querySelector('#sheet').classList.contains('open'), providers: document.querySelector('.page-title')?.textContent || '', historyState: history.state?.tab || '' };
  })()`);
  check('oai_provider_nav_from_config_tab_works', oaiNav2.tab === 'oai' && !oaiNav2.sheetOpen && /tab=oai/.test(oaiNav2.search) && oaiNav2.providers === 'AI 供应商与房间', oaiNav2);

  // ---------- 3. 配置定位栏 / 滚动高亮 / 进度 / 回到顶部（移动） ----------
  await go('plugin=oai', 390, 844, 1600);
  await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body .cfg-toolbar')", 6000);
  await sleep(300);
  const navMobile = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    const body = document.querySelector('#sheet-body');
    const toolbar = body.querySelector('.cfg-toolbar');
    const locator = body.querySelector('.cfg-locator');
    const fab = document.querySelector('#sheet-backtop');
    const locatorLinks = [...body.querySelectorAll('.cfg-locator-link')];
    const initial = {
      locatorDisplay: getComputedStyle(locator).display,
      links: locatorLinks.length,
      labels: locatorLinks.map((x) => x.textContent.trim().replace(/\\d+$/, '')),
      activeLocator: document.querySelectorAll('.cfg-locator-link.active').length,
      activeRail: document.querySelectorAll('.cfg-section-link.active').length,
      fabShown: fab.classList.contains('show'),
      toolbarH: Math.round(toolbar.getBoundingClientRect().height),
      toolbarPinned: getComputedStyle(toolbar).position === 'sticky',
      progress: body.querySelector('[data-cfg-progress]')?.style.transform || '',
    };
    body.scrollTop = Math.round((body.scrollHeight - body.clientHeight) * 0.55);
    await wait(450);
    const mid = {
      scrollTop: Math.round(body.scrollTop),
      activeLocator: [...body.querySelectorAll('.cfg-locator-link.active')].map((x) => x.textContent.trim().replace(/\\d+$/, '')),
      activeRail: [...body.querySelectorAll('.cfg-section-link.active')].map((x) => x.textContent.trim()),
      fabShown: fab.classList.contains('show'),
      fabVisible: getComputedStyle(fab).visibility,
      fabH: Math.round(fab.getBoundingClientRect().height),
      progress: body.querySelector('[data-cfg-progress]')?.style.transform || '',
      toolbarGap: Math.round(toolbar.getBoundingClientRect().top - body.getBoundingClientRect().top),
      toolbarHit: (() => { const tr = toolbar.getBoundingClientRect(); const hit = document.elementFromPoint(tr.left + tr.width / 2, tr.top + tr.height / 2); return !!(hit && hit.closest('.cfg-toolbar')); })(),
    };
    const targetLink = locatorLinks[Math.min(2, locatorLinks.length - 1)];
    const targetId = targetLink.dataset.target;
    targetLink.click(); await wait(850);
    const target = document.getElementById(targetId);
    const jumped = {
      active: [...body.querySelectorAll('.cfg-locator-link.active')].map((x) => x.textContent.trim().replace(/\\d+$/, '')),
      activeRailCount: document.querySelectorAll('.cfg-section-link.active').length,
      targetGap: target ? Math.round(target.getBoundingClientRect().top - toolbar.getBoundingClientRect().bottom) : null,
      scrollTop: Math.round(body.scrollTop),
    };
    fab.click(); await wait(900);
    const top = {
      scrollTop: Math.round(body.scrollTop),
      fabShown: fab.classList.contains('show'),
      activeLocator: [...body.querySelectorAll('.cfg-locator-link.active')].map((x) => x.textContent.trim().replace(/\\d+$/, '')),
      activeRailCount: document.querySelectorAll('.cfg-section-link.active').length,
    };
    // 仅用键盘/按钮逻辑：顶部按钮
    body.scrollTop = Math.round(body.scrollHeight * 0.5); await wait(300);
    document.querySelector('.cfg-locator-top')?.click(); await wait(900);
    const topBtn = { scrollTop: Math.round(body.scrollTop), fabShown: fab.classList.contains('show') };
    return { initial, mid, jumped, top, topBtn };
  })()`);
  metrics.configNavMobile = navMobile;
  check('config_locator_present_and_active', navMobile.initial.locatorDisplay === 'flex' && navMobile.initial.links >= 5 && navMobile.initial.activeLocator === 1 && navMobile.initial.activeRail === 1 && !navMobile.initial.fabShown && navMobile.initial.toolbarPinned, navMobile.initial);
  check('config_scroll_spy_and_progress', navMobile.mid.scrollTop > 200 && navMobile.mid.activeLocator.length === 1 && navMobile.mid.activeRail.length === 1 && navMobile.mid.activeRail[0].startsWith(navMobile.mid.activeLocator[0]) && navMobile.mid.fabShown && navMobile.mid.fabVisible === 'visible' && navMobile.mid.fabH >= 44 && /scaleX\(0\.[1-9]/.test(navMobile.mid.progress) && Math.abs(navMobile.mid.toolbarGap) <= 2 && navMobile.mid.toolbarHit, navMobile.mid);
  check('config_locator_jump_scrolls_below_toolbar', navMobile.jumped.active.length === 1 && navMobile.jumped.activeRailCount === 1 && navMobile.jumped.targetGap !== null && navMobile.jumped.targetGap >= 0 && navMobile.jumped.targetGap <= 40 && navMobile.jumped.scrollTop > 100, navMobile.jumped);
  check('config_back_to_top_float_and_locator_button', navMobile.top.scrollTop <= 2 && !navMobile.top.fabShown && navMobile.top.activeLocator.length === 1 && navMobile.topBtn.scrollTop <= 2 && !navMobile.topBtn.fabShown, { top: navMobile.top, topBtn: navMobile.topBtn });
  await shot('config-oai-mobile');
  // 顶部按钮在滚动后仍可见可点（回到顶部功能）
  const locatorTopVisible = await ev(`(() => { const body = document.querySelector('#sheet-body'); body.scrollTop = 900; return new Promise((r) => setTimeout(() => { const b = body.querySelector('.cfg-locator-top'); const br = b.getBoundingClientRect(); const bodyR = body.getBoundingClientRect(); const hit = document.elementFromPoint(br.left + br.width / 2, br.top + br.height / 2); r({ visible: br.top >= bodyR.top && br.bottom <= bodyR.bottom && !!(hit && hit.closest('.cfg-locator-top')), h: Math.round(br.height) }); }, 350)); })()`);
  check('config_locator_top_always_reachable', locatorTopVisible.visible && locatorTopVisible.h >= 44, locatorTopVisible);

  // 桌面：左侧分区栏 sticky + 高亮 + 顶部按钮
  await go('plugin=oai', 1280, 900, 1600);
  await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body .cfg-rail')", 6000);
  await sleep(300);
  const navDesktop = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    const body = document.querySelector('#sheet-body');
    const rail = body.querySelector('.cfg-rail');
    const locator = body.querySelector('.cfg-locator');
    const links = [...body.querySelectorAll('.cfg-section-link')];
    body.scrollTop = Math.round(body.scrollHeight * 0.55); await wait(450);
    const mid = { active: links.filter((x) => x.classList.contains('active')).map((x) => x.textContent.trim()), activeCount: links.filter((x) => x.classList.contains('active')).length, fab: document.querySelector('#sheet-backtop').classList.contains('show') };
    links[links.length - 1].click(); await wait(850);
    const advOpen = body.querySelector('details.cfg-advanced')?.open;
    const scrollAfter = body.scrollTop;
    body.querySelector('.cfg-rail-top')?.click(); await wait(900);
    return { railDisplay: getComputedStyle(rail).display, railW: Math.round(rail.getBoundingClientRect().width), locatorDisplay: locator ? getComputedStyle(locator).display : 'none', links: links.length, mid, advOpen, scrollAfter, scrollTop: Math.round(body.scrollTop) };
  })()`);
  metrics.configNavDesktop = navDesktop;
  check('config_desktop_rail_spy_and_top', navDesktop.railDisplay !== 'none' && navDesktop.railW > 120 && navDesktop.locatorDisplay === 'none' && navDesktop.mid.activeCount === 1 && navDesktop.mid.fab && navDesktop.advOpen && navDesktop.scrollAfter > 100 && navDesktop.scrollTop <= 2, navDesktop);
  await shot('config-oai-desktop');

  // ---------- 4. 点歌 Cookie 从视频解析一键同步 ----------
  const setSource = await api('/api/plugins/video_parse/config', { config: { cookie: 'SESSDATA=ui-fixture-cookie' } });
  check('song_sync_source_saved', setSource.status === 200 && setSource.data?.report?.ok === true, { status: setSource.status, changed: setSource.data?.report?.changed_fields });
  // 重置 song 为未设置，确保同步有实际改动
  await api('/api/plugins/song/config', { config: { bilibili_cookie: '' } });
  await go('plugin=song', 390, 844, 1600);
  await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body [data-action=\"pro-sync-field\"]')", 6000);
  await sleep(250);
  const syncBefore = await ev(`(() => {
    const body = document.querySelector('#sheet-body'); const field = body.querySelector('.p-field[data-field-key="bilibili_cookie"]');
    const input = field?.querySelector('input'); const btn = field?.querySelector('[data-action="pro-sync-field"]');
    return { widget: field?.dataset.widget, inputType: input?.type, inputValue: input?.value || '', hasClear: !!field?.querySelector('[data-action="clear-secret"]'), btnText: btn?.textContent.trim() || '', btnDisabled: !!btn?.disabled, status: field?.querySelector('[data-sync-status]')?.textContent.trim() || '', locator: body.querySelectorAll('.cfg-locator-link').length, rail: body.querySelectorAll('.cfg-section-link').length };
  })()`);
  check('song_cookie_is_secret_with_sync_button', syncBefore.widget === 'secret' && syncBefore.inputType === 'password' && syncBefore.inputValue === '' && syncBefore.btnText === '从视频解析同步' && !syncBefore.btnDisabled && syncBefore.status.includes('已配置'), syncBefore);
  const syncAfter = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    document.querySelector('#sheet-body .p-field[data-field-key="bilibili_cookie"] [data-action="pro-sync-field"]').click();
    await wait(1600);
    const token = localStorage.getItem('acumen_token') || new URLSearchParams(location.search).get('t') || '';
    const st = await (await fetch('/api/state?t=' + encodeURIComponent(token))).json();
    const song = st.plugins.find((p) => p.id === 'song');
    const field = document.querySelector('#sheet-body .p-field[data-field-key="bilibili_cookie"]');
    return { toast: document.querySelector('#toast').textContent, placeholder: field?.querySelector('input')?.placeholder || '', inputValue: field?.querySelector('input')?.value || '', clearBtn: !!field?.querySelector('[data-action="clear-secret"]'), status: field?.querySelector('[data-sync-status]')?.textContent.trim() || '', songCookie: song?.features?.[0]?.config?.bilibili_cookie, savebarDirty: document.querySelector('#sheet-savebar .savebar-info')?.textContent.includes('未保存') || false, toastText: document.querySelector('#toast').className };
  })()`);
  check('song_cookie_one_click_sync_saves_and_masks', syncAfter.toast.includes('已从「视频解析」同步') && syncAfter.placeholder.includes('已保存') && syncAfter.inputValue === '' && syncAfter.clearBtn && syncAfter.songCookie === '********' && !syncAfter.savebarDirty, syncAfter);
  await shot('song-config-synced');
  // 源未配置时的错误引导：清空源，重载页面打开 song 配置
  await api('/api/plugins/video_parse/config', { config: { cookie: '' } });
  await go('plugin=song', 390, 844, 1600);
  await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body [data-action=\"pro-sync-field\"]')", 6000);
  const syncMissing = await ev(`(async () => {
    const wait = (ms) => new Promise(r => setTimeout(r, ms));
    const field = document.querySelector('#sheet-body .p-field[data-field-key="bilibili_cookie"]');
    const status = field?.querySelector('[data-sync-status]')?.textContent.trim() || '';
    const link = field?.querySelector('.p-sync-open');
    field?.querySelector('[data-action="pro-sync-field"]')?.click(); await wait(900);
    return { status, hasOpen: !!link, linkText: link?.textContent.trim() || '', toast: document.querySelector('#toast').textContent, stillOpen: document.querySelector('#sheet').classList.contains('open') };
  })()`);
  check('song_sync_missing_source_guides_user', syncMissing.status.includes('还没有配置') && syncMissing.hasOpen && syncMissing.linkText.includes('去配置视频解析') && /视频解析.*还没有配置|还没有配置.*Cookie/.test(syncMissing.toast) && syncMissing.stillOpen, syncMissing);

  // ---------- 5. 运行状态空态绿色图标居中 ----------
  await go('tab=recovery', 390, 844, 1600);
  await waitFor("!!document.querySelector('.recovery-alert')", 6000);
  const recovery = await ev(`(() => {
    const alert = document.querySelector('.recovery-alert.recovery-ok');
    if (!alert) return { none: true, text: document.querySelector('.recovery-alert')?.textContent || '' };
    const icon = alert.querySelector('.recovery-alert-icon.ok'), text = alert.querySelector('.recovery-alert-text');
    const ir = icon.getBoundingClientRect(), tr = text.getBoundingClientRect(), ar = alert.getBoundingClientRect();
    const cs = getComputedStyle(icon);
    return { none: false, iconH: Math.round(ir.height), textH: Math.round(tr.height), centerDelta: +((ir.top + ir.height / 2) - (tr.top + tr.height / 2)).toFixed(2), align: getComputedStyle(alert.querySelector('.recovery-alert-head')).alignItems, bg: cs.backgroundColor, color: cs.color, alertH: Math.round(ar.height) };
  })()`);
  check('recovery_ok_icon_vertically_centered', !recovery.none && recovery.align === 'center' && Math.abs(recovery.centerDelta) <= 1 && recovery.iconH >= 24 && recovery.bg !== recovery.color, recovery);
  await shot('recovery-centered');

  check('zero_js_errors', jsErrors === 0 && consoleErrors === 0, { jsErrors, consoleErrors });
} catch (e) {
  check('script_completed', false, (e && e.stack) || String(e));
} finally {
  const failed = Object.entries(results).filter(([, v]) => !v.ok).map(([k]) => k);
  const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed, results, metrics };
  if (outJson) fs.writeFileSync(outJson, JSON.stringify(payload, null, 2) + '\n');
  console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed }));
  try { ws.close(); } catch {}
  try { chrome.kill(); } catch {}
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
  process.exit(failed.length ? 1 : 0);
}
