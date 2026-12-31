#!/usr/bin/env node
// 控制台回归：插件配置页 / 面板中长文本必须自动换行，不得溢出卡片或出现裁切文本。
// 运行：NODE_PATH=$(npm root -g) node scripts/verify_panel_wrap.mjs [--url ...] [--root ~/acumen]
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';

const args = process.argv.slice(2);
const argValue = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : ''; };
const require = createRequire(import.meta.url);
function loadPlaywright() {
  for (const cand of [
    process.env.PLAYWRIGHT_MODULE,
    'playwright',
    '/data/data/com.termux/files/usr/lib/node_modules/playwright',
    path.join(os.homedir(), '.npm-global/lib/node_modules/playwright'),
  ].filter(Boolean)) {
    try { return require(cand); } catch (e) { /* next */ }
  }
  throw new Error('找不到 playwright');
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
  if (!ok) console.error('FAIL', name, String(detail).slice(0, 240));
};

async function waitReady(page, url) {
  await page.goto(url, { waitUntil: 'domcontentloaded' });
  await page.waitForFunction(() => document.body && document.body.dataset.boot === 'ready', null, { timeout: 15000 });
  await page.waitForSelector('.shell', { timeout: 15000 });
}

async function overflowReport(page) {
  return await page.evaluate(() => {
    const out = [];
    const body = document.querySelector('.sheet-body');
    if (!body) return [{ k: 'no-sheet-body' }];
    const br = body.getBoundingClientRect();
    if (body.scrollWidth > body.clientWidth + 1) out.push({ k: 'sheet-scroll', sw: body.scrollWidth, cw: body.clientWidth });
    for (const scope of body.querySelectorAll('.card, .alert, .cfg-group')) {
      if (!scope.offsetParent) continue;
      const cr = scope.getBoundingClientRect();
      if (cr.right > br.right + 1 || cr.left < br.left - 1) out.push({ k: 'scope-outside', cls: String(scope.className).slice(0, 30), right: Math.round(cr.right), limit: Math.round(br.right) });
      for (const el of scope.querySelectorAll('*')) {
        if (!el.offsetParent) continue;
        const r = el.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        const txt = (el.textContent || '').trim();
        if (r.right > cr.right + 1 || r.left < cr.left - 1) {
          out.push({ k: 'outside-card', el: el.tagName + '.' + String(el.className).slice(0, 36), text: txt.slice(0, 56), right: Math.round(r.right), limit: Math.round(cr.right) });
        }
        const st = getComputedStyle(el);
        if (txt && el.children.length === 0 && el.scrollWidth > el.clientWidth + 2 && st.overflowX === 'visible' && st.whiteSpace === 'nowrap') {
          out.push({ k: 'nowrap-clip', el: el.tagName + '.' + String(el.className).slice(0, 36), text: txt.slice(0, 56), sw: el.scrollWidth, cw: el.clientWidth });
        }
      }
    }
    return out;
  });
}

async function openPlugin(page, name) {
  const row = page.locator('.plugin-row').filter({ hasText: name }).first();
  if (!(await row.count())) return false;
  await row.scrollIntoViewIfNeeded().catch(() => {});
  await row.click({ timeout: 5000 });
  await page.waitForSelector('.sheet', { timeout: 5000 });
  await page.waitForTimeout(120);
  return true;
}

async function closeSheet(page) {
  for (let i = 0; i < 3 && (await page.locator('.sheet').count()); i++) {
    await page.keyboard.press('Escape');
    await page.waitForTimeout(100);
  }
  if (await page.locator('.sheet').count()) {
    await page.locator('.sheet .sheet-head-actions .icon-btn').last().click({ force: true }).catch(() => {});
    await page.waitForTimeout(100);
  }
}

async function main() {
  const url = resolveUrl();
  const browser = await chromium.launch({ headless: true });
  const errors = [];
  try {
    const ctx = await browser.newContext({ viewport: { width: 360, height: 800 }, isMobile: true, hasTouch: true });
    const page = await ctx.newPage();
    page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
    page.on('pageerror', (e) => errors.push(String(e)));
    await waitReady(page, url);
    const lib = page.locator('[aria-label="功能"]:visible').first();
    await lib.click();
    await page.waitForSelector('.library', { timeout: 10000 });

    // 1) 配置工作台卡片（GLES manages_config、OAI/AMBIENT 专页提示卡片）：长文本不得溢出
    for (const name of ['GLES 仓库', 'OAI Agent', '搭话 Agent']) {
      if (!(await openPlugin(page, name))) continue;
      const rep = await overflowReport(page);
      check(`config_wrap:${name}`, rep.length === 0, JSON.stringify(rep.slice(0, 3)));
      await closeSheet(page);
    }

    // 2) 声明式面板：长模板 / 模型列表 / 留档 / 状态值全部自动换行且卡片不出界
    for (const name of ['潜水清理', '入群欢迎', 'AI 资讯', '表情包', 'OAI Agent']) {
      if (!(await openPlugin(page, name))) continue;
      const tab = page.locator('.sheet-tabs .seg-item').filter({ hasText: '面板' });
      if (await tab.count()) {
        await tab.click();
        await page.waitForTimeout(150);
        const rep0 = await overflowReport(page);
        check(`panels_tab_wrap:${name}`, rep0.length === 0, JSON.stringify(rep0.slice(0, 3)));
        const open = page.locator('.sheet-body .panel-card .btn').first();
        if (await open.count()) {
          await open.click();
          await page.waitForTimeout(1400);
          const rep = await overflowReport(page);
          check(`panel_wrap:${name}`, rep.length === 0, JSON.stringify(rep.slice(0, 3)));
          const longText = await page.locator('.sheet-body .friendly-text').count();
          if (['潜水清理', '入群欢迎', '表情包', 'OAI Agent'].includes(name)) check(`panel_long_text_blocks:${name}`, longText > 0, longText);
        }
      }
      await closeSheet(page);
    }
    check('no_console_errors', errors.length === 0, errors.join(' | ').slice(0, 200));
    await ctx.close();
  } finally {
    await browser.close();
  }
  const passed = checks.filter((c) => c.ok).length;
  const summary = { url: url.replace(/t=[^&]+/, 't=<redacted>'), passed, total: checks.length, checks };
  if (process.env.PANEL_WRAP_REPORT) fs.writeFileSync(process.env.PANEL_WRAP_REPORT, JSON.stringify(summary, null, 2) + '\n');
  console.log(JSON.stringify(summary, null, 2));
  if (passed !== checks.length) process.exit(1);
}

main().catch((e) => { console.error(e); process.exit(1); });
