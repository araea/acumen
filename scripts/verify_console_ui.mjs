#!/usr/bin/env node
// 离屏无头浏览器端到端验收：任务页 <-> 待处理回执入口、移动端 Dock、桌面轨、设计令牌与响应式溢出。
// 运行：
//   NODE_PATH=$(npm root -g) node scripts/verify_console_ui.mjs [--root ~/acumen] [--url http://.../?t=...]
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const args = process.argv.slice(2);
const argValue = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : ''; };
const require = createRequire(import.meta.url);
function loadPlaywright() {
  const candidates = [
    process.env.PLAYWRIGHT_MODULE,
    'playwright',
    '/data/data/com.termux/files/usr/lib/node_modules/playwright',
    path.join(os.homedir(), '.npm-global/lib/node_modules/playwright'),
  ].filter(Boolean);
  let lastErr;
  for (const cand of candidates) {
    try { return require(cand); } catch (e) { lastErr = e; }
  }
  throw new Error('找不到 playwright：' + (lastErr && lastErr.message));
}
const { chromium } = loadPlaywright();

function resolveUrl() {
  const explicit = argValue('--url') || process.env.ACUMEN_CONSOLE_URL;
  if (explicit) return explicit;
  const root = argValue('--root') || process.env.ACUMEN_HOME || path.join(os.homedir(), 'acumen');
  const p = path.join(root, 'state', 'console-url.txt');
  if (!fs.existsSync(p)) throw new Error('找不到控制台地址：' + p);
  return fs.readFileSync(p, 'utf8').trim();
}

const checks = [];
const check = (name, ok, detail = '') => {
  checks.push({ name, ok: !!ok, detail: String(detail).slice(0, 240) });
  if (!ok) console.error('FAIL', name, detail);
};

async function waitReady(page, url) {
  await page.goto(url, { waitUntil: 'domcontentloaded' });
  await page.waitForFunction(() => document.body && document.body.dataset.boot === 'ready', null, { timeout: 15000 });
  await page.waitForSelector('.shell', { timeout: 15000 });
}

async function noOverflow(page, label) {
  const info = await page.evaluate(() => ({
    sw: document.documentElement.scrollWidth,
    iw: window.innerWidth,
    tokens: ['--state-hover', '--ease-emphasized', '--scrim', '--control-h', '--focus-ring']
      .filter((k) => !getComputedStyle(document.documentElement).getPropertyValue(k).trim()),
  }));
  check(`layout_${label}`, info.sw <= info.iw + 1, `${info.sw}/${info.iw}`);
  check(`tokens_${label}`, info.tokens.length === 0, info.tokens.join(','));
}

async function clickByText(page, selector, text) {
  const loc = page.locator(selector).filter({ hasText: text }).first();
  await loc.waitFor({ state: 'visible', timeout: 8000 });
  const t0 = Date.now();
  await loc.click();
  return Date.now() - t0;
}

async function mainPageFlow(browser, url) {
  const errors = [];
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const page = await context.newPage();
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  page.on('pageerror', (e) => errors.push(String(e)));

  await waitReady(page, url);
  await page.waitForSelector('.hero', { timeout: 10000 });
  await noOverflow(page, 'desktop_home');

  // 1) 首页「待处理回执」指标 -> 运行状态/待处理回执页
  const homeClick = await clickByText(page, '.metric', '待处理回执');
  await page.waitForSelector('.recovery-page', { timeout: 10000 });
  const activeOnRecovery = (await page.locator('.task-view-nav .seg-item.on').innerText()).replace(/\s+/g, '');
  check('home_metric_opens_recovery', activeOnRecovery.includes('待处理回执'), activeOnRecovery);
  check('home_metric_click_fast', homeClick < 1500, `${homeClick}ms`);
  await noOverflow(page, 'desktop_recovery');

  // 2) 桌面左侧轨「任务」-> 任务页必须能看到待处理回执入口
  await page.locator('.rail-nav .nav-item[aria-label="任务"]').click();
  await page.waitForSelector('.jobs-page', { timeout: 10000 });
  check('desktop_jobs_has_task_nav', await page.locator('.task-view-nav').count() > 0);
  check('desktop_jobs_has_receipt_entry', await page.locator('.receipt-entry').count() > 0);
  await noOverflow(page, 'desktop_jobs');
  await page.locator('.receipt-entry').click();
  await page.waitForSelector('.recovery-page', { timeout: 10000 });
  check('desktop_receipt_entry_opens_recovery', (await page.locator('.recovery-page').count()) > 0);

  // 3) 任务视图分段切换
  await page.locator('.task-view-nav .seg-item').filter({ hasText: '后台任务' }).click();
  await page.waitForSelector('.jobs-page', { timeout: 10000 });
  check('desktop_seg_back_to_jobs', true);

  // 4) 视频解析配置页：平台为可勾选网格且默认全开，不再要求逐个输入回车
  await page.locator('.rail-nav .nav-item[aria-label="功能"]').click();
  await page.waitForSelector('.library', { timeout: 10000 });
  const videoRow = page.locator('.plugin-row').filter({ hasText: '视频解析' }).first();
  if (await videoRow.count()) {
    await videoRow.click();
    await page.waitForSelector('.sheet', { timeout: 10000 });
    const platformField = page.locator('.cf-field').filter({ hasText: '启用平台' }).first();
    await platformField.waitFor({ state: 'visible', timeout: 10000 });
    const chips = platformField.locator('.cf-choice-chip');
    const chipCount = await chips.count();
    const checked = await platformField.locator('.cf-choice-chip[aria-checked="true"]').count();
    const tagInputs = await platformField.locator('.cf-tags input').count();
    check('video_platform_grid_present', chipCount === 22, chipCount);
    check('video_platform_all_enabled_by_default', checked === 22, checked);
    check('video_platform_no_manual_enter_input', tagInputs === 0, tagInputs);
    const fieldText = await platformField.innerText();
    check('video_platform_select_all_controls', fieldText.includes('全选') || fieldText.includes('清空'), fieldText.slice(0, 80));
    await page.locator('.sheet-head-actions .icon-btn[aria-label="关闭"]').click();
    await page.waitForSelector('.sheet', { state: 'detached', timeout: 5000 }).catch(() => {});
  }
  check('desktop_no_console_errors', errors.length === 0, errors.join(' | '));
  await context.close();
}

async function mobilePageFlow(browser, url) {
  const errors = [];
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  const page = await context.newPage();
  page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
  page.on('pageerror', (e) => errors.push(String(e)));

  await waitReady(page, url);
  await page.waitForSelector('.hero', { timeout: 10000 });
  await noOverflow(page, 'mobile_home');
  check('mobile_dock_visible', await page.locator('.dock').isVisible());

  // 1) 底部导航「任务」进入，必须能找到待处理回执入口
  await page.locator('.dock-item[aria-label="任务"]').click();
  await page.waitForSelector('.jobs-page', { timeout: 10000 });
  check('mobile_jobs_has_receipt_entry', await page.locator('.receipt-entry').count() > 0);
  const tabText = (await page.locator('.task-view-nav').innerText()).replace(/\s+/g, '');
  check('mobile_jobs_task_nav_has_receipts', tabText.includes('待处理回执'), tabText);
  const activeDock = await page.locator('.dock-item.on').getAttribute('aria-label');
  check('mobile_jobs_dock_active', activeDock === '任务', activeDock);
  await noOverflow(page, 'mobile_jobs');

  // 2) 任务页 -> 待处理回执
  const clickMs = await clickByText(page, '.task-view-nav .seg-item', '待处理回执');
  await page.waitForSelector('.recovery-page', { timeout: 10000 });
  check('mobile_task_tab_opens_recovery', (await page.locator('.recovery-page').count()) > 0);
  check('mobile_tab_click_fast', clickMs < 1500, `${clickMs}ms`);
  const activeDockRecovery = await page.locator('.dock-item.on').getAttribute('aria-label');
  check('mobile_recovery_dock_group', activeDockRecovery === '任务', activeDockRecovery);
  await noOverflow(page, 'mobile_recovery');

  // 3) 返回任务页
  await page.locator('.task-view-nav .seg-item').filter({ hasText: '后台任务' }).click();
  await page.waitForSelector('.jobs-page', { timeout: 10000 });
  check('mobile_seg_returns_jobs', true);

  // 4) 首页指标进入回执页
  await page.locator('.dock-item[aria-label="首页"]').click();
  await page.waitForSelector('.hero', { timeout: 10000 });
  await clickByText(page, '.metric', '待处理回执');
  await page.waitForSelector('.recovery-page', { timeout: 10000 });
  check('mobile_home_metric_opens_recovery', true);
  check('mobile_no_console_errors', errors.length === 0, errors.join(' | '));
  await context.close();
}

async function backgroundPolling(browser, url) {
  const errors = [];
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const p1 = await context.newPage();
  const p2 = await context.newPage();
  for (const p of [p1, p2]) {
    p.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
    p.on('pageerror', (e) => errors.push(String(e)));
  }
  await Promise.all([waitReady(p1, url), waitReady(p2, url)]);
  await p1.waitForSelector('.hero');
  // 切换到另一个页面，让 p1 进入后台；等待超过一个轮询周期后确认状态仍可正常使用。
  await p2.bringToFront();
  await p2.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await new Promise((r) => setTimeout(r, 4500));
  await p1.bringToFront();
  const alive = await p1.locator('.hero').count();
  check('offscreen_background_polling', alive > 0 && errors.length === 0, errors.join(' | '));
  await context.close();
}

async function main() {
  const url = resolveUrl();
  const browser = await chromium.launch({ headless: true });
  const t0 = Date.now();
  try {
    await mainPageFlow(browser, url);
    await mobilePageFlow(browser, url);
    await backgroundPolling(browser, url);
  } finally {
    await browser.close();
  }
  const passed = checks.filter((c) => c.ok).length;
  const summary = { url: url.replace(/t=[^&]+/, 't=<redacted>'), passed, total: checks.length, elapsed_ms: Date.now() - t0, checks };
  if (process.env.ACUMEN_UI_REPORT) fs.writeFileSync(process.env.ACUMEN_UI_REPORT, JSON.stringify(summary, null, 2) + '\n');
  console.log(JSON.stringify(summary, null, 2));
  if (passed !== checks.length) process.exit(1);
}

main().catch((e) => { console.error(e); process.exit(1); });
