#!/usr/bin/env node
// 控制台派生状态性能基准：验证同一份状态快照重复计算时弱引用缓存带来百倍级提速。
// 运行：node scripts/verify_console_perf.mjs [--min-speedup 100]
import fs from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { spawnSync } from 'node:child_process';

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..');
const minArg = process.argv.indexOf('--min-speedup');
const MIN_SPEEDUP = minArg >= 0 ? Number(process.argv[minArg + 1] || 100) : 100;

function buildBundle() {
  const entry = path.join(os.tmpdir(), `acumen-perf-entry-${process.pid}.js`);
  const out = path.join(os.tmpdir(), `acumen-perf-bundle-${process.pid}.cjs`);
  fs.writeFileSync(entry, [
    `export * from '${ROOT}/res/console-src/src/core/data.js';`,
    `export { newerEntry } from '${ROOT}/res/console-src/src/core/util.js';`,
    '',
  ].join('\n'));
  const r = spawnSync('esbuild', [entry, '--bundle', '--format=cjs', '--platform=node', `--outfile=${out}`], { encoding: 'utf8' });
  if (r.status !== 0) {
    try { fs.unlinkSync(entry); } catch {}
    throw new Error(r.stderr || 'esbuild failed');
  }
  return { entry, out };
}

function syntheticData() {
  const N = 48, C = 72;
  const plugins = Array.from({ length: N }, (_, i) => ({
    id: 'p' + i, display_name: 'Plugin ' + i, version: '1.0.0',
    features: [{ id: 'f' + i, enabled: true }],
  }));
  const catalog = Array.from({ length: C }, (_, i) => ({
    id: 'p' + i, version: i % 2 ? '1.1.0' : '1.0.0', display_name: 'Plugin ' + i,
  }));
  return {
    plugins, catalog, satori: { connections: [] },
    receipts_summary: { failed: 1, unresolved: 2 }, worker_errors: [],
    host: { version: '1' }, console_version: '1',
  };
}

function uncachedTotals(data, newerEntry) {
  // 优化前逻辑：每次调用都重建 installed Map、遍历目录并计算所有派生计数。
  const plugins = (data && data.plugins) || [];
  let feats = 0, enabled = 0, errors = 0, running = 0;
  for (const p of plugins) for (const f of p.features || []) {
    feats++; if (f.enabled) enabled++; if (f.running) running++;
    if ((f.config_errors || []).length) errors++;
  }
  const conns = (data && data.satori && data.satori.connections) || [];
  const live = conns.filter((c) => !!(c && (c.connected || c.events_live || c.online))).length;
  const rs = (data && data.receipts_summary) || {};
  const failed = Number(rs.failed || 0), unresolved = Number(rs.unresolved || 0);
  const workerErrors = (data && data.worker_errors) || [];
  const installed = new Map((data.plugins || []).map((p) => [p.id, p]));
  let updateCount = 0;
  for (const entry of data.catalog || []) {
    const pkg = installed.get(entry.id);
    if (pkg) { if (newerEntry(entry, pkg)) updateCount++; }
  }
  const remote = data && data.update_remote;
  let consoleNew = false, coreNew = false;
  if (remote && data) {
    if (remote.console && remote.console.version && data.console_version && remote.console.version !== data.console_version) consoleNew = true;
    if (remote.core && remote.core.version && data.host && remote.core.version !== data.host.version) coreNew = true;
  }
  return { plugins: plugins.length, feats, enabled, running, errors, conns: conns.length, live, failed, unresolved, workerErrors: workerErrors.length, updateCount, consoleNew, coreNew };
}

const { entry, out } = buildBundle();
try {
  const require = createRequire(import.meta.url);
  const mod = require(out);
  const data = syntheticData();
  const cachedData = syntheticData();
  const ITER = 50_000;
  mod.totals(cachedData); // warm WeakMap cache for the snapshot
  let t0 = performance.now();
  for (let i = 0; i < ITER; i++) uncachedTotals(data, mod.newerEntry);
  const baseMs = performance.now() - t0;
  t0 = performance.now();
  let last;
  for (let i = 0; i < ITER; i++) last = mod.totals(cachedData);
  const cachedMs = performance.now() - t0;
  const speedup = baseMs / Math.max(cachedMs, 0.001);
  const result = {
    iterations: ITER,
    baseline_ms: Number(baseMs.toFixed(2)),
    cached_ms: Number(cachedMs.toFixed(2)),
    speedup: Number(speedup.toFixed(1)),
    min_speedup: MIN_SPEEDUP,
    ok: speedup >= MIN_SPEEDUP && last && last.plugins === 48,
  };
  console.log(JSON.stringify(result, null, 2));
  if (!result.ok) process.exitCode = 1;
} finally {
  try { fs.unlinkSync(entry); } catch {}
  try { fs.unlinkSync(out); } catch {}
}
