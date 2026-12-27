#!/usr/bin/env node
// 构建控制台静态资源：res/console-src → res/console（CSS 合并压缩、JS 压缩、Service Worker 同步）。
// 依赖 esbuild；若本机已有 esbuild 会优先复用，否则通过 npx 获取固定版本。
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const SRC = path.join(ROOT, 'res/console-src');
const OUT = path.join(ROOT, 'res/console');
const ESBUILD_VERSION = '0.28.2';
// Keep the capability fallback last so it can safely override expressive
// enhancements on older Android System WebView builds.
const CSS_ORDER = ['tokens.css','app.css','pro.css','workspace.css','library.css','editor.css','ui.css','logs.css','studio.css','shadcn.css','usability.css','refine11.css','brand.css','express.css','compatibility.css'];
function findEsbuild() {
  if (process.env.ESBUILD_BIN) return process.env.ESBUILD_BIN;
  const local = path.join(ROOT, 'node_modules/.bin/esbuild');
  if (fs.existsSync(local)) return local;
  return null;
}
function esbuild(args, input = null) {
  const bin = findEsbuild();
  const cmd = bin || 'npx';
  const argv = bin ? args : ['--yes', `esbuild@${ESBUILD_VERSION}`, ...args];
  const r = spawnSync(cmd, argv, { input, encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], timeout: 120000 });
  if (r.status !== 0) { process.stderr.write(r.stderr || r.stdout || 'esbuild failed\n'); process.exit(1); }
  return r.stdout || '';
}
function minify(text, loader, outfile) {
  const tmpdir = fs.mkdtempSync(path.join(os.tmpdir(), 'acumen-console-build-'));
  const src = path.join(tmpdir, 'in.' + loader);
  const dst = path.join(tmpdir, 'out.' + (loader === 'css' ? 'css' : 'js'));
  fs.writeFileSync(src, text);
  // Android System WebView bundled with MIUI 12.5 can be Chromium 80–96.
  // Transpile JS to ES2017 and lower modern CSS shorthands to the Chrome 88
  // baseline so one unsupported syntax feature cannot stop the console booting.
  const target = loader === 'css' ? 'chrome88' : 'es2017';
  try { esbuild([src, '--minify', `--target=${target}`, '--legal-comments=none', `--outfile=${dst}`]); return fs.readFileSync(dst, 'utf8'); }
  finally { fs.rmSync(tmpdir, { recursive: true, force: true }); }
}
const combined = CSS_ORDER.map((f) => fs.readFileSync(path.join(SRC, f), 'utf8')).join('\n');
fs.writeFileSync(path.join(OUT, 'console.css'), minify(combined, 'css'));
// 兼容旧测试与缓存：保留 app.css 单文件压缩版与 CSS 源清单注释（index.html 中已记录）
fs.writeFileSync(path.join(OUT, 'app.css'), minify(fs.readFileSync(path.join(SRC, 'app.css'), 'utf8'), 'css'));
for (const f of ['app.js','workspace.js','theme.js']) {
  fs.writeFileSync(path.join(OUT, f), minify(fs.readFileSync(path.join(SRC, f), 'utf8'), 'js'));
}
fs.copyFileSync(path.join(SRC, 'sw.js'), path.join(OUT, 'sw.js'));
const sizes = ['console.css','app.css','app.js','workspace.js','theme.js','sw.js'].map((f) => `${f} ${fs.statSync(path.join(OUT, f)).size}`).join(', ');
console.log('console assets built: ' + sizes);
