#!/usr/bin/env node
// 离屏卡片设计验收（Lumen Ink 2027）：
// 1. 导出 stats / oai / help 卡片 HTML 夹具（Rust 单测直接导出，无需运行宿主）。
// 2. Playwright 无头 Chromium 打开每个 HTML，检查：
//    - 品牌「知微」只在顶栏出现一次，页脚不再重复品牌文案；
//    - 统计横条榜：480 版心、36px 头像、8px 细进度条、读数条 gauge、备注与空态；
//     头像/条高/字号比例协调，文字对比度 ≥ WCAG AA，无横向溢出；
//    - 全部卡片无横向溢出、无控制台错误。
// 3. 落盘截图供人工复核。
// 运行：node scripts/verify_card_design.mjs [--out DIR] [--skip-shots]
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const args = process.argv.slice(2);
const argValue = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : ''; };
const OUT = path.resolve(argValue('--out') || path.join(os.tmpdir(), `acumen-card-verify-${process.pid}`));
const SKIP_SHOTS = args.includes('--skip-shots');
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

const checks = [];
const check = (name, ok, detail = '') => {
  checks.push({ name, ok: !!ok, detail: String(detail).slice(0, 240) });
  if (!ok) console.error('FAIL', name, detail);
};

function dumpFixtures() {
  const dirs = {
    stats: path.join(OUT, 'stats'),
    oai: path.join(OUT, 'oai'),
    help: path.join(OUT, 'help'),
  };
  for (const d of Object.values(dirs)) fs.mkdirSync(d, { recursive: true });
  const jobs = [
    ['acumen-stats', 'chart::design_dump::dump_design_compare_fixtures', { STATS_DUMP_DESIGN: '1', STATS_DUMP_DIR: dirs.stats }],
    ['acumen-oai', 'card::tests::write_preview_fixtures_when_requested', { OAI_CARD_PREVIEW_DIR: dirs.oai }],
    ['acumen-help', 'tests::write_preview_fixtures_when_requested', { HELP_CARD_PREVIEW_DIR: dirs.help }],
  ];
  for (const [pkg, testName, env] of jobs) {
    const r = spawnSync('cargo', ['test', '-q', '-p', pkg, testName, '--', '--exact'], {
      cwd: ROOT, env: { ...process.env, ...env }, encoding: 'utf8',
    });
    if (r.status !== 0) {
      throw new Error(`cargo test ${pkg} ${testName} failed:\n${(r.stdout || '') + (r.stderr || '')}`);
    }
  }
  return dirs;
}

const MEASURE_JS = () => {
  const parseColor = (s) => {
    const m = String(s).match(/rgba?\(([^)]+)\)/);
    if (!m) return null;
    const p = m[1].split(/[,\s/]+/).filter(Boolean).map(Number);
    return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1];
  };
  const lum = (c) => {
    const f = (v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
    return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
  };
  const contrast = (fg, bg) => {
    const a = lum(fg), b = lum(bg);
    return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
  };
  const bgOf = (el) => {
    let cur = el;
    while (cur && cur !== document.documentElement) {
      const c = parseColor(getComputedStyle(cur).backgroundColor);
      if (c && c[3] > 0.5) return c;
      cur = cur.parentElement;
    }
    return [255, 255, 255, 1];
  };
  const rect = (el) => el ? el.getBoundingClientRect() : null;
  const top = document.querySelector('.top');
  const foot = document.querySelector('.foot');
  const brandNames = [...document.querySelectorAll('.brand-name')].map((e) => e.textContent.trim());
  const bodyVisible = document.body.innerText || '';
  const card = document.querySelector('.card');
  const nm = document.querySelector('.row .nm');
  const row = document.querySelector('.row');
  const avw = document.querySelector('.avw');
  const track = document.querySelector('.row .track');
  const fill = document.querySelector('.row .fill');
  const val = document.querySelector('.row .val');
  const h1 = document.querySelector('.hero h1');
  const out = {
    bodyWidth: document.body.getBoundingClientRect().width,
    scrollWidth: document.body.scrollWidth,
    innerWidth: window.innerWidth,
    brandNames,
    footText: foot ? foot.textContent.trim() : '',
    footHasBrand: !!(foot && foot.textContent.includes('知微')),
    footLeft: !!document.querySelector('.foot-left, .foot-mark'),
    topBrandCount: top ? top.querySelectorAll('.brand').length : 0,
    cardWidth: card ? rect(card).width : 0,
    hasGauge: !!document.querySelector('.gauge'),
    hasNotes: !!document.querySelector('.notes'),
    hasEmpty: !!document.querySelector('.empty'),
    rows: document.querySelectorAll('.row').length,
    avatarW: avw ? rect(avw).width : 0,
    avatarH: avw ? rect(avw).height : 0,
    rowH: row ? rect(row).height : 0,
    trackH: track ? rect(track).height : 0,
    fillH: fill ? rect(fill).height : 0,
    nmFont: nm ? parseFloat(getComputedStyle(nm).fontSize) : 0,
    nmContrast: nm ? contrast(parseColor(getComputedStyle(nm).color), bgOf(nm)) : 0,
    valCount: document.querySelectorAll('.val').length,
    pctCount: document.querySelectorAll('.pct').length,
    h1Font: h1 ? parseFloat(getComputedStyle(h1).fontSize) : 0,
    h1Align: h1 ? getComputedStyle(h1).textAlign : '',
    trackedValVisible: val ? rect(val).width > 0 : false,
    visibleText: bodyVisible,
  };
  return out;
};

async function run() {
  const dirs = dumpFixtures();
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch({ headless: true });
  const page = await browser.newPage({ viewport: { width: 900, height: 900 } });
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  const shotDir = path.join(OUT, 'shots');
  if (!SKIP_SHOTS) fs.mkdirSync(shotDir, { recursive: true });
  let files = 0;
  try {
    for (const [group, dir] of Object.entries(dirs)) {
      const names = fs.readdirSync(dir).filter((n) => n.endsWith('.html')).sort();
      for (const name of names) {
        files += 1;
        const full = path.join(dir, name);
        await page.goto('file://' + full, { waitUntil: 'load' });
        const m = await page.evaluate(MEASURE_JS);
        const id = `${group}/${name.replace(/\.html$/, '')}`;
        check(`${id}:brand_once`, m.brandNames.length === 1 && m.brandNames[0] === '知微', JSON.stringify(m.brandNames));
        check(`${id}:footer_no_brand`, !m.footHasBrand && !m.footLeft, m.footText);
        check(`${id}:no_h_overflow`, m.scrollWidth <= Math.ceil(m.bodyWidth) + 1, `${m.scrollWidth}/${m.bodyWidth}`);
        check(`${id}:no_js_errors`, errors.length === 0, errors.join(' | '));
        if (group === 'stats' && /-bar\.html$/.test(name)) {
          check(`${id}:canvas_480`, Math.round(m.bodyWidth) === 480, m.bodyWidth);
          check(`${id}:avatar_36`, Math.round(m.avatarW) === 36 && Math.round(m.avatarH) === 36, `${m.avatarW}x${m.avatarH}`);
          check(`${id}:slim_bar_8`, Math.round(m.trackH) === 8 && Math.round(m.fillH) === 8, `${m.trackH}/${m.fillH}`);
          check(`${id}:avatar_bar_ratio`, m.avatarW >= m.trackH * 4, `${m.avatarW} vs ${m.trackH}`);
          check(`${id}:row_balanced`, m.rowH > 0 && m.avatarW / m.rowH >= 0.5, `${m.avatarW}/${m.rowH}`);
          check(`${id}:rows_8`, m.rows === 8, m.rows);
          check(`${id}:values_and_pcts`, m.valCount === 8 && m.pctCount === 8 && m.trackedValVisible, `${m.valCount}/${m.pctCount}`);
          check(`${id}:top_info`, m.hasGauge && m.hasNotes && m.h1Align === 'start' && m.h1Font >= 25, `${m.hasGauge}/${m.hasNotes}/${m.h1Align}/${m.h1Font}`);
          check(`${id}:name_aa`, m.nmFont >= 14 && m.nmContrast >= 4.5, `${m.nmFont}px ${m.nmContrast.toFixed(2)}`);
        }
        if (group === 'stats' && /-bar-wide\.html$/.test(name)) {
          check(`${id}:wide_640`, Math.round(m.bodyWidth) === 640, m.bodyWidth);
          check(`${id}:rows_5`, m.rows === 5, m.rows);
          check(`${id}:avatar_36`, Math.round(m.avatarW) === 36, m.avatarW);
        }
        if (group === 'stats' && /-bar-noav\.html$/.test(name)) {
          check(`${id}:no_avatar`, m.avatarW === 0, m.avatarW);
          check(`${id}:rows_5`, m.rows === 5, m.rows);
        }
        if (group === 'stats' && /-bar-empty\.html$/.test(name)) {
          check(`${id}:empty_state`, m.hasEmpty && m.rows === 0, `${m.hasEmpty}/${m.rows}`);
        }
        if (!SKIP_SHOTS && (name.startsWith('v167-bar') || name.startsWith('lumen-bar') || name === 'mist-bar.html' || name === 'parchment-bar.html' ||
            (group === 'oai' && (name === 'chat-light.html' || name === 'chat-dark.html' || name === 'help-light.html')) ||
            (group === 'help' && (name === 'overview-light.html' || name === 'overview-dark.html')))) {
          const height = await page.evaluate(() => document.body.getBoundingClientRect().height);
          await page.setViewportSize({ width: Math.ceil(m.bodyWidth), height: Math.max(200, Math.ceil(height)) });
          await page.screenshot({ path: path.join(shotDir, `${group}-${name.replace(/\.html$/, '.png')}`), fullPage: true });
          await page.setViewportSize({ width: 900, height: 900 });
        }
      }
    }
  } finally {
    await browser.close();
  }
  const passed = checks.filter((c) => c.ok).length;
  const summary = { passed, total: checks.length, files, out: OUT, checks };
  console.log(JSON.stringify(summary, null, 2));
  if (passed !== checks.length) process.exit(1);
}

run().catch((e) => { console.error(e); process.exit(1); });
