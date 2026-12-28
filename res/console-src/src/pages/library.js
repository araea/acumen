/* 功能库：已安装、发现新功能、批量管理、目录详情、全部插件配置索引。 */
import { h, memo, useState, useEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, recentPlugins, touchRecent } from '../core/store.js';
import { go, openSheet, closeSheet } from '../core/router.js';
import { refreshState, updateEntries, sectionOf, sectionLabel, sectionShort, sectionIcon, SECTION_ORDER, permLabel, pluginById, catalogById, featureOf } from '../core/data.js';
import { norm, queryTerms, matchAll, fmtSize, verCmp, relTime } from '../core/util.js';
import { Icon, Btn, IconBtn, Chip, Dot, Switch, Segmented, SearchBox, Empty, PageHead, SectionHead, Loading, useMedia } from '../ui/primitives.js';
import { setFeatureEnabled, installOrUpdate, batchAction, batchSkipLabel, removePlugin, lockPlugin } from '../domain/actions.js';
import { openPlugin } from './plugin-sheet.js';

const SORTS_INSTALLED = [['default', '按用途分组'], ['name', '按名称'], ['recent', '最近使用']];
const SORTS_AVAILABLE = [['default', '推荐排序'], ['name', '按名称'], ['size', '按体积']];
const STATUS_INSTALLED = [['all', '全部'], ['enabled', '已启用'], ['disabled', '已停用'], ['error', '配置有误'], ['updatable', '可更新']];

const libHay = new WeakMap();
export function pluginHay(p) {
  let h = libHay.get(p);
  if (h === undefined) { h = norm([p.display_name, p.id, p.tagline, p.summary, (p.keywords || []).join(' '), ...(p.commands || []).map((c) => c.name || c), sectionLabel(sectionOf(p))].join(' ')); libHay.set(p, h); }
  return h;
}
function catalogHay(e) {
  let h = libHay.get(e);
  if (h === undefined) { h = norm([e.display_name, e.id, e.tagline, e.summary, (e.keywords || []).join(' '), (e.features || []).join(' '), sectionLabel(sectionOf(e))].join(' ')); libHay.set(e, h); }
  return h;
}
export function isPluginEnabled(p) { return (p.features || []).some((f) => f.enabled); }
export function pluginHasError(p) { return (p.features || []).some((f) => (f.config_errors || []).length); }

/* 计算当前库页视图（纯函数，供渲染与基准复用）。 */
export function computeLibraryView(S, mode) {
  const data = S.data;
  const lib = S.lib;
  const terms = queryTerms(lib.q);
  const entries = data ? updateEntries(data) : [];
  const updMap = new Map(entries.filter((x) => x.kind === 'update').map((x) => [x.entry.id, x.entry]));
  const updIds = new Set(updMap.keys());
  const recents = (S.recent && S.recent.length ? S.recent : recentPlugins()).map((r) => r.id);
  const recentRank = new Map(recents.map((id, i) => [id, i]));
  let rows = [];
  if (mode === 'installed') {
    for (const p of (data && data.plugins) || []) rows.push({ key: 'i:' + p.id, id: p.id, kind: 'installed', pkg: p, sec: sectionOf(p), upd: updIds.has(p.id), updEntry: updMap.get(p.id) || null, hay: pluginHay(p) });
  } else {
    for (const x of entries) rows.push({ key: 'c:' + x.entry.id, id: x.entry.id, kind: x.kind, pkg: x.pkg, entry: x.entry, sec: sectionOf(x.entry), upd: x.kind === 'update', hay: catalogHay(x.entry) });
  }
  const sectionCounts = {};
  for (const r of rows) sectionCounts[r.sec] = (sectionCounts[r.sec] || 0) + 1;
  // 先按用途与关键词收窄，再统计各状态数量供状态条展示（不含状态筛选本身）
  let list = rows;
  if (lib.section !== 'all') list = list.filter((r) => r.sec === lib.section);
  if (terms.length) list = list.filter((r) => matchAll(r.hay, terms));
  const statusCounts = { all: list.length };
  if (mode === 'installed') {
    let enabledN = 0, errN = 0, updN = 0;
    for (const r of list) { if (isPluginEnabled(r.pkg)) enabledN++; if (pluginHasError(r.pkg)) errN++; if (r.upd) updN++; }
    statusCounts.enabled = enabledN; statusCounts.disabled = list.length - enabledN; statusCounts.error = errN; statusCounts.updatable = updN;
  } else {
    let newN = 0, updN = 0;
    for (const r of list) { if (r.kind === 'update') updN++; else if (r.kind === 'available') newN++; }
    statusCounts.new = newN; statusCounts.updatable = updN;
  }
  if (lib.status && lib.status !== 'all') {
    if (mode === 'installed') {
      if (lib.status === 'enabled') list = list.filter((r) => isPluginEnabled(r.pkg));
      else if (lib.status === 'disabled') list = list.filter((r) => !isPluginEnabled(r.pkg));
      else if (lib.status === 'error') list = list.filter((r) => pluginHasError(r.pkg));
      else if (lib.status === 'updatable') list = list.filter((r) => r.upd);
    } else if (lib.status === 'updatable') list = list.filter((r) => r.kind === 'update');
    else if (lib.status === 'new') list = list.filter((r) => r.kind === 'available');
  }
  const sort = lib.sort || 'default';
  const secIdx = (s) => { const i = SECTION_ORDER.indexOf(s); return i < 0 ? 99 : i; };
  const nameCmp = (a, b) => String((a.pkg || a.entry || {}).display_name || a.id).localeCompare(String((b.pkg || b.entry || {}).display_name || b.id), 'zh-CN');
  const rankOf = (r) => Number((r.pkg || r.entry || {}).rank || 50);
  if (sort === 'name') list = list.slice().sort(nameCmp);
  else if (sort === 'recent') list = list.slice().sort((a, b) => (recentRank.has(a.id) ? recentRank.get(a.id) : 99) - (recentRank.has(b.id) ? recentRank.get(b.id) : 99) || nameCmp(a, b));
  else if (sort === 'size') list = list.slice().sort((a, b) => Number((b.entry || {}).size || 0) - Number((a.entry || {}).size || 0));
  else list = list.slice().sort((a, b) => secIdx(a.sec) - secIdx(b.sec) || rankOf(a) - rankOf(b) || nameCmp(a, b));
  let groups = null;
  if (sort === 'default') {
    groups = [];
    const map = new Map();
    for (const r of list) { if (!map.has(r.sec)) { map.set(r.sec, []); groups.push({ sec: r.sec, rows: map.get(r.sec) }); } map.get(r.sec).push(r); }
  }
  return { rows, list, groups, sectionCounts, statusCounts, recentRank };
}



function patchLib(p) { setS({ lib: { ...getS().lib, ...p } }); }

function BatchBar({ mode, list }) {
  const batch = useStore((s) => s.lib.batch);
  if (!batch || !batch.mode) return null;
  const selectedIds = Object.keys(batch.sel).filter((k) => batch.sel[k]);
  const n = selectedIds.length;
  const visible = list.filter((r) => batchRowOn(mode, r, batch));
  const allOn = visible.length > 0 && visible.every((r) => batch.sel[r.id]);
  const toggleAll = () => {
    const sel = { ...batch.sel };
    if (allOn) for (const r of visible) delete sel[r.id]; else for (const r of visible) sel[r.id] = true;
    setS({ lib: { ...getS().lib, batch: { ...batch, sel } } });
  };
  const run = async () => {
    if (!n || batch.busy) return;
    const data = getS().data;
    if (mode === 'installed') {
      const names = selectedIds.map((id) => (pluginById(data, id) || {}).display_name || id);
      const ok = await confirmDialog({ title: '卸载所选 ' + n + ' 个插件？', body: '插件会被移除，配置与数据保留在实例目录中。', summary: names.join('、'), confirmLabel: '卸载 ' + n + ' 个', danger: true });
      if (!ok) return;
      setS({ lib: { ...getS().lib, batch: { ...batch, busy: true } } });
      const r = await batchAction('uninstall', selectedIds);
      if (!r) { setS({ lib: { ...getS().lib, batch: { ...getS().lib.batch, busy: false } } }); return; }
      const failedIds = new Set((r.results || []).filter((x) => !x.ok).map((x) => x.id));
      const sel = {}; for (const id of selectedIds) if (failedIds.has(id)) sel[id] = true;
      toast('已卸载 ' + (r.removed != null ? r.removed : n - failedIds.size) + ' 个插件' + (failedIds.size ? '，' + failedIds.size + ' 个失败' : ''), failedIds.size ? 'err' : 'ok');
      setS({ lib: { ...getS().lib, batch: failedIds.size ? { ...batch, sel, busy: false } : null } });
    } else {
      const ok = await confirmDialog({ title: '安装 / 更新所选 ' + n + ' 项？', body: '将依次下载并安装或更新到目录中的版本；跨主版本与权限变化的插件会自动跳过。', confirmLabel: '开始安装 / 更新' });
      if (!ok) return;
      setS({ lib: { ...getS().lib, batch: { ...batch, busy: true } } });
      const r = await batchAction('install', selectedIds, false);
      if (!r) { setS({ lib: { ...getS().lib, batch: { ...getS().lib.batch, busy: false } } }); return; }
      const applied = (r.applied || []).length, skipped = r.skipped || [];
      toast('已应用 ' + applied + ' 项' + (skipped.length ? '，跳过 ' + skipped.length + ' 项（' + batchSkipLabel(skipped[0].reason) + (skipped.length > 1 ? ' 等' : '') + '）' : ''), skipped.length ? 'default' : 'ok', skipped.length ? { action: { label: '查看', fn: () => go('updates') } } : undefined);
      setS({ lib: { ...getS().lib, batch: null } });
    }
  };
  return h('div', { class: 'batch-bar', role: 'region', 'aria-label': '批量操作' },
    h('span', { class: 'batch-count num' }, '已选 ', h('b', null, n), ' 项'),
    h('button', { class: 'btn btn-ghost btn-sm', type: 'button', onClick: toggleAll }, allOn ? '取消全选' : '全选'),
    h('span', { class: 'grow' }),
    h('button', { class: 'btn btn-tonal btn-sm', type: 'button', disabled: batch.busy, onClick: () => setS({ lib: { ...getS().lib, batch: null } }) }, '取消'),
    h('button', { class: 'btn btn-primary btn-sm batch-go', type: 'button', disabled: n === 0 || batch.busy, onClick: run },
      batch.busy ? h('span', { class: 'spinner' }) : h(Icon, { name: mode === 'installed' ? 'trash' : 'download' }),
      h('span', null, (mode === 'installed' ? '卸载 ' : '安装 / 更新 ') + (n ? n + ' 项' : '')))
  );
}

export function batchRowOn(mode, r, batch) { return !!(batch && batch.mode && batch.tab === mode && !batch.busy); }

function batchToggleRow(r, stale) {
  const batch = (getS().lib && getS().lib.batch) || stale;
  if (!batch) return;
  const sel = { ...batch.sel };
  if (sel[r.id]) delete sel[r.id]; else sel[r.id] = true;
  setS({ lib: { ...getS().lib, batch: { ...batch, sel } } });
}

function RowSwitch({ pkg }) {
  const f = pkg.features && pkg.features[0];
  const [override, setOverride] = useState(null);
  const [busy, setBusy] = useState(false);
  if (!f) return null;
  const enabled = override == null ? !!f.enabled : override;
  return h('span', { class: 'row-switch', onClick: (e) => e.stopPropagation() },
    busy ? h('span', { class: 'spinner' }) : h(Switch, {
      checked: enabled, label: (enabled ? '停用 ' : '启用 ') + (pkg.display_name || pkg.id),
      onChange: async (next) => {
        setOverride(next); setBusy(true);
        try { await setFeatureEnabled(f.id, next); toast((next ? '已启用 ' : '已停用 ') + (pkg.display_name || pkg.id), 'ok'); }
        catch (e) { toast('操作失败：' + (e.message || e), 'err'); setOverride(null); }
        finally { setBusy(false); setOverride(null); }
      },
    })
  );
}

const PluginRow = memo(function PluginRow({ r, mode, batch, recentRank }) {
  const p = r.pkg;
  const sec = r.sec;
  const feats = p.features || [];
  const enabled = isPluginEnabled(p), running = feats.some((f) => f.running), err = pluginHasError(p);
  const batchOn = batchRowOn(mode, r, batch);
  const on = batchOn && batch.sel[p.id];
  const single = feats.length === 1;
  const ratio = (recentRank && recentRank.has(p.id)) ? recentRank.get(p.id) : -1;
  return h('div', {
    class: 'list-row plugin-row' + (on ? ' picked' : '') + (batchOn ? ' in-batch' : ''), role: batchOn ? 'checkbox' : 'button', 'aria-checked': batchOn ? (on ? 'true' : 'false') : undefined, tabindex: '0',
    onClick: () => { if (batchOn) batchToggleRow(r, batch); else openPlugin(p.id); },
    onKeyDown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); if (batchOn) batchToggleRow(r, batch); else openPlugin(p.id); } },
  },
    batchOn ? h('span', { class: 'pick-check row-check', 'aria-hidden': 'true' }, h(Icon, { name: 'check' })) : null,
    h('span', { class: 'tile tone-' + sec }, h(Icon, { name: sectionIcon(sec) })),
    h('span', { class: 'row-main' },
      h('span', { class: 'row-title' },
        h('span', null, p.display_name || p.id),
        h('span', { class: 'ver mono' }, 'v' + (p.version || '?'))
      ),
      h('span', { class: 'row-sub' }, p.tagline || p.summary || sectionLabel(sec))
    ),
    h('span', { class: 'row-trail' },
      err ? h(Chip, { tone: 'err', cls: 'row-chip' }, '配置有误') : null,
      r.upd ? h(Chip, { tone: 'accent', icon: 'update', cls: 'row-chip' }, '可更新') : null,
      p.pinned ? h(Icon, { name: 'lock', cls: 'row-lock' }) : null,
      !batchOn && single ? h(RowSwitch, { pkg: p }) : (!batchOn ? h(Chip, { tone: enabled ? (running ? 'ok' : 'accent') : '', dot: true, cls: 'row-chip' }, enabled ? (running ? '运行中' : '已启用') : '已停用') : null),
      !batchOn ? h(Icon, { name: 'chevron-right', cls: 'row-chev' }) : null
    )
  );
}, (a, b) => a.r.pkg === b.r.pkg && a.r.upd === b.r.upd && a.mode === b.mode && a.recentRank === b.recentRank && !!(a.batch && a.batch.mode) === !!(b.batch && b.batch.mode) && !!(a.batch && a.batch.sel && a.batch.sel[a.r.id]) === !!(b.batch && b.batch.sel && b.batch.sel[b.r.id]) && !!(a.batch && a.batch.busy) === !!(b.batch && b.batch.busy));

const CatalogRow = memo(function CatalogRow({ r, batch }) {
  const e = r.entry, pkg = r.pkg;
  const sec = r.sec;
  const batchOn = batchRowOn('available', r, batch);
  const on = batchOn && batch.sel[e.id];
  const [busy, setBusy] = useState(false);
  return h('div', {
    class: 'list-row plugin-row' + (on ? ' picked' : '') + (batchOn ? ' in-batch' : ''), role: batchOn ? 'checkbox' : 'button', 'aria-checked': batchOn ? (on ? 'true' : 'false') : undefined, tabindex: '0',
    onClick: () => { if (batchOn) batchToggleRow(r, batch); else openSheet({ type: 'catalog', id: e.id }); },
    onKeyDown: (ev) => { if (ev.key === 'Enter' || ev.key === ' ') { ev.preventDefault(); if (batchOn) batchToggleRow(r, batch); else openSheet({ type: 'catalog', id: e.id }); } },
  },
    batchOn ? h('span', { class: 'pick-check row-check', 'aria-hidden': 'true' }, h(Icon, { name: 'check' })) : null,
    h('span', { class: 'tile tone-' + sec }, h(Icon, { name: sectionIcon(sec) })),
    h('span', { class: 'row-main' },
      h('span', { class: 'row-title' }, h('span', null, e.display_name || e.id), h('span', { class: 'ver mono' }, 'v' + (e.version || '?')),
        pkg ? null : h(Chip, { cls: 'row-chip chip-xs' }, '未安装'), pkg ? h(Chip, { tone: 'accent', cls: 'row-chip chip-xs' }, '可更新') : null),
      h('span', { class: 'row-sub' }, e.tagline || e.summary || sectionLabel(sec))
    ),
    h('span', { class: 'row-trail' },
      h('span', { class: 'row-size num' }, fmtSize(e.size)),
      !batchOn ? h('span', { onClick: (ev) => ev.stopPropagation() },
        h(Btn, { variant: pkg ? 'tonal' : 'primary', size: 'sm', icon: pkg ? 'update' : 'download', busy, onClick: async () => { setBusy(true); await installOrUpdate(e, pkg); setBusy(false); } }, pkg ? '更新' : '安装')
      ) : null
    )
  );
}, (a, b) => a.r.entry === b.r.entry && a.r.pkg === b.r.pkg && a.r.kind === b.r.kind && !!(a.batch && a.batch.mode) === !!(b.batch && b.batch.mode) && !!(a.batch && a.batch.sel && a.batch.sel[a.r.id]) === !!(b.batch && b.batch.sel && b.batch.sel[b.r.id]) && !!(a.batch && a.batch.busy) === !!(b.batch && b.batch.busy));

function SectionChips({ mode, sectionCounts, total }) {
  const lib = useStore((s) => s.lib);
  const wide = useMedia('(min-width: 760px)');
  const items = [['all', '全部', total], ...SECTION_ORDER.filter((s) => sectionCounts[s]).map((s) => [s, sectionLabel(s), sectionCounts[s]])];
  return h('div', { class: 'section-chips', role: 'tablist', 'aria-label': '按用途筛选' },
    items.map(([k, label, n]) => h('button', {
      key: k, type: 'button', role: 'tab', 'aria-selected': lib.section === k ? 'true' : 'false', 'aria-label': sectionLabel(k) + '，' + n + ' 项',
      class: 'chip-btn section-chip' + (lib.section === k ? ' on' : ''), onClick: () => patchLib({ section: k }),
    },
      k !== 'all' ? h(Icon, { name: sectionIcon(k), cls: 'sec-ico' }) : null,
      h('span', { class: 'sec-name' }, wide ? label : sectionShort(k)),
      h('span', { class: 'n' }, String(n))))
  );
}

/* 状态统计条：数字 + 名称，点击即筛选；同屏读数，不隐藏任何选项、不横向滚动。 */
function StatusStrip({ mode, counts }) {
  const lib = useStore((s) => s.lib);
  const items = mode === 'installed'
    ? [['all', '全部'], ['enabled', '已启用'], ['disabled', '已停用'], ['error', '配置有误'], ['updatable', '可更新']]
    : [['all', '全部'], ['new', '可安装'], ['updatable', '可更新']];
  return h('div', { class: 'status-strip card' + (items.length === 3 ? ' is-3' : ''), role: 'tablist', 'aria-label': '按状态筛选' },
    items.map(([k, label]) => h('button', {
      key: k, type: 'button', role: 'tab', 'aria-selected': lib.status === k ? 'true' : 'false',
      class: 'status-cell' + (lib.status === k ? ' on' : '') + (k !== 'all' && !(counts || {})[k] ? ' is-zero' : ''),
      onClick: () => patchLib({ status: k }),
    }, h('b', { class: 'num' }, String(((counts || {})[k]) || 0)), h('span', null, label)))
  );
}

export function LibraryPage({ mode = 'installed' }) {
  const data = useStore((s) => s.data);
  const lib = useStore((s) => s.lib);
  const recent = useStore((s) => s.recent);
  const S = { data, lib, recent };
  const view = useMemo(() => computeLibraryView(S, mode), [data, lib, recent, mode]);
  const entries = useMemo(() => (data ? updateEntries(data) : []), [data]);
  const availCount = entries.filter((x) => x.kind === 'available').length;
  const updCount = entries.filter((x) => x.kind === 'update').length;
  const total = (data && data.plugins && data.plugins.length) || 0;
  const enabledCount = ((data && data.plugins) || []).filter(isPluginEnabled).length;

  // 切换 tab 时重置状态与批量
  const switchTab = (t) => {
    patchLib({ status: 'all', sort: 'default', batch: null });
    go(t === 'available' ? 'available' : 'installed');
  };
  useEffect(() => { if (lib.batch && lib.batch.tab !== mode) setS({ lib: { ...getS().lib, batch: null } }); }, [mode]);
  const batch = lib.batch && lib.batch.tab === mode ? lib.batch : null;

  const recents = mode === 'installed' ? recentTags(data, recent) : [];
  const hasFilters = lib.section !== 'all' || lib.status !== 'all' || !!lib.q;
  const clearFilters = () => patchLib({ q: '', section: 'all', status: 'all' });
  const sortOpts = mode === 'installed' ? SORTS_INSTALLED : SORTS_AVAILABLE;

  const rowsHtml = view.list.length === 0
    ? h('div', { class: 'card' }, h(Empty, { icon: 'search', title: hasFilters ? '没有找到匹配的功能' : (mode === 'installed' ? '还没有安装任何功能' : '目录里暂时没有可安装的插件'), desc: hasFilters ? '试试换个关键词，或清除筛选条件。' : (mode === 'installed' ? '去「发现新功能」安装第一个插件。' : '在设置里配置更新源后点击「检查更新」。'), children: hasFilters ? h(Btn, { variant: 'tonal', size: 'sm', onClick: clearFilters }, '清除筛选') : (mode === 'installed' ? h(Btn, { variant: 'primary', size: 'sm', onClick: () => switchTab('available') }, '发现新功能') : null) }))
    : view.groups
      ? view.groups.map((g) => h('section', { key: g.sec, class: 'lib-group' },
          h('div', { class: 'group-head' },
            h('span', { class: 'tile tile-sm tone-' + g.sec }, h(Icon, { name: sectionIcon(g.sec) })),
            h('h2', { class: 'group-title' }, sectionLabel(g.sec)),
            h('span', { class: 'sec-count' }, g.rows.length)
          ),
          h('div', { class: 'card list' }, g.rows.map((r) => mode === 'installed' ? h(PluginRow, { key: r.key, r, mode, batch, recentRank: view.recentRank }) : h(CatalogRow, { key: r.key, r, batch })))
        ))
      : h('div', { class: 'card list' }, view.list.map((r) => mode === 'installed' ? h(PluginRow, { key: r.key, r, mode, batch, recentRank: view.recentRank }) : h(CatalogRow, { key: r.key, r, batch })));

  return h('div', { class: 'library' },
    h(PageHead, {
      title: mode === 'available' ? '发现新功能' : '我的功能',
      sub: data ? (mode === 'available'
        ? ((availCount + updCount > 0) ? ('可安装 ' + availCount + ' 项' + (updCount ? ' · 可更新 ' + updCount + ' 项' : '')) : '目录里暂时没有可安装或可更新的功能')
        : (total + ' 个功能 · ' + enabledCount + ' 个已启用' + (updCount ? ' · ' + updCount + ' 个可更新' : ''))) : '正在读取…',
      actions: mode === 'installed'
        ? h(Btn, { variant: batch ? 'primary' : 'outline', size: 'sm', icon: batch ? 'close' : 'list', disabled: total === 0, onClick: () => setS({ lib: { ...getS().lib, batch: batch ? null : { mode: true, tab: 'installed', sel: {}, busy: false } } }) }, batch ? '退出批量' : '批量管理')
        : h(Btn, { variant: batch ? 'primary' : 'outline', size: 'sm', icon: batch ? 'close' : 'list', disabled: view.rows.length === 0, onClick: () => setS({ lib: { ...getS().lib, batch: batch ? null : { mode: true, tab: 'available', sel: {}, busy: false } } }) }, batch ? '退出批量' : '批量管理'),
    }),
    h('div', { class: 'lib-controls' },
      h(SearchBox, { value: lib.q, onChange: (v) => patchLib({ q: v }), placeholder: mode === 'installed' ? '搜索已安装的功能' : '搜索可安装的新功能', ariaLabel: '搜索功能' }),
      h(Segmented, { block: true, label: '功能库视图', value: mode === 'available' ? 'available' : 'installed', onChange: switchTab, items: [
        { k: 'installed', label: '已安装', icon: 'grid', n: total },
        { k: 'available', label: '发现新功能', icon: 'compass', n: availCount + updCount },
      ] }),
      recents.length && mode === 'installed' && !lib.batch ? h('div', { class: 'recent-strip', 'aria-label': '最近使用' },
        recents.map((p) => h('button', { key: p.id, type: 'button', class: 'recent-chip', onClick: () => openPlugin(p.id) },
          h('span', { class: 'tile tile-sm tone-' + sectionOf(p) }, h(Icon, { name: sectionIcon(sectionOf(p)) })), h('span', { class: 'ellipsis' }, p.display_name || p.id)))
      ) : null,
      view.rows.length ? h(SectionChips, { mode, sectionCounts: view.sectionCounts, total: view.rows.length }) : null,
      view.rows.length ? h(StatusStrip, { mode, counts: view.statusCounts }) : null
    ),
    (view.rows.length || hasFilters) ? h('div', { class: 'lib-count' },
      h('span', { class: 'lib-count-num' }, '显示 ', h('b', { class: 'num' }, String(view.list.length)), ' 项'),
      hasFilters ? h('button', { class: 'sec-link', type: 'button', onClick: clearFilters }, '清除筛选') : null,
      batch ? h('span', { class: 'batch-hint' }, '· 点选条目以批量处理') : null,
      h('label', { class: 'sort-wrap' },
        h('span', { class: 'visually-hidden' }, '排序方式'),
        h('select', { class: 'select input-sm sort-select', value: lib.sort || 'default', onChange: (e) => patchLib({ sort: e.target.value }), 'aria-label': '排序方式' },
          sortOpts.map(([k, label]) => h('option', { key: k, value: k }, label)))
      )
    ) : null,
    !data && h(Loading, { text: '正在读取功能列表…' }),
    data ? h('div', { class: 'lib-list' }, rowsHtml) : null,
    h(BatchBar, { mode, list: view.list })
  );
}

function recentTags(data, recent) {
  if (!data) return [];
  const byId = new Map((data.plugins || []).map((p) => [p.id, p]));
  const out = [];
  for (const r of recent || []) { const p = byId.get(r.id); if (p) out.push(p); if (out.length >= 6) break; }
  return out;
}

export const InstalledPage = () => h(LibraryPage, { mode: 'installed' });
export const AvailablePage = () => h(LibraryPage, { mode: 'available' });

/* ---------- 目录条目详情弹层 ---------- */
export function CatalogSheet({ sheet }) {
  const data = useStore((s) => s.data);
  useEffect(() => {
    const onKey = (e) => { if (e.key === 'Escape') closeSheet(); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);
  const entry = catalogById(data, sheet.id);
  const pkg = pluginById(data, sheet.id);
  const [busy, setBusy] = useState(false);
  const [permsOpen, setPermsOpen] = useState(false);
  if (!entry && !pkg) return h('div', null, h('div', { class: 'scrim', onClick: () => closeSheet() }), h('section', { class: 'sheet auto', role: 'dialog', 'aria-modal': 'true' }, h('header', { class: 'sheet-head' }, h('div', { class: 'sheet-head-main' }, h('h2', { class: 'sheet-title', id: 'sheet-title' }, sheet.id)), h('button', { class: 'icon-btn', type: 'button', 'aria-label': '关闭', onClick: () => closeSheet() }, h(Icon, { name: 'close' }))), h('div', { class: 'sheet-body' }, h(Empty, { icon: 'warn', title: '目录里没有这个插件', desc: '可能已下架，或先到「更新与版本」检查更新。' }))));
  const e = entry || pkg;
  const sec = sectionOf(e);
  const updatable = !!(entry && pkg && updateEntries(data).some((x) => x.kind === 'update' && x.entry.id === pkg.id));
  const installed = !!pkg;
  const statusTone = installed ? (updatable ? 'accent' : 'ok') : 'info';
  const statusText = installed ? (updatable ? '可更新 ' + pkg.version + ' → ' + e.version : '已安装，当前版本 v' + pkg.version) : '尚未安装，可以从更新源安装 v' + e.version;
  const doInstall = async () => { if (!entry) { toast('目录里没有该插件', 'err'); return; } setBusy(true); await installOrUpdate(entry, pkg); setBusy(false); };
  const perms = e.permissions || [];
  const target = e.target || e.filename || '';
  return h('div', null,
    h('div', { class: 'scrim', onClick: () => closeSheet() }),
    h('section', { class: 'sheet auto', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' },
      h('div', { class: 'sheet-grip' }),
      h('header', { class: 'sheet-head' },
        h('div', { class: 'sheet-head-main' }, h('h2', { class: 'sheet-title', id: 'sheet-title' }, e.display_name || e.id), h('p', { class: 'sheet-sub' }, e.tagline || sectionLabel(sec) + ' · ' + (e.id || ''))),
        h('div', { class: 'sheet-head-actions' }, h('button', { class: 'icon-btn', type: 'button', 'aria-label': '关闭', onClick: () => closeSheet() }, h(Icon, { name: 'close' })))
      ),
      h('div', { class: 'sheet-body stack' },
        h('div', { class: 'catalog-hero' },
          h('span', { class: 'tile tile-lg tone-' + sec }, h(Icon, { name: sectionIcon(sec) })),
          h('div', { class: 'stack-xs grow' },
            h('div', { class: 'meta-row' },
              h(Chip, { tone: statusTone, dot: true }, statusText),
              h(Chip, { cls: 'mono' }, 'v' + (e.version || '?')),
              h(Chip, null, sectionLabel(sec)),
              e.size ? h(Chip, null, fmtSize(e.size)) : null
            ),
            h('p', { class: 'catalog-desc' }, e.summary || e.tagline || '暂无说明')
          )
        ),
        h('div', { class: 'row wrap catalog-actions' },
          !installed ? h(Btn, { variant: 'primary', icon: 'download', busy, onClick: doInstall }, '安装这个插件') : null,
          updatable ? h(Btn, { variant: 'primary', icon: 'update', busy, onClick: doInstall }, '更新到 v' + e.version) : null,
          installed ? h(Btn, { variant: 'tonal', icon: 'sliders', onClick: () => openPlugin(pkg.id) }, '打开详情与配置') : null,
          installed ? h(Btn, { variant: 'outline', icon: pkg.pinned ? 'unlock' : 'lock', onClick: async () => { try { await lockPlugin(pkg.id, !pkg.pinned); toast(pkg.pinned ? '已解除锁定' : '已锁定版本，不再自动更新', 'ok'); } catch (err) { toast(err.message || '操作失败', 'err'); } } }, pkg.pinned ? '解除锁版' : '锁定版本') : null,
          installed ? h(Btn, { variant: 'danger-soft', icon: 'trash', onClick: async () => { const ok = await removePlugin(pkg.id, pkg.display_name); if (ok) closeSheet(); } }, '卸载') : null
        ),
        h('div', { class: 'card card-pad stack-sm' },
          h('div', { class: 'card-title' }, '能力清单', h('span', { class: 'sec-count' }, perms.length ? ' ' + perms.length + ' 项' : ' 无')),
          perms.length ? h('div', { class: 'perm-list' }, (permsOpen ? perms : perms.slice(0, 6)).map((p) => h('div', { key: p, class: 'perm-item' }, h(Icon, { name: 'check', cls: 'ico-sm' }), h('span', null, permLabel(p)), h('code', { class: 'perm-code' }, p)))) : h('div', { class: 'field-hint' }, '这个插件不需要额外的系统能力。'),
          perms.length > 6 ? h('button', { class: 'sec-link', type: 'button', onClick: () => setPermsOpen(!permsOpen) }, permsOpen ? '收起' : '展开全部 ' + perms.length + ' 项能力') : null
        ),
        h('div', { class: 'card card-pad' },
          h('div', { class: 'card-title', style: { marginBottom: '6px' } }, '安装信息'),
          h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '插件 ID'), h('span', { class: 'kv-v mono' }, e.id)),
          h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '版本'), h('span', { class: 'kv-v mono' }, 'v' + (e.version || '?') + (e.channel ? ' · ' + e.channel : ''))),
          e.size ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '安装包'), h('span', { class: 'kv-v' }, fmtSize(e.size))) : null,
          target ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '目标文件'), h('span', { class: 'kv-v mono' }, target)) : null,
          (e.features || []).length ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '功能区'), h('span', { class: 'kv-v mono' }, (e.features || []).join('、'))) : null,
          (e.requires || []).length ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '依赖插件'), h('span', { class: 'kv-v' }, e.requires.join('、'))) : null,
          e.min_host ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '最低宿主'), h('span', { class: 'kv-v mono' }, e.min_host)) : null,
          e.sha256 ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, 'SHA-256'), h('span', { class: 'kv-v mono small-break' }, e.sha256)) : null
        )
      )
    )
  );
}

/* ---------- 全部插件配置索引 ---------- */
export function ConfigPage() {
  const data = useStore((s) => s.data);
  const [q, setQ] = useState('');
  const terms = queryTerms(q);
  const items = useMemo(() => {
    const list = [];
    for (const p of (data && data.plugins) || []) {
      const schema = p.config_schema || {};
      const fields = Object.keys(schema).length;
      const managePanel = (p.panels || []).find((x) => x.manages_config);
      const has = fields > 0 || managePanel || (p.features || []).length > 0;
      if (!has) continue;
      const errs = (p.features || []).reduce((a, f) => a + (f.config_errors || []).length, 0);
      const hay = norm([p.display_name, p.id, p.tagline, p.summary, sectionLabel(sectionOf(p))].join(' '));
      if (terms.length && !matchAll(hay, terms)) continue;
      list.push({ p, fields, managePanel, errs, sec: sectionOf(p) });
    }
    return list.sort((a, b) => SECTION_ORDER.indexOf(a.sec) - SECTION_ORDER.indexOf(b.sec) || String(a.p.display_name).localeCompare(String(b.p.display_name), 'zh-CN'));
  }, [data, q]);
  return h('div', { class: 'config-index' },
    h(PageHead, { title: '全部插件配置', sub: terms.length ? '找到 ' + items.length + ' 个插件' : '按插件打开配置工作台，或直达专用面板', actions: [h(Btn, { key: 'b', variant: 'outline', size: 'sm', icon: 'archive', onClick: () => go('backups') }, '配置备份')] }),
    h('div', { class: 'lib-controls' },
      h(SearchBox, { value: q, onChange: setQ, placeholder: '搜索插件名称或用途', ariaLabel: '搜索插件配置' })
    ),
    h('div', { class: 'config-grid' },
      items.map(({ p, fields, managePanel, errs, sec }) => h('button', { key: p.id, type: 'button', class: 'card card-pressable config-card', onClick: () => openPlugin(p.id, { focus: 'config' }) },
        h('span', { class: 'tile tone-' + sec }, h(Icon, { name: sectionIcon(sec) })),
        h('span', { class: 'row-main' },
          h('span', { class: 'row-title' }, h('span', null, p.display_name || p.id), errs ? h(Chip, { tone: 'err', cls: 'chip-xs' }, errs + ' 项待修正') : null, p.pinned ? h(Icon, { name: 'lock', cls: 'ico-sm' }) : null),
          h('span', { class: 'row-sub' }, managePanel ? '在「' + (managePanel.label || managePanel.title || managePanel.id) + '」面板内配置' : (fields ? fields + ' 项配置' : '基础开关与面板'))
        ),
        h(Icon, { name: 'chevron-right', cls: 'row-chev' })
      ))
    ),
    data && !items.length ? h('div', { class: 'card' }, h(Empty, { icon: 'sliders', title: terms.length ? '没有匹配的插件' : '还没有可配置的插件', desc: terms.length ? '换个关键词试试。' : '安装插件后，它们的配置会出现在这里。' })) : null
  );
}
