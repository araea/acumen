/* 任务页（后台任务队列）与运行状态页（回执核对、失败处理、定时任务、诊断）。 */
import { h, Fragment, useState, useEffect, useMemo, useRef } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy } from '../core/store.js';
import { refreshState, pluginById, connections, connLive } from '../core/data.js';
import { go } from '../core/router.js';
import { api } from '../core/api.js';
import { cnDateTime, fmtNum, humanDuration, fmtWhen, fmtEvery, fmtUptime, relTime, copyText } from '../core/util.js';
import { receiptReason, receiptDiagnostic, receiptPreviewText, receiptTarget, receiptStatusLabel, featureDisplayName, failedReasonGroups } from '../domain/receipts.js';
import { Icon } from '../ui/icons.js';
import { Btn, IconBtn, Chip, Dot, Empty, PageHead, SectionHead, Segmented, Loading, Alert, Spinner, SearchBox } from '../ui/primitives.js';

/* 任务页与运行状态共用视图切换：从底部导航「任务」进入也能直达待处理回执。 */
function TaskViewNav({ view }) {
  const data = useStore((s) => s.data);
  const rs = (data && data.receipts_summary) || {};
  const receipts = Number(rs.failed || 0) + Number(rs.unresolved || 0);
  const activeJobs = Number((data && data.jobs && data.jobs.active) || 0);
  return h('nav', { class: 'task-view-nav', 'aria-label': '任务视图' },
    h(Segmented, {
      block: true, label: '任务视图', value: view,
      onChange: (k) => { if (k !== view) go(k === 'recovery' ? 'recovery' : 'jobs'); },
      items: [
        { k: 'jobs', label: '后台任务', icon: 'clock', n: activeJobs },
        { k: 'recovery', label: '待处理回执', icon: 'pulse', n: receipts },
      ],
    })
  );
}

function ReceiptEntry({ data }) {
  const rs = (data && data.receipts_summary) || {};
  const failed = Number(rs.failed || 0), unresolved = Number(rs.unresolved || 0), total = failed + unresolved;
  const note = total
    ? ((failed ? failed + ' 条未送达' : '') + (failed && unresolved ? ' · ' : '') + (unresolved ? unresolved + ' 条待确认' : ''))
    : '没有未送达或待确认的回执';
  return h('button', { class: 'card receipt-entry card-pressable' + (total ? ' has-alerts' : ''), type: 'button', onClick: () => go('recovery'), 'aria-label': '打开待处理回执' },
    h('span', { class: 'tile tone-' + (failed ? 'chat' : unresolved ? 'feed' : 'group') }, h(Icon, { name: 'pulse' })),
    h('span', { class: 'row-main' },
      h('span', { class: 'row-title' }, h('span', null, '待处理回执'), total ? h(Chip, { tone: failed ? 'err' : 'warn', dot: true, cls: 'chip-xs' }, total + ' 条') : h(Chip, { tone: 'ok', dot: true, cls: 'chip-xs' }, '正常')),
      h('span', { class: 'row-sub' }, note + ' · 核对、重试与忽略失败消息')
    ),
    h(Icon, { name: 'chevron-right', cls: 'row-chev' })
  );
}

/* ==================== 后台任务 ==================== */
const JOB_PAGE = 24;
const JOB_STATUS = { queued: '排队中', running: '进行中', done: '已完成', failed: '未成功', cancelled: '已取消', expired: '已过期' };
const JOB_KIND = { send: '发送消息', media: '媒体处理', http: '网络请求', model: 'AI 生成', ai: 'AI 生成', image: '图片处理', video: '视频处理', music: '音乐处理', search: '搜索', tick: '定时轮询', command: '指令动作', chat: '对话回复' };
const jobStatusChip = (s) => (s === 'done' ? '' : s === 'failed' ? 'err' : s === 'expired' ? 'warn' : (s === 'running' || s === 'queued') ? 'accent' : '');
function jobTime(ms) { const n = Number(ms || 0); if (!n) return '—'; const d = new Date(n); if (Number.isNaN(d.getTime())) return '—'; const p = (x) => String(x).padStart(2, '0'); return p(d.getMonth() + 1) + '/' + p(d.getDate()) + ' ' + p(d.getHours()) + ':' + p(d.getMinutes()) + ':' + p(d.getSeconds()); }

export async function loadJobs(silent) {
  if (!silent) setS({ jobs: { ...getS().jobs, loading: true, error: '' } });
  try {
    const r = await api('/api/jobs?limit=120');
    setS({ jobs: { ...getS().jobs, data: { jobs: r.jobs || [], summary: r.summary || null }, loading: false, error: '', at: Date.now() } });
  } catch (e) { setS({ jobs: { ...getS().jobs, loading: false, error: e.message || '读取后台任务失败' } }); }
}

function JobCard({ j, data }) {
  const [busy, setBusy] = useState('');
  const status = j.status || 'unknown';
  const pkg = (data && data.plugins || []).find((p) => p.feature === j.feature || p.id === j.feature || (p.features || []).some((f) => f.id === j.feature));
  const featureName = pkg ? pkg.display_name : (j.feature || '后台任务');
  const started = Number(j.started_at || 0), finished = Number(j.finished_at || 0);
  const duration = started && finished ? humanDuration(Math.max(0, finished - started)) : (started && status === 'running' ? '已运行 ' + humanDuration(Date.now() - started) : '');
  const payloadKeys = j.payload && typeof j.payload === 'object' && !Array.isArray(j.payload) ? Object.keys(j.payload) : [];
  let payloadSize = 0; try { payloadSize = j.payload == null ? 0 : JSON.stringify(j.payload).length; } catch (e) {}
  const resultKeys = j.result && typeof j.result === 'object' ? Object.keys(j.result) : [];
  const cancel = async () => { setBusy('cancel'); try { await api('/api/jobs/' + encodeURIComponent(j.id) + '/cancel', { method: 'POST' }); toast('已取消任务', 'ok'); await loadJobs(true); refreshState(); } catch (e) { toast('取消失败：' + (e.message || e), 'err'); } finally { setBusy(''); } };
  const retry = async () => { setBusy('retry'); try { await api('/api/jobs/' + encodeURIComponent(j.id) + '/retry', { method: 'POST' }); toast('已重新排队', 'ok'); await loadJobs(true); refreshState(); } catch (e) { toast('重试失败：' + (e.message || e), 'err'); } finally { setBusy(''); } };
  return h('article', { class: 'card job-card' },
    h('div', { class: 'job-main' },
      h(Chip, { tone: jobStatusChip(status), dot: true }, JOB_STATUS[status] || status),
      h('div', { class: 'job-copy' },
        h('b', { class: 'job-title' }, featureName),
        h('span', { class: 'job-kind' }, (JOB_KIND[j.kind] || j.kind || '处理任务') + (duration ? ' · ' + duration : ''))
      ),
      h('time', { class: 'job-time num' }, jobTime(j.created_at))
    ),
    j.error ? h('div', { class: 'job-error' }, '最近一次没有成功：' + j.error) : null,
    h('div', { class: 'job-foot' },
      h('details', { class: 'job-tech' },
        h('summary', null, h('span', null, '技术详情'), h('span', { class: 'job-tech-hint' }, '编号、重试与载荷')),
        h('div', { class: 'job-tech-body' },
          h('div', { class: 'meta-row' },
            h(Chip, { cls: 'mono' }, j.id || '无编号'),
            h(Chip, null, '尝试 ' + (j.attempts || 0) + '/' + (j.max_attempts || 1)),
            j.deadline_at ? h(Chip, null, '截止 ' + jobTime(j.deadline_at)) : null,
            j.op_key ? h(Chip, { cls: 'mono' }, '键 ' + j.op_key) : null
          ),
          resultKeys.length ? h('div', { class: 'meta-row', style: { marginTop: '6px' } }, resultKeys.slice(0, 6).map((k) => h(Chip, { key: k, cls: 'chip-outline' }, '结果·' + k + '：' + String(j.result[k]).slice(0, 40)))) : null,
          (payloadKeys.length || payloadSize) ? h('details', { class: 'job-payload' }, h('summary', null, '载荷摘要（' + payloadKeys.length + ' 个字段 · ' + payloadSize + ' 字节）'), h('pre', { class: 'mono-block' }, payloadKeys.join(', ') || '(非对象载荷)')) : null
        )
      ),
      (status === 'queued' || status === 'running') ? h(Btn, { variant: 'danger-soft', size: 'sm', icon: 'close', busy: busy === 'cancel', onClick: cancel }, '取消任务') : null,
      (status === 'failed' || status === 'cancelled' || status === 'expired') ? h(Btn, { variant: 'primary', size: 'sm', icon: 'refresh', busy: busy === 'retry', onClick: retry }, '重新尝试') : null
    )
  );
}

export function JobsPage() {
  const data = useStore((s) => s.data);
  const jobs = useStore((s) => s.jobs);
  useEffect(() => { loadJobs(false); const t = setInterval(() => { if (document.visibilityState === 'visible') loadJobs(true); }, 5000); return () => clearInterval(t); }, []);
  const list = (jobs.data && jobs.data.jobs) || [];
  const summary = (jobs.data && jobs.data.summary) || (data && data.jobs) || {};
  const counts = summary.counts || {};
  const matched = list.filter((j) => { if (jobs.filter === 'all') return true; if (jobs.filter === 'active') return j.status === 'queued' || j.status === 'running'; return j.status === jobs.filter; });
  const limit = Math.max(JOB_PAGE, jobs.limit || JOB_PAGE);
  const shown = matched.slice(0, limit);
  const remaining = matched.length - shown.length;
  const activeN = Number(counts.queued || 0) + Number(counts.running || 0);
  const metricCells = [['queued', '排队'], ['running', '运行中'], ['done', '已完成'], ['failed', '失败'], ['cancelled', '已取消'], ['expired', '已过期']].map(([k, label]) => [k, label, Number(counts[k] || 0)]);
  return h('div', { class: 'stack jobs-page' },
    h(PageHead, { title: '任务', sub: '后台任务队列，以及发送回执的核对与恢复', actions: h(IconBtn, { icon: 'refresh', label: '刷新任务', onClick: () => loadJobs(false) }) }),
    h(TaskViewNav, { view: 'jobs' }),
    h(ReceiptEntry, { data }),
    h('div', { class: 'stat-strip card', role: 'tablist', 'aria-label': '按状态筛选任务' },
      metricCells.map(([k, label, n]) => h('button', { key: k, type: 'button', role: 'tab', 'aria-selected': (jobs.filter === k || (jobs.filter === 'active' && (k === 'queued' || k === 'running'))) ? 'true' : 'false', class: 'stat-cell' + ((jobs.filter === k || (jobs.filter === 'active' && (k === 'queued' || k === 'running'))) ? ' on' : ''), onClick: () => setS({ jobs: { ...getS().jobs, filter: k, limit: JOB_PAGE } }) },
        h('b', { class: 'num' }, String(n)), h('span', null, label))))
    ,
    h('div', { class: 'lib-count' }, '显示 ' + shown.length + ' / 共 ' + matched.length + ' 条 · 进行中 ' + activeN + (counts && data && data.jobs && data.jobs.concurrency ? ' · 并发上限 ' + data.jobs.concurrency : '')),
    jobs.error ? h(Alert, { tone: 'err', icon: 'warn' }, jobs.error) : null,
    jobs.loading && !jobs.data ? h(Loading, { text: '正在读取后台任务…' }) : null,
    jobs.data && !matched.length ? h('div', { class: 'card' }, h(Empty, { icon: 'clock', title: jobs.filter === 'all' ? '暂无任务' : '这个状态下没有任务', desc: '慢模型、媒体处理等长任务会在这里显示状态与恢复操作。' })) : null,
    shown.length ? h('div', { class: 'job-list' }, shown.map((j) => h(JobCard, { key: j.id, j, data }))) : null,
    remaining > 0 ? h('div', { class: 'jobs-more' }, h(Btn, { variant: 'outline', onClick: () => setS({ jobs: { ...getS().jobs, limit: limit + JOB_PAGE } }) }, '再显示 ' + Math.min(JOB_PAGE, remaining) + ' 条', h('span', { class: 'n' }, '剩余 ' + remaining + ' 条'))) : null
  );
}

/* ==================== 运行状态（回执 / 任务 / 诊断） ==================== */
export async function loadRecovery(silent) {
  if (!silent) setS({ recovery: { ...getS().recovery, loading: true } });
  const [r, f, u, t, doc] = await Promise.all([
    api('/api/receipts?status=unresolved&limit=100').catch((e) => ({ __error: e.message || String(e) })),
    api('/api/receipts?status=failed&limit=100&include_dismissed=1').catch((e) => ({ __error: e.message || String(e) })),
    api('/api/receipts?status=unverified&limit=30').catch(() => ({ receipts: [] })),
    api('/api/tasks').catch((e) => ({ __error: e.message || String(e) })),
    api('/api/doctor').catch(() => null),
  ]);
  const patch = { loading: false, at: Date.now(), error: '' };
  if (r && r.__error) patch.error = r.__error; else patch.receipts = r.receipts || [];
  if (f && f.__error) patch.error = patch.error || f.__error; else { const all = f.receipts || []; patch.failed = all.filter((x) => !(Number(x.dismissed_at || 0) > 0)); patch.dismissed = all.filter((x) => Number(x.dismissed_at || 0) > 0); }
  patch.unverified = (u && u.receipts) || [];
  if (t && t.__error) patch.tasksError = t.__error; else { patch.tasks = t.tasks || []; patch.tasksError = ''; }
  if (doc) patch.doctorLive = doc;
  setS({ recovery: { ...getS().recovery, ...patch } });
}

function ReceiptCard({ r, mode, data }) {
  const [busy, setBusy] = useState('');
  const id = r.receipt_id || '';
  const feat = featureDisplayName(r.feature, data);
  const target = receiptTarget(r);
  const preview = receiptPreviewText(r);
  const tech = h('details', { class: 'rc-tech' },
    h('summary', null, '技术详情'),
    h('div', { class: 'meta-row' },
      h(Chip, { cls: 'mono' }, id), r.op_id ? h(Chip, { cls: 'mono' }, '操作 ' + r.op_id) : null,
      (r.message_ids || []).length ? h(Chip, { cls: 'mono' }, '消息 ' + r.message_ids.join('、')) : null,
      h(Chip, null, '已核对 ' + (r.reconcile_attempts || 0) + ' 次'), r.feature ? h(Chip, null, '来源 ' + r.feature) : null
    ),
    h('pre', { class: 'mono-block rc-raw' }, r.detail || '—')
  );
  const doReconcile = async () => { setBusy('reconcile'); try { const res = await api('/api/receipts/' + encodeURIComponent(id) + '/reconcile', { method: 'POST' }); const nr = res.receipt || {}; toast(receiptStatusLabel(nr.status) === '已确认送达' ? '已确认送达' : (nr.status === 'failed' ? '仍然未送达：' + receiptReason(nr).label : '仍在核对中'), nr.status === 'sent' ? 'ok' : 'default'); setS({ recovery: { ...getS().recovery, lastReconcile: id } }); await loadRecovery(true); refreshState(); } catch (e) { toast('核对失败：' + (e.message || e), 'err'); } finally { setBusy(''); } };
  const doRetry = async () => { setBusy('retry'); try { await api('/api/receipts/' + encodeURIComponent(id) + '/retry', { method: 'POST' }); toast('已重新发送', 'ok'); await loadRecovery(true); refreshState(); } catch (e) { toast('重试失败：' + (e.message || e), 'err'); } finally { setBusy(''); } };
  const doDismiss = async () => { setBusy('dismiss'); try { await api('/api/receipts/' + encodeURIComponent(id) + '/dismiss', { method: 'POST' }); toast('已忽略，不再提醒这条记录', 'default'); await loadRecovery(true); refreshState(); } catch (e) { toast('忽略失败：' + (e.message || e), 'err'); } finally { setBusy(''); } };
  const copyDiag = async () => { const ok = await copyText(receiptDiagnostic(r, data)); toast(ok ? '诊断已复制（已脱敏）' : '复制失败', ok ? 'ok' : 'err'); };
  if (mode === 'failed') {
    const reason = receiptReason(r);
    if (r._dismissed) return h('article', { class: 'card rc-card is-dismissed' },
      h('div', { class: 'rc-head' }, h(Chip, null, '已忽略'), h(Chip, { tone: reason.tone === 'err' ? 'err' : 'warn' }, reason.label), h('b', { class: 'rc-feat' }, feat), h('span', { class: 'rc-target' }, target), h('time', { class: 'rc-time num' }, cnDateTime(r.created_at * 1000))),
      tech,
      h('div', { class: 'rc-actions' }, h(Btn, { variant: 'ghost', size: 'sm', icon: 'copy', onClick: copyDiag }, '复制诊断'))
    );
    return h('article', { class: 'card rc-card rc-' + reason.key },
      h('div', { class: 'rc-head' }, h(Chip, { tone: reason.tone === 'err' ? 'err' : 'warn', dot: true }, reason.label), h('b', { class: 'rc-feat' }, feat), h('span', { class: 'rc-target' }, target), h('time', { class: 'rc-time num' }, cnDateTime(r.created_at * 1000))),
      h('p', { class: 'rc-human' }, reason.human),
      h('p', { class: 'rc-advice' }, h('b', null, '建议'), reason.advice),
      preview ? h('div', { class: 'rc-quote' }, h('span', null, '未送达的消息'), h('p', null, preview)) : null,
      tech,
      h('div', { class: 'rc-actions' },
        reason.recheck === false
          ? h(Btn, { variant: 'primary', size: 'sm', icon: 'close', busy: busy === 'dismiss', onClick: doDismiss }, '忽略')
          : h(Btn, { variant: 'primary', size: 'sm', icon: 'refresh', busy: busy === 'reconcile', onClick: doReconcile }, '再核对一次'),
        reason.recheck === false
          ? h(Btn, { variant: 'tonal', size: 'sm', icon: 'refresh', busy: busy === 'reconcile', onClick: doReconcile }, '再核对一次')
          : h(Btn, { variant: 'tonal', size: 'sm', icon: 'close', busy: busy === 'dismiss', onClick: doDismiss }, '忽略'),
        h(Btn, { variant: 'ghost', size: 'sm', icon: 'copy', onClick: copyDiag }, '复制诊断')
      )
    );
  }
  const unverified = r.status === 'unverified';
  const detail = unverified ? '自动核对期内没有找到这条消息的送达凭据，系统已停止后台核对，不会再弹出提醒。它不代表消息一定没发出。' : '这条消息发送时没有立即拿到回执，系统正在后台自动查询核实（只查消息记录，不会重复发送），无需你手动确认。';
  return h('article', { class: 'card rc-card rc-pending' },
    h('div', { class: 'rc-head' }, h(Chip, { tone: unverified ? '' : 'info', dot: true }, unverified ? '已停止自动核对' : '核对中'), h('b', { class: 'rc-feat' }, feat), h('span', { class: 'rc-target' }, target), h('time', { class: 'rc-time num' }, cnDateTime(r.created_at * 1000))),
    h('p', { class: 'rc-human' }, detail),
    preview ? h('div', { class: 'rc-quote' }, h('span', null, '消息内容'), h('p', null, preview)) : null,
    tech,
    h('div', { class: 'rc-actions' },
      h(Btn, { variant: 'primary', size: 'sm', icon: 'refresh', busy: busy === 'reconcile', onClick: doReconcile }, '立即核对'),
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'close', busy: busy === 'dismiss', onClick: doDismiss }, unverified ? '忽略' : '不再提醒'),
      h(Btn, { variant: 'ghost', size: 'sm', icon: 'copy', onClick: copyDiag }, '复制诊断')
    )
  );
}

function TaskCard({ t }) {
  const [busy, setBusy] = useState('');
  const active = !!t.active, failures = Number(t.failures || 0);
  const run = async () => { setBusy('run'); try { await api('/api/tasks/' + encodeURIComponent(t.id) + '/run', { method: 'POST' }); toast('已安排立即运行任务', 'ok'); await loadRecovery(true); refreshState(); } catch (e) { toast('运行失败：' + (e.message || e), 'err'); } finally { setBusy(''); } };
  const cancel = async () => { setBusy('cancel'); try { await api('/api/tasks/' + encodeURIComponent(t.id) + '/cancel', { method: 'POST' }); toast('已停用定时任务', 'ok'); await loadRecovery(true); refreshState(); } catch (e) { toast('停用失败：' + (e.message || e), 'err'); } finally { setBusy(''); } };
  return h('article', { class: 'card rc-card task-card' },
    h('div', { class: 'rc-head' }, h(Chip, { tone: active ? 'ok' : '', dot: true }, active ? '已启用' : '已停用'), h('b', { class: 'rc-feat' }, t.feature || '—'), h('time', { class: 'rc-time num', title: '下次运行' }, '下次 ' + fmtWhen(t.next_run))),
    h('div', { class: 'meta-row' },
      h(Chip, { cls: 'mono' }, t.id), h(Chip, null, '间隔 ' + fmtEvery(t.every_seconds)), h(Chip, { tone: failures ? 'err' : '' }, '失败 ' + failures + ' 次')
    ),
    t.last_error ? h('div', { class: 'job-error' }, '最近错误：' + t.last_error) : null,
    h('div', { class: 'rc-actions' },
      h(Btn, { variant: 'primary', size: 'sm', icon: 'play', busy: busy === 'run', onClick: run }, '立即运行'),
      h(Btn, { variant: 'tonal', size: 'sm', disabled: !active, busy: busy === 'cancel', onClick: cancel }, '停用')
    )
  );
}

function Section({ id, title, count, actions, children, tone }) {
  return h('section', { class: 'rc-sec ' + (tone ? 'rc-sec-' + tone : ''), id },
    h('div', { class: 'rc-sec-head' },
      h('h2', { class: 'sec-title' }, title, count != null ? h('span', { class: 'sec-count' }, count) : null),
      actions ? h('div', { class: 'row wrap' }, actions) : null
    ),
    children
  );
}

function Verdict({ data, rv }) {
  const failed = (rv.failed || []).length, unresolved = (rv.receipts || []).length, unverified = (rv.unverified || []).length;
  const groups = failed ? failedReasonGroups(rv.failed) : [];
  if (failed === 0 && unresolved === 0) {
    return h('div', { class: 'card verdict verdict-ok' },
      h('span', { class: 'verdict-ico' }, h(Icon, { name: 'check', cls: 'ico-lg' })),
      h('div', { class: 'verdict-copy' }, h('b', null, '最近没有未送达的消息'), h('span', null, '发送记录都已确认送达' + (unverified ? '；另有 ' + unverified + ' 条已停止自动核对的历史记录，可在下方查看' : '') + '。'))
    );
  }
  const tone = failed ? 'warn' : 'info';
  return h('div', { class: 'card verdict verdict-' + tone },
    h('span', { class: 'verdict-ico' }, h(Icon, { name: failed ? 'warn' : 'pulse', cls: 'ico-lg' })),
    h('div', { class: 'verdict-copy' },
      h('b', null, (failed ? failed + ' 条消息未送达' : '') + (failed && unresolved ? ' · ' : '') + (unresolved ? unresolved + ' 条消息正在自动核对' : '')),
      h('span', null, failed ? '下方按原因说明了每条消息为什么没发出去；可忽略不需要的旧记录（只收起提醒，不影响聊天，也不会重发）。' : '这些是发送时未立即拿到回执的消息，系统正在自动核对，不需要你手动确认。'),
      groups.length ? h('div', { class: 'meta-row', style: { marginTop: '6px' } }, groups.slice(0, 4).map((g) => h(Chip, { key: g.key, tone: g.tone === 'err' ? 'err' : 'warn' }, g.label + ' ' + g.count + ' 条'))) : null
    ),
    h('div', { class: 'verdict-act' },
      failed ? h(Btn, { variant: 'primary', size: 'sm', onClick: () => scrollToId('rc-failed') }, '处理发送记录') : null,
      !failed && unresolved ? h(Btn, { variant: 'primary', size: 'sm', onClick: () => scrollToId('rc-pending') }, '查看核对记录') : null
    )
  );
}

function scrollToId(id) {
  const el = document.getElementById(id);
  if (el && el.scrollIntoView) el.scrollIntoView({ behavior: 'smooth', block: 'start' });
}

function Diagnostics({ data, doc }) {
  if (!doc) return null;
  const docData = doc.report || data.doctor || {};
  const workers = doc.workers || data.workers || [];
  const werrors = doc.worker_errors || data.worker_errors || [];
  const satori = doc.satori || data.satori || {};
  const conns = satori.connections || [];
  const dispatch = (data && data.dispatch) || {};
  const lat = (m) => (m && m.n ? ('p50 ' + Math.round(m.p50 || 0) + ' · p95 ' + Math.round(m.p95 || 0) + ' ms') : '—');
  return h('div', { class: 'stack' },
    werrors.length ? h(Alert, { tone: 'err', icon: 'warn' }, h('div', null, werrors.map((w, i) => h('div', { key: i, class: 'mono', style: { fontSize: '12px' } }, (w.feature || '?') + ' · 失败 ' + (w.failures || 0) + ' 次 · ' + (w.last_error || '') + (w.backoff_until ? ' · 退避至 ' + cnDateTime(w.backoff_until * 1000) : ''))))) : null,
    h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '4px' } }, '运行诊断', h('span', { class: 'sec-count' }, docData.ok ? ' 健康' : ' 需要关注')),
      h('div', { class: 'diag-grid' },
        h('div', { class: 'diag-cell' }, h('span', { class: 'cf-hint' }, '事件处理'), h('b', { class: 'num' }, lat(dispatch.route_ms))),
        h('div', { class: 'diag-cell' }, h('span', { class: 'cf-hint' }, '插件处理'), h('b', { class: 'num' }, lat(dispatch.handler_ms))),
        h('div', { class: 'diag-cell' }, h('span', { class: 'cf-hint' }, '队列等待'), h('b', { class: 'num' }, lat(dispatch.queue_ms))),
        h('div', { class: 'diag-cell' }, h('span', { class: 'cf-hint' }, '累计事件'), h('b', { class: 'num' }, fmtNum(dispatch.events_total || 0)))
      )
    ),
    h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '6px' } }, '连接与插件进程', h('span', { class: 'sec-count' }, conns.length + ' 个连接 · ' + workers.length + ' 个进程')),
      conns.length ? h('div', { class: 'diag-conns' }, conns.map((c) => h('div', { key: c.connection_id || c.login_id, class: 'diag-conn' },
        h(Dot, { state: connLive(c) ? 'ok' : 'warn', live: connLive(c) }),
        h('b', null, (c.name || c.nick || c.login_id || '账号') + ' · ' + (c.self_id || '')),
        h('span', { class: 'cf-hint mono' }, (c.adapter || c.platform || '') + (c.endpoint ? ' · ' + String(c.endpoint).replace(/^https?:\/\//, '') : '') + ' · 事件 ' + fmtNum(c.total_events || 0))
      ))) : h('div', { class: 'cf-hint' }, '还没有平台连接。'),
      workers.length ? h('div', { class: 'meta-row', style: { marginTop: '8px' } }, workers.map((w) => h(Chip, { key: w.worker_id || w.feature, tone: w.alive ? 'ok' : 'warn', cls: 'mono' }, (w.feature || '?') + ' #' + (w.pid || '?') + (w.inflight ? ' · ' + w.inflight + ' 在途' : '') + (w.alive ? '' : ' · 已退出')))) : h('div', { class: 'cf-hint', style: { marginTop: '8px' } }, '当前没有常驻插件进程（按需启动、空闲休眠）。'),
      (docData.platform || docData.packages) ? h('details', { class: 'cfg-adv-details', style: { marginTop: '8px' } },
        h('summary', { class: 'cf-mini-label', style: { cursor: 'pointer' } }, '平台与包检查（' + (docData.packages || []).length + ' 个包）'),
        h('div', { class: 'meta-row', style: { marginTop: '6px' } },
          (docData.platform ? [['系统', docData.platform.os], ['架构', docData.platform.arch], ['页大小', docData.platform.page_size], ['Android API', docData.platform.android_api]].filter(([, v]) => v != null).map(([k, v]) => h(Chip, { key: k, cls: 'chip-outline' }, k + ' ' + v)) : []),
          h(Chip, { tone: docData.ok ? 'ok' : 'err' }, docData.ok ? '包检查通过' : '包检查异常')
        )
      ) : null
    )
  );
}

export function RecoveryPage() {
  const data = useStore((s) => s.data);
  const rv = useStore((s) => s.recovery);
  const [busy, setBusy] = useState('');
  useEffect(() => {
    loadRecovery(false);
    const t = setInterval(() => { if (document.visibilityState === 'visible') loadRecovery(true); }, 6000);
    return () => clearInterval(t);
  }, []);
  const failed = rv.failed || [];
  const dismissed = rv.dismissed || [];
  const receipts = rv.receipts || [];
  const unverified = rv.unverified || [];
  const tasks = rv.tasks || [];
  const groups = useMemo(() => failedReasonGroups(failed), [failed]);
  const failFilter = rv.failFilter && groups.some((g) => g.key === rv.failFilter) ? rv.failFilter : 'all';
  const shownFailed = failFilter === 'all' ? failed : failed.filter((r) => receiptReason(r).key === failFilter);
  const patch = (p) => setS({ recovery: { ...getS().recovery, ...p } });
  const doc = rv.doctorLive || null;

  const reconcileAll = async () => {
    if (busy) return;
    setBusy('reconcileAll');
    try {
      const r = await withBusy(() => api('/api/reconcile', { method: 'POST', timeout: 120000 }));
      toast('核对完成：已确认 ' + (r.sent || 0) + ' · 仍在核对 ' + (r.pending || 0) + ' · 未送达 ' + (r.failed || 0) + (r.unverified ? ' · 停止核对 ' + r.unverified : ''), 'ok');
      await loadRecovery(true); refreshState();
    } catch (e) { toast('核对失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  const dismissAllFailed = async () => {
    const ok = await confirmDialog({ title: '忽略全部 ' + failed.length + ' 条未送达记录？', body: '只是收起提醒，不会重发、不会删除已有回执；之后会收进「已忽略的历史失败」。', confirmLabel: '全部忽略', danger: true });
    if (!ok) return;
    try { const r = await withBusy(() => api('/api/receipts/dismiss-failed', { method: 'POST' })); toast('已忽略 ' + (r.dismissed != null ? r.dismissed : failed.length) + ' 条失败记录', 'ok'); await loadRecovery(true); refreshState(); }
    catch (e) { toast('操作失败：' + (e.message || e), 'err'); }
  };
  const dismissPending = async (scope) => {
    const ok = await confirmDialog({ title: '不再提醒全部待确认回执？', body: '系统会停止为这些待确认消息显示提醒；已经收到的消息不受影响，也不会删除回执记录。', confirmLabel: '全部不再提醒', danger: true });
    if (!ok) return;
    try { await withBusy(() => api('/api/receipts/dismiss-all', { method: 'POST', body: { scope: scope || 'all' } })); toast('已停止提醒全部待确认回执', 'ok'); await loadRecovery(true); refreshState(); }
    catch (e) { toast('操作失败：' + (e.message || e), 'err'); }
  };
  const tasksSorted = useMemo(() => {
    const score = (t) => (Number(t.failures || 0) > 0 || t.last_error ? 0 : t.active ? 1 : 2);
    return tasks.slice().sort((a, b) => score(a) - score(b) || Number(b.failures || 0) - Number(a.failures || 0) || Number(a.next_run || 0) - Number(b.next_run || 0) || String(a.id || '').localeCompare(String(b.id || '')));
  }, [tasks]);
  const tasksShown = rv.tasksExpanded ? tasksSorted : tasksSorted.slice(0, 8);
  const activeTasks = tasks.filter((t) => t.active).length, failedTasks = tasks.filter((t) => Number(t.failures || 0) > 0).length;
  const subline = failed.length || receipts.length ? ((failed.length ? failed.length + ' 条未送达' : '') + (failed.length && receipts.length ? ' · ' : '') + (receipts.length ? receipts.length + ' 条待确认' : '')) : '回执与定时任务一切正常';

  return h('div', { class: 'stack recovery-page' },
    h(PageHead, { title: '运行状态', sub: subline, actions: h(Fragment, null,
      h(Btn, { variant: 'outline', size: 'sm', icon: 'refresh', busy: !!busy, onClick: async () => { await loadRecovery(true); await refreshState(); toast('已刷新运行状态', 'ok'); } }, '刷新'),
      h(Btn, { variant: 'ghost', size: 'sm', icon: 'sliders', onClick: async () => { try { const d = await api('/api/doctor'); patch({ doctorLive: d }); toast('诊断已刷新', 'ok'); } catch (e) { toast('诊断失败：' + (e.message || e), 'err'); } } }, '重新诊断')
    ) }),
    h(TaskViewNav, { view: 'recovery' }),
    (rv.failed === null && rv.receipts === null && !rv.error) ? h(Loading, { text: '正在读取回执与定时任务…' }) : null,
    rv.error ? h(Alert, { tone: 'err', icon: 'warn' }, rv.error) : null,
    rv.failed !== null || rv.receipts !== null ? h(Verdict, { data, rv }) : null,

    (failed.length > 0) ? h(Section, { id: 'rc-failed', title: '发送失败', count: failed.length + ' 条', actions: h(Btn, { variant: 'ghost', size: 'sm', icon: 'close', onClick: dismissAllFailed }, '忽略全部') },
      groups.length > 1 ? h('div', { class: 'fail-reasons', role: 'tablist', 'aria-label': '按失败原因筛选' },
        [['all', '全部', failed.length, ''], ...groups.map((g) => [g.key, g.label, g.count, g.tone])].map(([k, label, n, tone]) => h('button', { key: k, type: 'button', role: 'tab', 'aria-selected': failFilter === k ? 'true' : 'false', class: 'chip-btn chip-btn-sm' + (failFilter === k ? ' on' : ''), onClick: () => patch({ failFilter: k }) }, label, h('span', { class: 'n' }, String(n))))) : null,
      h('div', { class: 'rc-list' }, shownFailed.map((r) => h(ReceiptCard, { key: r.receipt_id, r, mode: 'failed', data })))
    ) : null,
    dismissed.length ? h('details', { class: 'card rc-dismissed', open: rv.openDismissed, onToggle: (e) => patch({ openDismissed: e.currentTarget.open }) },
      h('summary', null, '已忽略的历史失败 ' + dismissed.length + ' 条'),
      rv.openDismissed ? h('div', { class: 'rc-list', style: { marginTop: '10px' } }, dismissed.map((r) => h(ReceiptCard, { key: r.receipt_id, r: { ...r, _dismissed: true }, mode: 'failed', data }))) : null
    ) : null,

    (receipts.length > 0) ? h(Section, { id: 'rc-pending', title: '待确认回执', count: receipts.length + ' 条', actions: h(Fragment, null,
      h(Btn, { variant: 'primary', size: 'sm', icon: 'pulse', busy: busy === 'reconcileAll', onClick: reconcileAll }, '全部核对'),
      h(Btn, { variant: 'ghost', size: 'sm', icon: 'close', onClick: () => dismissPending('all') }, '全部不再提醒')
    ) },
      h('p', { class: 'cf-desc rc-hint' }, '发送时没立即拿到回执的消息，系统只查询记录核对、不会重复发送；点击「全部核对」可立即查询一遍。'),
      h('div', { class: 'rc-list' }, receipts.map((r) => h(ReceiptCard, { key: r.receipt_id, r, mode: 'pending', data })))
    ) : null,
    unverified.length ? h('details', { class: 'card rc-dismissed', open: rv.openUnverified, onToggle: (e) => patch({ openUnverified: e.currentTarget.open }) },
      h('summary', null, '已停止自动核对的历史 ' + unverified.length + ' 条'),
      rv.openUnverified ? h('div', { class: 'rc-list', style: { marginTop: '10px' } }, unverified.map((r) => h(ReceiptCard, { key: r.receipt_id, r, mode: 'pending', data }))) : null
    ) : null,

    h(Section, { id: 'rc-tasks', title: '定时任务', count: rv.tasks ? (tasks.length + ' 个 · ' + activeTasks + ' 个启用' + (failedTasks ? ' · ' + failedTasks + ' 个有失败' : '')) : '', actions: rv.tasks && tasks.length > 8 ? h(Btn, { variant: 'ghost', size: 'sm', onClick: () => patch({ tasksExpanded: !rv.tasksExpanded }) }, rv.tasksExpanded ? '收起任务' : '展开全部 ' + tasks.length + ' 个') : null },
      rv.tasksError ? h(Alert, { tone: 'warn', icon: 'warn' }, rv.tasksError) : null,
      rv.tasks === null ? h(Loading, { text: '正在读取定时任务…' }) : (tasks.length ? h('div', { class: 'rc-list rc-task-grid' }, tasksShown.map((t) => h(TaskCard, { key: t.id, t }))) : h('div', { class: 'card' }, h(Empty, { icon: 'clock', title: '暂无定时任务', desc: '插件的周期任务（日报、清理、轮询等）会登记在这里。' })))
    ),

    h(Section, { id: 'rc-diag', title: '诊断与进程', count: '' }, h(Diagnostics, { data, doc }))
  );
}
