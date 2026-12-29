#!/usr/bin/env node
// 浮层几何与交互回归（真实 Chromium / CDP，离屏运行）：
//  · 确认框（含「忽略全部」业务流）：入场中与结束后均水平居中、垂直居中、完整落在视口内、无残留 transform；
//    焦点初始落在取消、Tab 循环、Esc/取消/遮罩关闭并归还焦点。
//  · 选择器、命令面板、Toast、批量操作栏、回到最新按钮：居中几何与视口边界。
//  · `--confirm-dismiss-all` 会真正点击「全部忽略」，验证端到端忽略流程（仅隔离夹具使用）。
// 用法：node scripts/ui_overlay_e2e.mjs --url-file <file> | --url <url> --out <json> [--shots <dir>] [--confirm-dismiss-all]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const argv = process.argv.slice(2);
let urlArg = '', urlFile = '', outFile = '', shotsDir = '', confirmDismissAll = false;
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (a === '--url') urlArg = argv[++i] || '';
  else if (a === '--url-file') urlFile = argv[++i] || '';
  else if (a === '--out') outFile = argv[++i] || '';
  else if (a === '--shots') shotsDir = argv[++i] || '';
  else if (a === '--confirm-dismiss-all') confirmDismissAll = true;
  else if (a === '--help' || a === '-h') {
    console.log('usage: ui_overlay_e2e.mjs --url <url> | --url-file <file> [--out <json>] [--shots <dir>] [--confirm-dismiss-all]');
    process.exit(0);
  }
}
let url = urlArg;
if (!url && urlFile) { try { url = fs.readFileSync(urlFile, 'utf8').trim(); } catch {} }
if (!url && !process.stdin.isTTY) { try { url = fs.readFileSync(0, 'utf8').trim(); } catch {} }
if (!url || !/^https?:\/\//i.test(url)) { console.error('missing or invalid console url'); process.exit(2); }
if (shotsDir) fs.mkdirSync(shotsDir, { recursive: true });

const baseUrl = new URL(url);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const profile = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), 'overlay-e2e-'));
const port = 9400 + (process.pid % 300);
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--disable-background-networking',
  '--disable-sync', '--no-first-run', '--mute-audio', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });

let ws;
function cleanup(rc) {
  try { ws && ws.close(); } catch {}
  try { chrome.kill('SIGKILL'); } catch {}
  setTimeout(() => { try { fs.rmSync(profile, { recursive: true, force: true }); } catch {} process.exit(rc); }, 60);
}

let version = null;
for (let i = 0; i < 240; i++) {
  try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {}
  await sleep(50);
}
if (!version || !version.webSocketDebuggerUrl) { console.error('chromium failed to start'); cleanup(2); }

let seq = 0; const pending = new Map(); let jsErrors = 0;
await new Promise((res, rej) => {
  ws = new WebSocket(version.webSocketDebuggerUrl);
  ws.onopen = res; ws.onerror = rej;
  ws.onmessage = (e) => {
    const m = JSON.parse(e.data);
    if (m.method === 'Runtime.exceptionThrown') jsErrors++;
    if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') jsErrors++;
    if (m.id && pending.has(m.id)) {
      const p = pending.get(m.id); pending.delete(m.id);
      m.error ? p.rej(new Error(JSON.stringify(m.error).slice(0, 160))) : p.res(m.result);
    }
  };
});
const send = (method, params = {}, sessionId) => {
  const id = ++seq;
  return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); });
};
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
const { sessionId: sid } = await send('Target.attachToTarget', { targetId, flatten: true });
await send('Page.enable', {}, sid);
await send('Runtime.enable', {}, sid);
await send('Security.setIgnoreCertificateErrors', { ignore: true }, sid).catch(() => {});

async function ev(expression) {
  try {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true, timeout: 20000 }, sid);
    if (r.exceptionDetails) return undefined;
    return r.result && r.result.value;
  } catch { return undefined; }
}
async function waitFor(expr, timeout = 8000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (await ev(expr)) return true;
    await sleep(40);
  }
  return false;
}
async function viewport(w, h, mobile, theme) {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 2, mobile: !!mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', mobile ? { enabled: true, maxTouchPoints: 5 } : { enabled: false }, sid).catch(() => {});
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme === 'dark' ? 'dark' : 'light' }] }, sid).catch(() => {});
}
function urlFor(tab, theme) {
  const u = new URL(baseUrl.toString());
  if (tab) u.searchParams.set('tab', tab); else u.searchParams.delete('tab');
  if (theme) u.searchParams.set('theme', theme); else u.searchParams.delete('theme');
  return u.toString();
}
async function goto(tab, { theme = 'light', w = 390, h = 844, mobile = true, waitExpr = '', settle = 320 } = {}) {
  await viewport(w, h, mobile, theme);
  await ev("document.body && document.body.dataset.boot ? (document.body.dataset.boot = 'stale') : null");
  await send('Page.navigate', { url: urlFor(tab, theme) }, sid);
  const ready = await waitFor("document.body && document.body.dataset.boot === 'ready'", 12000);
  if (waitExpr) await waitFor(waitExpr, 8000);
  await sleep(settle);
  return ready;
}
async function shot(name) {
  if (!shotsDir) return;
  try {
    const r = await send('Page.captureScreenshot', { format: 'png' }, sid);
    fs.writeFileSync(path.join(shotsDir, name), Buffer.from(r.data, 'base64'));
  } catch {}
}
async function realClick(finderExpr) {
  const pt = await ev(`(() => {
    const el = (${finderExpr});
    if (!el) return null;
    try { el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' }); } catch (e) { try { el.scrollIntoView(); } catch (e2) {} }
    const r = el.getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height };
  })()`);
  if (!pt || !pt.w || !pt.h) return false;
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: pt.x, y: pt.y }, sid);
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: pt.x, y: pt.y, button: 'left', clickCount: 1 }, sid);
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: pt.x, y: pt.y, button: 'left', clickCount: 1 }, sid);
  return true;
}

async function pressKey(key) {
  const map = { Escape: { code: 'Escape', keyCode: 27 }, Tab: { code: 'Tab', keyCode: 9 } };
  const m = map[key] || { code: key, keyCode: 0 };
  await send('Input.dispatchKeyEvent', { type: 'keyDown', key, code: m.code, windowsVirtualKeyCode: m.keyCode, nativeVirtualKeyCode: m.keyCode }, sid);
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key, code: m.code, windowsVirtualKeyCode: m.keyCode, nativeVirtualKeyCode: m.keyCode }, sid);
}
async function clickAt(x, y) {
  await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y }, sid);
  await send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 }, sid);
  await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 }, sid);
}
const EL = (sel) => `document.querySelector(${JSON.stringify(sel)})`;
const isIdentity = (tf) => {
  if (!tf || tf === 'none') return true;
  const m = String(tf).match(/^matrix\(([^)]+)\)$/);
  if (!m) return false;
  const p = m[1].split(',').map(Number);
  return Math.abs(p[0] - 1) < 1e-3 && Math.abs(p[1]) < 1e-3 && Math.abs(p[2]) < 1e-3 && Math.abs(p[3] - 1) < 1e-3 && Math.abs(p[4]) < 0.05 && Math.abs(p[5]) < 0.05;
};

const GEO = `(sel) => {
  const el = document.querySelector(sel);
  if (!el) return null;
  const r = el.getBoundingClientRect(); const cs = getComputedStyle(el);
  const rail = document.querySelector('.rail');
  const railW = rail && getComputedStyle(rail).display !== 'none' ? Math.round(rail.getBoundingClientRect().width) : 0;
  return { l: +r.left.toFixed(2), t: +r.top.toFixed(2), r: +r.right.toFixed(2), b: +r.bottom.toFixed(2),
    w: +r.width.toFixed(2), h: +r.height.toFixed(2), cx: +(r.left + r.width / 2).toFixed(2), cy: +(r.top + r.height / 2).toFixed(2),
    vw: innerWidth, vh: innerHeight, tf: cs.transform, anim: cs.animationName, railW,
    ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth };
}`;
const geoOf = async (sel) => ev(`(${GEO})(${JSON.stringify(sel)})`);

const results = {};
const check = (name, ok, detail) => { results[name] = { ok: !!ok, detail: detail === undefined ? undefined : detail }; return results[name]; };
const near = (a, b, tol = 0.6) => Math.abs(a - b) <= tol;
const inside = (g, margin = 12) => !!g && g.l >= margin - 0.6 && g.r <= g.vw - margin + 0.6 && g.t >= -0.6 && g.b <= g.vh + 0.6;
const centeredX = (g, expectCx, tol = 0.6) => !!g && near(g.cx, expectCx == null ? g.vw / 2 : expectCx, tol);
const centeredY = (g, tol = 0.6) => !!g && near(g.cy, g.vh / 2, tol);

const IGNORE_ALL_BTN = `[...document.querySelectorAll('button')].find((b) => (b.textContent || '').includes('忽略全部'))`;
const DIALOG_OK = `.dialog .dialog-actions button:last-child`;
const DIALOG_CANCEL = `.dialog .dialog-actions button:first-child`;

async function dialogCase(tag, cfg) {
  const { w, h, mobile, theme } = cfg;
  const ready = await goto('recovery', { ...cfg, waitExpr: `!!(${IGNORE_ALL_BTN})`, settle: 420 });
  const pre = await ev(`(() => ({ ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth }))()`);
  check(`dialog.${tag}.trigger_ready`, ready && !!(await ev(`!!(${IGNORE_ALL_BTN})`)) && pre.ov <= 1, pre);
  const clicked = await realClick(IGNORE_ALL_BTN);
  const opened = clicked && await waitFor("!!document.querySelector('.dialog')", 2500);
  await sleep(24);
  const mid = await geoOf('.dialog');
  const focusFirst = await ev(`(() => { const a = document.activeElement; const c = document.querySelector(${JSON.stringify(DIALOG_CANCEL)}); return { isCancel: !!c && a === c, text: (a && a.textContent || '').trim().slice(0, 12) }; })()`);
  await sleep(420);
  const fin = await geoOf('.dialog');
  const meta = await ev(`(() => {
    const d = document.querySelector('.dialog'); if (!d) return null;
    const btns = [...d.querySelectorAll('.dialog-actions button')].map((b) => (b.textContent || '').trim());
    const sc = document.querySelector('.scrim.modal-scrim');
    const sr = sc ? sc.getBoundingClientRect() : null;
    return { role: d.getAttribute('role'), modal: d.getAttribute('aria-modal'), title: (d.querySelector('.dialog-title') || {}).textContent || '',
      body: (d.querySelector('.dialog-body') || {}).textContent || '', btns,
      scrim: !!sr && sr.left <= 0.5 && sr.top <= 0.5 && sr.width >= innerWidth - 1 && sr.height >= innerHeight - 1 };
  })()`);
  check(`dialog.${tag}.opened`, opened && !!fin, { clicked, opened });
  check(`dialog.${tag}.semantics`, !!meta && meta.role === 'alertdialog' && meta.modal === 'true' && /忽略全部/.test(meta.title) && /不会重发/.test(meta.body) && meta.btns.length === 2 && /取消/.test(meta.btns[0]) && /全部忽略/.test(meta.btns[1]) && meta.scrim, meta);
  check(`dialog.${tag}.inside_viewport`, inside(fin, 15.5) && inside(mid, 15.5), { mid, fin });
  check(`dialog.${tag}.centered_x_mid_and_settled`, centeredX(mid) && centeredX(fin), { midCx: mid && mid.cx, finCx: fin && fin.cx, vw: w });
  check(`dialog.${tag}.centered_y`, centeredY(fin), { finCy: fin && fin.cy, vh: h });
  check(`dialog.${tag}.animation_active_mid_and_rest_transform_none`, !!mid && mid.anim === 'popIn' && !isIdentity(mid.tf) && !!fin && fin.tf === 'none', { midTf: mid && mid.tf, finTf: fin && fin.tf });
  check(`dialog.${tag}.focus_initial_on_cancel`, !!focusFirst && focusFirst.isCancel, focusFirst);
  check(`dialog.${tag}.no_overflow`, !!fin && fin.ov <= 1, fin && fin.ov);
  await shot(`dialog-${tag}.png`);

  // 焦点陷阱：最后一个控件 Tab 回到第一个；第一个控件 Shift+Tab 回到最后一个。
  const trap = await ev(`(async () => {
    const ok = document.querySelector(${JSON.stringify(DIALOG_OK)}); const cancel = document.querySelector(${JSON.stringify(DIALOG_CANCEL)});
    if (!ok || !cancel) return { ok: false, why: 'missing-buttons' };
    ok.focus();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 30));
    const afterTab = document.activeElement === cancel;
    cancel.focus();
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 30));
    const afterShiftTab = document.activeElement === ok;
    return { ok: afterTab && afterShiftTab, afterTab, afterShiftTab };
  })()`);
  check(`dialog.${tag}.focus_trap`, !!trap && trap.ok, trap);

  // Esc 关闭并归还焦点到触发按钮。
  await pressKey('Escape');
  await sleep(200);
  const afterEsc = await ev(`(() => ({ gone: !document.querySelector('.dialog'), active: (document.activeElement && document.activeElement.textContent || '').trim().slice(0, 16) }))()`);
  check(`dialog.${tag}.escape_closes_and_restores_focus`, !!afterEsc && afterEsc.gone && /忽略全部/.test(afterEsc.active), afterEsc);

  // 再开：点遮罩关闭；再开：点取消关闭且不改变页面状态。
  const reopen1 = await realClick(IGNORE_ALL_BTN) && await waitFor("!!document.querySelector('.dialog')", 2000);
  await sleep(80);
  await clickAt(6, Math.round(h / 2));
  await sleep(180);
  const scrimClosed = await ev(`!document.querySelector('.dialog')`);
  const reopen2 = await realClick(IGNORE_ALL_BTN) && await waitFor("!!document.querySelector('.dialog')", 2000);
  await sleep(80);
  await realClick(EL(DIALOG_CANCEL));
  await sleep(180);
  const cancelClosed = await ev(`!document.querySelector('.dialog') && !!(${IGNORE_ALL_BTN})`);
  check(`dialog.${tag}.scrim_and_cancel_close_without_mutation`, reopen1 && scrimClosed && reopen2 && cancelClosed, { reopen1, scrimClosed, reopen2, cancelClosed });
}

async function pickerCase(tag, cfg) {
  const { w, h, mobile, theme } = cfg;
  const ready = await goto('settings', { ...cfg, waitExpr: "document.querySelectorAll('.seg-item').length >= 3", settle: 420 });
  const tabClicked = await ev(`(() => { const t = [...document.querySelectorAll('.seg-item')].find((x) => /范围/.test(x.textContent || '')); if (!t) return false; t.click(); return true; })()`);
  let btnFound = tabClicked && await waitFor("[...document.querySelectorAll('main button')].some((x) => /选择会话/.test(x.textContent || ''))", 1500);
  if (tabClicked && !btnFound) {
    // 黑白名单默认关闭时，展开任一功能范围行即可看到「选择会话」入口。
    await ev(`(() => { const h = document.querySelector('.scope-head'); if (h) h.click(); })()`);
    btnFound = await waitFor("[...document.querySelectorAll('main button')].some((x) => /选择会话/.test(x.textContent || ''))", 3000);
  }
  const clicked = btnFound && await realClick(`[...document.querySelectorAll('main button')].find((x) => /选择会话/.test(x.textContent || ''))`);
  const opened = clicked && await waitFor("!!document.querySelector('.picker')", 3000);
  await sleep(420);
  const fin = await geoOf('.picker');
  const meta = await ev(`(() => { const p = document.querySelector('.picker'); return p ? { role: p.getAttribute('role'), modal: p.getAttribute('aria-modal') } : null; })()`);
  check(`picker.${tag}.opens`, ready && opened && !!fin && !!meta && meta.role === 'dialog', { ready, tabClicked, btnFound, clicked, opened });
  check(`picker.${tag}.inside_viewport`, inside(fin, 11.5), fin);
  check(`picker.${tag}.centered`, centeredX(fin) && centeredY(fin), fin);
  check(`picker.${tag}.rest_transform_none`, !!fin && fin.tf === 'none' && fin.anim === 'popIn', fin && { tf: fin.tf, anim: fin.anim });
  check(`picker.${tag}.no_overflow`, !!fin && fin.ov <= 1, fin && fin.ov);
  await shot(`picker-${tag}.png`);
  await pressKey('Escape');
  await sleep(220);
  check(`picker.${tag}.escape_closes`, await ev(`!document.querySelector('.picker')`));
}

async function paletteCase(tag, cfg) {
  const { w, h, mobile, theme } = cfg;
  const ready = await goto('home', { ...cfg, waitExpr: mobile ? "!!document.querySelector('.ab-search-m')" : "!!document.querySelector('.ab-search')", settle: 420 });
  const trigger = mobile ? `.ab-search-m` : `.ab-search`;
  const clicked = await realClick(`document.querySelector(${JSON.stringify(trigger)})`);
  const opened = clicked && await waitFor("!!document.querySelector('.palette')", 3000);
  await sleep(420);
  const fin = await geoOf('.palette');
  check(`palette.${tag}.opens`, ready && opened && !!fin, { ready, clicked, opened });
  check(`palette.${tag}.inside_viewport`, inside(fin, 0), fin);
  check(`palette.${tag}.centered_x`, centeredX(fin), fin);
  if (mobile) check(`palette.${tag}.sheet_full_width`, !!fin && near(fin.l, 0, 1) && near(fin.r, w, 1) && near(fin.b, h, 1) && fin.anim === 'sheetIn', fin);
  else check(`palette.${tag}.top_11vh`, !!fin && near(fin.t, h * 0.11, 1.5) && fin.tf === 'none' && fin.anim === 'popIn', fin);
  await shot(`palette-${tag}.png`);
  await pressKey('Escape');
  await sleep(220);
  check(`palette.${tag}.escape_closes`, await ev(`!document.querySelector('.palette')`));
}

async function toastCase(tag, cfg) {
  const { w, h, mobile, theme } = cfg;
  const ready = await goto('recovery', { ...cfg, waitExpr: "!!document.querySelector('.recovery-page')", settle: 420 });
  const clicked = await realClick(`[...document.querySelectorAll('button')].find((b) => (b.textContent || '').trim() === '刷新')`);
  const appeared = clicked && await waitFor("!!document.querySelector('.toast')", 4000);
  const mid = await geoOf('.toast');
  await sleep(360);
  const fin = await geoOf('.toast');
  const expectCx = fin ? (fin.railW ? fin.railW + (fin.vw - fin.railW) / 2 : fin.vw / 2) : null;
  check(`toast.${tag}.appears`, ready && appeared && !!fin, { ready, clicked, appeared });
  check(`toast.${tag}.inside_viewport`, inside(fin, 0) && inside(mid, 0), { mid, fin });
  check(`toast.${tag}.centered_mid_and_settled`, centeredX(mid, expectCx, 1) && centeredX(fin, expectCx, 1), { expectCx, midCx: mid && mid.cx, finCx: fin && fin.cx, railW: fin && fin.railW });
  check(`toast.${tag}.rest_transform_none`, !!fin && fin.tf === 'none', fin && fin.tf);
  await shot(`toast-${tag}.png`);
  await ev(`document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))`);
}

async function batchCase(tag, cfg) {
  const { theme } = cfg;
  const ready = await goto('installed', { ...cfg, waitExpr: "document.querySelectorAll('.plugin-row').length >= 1", settle: 420 });
  const clicked = await realClick(`[...document.querySelectorAll('button')].find((b) => /批量管理/.test(b.textContent || ''))`);
  const opened = clicked && await waitFor("!!document.querySelector('.batch-bar')", 3000);
  await sleep(380);
  const fin = await geoOf('.batch-bar');
  const expectCx = fin ? (fin.railW ? fin.railW + (fin.vw - fin.railW) / 2 : fin.vw / 2) : null;
  check(`batch.${tag}.opens`, ready && opened && !!fin, { ready, clicked, opened });
  check(`batch.${tag}.inside_viewport`, inside(fin, 11.5), fin);
  check(`batch.${tag}.centered`, centeredX(fin, expectCx) && !!fin && fin.tf === 'none', { expectCx, fin });
  await shot(`batch-${tag}.png`);
  await ev(`(() => { const b = [...document.querySelectorAll('button')].find((x) => /退出批量|取消/.test(x.textContent || '') && x.closest('.page-head, .batch-bar')); if (b) b.click(); })()`);
  await sleep(220);
  await ev(`window.scrollTo(0, 0)`);
}

async function logJumpCase(tag, cfg) {
  const { w, h } = cfg;
  const ready = await goto('logs', { ...cfg, waitExpr: "!!document.querySelector('.logs-page')", settle: 500 });
  const scrolled = await ev(`(async () => {
    if (!document.getElementById('__test_spacer')) { const s = document.createElement('div'); s.id = '__test_spacer'; s.style.height = '1400px'; document.body.appendChild(s); }
    window.scrollTo(0, 480); window.dispatchEvent(new Event('scroll'));
    await new Promise((r) => setTimeout(r, 120));
    return !!document.querySelector('.logs-page');
  })()`);
  const opened = await waitFor("!!document.querySelector('.log-jump')", 2500);
  await sleep(380);
  const fin = await geoOf('.log-jump');
  const expectCx = fin ? (fin.railW ? fin.railW + (fin.vw - fin.railW) / 2 : fin.vw / 2) : null;
  check(`logjump.${tag}.opens`, ready && scrolled && opened && !!fin, { ready, scrolled, opened });
  check(`logjump.${tag}.inside_viewport`, inside(fin, 0), fin);
  check(`logjump.${tag}.centered`, centeredX(fin, expectCx) && !!fin && fin.tf === 'none', { expectCx, fin });
  const jumpText = await ev(`(document.querySelector('.log-jump') || {}).textContent || ''`);
  check(`logjump.${tag}.label_once`, (jumpText.match(/回到最新/g) || []).length === 1, jumpText.slice(0, 40));
  await shot(`logjump-${tag}.png`);
  await ev(`window.scrollTo(0, 0); const s = document.getElementById('__test_spacer'); if (s) s.remove(); window.dispatchEvent(new Event('scroll'));`);
}

try {
  // 1) 确认框（忽略全部）三端几何 + 交互
  await dialogCase('360-light', { w: 360, h: 640, mobile: true, theme: 'light' });
  await dialogCase('390-dark', { w: 390, h: 844, mobile: true, theme: 'dark' });
  await dialogCase('1280-light', { w: 1280, h: 860, mobile: false, theme: 'light' });

  // 2) 端到端「全部忽略」确认（仅隔离夹具；生产只读巡检不启用）
  if (confirmDismissAll) {
    const ready = await goto('recovery', { w: 390, h: 844, mobile: true, theme: 'light', waitExpr: `!!(${IGNORE_ALL_BTN})`, settle: 420 });
    const clicked = await realClick(IGNORE_ALL_BTN) && await waitFor("!!document.querySelector('.dialog')", 2500);
    await sleep(380);
    const pre = await geoOf('.dialog');
    const okClicked = clicked && await realClick(EL(DIALOG_OK));
    const toastUp = okClicked && await waitFor("!!document.querySelector('.toast')", 4000);
    const toastText = await ev(`(document.querySelector('.toast') || {}).textContent || ''`);
    const gone = await waitFor(`!document.querySelector('.dialog') && !(${IGNORE_ALL_BTN})`, 5000);
    await sleep(380);
    const toastFin = await geoOf('.toast');
    check('dismiss_all.e2e', ready && clicked && !!pre && inside(pre, 15.5) && centeredX(pre) && okClicked && toastUp && /已忽略/.test(toastText) && gone, { ready, clicked, okClicked, toastUp, toastText: toastText.slice(0, 40), gone });
    check('dismiss_all.toast_centered', !!toastFin && inside(toastFin, 0) && centeredX(toastFin, null, 1), toastFin);
    await shot('dismiss-all-toast.png');
  }

  // 3) 选择器 / 命令面板 / Toast / 批量栏 / 回到最新
  await pickerCase('360-light', { w: 360, h: 640, mobile: true, theme: 'light' });
  await pickerCase('390-dark', { w: 390, h: 844, mobile: true, theme: 'dark' });
  await pickerCase('1280-light', { w: 1280, h: 860, mobile: false, theme: 'light' });
  await paletteCase('390-light', { w: 390, h: 844, mobile: true, theme: 'light' });
  await paletteCase('1280-light', { w: 1280, h: 860, mobile: false, theme: 'light' });
  await toastCase('390-light', { w: 390, h: 844, mobile: true, theme: 'light' });
  await toastCase('1280-light', { w: 1280, h: 860, mobile: false, theme: 'light' });
  await batchCase('390-light', { w: 390, h: 844, mobile: true, theme: 'light' });
  await batchCase('1280-light', { w: 1280, h: 860, mobile: false, theme: 'light' });
  await logJumpCase('390-light', { w: 390, h: 844, mobile: true, theme: 'light' });
  await logJumpCase('1280-light', { w: 1280, h: 860, mobile: false, theme: 'light' });

  check('no_js_exceptions', jsErrors === 0, jsErrors);
} catch (e) {
  check('script_completed', false, String(e && e.message || e).slice(0, 200));
}

const failed = Object.keys(results).filter((k) => !results[k].ok);
const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed, results };
if (outFile) fs.writeFileSync(outFile, JSON.stringify(payload, null, 2) + '\n');
console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed }));
cleanup(payload.ok ? 0 : 1);
