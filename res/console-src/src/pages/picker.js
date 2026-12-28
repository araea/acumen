/* 目标选择器：群聊 / 联系人 / 最近会话 + 手动添加，返回规范目标串（red:group:ID 等）。 */
import { h, useState, useRef, useEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast } from '../core/store.js';
import { api } from '../core/api.js';
import { norm, queryTerms, matchAll, debounce } from '../core/util.js';
import { Icon } from '../ui/icons.js';
import { Btn, Segmented, SearchBox, Chip, Spinner, Empty } from '../ui/primitives.js';
import { trapFocus } from '../ui/overlays.js';

const dirCache = new Map(); // key: action|platform -> {at, items}
const CACHE_MS = 120000;

export function openPicker(opts) {
  const sel = (opts.selected || []).slice();
  setS({ picker: { title: opts.title || '挑选目标', sub: opts.sub || '', mode: opts.mode || 'targets', tab: opts.mode === 'friends' ? 'friends' : opts.mode === 'recent' ? 'recent' : 'groups', platform: 'all', q: '', items: null, total: 0, note: '', loading: false, error: '', sel, manualPlat: 'red', manualKind: 'group', manualId: '', seq: 0, onCommit: opts.onCommit, allowManual: opts.allowManual !== false, single: !!opts.single } });
}

export function closePicker() { setS({ picker: null }); }

function platName(p) { return p === 'red' ? 'QQ' : p === 'wechat' ? '微信' : p; }

async function loadDirectory(tab, platform, force) {
  const key = tab + '|' + platform;
  const hit = dirCache.get(key);
  if (!force && hit && Date.now() - hit.at < CACHE_MS) return hit;
  const q = new URLSearchParams({ action: tab, limit: '1000' });
  if (platform && platform !== 'all') q.set('platform', platform);
  const d = await api('/api/directory?' + q.toString());
  const entry = { at: Date.now(), items: (d.items || []).filter((x) => x && x.target), total: d.total_matched || (d.items || []).length, note: d.note || '', failed: d.failed || [] };
  dirCache.set(key, entry);
  return entry;
}

export function PickerHost() {
  const pk = useStore((s) => s.picker);
  return pk ? h(Picker, { pk }) : null;
}

function Picker({ pk }) {
  const boxRef = useRef(null);
  const [localQ, setLocalQ] = useState('');
  useEffect(() => { const t = setTimeout(() => { const el = boxRef.current && boxRef.current.querySelector('input'); if (el) try { el.focus(); } catch (e) {} }, 60); return () => clearTimeout(t); }, []);
  useEffect(() => {
    const onKey = (e) => { if (e.key === 'Escape') { e.preventDefault(); closePicker(); } };
    document.addEventListener('keydown', onKey, true);
    return () => document.removeEventListener('keydown', onKey, true);
  }, []);
  const patch = (p) => setS({ picker: { ...getS().picker, ...p } });
  const key = pk.tab + '|' + pk.platform;
  useEffect(() => {
    let alive = true;
    const seq = (pk.seq || 0) + 1;
    patch({ loading: true, error: '' });
    loadDirectory(pk.tab, pk.platform, false).then((entry) => { if (alive) patch({ items: entry.items, total: entry.total, note: entry.note, loading: false, error: entry.failed && entry.failed.length ? '部分平台读取失败：' + entry.failed.join('；') : '' }); })
      .catch((e) => { if (alive) patch({ loading: false, error: e.message || '读取目录失败' }); });
    return () => { alive = false; };
  }, [pk.tab, pk.platform]);

  const sel = new Set(pk.sel);
  const selList = pk.sel;
  const items = pk.items || [];
  const terms = queryTerms(pk.q);
  const shown = useMemo(() => {
    if (!terms.length) return items.slice(0, 300);
    const out = [];
    for (const it of items) {
      const hay = norm([it.name, it.nick, it.id, it.target, platName(it.platform)].join(' '));
      if (matchAll(hay, terms)) out.push(it);
      if (out.length >= 300) break;
    }
    return out;
  }, [items, pk.q]);
  const toggle = (t) => {
    if (pk.single) { patch({ sel: sel.has(t) ? [] : [t] }); return; }
    const next = sel.has(t) ? pk.sel.filter((x) => x !== t) : [...pk.sel, t];
    patch({ sel: next });
  };
  const addManual = () => {
    const id = String(pk.manualId || '').trim();
    if (!id) return;
    const target = pk.manualPlat + ':' + (pk.manualKind === 'group' ? 'group' : 'private') + ':' + id;
    if (sel.has(target)) { toast('已经在已选列表里', 'default'); return; }
    patch({ sel: [...pk.sel, target], manualId: '' });
  };
  const commit = () => {
    if (!pk.sel.length) return;
    const cb = pk.onCommit;
    closePicker();
    setTimeout(() => { try { cb && cb(pk.sel.slice()); } catch (e) { toast(String(e && e.message || e), 'err'); } }, 10);
  };
  const tabs = [{ k: 'groups', label: '群聊', icon: 'chat' }, { k: 'friends', label: '联系人', icon: 'user' }, { k: 'recent', label: '最近会话', icon: 'history' }];
  const plats = [{ k: 'all', label: '全部' }, { k: 'red', label: 'QQ' }, { k: 'wechat', label: '微信' }];
  return h('div', null,
    h('div', { class: 'scrim modal-scrim', onClick: closePicker }),
    h('section', { class: 'picker', role: 'dialog', 'aria-modal': 'true', 'aria-label': pk.title, ref: boxRef, onKeyDown: (e) => { if (e.key === 'Tab') trapFocus(boxRef.current, e); } },
      h('div', { class: 'picker-head' },
        h('div', { class: 'picker-head-copy' }, h('h2', { class: 'picker-title' }, pk.title), pk.sub ? h('p', { class: 'picker-sub' }, pk.sub) : null),
        h('button', { class: 'icon-btn', type: 'button', 'aria-label': '关闭选择器', onClick: closePicker }, h(Icon, { name: 'close' }))
      ),
      h('div', { class: 'picker-tools' },
        h('div', { class: 'picker-tabs' },
          h(Segmented, { inline: true, items: tabs, value: pk.tab, onChange: (v) => patch({ tab: v }), label: '目录类型' }),
          h('span', { class: 'grow' }),
          h('div', { class: 'row' }, plats.map((p) => h('button', { key: p.k, type: 'button', class: 'chip-btn' + (pk.platform === p.k ? ' on' : ''), onClick: () => patch({ platform: p.k }) }, p.label)))
        ),
        h(SearchBox, { value: pk.q, onChange: (v) => patch({ q: v }), placeholder: '按群名、昵称或 ID 搜索…', ariaLabel: '搜索目标' }),
        selList.length ? h('div', { class: 'sel-chips', 'aria-label': '已选目标' },
          selList.map((t) => h('span', { key: t, class: 'sel-chip mono' },
            h('span', null, t),
            h('button', { type: 'button', 'aria-label': '移除 ' + t, onClick: () => toggle(t) }, h(Icon, { name: 'close' }))
          ))
        ) : null
      ),
      h('div', { class: 'picker-list' },
        pk.error ? h('div', { class: 'alert alert-warn', style: { margin: '6px 6px 10px' } }, h(Icon, { name: 'warn' }), h('div', { class: 'grow' }, pk.error)) : null,
        pk.loading && !items.length ? h('div', { class: 'loading-row' }, h(Spinner), '正在读取目录…') : null,
        !pk.loading && !pk.error && !items.length ? h(Empty, { icon: 'folder', title: '没有可选的' + (pk.tab === 'groups' ? '群聊' : pk.tab === 'friends' ? '联系人' : '最近会话'), desc: pk.note || '请确认账号在线后重试，或在下方手动添加 ID' }) : null,
        shown.map((it) => {
          const on = sel.has(it.target);
          return h('button', { key: it.target, type: 'button', class: 'pick-row' + (on ? ' on' : ''), 'aria-pressed': on ? 'true' : 'false', onClick: () => toggle(it.target) },
            h('span', { class: 'pick-check' }, h(Icon, { name: 'check' })),
            h('span', { class: 'row-main' },
              h('span', { class: 'row-title' }, h('span', null, it.name || it.nick || it.id), h(Chip, { cls: 'chip-xs' }, platName(it.platform))),
              h('span', { class: 'row-sub mono' }, it.target + (it.member_count != null ? ' · ' + it.member_count + ' 人' : ''))
            )
          );
        }),
        !pk.loading && items.length > shown.length ? h('div', { class: 'field-hint', style: { textAlign: 'center', padding: '10px' } }, '已显示 ' + shown.length + ' / ' + items.length + ' 项，输入关键词缩小范围') : null
      ),
      pk.allowManual ? h('div', { class: 'picker-manual' },
        h('span', { class: 'field-hint' }, '手动添加'),
        h('div', { class: 'manual-add' },
          h('select', { class: 'select input-sm', style: { width: '76px' }, 'aria-label': '平台', value: pk.manualPlat, onChange: (e) => patch({ manualPlat: e.target.value }) },
            h('option', { value: 'red' }, 'QQ'), h('option', { value: 'wechat' }, '微信')),
          h('select', { class: 'select input-sm', style: { width: '84px' }, 'aria-label': '类型', value: pk.manualKind, onChange: (e) => patch({ manualKind: e.target.value }) },
            h('option', { value: 'group' }, '群聊'), h('option', { value: 'private' }, '私聊')),
          h('input', { class: 'input input-sm grow mono', type: 'text', placeholder: '群号或用户 ID', 'aria-label': '群号或用户 ID', value: pk.manualId, autocomplete: 'off', onInput: (e) => patch({ manualId: e.target.value }), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); addManual(); } } }),
          h(Btn, { variant: 'tonal', size: 'sm', icon: 'plus', onClick: addManual }, '添加')
        )
      ) : null,
      h('div', { class: 'picker-foot' },
        h('span', { class: 'picker-count' }, '已选 ' + selList.length + ' 项'),
        h(Btn, { variant: 'tonal', onClick: closePicker }, '取消'),
        h(Btn, { variant: 'primary', disabled: !selList.length, onClick: commit }, '添加所选' + (selList.length ? '（' + selList.length + '）' : ''))
      )
    )
  );
}
