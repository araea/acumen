/* 通用工具：时间/体积/时长格式化、归一化搜索、剪贴板、下载、防抖。 */

export const norm = (s) => String(s == null ? '' : s).normalize('NFKC').toLowerCase().trim();
export const uid = () => Math.random().toString(36).slice(2, 9);

export function verParts(v) {
  return String(v || '0').replace(/^v/i, '').split(/[.+-]/).map((x) => parseInt(x, 10) || 0);
}
export function verCmp(a, b) {
  const x = verParts(a), y = verParts(b);
  for (let i = 0; i < 3; i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) - (y[i] || 0);
  return 0;
}
export const epochOf = (x) => Number((x && x.version_epoch) || 0);
export function newerEntry(entry, pkg) {
  const ea = epochOf(entry), eb = epochOf(pkg);
  if (ea !== eb) return ea > eb;
  return verCmp(entry && entry.version, pkg && pkg.version) > 0;
}

const p2 = (n) => String(n).padStart(2, '0');

export function cnTime(value, ms = false) {
  const n = Number(value || 0);
  if (!n) return '—';
  const d = new Date(ms ? n : n * 1000);
  if (Number.isNaN(d.getTime())) return '—';
  return p2(d.getMonth() + 1) + '-' + p2(d.getDate()) + ' ' + p2(d.getHours()) + ':' + p2(d.getMinutes()) + ':' + p2(d.getSeconds());
}
export function cnClock(ms) {
  const d = new Date(Number(ms || 0));
  if (Number.isNaN(d.getTime())) return '—';
  return p2(d.getHours()) + ':' + p2(d.getMinutes()) + ':' + p2(d.getSeconds());
}
export function cnDateTime(ms) {
  const d = new Date(Number(ms || 0));
  if (!ms || Number.isNaN(d.getTime())) return '—';
  return d.getFullYear() + '-' + p2(d.getMonth() + 1) + '-' + p2(d.getDate()) + ' ' + p2(d.getHours()) + ':' + p2(d.getMinutes());
}
export function relTime(ts) {
  const at = Number(ts || 0);
  if (!at) return '';
  const sec = at > 1e12 ? Math.floor(at / 1000) : at;
  const d = Math.floor(Date.now() / 1000) - sec;
  if (d < 5) return '刚刚';
  if (d < 60) return d + ' 秒前';
  if (d < 3600) return Math.floor(d / 60) + ' 分钟前';
  if (d < 86400) return Math.floor(d / 3600) + ' 小时前';
  return Math.floor(d / 86400) + ' 天前';
}
export function fmtSize(n) {
  n = Number(n || 0);
  if (n >= 1048576) return (n / 1048576).toFixed(1) + ' MB';
  if (n >= 1024) return Math.round(n / 1024) + ' KB';
  return n + ' B';
}
export function fmtUptime(s) {
  s = Math.max(0, Number(s || 0));
  if (s < 60) return s + ' 秒';
  if (s < 3600) return Math.floor(s / 60) + ' 分钟';
  if (s < 86400) return Math.floor(s / 3600) + ' 小时 ' + Math.floor((s % 3600) / 60) + ' 分';
  return Math.floor(s / 86400) + ' 天 ' + Math.floor((s % 86400) / 3600) + ' 小时';
}
export function fmtWhen(sec) {
  const n = Number(sec || 0);
  if (!n) return '—';
  if (n <= 1) return '即将运行';
  const d = new Date(n * 1000);
  if (Number.isNaN(d.getTime())) return '—';
  return p2(d.getMonth() + 1) + '/' + p2(d.getDate()) + ' ' + p2(d.getHours()) + ':' + p2(d.getMinutes());
}
export function fmtEvery(sec) {
  const s = Number(sec || 0);
  if (!s) return '—';
  if (s < 60) return '每 ' + s + ' 秒';
  if (s < 3600) return '每 ' + Math.round((s / 60) * 10) / 10 + ' 分钟';
  if (s < 86400) return '每 ' + Math.round((s / 3600) * 10) / 10 + ' 小时';
  return '每 ' + Math.round((s / 86400) * 10) / 10 + ' 天';
}
export function humanDuration(ms) {
  ms = Number(ms || 0);
  if (ms < 1000) return Math.round(ms) + ' ms';
  if (ms < 60000) return (ms / 1000).toFixed(ms < 9950 ? 1 : 0) + ' 秒';
  if (ms < 3600000) return Math.floor(ms / 60000) + ' 分 ' + Math.round((ms % 60000) / 1000) + ' 秒';
  return Math.floor(ms / 3600000) + ' 小时 ' + Math.floor((ms % 3600000) / 60000) + ' 分';
}
export function fmtNum(n) {
  return Number(n || 0).toLocaleString('zh-CN');
}

export function timeGreeting() {
  const h = new Date().getHours();
  if (h < 5) return '夜深了';
  if (h < 9) return '早上好';
  if (h < 12) return '上午好';
  if (h < 14) return '中午好';
  if (h < 18) return '下午好';
  if (h < 23) return '晚上好';
  return '夜深了';
}
export function dateLabel(d = new Date()) {
  const wk = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'][d.getDay()];
  return (d.getMonth() + 1) + ' 月 ' + d.getDate() + ' 日 · ' + wk;
}

export function debounce(fn, ms) {
  let t = null;
  const wrapped = (...a) => { if (t) clearTimeout(t); t = setTimeout(() => { t = null; fn(...a); }, ms); };
  wrapped.cancel = () => { if (t) { clearTimeout(t); t = null; } };
  wrapped.flush = (...a) => { if (t) { clearTimeout(t); t = null; } fn(...a); };
  return wrapped;
}

export async function copyText(text) {
  const s = String(text == null ? '' : text);
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) { await navigator.clipboard.writeText(s); return true; }
  } catch (e) {}
  try {
    const ta = document.createElement('textarea');
    ta.value = s; ta.setAttribute('readonly', ''); ta.style.cssText = 'position:fixed;left:-9999px;top:0;opacity:0';
    document.body.appendChild(ta); ta.select(); ta.setSelectionRange(0, s.length);
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    return ok;
  } catch (e) { return false; }
}

export function downloadText(filename, text, mime = 'text/plain;charset=utf-8') {
  try {
    const blob = new Blob([text], { type: mime });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url; a.download = filename; a.rel = 'noopener';
    document.body.appendChild(a); a.click(); a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 4000);
    return true;
  } catch (e) { return false; }
}

export function clampNum(v, a, b) { return Math.max(a, Math.min(b, v)); }

export function safeRead(key, fallback) {
  try { const v = localStorage.getItem(key); return v == null ? fallback : JSON.parse(v); } catch (e) { return fallback; }
}
export function safeWrite(key, value) {
  try { localStorage.setItem(key, typeof value === 'string' ? value : JSON.stringify(value)); return true; } catch (e) { return false; }
}

/* 高亮：把 query 的每个词在 text 中标记（返回 vnode 片段由调用方组合）。
   返回 [{text, hit}] 数组；纯函数便于记忆化。 */
export function highlightParts(text, terms) {
  const src = String(text == null ? '' : text);
  if (!terms || !terms.length) return [{ t: src, h: false }];
  const lower = src.normalize('NFKC').toLowerCase();
  // NFKC 归一化可能改变长度：仅当逐字符长度一致时按位置切分，否则退化为不映射的小写原文。
  const mapOk = lower.length === src.length;
  const hay = mapOk ? lower : src.toLowerCase();
  const ranges = [];
  for (const term of terms) {
    if (!term) continue;
    let from = 0;
    while (true) {
      const i = hay.indexOf(term, from);
      if (i < 0) break;
      ranges.push([i, i + term.length]);
      from = i + term.length;
    }
  }
  if (!ranges.length) return [{ t: src, h: false }];
  ranges.sort((a, b) => a[0] - b[0]);
  const merged = [];
  for (const r of ranges) {
    const last = merged[merged.length - 1];
    if (last && r[0] <= last[1]) last[1] = Math.max(last[1], r[1]);
    else merged.push([r[0], r[1]]);
  }
  const out = [];
  let pos = 0;
  for (const [a, b] of merged) {
    if (a > pos) out.push({ t: src.slice(pos, a), h: false });
    out.push({ t: src.slice(a, b), h: true });
    pos = b;
  }
  if (pos < src.length) out.push({ t: src.slice(pos), h: false });
  return out;
}

export function queryTerms(q) {
  return norm(q).split(/\s+/).filter(Boolean);
}

/* 简单多词 AND 匹配（针对已归一化的 haystack）。 */
export function matchAll(hay, terms) {
  for (let i = 0; i < terms.length; i++) if (hay.indexOf(terms[i]) < 0) return false;
  return true;
}
