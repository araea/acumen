#!/usr/bin/env node
// 控制台共享表情库真实浏览器交互验收（CDP）：表情墙渲染、详情改名、搜索、上传、删除与深浅色截图。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outDir = process.argv[3] || '';
const outJson = process.argv[4] || '';
if (!url) { console.error('usage: ui_social_e2e.mjs <console-url> [out-dir] [out.json]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const uploadB64 = process.env.UI_UPLOAD_B64 || 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
const port = 9800 + (process.pid % 150);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-social-ui-' + process.pid;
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
async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
const results = {};
function check(name, cond, detail) {
  results[name] = { ok: !!cond, detail };
  console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 320) : ''));
}
async function waitFor(fnExpr, timeout = 7000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try { if (await evaluate(fnExpr)) return true; } catch {}
    await sleep(120);
  }
  return false;
}
async function viewport(width, height, mobile = true) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: mobile ? 2 : 1, mobile }, sid);
  await sleep(160);
}
async function theme(name) {
  await evaluate("document.documentElement.dataset.theme = '" + name + "'");
  await sleep(180);
}
async function shot(name) {
  if (!outDir) return;
  const res = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.writeFileSync(path.join(outDir, name), Buffer.from(res.data, 'base64'));
}
let failed = false;
function finish(code = 0) {
  if (outJson) fs.writeFileSync(outJson, JSON.stringify({ ok: Object.values(results).every((r) => r.ok), results }, null, 2));
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
  try { chrome.kill(); } catch {}
  process.exit(failed ? 1 : code);
}
try {
  const sep = url.includes('?') ? '&' : '?';
  await viewport(390, 844, true);
  await send('Page.navigate', { url: url + sep + 'tab=ambient&theme=light' }, sid);
  const pageReady = await waitFor("!!document.querySelector('[data-action=\"ambient-tab\"][data-atab=\"records\"]')", 9000);
  check('social_ui_page_ready', pageReady);
  await evaluate("document.querySelector('[data-action=\"ambient-tab\"][data-atab=\"records\"]').click()");
  const cardReady = await waitFor("!!document.querySelector('.sticker-card')", 7000);
  check('social_ui_gallery_rendered', cardReady);
  const tilesReady = await waitFor("document.querySelectorAll('.sticker-grid .sticker-tile').length >= 6 && Array.from(document.querySelectorAll('.sticker-grid img')).slice(0, 4).every((i) => i.complete && i.naturalWidth > 0)", 9000);
  const lightInfo = await evaluate("(() => { const card = document.querySelector('.sticker-card'); const btn = document.querySelector('[data-action=\"sticker-upload\"]'); const tiles = document.querySelectorAll('.sticker-grid .sticker-tile'); const imgs = Array.from(document.querySelectorAll('.sticker-grid img')); const overflow = document.documentElement.scrollWidth - window.innerWidth; const r = card ? card.getBoundingClientRect() : null; const t0 = document.querySelector('.sticker-open'); const tr = t0 ? t0.getBoundingClientRect() : null; return { tiles: tiles.length, loaded: imgs.filter((i) => i.complete && i.naturalWidth > 0).length, btnH: btn ? btn.getBoundingClientRect().height : 0, tileH: tr ? tr.height : 0, tileW: tr ? tr.width : 0, overflow, gridCols: getComputedStyle(document.querySelector('.sticker-grid')).gridTemplateColumns.split(' ').length, cardW: r ? Math.round(r.width) : 0, search: !!document.querySelector('#sticker-search') }; })()");
  check('social_ui_gallery_tiles_loaded', tilesReady && lightInfo.tiles >= 6 && lightInfo.loaded >= 4, lightInfo);
  check('social_ui_no_overflow_and_touch', lightInfo.overflow <= 1 && lightInfo.btnH >= 44 && lightInfo.tileH >= 44, lightInfo);
  check('social_ui_search_present', lightInfo.search, lightInfo);
  const autoBtn = await evaluate("(() => { const b = document.querySelector('[data-action=\"sticker-autotag\"]'); if (!b) return null; const r = b.getBoundingClientRect(); return { h: r.height, w: r.width, text: b.textContent.trim(), disabled: b.disabled }; })()");
  check('social_ui_autotag_button', !!autoBtn && autoBtn.h >= 44 && autoBtn.text === '自动补标签' && !autoBtn.disabled, autoBtn);
  await evaluate("document.querySelector('.sticker-card').scrollIntoView({ block: 'start' }); window.scrollBy(0, -70);");
  await sleep(400);
  await shot('social-gallery-light.png');

  // 搜索过滤
  const searchOk = await evaluate("(async () => { const input = document.querySelector('#sticker-search'); if (!input) return false; input.value = '猫'; input.dispatchEvent(new Event('input', { bubbles: true })); await new Promise(r => setTimeout(r, 420)); return document.querySelectorAll('.sticker-grid .sticker-tile').length >= 1 && !!document.querySelector('#sticker-search'); })()");
  await sleep(350);
  const filtered = await evaluate("({ tiles: document.querySelectorAll('.sticker-grid .sticker-tile').length, text: document.querySelector('#sticker-search') ? document.querySelector('#sticker-search').value : '', labels: Array.from(document.querySelectorAll('.sticker-grid .sticker-label')).map(x => x.textContent) })");
  check('social_ui_search_filters', searchOk && filtered.tiles >= 1 && filtered.tiles < lightInfo.tiles && filtered.labels.every((x) => x.includes('猫')), filtered);
  await evaluate("(() => { const input = document.querySelector('#sticker-search'); input.value = ''; input.dispatchEvent(new Event('input', { bubbles: true })); })()");
  await waitFor("document.querySelectorAll('.sticker-grid .sticker-tile').length === " + lightInfo.tiles, 4000);

  // 打开详情并改名
  await evaluate("document.querySelector('.sticker-grid .sticker-open').click()");
  const detailOpen = await waitFor("!!document.querySelector('#sticker-label-edit') && !!document.querySelector('.sticker-detail')", 5000);
  const detailInfo = await evaluate("(async () => { const img = document.querySelector('.sticker-stage img'); if (img && !img.complete) await new Promise((r) => setTimeout(r, 500)); return { title: document.querySelector('#sheet-title').textContent, sub: document.querySelector('#sheet-sub').textContent, value: document.querySelector('#sticker-label-edit') ? document.querySelector('#sticker-label-edit').value : '', imgOk: !!(img && img.complete && img.naturalWidth > 0), actions: document.querySelectorAll('.sticker-detail-actions .tonal-btn').length, sheetOverflow: document.querySelector('#sheet').scrollWidth - document.querySelector('#sheet').clientWidth }; })()");
  check('social_ui_detail_sheet', detailOpen && detailInfo.title === '表情详情' && detailInfo.imgOk && detailInfo.actions === 2 && detailInfo.sheetOverflow <= 1, detailInfo);
  await sleep(350);
  await shot('social-detail-light.png');
  const oldLabel = detailInfo.value;
  const newLabel = '界面改名猫';
  const renamed = await evaluate("(async () => { const input = document.querySelector('#sticker-label-edit'); input.value = " + JSON.stringify(newLabel) + "; document.querySelector('[data-action=\"sticker-save-label\"]').click(); return true; })()");
  const closed = await waitFor("!document.querySelector('#sheet').classList.contains('open')", 5000);
  const labelShown = await waitFor("Array.from(document.querySelectorAll('.sticker-grid .sticker-label')).some((x) => x.textContent === " + JSON.stringify(newLabel) + ")", 7000);
  check('social_ui_rename', renamed && closed && labelShown, { oldLabel, newLabel });

  // 深色截图（表情墙）
  await theme('dark');
  await evaluate("(() => { const card = document.querySelector('.sticker-card'); if (card) card.scrollIntoView({ block: 'start' }); window.scrollBy(0, -70); })()");
  await sleep(300);
  await shot('social-gallery-dark.png');
  await theme('light');

  // 上传
  const beforeCount = await evaluate("document.querySelectorAll('.sticker-grid .sticker-tile').length");
  await viewport(390, 844, true);
  const uploaded = await evaluate("(async () => { const input = document.querySelector('.sticker-file'); if (!input) return false; const raw = atob('" + uploadB64 + "'); const bytes = Uint8Array.from(raw, (c) => c.charCodeAt(0)); const file = new File([bytes], '界面新表情.png', { type: 'image/png' }); const dt = new DataTransfer(); dt.items.add(file); input.files = dt.files; input.dispatchEvent(new Event('change', { bubbles: true })); return true; })()");
  const grew = await waitFor("document.querySelectorAll('.sticker-grid .sticker-tile').length >= " + (beforeCount + 1), 9000);
  const afterUpload = await evaluate("({ tiles: document.querySelectorAll('.sticker-grid .sticker-tile').length, has: Array.from(document.querySelectorAll('.sticker-grid .sticker-label')).some((x) => x.textContent === '界面新表情'), toast: document.querySelector('#toast').textContent })");
  check('social_ui_upload', uploaded && grew && afterUpload.tiles >= beforeCount + 1 && afterUpload.has, afterUpload);

  // 打开刚上传的表情并删除（应用内确认框）
  const openedNew = await evaluate("(() => { const tile = Array.from(document.querySelectorAll('.sticker-grid .sticker-tile')).find((t) => t.querySelector('.sticker-label') && t.querySelector('.sticker-label').textContent === '界面新表情'); if (!tile) return false; tile.querySelector('.sticker-open').click(); return true; })()");
  const newDetail = await waitFor("document.querySelector('#sticker-label-edit') && document.querySelector('#sticker-label-edit').value === '界面新表情'", 5000);
  await evaluate("document.querySelector('[data-action=\"sticker-delete\"]').click()");
  const confirmShown = await waitFor("!document.querySelector('#confirm-dialog').hidden && /删除这张表情/.test(document.querySelector('#confirm-title').textContent || '')", 4000);
  const confirmInfo = await evaluate("({ title: document.querySelector('#confirm-title').textContent, body: document.querySelector('#confirm-body').textContent, focus: document.activeElement ? document.activeElement.id : '' })");
  check('social_ui_delete_confirm', openedNew && newDetail && confirmShown && /界面新表情/.test(confirmInfo.body), confirmInfo);
  await evaluate("document.querySelector('#confirm-ok').click()");
  const deleted = await waitFor("!Array.from(document.querySelectorAll('.sticker-grid .sticker-label')).some((x) => x.textContent === '界面新表情')", 8000);
  check('social_ui_delete', deleted, await evaluate("document.querySelectorAll('.sticker-grid .sticker-tile').length"));

  // 桌面宽屏截图（表情墙）
  await viewport(1100, 900, false);
  await evaluate("(() => { const card = document.querySelector('.sticker-card'); if (card) card.scrollIntoView({ block: 'center' }); })()");
  await sleep(450);
  await shot('social-gallery-desktop.png');
  const desktopInfo = await evaluate("(() => { const grid = document.querySelector('.sticker-grid'); const r = grid.getBoundingClientRect(); return { cols: getComputedStyle(grid).gridTemplateColumns.split(' ').length, width: Math.round(r.width), overflow: document.documentElement.scrollWidth - window.innerWidth }; })()");
  check('social_ui_desktop_density', desktopInfo.cols >= 6 && desktopInfo.overflow <= 1, desktopInfo);
  // 自动补标签按钮：真实点击触发面板动作并给出结果提示
  await evaluate("(() => { const b = document.querySelector('[data-action=\"sticker-autotag\"]'); if (b) b.click(); })()");
  const autoToast = await waitFor("/最新|补全|生成|额度/.test((document.querySelector('#toast') || {}).textContent || '') && (document.querySelector('#toast') || {}).classList.contains('show')", 9000);
  const autoAfter = await evaluate("(() => { const b = document.querySelector('[data-action=\"sticker-autotag\"]'); const t = document.querySelector('#toast'); return { toast: t ? t.textContent : '', btn: !!b, disabled: b ? b.disabled : null }; })()");
  check('social_ui_autotag_feedback', autoToast && !!autoAfter.btn && autoAfter.disabled === false, autoAfter);
} catch (e) {
  failed = true;
  console.error('ERROR', e && e.stack || e);
  results['exception'] = { ok: false, detail: String(e && e.message || e) };
}
finish(failed ? 1 : 0);
