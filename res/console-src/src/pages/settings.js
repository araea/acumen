/* 系统设置：日常（指令前缀/自动更新/更新源/控制台）、账号、范围（黑白名单）、维护（路径/诊断/启停）。 */
import { h, Fragment, useState, useEffect, useMemo, useRef } from '../core/runtime.js';
import { useStore, setS, getS, toast, confirmDialog, withBusy } from '../core/store.js';
import { go, openSheet } from '../core/router.js';
import { refreshState, connections, connLive, pluginById, sectionOf, sectionIcon, MODULE_LABELS, avatarSrc } from '../core/data.js';
import { api } from '../core/api.js';
import { clone, parseTarget, platShort } from '../domain/schema.js';
import { appearance } from '../core/appearance.js';
import { norm, queryTerms, matchAll, fmtUptime, fmtSize, cnDateTime } from '../core/util.js';
import { openPicker } from './picker.js';
import { ensureHelp } from './help.js';
import { Icon } from '../ui/icons.js';
import { Avatar } from '../ui/primitives.js';
import { Btn, IconBtn, Chip, Dot, Switch, Segmented, SearchBox, Field, Empty, PageHead, SectionHead, Loading, Alert, KV } from '../ui/primitives.js';

const SORT_CHANNELS = ['stable', 'beta'];

export function buildSettingsForm(s) {
  const u = s.update || {}, c = s.console || {}, gf = s.global_filter || {};
  const chans = {};
  for (const [k, v] of Object.entries(s.channels || {})) chans[k] = { white: (v && v.white || []).slice(), black: (v && v.black || []).slice() };
  return {
    command_prefix: (s.command_prefix || ['!']).slice(),
    global_filter: { enable_blacklist: !!gf.enable_blacklist, blacklist: (gf.blacklist || []).slice(), enable_whitelist: !!gf.enable_whitelist, whitelist: (gf.whitelist || []).slice() },
    channels: chans,
    update: { auto: !!u.auto, repositories: (u.repositories || []).slice(), channel: u.channel || 'stable', window_start: u.window_start || '03:00', window_end: u.window_end || '05:00', jitter_seconds: Number(u.jitter_seconds || 0), check_interval_minutes: Number(u.check_interval_minutes || 360) },
    console: { enabled: !!c.enabled, bind: c.bind || '127.0.0.1', port: Number(c.port || 7802) },
    bots: (s.bots || []).map((b) => ({ id: b.id, enabled: !!b.enabled, protocol: b.protocol || 'satori', url: b.url || '', module: b.module || '', token: b.token_set ? '********' : '', token_clear: false, token_set: !!b.token_set, follows_module: !!b.follows_module, module_status: b.module_status || null })),
  };
}

export async function loadSettings(silent) {
  if (!silent) setS({ settings: { ...getS().settings, loading: true, error: '' } });
  try {
    const d = await api('/api/settings');
    const form = buildSettingsForm(d.settings || {});
    setS({ settings: { ...getS().settings, data: d, form, initial: JSON.stringify(form), backup: null, loading: false, error: '', modules: d.modules || [], module_error: d.module_error || '', backupList: d.backups || [] } });
  } catch (e) { setS({ settings: { ...getS().settings, loading: false, error: e.message || '读取设置失败' } }); }
}

const formDirty = (st) => !!st.form && !!st.initial && JSON.stringify(st.form) !== st.initial;

function patchForm(fn) {
  const S = getS();
  const form = clone(S.settings.form || {});
  fn(form);
  setS({ settings: { ...S.settings, form } });
}

function settingsPayload(form, initial) {
  const ini = JSON.parse(initial);
  const out = {};
  if (JSON.stringify(form.command_prefix) !== JSON.stringify(ini.command_prefix)) out.command_prefix = form.command_prefix;
  if (JSON.stringify(form.global_filter) !== JSON.stringify(ini.global_filter)) out.global_filter = form.global_filter;
  const chans = {};
  for (const [feat, v] of Object.entries(form.channels)) {
    const o = ini.channels[feat];
    if (!o || JSON.stringify(o) !== JSON.stringify(v)) {
      const white = (v.white || []).filter(Boolean), black = (v.black || []).filter(Boolean);
      chans[feat] = { white, black };
      if (!white.length && !black.length) chans[feat].remove = true;
    }
  }
  for (const feat of Object.keys(ini.channels)) if (!(feat in form.channels)) chans[feat] = { white: [], black: [], remove: true };
  if (Object.keys(chans).length) out.channels = chans;
  if (JSON.stringify(form.update) !== JSON.stringify(ini.update)) out.update = form.update;
  if (JSON.stringify(form.console) !== JSON.stringify(ini.console)) out.console = form.console;
  if (JSON.stringify(form.bots) !== JSON.stringify(ini.bots)) {
    out.bots = form.bots.map((b) => ({ id: b.id, enabled: !!b.enabled, protocol: b.protocol, url: String(b.url || '').trim(), module: b.module || '', token: b.token, token_clear: !!b.token_clear }));
  }
  return out;
}

function validateSettings(form) {
  const errs = [];
  const pref = form.command_prefix || [];
  if (!pref.length) errs.push('至少保留一个指令前缀');
  if (pref.length > 8) errs.push('指令前缀最多 8 个');
  if (pref.some((p) => Array.from(String(p)).length > 8)) errs.push('每个指令前缀最多 8 个字符');
  if (new Set(pref).size !== pref.length) errs.push('指令前缀不能重复');
  const port = Number(form.console.port);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) errs.push('控制台端口需要在 1024–65535 之间');
  if (!/^(127\.|localhost|::1|\[::1\])/.test(String(form.console.bind || ''))) errs.push('控制台只允许绑定本机回环地址（127.x / localhost / ::1）');
  if (!(Number(form.update.check_interval_minutes) >= 5)) errs.push('检查更新间隔至少 5 分钟');
  if (!(Number(form.update.jitter_seconds) >= 0)) errs.push('随机抖动不能为负数');
  if (!/^\d{2}:\d{2}$/.test(form.update.window_start) || !/^\d{2}:\d{2}$/.test(form.update.window_end)) errs.push('维护时段需要 HH:MM 格式');
  for (const b of form.bots) {
    if (!b.id) errs.push('账号需要一个 ID');
    const url = String(b.url || '').trim();
    if (url && !/^(https?|wss?):\/\//.test(url)) errs.push('账号 ' + b.id + ' 的地址需要以 http://、https://、ws:// 或 wss:// 开头');
  }
  return errs;
}

function saveSettingsNow() {
  const S = getS();
  const st = S.settings;
  if (!st.form || !formDirty(st) || st.saving) { if (!formDirty(st)) toast('没有需要保存的修改'); return; }
  const errs = validateSettings(st.form);
  if (errs.length) { toast(errs[0], 'err'); return; }
  const payload = settingsPayload(st.form, st.initial);
  setS({ settings: { ...st, saving: true } });
  api('/api/settings', { method: 'POST', body: payload }).then(async (res) => {
    const form = buildSettingsForm(res.settings || (await api('/api/settings')).settings || {});
    const changed = res.changed || [];
    const notes = [];
    if (changed.length) notes.push('已保存：' + changed.join('、'));
    if (res.backup) notes.push('自动备份 ' + res.backup);
    if (res.restart_required) notes.push('控制台监听变更需重启宿主后生效');
    if (res.satori_restarted) notes.push('连接正在重新建立');
    toast(notes.join(' · ') || '设置已保存', 'ok');
    setS({ settings: { ...getS().settings, data: { ...(getS().settings.data || {}), ...(res.modules ? res : {}) }, form, initial: JSON.stringify(form), saving: false, backup: res.backup || null, modules: res.modules || getS().settings.modules, module_error: res.module_error || '', backupList: res.backups || getS().settings.backupList || [] } });
    await refreshState(true);
  }).catch((e) => { setS({ settings: { ...getS().settings, saving: false } }); toast('保存失败：' + (e.message || e), 'err'); });
}

/* ---------- 指令前缀 ---------- */
function PrefixEditor({ list }) {
  const [text, setText] = useState('');
  const [err, setErr] = useState('');
  const add = (raw) => {
    const v = String(raw || '').trim();
    setErr('');
    if (!v) return;
    if (Array.from(v).length > 8) { setErr('每个前缀最多 8 个字符'); return; }
    if (list.includes(v)) { setErr('这个前缀已经添加过了'); return; }
    if (list.length >= 8) { setErr('最多添加 8 个前缀'); return; }
    patchForm((f) => { f.command_prefix = [...f.command_prefix, v]; });
    setText('');
  };
  const remove = (v) => { if (list.length <= 1) { setErr('至少保留一个指令前缀'); return; } setErr(''); patchForm((f) => { f.command_prefix = f.command_prefix.filter((x) => x !== v); }); };
  const makePrimary = (v) => patchForm((f) => { f.command_prefix = [v, ...f.command_prefix.filter((x) => x !== v)]; });
  const quick = ['/', '!', '?', '#'].filter((q) => !list.includes(q));
  return h('div', { class: 'stack-sm' },
    h('div', { class: 'prefix-list' },
      list.map((p, i) => h('span', { key: p, class: 'prefix-chip' + (i === 0 ? ' primary' : '') },
        h('b', { class: 'mono' }, p),
        i === 0 ? h('span', { class: 'prefix-tag' }, '主前缀') : h('button', { type: 'button', class: 'prefix-act', onClick: () => makePrimary(p), title: '设为主前缀' }, '设为主'),
        h('button', { type: 'button', class: 'prefix-x', 'aria-label': '删除前缀 ' + p, onClick: () => remove(p) }, h(Icon, { name: 'close', cls: 'ico-sm' }))
      ))
    ),
    h('div', { class: 'cf-add-row' },
      h('input', { class: 'input', type: 'text', value: text, placeholder: '输入新前缀，如 ! 或 /', 'aria-label': '输入新指令前缀', maxlength: 8, onInput: (e) => { setText(e.target.value); setErr(''); }, onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); add(text); } } }),
      h(Btn, { variant: 'primary', icon: 'plus', onClick: () => add(text) }, '添加')
    ),
    quick.length ? h('div', { class: 'row wrap prefix-quick' }, h('span', { class: 'cf-hint' }, '顺手添加'), quick.map((q) => h('button', { key: q, type: 'button', class: 'chip-btn chip-btn-sm', onClick: () => add(q) }, '+ ' + q))) : null,
    err ? h('div', { class: 'cf-err', role: 'alert' }, err) : null,
    h('p', { class: 'cf-hint' }, '聊天里以这些符号开头触发机器人指令；第一个是主前缀，用于帮助和指令示例。点 × 删除，点「设为主」调整主前缀；最多 8 个，每个最多 8 个字符。')
  );
}

/* ---------- 日常 ---------- */
function SettingsFold({ icon, title, description, meta, status, children }) {
  return h('details', { class: 'card card-pad cfg-adv-details' },
    h('summary', { class: 'cfg-summary' },
      h('span', { class: 'cfg-summary-leading' },
        h('span', { class: 'cfg-summary-icon', 'aria-hidden': 'true' }, h(Icon, { name: icon })),
        h('span', { class: 'cfg-summary-copy' },
          h('span', { class: 'cfg-summary-title' }, title),
          h('span', { class: 'cfg-summary-desc' }, description)
        )
      ),
      h('span', { class: 'cfg-summary-trailing' },
        meta ? h('span', { class: 'cfg-summary-meta' }, meta) : null,
        status || null,
        h(Icon, { name: 'chevron-down', cls: 'cfg-summary-chevron' })
      )
    ),
    h('div', { class: 'cfg-settings-body stack-sm' }, children)
  );
}

function GeneralTab({ form }) {
  const storePrefs = useStore((s) => s.appearance.prefs);
  const summary = storePrefs ? appearance.summary() : '主题、强调色与阅读习惯';
  const update = form.update || {};
  const consoleConfig = form.console || {};
  const repoCount = (update.repositories || []).length;
  const updateStatus = update.auto
    ? h(Chip, { tone: 'ok', dot: true }, '自动更新')
    : h(Chip, { tone: 'warn', dot: true }, '手动更新');
  const consoleStatus = consoleConfig.enabled
    ? h(Chip, { tone: 'ok', dot: true }, '已启用')
    : h(Chip, { tone: 'warn', dot: true }, '已关闭');
  return h('div', { class: 'stack' },
    h('div', { class: 'card card-pad stack' },
      h('div', { class: 'card-title' }, '指令前缀'),
      h(PrefixEditor, { list: form.command_prefix })
    ),
    h('button', { type: 'button', class: 'card card-pad card-pressable ap-entry', onClick: () => go('appearance') },
      h('span', { class: 'tile tone-feed' }, h(Icon, { name: 'palette' })),
      h('span', { class: 'row-main' }, h('b', { class: 'row-title' }, '外观与主题'), h('span', { class: 'row-sub' }, summary)),
      h('span', { class: 'sec-link' }, '自定义', h(Icon, { name: 'chevron-right' }))
    ),
    h('div', { class: 'card card-pad stack-sm cfg-auto-card' },
      h('div', { class: 'field-row cfg-auto-row' },
        h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, '自动更新'), h('span', { class: 'cf-desc' }, '在维护时段更新知微和插件。核心更新会重启，锁定版本的插件将跳过。')),
        h('span', { class: 'cfg-auto-actions' }, h(Chip, { tone: update.auto ? 'ok' : '', dot: true }, update.auto ? '已开启' : '已关闭'), h(Switch, { checked: update.auto, label: '自动更新', onChange: (v) => patchForm((f) => { f.update.auto = v; }) }))
      ),
      h('div', { class: 'cfg-auto-foot' }, h('button', { type: 'button', class: 'sec-link', onClick: () => go('updates') }, '查看更新与版本', h(Icon, { name: 'chevron-right' })))
    ),
    h(SettingsFold, {
      icon: 'update',
      title: '更新源与维护时段',
      description: '仓库、版本通道和自动检查时间统一在这里配置',
      meta: repoCount + ' 个源 · ' + (update.window_start || '03:00') + '–' + (update.window_end || '05:00'),
      status: updateStatus,
      children: [
        h(Field, { label: 'TUF 更新源', desc: '每行一个仓库地址；留空时「可获取」与自动更新没有来源', hint: '修改后点击下方「保存设置」生效', htmlFor: 'settings-update-repositories' },
          h('textarea', { id: 'settings-update-repositories', class: 'textarea mono', rows: 3, value: (update.repositories || []).join('\n'), placeholder: 'https://example.com/bot-updates/acumen-v3', 'aria-label': 'TUF 更新源', onInput: (e) => patchForm((f) => { f.update.repositories = e.target.value.split('\n').map((x) => x.trim()).filter(Boolean); }) })),
        h('div', { class: 'cfg-subsection' },
          h('div', { class: 'cfg-subsection-head' }, h('span', { class: 'cfg-subsection-title' }, '维护时段'), h('span', { class: 'cfg-subsection-desc' }, '仅在这段时间执行自动更新')),
          h('div', { class: 'form-grid' },
            h(Field, { label: '开始时间', htmlFor: 'settings-update-start' }, h('input', { id: 'settings-update-start', class: 'input', type: 'time', value: update.window_start, onInput: (e) => patchForm((f) => { f.update.window_start = e.target.value; }) })),
            h(Field, { label: '结束时间', htmlFor: 'settings-update-end' }, h('input', { id: 'settings-update-end', class: 'input', type: 'time', value: update.window_end, onInput: (e) => patchForm((f) => { f.update.window_end = e.target.value; }) }))
          )
        ),
        h('div', { class: 'form-grid cfg-options-grid' },
          h(Field, { label: '更新通道', htmlFor: 'settings-update-channel' }, h('select', { id: 'settings-update-channel', class: 'select', value: update.channel, onChange: (e) => patchForm((f) => { f.update.channel = e.target.value; }) }, SORT_CHANNELS.map((c) => h('option', { key: c, value: c }, c === 'stable' ? 'stable · 稳定版' : 'beta · 测试版')))),
          h(Field, { label: '检查间隔（分钟）', htmlFor: 'settings-update-interval' }, h('input', { id: 'settings-update-interval', class: 'input', type: 'number', min: 5, step: 1, value: String(update.check_interval_minutes), onInput: (e) => patchForm((f) => { f.update.check_interval_minutes = Number(e.target.value || 0); }) })),
          h(Field, { label: '随机抖动（秒）', desc: '避免多个实例同时请求更新源', htmlFor: 'settings-update-jitter' }, h('input', { id: 'settings-update-jitter', class: 'input', type: 'number', min: 0, step: 1, value: String(update.jitter_seconds), onInput: (e) => patchForm((f) => { f.update.jitter_seconds = Number(e.target.value || 0); }) }))
        )
      ]
    }),
    h(SettingsFold, {
      icon: 'terminal',
      title: '控制台监听',
      description: '控制台只接受本机回环连接，关闭后将无法通过浏览器管理知微',
      meta: (consoleConfig.bind || '127.0.0.1') + ':' + (consoleConfig.port || 7802),
      status: consoleStatus,
      children: [
        h('div', { class: 'field-row cfg-console-toggle' }, h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, '启用本机控制台'), h('span', { class: 'cf-desc' }, '只允许 127.x、localhost 或 ::1 访问，修改监听配置后需要重启宿主。')), h(Switch, { checked: consoleConfig.enabled, label: '启用本机控制台', onChange: (v) => patchForm((f) => { f.console.enabled = v; }) })),
        h('div', { class: 'form-grid' },
          h(Field, { label: '监听地址', desc: '仅允许 127.x / localhost / ::1', htmlFor: 'settings-console-bind' }, h('input', { id: 'settings-console-bind', class: 'input mono', type: 'text', value: consoleConfig.bind, onInput: (e) => patchForm((f) => { f.console.bind = e.target.value.trim(); }) })),
          h(Field, { label: '端口', desc: '1024–65535，修改后需重启宿主', htmlFor: 'settings-console-port' }, h('input', { id: 'settings-console-port', class: 'input mono', type: 'number', min: 1024, max: 65535, value: String(consoleConfig.port), onInput: (e) => patchForm((f) => { f.console.port = Number(e.target.value || 0); }) }))
        )
      ]
    })
  );
}

/* ---------- 账号 ---------- */
function ModuleHint({ bot }) {
  const ms = bot.module_status;
  if (!bot.module) return null;
  if (!ms) return h('div', { class: 'cf-hint' }, '未检测到对应的平台模块进程；填写地址和令牌也能手动连接。');
  const bits = [];
  if (ms.installed === false) bits.push('模块尚未安装');
  if (ms.disabled) bits.push('模块已停用');
  if (ms.readable === false) bits.push('无法读取模块状态');
  if (ms.port) bits.push('端口 ' + ms.port);
  if (ms.token_set === false) bits.push('模块未提供令牌');
  if (ms.detail) bits.push(String(ms.detail));
  const ok = bot.follows_module && ms.installed !== false && !ms.disabled;
  return h('div', { class: 'cf-hint module-hint' }, h('i', { class: 'dot' + (ok ? ' ok' : ' warn') }),
    ok ? ('正在自动跟随「' + (ms.label || MODULE_LABELS[bot.module] || bot.module) + '」' + (bits.length ? ' · ' + bits.join(' · ') : '')) : (bits.join(' · ') || (ms.label || MODULE_LABELS[bot.module] || bot.module)));
}

function ConnectionsTab({ form, modules }) {
  const data = useStore((s) => s.data);
  const conns = connections(data);
  const [reconnecting, setReconnecting] = useState(false);
  const reconnectAll = async () => {
    if (reconnecting) return;
    setReconnecting(true);
    try { await api('/api/settings', { method: 'POST', body: { reconnect: true } }); toast('已请求重连全部账号', 'ok'); await refreshState(true); }
    catch (e) { toast('重连失败：' + (e.message || e), 'err'); }
    finally { setReconnecting(false); }
  };
  const patchBot = (idx, fn) => patchForm((f) => { fn(f.bots[idx]); });
  const addBot = () => {
    let n = form.bots.length + 1;
    while (form.bots.some((b) => b.id === 'bot-' + n)) n++;
    patchForm((f) => { f.bots.push({ id: 'bot-' + n, enabled: true, protocol: 'satori', url: '', module: '', token: '', token_clear: false, token_set: false, follows_module: false, module_status: null }); });
  };
  const removeBot = async (idx) => {
    const b = form.bots[idx];
    const ok = await confirmDialog({ title: '移除账号「' + b.id + '」？', body: '点击下方「保存设置」后生效；已保存的配置会先自动备份。', confirmLabel: '移除账号', danger: true });
    if (ok) patchForm((f) => { f.bots.splice(idx, 1); });
  };
  return h('div', { class: 'stack' },
    h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '8px' } }, '当前连接', h('span', { class: 'sec-count' }, ' ' + conns.filter(connLive).length + ' / ' + conns.length + ' 在线')),
      conns.length ? h('div', { class: 'conn-list' }, conns.map((c) => {
        const live = connLive(c);
        const plat = (c.platform === 'wechat' || /wx/.test(c.adapter || '')) ? 'wx' : 'qq';
        const name = c.name || c.nick || c.login_id || c.self_id || '账号';
        return h('div', { key: c.connection_id || c.login_id, class: 'conn-row' },
          h(Avatar, { src: avatarSrc(c), name, tone: plat }),
          h('span', { class: 'row-main' }, h('span', { class: 'row-title' }, h('span', null, name), h(Chip, { cls: 'chip-xs' }, plat === 'wx' ? '微信' : 'QQ')), h('span', { class: 'row-sub mono' }, (c.self_id || c.login_id || '') + (c.endpoint ? ' · ' + String(c.endpoint).replace(/^https?:\/\//, '') : ''))),
          h(Chip, { tone: live ? 'ok' : 'warn', dot: true }, live ? '在线' : (c.connected ? '连接中' : '离线'))
        );
      })) : h('div', { class: 'cf-hint' }, '还没有连接中的账号。在下面添加账号，或确认知弦 / 知言模块已启动。'),
      h('div', { class: 'row wrap', style: { marginTop: '10px' } }, h(Btn, { variant: 'tonal', size: 'sm', icon: 'refresh', busy: reconnecting, disabled: !conns.length, onClick: reconnectAll }, '重连全部账号'))
    ),
    h(SectionHead, { title: '账号连接', count: form.bots.length + ' 个', action: h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', onClick: addBot }, '添加账号') }),
    form.bots.map((b, idx) => h('div', { key: b.id + ':' + idx, class: 'card card-pad stack' },
      h('div', { class: 'row' },
        h('span', { class: 'tile tile-sm tone-' + (b.module === 'satori_wx' ? 'ai' : b.module === 'satori_qq' ? 'group' : 'system') }, h(Icon, { name: 'plug' })),
        h('div', { class: 'row-main' }, h('div', { class: 'row-title' }, h('span', { class: 'mono' }, b.id), b.follows_module ? h(Chip, { tone: 'accent', cls: 'chip-xs' }, '自动跟随模块') : null, b.token_set && !b.token_clear ? h(Chip, { tone: 'ok', cls: 'chip-xs' }, '令牌已设置') : null), h(ModuleHint, { bot: b })),
        h('span', { class: 'row-trail' }, h(Switch, { checked: b.enabled, label: '启用账号 ' + b.id, onChange: (v) => patchBot(idx, (x) => { x.enabled = v; }) }), h('button', { type: 'button', class: 'icon-btn danger', 'aria-label': '移除账号 ' + b.id, title: '移除账号', onClick: () => removeBot(idx) }, h(Icon, { name: 'trash' })))
      ),
      h('div', { class: 'form-grid' },
        h(Field, { label: '接入方式' }, h('select', { class: 'select', value: b.protocol, onChange: (e) => patchBot(idx, (x) => { x.protocol = e.target.value; }) },
          h('option', { value: 'satori', selected: b.protocol === 'satori' }, 'satori · 知弦 / 知言模块'), h('option', { value: 'console', selected: b.protocol === 'console' }, 'console · 本机调试'))),
        h(Field, { label: '跟随模块', hint: b.follows_module ? '地址留空，自动读取模块端口与令牌' : '' }, h('select', { class: 'select', value: b.module || '', onChange: (e) => patchBot(idx, (x) => { x.module = e.target.value; x.follows_module = e.target.value === 'satori_qq' || e.target.value === 'satori_wx' ? !x.url.trim() : false; }) },
          h('option', { value: '', selected: !b.module }, '不跟随（手动填写地址）'), h('option', { value: 'satori_qq', selected: b.module === 'satori_qq' }, '知弦（QQ 模块）'), h('option', { value: 'satori_wx', selected: b.module === 'satori_wx' }, '知言（微信模块）')))
      ),
      h('div', { class: 'form-grid' },
        h(Field, { label: 'Satori 地址', hint: b.module ? '留空即可自动跟随模块当前端口' : '例如 http://127.0.0.1:5600' }, h('input', { class: 'input mono', type: 'url', value: b.url, placeholder: b.module ? '留空自动跟随模块' : 'http://127.0.0.1:5600', autocomplete: 'off', onInput: (e) => patchBot(idx, (x) => { x.url = e.target.value; x.follows_module = (x.module === 'satori_qq' || x.module === 'satori_wx') && !x.url.trim(); }) })),
        h(Field, { label: '访问令牌', hint: b.token_clear ? '保存后将清除已存令牌' : (b.token_set ? '留空保持不变，输入新值覆盖' : '模块自动跟随开启时可为空') }, h('div', { class: 'cf-secret-row' },
          h('input', { class: 'input mono', type: 'password', autocomplete: 'new-password', value: b.token === '********' ? '' : b.token, placeholder: b.token_set && !b.token_clear ? '已保存（••••••••），留空保持不变' : '输入访问令牌', onInput: (e) => patchBot(idx, (x) => { x.token = e.target.value; if (e.target.value) x.token_clear = false; }) }),
          b.token_set && !b.token_clear ? h(Btn, { variant: 'outline', size: 'sm', onClick: () => patchBot(idx, (x) => { x.token = ''; x.token_clear = true; x.token_set = false; }) }, '清除令牌') : null
        ))
      )
    )),
    h('p', { class: 'cf-hint' }, '保存账号连接后 Satori 连接会重新建立（QQ / 微信短暂重连）；其他设置的修改不会导致掉线。')
  );
}

/* ---------- 范围 ---------- */
const scopeKey = (raw) => { const t = parseTarget(raw, 'red'); return t ? t.norm : String(raw || ''); };
function scopeDisplay(raw, dir) {
  const s = String(raw || '').trim();
  const t = parseTarget(s, 'red');
  const plat = t ? platShort(t.platform) : 'QQ';
  const kind = t ? (t.kind === 'private' ? '私聊' : '群') : '目标';
  const id = t ? t.peer : s;
  let name = '';
  if (dir) name = dir[(t ? t.platform : 'red') + ':' + (t && t.kind === 'private' ? 'private' : 'group') + ':' + id] || dir[(t && t.kind === 'private' ? 'private' : 'group') + ':' + id] || dir[id] || '';
  return { plat, kind, id, name, label: name ? name + '（' + id + '）' : id };
}
function ScopeTag({ raw, dir, onRemove, disabled }) {
  const d = scopeDisplay(raw, dir);
  return h('span', { class: 'scope-tag' },
    h('span', { class: 'scope-plat scope-plat-' + (d.plat === '微信' ? 'wx' : 'qq') }, d.plat),
    h('span', { class: 'scope-kind' }, d.kind),
    h('span', { class: 'scope-name ellipsis', title: raw }, d.label),
    onRemove ? h('button', { type: 'button', class: 'scope-x', 'aria-label': '移除 ' + d.id, disabled, onClick: onRemove }, h(Icon, { name: 'close', cls: 'ico-sm' })) : null
  );
}
function ScopeListEditor({ list, onChange, dir, disabled, quickPick }) {
  const [text, setText] = useState('');
  const addRaw = (vals) => {
    const next = list.slice(); let added = 0;
    for (const raw of vals) {
      const v = String(raw || '').trim(); if (!v) continue;
      const k = scopeKey(v);
      if (!next.some((x) => scopeKey(x) === k)) { next.push(v); added++; }
    }
    if (added) { onChange(next); return added; }
    return 0;
  };
  const add = () => { const n = addRaw(String(text).split(/[\s,，;；\n]+/)); if (n) { setText(''); toast('已添加 ' + n + ' 项，保存设置后生效', 'default'); } else if (text.trim()) toast('已经在列表里了', 'default'); };
  return h('div', { class: 'stack-sm' },
    list.length ? h('div', { class: 'scope-tags' }, list.map((raw, i) => h(ScopeTag, { key: scopeKey(raw) + i, raw, dir, disabled, onRemove: disabled ? null : () => onChange(list.filter((_, j) => j !== i)) }))) : h('div', { class: 'cf-empty-inline' }, '还没有添加目标；留空表示全部生效。'),
    h('div', { class: 'cf-add-row' },
      h('input', { class: 'input input-sm', type: 'text', value: text, disabled, placeholder: '输入群号、QQ 号或 red:group:ID 后回车', 'aria-label': '手动添加范围目标', onInput: (e) => setText(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); add(); } } }),
      h(Btn, { variant: 'outline', size: 'sm', icon: 'plus', disabled, onClick: add }, '添加'),
      h(Btn, { variant: 'tonal', size: 'sm', icon: 'search', disabled, onClick: () => openPicker({ title: '挑选会话', sub: '可跨平台挑选群聊或联系人，添加后点击保存生效', mode: 'targets', selected: list.slice(), onCommit: (vals) => { const n = addRaw(vals); toast(n ? '已添加 ' + n + ' 个会话，保存设置后生效' : '所选会话已经在列表里了', n ? 'default' : 'default'); } }) }, '选择会话')
    )
  );
}

async function ensureDirIndex(force) {
  const st = getS().settings;
  if (!force && st.dirIndex && Date.now() - (st.dirAt || 0) < 120000) return st.dirIndex;
  try {
    const [g, f] = await Promise.all([api('/api/directory?action=groups&limit=2000').catch(() => ({ items: [] })), api('/api/directory?action=friends&limit=2000').catch(() => ({ items: [] }))]);
    const dir = {};
    for (const it of [...(g.items || []), ...(f.items || [])]) {
      if (!it || !it.id) continue;
      const plat = String(it.platform || '');
      const kind = it.kind === 'private' || it.kind === 'user' ? 'private' : 'group';
      const nm = it.name || it.nick || '';
      if (!nm) continue;
      dir[plat + ':' + kind + ':' + it.id] = nm;
      dir[kind + ':' + it.id] = nm;
      dir[it.id] = nm;
    }
    setS({ settings: { ...getS().settings, dirIndex: dir, dirAt: Date.now() } });
    return dir;
  } catch (e) { return getS().settings.dirIndex || {}; }
}

function ScopesTab({ form }) {
  const dir = useStore((s) => s.settings.dirIndex) || {};
  const [q, setQ] = useState('');
  const [quick, setQuick] = useState('all');
  const [open, setOpen] = useState({});
  const data = useStore((s) => s.data);
  useEffect(() => { ensureDirIndex(false); }, []);
  const plugins = (data && data.plugins) || [];
  const features = useMemo(() => {
    const out = [];
    for (const p of plugins) for (const f of p.features || []) out.push({ fid: f.id, name: (p.features || []).length > 1 ? (p.display_name || p.id) + ' · ' + f.id : (p.display_name || p.id), pkg: p });
    return out;
  }, [data]);
  const terms = queryTerms(q);
  const gf = form.global_filter;
  const limited = (fid) => { const c = form.channels[fid]; return !!(c && ((c.black || []).length || (c.white || []).length)); };
  const counts = { all: features.length, limited: features.filter((f) => limited(f.fid)).length };
  counts.free = counts.all - counts.limited;
  const shown = features.filter((f) => {
    if (quick === 'limited' && !limited(f.fid)) return false;
    if (quick === 'free' && limited(f.fid)) return false;
    if (terms.length) { const c = form.channels[f.fid]; return matchAll(norm([f.name, f.fid, f.pkg.display_name, f.pkg.tagline, ...((c && c.black) || []), ...((c && c.white) || [])].join(' ')), terms); }
    return true;
  });
  const setList = (fid, side, list) => patchForm((f) => { if (!f.channels[fid]) f.channels[fid] = { white: [], black: [] }; f.channels[fid][side] = list; });
  const clearChannel = (fid) => patchForm((f) => { delete f.channels[fid]; });
  return h('div', { class: 'stack' },
    h('div', { class: 'card card-pad stack' },
      h('div', { class: 'card-title' }, '全局名单', h('span', { class: 'sec-count' }, ' 作用于全部功能')),
      h('p', { class: 'cf-desc' }, '黑名单与白名单互斥：开启其中一个会关闭另一个。目标格式支持群号、QQ 号、wxid_，或 red:group:ID / wechat:private:ID。'),
      h('div', { class: 'field-row' },
        h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, '启用黑名单'), h('span', { class: 'cf-desc' }, '名单里的会话与成员不会触发任何功能')),
        h(Switch, { checked: !!gf.enable_blacklist, label: '启用黑名单', onChange: (v) => patchForm((f) => { f.global_filter.enable_blacklist = v; if (v) f.global_filter.enable_whitelist = false; }) })
      ),
      gf.enable_blacklist ? h(ScopeListEditor, { list: gf.blacklist, onChange: (list) => patchForm((f) => { f.global_filter.blacklist = list; }), dir }) : null,
      h('div', { class: 'field-row' },
        h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, '启用白名单'), h('span', { class: 'cf-desc' }, '只有名单里的会话与成员可以使用功能')),
        h(Switch, { checked: !!gf.enable_whitelist, label: '启用白名单', onChange: (v) => patchForm((f) => { f.global_filter.enable_whitelist = v; if (v) f.global_filter.enable_blacklist = false; }) })
      ),
      gf.enable_whitelist ? h(ScopeListEditor, { list: gf.whitelist, onChange: (list) => patchForm((f) => { f.global_filter.whitelist = list; }), dir }) : null
    ),
    h(SectionHead, { title: '按功能范围', count: counts.limited + ' 个已限制 / 共 ' + counts.all + ' 个' }),
    h(SearchBox, { value: q, onChange: setQ, placeholder: '搜索功能名称或已限制的目标', ariaLabel: '搜索功能范围' }),
    h('div', { class: 'scope-quick', role: 'tablist', 'aria-label': '按范围筛选' }, [['all', '全部', counts.all], ['limited', '已限制', counts.limited], ['free', '不限', counts.free]].map(([k, label, n]) => h('button', { key: k, type: 'button', class: 'chip-btn chip-btn-sm' + (quick === k ? ' on' : ''), onClick: () => setQuick(k) }, label, h('span', { class: 'n' }, String(n))))),
    !shown.length ? h('div', { class: 'card' }, h(Empty, { icon: 'filter', title: '没有匹配的功能', desc: '换个关键词或切换筛选条件。' })) : null,
    h('div', { class: 'card scope-list' },
      shown.map((f) => {
        const c = form.channels[f.fid] || { white: [], black: [] };
        const isOpen = !!open[f.fid];
        const sec = sectionOf(f.pkg);
        return h('div', { key: f.fid, class: 'scope-row' + (isOpen ? ' open' : '') },
          h('button', { type: 'button', class: 'scope-head', 'aria-expanded': isOpen ? 'true' : 'false', onClick: () => setOpen((m) => ({ ...m, [f.fid]: !isOpen })) },
            h('span', { class: 'tile tile-sm tone-' + sec }, h(Icon, { name: sectionIcon(sec) })),
            h('span', { class: 'row-main' }, h('span', { class: 'row-title' }, h('span', null, f.name), (c.black || []).length ? h(Chip, { tone: 'err', cls: 'chip-xs' }, '黑名单 ' + c.black.length) : null, (c.white || []).length ? h(Chip, { tone: 'ok', cls: 'chip-xs' }, '白名单 ' + c.white.length) : null, !limited(f.fid) ? h(Chip, { cls: 'chip-xs' }, '未限制') : null),
              h('span', { class: 'row-sub' }, f.pkg.tagline || f.pkg.summary || '')),
            h(Icon, { name: isOpen ? 'chevron-down' : 'chevron-right', cls: 'row-chev' })
          ),
          isOpen ? h('div', { class: 'scope-body stack' },
            h('div', { class: 'scope-col' }, h('div', { class: 'field-label' }, h('span', { class: 'dot err' }), '黑名单 · 这些会话里不触发'), h(ScopeListEditor, { list: c.black || [], onChange: (list) => setList(f.fid, 'black', list), dir })),
            h('div', { class: 'scope-col' }, h('div', { class: 'field-label' }, h('span', { class: 'dot ok' }), '白名单 · 只在这些会话里触发'), h(ScopeListEditor, { list: c.white || [], onChange: (list) => setList(f.fid, 'white', list), dir })),
            limited(f.fid) ? h('div', { class: 'row' }, h(Btn, { variant: 'ghost', size: 'sm', icon: 'trash', onClick: () => clearChannel(f.fid) }, '清空这个功能的范围（保存后生效）')) : null
          ) : null
        );
      })
    )
  );
}

/* ---------- 维护 ---------- */
function SystemTab({ form }) {
  const data = useStore((s) => s.data);
  const st = useStore((s) => s.settings);
  const [busy, setBusy] = useState('');
  const [powerAsk, setPowerAsk] = useState('');
  const [powerText, setPowerText] = useState('');
  const doc = st.doctorLive || (data && data.doctor) || {};
  const paths = (st.data && st.data.settings && st.data.settings.paths) || {};
  const power = (data && data.power) || {};
  const tools = [
    ['updates', '更新与版本', '检查并升级宿主、控制台与插件', 'update', 'acumen'],
    ['recovery', '运行状态', '回执核对、定时任务与诊断', 'pulse', 'pulse'],
    ['logs', '实时日志', '系统日志与消息事件', 'terminal', 'system'],
    ['config', '全部插件配置', '按插件打开配置工作台', 'sliders', 'group'],
    ['audit', '审计记录', '每一次操作留痕', 'archive', 'feed'],
    ['backups', '配置备份', '查看差异并一键恢复', 'save', 'system'],
  ];
  const refreshDoctor = async () => {
    setBusy('doctor');
    try { const d = await api('/api/doctor'); setS({ settings: { ...getS().settings, doctorLive: d } }); await refreshState(true); toast(d.report && d.report.ok ? '诊断完成：一切正常' : '诊断完成：有需要关注的项目', d.report && d.report.ok ? 'ok' : 'default'); }
    catch (e) { toast('诊断失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  const clearCache = async () => {
    setBusy('cache');
    try { await api('/api/cache/clear', { method: 'POST' }); toast('已清理诊断缓存', 'ok'); await refreshState(true); }
    catch (e) { toast('清理失败：' + (e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  const askPower = (action) => { setPowerAsk(action); setPowerText(''); };
  const confirmPower = async () => {
    const action = powerAsk; const need = action === 'restart' ? '重启知微' : '停止知微';
    if (powerText.trim() !== need) { toast('确认文字不匹配，请输入「' + need + '」', 'err'); return; }
    setBusy('power');
    try { await api('/api/power', { method: 'POST', body: { action, confirm: need } }); toast(action === 'restart' ? '知微即将重启，稍后刷新页面' : '知微即将停止', 'ok'); setPowerAsk(''); }
    catch (e) { toast((e.message || e), 'err'); }
    finally { setBusy(''); }
  };
  return h('div', { class: 'stack' },
    h('div', { class: 'tool-grid' },
      tools.map(([tab, title, sub, icon, tone]) => h('button', { key: tab, type: 'button', class: 'tool-card card card-pressable', onClick: () => go(tab) },
        h('span', { class: 'tile tile-sm tone-' + tone }, h(Icon, { name: icon })),
        h('span', { class: 'row-main' }, h('b', { class: 'row-title' }, title), h('span', { class: 'row-sub' }, sub)),
        h(Icon, { name: 'chevron-right', cls: 'row-chev' })
      )),
      h('button', { type: 'button', class: 'tool-card card card-pressable', onClick: () => { ensureHelp(false); openSheet({ type: 'help' }); } },
        h('span', { class: 'tile tile-sm tone-ai' }, h(Icon, { name: 'book' })),
        h('span', { class: 'row-main' }, h('b', { class: 'row-title' }, '帮助与指令'), h('span', { class: 'row-sub' }, '全部命令速查与复制')),
        h(Icon, { name: 'chevron-right', cls: 'row-chev' })
      ),
      h('button', { type: 'button', class: 'tool-card card card-pressable', onClick: () => { const el = document.getElementById('file-install'); if (el) el.click(); } },
        h('span', { class: 'tile tile-sm tone-media' }, h(Icon, { name: 'upload' })),
        h('span', { class: 'row-main' }, h('b', { class: 'row-title' }, '安装本地插件包'), h('span', { class: 'row-sub' }, '选择 .apkg 文件安装或升级')),
        h(Icon, { name: 'chevron-right', cls: 'row-chev' })
      )
    ),
    h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '6px' } }, '数据路径'),
      h(KV, { k: '实例目录', mono: true }, paths.root || '—'),
      h(KV, { k: '配置文件', mono: true }, paths.config || '—'),
      h(KV, { k: '数据目录', mono: true }, paths.data || '—'),
      h(KV, { k: '日志目录', mono: true }, paths.logs || '—'),
      h(KV, { k: '备份目录', mono: true }, paths.backups || '—')
    ),
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'field-row' },
        h('div', { class: 'field-copy' }, h('span', { class: 'cf-label' }, '运行诊断'), h('span', { class: 'cf-desc' }, doc.ok ? '宿主、工具链与插件包检查通过' + ((doc.packages || []).length ? '（' + doc.packages.length + ' 个包）' : '') : '有需要检查的项目，重新诊断可刷新结果')),
        h('div', { class: 'row' }, h(Btn, { variant: 'tonal', size: 'sm', icon: 'pulse', busy: busy === 'doctor', onClick: refreshDoctor }, '重新诊断'), h(Btn, { variant: 'ghost', size: 'sm', icon: 'trash', busy: busy === 'cache', onClick: clearCache }, '清理诊断缓存'))
      ),
      doc.platform ? h('div', { class: 'meta-row' }, [['系统', doc.platform.os], ['架构', doc.platform.arch], ['页大小', doc.platform.page_size], ['Android API', doc.platform.android_api]].filter(([, v]) => v != null).map(([k, v]) => h(Chip, { key: k, cls: 'chip-outline' }, k + ' ' + v))) : null
    ),
    h('div', { class: 'card card-pad stack-sm' },
      h('div', { class: 'card-title' }, '服务启停'),
      h('p', { class: 'cf-desc' }, '重启或停止会影响所有机器人在线；在 Termux 里也可以用 acumen-启动 / acumen-停止 / acumen-状态 快捷方式。'),
      powerAsk ? h('div', { class: 'power-confirm' },
        h('div', { class: 'alert alert-warn' }, h(Icon, { name: 'warn' }), h('div', { class: 'grow' }, '确认' + (powerAsk === 'restart' ? '重启' : '停止') + '知微？请输入「' + (powerAsk === 'restart' ? '重启知微' : '停止知微') + '」以继续。')),
        h('div', { class: 'cf-add-row' },
          h('input', { class: 'input', type: 'text', value: powerText, placeholder: powerAsk === 'restart' ? '重启知微' : '停止知微', 'aria-label': '输入确认文字', onInput: (e) => setPowerText(e.target.value), onKeyDown: (e) => { if (e.key === 'Enter') { e.preventDefault(); confirmPower(); } } }),
          h(Btn, { variant: powerAsk === 'stop' ? 'danger' : 'primary', busy: busy === 'power', onClick: confirmPower }, '确认' + (powerAsk === 'restart' ? '重启' : '停止')),
          h(Btn, { variant: 'ghost', onClick: () => setPowerAsk('') }, '取消')
        )
      ) : h('div', { class: 'row wrap' },
        h(Btn, { variant: 'outline', size: 'sm', icon: 'refresh', disabled: !power.restart_configured, title: power.restart_configured ? '重启知微服务' : '当前环境未配置重启命令', onClick: () => askPower('restart') }, '重启知微'),
        h(Btn, { variant: 'danger-soft', size: 'sm', icon: 'power', disabled: !power.stop_configured, title: power.stop_configured ? '停止知微服务' : '当前环境未配置停止命令', onClick: () => askPower('stop') }, '停止知微')
      ),
      (!power.restart_configured || !power.stop_configured) ? h('div', { class: 'cf-hint' }, '本机未完整配置启停命令（ACUMEN_POWER_RESTART_CMD / ACUMEN_POWER_STOP_CMD）；可通过 scripts/deploy_local.sh 或 acumen-ctl 管理。') : null
    ),
    h('div', { class: 'card card-pad' },
      h('div', { class: 'card-title', style: { marginBottom: '6px' } }, '关于'),
      h(KV, { k: '控制台版本', mono: true }, data ? (data.console_version || '—') : '—'),
      h(KV, { k: '宿主版本', mono: true }, data && data.host ? data.host.version : '—'),
      h(KV, { k: '宿主进程', mono: true }, data && data.host ? ('PID ' + data.host.pid + ' · 已运行 ' + fmtUptime(data.host.uptime_seconds || (Math.floor(Date.now() / 1000) - (data.host.started_at || 0)))) : '—'),
      h(KV, { k: '平台连接', mono: false }, data && data.satori ? (data.satori.total_connects + ' 次连接 · ' + data.satori.total_events + ' 条事件') : '—')
    )
  );
}

export function SettingsPage() {
  const st = useStore((s) => s.settings);
  const tab = useStore((s) => s.settingsTab || 'general');
  const dirty = useStore((s) => formDirty(s.settings));
  useEffect(() => { if (!getS().settings.data && !getS().settings.loading) loadSettings(false); }, []);
  const tabs = [{ k: 'general', label: '日常', icon: 'gear' }, { k: 'connections', label: '账号', icon: 'plug' }, { k: 'scopes', label: '范围', icon: 'filter' }, { k: 'system', label: '维护', icon: 'shield' }];
  const form = st.form;
  const refreshSettings = async () => {
    if (dirty) { const ok = await confirmDialog({ title: '重新读取设置？', body: '当前有尚未保存的修改，重新读取会丢弃它们。', confirmLabel: '丢弃并读取', danger: true }); if (!ok) return; }
    await loadSettings(false); toast('已重新读取设置', 'ok');
  };
  return h('div', { class: 'settings stack' },
    h(PageHead, { title: '系统设置', sub: '统一编辑 config.toml；校验通过才落盘，每次保存自动生成备份', actions: h(Fragment, null,
      h(IconBtn, { icon: 'refresh', label: '重新读取设置', onClick: refreshSettings }),
      h(Btn, { variant: dirty ? 'primary' : 'tonal', size: 'sm', icon: 'save', disabled: !dirty || st.saving, busy: st.saving, onClick: saveSettingsNow }, '保存设置')
    ) }),
    h('div', { class: 'hscroll settings-tabs-wrap' }, h(Segmented, { inline: true, label: '设置分区', value: tab, onChange: (v) => setS({ settingsTab: v }), items: tabs })),
    st.error ? h(Alert, { tone: 'err', icon: 'warn' }, h('b', null, '读取设置失败'), h('div', null, st.error), h('div', { style: { marginTop: '8px' } }, h(Btn, { variant: 'primary', size: 'sm', onClick: () => loadSettings(false) }, '重试'))) : null,
    st.loading && !st.data ? h(Loading, { text: '正在读取设置…' }) : null,
    st.data && form ? (tab === 'general' ? h(GeneralTab, { form }) : tab === 'connections' ? h(ConnectionsTab, { form, modules: st.modules || [] }) : tab === 'scopes' ? h(ScopesTab, { form }) : h(SystemTab, { form })) : null,
    dirty ? h('div', { class: 'settings-savebar' },
      h('span', { class: 'cf-foot-dot' }), h('span', { class: 'grow' }, '有尚未保存的修改'),
      h(Btn, { variant: 'tonal', size: 'sm', onClick: () => patchForm(() => {}), cls: 'hidden' }, ''),
      h(Btn, { variant: 'tonal', size: 'sm', onClick: async () => { const ok = await confirmDialog({ title: '放弃修改？', body: '将恢复为上次读取到的已保存设置。', confirmLabel: '放弃修改', danger: true }); if (!ok) return; const s = getS().settings; setS({ settings: { ...s, form: JSON.parse(s.initial) } }); toast('已放弃修改', 'default'); } }, '放弃'),
      h(Btn, { variant: 'primary', size: 'sm', icon: 'save', busy: st.saving, onClick: saveSettingsNow }, '保存设置')
    ) : null
  );
}
