/* 记忆：在全部会话历史消息里按相关度检索，按会话/成员/类型/时间筛选，展开当时上下文。 */
import { h, Fragment, useState, useEffect, useMemo, useRef } from '../core/runtime.js';
import { useStore, setS, getS, toast } from '../core/store.js';
import { api } from '../core/api.js';
import { norm, fmtSize, fmtNum, cnDateTime, queryTerms, highlightParts } from '../core/util.js';
import { platformName } from '../domain/receipts.js';
import { Icon } from '../ui/icons.js';
import { Btn, Chip, SearchBox, Empty, PageHead, Spinner, Alert, IconBtn } from '../ui/primitives.js';

let searchTimer = null;
let pollTimer = null;

const patchMem = (p) => setS({ mem: { ...getS().mem, ...p } });

const KINDS = [['all', '全部类型'], ['text', '纯文字'], ['image', '带图片'], ['voice', '带语音'], ['video', '带视频'], ['reply', '带回复'], ['mention', '带 @']];
const KIND_LABEL = Object.fromEntries(KINDS);
const RANGES = [['all', '不限时间'], ['7', '最近 7 天'], ['30', '最近 30 天'], ['365', '最近一年'], ['custom', '自定义日期']];

function bjToday(offsetDays = 0) {
  return new Date(Date.now() + 8 * 3600 * 1000 + offsetDays * 86400000).toISOString().slice(0, 10);
}
function dayEpoch(day, endOfDay) {
  const ms = Date.parse(day + 'T00:00:00+08:00');
  if (Number.isNaN(ms)) return null;
  return Math.floor((ms + (endOfDay ? 86399999 : 0)) / 1000);
}
function filterParams(m, q, offset) {
  const p = new URLSearchParams();
  if (q) p.set('q', q);
  p.set('limit', '20');
  if (offset) p.set('offset', String(offset));
  if (m.group) p.set('channel', m.group);
  if (m.user) p.set('user', m.user);
  if (m.kind && m.kind !== 'all') p.set('kind', m.kind);
  if (m.range !== 'all') {
    let since = null, until = null;
    if (m.range === 'custom') {
      if (m.since) since = dayEpoch(m.since, false);
      if (m.until) until = dayEpoch(m.until, true);
    } else {
      const days = Number(m.range) || 0;
      if (days > 0) since = dayEpoch(bjToday(-(days - 1)), false);
    }
    if (since != null) p.set('since', String(since));
    if (until != null) p.set('until', String(until));
  }
  return p;
}
function hasFilters(m) { return !!(m.group || m.user || (m.kind && m.kind !== 'all') || m.range !== 'all'); }
function filterSummary(m) {
  const bits = [];
  if (m.group) { const g = (m.groups || []).find((x) => x.channel_id === m.group); bits.push('会话：' + (g ? g.name || g.channel_id : m.group)); }
  if (m.user) { const u = (m.users || []).find((x) => x.user_id === m.user); bits.push('成员：' + (u ? u.name || u.user_id : m.user)); }
  if (m.kind && m.kind !== 'all') bits.push('类型：' + (KIND_LABEL[m.kind] || m.kind));
  if (m.range !== 'all') {
    if (m.range === 'custom') bits.push('时间：' + (m.since || '最早') + ' ~ ' + (m.until || '现在'));
    else bits.push('时间：' + ((RANGES.find((x) => x[0] === m.range) || [])[1] || ''));
  }
  return bits;
}
function memSender(r) {
  const s = String(r.sender || '').trim();
  return s || (r.user_id ? String(r.user_id) : '未知成员');
}
function memTimeLabel(ts) {
  const n = Number(ts || 0); if (!n) return '—';
  const d = new Date(n * 1000); if (Number.isNaN(d.getTime())) return '—';
  const p = (x) => String(x).padStart(2, '0');
  return d.getFullYear() + '-' + p(d.getMonth() + 1) + '-' + p(d.getDate()) + ' ' + p(d.getHours()) + ':' + p(d.getMinutes());
}
function flagChips(r) {
  const f = Number(r.flags || 0); const out = [];
  out.push(h(Chip, { key: 'p', cls: 'chip-xs chip-outline' }, platformName(r.platform)));
  if (f & 1) out.push(h(Chip, { key: 'i', cls: 'chip-xs' }, '图片' + (Number(r.image_count || 0) > 1 ? ' ×' + Number(r.image_count) : '')));
  if (f & 16) out.push(h(Chip, { key: 'g', cls: 'chip-xs' }, '动图'));
  if (f & 4) out.push(h(Chip, { key: 'v', cls: 'chip-xs' }, '语音'));
  if (f & 8) out.push(h(Chip, { key: 'm', cls: 'chip-xs' }, '视频'));
  if (f & 32) out.push(h(Chip, { key: 'e', cls: 'chip-xs' }, '表情'));
  if (f & 2) out.push(h(Chip, { key: 'r', cls: 'chip-xs' }, '回复'));
  if (f & 64) out.push(h(Chip, { key: 'a', cls: 'chip-xs' }, '@'));
  return out;
}

async function loadFacets(group) {
  try {
    const d = await api('/api/search/facets' + (group ? '?channel_id=' + encodeURIComponent(group) : ''));
    const cur = getS().mem;
    const patch = { facetsError: '', index: d.index || cur.index };
    if (group) {
      patch.users = d.users || []; patch.usersLoading = false;
      if (cur.user && !(d.users || []).some((u) => u.user_id === cur.user)) patch.user = '';
    } else { patch.groups = d.groups || []; patch.users = d.users || []; }
    patchMem(patch);
  } catch (e) { patchMem({ facetsError: e.message || '筛选列表读取失败', usersLoading: false }); }
}
async function loadStatus() {
  try { const d = await api('/api/search/status'); patchMem({ index: d.index || getS().mem.index }); return d.index; }
  catch (e) { return null; }
}

export function runSearch(append) {
  const m = getS().mem;
  const q = m.q.trim();
  if (!q) { patchMem({ results: null, searched: false, hasMore: false, error: '', loading: false, more: false, expanded: null, elapsed: 0 }); return; }
  const my = ++m.seq;
  patchMem(append ? { more: true, loading: true } : { loading: true, error: '', more: false });
  const offset = append ? (m.results || []).length : 0;
  api('/api/search?' + filterParams(getS().mem, q, offset).toString()).then((d) => {
    const cur = getS().mem;
    if (my !== cur.seq) return;
    const rows = d.results || [];
    const results = append ? (cur.results || []).concat(rows) : rows;
    patchMem({ results, hasMore: !!d.has_more, relaxed: !!d.relaxed, elapsed: d.elapsed_ms, loading: false, more: false, searched: true, index: d.index || cur.index, lastQuery: q, termsEmpty: !(d.terms || []).length, count: d.count != null ? d.count : results.length });
  }).catch((e) => { if (my === getS().mem.seq) patchMem({ loading: false, more: false, error: e.message || '搜索失败' }); });
}
function scheduleSearch(immediate) {
  if (searchTimer) { clearTimeout(searchTimer); searchTimer = null; }
  if (immediate) { runSearch(false); return; }
  searchTimer = setTimeout(() => { searchTimer = null; runSearch(false); }, 160);
}

async function toggleContext(id) {
  const m = getS().mem;
  if (m.expanded === id) { patchMem({ expanded: null }); return; }
  patchMem({ expanded: id });
  if (m.contexts[id] && !m.contexts[id].__error) return;
  patchMem({ ctxLoading: id });
  try {
    const d = await api('/api/search/context?id=' + encodeURIComponent(id) + '&before=12&after=12');
    patchMem({ ctxLoading: '', contexts: { ...getS().mem.contexts, [id]: d } });
  } catch (e) { patchMem({ ctxLoading: '', contexts: { ...getS().mem.contexts, [id]: { __error: e.message || '读取上下文失败' } } }); }
}

function ContextBlock({ r, id, mem }) {
  const data = mem.contexts[id];
  if (mem.ctxLoading === id || !data) return h('div', { class: 'mem-ctx' }, h('div', { class: 'mem-ctx-loading' }, h(Spinner), '正在翻阅上下文…'));
  if (data.__error) return h('div', { class: 'mem-ctx' }, h('div', { class: 'mem-ctx-error' }, '读取上下文失败：' + data.__error, ' ', h(Btn, { variant: 'tonal', size: 'sm', onClick: () => { patchMem({ contexts: { ...getS().mem.contexts, [id]: undefined } }); toggleContext(id); } }, '重试')));
  const msgs = data.messages || [];
  return h('div', { class: 'mem-ctx' },
    h('div', { class: 'mem-ctx-head' }, h('span', null, '当时的上下文 · ' + msgs.length + ' 条'), h('button', { type: 'button', class: 'sec-link', onClick: (e) => { e.stopPropagation(); toggleContext(id); } }, '收起')),
    h('div', { class: 'mem-ctx-rows' },
      msgs.map((msg, i) => {
        let text = String(msg.text || '').trim();
        if (!text) { const f = Number(msg.flags || 0); text = (f & 1) ? ('[图片' + (Number(msg.image_count || 0) > 1 ? ' ×' + Number(msg.image_count) : '') + ']') : (f & 4) ? '[语音]' : (f & 8) ? '[视频]' : '[非文字消息]'; }
        return h('div', { key: msg.id != null ? msg.id : i, class: 'mem-ctx-row' + (msg.hit ? ' hit' : '') },
          h('span', { class: 'mem-ctx-time num mono' }, memTimeLabel(msg.ts).slice(11)),
          h('span', { class: 'mem-ctx-who' }, memSender(msg)),
          h('span', { class: 'mem-ctx-text' }, text)
        );
      })
    )
  );
}

function HitCard({ r, idx, mem, active, onActivate }) {
  const id = String(r.id);
  const open = mem.expanded === id;
  const sender = memSender(r);
  const pieces = Array.isArray(r.snippet) ? r.snippet : null;
  const textParts = pieces && pieces.length
    ? pieces.map((p, i) => p ? (p.hit ? h('mark', { key: i, class: 'mem-hit' }, p.text) : p.text) : null)
    : (r.text || '');
  const source = [r.group_name, r.channel_name].filter(Boolean).join(' · ') || (r.group_id || r.channel_id || '');
  return h('article', { class: 'mem-card card' + (open ? ' open' : '') + (active ? ' active' : ''), role: 'listitem', 'data-mem-idx': idx },
    h('button', { type: 'button', class: 'mem-open', 'aria-expanded': open ? 'true' : 'false', onClick: () => { onActivate && onActivate(); toggleContext(id); } },
      h('span', { class: 'mem-head' },
        h('span', { class: 'avatar avatar-sm' }, h('span', { class: 'avatar-mono' }, Array.from(sender)[0] || '?')),
        h('span', { class: 'mem-who' }, h('b', { class: 'mem-name' }, sender), h('span', { class: 'mem-source' }, source)),
        h('span', { class: 'mem-time num' }, memTimeLabel(r.ts))
      ),
      h('span', { class: 'mem-snippet' }, textParts),
      h('span', { class: 'mem-meta' }, flagChips(r))
    ),
    open ? h(ContextBlock, { r, id, mem }) : null
  );
}

function Welcome({ mem }) {
  const idx = mem.index || {};
  const total = Number(idx.indexed_rows || 0), groupCount = (mem.groups || []).length;
  return h('div', { class: 'card mem-welcome' },
    h('span', { class: 'empty-ico' }, h(Icon, { name: 'search' })),
    h('div', { class: 'mem-welcome-text' },
      h('h2', null, '搜搜聊过的内容'),
      h('p', null, '在全部会话的历史消息里按相关度查找，支持关键词、整句、成员与图片/语音/回复筛选；点开任意一条可以展开当时的上下文。'),
      h('div', { class: 'meta-row', style: { marginTop: '10px' } },
        total ? h(Chip, { tone: 'ok' }, '已索引 ' + fmtNum(total) + ' 条消息') : h(Chip, { cls: 'chip-outline' }, Number(idx.source_max_id || 0) > 0 ? '索引还没建立' : '还没有可搜索的消息'),
        groupCount ? h(Chip, null, '覆盖 ' + groupCount + ' 个会话') : null,
        idx.updated_at ? h(Chip, { cls: 'chip-outline' }, '更新于 ' + memTimeLabel(idx.updated_at)) : null,
        idx.size_bytes ? h(Chip, { cls: 'chip-outline' }, '索引 ' + fmtSize(idx.size_bytes)) : null
      ),
      h('p', { class: 'mem-hint' }, '输入任意关键词开始搜索；按 ', h('kbd', { class: 'kbd' }, '/'), ' 聚焦搜索框，', h('kbd', { class: 'kbd' }, '↑'), h('kbd', { class: 'kbd' }, '↓'), ' 选择结果，', h('kbd', { class: 'kbd' }, 'Enter'), ' 展开上下文，', h('kbd', { class: 'kbd' }, 'Esc'), ' 收起。')
    )
  );
}

export function MemoryPage() {
  const mem = useStore((s) => s.mem);
  const inputRef = useRef(null);
  const [activeIdx, setActiveIdx] = useState(-1);
  const pageRef = useRef(null);
  useEffect(() => {
    loadFacets('');
    loadStatus().then((idx) => {
      if (idx && (idx.building || Number(idx.pending_estimate || 0) > 0)) startPoll();
    });
    return () => { if (searchTimer) { clearTimeout(searchTimer); searchTimer = null; } if (pollTimer) { clearTimeout(pollTimer); pollTimer = null; } };
  }, []);
  const startPoll = () => {
    if (pollTimer) clearTimeout(pollTimer);
    pollTimer = setTimeout(async () => {
      pollTimer = null;
      const idx = await loadStatus();
      const cur = getS().mem;
      if (idx && (idx.building || Number(idx.pending_estimate || 0) > 0)) startPoll();
      else if (cur.searched && cur.q.trim()) runSearch(false);
    }, 1800);
  };
  const setQ = (v) => { patchMem({ q: v }); setActiveIdx(-1); scheduleSearch(false); };
  const setFilter = (p, reSearch = true) => {
    const cur = getS().mem; patchMem(p); setActiveIdx(-1);
    if (reSearch && cur.q.trim()) scheduleSearch(true);
  };
  const onGroup = (g) => { patchMem({ group: g, user: '', users: [], usersLoading: true }); loadFacets(g || ''); if (getS().mem.q.trim()) scheduleSearch(true); };
  const clearFilters = () => { patchMem({ group: '', user: '', users: [], kind: 'all', range: 'all', since: '', until: '' }); loadFacets(''); if (getS().mem.q.trim()) scheduleSearch(true); };
  const clearAll = () => { patchMem({ q: '' }); setActiveIdx(-1); runSearch(false); if (inputRef.current) try { inputRef.current.focus(); } catch (e) {} };
  const onKey = (e) => {
    const rows = mem.results || [];
    if (e.key === '/' && e.target !== inputRef.current && !(e.target && ['INPUT', 'TEXTAREA', 'SELECT'].includes(e.target.tagName))) { e.preventDefault(); if (inputRef.current) inputRef.current.focus(); return; }
    if (e.key === 'ArrowDown' && rows.length) { e.preventDefault(); setActiveIdx((a) => Math.min(rows.length - 1, a + 1)); return; }
    if (e.key === 'ArrowUp' && rows.length) { e.preventDefault(); setActiveIdx((a) => Math.max(0, a - 1)); return; }
    if (e.key === 'Enter' && activeIdx >= 0 && rows[activeIdx]) { e.preventDefault(); toggleContext(String(rows[activeIdx].id)); return; }
    if (e.key === 'Escape') { if (mem.expanded) patchMem({ expanded: null }); else if (document.activeElement === inputRef.current) inputRef.current.blur(); }
  };
  useEffect(() => {
    if (activeIdx < 0) return;
    const el = pageRef.current && pageRef.current.querySelector('[data-mem-idx="' + activeIdx + '"]');
    if (el && el.scrollIntoView) el.scrollIntoView({ block: 'nearest' });
  }, [activeIdx]);

  const idx = mem.index || {};
  const building = !!(idx.building || Number(idx.pending_estimate || 0) > 0);
  const total = Math.max(1, Number(idx.source_max_id || 0));
  const pct = Math.min(100, Math.max(0, Math.round((Number(idx.high_water || 0) / total) * 100)));
  const rows = mem.results || [];
  const q = mem.q.trim();
  const summaryBit = [];
  if (mem.searched) {
    summaryBit.push('显示 ' + fmtNum(rows.length) + ' 条' + (mem.hasMore ? '（还有更多）' : ''));
    if (typeof mem.elapsed === 'number') summaryBit.push(mem.elapsed + ' ms');
    if (mem.relaxed) summaryBit.push('未找到同时包含全部词的消息，已放宽为任一匹配');
  }
  const groupsOpts = mem.groups || [];

  return h('div', { class: 'memory stack', ref: pageRef, onKeyDown: onKey },
    h(PageHead, { title: '记忆', sub: '在全部会话的历史消息里按相关度查找，支持关键词、整句、成员与类型筛选', actions: (mem.q || hasFilters(mem)) ? h(Btn, { variant: 'ghost', size: 'sm', icon: 'close', onClick: () => { clearFilters(); clearAll(); } }, '重置') : null }),
    h('div', { class: 'card mem-filter-card' },
      h(SearchBox, { inputRef, value: mem.q, onChange: setQ, placeholder: '搜索聊天记录：关键词、句子或名字…', ariaLabel: '搜索聊天记录' }),
      h('div', { class: 'mem-filters' },
        h('label', { class: 'mem-filter' }, h('span', null, '会话'),
          h('select', { class: 'select', value: mem.group, 'aria-label': '按会话筛选', onChange: (e) => onGroup(e.target.value) },
            h('option', { value: '' }, '全部会话'),
            groupsOpts.map((g) => h('option', { key: g.channel_id, value: g.channel_id }, (g.name || g.channel_id) + '（' + g.count + '）'))
          )
        ),
        h('label', { class: 'mem-filter' }, h('span', null, '成员'),
          h('select', { class: 'select', value: mem.user, 'aria-label': '按成员筛选', disabled: !mem.group, onChange: (e) => setFilter({ user: e.target.value }) },
            h('option', { value: '' }, mem.group ? (mem.usersLoading ? '正在读取成员…' : '全部成员') : '先选择会话再筛成员'),
            mem.users.map((u) => h('option', { key: u.user_id, value: u.user_id }, (u.name || u.user_id) + '（' + u.count + '）'))
          )
        ),
        h('label', { class: 'mem-filter' }, h('span', null, '类型'),
          h('select', { class: 'select', value: mem.kind, 'aria-label': '按消息类型筛选', onChange: (e) => setFilter({ kind: e.target.value }) },
            KINDS.map(([v, l]) => h('option', { key: v, value: v }, l))
          )
        ),
        h('label', { class: 'mem-filter' }, h('span', null, '时间'),
          h('select', { class: 'select', value: mem.range, 'aria-label': '按时间筛选', onChange: (e) => setFilter({ range: e.target.value, since: e.target.value === 'custom' ? (getS().mem.since || bjToday(-6)) : getS().mem.since, until: e.target.value === 'custom' ? (getS().mem.until || bjToday(0)) : getS().mem.until }) },
            RANGES.map(([v, l]) => h('option', { key: v, value: v }, l))
          )
        )
      ),
      mem.range === 'custom' ? h('div', { class: 'mem-custom-range' },
        h('label', { class: 'mem-filter' }, h('span', null, '从'), h('input', { class: 'input', type: 'date', value: mem.since || bjToday(-6), max: mem.until || undefined, 'aria-label': '开始日期', onChange: (e) => setFilter({ since: e.target.value }) })),
        h('label', { class: 'mem-filter' }, h('span', null, '到'), h('input', { class: 'input', type: 'date', value: mem.until || bjToday(0), min: mem.since || undefined, 'aria-label': '结束日期', onChange: (e) => setFilter({ until: e.target.value }) }))
      ) : null,
      hasFilters(mem) ? h('div', { class: 'mem-summary-row' },
        h('span', { class: 'cf-hint' }, '当前筛选：' + filterSummary(mem).join(' · ')),
        h('button', { type: 'button', class: 'sec-link', onClick: clearFilters }, '清除筛选')
      ) : null
    ),
    building ? h('div', { class: 'card mem-building', role: 'status' },
      h('div', { class: 'mem-building-head' }, h('b', null, '正在整理记忆索引'), h('span', { class: 'num' }, pct + '%')),
      h('div', { class: 'mem-progress', 'aria-hidden': 'true' }, h('span', { style: { width: pct + '%' } })),
      h('p', { class: 'cf-hint' }, '已整理 ' + fmtNum(idx.indexed_rows) + ' 条，共约 ' + fmtNum(idx.source_max_id) + ' 条；后台进行，不影响聊天。整理期间可先搜索已覆盖的部分，完成后会自动刷新结果。')
    ) : null,
    !q ? h(Welcome, { mem }) : null,
    q && mem.loading && !rows.length ? h(Fragment, null,
      h('div', { class: 'mem-summary', role: 'status' }, h(Spinner), h('span', null, '正在搜索…')),
      h('div', { class: 'card' }, h('div', { class: 'skel', style: { height: '18px', width: '62%' } }), h('div', { class: 'skel', style: { height: '14px', width: '90%', marginTop: '10px' } }), h('div', { class: 'skel', style: { height: '14px', width: '74%', marginTop: '8px' } }))
    ) : null,
    q && mem.error ? h(Alert, { tone: 'err', icon: 'warn' }, h('b', null, '搜索暂时失败'), h('div', null, mem.error), h('div', { style: { marginTop: '8px' } }, h(Btn, { variant: 'primary', size: 'sm', icon: 'refresh', onClick: () => runSearch(false) }, '重试'))) : null,
    q && mem.searched && !mem.error ? h(Fragment, null,
      h('div', { class: 'mem-summary', role: 'status' }, h('span', { class: 'num' }, summaryBit.join(' · ')), mem.loading ? h(Spinner) : null),
      !rows.length ? h('div', { class: 'card' }, h(Empty, { icon: 'search', title: mem.termsEmpty ? ('「' + (mem.lastQuery || q) + '」都是常见虚词') : ('没有找到包含「' + (mem.lastQuery || q) + '」的消息'), desc: mem.termsEmpty ? '换一个更有意义的词试试，比如一个名词、名字或半句话。' : '可以换个更短的关键词或减少筛选条件再试；消息正文、运行时错误与系统回复也会被检索。', children: h('div', { class: 'row wrap', style: { justifyContent: 'center' } }, hasFilters(mem) ? h(Btn, { variant: 'primary', size: 'sm', onClick: clearFilters }, '清除筛选') : null, h(Btn, { variant: 'tonal', size: 'sm', onClick: clearAll }, '清空搜索词')) })) : null,
      rows.length ? h('div', { class: 'mem-list', role: 'list', 'aria-busy': mem.loading ? 'true' : 'false' }, rows.map((r, i) => h(HitCard, { key: String(r.id), r, idx: i, mem, active: activeIdx === i, onActivate: () => setActiveIdx(i) }))) : null,
      (mem.hasMore || mem.loading) && rows.length ? h('div', { class: 'mem-more' }, h(Btn, { variant: 'outline', icon: 'chevron-down', busy: mem.loading, disabled: mem.loading, onClick: () => runSearch(true) }, mem.loading ? '正在读取…' : '加载更多')) : null
    ) : null
  );
}
