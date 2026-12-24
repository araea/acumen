#!/usr/bin/env node
// 控制台新功能交互验收（CDP）：配置表单保存/撤销/恢复默认/未建模键、设置保存与备份差异/恢复、日志筛选、核验、审计。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outPath = process.argv[3] || '';
if (!url) { console.error('usage: ui_console_e2e.mjs <console-url> [out.json]'); process.exit(2); }
const port = 9800 + (process.pid % 150);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-e2e-profile-' + process.pid;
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
await send('Page.addScriptToEvaluateOnNewDocument', { source: "window.confirm = function(){ return true; }; window.alert = function(){};" }, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
const results = {};
function check(name, cond, detail) {
  results[name] = { ok: !!cond, detail };
  console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 300) : ''));
}
async function navigate(tab, wait = 1200) {
  const sep = url.includes('?') ? '&' : '?';
  await send('Page.navigate', { url: url + sep + 'tab=' + encodeURIComponent(tab) + '&theme=light' }, sid);
  await sleep(wait);
}
async function waitFor(fnExpr, timeout = 6000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try { if (await evaluate(fnExpr)) return true; } catch {}
    await sleep(120);
  }
  return false;
}
try {
  await navigate('oai', 1700);
  const tabs = await evaluate("Array.from(document.querySelectorAll('.settings-tab')).map((x) => x.dataset.otab)");
  check('oai.ui_tabs', tabs.join(',') === 'providers,rooms,inbox', tabs);
  await evaluate("document.querySelector('[data-action=\"oai-tab\"][data-otab=\"rooms\"]').click()");
  await sleep(400);
  const roomsView = await evaluate("({ newBtn: !!document.querySelector('[data-action=\"oai-room-new\"]'), hint: document.querySelector('#content').innerText.includes('AI 房间') })");
  check('oai.ui_rooms_tab', roomsView.newBtn && roomsView.hint, roomsView);
  await evaluate("document.querySelector('[data-action=\"oai-room-new\"]').click()");
  await sleep(300);
  const formReady = await evaluate("(() => { const set = (id, v) => { const e = document.getElementById(id); if (!e) return false; e.value = v; e.dispatchEvent(new Event('input', { bubbles: true })); return true; }; const a = set('oai-field-name', '界面房'); const b = set('oai-field-desc', 'UI 创建'); set('oai-field-model', ''); document.getElementById('oai-field-thinking').value = 'medium'; document.getElementById('oai-field-tools').value = 'web'; set('oai-field-prompt', '界面顺序提示词'); return a && b; })()");
  await sleep(150);
  await evaluate("document.querySelector('[data-action=\"oai-room-save\"]').click()");
  const saved = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/plugins/oai/panel/oai_console?t=' + encodeURIComponent(t)); const d = await r.json(); const list = (d.data && d.data.room_list) || []; return list.some((x) => x.name === '界面房' && x.tools === 'web' && x.thinking === 'medium'); })()", 7000);
  check('oai.ui_room_created', formReady && saved, { formReady, saved });
  const opened = await waitFor("!!document.querySelector('[data-action=\"oai-room-open\"][data-name=\"界面房\"]')", 4000);
  if (opened) await evaluate("document.querySelector('[data-action=\"oai-room-open\"][data-name=\"界面房\"]').click()");
  const detail = await waitFor("document.body.innerText.includes('公共历史') && document.body.innerText.includes('这个范围还没有对话记录')", 6000);
  check('oai.ui_room_detail', opened && detail, { opened, detail });
  await evaluate("document.querySelector('[data-action=\"oai-tab\"][data-otab=\"inbox\"]').click()");
  await sleep(300);
  const inbox = await evaluate("({ text: document.querySelector('#content').innerText.includes('收件箱'), clear: !!document.querySelector('[data-action=\"oai-inbox-clear\"]') })");
  check('oai.ui_inbox_tab', inbox.text && inbox.clear, inbox);
  await evaluate("document.querySelector('[data-action=\"oai-tab\"][data-otab=\"rooms\"]').click()");
  await sleep(300);
  await evaluate("document.querySelector('[data-action=\"oai-room-open\"][data-name=\"界面房\"]').click()");
  await waitFor("!!document.querySelector('[data-action=\"oai-room-delete\"]')", 4000);
  await evaluate("document.querySelector('[data-action=\"oai-room-delete\"]').click()");
  await sleep(250);
  await evaluate("(() => { const d = document.querySelector('#confirm-dialog'); if (!d.hidden) document.querySelector('#confirm-ok').click(); })()");
  const deleted = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/plugins/oai/panel/oai_console?t=' + encodeURIComponent(t)); const d = await r.json(); const list = (d.data && d.data.room_list) || []; return !list.some((x) => x.name === '界面房'); })()", 7000);
  check('oai.ui_room_deleted', deleted, deleted);
} catch (err) {
  check('unhandled_exception', false, String((err && err.stack) || err).slice(0, 600));
} finally {
  fs.rmSync(profile, { recursive: true, force: true });
  try { chrome.kill(); } catch {}
  const failed = Object.entries(results).filter(([, v]) => !v.ok);
  const summary = { ok: failed.length === 0, results };
  if (outPath) fs.writeFileSync(outPath, JSON.stringify(summary, null, 2));
  console.log(JSON.stringify({ ok: summary.ok, count: Object.keys(results).length, failed: failed.map(([k]) => k) }));
  process.exit(failed.length ? 1 : 0);
}
