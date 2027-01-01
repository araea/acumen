/* 指令速查公共组件：命令写法、说明高亮、别名/示例复制。帮助中心与插件详情共用。 */
import { h, useState, Fragment } from '../core/runtime.js';
import { copyText, highlightParts, queryTerms } from '../core/util.js';
import { toast } from '../core/store.js';
import { Icon } from './icons.js';
import { Chip } from './primitives.js';

export function scopeLabel(scope) {
  const s = String(scope || '').toLowerCase();
  if (!s || s === 'any' || s === 'all') return '';
  if (s === 'group' || s === 'group_only') return '仅群聊';
  if (s === 'private' || s === 'user' || s === 'private_only') return '仅私聊';
  if (s === 'admin' || s === 'staff') return '管理员可用';
  if (s === 'owner') return '仅号主';
  return '';
}
export function cmdFull(c, prefixes, overridePrefix) {
  const args = String(c.args || '').trim();
  let head = c.name || '';
  if (c.prefix !== false) {
    const p = overridePrefix !== undefined ? overridePrefix : ((prefixes && prefixes[0]) || '/');
    head = p + head;
  }
  return head + (args ? ' ' + args : '');
}

/*
 * 清单里的历史示例可能以旧前缀或 `前缀+命令` 写入。示例是可点击复制的运行入口，
 * 因此展示时必须跟随当前宿主前缀，不能把旧前缀带到用户剪贴板。
 * 只改写示例开头的命令标记，不碰参数里的感叹号或斜杠。
 */
export function cmdExample(example, c, prefixes) {
  const text = String(example == null ? '' : example);
  if (c && c.prefix === false) return text;
  const firstPrefix = (prefixes && prefixes[0]) || '/';
  const names = [c && c.name, ...((c && c.aliases) || [])]
    .filter(Boolean)
    .sort((a, b) => String(b).length - String(a).length)
    .map(String);
  if (!names.length) return text;
  const leading = (text.match(/^\s*/) || [''])[0];
  const body = text.slice(leading.length);
  const isCommand = (candidate) => names.some((name) => {
    if (!candidate.startsWith(name)) return false;
    const next = candidate.slice(name.length);
    return !next || /^\s/.test(next);
  });
  if (isCommand(body)) return leading + firstPrefix + body;
  if (body.startsWith('前缀+')) {
    const candidate = body.slice('前缀+'.length);
    if (isCommand(candidate)) return leading + firstPrefix + candidate;
  }
  for (const marker of ['!', '/']) {
    if (body.startsWith(marker) && isCommand(body.slice(marker.length))) {
      return leading + firstPrefix + body.slice(marker.length);
    }
  }
  return text;
}

function Hi({ text, terms }) {
  const parts = highlightParts(text, terms);
  if (parts.length === 1) return parts[0].t;
  return parts.map((p, i) => p.h ? h('mark', { key: i }, p.t) : p.t);
}

function CopyHit({ text, class: cls = 'cmd-line', children, title, label = '', toastMsg }) {
  const [ok, setOk] = useState(false);
  const click = async (e) => {
    e.stopPropagation();
    const done = await copyText(text);
    if (done) { setOk(true); setTimeout(() => setOk(false), 1400); if (toastMsg) toast(toastMsg, 'ok'); } else toast('复制失败，请长按手动复制', 'err');
  };
  return h('button', { type: 'button', class: cls + (ok ? ' copied' : ''), onClick: click, title: title || ('复制 ' + text) },
    children,
    label ? h('span', { class: 'cmd-copy-label' }, ok ? '已复制' : label) : h(Icon, { name: ok ? 'check' : 'copy', cls: 'ico-sm cmd-copy-ico' })
  );
}

export function CmdItem({ c, prefixes, terms }) {
  const firstPrefix = (prefixes && prefixes[0]) || '/';
  const full = cmdFull(c, prefixes);
  const allPrefixes = (prefixes || [firstPrefix]).filter((p) => p && p !== firstPrefix);
  const args = String(c.args || '').trim();
  const note = c.note || '暂无说明';
  const aliases = (c.aliases || []).filter(Boolean);
  const examples = (c.examples || []).filter(Boolean).slice(0, 3).map((ex) => cmdExample(ex, c, prefixes));
  const scope = scopeLabel(c.scope);
  const noPrefix = c.prefix === false;
  const detail = c.detail && c.detail !== note ? String(c.detail) : '';
  return h('div', { class: 'cmd' },
    h('div', { class: 'cmd-head' },
      h(CopyHit, { text: full, class: 'cmd-line', toastMsg: '已复制 ' + full, title: '点击复制指令' },
        noPrefix ? null : h('span', { class: 'cmd-prefix' }, firstPrefix),
        h('b', { class: 'cmd-name' }, c.name || ''),
        args ? h('span', { class: 'cmd-args' }, ' ', terms && terms.length ? h(Hi, { text: args, terms }) : args) : null
      )
    ),
    h('p', { class: 'cmd-note' }, terms && terms.length ? h(Hi, { text: note, terms }) : note),
    detail ? h('p', { class: 'cmd-detail' }, terms && terms.length ? h(Hi, { text: detail, terms }) : detail) : null,
    (aliases.length || scope || noPrefix || (allPrefixes.length && !noPrefix)) ? h('div', { class: 'cmd-meta' },
      scope ? h(Chip, { cls: 'chip-xs' }, scope) : null,
      noPrefix ? h(Chip, { cls: 'chip-xs' }, '免前缀发送') : null,
      allPrefixes.length && !noPrefix ? h(Fragment, null, h('span', { class: 'cmd-meta-label' }, '其他前缀'),
        allPrefixes.slice(0, 2).map((p) => h(CopyHit, { key: p, text: p + c.name, class: 'cmd-chip', label: null, toastMsg: '已复制 ' + p + c.name }, h('span', null, p + c.name)))) : null,
      aliases.length ? h(Fragment, null, h('span', { class: 'cmd-meta-label' }, '别名'),
        aliases.map((a) => { const txt = noPrefix ? a : firstPrefix + a; return h(CopyHit, { key: a, text: txt, class: 'cmd-chip', label: null, toastMsg: '已复制 ' + txt }, h(Hi, { text: a, terms })); })) : null
    ) : null,
    examples.length ? h('div', { class: 'cmd-ex' },
      h('span', { class: 'cmd-meta-label' }, '示例'),
      examples.map((ex, i) => h(Fragment, { key: i },
        i > 0 ? h('span', { class: 'cmd-dot', 'aria-hidden': 'true' }, '·') : null,
        h(CopyHit, { text: String(ex), class: 'cmd-ex-btn', label: null, toastMsg: '已复制示例 ' + ex }, String(ex))
      ))
    ) : null
  );
}

export function CmdList({ commands, prefixes, terms, filterFn }) {
  const list = (commands || []).filter(filterFn || (() => true));
  if (!list.length) return null;
  return h('div', { class: 'cmd-list' }, list.map((c, i) => h(CmdItem, { key: (c.name || '') + ':' + i, c, prefixes, terms })));
}

/* 从 help_text 提取使用要点（最多 4 条） */
export function extractPoints(helpText, cmds) {
  const raw = String(helpText || '').trim();
  if (!raw) return [];
  const noteHay = (cmds || []).map((c) => (c.note || '') + (c.detail || '')).join(' ');
  const parts = raw.split(/[；;。\n]+/).map((s) => s.replace(/^[-•*、\d.)\s]+/, '').trim()).filter((s) => s.length >= 6 && s.length <= 68);
  const out = [];
  for (const p of parts) {
    const key = p.slice(0, 10);
    if (key && noteHay.includes(key)) continue;
    if (out.some((x) => x.includes(key) || key.includes(x.slice(0, 10)))) continue;
    out.push(p);
    if (out.length >= 4) break;
  }
  return out;
}
export function termsOf(q) { return queryTerms(q); }
