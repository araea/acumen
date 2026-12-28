/* Lumen 基础组件：按钮、标签、开关、分段、搜索框、字段、空态、区块头。 */
import { h, useState, useRef, useEffect, useLayoutEffect } from '../core/runtime.js';
import { Icon } from './icons.js';
import { copyText } from '../core/util.js';
import { toast } from '../core/store.js';

export { Icon };

export function Spinner({ lg }) { return h('span', { class: 'spinner' + (lg ? ' spinner-lg' : ''), role: 'progressbar', 'aria-label': '加载中' }); }

/* 账号头像：有图片时只显示图片，不再叠加首字文本；图片加载失败才回退首字徽章。 */
export function Avatar({ src, name, cls = '', tone = '' }) {
  const key = src || '';
  const [failed, setFailed] = useState('');
  useEffect(() => { setFailed(''); }, [key]);
  const showImg = !!src && failed !== src;
  const initial = Array.from(String(name || '').trim())[0] || '?';
  return h('span', { class: 'avatar ' + (tone ? 'avatar-' + tone + ' ' : '') + cls },
    showImg
      ? h('img', { src, alt: '', loading: 'lazy', decoding: 'async', onError: () => setFailed(src) })
      : h('span', { class: 'avatar-mono' }, initial)
  );
}

export function Btn({ variant = 'tonal', size, icon, iconRight, children, onClick, disabled, busy, title, ariaLabel, cls = '', type = 'button', id, ref, style }) {
  const cl = ['btn', 'btn-' + variant, size === 'sm' ? 'btn-sm' : size === 'lg' ? 'btn-lg' : '', cls].filter(Boolean).join(' ');
  return h('button', { class: cl, type, onClick, disabled: !!disabled || !!busy, title, 'aria-label': ariaLabel, id, ref, style },
    busy ? h(Spinner) : (icon ? h(Icon, { name: icon }) : null),
    children != null && children !== false ? h('span', { class: 'btn-txt' }, children) : null,
    iconRight ? h(Icon, { name: iconRight }) : null
  );
}

export function IconBtn({ icon, label, onClick, on, cls = '', disabled, title, id, ref, expanded, controls, pressed }) {
  return h('button', {
    class: 'icon-btn ' + (on ? 'on ' : '') + cls, type: 'button', onClick, 'aria-label': label, title: title || label,
    disabled: !!disabled, id, ref, 'aria-expanded': expanded, 'aria-controls': controls, 'aria-pressed': pressed,
  }, h(Icon, { name: icon }));
}

export function Chip({ tone, icon, dot, children, cls = '', title }) {
  return h('span', { class: 'chip ' + (tone ? 'chip-' + tone + ' ' : '') + cls, title }, dot ? h('i', { class: 'chip-dot' }) : null, icon ? h(Icon, { name: icon }) : null, children);
}

const DOT_CLS = { ok: 'ok', online: 'ok', warn: 'warn', err: 'err', failed: 'err', info: 'info', accent: 'accent', live: 'ok dot-live' };
export function Dot({ state = 'muted', live }) {
  const cls = live ? 'dot ok dot-live' : 'dot ' + (DOT_CLS[state] || '');
  return h('span', { class: cls, 'aria-hidden': 'true' });
}

export function Switch({ checked, onChange, label, disabled }) {
  return h('button', {
    class: 'switch', type: 'button', role: 'switch', 'aria-checked': checked ? 'true' : 'false', 'aria-label': label, disabled: !!disabled,
    onClick: (e) => { e.stopPropagation(); if (!disabled && onChange) onChange(!checked, e); },
  });
}

/* 分段控件：滑块由 JS 实测定位，布局动画走弹簧缓动。 */
export function Segmented({ items, value, onChange, inline, block, cls = '', label }) {
  const wrapRef = useRef(null);
  const thumbRef = useRef(null);
  const idx = Math.max(0, items.findIndex((it) => it.k === value));
  const pos = () => {
    const box = wrapRef.current, th = thumbRef.current;
    if (!box || !th) return;
    const el = box.querySelectorAll('.seg-item')[idx];
    if (!el) return;
    th.style.width = el.offsetWidth + 'px';
    th.style.transform = 'translateX(' + el.offsetLeft + 'px)';
  };
  useLayoutEffect(pos, [value, items.length]);
  useEffect(() => {
    pos();
    let ro = null;
    if (typeof ResizeObserver !== 'undefined' && wrapRef.current) { ro = new ResizeObserver(pos); ro.observe(wrapRef.current); }
    return () => { if (ro) ro.disconnect(); };
  }, []);
  return h('div', { class: 'seg ' + (inline ? 'seg-inline ' : 'seg-block ') + cls, role: 'tablist', 'aria-label': label, ref: wrapRef },
    h('span', { class: 'seg-thumb', ref: thumbRef, 'aria-hidden': 'true' }),
    items.map((it) => h('button', {
      key: it.k, class: 'seg-item' + (it.k === value ? ' on' : ''), type: 'button', role: 'tab', 'aria-selected': it.k === value ? 'true' : 'false',
      onClick: () => { if (it.k !== value) onChange(it.k); },
    }, it.icon ? h(Icon, { name: it.icon }) : null, it.label != null ? h('span', null, it.label) : null, it.n != null ? h('span', { class: 'n' }, it.n) : null))
  );
}

export function SearchBox({ value, onChange, placeholder, onKeyDown, inputRef, id, autoFocus, ariaLabel, cls = '' }) {
  const ownRef = useRef(null);
  const r = inputRef || ownRef;
  return h('div', { class: 'searchbox ' + cls },
    h(Icon, { name: 'search' }),
    h('input', {
      id, ref: r, class: 'input', type: 'search', value: value || '', placeholder, 'aria-label': ariaLabel || placeholder,
      autocomplete: 'off', enterkeyhint: 'search', onInput: (e) => onChange && onChange(e.target.value), onKeyDown,
      autofocus: autoFocus,
    }),
    value ? h('button', { class: 'sb-clear', type: 'button', 'aria-label': '清空搜索', onClick: () => { if (onChange) onChange(''); if (r && r.current) r.current.focus(); } }, h(Icon, { name: 'close', cls: 'ico-sm' })) : null
  );
}

export function Field({ label, desc, hint, err, children, cls = '', htmlFor }) {
  return h('div', { class: 'field ' + (err ? 'field-err ' : '') + cls },
    label ? h('label', { class: 'field-label', for: htmlFor }, label) : null,
    desc ? h('div', { class: 'field-desc' }, desc) : null,
    children,
    err ? h('div', { class: 'field-msg', role: 'alert' }, err) : (hint ? h('div', { class: 'field-hint' }, hint) : null)
  );
}

export function Empty({ icon = 'spark', title, desc, children }) {
  return h('div', { class: 'empty' },
    icon ? h('span', { class: 'empty-ico' }, h(Icon, { name: icon })) : null,
    title ? h('div', { class: 'empty-title' }, title) : null,
    desc ? h('div', { class: 'empty-desc' }, desc) : null,
    children ? h('div', { class: 'empty-act' }, children) : null
  );
}

export function Alert({ tone = '', icon, children, actions }) {
  return h('div', { class: 'alert ' + (tone ? 'alert-' + tone : ''), role: tone === 'err' ? 'alert' : 'status' },
    icon ? h(Icon, { name: icon }) : null,
    h('div', { class: 'grow' }, children),
    actions ? h('div', { class: 'alert-actions' }, actions) : null
  );
}

export function PageHead({ title, sub, actions }) {
  return h('div', { class: 'page-head' },
    h('div', { class: 'page-head-top' },
      h('h1', { class: 'page-title' }, title),
      actions ? h('div', { class: 'page-head-actions row' }, actions) : null
    ),
    sub ? h('div', { class: 'page-sub' }, sub) : null
  );
}

export function SectionHead({ title, count, action }) {
  return h('div', { class: 'sec-head' },
    h('h2', { class: 'sec-title' }, title, count != null ? h('span', { class: 'sec-count' }, count) : null),
    action || null
  );
}

export function Loading({ text = '正在加载…' }) {
  return h('div', { class: 'loading-row' }, h(Spinner), h('span', null, text));
}

/* 复制按钮：点击后 1.4s 内显示「已复制」对勾。 */
export function CopyBtn({ text, label, cls = '', title = '复制' }) {
  return h(CopyImpl, { text, label, cls, title });
}
function CopyImpl({ text, label, cls, title }) {
  const [ok, setOk] = useState(false);
  return h('button', {
    class: 'btn btn-ghost btn-sm ' + cls, type: 'button', title, 'aria-label': title,
    onClick: async (e) => {
      e.stopPropagation();
      const done = await copyText(typeof text === 'function' ? text() : text);
      if (done) { setOk(true); setTimeout(() => setOk(false), 1400); } else toast('复制失败，请长按手动复制', 'err');
    },
  }, h(Icon, { name: ok ? 'check' : 'copy' }), label ? h('span', null, ok ? '已复制' : label) : null);
}

/* 媒体查询 hook：断点变化时重渲染，让同一页面按视口选用更合适的控件形态。 */
export function useMedia(query) {
  const [match, setMatch] = useState(() => typeof matchMedia === 'function' && matchMedia(query).matches);
  useEffect(() => {
    if (typeof matchMedia !== 'function') return;
    const mq = matchMedia(query); const on = () => setMatch(mq.matches);
    if (mq.addEventListener) mq.addEventListener('change', on); else if (mq.addListener) mq.addListener(on);
    return () => { if (mq.removeEventListener) mq.removeEventListener('change', on); else if (mq.removeListener) mq.removeListener(on); };
  }, [query]);
  return match;
}

export function Code({ children, cls = '' }) { return h('code', { class: 'code-inline ' + cls }, children); }

/* 通用键值对行（关于/诊断信息） */
export function KV({ k, children, mono }) {
  return h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, k), h('span', { class: 'kv-v' + (mono ? ' mono' : '') }, children));
}
