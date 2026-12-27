#!/usr/bin/env node
// 生产只读巡检。只从标准输入读取本机控制台地址，避免口令进入命令行。
// node scripts/ui_prod_check.mjs --out docs/prod-ui-results.json < ~/dev/acumen3/state/console-url.txt
// 仅报告固定检查项和通过状态。截图请在隔离测试实例中生成。
import { spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const results = {};
function check(name, ok) {
  results['prod.' + name] = { ok: ok === true };
}

// CDP 通过父子进程私有管道通信，不开启本机调试端口。
function browser(profile, origin) {
  const child = spawn('chromium-browser', [
    '--headless', '--disable-gpu', '--no-sandbox', '--incognito', '--disable-background-networking',
    '--no-first-run', '--disable-sync', '--disable-logging', '--remote-debugging-pipe',
    '--user-data-dir=' + profile, 'about:blank',
  ], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] });
  const closed = new Promise(resolve => child.once('close', resolve));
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
        resolve: data => { clearTimeout(timer); resolve(data); },
        reject: () => { clearTimeout(timer); reject(); },
      });
      child.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + '\0');
    });
  }
  function receive(event) {
    if (event.method === 'Runtime.exceptionThrown') exceptions++;
    if (event.method === 'Fetch.requestPaused') {
      const { requestId, request } = event.params;
      const allowed = ['GET', 'HEAD'].includes(request.method) && new URL(request.url).origin === origin;
      if (!allowed) blocked++;
      const reply = allowed
        ? send('Fetch.continueRequest', { requestId }, event.sessionId)
        : send('Fetch.failRequest', { requestId, errorReason: 'BlockedByClient' }, event.sessionId);
      reply.catch(() => {}); // 切换页面时请求可能已经结束。
    }
    const job = pending.get(event.id);
    if (!job) return;
    pending.delete(event.id);
    if (event.error) job.reject();
    else job.resolve(event.result);
  }
  let buffer = '';
  child.stdio[4].setEncoding('utf8').on('data', chunk => {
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
      check('no_js_exceptions', exceptions === 0);
      check('read_only', blocked === 0);
    },
  };
}

// 所有 DOM 文本、搜索结果和异常详情留在浏览器中。只返回布尔值。
async function probe({ send }, entry) {
  const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await send('Target.attachToTarget', { targetId, flatten: true });
  const call = (method, params) => send(method, params, sessionId);
  await call('Fetch.enable', { patterns: [{ urlPattern: '*' }] });
  await call('Page.enable');
  await call('Runtime.enable');

  async function test(predicate, ...args) {
    const expression = '(async () => Boolean(await (' + predicate.toString() + ')(...' + JSON.stringify(args) + ')))()';
    const out = await call('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    return !out.exceptionDetails && out.result.value === true;
  }
  async function ready(predicate, ...args) {
    const end = Date.now() + 12000;
    do {
      if (await test(predicate, ...args).catch(() => false)) return true;
      await sleep(100);
    } while (Date.now() < end);
    return false;
  }
  async function visit(tab, theme = 'light') {
    const url = new URL(entry);
    if (tab) {
      url.search = ''; // 再次进入页面也要验证凭据可复用。
      url.searchParams.set('tab', tab);
    }
    url.searchParams.set('theme', theme);
    await call('Page.navigate', { url: url.href });
  }
  async function inspect(name, predicate, ...args) {
    const fits = await test(() => document.documentElement.scrollWidth <= innerWidth + 1);
    check(name, fits && await test(predicate, ...args));
  }
  function home(theme) {
    const nav = [...document.querySelectorAll('.nav-item')];
    const tabs = ['home', 'installed', 'memory', 'jobs', 'settings'];
    const lead = document.querySelector('.home-page .lead-action[data-action]');
    return lead && !lead.disabled && lead.getBoundingClientRect().height >= 44 &&
      document.documentElement.dataset.theme === theme &&
      !new URL(location.href).searchParams.has('t') &&
      nav.length === tabs.length &&
      nav.every((item, i) => {
        const r = item.getBoundingClientRect();
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return item.contains(hit) && item.dataset.tab === tabs[i] && (item.getAttribute('aria-current') === 'page') === (i === 0) &&
          r.width >= 40 && r.height >= 40 && r.left >= -1 && r.top >= -1 &&
          r.right <= innerWidth + 1 && r.bottom <= innerHeight + 1;
      });
  }
  async function open(tab, selector) {
    const clicked = await test(t => {
      const button = document.querySelector('.nav-item[data-tab="' + t + '"]');
      if (!button || button.disabled) return false;
      button.click();
      return true;
    }, tab);
    const active = clicked && await ready((t, s) =>
      document.querySelector('.nav-item[data-tab="' + t + '"][aria-current="page"]') &&
      document.querySelectorAll('.nav-item[aria-current="page"]').length === 1 &&
      document.querySelector(s), tab, selector);
    check('nav_' + tab, active && await test(() => document.documentElement.scrollWidth <= innerWidth + 1));
    return active;
  }
  await call('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true });
  await visit();
  if (!await ready(() => document.querySelector('.home-page'))) {
    check('home_mobile', false);
    return;
  }
  await inspect('home_mobile', home, 'light');
  await inspect('home_plain_glow', () => {
    const hero = document.querySelector('.home-hero');
    if (!hero) return false;
    const cs = getComputedStyle(hero);
    const bg = cs.backgroundColor;
    return bg !== 'rgb(9, 9, 11)' && bg !== 'rgb(23, 23, 27)' && (cs.backgroundImage || '').includes('radial-gradient');
  });
  await inspect('theme_toggle_ready', () => {
    const btn = document.querySelector('#btn-theme');
    if (!btn || btn.tagName !== 'BUTTON') return false;
    const r = btn.getBoundingClientRect();
    const label = btn.getAttribute('aria-label') || '';
    return r.height >= 44 && r.width >= 44 && /(深色|浅色)模式/.test(label) &&
      btn.getAttribute('aria-pressed') === String(document.documentElement.dataset.theme === 'dark') &&
      !!btn.querySelector('.theme-disc') && !!btn.querySelector('.theme-bite') && btn.querySelectorAll('.theme-ray').length === 8;
  });
  await ready(() => {
    const imgs = [...document.querySelectorAll('.account-avatar-img')];
    return document.querySelectorAll('.account-row').length >= 1 && imgs.length >= 1 && imgs.every(i => i.complete && i.naturalWidth > 0 && !i.hidden);
  });
  await inspect('home_accounts_aligned', () => {
    const rows = [...document.querySelectorAll('.account-row')].map(r => {
      const rr = r.getBoundingClientRect(), st = r.querySelector('.account-state')?.getBoundingClientRect(), av = r.querySelector('.account-avatar')?.getBoundingClientRect();
      return { w: rr.width, r: rr.right, stR: st ? st.right : 0, avL: av ? av.left : 0, align: getComputedStyle(r).textAlign };
    });
    if (rows.length < 1) return false;
    const spread = (xs) => Math.max(...xs) - Math.min(...xs);
    return spread(rows.map(x => x.w)) <= 1 && spread(rows.map(x => x.r)) <= 1 && spread(rows.map(x => x.stR)) <= 1 &&
      spread(rows.map(x => x.avL)) <= 1 && rows.every(x => x.align === 'left');
  });
  await inspect('brand_status_dot_visible', () => {
    const row = document.querySelector('.brand-status-row');
    const text = document.querySelector('.brand-text');
    const dot = document.querySelector('#conn-dot');
    if (!row || !text || !dot) return false;
    const rr = row.getBoundingClientRect(), tr = text.getBoundingClientRect(), dr = dot.getBoundingClientRect();
    const cs = getComputedStyle(dot);
    const haloLeft = dr.left - 3, haloRight = dr.right + 3;
    return cs.boxShadow !== 'none' && dr.width >= 6 && haloLeft >= tr.left - 0.5 && haloRight <= tr.right + 0.5 &&
      haloLeft >= rr.left - 0.5 && haloRight <= rr.right + 0.5;
  });
  await test(() => { const btn = document.querySelector('.nav-item[data-tab="installed"]'); if (!btn) return false; btn.click(); return true; });
  await ready(() => document.body.dataset.tab === 'installed' && !!document.querySelector('.installed-page'));
  await inspect('brand_home_mobile', () => {
    const b = document.querySelector('#brand-home');
    if (!b || b.getBoundingClientRect().height < 44 || !b.querySelector('.brand-logo')) return false;
    b.click();
    return document.body.dataset.tab === 'home' && !!document.querySelector('.hero-title') && !new URL(location.href).searchParams.has('tab');
  });

  const dockGlassSettled = () => {
    const dock = document.querySelector('.nav-dock');
    const st = dock ? getComputedStyle(dock) : null;
    const ind = document.querySelector('#dock-indicator');
    const active = document.querySelector('.nav-item.active');
    if (!dock || !st || !ind || !active) return false;
    const items = [...dock.querySelectorAll('.nav-item')];
    const widths = items.map((i) => i.getBoundingClientRect().width);
    const dr = dock.getBoundingClientRect(), ir = active.getBoundingClientRect(), xr = ind.getBoundingClientRect();
    const ic = active.querySelector('.nav-icon'), lb = active.querySelector('.nav-label');
    if (!ic || !lb) return false;
    const cr = ic.getBoundingClientRect(), lr = lb.getBoundingClientRect();
    const labelsHidden = items.every((i) => { const l = i.querySelector('.nav-label').getBoundingClientRect(); return l.width <= 1 && l.height <= 1; });
    return st.position === 'fixed' && parseFloat(st.borderTopLeftRadius) >= 12 && parseFloat(st.borderTopLeftRadius) <= 24 && st.backdropFilter !== 'none' &&
      Math.max(...widths) - Math.min(...widths) <= 1 && labelsHidden &&
      xr.width >= 40 && xr.width <= 54 && xr.height >= 36 && xr.height <= 46 &&
      Math.abs((xr.left + xr.width/2) - (cr.left + cr.width/2)) < 2.5 && Math.abs((xr.top + xr.height/2) - (cr.top + cr.height/2)) < 2.5 &&
      cr.width >= 20 && xr.left >= dr.left && xr.right <= dr.right && xr.top >= dr.top && xr.bottom <= dr.bottom &&
      !!document.querySelector('#dock-peek') && dr.left > 0 && dr.right < innerWidth - 1 && dr.bottom <= innerHeight;
  };
  await ready(dockGlassSettled);
  await inspect('dock_glass', dockGlassSettled);
  await inspect('icons', async () => {
    const manifestHref = document.querySelector('link[rel="manifest"]')?.href;
    const favicon = document.querySelector('link[rel~="icon"][type="image/svg+xml"]')?.href;
    const apple = document.querySelector('link[rel="apple-touch-icon"]')?.href;
    if (!manifestHref || !favicon || !apple) return false;
    const manifest = await (await fetch(manifestHref)).json();
    const start = new URL(manifest.start_url, manifestHref);
    if (start.origin !== location.origin || start.searchParams.has('t') || manifest.display !== 'standalone') return false;
    if (manifest.theme_color.toLowerCase() !== '#fafafa' || manifest.background_color.toLowerCase() !== '#fafafa') return false;
    const images = [[favicon, 0], [apple, 180]];
    for (const size of [16, 32]) {
      const link = document.querySelector('link[rel~="icon"][sizes="' + size + 'x' + size + '"]');
      if (!link) return false;
      images.push([link.href, size]);
    }
    for (const route of ['/?tab=installed', '/?tab=memory', '/?view=help']) {
      const shortcut = manifest.shortcuts.find(x => x.url === route);
      const icon = shortcut?.icons?.find(i => i.type === 'image/png' && i.sizes === '192x192');
      if (!icon) return false;
      images.push([new URL(icon.src, manifestHref).href, 192]);
    }
    for (const size of [192, 512]) {
      for (const purpose of ['any', 'maskable']) {
        const item = manifest.icons.find(icon => icon.sizes === size + 'x' + size &&
          icon.type === 'image/png' && (icon.purpose || 'any').split(/\s+/).includes(purpose));
        if (!item) return false;
        images.push([new URL(item.src, manifestHref).href, size, purpose]);
      }
    }
    const valid = await Promise.all(images.map(async ([url, size, purpose]) => {
      const asset = new URL(url);
      if (asset.origin !== location.origin || asset.searchParams.has('t')) return false;
      const image = new Image();
      image.src = url;
      await image.decode();
      if (!image.naturalWidth || image.naturalWidth !== image.naturalHeight || (size && size !== image.naturalWidth)) return false;
      if (purpose === 'maskable') {
        const canvas = document.createElement('canvas');
        canvas.width = canvas.height = size;
        const ctx = canvas.getContext('2d');
        ctx.drawImage(image, 0, 0);
        for (const x of [0, size - 1]) for (const y of [0, size - 1]) {
          if (ctx.getImageData(x, y, 1, 1).data[3] !== 255) return false;
        }
      }
      return true;
    }));
    return valid.every(Boolean);
  });

  if (await open('installed', '.plugin-card')) {
    await ready(() => { const sum = document.querySelector('.filter-options > summary'); return !!sum && getComputedStyle(sum).display === 'flex' && document.querySelectorAll('.installed-page .feature-group').length >= 2; });
    await inspect('installed_layout', () => {
      const sum = document.querySelector('.filter-options > summary');
      if (!sum) return false;
      const sr = sum.getBoundingClientRect();
      const centers = [...sum.children].map((el) => { const r = el.getBoundingClientRect(); return r.width ? r.top + r.height / 2 : null; }).filter((v) => v !== null);
      const rows = [...document.querySelectorAll('.installed-page .plugin-card')];
      const groups = document.querySelectorAll('.installed-page .feature-group');
      return sr.height >= 48 && sr.height <= 64 && centers.length >= 3 &&
        centers.every((y) => Math.abs(y - (sr.top + sr.height / 2)) < 8) &&
        groups.length >= 3 && rows.length >= 10 &&
        rows.every((row) => row.getBoundingClientRect().height <= 116) &&
        rows.every((row) => getComputedStyle(row.querySelector('.section-chip')).display === 'none');
    });
  }
  await open('jobs', '[data-action="jobs-filter"]');
  await visit('logs');
  await ready(() => document.querySelector('.log-seg-btn.active') && document.querySelector('#log-entries .log-line'));
  await inspect('logs_split_tabs', () =>
    document.querySelectorAll('.log-seg-btn').length === 2 &&
    document.querySelector('.log-seg-btn.active')?.dataset.mode === 'system' &&
    document.querySelectorAll('.log-toolbar input, .log-toolbar select').length >= 3);
  await test(() => document.querySelector('.log-seg-btn[data-mode="events"]')?.click());
  await ready(() => document.querySelector('.event-pane') && (document.querySelector('#event-entries .event-row') || document.querySelector('.event-empty')));
  await inspect('events_timeline', () =>
    document.querySelectorAll('.event-chip').length === 4 &&
    document.querySelector('#event-group') &&
    (document.querySelector('.event-empty') || document.querySelectorAll('#event-entries .event-row').length >= 1) &&
    document.querySelector('.log-seg-btn.active')?.dataset.mode === 'events');
  await open('settings', '#settings-body');
  await test(() => document.querySelector('[data-action="settings-tab"][data-stab="scopes"]')?.click());
  await ready(() => document.querySelectorAll('.scope-editor[data-kind]').length >= 2 && document.querySelectorAll('.scope-tag').length >= 1 && document.querySelectorAll('.scope-row').length >= 10);
  await inspect('scopes_structured_editor', () =>
    document.querySelectorAll('.scope-editor[data-kind]').length >= 2 &&
    document.querySelectorAll('.scope-tag').length >= 1 &&
    document.querySelectorAll('.scope-quick-btn').length === 3 &&
    document.querySelectorAll('#settings-body textarea').length === 0 &&
    document.querySelector('#settings-body').innerText.includes('功能生效范围'));
  await test(() => document.querySelector('.scope-editor[data-kind] [data-manual-focus="1"]')?.click());
  await ready(() => document.querySelector('#picker-modal.open') && !!document.querySelector('#picker-manual-id') && document.querySelectorAll('.picker-plat-btn').length === 2 && document.querySelector('#picker-list .picker-item'));
  await inspect('picker_adapter_and_list', () => {
    const modal = document.querySelector('#picker-modal').getBoundingClientRect();
    const buttons = [...document.querySelectorAll('#picker-modal button, #picker-modal input:not([type=hidden]):not([type=checkbox])')].filter(e => e.offsetParent).map(e => e.getBoundingClientRect()).filter(r => r.width > 0 && r.height > 0);
    return document.querySelector('#picker-manual') &&
      document.querySelectorAll('.picker-plat-btn').length === 2 &&
      document.querySelector('#picker-list .picker-item') &&
      document.activeElement?.id === 'picker-manual-id' &&
      modal.height <= innerHeight && Math.min(...buttons.map(r => r.width)) >= 40 && Math.min(...buttons.map(r => r.height)) >= 40;
  });
  await test(() => document.querySelector('#picker-cancel')?.click());
  if (await open('memory', '#mem-q')) {
    await ready(() => document.querySelector('.mem-welcome') && document.querySelector('#mem-group:enabled'));
    await inspect('memory_open', () =>
      document.querySelector('.mem-welcome').textContent.includes('已索引') &&
      document.querySelectorAll('#mem-group option').length >= 101);
    await test(() => {
      const input = document.querySelector('#mem-q');
      input.focus();
      input.value = '今天';
      return input.dispatchEvent(new Event('input', { bubbles: true }));
    });
    await ready(() => document.querySelector('#mem-results .mem-open'));
    await inspect('memory_search', () => {
      const cards = [...document.querySelectorAll('#mem-results .mem-card')];
      return cards.length >= 15 && document.querySelector('.mem-summary')?.textContent.includes('显示') &&
        document.querySelector('.mem-hit') && cards.every(c => c.querySelector('.mem-source')?.textContent.trim());
    });
    await test(() => document.querySelector('#mem-results .mem-open')?.click());
    await ready(() => document.querySelector('.mem-ctx-row.hit'));
    await inspect('memory_context', () => document.querySelectorAll('.mem-ctx-row').length >= 2 &&
      document.querySelectorAll('.mem-ctx-row.hit').length === 1 &&
      document.querySelector('.mem-card.open .mem-open[aria-expanded="true"]'));
  }

  await inspect('brand_new_logo', async () => {
    const iconLink = document.querySelector('link[rel~="icon"][type="image/svg+xml"]');
    const manifestLink = document.querySelector('link[rel="manifest"]');
    const sym = document.querySelector('#i-logo');
    if (!iconLink || !manifestLink || !sym) return false;
    if (!manifestLink.getAttribute('href').includes('?v=')) return false;
    const source = await (await fetch(iconLink.href)).text();
    if (!source.includes('M15.2 34.2') || !source.includes('acumen-seed') || source.includes('#7C6BFF')) return false;
    const paths = [...sym.querySelectorAll('path')].map(p => p.getAttribute('d') || '');
    const scale = Number((source.match(/scale\(([\d.]+)\)/) || [])[1] || 0);
    return paths.some(d => d.includes('M15.2 34.2')) && paths.some(d => d.includes('M34.2 21')) && paths.length >= 2 && scale > 0 && (33.6 * scale / 64) <= 0.62;
  });

  await visit('recovery');
  await ready(() => document.querySelector('#failed-section') && document.querySelector('.recovery-alert'));
  await inspect('failures_explained', () => {
    const alert = document.querySelector('.recovery-alert');
    const details = document.querySelector('details.recovery-adv');
    const failed = document.querySelectorAll('[data-action="receipt-retry"]').length;
    if (!alert || !details || details.open) return false;
    if (!failed) return alert.classList.contains('recovery-ok') || alert.querySelector('[data-action="scroll-unresolved"]');
    return alert.querySelector('[data-action="scroll-failed"]') && alert.textContent.includes('条消息发送失败') &&
      document.querySelector('button#badge-failed')?.textContent.includes('未送达') &&
      (failed === 1 || document.querySelectorAll('.fail-chip').length >= 2) &&
      document.querySelector('.receipt-quote') && document.querySelector('.receipt-tech:not([open])');
  });

  await inspect('badge_compact_pill', () => {
    const bar = document.querySelector('#topbar');
    for (const id of ['#badge-failed', '#badge-unresolved']) {
      const b = document.querySelector(id);
      if (!b || b.hidden) continue;
      const face = b.querySelector('.badge-face');
      if (!face) return false;
      const br = b.getBoundingClientRect(), fr = face.getBoundingClientRect();
      const fcs = getComputedStyle(face);
      if (Math.round(br.height) !== 44 || fr.height > 26 || fr.height < 22) return false;
      if (getComputedStyle(b).backgroundColor !== 'rgba(0, 0, 0, 0)') return false;
      if (fcs.borderRadius !== '999px' || fcs.backgroundColor === 'rgba(0, 0, 0, 0)') return false;
    }
    const kids = [...bar.children].filter(e => getComputedStyle(e).display !== 'none' && e.getBoundingClientRect().width > 0)
      .map(e => e.getBoundingClientRect()).sort((a, b) => a.left - b.left);
    return kids.every(r => r.left >= -1 && r.right <= innerWidth + 1) && kids.every((r, i) => i === 0 || r.left >= kids[i - 1].right - 1);
  });
  await inspect('failed_section_layout', () => {
    const sec = document.querySelector('#failed-section');
    const btn = sec && sec.querySelector('[data-action="dismiss-all-failed"]');
    const note = sec && sec.querySelector('.section-note');
    if (!btn || !note) return true;
    const br = btn.getBoundingClientRect(), nr = note.getBoundingClientRect();
    return nr.top >= br.bottom + 2;
  });
  await inspect('receipt_tech_details_stable', async () => {
    const tech = document.querySelector('#failed-section .receipt-tech');
    if (!tech) return true;
    tech.querySelector('summary').click();
    window.__prodTech = tech;
    await new Promise(r => setTimeout(r, 220));
    if (!tech.open) return false;
    await new Promise(r => setTimeout(r, 4800));
    return window.__prodTech && window.__prodTech.isConnected && window.__prodTech.open === true;
  });
  await inspect('tasks_preview_capped', () => document.querySelectorAll('.task-card').length <= 8);
  await inspect('delivery_badge_consistency', () => {
    const bun = document.querySelector('#badge-unresolved');
    const bf = document.querySelector('#badge-failed');
    if (!bun || bun.tagName !== 'BUTTON' || !bf || bf.tagName !== 'BUTTON') return false;
    const bunHidden = bun.hidden || !bun.textContent.trim();
    const bunErr = !bun.hidden && bun.classList.contains('err-badge');
    const sec = document.querySelector('#unresolved-section');
    const h2 = sec && sec.querySelector('h2');
    const noRawMarker = !sec || !sec.innerText.includes('__file__:');
    return (bunHidden || !bunErr) && !!h2 && noRawMarker;
  });

  await visit('available');
  await ready(() => document.querySelector('.avail-row'));
  await inspect('available_compact', () => {
    const rows = [...document.querySelectorAll('.avail-row')];
    return rows.length >= 20 && document.querySelectorAll('.avail-group').length >= 5 &&
      rows.every(row => row.getBoundingClientRect().height <= 190) &&
      document.querySelector('.library-tabs [data-to="installed"]')?.textContent.includes('已安装');
  });
  await inspect('filters', () => !document.querySelector('.filter-scroll') &&
    [...document.querySelectorAll('.filter-grid,.quick-grid')].every(g => g.scrollWidth <= g.clientWidth + 1) &&
    document.querySelectorAll('.filter-panel .filter-chip').length === 7 &&
    document.querySelector('.filter-chip[data-section="group"]') &&
    document.querySelector('.filter-chip[data-section="media"]'));

  for (const [label, route, selector] of [
    ['help', '/?view=help', '#sheet.open [data-help-search]'],
    ['installed', '/?tab=installed', '.plugin-card'],
    ['memory', '/?tab=memory', '#mem-q'],
  ]) {
    await call('Page.navigate', { url: new URL(route, entry).href });
    check('shortcut_' + label, await ready(s => document.querySelector(s), selector));
  }

  await call('Page.navigate', { url: new URL('/?plugin=oai&t=' + encodeURIComponent(entry.searchParams.get('t')), entry.origin).href });
  await ready(() => document.querySelector('#sheet')?.classList.contains('open') && !!document.querySelector('#sheet-body .cfg-locator'));
  await inspect('config_nav_locator_and_backtop', async () => {
    const body = document.querySelector('#sheet-body');
    const toolbar = body?.querySelector('.cfg-toolbar');
    const fab = document.querySelector('#sheet-backtop');
    const links = [...(body?.querySelectorAll('.cfg-locator-link') || [])];
    if (!body || !toolbar || !fab || links.length < 5) return false;
    if (getComputedStyle(toolbar).position !== 'sticky' || getComputedStyle(body.querySelector('.cfg-locator')).display === 'none') return false;
    body.scrollTop = Math.round((body.scrollHeight - body.clientHeight) * 0.5);
    await new Promise(r => setTimeout(r, 350));
    const midOk = body.scrollTop > 100 && document.querySelectorAll('.cfg-locator-link.active').length === 1 &&
      document.querySelectorAll('.cfg-section-link.active').length === 1 && fab.classList.contains('show');
    body.querySelector('.cfg-locator-top')?.click();
    await new Promise(r => setTimeout(r, 1600));
    return midOk && body.scrollTop <= 2 && !fab.classList.contains('show');
  });
  await call('Page.navigate', { url: new URL('/?tab=installed&t=' + encodeURIComponent(entry.searchParams.get('t')), entry.origin).href });
  await ready(() => document.body.dataset.tab === 'installed');
  await call('Emulation.setDeviceMetricsOverride', { width: 1280, height: 900, deviceScaleFactor: 1, mobile: false });
  await call('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] });
  await visit('home', 'dark');
  await ready(() => document.querySelector('.home-page'));
  await inspect('home_desktop', home, 'dark');
  await inspect('theme', () => {
    const expected = document.documentElement.dataset.theme === 'dark' ? '#09090b' : '#fafafa';
    return [...document.querySelectorAll('meta[name="theme-color"]')].some(tag => tag.content.toLowerCase() === expected);
  });
  await test(() => { const btn = document.querySelector('.nav-item[data-tab="installed"]'); if (!btn) return false; btn.click(); return true; });
  await ready(() => document.body.dataset.tab === 'installed' && !!document.querySelector('.installed-page'));
  await inspect('brand_home_desktop', () => {
    const side = document.querySelector('#side-brand-home');
    const top = document.querySelector('#brand-home');
    const title = document.querySelector('#topbar-title');
    if (!side || getComputedStyle(side).display === 'none' || side.getBoundingClientRect().height < 44) return false;
    if (!top || getComputedStyle(top).display !== 'none' || !title || getComputedStyle(title).opacity !== '1') return false;
    side.click();
    return document.body.dataset.tab === 'home' && !!document.querySelector('.hero-title') && title.textContent.length > 0;
  });
}

async function run() {
  const args = process.argv.slice(2);
  if (args.length && (args.length !== 2 || args[0] !== '--out')) {
    console.error('Usage: node scripts/ui_prod_check.mjs [--out report.json] < console-url.txt');
    return 2;
  }
  try {
    const entry = new URL(readFileSync(0, 'utf8').trim());
    if (!['http:', 'https:'].includes(entry.protocol) || !['127.0.0.1', '[::1]', 'localhost'].includes(entry.hostname) ||
        entry.username || entry.password || entry.pathname !== '/' || !entry.searchParams.get('t')) throw new Error();
    entry.search = '?t=' + encodeURIComponent(entry.searchParams.get('t'));
    entry.hash = '';
    const profile = mkdtempSync(join(tmpdir(), 'acumen-probe-'));
    try {
      const chrome = browser(profile, entry.origin);
      try { await probe(chrome, entry); } finally { await chrome.close(); }
    } finally {
      rmSync(profile, { recursive: true, force: true, maxRetries: 3 });
    }
  } catch {
    check('script_completed', false);
  }

  const count = Object.keys(results).length;
  const failed = Object.values(results).filter(r => !r.ok).length;
  const report = JSON.stringify({ ok: failed === 0, count, failed, results }, null, 2) + '\n';
  if (args[1]) writeFileSync(args[1], report);
  console.log(report.trimEnd());
  return failed ? 1 : 0;
}

try { process.exitCode = await run(); } catch {
  // 文件系统、浏览器和网络错误可能带有私有路径、查询参数或页面内容。
  console.error('Production UI probe failed.');
  process.exitCode = 1;
}
