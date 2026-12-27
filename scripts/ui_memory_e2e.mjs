#!/usr/bin/env node
// 控制台「记忆搜索」真实 Chromium 验收：打开、筛选联动、上下文、键盘、分页、空态、深浅色与溢出。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outDir = process.argv[3] || '';
const outJson = process.argv[4] || '';
if (!url) { console.error('usage: ui_memory_e2e.mjs <console-url> [out-dir] [out-json]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9200 + (process.pid % 120);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-memory-ui-' + process.pid;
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
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
let jsErrors = 0;
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') jsErrors += 1;
  if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); }
};
async function ev(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error('js error: ' + JSON.stringify(r.exceptionDetails).slice(0, 500));
  return r.result.value;
}
async function waitFor(expr, timeout = 8000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try { if (await ev(expr)) return true; } catch {}
    await sleep(120);
  }
  return false;
}
async function viewport(width, height, mobile = true) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: mobile ? 2 : 1, mobile }, sid);
  await sleep(180);
}
async function shot(name) {
  if (!outDir) return;
  const res = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.writeFileSync(path.join(outDir, name), Buffer.from(res.data, 'base64'));
}
const results = {};
function check(name, cond, detail) {
  results[name] = { ok: !!cond, detail };
  console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 350) : ''));
}
const sep = url.includes('?') ? '&' : '?';
const setQuery = (q) => ev("(() => { const i = document.querySelector('#mem-q'); i.focus(); i.value = " + JSON.stringify(q) + "; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
const selectVal = (id, val) => ev("(() => { const el = document.querySelector('#" + id + "'); el.value = " + JSON.stringify(val) + "; el.dispatchEvent(new Event('change', { bubbles: true })); return true; })()");
try {
  await viewport(390, 844, true);
  await send('Page.navigate', { url: url + sep + 'tab=memory&theme=light' }, sid);
  const pageReady = await waitFor("!!document.querySelector('#mem-q') && !!document.querySelector('.mem-welcome') && !document.querySelector('#mem-group').disabled && document.querySelectorAll('#mem-group option').length >= 5 && parseFloat(getComputedStyle(document.querySelector('#mem-q')).fontSize) >= 16", 12000);
  check('mem.page_ready', pageReady);
  const initial = await ev("(() => { const inp = document.querySelector('#mem-q'); const card = document.querySelector('.mem-welcome'); const sel = document.querySelectorAll('.mem-select').length; const nav = document.querySelectorAll('.nav-item').length; const active = document.querySelector('.nav-item.active'); return { font: parseFloat(getComputedStyle(inp).fontSize), sel, nav, navTab: active && active.dataset.tab, welcome: document.body.innerText, overflow: document.documentElement.scrollWidth - window.innerWidth, groups: document.querySelectorAll('#mem-group option').length, indexChips: document.querySelectorAll('.mem-welcome-meta .chip').length }; })()");
  check('mem.page_layout', initial.font >= 16 && initial.sel >= 4 && initial.nav === 5 && initial.navTab === 'memory' && initial.overflow <= 1 && initial.indexChips >= 2, initial);
  await shot('memory-welcome-light.png');

  // 搜索与首屏结果
  await setQuery('猫猫');
  const gotResults = await waitFor("document.querySelectorAll('#mem-results .mem-card').length >= 20 && /显示 20 条/.test(document.querySelector('.mem-summary') ? document.querySelector('.mem-summary').textContent : '')", 9000);
  const resInfo = await ev("(() => { const cards = Array.from(document.querySelectorAll('#mem-results .mem-card')); const r0 = cards[0] ? cards[0].getBoundingClientRect() : null; return { count: cards.length, hits: document.querySelectorAll('#mem-results .mem-hit').length, summary: (document.querySelector('.mem-summary') || {}).textContent || '', sources: cards.slice(0, 6).map((c) => (c.querySelector('.mem-source') || {}).textContent || ''), firstSnippet: cards[0] ? cards[0].querySelector('.mem-snippet').textContent : '', cardH: r0 ? Math.round(r0.height) : 0, overflow: document.documentElement.scrollWidth - window.innerWidth, more: !!document.querySelector('[data-action=mem-more]') }; })()");
  check('mem.search_results', gotResults && resInfo.count === 20 && resInfo.hits >= 1 && /猫猫/.test(resInfo.firstSnippet) && resInfo.more && resInfo.overflow <= 1 && resInfo.cardH > 40 && resInfo.cardH <= 190, resInfo);
  check('mem.search_summary_elapsed', /ms/.test(resInfo.summary) && resInfo.sources.some((s) => s.includes('测试群甲') || s.includes('微信测试群')), resInfo.summary + ' | ' + resInfo.sources.join(' / '));
  await ev("window.scrollTo(0, 0)");
  await sleep(250);
  await shot('memory-results-light.png');

  // 会话 + 成员 + 类型筛选联动
  await selectVal('mem-group', '1001');
  const groupOk = await waitFor("!document.querySelector('#mem-user').disabled && document.querySelectorAll('#mem-user option').length >= 3 && document.querySelectorAll('#mem-results .mem-card').length >= 3 && Array.from(document.querySelectorAll('#mem-results .mem-source')).every((x) => x.textContent.includes('测试群甲'))", 10000);
  const groupInfo = await ev("({ users: Array.from(document.querySelectorAll('#mem-user option')).map((o) => o.textContent), cards: document.querySelectorAll('#mem-results .mem-card').length, active: (document.querySelector('.mem-filter-active') || {}).textContent || '', overflow: document.documentElement.scrollWidth - window.innerWidth })");
  check('mem.filter_group_users', groupOk && groupInfo.users.some((u) => u.includes('小红')) && groupInfo.overflow <= 1, groupInfo);
  await selectVal('mem-user', 'u2');
  const userOk = await waitFor("document.querySelectorAll('#mem-results .mem-card').length >= 1 && Array.from(document.querySelectorAll('#mem-results .mem-name')).every((x) => x.textContent === '小红')", 9000);
  const userInfo = await ev("({ cards: document.querySelectorAll('#mem-results .mem-card').length, active: (document.querySelector('.mem-filter-active') || {}).textContent || '', summary: (document.querySelector('.mem-summary') || {}).textContent || '' })");
  check('mem.filter_user', userOk && userInfo.cards >= 1 && userInfo.active.includes('小红'), userInfo);
  await selectVal('mem-kind', 'image');
  const kindOk = await waitFor("document.querySelectorAll('#mem-results .mem-card').length >= 1 && Array.from(document.querySelectorAll('#mem-results .mem-meta')).every((x) => x.textContent.includes('图片'))", 9000);
  const kindInfo = await ev("({ cards: document.querySelectorAll('#mem-results .mem-card').length, active: (document.querySelector('.mem-filter-active') || {}).textContent || '', metas: Array.from(document.querySelectorAll('#mem-results .mem-meta')).map((x) => x.textContent) })");
  check('mem.filter_kind_image', kindOk && kindInfo.cards >= 1 && kindInfo.active.includes('带图片'), kindInfo);
  // 清除筛选
  await ev("document.querySelector('.mem-filter-active [data-action=mem-clear-filters]').click()");
  const clearedOk = await waitFor("document.querySelector('#mem-group').value === '' && document.querySelector('#mem-user').disabled && document.querySelectorAll('#mem-results .mem-card').length >= 20", 9000);
  const clearedInfo = await ev("({ group: document.querySelector('#mem-group').value, userDisabled: document.querySelector('#mem-user').disabled, cards: document.querySelectorAll('#mem-results .mem-card').length })");
  check('mem.filter_clear', clearedOk, clearedInfo);

  // 展开上下文
  await ev("document.querySelector('#mem-results .mem-open').click()");
  const ctxOk = await waitFor("!!document.querySelector('.mem-ctx') && document.querySelectorAll('.mem-ctx-row').length >= 2 && document.querySelectorAll('.mem-ctx-row.hit').length === 1", 7000);
  const ctxInfo = await ev("(() => { const hit = document.querySelector('.mem-ctx-row.hit'); const cs = hit ? getComputedStyle(hit) : null; return { rows: document.querySelectorAll('.mem-ctx-row').length, hitText: hit ? hit.textContent : '', hitShadow: cs ? cs.boxShadow : '', expanded: (document.querySelector('#mem-results .mem-open') || {}).getAttribute('aria-expanded'), openCards: document.querySelectorAll('.mem-card.open').length, overflow: document.documentElement.scrollWidth - window.innerWidth }; })()");
  check('mem.context_expand', ctxOk && ctxInfo.hitText.includes('猫猫') && ctxInfo.expanded === 'true' && ctxInfo.openCards === 1 && ctxInfo.overflow <= 1, ctxInfo);
  await ev("(() => { const c = document.querySelector('.mem-card.open'); if (c) c.scrollIntoView({ block: 'center' }); })()");
  await sleep(300);
  await shot('memory-context-light.png');
  await ev("document.querySelector('.mem-ctx-close').click()");
  const ctxClosed = await waitFor("!document.querySelector('.mem-ctx')", 4000);
  check('mem.context_collapse', ctxClosed);

  // 键盘：ArrowDown 选中 + Enter 展开 + Esc 收起
  await ev("document.querySelector('#mem-q').focus()");
  await ev("(() => { const i = document.querySelector('#mem-q'); i.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true })); return true; })()");
  const arrowOk = await waitFor("!!document.querySelector('#mem-results .mem-card.active')", 3000);
  const arrowInfo = await ev("({ active: document.querySelectorAll('#mem-results .mem-card.active').length, aria: (document.querySelector('#mem-results .mem-card.active .mem-open') || {}).getAttribute('aria-current') })");
  check('mem.keyboard_arrow', arrowOk && arrowInfo.active === 1 && arrowInfo.aria === 'true', arrowInfo);
  await ev("(() => { const i = document.querySelector('#mem-q'); i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); return true; })()");
  const enterOk = await waitFor("!!document.querySelector('.mem-ctx') && document.querySelectorAll('.mem-card.open').length === 1", 5000);
  check('mem.keyboard_enter', enterOk);
  await ev("(() => { const el = document.activeElement || document.body; el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); return true; })()");
  const escOk = await waitFor("!document.querySelector('.mem-ctx')", 4000);
  check('mem.keyboard_escape', escOk);

  // 加载更多
  await ev("window.scrollTo(0, 0)");
  await ev("document.querySelector('[data-action=mem-more]').click()");
  const moreOk = await waitFor("document.querySelectorAll('#mem-results .mem-card').length > 20", 9000);
  const moreInfo = await ev("({ cards: document.querySelectorAll('#mem-results .mem-card').length, summary: (document.querySelector('.mem-summary') || {}).textContent || '', stillMore: !!document.querySelector('[data-action=mem-more]') })");
  check('mem.load_more', moreOk && moreInfo.cards > 20, moreInfo);

  // 空态与清空
  await setQuery('绝对不存在的词zzzz');
  const emptyOk = await waitFor("!!document.querySelector('.mem-empty') && document.querySelector('.mem-empty').textContent.includes('没有找到')", 7000);
  const emptyInfo = await ev("({ text: (document.querySelector('.mem-empty') || {}).textContent || '', overflow: document.documentElement.scrollWidth - window.innerWidth })");
  check('mem.empty_state', emptyOk && emptyInfo.overflow <= 1, emptyInfo);
  await ev("document.querySelector('.mem-empty [data-action=mem-clear]').click()");
  const clearedQuery = await waitFor("!!document.querySelector('.mem-welcome') && document.querySelector('#mem-q').value === ''", 5000);
  check('mem.clear_query', clearedQuery);

  // 自定义日期与深色/桌面
  await setQuery('猫猫');
  await waitFor("document.querySelectorAll('#mem-results .mem-card').length >= 20", 8000);
  await selectVal('mem-range', 'custom');
  const customOk = await waitFor("document.querySelector('.mem-custom-dates') && !document.querySelector('.mem-custom-dates').hidden && document.querySelector('#mem-since').offsetParent !== null", 6000);
  const customInfo = await ev("({ hidden: document.querySelector('.mem-custom-dates').hidden, sinceVisible: document.querySelector('#mem-since').offsetParent !== null, active: (document.querySelector('.mem-filter-active') || {}).textContent || '', font: parseFloat(getComputedStyle(document.querySelector('#mem-since')).fontSize), overflow: document.documentElement.scrollWidth - window.innerWidth })");
  check('mem.custom_dates', customOk && customInfo.font >= 16 && customInfo.overflow <= 1, customInfo);
  await selectVal('mem-range', 'all');
  await ev("document.documentElement.dataset.theme = 'dark'");
  await sleep(350);
  await shot('memory-results-dark.png');
  await ev("document.documentElement.dataset.theme = 'light'");
  await viewport(1280, 900, false);
  await ev("window.scrollTo(0, 0)");
  await sleep(350);
  const desk = await ev("(() => ({ overflow: document.documentElement.scrollWidth - window.innerWidth, cols: getComputedStyle(document.querySelector('.mem-filter-grid')).gridTemplateColumns.split(' ').length, cards: document.querySelectorAll('#mem-results .mem-card').length }))()");
  check('mem.desktop_density', desk.overflow <= 1 && desk.cols === 4 && desk.cards >= 20, desk);
  await shot('memory-desktop-light.png');
  await viewport(360, 780, true);
  await sleep(250);
  const narrow = await ev("({ overflow: document.documentElement.scrollWidth - window.innerWidth, cards: document.querySelectorAll('#mem-results .mem-card').length })");
  check('mem.narrow_360_no_overflow', narrow.overflow <= 1 && narrow.cards >= 20, narrow);
  check('mem.no_js_exceptions', jsErrors === 0, jsErrors);
} catch (e) {
  check('mem.script_completed', false, String(e && e.message || e));
}
const failed = Object.values(results).filter((r) => !r.ok).length;
if (outJson) fs.writeFileSync(outJson, JSON.stringify({ ok: failed === 0, count: Object.keys(results).length, failed, results }, null, 2));
try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
try { chrome.kill(); } catch {}
console.log(JSON.stringify({ ok: failed === 0, count: Object.keys(results).length, failed }));
process.exit(failed ? 1 : 0);
