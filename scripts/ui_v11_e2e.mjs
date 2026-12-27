#!/usr/bin/env node
// 知微 11.0 WebUI 验收（真实 Chromium）：
// 1) 指令速查 / 帮助与指令：平面排版、无冗余代码块背景、搜索与复制、移动/桌面不溢出
// 2) 管理与高级信息：双栏对齐、能力清单、维护按钮等宽、说明去背景盒
// 3) 批量管理：已安装批量卸载 / 发现页批量安装、全选、确认、结果与退出
// 用法：node scripts/ui_v11_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_v11_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9700 + (process.pid % 60);
const profile = '/data/data/com.termux/files/usr/tmp/ac-v11-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let version;
for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {} await sleep(80); }
if (!version) { console.error('chromium did not start'); process.exit(2); }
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
await send('Browser.grantPermissions', { origin: new URL(url).origin, permissions: ['clipboardReadWrite', 'clipboardSanitizedWrite'] }).catch(() => {});
const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 500)); return r.result.value; };
async function waitFor(expression, timeout = 15000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(80); } return false; }
const sep = url.includes('?') ? '&' : '?';
const token = new URL(url).searchParams.get('t') || '';
const origin = new URL(url).origin;
async function statePlugins() {
  const r = await ev(`(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ${JSON.stringify(token)}; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); return (d.plugins || []).map((p) => p.id); })()`);
  return r || [];
}
async function viewport(w, h, mobile, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid);
}
async function go(query, w = 390, h = 844, dark = false, waitMs = 1400) {
  await viewport(w, h, w < 760, dark);
  await send('Page.navigate', { url: url + sep + query }, sid);
  await sleep(waitMs);
  await waitFor("document.body.dataset.boot==='ready' && !!document.querySelector('#content .page, #content .issue-card')");
  await sleep(140);
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
const results = {}; const metrics = {};
function check(name, ok, detail = '') { results[name] = { ok: !!ok, detail: typeof detail === 'string' ? detail.slice(0, 1200) : JSON.stringify(detail).slice(0, 1200) }; if (!ok) console.error('FAIL', name, detail); }
try {
  // ---------- 1) 指令速查 / 帮助与指令 ----------
  await go('tab=home&theme=light', 390, 844, false, 1700);
  await ev("document.querySelector('#btn-help').click()");
  await waitFor("document.querySelector('#sheet').classList.contains('open') && document.querySelectorAll('#help-results .help-cmd').length >= 1", 10000);
  await sleep(320);
  const helpStyle = await ev(`(() => {
    const s = document.querySelector('#sheet-body');
    const code = document.querySelector('#help-results .help-code');
    const item = document.querySelector('#help-results .cmd-item');
    const ex = document.querySelector('#help-results .cmd-ex-btn');
    const plugin = document.querySelector('#help-results .help-plugin');
    const cs = (el) => el ? getComputedStyle(el) : null;
    const alpha = (c) => { const m = String(c || '').match(/rgba?\\(([^)]+)\\)/); if (!m) return 1; const p = m[1].split(/[,\\s/]+/).filter(Boolean).map(Number); return p.length > 3 ? p[3] : 1; };
    return {
      open: document.querySelector('#sheet').classList.contains('open'),
      items: document.querySelectorAll('#help-results .help-cmd').length,
      codeBgA: alpha(cs(code)?.backgroundColor), itemBgA: alpha(cs(item)?.backgroundColor), exBgA: alpha(cs(ex)?.backgroundColor),
      codeFont: cs(code)?.fontFamily || '', pluginBorder: cs(plugin)?.borderTopWidth || '',
      overflow: s.scrollWidth - s.clientWidth,
      cats: document.querySelectorAll('.help-cat').length,
    };
  })()`);
  check('help.opens_and_flat_commands', helpStyle.open && helpStyle.items >= 1 && helpStyle.codeBgA === 0 && helpStyle.itemBgA === 0 && helpStyle.exBgA === 0, helpStyle);
  check('help.no_horizontal_overflow', helpStyle.overflow <= 1, helpStyle.overflow);
  if (outDir) await shot('help-mobile-light');
  // 搜索：焦点保持、命中高亮、耗时
  const searchRes = await ev(`(async () => {
    const inp = document.querySelector('#help-search-input');
    inp.focus();
    const t0 = performance.now();
    inp.value = '更新';
    inp.dispatchEvent(new Event('input', { bubbles: true }));
    const ms = performance.now() - t0;
    await new Promise((r) => setTimeout(r, 40));
    return { ms: +ms.toFixed(2), val: inp.value, focused: document.activeElement === inp, cmdCount: document.querySelectorAll('#help-results .help-cmd').length, marks: document.querySelectorAll('#help-results mark').length };
  })()`);
  metrics.help_search_ms = searchRes.ms;
  check('help.search_fast_and_keeps_focus', searchRes.focused && searchRes.val === '更新' && searchRes.marks >= 1, searchRes);
  // 复制短命令
  await ev("document.querySelector('#help-results .help-code').click()");
  await sleep(260);
  const copyRes = await ev(`({ toast: document.querySelector('#toast').textContent, hasBracket: document.querySelector('#toast').textContent.includes('[') })`);
  check('help.click_code_copies_short_command', copyRes.toast.includes('已复制') && !copyRes.hasBracket, copyRes);
  const copyBtn = await ev(`(() => {
    const b = document.querySelector('#help-results .cmd-copy');
    if (!b) return { ok: false };
    b.click();
    return { ok: true, html: b.innerHTML.slice(0, 120), icon: !!b.querySelector('svg.ico') };
  })()`);
  await sleep(200);
  const copyLabel = await ev(`(() => { const b = document.querySelector('#help-results .cmd-copy'); return { text: b ? b.textContent : '', copied: b ? b.classList.contains('is-copied') : false }; })()`);
  check('help.copy_button_feedback_with_icon', copyBtn.ok && copyBtn.icon && (copyLabel.copied || copyLabel.text.includes('已复制')), { copyBtn, copyLabel });
  // 桌面宽屏侧栏
  await viewport(1280, 960, false, false); await sleep(360);
  await ev("(() => { const i = document.querySelector('#help-search-input'); i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); })()");
  await sleep(200);
  const helpDesk = await ev(`(() => { const side = document.querySelector('#help-side'); const r = side.getBoundingClientRect(); return { visible: getComputedStyle(side).display !== 'none' && r.width > 120, items: side.querySelectorAll('.help-side-item').length }; })()`);
  check('help.desktop_sidebar', helpDesk.visible && helpDesk.items >= 5, helpDesk);
  if (outDir) await shot('help-desktop-light');
  await ev("document.querySelector('#sheet-close').click()"); await sleep(300);

  // 深色帮助（真实 theme 切换）
  await go('tab=home&theme=dark', 390, 844, true, 1600);
  await ev("document.querySelector('#btn-help').click()"); await sleep(900);
  const helpDark = await ev(`(() => {
    const bg = getComputedStyle(document.body).backgroundColor;
    const code = document.querySelector('#help-results .help-code');
    const fg = code ? getComputedStyle(code).color : '';
    return { bg, fg };
  })()`);
  check('help.dark_theme_readable', helpDark.bg !== 'rgb(250, 250, 250)' && helpDark.fg !== '', helpDark);
  if (outDir) await shot('help-mobile-dark');
  await ev("document.querySelector('#sheet-close').click()"); await sleep(250);

  // ---------- 2) 插件配置页：指令速查 + 管理与高级信息 ----------
  await go('plugin=autoreply&theme=light', 390, 844, false, 1500);
  await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('.plugin-manage')", 8000);
  await sleep(250);
  const manageFolded = await ev(`(() => { const d = document.querySelector('details.plugin-manage'); return { open: d.open, summary: d.querySelector('summary').textContent, meta: d.querySelector('.pm-summary-meta')?.textContent || '' }; })()`);
  check('manage.folded_by_default', !manageFolded.open && manageFolded.summary.includes('管理与高级信息') && manageFolded.meta.includes('v'), manageFolded);
  await ev("(() => { const d = document.querySelector('details.plugin-manage'); d.open = true; const b = document.querySelector('#sheet-body'); const s = document.querySelector('#sec-commands'); if (s) b.scrollTop = s.getBoundingClientRect().top - b.getBoundingClientRect().top + b.scrollTop - 8; })()");
  await sleep(320);
  const cmdStyle = await ev(`(() => {
    const s = document.querySelector('#sheet-body');
    const boxes = [...document.querySelectorAll('#sec-commands .cmd-item')];
    const alpha = (c) => { const m = String(c || '').match(/rgba?\\(([^)]+)\\)/); if (!m) return 1; const p = m[1].split(/[,\\s/]+/).filter(Boolean).map(Number); return p.length > 3 ? p[3] : 1; };
    const code = document.querySelector('#sec-commands .help-code');
    const ex = document.querySelector('#sec-commands .cmd-ex-btn');
    const copy = document.querySelector('#sec-commands .cmd-copy');
    return { items: boxes.length, itemBg: alpha(getComputedStyle(boxes[0]).backgroundColor), codeBg: alpha(getComputedStyle(code).backgroundColor), exBg: alpha(getComputedStyle(ex).backgroundColor), copyIcon: !!copy.querySelector('svg.ico'), count: document.querySelector('[data-cmd-count]')?.textContent || '', overflow: s.scrollWidth - s.clientWidth };
  })()`);
  check('plugin_commands.flat_without_nested_code_blocks', cmdStyle.items >= 1 && cmdStyle.itemBg === 0 && cmdStyle.codeBg === 0 && cmdStyle.exBg === 0 && cmdStyle.copyIcon, cmdStyle);
  check('plugin_commands.no_horizontal_overflow', cmdStyle.overflow <= 1, cmdStyle.overflow);
  if (outDir) await shot('plugin-commands-mobile-light');
  // 管理与高级信息布局
  await ev("(() => { const b = document.querySelector('#sheet-body'); const d = document.querySelector('.plugin-manage'); b.scrollTop = d.getBoundingClientRect().top - b.getBoundingClientRect().top + b.scrollTop - 10; })()");
  await sleep(260);
  const manageLayout = await ev(`(() => {
    const d = document.querySelector('.plugin-manage');
    const body = document.querySelector('#sheet-body');
    const perms = [...d.querySelectorAll('.perm-item')];
    const actions = [...d.querySelectorAll('.pm-action')];
    const notes = [...d.querySelectorAll('.pm-notes li')];
    const alpha = (c) => { const m = String(c || '').match(/rgba?\\(([^)]+)\\)/); if (!m) return 1; const p = m[1].split(/[,\\s/]+/).filter(Boolean).map(Number); return p.length > 3 ? p[3] : 1; };
    const dr = d.getBoundingClientRect(), br = body.getBoundingClientRect();
    const grid = d.querySelector('.pm-grid');
    const cols = grid ? getComputedStyle(grid).gridTemplateColumns.split(' ').length : 0;
    const heights = actions.map((a) => Math.round(a.getBoundingClientRect().height));
    const widths = actions.map((a) => Math.round(a.getBoundingClientRect().width));
    const outside = actions.filter((a) => { const r = a.getBoundingClientRect(); return r.left < dr.left - 1 || r.right > dr.right + 1 || r.top < dr.top - 1; }).length;
    return {
      cols, perms: perms.length, permTextOk: perms.every((p) => p.textContent.trim().length >= 3 && !/^(send_|message_|history_|kv$|network|log|member_read|screenshot|broadcast|service)/.test(p.textContent.trim())),
      permBg: alpha(perms[0] ? getComputedStyle(perms[0]).backgroundColor : ''),
      notes: notes.length, noteBg: notes[0] ? alpha(getComputedStyle(notes[0]).backgroundColor) : 0,
      actions: actions.length, actionHeights: heights, actionWidths: widths, outside,
      rawChips: d.querySelectorAll('.card-meta .chip').length,
      overflow: body.scrollWidth - body.clientWidth,
    };
  })()`);
  check('manage.permissions_plain_list', manageLayout.perms >= 1 && manageLayout.permTextOk && manageLayout.permBg === 0 && manageLayout.rawChips >= 2, manageLayout);
  check('manage.notes_without_grey_boxes', manageLayout.notes >= 1 && manageLayout.noteBg === 0, manageLayout);
  check('manage.actions_aligned_and_equal', manageLayout.actions >= 2 && manageLayout.outside === 0 && Math.max(...manageLayout.actionHeights) - Math.min(...manageLayout.actionHeights) <= 1 && Math.max(...manageLayout.actionWidths) - Math.min(...manageLayout.actionWidths) <= 1, manageLayout);
  check('manage.mobile_single_column', manageLayout.cols === 1, manageLayout.cols);
  check('manage.mobile_no_overflow', manageLayout.overflow <= 1, manageLayout.overflow);
  if (outDir) await shot('plugin-manage-mobile-light');
  await viewport(1280, 960, false, false); await sleep(380);
  await ev("(() => { const b = document.querySelector('#sheet-body'); const d = document.querySelector('.plugin-manage'); b.scrollTop = d.getBoundingClientRect().top - b.getBoundingClientRect().top + b.scrollTop - 40; })()");
  await sleep(260);
  const manageDesk = await ev(`(() => { const g = document.querySelector('.plugin-manage .pm-grid'); const cols = getComputedStyle(g).gridTemplateColumns.split(' ').length; const body = document.querySelector('#sheet-body'); const perms = [...document.querySelectorAll('.plugin-manage .perm-item')]; const pf = document.querySelector('.plugin-manage .pm-pane-perms').getBoundingClientRect(); const ins = document.querySelector('.plugin-manage .pm-pane-install').getBoundingClientRect(); return { cols, overflow: body.scrollWidth - body.clientWidth, gap: Math.round(ins.left - pf.right), permsY: Math.max(...perms.map((p) => p.getBoundingClientRect().top)) - Math.min(...perms.map((p) => p.getBoundingClientRect().top)) }; })()`);
  check('manage.desktop_two_columns', manageDesk.cols === 2 && manageDesk.gap >= 8 && manageDesk.overflow <= 1, manageDesk);
  if (outDir) await shot('plugin-manage-desktop-light');
  await ev("document.querySelector('#sheet-close').click()"); await sleep(250);

  // ---------- 3) 批量管理：已安装页批量卸载 + 发现页批量安装 ----------
  const beforeIds = await statePlugins();
  const victims = ['echo', 'repeater'].filter((id) => beforeIds.includes(id));
  check('batch.fixture_has_targets', victims.length === 2, { victims, beforeIds });
  await go('tab=installed&theme=light', 390, 844, false, 1500);
  await waitFor("document.querySelectorAll('#content .plugin-card').length >= 5 && !!document.querySelector('.batch-entry')", 9000);
  await ev("document.querySelector('.batch-entry').click()");
  await sleep(420);
  const batchStart = await ev(`(() => {
    const page = document.querySelector('#content .library-page');
    const bar = document.querySelector('#batch-bar');
    const r = bar ? bar.getBoundingClientRect() : null;
    const dock = document.querySelector('.nav-dock')?.getBoundingClientRect();
    return { isBatch: !!page && page.classList.contains('is-batch'), bar: !!bar, barText: bar ? bar.innerText.replace(/\\s+/g, ' ').trim() : '', checkboxes: document.querySelectorAll('#content .batch-check').length, barAboveDock: !!(r && dock && r.bottom <= dock.top + 1), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('batch.installed_mode_bar_and_checks', batchStart.isBatch && batchStart.bar && batchStart.checkboxes >= 5 && batchStart.barAboveDock && batchStart.overflow <= 1, batchStart);
  // 选择两个
  await ev(`(() => { for (const id of ${JSON.stringify(victims)}) { const row = document.querySelector('#content .batch-row[data-id="' + id + '"]'); if (row) row.click(); } })()`);
  await sleep(220);
  const batchSelected = await ev(`(() => {
    const rows = ${JSON.stringify(victims)}.map((id) => document.querySelector('#content .batch-row[data-id="' + id + '"]'));
    const bar = document.querySelector('#batch-bar');
    const primary = bar ? bar.querySelector('.batch-primary') : null;
    return { selected: rows.filter((r) => r && r.classList.contains('is-selected') && r.getAttribute('aria-checked') === 'true').length, count: bar ? bar.querySelector('[data-batch-count]').textContent : '', primary: primary ? primary.textContent : '', disabled: primary ? primary.disabled : true };
  })()`);
  check('batch.select_updates_bar_and_aria', batchSelected.selected === 2 && batchSelected.count.includes('已选 2') && /卸载所选（2）/.test(batchSelected.primary) && !batchSelected.disabled, batchSelected);
  if (outDir) await shot('installed-batch-mobile-light');
  // 全选切换
  await ev("document.querySelector('#batch-bar [data-action=batch-select-all]').click()"); await sleep(180);
  const allOn = await ev(`({ count: document.querySelector('#batch-bar [data-batch-count]').textContent, all: document.querySelectorAll('#content .batch-row.is-selected').length, label: document.querySelector('#batch-bar [data-action=batch-select-all]').textContent })`);
  check('batch.select_all_toggles', allOn.count.includes('已选') && allOn.all >= 5 && allOn.label === '取消全选', allOn);
  await ev("document.querySelector('#batch-bar [data-action=batch-select-all]').click()"); await sleep(180);
  const cleared = await ev(`document.querySelector('#batch-bar [data-batch-count]').textContent`);
  check('batch.select_all_clears', cleared === '未选择', cleared);
  // 重选并取消一次确认
  await ev(`(() => { for (const id of ${JSON.stringify(victims)}) { const row = document.querySelector('#content .batch-row[data-id="' + id + '"]'); if (row) row.click(); } })()`);
  await sleep(160);
  await ev("document.querySelector('#batch-bar .batch-primary').click()");
  await sleep(280);
  const dlg = await ev(`(() => ({ open: !document.querySelector('#confirm-dialog').hidden, title: document.querySelector('#confirm-title').textContent, body: document.querySelector('#confirm-body').textContent, list: document.querySelectorAll('.batch-confirm-list li').length, confirm: document.querySelector('#confirm-ok').textContent }))()`);
  check('batch.uninstall_confirm_lists_items', dlg.open && dlg.title.includes('批量卸载') && dlg.list === 2 && dlg.confirm.includes('卸载 2 项'), dlg);
  await ev("document.querySelector('#confirm-cancel').click()"); await sleep(280);
  const stillThere = (await statePlugins()).filter((id) => victims.includes(id));
  check('batch.uninstall_cancel_keeps_plugins', stillThere.length === 2, stillThere);
  // 确认卸载
  await ev("document.querySelector('#batch-bar .batch-primary').click()"); await sleep(260);
  await ev("document.querySelector('#confirm-ok').click()");
  const removed = await waitFor(`(async () => { const t = ${JSON.stringify(token)}; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const ids = (d.plugins || []).map((p) => p.id); return ${JSON.stringify(victims)}.every((id) => !ids.includes(id)); })()`, 20000);
  await sleep(500);
  const afterRemove = await ev(`(() => ({ batchMode: !!document.querySelector('#content .library-page.is-batch'), bar: !!document.querySelector('#batch-bar'), toast: document.querySelector('#toast').textContent, overflow: document.documentElement.scrollWidth - innerWidth }))()`);
  check('batch.uninstall_applies_and_exits', removed && afterRemove.toast.includes('已卸载 2 项') && !afterRemove.batchMode && !afterRemove.bar && afterRemove.overflow <= 1, { removed, afterRemove });
  if (outDir) await shot('installed-after-batch-uninstall-light');
  // 发现页批量安装
  await go('tab=available&theme=light', 390, 844, false, 1500);
  await waitFor("document.querySelectorAll('#content .batch-row').length >= 5 && !!document.querySelector('.batch-entry')", 9000);
  await ev("document.querySelector('.batch-entry').click()"); await sleep(420);
  const availBatch = await ev(`(() => {
    const rows = ${JSON.stringify(victims)}.map((id) => document.querySelector('#content .batch-row[data-id="' + id + '"]'));
    return { batch: !!document.querySelector('#content .library-page.is-batch'), found: rows.filter(Boolean).length, selectable: rows.filter((r) => r && r.dataset.batchSelectable === '1').length, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('batch.available_lists_uninstalled', availBatch.batch && availBatch.found === 2 && availBatch.selectable === 2 && availBatch.overflow <= 1, availBatch);
  await ev(`(() => { for (const id of ${JSON.stringify(victims)}) { const row = document.querySelector('#content .batch-row[data-id="' + id + '"]'); if (row) row.click(); } })()`);
  await sleep(200);
  const availBar = await ev(`(() => { const bar = document.querySelector('#batch-bar'); const p = bar.querySelector('.batch-primary'); return { count: bar.querySelector('[data-batch-count]').textContent, label: p.textContent, disabled: p.disabled }; })()`);
  check('batch.available_bar_primary_install', availBar.count.includes('已选 2') && availBar.label.includes('安装所选（2）') && !availBar.disabled, availBar);
  if (outDir) await shot('available-batch-mobile-light');
  await ev("document.querySelector('#batch-bar .batch-primary').click()"); await sleep(280);
  const installDlg = await ev(`(() => ({ open: !document.querySelector('#confirm-dialog').hidden, title: document.querySelector('#confirm-title').textContent, list: document.querySelectorAll('.batch-confirm-list li').length, confirm: document.querySelector('#confirm-ok').textContent }))()`);
  check('batch.install_confirm_summary', installDlg.open && installDlg.title.includes('批量安装') && installDlg.list === 2 && installDlg.confirm.includes('安装 2 项'), installDlg);
  await ev("document.querySelector('#confirm-ok').click()");
  const installed = await waitFor(`(async () => { const t = ${JSON.stringify(token)}; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const ids = (d.plugins || []).map((p) => p.id); return ${JSON.stringify(victims)}.every((id) => ids.includes(id)); })()`, 30000);
  await sleep(700);
  const afterInstall = await ev(`(() => ({ batchMode: !!document.querySelector('#content .library-page.is-batch'), bar: !!document.querySelector('#batch-bar'), toast: document.querySelector('#toast').textContent }))()`);
  check('batch.install_applies_and_exits', installed && afterInstall.toast.includes('已安装 2 项') && !afterInstall.batchMode && !afterInstall.bar, { installed, afterInstall });
  // 取消退出
  await ev("document.querySelector('.batch-entry').click()"); await sleep(380);
  await ev("document.querySelector('#batch-bar [data-action=batch-exit]').click()"); await sleep(320);
  const exited = await ev(`({ batch: !!document.querySelector('#content .library-page.is-batch'), bar: !!document.querySelector('#batch-bar') })`);
  check('batch.exit_restores_normal', !exited.batch && !exited.bar, exited);
  // 无 JS 异常
  check('runtime.zero_js_errors', jsErrors === 0 && consoleErrors === 0, { jsErrors, consoleErrors });
  metrics.totals = { checks: Object.keys(results).length, passed: Object.values(results).filter((r) => r.ok).length };
} catch (err) {
  results.__fatal = { ok: false, detail: String(err && err.stack || err).slice(0, 1200) };
  console.error('FATAL', err);
}
const failed = Object.entries(results).filter(([, v]) => !v.ok);
const summary = { ok: failed.length === 0, results, metrics, failures: failed.map(([k]) => k), generated_at: new Date().toISOString() };
if (outJson) fs.writeFileSync(outJson, JSON.stringify(summary, null, 2) + '\n');
console.log(JSON.stringify({ ok: summary.ok, passed: Object.values(results).filter((r) => r.ok).length, total: Object.keys(results).length, failures: summary.failures, metrics }));
chrome.kill();
process.exit(failed.length ? 1 : 0);
