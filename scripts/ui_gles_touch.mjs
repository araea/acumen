#!/usr/bin/env node
// GLES 推送台真机触屏冒烟：移动端视口 + 触摸事件，验证石墨主题、44px 触控目标、
// 不横向溢出、分类选中/开关切换/自检按钮的真实触摸响应（不保存配置，不触发轮询）。
// 用法: node scripts/ui_gles_touch.mjs <console-base> <token> <out-json>
import { spawn } from 'node:child_process';
import fs from 'node:fs';

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const base = process.argv[2];
const token = process.argv[3];
const outFile = process.argv[4] || '';
if (!base || !token) { console.error('usage: ui_gles_touch.mjs <console-base> <token> <out-json>'); process.exit(2); }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const port = 10900 + (process.pid % 500);
const profile = '/data/data/com.termux/files/usr/tmp/ac3-gles-touch-profile-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });

const checks = [];
const ok = (name, cond, detail) => { checks.push({ name, ok: !!cond, detail: detail === undefined ? '' : detail }); console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 300) : '')); };

let ws;
try {
  let version = null;
  for (let i = 0; i < 150 && !version; i++) {
    try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) version = await r.json(); } catch {}
    if (!version) await sleep(100);
  }
  if (!version) throw new Error('chromium devtools did not start');
  ws = new WebSocket(version.webSocketDebuggerUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = () => rej(new Error('ws failed')); });
  let seq = 0; const pending = new Map();
  ws.onmessage = (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.id && pending.has(msg.id)) {
      const { res, rej } = pending.get(msg.id); pending.delete(msg.id);
      msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result);
    }
  };
  const send = (method, params = {}, sessionId) => new Promise((res, rej) => {
    const id = ++seq; pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId }));
  });
  const target = await send('Target.createTarget', { url: 'about:blank' });
  const attached = await send('Target.attachToTarget', { targetId: target.targetId, flatten: true });
  const sid = attached.sessionId;
  await send('Page.enable', {}, sid);
  await send('Runtime.enable', {}, sid);
  await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'light' }] }, sid);
  const evaluate = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
    if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 400));
    return r.result.value;
  };
  const tap = async (x, y) => {
    await send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y, id: 1, radiusX: 6, radiusY: 6, force: 1 }] }, sid);
    await sleep(60);
    await send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] }, sid);
    await sleep(350);
  };
  const centerOf = async (selector) => evaluate("(() => { const el = document.querySelector(" + JSON.stringify(selector) + "); if (!el) return null; el.scrollIntoView({block:'center', behavior:'instant'}); const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, w: r.width, h: r.height }; })()");

  const url = base.replace(/\/$/, '') + '/api/plugins/gles/panel/gles_console/page?t=' + encodeURIComponent(token);
  await send('Page.navigate', { url }, sid);
  let ready = false;
  for (let i = 0; i < 80; i++) {
    await sleep(200);
    const state = await evaluate("(() => ({ text: document.querySelector('#healthPill')?.textContent || '', groups: document.querySelectorAll('#groups .group').length, save: !!document.querySelector('#saveBtn') }))()").catch(() => null);
    if (state && state.save && state.text && state.text !== '未检查' && state.text !== '检查中…') { ready = true; break; }
  }
  ok('touch.page_ready', ready);

  const layout = await evaluate(`(() => {
    const rect = (s) => { const el = document.querySelector(s); if (!el) return null; const r = el.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height) }; };
    return {
      innerWidth, scrollWidth: document.documentElement.scrollWidth,
      bodyBg: getComputedStyle(document.body).backgroundColor,
      saveBg: getComputedStyle(document.querySelector('#saveBtn')).backgroundColor,
      saveBtn: rect('#saveBtn'), healthBtn: rect('#healthBtn'), refreshBtn: rect('#refreshBtn'),
      siteInput: rect('#site_url'), toggle: rect('.toggle'), chip: rect('.chip'),
      viewportFit: !!document.querySelector('meta[name=viewport]')?.content.includes('viewport-fit=cover'),
      groups: document.querySelectorAll('#groups .group').length,
      chips: document.querySelectorAll('#groups .chip').length,
      health: document.querySelector('#healthPill')?.textContent || ''
    };
  })()`);
  ok('touch.graphite_light_tokens', layout.bodyBg === 'rgb(243, 241, 236)' && layout.saveBg === 'rgb(75, 82, 91)', { bodyBg: layout.bodyBg, saveBg: layout.saveBg });
  ok('touch.no_horizontal_overflow_390', layout.scrollWidth <= layout.innerWidth + 1, { innerWidth: layout.innerWidth, scrollWidth: layout.scrollWidth });
  const targets = { saveBtn: layout.saveBtn, healthBtn: layout.healthBtn, refreshBtn: layout.refreshBtn, siteInput: layout.siteInput, toggle: layout.toggle, chip: layout.chip };
  ok('touch.targets_at_least_44px', Object.values(targets).every((r) => r && r.h >= 44), targets);
  ok('touch.safe_area_meta', layout.viewportFit, layout.viewportFit);
  ok('touch.groups_and_chips_rendered', layout.groups >= 1 && layout.chips >= 1, { groups: layout.groups, chips: layout.chips });

  // 真实触摸切换一个类型 chip，再点回原状态
  const chipInfo = await evaluate("(() => { const el = document.querySelector('#groups .chip[data-act=\"chip\"]'); if (!el) return null; el.scrollIntoView({ block: 'center', behavior: 'instant' }); const r = el.getBoundingClientRect(); return { val: el.dataset.val, field: el.dataset.field, on: el.classList.contains('on'), x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()");
  if (chipInfo) {
    await tap(chipInfo.x, chipInfo.y);
    const after = await evaluate("(() => { const els = Array.from(document.querySelectorAll('#groups .chip[data-act=\"chip\"]')); const el = els.find(e => e.dataset.val === " + JSON.stringify(chipInfo.val) + " && e.dataset.field === " + JSON.stringify(chipInfo.field) + "); return el ? el.classList.contains('on') : null; })()");
    ok('touch.chip_toggle_flips', after !== chipInfo.on, { before: chipInfo.on, after });
    const c2 = await evaluate("(() => { const els = Array.from(document.querySelectorAll('#groups .chip[data-act=\"chip\"]')); const el = els.find(e => e.dataset.val === " + JSON.stringify(chipInfo.val) + " && e.dataset.field === " + JSON.stringify(chipInfo.field) + "); if (!el) return null; el.scrollIntoView({ block: 'center', behavior: 'instant' }); const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()");
    if (c2) { await tap(c2.x, c2.y); }
    const restored = await evaluate("(() => { const els = Array.from(document.querySelectorAll('#groups .chip[data-act=\"chip\"]')); const el = els.find(e => e.dataset.val === " + JSON.stringify(chipInfo.val) + " && e.dataset.field === " + JSON.stringify(chipInfo.field) + "); return el ? el.classList.contains('on') : null; })()");
    ok('touch.chip_toggle_restores', restored === chipInfo.on, { restored, expected: chipInfo.on });
  } else {
    ok('touch.chip_toggle_flips', false, 'no chip');
  }

  // 触摸一个开关（客户端状态，不保存）
  const toggle = await centerOf('.toggle input[data-k="enabled"]');
  if (toggle) {
    const before = await evaluate("document.querySelector('.toggle input[data-k=\"enabled\"]').checked");
    await tap(toggle.x, toggle.y);
    const after = await evaluate("document.querySelector('.toggle input[data-k=\"enabled\"]').checked");
    ok('touch.toggle_flips', after !== before, { before, after });
    await tap(toggle.x, toggle.y);
    const restored = await evaluate("document.querySelector('.toggle input[data-k=\"enabled\"]').checked");
    ok('touch.toggle_restores', restored === before, { restored, expected: before });
  } else {
    ok('touch.toggle_flips', false, 'no toggle');
  }

  // 触摸「站点自检」按钮：只读操作，验证点击命中与结果回填
  const healthBtn = await centerOf('#healthBtn');
  if (healthBtn) {
    await tap(healthBtn.x, healthBtn.y);
    let healthText = '';
    for (let i = 0; i < 40; i++) {
      healthText = await evaluate("document.querySelector('#healthPill')?.textContent || ''");
      if (healthText && healthText !== '检查中…' && healthText !== '未检查') break;
      await sleep(150);
    }
    ok('touch.health_button_tapped', !!healthText && healthText !== '未检查', healthText);
  } else {
    ok('touch.health_button_tapped', false, 'no button');
  }

  // 深色主题色
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] }, sid);
  await sleep(300);
  const dark = await evaluate("(() => ({ bodyBg: getComputedStyle(document.body).backgroundColor, saveBg: getComputedStyle(document.querySelector('#saveBtn')).backgroundColor }))()");
  ok('touch.graphite_dark_tokens', dark.bodyBg === 'rgb(18, 19, 20)' && dark.saveBg === 'rgb(195, 200, 209)', dark);

  const passed = checks.filter((c) => c.ok).length;
  const allOk = passed === checks.length;
  const result = { ok: allOk, passed, total: checks.length, viewport: { width: 390, height: 844, deviceScaleFactor: 2, mobile: true, touch: true }, layout, checks };
  if (outFile) fs.writeFileSync(outFile, JSON.stringify(result, null, 2) + '\n');
  console.log('GLES TOUCH ' + passed + '/' + checks.length + (allOk ? ' PASSED' : ' FAILED'));
  process.exitCode = allOk ? 0 : 1;
} catch (err) {
  console.error('ui_gles_touch error:', err && err.message || err);
  process.exitCode = 1;
} finally {
  try { ws && ws.close(); } catch {}
  try { chrome.kill(); } catch {}
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
  await sleep(150);
}
