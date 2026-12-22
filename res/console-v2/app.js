(() => {
  const $ = (sel) => document.querySelector(sel);
  const params = new URLSearchParams(location.search);
  const urlToken = params.get('t');
  if (urlToken) localStorage.setItem('acumen_token', urlToken);
  const token = urlToken || localStorage.getItem('acumen_token') || '';
  const root = document.documentElement;
  const qTab = params.get('tab');
  const store = { tab: ['installed','available','updates','recovery'].includes(qTab) ? qTab : 'installed', query: '', data: null, drafts: {}, sheet: null, help: null, busy: 0, doctor: null, polls: null, deepOpened: false };
  const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const monogram = (name, id) => {
    const text = (name || id || '?').trim();
    const first = Array.from(text)[0] || '?';
    let h = 0; for (const ch of String(id)) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
    return '<div class="monogram c' + (h % 4) + '" aria-hidden="true">' + esc(first.toUpperCase()) + '</div>';
  };
  const verParts = (v) => String(v || '0').split('-')[0].split('.').map((x) => parseInt(x, 10) || 0);
  const newer = (a, b) => { const x = verParts(a), y = verParts(b); for (let i = 0; i < 3; i++) { if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0); } return false; };
  const fmtSize = (n) => { n = Number(n || 0); if (n > 1048576) return (n / 1048576).toFixed(1) + ' MB'; if (n > 1024) return (n / 1024).toFixed(0) + ' KB'; return n + ' B'; };
  const fmtUptime = (s) => { s = Number(s || 0); if (s < 60) return s + ' 秒'; if (s < 3600) return Math.floor(s / 60) + ' 分钟'; if (s < 86400) return Math.floor(s / 3600) + ' 小时 ' + Math.floor((s % 3600) / 60) + ' 分'; return Math.floor(s / 86400) + ' 天 ' + Math.floor((s % 86400) / 3600) + ' 小时'; };

  function applyTheme() {
    const qTheme = params.get('theme');
    if (qTheme === 'dark' || qTheme === 'light') localStorage.setItem('acumen_theme', qTheme);
    const saved = localStorage.getItem('acumen_theme');
    const dark = saved ? saved === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches;
    root.dataset.theme = dark ? 'dark' : 'light';
    $('#btn-theme').textContent = dark ? '☀' : '◐';
    $('#btn-theme').setAttribute('aria-label', dark ? '切换到浅色' : '切换到深色');
  }
  applyTheme();

  function toast(message, isError = false) {
    const el = $('#toast');
    el.textContent = message;
    el.className = 'toast show' + (isError ? ' err' : '');
    clearTimeout(el._timer);
    el._timer = setTimeout(() => { el.className = 'toast' + (isError ? ' err' : ''); }, isError ? 5200 : 2600);
  }
  function setBusy(delta) {
    store.busy = Math.max(0, store.busy + delta);
    $('#busy').hidden = store.busy === 0;
  }
  async function api(path, options = {}) {
    const sep = path.includes('?') ? '&' : '?';
    const url = path + sep + 't=' + encodeURIComponent(token);
    const init = { method: options.method || 'GET', headers: {} };
    if (options.body !== undefined) {
      if (typeof options.body === 'string' || options.raw) {
        init.body = options.body;
        init.headers['content-type'] = options.contentType || 'application/json';
      } else {
        init.body = JSON.stringify(options.body);
        init.headers['content-type'] = 'application/json';
      }
    }
    if (options.method && options.method !== 'GET') init.headers['x-acumen-token'] = token;
    const res = await fetch(url, init);
    const text = await res.text();
    if (!res.ok) throw new Error(text || ('HTTP ' + res.status));
    try { return JSON.parse(text); } catch { return { ok: true, raw: text }; }
  }
  function renderTopStatus() {
    const d = store.data;
    const el = $('#host-status');
    if (!d) { el.textContent = token ? '宿主未连接' : '缺少访问口令（用控制台 URL 打开）'; return; }
    const conns = (d.satori && d.satori.connections) || [];
    const online = conns.filter((c) => c.online && c.events_live).length;
    el.textContent = 'v' + d.host.version + ' · PID ' + d.host.pid + ' · ' + (online ? online + ' 个连接在线' : '等待连接');
  }
  function updateBadges() {
    const d = store.data; if (!d) return;
    const installed = d.plugins.length;
    const bi = $('#badge-installed'); bi.textContent = installed; bi.classList.toggle('show', installed > 0);
    const updates = updateEntries().length;
    const bu = $('#badge-updates'); bu.textContent = updates; bu.classList.toggle('show', updates > 0);
  }
  function updateEntries() {
    const d = store.data; if (!d) return [];
    const result = [];
    for (const entry of d.catalog || []) {
      const pkg = d.plugins.find((p) => p.id === entry.id || (p.features || []).some((f) => f.id === entry.id));
      if (pkg && newer(entry.version, pkg.version)) result.push({ entry, pkg });
    }
    return result;
  }
  function featureStatus(f) {
    const bits = [];
    bits.push('<span class="chip ' + (f.enabled ? 'on' : 'outline') + '">' + (f.enabled ? '已启用' : '已停用') + '</span>');
    bits.push('<span class="chip ' + (f.running ? 'ok' : 'outline') + '"><span class="dot"></span>' + (f.running ? '运行中 #' + (f.pid || '') : '按需待命') + '</span>');
    if ((f.config_errors || []).length) bits.push('<span class="chip err">配置有误</span>');
    return bits.join('');
  }
  function matchesText(hay, query) {
    if (!query) return true;
    const q = query.toLowerCase().trim();
    if (!q) return true;
    return String(hay || '').toLowerCase().includes(q);
  }
  function pluginSearchText(p) {
    return [p.id, p.display_name, p.summary, p.tagline, (p.keywords || []).join(' '), p.help_text, (p.commands || []).map((c) => c.name + ' ' + (c.aliases || []).join(' ')).join(' ')].join(' ');
  }
  function renderInstalled() {
    const d = store.data;
    const list = (d.plugins || []).filter((p) => matchesText(pluginSearchText(p), store.query))
      .sort((a, b) => (a.rank || 50) - (b.rank || 50) || a.display_name.localeCompare(b.display_name, 'zh'));
    if (!d.plugins.length) {
      return '<div class="page"><div class="empty"><strong>还没有安装功能</strong>去「可获取」安装第一个签名原生插件，或从本机导入 .apkg 离线包。</div></div>';
    }
    const cards = list.map((p) => {
      const feats = (p.features || []).map(featureStatus).join('');
      return '<article class="card tappable" data-action="open-plugin" data-id="' + esc(p.id) + '" role="button" tabindex="0">' +
        '<div class="card-row">' + monogram(p.display_name, p.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(p.display_name) + '<span class="chip outline">v' + esc(p.version) + '</span>' + (p.pinned ? '<span class="chip warn">已锁版</span>' : '') + '</h3>' +
        '<p class="card-sub">' + esc(p.tagline || p.summary) + '</p>' +
        '<div class="card-meta">' + feats + '<span class="chip">' + esc(p.permissions.length) + ' 项权限</span></div></div></div></article>';
    }).join('');
    return '<div class="page"><div class="section-head"><h2>已安装</h2><span>' + list.length + ' / ' + d.plugins.length + ' 项</span></div><div class="grid">' + (cards || '<div class="empty">没有匹配的功能</div>') + '</div></div>';
  }
  function installedForEntry(entry) {
    const d = store.data;
    return d.plugins.find((p) => p.id === entry.id || (p.features || []).some((f) => f.id === entry.id));
  }
  function renderAvailable() {
    const d = store.data;
    const catalog = (d.catalog || []).filter((e) => matchesText([e.id, e.display_name, e.summary, e.tagline, (e.features || []).join(' ')].join(' '), store.query));
    const rows = catalog.map((e) => {
      const pkg = installedForEntry(e);
      const installed = !!pkg;
      const canUpdate = installed && newer(e.version, pkg.version);
      const actionLabel = installed ? (canUpdate ? '可更新' : '已安装') : '查看并安装';
      const badge = installed
        ? '<span class="chip ' + (canUpdate ? 'warn' : 'ok') + '">' + (canUpdate ? '有新版本 v' + esc(e.version) : '已安装 v' + esc(pkg.version)) + '</span>'
        : '<span class="chip on">可获取 v' + esc(e.version) + '</span>';
      return '<article class="card"><div class="card-row">' + monogram(e.display_name, e.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(e.display_name || e.id) + badge + '</h3>' +
        '<p class="card-sub">' + esc(e.summary || e.tagline || '') + '</p>' +
        '<div class="card-meta"><span class="chip">' + fmtSize(e.size) + '</span><span class="chip">' + esc((e.permissions || []).length) + ' 项权限</span>' + ((e.features || []).length > 1 ? '<span class="chip">共包 ' + esc(e.features.length) + ' 项功能</span>' : '') + '</div>' +
        '<div class="card-actions"><button class="mini-btn ' + (installed && !canUpdate ? '' : 'primary') + '" data-action="install-from-repo" data-id="' + esc(e.id) + '" ' + (installed && !canUpdate ? 'disabled' : '') + '>' + actionLabel + '</button>' +
        '<button class="mini-btn" data-action="show-catalog-detail" data-id="' + esc(e.id) + '">详情</button></div>' +
        '</div></div></article>';
    }).join('');
    const note = (d.catalog || []).length ? '' : '<div class="empty"><strong>更新目录为空</strong>在「更新」页配置 TUF 仓库并点检查更新，随后可获取的功能会出现在这里。</div>';
    return '<div class="page"><div class="section-head"><h2>可获取</h2><span>' + catalog.length + ' 项</span></div>' + note + '<div class="grid">' + rows + '</div></div>';
  }
  function renderUpdates() {
    const d = store.data;
    const u = d.update || {};
    const entries = updateEntries().filter(({ entry, pkg }) => matchesText(pluginSearchText(pkg) + entry.summary, store.query));
    const repoText = (u.repositories && u.repositories.length) ? u.repositories.join(' · ') : '未配置（可在 CLI 用 update settings --repo 或 console 设置）';
    const list = entries.map(({ entry, pkg }) => {
      const major = verParts(entry.version)[0] !== verParts(pkg.version)[0];
      const oldPerms = pkg.permissions || [];
      const added = (entry.permissions || []).filter((p) => !oldPerms.includes(p));
      return '<article class="card"><div class="card-row">' + monogram(pkg.display_name, pkg.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(pkg.display_name) + '<span class="chip ok">v' + esc(pkg.version) + '</span><span class="chip warn">→ v' + esc(entry.version) + '</span>' + (pkg.pinned ? '<span class="chip warn">已锁版</span>' : '') + '</h3>' +
        '<p class="card-sub">' + esc(entry.summary || pkg.summary) + '</p>' +
        '<div class="card-meta">' + (major ? '<span class="chip err">跨主版本</span>' : '<span class="chip">兼容主版本</span>') +
        (added.length ? '<span class="chip warn">新增权限：' + esc(added.join('、')) + '</span>' : '<span class="chip">权限不变</span>') +
        '<span class="chip">' + fmtSize(entry.size) + '</span></div>' +
        '<div class="card-actions"><button class="mini-btn primary" data-action="update-one" data-id="' + esc(pkg.id) + '" ' + (pkg.pinned ? 'disabled' : '') + '>更新到此版本</button>' +
        '<button class="mini-btn" data-action="toggle-lock" data-id="' + esc(pkg.id) + '" data-pinned="' + (pkg.pinned ? '0' : '1') + '">' + (pkg.pinned ? '解除锁版' : '锁住当前版') + '</button></div>' +
        '</div></div></article>';
    }).join('');
    const autoToggle = '<label class="switch"><input type="checkbox" data-action="toggle-auto" ' + (u.auto ? 'checked' : '') + ' aria-label="自动更新"><span class="track"></span><span class="thumb"></span></label>';
    return '<div class="page"><div class="hero-card"><h2>更新与版本</h2><p class="card-sub" style="color:rgba(255,255,255,.78)">先发不可变包再切索引；离线与坏更新不影响已装版本</p>' +
      '<div class="meta"><div><span>通道</span><b>' + esc(u.channel || 'stable') + '</b></div><div><span>维护窗口</span><b>' + esc((u.window_start || '') + ' – ' + (u.window_end || '')) + '</b></div><div style="grid-column:1/-1"><span>更新源</span><b>' + esc(repoText) + '</b></div></div>' +
      '<div class="detail-actions" style="margin-bottom:0"><button class="tonal-btn" data-action="update-check">检查更新</button><button class="tonal-btn outline" style="color:#fff;border-color:rgba(255,255,255,.5)" data-action="update-all">应用兼容更新</button></div></div>' +
      '<div class="card"><div class="switch-row"><div><div class="label">自动更新</div><div class="hint">仅在维护窗口内更新兼容版本；增权与跨主版本会停在列表等你确认</div></div>' + autoToggle + '</div></div>' +
      '<div class="section-head"><h2>可用更新</h2><span>' + entries.length + ' 项</span></div>' +
      (list || '<div class="empty"><strong>暂无可用更新</strong>点击「检查更新」拉取最新签名元数据。</div>') + '</div>';
  }
  function renderRecovery() {
    const d = store.data; const doc = store.doctor || d.doctor || {};
    const conns = (d.satori && d.satori.connections) || [];
    const workers = d.workers || [];
    const errors = d.worker_errors || [];
    const connHtml = conns.length ? conns.map((c) => '<li><b>' + esc(c.login_id) + '</b> · ' + esc(c.platform) + '/' + esc(c.adapter) + ' · ' + (c.online && c.events_live ? '在线' : '离线') + ' · epoch ' + esc(c.epoch) + '</li>').join('') : '<li>暂无连接</li>';
    const workerHtml = workers.length ? workers.map((w) => '<li><b>' + esc(w.feature) + '</b> v' + esc(w.version) + ' · pid ' + esc(w.pid) + ' · ' + (w.alive ? '运行中' : '已退出') + ' · inflight ' + esc(w.inflight) + '</li>').join('') : '<li>当前没有常驻插件进程（按需启动）</li>';
    const errHtml = errors.length ? errors.map((e) => '<li><b>' + esc(e.feature) + '</b> 连续失败 ' + esc(e.failures) + ' 次：' + esc(e.last_error) + '</li>').join('') : '<li>无故障记录</li>';
    const logs = (d.logs || []).slice(-80).join('\n');
    return '<div class="page"><div class="card"><div class="switch-row"><div><div class="label">宿主 ' + esc(d.host.version) + '</div><div class="hint">PID ' + esc(d.host.pid) + ' · 已运行 ' + fmtUptime(d.host.uptime_seconds) + ' · ' + esc(d.host.dev ? '开发实例' : '生产实例') + '</div></div><button class="mini-btn" data-action="doctor-refresh">刷新诊断</button></div>' +
      '<div class="info-grid"><div class="info-tile"><b>实例根</b><span>' + esc(d.host.instance_root) + '</span></div><div class="info-tile"><b>宿主摘要</b><span>' + esc((d.host.host_sha256 || '').slice(0, 16)) + '…</span></div><div class="info-tile"><b>平台</b><span>' + esc((doc.platform && (doc.platform.os + ' ' + doc.platform.arch + ' · 页 ' + doc.platform.page_size)) || '未知') + '</span></div><div class="info-tile"><b>健康检查</b><span>' + (doc.ok ? '通过' : '有告警，见下方') + '</span></div></div></div>' +
      '<div class="section-head"><h2>外部连接</h2><span>' + conns.length + ' 条</span></div><ul class="list-plain">' + connHtml + '</ul>' +
      '<div class="section-head"><h2>插件进程</h2><span>' + workers.length + ' 个</span></div><ul class="list-plain">' + workerHtml + '</ul>' +
      '<div class="section-head"><h2>故障与退避</h2><span>' + errors.length + ' 项</span></div><ul class="list-plain">' + errHtml + '</ul>' +
      '<div class="section-head"><h2>最近日志（已脱敏）</h2><button class="mini-btn" data-action="logs-copy">复制</button></div><div class="log-panel" id="log-panel">' + esc(logs || '暂无日志') + '</div>' +
      '<div class="section-head"><h2>从 1.x 迁移</h2></div><div class="card"><p class="card-sub">先用预览确认包、权限与缺失依赖，再停写备份切换；卸载与停用默认保留数据。</p><div class="log-panel" style="max-height:none">acumen2 migrate --from ~/dev/acumen --plan\nacumen2 migrate --apply &lt;计划ID&gt;\nacumen2 migrate --verify\nacumen2 migrate --rollback</div></div></div>';
  }
  function render(quiet) {
    if (!store.data) { $('#content').innerHTML = '<div class="empty"><strong>无法读取宿主状态</strong>请用运行中的控制台 URL（带 ?t= 口令）打开，或检查宿主日志。</div>'; return; }
    const html = store.tab === 'installed' ? renderInstalled() : store.tab === 'available' ? renderAvailable() : store.tab === 'updates' ? renderUpdates() : renderRecovery();
    $('#content').classList.toggle('quiet', !!quiet);
    $('#content').innerHTML = html;
    document.querySelectorAll('.nav-item').forEach((b) => {
      const active = b.dataset.tab === store.tab;
      b.classList.toggle('active', active);
      if (active) b.setAttribute('aria-current', 'page'); else b.removeAttribute('aria-current');
    });
  }
  function fieldError(pkgId, feature, key) { return (store.fieldErrors && store.fieldErrors[pkgId + ':' + feature + ':' + key]) || ''; }
  function renderField(pkgId, feature, field, value) {
    const err = fieldError(pkgId, feature, field.key);
    const id = 'f-' + feature + '-' + field.key;
    let control = '';
    const v = value === undefined ? field.default : value;
    if (field.kind === 'bool') {
      control = '<label class="switch"><input type="checkbox" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="bool" ' + (v ? 'checked' : '') + ' aria-label="' + esc(field.label || field.key) + '"><span class="track"></span><span class="thumb"></span></label>';
    } else if (field.kind === 'int' || field.kind === 'float') {
      control = '<input class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" type="number" step="' + (field.kind === 'float' ? 'any' : '1') + '" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="' + esc(field.kind) + '" value="' + esc(v ?? '') + '">';
    } else if (field.kind === 'secret') {
      const isSet = v === '********' || !!v;
      control = '<input class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" type="password" autocomplete="new-password" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="secret" value="" placeholder="' + (isSet ? '••••••••（已设置，留空保持不变）' : '未设置') + '">';
    } else if (field.kind === 'enum') {
      const choices = field.choices || [];
      control = '<select class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="enum">' + choices.map((c) => '<option value="' + esc(c) + '" ' + (String(v) === String(c) ? 'selected' : '') + '>' + esc(c) + '</option>').join('') + '</select>';
    } else if (field.kind === 'list' || field.kind === 'table') {
      const text = typeof v === 'string' ? v : JSON.stringify(v ?? (field.kind === 'list' ? [] : {}), null, 2);
      control = '<textarea class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" rows="4" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="' + esc(field.kind) + '">' + esc(text) + '</textarea>';
    } else if (field.kind === 'text') {
      control = '<textarea class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" rows="3" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="text">' + esc(v ?? '') + '</textarea>';
    } else {
      control = '<input class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" type="text" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="string" value="' + esc(v ?? '') + '">';
    }
    const label = '<label for="' + esc(id) + '">' + esc(field.label || field.key) + (field.required ? ' *' : '') + '</label>';
    if (field.kind === 'bool') {
      return '<div class="switch-row"><div><div class="label">' + esc(field.label || field.key) + '</div>' + (field.description ? '<div class="hint">' + esc(field.description) + '</div>' : '') + (err ? '<div class="field-error">' + esc(err) + '</div>' : '') + '</div>' + control + '</div>';
    }
    return '<div class="field">' + label + control + (field.description ? '<div class="desc">' + esc(field.description) + '</div>' : '') + (err ? '<div class="field-error">' + esc(err) + '</div>' : '') + '</div>';
  }
  function renderPluginSheet(pkg) {
    const drafts = store.drafts[pkg.id] || {};
    const entries = (store.data.catalog || []).filter((e) => e.id === pkg.id);
    const update = entries.length && newer(entries[0].version, pkg.version) ? entries[0] : null;
    let html = '<div class="detail-actions">';
    for (const f of pkg.features || []) {
      html += '<label class="tonal-btn outline" style="gap:8px"><span>' + (f.enabled ? '已启用' : '已停用') + '</span><span class="switch"><input type="checkbox" data-action="toggle-feature" data-feature="' + esc(f.id) + '" ' + (f.enabled ? 'checked' : '') + ' aria-label="启用 ' + esc(f.id) + '"><span class="track"></span><span class="thumb"></span></span></label>';
    }
    html += '<button class="tonal-btn" data-action="lock-plugin" data-id="' + esc(pkg.id) + '" data-pinned="' + (pkg.pinned ? '0' : '1') + '">' + (pkg.pinned ? '解除锁版' : '锁定版本') + '</button>';
    if (update) html += '<button class="tonal-btn primary" data-action="update-one" data-id="' + esc(pkg.id) + '">更新到 v' + esc(update.version) + '</button>';
    if ((pkg.previous_versions || []).length) html += '<button class="tonal-btn" data-action="rollback-plugin" data-id="' + esc(pkg.id) + '">回退到 v' + esc(pkg.previous_versions[pkg.previous_versions.length - 1]) + '</button>';
    html += '</div>';
    const schema = pkg.config_schema || [];
    for (const f of pkg.features || []) {
      const draft = drafts[f.id] || {};
      html += '<div class="switch-row"><div><div class="label">' + esc(pkg.display_name) + (pkg.features.length > 1 ? ' · ' + esc(f.id) : '') + '</div><div class="hint">' + (f.running ? '运行中 pid ' + esc(f.pid) : '按需待命（收到工作后启动，空闲自动回收）') + (f.config_errors && f.config_errors.length ? ' · 配置错误：' + esc(f.config_errors.join('; ')) : '') + '</div></div></div>';
      if (schema.length) {
        html += '<div data-feature-form="' + esc(f.id) + '">' + schema.map((field) => renderField(pkg.id, f.id, field, draft[field.key])).join('') + '</div>';
      }
      if (schema.length) html += '<button class="tonal-btn primary" data-action="save-config" data-feature="' + esc(f.id) + '">保存 ' + esc(schema.length) + ' 项设置</button>';
      html += '<div class="divider"></div>';
    }
    html += '<div class="card-meta">' + (pkg.permissions || []).map((p) => '<span class="chip">' + esc(p) + '</span>').join('') + '<span class="chip outline">' + esc(pkg.source || '') + ' · ' + fmtSize(pkg.size) + '</span></div>';
    if ((pkg.requires || []).length) {
      html += '<div class="section-head"><h2>依赖</h2></div><ul class="list-plain">' + pkg.requires.map((r) => '<li><b>' + esc(r.id) + '</b> ' + esc(r.version || '*') + (r.optional ? ' · 可选，缺失时：' + esc(r.fallback || '降级') : ' · 必需') + '</li>').join('') + '</ul>';
    }
    if ((pkg.commands || []).length) {
      html += '<div class="section-head"><h2>指令</h2></div><ul class="list-plain">' + pkg.commands.map((c) => '<li class="cmd"><code>' + esc(((store.data.host.prefixes || ['/'])[0] || '') + c.name) + (c.args ? ' ' + esc(c.args) : '') + '</code><span>' + esc(c.note || '') + '</span></li>').join('') + '</ul>';
    }
    if (pkg.help_text) html += '<div class="section-head"><h2>说明</h2></div><p class="card-sub" style="white-space:pre-wrap">' + esc(pkg.help_text) + '</p>';
    if ((pkg.panels || []).length) {
      html += '<div class="section-head"><h2>业务专页</h2></div><ul class="list-plain">' + pkg.panels.map((p) => '<li><b>' + esc(p.title || p.id) + '</b>' + (p.description ? '<br><span>' + esc(p.description) + '</span>' : '') + '</li>').join('') + '</ul>';
    }
    html += '<div class="divider"></div><button class="tonal-btn danger" data-action="remove-plugin" data-id="' + esc(pkg.id) + '">卸载（保留数据与配置）</button>';
    return html;
  }
  function renderHelpBody() {
    const h = store.help;
    if (!h) return '<div class="empty">正在读取帮助…</div>';
    const q = store.helpQuery || '';
    const sections = (h.features || []).filter((s) => matchesText(s.display_name + ' ' + s.tagline + ' ' + s.help_text + ' ' + (s.commands || []).map((c) => c.name + ' ' + c.args + ' ' + c.note).join(' '), q));
    return '<div class="field"><input class="input" data-help-search placeholder="搜索指令或功能" value="' + esc(q) + '"></div>' +
      (sections.length ? sections.map((s) => '<div class="section-head"><h2>' + esc(s.display_name) + '</h2><span>' + esc(s.tagline || '') + '</span></div>' +
        ((s.commands || []).length ? '<ul class="list-plain">' + s.commands.map((c) => '<li class="cmd"><code>' + esc(((h.prefixes || ['/'])[0] || '') + c.name) + (c.args ? ' ' + esc(c.args) : '') + '</code><span>' + esc(c.note || '') + '</span></li>').join('') + '</ul>' : '') +
        (s.help_text ? '<p class="card-sub" style="margin:8px 4px 14px;white-space:pre-wrap">' + esc(s.help_text) + '</p>' : '')).join('') : '<div class="empty">没有匹配的指令</div>');
  }
  function renderSheet() {
    if (!store.sheet) return;
    const { type } = store.sheet;
    if (type === 'plugin') {
      const pkg = store.data.plugins.find((p) => p.id === store.sheet.id);
      if (!pkg) { hideSheet(); return; }
      $('#sheet-title').textContent = pkg.display_name;
      $('#sheet-sub').textContent = pkg.id + ' · v' + pkg.version + (pkg.pinned ? ' · 已锁版' : '');
      $('#sheet-body').innerHTML = renderPluginSheet(pkg);
    } else if (type === 'help') {
      $('#sheet-title').textContent = '帮助与指令';
      $('#sheet-sub').textContent = '前缀 ' + ((store.help && store.help.prefixes) || ['/']).join(' ');
      $('#sheet-body').innerHTML = renderHelpBody();
    } else if (type === 'catalog') {
      const entry = (store.data.catalog || []).find((e) => e.id === store.sheet.id);
      if (!entry) { hideSheet(); return; }
      $('#sheet-title').textContent = entry.display_name || entry.id;
      $('#sheet-sub').textContent = '仓库 v' + entry.version + ' · ' + fmtSize(entry.size);
      $('#sheet-body').innerHTML = '<p class="card-sub">' + esc(entry.summary || '') + '</p>' +
        '<div class="card-meta">' + (entry.permissions || []).map((p) => '<span class="chip">' + esc(p) + '</span>').join('') + '</div>' +
        ((entry.features || []).length > 1 ? '<p class="card-sub">包含功能：' + esc(entry.features.join('、')) + '（共享同一进程与故障域）</p>' : '') +
        ((entry.requires || []).length ? '<div class="section-head"><h2>依赖</h2></div><ul class="list-plain">' + entry.requires.map((r) => '<li><b>' + esc(r.id) + '</b> ' + esc(r.version || '*') + (r.optional ? ' · 可选：' + esc(r.fallback || '') : '') + '</li>').join('') + '</ul>' : '') +
        '<div class="detail-actions"><button class="tonal-btn primary" data-action="install-from-repo" data-id="' + esc(entry.id) + '">确认安装</button></div>';
    }
  }
  function showSheet() {
    const sheet = $('#sheet'), scrim = $('#scrim');
    sheet.hidden = false; scrim.hidden = false;
    sheet.style.transform = '';
    void sheet.offsetHeight;
    sheet.classList.add('open'); scrim.classList.add('show');
  }
  function hideSheet() {
    const sheet = $('#sheet'), scrim = $('#scrim');
    sheet.classList.remove('open'); scrim.classList.remove('show');
    store.sheet = null;
    setTimeout(() => { if (!sheet.classList.contains('open')) { sheet.hidden = true; scrim.hidden = true; } }, 320);
  }
  function openPlugin(id) {
    const pkg = store.data.plugins.find((p) => p.id === id);
    if (!pkg) return;
    const drafts = {};
    for (const f of pkg.features || []) drafts[f.id] = JSON.parse(JSON.stringify(f.config || {}));
    store.drafts[id] = drafts;
    store.fieldErrors = {};
    store.sheet = { type: 'plugin', id };
    renderSheet(); showSheet();
  }
  function openCatalogDetail(id) {
    store.sheet = { type: 'catalog', id };
    renderSheet(); showSheet();
  }
  async function openHelp() {
    try {
      setBusy(1);
      store.help = await api('/api/help');
      store.helpQuery = '';
      store.sheet = { type: 'help' };
      renderSheet(); showSheet();
    } catch (e) { toast('读取帮助失败：' + e.message, true); }
    finally { setBusy(-1); }
  }
  async function refresh(quiet = false) {
    try {
      const data = await api('/api/state');
      store.data = data;
      renderTopStatus(); updateBadges();
      if (!store.sheet) render(quiet);
      else if (store.sheet.type === 'catalog') renderSheet();
      const deepPlugin = params.get('plugin');
      if (!store.deepOpened && deepPlugin && data.plugins.some((p) => p.id === deepPlugin)) {
        store.deepOpened = true;
        openPlugin(deepPlugin);
      }
      return data;
    } catch (e) {
      if (!quiet) { const reason = String(e.message || '').includes('Failed to fetch') ? '无法访问宿主（离线时保留上次内容）' : String(e.message).slice(0, 90); $('#host-status').textContent = '连接失败：' + reason; toast('连接宿主失败：' + reason, true); }
      if (!quiet) throw e;
    }
  }
  async function applyFromRepo(id, acceptMajor, label) {
    setBusy(1);
    try {
      const res = await api('/api/update/apply', { method: 'POST', body: { id, accept_major: acceptMajor } });
      const ok = (res.report && res.report.applied || []).length;
      const skipped = res.report && res.report.skipped || [];
      if (ok) toast(label + '完成');
      else if (skipped.length) toast('未执行：' + (skipped[0].reason || '') + (skipped[0].detail ? ' · ' + skipped[0].detail : ''), true);
      await refresh(true);
      if (store.sheet) renderSheet();
    } catch (e) { toast(label + '失败：' + e.message, true); }
    finally { setBusy(-1); }
  }
  function pluginForFeature(feature) { return store.data.plugins.find((p) => p.id === feature || (p.features || []).some((f) => f.id === feature)); }
  document.addEventListener('click', async (e) => {
    const el = e.target.closest('[data-action]');
    if (!el) return;
    const action = el.dataset.action;
    if (action === 'toggle-auto' || action === 'toggle-feature') return;
    try {
      if (action === 'open-plugin') openPlugin(el.dataset.id);
      else if (action === 'show-catalog-detail') openCatalogDetail(el.dataset.id);
      else if (action === 'install-from-repo' || action === 'update-one') {
        const entry = (store.data.catalog || []).find((x) => x.id === el.dataset.id);
        const pkg = installedForEntry({ id: el.dataset.id });
        const label = action === 'install-from-repo' && !pkg ? '安装' : '更新';
        const perms = (entry && entry.permissions || []).join('、') || '无';
        const majorNote = pkg && entry && verParts(entry.version)[0] !== verParts(pkg.version)[0] ? '\n注意：跨主版本，数据迁移可能不可逆。' : '';
        const extra = entry && entry.features && entry.features.length > 1 ? '\n联动功能：' + entry.features.join('、') + '（共包同进程）' : '';
        const msg = (pkg ? '把 ' + (pkg.display_name || el.dataset.id) + ' 从 v' + pkg.version + ' 更新到 v' + entry.version : '安装 ' + ((entry && entry.display_name) || el.dataset.id) + ' v' + ((entry && entry.version) || '')) + '？\n权限：' + perms + '\n大小：' + fmtSize(entry && entry.size) + extra + majorNote;
        if (!confirm(msg)) return;
        await applyFromRepo(el.dataset.id, true, label);
      } else if (action === 'update-check') {
        setBusy(1);
        const res = await api('/api/update/check', { method: 'POST', body: {} });
        toast('目录已更新：' + ((res.report && res.report.packages) || []).length + ' 个包');
        await refresh(true);
        setBusy(-1);
      } else if (action === 'update-all') {
        setBusy(1);
        const res = await api('/api/update/apply', { method: 'POST', body: { accept_major: false } });
        const applied = (res.report && res.report.applied || []).length;
        const skipped = (res.report && res.report.skipped || []).length;
        toast('已更新 ' + applied + ' 项' + (skipped ? '，跳过 ' + skipped + ' 项（需确认或已是最新）' : ''));
        await refresh(true);
        setBusy(-1);
      } else if (action === 'toggle-lock' || action === 'lock-plugin') {
        const pinned = el.dataset.pinned === '1';
        await api('/api/plugins/' + encodeURIComponent(el.dataset.id) + '/lock', { method: 'POST', body: { pinned } });
        toast(pinned ? '已锁版，自动更新会跳过此包' : '已解除锁版');
        await refresh(true);
        if (store.sheet) renderSheet();
      } else if (action === 'rollback-plugin') {
        if (!confirm('回退到上一个版本？仅在数据模式兼容时允许。')) return;
        setBusy(1);
        const res = await api('/api/plugins/' + encodeURIComponent(el.dataset.id) + '/rollback', { method: 'POST', body: {} });
        toast('已回退到 v' + res.outcome.version);
        await refresh(true);
        if (store.sheet) renderSheet();
        setBusy(-1);
      } else if (action === 'remove-plugin') {
        if (!confirm('卸载这个包？代码会移除，配置与数据默认保留。')) return;
        setBusy(1);
        await api('/api/plugins/' + encodeURIComponent(el.dataset.id) + '/remove', { method: 'POST', body: {} });
        hideSheet();
        toast('已卸载，数据与配置已保留');
        await refresh(true);
        setBusy(-1);
      } else if (action === 'save-config') {
        const pkgId = store.sheet && store.sheet.id;
        const feature = el.dataset.feature;
        const pkg = store.data.plugins.find((p) => p.id === pkgId);
        const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
        if (!pkg || !draft) return;
        let bad = false;
        for (const field of pkg.config_schema || []) {
          if (field.kind === 'list' || field.kind === 'table') {
            if (typeof draft[field.key] === 'string') {
              try { draft[field.key] = JSON.parse(draft[field.key]); }
              catch { store.fieldErrors[pkgId + ':' + feature + ':' + field.key] = '不是合法 JSON'; bad = true; }
            }
          }
        }
        if (bad) { renderSheet(); return; }
        setBusy(1);
        const res = await api('/api/plugins/' + encodeURIComponent(feature) + '/config', { method: 'POST', body: { config: draft } });
        if (!res.ok) {
          for (const err of (res.report && res.report.errors) || []) store.fieldErrors[pkgId + ':' + feature + ':' + err.key] = err.message;
          renderSheet(); toast('配置校验失败，未保存', true);
        } else {
          toast('配置已保存');
          const data = await refresh(true);
          const fresh = data && data.plugins.find((p) => p.id === pkgId);
          if (fresh) {
            for (const f of fresh.features || []) store.drafts[pkgId][f.id] = JSON.parse(JSON.stringify(f.config || {}));
          }
          if (store.sheet) renderSheet();
        }
        setBusy(-1);
      } else if (action === 'doctor-refresh') {
        setBusy(1);
        store.doctor = await api('/api/doctor');
        render(true); toast('诊断已刷新');
        setBusy(-1);
      } else if (action === 'logs-copy') {
        const text = $('#log-panel') ? $('#log-panel').textContent : '';
        if (navigator.clipboard) { await navigator.clipboard.writeText(text); toast('日志已复制'); } else toast('当前环境不支持剪贴板', true);
      }
    } catch (err) { toast(err.message || String(err), true); }
  });
  document.addEventListener('change', async (e) => {
    const actionEl = e.target.closest('[data-action]');
    if (actionEl) {
      const action = actionEl.dataset.action;
      if (action === 'toggle-auto') {
        try {
          await api('/api/update/settings', { method: 'POST', body: { auto: actionEl.checked } });
          toast(actionEl.checked ? '自动更新已开启（维护窗口内兼容更新）' : '自动更新已关闭');
          await refresh(true);
        } catch (err) { toast(err.message, true); }
      } else if (action === 'toggle-feature') {
        const feature = actionEl.dataset.feature;
        try {
          await api('/api/plugins/' + encodeURIComponent(feature) + '/enable', { method: 'POST', body: { enabled: actionEl.checked } });
          toast(feature + (actionEl.checked ? ' 已启用' : ' 已停用'));
          await refresh(true);
          if (store.sheet) renderSheet();
        } catch (err) { toast(err.message, true); actionEl.checked = !actionEl.checked; }
      }
      return;
    }
    const cfg = e.target.closest('[data-config]');
    if (cfg) updateDraft(cfg);
  });
  document.addEventListener('input', (e) => {
    const cfg = e.target.closest('[data-config]');
    if (cfg) { updateDraft(cfg); return; }
    const helpSearch = e.target.closest('[data-help-search]');
    if (helpSearch) {
      store.helpQuery = helpSearch.value;
      const pos = helpSearch.selectionStart || helpSearch.value.length;
      renderSheet();
      const again = $('#sheet-body [data-help-search]');
      if (again) { again.focus(); try { again.setSelectionRange(pos, pos); } catch {} }
    }
  });
  function updateDraft(el) {
    if (!store.sheet || store.sheet.type !== 'plugin') return;
    const pkgId = store.sheet.id;
    const feature = el.dataset.feature, key = el.dataset.key, kind = el.dataset.kind;
    const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
    if (!draft) return;
    let value;
    if (kind === 'bool') value = el.checked;
    else if (kind === 'int') value = parseInt(el.value, 10) || 0;
    else if (kind === 'float') value = parseFloat(el.value) || 0;
    else if (kind === 'list' || kind === 'table') {
      try { value = JSON.parse(el.value); el.classList.remove('error'); } catch { value = el.value; }
    } else if (kind === 'secret') {
      if (el.value === '') return;
      value = el.value;
    } else value = el.value;
    draft[key] = value;
    if (store.fieldErrors) delete store.fieldErrors[pkgId + ':' + feature + ':' + key];
  }
  // 导航
  document.querySelectorAll('.nav-item').forEach((btn) => {
    btn.addEventListener('click', () => {
      const tab = btn.dataset.tab;
      if (store.tab === tab) { window.scrollTo({ top: 0, behavior: 'smooth' }); return; }
      store.tab = tab;
      render();
    });
  });
  $('#search').addEventListener('input', (e) => { store.query = e.target.value; render(true); });
  $('#btn-theme').addEventListener('click', () => {
    const dark = root.dataset.theme !== 'dark';
    root.dataset.theme = dark ? 'dark' : 'light';
    localStorage.setItem('acumen_theme', dark ? 'dark' : 'light');
    $('#btn-theme').textContent = dark ? '☀' : '◐';
    $('#btn-theme').setAttribute('aria-label', dark ? '切换到浅色' : '切换到深色');
  });
  $('#btn-refresh').addEventListener('click', async () => { try { await refresh(false); toast('已刷新'); } catch {} });
  $('#btn-help').addEventListener('click', openHelp);
  $('#sheet-close').addEventListener('click', hideSheet);
  $('#scrim').addEventListener('click', hideSheet);
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && store.sheet) hideSheet();
    if ((e.key === 'Enter' || e.key === ' ') && e.target.matches('.card.tappable')) { e.preventDefault(); e.target.click(); }
  });
  $('#file-install').addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    if (!file) return;
    setBusy(1);
    try {
      const buf = await file.arrayBuffer();
      await api('/api/install', { method: 'POST', body: buf, raw: true, contentType: 'application/octet-stream' });
      toast('已安装 ' + file.name);
      await refresh(true);
    } catch (err) { toast('安装失败：' + err.message, true); }
    finally { setBusy(-1); e.target.value = ''; }
  });
  // 底部弹层下滑关闭
  (() => {
    const sheet = $('#sheet'), handle = sheet.querySelector('.sheet-handle');
    let startY = null, dy = 0;
    handle.addEventListener('pointerdown', (e) => { startY = e.clientY; dy = 0; handle.setPointerCapture(e.pointerId); sheet.style.transition = 'none'; });
    handle.addEventListener('pointermove', (e) => {
      if (startY === null) return;
      dy = Math.max(0, e.clientY - startY);
      sheet.style.transform = 'translate(-50%, ' + dy + 'px)';
    });
    const end = (e) => {
      if (startY === null) return;
      startY = null; sheet.style.transition = '';
      const lost = e.type === 'lostpointercapture' && e.target !== handle;
      if (!lost && dy > 90) { sheet.style.transform = ''; hideSheet(); }
      else { sheet.style.transform = ''; }
    };
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
    handle.addEventListener('lostpointercapture', end);
  })();
  refresh(false).catch(() => {});
  setInterval(() => { if (document.visibilityState === 'visible') refresh(true); }, 4000);
})();
