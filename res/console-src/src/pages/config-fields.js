/* 配置工作台字段控件：按 schema 渲染 bool / 数字 / 枚举 / 密钥 / 文本 / 模板 / 标签 / 目标 / 规则 / 覆盖表等。
   每个字段独立订阅自己的草稿值（memo 组件），输入只重渲染当前字段。 */
import { h, memo, useState, useRef, useEffect, Fragment } from '../core/runtime.js';
import { getS, setS, useStore, toast } from '../core/store.js';
import { api } from '../core/api.js';
import {
  clone, stable, getPath, setPath, delPath, widgetType, subSchema, fieldLabel, choiceLabel, unitFor, humanDuration,
  templateVars, renderTemplate, evalDeps, effectTag, knownOverride, KNOWN_GROUP_SUBS, platShort, parseTarget, humanizeKey,
} from '../domain/schema.js';
import { connections, connLive, sectionOf, pluginById } from '../core/data.js';
import { Icon } from '../ui/icons.js';
import { Btn, Switch, Chip, CopyBtn } from '../ui/primitives.js';
import { openPicker } from './picker.js';

/* 修改草稿：整体替换 drafts 引用以触发订阅者。 */
export function draftSet(pkgId, feature, path, val, errKey) {
  const S = getS();
  const all = S.drafts || {};
  const pkgD = { ...(all[pkgId] || {}) };
  const cur = clone(pkgD[feature] || {});
  if (val === undefined) delPath(cur, path); else setPath(cur, path, val);
  pkgD[feature] = cur;
  const patch = { drafts: { ...all, [pkgId]: pkgD } };
  if (errKey && S.fieldErrors && S.fieldErrors[errKey]) { const fe = { ...S.fieldErrors }; delete fe[errKey]; patch.fieldErrors = fe; }
  setS(patch);
}

const isSecretKey = (k) => /secret|key|token|cookie|password/i.test(k || '');

/* ---------- 小组件 ---------- */
function LabelRow({ field, path, dirty, canReset, onReset, disabled }) {
  const label = fieldLabel(field);
  const tag = effectTag(field);
  return h('div', { class: 'cf-label-row' },
    h('div', { class: 'cf-label-left' },
      h('span', { class: 'cf-label' }, label, field.required ? h('i', { class: 'cf-req', 'aria-label': '必填' }, '*') : null),
      dirty ? h('span', { class: 'cf-dirty' }, '已修改') : null,
      path.length > 1 ? h('code', { class: 'cf-key' }, String(path[path.length - 1])) : null,
      tag ? h('span', { class: 'cf-effect', title: '修改后需要重启插件进程生效' }, tag) : null
    ),
    canReset && dirty ? h('button', { class: 'cf-reset', type: 'button', onClick: onReset, title: '恢复为默认值' }, '恢复默认') : null
  );
}

function Desc({ text }) {
  if (!text) return null;
  const d = String(text).trim();
  let jIdx = d.indexOf('{"');
  if (jIdx > 12) { const head = d.slice(0, jIdx).replace(/[：:，,；;\s]+$/, ''); if (head.length >= 6) return h('p', { class: 'cf-desc', title: d }, head + '。'); }
  if (d.length > 78 || d.includes('\n')) {
    let head = d.split(/[；;\n。]/)[0].trim();
    if (head.length > 56) head = head.slice(0, 56) + '…';
    return h('details', { class: 'cf-desc-more' }, h('summary', null, h('span', { class: 'cf-desc' }, head), h('span', { class: 'cf-more-link' }, '展开说明')), h('p', null, d));
  }
  return h('p', { class: 'cf-desc' }, d);
}

/* 插入模板变量到输入框光标处 */
function insertAtCursor(el, tok, fallback) {
  if (!el) { fallback(tok); return; }
  const start = typeof el.selectionStart === 'number' ? el.selectionStart : el.value.length;
  const end = typeof el.selectionEnd === 'number' ? el.selectionEnd : el.value.length;
  const next = el.value.slice(0, start) + tok + el.value.slice(end);
  fallback(next);
  try { const pos = start + tok.length; el.focus(); el.setSelectionRange(pos, pos); } catch (e) {}
}

function VarChips({ vars, onInsert }) {
  if (!vars || !vars.length) return null;
  return h('div', { class: 'cf-vars' },
    h('span', { class: 'cf-vars-label' }, '插入变量'),
    vars.map(([tok]) => h('button', { key: tok, type: 'button', class: 'cf-var', onClick: () => onInsert(tok) }, tok))
  );
}
function TplPreview({ text, vars }) {
  if (!vars || !vars.length) return null;
  return h('div', { class: 'cf-preview' }, h('span', { class: 'cf-preview-label' }, '发送效果预览'), h('div', { class: 'cf-preview-body' }, renderTemplate(text || '（输入文案后这里实时预览）', vars)));
}

/* ---------- 各控件 ---------- */
function CtlNumber({ field, value, set, disabled, id }) {
  const unit = unitFor(field);
  const kind = field.kind === 'float' ? 'float' : 'int';
  const human = humanDuration(field, value);
  return h('div', null,
    h('div', { class: 'cf-affix' },
      h('input', {
        id, class: 'input', type: 'number', inputmode: kind === 'int' ? 'numeric' : 'decimal', step: kind === 'float' ? 'any' : '1',
        min: field.min != null ? field.min : undefined, max: field.max != null ? field.max : undefined, value: value == null ? '' : String(value),
        placeholder: field.placeholder || '', disabled, 'aria-label': fieldLabel(field),
        onInput: (e) => { const raw = e.target.value; if (raw === '') { set(field.default != null ? field.default : ''); return; } set(Number(raw)); },
      }),
      unit ? h('span', { class: 'cf-unit' }, unit) : null
    ),
    human ? h('div', { class: 'cf-human' }, human) : null
  );
}

function CtlEnum({ field, value, set, disabled, id }) {
  const choices = field.choices || [];
  if (choices.length > 0 && choices.length <= 6) {
    const idx = Math.max(0, choices.findIndex((c) => String(c) === String(value)));
    return h('div', { class: 'cf-seg', role: 'radiogroup', 'aria-label': fieldLabel(field) },
      choices.map((c) => h('button', { key: String(c), type: 'button', role: 'radio', 'aria-checked': String(c) === String(value) ? 'true' : 'false', class: 'cf-seg-btn' + (String(c) === String(value) ? ' on' : ''), disabled, onClick: () => set(c) }, choiceLabel(field, c)))
    );
  }
  return h('select', { id, class: 'select', value: value == null ? '' : String(value), disabled, 'aria-label': fieldLabel(field), onChange: (e) => { const c = choices.find((x) => String(x) === e.target.value); set(c !== undefined ? c : e.target.value); } },
    choices.map((c) => h('option', { key: String(c), value: String(c), selected: String(c) === String(value) }, choiceLabel(field, c)))
  );
}

function CtlSecret({ field, value, set, disabled, id }) {
  const [show, setShow] = useState(false);
  const isSaved = value === '********';
  const shown = isSaved ? '' : (value == null ? '' : String(value));
  return h('div', { class: 'cf-secret' },
    h('div', { class: 'cf-secret-row' },
      h('div', { class: 'cf-affix cf-affix-btn' },
        h('input', {
          id, class: 'input', type: show ? 'text' : 'password', autocomplete: 'new-password', value: shown, disabled, 'aria-label': fieldLabel(field),
          placeholder: isSaved ? '已保存（••••••••），输入新值可覆盖' : (field.placeholder || '输入密钥'),
          onInput: (e) => set(e.target.value),
        }),
        h('button', { type: 'button', class: 'cf-affix-ico', 'aria-label': show ? '隐藏密钥' : '显示密钥', title: show ? '隐藏' : '显示', onClick: () => setShow(!show) }, h(Icon, { name: show ? 'eye-off' : 'eye', cls: 'ico-sm' }))
      ),
      isSaved ? h(Btn, { variant: 'outline', size: 'sm', onClick: () => set('') }, '清除已存密钥') : null
    ),
    isSaved ? h('div', { class: 'cf-hint' }, '密钥已保存在本机；留空保存会保持不变，输入新值会覆盖。') : null
  );
}

function CtlString({ field, value, set, disabled, id, feature, multiline }) {
  const str = value == null ? '' : String(value);
  const isUrl = /^https?:\/\//.test(str) || /url$|_url|_base$|api_base|site_url/.test(field.key || '');
  const useArea = multiline || (!isUrl && str.length > 90) || field.kind === 'text';
  const ref = useRef(null);
  const vars = field.kind === 'secret' ? [] : templateVars(field, str, feature);
  return h('div', null,
    useArea
      ? h('textarea', { id, ref, class: 'textarea' + (str.length > 200 ? ' tall' : ''), rows: str.length > 200 ? 4 : 2, value: str, placeholder: field.placeholder || '', disabled, 'aria-label': fieldLabel(field), onInput: (e) => set(e.target.value) })
      : h('input', { id, ref, class: 'input', type: isUrl ? 'url' : 'text', inputmode: isUrl ? 'url' : undefined, value: str, placeholder: field.placeholder || '', disabled, 'aria-label': fieldLabel(field), onInput: (e) => set(e.target.value) }),
    vars.length ? h(VarChips, { vars, onInsert: (tok) => insertAtCursor(ref.current, tok, (next) => set(next)) }) : null,
    vars.length ? h(TplPreview, { text: str, vars }) : null
  );
}

function CtlTemplates({ field, value, set, disabled, feature }) {
  const arr = Array.isArray(value) ? value.map(String) : (typeof value === 'string' && value ? [value] : []);
  const refs = useRef([]);
  const vars = templateVars(field, arr[0] || (field.description || ''), feature);
  const jsx = arr.map((text, i) => h('div', { key: 't' + i, class: 'cf-tpl-card' },
    h('div', { class: 'cf-tpl-head' }, h('span', null, '说法 ' + (i + 1)), h('button', { type: 'button', class: 'cf-x', 'aria-label': '删除第 ' + (i + 1) + ' 种说法', title: '删除', disabled, onClick: () => set(arr.filter((_, j) => j !== i)) }, h(Icon, { name: 'close', cls: 'ico-sm' }))),
    h('textarea', { ref: (el) => { refs.current[i] = el; }, class: 'textarea', rows: text.length > 150 ? 3 : 2, value: text, disabled, placeholder: '输入文案，可留空；多种说法随机选一种发送', 'aria-label': '说法 ' + (i + 1), onInput: (e) => { const next = arr.slice(); next[i] = e.target.value; set(next); } })
  ));
  return h('div', { class: 'cf-tpl' },
    arr.length ? jsx : h('div', { class: 'cf-empty-inline' }, '还没有文案；全部留空表示这种情况不发消息。'),
    h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: () => set([...arr, '']) }, '添加一种说法')),
    h(VarChips, { vars, onInsert: (tok) => { let idx = refs.current.findIndex((el) => el === document.activeElement); if (idx < 0) idx = arr.length ? arr.length - 1 : -1; if (idx < 0) { set([tok]); return; } const next = arr.slice(); insertAtCursor(refs.current[idx], tok, (nv) => { next[idx] = nv; }); set(next); } }),
    h(TplPreview, { text: arr[0] || '', vars })
  );
}

function CtlChoiceChips({ field, value, set, disabled }) {
  const arr = Array.isArray(value) ? value.map(String) : [];
  const choices = (field.choices || []).map(String);
  const choiceSet = new Set(choices);
  const selected = new Set(arr.filter((x) => choiceSet.has(x)));
  const allOn = choices.length > 0 && choices.every((c) => selected.has(c));
  const toggle = (c) => set(selected.has(c) ? arr.filter((x) => x !== c) : [...arr.filter((x) => choiceSet.has(x)), c]);
  return h('div', { class: 'cf-choice' },
    h('div', { class: 'cf-choice-head' },
      h('span', { class: 'cf-choice-count' }, '已选 ', h('b', { class: 'num' }, String(selected.size)), ' / ' + choices.length + ' 个平台'),
      h('div', { class: 'cf-choice-actions' },
        h('button', { type: 'button', class: 'cf-choice-act', disabled, onClick: () => set(allOn ? [] : choices.slice()) }, allOn ? '清空' : '全选'),
        selected.size > 0 && !allOn ? h('button', { type: 'button', class: 'cf-choice-act', disabled, onClick: () => set([]) }, '清空') : null
      )
    ),
    h('div', { class: 'cf-choice-grid', role: 'group', 'aria-label': fieldLabel(field) },
      choices.map((c) => {
        const on = selected.has(c);
        return h('button', {
          key: c, type: 'button', role: 'checkbox', 'aria-checked': on ? 'true' : 'false',
          class: 'cf-choice-chip' + (on ? ' on' : ''), disabled, title: choiceLabel(field, c),
          onClick: () => toggle(c),
        },
          h('span', { class: 'cf-choice-mark', 'aria-hidden': 'true' }, on ? h(Icon, { name: 'check', cls: 'ico-sm' }) : null),
          h('span', { class: 'cf-choice-name' }, choiceLabel(field, c))
        );
      })
    )
  );
}

function CtlTags({ field, value, set, disabled, feature, kind }) {
  const arr = Array.isArray(value) ? value.map(String) : [];
  const [text, setText] = useState('');
  const addRaw = (raw) => {
    const parts = String(raw).split(/[\s,，;；\n]+/).map((s) => s.trim()).filter(Boolean);
    if (!parts.length) return;
    const next = arr.slice();
    for (const p of parts) if (!next.includes(p)) next.push(p);
    set(next); setText('');
  };
  const ph = field.placeholder || (kind === 'groups' ? '手动输入群号，可一次多个' : kind === 'users' ? '输入 QQ 号或 wxid_，可一次多个' : kind === 'urls' ? '粘贴链接，回车添加' : '输入内容后回车添加');
  return h('div', { class: 'cf-tags' },
    arr.length ? h('div', { class: 'cf-tag-list' }, arr.map((item, i) => h('span', { key: item, class: 'cf-tag' },
      h('span', { class: 'cf-tag-txt' }, kind === 'groups' ? '群 ' + item : item),
      h('button', { type: 'button', class: 'cf-tag-x', 'aria-label': '移除 ' + item, disabled, onClick: () => set(arr.filter((_, j) => j !== i)) }, h(Icon, { name: 'close', cls: 'ico-sm' }))
    ))) : h('div', { class: 'cf-empty-inline' }, '还没有添加（留空时的含义见说明）'),
    h('div', { class: 'cf-add-row' },
      h('input', { class: 'input', type: 'text', value: text, placeholder: ph, disabled, 'aria-label': fieldLabel(field) + ' 手动添加', onInput: (e) => setText(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); addRaw(text); } } }),
      (kind === 'groups' || kind === 'users') ? h(Btn, { variant: 'tonal', size: 'sm', icon: 'search', disabled, onClick: () => openPicker({ title: kind === 'groups' ? '挑选群聊' : '挑选联系人', sub: '勾选后添加，点击保存生效', mode: kind === 'groups' ? 'groups' : 'friends', selected: arr, onCommit: (vals) => { const next = arr.slice(); for (const v of vals) if (!next.includes(v)) next.push(v); set(next); toast('已添加 ' + (next.length - arr.length) + ' 项，记得保存', 'default'); } }) }, '从列表挑选') : null,
      h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: () => addRaw(text) }, '添加')
    )
  );
}

function CtlTimeList({ field, value, set, disabled }) {
  const arr = Array.isArray(value) ? value.map(String) : [];
  const keepSec = arr.length > 0 && String(arr[0]).split(':').length === 3;
  const [t, setT] = useState('12:00');
  const add = () => {
    if (!t) return;
    const v = keepSec ? (t.length === 5 ? t + ':00' : t) : t.slice(0, 5);
    if (arr.includes(v)) { toast('这个时间点已经添加过了', 'default'); return; }
    set([...arr, v].sort());
  };
  return h('div', { class: 'cf-tags' },
    arr.length ? h('div', { class: 'cf-tag-list' }, arr.map((item, i) => h('span', { key: item, class: 'cf-tag' }, h('span', { class: 'cf-tag-txt num' }, item), h('button', { type: 'button', class: 'cf-tag-x', 'aria-label': '删除时间 ' + item, disabled, onClick: () => set(arr.filter((_, j) => j !== i)) }, h(Icon, { name: 'close', cls: 'ico-sm' }))))) : h('div', { class: 'cf-empty-inline' }, '还没有添加时间点'),
    h('div', { class: 'cf-add-row' },
      h('input', { class: 'input', type: 'time', step: keepSec ? '1' : '60', value: t, disabled, 'aria-label': '选择时间', onInput: (e) => setT(e.target.value) }),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: add }, '添加时间')
    )
  );
}

/* 目标列表（防撤回去处等） */
const VALID_CACHE = new Map();
function CtlTargets({ pkgId, feature, field, value, set, disabled }) {
  const data = useStore((s) => s.data);
  const arr = Array.isArray(value) ? value : [];
  const draft = useStore((s) => (s.drafts[pkgId] && s.drafts[pkgId][feature]) || {}, (a, b) => a === b);
  const [text, setText] = useState('');
  const [checking, setChecking] = useState(false);
  const [, bump] = useState(0);
  const dplat = (draft && draft.platform) || 'red';
  const conns = connections(data);
  const selfTargets = [];
  for (const c of conns) {
    if (!connLive(c) || !c.self_id) continue;
    const wx = c.platform === 'wechat' || c.platform === 'wx';
    const target = wx ? 'wechat:private:filehelper' : 'red:private:' + c.self_id;
    if (arr.some((x) => String(x).includes(target) || (!wx && String(x) === 'private:' + c.self_id))) continue;
    selfTargets.push({ target, label: wx ? '微信文件传输助手' : '我自己的 QQ 私聊' });
  }
  const add = (raw) => {
    const parts = String(raw).split(/[\s,，;；\n]+/).map((s) => s.trim()).filter(Boolean);
    if (!parts.length) return;
    const next = arr.slice();
    for (const p of parts) { const t = parseTarget(p, dplat); const key = t ? t.norm : p; if (!next.some((x) => { const tx = parseTarget(x, dplat); return (tx ? tx.norm : x) === key; })) next.push(p); }
    set(next); setText('');
  };
  const validate = async () => {
    if (!arr.length || checking) return;
    setChecking(true);
    try {
      const r = await api('/api/targets/validate', { method: 'POST', body: { targets: arr.slice(0, 20).map((x) => String(x)) } });
      for (const item of r.results || []) {
        const t = parseTarget(item.input || '', dplat);
        const key = t ? t.norm : item.input;
        if (key) VALID_CACHE.set(key, { ok: !!item.ok, reachable: !!item.reachable, reason: item.reason || '', self: !!item.is_self, label: item.name || '' });
      }
      bump((n) => n + 1);
      const okN = (r.results || []).filter((x) => x.ok).length;
      toast('检测完成：' + okN + ' / ' + (r.results || []).length + ' 个可达', okN === (r.results || []).length ? 'ok' : 'default');
    } catch (e) { toast('检测失败：' + (e.message || e), 'err'); }
    finally { setChecking(false); }
  };
  return h('div', { class: 'cf-targets' },
    arr.length ? h('div', { class: 'cf-target-list' }, arr.map((item, i) => {
      const raw = typeof item === 'string' ? item : ((item && (item.target || item.id)) || JSON.stringify(item));
      const t = parseTarget(raw, dplat);
      const key = t ? t.norm : raw;
      const st = VALID_CACHE.get(key);
      return h('div', { key: raw + i, class: 'cf-target' },
        h('span', { class: 'cf-kind ' + (t && t.kind === 'private' ? 'is-p' : 'is-g') }, t && t.kind === 'private' ? '私' : '群'),
        h('span', { class: 'row-main' },
          h('span', { class: 'cf-target-title' }, (st && st.label) || t ? (t ? (platShort(t.platform) + (t.kind === 'private' ? ' 私聊 ' : ' 群 ') + t.peer) : String(raw)) : String(raw), t && t.login ? h('span', { class: 'cf-key' }, '账号 ' + t.login) : null),
          h('span', { class: 'cf-target-sub mono' }, t ? t.norm : raw),
          st ? h('span', { class: 'cf-target-st ' + (st.reachable || st.ok ? 'ok' : 'bad') }, st.ok ? (st.self ? '可达 · 你自己' : '可达') : ('不可达' + (st.reason ? '：' + st.reason : ''))) : null
        ),
        h('button', { type: 'button', class: 'cf-x', 'aria-label': '移除这个目标', disabled, onClick: () => set(arr.filter((_, j) => j !== i)) }, h(Icon, { name: 'close', cls: 'ico-sm' }))
      );
    })) : h('div', { class: 'cf-empty-inline' }, '尚未指定去处。留空时按下方说明处理。'),
    h('div', { class: 'cf-add-row' },
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'search', disabled, onClick: () => openPicker({ title: '挑选转存去处', sub: '可跨平台挑选群聊或联系人', mode: 'targets', selected: arr.map(String), onCommit: (vals) => { const next = arr.slice(); let added = 0; for (const v of vals) { const tv = parseTarget(v, dplat); if (!next.some((x) => { const tx = parseTarget(x, dplat); return (tx ? tx.norm : x) === (tv ? tv.norm : v); })) { next.push(v); added++; } } set(next); toast(added ? '已添加 ' + added + ' 项，点击保存后生效' : '这些目标已经在列表里', added ? 'default' : 'default'); } }) }, '挑群 / 挑人添加'),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'shield', busy: checking, disabled, onClick: validate }, '检测可达性'),
      selfTargets.map((s) => h(Btn, { key: s.target, variant: 'outline', size: 'sm', icon: 'plus', disabled, title: s.target, onClick: () => add(s.target) }, s.label))
    ),
    h('div', { class: 'cf-add-row' },
      h('input', { class: 'input', type: 'text', value: text, placeholder: '也可手动输入：群号、private:QQ号 或微信 wxid_', disabled, 'aria-label': '手动添加推送目标', onInput: (e) => setText(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); add(text); } } }),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: () => add(text) }, '添加')
    )
  );
}

function CtlRules({ pkgId, feature, value, set, disabled }) {
  const draft = useStore((s) => (s.drafts[pkgId] && s.drafts[pkgId][feature]) || {}, (a, b) => a === b);
  const arr = Array.isArray(value) ? value : [];
  const defAct = draft.default_action || 'remind';
  const defMin = Math.max(1, Math.round(Number(draft.mute_seconds || 600) / 60));
  const actions = [['remind', '仅提醒'], ['recall', '撤回消息'], ['mute', '禁言'], ['recall_mute', '撤回并禁言']];
  const setAt = (idx, k, v) => {
    const next = arr.slice();
    const raw = next[idx];
    const o = typeof raw === 'string' ? { match: raw } : { ...(raw || {}) };
    if (v === '' || v === undefined || v === null) delete o[k]; else o[k] = v;
    if (o.match && o.keyword) delete o.keyword;
    next[idx] = o; set(next);
  };
  return h('div', { class: 'cf-rules' },
    h('div', { class: 'cf-hint' }, '共 ' + arr.length + ' 条规则，按顺序首次命中生效；动作为禁言时未填时长会使用「默认禁言时长」。'),
    arr.map((raw, idx) => {
      const r = typeof raw === 'string' ? { match: raw } : (raw || {});
      const kw = r.match || r.keyword || '';
      const act = r.action || defAct;
      const showMin = act === 'mute' || act === 'recall_mute';
      return h('div', { key: 'r' + idx, class: 'cf-rule' },
        h('div', { class: 'cf-rule-top' },
          h('input', { class: 'input', type: 'text', value: kw, disabled, placeholder: '关键词或违禁短语', 'aria-label': '第 ' + (idx + 1) + ' 条规则的关键词', onInput: (e) => setAt(idx, 'match', e.target.value) }),
          h('button', { type: 'button', class: 'cf-x', 'aria-label': '删除这条规则', title: '删除规则', disabled, onClick: () => set(arr.filter((_, j) => j !== idx)) }, h(Icon, { name: 'trash', cls: 'ico-sm' }))
        ),
        h('div', { class: 'cf-rule-grid' },
          h('label', { class: 'cf-mini' }, h('span', null, '处理动作'), h('select', { class: 'select input-sm', value: act, disabled, 'aria-label': '处理动作', onChange: (e) => setAt(idx, 'action', e.target.value) }, actions.map(([v, l]) => h('option', { key: v, value: v }, l)))),
          showMin ? h('label', { class: 'cf-mini' }, h('span', null, '禁言时长（分钟）'), h('input', { class: 'input input-sm', type: 'number', min: '1', max: '43200', step: '1', value: r.minutes != null ? String(r.minutes) : String(defMin), disabled, 'aria-label': '禁言分钟数', onInput: (e) => setAt(idx, 'minutes', e.target.value === '' ? undefined : Number(e.target.value)) })) : null
        ),
        h('label', { class: 'cf-mini' }, h('span', null, '自定义提示语（可留空）'), h('input', { class: 'input input-sm', type: 'text', value: r.message || '', disabled, placeholder: '命中后发给群友看的提示，留空用默认提示', onInput: (e) => setAt(idx, 'message', e.target.value) }))
      );
    }),
    h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'tonal', size: 'sm', icon: 'plus', disabled, onClick: () => set([...arr, { match: '', action: defAct }]) }, '新增违禁词规则'))
  );
}

function CtlLiveTargets({ value, set, disabled }) {
  const arr = Array.isArray(value) ? value : [];
  const upd = (fn) => { const next = clone(arr); fn(next); set(next); };
  return h('div', { class: 'cf-live' },
    arr.map((raw, idx) => {
      const item = typeof raw === 'string' ? { group: raw, streamers: [] } : (raw || { group: '', streamers: [] });
      const streams = Array.isArray(item.streamers) ? item.streamers : [];
      const updGroup = (fn) => upd((n) => { const o = typeof n[idx] === 'string' ? { group: n[idx], streamers: [] } : (n[idx] || { group: '', streamers: [] }); fn(o); n[idx] = o; });
      return h('div', { key: 'lt' + idx, class: 'cf-live-group' },
        h('div', { class: 'cf-live-head' },
          h('label', { class: 'cf-mini grow' }, h('span', null, '推送到这个群'), h('div', { class: 'cf-add-row' },
            h('input', { class: 'input input-sm grow mono', type: 'text', value: item.group || '', disabled, placeholder: '如 red:group:123456', 'aria-label': '推送群号', onInput: (e) => updGroup((o) => { o.group = e.target.value; }) }),
            h(Btn, { variant: 'outline', size: 'sm', icon: 'search', disabled, onClick: () => openPicker({ title: '挑选推送群', mode: 'groups', selected: item.group ? [item.group] : [], single: true, onCommit: (vals) => { const v = vals[0] || ''; updGroup((o) => { o.group = v; }); } }) }, '挑群')
          )),
          h('button', { type: 'button', class: 'cf-x', 'aria-label': '删除这个群目标', title: '删除整个目标', disabled, onClick: () => set(arr.filter((_, j) => j !== idx)) }, h(Icon, { name: 'trash', cls: 'ico-sm' }))
        ),
        h('div', { class: 'cf-mini-label' }, '监控的主播（至少 1 个）'),
        streams.length ? streams.map((s, sidx) => {
          const so = typeof s === 'string' ? { rid: s, name: '' } : (s || {});
          const updSt = (k, v) => updGroup((o) => { const ss = (Array.isArray(o.streamers) ? o.streamers : []).slice(); const cur = typeof ss[sidx] === 'string' ? { rid: ss[sidx], name: '' } : { ...(ss[sidx] || {}) }; cur[k] = v; ss[sidx] = cur; o.streamers = ss; });
          return h('div', { key: 's' + sidx, class: 'cf-live-st' },
            h('input', { class: 'input input-sm mono', type: 'text', value: so.rid || '', disabled, placeholder: '直播间号 / 抖音号', 'aria-label': '主播直播间号', onInput: (e) => updSt('rid', e.target.value) }),
            h('input', { class: 'input input-sm', type: 'text', value: so.name || '', disabled, placeholder: '备注名（可选）', 'aria-label': '主播备注名', onInput: (e) => updSt('name', e.target.value) }),
            h('button', { type: 'button', class: 'cf-x', 'aria-label': '删除该主播', disabled, onClick: () => updGroup((o) => { o.streamers = (o.streamers || []).filter((_, j) => j !== sidx); }) }, h(Icon, { name: 'close', cls: 'ico-sm' }))
          );
        }) : h('div', { class: 'cf-warn-inline' }, h(Icon, { name: 'warn', cls: 'ico-sm' }), '还没填主播：空主播列表不会监控任何直播间，请至少添加 1 个。'),
        h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: () => updGroup((o) => { o.streamers = [...(Array.isArray(o.streamers) ? o.streamers : []), { rid: '', name: '' }]; }) }, '添加主播'))
      );
    }),
    h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'tonal', size: 'sm', icon: 'plus', disabled, onClick: () => set([...arr, { group: '', streamers: [] }]) }, '新增推送群'))
  );
}

function CtlObjList({ pkgId, feature, field, value, set, disabled, path }) {
  const arr = Array.isArray(value) ? value : [];
  const sample = arr.find((x) => x && typeof x === 'object') || (Array.isArray(field.default) && field.default[0]) || { value: '' };
  const keys = Object.keys(sample).filter((k) => k !== 'source');
  const complex = keys.some((k) => sample[k] && typeof sample[k] === 'object' && !Array.isArray(sample[k]) && Object.values(sample[k]).some((v) => v && typeof v === 'object'));
  if (complex) return h('div', { class: 'alert' }, h(Icon, { name: 'info' }), h('div', { class: 'grow' }, '这项配置结构较复杂（' + arr.length + ' 项），为避免写坏格式，请到对应专用面板里管理，或先做配置备份再调整。'));
  return h('div', { class: 'cf-objlist' },
    arr.map((item, idx) => {
      const o = (item && typeof item === 'object') ? item : {};
      return h('div', { key: 'o' + idx, class: 'cf-group-card' },
        h('div', { class: 'cf-group-head' }, h('b', null, '第 ' + (idx + 1) + ' 项'), h('button', { type: 'button', class: 'cf-x', 'aria-label': '删除第 ' + (idx + 1) + ' 项', disabled, onClick: () => set(arr.filter((_, j) => j !== idx)) }, h(Icon, { name: 'trash', cls: 'ico-sm' }))),
        h('div', { class: 'cf-grid' },
          keys.map((k) => {
            const sc = subSchema(path.concat([idx]), k, o[k], field, feature);
            return h('div', { key: k, class: 'cf-cell' + (['chips', 'templates', 'sub-object'].includes(widgetType(sc, o[k], feature)) ? ' is-wide' : '') }, h(FieldCtl, { pkgId, feature, field: sc, path: path.concat([idx, k]), top: field, schema: [] }));
          })
        )
      );
    }),
    h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'tonal', size: 'sm', icon: 'plus', disabled, onClick: () => set([...arr, clone(sample)]) }, '添加一项'))
  );
}

function CtlSubObject({ pkgId, feature, field, value, set, disabled, path }) {
  const obj = (value && typeof value === 'object' && !Array.isArray(value)) ? value : {};
  const [newKey, setNewKey] = useState('');
  if (feature === 'gles' && field.key === 'subscriptions') {
    return h('div', { class: 'cf-banner' }, h('div', null, '定向订阅在 GLES 专用工作台里管理（班次、供应商、部位与排序单预览），这里不重复画容易填错的表单。当前已配置 ' + (Array.isArray(value) ? value.length : Object.keys(obj).length) + ' 项。'), h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'primary', size: 'sm', icon: 'external', onClick: () => import('../pages/panel.js').then((m) => m.openPanel('gles', 'gles_console')) }, '打开 GLES 专用面板')));
  }
  if (feature === 'oai' && field.key === 'providers') {
    const names = Object.keys(obj);
    return h('div', { class: 'cf-banner' }, h('div', null, '供应商的新增、改名、密钥、模型拉取、测试、默认模型与移除都在「AI 供应商」专页完成；这里保留 config.toml 高级覆盖表（当前 ' + names.length + ' 个' + (names.length ? '：' + names.join('、') : '') + '），面板修改会自动覆盖同名项。'), h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'primary', size: 'sm', icon: 'sparkle', onClick: () => import('../core/router.js').then((m) => m.go('oai')) }, '打开 AI 供应商专页')));
  }
  const keys = Object.keys(obj).filter((k) => !(feature === 'welcome' && field.key === 'join' && (k === 'images' || k === 'image_enabled')));
  const closed = (feature === 'welcome' && ['join', 'leave', 'verify', 'approve'].includes(field.key)) || (feature === 'lurker' && ['list', 'pace', 'warn', 'auto'].includes(field.key));
  const addKey = () => {
    const k = newKey.trim(); if (!k) return;
    if (Object.prototype.hasOwnProperty.call(obj, k)) { toast('已经有这个设置项了', 'default'); return; }
    const next = { ...obj, [k]: '' }; set(next); setNewKey('');
  };
  if (!keys.length) {
    return h('div', null,
      h('div', { class: 'cf-empty-inline' }, '当前为空表'),
      closed ? null : h('div', { class: 'cf-add-row' },
        h('input', { class: 'input input-sm', type: 'text', value: newKey, placeholder: '设置项名称（如 max_messages）', disabled, 'aria-label': '新增子键', onInput: (e) => setNewKey(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); addKey(); } } }),
        h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: addKey }, '添加设置项'))
    );
  }
  return h('div', null,
    h('div', { class: 'cf-subbox' },
      keys.map((k) => {
        const sc = subSchema(path, k, obj[k], field, feature);
        const wt = widgetType(sc, obj[k], feature);
        const wide = ['chips', 'choice-chips', 'groups', 'users', 'targets', 'live-targets', 'time-list', 'rules', 'obj-list', 'kv-override', 'sub-object', 'urls', 'templates', 'text', 'secret'].includes(wt) || ['list', 'table', 'text'].includes(sc.kind);
        return h('div', { key: k, class: 'cf-cell' + (wide ? ' is-wide' : '') }, h(FieldCtl, { pkgId, feature, field: sc, path: path.concat([k]), top: field, schema: [] }));
      })
    ),
    closed ? null : h('div', { class: 'cf-add-row' },
      h('input', { class: 'input input-sm', type: 'text', value: newKey, placeholder: '再加一个子键名（可选）', disabled, 'aria-label': '新增子键名', onInput: (e) => setNewKey(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); addKey(); } } }),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: addKey }, '添加子项'))
  );
}

function CtlKv({ pkgId, feature, field, value, set, disabled, path }) {
  const obj = (value && typeof value === 'object' && !Array.isArray(value)) ? value : {};
  const entries = Object.keys(obj).map((k) => [k, obj[k]]);
  const known = knownOverride(feature, field.key);
  const [newKey, setNewKey] = useState('');
  const subs = known ? KNOWN_GROUP_SUBS[feature] : null;
  const addGroup = (k) => {
    const key = String(k).trim(); if (!key) return;
    if (Object.prototype.hasOwnProperty.call(obj, key)) { toast('这个群已经在覆盖列表里了', 'default'); return; }
    set({ ...obj, [key]: known ? {} : {} }); setNewKey('');
  };
  const delKey = (k) => { const next = { ...obj }; delete next[k]; set(next); };
  const setSub = (gk, sk, v) => { const cur = (obj[gk] && typeof obj[gk] === 'object') ? { ...obj[gk] } : {}; if (v === undefined) delete cur[sk]; else cur[sk] = v; set({ ...obj, [gk]: cur }); };
  return h('div', null,
    entries.length ? entries.map(([gk, val]) => h('div', { key: gk, class: 'cf-group-card' },
      h('div', { class: 'cf-group-head' },
        h('div', { class: 'grow' }, h('div', { class: 'cf-mini-label' }, known ? '群号' : '键'), h('div', { class: 'cf-kv-key mono' }, gk)),
        h(Btn, { variant: 'outline', size: 'sm', icon: 'trash', disabled, onClick: () => delKey(gk) }, known ? '移除此群' : '移除')
      ),
      known
        ? h('div', { class: 'cf-grid' }, subs.map((sk) => {
            const curVal = val && typeof val === 'object' ? val[sk] : undefined;
            const sc = subSchema(path.concat([gk]), sk, curVal, field, feature);
            const wt = widgetType(sc, curVal, feature);
            const wide = ['chips', 'choice-chips', 'groups', 'users', 'targets', 'templates', 'text', 'sub-object'].includes(wt);
            return h('div', { key: sk, class: 'cf-cell' + (wide ? ' is-wide' : '') }, h(FieldCtl, { pkgId, feature, field: sc, path: path.concat([gk, sk]), top: field, schema: [] }));
          }))
        : (val && typeof val === 'object' && !Array.isArray(val))
          ? h('div', null,
              Object.keys(val).map((sk) => { const sc = subSchema(path.concat([gk]), sk, val[sk], field, feature); return h('div', { key: sk, class: 'cf-cell' }, h(FieldCtl, { pkgId, feature, field: sc, path: path.concat([gk, sk]), top: field, schema: [] })); }),
              h('div', { class: 'cf-add-row' }, h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: () => setSub(gk, 'value', val.value != null ? val.value : '') }, '添加子项')))
          : h('input', { class: 'input', type: 'text', value: val == null ? '' : String(val), disabled, placeholder: '填值', 'aria-label': gk + ' 的值', onInput: (e) => set({ ...obj, [gk]: e.target.value }) })
    )) : h('div', { class: 'cf-empty-inline' }, known ? '暂未添加单独覆盖的群；不加的群全部沿用上方全局设置。' : '还没有条目'),
    h('div', { class: 'cf-add-row' },
      h('input', { class: 'input', type: 'text', value: newKey, placeholder: known ? '输入要单独设置的群号' : '输入键名', disabled, 'aria-label': '新增条目', onInput: (e) => setNewKey(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); addGroup(newKey); } } }),
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'plus', disabled, onClick: () => addGroup(newKey) }, known ? '添加这个群' : '添加条目'),
      known ? h(Btn, { variant: 'outline', size: 'sm', icon: 'search', disabled, onClick: () => openPicker({ title: '挑选要单独设置的群', mode: 'groups', selected: [], onCommit: (vals) => { let added = 0; const next = { ...obj }; for (const v of vals) { const t = parseTarget(v, 'red'); const k = t ? (t.kind === 'group' ? t.peer : t.peer) : v; if (!Object.prototype.hasOwnProperty.call(next, k) && !Object.prototype.hasOwnProperty.call(next, v)) { next[v] = {}; added++; } } set(next); toast(added ? '已加入 ' + added + ' 个群覆盖，保存后生效' : '所选群已在覆盖列表里', 'default'); } }) }, '从群列表挑') : null
    )
  );
}

/* ---------- 字段容器 ---------- */
export const FieldCtl = memo(function FieldCtl(props) {
  const { pkgId, feature, field, path, schema } = props;
  const topKey = path[0];
  const errKey = pkgId + ':' + feature + ':' + topKey;
  const value = useStore((s) => getPath(s.drafts[pkgId] && s.drafts[pkgId][feature], path));
  const dirty = useStore((s) => stable(getPath(s.drafts[pkgId] && s.drafts[pkgId][feature], path)) !== stable(getPath(s.base[pkgId] && s.base[pkgId][feature], path)));
  const err = useStore((s) => (path.length === 1 && s.fieldErrors && s.fieldErrors[errKey]) || '', (a, b) => a === b);
  const depReason = useStore((s) => {
    if (!field.depends) return '';
    const r = evalDeps((s.drafts[pkgId] && s.drafts[pkgId][feature]) || {}, field.depends, schema || []);
    return r.met ? '' : r.reason;
  }, (a, b) => a === b);
  const disabled = !!depReason;
  const wt = widgetType(field, value, feature);
  const set = (v) => draftSet(pkgId, feature, path, v, path.length === 1 ? errKey : '');
  const reset = () => { draftSet(pkgId, feature, path, clone(field.default), path.length === 1 ? errKey : ''); toast('已恢复默认值，记得保存', 'default'); };
  const id = 'cf-' + feature + '-' + path.map((x) => String(x).replace(/[^a-zA-Z0-9_-]/g, '_')).join('-');
  const label = fieldLabel(field);
  const canReset = path.length === 1 && field.default !== undefined && field.default !== null;

  if (wt === 'bool') {
    return h('div', { class: 'cf-field cf-bool' + (disabled ? ' is-off' : '') + (dirty ? ' is-dirty' : '') },
      h('div', { class: 'cf-bool-copy' },
        h('div', { class: 'cf-label-row cf-label-row-inline' },
          h('span', { class: 'cf-label' }, label, field.required ? h('i', { class: 'cf-req' }, '*') : null),
          dirty ? h('span', { class: 'cf-dirty' }, '已修改') : null
        ),
        h(Desc, { text: field.description }),
        depReason ? h('div', { class: 'cf-dep' }, depReason) : null,
        err ? h('div', { class: 'cf-err', role: 'alert' }, err) : null
      ),
      h('div', { class: 'cf-bool-ctl' },
        canReset && dirty ? h('button', { class: 'cf-reset', type: 'button', onClick: reset, title: '恢复为默认值' }, '恢复默认') : null,
        h(Switch, { checked: !!value, disabled, label, onChange: (next) => set(next) })
      )
    );
  }
  let ctl;
  if (wt === 'number') ctl = h(CtlNumber, { field, value, set, disabled, id });
  else if (wt === 'enum') ctl = h(CtlEnum, { field, value, set, disabled, id });
  else if (wt === 'secret') ctl = h(CtlSecret, { field, value, set, disabled, id });
  else if (wt === 'tri') ctl = h('select', { id, class: 'select', disabled: disabled, 'aria-label': label, value: value === true ? 'true' : value === false ? 'false' : '', onChange: (e) => set(e.target.value === '' ? '' : e.target.value === 'true') },
    h('option', { value: '', selected: value !== true && value !== false }, '跟随全局（不单独设置）'), h('option', { value: 'true', selected: value === true }, '开启'), h('option', { value: 'false', selected: value === false }, '关闭'));
  else if (wt === 'text-tri') ctl = h(CtlTextTri, { field, value, set, disabled, id });
  else if (wt === 'time') { const hasSec = String(value || '').split(':').length === 3; ctl = h('input', { id, class: 'input', type: 'time', step: hasSec ? '1' : '60', value: hasSec ? String(value) : String(value || '').slice(0, 5), disabled, 'aria-label': label, onInput: (e) => { const v = e.target.value; if (!v) return; set(hasSec ? (v.length === 5 ? v + ':00' : v) : v.slice(0, 5)); } }); }
  else if (wt === 'string' || wt === 'text') ctl = h(CtlString, { field, value, set, disabled, id, feature, multiline: wt === 'text' });
  else if (wt === 'templates') ctl = h(CtlTemplates, { field, value, set, disabled, feature });
  else if (wt === 'chips' || wt === 'urls' || wt === 'groups' || wt === 'users') ctl = h(CtlTags, { field, value, set, disabled, feature, kind: wt });
  else if (wt === 'choice-chips') ctl = h(CtlChoiceChips, { field, value, set, disabled });
  else if (wt === 'time-list') ctl = h(CtlTimeList, { field, value, set, disabled });
  else if (wt === 'targets') ctl = h(CtlTargets, { pkgId, feature, field, value, set, disabled });
  else if (wt === 'rules') ctl = h(CtlRules, { pkgId, feature, field, value, set, disabled });
  else if (wt === 'live-targets') ctl = h(CtlLiveTargets, { field, value, set, disabled });
  else if (wt === 'obj-list') ctl = h(CtlObjList, { pkgId, feature, field, value, set, disabled, path });
  else if (wt === 'kv-override') ctl = h(CtlKv, { pkgId, feature, field, value, set, disabled, path });
  else if (wt === 'sub-object') ctl = h(CtlSubObject, { pkgId, feature, field, value, set, disabled, path });
  else ctl = h('input', { class: 'input', value: value == null ? '' : String(value), disabled, readonly: true });

  return h('div', { class: 'cf-field' + (disabled ? ' is-off' : '') + (dirty ? ' is-dirty' : '') + (err ? ' has-err' : '') + (wt === 'sub-object' || wt === 'kv-override' ? ' is-object' : '') },
    h(LabelRow, { field, path, dirty, canReset, onReset: reset }),
    depReason ? h('div', { class: 'cf-dep' }, h(Icon, { name: 'info', cls: 'ico-sm' }), depReason) : null,
    h('div', { class: 'cf-ctl' }, ctl),
    (field.sync_from || field.sync_group) ? h(SyncRowLazy, { pkgId, feature, field }) : null,
    h(Desc, { text: field.description }),
    err ? h('div', { class: 'cf-err', role: 'alert' }, err) : null
  );
}, () => true);

/* 同步按钮在 plugin-sheet 中实现；这里做轻量桥接，避免配置字段与弹层模块循环依赖。 */
function SyncRowLazy({ pkgId, feature, field }) {
  const [Comp, setComp] = useState(null);
  useEffect(() => {
    let live = true;
    import('./plugin-sheet.js').then((m) => { if (live && m.SyncRow) setComp(() => m.SyncRow); }).catch(() => {});
    return () => { live = false; };
  }, []);
  if (!Comp) return null;
  const pkg = (getS().data && getS().data.plugins || []).find((p) => p.id === pkgId) || { id: pkgId };
  return h(Comp, { pkg, feature, field });
}

function CtlTextTri({ field, value, set, disabled, id }) {
  const computed = (value === undefined || value === null) ? 'follow' : (String(value) === '' ? 'none' : 'custom');
  const [override, setOverride] = useState(null);
  const mode = override || computed;
  const ref = useRef(null);
  const vars = templateVars(field, mode === 'custom' ? String(value) : '', 'welcome');
  const onMode = (m) => {
    setOverride(m);
    if (m === 'follow') set(undefined);
    else if (m === 'none') set('');
  };
  return h('div', null,
    h('select', { id, class: 'select', value: mode, disabled, 'aria-label': fieldLabel(field), onChange: (e) => onMode(e.target.value) },
      h('option', { value: 'follow', selected: mode === 'follow' }, '跟随全局欢迎语'),
      h('option', { value: 'custom', selected: mode === 'custom' }, '本群用专属文案'),
      h('option', { value: 'none', selected: mode === 'none' }, '本群不发欢迎文字（只发图或不发）')
    ),
    mode === 'custom' ? h('div', { class: 'cf-subedit' },
      h('input', { ref, class: 'input', type: 'text', value: typeof value === 'string' ? value : '', disabled, placeholder: '例如：欢迎 {name} 来到本群～', 'aria-label': '本群专属欢迎文案', onInput: (e) => set(e.target.value) }),
      h(VarChips, { vars, onInsert: (tok) => insertAtCursor(ref.current, tok, (next) => set(next)) }),
      h(TplPreview, { text: typeof value === 'string' ? value : '', vars })
    ) : null
  );
}

/* 欢迎插件配图图库（上传 / 直链 / 移除 / 预览） */
export function WelcomeGallery({ pkgId, feature }) {
  const [gallery, setGallery] = useState(null);
  const [busy, setBusy] = useState('');
  const [link, setLink] = useState('');
  const fileRef = useRef(null);
  const load = async () => {
    try { const r = await api('/api/plugins/' + encodeURIComponent(pkgId) + '/gallery'); setGallery(r.assets || []); }
    catch (e) { setGallery([]); }
  };
  useEffect(() => { load(); }, []);
  if (!gallery || !gallery.length) return null;
  const value = getS().drafts[pkgId] && getS().drafts[pkgId][feature] ? (getS().drafts[pkgId][feature].join?.images || []) : [];
  const used = Array.isArray(value) ? value : [];
  const upload = async (file) => {
    if (!file) return;
    setBusy(file.name);
    try {
      await api('/api/plugins/' + encodeURIComponent(pkgId) + '/asset?name=' + encodeURIComponent(file.name), { method: 'POST', body: await file.arrayBuffer(), raw: true, contentType: file.type || 'application/octet-stream', timeout: 60000 });
      await load(); toast('已上传 ' + file.name, 'ok');
    } catch (e) { toast('上传失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  const addLink = () => {
    const u = link.trim(); if (!u) return;
    draftSet(pkgId, feature, ['join', 'images'], [...used, u]); setLink(''); toast('已加入配图直链，保存后生效', 'default');
  };
  const toggleAsset = (name) => {
    const has = used.includes(name);
    draftSet(pkgId, feature, ['join', 'images'], has ? used.filter((x) => x !== name) : [...used, name]);
  };
  const removeAsset = async (name) => {
    try { await api('/api/plugins/' + encodeURIComponent(pkgId) + '/asset/' + encodeURIComponent(name), { method: 'DELETE' }); await load(); toast('已删除 ' + name, 'ok'); }
    catch (e) { toast('删除失败：' + (e.message || e), 'err'); }
  };
  return h('details', { class: 'card cf-gallery' },
    h('summary', null, h(Icon, { name: 'photo', cls: 'ico-sm' }), h('b', null, '欢迎配图图库'), h('span', { class: 'sec-count' }, gallery.length + ' 张 · 已选 ' + used.filter((x) => gallery.some((g) => g.name === x)).length + ' 张')),
    h('div', { class: 'cf-gallery-grid' },
      gallery.map((g) => {
        const on = used.includes(g.name);
        const src = apiGalleryUrl(pkgId, g.name);
        return h('div', { key: g.name, class: 'cf-gallery-item' + (on ? ' on' : '') },
          h('button', { type: 'button', class: 'cf-gallery-pic', onClick: () => toggleAsset(g.name), 'aria-pressed': on ? 'true' : 'false', title: on ? '点击从配图中移除' : '点击加入配图' },
            h('img', { src, alt: g.name, loading: 'lazy' }),
            on ? h('span', { class: 'cf-gallery-on' }, h(Icon, { name: 'check', cls: 'ico-sm' })) : null
          ),
          h('div', { class: 'cf-gallery-meta' }, h('span', { class: 'ellipsis' }, g.name), h('button', { type: 'button', class: 'cf-x', 'aria-label': '删除图库图片 ' + g.name, onClick: () => removeAsset(g.name) }, h(Icon, { name: 'trash', cls: 'ico-sm' })))
        );
      })
    ),
    h('div', { class: 'cf-add-row' },
      h('input', { ref: fileRef, type: 'file', accept: 'image/*', hidden: true, onChange: (e) => { const f = e.target.files && e.target.files[0]; e.target.value = ''; upload(f); } }),
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'upload', busy: !!busy, onClick: () => fileRef.current && fileRef.current.click() }, '上传图片到图库'),
      h('input', { class: 'input input-sm grow', type: 'url', value: link, placeholder: '或粘贴图片直链地址', 'aria-label': '图片直链', onInput: (e) => setLink(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); addLink(); } } }),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', onClick: addLink }, '加入直链')
    )
  );
}
function apiGalleryUrl(pkgId, name) {
  const s = getS();
  const token = (typeof window !== 'undefined' && window.__acuToken) || '';
  let tk = '';
  try { tk = localStorage.getItem('acumen_token') || ''; } catch (e) {}
  return '/api/plugins/' + encodeURIComponent(pkgId) + '/asset/' + encodeURIComponent(name) + (tk ? '?t=' + encodeURIComponent(tk) : '');
}
