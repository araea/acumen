#!/usr/bin/env node
// Lumen 主题引擎 v6 令牌对比度全量校验：纸面 × 风格 × 强调色 × 对比度 × 明暗 的所有组合，
// 对 39 组语义前景/背景配对做 WCAG 2.x 对比度检查（正文 ≥ 4.5:1）。
// 用法：node scripts/theme_contrast_v12.mjs [--out docs/theme-contrast-12.0.0.json]
import fs from 'node:fs';
import path from 'node:path';

const argv = process.argv.slice(2);
let outFile = '';
for (let i = 0; i < argv.length; i++) if (argv[i] === '--out') outFile = argv[++i] || '';
const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
await import('file://' + path.join(ROOT, 'res/console-src/theme.js') + '?t=' + Date.now());
const T = globalThis.ZwTheme;

const PAPERS = ['white', 'cream', 'fog'];
const VARIANTS = ['fidelity', 'tonal', 'neutral'];
const SEEDS = ['#10b981', '#18181b', '#2f6fed', '#7c5cfc', '#e5484d', '#d97706', '#0d9488', '#6366f1', '#ca8a04', '#be185d'];
const CONTRASTS = ['system', 'high'];
const PAIRS = [
  ...['bg', 'surface', 'surface-2', 'surface-3'].map((b) => ['ink', b]),
  ...['bg', 'surface', 'surface-2', 'surface-3'].map((b) => ['ink-2', b]),
  ...['bg', 'surface', 'surface-2'].map((b) => ['ink-3', b]),
  ...['bg', 'surface', 'surface-2'].map((b) => ['accent', b]),
  ['accent-ink', 'accent'], ['accent-ink', 'accent-hover'], ['accent-soft-ink', 'accent-soft'],
  ['ok', 'bg'], ['ok', 'surface'], ['ok-soft-ink', 'ok-soft'],
  ['warn', 'bg'], ['warn', 'surface'], ['warn-soft-ink', 'warn-soft'],
  ['err', 'bg'], ['err', 'surface'], ['err-soft-ink', 'err-soft'],
  ['info', 'bg'], ['info', 'surface'], ['info-soft-ink', 'info-soft'],
  ['inverse-ink', 'inverse'],
  ['tone-ai-fg', 'tone-ai-bg'], ['tone-chat-fg', 'tone-chat-bg'], ['tone-group-fg', 'tone-group-bg'],
  ['tone-media-fg', 'tone-media-bg'], ['tone-feed-fg', 'tone-feed-bg'], ['tone-system-fg', 'tone-system-bg'],
  ['term-ink', 'term-bg'], ['term-dim', 'term-bg'],
];

/* 解析生成 CSS：区分基础块与高对比块（[data-contrast="high"] 或 prefers-contrast: more 媒体块）。 */
function parseBlock(css, theme, high) {
  let body = '';
  for (const line of String(css).split('\n')) {
    const m = line.match(/:root\[data-theme="(light|dark)"\](?:\[data-contrast="high"\])?:root\{([^}]*)\}/);
    if (!m || m[1] !== theme) continue;
    const isHigh = line.includes('data-contrast="high"') || line.includes('prefers-contrast: more');
    if (!!isHigh === !!high) body = m[2];
  }
  const vars = {};
  for (const d of body.matchAll(/--([\w-]+):\s*([^;]+)/g)) vars[d[1]] = d[2].trim();
  return vars;
}

let states = 0, pairsChecked = 0, violations = 0, minRatio = 99;
const worst = [], bad = [];
for (const paper of PAPERS) for (const variant of VARIANTS) for (const seed of SEEDS) for (const contrast of CONTRASTS) {
  const prefs = { seed, variant, paper, mode: 'light', contrast };
  const built = T.build(prefs);
  for (const theme of ['light', 'dark']) {
    const vars = parseBlock(built.css, theme, contrast === 'high');
    states++;
    for (const [fg, bg] of PAIRS) {
      const a = vars[fg], b = vars[bg];
      if (!a || !b) { bad.push({ prefs, theme, pair: fg + '/' + bg, why: 'missing' }); violations++; continue; }
      let ratio;
      try { ratio = T.contrastRatio(a, b); } catch { ratio = 0; }
      pairsChecked++;
      if (!(ratio >= 4.5)) { violations++; bad.push({ prefs, theme, pair: fg + '/' + bg, ratio: +Number(ratio).toFixed(2), a, b }); }
      if (ratio < minRatio) { minRatio = ratio; worst.length = 0; worst.push({ prefs, theme, pair: fg + '/' + bg, ratio: +Number(ratio).toFixed(2) }); }
      else if (ratio === minRatio && worst.length < 5) worst.push({ prefs, theme, pair: fg + '/' + bg, ratio: +Number(ratio).toFixed(2) });
    }
  }
}
const doc = {
  generated_at: new Date().toISOString(),
  engine: T.ENGINE,
  combinations: { papers: PAPERS.length, variants: VARIANTS.length, seeds: SEEDS.length, contrasts: CONTRASTS.length, mode: 'light/dark 同包' },
  states, pairs: PAIRS.length, pairs_checked: pairsChecked, violations,
  min_ratio: +Number(minRatio).toFixed(2), worst, bad: bad.slice(0, 20),
  ok: violations === 0,
};
if (outFile) { fs.mkdirSync(path.dirname(path.resolve(outFile)), { recursive: true }); fs.writeFileSync(outFile, JSON.stringify(doc, null, 2) + '\n'); }
console.log(JSON.stringify({ ok: doc.ok, states, pairs_checked: pairsChecked, violations, min_ratio: doc.min_ratio, worst: doc.worst.slice(0, 2) }));
process.exit(doc.ok ? 0 : 1);
