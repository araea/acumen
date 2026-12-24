(() => {
  const $ = (sel) => document.querySelector(sel);
  const params = new URLSearchParams(location.search);
  const readCookie = (name) => { try { return document.cookie.split(';').map((x) => x.trim()).find((x) => x.startsWith(name + '='))?.slice(name.length + 1) || ''; } catch { return ''; } };
  const urlToken = (params.get('t') || '').trim();
  if (urlToken) localStorage.setItem('acumen_token', urlToken);
  let token = urlToken || localStorage.getItem('acumen_token') || readCookie('acumen_token') || '';
  if (urlToken) {
    try {
      const clean = new URLSearchParams(location.search);
      clean.delete('t');
      const qs = clean.toString();
      history.replaceState(null, '', location.pathname + (qs ? '?' + qs : '') + location.hash);
    } catch {}
  }
  const root = document.documentElement;
  const qTab = params.get('tab');
  const TAB_IDS = ['installed','available','updates','jobs','recovery','config','settings','logs','audit','migrate','backups','ambient','oai'];
  const store = {
    tab: TAB_IDS.includes(qTab) ? qTab : 'installed', query: '', data: null, drafts: {}, sheet: null, help: null, busy: 0,
    doctor: null, polls: null, deepOpened: false, receipts: null, receiptsError: '', failedReceipts: null, failedError: '',
    lastReconcile: '', tasks: null, tasksError: '', jobs: null, jobsError: '', jobsFilter: 'all', jobsSummary: null, panelSeq: 0,
    focusReturn: null, drawerOpen: false,
    settingsTab: 'general', settings: null, settingsForm: null, settingsInitial: '', settingsError: '', settingsBackup: null,
    backups: null, backupsError: '', backupDetail: null, backupDetailError: '', backupsBusy: false,
    logsData: null, logsError: '', logQuery: '', logLevel: '', logFile: '', logFollow: true, logsBusy: false,
    auditData: null, auditError: '', auditQuery: '', auditBusy: false,
    migrateData: null, migrateVerify: null, migrateError: '', migrateBusy: false,
    sectionFilter: 'all', quickFilter: 'all', sorts: { installed: 'default', available: 'default', config: 'default' }, fieldErrors: {},
    logStream: null, logStreamOn: false, powerConfirm: '', powerBusy: false,
    ambientData: null, ambientError: '', ambientBusy: false, ambientTab: 'files',
    oaiData: null, oaiError: '', oaiResult: null, oaiBusy: false, oaiTab: 'providers', oaiRoom: null, oaiRoomLoading: false, oaiRoomError: '', oaiRoomEdit: null, oaiRoomOriginal: '', gallery: {}, galleryBusy: '', galleryProgress: '', photoReturn: null,
    lastSig: '', lastTab: '', connError: '', booted: false, renderCount: 0, chromeCache: {},
    failedDismissed: [], confirmResolver: null, logStick: true, logFilterSig: '',
  };
  const FORM_TABS = ['config','settings','logs','audit','migrate','backups','ambient','oai'];
  const cnTime = (value, ms = false) => { const n = Number(value || 0); if (!n) return '—'; const d = new Date(ms ? n : n * 1000); if (Number.isNaN(d.getTime())) return '—'; return d.toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false }); };
  const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const monogram = (name, id) => {
    const text = (name || id || '?').trim();
    const first = Array.from(text)[0] || '?';
    let h = 0; for (const ch of String(id)) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
    return '<div class="monogram c' + (h % 4) + '" aria-hidden="true">' + esc(first.toUpperCase()) + '</div>';
  };
  const verParts = (v) => String(v || '0').split('-')[0].split('.').map((x) => parseInt(x, 10) || 0);
  const verCmp = (a, b) => { const x = verParts(a), y = verParts(b); for (let i = 0; i < 3; i++) { if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) - (y[i] || 0); } return 0; };
  const newer = (a, b) => verCmp(a, b) > 0;
  const epochOf = (x) => Number((x && x.version_epoch) || 0);
  const newerEntry = (entry, pkg) => {
    const ea = epochOf(entry), eb = epochOf(pkg);
    if (ea !== eb) return ea > eb;
    return verCmp(entry && entry.version, pkg && pkg.version) > 0;
  };
  const SECTION_ORDER = ['ai', 'chat', 'media', 'group', 'feed', 'system', 'data'];
  const SECTION_LABEL = { ai: 'AI', chat: '消息', media: '媒体', group: '群管', feed: '订阅', system: '系统', data: '数据' };
  const SECTION_BY_ID = {
    ai_news: 'feed', ambient: 'ai', anti_recall: 'chat', autoreply: 'chat', channel_info: 'system', echo: 'system',
    essence: 'group', gif: 'media', gles: 'chat', group_title: 'group', help: 'system', image_split: 'media',
    keyword_guard: 'chat', live_remind: 'feed', lurker: 'group', markdown: 'media', media: 'media', oai: 'ai',
    qr_scan: 'media', recall: 'chat', repeater: 'chat', song: 'media', stats: 'chat', sticker: 'media',
    video_parse: 'media', webshot: 'media', welcome: 'chat', wordcloud: 'data',
  };
  const PANEL_PLUGIN_IDS = new Set(['ai_news','ambient','anti_recall','autoreply','channel_info','essence','gles','group_title','keyword_guard','live_remind','lurker','oai','stats','sticker','welcome']);
  const pluginSection = (p) => (p && p.section) || SECTION_BY_ID[p && p.id] || 'system';
  const sectionLabel = (key) => SECTION_LABEL[key] || '其他';
  const pluginHasPanels = (p) => ((p.panels || []).length > 0) || (p.panels === undefined && PANEL_PLUGIN_IDS.has(p.id));
  const pluginHasErrors = (p) => (p.features || []).some((f) => (f.config_errors || []).length);
  const pluginAllDisabled = (p) => (p.features || []).length > 0 && !(p.features || []).some((f) => f.enabled);
  const pluginUpdatable = (p) => !!(store.data && updateEntries().some(({ pkg }) => pkg.id === p.id));
  function catalogSection(e) { return (e && e.section) || SECTION_BY_ID[e && e.id] || 'system'; }
  function catalogPanelsCount(e) { return e && typeof e.panel_count === 'number' ? e.panel_count : (PANEL_PLUGIN_IDS.has(e && e.id) ? 1 : 0); }
  const fmtSize = (n) => { n = Number(n || 0); if (n > 1048576) return (n / 1048576).toFixed(1) + ' MB'; if (n > 1024) return (n / 1024).toFixed(0) + ' KB'; return n + ' B'; };
  const fmtUptime = (s) => { s = Number(s || 0); if (s < 60) return s + ' 秒'; if (s < 3600) return Math.floor(s / 60) + ' 分钟'; if (s < 86400) return Math.floor(s / 3600) + ' 小时 ' + Math.floor((s % 3600) / 60) + ' 分'; return Math.floor(s / 86400) + ' 天 ' + Math.floor((s % 86400) / 3600) + ' 小时'; };
  const fmtWhen = (sec) => { const n = Number(sec || 0); if (!n) return '—'; if (n <= 1) return '即将运行'; const d = new Date(n * 1000); if (Number.isNaN(d.getTime())) return '—'; return d.toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false }); };
  const fmtEvery = (sec) => { let s = Number(sec || 0); if (!s) return '—'; if (s < 60) return '每 ' + s + ' 秒'; if (s < 3600) return '每 ' + (Math.round(s / 60 * 10) / 10) + ' 分钟'; if (s < 86400) return '每 ' + (Math.round(s / 3600 * 10) / 10) + ' 小时'; return '每 ' + (Math.round(s / 86400 * 10) / 10) + ' 天'; };

  function themePreference() { return localStorage.getItem('acumen_theme') || 'system'; }
  function applyFontScale(scale) {
    const value = scale || localStorage.getItem('acumen_font') || 'standard';
    localStorage.setItem('acumen_font', value);
    const map = { standard: '', large: '17.5px', xlarge: '19px' };
    document.documentElement.style.fontSize = map[value] || '';
  }
  function setThemeButton(dark) {
    const btn = $('#btn-theme');
    const use = $('#theme-use');
    if (use) use.setAttribute('href', dark ? '#i-sun' : '#i-moon');
    if (btn) {
      btn.setAttribute('aria-label', dark ? '切换到浅色' : '切换到深色');
      btn.title = dark ? '切换到浅色' : '切换到深色';
    }
  }
  function applyTheme() {
    const qTheme = params.get('theme');
    if (qTheme === 'dark' || qTheme === 'light') localStorage.setItem('acumen_theme', qTheme);
    const pref = themePreference();
    const dark = pref === 'dark' || (pref !== 'light' && matchMedia('(prefers-color-scheme: dark)').matches);
    root.dataset.theme = dark ? 'dark' : 'light';
    setThemeButton(dark);
    applyFontScale();
  }
  applyTheme();

  const splitList = (text) => String(text || '').split(/[\n,，;；]+/).map((x) => x.trim()).filter(Boolean);
  const uniq = (list) => { const out = []; for (const x of list) if (x && !out.includes(x)) out.push(x); return out; };
  const pretty = (v) => { try { return JSON.stringify(v, null, 2); } catch { return String(v ?? ''); } };
  const lines = (list) => (list || []).join('\n');
  const setText = (el, text) => { if (el && el.textContent !== text) el.textContent = text; };
  const setHidden = (el, hidden) => { if (el && el.hidden !== hidden) el.hidden = hidden; };
  const setCls = (el, name, on) => { if (el && el.classList.contains(name) !== on) el.classList.toggle(name, on); };
  function renderDrawerFoot() {
    const foot = $('#drawer-foot');
    if (!foot) return;
    const d = store.data;
    if (!d) { if (store.chromeCache.drawer !== 'offline') { store.chromeCache.drawer = 'offline'; foot.innerHTML = '尚未连接宿主'; } return; }
    const conns = (d.satori && d.satori.connections) || [];
    const online = conns.filter((c) => c.online && c.events_live).length;
       const html = '<b>知微 v' + esc(d.host.version) + '</b><span>' + (online || 0) + '/' + conns.length + ' 个 Satori 连接在线 · ' + esc(d.plugins.length) + ' 个插件</span><span>' + esc(d.host.instance_root || '') + '</span>';
    if (store.chromeCache.drawer === html) return;
    store.chromeCache.drawer = html; foot.innerHTML = html;
  }
  function updateDrawerActive() {
    document.querySelectorAll('.drawer-link').forEach((b) => b.classList.toggle('active', b.dataset.nav === store.tab));
    const menu = $('#btn-menu'); if (menu) menu.setAttribute('aria-expanded', store.drawerOpen ? 'true' : 'false');
  }
  function openDrawer() {
    const drawer = $('#nav-drawer'), scrim = $('#drawer-scrim');
    if (!drawer || !drawer.hidden) return;
    drawer.hidden = false; scrim.hidden = false; store.drawerOpen = true; updateDrawerActive(); renderDrawerFoot();
    const active = drawer.querySelector('.drawer-link.active') || drawer.querySelector('.drawer-link');
    if (active) { try { active.focus({ preventScroll: true }); } catch {} }
  }
  function closeDrawer(restoreFocus = true) {
    const drawer = $('#nav-drawer'), scrim = $('#drawer-scrim');
    if (!drawer || drawer.hidden) return;
    drawer.hidden = true; scrim.hidden = true; store.drawerOpen = false; updateDrawerActive();
    if (restoreFocus) { const menu = $('#btn-menu'); if (menu) { try { menu.focus({ preventScroll: true }); } catch {} } }
  }
  function toast(message, isError = false) {
    const el = $('#toast');
    if (el.textContent !== message) el.textContent = message;
    el.className = 'toast show' + (isError ? ' err' : '');
    clearTimeout(el._timer);
    el._timer = setTimeout(() => { el.className = 'toast' + (isError ? ' err' : ''); }, isError ? 5200 : 2600);
  }
  function confirmDialog({ title, body, confirmLabel = '确认', cancelLabel = '取消', danger = false } = {}) {
    return new Promise((resolve) => {
      const dialog = $('#confirm-dialog'), scrim = $('#confirm-scrim');
      if (!dialog || !scrim) { resolve(true); return; }
      if (store.confirmResolver) { const prev = store.confirmResolver; store.confirmResolver = null; prev(false); }
      store.confirmResolver = resolve;
      $('#confirm-title').textContent = title || '确认操作';
      $('#confirm-body').textContent = body || '';
      const ok = $('#confirm-ok'), cancel = $('#confirm-cancel');
      ok.textContent = confirmLabel;
      cancel.textContent = cancelLabel;
      ok.className = 'tonal-btn ' + (danger ? 'danger' : 'primary');
      scrim.hidden = false; dialog.hidden = false;
      void dialog.offsetHeight;
      scrim.classList.add('show'); dialog.classList.add('open');
      setTimeout(() => { try { (danger ? cancel : ok).focus({ preventScroll: true }); } catch {} }, 40);
    });
  }
  function settleConfirm(value) {
    const dialog = $('#confirm-dialog'), scrim = $('#confirm-scrim');
    if (!store.confirmResolver) return;
    const resolve = store.confirmResolver; store.confirmResolver = null;
    if (dialog) dialog.classList.remove('open');
    if (scrim) scrim.classList.remove('show');
    setTimeout(() => { if (!store.confirmResolver) { if (dialog) dialog.hidden = true; if (scrim) scrim.hidden = true; } }, 240);
    resolve(value);
  }
  $('#confirm-ok').addEventListener('click', () => settleConfirm(true));
  $('#confirm-cancel').addEventListener('click', () => settleConfirm(false));
  $('#confirm-scrim').addEventListener('click', () => settleConfirm(false));
  function setBusy(delta) {
    store.busy = Math.max(0, store.busy + delta);
    $('#busy').hidden = store.busy === 0;
  }
  async function api(path, options = {}) {
    const sep = path.includes('?') ? '&' : '?';
    const url = token ? (path + sep + 't=' + encodeURIComponent(token)) : path;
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
    const dot = $('#conn-dot');
    if (!d) {
      el.textContent = token ? '宿主未连接' : '缺少访问口令（用控制台 URL 打开）';
      if (dot) dot.dataset.state = token ? 'error' : '';
      return;
    }
    const conns = (d.satori && d.satori.connections) || [];
    const online = conns.filter((c) => c.online && c.events_live).length;
    const statusText = 'v' + d.host.version + ' · ' + (online ? online + ' 在线' : '等待连接');
    if (el.textContent !== statusText) el.textContent = statusText;
    const titleText = 'PID ' + d.host.pid + ' · ' + (d.host.instance_root || '');
    if (el.title !== titleText) el.title = titleText;
    if (dot && dot.dataset.state !== (online ? 'online' : 'offline')) dot.dataset.state = online ? 'online' : 'offline';
  }
  function updateBadges() {
    const d = store.data; if (!d) return;
    const installed = d.plugins.length;
    const bi = $('#badge-installed'); setText(bi, String(installed)); setCls(bi, 'show', installed > 0);
    const updates = updateEntries().length;
    const bu = $('#badge-updates'); setText(bu, String(updates)); setCls(bu, 'show', updates > 0);
    const unresolved = Number((d.receipts_summary && d.receipts_summary.unresolved) || 0);
    const bun = $('#badge-unresolved');
    if (bun) {
      setText(bun, unresolved ? '未决 ' + unresolved : '');
      bun.title = unresolved ? unresolved + ' 条未决回执' : '';
      bun.setAttribute('aria-label', unresolved ? '未决回执 ' + unresolved + ' 条' : '无未决回执');
      setHidden(bun, unresolved === 0);
    }
    const bj = $('#badge-jobs');
    if (bj) {
      const counts = (d.jobs && d.jobs.counts) || {};
      const activeJobs = Number(counts.queued || 0) + Number(counts.running || 0);
      setText(bj, String(activeJobs)); setCls(bj, 'show', activeJobs > 0);
    }
    const failed = Number((d.receipts_summary && d.receipts_summary.failed) || 0);
    const bf = $('#badge-failed');
    if (bf) {
      setText(bf, failed ? '失败 ' + failed : '');
      bf.title = failed ? failed + ' 条对账失败回执（可在恢复页忽略历史失败）' : '';
      bf.setAttribute('aria-label', failed ? '对账失败回执 ' + failed + ' 条' : '无对账失败回执');
      setCls(bf, 'err-badge', failed > 0);
      setHidden(bf, failed === 0);
    }
  }
  function updateEntries() {
    const d = store.data; if (!d) return [];
    const result = [];
    for (const entry of d.catalog || []) {
      const pkg = d.plugins.find((p) => p.id === entry.id || (p.features || []).some((f) => f.id === entry.id));
      if (pkg && newerEntry(entry, pkg)) result.push({ entry, pkg });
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
  function pluginListSort(tab, items) {
    const sort = (store.sorts && store.sorts[tab]) || 'default';
    const rankCmp = (a, b) => ((a.rank ?? 50) - (b.rank ?? 50)) || String(a.display_name || a.id).localeCompare(String(b.display_name || b.id), 'zh');
    const byName = (a, b) => String(a.display_name || a.id).localeCompare(String(b.display_name || b.id), 'zh');
    const tables = {
      installed: {
        default: rankCmp,
        name: byName,
        status: (a, b) => (Number(pluginHasErrors(a)) - Number(pluginHasErrors(b))) || (Number(pluginAllDisabled(a)) - Number(pluginAllDisabled(b))) || rankCmp(a, b),
        recent: (a, b) => (Number(b.installed_at || 0) - Number(a.installed_at || 0)) || rankCmp(a, b),
      },
      available: {
        default: rankCmp,
        name: byName,
        size: (a, b) => Number(b.size || 0) - Number(a.size || 0),
      },
      config: {
        default: rankCmp,
        name: byName,
        fields: (a, b) => ((b.config_schema || []).length - (a.config_schema || []).length) || rankCmp(a, b),
      },
    };
    const cmp = tables[tab] || { default: rankCmp };
    return items.slice().sort(cmp[sort] || cmp.default || rankCmp);
  }
  function pluginFilterState(tab) {
    const allowedSections = ['all', ...SECTION_ORDER];
    const section = allowedSections.includes(store.sectionFilter) ? store.sectionFilter : 'all';
    if (store.sectionFilter !== section) store.sectionFilter = section;
    return { section, quick: store.quickFilter || 'all' };
  }
  function filterBarHtml(tab, total, sectionCounts, quickDefs, shown, sortOptions) {
    const { section } = pluginFilterState(tab);
    if (!quickDefs.some((d) => d.key === store.quickFilter)) store.quickFilter = 'all';
    const quick = store.quickFilter;
    const sort = (store.sorts && store.sorts[tab]) || 'default';
    const sectionBtns = [['all', '全部', total], ...SECTION_ORDER.filter((k) => sectionCounts[k]).map((k) => [k, sectionLabel(k), sectionCounts[k]])].map(([key, label, count]) =>
      '<button class="filter-chip' + (section === key ? ' active' : '') + '" type="button" role="tab" aria-selected="' + (section === key) + '" data-action="section-filter" data-section="' + key + '">' + esc(label) + '<span class="filter-count">' + count + '</span></button>').join('');
    const quickBtns = quickDefs.map((d) =>
      '<button class="quick-chip' + (d.tone ? ' tone-' + d.tone : '') + (quick === d.key ? ' active' : '') + '" type="button" aria-pressed="' + (quick === d.key) + '" data-action="quick-filter" data-quick="' + d.key + '">' + esc(d.label) + '<span class="filter-count">' + d.count + '</span></button>').join('');
    const sortOpts = sortOptions.map(([value, label]) => '<option value="' + value + '"' + (sort === value ? ' selected' : '') + '>' + esc(label) + '</option>').join('');
    const active = section !== 'all' || quick !== 'all' || !!String(store.query || '').trim();
    return '<div class="filter-panel">' +
      '<div class="filter-scroll" role="tablist" aria-label="按分类筛选">' + sectionBtns + '</div>' +
      '<div class="filter-quick-row"><div class="filter-quick" role="group" aria-label="快捷筛选">' + quickBtns + '</div>' +
      '<label class="sort-control"><span>排序</span><select class="sort-select" id="plugin-sort" data-sort-tab="' + tab + '" aria-label="排序方式">' + sortOpts + '</select></label></div>' +
      '<div class="filter-meta"><span>显示 ' + shown + ' 项</span>' + (active ? '<button class="filter-clear" type="button" data-action="clear-filters">清除筛选</button>' : '') + '</div></div>';
  }
  function sectionCountsFor(items, sectionOf) {
    const counts = {};
    for (const item of items) { const s = sectionOf(item); counts[s] = (counts[s] || 0) + 1; }
    return counts;
  }
  function renderInstalled() {
    const d = store.data;
    const all = d.plugins || [];
    if (!all.length) {
      return '<div class="page"><div class="empty"><strong>还没有安装功能</strong>去「可获取」安装第一个签名原生插件，或从本机导入 .apkg 离线包。</div></div>';
    }
    const updateIds = new Set(updateEntries().map(({ pkg }) => pkg.id));
    const quickTests = {
      all: () => true,
      errors: pluginHasErrors,
      disabled: pluginAllDisabled,
      panels: pluginHasPanels,
      updates: (p) => updateIds.has(p.id),
    };
    const quickDefs = [
      { key: 'all', label: '全部', count: all.length },
      { key: 'errors', label: '配置错误', tone: 'err', count: all.filter(pluginHasErrors).length },
      { key: 'disabled', label: '已停用', tone: 'warn', count: all.filter(pluginAllDisabled).length },
      { key: 'panels', label: '有面板', count: all.filter(pluginHasPanels).length },
      { key: 'updates', label: '可更新', tone: 'on', count: updateIds.size },
    ];
    const { section, quick } = pluginFilterState('installed');
    const activeQuick = quickTests[quick] ? quick : 'all';
    const filtered = all.filter((p) => {
      if (section !== 'all' && pluginSection(p) !== section) return false;
      if (!quickTests[activeQuick](p)) return false;
      return matchesText(pluginSearchText(p) + ' ' + sectionLabel(pluginSection(p)), store.query);
    });
    const list = pluginListSort('installed', filtered);
    const workers = (d.workers || []).filter((w) => w.alive).length;
    const conns = (d.satori && d.satori.connections) || [];
    const onlineConns = conns.filter((c) => c.online && c.events_live).length;
    const jobCounts = (d.jobs && d.jobs.counts) || {};
    const activeJobs = Number(jobCounts.queued || 0) + Number(jobCounts.running || 0);
    const overview = '<div class="card overview-card"><div class="metric-grid" style="margin:0">' +
      '<div class="metric-tile"><b>' + all.length + '</b><span>已安装插件</span></div>' +
      '<div class="metric-tile"><b>' + workers + '</b><span>常驻进程</span></div>' +
      '<div class="metric-tile"><b>' + activeJobs + '</b><span>进行中任务</span></div>' +
      '<div class="metric-tile"><b>' + onlineConns + '/' + conns.length + '</b><span>连接在线</span></div></div></div>';
    const cards = list.map((p) => {
      const feats = (p.features || []).map(featureStatus).join('');
      const hasConfig = (p.config_schema || []).length > 0;
      const panels = p.panels || [];
      const up = updateIds.has(p.id);
      const quickActions = (hasConfig ? '<button class="mini-btn" data-action="open-plugin-config" data-id="' + esc(p.id) + '" aria-label="配置 ' + esc(p.display_name) + '">配置</button>' : '') +
        (panels.length === 1 ? '<button class="mini-btn" data-action="open-panel" data-id="' + esc(p.id) + '" data-panel="' + esc(panels[0].id) + '" aria-label="打开 ' + esc(panels[0].title || p.display_name) + ' 面板">面板</button>' : (panels.length > 1 ? '<button class="mini-btn" data-action="open-plugin" data-id="' + esc(p.id) + '" aria-label="查看 ' + esc(p.display_name) + ' 的 ' + panels.length + ' 个面板">面板 ' + panels.length + '</button>' : ''));
      return '<article class="card tappable plugin-card" data-action="open-plugin" data-id="' + esc(p.id) + '" role="button" tabindex="0">' +
        '<div class="card-row">' + monogram(p.display_name, p.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(p.display_name) + '<span class="chip outline">v' + esc(p.version) + '</span><span class="chip section-chip">' + esc(sectionLabel(pluginSection(p))) + '</span>' +
        (p.pinned ? '<span class="chip warn">已锁版</span>' : '') + (up ? '<span class="chip warn">可更新</span>' : '') + '</h3>' +
        '<p class="card-sub">' + esc(p.tagline || p.summary) + '</p>' +
        '<div class="card-meta">' + feats + '<span class="chip">' + esc((p.permissions || []).length) + ' 项权限</span></div>' +
        (quickActions ? '<div class="card-actions">' + quickActions + '</div>' : '') +
        '</div></div></article>';
    }).join('');
    const empty = (list.length ? cards : '<div class="empty"><strong>没有匹配的插件</strong>调整筛选条件，或清除筛选查看全部 ' + all.length + ' 个插件。</div>');
    return '<div class="page">' + overview +
      '<div class="section-head"><h2>已安装</h2><span>' + list.length + ' / ' + all.length + ' 项</span></div>' +
      filterBarHtml('installed', all.length, sectionCountsFor(all, pluginSection), quickDefs, list.length,
        [['default', '默认排序'], ['name', '按名称'], ['status', '问题优先'], ['recent', '最近安装']]) +
      '<div class="grid">' + empty + '</div></div>';
  }
  function installedForEntry(entry) {
    const d = store.data;
    return d.plugins.find((p) => p.id === entry.id || (p.features || []).some((f) => f.id === entry.id));
  }
  function renderAvailable() {
    const d = store.data;
    const all = d.catalog || [];
    const rowsData = all.map((e) => {
      const pkg = installedForEntry(e);
      const installed = !!pkg;
      const canUpdate = installed && newerEntry(e, pkg);
      return { e, pkg, installed, canUpdate };
    });
    const quickTests = {
      all: () => true,
      not_installed: (r) => !r.installed,
      updates: (r) => r.installed && r.canUpdate,
      panels: (r) => catalogPanelsCount(r.e) > 0,
    };
    const quickDefs = [
      { key: 'all', label: '全部', count: rowsData.length },
      { key: 'not_installed', label: '未安装', count: rowsData.filter(quickTests.not_installed).length },
      { key: 'updates', label: '可更新', tone: 'on', count: rowsData.filter(quickTests.updates).length },
      { key: 'panels', label: '有面板', count: rowsData.filter(quickTests.panels).length },
    ];
    const { section, quick } = pluginFilterState('available');
    const activeQuick = quickTests[quick] ? quick : 'all';
    const filtered = rowsData.filter((r) => {
      const e = r.e;
      if (section !== 'all' && catalogSection(e) !== section) return false;
      if (!quickTests[activeQuick](r)) return false;
      return matchesText([e.id, e.display_name, e.summary, e.tagline, (e.features || []).join(' '), sectionLabel(catalogSection(e))].join(' '), store.query);
    });
    const sorted = pluginListSort('available', filtered.map((r) => Object.assign({}, r.e, { _row: r }))).map((x) => x._row);
    const rows = sorted.map(({ e, pkg, installed, canUpdate }) => {
      const actionLabel = installed ? (canUpdate ? '可更新' : '已安装') : '查看并安装';
      const badge = installed
        ? '<span class="chip ' + (canUpdate ? 'warn' : 'ok') + '">' + (canUpdate ? '有新版本 v' + esc(e.version) : '已安装 v' + esc(pkg.version)) + '</span>'
        : '<span class="chip on">可获取 v' + esc(e.version) + '</span>';
      return '<article class="card"><div class="card-row">' + monogram(e.display_name, e.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(e.display_name || e.id) + badge + '<span class="chip section-chip">' + esc(sectionLabel(catalogSection(e))) + '</span></h3>' +
        '<p class="card-sub">' + esc(e.summary || e.tagline || '') + '</p>' +
        '<div class="card-meta"><span class="chip">' + fmtSize(e.size) + '</span><span class="chip">' + esc((e.permissions || []).length) + ' 项权限</span>' + (catalogPanelsCount(e) ? '<span class="chip">有面板</span>' : '') + ((e.features || []).length > 1 ? '<span class="chip">共包 ' + esc(e.features.length) + ' 项功能</span>' : '') + '</div>' +
        '<div class="card-actions"><button class="mini-btn ' + (installed && !canUpdate ? '' : 'primary') + '" data-action="install-from-repo" data-id="' + esc(e.id) + '" ' + (installed && !canUpdate ? 'disabled' : '') + '>' + actionLabel + '</button>' +
        '<button class="mini-btn" data-action="show-catalog-detail" data-id="' + esc(e.id) + '">详情</button></div>' +
        '</div></div></article>';
    }).join('');
    const note = all.length ? '' : '<div class="empty"><strong>更新目录为空</strong>在「更新」页配置 TUF 仓库并点检查更新，随后可获取的功能会出现在这里。</div>';
    return '<div class="page"><div class="section-head"><h2>可获取</h2><span>' + sorted.length + ' / ' + all.length + ' 项</span></div>' +
      (all.length ? filterBarHtml('available', all.length, sectionCountsFor(all, catalogSection), quickDefs, sorted.length, [['default', '默认排序'], ['name', '按名称'], ['size', '按体积']]) : '') +
      note + '<div class="grid">' + (rows || (all.length ? '<div class="empty"><strong>没有匹配的插件</strong>调整筛选条件，或清除筛选查看全部 ' + all.length + ' 项。</div>' : '')) + '</div></div>';
  }
  function renderUpdates() {
    const d = store.data;
    const u = d.update || {};
    const entries = updateEntries().filter(({ entry, pkg }) => matchesText(pluginSearchText(pkg) + entry.summary, store.query));
    const repoText = (u.repositories && u.repositories.length) ? u.repositories.join(' · ') : '未配置（可在 CLI 用 update settings --repo 或 console 设置）';
    const list = entries.map(({ entry, pkg }) => {
      const epochJump = epochOf(entry) !== epochOf(pkg);
      const major = !epochJump && verParts(entry.version)[0] !== verParts(pkg.version)[0];
      const oldPerms = pkg.permissions || [];
      const added = (entry.permissions || []).filter((p) => !oldPerms.includes(p));
      return '<article class="card"><div class="card-row">' + monogram(pkg.display_name, pkg.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(pkg.display_name) + '<span class="chip ok">v' + esc(pkg.version) + '</span><span class="chip warn">→ v' + esc(entry.version) + '</span>' + (epochJump ? '<span class="chip on">代次 e' + esc(epochOf(entry)) + '</span>' : '') + (pkg.pinned ? '<span class="chip warn">已锁版</span>' : '') + '</h3>' +
        '<p class="card-sub">' + esc(entry.summary || pkg.summary) + '</p>' +
        '<div class="card-meta">' + (epochJump ? '<span class="chip on">版本代次提升</span>' : major ? '<span class="chip err">跨主版本</span>' : '<span class="chip">兼容主版本</span>') +
        (added.length ? '<span class="chip warn">新增权限：' + esc(added.join('、')) + '</span>' : '<span class="chip">权限不变</span>') +
        '<span class="chip">' + fmtSize(entry.size) + '</span></div>' +
        '<div class="card-actions"><button class="mini-btn primary" data-action="update-one" data-id="' + esc(pkg.id) + '" ' + (pkg.pinned ? 'disabled' : '') + '>更新到此版本</button>' +
        '<button class="mini-btn" data-action="toggle-lock" data-id="' + esc(pkg.id) + '" data-pinned="' + (pkg.pinned ? '0' : '1') + '">' + (pkg.pinned ? '解除锁版' : '锁住当前版') + '</button></div>' +
        '</div></div></article>';
    }).join('');
    const autoToggle = '<label class="switch"><input type="checkbox" data-action="toggle-auto" ' + (u.auto ? 'checked' : '') + ' aria-label="自动更新"><span class="track"></span><span class="thumb"></span></label>';
    return '<div class="page"><div class="hero-card update-hero"><div class="hero-head"><div><h2>更新与版本</h2><p class="card-sub">先发不可变包再切索引；离线与坏更新不影响已装版本</p></div><span class="chip outline">当前 v' + esc(d.host.version) + '</span></div>' +
      '<div class="meta"><div><span>通道</span><b>' + esc(u.channel || 'stable') + '</b></div><div><span>维护窗口</span><b>' + esc((u.window_start || '') + ' – ' + (u.window_end || '')) + '</b></div><div class="meta-wide"><span>更新源</span><b>' + esc(repoText) + '</b></div></div>' +
      '<div class="detail-actions" style="margin-bottom:0"><button class="tonal-btn primary" data-action="update-check">检查更新</button><button class="tonal-btn outline" data-action="update-all">应用兼容更新</button></div></div>' +
      '<div class="card"><div class="switch-row"><div><div class="label">自动更新</div><div class="hint">仅在维护窗口内更新兼容版本；增权与跨主版本会停在列表等你确认</div></div>' + autoToggle + '</div></div>' +
      '<div class="section-head"><h2>可用更新</h2><span>' + entries.length + ' 项</span></div>' +
      (list || '<div class="empty"><strong>暂无可用更新</strong>点击「检查更新」拉取最新签名元数据。</div>') + '</div>';
  }
  async function loadRecoveryData() {
    try {
      const [r, f, t] = await Promise.all([
        api('/api/receipts?status=unknown&limit=50').catch((e) => ({ __error: e.message || String(e) })),
        api('/api/receipts?status=failed&limit=30&include_dismissed=1').catch((e) => ({ __error: e.message || String(e) })),
        api('/api/tasks').catch((e) => ({ __error: e.message || String(e) })),
      ]);
      if (r && r.__error) { store.receiptsError = r.__error; } else { store.receipts = (r && r.receipts) || []; store.receiptsError = ''; }
      if (f && f.__error) { store.failedError = f.__error; } else { const all = (f && f.receipts) || []; store.failedReceipts = all.filter((r) => !(Number(r.dismissed_at || 0) > 0)); store.failedDismissed = all.filter((r) => Number(r.dismissed_at || 0) > 0); store.failedError = ''; }
      if (t && t.__error) { store.tasksError = t.__error; } else { store.tasks = (t && t.tasks) || []; store.tasksError = ''; }
    } catch (e) {
      store.receiptsError = e.message || String(e);
      store.failedError = e.message || String(e);
      store.tasksError = e.message || String(e);
    }
  }
  function receiptCard(r, failedMode, dismissedMode = false) {
    const id = r.receipt_id || '';
    const status = dismissedMode ? '已忽略' : (r.status || (failedMode ? 'failed' : 'unknown'));
    const channel = [r.platform, r.login_id || r.channel_id || ''].filter(Boolean).join(' · ') || '—';
    const detail = r.detail || '—';
    const ids = (r.message_ids || []).join('、');
    const btn = dismissedMode ? '' : failedMode
      ? '<button class="mini-btn primary" data-action="receipt-retry" data-id="' + esc(id) + '" aria-label="重试对账 ' + esc(id) + '">重试对账</button><button class="mini-btn" data-action="receipt-dismiss" data-id="' + esc(id) + '" aria-label="忽略失败回执 ' + esc(id) + '">忽略</button>'
      : '<button class="mini-btn primary" data-action="receipt-reconcile" data-id="' + esc(id) + '" aria-label="对账回执 ' + esc(id) + '">对账</button>';
    return '<article class="card"><div class="rec-head"><span class="chip ' + (dismissedMode ? 'outline' : failedMode ? 'err' : 'warn') + '">' + esc(status) + '</span><span class="rec-channel">' + esc(channel) + '</span><span class="rec-time">' + esc(fmtWhen(r.created_at)) + '</span></div>' +
      '<p class="rec-detail">详情：' + esc(detail) + '</p>' +
      '<div class="card-meta"><span class="chip outline wrap">' + esc(id) + '</span>' + (r.op_id ? '<span class="chip wrap">操作 ' + esc(r.op_id) + '</span>' : '') + (ids ? '<span class="chip">消息 ' + esc(ids) + '</span>' : '') + '<span class="chip">尝试 ' + esc(r.reconcile_attempts || 0) + ' 次</span></div>' +
      (btn ? '<div class="card-actions">' + btn + '</div>' : '') + '</article>';
  }
  function renderReceipts() {
    if (store.receipts === null) return '<div class="empty compact">正在读取回执…</div>';
    if (store.receiptsError) return '<div class="empty compact"><strong>读取回执失败</strong>' + esc(store.receiptsError) + '</div>';
    if (!store.receipts.length) return '<div class="empty compact">当前没有未决回执</div>';
    return '<div class="grid">' + store.receipts.map((r) => receiptCard(r, false)).join('') + '</div>';
  }
  function renderFailedReceipts() {
    if (store.failedReceipts === null) return '<div class="empty compact">正在读取失败回执…</div>';
    if (store.failedError) return '<div class="empty compact"><strong>读取失败回执出错</strong>' + esc(store.failedError) + '</div>';
    const active = store.failedReceipts.length
      ? '<div class="grid">' + store.failedReceipts.map((r) => receiptCard(r, true)).join('') + '</div>'
      : '<div class="empty compact">没有待处理的对账失败回执</div>';
    const dismissed = (store.failedDismissed || []).length
      ? '<details class="dismissed-history"><summary>已忽略的历史失败 ' + store.failedDismissed.length + ' 条</summary><div class="grid" style="margin-top:8px">' + store.failedDismissed.map((r) => receiptCard(r, true, true)).join('') + '</div></details>'
      : '';
    return active + dismissed;
  }
  function renderTasks() {
    if (store.tasks === null) return '<div class="empty compact">正在读取定时任务…</div>';
    if (store.tasksError) return '<div class="empty compact"><strong>读取定时任务失败</strong>' + esc(store.tasksError) + '</div>';
    const rows = store.tasks;
    if (!rows.length) return '<div class="empty compact">暂无定时任务</div>';
    return '<div class="grid">' + rows.map((t) => {
      const id = t.id || '';
      const active = !!t.active;
      const failures = Number(t.failures || 0);
      return '<article class="card"><div class="rec-head"><span class="chip ' + (active ? 'ok' : 'outline') + '">' + (active ? '已启用' : '已停用') + '</span><b class="rec-channel">' + esc(t.feature || '—') + '</b></div>' +
        '<div class="card-meta"><span class="chip outline wrap" title="任务 ID">' + esc(id) + '</span><span class="chip">间隔 ' + esc(fmtEvery(t.every_seconds)) + '</span><span class="chip">下次 ' + esc(fmtWhen(t.next_run)) + '</span><span class="chip ' + (failures ? 'err' : '') + '">失败 ' + esc(failures) + ' 次</span></div>' +
        ((t.last_error || '') ? '<div class="task-error">最近错误：' + esc(t.last_error) + '</div>' : '') +
        '<div class="card-actions"><button class="mini-btn primary" data-action="task-run" data-id="' + esc(id) + '" aria-label="立即运行任务 ' + esc(id) + '">立即运行</button>' +
        '<button class="mini-btn" data-action="task-cancel" data-id="' + esc(id) + '" aria-label="停用任务 ' + esc(id) + '" ' + (active ? '' : 'disabled') + '>停用</button></div></article>';
    }).join('') + '</div>';
  }
  async function loadJobsData() {
    try {
      const res = await api('/api/jobs?limit=120');
      store.jobs = (res && res.jobs) || [];
      store.jobsSummary = (res && res.summary) || null;
      store.jobsError = '';
    } catch (e) {
      store.jobsError = e.message || String(e);
    }
  }
  function jobStatusClass(status) {
    if (status === 'done') return 'ok';
    if (status === 'failed') return 'err';
    if (status === 'expired') return 'warn';
    if (status === 'running' || status === 'queued') return 'on';
    return 'outline';
  }
  function fmtJobTime(ms) {
    const n = Number(ms || 0);
    if (!n) return '—';
    const d = new Date(n);
    if (Number.isNaN(d.getTime())) return '—';
    return d.toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
  }
  function renderJobs() {
    if (store.jobsError) return '<div class="page"><div class="empty"><strong>读取后台任务失败</strong>' + esc(store.jobsError) + '</div></div>';
    if (store.jobs === null) return '<div class="page"><div class="skeleton"></div><div class="skeleton"></div></div>';
    const counts = (store.jobsSummary && store.jobsSummary.counts) || {};
    const active = Number(counts.queued || 0) + Number(counts.running || 0);
    const filters = [['all', '全部'], ['active', '进行中'], ['done', '已完成'], ['failed', '失败'], ['cancelled', '已取消'], ['expired', '已过期']];
    const filterRow = '<div class="filter-row" role="tablist" aria-label="任务筛选">' + filters.map(([key, label]) => '<button class="segment-btn' + (store.jobsFilter === key ? ' active' : '') + '" data-action="jobs-filter" data-filter="' + key + '" role="tab" aria-selected="' + (store.jobsFilter === key) + '">' + label + '</button>').join('') + '</div>';
    const matched = store.jobs.filter((j) => {
      if (store.jobsFilter === 'all') return true;
      if (store.jobsFilter === 'active') return j.status === 'queued' || j.status === 'running';
      return j.status === store.jobsFilter;
    });
    const cards = matched.map((j) => {
      const id = j.id || '';
      const status = j.status || 'unknown';
      const started = Number(j.started_at || 0);
      const finished = Number(j.finished_at || 0);
      const duration = started && finished ? Math.max(0, finished - started) + ' ms' : '';
      const payloadKeys = j.payload && typeof j.payload === 'object' && !Array.isArray(j.payload) ? Object.keys(j.payload) : [];
      const payloadSize = j.payload === null || j.payload === undefined ? 0 : JSON.stringify(j.payload).length;
      let actions = '';
      if (status === 'queued' || status === 'running') actions += '<button class="mini-btn danger" data-action="job-cancel" data-id="' + esc(id) + '">取消任务</button>';
      if (status === 'failed' || status === 'cancelled' || status === 'expired') actions += '<button class="mini-btn primary" data-action="job-retry" data-id="' + esc(id) + '">重新排队</button>';
      let extra = '';
      if (j.error) extra += '<div class="task-error">' + esc(j.error) + '</div>';
      if (j.result !== null && j.result !== undefined && typeof j.result === 'object') {
        const keys = Object.keys(j.result);
        if (keys.length) extra += '<div class="card-meta">' + keys.slice(0, 6).map((k) => '<span class="chip outline">结果·' + esc(k) + '：' + esc(String(j.result[k]).slice(0, 40)) + '</span>').join('') + '</div>';
      }
      return '<article class="card"><div class="rec-head"><span class="chip ' + jobStatusClass(status) + '">' + esc(status) + '</span><b class="rec-channel">' + esc(j.feature || '—') + ' · ' + esc(j.kind || '—') + '</b><span class="rec-time">' + esc(fmtJobTime(j.created_at)) + '</span></div>' +
        '<div class="card-meta"><span class="chip outline wrap">' + esc(id) + '</span><span class="chip">尝试 ' + esc(j.attempts || 0) + '/' + esc(j.max_attempts || 1) + '</span>' +
        (j.op_key ? '<span class="chip wrap">键 ' + esc(j.op_key) + '</span>' : '') +
        (duration ? '<span class="chip">耗时 ' + esc(duration) + '</span>' : '') +
        (j.deadline_at ? '<span class="chip">截止 ' + esc(fmtJobTime(j.deadline_at)) + '</span>' : '') + '</div>' + extra +
        (payloadKeys.length || payloadSize ? '<details class="job-payload"><summary>载荷摘要（' + payloadKeys.length + ' 个字段 · ' + payloadSize + ' 字节，正文不展开）</summary><pre>' + esc(payloadKeys.join(', ') || '(非对象载荷)') + '</pre></details>' : '') +
        (actions ? '<div class="card-actions">' + actions + '</div>' : '') + '</article>';
    }).join('');
    const jobLabels = { queued: '排队', running: '运行中', done: '完成', failed: '失败', cancelled: '已取消', expired: '已过期' }; const metrics = ['queued', 'running', 'done', 'failed', 'cancelled', 'expired'].map((k) => '<div class="metric-tile"><b>' + Number(counts[k] || 0) + '</b><span>' + jobLabels[k] + '</span></div>').join('');
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">后台任务</div><div class="hint">宿主持久化接收 · 绑定操作者与授权范围 · 取消/换代丢弃过期结果 · 重启恢复</div></div><button class="mini-btn" data-action="jobs-refresh">刷新任务</button></div>' +
      '<div class="metric-grid">' + metrics + '</div></div>' + filterRow + '<div class="section-head"><h2>最近任务</h2><span>' + matched.length + ' / ' + store.jobs.length + ' 条 · 进行中 ' + active + '</span></div>' +
      '<div class="grid">' + (cards || '<div class="empty"><strong>暂无任务</strong>慢模型、媒体处理等长任务会在这里显示状态与恢复操作。</div>') + '</div></div>';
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
    return '<div class="page"><div class="card"><div class="switch-row"><div><div class="label">宿主 ' + esc(d.host.version) + '</div><div class="hint" id="rec-host-hint">PID ' + esc(d.host.pid) + ' · 已运行 ' + fmtUptime(d.host.uptime_seconds) + ' · ' + esc(d.host.dev ? '开发实例' : '生产实例') + '</div></div><button class="mini-btn" data-action="doctor-refresh">刷新诊断</button></div>' +
      '<div class="info-grid"><div class="info-tile"><b>实例根</b><span>' + esc(d.host.instance_root) + '</span></div><div class="info-tile"><b>宿主摘要</b><span>' + esc((d.host.host_sha256 || '').slice(0, 16)) + '…</span></div><div class="info-tile"><b>平台</b><span>' + esc((doc.platform && (doc.platform.os + ' ' + doc.platform.arch + ' · 页 ' + doc.platform.page_size)) || '未知') + '</span></div><div class="info-tile"><b>健康检查</b><span>' + (doc.ok ? '通过' : '有告警，见下方') + '</span></div></div></div>' +
      '<div class="section-head"><h2>外部连接</h2><span>' + conns.length + ' 条</span></div><ul class="list-plain">' + connHtml + '</ul>' +
      '<div class="section-head"><h2>插件进程</h2><span>' + workers.length + ' 个</span></div><ul class="list-plain">' + workerHtml + '</ul>' +
      (() => { const dp = d.dispatch || {}; const q = dp.queue_ms || {}; const h = dp.handler_ms || {}; const r = dp.route_ms || {}; return '<div class="section-head"><h2>调度与观测</h2><span>' + (dp.events_total || 0) + ' 条事件</span></div><div class="metric-grid">' +
        '<div class="metric-tile"><b id="rec-q">' + (q.p95 ?? '—') + ' ms</b><span>排队 p95</span></div>' +
        '<div class="metric-tile"><b id="rec-r">' + (r.p95 ?? '—') + ' ms</b><span>路由 p95</span></div>' +
        '<div class="metric-tile"><b id="rec-h">' + (h.p95 ?? '—') + ' ms</b><span>处理 p95</span></div>' +
        '<div class="metric-tile"><b id="rec-jobs">' + (dp.jobs_done_total || 0) + '</b><span>完成任务</span></div>' +
        '<div class="metric-tile"><b id="rec-od">' + (dp.observe_dropped_total || 0) + '</b><span>观察丢弃</span></div>' +
        '<div class="metric-tile"><b id="rec-of">' + (dp.observe_flush_timeout_total || 0) + '</b><span>观察让路</span></div></div>'; })() +
      '<div class="section-head"><h2>故障与退避</h2><span>' + errors.length + ' 项</span></div><ul class="list-plain">' + errHtml + '</ul>' +
      (store.lastReconcile ? '<div class="hint" role="status" style="margin:6px 4px">最近一次对账：' + esc(store.lastReconcile) + '</div>' : '') +
      '<div class="section-head"><h2>回执对账</h2><div class="section-actions"><span>' + ((store.receipts && store.receipts.length) || 0) + ' 条</span><button class="mini-btn" data-action="reconcile-all" aria-label="全部对账：对账所有未决回执">全部对账</button></div></div>' + renderReceipts() +
      '<div class="section-head"><h2>对账失败</h2><div class="section-actions"><span>' + ((store.failedReceipts && store.failedReceipts.length) || 0) + ' 条</span>' + ((store.failedReceipts && store.failedReceipts.length) ? '<button class="mini-btn" data-action="dismiss-all-failed" aria-label="忽略全部历史失败回执">忽略全部</button>' : '') + '</div></div>' + renderFailedReceipts() +
      '<div class="section-head"><h2>定时任务</h2><span>' + ((store.tasks && store.tasks.length) || 0) + ' 个</span></div>' + renderTasks() +
      '<div class="section-head"><h2>最近日志（已脱敏）</h2><button class="mini-btn" data-action="logs-copy" aria-label="复制最近日志">复制</button></div><div class="log-panel" id="log-panel">' + esc(logs || '暂无日志') + '</div>' +
      '<div class="section-head"><h2>从 1.x 迁移</h2></div><div class="card"><p class="card-sub">先用预览确认包、权限与缺失依赖，再停写备份切换；卸载与停用默认保留数据。</p><div class="log-panel" style="max-height:none">acumen2 migrate --from ~/dev/acumen --plan\nacumen2 migrate --apply &lt;计划ID&gt;\nacumen2 migrate --verify\nacumen2 migrate --rollback</div></div></div>';
  }
  /* ==================== 统一设置 / 配置中心 / 日志 / 审计 / 迁移 / 备份 ==================== */
  function settingsDirty() { return !!store.settingsForm && JSON.stringify(store.settingsForm) !== store.settingsInitial; }
  function buildSettingsForm() {
    if (!store.settings) return;
    const s = store.settings.settings || {};
    const featureSet = new Set(Object.keys(s.channels || {}));
    for (const pkg of (store.data && store.data.plugins) || []) for (const f of pkg.features || []) featureSet.add(f.id);
    const channels = {};
    for (const feat of Array.from(featureSet).sort()) {
      const cur = (s.channels || {})[feat];
      channels[feat] = { white: lines(cur && cur.white), black: lines(cur && cur.black), existing: !!cur };
    }
    const form = {
      instance_name: s.instance_name || '',
      prefixes: (s.command_prefix || []).join(' '),
      gf: {
        enable_blacklist: !!(s.global_filter && s.global_filter.enable_blacklist),
        enable_whitelist: !!(s.global_filter && s.global_filter.enable_whitelist),
        blacklist: lines(s.global_filter && s.global_filter.blacklist),
        whitelist: lines(s.global_filter && s.global_filter.whitelist),
      },
      update: {
        repositories: lines(s.update && s.update.repositories),
        channel: (s.update && s.update.channel) || 'stable',
        window_start: (s.update && s.update.window_start) || '03:00',
        window_end: (s.update && s.update.window_end) || '05:00',
        auto: !!(s.update && s.update.auto),
        jitter_seconds: String((s.update && s.update.jitter_seconds) ?? 900),
        check_interval_minutes: String((s.update && s.update.check_interval_minutes) ?? 360),
      },
      console: {
        enabled: !(s.console && s.console.enabled === false),
        bind: (s.console && s.console.bind) || '127.0.0.1',
        port: String((s.console && s.console.port) || 7802),
        dev_assets: (s.console && s.console.dev_assets) || '',
      },
      channels,
      bots: (s.bots || []).map((b) => ({ id: b.id, enabled: !!b.enabled, protocol: b.protocol || 'satori', url: b.url || '', module: b.module || '', token: '', token_set: !!b.token_set, _new: false })),
    };
    store.settingsForm = form;
    store.settingsInitial = JSON.stringify(form);
  }
  function settingsField(path, value) {
    if (!store.settingsForm || !path) return;
    const parts = path.split('.');
    let obj = store.settingsForm;
    for (let i = 0; i < parts.length - 1; i++) { obj = obj[parts[i]]; if (!obj) return; }
    obj[parts[parts.length - 1]] = value;
    const badge = $('#settings-dirty'); if (badge) badge.hidden = !settingsDirty();
  }
  async function loadSettings(silent = false) {
    if (!silent) setBusy(1);
    try {
      const res = await api('/api/settings');
      store.settings = res;
      if (!silent || !store.settingsForm) buildSettingsForm();
      store.settingsError = '';
      if (store.tab === 'settings') render(true);
    } catch (e) {
      store.settingsError = e.message || String(e);
      if (store.tab === 'settings') render(true);
    } finally { if (!silent) setBusy(-1); }
  }
  function settingsPayload() {
    const f = store.settingsForm;
    const channels = {};
    for (const [feat, val] of Object.entries(f.channels || {})) {
      const white = splitList(val.white), black = splitList(val.black);
      if (!white.length && !black.length) { if (val.existing) channels[feat] = { white: [], black: [], remove: true }; }
      else channels[feat] = { white, black };
    }
    return {
      instance_name: f.instance_name,
      command_prefix: uniq(splitList(f.prefixes)),
      global_filter: { enable_blacklist: !!f.gf.enable_blacklist, enable_whitelist: !!f.gf.enable_whitelist, blacklist: uniq(splitList(f.gf.blacklist)), whitelist: uniq(splitList(f.gf.whitelist)) },
      update: { repositories: uniq(splitList(f.update.repositories)), channel: f.update.channel, window_start: f.update.window_start, window_end: f.update.window_end, auto: !!f.update.auto, jitter_seconds: parseInt(f.update.jitter_seconds, 10) || 0, check_interval_minutes: parseInt(f.update.check_interval_minutes, 10) || 360 },
      console: { enabled: !!f.console.enabled, bind: f.console.bind, port: parseInt(f.console.port, 10) || 0, dev_assets: f.console.dev_assets && f.console.dev_assets.trim() ? f.console.dev_assets.trim() : null },
      channels,
      bots: (f.bots || []).map((b) => ({ id: b.id, enabled: !!b.enabled, protocol: b.protocol, url: b.url, module: b.module || '', token: b.token || '' })),
    };
  }
  function renderSettings() {
    if (!store.settings || !store.settingsForm) {
      return '<div class="page"><div class="card"><div class="switch-row"><div><div class="label">系统设置</div><div class="hint">' + (store.settingsError ? esc(store.settingsError) : '正在读取宿主设置…') + '</div></div><button class="mini-btn" data-action="settings-refresh">重试</button></div></div></div>';
    }
    const f = store.settingsForm, s = store.settings.settings || {};
    const tab = store.settingsTab || 'general';
    const dirty = settingsDirty();
    const tabs = [['general', '全局'], ['scopes', '范围'], ['connections', '连接'], ['system', '系统']];
    let body = '';
    if (tab === 'general') {
      const theme = themePreference();
      const font = localStorage.getItem('acumen_font') || 'standard';
      body = '<div class="card settings-card">' +
        '<div class="section-head" style="margin:0"><h2>实例与指令</h2></div>' +
        '<div class="form-grid"><div class="form-row"><label for="sf-name">实例名称</label><input class="input" id="sf-name" data-sf="instance_name" value="' + esc(f.instance_name) + '" autocomplete="off"></div>' +
        '<div class="form-row"><label for="sf-prefix">指令前缀</label><input class="input" id="sf-prefix" data-sf="prefixes" value="' + esc(f.prefixes) + '" placeholder="! /"><div class="hint-inline">空格或逗号分隔，最多 8 个；改后指令解析立即热更新</div></div></div>' +
        '<div class="section-head" style="margin:8px 0 0"><h2>更新与镜像</h2></div>' +
        '<div class="form-row"><label for="sf-repos">TUF 更新源</label><textarea class="input" id="sf-repos" rows="3" data-sf="update.repositories" placeholder="每行一个 https:// 地址">' + esc(f.update.repositories) + '</textarea><div class="hint-inline">每行一个仓库地址；空列表时「可获取」与自动更新没有来源</div></div>' +
        '<div class="form-grid"><div class="form-row"><label for="sf-chan">更新通道</label><input class="input" id="sf-chan" data-sf="update.channel" value="' + esc(f.update.channel) + '" placeholder="stable"></div>' +
        '<div class="form-row"><label for="sf-ws">维护窗口开始</label><input class="input" id="sf-ws" data-sf="update.window_start" value="' + esc(f.update.window_start) + '" placeholder="03:00"></div>' +
        '<div class="form-row"><label for="sf-we">维护窗口结束</label><input class="input" id="sf-we" data-sf="update.window_end" value="' + esc(f.update.window_end) + '" placeholder="05:00"></div>' +
        '<div class="form-row"><label for="sf-jitter">检查抖动（秒）</label><input class="input" id="sf-jitter" type="number" min="0" max="86400" data-sf="update.jitter_seconds" value="' + esc(f.update.jitter_seconds) + '"></div>' +
        '<div class="form-row"><label for="sf-interval">检查间隔（分钟）</label><input class="input" id="sf-interval" type="number" min="5" max="10080" data-sf="update.check_interval_minutes" value="' + esc(f.update.check_interval_minutes) + '"></div></div>' +
        '<div class="switch-row"><div><div class="label">自动更新</div><div class="hint">只在维护窗口内安装兼容更新；增权与跨主版本仍停在列表等待确认</div></div><label class="switch"><input type="checkbox" data-sf-check="update.auto" ' + (f.update.auto ? 'checked' : '') + ' aria-label="自动更新"><span class="track"></span><span class="thumb"></span></label></div>' +
        '<div class="section-head" style="margin:8px 0 0"><h2>控制台</h2></div>' +
        '<div class="form-grid"><div class="form-row"><label for="sf-cbind">绑定地址</label><input class="input" id="sf-cbind" data-sf="console.bind" value="' + esc(f.console.bind) + '" placeholder="127.0.0.1"></div>' +
        '<div class="form-row"><label for="sf-cport">端口</label><input class="input" id="sf-cport" type="number" min="1" max="65535" data-sf="console.port" value="' + esc(f.console.port) + '"></div>' +
        '<div class="form-row"><label for="sf-cdev">开发资源目录（可选）</label><input class="input" id="sf-cdev" data-sf="console.dev_assets" value="' + esc(f.console.dev_assets) + '" placeholder="留空使用已验签 console 资源"></div></div>' +
        '<div class="switch-row"><div><div class="label">启用控制台</div><div class="hint">访问口令 ' + (s.console && s.console.token_set ? '已设置（不回显）' : '未设置') + '。绑定地址、端口与开关改动需重启宿主后生效；配置保存后其余项立即热加载</div></div><label class="switch"><input type="checkbox" data-sf-check="console.enabled" ' + (f.console.enabled ? 'checked' : '') + ' aria-label="启用控制台"><span class="track"></span><span class="thumb"></span></label></div>' +
        '<div class="section-head" style="margin:8px 0 0"><h2>外观与阅读</h2></div>' +
        '<div class="form-row"><label>主题</label><div class="filter-row" style="margin:0">' + [['system', '跟随系统'], ['light', '浅色'], ['dark', '深色']].map(([v, l]) => '<button class="segment-btn' + (theme === v ? ' active' : '') + '" data-action="theme-set" data-theme="' + v + '" aria-pressed="' + (theme === v) + '">' + l + '</button>').join('') + '</div></div>' +
        '<div class="form-row"><label>字号</label><div class="filter-row" style="margin:0">' + [['standard', '标准'], ['large', '大'], ['xlarge', '特大']].map(([v, l]) => '<button class="segment-btn' + (font === v ? ' active' : '') + '" data-action="font-scale" data-scale="' + v + '" aria-pressed="' + (font === v) + '">' + l + '</button>').join('') + '</div><div class="hint-inline">外观设置保存在本机浏览器，不改变其他设备</div></div>';
    } else if (tab === 'scopes') {
      body = '<div class="card settings-card"><div class="section-head" style="margin:0"><h2>全局消息过滤</h2><span>每行一个群号 / 会话 ID</span></div>' +
        '<div class="form-grid"><div class="switch-row"><div><div class="label">启用黑名单</div><div class="hint">名单内的群不处理任何消息</div></div><label class="switch"><input type="checkbox" data-sf-check="gf.enable_blacklist" ' + (f.gf.enable_blacklist ? 'checked' : '') + ' aria-label="启用黑名单"><span class="track"></span><span class="thumb"></span></label></div>' +
        '<div class="switch-row"><div><div class="label">启用白名单</div><div class="hint">只处理白名单内的群</div></div><label class="switch"><input type="checkbox" data-sf-check="gf.enable_whitelist" ' + (f.gf.enable_whitelist ? 'checked' : '') + ' aria-label="启用白名单"><span class="track"></span><span class="thumb"></span></label></div></div>' +
        '<div class="form-grid"><div class="form-row"><label for="sf-bl">黑名单</label><textarea class="input" id="sf-bl" rows="4" data-sf="gf.blacklist" placeholder="每行一个会话 ID">' + esc(f.gf.blacklist) + '</textarea></div>' +
        '<div class="form-row"><label for="sf-wl">白名单</label><textarea class="input" id="sf-wl" rows="4" data-sf="gf.whitelist" placeholder="每行一个会话 ID">' + esc(f.gf.whitelist) + '</textarea></div></div>' +
        '<div class="hint-inline">黑名单与白名单不能同时启用；私聊不受白名单限制，可被黑名单点名阻止。</div></div>' +
        '<div class="section-head"><h2>功能生效范围</h2><span>' + Object.keys(f.channels || {}).length + ' 项</span></div>' +
        '<div class="notice">对应 1.x 的 [channels.功能] 黑白名单：白名单留空表示所有会话，黑名单优先。清空并保存已有范围会移除该功能的单独范围。</div>' +
        '<div class="grid" style="margin-top:10px">' + Object.keys(f.channels || {}).sort().map((feat) => {
          const pkg = pluginForFeature(feat);
          const v = f.channels[feat];
          const disabled = !(v.white.trim() || v.black.trim());
          return '<div class="channel-row"><div class="channel-row-head"><b>' + esc((pkg && pkg.display_name) || feat) + ' <span class="chip outline">' + esc(feat) + '</span></b>' + ((v.white.trim() || v.black.trim()) ? '<button class="mini-btn" data-action="clear-channel" data-feature="' + esc(feat) + '">清空范围</button>' : '<span class="chip outline">' + (v.existing ? '未单独限制 · 保存将移除范围' : '未单独限制') + '</span>') + '</div>' +
            '<div class="channel-cols"><div class="form-row"><label for="ch-w-' + esc(feat) + '">白名单</label><textarea class="input" id="ch-w-' + esc(feat) + '" rows="3" data-sf="channels.' + esc(feat) + '.white">' + esc(v.white) + '</textarea></div>' +
            '<div class="form-row"><label for="ch-b-' + esc(feat) + '">黑名单</label><textarea class="input" id="ch-b-' + esc(feat) + '" rows="3" data-sf="channels.' + esc(feat) + '.black">' + esc(v.black) + '</textarea></div></div></div>';
        }).join('') + '</div>';
    } else if (tab === 'connections') {
      const conns = (store.data && store.data.satori && store.data.satori.connections) || [];
      body = '<div class="card"><div class="switch-row"><div><div class="label">实时连接</div><div class="hint">Satori 适配器连接状态；保存连接配置会自动热重启全部连接</div></div><button class="mini-btn" data-action="reconnect-bots">立即重连</button></div>' +
        (conns.length ? '<ul class="list-plain">' + conns.map((c) => '<li><b>' + esc(c.login_id) + '</b> · ' + esc(c.platform + '/' + c.adapter) + ' · ' + (c.online && c.events_live ? '<span class="chip ok">在线</span>' : '<span class="chip err">离线</span>') + ' · pid ' + esc(c.self_id) + ' · ' + esc(c.endpoint || '') + '</li>').join('') + '</ul>' : '<div class="empty-inline">暂无连接记录</div>') + '</div>' +
        '<div class="section-head"><h2>Satori 账号</h2><div class="section-actions"><button class="mini-btn" data-action="add-bot">添加账号</button></div></div>' +
        '<div class="grid">' + (f.bots || []).map((b, idx) => '<div class="bot-row"><div class="bot-row-head"><span class="bot-id">' + esc(b.id || '新账号') + (b.token_set ? ' · <span class="chip ok">令牌已设置</span>' : ' · <span class="chip outline">未设令牌</span>') + '</span><div class="card-actions" style="margin:0"><button class="mini-btn danger" data-action="remove-bot" data-idx="' + idx + '">移除</button></div></div>' +
          '<div class="form-grid"><div class="form-row"><label for="bot-id-' + idx + '">账号 ID</label><input class="input" id="bot-id-' + idx + '" data-sf="bots.' + idx + '.id" value="' + esc(b.id) + '" ' + (b._new ? '' : 'readonly') + '></div>' +
          '<div class="form-row"><label for="bot-proto-' + idx + '">协议</label><select class="input" id="bot-proto-' + idx + '" data-sf="bots.' + idx + '.protocol">' + ['satori', 'console'].map((p) => '<option value="' + p + '" ' + (b.protocol === p ? 'selected' : '') + '>' + p + '</option>').join('') + '</select></div>' +
          '<div class="form-row"><label for="bot-url-' + idx + '">连接地址</label><input class="input" id="bot-url-' + idx + '" data-sf="bots.' + idx + '.url" value="' + esc(b.url) + '" placeholder="http://127.0.0.1:3001"></div>' +
          '<div class="form-row"><label for="bot-mod-' + idx + '">适配器模块</label><input class="input" id="bot-mod-' + idx + '" data-sf="bots.' + idx + '.module" value="' + esc(b.module) + '" placeholder="satori_qq"></div>' +
          '<div class="form-row"><label for="bot-token-' + idx + '">访问令牌</label><input class="input" id="bot-token-' + idx + '" type="password" autocomplete="new-password" data-sf="bots.' + idx + '.token" value="" placeholder="' + (b.token_set ? '••••••••（留空保持不变）' : '未设置') + '"></div></div>' +
          '<div class="switch-row"><div><div class="label">启用此连接</div><div class="hint">关闭后保存立即断开并停止处理该账号消息</div></div><label class="switch"><input type="checkbox" data-sf-check="bots.' + idx + '.enabled" ' + (b.enabled ? 'checked' : '') + ' aria-label="启用账号"><span class="track"></span><span class="thumb"></span></label></div></div>').join('') + '</div>' +
        '<div class="hint-inline" style="margin-top:8px">令牌不会回显；留空保持原值。新增账号填写令牌后保存即可连接。</div>';
    } else {
      const doc = store.doctor || {};
      const report = (doc.report || (store.data && store.data.doctor) || {});
      const paths = s.paths || {};
      const tools = report.tools || {};
      const errs = (store.data && store.data.worker_errors) || [];
      body = '<div class="card"><div class="switch-row"><div><div class="label">宿主与路径</div><div class="hint">版本 v' + esc((store.data && store.data.host.version) || '?') + ' · PID ' + esc((store.data && store.data.host.pid) || '?') + '</div></div><button class="mini-btn" data-action="doctor-refresh">刷新诊断</button></div>' +
        '<div class="info-grid"><div class="info-tile"><b>实例根</b><span>' + esc(paths.root || '') + '</span></div><div class="info-tile"><b>配置文件</b><span>' + esc(paths.config || '') + '</span></div><div class="info-tile"><b>数据目录</b><span>' + esc(paths.data || '') + '</span></div><div class="info-tile"><b>日志目录</b><span>' + esc(paths.logs || '') + '</span></div><div class="info-tile"><b>备份目录</b><span>' + esc(paths.backups || '') + '</span></div><div class="info-tile"><b>平台</b><span>' + esc((report.platform && (report.platform.os + ' ' + report.platform.arch + ' · 页 ' + report.platform.page_size)) || '见诊断') + '</span></div></div></div>' +
        '<div class="section-head"><h2>外部工具</h2><span>' + Object.keys(tools).length + ' 项</span></div><div class="card"><div class="card-meta">' + (Object.keys(tools).length ? Object.entries(tools).map(([name, t]) => '<span class="chip ' + (t && t.present ? 'ok' : 'warn') + '">' + esc(name) + (t && t.version ? ' ' + esc(String(t.version).split(' ')[0]) : (t && t.present ? '' : ' 缺失')) + '</span>').join('') : '<span class="chip outline">点击「刷新诊断」读取 ffmpeg / chromium / yt-dlp 等工具</span>') + '</div></div>' +
        (errs.length ? '<div class="notice err" style="margin-top:10px">存在 ' + errs.length + ' 项 worker 故障：' + esc(errs.map((e) => e.feature + '×' + e.failures).join('、')) + '</div>' : '') +
        '<div class="section-head"><h2>维护操作</h2></div><div class="card"><div class="card-actions">' +
          '<button class="mini-btn" data-action="cache-clear">清理诊断缓存</button>' +
          '<button class="mini-btn" data-action="go-backups">配置备份</button>' +
          '<button class="mini-btn" data-action="go-migrate">迁移与核验</button>' +
          '<button class="mini-btn" data-action="go-logs">实时日志</button></div>' +
          '<p class="hint-inline" style="margin:10px 0 0">常驻由 runit 与系统看守负责。配置外部启停命令后可在下方直接重启或停止；未配置时请使用 acumen restart / acumen stop。</p></div>' +
        '<div class="section-head"><h2>服务启停</h2><span>' + (((store.data && store.data.power && (store.data.power.restart_configured || store.data.power.stop_configured))) ? '已配置' : '仅命令行') + '</span></div>' +
        '<div class="card"><div class="hint-inline">执行前需输入确认文本；重启由外部服务拉起，停止后需在 Termux 执行 acumen start。</div>' +
        ((store.data && store.data.power && (store.data.power.restart_configured || store.data.power.stop_configured)) ? '<div class="card-actions" style="margin-top:10px">' + (store.data.power.restart_configured ? '<button class="mini-btn" data-action="power-ask" data-power="restart">重启服务</button>' : '') + (store.data.power.stop_configured ? '<button class="mini-btn danger" data-action="power-ask" data-power="stop">停止服务</button>' : '') + '</div>' : '<div class="notice">未配置 ACUMEN_POWER_RESTART_CMD / ACUMEN_POWER_STOP_CMD；请使用命令行 acumen restart / acumen stop。</div>') +
        (store.powerConfirm ? '<div class="confirm-box"><div class="label">确认' + (store.powerConfirm === 'stop' ? '停止' : '重启') + '知微</div><p class="card-sub">请输入确认文本「<code>' + (store.powerConfirm === 'stop' ? '停止知微' : '重启知微') + '</code>」后继续。</p><input class="input" id="power-confirm" autocomplete="off" placeholder="' + (store.powerConfirm === 'stop' ? '停止知微' : '重启知微') + '"><div class="card-actions"><button class="tonal-btn danger" data-action="power-confirm" data-power="' + store.powerConfirm + '">确认执行</button><button class="tonal-btn outline" data-action="power-cancel">取消</button></div></div>' : '') + '</div>';
    }
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">系统设置</div><div class="hint">统一编辑 config.toml；校验通过才落盘，每次保存自动生成备份，可对比与恢复</div></div><button class="mini-btn" data-action="settings-refresh">重新读取</button></div>' +
      (store.settingsError ? '<div class="notice err">' + esc(store.settingsError) + '</div>' : '') +
      '<nav class="settings-tabs" role="tablist" aria-label="设置分区">' + tabs.map(([id, label]) => '<button class="settings-tab" role="tab" aria-selected="' + (tab === id) + '" data-action="settings-tab" data-stab="' + id + '">' + label + '</button>').join('') + '</nav>' +
      (s.console && s.console.token_set ? '' : '') + '</div>' +
      '<div id="settings-body">' + body + '</div>' +
      '<div class="card" style="margin-top:12px;position:sticky;bottom:calc(var(--zw-nav-h) + 18px + env(safe-area-inset-bottom));z-index:15"><div class="form-actions"><button class="tonal-btn primary" data-action="save-settings">保存设置并热加载</button><button class="tonal-btn outline" data-action="reset-settings-form">还原为已保存值</button><span id="settings-dirty" class="chip warn"' + (dirty ? '' : ' hidden') + '>有未保存修改</span>' +
      (store.settingsBackup ? '<span class="hint-inline">上次保存备份：' + esc(store.settingsBackup) + '</span>' : '') + '</div></div></div>';
  }
  function renderConfig() {
    const d = store.data;
    const all = d.plugins || [];
    const quickTests = {
      all: () => true,
      errors: pluginHasErrors,
      disabled: pluginAllDisabled,
      panels: pluginHasPanels,
      configurable: (p) => (p.config_schema || []).length > 0,
    };
    const quickDefs = [
      { key: 'all', label: '全部', count: all.length },
      { key: 'errors', label: '配置错误', tone: 'err', count: all.filter(quickTests.errors).length },
      { key: 'configurable', label: '可配置', count: all.filter(quickTests.configurable).length },
      { key: 'disabled', label: '已停用', tone: 'warn', count: all.filter(quickTests.disabled).length },
      { key: 'panels', label: '有面板', count: all.filter(quickTests.panels).length },
    ];
    const { section, quick } = pluginFilterState('config');
    const activeQuick = quickTests[quick] ? quick : 'all';
    const list = pluginListSort('config', all.filter((p) => {
      if (section !== 'all' && pluginSection(p) !== section) return false;
      if (!quickTests[activeQuick](p)) return false;
      const hay = pluginSearchText(p) + ' ' + sectionLabel(pluginSection(p)) + ' ' + (p.config_schema || []).map((c) => c.key + ' ' + (c.label || '') + ' ' + (c.description || '')).join(' ');
      return matchesText(hay, store.query);
    }));
    const totalFields = all.reduce((n, p) => n + (p.config_schema || []).length, 0);
    const cards = list.map((p) => {
      const feats = (p.features || []).map((f) => '<span class="chip ' + (f.enabled ? 'on' : 'outline') + '">' + esc(f.id) + (f.enabled ? '' : ' 已停用') + '</span>' + ((f.config_errors || []).length ? '<span class="chip err">配置错误 ' + f.config_errors.length + '</span>' : '')).join('');
      return '<article class="card"><div class="card-row">' + monogram(p.display_name, p.id) +
        '<div class="card-main"><h3 class="card-title">' + esc(p.display_name) + '<span class="chip outline">v' + esc(p.version) + '</span><span class="chip section-chip">' + esc(sectionLabel(pluginSection(p))) + '</span>' + ((p.config_schema || []).length ? '<span class="chip">' + p.config_schema.length + ' 项配置</span>' : '<span class="chip outline">无配置项</span>') + '</h3>' +
        '<div class="card-meta">' + feats + '</div>' +
        (pluginHasErrors(p) ? '<p class="task-error">' + esc((p.features || []).flatMap((f) => f.config_errors || []).join('; ')) + '</p>' : '') +
        '<div class="card-actions"><button class="mini-btn primary" data-action="open-plugin-config" data-id="' + esc(p.id) + '">编辑配置</button>' +
        ((p.panels || []).length ? '<button class="mini-btn" data-action="open-plugin" data-id="' + esc(p.id) + '">详情与面板</button>' : '') + '</div></div></div></article>';
    }).join('');
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">全部插件配置</div><div class="hint">' + all.length + ' 个插件 · ' + totalFields + ' 个可编辑字段 · 含高级折叠与未建模键保留；保存自动备份并热加载</div></div><div class="card-actions" style="margin:0"><button class="mini-btn" data-action="go-backups">配置备份</button><button class="mini-btn" data-action="go-settings">系统设置</button></div></div>' +
      filterBarHtml('config', all.length, sectionCountsFor(all, pluginSection), quickDefs, list.length,
        [['default', '默认排序'], ['name', '按名称'], ['fields', '配置项多优先']]) + '</div>' +
      '<div class="grid">' + (cards || '<div class="empty"><strong>没有匹配的插件</strong>调整分类或快捷筛选，或清除筛选查看全部 ' + all.length + ' 个插件。</div>') + '</div></div>';
  }
  function filteredLogs() {
    const list = (store.logsData && store.logsData.entries) || [];
    const q = store.logQuery.trim().toLowerCase();
    return list.filter((e) => (!store.logLevel || e.level === store.logLevel) && (!store.logFile || e.file === store.logFile) && (!q || ((e.text || '') + ' ' + (e.file || '')).toLowerCase().includes(q)));
  }
  function logRowHtml(e) {
    return '<div class="log-line lv-' + esc(e.level || 'info') + '"><span class="log-file">' + esc((e.file || '').replace(/^plugin-/, '').replace(/\.log$/, '')) + '</span><span>' + esc(e.text || '') + '</span></div>';
  }
  function logEntriesHtml() {
    const rows = filteredLogs();
    if (!rows.length) return '<div class="log-empty">没有匹配的日志</div>';
    return rows.slice(-800).map(logRowHtml).join('');
  }
  function logFilterKey() {
    return [store.logQuery, store.logLevel, store.logFile, ((store.logsData && store.logsData.files) || []).map((f) => f.name).join(',')].join('\u0001');
  }
  function updateLogView(opts = {}) {
    const box = $('#log-entries'); if (!box) return;
    const meta = $('#log-count');
    const rows = filteredLogs();
    const slice = rows.slice(-800);
    const total = rows.length;
    const fkey = logFilterKey();
    const prevTotal = Number(box.dataset.total || 0);
    const prevCount = Number(box.dataset.count || 0);
    const sameFilter = !opts.reset && box.dataset.filterKey === fkey;
    const added = total - prevTotal;
    const drop = prevCount + added - slice.length;
    const canPatch = sameFilter && added >= 0 && added <= 500 && prevCount > 0 && drop >= 0 && drop <= prevCount && !!box.querySelector('.log-line');
    const wasStick = store.logFollow && (box.scrollHeight - box.scrollTop - box.clientHeight < 48);
    if (canPatch) {
      const oldTop = box.scrollTop;
      if (drop > 0) {
        let removed = 0;
        for (let i = 0; i < drop && box.firstElementChild; i++) { removed += box.firstElementChild.offsetHeight || 0; box.removeChild(box.firstElementChild); }
        box.scrollTop = Math.max(0, oldTop - removed);
      }
      if (added > 0) box.insertAdjacentHTML('beforeend', slice.slice(slice.length - added).map(logRowHtml).join(''));
    } else {
      const oldTop = box.scrollTop;
      box.innerHTML = logEntriesHtml();
      if (!wasStick) box.scrollTop = oldTop;
    }
    box.dataset.filterKey = fkey;
    box.dataset.total = String(total);
    box.dataset.count = String(slice.length);
    if (wasStick || opts.forceBottom) box.scrollTop = box.scrollHeight;
    if (meta) setText(meta, rows.length + ' / ' + (((store.logsData && store.logsData.entries) || []).length) + ' 条');
  }
  function logTailKey(list) {
    const n = (list || []).length;
    if (!n) return '0';
    const e = list[n - 1];
    return n + '|' + (e.file || '') + '|' + (e.level || '') + '|' + (e.text || '');
  }
  async function loadLogs(silent = false) {
    if (store.logsBusy) return;
    store.logsBusy = true;
    if (!silent) setBusy(1);
    try {
      const data = await api('/api/logs?n=2000');
      const prevTail = logTailKey(store.logsData && store.logsData.entries);
      const nextTail = logTailKey(data.entries);
      const changed = !store.logsData || prevTail !== nextTail || store.logsError;
      store.logsData = data; store.logsError = '';
      if (store.tab === 'logs') {
        if (silent && $('#log-entries')) { if (changed) updateLogView({ reset: true }); }
        else render(true);
      }
    } catch (e) {
      store.logsError = e.message || String(e);
      if (store.tab === 'logs') render(true);
    } finally { store.logsBusy = false; if (!silent) setBusy(-1); }
  }
  function renderLogs() {
    if (!store.logsData) return '<div class="page"><div class="card"><div class="switch-row"><div><div class="label">实时日志</div><div class="hint">' + (store.logsError ? esc(store.logsError) : '正在读取日志…') + '</div></div><button class="mini-btn" data-action="logs-refresh">读取日志</button></div></div></div>';
    const files = store.logsData.files || [];
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">实时日志</div><div class="hint">按时间合并所有插件与宿主日志，已脱敏；可搜索、筛选级别与来源，支持复制和导出</div></div><label class="switch"><input type="checkbox" id="log-follow" data-log="follow" ' + (store.logFollow ? 'checked' : '') + ' aria-label="跟随最新日志"><span class="track"></span><span class="thumb"></span></label></div>' +
      '<div class="log-toolbar"><input class="input" id="log-query" data-log="query" type="search" placeholder="搜索日志内容或来源" aria-label="搜索日志" value="' + esc(store.logQuery) + '" autocomplete="off">' +
      '<select class="input" id="log-level" data-log="level" aria-label="日志级别">' + [['', '全部级别'], ['info', 'info'], ['warn', 'warn'], ['error', 'error'], ['debug', 'debug']].map(([v, l]) => '<option value="' + v + '" ' + (store.logLevel === v ? 'selected' : '') + '>' + l + '</option>').join('') + '</select>' +
      '<select class="input" id="log-file" data-log="file" aria-label="日志来源"><option value="">全部来源</option>' + files.map((f) => '<option value="' + esc(f.name) + '" ' + (store.logFile === f.name ? 'selected' : '') + '>' + esc(f.name.replace(/^plugin-/, '').replace(/\\.log$/, '')) + '</option>').join('') + '</select>' +
      '<button class="mini-btn" data-action="logs-refresh">刷新</button><button class="mini-btn" data-action="logs-copy">复制</button><button class="mini-btn" data-action="logs-export">导出</button></div>' +
      (store.logsError ? '<div class="notice err">' + esc(store.logsError) + '</div>' : '') +
      '<div class="log-meta"><span id="log-count">' + filteredLogs().length + ' / ' + ((store.logsData.entries || []).length) + ' 条</span><span>共 ' + files.length + ' 个日志文件 · 最近 ' + (store.logsData.returned || 0) + ' 行 · <span id="log-stream-state">' + (store.logStreamOn ? 'SSE 实时推送中' : '轮询回退') + '</span></span></div>' +
      '<div class="log-view" id="log-entries" tabindex="0" aria-label="运行日志列表">' + logEntriesHtml() + '</div></div></div>';
  }
  function auditItemsHtml() {
    const items = (store.auditData && store.auditData.items) || [];
    const q = store.auditQuery.trim().toLowerCase();
    const rows = items.filter((x) => !q || ((x.actor || '') + ' ' + (x.action || '') + ' ' + (x.detail || '')).toLowerCase().includes(q));
    if (!rows.length) return '<div class="empty-inline">没有匹配的审计记录</div>';
    return rows.map((x) => '<div class="audit-item"><div class="audit-head"><b>#' + esc(x.id) + '</b><span class="chip outline">' + esc(x.actor || '') + '</span><span class="chip on">' + esc(x.action || '') + '</span><span class="rec-time">' + esc(cnTime(x.ts)) + '</span></div><div class="audit-detail">' + esc(x.detail || '') + '</div></div>').join('');
  }
  function updateAuditList() { const box = $('#audit-list'); if (box) box.innerHTML = auditItemsHtml(); }
  async function loadAudit(silent = false) {
    if (store.auditBusy) return;
    store.auditBusy = true; if (!silent) setBusy(1);
    try { store.auditData = await api('/api/audit?limit=300'); store.auditError = ''; if (store.tab === 'audit') render(true); }
    catch (e) { store.auditError = e.message || String(e); if (store.tab === 'audit') render(true); }
    finally { store.auditBusy = false; if (!silent) setBusy(-1); }
  }
  function renderAudit() {
    const items = (store.auditData && store.auditData.items) || [];
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">审计记录</div><div class="hint">控制面板动作、配置修改、备份恢复与管理操作留痕（最近 300 条）</div></div><button class="mini-btn" data-action="audit-refresh">刷新</button></div>' +
      (store.auditError ? '<div class="notice err">' + esc(store.auditError) + '</div>' : '') +
      '<div class="form-row"><label for="audit-query">筛选</label><input class="input" id="audit-query" type="search" data-audit="query" value="' + esc(store.auditQuery) + '" placeholder="搜索操作者、动作或详情" autocomplete="off"></div>' +
      '<div class="hint-inline" id="audit-count">' + items.length + ' 条记录</div></div>' +
      '<div class="card" style="margin-top:12px"><div id="audit-list" class="kv-list">' + (store.auditData ? auditItemsHtml() : '<div class="empty-inline">' + (store.auditError ? '读取失败' : '正在读取审计记录…') + '</div>') + '</div></div></div>';
  }
  async function loadMigrate(verify = false) {
    if (store.migrateBusy) return;
    store.migrateBusy = true; setBusy(1);
    try {
      store.migrateData = await api('/api/migrate');
      if (verify) store.migrateVerify = await api('/api/migrate/verify', { method: 'POST', body: {} });
      store.migrateError = '';
    } catch (e) { store.migrateError = e.message || String(e); }
    finally { store.migrateBusy = false; setBusy(-1); if (store.tab === 'migrate') render(true); }
  }
  function renderMigrate() {
    const m = store.migrateData || {};
    const v = store.migrateVerify;
    const recordCard = (label, present, rec) => '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">' + label + '</div><div class="hint">' + (present ? '已找到迁移记录' : '未找到迁移记录') + '</div></div><span class="chip ' + (present ? 'ok' : 'outline') + '">' + (present ? esc(rec && rec.status || 'applied') : '无') + '</span></div>' +
      (present && rec ? '<div class="info-grid"><div class="info-tile"><b>计划</b><span>' + esc(rec.plan_id || '—') + '</span></div><div class="info-tile"><b>来源</b><span>' + esc(rec.from || '—') + '</span></div><div class="info-tile"><b>应用时间</b><span>' + esc(cnTime(rec.applied_at)) + '</span></div><div class="info-tile"><b>迁移前备份</b><span>' + esc(rec.pre_migration_dir || '—') + '</span></div></div>' : '') + '</div>';
    let verifyHtml = '<div class="empty-inline">点击「运行核验」检查 legacy 记录、数据文件与数据库完整性</div>';
    if (v) {
      const checks = v.checks || [];
      verifyHtml = '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">核验结果</div><div class="hint">' + esc(v.kind || '') + ' · ' + esc(v.plan_id || '') + '</div></div><span class="chip ' + (v.ok ? 'ok' : 'err') + '">' + (v.ok ? '通过' : '未通过') + '</span></div>' +
        (v.error ? '<div class="notice err">' + esc(v.error) + '</div>' : '') +
        (checks.length ? '<div class="check-list">' + checks.map((c) => '<div class="check-item"><span class="' + (c.ok ? 'ok' : 'bad') + '">' + (c.ok ? '✓' : '✗') + '</span><b>' + esc(c.name) + '</b><span>' + esc(c.detail || '') + '</span></div>').join('') + '</div>' : '') + '</div>';
    }
    const cmd = 'acumen2 migrate --from ~/dev/acumen --plan\\nacumen2 migrate --apply <计划ID>\\nacumen2 migrate --verify\\nacumen2 migrate --rollback [--force]';
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">迁移与核验</div><div class="hint">1.x / 2.x → 3.x 迁移状态与只读核验；回退会先停止服务并自动暂存迁移后新数据</div></div><div class="card-actions" style="margin:0"><button class="mini-btn" data-action="migrate-refresh">读取状态</button><button class="mini-btn primary" data-action="migrate-verify">运行核验</button></div></div>' +
      (store.migrateError ? '<div class="notice err">' + esc(store.migrateError) + '</div>' : '') +
      '<p class="hint-inline">当前状态：' + (store.migrateData ? ('2.x 记录 ' + (m.v2_present ? '有' : '无') + ' · 1.x 记录 ' + (m.v1_present ? '有' : '无')) : '正在读取…') + '</p></div>' +
      '<div class="grid" style="margin-top:12px">' + recordCard('2.x → 3.x 迁移', m.v2_present, m.v2) + recordCard('1.x → 3.x 迁移', m.v1_present, m.v1) + '</div>' +
      '<div class="section-head"><h2>核验</h2></div>' + verifyHtml +
      '<div class="section-head"><h2>命令行操作</h2><div class="section-actions"><button class="mini-btn" data-action="copy-id" data-copy-id="migrate-cmd">复制命令</button></div></div><div class="card"><pre class="code-block" id="migrate-cmd">' + esc(cmd) + '</pre><p class="hint-inline" style="margin:10px 0 0">迁移 / 回退需要实例停止（回退会检查目标实例进程），Web 控制台只做只读状态与核验；执行前会自动备份，回退默认拒绝覆盖迁移后新数据（确认丢弃需 --force，先暂存再恢复）。</p><div class="card-actions"><button class="mini-btn" data-action="go-backups">查看配置备份</button></div></div></div>';
  }
  async function loadBackups(silent = false) {
    if (!silent) setBusy(1);
    try { store.backups = await api('/api/config/backups'); store.backupsError = ''; if (store.tab === 'backups') render(true); }
    catch (e) { store.backupsError = e.message || String(e); if (store.tab === 'backups') render(true); }
    finally { if (!silent) setBusy(-1); }
  }
  function renderBackups() {
    const list = (store.backups && store.backups.backups) || [];
    const detail = store.backupDetail;
    let detailHtml = '';
    if (store.backupDetailError) detailHtml = '<div class="notice err" style="margin-top:10px">' + esc(store.backupDetailError) + '</div>';
    else if (detail) {
      const ops = detail.diff || [];
      const adds = ops.filter((o) => o.op === 'add').length, dels = ops.filter((o) => o.op === 'del').length;
      const shown = ops.filter((o) => o.op !== 'same').slice(0, 600);
      const hasSameCtx = ops.some((o) => o.op === 'same');
      detailHtml = '<div class="card" style="margin-top:12px"><div class="switch-row" style="padding-top:0"><div><div class="label">差异：' + esc(detail.id) + '</div><div class="hint">与当前配置比较（已脱敏）：+' + adds + ' / −' + dels + (hasSameCtx ? ' · 仅显示变更行' : '') + '</div></div><button class="mini-btn" data-action="close-backup-detail">关闭</button></div>' +
        (shown.length ? '<div class="diff-view">' + shown.map((o) => '<div class="diff-line ' + esc(o.op) + '"><span class="mark">' + (o.op === 'add' ? '+' : o.op === 'del' ? '−' : ' ') + '</span><span>' + esc(o.text) + '</span></div>').join('') + '</div>' : '<div class="empty-inline">与当前配置没有差异</div>') +
        (ops.filter((o) => o.op !== 'same').length > shown.length ? '<div class="hint-inline" style="margin-top:6px">差异较多，仅显示前 600 行变更</div>' : '') + '</div>';
    }
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">配置备份</div><div class="hint">每次保存配置、设置与恢复前自动备份原 config.toml（保留最近 40 份）；可查看脱敏差异并一键恢复</div></div><div class="card-actions" style="margin:0"><button class="mini-btn primary" data-action="backup-create">立即备份</button><button class="mini-btn" data-action="backups-refresh">刷新</button></div></div>' +
      (store.backupsError ? '<div class="notice err">' + esc(store.backupsError) + '</div>' : '') +
      (store.backups === null ? '<div class="empty-inline">正在读取备份…</div>' : (list.length ? '<div class="kv-list">' + list.map((b) => '<div class="backup-item"><div class="backup-meta"><b>' + esc(b.id) + '</b><span>' + esc(cnTime(b.created_at, true)) + ' · ' + esc(b.reason || '') + ' · ' + fmtSize(b.size) + '</span></div><div class="card-actions" style="margin:0"><button class="mini-btn" data-action="backup-diff" data-id="' + esc(b.id) + '">查看差异</button><button class="mini-btn" data-action="backup-restore" data-id="' + esc(b.id) + '">恢复此备份</button></div></div>').join('') + '</div>' : '<div class="empty-inline">还没有配置备份；首次保存设置或手动备份后会出现在这里</div>')) + '</div>' + detailHtml + '</div>';
  }

  function closeLogStream() {
    if (store.logStream) { try { store.logStream.close(); } catch {} store.logStream = null; }
    const was = store.logStreamOn; store.logStreamOn = false;
    if (was) { const el = $('#log-stream-state'); if (el) el.textContent = '轮询回退'; }
  }
  function openLogStream() {
    if (!store.logFollow || typeof EventSource === 'undefined') return;
    if (store.logStream) return;
    const es = new EventSource('/api/logs/stream' + (token ? '?t=' + encodeURIComponent(token) : ''));
    store.logStream = es;
    es.addEventListener('ready', () => {
      store.logStreamOn = true;
      const el = $('#log-stream-state'); if (el) el.textContent = 'SSE 实时推送中';
    });
    es.onmessage = (ev) => {
      try {
        const msg = JSON.parse(ev.data || '{}');
        const entries = msg.entries || [];
        if (!entries.length || !store.logsData) return;
        store.logsData.entries = (store.logsData.entries || []).concat(entries).slice(-4000);
        store.logsData.returned = store.logsData.entries.length;
        if (store.tab === 'logs' && $('#log-entries')) updateLogView();
      } catch {}
    };
    es.onerror = () => {
      store.logStreamOn = false;
      const el = $('#log-stream-state'); if (el) el.textContent = '连接中断，重连中';
    };
  }
  async function loadAmbient(silent = false) {
    if (!silent) setBusy(1);
    try {
      store.ambientData = await api('/api/plugins/ambient/panel/ambient_console');
      store.ambientError = '';
      if (store.tab === 'ambient') render(true);
    } catch (e) {
      store.ambientError = e.message || String(e);
      if (store.tab === 'ambient') render(true);
    } finally { if (!silent) setBusy(-1); }
  }
  function renderAmbient() {
    const d = store.ambientData;
    if (!d) return '<div class="page"><div class="card"><div class="switch-row"><div><div class="label">角色与记录</div><div class="hint">' + (store.ambientError ? esc(store.ambientError) : '正在读取 ambient 面板…') + '</div></div><button class="mini-btn" data-action="ambient-refresh">重试</button></div></div></div>';
    const tab = store.ambientTab || 'files';
    let body = '';
    if (tab === 'files') {
      const labels = { persona: '人格 persona.md', self: '本体档案 self.md', rules: '群规 rules.md', voice: '语感 voice.md' };
      body = '<div class="grid">' + (d.files || []).map((f) => {
        const id = 'amb-text-' + f.name;
        return '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">' + esc(labels[f.name] || f.file) + '</div><div class="hint">' + esc(f.file) + ' · 保存后下一条消息立即生效 · 模板 ' + esc(f.template_chars) + ' 字</div></div>' +
          '<div class="card-actions" style="margin:0"><button class="mini-btn primary" data-action="ambient-save" data-name="' + esc(f.name) + '">保存</button><button class="mini-btn" data-action="ambient-reset" data-name="' + esc(f.name) + '">恢复模板</button></div></div>' +
          '<textarea class="input mono" id="' + id + '" rows="' + (f.name === 'persona' ? '12' : '7') + '" data-ambient-file="' + esc(f.name) + '" aria-label="' + esc(labels[f.name] || f.file) + '">' + esc(f.content || '') + '</textarea>' +
          '<div class="hint-inline"><span id="amb-char-' + esc(f.name) + '">' + (f.content || '').length + ' 字</span> · 留空会被拒绝；需要默认内容用「恢复模板」</div></div>';
      }).join('') + '</div>';
    } else {
      const w = d.world || {};
      const chats = d.chats || [];
      const stickers = d.stickers || [];
      const mgmt = d.management_groups || [];
      const modeChips = '<div class="card-meta" style="margin:0 0 10px">' +
        '<span class="chip ' + (d.scan_enabled ? 'ok' : '') + '">定时扫群 ' + (d.scan_enabled ? '开' : '关') + '</span>' +
        '<span class="chip ' + (d.reflect_enabled ? 'ok' : '') + '">复盘 ' + (d.reflect_enabled ? '开' : '关') + '</span>' +
        '<span class="chip ' + (d.learning_enabled ? 'ok' : '') + '">风格学习 ' + (d.learning_enabled ? '开' : '关') + '</span>' +
        '<span class="chip ' + (mgmt.length ? 'warn' : '') + '">群管白名单 ' + (mgmt.length ? esc(mgmt.join('、')) : '未开启') + '</span></div>';
      body = modeChips + '<div class="card"><div class="section-head" style="margin:0"><h2>世界与身体状态</h2><span>world.json</span></div><div class="info-grid">' +
        '<div class="info-tile"><b>精力</b><span>' + esc(Number(w.energy || 0).toFixed(2)) + '</span></div>' +
        '<div class="info-tile"><b>心情</b><span>' + esc(Number(w.mood || 0).toFixed(2)) + '</span></div>' +
        '<div class="info-tile"><b>天气</b><span>' + esc((w.weather || '—') + (w.temp_c !== undefined ? ' ' + w.temp_c + '°C' : '')) + '</span></div>' +
        '<div class="info-tile"><b>日期</b><span>' + esc(w.day || '—') + '</span></div>' +
        '<div class="info-tile"><b>今日发言</b><span>' + esc(w.spoke_today ?? 0) + ' 次</span></div>' +
        '<div class="info-tile"><b>最近更新</b><span>' + esc(cnTime(w.last_tick)) + '</span></div></div></div>' +
        '<div class="section-head"><h2>最近搭话记录</h2><span>' + chats.length + ' 个会话</span></div>' +
        (chats.length ? chats.map((c) => {
          const lp = c.learn_profile || {};
          const memoryRows = [
            ((c.threads || []).length ? '<div class="kv-row"><div class="kv-key">最近在聊</div><div class="kv-val">' + (c.threads || []).map((x) => esc(x)).join('；') + '</div></div>' : ''),
            ((c.lore || []).length ? '<div class="kv-row"><div class="kv-key">梗与约定</div><div class="kv-val">' + (c.lore || []).map((x) => esc(x)).join('；') + '</div></div>' : ''),
            ((c.claims || []).length ? '<div class="kv-row"><div class="kv-key">自己说过</div><div class="kv-val">' + (c.claims || []).map((x) => esc(x)).join('；') + '</div></div>' : ''),
            ((lp.style || []).length ? '<div class="kv-row"><div class="kv-key">说话风格</div><div class="kv-val">' + (lp.style || []).map((x) => esc(x)).join('；') + '</div></div>' : ''),
            ((lp.expressions || []).length ? '<div class="kv-row"><div class="kv-key">口癖</div><div class="kv-val">' + (lp.expressions || []).map((x) => esc(x)).join('、') + '</div></div>' : ''),
            ((c.action_log || []).length ? '<div class="kv-row"><div class="kv-key">群管记录</div><div class="kv-val">' + (c.action_log || []).slice(-6).map((x) => esc(x)).join('；') + '</div></div>' : '')
          ].join('');
          return '<details class="card" style="margin-bottom:8px"><summary style="cursor:pointer"><b>' + esc(c.key) + '</b> <span class="hint-inline">最近发言 ' + esc(cnTime(c.last_spoke)) + ' · 记录 ' + ((c.recent || []).length) + ' 条 · 群管 ' + esc(c.actions_count || 0) + ' 次</span></summary>' +
          (memoryRows ? '<div class="kv-list" style="margin-top:8px">' + memoryRows + '</div>' : '') +
          ((c.notes || []).length ? '<div class="card-meta" style="margin-top:8px">' + (c.notes || []).map((n) => '<span class="chip">' + esc(n) + '</span>').join('') + '</div>' : '') +
          '<div class="kv-list" style="margin-top:8px">' + ((c.recent || []).length ? (c.recent || []).map((m) => '<div class="kv-row"><div class="kv-key">' + esc(m.role === 'assistant' ? '知微' : (m.user || '群友')) + ' · ' + esc(cnTime(m.ts)) + '</div><div class="kv-val">' + esc(m.text || '') + '</div></div>').join('') : '<div class="empty-inline">暂无记录</div>') + '</div></details>';
        }).join('') : '<div class="card"><div class="empty-inline">还没有搭话记录</div></div>') +
        '<div class="card" style="margin-top:8px"><div class="section-head" style="margin:0 0 8px"><h2>表情库</h2><span>' + stickers.length + ' 张</span></div>' +
        (stickers.length ? '<div class="card-meta">' + stickers.map((s) => '<span class="chip" title="' + esc(s.file || '') + '">' + esc(s.hint || s.name || '表情') + ' <span class="hint-inline">' + esc(s.name || '') + '</span></span>').join('') + '</div>' : '<div class="empty-inline">群里出现图片后会自动收进表情库</div>') + '</div>';
    }
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">角色与记录</div><div class="hint">人设、本体、群规、语感四个文件可直接编辑并热生效；另可查看世界状态与近期搭话记录</div></div><div class="card-actions" style="margin:0"><button class="mini-btn" data-action="ambient-refresh">刷新</button><button class="mini-btn" data-action="open-plugin-config" data-id="ambient">编辑 ambient 配置</button></div></div>' +
      (store.ambientError ? '<div class="notice err">' + esc(store.ambientError) + '</div>' : '') +
      '<nav class="settings-tabs" role="tablist" aria-label="ambient 分区"><button class="settings-tab" role="tab" aria-selected="' + (tab === 'files') + '" data-action="ambient-tab" data-atab="files">人设与规则</button><button class="settings-tab" role="tab" aria-selected="' + (tab === 'records') + '" data-action="ambient-tab" data-atab="records">世界与记录</button></nav></div>' +
      '<div style="margin-top:12px">' + body + '</div></div>';
  }
  async function loadOai(silent = false) {
    if (!silent) setBusy(1);
    try {
      const oaiRes = await api('/api/plugins/oai/panel/oai_console');
      store.oaiData = (oaiRes && oaiRes.data) ? oaiRes.data : oaiRes;
      store.oaiError = '';
      if (store.tab === 'oai') render(true);
    } catch (e) {
      store.oaiError = e.message || String(e);
      if (store.tab === 'oai') render(true);
    } finally { if (!silent) setBusy(-1); }
  }
  function renderOaiProvidersTab(d) {
    const providers = d.providers || [];
    const cards = providers.map((p) => '<article class="card"><div class="card-row">' + monogram(p.name, p.name) + '<div class="card-main"><h3 class="card-title">' + esc(p.name) + '<span class="chip outline">' + esc(p.source || '') + '</span><span class="chip ' + (p.key_set ? 'ok' : 'err') + '">' + (p.key_set ? '密钥已设置' : '缺少密钥') + '</span></h3>' +
      '<div class="card-meta"><span class="mono">' + esc(p.api_base || '未设置地址') + '</span><span class="chip">' + esc(p.models_count || 0) + ' 个模型</span></div>' +
      ((p.models || []).length ? '<p class="card-sub">' + esc((p.models || []).join('、')) + '</p>' : '<p class="card-sub">还没有模型列表，点「拉取模型」或去配置中心补全地址与密钥。</p>') +
      '<div class="card-actions"><button class="mini-btn" data-action="oai-run" data-op="refresh_models" data-name="' + esc(p.name) + '">拉取模型</button><button class="mini-btn" data-action="oai-run" data-op="ping" data-name="' + esc(p.name) + '">Ping</button></div></div></div></article>').join('');
    const r = store.oaiResult;
    let resultHtml = '';
    if (r) {
      const rs = r.providers || [];
      resultHtml = '<div class="section-head"><h2>检测结果</h2><span>' + (r.ok ? '全部通过' : '有失败') + ' · ' + esc(cnTime(r.checked_at)) + '</span></div>' +
        (rs.length ? rs.map((x) => '<div class="card" style="margin-bottom:8px"><div class="switch-row" style="padding-top:0"><div><div class="label">' + esc(x.name) + '</div><div class="hint">' + (x.ok ? ('模型 ' + x.count + ' 个 · ' + x.latency_ms + ' ms') : esc(x.error || '失败')) + '</div></div><span class="chip ' + (x.ok ? 'ok' : 'err') + '">' + (x.ok ? '正常' : '失败') + '</span></div>' +
          (x.ok && x.preview ? '<p class="card-sub">' + esc(x.preview) + '</p>' : '') + '</div>').join('') : '<div class="card"><div class="empty-inline">' + esc(r.error || '没有结果') + '</div></div>');
    }
    return '<div class="card-actions" style="margin-top:12px"><button class="mini-btn primary" data-action="oai-run" data-op="refresh_models">拉取全部模型</button><button class="mini-btn" data-action="oai-run" data-op="ping">Ping 全部</button><button class="mini-btn" data-action="open-plugin-config" data-id="oai">编辑 OAI 配置</button></div>' +
      '<div class="grid" style="margin-top:12px">' + (cards || '<div class="empty">还没有配置供应商；点「编辑 OAI 配置」在 providers 里填写 api_base / api_key / models，或使用群里的 oai 指令接入。</div>') + '</div>' + resultHtml;
  }
  function oaiToolLabel(t) { return ({ off: '无工具', web: '联网', full: '全量' })[t] || t || '无工具'; }
  function oaiRoomScopeName(room, detail) {
    if (detail.scope === 'private') {
      const hit = ((room && room.private_users) || []).find((x) => x.user_id === detail.user_id);
      return '私聊 ' + (detail.user_id || '') + (hit ? '（' + hit.count + ' 条）' : '');
    }
    return '公共历史';
  }
  function renderOaiRoomDetail(detail) {
    const room = detail.room || {};
    const users = room.private_users || [];
    const msgRows = (detail.messages || []).map((m) => '<div class="oai-msg ' + (m.role === 'user' ? 'user' : 'assistant') + '"><div class="oai-msg-head"><b>' + (m.role === 'user' ? '用户' : '知微') + '</b><span>' + esc(cnTime(m.timestamp)) + (m.from ? ' · ' + esc(m.from) : '') + '</span>' + ((m.images || []).length ? '<span class="chip">图 ' + m.images.length + '</span>' : '') + '</div><div class="oai-msg-body">' + esc(m.content || '') + '</div></div>').join('');
    let scopeChips = '<button class="chip ' + (detail.scope !== 'private' ? 'ok' : 'outline') + '" type="button" data-action="oai-room-scope" data-name="' + esc(room.name || '') + '" data-scope="public">公共历史 ' + (room.public_count || 0) + ' 条</button>';
    for (const u of users.slice(0, 20)) {
      const active = detail.scope === 'private' && detail.user_id === u.user_id;
      scopeChips += '<button class="chip ' + (active ? 'ok' : 'outline') + '" type="button" data-action="oai-room-scope" data-name="' + esc(room.name || '') + '" data-scope="private" data-uid="' + esc(u.user_id) + '">' + esc(u.user_id) + ' · ' + u.count + ' 条</button>';
    }
    if (users.length > 20) scopeChips += '<span class="hint">另有 ' + (users.length - 20) + ' 位私聊用户未列出</span>';
    if (!users.length) scopeChips += '<span class="hint">暂无私聊历史</span>';
    const clearScope = detail.scope === 'private' ? 'private' : 'public';
    return '<div class="section-head"><h2>' + esc(room.name || '房间') + '</h2><span>' + esc(oaiRoomScopeName(room, detail)) + '</span></div>' +
      '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">' + esc(room.name || '') + '</div><div class="hint">' + esc(room.description || '无描述') + ' · 模型 ' + esc(room.model || '—') + ' · 工具 ' + esc(oaiToolLabel(room.tools)) + ' · 思考 ' + esc(room.thinking || '跟随默认') + '</div></div>' +
      '<div class="card-actions" style="margin:0"><button class="mini-btn" data-action="oai-room-back">返回房间列表</button><button class="mini-btn" data-action="oai-room-edit" data-name="' + esc(room.name || '') + '">编辑</button><button class="mini-btn" data-action="oai-room-refresh" data-name="' + esc(room.name || '') + '">刷新</button></div></div>' +
      '<div class="section-head" style="margin-top:10px"><h2>历史范围</h2><span>' + (detail.total || 0) + ' 条</span></div><div class="chip-row">' + scopeChips + '</div>' +
      (detail.truncated ? '<p class="hint-inline">仅显示最近 200 条，共 ' + (detail.total || 0) + ' 条。</p>' : '') +
      '<div class="oai-msg-list">' + (msgRows || '<div class="empty-inline">这个范围还没有对话记录</div>') + '</div>' +
      '<div class="card-actions"><button class="mini-btn danger" data-action="oai-room-clear" data-name="' + esc(room.name || '') + '" data-scope="' + clearScope + '" data-uid="' + esc(detail.user_id || '') + '">清空当前历史</button><button class="mini-btn danger" data-action="oai-room-clear" data-name="' + esc(room.name || '') + '" data-scope="all" data-uid="">清空全部历史</button><button class="mini-btn danger" data-action="oai-room-delete" data-name="' + esc(room.name || '') + '">删除房间</button></div></div>';
  }
  function renderOaiRoomEditor(d) {
    const f = store.oaiRoomEdit || {};
    const thinking = f.thinking || '';
    const tools = f.tools || 'off';
    const thinkingChoices = [['', '跟随默认'], ['off', 'off'], ['minimal', 'minimal'], ['low', 'low'], ['medium', 'medium'], ['high', 'high'], ['xhigh', 'xhigh'], ['max', 'max']];
    const toolChoices = [['off', 'off · 无工具'], ['web', 'web · 联网搜索与读取'], ['full', 'full · 全量']];
    const title = store.oaiRoomOriginal ? ('编辑房间 · ' + store.oaiRoomOriginal) : '新建房间';
    return '<div class="section-head"><h2>' + esc(title) + '</h2><span>名称 1-7 字，保存后立即生效</span></div>' +
      '<div class="card">' +
      '<div class="form-row"><label for="oai-field-name">房间名</label><input class="input" id="oai-field-name" maxlength="7" autocomplete="off" value="' + esc(f.name || '') + '" placeholder="例如 管家大人"></div>' +
      '<div class="form-row"><label for="oai-field-desc">描述</label><input class="input" id="oai-field-desc" maxlength="160" autocomplete="off" value="' + esc(f.description || '') + '" placeholder="显示在房间列表里的一句话"></div>' +
      '<div class="form-row"><label for="oai-field-model">模型</label><input class="input" id="oai-field-model" maxlength="120" autocomplete="off" value="' + esc(f.model || '') + '" placeholder="留空跟随默认：' + esc(d.effective_default_model || d.default_model || '') + '；可写 供应商/模型"></div>' +
      '<div class="form-grid"><div class="form-row"><label for="oai-field-thinking">思考强度</label><select class="input" id="oai-field-thinking">' + thinkingChoices.map(([v, l]) => '<option value="' + esc(v) + '"' + (thinking === v ? ' selected' : '') + '>' + esc(l) + '</option>').join('') + '</select></div>' +
      '<div class="form-row"><label for="oai-field-tools">工具档位</label><select class="input" id="oai-field-tools">' + toolChoices.map(([v, l]) => '<option value="' + esc(v) + '"' + (tools === v ? ' selected' : '') + '>' + esc(l) + '</option>').join('') + '</select></div></div>' +
      '<div class="form-row"><label for="oai-field-prompt">系统提示词</label><textarea class="input" id="oai-field-prompt" rows="7" placeholder="这间房的人格与做事方式">' + esc(f.system_prompt || '') + '</textarea></div>' +
      '<div class="card-actions"><button class="mini-btn primary" data-action="oai-room-save">保存房间</button><button class="mini-btn" data-action="oai-room-cancel">取消</button></div></div>';
  }
  function renderOaiRoomsTab(d) {
    if (store.oaiRoomEdit) return renderOaiRoomEditor(d);
    if (store.oaiRoomLoading) return '<div class="card"><div class="empty-inline">正在读取房间历史…</div></div>';
    if (store.oaiRoomError) return '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">读取失败</div><div class="hint">' + esc(store.oaiRoomError) + '</div></div><button class="mini-btn" data-action="oai-room-back">返回</button></div></div>';
    if (store.oaiRoom) return renderOaiRoomDetail(store.oaiRoom);
    const rooms = d.room_list || [];
    const card = (r) => '<article class="card"><div class="card-row">' + monogram(r.name, r.name) + '<div class="card-main"><h3 class="card-title">' + esc(r.name) + '<span class="chip outline">' + (r.model_custom ? esc(r.model) : '默认模型') + '</span><span class="chip">工具 ' + esc(oaiToolLabel(r.tools)) + '</span>' + (r.thinking ? '<span class="chip">思考 ' + esc(r.thinking) + '</span>' : '') + '</h3>' +
      (r.description ? '<p class="card-sub">' + esc(r.description) + '</p>' : '') +
      '<div class="card-meta"><span class="chip">公共 ' + (r.public_count || 0) + ' 条</span><span class="chip">私聊 ' + ((r.private_users || []).length) + ' 人 · ' + (r.private_total || 0) + ' 条</span><span>最近 ' + esc(cnTime(r.public_last_at || 0)) + '</span></div>' +
      '<div class="card-actions"><button class="mini-btn primary" data-action="oai-room-open" data-name="' + esc(r.name) + '">查看历史</button><button class="mini-btn" data-action="oai-room-edit" data-name="' + esc(r.name) + '">编辑</button></div></div></div></article>';
    const cards = rooms.map(card).join('');
    const empty = '还没有房间；点「新建房间」或在群里发 ##名称 创建。';
    return '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">AI 房间</div><div class="hint">共 ' + rooms.length + ' 间；房间里发「房间名 内容」对话，公共历史与每个私聊用户独立保存</div></div><div class="card-actions" style="margin:0"><button class="mini-btn primary" data-action="oai-room-new">新建房间</button><button class="mini-btn" data-action="oai-refresh">刷新</button></div></div></div>' +
      '<div class="grid" style="margin-top:12px">' + (cards || '<div class="empty">' + empty + '</div>') + '</div>';
  }
  function renderOaiInboxTab(d) {
    const files = d.inbox || [];
    const rows = files.map((f) => '<li class="kv-row"><div class="kv-key">' + esc(f.name) + '</div><div class="kv-val">' + fmtSize(f.size) + ' · ' + esc(cnTime(f.mtime)) + '</div></li>').join('');
    const hint = '房间收到的文件保存在 data/oai/inbox/；共 ' + files.length + ' 个文件';
    const empty = '<div class="empty-inline">收件箱是空的</div>';
    return '<div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">收件箱</div><div class="hint">' + hint + '</div></div><div class="card-actions" style="margin:0"><button class="mini-btn" data-action="oai-refresh">刷新</button><button class="mini-btn danger" data-action="oai-inbox-clear">清理收件箱</button></div></div>' +
      (files.length ? '<ul class="list-plain" style="margin-top:10px">' + rows + '</ul>' : empty) + '</div>';
  }  function renderOai() {
    const d = store.oaiData;
    if (!d) return '<div class="page"><div class="card"><div class="switch-row"><div><div class="label">AI 房间与供应商</div><div class="hint">' + (store.oaiError ? esc(store.oaiError) : '正在读取 OAI 面板…') + '</div></div><button class="mini-btn" data-action="oai-refresh">重试</button></div></div></div>';
    const tab = store.oaiTab || 'providers';
    const rooms = (d.room_list || []).length;
    const inbox = (d.inbox || []).length;
    const tabs = [['providers', '供应商'], ['rooms', '房间 ' + rooms], ['inbox', '收件箱 ' + inbox]];
    const body = tab === 'rooms' ? renderOaiRoomsTab(d) : tab === 'inbox' ? renderOaiInboxTab(d) : renderOaiProvidersTab(d);
    const hint = '默认模型 ' + esc(d.effective_default_model || d.default_model || '—') + ' · ' + rooms + ' 间房 · 收件箱 ' + inbox + ' 个文件；密钥只显示是否已设置、不回显';
    return '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">AI 房间与供应商</div><div class="hint">' + hint + '</div></div></div>' +
      (store.oaiError ? '<div class="notice err">' + esc(store.oaiError) + '</div>' : '') +
      '<nav class="settings-tabs" role="tablist" aria-label="OAI 分区">' + tabs.map(([id, label]) => '<button class="settings-tab" role="tab" aria-selected="' + (tab === id) + '" data-action="oai-tab" data-otab="' + id + '">' + esc(label) + '</button>').join('') + '</nav></div>' +
      '<div style="margin-top:12px">' + body + '</div></div>';
  }
  async function oaiPanelAction(action, params, confirm) {
    const body = { params: params || {} };
    if (confirm) body.confirm = confirm;
    return api('/api/plugins/oai/panel/oai_console/action/' + action, { method: 'POST', body });
  }
  async function loadOaiRoom(name, scope, user_id) {
    store.oaiRoomEdit = null; store.oaiRoomOriginal = '';
    store.oaiRoomLoading = true; store.oaiRoomError = '';
    if (store.tab === 'oai') render(true);
    try {
      const res = await oaiPanelAction('room_detail', { name, scope: scope || 'public', user_id: user_id || '' });
      store.oaiRoom = res.result || null;
    } catch (e) {
      store.oaiRoom = null; store.oaiRoomError = e.message || String(e);
    }
    store.oaiRoomLoading = false;
    if (store.tab === 'oai') render(true);
  }
  async function editOaiRoom(name) {
    setBusy(1);
    try {
      const res = await oaiPanelAction('room_detail', { name, scope: 'public', user_id: '' });
      const room = (res.result && res.result.room) || {};
      store.oaiRoomEdit = { name: room.name || name, description: room.description || '', model: room.model_custom ? (room.model || '') : '', thinking: room.thinking || '', tools: room.tools || 'off', system_prompt: room.system_prompt || '' };
      store.oaiRoomOriginal = room.name || name;
      store.oaiRoom = null; store.oaiRoomLoading = false; store.oaiRoomError = '';
      if (store.tab === 'oai') render(true);
    } catch (e) { toast('读取房间失败：' + (e.message || String(e)), true); }
    finally { setBusy(-1); }
  }
  async function saveOaiRoom() {
    const val = (id) => { const el = document.getElementById(id); return el ? el.value : ''; };
    const params = { original_name: store.oaiRoomOriginal || '', name: val('oai-field-name').trim(), description: val('oai-field-desc').trim(), model: val('oai-field-model').trim(), thinking: val('oai-field-thinking'), tools: val('oai-field-tools'), system_prompt: val('oai-field-prompt') };
    if (!params.name) { toast('请填写房间名', true); const el = document.getElementById('oai-field-name'); if (el) el.focus(); return; }
    setBusy(1);
    try {
      const res = await oaiPanelAction('room_save', params);
      store.oaiRoomEdit = null; store.oaiRoomOriginal = ''; store.oaiRoom = null;
      await loadOai(true);
      if (store.tab === 'oai') render(true);
      toast((res.result && res.result.created) ? '已创建房间 ' + params.name : '已保存房间 ' + params.name);
    } catch (e) { toast('保存失败：' + (e.message || String(e)), true); }
    finally { setBusy(-1); }
  }
  function contentSignature() {
    const d = store.data;
    if (!d) return 'none:' + (store.connError || '');
    const tab = store.tab;
    if (tab === 'installed') {
      const workers = (d.workers || []).filter((w) => w.alive).length;
      const conns = (d.satori && d.satori.connections) || [];
      const online = conns.filter((c) => c.online && c.events_live).length;
      const jc = (d.jobs && d.jobs.counts) || {};
      const plugins = (d.plugins || []).map((p) => [p.id, p.version, p.version_epoch, p.display_name, p.tagline, p.rank, p.section, p.pinned, (p.panels || []).length, (p.config_schema || []).length, p.installed_at, (p.permissions || []).length, (p.features || []).map((f) => [f.id, f.enabled, f.running, f.pid, (f.config_errors || []).join('|')])]);
      return JSON.stringify(['installed', store.query, store.sectionFilter, store.quickFilter, store.sorts && store.sorts.installed, d.host.version, workers, online, conns.length, Number(jc.queued || 0) + Number(jc.running || 0), plugins]);
    }
    if (tab === 'available') {
      const cat = (d.catalog || []).map((e) => [e.id, e.version, e.version_epoch, e.display_name, e.summary, e.tagline, e.size, e.section, e.rank, e.panel_count, (e.permissions || []).length, (e.features || []).length]);
      return JSON.stringify(['available', store.query, store.sectionFilter, store.quickFilter, store.sorts && store.sorts.available, cat, (d.plugins || []).map((p) => [p.id, p.version, p.version_epoch])]);
    }
    if (tab === 'updates') {
      const updates = updateEntries().filter(({ entry, pkg }) => matchesText(pluginSearchText(pkg) + (entry.summary || ''), store.query)).map(({ entry, pkg }) => [pkg.id, pkg.version, pkg.pinned, entry.version, entry.summary, entry.size, (entry.permissions || []).length]);
      return JSON.stringify(['updates', store.query, d.update || {}, updates, (d.catalog || []).length]);
    }
    if (tab === 'jobs') {
      const jobs = (store.jobs || []).map((j) => [j.id, j.status, j.feature, j.kind, j.created_at, j.started_at, j.finished_at, j.attempts, j.max_attempts, j.error || '', j.op_key || '']);
      return JSON.stringify(['jobs', store.jobsFilter, store.jobsError, store.jobsSummary && store.jobsSummary.counts, jobs]);
    }
    if (tab === 'recovery') {
      const doc = store.doctor || d.doctor || {};
      const sig = ['recovery', d.host.version, doc.ok, doc.platform || {}, (d.satori && d.satori.connections) || [], (d.workers || []).map((w) => [w.feature, w.version, w.pid, w.alive, w.inflight]), d.worker_errors || [], store.receipts, store.failedReceipts, store.failedDismissed, store.receiptsError, store.failedError, store.tasksError, store.tasks, store.lastReconcile, d.receipts_summary];
      return JSON.stringify(sig);
    }
    if (tab === 'config') {
      const ps = (d.plugins || []).map((p) => [p.id, p.version, p.display_name, p.rank, p.section, (p.features || []).map((f) => [f.id, f.enabled, f.config_errors || []]), (p.panels || []).length, (p.config_schema || []).length]);
      return JSON.stringify(['config', store.query, store.sectionFilter, store.quickFilter, store.sorts && store.sorts.config, ps]);
    }
    if (tab === 'logs') return JSON.stringify(['logs', store.logsError, (store.logsData && store.logsData.files) || []]);
    return JSON.stringify([tab]);
  }
  function renderConnectionIssue() {
    const unauthorized = !!store.connUnauthorized || /unauthorized/i.test(store.connError || '');
    const title = unauthorized ? '需要控制台访问口令' : '暂时无法连接宿主';
    const body = unauthorized
      ? '控制台只监听本机回环地址。请在 Termux 执行 acumen console（或打开 state/console-url.txt 里的完整地址）；首次打开后会自动记住登录。'
      : '无法读取宿主状态。宿主可能正在重启或暂时繁忙，页面会自动重试，也可以点下方按钮立即重试。';
    const html = '<div class="page"><div class="card"><div class="switch-row" style="padding-top:0"><div><div class="label">' + title + '</div><div class="hint">' + body + '</div>' + (store.connError && !unauthorized ? '<div class="hint">最近错误：' + esc(store.connError) + '</div>' : '') + '</div></div><div class="card-actions"><button class="tonal-btn primary" data-action="retry-connection">重新连接</button></div></div></div>';
    const content = $('#content');
    const key = 'issue:' + (store.connError || '');
    if (content && store.lastSig !== key) { store.lastSig = key; content.innerHTML = html; }
    const row = document.querySelector('.search-row'); if (row) row.hidden = true;
  }
  function updateNavActive() {
    document.querySelectorAll('.nav-item').forEach((b) => {
      const active = b.dataset.tab === store.tab;
      setCls(b, 'active', active);
      if (active) { if (b.getAttribute('aria-current') !== 'page') b.setAttribute('aria-current', 'page'); } else if (b.hasAttribute('aria-current')) b.removeAttribute('aria-current');
    });
    updateDrawerActive();
  }
  function updateVolatile() {
    const d = store.data; if (!d) return;
    if (store.tab !== 'recovery') return;
    const hint = $('#rec-host-hint');
    if (hint) setText(hint, 'PID ' + d.host.pid + ' · 已运行 ' + fmtUptime(d.host.uptime_seconds) + ' · ' + (d.host.dev ? '开发实例' : '生产实例'));
    const dp = d.dispatch || {}; const q = dp.queue_ms || {}; const h = dp.handler_ms || {}; const r = dp.route_ms || {};
    setText($('#rec-q'), (q.p95 ?? '—') + ' ms');
    setText($('#rec-r'), (r.p95 ?? '—') + ' ms');
    setText($('#rec-h'), (h.p95 ?? '—') + ' ms');
    setText($('#rec-jobs'), String(dp.jobs_done_total || 0));
    setText($('#rec-od'), String(dp.observe_dropped_total || 0));
    setText($('#rec-of'), String(dp.observe_flush_timeout_total || 0));
    const panel = $('#log-panel');
    if (panel) {
      const text = (d.logs || []).slice(-80).join(String.fromCharCode(10)) || '暂无日志';
      if (panel.textContent !== text) {
        const atBottom = panel.scrollHeight - panel.scrollTop - panel.clientHeight < 24;
        const top = panel.scrollTop;
        panel.textContent = text;
        panel.scrollTop = atBottom ? panel.scrollHeight : top;
      }
    }
  }
  async function enterTab(tab) {
    if (!TAB_IDS.includes(tab)) return;
    store.tab = tab;
    closeDrawer(false);
    if (tab !== 'logs') closeLogStream();
    updateDrawerActive();
    render(true);
    try {
      if (tab === 'recovery') { await loadRecoveryData(); if (store.tab === tab) render(true); }
      else if (tab === 'jobs') { await loadJobsData(); if (store.tab === tab) render(true); }
      else if (tab === 'settings') await loadSettings();
      else if (tab === 'logs') { await loadLogs(); if (store.logFollow) openLogStream(); }
      else if (tab === 'audit') await loadAudit();
      else if (tab === 'migrate') await loadMigrate(false);
      else if (tab === 'backups') await loadBackups();
      else if (tab === 'ambient') await loadAmbient(false);
      else if (tab === 'oai') await loadOai(false);
    } catch (e) { toast(e.message || String(e), true); }
  }

  function render(force = false, opts = {}) {
    const content = $('#content');
    if (!store.data) { renderConnectionIssue(); return false; }
    const sig = contentSignature();
    if (!force && sig === store.lastSig && store.lastTab === store.tab) { updateVolatile(); return false; }
    const tabChanged = store.lastTab !== store.tab;
    const sameTab = !tabChanged && !!store.lastSig && !store.lastSig.startsWith('issue:') && !store.lastSig.startsWith('none:');
    const scrollY = sameTab ? window.scrollY : 0;
    const active = document.activeElement;
    let focusSel = null;
    if (sameTab && active && content.contains(active)) {
      if (active.id) focusSel = '#' + CSS.escape(active.id);
      else if (active.dataset && active.dataset.action && active.dataset.id) focusSel = '[data-action="' + active.dataset.action + '"][data-id="' + CSS.escape(active.dataset.id) + '"]';
    }
    const html = store.tab === 'installed' ? renderInstalled() : store.tab === 'available' ? renderAvailable() : store.tab === 'updates' ? renderUpdates() : store.tab === 'jobs' ? renderJobs() : store.tab === 'recovery' ? renderRecovery() : store.tab === 'config' ? renderConfig() : store.tab === 'settings' ? renderSettings() : store.tab === 'logs' ? renderLogs() : store.tab === 'audit' ? renderAudit() : store.tab === 'migrate' ? renderMigrate() : store.tab === 'backups' ? renderBackups() : store.tab === 'ambient' ? renderAmbient() : store.tab === 'oai' ? renderOai() : renderRecovery();
    content.classList.remove('quiet');
    content.innerHTML = html;
    const pageEl = content.querySelector('.page');
    const animate = (tabChanged || opts.enter) && !window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (pageEl && animate) { pageEl.classList.remove('enter'); void pageEl.offsetWidth; pageEl.classList.add('enter'); const marked = pageEl; setTimeout(() => { if (marked.isConnected) marked.classList.remove('enter'); }, 520); }
    if (store.tab === 'logs') { const box = $('#log-entries'); if (box) { box.dataset.filterKey = logFilterKey(); box.dataset.total = String(filteredLogs().length); box.dataset.count = String(Math.min(800, filteredLogs().length)); if (store.logFollow) box.scrollTop = box.scrollHeight; } }
    store.lastSig = sig; store.lastTab = store.tab; store.renderCount += 1;
    updateNavActive();
    renderDrawerFoot();
    if (store.tab === 'recovery') updateVolatile();
    const searchRow = document.querySelector('.search-row');
    if (searchRow) searchRow.hidden = ['settings', 'logs', 'audit', 'migrate', 'backups', 'ambient', 'oai'].includes(store.tab);
    const searchInput = $('#search');
    if (searchInput) {
      const ph = store.tab === 'config' ? '搜索插件、配置键或说明' : '搜索功能、指令、关键词';
      if (searchInput.placeholder !== ph) searchInput.placeholder = ph;
    }
    if (sameTab && scrollY && Math.abs(window.scrollY - scrollY) > 1) window.scrollTo(0, scrollY);
    if (focusSel) { const el = content.querySelector(focusSel); if (el) { try { el.focus({ preventScroll: true }); } catch {} } }
    return true;
  }
  function renderIfChanged() {
    if (['settings', 'logs', 'audit', 'migrate', 'backups', 'ambient', 'oai'].includes(store.tab)) return false;
    return render(false);
  }

  const GALLERY_PLUGINS = { welcome: 'welcome' };
  const gallerySupported = (id) => Object.prototype.hasOwnProperty.call(GALLERY_PLUGINS, id);
  function galleryDraft() {
    const s = store.sheet;
    if (!s || s.type !== 'plugin') return null;
    const draft = store.drafts[s.id] && store.drafts[s.id][s.id];
    return draft || null;
  }
  function galleryImages(draft) {
    const join = draft && draft.join && typeof draft.join === 'object' && !Array.isArray(draft.join) ? draft.join : {};
    return Array.isArray(join.images) ? join.images.map((x) => String(x)) : [];
  }
  function setGalleryImages(draft, images) {
    if (!draft.join || typeof draft.join !== 'object' || Array.isArray(draft.join)) draft.join = {};
    draft.join.images = images;
    if (store.sheet) {
      const key = store.sheet.id + ':' + store.sheet.id + ':join';
      if (store.fieldErrors && store.fieldErrors[key]) delete store.fieldErrors[key];
    }
  }
  function gallerySrc(plugin, item, width) {
    const text = String(item || '').trim();
    if (/^https?:\/\//i.test(text) || /^data:image\//i.test(text)) return text;
    if (!text || text.startsWith('/') || text.startsWith('~') || text.includes('\\')) return '';
    const q = [];
    if (token) q.push('t=' + encodeURIComponent(token));
    if (width) q.push('w=' + width);
    return '/api/plugins/' + encodeURIComponent(plugin) + '/asset/' + encodeURIComponent(text) + (q.length ? '?' + q.join('&') : '');
  }
  function galleryName(item) {
    const text = String(item || '').trim();
    if (/^https?:\/\//i.test(text)) {
      try { const u = new URL(text); const last = u.pathname.split('/').filter(Boolean).pop(); return u.hostname + (last ? ' · ' + last : ''); } catch { return text; }
    }
    return text.split(/[\\/]/).pop() || text;
  }
  function galleryTile(plugin, item, index, total, mode) {
    const src = gallerySrc(plugin, item, 480);
    const name = galleryName(item);
    const label = mode === 'library' ? ('加入图库图片 ' + name) : ('查看第 ' + (index + 1) + ' 张配图');
    return '<li class="photo-tile">' +
      '<button class="photo-open" type="button" data-action="' + (mode === 'library' ? 'gallery-pick' : 'photo-open') + '" data-plugin="' + esc(plugin) + '" data-index="' + index + '"' + (mode === 'library' ? ' data-name="' + esc(String(item)) + '"' : '') + ' aria-label="' + esc(label) + '">' +
      (src ? '<img src="' + esc(src) + '" alt="" loading="lazy" decoding="async" referrerpolicy="no-referrer">' : '<span class="photo-void" aria-hidden="true">图</span>') +
      (mode === 'library' ? '<span class="photo-add" aria-hidden="true">＋</span>' : '') +
      '</button>' +
      (mode === 'library' ? '' : '<button class="photo-remove" type="button" data-action="photo-remove" data-plugin="' + esc(plugin) + '" data-index="' + index + '" aria-label="移除第 ' + (index + 1) + ' 张配图"><svg class="ico ico-sm" aria-hidden="true"><use href="#i-close"/></svg></button>') +
      '<span class="photo-name" title="' + esc(name) + '">' + esc(name) + '</span></li>';
  }
  function renderWelcomeGallery(pkgId, feature, draft) {
    const images = galleryImages(draft);
    const g = store.gallery[pkgId] || { loading: true, assets: [], error: '' };
    const assets = Array.isArray(g.assets) ? g.assets : [];
    const others = assets.filter((a) => !images.includes(a.name));
    const busy = store.galleryBusy === pkgId;
    const progress = busy && store.galleryProgress ? store.galleryProgress : '';
    let html = '<section class="gallery-field" data-gallery="' + esc(pkgId) + '" data-feature="' + esc(feature) + '" aria-label="入群欢迎配图">';
    html += '<div class="gallery-top"><div><div class="gallery-title">入群欢迎配图 <span class="picker-count">' + (images.length ? images.length + ' 张' : '未设置') + '</span></div>';
    html += '<div class="hint">图片存在 data/' + esc(GALLERY_PLUGINS[pkgId] || pkgId) + '/，配置里只写文件名；上传会自动缩小并去重，也支持图片直链。</div></div>';
    html += '<div class="gallery-actions"><button class="tonal-btn" type="button" data-action="gallery-upload" data-plugin="' + esc(pkgId) + '"' + (busy ? ' disabled' : '') + '>' + (busy ? '处理中…' : '从相册选择') + '</button>';
    html += '<button class="tonal-btn outline" type="button" data-action="gallery-link" data-plugin="' + esc(pkgId) + '">粘贴链接</button>';
    html += '<input class="gallery-file" type="file" data-plugin="' + esc(pkgId) + '" accept="image/*" multiple hidden aria-hidden="true" tabindex="-1"></div></div>';
    html += '<div class="gallery-link-row" hidden><input class="input mono" data-gallery-link-input type="url" inputmode="url" autocomplete="off" placeholder="https://… 图片直链" aria-label="图片直链"><button class="tonal-btn" type="button" data-action="gallery-link-add" data-plugin="' + esc(pkgId) + '">添加</button></div>';
    if (progress) html += '<div class="gallery-progress" role="status" aria-live="polite">' + esc(progress) + '</div>';
    if (images.length) html += '<ul class="photo-grid" aria-label="已配置的欢迎配图">' + images.map((item, i) => galleryTile(pkgId, item, i, images.length, 'selected')).join('') + '</ul>';
    else html += '<div class="photos-empty"><span class="photos-empty-glyph" aria-hidden="true">图</span><span>还没有配图。</span><span class="field-hint">从相册选一张，或粘贴图片直链；不发图时欢迎语照常生效。</span></div>';
    if (others.length) html += '<details class="gallery-library"><summary>本机图库还有 ' + others.length + ' 张可选</summary><ul class="photo-grid">' + others.map((a) => galleryTile(pkgId, a.name, 0, others.length, 'library')).join('') + '</ul></details>';
    else if (g.loading) html += '<div class="gallery-library-note">正在读取本机图库…</div>';
    else if (g.error) html += '<div class="gallery-library-note err">读取本机图库失败：' + esc(g.error) + '</div>';
    html += '</section>';
    return html;
  }
  async function loadGallery(plugin) {
    if (!gallerySupported(plugin)) return;
    const prev = store.gallery[plugin];
    store.gallery[plugin] = { loading: true, assets: prev && prev.assets ? prev.assets : [], error: '' };
    try {
      const res = await api('/api/plugins/' + encodeURIComponent(plugin) + '/gallery');
      store.gallery[plugin] = { loading: false, assets: Array.isArray(res.assets) ? res.assets : [], error: '' };
    } catch (e) {
      store.gallery[plugin] = { loading: false, assets: prev && prev.assets ? prev.assets : [], error: e.message || String(e) };
    }
    const s = store.sheet;
    if (s && s.type === 'plugin' && s.id === plugin) {
      const active = document.activeElement;
      const body = $('#sheet-body');
      if (active && body && body.contains(active) && /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName)) return;
      renderSheetPreserve();
    }
  }
  function renderSheetPreserve() {
    const body = $('#sheet-body');
    const top = body ? body.scrollTop : 0;
    renderSheet();
    const next = $('#sheet-body');
    if (next) next.scrollTop = top;
  }
  function galleryAdd(plugin, names) {
    const draft = galleryDraft();
    if (!draft) return [];
    const images = galleryImages(draft);
    const added = [];
    for (const raw of names) {
      const name = String(raw || '').trim();
      if (name && !images.includes(name)) { images.push(name); added.push(name); }
    }
    if (added.length) setGalleryImages(draft, images);
    return added;
  }
  async function uploadGalleryFiles(plugin, files) {
    if (!files || !files.length || store.galleryBusy) return;
    const list = Array.from(files).filter((f) => !f.type || f.type.startsWith('image/') || /\.(png|jpe?g|webp|gif)$/i.test(f.name || ''));
    if (!list.length) { toast('只认得图片文件', true); return; }
    store.galleryBusy = plugin; store.galleryProgress = '';
    renderSheetPreserve();
    const added = []; const fails = []; let dup = 0;
    try {
      for (let i = 0; i < list.length; i++) {
        const file = list[i];
        store.galleryProgress = list.length > 1 ? ('正在上传 ' + (i + 1) + ' / ' + list.length + '：' + (file.name || '图片')) : ('正在上传：' + (file.name || '图片'));
        renderSheetPreserve();
        try {
          const res = await api('/api/plugins/' + encodeURIComponent(plugin) + '/asset?name=' + encodeURIComponent(file.name || 'image'), { method: 'POST', raw: true, body: file, contentType: file.type || 'application/octet-stream' });
          if (res && res.name) { const fresh = galleryAdd(plugin, [res.name]); if (fresh.length) added.push(res.name); else dup += 1; renderSheetPreserve(); }
        } catch (e) { fails.push((file.name || '图片') + '：' + (e.message || String(e)).slice(0, 80)); }
      }
    } finally {
      store.galleryBusy = ''; store.galleryProgress = '';
    }
    await loadGallery(plugin);
    if (fails.length) toast('有 ' + fails.length + ' 张没传上去：' + fails[0], true);
    else if (added.length) toast('已加入 ' + added.length + ' 张欢迎配图' + (dup ? '（' + dup + ' 张已在列表里）' : '') + '，保存后生效');
    else toast('这几张已经在列表里了');
  }
  function addGalleryLink(plugin) {
    const root = document.querySelector('.gallery-field[data-gallery="' + plugin + '"]');
    const input = root && root.querySelector('[data-gallery-link-input]');
    const text = input ? input.value.trim() : '';
    if (!/^https?:\/\/\S+$/i.test(text)) { toast('请填写 http(s) 开头的图片直链', true); if (input) input.focus(); return; }
    const added = galleryAdd(plugin, [text]);
    renderSheetPreserve();
    if (!added.length) toast('这张图片已经在列表里了');
    else toast('已添加图片链接，保存后生效');
  }
  function galleryDraftAction(el) {
    const plugin = el.dataset.plugin;
    const draft = galleryDraft();
    if (!draft || !plugin) return null;
    return { plugin, draft, images: galleryImages(draft) };
  }
  function pickGalleryAsset(el) {
    const info = galleryDraftAction(el);
    if (!info) return;
    const added = galleryAdd(info.plugin, [el.dataset.name || '']);
    renderSheetPreserve();
    toast(added.length ? '已加入图库图片，保存后生效' : '这张已经在列表里了');
  }
  function removeGalleryImage(el) {
    const info = galleryDraftAction(el);
    if (!info) return;
    const index = Number(el.dataset.index);
    if (!Number.isInteger(index) || index < 0 || index >= info.images.length) return;
    info.images.splice(index, 1);
    setGalleryImages(info.draft, info.images);
    renderSheetPreserve();
    toast('已移除，保存后生效');
  }
  function openGalleryPhoto(el) {
    const plugin = el.dataset.plugin;
    const index = Number(el.dataset.index);
    const draft = galleryDraft();
    const images = galleryImages(draft);
    const item = images[index];
    if (!item) return;
    const box = $('#photo-lightbox'), img = $('#photo-lightbox-img'), cap = $('#photo-lightbox-caption');
    if (!box || !img) return;
    const src = gallerySrc(plugin, item, 0);
    img.alt = '配图 ' + (index + 1) + ' / ' + images.length;
    if (src) { img.src = src; img.hidden = false; } else { img.removeAttribute('src'); img.hidden = true; }
    if (cap) cap.textContent = '配图 ' + (index + 1) + ' / ' + images.length + (galleryName(item) ? ' · ' + galleryName(item) : '');
    box.hidden = false;
    store.photoReturn = el;
    const closeBtn = $('#photo-lightbox-close'); if (closeBtn) { try { closeBtn.focus({ preventScroll: true }); } catch {} }
  }
  function closePhotoLightbox() {
    const box = $('#photo-lightbox'); if (!box || box.hidden) return;
    box.hidden = true; const img = $('#photo-lightbox-img'); if (img) img.removeAttribute('src');
    const back = store.photoReturn; store.photoReturn = null;
    if (back && typeof back.focus === 'function' && document.contains(back)) { try { back.focus({ preventScroll: true }); } catch {} }
  }

  function fieldError(pkgId, feature, key) { return (store.fieldErrors && store.fieldErrors[pkgId + ':' + feature + ':' + key]) || ''; }
  function renderField(pkgId, feature, field, value, origValue) {
    const err = fieldError(pkgId, feature, field.key);
    const id = 'f-' + feature + '-' + field.key;
    const v = value === undefined ? field.default : value;
    const orig = origValue === undefined ? field.default : origValue;
    const dirty = JSON.stringify(v) !== JSON.stringify(orig);
    let control = '';
    if (field.kind === 'bool') {
      control = '<label class="switch"><input type="checkbox" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="bool" ' + (v ? 'checked' : '') + ' aria-label="' + esc(field.label || field.key) + '"><span class="track"></span><span class="thumb"></span></label>';
    } else if (field.kind === 'int' || field.kind === 'float') {
      const range = 'placeholder="' + (field.min !== undefined && field.min !== null ? field.min : '') + (field.max !== undefined && field.max !== null ? ' – ' + field.max : '') + '"';
      control = '<input class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" type="number" step="' + (field.kind === 'float' ? 'any' : '1') + '" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="' + esc(field.kind) + '" value="' + esc(v ?? '') + '" ' + range + '>';
    } else if (field.kind === 'secret') {
      const isEmpty = v === '' || v === undefined || v === null;
      const isSet = v === '********' || (orig !== undefined && orig === '********');
      const newValue = !isEmpty && v !== '********';
      const placeholder = newValue ? '已输入新值（保存后生效）' : (isEmpty && isSet ? '将清空（保存后生效）' : (isSet ? '••••••••（已设置，留空保持不变）' : '未设置'));
      control = '<input class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" type="password" autocomplete="new-password" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="secret" value="" placeholder="' + placeholder + '">' +
        (isSet ? '<button class="mini-btn" type="button" data-action="clear-secret" data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '">清除' + (isEmpty ? '（已标记）' : '已保存值') + '</button>' : '');
    } else if (field.kind === 'enum') {
      const choices = field.choices || [];
      control = '<select class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="enum">' + choices.map((c) => '<option value="' + esc(c) + '" ' + (String(v) === String(c) ? 'selected' : '') + '>' + esc(c) + '</option>').join('') + '</select>';
    } else if (field.kind === 'list' || field.kind === 'table') {
      const text = typeof v === 'string' ? v : JSON.stringify(v ?? (field.kind === 'list' ? [] : {}), null, 2);
      control = '<textarea class="input mono' + (err ? ' error' : '') + '" id="' + esc(id) + '" rows="' + (field.kind === 'table' ? '4' : '3') + '" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="' + esc(field.kind) + '">' + esc(text) + '</textarea><div class="list-hint">' + (field.kind === 'list' ? 'JSON 数组，例如 ["值1", "值2"]' : 'JSON 对象/表，例如 {"键": "值"}') + '</div>';
    } else if (field.kind === 'text') {
      control = '<textarea class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" rows="3" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="text">' + esc(v ?? '') + '</textarea>';
    } else {
      control = '<input class="input' + (err ? ' error' : '') + '" id="' + esc(id) + '" type="text" data-config data-feature="' + esc(feature) + '" data-key="' + esc(field.key) + '" data-kind="string" value="' + esc(v ?? '') + '">';
    }
    const dirtyMark = dirty ? '<span class="field-dirty-mark">已修改</span>' : '';
    const desc = (field.description ? '<div class="desc">' + esc(field.description) + '</div>' : '') + (err ? '<div class="field-error" role="alert">' + esc(err) + '</div>' : '');
    const label = '<label for="' + esc(id) + '">' + esc(field.label || field.key) + (field.required ? ' *' : '') + dirtyMark + '</label>';
    if (field.kind === 'bool') {
      return '<div class="switch-row"><div><div class="label">' + esc(field.label || field.key) + (field.required ? ' *' : '') + dirtyMark + '</div>' + (field.description ? '<div class="hint">' + esc(field.description) + '</div>' : '') + (err ? '<div class="field-error">' + esc(err) + '</div>' : '') + '</div>' + control + '</div>';
    }
    return '<div class="field">' + label + control + desc + '</div>';
  }
  function renderPluginSheet(pkg) {
    const drafts = store.drafts[pkg.id] || {};
    const entries = (store.data.catalog || []).filter((e) => e.id === pkg.id);
    const update = entries.length && newerEntry(entries[0], pkg) ? entries[0] : null;
    let html = '<div class="detail-actions">';
    for (const f of pkg.features || []) {
      html += '<label class="tonal-btn outline" style="gap:8px"><span>' + (f.enabled ? '已启用' : '已停用') + '</span><span class="switch"><input type="checkbox" data-action="toggle-feature" data-feature="' + esc(f.id) + '" ' + (f.enabled ? 'checked' : '') + ' aria-label="启用 ' + esc(f.id) + '"><span class="track"></span><span class="thumb"></span></span></label>';
    }
    html += '<button class="tonal-btn" data-action="lock-plugin" data-id="' + esc(pkg.id) + '" data-pinned="' + (pkg.pinned ? '0' : '1') + '">' + (pkg.pinned ? '解除锁版' : '锁定版本') + '</button>';
    if (update) html += '<button class="tonal-btn primary" data-action="update-one" data-id="' + esc(pkg.id) + '">更新到 v' + esc(update.version) + '</button>';
    if ((pkg.previous_versions || []).length) html += '<button class="tonal-btn" data-action="rollback-plugin" data-id="' + esc(pkg.id) + '">回退到 v' + esc(pkg.previous_versions[pkg.previous_versions.length - 1]) + '</button>';
    html += '<button class="tonal-btn danger" data-action="remove-plugin" data-id="' + esc(pkg.id) + '">卸载</button>';
    html += '</div>';
    const schema = pkg.config_schema || [];
    for (const f of pkg.features || []) {
      const draft = drafts[f.id] || {};
      const orig = f.config || {};
      const dirty = JSON.stringify(draft) !== JSON.stringify(orig);
      const normal = schema.filter((field) => !field.advanced);
      const advanced = schema.filter((field) => field.advanced);
      const known = new Set(schema.map((field) => field.key));
      const extraKeys = Object.keys(draft).filter((k) => !known.has(k));
      html += '<div id="feature-' + esc(f.id) + '" class="switch-row"><div><div class="label">' + esc(pkg.display_name) + (pkg.features.length > 1 ? ' · ' + esc(f.id) : '') + (dirty ? '<span class="field-dirty-mark">有未保存修改</span>' : '') + '</div><div class="hint">' + (f.running ? '运行中 pid ' + esc(f.pid) : '按需待命（收到工作后启动，空闲自动回收）') + (f.config_errors && f.config_errors.length ? ' · 配置错误：' + esc(f.config_errors.join('; ')) : '') + '</div></div></div>';
      if ((f.config_errors || []).length) html += '<div class="notice err">' + esc(f.config_errors.join('; ')) + '</div>';
      if (pkg.id === 'welcome') html += renderWelcomeGallery(pkg.id, f.id, draft);
      if (schema.length) {
        html += '<div id="plugin-config-' + esc(f.id) + '">';
        html += '<div class="sheet-section-title"><span>配置字段</span><span>' + schema.length + ' 项' + (advanced.length ? ' · 高级 ' + advanced.length : '') + ' · 留空密钥保持不变</span></div>';
        html += '<div data-feature-form="' + esc(f.id) + '">' + normal.map((field) => renderField(pkg.id, f.id, field, draft[field.key], orig[field.key])).join('') + '</div>';
        if (advanced.length) {
          html += '<details class="adv-fields"><summary>高级设置 · ' + advanced.length + ' 项（来自 1.x 全量配置与兼容键）</summary><div data-feature-form-advanced="' + esc(f.id) + '">' + advanced.map((field) => renderField(pkg.id, f.id, field, draft[field.key], orig[field.key])).join('') + '</div></details>';
        }
        if (extraKeys.length) {
          html += '<details class="extra-fields"><summary>未建模配置键（保留） · ' + extraKeys.length + ' 项</summary><p class="hint-inline">这些键不在当前表单模型内，按原样保留；以 JSON 值编辑，保存时一起写回。</p>' +
            extraKeys.map((key) => '<div class="form-row"><label for="extra-' + esc(f.id) + '-' + esc(key) + '">' + esc(key) + ' <span class="list-hint">JSON 值</span></label><textarea class="input mono' + (fieldError(pkg.id, f.id, key) ? ' error' : '') + '" id="extra-' + esc(f.id) + '-' + esc(key) + '" rows="2" data-extra data-feature="' + esc(f.id) + '" data-extra-key="' + esc(key) + '">' + esc(pretty(draft[key])) + '</textarea>' + (fieldError(pkg.id, f.id, key) ? '<div class="field-error">' + esc(fieldError(pkg.id, f.id, key)) + '</div>' : '') + '</div>').join('') + '</details>';
        }
        html += '</div>';
        html += '<div class="form-actions"><button class="tonal-btn primary" data-action="save-config" data-feature="' + esc(f.id) + '">保存 ' + esc(schema.length) + ' 项配置</button><button class="tonal-btn outline" data-action="reload-config" data-feature="' + esc(f.id) + '">撤销修改</button><button class="tonal-btn outline" data-action="reset-config" data-feature="' + esc(f.id) + '">恢复默认字段</button><button class="tonal-btn outline" data-action="go-backups">配置备份</button></div>';
      }
      html += '<div class="divider"></div>';
    }
    html += '<div class="card-meta">' + (pkg.permissions || []).map((p) => '<span class="chip">' + esc(p) + '</span>').join('') + '<span class="chip outline">' + esc(pkg.source || '') + ' · ' + fmtSize(pkg.size) + '</span></div>';
    if ((pkg.requires || []).length) {
      html += '<details class="sheet-more"><summary>依赖 · ' + pkg.requires.length + ' 项</summary><ul class="list-plain">' + pkg.requires.map((r) => '<li><b>' + esc(r.id) + '</b> ' + esc(r.version || '*') + (r.optional ? ' · 可选，缺失时：' + esc(r.fallback || '降级') : ' · 必需') + '</li>').join('') + '</ul></details>';
    }
    if ((pkg.commands || []).length) {
      html += '<details class="sheet-more"><summary>指令 · ' + pkg.commands.length + ' 项</summary><ul class="list-plain">' + pkg.commands.map((c) => '<li class="cmd"><code>' + esc(((store.data.host.prefixes || ['/'])[0] || '') + c.name) + (c.args ? ' ' + esc(c.args) : '') + '</code><span>' + esc(c.note || '') + '</span></li>').join('') + '</ul></details>';
    }
    if (pkg.help_text) html += '<details class="sheet-more"><summary>说明</summary><p class="card-sub" style="white-space:pre-wrap">' + esc(pkg.help_text) + '</p></details>';
    if ((pkg.panels || []).length) {
      html += '<div class="section-head"><h2>业务专页</h2><span>' + pkg.panels.length + ' 个</span></div><div class="grid">' + pkg.panels.map((panel) =>
        '<article class="card"><div class="card-row"><div class="card-main"><h3 class="card-title">' + esc(panel.title || panel.id) + '<span class="chip outline">' + esc(panel.kind || 'declarative') + '</span></h3>' +
        (panel.description ? '<p class="card-sub">' + esc(panel.description) + '</p>' : '') +
        '<div class="card-actions"><button class="mini-btn primary" data-action="open-panel" data-id="' + esc(pkg.id) + '" data-panel="' + esc(panel.id) + '" aria-label="打开面板 ' + esc(panel.title || panel.id) + '">打开面板</button></div></div></div></article>').join('') + '</div>';
    }
    html += '<div class="divider"></div><p class="hint-inline">卸载会移除插件代码并停用功能；配置与数据默认保留，可随时从「可获取」重新安装。</p>';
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
  function renderDataValue(v) {
    if (v && typeof v === 'object') {
      const preview = Array.isArray(v) ? '[' + v.length + ' 项]' : '{' + Object.keys(v).length + ' 个键}';
      return '<details class="json-fold"><summary>' + esc(preview) + '</summary><pre class="json-pre">' + esc(JSON.stringify(v, null, 2)) + '</pre></details>';
    }
    if (v === null || v === undefined) return '<span class="panel-muted">—</span>';
    if (typeof v === 'boolean') return '<span class="chip ' + (v ? 'ok' : 'outline') + '">' + (v ? '是' : '否') + '</span>';
    return '<span class="panel-val">' + esc(String(v)) + '</span>';
  }
  function renderPanelData(data) {
    if (data === null || data === undefined) return '<div class="empty compact">暂无返回数据</div>';
    if (typeof data === 'object' && !Array.isArray(data)) {
      const entries = Object.entries(data);
      if (!entries.length) return '<div class="empty compact">暂无返回数据</div>';
      return '<div class="kv-list">' + entries.map(([k, v]) => '<div class="kv-row"><div class="kv-key">' + esc(k) + '</div><div class="kv-val">' + renderDataValue(v) + '</div></div>').join('') + '</div>';
    }
    return '<div class="kv-list"><div class="kv-row"><div class="kv-key">data</div><div class="kv-val">' + renderDataValue(data) + '</div></div></div>';
  }
  function renderActionResult(r) {
    if (!r) return '';
    let inner = '';
    if (r.ok) {
      const value = r.value === undefined ? {} : r.value;
      if (value && typeof value === 'object' && !Array.isArray(value) && !Object.keys(value).length) inner = '<span class="panel-muted">无返回内容</span>';
      else inner = renderPanelData(value);
    } else inner = esc(r.message || '未知错误');
    return '<div class="action-result ' + (r.ok ? 'ok' : 'err') + '" role="status" aria-live="polite"><div class="result-head">' + (r.ok ? '动作成功' : '动作失败') + (r.label ? '：' + esc(r.label) : '') + '</div>' + inner + '</div>';
  }
  function renderPanelSheet(s, decl) {
    let html = '<div class="detail-actions"><button class="mini-btn" data-action="panel-back" data-id="' + esc(s.pkgId) + '" aria-label="返回插件详情">‹ 返回插件</button>';
    if (decl && decl.kind !== 'resource') html += '<button class="mini-btn" data-action="panel-reload" aria-label="刷新面板数据">刷新</button>';
    html += '</div>';
    if (decl && decl.description) html += '<p class="card-sub">' + esc(decl.description) + '</p>';
    if (s.actionResult) html += renderActionResult(s.actionResult);
    if (decl && decl.kind === 'resource') {
      const src = '/api/plugins/' + encodeURIComponent(s.pkgId) + '/panel/' + encodeURIComponent(s.panelId) + '/page?t=' + encodeURIComponent(token);
      html += '<iframe class="panel-frame" src="' + esc(src) + '" sandbox="allow-scripts allow-forms" referrerpolicy="no-referrer" loading="lazy" title="' + esc((decl.title || s.panelId) + ' 资源面板') + '"></iframe>';
      html += '<p class="card-sub">资源页在沙盒 iframe 中隔离运行。</p>';
    } else if (s.loading && s.data === null) html += '<div class="empty compact">正在读取面板数据…</div>';
    else if (s.error) html += '<div class="empty compact"><strong>读取面板失败</strong>' + esc(s.error) + '</div>';
    else {
      html += '<div class="section-head"><h2>面板数据</h2><span>' + (s.data && typeof s.data === 'object' ? Object.keys(s.data).length + ' 项' : '') + '</span></div>' + renderPanelData(s.data);
      if (s.data !== null && s.data !== undefined) html += '<details class="json-fold" style="margin-top:8px"><summary>原始 JSON</summary><pre class="json-pre">' + esc(JSON.stringify(s.data, null, 2)) + '</pre></details>';
    }
    const actions = ((decl && decl.actions) || []).filter((a) => String(a.label || '').trim());
    if (actions.length) {
      html += '<div class="section-head"><h2>操作</h2><span>' + actions.length + ' 项</span></div><div class="detail-actions">';
      for (const act of actions) {
        const label = act.label || act.id;
        const cls = act.dangerous ? 'tonal-btn danger' : 'tonal-btn';
        const aria = label + (act.dangerous ? '（危险操作）' : '');
        const mark = act.dangerous ? ' · 危险' : '';
        html += '<button class="' + cls + '" data-action="panel-run" data-panel-action="' + esc(act.id) + '" aria-label="' + esc(aria) + '">' + esc(label) + mark + '</button>';
      }
      html += '</div>';
      const pending = s.pendingAction ? actions.find((a) => a.id === s.pendingAction) : null;
      if (pending) {
        const need = String(pending.confirm || '').trim();
        html += '<div class="confirm-box" role="group" aria-label="确认操作"><div class="label">确认执行：' + esc(pending.label || pending.id) + '</div>';
        if (need) html += '<p class="card-sub">请输入确认文本「<code>' + esc(need) + '</code>」后继续。</p><input class="input" data-panel-confirm-input value="' + esc(s.confirmText || '') + '" aria-label="确认文本" autocomplete="off" placeholder="' + esc(need) + '">';
        else html += '<p class="card-sub">这是危险操作，确认后立即执行。</p>';
        html += '<div class="card-actions"><button class="tonal-btn danger" data-action="panel-confirm" data-panel-action="' + esc(pending.id) + '" aria-label="确认执行 ' + esc(pending.label || pending.id) + '">确认执行</button>';
        html += '<button class="tonal-btn outline" data-action="panel-cancel-confirm" aria-label="取消执行">取消</button></div></div>';
      }
    }
    return html;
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
    } else if (type === 'panel') {
      const s = store.sheet;
      const pkg = store.data ? store.data.plugins.find((x) => x.id === s.pkgId) : null;
      const decl = s.decl || (pkg && (pkg.panels || []).find((x) => x.id === s.panelId)) || null;
      $('#sheet-title').textContent = (decl && decl.title) || s.panelId;
      $('#sheet-sub').textContent = ((pkg && pkg.display_name) || s.pkgId) + ' · 面板';
      $('#sheet-body').innerHTML = renderPanelSheet(s, decl);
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
    const wasOpen = sheet.classList.contains('open');
    if (!wasOpen) store.focusReturn = document.activeElement;
    sheet.hidden = false; scrim.hidden = false;
    sheet.style.transform = '';
    void sheet.offsetHeight;
    sheet.classList.add('open'); scrim.classList.add('show');
    if (!wasOpen) setTimeout(() => {
      if (!sheet.classList.contains('open')) return;
      const first = sheet.querySelector('#sheet-close');
      if (first && !sheet.contains(document.activeElement)) first.focus({ preventScroll: true });
    }, 60);
  }
  function hideSheet() {
    const sheet = $('#sheet'), scrim = $('#scrim');
    sheet.classList.remove('open'); scrim.classList.remove('show');
    store.sheet = null;
    const back = store.focusReturn; store.focusReturn = null;
    setTimeout(() => { if (!sheet.classList.contains('open')) { sheet.hidden = true; scrim.hidden = true; } }, 320);
    if (back && typeof back.focus === 'function' && document.contains(back)) setTimeout(() => { try { back.focus({ preventScroll: true }); scrollTo(0, window.scrollY); } catch {} }, 0);
  }
  function openPlugin(id, focusConfig) {
    const pkg = store.data.plugins.find((p) => p.id === id);
    if (!pkg) return;
    const drafts = {};
    for (const f of pkg.features || []) drafts[f.id] = JSON.parse(JSON.stringify(f.config || {}));
    store.drafts[id] = drafts;
    store.fieldErrors = {};
    store.sheet = { type: 'plugin', id, focusConfig: !!focusConfig };
    renderSheet(); showSheet();
    if (gallerySupported(id)) loadGallery(id);
    if (focusConfig) {
      const first = pkg.features && pkg.features[0] && $('#plugin-config-' + pkg.features[0].id);
      if (first) setTimeout(() => {
        const body = $('#sheet-body'); if (!body) return;
        const top = first.getBoundingClientRect().top - body.getBoundingClientRect().top + body.scrollTop - 8;
        body.scrollTo({ top: Math.max(0, top), behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
      }, 120);
    }
  }
  function openCatalogDetail(id) {
    store.sheet = { type: 'catalog', id };
    renderSheet(); showSheet();
  }
  function openPanel(pkgId, panelId) {
    const pkg = store.data && store.data.plugins.find((x) => x.id === pkgId);
    if (!pkg) return;
    const decl = (pkg.panels || []).find((x) => x.id === panelId) || null;
    const sheet = { type: 'panel', pkgId, panelId, decl, data: null, loading: true, error: '', resource: (decl && decl.resource) || null, pendingAction: null, confirmText: '', actionResult: null };
    store.sheet = sheet;
    store.panelSeq += 1;
    renderSheet(); showSheet();
    loadPanelData(sheet);
  }
  async function loadPanelData(sheet) {
    const seq = ++store.panelSeq;
    sheet.loading = true; sheet.error = '';
    if (store.sheet === sheet) renderSheet();
    try {
      const res = await api('/api/plugins/' + encodeURIComponent(sheet.pkgId) + '/panel/' + encodeURIComponent(sheet.panelId));
      if (store.sheet !== sheet || seq !== store.panelSeq) return;
      if (res.panel) sheet.decl = res.panel;
      sheet.data = res.data === undefined ? {} : res.data;
      sheet.resource = res.resource || (sheet.decl && sheet.decl.resource) || null;
    } catch (e) {
      if (store.sheet !== sheet || seq !== store.panelSeq) return;
      sheet.error = e.message || String(e);
    }
    sheet.loading = false;
    if (store.sheet === sheet) renderSheet();
  }
  async function runPanelAction(actionId, confirmText) {
    const s = store.sheet;
    if (!s || s.type !== 'panel') return;
    const act = ((s.decl && s.decl.actions) || []).find((a) => a.id === actionId);
    const label = (act && (act.label || act.id)) || actionId;
    setBusy(1);
    s.actionResult = null; s.pendingAction = null; s.confirmText = '';
    renderSheet();
    try {
      const res = await api('/api/plugins/' + encodeURIComponent(s.pkgId) + '/panel/' + encodeURIComponent(s.panelId) + '/action/' + encodeURIComponent(actionId), { method: 'POST', body: { confirm: confirmText || '', params: {} } });
      if (store.sheet !== s) { setBusy(-1); return; }
      s.actionResult = { ok: true, label, value: res.result !== undefined ? res.result : res };
      toast('已执行：' + label);
      await loadPanelData(s);
    } catch (e) {
      if (store.sheet === s) {
        s.actionResult = { ok: false, label, message: e.message || String(e) };
        renderSheet();
      }
      toast('动作失败：' + label, true);
    } finally { setBusy(-1); }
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
  async function refresh(quiet = false, initial = false) {
    try {
      const data = await api('/api/state');
      store.data = data; store.connError = ''; store.connUnauthorized = false; store.booted = true;
      renderTopStatus(); updateBadges(); renderDrawerFoot();
      if (!store.sheet && store.tab === 'recovery') await loadRecoveryData();
      if (!store.sheet && store.tab === 'jobs') await loadJobsData();
      if (!store.sheet) {
        renderIfChanged();
        updateVolatile();
      } else if (store.sheet.type === 'catalog') renderSheet();
      const deepPlugin = params.get('plugin');
      if (!store.deepOpened && deepPlugin && data.plugins.some((p) => p.id === deepPlugin)) {
        store.deepOpened = true;
        openPlugin(deepPlugin);
      }
      return data;
    } catch (e) {
      const raw = String(e.message || String(e));
      const unauth = /unauthorized/i.test(raw) || /HTTP 401/.test(raw);
      const reason = raw.includes('Failed to fetch') ? '无法访问宿主（离线时保留上次内容）' : (unauth ? '口令缺失或已过期' : raw.slice(0, 90));
      store.connError = reason; store.connUnauthorized = unauth;
      const dot = $('#conn-dot'); if (dot) dot.dataset.state = 'error';
      if (quiet) {
        const st = $('#host-status'); if (st) setText(st, '连接中断 · 自动重试中');
        return;
      }
      const st = $('#host-status'); if (st) setText(st, unauth ? '需要访问口令' : '连接失败：' + reason);
      if (!store.data) renderConnectionIssue();
      if (!initial) toast('连接宿主失败：' + reason, true);
      if (!initial) throw e;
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
      if (action === 'settings-tab') { store.settingsTab = el.dataset.stab || 'general'; render(true); }
      else if (action === 'settings-refresh') { await loadSettings(); }
      else if (action === 'reset-settings-form') { buildSettingsForm(); store.settingsBackup = null; render(true); toast('已还原为上次读取的配置'); }
      else if (action === 'save-settings') {
        setBusy(1);
        try {
          const res = await api('/api/settings', { method: 'POST', body: settingsPayload() });
          store.settings = res; store.settingsBackup = res.backup || null; buildSettingsForm();
          const changed = res.changed || [];
          toast(changed.length ? '已保存并热加载：' + changed.join('、') + ((changed.includes('console')) ? '（控制台监听改动重启后生效）' : '') : '没有需要保存的修改');
          await refresh(true); render(true);
        } finally { setBusy(-1); }
      } else if (action === 'theme-set') {
        localStorage.setItem('acumen_theme', el.dataset.theme || 'system'); applyTheme(); if (store.tab === 'settings') render(true);
      } else if (action === 'font-scale') {
        applyFontScale(el.dataset.scale || 'standard'); if (store.tab === 'settings') render(true); toast('字号已切换');
      } else if (action === 'clear-channel') {
        const feat = el.dataset.feature; if (store.settingsForm && store.settingsForm.channels[feat]) { store.settingsForm.channels[feat].white = ''; store.settingsForm.channels[feat].black = ''; render(true); }
      } else if (action === 'reconnect-bots') {
        setBusy(1); try { await api('/api/settings', { method: 'POST', body: { reconnect: true } }); toast('已请求重连全部连接'); await refresh(true); } finally { setBusy(-1); }
      } else if (action === 'add-bot') {
        if (!store.settingsForm) return;
        let n = (store.settingsForm.bots || []).length + 1; let id = 'bot' + n;
        while ((store.settingsForm.bots || []).some((b) => b.id === id)) { n += 1; id = 'bot' + n; }
        store.settingsForm.bots.push({ id, enabled: true, protocol: 'satori', url: '', module: '', token: '', token_set: false, _new: true });
        render(true); toast('已添加新账号，填写后保存');
      } else if (action === 'remove-bot') {
        const idx = Number(el.dataset.idx); if (!store.settingsForm || !store.settingsForm.bots[idx]) return;
        if (!(await confirmDialog({ title: '移除账号？', body: '将移除账号 ' + store.settingsForm.bots[idx].id + '，保存设置后该连接会断开。', confirmLabel: '移除', danger: true }))) return;
        store.settingsForm.bots.splice(idx, 1); render(true);
      } else if (action === 'go-backups') { await enterTab('backups'); }
      else if (action === 'go-migrate') { await enterTab('migrate'); }
      else if (action === 'go-logs') { await enterTab('logs'); }
      else if (action === 'go-settings') { await enterTab('settings'); }
      else if (action === 'section-filter') { store.sectionFilter = el.dataset.section || 'all'; render(true); }
      else if (action === 'quick-filter') { store.quickFilter = el.dataset.quick || 'all'; render(true); }
      else if (action === 'clear-filters') { store.sectionFilter = 'all'; store.quickFilter = 'all'; store.query = ''; const si = $('#search'); if (si) si.value = ''; render(true); }
      else if (action === 'open-plugin-config') { openPlugin(el.dataset.id, true); }
      else if (action === 'logs-refresh') { await loadLogs(false); }
      else if (action === 'logs-copy') {
        const text = filteredLogs().map((e) => '[' + (e.level || 'info') + '] [' + (e.file || '') + '] ' + (e.text || '')).join('\n');
        if (navigator.clipboard) { await navigator.clipboard.writeText(text); toast('已复制 ' + filteredLogs().length + ' 行日志'); } else toast('当前环境不支持剪贴板', true);
      } else if (action === 'logs-export') {
        const text = filteredLogs().map((e) => '[' + (e.level || 'info') + '] [' + (e.file || '') + '] ' + (e.text || '')).join('\n');
        const url = URL.createObjectURL(new Blob([text + '\n'], { type: 'text/plain;charset=utf-8' }));
        const a = document.createElement('a'); a.href = url; a.download = 'acumen-logs-' + new Date().toISOString().replace(/[:.]/g, '-') + '.txt'; a.click();
        setTimeout(() => URL.revokeObjectURL(url), 1000); toast('已导出 ' + filteredLogs().length + ' 行日志');
      } else if (action === 'audit-refresh') { await loadAudit(false); }
      else if (action === 'migrate-refresh') { await loadMigrate(false); }
      else if (action === 'migrate-verify') { await loadMigrate(true); }
      else if (action === 'backups-refresh') { await loadBackups(false); }
      else if (action === 'backup-create') {
        setBusy(1); try { const res = await api('/api/config/backups', { method: 'POST', body: { reason: 'manual' } }); toast('已创建备份 ' + (res.backup || '')); await loadBackups(true); render(true); } finally { setBusy(-1); }
      } else if (action === 'backup-diff') {
        setBusy(1); try { const detail = await api('/api/config/backups/' + encodeURIComponent(el.dataset.id)); store.backupDetail = detail; store.backupDetailError = ''; render(true); }
        catch (err) { store.backupDetailError = err.message || String(err); render(true); } finally { setBusy(-1); }
      } else if (action === 'close-backup-detail') { store.backupDetail = null; store.backupDetailError = ''; render(true); }
      else if (action === 'backup-restore') {
        if (!(await confirmDialog({ title: '恢复备份？', body: '恢复备份 ' + el.dataset.id + '？当前配置会先自动备份，随后热重载配置并重连账号。', confirmLabel: '恢复', danger: true }))) return;
        setBusy(1); try {
          const res = await api('/api/config/backups/' + encodeURIComponent(el.dataset.id) + '/restore', { method: 'POST', body: {} });
          store.backupDetail = null; store.backupDetailError = ''; store.settings = null; store.settingsForm = null;
          toast('已恢复备份 ' + (res.restored || '') + '，当前配置已自动备份');
          await loadBackups(true); await refresh(true); render(true);
        } finally { setBusy(-1); }
      } else if (action === 'cache-clear') {
        setBusy(1); try { const res = await api('/api/cache/clear', { method: 'POST', body: {} }); toast(res.message || '已清理诊断缓存'); } finally { setBusy(-1); }
      } else if (action === 'copy-id') {
        const src = document.getElementById(el.dataset.copyId || ''); const text = src ? src.textContent : '';
        if (navigator.clipboard) { await navigator.clipboard.writeText(text); toast('已复制到剪贴板'); } else toast('当前环境不支持剪贴板', true);
      } else if (action === 'jobs-filter') { store.jobsFilter = el.dataset.filter || 'all'; render(true); }
      else if (action === 'jobs-refresh') { setBusy(1); await loadJobsData(); render(true); setBusy(-1); }
      else if (action === 'job-cancel') { setBusy(1); try { await api('/api/jobs/' + encodeURIComponent(el.dataset.id) + '/cancel', { method: 'POST', body: {} }); toast('任务已取消，过期结果将被丢弃'); await loadJobsData(); await refresh(true); } finally { setBusy(-1); } }
      else if (action === 'job-retry') { setBusy(1); try { await api('/api/jobs/' + encodeURIComponent(el.dataset.id) + '/retry', { method: 'POST', body: {} }); toast('任务已重新排队'); await loadJobsData(); await refresh(true); } finally { setBusy(-1); } }
      else if (action === 'open-plugin') openPlugin(el.dataset.id);
      else if (action === 'open-panel') openPanel(el.dataset.id, el.dataset.panel);
      else if (action === 'gallery-upload') { const root = el.closest('.gallery-field'); const input = root && root.querySelector('.gallery-file'); if (input) input.click(); }
      else if (action === 'gallery-link') { const field = el.closest('.gallery-field'); const row = field && field.querySelector('.gallery-link-row'); if (row) { row.hidden = !row.hidden; const input = row.querySelector('input'); if (!row.hidden && input) input.focus({ preventScroll: true }); } }
      else if (action === 'gallery-link-add') addGalleryLink(el.dataset.plugin);
      else if (action === 'gallery-pick') pickGalleryAsset(el);
      else if (action === 'photo-remove') removeGalleryImage(el);
      else if (action === 'photo-open') openGalleryPhoto(el);
      else if (action === 'panel-back') openPlugin(el.dataset.id);
      else if (action === 'panel-reload') {
        const s = store.sheet;
        if (s && s.type === 'panel') { s.actionResult = null; s.pendingAction = null; s.confirmText = ''; loadPanelData(s); }
      } else if (action === 'panel-run') {
        const s = store.sheet;
        const act = s && s.decl && (s.decl.actions || []).find((a) => a.id === el.dataset.panelAction);
        if (!s || !act) return;
        const needsConfirm = !!act.dangerous || String(act.confirm || '').trim() !== '';
        if (needsConfirm) {
          s.pendingAction = act.id; s.confirmText = ''; s.actionResult = null; renderSheet();
          const inp = $('#sheet-body [data-panel-confirm-input]'); if (inp) inp.focus({ preventScroll: true });
        } else await runPanelAction(act.id, '');
      } else if (action === 'panel-cancel-confirm') {
        const s = store.sheet;
        if (s && s.type === 'panel') { s.pendingAction = null; s.confirmText = ''; renderSheet(); }
      } else if (action === 'panel-confirm') {
        const s = store.sheet;
        const act = s && s.decl && (s.decl.actions || []).find((a) => a.id === el.dataset.panelAction);
        if (!s || !act) return;
        const need = String(act.confirm || '').trim();
        const inp = $('#sheet-body [data-panel-confirm-input]');
        const typed = inp ? inp.value : (s.confirmText || '');
        await runPanelAction(act.id, need ? typed : '');
      } else if (action === 'show-catalog-detail') openCatalogDetail(el.dataset.id);
      else if (action === 'install-from-repo' || action === 'update-one') {
        const entry = (store.data.catalog || []).find((x) => x.id === el.dataset.id);
        const pkg = installedForEntry({ id: el.dataset.id });
        const label = action === 'install-from-repo' && !pkg ? '安装' : '更新';
        const perms = (entry && entry.permissions || []).join('、') || '无';
        const majorNote = pkg && entry && verParts(entry.version)[0] !== verParts(pkg.version)[0] ? '\n注意：跨主版本，数据迁移可能不可逆。' : '';
        const extra = entry && entry.features && entry.features.length > 1 ? '\n联动功能：' + entry.features.join('、') + '（共包同进程）' : '';
        const msg = (pkg ? '把 ' + (pkg.display_name || el.dataset.id) + ' 从 v' + pkg.version + ' 更新到 v' + entry.version : '安装 ' + ((entry && entry.display_name) || el.dataset.id) + ' v' + ((entry && entry.version) || '')) + '？\n权限：' + perms + '\n大小：' + fmtSize(entry && entry.size) + extra + majorNote;
        if (!(await confirmDialog({ title: '确认安装或更新？', body: msg, confirmLabel: label, danger: /跨主版本/.test(msg) }))) return;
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
        if (!(await confirmDialog({ title: '回退版本？', body: '回退到上一个版本？仅在数据模式兼容时允许；回退后插件会立即热加载。', confirmLabel: '回退', danger: true }))) return;
        setBusy(1);
        const res = await api('/api/plugins/' + encodeURIComponent(el.dataset.id) + '/rollback', { method: 'POST', body: {} });
        toast('已回退到 v' + res.outcome.version);
        await refresh(true);
        if (store.sheet) renderSheet();
        setBusy(-1);
      } else if (action === 'remove-plugin') {
        if (!(await confirmDialog({ title: '卸载插件？', body: '将移除插件代码并停用其全部功能；配置与数据默认保留，之后可从「可获取」重新安装。', confirmLabel: '卸载', danger: true }))) return;
        setBusy(1);
        try {
          await api('/api/plugins/' + encodeURIComponent(el.dataset.id) + '/remove', { method: 'POST', body: {} });
          hideSheet();
          toast('已卸载，数据与配置已保留');
          await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'clear-secret') {
        const s = store.sheet; if (!s || s.type !== 'plugin') return;
        const feature = el.dataset.feature, key = el.dataset.key;
        const draft = store.drafts[s.id] && store.drafts[s.id][feature];
        if (!draft) return;
        draft[key] = ''; if (store.fieldErrors) delete store.fieldErrors[s.id + ':' + feature + ':' + key];
        renderSheet(); toast('已标记清除，保存后生效');
      } else if (action === 'reload-config') {
        const s = store.sheet, pkg = s && store.data.plugins.find((p) => p.id === s.id);
        const feature = el.dataset.feature;
        if (!pkg) return;
        const fresh = (pkg.features || []).find((f) => f.id === feature);
        store.drafts[pkg.id][feature] = JSON.parse(JSON.stringify((fresh && fresh.config) || {}));
        const prefix = pkg.id + ':' + feature + ':';
        for (const k of Object.keys(store.fieldErrors || {})) if (k.startsWith(prefix)) delete store.fieldErrors[k];
        renderSheet(); toast('已撤销未保存修改');
      } else if (action === 'reset-config') {
        const s = store.sheet, pkg = s && store.data.plugins.find((p) => p.id === s.id);
        const feature = el.dataset.feature;
        if (!pkg || !feature) return;
        if (!(await confirmDialog({ title: '恢复默认字段？', body: '未建模键会保留；密钥默认清空后需保存才生效。', confirmLabel: '恢复默认' }))) return;
        const schema = pkg.config_schema || [];
        const known = new Set(schema.map((f) => f.key));
        const prev = store.drafts[pkg.id][feature] || {};
        const next = {};
        for (const k of Object.keys(prev)) if (!known.has(k)) next[k] = JSON.parse(JSON.stringify(prev[k]));
        for (const field of schema) {
          let def = field.default;
          if (def === undefined || def === null) def = field.kind === 'bool' ? false : field.kind === 'int' || field.kind === 'float' ? 0 : field.kind === 'list' ? [] : field.kind === 'table' ? {} : '';
          next[field.key] = JSON.parse(JSON.stringify(def));
        }
        store.drafts[pkg.id][feature] = next;
        const prefix = pkg.id + ':' + feature + ':';
        for (const k of Object.keys(store.fieldErrors || {})) if (k.startsWith(prefix)) delete store.fieldErrors[k];
        renderSheet(); toast('已载入默认字段，保存后生效');
      } else if (action === 'save-config') {
        const pkgId = store.sheet && store.sheet.id;
        const feature = el.dataset.feature;
        const pkg = store.data.plugins.find((p) => p.id === pkgId);
        const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
        if (!pkg || !draft) return;
        let bad = false;
        if (!store.fieldErrors) store.fieldErrors = {};
        for (const field of pkg.config_schema || []) {
          const key = field.key, val = draft[key], errKey = pkgId + ':' + feature + ':' + key;
          if (field.required && (val === undefined || val === null || val === '')) { store.fieldErrors[errKey] = '必填'; bad = true; continue; }
          if (field.kind === 'list' || field.kind === 'table') {
            if (typeof val === 'string') {
              try { draft[key] = JSON.parse(val); delete store.fieldErrors[errKey]; }
              catch { store.fieldErrors[errKey] = '不是合法 JSON'; bad = true; }
            } else if (field.kind === 'list' && !Array.isArray(val)) { store.fieldErrors[errKey] = '需要 JSON 数组'; bad = true; }
            else if (field.kind === 'table' && (typeof val !== 'object' || val === null || Array.isArray(val))) { store.fieldErrors[errKey] = '需要 JSON 对象'; bad = true; }
          } else if (field.kind === 'int' || field.kind === 'float') {
            const n = Number(val);
            if (!Number.isFinite(n)) { store.fieldErrors[errKey] = '需要数字'; bad = true; }
            else if (field.min !== undefined && field.min !== null && n < field.min) { store.fieldErrors[errKey] = '不能小于 ' + field.min; bad = true; }
            else if (field.max !== undefined && field.max !== null && n > field.max) { store.fieldErrors[errKey] = '不能大于 ' + field.max; bad = true; }
            else delete store.fieldErrors[errKey];
          }
        }
        const prefix = pkgId + ':' + feature + ':';
        if (Object.keys(store.fieldErrors).some((k) => k.startsWith(prefix))) bad = true;
        if (bad) { renderSheet(); toast('请先修正标出的字段', true); return; }
        setBusy(1);
        try {
          const res = await api('/api/plugins/' + encodeURIComponent(feature) + '/config', { method: 'POST', body: { config: draft } });
          if (!res.ok) {
            for (const err of (res.report && res.report.errors) || []) store.fieldErrors[pkgId + ':' + feature + ':' + err.key] = err.message;
            renderSheet(); toast('配置校验失败，未保存', true);
          } else {
            toast('配置已保存并热加载');
            const data = await refresh(true);
            const fresh = data && data.plugins.find((p) => p.id === pkgId);
            if (fresh) {
              for (const f of fresh.features || []) store.drafts[pkgId][f.id] = JSON.parse(JSON.stringify(f.config || {}));
            }
            if (store.sheet) renderSheet();
          }
        } finally { setBusy(-1); }
      } else if (action === 'receipt-reconcile') {
        setBusy(1);
        try {
          const res = await api('/api/receipts/' + encodeURIComponent(el.dataset.id) + '/reconcile', { method: 'POST', body: {} });
          const st = res.receipt && res.receipt.status;
          store.lastReconcile = '回执 ' + el.dataset.id + ' 结果 ' + (st || '未知') + (res.receipt && res.receipt.detail ? '（' + res.receipt.detail + '）' : '');
          toast(st ? '对账完成：' + st : '对账已执行');
          await loadRecoveryData(); await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'receipt-retry') {
        setBusy(1);
        try {
          const res = await api('/api/receipts/' + encodeURIComponent(el.dataset.id) + '/retry', { method: 'POST', body: {} });
          const st = res.receipt && res.receipt.status;
          store.lastReconcile = '重试回执 ' + el.dataset.id + ' 结果 ' + (st || '未知');
          toast('重试对账：' + (st || '已执行'));
          await loadRecoveryData(); await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'receipt-dismiss') {
        setBusy(1);
        try {
          await api('/api/receipts/' + encodeURIComponent(el.dataset.id) + '/dismiss', { method: 'POST', body: {} });
          toast('已忽略这条历史失败回执');
          await loadRecoveryData(); await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'dismiss-all-failed') {
        const ok = await confirmDialog({ title: '忽略全部失败回执？', body: '这些回执仍保留在「已忽略的历史失败」中可供查看，只是不再计入顶部告警；之后的新失败仍会照常提醒。', confirmLabel: '全部忽略' });
        if (!ok) return;
        setBusy(1);
        try {
          const res = await api('/api/receipts/dismiss-failed', { method: 'POST', body: {} });
          toast('已忽略 ' + (res.dismissed || 0) + ' 条历史失败回执');
          await loadRecoveryData(); await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'retry-connection') {
        setBusy(1);
        try { await refresh(false, true); toast('已重新连接宿主'); } finally { setBusy(-1); }
      } else if (action === 'reconcile-all') {
        setBusy(1);
        try {
          const res = await api('/api/reconcile', { method: 'POST', body: {} });
          store.lastReconcile = '全部对账 ' + ((res && res.checked) || 0) + ' 条';
          toast('已对账 ' + ((res && res.checked) || 0) + ' 条回执');
          await loadRecoveryData(); await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'task-run') {
        setBusy(1);
        try {
          await api('/api/tasks/' + encodeURIComponent(el.dataset.id) + '/run', { method: 'POST', body: {} });
          toast('任务已排队立即运行');
          await loadRecoveryData(); await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'task-cancel') {
        setBusy(1);
        try {
          await api('/api/tasks/' + encodeURIComponent(el.dataset.id) + '/cancel', { method: 'POST', body: {} });
          toast('任务已停用');
          await loadRecoveryData(); await refresh(true);
        } finally { setBusy(-1); }
      } else if (action === 'ambient-refresh') { await loadAmbient(false);
      } else if (action === 'ambient-tab') { store.ambientTab = el.dataset.atab || 'files'; render(true);
      } else if (action === 'ambient-save') {
        const name = el.dataset.name; const ta = document.getElementById('amb-text-' + name);
        if (!ta) return;
        setBusy(1);
        try {
          await api('/api/plugins/ambient/panel/ambient_console/action/save_file', { method: 'POST', body: { params: { name, content: ta.value } } });
          toast(name + '.md 已保存，下一条消息生效');
          await loadAmbient(true);
        } finally { setBusy(-1); }
      } else if (action === 'ambient-reset') {
        const name = el.dataset.name;
        if (!(await confirmDialog({ title: '恢复默认模板？', body: '确认把 ' + name + '.md 恢复为内建默认模板？当前自定义内容会被覆盖。', confirmLabel: '恢复模板', danger: true }))) return;
        setBusy(1);
        try {
          await api('/api/plugins/ambient/panel/ambient_console/action/reset_file', { method: 'POST', body: { params: { name }, confirm: '恢复模板' } });
          toast(name + '.md 已恢复模板');
          await loadAmbient(true);
        } finally { setBusy(-1); }
      } else if (action === 'oai-refresh') { await loadOai(false);
      } else if (action === 'oai-run') {
        const op = el.dataset.op || 'refresh_models'; const name = el.dataset.name || '';
        setBusy(1);
        try {
          const res = await api('/api/plugins/oai/panel/oai_console/action/' + op, { method: 'POST', body: { params: name ? { name } : {} } });
          store.oaiResult = res.result || null;
          await loadOai(true);
          const okAll = !!(store.oaiResult && store.oaiResult.ok);
          toast((op === 'ping' ? 'Ping ' : '模型拉取') + (okAll ? '完成' : '有失败'), !okAll);
        } finally { setBusy(-1); }
      } else if (action === 'oai-tab') {
        store.oaiTab = el.dataset.otab || 'providers';
        store.oaiRoom = null; store.oaiRoomEdit = null; store.oaiRoomOriginal = ''; store.oaiRoomError = ''; store.oaiRoomLoading = false;
        render(true);
      } else if (action === 'oai-room-new') {
        store.oaiRoomEdit = { name: '', description: '', model: '', thinking: '', tools: 'off', system_prompt: '' };
        store.oaiRoomOriginal = ''; store.oaiRoom = null; store.oaiRoomError = '';
        render(true);
        const first = document.getElementById('oai-field-name'); if (first) { try { first.focus({ preventScroll: true }); } catch {} }
      } else if (action === 'oai-room-back' || action === 'oai-room-cancel') {
        store.oaiRoom = null; store.oaiRoomEdit = null; store.oaiRoomOriginal = ''; store.oaiRoomError = ''; store.oaiRoomLoading = false;
        render(true);
      } else if (action === 'oai-room-open') {
        loadOaiRoom(el.dataset.name || '', 'public', '');
      } else if (action === 'oai-room-scope') {
        loadOaiRoom(el.dataset.name || '', el.dataset.scope || 'public', el.dataset.uid || '');
      } else if (action === 'oai-room-refresh') {
        const detail = store.oaiRoom && store.oaiRoom.room && store.oaiRoom.room.name;
        const name = el.dataset.name || detail || '';
        if (store.oaiRoom) loadOaiRoom(name, store.oaiRoom.scope || 'public', store.oaiRoom.user_id || '');
        else loadOaiRoom(name, 'public', '');
      } else if (action === 'oai-room-edit') {
        editOaiRoom(el.dataset.name || '');
      } else if (action === 'oai-room-save') {
        saveOaiRoom();
      } else if (action === 'oai-room-clear') {
        const name = el.dataset.name || ''; const scope = el.dataset.scope || 'public'; const uid = el.dataset.uid || '';
        const label = scope === 'public' ? '公共历史' : scope === 'private' ? ('私聊 ' + uid + ' 的历史') : '全部历史';
        if (!(await confirmDialog({ title: '清空历史？', body: '将清空房间 ' + name + ' 的' + label + '，不可恢复。', confirmLabel: '清空', danger: true }))) return;
        setBusy(1);
        try {
          await oaiPanelAction('room_clear', { name, scope, user_id: uid }, '清空历史');
          toast('已清空' + label);
          await loadOai(true);
          if (scope === 'all') { store.oaiRoom = null; if (store.tab === 'oai') render(true); }
          else loadOaiRoom(name, scope, uid);
        } finally { setBusy(-1); }
      } else if (action === 'oai-room-delete') {
        const name = el.dataset.name || '';
        if (!(await confirmDialog({ title: '删除房间？', body: '将删除房间 ' + name + ' 以及它的全部公共与私聊历史，不可恢复。', confirmLabel: '删除', danger: true }))) return;
        setBusy(1);
        try {
          await oaiPanelAction('room_delete', { name }, '删除房间');
          store.oaiRoom = null; store.oaiRoomEdit = null;
          await loadOai(true);
          if (store.tab === 'oai') render(true);
          toast('已删除房间 ' + name);
        } finally { setBusy(-1); }
      } else if (action === 'oai-inbox-clear') {
        if (!(await confirmDialog({ title: '清理收件箱？', body: '将删除 data/oai/inbox/ 里收件箱的文件，不可恢复。', confirmLabel: '清理', danger: true }))) return;
        setBusy(1);
        try {
          const res = await oaiPanelAction('inbox_clear', {}, '清理收件箱');
          await loadOai(true);
          if (store.tab === 'oai') render(true);
          toast('已清理 ' + ((res.result && res.result.removed) || 0) + ' 个文件');
        } finally { setBusy(-1); }
      } else if (action === 'power-ask') { store.powerConfirm = el.dataset.power || ''; render(true);
      } else if (action === 'power-cancel') { store.powerConfirm = ''; render(true);
      } else if (action === 'power-confirm') {
        const actionName = el.dataset.power || ''; const inp = document.getElementById('power-confirm'); const text = ((inp && inp.value) || '').trim();
        setBusy(1);
        try {
          const res = await api('/api/power', { method: 'POST', body: { action: actionName, confirm: text } });
          toast(res.ok ? ('已安排' + (actionName === 'stop' ? '停止' : '重启')) : '未执行', !res.ok);
          store.powerConfirm = ''; render(true);
        } finally { setBusy(-1); }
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
    const gf = e.target.closest && e.target.closest('.gallery-file');
    if (gf) { const plugin = gf.dataset.plugin; const files = gf.files ? Array.from(gf.files) : []; gf.value = ''; uploadGalleryFiles(plugin, files).catch((err) => toast(err.message || String(err), true)); return; }
    const sfc = e.target.closest('[data-sf-check]');
    if (sfc) { settingsField(sfc.dataset.sfCheck, sfc.checked); return; }
    const sf = e.target.closest('[data-sf]');
    if (sf) { settingsField(sf.dataset.sf, sf.value); return; }
    if (e.target.id === 'plugin-sort') {
      const tab = e.target.dataset.sortTab || store.tab;
      if (store.sorts) store.sorts[tab] = e.target.value;
      render(true);
      const next = document.getElementById('plugin-sort');
      if (next) { try { next.focus({ preventScroll: true }); } catch {} }
      return;
    }
    if (e.target.id === 'log-follow') { store.logFollow = e.target.checked; if (store.logFollow) { loadLogs(true).catch(() => {}); openLogStream(); } else closeLogStream(); return; }
    if (e.target.id === 'log-level') { store.logLevel = e.target.value; updateLogView(); return; }
    if (e.target.id === 'log-file') { store.logFile = e.target.value; updateLogView(); return; }
    const extraChange = e.target.closest('[data-extra]');
    if (extraChange) { updateExtraDraft(extraChange); return; }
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
    const sf = e.target.closest('[data-sf]');
    if (sf) { settingsField(sf.dataset.sf, sf.type === 'checkbox' ? sf.checked : sf.value); return; }
    if (e.target.id === 'log-query') { store.logQuery = e.target.value; updateLogView(); return; }
    if (e.target.id === 'audit-query') { store.auditQuery = e.target.value; updateAuditList(); const c = $('#audit-count'); if (c) { const items = (store.auditData && store.auditData.items) || []; const q = store.auditQuery.trim().toLowerCase(); c.textContent = q ? '筛选匹配 ' + items.filter((x) => ((x.actor || '') + ' ' + (x.action || '') + ' ' + (x.detail || '')).toLowerCase().includes(q)).length + ' 条' : items.length + ' 条记录'; } return; }
    const extraInput = e.target.closest('[data-extra]');
    if (extraInput) { updateExtraDraft(extraInput); return; }
    const cfg = e.target.closest('[data-config]');
    if (cfg) { updateDraft(cfg); return; }
    const pc = e.target.closest('[data-panel-confirm-input]');
    if (pc) { if (store.sheet && store.sheet.type === 'panel') store.sheet.confirmText = pc.value; return; }
    const helpSearch = e.target.closest('[data-help-search]');
    if (helpSearch) {
      store.helpQuery = helpSearch.value;
      const pos = helpSearch.selectionStart || helpSearch.value.length;
      renderSheet();
      const again = $('#sheet-body [data-help-search]');
      if (again) { try { again.focus({ preventScroll: true }); again.setSelectionRange(pos, pos); } catch {} }
    }
  });
  document.addEventListener('input', (e) => {
    const ta = e.target.closest && e.target.closest('[data-ambient-file]');
    if (ta) { const el = document.getElementById('amb-char-' + ta.dataset.ambientFile); if (el) el.textContent = ta.value.length + ' 字'; }
  });
  function updateDraft(el) {
    if (!store.sheet || store.sheet.type !== 'plugin') return;
    const pkgId = store.sheet.id;
    const feature = el.dataset.feature, key = el.dataset.key, kind = el.dataset.kind;
    const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
    if (!draft) return;
    const errKey = pkgId + ':' + feature + ':' + key;
    if (!store.fieldErrors) store.fieldErrors = {};
    let value;
    if (kind === 'bool') value = el.checked;
    else if (kind === 'int') {
      const n = parseInt(el.value, 10);
      if (!Number.isFinite(n)) { el.classList.add('error'); store.fieldErrors[errKey] = '需要整数'; return; }
      value = n;
    } else if (kind === 'float') {
      const n = parseFloat(el.value);
      if (!Number.isFinite(n)) { el.classList.add('error'); store.fieldErrors[errKey] = '需要数字'; return; }
      value = n;
    } else if (kind === 'list' || kind === 'table') {
      try { value = JSON.parse(el.value); el.classList.remove('error'); }
      catch { el.classList.add('error'); store.fieldErrors[errKey] = '不是合法 JSON'; return; }
    } else if (kind === 'secret') {
      if (el.value === '') return;
      value = el.value;
    } else value = el.value;
    draft[key] = value;
    delete store.fieldErrors[errKey];
  }
  function updateExtraDraft(el) {
    if (!store.sheet || store.sheet.type !== 'plugin') return;
    const pkgId = store.sheet.id;
    const feature = el.dataset.feature, key = el.dataset.extraKey;
    const draft = store.drafts[pkgId] && store.drafts[pkgId][feature];
    if (!draft) return;
    if (!store.fieldErrors) store.fieldErrors = {};
    const errKey = pkgId + ':' + feature + ':' + key;
    try {
      draft[key] = JSON.parse(el.value); el.classList.remove('error'); delete store.fieldErrors[errKey];
    } catch {
      el.classList.add('error'); store.fieldErrors[errKey] = '不是合法 JSON';
    }
  }
  // 导航
  document.querySelectorAll('.nav-item').forEach((btn) => {
    btn.addEventListener('click', () => {
      const tab = btn.dataset.tab;
      if (store.tab === tab) { window.scrollTo({ top: 0, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' }); return; }
      enterTab(tab);
      window.scrollTo({ top: 0 });
    });
  });
  document.querySelectorAll('.drawer-link').forEach((btn) => {
    btn.addEventListener('click', () => {
      const tab = btn.dataset.nav;
      if (tab === 'help') { closeDrawer(); openHelp(); return; }
      enterTab(tab);
      window.scrollTo({ top: 0 });
    });
  });
  $('#search').addEventListener('input', (e) => { store.query = e.target.value; render(true); });
  $('#btn-theme').addEventListener('click', () => {
    const dark = root.dataset.theme !== 'dark';
    root.dataset.theme = dark ? 'dark' : 'light';
    localStorage.setItem('acumen_theme', dark ? 'dark' : 'light');
    setThemeButton(dark);
    if (store.tab === 'settings' && !store.sheet) render(true);
  });
  const menuBtn = $('#btn-menu');
  if (menuBtn) menuBtn.addEventListener('click', openDrawer);
  const drawerClose = $('#drawer-close'); if (drawerClose) drawerClose.addEventListener('click', () => closeDrawer());
  const drawerScrim = $('#drawer-scrim'); if (drawerScrim) drawerScrim.addEventListener('click', () => closeDrawer());
  document.querySelectorAll('.drawer-link').forEach((btn) => btn.dataset.nav && updateDrawerActive());
  $('#btn-refresh').addEventListener('click', async () => { try { await refresh(false); toast('已刷新'); } catch {} });
  $('#btn-help').addEventListener('click', openHelp);
  $('#sheet-close').addEventListener('click', hideSheet);
  $('#scrim').addEventListener('click', hideSheet);
  const lbBox = $('#photo-lightbox');
  if (lbBox) {
    lbBox.addEventListener('click', (e) => { if (e.target === lbBox) closePhotoLightbox(); });
    const lbClose = $('#photo-lightbox-close'); if (lbClose) lbClose.addEventListener('click', closePhotoLightbox);
  }
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && !$('#photo-lightbox').hidden) { closePhotoLightbox(); return; }
    if (store.confirmResolver) {
      if (e.key === 'Escape') { e.preventDefault(); settleConfirm(false); return; }
      if (e.key === 'Tab') {
        const a = $('#confirm-cancel'), b = $('#confirm-ok'), dlg = $('#confirm-dialog');
        const inside = dlg.contains(document.activeElement);
        if (e.shiftKey && (!inside || document.activeElement === a)) { e.preventDefault(); b.focus(); }
        else if (!e.shiftKey && (!inside || document.activeElement === b)) { e.preventDefault(); a.focus(); }
        return;
      }
      return;
    }
    if (e.key === 'Escape') {
      if (store.drawerOpen) { closeDrawer(); return; }
      if (store.sheet) { hideSheet(); return; }
    }
    if (e.key === 'Tab' && store.drawerOpen) {
      const drawer = $('#nav-drawer');
      const focusables = Array.from(drawer.querySelectorAll('button, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])')).filter((x) => !x.disabled && x.offsetParent !== null);
      if (!focusables.length) return;
      const first = focusables[0], last = focusables[focusables.length - 1];
      if (e.shiftKey && (document.activeElement === first || !drawer.contains(document.activeElement))) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && (document.activeElement === last || !drawer.contains(document.activeElement))) { e.preventDefault(); first.focus(); }
      return;
    }
    if (e.key === 'Tab' && store.sheet) {
      const sheet = $('#sheet');
      const focusables = Array.from(sheet.querySelectorAll('button, [href], input:not([type="hidden"]), select, textarea, iframe, [tabindex]:not([tabindex="-1"])')).filter((x) => !x.disabled && x.offsetParent !== null);
      if (!focusables.length) return;
      const first = focusables[0], last = focusables[focusables.length - 1];
      const inside = sheet.contains(document.activeElement);
      if (e.shiftKey && (!inside || document.activeElement === first)) { e.preventDefault(); last.focus(); }
      else if (!e.shiftKey && (!inside || document.activeElement === last)) { e.preventDefault(); first.focus(); }
    }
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
  window.addEventListener('offline', () => { const st = $('#host-status'); if (st) st.textContent = '网络已断开 · 显示上次内容'; const dot = $('#conn-dot'); if (dot) dot.dataset.state = 'error'; });
  window.addEventListener('online', () => { refresh(true).catch(() => {}); });
  refresh(false, true).then(() => { if (FORM_TABS.includes(store.tab)) enterTab(store.tab); else if (store.tab === 'recovery' || store.tab === 'jobs') enterTab(store.tab); }).catch(() => {});
  setInterval(() => {
    if (document.visibilityState !== 'visible') return;
    refresh(true).catch(() => {});
    if (store.tab === 'logs' && store.logFollow && !store.logStreamOn && !store.sheet) loadLogs(true).catch(() => {});
  }, 4000);
})();
