/* 浮层宿主：确认框、Toast、灯箱。 */
import { h, useState, useRef, useEffect } from '../core/runtime.js';
import { useStore, settleConfirm, dismissToast, setS } from '../core/store.js';
import { Icon } from './icons.js';
import { Btn } from './primitives.js';

/* 把键盘焦点锁在容器内（Tab 循环），用于 dialog / picker / palette。 */
export function trapFocus(container, e) {
  if (!container || e.key !== 'Tab') return;
  const list = Array.from(container.querySelectorAll('button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])')).filter((el) => el.offsetParent !== null || el === document.activeElement);
  if (!list.length) { e.preventDefault(); return; }
  const first = list[0], last = list[list.length - 1];
  if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
  else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
}

export function ConfirmHost() {
  const c = useStore((s) => s.confirm);
  const boxRef = useRef(null);
  const okRef = useRef(null);
  const cancelRef = useRef(null);
  useEffect(() => {
    if (!c) return;
    const returnFocus = document.activeElement;
    const t = setTimeout(() => {
      const target = (c.danger ? cancelRef.current : okRef.current) || okRef.current;
      if (target) try { target.focus(); } catch (e) {}
    }, 30);
    const onKey = (e) => {
      if (e.key === 'Escape') { e.preventDefault(); settleConfirm(false); }
      else if (e.key === 'Tab') trapFocus(boxRef.current, e);
    };
    document.addEventListener('keydown', onKey, true);
    return () => {
      clearTimeout(t);
      document.removeEventListener('keydown', onKey, true);
      if (returnFocus && returnFocus.isConnected && typeof returnFocus.focus === 'function') {
        try { returnFocus.focus({ preventScroll: true }); } catch (e) { try { returnFocus.focus(); } catch (e2) {} }
      }
    };
  }, [!!c]);
  if (!c) return null;
  const confirmValue = c.extraLabel ? 'extra' : true;
  return h('div', null,
    h('div', { class: 'scrim modal-scrim', onClick: () => settleConfirm(false) }),
    h('div', { class: 'dialog', role: 'alertdialog', 'aria-modal': 'true', 'aria-labelledby': 'confirm-title', 'aria-describedby': c.body ? 'confirm-body' : undefined, ref: boxRef },
      h('h2', { class: 'dialog-title', id: 'confirm-title' }, c.title),
      c.body ? h('p', { class: 'dialog-body', id: 'confirm-body' }, c.body) : null,
      c.summary ? h('div', { class: 'confirm-summary' }, c.summary) : null,
      c.extraLabel ? h('div', { class: 'dialog-extra' }, h('span', { class: 'field-label' }, c.extraLabel), h('div', { class: 'confirm-summary' }, c.extraValue)) : null,
      h('div', { class: 'dialog-actions' },
        h('button', { class: 'btn btn-tonal', type: 'button', ref: cancelRef, onClick: () => settleConfirm(false) }, c.cancelLabel),
        h('button', { class: 'btn ' + (c.danger ? 'btn-danger' : 'btn-primary'), type: 'button', ref: okRef, onClick: () => settleConfirm(confirmValue) }, c.confirmLabel)
      )
    )
  );
}

export function ToastHost() {
  const t = useStore((s) => s.toast);
  if (!t) return null;
  const icon = t.tone === 'err' ? 'warn' : t.tone === 'ok' ? 'check' : 'spark';
  return h('div', { class: 'toast ' + (t.tone === 'err' ? 'toast-err' : t.tone === 'ok' ? 'toast-ok' : ''), role: 'status', 'aria-live': 'polite', key: t.id },
    h('svg', { class: 'ico toast-ico', 'aria-hidden': 'true' }, h('use', { href: '#i-' + icon })),
    h('span', { class: 'toast-msg' }, t.msg),
    t.action ? h('button', { class: 'toast-act', type: 'button', onClick: () => { const act = t.action; dismissToast(t.id); try { act.fn && act.fn(); } catch (e) {} } }, t.action.label) : null,
    t.ttl > 0 ? h('span', { class: 'toast-bar', style: { animationDuration: t.ttl + 'ms' }, 'aria-hidden': 'true' }) : null
  );
}

export function LightboxHost() {
  const lb = useStore((s) => s.lightbox);
  useEffect(() => {
    if (!lb) return;
    const onKey = (e) => { if (e.key === 'Escape') setS({ lightbox: null }); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [!!lb]);
  if (!lb) return null;
  return h('div', { class: 'lightbox', role: 'dialog', 'aria-modal': 'true', 'aria-label': '配图预览', onClick: (e) => { if (e.target === e.currentTarget) setS({ lightbox: null }); } },
    h('button', { class: 'lightbox-close', type: 'button', 'aria-label': '关闭预览', onClick: () => setS({ lightbox: null }) }, h(Icon, { name: 'close' })),
    h('img', { src: lb.src, alt: lb.alt || '' }),
    lb.caption ? h('div', { class: 'lightbox-cap' }, lb.caption) : null
  );
}
