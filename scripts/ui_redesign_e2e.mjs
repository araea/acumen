#!/usr/bin/env node
// 知微 3.13.0 Web UI 工作台与编辑体验真实 Chromium 验收：
// 360/390/1280、大字号、平铺筛选、统一分类、状态感知详情、恢复页排版、折叠专业信息、
// 手势（边缘右滑开抽屉/左滑关抽屉/主区横滑切换）、键盘等价、PWA 安装性与新品牌图标。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_redesign_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
const origin = new URL(url).origin;
const token = new URL(url).searchParams.get('t') || '';
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const sep = url.includes('?') ? '&' : '?';
const port = 9520 + (process.pid % 180);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-redesign-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() {
  for (let i = 0; i < 200; i++) {
    try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {}
    await sleep(100);
  }
  throw new Error('chromium devtools did not start');
}
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0; let consoleErrors = [];
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors += 1; console.error('JS_EXCEPTION ' + JSON.stringify(msg.params.exceptionDetails).slice(0, 300)); }
  if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') consoleErrors.push(String((msg.params.args || []).map((a) => a.value || a.description || '').join(' ')).slice(0, 200));
  if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); }
};
function send(method, params = {}, sessionId) {
  const id = ++seq;
  return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); });
}
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Network.enable', {}, sid);
async function ev(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
  return r.result.value;
}
async function waitFor(expression, timeout = 12000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try { if (await ev(expression)) return true; } catch {}
    await sleep(140);
  }
  return false;
}
async function viewport(width, height, dpr = 2, mobile = true) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: dpr, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
}
async function nav(tab, extra = '', wait = 2200) {
  await send('Page.navigate', { url: url + sep + 'tab=' + encodeURIComponent(tab) + (extra ? '&' + extra : '') }, sid);
  await sleep(wait);
}
async function shot(name) {
  if (!outDir) return;
  const res = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.writeFileSync(path.join(outDir, name), Buffer.from(res.data, 'base64'));
}
const results = {};
function check(name, cond, detail) {
  results[name] = { ok: !!cond, detail };
  console.log((cond ? 'PASS ' : 'FAIL ') + name + ' :: ' + JSON.stringify(detail).slice(0, 240));
}
async function api(pathname, body) {
  const headers = { 'content-type': 'application/json' };
  const targetUrl = origin + pathname + (pathname.includes('?') ? '&' : '?') + 't=' + encodeURIComponent(token);
  const r = await fetch(targetUrl, { method: body === undefined ? 'GET' : 'POST', headers, body: body === undefined ? undefined : JSON.stringify(body) });
  let json = null; try { json = await r.json(); } catch {}
  return { status: r.status, json };
}
const swipePage = (sel, x1, y1, x2, y2, steps) => ev("(async () => { const target = document.querySelector(" + JSON.stringify(sel) + "); if (!target) return false; const fire = (type, x, y) => target.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 7, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); fire('pointerdown', " + x1 + ", " + y1 + "); for (let i = 1; i <= " + steps + "; i++) { await new Promise((r) => setTimeout(r, 18)); const k = i / " + steps + "; fire('pointermove', " + x1 + " + (" + (x2 - x1) + ") * k, " + y1 + " + (" + (y2 - y1) + ") * k); } await new Promise((r) => setTimeout(r, 18)); fire('pointerup', " + x2 + ", " + y2 + "); return true; })()");

const expectedSections = { ai_news: 'feed', ambient: 'chat', anti_recall: 'group', autoreply: 'group', channel_info: 'system', echo: 'system', essence: 'group', gif: 'media', gles: 'system', group_title: 'group', help: 'system', image_split: 'media', keyword_guard: 'group', live_remind: 'feed', lurker: 'group', markdown: 'media', media: 'media', oai: 'ai', qr_scan: 'media', recall: 'chat', repeater: 'chat', song: 'chat', stats: 'group', sticker: 'chat', video_parse: 'media', webshot: 'media', welcome: 'group', wordcloud: 'media' };
const expectedLabel = { ai: 'AI 智能', chat: '群聊互动', group: '群聊管理', media: '图片与视频', feed: '资讯与提醒', system: '系统与工具' };

try {
  // ---------- 1. 360px 已安装：平铺筛选、统一分类、品牌 ----------
  await viewport(360, 780);
  await nav('installed', 'theme=light', 2800);
  await waitFor("document.querySelectorAll('.plugin-card').length >= 10", 10000);
  const filters = await ev("(() => { const panel = document.querySelector('.filter-panel'); const det = panel && panel.querySelector('details.filter-options'); if (det) det.open = true; const chips = Array.from(document.querySelectorAll('.filter-chip')); const quicks = Array.from(document.querySelectorAll('.quick-chip')); const vis = (el) => { const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0 && r.left >= -1 && r.right <= innerWidth + 1; }; const gridOver = Array.from(document.querySelectorAll('.filter-grid,.quick-grid,.filter-panel,.filter-block')).some((e) => e.scrollWidth > e.clientWidth + 1); return { oldScroll: document.querySelectorAll('.filter-scroll').length, panel: !!panel, folded: !!det && det.open, chipCount: chips.length, quickCount: quicks.length, labels: chips.map((c) => c.textContent.trim()), allVisible: chips.concat(quicks).every(vis), gridOver, docOver: document.documentElement.scrollWidth - innerWidth, cssOverflow: panel ? getComputedStyle(panel.querySelector('.filter-grid')).overflowX : '' }; })()");
  check('filters.flat_no_hscroll', filters.oldScroll === 0 && filters.panel && filters.chipCount >= 4 && filters.chipCount <= 7 && filters.quickCount >= 4 && filters.allVisible && !filters.gridOver && filters.docOver <= 1, filters);
  check('filters.all_labels_canonical', filters.labels.every((x) => ['全部', 'AI 智能', '群聊互动', '群聊管理', '图片与视频', '资讯与提醒', '系统与工具'].some((l) => x.startsWith(l))), filters.labels);
  const brand = await ev("(() => { const svgs = Array.from(document.querySelectorAll('.brand-logo')); const sym = document.querySelector('#i-logo'); return { logos: svgs.length, uses: svgs.every((s) => { const u = s.querySelector('use'); return u && u.getAttribute('href') === '#i-logo'; }), sym: !!sym, drawerLogo: !!document.querySelector('#nav-drawer .brand-logo use[href=\"#i-logo\"]'), size: svgs[0] ? Math.round(svgs[0].getBoundingClientRect().width) : 0 }; })()");
  check('brand.new_logo_unified', brand.logos >= 2 && brand.uses && brand.sym && brand.drawerLogo && brand.size >= 36, brand);
  const taxonomy = await ev("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const map = " + JSON.stringify(expectedSections) + "; const badP = (d.plugins || []).filter((p) => map[p.id] && p.section !== map[p.id]).map((p) => p.id + ':' + p.section); const badC = (d.catalog || []).filter((e) => map[e.id] && e.section !== map[e.id]).map((e) => e.id + ':' + e.section); return { plugins: (d.plugins || []).length, catalog: (d.catalog || []).length, badP, badC, presentLabels: Array.from(new Set((d.plugins || []).map((p) => map[p.id]).filter(Boolean))) }; })()");
  check('taxonomy.manifests_catalog_aligned', taxonomy.plugins >= 5 && taxonomy.catalog >= 5 && taxonomy.badP.length === 0 && taxonomy.badC.length === 0, taxonomy);
  const presentNames = taxonomy.presentLabels.map((k) => expectedLabel[k]);
  check('filters.present_categories_complete', presentNames.length >= 4 && presentNames.every((l) => filters.labels.some((x) => x.startsWith(l))), { presentNames, labels: filters.labels });
  const cardSections = await ev("(() => { const out = {}; document.querySelectorAll('.plugin-card').forEach((card) => { const chip = card.querySelector('.section-chip'); if (card.dataset.id && chip) out[card.dataset.id] = chip.textContent.trim(); }); return out; })()");
  check('taxonomy.installed_cards_by_task', Object.keys(cardSections).length >= 5 && Object.entries(cardSections).every(([id, v]) => v === expectedLabel[expectedSections[id]]), cardSections);
  if (outDir) await shot('redesign-installed-light-360.png');

  // 筛选交互：点分类、快捷、清除
  const filterFlow = await ev("(async () => { const wait = (ms) => new Promise((r) => setTimeout(r, ms)); const all = document.querySelectorAll('.plugin-card:not([hidden])').length; const chip = Array.from(document.querySelectorAll('.filter-chip')).find((b) => b.dataset.section === 'media'); chip.click(); await wait(160); const media = document.querySelectorAll('.plugin-card:not([hidden])').length; const labels = Array.from(document.querySelectorAll('.plugin-card:not([hidden]) .section-chip')).map((x) => x.textContent.trim()); const clear = document.querySelector('[data-action=\"clear-filters\"]'); clear.click(); await wait(160); const restored = document.querySelectorAll('.plugin-card:not([hidden])').length; return { all, media, okLabels: labels.every((x) => x === '图片与视频'), restored }; })()");
  check('filters.flow_works_and_clears', filterFlow.all >= 5 && filterFlow.media > 0 && filterFlow.media < filterFlow.all && filterFlow.okLabels && filterFlow.restored === filterFlow.all, filterFlow);
  const layout = await ev("(() => { const sum = document.querySelector('.filter-options > summary'); const sr = sum.getBoundingClientRect(); const centers = Array.from(sum.children).map((e) => { const r = e.getBoundingClientRect(); return r.width ? (r.top + r.height / 2) : null; }).filter((v) => v !== null); const aligned = centers.length >= 3 && centers.every((y) => Math.abs(y - (sr.top + sr.height / 2)) < 8); const groups = Array.from(document.querySelectorAll('.installed-page .feature-group')); const rows = Array.from(document.querySelectorAll('.installed-page .plugin-card')); const hs = rows.map((r) => r.getBoundingClientRect().height); const grid = document.querySelector('.installed-page .feature-grid'); const gr = grid ? getComputedStyle(grid) : null; return { summaryH: Math.round(sr.height), aligned, groups: groups.length, rows: rows.length, maxRow: Math.round(Math.max(...hs)), avgRow: Math.round(hs.reduce((a, b) => a + b, 0) / Math.max(1, hs.length)), panelRadius: gr ? parseFloat(gr.borderTopLeftRadius) : 0, heading: (document.querySelector('.library-heading h2') || {}).textContent || '', stats: (document.querySelector('.library-heading p') || {}).textContent || '', hiddenChips: rows.every((r) => { const c = r.querySelector('.section-chip'); return c && getComputedStyle(c).display === 'none'; }) }; })()");
  check('library.grouped_panel_layout', layout.summaryH >= 48 && layout.summaryH <= 64 && layout.aligned && layout.groups >= 5 && layout.rows >= 8 && layout.maxRow <= 116 && layout.avgRow <= 96 && layout.panelRadius >= 20 && layout.heading.includes('我的功能') && layout.stats.includes('已启用') && layout.hiddenChips, layout);
  const expanded = await ev("(async () => { const wait = (ms) => new Promise((r) => setTimeout(r, ms)); const det = document.querySelector('.filter-options'); det.open = true; await wait(280); const body = det.querySelector('.filter-body'); const br = body.getBoundingClientRect(); const chips = Array.from(det.querySelectorAll('.filter-chip, .quick-chip')); const sel = det.querySelector('#plugin-sort'); const inside = chips.every((c) => { const r = c.getBoundingClientRect(); return r.width > 0 && r.height >= 44 && r.left >= br.left - 1 && r.right <= br.right + 1; }); const result = { display: getComputedStyle(body).display, wrap: getComputedStyle(det.querySelector('.filter-grid')).flexWrap, bodyH: Math.round(br.height), chips: chips.length, inside, selH: sel ? Math.round(sel.getBoundingClientRect().height) : 0, selVal: sel ? sel.value : '', over: document.documentElement.scrollWidth - innerWidth }; det.open = false; return result; })()");
  check('filters.expanded_panel_controls', expanded.display === 'grid' && expanded.wrap === 'wrap' && expanded.bodyH >= 220 && expanded.chips >= 11 && expanded.inside && expanded.selH >= 44 && expanded.selVal === 'default' && expanded.over <= 1, expanded);

  // ---------- 2. 可获取：状态感知详情 ----------
  await api('/api/plugins/echo/enable', { enabled: true });
  await api('/api/plugins/echo/lock', { pinned: false });
  await nav('available', 'theme=light', 2400);
  await waitFor("document.querySelectorAll('.avail-row').length >= 4", 12000);
  const avail = await ev("(() => { const rows = Array.from(document.querySelectorAll('.avail-row')); const groups = Array.from(document.querySelectorAll('.avail-group .avail-group-head h3')).map((x) => x.textContent.trim()); return { rows: rows.length, groups, descs: document.querySelectorAll('.avail-group-desc').length, rec: !!document.querySelector('.recommend-card'), over: document.documentElement.scrollWidth - innerWidth, pwa: !!document.querySelector('.filter-panel .filter-grid') }; })()");
  check('available.grouped_by_task_and_flat_filters', avail.rows >= 5 && avail.groups.length >= 5 && avail.groups.every((g) => Object.values(expectedLabel).includes(g)) && avail.descs >= 5 && avail.over <= 1 && avail.pwa, avail);
  const openCat = async (id) => {
    await ev("(() => { const b = document.querySelector('[data-action=\"show-catalog-detail\"][data-id=\"" + id + "\"]'); if (b) b.click(); return !!b; })()");
    await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body .catalog-detail')", 5000);
    return ev("(() => { const p = document.querySelector('#sheet-body .catalog-actions .tonal-btn.primary'); return { open: document.querySelector('#sheet').classList.contains('open'), chip: (document.querySelector('#sheet-body .detail-status .chip') || {}).textContent || '', text: (document.querySelector('#sheet-body .detail-status') || {}).innerText || '', primary: p ? p.textContent.trim() : '', action: p ? p.dataset.action : '', stateText: document.querySelector('#sheet-body').innerText.slice(0, 300) }; })()");
  };
  const closeSheet = async () => { await ev("document.querySelector('#sheet-close').click()"); await sleep(420); };
  const detailLatest = await openCat('echo');
  check('catalog_detail.installed_latest_not_confirm_install', detailLatest.open && detailLatest.chip.includes('已安装') && detailLatest.chip.includes('最新') && detailLatest.primary !== '确认安装' && detailLatest.action !== 'install-from-repo' && !detailLatest.text.includes('确认安装'), detailLatest);
  if (outDir) await shot('redesign-catalog-installed-light.png');
  await closeSheet();

  // 已停用：重新启用
  await api('/api/plugins/echo/enable', { enabled: false });
  await nav('available', 'theme=light', 1800);
  await waitFor("document.querySelectorAll('.avail-row').length >= 4", 10000);
  const detailDisabled = await openCat('echo');
  check('catalog_detail.disabled_primary_reenable', detailDisabled.chip.includes('已停用') && detailDisabled.action === 'enable-plugin' && detailDisabled.primary.includes('重新启用'), detailDisabled);
  await ev("document.querySelector('#sheet-body .catalog-actions .tonal-btn.primary').click()");
  const reenabled = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const p = (d.plugins || []).find((x) => x.id === 'echo'); return p && p.features.every((f) => f.enabled); })()", 8000);
  check('catalog_detail.reenable_action_works', reenabled, reenabled);
  await closeSheet();

  // 已锁版：解除锁版
  await api('/api/plugins/echo/lock', { pinned: true });
  await nav('available', 'theme=light', 1800);
  await waitFor("document.querySelectorAll('.avail-row').length >= 4", 10000);
  const detailPinned = await openCat('echo');
  check('catalog_detail.pinned_primary_unlock', detailPinned.chip.includes('已锁版') && detailPinned.action === 'lock-plugin' && detailPinned.primary.includes('解除锁版'), detailPinned);
  await ev("document.querySelector('#sheet-body .catalog-actions .tonal-btn.primary').click()");
  const unlocked = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const p = (d.plugins || []).find((x) => x.id === 'echo'); return p && !p.pinned; })()", 8000);
  check('catalog_detail.unlock_action_works', unlocked, unlocked);
  await closeSheet();

  // 有面板：主操作打开面板/专页
  const panelId = await ev("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const p = (d.plugins || []).find((x) => (x.panels || []).length && !['ambient', 'oai'].includes(x.id)); return p ? p.id : 'welcome'; })()");
  const detailPanel = await openCat(panelId);
  check('catalog_detail.panel_primary_open', detailPanel.chip.includes('最新') && ['open-panel', 'go-ambient', 'go-oai', 'open-plugin-config'].includes(detailPanel.action) && /打开|配置|设置/.test(detailPanel.primary), detailPanel);
  await closeSheet();
  const updId = await ev("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const pkgs = new Map((d.plugins || []).map((p) => [p.id, p])); const e = (d.catalog || []).find((x) => pkgs.has(x.id) && ((x.version_epoch || 0) > (pkgs.get(x.id).version_epoch || 0) || (x.version !== pkgs.get(x.id).version))); return e ? e.id : ''; })()");
  if (updId) {
    const detailUpd = await openCat(updId);
    check('catalog_detail.update_primary_target_version', detailUpd.chip.includes('有新版本') && detailUpd.action === 'install-from-repo' && detailUpd.primary.includes('更新到 v'), detailUpd);
    await closeSheet();
  }

  // 未安装：主操作安装，安装后可恢复最新态
  await api('/api/plugins/echo/remove', {});
  await nav('available', 'theme=light', 1800);
  await waitFor("document.querySelectorAll('.avail-row').length >= 4", 10000);
  const detailMissing = await openCat('echo');
  check('catalog_detail.missing_primary_install', detailMissing.chip.includes('未安装') && detailMissing.action === 'install-from-repo' && detailMissing.primary.includes('安装'), detailMissing);
  await ev("document.querySelector('#sheet-body .catalog-actions .tonal-btn.primary').click()");
  await waitFor("!document.querySelector('#confirm-dialog').hidden", 4000);
  await ev("document.querySelector('#confirm-ok').click()");
  const reinstalled = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); return (d.plugins || []).some((x) => x.id === 'echo'); })()", 15000);
  check('catalog_detail.install_action_works', reinstalled, reinstalled);
  await api('/api/plugins/echo/enable', { enabled: true });
  await closeSheet();

  // 推荐卡（仅当有未安装项时出现）
  const hasMissing = await ev("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const ids = new Set((d.plugins || []).map((p) => p.id)); return (d.catalog || []).some((e) => !ids.has(e.id)); })()");
  if (hasMissing) check('available.recommend_card_for_missing', avail.rec, avail.rec);

  // ---------- 3. 插件详情：主操作前置、管理折叠、权限白话 ----------
  await nav('installed', 'theme=light', 2200);
  await waitFor("document.querySelectorAll('.plugin-card').length >= 10", 10000);
  await ev("document.querySelector('.plugin-card[data-id=\"echo\"]').click()");
  const sheetOpen = await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body .plugin-hero')", 5000);
  const psheet = await ev("(() => { const body = document.querySelector('#sheet-body'); const hero = body.querySelector('.plugin-hero'); const manage = body.querySelector('details.plugin-manage'); const primary = hero ? hero.querySelector('.plugin-actions .tonal-btn.primary') : null; return { hero: !!hero, primary: primary ? primary.textContent.trim() : '', manageExists: !!manage, manageOpen: manage ? manage.open : true, heroRemove: !!hero && !!hero.querySelector('[data-action=\"remove-plugin\"]'), heroLock: !!hero && !!hero.querySelector('[data-action=\"lock-plugin\"]') }; })()");
  check('plugin_sheet.hero_primary_and_manage_folded', sheetOpen && psheet.hero && psheet.primary.length > 0 && !psheet.manageOpen && !psheet.heroRemove && !psheet.heroLock, psheet);
  await ev("(() => { const d = document.querySelector('#sheet-body details.plugin-manage'); if (d) d.open = true; return true; })()");
  await sleep(120);
  const manage = await ev("(() => { const d = document.querySelector('#sheet-body details.plugin-manage'); return { remove: !!d.querySelector('[data-action=\"remove-plugin\"]'), lock: !!d.querySelector('[data-action=\"lock-plugin\"]'), permPlain: Array.from(d.querySelectorAll('.perm-item')).map((x) => x.textContent.trim()), raw: d.querySelectorAll('.card-meta .chip').length, help: d.querySelectorAll('.list-plain li').length }; })()");
  check('plugin_sheet.manage_actions_and_plain_permissions', manage.remove && manage.lock && manage.permPlain.length >= 1 && !manage.permPlain.some((x) => /^(send_|message_|history_|kv$)/.test(x)) && manage.raw >= 2, manage);
  await closeSheet();
  await nav('home', 'theme=light', 1800);
  await waitFor("!!document.querySelector('.home-page')", 6000);
  const recent = await ev('(() => { const row = document.querySelector(".home-page .home-feature[data-id=echo]"); const heading = Array.from(document.querySelectorAll(".home-page .work-heading h2, .home-page .home-section-head h2")).map((h) => h.textContent.trim()); return { hasEcho: !!row, text: row ? row.innerText.replace(/\s+/g, " ").trim().slice(0, 48) : "", heading }; })()');
  check('home.recently_used_feature', recent.hasEcho && recent.heading.includes('最近与常用'), recent);

  // ---------- 4. 恢复页：概览与主操作一体化、高级诊断折叠 ----------
  await nav('recovery', 'theme=light', 2000);
  const rec = await ev("(() => { const alert = document.querySelector('.recovery-alert'); const act = alert && alert.querySelector('.recovery-alert-action'); const btn = alert && alert.querySelector('.recovery-alert-action button, .recovery-alert-action [data-action]'); const adv = document.querySelector('details.recovery-adv'); const headings = Array.from(document.querySelectorAll('#content .section-head h2')).map((h) => h.textContent.trim()); const alertRect = alert ? alert.getBoundingClientRect() : null; const btnRect = btn ? btn.getBoundingClientRect() : null; return { alert: !!alert, actInAlert: !!act && !!btn, action: btn ? btn.dataset.action : '', inside: btnRect && alertRect ? (btnRect.left >= alertRect.left - 1 && btnRect.right <= alertRect.right + 1 && btnRect.top >= alertRect.top - 1) : false, btnW: btnRect ? Math.round(btnRect.width) : 0, alertW: alertRect ? Math.round(alertRect.width) : 0, adv: !!adv, advOpen: adv ? adv.open : true, summary: adv ? adv.querySelector('summary').textContent : '', headings, over: document.documentElement.scrollWidth - innerWidth }; })()");
  if (rec.action) {
    check('recovery.action_in_overview_header', rec.alert && rec.actInAlert && rec.inside && rec.btnW > 80, rec);
    if (outDir) await shot('redesign-recovery-failures-light-360.png');
    await ev("document.querySelector('.recovery-alert-action button, .recovery-alert-action [data-action]').click()");
    const scrolled = await waitFor("(() => { const el = document.querySelector('#failed-section'); if (!el) return false; const r = el.getBoundingClientRect(); return r.top >= -8 && r.top < innerHeight * 0.6; })()", 3000);
    check('recovery.action_scrolls_to_failures', scrolled, scrolled);
  } else {
    const okCard = await ev("(() => { const a = document.querySelector('.recovery-alert'); return { ok: !!a && a.classList.contains('recovery-ok'), text: a ? a.innerText.slice(0, 80) : '', isolated: !!document.querySelector('.recovery-alert .card-actions') }; })()");
    check('recovery.empty_state_overview', rec.alert && okCard.ok && okCard.text.includes('没有未送达') && !okCard.isolated, okCard);
  }
  const recHeadLayout = await ev("(() => { const sec = document.querySelector('#failed-section'); const head = sec.querySelector('.section-head'); const btn = sec.querySelector('[data-action=dismiss-all-failed]'); const note = sec.querySelector('.section-note'); if (!btn || !note) return { skip: true }; const br = btn.getBoundingClientRect(), nr = note.getBoundingClientRect(), hr = head.getBoundingClientRect(); return { skip: false, gap: +(nr.top - br.bottom).toFixed(1), btnInsideHead: br.top >= hr.top - 1 && br.bottom <= hr.bottom + 1, btnRight: Math.round(sec.getBoundingClientRect().right - br.right), noteTopBelowHead: nr.top >= hr.bottom - 0.5 }; })()");
  check('recovery.section_head_no_button_note_overlap', recHeadLayout.skip || (recHeadLayout.gap >= 4 && recHeadLayout.btnInsideHead && recHeadLayout.noteTopBelowHead), recHeadLayout);
  check('recovery.advanced_diagnostics_folded', rec.adv && !rec.advOpen && rec.summary.includes('故障与退避') && rec.summary.includes('最近日志') && rec.headings.includes('发送失败与处理') && rec.headings.includes('回执对账') && rec.headings.includes('定时任务') && rec.over <= 1, { headings: rec.headings, summary: rec.summary.slice(0, 60), over: rec.over });
  // 窄屏按钮整行
  if (rec.action === 'scroll-failed' || rec.action === 'scroll-unresolved') {
    const need = rec.btnW >= rec.alertW * 0.82;
    check('recovery.narrow_action_full_row', need, { btnW: rec.btnW, alertW: rec.alertW });
  }
  if (outDir) await shot('redesign-recovery-light-360.png');
  // 桌面宽屏右对齐
  await viewport(1280, 900, 1, false);
  await sleep(300);
  const recWide = await ev("(() => { const alert = document.querySelector('.recovery-alert'); const btn = alert && alert.querySelector('.recovery-alert-action button, .recovery-alert-action [data-action]'); const text = alert && alert.querySelector('.recovery-alert-text'); if (!alert || !btn) return { skip: true }; const ar = alert.getBoundingClientRect(), br = btn.getBoundingClientRect(), tr = text.getBoundingClientRect(); return { skip: false, rightGap: Math.round(ar.right - br.right), sameRow: Math.abs((br.top + br.height / 2) - (tr.top + tr.height / 2)) < Math.max(70, tr.height) }; })()");
  if (!recWide.skip) check('recovery.wide_action_right_aligned', recWide.rightGap <= 40 && recWide.sameRow, recWide);
  await viewport(360, 780, 2, true);

  // ---------- 5. 抽屉高级折叠与手势 ----------
  await nav('installed', 'theme=light', 2000);
  const menuPos = await ev("(() => { const m = document.querySelector('#btn-menu'), b = document.querySelector('.brand'); const r = m.getBoundingClientRect(), br = b.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height), leftOfBrand: r.right <= br.left + 2, leftHalf: r.left < innerWidth / 2, inTop: !!m.closest('#topbar'), label: m.getAttribute('aria-label') || '', over: document.documentElement.scrollWidth - innerWidth }; })()");
  check('nav.menu_button_leading_left', menuPos.w >= 44 && menuPos.h >= 44 && menuPos.leftOfBrand && menuPos.leftHalf && menuPos.inTop && menuPos.label.length > 0 && menuPos.over <= 1, menuPos);
  const drawerOpen = await ev("(async () => { document.querySelector('#btn-menu').click(); await new Promise((r) => setTimeout(r, 200)); const d = document.querySelector('#nav-drawer'); const adv = document.querySelector('#drawer-adv'); return { open: !d.hidden, links: d.querySelectorAll('.drawer-link').length, adv: !!adv, advOpen: adv ? adv.open : true, advText: adv ? adv.querySelector('summary').innerText : '', sumH: adv ? Math.round(adv.querySelector('summary').getBoundingClientRect().height) : 0, activeInside: adv ? !!adv.querySelector('.drawer-link.active') : null }; })()");
  check('drawer.advanced_pro_tools_folded', drawerOpen.open && drawerOpen.links >= 12 && drawerOpen.adv && !drawerOpen.advOpen && drawerOpen.advText.includes('高级工具') && drawerOpen.advText.includes('离线安装') && drawerOpen.sumH >= 44, drawerOpen);
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
  await sleep(250);
  check('drawer.escape_closes', await ev("document.querySelector('#nav-drawer').hidden"), true);
  // 左缘右滑开抽屉
  await sleep(200);
  await ev("document.querySelector('#content').scrollTo(0,0); window.scrollTo(0,0);");
  await swipePage('body', 6, 380, 190, 380, 8);
  await sleep(320);
  const gOpen = await ev("({ open: !document.querySelector('#nav-drawer').hidden, scrim: document.querySelector('#drawer-scrim').classList.contains('show'), focus: document.activeElement ? document.activeElement.className : '', transform: document.querySelector('#nav-drawer').style.transform || '' })");
  check('gesture.edge_swipe_opens_drawer', gOpen.open && gOpen.scrim && gOpen.transform === '', gOpen);
  // 抽屉内左滑关闭
  await ev("document.querySelector('#drawer-adv').open = false");
  await swipePage('#nav-drawer .drawer-head', 260, 380, 50, 380, 8);
  await sleep(420);
  const gClose = await ev("({ hidden: document.querySelector('#nav-drawer').hidden, scrim: !document.querySelector('#drawer-scrim').classList.contains('show') })");
  check('gesture.drawer_swipe_left_closes', gClose.hidden && gClose.scrim, gClose);
  // 小于阈值不打开
  await swipePage('body', 6, 380, 48, 380, 4);
  await sleep(300);
  check('gesture.threshold_prevents_accidental_open', await ev("document.querySelector('#nav-drawer').hidden"), true);

  // 首页右滑直接拉出左侧抽屉（与左上角导航键同一方向），阈值内不误触
  await nav('home', 'theme=light', 1800);
  await waitFor("!!document.querySelector('.home-page')", 5000);
  await swipePage('#content', 110, 430, 300, 430, 8);
  await sleep(420);
  const homeDrawer = await ev("({ open: !document.querySelector('#nav-drawer').hidden, scrim: document.querySelector('#drawer-scrim').classList.contains('show'), tab: document.body.dataset.tab, transform: document.querySelector('#nav-drawer').style.transform || '' })");
  check('gesture.home_swipe_right_opens_drawer', homeDrawer.open && homeDrawer.scrim && homeDrawer.tab === 'home' && homeDrawer.transform === '', homeDrawer);
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
  await sleep(220);

  // 主页面横滑切换（360）
  await nav('installed', 'theme=light', 1800);
  await swipePage('#content', 300, 420, 90, 420, 8);
  const tabNext = await waitFor("document.querySelector('.nav-item[data-tab=\"memory\"].active') !== null", 6000);
  check('gesture.tab_swipe_left_next', tabNext, await ev("(document.querySelector('.nav-item.active') || {}).dataset ? document.querySelector('.nav-item.active').dataset.tab : ''"));
  await sleep(300);
  await swipePage('#content', 90, 420, 300, 420, 8);
  const tabPrev = await waitFor("document.querySelector('.nav-item[data-tab=\"installed\"].active') !== null", 6000);
  check('gesture.tab_swipe_right_prev', tabPrev, await ev("(document.querySelector('.nav-item.active') || {}).dataset ? document.querySelector('.nav-item.active').dataset.tab : ''"));

  // 玻璃 Dock：按住左右滑动（跟手液体指示器 + 玻璃预览胶囊 + 共享轴切页）
  await nav('installed', 'theme=light', 1800);
  const dockStyle = await ev("(() => { const dock = document.querySelector('.nav-dock'); const st = getComputedStyle(dock); const ind = document.querySelector('#dock-indicator'); const active = document.querySelector('.nav-item.active'); const dr = dock.getBoundingClientRect(), ir = active.getBoundingClientRect(), xr = ind.getBoundingClientRect(); const label = active.querySelector('.nav-label'); return { pos: st.position, radius: parseFloat(st.borderTopLeftRadius), blur: st.backdropFilter, bg: st.backgroundColor, indW: Math.round(xr.width), centered: Math.abs((xr.left + xr.width / 2) - (ir.left + ir.width / 2)) < 3, labelColor: getComputedStyle(label).color, peek: !!document.querySelector('#dock-peek'), viewTransition: typeof document.startViewTransition === 'function' }; })()");
  check('dock.glass_liquid_indicator', dockStyle.pos === 'fixed' && dockStyle.radius >= 24 && dockStyle.blur !== 'none' && /(rgba?\(|color\(srgb)/.test(dockStyle.bg) && dockStyle.indW >= 44 && dockStyle.centered && dockStyle.labelColor !== '' && dockStyle.peek && dockStyle.viewTransition, dockStyle);
  const scrub = (fromTab, toTab) => ev(`(async () => { const wait = (ms) => new Promise((r) => setTimeout(r, ms)); const items = Array.from(document.querySelectorAll('.nav-item')); const a = items.find((b) => b.dataset.tab === ${JSON.stringify(fromTab)}); const b = items.find((x) => x.dataset.tab === ${JSON.stringify(toTab)}); if (!a || !b) return { missing: true }; const ar = a.getBoundingClientRect(), br = b.getBoundingClientRect(); const x0 = ar.left + ar.width / 2, y0 = ar.top + ar.height / 2, x1 = br.left + br.width / 2; const fire = (type, x, y) => document.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 9, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true })); a.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, clientX: x0, clientY: y0, pointerId: 9, pointerType: 'touch', button: 0, buttons: 1, isPrimary: true })); for (let i = 1; i <= 8; i++) { await wait(16); fire('pointermove', x0 + (x1 - x0) * (i / 8), y0); } await wait(30); const peek = document.querySelector('#dock-peek'); const mid = { scrubbing: document.querySelector('.nav-dock').classList.contains('nav-dragging'), peek: peek.classList.contains('show'), peekText: (peek.querySelector('b') || {}).textContent || '', target: (document.querySelector('.nav-item.active') || {}).dataset ? document.querySelector('.nav-item.active').dataset.tab : '', ind: (document.querySelector('#dock-indicator').style.transform + ' ' + document.querySelector('#dock-indicator').style.width), body: document.body.classList.contains('gesture-drag') || document.querySelector('.nav-dock').classList.contains('nav-dragging') }; fire('pointerup', x1, y0); return mid; })()`);
  const sMid = await scrub('installed', 'memory');
  check('dock.scrub_preview_follows_finger', sMid.scrubbing && sMid.peek && sMid.peekText.trim() === '记忆' && sMid.target === 'memory' && /translate3d/.test(sMid.ind || '') && sMid.body, sMid);
  const sDone = await waitFor("(() => { const a = document.querySelector('.nav-item.active'); return !!a && a.dataset.tab === 'memory' && !document.querySelector('.nav-dock').classList.contains('nav-dragging') && !document.querySelector('#dock-peek').classList.contains('show'); })()", 6000);
  check('dock.scrub_switches_tab', sDone, await ev("(document.querySelector('.nav-item.active') || {}).dataset ? document.querySelector('.nav-item.active').dataset.tab : ''"));
  await sleep(550);
  await ev("document.querySelector('#content').scrollTo(0, 0)");
  const backMid = await scrub('memory', 'installed');
  check('dock.scrub_back_preview', backMid.scrubbing && backMid.peekText.trim() === '功能' && backMid.target === 'installed', backMid);
  const backDone = await waitFor("(() => { const a = document.querySelector('.nav-item.active'); return !!a && a.dataset.tab === 'installed' && !document.querySelector('.nav-dock').classList.contains('nav-dragging'); })()", 6000);
  await sleep(450);
  const settled = await ev("({ navdir: document.documentElement.dataset.navdir || '', active: (document.querySelector('.nav-item.active') || {}).dataset ? document.querySelector('.nav-item.active').dataset.tab : '', page: !!document.querySelector('.installed-page') })");
  check('dock.scrub_settles_with_direction_cleanup', backDone && !settled.navdir && settled.active === 'installed' && settled.page, settled);

  // 激活胶囊几何：中心与图标中心重合（dx/dy ≤ 1.5px），图标完整落在胶囊内，标签与胶囊下沿间距 ≥ 3.5px 且文字缩放下稳定
  const indAlign = await ev("(async () => { const wait = (ms) => new Promise((r) => setTimeout(r, ms)); const measure = () => { const dock = document.querySelector('.nav-dock'), item = dock.querySelector('.nav-item.active'), icon = item.querySelector('.nav-icon'), label = item.querySelector('.nav-label'), ind = document.querySelector('#dock-indicator'); const dr = dock.getBoundingClientRect(), ir = item.getBoundingClientRect(), cr = icon.getBoundingClientRect(), lr = label.getBoundingClientRect(), xr = ind.getBoundingClientRect(); return { dx: +((xr.left + xr.width / 2) - (cr.left + cr.width / 2)).toFixed(2), dy: +((xr.top + xr.height / 2) - (cr.top + cr.height / 2)).toFixed(2), pillW: xr.width, itemW: ir.width, labelHidden: lr.width <= 1 && lr.height <= 1, inside: xr.left >= ir.left - 1 && xr.right <= ir.right + 1 && xr.top >= dr.top && xr.bottom <= dr.bottom && xr.width >= 40 && xr.width <= 54 && xr.height >= 36 && xr.height <= 46 }; }; const normal = measure(); document.documentElement.style.fontSize = '20px'; await wait(200); const zoom = measure(); document.documentElement.style.fontSize = ''; await wait(200); const ok = (m) => Math.abs(m.dx) <= 1.8 && Math.abs(m.dy) <= 1.8 && m.pillW <= m.itemW && m.labelHidden && m.inside; return { normal, zoom, ok: ok(normal) && ok(zoom) }; })()");
  check('dock.indicator_alignment_and_icon_only', indAlign.ok, indAlign);

  // 横滑中图标进入胶囊时反白、取消后无残留并回到激活图标中心
  const scrubContrast = await ev("(async () => { const wait = (ms) => new Promise((r) => setTimeout(r, ms)); const items = Array.from(document.querySelectorAll('.nav-item')); const a = items[0], b = items[2]; const ar = a.getBoundingClientRect(), br = b.getBoundingClientRect(); const x0 = ar.left + ar.width / 2, y0 = ar.top + ar.height / 2, x1 = br.left + br.width / 2; const fire = (type, x, y) => document.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 13, pointerType: 'touch', button: 0, buttons: type === 'pointerdown' || type === 'pointermove' ? 1 : 0, isPrimary: true })); a.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, clientX: x0, clientY: y0, pointerId: 13, pointerType: 'touch', button: 0, buttons: 1, isPrimary: true })); for (let i = 1; i <= 6; i++) { await wait(16); fire('pointermove', x0 + (x1 - x0) * (i / 6), y0); } await wait(30); const peek = document.querySelector('#dock-peek'); const mid = { peek: peek.classList.contains('show'), target: (document.querySelector('.nav-item.active') || {}).dataset ? document.querySelector('.nav-item.active').dataset.tab : '' }; fire('pointercancel', x1, y0); await wait(650); const dock = document.querySelector('.nav-dock'), active = dock.querySelector('.nav-item.active'), ind = document.querySelector('#dock-indicator'); const xr = ind.getBoundingClientRect(), ir = active.getBoundingClientRect(); return { mid, afterCancel: { dragging: dock.classList.contains('nav-dragging'), active: active.dataset.tab, dx: +((xr.left + xr.width / 2) - (ir.left + ir.width / 2)).toFixed(2), dy: +((xr.top + xr.height / 2) - (ir.top + ir.height / 2)).toFixed(2) } }; })()");
  check('dock.scrub_under_pill_contrast_and_cancel_restore', scrubContrast.mid.peek && scrubContrast.mid.target === 'memory' && !scrubContrast.afterCancel.dragging && scrubContrast.afterCancel.active === 'installed' && Math.abs(scrubContrast.afterCancel.dx) < 2 && Math.abs(scrubContrast.afterCancel.dy) < 2, scrubContrast);

  // 切页：M3 fade-through 单层淡入；无旧页离场层、无 View Transition 快照、无重复 id、不移动长页
  await nav('home', 'theme=light', 1800);
  const pageBase = await ev("(() => { const p = document.querySelector('#content .page'), cs = getComputedStyle(p), bs = getComputedStyle(document.body); return { bg: cs.backgroundColor, bodyBg: bs.backgroundColor, vtName: cs.viewTransitionName || 'none', display: cs.display }; })()");
  check('transition.page_surface_opaque_no_vt_snapshot', pageBase.bg === pageBase.bodyBg && pageBase.vtName === 'none', pageBase);
  await ev("document.querySelector('.nav-item[data-tab=\"installed\"]').click()");
  await sleep(60);
  const midSwitch = await ev("(() => { const stage = document.querySelector('#content'), page = document.querySelector('#content .page'), cs = getComputedStyle(stage); const ids = new Set(); let dup = 0; document.querySelectorAll('[id]').forEach((e) => { if (ids.has(e.id)) dup++; ids.add(e.id); }); return { layers: document.querySelectorAll('.page-leave-layer').length, front: document.querySelectorAll('.page.vt-page-front').length, dup, enter: stage.classList.contains('enter'), anim: cs.animationName, opacity: +cs.opacity, transform: cs.transform, active: document.querySelector('.nav-item.active') ? document.querySelector('.nav-item.active').dataset.tab : '', pages: document.querySelectorAll('#content .page').length, pageAnim: page ? getComputedStyle(page).animationName : 'missing', dir: document.documentElement.dataset.navdir || '' }; })()");
  check('transition.single_stage_fade_no_residual', midSwitch.layers === 0 && midSwitch.front === 0 && midSwitch.dup === 0 && midSwitch.pages === 1 && midSwitch.active === 'installed' && midSwitch.pageAnim === 'none' && (midSwitch.anim === 'zw-page-enter' || midSwitch.enter) && midSwitch.opacity >= 0.45 && midSwitch.transform === 'none' && midSwitch.dir === '', midSwitch);

  const rapid = await ev("(async () => { const wait = (ms) => new Promise((r) => setTimeout(r, ms)); const seq = ['memory', 'jobs', 'settings', 'installed']; let maxLayers = 0, maxFront = 0; for (const t of seq) { document.querySelector('.nav-item[data-tab=\"' + t + '\"]').click(); await wait(70); maxLayers = Math.max(maxLayers, document.querySelectorAll('.page-leave-layer').length); maxFront = Math.max(maxFront, document.querySelectorAll('.page.vt-page-front').length); } await wait(700); const ids = new Set(); let dup = 0; document.querySelectorAll('[id]').forEach((e) => { if (ids.has(e.id)) dup++; ids.add(e.id); }); const stage = document.querySelector('#content'), cs = getComputedStyle(stage); return { maxLayers, maxFront, afterLayers: document.querySelectorAll('.page-leave-layer').length, front: document.querySelectorAll('.page.vt-page-front').length, stageEnter: stage.classList.contains('enter'), opacity: +cs.opacity, active: document.querySelector('.nav-item.active').dataset.tab, pages: document.querySelectorAll('#content .page').length, dup, over: document.documentElement.scrollWidth - innerWidth }; })()");
  check('transition.rapid_interrupt_cleans_up', rapid.maxLayers === 0 && rapid.maxFront === 0 && rapid.afterLayers === 0 && rapid.front === 0 && !rapid.stageEnter && rapid.opacity === 1 && rapid.active === 'installed' && rapid.pages === 1 && rapid.dup === 0 && rapid.over <= 1, rapid);

  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] }, sid);
  const reducedSwitch = await ev("(async () => { document.querySelector('.nav-item[data-tab=\"memory\"]').click(); await new Promise((r) => setTimeout(r, 80)); const stage = document.querySelector('#content'), cs = getComputedStyle(stage); return { layers: document.querySelectorAll('.page-leave-layer').length, enter: stage.classList.contains('enter'), anim: cs.animationName, opacity: +cs.opacity, active: document.querySelector('.nav-item.active').dataset.tab }; })()");
  check('transition.reduced_motion_instant_no_layer', reducedSwitch.layers === 0 && !reducedSwitch.enter && reducedSwitch.anim === 'none' && reducedSwitch.opacity === 1 && reducedSwitch.active === 'memory', reducedSwitch);
  await send('Emulation.setEmulatedMedia', { features: [] }, sid);
  await ev("document.querySelector('.nav-item[data-tab=\"installed\"]').click()");
  await sleep(450);

  // 键盘等价
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'm', altKey: true, bubbles: true, cancelable: true }))");
  await sleep(200);
  check('keyboard.alt_m_opens_drawer', !(await ev("document.querySelector('#nav-drawer').hidden")), true);
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))");
  await sleep(200);
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', altKey: true, bubbles: true, cancelable: true }))");
  const altNext = await waitFor("document.querySelector('.nav-item[data-tab=\"memory\"].active') !== null", 5000);
  check('keyboard.alt_arrow_switches_tab', altNext, true);

  // ---------- 6. 帮助中心：扁平分类 + 品牌 + 无横滑 ----------
  await nav('installed', 'theme=light', 1800);
  await ev("document.querySelector('#btn-help').click()");
  await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body .help-sticky')", 8000);
  const helpInfo = await ev("(() => { const det = document.querySelector('.help-sticky .help-options'); const folded = !!det && !det.open; if (det) det.open = true; const cats = Array.from(document.querySelectorAll('.help-sticky .help-cat')); const box = document.querySelector('.help-sticky .help-cats'); const vis = cats.every((c) => { const r = c.getBoundingClientRect(); return r.left >= -1 && r.right <= innerWidth + 1 && r.height >= 44; }); return { total: cats.length, labels: cats.map((c) => c.dataset.base || c.textContent.trim()), folded, search: !!document.querySelector('#sheet-body [data-help-search]'), over: box ? box.scrollWidth - box.clientWidth : 999, vis, rects: cats.map((c) => { const r = c.getBoundingClientRect(); return [c.dataset.cat, Math.round(r.left), Math.round(r.right), Math.round(r.height), c.hidden, getComputedStyle(c).display]; }), docOver: document.documentElement.scrollWidth - innerWidth }; })()");
  check('help.folded_flat_categories', helpInfo.folded && helpInfo.search && helpInfo.total >= 7 && ['AI 智能', '群聊互动', '群聊管理', '图片与视频', '资讯与提醒', '系统与工具'].every((l) => helpInfo.labels.includes(l)) && helpInfo.over <= 1 && helpInfo.vis && helpInfo.docOver <= 1, helpInfo);
  if (outDir) await shot('redesign-help-light-360.png');
  await ev("document.querySelector('#sheet-close').click()");
  await sleep(400);

  // ---------- 7. 设置折叠高级项 ----------
  await nav('settings', 'theme=light', 1800);
  await waitFor("!!document.querySelector('#sf-name')", 6000);
  const settingsInfo = await ev("(() => { const adv = document.querySelector('.settings-adv'); const auto = document.querySelector('[data-sf-check=\"update.auto\"]'); return { sfName: !!document.querySelector('#sf-name'), adv: !!adv, advOpen: adv ? adv.open : true, auto: auto ? auto.checked : false, autoVisible: auto ? auto.getBoundingClientRect().height > 0 : false, over: document.documentElement.scrollWidth - innerWidth }; })()");
  check('settings.auto_visible_advanced_folded', settingsInfo.sfName && settingsInfo.adv && !settingsInfo.advOpen && settingsInfo.auto && settingsInfo.over <= 1, settingsInfo);

  // ---------- 8. 更新页：页面/核心卡片与自动更新默认 ----------
  await viewport(390, 844, 2, true);
  await nav('updates', 'theme=light', 1800);
  const upd = await ev("(() => { const text = document.querySelector('#content').innerText; const auto = document.querySelector('[data-action=\"toggle-auto\"]'); const adv = document.querySelector('#content details.adv-details'); return { title: text.includes('更新与版本') && text.includes('控制台页面') && text.includes('宿主核心') && text.includes('检查更新'), autoOn: auto ? auto.checked : false, advFolded: adv ? !adv.open : false, over: document.documentElement.scrollWidth - innerWidth }; })()");
  check('updates.console_core_cards_and_auto_on', upd.title && upd.autoOn && upd.advFolded && upd.over <= 1, upd);
  if (outDir) await shot('redesign-updates-light-360.png');

  // ---------- 9. PWA 安装性与新图标组 ----------
  const manifest = await send('Page.getAppManifest', {}, sid);
  const install = await send('Page.getInstallabilityErrors', {}, sid);
  const pwa = JSON.parse(manifest.data);
  const purposes = pwa.icons.map(i => i.purpose);
  check('pwa.manifest_icons_complete', !!pwa.name && pwa.icons.length >= 6 &&
    ['any', 'maskable', 'monochrome'].every(p => purposes.includes(p)), { purposes });
  check('pwa.installability_clean', (manifest.errors || []).length === 0 && (install.installabilityErrors || []).length === 0, { manifestErrors: manifest.errors, installErrors: install.installabilityErrors });
  // Decode what Chromium receives. Maskable images need opaque backgrounds;
  // both the light face and the mint sprout must survive the minimum safe circle.
  const iconCheck = await ev(`(async () => {
    const pwa = ${JSON.stringify(pwa)};
    const links = document.querySelectorAll('link[rel="icon"], link[rel="apple-touch-icon"]');
    const icons = [pwa, ...pwa.shortcuts].flatMap(x => x.icons);
    for (const link of links) icons.push({ src: link.getAttribute('href'), sizes: link.sizes.value, purpose: link.rel });
    const checks = {};
    for (const {src, sizes, purpose} of icons) {
      if (!src.includes('.png') || checks[src]) continue;
      const img = new Image();
      img.src = src;
      await img.decode();
      const size = img.naturalWidth;
      const report = checks[src] = { size, correct: size === img.naturalHeight && sizes === size + 'x' + size };
      if (!['maskable', 'apple-touch-icon'].includes(purpose)) continue;
      const canvas = document.createElement('canvas');
      canvas.width = canvas.height = size;
      const ctx = canvas.getContext('2d');
      ctx.drawImage(img, 0, 0);
      const pixels = ctx.getImageData(0, 0, size, size).data;
      let transparent = 0, radius = 0;
      for (let i = 0; i < size*size; i++) {
        if (pixels[4*i+3] < 255) transparent++;
        if (pixels[4*i+1] > 192) {
          const dx = i%size + .5 - size/2, dy = Math.floor(i/size) + .5 - size/2;
          radius = Math.max(radius, Math.hypot(dx, dy) / size);
        }
      }
      report.transparent = transparent;
      report.radius = +radius.toFixed(4);
      report.correct &&= !transparent && radius > .25 && (purpose !== 'maskable' || radius <= .4);
    }
    return checks;
  })()`);
  check('pwa.icon_files_served_new', Object.values(iconCheck).filter(x => x.transparent === 0).length >= 3 &&
    Object.values(iconCheck).every(x => x.correct), iconCheck);
  const fav = await ev(`(async () => {
    const link = document.querySelector('link[rel=icon][type="image/svg+xml"]');
    const source = await (await fetch(link.href)).text();
    const svg = new DOMParser().parseFromString(source, 'image/svg+xml');
    const paths = (el) => [...el.querySelectorAll('path')].map(p => p.getAttribute('d'));
    const artwork = paths(svg);
    return { shapes: artwork.length, same: JSON.stringify(artwork) === JSON.stringify(paths(document.querySelector('#i-logo'))) };
  })()`);
  check('brand.new_icon_geometry', fav.shapes >= 2 && fav.same, fav);

  // ---------- 10. 360 / 390 / 1280 无溢出、大字号、触控目标 ----------
  const viewports = [[360, 780, 2], [390, 844, 2], [1280, 900, 1]];
  const pages = ['installed', 'available', 'recovery', 'updates', 'config', 'settings'];
  let overflowBad = [];
  let smallTargets = [];
  for (const [w, h, dpr] of viewports) {
    await viewport(w, h, dpr, w < 700);
    for (const tab of pages) {
      await nav(tab, 'theme=light', tab === 'settings' ? 1500 : 1600);
      if (tab === 'installed' || tab === 'available') await waitFor("document.querySelectorAll('.card,.avail-row').length >= 3", 7000);
      const info = await ev("(() => { const over = document.documentElement.scrollWidth - innerWidth; const visible = Array.from(document.querySelectorAll('button, .tonal-btn, .mini-btn, .card.tappable, .recent-chip, .recommend-item, summary, .help-cat')).filter((e) => { const r = e.getBoundingClientRect(); const cs = getComputedStyle(e); return r.width > 0 && r.height > 0 && cs.visibility !== 'hidden' && !e.closest('[hidden]') && !e.closest('.nav-drawer') && !e.closest('.sheet'); }); const small = visible.filter((e) => e.getBoundingClientRect().height < 43.5).slice(0, 4).map((e) => ({ t: (e.textContent || e.getAttribute('aria-label') || '').trim().slice(0, 14), h: Math.round(e.getBoundingClientRect().height), c: e.className })); return { over, small }; })()");
      if (info.over > 1) overflowBad.push(tab + '@' + w + ':' + info.over);
      if (w === 360 && info.small.length) smallTargets.push(tab + ':' + JSON.stringify(info.small));
    }
  }
  check('layout.no_overflow_360_390_1280', overflowBad.length === 0, overflowBad);
  check('touch.all_targets_44_360', smallTargets.length === 0, smallTargets);
  // 大字号 22px
  await viewport(360, 780, 2, true);
  const bigBad = [];
  for (const tab of ['installed', 'available', 'recovery', 'updates']) {
    await nav(tab, 'theme=light', 1700);
    await ev("document.documentElement.style.fontSize='22px'; window.scrollTo(0,0);");
    await sleep(180);
    const over = await ev("document.documentElement.scrollWidth - innerWidth");
    if (over > 1) bigBad.push(tab + ':' + over);
  }
  check('layout.large_text_22px_no_overflow', bigBad.length === 0, bigBad);
  await ev("document.documentElement.style.fontSize=''");
  // 深色模式 + 还原
  await viewport(390, 844, 2, true);
  await nav('available', 'theme=dark', 2000);
  const darkInfo = await ev("(() => ({ theme: document.documentElement.dataset.theme, bg: getComputedStyle(document.body).backgroundColor, over: document.documentElement.scrollWidth - innerWidth }))()");
  check('theme.dark_applied_no_overflow', darkInfo.theme === 'dark' && darkInfo.bg === 'rgb(18, 19, 20)' && darkInfo.over <= 1, darkInfo);
  if (outDir) await shot('redesign-available-dark-390.png');
  // 减少动效下仍可手势切换
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'reduce' }] }, sid);
  await nav('installed', 'theme=light', 1700);
  await swipePage('#content', 300, 420, 90, 420, 8);
  const reducedTab = await waitFor("document.querySelector('.nav-item[data-tab=\"memory\"].active') !== null", 6000);
  check('motion.reduced_motion_gesture_still_works', reducedTab, reducedTab);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] }, sid);

  check('runtime.zero_js_exceptions', jsErrors === 0, { jsErrors, consoleErrors: consoleErrors.slice(0, 3) });
} catch (e) {
  check('script.completed', false, String(e && e.stack || e).slice(0, 500));
}
const failed = Object.values(results).filter((r) => !r.ok).length;
if (outJson) fs.writeFileSync(outJson, JSON.stringify({ ok: failed === 0, count: Object.keys(results).length, failed, results }, null, 2));
try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
try { chrome.kill(); } catch {}
console.log(JSON.stringify({ ok: failed === 0, count: Object.keys(results).length, failed }));
process.exit(failed ? 1 : 0);
