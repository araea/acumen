/* 路由与历史：tab、二级页、弹层深链（?plugin= / ?panel= / ?view=help / ?catalog= / ?sticker=）。
   弹层入栈后由返回键/手势关闭；未保存的配置草稿在离开前会确认。 */
import { store, getS, setS, confirmDialog } from './store.js';

export const MAIN_TABS = ['home', 'installed', 'memory', 'jobs', 'settings'];
export const TABS = ['home', 'installed', 'available', 'memory', 'jobs', 'recovery', 'settings', 'config', 'updates', 'appearance', 'logs', 'audit', 'backups', 'oai', 'ambient'];
export const PAGE_META = {
  home: { title: '首页', parent: 'home' },
  installed: { title: '功能', parent: 'installed' },
  available: { title: '发现新功能', parent: 'installed', back: 'installed' },
  config: { title: '全部插件配置', parent: 'installed', back: 'installed' },
  oai: { title: 'AI 供应商与房间', parent: 'installed', back: 'installed' },
  ambient: { title: '群聊搭话', parent: 'installed', back: 'installed' },
  updates: { title: '更新与版本', parent: 'settings', back: 'settings' },
  appearance: { title: '外观与主题', parent: 'settings', back: 'settings' },
  logs: { title: '实时日志', parent: 'settings', back: 'settings' },
  audit: { title: '审计记录', parent: 'settings', back: 'settings' },
  backups: { title: '配置备份', parent: 'settings', back: 'settings' },
  settings: { title: '设置', parent: 'settings' },
  memory: { title: '记忆', parent: 'memory' },
  jobs: { title: '任务', parent: 'jobs' },
  recovery: { title: '待处理回执', parent: 'jobs', back: 'jobs' },
};
export const isMainTab = (tab) => MAIN_TABS.includes(tab);

let tabStack = [];
let internal = false; // 内部 history 操作时忽略 popstate
let lastUrl = '';

export function urlFor(tab, sheet) {
  const q = new URLSearchParams();
  if (tab && tab !== 'home') q.set('tab', tab);
  if (sheet) {
    if (sheet.type === 'plugin') q.set('plugin', sheet.id);
    else if (sheet.type === 'panel') { q.set('plugin', sheet.pluginId); q.set('panel', sheet.panelId); }
    else if (sheet.type === 'catalog') q.set('catalog', sheet.id);
    else if (sheet.type === 'help') q.set('view', 'help');
    else if (sheet.type === 'sticker') q.set('sticker', sheet.id);
  }
  const s = q.toString();
  return location.pathname + (s ? '?' + s : '');
}

function sheetFromUrl(q) {
  if (q.get('plugin')) return q.get('panel') ? { type: 'panel', pluginId: q.get('plugin'), panelId: q.get('panel') } : { type: 'plugin', id: q.get('plugin') };
  if (q.get('catalog')) return { type: 'catalog', id: q.get('catalog') };
  if (q.get('view') === 'help') return { type: 'help' };
  if (q.get('sticker')) return { type: 'sticker', id: q.get('sticker') };
  return null;
}

function writeHistory(mode, tab, sheet) {
  if (mode === 'none') return;
  const url = urlFor(tab, sheet);
  lastUrl = location.pathname + location.search;
  internal = true;
  try {
    const state = Object.assign({ acu: true }, sheet ? { acuSheet: true } : {});
    if (mode === 'push') history.pushState(state, '', url);
    else history.replaceState(Object.assign({}, history.state, state), '', url);
  } finally { setTimeout(() => { internal = false; }, 0); }
}

export function hasUnsavedDrafts() {
  const s = getS();
  const ids = Object.keys(s.drafts || {});
  for (const id of ids) {
    const d = s.drafts[id], b = (s.base || {})[id];
    if (d && b && JSON.stringify(d) !== JSON.stringify(b)) return true;
  }
  return false;
}

export function discardDrafts() {
  setS({ drafts: {}, base: {}, cfg: { q: '', terms: [], dirtyOnly: false, active: '' } });
}

/* 离开当前（可能脏的）配置前的守卫；返回 true 表示可继续离开。 */
export async function guardLeave({ save } = {}) {
  const s = getS();
  if (!(s.sheet && s.sheet.type === 'plugin') || !hasUnsavedDrafts()) return true;
  if (save && typeof save === 'function') {
    const r = await confirmDialog({ title: '放弃未保存的修改？', body: '当前插件配置有尚未保存的修改。', confirmLabel: '放弃并离开', cancelLabel: '继续编辑', danger: true });
    if (!r) return false;
    discardDrafts();
    return true;
  }
  const r = await confirmDialog({ title: '放弃未保存的修改？', body: '当前插件配置有尚未保存的修改，离开后将丢失。', confirmLabel: '放弃并离开', cancelLabel: '继续编辑', danger: true });
  if (!r) return false;
  discardDrafts();
  return true;
}

export function go(tab, opts = {}) {
  if (!TABS.includes(tab)) tab = 'home';
  const s = getS();
  if (tab === s.tab && !s.sheet) { if (opts.settingsTab) setS({ settingsTab: opts.settingsTab }); window.scrollTo(0, 0); return; }
  const doGo = () => {
    if (s.sheet) {
      setS({ sheet: null, tab, settingsTab: opts.settingsTab || s.settingsTab, navDir: opts.back ? 'back' : 'fwd' });
    } else {
      setS({ tab, settingsTab: opts.settingsTab || s.settingsTab, navDir: opts.back ? 'back' : 'fwd' });
    }
    if (opts.replace) { tabStack[tabStack.length - 1] = tab; writeHistory('replace', tab, null); }
    else if (opts.back) { writeHistory('push', tab, null); }
    else { tabStack.push(tab); if (tabStack.length > 30) tabStack.shift(); writeHistory('push', tab, null); }
    try { window.scrollTo(0, 0); } catch (e) {}
    const main = document.getElementById('main'); if (main) main.scrollTop = 0;
  };
  if (s.sheet && s.sheet.type === 'plugin' && hasUnsavedDrafts()) { guardLeave().then((ok) => { if (ok) doGo(); }); return; }
  doGo();
}

export function openSheet(sheet, opts = {}) {
  const s = getS();
  const baseTab = opts.tab || s.tab;
  setS({ sheet, tab: baseTab });
  if (!opts.noHistory) writeHistory(opts.replace ? 'replace' : 'push', baseTab, sheet);
}

export function closeSheet(opts = {}) {
  const s = getS();
  if (!s.sheet) return;
  if (s.sheet.type === 'plugin' && hasUnsavedDrafts() && !opts.force) { guardLeave().then((ok) => { if (ok) doClose(); }); return; }
  doClose();
}
function doClose() {
  const st = history.state;
  setS({ sheet: null });
  if (st && st.acuSheet) { internal = true; try { history.back(); } catch (e) {} setTimeout(() => { internal = false; }, 60); }
  else writeHistory('replace', getS().tab, null);
}

export function currentParent() {
  const s = getS();
  const meta = PAGE_META[s.tab] || {};
  const prev = tabStack.length > 1 ? tabStack[tabStack.length - 2] : null;
  if (prev && prev !== s.tab) return prev;
  return meta.back || meta.parent || 'home';
}

export function back() {
  const s = getS();
  if (s.sheet) { closeSheet(); return; }
  if (s.palette) { setS({ palette: false }); return; }
  if (!isMainTab(s.tab)) { go(currentParent(), { back: true }); return; }
  if (tabStack.length > 1) { tabStack.pop(); go(tabStack[tabStack.length - 1], { back: true, replace: false }); return; }
  go('home', { back: true });
}

export function popToSheetClose() {
  // popstate 已回到关闭状态
  setS({ sheet: null });
}

function applyUrl() {
  const q = new URLSearchParams(location.search);
  const tabParam = q.get('tab');
  const sheet = sheetFromUrl(q);
  let tab = TABS.includes(tabParam) ? tabParam : (getS().tab || 'home');
  if (sheet) {
    if (sheet.type === 'sticker') tab = 'ambient';
    else if (sheet.type !== 'help' && !tabParam) tab = 'installed';
  }
  setS({ tab, sheet, palette: false });
  if (sheet && sheet.type === 'panel') {
    // 面板深链需要等状态数据就绪后由弹层自行解析
  }
  try { window.scrollTo(0, 0); } catch (e) {}
}

export function initRouter() {
  lastUrl = location.pathname + location.search;
  const q = new URLSearchParams(location.search);
  const startTab = TABS.includes(q.get('tab')) ? q.get('tab') : 'home';
  const sheet = sheetFromUrl(q);
  let tab = startTab;
  if (sheet && !q.get('tab')) tab = sheet.type === 'sticker' ? 'ambient' : (sheet.type === 'help' ? 'home' : 'installed');
  tabStack = [tab];
  setS({ tab, sheet });
  // 规范化 history.state，保证返回键始终有可回退的条目
  try { history.replaceState(Object.assign({ acu: true }, sheet ? { acuSheet: true } : {}), '', location.href); } catch (e) {}
  window.addEventListener('popstate', () => {
    if (internal) return;
    const s = getS();
    if (s.sheet && s.sheet.type === 'plugin' && hasUnsavedDrafts()) {
      // 先恢复 URL 并询问
      confirmDialog({ title: '放弃未保存的修改并返回？', body: '当前插件配置有尚未保存的修改，返回后将丢失。', confirmLabel: '放弃并返回', cancelLabel: '继续编辑', danger: true }).then((ok) => {
        if (ok) { discardDrafts(); applyUrl(); }
        else { writeHistory('push', s.tab, s.sheet); }
      });
      return;
    }
    if (s.sheet && s.sheet.type === 'plugin') discardDrafts();
    applyUrl();
  });
}
