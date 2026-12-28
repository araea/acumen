/* 帮助与指令：全站指令速查，多词 NFKC 搜索、分类与插件分组、键盘导航与一键复制。 */
import { h, useState, useRef, useEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS } from '../core/store.js';
import { closeSheet } from '../core/router.js';
import { api } from '../core/api.js';
import { sectionOf, sectionLabel, sectionIcon, SECTION_ORDER } from '../core/data.js';
import { norm, queryTerms, highlightParts, copyText } from '../core/util.js';
import { toast } from '../core/store.js';
import { Icon } from '../ui/icons.js';
import { Btn, IconBtn, SearchBox, Segmented, Switch, Switch as Sw, Empty, Spinner, Chip } from '../ui/primitives.js';
import { CmdItem, CmdList, cmdFull, extractPoints, scopeLabel } from '../ui/cmd.js';

export function ensureHelp(force) {
  const S = getS();
  const all = !!(S.help && S.help.all);
  if (!force && S.help && S.help.data && S.help.data._all === all) return Promise.resolve(S.help.data);
  if (S.help && S.help.loading && !force) return Promise.resolve(null);
  setS({ help: { ...(S.help || {}), loading: true, error: '' } });
  return api('/api/help' + (all ? '?all=1' : '')).then((d) => {
    d._all = all;
    setS({ help: { ...getS().help, data: d, loading: false, error: '' } });
    return d;
  }).catch((e) => { setS({ help: { ...getS().help, loading: false, error: e.message || '读取帮助失败' } }); return null; });
}

/* 预计算搜索索引（WeakMap 按 help 数据缓存）。 */
const hayCache = new WeakMap();
function indexOf(help) {
  let idx = hayCache.get(help);
  if (idx) return idx;
  const plugins = (help.features || []).map((f) => {
    const cmds = f.commands || [];
    return {
      f, cmds,
      pHay: norm([f.display_name, f.id, f.tagline, f.summary, ...(f.keywords || [])].join(' ')),
      cHays: cmds.map((c) => norm([c.name, ...(c.aliases || []), c.note, c.detail, c.args, ...(c.examples || []), scopeLabel(c.scope)].join(' '))),
    };
  });
  idx = { plugins };
  hayCache.set(help, idx);
  return idx;
}

export function filterHelp(help, { q, cat, showDisabled }) {
  const terms = queryTerms(q);
  const idx = indexOf(help);
  const list = [];
  const catCounts = {};
  let total = 0;
  for (const p of idx.plugins) {
    const f = p.f;
    if (!showDisabled && f.enabled === false) continue;
    const sec = sectionOf(f);
    const pMatch = terms.length > 0 && terms.every((t) => p.pHay.indexOf(t) >= 0);
    const cmds = [];
    if (!terms.length) cmds.push(...p.cmds);
    else {
      for (let i = 0; i < p.cmds.length; i++) if (pMatch || terms.every((t) => p.cHays[i].indexOf(t) >= 0)) cmds.push(p.cmds[i]);
    }
    if (!cmds.length) continue;
    total += cmds.length;
    catCounts[sec] = (catCounts[sec] || 0) + cmds.length;
    if (cat !== 'all' && sec !== cat) continue;
    list.push({ f, sec, cmds, pMatch, first: p.cmds[0] });
  }
  return { terms, list, total, catCounts };
}

export function HelpSheet() {
  const help = useStore((s) => s.help);
  const [q, setQ] = useState('');
  const [cat, setCat] = useState('all');
  const [showDisabled, setShowDisabled] = useState(false);
  const [expanded, setExpanded] = useState({});
  const inputRef = useRef(null);
  const bodyRef = useRef(null);
  const [active, setActive] = useState(-1);

  useEffect(() => { ensureHelp(true); const t = setTimeout(() => { if (inputRef.current) try { inputRef.current.focus(); } catch (e) {} }, 80); return () => clearTimeout(t); }, []);
  // 切换是否包含已停用插件：重新拉取
  const firstAll = useRef(true);
  useEffect(() => {
    if (firstAll.current) { firstAll.current = false; return; }
    const S = getS();
    if (S.help && S.help.data && !!S.help.data._all !== showDisabled) { setS({ help: { ...S.help, all: showDisabled, data: null } }); ensureHelp(true); }
  }, [showDisabled]);

  const data = help.data && help.data._all === showDisabled ? help.data : null;
  const view = useMemo(() => (data ? filterHelp(data, { q, cat: 'all', showDisabled }) : null), [data, q, showDisabled]);
  const catOK = view && cat !== 'all' && view.catCounts[cat];
  const shown = useMemo(() => (view ? filterHelp(data, { q, cat: catOK ? cat : 'all', showDisabled }) : null), [view, cat, catOK, data, q, showDisabled]);
  const flat = useMemo(() => { const a = []; if (shown) for (const g of shown.list) for (const c of g.cmds) a.push({ c, f: g.f }); return a; }, [shown]);

  useEffect(() => { setActive(-1); }, [q, cat]);
  useEffect(() => {
    if (active < 0) return;
    const el = bodyRef.current && bodyRef.current.querySelector('[data-cmd-idx="' + active + '"]');
    if (el && el.scrollIntoView) el.scrollIntoView({ block: 'nearest' });
  }, [active]);

  const onKey = (e) => {
    if (e.key === 'Escape') { e.preventDefault(); if (q) { setQ(''); } else closeSheet(); return; }
    if (e.key === 'ArrowDown') { e.preventDefault(); setActive((a) => Math.min(flat.length - 1, a + 1)); return; }
    if (e.key === 'ArrowUp') { e.preventDefault(); setActive((a) => Math.max(0, a - 1)); return; }
    if (e.key === 'Enter' && active >= 0 && flat[active]) {
      e.preventDefault();
      const prefixes = (data && data.prefixes) || ['!'];
      const text = cmdFull(flat[active].c, prefixes);
      copyText(text).then((ok) => toast(ok ? '已复制 ' + text : '复制失败', ok ? 'ok' : 'err'));
      return;
    }
  };

  const prefixes = (data && data.prefixes) || ['!'];
  const terms = (shown && shown.terms) || [];
  const qActive = !!(q && q.trim());
  let gi = 0;
  const allCatCounts = view ? view.catCounts : {};
  const cats = [['all', '全部', view ? view.total : 0], ...SECTION_ORDER.filter((s) => allCatCounts[s]).map((s) => [s, sectionLabel(s), allCatCounts[s]])];
  const ordered = shown ? shown.list.slice().sort((a, b) => (qActive ? (b.pMatch ? 1 : 0) - (a.pMatch ? 1 : 0) : 0) || (SECTION_ORDER.indexOf(a.sec) - SECTION_ORDER.indexOf(b.sec)) || String(a.f.display_name).localeCompare(String(b.f.display_name), 'zh-CN')) : [];

  return h('div', null,
    h('div', { class: 'scrim', onClick: () => closeSheet() }),
    h('section', { class: 'sheet wide help-sheet', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title', onKeyDown: onKey },
      h('div', { class: 'sheet-grip' }),
      h('header', { class: 'sheet-head' },
        h('div', { class: 'sheet-head-main' },
          h('h2', { class: 'sheet-title', id: 'sheet-title' }, '帮助与指令'),
          h('p', { class: 'sheet-sub' }, data ? ('前缀 ' + prefixes.join(' ') + ' · 共 ' + data.command_count + ' 条指令 · ' + (data.features || []).length + ' 个插件 · 点指令或示例即可复制') : '正在读取指令…')
        ),
        h('div', { class: 'sheet-head-actions' },
          h('label', { class: 'help-disabled-toggle' }, h('span', null, '含已停用'), h(Switch, { checked: showDisabled, label: '包含已停用插件的指令', onChange: setShowDisabled })),
          h(IconBtn, { icon: 'close', label: '关闭', onClick: () => closeSheet() })
        )
      ),
      h('div', { class: 'help-sticky' },
        h(SearchBox, { inputRef, value: q, onChange: setQ, placeholder: '搜索指令、别名、说明或插件（支持多词）', ariaLabel: '搜索帮助与指令', cls: 'help-search' }),
        h('div', { class: 'help-filter-row' },
          h('div', { class: 'help-cats', role: 'tablist', 'aria-label': '按用途筛选' },
            cats.map(([k, label, n]) => h('button', { key: k, type: 'button', role: 'tab', 'aria-selected': cat === k ? 'true' : 'false', class: 'chip-btn chip-btn-sm' + (cat === k ? ' on' : ''), onClick: () => setCat(k) }, label, h('span', { class: 'n' }, String(n))))
          )
        )
      ),
      h('div', { class: 'sheet-body help-body', ref: bodyRef },
        !data && help.loading ? h('div', { class: 'loading-row' }, h(Spinner), '正在读取指令…') : null,
        !data && help.error ? h('div', { class: 'card empty' }, h('span', { class: 'empty-ico' }, h(Icon, { name: 'warn' })), h('div', { class: 'empty-title' }, '读取帮助失败'), h('div', { class: 'empty-desc' }, help.error), h('div', { class: 'empty-act' }, h(Btn, { variant: 'tonal', size: 'sm', icon: 'refresh', onClick: () => ensureHelp(true) }, '重试'))) : null,
        data && !flat.length ? h('div', { class: 'card' }, h(Empty, { icon: 'search', title: '没有找到匹配的指令', desc: '换个关键词，或清空搜索 / 分类筛选。', children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => { setQ(''); setCat('all'); } }, '清空筛选') })) : null,
        ordered.map((g) => {
          const open = qActive ? true : (expanded[g.f.id] !== undefined ? expanded[g.f.id] : gi < 3);
          gi++;
          const points = qActive ? [] : extractPoints(g.f.help_text, g.cmds);
          const startIdx = flat.findIndex((x) => x.c === g.cmds[0]);
          return h('section', { key: g.f.id, class: 'help-plugin' },
            h('button', { type: 'button', class: 'help-plugin-head', 'aria-expanded': open ? 'true' : 'false', onClick: () => setExpanded((m) => ({ ...m, [g.f.id]: !open })) },
              h('span', { class: 'tile tile-sm tone-' + g.sec }, h(Icon, { name: sectionIcon(g.sec) })),
              h('span', { class: 'row-main' },
                h('span', { class: 'row-title' }, h('span', null, g.f.display_name || g.f.id), g.f.enabled === false ? h(Chip, { cls: 'chip-xs' }, '已停用') : null, qActive && g.pMatch ? h(Chip, { tone: 'accent', cls: 'chip-xs' }, '插件名称命中') : null),
                h('span', { class: 'row-sub' }, g.f.tagline || g.f.summary || sectionLabel(g.sec))
              ),
              h('span', { class: 'row-trail' }, h('span', { class: 'sec-count' }, g.cmds.length + ' 条'), h(Icon, { name: open ? 'chevron-down' : 'chevron-right', cls: 'row-chev' }))
            ),
            open ? h('div', { class: 'card cmd-card help-cmds' },
              points.length ? h('div', { class: 'help-points' }, h('b', null, '使用要点'), h('ul', { class: 'plain-list' }, points.map((p, i) => h('li', { key: i }, p)))) : null,
              g.cmds.map((c, i) => {
                const idx = flat.findIndex((x) => x.c === c && x.f === g.f);
                return h('div', { key: (c.name || '') + ':' + i, 'data-cmd-idx': idx, class: 'help-cmd-wrap' + (idx === active ? ' on' : '') },
                  h(CmdItem, { c, prefixes, terms })
                );
              })
            ) : null
          );
        })
      ),
      h('div', { class: 'help-foot', 'aria-hidden': 'true' },
        h('span', null, h('kbd', { class: 'kbd' }, '/'), ' 搜索'),
        h('span', null, h('kbd', { class: 'kbd' }, '↑'), h('kbd', { class: 'kbd' }, '↓'), ' 选指令'),
        h('span', null, h('kbd', { class: 'kbd' }, '↵'), ' 复制'),
        h('span', null, h('kbd', { class: 'kbd' }, 'Esc'), ' 清空 / 关闭')
      )
    )
  );
}
