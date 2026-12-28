/* 命令面板（⌘K / Ctrl+K / /）：页面、设置分区、插件、指令与快捷操作，一次输入直达。 */
import { h, useState, useRef, useEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog } from '../core/store.js';
import { go, openSheet } from '../core/router.js';
import { refreshState, pluginById, sectionOf, sectionIcon } from '../core/data.js';
import { api } from '../core/api.js';
import { norm, queryTerms, matchAll, copyText, timeGreeting } from '../core/util.js';
import { appearance } from '../core/appearance.js';
import { Icon } from './icons.js';
import { trapFocus } from './overlays.js';

const KIND_LABEL = { page: '页面', settings: '设置', plugin: '功能', command: '指令', action: '快捷操作' };
const KIND_ORDER = ['page', 'settings', 'plugin', 'command', 'action'];

let itemCache = { data: null, help: null, items: null };

function buildItems(data, help) {
  if (itemCache.data === data && itemCache.help === help && itemCache.items) return itemCache.items;
  const items = [];
  const add = (it) => { it.hay = norm([it.title, it.sub, it.kw || ''].join(' ')); it.titleN = norm(it.title); it.subN = norm(it.sub || ''); items.push(it); };
  const pages = [
    ['home', '首页', '运行概览、账号与实时动态', 'home', 'overview'],
    ['installed', '功能', '已安装插件、配置与面板', 'grid', 'plugins installed'],
    ['available', '发现新功能', '从更新源安装更多插件', 'compass', 'discover catalog'],
    ['memory', '记忆', '搜索聊天记录全文', 'history', 'memory search'],
    ['jobs', '任务', '后台任务队列与重试', 'clock', 'jobs tasks'],
    ['recovery', '运行状态', '回执核对、失败处理、定时任务与诊断', 'pulse', 'recovery receipts doctor'],
    ['updates', '更新与版本', '检查更新、升级控制台与核心', 'update', 'update version upgrade'],
    ['config', '全部插件配置', '按插件逐个打开配置工作台', 'sliders', 'config settings'],
    ['appearance', '外观与主题', '纸面、强调色、字号与阅读习惯', 'palette', 'theme appearance dark light'],
    ['logs', '实时日志', '系统日志、消息与群事件', 'terminal', 'logs events'],
    ['audit', '审计记录', '每一次配置与操作留痕', 'archive', 'audit history'],
    ['backups', '配置备份', '查看差异并一键恢复', 'archive', 'backup restore'],
    ['oai', 'AI 供应商与房间', '模型供应商、群聊 AI 房间', 'sparkle', 'oai ai provider room'],
    ['ambient', '群聊搭话', '人格、规则与表情库', 'chat', 'ambient talk sticker'],
  ];
  for (const [tab, title, sub, icon, kw] of pages) add({ key: 'page:' + tab, kind: 'page', title, sub, icon, kw, run: () => go(tab) });
  for (const [part, title, sub] of [['general', '设置 · 日常', '指令前缀、外观入口、自动更新'], ['connections', '设置 · 账号', 'QQ / 微信连接与令牌'], ['scopes', '设置 · 范围', '黑白名单与按功能生效范围'], ['system', '设置 · 维护', '路径、诊断、服务启停']]) {
    add({ key: 'set:' + part, kind: 'settings', title, sub, icon: 'gear', kw: 'settings ' + part, run: () => go('settings', { settingsTab: part }) });
  }
  for (const p of (data && data.plugins) || []) {
    const sec = sectionOf(p);
    add({ key: 'plugins:' + p.id, kind: 'plugin', title: p.display_name || p.id, sub: (p.tagline || p.summary || '') + ' · ' + p.id, icon: sectionIcon(sec), kw: p.id + ' ' + (p.keywords || []).join(' '), run: () => openPlugin(p.id) });
  }
  const prefixes = (help && help.prefixes) || (data && data.host && data.host.prefixes) || ['!'];
  const primary = prefixes[0] || '!';
  for (const f of (help && help.features) || []) {
    for (const c of f.commands || []) {
      const name = c.name || c.command || '';
      if (!name) continue;
      const noPrefix = c.no_prefix || c.raw_prefix;
      const text = noPrefix ? name : (primary + name);
      const args = c.args ? ' ' + c.args : '';
      add({
        key: 'cmd:' + f.id + ':' + name, kind: 'command', title: text + args, sub: (c.note || c.detail || '') + ' · ' + (f.display_name || f.id),
        icon: 'terminal', kw: [name, f.id, f.display_name, ...(c.aliases || []), ...(f.keywords || [])].join(' '),
        run: async () => { const ok = await copyText(text + args); toast(ok ? '已复制指令 ' + text + args : '复制失败', ok ? 'ok' : 'err'); },
      });
    }
  }
  const actions = [
    { key: 'act:theme', title: '切换深浅色', sub: '在浅色与深色外观之间切换', icon: 'contrast', kw: 'theme dark light', run: () => appearance.toggleMode(null) },
    { key: 'act:refresh', title: '刷新状态', sub: '立即重新读取宿主状态', icon: 'refresh', kw: 'refresh reload', run: async () => { await refreshState(true); toast('状态已刷新', 'ok'); } },
    { key: 'act:install', title: '安装本地插件包', sub: '选择 .apkg 文件安装或升级', icon: 'upload', kw: 'install apkg local', run: () => { const el = document.getElementById('file-install'); if (el) el.click(); } },
    { key: 'act:backup', title: '新建配置备份', sub: '立即备份当前配置', icon: 'save', kw: 'backup config save', run: async () => { try { await api('/api/config/backups', { method: 'POST', body: { reason: 'manual' } }); toast('已创建配置备份', 'ok'); refreshState(); } catch (e) { toast(e.message || '备份失败', 'err'); } } },
  ];
  for (const a of actions) add({ key: a.key, kind: 'action', title: a.title, sub: a.sub, icon: a.icon, kw: a.kw, run: a.run });
  itemCache = { data, help, items };
  return items;
}

function scoreItem(it, terms, rawQ) {
  const q = norm(rawQ);
  const score = [0];
  for (const term of terms) {
    let s = 0;
    if (it.titleN === term) s += 80;
    else if (it.titleN.startsWith(term)) s += 44;
    else if (it.titleN.includes(term)) s += 24;
    if (it.subN.includes(term)) s += 10;
    if (s === 0 && term.length > 1 && it.hay.includes(term)) s += 6;
    score[0] += s;
  }
  if (it.titleN === q) score[0] += 60;
  else if (it.titleN.startsWith(q)) score[0] += 30;
  score[0] += { page: 8, settings: 6, plugin: 5, command: 3, action: 3 }[it.kind] || 0;
  return score[0];
}

export function PaletteHost() {
  const open = useStore((s) => s.palette);
  return open ? h(Palette) : null;
}

function Palette() {
  const data = useStore((s) => s.data);
  const help = useStore((s) => s.help.data);
  const recent = useStore((s) => s.recent);
  const [q, setQ] = useState('');
  const [active, setActive] = useState(0);
  const inputRef = useRef(null);
  const boxRef = useRef(null);
  const listRef = useRef(null);
  const items = useMemo(() => buildItems(data, help), [data, help]);

  const results = useMemo(() => {
    const terms = queryTerms(q);
    if (!terms.length) {
      const def = [];
      for (const r of recent.slice(0, 3)) { const p = pluginById(data, r.id); if (p) { const it = items.find((x) => x.key === 'plugins:' + p.id); if (it) def.push(it); } }
      for (const it of items) { if (def.length >= 9) break; if (it.kind === 'page' && !def.includes(it)) def.push(it); }
      return def;
    }
    const hits = [];
    for (const it of items) { if (!matchAll(it.hay, terms)) continue; hits.push([scoreItem(it, terms, q), it]); }
    hits.sort((a, b) => b[0] - a[0]);
    const out = [];
    for (const [sc, it] of hits) { out.push(it); if (out.length >= 40) break; }
    // 查询为空时按分组展示
    return out;
  }, [q, items, data, recent]);

  const grouped = useMemo(() => {
    const groups = [];
    const byKind = new Map();
    for (const it of results) { if (!byKind.has(it.kind)) { byKind.set(it.kind, []); } byKind.get(it.kind).push(it); }
    for (const k of KIND_ORDER) if (byKind.has(k)) groups.push({ kind: k, items: byKind.get(k) });
    return groups;
  }, [results]);
  const flat = useMemo(() => { const a = []; for (const g of grouped) for (const it of g.items) a.push(it); return a; }, [grouped]);

  useEffect(() => {
    setActive(0);
  }, [q]);
  useEffect(() => {
    const t = setTimeout(() => { if (inputRef.current) try { inputRef.current.focus(); } catch (e) {} }, 30);
    // 懒加载指令数据；同时刷新状态
    const s = getS();
    if (!s.help.data && !s.help.loading) {
      setS({ help: { ...s.help, loading: true } });
      api('/api/help').then((d) => setS({ help: { ...getS().help, data: d, loading: false, error: '' } })).catch((e) => setS({ help: { ...getS().help, loading: false, error: e.message || '读取失败' } }));
    }
    refreshState();
    document.getElementById('app')?.setAttribute('inert', '');
    return () => { document.getElementById('app')?.removeAttribute('inert'); clearTimeout(t); };
  }, []);
  useEffect(() => {
    const el = listRef.current && listRef.current.querySelector('[data-idx="' + active + '"]');
    if (el && el.scrollIntoView) el.scrollIntoView({ block: 'nearest' });
  }, [active]);

  const close = () => setS({ palette: false });
  const run = (it) => {
    if (!it) return;
    close();
    setTimeout(() => { try { it.run(); } catch (e) { toast(String(e && e.message || e), 'err'); } }, 20);
  };
  const onKey = (e) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); setActive((a) => Math.min(flat.length - 1, a + 1)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setActive((a) => Math.max(0, a - 1)); }
    else if (e.key === 'Home') { e.preventDefault(); setActive(0); }
    else if (e.key === 'End') { e.preventDefault(); setActive(flat.length - 1); }
    else if (e.key === 'Enter') { e.preventDefault(); run(flat[active]); }
    else if (e.key === 'Escape') { e.preventDefault(); close(); }
    else if (e.key === 'Tab') { e.preventDefault(); setActive((a) => (a + (e.shiftKey ? -1 : 1) + flat.length) % Math.max(1, flat.length)); }
  };
  let idx = -1;
  const activeId = flat[active] ? 'pal-' + active : undefined;
  return h('div', { class: 'palette-wrap' },
    h('div', { class: 'palette-scrim', onClick: close }),
    h('section', { class: 'palette', role: 'dialog', 'aria-modal': 'true', 'aria-label': '命令面板', ref: boxRef, onKeyDown: (e) => { if (e.key === 'Tab') trapFocus(boxRef.current, e); } },
      h('div', { class: 'palette-search' },
        h(Icon, { name: 'search' }),
        h('input', {
          class: 'palette-input', ref: inputRef, type: 'text', role: 'combobox', 'aria-expanded': 'true', 'aria-controls': 'palette-list',
          'aria-activedescendant': activeId || '', 'aria-autocomplete': 'list', autocomplete: 'off', spellcheck: 'false', enterkeyhint: 'go',
          placeholder: '搜索页面、功能、设置或指令…', value: q, onInput: (e) => setQ(e.target.value), onKeyDown: onKey,
        }),
        h('kbd', { class: 'kbd', 'aria-hidden': 'true' }, 'ESC'),
        h('button', { class: 'icon-btn', type: 'button', 'aria-label': '关闭命令面板', onClick: close }, h(Icon, { name: 'close' }))
      ),
      h('div', { class: 'palette-list', id: 'palette-list', role: 'listbox', 'aria-label': '搜索结果', ref: listRef },
        flat.length === 0 ? h('div', { class: 'empty' }, h('div', { class: 'empty-desc' }, '没有找到匹配「' + q + '」的页面、功能或指令')) : null,
        grouped.map((g) => h('div', { key: g.kind, class: 'palette-group-wrap' },
          h('div', { class: 'palette-group' }, KIND_LABEL[g.kind] || g.kind),
          g.items.map((it) => {
            idx++;
            const i = idx;
            return h('button', {
              key: it.key, id: 'pal-' + i, 'data-idx': i, class: 'palette-item' + (i === active ? ' on' : ''), type: 'button', role: 'option', 'aria-selected': i === active ? 'true' : 'false',
              onMouseMove: () => { if (i !== active) setActive(i); }, onClick: () => run(it),
            },
              h('span', { class: 'p-ico' }, h(Icon, { name: it.icon || 'spark' })),
              h('span', { class: 'p-main' }, h('span', { class: 'p-title' }, it.title), h('span', { class: 'p-sub' }, it.sub || '')),
              h('span', { class: 'p-kind' }, KIND_LABEL[it.kind] || '')
            );
          })
        ))
      ),
      h('div', { class: 'palette-foot', 'aria-hidden': 'true' },
        h('span', null, h('kbd', { class: 'kbd' }, '↑'), h('kbd', { class: 'kbd' }, '↓'), ' 选择'),
        h('span', null, h('kbd', { class: 'kbd' }, '↵'), ' 打开'),
        h('span', null, h('kbd', { class: 'kbd' }, 'Tab'), ' 下一个'),
        h('span', { class: 'palette-foot-brand' }, '知微 · 快速命令')
      )
    )
  );
}
