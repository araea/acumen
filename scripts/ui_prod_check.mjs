#!/usr/bin/env node
// 生产只读巡检（12 Lumen）。只从标准输入读取本机控制台地址，避免口令进入命令行。
// node scripts/ui_prod_check.mjs --out docs/prod-ui-results.json < ~/acumen/state/console-url.txt
// 约束：对控制台只发 GET/HEAD（Fetch 拦截一切非只读或跨源请求）；仅输出固定检查项与布尔结果，
// 不输出 DOM 文本、URL、令牌或异常详情；截图在隔离夹具中生成。
import { spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const argv = process.argv.slice(2);
let outPath = '';
for (let i = 0; i < argv.length; i++) if (argv[i] === '--out') outPath = argv[++i] || '';

const results = {};
function check(name, ok) { results['prod.' + name] = { ok: ok === true }; }
function emit(extra = {}) {
  const failed = Object.keys(results).filter((k) => !results[k].ok);
  const payload = { ok: failed.length === 0 && extra.scriptOk === true, results };
  const text = JSON.stringify(payload);
  try { if (outPath) writeFileSync(outPath, text); } catch {}
  process.stdout.write(text + '\n');
  process.exitCode = payload.ok ? 0 : 1;
}

function readStdin() {
  return new Promise((resolve) => {
    let buf = '';
    process.stdin.setEncoding('utf8');
    process.stdin.on('data', (c) => { buf += c; });
    process.stdin.on('end', () => resolve(buf.trim()));
    process.stdin.on('error', () => resolve(buf.trim()));
  });
}

// CDP 通过父子进程私有管道通信，不开启本机调试端口。
function browser(profile, origin) {
  const child = spawn(process.env.CHROME || 'chromium-browser', [
    '--headless', '--disable-gpu', '--no-sandbox', '--incognito', '--disable-background-networking',
    '--no-first-run', '--disable-sync', '--disable-logging', '--remote-debugging-pipe',
    '--user-data-dir=' + profile, 'about:blank',
  ], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] });
  const closed = new Promise((resolve) => child.once('close', resolve));
  const pending = new Map();
  let seq = 0, disconnected = false, exceptions = 0, blocked = 0;
  function stop() {
    disconnected = true;
    for (const { reject } of pending.values()) reject();
    pending.clear();
  }
  child.once('error', stop);
  child.once('exit', stop);
  child.stdio[3].on('error', stop);
  child.stdio[4].on('error', stop);
  function send(method, params = {}, sessionId) {
    return new Promise((resolve, reject) => {
      if (disconnected) return reject();
      const id = ++seq;
      const timer = setTimeout(() => { pending.delete(id); reject(); }, 15000);
      pending.set(id, {
        resolve: (data) => { clearTimeout(timer); resolve(data); },
        reject: () => { clearTimeout(timer); reject(); },
      });
      child.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
    });
  }
  function receive(event) {
    if (event.method === 'Runtime.exceptionThrown') exceptions++;
    if (event.method === 'Fetch.requestPaused') {
      const { requestId, request } = event.params;
      let sameOrigin = false;
      try { sameOrigin = new URL(request.url).origin === origin; } catch {}
      const allowed = ['GET', 'HEAD'].includes(request.method) && sameOrigin;
      if (!allowed) { blocked++; if (process.env.DEBUG_PROD_CHECK) { let p = ''; try { const u = new URL(request.url); p = u.protocol + '//' + u.host + u.pathname; } catch {} process.stderr.write('[blocked] ' + request.method + ' ' + p + '\n'); } }
      const reply = allowed
        ? send('Fetch.continueRequest', { requestId }, event.sessionId)
        : send('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' }, event.sessionId);
      reply.catch(() => {});
    }
    const job = pending.get(event.id);
    if (!job) return;
    pending.delete(event.id);
    if (event.error) job.reject();
    else job.resolve(event.result);
  }
  let buffer = '';
  child.stdio[4].setEncoding('utf8').on('data', (chunk) => {
    buffer += chunk;
    let end;
    while ((end = buffer.indexOf('\0')) >= 0) {
      try { receive(JSON.parse(buffer.slice(0, end))); } catch { stop(); }
      buffer = buffer.slice(end + 1);
    }
  });
  return {
    send,
    async close() {
      child.kill();
      const timer = setTimeout(() => child.kill('SIGKILL'), 2000);
      await closed;
      clearTimeout(timer);
      // 先结束页面导航再统计：若脚本注入异常或写请求，在这里统一给出结论。
      check('no_js_exceptions', exceptions === 0);
      check('read_only', blocked === 0);
    },
  };
}

// 所有 DOM 文本、搜索结果与异常详情都留在浏览器里，只回传布尔与计数。
async function probe({ send }, entry) {
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await send('Target.attachToTarget', { targetId, flatten: true });
  const call = (method, params) => send(method, params, sessionId);
  await call('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  await call('Page.enable');
  await call('Runtime.enable');

  async function run(fn, ...args) {
    const expression = '(async () => { try { return { v: await (' + fn.toString() + ')(...' + JSON.stringify(args) + ') }; } catch (e) { return { e: 1 }; } })()';
    try {
      const out = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true, timeout: 12000 });
      if (out.exceptionDetails || !out.result) return { e: 1 };
      return out.result.value || { e: 1 };
    } catch { return { e: 1 }; }
  }
  const tv = async (fn, ...args) => (await run(fn, ...args)).v;
  const tf = async (fn, ...args) => (await run(fn, ...args)).v === true;
  async function until(fn, args = [], timeout = 8000) {
    const end = Date.now() + timeout;
    do { if (await tf(fn, ...args)) return true; await sleep(80); } while (Date.now() < end);
    return false;
  }
  async function visit(tab, theme = 'light', keepToken = false) {
    const url = new URL(entry);
    if (!keepToken) {
      url.search = '';
      if (tab) url.searchParams.set('tab', tab);
    } else if (tab) url.searchParams.set('tab', tab);
    if (theme) url.searchParams.set('theme', theme);
    await call('Page.navigate', { url: url.href });
  }
  async function visitQuery(params) {
    const url = new URL(entry);
    url.search = '?' + new URLSearchParams(params).toString();
    await call('Page.navigate', { url: url.href });
  }
  async function boot(waitSel) {
    const ok = await until(() => document.body && document.body.dataset.boot === 'ready', [], 12000);
    if (!ok) return false;
    if (waitSel) return until((s) => !!document.querySelector(s), [waitSel], 8000);
    return true;
  }
  async function inspect(name, fn, ...args) {
    const fits = await tf(() => document.documentElement.scrollWidth <= innerWidth + 1);
    check(name, fits && await tf(fn, ...args));
  }
  const noOverflow = () => document.documentElement.scrollWidth <= innerWidth + 1;

  /* ---------- 1. 移动端首页 ---------- */
  await call('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true });
  await call('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
  await visit('', 'light', true);
  if (!await boot('.hero')) { check('home_mobile', false); check('script_completed', false); return; }
  await inspect('home_mobile', () => {
    const hero = document.querySelector('.hero');
    const dock = document.querySelector('.dock');
    const rail = document.querySelector('.rail');
    const items = dock ? [...dock.querySelectorAll('.dock-item')] : [];
    const r = dock ? dock.getBoundingClientRect() : null;
    const fits = document.documentElement.scrollWidth <= innerWidth + 1;
    const dockOk = !!dock && getComputedStyle(dock).display !== 'none' && r.width > 0 && r.bottom <= innerHeight + 1 && items.length === 5 &&
      items.every((it) => { const b = it.getBoundingClientRect(); const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2); return it.contains(hit) && b.height >= 40 && b.width >= 40; });
    const railHidden = !rail || getComputedStyle(rail).display === 'none' || rail.getBoundingClientRect().width === 0;
    const brand = document.querySelector('.ab-brand');
    const dot = document.querySelector('.ab-brand .dot');
    return fits && !!hero && !!hero.querySelector('.hero-title') && !!hero.querySelector('.metric') && dockOk && railHidden &&
      !!brand && !!dot && document.documentElement.dataset.theme === 'light';
  });
  await inspect('brand_status_dot_visible', () => {
    const brand = document.querySelector('.ab-brand');
    const dot = brand && brand.querySelector('.dot');
    if (!brand || !dot) return false;
    const br = brand.getBoundingClientRect(), dr = dot.getBoundingClientRect();
    const cs = getComputedStyle(dot);
    return dr.width >= 6 && dr.height >= 6 && dr.left >= br.left - 0.5 && dr.right <= br.right + 0.5 && cs.visibility !== 'hidden';
  });
  await inspect('icons', () => [...document.querySelectorAll('use')].every((u) => {
    const h = u.getAttribute('href') || '';
    return h[0] !== '#' || !!document.getElementById(h.slice(1));
  }));
  await inspect('contrast_home', () => {
    const parse = (c) => { const m = String(c || '').match(/rgba?\(([^)]+)\)/); if (!m) return null; const p = m[1].split(/[ ,\/]+/).filter(Boolean).map(Number); return p.length >= 3 ? [p[0], p[1], p[2], p.length > 3 ? p[3] : 1] : null; };
    const lum = (rgb) => { const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]); };
    const ratio = (a, b) => { const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); };
    const blend = (fg, bg) => [fg[0] * fg[3] + bg[0] * (1 - fg[3]), fg[1] * fg[3] + bg[1] * (1 - fg[3]), fg[2] * fg[3] + bg[2] * (1 - fg[3]), 1];
    const fallback = document.documentElement.dataset.theme === 'dark' ? [10, 11, 12] : [244, 244, 242];
    const bgOf = (el) => { const layers = []; let n = el; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); const c = parse(cs.backgroundColor); if (c && c[3] > 0.004) { layers.push(c); if (c[3] >= 0.996) break; } n = n.parentElement; } let out = fallback; for (let i = layers.length - 1; i >= 0; i--) out = blend(layers[i], out); return out; };
    let bad = 0, checked = 0;
    for (const el of document.querySelectorAll('body *')) {
      if (el.closest('svg, script, style, noscript, template, [hidden], .sr-only, .skip-link, [aria-hidden="true"], button:disabled, input:disabled, [aria-disabled="true"]')) continue;
      let has = false;
      for (const n of el.childNodes) if (n.nodeType === 3 && /[^\s\u200b]/.test(n.nodeValue || '')) { has = true; break; }
      if (!has) continue;
      const cs = getComputedStyle(el);
      if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) < 0.05) continue;
      const r = el.getBoundingClientRect();
      if (r.width < 2 || r.height < 2) continue;
      let fg = parse(cs.color); if (!fg) continue;
      const fs = parseFloat(cs.fontSize) || 14;
      const fw = Number(cs.fontWeight) || 400;
      const bg = bgOf(el);
      if (fg[3] < 0.996) fg = blend(fg, bg);
      const need = (fs >= 24 || (fs >= 18.66 && fw >= 700)) ? 3 : 4.5;
      checked++;
      if (ratio(fg, bg) + 0.02 < need) bad++;
    }
    return checked > 40 && bad === 0;
  });

  /* ---------- 2. 只读交互：命令面板、帮助、Dock 导航 ---------- */
  await until(() => {
    const b = document.querySelector('.ab-search-m, .ab-search');
    if (!b) return false;
    b.click();
    return true;
  }, []);
  const palOpen = await until(() => {
    const inp = document.querySelector('.palette-input');
    if (!inp) return false;
    if (!inp.dataset.k) { inp.dataset.k = '1'; inp.focus(); }
    return document.querySelectorAll('.palette-item').length > 0;
  }, [], 5000);
  const palClose = palOpen && await tf(async () => {
    const inp = document.querySelector('.palette-input') || document.querySelector('.palette');
    if (!inp) return false;
    inp.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 140));
    return !document.querySelector('.palette');
  });
  check('palette_opens', palOpen && palClose);

  await tf(() => {
    const b = [...document.querySelectorAll('.appbar .icon-btn')].find((x) => (x.getAttribute('aria-label') || '').includes('帮助'));
    if (!b) return false;
    b.click();
    return true;
  });
  const helpOpen = await until((s) => {
    const sheet = document.querySelector(s);
    return !!sheet && sheet.querySelectorAll('.help-plugin').length >= 1;
  }, ['.help-sheet'], 7000);
  const helpClose = helpOpen && await tf(async () => {
    const b = document.querySelector('.help-sheet .sheet-head-actions .icon-btn, .help-sheet [aria-label="关闭"]');
    if (b) b.click(); else document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await new Promise((r) => setTimeout(r, 180));
    return !document.querySelector('.help-sheet');
  });
  check('help_opens', helpOpen && helpClose);

  const navDock = (label) => tf((lab) => {
    const b = [...document.querySelectorAll('.dock-item')].find((x) => x.getAttribute('aria-label') === lab);
    if (!b) return false;
    b.click();
    return true;
  }, label);
  await navDock('功能');
  const installedReady = await until(() => document.querySelectorAll('.plugin-row').length >= 5 && !!document.querySelector('.library'), [], 8000);
  await inspect('installed_layout', () => {
    const rows = [...document.querySelectorAll('.plugin-row')];
    if (rows.length < 5) return false;
    const ok = rows.every((r) => { const b = r.getBoundingClientRect(); return b.width > 100 && b.right <= innerWidth + 1 && !!r.querySelector('.row-title'); });
    const active = document.querySelectorAll('.dock-item[aria-current="page"]').length;
    return ok && active === 1 && !!document.querySelector('.library .searchbox input');
  });
  check('nav_installed', installedReady);
  const filterOk = await tf(async () => {
    const inp = document.querySelector('.library .searchbox input'); if (!inp) return false;
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const rows = () => [...document.querySelectorAll('.plugin-row')];
    const vis = () => rows().filter((e) => e.offsetParent !== null || getComputedStyle(e).display !== 'none').length;
    const n0 = rows().length;
    inp.focus(); set.call(inp, 'zzzznotfound'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 160));
    const n1 = vis();
    const empty = !!document.querySelector('.empty');
    set.call(inp, ''); inp.dispatchEvent(new Event('input', { bubbles: true }));
    await new Promise((r) => setTimeout(r, 140));
    return n0 >= 5 && n1 === 0 && empty && vis() === n0;
  });
  check('installed_filter', filterOk);

  /* ---------- 3. 主题参数、任务、运行状态、记忆 ---------- */
  await visit('', 'dark', true);
  const darkOk = await boot('.hero') && await tf(() => {
    if (document.documentElement.dataset.theme !== 'dark') return false;
    const c = getComputedStyle(document.body).backgroundColor.match(/rgba?\(([^)]+)\)/);
    if (!c) return false;
    const p = c[1].split(/[ ,\/]+/).map(Number);
    return (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) < 60;
  });
  await visit('', 'light', true);
  const lightOk = await boot('.hero') && await tf(() => {
    if (document.documentElement.dataset.theme !== 'light') return false;
    const c = getComputedStyle(document.body).backgroundColor.match(/rgba?\(([^)]+)\)/);
    if (!c) return false;
    const p = c[1].split(/[ ,\/]+/).map(Number);
    return (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) > 180;
  });
  check('theme_param', darkOk && lightOk);

  await navDock('任务');
  const jobsReady = await until(() => !!document.querySelector('.jobs-page'), [], 8000);
  await sleep(300);
  await inspect('nav_jobs', () => {
    const page = document.querySelector('.jobs-page'); if (!page) return false;
    const cards = page.querySelectorAll('.job-card').length;
    const empty = page.querySelectorAll('.empty').length;
    return cards + empty >= 1 && !!page.querySelector('.stat-strip');
  });
  check('jobs_loaded', jobsReady);

  await visit('recovery', 'light');
  const recReady = await boot('.rc-card');
  await sleep(250);
  await inspect('failed_section_layout', () => {
    const cards = [...document.querySelectorAll('.rc-card')];
    if (!cards.length) return false;
    return cards.every((c) => { const b = c.getBoundingClientRect(); return b.width > 100 && b.right <= innerWidth + 1 && c.querySelectorAll('button').length >= 1; });
  });
  check('failures_explained', recReady && await tf(() => document.querySelectorAll('.rc-card').length >= 1 && document.querySelectorAll('.rc-card .chip').length >= 1));
  check('tasks_section', await tf(() => !!document.querySelector('.page-title') && (!!document.querySelector('.task-card, .empty, .rc-section, .rc-card'))));
  await inspect('recovery_layout', () => document.querySelector('.page-title') && document.querySelectorAll('.seg-item, .rc-card, .empty').length >= 1);

  await navDock('记忆');
  const memReady = await until(() => !!document.querySelector('.memory') && !!document.querySelector('.memory .searchbox input'), [], 8000);
  await inspect('nav_memory', () => !!document.querySelector('.memory') && !!document.querySelector('.memory .searchbox input') && document.querySelectorAll('.memory select').length >= 2);
  check('memory_ready', memReady);
  const memSearch = await tf(async () => {
    const inp = document.querySelector('.memory .searchbox input'); if (!inp) return false;
    const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    inp.focus(); set.call(inp, 'a'); inp.dispatchEvent(new Event('input', { bubbles: true }));
    for (let i = 0; i < 120; i++) { if (document.querySelectorAll('.mem-card').length >= 1) break; await new Promise((r) => setTimeout(r, 50)); }
    return document.querySelectorAll('.mem-card').length >= 1;
  });
  check('memory_search', memSearch);
  const memCtx = memSearch && await tf(async () => {
    const open = document.querySelector('.mem-card .mem-open'); if (!open) return false;
    open.click();
    for (let i = 0; i < 100; i++) { if (document.querySelectorAll('.mem-ctx-row').length >= 1) break; await new Promise((r) => setTimeout(r, 50)); }
    return document.querySelectorAll('.mem-ctx-row').length >= 1;
  });
  check('memory_context', memCtx);

  /* ---------- 4. 设置与目录选择器 ---------- */
  await navDock('设置');
  const setReady = await until(() => document.querySelectorAll('.seg-item').length >= 3 && !!document.querySelector('.page-title'), [], 8000);
  await sleep(350);
  await inspect('nav_settings', () => !!document.querySelector('.page-title') && document.querySelectorAll('.seg-item').length >= 4 && document.querySelectorAll('input, select, textarea, .switch').length >= 2);
  check('settings_ready', setReady);
  const dialogCentered = await tf(async () => {
    const tab = [...document.querySelectorAll('.seg-item')].find((x) => /账号/.test(x.textContent || ''));
    if (!tab) return false;
    tab.click();
    for (let i = 0; i < 60; i++) { if (document.querySelector('button[aria-label^="移除账号"]')) break; await new Promise((r) => setTimeout(r, 50)); }
    const btn = document.querySelector('button[aria-label^="移除账号"]');
    if (!btn) return false;
    btn.click();
    for (let i = 0; i < 60; i++) { if (document.querySelector('.dialog')) break; await new Promise((r) => setTimeout(r, 30)); }
    const d = document.querySelector('.dialog'); if (!d) return false;
    await new Promise((r) => setTimeout(r, 360));
    const r = d.getBoundingClientRect(); const cs = getComputedStyle(d);
    const cx = r.left + r.width / 2, cy = r.top + r.height / 2;
    const ok = Math.abs(cx - innerWidth / 2) <= 0.6 && Math.abs(cy - innerHeight / 2) <= 0.6 &&
      r.left >= 15.5 && r.right <= innerWidth - 15.5 && r.top >= -0.5 && r.bottom <= innerHeight + 0.5 &&
      cs.transform === 'none' && cs.animationName === 'popIn' && d.getAttribute('role') === 'alertdialog' &&
      document.documentElement.scrollWidth <= innerWidth + 1;
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    await new Promise((r2) => setTimeout(r2, 160));
    return ok && !document.querySelector('.dialog');
  });
  check('dialog_centered_mobile', dialogCentered);
  const scopesOk = await tf(async () => {
    const tab = [...document.querySelectorAll('.seg-item')].find((x) => /范围/.test(x.textContent || ''));
    if (!tab) return false;
    tab.click();
    await new Promise((r) => setTimeout(r, 320));
    const btn = [...document.querySelectorAll('main button')].find((x) => /选择会话|挑选/.test(x.textContent || '') && !x.disabled);
    if (!btn) return false;
    btn.click();
    for (let i = 0; i < 100; i++) { if (document.querySelector('.picker')) break; await new Promise((r) => setTimeout(r, 50)); }
    const pk = document.querySelector('.picker'); if (!pk) return false;
    for (let i = 0; i < 80; i++) { if (pk.querySelectorAll('.pick-row').length >= 1 || pk.querySelector('.empty')) break; await new Promise((r) => setTimeout(r, 50)); }
    await new Promise((r) => setTimeout(r, 360));
    const hasRows = pk.querySelectorAll('.pick-row').length >= 1 || !!pk.querySelector('.empty');
    const hasTabs = pk.querySelectorAll('.seg-item').length >= 2;
    const pg = pk.getBoundingClientRect(); const pcs = getComputedStyle(pk);
    const pcentered = Math.abs((pg.left + pg.width / 2) - innerWidth / 2) <= 0.6 && Math.abs((pg.top + pg.height / 2) - innerHeight / 2) <= 0.6 &&
      pg.left >= -0.5 && pg.right <= innerWidth + 0.5 && pg.top >= -0.5 && pg.bottom <= innerHeight + 0.5 && pcs.transform === 'none';
    const close = pk.querySelector('.picker-head .icon-btn, [aria-label="关闭"]');
    if (close) close.click(); else document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await new Promise((r) => setTimeout(r, 200));
    return hasRows && hasTabs && pcentered && !document.querySelector('.picker');
  });
  check('settings_scopes_picker', scopesOk);

  /* ---------- 5. 快捷入口（无口令参数，凭 Cookie/本地令牌） ---------- */
  await visitQuery({ tab: 'memory', theme: 'light' });
  check('shortcut_memory', await boot('.memory') && await tf(() => !!document.querySelector('.memory .searchbox input')));
  await visitQuery({ tab: 'installed', theme: 'light' });
  check('shortcut_installed', await boot('.library') && await until(() => document.querySelectorAll('.plugin-row').length >= 5, [], 6000));
  await visitQuery({ view: 'help', theme: 'light' });
  const helpRoute = await boot('.help-sheet') && await until(() => document.querySelectorAll('.help-sheet .help-plugin').length >= 1, [], 6000);
  check('shortcut_help', helpRoute);

  /* ---------- 6. 日志：系统日志 + 消息与事件 ---------- */
  await visit('logs', 'light');
  const logsReady = await boot('.log-row');
  await sleep(250);
  await inspect('logs_split_tabs', () => {
    const segs = document.querySelectorAll('.logs-page .seg-item');
    return segs.length === 2 && document.querySelectorAll('.log-row').length >= 1 && !!document.querySelector('.log-filters .searchbox input');
  });
  check('logs_loaded', logsReady);
  const evOk = await tf(async () => {
    const tab = [...document.querySelectorAll('.logs-page .seg-item')].find((x) => (x.textContent || '').includes('消息与事件'));
    if (!tab) return false;
    tab.click();
    for (let i = 0; i < 100; i++) { if (document.querySelectorAll('.ev-row').length >= 1) break; await new Promise((r) => setTimeout(r, 60)); }
    await new Promise((r) => setTimeout(r, 150));
    const rows = document.querySelectorAll('.ev-row').length;
    const fit = document.documentElement.scrollWidth <= innerWidth + 1;
    return rows >= 1 && fit && !!document.querySelector('.log-filters .searchbox input');
  });
  check('events_timeline', evOk);

  /* ---------- 7. 发现页（只读） ---------- */
  await visit('available', 'light');
  await boot('.page-title');
  await sleep(220);
  await inspect('available_compact', () => {
    const page = document.querySelector('.library');
    return !!document.querySelector('.page-title') && !!page && (page.querySelectorAll('.catalog-row, .plugin-row, .empty').length >= 1);
  });

  /* ---------- 8. 桌面布局与插件配置工作台（只读打开） ---------- */
  await call('Emulation.setDeviceMetricsOverride', { width: 1280, height: 860, deviceScaleFactor: 1, mobile: false });
  await call('Emulation.setTouchEmulationEnabled', { enabled: false }).catch(() => {});
  await visit('', 'light', true);
  await boot('.hero');
  await inspect('home_desktop', () => {
    const rail = document.querySelector('.rail'); const dock = document.querySelector('.dock');
    const rr = rail ? rail.getBoundingClientRect() : { width: 0 };
    const railOn = !!rail && getComputedStyle(rail).display !== 'none' && rr.width >= 200 && rr.left >= -1;
    const dockOff = !dock || getComputedStyle(dock).display === 'none' || dock.getBoundingClientRect().width === 0;
    const search = document.querySelector('.ab-search');
    const searchOn = !!search && getComputedStyle(search).display !== 'none' && search.getBoundingClientRect().width >= 150;
    const navs = [...document.querySelectorAll('.rail .nav-item')];
    return railOn && dockOff && searchOn && !!document.querySelector('.hero') && navs.length >= 5 && navs.every((n) => { const b = n.getBoundingClientRect(); return b.width >= 120 && b.height >= 36; });
  });
  await visit('installed', 'light');
  await boot('.library');
  await until(() => document.querySelectorAll('.plugin-row').length >= 5, [], 6000);
  await inspect('installed_desktop', () => document.querySelectorAll('.plugin-row').length >= 5 && !!document.querySelector('.rail') && getComputedStyle(document.querySelector('.rail')).display !== 'none');
  const sheetOk = await tf(async () => {
    const rows = [...document.querySelectorAll('.plugin-row')];
    let opened = false;
    for (const pick of [rows.find((r) => /oai/i.test(r.textContent || '')), rows[0]]) {
      if (!pick) continue;
      (pick.querySelector('.row-main') || pick).click();
      await new Promise((r) => setTimeout(r, 420));
      const sheet = document.querySelector('.sheet');
      if (sheet && sheet.querySelectorAll('.cf-field').length >= 1) { opened = true; break; }
      const close = sheet && sheet.querySelector('.sheet-head-actions .icon-btn');
      if (close) close.click();
      await new Promise((r) => setTimeout(r, 220));
    }
    if (!opened) return false;
    const sheet = document.querySelector('.sheet');
    const fields = sheet.querySelectorAll('.cf-field').length;
    const tabs = sheet.querySelectorAll('.sheet-tabs .seg-item').length;
    const close = sheet.querySelector('.sheet-head-actions .icon-btn'); if (close) close.click();
    await new Promise((r) => setTimeout(r, 220));
    return fields >= 1 && tabs >= 1 && !document.querySelector('.sheet');
  });
  check('plugin_sheet_config', sheetOk);

  check('script_completed', true);
}

/* ---------- 入口 ---------- */
const raw = (await readStdin()).split(/\s+/)[0] || '';
let entry = null;
try { const u = new URL(raw); if (u.protocol === 'http:' || u.protocol === 'https:') entry = u; } catch {}
if (!entry) {
  check('script_completed', false);
  emit({ scriptOk: false });
} else {
  const profile = mkdtempSync(join(tmpdir(), 'acumen-prod-ui-'));
  let rc = 1;
  try {
    const b = browser(profile, entry.origin);
    try { await probe(b, entry); } catch { check('script_completed', false); }
    await b.close();
  } catch { check('script_completed', false); }
  finally { try { rmSync(profile, { recursive: true, force: true }); } catch {} }
  const scriptOk = results['prod.script_completed'] && results['prod.script_completed'].ok === true;
  emit({ scriptOk });
  rc = process.exitCode;
  // 确保子进程结束不挂起事件循环
  setTimeout(() => process.exit(rc), 50);
}
