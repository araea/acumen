/* AI 供应商与房间专页：供应商模型拉取/连通性检测、AI 房间历史浏览与编辑、收件箱。 */
import { h, Fragment, useState, useEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy } from '../core/store.js';
import { openPlugin } from './plugin-sheet.js';
import { api } from '../core/api.js';
import { cnDateTime, fmtSize } from '../core/util.js';
import { Icon } from '../ui/icons.js';
import { Btn, Chip, Segmented, Empty, PageHead, Loading, Alert, Field } from '../ui/primitives.js';

const patchOai = (p) => setS({ oai: { ...getS().oai, ...p } });
const TOOL_LABEL = { off: '无工具', web: '联网', full: '全量' };

async function loadOai(silent) {
  if (!silent) patchOai({ loading: true, error: '' });
  try { const r = await api('/api/plugins/oai/panel/oai_console'); patchOai({ data: r.data || r, error: '', loading: false }); }
  catch (e) { patchOai({ error: e.message || '读取 OAI 面板失败', loading: false }); }
}
async function oaiAction(action, params, confirm) {
  const body = { params: params || {} };
  if (confirm) body.confirm = confirm;
  return api('/api/plugins/oai/panel/oai_console/action/' + action, { method: 'POST', body, timeout: 90000 });
}
async function loadRoom(name, scope, uid) {
  patchOai({ roomEdit: null, roomOriginal: '', roomLoading: true, roomError: '' });
  try { const r = await oaiAction('room_detail', { name, scope: scope || 'public', user_id: uid || '' }); patchOai({ room: r.result || null, roomLoading: false, roomScope: scope || 'public', roomUid: uid || '' }); }
  catch (e) { patchOai({ room: null, roomLoading: false, roomError: e.message || '读取房间失败' }); }
}
async function editRoom(name) {
  await withBusy(async () => {
    try {
      const r = await oaiAction('room_detail', { name, scope: 'public', user_id: '' });
      const room = (r.result && r.result.room) || {};
      patchOai({ roomEdit: { name: room.name || name, description: room.description || '', model: room.model_custom ? (room.model || '') : '', thinking: room.thinking || '', tools: room.tools || 'off', system_prompt: room.system_prompt || '' }, roomOriginal: room.name || name, room: null, roomLoading: false, roomError: '' });
    } catch (e) { toast('读取房间失败：' + (e.message || e), 'err'); }
  });
}

function ProvidersTab({ d }) {
  const oai = useStore((s) => s.oai);
  const [busy, setBusy] = useState('');
  const run = async (op, name) => {
    if (busy) return;
    setBusy(op + ':' + (name || 'all'));
    try {
      const r = await oaiAction(op, name ? { name } : {});
      patchOai({ result: r.result || r });
      await loadOai(true);
      toast(op === 'ping' ? '连通性检测完成' : '模型列表已刷新', 'ok');
    } catch (e) { toast((op === 'ping' ? '检测失败：' : '拉取失败：') + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  const providers = d.providers || [];
  const r = oai.result;
  return h('div', { class: 'stack' },
    h('div', { class: 'row wrap' },
      h(Btn, { variant: 'primary', size: 'sm', icon: 'refresh', busy: busy === 'refresh_models:all', disabled: !!busy || !providers.length, onClick: () => run('refresh_models') }, '拉取全部模型'),
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'pulse', busy: busy === 'ping:all', disabled: !!busy || !providers.length, onClick: () => run('ping') }, 'Ping 全部'),
      h(Btn, { variant: 'ghost', size: 'sm', icon: 'sliders', onClick: () => openPlugin('oai', { focus: 'config' }) }, '编辑 OAI 配置')
    ),
    !providers.length ? h('div', { class: 'card' }, h(Empty, { icon: 'sparkle', title: '还没有配置模型供应商', desc: '点「编辑 OAI 配置」在 providers 里填写 api_base / api_key / models，或在群里用 oai 指令接入。' })) : null,
    r ? h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'card-title' }, '检测结果', h('span', { class: 'sec-count' }, ' ' + (r.ok ? '全部通过' : '有失败') + ' · ' + cnDateTime((r.checked_at || 0) * 1000))),
      (r.providers || []).length ? (r.providers || []).map((x) => h('div', { key: x.name, class: 'oai-result-row' },
        h(Chip, { tone: x.ok ? 'ok' : 'err', dot: true }, x.ok ? '正常' : '失败'),
        h('div', { class: 'row-main' }, h('b', null, x.name), h('span', { class: 'cf-hint' }, x.ok ? ('模型 ' + (x.count || 0) + ' 个 · ' + (x.latency_ms || 0) + ' ms' + (x.preview ? ' · ' + x.preview : '')) : (x.error || '失败')))
      )) : h('div', { class: 'cf-hint' }, r.error || '没有结果')
    ) : null,
    h('div', { class: 'oai-grid' },
      providers.map((p) => h('article', { key: p.name, class: 'card card-pad oai-card' },
        h('div', { class: 'oai-card-head' },
          h('span', { class: 'tile tone-ai' }, h(Icon, { name: 'sparkle' })),
          h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, h('span', null, p.name), h(Chip, { cls: 'chip-xs' }, p.source || '')), h('span', { class: 'row-sub mono' }, p.api_base || '未设置地址')),
          h(Chip, { tone: p.key_set ? 'ok' : 'err', cls: 'chip-xs' }, p.key_set ? '密钥已设置' : '缺少密钥')
        ),
        h('div', { class: 'meta-row' }, h(Chip, null, (p.models_count || 0) + ' 个模型')),
        h('p', { class: 'cf-desc clamp3' }, (p.models || []).length ? p.models.join('、') : '还没有模型列表，点「拉取模型」获取。'),
        h('div', { class: 'row wrap' },
          h(Btn, { variant: 'tonal', size: 'sm', icon: 'refresh', busy: busy === 'refresh_models:' + p.name, disabled: !!busy, onClick: () => run('refresh_models', p.name) }, '拉取模型'),
          h(Btn, { variant: 'outline', size: 'sm', icon: 'pulse', busy: busy === 'ping:' + p.name, disabled: !!busy, onClick: () => run('ping', p.name) }, 'Ping')
        )
      ))
    )
  );
}

function RoomDetailView({ detail }) {
  const room = detail.room || {};
  const users = room.private_users || [];
  const scopePrivate = detail.scope === 'private';
  const switchScope = (scope, uid) => loadRoom(room.name, scope, uid || '');
  const clear = async (scope, uid, label) => {
    const ok = await confirmDialog({ title: label === '清空全部历史' ? '清空全部历史？' : '清空当前历史？', body: label + '会永久删除房间「' + room.name + '」的' + (scope === 'all' ? '公共与全部私聊' : scope === 'private' ? '这一位私聊用户的' : '公共') + '对话记录，无法恢复。', summary: '确认文字：清空历史', confirmLabel: label, danger: true });
    if (!ok) return;
    try { await withBusy(() => oaiAction('room_clear', { name: room.name, scope, user_id: uid || '' }, '清空历史')); toast('已清空历史', 'ok'); await loadRoom(room.name, detail.scope, detail.user_id); await loadOai(true); }
    catch (e) { toast('清空失败：' + (e.message || e), 'err'); }
  };
  const del = async () => {
    const ok = await confirmDialog({ title: '删除房间「' + room.name + '」？', body: '房间与它的全部对话历史都会被删除，无法恢复。', confirmLabel: '删除房间', danger: true });
    if (!ok) return;
    try { await withBusy(() => oaiAction('room_delete', { name: room.name }, '删除房间')); toast('已删除房间 ' + room.name, 'ok'); patchOai({ room: null }); await loadOai(true); }
    catch (e) { toast('删除失败：' + (e.message || e), 'err'); }
  };
  return h('div', { class: 'stack' },
    h('div', { class: 'row wrap' },
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'back', onClick: () => patchOai({ room: null }) }, '返回房间列表'),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'edit', onClick: () => editRoom(room.name) }, '编辑房间'),
      h(Btn, { variant: 'ghost', size: 'sm', icon: 'refresh', onClick: () => loadRoom(room.name, detail.scope, detail.user_id) }, '刷新')
    ),
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'row' }, h('span', { class: 'tile tone-ai' }, h(Icon, { name: 'sparkle' })), h('div', { class: 'row-main' }, h('b', { class: 'card-title' }, room.name || '房间'), h('span', { class: 'cf-hint' }, (room.description || '无描述') + ' · 模型 ' + (room.model || '—') + ' · 工具 ' + (TOOL_LABEL[room.tools] || room.tools || '无工具') + ' · 思考 ' + (room.thinking || '跟随默认'))))
    ),
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'card-title' }, '历史范围', h('span', { class: 'sec-count' }, ' 当前 ' + (detail.total || 0) + ' 条')),
      h('div', { class: 'meta-row' },
        h('button', { type: 'button', class: 'chip-btn chip-btn-sm' + (!scopePrivate ? ' on' : ''), onClick: () => switchScope('public') }, '公共历史 ' + (room.public_count || 0) + ' 条'),
        users.slice(0, 20).map((u) => h('button', { key: u.user_id, type: 'button', class: 'chip-btn chip-btn-sm' + (scopePrivate && detail.user_id === u.user_id ? ' on' : ''), onClick: () => switchScope('private', u.user_id) }, u.user_id + ' · ' + u.count + ' 条')),
        !users.length ? h('span', { class: 'cf-hint' }, '暂无私聊历史') : null
      ),
      detail.truncated ? h('p', { class: 'cf-hint' }, '仅显示最近 200 条，共 ' + (detail.total || 0) + ' 条。') : null,
      h('div', { class: 'oai-msgs' },
        (detail.messages || []).length ? detail.messages.map((m, i) => h('div', { key: i, class: 'oai-msg ' + (m.role === 'user' ? 'user' : 'assistant') },
          h('div', { class: 'oai-msg-head' }, h('b', null, m.role === 'user' ? '用户' : '知微'), h('span', { class: 'num' }, cnDateTime((m.timestamp || 0) * 1000) + (m.from ? ' · ' + m.from : '')), (m.images || []).length ? h(Chip, { cls: 'chip-xs' }, '图 ' + m.images.length) : null),
          h('div', { class: 'oai-msg-body' }, m.content || '')
        )) : h('div', { class: 'cf-empty-inline' }, '这个范围还没有对话记录')
      )
    ),
    h('div', { class: 'row wrap' },
      h(Btn, { variant: 'danger-soft', size: 'sm', icon: 'trash', onClick: () => clear(scopePrivate ? 'private' : 'public', detail.user_id, '清空当前历史') }, '清空当前历史'),
      h(Btn, { variant: 'danger-soft', size: 'sm', icon: 'trash', onClick: () => clear('all', '', '清空全部历史') }, '清空全部历史'),
      h(Btn, { variant: 'danger', size: 'sm', icon: 'trash', onClick: del }, '删除房间')
    )
  );
}

function RoomEditor({ d }) {
  const oai = useStore((s) => s.oai);
  const f = oai.roomEdit;
  const set = (k, v) => patchOai({ roomEdit: { ...getS().oai.roomEdit, [k]: v } });
  const [busy, setBusy] = useState(false);
  const save = async () => {
    const params = { original_name: oai.roomOriginal || '', name: (f.name || '').trim(), description: (f.description || '').trim(), model: (f.model || '').trim(), thinking: f.thinking || '', tools: f.tools || 'off', system_prompt: f.system_prompt || '' };
    if (!params.name) { toast('请填写房间名', 'err'); return; }
    setBusy(true);
    try {
      const r = await oaiAction('room_save', params);
      patchOai({ roomEdit: null, roomOriginal: '', room: null });
      await loadOai(true);
      toast((r.result && r.result.created) ? '已创建房间 ' + params.name : '已保存房间 ' + params.name, 'ok');
    } catch (e) { toast('保存失败：' + (e.message || e), 'err'); }
    finally { setBusy(false); }
  };
  return h('div', { class: 'stack' },
    h('div', { class: 'sec-head', style: { margin: '0 2px 4px' } }, h('h2', { class: 'sec-title', style: { fontSize: '1.0625rem' } }, oai.roomOriginal ? '编辑房间 · ' + oai.roomOriginal : '新建房间'), h('span', { class: 'sec-count' }, '名称 1–7 字，保存后立即生效')),
    h('div', { class: 'card card-pad stack' },
      h(Field, { label: '房间名' }, h('input', { class: 'input', type: 'text', maxlength: 7, value: f.name || '', placeholder: '例如 管家大人', autocomplete: 'off', onInput: (e) => set('name', e.target.value) })),
      h(Field, { label: '描述' }, h('input', { class: 'input', type: 'text', maxlength: 160, value: f.description || '', placeholder: '显示在房间列表里的一句话', onInput: (e) => set('description', e.target.value) })),
      h(Field, { label: '模型', desc: '留空跟随默认：' + (d.effective_default_model || d.default_model || '—') + '；可写 供应商/模型' }, h('input', { class: 'input mono', type: 'text', maxlength: 120, value: f.model || '', placeholder: '供应商/模型', onInput: (e) => set('model', e.target.value) })),
      h('div', { class: 'form-grid' },
        h(Field, { label: '思考强度' }, h('select', { class: 'select', value: f.thinking || '', onChange: (e) => set('thinking', e.target.value) }, [['', '跟随默认'], ['off', 'off'], ['minimal', 'minimal'], ['low', 'low'], ['medium', 'medium'], ['high', 'high'], ['xhigh', 'xhigh'], ['max', 'max']].map(([v, l]) => h('option', { key: v, value: v }, l)))),
        h(Field, { label: '工具档位' }, h('select', { class: 'select', value: f.tools || 'off', onChange: (e) => set('tools', e.target.value) }, [['off', 'off · 无工具'], ['web', 'web · 联网搜索与读取'], ['full', 'full · 全量智能体']].map(([v, l]) => h('option', { key: v, value: v }, l))))
      ),
      h(Field, { label: '系统提示词' }, h('textarea', { class: 'textarea', rows: 7, value: f.system_prompt || '', placeholder: '这间房的人格与做事方式', onInput: (e) => set('system_prompt', e.target.value) })),
      h('div', { class: 'row wrap' }, h(Btn, { variant: 'primary', icon: 'save', busy, onClick: save }, '保存房间'), h(Btn, { variant: 'tonal', onClick: () => patchOai({ roomEdit: null, roomOriginal: '' }) }, '取消'))
    )
  );
}

function RoomsTab({ d }) {
  const oai = useStore((s) => s.oai);
  if (oai.roomEdit) return h(RoomEditor, { d });
  if (oai.roomLoading) return h('div', { class: 'card' }, h(Loading, { text: '正在读取房间历史…' }));
  if (oai.roomError) return h('div', { class: 'card' }, h(Empty, { icon: 'warn', title: '读取房间失败', desc: oai.roomError, children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => patchOai({ room: null, roomError: '' }) }, '返回') }));
  if (oai.room) return h(RoomDetailView, { detail: oai.room });
  const rooms = d.room_list || [];
  return h('div', { class: 'stack' },
    h('div', { class: 'row wrap' },
      h(Btn, { variant: 'primary', size: 'sm', icon: 'plus', onClick: () => patchOai({ roomEdit: { name: '', description: '', model: '', thinking: '', tools: 'off', system_prompt: '' }, roomOriginal: '' }) }, '新建房间'),
      h(Btn, { variant: 'ghost', size: 'sm', icon: 'refresh', onClick: () => loadOai(true) }, '刷新')
    ),
    !rooms.length ? h('div', { class: 'card' }, h(Empty, { icon: 'chat', title: '还没有 AI 房间', desc: '点「新建房间」，或在群里发 ##名称 创建。房间里发「房间名 内容」对话，公共历史与每个私聊用户独立保存。' })) : null,
    h('div', { class: 'oai-grid' },
      rooms.map((r) => h('article', { key: r.name, class: 'card card-pad oai-card' },
        h('div', { class: 'oai-card-head' },
          h('span', { class: 'tile tone-ai' }, h(Icon, { name: 'chat' })),
          h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, h('span', null, r.name), h(Chip, { cls: 'chip-xs' }, r.model_custom ? r.model : '默认模型'), h(Chip, { cls: 'chip-xs' }, '工具 ' + (TOOL_LABEL[r.tools] || r.tools || '无'))), r.description ? h('span', { class: 'row-sub' }, r.description) : null)
        ),
        h('div', { class: 'meta-row' }, h(Chip, null, '公共 ' + (r.public_count || 0) + ' 条'), h(Chip, null, '私聊 ' + ((r.private_users || []).length) + ' 人 · ' + (r.private_total || 0) + ' 条'), r.thinking ? h(Chip, { cls: 'chip-xs' }, '思考 ' + r.thinking) : null, h('span', { class: 'cf-hint' }, '最近 ' + cnDateTime((r.public_last_at || 0) * 1000))),
        h('div', { class: 'row wrap' },
          h(Btn, { variant: 'tonal', size: 'sm', icon: 'history', onClick: () => loadRoom(r.name, 'public', '') }, '查看历史'),
          h(Btn, { variant: 'outline', size: 'sm', icon: 'edit', onClick: () => editRoom(r.name) }, '编辑')
        )
      ))
    )
  );
}

function InboxTab({ d }) {
  const [busy, setBusy] = useState(false);
  const files = d.inbox || [];
  const clear = async () => {
    const ok = await confirmDialog({ title: '清理收件箱？', body: '收件箱里的 ' + files.length + ' 个文件会被删除，无法恢复。', confirmLabel: '清理收件箱', danger: true });
    if (!ok) return;
    setBusy(true);
    try { await withBusy(() => oaiAction('inbox_clear', {}, '清理收件箱')); toast('收件箱已清空', 'ok'); await loadOai(true); }
    catch (e) { toast('清理失败：' + (e.message || e), 'err'); }
    finally { setBusy(false); }
  };
  return h('div', { class: 'card card-pad stack-sm' },
    h('div', { class: 'field-row' },
      h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, '收件箱'), h('span', { class: 'cf-desc' }, '房间收到的文件保存在 data/oai/inbox/；共 ' + files.length + ' 个文件')),
      h('div', { class: 'row' }, h(Btn, { variant: 'ghost', size: 'sm', icon: 'refresh', onClick: () => loadOai(true) }, '刷新'), h(Btn, { variant: 'danger-soft', size: 'sm', icon: 'trash', busy, disabled: !files.length, onClick: clear }, '清理收件箱'))
    ),
    files.length ? files.map((f) => h('div', { key: f.name, class: 'kv-row' }, h('span', { class: 'kv-k mono' }, f.name), h('span', { class: 'kv-v num' }, fmtSize(f.size) + ' · ' + cnDateTime((f.mtime || 0) * 1000)))) : h('div', { class: 'cf-empty-inline' }, '收件箱是空的')
  );
}

export function OaiPage() {
  const oai = useStore((s) => s.oai);
  useEffect(() => { loadOai(false); }, []);
  const d = oai.data;
  const tab = oai.tab || 'providers';
  const rooms = d ? (d.room_list || []).length : 0;
  const inbox = d ? (d.inbox || []).length : 0;
  return h('div', { class: 'stack oai-page' },
    h(PageHead, { title: 'AI 供应商与房间', sub: d ? ('默认模型 ' + (d.effective_default_model || d.default_model || '—') + ' · ' + rooms + ' 间房 · 收件箱 ' + inbox + ' 个文件；密钥只显示是否已设置、不回显') : '模型供应商、群聊 AI 房间与收件箱', actions: h(Btn, { variant: 'outline', size: 'sm', icon: 'refresh', onClick: () => loadOai(false) }, '刷新') }),
    oai.error ? h(Alert, { tone: 'err', icon: 'warn' }, oai.error) : null,
    h(Segmented, { block: true, label: 'OAI 分区', value: tab, onChange: (v) => patchOai({ tab: v }), items: [{ k: 'providers', label: '供应商', icon: 'sparkle', n: d ? (d.providers || []).length : null }, { k: 'rooms', label: '房间', icon: 'chat', n: d ? rooms : null }, { k: 'inbox', label: '收件箱', icon: 'archive', n: d ? inbox : null }] }),
    oai.loading && !d ? h(Loading, { text: '正在读取 AI 房间与供应商…' }) : null,
    d ? (tab === 'rooms' ? h(RoomsTab, { d }) : tab === 'inbox' ? h(InboxTab, { d }) : h(ProvidersTab, { d })) : null
  );
}
