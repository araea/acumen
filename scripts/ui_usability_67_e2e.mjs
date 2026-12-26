#!/usr/bin/env node
// 知微 6.7 WebUI 易用性验收（真实 Chromium，只读 + 浏览器内 /api/jobs 夹具）：
// 功能页筛选与最近使用对齐、后台任务渐进加载与对齐排版、插件配置排版、
// 页面/功能/设置分页手势切换与跟随预览、无横向溢出与零 JS 异常。
// 用法：node scripts/ui_usability_67_e2e.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outJson = process.argv[3] || '';
const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_usability_67_e2e.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9660 + (process.pid % 80);
const profile = '/data/data/com.termux/files/usr/tmp/ac670-ui-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitVersion() { for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) return await r.json(); } catch {} await sleep(80); } throw new Error('no chromium'); }
const version = await waitVersion();
const ws = new WebSocket(version.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let jsErrors = 0; const consoleErrors = [];
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.method === 'Runtime.exceptionThrown') { jsErrors++; console.error('JS_EXCEPTION', JSON.stringify(msg.params.exceptionDetails).slice(0, 320)); }
  if (msg.method === 'Runtime.consoleAPICalled' && msg.params.type === 'error') consoleErrors.push(1);
  if (msg.id && pending.has(msg.id)) { const p = pending.get(msg.id); pending.delete(msg.id); msg.error ? p.rej(new Error(JSON.stringify(msg.error))) : p.res(msg.result); }
};
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const JOBS_MOCK = `(() => {
  const jobs = [];
  const feats = ['gles','oai','video_parse','ai_news','anti_recall','welcome','stats'];
  const kinds = ['tick','command','chat','send','image','video','search'];
  const statuses = ['done','done','done','done','failed','running','queued','cancelled','expired'];
  const now = Date.now();
  for (let i = 0; i < 120; i++) {
    const st = statuses[i % statuses.length], feat = feats[i % feats.length], kind = kinds[i % kinds.length], created = now - i * 61000;
    jobs.push({ id: 'job-' + String(1000 + i), status: st, feature: feat, kind, created_at: created, started_at: st === 'queued' ? 0 : created + 20, finished_at: ['done','failed','cancelled','expired'].includes(st) ? created + 20 + (i % 5) * 37 + 80 : 0, attempts: st === 'failed' ? 3 : 1, max_attempts: 3, error: st === 'failed' ? '模型接口超时：上游服务在 30 秒内没有返回结果，已自动重试 3 次。' : '', op_key: 'op_' + i, deadline_at: created + 300000, payload: { chat: 'group:123', message: '测试载荷 ' + i }, result: st === 'done' ? { sent: true, count: i % 4 + 1 } : null });
  }
  const counts = { queued: 13, running: 1, done: 4948, failed: 7, cancelled: 2, expired: 1 };
  const orig = window.fetch;
  window.fetch = async (input, init) => {
    const u = typeof input === 'string' ? input : (input && input.url) || '';
    if (u.includes('/api/jobs')) return new Response(JSON.stringify({ jobs, summary: { counts } }), { status: 200, headers: { 'content-type': 'application/json' } });
    return orig(input, init);
  };
})()`;
await send('Page.addScriptToEvaluateOnNewDocument', { source: JOBS_MOCK }, sid);
async function ev(expression) { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 500)); return r.result.value; }
async function waitFor(expr, timeout = 12000) { const end = Date.now() + timeout; while (Date.now() < end) { try { if (await ev(expr)) return true; } catch {} await sleep(90); } return false; }
async function viewport(w, h, mobile = w < 760) { await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: 1, mobile }, sid); await send('Emulation.setTouchEmulationEnabled', { enabled: mobile, maxTouchPoints: 5 }, sid); }
const sep = url.includes('?') ? '&' : '?';
async function go(query, w = 390, h = 844, wait = 1200) {
  await viewport(w, h, w < 760);
  await send('Page.navigate', { url: url + sep + query + '&theme=light' }, sid);
  await sleep(wait);
  await waitFor("document.body.dataset.boot==='ready'");
}
async function shot(name) { if (!outDir) return; const r = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(path.join(outDir, name + '.png'), Buffer.from(r.data, 'base64')); }
const results = {};
function check(name, ok, detail = '') { const text = typeof detail === 'string' ? detail : JSON.stringify(detail); results[name] = { ok: !!ok, detail: String(text).slice(0, 900) }; if (!ok) console.error('FAIL', name, detail); }
const swipe = (dir, opts = {}) => ev(`(async () => {
  const target = document.querySelector('#content');
  const x1 = ${dir === 'left' ? 300 : 90}, x2 = ${dir === 'left' ? 90 : 300}, y = ${opts.y || 420};
  const fire = (type, x) => target.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 7, pointerType: 'touch', button: 0, buttons: type === 'pointerup' ? 0 : 1, isPrimary: true }));
  fire('pointerdown', x1);
  const steps = 8, mid = Math.round((x1 + x2) / 2);
  for (let i = 1; i <= steps; i++) { await new Promise((r) => setTimeout(r, 14)); fire('pointermove', x1 + (x2 - x1) * (i / steps)); if (i === 4) { const peek = document.querySelector('.drag-peek'); window.__peek = { show: peek.classList.contains('show'), label: peek.querySelector('.drag-peek-label').textContent, icon: peek.querySelector('use').getAttribute('href') }; } }
  ${opts.cancel ? "fire('pointercancel', x2);" : "fire('pointerup', x2);"}
  await new Promise((r) => setTimeout(r, 760));
  return window.__peek || {};
})()`);
const activeTab = () => ev("({ tab: document.body.dataset.tab, settingsTab: document.querySelector('.settings-tab[aria-selected=true]')?.dataset.stab || '', settingsLabel: document.querySelector('.settings-tab[aria-selected=true]')?.textContent || '' })");

try {
  // 1) 功能页：筛选面板与最近使用排版
  await go('tab=installed', 390, 844, 1400);
  await ev(`localStorage.setItem('acumen_recent', JSON.stringify([{ id: 'welcome', at: Date.now() }, { id: 'anti_recall', at: Date.now() - 1000 }, { id: 'oai', at: Date.now() - 2000, panel: 'oai_console' }, { id: 'ambient', at: Date.now() - 3000, target: true }]))`);
  await go('tab=installed', 390, 844, 1300);
  await waitFor("document.querySelectorAll('.recent-chip').length >= 3 && document.querySelectorAll('.plugin-card').length >= 10");
  const recent = await ev(`(() => {
    const strip = document.querySelector('.recent-strip'), chips = [...strip.querySelectorAll('.recent-chip')], list = strip.querySelector('.recent-list');
    const rects = chips.map((c) => { const r = c.getBoundingClientRect(); const d = c.querySelector('.recent-dot').getBoundingClientRect(); const n = c.querySelector('.recent-name').getBoundingClientRect(); return { x: r.x, y: r.y, w: r.width, h: r.height, dx: d.x, dy: d.y, dh: d.height, nx: n.x, ny: n.y, nh: n.height }; });
    const cols = new Set(rects.map((r) => Math.round(r.x))).size;
    const rows = [...new Set(rects.map((r) => Math.round(r.y)))];
    const ws = [...new Set(rects.map((r) => Math.round(r.w)))];
    const listRect = list.getBoundingClientRect();
    return { count: chips.length, heights: rects.map((r) => r.h), widths: rects.map((r) => r.w), cols: getComputedStyle(list).display + ':' + getComputedStyle(list).gridTemplateColumns, uniqueX: cols, rowCount: rows.length, aligned: rects.every((r) => r.nx > r.dx && Math.abs((r.dy + r.dh / 2) - (r.ny + r.nh / 2)) < 4), inside: rects.every((r) => r.x >= listRect.x - 1 && r.x + r.w <= listRect.right + 1), totalH: Math.round(strip.getBoundingClientRect().height), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('recent_strip_aligned_grid', recent.count === 4 && recent.heights.every((h) => h >= 44 && h <= 46) && recent.widths.every((w) => Math.abs(w - recent.widths[0]) <= 1) && recent.uniqueX === 2 && recent.rowCount === 2 && recent.aligned && recent.inside && recent.overflow <= 1, recent);
  await shot('installed-recent-390');
  await ev("document.querySelector('.filter-options').open = true"); await sleep(220);
  const filter = await ev(`(() => {
    const det = document.querySelector('.filter-options'), body = det.querySelector('.filter-body'), panel = document.querySelector('.filter-panel');
    const summary = det.querySelector('summary'), sr = summary.getBoundingClientRect();
    const children = [...summary.children].filter((e) => e.getBoundingClientRect().width > 0).map((e) => { const r = e.getBoundingClientRect(); return Math.abs((r.top + r.height / 2) - (sr.top + sr.height / 2)); });
    const chips = [...det.querySelectorAll('.filter-chip, .quick-chip')];
    const rows = {}; chips.forEach((c) => { const r = c.getBoundingClientRect(); const key = Math.round(r.y); (rows[key] = rows[key] || []).push({ x: r.x, w: r.width, h: r.height, t: c.textContent.trim() }); });
    const rowInfo = Object.entries(rows).map(([y, list]) => ({ y: +y, n: list.length, equal: Math.max(...list.map((x) => x.w)) - Math.min(...list.map((x) => x.w)) <= 1, left: Math.round(list[0].x), minH: Math.min(...list.map((x) => x.h)), maxH: Math.max(...list.map((x) => x.h)) }));
    const br = body.getBoundingClientRect();
    const sort = det.querySelector('#plugin-sort').getBoundingClientRect();
    const foot = det.querySelector('.filter-foot').getBoundingClientRect();
    const badge = det.querySelector('.filter-total-badge').textContent;
    const hint = det.querySelector('.filter-label small').textContent;
    return { summaryH: Math.round(sr.height), centers: Math.max(...children), bodyDisplay: getComputedStyle(body).display, rowInfo, chips: chips.length, chipH: chips.map((c) => c.getBoundingClientRect().height), inside: chips.every((c) => { const r = c.getBoundingClientRect(); return r.left >= br.left - 1 && r.right <= br.right + 1; }), sortH: Math.round(sort.height), sortInsideFoot: sort.left >= foot.left - 1 && sort.right <= foot.right + 1, footSpan: Math.round(foot.width) >= Math.round(br.width) - 26, badge, hint, panelSame: !!panel, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('filter_panel_aligned_grid', filter.summaryH >= 48 && filter.summaryH <= 64 && filter.centers < 6 && filter.bodyDisplay === 'grid' && filter.chips === 12 && filter.chipH.every((h) => h >= 44 && h <= 46) && filter.rowInfo.every((r) => r.equal && r.maxH - r.minH <= 1) && filter.inside && filter.sortH >= 44 && filter.sortInsideFoot && filter.footSpan && filter.badge.endsWith('项') && filter.hint.includes('按用途分组') && filter.overflow <= 1, filter);
  await shot('installed-filter-open-390');
  const filterFx = await ev(`(async () => {
    const det = document.querySelector('.filter-options'), panel = document.querySelector('.filter-panel'), body = det.querySelector('.filter-body');
    const chip = det.querySelector('.filter-chip[data-section=media]'); chip.click(); await new Promise((r) => setTimeout(r, 200));
    const active = chip.classList.contains('active') && chip.getAttribute('aria-pressed') === 'true';
    const hint = det.querySelector('.filter-label small').textContent, badge = det.querySelector('.filter-total-badge').textContent;
    const clear = det.querySelector('.filter-clear'); const clearShown = !clear.hidden;
    clear.click(); await new Promise((r) => setTimeout(r, 200));
    return { same: document.querySelector('.filter-panel') === panel && document.querySelector('.filter-options') === det && det.querySelector('.filter-body') === body, active, hint, badge, clearShown, restoredHint: det.querySelector('.filter-label small').textContent, clearHidden: det.querySelector('.filter-clear').hidden };
  })()`);
  check('filter_interaction_in_place', filterFx.same && filterFx.active && filterFx.hint.includes('图片与视频') && filterFx.clearShown && filterFx.clearHidden && filterFx.restoredHint.includes('按用途分组'), filterFx);

  // 2) 后台任务：对齐 + 渐进加载（替代无意义的展开全部/收起）
  await go('tab=jobs', 390, 844, 1300);
  await waitFor("document.querySelectorAll('.job-card').length === 24 && !!document.querySelector('[data-action=jobs-more]')");
  const jobs = await ev(`(() => {
    const cards = [...document.querySelectorAll('.job-card')];
    const metrics = [...document.querySelectorAll('.metric-tile')].map((e) => e.getBoundingClientRect());
    const filters = [...document.querySelectorAll('.jobs-filters .segment-btn')].map((e) => { const r = e.getBoundingClientRect(); return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height), text: e.textContent.trim(), active: e.classList.contains('active') }; });
    const titles = cards.slice(0, 6).map((c) => Math.round(c.querySelector('.job-title').getBoundingClientRect().left));
    const times = cards.slice(0, 6).map((c) => Math.round(c.querySelector('.job-time').getBoundingClientRect().right));
    const st = getComputedStyle(cards[0]);
    const summary = document.querySelector('.job-tech > summary').getBoundingClientRect();
    const c0 = cards[0].getBoundingClientRect();
    return { n: cards.length, toggleGone: !document.querySelector('[data-action=jobs-toggle]') && !document.body.innerText.includes('展开全部') && !document.body.innerText.includes('收起任务'), metricCount: metrics.length, metricCols: new Set(metrics.slice(0, 3).map((r) => Math.round(r.x))).size, metricRows: new Set(metrics.map((r) => Math.round(r.y))).size, metricEqual: Math.max(...metrics.map((r) => r.width)) - Math.min(...metrics.map((r) => r.width)) <= 1, filterCount: filters.length, filterCols: new Set(filters.map((r) => r.x)).size, filterRows: new Set(filters.map((r) => r.y)).size, filterEqual: Math.max(...filters.map((r) => r.w)) - Math.min(...filters.map((r) => r.w)) <= 1, filterH: filters.map((r) => r.h), filterActive: filters.filter((f) => f.active).map((f) => f.text), titleAligned: Math.max(...titles) - Math.min(...titles) <= 1, timeAligned: Math.max(...times) - Math.min(...times) <= 1, cardH: Math.round(c0.height), techH: Math.round(summary.height), contentVisibility: st.contentVisibility, countText: document.querySelector('[data-jobs-count]').textContent, moreText: document.querySelector('[data-action=jobs-more]').textContent, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('jobs_layout_aligned_and_no_toggle', jobs.n === 24 && jobs.toggleGone && jobs.metricCount === 6 && jobs.metricCols === 3 && jobs.metricRows === 2 && jobs.metricEqual && jobs.filterCount === 6 && jobs.filterCols === 3 && jobs.filterRows === 2 && jobs.filterEqual && jobs.filterH.every((h) => h >= 44) && jobs.filterActive[0].startsWith('全部') && jobs.titleAligned && jobs.timeAligned && jobs.cardH <= 120 && jobs.techH >= 44 && jobs.contentVisibility === 'visible' && jobs.moreText.includes('再显示 24 条') && jobs.overflow <= 1, jobs);
  await shot('jobs-list-390');
  const more = await ev(`(async () => {
    const card = document.querySelector('.job-card'); card.querySelector('.job-tech > summary').click(); await new Promise((r) => setTimeout(r, 120));
    const opened = card.querySelector('.job-tech').open;
    const metaBefore = document.querySelector('[data-jobs-count]').textContent;
    const yBefore = scrollY;
    document.querySelector('[data-action=jobs-more]').click(); await new Promise((r) => setTimeout(r, 260));
    const metaAfter = document.querySelector('[data-jobs-count]').textContent;
    const moreAfter = document.querySelector('[data-action=jobs-more]');
    return { opened, metaBefore, metaAfter, n: document.querySelectorAll('.job-card').length, yDelta: Math.abs(scrollY - yBefore), moreText: moreAfter ? moreAfter.textContent : '', techChips: card.querySelectorAll('.job-tech-body .chip').length };
  })()`);
  check('jobs_load_more_append_no_jump', more.opened && more.n === 48 && more.yDelta <= 2 && more.metaAfter.includes('显示 48 / 共 120 条') && more.moreText.includes('剩余 72 条') && more.techChips >= 4, more);
  const jobFilter = await ev(`(async () => {
    document.querySelector('[data-action=jobs-filter][data-filter=failed]').click(); await new Promise((r) => setTimeout(r, 280));
    const cards = [...document.querySelectorAll('.job-card')];
    const active = document.querySelector('.jobs-filters .segment-btn.active');
    return { n: cards.length, allFailed: cards.every((c) => c.querySelector('.job-status').textContent.includes('未成功')), active: active?.textContent || '', meta: document.querySelector('[data-jobs-count]').textContent, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('jobs_filter_failed', jobFilter.n === 13 && jobFilter.allFailed && jobFilter.active.includes('失败') && jobFilter.meta.includes('共 13 条') && jobFilter.overflow <= 1, jobFilter);
  await shot('jobs-failed-390');

  // 3) 插件配置排版（4 个代表插件 × 移动 / 桌面）
  const cfgIds = ['welcome', 'lurker', 'anti_recall', 'ai_news'];
  for (const id of cfgIds) {
    await go('plugin=' + id, 390, 844, 1500);
    await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body .cfg-toolbar')", 6000);
    await sleep(300);
    const cfg = await ev(`(() => {
      const sheet = document.querySelector('#sheet'), body = document.querySelector('#sheet-body'), br = body.getBoundingClientRect(), sr = sheet.getBoundingClientRect();
      const nav = body.querySelector('.cfg-nav'), tb = body.querySelector('.cfg-toolbar'), hero = body.querySelector('.plugin-hero');
      const nr = nav.getBoundingClientRect(), tr = tb.getBoundingClientRect();
      const heroToggle = hero.querySelector('.feature-toggle'), htR = heroToggle.getBoundingClientRect(), hSwitch = heroToggle.querySelector('.switch').getBoundingClientRect(), hText = heroToggle.querySelector('.feature-toggle-text').getBoundingClientRect();
      const master = body.querySelector('.cfg-main .feature-toggle.p-field');
      const masterRow = master ? (() => { const r = master.getBoundingClientRect(), sw = master.querySelector('.switch').getBoundingClientRect(), tx = master.querySelector('.feature-toggle-text').getBoundingClientRect(); return { dir: getComputedStyle(master).flexDirection, right: sw.left > tx.right - 1 && sw.right <= r.right + 1, centerGap: Math.abs((sw.top + sw.height / 2) - (tx.top + tx.height / 2)) }; })() : null;
      const nestedBool = body.querySelector('.p-subbox .p-field.p-bool-row');
      const nestedRow = nestedBool ? (() => { const r = nestedBool.getBoundingClientRect(), sw = nestedBool.querySelector('.switch').getBoundingClientRect(), tx = nestedBool.firstElementChild.getBoundingClientRect(); return { dir: getComputedStyle(nestedBool).flexDirection, right: sw.left >= tx.right && sw.right <= r.right + 1, centerGap: Math.abs((sw.top + sw.height / 2) - (tx.top + tx.height / 2)) }; })() : null;
      const resets = [...body.querySelectorAll('.p-reset')].filter((b) => getComputedStyle(b).display !== 'none').length;
      const dirty = body.querySelectorAll('.p-dirty').length;
      const fields = [...body.querySelectorAll('.p-field')].filter((f) => { const r = f.getBoundingClientRect(); return r.width > 0 && r.height > 0 && !f.hidden; });
      const outOfBounds = fields.filter((f) => { const r = f.getBoundingClientRect(); return r.left < br.left - 2 || r.right > br.right + 2; }).length;
      const tplTextareas = [...body.querySelectorAll('.p-tpl-card textarea')].slice(0, 3).map((t) => ({ h: Math.round(t.getBoundingClientRect().height), sh: t.scrollHeight, ch: t.clientHeight }));
      const savebar = document.querySelector('#sheet-savebar');
      return { open: sheet.classList.contains('open'), bodyOverflow: body.scrollWidth - body.clientWidth, pageOverflow: document.documentElement.scrollWidth - innerWidth, heroH: Math.round(hero.getBoundingClientRect().height), heroToggleRow: getComputedStyle(heroToggle).flexDirection === 'row' && hSwitch.left > hText.right - 1 && Math.abs((hSwitch.top + hSwitch.height/2) - (hText.top + hText.height/2)) < 6, navStatic: getComputedStyle(nav).position === 'static', navToolbarGap: Math.round(tr.top - nr.bottom), toolbarSticky: getComputedStyle(tb).position === 'sticky', masterRow, nestedRow, resets, dirty, outOfBounds, tplTextareas, fields: fields.length, savebarH: savebar && !savebar.hidden ? Math.round(savebar.getBoundingClientRect().height) : 0 };
    })()`);
    check('config_' + id + '_mobile_layout', cfg.open && cfg.bodyOverflow <= 1 && cfg.pageOverflow <= 1 && cfg.navStatic && cfg.navToolbarGap >= 0 && cfg.toolbarSticky && cfg.heroToggleRow && (!cfg.masterRow || (cfg.masterRow.dir === 'row' && cfg.masterRow.right && cfg.masterRow.centerGap < 14)) && (!cfg.nestedRow || (cfg.nestedRow.dir === 'row' && cfg.nestedRow.right)) && cfg.resets === 0 && cfg.dirty === 0 && cfg.outOfBounds === 0 && cfg.tplTextareas.every((t) => t.h >= 60 && t.h <= 210) && cfg.savebarH <= 64, cfg);
    const pin = await ev(`(async () => { const body = document.querySelector('#sheet-body'), tb = body.querySelector('.cfg-toolbar'); body.scrollTop = Math.min(body.scrollHeight - body.clientHeight, 700); await new Promise((r) => setTimeout(r, 260)); const br = body.getBoundingClientRect(), tr = tb.getBoundingClientRect(); const hit = document.elementFromPoint(tr.left + tr.width / 2, tr.top + tr.height / 2); return { gap: Math.round(tr.top - br.top), hit: !!(hit && hit.closest('.cfg-toolbar')), scrolled: body.scrollTop > 100 }; })()`);
    check('config_' + id + '_toolbar_pins', pin.scrolled && Math.abs(pin.gap) <= 2 && pin.hit, pin);
    if (id === 'welcome' || id === 'lurker') await shot('config-' + id + '-390');
  }
  // 桌面双列与嵌套对象
  await go('plugin=lurker', 1280, 900, 1500);
  await waitFor("document.querySelector('#sheet').classList.contains('open') && !!document.querySelector('#sheet-body .cfg-fields')", 6000);
  await sleep(300);
  const desk = await ev(`(() => {
    const body = document.querySelector('#sheet-body'), fields = body.querySelector('.cfg-fields');
    const top = [...fields.children].filter((f) => { const r = f.getBoundingClientRect(); return r.width > 0 && !f.hidden; }).slice(0, 3).map((f) => { const r = f.getBoundingClientRect(); return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), cls: f.className }; });
    const sub = body.querySelector('.p-subbox');
    const subCols = sub ? getComputedStyle(sub).gridTemplateColumns.split(' ').length : 0;
    const rail = body.querySelector('.cfg-rail');
    return { cols: getComputedStyle(fields).gridTemplateColumns.split(' ').length, firstTwoSameRow: top.length >= 2 && Math.abs(top[0].y - top[1].y) <= 2 && top[0].x !== top[1].x, wideFull: top.filter((f) => f.cls.includes('is-wide')).every((f) => f.w > 500), subCols, railVisible: rail ? getComputedStyle(rail).display !== 'none' && rail.getBoundingClientRect().width > 120 : false, overflow: document.documentElement.scrollWidth - innerWidth, bodyOverflow: body.scrollWidth - body.clientWidth };
  })()`);
  check('config_desktop_two_column_workbench', desk.cols === 2 && desk.firstTwoSameRow && desk.subCols === 2 && desk.railVisible && desk.overflow <= 1 && desk.bodyOverflow <= 1, desk);
  await shot('config-lurker-1280');

  // 4) 手势：功能页 / 主页面 / 设置四分区
  await go('tab=installed', 390, 844, 1300);
  await waitFor("document.querySelectorAll('.plugin-card').length >= 3 && document.querySelector('.filter-options')");
  const g1 = await swipe('left');
  const s1 = await activeTab();
  const g2 = await swipe('right');
  const s2 = await activeTab();
  check('gesture_installed_available_and_home', g1.show && g1.label === '发现新功能' && g1.icon === '#i-compass' && s1.tab === 'available' && g2.show && g2.label === '已安装' && g2.icon === '#i-grid' && s2.tab === 'installed', { g1, s1, g2, s2 });
  const g3 = await swipe('right');
  const s3 = await activeTab();
  check('gesture_installed_right_to_home', g3.show && g3.label === '首页' && s3.tab === 'home', { g3, s3 });
  await go('tab=installed', 390, 844, 1300);
  const g4 = await swipe('left');
  const g5 = await swipe('left');
  const s5 = await activeTab();
  const g6 = await swipe('right');
  const s6 = await activeTab();
  check('gesture_available_edges_cycle', g4.label === '发现新功能' && g5.show && g5.label === '记忆' && g5.icon === '#i-history' && s5.tab === 'memory' && g6.label === '发现新功能' && s6.tab === 'available', { g4, g5, s5, g6, s6 });
  await go('tab=settings', 390, 844, 1300);
  const st0 = await activeTab();
  const gt1 = await swipe('left'); const st1 = await activeTab();
  const gt2 = await swipe('left'); const st2 = await activeTab();
  const gt3 = await swipe('left'); const st3 = await activeTab();
  const gt4 = await swipe('left'); const st4 = await activeTab();
  check('gesture_settings_four_tabs_then_home', st0.settingsTab === 'general' && gt1.label === '账号' && st1.settingsTab === 'connections' && gt2.label === '范围' && st2.settingsTab === 'scopes' && gt3.label === '维护' && st3.settingsTab === 'system' && gt4.label === '首页' && st4.tab === 'home', { st0, gt1, st1, gt2, st2, gt3, st3, gt4, st4 });
  await go('tab=settings', 390, 844, 1300);
  const gt5 = await swipe('right'); const st5 = await activeTab();
  check('gesture_settings_general_right_to_jobs', gt5.show && gt5.label === '后台任务' && st5.tab === 'jobs', { gt5, st5 });
  await go('tab=settings', 390, 844, 1300);
  const cancel = await swipe('left', { cancel: true });
  const stCancel = await activeTab();
  const transformCleared = await ev("getComputedStyle(document.querySelector('#content .page')).transform");
  check('gesture_cancel_reverts', cancel.show && stCancel.tab === 'settings' && stCancel.settingsTab === 'general' && (transformCleared === 'none' || transformCleared === 'matrix(1, 0, 0, 1, 0, 0)'), { cancel, stCancel, transformCleared });
  await ev("document.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', altKey: true, bubbles: true, cancelable: true }))"); await sleep(500);
  const kb = await activeTab();
  check('gesture_keyboard_alt_arrow_tabs', kb.tab === 'settings' && kb.settingsTab === 'connections', kb);
  await shot('settings-connections-390');

  check('zero_js_errors', jsErrors === 0 && consoleErrors.length === 0, { jsErrors, consoleErrors: consoleErrors.length });
} catch (e) {
  check('script_completed', false, (e && e.stack) || String(e));
} finally {
  const failed = Object.entries(results).filter(([, v]) => !v.ok).map(([k]) => k);
  const payload = { ok: failed.length === 0, count: Object.keys(results).length, failed, results };
  if (outJson) fs.writeFileSync(outJson, JSON.stringify(payload, null, 2) + '\n');
  console.log(JSON.stringify({ ok: payload.ok, count: payload.count, failed }));
  try { ws.close(); } catch {}
  try { chrome.kill(); } catch {}
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
  process.exit(failed.length ? 1 : 0);
}
