/* 插件面板弹层：声明式面板数据 + 动作（确认/参数/结果）、资源页面 iframe、防撤回专属工作台。 */
import { h, Fragment, useState, useEffect, useRef, useMemo } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy } from '../core/store.js';
import { openSheet, closeSheet, go } from '../core/router.js';
import { refreshState, pluginById, connections, connLive } from '../core/data.js';
import { api, authToken } from '../core/api.js';
import { clone, parseTarget, platShort, humanizeKey, draftConfig } from '../domain/schema.js';
import { openPicker } from './picker.js';
import { Icon } from '../ui/icons.js';
import { Btn, Chip, Empty, Spinner, Alert, KV } from '../ui/primitives.js';

export function openPanel(pkgId, panelId) {
  openSheet({ type: 'panel', pluginId: pkgId, panelId });
}

const HIDE_GENERIC = new Set(['save_file', 'reset_file', 'sticker_delete', 'room_detail', 'room_save', 'room_delete', 'room_clear', 'save_rule', 'toggle_rule', 'delete_rule', 'restore_rule', 'save_settings', 'inbox_clear', 'confirm_kick', 'plan_kick', 'warn', 'auto_run']);
const ACTION_PARAMS = {
  probe: [{ key: 'rid', label: '直播间号 / 抖音号', placeholder: '输入直播间号，如 12345678' }],
  test_send: [{ key: 'group', label: '群号（可选，留空取第一个目标）', placeholder: '留空用默认目标' }],
  run_slot_now: [{ key: 'slot', label: '要生成的定时档', type: 'select', options: [['daily', '日报'], ['weekly', '周报'], ['monthly', '月报'], ['hot_topics', '热点榜']], defaultValue: 'daily' }],
};
const SEND_ACTIONS = new Set(['digest_now', 'report_now', 'poll_now', 'test_send', 'test_phone', 'scan']);
const WARN_CLEAR = new Set(['reset_seen', 'clear_all', 'clear_cache_all']);

function needsConfirm(act) {
  if (!act) return false;
  if (String(act.confirm || '').trim() !== '' || act.dangerous) return true;
  if (SEND_ACTIONS.has(act.id) || WARN_CLEAR.has(act.id)) return true;
  return /试发|推送|立即发送/.test(act.label || '') && !/不发送|预览/.test(act.label || '');
}
function confirmReason(act, pkg) {
  if (SEND_ACTIONS.has(act.id) || /发送|推送|试发|提醒/.test(act.label || '')) {
    const f = pkg && (pkg.features || [])[0];
    const n = f && f.config && Array.isArray(f.config.targets) ? f.config.targets.length : 0;
    return '这个动作会立即向已配置的推送目标发送消息' + (n ? '（当前配置 ' + n + ' 个目标）' : '') + '，确认现在执行？';
  }
  if (act.id === 'reset_seen') return '清空去重记录后，最近已经推送过的资讯可能会被当作新内容再次推送。确认清空？';
  return act.dangerous ? '这是需要谨慎的操作，执行后可能立即生效或不可直接撤销。确认继续？' : '确认现在执行「' + (act.label || act.id) + '」？';
}

function fmtScalar(v, key) {
  if (v === null || v === undefined) return '—';
  if (typeof v === 'boolean') return v ? '是' : '否';
  return String(v);
}
function headline(item, i) {
  if (!item || typeof item !== 'object') return '第 ' + (i + 1) + ' 项';
  const title = item.name || item.nickname || item.title || item.match || item.group || item.group_name || item.user || item.key || item.rid || item.id || '';
  const sub = item.text || item.summary || item.note || item.message || '';
  return '第 ' + (i + 1) + ' 项' + (title ? ' · ' + String(title).slice(0, 32) : '') + (sub && sub !== title ? ' · ' + String(sub).slice(0, 36) : '');
}

export function FriendlyValue({ v, key = '', depth = 0 }) {
  if (Array.isArray(v)) {
    if (!v.length) return h('span', { class: 'faint' }, '空');
    if (v.every((x) => x === null || typeof x !== 'object')) {
      // 短值用胶囊；长文本/模板/路径改为整行可换行文本块，避免 nowrap 胶囊把文字顶出卡片
      const chips = [], blocks = [];
      v.slice(0, 20).forEach((x, i) => {
        let text = fmtScalar(x, key);
        if (key === 'targets' && typeof x === 'string') { const t = parseTarget(x, 'red'); if (t) text = platShort(t.platform) + (t.kind === 'private' ? ' 私聊 ' : ' 群 ') + t.peer; }
        const long = text.length > 18 || /[\n\r]/.test(text) || /^(https?:\/\/|internal:|data:)/i.test(text);
        if (long) blocks.push(h('div', { key: 'b' + i, class: 'friendly-text' }, text));
        else chips.push(h(Chip, { key: i, cls: 'mono' }, text));
      });
      return h('div', { class: 'friendly-lines' },
        chips.length ? h('div', { class: 'meta-row' }, chips) : null,
        blocks.length ? h('div', { class: 'friendly-blocks' }, blocks) : null,
        v.length > 20 ? h('div', { class: 'friendly-more' }, h(Chip, { cls: 'chip-outline' }, '另 ' + (v.length - 20) + ' 项')) : null
      );
    }
    return h('div', { class: 'kv-folds' },
      v.slice(0, 15).map((item, i) => h('details', { key: i, class: 'kv-fold', open: i === 0 && v.length <= 3 }, h('summary', null, headline(item, i)), h('div', { class: 'kv-fold-body' }, h(FriendlyValue, { v: item, key, depth: depth + 1 })))),
      v.length > 15 ? h('div', { class: 'cf-hint' }, '仅显示前 15 项，共 ' + v.length + ' 项') : null
    );
  }
  if (v && typeof v === 'object') {
    const entries = Object.entries(v).filter(([k]) => !['panel', 'settings', 'raw'].includes(k));
    if (!entries.length) return h('span', { class: 'faint' }, '—');
    return h('div', { class: 'kv-list' },
      entries.map(([k, val]) => h('div', { key: k, class: 'kv-row' },
        h('span', { class: 'kv-k' }, humanizeKey(k)),
        h('span', { class: 'kv-v' }, h(FriendlyValue, { v: val, key: k, depth: depth + 1 }))
      ))
    );
  }
  if (typeof v === 'string' && v.length > 120) return h('div', { class: 'pre-wrap' }, v);
  return h('span', { class: 'panel-val' }, fmtScalar(v, key));
}

function PanelData({ data }) {
  if (data === null || data === undefined) return h('div', { class: 'cf-empty-inline' }, '暂无返回数据');
  if (Array.isArray(data)) return data.length ? h(FriendlyValue, { v: data, key: 'list' }) : h('div', { class: 'cf-empty-inline' }, '暂无记录');
  if (typeof data === 'object') {
    const entries = Object.entries(data).filter(([k]) => k !== 'panel');
    if (!entries.length) return h('div', { class: 'cf-empty-inline' }, '暂无返回数据');
    return h('div', { class: 'kv-list' }, entries.map(([k, v]) => h('div', { key: k, class: 'kv-row' }, h('span', { class: 'kv-k' }, humanizeKey(k)), h('span', { class: 'kv-v' }, h(FriendlyValue, { v, key: k })))));
  }
  return h('div', { class: 'kv-list' }, h('div', { class: 'kv-row' }, h('span', { class: 'kv-k' }, '结果'), h('span', { class: 'kv-v' }, fmtScalar(data, ''))));
}

function ActionResultView({ r }) {
  if (!r) return null;
  if (!r.ok) return h(Alert, { tone: 'err', icon: 'warn' }, h('b', null, '未完成' + (r.label ? '：' + r.label : '')), h('div', null, r.message || '操作未成功，请查看提示原因'));
  const value = r.value === undefined ? {} : r.value;
  if (value && typeof value === 'object' && (typeof value.text === 'string' || typeof value.welcome_text === 'string') && (value.welcome_text !== undefined || value.farewell_text !== undefined || value.verify_question !== undefined)) {
    const main = value.welcome_text || value.text || '';
    const fare = value.farewell_text || '';
    return h(Alert, { tone: 'ok', icon: 'check' }, h('b', null, '文案预览（未发送进群）'),
      main ? h('div', { class: 'cf-preview-body', style: { marginTop: '6px' } }, main) : h('div', { class: 'cf-empty-inline' }, '欢迎文字为空'),
      fare ? h(Fragment, null, h('div', { class: 'cf-mini-label', style: { marginTop: '8px' } }, '送别语预览'), h('div', { class: 'cf-preview-body' }, fare)) : null
    );
  }
  const empty = value === null || value === undefined || (typeof value === 'object' && !Object.keys(value).length);
  return h(Alert, { tone: 'ok', icon: 'check' }, h('b', null, r.heading || ('已完成：' + (r.label || '操作'))), empty ? null : h('div', { style: { marginTop: '6px' } }, h(PanelData, { data: value })));
}

export function PanelSheet({ sheet }) {
  const pkg = useStore((s) => pluginById(s.data, sheet.pluginId));
  const data = useStore((s) => s.data);
  const [state, setState] = useState({ loading: true, error: '', errorStatus: 0, decl: null, data: null, resource: '', seq: 0 });
  const [result, setResult] = useState(null);
  const [busyAct, setBusyAct] = useState('');
  const [gated, setGated] = useState(false);
  const [params, setParams] = useState({});
  const seqRef = useRef(0);
  const decl = state.decl || (pkg && (pkg.panels || []).find((p) => p.id === sheet.panelId)) || null;

  const load = async (silent) => {
    const my = ++seqRef.current;
    if (!silent) setState((s) => ({ ...s, loading: true, error: '', errorStatus: 0 }));
    try {
      const r = await api('/api/plugins/' + encodeURIComponent(sheet.pluginId) + '/panel/' + encodeURIComponent(sheet.panelId));
      if (my !== seqRef.current) return;
      setGated(false);
      setState({ loading: false, error: '', errorStatus: 0, decl: r.panel || decl, data: r.data === undefined ? null : r.data, resource: r.resource || '' });
    } catch (e) {
      if (my !== seqRef.current) return;
      const st = e.status || 0;
      if (st === 409) { setGated(true); setState({ loading: false, error: '', errorStatus: 409, decl, data: null, resource: '' }); return; }
      setState({ loading: false, error: e.message || '读取面板失败', errorStatus: st, decl, data: null, resource: '' });
    }
  };
  useEffect(() => { load(false); }, [sheet.pluginId, sheet.panelId]);
  useEffect(() => {
    const onKey = (e) => { if (e.key === 'Escape') closeSheet(); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);

  const enableAndEnter = async () => {
    if (!pkg) return;
    const feat = (pkg.features || []).find((f) => f.id === pkg.id) || (pkg.features || [])[0];
    try {
      await withBusy(async () => {
        await api('/api/plugins/' + encodeURIComponent(feat ? feat.id : pkg.id) + '/enable', { method: 'POST', body: { enabled: true } });
        await refreshState(true);
      });
      toast('已开启「' + (pkg.display_name || pkg.id) + '」', 'ok');
      load(false);
    } catch (e) { toast('启用失败：' + (e.message || e), 'err'); }
  };

  const runAction = async (act) => {
    if (busyAct) return;
    const need = needsConfirm(act);
    if (need) {
      const ok = await confirmDialog({ title: act.label || act.id, body: act.confirm ? act.confirm : confirmReason(act, pkg), confirmLabel: '确认执行', danger: !!act.dangerous });
      if (!ok) return;
    }
    setBusyAct(act.id);
    try {
      const body = {};
      if (String(act.confirm || '').trim() !== '') body.confirm = act.confirm;
      const p = {}; for (const [k, v] of Object.entries(params)) if (String(v || '').trim() !== '') p[k] = v;
      if (Object.keys(p).length) body.params = p;
      const r = await api('/api/plugins/' + encodeURIComponent(sheet.pluginId) + '/panel/' + encodeURIComponent(sheet.panelId) + '/action/' + encodeURIComponent(act.id), { method: 'POST', body, timeout: 100000 });
      setResult({ ok: true, label: act.label || act.id, value: r.result !== undefined ? r.result : r, heading: '已完成：' + (act.label || act.id) });
      load(true);
    } catch (e) {
      setResult({ ok: false, label: act.label || act.id, message: e.message || String(e) });
    } finally { setBusyAct(''); }
  };

  const title = (decl && decl.title) || sheet.panelId;
  const pkgName = pkg ? (pkg.display_name || pkg.id) : sheet.pluginId;
  const isResource = decl && decl.kind === 'resource';
  const isConfigPanel = !!(decl && decl.manages_config);
  const head = h(Fragment, null,
    h('div', { class: 'sheet-grip' }),
    h('header', { class: 'sheet-head' },
      h('div', { class: 'sheet-head-main' },
        h('h2', { class: 'sheet-title', id: 'sheet-title' }, title),
        h('p', { class: 'sheet-sub' }, pkgName + (isConfigPanel ? ' · 配置与运行都在这里' : (decl && decl.description ? ' · ' + decl.description : '')))
      ),
      h('div', { class: 'sheet-head-actions' },
        !isResource && decl ? h('button', { class: 'icon-btn', type: 'button', 'aria-label': '刷新面板数据', title: '刷新', onClick: () => load(false) }, h(Icon, { name: 'refresh' })) : null,
        pkg && !isConfigPanel ? h('button', { class: 'icon-btn', type: 'button', 'aria-label': '返回插件详情', title: '返回插件详情', onClick: () => { initDraftsSafe(pkg); openSheet({ type: 'plugin', id: pkg.id, focus: 'panels' }, { replace: true }); } }, h(Icon, { name: 'sliders' })) : null,
        h('button', { class: 'icon-btn', type: 'button', 'aria-label': '关闭', onClick: () => closeSheet() }, h(Icon, { name: 'close' }))
      )
    )
  );

  if (gated) {
    return h('div', null,
      h('div', { class: 'scrim', onClick: () => closeSheet() }),
      h('section', { class: 'sheet auto', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' }, head,
        h('div', { class: 'sheet-body' }, h('div', { class: 'card empty' },
          h('span', { class: 'empty-ico' }, h(Icon, { name: 'power' })),
          h('div', { class: 'empty-title' }, '「' + pkgName + '」尚未开启'),
          h('div', { class: 'empty-desc' }, '「' + title + '」依赖插件运行。开启后才能进入，已保存的配置与数据会保留。'),
          h('div', { class: 'empty-act row wrap', style: { justifyContent: 'center' } },
            h(Btn, { variant: 'primary', icon: 'power', onClick: enableAndEnter }, '启用并进入'),
            h(Btn, { variant: 'tonal', onClick: () => { if (pkg) { closeSheet({ force: true }); setTimeout(() => openPluginSafe(pkg), 30); } } }, '去详情设置'),
            h(Btn, { variant: 'ghost', onClick: () => closeSheet() }, '暂不')
          )
        ))
      )
    );
  }

  if (isResource) {
    const src = '/api/plugins/' + encodeURIComponent(sheet.pluginId) + '/panel/' + encodeURIComponent(sheet.panelId) + '/page?t=' + encodeURIComponent(authToken());
    return h('div', null,
      h('div', { class: 'scrim', onClick: () => closeSheet() }),
      h('section', { class: 'sheet wide resource', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' }, head,
        h('div', { class: 'sheet-body resource-body' },
          state.error ? h(Empty, { icon: 'warn', title: '页面加载失败', desc: state.error, children: h(Btn, { variant: 'tonal', size: 'sm', onClick: () => load(false) }, '重试') }) :
            h('iframe', { class: 'panel-frame', src, sandbox: 'allow-scripts allow-forms', title: title + ' 资源面板' })
        ),
        h('footer', { class: 'sheet-foot' },
          h('div', { class: 'sheet-foot-copy' }, h(Icon, { name: 'external', cls: 'ico-sm' }), '在独立页面打开可获得更大空间'),
          h('a', { class: 'btn btn-outline btn-sm', href: src, target: '_blank', rel: 'noopener' }, '新页面打开')
        )
      )
    );
  }

  return h('div', null,
    h('div', { class: 'scrim', onClick: () => closeSheet() }),
    h('section', { class: 'sheet', role: 'dialog', 'aria-modal': 'true', 'aria-labelledby': 'sheet-title' }, head,
      h('div', { class: 'sheet-body stack' },
        sheet.pluginId === 'ambient' ? h('div', { class: 'card card-pad cf-special' },
          h('div', { class: 'row-main' }, h('b', null, '角色与搭话记录'), h('span', { class: 'cf-desc' }, '人设文件、群规、世界状态与搭话明细已做成更易读的专属编辑页。')),
          h(Btn, { variant: 'primary', size: 'sm', icon: 'chat', onClick: () => { closeSheet({ force: true }); setTimeout(() => go('ambient'), 30); } }, '进入「群聊搭话」专页')) : null,
        sheet.pluginId === 'oai' ? h('div', { class: 'card card-pad cf-special' },
          h('div', { class: 'row-main' }, h('b', null, '模型供应商与 AI 房间'), h('span', { class: 'cf-desc' }, '供应商密钥、模型拉取、测速与房间管理请前往「AI 供应商」专页操作。')),
          h(Btn, { variant: 'primary', size: 'sm', icon: 'sparkle', onClick: () => { closeSheet({ force: true }); setTimeout(() => go('oai'), 30); } }, '进入「AI 供应商」专页')) : null,
        sheet.pluginId === 'anti_recall' ? h(RecallWorkbench, { pkg, decl, data: state.data, result, setResult, busyAct, runAction, reload: () => load(true) }) :
        h(Fragment, null,
          result ? h(ActionResultView, { r: result }) : null,
          decl && decl.description ? h('p', { class: 'cf-desc' }, decl.description) : null,
          state.loading && state.data === null ? h('div', { class: 'loading-row' }, h(Spinner), '正在读取面板数据…') : null,
          state.error ? h('div', { class: 'card empty' }, h('span', { class: 'empty-ico' }, h(Icon, { name: 'warn' })), h('div', { class: 'empty-title' }, '读取面板失败'), h('div', { class: 'empty-desc' }, state.error), h('div', { class: 'empty-act' }, h(Btn, { variant: 'tonal', size: 'sm', icon: 'refresh', onClick: () => load(false) }, '重试'))) : null,
          state.data !== null ? h('div', { class: 'card card-pad' }, h('div', { class: 'card-title', style: { marginBottom: '4px' } }, '当前状态', h('span', { class: 'sec-count' }, ' 实时读取')), h(PanelData, { data: state.data })) : null,
          (() => {
            const all = ((decl && decl.actions) || []).filter((a) => String(a.label || '').trim());
            const acts = all.filter((a) => !HIDE_GENERIC.has(a.id));
            if (!acts.length) return null;
            return h('div', { class: 'stack' },
              h('div', { class: 'sec-head', style: { margin: '4px 2px 0' } }, h('h3', { class: 'sec-title', style: { fontSize: '1rem' } }, '可用操作'), h('span', { class: 'sec-count' }, acts.length + ' 项')),
              acts.map((act) => {
                const spec = ACTION_PARAMS[act.id];
                const danger = !!act.dangerous || SEND_ACTIONS.has(act.id);
                if (!spec) return h('div', { key: act.id, class: 'row' }, h(Btn, { variant: danger ? 'danger-soft' : 'tonal', icon: danger ? 'send' : 'play', busy: busyAct === act.id, disabled: !!busyAct, onClick: () => runAction(act) }, act.label || act.id));
                return h('div', { key: act.id, class: 'card card-pad stack-sm' },
                  h('b', null, act.label || act.id),
                  spec.map((p) => p.type === 'select'
                    ? h('label', { key: p.key, class: 'cf-mini' }, h('span', null, p.label), h('select', { class: 'select', value: params[p.key] || p.defaultValue || '', onChange: (e) => setParams({ ...params, [p.key]: e.target.value }) }, p.options.map(([v, l]) => h('option', { key: v, value: v }, l))))
                    : h('label', { key: p.key, class: 'cf-mini' }, h('span', null, p.label), h('input', { class: 'input', type: 'text', value: params[p.key] || '', placeholder: p.placeholder || '', onInput: (e) => setParams({ ...params, [p.key]: e.target.value }) }))),
                  h('div', { class: 'row' }, h(Btn, { variant: danger ? 'danger-soft' : 'primary', size: 'sm', busy: busyAct === act.id, disabled: !!busyAct, onClick: () => runAction(act) }, act.label || act.id))
                );
              }),
              all.length > acts.length ? h('p', { class: 'cf-hint' }, '与具体配置或房间绑定的操作已并入插件「配置」页与对应专页，避免无参数误执行。') : null
            );
          })()
        )
      )
    )
  );
}

function initDraftsSafe(pkg) {
  const S = getS();
  const drafts = { ...(S.drafts || {}) }, base = { ...(S.base || {}) };
  if (!drafts[pkg.id]) {
    const pkgD = {}, pkgB = {};
    for (const f of pkg.features || []) { const m = draftConfig(pkg, f); pkgD[f.id] = clone(m); pkgB[f.id] = clone(m); }
    drafts[pkg.id] = pkgD; base[pkg.id] = pkgB; setS({ drafts, base });
  }
}
function openPluginSafe(pkg) {
  import('./plugin-sheet.js').then((m) => m.openPlugin(pkg.id)).catch(() => {});
}

/* 防撤回专属工作台：转存去处即时保存 + 试发 + 最近转存记录。 */
function RecallWorkbench({ pkg, data, result, setResult, busyAct, runAction, reload }) {
  const st = useStore((s) => s.data);
  const feat = (pkg && (pkg.features || [])[0]) || null;
  const cfg = (feat && feat.config) || {};
  const targets = Array.isArray(cfg.targets) ? cfg.targets.map(String) : [];
  const [manual, setManual] = useState('');
  const [busy, setBusy] = useState(false);
  const [validating, setValidating] = useState(false);
  const [vres, setVres] = useState({});
  const [text, setText] = useState('');
  const dplat = 'red';
  const conns = connections(st);
  const selfBtns = [];
  for (const c of conns) {
    if (!connLive(c) || !c.self_id) continue;
    const wx = c.platform === 'wechat' || c.platform === 'wx';
    const t = wx ? 'wechat:private:filehelper' : 'red:private:' + c.self_id;
    if (targets.some((x) => x.includes(t))) continue;
    selfBtns.push({ target: t, label: wx ? '微信文件传输助手' : '我自己的 QQ 私聊' });
  }
  const saveTargets = async (next, msg) => {
    setBusy(true);
    try {
      await api('/api/plugins/anti_recall/config', { method: 'POST', body: { config: { targets: next, target: '' }, replace_keys: ['targets'] } });
      await refreshState(true);
      if (msg) toast(msg, 'ok');
    } catch (e) { toast('保存去处失败：' + (e.message || e), 'err'); }
    finally { setBusy(false); }
  };
  const add = (raw) => {
    const parts = String(raw).split(/[\s,，;；\n]+/).map((x) => x.trim()).filter(Boolean);
    if (!parts.length) return;
    const next = targets.slice(); let added = 0;
    for (const p of parts) { const t = parseTarget(p, dplat); const key = t ? t.norm : p; if (!next.some((x) => { const tx = parseTarget(x, dplat); return (tx ? tx.norm : x) === key; })) { next.push(p); added++; } }
    if (!added) { toast('这些目标已经在去处列表里了', 'default'); return; }
    setManual('');
    saveTargets(next, '已添加 ' + added + ' 个去处并立即生效');
  };
  const validate = async () => {
    if (!targets.length) return;
    setValidating(true);
    try {
      const r = await api('/api/targets/validate', { method: 'POST', body: { targets: targets.slice(0, 20) } });
      const m = {};
      for (const it of r.results || []) { const t = parseTarget(it.input || '', dplat); m[t ? t.norm : it.input] = it; }
      setVres(m);
      toast('检测完成：' + (r.ok_count != null ? r.ok_count : (r.results || []).filter((x) => x.ok).length) + ' / ' + (r.results || []).length + ' 个可达', 'default');
    } catch (e) { toast('检测失败：' + (e.message || e), 'err'); }
    finally { setValidating(false); }
  };
  return h('div', { class: 'stack' },
    result ? h(ActionResultView, { r: result }) : null,
    data && data.uses_default_destination ? h(Alert, { tone: 'info', icon: 'info' }, '当前没有指定去处：撤回记录会自动发到号主自己的私聊。') : null,
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'card-title' }, '转存去处', h('span', { class: 'sec-count' }, targets.length ? ' ' + targets.length + ' 个' : ' 默认私聊')),
      targets.length ? h('div', { class: 'cf-target-list' }, targets.map((raw, i) => {
        const t = parseTarget(raw, dplat); const key = t ? t.norm : raw; const vr = vres[key];
        return h('div', { key: raw, class: 'cf-target' },
          h('span', { class: 'cf-kind ' + (t && t.kind === 'private' ? 'is-p' : 'is-g') }, t && t.kind === 'private' ? '私' : '群'),
          h('span', { class: 'row-main' },
            h('span', { class: 'cf-target-title' }, (vr && vr.name) || (t ? platShort(t.platform) + (t.kind === 'private' ? ' 私聊 ' : ' 群 ') + t.peer : raw)),
            h('span', { class: 'cf-target-sub mono' }, key),
            vr ? h('span', { class: 'cf-target-st ' + (vr.ok ? 'ok' : 'bad') }, vr.ok ? (vr.is_self ? '可达 · 你自己' : '可达') : '不可达' + (vr.reason ? '：' + vr.reason : '')) : null
          ),
          h('button', { type: 'button', class: 'cf-x', 'aria-label': '移除这个去处', disabled: busy, onClick: () => saveTargets(targets.filter((_, j) => j !== i), '已移除 1 个去处并立即生效') }, h(Icon, { name: 'close', cls: 'ico-sm' }))
        );
      })) : h('div', { class: 'cf-empty-inline' }, '尚未指定去处；留空自动发到号主自己的私聊。'),
      h('div', { class: 'cf-add-row' },
        h(Btn, { variant: 'tonal', size: 'sm', icon: 'search', disabled: busy, onClick: () => openPicker({ title: '挑选转存去处', sub: '可跨平台挑选群聊或联系人', mode: 'targets', selected: targets, onCommit: (vals) => { const next = targets.slice(); for (const v of vals) { const tv = parseTarget(v, dplat); if (!next.some((x) => { const tx = parseTarget(x, dplat); return (tx ? tx.norm : x) === (tv ? tv.norm : v); })) next.push(v); } if (next.length > targets.length) saveTargets(next, '已添加 ' + (next.length - targets.length) + ' 个去处并立即生效'); } }) }, '挑群 / 挑人添加'),
        h(Btn, { variant: 'outline', size: 'sm', icon: 'shield', busy: validating, disabled: busy || !targets.length, onClick: validate }, '检测可达性'),
        selfBtns.map((s) => h(Btn, { key: s.target, variant: 'outline', size: 'sm', icon: 'plus', disabled: busy, title: s.target, onClick: () => add(s.target) }, s.label))
      ),
      h('div', { class: 'cf-add-row' },
        h('input', { class: 'input input-sm grow', type: 'text', value: manual, placeholder: '手动输入：群号、private:QQ号 或微信 wxid_', 'aria-label': '手动添加去处', onInput: (e) => setManual(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); add(manual); } } }),
        h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled: busy, onClick: () => add(manual) }, '添加')
      )
    ),
    h('div', { class: 'row wrap' },
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'send', busy: busyAct === 'test_send', disabled: !!busyAct, onClick: () => runAction({ id: 'test_send', label: '向当前去处试发一条', confirm: '确认向当前转存去处发送一条防撤回测试消息？只在你确认后发送一次。' }) }, '向当前去处试发一条'),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'trash', busy: busyAct === 'clear_recent', disabled: !!busyAct, onClick: () => runAction({ id: 'clear_recent', label: '清空最近记录', confirm: '确认清空面板里的最近转存记录？不会撤回已发出的消息。' }) }, '清空最近记录'),
      h(Btn, { variant: 'ghost', size: 'sm', icon: 'sliders', onClick: () => { initDraftsSafe(pkg); import('./plugin-sheet.js').then((m) => m.openPlugin(pkg.id, { focus: 'config' })).catch(() => {}); } }, '编辑全部配置')
    ),
    data ? h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '4px' } }, '当前状态', h('span', { class: 'sec-count' }, ' 实时读取')),
      h(PanelData, { data: Object.fromEntries(Object.entries(data).filter(([k]) => !['recent'].includes(k))) }),
      Array.isArray(data.recent) && data.recent.length ? h('div', { style: { marginTop: '8px' } }, h('div', { class: 'cf-mini-label' }, '最近转存记录'), h('div', { class: 'kv-folds' }, data.recent.slice(0, 10).map((it, i) => h('details', { key: i, class: 'kv-fold' }, h('summary', null, headline(it, i)), h('div', { class: 'kv-fold-body' }, h(FriendlyValue, { v: it })))))) : null
    ) : null
  );
}
