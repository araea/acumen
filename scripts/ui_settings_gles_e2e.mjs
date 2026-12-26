#!/usr/bin/env node
// 6.3 体验验收（真实 Chromium）：
// 系统设置指令前缀列表管理、GLES 专用面板单一配置入口、
// 订阅组/接收人可读卡片与选择器、筛选/撤销/标签吸顶不重叠。
// 用法：node scripts/ui_settings_gles_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const rawUrl = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!rawUrl) { console.error('usage: ui_settings_gles_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const parsed = new URL(rawUrl);
const token = parsed.searchParams.get('t') || '';
const origin = parsed.origin;
const base = origin + '/';
const sep = '?';
const pageUrl = (qs) => origin + '/?' + qs + (token ? '&t=' + encodeURIComponent(token) : '');
const apiUrl = (p) => origin + p + (p.includes('?') ? '&' : '?') + 't=' + encodeURIComponent(token);
const port = 9860 + (process.pid % 90);
const profile = '/data/data/com.termux/files/usr/tmp/ac-gles-e2e-' + process.pid;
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
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 900) + ' :: ' + expression.slice(0, 400)); return r.result.value; };
async function waitFor(expr, timeout = 9000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(80); } return false; }
async function viewport(w, h, mobile = true, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: mobile ? 2 : 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }, { name: 'prefers-reduced-motion', value: 'no-preference' }] }, sid);
}
async function go(url, wait = 1400) {
  await send('Page.navigate', { url }, sid);
  await sleep(wait);
  await waitFor("document.body.dataset.boot==='ready' || !!document.querySelector('#groups')", 9000);
  await sleep(200);
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 420) : '')); }

try {
  /* ---------- 1. 系统设置：指令前缀列表管理 ---------- */
  await viewport(390, 844, true, false);
  await go(pageUrl('tab=settings'), 1500);
  await waitFor("!!document.querySelector('#prefix-list .prefix-chip')", 8000);
  const prefixInit = await ev(`(() => {
    const chips = [...document.querySelectorAll('#prefix-list .prefix-chip')];
    const rect = (s) => { const el = document.querySelector(s); if (!el) return null; const r = el.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height) }; };
    return {
      chips: chips.length, glyphs: chips.map((c) => c.querySelector('.prefix-glyph').textContent),
      primary: chips[0]?.classList.contains('is-primary'), hasRole: !!chips[0]?.querySelector('.prefix-role'),
      count: document.querySelector('#prefix-count')?.textContent,
      addBtn: rect('#prefix-add-btn'), input: rect('#sf-prefix-input'), remove: rect('.prefix-remove'),
      quick: [...document.querySelectorAll('.prefix-suggest')].map((b) => b.textContent.trim()),
      oldInput: !!document.querySelector('#sf-prefix'),
      overflow: document.documentElement.scrollWidth - innerWidth,
    };
  })()`);
  check('prefix.editor_rendered', prefixInit.chips === 1 && prefixInit.glyphs[0] === '!' && prefixInit.primary && prefixInit.hasRole && prefixInit.count === '1 / 8' && !prefixInit.oldInput && prefixInit.overflow <= 1, prefixInit);
  check('prefix.add_and_remove_targets_44', prefixInit.addBtn && prefixInit.input && prefixInit.remove && [prefixInit.addBtn, prefixInit.input, prefixInit.remove].every((r) => r && r.h >= 44), prefixInit);
  check('prefix.quick_suggestions_ready', prefixInit.quick.length >= 3 && prefixInit.quick.some((x) => x.includes('/')) && !prefixInit.quick.some((x) => x.includes('!')), prefixInit.quick);
  await shot('settings-prefix-light-390');

  // 按钮添加 /
  await ev(`(() => { const i = document.querySelector('#sf-prefix-input'); i.value = '/'; document.querySelector('[data-action="prefix-add"]').click(); return true; })()`);
  await sleep(160);
  let pstate = await ev("({ chips: document.querySelectorAll('#prefix-list .prefix-chip').length, glyphs: [...document.querySelectorAll('.prefix-glyph')].map(e => e.textContent), dirty: !document.querySelector('#settings-dirty').hidden, saveDisabled: document.querySelector('[data-action=\"save-settings\"]').disabled, count: document.querySelector('#prefix-count').textContent, inputVal: document.querySelector('#sf-prefix-input').value })");
  check('prefix.add_button_adds_and_marks_dirty', pstate.chips === 2 && pstate.glyphs.join(',') === '!,/' && pstate.dirty && !pstate.saveDisabled && pstate.count === '2 / 8' && pstate.inputVal === '', pstate);

  // 重复前缀内联校验
  await ev(`(() => { const i = document.querySelector('#sf-prefix-input'); i.value = '!'; document.querySelector('[data-action="prefix-add"]').click(); return true; })()`);
  await sleep(120);
  let dupe = await ev("({ chips: document.querySelectorAll('#prefix-list .prefix-chip').length, err: document.querySelector('#prefix-error').hidden ? '' : document.querySelector('#prefix-error').textContent, invalid: document.querySelector('#sf-prefix-input').getAttribute('aria-invalid') })");
  check('prefix.duplicate_inline_error', dupe.chips === 2 && dupe.err.includes('已经在列表里') && dupe.invalid === 'true', dupe);

  // Enter 添加全角 ！
  await ev(`(() => { const i = document.querySelector('#sf-prefix-input'); i.value = '！'; i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); return true; })()`);
  await sleep(160);
  pstate = await ev("({ chips: document.querySelectorAll('#prefix-list .prefix-chip').length, glyphs: [...document.querySelectorAll('.prefix-glyph')].map(e => e.textContent), errHidden: document.querySelector('#prefix-error').hidden })");
  check('prefix.enter_adds_fullwidth', pstate.chips === 3 && pstate.glyphs.join(',') === '!,/,！' && pstate.errHidden, pstate);

  // 设为主前缀
  await ev(`(() => { const b = [...document.querySelectorAll('[data-action="prefix-primary"]')].find(x => x.dataset.prefix === '/'); b.click(); return true; })()`);
  await sleep(160);
  pstate = await ev("({ glyphs: [...document.querySelectorAll('.prefix-glyph')].map(e => e.textContent), firstPrimary: document.querySelector('#prefix-list .prefix-chip').classList.contains('is-primary'), firstGlyph: document.querySelector('#prefix-list .prefix-chip .prefix-glyph').textContent, primaryRole: !!document.querySelector('#prefix-list .prefix-chip .prefix-role') })");
  check('prefix.make_primary_reorders', pstate.glyphs.join(',') === '/,!,！' && pstate.firstPrimary && pstate.firstGlyph === '/' && pstate.primaryRole, pstate);

  // 删除 ！
  await ev(`(() => { const b = [...document.querySelectorAll('[data-action="prefix-remove"]')].find(x => x.dataset.prefix === '！'); b.click(); return true; })()`);
  await sleep(160);
  pstate = await ev("({ chips: document.querySelectorAll('#prefix-list .prefix-chip').length, glyphs: [...document.querySelectorAll('.prefix-glyph')].map(e => e.textContent), count: document.querySelector('#prefix-count').textContent })");
  check('prefix.remove_deletes', pstate.chips === 2 && pstate.glyphs.join(',') === '/,!' && pstate.count === '2 / 8', pstate);

  // 保存并校验热加载 / API 持久化
  await ev("document.querySelector('[data-action=\"save-settings\"]').click()");
  const savedSettings = await waitFor("document.querySelector('#settings-dirty')?.hidden === true && /已保存/.test(document.querySelector('#toast')?.textContent || '')", 9000);
  const persisted = await ev(`(async () => { const r = await fetch(${JSON.stringify(apiUrl('/api/settings'))}); const d = await r.json(); return { prefixes: d.settings.command_prefix, toast: document.querySelector('#toast')?.textContent || '' }; })()`);
  check('prefix.save_persists_list', savedSettings && persisted.prefixes.join(',') === '/,!' && persisted.toast.includes('设置已保存'), persisted);

  // 至少保留一个前缀
  await ev(`(() => { const b = [...document.querySelectorAll('[data-action="prefix-remove"]')].find(x => x.dataset.prefix === '!'); b.click(); return true; })()`);
  await sleep(140);
  await ev(`(() => { const b = [...document.querySelectorAll('[data-action="prefix-remove"]')].find(x => x.dataset.prefix === '/'); b.click(); return true; })()`);
  await sleep(140);
  const lastGuard = await ev("({ chips: document.querySelectorAll('#prefix-list .prefix-chip').length, err: document.querySelector('#prefix-error').hidden ? '' : document.querySelector('#prefix-error').textContent })");
  check('prefix.last_one_guarded', lastGuard.chips === 1 && lastGuard.err.includes('至少保留一个'), lastGuard);
  await ev("document.querySelector('[data-action=\"reset-settings-form\"]').click()");
  await sleep(200);
  const afterReset = await ev("({ chips: document.querySelectorAll('#prefix-list .prefix-chip').length, glyphs: [...document.querySelectorAll('.prefix-glyph')].map(e => e.textContent) })");
  check('prefix.undo_restores_saved', afterReset.chips === 2 && afterReset.glyphs.join(',') === '/,!', afterReset);

  await viewport(1280, 900, false, false);
  await go(pageUrl('tab=settings'), 1500);
  await waitFor("!!document.querySelector('#prefix-list .prefix-chip')", 8000);
  await shot('settings-prefix-light-1280');

  /* ---------- 2. GLES 配置单一入口：不在控制台重复渲染 ---------- */
  const stateInfo = await ev(`(async () => { const r = await fetch(${JSON.stringify(apiUrl('/api/state'))}); const d = await r.json(); const p = (d.plugins || []).find(x => x.id === 'gles'); return p ? { manages: !!(p.panels || []).find(x => x.manages_config), schemaKeys: (p.config_schema || []).map(x => x.key), panelId: (p.panels || [])[0]?.id } : null; })()`);
  check('gles.manifest_panel_manages_config', stateInfo && stateInfo.manages && stateInfo.schemaKeys.includes('access_token') && stateInfo.panelId === 'gles_console', stateInfo);
  await go(pageUrl('tab=config'), 1500);
  await waitFor("document.body.dataset.boot==='ready'", 8000);
  const configPage = await ev(`(() => {
    const cards = [...document.querySelectorAll('.card')];
    const card = cards.find(c => /GLES 仓库/.test(c.textContent));
    if (!card) return null;
    return { text: card.textContent, hasPanelChip: /面板内配置/.test(card.textContent), hasOldCount: /23 项配置/.test(card.textContent), primaryAction: card.querySelector('.mini-btn.primary')?.dataset.action, primaryPanel: card.querySelector('.mini-btn.primary')?.dataset.panel };
  })()`);
  check('gles.config_card_panel_only', configPage && configPage.hasPanelChip && !configPage.hasOldCount && configPage.primaryAction === 'open-panel' && configPage.primaryPanel === 'gles_console', configPage);

  await go(pageUrl('plugin=gles'), 1700);
  await waitFor("document.querySelector('#sheet')?.classList.contains('open')", 8000);
  const pluginSheet = await ev(`(() => {
    const sheet = document.querySelector('#sheet-body'); const r = document.querySelector('#sheet');
    return {
      open: r.classList.contains('open'), title: document.querySelector('#sheet-title').textContent,
      hub: !!sheet.querySelector('.panel-config-hub'), hubText: sheet.querySelector('.panel-config-hub')?.textContent || '',
      cfgToolbar: document.querySelectorAll('#sheet-body .cfg-toolbar').length,
      cfgFields: document.querySelectorAll('#sheet-body [data-config]').length,
      secConfigFields: document.querySelectorAll('#sec-config [data-config], #sec-config .p-field').length,
      tokenConfigFields: sheet.querySelectorAll('#access_token, [data-config="access_token"], [data-config-key="access_token"]').length,
      navTexts: [...document.querySelectorAll('#sheet-body .cfg-nav-btn')].map(b => b.textContent),
      openButtons: [...sheet.querySelectorAll('[data-action="open-panel"][data-panel="gles_console"]')].length,
      savebarHidden: document.querySelector('#sheet-savebar')?.hidden !== false,
      overflow: document.documentElement.scrollWidth - innerWidth,
    };
  })()`);
  check('gles.sheet_no_duplicate_config', pluginSheet.open && pluginSheet.hub && pluginSheet.cfgToolbar === 0 && pluginSheet.cfgFields === 0 && pluginSheet.secConfigFields === 0 && pluginSheet.tokenConfigFields === 0 && pluginSheet.openButtons >= 1 && pluginSheet.savebarHidden && pluginSheet.overflow <= 1, pluginSheet);
  await shot('gles-config-hub-light-1280');

  await ev("document.querySelector('#sheet-body [data-action=\"open-panel\"][data-panel=\"gles_console\"]').click()");
  await waitFor("!!document.querySelector('#sheet-body .panel-frame-config')", 9000);
  await sleep(700);
  const panelSheet = await ev(`(() => {
    const frame = document.querySelector('#sheet-body .panel-frame-config'); const r = frame?.getBoundingClientRect();
    return { hasFrame: !!frame, src: frame?.getAttribute('src') || '', h: r ? Math.round(r.height) : 0, w: r ? Math.round(r.width) : 0, zhBtn: document.querySelectorAll('#sheet-body [data-action="open-plugin-config"]').length, title: document.querySelector('#sheet-title').textContent, desc: document.querySelectorAll('#sheet-body .card-sub').length, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('gles.panel_sheet_is_sole_config_surface', panelSheet.hasFrame && panelSheet.src.includes('/api/plugins/gles/panel/gles_console/page') && panelSheet.h >= 500 && panelSheet.h <= 900 && panelSheet.zhBtn === 0 && panelSheet.overflow <= 1, panelSheet);
  await shot('gles-panel-sheet-light-1280');

  /* ---------- 3. GLES 推送台：标签、吸顶不重叠、可读订阅与选择器 ---------- */
  const panelUrl = apiUrl('/api/plugins/gles/panel/gles_console/page');
  await viewport(390, 844, true, false);
  await send('Page.navigate', { url: panelUrl }, sid);
  await sleep(1400);
  await waitFor("document.querySelectorAll('#groups .group').length >= 1", 9000);
  await sleep(300);
  await shot('gles-overview-light-390');

  const tabsState = await ev(`(() => {
    const top = document.querySelector('.top').getBoundingClientRect(), tabs = document.querySelector('#tabs').getBoundingClientRect();
    return { tabs: [...document.querySelectorAll('#tabs [role=tab]')].map(b => b.textContent.trim()), selected: document.querySelector('#tabs [aria-selected=true]')?.dataset.tab, sticky: getComputedStyle(document.querySelector('#appbar')).position, jumpRows: document.querySelectorAll('.jump').length, noOverlap: tabs.top >= top.bottom - 1, tokenInDom: /只读令牌|access_token/.test(document.body.innerHTML), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('gles.tabs_ready_no_overlap', tabsState.tabs.length === 5 && tabsState.selected === 'overview' && tabsState.sticky === 'sticky' && tabsState.jumpRows === 0 && tabsState.noOverlap && tabsState.tokenInDom && tabsState.overflow <= 1, tabsState);

  // 滚动后吸顶标签可点且不重叠
  await ev("window.scrollTo(0, 520)"); await sleep(260);
  const scrolled = await ev(`(() => {
    const bar = document.querySelector('#appbar').getBoundingClientRect();
    const top = document.querySelector('.top').getBoundingClientRect();
    const tabs = document.querySelector('#tabs').getBoundingClientRect();
    const b = document.querySelector('#tab-subs').getBoundingClientRect();
    const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
    return { barTop: Math.round(bar.top), topBottom: Math.round(top.bottom), tabsTop: Math.round(tabs.top), tabsBottom: Math.round(tabs.bottom), hit: hit?.closest('[data-tab]')?.dataset.tab || '', stuck: document.querySelector('#appbar').classList.contains('is-scrolled') };
  })()`);
  check('gles.scroll_header_fixed_no_overlap', scrolled.barTop === 0 && scrolled.tabsTop >= scrolled.topBottom - 1 && scrolled.hit === 'subs' && scrolled.stuck, scrolled);

  await ev("document.querySelector('#tab-subs').click()"); await sleep(450);
  const subsView = await ev(`(() => {
    const groups = [...document.querySelectorAll('#groups .group')];
    return {
      visible: !document.querySelector('#sec-subs').hidden, groups: groups.length,
      summaries: groups.map(g => [...g.querySelectorAll('.sum-chip')].map(c => c.textContent)),
      recipientTexts: groups.map(g => [...g.querySelectorAll('.rec-card')].map(c => c.textContent.replace(/\\s+/g, ' ').trim())),
      badges: groups.map(g => [...g.querySelectorAll('.rec-card .plat-badge')].map(b => b.textContent)),
      recNames: groups.map(g => [...g.querySelectorAll('.rec-name')].map(b => b.textContent)),
      filterOpen: groups.map(g => g.querySelector('.filter-fold')?.open),
      summaryText: groups[2]?.querySelector('.fold-sum')?.textContent || '',
      addBtn: !!document.querySelector('#addGroupBtn'),
      overflow: document.documentElement.scrollWidth - innerWidth,
    };
  })()`);
  check('gles.subs_human_readable_cards', subsView.visible && subsView.groups === 3 && subsView.summaries[0].some(x => x.includes('1/1 个接收人')) && subsView.summaries[0].some(x => x.includes('夜班')) && subsView.summaries[1].some(x => x.includes('已停用')) && subsView.summaries[2].some(x => x.includes('美辰')) && subsView.recNames[0].includes('王宇波 王师傅') && subsView.badges[0].includes('微信私聊') && subsView.badges[1].includes('微信群') && subsView.filterOpen[2] === true && subsView.filterOpen[0] === false && subsView.summaryText.includes('美辰') && subsView.summaryText.includes('雾灯') && subsView.summaryText.includes('排序单') && subsView.addBtn && subsView.overflow <= 1, subsView);
  await shot('gles-subs-light-390');

  // 选择器：打开、校验、手动添加、移除撤销
  await ev("document.querySelector('#groups .group [data-act=\"addrec\"]').click()");
  await waitFor("!document.querySelector('#picker').hidden", 6000);
  await sleep(300);
  const pickerOpen = await ev(`(() => {
    const p = document.querySelector('#picker'); const sheet = p.querySelector('.sheet'); const r = sheet.getBoundingClientRect();
    return { open: !p.hidden, title: document.querySelector('#pickerTitle').textContent, sub: document.querySelector('#pickerSub').textContent, tabs: document.querySelectorAll('#pickerTabs button').length, fits: r.left >= 0 && r.right <= innerWidth + 1 && r.bottom <= innerHeight + 1 && r.height > 200, mode: 'recent', overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('gles.picker_opens_scoped', pickerOpen.open && pickerOpen.sub.includes('王宇波 王师傅') && pickerOpen.tabs === 4 && pickerOpen.fits && pickerOpen.overflow <= 1, pickerOpen);
  await ev("document.querySelector('#pickerTabs [data-ptab=\"manual\"]').click()"); await sleep(200);
  const manualUi = await ev("({ manualVisible: !document.querySelector('#pickerManualRow').classList.contains('hidden'), target: !!document.querySelector('#pickerManualTarget'), add: !!document.querySelector('#pickerManualAdd'), hint: document.querySelector('#pickerList').textContent.slice(0, 60) })");
  check('gles.picker_manual_form', manualUi.manualVisible && manualUi.target && manualUi.add, manualUi);
  // 无效目标校验
  await ev(`(() => { document.querySelector('#pickerManualTarget').value = 'not-a-target'; document.querySelector('#pickerManualName').value = '坏目标'; document.querySelector('#pickerManualAdd').click(); return true; })()`);
  await sleep(200);
  const manualBad = await ev("({ open: !document.querySelector('#picker').hidden, err: document.querySelector('#pickerManualError').classList.contains('hidden') ? '' : document.querySelector('#pickerManualError').textContent, cards: document.querySelectorAll('#groups .group')[0].querySelectorAll('.rec-card').length })");
  check('gles.picker_manual_validates', manualBad.open && manualBad.err.includes('目标格式不对') && manualBad.cards === 1, manualBad);
  // 有效手动添加
  await ev(`(() => { document.querySelector('#pickerManualTarget').value = 'wechat:group:123456@chatroom'; document.querySelector('#pickerManualName').value = '测试新群'; document.querySelector('#pickerManualAdd').click(); return true; })()`);
  await waitFor("document.querySelector('#picker').hidden", 4000);
  await sleep(250);
  const added = await ev(`(() => {
    const card = [...document.querySelectorAll('#groups .group')[0].querySelectorAll('.rec-card')].find(c => /测试新群/.test(c.textContent));
    return { closed: document.querySelector('#picker').hidden, cards: document.querySelectorAll('#groups .group')[0].querySelectorAll('.rec-card').length, newCard: card ? { name: card.querySelector('.rec-name').textContent, badge: card.querySelector('.plat-badge').textContent, target: card.querySelector('.rec-target').textContent } : null, dirty: /未保存/.test(document.querySelector('#saveState').textContent), subsDot: !document.querySelector('[data-dirty-tab="subs"]').hidden, toast: document.querySelector('#toast').textContent };
  })()`);
  check('gles.picker_adds_human_card', added.closed && added.cards === 2 && added.newCard && added.newCard.name === '测试新群' && added.newCard.badge === '微信群' && added.newCard.target === 'wechat:group:123456@chatroom' && added.dirty && added.subsDot, added);

  // 筛选 chip 切换 + 自定义添加 + 汇总实时更新
  await ev(`(() => { const g = document.querySelectorAll('#groups .group')[2]; const b = [...g.querySelectorAll('.chip[data-act="chip"]')].find(x => x.dataset.field === 'suppliers' && x.dataset.val === '美辰'); b.click(); return true; })()`);
  await sleep(220);
  const chipOff = await ev(`(() => { const g = document.querySelectorAll('#groups .group')[2]; const b = [...g.querySelectorAll('.chip[data-act="chip"]')].find(x => x.dataset.field === 'suppliers' && x.dataset.val === '美辰'); return { pressed: b.getAttribute('aria-pressed'), on: b.classList.contains('on'), summary: g.querySelector('.fold-sum').textContent, summaryChips: [...g.querySelectorAll('.sum-chip')].map(c => c.textContent) }; })()`);
  check('gles.filter_chip_updates_summary', chipOff.pressed === 'false' && !chipOff.on && !chipOff.summary.includes('美辰') && !chipOff.summaryChips.some(x => x.includes('美辰')), chipOff);
  await ev(`(() => { const g = document.querySelectorAll('#groups .group')[2]; const inp = g.querySelector('[data-custom-input][data-field="suppliers"]'); inp.value = '测试供应商'; const btn = g.querySelector('[data-act="addcustom"][data-field="suppliers"]'); btn.click(); return true; })()`);
  await sleep(250);
  const customAdded = await ev(`(() => { const g = document.querySelectorAll('#groups .group')[2]; const b = [...g.querySelectorAll('.chip[data-act="chip"]')].find(x => x.dataset.field === 'suppliers' && x.dataset.val === '测试供应商'); return { chip: !!b, on: b?.classList.contains('on'), foldOpen: g.querySelector('.filter-fold').open, foldSum: g.querySelector('.fold-sum').textContent }; })()`);
  check('gles.filter_custom_add_no_prompt', customAdded.chip && customAdded.on && customAdded.foldOpen && customAdded.foldSum.includes('测试供应商'), customAdded);

  // 新建组 -> 选择器自动打开 -> 关闭 -> 删除 -> 撤销
  await ev("document.querySelector('#addGroupBtn').click()");
  await waitFor("document.querySelectorAll('#groups .group').length === 4 && !document.querySelector('#picker').hidden", 4000);
  const newGroup = await ev("({ groups: document.querySelectorAll('#groups .group').length, pickerOpen: !document.querySelector('#picker').hidden, emptyText: document.querySelectorAll('#groups .group')[3].textContent.includes('还没有接收人') })");
  check('gles.add_group_opens_picker', newGroup.groups === 4 && newGroup.pickerOpen, newGroup);
  await ev("document.querySelector('#picker .icon-btn[data-act=\"picker-close\"]').click()"); await sleep(220);
  await ev("document.querySelectorAll('#groups .group')[3].querySelector('[data-act=\"rmgroup\"]').click()"); await sleep(220);
  const removed = await ev("({ groups: document.querySelectorAll('#groups .group').length, toastAct: !document.querySelector('#toastAct').hidden, toastText: document.querySelector('#toastAct').textContent })");
  check('gles.remove_group_undo_affordance', removed.groups === 3 && removed.toastAct && removed.toastText === '撤销', removed);
  await ev("document.querySelector('#toastAct').click()"); await sleep(250);
  const undone = await ev("({ groups: document.querySelectorAll('#groups .group').length, restored: document.querySelectorAll('#groups .group')[3]?.textContent.includes('还没有接收人') })");
  check('gles.remove_group_undo_restores', undone.groups === 4 && undone.restored, undone);

  // 站点与推送：无令牌、分段、周期时刻增删
  await ev("document.querySelector('#tab-settings').click()"); await sleep(400);
  const setView = await ev(`(() => {
    const r = (s) => { const e = document.querySelector(s); const b = e?.getBoundingClientRect(); return b ? { h: Math.round(b.height) } : null; };
    const sec = document.querySelector('#sec-settings');
    return { visible: !sec.hidden, tokenFields: sec.querySelectorAll('#access_token, [data-token]').length, tokenText: /只读令牌|access_token/.test(sec.innerHTML), tokenHint: /Bearer|api_token/.test(sec.querySelector('#tokenHint')?.textContent || ''), tokenAutocomplete: sec.querySelector('#access_token')?.getAttribute('autocomplete') || '', siteH: r('#site_url')?.h, segCount: sec.querySelectorAll('.seg').length, switchCount: sec.querySelectorAll('.switch-card').length, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('gles.settings_token_auth_field', setView.visible && setView.tokenFields === 1 && setView.tokenText && setView.tokenHint && setView.tokenAutocomplete === 'new-password' && setView.siteH >= 44 && setView.segCount >= 4 && setView.switchCount >= 10 && setView.overflow <= 1, setView);
  await ev(`(() => { const inp = document.querySelector('#periodTimeInput'); inp.value = '11:30'; document.querySelector('[data-act="addtime"]').click(); return true; })()`);
  await sleep(200);
  const timeAdded = await ev("({ chips: [...document.querySelectorAll('#periodTimes .time-chip')].map(e => e.textContent.trim()), hidden: document.querySelector('#period_times').value })");
  check('gles.period_time_add_list', timeAdded.chips.some(x => x.includes('11:30')) && timeAdded.hidden.includes('11:30'), timeAdded);
  await ev(`(() => { const inp = document.querySelector('#periodTimeInput'); inp.value = '13:00'; document.querySelector('[data-act="addtime"]').click(); return true; })()`);
  await sleep(150);
  const timeRejected = await ev("({ count: document.querySelectorAll('#periodTimes .time-chip').length, toast: document.querySelector('#toast').textContent })");
  check('gles.period_time_range_guard', timeRejected.count === 2 && timeRejected.toast.includes('07:00–12:00'), timeRejected);
  await ev(`(() => { const b = [...document.querySelectorAll('[data-act="rmtime"]')].find(x => x.dataset.time === '11:30'); b.click(); return true; })()`);
  await sleep(180);
  const timeRemoved = await ev("document.querySelectorAll('#periodTimes .time-chip').length");
  check('gles.period_time_remove', timeRemoved === 1, timeRemoved);
  await ev(`(() => { const seg = document.querySelector('.seg[data-setseg="push_format"]'); const b = [...seg.querySelectorAll('button')].find(x => x.dataset.val === 'both'); b.click(); return true; })()`);
  await sleep(160);
  const segChanged = await ev("({ hidden: document.querySelector('#push_format').value, active: document.querySelector('.seg[data-setseg=\"push_format\"] button.on')?.dataset.val, dirty: /未保存/.test(document.querySelector('#saveState').textContent), settingsDot: !document.querySelector('[data-dirty-tab=\"settings\"]').hidden })");
  check('gles.settings_segment_marks_dirty', segChanged.hidden === 'both' && segChanged.active === 'both' && segChanged.dirty && segChanged.settingsDot, segChanged);
  await shot('gles-settings-light-390');

  // 总览指标 + 预览 tab
  await ev("document.querySelector('#tab-preview').click()"); await sleep(350);
  const previewVisible = await ev("({ visible: !document.querySelector('#sec-preview').hidden, targetChips: document.querySelectorAll('#previewTargetChips .target-chip').length, labels: [...document.querySelectorAll('#previewTargetChips .target-chip')].map(b => b.textContent) })");
  check('gles.preview_targets_from_subs', previewVisible.visible && previewVisible.targetChips >= 2 && previewVisible.labels.includes('测试新群'), previewVisible);
  await ev("document.querySelector('#previewBtn').click()");
  await waitFor("/本班统计/.test(document.querySelector('#previewOut')?.textContent || '')", 8000);
  const previewOut = await ev("document.querySelector('#previewOut').textContent");
  check('gles.preview_generates', previewOut.includes('本班统计'), previewOut.slice(0, 120));

  // 放弃修改恢复服务端状态
  await ev("document.querySelector('#resetBtn').click()");
  await waitFor("document.querySelector('#resetBtn').disabled === true", 6000);
  await sleep(200);
  await ev("document.querySelector('#tab-subs').click()"); await sleep(300);
  const resetSubs = await ev(`(() => {
    const g = [...document.querySelectorAll('#groups .group')];
    return { groups: g.length, recs: g.map(x => x.querySelectorAll('.rec-card').length), summary: g[2]?.querySelector('.fold-sum')?.textContent || '', push: document.querySelector('#push_format').value, dirty: /未保存/.test(document.querySelector('#saveState').textContent) };
  })()`);
  check('gles.discard_restores_saved', resetSubs.groups === 3 && resetSubs.recs.join(',') === '1,1,1' && resetSubs.summary.includes('美辰') && !resetSubs.summary.includes('测试供应商') && resetSubs.push === 'image' && !resetSubs.dirty, resetSubs);

  // 桌面宽屏排版与暗色
  await viewport(1280, 900, false, false);
  await send('Page.navigate', { url: panelUrl }, sid);
  await sleep(1300); await waitFor("document.querySelectorAll('#groups .group').length >= 1", 8000); await sleep(250);
  await ev("document.querySelector('#tab-subs').click()"); await sleep(400);
  const desktop = await ev(`(() => { const g = document.querySelector('#groups .group'); const r = g.getBoundingClientRect(); return { w: Math.round(r.width), cards: document.querySelectorAll('#groups .group').length, overflow: document.documentElement.scrollWidth - innerWidth, topWidth: Math.round(document.querySelector('#appbar').getBoundingClientRect().width) }; })()`);
  check('gles.desktop_layout', desktop.cards === 3 && desktop.w <= 1080 && desktop.w > 800 && desktop.overflow <= 1, desktop);
  await shot('gles-subs-light-1280');

  await viewport(390, 844, true, true);
  await send('Page.navigate', { url: panelUrl }, sid);
  await sleep(1200); await waitFor("document.querySelectorAll('#groups .group').length >= 1", 8000); await sleep(250);
  await ev("document.querySelector('#tab-subs').click()"); await sleep(350);
  const dark = await ev(`(() => ({ bodyBg: getComputedStyle(document.body).backgroundColor, text: getComputedStyle(document.body).color, overflow: document.documentElement.scrollWidth - innerWidth, cards: document.querySelectorAll('#groups .group').length, summary: document.querySelector('#groups .group .sum-chip')?.textContent || '' }))()`);
  check('gles.dark_theme_ok', dark.bodyBg === 'rgb(18, 19, 20)' && dark.overflow <= 1 && dark.cards === 3, dark);
  await shot('gles-subs-dark-390');

  // 零 JS 异常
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
