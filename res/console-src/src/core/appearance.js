/* 外观引擎桥：首帧前由 index.html 内联脚本贴回缓存；这里负责运行时切换、持久化、同步宿主。 */
import { store, setS, getS } from './store.js';
import { api } from './api.js';
import { safeRead, safeWrite, debounce } from './util.js';

export const APPEARANCE_KEY = 'acumen.appearance.v1';
export const ENGINE = 6;
export const DEFAULT_SEED = '#10b981';
export const DEFAULT_PREFS = { seed: DEFAULT_SEED, variant: 'tonal', paper: 'white', mode: 'system', contrast: 'system' };
export const SEEDS = [
  ['#10b981', '翡翠', '品牌的信号色，安静而鲜活'],
  ['#18181b', '玄墨', '黑白为主，只把颜色留给状态'],
  ['#2f6fed', '湛蓝', '清澈专注，适合长时间阅读'],
  ['#7c5cfc', '鸢尾', '带一点想象力的夜航紫'],
  ['#e5484d', '绯红', '果断、醒目，重点一目了然'],
  ['#d97706', '琥珀', '温暖的纸张与灯光'],
];
export const VARIANTS = [
  ['fidelity', '鲜明', '保留高饱和强调色'],
  ['tonal', '平衡', '降低彩度，日常耐看'],
  ['neutral', '克制', '近乎单色，只把颜色留给状态'],
];
export const PAPERS = [
  ['white', '晨白', '中性纸面 · 百搭默认'],
  ['cream', '暖纸', '暖石基底 · 久读舒适'],
  ['fog', '雾蓝', '冷板岩基底 · 专注冷静'],
];
export const CONTRASTS = [['system', '跟随系统'], ['high', '增强对比度']];
export const LINES = [['compact', '紧凑', 1.5], ['standard', '标准', 1.62], ['relaxed', '舒展', 1.8]];
export const WIDTHS = [['narrow', '窄版心', 980], ['standard', '标准', 1180], ['wide', '宽版心', 1340]];
export const SCALES = [[0.92, '小'], [1, '标准'], [1.1, '大']];

const cleanPrefs = (p) => {
  const q = p && typeof p === 'object' ? p : {};
  let seed = /^#[0-9a-f]{6}$/i.test(String(q.seed || '')) ? String(q.seed).toLowerCase() : DEFAULT_SEED;
  let variant = ['fidelity', 'tonal', 'neutral'].includes(q.variant) ? q.variant : 'tonal';
  if (seed === '#18181b' && variant === 'tonal') seed = DEFAULT_SEED; // 旧默认升级到翡翠
  const paper = ['white', 'cream', 'fog'].includes(q.paper) ? q.paper : 'white';
  const mode = ['system', 'light', 'dark'].includes(q.mode) ? q.mode : 'system';
  const contrast = ['system', 'medium', 'high'].includes(q.contrast) ? (q.contrast === 'system' ? 'system' : 'high') : 'system';
  return { seed, variant, paper, mode, contrast };
};
const isDefault = (p) => p.seed === DEFAULT_PREFS.seed && p.variant === DEFAULT_PREFS.variant && p.paper === DEFAULT_PREFS.paper && p.contrast === DEFAULT_PREFS.contrast;

let raw = safeRead(APPEARANCE_KEY, null) || {};
const prefs0 = cleanPrefs(raw.prefs || {});
let state = {
  prefs: prefs0,
  scale: [0.92, 1, 1.1].includes(raw.scale) ? raw.scale : 1,
  reading: { line: (raw.reading && ['compact', 'standard', 'relaxed'].includes(raw.reading.line)) ? raw.reading.line : 'standard', width: (raw.reading && ['narrow', 'standard', 'wide'].includes(raw.reading.width)) ? raw.reading.width : 'standard' },
};
let enginePromise = null;
let pushTimer = null;
let lastBuiltCss = '';
let lastSurface = { light: '#f4f4f2', dark: '#0a0b0c' };

function loadEngine() {
  if (typeof window !== 'undefined' && window.ZwTheme) return Promise.resolve(window.ZwTheme);
  if (enginePromise) return enginePromise;
  enginePromise = new Promise((resolve, reject) => {
    try {
      const s = document.createElement('script');
      s.src = 'theme.js?v=__VERSION__';
      s.async = true;
      s.onload = () => window.ZwTheme ? resolve(window.ZwTheme) : reject(new Error('theme engine missing'));
      s.onerror = () => reject(new Error('theme engine load failed'));
      document.head.appendChild(s);
    } catch (e) { reject(e); }
  });
  return enginePromise;
}

// ?theme=light|dark 为临时预览（不持久化、不覆盖偏好），供截图/基准/排障使用；
// 用户亲手切换主题或修改明暗偏好时自动退出预览并从地址栏抹掉参数。
let previewTheme = (() => { try { const t = new URLSearchParams(location.search).get('theme'); return t === 'dark' || t === 'light' ? t : ''; } catch (e) { return ''; } })();
function clearPreview() {
  if (!previewTheme) return;
  previewTheme = '';
  try {
    const u = new URL(location.href);
    if (u.searchParams.has('theme')) {
      u.searchParams.delete('theme');
      history.replaceState(history.state, '', u.pathname + (u.search || '') + (u.hash || ''));
    }
  } catch (e) {}
}
const isDark = (p) => previewTheme ? previewTheme === 'dark' : (p.mode === 'dark' || (p.mode !== 'light' && typeof matchMedia === 'function' && matchMedia('(prefers-color-scheme: dark)').matches));

function applyDom() {
  const root = document.documentElement;
  const p = state.prefs;
  const dark = isDark(p);
  root.dataset.theme = dark ? 'dark' : 'light';
  root.dataset.paper = p.paper;
  root.dataset.style = p.variant;
  if (p.contrast === 'high') root.dataset.contrast = 'high'; else delete root.dataset.contrast;
  root.dataset.readingLine = state.reading.line;
  root.dataset.readingWidth = state.reading.width;
  root.style.fontSize = state.scale === 1 ? '' : (state.scale * 100) + '%';
  const wm = { narrow: 980, standard: 1180, wide: 1340 };
  root.style.setProperty('--zw-content-max', (wm[state.reading.width] || 1180) + 'px');
  const bg = dark ? lastSurface.dark : lastSurface.light;
  document.querySelectorAll('meta[name="theme-color"]').forEach((m) => { m.content = bg; m.media = 'all'; });
}

function persist() {
  const out = { prefs: state.prefs, engine: ENGINE, scale: state.scale, reading: state.reading, css: lastBuiltCss, surface: lastSurface };
  safeWrite(APPEARANCE_KEY, out);
}

async function rebuildCss() {
  if (isDefault(state.prefs)) {
    lastBuiltCss = '';
    const st = document.getElementById('zw-theme');
    if (st) st.remove();
    lastSurface = { light: '#f4f4f2', dark: '#0a0b0c' };
    return;
  }
  try {
    const T = await loadEngine();
    const built = T.build(state.prefs);
    lastBuiltCss = built.css;
    lastSurface = built.surface;
    let st = document.getElementById('zw-theme');
    if (!st) { st = document.createElement('style'); st.id = 'zw-theme'; document.head.appendChild(st); }
    st.textContent = built.css;
  } catch (e) { /* 引擎不可用时保留默认令牌 */ }
}

const pushDebounced = debounce(() => {
  api('/api/theme', { method: 'POST', body: state.prefs }).catch(() => {});
}, 600);

function commit(rebuild = true, push = true) {
  applyDom();
  if (rebuild) rebuildCss().then(() => { applyDom(); persist(); emit(); });
  else { persist(); emit(); }
  if (push) pushDebounced(); // 采纳宿主已有偏好时不再回写，保持只读加载零写入
  setS({ appearance: { ...getS().appearance, prefs: { ...state.prefs }, more: getS().appearance.more, loaded: true } });
}

function emit() {
  try { window.dispatchEvent(new CustomEvent('acumen:appearance', { detail: state })); } catch (e) {}
}

export const appearance = {
  get prefs() { return { ...state.prefs }; },
  get state() { return { prefs: { ...state.prefs }, scale: state.scale, reading: { ...state.reading } }; },
  init: async () => {
    // 首帧脚本已应用 data-theme；这里补齐 dataset 与缓存样式，再尝试从宿主同步一次偏好。
    applyDom();
    if (!isDefault(state.prefs) && !lastBuiltCss) { lastBuiltCss = raw.css || ''; if (raw.surface) lastSurface = raw.surface; }
    if (!lastBuiltCss && !isDefault(state.prefs)) await rebuildCss();
    applyDom();
    setS({ appearance: { ...getS().appearance, prefs: { ...state.prefs }, loaded: true } });
    if (typeof matchMedia === 'function') {
      try { const mq = matchMedia('(prefers-color-scheme: dark)'); const on = () => { if (state.prefs.mode === 'system') applyDom(); }; if (mq.addEventListener) mq.addEventListener('change', on); else if (mq.addListener) mq.addListener(on); } catch (e) {}
    }
    // 宿主保存的偏好（换设备/清缓存后仍能恢复）
    try {
      const remote = await api('/api/theme');
      const rp = remote && remote.seed ? cleanPrefs(remote) : null;
      if (rp && JSON.stringify(rp) !== JSON.stringify(state.prefs)) {
        // 仅当本地没有主动保存过外观时才采纳宿主偏好，避免覆盖本机刚做的选择
        if (!raw.prefs) { state.prefs = rp; commit(false, false); await rebuildCss(); applyDom(); persist(); }
      }
    } catch (e) {}
    emit();
  },
  setPrefs(patch) { if (patch && 'mode' in patch) clearPreview(); state.prefs = cleanPrefs({ ...state.prefs, ...patch }); commit(true); },
  setScale(scale) { state.scale = [0.92, 1, 1.1].includes(Number(scale)) ? Number(scale) : 1; commit(false); },
  setReading(patch) {
    const r = { ...state.reading, ...patch };
    if (['compact', 'standard', 'relaxed'].includes(r.line)) state.reading.line = r.line;
    if (['narrow', 'standard', 'wide'].includes(r.width)) state.reading.width = r.width;
    commit(false);
  },
  setMore(open) { setS({ appearance: { ...getS().appearance, more: !!open } }); },
  reset() { state = { prefs: cleanPrefs({}), scale: 1, reading: { line: 'standard', width: 'standard' } }; commit(true); },
  async pickImage(file) {
    try {
      const T = await loadEngine();
      const url = URL.createObjectURL(file);
      const img = await new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = url; });
      const canvas = document.createElement('canvas'); const w = 128, h = Math.max(1, Math.round(128 * img.height / Math.max(1, img.width)));
      canvas.width = w; canvas.height = h;
      const ctx = canvas.getContext('2d'); ctx.drawImage(img, 0, 0, w, h);
      const data = ctx.getImageData(0, 0, w, h).data;
      URL.revokeObjectURL(url);
      return T.fromImage(data, 4);
    } catch (e) { return []; }
  },
  summary() {
    const p = state.prefs;
    const paper = (PAPERS.find((x) => x[0] === p.paper) || PAPERS[0])[1];
    const variant = (VARIANTS.find((x) => x[0] === p.variant) || VARIANTS[1])[1];
    const seed = (SEEDS.find((x) => x[0] === p.seed) || [null, '自定义'])[1];
    const mode = p.mode === 'system' ? '明暗跟随系统' : (p.mode === 'dark' ? '深色' : '浅色');
    const scale = (SCALES.find((x) => x[0] === state.scale) || [1, '标准'])[1];
    const line = (LINES.find((x) => x[0] === state.reading.line) || LINES[1])[1];
    return paper + ' · ' + seed + ' · ' + variant + ' · ' + mode + ' · 字号' + scale + ' · 行距' + line;
  },
  toggleMode(fromEl) {
    const p = state.prefs;
    const dark = isDark(p);
    const next = dark ? 'light' : 'dark';
    clearPreview();
    const doIt = () => { state.prefs = cleanPrefs({ ...state.prefs, mode: next }); commit(true); };
    const reduce = typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (!document.startViewTransition || reduce) { doIt(); return; }
    let x = window.innerWidth - 44, y = 44;
    if (fromEl && fromEl.getBoundingClientRect) { const r = fromEl.getBoundingClientRect(); x = r.left + r.width / 2; y = r.top + r.height / 2; }
    try {
      const vt = document.startViewTransition(doIt);
      vt.ready.then(() => {
        const rr = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
        document.documentElement.animate(
          { clipPath: ['circle(0px at ' + x + 'px ' + y + 'px)', 'circle(' + rr + 'px at ' + x + 'px ' + y + 'px)'] },
          { duration: 460, easing: 'cubic-bezier(.22,1,.36,1)', pseudoElement: '::view-transition-new(root)' }
        );
      }).catch(() => {});
    } catch (e) { doIt(); }
  },
  isDark: () => isDark(state.prefs),
  loadEngine,
};
