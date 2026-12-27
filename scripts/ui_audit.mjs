#!/usr/bin/env node
// CDP check for narrow width, dark/light, large text, touch targets, reduced motion, offline and sheets.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
if (!url) { console.error('usage: ui_audit.mjs <console-url>'); process.exit(2); }
const port = 9333 + (process.pid % 500);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-ui-profile-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() {
  for (let i = 0; i < 150; i++) {
    try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {}
    await sleep(100);
  }
  throw new Error('chromium devtools did not start');
}
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map();
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); }
};
function send(method, params = {}, sessionId) {
  const id = ++seq;
  return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); });
}
const target = await send('Target.createTarget', { url: 'about:blank' });
const attached = await send('Target.attachToTarget', { targetId: target.targetId, flatten: true });
const sid = attached.sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid); await send('Network.enable', {}, sid);
async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error('js error: ' + JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
async function navigate(u, wait = 1100) { await send('Page.navigate', { url: u }, sid); await sleep(wait); }
async function media(features){ await send('Emulation.setEmulatedMedia', { features }, sid); }
async function viewport(width, height) { await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: true }, sid); }
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; if (!cond) console.error('FAIL', name, detail); }
const sep = url.includes('?') ? '&' : '?';
const base = url;
await viewport(360, 780);
await media([{ name: 'prefers-color-scheme', value: 'light' }]);
await navigate(base, 3000);
const light = await evaluate("(() => { const vis = Array.from(document.querySelectorAll('button, .tonal-btn, .mini-btn, .card.tappable')).filter(e => e.offsetParent !== null); const small = vis.map(e => ({t:e.textContent.trim().slice(0,12), c:e.className, h:e.getBoundingClientRect().height})).filter(x => x.h < 44); const cs = getComputedStyle(document.body); const rootStyle = getComputedStyle(document.documentElement); return { overflow: document.documentElement.scrollWidth - window.innerWidth, cards: document.querySelectorAll('.card').length, small, bg: cs.backgroundColor, bgImage: cs.backgroundImage, primary: rootStyle.getPropertyValue('--md-primary').trim(), status: document.querySelector('#host-status').textContent, nav: document.querySelectorAll('.nav-item').length, svgNav: document.querySelectorAll('.nav-item svg use').length, topIcons: document.querySelectorAll('.top-actions svg use').length, sprite: !!document.querySelector('.icon-sprite'), searchFont: parseFloat(getComputedStyle(document.querySelector('#search')).fontSize), filterChips: document.querySelectorAll('.filter-panel .filter-chip').length, quickChips: document.querySelectorAll('.filter-panel .quick-chip').length, sortSelect: !!document.querySelector('#plugin-sort'), pluginCards: document.querySelectorAll('.plugin-card').length, home: !!document.querySelector('.home-page .home-hero'), homeRows: document.querySelectorAll('.home-page .task-row').length }; })()");
check('narrow_no_overflow', light.overflow <= 1, light.overflow);
const stateVersion = await evaluate("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); return (await r.json()).host.version; })()");
check('narrow_cards_loaded', light.home && light.homeRows >= 4 && light.status !== '' && !light.status.includes('正在连接'), { home: light.home, rows: light.homeRows, status: light.status });
check('nav_five_tabs', light.nav >= 5, light.nav);
check('touch_targets_44', light.small.length === 0, light.small);
check('svg_icons_unified', light.sprite && light.svgNav === light.nav && light.topIcons >= 2, { sprite: light.sprite, svgNav: light.svgNav, nav: light.nav, topIcons: light.topIcons });
check('search_input_16px', light.searchFont >= 16, light.searchFont);
check('theme_shadcn_neutral_surface', light.bg === 'rgb(250, 250, 250)' && light.primary.toUpperCase() === '#171717' && light.bgImage === 'none', { bg: light.bg, bgImage: light.bgImage, primary: light.primary });
await navigate(base + sep + 'theme=light&tab=installed', 1600);
const inst = await evaluate("(() => ({ filterChips: document.querySelectorAll('.filter-panel .filter-chip').length, quickChips: document.querySelectorAll('.filter-panel .quick-chip').length, sortSelect: !!document.querySelector('#plugin-sort'), pluginCards: document.querySelectorAll('.plugin-card').length, folded: !!document.querySelector('.filter-panel details.filter-options:not([open])') }))()");
check('installed_filters_present', inst.filterChips >= 3 && inst.quickChips >= 4 && inst.sortSelect && inst.pluginCards >= 3 && inst.folded, inst);
// dark theme + updates page
await navigate(base + sep + 'theme=dark&tab=updates');
const dark = await evaluate("(() => ({ theme: document.documentElement.dataset.theme, bg: getComputedStyle(document.body).backgroundColor, heroBg: (document.querySelector('.hero-card') ? getComputedStyle(document.querySelector('.hero-card')).backgroundImage : ''), heroColor: (document.querySelector('.hero-card') ? getComputedStyle(document.querySelector('.hero-card')).color : ''), text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth }))()");
check('dark_theme_applied', dark.theme === 'dark' && dark.bg !== light.bg, dark.bg);
const darkChrome = await evaluate("({ topActions: document.querySelectorAll('.top-actions > button').length, hasTheme: !!document.querySelector('#btn-theme'), menu: !!document.querySelector('#btn-menu'), drawer: !!document.querySelector('#nav-drawer') })");
check('shell_without_drawer_clean', darkChrome.topActions === 3 && darkChrome.hasTheme && !darkChrome.menu && !darkChrome.drawer, darkChrome);
check('updates_page', dark.text.includes('更新与版本') && dark.text.includes('检查更新'), dark.text.slice(0, 60));
check('updates_hero_is_quiet_graphite', dark.heroBg === 'none' && dark.heroColor !== 'rgb(255, 255, 255)', { heroBg: dark.heroBg, heroColor: dark.heroColor });
check('dark_no_overflow', dark.overflow <= 1, dark.overflow);
// available + recovery pages
await navigate(base + sep + 'theme=light&tab=available');
const avail = await evaluate("(() => { const rows = Array.from(document.querySelectorAll('.avail-row')); return { text: document.body.innerText, filterChips: document.querySelectorAll('.filter-panel .filter-chip').length, quickChips: document.querySelectorAll('.filter-panel .quick-chip').length, rows: rows.length, groups: document.querySelectorAll('.avail-group').length, rowH: rows.length ? Math.round(rows[0].getBoundingClientRect().height) : 0, overflow: document.documentElement.scrollWidth - window.innerWidth }; })()");
check('available_page', (avail.text.includes('发现新功能') || avail.text.includes('可获取')) && avail.overflow <= 1 && (avail.filterChips >= 2 && avail.quickChips >= 3 || avail.text.includes('更新目录为空')), { filterChips: avail.filterChips, quickChips: avail.quickChips, overflow: avail.overflow });
check('available_compact_layout', avail.rows >= 1 ? (avail.groups >= 1 && avail.rowH > 0 && avail.rowH <= 190) : avail.text.includes('更新目录为空'), { rows: avail.rows, groups: avail.groups, rowH: avail.rowH });
await navigate(base + sep + 'theme=light&tab=jobs', 1500);
const jobsPage = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth, filters: document.querySelectorAll('.segment-btn').length, tiles: document.querySelectorAll('.metric-tile').length, active: !!document.querySelector('.nav-item[data-tab=jobs].active') }))()");
check('jobs_page', jobsPage.text.includes('后台任务') && jobsPage.filters >= 5 && jobsPage.tiles >= 6 && jobsPage.active, { filters: jobsPage.filters, tiles: jobsPage.tiles, active: jobsPage.active });
check('jobs_no_overflow', jobsPage.overflow <= 1, jobsPage.overflow);
// search filtering and clearing
await navigate(base + sep + 'theme=light&tab=installed');
await evaluate("(() => { const i = document.querySelector('#search'); i.value = 'echo'; i.dispatchEvent(new Event('input', { bubbles: true })); })()");
await sleep(150);
const searched = await evaluate("(() => ({ cards: Array.from(document.querySelectorAll('.card.tappable')).filter(e => !e.hidden).length, text: document.querySelector('#content').innerText }))()");
check('search_filters', searched.cards >= 1 && searched.cards < light.nav * 20 && !searched.text.includes('没有匹配的功能'), searched.cards);
await evaluate("(() => { const i = document.querySelector('#search'); i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); })()");
// 分类 + 快捷筛选联动与清除
const filterFlow = await evaluate(`(async () => {
  const wait = () => new Promise((r) => setTimeout(r, 60));
  const all = Array.from(document.querySelectorAll('.plugin-card')).filter(e => !e.hidden).length;
  const chip = Array.from(document.querySelectorAll('.filter-chip')).find((b) => b.dataset.section !== 'all');
  if (!chip) return { ok: false, reason: 'no section chip' };
  const clone = chip.cloneNode(true); clone.querySelectorAll('.filter-count').forEach((e) => e.remove()); const label = clone.textContent.trim();
  chip.click(); await wait();
  const sectionCards = Array.from(document.querySelectorAll('.plugin-card')).filter(e => !e.hidden).length;
  const sectionLabels = Array.from(document.querySelectorAll('.plugin-card')).filter(e => !e.hidden).map((e) => (e.querySelector('.section-chip') || {}).textContent.trim());
  const clear = document.querySelector('[data-action="clear-filters"]');
  if (clear) clear.click();
  await wait();
  const restored = Array.from(document.querySelectorAll('.plugin-card')).filter(e => !e.hidden).length;
  const quick = document.querySelector('[data-action="quick-filter"][data-quick="panels"]');
  if (quick) quick.click();
  await wait();
  const panelCards = Array.from(document.querySelectorAll('.plugin-card')).filter(e => !e.hidden).length;
  const clear2 = document.querySelector('[data-action="clear-filters"]');
  if (clear2) clear2.click();
  await wait();
  return { ok: all >= 3 && sectionCards > 0 && sectionCards < all && sectionLabels.every((x) => x === label) && restored === all && !!quick && panelCards >= 1 && panelCards <= all && Array.from(document.querySelectorAll('.plugin-card')).filter(e => !e.hidden).length === all, all, sectionCards, label, sectionLabels, restored, panelCards };
})()`);
check('installed_filter_flow', filterFlow.ok, filterFlow);
await navigate(base + sep + 'theme=light&tab=recovery', 1500);
const rec = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth, reconcileAll: document.querySelectorAll('[data-action=\"reconcile-all\"]').length, headings: Array.from(document.querySelectorAll('.section-head h2')).map((e) => e.textContent), badge: !!document.querySelector('#badge-unresolved') }))()");
check('recovery_page', rec.text.includes('故障与退避') && rec.text.includes('最近日志') && rec.headings.includes('回执对账') && rec.headings.includes('定时任务') && rec.reconcileAll >= 1, rec.headings);
check('recovery_no_overflow', rec.overflow <= 1, rec.overflow);
check('unresolved_badge_present', rec.badge, rec.badge);
// large text
await navigate(base + sep + 'theme=light&tab=installed');
await evaluate("document.documentElement.style.fontSize='22px'; window.scrollTo(0,0);");
await sleep(150);
const large = await evaluate("(() => ({ overflow: document.documentElement.scrollWidth - window.innerWidth, title: parseFloat(getComputedStyle(document.querySelector('.brand-name, .brand h1')).fontSize), cards: document.querySelectorAll('.card').length }))()");
check('large_text_reflows', large.overflow <= 1 && large.title >= 22 && large.cards >= 1, large);
await evaluate("document.documentElement.style.fontSize=''");
// plugin sheet
await navigate(base + sep + 'theme=dark&plugin=echo');
const sheet = await evaluate("(() => ({ open: document.querySelector('#sheet').classList.contains('open'), title: document.querySelector('#sheet-title').textContent, fields: document.querySelectorAll('#sheet-body [data-config]').length, bodyOverflow: document.body.scrollWidth - window.innerWidth }))()");
check('plugin_sheet_opens', sheet.open && sheet.title.includes('回显') && sheet.fields >= 1, sheet);
check('plugin_sheet_no_overflow', sheet.bodyOverflow <= 1, sheet.bodyOverflow);
// help sheet via button
await navigate(base + sep + 'theme=light');
await evaluate("document.querySelector('#btn-help').click()");
await sleep(600);
const help = await evaluate("(() => ({ open: document.querySelector('#sheet').classList.contains('open'), title: document.querySelector('#sheet-title').textContent, cmds: document.querySelectorAll('#sheet-body code').length }))()");
check('help_sheet_opens', help.open && help.title.includes('帮助') && help.cmds >= 1, help);
const trap = await evaluate(`(() => {
  const sheet = document.querySelector('#sheet');
  const f = Array.from(sheet.querySelectorAll('button,[href],input:not([type="hidden"]),select,textarea,iframe,[tabindex]:not([tabindex="-1"])')).filter((e) => !e.disabled && e.offsetParent !== null);
  if (!f.length) return false;
  f[f.length - 1].focus();
  document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
  return document.activeElement === f[0] && sheet.contains(document.activeElement);
})()`);
check('sheet_focus_trap', trap, trap);
const panelInfo = await evaluate(`(async () => {
  const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || '';
  const r = await fetch('/api/state?t=' + encodeURIComponent(t));
  const d = await r.json();
  const pkg = (d.plugins || []).find((x) => (x.panels || []).length);
  return pkg ? { id: pkg.id, panel: pkg.panels[0].id } : null;
})()`);
if (panelInfo) {
  await navigate(base + sep + 'theme=light&plugin=' + encodeURIComponent(panelInfo.id));
  const opened = await evaluate("(() => { const b = document.querySelector('[data-action=\"open-panel\"]'); if (!b) return false; b.click(); return true; })()");
  let ps = null;
  for (let i = 0; i < 16; i++) {
    await sleep(350);
    ps = await evaluate(`(() => ({ open: document.querySelector('#sheet').classList.contains('open'), title: document.querySelector('#sheet-title').textContent, loading: document.body.innerText.includes('正在读取面板数据'), data: !!document.querySelector('#sheet-body .kv-list, #sheet-body .panel-frame, #sheet-body .action-result'), buttons: document.querySelectorAll('#sheet-body [data-action="panel-run"]').length, overflow: document.documentElement.scrollWidth - window.innerWidth }))()`);
    if (!ps.loading && (ps.data || ps.buttons > 0)) break;
  }
  check('panel_sheet_opens', opened && ps.open && ps.title && (ps.data || ps.buttons > 0) && ps.overflow <= 1, ps);
}
// settings tool hub replaces navigation drawer
await navigate(base + sep + 'theme=light&tab=settings', 1500);
await evaluate("document.querySelector('[data-action=\"settings-tab\"][data-stab=\"system\"]').click()");
await sleep(350);
const hub = await evaluate("(() => { const tiles = Array.from(document.querySelectorAll('.hub-tile')); return { tiles: tiles.length, labels: tiles.map((b) => b.querySelector('b').textContent), over: document.documentElement.scrollWidth - innerWidth, drawer: !!document.querySelector('#nav-drawer'), menu: !!document.querySelector('#btn-menu') }; })()");
check('settings_tool_hub_replaces_drawer', hub.tiles === 8 && hub.labels.includes('更新与版本') && hub.labels.includes('实时日志') && hub.labels.includes('全部插件配置') && hub.labels.includes('迁移与核验') && !hub.drawer && !hub.menu && hub.over <= 1, hub);
// config center
await navigate(base + sep + 'theme=light&tab=config', 1200);
const configPage = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth, edit: document.querySelectorAll('[data-action=\"open-plugin-config\"]').length, filterChips: document.querySelectorAll('.filter-panel .filter-chip').length, quickChips: document.querySelectorAll('.filter-panel .quick-chip').length }))()");
check('config_page', configPage.text.includes('全部插件配置') && configPage.edit >= 1 && configPage.overflow <= 1 && configPage.filterChips >= 2 && configPage.quickChips >= 3, { edit: configPage.edit, overflow: configPage.overflow, filterChips: configPage.filterChips, quickChips: configPage.quickChips });
// settings page and tabs
await navigate(base + sep + 'theme=light&tab=settings', 1500);
const settingsPage = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth, tabs: document.querySelectorAll('.settings-tab').length, inputs: document.querySelectorAll('#content [data-sf], #content [data-sf-check]').length, save: document.querySelectorAll('[data-action=\"save-settings\"]').length }))()");
check('settings_page', settingsPage.text.includes('系统设置') && settingsPage.tabs === 4 && settingsPage.inputs >= 4 && settingsPage.save >= 1 && settingsPage.overflow <= 1, settingsPage);
for (const [stab, expect] of [['scopes', '功能生效范围'], ['connections', 'Satori 账号'], ['system', '外部工具']]) {
  await evaluate("document.querySelector('[data-action=\"settings-tab\"][data-stab=\"" + stab + "\"]').click()");
  await sleep(300);
  const st = await evaluate("({ text: document.querySelector('#settings-body').innerText, overflow: document.documentElement.scrollWidth - window.innerWidth })");
  check('settings_tab_' + stab, st.text.includes(expect) && st.overflow <= 1, st.text.slice(0, 80));
}
// logs / audit / migrate / backups pages
await navigate(base + sep + 'theme=light&tab=logs', 1600);
const logsPage = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth, toolbar: document.querySelectorAll('.log-toolbar input, .log-toolbar select').length, lines: document.querySelectorAll('.log-line').length }))()");
check('logs_page', logsPage.text.includes('实时日志') && logsPage.toolbar >= 3 && logsPage.overflow <= 1, { toolbar: logsPage.toolbar, lines: logsPage.lines });
await navigate(base + sep + 'theme=light&tab=audit', 1200);
const auditPage = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth, items: document.querySelectorAll('.audit-item').length }))()");
check('audit_page', auditPage.text.includes('审计记录') && auditPage.overflow <= 1, { items: auditPage.items });
await navigate(base + sep + 'theme=light&tab=migrate', 1200);
const migratePage = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth }))()");
check('migrate_page', migratePage.text.includes('迁移与核验') && migratePage.text.includes('运行核验') && migratePage.overflow <= 1, migratePage.text.slice(0, 80));
await navigate(base + sep + 'theme=light&tab=backups', 1200);
const backupsPage = await evaluate("(() => ({ text: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth }))()");
check('backups_page', backupsPage.text.includes('配置备份') && backupsPage.text.includes('立即备份') && backupsPage.overflow <= 1, backupsPage.text.slice(0, 80));
// plugin config advanced fields when present
const advInfo = await evaluate("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const p = (d.plugins || []).find((x) => (x.config_schema || []).some((f) => f.advanced)); return p ? { id: p.id } : null; })()");
if (advInfo) {
  await navigate(base + sep + 'theme=light&plugin=' + encodeURIComponent(advInfo.id), 1500);
  const advSheet = await evaluate("(() => ({ open: document.querySelector('#sheet').classList.contains('open'), adv: document.querySelectorAll('#sheet-body details.adv-fields').length, save: document.querySelectorAll('#sheet-body [data-action=\"save-config\"]').length, overflow: document.documentElement.scrollWidth - window.innerWidth }))()");
  check('plugin_advanced_config_sheet', advSheet.open && advSheet.adv >= 1 && advSheet.save >= 1 && advSheet.overflow <= 1, advSheet);
}
// reduced motion
await media([{ name: 'prefers-reduced-motion', value: 'reduce' }]);
await navigate(base + sep + 'theme=light');
const motion = await evaluate("(() => { const p = getComputedStyle(document.querySelector('.page')); return { animation: p.animationName, dur: getComputedStyle(document.documentElement).getPropertyValue('--zw-dur').trim() }; })()");
check('reduced_motion_respected', motion.animation === 'none' && motion.dur === '1ms', motion);
await media([{ name: 'prefers-color-scheme', value: 'light' }]);
// weak/offline network shows error and recovers
await send('Network.emulateNetworkConditions', { offline: true, latency: 0, downloadThroughput: 0, uploadThroughput: 0 }, sid);
await evaluate("window.dispatchEvent(new Event('offline'))");
await sleep(300);
const offline = await evaluate("document.querySelector('#host-status').textContent");
check('offline_shows_error', offline.includes('断开') || offline.includes('失败') || offline.includes('未连接'), offline);
await send('Network.emulateNetworkConditions', { offline: false, latency: 0, downloadThroughput: -1, uploadThroughput: -1 }, sid);
await navigate(base);
const recovered = await evaluate("document.querySelector('#host-status').textContent");
check('online_recovers', recovered !== '' && !recovered.includes('正在连接') && (recovered.includes('在线') || recovered.includes('等待连接') || recovered.includes('待添加')), recovered);
fs.rmSync(profile, { recursive: true, force: true });
chrome.kill();
const failed = Object.entries(results).filter(([, v]) => !v.ok);
console.log(JSON.stringify({ ok: failed.length === 0, results }, null, 2));
process.exit(failed.length ? 1 : 0);
