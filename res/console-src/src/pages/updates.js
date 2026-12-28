/* 更新与版本：检查更新、控制台热更新、宿主核心升级/回退、插件更新与锁版、自动更新策略。 */
import { h, Fragment, useState } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy } from '../core/store.js';
import { refreshState, updateEntries, sectionOf, sectionIcon, pluginById } from '../core/data.js';
import { api } from '../core/api.js';
import { verCmp, cnDateTime, relTime, fmtSize, fmtNum } from '../core/util.js';
import { installOrUpdate, lockPlugin, batchAction, batchSkipLabel } from '../domain/actions.js';
import { Icon } from '../ui/icons.js';
import { Btn, Switch, Chip, Empty, PageHead, SectionHead, Loading, Alert, IconBtn, KV } from '../ui/primitives.js';

function versionCard({ title, icon, tone, current, remoteVersion, remoteError, children, status }) {
  return h('div', { class: 'card card-pad ver-card' },
    h('div', { class: 'row' },
      h('span', { class: 'tile tone-' + tone }, h(Icon, { name: icon })),
      h('div', { class: 'row-main' }, h('b', { class: 'ver-title' }, title), h('span', { class: 'cf-hint mono' }, 'v' + (current || '—'))),
      status || null
    ),
    children,
    remoteError ? h('div', { class: 'cf-hint', style: { marginTop: '6px' } }, '远端检查提示：' + remoteError) : null
  );
}

function UpdateRow({ pkg, entry }) {
  const [busy, setBusy] = useState(false);
  const [lockBusy, setLockBusy] = useState(false);
  const sec = sectionOf(pkg);
  const major = String(entry.version || '').split('.')[0] !== String(pkg.version || '').split('.')[0];
  const newPerms = (entry.permissions || []).filter((p) => !(pkg.permissions || []).includes(p));
  return h('div', { class: 'list-row update-row' },
    h('span', { class: 'tile tone-' + sec }, h(Icon, { name: sectionIcon(sec) })),
    h('span', { class: 'row-main' },
      h('span', { class: 'row-title' }, h('span', null, pkg.display_name || pkg.id),
        h('span', { class: 'ver-pill mono' }, pkg.version + ' → ' + entry.version),
        major ? h(Chip, { tone: 'warn', cls: 'chip-xs' }, '跨主版本') : null,
        newPerms.length ? h(Chip, { tone: 'info', cls: 'chip-xs' }, '新增 ' + newPerms.length + ' 项能力') : null,
        pkg.pinned ? h(Chip, { cls: 'chip-xs', icon: 'lock' }, '已锁版') : null
      ),
      h('span', { class: 'row-sub' }, entry.tagline || pkg.tagline || pkg.summary || '')
    ),
    h('span', { class: 'row-trail' },
      h(IconBtn, { icon: pkg.pinned ? 'unlock' : 'lock', label: pkg.pinned ? '解除锁版' : '锁定版本（自动更新跳过）', on: !!pkg.pinned, busy: lockBusy, onClick: async () => { if (lockBusy) return; setLockBusy(true); try { await lockPlugin(pkg.id, !pkg.pinned); toast(pkg.pinned ? '已解除锁定' : '已锁定版本，自动更新将跳过它', 'ok'); } catch (e) { toast(e.message || '操作失败', 'err'); } finally { setLockBusy(false); } } }),
      h(Btn, { variant: 'primary', size: 'sm', icon: 'update', busy, onClick: async () => { setBusy(true); await installOrUpdate(entry, pkg); setBusy(false); } }, '更新')
    )
  );
}

export function UpdatesPage() {
  const data = useStore((s) => s.data);
  const applying = useStore((s) => s.updates.applying);
  const [checking, setChecking] = useState(false);
  const [busy, setBusy] = useState('');
  const [adv, setAdv] = useState(false);
  if (!data) return h('div', { class: 'stack' }, h(PageHead, { title: '更新与版本' }), h(Loading, { text: '正在读取版本信息…' }));
  const remote = data.update_remote || {};
  const status = data.update_status || {};
  const host = data.host || {};
  const cfg = data.update || {};
  const updates = updateEntries(data).filter((x) => x.kind === 'update');
  const consoleCur = data.console_version || '—';
  const hostCur = host.version || '—';
  const remoteConsole = remote.console || null;
  const remoteCore = remote.core || null;
  const consoleNewer = !!(remoteConsole && remoteConsole.version && remoteConsole.version !== '未安装' && consoleCur !== '开发资源' && verCmp(remoteConsole.version, consoleCur) > 0);
  const coreNewer = !!(remoteCore && remoteCore.version && verCmp(remoteCore.version, hostCur) > 0);
  const pending = data.core_update || null;
  const cStatus = status.console || null, kStatus = status.core || null;

  const check = async () => {
    if (checking) return;
    setChecking(true);
    try {
      const r = await withBusy(() => api('/api/update/check', { method: 'POST', timeout: 90000 }));
      await refreshState(true);
      const rep = (r && r.report) || {};
      const pkgs = (rep.packages || []).length;
      toast('检查完成：' + (pkgs ? '发现 ' + pkgs + ' 项可更新' : '所有插件均为最新') + (rep.console && rep.console.version ? ' · 控制台 ' + rep.console.version : '') + (rep.core && rep.core.version ? ' · 核心 ' + rep.core.version : ''), 'ok');
    } catch (e) { toast('检查更新失败：' + (e.message || e), 'err'); }
    finally { setChecking(false); }
  };

  const updateConsole = async () => {
    const ok = await confirmDialog({ title: '更新控制台页面到 v' + (remoteConsole && remoteConsole.version) + '？', body: '控制台资源会从更新源下载、验签并原子替换，无需重启宿主；完成后页面会自动刷新。', confirmLabel: '更新控制台' });
    if (!ok) return;
    setBusy('console');
    try {
      const r = await withBusy(() => api('/api/update/console', { method: 'POST', timeout: 120000 }));
      const rep = (r && r.report) || {};
      if (rep.updated) { toast('控制台已更新到 ' + (rep.version || '新版本') + '，即将刷新页面', 'ok'); await refreshState(true); setTimeout(() => { try { location.reload(); } catch (e) {} }, 900); }
      else toast(rep.up_to_date ? '控制台已经是最新版本' : ('未更新：' + (rep.reason || '更新源没有新版本')), 'default');
    } catch (e) { toast('更新控制台失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };

  const updateCore = async () => {
    const ok = await confirmDialog({ title: '升级宿主核心到 v' + (remoteCore && remoteCore.version) + '？', body: '将下载新核心、校验签名并替换可执行文件，随后自动重启知微（约数秒）。新核心若未通过健康检查会自动回退。', summary: remoteCore && remoteCore.size ? ('下载 ' + fmtSize(remoteCore.size)) : '', confirmLabel: '下载并升级' });
    if (!ok) return;
    setBusy('core');
    try {
      const r = await withBusy(() => api('/api/update/core', { method: 'POST', timeout: 180000 }));
      const rep = (r && r.report) || {};
      toast(rep.restarting ? '核心已升级到 ' + (rep.version || '新版本') + '，正在重启知微…' : '核心已安装，需要手动重启后生效', 'ok');
      await refreshState(true);
    } catch (e) { toast('升级核心失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };

  const rollbackCore = async () => {
    const ok = await confirmDialog({ title: '回退到上一个宿主核心？', body: '会恢复之前的可执行文件并重启知微。', confirmLabel: '回退并重启' });
    if (!ok) return;
    setBusy('rollback');
    try {
      const r = await withBusy(() => api('/api/update/core/rollback', { method: 'POST', timeout: 120000 }));
      const rep = (r && r.report) || {};
      toast('已回退：' + (rep.from || '当前') + ' → ' + (rep.to || '上一版本') + (rep.restarting ? '，正在重启…' : ''), 'ok');
      await refreshState(true);
    } catch (e) { toast('回退失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };

  const updateAll = async () => {
    if (!updates.length || applying) return;
    const ok = await confirmDialog({ title: '一键更新 ' + updates.length + ' 个插件？', body: '跨主版本升级与新增权限的插件会自动跳过，可在列表里逐个确认更新。', summary: updates.map((u) => u.pkg.display_name || u.pkg.id).join('、'), confirmLabel: '开始更新' });
    if (!ok) return;
    setS({ updates: { ...getS().updates, applying: 'all' } });
    const r = await batchAction('install', updates.map((u) => u.pkg.id), false);
    setS({ updates: { ...getS().updates, applying: '' } });
    if (!r) return;
    const applied = (r.applied || []).length, skipped = r.skipped || [];
    toast('已更新 ' + applied + ' 项' + (skipped.length ? '，跳过 ' + skipped.length + ' 项（' + batchSkipLabel(skipped[0].reason) + '）' : ''), skipped.length ? 'default' : 'ok');
  };

  const toggleAuto = async (next) => {
    try { await api('/api/update/settings', { method: 'POST', body: { auto: next } }); await refreshState(); toast(next ? '已开启自动更新（在维护时段内执行）' : '已关闭自动更新', 'ok'); }
    catch (e) { toast('保存失败：' + (e.message || e), 'err'); }
  };

  return h('div', { class: 'stack updates-page' },
    h(PageHead, { title: '更新与版本', sub: '知微宿主、控制台页面与插件都从更新源校验后安装', actions: h(Btn, { variant: 'outline', size: 'sm', icon: 'refresh', busy: checking, onClick: check }, checking ? '正在检查…' : '检查更新') }),
    h('div', { class: 'ver-grid' },
      versionCard({
        title: 'Web 控制台', icon: 'layout', tone: 'group', current: consoleCur, status: consoleNewer ? h(Chip, { tone: 'accent', dot: true }, '可更新 v' + remoteConsole.version) : h(Chip, { tone: 'ok', dot: true }, '已是最新'),
        children: h(Fragment, null,
          h('div', { class: 'ver-lines' },
            h('div', null, h('span', { class: 'cf-hint' }, '远端版本'), h('b', { class: 'mono' }, remoteConsole && remoteConsole.version ? 'v' + remoteConsole.version : '—')),
            h('div', null, h('span', { class: 'cf-hint' }, '上次检查'), h('b', null, remote.checked_at ? relTime(remote.checked_at) : '尚未检查')),
            cStatus ? h('div', null, h('span', { class: 'cf-hint' }, '上次结果'), h('b', null, (cStatus.status === 'updated' ? '已更新到 v' + cStatus.version : cStatus.status === 'failed' ? '失败' + (cStatus.error ? '：' + cStatus.error : '') : cStatus.status) + (cStatus.at ? ' · ' + relTime(cStatus.at) : ''))) : null
          ),
          h('div', { class: 'row wrap', style: { marginTop: '10px' } },
            consoleNewer ? h(Btn, { variant: 'primary', size: 'sm', icon: 'download', busy: busy === 'console', onClick: updateConsole }, '更新控制台到 v' + remoteConsole.version) : h(Btn, { variant: 'tonal', size: 'sm', icon: 'refresh', disabled: true }, '已是最新'),
            h(Btn, { variant: 'ghost', size: 'sm', icon: 'refresh', busy: checking, onClick: check }, '重新检查')
          )
        )
      }),
      versionCard({
        title: '宿主核心', icon: 'plug', tone: 'ai', current: hostCur,
        status: pending ? h(Chip, { tone: pending.status === 'healthy' ? 'ok' : 'warn', dot: true }, pending.status === 'healthy' ? '更新完成' : '等待重启确认') : (coreNewer ? h(Chip, { tone: 'accent', dot: true }, '可升级 v' + remoteCore.version) : h(Chip, { tone: 'ok', dot: true }, '已是最新')),
        children: h(Fragment, null,
          h('div', { class: 'ver-lines' },
            h('div', null, h('span', { class: 'cf-hint' }, '远端版本'), h('b', { class: 'mono' }, remoteCore && remoteCore.version ? 'v' + remoteCore.version : '—')),
            kStatus ? h('div', null, h('span', { class: 'cf-hint' }, '上次结果'), h('b', null, (kStatus.status === 'updated' ? '已安装 v' + kStatus.version : kStatus.status === 'failed' ? '失败' + (kStatus.error ? '：' + kStatus.error : '') : kStatus.status) + (kStatus.at ? ' · ' + relTime(kStatus.at) : ''))) : null,
            pending ? h('div', null, h('span', { class: 'cf-hint' }, '待确认'), h('b', null, (pending.from_version || '?') + ' → ' + (pending.to_version || '?') + (pending.error ? ' · ' + pending.error : ''))) : null
          ),
          h('div', { class: 'row wrap', style: { marginTop: '10px' } },
            coreNewer || pending ? h(Btn, { variant: 'primary', size: 'sm', icon: 'power', busy: busy === 'core', disabled: !!pending && pending.status === 'pending', onClick: updateCore }, pending ? '重启确认中…' : '升级并重启') : null,
            data.core_rollback_available ? h(Btn, { variant: 'outline', size: 'sm', icon: 'history', busy: busy === 'rollback', onClick: rollbackCore }, '回退上一版本') : null
          )
        )
      })
    ),
    pending && pending.error ? h(Alert, { tone: 'warn', icon: 'warn' }, '核心更新待确认异常：' + pending.error) : null,
    remote.console_error || remote.core_error ? h(Alert, { tone: 'warn', icon: 'warn' }, [remote.console_error ? '控制台：' + remote.console_error : '', remote.core_error ? '核心：' + remote.core_error : ''].filter(Boolean).join('；')) : null,
    h('section', null,
      h(SectionHead, { title: '可用更新', count: updates.length ? updates.length + ' 项' : '', action: updates.length ? h(Btn, { variant: 'primary', size: 'sm', icon: 'download', busy: applying === 'all', onClick: updateAll }, '一键更新 ' + updates.length + ' 项') : null }),
      updates.length
        ? h('div', { class: 'card list' }, updates.map((u) => h(UpdateRow, { key: u.pkg.id, pkg: u.pkg, entry: u.entry })))
        : h('div', { class: 'card empty' },
            h('span', { class: 'empty-ico' }, h(Icon, { name: 'check' })),
            h('div', { class: 'empty-title' }, '全部插件已是最新'),
            h('div', { class: 'empty-desc' }, '点击「检查更新」会从更新源刷新目录；有新版本时会出现在这里。')
          )
    ),
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'field-row' },
        h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, '自动更新'), h('span', { class: 'cf-desc' }, '在维护时段（' + (cfg.window_start || '03:00') + '–' + (cfg.window_end || '05:00') + '）自动安装插件与控制台更新；跨主版本与新增权限的插件默认跳过。')),
        h(Switch, { checked: !!cfg.auto, label: '自动更新', onChange: toggleAuto })
      ),
      h('div', { class: 'meta-row' },
        h(Chip, null, '通道 ' + (cfg.channel || 'stable')),
        h(Chip, null, '每 ' + (cfg.check_interval_minutes || 360) + ' 分钟检查'),
        h(Chip, null, '抖动 ' + (cfg.jitter_seconds || 0) + ' 秒'),
        h(Chip, null, '更新源 ' + ((cfg.repositories || []).length) + ' 个')
      ),
      h('button', { type: 'button', class: 'ap-more-toggle', 'aria-expanded': adv ? 'true' : 'false', onClick: () => setAdv(!adv) }, h(Icon, { name: 'sliders', cls: 'ico-sm' }), h('b', null, '高级更新信息'), h(Icon, { name: adv ? 'chevron-down' : 'chevron-right', cls: 'ico-sm' })),
      adv ? h('div', { class: 'card card-pad' },
        h(KV, { k: '更新源', mono: true }, (cfg.repositories || []).length ? h('div', { class: 'stack-xs' }, cfg.repositories.map((r, i) => h('span', { key: i, class: 'mono', style: { wordBreak: 'break-all' } }, r))) : '未配置'),
        h(KV, { k: '维护时段' }, (cfg.window_start || '—') + ' – ' + (cfg.window_end || '—')),
        h(KV, { k: '检查间隔' }, (cfg.check_interval_minutes || '—') + ' 分钟'),
        h(KV, { k: '随机抖动' }, (cfg.jitter_seconds || 0) + ' 秒'),
        h(KV, { k: '上次检查时间' }, remote.checked_at ? cnDateTime(remote.checked_at) : '尚未检查'),
        h(KV, { k: '核心回退可用' }, data.core_rollback_available ? '是' : '否')
      ) : null
    )
  );
}
