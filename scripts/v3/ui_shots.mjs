#!/usr/bin/env node
// 用 CDP 稳定截取控制台关键页面（等待数据加载与动画完成），输出到目录。
// 用法: node scripts/v3/ui_shots.mjs <console-url> <out-dir> [pages...]
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outDir = process.argv[3];
const pages = process.argv.slice(4).length ? process.argv.slice(4) : ['config', 'settings', 'logs', 'backups'];
if (!url || !outDir) { console.error('usage: ui_shots.mjs <console-url> <out-dir> [pages...]'); process.exit(2); }
fs.mkdirSync(outDir, { recursive: true });
const port = 9900 + (process.pid % 400);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-shots-profile-' + process.pid;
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
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function evaluate(expression) { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails)); return r.result.value; }
const sep = url.includes('?') ? '&' : '?';
for (const page of pages) {
  for (const theme of ['light', 'dark']) {
    await send('Page.navigate', { url: url + sep + 'tab=' + encodeURIComponent(page) + '&theme=' + theme }, sid);
    await sleep(1800);
    await evaluate("(() => { const p = document.querySelector('#content .page'); if (p) { p.style.animation = 'none'; p.style.opacity = '1'; p.style.transform = 'none'; } window.scrollTo(0, 0); })()");
    await sleep(250);
    const shot = await send('Page.captureScreenshot', { format: 'png' }, sid);
    const dest = path.join(outDir, 'console-' + page + '-' + theme + '.png');
    fs.writeFileSync(dest, Buffer.from(shot.data, 'base64'));
    console.log(dest, fs.statSync(dest).size);
  }
}
fs.rmSync(profile, { recursive: true, force: true });
chrome.kill();
process.exit(0);
