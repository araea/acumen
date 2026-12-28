/* 实时日志：系统日志 + 消息与群事件，SSE 实时推送、多条件筛选、跟随最新与复制/导出。 */
import { h, Fragment, memo, useState, useEffect, useLayoutEffect, useMemo, useRef, useCallback } from '../core/runtime.js';
import { useStore, setS, getS, toast } from '../core/store.js';
import { go } from '../core/router.js';
import { api, openStream } from '../core/api.js';
import { norm, queryTerms, highlightParts, copyText, downloadText, cnDateTime } from '../core/util.js';
import { eventCategory, eventConversationLabel, eventPlatformLabel, eventGroupOptions, eventTime, eventSegments, eventInfo, cleanEventText, eventCopyLine, filterEvents } from '../domain/events.js';
import { Icon } from '../ui/icons.js';
import { Btn, IconBtn, Chip, SearchBox, Segmented, Empty, PageHead, Loading, Spinner, Alert } from '../ui/primitives.js';

let sysClose = null, evClose = null;

function patchLogs(p) { setS({ logs: { ...getS().logs, ...p } }); }

export async function loadSysLogs(silent) {
  if (!silent) patchLogs({ busy: true, err: '' });
  try {
    const d = await api('/api/logs?n=2000');
    const entries = (d.entries || []).slice().reverse(); // 最新在上
    patchLogs({ entries, files: d.files || [], total: d.total || entries.length, busy: false, err: '', loadedAt: Date.now() });
  } catch (e) { patchLogs({ busy: false, err: e.message || '读取日志失败' }); }
}

export async function loadEvents(silent) {
  if (!silent) patchLogs({ evBusy: true, evErr: '' });
  try {
    const d = await api('/api/events?limit=1500');
    const prev = new Map((getS().logs.events || []).map((e) => [String(e.id), e]));
    const events = (d.events || []).slice().sort((a, b) => Number(b.id || 0) - Number(a.id || 0)).map((e) => prev.get(String(e.id)) || e);
    patchLogs({ events, evTotal: d.total || events.length, evLatest: d.latest_id || (events[0] && events[0].id) || 0, evCounts: d.counts || {}, evBusy: false, evErr: '' });
  } catch (e) { patchLogs({ evBusy: false, evErr: e.message || '读取消息与事件失败' }); }
}

function openSysStream() {
  if (sysClose) return;
  sysClose = openStream('/api/logs/stream', {
    onReady: () => patchLogs({ stream: true }),
    onData: (raw) => {
      let d; try { d = JSON.parse(raw); } catch (e) { return; }
      const inc = (d.entries || []);
      if (!inc.length) return;
      const L = getS().logs;
      const fresh = inc.slice().reverse();
      patchLogs({ entries: fresh.concat(L.entries).slice(0, 4000), stream: true, away: L.paused ? L.away + inc.length : 0, total: (L.total || 0) + inc.length });
    },
    onError: () => patchLogs({ stream: false }),
  });
}
function closeSysStream() { if (sysClose) { try { sysClose(); } catch (e) {} sysClose = null; } patchLogs({ stream: false }); }

function openEvStream() {
  if (evClose) return;
  const L = getS().logs;
  evClose = openStream('/api/events/stream?after_id=' + encodeURIComponent(L.evLatest || 0), {
    onReady: () => patchLogs({ evStream: true }),
    onData: (raw) => {
      let d; try { d = JSON.parse(raw); } catch (e) { return; }
      const inc = d.events || [];
      if (!inc.length) return;
      const cur = getS().logs;
      const seen = new Set(cur.events.map((e) => e.id));
      const fresh = inc.filter((e) => e && !seen.has(e.id));
      if (!fresh.length) { patchLogs({ evStream: true, evLatest: Math.max(cur.evLatest || 0, inc[inc.length - 1].id || 0) }); return; }
      fresh.sort((a, b) => Number(b.id || 0) - Number(a.id || 0));
      patchLogs({ events: fresh.concat(cur.events).slice(0, 5000), evTotal: cur.evTotal + fresh.length, evLatest: Math.max(cur.evLatest || 0, ...fresh.map((e) => Number(e.id || 0))), evStream: true, evAway: cur.evPaused ? cur.evAway + fresh.length : 0 });
    },
    onError: () => patchLogs({ evStream: false }),
  });
}
function closeEvStream() { if (evClose) { try { evClose(); } catch (e) {} evClose = null; } patchLogs({ evStream: false }); }

export function closeLogStreams() { closeSysStream(); closeEvStream(); }

/* ---------- 系统日志 ---------- */
export function parseLog(text) {
  const s = String(text || '');
  const ep = /^(\d{10})(?:\s*(\d{10}))?\s*(.*)$/.exec(s);
  if (ep) {
    const ts = Number(ep[2] || ep[1]);
    const d = new Date(ts * 1000);
    const t = Number.isNaN(d.getTime()) ? '' : String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0') + ':' + String(d.getSeconds()).padStart(2, '0');
    return { time: t || '—', rest: ep[3] || '' };
  }
  const m = s.match(/^(\d{4}-\d{2}-\d{2}[ T])?(\d{2}:\d{2}:\d{2})(?:[.,]\d+)?\s*(.*)$/);
  if (!m) return { time: '', rest: s };
  return { time: m[2], rest: m[3] || '' };
}
const LEVEL_LABEL = { error: '错误', warn: '警告', debug: '调试', info: '信息' };

/* 系统日志：行组件只渲染一次（memo），筛选通过直接切换 hidden 完成——不重建、不移除 DOM。 */
const LOG_ROW_LIMIT = 800;
let logRowSeq = 0;
const LogRow = memo(function LogRow({ e, register }) {
  const p = parseLog(e.text);
  const lv = e.level || 'info';
  return h('div', { class: 'log-row lv-' + lv, ref: (el) => register(e, el) },
    h('span', { class: 'log-time num mono' }, p.time || '—'),
    h('span', { class: 'log-lv lv-' + lv }, LEVEL_LABEL[lv] || lv),
    h('span', { class: 'log-src mono', title: String(e.file || '') }, String(e.file || '').replace(/^plugin-/, '').replace(/\.log$/, '')),
    h('span', { class: 'log-text mono' }, p.rest)
  );
}, (a, b) => a.e === b.e && a.register === b.register);

function matchLogRow(e, terms, level, file) {
  if (level && e.level !== level) return false;
  if (file && e.file !== file) return false;
  if (!terms.length) return true;
  let hay = e._hay;
  if (hay === undefined) { const t = String(e.text || ''); hay = e._hay = (t === t.normalize('NFKC') ? t : t.normalize('NFKC')).toLowerCase(); }
  for (let i = 0; i < terms.length; i++) if (hay.indexOf(terms[i]) < 0) return false;
  return true;
}

/* 对已渲染的行应用筛选：返回匹配数。只触碰 hidden 状态真正变化的行。 */
function applyLogVisibility(rows, rowMap, q, level, file) {
  const terms = queryTerms(q);
  let shown = 0;
  for (let i = 0; i < rows.length; i++) {
    const e = rows[i];
    const vis = matchLogRow(e, terms, level, file);
    if (vis) shown++;
    const el = rowMap.get(e);
    if (el) { const hid = !vis; if (el.hidden !== hid) el.hidden = hid; }
  }
  return shown;
}

function SysFilterBar({ rows, rowMap, total }) {
  const q = useStore((s) => s.logs.q);
  const level = useStore((s) => s.logs.level);
  const file = useStore((s) => s.logs.file);
  const files = useStore((s) => s.logs.files) || [];
  const [shown, setShown] = useState(null);
  useLayoutEffect(() => {
    setShown(applyLogVisibility(rows, rowMap, q, level, file));
  }, [q, level, file, rows]);
  const terms = useMemo(() => queryTerms(q), [q]);
  const filtered = shown == null ? total : shown;
  const copyAll = async () => {
    const list = rows.filter((e) => matchLogRow(e, terms, level, file));
    const txt = list.slice().reverse().map((e) => '[' + (e.level || 'info') + '] [' + (e.file || '') + '] ' + e.text).join('\n');
    const ok = await copyText(txt); toast(ok ? '已复制 ' + list.length + ' 行日志' : '复制失败', ok ? 'ok' : 'err');
  };
  const exportAll = () => {
    const list = rows.filter((e) => matchLogRow(e, terms, level, file));
    const txt = list.slice().reverse().map((e) => (e.text || '')).join('\n');
    const ok = downloadText('acumen-logs-' + stamp() + '.txt', txt); toast(ok ? '已导出 ' + list.length + ' 行日志' : '导出失败', ok ? 'ok' : 'err');
  };
  return h(Fragment, null,
    h('div', { class: 'log-filters' },
      h(SearchBox, { value: q, onChange: (v) => patchLogs({ q: v }), placeholder: '筛选日志内容（支持多词）', ariaLabel: '筛选系统日志' }),
      h('div', { class: 'log-filter-row' },
        h('select', { class: 'select input-sm', value: level, 'aria-label': '日志级别', onChange: (e) => patchLogs({ level: e.target.value }) },
          h('option', { value: '' }, '全部级别'), h('option', { value: 'error' }, '错误'), h('option', { value: 'warn' }, '警告'), h('option', { value: 'info' }, '信息'), h('option', { value: 'debug' }, '调试')),
        h('select', { class: 'select input-sm', value: file, 'aria-label': '日志来源', onChange: (e) => patchLogs({ file: e.target.value }) },
          h('option', { value: '' }, '全部来源'), files.map((f) => h('option', { key: f.name, value: f.name }, f.name))),
        h('span', { class: 'grow' }),
        h('span', { class: 'log-count num' }, (q.trim() || level || file) ? ('匹配 ' + filtered + ' / ' + total + ' 行') : (total + ' 行')),
        h(Btn, { variant: 'ghost', size: 'sm', icon: 'copy', onClick: copyAll, disabled: filtered === 0 }, '复制'),
        h(Btn, { variant: 'ghost', size: 'sm', icon: 'download', onClick: exportAll, disabled: filtered === 0 }, '导出')
      )
    ),
    shown === 0 && (q.trim() || level || file) ? h('div', { class: 'card' }, h(Empty, { icon: 'search', title: '没有匹配的日志行', desc: '换个关键词，或把级别与来源调回全部。', children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => patchLogs({ q: '', level: '', file: '' }) }, '清空筛选') })) : null
  );
}

function SysPane() {
  const entries = useStore((s) => s.logs.entries);
  const err = useStore((s) => s.logs.err);
  const busy = useStore((s) => s.logs.busy);
  const loadedAt = useStore((s) => s.logs.loadedAt);
  const total = (entries || []).length;
  const rowMap = useRef(new Map());
  const register = useCallback((e, el) => { if (el) rowMap.current.set(e, el); else rowMap.current.delete(e); }, []);
  const rows = useMemo(() => (entries || []).slice(0, LOG_ROW_LIMIT), [entries]);
  for (const e of rows) if (e._k === undefined) e._k = ++logRowSeq;
  // 新行到达（SSE）后立即套用当前筛选，避免闪现不匹配的行
  useLayoutEffect(() => { applyLogVisibility(rows, rowMap.current, getS().logs.q, getS().logs.level, getS().logs.file); }, [rows]);
  return h(Fragment, null,
    h(SysFilterBar, { rows, rowMap: rowMap.current, total: rows.length }),
    err ? h(Alert, { tone: 'err', icon: 'warn' }, err) : null,
    busy && !loadedAt ? h(Loading, { text: '正在读取系统日志…' }) : null,
    loadedAt && !rows.length ? h('div', { class: 'card' }, h(Empty, { icon: 'terminal', title: '暂时还没有系统日志', desc: '知微运行时的启动、插件与调度记录会实时出现在这里。' })) : null,
    rows.length ? h('div', { class: 'card log-card' },
      rows.map((e) => h(LogRow, { key: e._k, e, register })),
      total > rows.length ? h('div', { class: 'log-more' }, '仅显示最新 ' + rows.length + ' 行，共 ' + total + ' 行；可用筛选缩小范围，或复制 / 导出查看全部') : null
    ) : null
  );
}

/* ---------- 消息与事件 ---------- */
/* 高亮在渲染后直接改写 DOM 文本节点（不经过 VDOM 重建），筛选只重建行集合，已有行保持 memo 复用。 */
const EV_CHUNK = 36;
const hlRaw = new WeakMap();
function applyHighlight(root, terms) {
  if (!root) return;
  const sig = terms && terms.length ? terms.join('\u0001') : '';
  const els = root.querySelectorAll('.ev-text, .ev-quote');
  for (let i = 0; i < els.length; i++) {
    const el = els[i];
    if (el.__hsig === sig) continue;
    let raw = hlRaw.get(el);
    if (raw === undefined) { raw = el.textContent || ''; hlRaw.set(el, raw); }
    if (!sig) { if (el.querySelector('mark')) el.textContent = raw; el.__hsig = sig; continue; }
    const parts = highlightParts(raw, terms);
    let any = false;
    for (const p of parts) if (p.h) { any = true; break; }
    if (!any) { if (el.querySelector('mark')) el.textContent = raw; el.__hsig = sig; continue; }
    const frag = document.createDocumentFragment();
    for (const p of parts) { if (p.h) { const m = document.createElement('mark'); m.textContent = p.t; frag.appendChild(m); } else if (p.t) frag.appendChild(document.createTextNode(p.t)); }
    el.textContent = '';
    el.appendChild(frag);
    el.__hsig = sig;
  }
}

const EventRow = memo(function EventRow({ e }) {
  const kind = String(e.kind || 'event');
  const info = eventInfo(e);
  const isMsg = kind === 'message' || kind === 'outbound';
  const segs = eventSegments(e);
  const conv = eventConversationLabel(e);
  const plat = eventPlatformLabel(e.platform);
  let body;
  if (isMsg) {
    const outbound = kind === 'outbound';
    const sender = outbound ? (e.user_name || e.feature || '知微') : (e.user_name || e.user_id || '未知成员');
    const showId = !outbound && e.user_name && e.user_id && e.user_name !== e.user_id;
    const mid = e.message_id ? String(e.message_id) : '';
    const text = cleanEventText(e.text);
    body = h(Fragment, null,
      h('div', { class: 'ev-who' }, h('b', null, sender), showId ? h('span', { class: 'ev-id mono' }, e.user_id) : null, mid ? h('span', { class: 'ev-msgid mono', title: '消息 ID ' + mid }, '#' + mid.slice(-8)) : null),
      text ? h('div', { class: 'ev-text' }, text) : (segs.length ? null : h('div', { class: 'ev-text faint' }, '（无文本内容）')),
      segs.length ? h('div', { class: 'ev-media' }, segs.map((s, i) => h('span', { key: i, class: 'ev-seg' }, h(Icon, { name: s.icon, cls: 'ico-sm' }), s.label + (s.n > 1 ? ' ×' + s.n : '')))) : null
    );
  } else {
    const quote = info.quote && info.quote !== info.title ? cleanEventText(info.quote) : '';
    body = h(Fragment, null,
      h('div', { class: 'ev-text ev-sentence' }, info.title || ''),
      quote ? h('div', { class: 'ev-quote' }, quote) : null,
      info.note ? h('div', { class: 'ev-note' }, info.note) : null
    );
  }
  return h('article', { class: 'ev-row etone-' + info.tone, 'data-event-id': e.id },
    h('span', { class: 'tile tile-sm ev-glyph tone-' + info.tone }, h(Icon, { name: info.icon })),
    h('div', { class: 'ev-main' },
      h('div', { class: 'ev-head' },
        h('span', { class: 'ev-badge tone-' + info.tone }, info.badge),
        h('span', { class: 'ev-conv ellipse' }, conv),
        plat ? h('span', { class: 'ev-plat' }, plat) : null,
        e.feature ? h('span', { class: 'ev-feature' }, e.feature) : null,
        h('time', { class: 'ev-time num' }, eventTime(e.ts))
      ),
      body
    )
  );
}, (a, b) => a.e === b.e);

function EventsPane() {
  const events = useStore((s) => s.logs.events) || [];
  const evQ = useStore((s) => s.logs.evQ);
  const evFilter = useStore((s) => s.logs.evFilter);
  const evGroup = useStore((s) => s.logs.evGroup);
  const evPlatform = useStore((s) => s.logs.evPlatform);
  const evLimit = useStore((s) => s.logs.evLimit);
  const evBusy = useStore((s) => s.logs.evBusy);
  const evErr = useStore((s) => s.logs.evErr);
  const listRef = useRef(null);
  const counts = useMemo(() => {
    const c = { all: events.length, chat: 0, outbound: 0, event: 0 };
    for (const e of events) { const k = eventCategory(e); c[k] = (c[k] || 0) + 1; }
    return c;
  }, [events]);
  const groups = useMemo(() => eventGroupOptions(events).slice(0, 80), [events]);
  const terms = useMemo(() => queryTerms(evQ), [evQ]);
  const filtered = useMemo(() => filterEvents(events, { q: evQ, filter: evFilter, group: evGroup, platform: evPlatform, terms }), [events, evQ, evFilter, evGroup, evPlatform, terms]);
  // 渐进式渲染：筛选变化时先同步挂载首屏 36 行，其余分帧补上，输入永不卡顿
  const cap = Math.min(evLimit, filtered.length);
  const winSig = evQ + '\u0001' + evFilter + '\u0001' + evGroup + '\u0001' + evPlatform;
  const win = useRef({ sig: '', n: EV_CHUNK });
  if (win.current.sig !== winSig) win.current = { sig: winSig, n: EV_CHUNK };
  const [, bump] = useState(0);
  const shownN = Math.min(cap, win.current.n);
  useEffect(() => {
    if (win.current.n >= cap) return undefined;
    const t = setTimeout(() => { win.current.n = Math.min(cap, win.current.n + EV_CHUNK); bump((x) => x + 1); }, 16);
    return () => clearTimeout(t);
  }, [winSig, cap, shownN]);
  const slice = filtered.slice(0, shownN);
  const sliceId = slice.length ? slice[0].id + ':' + slice.length : '';
  useLayoutEffect(() => { applyHighlight(listRef.current, terms); }, [terms, sliceId]);
  const copyAll = async () => {
    const txt = filtered.slice().reverse().map(eventCopyLine).join('\n');
    const ok = await copyText(txt); toast(ok ? '已复制 ' + filtered.length + ' 条消息与事件' : '复制失败', ok ? 'ok' : 'err');
  };
  const exportAll = () => {
    const ok = downloadText('acumen-events-' + stamp() + '.txt', filtered.slice().reverse().map(eventCopyLine).join('\n')); toast(ok ? '已导出 ' + filtered.length + ' 条' : '导出失败', ok ? 'ok' : 'err');
  };
  const types = [['all', '全部', counts.all], ['chat', '聊天消息', counts.chat], ['outbound', '已发出', counts.outbound], ['event', '群事件', counts.event]];
  return h(Fragment, null,
    h('div', { class: 'log-filters' },
      h(SearchBox, { value: evQ, onChange: (v) => patchLogs({ evQ: v }), placeholder: '搜索消息、成员、群名或事件（支持多词）', ariaLabel: '搜索消息与事件' }),
      h('div', { class: 'hscroll ev-type-chips', role: 'tablist', 'aria-label': '事件类型' },
        types.map(([k, label, n]) => h('button', { key: k, type: 'button', role: 'tab', 'aria-selected': evFilter === k ? 'true' : 'false', class: 'chip-btn chip-btn-sm' + (evFilter === k ? ' on' : ''), onClick: () => patchLogs({ evFilter: k, evLimit: 200 }) }, label, h('span', { class: 'n' }, String(n))))
      ),
      h('div', { class: 'log-filter-row' },
        h('div', { class: 'row', role: 'group', 'aria-label': '平台' },
          h('button', { type: 'button', class: 'chip-btn chip-btn-sm' + (!evPlatform ? ' on' : ''), onClick: () => patchLogs({ evPlatform: '' }) }, '全部平台'),
          h('button', { type: 'button', class: 'chip-btn chip-btn-sm' + (evPlatform === 'qq' ? ' on' : ''), onClick: () => patchLogs({ evPlatform: 'qq' }) }, 'QQ'),
          h('button', { type: 'button', class: 'chip-btn chip-btn-sm' + (evPlatform === 'wechat' ? ' on' : ''), onClick: () => patchLogs({ evPlatform: 'wechat' }) }, '微信')
        ),
        h('select', { class: 'select input-sm ev-group-select', value: evGroup, 'aria-label': '按会话筛选', onChange: (e) => patchLogs({ evGroup: e.target.value, evLimit: 200 }) },
          h('option', { value: '' }, '全部会话'), groups.map((g) => h('option', { key: g.key, value: g.key }, g.name + '（' + g.count + '）'))),
        h('span', { class: 'grow' }),
        h('span', { class: 'log-count num' }, '显示 ' + Math.min(slice.length, filtered.length) + ' / ' + filtered.length + ' 条'),
        h(Btn, { variant: 'ghost', size: 'sm', icon: 'copy', onClick: copyAll, disabled: !filtered.length }, '复制'),
        h(Btn, { variant: 'ghost', size: 'sm', icon: 'download', onClick: exportAll, disabled: !filtered.length }, '导出')
      )
    ),
    evErr && !events.length ? h(Alert, { tone: 'err', icon: 'warn' }, evErr) : null,
    evBusy && !events.length ? h(Loading, { text: '正在读取消息与事件…' }) : null,
    !evBusy && !events.length && !evErr ? h('div', { class: 'card' }, h(Empty, { icon: 'chat', title: '还没有消息或群事件', desc: '群里收发消息、成员进群退群、禁言、撤回或机器人改头衔后，会按时间出现在这里；最新消息在最上面。' })) : null,
    events.length && !filtered.length ? h('div', { class: 'card' }, h(Empty, { icon: 'search', title: '没有匹配的消息与事件', desc: '换个关键词，或把类型、会话与平台筛选调回全部。', children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => patchLogs({ evQ: '', evFilter: 'all', evGroup: '', evPlatform: '' }) }, '清空筛选') })) : null,
    slice.length ? h('div', { class: 'card ev-list', ref: listRef },
      slice.map((e) => h(EventRow, { key: e.id, e })),
      filtered.length > slice.length ? h('div', { class: 'ev-more-row' }, h(Btn, { variant: 'tonal', size: 'sm', onClick: () => patchLogs({ evLimit: evLimit + 200 }) }, '显示更早的 ' + Math.min(200, filtered.length - slice.length) + ' 条'), h('span', { class: 'cf-hint' }, '共 ' + filtered.length + ' 条匹配')) : null
    ) : null
  );
}

export function LogsPage() {
  const mode = useStore((s) => s.logs.mode);
  const stream = useStore((s) => (s.logs.mode === 'system' ? s.logs.stream : s.logs.evStream));
  const paused = useStore((s) => (s.logs.mode === 'system' ? s.logs.paused : s.logs.evPaused));
  const away = useStore((s) => (s.logs.mode === 'system' ? s.logs.away : s.logs.evAway));
  const sysN = useStore((s) => (s.logs.entries || []).length);
  const evN = useStore((s) => (s.logs.events || []).length);

  useEffect(() => {
    // 进入页面：按当前模式加载并开启实时流
    if (getS().logs.mode === 'system') { loadSysLogs(false); openSysStream(); closeEvStream(); }
    else { loadEvents(false); openEvStream(); closeSysStream(); }
    let raf = 0;
    const onScroll = () => {
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        const L = getS().logs;
        const y = window.scrollY || 0;
        if (L.mode === 'system') { if (y > 180 && !L.paused) patchLogs({ paused: true, away: 0 }); else if (y < 40 && L.paused) patchLogs({ paused: false, away: 0 }); }
        else { if (y > 180 && !L.evPaused) patchLogs({ evPaused: true, evAway: 0 }); else if (y < 40 && L.evPaused) patchLogs({ evPaused: false, evAway: 0 }); }
      });
    };
    window.addEventListener('scroll', onScroll, { passive: true });
    const fallback = setInterval(() => {
      const L = getS().logs;
      if (document.visibilityState !== 'visible') return;
      if (L.mode === 'system' && !L.stream) loadSysLogs(true);
      if (L.mode === 'events' && !L.evStream) loadEvents(true);
    }, 5000);
    return () => { window.removeEventListener('scroll', onScroll); if (raf) cancelAnimationFrame(raf); clearInterval(fallback); closeLogStreams(); };
  }, []);

  const switchMode = (m) => {
    if (m === mode) return;
    patchLogs({ mode: m });
    if (m === 'system') { closeEvStream(); if (!getS().logs.loadedAt) loadSysLogs(false); openSysStream(); }
    else { closeSysStream(); if (!getS().logs.events.length) loadEvents(false); openEvStream(); }
    try { window.scrollTo(0, 0); } catch (e) {}
  };
  const refresh = () => { if (mode === 'system') loadSysLogs(true); else loadEvents(true); };
  const backToTop = () => {
    try { window.scrollTo({ top: 0, behavior: 'smooth' }); } catch (e) {}
    if (mode === 'system') patchLogs({ paused: false, away: 0 }); else patchLogs({ evPaused: false, evAway: 0 });
  };

  return h('div', { class: 'stack logs-page' },
    h(PageHead, { title: '实时日志', sub: mode === 'system' ? '系统日志最新在上 · SSE 实时推送' : '消息与群事件转成人话，最新在上', actions: h(Fragment, null,
      h(IconBtn, { icon: 'refresh', label: '刷新当前列表', onClick: refresh }),
      h('span', { class: 'live-pill ' + (stream ? 'on' : ''), title: stream ? '实时流已连接' : '实时流断开，正在自动重连并定时补拉' }, h('i', { class: 'dot' + (stream ? ' ok dot-live' : ' warn') }), stream ? '实时推送中' : '重连中…')
    ) }),
    h(Segmented, { block: true, label: '日志类型', value: mode, onChange: switchMode, items: [
      { k: 'system', label: '系统日志', icon: 'terminal', n: sysN || null },
      { k: 'events', label: '消息与事件', icon: 'chat', n: evN || null },
    ] }),
    mode === 'system' ? h(SysPane) : h(EventsPane),
    paused ? h('button', { type: 'button', class: 'log-jump', onClick: backToTop }, h('i', { class: 'dot ok dot-live' }), ahead(mode, away), h(Icon, { name: 'top', cls: 'ico-sm' }), '回到最新') : null
  );
}
function ahead(mode, away) {
  if (!away) return '回到最新';
  return away + (mode === 'system' ? ' 行新日志' : ' 条新消息');
}
