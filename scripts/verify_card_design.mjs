#!/usr/bin/env node
// 离屏卡片设计验收（Lumen Ink 2027 旧版 + Lumen Folio 2030 OAI 镜像与交互舞台）：
// 1. 导出 stats / oai / help 卡片夹具（Rust 单测直接导出，无需运行宿主）。
//    stats 横条排行榜已回归 V1 v1.167 原生直绘 PNG（verify_stats_v167.py 校验）；
//    oai 回复卡片已升级为 Folio 2030 原生直绘（verify_card_folio.py 校验 PNG/审计/性能），
//    本脚本继续校验其余 HTML 卡片的 DOM 约束，并验证 OAI 的 HTML 镜像与交互舞台。
// 2. Playwright 无头 Chromium 打开每个 HTML，检查：
//    - 品牌「知微」只在顶栏出现一次，页脚不再重复品牌文案；
//    - 全部卡片无横向溢出、无控制台错误；
//    - HTML 镜像与 PNG 同几何（由 Rust 排版 IR 投影）。
// 3. 组装并验证交互舞台 stage.html：
//    - 卡片切换、明暗切换、重播入场动画（墨迹落纸）、键盘快捷键（←/→/T/R）；
//    - prefers-reduced-motion 下动画关闭；无横向溢出。
// 4. 落盘截图供人工复核。
// 运行：node scripts/verify_card_design.mjs [--out DIR] [--skip-shots] [--skip-stage]
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { createRequire } from 'node:module';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const args = process.argv.slice(2);
const argValue = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : ''; };
const defaultTmp = process.env.TMPDIR || path.join(os.homedir(), 'tmp');
const OUT = path.resolve(argValue('--out') || path.join(defaultTmp, `acumen-card-verify-${process.pid}`));
const SKIP_SHOTS = args.includes('--skip-shots');
const SKIP_STAGE = args.includes('--skip-stage');
const require = createRequire(import.meta.url);

// WebUI 站点图标权威标记（与 scripts/make-icons.py 生成的 #i-logo 同源）
function webuiLogoInner() {
  const html = fs.readFileSync(path.join(ROOT, 'res/console/index.html'), 'utf8');
  const m = html.match(/<symbol id="i-logo" viewBox="0 0 64 64">([\s\S]*?)<\/symbol>/);
  if (!m) throw new Error('missing #i-logo symbol in res/console/index.html');
  return m[1];
}
const WEBUI_LOGO_INNER = webuiLogoInner();
// 浏览器 innerHTML 会把 SVG 空元素展开成成对标签（<rect/> → <rect></rect>）；比对前做语义归一。
const normalizeSvgMarkup = (s) => String(s)
  .replace(/\s+/g, '')
  .replace(/<\/(rect|path|circle|line|ellipse|polygon|polyline)>/g, '')
  .replace(/\/>/g, '>');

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
  const env = { ...process.env };
  if (!env.CARGO_TARGET_DIR) env.CARGO_TARGET_DIR = path.join(os.homedir(), '.cache/araea/acumen-target');
  env.CARGO_NET_OFFLINE = env.CARGO_NET_OFFLINE || 'true';
  env.SOURCE_DATE_EPOCH = env.SOURCE_DATE_EPOCH || '1767225600';
  const jobs = [
    ['acumen-stats', 'chart::design_dump::dump_design_compare_fixtures', { STATS_DUMP_DESIGN: '1', STATS_DUMP_DIR: dirs.stats }],
    ['acumen-oai', 'card::tests::write_preview_fixtures_when_requested', { OAI_CARD_PREVIEW_DIR: dirs.oai, OAI_CARD_VARIANTS: '1' }],
    ['acumen-help', 'tests::write_preview_fixtures_when_requested', { HELP_CARD_PREVIEW_DIR: dirs.help }],
  ];
  for (const [pkg, testName, extra] of jobs) {
    const r = spawnSync('cargo', ['test', '--locked', '--offline', '-q', '-p', pkg, testName, '--', '--exact'], {
      cwd: ROOT, env: { ...env, ...extra }, encoding: 'utf8',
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
  const taxonomy = [...document.querySelectorAll('.kicker-en, .sec-en, .md-kicker-en')];
  const frameworkText = /\b(?:Lumen|M3E|Material(?:\s*3)?|shadcn|AntD|MUI|Radix|Zinc|Chromium|v167)\b/i;
  const brandTileEl = document.querySelector('svg.brand-tile');
  const out = {
    brandTileCount: document.querySelectorAll('svg.brand-tile').length,
    brandTileInner: brandTileEl ? brandTileEl.innerHTML.trim() : '',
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
    taxonomyHidden: taxonomy.every((el) => getComputedStyle(el).display === 'none'),
    visibleFrameworkText: frameworkText.test(bodyVisible),
    visibleText: bodyVisible,
  };
  return out;
};

// ---------------------------------------------------------------------------
// 交互舞台：把 8 张卡的明/暗镜像片段组装为一个可交互页面
// ---------------------------------------------------------------------------

const STAGE_CARDS = [
  ['help', '速查'], ['rooms', '房间'], ['models', '模型'], ['history', '历史'],
  ['chat', 'AI 回复'], ['prompt', '提示词'], ['default_model', '默认模型'], ['error', '错误'],
];
const STAGE_DEFAULT = 'chat';

function extractFragment(html) {
  const m = html.match(/<div class="shot">([\s\S]*)<\/div><\/body>/);
  return m ? m[1] : '';
}

function buildStage(oaiDir, outFile) {
  const panels = [];
  for (const [name] of STAGE_CARDS) {
    for (const theme of ['light', 'dark']) {
      const file = path.join(oaiDir, `${name}-${theme}.stage.html`);
      if (!fs.existsSync(file)) throw new Error('missing stage fixture ' + file);
      let frag = extractFragment(fs.readFileSync(file, 'utf8'));
      panels.push(`<div class="stage-panel" data-card="${name}" data-theme="${theme}"${name === STAGE_DEFAULT && theme === 'light' ? '' : ' hidden'}>${frag}</div>`);
    }
  }
  const navButtons = STAGE_CARDS.map(([id, label]) =>
    `<button type="button" class="nav-btn" data-nav="${id}"${id === STAGE_DEFAULT ? ' aria-current="true"' : ''}>${label}</button>`).join('');
  const css = `
:root{--bg:#0d1014;--panel:#161b23;--line:#262e3a;--ink:#eceff4;--muted:#9aa5b4;--accent:#46d9a0;--accent-ink:#04281d;}
*{box-sizing:border-box;}
html,body{margin:0;padding:0;background:var(--bg);color:var(--ink);font-family:'Noto Sans CJK SC','Noto Sans SC','PingFang SC',system-ui,sans-serif;}
body{min-height:100vh;display:flex;flex-direction:column;}
header.bar{position:sticky;top:0;z-index:20;display:flex;align-items:center;gap:14px;padding:12px 20px;background:rgba(13,16,20,.88);backdrop-filter:blur(12px);border-bottom:1px solid var(--line);}
.mark{display:flex;align-items:center;gap:10px;min-width:0;}
.mark .seal{width:26px;height:26px;flex:none;display:block;}
.mark .seal svg{width:100%;height:100%;display:block;}
.mark b{font-family:'Noto Serif CJK SC','Noto Serif SC',serif;font-weight:900;font-size:17px;letter-spacing:.06em;}
.mark span{font-size:12px;color:var(--muted);letter-spacing:.03em;}
.spacer{flex:1;}
.seg{display:inline-flex;gap:2px;padding:3px;border-radius:999px;background:var(--panel);border:1px solid var(--line);}
.seg button,.btn,.nav-btn{font:inherit;cursor:pointer;color:var(--muted);background:transparent;border:0;border-radius:999px;transition:background .18s ease,color .18s ease,border-color .18s ease,transform .12s ease;}
.seg button{padding:6px 14px;font-size:13px;}
.seg button[aria-pressed="true"]{background:var(--accent);color:var(--accent-ink);font-weight:700;}
.btn{padding:7px 14px;border:1px solid var(--line);background:var(--panel);color:var(--ink);font-size:13px;border-radius:10px;}
.btn:hover{border-color:var(--accent);}
.btn:active{transform:scale(.96);}
button:focus-visible{outline:2px solid var(--accent);outline-offset:2px;}
button[aria-pressed="false"],button[aria-current="false"]{font-weight:500;}
.status{font-family:'DejaVu Sans Mono',monospace;font-size:12px;color:var(--muted);white-space:nowrap;}
main{flex:1;display:grid;grid-template-columns:188px minmax(0,1fr);min-height:0;}
nav{display:flex;flex-direction:column;gap:6px;padding:16px 12px;border-right:1px solid var(--line);background:#10141a;}
nav .nav-title{font-size:11px;letter-spacing:.12em;color:var(--muted);padding:4px 10px 6px;text-transform:uppercase;}
.nav-btn{text-align:left;padding:9px 12px;border-radius:10px;font-size:13.5px;border:1px solid transparent;}
.nav-btn:hover{background:var(--panel);color:var(--ink);}
.nav-btn[aria-current="true"]{background:#142a23;border-color:#2b5a4a;color:#86edc2;font-weight:700;}
.hint{margin-top:auto;padding:10px;font-size:11.5px;line-height:1.6;color:var(--muted);border-top:1px solid var(--line);}
.hint kbd{font-family:'DejaVu Sans Mono',monospace;font-size:11px;background:var(--panel);border:1px solid var(--line);border-radius:5px;padding:1px 5px;color:var(--ink);}
.stage-wrap{display:flex;justify-content:center;align-items:flex-start;padding:30px 24px 60px;overflow:auto;min-width:0;}
.stage-canvas{transform-origin:top center;}
.stage-panel[hidden]{display:none;}
.stage-panel .folio{position:relative;width:480px;overflow:hidden;}
.stage-panel .folio .op{position:absolute;}
.stage-panel .folio svg{display:block;overflow:visible;}
.stage-panel .folio .t{white-space:nowrap;margin:0;}
.stage-panel .folio .brand-tile{width:100%;height:100%;}
.stage-panel .folio .ico svg{width:100%;height:100%;}
.kicker-en{display:none;}
.stage-panel[data-theme="light"] .card.folio{background:#ebe7dd;}
.stage-panel[data-theme="dark"] .card.folio{background:#0c0f13;}
.stage-panel .card.folio{border-radius:24px 24px 24px 14px;box-shadow:0 24px 60px rgba(0,0,0,.5),0 2px 6px rgba(0,0,0,.35);}
.stage-canvas.anim [data-band]{animation:folio-rise .46s cubic-bezier(.2,.75,.25,1) both;animation-delay:calc(var(--band,0)*58ms + var(--k,0)*9ms);}
@keyframes folio-rise{from{opacity:0;transform:translateY(8px);}to{opacity:1;transform:none;}}
@media (prefers-reduced-motion:reduce){
  .stage-canvas.anim [data-band]{animation:none !important;}
  .seg button,.btn,.nav-btn{transition:none;}
}
`;
  const js = `
(function () {
  var cards = ${JSON.stringify(STAGE_CARDS.map(([id, label]) => ({ id: id, label: label })))};
  var state = { card: '${STAGE_DEFAULT}', theme: 'light' };
  var runs = 0;
  var canvas = document.getElementById('stage-canvas');
  var status = document.getElementById('stage-status');
  var navBtns = Array.prototype.slice.call(document.querySelectorAll('[data-nav]'));
  var themeBtns = Array.prototype.slice.call(document.querySelectorAll('[data-theme-btn]'));
  var panels = Array.prototype.slice.call(document.querySelectorAll('.stage-panel'));
  function labelOf(id) { for (var i = 0; i < cards.length; i++) if (cards[i].id === id) return cards[i].label; return id; }
  function show(restart) {
    var vis = null;
    panels.forEach(function (p) {
      var on = p.dataset.card === state.card && p.dataset.theme === state.theme;
      p.hidden = !on;
      if (on) vis = p;
    });
    navBtns.forEach(function (b) { b.setAttribute('aria-current', b.dataset.nav === state.card ? 'true' : 'false'); });
    themeBtns.forEach(function (b) { b.setAttribute('aria-pressed', b.dataset.themeBtn === state.theme ? 'true' : 'false'); });
    document.body.classList.toggle('night', state.theme === 'dark');
    if (vis) {
      var card = vis.querySelector('.card.folio');
      var h = card ? card.getAttribute('data-height') : '';
      status.textContent = labelOf(state.card) + ' · ' + (state.theme === 'dark' ? '夜墨' : '晨纸') + ' · 480 × ' + h;
    }
    if (restart !== false) {
      canvas.classList.remove('anim');
      void canvas.offsetWidth;
      runs += 1;
      window.__folioAnimRuns = runs;
      requestAnimationFrame(function () { canvas.classList.add('anim'); });
    }
  }
  function setCard(id) { state.card = id; show(true); }
  function setTheme(t) { state.theme = t; show(true); }
  navBtns.forEach(function (b) { b.addEventListener('click', function () { setCard(b.dataset.nav); }); });
  themeBtns.forEach(function (b) { b.addEventListener('click', function () { setTheme(b.dataset.themeBtn); }); });
  document.getElementById('replay').addEventListener('click', function () { show(true); });
  window.addEventListener('keydown', function (e) {
    var idx = cards.findIndex(function (c) { return c.id === state.card; });
    if (e.key === 'ArrowRight') { setCard(cards[(idx + 1) % cards.length].id); e.preventDefault(); }
    else if (e.key === 'ArrowLeft') { setCard(cards[(idx - 1 + cards.length) % cards.length].id); e.preventDefault(); }
    else if (e.key === 't' || e.key === 'T') { setTheme(state.theme === 'light' ? 'dark' : 'light'); }
    else if (e.key === '1') { setTheme('light'); }
    else if (e.key === '2') { setTheme('dark'); }
    else if (e.key === 'r' || e.key === 'R') { show(true); }
  });
  window.__folioStage = state;
  window.__folioShow = show;
  show(true);
})();
`;
  const html = `<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>知微 · 卡片舞台 · Lumen Folio 2030</title><style>${css}</style></head>
<body>
<header class="bar">
  <div class="mark"><span class="seal"><svg viewBox="0 0 64 64" aria-hidden="true">${WEBUI_LOGO_INNER}</svg></span><b>知微</b><span>卡片舞台 · Lumen Folio 2030</span></div>
  <div class="spacer"></div>
  <span class="status" id="stage-status" aria-live="polite"></span>
  <div class="seg" role="group" aria-label="主题">
    <button type="button" data-theme-btn="light" aria-pressed="true">晨纸</button>
    <button type="button" data-theme-btn="dark" aria-pressed="false">夜墨</button>
  </div>
  <button type="button" class="btn" id="replay" title="重播入场动画（R）">↻ 重播入场</button>
</header>
<main>
  <nav aria-label="卡片类型"><div class="nav-title">刊本目录</div>${navButtons}
    <div class="hint"><kbd>←</kbd> <kbd>→</kbd> 切卡 · <kbd>T</kbd> 明暗 · <kbd>R</kbd> 重播入场<br>入场动画按阅读带错峰上浮，偏好减弱动效时自动关闭。</div>
  </nav>
  <div class="stage-wrap"><div class="stage-canvas anim" id="stage-canvas">${panels.join('')}</div></div>
</main>
<script>${js}</script>
</body></html>`;
  fs.writeFileSync(outFile, html);
  return html;
}

async function verifyStage(browser, page, stageFile, shotDir) {
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('file://' + stageFile, { waitUntil: 'load' });
  await page.waitForTimeout(120);
  const st0 = await page.evaluate(() => {
    const vis = [...document.querySelectorAll('.stage-panel')].filter((p) => !p.hidden);
    const sample = vis[0] ? vis[0].querySelector('[data-band]') : null;
    return {
      panels: document.querySelectorAll('.stage-panel').length,
      visible: vis.length,
      card: vis[0] && vis[0].dataset.card,
      theme: vis[0] && vis[0].dataset.theme,
      anim: sample ? getComputedStyle(sample).animationName : '',
      status: document.getElementById('stage-status').textContent,
      overflow: document.documentElement.scrollWidth - window.innerWidth,
      runs: window.__folioAnimRuns,
    };
  });
  check('stage:panels', st0.panels === STAGE_CARDS.length * 2, st0.panels);
  check('stage:initial_visible', st0.visible === 1 && st0.card === STAGE_DEFAULT && st0.theme === 'light', JSON.stringify(st0));
  check('stage:initial_anim', st0.anim === 'folio-rise', st0.anim);
  check('stage:status', st0.status.includes('AI 回复') && st0.status.includes('晨纸'), st0.status);
  check('stage:no_overflow', st0.overflow <= 0, st0.overflow);
  await page.waitForTimeout(760);
  if (!SKIP_SHOTS) await page.screenshot({ path: path.join(shotDir, 'stage-light.png') });
  // 主题切换
  await page.click('[data-theme-btn="dark"]');
  await page.waitForTimeout(80);
  const st1 = await page.evaluate(() => {
    const vis = [...document.querySelectorAll('.stage-panel')].filter((p) => !p.hidden);
    return {
      theme: vis[0] && vis[0].dataset.theme,
      pressed: document.querySelector('[data-theme-btn="dark"]').getAttribute('aria-pressed'),
      night: document.body.classList.contains('night'),
      bg: getComputedStyle(vis[0].querySelector('.card.folio')).backgroundColor,
      status: document.getElementById('stage-status').textContent,
    };
  });
  check('stage:dark_toggle', st1.theme === 'dark' && st1.pressed === 'true' && st1.night, JSON.stringify(st1));
  check('stage:dark_palette', st1.bg === 'rgb(12, 15, 19)', st1.bg);
  await page.waitForTimeout(760);
  if (!SKIP_SHOTS) await page.screenshot({ path: path.join(shotDir, 'stage-dark.png') });
  // 重播入场
  const runs0 = await page.evaluate(() => window.__folioAnimRuns);
  await page.click('#replay');
  await page.waitForTimeout(60);
  const runs1 = await page.evaluate(() => window.__folioAnimRuns);
  check('stage:replay_increments', runs1 === runs0 + 1, `${runs0} -> ${runs1}`);
  // 键盘：→ 切卡，T 切回明色
  await page.keyboard.press('ArrowRight');
  await page.waitForTimeout(60);
  const st2 = await page.evaluate(() => ({ card: window.__folioStage.card, theme: window.__folioStage.theme }));
  check('stage:key_right', st2.card === 'prompt', JSON.stringify(st2));
  await page.keyboard.press('t');
  await page.waitForTimeout(60);
  const st3 = await page.evaluate(() => ({ card: window.__folioStage.card, theme: window.__folioStage.theme }));
  check('stage:key_theme', st3.theme === 'light' && st3.card === 'prompt', JSON.stringify(st3));
  // 导航点击
  await page.click('[data-nav="help"]');
  await page.waitForTimeout(60);
  const st4 = await page.evaluate(() => ({ card: window.__folioStage.card, cur: document.querySelector('[data-nav="help"]').getAttribute('aria-current') }));
  check('stage:nav_click', st4.card === 'help' && st4.cur === 'true', JSON.stringify(st4));
  check('stage:no_js_errors', errors.length === 0, errors.join(' | '));
  // 减弱动效：动画关闭
  const rmCtx = await browser.newContext({ viewport: { width: 1280, height: 900 }, reducedMotion: 'reduce' });
  const rm = await rmCtx.newPage();
  await rm.goto('file://' + stageFile, { waitUntil: 'load' });
  await rm.waitForTimeout(80);
  const rmAnim = await rm.evaluate(() => {
    const vis = [...document.querySelectorAll('.stage-panel')].filter((p) => !p.hidden);
    const sample = vis[0] ? vis[0].querySelector('[data-band]') : null;
    return sample ? getComputedStyle(sample).animationName : '';
  });
  check('stage:reduced_motion_off', rmAnim === 'none', rmAnim);
  await rmCtx.close();
}

async function run() {
  const dirs = dumpFixtures();
  for (const png of ['v167-bar.png', 'v167-bar-cols.png', 'v167-bar-noav.png', 'v167-bar-chars.png', 'v167-bar-ban.png']) {
    const full = path.join(dirs.stats, png);
    check(`stats/${png}:exists`, fs.existsSync(full) && fs.statSync(full).size > 20_000, full);
  }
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
        await page.waitForTimeout(group === 'oai' ? 0 : 80);
        const m = await page.evaluate(MEASURE_JS);
        const id = `${group}/${name.replace(/\.html$/, '')}`;
        check(`${id}:brand_once`, m.brandNames.length === 1 && m.brandNames[0] === '知微', JSON.stringify(m.brandNames));
        check(`${id}:brand_tile_webui_aligned`, m.brandTileCount === 1 && normalizeSvgMarkup(m.brandTileInner) === normalizeSvgMarkup(WEBUI_LOGO_INNER), `count=${m.brandTileCount} inner=${m.brandTileInner.slice(0, 80)}`);
        check(`${id}:footer_no_brand`, !m.footHasBrand && !m.footLeft, m.footText);
        check(`${id}:taxonomy_hidden`, m.taxonomyHidden, 'framework taxonomy is visible');
        check(`${id}:no_framework_text`, !m.visibleFrameworkText, m.visibleText.slice(0, 160));
        check(`${id}:no_h_overflow`, m.scrollWidth <= Math.ceil(m.bodyWidth) + 1, `${m.scrollWidth}/${m.bodyWidth}`);
        check(`${id}:no_js_errors`, errors.length === 0, errors.join(' | '));
        if (!SKIP_SHOTS && ((group === 'oai' && (name === 'chat-light.html' || name === 'chat-dark.html' || name === 'help-light.html' || name === 'rooms-light.html')) ||
            (group === 'help' && (name === 'overview-light.html' || name === 'overview-dark.html')))) {
          const height = await page.evaluate(() => document.body.getBoundingClientRect().height);
          await page.setViewportSize({ width: Math.ceil(m.bodyWidth), height: Math.max(200, Math.ceil(height)) });
          await page.screenshot({ path: path.join(shotDir, `${group}-${name.replace(/\.html$/, '.png')}`), fullPage: true });
          await page.setViewportSize({ width: 900, height: 900 });
        }
      }
    }
    if (!SKIP_STAGE) {
      const stageFile = path.join(OUT, 'stage.html');
      buildStage(dirs.oai, stageFile);
      check('stage:built', fs.existsSync(stageFile) && fs.statSync(stageFile).size > 40_000, stageFile);
      if (!SKIP_SHOTS) fs.mkdirSync(shotDir, { recursive: true });
      const stagePage = await browser.newPage({ viewport: { width: 1280, height: 900 } });
      try {
        await verifyStage(browser, stagePage, stageFile, shotDir);
      } finally {
        await stagePage.close();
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
