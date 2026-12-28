/* 知微 Lumen 控制台入口：外壳（侧栏/顶栏/Dock）、页面路由、全局快捷键、手势与启动流程。 */
import { h, render, Fragment, memo, useState, useEffect, useRef } from './core/runtime.js';
import { store, getS, setS, useStore, toast, confirmDialog, withBusy } from './core/store.js';
import { api } from './core/api.js';
import { refreshState, startPolling, totals, healthTone, updateEntries } from './core/data.js';
import { initRouter, go, back, openSheet, closeSheet, hasUnsavedDrafts, PAGE_META, MAIN_TABS, isMainTab } from './core/router.js';
import { appearance } from './core/appearance.js';
import { Icon, Logo, ThemeIcon } from './ui/icons.js';
import { ConfirmHost, ToastHost, LightboxHost } from './ui/overlays.js';
import { PaletteHost } from './ui/palette.js';
import { PickerHost } from './pages/picker.js';
import { SheetHost } from './pages/sheets.js';
import { HomePage } from './pages/home.js';
import { InstalledPage, AvailablePage, ConfigPage } from './pages/library.js';
import { MemoryPage } from './pages/memory.js';
import { JobsPage, RecoveryPage } from './pages/jobs.js';
import { SettingsPage } from './pages/settings.js';
import { UpdatesPage } from './pages/updates.js';
import { LogsPage } from './pages/logs.js';
import { AuditPage, BackupsPage } from './pages/audit.js';
import { AppearancePage } from './pages/appearance.js';
import { OaiPage } from './pages/oai.js';
import { AmbientPage } from './pages/ambient.js';

const PAGES = {
  home: HomePage, installed: InstalledPage, available: AvailablePage, memory: MemoryPage, jobs: JobsPage, recovery: RecoveryPage,
  settings: SettingsPage, config: ConfigPage, updates: UpdatesPage, appearance: AppearancePage, logs: LogsPage, audit: AuditPage,
  backups: BackupsPage, oai: OaiPage, ambient: AmbientPage,
};

const NAV = [
  { tab: 'home', label: '首页', icon: 'home' },
  { tab: 'installed', label: '功能', icon: 'grid' },
  { tab: 'memory', label: '记忆', icon: 'history' },
  { tab: 'jobs', label: '任务', icon: 'clock' },
  { tab: 'settings', label: '设置', icon: 'gear' },
];
const TOOLS = [
  { tab: 'updates', label: '更新与版本', icon: 'update' },
  { tab: 'recovery', label: '运行状态', icon: 'pulse' },
  { tab: 'logs', label: '实时日志', icon: 'terminal' },
];

export function mainGroupOf(tab) {
  if (MAIN_TABS.includes(tab)) return tab;
  if (tab === 'available' || tab === 'config' || tab === 'oai' || tab === 'ambient') return 'installed';
  if (tab === 'recovery') return 'jobs';
  return 'settings';
}

/* ---------- 状态订阅小组件 ---------- */
function JobsBadge() {
  const n = useStore((s) => { const d = s.data; if (!d) return 0; const r = d.receipts_summary || {}; return Number(r.failed || 0) + Number(r.unresolved || 0); });
  return n > 0 ? h('span', { class: 'count-badge nav-badge', 'aria-label': n + ' 条回执待处理' }, n > 99 ? '99+' : String(n)) : null;
}

function StatusLine() {
  const data = useStore((s) => s.data);
  const err = useStore((s) => s.stateErr);
  let text = '正在连接…', state = '';
  if (err) { text = err.kind === 'unauth' ? '口令已失效' : '连接中断'; state = 'err'; }
  else if (data) {
    const conns = (data.satori && data.satori.connections) || [];
    const live = conns.filter((c) => c.connected || c.events_live || c.online).length;
    if (!conns.length) { text = '未连接账号'; state = ''; }
    else if (live === conns.length) { text = live + ' 个账号在线'; state = 'ok'; }
    else { text = live + '/' + conns.length + ' 个账号在线'; state = 'warn'; }
  }
  return h('span', { class: 'brand-status' }, h('i', { class: 'dot' + (state ? ' ' + state : '') }), h('span', { class: 'status-line' }, text));
}

function BrandButton({ cls = 'ab-brand' }) {
  return h('button', { class: cls, type: 'button', onClick: () => go('home'), 'aria-label': '知微，回到首页' },
    h(Logo, { size: 34 }),
    h('span', { class: 'brand-copy ab-brand-copy' },
      h('span', { class: 'brand-name' }, '知微'),
      h(StatusLine)
    )
  );
}

function Rail() {
  const tab = useStore((s) => s.tab);
  const version = useStore((s) => { const d = s.data; return d ? ((d.console_version || '') + '|' + ((d.host && d.host.version) || '')) : ''; });
  const group = mainGroupOf(tab);
  const [cv, hv] = version.split('|');
  return h('aside', { class: 'rail' },
    h(BrandButton, { cls: 'rail-brand' }),
    h('nav', { class: 'rail-nav', 'aria-label': '主导航' },
      NAV.map((it) => h('button', {
        key: it.tab, class: 'nav-item' + (group === it.tab ? ' on' : ''), type: 'button', title: it.label, 'aria-label': it.label,
        'aria-current': group === it.tab ? 'page' : undefined, onClick: () => go(it.tab),
      }, h(Icon, { name: it.icon, cls: 'nav-ico' }), h('span', { class: 'nav-label' }, it.label), it.tab === 'jobs' ? h(JobsBadge) : null))
    ),
    h('div', { class: 'rail-sep' }),
    h('div', { class: 'rail-tools', 'aria-label': '工具' },
      TOOLS.map((it) => h('button', {
        key: it.tab, class: 'nav-item' + (tab === it.tab ? ' on' : ''), type: 'button', title: it.label, 'aria-label': it.label,
        'aria-current': tab === it.tab ? 'page' : undefined, onClick: () => go(it.tab),
      }, h(Icon, { name: it.icon, cls: 'nav-ico' }), h('span', { class: 'nav-label' }, it.label)))
    ),
    h('div', { class: 'rail-foot' },
      h('div', { class: 'rail-version' }, h('span', null, '控制台 ', h('b', null, cv || '—')), h('span', null, '· 宿主 ', h('b', null, hv || '—'))),
      h('button', { class: 'nav-item', type: 'button', onClick: () => setS({ palette: true }), title: '命令面板' }, h(Icon, { name: 'search', cls: 'nav-ico' }), h('span', { class: 'nav-label' }, '快速查找'), h('kbd', { class: 'kbd', style: { marginLeft: 'auto' } }, 'Ctrl K')),
      h('button', { class: 'nav-item', type: 'button', onClick: () => openSheet({ type: 'help' }), title: '帮助与指令' }, h(Icon, { name: 'book', cls: 'nav-ico' }), h('span', { class: 'nav-label' }, '帮助与指令'))
    )
  );
}

function ThemeBtn() {
  const prefs = useStore((s) => s.appearance.prefs);
  const dark = prefs ? (prefs.mode === 'dark' || (prefs.mode === 'system' && typeof matchMedia === 'function' && matchMedia('(prefers-color-scheme: dark)').matches)) : false;
  const label = dark ? '切换到浅色模式' : '切换到深色模式';
  return h('button', { class: 'icon-btn theme-toggle', id: 'btn-theme', type: 'button', title: label, 'aria-label': label, 'aria-pressed': dark ? 'true' : 'false', onClick: (e) => appearance.toggleMode(e.currentTarget) }, h(ThemeIcon));
}

function Appbar() {
  const tab = useStore((s) => s.tab);
  const meta = PAGE_META[tab] || {};
  const main = isMainTab(tab);
  return h('header', { class: 'appbar' + (main ? ' is-main' : '') },
    h('div', { class: 'ab-left' },
      main ? h(BrandButton, { cls: 'ab-brand' }) : h('button', { class: 'icon-btn ab-back', type: 'button', 'aria-label': '返回', title: '返回', onClick: back }, h(Icon, { name: 'back' })),
      h('button', { class: 'ab-search', type: 'button', 'aria-label': '打开命令面板', onClick: () => setS({ palette: true }) },
        h(Icon, { name: 'search' }), h('span', { class: 'ab-search-text' }, '搜索功能、设置或指令'), h('kbd', { class: 'kbd' }, 'Ctrl K'))
    ),
    h('div', { class: 'ab-actions' },
      h('button', { class: 'icon-btn ab-search-m', type: 'button', 'aria-label': '搜索（Ctrl K）', title: '搜索（Ctrl K）', onClick: () => setS({ palette: true }) }, h(Icon, { name: 'search' })),
      h('button', { class: 'icon-btn', type: 'button', 'aria-label': '帮助与指令', title: '帮助与指令', onClick: () => openSheet({ type: 'help' }) }, h(Icon, { name: 'book' })),
      h(ThemeBtn)
    )
  );
}

function Dock() {
  const tab = useStore((s) => s.tab);
  const group = mainGroupOf(tab);
  const idx = Math.max(0, MAIN_TABS.indexOf(group));
  const [peek, setPeek] = useState(null);
  const drag = useRef(null);
  const itemIndexAt = (rects, x) => rects.findIndex((r) => x >= r.left && x <= r.right);
  const onPointerDown = (e) => {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    const rects = Array.from(e.currentTarget.querySelectorAll('.dock-item')).map((el) => el.getBoundingClientRect());
    drag.current = { rects, startX: e.clientX, startY: e.clientY, moved: false, pointerType: e.pointerType };
  };
  const onPointerMove = (e) => {
    const d = drag.current; if (!d) return;
    const dx = e.clientX - d.startX, dy = e.clientY - d.startY;
    if (!d.moved) { if (Math.hypot(dx, dy) < 10) return; if (Math.abs(dy) > Math.abs(dx) * 1.4) { drag.current = null; return; } d.moved = true; }
    const i = itemIndexAt(d.rects, e.clientX);
    if (i >= 0) { if (!peek || peek.i !== i) setPeek({ i, label: NAV[i].label, icon: NAV[i].icon }); }
    else if (peek) setPeek(null);
  };
  const onPointerUp = (e) => {
    const d = drag.current; drag.current = null;
    if (d && d.moved) {
      const i = itemIndexAt(d.rects, e.clientX);
      if (i >= 0 && i !== idx) go(NAV[i].tab);
    }
    setPeek(null);
  };
  const cancel = () => { drag.current = null; setPeek(null); };
  return h(Fragment, null,
    h('nav', { class: 'dock', 'aria-label': '主导航', onPointerDown, onPointerMove, onPointerUp, onPointerCancel: cancel },
      h('span', { class: 'dock-ind', 'aria-hidden': 'true', style: { transform: 'translateX(' + (9 + idx * 58) + 'px)' } }),
      NAV.map((it, i) => h('button', {
        key: it.tab, class: 'dock-item' + (i === idx ? ' on' : ''), type: 'button', 'aria-label': it.label, title: it.label,
        'aria-current': i === idx ? 'page' : undefined, onClick: () => go(it.tab),
      }, h(Icon, { name: it.icon }), it.tab === 'jobs' ? h(JobsBadge) : null))
    ),
    peek ? h('div', { class: 'dock-peek show', 'aria-hidden': 'true' }, h(Icon, { name: peek.icon }), h('b', null, peek.label)) : null
  );
}

function PageView() {
  const tab = useStore((s) => s.tab);
  const navDir = useStore((s) => s.navDir || 'fwd');
  const Comp = PAGES[tab] || HomePage;
  return h('div', { class: 'page' + (navDir === 'back' ? ' page-enter-back' : ''), key: tab }, h(Comp));
}

const App = memo(function App() {
  return h('div', { class: 'shell' },
    h(Rail),
    h('div', { class: 'frame' },
      h(Appbar),
      h('main', { id: 'main', class: 'main', tabindex: '-1' }, h(PageView))
    ),
    h(Dock)
  );
}, () => true);

function Layers() {
  return h(Fragment, null,
    h(SheetHost),
    h(PickerHost),
    h(PaletteHost),
    h(ConfirmHost),
    h(LightboxHost),
    h(ToastHost)
  );
}

/* ---------- 全局监听 ---------- */
function installGlobalListeners() {
  let raf = 0;
  const onScroll = () => {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      const y = window.scrollY || document.documentElement.scrollTop || 0;
      document.documentElement.dataset.scrolled = y > 4 ? '1' : '0';
      document.body.dataset.dockScrolled = y > 80 ? '1' : '0';
    });
  };
  window.addEventListener('scroll', onScroll, { passive: true });

  document.addEventListener('keydown', (e) => {
    const s = getS();
    const mod = e.ctrlKey || e.metaKey;
    const t = e.target;
    const typing = t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable);
    if (mod && (e.key === 'k' || e.key === 'K')) { e.preventDefault(); if (!s.confirm && !s.picker) setS({ palette: !s.palette }); return; }
    if (e.key === '/' && !typing && !mod && !s.sheet && !s.confirm && !s.picker && !s.lightbox) { e.preventDefault(); setS({ palette: true }); return; }
    if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); back(); return; }
    if (e.altKey && e.key === 'ArrowRight') {
      e.preventDefault();
      if (s.sheet || s.palette || s.confirm || s.picker) return;
      const idx = MAIN_TABS.indexOf(mainGroupOf(s.tab));
      go(MAIN_TABS[(idx + 1) % MAIN_TABS.length]);
      return;
    }
    if (e.key === 'Escape' && !s.confirm && !s.picker && !s.palette) {
      if (s.lightbox) { setS({ lightbox: null }); return; }
      if (s.sheet) { e.preventDefault(); closeSheet(); }
    }
  });

  window.addEventListener('beforeunload', (e) => { if (hasUnsavedDrafts()) { e.preventDefault(); e.returnValue = ''; return ''; } });

  // 移动端左右滑：主页面切换；二级页右滑返回。
  let sw = null;
  document.addEventListener('touchstart', (e) => {
    if (e.touches.length !== 1) { sw = null; return; }
    const s = getS();
    if (s.sheet || s.palette || s.confirm || s.picker || s.lightbox) { sw = null; return; }
    const t = e.target;
    if (t && t.closest && t.closest('.seg, input, textarea, select, [data-noswipe], .dock, .rail, .sheet, .palette, .picker')) { sw = null; return; }
    if (t && t.closest && t.closest('.hscroll')) { sw = null; return; }
    sw = { x: e.touches[0].clientX, y: e.touches[0].clientY, at: Date.now() };
  }, { passive: true });
  document.addEventListener('touchend', (e) => {
    if (!sw || !e.changedTouches.length) return;
    const dx = e.changedTouches[0].clientX - sw.x, dy = e.changedTouches[0].clientY - sw.y, dt = Date.now() - sw.at;
    sw = null;
    if (dt > 700 || Math.abs(dx) < 72 || Math.abs(dx) < Math.abs(dy) * 1.7) return;
    const s = getS();
    if (s.sheet) return;
    if (!isMainTab(s.tab)) { if (dx > 0) back(); return; }
    const idx = MAIN_TABS.indexOf(s.tab);
    if (dx < 0) go(MAIN_TABS[(idx + 1) % MAIN_TABS.length]);
    else if (idx > 0) go(MAIN_TABS[idx - 1]);
  }, { passive: true });

  // 安装本地插件包
  document.addEventListener('change', async (e) => {
    const t = e.target;
    if (t && t.id === 'file-install' && t.files && t.files[0]) {
      const file = t.files[0];
      t.value = '';
      await withBusy(async () => {
        try {
          const buf = await file.arrayBuffer();
          const r = await api('/api/install', { method: 'POST', body: buf, raw: true, contentType: 'application/octet-stream', timeout: 120000 });
          const o = r.outcome || r;
          toast('已安装 ' + (o.id || '插件') + ' ' + (o.version || ''), 'ok');
          await refreshState(true);
        } catch (err) { toast('安装失败：' + (err.message || err), 'err'); }
      });
    }
  });
}

function registerSW() {
  try {
    if ('serviceWorker' in navigator && (location.protocol === 'http:' || location.protocol === 'https:')) {
      const on = () => navigator.serviceWorker.register('sw.js?v=' + __VERSION__).catch(() => {});
      if (document.readyState === 'complete') on(); else window.addEventListener('load', on, { once: true });
    }
  } catch (e) {}
}

function boot() {
  try { window.__ACUMEN_UI__ = __VERSION__; } catch (e) {}
  initRouter();
  render(h(App), document.getElementById('app'));
  render(h(Layers), document.getElementById('layers'));
  installGlobalListeners();
  appearance.init();
  registerSW();
  refreshState().then(() => { document.body.dataset.boot = 'ready'; });
  startPolling();
  // 兜底：初始化异常时也让启动画面结束
  setTimeout(() => { if (document.body.dataset.boot === 'loading') document.body.dataset.boot = 'ready'; }, 2500);
}

if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot); else boot();
