/* 知微 Lumen 运行时：极简虚拟 DOM + hooks + 微任务批处理。
   设计目标：零依赖、keyed 复用、局部重渲染（组件级 setState / useStore 订阅）、
   事件处理按元素复用 dispatcher，整棵树一次提交。 */

export const Fragment = Symbol('fragment');
const SVG_NS = 'http://www.w3.org/2000/svg';
const ATTR_ALIAS = { className: 'class', htmlFor: 'for', readOnly: 'readonly', tabIndex: 'tabindex' };

/* ---------- VNode ---------- */
/* 已挂载过的 vnode 是一个有主的 DOM 描述（每个 vnode 只能位于一棵树的一个位置）。
   函数组件重渲染时会把自己 props.children 里的 vnode 原样放进新树——如果直接复用旧对象，
   patchVnode(old, new) 会遇到 old === new：旧对象被标 dead，下一轮被当成“新建”再插入一份，
   DOM 节点便成倍重复（复制按钮的文字越点越长）。遇到已挂载对象时克隆一个未挂载的壳，
   让新旧两棵树各自持有独立节点。 */
function remount(k) {
  const nv = { __v: true, t: k.t, p: k.p, c: null, k: k.k, d: null, e: null, x: null, i: null, dead: false };
  if (k.c) {
    const c = new Array(k.c.length);
    for (let i = 0; i < k.c.length; i++) {
      const ch = k.c[i];
      c[i] = (ch && typeof ch === 'object' && ch.t !== undefined && (ch.d != null || ch.x != null || ch.dead)) ? remount(ch) : ch;
    }
    nv.c = c;
    if (k.p && k.p.children === k.c) nv.p = Object.assign({}, k.p, { children: c });
  }
  return nv;
}
function adopt(k) { return (k.d != null || k.x != null || k.dead) ? remount(k) : k; }
function normKids(arr, out) {
  for (let i = 0; i < arr.length; i++) {
    const k = arr[i];
    if (k == null || k === false || k === true) continue;
    if (Array.isArray(k)) { normKids(k, out); continue; }
    if (typeof k === 'string' || typeof k === 'number') { out.push({ t: '#text', p: String(k), c: null, k: null }); continue; }
    if (k && k.t !== undefined) { out.push(adopt(k)); continue; }
    out.push({ t: '#text', p: String(k), c: null, k: null });
  }
}

export function h(t, p, ...kids) {
  const props = p && typeof p === 'object' && !Array.isArray(p) && p.__v !== true ? p : null;
  const rest = props ? kids : [p, ...kids];
  const key = props && props.key != null ? String(props.key) : null;
  const pp = {};
  if (props) for (const k in props) if (k !== 'key') pp[k] = props[k];
  const c = [];
  if (rest.length) normKids(rest, c);
  else if (pp.children !== undefined) normKids(Array.isArray(pp.children) ? pp.children : [pp.children], c);
  if (t !== '#text') pp.children = c;
  return { __v: true, t, p: pp, c: t === '#text' ? null : c, k: key, d: null, e: null, x: null, i: null, dead: false };
}

/* ---------- 调度 ---------- */
const dirty = new Set();
let scheduled = false;
let flushing = false;
let currentInst = null;
let effects = [];
let flushingEffects = false;

function schedule(inst) {
  if (inst.disposed || inst.dirty) return;
  inst.dirty = true;
  dirty.add(inst);
  if (!scheduled) {
    scheduled = true;
    if (typeof queueMicrotask === 'function') queueMicrotask(flush);
    else Promise.resolve().then(flush);
  }
}

function flush() {
  scheduled = false;
  if (flushing) return;
  flushing = true;
  try {
    let guard = 0;
    while (dirty.size && guard++ < 50) {
      const list = Array.from(dirty);
      dirty.clear();
      for (let i = 0; i < list.length; i++) {
        const inst = list[i];
        if (inst.disposed || !inst.dirty) continue;
        inst.dirty = false;
        rerenderInst(inst);
      }
      runEffects();
    }
  } finally {
    flushing = false;
  }
  scheduleEffects();
}

function scheduleEffects() {
  if (flushingEffects || !effects.length) return;
  flushingEffects = true;
  const run = () => {
    flushingEffects = false;
    runEffects();
    if (effects.length) scheduleEffects();
  };
  if (typeof queueMicrotask === 'function') queueMicrotask(run); else Promise.resolve().then(run);
}

function runEffects() {
  if (!effects.length) return;
  const list = effects; effects = [];
  for (let i = 0; i < list.length; i++) {
    const job = list[i];
    if (job.inst.disposed) continue;
    if (typeof job.cleanup === 'function') { try { job.cleanup(); } catch (e) { report(e); } }
    job.cleanup = null;
    try { const c = job.fn(); if (typeof c === 'function') job.cleanup = c; } catch (e) { report(e); }
    job.hook.cleanup = job.cleanup;
  }
}
function report(e) { if (typeof console !== 'undefined') console.error(e); }
function setRef(ref, el) {
  if (typeof ref === 'function') { try { ref(el); } catch (e) { report(e); } }
  else if (ref && typeof ref === 'object') { try { ref.current = el; } catch (e) { report(e); } }
}

/* ---------- Hooks ---------- */
export function useState(init) {
  const inst = currentInst, i = inst.hc++;
  if (i >= inst.hooks.length) {
    inst.hooks.push(typeof init === 'function' ? init() : init);
    inst.setters[i] = (val) => {
      const cur = inst.hooks[i];
      const nv = typeof val === 'function' ? val(cur) : val;
      if (!Object.is(nv, cur)) { inst.hooks[i] = nv; schedule(inst); }
    };
  }
  return [inst.hooks[i], inst.setters[i]];
}

export function useRef(init) {
  const inst = currentInst, i = inst.hc++;
  if (i >= inst.hooks.length) inst.hooks.push({ current: init });
  return inst.hooks[i];
}

export function useMemo(fn, deps) {
  const inst = currentInst, i = inst.hc++;
  const prev = inst.hooks[i];
  if (prev && depsSame(prev.deps, deps)) return prev.val;
  const val = fn();
  inst.hooks[i] = { val, deps };
  return val;
}

export function useCallback(fn, deps) { return useMemo(() => fn, deps); }

export function useEffect(fn, deps) {
  const inst = currentInst, i = inst.hc++;
  const prev = inst.hooks[i];
  const changed = !prev || !deps || !depsSame(prev.deps, deps);
  if (!prev) inst.hooks[i] = { deps, cleanup: null };
  else if (changed) { prev.deps = deps; if (typeof prev.cleanup === 'function') { const c = prev.cleanup; prev.cleanup = null; queueMicrotask(() => { if (!inst.disposed) try { c(); } catch (e) { report(e); } }); } }
  if (changed) effects.push({ inst, hook: inst.hooks[i], fn, cleanup: null });
}

export function useLayoutEffect(fn, deps) { useEffect(fn, deps); }

function depsSame(a, b) {
  if (!a || !b || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (!Object.is(a[i], b[i])) return false;
  return true;
}

/* ---------- DOM 属性 ---------- */
function setStyle(el, next, prev) {
  if (typeof next === 'string') { if (next !== prev) el.style.cssText = next; return; }
  const n = next || {}, p = prev && typeof prev === 'object' ? prev : {};
  for (const k in p) if (!(k in n)) {
    if (k.charCodeAt(0) === 45) el.style.removeProperty(k); else el.style[k] = '';
  }
  for (const k in n) {
    const v = n[k];
    if (v === p[k]) continue;
    if (k.charCodeAt(0) === 45) el.style.setProperty(k, v == null ? '' : String(v));
    else el.style[k] = v == null ? '' : v;
  }
}

function setProp(el, key, val, old, svg) {
  if (key === 'ref' || key === 'key' || key === 'children') return;
  if (key.charCodeAt(0) === 111 && key.charCodeAt(1) === 110 && key.length > 2 && key !== 'on') {
    // 事件：onClick / onInput / onKeyDown …
    const type = key.slice(2).toLowerCase();
    const store = el.__h || (el.__h = {});
    if (!(type in store)) {
      el.addEventListener(type, (ev) => { const fn = el.__h && el.__h[type]; if (fn) fn(ev); });
    }
    store[type] = typeof val === 'function' ? val : null;
    return;
  }
  if (key === 'class' || key === 'className') { const v = val == null ? '' : String(val); if (el.getAttribute('class') !== v) el.setAttribute('class', v); return; }
  if (key === 'style') { setStyle(el, val, old); return; }
  if (key === 'value') {
    if (val !== old) { const s = val == null ? '' : String(val); if (el.value !== s) el.value = s; }
    return;
  }
  if (key === 'checked' || key === 'disabled' || key === 'hidden' || key === 'selected' || key === 'multiple' || key === 'open' || key === 'readOnly' || key === 'indeterminate' || key === 'autofocus') {
    const v = !!val; if (el[key] !== v) el[key] = v; if (key === 'hidden') { if (v) el.setAttribute('hidden', ''); else el.removeAttribute('hidden'); } return;
  }
  if (key === 'tabIndex') { if (el.tabIndex !== Number(val)) el.tabIndex = Number(val); return; }
  if (key === 'dataset') {
    const n = val || {}, p = old || {};
    for (const k in p) if (!(k in n)) delete el.dataset[k];
    for (const k in n) if (n[k] !== p[k]) el.dataset[k] = n[k] == null ? '' : String(n[k]);
    return;
  }
  const name = ATTR_ALIAS[key] || key;
  if (val == null || val === false) {
    if (old != null && old !== false) el.removeAttribute(name);
    return;
  }
  if (val === true) { if (el.getAttribute(name) !== '') el.setAttribute(name, ''); return; }
  const s = String(val);
  if (el.getAttribute(name) !== s) el.setAttribute(name, s);
}

function patchProps(el, op, np, svg) {
  for (const k in op) {
    if (k === 'ref' || k === 'key' || k === 'children') continue;
    if (!(k in np)) {
      if (k.charCodeAt(0) === 111 && k.charCodeAt(1) === 110 && k.length > 2 && k !== 'on') { const store = el.__h; if (store) store[k.slice(2).toLowerCase()] = null; }
      else setProp(el, k, null, op[k], svg);
    }
  }
  for (const k in np) {
    if (k === 'ref' || k === 'key' || k === 'children') continue;
    const nv = np[k], ov = op[k];
    if (k.charCodeAt(0) === 111 && k.charCodeAt(1) === 110 && k.length > 2) { setProp(el, k, nv, ov, svg); continue; }
    if (nv === ov) continue;
    if (k === 'style' || k === 'dataset') { setStyle(el, nv, ov); continue; }
    setProp(el, k, nv, ov, svg);
  }
  if (op.ref !== np.ref) {
    setRef(op.ref, null);
    setRef(np.ref, el);
  }
}

/* ---------- DOM 创建 / 修补 ---------- */
function createInto(parent, v, before, svg) {
  const t = v.t;
  if (t === '#text') { const n = document.createTextNode(v.p); parent.insertBefore(n, before); v.d = n; return v; }
  if (t === '#empty') { const n = document.createTextNode(''); parent.insertBefore(n, before); v.d = n; return v; }
  if (t === Fragment) {
    const s = document.createTextNode(''); const e = document.createTextNode('');
    parent.insertBefore(s, before); parent.insertBefore(e, before);
    v.d = s; v.e = e;
    for (let i = 0; i < v.c.length; i++) createInto(parent, v.c[i], v.e, svg);
    return v;
  }
  if (typeof t === 'function') {
    const inst = { v, hooks: [], setters: [], hc: 0, dirty: false, disposed: false, update: null, cleanup: null };
    inst.update = () => schedule(inst);
    if (t.__comp) { inst.comp = t.__comp; inst.same = t.__same; }
    v.i = inst;
    const out = renderComp(inst, v);
    v.x = createInto(parent, out, before, svg);
    v.d = v.x.d; v.e = v.x.e;
    return v;
  }
  const isSvg = svg || t === 'svg';
  const el = isSvg ? document.createElementNS(SVG_NS, t) : document.createElement(t);
  v.d = el;
  patchProps(el, {}, v.p, isSvg);
  for (let i = 0; i < v.c.length; i++) createInto(el, v.c[i], null, isSvg);
  if (v.p && (v.p.value !== undefined || v.p.checked !== undefined)) lateProps(el, v.p);
  parent.insertBefore(el, before);
  setRef(v.p.ref, el);
  return v;
}

function lateProps(el, p) {
  if (p.value !== undefined) { const s = p.value == null ? '' : String(p.value); if (el.value !== s) el.value = s; }
  if (p.checked !== undefined) el.checked = !!p.checked;
}

function renderComp(inst, v) {
  const prev = currentInst;
  currentInst = inst;
  inst.hc = 0;
  let out;
  try { out = inst.comp ? inst.comp(v.p) : v.t(v.p); } catch (e) { report(e); out = null; }
  currentInst = prev;
  return normalizeOut(out);
}

function normalizeOut(out) {
  if (out == null || out === false || out === true) return { t: '#empty', p: '', c: null, k: null, d: null, e: null };
  if (Array.isArray(out)) { const c = []; normKids(out, c); return { t: Fragment, p: {}, c, k: null, d: null, e: null }; }
  if (typeof out === 'string' || typeof out === 'number') return { t: '#text', p: String(out), c: null, k: null, d: null, e: null };
  return out;
}

function rerenderInst(inst) {
  const oldV = inst.v;
  if (!oldV || oldV.dead) return;
  const oldX = oldV.x;
  if (!oldX || !oldX.d) return;
  const newX = renderComp(inst, oldV);
  const parent = oldX.d.parentNode || rootContainer;
  if (!parent) return;
  const patched = patchVnode(parent, oldX, newX, isSvgNode(oldX) || false);
  oldV.x = patched;
  oldV.d = patched.d; oldV.e = patched.e;
}

function isSvgNode(v) { return v && v.t === 'svg'; }

function lastNode(v) { return v.e || v.d; }
function nextAfter(v) { const l = lastNode(v); return l ? l.nextSibling : null; }

function unmount(v) {
  if (!v || v.dead) return;
  v.dead = true;
  if (typeof v.t === 'function') {
    const inst = v.i;
    if (inst) {
      inst.disposed = true; inst.dirty = false; dirty.delete(inst);
      const hooks = inst.hooks;
      for (let i = 0; i < hooks.length; i++) { const hk = hooks[i]; if (hk && typeof hk.cleanup === 'function') { try { hk.cleanup(); } catch (e) { report(e); } hk.cleanup = null; } }
    }
    if (v.x) unmount(v.x);
    return;
  }
  if (v.c) for (let i = 0; i < v.c.length; i++) unmount(v.c[i]);
  if (v.t && v.t !== '#text' && v.t !== '#empty' && v.t !== Fragment && typeof v.t === 'string') setRef(v.p.ref, null);
}

function removeRange(v) {
  if (!v || v.dead) return;
  const parent = v.d && v.d.parentNode;
  unmount(v);
  if (!parent) return;
  if (v.e) {
    let n = v.d;
    while (n) { const next = n.nextSibling; parent.removeChild(n); if (n === v.e) break; n = next; }
  } else if (v.d && v.d.parentNode === parent) parent.removeChild(v.d);
}

function placeBefore(parent, v, anchor) {
  const first = v.d, last = v.e || v.d;
  if (!first) return;
  if (anchor ? last.nextSibling === anchor : last.nextSibling === null) return;
  if (!v.e) { if (first.parentNode === parent) parent.insertBefore(first, anchor); return; }
  let n = first;
  while (n) {
    if (n === anchor) break;
    const next = n === last ? null : n.nextSibling;
    parent.insertBefore(n, anchor);
    if (!next) break;
    n = next;
  }
}

function patchVnode(parent, oldV, newV, svg) {
  if (oldV && !oldV.dead && oldV.t === newV.t && oldV.k === newV.k) {
    const t = newV.t;
    if (t === '#text') {
      if (oldV.p !== newV.p) oldV.d.nodeValue = newV.p;
      newV.d = oldV.d; oldV.dead = true;
      return newV;
    }
    if (t === '#empty') { newV.d = oldV.d; oldV.dead = true; return newV; }
    if (t === Fragment) {
      newV.d = oldV.d; newV.e = oldV.e;
      diffChildren(parent, oldV.c, newV.c, svg, newV.e);
      oldV.dead = true;
      return newV;
    }
    if (typeof t === 'function') {
      const inst = oldV.i;
      newV.i = inst; inst.v = newV;
      if (inst.comp && inst.same && inst.same(oldV.p, newV.p)) {
        newV.x = oldV.x; newV.d = oldV.x.d; newV.e = oldV.x.e; oldV.dead = true;
        return newV;
      }
      const out = renderComp(inst, newV);
      newV.x = patchVnode(parent, oldV.x, out, svg);
      newV.d = newV.x.d; newV.e = newV.x.e;
      oldV.dead = true;
      return newV;
    }
    // 元素
    const el = oldV.d;
    newV.d = el;
    patchProps(el, oldV.p, newV.p, svg);
    diffChildren(el, oldV.c, newV.c, svg || t === 'svg', null);
    if (newV.p.value !== undefined || newV.p.checked !== undefined) lateProps(el, newV.p);
    oldV.dead = true;
    return newV;
  }
  // 新建替换
  const next = oldV ? nextAfter(oldV) : null;
  if (oldV) removeRange(oldV);
  return createInto(parent, newV, next, svg);
}

function diffChildren(parent, oldCh, newCh, svg, endAnchor) {
  const oldLen = oldCh.length, newLen = newCh.length;
  if (!newLen && !oldLen) return;
  // 快速路径：同位置同类型且无 key 变化
  if (oldLen === newLen && !oldCh.__keyed && !newCh.__keyed && sameShape(oldCh, newCh)) {
    for (let i = 0; i < newLen; i++) newCh[i] = patchVnode(parent, oldCh[i], newCh[i], svg);
    return;
  }
  let oldByKey = null, oldUnkeyed = null;
  for (let i = 0; i < oldLen; i++) {
    const o = oldCh[i];
    if (o.k != null) { (oldByKey || (oldByKey = new Map())).set(o.k, o); }
    else (oldUnkeyed || (oldUnkeyed = [])).push(o);
  }
  const used = oldLen ? new Set() : null;
  const out = new Array(newLen);
  let ui = 0;
  for (let i = 0; i < newLen; i++) {
    const nv = newCh[i];
    let ov = null;
    if (oldLen) {
      if (nv.k != null) {
        const cand = oldByKey && oldByKey.get(nv.k);
        if (cand && !used.has(cand)) { ov = cand; used.add(cand); }
      } else if (oldUnkeyed) {
        for (let j = ui; j < oldUnkeyed.length; j++) {
          const cand = oldUnkeyed[j];
          if (used.has(cand)) continue;
          if (cand.t === nv.t) { ov = cand; used.add(cand); ui = j + 1; }
          else ui = j;
          break;
        }
      }
    }
    out[i] = ov ? patchVnode(parent, ov, nv, svg) : createInto(parent, nv, null, svg);
  }
  if (oldLen) for (let i = 0; i < oldLen; i++) if (!used.has(oldCh[i])) removeRange(oldCh[i]);
  // 倒序摆放，确保顺序正确
  let anchor = endAnchor || null;
  for (let i = newLen - 1; i >= 0; i--) {
    const nv = out[i];
    placeBefore(parent, nv, anchor);
    anchor = nv.d;
  }
  for (let i = 0; i < newLen; i++) newCh[i] = out[i];
}

function sameShape(a, b) {
  if (a.__keyed || b.__keyed) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i].t !== b[i].t) return false;
    if (a[i].k != null || b[i].k != null) return false;
  }
  return true;
}

/* 标记含 keyed 子节点的数组，跳过快速路径 */
export function keyed(arr) { if (Array.isArray(arr)) arr.__keyed = true; return arr; }

let rootContainer = null;

export function render(vnode, container) {
  rootContainer = container;
  const prev = container.__v;
  if (!prev) {
    container.textContent = '';
    container.__v = createInto(container, vnode, null, false);
  } else {
    container.__v = patchVnode(container, prev, vnode, false);
  }
  runEffects();
  return container.__v;
}

/* 将 vnode 作为占位挂载（用于测试/调试） */

export function createStore(initial) {
  let state = initial;
  const subs = new Set();
  return {
    get: () => state,
    set(patch) {
      const next = typeof patch === 'function' ? patch(state) : { ...state, ...patch };
      if (next === state) return;
      state = next;
      subs.forEach((fn) => { try { fn(); } catch (e) { report(e); } });
    },
    subscribe(fn) { subs.add(fn); return () => subs.delete(fn); },
    size: () => subs.size,
  };
}

/* 组件记忆化：memo(Comp, same(prevProps, nextProps)) */
export function memo(Comp, same) {
  function Memo(props) { return Comp(props); }
  Memo.__comp = Comp;
  Memo.__same = same;
  return Memo;
}
