import { spawn } from 'node:child_process';
import fs from 'node:fs';
const url = process.argv[2];
const origin = new URL(url).origin;
const port = 9313;
const profile = '/data/data/com.termux/files/usr/tmp/rcpt-' + process.pid;
fs.rmSync(profile, { recursive: true, force: true });
fs.mkdirSync(profile, { recursive: true });
const chrome = spawn('/data/data/com.termux/files/usr/bin/chromium-browser', ['--headless', '--disable-gpu', '--no-sandbox', '--hide-scrollbars', '--remote-debugging-port=' + port, '--user-data-dir=' + profile, 'about:blank'], { stdio: 'ignore' });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
for (let i = 0; i < 150; i++) { try { const r = await fetch('http://127.0.0.1:' + port + '/json/version'); if (r.ok) break; } catch {} await sleep(100); }
const v = await (await fetch('http://127.0.0.1:' + port + '/json/version')).json();
const ws = new WebSocket(v.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });
let seq = 0;
const pending = new Map();
ws.onmessage = (ev) => {
  const m = JSON.parse(ev.data);
  if (m.id && pending.has(m.id)) {
    const p = pending.get(m.id);
    pending.delete(m.id);
    if (m.error) p.rej(new Error(JSON.stringify(m.error)));
    else p.res(m.result);
  }
};
function send(method, params = {}, sid) {
  const id = ++seq;
  return new Promise((res, rej) => { pending.set(id, { res, rej }); ws.send(JSON.stringify({ id, method, params, sessionId: sid })); });
}
const t = await send('Target.createTarget', { url: 'about:blank' });
const sid = (await send('Target.attachToTarget', { targetId: t.targetId, flatten: true })).sessionId;
await send('Page.enable', {}, sid);
await send('Runtime.enable', {}, sid);
await send('Emulation.setDeviceMetricsOverride', { width: 390, height: 844, deviceScaleFactor: 2, mobile: true }, sid);
async function ev(x) { const r = await send('Runtime.evaluate', { expression: x, returnByValue: true, awaitPromise: true }, sid); if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails)); return r.result.value; }
await send('Page.navigate', { url }, sid);
await sleep(1800);
const results = {};
function check(name, cond, detail) { results[name] = { ok: !!cond, detail }; console.log((cond ? 'PASS ' : 'FAIL ') + name + ' :: ' + JSON.stringify(detail).slice(0, 200)); }
const a = await ev("(() => { const b = document.querySelector('#badge-failed'); return ({ badge: b.textContent, hidden: b.hidden, tag: b.tagName, label: b.getAttribute('aria-label'), title: b.title, toast: document.querySelector('#toast').className }); })()");
check('rcpt.badge_counts_active', a.badge.includes('2') && !a.hidden && !a.toast.includes('show'), a);
check('rcpt.badge_is_clear_button', a.tag === 'BUTTON' && a.badge.includes('未送达') && (a.label || '').includes('发送失败') && (a.title || '').includes('点开查看'), a);
await ev("document.querySelector('#badge-failed').click()");
await sleep(1300);
const jump = await ev("(() => { const sec = document.querySelector('#failed-section'); const r = sec ? sec.getBoundingClientRect() : null; const body = document.body.innerText; return ({ tabRecovery: document.body.dataset.tab === 'recovery', section: !!sec, top: r ? Math.round(r.top) : 9999, inView: !!r && r.top >= 0 && r.top < window.innerHeight, focusId: document.activeElement && document.activeElement.tagName, text: body, chips: Array.from(document.querySelectorAll('.fail-chip')).map((x) => x.textContent.trim()), cards: document.querySelectorAll('[data-action=receipt-retry]').length, quotes: document.querySelectorAll('.receipt-quote').length, tech: document.querySelectorAll('.receipt-tech').length, alert: !!document.querySelector('.recovery-alert'), action: document.querySelector('[data-action=scroll-failed]') ? 1 : 0 }); })()");
check('rcpt.badge_jumps_to_failures', jump.tabRecovery && jump.section && jump.inView, { top: jump.top, inView: jump.inView });
check('rcpt.human_reasons_explained', jump.text.includes('连接短暂不稳定') && jump.text.includes('媒体文件未上传') && jump.text.includes('不会重复发送') && jump.text.includes('未送达的消息'), jump.cards);
check('rcpt.failure_cards_rich', jump.cards === 2 && jump.quotes === 2 && jump.tech >= 2 && jump.alert, { cards: jump.cards, quotes: jump.quotes, tech: jump.tech, alert: jump.alert });
check('rcpt.failure_filter_chips', jump.chips.length >= 3 && jump.chips.some((x) => x.includes('连接短暂不稳定')) && jump.chips.some((x) => x.includes('媒体文件未上传')), jump.chips);
const filt = await ev("(() => { const c = document.querySelector('.fail-chip[data-key=media]'); if (!c) return { ok: false }; c.click(); return { ok: true }; })()");
await sleep(500);
const afterFilter = await ev("({ dismiss: document.querySelectorAll('[data-action=receipt-dismiss]').length, active: (document.querySelector('.fail-chip.active') || {}).textContent || '' })");
check('rcpt.failure_filter_works', filt.ok && afterFilter.dismiss === 1 && afterFilter.active.includes('媒体'), afterFilter);
await ev("(() => { const c = document.querySelector('.fail-chip[data-key=all]'); if (c) c.click(); })()");
await sleep(400);
const restored = await ev("document.querySelectorAll('[data-action=receipt-dismiss]').length");
check('rcpt.failure_filter_restored', restored === 2, restored);
await send('Page.navigate', { url: origin + '/?tab=recovery' }, sid);
await sleep(2200);
const b = await ev("({ dismiss: document.querySelectorAll('[data-action=receipt-dismiss]').length, all: document.querySelectorAll('[data-action=dismiss-all-failed]').length })");
check('rcpt.recovery_lists_active', b.dismiss === 2 && b.all === 1, b);
await ev("document.querySelector('[data-action=receipt-dismiss]').click()");
await sleep(900);
const c = await ev("({ badge: document.querySelector('#badge-failed').textContent, hidden: document.querySelector('#badge-failed').hidden, dismiss: document.querySelectorAll('[data-action=receipt-dismiss]').length })");
check('rcpt.dismiss_one', c.badge.includes('1') && !c.hidden && c.dismiss === 1, c);
await ev("document.querySelector('[data-action=dismiss-all-failed]').click()");
await sleep(250);
const d = await ev("({ dlg: !document.querySelector('#confirm-dialog').hidden, title: document.querySelector('#confirm-title').textContent })");
check('rcpt.dismiss_all_confirm', d.dlg && d.title.includes(String.fromCharCode(24573)), d);
await ev("document.querySelector('#confirm-ok').click()");
await sleep(1100);
const e = await ev("({ hidden: document.querySelector('#badge-failed').hidden, dismiss: document.querySelectorAll('[data-action=receipt-dismiss]').length, history: document.querySelectorAll('.dismissed-history').length, summary: document.querySelector('.dismissed-history summary') ? document.querySelector('.dismissed-history summary').textContent : '' })");
check('rcpt.dismiss_all_clears_badge', e.hidden && e.dismiss === 0 && e.history === 1 && e.summary.length > 0, e);

async function shot(name) {
  const dir = process.env.RCPT_SHOT_DIR || '';
  if (!dir) return;
  const r = await send('Page.captureScreenshot', { format: 'png' }, sid);
  fs.writeFileSync(dir.replace(/\/$/, '') + '/' + name, Buffer.from(r.data, 'base64'));
}

const u0 = await ev("(() => { const sec = document.querySelector('#unresolved-section'); if (!sec) return { missing: true }; return { reconcile: sec.querySelectorAll('[data-action=receipt-reconcile]').length, quiet: sec.querySelectorAll('[data-action=receipt-quiet]').length, text: sec.innerText, hasFile: sec.innerText.includes('演示视频样本.mp4'), rawMarker: sec.innerText.includes('__file__:'), btnHeights: [...sec.querySelectorAll('button')].map(b => Math.round(b.getBoundingClientRect().height)), btnInfo: [...sec.querySelectorAll('button')].map(b => ({ h: Math.round(b.getBoundingClientRect().height), cls: b.className, t: b.textContent.trim().slice(0,12) })) }; })()");
check('rcpt.unresolved_lists_unknown_and_pending_with_preview', !u0.missing && u0.reconcile === 2 && u0.quiet === 2 && u0.hasFile && !u0.rawMarker && u0.text.includes('待核对文本样本') && u0.text.includes('无需你手动确认'), { reconcile: u0.reconcile, quiet: u0.quiet, hasFile: u0.hasFile, rawMarker: u0.rawMarker });
check('rcpt.unresolved_buttons_touch_44px', Array.isArray(u0.btnHeights) && u0.btnHeights.length >= 4 && u0.btnHeights.every((h) => h >= 44), u0.btnInfo || u0.btnHeights);
await ev("window.scrollTo({top: Math.max(0, window.scrollY + document.querySelector('#unresolved-section').getBoundingClientRect().top - 76), behavior: 'auto'})");
await sleep(250);
await shot('receipts-unresolved-light.png');
const origTheme = await ev("document.documentElement.dataset.theme || 'light'");
await ev("document.documentElement.dataset.theme='dark'");
await sleep(200);
await shot('receipts-unresolved-dark.png');
await ev("document.documentElement.dataset.theme='" + origTheme + "'");

await send('Page.navigate', { url: origin + '/?tab=home' }, sid);
await sleep(1800);
const hm = await ev("(() => { const info = document.querySelector('.home-alerts .home-alert.info'); const errProbe = document.createElement('span'); errProbe.style.color = 'var(--md-error)'; document.body.appendChild(errProbe); const errColor = getComputedStyle(errProbe).color; errProbe.remove(); const infoColor = info ? getComputedStyle(info).color : ''; const bun = document.querySelector('#badge-unresolved'); return { hasInfo: !!info, infoText: info ? info.innerText : '', redAlerts: document.querySelectorAll('.home-alerts .home-alert:not(.info)').length, infoColor, errColor, bunErr: bun ? bun.classList.contains('err-badge') : true }; })()");
check('rcpt.home_pending_is_neutral_not_red_alert', hm.hasInfo && hm.redAlerts === 0 && hm.infoColor && hm.infoColor !== hm.errColor && hm.infoText.includes('正在核对') && hm.infoText.includes('无需你确认'), hm);
await shot('receipts-home-pending-light.png');

await ev("document.querySelector('.home-alerts .home-alert.info').click()");
await sleep(1800);
const jumpedUn = await ev("(() => { const sec = document.querySelector('#unresolved-section'); const r = sec ? sec.getBoundingClientRect() : null; return { tab: document.body.dataset.tab, top: r ? Math.round(r.top) : -999, inView: !!r && r.top >= 0 && r.top < innerHeight, focusH2: !!(document.activeElement && document.activeElement.tagName === 'H2' && sec && sec.contains(document.activeElement)) }; })()");
check('rcpt.home_pending_click_lands_on_unresolved_section', jumpedUn.tab === 'recovery' && jumpedUn.inView && jumpedUn.focusH2, jumpedUn);

await ev("document.querySelector('#unresolved-section [data-action=receipt-quiet]').click()");
await sleep(1000);
const afterOneQuiet = await ev("(async () => { const st = await fetch('/api/state').then(r => r.json()); return { quiet: document.querySelectorAll('#unresolved-section [data-action=receipt-quiet]').length, unresolved: st.receipts_summary.unresolved, badge: document.querySelector('#badge-unresolved').textContent, badgeHidden: document.querySelector('#badge-unresolved').hidden }; })()");
check('rcpt.quiet_one_pending_updates_badge_immediately', afterOneQuiet.quiet === 1 && afterOneQuiet.unresolved === 1 && afterOneQuiet.badge.includes('1') && !afterOneQuiet.badgeHidden, afterOneQuiet);

await ev("document.querySelector('#unresolved-section [data-action=dismiss-all-scope]').click()");
await sleep(300);
const qdlg = await ev("({ open: !document.querySelector('#confirm-dialog').hidden, title: document.querySelector('#confirm-title').textContent })");
check('rcpt.quiet_all_pending_confirm_dialog', qdlg.open, qdlg);
await ev("document.querySelector('#confirm-ok').click()");
await sleep(1300);
const afterAllQuiet = await ev("(async () => { const st = await fetch('/api/state').then(r => r.json()); return { quiet: document.querySelectorAll('#unresolved-section [data-action=receipt-quiet]').length, reconcile: document.querySelectorAll('#unresolved-section [data-action=receipt-reconcile]').length, unresolved: st.receipts_summary.unresolved, failed: st.receipts_summary.failed, bunHidden: document.querySelector('#badge-unresolved').hidden }; })()");
check('rcpt.quiet_all_clears_unresolved_and_top_badge', afterAllQuiet.quiet === 0 && afterAllQuiet.reconcile === 0 && afterAllQuiet.unresolved === 0 && afterAllQuiet.failed === 0 && afterAllQuiet.bunHidden, afterAllQuiet);

await send('Page.navigate', { url: origin + '/?tab=home' }, sid);
await sleep(1600);
const hmClean = await ev("({ homeAlerts: !!document.querySelector('.home-alerts'), workAlert: !!document.querySelector('.home-alert'), bodyHasPending: document.querySelector('.home-page') ? document.querySelector('.home-page').innerText.includes('条消息待确认') : true })");
check('rcpt.home_clean_after_all_cleared', !hmClean.homeAlerts && !hmClean.workAlert && !hmClean.bodyHasPending, hmClean);
await shot('receipts-home-clean-light.png');

const failed = Object.entries(results).filter(([, v]) => !v.ok);
if (process.argv[3]) fs.writeFileSync(process.argv[3], JSON.stringify({ ok: failed.length === 0, results }, null, 2));
console.log(JSON.stringify({ ok: failed.length === 0, count: Object.keys(results).length }));
fs.rmSync(profile, { recursive: true, force: true });
chrome.kill();
process.exit(failed.length ? 1 : 0);
