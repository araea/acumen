#!/usr/bin/env node
// 3.19 账号身份区、设置账号页、范围编辑与会话选择器真实 Chromium 验收。
// 用法：node scripts/ui_accounts_scope_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_accounts_scope_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const u = new URL(url);
const rawToken = u.searchParams.get('t') || '';
const base = u.origin + '/?t=' + encodeURIComponent(rawToken);
const sep = base.includes('?') ? '&' : '?';
const port = 9820 + (process.pid % 120);
const profile = '/data/data/com.termux/files/usr/tmp/ac319-scope-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() { for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {} await sleep(100); } throw new Error('chromium did not start'); }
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
async function ev(expression) { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error('js eval failed: ' + JSON.stringify(r.exceptionDetails).slice(0, 360)); return r.result.value; }
async function waitFor(expression, timeout = 12000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expression)) return true; } catch {} await sleep(80); } return false; }
async function viewport(width, height, mobile = width < 760, dark = false) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: dark ? 'dark' : 'light' }] }, sid);
}
async function go(tab, theme = 'light', wait = 1400, w = 390, h = 844, mobile = w < 760) {
  await viewport(w, h, mobile, theme === 'dark');
  await send('Page.navigate', { url: base + sep + 'tab=' + tab + '&theme=' + theme }, sid);
  await sleep(wait);
  await waitFor("document.body.dataset.boot==='ready'", 10000);
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
const results = {};
function check(name, ok, detail = '') { results[name] = { ok: !!ok, detail: typeof detail === 'string' ? detail.slice(0, 300) : JSON.stringify(detail).slice(0, 300) }; if (!ok) console.error('FAIL', name, JSON.stringify(detail).slice(0, 260)); }
try {
  // 1) 首页账号区：等宽对齐、状态右对齐、真实头像加载
  await go('home', 'light', 1900);
  await waitFor("[...document.querySelectorAll('.account-avatar-img')].every(i=>i.complete)", 6000);
  const home = await ev(`(() => {
    const rows=[...document.querySelectorAll('.account-row')].map(r=>{const rr=r.getBoundingClientRect(), st=r.querySelector('.account-state')?.getBoundingClientRect(), av=r.querySelector('.account-avatar')?.getBoundingClientRect(), img=r.querySelector('.account-avatar-img'), copy=r.querySelector('.account-copy')?.getBoundingClientRect(), b=r.querySelector('.account-copy b'); return {w:+rr.width.toFixed(1),l:+rr.left.toFixed(1),r:+rr.right.toFixed(1),h:+rr.height.toFixed(1),stR:st?+st.right.toFixed(1):0,avL:av?+av.left.toFixed(1):0,copyL:copy?+copy.left.toFixed(1):0,textAlign:getComputedStyle(r).textAlign,img:img?{complete:img.complete,nw:img.naturalWidth,hidden:img.hidden}:null,title:b?b.textContent:''};});
    const ws=rows.map(x=>x.w), rs=rows.map(x=>x.r), sr=rows.map(x=>x.stR), al=rows.map(x=>x.avL), cl=rows.map(x=>x.copyL);
    return {rows, widthSpread:+(Math.max(...ws)-Math.min(...ws)).toFixed(1), rightSpread:+(Math.max(...rs)-Math.min(...rs)).toFixed(1), stateRightSpread:+(Math.max(...sr)-Math.min(...sr)).toFixed(1), avatarLeftSpread:+(Math.max(...al)-Math.min(...al)).toFixed(1), copyLeftSpread:+(Math.max(...cl)-Math.min(...cl)).toFixed(1), allLeftAligned: rows.every(x=>x.textAlign==='left'), overflow: document.documentElement.scrollWidth-innerWidth};
  })()`);
  check('home_accounts_aligned', home.rows.length >= 2 && home.widthSpread <= 0.6 && home.rightSpread <= 0.6 && home.stateRightSpread <= 0.6 && home.avatarLeftSpread <= 0.6 && home.copyLeftSpread <= 0.6 && home.allLeftAligned && home.overflow <= 1, home);
  check('home_accounts_real_avatars', home.rows.every(x=>!x.img || (x.img.complete && x.img.nw > 0 && !x.img.hidden)), home.rows.map(x=>({title:x.title,img:x.img})));
  check('home_accounts_tap_height', home.rows.every(x=>x.h >= 52), home.rows.map(x=>x.h));
  await shot('01-home-accounts');
  await viewport(390, 1720, true, true); await sleep(300); await shot('02-home-accounts-dark'); await viewport(390, 844, true, false);

  // 2) 设置 → 账号：实时账号身份卡、头像、bot 卡片
  await go('settings', 'light', 1500);
  await ev("document.querySelector('[data-stab=connections]').click()"); await sleep(900);
  await waitFor("document.querySelectorAll('#account-status .live-account').length >= 1", 5000);
  await waitFor("[...document.querySelectorAll('.account-avatar-img')].every(i=>i.complete)", 5000);
  const accounts = await ev(`(() => {
    const live=[...document.querySelectorAll('#account-status .live-account')].map(r=>{const rr=r.getBoundingClientRect(), av=r.querySelector('.account-avatar-img'), st=r.querySelector('.account-state')?.getBoundingClientRect(); return {w:+rr.width.toFixed(1),r:+rr.right.toFixed(1),stR:st?+st.right.toFixed(1):0,img:av?{complete:av.complete,nw:av.naturalWidth}:null};});
    const bots=[...document.querySelectorAll('.bot-row')].map(r=>{const rr=r.getBoundingClientRect(); return {w:+rr.width.toFixed(1),h:+rr.height.toFixed(1),overflow:r.scrollWidth-r.clientWidth};});
    const sw=live.map(x=>x.w), sr=live.map(x=>x.r), ss=live.map(x=>x.stR);
    return {live, bots, liveWidthSpread:+(Math.max(...sw)-Math.min(...sw)).toFixed(1), liveStateRightSpread:+(Math.max(...ss)-Math.min(...ss)).toFixed(1), overflow:document.documentElement.scrollWidth-innerWidth};
  })()`);
  check('settings_accounts_live_aligned', accounts.live.length >= 2 && accounts.liveWidthSpread <= 0.8 && accounts.liveStateRightSpread <= 0.8, accounts);
  check('settings_accounts_avatars', accounts.live.every(x=>!x.img || (x.img.complete && x.img.nw>0)), accounts.live.map(x=>x.img));
  check('settings_accounts_bot_cards', accounts.bots.length >= 2 && accounts.bots.every(x=>x.overflow <= 1 && x.h >= 200) && accounts.overflow <= 1, accounts.bots);
  await shot('03-settings-accounts');

  // 3) 设置 → 范围：结构化列表、筛选、选择器（适配器选择 + 手动添加 + 本地筛选）
  await go('settings', 'light', 1500);
  await ev("document.querySelector('[data-stab=scopes]').click()"); await sleep(1500);
  const scopes = await ev(`(() => ({ editors: document.querySelectorAll('.scope-editor').length, globalEditors: document.querySelectorAll('.scope-editor[data-kind]').length, rows: document.querySelectorAll('.scope-row').length, tags: document.querySelectorAll('.scope-tag').length, quick: document.querySelectorAll('.scope-quick-btn').length, textareas: document.querySelectorAll('#settings-body textarea').length, overflow: document.documentElement.scrollWidth-innerWidth, heading: document.querySelector('#settings-body').innerText.includes('功能生效范围') }))()`);
  check('scopes_structured_editor', scopes.editors >= 2 && scopes.rows >= 20 && scopes.tags >= 2 && scopes.quick === 3 && scopes.textareas === 0 && scopes.heading && scopes.overflow <= 1, scopes);
  // 快速筛选
  await ev("document.querySelector('[data-action=scope-quick][data-quick=restricted]').click()"); await sleep(150);
  const restricted = await ev("({visible:[...document.querySelectorAll('.scope-row')].filter(r=>!r.hidden).map(r=>r.dataset.scope), all:document.querySelectorAll('.scope-row').length})");
  check('scopes_quick_filter', restricted.visible.length > 0 && restricted.visible.length < restricted.all, restricted);
  await ev("document.querySelector('[data-action=scope-quick][data-quick=all]').click()"); await sleep(120);
  // 打开手动添加选择器
  await ev("document.querySelector('.scope-editor[data-kind=blacklist] [data-manual-focus=\"1\"]').click()"); await sleep(800);
  await waitFor("document.querySelector('#picker-modal').classList.contains('open') && !!document.querySelector('#picker-manual-id')", 5000);
  const picker1 = await ev(`(() => {
    const modal=document.querySelector('#picker-modal'), mr=modal.getBoundingClientRect();
    const plats=[...document.querySelectorAll('.picker-plat-btn')].map(b=>b.textContent.replace(/\\s+/g,' ').trim());
    const items=[...document.querySelectorAll('#picker-list .picker-item')];
    const touch=[...document.querySelectorAll('#picker-modal button, #picker-modal input:not([type=hidden]):not([type=checkbox])')].filter(e=>e.offsetParent).map(e=>e.getBoundingClientRect()).filter(r=>r.width>0&&r.height>0);
    return {open:true,title:document.querySelector('#picker-title').textContent,plats,manual:!!document.querySelector('#picker-manual'),focus:document.activeElement?.id,items:items.length,visibleItems:items.filter(i=>i.getBoundingClientRect().bottom<=mr.bottom).length,minTouchW:Math.min(...touch.map(r=>r.width)),minTouchH:Math.min(...touch.map(r=>r.height)),overflow:document.documentElement.scrollWidth-innerWidth};
  })()`);
  check('picker_manual_adapter_and_list', picker1.open && picker1.plats.length === 2 && /QQ/.test(picker1.plats.join(' ')) && /微信/.test(picker1.plats.join(' ')) && picker1.manual && picker1.focus === 'picker-manual-id' && picker1.items >= 1 && picker1.overflow <= 1, picker1);
  check('picker_touch_targets', picker1.minTouchW >= 40 && picker1.minTouchH >= 40, picker1);
  await shot('04-picker-manual');
  // switch adapter to WeChat and verify list/platform state
  await ev("document.querySelector('[data-action=\"picker-manual-plat\"][data-plat=\"wechat\"]').click()"); await sleep(700);
  const picker2 = await ev(`(() => ({active:[...document.querySelectorAll('.picker-plat-btn.on')].map(x=>x.dataset.plat), topActive:[...document.querySelectorAll('.picker-chrome [data-action=\"picker-plat\"].on')].map(x=>x.dataset.plat), listText:document.querySelector('#picker-list').innerText.slice(0,120)}))()`);
  check('picker_adapter_filters_list', picker2.active.includes('wechat') && picker2.topActive.includes('wechat'), picker2);
  // manual add + local search
  await ev(`(() => { const i=document.querySelector('#picker-manual-id'); i.value='wxid_manual_test'; i.dispatchEvent(new Event('input',{bubbles:true})); document.querySelector('[data-action=\"picker-manual-kind\"][data-kind=\"private\"]').click(); })()`); await sleep(250);
  await ev("document.querySelector('#picker-manual-id').value='wxid_manual_test'; document.querySelector('#picker-manual-id').dispatchEvent(new Event('input',{bubbles:true}));"); await sleep(100);
  await ev("document.querySelector('[data-action=\"picker-manual-add\"]').click()"); await sleep(300);
  const manual = await ev(`({chips:document.querySelector('#picker-selected-chips').textContent,count:document.querySelector('#picker-count').textContent,err:document.querySelector('#picker-manual-error').hidden})`);
  check('picker_manual_add', /wxid_manual_test/.test(manual.chips) && /1/.test(manual.count) && manual.err === true, manual);
  await ev(`(() => { const s=document.querySelector('#picker-search-input'); s.value='Family'; s.dispatchEvent(new Event('input',{bubbles:true})); })()`); await sleep(180);
  const filtered = await ev(`({items:[...document.querySelectorAll('#picker-list .picker-item')].map(i=>i.innerText.replace(/\\s+/g,' ').trim()),empty:!!document.querySelector('#picker-list .help-empty')})`);
  check('picker_local_search_filters', filtered.items.length <= 3 && filtered.items.every(x=>/Family|微信/.test(x)), filtered);
  await ev("document.querySelector('#picker-cancel').click()"); await sleep(400);
  check('picker_cancel_keeps_form_clean', await ev("!document.querySelector('#picker-modal').classList.contains('open') && document.querySelector('#settings-dirty').hidden === true"));
  // dark scopes screenshot + overflow
  await go('settings', 'dark', 1500);
  await ev("document.querySelector('[data-stab=scopes]').click()"); await sleep(1200);
  const dark = await ev(`({overflow:document.documentElement.scrollWidth-innerWidth, editors:document.querySelectorAll('.scope-editor').length, contrastReady:true})`);
  check('scopes_dark_responsive', dark.editors >= 2 && dark.overflow <= 1, dark);
  await shot('05-scopes-dark');

  // 4) 设置 → 账号桌面双栏与范围桌面双列不溢出
  await go('settings', 'light', 1500, 1280, 900, false);
  await ev("document.querySelector('[data-stab=connections]').click()"); await sleep(700);
  const deskAcc = await ev(`({cols: getComputedStyle(document.querySelector('.account-grid')).gridTemplateColumns.split(' ').length, overflow: document.documentElement.scrollWidth-innerWidth})`);
  check('accounts_desktop_grid', deskAcc.cols === 2 && deskAcc.overflow <= 1, deskAcc);
  await ev("document.querySelector('[data-stab=scopes]').click()"); await sleep(900);
  const deskScope = await ev(`({cols: getComputedStyle(document.querySelector('.scope-list')).gridTemplateColumns.split(' ').length, overflow: document.documentElement.scrollWidth-innerWidth})`);
  check('scopes_desktop_columns', deskScope.cols === 2 && deskScope.overflow <= 1, deskScope);

  // 5) 配置弹层：欢迎/潜水新配置结构可读、无默认脏标记、无溢出
  await go('config', 'light', 1500);
  for (const [id, minTpl, expectLabels] of [['welcome', 10, ['欢迎词（多种说法随机发送）','验证方式','按群单独设置']], ['lurker', 2, ['提醒方式','自动清理','每群口径覆盖']]]) {
    await waitFor(`!!document.querySelector('[data-action="open-plugin-config"][data-id="${id}"]')`, 8000);
    await ev(`document.querySelector('[data-action="open-plugin-config"][data-id="${id}"]').click()`); await sleep(900);
    const cfg = await ev(`(() => ({title:document.querySelector('#sheet-title').textContent,labels:[...document.querySelectorAll('#sheet-body .p-label-left label, #sheet-body .p-bool-row .label')].map(x=>x.textContent),tpls:document.querySelectorAll('#sheet-body [data-p-tpl]').length,dirty:document.querySelectorAll('#sheet-body .p-dirty').length,save:document.querySelector('#sheet-savebar')?.classList.contains('is-dirty'),errors:[...document.querySelectorAll('#sheet-body .field-error')].length,overflow:document.documentElement.scrollWidth-innerWidth}))()`);
    check('config_'+id+'_readable', cfg.title.length > 0 && cfg.tpls >= minTpl && expectLabels.every(l=>cfg.labels.some(x=>x.includes(l))) && cfg.dirty === 0 && cfg.save === false && cfg.errors === 0 && cfg.overflow <= 1, cfg);
    await shot('06-config-' + id);
    await ev("document.querySelector('#sheet-close').click()"); await sleep(400);
  }
  check('zero_js_errors', jsErrors === 0 && consoleErrors === 0, { jsErrors, consoleErrors });
  results.metrics = { home, accounts, scopes, picker1, picker2 };
} catch (e) {
  check('script.completed', false, e.message || String(e));
  console.error(e);
} finally {
  if (outJson) fs.writeFileSync(outJson, JSON.stringify(results, null, 2) + '\n');
  const passed = Object.values(results).filter((v) => v && typeof v === 'object' && typeof v.ok === 'boolean' && v.ok).length;
  const failed = Object.values(results).filter((v) => v && typeof v === 'object' && v.ok === false).length;
  console.log(JSON.stringify({ ok: failed === 0, passed, failed }));
  try { await send('Browser.close'); } catch {}
  try { ws.close(); } catch {}
  await sleep(100); try { chrome.kill(); } catch {}
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
  process.exit(failed ? 1 : 0);
}
