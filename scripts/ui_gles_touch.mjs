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
    const rect = (s) => { const el = document.querySelector(s); if (!el) return null; const r = el.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height), top: Math.round(r.top), bottom: Math.round(r.bottom) }; };
    const top = rect('.top'), tabs = rect('#tabs');
    return {
      innerWidth, scrollWidth: document.documentElement.scrollWidth,
      bodyBg: getComputedStyle(document.body).backgroundColor,
      saveBg: getComputedStyle(document.querySelector('#saveBtn')).backgroundColor,
      saveBtn: rect('#saveBtn'), refreshBtn: rect('#refreshBtn'),
      top, tabs,
      viewportFit: !!document.querySelector('meta[name=viewport]')?.content.includes('viewport-fit=cover'),
      health: document.querySelector('#healthPill')?.textContent.trim() || '',
      tabsCount: document.querySelectorAll('#tabs [role=tab]').length,
      hasTokenField: /只读令牌|access_token/.test(document.body.innerHTML)
    };
  })()`);
  ok('touch.graphite_light_tokens', layout.bodyBg === 'rgb(243, 241, 236)' && layout.saveBg === 'rgb(75, 82, 91)', { bodyBg: layout.bodyBg, saveBg: layout.saveBg });
  ok('touch.no_horizontal_overflow_390', layout.scrollWidth <= layout.innerWidth + 1, { innerWidth: layout.innerWidth, scrollWidth: layout.scrollWidth });
  ok('touch.tabs_and_top_do_not_overlap', layout.tabsCount === 5 && layout.top && layout.tabs && layout.tabs.top >= layout.top.bottom - 1, { top: layout.top, tabs: layout.tabs, count: layout.tabsCount });
  ok('touch.top_targets_at_least_44px', layout.saveBtn && layout.refreshBtn && [layout.saveBtn, layout.refreshBtn].every((r) => r && r.h >= 44), { saveBtn: layout.saveBtn, refreshBtn: layout.refreshBtn });
  ok('touch.safe_area_meta', layout.viewportFit, layout.viewportFit);
  ok('touch.token_field_present', layout.hasTokenField, layout.hasTokenField);

  // 滚动时吸顶栏与标签页保持一体，不出现标题/按钮重叠
  await evaluate("window.scrollTo(0, 620)");
  await sleep(250);
  const scrolled = await evaluate(`(() => {
    const top = document.querySelector('.top').getBoundingClientRect();
    const tabs = document.querySelector('#tabs').getBoundingClientRect();
    const bar = document.querySelector('#appbar').getBoundingClientRect();
    const btn = document.querySelector('#tab-subs');
    const br = btn.getBoundingClientRect();
    const hit = document.elementFromPoint(br.left + br.width / 2, br.top + br.height / 2);
    return { barTop: Math.round(bar.top), topBottom: Math.round(top.bottom), tabsTop: Math.round(tabs.top), tabsBottom: Math.round(tabs.bottom), hit: hit && (hit.closest('[data-tab]')?.dataset.tab || hit.id || hit.className), stuck: document.querySelector('#appbar').classList.contains('is-scrolled') };
  })()`);
  ok('touch.sticky_header_integrated', scrolled.barTop === 0 && scrolled.tabsTop >= scrolled.topBottom - 1 && scrolled.hit === 'subs' && scrolled.stuck, scrolled);
  await evaluate("window.scrollTo(0, 0)");
  await sleep(120);

  // 设置页：站点地址、开关与分段控件
  await evaluate("document.querySelector('#tab-settings').click()");
  await sleep(400);
  const settings = await evaluate(`(() => {
    const rect = (s) => { const el = document.querySelector(s); if (!el) return null; const r = el.getBoundingClientRect(); return { w: Math.round(r.width), h: Math.round(r.height) }; };
    return { visible: !document.querySelector('#sec-settings').hidden, siteInput: rect('#site_url'), tokenInput: rect('#access_token'), switchCard: rect('.switch-card'), segBtn: rect('.seg[data-setseg] button'), tokenField: !!document.querySelector('#access_token'), tokenHint: /Bearer|api_token/.test(document.querySelector('#tokenHint')?.textContent || ''), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  ok('touch.settings_visible_and_auth', settings.visible && settings.siteInput && settings.siteInput.h >= 44 && settings.tokenInput && settings.tokenInput.h >= 44 && settings.segBtn && settings.segBtn.h >= 44 && settings.tokenField && settings.tokenHint && settings.overflow <= 1, settings);
  ok('touch.switch_target_44', settings.switchCard && settings.switchCard.h >= 44, settings.switchCard);

  // 订阅页：组卡片、可读摘要、接收人、筛选 chip 与选择器
  await evaluate("document.querySelector('#tab-subs').click()");
  await sleep(400);
  const subs = await evaluate(`(() => {
    const group = document.querySelector('#groups .group');
    return { visible: !document.querySelector('#sec-subs').hidden, groups: document.querySelectorAll('#groups .group').length, summaries: document.querySelectorAll('#groups .sum-chip').length, recipients: document.querySelectorAll('#groups .rec-card').length, chips: document.querySelectorAll('#groups .chip').length, pickerBtn: !!document.querySelector('[data-act="addrec"]'), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  ok('touch.subs_cards_rendered', subs.visible && subs.groups >= 1 && subs.summaries >= 3 && subs.recipients >= 1 && subs.pickerBtn && subs.overflow <= 1, subs);
  if (subs.groups >= 1) {
    await evaluate("(() => { const d = document.querySelector('#groups .filter-fold'); if (d) d.open = true; return true; })()");
    await sleep(120);
    const chipInfo = await evaluate("(() => { const el = document.querySelector('#groups .chip[data-act=\"chip\"]'); if (!el) return null; el.scrollIntoView({ block: 'center', behavior: 'instant' }); const r = el.getBoundingClientRect(); return { val: el.dataset.val, field: el.dataset.field, on: el.classList.contains('on'), x: r.x + r.width / 2, y: r.y + r.height / 2, h: Math.round(r.height) }; })()");
    ok('touch.filter_chip_target_44', chipInfo && chipInfo.h >= 44, chipInfo);
    if (chipInfo) {
      await tap(chipInfo.x, chipInfo.y);
      const after = await evaluate("(() => { const els = Array.from(document.querySelectorAll('#groups .chip[data-act=\"chip\"]')); const el = els.find(e => e.dataset.val === " + JSON.stringify(chipInfo.val) + " && e.dataset.field === " + JSON.stringify(chipInfo.field) + "); return el ? el.classList.contains('on') : null; })()");
      ok('touch.chip_toggle_flips', after !== chipInfo.on, { before: chipInfo.on, after });
      const c2 = await evaluate("(() => { const els = Array.from(document.querySelectorAll('#groups .chip[data-act=\"chip\"]')); const el = els.find(e => e.dataset.val === " + JSON.stringify(chipInfo.val) + " && e.dataset.field === " + JSON.stringify(chipInfo.field) + "); if (!el) return null; el.scrollIntoView({ block: 'center', behavior: 'instant' }); const r = el.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()");
      if (c2) await tap(c2.x, c2.y);
      const restored = await evaluate("(() => { const els = Array.from(document.querySelectorAll('#groups .chip[data-act=\"chip\"]')); const el = els.find(e => e.dataset.val === " + JSON.stringify(chipInfo.val) + " && e.dataset.field === " + JSON.stringify(chipInfo.field) + "); return el ? el.classList.contains('on') : null; })()");
      ok('touch.chip_toggle_restores', restored === chipInfo.on, { restored, expected: chipInfo.on });
    } else {
      ok('touch.chip_toggle_flips', false, 'no chip');
    }
    // 触摸一个组开关，再恢复
    const toggle = await centerOf('#groups .switch-pill input[data-gk="enabled"]');
    if (toggle) {
      const before = await evaluate("document.querySelector('#groups .switch-pill input[data-gk=\"enabled\"]').checked");
      await tap(toggle.x, toggle.y);
      const after = await evaluate("document.querySelector('#groups .switch-pill input[data-gk=\"enabled\"]').checked");
      ok('touch.toggle_flips', after !== before, { before, after });
      const t2 = await centerOf('#groups .switch-pill input[data-gk="enabled"]');
      if (t2) await tap(t2.x, t2.y);
      const restored = await evaluate("document.querySelector('#groups .switch-pill input[data-gk=\"enabled\"]').checked");
      ok('touch.toggle_restores', restored === before, { restored, expected: before });
    } else {
      ok('touch.toggle_flips', false, 'no toggle');
    }
    // 打开接收人选择器
    const addBtn = await centerOf('#groups [data-act="addrec"]');
    if (addBtn) {
      await tap(addBtn.x, addBtn.y);
      await sleep(450);
      const picker = await evaluate("(() => { const p = document.querySelector('#picker'); const sheet = p && p.querySelector('.sheet'); const r = sheet ? sheet.getBoundingClientRect() : null; return { open: p && !p.hidden, tabs: document.querySelectorAll('#pickerTabs button').length, fits: r ? r.left >= 0 && r.right <= innerWidth + 1 && r.height > 100 : false, backdrop: !!p?.querySelector('.modal-scrim') }; })()");
      ok('touch.recipient_picker_opens', picker.open && picker.tabs === 4 && picker.fits && picker.backdrop, picker);
      await evaluate("document.querySelector('#picker .icon-btn[data-act=\"picker-close\"]')?.click()");
      await sleep(200);
      ok('touch.recipient_picker_closes', await evaluate("document.querySelector('#picker').hidden"), true);
    } else {
      ok('touch.recipient_picker_opens', false, 'no add button');
    }
  }

  // 触摸「站点自检」按钮（回到总览）
  await evaluate("document.querySelector('#tab-overview').click()");
  await sleep(320);
  const healthBtn = await centerOf('#healthBtn');
  if (healthBtn) {
    await tap(healthBtn.x, healthBtn.y);
    let healthText = '';
    for (let i = 0; i < 40; i++) {
      healthText = await evaluate("document.querySelector('#healthPill')?.textContent.trim() || ''");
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
