/* 审计记录 & 配置备份（查看差异并恢复）。 */
import { h, useState, useEffect, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy } from '../core/store.js';
import { refreshState } from '../core/data.js';
import { api } from '../core/api.js';
import { norm, queryTerms, matchAll, cnDateTime, cnTime, fmtSize, relTime, highlightParts } from '../core/util.js';
import { Icon } from '../ui/icons.js';
import { Btn, SearchBox, Empty, PageHead, Loading, Chip, IconBtn, Spinner } from '../ui/primitives.js';

async function loadAudit(silent) {
  if (!silent) setS({ audit: { ...getS().audit, loading: true, error: '' } });
  try { const d = await api('/api/audit?limit=300'); setS({ audit: { ...getS().audit, items: d.items || [], loading: false, error: '' } }); }
  catch (e) { setS({ audit: { ...getS().audit, loading: false, error: e.message || '读取失败' } }); }
}

const ACTION_LABEL = {
  'config:update': ['修改配置', 'sliders'], 'config:reset': ['重置配置', 'sliders'], 'config:backup': ['创建备份', 'save'], 'config:restore': ['恢复备份', 'history'],
  'config:sync-field': ['同步密钥字段', 'key'], 'cache:clear': ['清理缓存', 'trash'], 'power.restart': ['重启服务', 'power'], 'power.stop': ['停止服务', 'power'],
  'plugins.batch_install': ['批量安装/更新', 'download'], 'plugins.batch_uninstall': ['批量卸载', 'trash'], 'update:core': ['升级核心', 'update'], 'update:core_rollback': ['回退核心', 'history'],
};
function actionMeta(action) {
  const a = String(action || '');
  if (ACTION_LABEL[a]) return ACTION_LABEL[a];
  if (a.startsWith('panel:')) return ['面板操作 · ' + a.slice(6), 'layout'];
  if (a.startsWith('config:')) return ['配置 · ' + a.slice(7), 'sliders'];
  if (a.startsWith('plugin')) return ['插件操作', 'grid'];
  if (a.startsWith('update')) return ['更新', 'update'];
  return [a || '操作', 'pulse'];
}

export function AuditPage() {
  const audit = useStore((s) => s.audit);
  useEffect(() => { loadAudit(false); }, []);
  const terms = queryTerms(audit.q);
  const items = useMemo(() => {
    const list = audit.items || [];
    if (!terms.length) return list;
    return list.filter((it) => { const hay = norm([it.actor, it.action, it.detail, ...actionMeta(it.action)].join(' ')); return matchAll(hay, terms); });
  }, [audit.items, audit.q]);
  return h('div', { class: 'stack' },
    h(PageHead, { title: '审计记录', sub: audit.items ? ('最近 ' + audit.items.length + ' 条操作留痕' + (terms.length ? ' · 匹配 ' + items.length + ' 条' : '')) : '每一次配置与操作都会留痕', actions: h(IconBtn, { icon: 'refresh', label: '刷新审计记录', onClick: () => loadAudit(false), cls: audit.loading ? 'spin' : '' }) }),
    h(SearchBox, { value: audit.q, onChange: (v) => setS({ audit: { ...getS().audit, q: v } }), placeholder: '筛选操作者、动作或详情', ariaLabel: '筛选审计记录' }),
    audit.loading && !audit.items ? h(Loading, { text: '正在读取审计记录…' }) : null,
    audit.error ? h('div', { class: 'card' }, h(Empty, { icon: 'warn', title: '读取审计记录失败', desc: audit.error, children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => loadAudit(false) }, '重试') })) : null,
    !audit.loading && audit.items && !items.length ? h('div', { class: 'card' }, h(Empty, { icon: 'archive', title: terms.length ? '没有匹配的记录' : '还没有审计记录', desc: terms.length ? '换个关键词试试。' : '保存配置、安装插件或启停服务后，会在这里留下记录。' })) : null,
    items.length ? h('div', { class: 'card list audit-list' },
      items.map((it, i) => {
        const [label, icon] = actionMeta(it.action);
        return h('div', { key: it.id != null ? it.id : i, class: 'list-row audit-row' },
          h('span', { class: 'tile tile-sm' }, h(Icon, { name: icon })),
          h('span', { class: 'row-main' },
            h('span', { class: 'row-title' }, h('span', null, label), it.actor ? h(Chip, { cls: 'chip-xs' }, it.actor) : null),
            it.detail ? h('span', { class: 'row-sub two' }, it.detail) : null
          ),
          h('span', { class: 'row-trail audit-time' }, h('span', { class: 'num' }, relTime(it.ts)), h('span', { class: 'cf-hint num', title: cnDateTime(it.ts * 1000) }, cnTime(it.ts)))
        );
      })
    ) : null
  );
}

/* ---------- 配置备份 ---------- */
const REASON_LABEL = { manual: '手动备份', 'pre-restore': '恢复前自动备份', auto: '自动备份', 'pre-update': '更新前自动备份', 'pre-import': '导入前自动备份' };
const reasonLabel = (r) => REASON_LABEL[r] || (String(r || '').replace(/^auto-/, '自动 · ') || '备份');

async function loadBackups(silent) {
  if (!silent) setS({ backups: { ...getS().backups, loading: true, error: '' } });
  try { const d = await api('/api/config/backups'); setS({ backups: { ...getS().backups, list: d.backups || [], loading: false, error: '' } }); }
  catch (e) { setS({ backups: { ...getS().backups, loading: false, error: e.message || '读取备份失败' } }); }
}

function DiffDialog({ detail, onClose, onRestore }) {
  useEffect(() => {
    const onKey = (e) => { if (e.key === 'Escape') onClose(); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);
  const diff = (detail.diff || []).slice(0, 600);
  const adds = (detail.diff || []).filter((d) => d.op === 'add').length, dels = (detail.diff || []).filter((d) => d.op === 'del').length;
  return h('div', null,
    h('div', { class: 'scrim modal-scrim', onClick: onClose }),
    h('div', { class: 'dialog diff-dialog', role: 'dialog', 'aria-modal': 'true', 'aria-label': '备份差异对比' },
      h('h2', { class: 'dialog-title' }, '与当前配置对比'),
      h('p', { class: 'dialog-body' }, cnDateTime(detail.meta && detail.meta.created_at) + ' · ' + reasonLabel(detail.meta && detail.meta.reason) + ' · 新增 ' + adds + ' 行 · 删除 ' + dels + ' 行' + ((detail.diff || []).length > 600 ? ' · 仅显示前 600 行' : '')),
      h('div', { class: 'diff-code mono' }, diff.map((d, i) => h('div', { key: i, class: 'diff-line ' + d.op }, h('span', { class: 'diff-op' }, d.op === 'add' ? '+' : d.op === 'del' ? '-' : ' '), d.text))),
      h('div', { class: 'dialog-actions' },
        h('button', { class: 'btn btn-tonal', type: 'button', onClick: onClose }, '关闭'),
        h('button', { class: 'btn btn-primary', type: 'button', onClick: onRestore }, '恢复到这个备份')
      )
    )
  );
}

export function BackupsPage() {
  const backups = useStore((s) => s.backups);
  useEffect(() => { loadBackups(false); }, []);
  const busy = backups.busy;
  const create = async () => {
    if (busy) return;
    setS({ backups: { ...getS().backups, busy: true } });
    try { const r = await withBusy(() => api('/api/config/backups', { method: 'POST', body: { reason: 'manual' } })); toast(r.backup ? '已创建备份 ' + r.backup : '已创建备份', 'ok'); if (r.backups) setS({ backups: { ...getS().backups, list: r.backups } }); else await loadBackups(true); }
    catch (e) { toast('备份失败：' + (e.message || e), 'err'); }
    finally { setS({ backups: { ...getS().backups, busy: false } }); }
  };
  const openDiff = async (b) => {
    setS({ backups: { ...getS().backups, detail: null, detailError: '' } });
    try { const d = await withBusy(() => api('/api/config/backups/' + encodeURIComponent(b.id))); setS({ backups: { ...getS().backups, detail: d } }); }
    catch (e) { toast('读取差异失败：' + (e.message || e), 'err'); }
  };
  const restore = async (b) => {
    const ok = await confirmDialog({ title: '恢复到这个备份？', body: '恢复前会自动为当前配置再创建一份备份，然后热加载并重连账号。', summary: cnDateTime(b.created_at || (b.meta && b.meta.created_at)) + ' · ' + reasonLabel(b.reason || (b.meta && b.meta.reason)), confirmLabel: '恢复备份' });
    if (!ok) return;
    try {
      await withBusy(() => api('/api/config/backups/' + encodeURIComponent(b.id) + '/restore', { method: 'POST' }));
      toast('已恢复备份并重新加载配置', 'ok');
      setS({ backups: { ...getS().backups, detail: null } });
      await loadBackups(true);
      await refreshState(true);
    } catch (e) { toast('恢复失败：' + (e.message || e), 'err'); }
  };
  const list = backups.list || [];
  return h('div', { class: 'stack' },
    h(PageHead, { title: '配置备份', sub: list.length ? ('共 ' + list.length + ' 份备份 · 每次保存设置都会自动生成' ) : '每次保存设置都会自动生成一份快照', actions: [h(Btn, { key: 'c', variant: 'primary', size: 'sm', icon: 'save', busy, onClick: create }, '立即备份')] }),
    backups.error ? h('div', { class: 'card' }, h(Empty, { icon: 'warn', title: '读取备份失败', desc: backups.error, children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => loadBackups(false) }, '重试') })) : null,
    backups.loading && !backups.list ? h(Loading, { text: '正在读取备份…' }) : null,
    !backups.loading && backups.list && !list.length ? h('div', { class: 'card' }, h(Empty, { icon: 'archive', title: '还没有备份', desc: '点击「立即备份」创建第一份配置快照。' })) : null,
    list.length ? h('div', { class: 'card list' },
      list.map((b) => {
        const created = b.created_at || (b.meta && b.meta.created_at) || 0;
        return h('div', { key: b.id, class: 'list-row backup-row' },
          h('span', { class: 'tile tile-sm tone-system' }, h(Icon, { name: 'archive' })),
          h('span', { class: 'row-main' },
            h('span', { class: 'row-title' }, h('span', null, reasonLabel(b.reason)), h(Chip, { cls: 'chip-xs' }, fmtSize(b.size)), h('span', { class: 'cf-hint' }, relTime(Math.floor(created / 1000)))),
            h('span', { class: 'row-sub mono' }, cnDateTime(created) + ' · ' + b.id)
          ),
          h('span', { class: 'row-trail' },
            h(Btn, { variant: 'ghost', size: 'sm', icon: 'eye', onClick: () => openDiff(b) }, '差异'),
            h(Btn, { variant: 'tonal', size: 'sm', icon: 'history', onClick: () => restore(b) }, '恢复')
          )
        );
      })
    ) : null,
    backups.detail ? h(DiffDialog, { detail: backups.detail, onClose: () => setS({ backups: { ...getS().backups, detail: null } }), onRestore: () => restore(backups.detail.meta || { id: backups.detail.id }) }) : null
  );
}
