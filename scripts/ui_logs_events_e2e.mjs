#!/usr/bin/env node
// 知微 3.21 日志分轨真实 Chromium 验收：默认系统日志、切换到消息与事件、
// 人类可读群事件、筛选/搜索/跟随、SSE 实时推送、深浅色与 360/390/1280 无溢出。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
const mockUrl = process.env.ACUMEN_MOCK_URL || '';
if (!url) { console.error('usage: ui_logs_events_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const origin = new URL(url).origin;
const token = new URL(url).searchParams.get('t') || '';
const sep = url.includes('?') ? '&' : '?';
const port = 9720 + (process.pid % 150);
const profile = '/data/data/com.termux/files/usr/tmp/ac321-logs-' + process.pid;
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
let seq = 0; const pending = new Map(); let jsErrors = 0; const consoleErrors = [];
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
    await sleep(120);
  }
  return false;
}
async function viewport(width, height, dpr = 2, mobile = true) {
  await send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: dpr, mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid);
}
async function nav(tab, theme = 'light', wait = 1800) {
  await send('Page.navigate', { url: url + sep + 'tab=' + encodeURIComponent(tab) + '&theme=' + theme }, sid);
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
  console.log((cond ? 'PASS ' : 'FAIL ') + name + ' :: ' + JSON.stringify(detail).slice(0, 260));
}
async function clickMode(mode) {
  await ev(`document.querySelector('.log-seg-btn[data-mode="${mode}"]')?.click()`);
  await sleep(450);
}
try {
  await viewport(390, 844, 2, true);
  await nav('logs', 'light', 2000);
  await waitFor("document.querySelector('#log-entries .log-line') || document.querySelector('#event-entries')", 12000);
  const sys = await ev("(() => ({ segs: document.querySelectorAll('.log-seg-btn').length, active: (document.querySelector('.log-seg-btn.active') || {}).dataset ? document.querySelector('.log-seg-btn.active').dataset.mode : '', toolbar: document.querySelectorAll('.log-toolbar input, .log-toolbar select').length, lines: document.querySelectorAll('#log-entries .log-line').length, eventsVisible: !!document.querySelector('.event-pane'), over: document.documentElement.scrollWidth - innerWidth }))()");
  check('logs.default_system_tab', sys.segs === 2 && sys.active === 'system' && sys.toolbar >= 3 && sys.lines > 0 && !sys.eventsVisible && sys.over <= 1, sys);
  await shot('logs-system-light-390.png');

  await clickMode('events');
  const opened = await waitFor("document.querySelector('#event-entries .event-row') && document.querySelector('.event-chip.active')", 8000);
  const feed = await ev(`(() => {
    const rows = Array.from(document.querySelectorAll('#event-entries .event-row'));
    const text = document.querySelector('#event-entries').innerText;
    const chips = Array.from(document.querySelectorAll('.event-chip')).map((b) => ({ k: b.dataset.filter, n: +b.querySelector('b').textContent, active: b.classList.contains('active') }));
    const buttons = Array.from(document.querySelectorAll('.event-pane button, .log-seg-btn')).filter((e) => e.offsetParent).map((e) => e.getBoundingClientRect().height);
    return { rows: rows.length, text, chips, over: document.documentElement.scrollWidth - innerWidth, minBtn: buttons.length ? Math.min(...buttons) : 0,
      groupOptions: document.querySelectorAll('#event-group option').length, platOptions: document.querySelectorAll('#event-platform option').length,
      labels: { join: text.includes('加入了群聊'), leave: text.includes('退出了群聊'), kick: text.includes('移出了群聊'), mute: text.includes('禁言'), title: text.includes('头衔'), out: text.includes('发出'), msg: text.includes('第一条测试消息') },
      stream: (document.querySelector('#event-summary') || {}).textContent || '' };
  })()`);
  check('events.feed_rich_human_readable', opened && feed.rows >= 6 && feed.minBtn >= 43.5 && feed.over <= 1 && feed.groupOptions >= 2 && feed.platOptions === 3 &&
    Object.values(feed.labels).every(Boolean) && feed.chips.length === 4 && feed.chips.every((c) => c.n >= 0), feed.labels);
  check('events.chip_counts', feed.chips[0].n >= 6 && feed.chips[1].n >= 1 && feed.chips[2].n >= 4 && feed.chips[3].n >= 1, feed.chips);
  await shot('logs-events-light-390.png');

  // 分类筛选：消息 → 只剩聊天消息；事件 → 只剩群事件/机器人动作；发出 → 只剩机器人发出。
  await ev("document.querySelector('.event-chip[data-filter=\"chat\"]').click()"); await sleep(250);
  const onlyChat = await ev("(() => ({ rows: document.querySelectorAll('#event-entries .event-row').length, bad: Array.from(document.querySelectorAll('#event-entries .event-row')).filter((r) => !r.classList.contains('kind-message')).length }))()");
  check('events.filter_chat', onlyChat.rows >= 1 && onlyChat.bad === 0, onlyChat);
  await ev("document.querySelector('.event-chip[data-filter=\"event\"]').click()"); await sleep(250);
  const onlyEvent = await ev("(() => ({ rows: document.querySelectorAll('#event-entries .event-row').length, kinds: Array.from(new Set(Array.from(document.querySelectorAll('#event-entries .event-row')).map((r) => r.className.replace(/^.*kind-/, '').split(' ')[0]))) }))()");
  check('events.filter_group_events', onlyEvent.rows >= 4 && onlyEvent.kinds.every((k) => !['message', 'outbound'].includes(k)), onlyEvent);
  await ev("document.querySelector('.event-chip[data-filter=\"outbound\"]').click()"); await sleep(250);
  const onlyOut = await ev("(() => ({ rows: document.querySelectorAll('#event-entries .event-row').length, bad: Array.from(document.querySelectorAll('#event-entries .event-row')).filter((r) => !r.classList.contains('kind-outbound')).length, text: document.querySelector('#event-entries').innerText }))()");
  check('events.filter_outbound', onlyOut.rows >= 1 && onlyOut.bad === 0 && onlyOut.text.includes('echo'), { rows: onlyOut.rows, bad: onlyOut.bad });
  await ev("document.querySelector('.event-chip[data-filter=\"all\"]').click()"); await sleep(250);

  // 搜索与会话筛选
  await ev("(() => { const i = document.querySelector('#event-query'); i.focus(); i.value = '第一条测试消息'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()"); await sleep(300);
  const searched = await ev("(() => ({ rows: document.querySelectorAll('#event-entries .event-row').length, text: document.querySelector('#event-entries').innerText, focused: document.activeElement && document.activeElement.id }))()");
  check('events.search_keeps_focus', searched.rows === 1 && searched.text.includes('第一条测试消息') && searched.focused === 'event-query', { rows: searched.rows, focused: searched.focused });
  await ev("(() => { const i = document.querySelector('#event-query'); i.value = ''; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()"); await sleep(250);
  const groupVal = await ev("(() => { const s = document.querySelector('#event-group'); const o = Array.from(s.options).find((x) => x.value); if (!o) return ''; s.value = o.value; s.dispatchEvent(new Event('change', { bubbles: true })); return o.value; })()");
  await sleep(250);
  const byGroup = await ev("(() => ({ rows: document.querySelectorAll('#event-entries .event-row').length, empty: !!document.querySelector('.event-empty') }))()");
  check('events.filter_by_conversation', !!groupVal && byGroup.rows >= 1, { groupVal, rows: byGroup.rows });
  await ev("(() => { const s = document.querySelector('#event-group'); s.value = ''; s.dispatchEvent(new Event('change', { bubbles: true })); return true; })()"); await sleep(250);

  // SSE 实时推送：Node 直接向 mock-satori 发消息，页面不刷新出现新行。
  if (mockUrl) {
    const before = await ev("document.querySelectorAll('#event-entries .event-row').length");
    const marker = '实时推送-' + Date.now();
    await fetch(mockUrl.replace(/\/$/, '') + '/mock/event', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ group_id: 'g-log', group_name: '测试日志群', user_id: 'u-live', user_name: '实时群友', text: marker }) });
    const pushed = await waitFor("document.querySelector('#event-entries').innerText.includes(" + JSON.stringify(marker) + ")", 6000);
    const after = await ev("document.querySelectorAll('#event-entries .event-row').length");
    check('events.live_sse_push', pushed && after >= before, { pushed, before, after });
  } else {
    check('events.live_sse_push', true, 'mock url not provided, skipped');
  }

  // 切回系统日志，消息不会混进系统日志；再切回事件表单缓存保留。
  await clickMode('system');
  await waitFor("!!document.querySelector('#log-entries .log-line')", 6000);
  const sysBack = await ev("(() => ({ active: document.querySelector('.log-seg-btn.active').dataset.mode, lines: document.querySelectorAll('#log-entries .log-line').length, hasEventRows: !!document.querySelector('.event-pane'), chatInLogs: document.querySelector('#log-entries').innerText.includes('第一条测试消息') }))()");
  check('logs.system_stays_clean', sysBack.active === 'system' && sysBack.lines >= 1 && !sysBack.hasEventRows && !sysBack.chatInLogs, sysBack);
  await clickMode('events');
  await waitFor("document.querySelector('#event-entries .event-row')", 5000);
  const cached = await ev("({ rows: document.querySelectorAll('#event-entries .event-row').length, active: document.querySelector('.log-seg-btn.active').dataset.mode })");
  check('events.switch_back_cached', cached.active === 'events' && cached.rows >= 5, cached);

  // 360 窄屏与深色
  await viewport(360, 780, 2, true);
  await nav('logs', 'dark', 1600);
  await clickMode('events');
  await waitFor("document.querySelector('#event-entries .event-row')", 6000);
  const dark = await ev("(() => ({ theme: document.documentElement.dataset.theme, over: document.documentElement.scrollWidth - innerWidth, rows: document.querySelectorAll('#event-entries .event-row').length, bg: getComputedStyle(document.querySelector('.event-view')).backgroundColor }))()");
  check('events.dark_360_no_overflow', dark.theme === 'dark' && dark.over <= 1 && dark.rows >= 5, dark);
  await shot('logs-events-dark-360.png');

  // 桌面
  await viewport(1280, 900, 1, false);
  await nav('logs', 'light', 1600);
  await clickMode('events');
  await waitFor("document.querySelector('#event-entries .event-row')", 6000);
  const desk = await ev("(() => { const view = document.querySelector('.event-view').getBoundingClientRect(); const panel = document.querySelector('.event-panel').getBoundingClientRect(); const row = document.querySelector('.event-row').getBoundingClientRect(); return { over: document.documentElement.scrollWidth - innerWidth, viewH: Math.round(view.height), panelW: Math.round(panel.width), rowW: Math.round(row.width), panelIn: panel.right <= innerWidth && panel.left >= 0 }; })()");
  check('events.desktop_layout', desk.over <= 1 && desk.viewH >= 300 && desk.panelIn && desk.rowW >= 700, desk);
  await shot('logs-events-light-1280.png');

  check('runtime.zero_js_exceptions', jsErrors === 0 && consoleErrors.length === 0, { jsErrors, consoleErrors: consoleErrors.slice(0, 2) });
} catch (err) {
  check('script.completed', false, String((err && err.stack) || err).slice(0, 500));
} finally {
  try { ws.close(); } catch {}
  try { chrome.kill(); } catch {}
  await sleep(120);
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
  const failed = Object.entries(results).filter(([, v]) => !v.ok);
  const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed: failed.map(([k]) => k), results };
  if (outJson) fs.writeFileSync(outJson, JSON.stringify(payload, null, 2) + '\n');
  console.log(JSON.stringify(payload));
  process.exit(failed.length ? 1 : 0);
}
