/* 全局状态：一个可订阅的 store + 筛选切片 hook + toast/confirm 等服务。 */
import { createStore, useState, useRef, useEffect } from './runtime.js';
import { safeRead, safeWrite, uid } from './util.js';

export const store = createStore({
  booted: false,
  tab: 'home',
  settingsTab: 'general',
  sheet: null,          // 弹层：{ type:'plugin'|'panel'|'help'|'catalog'|'sticker', ... }
  palette: false,
  confirm: null,
  picker: null,
  lightbox: null,
  toast: null,
  data: null, stateEtag: '', stateErr: null, stateAt: 0, refreshing: false,
  recent: [],
  drafts: {}, base: {}, cfg: { q: '', terms: [], dirtyOnly: false, active: '' },
  lib: { tab: 'installed', q: '', section: 'all', status: 'all', sort: 'default', batch: null },
  mem: {
    q: '', group: '', user: '', kind: 'all', range: 'all', since: '', until: '',
    groups: null, users: [], index: null, facetsError: '', usersLoading: false,
    results: null, hasMore: false, relaxed: false, elapsed: 0, loading: false, more: false,
    error: '', expanded: null, contexts: {}, ctxLoading: '', seq: 0, searched: false,
  },
  jobs: { data: null, error: '', loading: false, filter: 'all', limit: 24, at: 0 },
  recovery: {
    receipts: null, failed: null, unverified: null, dismissed: null, tasks: null,
    error: '', loading: false, at: 0, failFilter: 'all',
    openDismissed: false, openUnverified: false, tasksExpanded: false, lastReconcile: '',
  },
  settings: { data: null, form: null, initial: '', error: '', loading: false, saving: false, backup: null, scopeQuick: 'all', tab: 'general', dirIndex: null, dirAt: 0, issue: null },
  updates: { checking: false, applying: '', at: 0, openAdvanced: false },
  logs: {
    mode: 'system',
    entries: [], files: [], total: 0, q: '', level: '', file: '', follow: true, paused: false, away: 0,
    err: '', busy: false, stream: false, loadedAt: 0,
    events: [], evTotal: 0, evLatest: 0, evCounts: {}, evQ: '', evGroup: '', evPlatform: '', evFilter: 'all',
    evFollow: true, evPaused: false, evAway: 0, evLimit: 200, evErr: '', evBusy: false, evStream: false,
  },
  audit: { items: null, error: '', loading: false, q: '' },
  backups: { list: null, error: '', loading: false, detail: null, detailError: '', busy: false },
  help: { data: null, error: '', loading: false, q: '', cat: 'all', plugin: '', all: false, open: {} },
  appearance: { prefs: null, more: false, loaded: false },
  oai: { data: null, error: '', loading: false, busy: '', tab: 'providers', room: null, roomLoading: false, roomError: '', roomEdit: null, roomOriginal: '', result: null },
  ambient: { data: null, error: '', loading: false, busy: '', tab: 'files', file: 'persona', texts: {}, dirty: {}, recordsOpen: false, stickerQ: '', stickerBusy: '' },
});

export const getS = () => store.get();
export const setS = (patch) => store.set(patch);
export const subscribe = (fn) => store.subscribe(fn);

/* 切片订阅：选择器返回值按 eq 比较，只在真正变化时重渲染该组件。 */
export function useStore(sel, eq = Object.is) {
  const [, force] = useState(0);
  const r = useRef(null);
  if (!r.current) r.current = { sel, eq, val: undefined, force };
  r.current.sel = sel; r.current.eq = eq; r.current.force = force;
  const val = sel(store.get());
  if (!r.current.eq(r.current.val, val)) r.current.val = val;
  useEffect(() => store.subscribe(() => {
    const c = r.current;
    if (!c) return;
    const next = c.sel(store.get());
    if (!c.eq(c.val, next)) { c.val = next; c.force((n) => n + 1); }
  }), []);
  return val;
}

/* ---------- 最近使用的功能 ---------- */
export function recentPlugins() {
  return safeRead('acumen_recent', []).filter((x) => x && x.id);
}
export function touchRecent(id, extra = {}) {
  if (!id) return;
  const list = recentPlugins().filter((x) => x.id !== id);
  list.unshift({ id, at: Date.now(), ...extra });
  safeWrite('acumen_recent', list.slice(0, 8));
  setS({ recent: recentPlugins() });
}

/* ---------- Toast ---------- */
let toastTimer = null;
let toastId = 0;
export function toast(msg, opts = {}) {
  const o = typeof opts === 'string' ? { tone: opts } : (opts || {});
  const id = ++toastId;
  const ttl = o.ttl != null ? o.ttl : (o.action ? 8000 : (o.tone === 'err' ? 5200 : 3000));
  setS({ toast: { id, msg: String(msg), tone: o.tone || 'default', action: o.action || null, ttl } });
  if (toastTimer) clearTimeout(toastTimer);
  if (ttl > 0) toastTimer = setTimeout(() => { const cur = store.get().toast; if (cur && cur.id === id) setS({ toast: null }); }, ttl);
}
export function dismissToast(id) {
  const cur = store.get().toast;
  if (!cur || (id && cur.id !== id)) return;
  if (toastTimer) clearTimeout(toastTimer);
  setS({ toast: null });
}
export function toastErr(e, prefix = '') {
  const msg = (e && e.message) ? e.message : String(e || '操作失败');
  toast(prefix ? prefix + '：' + msg : msg, { tone: 'err' });
}

/* ---------- 确认框（Promise） ---------- */
export function confirmDialog(opts) {
  return new Promise((resolve) => {
    const prev = store.get().confirm;
    if (prev && prev.resolve) prev.resolve(false);
    setS({ confirm: { id: uid(), resolve, title: opts.title || '请确认', body: opts.body || '', summary: opts.summary || '', confirmLabel: opts.confirmLabel || '确认', cancelLabel: opts.cancelLabel || '取消', danger: !!opts.danger, extraLabel: opts.extraLabel || '', extraValue: opts.extraValue || '' } });
  });
}
export function settleConfirm(value) {
  const c = store.get().confirm;
  if (!c) return;
  setS({ confirm: null });
  if (c.resolve) c.resolve(value);
}

/* ---------- 忙碌计数（进度条） ---------- */
let busyCount = 0;
let busyTimer = null;
export function busy(delta) {
  busyCount = Math.max(0, busyCount + delta);
  if (busyCount > 0) {
    if (!busyTimer) busyTimer = setTimeout(() => { busyTimer = null; document.documentElement.dataset.busy = '1'; }, 140);
  } else if (busyTimer) { clearTimeout(busyTimer); busyTimer = null; document.documentElement.dataset.busy = '0'; }
  if (busyCount === 0 && !busyTimer) document.documentElement.dataset.busy = '0';
}
export async function withBusy(fn) {
  busy(1);
  try { return await fn(); } finally { busy(-1); }
}
