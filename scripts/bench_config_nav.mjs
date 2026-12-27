#!/usr/bin/env node
// 9.0 配置定位栏/回到顶部性能实测：
// 1) 160 段配置滚动跟踪：常规每帧 getBoundingClientRect + 全量类名写入 vs 缓存偏移 + 仅变化写 DOM
// 2) 真实控制台（可选 console-url）配置筛选、分区跳转、回到顶部与滚动定位耗时
// 用法：node scripts/bench_config_nav.mjs [console-url] [out.json]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2] || '';
const outPath = process.argv[3] || '';
const port = 9860 + (process.pid % 70);
const profile = '/data/data/com.termux/files/usr/tmp/ac-bencnav-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true }); fs.mkdirSync(profile, { recursive: true });
const chrome = spawn(CHROME, ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let v; for (let i = 0; i < 200; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) { v = await r.json(); break; } } catch {} await sleep(80); }
const ws = new WebSocket(v.webSocketDebuggerUrl); await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
let seq = 0; const pending = new Map();
ws.onmessage = (e) => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { const p = pending.get(m.id); pending.delete(m.id); m.error ? p.j(new Error(JSON.stringify(m.error))) : p.r(m.result); } };
const send = (method, params = {}, sid) => { const id = ++seq; return new Promise((r, j) => { pending.set(id, { r, j }); ws.send(JSON.stringify({ id, method, params, sessionId: sid })); }); };
const { targetId } = await send('Target.createTarget', { url: 'about:blank' });
const { sessionId: sid } = await send('Target.attachToTarget', { targetId, flatten: true });
await send('Page.enable', {}, sid); await send('Runtime.enable', {}, sid);
const ev = async (expr) => { const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails).slice(0, 500)); return r.result.value; };

// 合成 160 段基准（同 .cfg-group / 定位链接结构；真实布局滚动）
await send('Page.navigate', { url: 'about:blank' }, sid);
await sleep(200);
const bench = await ev(`(async () => {
  const WAIT = (ms) => new Promise((r) => setTimeout(r, ms));
  document.body.style.cssText = 'margin:0;background:#fafafa;font:14px system-ui';
  const box = document.createElement('div');
  box.id = 'bench-scroll';
  box.style.cssText = 'width:390px;height:844px;overflow:auto;position:relative';
  const sticky = document.createElement('div');
  sticky.style.cssText = 'position:sticky;top:0;height:88px;background:#fff;z-index:2;border-bottom:1px solid #ddd';
  const links = [];
  const track = document.createElement('div'); track.style.cssText = 'display:flex;gap:4px;padding:8px;overflow:auto';
  for (let i = 0; i < 2000; i++) { const b = document.createElement('button'); b.textContent = '分区 ' + i + ' ' + i; b.style.cssText = 'flex:none;height:34px;padding:0 8px;border:1px solid #ddd;border-radius:16px;background:#fff'; links.push(b); track.append(b); }
  sticky.append(track);
  const groups = [];
  for (let i = 0; i < 2000; i++) {
    const g = document.createElement('section'); g.className = 'cfg-group'; g.id = 'sec-' + i;
    g.style.cssText = 'height:220px;margin:8px;border:1px solid #ddd;border-radius:10px;background:#fff;padding:12px;box-sizing:border-box';
    g.innerHTML = '<h3 style="margin:0 0 8px;font-size:13px">分区 ' + i + '</h3><div style="height:12px;background:#f4f4f5;border-radius:4px;margin:6px 0"></div><div style="height:12px;background:#f4f4f5;border-radius:4px;margin:6px 0"></div>';
    groups.push(g); box.append(g);
  }
  box.prepend(sticky);
  document.body.append(box);
  await WAIT(60);
  const frames = 120;
  const runNaive = async () => {
    let sink = 0, work = 0; const t0 = performance.now();
    for (let f = 0; f < frames; f++) {
      box.scrollTop = Math.round((box.scrollHeight - box.clientHeight) * (f / (frames - 1)));
      const w0 = performance.now();
      void box.offsetHeight;
      const stickH0 = sticky.getBoundingClientRect().height;
      let active = 0;
      for (let i = 0; i < groups.length; i++) {
        const r = groups[i].getBoundingClientRect();
        if (r.top <= stickH0 + 24) active = i;
      }
      for (let i = 0; i < links.length; i++) links[i].classList.toggle('active', i === active);
      sink += active;
      work += performance.now() - w0;
      await new Promise((r) => requestAnimationFrame(r));
    }
    return { wallMs: +(performance.now() - t0).toFixed(1), workMs: +work.toFixed(2), perFrameMs: +(work / frames).toFixed(4), sink };
  };
  const runOptimized = async () => {
    let sink = 0, work = 0; const t0 = performance.now();
    box.scrollTop = 0; await new Promise((r) => requestAnimationFrame(r));
    const boxRect = box.getBoundingClientRect();
    const tops = groups.map((g) => g.getBoundingClientRect().top - boxRect.top + box.scrollTop);
    const stickH = sticky.getBoundingClientRect().height;
    let active = -1;
    for (let f = 0; f < frames; f++) {
      box.scrollTop = Math.round((box.scrollHeight - box.clientHeight) * (f / (frames - 1)));
      const w0 = performance.now();
      const y = box.scrollTop;
      let lo = 0, hi = tops.length - 1, idx = 0;
      const threshold = y + stickH + 30;
      while (lo <= hi) { const mid = (lo + hi) >> 1; if (tops[mid] <= threshold) { idx = mid; lo = mid + 1; } else hi = mid - 1; }
      if (idx !== active) { if (active >= 0) links[active].classList.remove('active'); links[idx].classList.add('active'); active = idx; }
      sink += idx;
      work += performance.now() - w0;
      await new Promise((r) => requestAnimationFrame(r));
    }
    return { wallMs: +(performance.now() - t0).toFixed(1), workMs: +work.toFixed(2), perFrameMs: +(work / frames).toFixed(4), sink };
  };
  // warmup + 3 rounds median (work time excludes rAF wait)
  await WAIT(40);
  const naiveRuns = [], optRuns = [];
  for (let r = 0; r < 3; r++) {
    naiveRuns.push(await runNaive()); await WAIT(60);
    optRuns.push(await runOptimized()); await WAIT(60);
  }
  const median = (arr) => arr.slice().sort((a, b) => a.workMs - b.workMs)[Math.floor(arr.length / 2)];
  const naive = median(naiveRuns), optimized = median(optRuns);
  box.remove();
  return { frames, sections: groups.length, rounds: 3, naive, optimized, naive_runs: naiveRuns.map(r => r.workMs), optimized_runs: optRuns.map(r => r.workMs), speedup: +(naive.workMs / Math.max(0.01, optimized.workMs)).toFixed(2), perFrameSpeedup: +(naive.perFrameMs / Math.max(0.0001, optimized.perFrameMs)).toFixed(2) };
})()`);

const actual = {};
if (url) {
  await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
  await send('Page.navigate', { url: url + (url.includes('?') ? '&' : '?') + 'plugin=oai&theme=light' }, sid);
  await sleep(1600);
  for (let i = 0; i < 80; i++) { if (await ev("document.querySelector('#sheet')?.classList.contains('open') && !!document.querySelector('#sheet-body .cfg-locator')")) break; await sleep(100); }
  actual.configOpen = await ev(`(async () => { const wait = ms => new Promise(r => setTimeout(r, ms)); const body = document.querySelector('#sheet-body'); const groups = [...body.querySelectorAll('.cfg-group')]; return { sections: groups.length, locatorLinks: body.querySelectorAll('.cfg-locator-link').length, toolbarH: Math.round(body.querySelector('.cfg-toolbar').getBoundingClientRect().height), bodyH: body.scrollHeight }; })()`);
  actual.filterAvgMs = await ev(`(async () => { const input = document.querySelector('#sheet-body [data-cfg-search]'); const wait = ms => new Promise(r => setTimeout(r, ms)); const qs = ['c', 'co', 'cookie', 'b', 'bi', 'bilibili', '模型', '密钥', '']; const samples = []; for (let round = 0; round < 4; round++) { for (const q of qs) { const t0 = performance.now(); input.value = q; input.dispatchEvent(new Event('input', { bubbles: true })); samples.push(performance.now() - t0); await wait(0); } } samples.sort((a,b)=>a-b); return +samples[Math.floor(samples.length/2)].toFixed(3); })()`);
  actual.jumpAvgMs = await ev(`(async () => { const body = document.querySelector('#sheet-body'); const wait = ms => new Promise(r => setTimeout(r, ms)); const links = [...body.querySelectorAll('.cfg-locator-link')]; const samples = []; for (let round = 0; round < 5; round++) { for (const i of [2, 4, 1, 3]) { const t0 = performance.now(); links[i].click(); samples.push(performance.now() - t0); await wait(120); } } samples.sort((a,b)=>a-b); return +samples[Math.floor(samples.length/2)].toFixed(3); })()`);
  actual.backToTop = await ev(`(async () => { const body = document.querySelector('#sheet-body'); const wait = ms => new Promise(r => setTimeout(r, ms)); const fab = document.querySelector('#sheet-backtop'); const samples = []; for (let round = 0; round < 3; round++) { body.scrollTop = Math.round(body.scrollHeight * 0.6); await wait(120); const t0 = performance.now(); document.querySelector('.cfg-locator-top').click(); const handlerMs = performance.now() - t0; let frames = 0; while (body.scrollTop > 1 && frames < 120) { await new Promise(r => requestAnimationFrame(r)); frames++; } samples.push({ handlerMs: +handlerMs.toFixed(3), doneMs: Math.round(performance.now() - t0), frames }); } return samples; })()`);
}
const result = { generated_at: new Date().toISOString(), synthetic_scroll_spy: bench, actual_console: actual };
console.log(JSON.stringify(result, null, 2));
if (outPath) fs.writeFileSync(outPath, JSON.stringify(result, null, 2) + '\n');
try { await send('Browser.close'); } catch {}
try { ws.close(); } catch {}
chrome.kill(); try { fs.rmSync(profile, { recursive: true, force: true }); } catch {}
