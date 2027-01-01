#!/usr/bin/env node
// 构建控制台静态资源：res/console-src → res/console。
//  · JS：esbuild 打包 src/app.js（ESM → IIFE，ES2017）+ 压缩 theme.js
//  · CSS：styles/*.css 按层合并压缩（Chrome 88 基线）
//  · index.html：注入内联图标 sprite、版本号与内容哈希；sw.js 同步版本
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const SRC = path.join(ROOT, 'res/console-src');
const OUT = path.join(ROOT, 'res/console');
const ESBUILD_VERSION = '0.28.2';
const CSS_ORDER = ['tokens.css', 'base.css', 'components.css', 'shell.css', 'overlay.css', 'pages.css', 'compat.css'];

function version() {
  const vf = path.join(ROOT, 'crates/host/version.txt');
  if (fs.existsSync(vf)) {
    const v = fs.readFileSync(vf, 'utf8').trim();
    if (v) return v;
  }
  const toml = fs.readFileSync(path.join(ROOT, 'crates/host/Cargo.toml'), 'utf8');
  const m = toml.match(/\[package\][\s\S]*?\nversion\s*=\s*"([^"]+)"/);
  if (!m) throw new Error('cannot read host version');
  return m[1];
}
function findEsbuild() {
  if (process.env.ESBUILD_BIN) return process.env.ESBUILD_BIN;
  const local = path.join(ROOT, 'node_modules/.bin/esbuild');
  if (fs.existsSync(local)) return local;
  for (const dir of (process.env.PATH || '').split(':')) {
    const p = path.join(dir, 'esbuild');
    if (dir && fs.existsSync(p)) return p;
  }
  return null;
}
function runEsbuild(args) {
  const bin = findEsbuild();
  const cmd = bin || 'npx';
  const argv = bin ? args : ['--yes', `esbuild@${ESBUILD_VERSION}`, ...args];
  const r = spawnSync(cmd, argv, { encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], timeout: 180000 });
  if (r.status !== 0) { process.stderr.write(r.stderr || r.stdout || 'esbuild failed\n'); process.exit(1); }
  return r;
}
function tmpdir() { return fs.mkdtempSync(path.join(os.tmpdir(), 'acumen-console-build-')); }

const V = version();
const DEBUG = !!process.env.ACUMEN_CONSOLE_DEBUG; // 性能剖析用：不压缩 JS，保留可读函数名
fs.mkdirSync(OUT, { recursive: true });

// 1) JS bundle
const js = runEsbuild([
  path.join(SRC, 'src/app.js'), '--bundle', '--format=iife', ...(DEBUG ? [] : ['--minify']), '--target=es2017',
  '--legal-comments=none', `--define:__VERSION__="${V}"`, `--outfile=${path.join(OUT, 'app.js')}`,
]);
// theme.js（按需加载的外观引擎）
{
  const dir = tmpdir();
  const dst = path.join(dir, 'theme.js');
  try {
    runEsbuild([path.join(SRC, 'theme.js'), ...(DEBUG ? [] : ['--minify']), '--target=es2017', '--legal-comments=none', `--outfile=${dst}`]);
    fs.copyFileSync(dst, path.join(OUT, 'theme.js'));
  } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

// 2) CSS
{
  const combined = CSS_ORDER.map((f) => {
    const p = path.join(SRC, 'styles', f);
    if (!fs.existsSync(p)) { console.warn('skip missing style', f); return ''; }
    return fs.readFileSync(p, 'utf8');
  }).join('\n');
  const dir = tmpdir();
  const src = path.join(dir, 'in.css');
  const dst = path.join(dir, 'out.css');
  fs.writeFileSync(src, combined);
  try {
    runEsbuild([src, '--minify', '--target=chrome88', '--legal-comments=none', `--outfile=${dst}`]);
    fs.writeFileSync(path.join(OUT, 'console.css'), fs.readFileSync(dst));
  } finally { fs.rmSync(dir, { recursive: true, force: true }); }
}

// 3) Service Worker
{
  const sw = fs.readFileSync(path.join(SRC, 'sw.js'), 'utf8').split('__VERSION__').join(V);
  fs.writeFileSync(path.join(OUT, 'sw.js'), sw);
}

// 4) index.html：sprite + 版本 + 图标/清单内容哈希
{
  const sprite = fs.readFileSync(path.join(SRC, 'sprite.html'), 'utf8').trim();
  let html = fs.readFileSync(path.join(SRC, 'index.html'), 'utf8');
  const hashOf = (name) => crypto.createHash('sha256').update(fs.readFileSync(path.join(OUT, name))).digest('hex').slice(0, 10);
  const linkRe = /(<link rel="(?:icon|apple-touch-icon|mask-icon)" href=")([^"?]+)(")/g;
  const versions = {};
  html = html.replace(linkRe, (m, a, href, c) => {
    if (!fs.existsSync(path.join(OUT, href))) return m;
    if (!versions[href]) versions[href] = hashOf(href);
    return a + href + '?v=' + versions[href] + c;
  });
  html = html.replace(/(<link rel="manifest" href=")([^"?]+)(")/, (m, a, href, c) => a + href + '?v=' + hashOf(href) + c);
  html = html.replace('<!--SPRITE-->', sprite).split('__VERSION__').join(V);
  fs.writeFileSync(path.join(OUT, 'index.html'), html);
}

// 5) 清理历史产物
for (const old of ['app.css', 'workspace.js']) { const p = path.join(OUT, old); if (fs.existsSync(p)) fs.rmSync(p); }

const sizes = ['console.css', 'app.js', 'theme.js', 'sw.js', 'index.html'].map((f) => `${f} ${fs.statSync(path.join(OUT, f)).size}`).join(', ');
console.log(`console assets built (v${V}): ${sizes}`);
