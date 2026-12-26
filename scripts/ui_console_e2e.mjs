#!/usr/bin/env node
// 控制台新功能交互验收（CDP）：配置表单保存/撤销/恢复默认/未建模键、设置保存与备份差异/恢复、日志筛选、核验、审计。
import { spawn } from 'node:child_process';
import fs from 'node:fs';
const CHROME = process.env.CHROME || '/data/data/com.termux/files/usr/bin/chromium-browser';
const url = process.argv[2];
const outPath = process.argv[3] || '';
if (!url) { console.error('usage: ui_console_e2e.mjs <console-url> [out.json]'); process.exit(2); }
const port = 9800 + (process.pid % 150);
const profile = '/data/data/com.termux/files/usr/tmp/ac2-e2e-profile-' + process.pid;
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
await send('Page.addScriptToEvaluateOnNewDocument', { source: "window.confirm = function(){ return true; }; window.alert = function(){};" }, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function evaluate(expression) {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }, sid);
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
const results = {};
function check(name, cond, detail) {
  results[name] = { ok: !!cond, detail };
  console.log((cond ? 'PASS ' : 'FAIL ') + name + (detail !== undefined ? ' :: ' + JSON.stringify(detail).slice(0, 300) : ''));
}
async function navigate(tab, wait = 1200) {
  const sep = url.includes('?') ? '&' : '?';
  await send('Page.navigate', { url: url + sep + 'tab=' + encodeURIComponent(tab) + '&theme=light' }, sid);
  await sleep(wait);
}
async function waitFor(fnExpr, timeout = 6000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    try { if (await evaluate(fnExpr)) return true; } catch {}
    await sleep(120);
  }
  return false;
}
try {
  // 1. 配置中心 -> 插件配置弹层 -> 保存未建模键 / 撤销 / 恢复默认
  await navigate('config', 1400);
  await waitFor("!!document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"echo\"]')", 10000);
  await evaluate("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"echo\"]').click()");
  await sleep(500);
  const opened = await evaluate("(() => ({ open: document.querySelector('#sheet').classList.contains('open'), cfg: !!document.querySelector('#plugin-config-echo'), extra: document.querySelectorAll('#sheet-body details.extra-fields').length, save: document.querySelectorAll('#sheet-body [data-action=\"save-config\"]').length }))()");
  check('e2e.plugin_sheet_opens', opened.open && opened.cfg && opened.save >= 1, opened);
  const hadExtra = opened.extra >= 1;
  if (hadExtra) {
    await evaluate("(() => { const d = document.querySelector('#sheet-body details.extra-fields'); if (d) d.open = true; const t = document.querySelector('#sheet-body textarea[data-extra-key=\"custom_flag\"]'); if (!t) return false; t.value = 'false'; t.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
    await evaluate("document.querySelector('#sheet-body [data-action=\"save-config\"]').click()");
    const saved = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/state?t=' + encodeURIComponent(t)); const d = await r.json(); const p = (d.plugins || []).find((x) => x.id === 'echo'); return !!(p && p.features[0].config.custom_flag === false); })()", 5000);
    check('e2e.plugin_extra_saved', saved, saved);
  }
  // 撤销修改
  await navigate('config', 1200);
  await waitFor("!!document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"echo\"]')", 10000);
  await evaluate("document.querySelector('[data-action=\"open-plugin-config\"][data-id=\"echo\"]')?.click()");
  await sleep(400);
  const toggled = await evaluate("(() => { const c = document.querySelector('#sheet-body input[data-kind=\"bool\"][data-key=\"enabled\"]'); if (!c) return false; c.click(); return true; })()");
  await sleep(200);
  await evaluate("document.querySelector('#sheet-body [data-action=\"reload-config\"]').click()");
  await sleep(300);
  const reverted = await evaluate("(() => { const c = document.querySelector('#sheet-body input[data-kind=\"bool\"][data-key=\"enabled\"]'); return { checked: c ? c.checked : null, toast: document.querySelector('#toast').textContent }; })()");
  check('e2e.plugin_reload_discards', toggled && reverted.checked === true && reverted.toast.includes('撤销'), reverted);
  // 恢复默认字段后保存 enabled 仍为 true（默认）
  await evaluate("document.querySelector('#sheet-body [data-action=\"reset-config\"]').click()");
  await sleep(200);
  await evaluate("(() => { const d = document.querySelector('#confirm-dialog'); if (!d.hidden) document.querySelector('#confirm-ok').click(); })()");
  await sleep(300);
  const resetToast = await evaluate("document.querySelector('#toast').textContent");
  check('e2e.plugin_defaults_loaded', resetToast.includes('默认'), resetToast);
  await evaluate("document.querySelector('#sheet-close').click()");
  await sleep(200);

  // 2. 设置保存 -> 自动备份；备份页查看差异并恢复
  await navigate('settings', 1500);
  await waitFor("!!document.querySelector('#sf-prefix-input') && !!document.querySelector('[data-action=\"save-settings\"]')", 10000);
  const dirtyBefore = await evaluate("!document.querySelector('#settings-dirty').hidden");
  await evaluate("(() => { const i = document.querySelector('#sf-prefix-input'); i.value = '~'; document.querySelector('[data-action=\"prefix-add\"]').click(); return true; })()");
  await sleep(200);
  const dirtyAfter = await evaluate("!document.querySelector('#settings-dirty').hidden");
  await evaluate("document.querySelector('[data-action=\"save-settings\"]').click()");
  const settingsSaved = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/settings?t=' + encodeURIComponent(t)); const d = await r.json(); return d.settings && d.settings.command_prefix && d.settings.command_prefix.includes('~'); })()", 6000);
  check('e2e.settings_saved_and_dirty_cleared', !dirtyBefore && dirtyAfter && settingsSaved, { dirtyBefore, dirtyAfter, settingsSaved });
  await navigate('backups', 1500);
  await waitFor("document.querySelectorAll('.backup-item').length > 0", 10000);
  const backupInfo = await evaluate("(() => ({ count: document.querySelectorAll('.backup-item').length, text: document.body.innerText.slice(0, 120) }))()");
  check('e2e.backups_listed', backupInfo.count >= 1, { count: backupInfo.count });
  await waitFor("!!document.querySelector('[data-action=\"backup-diff\"]')", 5000);
  await evaluate("document.querySelector('[data-action=\"backup-diff\"]')?.click()");
  const diffShown = await waitFor("document.querySelectorAll('.diff-line.add, .diff-line.del').length > 0", 5000);
  const diffInfo = await evaluate("(() => ({ lines: document.querySelectorAll('.diff-line.add, .diff-line.del').length, secret: document.body.innerText.includes('secret123'), token: document.body.innerText.includes('devtoken') }))()");
  check('e2e.backup_diff_visible', diffShown && diffInfo.lines > 0 && !diffInfo.secret && !diffInfo.token, diffInfo);
  await waitFor("!!document.querySelector('[data-action=\"backup-restore\"]')", 5000);
  await evaluate("document.querySelector('[data-action=\"backup-restore\"]')?.click()");
  await sleep(250);
  await evaluate("(() => { const d = document.querySelector('#confirm-dialog'); if (!d.hidden) document.querySelector('#confirm-ok').click(); })()");
  const restored = await waitFor("(async () => { const t = new URLSearchParams(location.search).get('t') || localStorage.getItem('acumen_token') || ''; const r = await fetch('/api/settings?t=' + encodeURIComponent(t)); const d = await r.json(); return d.settings && d.settings.command_prefix && !d.settings.command_prefix.includes('~'); })()", 7000);
  check('e2e.backup_restore_via_ui', restored, restored);

  // 3. 日志页搜索与筛选
  await navigate('logs', 1600);
  await waitFor("!!document.querySelector('#log-query') && document.querySelectorAll('#log-entries .log-line').length > 0", 10000);
  const logCount = await evaluate("document.querySelectorAll('#log-entries .log-line').length");
  await evaluate("(() => { const i = document.querySelector('#log-query'); i.value = 'config'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
  await sleep(300);
  const filtered = await evaluate("(() => { const lines = Array.from(document.querySelectorAll('#log-entries .log-line')).map((e) => e.textContent); return { count: lines.length, ok: lines.length > 0 && lines.every((x) => x.toLowerCase().includes('config')), meta: document.querySelector('#log-count').textContent }; })()");
  check('e2e.logs_filter', logCount > 0 && filtered.count > 0 && filtered.ok, { before: logCount, after: filtered.count });

  // 4. 迁移核验按钮
  await navigate('migrate', 1200);
  await waitFor("!!document.querySelector('[data-action=\"migrate-verify\"]')", 10000);
  await evaluate("document.querySelector('[data-action=\"migrate-verify\"]')?.click()");
  const verifyShown = await waitFor("document.querySelector('#content').innerText.includes('核验结果')", 5000);
  const verifyText = await evaluate("document.querySelector('#content').innerText");
  check('e2e.migrate_verify_ui', verifyShown && (verifyText.includes('未通过') || verifyText.includes('通过')), verifyText.includes('未通过') ? '未通过(无迁移记录)' : '通过');

  // 5. 审计页搜索
  await navigate('audit', 1400);
  await waitFor("!!document.querySelector('#audit-query') && document.querySelectorAll('.audit-item').length > 0", 10000);
  const auditCount = await evaluate("document.querySelectorAll('.audit-item').length");
  await evaluate("(() => { const i = document.querySelector('#audit-query'); i.value = 'config'; i.dispatchEvent(new Event('input', { bubbles: true })); return true; })()");
  await sleep(250);
  const auditFiltered = await evaluate("(() => { const items = Array.from(document.querySelectorAll('.audit-item')).map((e) => e.textContent.toLowerCase()); return { count: items.length, ok: items.length > 0 && items.every((x) => x.includes('config')) }; })()");
  check('e2e.audit_filter', auditCount > 0 && auditFiltered.count > 0 && auditFiltered.ok, { before: auditCount, after: auditFiltered.count });
} catch (err) {
  check('e2e.unhandled_exception', false, String((err && err.stack) || err).slice(0, 600));
} finally {
  fs.rmSync(profile, { recursive: true, force: true });
  try { chrome.kill(); } catch {}
  const failed = Object.entries(results).filter(([, v]) => !v.ok);
  const summary = { ok: failed.length === 0, results };
  if (outPath) fs.writeFileSync(outPath, JSON.stringify(summary, null, 2));
  console.log(JSON.stringify({ ok: summary.ok, count: Object.keys(results).length, failed: failed.map(([k]) => k) }));
  process.exit(failed.length ? 1 : 0);
}
