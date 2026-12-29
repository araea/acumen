#!/usr/bin/env node
// Lumen Ink 卡片真实 Chromium 巡检与三方向对比：溢出 / 对比度 / 最小字号 / 截图。
// 用法：node scripts/card_audit.mjs --dir .work/cardfix/oai --shots docs/screenshots/cards --json docs/card-audit.json [--skin editorial]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const args = process.argv.slice(2);
let dir = '', shotsDir = '', outJson = '', skin = '', scale = 2, width = 480, only = '';
for (let i = 0; i < args.length; i++) {
  if (args[i] === '--dir') dir = args[++i];
  else if (args[i] === '--shots') shotsDir = args[++i];
  else if (args[i] === '--json') outJson = args[++i];
  else if (args[i] === '--skin') skin = args[++i];
  else if (args[i] === '--scale') scale = +args[++i];
  else if (args[i] === '--only') only = args[++i];
}
if (!dir) { console.error('usage: card_audit.mjs --dir <html dir> ...'); process.exit(2); }
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const TMP = (process.env.PREFIX || '/data/data/com.termux/files/usr') + '/tmp';

const measureExpr = `(() => {
  const parse = (c) => { const m = String(c).match(/rgba?\\(([^)]+)\\)/); if (!m) return null; const p = m[1].split(/[ ,\\/]+/).filter(Boolean).map(Number); return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; };
  const lum = (rgb) => { const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]); };
  const over = (fg, bg) => { const a = fg[3]; return [fg[0]*a + bg[0]*(1-a), fg[1]*a + bg[1]*(1-a), fg[2]*a + bg[2]*(1-a), 1]; };
  const contrast = (fg, bg) => { const l1 = lum(fg), l2 = lum(bg); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); };
  const bgOf = (el) => {
    const chain = [];
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) chain.push(n);
    let bg = [255, 255, 255, 1];
    for (let i = chain.length - 1; i >= 0; i--) {
      const c = parse(getComputedStyle(chain[i]).backgroundColor);
      if (!c || c[3] === 0) continue;
      bg = c[3] >= 0.99 ? c : over(c, bg);
    }
    return bg;
  };
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let textCount = 0, minContrast = 99, minFont = 99, bad = [], minNode = null;
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const text = (n.nodeValue || '').trim();
    if (!text) continue;
    const el = n.parentElement;
    if (!el) continue;
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) continue;
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) continue;
    const fg = parse(cs.color);
    if (!fg) continue;
    const bg = bgOf(el);
    const ratio = contrast(fg[3] >= 0.99 ? fg : over(fg, bg), bg);
    const size = parseFloat(cs.fontSize);
    const weight = parseInt(cs.fontWeight, 10) || 400;
    const large = size >= 18 || (size >= 14 && weight >= 700);
    const need = large ? 3.0 : 4.5;
    textCount++;
    if (ratio < minContrast) { minContrast = ratio; minNode = { text: text.slice(0, 24), size, ratio: +ratio.toFixed(2) }; }
    if (size < minFont) minFont = size;
    if (ratio + 0.02 < need) bad.push({ text: text.slice(0, 30), size, ratio: +ratio.toFixed(2), need, color: cs.color, bg });
  }
  const overflows = [];
  for (const el of document.querySelectorAll('.card *')) {
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) continue;
    if (r.right > document.documentElement.clientWidth + 1.5 || r.left < -1.5) {
      overflows.push({ cls: String(el.className || el.tagName).slice(0, 40), right: +r.right.toFixed(1), left: +r.left.toFixed(1) });
      if (overflows.length > 6) break;
    }
  }
  const card = document.querySelector('.card');
  const cr = card ? card.getBoundingClientRect() : null;
  const cardOverflow = [];
  if (card) for (const el of card.querySelectorAll('*')) {
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) continue;
    if (r.right > cr.right + 1 || r.left < cr.left - 1) {
      cardOverflow.push({ cls: String(el.className || el.tagName).slice(0, 40) });
      if (cardOverflow.length > 6) break;
    }
  }
  const clipped = [];
  for (const el of document.querySelectorAll('.card *')) {
    const cs = getComputedStyle(el);
    if (cs.display === 'none') continue;
    if (cs.overflow === 'visible') continue;
    if (el.scrollWidth > el.clientWidth + 2 && el.clientWidth > 0 && !String(el.className).match(/room-desc|feat-desc|sdet|idx-args|idx-code|sname/)) {
      clipped.push({ cls: String(el.className || el.tagName).slice(0, 40), sw: el.scrollWidth, cw: el.clientWidth });
      if (clipped.length > 6) break;
    }
  }
  const shotEl = document.querySelector('.shot') || document.body;
  return { height: Math.ceil(shotEl.getBoundingClientRect().height), bodyWidth: Math.ceil(document.body.getBoundingClientRect().width), docWidth: document.documentElement.scrollWidth, textCount, minContrast: +minContrast.toFixed(2), minNode, bad: bad.slice(0, 8), badCount: bad.length, minFont, overflows, cardOverflow, clipped, nodes: document.querySelectorAll('.card *').length };
})()`;

async function launch() {
  const port = 11400 + (process.pid % 400);
  const profile = TMP + '/card-audit-' + process.pid;
  fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
  const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--font-render-hinting=none', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
  let version;
  for (let i = 0; i < 150; i++) {
    try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  if (!version) { chrome.kill(); throw new Error('chromium did not start'); }
  const ws = new WebSocket(version.webSocketDebuggerUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
  let seq = 0; const pending = new Map();
  ws.onmessage = (ev) => { const msg = JSON.parse(ev.data); if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); } };
  const send = (method, params = {}, sid) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId: sid })); }); };
  const target = await send('Target.createTarget', { url: 'about:blank' });
  const att = await send('Target.attachToTarget', { targetId: target.targetId, flatten: true });
  const sid = att.sessionId;
  await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
  return { send, sid, close: async () => { try { ws.close(); } catch {} chrome.kill(); await new Promise((r) => setTimeout(r, 100)); try { fs.rmSync(profile, { recursive: true, force: true }); } catch {} } };
}

const main = async () => {
  const files = fs.readdirSync(dir).filter((f) => f.endsWith('.html') && (!only || f.includes(only))).sort();
  if (!files.length) throw new Error('no html fixtures in ' + dir);
  const browser = await launch();
  const results = []; let failed = 0;
  try {
    for (const file of files) {
      await browser.send('Emulation.setDeviceMetricsOverride', { width, height: 900, deviceScaleFactor: scale, mobile: false }, browser.sid);
      await browser.send('Page.navigate', { url: 'file://' + path.resolve(dir, file) }, browser.sid);
      await new Promise((r) => setTimeout(r, 380));
      if (skin) {
        await browser.send('Runtime.evaluate', { expression: `document.body.dataset.skin = ${JSON.stringify(skin)}`, returnByValue: true }, browser.sid);
        await new Promise((r) => setTimeout(r, 60));
      }
      const r = await browser.send('Runtime.evaluate', { expression: measureExpr, returnByValue: true }, browser.sid);
      if (r.exceptionDetails) throw new Error(file + ': ' + JSON.stringify(r.exceptionDetails));
      const m = r.result.value;
      const errs = [];
      if (m.docWidth > width + 1) errs.push('横向溢出 ' + m.docWidth);
      if (m.badCount) errs.push('对比度违规 ' + m.badCount + ' 最低 ' + m.minContrast);
      if (m.overflows.length) errs.push('越界元素 ' + JSON.stringify(m.overflows.slice(0, 2)));
      if (m.cardOverflow.length) errs.push('卡片内越界 ' + JSON.stringify(m.cardOverflow.slice(0, 2)));
      if (m.clipped.length) errs.push('文本裁切 ' + JSON.stringify(m.clipped.slice(0, 2)));
      if (m.minFont < 10.5) errs.push('字号过小 ' + m.minFont);
      const ok = errs.length === 0; if (!ok) failed++;
      let shot = '';
      if (shotsDir) {
        fs.mkdirSync(shotsDir, { recursive: true });
        await browser.send('Emulation.setDeviceMetricsOverride', { width, height: m.height, deviceScaleFactor: scale, mobile: false }, browser.sid);
        await new Promise((r) => setTimeout(r, 80));
        const cap = await browser.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true }, browser.sid);
        shot = path.join(shotsDir, (skin ? skin + '-' : '') + file.replace(/\.html$/, '.png'));
        fs.writeFileSync(shot, Buffer.from(cap.data, 'base64'));
      }
      results.push({ file, skin: skin || 'default', ok, errors: errs, height: m.height, nodes: m.nodes, textCount: m.textCount, minContrast: m.minContrast, minNode: m.minNode, minFont: m.minFont, bad: m.bad, shot: shot ? path.basename(shot) : '', bytes: shot ? fs.statSync(shot).size : 0 });
      console.log((ok ? 'PASS ' : 'FAIL ') + (skin ? skin + ' ' : '') + file + ' h=' + m.height + ' contrast=' + m.minContrast + ' font=' + m.minFont + (ok ? '' : ' :: ' + errs.join('; ')));
    }
  } finally { await browser.close(); }
  const doc = { ok: failed === 0, pages: results.length, failed, results };
  if (outJson) { fs.mkdirSync(path.dirname(outJson), { recursive: true }); fs.writeFileSync(outJson, JSON.stringify(doc, null, 2) + '\n'); }
  console.log('TOTAL ' + (results.length - failed) + '/' + results.length + ' passed' + (outJson ? ' -> ' + outJson : ''));
  process.exit(failed ? 1 : 0);
};
main().catch((e) => { console.error(e && e.stack || e); process.exit(1); });
