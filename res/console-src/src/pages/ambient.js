/* 群聊搭话专页：persona / self / rules / voice 四个文件直接编辑热生效；世界状态、共享表情库与近期搭话记录。 */
import { h, Fragment, useState, useEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy } from '../core/store.js';
import { closeSheet, openSheet } from '../core/router.js';
import { openPlugin } from './plugin-sheet.js';
import { api, withToken } from '../core/api.js';
import { cnDateTime, fmtSize, norm } from '../core/util.js';
import { Icon } from '../ui/icons.js';
import { Btn, IconBtn, Chip, SearchBox, Segmented, Empty, PageHead, Loading, Alert, Field } from '../ui/primitives.js';

const patchAmb = (p) => setS({ ambient: { ...getS().ambient, ...p } });
const FILE_LABELS = { persona: '人格 persona.md', self: '本体档案 self.md', rules: '群规 rules.md', voice: '语感 voice.md' };

async function loadAmbient(silent) {
  const cur = getS().ambient;
  if (!silent) patchAmb({ loading: true, error: '' });
  try {
    const r = await api('/api/plugins/ambient/panel/ambient_console');
    const d = r.data || r;
    const texts = { ...getS().ambient.texts };
    const dirty = { ...getS().ambient.dirty };
    for (const f of d.files || []) if (texts[f.name] === undefined || !dirty[f.name]) { texts[f.name] = f.content || ''; delete dirty[f.name]; }
    patchAmb({ data: d, error: '', loading: false, texts, dirty });
  } catch (e) { patchAmb({ error: e.message || '读取 ambient 面板失败', loading: false }); }
}
async function ambientAction(op, params, confirm) {
  const body = { params: params || {} };
  if (confirm) body.confirm = confirm;
  return api('/api/plugins/ambient/panel/ambient_console/action/' + op, { method: 'POST', body, timeout: 60000 });
}

function FilesTab({ d }) {
  const amb = useStore((s) => s.ambient);
  const [busy, setBusy] = useState('');
  const files = d.files || [];
  const save = async (f) => {
    const text = amb.texts[f.name];
    if (!String(text || '').trim()) { toast('文件内容不能为空；需要默认内容请点「恢复模板」', 'err'); return; }
    setBusy('save:' + f.name);
    try { await withBusy(() => ambientAction('save_file', { name: f.name, content: text })); toast(FILE_LABELS[f.name] || f.name + ' 已保存，下一条消息立即生效', 'ok'); await loadAmbient(true); }
    catch (e) { toast('保存失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  const reset = async (f) => {
    const ok = await confirmDialog({ title: '恢复模板？', body: '「' + (FILE_LABELS[f.name] || f.name) + '」会被恢复为默认模板内容，当前编辑会丢失。', confirmLabel: '恢复模板', danger: true });
    if (!ok) return;
    setBusy('reset:' + f.name);
    try { await withBusy(() => ambientAction('reset_file', { name: f.name }, '恢复模板')); toast('已恢复默认模板', 'ok'); await loadAmbient(true); }
    catch (e) { toast('恢复失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  return h('div', { class: 'stack' },
    files.map((f) => {
      const text = amb.texts[f.name] !== undefined ? amb.texts[f.name] : (f.content || '');
      const dirty = !!amb.dirty[f.name];
      return h('div', { key: f.name, class: 'card card-pad stack-sm amb-file' },
        h('div', { class: 'field-row' },
          h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, FILE_LABELS[f.name] || f.name, dirty ? h('span', { class: 'cf-dirty', style: { marginLeft: '6px' } }, '未保存') : null), h('span', { class: 'cf-hint' }, (f.file || f.name) + ' · 保存后下一条消息立即生效 · 模板 ' + (f.template_chars || 0) + ' 字')),
          h('div', { class: 'row' }, h(Btn, { variant: 'primary', size: 'sm', icon: 'save', disabled: !dirty, busy: busy === 'save:' + f.name, onClick: () => save(f) }, '保存'), h(Btn, { variant: 'tonal', size: 'sm', icon: 'refresh', busy: busy === 'reset:' + f.name, onClick: () => reset(f) }, '恢复模板'))
        ),
        h('textarea', { class: 'textarea mono amb-textarea', rows: f.name === 'persona' ? 12 : 7, value: text, 'aria-label': FILE_LABELS[f.name] || f.name, onInput: (e) => { const v = e.target.value; const texts = { ...getS().ambient.texts, [f.name]: v }; const dirtyMap = { ...getS().ambient.dirty, [f.name]: v !== (f.content || '') }; patchAmb({ texts, dirty: dirtyMap }); } }),
        h('span', { class: 'cf-hint num' }, text.length + ' 字 · 留空会被拒绝；需要默认内容用「恢复模板」')
      );
    })
  );
}

function StickerGallery({ stickers }) {
  const amb = useStore((s) => s.ambient);
  const [uploading, setUploading] = useState(false);
  const [tagging, setTagging] = useState(false);
  const fileEl = useRefFile();
  const q = norm(amb.stickerQ || '');
  const shown = q ? stickers.filter((s) => norm([s.label, s.group, s.from_user, s.source].join(' ')).includes(q)) : stickers;
  const autotag = async () => {
    setTagging(true);
    try { const r = await withBusy(() => ambientAction('sticker_autotag', { pending: 2 })); toast('已请求自动补标签' + (r.result && r.result.queued != null ? '（待处理 ' + r.result.queued + ' 张）' : ''), 'ok'); await loadAmbient(true); }
    catch (e) { toast('自动补标签失败：' + (e.message || e), 'err'); }
    finally { setTagging(false); }
  };
  const upload = async (files) => {
    if (!files || !files.length) return;
    setUploading(true); let ok = 0;
    for (const file of Array.from(files).slice(0, 10)) {
      try {
        await api('/api/social/stickers?name=' + encodeURIComponent(file.name) + '&label=' + encodeURIComponent(file.name.replace(/\.[^.]+$/, '')), { method: 'POST', body: await file.arrayBuffer(), raw: true, contentType: file.type || 'application/octet-stream', timeout: 60000 });
        ok++;
      } catch (e) { toast('上传 ' + file.name + ' 失败：' + (e.message || e), 'err'); }
    }
    setUploading(false);
    if (ok) { toast('已上传 ' + ok + ' 张表情', 'ok'); await loadAmbient(true); }
  };
  return h('div', { class: 'card card-pad stack-sm' },
    h('div', { class: 'field-row' },
      h('div', { class: 'field-copy' }, h('span', { class: 'card-title' }, '共享表情库', h('span', { class: 'sec-count' }, ' ' + stickers.length + ' 张')), h('span', { class: 'cf-desc' }, '搭话和回复时可引用的表情图；可上传、自动补标签（视觉识别）或手动改名。')),
      h('div', { class: 'row wrap' },
        h('input', { ref: fileEl, type: 'file', accept: 'image/*', multiple: true, hidden: true, onChange: (e) => { const fs = e.target.files; e.target.value = ''; upload(fs); } }),
        h(Btn, { variant: 'tonal', size: 'sm', icon: 'sparkle', busy: tagging, onClick: autotag }, '自动补标签'),
        h(Btn, { variant: 'primary', size: 'sm', icon: 'upload', busy: uploading, onClick: () => fileEl.current && fileEl.current.click() }, '上传表情')
      )
    ),
    stickers.length ? h(SearchBox, { value: amb.stickerQ, onChange: (v) => patchAmb({ stickerQ: v }), placeholder: '搜索表情标签、来源或上传者', ariaLabel: '搜索表情库' }) : null,
    !stickers.length ? h('div', { class: 'cf-empty-inline' }, '表情库还是空的：在群里引用一张图就能收进来，或点「上传表情」。') : null,
    stickers.length && !shown.length ? h('div', { class: 'cf-empty-inline' }, '没有匹配「' + amb.stickerQ + '」的表情') : null,
    shown.length ? h('div', { class: 'sticker-grid' },
      shown.map((s) => h('button', { key: s.id, type: 'button', class: 'sticker-card', onClick: () => { openSheet({ type: 'sticker', id: s.id, sticker: s }); } },
        h('span', { class: 'sticker-pic' }, h('img', { src: withToken('/api/social/stickers/' + encodeURIComponent(s.id) + '/image?w=180'), alt: s.label || '', loading: 'lazy' })),
        h('span', { class: 'sticker-label ellipsis' }, s.label || '（无标签）'),
        h('span', { class: 'sticker-meta' }, s.label_auto ? '自动' : '手动', s.uses ? ' · 用 ' + s.uses + ' 次' : '')
      ))
    ) : null
  );
}
function useRefFile() {
  const [holder] = useState(() => ({ current: null }));
  return holder;
}

function chatsHtml(d) {
  const chats = d.chats || [];
  if (!chats.length) return h('div', { class: 'card' }, h('div', { class: 'cf-empty-inline', style: { padding: '16px' } }, '还没有搭话记录'));
  return h('div', { class: 'stack-sm' }, chats.map((c) => {
    const lp = c.learn_profile || {};
    const rows = [
      c.group_name ? ['群名', c.group_name] : null,
      (c.bot_name || c.bot_title) ? ['群内身份', (c.bot_name || '（未知）') + (c.bot_title ? ' · 头衔「' + c.bot_title + '」' : '')] : null,
      c.avatar_note ? ['你的头像', c.avatar_note] : null,
      (c.members || []).filter((m) => m.note).length ? ['群友头像', (c.members || []).filter((m) => m.note).slice(0, 4).map((m) => (m.name || m.user) + '：' + m.note).join('；')] : null,
      (c.threads || []).length ? ['最近在聊', c.threads.join('；')] : null,
      (c.lore || []).length ? ['梗与约定', c.lore.join('；')] : null,
      (c.claims || []).length ? ['自己说过', c.claims.join('；')] : null,
      (lp.style || []).length ? ['说话风格', lp.style.join('；')] : null,
      (lp.expressions || []).length ? ['口癖', lp.expressions.join('、')] : null,
      (c.action_log || []).length ? ['群管记录', c.action_log.slice(-6).join('；')] : null,
    ].filter(Boolean);
    return h('details', { key: c.key, class: 'card card-pad amb-chat' },
      h('summary', null, h('b', null, c.key), h('span', { class: 'cf-hint' }, ' 最近发言 ' + cnDateTime((c.last_spoke || 0) * 1000) + ' · 记录 ' + ((c.recent || []).length) + ' 条 · 群管 ' + (c.actions_count || 0) + ' 次')),
      rows.length ? h('div', { style: { marginTop: '8px' } }, rows.map(([k, v]) => h('div', { key: k, class: 'kv-row' }, h('span', { class: 'kv-k' }, k), h('span', { class: 'kv-v' }, v)))) : null,
      (c.notes || []).length ? h('div', { class: 'meta-row', style: { marginTop: '8px' } }, c.notes.map((n, i) => h(Chip, { key: i }, n))) : null,
      h('div', { style: { marginTop: '8px' } }, (c.recent || []).length ? c.recent.map((m, i) => h('div', { key: i, class: 'kv-row' }, h('span', { class: 'kv-k' }, (m.role === 'assistant' ? '知微' : (m.user || '群友')) + ' · ' + cnDateTime((m.ts || 0) * 1000)), h('span', { class: 'kv-v' }, m.text || ''))) : h('div', { class: 'cf-empty-inline' }, '暂无记录'))
    );
  }));
}

function RecordsTab({ d }) {
  const w = d.world || {};
  const mgmt = d.management_groups || [];
  const tiles = [['精力', Number(w.energy || 0).toFixed(2)], ['心情', Number(w.mood || 0).toFixed(2)], ['天气', (w.weather || '—') + (w.temp_c !== undefined ? ' ' + w.temp_c + '°C' : '')], ['日期', w.day || '—'], ['今日发言', (w.spoke_today ?? 0) + ' 次'], ['最近更新', cnDateTime((w.last_tick || 0) * 1000)]];
  return h('div', { class: 'stack' },
    h('div', { class: 'meta-row' },
      h(Chip, { tone: d.scan_enabled ? 'ok' : '', dot: true }, '定时扫群 ' + (d.scan_enabled ? '开' : '关')),
      h(Chip, { tone: d.reflect_enabled ? 'ok' : '', dot: true }, '复盘 ' + (d.reflect_enabled ? '开' : '关')),
      h(Chip, { tone: d.learning_enabled ? 'ok' : '', dot: true }, '风格学习 ' + (d.learning_enabled ? '开' : '关')),
      h(Chip, { tone: mgmt.length ? 'warn' : '', dot: true }, '群管白名单 ' + (mgmt.length ? mgmt.join('、') : '未开启'))
    ),
    h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '8px' } }, '世界与身体状态', h('span', { class: 'sec-count' }, ' world.json')),
      h('div', { class: 'info-grid' }, tiles.map(([k, v]) => h('div', { key: k, class: 'info-tile' }, h('span', null, k), h('b', null, v))))
    ),
    h(StickerGallery, { stickers: d.stickers || [] }),
    h('div', { class: 'sec-head', style: { margin: '4px 2px 0' } }, h('h2', { class: 'sec-title', style: { fontSize: '1.0625rem' } }, '最近搭话记录'), h('span', { class: 'sec-count' }, (d.chats || []).length + ' 个会话')),
    chatsHtml(d)
  );
}

export function AmbientPage() {
  const amb = useStore((s) => s.ambient);
  useEffect(() => { loadAmbient(false); }, []);
  const d = amb.data;
  const tab = amb.tab || 'files';
  const dirtyAny = Object.values(amb.dirty || {}).some(Boolean);
  return h('div', { class: 'stack ambient-page' },
    h(PageHead, { title: '群聊搭话', sub: '人设、本体、群规、语感四个文件可直接编辑并热生效；另可查看世界状态、共享表情库与近期搭话记录', actions: h(Fragment, null, h(Btn, { variant: 'outline', size: 'sm', icon: 'refresh', onClick: () => loadAmbient(false) }, '刷新'), h(Btn, { variant: 'ghost', size: 'sm', icon: 'sliders', onClick: () => openPlugin('ambient', { focus: 'config' }) }, '编辑搭话配置')) }),
    amb.error ? h(Alert, { tone: 'err', icon: 'warn' }, amb.error) : null,
    h(Segmented, { block: true, label: 'ambient 分区', value: tab, onChange: (v) => patchAmb({ tab: v }), items: [{ k: 'files', label: '人设与规则', icon: 'edit', n: dirtyAny ? '•' : null }, { k: 'records', label: '世界与记录', icon: 'pulse' }] }),
    amb.loading && !d ? h(Loading, { text: '正在读取群聊搭话面板…' }) : null,
    d ? (tab === 'records' ? h(RecordsTab, { d }) : h(FilesTab, { d })) : null
  );
}

/* 表情详情弹层 */
export function StickerSheet({ sheet }) {
  const data = useStore((s) => s.ambient.data);
  const st = (data && (data.stickers || []).find((x) => x.id === sheet.id)) || sheet.sticker;
  const [label, setLabel] = useState(st ? (st.label || '') : '');
  const [busy, setBusy] = useState('');
  useEffect(() => {
    const onKey = (e) => { if (e.key === 'Escape') closeSheet(); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);
  if (!st) return h('div', null, h('div', { class: 'scrim', onClick: () => closeSheet() }), h('section', { class: 'sheet auto', role: 'dialog', 'aria-modal': 'true' }, h('div', { class: 'sheet-grip' }), h('header', { class: 'sheet-head' }, h('div', { class: 'sheet-head-main' }, h('h2', { class: 'sheet-title', id: 'sheet-title' }, '表情详情')), h('div', { class: 'sheet-head-actions' }, h(IconBtn, { icon: 'close', label: '关闭', onClick: () => closeSheet() }))), h('div', { class: 'sheet-body' }, h(Empty, { icon: 'photo', title: '找不到这张表情', desc: '它可能已被删除。' }))));
  const src = withToken('/api/social/stickers/' + encodeURIComponent(st.id) + '/image?w=640');
  const save = async () => {
    const v = label.trim();
    if (!v) { toast('标签不能为空', 'err'); return; }
    setBusy('save');
    try { await api('/api/social/stickers/' + encodeURIComponent(st.id), { method: 'PATCH', body: { label: v } }); toast('已保存标签', 'ok'); await loadAmbient(true); }
    catch (e) { toast('保存失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  const del = async () => {
    const ok = await confirmDialog({ title: '删除这张表情？', body: '表情「' + (st.label || st.id) + '」会从共享表情库移除。', confirmLabel: '删除表情', danger: true });
    if (!ok) return;
    setBusy('del');
    try { await api('/api/social/stickers/' + encodeURIComponent(st.id), { method: 'DELETE' }); toast('已删除表情', 'ok'); closeSheet({ force: true }); await loadAmbient(true); }
    catch (e) { toast('删除失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  return h('div', null,
    h('div', { class: 'scrim', onClick: () => closeSheet() }),
    h('section', { class: 'sheet auto', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' },
      h('div', { class: 'sheet-grip' }),
      h('header', { class: 'sheet-head' },
        h('div', { class: 'sheet-head-main' }, h('h2', { class: 'sheet-title', id: 'sheet-title' }, st.label || '表情详情'), h('p', { class: 'sheet-sub' }, (st.label_auto ? '自动标签' : '手动标签') + ' · 使用 ' + (st.uses || 0) + ' 次' + (st.bytes ? ' · ' + fmtSize(st.bytes) : ''))),
        h('div', { class: 'sheet-head-actions' }, h(IconBtn, { icon: 'close', label: '关闭', onClick: () => closeSheet() }))
      ),
      h('div', { class: 'sheet-body stack' },
        h('div', { class: 'sticker-big' }, h('img', { src, alt: st.label || '' })),
        h('div', { class: 'cf-add-row' },
          h('input', { class: 'input', type: 'text', value: label, placeholder: '给表情起个容易想起的标签', 'aria-label': '表情标签', onInput: (e) => setLabel(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); save(); } } }),
          h(Btn, { variant: 'primary', icon: 'save', busy: busy === 'save', disabled: label.trim() === (st.label || '') || !label.trim(), onClick: save }, '保存标签')
        ),
        h('div', { class: 'card card-pad' },
          h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '来源'), h('span', { class: 'kv-v' }, st.source || '—')),
          st.group ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '来自会话'), h('span', { class: 'kv-v' }, st.group)) : null,
          st.from_user ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '上传者'), h('span', { class: 'kv-v' }, st.from_user)) : null,
          st.added_at ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '收录时间'), h('span', { class: 'kv-v num' }, cnDateTime(st.added_at * (st.added_at > 1e12 ? 1 : 1000)))) : null,
          st.width ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '尺寸'), h('span', { class: 'kv-v num' }, st.width + ' × ' + st.height)) : null,
          st.vision_at ? h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '视觉识别'), h('span', { class: 'kv-v num' }, cnDateTime(st.vision_at * 1000))) : null
        ),
        h('div', { class: 'row' }, h(Btn, { variant: 'danger-soft', icon: 'trash', busy: busy === 'del', onClick: del }, '删除表情'))
      )
    )
  );
}
