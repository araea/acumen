#!/usr/bin/env node
// 知微 12.7.0 WebUI 交互回归（真实 Chromium / CDP，离屏运行）：
//  · 功能筛选重命名（聊天玩法/群务管理/AI 与模型…）与 GLES 归入资讯与提醒
//  · GLES 配置页「面板」卡片状态标签/说明不再被裁切，并可打开资源面板
//  · 点歌 ↔ 视频解析 B 站 Cookie 双向联动按钮（拉取/推送）与密钥不回显
//  · OAI 供应商管理：预置添加、保存即拉取模型、不回显密钥、编辑保留密钥、测试、移除
//  · 桌面与 390px 移动端无横向溢出、关键状态零对比度违规、零 JS 异常
// 用法：node scripts/ui_v13_e2e.mjs --url-file <file> | --url <url> [--out <json>]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const argv = process.argv.slice(2);
let urlArg = '', urlFile = '', outFile = '';
for (let i = 0; i < argv.length; i++) {
  const a = argv[i];
  if (a === '--url') urlArg = argv[++i] || '';
  else if (a === '--url-file') urlFile = argv[++i] || '';
  else if (a === '--out') outFile = argv[++i] || '';
  else if (a === '--help' || a === '-h') { console.log('usage: ui_v13_e2e.mjs --url-file <file> | --url <url> [--out <json>]'); process.exit(0); }
}
let url = urlArg;
if (!url && urlFile) { try { url = fs.readFileSync(urlFile, 'utf8').trim(); } catch {} }
if (!url && !process.stdin.isTTY) { try { url = fs.readFileSync(0, 'utf8').trim(); } catch {} }
if (!url || !/^https?:\/\//i.test(url)) { console.error('missing or invalid console url'); process.exit(2); }
const baseUrl = new URL(url);
const origin = baseUrl.origin;
const token = baseUrl.searchParams.get('t') || '';
const providerBase = process.env.UI_V13_PROVIDER_BASE || '';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const profile = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), 'v13-e2e-'));
const port = 9300 + (process.pid % 400);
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
  ws = new WebSocket(version.webSocketDebuggerUrl); ws.onopen = res; ws.onerror = rej;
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
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
const { sessionId: sid } = await send('Target.attachToTarget', { targetId, flatten: true });
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
await send('Security.setIgnoreCertificateErrors', { ignore: true }, sid).catch(() => {});

async function ev(expression) {
  try {
    const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true, timeout: 20000 }, sid);
    if (r.exceptionDetails) return undefined;
    return r.result && r.result.value;
  } catch { return undefined; }
}
async function waitFor(expr, timeout = 9000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) { if (await ev(expr)) return true; await sleep(35); }
  return false;
}
async function api(pathname, body) {
  const u = origin + pathname + (pathname.includes('?') ? '&' : '?') + 't=' + encodeURIComponent(token);
  const r = await fetch(u, { method: body === undefined ? 'GET' : 'POST', headers: body === undefined ? {} : { 'content-type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  return r.json();
}
async function viewport(w, h, mobile, theme = 'light') {
  await send('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: mobile ? 2 : 1, mobile: !!mobile }, sid);
  await send('Emulation.setTouchEmulationEnabled', { enabled: !!mobile, maxTouchPoints: 5 }, sid).catch(() => {});
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme === 'dark' ? 'dark' : 'light' }] }, sid).catch(() => {});
}
async function nav(tab, opts = {}) {
  const { theme = 'light', w = 1280, h = 860, mobile = false, waitExpr = '', settle = 320 } = opts;
  await viewport(w, h, mobile, theme);
  await ev("document.body && document.body.dataset.boot ? (document.body.dataset.boot = 'stale') : null");
  const u = new URL(baseUrl.toString());
  if (tab) u.searchParams.set('tab', tab); else u.searchParams.delete('tab');
  u.searchParams.set('theme', theme);
  const t0 = Date.now();
  await send('Page.navigate', { url: u.toString() }, sid);
  const ready = await waitFor("document.body && document.body.dataset.boot === 'ready'", 12000);
  if (waitExpr) await waitFor(waitExpr, 9000);
  await sleep(settle);
  return { ready, ms: Date.now() - t0 };
}
const SETTER = `const __set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set; const __input = (el, val) => { __set.call(el, val); el.dispatchEvent(new Event('input', { bubbles: true })); };`;
async function clickText(scope, text, sel = 'button') {
  return ev(`(() => { const root = document.querySelector(${JSON.stringify(scope)}) || document; const el = [...root.querySelectorAll(${JSON.stringify(sel)})].find((x) => (x.textContent || '').includes(${JSON.stringify(text)})); if (!el) return false; el.click(); return true; })()`);
}
async function clickRow(name) {
  return ev(`(() => { const rows = [...document.querySelectorAll('.plugin-row')]; const r = rows.find((x) => (x.textContent || '').includes(${JSON.stringify(name)})); if (!r) return false; (r.querySelector('.row-main') || r).click(); return true; })()`);
}
async function closeSheet() {
  await ev(`(() => { const b = [...document.querySelectorAll('.sheet .sheet-head-actions .icon-btn')].reverse().find((x) => /关闭/.test(x.getAttribute('aria-label') || '')); if (b) b.click(); else document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })); })()`);
  await waitFor("!document.querySelector('.sheet')", 2500);
  await sleep(120);
}
const CLIP_EXPR = `(() => {
  const out = { ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth, clips: [] };
  for (const el of document.querySelectorAll('.sheet *, .oai-page *')) {
    if (!el.offsetParent && getComputedStyle(el).position !== 'fixed') continue;
    const cs = getComputedStyle(el);
    if (!['hidden', 'clip', 'auto', 'scroll'].includes(cs.overflow) && !['hidden', 'clip'].includes(cs.overflowY)) continue;
    if (el.matches('.oai-msgs, .oai-model-chips, .sheet-body, .cfg-staged, .textarea, .input, pre, .mono-block, .diff-list, .diff-code, .kv-folds')) continue;
    if (el.scrollHeight > el.clientHeight + 2 && !el.matches('.sheet-body, .oai-msgs')) {
      const txt = (el.innerText || '').trim();
      if (txt.length > 1 && el.clientHeight > 0 && cs.webkitLineClamp !== 'none' && !el.matches('textarea, input, select, .row-sub:not(.two), .cf-desc.clamp3')) out.clips.push({ cls: String(el.className || '').slice(0, 60), sh: el.scrollHeight, ch: el.clientHeight });
    }
    if (el.scrollWidth > el.clientWidth + 2 && cs.whiteSpace === 'nowrap' && el.clientWidth > 0 && !el.matches('input, select, textarea')) {
      const txt = (el.innerText || '').trim();
      if (txt.length > 1) out.clips.push({ cls: String(el.className || '').slice(0, 60), sw: el.scrollWidth, cw: el.clientWidth, txt: txt.slice(0, 24) });
    }
  }
  return out;
})()`;
const CONTRAST_EXPR = `(() => {
  const parse = (c) => { const m = String(c || '').match(/rgba?\\(([^)]+)\\)/); if (!m) return null; const p = m[1].split(/[ ,\\/]+/).filter(Boolean).map(Number); if (p.length < 3 || p.some((x) => Number.isNaN(x))) return null; return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; };
  const lum = (rgb) => { const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]); };
  const ratio = (a, b) => { const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); };
  const blend = (fg, bg) => [fg[0] * fg[3] + bg[0] * (1 - fg[3]), fg[1] * fg[3] + bg[1] * (1 - fg[3]), fg[2] * fg[3] + bg[2] * (1 - fg[3]), 1];
  const fallback = document.documentElement.dataset.theme === 'dark' ? [10, 11, 12] : [244, 244, 242];
  const bgOf = (el) => { const layers = []; let n = el; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); const c = parse(cs.backgroundColor); if (c && c[3] > 0.004) { layers.push(c); if (c[3] >= 0.996) break; } n = n.parentElement; } let out = fallback; for (let i = layers.length - 1; i >= 0; i--) out = blend(layers[i], out); return out; };
  let checked = 0, bad = 0, min = 99;
  for (const el of document.querySelectorAll('body *')) {
    if (el.closest('svg, script, style, noscript, template, [hidden], .sr-only, .skip-link, [aria-hidden="true"], button:disabled, input:disabled, select:disabled, textarea:disabled, [aria-disabled="true"], .btn:disabled')) continue;
    let has = false; for (const n of el.childNodes) if (n.nodeType === 3 && /[^\\s\\u200b]/.test(n.nodeValue || '')) { has = true; break; }
    if (!has) continue;
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) < 0.05) continue;
    const r = el.getBoundingClientRect(); if (r.width < 2 || r.height < 2) continue;
    let fg = parse(cs.color); if (!fg) continue;
    if (cs.webkitTextFillColor && String(cs.webkitTextFillColor).includes('rgba(0, 0, 0, 0)')) continue;
    const fs = parseFloat(cs.fontSize) || 14; const fw = Number(cs.fontWeight) || 400;
    const bg = bgOf(el); if (fg[3] < 0.996) fg = blend(fg, bg);
    const cr = ratio(fg, bg); const need = (fs >= 24 || (fs >= 18.66 && fw >= 700)) ? 3 : 4.5;
    checked++; if (cr < min) min = cr; if (cr + 0.02 < need) bad++;
  }
  return { checked, bad, min: +min.toFixed(2) };
})()`;

const results = {};
const check = (name, ok, detail) => { results[name] = { ok: !!ok, detail: detail === undefined ? undefined : detail }; return !!ok; };
const timings = {};

async function run() {
  /* ---------- 1. 功能筛选标签与 GLES 归类（桌面） ---------- */
  const navInstalled = await nav('installed', { waitExpr: "document.querySelectorAll('.plugin-row').length >= 3" });
  timings.installedReadyMs = navInstalled.ms;
  const labels = await ev(`[...document.querySelectorAll('.section-chip .sec-name')].map((x) => (x.textContent || '').trim())`);
  check('filters.labels_redesigned', Array.isArray(labels) && labels.includes('AI 与模型') && labels.includes('聊天玩法') && labels.includes('图片与视频') && labels.includes('资讯与提醒') && !labels.some((x) => /群聊互动/.test(x)), labels);
  const filterMs = await ev(`(async () => {
    const chip = [...document.querySelectorAll('.section-chip')].find((x) => (x.textContent || '').includes('资讯与提醒'));
    if (!chip) return -1;
    const t = performance.now(); chip.click();
    for (let i = 0; i < 120; i++) { await new Promise((r) => requestAnimationFrame(r)); if (document.querySelectorAll('.plugin-row').length <= 4) break; }
    return +(performance.now() - t).toFixed(2);
  })()`);
  timings.filterClickMs = filterMs;
  const glesInFeed = await ev(`(() => { const rows = [...document.querySelectorAll('.plugin-row')]; const g = rows.find((x) => /GLES/.test(x.textContent || '')); const oai = rows.find((x) => /OAI/.test(x.textContent || '')); return { names: rows.map((x) => (x.textContent || '').trim().slice(0, 24)), gles: !!g, tone: g ? !!g.querySelector('.tone-feed') : false, oai: !!oai }; })()`);
  check('filters.gles_under_feed', glesInFeed && glesInFeed.gles && glesInFeed.tone && !glesInFeed.oai, glesInFeed);

  /* ---------- 2. GLES 配置页与面板卡片 ---------- */
  const openedGles = await clickRow('GLES');
  const glesSheet = openedGles && await waitFor("document.querySelector('.sheet .card-title') && /GLES/.test(document.querySelector('.sheet .card-title').textContent || '')", 4000);
  const configCard = await ev(`(() => { const c = [...document.querySelectorAll('.sheet-body .card')].find((x) => /配置与运行都在/.test(x.textContent || '')); if (!c) return null; const p = c.querySelector('.cf-desc'); return { text: c.innerText, title: (c.querySelector('.card-title') || {}).textContent || '', descClip: p ? p.scrollHeight > p.clientHeight + 1 : true, btn: [...c.querySelectorAll('button')].some((b) => /打开 GLES 推送台/.test(b.textContent || '')) }; })()`);
  check('gles.config_card_readable', glesSheet && configCard && /配置与运行都在「GLES 推送台」/.test(configCard.title) && !configCard.descClip && configCard.btn, configCard);
  const clickedPanelTab = await clickText('.sheet-tabs', '面板', '.seg-item');
  await sleep(220);
  const panelCard = await ev(`(() => { const c = document.querySelector('.panel-card'); if (!c) return null; const chip = [...c.querySelectorAll('.chip, [class*="chip"]')].find((x) => /配置与运行都在这里/.test(x.textContent || '')); const desc = c.querySelector('.row-sub.two'); const btn = c.querySelector('.btn'); const cr = c.getBoundingClientRect(), br = btn ? btn.getBoundingClientRect() : null; return { text: c.innerText, chipFound: !!chip, chipClip: chip ? (chip.scrollWidth > chip.clientWidth + 1 || chip.scrollHeight > chip.clientHeight + 1) : true, chipW: chip ? [chip.scrollWidth, chip.clientWidth] : null, descClip: desc ? desc.scrollHeight > desc.clientHeight + 1 : true, btnInside: !!br && br.left >= cr.left && br.right <= cr.right + 0.5 && br.bottom <= cr.bottom + 0.5, cardH: cr.height, btnH: br ? br.height : 0 }; })()`);
  check('gles.panel_card_chip_and_desc_not_clipped', clickedPanelTab && panelCard && panelCard.chipFound && !panelCard.chipClip && !panelCard.descClip && panelCard.btnInside, panelCard);
  const openedPanel = panelCard && await clickText('.panel-card', '打开', 'button');
  const panelSheet = openedPanel && await waitFor("!!document.querySelector('.sheet.resource .panel-frame')", 5000);
  const panelSub = await ev(`(() => { const s = document.querySelector('.sheet-sub'); if (!s) return null; return { text: s.textContent, clip: s.scrollWidth > s.clientWidth + 1 || s.scrollHeight > s.clientHeight + 1 }; })()`);
  check('gles.resource_panel_opens_with_full_status', panelSheet && panelSub && /配置与运行都在这里/.test(panelSub.text) && !panelSub.clip, panelSub);
  await closeSheet();

  /* ---------- 3. 点歌 ↔ 视频解析 Cookie 双向联动 ---------- */
  await nav('installed', { waitExpr: "document.querySelectorAll('.plugin-row').length >= 3" });
  await clickRow('点歌');
  await waitFor("!!document.querySelector('.sheet .cf-field')", 5000);
  await waitFor("!!document.querySelector('.sheet .cf-sync')", 3000);
  const songSync = await ev(`(() => { const fields = [...document.querySelectorAll('.sheet .cf-field')]; const f = fields.find((x) => /B 站登录 Cookie/.test((x.querySelector('.cf-label') || {}).textContent || '')); if (!f) return null; const sync = f.querySelector('.cf-sync'); if (!sync) return { found: false }; return { found: true, text: sync.innerText, buttons: [...sync.querySelectorAll('button')].map((b) => (b.textContent || '').trim()), status: (sync.querySelector('.cf-sync-status') || {}).textContent || '' }; })()`);
  check('sync.song_button_present', songSync && songSync.found && songSync.buttons.some((x) => /从视频解析同步/.test(x)) && /已配置/.test(songSync.status), songSync);
  const pulled = songSync && await clickText('.sheet .cf-field .cf-sync', '从视频解析同步', 'button');
  let songSaved = false;
  for (let i = 0; i < 80; i++) { const st = await api('/api/state'); const song = (st.plugins || []).find((p) => p.id === 'song'); const vp = (st.plugins || []).find((p) => p.id === 'video_parse'); if (song && vp && song.features[0].config.bilibili_cookie === '********' && vp.features[0].config.cookie === '********') { songSaved = true; break; } await sleep(80); }
  const songDomLeak = await ev(`/ui-sync-secret/.test(document.body.innerText || '')`);
  check('sync.song_pull_saves_without_leak', pulled && songSaved && !songDomLeak, { pulled, songSaved, songDomLeak });
  await closeSheet();
  // 清空视频解析 Cookie，再打开点歌：应出现「同步到视频解析」推送按钮
  await api('/api/plugins/video_parse/config', { config: { cookie: '' } });
  await nav('installed', { waitExpr: "document.querySelectorAll('.plugin-row').length >= 3" });
  await clickRow('点歌');
  await waitFor("!!document.querySelector('.sheet .cf-sync')", 4000);
  const pushSync = await ev(`(() => { const f = [...document.querySelectorAll('.sheet .cf-field')].find((x) => /B 站登录 Cookie/.test((x.querySelector('.cf-label') || {}).textContent || '')); const sync = f && f.querySelector('.cf-sync'); return sync ? { buttons: [...sync.querySelectorAll('button')].map((b) => (b.textContent || '').trim()), status: (sync.querySelector('.cf-sync-status') || {}).textContent || '' } : null; })()`);
  check('sync.song_push_button_when_peer_empty', pushSync && pushSync.buttons.some((x) => /同步到视频解析/.test(x)) && /没有配置/.test(pushSync.status), pushSync);
  const pushed = pushSync && await clickText('.sheet .cf-field .cf-sync', '同步到视频解析', 'button');
  let vpSaved = false;
  for (let i = 0; i < 80; i++) { const st = await api('/api/state'); const vp = (st.plugins || []).find((p) => p.id === 'video_parse'); if (vp && vp.features[0].config.cookie === '********') { vpSaved = true; break; } await sleep(80); }
  check('sync.song_push_saves_to_video_parse', pushed && vpSaved, { pushed, vpSaved });
  await closeSheet();
  // 视频解析配置页也能看到反向同步按钮
  await nav('installed', { waitExpr: "document.querySelectorAll('.plugin-row').length >= 3" });
  await clickRow('视频解析');
  await waitFor("!!document.querySelector('.sheet .cf-sync')", 4000);
  const vpSync = await ev(`(() => { const f = [...document.querySelectorAll('.sheet .cf-field')].find((x) => /B 站 Cookie/.test((x.querySelector('.cf-label') || {}).textContent || '')); const sync = f && f.querySelector('.cf-sync'); return sync ? { buttons: [...sync.querySelectorAll('button')].map((b) => (b.textContent || '').trim()), status: (sync.querySelector('.cf-sync-status') || '').textContent || '' } : null; })()`);
  check('sync.video_parse_bidirectional_buttons', vpSync && vpSync.buttons.some((x) => /从点歌同步/.test(x)) && vpSync.buttons.some((x) => /同步到点歌/.test(x)), vpSync);
  await closeSheet();

  /* ---------- 4. OAI 供应商管理（桌面） ---------- */
  const navOai = await nav('oai', { waitExpr: "document.querySelector('.oai-page') && document.querySelectorAll('.oai-provider-card').length >= 1" });
  timings.oaiReadyMs = navOai.ms;
  const oaiInitial = await ev(`(() => { const page = document.querySelector('.oai-page'); const def = page && page.querySelector('.oai-default-row'); const cards = [...document.querySelectorAll('.oai-provider-card')]; return { title: (document.querySelector('.page-title') || {}).textContent || '', hasDefault: !!def, cards: cards.map((c) => ({ text: c.innerText.slice(0, 120), buttons: [...c.querySelectorAll('button')].map((b) => (b.textContent || '').trim()) })), hasAdd: [...document.querySelectorAll('button')].some((b) => /添加供应商/.test(b.textContent || '')), ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth }; })()`);
  check('oai.providers_page_has_manager_controls', oaiInitial && /AI 供应商与房间/.test(oaiInitial.title) && oaiInitial.hasDefault && oaiInitial.hasAdd && oaiInitial.cards.length >= 1 && oaiInitial.cards.every((c) => c.buttons.includes('编辑') && c.buttons.includes('移除') && c.buttons.includes('测试')), oaiInitial);
  const contrastOai = await ev(CONTRAST_EXPR);
  check('oai.providers_page_contrast', contrastOai && contrastOai.checked > 20 && contrastOai.bad === 0, contrastOai);
  const openedEditor = await clickText('.oai-page', '添加供应商');
  await waitFor("!!document.querySelector('.oai-provider-editor')", 2500);
  const presetCount = await ev(`document.querySelectorAll('.oai-preset-row .chip-btn').length`);
  const filled = await ev(`(async () => {
    ${SETTER}
    const ed = document.querySelector('.oai-provider-editor'); if (!ed) return false;
    const inputs = [...ed.querySelectorAll('input')];
    const name = inputs.find((x) => (x.placeholder || '').includes('deepseek'));
    const base = inputs.find((x) => (x.placeholder || '').startsWith('http'));
    const key = inputs.find((x) => x.type === 'password');
    if (!name || !base || !key) return false;
    __input(name, 'uix'); __input(base, ${JSON.stringify(providerBase)}); __input(key, 'sk-ui-secret');
    await new Promise((r) => setTimeout(r, 40));
    return true;
  })()`);
  const savedUi = filled && await clickText('.oai-provider-editor', '保存并拉取模型');
  let uiProv = null;
  for (let i = 0; i < 100; i++) { const pv = await api('/api/plugins/oai/panel/oai_console'); const pd = pv.data || {}; uiProv = (pd.providers || []).find((p) => p.name === 'uix'); if (uiProv) break; await sleep(80); }
  const uiCard = await waitFor("[...document.querySelectorAll('.oai-provider-card')].some((c) => /uix/.test(c.textContent || ''))", 5000);
  const uiDom = await ev(`(() => { const c = [...document.querySelectorAll('.oai-provider-card')].find((x) => /uix/.test(x.textContent || '')); return { text: c ? c.innerText.slice(0, 300) : '', chips: c ? c.querySelectorAll('.oai-model-chip').length : 0, leak: /sk-ui-secret/.test(document.body.innerText || '') }; })()`);
  check('oai.provider_added_and_models_fetched', openedEditor && presetCount >= 6 && savedUi && uiProv && uiProv.key_set && uiProv.models_count >= 1 && uiCard && uiDom.chips >= 1 && !uiDom.leak, { openedEditor, presetCount, filled, savedUi, uiProv, uiDom, contrastOai });
  const clickedModelChip = await ev(`(() => { const c = [...document.querySelectorAll('.oai-provider-card')].find((x) => /uix/.test(x.textContent || '')); const chip = c && c.querySelector('.oai-model-chip'); if (!chip) return false; chip.click(); return true; })()`);
  let defaultOk = false;
  for (let i = 0; i < 80; i++) { const pv = await api('/api/plugins/oai/panel/oai_console'); if ((pv.data || {}).effective_default_model && /^uix\//.test(pv.data.effective_default_model)) { defaultOk = true; break; } await sleep(80); }
  check('oai.model_chip_sets_default_model', clickedModelChip && defaultOk, { clickedModelChip, defaultOk });
  await waitFor("[...document.querySelectorAll('.oai-provider-card')].some((c) => /uix/.test(c.textContent || '') && [...c.querySelectorAll('button')].some((b) => (b.textContent || '').trim() === '编辑' && !b.disabled))", 5000);
  const editClicked = await ev(`(() => { const c = [...document.querySelectorAll('.oai-provider-card')].find((x) => /uix/.test(x.textContent || '')); const b = c && [...c.querySelectorAll('button')].find((x) => (x.textContent || '').trim() === '编辑'); if (!b || b.disabled) return false; b.click(); return true; })()`);
  await waitFor("!!document.querySelector('.oai-provider-editor')", 2500);
  const editPlaceholder = await ev(`(() => { const k = document.querySelector('.oai-provider-editor input[type="password"]'); return k ? { val: k.value, ph: k.placeholder } : null; })()`);
  const savedNoKey = editClicked && await clickText('.oai-provider-editor', '仅保存');
  await waitFor("!document.querySelector('.oai-provider-editor')", 4000);
  await waitFor("[...document.querySelectorAll('.oai-provider-card')].some((c) => /uix/.test(c.textContent || '') && [...c.querySelectorAll('button')].some((b) => (b.textContent || '').trim() === '测试' && !b.disabled))", 5000);
  const tested = await ev(`(() => { const c = [...document.querySelectorAll('.oai-provider-card')].find((x) => /uix/.test(x.textContent || '')); const b = c && [...c.querySelectorAll('button')].find((x) => (x.textContent || '').trim() === '测试'); if (!b || b.disabled) return false; b.click(); return true; })()`);
  let pingOk = false;
  for (let i = 0; i < 80; i++) { const txt = await ev(`(document.querySelector('.oai-page') || {}).innerText || ''`); if (/最近检测结果/.test(txt) && /正常/.test(txt) && /uix/.test(txt)) { pingOk = true; break; } await sleep(80); }
  check('oai.provider_edit_preserves_key_and_ping_ok', editClicked && editPlaceholder && editPlaceholder.val === '' && /已保存/.test(editPlaceholder.ph) && savedNoKey && tested && pingOk, { editPlaceholder, savedNoKey, tested, pingOk });
  const deleteClicked = await ev(`(() => { const c = [...document.querySelectorAll('.oai-provider-card')].find((x) => /uix/.test(x.textContent || '')); const b = c && [...c.querySelectorAll('button')].find((x) => (x.textContent || '').trim() === '移除'); if (!b) return false; b.click(); return true; })()`);
  const dlgOpen = deleteClicked && await waitFor("!!document.querySelector('.dialog')", 2500);
  const dlgText = await ev(`(() => { const d = document.querySelector('.dialog'); return d ? d.innerText : ''; })()`);
  const confirmDelete = dlgOpen && await ev(`(() => { const d = document.querySelector('.dialog'); const b = d && [...d.querySelectorAll('.dialog-actions button')].find((x) => /移除供应商/.test(x.textContent || '')); if (!b) return false; b.click(); return true; })()`);
  let deletedOk = false;
  for (let i = 0; i < 80; i++) { const pv = await api('/api/plugins/oai/panel/oai_console'); const pd = pv.data || {}; if (!(pd.providers || []).some((p) => p.name === 'uix')) { deletedOk = true; break; } await sleep(80); }
  const defaultReset = await ev(`(async () => { const pv = await (await fetch(${JSON.stringify(origin + '/api/plugins/oai/panel/oai_console?t=' + token)})).json(); return (pv.data || {}).effective_default_model || ''; })()`);
  check('oai.provider_delete_with_confirm_clears_default', deleteClicked && dlgOpen && /仍被/.test(dlgText) && confirmDelete && deletedOk && !/^uix\//.test(defaultReset || ''), { dlgOpen, deletedOk, defaultReset });

  /* ---------- 5. 移动端无溢出/不裁切/对比度 ---------- */
  await nav('installed', { w: 390, h: 844, mobile: true, waitExpr: "document.querySelectorAll('.plugin-row').length >= 3" });
  const mLabels = await ev(`[...document.querySelectorAll('.section-chip .sec-name')].map((x) => (x.textContent || '').trim())`);
  const mLib = await ev(CLIP_EXPR);
  check('mobile.filters_short_and_no_overflow', Array.isArray(mLabels) && mLabels.includes('聊天玩法') && mLabels.includes('资讯提醒') && !mLabels.some((x) => /群聊互动/.test(x)) && mLib.ov <= 1, { mLabels, ov: mLib.ov });
  await clickRow('GLES');
  await waitFor("!!document.querySelector('.sheet')", 3000);
  await clickText('.sheet-tabs', '面板', '.seg-item');
  await sleep(180);
  const mPanel = await ev(`(() => { const c = document.querySelector('.panel-card'); if (!c) return null; const chip = [...c.querySelectorAll('.chip, [class*="chip"]')].find((x) => /配置与运行都在这里/.test(x.textContent || '')); const desc = c.querySelector('.row-sub.two'); const btn = c.querySelector('.btn'); const cr = c.getBoundingClientRect(), br = btn ? btn.getBoundingClientRect() : null; return { chipClip: chip ? (chip.scrollWidth > chip.clientWidth + 1 || chip.scrollHeight > chip.clientHeight + 1) : true, descClip: desc ? desc.scrollHeight > desc.clientHeight + 1 : true, btnInside: !!br && br.left >= cr.left && br.right <= cr.right + 0.5 && br.bottom <= cr.bottom + 0.5, ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth }; })()`);
  check('mobile.gles_panel_card_not_clipped', mPanel && !mPanel.chipClip && !mPanel.descClip && mPanel.btnInside && mPanel.ov <= 1, mPanel);
  await closeSheet();
  await nav('oai', { w: 390, h: 844, mobile: true, waitExpr: "document.querySelectorAll('.oai-provider-card').length >= 1" });
  const mOai = await ev(`(() => ({ ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth, cards: document.querySelectorAll('.oai-provider-card').length, def: !!document.querySelector('.oai-default-row') }))()`);
  await clickText('.oai-page', '添加供应商');
  await waitFor("!!document.querySelector('.oai-provider-editor')", 2500);
  const mEditor = await ev(`(() => ({ ov: Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - innerWidth, editor: !!document.querySelector('.oai-provider-editor') }))()`);
  const mContrast = await ev(CONTRAST_EXPR);
  check('mobile.oai_editor_no_overflow_and_contrast', mOai.ov <= 1 && mOai.cards >= 1 && mOai.def && mEditor.editor && mEditor.ov <= 1 && mContrast.bad === 0, { mOai, mEditor, mContrast });
}

try {
  await run();
} catch (e) {
  check('suite.exception', false, String(e && e.message || e).slice(0, 200));
}
check('no_js_errors', jsErrors === 0, jsErrors);
const keys = Object.keys(results);
const failed = keys.filter((k) => !results[k].ok);
const doc = { ok: failed.length === 0, generated_at: new Date().toISOString(), passed: keys.length - failed.length, total: keys.length, failed, timings, results };
if (outFile) { fs.mkdirSync(path.dirname(path.resolve(outFile)), { recursive: true }); fs.writeFileSync(outFile, JSON.stringify(doc, null, 2) + '\n'); }
console.log(JSON.stringify({ ok: doc.ok, passed: doc.passed, total: doc.total, failed, timings }));
cleanup(doc.ok ? 0 : 1);
