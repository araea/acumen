#!/usr/bin/env node
// Legacy Android WebView compatibility probe.
// Forces CSS.supports() to report no modern features so the boot probe marks
// data-cap="legacy", then verifies the MIUI 12.5 regression surface: opaque
// sheets/cards, opaque scrims, no backdrop-filter and no horizontal overflow.
// Usage: node scripts/ui_compat_legacy.mjs <console-url> [--out file.json]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outIdx = process.argv.indexOf('--out');
const outFile = outIdx > 0 ? process.argv[outIdx + 1] : '';
if (!url) { console.error('usage: ui_compat_legacy.mjs <console-url> [--out file]'); process.exit(2); }
const port = 9700 + (process.pid % 300);
const profile = '/data/data/com.termux/files/usr/tmp/ac3-legacy-profile-' + process.pid;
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
let exceptions = 0;
ws.addEventListener('message', (ev) => { try { const m = JSON.parse(ev.data); if (m.method === 'Runtime.exceptionThrown') exceptions++; } catch {} });
await send('Page.addScriptToEvaluateOnNewDocument', { source: `(() => { try { const orig = CSS.supports ? CSS.supports.bind(CSS) : null; CSS.supports = function (...args) { if (args.length === 2 && /color-mix|light-dark|100dvh|:has|:is|inset|aspect-ratio/.test(String(args[1]))) return false; if (args.length === 1 && /:has\\(|:is\\(/.test(String(args[0]))) return false; return orig ? orig(...args) : false; }; } catch (e) {} })();` }, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function ev(expression) { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails)); return r.result.value; }
const sep = url.includes('?') ? '&' : '?';
const results = {};
function check(name, ok, detail) { results[name] = { ok: !!ok, detail: detail === undefined ? '' : String(typeof detail === 'string' ? detail : JSON.stringify(detail)).slice(0, 900) }; if (!ok) console.error('FAIL', name, detail); }
try {
  await send('Page.navigate', { url: url + sep + 'theme=light&tab=home' }, sid);
  await sleep(1800);
  const home = await ev(`(() => {
    const cs = (sel) => { const el = document.querySelector(sel); if (!el) return null; const s = getComputedStyle(el); return { bg: s.backgroundColor, filter: s.backdropFilter || s.webkitBackdropFilter || '', color: s.color, display: s.display, opacity: s.opacity, overflow: document.documentElement.scrollWidth - innerWidth }; };
    return { cap: document.documentElement.dataset.cap, body: cs('body'), card: cs('.card, .home-list .task-row'), hero: cs('.home-hero'), top: cs('.top-bar'), dock: cs('.nav-dock'), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('legacy_cap_detected', home.cap === 'legacy', home.cap);
  const opaque = (v) => v && !/rgba\(0, 0, 0, 0\)|transparent/.test(v) && !/, 0\)$/.test(v);
  check('legacy_body_opaque', opaque(home.body.bg), home.body.bg);
  check('legacy_card_opaque', opaque(home.card && home.card.bg), home.card);
  check('legacy_hero_opaque', opaque(home.hero && home.hero.bg), home.hero);
  check('legacy_topbar_no_blur', home.top && home.top.filter === 'none', home.top);
  check('legacy_dock_no_blur_opaque', home.dock && home.dock.filter === 'none' && opaque(home.dock.bg), home.dock);
  check('legacy_home_no_overflow', home.overflow <= 1, home.overflow);

  await send('Page.navigate', { url: url + sep + 'theme=light&plugin=echo' }, sid);
  await sleep(1700);
  const sheet = await ev(`(() => {
    const s = (sel) => { const el = document.querySelector(sel); if (!el) return null; const c = getComputedStyle(el); return { bg: c.backgroundColor, filter: c.backdropFilter || c.webkitBackdropFilter || '', display: c.display, opacity: c.opacity, pointer: c.pointerEvents }; };
    const sh = document.querySelector('#sheet'); const sc = document.querySelector('#scrim');
    return { open: !!sh && sh.classList.contains('open') && !sh.hidden, sheet: s('#sheet'), scrim: s('#scrim'), scrimHidden: sc ? sc.hidden : true, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  const alpha = (c) => { const m = String(c || '').match(/rgba?\(([^)]+)\)/); if (!m) return 0; const p = m[1].split(','); return p.length === 4 ? parseFloat(p[3]) : 1; };
  check('legacy_sheet_open', sheet.open, sheet.open);
  check('legacy_sheet_opaque', sheet.sheet && opaque(sheet.sheet.bg) && alpha(sheet.sheet.bg) === 1, sheet.sheet);
  check('legacy_sheet_no_blur', sheet.sheet && sheet.sheet.filter === 'none', sheet.sheet);
  check('legacy_scrim_visible_opaque', sheet.scrim && sheet.scrim.display !== 'none' && alpha(sheet.scrim.bg) >= 0.4, sheet.scrim);
  check('legacy_scrim_no_blur', sheet.scrim && sheet.scrim.filter === 'none', sheet.scrim);
  check('legacy_sheet_no_overflow', sheet.overflow <= 1, sheet.overflow);

  await send('Page.navigate', { url: url + sep + 'theme=dark&plugin=echo' }, sid);
  await sleep(1700);
  const dark = await ev(`(() => {
    const s = (sel) => { const el = document.querySelector(sel); if (!el) return null; const c = getComputedStyle(el); return { bg: c.backgroundColor, filter: c.backdropFilter || c.webkitBackdropFilter || '' }; };
    return { theme: document.documentElement.dataset.theme, cap: document.documentElement.dataset.cap, sheet: s('#sheet'), scrim: s('#scrim'), body: s('body'), overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('legacy_dark_sheet_opaque', dark.theme === 'dark' && dark.sheet && opaque(dark.sheet.bg) && dark.sheet.filter === 'none', dark.sheet);
  check('legacy_dark_scrim', dark.scrim && alpha(dark.scrim.bg) >= 0.5 && dark.scrim.filter === 'none', dark.scrim);
  check('legacy_dark_no_overflow', dark.overflow <= 1, dark.overflow);

  // Checked-state fallback: appearance page must mark selected choices without :has().
  await send('Page.navigate', { url: url + sep + 'theme=light&tab=appearance' }, sid);
  await sleep(1700);
  const appearance = await ev(`(() => {
    const segs = [...document.querySelectorAll('.segment')]; const on = segs.filter((e) => e.hasAttribute('data-on'));
    const checked = segs.filter((e) => e.querySelector('input:checked'));
    const sw = [...document.querySelectorAll('.swatch')].filter((e) => e.hasAttribute('data-on'));
    const sample = on[0] ? { before: getComputedStyle(on[0], '::before').opacity, color: getComputedStyle(on[0]).color } : null;
    return { segs: segs.length, on: on.length, checked: checked.length, sw: sw.length, sample, overflow: document.documentElement.scrollWidth - innerWidth };
  })()`);
  check('legacy_choice_marks', appearance.segs > 0 && appearance.on === appearance.checked && appearance.on > 0 && appearance.sw > 0, appearance);
  check('legacy_choice_visible', appearance.sample && parseFloat(appearance.sample.before) > 0.9, appearance.sample);
  check('legacy_appearance_no_overflow', appearance.overflow <= 1, appearance.overflow);
} catch (e) {
  check('probe_completed', false, String(e && e.message || e));
} finally {
  check('legacy_no_js_exceptions', exceptions === 0, exceptions);
  const failed = Object.entries(results).filter(([, v]) => !v.ok).map(([k]) => k);
  const payload = { ok: failed.length === 0, failed, results };
  if (outFile) fs.writeFileSync(outFile, JSON.stringify(payload, null, 2) + '\n');
  console.log(JSON.stringify(payload, null, 2));
  try { ws.close(); } catch {}
  chrome.kill();
  try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
  process.exit(failed.length ? 1 : 0);
}
