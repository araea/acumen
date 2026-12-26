#!/usr/bin/env node
// GLES 卡片图真实 Chromium 回归：边界/溢出/对比度/短码/稀疏架位/订单行对齐。
// 用法：cargo test -p acumen-gles --locked render_gles_card_samples -- --ignored --nocapture
//       node scripts/ui_gles_cards.mjs crates/plugins/gles/.work --out docs/gles-card-results.json [--shots docs/screenshots]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const args = process.argv.slice(2);
const dir = path.resolve(args[0] || 'crates/plugins/gles/.work');
let outJson = '', shotsDir = '', scale = 2;
for (let i = 1; i < args.length; i++) {
  if (args[i] === '--out') outJson = args[++i];
  else if (args[i] === '--shots') shotsDir = args[++i];
  else if (args[i] === '--scale') scale = +args[++i];
}
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const TMP = (process.env.PREFIX || '/data/data/com.termux/files/usr') + '/tmp';
const pages = [
  ['rack-16.html', 'gles-rack-16-light.png', 'rack'],
  ['rack-16-dark.html', 'gles-rack-16-dark.png', 'rack'],
  ['rack-13.html', 'gles-rack-13-light.png', 'rack'],
  ['rack-13-dark.html', 'gles-rack-13-dark.png', 'rack'],
  ['rack-variants.html', 'gles-rack-variants-light.png', 'variants'],
  ['rack-variants-dark.html', 'gles-rack-variants-dark.png', 'variants'],
  ['rack-mixed-long.html', 'gles-rack-mixed-long-light.png', 'mixed'],
  ['rack-mixed-long-dark.html', 'gles-rack-mixed-long-dark.png', 'mixed'],
  ['summary-ranges.html', 'gles-summary-ranges-light.png', 'summary'],
  ['summary-ranges-dark.html', 'gles-summary-ranges-dark.png', 'summary'],
  ['card.html', 'gles-card-light.png', 'summary'],
  ['card-dark.html', 'gles-card-dark.png', 'summary'],
  ['orders.html', 'gles-orders-light.png', 'orders'],
  ['orders-dark.html', 'gles-orders-dark.png', 'orders'],
  ['colors.html', 'gles-color-matrix-light.png', 'orders'],
  ['colors-dark.html', 'gles-color-matrix-dark.png', 'orders'],
];
const measureExpr = "(() => {\n  const parse = (c) => { const m = String(c).match(/rgba?\\(([^)]+)\\)/); if (!m) return null; const p = m[1].split(/[ ,\\/]+/).filter(Boolean).map(Number); return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; };\n  const lum = (rgb) => { const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]); };\n  const contrast = (fg, bg) => { const a = parse(fg), b = parse(bg); if (!a || !b) return null; const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); };\n  const rectOf = (el) => el.getBoundingClientRect();\n  const inside = (cr, r, tol = 0.35) => cr.left >= r.left - tol && cr.top >= r.top - tol && cr.right <= r.right + tol && cr.bottom <= r.bottom + tol;\n  const out = { badCells: [], tagWrap: [], tagClip: [], minTagContrast: 99, minTagMargin: 99, minPaintContrast: 99, paintCount: 0, paintBad: 0, codeClip: [], codeLong: [], tagCount: 0, flagCount: 0, dirCount: 0, grid: null, orderRows: [], tail: [], footBad: [], rangeRowChips: 0, rangeSupChips: 0, vsummaryW: null };\n  for (const c of document.querySelectorAll('.rk-cell')) {\n    const r = rectOf(c);\n    for (const ch of c.querySelectorAll('*')) {\n      if (!inside(rectOf(ch), r)) { out.badCells.push({ slot: c.querySelector('.rk-num')?.textContent || '', cls: ch.className, d: +(rectOf(ch).right - r.right).toFixed(2) }); break; }\n    }\n    const tag = c.querySelector('.rk-tag');\n    if (tag) {\n      out.tagCount++;\n      const cs = getComputedStyle(tag), tr = rectOf(tag);\n      if (tr.height > parseFloat(cs.fontSize) * 1.9 + 0.25) out.tagWrap.push({ text: tag.textContent, h: +tr.height.toFixed(2), fs: cs.fontSize });\n      if (tag.scrollWidth > tag.clientWidth + 0.6) out.tagClip.push({ text: tag.textContent, sw: tag.scrollWidth, cw: tag.clientWidth });\n      const ratio = contrast(cs.color, cs.backgroundColor);\n      if (ratio !== null && ratio < out.minTagContrast) out.minTagContrast = ratio;\n      const m = Math.min(tr.left - r.left, r.right - tr.right);\n      if (m < out.minTagMargin) out.minTagMargin = m;\n      if (!tag.textContent.trim()) out.tagClip.push({ text: '(empty)' });\n    }\n    const code = c.querySelector('.rk-code');\n    if (code) {\n      const txt = code.textContent || '';\n      const title = code.getAttribute('title') || '';\n      const asciiShort = /^[0-9A-Za-z]{1,7}$/.test(txt);\n      if (title) out.codeLong.push({ shown: txt, title });\n      if (code.scrollWidth > code.clientWidth + 0.6 && (asciiShort || !title)) out.codeClip.push({ text: txt, title, sw: code.scrollWidth, cw: code.clientWidth });\n      if (!asciiShort && !title) out.codeClip.push({ text: txt, title, reason: 'non-ascii-no-title' });\n    }\n    if (c.querySelector('.rk-flag')) out.flagCount++;\n    if (c.querySelector('.rk-dir')) out.dirCount++;\n  }\n  const grid = document.querySelector('.rk-grid');\n  if (grid) {\n    const cell = grid.querySelector('.rk-cell');\n    out.grid = { cols: +grid.dataset.cols, cellW: cell ? +rectOf(cell).width.toFixed(2) : 0, cellCount: grid.querySelectorAll('.rk-cell').length };\n  }\n  for (const p of document.querySelectorAll('.paint')) {\n    out.paintCount++;\n    const cs = getComputedStyle(p);\n    const ratio = contrast(cs.color, cs.backgroundColor);\n    if (ratio === null || ratio < 4.5) out.paintBad++;\n    if (ratio !== null && ratio < out.minPaintContrast) out.minPaintContrast = ratio;\n  }\n  for (const li of document.querySelectorAll('.oitem')) {\n    if (li.querySelector('.oline.dline')) continue;\n    const r = rectOf(li);\n    const code = li.querySelector('.code'), qty = li.querySelector('.oqty'), addr = li.querySelector('.oaddr'), main = li.querySelector('.opart-main'), part = li.querySelector('.opart');\n    if (!code) continue;\n    out.orderRows.push({\n      code: code.textContent,\n      h: +r.height.toFixed(1),\n      codeY: +(rectOf(code).top - r.top).toFixed(1),\n      qtyY: qty ? +(rectOf(qty).top - r.top).toFixed(1) : null,\n      addrY: addr ? +(rectOf(addr).top - r.top).toFixed(1) : null,\n      mainH: main ? +rectOf(main).height.toFixed(1) : null,\n      partH: part ? +rectOf(part).height.toFixed(1) : null,\n    });\n  }\n  out.tail = [...document.querySelectorAll('.rk-tail')].map((e) => e.textContent.trim());\n  out.footBad = [...document.querySelectorAll('.foot .keep')].map((e) => e.textContent.trim()).filter((t) => t.startsWith('·'));\n  out.rangeRowChips = document.querySelectorAll('.rhead .rchip').length;\n  out.rangeSupChips = document.querySelectorAll('.rsup .rchip').length;\n  const vs = document.querySelector('.vsummary');\n  if (vs) out.vsummaryW = +rectOf(vs).width.toFixed(1);\n  out.docWidth = document.documentElement.scrollWidth;\n  out.bodyHeight = Math.ceil(document.body.getBoundingClientRect().height);\n  out.orderWrap = out.orderRows.filter((x) => x.mainH && x.mainH > 31);\n  return out;\n})()";
const variantExpr = `(() => {
  const parse = (c) => { const m = String(c).match(/rgba?[(]([^)]+)[)]/); if (!m) return null; const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number); return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; };
  const lum = (rgb) => { const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]); };
  const contrast = (fg, bg) => { const a = parse(fg), b = parse(bg); if (!a || !b) return null; const l1 = lum(a), l2 = lum(b); return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05); };
  const rectOf = (el) => el.getBoundingClientRect();
  const out = { variantLegend: document.querySelectorAll('.rk-legend .rk-lg').length, pCells: 0, trialCells: 0, pPattern: 0, pBadgeBad: 0, minFlagContrast: 99, badgeOverlap: [] };
  for (const c of document.querySelectorAll('.rk-cell')) {
    const variant = c.dataset.variant || '';
    if (variant === 'p') {
      out.pCells++;
      const cs = getComputedStyle(c);
      if (cs.backgroundImage && cs.backgroundImage !== 'none') out.pPattern++;
    }
    if (variant === 'trial') out.trialCells++;
    const flag = c.querySelector('.rk-flag[data-variant="p"]');
    if (flag) {
      const fr = rectOf(flag), fcs = getComputedStyle(flag);
      if (fr.width < 11.5 || fr.height < 11.5) out.pBadgeBad++;
      const ratio = contrast(fcs.color, fcs.backgroundColor);
      if (ratio !== null) { if (ratio < out.minFlagContrast) out.minFlagContrast = ratio; if (ratio < 4.5) out.pBadgeBad++; }
      for (const other of c.querySelectorAll('.rk-num,.rk-dir,.rk-tag,.rk-code')) {
        const or = rectOf(other);
        const ox = Math.min(fr.right, or.right) - Math.max(fr.left, or.left);
        const oy = Math.min(fr.bottom, or.bottom) - Math.max(fr.top, or.top);
        if (ox > 0.6 && oy > 0.6) out.badgeOverlap.push({ slot: c.querySelector('.rk-num')?.textContent || '', cls: other.className });
      }
    }
    const tflag = c.querySelector('.rk-flag[data-variant="trial"]');
    if (tflag) { const tr = rectOf(tflag); if (tr.width < 9.5 || tr.height < 9.5) out.pBadgeBad++; }
  }
  return out;
})()`;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function launch() {
  const port = 11200 + (process.pid % 500);
  const profile = TMP + '/gles-cards-profile-' + process.pid;
  fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
  const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--font-render-hinting=none', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
  let version;
  for (let i = 0; i < 150; i++) {
    try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { version = await r.json(); break; } } catch {}
    await sleep(100);
  }
  if (!version) { chrome.kill(); throw new Error('chromium devtools did not start'); }
  const ws = new WebSocket(version.webSocketDebuggerUrl);
  await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
  let seq = 0; const pending = new Map();
  ws.onmessage = (ev) => { const msg = JSON.parse(ev.data); if (msg.id && pending.has(msg.id)) { const { res, rej } = pending.get(msg.id); pending.delete(msg.id); msg.error ? rej(new Error(JSON.stringify(msg.error))) : res(msg.result); } };
  const send = (method, params = {}, sessionId) => { const id = ++seq; return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId })); }); };
  const target = await send('Target.createTarget', { url: 'about:blank' });
  const att = await send('Target.attachToTarget', { targetId: target.targetId, flatten: true });
  const sid = att.sessionId;
  await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
  return { chrome, ws, send, sid, profile, close: async () => { try { ws.close(); } catch {} chrome.kill(); await sleep(120); try { fs.rmSync(profile, { recursive: true, force: true }); } catch {} } };
}

const main = async () => {
  const browser = await launch();
  const results = []; let failed = 0;
  try {
    for (const [file, shotName, kind] of pages) {
      const full = path.join(dir, file);
      if (!fs.existsSync(full)) throw new Error('missing fixture ' + full);
      await browser.send('Emulation.setDeviceMetricsOverride', { width: 608, height: 900, deviceScaleFactor: scale, mobile: false }, browser.sid);
      await browser.send('Page.navigate', { url: 'file://' + full }, browser.sid);
      await sleep(450);
      const r = await browser.send('Runtime.evaluate', { expression: measureExpr, returnByValue: true }, browser.sid);
      if (r.exceptionDetails) throw new Error(file + ': ' + JSON.stringify(r.exceptionDetails));
      const m = r.result.value;
      const vr = await browser.send('Runtime.evaluate', { expression: variantExpr, returnByValue: true }, browser.sid);
      if (vr.exceptionDetails) throw new Error(file + ' variants: ' + JSON.stringify(vr.exceptionDetails));
      Object.assign(m, vr.result.value);
      const errs = [];
      if (m.docWidth > 609) errs.push('horizontal overflow ' + m.docWidth);
      if (m.badCells.length) errs.push('cell overflow: ' + JSON.stringify(m.badCells.slice(0, 2)));
      if (m.tagWrap.length) errs.push('tag wrap: ' + JSON.stringify(m.tagWrap.slice(0, 2)));
      if (m.tagClip.length) errs.push('tag clipped: ' + JSON.stringify(m.tagClip.slice(0, 2)));
      if (m.minTagContrast < 4.5) errs.push('tag contrast ' + m.minTagContrast.toFixed(2));
      if (m.minTagMargin < 0.9) errs.push('tag margin ' + m.minTagMargin.toFixed(2));
      if (m.paintBad) errs.push('paint contrast bad ' + m.paintBad + ' (min ' + m.minPaintContrast.toFixed(2) + ')');
      if (m.codeClip.length) errs.push('code clipped: ' + JSON.stringify(m.codeClip.slice(0, 2)));
      if (m.grid && m.grid.cols === 16 && m.grid.cellW < 30.5) errs.push('16-col cell too narrow ' + m.grid.cellW);
      if (m.grid && m.grid.cols === 13 && m.grid.cellW < 37.5) errs.push('13-col cell too narrow ' + m.grid.cellW);
      if (kind === 'rack') {
        if (m.codeLong.length) errs.push('unexpected long code in rack');
        if (m.flagCount === 0) errs.push('missing P/trial flags');
      }
      if (m.pCells > 0) {
        if (m.pBadgeBad) errs.push('P badge size/contrast bad ' + m.pBadgeBad + ' (min ' + (m.minFlagContrast < 90 ? m.minFlagContrast.toFixed(2) : 'n/a') + ')');
        if (m.variantLegend < 2) errs.push('variant legend missing ' + m.variantLegend);
        if (m.badgeOverlap.length) errs.push('P badge overlaps: ' + JSON.stringify(m.badgeOverlap.slice(0, 3)));
      }
      if (kind === 'variants') {
        if (m.pCells === 0) errs.push('no P variant cells');
        if (m.trialCells === 0) errs.push('no trial cells');
        if (m.pPattern !== m.pCells) errs.push('P cell pattern missing ' + m.pPattern + '/' + m.pCells);
      }
      if (kind === 'mixed') {
        const long = m.codeLong.find((x) => x.title === '6608509493K34' && x.shown === '9493K34');
        if (!long) errs.push('long code not shortened to tail 7');
        if (!m.codeLong.some((x) => x.title === '超长中文料号测试')) errs.push('non-ascii long code missing title');
        if (m.flagCount === 0) errs.push('missing P/trial flags');
      }
      if (kind === 'orders') {
        if (m.orderRows.length >= 2) {
          const hs = m.orderRows.map((x) => x.h);
          if (Math.max(...hs) - Math.min(...hs) > 2.2) errs.push('row heights uneven ' + hs.join(','));
          const baseline = m.orderRows.map((x) => (x.qtyY ?? 0) - (x.codeY ?? 0));
          if (Math.max(...baseline) - Math.min(...baseline) > 2.2) errs.push('row baseline drift ' + baseline.join(','));
          if (m.orderWrap.length) errs.push('order main wrap: ' + JSON.stringify(m.orderWrap.slice(0, 2)));
        }
      }
      if (file === 'orders.html' || file === 'orders-dark.html') {
        if (!m.tail.length || !m.tail[0].includes('其余 1 排 · 16 格空位未画')) errs.push('sparse tail missing: ' + JSON.stringify(m.tail));
      }
      if (kind === 'summary') {
        if (m.rangeRowChips !== 0) errs.push('row-level pending chips should be removed');
        if (file.startsWith('summary-ranges') && m.rangeSupChips === 0) errs.push('supplier pending chip missing');
        if (m.footBad.length) errs.push('footer orphan dot: ' + JSON.stringify(m.footBad));
      }
      if (file.startsWith('colors') && m.paintCount < 20) errs.push('paint matrix incomplete ' + m.paintCount);
      const ok = errs.length === 0;
      if (!ok) failed++;
      let shotPath = '';
      if (shotsDir) {
        fs.mkdirSync(shotsDir, { recursive: true });
        await browser.send('Emulation.setDeviceMetricsOverride', { width: 608, height: m.bodyHeight, deviceScaleFactor: scale, mobile: false }, browser.sid);
        await sleep(80);
        const shot = await browser.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true }, browser.sid);
        shotPath = path.join(shotsDir, shotName);
        fs.writeFileSync(shotPath, Buffer.from(shot.data, 'base64'));
      }
      const item = {
        file, kind, ok, errors: errs, height: m.bodyHeight, docWidth: m.docWidth,
        cells: m.grid ? m.grid.cellCount : 0, cellWidth: m.grid ? m.grid.cellW : null,
        tags: m.tagCount, minTagContrast: +m.minTagContrast.toFixed(2), minTagMargin: +m.minTagMargin.toFixed(2),
        minPaintContrast: +m.minPaintContrast.toFixed(2), paintCount: m.paintCount,
        flags: m.flagCount, dirs: m.dirCount, codeLong: m.codeLong.length, tail: m.tail,
        pCells: m.pCells, trialCells: m.trialCells,
        minFlagContrast: m.minFlagContrast < 90 ? +m.minFlagContrast.toFixed(2) : undefined,
        variantLegend: m.variantLegend,
        orderRows: m.orderRows.map((x) => ({ code: x.code, h: x.h, codeY: x.codeY, qtyY: x.qtyY, mainH: x.mainH })),
        shot: shotPath ? path.basename(shotPath) : '',
      };
      if (m.minTagContrast > 90) delete item.minTagContrast;
      if (m.minPaintContrast > 90) delete item.minPaintContrast;
      results.push(item);
      console.log((ok ? 'PASS ' : 'FAIL ') + file + (ok ? '' : ' :: ' + errs.join('; ')));
    }
  } finally {
    await browser.close();
  }
  const doc = { ok: failed === 0, pages: results.length, failed, results };
  if (outJson) fs.writeFileSync(outJson, JSON.stringify(doc, null, 2) + '\n');
  console.log('TOTAL ' + (results.length - failed) + '/' + results.length + ' passed' + (outJson ? ' -> ' + outJson : ''));
  process.exit(failed ? 1 : 0);
};
main().catch((e) => { console.error(e && e.stack || e); process.exit(1); });

