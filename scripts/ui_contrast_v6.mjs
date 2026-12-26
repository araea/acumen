#!/usr/bin/env node
// 知微 6.0 排版对比度审计：真实 Chromium 13 页 × 明暗 × 390px，
// 解析 rgb/rgba/color(srgb)/hex 与 alpha 合成；渐变主卡用其最深色调保守估算。
// 用法：node scripts/ui_contrast_v6.mjs <console-url> [out.json] [shots-dir]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2]; const outJson = process.argv[3] || ''; const outDir = process.argv[4] || '';
if (!url) { console.error('usage: ui_contrast_v6.mjs <console-url> [out.json] [shots-dir]'); process.exit(2); }
if (outDir) fs.mkdirSync(outDir, { recursive: true });
const port = 9550 + (process.pid % 80); const profile = '/data/data/com.termux/files/usr/tmp/ac-contrast6-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless','--disable-gpu','--no-sandbox','--hide-scrollbars','--remote-debugging-port=' + port,'--user-data-dir=' + profile,'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let v; for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { v = await r.json(); break; } } catch {} await sleep(70); }
const ws = new WebSocket(v.webSocketDebuggerUrl); await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0; const pending = new Map(); let errors = 0;
ws.onmessage = (e) => { const m = JSON.parse(e.data); if (m.method === 'Runtime.exceptionThrown') errors++; if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.rej(new Error(JSON.stringify(m.error))) : p.res(m.result); } };
const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
const target = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: target.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const ev = async (expr) => { const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 400)); return r.result.value; };
const sep = url.includes('?') ? '&' : '?';
const auditExpr = `(() => {
  const root = document.documentElement;
  const probe = document.createElement('span'); probe.style.display = 'none'; document.body.appendChild(probe);
  const token = (name) => { probe.style.color = 'var(' + name + ')'; return getComputedStyle(probe).color; };
  const plate = token('--zw-plate'), primaryContainer = token('--md-sys-color-primary-container');
  probe.remove();
  const parse = (c) => {
    const s = String(c || '').trim();
    let m = s.match(/^rgba?\\(([^)]+)\\)$/);
    if (m) { const p = m[1].split(/[,\\s/]+/).filter(Boolean).map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; }
    m = s.match(/^color\\(srgb\\s+([\\d.]+)\\s+([\\d.]+)\\s+([\\d.]+)(?:\\s*\\/\\s*([\\d.]+))?\\)$/);
    if (m) return { r: +m[1] * 255, g: +m[2] * 255, b: +m[3] * 255, a: m[4] !== undefined ? +m[4] : 1 };
    m = s.match(/^#([0-9a-f]{6})$/i);
    if (m) return { r: parseInt(m[1].slice(0,2),16), g: parseInt(m[1].slice(2,4),16), b: parseInt(m[1].slice(4,6),16), a: 1 };
    return null;
  };
  const over = (fg, bg) => ({ r: fg.r * fg.a + bg.r * (1 - fg.a), g: fg.g * fg.a + bg.g * (1 - fg.a), b: fg.b * fg.a + bg.b * (1 - fg.a), a: 1 });
  const lum = (c) => { const f = (x) => { x /= 255; return x <= .04045 ? x / 12.92 : Math.pow((x + .055) / 1.055, 2.4); }; return .2126 * f(c.r) + .7152 * f(c.g) + .0722 * f(c.b); };
  const ratio = (a, b) => { const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + .05) / (Math.min(l1, l2) + .05); };
  const canvas = parse(getComputedStyle(document.body).backgroundColor) || { r: 255, g: 255, b: 255, a: 1 };
  const bgOf = (el) => {
    const chain = [];
    let n = el;
    while (n && n.nodeType === 1) { chain.push(n); n = n.parentElement; }
    let bg = canvas;
    for (let i = chain.length - 1; i >= 0; i--) {
      const node = chain[i], cs = getComputedStyle(node);
      if (node.classList.contains('home-hero') || node.classList.contains('look-sheet')) {
        // 渐变卡的保守底色：取纸片与 primary-container 中更不利的一方估算。
        const tint = parse(primaryContainer) || bg; const pl = parse(plate) || bg;
        bg = { r: Math.min(tint.r, pl.r), g: Math.min(tint.g, pl.g), b: Math.min(tint.b, pl.b), a: 1 };
        continue;
      }
      if (cs.backgroundImage && /gradient/.test(cs.backgroundImage)) continue;
      const c = parse(cs.backgroundColor); if (!c || c.a <= 0) continue;
      if (c.a < 1) bg = over(c, bg); else bg = c;
    }
    return bg;
  };
  const sel = 'p,span,b,strong,small,em,h1,h2,h3,h4,button,label,time,code,li,a,dt,dd,summary,option,kbd';
  const bad = []; const seen = new Set();
  document.querySelectorAll(sel).forEach((el) => {
    if (!el.offsetParent && getComputedStyle(el).position !== 'fixed') return;
    if (el.closest('.nav-drawer') || el.closest('#palette') || el.closest('#sheet') || el.closest('[hidden]')) return;
    const r = el.getBoundingClientRect(); if (r.width < 1 || r.height < 1) return;
    const text = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent.trim()).join(' ').trim();
    if (!text || text.length > 80) return;
    const cs = getComputedStyle(el);
    if (cs.visibility === 'hidden' || cs.display === 'none' || parseFloat(cs.opacity) < 0.5) return;
    if (cs.webkitTextFillColor === 'rgba(0, 0, 0, 0)' || cs.color === 'rgba(0, 0, 0, 0)') return;
    const fg = parse(cs.color); if (!fg) return;
    const bg = bgOf(el);
    const fgSolid = fg.a < 1 ? over(fg, bg) : fg;
    const cr = ratio(fgSolid, bg);
    const size = parseFloat(cs.fontSize); const bold = parseInt(cs.fontWeight, 10) >= 700;
    const large = size >= 24 || (bold && size >= 18.66);
    const min = large ? 3 : 4.5;
    if (cr < min - 0.05) {
      const key = text.slice(0, 24) + '|' + Math.round(cr * 10);
      if (seen.has(key)) return; seen.add(key);
      bad.push({ text: text.slice(0, 26), tag: el.tagName, cls: String(el.className || '').slice(0, 50), fg: cs.color, bg: 'rgb(' + [bg.r, bg.g, bg.b].map((x) => Math.round(x)).join(', ') + ')', cr: +cr.toFixed(2), min, size: +size.toFixed(1) });
    }
  });
  return bad.slice(0, 40);
})()`;
const pages = ['home','installed','memory','jobs','settings','appearance','logs','config','recovery','available','updates','ambient','oai'];
const out = { generated_at: new Date().toISOString(), pages: {}, violations: {} };
let totalBad = 0;
for (const theme of ['light', 'dark']) {
  for (const tab of pages) {
    await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 1, mobile: true }, sid);
    await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme === 'dark' ? 'dark' : 'light' }] }, sid);
    await send('Page.navigate', { url: url + sep + 'tab=' + tab + '&theme=' + theme }, sid); await sleep(tab === 'appearance' ? 1500 : 1050);
    const bad = await ev(auditExpr);
    out.pages[theme + ':' + tab] = { ok: bad.length === 0, violations: bad.length };
    if (bad.length) { out.violations[theme + ':' + tab] = bad; totalBad += bad.length; }
    if (outDir && ['home','installed','settings','appearance','memory','logs','palette'].includes(tab)) {
      const s = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(outDir + '/' + tab + '-' + theme + '.png', Buffer.from(s.data, 'base64'));
    }
  }
}
// 新筛选面板、设置工具入口与命令面板的对比度（浅/深）
for (const theme of ['light', 'dark']) {
  await send('Page.navigate', { url: url + sep + 'tab=installed&theme=' + theme }, sid); await sleep(1200);
  await ev("document.querySelector('.filter-options summary')?.click()"); await sleep(280);
  await ev("document.querySelector('.filter-chip[data-section=media]')?.click()"); await sleep(180);
  let bad = await ev(auditExpr);
  out.pages[theme + ':filter_open'] = { ok: bad.length === 0, violations: bad.length };
  if (bad.length) { out.violations[theme + ':filter_open'] = bad; totalBad += bad.length; }
  await send('Page.navigate', { url: url + sep + 'tab=settings&theme=' + theme }, sid); await sleep(1200);
  await ev("document.querySelector('[data-stab=system]')?.click()"); await sleep(360);
  bad = await ev(auditExpr);
  out.pages[theme + ':settings_system'] = { ok: bad.length === 0, violations: bad.length };
  if (bad.length) { out.violations[theme + ':settings_system'] = bad; totalBad += bad.length; }
  if (outDir && theme === 'light') { const s = await send('Page.captureScreenshot', { format: 'png' }, sid); fs.writeFileSync(outDir + '/settings-system-' + theme + '.png', Buffer.from(s.data, 'base64')); }
  await send('Page.navigate', { url: url + sep + 'tab=home&theme=' + theme }, sid); await sleep(1100);
  await ev("document.querySelector('#btn-palette').click()"); await sleep(320);
  bad = await ev(auditExpr.replace("if (el.closest('.nav-drawer') || el.closest('#palette') || el.closest('#sheet') || el.closest('[hidden]')) return;", "if (el.closest('#sheet') || el.closest('[hidden]')) return;"));
  if (!bad.length) {
    const items = await ev("document.querySelector('#palette-input').focus(), (() => { const i=document.querySelector('#palette-input'); i.value='外观'; i.dispatchEvent(new Event('input',{bubbles:true})); return true; })()");
    await sleep(150);
    bad = await ev(auditExpr.replace("if (el.closest('.nav-drawer') || el.closest('#palette') || el.closest('#sheet') || el.closest('[hidden]')) return;", "if (el.closest('#sheet') || el.closest('[hidden]')) return;"));
  }
  out.pages[theme + ':palette'] = { ok: bad.length === 0, violations: bad.length };
  if (bad.length) { out.violations[theme + ':palette'] = bad; totalBad += bad.length; }
  await ev("document.querySelector('#palette-close').click()"); await sleep(100);
}
// 配置工作室与 GLES 推送台（独立资源页）的对比度
const parsedUrl = new URL(url);
const tokenParam = parsedUrl.searchParams.get('t') || '';
const includeSheetExpr = auditExpr.replace("if (el.closest('.nav-drawer') || el.closest('#palette') || el.closest('#sheet') || el.closest('[hidden]')) return;", "if (el.closest('.nav-drawer') || el.closest('#palette') || el.closest('[hidden]')) return;");
for (const theme of ['light', 'dark']) {
  await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 1, mobile: true }, sid);
  await send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme === 'dark' ? 'dark' : 'light' }] }, sid);
  await send('Page.navigate', { url: url + sep + 'plugin=lurker&theme=' + theme }, sid); await sleep(1400);
  let bad = await ev(includeSheetExpr);
  out.pages[theme + ':config_sheet'] = { ok: bad.length === 0, violations: bad.length };
  if (bad.length) { out.violations[theme + ':config_sheet'] = bad; totalBad += bad.length; }
  if (tokenParam) {
    await send('Page.navigate', { url: parsedUrl.origin + '/api/plugins/gles/panel/gles_console/page?t=' + encodeURIComponent(tokenParam) }, sid); await sleep(1200);
    for (const gtab of ['overview', 'subs', 'settings', 'find', 'preview']) {
      await ev(`(() => { document.querySelector('#tabs [data-tab="${gtab}"]')?.click(); document.querySelectorAll('.filter-fold').forEach((d) => { d.open = true; }); return true; })()`);
      await sleep(260);
      bad = await ev(auditExpr);
      out.pages[theme + ':gles_panel:' + gtab] = { ok: bad.length === 0, violations: bad.length };
      if (bad.length) { out.violations[theme + ':gles_panel:' + gtab] = bad; totalBad += bad.length; }
    }
    await ev("(() => { document.querySelector('#tab-subs')?.click(); document.querySelector('#groups [data-act=\"addrec\"]')?.click(); return true; })()");
    await sleep(420);
    bad = await ev(auditExpr);
    out.pages[theme + ':gles_picker'] = { ok: bad.length === 0, violations: bad.length };
    if (bad.length) { out.violations[theme + ':gles_picker'] = bad; totalBad += bad.length; }
    await ev("document.querySelector('#picker .icon-btn[data-act=\"picker-close\"]')?.click()"); await sleep(120);
  }
}
out.ok = totalBad === 0; out.total = Object.keys(out.pages).length; out.violations_total = totalBad; out.js_errors = errors;
console.log(JSON.stringify(out, null, 2));
if (outJson) fs.writeFileSync(outJson, JSON.stringify(out, null, 2) + '\n');
try { await Promise.race([send('Browser.close'), sleep(300)]); } catch {}
ws.close(); chrome.kill(); try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
process.exit(out.ok ? 0 : 1);
