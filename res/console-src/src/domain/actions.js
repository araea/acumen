/* 插件生命周期等写操作（供功能库、插件详情、更新页共用）。 */
import { api } from '../core/api.js';
import { refreshState } from '../core/data.js';
import { toast, confirmDialog, getS, setS } from '../core/store.js';
import { fmtSize } from '../core/util.js';

export async function setFeatureEnabled(featureId, enabled) {
  await api('/api/plugins/' + encodeURIComponent(featureId) + '/enable', { method: 'POST', body: { enabled: !!enabled } });
  await refreshState();
}

export async function lockPlugin(id, pinned) {
  const r = await api('/api/plugins/' + encodeURIComponent(id) + '/lock', { method: 'POST', body: { pinned: !!pinned } });
  await refreshState();
  return r;
}

export async function removePlugin(id, name) {
  const ok = await confirmDialog({ title: '卸载「' + (name || id) + '」？', body: '插件会从知微移除，它的配置与数据会保留在实例目录中。', confirmLabel: '卸载插件', danger: true });
  if (!ok) return false;
  try {
    await api('/api/plugins/' + encodeURIComponent(id) + '/remove', { method: 'POST' });
    toast('已卸载 ' + (name || id), 'ok');
    await refreshState();
    return true;
  } catch (e) { toast('卸载失败：' + (e.message || e), 'err'); return false; }
}

export async function rollbackPlugin(id, name) {
  const ok = await confirmDialog({ title: '回退「' + (name || id) + '」？', body: '将恢复到上一个已安装的版本，当前版本会被替换。', confirmLabel: '回退到上一版本' });
  if (!ok) return false;
  try {
    const r = await api('/api/plugins/' + encodeURIComponent(id) + '/rollback', { method: 'POST' });
    toast('已回退：' + (r.outcome ? (typeof r.outcome === 'string' ? r.outcome : JSON.stringify(r.outcome)) : '完成'), 'ok');
    await refreshState(true);
    return true;
  } catch (e) { toast('回退失败：' + (e.message || e), 'err'); return false; }
}

export function permConfirmLines(pkg, entry) {
  const lines = [];
  const perms = (entry && entry.permissions) || [];
  if (perms.length) lines.push('需要 ' + perms.length + ' 项能力：' + perms.map((p) => p).join('、'));
  if (entry && entry.size) lines.push('安装包 ' + fmtSize(entry.size));
  return lines.join('\n');
}

/* 安装或更新到目录里的目标版本（带确认，列出新增权限/跨主版本信息）。 */
export async function installOrUpdate(entry, pkg) {
  const updating = !!pkg;
  const major = updating && entry && entry.version && pkg.version && String(entry.version).split('.')[0] !== String(pkg.version).split('.')[0];
  const extra = [];
  if (major) extra.push('跨主版本升级：' + pkg.version + ' → ' + entry.version + '，可能有不兼容改动');
  if (entry.permissions && entry.permissions.length) extra.push('声明能力：' + entry.permissions.join('、'));
  if (entry.size) extra.push('安装包大小：' + fmtSize(entry.size));
  if (entry.target) extra.push('平台目标：' + entry.target);
  const ok = await confirmDialog({
    title: (updating ? '更新「' : '安装「') + (entry.display_name || entry.id) + '」' + (updating ? ' ' + pkg.version + ' → ' + entry.version : ' ' + entry.version) + '？',
    body: updating ? '更新后新版本立即生效，配置保持不变。' : '安装后插件默认不启用，可在详情里打开功能开关或继续配置。',
    summary: extra.join('\n'), confirmLabel: updating ? '更新' : '安装',
  });
  if (!ok) return { ok: false };
  try {
    const r = await api('/api/update/apply', { method: 'POST', body: { id: entry.id, accept_major: true } });
    const rep = r.report || {};
    const applied = (rep.applied || []).find((x) => x.id === entry.id) || (rep.applied || [])[0];
    const skipped = (rep.skipped || []).find((x) => x.id === entry.id);
    if (applied) toast((updating ? '已更新 ' : '已安装 ') + (entry.display_name || entry.id) + ' ' + (applied.version || entry.version || ''), 'ok');
    else if (skipped) toast('已跳过：' + (skipped.reason || '未满足条件'), 'default');
    else toast('操作已完成', 'ok');
    await refreshState(true);
    return { ok: true, applied, skipped };
  } catch (e) { toast((updating ? '更新失败：' : '安装失败：') + (e.message || e), 'err'); return { ok: false, error: e }; }
}

export async function batchAction(action, ids, acceptMajor) {
  try {
    const r = await api('/api/plugins/batch', { method: 'POST', body: { action, ids, accept_major: !!acceptMajor } });
    await refreshState(true);
    return r;
  } catch (e) { toast('批量操作失败：' + (e.message || e), 'err'); return null; }
}

export function batchSkipLabel(reason) {
  return ({
    up_to_date: '已是最新', major_upgrade_requires_confirmation: '跨主版本需确认', permission_change_requires_confirmation: '权限变化需确认',
    not_installed: '尚未安装', not_in_catalog: '目录中没有', download_failed: '下载失败', install_failed: '安装失败',
    platform_mismatch: '平台不匹配', pinned: '已锁定版本',
  })[reason] || reason || '已跳过';
}
