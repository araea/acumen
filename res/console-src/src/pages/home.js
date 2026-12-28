/* 首页：在岗状态、待办提醒、快捷入口、最近使用、机器人账号、实时动态。 */
import { h, useState, useEffect } from '../core/runtime.js';
import { useStore, setS, getS, recentPlugins, toast, confirmDialog } from '../core/store.js';
import { go, openSheet } from '../core/router.js';
import { refreshState, totals, healthTone, connections, connLive, platformLabel, platformKey, pluginById, sectionOf, sectionIcon, sectionLabel, readRecent, featureOf, avatarSrc } from '../core/data.js';
import { timeGreeting, dateLabel, fmtUptime, cnClock, relTime, fmtNum, clampNum } from '../core/util.js';
import { Icon, Btn, Chip, Dot, SectionHead, Spinner } from '../ui/primitives.js';
import { openPlugin } from './plugin-sheet.js';

function healthCopy(data, t) {
  if (!data) return { label: '正在读取状态', tone: 'idle' };
  if (t.failed > 0) return { label: '有消息未送达', tone: 'err' };
  if (t.workerErrors > 0) return { label: '插件进程有异常', tone: 'err' };
  if (t.conns === 0) return { label: '尚未连接账号', tone: 'idle' };
  if (t.live < t.conns) return { label: '部分账号离线', tone: 'warn' };
  if (t.errors > 0) return { label: '配置需要检查', tone: 'warn' };
  return { label: '运行良好', tone: 'ok' };
}

function Hero() {
  const data = useStore((s) => s.data);
  const nowTick = useTick(30000);
  const t = totals(data);
  const hc = healthCopy(data, t);
  const host = (data && data.host) || {};
  const uptime = host.started_at ? Math.max(0, Math.floor(Date.now() / 1000) - host.started_at) : Number(host.uptime_seconds || 0);
  const subParts = [];
  if (t.conns > 0) subParts.push(t.live + ' 个账号在线'); else subParts.push('还没有连接账号');
  subParts.push(t.enabled + ' 项功能已启用');
  if (host.started_at || host.uptime_seconds) subParts.push('已稳定运行 ' + fmtUptime(uptime));
  const metrics = [
    { k: 'accounts', big: t.live + '/' + t.conns, label: '在线账号', note: t.conns === 0 ? '去连接 QQ 或微信' : (t.live === t.conns ? '全部连接活跃' : (t.conns - t.live) + ' 个连接未就绪'), tone: t.conns > 0 && t.live === t.conns ? 'ok' : (t.conns === 0 ? '' : 'warn'), onClick: () => go('settings', { settingsTab: 'connections' }) },
    { k: 'features', big: t.enabled + '/' + t.feats, label: '已启用功能', note: t.feats - t.enabled > 0 ? (t.feats - t.enabled) + ' 项未启用' : '全部已启用', tone: 'ok', onClick: () => go('installed') },
    { k: 'receipts', big: String(t.failed + t.unresolved), label: '待处理回执', note: t.failed + t.unresolved === 0 ? '没有异常或待确认' : (t.failed ? t.failed + ' 条未送达' : '') + (t.failed && t.unresolved ? ' · ' : '') + (t.unresolved ? t.unresolved + ' 条待确认' : ''), tone: t.failed ? 'err' : (t.unresolved ? 'warn' : 'ok'), onClick: () => go('recovery') },
  ];
  return h('section', { class: 'hero card', 'aria-label': '运行概览' },
    h('div', { class: 'hero-glow', 'aria-hidden': 'true' }),
    h('div', { class: 'hero-top' },
      h('span', { class: 'hero-pill hero-pill-' + hc.tone }, h('i', { class: 'dot' + (hc.tone === 'ok' ? ' ok dot-live' : hc.tone === 'err' ? ' err' : hc.tone === 'warn' ? ' warn' : '') }), hc.label),
      h('span', { class: 'hero-date num' }, dateLabel(new Date()))
    ),
    h('h1', { class: 'hero-title' }, timeGreeting() + '，知微在岗'),
    h('p', { class: 'hero-sub' }, subParts.join(' · ')),
    h('div', { class: 'hero-actions' },
      h(Btn, { variant: 'onfill', iconRight: 'arrow', onClick: () => go('installed') }, '管理功能'),
      h(Btn, { variant: 'outline', icon: 'terminal', onClick: () => go('logs') }, '查看日志')
    ),
    h('div', { class: 'hero-metrics' },
      metrics.map((m) => h('button', { key: m.k, class: 'metric', type: 'button', onClick: m.onClick },
        h('span', { class: 'metric-big num' }, m.big),
        h('span', { class: 'metric-label' }, m.label),
        h('span', { class: 'metric-note' + (m.tone === 'err' ? ' is-err' : m.tone === 'warn' ? ' is-warn' : m.tone === 'ok' ? ' is-ok' : '') }, m.note)
      ))
    )
  );
}

function useTick(ms) {
  const [, set] = useState(0);
  useEffect(() => { const t = setInterval(() => set((n) => n + 1), ms); return () => clearInterval(t); }, [ms]);
  return 0;
}

function Attention() {
  const data = useStore((s) => s.data);
  if (!data) return null;
  const t = totals(data);
  const items = [];
  if (t.failed > 0) items.push({ tone: 'err', icon: 'warn', title: t.failed + ' 条消息未送达', sub: '查看原因、重试或忽略失败回执', onClick: () => go('recovery') });
  if (t.unresolved > 0) items.push({ tone: 'info', icon: 'pulse', title: t.unresolved + ' 条消息等待确认', sub: '发给平台但还没拿到回执，点这里立即核对', onClick: () => go('recovery') });
  if (t.workerErrors > 0) items.push({ tone: 'err', icon: 'plug', title: t.workerErrors + ' 个插件进程异常', sub: '查看错误与退避信息', onClick: () => go('recovery') });
  if (t.coreNew) items.push({ tone: 'accent', icon: 'update', title: '知微宿主有新版本 ' + ((data.update_remote && data.update_remote.core && data.update_remote.core.version) || ''), sub: '前往「更新与版本」查看并升级', onClick: () => go('updates') });
  else if (t.consoleNew) items.push({ tone: 'accent', icon: 'update', title: '控制台有新版本 ' + ((data.update_remote && data.update_remote.console && data.update_remote.console.version) || ''), sub: '热更新无需重启，前往「更新与版本」', onClick: () => go('updates') });
  if (t.updateCount > 0) items.push({ tone: 'accent', icon: 'sparkle', title: t.updateCount + ' 个插件可以更新', sub: '前往「更新与版本」一键完成', onClick: () => go('updates') });
  if (data.core_update && data.core_update.status === 'pending') items.push({ tone: 'warn', icon: 'power', title: '核心更新正在等待重启确认', sub: '查看更新状态', onClick: () => go('updates') });
  if (!items.length) return null;
  return h('div', { class: 'attention-list' },
    items.map((it, i) => h('button', { key: i, class: 'attention card card-pressable att-' + it.tone, type: 'button', onClick: it.onClick },
      h('span', { class: 'tile tile-sm tone-' + (it.tone === 'err' ? 'err' : it.tone === 'warn' ? 'warn' : it.tone === 'info' ? 'info' : 'ai') }, h(Icon, { name: it.icon })),
      h('span', { class: 'row-main' }, h('span', { class: 'row-title' }, it.title), h('span', { class: 'row-sub' }, it.sub)),
      h(Icon, { name: 'chevron-right', cls: 'row-chev' })
    ))
  );
}

function QuickGrid() {
  const items = [
    { k: 'installed', icon: 'grid', label: '功能管理', sub: '启停 · 配置 · 面板', tone: 'group', go: () => go('installed') },
    { k: 'memory', icon: 'history', label: '搜索记忆', sub: '聊天记录全文检索', tone: 'ai', go: () => go('memory') },
    { k: 'logs', icon: 'terminal', label: '实时日志', sub: '消息 · 事件 · 系统', tone: 'system', go: () => go('logs') },
    { k: 'appearance', icon: 'palette', label: '外观与主题', sub: '配色 · 字号 · 阅读', tone: 'feed', go: () => go('appearance') },
  ];
  return h('div', { class: 'quick-grid' },
    items.map((it) => h('button', { key: it.k, class: 'quick card card-pressable', type: 'button', onClick: it.go },
      h('span', { class: 'tile tile-sm tone-' + it.tone }, h(Icon, { name: it.icon })),
      h('span', { class: 'quick-copy' }, h('b', null, it.label), h('span', null, it.sub)),
      h(Icon, { name: 'chevron-right', cls: 'row-chev quick-chev' })
    ))
  );
}

function RecentList() {
  const data = useStore((s) => s.data);
  const recent = useStore((s) => s.recent);
  if (!data) return null;
  const plugins = data.plugins || [];
  const byId = new Map(plugins.map((p) => [p.id, p]));
  const picked = [];
  const seen = new Set();
  for (const r of recent) {
    const p = byId.get(r.id);
    if (p && !seen.has(p.id)) { picked.push({ p, at: r.at }); seen.add(p.id); }
    if (picked.length >= 4) break;
  }
  if (picked.length < 4) {
    const sorted = plugins.slice().sort((a, b) => (a.rank || 99) - (b.rank || 99) || String(a.display_name).localeCompare(String(b.display_name), 'zh-CN'));
    for (const p of sorted) {
      if (picked.length >= 4) break;
      if (seen.has(p.id)) continue;
      const anyEnabled = (p.features || []).some((f) => f.enabled);
      if (!anyEnabled) continue;
      picked.push({ p, at: 0 }); seen.add(p.id);
    }
  }
  return h('div', null,
    h(SectionHead, { title: '最近与常用', action: h('button', { class: 'sec-link', type: 'button', onClick: () => go('installed') }, '全部功能', h(Icon, { name: 'chevron-right' })) }),
    picked.length ? h('div', { class: 'card list' },
      picked.map(({ p, at }) => {
        const sec = sectionOf(p);
        const enabled = (p.features || []).filter((f) => f.enabled).length;
        const errs = (p.features || []).some((f) => (f.config_errors || []).length);
        return h('button', { key: p.id, class: 'list-row', type: 'button', onClick: () => openPlugin(p.id) },
          h('span', { class: 'tile tone-' + sec }, h(Icon, { name: sectionIcon(sec) })),
          h('span', { class: 'row-main' },
            h('span', { class: 'row-title' }, h('span', null, p.display_name || p.id), errs ? h(Chip, { tone: 'err', cls: 'chip-xs' }, '配置有误') : null, enabled === 0 ? h(Chip, { cls: 'chip-xs' }, '已停用') : null),
            h('span', { class: 'row-sub' }, p.tagline || p.summary || sectionLabel(sec))
          ),
          h('span', { class: 'row-trail' }, at ? h('span', { class: 'recent-when' }, relTime(at)) : null, h(Icon, { name: 'chevron-right', cls: 'row-chev' }))
        );
      })
    ) : h('div', { class: 'card empty' }, h('div', { class: 'empty-title' }, '还没有启用的功能'), h('div', { class: 'empty-desc' }, '去「发现新功能」看看能装什么'))
  );
}

function Accounts() {
  const data = useStore((s) => s.data);
  const conns = connections(data);
  return h('div', null,
    h(SectionHead, { title: '机器人账号', action: h('button', { class: 'sec-link', type: 'button', onClick: () => go('settings', { settingsTab: 'connections' }) }, '连接设置', h(Icon, { name: 'chevron-right' })) }),
    conns.length ? h('div', { class: 'card list' },
      conns.map((c) => {
        const live = connLive(c);
        const name = c.name || c.nick || c.login_id || c.self_id || '账号';
        const pk = platformKey(c);
        return h('div', { key: c.connection_id || c.login_id, class: 'list-row account-row' },
          h('span', { class: 'avatar avatar-' + pk },
            avatarSrc(c) ? h('img', { src: avatarSrc(c), alt: '', loading: 'lazy', decoding: 'async', onError: (e) => { e.target.style.display = 'none'; } }) : null,
            h('span', { class: 'avatar-mono' }, Array.from(String(name))[0] || '?')
          ),
          h('span', { class: 'row-main' },
            h('span', { class: 'row-title' }, h('span', null, name), h(Chip, { cls: 'chip-xs' }, platformLabel(c))),
            h('span', { class: 'row-sub mono' }, (c.self_id || c.login_id || '') + (c.endpoint ? ' · ' + String(c.endpoint).replace(/^https?:\/\//, '') : ''))
          ),
          h('span', { class: 'row-trail' }, h(Chip, { tone: live ? 'ok' : 'warn', dot: true }, live ? '在线' : (c.connected ? '连接中' : '离线')))
        );
      })
    ) : h('div', { class: 'card empty' },
      h('span', { class: 'empty-ico' }, h(Icon, { name: 'plug' })),
      h('div', { class: 'empty-title' }, '还没有机器人账号'),
      h('div', { class: 'empty-desc' }, '在设置里连接知弦（QQ）或知言（微信），或让知微自动跟随模块'),
      h('div', { class: 'empty-act' }, h(Btn, { variant: 'primary', size: 'sm', icon: 'plug', onClick: () => go('settings', { settingsTab: 'connections' }) }, '去连接账号'))
    )
  );
}

function LiveFeed() {
  const data = useStore((s) => s.data);
  const logs = ((data && data.logs) || []).slice(-5).reverse();
  return h('div', null,
    h(SectionHead, { title: '实时动态', action: h('button', { class: 'sec-link', type: 'button', onClick: () => go('logs') }, '日志与事件', h(Icon, { name: 'chevron-right' })) }),
    h('div', { class: 'card live-feed' },
      logs.length ? logs.map((line, i) => {
        const m = String(line).match(/^(\d{4}-\d{2}-\d{2}[ T])?(\d{2}:\d{2}:\d{2})(.*)$/);
        const time = m ? m[2] : '';
        const text = m ? m[3].replace(/^\s+/, '') : String(line);
        return h('div', { key: i, class: 'feed-line mono' }, time ? h('span', { class: 'feed-time num' }, time) : null, h('span', { class: 'feed-text' }, text));
      }) : h('div', { class: 'feed-empty' }, '暂无动态')
    )
  );
}

export function HomePage() {
  const data = useStore((s) => s.data);
  const stateErr = useStore((s) => s.stateErr);
  if (!data && stateErr) {
    return h('div', { class: 'home' },
      h('div', { class: 'card empty', style: { marginTop: '24px' } },
        h('span', { class: 'empty-ico' }, h(Icon, { name: stateErr.kind === 'unauth' ? 'key' : 'wifi' })),
        h('div', { class: 'empty-title' }, stateErr.kind === 'unauth' ? '访问口令已失效' : '连接不到知微宿主'),
        h('div', { class: 'empty-desc' }, stateErr.message || '请在终端运行 acumen console 重新打开控制台'),
        h('div', { class: 'empty-act' }, h(Btn, { variant: 'primary', icon: 'refresh', onClick: () => refreshState(true) }, '重试'))
      )
    );
  }
  if (!data) return h('div', { class: 'home' }, h('div', { class: 'card hero hero-skeleton' }, h('div', { class: 'skel', style: { width: '30%', height: '24px' } }), h('div', { class: 'skel', style: { width: '62%', height: '34px', marginTop: '16px' } }), h('div', { class: 'skel', style: { width: '80%', marginTop: '12px' } })));
  return h('div', { class: 'home' },
    h(Hero),
    h(Attention),
    h(QuickGrid),
    h('div', { class: 'home-cols' },
      h('div', { class: 'home-col' }, h(RecentList)),
      h('div', { class: 'home-col' }, h(Accounts), h(LiveFeed))
    )
  );
}
